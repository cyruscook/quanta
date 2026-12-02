#!/usr/bin/env python3
"""Measure the hybrid native command and produce fixtures for browser conformance."""

import argparse
import json
from pathlib import Path
from time import perf_counter

import numpy as np
from PIL import Image

from learned_review import controlled_cases, evaluate, region
from fixtures import Project

POINTS = {
    'jetty_scratch': ([[145.5, 80.5], [155.5, 285.5]], 1.8),
    'rock_scratch': ([[177.5, 149.5], [238.5, 152.5]], 1.8),
    'knit_scratch': ([[163.5, 263.5], [158.5, 352.5]], 2.1),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('quanta', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    results = {}
    for name, damaged, coverage, clean in controlled_cases():
        if name not in POINTS:
            continue
        source = root / f'{name}.png'
        Image.fromarray(damaged).save(source)
        project = Project(args.quanta, root / f'{name}-fixture', source)
        frame = project.render(project.head, targets=['receipt'])['frame']['id']
        points, radius = POINTS[name]
        mask = project.mask(frame, type='brush', points=points, radius=radius)
        x, y, right, bottom = region(coverage)
        request = {'revision': project.head, 'mask': mask, 'id': 'repair', 'idempotency_key': 'repair-fixture',
                   'target': {'x': x, 'y': y, 'width': right-x, 'height': bottom-y}}
        start = perf_counter()
        generated = project.call('generative-repair', **request)
        elapsed = (perf_counter() - start) * 1000
        export = project.export(generated['revision']['id'], 'retained')
        with Image.open(export['destination']) as image:
            actual = np.asarray(image.convert('RGB'))
        assert np.array_equal(actual[~coverage], damaged[~coverage])
        row = evaluate(generated['receipt']['provenance']['model'], actual.astype(np.int16), clean.astype(np.int16), coverage)
        row.update(ms=elapsed, request={**request, 'document': str(project.document)}, receipt=generated['receipt'])
        results[name] = row
    (root / 'hybrid-native.json').write_text(json.dumps(results, indent=2) + '\n')


if __name__ == '__main__':
    main()
