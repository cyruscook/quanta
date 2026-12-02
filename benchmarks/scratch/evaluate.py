"""Measure defect proposals on immutable scans without changing source pixels."""

import argparse
from collections import Counter
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import time

import numpy as np
import onnxruntime as ort
from PIL import Image, ImageDraw, ImageOps
from scipy import ndimage as ndi
from scipy.sparse import csr_matrix
from scipy.sparse.csgraph import maximum_bipartite_matching

HERE = Path(__file__).resolve().parent
FINE_RETOUCH = HERE.parent / "agentic-drive/runs/fine-retouch"
POOL = HERE.parent / "agentic-drive/cases/photo-02/photo-02-source.jpg"
MANIFEST = json.loads((HERE / "corpus.json").read_text())
GATES = json.loads((HERE / "gates.json").read_text())
MATCH = GATES["matching"]
COMPONENT_CONNECTIVITY = np.ones((3, 3), dtype=bool)
TILE = 128
HALO = 16


@dataclass
class Region:
    name: str
    x: int
    y: int
    coverage: np.ndarray
    endpoints: tuple = ()

    @property
    def slices(self):
        height, width = self.coverage.shape
        return np.s_[self.y:self.y + height, self.x:self.x + width]


def image_rgb(path):
    with Image.open(path) as image:
        return np.asarray(ImageOps.exif_transpose(image).convert("RGB"))


def read_asset(root, record, key):
    asset = record[key]
    path = root / record["corpus"] / asset["name"]
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != asset["sha256"]:
        raise ValueError(f"Dataset checksum mismatch for {path}")
    return path


def infer_rgb(session, rgb):
    height, width = rgb.shape[:2]
    stride = TILE - HALO * 2
    bottom = (-height) % stride
    right = (-width) % stride
    padded = np.pad(rgb, [(HALO, HALO + bottom), (HALO, HALO + right), (0, 0)], mode="edge")
    confidence = np.empty((height, width), dtype=np.float32)
    for y in range(0, height, stride):
        for x in range(0, width, stride):
            tile = padded[y:y + TILE, x:x + TILE].transpose(2, 0, 1)
            tile = np.ascontiguousarray(tile[None], dtype=np.float32) / 255
            actual = session.run(["confidence"], {"srgb": tile})[0][0, 0]
            h, w = min(stride, height - y), min(stride, width - x)
            confidence[y:y + h, x:x + w] = actual[HALO:HALO + h, HALO:HALO + w]
    if not np.isfinite(confidence).all():
        raise ValueError("Model produced invalid confidence")
    return confidence


def difference_of_gaussians(rgb):
    # Named no-training baseline using local luma curvature.
    luma = rgb.astype(np.float32) @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32) / 255
    return np.abs(ndi.gaussian_filter(luma, 0.75) - ndi.gaussian_filter(luma, 2.0))


def components(coverage):
    labels, count = ndi.label(coverage, structure=COMPONENT_CONNECTIVITY)
    areas = np.bincount(labels.ravel(), minlength=count + 1)
    keep = areas >= MATCH["component_area_min_pixels"]
    keep[0] = False
    index = np.cumsum(keep) * keep
    labels = index.astype(np.int32)[labels]
    areas = np.insert(areas[keep], 0, 0)
    return labels, areas


def brush_marks(marks, shape):
    height, width = shape
    regions = []
    for mark in marks:
        points = mark["points"]
        radius = mark["radius"]
        xy = list(map(tuple, points))
        xs, ys = zip(*xy)
        x = max(0, int(np.floor(min(xs) - radius)))
        y = max(0, int(np.floor(min(ys) - radius)))
        right = min(width, int(np.ceil(max(xs) + radius)) + 1)
        bottom = min(height, int(np.ceil(max(ys) + radius)) + 1)
        image = Image.new("1", (right - x, bottom - y))
        draw = ImageDraw.Draw(image)
        translated = [(a - x, b - y) for a, b in xy]
        if len(translated) > 1:
            draw.line(translated, fill=1, width=round(2 * radius + 1), joint="curve")
        for a, b in translated:
            draw.ellipse((a - radius, b - radius, a + radius, b + radius), fill=1)
        endpoints = (xy[0], xy[-1]) if len(xy) > 1 else ()
        regions.append(Region(mark["id"], x, y, np.asarray(image), endpoints))
    return regions


