#!/usr/bin/env python3
"""Evaluate real MI-GAN generator inference against native-grid retouch fixtures."""

import argparse
import json
from pathlib import Path
import platform
import resource
import sys
from time import perf_counter

import numpy as np
from PIL import Image, ImageDraw

from graph_bench import Graph, elapsed, ort

FINE = Path(__file__).resolve().parents[1] / 'agentic-drive/runs/fine-retouch'
sys.path.insert(0, str(FINE))
from controlled import ARCHIVE, brush_footprint, evaluate
from fixtures import Project, node, union
from pool import CASE, apply_marks


def decode(rgb):
    srgb = rgb.astype(np.float64) / 255
    return np.where(srgb <= .04045, srgb / 12.92, ((srgb + .055) / 1.055) ** 2.4)


def encode(linear):
    srgb = np.where(linear <= .0031308, linear * 12.92, 1.055 * linear ** (1 / 2.4) - .055)
    return np.rint(np.clip(srgb, 0, 1) * 255).astype(np.uint8)


def region(coverage):
    ys, xs = np.nonzero(coverage)
    return int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1


def infer(model, edge, damaged, coverage, directory, name):
    x, y, right, bottom = region(coverage)
    width, height = right - x, bottom - y
    if max(width, height) + 48 > edge:
        return None, {'status': 'target_and_context_exceed_window', 'target_px': [width, height]}
    left, top = (edge - width) // 2, (edge - height) // 2
    rows = y - top + np.arange(edge)
    cols = x - left + np.arange(edge)
    context = damaged[np.ix_(rows.clip(0, damaged.shape[0]-1), cols.clip(0, damaged.shape[1]-1))]
    target = coverage[y:bottom, x:right]
    crop = np.s_[top:top+height, left:left+width]
    known = np.ones((edge, edge), dtype=np.float32)
    known[crop] = (target == 0)
    normalized = (2 * context.astype(np.float32) / 255 - 1) * known[:, :, None]
    model_input = np.concatenate(((known-.5)[None], normalized.transpose(2, 0, 1)))[None]
    runs = []
    for _ in range(2):
        start = perf_counter()
        generated = model(model_input)
        runs.append(elapsed(start))
    model.save_vector(directory, f'{name}-{edge}', model_input, generated, known == 0)
    return composite(damaged, coverage, generated), {
        'status': 'inferred', 'first_ms': runs[0], 'repeat_ms': runs[1],
        'outside_mask_equal': True, 'target_px': [width, height],
    }


def composite(damaged, coverage, generated):
    x, y, right, bottom = region(coverage)
    width, height = right - x, bottom - y
    edge = generated.shape[2]
    left, top = (edge - width) // 2, (edge - height) // 2
    crop = np.s_[top:top+height, left:left+width]
    target = coverage[y:bottom, x:right]
    srgb = (generated[0].transpose(1, 2, 0)[crop].clip(-1, 1) + 1) * 127.5
    candidate = damaged.copy()
    original = decode(damaged[y:bottom, x:right])
    color = decode(srgb)
    blended = encode(original + (color - original) * target[:, :, None])
    candidate[y:bottom, x:right] = np.where(target[:, :, None] > 0, blended, damaged[y:bottom, x:right])
    assert np.array_equal(candidate[coverage == 0], damaged[coverage == 0])
    return candidate


def controlled_cases():
    with Image.open(ARCHIVE) as archive:
        rock = np.asarray(archive.crop((728, 131, 1068, 431)).convert('RGB'))
        knit = np.asarray(archive.crop((728, 727, 1068, 1127)).convert('RGB'))
        scratches = [
            ('jetty_scratch', rock, [(145.5, 80.5), (155.5, 285.5)], 1.8, [66, 31, 39]),
            ('rock_scratch', rock, [(177.5, 149.5), (238.5, 152.5)], 1.8, [33, 27, 41]),
            ('knit_scratch', knit, [(163.5, 263.5), (158.5, 352.5)], 2.1, [198, 184, 143]),
        ]
        for name, clean, points, radius, color in scratches:
            damaged = clean.copy()
            damaged[brush_footprint(clean.shape[:2], points, radius-.4)] = color
            yield name, damaged, brush_footprint(clean.shape[:2], points, radius), clean
        for name, top, height, x, y, width, length in [
            ('beam', 131, 510, 142, 45, 56, 430), ('zipper', 727, 880, 130, 40, 78, 800),
        ]:
            damaged = np.asarray(archive.crop((24, top, 364, top+height)).convert('RGB'))
            clean = np.asarray(archive.crop((728, top, 1068, top+height)).convert('RGB'))
            coverage = np.zeros(damaged.shape[:2], dtype=bool)
            coverage[y:y+length, x:x+width] = True
            yield name, damaged, coverage, clean


def picture(path):
    with Image.open(path) as image:
        return np.asarray(image.convert('RGB'))


