#!/usr/bin/env python3
"""Generate CC0 synthetic references without importing or invoking Quanta."""
from decimal import Decimal as D, ROUND_HALF_UP, getcontext
import hashlib
import json
from pathlib import Path
import struct
import zlib


getcontext().prec = 70
HERE = Path(__file__).resolve().parent
WIDTH, HEIGHT = 16, 12
MAXIMUM = D(65535)


def chunk(name, data):
    return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))


def png(width, height, pixels, orientation=1):
    rows = b"".join(b"\0" + b"".join(struct.pack(">4H", *p) for p in pixels[y * width:(y + 1) * width])
                    for y in range(height))
    exif = b"II" + struct.pack("<HIHHHIHI", 42, 8, 1, 274, 3, 1, orientation, 0) + b"\0\0"
    return b"\x89PNG\r\n\x1a\n" + b"".join((
        chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 16, 6, 0, 0, 0)),
        chunk(b"eXIf", exif), chunk(b"IDAT", zlib.compress(rows, 9)), chunk(b"IEND", b""),
    ))


def source(x, y):
    # Unequal channels, alternating fine detail, near-black values, and straight alpha.
    return (800 + 1700 * x + 200 * (y % 2), 300 + 2100 * y + 100 * (x % 2),
            100 + 700 * (x + y), (65535, 32768, 49152)[(x + 2 * y) % 3])


def decode(value, interpretation):
    value = D(value) / MAXIMUM
    if interpretation == "scene-linear-srgb-v1":
        return value
    return value / D("12.92") if value <= D("0.04045") else ((value + D("0.055")) / D("1.055")) ** D("2.4")


def encode(value):
    value = max(D(0), min(D(1), value))
    return D("12.92") * value if value <= D("0.0031308") else D("1.055") * value ** (D(1) / D("2.4")) - D("0.055")


def reference(case, variant):
    x0, y0, width, height = case["crop"]
    mx, my, mw, mh = case["selection"]
    floats, samples = [], []
    for y in range(y0, y0 + height):
        for x in range(x0, x0 + width):
            sx, sy = (x, y) if case["orientation"] == 1 else (y, HEIGHT - 1 - x)
            raw = source(sx, sy)
            rgb = [decode(c, case["interpretation"]) for c in raw[:3]]
            if mx <= x < mx + mw and my <= y < my + mh:
                rgb = [c * D(2) ** D(str(variant["ev"])) * D(str(g))
                       for c, g in zip(rgb, variant["gains"])]
            alpha = D(raw[3]) / MAXIMUM
            floats.extend(float(c) for c in [*rgb, alpha])
            samples.append([int((encode(c) * MAXIMUM).to_integral_value(rounding=ROUND_HALF_UP)) for c in rgb] + [raw[3]])
    return struct.pack("<" + "d" * len(floats), *floats), png(width, height, samples)


def main():
    variants = {
        "natural": {"ev": 0.5, "gains": [1, 1, 1]},
        "warm": {"ev": 0.25, "gains": [1.125, 1, 0.875]},
        "refined": {"ev": 0.375, "gains": [1.0625, 1, 0.9375]},
    }
    cases = [
        {"id": "linear", "orientation": 1, "interpretation": "scene-linear-srgb-v1",
         "crop": [2, 1, 12, 10], "selection": [4, 3, 6, 5]},
        {"id": "rotated-srgb", "orientation": 6, "interpretation": "srgb-v1",
         "crop": [1, 2, 10, 12], "selection": [3, 4, 5, 6]},
    ]
    assets = {}

    def write(name, data):
        (HERE / name).write_bytes(data)
        assets[name] = hashlib.sha256(data).hexdigest()
        return name

    for case in cases:
        case["source"] = write(case["id"] + "-source.png", png(WIDTH, HEIGHT,
            [source(x, y) for y in range(HEIGHT) for x in range(WIDTH)], case["orientation"]))
        case["references"] = {}
        for name, variant in variants.items():
            working, delivery = reference(case, variant)
            prefix = case["id"] + "-" + name
            case["references"][name] = {
                "working": write(prefix + ".rgba-f64le", working),
                "png": write(prefix + ".png", delivery),
            }
    manifest = {
        "brief": "Offer a natural lift and a warmer alternative inside the selection; preserve every outside pixel and straight alpha. Choose warm, reduce its warmth and lift it slightly, then save and deliver that refinement.",
        "refine": "warm",
        "working_max_abs": 0.0000003,
        "png16_max_code_error": 1,
        "variants": variants, "cases": cases, "sha256": assets,
    }
    (HERE / "cases.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    main()
