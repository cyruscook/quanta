"""Run the pinned candidate on Quanta's independent selection labels."""

import argparse
import hashlib
from io import BytesIO
import json
from pathlib import Path
import time

import numpy as np
import onnxruntime as ort
from PIL import Image


def timed(run):
    start = time.perf_counter()
    result = run()
    return result, (time.perf_counter() - start) * 1000


def verified_bytes(path, digest, byte_count=None):
    contents = path.read_bytes()
    if (byte_count is not None and len(contents) != byte_count) or hashlib.sha256(contents).hexdigest() != digest:
        raise ValueError(f"Fixture or pack integrity check failed for {path}")
    return contents


def preprocess(rgb):
    resized = tuple(int(dimension * 1024 / max(rgb.size) + 0.5) for dimension in rgb.size)
    pixels = np.asarray(rgb.resize(resized, Image.Resampling.BILINEAR), dtype=np.float32) / 255
    pixels = (pixels - np.array([0.485, 0.456, 0.406], np.float32)) / np.array(
        [0.229, 0.224, 0.225], np.float32
    )
    blob = np.zeros((1, 3, 1024, 1024), dtype=np.float32)
    blob[0, :, :resized[1], :resized[0]] = pixels.transpose(2, 0, 1)
    return blob, resized


def prompt_tensors(rgb, resized, positive, negative):
    points = np.array(positive + negative, dtype=np.float32).reshape((1, 1, -1, 2))
    points *= np.array([r / d for r, d in zip(resized, rgb.size)], np.float32)
    points -= 0.5
    labels = np.array([1] * len(positive) + [0] * len(negative), dtype=np.int64).reshape((1, 1, -1))
    return {"input_points": points, "input_labels": labels}


def decode_masks(masks, rgb, resized):
    return np.array([
        np.asarray(
            Image.fromarray(mask).resize((1024, 1024), Image.Resampling.BILINEAR)
            .crop((0, 0, *resized))
            .resize(rgb.size, Image.Resampling.BILINEAR)
        ) > 0
        for mask in masks[0, 0]
    ])


def dilate(mask):
    height, width = mask.shape
    enlarged = np.pad(mask, 1, constant_values=False)
    result = np.zeros_like(mask)
    for y in range(3):
        for x in range(3):
            result |= enlarged[y:y+height, x:x+width]
    return result


def scores(prediction, reference):
    predicted_edge = prediction & dilate(~prediction)
    reference_edge = reference & dilate(~reference)
    precision = (predicted_edge & dilate(dilate(reference_edge))).sum() / max(1, predicted_edge.sum())
    recall = (reference_edge & dilate(dilate(predicted_edge))).sum() / max(1, reference_edge.sum())
    iou = (prediction & reference).sum() / max(1, (prediction | reference).sum())
    boundary_f = 2 * precision * recall / max(1e-12, precision + recall)
    return iou, boundary_f


def selected_mask(scores, masks, positive, negative):
    positives = np.array(positive, dtype=np.int64)
    negatives = np.array(negative, dtype=np.int64).reshape((-1, 2))
    agrees = np.all(masks[:, positives[:, 1], positives[:, 0]], axis=1) & ~np.any(
        masks[:, negatives[:, 1], negatives[:, 0]], axis=1
    )
    rank = np.argsort(scores[0, 0])[::-1]
    selected = next((index for index in rank if agrees[index]), rank[0])
    return masks[selected], bool(agrees[selected])


def load_case(root, case):
    files = ((case["input"], case["input_sha256"]), (case["reference"], case["reference_sha256"]))
    images = []
    for name, digest in files:
        path = root / name
        images.append(Image.open(BytesIO(verified_bytes(path, digest))))
    return images[0].convert("RGB"), np.asarray(images[1].convert("L")) >= 128


