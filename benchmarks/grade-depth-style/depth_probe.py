"""Run two frozen depth models and score the astronaut ordering gate."""

import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
import onnx
from PIL import Image

from probe_common import FIXTURES, aspect_stretched_rgb, fetch_verified, ort_session, thresholds, timed, verify_fixtures, write_array


MIDAS_URL = "https://github.com/isl-org/MiDaS/releases/download/v2_1/model-small.onnx"
DEPTH_ANYTHING_URL = (
    "https://huggingface.co/onnx-community/depth-anything-v2-small/resolve/"
    "4472b7362082ad9968fee890ca0f1e5aca36b93d/onnx/model_uint8.onnx"
)
DEPTH_ANYTHING_SHA = "fcf51f1b230362b28690bb9d1809bf0431f29cad20534e3f589bd7285547f20d"
MIDAS_SHA = "2d8c6cb8f415229daf1eb041024208e2608c9f98e17c81cc7c6ecb449c56fd58"


def depth_probe(directory, gates, alternative=False):
    picture = FIXTURES / "lunar-astronaut.png"
    if alternative:
        width, height = 518, 504
        name, url, digest = "depth-anything", DEPTH_ANYTHING_URL, DEPTH_ANYTHING_SHA
        with Image.open(picture) as image:
            display = image.convert("RGB").resize((width, height), Image.Resampling.BICUBIC)
            sample = np.asarray(display, dtype=np.float32) / 255
        sample = (sample - np.array([0.485, 0.456, 0.406], dtype=np.float32)) / np.array(
            [0.229, 0.224, 0.225], dtype=np.float32)
    else:
        width, height = 256, 256
        name, url, digest = "depth", MIDAS_URL, MIDAS_SHA
        # This MiDaS export normalizes sRGB samples within the graph.
        sample = aspect_stretched_rgb(picture, width)
    checkpoint = fetch_verified(url, directory / f"{name}.onnx", digest)
    inputs = np.ascontiguousarray(sample.transpose(2, 0, 1)[None])
    model, cold_ms = timed(lambda: ort_session(checkpoint))
    (depth,), first_ms = timed(lambda: model.run(None, {model.get_inputs()[0].name: inputs}))
    depth = depth[0]
    with Image.open(FIXTURES / "lunar-astronaut-mask.png") as image:
        foreground = np.asarray(image.convert("L").resize((width, height), Image.Resampling.NEAREST)) > 127
    span = float(np.ptp(depth))
    normalized = (depth - depth.min()) / span if span > 0 else np.full_like(depth, 0.5)
    gap = float(np.median(normalized[foreground]) - np.median(normalized[~foreground]))
    write_array(directory / f"{name}-0.input", inputs)
    write_array(directory / f"{name}-0.native", depth)
    payload = directory / f"{name}-grid.u16le"
    write_array(payload, np.floor(normalized * 65535 + 0.5), "<u2")
    (directory / f"{name}-map.json").write_text(json.dumps({
        "width": width, "height": height, "raw_min": float(depth.min()), "raw_max": float(depth.max()),
        "payload_sha256": hashlib.sha256(payload.read_bytes()).hexdigest(),
    }, indent=2) + "\n")
    return {
        "cold_ms": cold_ms, "first_ms": first_ms, "raw_range": span,
        "foreground_median_gap": gap,
        "ordering_pass": gap >= gates["astronaut_subject_background_median_difference_min_normalized"],
        "operators": sorted({node.op_type for node in onnx.load(checkpoint).graph.node}),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("feature", choices=["midas", "depth-anything", "all"], default="all", nargs="?")
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    verify_fixtures()
    gates = thresholds("depth")
    features = ["midas", "depth-anything"] if args.feature == "all" else [args.feature]
    results = {feature: depth_probe(args.directory, gates, feature == "depth-anything") for feature in features}
    print(json.dumps(results, indent=2))
    if not all(data["ordering_pass"] for data in results.values()):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