def annotation_regions(annotations, grid, shape):
    height, width = shape
    sx, sy = width / grid[0], height / grid[1]
    regions = []
    for name, annotation in annotations.items():
        points = [
            (min(width - 1, round(p["x"] * sx)), min(height - 1, round(p["y"] * sy)))
            for p in annotation["points"]
        ]
        if not points:
            raise ValueError(f"Annotation {name} is empty")
        xs, ys = zip(*points)
        x, y = min(xs), min(ys)
        image = Image.new("1", (max(xs) + 1 - x, max(ys) + 1 - y))
        translated = [(a - x, b - y) for a, b in points]
        ImageDraw.Draw(image).polygon(translated, fill=1)
        regions.append(Region(f'{annotation["label"]["name"]}/{name}', x, y, np.asarray(image)))
    return regions


def paired_regions(damaged, restored):
    if damaged.shape != restored.shape:
        raise ValueError("Paired photographs have different dimensions")
    difference = np.abs(damaged.astype(np.int16) - restored).max(axis=2)
    labels, _ = components(difference >= MATCH["paired_rgb_absolute_threshold"])
    return [
        Region(str(index), xs.start, ys.start, labels[ys, xs] == index)
        for index, (ys, xs) in enumerate(ndi.find_objects(labels), 1)
    ]


def matched_regions(prediction, areas, references):
    rows, columns = [], []
    for index, region in enumerate(references):
        overlaps = prediction[region.slices][region.coverage]
        hits, intersections = np.unique(overlaps[overlaps != 0], return_counts=True)
        unions = areas[hits] + np.count_nonzero(region.coverage) - intersections
        eligible = hits[intersections / unions >= MATCH["proposal_iou_min"]]
        rows.extend([index] * len(eligible))
        columns.extend(eligible - 1)
    edges = csr_matrix((np.ones(len(rows)), (rows, columns)), shape=(len(references), len(areas) - 1))
    return maximum_bipartite_matching(edges, perm_type="column") + 1


def covered_endpoint(labels, x, y):
    radius = MATCH["endpoint_tolerance_native_pixels"]
    height, width = labels.shape
    x0, x1 = max(0, x - radius), min(width, x + radius + 1)
    y0, y1 = max(0, y - radius), min(height, y + radius + 1)
    distances = (np.arange(y0, y1)[:, None] - y) ** 2 + (np.arange(x0, x1) - x) ** 2
    return np.any((labels[y0:y1, x0:x1] > 0) & (distances <= radius * radius))


def measure(labels, areas, references):
    matched = matched_regions(labels, areas, references)
    endpoints, missed_endpoints, extensions = 0, 0, 0
    missed_marks = []
    classes = {}
    for region, hit in zip(references, matched):
        kind = region.name.split("/")[0]
        if "/" in region.name:
            entry = classes.setdefault(kind, Counter())
            entry["labeled"] += 1
            entry["matched"] += int(hit > 0)
        misses = sum(
            not covered_endpoint(labels, x, y) for x, y in region.endpoints
        )
        endpoints += len(region.endpoints)
        missed_endpoints += misses
        if hit == 0:
            missed_marks.append(region.name)
        elif misses or np.count_nonzero(labels[region.slices][region.coverage] == hit) < 0.6 * region.coverage.sum():
            extensions += 1
    proposals = len(areas) - 1
    true_positives = np.count_nonzero(matched)
    pixels = labels.size
    return {
        "pixels": pixels,
        "proposals": proposals,
        "labels": len(references),
        "matched": int(true_positives),
        "false_proposals": int(proposals - true_positives),
        "precision": true_positives / proposals if proposals else None,
        "recall": true_positives / len(references) if references else None,
        "false_proposals_per_megapixel": (proposals - true_positives) * 1e6 / pixels,
        "trace_ends": endpoints,
        "missed_trace_ends": int(missed_endpoints),
        "missed_trace_ends_fraction": missed_endpoints / endpoints if endpoints else None,
        "estimated_add_regions": len(missed_marks),
        "estimated_extend_regions": extensions,
        "missed_pool_marks": missed_marks if endpoints else [],
        "matched_pool_marks": {
            region.name: int(hit) for region, hit in zip(references, matched) if hit > 0
        } if endpoints else {},
        "annotation_classes": classes,
    }


