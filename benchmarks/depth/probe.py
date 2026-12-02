"""Probe pinned depth graphs against independent structured-light disparity."""

import argparse
import hashlib
import io
import json
from pathlib import Path
import sys
import time
import zipfile

import numpy as np
from PIL import Image, ImageOps
from scipy.ndimage import binary_dilation

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grade-depth-style"))
from probe_common import FIXTURES, ort_session, verify_fixtures

CORPUS = json.loads((HERE / "corpus.json").read_text())
GATES = CORPUS["gates"]


def sha(data):
    return hashlib.sha256(data).hexdigest()


def checked(path, expected):
    data = path.read_bytes()
    if sha(data) != expected:
        raise ValueError(f"Digest mismatch for {path}")
    return data


def pfm(data):
    file = io.BytesIO(data)
    kind = file.readline().strip()
    if kind != b"Pf":
        raise ValueError("Expected a single-channel disparity map")
    width, height = map(int, file.readline().split())
    scale = float(file.readline())
    if not width or not height or scale == 0:
        raise ValueError("Invalid disparity header")
    dtype = "<f4" if scale < 0 else ">f4"
    values = np.frombuffer(file.read(), dtype=dtype).reshape(height, width)
    return values[::-1] * abs(scale)


def prepare(image, model, profile, astronaut):
    rgb = ImageOps.exif_transpose(image).convert("RGB")
    source_rgb_digest = sha(rgb.tobytes())
    width, height = rgb.size
    long_edge = profile["long_edge"]
    if model == "fastdepth-f32":
        preferred = (224, 224)
        resampling = Image.Resampling.BILINEAR
    elif astronaut and long_edge == 518:
        # Preserve the existing UINT8 comparison grid on the older gate.
        preferred = (518, 504)
        resampling = Image.Resampling.BICUBIC
    elif astronaut:
        preferred = (266, 266)
        resampling = Image.Resampling.BICUBIC
    else:
        preferred = tuple(max(14, round(value * long_edge / max(width, height) / 14) * 14)
                          for value in (width, height))
        resampling = Image.Resampling.BICUBIC
    thumbnail = np.asarray(rgb.resize(preferred, resampling), dtype=np.float32) / 255
    if model != "fastdepth-f32":
        thumbnail = (
            thumbnail - np.array([0.485, 0.456, 0.406], dtype=np.float32)
        ) / np.array([0.229, 0.224, 0.225], dtype=np.float32)
    return np.ascontiguousarray(thumbnail.transpose(2, 0, 1)[None]), rgb.size, source_rgb_digest


def potential(raw, model):
    depth = np.squeeze(raw)
    if depth.ndim != 2 or not np.isfinite(depth).all():
        raise ValueError("Model produced non-finite or invalid depth")
    if model == "fastdepth-f32":
        if (depth <= 0).any():
            raise ValueError("FastDepth returned non-positive metric distance")
        depth = np.reciprocal(depth)
    return depth


def normalize(depth, valid=None):
    samples = depth if valid is None else depth[valid]
    lower, upper = float(samples.min()), float(samples.max())
    if lower == upper:
        normalized = np.full(depth.shape, 0.5, dtype=np.float32)
    else:
        normalized = np.zeros(depth.shape, dtype=np.float32)
        if valid is None:
            normalized = (depth - lower) / (upper - lower)
        else:
            normalized[valid] = (samples - lower) / (upper - lower)
    return normalized, lower, upper


def edges(numeric, valid):
    k = GATES["normalized_depth_jump_min"]
    x = valid[:, 1:] & valid[:, :-1] & (np.abs(np.diff(numeric, axis=1)) >= k)
    y = valid[1:, :] & valid[:-1, :] & (np.abs(np.diff(numeric, axis=0)) >= k)
    output = np.zeros(numeric.shape, dtype=bool)
    output[:, 1:] |= x
    output[1:, :] |= y
    return output


def score(depth_map, disparity):
    size = disparity.shape[1], disparity.shape[0]
    predicted = np.asarray(Image.fromarray(depth_map).resize(size, Image.Resampling.BILINEAR))
    valid = np.isfinite(disparity) & (disparity >= 0.0)
    labeled, _, _ = normalize(disparity, valid)
    target_vec, pred_vec = labeled[valid], predicted[valid]

    rng = np.random.default_rng(GATES["test_seed"])
    pairs = rng.integers(len(target_vec), size=(2, 50000))
    ground_differences = target_vec[pairs[0]] - target_vec[pairs[1]]
    eligible = np.abs(ground_differences) >= 0.1
    direction = np.sign(pred_vec[pairs[0]] - pred_vec[pairs[1]])
    ordered = np.count_nonzero((direction == np.sign(ground_differences)) & eligible)
    pair_order = float(ordered / np.count_nonzero(eligible))

    predicted_edges = edges(predicted, valid)
    target_edges = edges(labeled, valid)
    tolerance = GATES["edge_tolerance_native_pixels"]
    precision = np.count_nonzero(predicted_edges & binary_dilation(target_edges, iterations=tolerance))
    recall = np.count_nonzero(target_edges & binary_dilation(predicted_edges, iterations=tolerance))
    precision = precision / max(1, np.count_nonzero(predicted_edges))
    recall = recall / max(1, np.count_nonzero(target_edges))
    edge_f1 = float(2 * precision * recall / (precision + recall)) if precision + recall else 0.0

    target_range = target_vec >= np.quantile(target_vec, 0.8)
    predicted_range = pred_vec >= np.quantile(pred_vec, 0.8)
    iou = float(np.count_nonzero(target_range & predicted_range) / np.count_nonzero(target_range | predicted_range))
    outcomes = {
        "pair_order_pass": pair_order >= GATES["per_original_pair_order_accuracy_min"],
        "depth_edge_pass": edge_f1 >= GATES["per_original_edge_f1_min"],
        "near_range_pass": iou >= GATES["per_original_near_range_iou_min"],
    }
    return {
        "valid_disparities": int(np.count_nonzero(valid)),
        "eligible_order_pairs": int(np.count_nonzero(eligible)),
        "pair_order_accuracy": pair_order,
        "depth_edge_precision": float(precision),
        "depth_edge_recall": float(recall),
        "depth_edge_f1": edge_f1,
        "near_range_iou": iou,
        **outcomes,
    }


