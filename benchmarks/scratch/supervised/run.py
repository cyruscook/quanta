"""Train and development-gate a dense detector supervised by real repair masks and polygons."""

import argparse
from collections import defaultdict
import hashlib
import json
from pathlib import Path
import sys
from time import perf_counter

import numpy as np
import onnx
import onnxruntime as ort
from PIL import Image
from scipy import ndimage as ndi
import torch
from torch import nn
from torch.nn import functional as F

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from evaluate import GATES, aggregate, components, matched_regions
from reranker.run import source

PROTOCOL = json.loads((HERE / "protocol.json").read_text())
CORPUS = HERE.parent / "reranker/corpus.json"


class ResidualBlock(nn.Module):
    def __init__(self, dilation):
        super().__init__()
        self.spatial = nn.Conv2d(12, 12, 3, padding=dilation, dilation=dilation)
        self.mix = nn.Conv2d(12, 12, 1)

    def forward(self, x):
        return F.relu(x + self.mix(F.relu(self.spatial(x))))


class Detector(nn.Module):
    def __init__(self):
        super().__init__()
        self.stem = nn.Conv2d(14, 12, 3, padding=1)
        self.blocks = nn.Sequential(ResidualBlock(1), ResidualBlock(2), ResidualBlock(4))
        self.output = nn.Conv2d(12, 1, 1)

    def forward(self, rgb):
        def average(values, edge):
            return F.avg_pool2d(values, edge, stride=1, padding=edge // 2)

        fine = rgb - average(rgb, 3)
        middle = rgb - average(rgb, 7)
        broad = rgb - average(rgb, 15)
        # Keep polarity and chroma while allowing the same contrast to recur at
        # different backgrounds and different levels of scan texture.
        luma = middle.mean(dim=1, keepdim=True)
        texture = average(torch.abs(luma), 3)
        normalized = luma / (texture + 0.02)
        features = torch.cat((rgb, fine * 8, middle * 6, broad * 4, texture * 8, normalized), dim=1)
        return self.output(self.blocks(F.relu(self.stem(features))))


class TrainingImage:
    def __init__(self, rgb, regions, rng):
        self.rgb = rgb
        self.mask = np.zeros(rgb.shape[:2], dtype=np.uint8)
        for region in regions:
            self.mask[region.slices] |= region.coverage
        self.positives = np.flatnonzero(self.mask)
        self.regions = regions
        # Run contrast mining at half scale. It supplies centered context
        # around nondefect wires, hairs, texture and adjacent scene edges.
        gray = rgb[::2, ::2].astype(np.float32).mean(axis=2)
        contrast = np.abs(gray - ndi.uniform_filter(gray, 5, mode="nearest"))
        keys = rng.integers(0, contrast.size, 30_000)
        top = keys[np.argsort(contrast.ravel()[keys], kind="stable")[-2500:]]
        self.hard = np.column_stack(np.unravel_index(top, gray.shape)) * 2

    def patch(self, rng):
        height, width = self.mask.shape
        choice = rng.random()
        if self.regions and choice < 0.70:
            # Sample originals and regions evenly so a giant blotch cannot
            # dominate the dust and scratch pixels in the smaller labels.
            region = self.regions[rng.integers(len(self.regions))]
            yy, xx = np.nonzero(region.coverage)
            pivot = rng.integers(len(yy))
            y, x = region.y + yy[pivot], region.x + xx[pivot]
            y += int(rng.integers(-13, 14))
            x += int(rng.integers(-13, 14))
        elif choice < 0.92:
            y, x = self.hard[rng.integers(len(self.hard))]
        else:
            y, x = rng.integers(height), rng.integers(width)
        size = PROTOCOL["patch_edge"]
        factor = rng.choice(PROTOCOL["spatial_augmentation_scales"])
        side = min(round(size * factor), height, width)
        y, x = min(max(y - side // 2, 0), height - side), min(max(x - side // 2, 0), width - side)
        rgb = self.rgb[y:y + side, x:x + side]
        mask = self.mask[y:y + side, x:x + side]
        if side != size:
            rgb = np.asarray(Image.fromarray(rgb).resize((size, size), Image.Resampling.BILINEAR))
            mask = np.asarray(Image.fromarray(mask).resize((size, size), Image.Resampling.NEAREST))
        turns = int(rng.integers(4))
        rgb, mask = np.rot90(rgb, turns), np.rot90(mask, turns)
        if rng.random() < 0.5:
            rgb, mask = rgb[:, ::-1], mask[:, ::-1]
        rgb = rgb.astype(np.float32) / 255
        rgb = np.clip(rgb * rng.uniform(0.8, 1.25) + rng.uniform(-0.12, 0.12), 0, 1)
        return rgb.transpose(2, 0, 1), mask


def freeze_training(cache, records, output):
    torch.manual_seed(PROTOCOL["fit_seed"])
    torch.set_num_threads(2)
    rng = np.random.default_rng(PROTOCOL["fit_seed"])
    groups = defaultdict(list)
    inventory = []
    for record in records:
        if record["split"] != "training":
            continue
        rgb, regions = source(cache, record)
        image = TrainingImage(rgb, regions, rng)
        groups[record["corpus"]].append(image)
        inventory.append({"id": record["id"], "pixels": image.mask.size,
                          "labeled_regions": len(regions), "positive_pixels": len(image.positives)})
    print(json.dumps({"training_originals": inventory}), flush=True)
    (output / "training.json").write_text(json.dumps(inventory, indent=2) + "\n")

    model = Detector().to(memory_format=torch.channels_last)
    optimizer = torch.optim.AdamW(model.parameters(), lr=0.0015, weight_decay=0.001)
    steps = PROTOCOL["steps"]
    schedule = torch.optim.lr_scheduler.CosineAnnealingLR(optimizer, steps, eta_min=0.0002)
    halo = PROTOCOL["halo"]
    crop = np.s_[:, :, halo:-halo, halo:-halo]
    history = []
    values = list(groups.values())
    for step in range(steps):
        batch = []
        for index in range(PROTOCOL["batch"]):
            originals = values[index % len(values)]
            batch.append(originals[rng.integers(len(originals))].patch(rng))
        rgb = torch.from_numpy(np.stack([row[0] for row in batch])).to(memory_format=torch.channels_last)
        mask = torch.from_numpy(np.stack([row[1] for row in batch])).unsqueeze(1)[crop].float()
        logits = model(rgb)[crop]
        probability = torch.sigmoid(logits)
        correct_probability = torch.where(mask > 0, probability, 1 - probability)
        weight = torch.where(mask > 0, 5.0, 1.0)
        classification = (F.binary_cross_entropy_with_logits(logits, mask, reduction="none")
                          * (1 - correct_probability).square() * weight).mean()
        loss = classification
        optimizer.zero_grad(set_to_none=True)
        loss.backward()
        optimizer.step()
        schedule.step()
        history.append(float(loss.detach()))
        if (step + 1) % 100 == 0:
            print(json.dumps({"step": step + 1, "loss": float(np.mean(history[-100:]))}), flush=True)

    class Confidence(nn.Module):
        def __init__(self, network):
            super().__init__()
            self.network = network

        def forward(self, image):
            return torch.sigmoid(self.network(image))

    graph = output / "supervised.onnx"
    torch.onnx.export(Confidence(model.eval()), torch.zeros(1, 3, 160, 160), graph,
                      input_names=["srgb"], output_names=["confidence"], opset_version=17,
                      dynamic_axes={"srgb": {0: "batch"}, "confidence": {0: "batch"}}, dynamo=False)
    onnx.checker.check_model(onnx.load(graph))
    return graph


def infer(session, rgb):
    tile = 160
    halo = PROTOCOL["halo"]
    stride = tile - 2 * halo
    height, width = rgb.shape[:2]
    padded = np.pad(rgb, ((halo, halo + (-height) % stride),
                          (halo, halo + (-width) % stride), (0, 0)), mode="edge")
    confidence = np.empty((height, width), dtype=np.float32)
    locations = [(y, x) for y in range(0, height, stride) for x in range(0, width, stride)]
    for offset in range(0, len(locations), 12):
        group = locations[offset:offset + 12]
        packed = np.ascontiguousarray(
            np.stack([padded[y:y + tile, x:x + tile].transpose(2, 0, 1) for y, x in group]),
            dtype=np.float32,
        ) / 255
        result, = session.run(["confidence"], {"srgb": packed})
        if not np.isfinite(result).all():
            raise ValueError("Detector returned nonfinite confidence")
        for index, (y, x) in enumerate(group):
            h, w = min(stride, height - y), min(stride, width - x)
            confidence[y:y + h, x:x + w] = result[index, 0, halo:halo + h, halo:halo + w]
    return confidence


def development(cache, records, graph, output):
    options = ort.SessionOptions()
    options.intra_op_num_threads = 2
    options.inter_op_num_threads = 1
    session = ort.InferenceSession(graph, options, providers=["CPUExecutionProvider"])
    thresholds = PROTOCOL["thresholds"]
    originals = []
    for record in records:
        if record["split"] != "development":
            continue
        rgb, regions = source(cache, record)
        start = perf_counter()
        confidence = infer(session, rgb)
        elapsed = round(perf_counter() - start, 3)
        rows = []
        for threshold in thresholds:
            labels, areas = components(confidence >= threshold)
            matched = np.count_nonzero(matched_regions(labels, areas, regions))
            rows.append({"matched": int(matched), "proposals": len(areas) - 1,
                         "labels": len(regions), "pixels": labels.size})
        original = {"id": record["id"], "corpus": record["corpus"], "inference_seconds": elapsed,
                    "scores": rows}
        originals.append(original)
        print(json.dumps(original), flush=True)

    limits = GATES["quality"]
    table = []
    for index, threshold in enumerate(thresholds):
        values = {"threshold": threshold}
        eligible = True
        for group, label in [("FILM-AA", "annotated_test"), ("FILM-R", "paired_test")]:
            results = aggregate([row["scores"][index] for row in originals if row["corpus"] == group])
            values[group] = results
            eligible &= (
                (results["precision"] or 0) >= limits[label + "_precision_min"]
                and (results["recall"] or 0) >= limits[label + "_recall_min"]
                and results["false_proposals_per_megapixel"] <= limits[label + "_false_proposals_per_megapixel_max"]
            )
        values["eligible"] = eligible
        table.append(values)
    report = {"graph_sha256": hashlib.sha256(graph.read_bytes()).hexdigest(),
              "graph_bytes": graph.stat().st_size,
              "development": originals, "thresholds": table,
              "eligible": any(row["eligible"] for row in table)}
    (output / "development.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({"gates_pass": report["eligible"], "thresholds": table}), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--graph", type=Path, help="Evaluate development using an existing graph")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    records = json.loads(CORPUS.read_text())["originals"]
    graph = args.graph or freeze_training(args.cache, records, args.output)
    development(args.cache, records, graph, args.output)


if __name__ == "__main__":
    main()
