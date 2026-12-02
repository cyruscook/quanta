"""Train an original compact U-Net on synthetic damage over FILM-R training originals."""

import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort
from PIL import Image, ImageDraw, ImageFilter, ImageOps
import torch
from torch import nn
from torch.nn import functional as nnf

HERE = Path(__file__).resolve().parent
TILE = 128
CROP = 64
SEED = 613
STEPS = 600
BATCH = 8


def conv_pair(inputs, features):
    return nn.Sequential(
        nn.Conv2d(inputs, features, 3, padding=1),
        nn.LeakyReLU(0.1),
        nn.Conv2d(features, features, 3, padding=1),
        nn.LeakyReLU(0.1),
    )


class ScratchUNet(nn.Module):
    def __init__(self):
        super().__init__()
        self.encoder = conv_pair(9, 8)
        self.bridge = conv_pair(8, 12)
        self.decoder = conv_pair(20, 8)
        self.output = nn.Conv2d(8, 1, 1)

    def logits(self, rgb):
        nearby = rgb - nnf.avg_pool2d(rgb, 3, 1, padding=1)
        wider = rgb - nnf.avg_pool2d(rgb, 7, 1, padding=3)
        high = self.encoder(torch.cat([rgb, nearby * 4, wider * 4], dim=1))
        low = self.bridge(nnf.avg_pool2d(high, 2))
        up = nnf.interpolate(low, scale_factor=2, mode="nearest")
        return self.output(self.decoder(torch.cat([high, up], dim=1)))

    def forward(self, rgb):
        return self.logits(rgb).sigmoid()


def defect_alpha(rng):
    mask = Image.new("L", (CROP, CROP))
    draw = ImageDraw.Draw(mask)
    x, y = rng.uniform(5, CROP - 5, 2)
    if rng.random() < 0.58:
        angle = rng.uniform(0, np.pi * 2)
        length = rng.uniform(8, 156)
        bend = rng.uniform(-0.32, 0.32) * length
        segments = 24
        positions = np.linspace(-0.5, 0.5, segments + 1)
        curve = bend * np.cos(positions * np.pi) + rng.uniform(-2, 2) * np.sin(4 * np.pi * positions)
        widths = rng.uniform(1.1, 6.8) * np.sin(np.linspace(0.12, np.pi - 0.12, segments)) ** 0.35
        xs = x + np.cos(angle) * positions * length - np.sin(angle) * curve
        ys = y + np.sin(angle) * positions * length + np.cos(angle) * curve
        for i, width in enumerate(widths):
            draw.line((xs[i], ys[i], xs[i + 1], ys[i + 1]), fill=255, width=max(1, round(width)))
    else:
        rx, ry = rng.uniform(0.9, 6.2, 2)
        angles = np.linspace(0, 2 * np.pi, 9)[:-1]
        scales = rng.uniform(0.65, 1.15, angles.size)
        draw.polygon(list(zip(x + rx * scales * np.cos(angles), y + ry * scales * np.sin(angles))), fill=255)
    return np.asarray(mask.filter(ImageFilter.GaussianBlur(rng.uniform(0.15, 0.9))), dtype=np.float32) / 255


def sample(photo, rng):
    height, width = photo.shape[:2]
    y, x = rng.integers(20, [height - CROP - 20, width - CROP - 20])
    rgb = photo[y:y + CROP, x:x + CROP].copy().astype(np.float32) / 255
    rgb = np.rot90(rgb, rng.integers(0, 4))
    if rng.random() < 0.5:
        rgb = rgb[::-1]
    rgb = np.clip(rgb * rng.uniform(0.85, 1.18) + rng.uniform(-0.045, 0.045), 0, 1)
    labels = np.zeros((CROP, CROP), dtype=bool)
    if rng.random() < 0.87:
        for _ in range(rng.integers(1, 5)):
            alpha = defect_alpha(rng)
            support = alpha >= 0.35
            polarity = 1 if rng.random() < 0.76 else -1
            shift = polarity * rng.uniform(0.035, 0.65) * rng.uniform(0.66, 1.25, 3)
            damaged = np.clip(rgb + alpha[..., None] * shift, 0, 1)
            visible = np.abs(damaged - rgb).max(axis=2) >= (5 / 255)
            labels |= support & visible
            rgb = damaged
    if rng.random() < 0.3:
        rgb = np.clip(rgb + rng.normal(0, rng.uniform(0.002, 0.018), (CROP, CROP, 1)), 0, 1)
    # The detector consumes decoded 8-bit sRGB samples on the same grid as supervision.
    rgb = np.rint(rgb * 255).astype(np.float32) / 255
    return rgb.transpose(2, 0, 1), labels[None].astype(np.float32)


