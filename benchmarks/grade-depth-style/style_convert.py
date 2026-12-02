"""Convert the published Magenta FP16 Lite graphs to the pinned ONNX style pack."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import urllib.request

import onnx

PACKS = Path(__file__).resolve().parents[2] / "packaging/model-packs"


def verified(path, asset):
    data = path.read_bytes()
    return len(data) == asset["bytes"] and hashlib.sha256(data).hexdigest() == asset["sha256"]


def canonicalize(model):
    graph = model.graph
    producers = {name: node for node in graph.node for name in node.output}
    initializers = {value.name: value for value in graph.initializer}
    external = {value.name for value in graph.output}
    mapped = {value.name: value.name for value in graph.input}
    constants = {}
    nodes = []

    def visit(value):
        if not value or value in mapped:
            return mapped.get(value, value)
        if value in initializers:
            constant = onnx.TensorProto()
            constant.CopyFrom(initializers[value])
            constant.ClearField("name")
            digest = hashlib.sha256(constant.SerializeToString(deterministic=True)).hexdigest()
            constant.name = "weight_" + digest
            constants.setdefault(constant.name, constant)
            mapped[value] = constant.name
            return constant.name
        node = producers[value]
        inputs = [visit(name) for name in node.input]
        index = len(nodes)
        canonical = onnx.NodeProto()
        canonical.CopyFrom(node)
        canonical.name = f"op_{index}"
        canonical.ClearField("input")
        canonical.input.extend(inputs)
        outputs = [name if name in external else f"op_{index}_{slot}" for slot, name in enumerate(node.output)]
        canonical.ClearField("output")
        canonical.output.extend(outputs)
        attributes = sorted(canonical.attribute, key=lambda attribute: attribute.name)
        canonical.ClearField("attribute")
        canonical.attribute.extend(attributes)
        mapped.update(zip(node.output, outputs, strict=True))
        nodes.append(canonical)
        return mapped[value]

    for value in graph.output:
        visit(value.name)
    graph.ClearField("node")
    graph.node.extend(nodes)
    graph.ClearField("initializer")
    graph.initializer.extend(constants[name] for name in sorted(constants))
    graph.ClearField("value_info")
    graph.ClearField("doc_string")
    onnx.checker.check_model(model)
    return model.SerializeToString(deterministic=True)


def convert(source):
    from tf2onnx.convert import _convert_common
    from tf2onnx.optimizer.const_fold_optimizer import ConstFoldOptimizer

    # Layout-changing optional passes choose equivalent layouts with unstable traversal
    # order. Fold the stored half-precision constants and let each runtime pick layouts.
    model, _ = _convert_common(
        None, name="magenta", tflite_path=str(source), opset=17, continue_on_error=False,
        optimizers={"fold_constants": ConstFoldOptimizer},
    )
    return canonicalize(model)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    target = args.directory.resolve()
    target.mkdir(parents=True, exist_ok=True)
    upstream = json.loads((PACKS / "quanta-magenta-style/manifest.json").read_text())
    output = json.loads((PACKS / "quanta-magenta-style-onnx/manifest.json").read_text())
    pinned = {f"style-{Path(asset['name']).stem}.onnx": asset for asset in upstream["assets"]}
    for asset in output["assets"]:
        source = pinned[asset["name"]]
        path = target / source["name"]
        if not path.is_file():
            with urllib.request.urlopen(source["url"], timeout=120) as response:
                data = response.read(source["bytes"] + 1)
            if len(data) != source["bytes"] or hashlib.sha256(data).hexdigest() != source["sha256"]:
                raise ValueError(f"Unexpected upstream content for {source['name']}")
            path.write_bytes(data)
        if not verified(path, source):
            raise ValueError(f"Invalid cached checkpoint {path}")
        graph = target / asset["name"]
        graph.write_bytes(convert(path))
        if not verified(graph, asset):
            raise ValueError(f"Converted graph differs from the pinned pack: {graph}")
    (target / "manifest.json").write_bytes((PACKS / "quanta-magenta-style-onnx/manifest.json").read_bytes())


if __name__ == "__main__":
    if os.getenv("PYTHONHASHSEED") != "0":
        env = dict(os.environ, PYTHONHASHSEED="0", TF_NUM_INTEROP_THREADS="1", TF_NUM_INTRAOP_THREADS="1")
        subprocess.run([sys.executable, *sys.argv], env=env, check=True)
    else:
        main()
