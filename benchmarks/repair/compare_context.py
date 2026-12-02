#!/usr/bin/env python3
"""Compare rotated and rescaled MI-GAN contexts on the frozen controlled targets."""

import argparse
import json
from pathlib import Path

import numpy as np
from PIL import Image

from graph_bench import Graph
from learned_review import composite, controlled_cases, evaluate, region


def resized_context(model, damaged, coverage, edge):
    x, y, right, bottom = region(coverage)
    width, height = right - x, bottom - y
    left, top = (edge-width)//2, (edge-height)//2
    rows, cols = y-top+np.arange(edge), x-left+np.arange(edge)
    context = damaged[np.ix_(rows.clip(0, damaged.shape[0]-1), cols.clip(0, damaged.shape[1]-1))]
    known = np.full((edge, edge), 255, dtype=np.uint8)
    known[top:top+height, left:left+width] = (coverage[y:bottom, x:right] == 0) * 255
    rgb = np.asarray(Image.fromarray(context).resize((256, 256), Image.Resampling.BILINEAR), np.float32)
    mask = np.asarray(Image.fromarray(known).resize((256, 256), Image.Resampling.NEAREST), np.float32) / 255
    inputs = np.concatenate(((mask-.5)[None], (2*rgb.transpose(2, 0, 1)/255-1) * mask[None]))[None]
    return np.array([np.asarray(Image.fromarray(channel).resize((edge, edge), Image.Resampling.BILINEAR))
                     for channel in model(inputs)[0]])[None]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('model', type=Path)
    parser.add_argument('vectors', type=Path, help='Baseline native vectors from learned_review.py')
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    model = Graph(args.model)
    results = {}
    for name, damaged, coverage, clean in controlled_cases():
        source = args.vectors / f'{name}-256' / 'input.f32'
        if not source.is_file():
            continue
        inputs = np.fromfile(source, dtype='<f4').reshape(1, 4, 256, 256)
        rotated = [np.rot90(model(np.rot90(inputs, step, axes=(-2, -1)).copy()), -step, axes=(-2, -1))
                   for step in range(4)]
        predictions = {'orientation_mean': np.mean(rotated, axis=0)}
        if name in ('rock_scratch', 'knit_scratch'):
            predictions.update({f'context_{edge}': resized_context(model, damaged, coverage, edge)
                                for edge in (144, 160, 192)})
        cases = {}
        for label, prediction in predictions.items():
            candidate = composite(damaged, coverage, prediction)
            cases[label] = evaluate(label, candidate.astype(np.int16), clean.astype(np.int16), coverage)
        results[name] = cases
    args.output.write_text(json.dumps(results, indent=2) + '\n')


if __name__ == '__main__':
    main()
