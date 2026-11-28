#!/usr/bin/env python3
"""Reproduce the held-out inputs and lossless labels with Pillow 13.0.0."""

import argparse
import hashlib
import io
import json
from pathlib import Path
import urllib.request

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
MANIFEST = HERE / "manifest.json"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def label_photo(photo, case):
    mask = Image.new("L", photo.size)
    if "visible_label" not in case:
        # Coordinates identify the pixels traced by hand in the working frame.
        ImageDraw.Draw(mask).polygon(case["outline"], fill=255)
        return mask

    rule = case["visible_label"]
    x0, y0, x1, y1 = rule["region"]
    for y in range(y0, y1):
        for x in range(x0, x1):
            if max(photo.getpixel((x, y))) > rule["minimum_rgb_maximum"]:
                mask.putpixel((x, y), 255)
    return mask


def prepare(case, directory):
    with urllib.request.urlopen(case["source_url"], timeout=30) as response:
        original = response.read()
    if sha256(original) != case["source_sha256"]:
        raise ValueError(f"{case['id']}: upstream bytes differ from the pinned source")

    with Image.open(io.BytesIO(original)) as source:
        photo = source.convert("RGB")
        photo.thumbnail((320, 320), Image.Resampling.LANCZOS)
        output = directory / case["input"]
        photo.save(output)

        mask = label_photo(photo, case)
        reference = directory / case["reference"]
        mask.save(reference)

    if list(photo.size) != case["dimensions"]:
        raise ValueError(f"{case['id']}: working frame dimensions differ")
    if sha256(output.read_bytes()) != case["input_sha256"]:
        raise ValueError(f"{case['id']}: resized photograph digest differs")
    if sha256(reference.read_bytes()) != case["reference_sha256"]:
        raise ValueError(f"{case['id']}: raster label digest differs")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", nargs="?", type=Path, default=MANIFEST)
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_text())
    for item in manifest["cases"]:
        prepare(item, args.manifest.parent)