def training_images(cache):
    manifest = json.loads((HERE / "corpus.json").read_text())
    photos = []
    for entry in manifest["originals"]:
        if entry["split"] != "train":
            continue
        source = entry["restored"]
        path = cache / entry["corpus"] / source["name"]
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        if digest != source["sha256"]:
            raise ValueError(f"Input checksum mismatch for {path}")
        with Image.open(path) as image:
            photos.append(np.asarray(ImageOps.exif_transpose(image).convert("RGB")))
    return photos


def write_graph(model, output, example):
    output.mkdir(parents=True, exist_ok=True)
    graph = output / "scratch-unet.onnx"
    model = model.eval()
    torch.onnx.export(
        model, torch.from_numpy(example), str(graph),
        input_names=["srgb"], output_names=["confidence"],
        opset_version=17, dynamo=False,
    )
    frozen = onnx.load(graph)
    onnx.checker.check_model(frozen)
    options = ort.SessionOptions()
    options.intra_op_num_threads = 1
    session = ort.InferenceSession(graph, options, providers=["CPUExecutionProvider"])
    actual = session.run(None, {"srgb": example})[0]
    with torch.no_grad():
        expected = model(torch.from_numpy(example)).numpy()
    np.testing.assert_allclose(actual, expected, rtol=1e-4, atol=1e-5)
    (output / "input.f32le").write_bytes(example.astype("<f4").tobytes())
    (output / "confidence.f32le").write_bytes(expected.astype("<f4").tobytes())


def train(cache, output):
    torch.set_num_threads(2)
    torch.use_deterministic_algorithms(True)
    torch.manual_seed(SEED)
    rng = np.random.default_rng(SEED)
    photos = training_images(cache)
    model = ScratchUNet().to(memory_format=torch.channels_last)
    optimizer = torch.optim.AdamW(model.parameters(), lr=0.0015)
    schedule = torch.optim.lr_scheduler.CosineAnnealingLR(optimizer, STEPS, eta_min=0.00015)
    for step in range(STEPS):
        images, masks = zip(*(sample(photos[rng.integers(len(photos))], rng) for _ in range(BATCH)))
        rgb, labels = torch.from_numpy(np.stack(images)), torch.from_numpy(np.stack(masks))
        logits = model.logits(rgb.contiguous(memory_format=torch.channels_last))
        weighted = nnf.binary_cross_entropy_with_logits(logits, labels, pos_weight=torch.tensor(5.0))
        confidence = logits.sigmoid()
        union = confidence.sum() + labels.sum()
        dice = 1 - (2 * (confidence * labels).sum() + 1) / (union + 1)
        loss = weighted + 0.5 * dice
        optimizer.zero_grad(set_to_none=True)
        loss.backward()
        optimizer.step()
        schedule.step()
        if (step + 1) % 100 == 0:
            print(f"step {step + 1}: {loss.item():.4f}", flush=True)
    # Procedural vector carries no source photograph pixels.
    synthetic_reference = np.random.default_rng(7).uniform(0.1, 0.9, (1, 3, TILE, TILE)).astype(np.float32)
    write_graph(model, output, synthetic_reference)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    train(args.cache, args.output)
