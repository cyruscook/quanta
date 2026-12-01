#!/usr/bin/env python3
"""Reproduce the native-pixel detail reviews using the Quanta CLI."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from urllib.request import urlopen

import numpy as np
from PIL import Image, ImageDraw

BENCHMARKS = Path(__file__).resolve().parents[1]
PORTRAIT_URL = "https://images-assets.nasa.gov/image/S99-00858/S99-00858~orig.jpg"
PORTRAIT_SHA256 = "752846bd7bc6496b66ee4aebf1799635b676ba15b2c06adb6cf7be6da1eb91bb"
WIDTH, HEIGHT = 384, 250
# Retain more than the largest full-resolution neighborhood radius of 31.
PADDING = 40
PORTRAIT_DENOISE = ("Denoise luminance 0.45, chroma 0.65", "denoise", 2, {"luminance": 0.45, "chroma": 0.65})
TEXTURE = ("Texture +0.65", "texture", 1, {"amount": 0.65})
CONTRAST = ("Local contrast +0.65", "local_contrast", 1, {"amount": 0.65})
SHADOW_CHROMA = {"chroma": 0.9, "chroma_threshold": 0.10}
CASES = {
    "skin": ("collins.jpg", (875, 665), [
        PORTRAIT_DENOISE, TEXTURE, ("Local contrast -0.5", "local_contrast", 1, {"amount": -0.5}),
    ]),
    "fabric": ("collins.jpg", (520, 1840), [TEXTURE, CONTRAST]),
    "foliage": ("photo-01", (400, 650), [TEXTURE, CONTRAST]),
    "skyline": ("photo-04", (1300, 340), [CONTRAST, ("Local contrast +1", "local_contrast", 1, {"amount": 1})]),
    "shadow": ("photo-05", (1390, 1320), [
        ("Denoise chroma 0.9", "denoise", 2, SHADOW_CHROMA),
        ("Denoise both, luma cutoff 0.07", "denoise", 2, {
            **SHADOW_CHROMA, "luminance": 0.78, "luma_threshold": 0.07,
        }),
    ]),
}


def call(quanta, command, **request):
    process = subprocess.run([str(quanta), command, "--json", "-"], text=True,
                             input=json.dumps(request), capture_output=True)
    if process.returncode != 0:
        raise RuntimeError(f"{command}: {process.stdout}\n{process.stderr}")
    return json.loads(process.stdout)


def source(name, directory):
    if name.startswith("photo-"):
        return BENCHMARKS / "agentic-drive" / "cases" / name / f"{name}-source.jpg"
    portrait = directory / name
    if not portrait.is_file():
        with urlopen(PORTRAIT_URL, timeout=30) as response:
            portrait.write_bytes(response.read())
    if hashlib.sha256(portrait.read_bytes()).hexdigest() != PORTRAIT_SHA256:
        raise ValueError("Unexpected NASA portrait digest")
    return portrait


def rms_difference(samples, offset=1):
    differences = np.concatenate([
        (samples[offset:, :] - samples[:-offset, :]).ravel(),
        (samples[:, offset:] - samples[:, :-offset]).ravel(),
    ])
    return round(float(np.sqrt(np.mean(differences ** 2))), 3)


def metrics(name, picture):
    rgb = np.asarray(picture, dtype=np.float64)
    luma = rgb @ [0.2126, 0.7152, 0.0722]
    if name == "shadow":
        rgb, luma = rgb[24:-24, 84:-24], luma[24:-24, 84:-24]
        return {
            "adjacent_luma_rms": rms_difference(luma),
            "adjacent_red_minus_luma_rms": rms_difference(rgb[:, :, 0] - luma),
            "adjacent_blue_minus_luma_rms": rms_difference(rgb[:, :, 2] - luma),
        }
    if name == "skin":
        cheek = luma[124:179, 75:173]
        eye = luma[43:90, 114:184]
        return {
            "cheek_adjacent_luma_rms": rms_difference(cheek),
            "cheek_16_pixel_luma_rms": rms_difference(cheek, 16),
            "eye_luma_p05_to_p95_spread": round(float(np.diff(np.percentile(eye, [5, 95]))[0]), 3),
        }
    if name == "skyline":
        x = np.arange(155, 352)
        roof = np.rint(79 - 0.145 * x).astype(int)
        sky = luma[roof - np.arange(4, 14)[:, None], x]
        stone = luma[100:205, 200:350]
        return {
            "sky_near_roof_mean_luma": round(float(np.mean(sky)), 3),
            "stone_adjacent_luma_rms": rms_difference(stone),
            "stone_16_pixel_luma_rms": rms_difference(stone, 16),
        }
    return {"adjacent_luma_rms": rms_difference(luma), "16_pixel_luma_rms": rms_difference(luma, 16)}


def review(quanta, directory, output):
    qualification = {}
    for name, (source_name, (x, y), variants) in CASES.items():
        original = source(source_name, output)
        path = directory / f"{name}-source.png"
        with Image.open(original) as image:
            image.crop((
                x - PADDING, y - PADDING, x + WIDTH + PADDING, y + HEIGHT + PADDING,
            )).save(path, icc_profile=image.info.get("icc_profile"))
        document = str(directory / f"{name}.quanta")
        baseline = call(quanta, "open", document=document, source=str(path))["head"]
        candidates = {"Base": baseline}
        for caption, operation, version, params in variants:
            candidates[caption] = call(quanta, "apply", document=document, base_revision=baseline, edits=[{
                "action": "insert", "node": {"id": "review", "type": operation, "version": version, "params": params},
            }])["revision"]["id"]
        region = {"x": x, "y": y, "width": WIDTH, "height": HEIGHT}
        sheet = Image.new("RGB", (len(candidates) * WIDTH, HEIGHT + 26), "#151515")
        labels = ImageDraw.Draw(sheet)
        qualification[name] = {"source_sha256": hashlib.sha256(original.read_bytes()).hexdigest(), "region": region, "variants": {}}
        for column, (caption, revision) in enumerate(candidates.items()):
            print(f"{name}: {caption}", flush=True)
            destination = directory / f"{name}-{column}.png"
            call(quanta, "export", document=document, revision=revision, destination=str(destination),
                 region={**region, "x": PADDING, "y": PADDING}, profile="srgb", format="png", bit_depth=8)
            with Image.open(destination) as rendered:
                picture = rendered.convert("RGB")
                sheet.paste(picture, (column * WIDTH, 26))
                labels.text((column * WIDTH + 8, 7), caption, fill="white")
                qualification[name]["variants"][caption] = metrics(name, picture)
        sheet.save(output / f"{name}.png")
    (output / "measurements.json").write_text(json.dumps(qualification, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("quanta", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="quanta-detail-review-") as temporary:
        review(args.quanta.resolve(), Path(temporary), args.output.resolve())
