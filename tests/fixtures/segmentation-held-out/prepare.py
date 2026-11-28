#!/usr/bin/env python3
"""Reproduce the held-out inputs and lossless labels with Pillow 13.0.0."""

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


def prepare(case):
    with urllib.request.urlopen(case["source_url"], timeout=30) as response:
        original = response.read()
    if sha256(original) != case["source_sha256"]:
        raise ValueError(f"{case['id']}: upstream bytes differ from the pinned source")

    with Image.open(io.BytesIO(original)) as source:
        photo = source.convert("RGB")
        photo.thumbnail((320, 320), Image.Resampling.LANCZOS)
        output = HERE / case["input"]
        photo.save(output)

        # Coordinates identify the pixels traced by hand in the working frame.
        mask = Image.new("L", photo.size)
        ImageDraw.Draw(mask).polygon(case["outline"], fill=255)
        reference = HERE / case["reference"]
        mask.save(reference)

    if list(photo.size) != case["dimensions"]:
        raise ValueError(f"{case['id']}: working frame dimensions differ")
    if sha256(output.read_bytes()) != case["input_sha256"]:
        raise ValueError(f"{case['id']}: resized photograph digest differs")
    if sha256(reference.read_bytes()) != case["reference_sha256"]:
        raise ValueError(f"{case['id']}: raster label digest differs")


if __name__ == "__main__":
    for item in json.loads(MANIFEST.read_text())["cases"]:
        prepare(item)
