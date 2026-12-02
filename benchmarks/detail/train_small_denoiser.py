#!/usr/bin/env python3
"""Train a small denoise candidate using only procedurally generated pixels."""

import argparse
import hashlib
from pathlib import Path

import numpy as np
import torch
from torch import nn
from torch.nn.functional import interpolate, mse_loss


class Denoiser(nn.Module):
    def __init__(self):
        super().__init__()
        layers = [nn.Conv2d(13, 24, 3, padding=1), nn.ReLU()]
        for _ in range(3):
            layers += [nn.Conv2d(24, 24, 3, padding=1), nn.ReLU()]
        layers.append(nn.Conv2d(24, 12, 3, padding=1))
        self.layers = nn.Sequential(*layers)

    def forward(self, values):
        return values[:, :12] - self.layers(values)


def sample(batch, side, rng):
    yy, xx = np.indices((side, side), dtype=np.float32)
    rgb = np.broadcast_to(rng.uniform(.10, .90, (batch, 3, 1, 1)), (batch, 3, side, side)).copy()
    for _ in range(4):
        direction = rng.uniform(0, 2 * np.pi, (batch, 1, 1))
        coordinate = xx * np.cos(direction) + yy * np.sin(direction)
        frequency = rng.uniform(.04, .55, (batch, 1, 1))
        phase = rng.uniform(-np.pi, np.pi, (batch, 1, 1))
        wave = np.sin(coordinate * frequency + phase)
        kind = rng.uniform(0, 1, (batch, 1, 1))
        layer = np.where(kind < .35, wave, np.tanh(wave * rng.uniform(1, 14, (batch, 1, 1))))
        rgb += layer[:, None] * rng.uniform(-.28, .28, (batch, 3, 1, 1))
    low_frequency = torch.from_numpy(rng.standard_normal((batch, 3, 5, 5))).float()
    interpolated = interpolate(low_frequency, size=(side, side), mode='bicubic', align_corners=False).numpy()
    rgb += interpolated * rng.uniform(0, .10, (batch, 1, 1, 1))
    clean = torch.from_numpy(rgb.clip(0, 1).astype('f4'))
    sigma = torch.from_numpy(rng.uniform(2, 22, (batch, 1, 1, 1)).astype('f4')) / 255
    noisy = (clean + torch.randn_like(clean) * sigma).clamp(0, 1)
    values = torch.cat([torch.pixel_unshuffle(noisy, 2), sigma.expand(batch, 1, side//2, side//2)], 1)
    return values, torch.pixel_unshuffle(clean, 2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    torch.set_num_threads(1)
    torch.set_num_interop_threads(1)
    torch.manual_seed(62)
    rng = np.random.default_rng(62)
    model = Denoiser()
    optimizer = torch.optim.Adam(model.parameters(), lr=.002)
    for update in range(700):
        values, expected = sample(16, 32, rng)
        optimizer.zero_grad()
        loss = mse_loss(model(values), expected)
        loss.backward()
        optimizer.step()
        if update in (250, 500):
            optimizer.param_groups[0]['lr'] *= .5
    model.eval()
    names = ['phases_and_noise', 'denoised_phases']
    with torch.inference_mode():
        torch.onnx.export(model, torch.zeros((1, 13, 16, 16)), args.output, opset_version=17, dynamo=False,
                          input_names=names[:1], output_names=names[1:],
                          dynamic_axes={name: {2: 'height', 3: 'width'} for name in names})
    print(hashlib.sha256(args.output.read_bytes()).hexdigest())


if __name__ == '__main__':
    main()
