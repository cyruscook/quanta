#!/usr/bin/env python3
"""Evaluate real FFDNet-color inference, exact-grid tiling and Quanta denoise v2."""

import argparse
import json
from pathlib import Path
import platform
import resource
import sys
from time import perf_counter

import numpy as np
from PIL import Image, ImageDraw

from review import CASES, HEIGHT, PADDING, WIDTH, call, metrics, source

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'repair'))
from graph_bench import Graph, elapsed, ort


def pack(rgb, sigma):
    height, width, _ = rgb.shape
    padded = np.pad(rgb, ((0, height % 2), (0, width % 2), (0, 0)), mode='edge')
    h, w = padded.shape[0] // 2, padded.shape[1] // 2
    phases = padded.reshape(h, 2, w, 2, 3).transpose(4, 1, 3, 0, 2).reshape(12, h, w)
    return np.concatenate((phases, np.full((1, h, w), sigma, dtype=np.float32)))[None]


def unpack(phases, height, width):
    _, _, h, w = phases.shape
    return phases.reshape(3, 2, 2, h, w).transpose(3, 1, 4, 2, 0).reshape(2*h, 2*w, 3)[:height, :width]


def tiled(model, rgb, sigma, edge):
    height, width, _ = rgb.shape
    output = np.empty_like(rgb)
    for y in range(0, height, edge):
        for x in range(0, width, edge):
            right, bottom = min(x+edge, width), min(y+edge, height)
            left, top = max(0, x-24), max(0, y-24)
            window = rgb[top:bottom+24, left:right+24]
            restored = unpack(model(pack(window, sigma)), *window.shape[:2])
            output[y:bottom, x:right] = restored[y-top:bottom-top, x-left:right-left]
    return output


def rendered_crop(quanta, directory, name, input_path, region):
    doc = str(directory / f'{name}.quanta')
    head = call(quanta, 'open', document=doc, source=str(input_path))['head']
    params = {'luminance': .45, 'chroma': .65}
    if name == 'shadow':
        params = {'luminance': .78, 'chroma': .9, 'luma_threshold': .07, 'chroma_threshold': .10}
    render_id = call(quanta, 'apply', document=doc, base_revision=head, edits=[
        {'action': 'insert', 'node': {'id': 'denoise', 'type': 'denoise', 'version': 2, 'params': params}},
    ])['revision']['id']
    pictures = []
    for label, revision in [('developed', head), ('v2', render_id)]:
        path = directory / f'{name}-{label}.png'
        call(quanta, 'export', document=doc, revision=revision, destination=str(path),
             region=region, profile='srgb', format='png', bit_depth=8)
        with Image.open(path) as picture:
            pictures.append(picture.convert('RGB'))
    return pictures


def psnr(reference, sample):
    mse = np.mean((reference - sample) ** 2, dtype=np.float64)
    return round(float(-10 * np.log10(mse)), 3)


def as_picture(rgb):
    return Image.fromarray(np.rint(np.clip(rgb, 0, 1) * 255).astype(np.uint8))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('quanta', type=Path)
    parser.add_argument('model', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    vectors = root / 'vectors'
    vectors.mkdir()
    model = Graph(args.model)
    rng = np.random.default_rng(0)
    sigma = 12/255
    results = {}
    for name, (source_name, (x, y), _) in CASES.items():
        region = {'x': PADDING, 'y': PADDING, 'width': WIDTH, 'height': HEIGHT}
        with Image.open(source(source_name, root)) as image:
            crop = image.crop((x-PADDING, y-PADDING, x+WIDTH+PADDING, y+HEIGHT+PADDING))
        input_path = root / f'{name}-input.png'
        crop.save(input_path, icc_profile=crop.info.get('icc_profile'))
        developed, v2 = rendered_crop(args.quanta.resolve(), root, name, input_path, region)
        display = np.asarray(developed, dtype=np.float32) / 255
        noisy = np.clip(display + rng.normal(0, sigma, display.shape).astype(np.float32), 0, 1)
        values = pack(noisy, sigma)
        start = perf_counter()
        generated = model(values)
        full_ms = elapsed(start)
        denoised = unpack(generated, *display.shape[:2])
        model.save_vector(vectors, name, values, generated)
        start = perf_counter()
        tiled_result = tiled(model, noisy, sigma, 128)
        tile_ms = elapsed(start)
        original_candidate = as_picture(unpack(model(pack(display, sigma)), *display.shape[:2]))
        reference, baseline, candidate = (metrics(name, picture) for picture in [developed, v2, original_candidate])
        results[name] = {
            'full_ms': full_ms, 'tile_ms': tile_ms,
            'whole_vs_tiled_max_normalized_srgb': float(np.max(np.abs(tiled_result-denoised))),
            'synthetic_input_psnr_db': psnr(display, noisy),
            'synthetic_output_psnr_db': psnr(display, np.clip(denoised, 0, 1)),
            'developed': reference, 'quanta_v2': baseline, 'ffdnet': candidate,
        }
        pictures = [developed, v2, original_candidate, as_picture(noisy), as_picture(denoised)]
        names = ['Developed', 'Quanta v2', 'FFDNet', 'Synthetic noise', 'FFDNet on synthetic noise']
        sheet = Image.new('RGB', (len(pictures)*WIDTH, HEIGHT+22), '#121212')
        labels = ImageDraw.Draw(sheet)
        for column, (picture, label) in enumerate(zip(pictures, names)):
            sheet.paste(picture, (column*WIDTH, 22))
            labels.text((column*WIDTH+5, 5), label, fill='white')
        sheet.save(root / f'{name}.png')
    report = {'platform': platform.platform(), 'onnxruntime': ort.__version__, 'cpu_threads': 1,
              'model': model.digest, 'init_ms': model.init_ms, 'process_peak_kib_linux': resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
              'fixtures': results}
    (root / 'native.json').write_text(json.dumps(report, indent=2) + '\n')


if __name__ == '__main__':
    main()
