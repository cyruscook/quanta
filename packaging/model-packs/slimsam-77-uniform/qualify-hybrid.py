"""Compare a bounded learned correction with the shipping point selector."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

import cv2
import numpy as np
import onnxruntime as ort
from PIL import Image

from qualify import scores


DINO_SHA256 = "6d10d812e13012b8a0c9f29c04db0b06d6704270649cea734443ed0a9c764312"
STENCIL = np.ones((3, 3), np.uint8)


def graph_input(rgb):
    mean = np.array([.485, .456, .406], dtype=np.float32)
    std = np.array([.229, .224, .225], dtype=np.float32)
    channels = np.asarray(rgb.resize((224, 224), Image.Resampling.BILINEAR), np.float32)
    return ((channels / 255 - mean) / std).transpose(2, 0, 1)[None]


def positive_components(mask, positive):
    _, labels = cv2.connectedComponents(mask.astype(np.uint8), connectivity=4)
    targets = {int(labels[int(y), int(x)]) for x, y in positive}
    return np.isin(labels, list(targets - {0}))


def proposal(features, rgb, positive, negative):
    width, height = rgb.size

    def click_features(points):
        return np.stack([features[int(y * 16 / height), int(x * 16 / width)] for x, y in points])

    foreground = (features @ click_features(positive).T).max(axis=-1)
    if negative:
        background = (features @ click_features(negative).T).max(axis=-1)
    else:
        border = np.concatenate((features[0], features[-1], features[1:-1, 0], features[1:-1, -1]))
        background = np.quantile(features @ border.T, .85, axis=-1) + .10
    margin = cv2.resize((foreground - background).astype(np.float32), rgb.size, interpolation=cv2.INTER_LINEAR)
    guide = np.asarray(rgb, np.float32) / 255
    mask = cv2.ximgproc.guidedFilter(guide, margin, 5, 1e-2) > 0
    for x, y in positive:
        mask[int(y), int(x)] = True
    for x, y in negative:
        mask[int(y), int(x)] = False
    return positive_components(mask, positive)


def bounded_correction(rgb, baseline, learned, positive):
    overlap = np.count_nonzero(baseline & learned) / max(1, np.count_nonzero(baseline | learned))
    if overlap < .55 or baseline.mean() < .03:
        return baseline, "insufficient_learned_agreement"
    boundary = cv2.morphologyEx(baseline.astype(np.uint8), cv2.MORPH_GRADIENT, STENCIL) > 0
    band = cv2.distanceTransform((~boundary).astype(np.uint8), cv2.DIST_L2, 5) <= 8
    corrected = positive_components(np.where(band, learned, baseline), positive)
    if np.any((corrected != baseline) & ~band):
        return baseline, "correction_breaks_connectivity"
    candidate_boundary = cv2.morphologyEx(corrected.astype(np.uint8), cv2.MORPH_GRADIENT, STENCIL) > 0
    gradient = cv2.morphologyEx(np.asarray(rgb.convert("L")), cv2.MORPH_GRADIENT, STENCIL)
    if not corrected.any() or np.median(gradient[candidate_boundary]) < np.median(gradient[boundary]):
        return baseline, "weaker_rgb_boundary"
    return corrected, "bounded_learned_correction"


class Project:
    def __init__(self, binary, document, source):
        self.binary = binary
        self.document = document
        self.environment = os.environ.copy()
        self.environment.pop("QUANTA_MODEL_PACKS_DIR", None)
        self.environment.pop("QUANTA_DISABLE_INFERENCE", None)
        self.revision = self.run("open", source=str(source))["head"]
        self.frame = self.run("render", revision=self.revision, targets=["receipt"])["frame"]

    def run(self, operation, **parameters):
        response = subprocess.run(
            [self.binary, operation, "--json", "-"], input=json.dumps({"document": str(self.document)} | parameters),
            env=self.environment, capture_output=True, text=True, check=True,
        )
        return json.loads(response.stdout)

    def segment(self, positive, negative, name):
        response = self.run("segment", revision=self.revision, frame=self.frame["id"], model="cpu-point-v2",
                            idempotency_key=name, positive_points=positive, negative_points=negative)
        digest = response["metadata"]["raster_digest"]
        path = self.document / "objects" / "sha256" / digest[:2] / digest[2:4] / digest
        data = path.read_bytes()
        if sha256(data).hexdigest() != digest:
            raise ValueError("Invalid V2 raster digest")
        return np.frombuffer(data, np.uint8).reshape(self.frame["height"], self.frame["width"]) > 0


def compare(case, session, fixture_directory, binary, scratch):
    files = [fixture_directory / case[role] for role in ["input", "reference"]]
    for role, path in zip(["input", "reference"], files):
        if sha256(path.read_bytes()).hexdigest() != case[f"{role}_sha256"]:
            raise ValueError(f"Fixture integrity check failed for {path}")
    rgb = Image.open(files[0]).convert("RGB")
    label = np.asarray(Image.open(files[1])) >= 128
    project = Project(binary, scratch / (case["id"] + ".quanta"), files[0])
    started = time.perf_counter()
    hidden, = session.run(None, {"pixel_values": graph_input(rgb)})
    encoder_ms = (time.perf_counter() - started) * 1000
    features = hidden[0, 1:].reshape(16, 16, 384)
    features = features / np.linalg.norm(features, axis=-1, keepdims=True)
    for mode in ["first", "corrected"]:
        positive = case["positive_points"][:1] if mode == "first" else case["positive_points"]
        negative = [] if mode == "first" else case["negative_points"]
        started = time.perf_counter()
        baseline = project.segment(positive, negative, mode)
        v2_command_ms = (time.perf_counter() - started) * 1000
        started = time.perf_counter()
        learned = proposal(features, rgb, positive, negative)
        result, decision = bounded_correction(rgb, baseline, learned, positive)
        correction_ms = (time.perf_counter() - started) * 1000
        v2_iou, v2_boundary = scores(baseline, label)
        hybrid_iou, hybrid_boundary = scores(result, label)
        yield {
            "case": case["id"], "mode": mode, "decision": decision, "clicks": len(positive) + len(negative),
            "cpu_v2_iou": v2_iou, "cpu_v2_boundary_f_2_px": v2_boundary, "v2_command_ms": v2_command_ms,
            "hybrid_iou": hybrid_iou, "hybrid_boundary_f_2_px": hybrid_boundary,
            "learned_iou": scores(learned, label)[0], "encoder_ms": encoder_ms if mode == "first" else None,
            "correction_ms_excluding_v2": correction_ms,
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("quanta", type=Path)
    parser.add_argument("encoder", type=Path)
    args = parser.parse_args()
    encoder = args.encoder.read_bytes()
    if sha256(encoder).hexdigest() != DINO_SHA256:
        raise ValueError("DINOv2 model digest mismatch")
    cv2.setNumThreads(1)
    options = ort.SessionOptions()
    options.intra_op_num_threads = 1
    options.inter_op_num_threads = 1
    session = ort.InferenceSession(encoder, sess_options=options, providers=["CPUExecutionProvider"])
    directory = Path(__file__).resolve().parents[3] / "tests/fixtures/segmentation-learned-confirmation"
    manifest = json.loads((directory / "manifest.json").read_bytes())
    results = []
    with tempfile.TemporaryDirectory(prefix="quanta-hybrid-selection-") as working:
        for case in manifest["cases"]:
            for row in compare(case, session, directory, args.quanta.resolve(), Path(working)):
                results.append(row)
                print(json.dumps(row), flush=True)
    deltas = [row["hybrid_iou"] - row["cpu_v2_iou"] for row in results]
    gates = manifest["gates"]
    print(json.dumps({
        "greatest_improvement": max(deltas), "largest_regression": min(deltas),
        "per_case_gate_passed": bool(min(deltas) >= -gates["maximum_iou_loss_from_cpu_v2_each_frame"]),
        "improvement_gate_passed": bool(max(deltas) >= gates["minimum_iou_gain_on_an_uncertain_frame"]),
    }))


if __name__ == "__main__":
    main()
