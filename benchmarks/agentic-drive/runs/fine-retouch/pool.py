#!/usr/bin/env python3
"""Recreate the 6.2.0 pool edit, revised marks and fine repair from the scan."""

import argparse
import json
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

from fixtures import Project, node, union

HERE = Path(__file__).resolve().parent
CASE = HERE.parents[1] / "cases" / "photo-02"
CURVE = [
    (0, 0), (24, 2), (35, 10), (45, 20), (60, 41), (75, 62), (90, 83), (105, 100),
    (120, 119), (135, 136), (150, 154), (170, 177), (195, 203), (215, 222),
    (230, 235), (245, 244), (255, 255),
]


def linear(code):
    encoded = code / 255
    return encoded / 12.92 if encoded <= 0.04045 else ((encoded + 0.055) / 1.055) ** 2.4


def grade(project):
    cropped = project.apply(project.head, [
        node("retain_full_height", "crop", x=299, y=0, width=2440, height=1830),
    ])
    frame = project.render(cropped, long_edge=2440)["frame"]["id"]

    def polygon(points, feather):
        points = [[min(x, 2439.9), min(y, 1829.9)] for x, y in points]
        return project.mask(frame, type="polygon", points=points, feather=feather)

    water = polygon([
        [0, 1155], [810, 1097], [1510, 1110], [2440, 1155], [2440, 1830],
        [2200, 1827], [1000, 1603], [0, 1375],
    ], 17)
    right = polygon([[1050, 1220], [2440, 1160], [2440, 1830], [2220, 1830], [1050, 1540]], 200)
    sky = polygon([[0, 0], [2440, 0], [2440, 878], [1840, 880], [1050, 747], [0, 625]], 70)
    graded = project.apply(cropped, [
        node("film_contrast", "tone_curve", points=[[linear(x), linear(y)] for x, y in CURVE]),
        node("pool_cyan", "rgb_matrix", mask=water, gains=[0.996, 1.012, 0.937]),
        node("right_pool_cyan", "rgb_matrix", mask=right, gains=[0.921, 0.992, 0.918]),
        node("neutral_clouds", "rgb_matrix", mask=sky, gains=[0.995, 1.009, 1.004]),
    ])
    return graded, frame, right


def apply_marks(project, revision, frame, marks, method):
    masks, edits = [], []
    for mark in marks:
        radius = mark["radius"]
        points = [[x + 0.5, y + 0.5] for x, y in mark["points"]]
        target = project.mask(frame, type="brush", points=points, radius=radius, feather=1.1)
        masks.append(target)
        if method == "clone":
            xs, ys = zip(*points)
            rx, ry = (max(xs) - min(xs)) / 2, (max(ys) - min(ys)) / 2
            cx, cy = min(xs) + rx, min(ys) + ry
            dx, dy = mark["donor"]
            edits.append(node(mark["id"], "clone", mask=target, frame=frame, source=[cx + dx, cy + dy],
                              target=[cx, cy], sample_revision="upstream", radius=((rx**2 + ry**2)**0.5 + radius)))
    if method == "repair":
        edits.append(node("scan_repair", "repair", mask=union(project, frame, masks)))
    return project.apply(revision, edits)


def review_sheet(output):
    columns = [
        ("Graded input", "baseline/graded.png"),
        ("6.2 first marks", "baseline/initial-clone.png"),
        ("6.2 reviewed marks", "baseline/reviewed-clone.png"),
        ("Repair first marks", "candidate/initial-repair.png"),
        ("Repair reviewed marks", "candidate/reviewed-repair.png"),
    ]
    rows = [
        ("Cloud loop", (711, 438, 854, 576)),
        ("Right curl", (2057, 267, 2136, 334)),
        ("Surf strand", (2155, 963, 2231, 1021)),
        ("Pool speck", (1971, 1674, 1999, 1701)),
    ]
    font = ImageFont.load_default(size=15)
    cell, top = 171, 34
    height = top + sum(bottom - upper + 26 for _, (_, upper, _, bottom) in rows)
    sheet = Image.new("RGB", (cell * len(columns) + 12, height), "#171a1d")
    draw = ImageDraw.Draw(sheet)
    for column, (label, path) in enumerate(columns):
        x, y = 12 + column * cell, top
        draw.text((x, 11), label, fill="white", font=font)
        with Image.open(output / path) as image:
            for row, crop in rows:
                if column == 0:
                    draw.text((x, y), row, fill="#c5cbd0", font=font)
                tile = image.crop(crop)
                sheet.paste(tile, (x, y + 20))
                y += tile.height + 26
    sheet.save(output / "pool-crops.png")


def run(baseline_binary, candidate_binary, output):
    marks = json.loads((HERE / "pool-marks.json").read_text())
    reviewed = [{**mark, **mark.get("reviewed", {})} for mark in marks]
    source = CASE / "photo-02-source.jpg"
    baseline = Project(baseline_binary, output / "baseline", source)
    graded, frame, right = grade(baseline)
    results = {"graded": baseline.export(graded, "graded")}
    cloned = apply_marks(baseline, graded, frame, marks, "clone")
    results["initial_clone"] = baseline.export(cloned, "initial-clone")
    clone_reviewed = apply_marks(baseline, graded, frame, reviewed, "clone")
    results["reviewed_clone"] = baseline.export(clone_reviewed, "reviewed-clone")
    baseline.save(clone_reviewed)

    candidate = Project(candidate_binary, output / "candidate", source)
    graded, frame, right = grade(candidate)
    for name, traces in [("initial_repair", marks), ("reviewed_repair", reviewed)]:
        repaired = apply_marks(candidate, graded, frame, traces, "repair")
        results[name] = candidate.export(repaired, name.replace("_", "-"))
    candidate.save(repaired)
    candidate.export(repaired, "reviewed-repair", format="jpeg", jpeg_quality=95)
    follow_up = candidate.apply(repaired, [
        node("bluer_right_pool", "rgb_matrix", mask=right, gains=[1.0, 0.998, 1.047]),
    ])
    results["follow_up"] = candidate.export(follow_up, "follow-up", format="jpeg", jpeg_quality=95)
    report = {
        name: {key: receipt[key] for key in ("revision", "pixel_digest", "digest", "width", "height")}
        for name, receipt in results.items()
    }
    (output / "pool.json").write_text(json.dumps(report, indent=2) + "\n")
    review_sheet(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path, help="Quanta 6.2.0 CLI")
    parser.add_argument("candidate", type=Path, help="Quanta CLI built from the checkout")
    parser.add_argument("output", type=Path, help="Fresh output directory")
    args = parser.parse_args()
    args.output.mkdir()
    run(args.baseline, args.candidate, args.output.resolve())
