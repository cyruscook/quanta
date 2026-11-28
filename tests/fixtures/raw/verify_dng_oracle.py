"""Recompute the real DNG camera reference samples with rawpy 0.28.0 / LibRaw 0.22.2."""

import argparse
import hashlib
import json
from pathlib import Path
import struct

import numpy as np
import rawpy


REAL_DNG = (
    "raspberry-pi-hq-pydng.dng",
    "canon-5d3-adobe-linear.dng",
)
BRADFORD = np.array([
    [0.9555766, -0.0230393, 0.0631636],
    [-0.0282895, 1.0099416, 0.0210077],
    [0.0122982, -0.0204830, 1.3299098],
])
D65 = np.array([0.95047, 1.0, 1.08883])


def forward_matrix(data):
    # Both qualified references are little-endian classic DNG. The profile tags
    # reside in the root directory, which can differ from the raw sample directory.
    assert data[:4] == b"II\x2a\x00"
    root, = struct.unpack_from("<I", data, 4)
    count, = struct.unpack_from("<H", data, root)
    for index in range(count):
        tag, field_type, length, offset = struct.unpack_from("<HHII", data, root + 2 + index * 12)
        if tag == 50965:
            assert field_type == 10 and length == 9
            values = np.frombuffer(data, dtype="<i4", count=18, offset=offset).reshape(3, 3, 2)
            forward = values[:, :, 0] / values[:, :, 1]
            xyz = BRADFORD @ forward
            return (xyz * (D65 / xyz.sum(axis=1))[:, None]).tolist()
    raise ValueError("Missing DNG ForwardMatrix2")


def verify(cache):
    assert rawpy.__version__ == "0.28.0" and rawpy.libraw_version == (0, 22, 2)
    manifest = json.loads(Path(__file__).with_name("manifest.json").read_text())
    for case in manifest["cases"]:
        if case["file"] not in REAL_DNG:
            continue
        expected = case["expected"]
        path = cache / case["file"]
        data = path.read_bytes()
        assert hashlib.sha256(data).hexdigest() == case["sha256"]
        with rawpy.imread(str(path)) as source:
            sizes = source.sizes
            assert [sizes.raw_width, sizes.raw_height] == expected["dimensions"]
            assert [sizes.left_margin, sizes.top_margin, sizes.left_margin + sizes.width,
                    sizes.top_margin + sizes.height] == expected["active_area"]
            assert (sizes.flip, expected["orientation"]) == (0, 1)
            packed = source.raw_image
            if "bayer" in expected:
                rgb = {ord("R"): 0, ord("G"): 1, ord("B"): 2}
                assert [rgb[source.color_desc[site]] for site in source.raw_pattern.flat] == expected["bayer"]
                assert source.black_level_per_channel == expected["black_by_site"]
                assert [source.white_level] * 4 == expected["white_by_site"]
            else:
                assert source.raw_pattern is None
                assert source.black_level_per_channel[:3] == expected["black"]
                assert source.camera_white_level_per_channel[:3] == expected["white"]
                packed = packed[:, :, :3]  # The fourth LibRaw storage channel is padding.
            assert hashlib.sha256(packed.astype("<u2").tobytes(order="C")).hexdigest() == case["sample_sha256"]
            gains = np.array(source.camera_whitebalance[:3]) / source.camera_whitebalance[1]
            assert np.allclose(gains, expected["as_shot_gain"], rtol=0, atol=1e-7)
        print(case["file"], case["sample_sha256"], forward_matrix(data))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    verify(parser.parse_args().cache)
