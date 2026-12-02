#!/usr/bin/env python3
"""Compare linear-light FFDNet blend strengths on frozen real high-ISO vectors."""

import argparse
import json
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

STRENGTHS = (0.0, 0.125, 0.25, 0.5, 0.75, 1.0)
LUMA = np.asarray([0.2126, 0.7152, 0.0722])


def srgb_to_linear(image):
    return np.where(image <= 0.04045, image / 12.92, ((image + 0.055) / 1.055) ** 2.4)


def linear_to_srgb(image):
    return np.where(image <= 0.0031308, image * 12.92, 1.055 * image ** (1 / 2.4) - 0.055)


def unpack(tensor, height, width):
    _, _, rows, cols = tensor.shape
    packed = tensor[0, :12].reshape(3, 2, 2, rows, cols)
    return packed.transpose(3, 1, 4, 2, 0).reshape(rows * 2, cols * 2, 3)[:height, :width]


def rms(values, step=1):
    horizontal = values[:, step:] - values[:, :-step]
    vertical = values[step:, :] - values[:-step, :]
    return float(np.sqrt((np.square(horizontal).sum() + np.square(vertical).sum()) /
                         (horizontal.size + vertical.size)))


def edge_samples(gray):
    return np.concatenate((np.abs(np.diff(gray, axis=0)).ravel(),
                           np.abs(np.diff(gray, axis=1)).ravel()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('frozen', type=Path, help='Output of learned_raw_review.py')
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    cases = json.loads((args.frozen / 'raw.json').read_text())
    results = {}
    for name, details in cases.items():
        region = details['region']
        height, width = region['height'], region['width']
        vector = args.frozen / 'vectors' / name
        metadata = json.loads((vector / 'vector.json').read_text())
        source = unpack(np.fromfile(vector / 'input.f32', '<f4').reshape(metadata['shape']), height, width)
        model = unpack(np.fromfile(vector / 'native.f32', '<f4').reshape(metadata['output_shape']), height, width)
        source, model = np.clip(source, 0, 1), np.clip(model, 0, 1)
        base_linear, model_linear = srgb_to_linear(source), srgb_to_linear(model)
        base_gray = 255 * (source @ LUMA)
        base_edges = edge_samples(base_gray)
        strong_edges = base_edges >= np.percentile(base_edges, 90)
        sheet = Image.new('RGB', (width * len(STRENGTHS), height + 24), '#171717')
        draw = ImageDraw.Draw(sheet)
        outcomes = {}
        for index, strength in enumerate(STRENGTHS):
            if strength == 0:
                rendered = source
            else:
                rendered = np.clip(linear_to_srgb(base_linear + strength * (model_linear - base_linear)), 0, 1)
            gray = 255 * (rendered @ LUMA)
            outcomes[strength] = {
                'adjacent_luma_rms': rms(gray),
                'luma_rms_16_px': rms(gray, 16),
                'strong_original_edge_fraction': float(edge_samples(gray)[strong_edges].sum() /
                                                       base_edges[strong_edges].sum()),
            }
            image = Image.fromarray(np.round(255 * rendered).astype(np.uint8), 'RGB')
            sheet.paste(image, (index * width, 24))
            draw.text((index * width + 5, 4), f'Strength {strength:g}', fill='white')
        sheet.save(args.output / f'{name}.png')
        results[name] = {
            'source_sha256': details['sha256'],
            'region': region,
            'developer': details['development'],
            'graph_sha256': metadata['sha256'],
            'measurements': outcomes,
        }
    (args.output / 'strength-review.json').write_text(json.dumps({
        'sigma_srgb_codes': 12,
        'method': 'Linear-light interpolation of the frozen native FFDNet result',
        'edge_metric': 'Retained gradient amplitude at the strongest decile of original adjacent-luma differences',
        'clean_matching_exposure': False,
        'cases': results,
    }, indent=2) + '\n')


if __name__ == '__main__':
    main()
