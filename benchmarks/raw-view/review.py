#!/usr/bin/env python3
"""Render and measure matched RAW developments with two Quanta release binaries."""

import argparse
from hashlib import file_digest
import json
from pathlib import Path
from subprocess import run
import sys
from urllib.request import urlopen

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
RAW = ROOT / "tests/fixtures/raw"
sys.path.insert(0, str(RAW))
from generate import dng

CASES = (
    ("camera-hair.dng", "Face and bright sky · reference DNG", {
        "face": (267, 189, 337, 267),
        "sky": (420, 68, 625, 148),
    }),
    ("earthrise.dng", "Earthrise clouds · reference DNG", {
        "clouds": (406, 338, 437, 361),
    }),
    ("espresso-saucer.dng", "Glazed saucer · reference DNG", {
        "glaze": (490, 248, 540, 316),
    }),
    ("canon-5d3-adobe-linear.dng", "Canon 5D III · camera RAW", {
        "counter": (465, 390, 630, 427),
    }),
    ("canon-7d.CR2", "Canon 7D · camera RAW", {
        "paper": (174, 155, 236, 188),
        "wood": (520, 350, 620, 410),
    }),
    ("portrait.dng", "Collins portrait · reference DNG", {
        "face": (205, 159, 275, 230),
    }),
    ("raspberry-pi-hq-pydng.dng", "RPi HQ chart · camera RAW", {
        "red patch": (303, 309, 348, 344),
        "yellow patch": (389, 309, 421, 337),
    }),
)
STOP_VALUES = (0, 1.25)
WEIGHTS = np.array([0.2126, 0.7152, 0.0722])
DETAILS = (
    ("camera-hair", "face"),
    ("camera-hair", "sky"),
    ("earthrise", "clouds"),
    ("espresso-saucer", "glaze"),
    ("raspberry-pi-hq-pydng", "yellow patch"),
)


def sha256(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def verified_source(case, path):
    expected = case.get("source_sha256", case.get("sha256"))
    if not path.exists():
        with urlopen(case["source_url"], timeout=60) as response:
            payload = response.read()
        path.write_bytes(payload)
    if sha256(path) != expected:
        raise SystemExit(f"Unexpected SHA-256 for {path}")


def reference_dng(source, target):
    """Pack the sRGB photo as three linear reference-sensor channels."""
    with Image.open(source) as source_image:
        srgb = np.asarray(source_image.convert("RGB"), dtype=np.float64) / 255
    linear = np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4)
    black, white = 64, 16383
    neutral = np.array([0.5, 1, 2 / 3])  # Invert the writer's fixed as-shot gains.
    samples = np.rint(black + linear * (white - black) * neutral * 0.92).astype(np.uint16)
    height, width = samples.shape[:2]
    dng(target, width, height, samples.ravel(), [0, 0, height, width],
        [black] * 3, [white] * 3, bayer=False, orientation=1)


