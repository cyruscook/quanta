#!/usr/bin/env python3
"""Write the Quanta reference DNG fixtures from an audited portrait and a numeric chart."""

import argparse
from hashlib import sha256
from pathlib import Path
from struct import pack

from PIL import Image


HERE = Path(__file__).resolve().parent
PORTRAIT_SHA256 = "48ec9cf67370232767b830a776f80372539b14d9695e7418bebea999eef9ae3c"
CFA = (0, 1, 1, 2)
# D65 XYZ to linear sRGB, encoded with 1e7 as the rational denominator.
MATRIX = (32404542, -15371385, -4985314, -9692660, 18760108, 415560, 556434, -2040259, 10572252)


def dng(path, width, height, samples, area, black, white, *, bayer, orientation):
    """Write a single, little-endian, uncompressed strip and its DNG 1.4 IFD."""
    strip = pack(f"<{len(samples)}H", *samples)
    entries = {}

    def add(tag, kind, values):
        if kind in (1, 2):
            entries[tag] = (kind, len(values), bytes(values))
            return
        data_type = {3: "H", 4: "I", 5: "II", 10: "ii"}[kind]
        entries[tag] = (kind, len(values), b"".join(
            pack(f"<{data_type}", *(value if isinstance(value, tuple) else (value,)))
            for value in values
        ))

    components = 1 if bayer else 3
    for tag, val in [(256, width), (257, height), (273, 0), (278, height), (279, len(strip))]:
        add(tag, 4, [val])
    for tag, vals in [(258, [16] * components), (259, [1]), (262, [32803 if bayer else 34892]),
                      (274, [orientation]), (277, [components]), (284, [1]), (50778, [21])]:
        add(tag, 3, vals)
    add(271, 2, b"Quanta\0")
    add(272, 2, b"Quanta Reference Camera\0")
    add(50706, 1, [1, 4, 0, 0])
    add(50707, 1, [1, 1, 0, 0])
    add(50708, 2, b"Quanta Reference Camera\0")
    add(50713, 3, [2, 2] if bayer else [1, 1])
    add(50714, 3, black)
    add(50717, 4, white)
    add(50721, 10, [(value, 10_000_000) for value in MATRIX])
    add(50728, 5, [(1, 2), (1, 1), (2, 3)])
    add(50829, 4, area)
    if bayer:
        add(33421, 3, [2, 2])
        add(33422, 1, CFA)
        add(50710, 1, [0, 1, 2])
        add(50711, 3, [1])

    base = 8 + 2 + len(entries) * 12 + 4
    blobs = bytearray()
    ifd = bytearray(pack("<H", len(entries)))
    strip_offset_slot = None
    for tag, (kind, count, encoded) in sorted(entries.items()):
        ifd.extend(pack("<HHI", tag, kind, count))
        if tag == 273:
            strip_offset_slot = len(ifd)
        if len(encoded) <= 4:
            ifd.extend(encoded.ljust(4, b"\0"))
        else:
            ifd.extend(pack("<I", base + len(blobs)))
            blobs.extend(encoded)
            if len(blobs) % 2:
                blobs.append(0)
    ifd[strip_offset_slot:strip_offset_slot + 4] = pack("<I", base + len(blobs))
    path.write_bytes(b"II\x2a\x00\x08\x00\x00\x00" + ifd + b"\0" * 4 + blobs + strip)
    print(f"{path.name} file {sha256(path.read_bytes()).hexdigest()}")
    print(f"{path.name} u16le sensor plane {sha256(strip).hexdigest()}")


def srgb_to_linear(encoded):
    value = encoded / 255.0
    return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4


def portrait(reference):
    if sha256(reference.read_bytes()).hexdigest() != PORTRAIT_SHA256:
        raise SystemExit("The portrait source JPEG differs from the pinned NASA asset")
    width, height = 256, 320
    black = [64, 65, 66, 67]
    white = 16383
    neutral = [0.5, 1.0, 2 / 3]
    with Image.open(reference) as image:
        image = image.convert("RGB").resize((width, height), Image.Resampling.LANCZOS)
        samples = []
        for row in range(-1, height + 1):
            for col in range(-1, width + 1):
                site = row % 2 * 2 + col % 2
                level = black[site]
                if 0 <= row < height and 0 <= col < width:
                    channel = CFA[site]
                    encoded = image.getpixel((col, row))[channel]
                    linear = srgb_to_linear(encoded) * neutral[channel] * 0.62
                    level += round(linear * (white - level))
                samples.append(level)
    dng(HERE / "portrait.dng", width + 2, height + 2, samples, [1, 1, height + 1, width + 1],
        black, [white], bayer=True, orientation=1)


def linear_chart():
    width, height = 7, 5
    black, white = [16, 32, 48], [4095, 8191, 16383]
    samples = []
    for row in range(height):
        for col in range(width):
            for channel, (low, high) in enumerate(zip(black, white)):
                value = low + (137 * col + 401 * row) * (channel + 1)
                if (col, row) == (2 + channel, 2):
                    value = high
                samples.append(value)
    dng(HERE / "linear.dng", width, height, samples, [1, 1, 4, 6], black, white, bayer=False, orientation=6)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("portrait_source", type=Path)
    args = parser.parse_args()
    portrait(args.portrait_source)
    linear_chart()