def run_case(encoder, decoder, root, case, vectors, cpu_masks):
    rgb, reference = load_case(root, case)
    pixels, resized = preprocess(rgb)
    embeddings, encoder_ms = timed(lambda: encoder.run(None, {"pixel_values": pixels}))
    embedding_inputs = dict(zip((output.name for output in encoder.get_outputs()), embeddings))
    prompt = case["normalized_request"]
    prompt_modes = (
        ("first", prompt["positive_points"][:1], []),
        ("corrected", prompt["positive_points"], prompt["negative_points"]),
    )
    for mode, positive, negative in prompt_modes:
        feed = prompt_tensors(rgb, resized, positive, negative)
        (quality, masks), decode_ms = timed(lambda: decoder.run(None, embedding_inputs | feed))
        prediction, agrees = selected_mask(quality, decode_masks(masks, rgb, resized), positive, negative)
        iou, boundary_f = scores(prediction, reference)
        result = {
            "case": case["id"],
            "mode": mode,
            "clicks": len(positive) + len(negative),
            "encoder_ms": encoder_ms if mode == "first" else None,
            "decoder_ms": decode_ms,
            "iou": iou,
            "minimum_iou": case["minimum_iou"],
            "boundary_f_2_px": boundary_f,
            "prompt_agreement": agrees,
        }
        if region := case.get("negative_region"):
            x, y = region["x"], region["y"]
            result["distractor_coverage"] = float(
                prediction[y:y + region["height"], x:x + region["width"]].mean()
            )
            result["maximum_distractor_coverage"] = region["maximum_coverage"]
        if cpu_masks:
            fixture = case.get("original_id", case["id"])
            cpu_coverage = np.fromfile(cpu_masks / f"{fixture}-{mode}.u8", np.uint8)
            cpu_iou, cpu_boundary = scores(cpu_coverage.reshape(reference.shape) > 0, reference)
            result["cpu_v2_iou"] = cpu_iou
            result["cpu_v2_boundary_f_2_px"] = cpu_boundary
        print(json.dumps(result), flush=True)
        if mode == "corrected" and vectors is not None:
            vectors.mkdir(parents=True, exist_ok=True)
            pixels.astype("<f4").tofile(vectors / "photo.f32")
            feed["input_points"].astype("<f4").tofile(vectors / "points.f32")
            feed["input_labels"].astype("<i8").tofile(vectors / "labels.i64")
            masks.astype("<f4").tofile(vectors / "reference.f32")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assets", type=Path)
    parser.add_argument("--case")
    parser.add_argument("--vectors", type=Path)
    parser.add_argument("--cpu-masks", type=Path)
    args = parser.parse_args()
    if args.vectors and not args.case:
        parser.error("--vectors requires a single --case")
    here = Path(__file__).resolve().parent
    manifest = json.loads((here / "manifest.json").read_bytes())
    if ort.__version__ != manifest["runtime"]["native"]["version"]:
        raise ValueError(f"Unexpected ONNX Runtime version {ort.__version__}")
    options = ort.SessionOptions()
    options.intra_op_num_threads = 1
    options.inter_op_num_threads = 1
    graphs = [
        verified_bytes(args.assets / asset["name"], asset["sha256"], asset["bytes"])
        for asset in manifest["assets"]
    ]
    (encoder, decoder), startup_ms = timed(lambda: [
        ort.InferenceSession(graph, sess_options=options, providers=["CPUExecutionProvider"])
        for graph in graphs
    ])
    print(json.dumps({"startup_ms": startup_ms, "provider": "CPUExecutionProvider"}))
    fixtures = here.parents[2] / "tests" / "fixtures"
    cases_run = 0
    for name in ("segmentation-confirmation", "segmentation-final", "segmentation-held-out"):
        path = fixtures / name / "manifest.json"
        cases = json.loads(path.read_bytes())["cases"]
        if path.parent.name == "segmentation-held-out":
            cases.extend(json.loads((path.parent / "earthrise-visible-v2.json").read_bytes())["cases"])
        for case in cases:
            if not args.case or args.case == case["id"]:
                run_case(encoder, decoder, path.parent, case, args.vectors, args.cpu_masks)
                cases_run += 1
    if cases_run == 0:
        raise ValueError("No fixtures matched the requested case")


if __name__ == "__main__":
    main()
