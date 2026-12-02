"""Fit and evaluate a precision-first filter on native scratch proposals."""

import argparse
import hashlib
import json
from pathlib import Path
import sys
import time

import numpy as np
from scipy import ndimage as ndi
from sklearn.ensemble import HistGradientBoostingClassifier

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from evaluate import (
    FINE_RETOUCH, MANIFEST, POOL, aggregate, annotation_regions, brush_marks, components,
    image_rgb, infer_rgb, load_session, matched_regions, measure, paired_regions,
    quality_gates, read_asset,
)

BASE_THRESHOLD = 0.35
MAX_PER_MP = 10
PRECISION_FLOOR = 0.65
THRESHOLDS = [0.15, 0.25, 0.35, 0.45, 0.55, 0.65, 0.75, 0.85, 0.9, 0.95, 0.975, 0.99, 0.995]
FEATURES = [
    "log_area", "log_major_side", "log_minor_side", "box_fill", "mean_confidence",
    "peak_confidence", "mean_candidate_density", "mean_luma", "mean_signed_residual",
    "mean_absolute_residual", "mean_texture", "residual_texture_ratio", "mean_chroma",
]


def extract(rgb, confidence):
    labels, areas = components(confidence >= BASE_THRESHOLD)
    n = len(areas)
    if n == 1:
        return labels, areas, np.empty((0, len(FEATURES)), dtype=np.float32)
    box = np.asarray(
        [(ys.stop - ys.start, xs.stop - xs.start) for ys, xs in ndi.find_objects(labels)],
        dtype=np.float32,
    )
    pixels = labels.ravel()
    luma = rgb @ (np.array([0.2126, 0.7152, 0.0722], dtype=np.float32) / 255)
    residual = luma - ndi.gaussian_filter(luma, sigma=2.0)
    magnitude = np.abs(residual)
    peak = np.zeros(n, dtype=np.float32)
    np.maximum.at(peak, pixels, confidence.ravel())

    def average(values):
        total = np.bincount(pixels, weights=values.ravel(), minlength=n)
        return total[1:] / areas[1:]

    abs_mean = average(magnitude)
    texture = average(ndi.gaussian_filter(magnitude, sigma=9))
    density = average(ndi.gaussian_filter((labels != 0).astype(np.float32), sigma=11))
    chroma = average((rgb.max(axis=2) - rgb.min(axis=2)).astype(np.float32) / 255)
    features = np.column_stack((
        np.log1p(areas[1:]), np.log1p(box.max(axis=1)), np.log1p(box.min(axis=1)),
        areas[1:] / box.prod(axis=1), average(confidence), peak[1:], density,
        average(luma), average(residual), abs_mean, texture, abs_mean / (texture + 0.004), chroma,
    )).astype(np.float32)
    return labels, areas, features


def source(cache, record):
    if "clean" in record:
        return image_rgb(read_asset(cache, record, "clean")), []
    damaged = image_rgb(read_asset(cache, record, "damaged"))
    if "labels" in record:
        annotation = json.loads(read_asset(cache, record, "labels").read_text())
        grid = record.get("annotation_grid", damaged.shape[:2][::-1])
        refs = annotation_regions(annotation, grid, damaged.shape[:2])
    else:
        restored = image_rgb(read_asset(cache, record, "restored"))
        refs = paired_regions(damaged, restored)
    return damaged, refs


def labels_for_training(labels, areas, references):
    truth = np.zeros(len(areas), dtype=bool)
    matches = matched_regions(labels, areas, references)
    truth[matches[matches > 0]] = True
    return truth[1:]


def threshold_on_development(rows):
    result = []
    for threshold in THRESHOLDS:
        tp = fp = labels = pixels = 0
        errors = []
        for scores, truth, count, original_pixels in rows:
            selected = scores >= threshold
            good = np.count_nonzero(selected & truth)
            bad = np.count_nonzero(selected & ~truth)
            tp += good
            fp += bad
            pixels += original_pixels
            labels += count
            errors.append(bad * 1e6 / original_pixels)
        precision = tp / (tp + fp) if tp + fp else 0
        recall = tp / labels
        f05 = (1.25 * precision * recall / (0.25 * precision + recall)) if tp else 0
        result.append({
            "threshold": threshold, "precision": precision, "recall": recall, "f05": f05,
            "false_per_megapixel": fp * 1e6 / pixels, "worst_false_per_megapixel": max(errors),
            "matched": int(tp), "labels": labels, "selected": int(tp + fp),
        })
    viable = [
        row for row in result
        if row["precision"] >= PRECISION_FLOOR and row["worst_false_per_megapixel"] <= MAX_PER_MP
    ]
    if viable:
        winner = max(viable, key=lambda row: (row["recall"], row["precision"], row["threshold"]))
    else:
        winner = max(result, key=lambda row: (row["f05"], row["precision"], row["threshold"]))
    return winner["threshold"], result, bool(viable)


def retained_components(labels, areas, scores, threshold):
    keep = np.insert(scores >= threshold, 0, False)
    index = (np.cumsum(keep) * keep).astype(np.int32)
    return index[labels], np.insert(areas[keep], 0, 0)