def pool_cases(quanta, directory):
    marks = json.loads((FINE / 'pool-marks.json').read_text())
    reviewed = {mark['id']: {**mark, **mark.get('reviewed', {})} for mark in marks}
    for name, mark_ids, box in [
        ('cloud_loop', ['large-loop', 'lower-loop-tail', 'large-loop-speck', 'large-loop-fleck'], (711, 438, 854, 576)),
        ('right_curl', ['upper-right-loop'], (2057, 267, 2136, 334)),
        ('surf', ['surf'], (2155, 963, 2231, 1021)),
        ('pool_speck', ['pool-speck'], (1971, 1674, 1999, 1701)),
    ]:
        selected = [reviewed[mark] for mark in mark_ids]
        xs, ys = zip(*(point for mark in selected for point in mark['points']))
        x, y = max(0, min(xs)-256), max(0, min(ys)-256)
        right, bottom = min(2440, max(xs)+257), min(1830, max(ys)+257)
        path = directory / f'{name}-source.png'
        with Image.open(CASE / 'photo-02-source.jpg') as original:
            # The published brush traces use the original scan offset by the viewport crop.
            original.crop((299+x, y, 299+right, bottom)).save(path, icc_profile=original.info.get('icc_profile'))
        project = Project(quanta, directory / f'pool-{name}', path)
        revision = project.head
        frame = project.render(revision, targets=['receipt'])['frame']['id']
        selected = [{**mark, 'points': [[px-x, py-y] for px, py in mark['points']]} for mark in selected]
        masks = [project.mask(frame, type='brush', points=[[px+.5, py+.5] for px, py in mark['points']],
                              radius=mark['radius'], feather=1.1) for mark in selected]
        mask = union(project, frame, masks)
        input_rgb = picture(project.export(revision, 'developed')['destination'])
        mask_file = project.render(revision, coverage=mask, targets=['pixels'])['pixels']['path']
        coverage = np.fromfile(mask_file, dtype='<f4').reshape(*input_rgb.shape[:2], 4)[:, :, 0]
        remove = project.apply(revision, [node('remove', 'remove', mask=mask, version=2)])
        clone = apply_marks(project, revision, frame, selected, 'clone')
        repair = apply_marks(project, revision, frame, selected, 'repair')
        baselines = {label: picture(project.export(rev, label)['destination'])
                     for label, rev in [('Clone', clone), ('Remove', remove), ('Repair', repair)]}
        yield name, input_rgb, coverage, baselines, (box[0]-x, box[1]-y, box[2]-x, box[3]-y)


def sheet(path, box, variants):
    x, y, right, bottom = box
    width = max(right - x, 87)
    result = Image.new('RGB', (width * len(variants), bottom - y + 20), '#121212')
    draw = ImageDraw.Draw(result)
    for idx, (label, rgb) in enumerate(variants.items()):
        draw.text((idx * width + 3, 3), label, fill='white')
        if rgb is not None:
            result.paste(Image.fromarray(rgb[y:bottom, x:right]), (idx*width, 20))
    result.save(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('quanta', type=Path)
    parser.add_argument('migan256', type=Path)
    parser.add_argument('migan512', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--part', choices=['all', 'controlled', 'pool'], default='all')
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    vectors = root / 'vectors'
    vectors.mkdir()
    models = {256: Graph(args.migan256), 512: Graph(args.migan512)}
    results = {}
    baselines = json.loads((FINE / 'controlled.json').read_text())
    if args.part != 'pool':
        for name, damaged, coverage, clean in controlled_cases():
            variants = {'Damaged': damaged, 'Clean': clean}
            results[name] = {'baselines': baselines[name]}
            for edge, model in models.items():
                candidate, record = infer(model, edge, damaged, coverage, vectors, name)
                if candidate is not None:
                    record.update(evaluate(f'MI-GAN {edge}', candidate.astype(np.int16), clean.astype(np.int16), coverage))
                variants[f'MI-GAN {edge}'] = candidate
                results[name][edge] = record
            sheet(root / f'{name}.png', (0, 0, damaged.shape[1], damaged.shape[0]), variants)
    if args.part != 'controlled':
        for name, damaged, coverage, existing, box in pool_cases(args.quanta, root):
            variants = {'Input': damaged, **existing}
            results[name] = {}
            for edge, model in models.items():
                candidate, record = infer(model, edge, damaged, coverage, vectors, name)
                variants[f'MI-GAN {edge}'] = candidate
                results[name][edge] = record
            sheet(root / f'{name}.png', box, variants)
    report = {'platform': platform.platform(), 'onnxruntime': ort.__version__, 'cpu_threads': 1,
              'models': {edge: {'sha256': model.digest, 'init_ms': model.init_ms} for edge, model in models.items()},
              'process_peak_kib_linux': resource.getrusage(resource.RUSAGE_SELF).ru_maxrss, 'fixtures': results}
    (root / 'native.json').write_text(json.dumps(report, indent=2) + '\n')


if __name__ == '__main__':
    main()
