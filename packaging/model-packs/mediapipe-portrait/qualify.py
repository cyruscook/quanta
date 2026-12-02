"""Exercise the three pinned portrait graphs and emit reviewable coverage samples."""

import argparse
from hashlib import sha256
import json
import math
from pathlib import Path
import time

import numpy as np
import onnxruntime as ort
from PIL import Image, ImageDraw


FACE = (10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397,
        365, 379, 378, 400, 377, 152, 148, 176, 149, 150, 136, 172, 58,
        132, 93, 234, 127, 162, 21, 54, 103, 67, 109)
EYES = {
    "left-eye": (263, 249, 390, 373, 374, 380, 381, 382, 362, 398, 384, 385, 386, 387, 388, 466),
    "right-eye": (33, 7, 163, 144, 145, 153, 154, 155, 133, 173, 157, 158, 159, 160, 161, 246),
}
OUTER_LIP = (61, 185, 40, 39, 37, 0, 267, 269, 270, 409, 291, 375, 321,
             405, 314, 17, 84, 181, 91, 146)
INNER_LIP = (78, 191, 80, 81, 82, 13, 312, 311, 310, 415, 308, 324, 318,
             402, 317, 14, 87, 178, 88, 95)
ANCHORS = np.array([
    [(x + .5) / grid, (y + .5) / grid]
    for grid, count in [(16, 2), (8, 6)]
    for y in range(grid)
    for x in range(grid)
    for _ in range(count)
], dtype=np.float32)


def sigmoid(x):
    return 1 / (1 + np.exp(-np.clip(x, -60, 60)))


def frame_input(rgb, size):
    return np.asarray(rgb.resize(size, Image.Resampling.BILINEAR), np.float32)[None] / 255


