#!/usr/bin/env python3
"""Calibrate a smaller MI-GAN 256 graph on procedurally generated contexts."""

import argparse
from pathlib import Path

import numpy as np
from onnxruntime.quantization import CalibrationDataReader, QuantFormat, QuantType, quantize_static
from scipy.ndimage import gaussian_filter


class GeneratedContext(CalibrationDataReader):
    def __init__(self):
        rng = np.random.default_rng(651)
        edge = 256
        yy, xx = np.mgrid[:edge, :edge]
        examples = []
        for i in range(4):
            rgb = rng.uniform(-.7, .7, (3, 1, 1)) + rng.standard_normal((3, edge, edge)) * .1
            rgb += .3 * np.cos((xx + yy * (i - 2)) / (13 + i * 5))[None]
            rgb += .4 * (xx[None] > yy + 2 * i)
            rgb += .35 * gaussian_filter(rng.uniform(-1, 1, (3, edge, edge)), (0, 2, 2))
            holes = (xx - 33 - i * 16) ** 2 + (yy - 80 - i * 10) ** 2 < (9 + i * 7) ** 2
            holes |= (np.abs(xx - yy * .62 - i * 20) <= 3) & (yy > i * 22) & (yy < 200 - i * 15)
            known = (~holes).astype(np.float32)
            values = np.concatenate(((known - .5)[None], np.clip(rgb, -1, 1).astype(np.float32) * known[None]))[None]
            examples.append({'image_and_known': values})
        self.examples = iter(examples)

    def get_next(self):
        return next(self.examples, None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('model', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    quantize_static(args.model, args.output, GeneratedContext(), quant_format=QuantFormat.QOperator,
                    activation_type=QuantType.QUInt8, weight_type=QuantType.QInt8, per_channel=True)


if __name__ == '__main__':
    main()
