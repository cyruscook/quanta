"""Generate frozen replay vectors with scalar double-precision arithmetic."""

import argparse
from itertools import product
import json
from pathlib import Path
import struct

HERE = Path(__file__).resolve().parent


def srgb_to_linear(value):
    return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4


def linear_to_srgb(value):
    return 12.92 * value if value <= 0.0031308 else 1.055 * value ** (1 / 2.4) - 0.055


def clamp(value):
    return min(1.0, max(0.0, value))


def save_json(name, value):
    (HERE / name).write_text(json.dumps(value, indent=2, allow_nan=False) + "\n")


def grade_vectors():
    # Include out-of-gamut vertices and cross terms to cover interpolation order.
    table = {
        (r, g, b): (0.1 + 0.25 * r + 0.5 * g + 0.18 * r * b,
                    0.2 * g + 0.6 * b + 0.1 * r * g,
                    -0.1 + 0.8 * r + 0.35 * b * g)
        for b, g, r in product([0, 1], repeat=3)
    }
    (HERE / "grade-table.f32le").write_bytes(b"".join(struct.pack("<3f", *rgb) for rgb in table.values()))

    def grade(pixel, strength, coverage):
        lower = [clamp(v) for v in pixel[:3]]
        pos = [linear_to_srgb(x) for x in lower]
        out = [0.0] * 3
        for origin, rgb in table.items():
            x, y, z = [on if hi else 1 - on for hi, on in zip(origin, pos)]
            out = [total + sample * x * y * z for total, sample in zip(out, rgb)]
        t = strength * coverage
        return [
            source + t * (srgb_to_linear(clamp(channel)) - bounded)
            for source, bounded, channel in zip(pixel, lower, out)
        ] + pixel[3:]

    vectors = []
    for pixel, strength, coverage in [
        ([0.18, 0.18, 0.18, 1.0], 0.62, 0.75),
        ([0.42, 0.23, 0.15, 1.0], 1.0, 1.0),
        ([1.0, 1.0, 1.0, 0.45], 1.0, 1.0),
        ([1.0, 0.0, 0.0, 0.25], 1.0, 1.0),
        ([0.0, 1.0, 0.0, 1.0], 1.0, 1.0),
        ([0.0, 0.0, 1.0, 1.0], 1.0, 1.0),
        ([0.0, 0.01, 0.52, 1.0], 1.0, 0.25),
        ([-0.15, 1.21, 0.19, 0.32], 0.88, 1.0),
        ([-0.0, 0.5182, 1.11, 0.13], 1.0, 0.0),
        ([0.18, -0.0, 0.92, 0.46], 0.0, 1.0),
        ([0.12, 0.71, 0.28, 0.0], 1.0, 1.0),
    ]:
        exact = strength == 0.0 or coverage == 0.0 or pixel[3] == 0.0
        vectors.append(dict(pixel=pixel, strength=strength, coverage=coverage, exact=exact,
                            rgba=pixel if exact else grade(pixel, strength, coverage)))
    save_json("grade-vectors.json", vectors)


def depth_vectors():
    codes = [[65535, 16384, 14746], [58982, 20480, 0]]
    data = b"".join(struct.pack("<3H", *row) for row in codes)
    (HERE / "depth-grid.u16le").write_bytes(data)
    vectors = []
    for position, span in [
        ([0.0, 0.0], [0.8, 1.0, 0.0]),
        ([0.05, 0.70], [0.2, 0.5, 0.1]),
        ([0.30, 0.25], [0.8, 1.0, 0.2]),
        ([0.30, 0.25], [0.5, 0.65, 0.2]),
        ([0.70, 0.5], [0.0, 0.18, 0.2]),
        ([0.90, 0.30], [0.15, 0.18, 0.2]),
        ([1.0, 1.0], [0.0, 0.0, 0.0]),
        ([1.0, 1.0], [0.3, 0.8, 0.0]),
        ([0.50, 0.50], [0.2, 0.35, 0.04]),
        ([0.50, 0.50], [0.35, 0.7, 0.04]),
    ]:
        x, y = (clamp((p * n - 0.5) / (n - 1)) * (n - 1)
                for p, n in zip(position, [3, 2]))
        depth = sum(
            code / 65535 * max(0, 1 - abs(i - x)) * max(0, 1 - abs(j - y))
            for j, row in enumerate(codes) for i, code in enumerate(row)
        )
        start, end, feather = span
        distance = max(start - depth, depth - end, 0)
        t = clamp(1 - distance / feather) if feather else float(distance == 0)
        vectors.append(dict(position=position, range=span, depth=depth,
                            coverage=3 * t ** 2 - 2 * t ** 3))
    save_json("depth-vectors.json", vectors)


def style_vectors():
    codes = [[0, 65535, 45000], [60000, 42, 13550], [48190, 30000, 6322], [1, 25, 65535]]
    (HERE / "style-grid.u16le").write_bytes(b"".join(struct.pack("<3H", *rgb) for rgb in codes))
    vectors = []
    for xy, pixel, strength, coverage in [
        ([0, 0], [0.18, 0.18, 0.18, 0.3], 1.0, 1.0),
        ([1, 0], [0.1, 0.81, 0.04, 1.0], 0.7, 0.4),
        ([0, 1], [0.3, 0.1, 0.82, 0.55], 0.4, 1.0),
        ([1, 1], [0.28, 0.48, 0.68, 1.0], 0.73, 0.95),
        ([1, 1], [-0.0, 0.90, 0.13, 0.25], 0.0, 1.0),
        ([0, 1], [-0.0, 0.90, 0.13, 0.25], 1.0, 0.0),
        ([1, 0], [-0.0, 0.90, 0.13, 0.0], 1.0, 1.0),
    ]:
        exact = strength == 0.0 or coverage == 0.0 or pixel[3] == 0.0
        rgb = codes[xy[0] + 2 * xy[1]]
        t = strength * coverage
        rgba = [source + t * (srgb_to_linear(code / 65535) - source)
                for source, code in zip(pixel[:3], rgb)] + pixel[3:]
        vectors.append(dict(xy=xy, pixel=pixel, strength=strength, coverage=coverage,
                            exact=exact, rgba=pixel if exact else rgba))
    save_json("style-vectors.json", vectors)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("feature", choices=["grade", "depth", "style", "all"], default="all", nargs="?")
    selected = parser.parse_args().feature
    for name, generate in [("grade", grade_vectors), ("depth", depth_vectors), ("style", style_vectors)]:
        if selected in (name, "all"):
            generate()
