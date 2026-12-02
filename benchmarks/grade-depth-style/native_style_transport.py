"""Qualify local reference styles across the CLI and MCP with the installed ONNX pack."""

import argparse
import json
import os
from pathlib import Path
import subprocess
from time import perf_counter

import numpy as np
from PIL import Image, ImageDraw

from native_grade_transport import cli, mcp

HERE = Path(__file__).resolve().parent


def references(output):
    paths = [output / "lines.png", output / "blocks.png"]
    image = Image.new("RGB", (256, 256), "#eae3d7")
    draw = ImageDraw.Draw(image)
    for offset in range(-256, 256, 16):
        draw.line((offset, 0, 256 + offset, 256), fill="#221d25", width=3)
    image.save(paths[0])
    image = Image.new("RGB", (256, 256), "#d14231")
    draw = ImageDraw.Draw(image)
    draw.rectangle((0, 128, 127, 255), fill="#e9ba44")
    draw.rectangle((128, 0, 255, 127), fill="#24529a")
    draw.rectangle((128, 128, 255, 255), fill="#317b69")
    image.save(paths[1])
    return paths


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("mcp", type=Path)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--dense-edge", type=int, default=0)
    args = parser.parse_args()
    output = args.directory.resolve()
    output.mkdir(parents=True, exist_ok=True)
    reference_a, reference_b = references(output)
    original = HERE.parents[1] / "tests/fixtures/orientation/portrait-6.jpg"
    if args.dense_edge:
        assert 384 < args.dense_edge <= 1024
        fixture = HERE.parents[1] / "tests/fixtures/segmentation-held-out/lunar-astronaut.png"
        original = output / "dense-source.png"
        with Image.open(fixture) as image:
            scale = args.dense_edge / max(image.size)
            target = tuple(round(value * scale) for value in image.size)
            image.convert("RGB").resize(target, Image.Resampling.LANCZOS).save(original)
    document = str(output / "style.quanta")
    env = os.environ.copy()
    call = lambda command, body: cli(args.cli.resolve(), env, command, {"document": document, **body})
    head = call("open", {"source": str(original)})["head"]
    status = call("describe", {})["model_packs"]
    assert any(row["id"] == "quanta-magenta-style-onnx" and row["status"] == "installed" for row in status)
    before = call("render", {"revision": head, "targets": ["pixels"]})
    image_width, image_height = before["frame"]["width"], before["frame"]["height"]
    assert max(image_width, image_height) == (args.dense_edge or 48)
    mask = call("mask", {"frame": before["frame"]["id"], "geometry": {
        "type": "rectangle", "x": image_width // 10, "y": image_height // 10,
        "width": image_width // 2, "height": image_height // 2, "feather": 2,
    }})["mask"]["id"]
    then = perf_counter()
    preview = call("style-preview", {"revision": head, "reference": str(reference_a), "mask": mask})
    preview_ms = (perf_counter() - then) * 1000
    assert max(preview["preview"]["width"], preview["preview"]["height"]) == 384
    assert len(call("describe", {})["revisions"]) == 1
    then = perf_counter()
    first = call("style", {"revision": head, "id": "lines", "reference": str(reference_a), "mask": mask})
    full_ms = (perf_counter() - then) * 1000
    with mcp(args.mcp.resolve(), env) as tool:
        second = tool("style", {"document": document, "revision": head,
                                 "id": "blocks", "reference": str(reference_b), "mask": mask})
    assert first["inference"]["embedding_sha256"] != second["inference"]["embedding_sha256"]
    assert first["inference"]["patches"] != second["inference"]["patches"]
    assert call("describe", {})["head"] == head
    selected = first["revision"]["id"]
    styled = call("render", {"revision": selected, "targets": ["pixels"]})
    coverage = call("render", {"revision": head, "coverage": mask, "targets": ["pixels"]})
    pixels = lambda result: np.fromfile(result["pixels"]["path"], "<f4").reshape(-1, 4)
    before_pixels, styled_pixels = pixels(before), pixels(styled)
    outside = pixels(coverage)[:, 0] == 0
    assert outside.any() and (~outside).any()
    assert before_pixels[outside].tobytes() == styled_pixels[outside].tobytes()
    assert before_pixels[:, 3].tobytes() == styled_pixels[:, 3].tobytes()
    assert before["pixel_digest"] != styled["pixel_digest"]

    stale = subprocess.run(
        [args.cli.resolve(), "apply", "--json", "-"], text=True, capture_output=True,
        input=json.dumps({"document": document, "base_revision": selected, "edits": [
            {"action": "insert", "node": {"id": "lift", "type": "exposure", "version": 1, "params": {"ev": 0.2}}}
        ]}), env=env, check=False,
    )
    assert stale.returncode != 0
    assert json.loads(stale.stdout)["error"]["code"] == "stale_style_result", stale.stdout

    call("save", {"revision": selected, "expected_head": head})
    for path in [reference_a, reference_b]:
        path.unlink()
    offline = env.copy()
    offline.pop("QUANTA_MODEL_PACKS_DIR", None)
    offline.pop("QUANTA_ONNXRUNTIME_LIBRARY", None)
    offline["QUANTA_DISABLE_INFERENCE"] = "1"
    with mcp(args.mcp.resolve(), offline) as tool:
        reopened = tool("open", {"document": document})
        assert reopened["head"] == selected
        persisted = tool("export", {"document": document, "revision": selected,
                                     "destination": str(output / "retained.png"), "format": "png"})
        zero = tool("apply", {"document": document, "base_revision": selected, "edits": [
            {"action": "set", "node_id": "lines", "params": {"strength": 0}}
        ]})
    assert persisted["pixel_digest"] == styled["pixel_digest"]
    replayed = cli(args.cli.resolve(), offline, "render", {
        "document": document, "revision": zero["revision"]["id"], "targets": ["receipt"],
    })
    assert replayed["pixel_digest"] == before["pixel_digest"]
    print(json.dumps({
        "selected": selected, "packed_tiles": first["inference"]["patches"],
        "native_grid": [image_width, image_height], "preview_ms": preview_ms, "full_ms": full_ms,
        "protected_rgba_pixels": int(outside.sum()), "zero_strength_exact": True,
        "reopened_export_digest": persisted["pixel_digest"], "upstream_change_rejected": True,
    }, indent=2))


if __name__ == "__main__":
    main()
