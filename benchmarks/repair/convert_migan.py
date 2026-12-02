#!/usr/bin/env python3
"""Export a fixed-size MI-GAN generator from a verified upstream state dictionary."""

import argparse
import hashlib
from pathlib import Path
import runpy
import subprocess

import onnx
import torch

UPSTREAM = '2b793c5ece43f4253e32d4afc257120a5deed6f5'
CHECKPOINTS = {
    256: '8b82b2e82fc8e5a2e1f06827594aac1a5d66a9ca41e24199ddd969847788097f',
    512: '1d6087eee0aac8923ad2606be5d8caeb4824d3e4de331995e420c74e124a466a',
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('upstream', type=Path, help=f'MI-GAN checkout at {UPSTREAM}')
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('resolution', type=int, choices=CHECKPOINTS)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if hashlib.sha256(args.checkpoint.read_bytes()).hexdigest() != CHECKPOINTS[args.resolution]:
        raise ValueError('Bad checkpoint digest')
    revision = subprocess.check_output(['git', '-C', args.upstream, 'rev-parse', 'HEAD'], text=True).strip()
    if revision != UPSTREAM:
        raise ValueError('Bad upstream source revision')
    generator = runpy.run_path(args.upstream / 'lib/model_zoo/migan_inference.py')['Generator']

    torch.set_num_threads(1)
    torch.manual_seed(0)
    model = generator(resolution=args.resolution).eval()
    model.load_state_dict(torch.load(args.checkpoint, map_location='cpu', weights_only=True), strict=True)
    image = torch.zeros((1, 4, args.resolution, args.resolution), dtype=torch.float32)
    with torch.inference_mode():
        torch.onnx.export(model, (image,), args.output, opset_version=17, dynamo=False,
                          input_names=['image_and_known'], output_names=['generated_rgb'])
    onnx.checker.check_model(args.output)
    print(hashlib.sha256(args.output.read_bytes()).hexdigest())


if __name__ == '__main__':
    main()
