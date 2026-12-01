#!/usr/bin/env python3
"""Qualify native-scale retouch with known clean pixels held out of each repair."""

import argparse
import json
from math import hypot, log2
from pathlib import Path

import numpy as np
from PIL import Image

from fixtures import Project, node, union

HERE = Path(__file__).resolve().parent
ARCHIVE = HERE.parent / "3.3.0" / "remove.png"


def save_rgb(pixels, path):
    Image.fromarray(pixels.astype(np.uint8), "RGB").save(path)


def brush_footprint(shape, points, radius):
    yy, xx = np.indices(shape, dtype=float)
    xx += 0.5
    yy += 0.5
    result = np.zeros(shape, dtype=bool)
    segments = zip(points, points[1:]) if len(points) > 1 else [(points[0], points[0])]
    for (x0, y0), (x1, y1) in segments:
        dx, dy = x1 - x0, y1 - y0
        length = dx * dx + dy * dy
        along = np.clip(((xx - x0) * dx + (yy - y0) * dy) / length, 0, 1) if length else 0
        result |= (xx - x0 - along * dx) ** 2 + (yy - y0 - along * dy) ** 2 <= radius ** 2
    return result


def clean_decoded(path):
    return np.asarray(Image.open(path).convert("RGB"), dtype=np.int16)


def evaluate(name, pixels, clean, target):
    pixel_error = np.abs(pixels - clean)
    return {
        "mae": round(float(pixel_error[target].mean()), 4),
        "gradient_rms_ratio": round(gradient_rms(pixels, target) / gradient_rms(clean, target), 4),
        "method": name,
    }


def gradient_rms(rgb, mask):
    values = []
    for axis in [0, 1]:
        gradient = np.diff(rgb.astype(float), axis=axis)
        pair = mask[1:, :] & mask[:-1, :] if axis == 0 else mask[:, 1:] & mask[:, :-1]
        values.append(gradient[pair].ravel())
    return np.sqrt(np.square(np.concatenate(values)).mean())


def run_revision(project, edits, method, clean, damaged, target):
    revision = project.apply(project.head, edits)
    receipt = project.export(revision, method)
    preview = project.render(revision)
    pixels = clean_decoded(receipt["destination"])
    exposed = clean_decoded(preview["preview"]["path"])
    assert preview["pixel_digest"] == receipt["pixel_digest"]
    assert np.array_equal(exposed, pixels)
    assert np.array_equal(pixels[~target], damaged[~target])
    return {**evaluate(method, pixels, clean, target), "pixel_digest": receipt["pixel_digest"]}


def wide_case(archive, output, baseline, candidate, name, top, height, rect, guides):
    damaged = np.asarray(archive.crop((24, top, 364, top + height)), dtype=np.int16)
    clean = np.asarray(archive.crop((728, top, 1068, top + height)), dtype=np.int16)
    x, y, width, length = rect
    target = np.zeros(damaged.shape[:2], dtype=bool)
    target[y:y + length, x:x + width] = True
    result = [evaluate("occluded", damaged, clean, target)]
    directory = output / name
    directory.mkdir()
    source = directory / "occluded.png"
    save_rgb(damaged, source)
    save_rgb(clean, directory / "clean.png")
    for label, binary in [("6.2.0 remove", baseline), ("candidate remove", candidate)]:
        project = Project(binary, directory / label.split()[0], source)
        frame = project.render(project.head)["frame"]["id"]
        mask = project.mask(frame, type="rectangle", x=x, y=y, width=width, height=length)
        result.append(run_revision(project, [node("remove", "remove", mask=mask, version=2,
                                                 frame=frame, guides=guides)], label, clean, damaged, target))
    assert result[1]["pixel_digest"] == result[2]["pixel_digest"]
    return result


def fine_case(output, baseline, candidate, name, clean, marks, color):
    shape = clean.shape[:2]
    target = np.zeros(shape, dtype=bool)
    damaged = clean.copy()
    for points, radius, _ in marks:
        damage = brush_footprint(shape, points, radius - 0.4)
        damaged[damage] = color
        target |= brush_footprint(shape, points, radius)
    directory = output / name
    directory.mkdir()
    source = directory / "occluded.png"
    save_rgb(damaged, source)
    save_rgb(clean, directory / "clean.png")
    result = [evaluate("occluded", damaged, clean, target)]
    for label, kind, binary in [("6.2.0", "clone", baseline), ("candidate", "repair", candidate)]:
        project = Project(binary, directory / label, source)
        frame = project.render(project.head)["frame"]["id"]
        masks, clones = [], []
        for index, (points, radius, (dx, dy)) in enumerate(marks):
            mask = project.mask(frame, type="brush", points=points, radius=radius)
            masks.append(mask)
            xs, ys = zip(*points)
            rx, ry = (max(xs) - min(xs)) / 2, (max(ys) - min(ys)) / 2
            x, y = min(xs) + rx, min(ys) + ry
            clones.append(node(f"clone_{index}", "clone", mask=mask, frame=frame, source=[x + dx, y + dy],
                               target=[x, y], sample_revision="upstream", radius=hypot(rx, ry) + radius))
        combined = union(project, frame, masks)
        if kind == "clone":
            result.append(run_revision(project, clones, "clone", clean, damaged, target))
            result.append(run_revision(project, [node("remove", "remove", mask=combined, version=2)],
                                       "remove", clean, damaged, target))
        else:
            result.append(run_revision(project, [node("repair", "repair", mask=combined)],
                                       "repair", clean, damaged, target))
    return result


