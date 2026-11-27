"""Generate the release chart and its pixel-center foreground labels."""

from pathlib import Path
import struct
import zlib


WIDTH, HEIGHT = 256, 192
HERE = Path(__file__).resolve().parent


def png(path, color_type, rows):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, color_type, 0, 0, 0)
    image = zlib.compress(b"".join(b"\0" + row for row in rows), level=9)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", image) + chunk(b"IEND", b""))


def sample(x, y):
    dx, dy = x - 88, y - 87
    radius_squared = dx * dx + dy * dy
    if radius_squared <= 49 * 49:
        normal_z = (49 * 49 - radius_squared) ** 0.5
        light = max(0.0, (-0.32 * dx - 0.47 * dy + 0.82 * normal_z) / 49)
        return (int(116 + 127 * light), int(53 + 94 * light), int(16 + 35 * light)), 255

    if 167 <= x < 222 and 100 <= y < 140:
        return (76, 139, 185), 0

    shadow = max(0.0, 1 - ((x - 95) / 49) ** 2 - ((y - 137) / 12) ** 2)
    level = int(26 + y / 9 - 13 * shadow)
    return (level, level + 8, level + 12), 0


image_rows, mask_rows = [], []
for y in range(HEIGHT):
    image_row, mask_row = bytearray(), bytearray()
    for x in range(WIDTH):
        color, coverage = sample(x + 0.5, y + 0.5)
        image_row.extend(color)
        mask_row.append(coverage)
    image_rows.append(image_row)
    mask_rows.append(mask_row)

png(HERE / "orange-ball.png", 2, image_rows)
png(HERE / "orange-ball-mask.png", 0, mask_rows)