def write_pool_candidates(output, labels, confidence, rgb, graph_digest, threshold):
    proposals = []
    for number, (ys, xs) in enumerate(ndi.find_objects(labels), 1):
        coverage = labels[ys, xs] == number
        flat = coverage.ravel()
        boundaries = np.flatnonzero(np.diff(np.r_[False, flat, False]))
        spans = [[int(start), int(stop - start)] for start, stop in zip(boundaries[::2], boundaries[1::2])]
        average = confidence[ys, xs][coverage].mean()
        proposals.append({
            "id": number, "confidence": float(average),
            "rect": [xs.start, ys.start, xs.stop - xs.start, ys.stop - ys.start],
            "coverage": {"layout": "row-major", "inside_runs": spans},
        })
    receipt = {
        "version": 1,
        "source_sha256": MANIFEST["pool"]["source_sha256"],
        "graph_sha256": graph_digest,
        "proposal_threshold": threshold,
        "frame": {
            "size": MANIFEST["pool"]["crop_size"],
            "crop_origin": MANIFEST["pool"]["crop_origin"],
            "rgb8_sha256": hashlib.sha256(rgb.tobytes()).hexdigest(),
        },
        "proposals": proposals,
    }
    (output / "pool-proposals.json").write_text(json.dumps(receipt, indent=2) + "\n")
    overlay = rgb.copy()
    overlay[labels > 0] = [248, 80, 105]
    Image.fromarray(overlay).save(output / "pool-coverage.png")


def score_thresholds(development, thresholds):
    scores = []
    for threshold in thresholds:
        matched = proposals = references = 0
        for confidence, regions in development:
            labels, areas = components(confidence >= threshold)
            matched += np.count_nonzero(matched_regions(labels, areas, regions))
            proposals += len(areas) - 1
            references += len(regions)
        denominator = proposals + references
        f1 = 2 * matched / denominator if denominator else 0
        scores.append({
            "threshold": threshold, "f1": f1, "matched": int(matched), "proposals": proposals,
            "labels": references,
        })
    best = max(scores, key=lambda score: (score["f1"], score["threshold"]))
    return best["threshold"], scores


def load_session(graph):
    options = ort.SessionOptions()
    options.intra_op_num_threads = 1
    options.inter_op_num_threads = 1
    return ort.InferenceSession(graph, options, providers=["CPUExecutionProvider"])


def aggregate(results):
    matched = sum(row["matched"] for row in results)
    proposals = sum(row["proposals"] for row in results)
    labs = sum(row["labels"] for row in results)
    pixels = sum(row["pixels"] for row in results)
    return {
        "originals": len(results), "matched": matched, "proposals": proposals, "labels": labs, "pixels": pixels,
        "precision": matched / proposals if proposals else None,
        "recall": matched / labs if labs else None,
        "false_proposals_per_megapixel": (proposals - matched) * 1e6 / pixels,
    }


def quality_gates(report):
    limits = GATES["quality"]
    evaluated = {}

    def measured(name, value):
        limit = limits[name]
        passed = value is not None and (value >= limit if name.endswith("_min") else value <= limit)
        evaluated[name] = {"observed": value, "threshold": limit, "passed": bool(passed)}

    for split in ("annotated_test", "paired_test"):
        stats = report[split]["candidate"]
        measured(split + "_precision_min", stats["precision"])
        measured(split + "_recall_min", stats["recall"])
        measured(split + "_false_proposals_per_megapixel_max", stats["false_proposals_per_megapixel"])
    hard_negative_rates = []
    for row in report["results"]:
        if row["split"] == "manual_test":
            measured("manual_test_endpoint_miss_fraction_max", row["candidate"]["missed_trace_ends_fraction"])
        elif row["split"] == "clean_restored_scan":
            measured("clean_restored_scan_proposals_per_megapixel_max", row["candidate"]["false_proposals_per_megapixel"])
        elif row["split"] == "hard_negative_test":
            hard_negative_rates.append(row["candidate"]["false_proposals_per_megapixel"])
    measured("hard_negative_test_proposals_per_megapixel_max_per_original", max(hard_negative_rates))
    return evaluated


