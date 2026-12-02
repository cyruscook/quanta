"""Run the production native grade on independent photos and generate a review sheet."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageOps

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from native_grade_transport import cli
from probe_common import fetch_verified

SETTINGS = (0.0, 0.30, 0.45, 0.65, 1.0)


def lab(srgb):
    linear = np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4)
    xyz = linear @ np.array([
        [0.4124564, 0.2126729, 0.0193339],
        [0.3575761, 0.7151522, 0.1191920],
        [0.1804375, 0.0721750, 0.9503041],
    ], dtype=np.float32)
    ratio = xyz / np.array([0.95047, 1, 1.08883], dtype=np.float32)
    d = 6 / 29
    x, y, z = np.moveaxis(np.where(ratio > d ** 3, np.cbrt(ratio),
                                   ratio / (3 * d ** 2) + 4 / 29), -1, 0)
    return np.stack((116 * y - 16, 500 * (x - y), 200 * (y - z)), -1)


def compare(before, after, before_lab, skin):
    observed_lab = lab(after / 255)
    displacement = observed_lab - before_lab
    delta_e = np.linalg.norm(displacement, axis=-1)
    before_c = np.linalg.norm(before_lab[..., 1:], axis=-1)
    after_c = np.linalg.norm(observed_lab[..., 1:], axis=-1)
    neutral = (before_c <= 8) & (before_lab[..., 0] >= 20) & (before_lab[..., 0] <= 90)
    saturated = before_c >= 45

    def fraction(test):
        return round(float(np.mean(test) * 100), 4)

    metrics = {
        "delta_e76_median": round(float(np.median(delta_e)), 3),
        "delta_e76_p95": round(float(np.percentile(delta_e, 95)), 3),
        "new_highlight_channel_clip_percent": fraction(np.any((before <= 250) & (after == 255), -1)),
        "new_shadow_channel_clip_percent": fraction(np.any((before >= 5) & (after == 0), -1)),
        "neutral_chroma_median_shift": round(float(np.median((after_c - before_c)[neutral])), 3),
        "saturated_chroma_median_shift": (round(float(np.median((after_c - before_c)[saturated])), 3)
                                         if saturated.any() else None),
    }
    if skin:
        h, w = before.shape[:2]
        left, top, right, bottom = skin
        roi = np.s_[round(top * h):round(bottom * h), round(left * w):round(right * w)]
        metrics["skin_delta_e76_median"] = round(float(np.median(delta_e[roi])), 3)
        metrics["skin_lab_median_shift"] = [round(float(value), 3)
                                            for value in np.median(displacement[roi], axis=(0, 1))]
    return metrics


def review_photo(binary, originals, output, item):
    source = fetch_verified(item["download"], originals / item["filename"], item["sha256"])
    name = item["id"]
    project = output / f"{name}.quanta"
    env = os.environ.copy()
    offline = env | {"QUANTA_DISABLE_INFERENCE": "1"}
    offline.pop("QUANTA_MODEL_PACKS_DIR", None)
    offline.pop("QUANTA_ONNXRUNTIME_LIBRARY", None)

    def call(command, arguments, environment=offline):
        return cli(binary, environment, command, {"document": str(project), **arguments})

    head = call("open", {"source": str(source)})["head"]
    candidate = call("grade", {"revision": head, "id": "photographic_grade", "strength": 0.65}, env)
    candidate_id = candidate["revision"]["id"]
    record = {"id": name, "graph_sha256": candidate["inference"]["graph_sha256"],
              "input_sha256": candidate["inference"]["input_sha256"],
              "lut_sha256": candidate["inference"]["lut_sha256"], "settings": {}}
    for strength in SETTINGS:
        revision = head
        if strength == 0.65:
            revision = candidate_id
        elif strength > 0:
            revision = call("apply", {"base_revision": candidate_id, "edits": [
                {"action": "set", "node_id": "photographic_grade", "params": {"strength": strength}},
            ]})["revision"]["id"]
        photo = output / f"{name}-{strength:.2f}.png"
        exported = call("export", {"revision": revision, "destination": str(photo), "format": "png"})
        with Image.open(photo) as image:
            pixels = np.asarray(image.convert("RGB"), dtype=np.float32)
        if strength == 0:
            before, before_lab = pixels, lab(pixels / 255)
        record["settings"][f"{strength:.2f}"] = {
            "render_digest": exported["pixel_digest"],
            **compare(before, pixels, before_lab, item.get("skin_box")),
        }
    return record


def review_sheet(output, items):
    width, height = 250, 220
    sheet = Image.new("RGB", (width * len(SETTINGS), height * len(items) + 24), "#eee")
    draw = ImageDraw.Draw(sheet)
    for col, strength in enumerate(SETTINGS):
        draw.text((col * width + 10, 5), f"Strength {strength:.2f}", fill="black")
    for row, item in enumerate(items):
        y = row * height + 24
        for col, strength in enumerate(SETTINGS):
            with Image.open(output / f"{item['id']}-{strength:.2f}.png") as source:
                tile = ImageOps.contain(source.convert("RGB"), (width - 12, height - 22))
            x = col * width
            sheet.paste(tile, (x + (width - tile.width) // 2, y))
            if col == 0:
                draw.text((10, y + height - 20), item["id"], fill="black")
    sheet.save(output / "review-sheet.jpg", quality=93)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("originals", type=Path)
    parser.add_argument("output", type=Path, help="New directory for projects and exports")
    args = parser.parse_args()
    originals, output = args.originals.resolve(), args.output.resolve()
    originals.mkdir(parents=True, exist_ok=True)
    output.mkdir(parents=True, exist_ok=False)
    items = json.loads((HERE / "sources.json").read_text())
    expected = json.loads((HERE.parents[2] /
                           "packaging/model-packs/quanta-adaptive-grade/manifest.json").read_text())
    with ThreadPoolExecutor(max_workers=3) as executor:
        results = list(executor.map(lambda item: review_photo(args.cli.resolve(), originals, output, item),
                                    items))
    assert {row["graph_sha256"] for row in results} == {expected["assets"][0]["sha256"]}
    assert len({row["lut_sha256"] for row in results}) == len(results)
    (output / "metrics.json").write_text(json.dumps(results, indent=2) + "\n")
    review_sheet(output, items)


if __name__ == "__main__":
    main()
