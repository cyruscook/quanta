"""Check the pinned third-party dust checkpoint on CPU using its documented BGR input."""

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import sys
import time

import numpy as np
import onnx
import torch
from torch import nn

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from evaluate import components, image_rgb, load_session, measure, paired_regions

UPSTREAM = {
    "unet.py": "925fb46b8ec80d37e59d441bea7df468a94b1fe6d1bfbea5f591a13d3a448dc5",
    "dust8_19.pth": "ae06c997df165e21820bf1820dc8e5722e9ae0e896391b6ed124a85667fc974a",
}
TILE = 256
HALO = 48
TEST_THRESHOLDS = [0.35, 0.5, 0.65, 0.8, 0.95]


class BGRAdapter(nn.Module):
    def __init__(self, model):
        super().__init__()
        self.model = model

    def forward(self, rgb):
        return self.model(rgb[:, [2, 1, 0], :, :])


def load_original(base):
    for filename, digest in UPSTREAM.items():
        if hashlib.sha256((base / filename).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Upstream checksum mismatch for {filename}")
    spec = importlib.util.spec_from_file_location("videogorillas_unet", base / "unet.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    model = module.UNet(
        in_channels=3, wf=4, depth=4, n_classes=1,
        padding=True, up_mode="upconv", batch_norm=True,
    )
    model.load_state_dict(torch.load(base / "dust8_19.pth", weights_only=True, map_location="cpu"))
    return BGRAdapter(model).eval()


def infer_crop(session, image):
    h, w = image.shape[:2]
    core = TILE - HALO * 2
    pad = [(HALO, HALO + (-h) % core), (HALO, HALO + (-w) % core), (0, 0)]
    padded = np.pad(image, pad, mode="edge")
    confidence = np.empty((h, w), dtype=np.float32)
    for y in range(0, h, core):
        for x in range(0, w, core):
            tile = padded[y:y + TILE, x:x + TILE].transpose(2, 0, 1)
            tile = np.ascontiguousarray(tile[None], dtype=np.float32) / 255
            predicted, = session.run(["confidence"], {"srgb": tile})
            yy, xx = min(core, h - y), min(core, w - x)
            confidence[y:y + yy, x:x + xx] = predicted[0, 0, HALO:HALO + yy, HALO:HALO + xx]
    return confidence


def probe(args):
    torch.set_num_threads(1)
    model = load_original(args.upstream)
    vector = np.random.default_rng(92).uniform(0.1, 0.9, (1, 3, TILE, TILE)).astype(np.float32)
    tensor = torch.from_numpy(vector)
    args.output.mkdir(parents=True, exist_ok=True)
    graph = args.output / "dust8_19-probe.onnx"
    torch.onnx.export(
        model, tensor, str(graph), input_names=["srgb"], output_names=["confidence"],
        opset_version=17, dynamo=False,
    )
    onnx.checker.check_model(onnx.load(graph))
    session = load_session(graph)
    with torch.no_grad():
        expected = model(tensor).numpy()
    actual, = session.run(["confidence"], {"srgb": vector})
    np.testing.assert_allclose(actual, expected, rtol=1e-4, atol=1e-5)
    file = args.cache / "FILM-R" / "provia100_135_3.jpg"
    clean_file = file.with_name("provia100_135_3_restored.jpg")
    damaged = image_rgb(file)[512:1536, 1024:2048]
    restored = image_rgb(clean_file)[512:1536, 1024:2048]
    started = time.perf_counter()
    confidence = infer_crop(session, damaged)
    measured = time.perf_counter() - started
    labels = paired_regions(damaged, restored)
    result = {
        "graph_sha256": hashlib.sha256(graph.read_bytes()).hexdigest(),
        "graph_bytes": graph.stat().st_size,
        "vector_max_absolute_error": float(np.max(np.abs(actual - expected))),
        "seconds": measured, "split": "development", "original": file.name,
        "crop": [1024, 512, 2048, 1536],
        "operating_points": [
            {"threshold": t, **measure(*components(confidence >= t), labels)}
            for t in TEST_THRESHOLDS
        ],
    }
    (args.output / "probe.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream", type=Path)
    parser.add_argument("cache", type=Path)
    parser.add_argument("output", type=Path)
    probe(parser.parse_args())
