"""Run native Magenta prediction, reference switching, and bounded overlap."""

import argparse
import hashlib
import json
from pathlib import Path

from ai_edge_litert.interpreter import Interpreter
import numpy as np
from PIL import Image

from probe_common import FIXTURES, aspect_stretched_rgb, fetch_verified, thresholds, timed, verify_fixtures, write_array


MAGENTA_URL = (
    "https://storage.googleapis.com/download.tensorflow.org/models/tflite/task_library/style_transfer/android/"
    "magenta_arbitrary-image-stylization-v1-256_fp16_{}_1.tflite"
)
MAGENTA_SHA = {
    "prediction": "df9578b4141ef1d826f33b5f8e6e8e31bdbbb507b4e1f7ccbd2547ac1299da42",
    "transfer": "53b5243ed5aa33e408db7976c8a8e51a90a0f7708fd122a31428cd00fbdf6aa6",
}


class LiteModel:
    def __init__(self, path):
        self.model = Interpreter(model_path=str(path), num_threads=1)
        self.model.allocate_tensors()
        self.inputs = [entry["index"] for entry in self.model.get_input_details()]
        self.output = self.model.get_output_details()[0]["index"]

    def __call__(self, *values):
        for index, value in zip(self.inputs, values, strict=True):
            self.model.set_tensor(index, value)
        self.model.invoke()
        return self.model.get_tensor(self.output)

    def operators(self):
        return sorted({op["op_name"] for op in self.model._get_ops_details()} - {"DELEGATE"})


def style_predictor_inputs(size=256):
    y, x = np.mgrid[:size, :size]
    gray = np.where((x + y * 2) % 23 < 4, 0.04, 0.90)
    ink_lines = np.stack([gray, gray * 0.98, gray * 0.94], axis=-1)
    blocks = np.stack([
        np.where(x < size / 2, 0.81, 0.11),
        np.where((x < size / 2) == (y < size / 2), 0.22, 0.69),
        np.where(y < size / 2, 0.12, 0.81),
    ], axis=-1)
    return [colour.astype(np.float32)[None] for colour in [ink_lines, blocks]]


def tiled_style(content, embedding, transfer):
    height, width, _ = content.shape
    tile = 384
    overlap = 128
    stride = tile - overlap
    halo = overlap // 2
    # Padding ensures the output never depends on the untrusted edge of a tile.
    contents = np.pad(content, ((halo, tile), (halo, tile), (0, 0)), mode="reflect")
    total = np.zeros((height, width, 3), dtype=np.float32)
    count = np.zeros((height, width, 1), dtype=np.float32)
    ramp = np.clip(np.minimum(np.arange(tile) + 0.5, tile - 0.5 - np.arange(tile)) / overlap, 0, 1)
    taper = (0.5 - 0.5 * np.cos(np.pi * ramp)).astype(np.float32)
    weights = (taper[:, None] * taper[None, :])[:, :, None]
    for top in range(-halo, height - halo, stride):
        for left in range(-halo, width - halo, stride):
            source = contents[top + halo:top + halo + tile, left + halo:left + halo + tile]
            transformed = transfer(source[None], embedding)[0]
            y0, x0 = max(top, 0), max(left, 0)
            y1, x1 = min(top + tile, height), min(left + tile, width)
            region = np.s_[y0 - top:y1 - top, x0 - left:x1 - left]
            total[y0:y1, x0:x1] += transformed[region] * weights[region]
            count[y0:y1, x0:x1] += weights[region]
    return total / count


def style_probe(directory, gates):
    files = {key: fetch_verified(MAGENTA_URL.format(key), directory / f"{key}.tflite", digest)
             for key, digest in MAGENTA_SHA.items()}
    predictor, predictor_cold_ms = timed(lambda: LiteModel(files["prediction"]))
    transfer, transfer_cold_ms = timed(lambda: LiteModel(files["transfer"]))
    content = aspect_stretched_rgb(FIXTURES / "lunar-astronaut.png", 384)[None]
    write_array(directory / "style-content.input", content)
    outputs = []
    times = []
    embeddings = {}
    model_identity = tuple(MAGENTA_SHA.values())
    for index, sample in enumerate(style_predictor_inputs()):
        reference_digest = hashlib.sha256(sample.astype("<f4").tobytes()).hexdigest()
        cache_key = (reference_digest, model_identity)
        embedding, embed_ms = timed(lambda: predictor(sample))
        embeddings[cache_key] = embedding
        output, transfer_ms = timed(lambda: transfer(content, embedding))
        times.append({"embedding_ms": embed_ms, "transfer_ms": transfer_ms})
        write_array(directory / f"style-{index}.input", sample)
        write_array(directory / f"style-{index}.embedding", embedding)
        write_array(directory / f"style-{index}.native", output)
        rgb8 = np.floor(np.clip(output[0], 0, 1) * 255 + 0.5).astype(np.uint8)
        Image.fromarray(rgb8).save(directory / f"style-{index}.png")
        outputs.append(output)
    distinct_keys = len(embeddings) == 2
    change = float(np.mean(np.abs(outputs[0] - outputs[1])))
    seam_profile = gates["seam_profile"]
    height, width = seam_profile["height"], seam_profile["width"]
    y, x = np.mgrid[:height, :width]
    gray = (0.3 + 0.3 * x / width + 0.13 * ((x + y) % 41 < 4)).astype(np.float32)
    seam_contents = np.repeat(gray[:, :, None], 3, axis=2)
    tiled, tile_ms = timed(lambda: tiled_style(seam_contents, embedding, transfer))
    rgb8 = np.floor(np.clip(tiled, 0, 1) * 255 + 0.5).astype(np.uint8)
    Image.fromarray(rgb8).save(directory / "style-tiled.png")
    payload = directory / "style-tiled.u16le"
    write_array(payload, np.floor(np.clip(tiled, 0, 1) * 65535 + 0.5), "<u2")
    (directory / "style-tiled.json").write_text(json.dumps({
        "width": width, "height": height,
        "source_sha256": hashlib.sha256(seam_contents.astype("<f4").tobytes()).hexdigest(),
        "reference_sha256": reference_digest,
        "payload_sha256": hashlib.sha256(payload.read_bytes()).hexdigest(),
    }, indent=2) + "\n")
    profiles = [np.abs(np.diff(tiled, axis=axis)).mean(axis=(1 - axis, 2)) for axis in [0, 1]]
    ratios = []
    for profile in profiles:
        for boundary in range(256, len(profile) - 64, 256):
            around = profile[boundary - 65:boundary + 63]
            ratios.append(float(profile[boundary - 1] / np.mean(around)))
    return {
        "predictor_cold_ms": predictor_cold_ms, "transfer_cold_ms": transfer_cold_ms,
        "inference_ms": times,
        "reference_switch_mean_absolute_difference": change,
        "reference_switch_pass": distinct_keys and change >= gates["reference_switch_rgb_mean_absolute_difference_min"],
        "tile_ms": tile_ms, "tile_seam_gradient_ratios": ratios,
        "tile_seam_pass": max(ratios) <= gates["seam_gradient_ratio_max"],
        "prediction_ops": predictor.operators(), "transfer_ops": transfer.operators(),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    verify_fixtures()
    result = style_probe(args.directory, thresholds("style"))
    print(json.dumps(result, indent=2))
    if not result["reference_switch_pass"] or not result["tile_seam_pass"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