def call(binary, command, **request):
    result = run([binary, command, "--json", "-"], input=json.dumps(request),
                 capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(f"{binary} {command}: {result.stdout}\n{result.stderr}")
    return json.loads(result.stdout)


def render(binary, source, ev, directory):
    document = str(directory / f"{source.stem}.quanta")
    destination = directory / f"{source.stem}-{ev}.png"
    head = call(binary, "open", document=document, source=str(source))["head"]
    revision = head
    if ev:
        revision = call(binary, "apply", document=document, base_revision=head, edits=[{
            "action": "insert", "node": {"id": "lift", "type": "exposure", "version": 1,
                                         "params": {"ev": ev}},
        }])["revision"]["id"]
    result = call(binary, "export", document=document, revision=revision,
                  destination=str(destination), format="png", replace=True, long_edge=720)
    with Image.open(destination) as photo:
        image = photo.convert("RGB")
    return image, result["digest"]


def summarize(image):
    rgb = np.asarray(image)
    white = rgb == 255
    # Luma in RGB8 code values. Compare output texture at the same crop and scale.
    y = rgb @ WEIGHTS
    return {
        "white_rgb_pct": round(float(np.all(white, axis=2).mean() * 100), 4),
        "any_channel_255_pct": round(float(np.any(white, axis=2).mean() * 100), 4),
        "mean_rgb": np.round(rgb.mean(axis=(0, 1)), 2).tolist(),
        "luma_p05_p95": np.round(np.percentile(y, (5, 95)), 2).tolist(),
        "mean_abs_neighbor_luma_delta": round(float(np.mean([
            np.abs(np.diff(y, axis=0)).mean(), np.abs(np.diff(y, axis=1)).mean(),
        ])), 4),
    }


def compare_formerly_white(baseline, candidate):
    mask = np.all(np.asarray(baseline) == 255, axis=2)
    if not mask.any():
        return None
    y = np.asarray(candidate) @ WEIGHTS
    horizontal = np.abs(np.diff(y, axis=1))[mask[:, 1:] & mask[:, :-1]]
    vertical = np.abs(np.diff(y, axis=0))[mask[1:, :] & mask[:-1, :]]
    neighbors = np.concatenate((horizontal, vertical))
    return {
        "pixels": int(mask.sum()),
        "candidate_luma_p05_p95": np.round(np.percentile(y[mask], (5, 95)), 2).tolist(),
        "neighbor_pairs": int(neighbors.size),
        "candidate_mean_abs_neighbor_luma_delta": (
            round(float(neighbors.mean()), 4) if neighbors.size else None
        ),
    }


def review(args):
    out = args.output.resolve()
    out.mkdir(parents=True)
    originals = ROOT / "tests/fixtures/segmentation-held-out/manifest.json"
    refs = {case["id"]: case for case in json.loads(originals.read_text())["cases"]}
    raw_cases = {case["file"]: case for case in json.loads((RAW / "manifest.json").read_text())["cases"]}
    reference_sources = {"camera-hair": "png", "earthrise": "jpg", "espresso-saucer": "png"}

    candidates = {"v1": args.baseline.resolve(), "v2": args.candidate.resolve()}
    provenance = {}
    for key, binary in candidates.items():
        (out / key).mkdir()
        provenance[key] = {
            "version": run([binary, "--version"], capture_output=True, text=True, check=True).stdout.strip(),
            "binary_sha256": sha256(binary),
        }

    sheet = Image.new("RGB", (1000, 38 + 201 * len(CASES)), "#f4f3ef")
    draw = ImageDraw.Draw(sheet)
    detail = Image.new("RGB", (1000, 38 + 154 * len(DETAILS)), "#f4f3ef")
    detail_draw = ImageDraw.Draw(detail)
    slots = [(key, ev) for ev in STOP_VALUES for key in candidates]
    for col, (key, ev) in enumerate(slots):
        label = f"{provenance[key]['version']}  |  {ev:+g} EV"
        draw.text((col * 250 + 10, 10), label, fill="#202321")
        detail_draw.text((col * 250 + 10, 10), label, fill="#202321")

    cases = {}
    for row, (filename, title, rois) in enumerate(CASES):
        name = Path(filename).stem
        if name in reference_sources:
            original = out / f"{name}.{reference_sources[name]}"
            verified_source(refs[name], original)
            source = out / filename
            reference_dng(original, source)
        else:
            location = args.raw_cache if raw_cases[filename].get("cache_only") else RAW
            source = (location / filename).resolve()
            if not source.is_file():
                raise SystemExit(f"Missing {source}. Run tests/fixtures/raw/fetch_large.py first.")
            verified_source(raw_cases[filename], source)

        stats = cases[name] = {"title": title, "source_sha256": sha256(source), "roi_xyxy": rois, "renders": {}}
        if name in reference_sources:
            stats["photographic_source_sha256"] = refs[name]["source_sha256"]
        top = 38 + row * 201
        draw.text((10, top), title, fill="#202321")
        lifted = {}
        for col, (key, ev) in enumerate(slots):
            image, digest = render(candidates[key], source, ev, out / key)
            print(f"Rendered {name} / {key} / {ev:+g} EV", flush=True)
            if ev == STOP_VALUES[-1]:
                lifted[key] = image.copy()
            if any(x2 > image.width or y2 > image.height for _, _, x2, y2 in rois.values()):
                raise ValueError(f"Crop lies outside {name} {image.size}")
            stats["renders"][f"{key}/{ev}"] = {
                "png_sha256": digest,
                "dimensions": image.size,
                "frame": summarize(image),
                "crops": {label: summarize(image.crop(rect)) for label, rect in rois.items()},
            }
            for index, (detail_name, label) in enumerate(DETAILS):
                if detail_name != name:
                    continue
                detail_top = 38 + index * 154
                detail_draw.text((10, detail_top), f"{title} / {label}", fill="#202321")
                crop = image.crop(rois[label])
                factor = min(220 / crop.width, 120 / crop.height)
                preview = crop.resize((round(crop.width * factor), round(crop.height * factor)),
                                      Image.Resampling.NEAREST)
                detail.paste(preview, (col * 250 + (250 - preview.width) // 2, detail_top + 21))
            image.thumbnail((232, 172), Image.Resampling.LANCZOS)
            sheet.paste(image, (col * 250 + (250 - image.width) // 2, top + 21))
        stats["formerly_white_at_1_25_ev"] = {
            "frame": compare_formerly_white(lifted["v1"], lifted["v2"]),
            "crops": {
                label: compare_formerly_white(lifted["v1"].crop(rect), lifted["v2"].crop(rect))
                for label, rect in rois.items()
            },
        }
    sheet.save(out / "contact-sheet.jpg", quality=90, subsampling=0)
    detail.save(out / "detail-sheet.jpg", quality=92, subsampling=0)
    (out / "measurements.json").write_text(json.dumps({"binaries": provenance, "cases": cases}, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path, help="Quanta 1.0.1 binary")
    parser.add_argument("candidate", type=Path, help="Quanta 2.0.0 binary")
    parser.add_argument("output", type=Path, help="new output directory")
    parser.add_argument("--raw-cache", type=Path, required=True, help="large RAW conformance cache")
    review(parser.parse_args())