def blemish(output, candidate, clean):
    height, width = clean.shape[:2]
    yy, xx = np.indices((height, width), dtype=float)
    cx, cy, rx, ry, feather = 157, 177, 22, 17, 8
    distance = (1 - np.hypot((xx + 0.5 - cx) / rx, (yy + 0.5 - cy) / ry)) * ry
    coverage = np.clip(0.5 + distance / (2 * feather), 0, 1)
    target = coverage > 0
    gain = 1.35
    srgb = clean / 255
    linear = np.where(srgb <= .04045, srgb / 12.92, ((srgb + .055) / 1.055) ** 2.4)
    linear /= 1 + ((gain - 1) * coverage)[:, :, None]
    srgb = np.where(linear <= .0031308, linear * 12.92, 1.055 * linear ** (1 / 2.4) - .055)
    damaged = np.rint(srgb * 255).astype(np.int16)
    directory = output / "knit-blemish"
    directory.mkdir()
    source = directory / "occluded.png"
    save_rgb(damaged, source)
    save_rgb(clean, directory / "clean.png")
    project = Project(candidate, directory / "candidate", source)
    frame = project.render(project.head)["frame"]["id"]
    mask = project.mask(frame, type="ellipse", x=cx - rx, y=cy - ry, width=2 * rx, height=2 * ry,
                        feather=feather)
    return [evaluate("occluded", damaged, clean, target),
            run_revision(project, [node("tone", "exposure", mask=mask, ev=log2(gain))],
                         "exposure", clean, damaged, target)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path, help="Quanta 6.2.0 CLI")
    parser.add_argument("candidate", type=Path, help="Quanta CLI built from the checkout")
    parser.add_argument("output", type=Path, help="Fresh output directory")
    parser.add_argument("--skip-wide", action="store_true")
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir()
    baseline, candidate = args.baseline, args.candidate
    archive = Image.open(ARCHIVE).convert("RGB")
    report = {}
    if not args.skip_wide:
        report["beam"] = wide_case(archive, output, baseline, candidate, "beam", 131, 510,
                                   (142, 45, 56, 430), [[[111, 124], [231, 124]],
                                   [[111, 266], [231, 272]], [[111, 292], [231, 299]]])
        report["zipper"] = wide_case(archive, output, baseline, candidate, "zipper", 727, 880,
                                     (130, 40, 78, 800), [[[94, 296], [240, 307]],
                                     [[94, 330], [240, 341]]])
    rock = np.asarray(archive.crop((728, 131, 1068, 431)), dtype=np.int16)
    knit = np.asarray(archive.crop((728, 727, 1068, 1127)), dtype=np.int16)
    report["jetty_scratch"] = fine_case(output, baseline, candidate, "jetty-scratch", rock,
                                        [([(145.5, 80.5), (155.5, 285.5)], 1.8, (11, 0))], [66, 31, 39])
    report["rock_scratch"] = fine_case(output, baseline, candidate, "rock-scratch", rock,
                                       [([(177.5, 149.5), (238.5, 152.5)], 1.8, (0, 9))], [33, 27, 41])
    report["knit_scratch"] = fine_case(output, baseline, candidate, "knit-scratch", knit,
                                       [([(163.5, 263.5), (158.5, 352.5)], 2.1, (15, 0))], [198, 184, 143])
    spots = [([(80.5, 78.5)], 4.6, (12, 0)), ([(264.5, 225.5)], 4.6, (12, 0)),
             ([(299.5, 263.5)], 4.6, (-12, 0))]
    for name, clean in [("jetty", rock), ("knit", knit)]:
        report[name + "_spots"] = fine_case(output, baseline, candidate, name + "-spots",
                                             clean, spots, [27, 22, 11])
    report["knit_blemish"] = blemish(output, candidate, knit)
    (output / "controlled.json").write_text(json.dumps(report, indent=2) + "\n")
    for name in ("jetty_scratch", "rock_scratch"):
        _, clone, remove, repair = report[name]
        assert repair["mae"] < min(clone["mae"], remove["mae"])
    for name in ("jetty_spots", "knit_spots"):
        damaged, _, _, repair = report[name]
        assert repair["mae"] < damaged["mae"] * 0.5
    _, exposure = report["knit_blemish"]
    assert exposure["mae"] < 0.2
    assert 0.98 < exposure["gradient_rms_ratio"] < 1.02


if __name__ == "__main__":
    main()
