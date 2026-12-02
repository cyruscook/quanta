#!/usr/bin/env python3
"""Recreate the synthetic development scores and test the frozen routing rule."""

import argparse
import json
from pathlib import Path

import numpy as np
from scipy.ndimage import gaussian_filter


def direction_scores(gray, known, axis):
    if axis == 0:
        gray, known = gray.T, known.T
    details = .5 * (gray[:, 2:] - gray[:, :-2])
    active = known[:, 2:] & known[:, :-2]
    scores = {}
    for lag in range(4, 27):
        phases = []
        for y, x in [(0, 0), (0, 128), (128, 0), (128, 128)]:
            before = np.s_[y:y+128, x:x+126-lag]
            after = np.s_[y:y+128, x+lag:x+126]
            valid = active[before] & active[after]
            a, b = details[before][valid], details[after][valid]
            if len(a) < 200:
                phases.append(-1)
                continue
            a, b = a - a.mean(), b - b.mean()
            scale = np.sqrt(np.mean(a*a) * np.mean(b*b))
            phases.append(float(np.mean(a*b) / scale) if scale > .003**2 else -1)
        scores[lag] = np.array(phases)
    result = []
    for lag in range(6, 25):
        prominence = scores[lag] - .5 * (scores[lag-2] + scores[lag+2])
        result.append((axis, lag, float(np.sort(scores[lag])[1]), float(np.sort(prominence)[1])))
    return result


def scores(rgb, known):
    luma = np.asarray(rgb).astype(float) @ [.2126, .7152, .0722]
    return sorted(direction_scores(luma, known, 0) + direction_scores(luma, known, 1),
                  key=lambda p: (min(p[2], p[3]*5), p[2]), reverse=True)


def routing(choices):
    return 'sample' if any(c >= .65 and peak >= .12 for _, _, c, peak in choices) else 'model'


def development():
    rng = np.random.default_rng(20261202)
    y, x = np.indices((256, 256))
    known = ((x-127-.13*(y-128))**2 > 13) | ((y < 56) | (y > 204))
    records = []
    for i in range(32):
        stochastic = gaussian_filter(rng.normal(0, 1, (256, 256)), rng.uniform(.4, 3.6))
        phase_noise = gaussian_filter(rng.normal(0, 1, (256, 256)), 5) * 7
        axis = x if i % 2 else y
        angle = .4 + .17*i
        period = 7 + i % 17
        if i < 16:
            phase = axis + (y if i % 2 else x) * rng.uniform(-.025, .025) + phase_noise
            value = .5 + .06*np.sin(2*np.pi*phase/period) + .028*np.sin(4*np.pi*phase/period+.6) + .03*stochastic
            if i % 3 == 0:
                value += np.sin(2*np.pi*(x+y)/35) * .02
        else:
            distance = x*np.cos(angle) + y*np.sin(angle)
            value = .5 + .14*stochastic + .12*np.tanh((distance-rng.uniform(-70,70))/3)
            if i % 3 == 0:
                value += .10*np.cos(distance/22)
        rgb = np.repeat(np.clip(value, 0, 1)[..., None], 3, axis=2)
        choices = scores(rgb, known)
        expected = 'sample' if i < 16 else 'model'
        assert routing(choices) == expected
        records.append({'expected': expected, 'top': choices[:3]})
    return records


def heldout(roots):
    results = {}
    for root in roots:
        for directory in sorted(root.glob('*-256')):
            vector = np.fromfile(directory / 'input.f32', dtype='<f4').reshape(4, 256, 256)
            rgb = (vector[1:].transpose(1, 2, 0) + 1) / 2
            choices = scores(rgb, vector[0] > 0)
            results[directory.name] = {'route': routing(choices), 'top': choices[:3]}
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('vectors', type=Path, nargs='*')
    args = parser.parse_args()
    args.output.mkdir()
    for filename, records in [('texture-development.json', development()),
                              ('texture-holdout.json', heldout(args.vectors))]:
        (args.output / filename).write_text(json.dumps(records, indent=2) + '\n')


if __name__ == '__main__':
    main()