def export_filter(classifier, threshold):
    trees = []
    for stage in classifier._predictors:
        nodes = stage[0].nodes
        trees.append([
            {"leaf": float(node["value"])} if node["is_leaf"] else {
                "feature": int(node["feature_idx"]), "threshold": float(node["num_threshold"]),
                "left": int(node["left"]), "right": int(node["right"]),
            }
            for node in nodes
        ])
    return {
        "format": "scratch-hist-gradient-boosting-1", "features": FEATURES,
        "proposal_threshold": BASE_THRESHOLD, "acceptance_threshold": threshold,
        "intercept": float(classifier._baseline_prediction[0, 0]), "trees": trees,
    }


def serialized_score(model, features):
    scores = []
    for features_row in features:
        logit = model["intercept"]
        for tree in model["trees"]:
            node = tree[0]
            while "leaf" not in node:
                next_branch = "left" if features_row[node["feature"]] <= node["threshold"] else "right"
                node = tree[node[next_branch]]
            logit += node["leaf"]
        scores.append(1 / (1 + np.exp(-logit)))
    return np.array(scores)


def run(args):
    manifest = json.loads((HERE / "corpus.json").read_text())
    model_digest = hashlib.sha256(args.graph.read_bytes()).hexdigest()
    expected = json.loads((HERE.parent / "candidate/inventory.json").read_text())["graph"]["sha256"]
    if model_digest != expected:
        raise ValueError("The reranker requires the original frozen proposal graph")
    session = load_session(args.graph)
    args.output.mkdir(parents=True, exist_ok=True)
    training, development = [], []

    def feature_row(record):
        started = time.perf_counter()
        rgb, truth = source(args.cache, record)
        labels, areas, features = extract(rgb, infer_rgb(session, rgb))
        expected_proposals = labels_for_training(labels, areas, truth)
        print(
            f"{record['split']}/{record['id']}: "
            f"{len(features)} proposals and {expected_proposals.sum()} matches in {time.perf_counter()-started:.1f}s",
            flush=True,
        )
        return features, expected_proposals, len(truth), labels.size

    for record in manifest["originals"]:
        if record["split"] == "training":
            training.append(feature_row(record))
        elif record["split"] == "development":
            development.append(feature_row(record))
    features = np.concatenate([row[0] for row in training])
    target = np.concatenate([row[1] for row in training])
    classifier = HistGradientBoostingClassifier(
        max_iter=85, max_depth=5, max_leaf_nodes=20,
        l2_regularization=4, early_stopping=False, random_state=613,
    )
    classifier.fit(features, target)
    del training, features, target
    threshold, threshold_results, viable = threshold_on_development([
        (classifier.predict_proba(data)[:, 1], truth, count, area)
        for data, truth, count, area in development
    ])
    filter_model = export_filter(classifier, threshold)
    verify_features = development[0][0][:32]
    np.testing.assert_allclose(
        serialized_score(filter_model, verify_features),
        classifier.predict_proba(verify_features)[:, 1],
        rtol=1e-12, atol=1e-12,
    )
    (args.output / "filter.json").write_text(json.dumps(filter_model, indent=2) + "\n")
    report = {
        "graph_sha256": model_digest, "selected_threshold": threshold,
        "development_has_viable_threshold": viable, "development": threshold_results,
        "results": [],
    }

    def test(name, split, rgb, refs):
        started = time.perf_counter()
        labels, areas, features = extract(rgb, infer_rgb(session, rgb))
        scores = classifier.predict_proba(features)[:, 1] if len(features) else np.empty(0)
        result = {
            "id": name, "split": split,
            "candidate": measure(*retained_components(labels, areas, scores, threshold), refs),
            "before_filter": measure(labels, areas, refs),
        }
        result["elapsed_seconds"] = time.perf_counter() - started
        report["results"].append(result)
        (args.output / "in-progress.json").write_text(json.dumps(report, indent=2) + "\n")
        stats = result["candidate"]
        print(f"{split}/{name}: {stats['matched']}/{stats['labels']} matched in {stats['proposals']} retained proposals", flush=True)

    for record in manifest["originals"]:
        if record["split"].startswith("fresh_"):
            test(record["id"], record["split"], *source(args.cache, record))
    for record in MANIFEST["originals"]:
        split = record["split"]
        if split in ("paired_test", "annotated_test", "hard_negative_test"):
            test(record["id"], split, *source(args.cache, record))
            if record["id"] == "ektachrome100_135_1":
                test(record["id"] + "-restored", "clean_restored_scan", image_rgb(read_asset(args.cache, record, "restored")), [])
    pool = MANIFEST["pool"]
    if hashlib.sha256(POOL.read_bytes()).hexdigest() != pool["source_sha256"]:
        raise ValueError("Unexpected pool source")
    x, y = pool["crop_origin"]
    width, height = pool["crop_size"]
    rgb = image_rgb(POOL)[y:y + height, x:x + width]
    marks = json.loads((FINE_RETOUCH / "pool-marks.json").read_text())
    refs = brush_marks([{**mark, **mark.get("reviewed", {})} for mark in marks], rgb.shape[:2])
    test(pool["id"], "manual_test", rgb, refs)
    for split in ("fresh_annotated_test", "fresh_paired_test", "annotated_test", "paired_test"):
        report[split] = {
            model: aggregate([row[model] for row in report["results"] if row["split"] == split])
            for model in ("candidate", "before_filter")
        }
    report["frozen_quality_gates"] = quality_gates(report)
    (args.output / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    (args.output / "in-progress.json").unlink()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    parser.add_argument("graph", type=Path)
    parser.add_argument("output", type=Path)
    run(parser.parse_args())
