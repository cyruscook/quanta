"""Score the FP32 model through the actual CLI and its shared development pipeline."""

import argparse
import io
import json
from pathlib import Path
import subprocess
import time
import zipfile

import numpy as np
from PIL import Image

from probe import CORPUS, FIXTURES, GATES, checked, pfm, score, sha

PACK = "quanta-depth-anything-v2-small-fp32"


def run(args):
    args.output.mkdir(parents=True, exist_ok=True)
    inputs, labels = [
        zipfile.ZipFile(io.BytesIO(checked(args.corpus / entry["name"], entry["sha256"])))
        for entry in CORPUS["middlebury"]["archives"]
    ]
    cases = [("lunar-astronaut", (FIXTURES / "lunar-astronaut.png").read_bytes(), None)]
    for case in CORPUS["middlebury"]["cases"]:
        prefix = f"MiddEval3/trainingQ/{case}/"
        cases.append((case, inputs.read(prefix + "im0.png"), pfm(labels.read(prefix + "disp0GT.pfm"))))

    results = []
    for case, image, label in cases:
        source = args.output / f"{case}.png"
        project = args.output / f"{case}.quanta"
        source.write_bytes(image)

        def call(command, **request):
            process = subprocess.run(
                [args.cli, command, "--json", "-"],
                input=json.dumps({"document": str(project), **request}),
                capture_output=True, text=True,
            )
            if process.returncode:
                raise RuntimeError(process.stdout or process.stderr)
            return json.loads(process.stdout)

        head = call("open", source=str(source))["head"]
        observation = call("render", revision=head, targets=["receipt"])
        inference_input = dict(revision=head, frame=observation["frame"]["id"], model=PACK, idempotency_key="depth-qualification")
        started = time.perf_counter()
        output = call("depth", **inference_input)["inference"]
        elapsed = time.perf_counter() - started
        artifact = output["depth_map"]
        raw = checked(project / "objects" / "sha256" / artifact[:2] / artifact[2:4] / artifact, artifact)
        if raw[:8] != b"QDGRID01" or raw[32:96].decode() != inference_input["frame"]:
            raise ValueError("Persistent artifact failed its frame binding")
        width, height = output["size"]
        grid = np.frombuffer(raw[224:], dtype="<u2").reshape(height, width).astype(np.float32) / 65535
        metrics = {"case": case, "size": output["size"], "elapsed_seconds": elapsed, "artifact": artifact, "source_sha256": sha(image)}
        if label is None:
            with Image.open(FIXTURES / "lunar-astronaut-mask.png") as reference:
                foreground = np.asarray(reference.convert("L").resize((width, height), Image.Resampling.NEAREST)) > 127
            gap = float(np.median(grid[foreground]) - np.median(grid[~foreground]))
            metrics["astronaut_subject_background_gap"] = gap
            metrics["astronaut_ordering_pass"] = gap >= GATES["astronaut_subject_background_gap_min"]
        else:
            metrics.update(score(grid, label))
        if call("describe")["head"] != head:
            raise ValueError("Depth inference cannot edit the saved photograph")
        results.append(metrics)
        (args.output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
        print(f"{case}: {elapsed:.3f}s", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("corpus", type=Path)
    parser.add_argument("output", type=Path)
    run(parser.parse_args())
