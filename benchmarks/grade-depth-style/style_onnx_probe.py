"""Compare both converted ONNX style graphs with the original LiteRT results."""

import argparse
import hashlib
import json
from pathlib import Path

import numpy as np

from probe_common import HERE, ort_session, thresholds, timed, write_array


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path,
                        help="Directory containing original style probe vectors and converted graphs")
    args = parser.parse_args()
    directory = args.directory
    manifest = HERE.parents[1] / "packaging/model-packs/quanta-magenta-style-onnx/manifest.json"
    pack = json.loads(manifest.read_text())
    for asset in pack["assets"]:
        data = (directory / asset["name"]).read_bytes()
        if len(data) != asset["bytes"] or hashlib.sha256(data).hexdigest() != asset["sha256"]:
            raise ValueError(f"Unrecognized graph asset {asset['name']}")

    predict, predictor_ms = timed(lambda: ort_session(directory / "style-prediction.onnx"))
    transfer, transfer_ms = timed(lambda: ort_session(directory / "style-transfer.onnx"))
    content = np.fromfile(directory / "style-content.input", "<f4").reshape(1, 384, 384, 3)
    rows = []
    gate = thresholds("style")
    for index in [0, 1]:
        reference = np.fromfile(directory / f"style-{index}.input", "<f4").reshape(1, 256, 256, 3)
        (embedding,), embed_ms = timed(lambda: predict.run(None, {"style_image": reference}))
        (output,), stylize_ms = timed(lambda: transfer.run(None, {
            "content_image": content, "mobilenet_conv/Conv/BiasAdd": embedding,
        }))
        expected = np.fromfile(directory / f"style-{index}.native", "<f4").reshape(output.shape)
        difference = np.abs(output - expected)
        mean, maximum = float(difference.mean()), float(difference.max())
        write_array(directory / f"style-{index}.onnx-native", output)
        rows.append({
            "embedding_ms": embed_ms, "stylize_ms": stylize_ms, "mean_rgb_error": mean,
            "max_rgb_error": maximum, "pass": mean <= gate["native_wasm_rgb_mean_absolute_error"]
            and maximum <= gate["native_wasm_rgb_max_absolute_error"],
        })
    print(json.dumps({"predictor_initialization_ms": predictor_ms, "transfer_initialization_ms": transfer_ms,
                      "results": rows}, indent=2))
    if not all(row["pass"] for row in rows):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
