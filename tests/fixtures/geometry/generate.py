#!/usr/bin/env python3
"""Regenerate the synthetic chart and the Lensfun comparison values."""
import argparse
import ctypes as C
import hashlib
import json
import math
from pathlib import Path
import struct
import zlib


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
WIDTH, HEIGHT = 96, 64
MARKER = (29.5, 22.5)
CORNERS = ((0.05, 0.10), (0.91, 0.05), (0.96, 0.92), (0.08, 0.86))
PROFILE = "canon-efs-17-55-17-f28-10m-v1"
UPSTREAM = "37238fcef563196fb798f6151cb9023968b26c40"


def sample(x, y):
    if 28 <= x <= 31 and 21 <= y <= 23:
        rgb = (0.9, 0.2, 0.6)
    else:
        rgb = (x / 128, y / 128, (x + y) / 256)
    return tuple(round(channel * 65535) for channel in rgb)


def png_chunk(name, contents):
    return struct.pack(">I", len(contents)) + name + contents + struct.pack(">I", zlib.crc32(name + contents))


def chart(orientation):
    image = bytearray()
    for y in range(HEIGHT):
        image += b"\0"
        for x in range(WIDTH):
            image += struct.pack(">3H", *sample(x, y))
    exif = b"II" + struct.pack("<HIHHHIHI", 42, 8, 1, 274, 3, 1, orientation, 0) + b"\0\0"
    return b"\x89PNG\r\n\x1a\n" + b"".join((
        png_chunk(b"IHDR", struct.pack(">IIBBBBB", WIDTH, HEIGHT, 16, 2, 0, 0, 0)),
        png_chunk(b"gAMA", struct.pack(">I", 100000)),
        png_chunk(b"eXIf", exif),
        png_chunk(b"IDAT", zlib.compress(image, level=9)),
        png_chunk(b"IEND", b""),
    ))


def sample_interpolated(point, channel):
    x = min(WIDTH - 1, max(0, point[0]))
    y = min(HEIGHT - 1, max(0, point[1]))
    x0, y0 = int(x), int(y)
    xs, ys = (x0, min(x0 + 1, WIDTH - 1)), (y0, min(y0 + 1, HEIGHT - 1))
    wx, wy = (1 - x + x0, x - x0), (1 - y + y0, y - y0)
    return sum(ax * ay * sample(px, py)[channel] / 65535
               for px, ax in zip(xs, wx) for py, ay in zip(ys, wy))


class LensOracle:
    def __init__(self, library, database):
        lf = C.CDLL(str(library))
        vp, f, i, b, s, fp = C.c_void_p, C.c_float, C.c_int, C.c_bool, C.c_char_p, C.POINTER(C.c_float)
        self.db_create = bind(lf, "lf_db_create", vp, [])
        self.db_load = bind(lf, "lf_db_load_path", i, [vp, s])
        self.find = bind(lf, "lf_db_find_lenses", C.POINTER(vp), [vp, vp, s, s, i])
        self.modifier = bind(lf, "lf_modifier_create", vp, [vp, f, f, i, i, i, b])
        self.enable_distortion = bind(lf, "lf_modifier_enable_distortion_correction", i, [vp])
        self.enable_tca = bind(lf, "lf_modifier_enable_tca_correction", i, [vp])
        self.enable_vignette = bind(lf, "lf_modifier_enable_vignetting_correction", i, [vp, f, f])
        self.geometry = bind(lf, "lf_modifier_apply_geometry_distortion", b, [vp, f, f, i, i, fp])
        self.subpixel = bind(lf, "lf_modifier_apply_subpixel_distortion", b, [vp, f, f, i, i, fp])
        self.color = bind(lf, "lf_modifier_apply_color_modification", b, [vp, vp, f, f, i, i, i, i])
        self.db = self.db_create()
        assert self.db_load(self.db, str(database).encode()) == 0
        matches = self.find(self.db, None, b"Canon", b"Canon EF-S 17-55mm f/2.8 IS USM", 0)
        lens = matches[0]
        assert lens
        self.normal, self.reverse, self.channels, self.gain = [
            self.modifier(lens, 17.0, 1.622, WIDTH, HEIGHT, 3, inverse)
            for inverse in (False, True, False, False)
        ]
        assert self.enable_distortion(self.normal) & 8
        assert self.enable_distortion(self.reverse) & 8
        assert self.enable_tca(self.channels) & 1
        assert self.enable_vignette(self.gain, 2.8, 10.0) & 2

    def coordinates(self, point, inverse=False):
        result = (C.c_float * 2)()
        assert self.geometry(self.reverse if inverse else self.normal, *point, 1, 1, result)
        return tuple(result)

    def corrections(self, x, y):
        corrected = self.coordinates((x, y))
        channels = (C.c_float * 6)()
        assert self.subpixel(self.channels, x, y, 1, 1, channels)
        gain = C.c_float(1.0)
        assert self.color(self.gain, C.byref(gain), x, y, 1, 1, 3, 4)
        return {
            "point": [x, y],
            "baseline": [value / 65535 for value in sample(x, y)],
            "lens_distortion": [sample_interpolated(corrected, c) for c in range(3)],
            "lens_chromatic_aberration": [sample_interpolated(channels[2*c:2*c+2], c) for c in range(3)],
            "lens_vignette": [value * gain.value / 65535 for value in sample(x, y)],
            "distortion_source_center": [value + 0.5 for value in corrected],
        }