def evaluate(args):
    session = load_session(args.graph)
    development = {"candidate": [], "dog": []}
    for record in MANIFEST["originals"]:
        if record["split"] != "development":
            continue
        rgb = image_rgb(read_asset(args.cache, record, "damaged"))
        evidence = paired_regions(rgb, image_rgb(read_asset(args.cache, record, "restored")))
        development["candidate"].append((infer_rgb(session, rgb), evidence))
        development["dog"].append((difference_of_gaussians(rgb), evidence))
    thresholds = {}
    scores = {}
    for model, search in (
        ("candidate", GATES["proposal_thresholds_for_development"]),
        ("dog", [0.012, 0.018, 0.026, 0.035, 0.05, 0.08]),
    ):
        thresholds[model], scores[model] = score_thresholds(development[model], search)
    del development
    report = {"graph_sha256": hashlib.sha256(args.graph.read_bytes()).hexdigest(), "thresholds": thresholds, "development": scores, "results": []}
    args.output.mkdir(parents=True, exist_ok=True)

    def run(name, split, rgb, references):
        row = {"id": name, "split": split}
        before = hashlib.sha256(rgb.tobytes()).hexdigest() if split == "manual_test" else None
        for model, scorer in (("candidate", lambda: infer_rgb(session, rgb)), ("dog", lambda: difference_of_gaussians(rgb))):
            started = time.perf_counter()
            confidence = scorer()
            elapsed = time.perf_counter() - started
            labels, areas = components(confidence >= thresholds[model])
            row[model] = {"inference_seconds": elapsed, **measure(labels, areas, references)}
            if split == "manual_test" and model == "candidate":
                write_pool_candidates(args.output, labels, confidence, rgb, report["graph_sha256"], thresholds[model])
        if before is not None:
            row["input_pixels_unchanged"] = hashlib.sha256(rgb.tobytes()).hexdigest() == before
        report["results"].append(row)
        (args.output / "results-in-progress.json").write_text(json.dumps(report, indent=2) + "\n")
        print(f"{name}: {row['candidate']['matched']}/{row['candidate']['labels']} matched across {row['candidate']['proposals']} proposals", flush=True)

    if hashlib.sha256(POOL.read_bytes()).hexdigest() != MANIFEST["pool"]["source_sha256"]:
        raise ValueError("Pool scan checksum mismatch")
    source = image_rgb(POOL)
    x, y = MANIFEST["pool"]["crop_origin"]
    width, height = MANIFEST["pool"]["crop_size"]
    pool = source[y:y + height, x:x + width]
    marks = json.loads((FINE_RETOUCH / "pool-marks.json").read_text())
    reviewed = [{**mark, **mark.get("reviewed", {})} for mark in marks]
    references = brush_marks(reviewed, pool.shape[:2])
    run(MANIFEST["pool"]["id"], "manual_test", pool, references)
    baseline = np.zeros(pool.shape[:2], dtype=bool)
    for mark in brush_marks(marks, pool.shape[:2]):
        baseline[mark.slices] |= mark.coverage
    report["pool_initial_manual"] = measure(*components(baseline), references)

    for record in MANIFEST["originals"]:
        split = record["split"]
        if split == "annotated_test":
            rgb = image_rgb(read_asset(args.cache, record, "damaged"))
            annotations = json.loads(read_asset(args.cache, record, "labels").read_text())
            grid = record.get("annotation_grid", rgb.shape[:2][::-1])
            run(record["id"], split, rgb, annotation_regions(annotations, grid, rgb.shape[:2]))
        elif split == "paired_test":
            rgb = image_rgb(read_asset(args.cache, record, "damaged"))
            restored = image_rgb(read_asset(args.cache, record, "restored"))
            run(record["id"], split, rgb, paired_regions(rgb, restored))
            if record["id"] == "ektachrome100_135_1":
                run(record["id"] + "-restored", "clean_restored_scan", restored, [])
        elif split == "hard_negative_test":
            rgb = image_rgb(read_asset(args.cache, record, "clean"))
            run(record["id"], split, rgb, [])

    for split in ("annotated_test", "paired_test"):
        report[split] = {
            model: aggregate([row[model] for row in report["results"] if row["split"] == split])
            for model in thresholds
        }
    report["quality_gates"] = quality_gates(report)
    (args.output / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    (args.output / "results-in-progress.json").unlink()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    parser.add_argument("graph", type=Path)
    parser.add_argument("output", type=Path)
    evaluate(parser.parse_args())
