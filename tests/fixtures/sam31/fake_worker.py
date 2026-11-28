"""Deterministic left-half coverage for the transport conformance tests."""

import json
import os
from pathlib import Path
import sys
import time


request = json.load(sys.stdin)
if calls := os.environ.get("QUANTA_SAM31_TEST_CALLS"):
    with Path(calls).open("a", encoding="utf-8") as log:
        log.write(f"{os.getpid()}\n")
if release := os.environ.get("QUANTA_SAM31_TEST_RELEASE"):
    deadline = time.monotonic() + 10
    while not Path(release).is_file():
        if time.monotonic() >= deadline:
            raise TimeoutError("test did not release the segmentation response")
        time.sleep(0.01)
width, height = request["width"], request["height"]
row = bytes([255]) * (width // 2) + bytes(width - width // 2)
Path(request["output"]).write_bytes(row * height)
print(json.dumps({
    "settings": {"source": "conformance test worker", "seed": request["seed"]},
    "preprocessing": {"output_mapping": {"frame": "input raster", "transform": "identity"}},
}))
