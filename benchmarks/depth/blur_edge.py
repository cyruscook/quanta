"""Measure existing blur on an exact depth-labeled foreground edge."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image

WIDTH, HEIGHT = 96, 32
EDGE = 48
SIGMA = 4
BACKGROUND_ERROR_LIMIT = 3


def digest(data):
    return hashlib.sha256(data).hexdigest()


def run(args):
    args.output.mkdir(parents=True, exist_ok=True)
    pixels = np.full((HEIGHT, WIDTH, 3), 224, dtype=np.uint8)
    pixels[:, :EDGE] = 32
    grid = np.zeros(pixels.shape[:2], dtype="<u2")
    grid[:, :EDGE] = 65535
    source = args.output / "depth-edge.png"
    payload = args.output / "depth-edge.u16le"
    metadata = args.output / "depth-edge.json"
    document = args.output / "depth-edge.quanta"
    Image.fromarray(pixels).save(source)
    payload.write_bytes(grid.tobytes())
    metadata.write_text(json.dumps({
        "version": 1, "encoding": "relative-inverse-depth-unorm16le",
        "direction": "larger-is-nearer", "normalization": {"method": "min-max", "min": 0, "max": 1, "flat_code": 32768},
        "input_frame": {"source_sha256": digest(source.read_bytes()), "rgb8_sha256": digest(pixels.tobytes()), "size": [WIDTH, HEIGHT]},
        "model_graph_sha256": digest(b"synthetic step depth"), "size": [WIDTH, HEIGHT], "sha256": digest(payload.read_bytes()),
    }))

    def call(command, **request):
        process = subprocess.run(
            [args.cli, command, "--json", "-"], input=json.dumps({"document": str(document), **request}),
            check=True, capture_output=True, text=True,
        )
        return json.loads(process.stdout)

    head = call("open", source=str(source))["head"]
    frame = call("render", revision=head, targets=["receipt"])["frame"]["id"]
    depth = subprocess.run(
        [args.stage, document, frame, metadata, payload], check=True, capture_output=True, text=True,
    ).stdout.strip()
    background = call("mask", frame=frame, geometry={
        "type": "relative_depth_range", "min": 0, "max": 0.2, "feather": 0, "digest": depth,
    })["mask"]["id"]
    blurred = call("apply", base_revision=head, edits=[{
        "action": "insert", "node": {
            "id": "background_gaussian", "type": "blur", "version": 1, "mask": background,
            "params": {"sigma": SIGMA},
        },
    }])["revision"]["id"]
    out_path = args.output / "blur.png"
    call("export", revision=blurred, destination=str(out_path), format="png")
    rendered = np.asarray(Image.open(out_path).convert("RGB"))
    foreground_changed = int(np.count_nonzero(np.any(rendered[:, :EDGE] != pixels[:, :EDGE], axis=2)))
    background_error = np.abs(rendered[:, EDGE:].astype(np.int16) - pixels[:, EDGE:])
    halo = background_error.max(axis=(0, 2))
    result = {
        "foreground_pixels_changed": foreground_changed,
        "background_maximum_code_error": int(halo.max()),
        "background_halo_columns_over_limit": int(np.count_nonzero(halo > BACKGROUND_ERROR_LIMIT)),
        "background_first_12_column_maxima": halo[:12].tolist(),
        "limit": BACKGROUND_ERROR_LIMIT,
        "pass": foreground_changed == 0 and halo.max() <= BACKGROUND_ERROR_LIMIT,
    }
    result["pass"] = bool(result["pass"])
    (args.output / "results.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("stage", type=Path)
    parser.add_argument("output", type=Path)
    run(parser.parse_args())
