#!/usr/bin/env python3
"""Run an explicitly selected scratch proposal through the repair candidate."""

import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
from PIL import Image

from graph_bench import Graph
from learned_review import CASE, infer, sheet


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('proposals', type=Path)
    parser.add_argument('model', type=Path, help='MI-GAN 256 ONNX graph')
    parser.add_argument('output', type=Path)
    parser.add_argument('ids', type=int, nargs='+')
    args = parser.parse_args()
    data = json.loads(args.proposals.read_text())
    source = CASE / 'photo-02-source.jpg'
    if hashlib.sha256(source.read_bytes()).hexdigest() != data['source_sha256']:
        raise ValueError('Proposal source differs from the pool source')
    origin_x, origin_y = data['frame']['crop_origin']
    frame_width, frame_height = data['frame']['size']
    with Image.open(source) as original:
        pool = np.asarray(original.convert('RGB').crop((origin_x, origin_y, origin_x + frame_width,
                                                       origin_y + frame_height)))
    frame_digest = hashlib.sha256(pool.tobytes()).hexdigest()
    if frame_digest != data['frame']['rgb8_sha256']:
        raise ValueError('Proposal grid differs from the observed frame')
    by_id = {proposal['id']: proposal for proposal in data['proposals']}
    root = args.output.resolve()
    root.mkdir()
    vectors = root / 'vectors'
    vectors.mkdir()
    graph = Graph(args.model)
    results = []
    for proposal_id in args.ids:
        proposal = by_id[proposal_id]
        x, y, width, height = proposal['rect']
        if not (0 <= x < x + width <= frame_width and 0 <= y < y + height <= frame_height):
            raise ValueError('Proposal rectangle exceeds the observed frame')
        if proposal['coverage']['layout'] != 'row-major':
            raise ValueError('Unsupported proposal coverage layout')
        grid = np.zeros(width * height, dtype=bool)
        previous = 0
        for start, count in proposal['coverage']['inside_runs']:
            end = start + count
            if not previous <= start < end <= len(grid):
                raise ValueError('Overlapping or out-of-bounds proposal coverage')
            grid[start:end] = True
            previous = end
        coverage = np.zeros(pool.shape[:2], dtype=bool)
        coverage[y:y + height, x:x + width] = grid.reshape(height, width)
        candidate, report = infer(graph, 256, pool, coverage, vectors, f'proposal-{proposal_id}')
        report.update(id=proposal_id, rect=proposal['rect'], filled_px=int(coverage.sum()))
        if candidate is not None:
            report['changed_px'] = int(np.any(candidate != pool, axis=2).sum())
            box = max(0, x-16), max(0, y-16), min(frame_width, x+width+16), min(frame_height, y+height+16)
            sheet(root / f'proposal-{proposal_id}.png', box, {'Pool scan': pool, 'MI-GAN 256': candidate})
        results.append(report)
    report = {'source_sha256': data['source_sha256'], 'frame_rgb8_sha256': frame_digest,
              'proposal_graph': data['graph_sha256'], 'repair_graph': graph.digest, 'selected': results}
    (root / 'native.json').write_text(json.dumps(report, indent=2) + '\n')


if __name__ == '__main__':
    main()
