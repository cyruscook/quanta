#!/usr/bin/env python3
"""Generate a small TIFF 6.0 RGB16 chart without an image-library oracle."""

from hashlib import sha256
import json
from pathlib import Path
from struct import pack


DIRECTORY = Path(__file__).resolve().parent
WIDTH, HEIGHT = 3, 2
PIXELS = [
    [4096, 8192, 12288],
    [0, 65535, 32768],
    [65535, 0, 1],
    [30000, 20000, 10000],
    [500, 1000, 2000],
    [65535, 65535, 65535],
]


def chart(endian, marker):
    short, long = 3, 4
    packed_pixels = pack(endian + "18H", *(sample for pixel in PIXELS for sample in pixel))
    entries = [
        (256, long, [WIDTH]),
        (257, long, [HEIGHT]),
        (258, short, [16, 16, 16]),
        (259, short, [1]),  # Uncompressed
        (262, short, [2]),  # RGB
        (273, long, [0]),  # Strip offset, filled below
        (274, short, [6]),  # Rotate clockwise 90° for presentation
        (277, short, [3]),  # Samples per pixel
        (278, long, [HEIGHT]),  # Rows per strip
        (279, long, [len(packed_pixels)]),
        (284, short, [1]),  # Interleaved samples
        (339, short, [1, 1, 1]),  # Unsigned integers
    ]
    extra_start = 8 + 2 + 12 * len(entries) + 4
    strip_offset = extra_start + 2 * 6
    directory = bytearray(pack(endian + "H", len(entries)))
    extra_values = bytearray()
    for tag, field_type, values in entries:
        if tag == 273:
            values = [strip_offset]
        item_format = "H" if field_type == short else "I"
        data = pack(endian + item_format * len(values), *values)
        if len(data) > 4:
            offset = extra_start + len(extra_values)
            extra_values.extend(data)
            data = pack(endian + "I", offset)
        directory += pack(endian + "HHI4s", tag, field_type, len(values), data.ljust(4, b"\0"))
    directory += pack(endian + "I", 0)  # No next IFD
    return marker + pack(endian + "HI", 42, 8) + directory + extra_values + packed_pixels


def main():
    cases = []
    for name, endian, marker in [("little", "<", b"II"), ("big", ">", b"MM")]:
        file = f"linear-rgb16-{name}.tiff"
        data = chart(endian, marker)
        (DIRECTORY / file).write_bytes(data)
        cases.append({"file": file, "byte_order": name, "sha256": sha256(data).hexdigest()})
    manifest = {
        "source": "generate.py",
        "source_url": "https://github.com/cyruscook/quanta/blob/main/tests/fixtures/linear-tiff/generate.py",
        "source_revision": "linear-tiff-rgb16-v1",
        "license": "CC0-1.0",
        "credit": "Quanta contributors",
        "stage": "Decoded scene-linear samples and post-exposure working RGB",
        "frame": "3 x 2 encoded raster, orientation 6, 2 x 3 upright working frame",
        "dependencies": {"decoder": "tiff-0.11.3-rgb16-v1", "profile": "scene-linear-srgb-v1"},
        "request": {"plane": 0, "interpretation": "scene-linear-srgb-v1"},
        "width": WIDTH,
        "height": HEIGHT,
        "orientation": 6,
        "expected_rgb16": PIXELS,
        "expected_derivation": "TIFF 6.0 directory and RGB sample bytes written by the generator. Divide by 65535 and double the marker channels for +1 EV.",
        "comparison": "Exact independently generated sample codes; relative tolerance 1e-6 for reported working values.",
        "cases": cases,
    }
    (DIRECTORY / "cases.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