def detect(detector, rgb, vectors):
    side = max(rgb.size)
    offset = ((side - rgb.width) // 2, (side - rgb.height) // 2)
    padded = Image.new("RGB", (side, side))
    padded.paste(rgb, offset)
    inputs = frame_input(padded, (128, 128)) * 2 - 1
    regressions, logits = detector.run(None, {"input": inputs})
    if vectors:
        inputs.astype("<f4").tofile(vectors / "detector.input")
        regressions.astype("<f4").tofile(vectors / "detector.regressors")
        logits.astype("<f4").tofile(vectors / "detector.logits")
    regressions = regressions[0].reshape(-1, 8, 2) / 128
    regressions[:, 0, :] += ANCHORS
    regressions[:, 2:, :] += ANCHORS[:, None, :]
    probabilities = sigmoid(logits[0, :, 0])
    indices = np.argsort(probabilities)[::-1]
    indices = indices[probabilities[indices] >= .5]
    detections = []
    while len(indices) and len(detections) < 6:
        center, sizes = np.moveaxis(regressions[indices, :2, :], 1, 0)
        lower, upper = center - sizes / 2, center + sizes / 2
        area = np.prod(np.maximum(0, upper - lower), axis=1)
        intersect = np.prod(
            np.maximum(0, np.minimum(upper, upper[:1]) - np.maximum(lower, lower[:1])),
            axis=1,
        )
        agrees = intersect / np.maximum(1e-6, area + area[0] - intersect) > .3
        agrees[0] = True
        group = indices[agrees]
        face = np.average(regressions[group], axis=0, weights=probabilities[group]) * side
        face[0] -= offset
        face[2:] -= offset
        detections.append(face)
        indices = indices[~agrees]
    return detections


def landmarks(landmarker, rgb, detection, vectors):
    center, size, right_eye, left_eye = detection[:4]
    angle = math.atan2(left_eye[1] - right_eye[1], left_eye[0] - right_eye[0])
    scale = max(size) * 1.5 / 256
    x, y = math.cos(angle) * scale, math.sin(angle) * scale
    matrix = np.array([[x, -y], [y, x]])
    offset = center - matrix @ np.array([128, 128])
    roi = rgb.transform(
        (256, 256), Image.Transform.AFFINE, (x, -y, offset[0], y, x, offset[1]),
        Image.Resampling.BILINEAR,
    )
    inputs = frame_input(roi, (256, 256))
    points, presence, _ = landmarker.run(None, {"input_12": inputs})
    if vectors:
        inputs.astype("<f4").tofile(vectors / "landmarks.input")
        points.astype("<f4").tofile(vectors / "landmarks.points")
        presence.astype("<f4").tofile(vectors / "landmarks.presence")
    if float(sigmoid(presence).item()) < .5:
        return None
    return points.reshape(-1, 3)[:, :2] @ matrix.T + offset


def polygon(size, landmarks, outer, inner=()):
    supersampling = 2
    region = Image.new("L", tuple(dimension * supersampling for dimension in size))
    draw = ImageDraw.Draw(region)
    draw.polygon([tuple(landmarks[index] * supersampling) for index in outer], fill=255)
    if inner:
        draw.polygon([tuple(landmarks[index] * supersampling) for index in inner], fill=0)
    return np.asarray(region.resize(size, Image.Resampling.BOX), np.float32) / 255


def coverage(logits, size):
    exponents = np.exp(logits[0] - logits[0].max(axis=-1, keepdims=True))
    confidences = exponents / exponents.sum(axis=-1, keepdims=True)
    return [
        np.asarray(Image.fromarray(layer).resize(size, Image.Resampling.BILINEAR))
        for layer in np.moveaxis(confidences, -1, 0)
    ]


def save_mask(output, name, layer):
    Image.fromarray(np.rint(np.clip(layer, 0, 1) * 255).astype(np.uint8)).save(output / f"{name}.png")


def assemble(output, logits, alphas, rgb, meshes):
    _, hair, body, face, clothing, _ = coverage(logits, rgb.size)
    person = np.asarray(Image.fromarray(alphas[0, 0]).resize(rgb.size, Image.Resampling.BILINEAR))
    support = np.stack(coverage(logits, (256, 256))[1:5]).max(axis=0)
    if not meshes and np.mean(support >= .55) < .02:
        person = hair = body = clothing = np.zeros((rgb.height, rgb.width), dtype=np.float32)
    global_masks = {"person": person, "hair": hair, "body-skin": body, "clothing": clothing}
    for name, mask in global_masks.items():
        save_mask(output, name, mask)
    for index, mesh in enumerate(meshes, 1):
        face_limit = polygon(rgb.size, mesh, FACE)
        face_skin = np.where(clothing > np.maximum(face, .5), 0, face * face_limit)
        save_mask(output, f"face-{index}-skin", face_skin)
        for name, points in EYES.items():
            save_mask(output, f"face-{index}-{name}", polygon(rgb.size, mesh, points))
        save_mask(output, f"face-{index}-lips", polygon(rgb.size, mesh, OUTER_LIP, INNER_LIP))
        pixels = np.asarray(rgb, np.float32)
        lifted = np.rint(np.clip(pixels * (1 + .25 * face_skin[..., None]), 0, 255))
        Image.fromarray(lifted.astype(np.uint8)).save(output / f"face-{index}-lift-preview.png")


def evaluate(sessions, input_image, output, vectors):
    segmenter, detector, landmarker, person = sessions
    rgb = Image.open(input_image).convert("RGB")
    inputs = frame_input(rgb, (256, 256))
    start = time.perf_counter()
    logits, = segmenter.run(None, {"input_29": inputs})
    person_input = inputs.transpose(0, 3, 1, 2)
    alphas, = person.run(None, {"pixel_values": person_input})
    segmentation_ms = (time.perf_counter() - start) * 1000
    if vectors:
        vectors.mkdir(parents=True, exist_ok=True)
        inputs.astype("<f4").tofile(vectors / "portrait.input")
        logits.astype("<f4").tofile(vectors / "portrait.logits")
        person_input.astype("<f4").tofile(vectors / "person.input")
        alphas.astype("<f4").tofile(vectors / "person.alphas")
    start = time.perf_counter()
    meshes = [
        landmarks(landmarker, rgb, box, vectors if index == 0 else None)
        for index, box in enumerate(detect(detector, rgb, vectors))
    ]
    meshes = sorted((mesh for mesh in meshes if mesh is not None), key=lambda mesh: mesh[1, 0])
    landmark_ms = (time.perf_counter() - start) * 1000
    print(json.dumps({
        "source_sha256": sha256(input_image.read_bytes()).hexdigest(),
        "dimensions": rgb.size,
        "face_noses_in_display_pixels": [mesh[1].tolist() for mesh in meshes],
        "segment_ms": segmentation_ms,
        "landmarks_ms": landmark_ms,
    }))
    if output:
        output.mkdir(parents=True, exist_ok=True)
        assemble(output, logits, alphas, rgb, meshes)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assets", type=Path)
    parser.add_argument("image", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--vectors", type=Path)
    args = parser.parse_args()
    manifest = json.loads(Path(__file__).with_name("manifest.json").read_bytes())
    if ort.__version__ != manifest["runtime"]["native"]["version"]:
        raise ValueError(f"Unexpected ONNX Runtime version {ort.__version__}")
    options = ort.SessionOptions()
    options.intra_op_num_threads = 1
    options.inter_op_num_threads = 1
    sessions = []
    for asset in manifest["assets"]:
        contents = (args.assets / asset["name"]).read_bytes()
        if len(contents) != asset["bytes"] or sha256(contents).hexdigest() != asset["sha256"]:
            raise ValueError(f"Model pack integrity check failed for {asset['name']}")
        sessions.append(ort.InferenceSession(contents, sess_options=options, providers=["CPUExecutionProvider"]))
    evaluate(sessions, args.image, args.output, args.vectors)


if __name__ == "__main__":
    main()
