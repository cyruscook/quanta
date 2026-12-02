"""Render three feasibility grades from a saved LUT without the predictor or its runtime."""

import argparse
from itertools import product
from pathlib import Path
import json

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / "tests/fixtures/segmentation-held-out"


def srgb_to_linear(value):
    return np.where(value <= 0.04045, value / 12.92, ((value + 0.055) / 1.055) ** 2.4)


def linear_to_srgb(value):
    return np.where(value <= 0.0031308, 12.92 * value, 1.055 * value ** (1 / 2.4) - 0.055)


def sample_table(table, encoded):
    n = table.shape[0] - 1
    coordinates = encoded * n
    low = np.floor(coordinates).astype(np.intp)
    fractions = coordinates - low
    mapped = np.zeros_like(encoded)
    for corner in product(range(2), repeat=3):
        red, green, blue = np.moveaxis(np.minimum(low + corner, n), -1, 0)
        weights = np.prod(np.where(corner, fractions, 1 - fractions), axis=-1)
        mapped += table[blue, green, red] * weights[..., None]
    return np.clip(mapped, 0, 1)


def load_array(path, mode):
    with Image.open(path) as image:
        return np.asarray(image.convert(mode), dtype=np.float64) / 255


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lut", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    table = np.fromfile(args.lut, "<f4").reshape(33, 33, 33, 3)
    if not np.isfinite(table).all():
        raise ValueError("Non-finite LUT sample")
    picture = load_array(FIXTURES / "lunar-astronaut.png", "RGB")
    mask = load_array(FIXTURES / "lunar-astronaut-mask.png", "L")[:, :, None]
    source = srgb_to_linear(picture)
    mapped = srgb_to_linear(sample_table(table, picture))
    args.output.mkdir(parents=True, exist_ok=True)
    output = {}
    for name, strength, coverage in [
        ("full", 1.0, 1.0), ("gentle", 0.45, 1.0), ("subject", 0.75, mask),
    ]:
        graded = source + (mapped - source) * strength * coverage
        rgb = np.clip(linear_to_srgb(graded), 0, 1)
        codes = np.floor(rgb * 255 + 0.5).astype(np.uint8)
        Image.fromarray(codes).save(args.output / f"grade-{name}.png")
        output[name] = {
            "strength": strength,
            "mean_srgb_absolute_change": float(np.mean(np.abs(rgb - picture))),
            "outside_subject_changed_pixels": int(np.count_nonzero(
                np.any(codes != np.rint(picture * 255), axis=-1) & (mask[:, :, 0] == 0))),
            "endpoint_components_rgb8": int(np.count_nonzero((codes == 0) | (codes == 255))),
        }
    if output["subject"]["outside_subject_changed_pixels"] != 0:
        raise AssertionError("Subject-only grade changed protected pixels")
    print(json.dumps(output, indent=2))


if __name__ == "__main__":
    main()
