"""Shared inputs and deterministic file handling for CPU model probes."""

import hashlib
import json
from pathlib import Path
from time import perf_counter
import urllib.request

import numpy as np
import onnxruntime as ort
from PIL import Image, ImageOps

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / "tests/fixtures/segmentation-held-out"
FIXTURE_DIGESTS = {
    "lunar-astronaut.png": "5a2b0b3268a9eb79fb73b407fb4a3091ad9e3dda025c83f827409a84cbed1f69",
    "lunar-astronaut-mask.png": "bb81b98614f073245cd3a113e79f610ae1371c29e2c59115332c6d35a6176ed4",
}


def verify_fixtures():
    for name, digest in FIXTURE_DIGESTS.items():
        if hashlib.sha256((FIXTURES / name).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected frozen fixture digest for {name}")


def thresholds(feature):
    return json.loads((HERE / "gates.json").read_text())[feature]


def fetch_verified(url, path, sha256):
    if not path.exists():
        with urllib.request.urlopen(url, timeout=120) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != sha256:
            raise ValueError(f"Invalid download digest for {url}")
        path.write_bytes(data)
    if hashlib.sha256(path.read_bytes()).hexdigest() != sha256:
        raise ValueError(f"Invalid cached digest for {path}")
    return path


def aspect_stretched_rgb(path, size):
    with Image.open(path) as image:
        display = ImageOps.exif_transpose(image).convert("RGB")
        return np.asarray(display.resize((size, size), Image.Resampling.BILINEAR), dtype=np.float32) / 255


def ort_session(path):
    options = ort.SessionOptions()
    options.intra_op_num_threads = options.inter_op_num_threads = 1
    return ort.InferenceSession(path, options, providers=["CPUExecutionProvider"])


def write_array(path, values, dtype="<f4"):
    path.write_bytes(np.asarray(values, dtype=dtype, order="C").tobytes())


def timed(function):
    start = perf_counter()
    value = function()
    return value, round((perf_counter() - start) * 1000, 3)