def bind(library, name, result, arguments):
    function = getattr(library, name)
    function.restype = result
    function.argtypes = arguments
    return function


def orient(point, orientation):
    x, y = point
    w, h = WIDTH, HEIGHT
    return [(x, y), (w-x, y), (w-x, h-y), (x, h-y), (y, x), (h-y, x), (h-y, w-x), (y, w-x)][orientation - 1]


def homography(src, dst):
    """Solve the eight homogeneous equations by ordinary pivoted elimination."""
    equations = []
    for (x, y), (u, v) in zip(src, dst):
        equations += [[x, y, 1, 0, 0, 0, -x*u, -y*u, u], [0, 0, 0, x, y, 1, -x*v, -y*v, v]]
    for idx in range(8):
        pivot = max(range(idx, 8), key=lambda i: abs(equations[i][idx]))
        equations[idx], equations[pivot] = equations[pivot], equations[idx]
        scale = equations[idx][idx]
        equations[idx] = [v / scale for v in equations[idx]]
        for other in range(8):
            if other != idx:
                scale = equations[other][idx]
                equations[other] = [a - scale*b for a, b in zip(equations[other], equations[idx])]
    return [equation[-1] for equation in equations]


def placement(oracle, orientation):
    w, h = (WIDTH, HEIGHT) if orientation <= 4 else (HEIGHT, WIDTH)
    a, b, c, d, e, f, g, h_den = homography(CORNERS, ((0, 0), (1, 0), (1, 1), (0, 1)))
    crop_w, crop_h = (w - 8, h - 10)
    edge = 70
    preview_w = math.floor(edge * crop_w / max(crop_w, crop_h) + 0.5)
    preview_h = math.floor(edge * crop_h / max(crop_w, crop_h) + 0.5)

    def project(point):
        pixel_indices = [v - 0.5 for v in point]
        corrected = [v + 0.5 for v in oracle.coordinates(pixel_indices, inverse=True)]
        xp, yp = orient(corrected, orientation)
        x, y = xp / w, yp / h
        denominator = g*x + h_den*y + 1
        u, v = (a*x + b*y + c) / denominator, (d*x + e*y + f) / denominator
        return ((w*u - 4) * preview_w / crop_w, (h*v - 5) * preview_h / crop_h)

    brush_center = project(MARKER)
    radius, feather = 1.6, 1.3
    check = []
    for point in (MARKER, (31.5, 22.5), (29.5, 24.5), (20.5, 16.5)):
        distance = math.dist(project(point), brush_center)
        coverage = min(1.0, max(0.0, 0.5 + 0.5 * (radius - distance) / feather))
        check.append({"observed_pixel_center": orient(point, orientation), "coverage": coverage})
    return {"orientation": orientation, "preview_size": [preview_w, preview_h],
            "crop": [4, 5, crop_w, crop_h], "marker_preview_center": brush_center,
            "radius_frame_pixels": radius, "feather_frame_pixels": feather, "coverage_checks": check}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--lensfun-library", required=True, type=Path)
    parser.add_argument("--lensfun-database", required=True, type=Path)
    args = parser.parse_args()
    oracle = LensOracle(args.lensfun_library.resolve(), args.lensfun_database.resolve())
    assets = []
    for orientation in range(1, 9):
        path = HERE / f"chart-{orientation}.png"
        data = chart(orientation)
        path.write_bytes(data)
        assets.append({"path": path.name, "sha256": hashlib.sha256(data).hexdigest()})
    calibration = ROOT / f"crates/quanta-core/calibrations/{PROFILE}.json"
    manifest = {
        "fixture": "linear RGB16 3:2 analytic chart with asymmetric marker and eight eXIf orientations",
        "asset_license": "CC0-1.0", "credit": "Quanta contributors", "source_revision": 1,
        "source": "generate.py", "assets": assets,
        "open_interpretation": "scene-linear-srgb-v1",
        "calibration": {"id": PROFILE, "sha256": hashlib.sha256(calibration.read_bytes()).hexdigest(),
                        "lensfun_git_revision": UPSTREAM, "license": "CC-BY-SA-3.0"},
        "stage": "unclipped linear sRGB working RGB, after the named correction",
        "frame": "continuous edge-origin canvas, with (0.5, 0.5) the first pixel center",
        "comparison": {"lens_sample_max_abs": 0.000005, "coordinate_max_abs_px": 0.00015,
                       "coverage_max_abs": 0.0003},
        "lens_expected": [oracle.corrections(x, y) for x, y in ((75, 15), (8, 48), (43, 31), (88, 55))],
        "source_marker_center": MARKER, "corners": CORNERS, "long_edge": 70,
        "placement_expected": [placement(oracle, orientation) for orientation in range(1, 9)],
    }
    (HERE / "cases.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    main()