def run_model(name, profile, graph, cases, output):
    started = time.perf_counter()
    session = ort_session(graph)
    cold = time.perf_counter() - started
    model_result = {
        "graph_sha256": profile["sha256"], "graph_bytes": profile["bytes"],
        "input_name": session.get_inputs()[0].name, "output_name": session.get_outputs()[0].name,
        "native_cold_seconds": cold, "cases": [],
    }
    reference_name = "lunar-astronaut"
    mask_file = FIXTURES / "lunar-astronaut-mask.png"
    for case, image_bytes, labeled in cases:
        with Image.open(io.BytesIO(image_bytes)) as photo:
            data, source_size, rgb_digest = prepare(photo, name, profile, case == reference_name)
        started = time.perf_counter()
        result, = session.run(None, {session.get_inputs()[0].name: data})
        first = time.perf_counter() - started
        inverse_depth = potential(result, name)
        normalized, lower, upper = normalize(inverse_depth)
        height, width = inverse_depth.shape
        row = {
            "case": case, "source_sha256": sha(image_bytes), "source_size": source_size,
            "prediction_size": [width, height], "native_inference_seconds": first,
            "raw_inverse_depth_range": [lower, upper],
        }
        if case == reference_name:
            with Image.open(mask_file) as image:
                foreground = np.asarray(image.convert("L").resize((width, height), Image.Resampling.NEAREST)) > 127
            gap = float(np.median(normalized[foreground]) - np.median(normalized[~foreground]))
            row["astronaut_subject_background_gap"] = gap
            row["astronaut_ordering_pass"] = gap >= GATES["astronaut_subject_background_gap_min"]
            started = time.perf_counter()
            repeated, = session.run(None, {session.get_inputs()[0].name: data})
            row["native_repeat_seconds"] = time.perf_counter() - started
            row["native_repeat_exact"] = bool(np.array_equal(result, repeated))
            (output / f"{name}.input.f32le").write_bytes(data.astype("<f4").tobytes())
            (output / f"{name}.native.f32le").write_bytes(result.astype("<f4").tobytes())
            model_result["browser_input_shape"] = list(data.shape)
        else:
            row.update(score(normalized, labeled))
        if case == "Motorcycle":
            grid = np.floor(normalized * 65535 + 0.5).astype("<u2").tobytes()
            (output / f"{name}.depth.u16le").write_bytes(grid)
            (output / f"{name}.depth.json").write_text(json.dumps({
                "version": 1, "encoding": "relative-inverse-depth-unorm16le",
                "direction": "larger-is-nearer",
                "normalization": {"method": "min-max", "min": lower, "max": upper, "flat_code": 32768},
                "input_frame": {"source_sha256": sha(image_bytes), "rgb8_sha256": rgb_digest, "size": source_size},
                "model_graph_sha256": profile["sha256"], "size": [width, height], "sha256": sha(grid),
            }, indent=2) + "\n")
        model_result["cases"].append(row)
        print(f"{name}/{case}: {first:.3f}s", flush=True)
    return model_result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("models", type=Path)
    parser.add_argument("corpus", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    verify_fixtures()
    args.output.mkdir(parents=True, exist_ok=True)
    inputs, labels = [
        zipfile.ZipFile(io.BytesIO(checked(args.corpus / entry["name"], entry["sha256"])))
        for entry in CORPUS["middlebury"]["archives"]
    ]
    cases = [("lunar-astronaut", (FIXTURES / "lunar-astronaut.png").read_bytes(), None)]
    for case in CORPUS["middlebury"]["cases"]:
        prefix = f"MiddEval3/trainingQ/{case}/"
        cases.append((case, inputs.read(prefix + "im0.png"), pfm(labels.read(prefix + "disp0GT.pfm"))))
    results = {}
    for name, profile in CORPUS["model_profiles"].items():
        if "same_asset_as" in profile:
            profile = {**CORPUS["model_profiles"][profile["same_asset_as"]], **profile}
        graph = args.models / profile["asset"]
        if graph.stat().st_size != profile["bytes"]:
            raise ValueError(f"Unexpected size for {graph}")
        checked(graph, profile["sha256"])
        results[name] = run_model(name, profile, graph, cases, args.output)
        (args.output / "native.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
