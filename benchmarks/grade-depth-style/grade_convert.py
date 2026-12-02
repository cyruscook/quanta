"""Reconstruct the paired adaptive sRGB classifier and fuse its basis LUTs."""

import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
import onnx
import torch
from torch import nn

from probe_common import HERE, FIXTURES, aspect_stretched_rgb, fetch_verified, ort_session, verify_fixtures
UPSTREAM = "https://raw.githubusercontent.com/HuiZeng/Image-Adaptive-3DLUT/b491f6df64a588864739a157db271e5c848e1805"
CHECKPOINTS = {
    "classifier.pth": "bae9865395625ecae58cfe86147e521093bb1e29e7b2544e02adb238b8035021",
    "LUTs.pth": "c1bb2bc4b7239c1a7e96159f5923123ba796b1fceb0b8c3132b423ea825b821a",
}


class GradePredictor(nn.Module):
    def __init__(self, directory):
        super().__init__()
        layers = [nn.Identity()]  # Thumbnail resizing belongs to the pack input contract.
        for source, target, normalize in [(3, 16, True), (16, 32, True), (32, 64, True),
                                          (64, 128, True), (128, 128, False)]:
            layers += [nn.Conv2d(source, target, 3, stride=2, padding=1), nn.LeakyReLU(0.2)]
            if normalize:
                layers.append(nn.InstanceNorm2d(target, affine=True))
        self.model = nn.Sequential(*layers, nn.Dropout(p=0.5), nn.Conv2d(128, 3, 8))
        states = {}
        for file, digest in CHECKPOINTS.items():
            path = fetch_verified(f"{UPSTREAM}/pretrained_models/sRGB/{file}", directory / file, digest)
            states[file] = torch.load(path, map_location="cpu", weights_only=True)
        self.model.load_state_dict({
            name.removeprefix("model."): value for name, value in states["classifier.pth"].items()
        })
        basis = torch.stack([
            states["LUTs.pth"][str(index)]["LUT"].permute(1, 2, 3, 0).reshape(-1)
            for index in range(3)
        ])
        self.register_buffer("basis", basis)

    def forward(self, thumbnail):
        coeff = self.model(thumbnail).reshape(1, 3)
        return (coeff @ self.basis).reshape(33, 33, 33, 3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    directory = args.directory
    directory.mkdir(parents=True, exist_ok=True)
    torch.set_num_threads(1)
    model = GradePredictor(directory).eval()
    verify_fixtures()
    picture = FIXTURES / "lunar-astronaut.png"
    y, x = np.mgrid[:256, :256].astype(np.float32) / 255
    chromatic = np.stack([x, y, np.abs(x - y)])
    source = aspect_stretched_rgb(picture, 256).transpose(2, 0, 1)
    thumbnails = [np.ascontiguousarray(value[None]) for value in [source, chromatic]]
    graph = directory / "grade.onnx"
    with torch.inference_mode():
        torch.onnx.export(model, torch.from_numpy(thumbnails[0]), graph, dynamo=False,
                          input_names=["thumbnail"], output_names=["lut"], opset_version=17)
    onnx.checker.check_model(graph)
    operators = sorted({node.op_type for node in onnx.load(graph).graph.node})
    session = ort_session(graph)
    accepted_digests = []
    errors = []
    for index, input_value in enumerate(thumbnails):
        with torch.inference_mode():
            reference = model(torch.from_numpy(input_value)).numpy()
        actual, = session.run(["lut"], {"thumbnail": input_value})
        errors.append(float(np.max(np.abs(reference - actual))))
        (directory / f"grade-{index}.input").write_bytes(input_value.astype("<f4").tobytes())
        accepted = actual.astype("<f4").tobytes()
        (directory / f"grade-{index}.native").write_bytes(accepted)
        accepted_digests.append(hashlib.sha256(accepted).hexdigest())
    if max(errors) > json.loads((HERE / "gates.json").read_text())["adaptive_lut"]["pytorch_onnx_lut_max_absolute_error"]:
        raise AssertionError(f"PyTorch and ORT disagree: {errors}")
    graph_digest = hashlib.sha256(graph.read_bytes()).hexdigest()
    manifest = HERE.parents[1] / "packaging/model-packs/quanta-adaptive-grade/manifest.json"
    asset = json.loads(manifest.read_text())["assets"][0]
    if (graph_digest, graph.stat().st_size) != (asset["sha256"], asset["bytes"]):
        raise ValueError("Converted LUT predictor differs from the pack manifest")
    print(json.dumps({"graph_sha256": graph_digest, "accepted_lut_sha256": accepted_digests,
                      "graph_bytes": graph.stat().st_size, "operators": operators,
                      "pytorch_ort_max_absolute_error": errors}, indent=2))


if __name__ == "__main__":
    main()
