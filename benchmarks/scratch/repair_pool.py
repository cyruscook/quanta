"""Compare explicitly selected scratch proposals and manual marks through Quanta Repair."""

import argparse
import hashlib
import json
from pathlib import Path
import sys

import numpy as np

from evaluate import FINE_RETOUCH, MANIFEST, POOL, image_rgb

sys.path.insert(0, str(FINE_RETOUCH))
from fixtures import Project, node, union
from pool import apply_marks


def proposal_coverage(proposals, requested, shape):
    height, width = shape
    by_id = {proposal["id"]: proposal for proposal in proposals}
    if len(by_id) != len(proposals) or set(requested) - by_id.keys():
        raise ValueError("Unknown or repeated proposal ID in the receipt")
    if len(requested) != len(set(requested)):
        raise ValueError("Repeated acceptance")
    coverage = np.zeros(shape, dtype=bool)
    for number in requested:
        proposal = by_id[number]
        x, y, w, h = proposal["rect"]
        if min(x, y) < 0 or min(w, h) <= 0 or x + w > width or y + h > height:
            raise ValueError(f"Outside-frame proposal {number}")
        if proposal["coverage"]["layout"] != "row-major":
            raise ValueError(f"Unsupported coverage layout for proposal {number}")
        local = np.zeros(w * h, dtype=bool)
        previous_stop = 0
        for start, length in proposal["coverage"]["inside_runs"]:
            stop = start + length
            if start < previous_stop or length <= 0 or stop > len(local):
                raise ValueError(f"Invalid coverage run in proposal {number}")
            local[start:stop] = True
            previous_stop = stop
        if not local.any():
            raise ValueError(f"Empty coverage in proposal {number}")
        coverage[y:y + h, x:x + w] |= local.reshape(h, w)
    return coverage


def rectangles(coverage):
    # Coalesce identical horizontal runs in adjacent rows before submitting geometry.
    active = {}
    height = len(coverage)
    for y, row in enumerate(coverage):
        edges = np.flatnonzero(np.diff(np.r_[False, row, False]))
        spans = {(int(x), int(stop)) for x, stop in zip(edges[::2], edges[1::2])}
        for x, stop in sorted(active.keys() - spans):
            start = active.pop((x, stop))
            yield x, start, stop - x, y - start
        for span in spans:
            active.setdefault(span, y)
    for (x, stop), start in sorted(active.items()):
        yield x, start, stop - x, height - start


def run(args):
    receipt = json.loads(args.proposals.read_text())
    expected = MANIFEST["pool"]
    if (
        receipt["version"] != 1
        or receipt["source_sha256"] != expected["source_sha256"]
        or hashlib.sha256(POOL.read_bytes()).hexdigest() != expected["source_sha256"]
        or receipt["frame"]["crop_origin"] != expected["crop_origin"]
        or receipt["frame"]["size"] != expected["crop_size"]
    ):
        raise ValueError("Proposal receipt has a different source or frame")
    x, y = expected["crop_origin"]
    width, height = expected["crop_size"]
    crop = image_rgb(POOL)[y:y + height, x:x + width]
    if hashlib.sha256(crop.tobytes()).hexdigest() != receipt["frame"]["rgb8_sha256"]:
        raise ValueError("Proposal receipt pixels differ from the source grid")
    target = proposal_coverage(receipt["proposals"], args.accept, (height, width))
    manual_marks = json.loads((FINE_RETOUCH / "pool-marks.json").read_text())
    reviewed = {mark["id"]: {**mark, **mark.get("reviewed", {})} for mark in manual_marks}
    manual = [reviewed[mark] for mark in args.manual]

    project = Project(args.cli, args.output, POOL)
    cropped = project.apply(project.head, [
        node("same_native_crop", "crop", x=x, y=y, width=width, height=height),
    ])
    frame = project.render(cropped, long_edge=width)["frame"]["id"]
    masks = [
        project.mask(frame, type="rectangle", x=left, y=top, width=w, height=h, feather=0)
        for left, top, w, h in rectangles(target)
    ]
    suggested_repair = project.apply(cropped, [
        node("accepted_proposals", "repair", mask=union(project, frame, masks)),
    ])
    manual_repair = apply_marks(project, cropped, frame, manual, "repair")

    for revision, name in (
        (cropped, "before"), (suggested_repair, "accepted"), (manual_repair, "manual"),
    ):
        project.export(revision, name)
    original = image_rgb(args.output / "before.png")
    accepted = image_rgb(args.output / "accepted.png")
    manual = image_rgb(args.output / "manual.png")
    changed = (original != accepted).any(axis=2)
    outside = np.count_nonzero(changed & ~target)
    summary = {
        "frame": frame,
        "graph_sha256": receipt["graph_sha256"],
        "proposal_ids": args.accept,
        "manual_mark_ids": args.manual,
        "accepted_changed_pixels": int(np.count_nonzero(changed)),
        "manual_changed_pixels": int(np.count_nonzero((original != manual).any(axis=2))),
        "accepted_changed_pixels_outside_coverage": int(outside),
        "head_unchanged": project.call("describe")["head"] == project.head,
    }
    (args.output / "repair-comparison.json").write_text(json.dumps(summary, indent=2) + "\n")
    if outside or not summary["head_unchanged"]:
        raise RuntimeError("Repair test changed pixels outside acceptance or changed the saved head")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("proposals", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--accept", type=int, action="append", required=True)
    parser.add_argument("--manual", action="append", required=True)
    run(parser.parse_args())
