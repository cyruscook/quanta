#!/usr/bin/env python3
"""Export the FFDNet-color convolution stack from the verified KAIR checkpoint."""

import argparse
import hashlib
from pathlib import Path

import onnx
from onnx import TensorProto, helper, numpy_helper
import torch

CHECKPOINT = '286f04f7e3a20254c067ba95efb5d3339f4fc8a09a365a93cd469184d4cdb279'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if hashlib.sha256(args.checkpoint.read_bytes()).hexdigest() != CHECKPOINT:
        raise ValueError('Bad checkpoint digest')
    weights = torch.load(args.checkpoint, map_location='cpu', weights_only=True)
    initializers, nodes = [], []
    source = 'phases_and_noise'
    for i in range(12):
        weight, bias = f'model.{2 * i}.weight', f'model.{2 * i}.bias'
        initializers.extend(numpy_helper.from_array(weights.pop(name).numpy(), name)
                            for name in (weight, bias))
        conv = f'conv_{i}' if i < 11 else 'denoised_phases'
        nodes.append(helper.make_node('Conv', [source, weight, bias], [conv], pads=[1, 1, 1, 1]))
        if i < 11:
            source = f'relu_{i}'
            nodes.append(helper.make_node('Relu', [conv], [source]))
    if weights:
        raise ValueError('Unexpected checkpoint tensor')
    inputs = [helper.make_tensor_value_info('phases_and_noise', TensorProto.FLOAT, [1, 13, 'height', 'width'])]
    outputs = [helper.make_tensor_value_info('denoised_phases', TensorProto.FLOAT, [1, 12, 'height', 'width'])]
    graph = helper.make_graph(nodes, 'FFDNet-color phase-domain convolutions', inputs, outputs, initializers)
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid('', 17)], ir_version=8)
    onnx.checker.check_model(model)
    onnx.save_model(model, args.output)
    print(hashlib.sha256(args.output.read_bytes()).hexdigest())


if __name__ == '__main__':
    main()
