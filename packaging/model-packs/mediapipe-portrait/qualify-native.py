"""Qualify a real portrait pack through the native CLI and stdio MCP."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from PIL import Image


def command(binary, environment, operation, request):
    result = subprocess.run(
        [binary, operation, "--json", "-"],
        env=environment, input=json.dumps(request), text=True, capture_output=True, check=False,
    )
    if result.returncode:
        raise RuntimeError(result.stdout + result.stderr)
    return json.loads(result.stdout)


def mcp_request(binary, environment, arguments):
    process = subprocess.Popen(
        [binary], env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    )
    try:
        def call(identifier, method, params=None):
            payload = {"jsonrpc": "2.0", "method": method}
            if identifier is not None:
                payload["id"] = identifier
            if params is not None:
                payload["params"] = params
            process.stdin.write(json.dumps(payload) + "\n")
            process.stdin.flush()
            if identifier is None:
                return None
            for line in process.stdout:
                response = json.loads(line)
                if response.get("id") == identifier:
                    if "error" in response:
                        raise RuntimeError(response["error"])
                    return response["result"]
            raise RuntimeError("MCP stopped without an answer")

        call(1, "initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "portrait-qualification", "version": "1"},
        })
        call(None, "notifications/initialized")
        assert "quanta_segment" in {tool["name"] for tool in call(2, "tools/list", {})["tools"]}
        response = call(3, "tools/call", {"name": "quanta_segment", "arguments": arguments})
        if response.get("isError"):
            raise RuntimeError(response)
        return response["structuredContent"]
    finally:
        process.stdin.close()
        process.wait(timeout=30)


def raster(root, digest, shape=(480, 640)):
    path = root / "objects" / "sha256" / digest[:2] / digest[2:4] / digest
    data = path.read_bytes()
    assert hashlib.sha256(data).hexdigest() == digest
    return np.frombuffer(data, dtype=np.uint8).reshape(shape)


def verify_export(original, exported, metadata, root):
    width = original.shape[1]
    changed = np.any(original != exported, axis=-1)
    assert np.count_nonzero(changed) > 1000, "The face edit changed too few pixels"
    assert not np.any(changed[:, width // 2:]), "The second person changed"
    face = raster(root, metadata["raster_digests"]["face-skin"])
    clothing = raster(root, metadata["raster_digests"]["clothing"])
    assert not np.any(changed & (face == 0)), "A zero-coverage pixel changed"
    assert not np.any(changed & (clothing > 127)), "A clothing pixel changed"
    return int(np.count_nonzero(changed))


def independent_scores(binary, environment, output):
    fixtures = Path(__file__).resolve().parents[3] / "tests/fixtures/segmentation-held-out"
    registered = {case["id"]: case for case in json.loads((fixtures / "manifest.json").read_bytes())["cases"]}
    scores = []
    for case, region in [("camera-hair", "hair"), ("lunar-astronaut", "person"), ("espresso-saucer", "person")]:
        record = registered[case]
        original = fixtures / record["input"]
        assert hashlib.sha256(original.read_bytes()).hexdigest() == record["input_sha256"]
        project = output / f"{case}.quanta"

        def invoke(operation, body):
            return command(binary, environment, operation, {"document": str(project)} | body)

        revision = invoke("open", {"source": str(original)})["head"]
        frame = invoke("render", {"revision": revision, "targets": ["receipt"]})["frame"]
        result = invoke("segment", {
            "model": "mediapipe-portrait", "revision": revision, "frame": frame["id"],
            "idempotency_key": case, "positive_points": [[100, 100]],
        })["metadata"]
        coverage = raster(project, result["raster_digests"][region], (frame["height"], frame["width"]))
        if case == "espresso-saucer":
            assert not result["faces"] and not result["person_detected"] and not coverage.any()
            scores.append({"case": case, "false_coverage_pixels": 0})
            continue
        labels = fixtures / record["reference"]
        assert hashlib.sha256(labels.read_bytes()).hexdigest() == record["reference_sha256"]
        reference = np.asarray(Image.open(labels)) >= 128
        predicted = coverage >= 128
        iou = np.count_nonzero(reference & predicted) / np.count_nonzero(reference | predicted)
        alpha = coverage / 255
        soft = alpha[reference].sum() / (np.count_nonzero(reference) + alpha[~reference].sum())
        scores.append({"case": case, "class": region, "iou": iou, "soft_iou": soft,
                       "fixture_threshold": record["minimum_iou"], "passed": iou >= record["minimum_iou"]})
    return scores


def independent_group(binary, environment, output):
    fixtures = Path(__file__).resolve().parents[3] / "tests/fixtures/portrait-validation"
    case = json.loads((fixtures / "manifest.json").read_bytes())
    photo = fixtures / case["photo"]["path"]
    assert hashlib.sha256(photo.read_bytes()).hexdigest() == case["photo"]["sha256"]
    project = output / "group-dog-show.quanta"

    def invoke(operation, body):
        return command(binary, environment, operation, {"document": str(project)} | body)

    revision = invoke("open", {"source": str(photo)})["head"]
    frame = invoke("render", {"revision": revision, "targets": ["receipt"]})["frame"]
    receipt = invoke("segment", {
        "model": "mediapipe-portrait", "revision": revision, "frame": frame["id"],
        "idempotency_key": "natural-group", "positive_points": [case["prompt"]],
    })["metadata"]
    coverage = raster(project, receipt["raster_digests"]["person"], (frame["height"], frame["width"]))
    scores = []
    for instance in case["annotated_instances"]:
        mask = fixtures / instance["path"]
        assert hashlib.sha256(mask.read_bytes()).hexdigest() == instance["sha256"]
        independent = np.asarray(Image.open(mask)) >= 128
        recall = float((coverage[independent] >= 128).mean())
        scores.append({"label": instance["path"], "recall": recall,
                       "minimum_recall": instance["minimum_recall"], "passed": recall >= instance["minimum_recall"]})
    return {"case": photo.stem, "faces": len(receipt["faces"]),
            "selected_face": receipt["selected_face"], "person_detected": receipt["person_detected"],
            "annotated_instances": scores, "passed": all(score["passed"] for score in scores)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("quanta", type=Path)
    parser.add_argument("mcp", type=Path)
    parser.add_argument("group", type=Path)
    parser.add_argument("--quality", action="store_true", help="Require existing independent selection label thresholds")
    args = parser.parse_args()
    fixture = args.group.resolve()
    assert hashlib.sha256(fixture.read_bytes()).hexdigest() == (
        "bd39a196f5bc729fc96f02666370e34b67acf56dece4492d562df64eadb92d63"
    )
    environment = os.environ.copy()
    offline = environment | {"QUANTA_DISABLE_INFERENCE": "1"}
    offline.pop("QUANTA_MODEL_PACKS_DIR", None)
    offline.pop("QUANTA_ONNXRUNTIME_LIBRARY", None)
    with tempfile.TemporaryDirectory(prefix="quanta-portrait-") as directory:
        output = Path(directory)
        project = output / "contrast.quanta"
        binary = args.quanta.resolve()

        def invoke(operation, body, env=environment):
            return command(binary, env, operation, {"document": str(project)} | body)

        head = invoke("open", {"source": str(fixture)})["head"]
        frame = invoke("render", {"revision": head, "targets": ["receipt"]})["frame"]
        request = {"model": "mediapipe-portrait", "revision": head, "frame": frame["id"]}
        left = invoke("segment", request | {"idempotency_key": "left", "positive_points": [[160, 156]]})
        right = mcp_request(args.mcp.resolve(), environment, request | {
            "document": str(project), "idempotency_key": "right", "positive_points": [[484, 164]],
        })
        for prediction, index in [(left, 1), (right, 2)]:
            assert prediction["metadata"]["selected_face"] == index
            assert len(prediction["metadata"]["faces"]) == 2
            assert set(prediction["metadata"]["named_masks"]) == {
                "person", "hair", "body-skin", "clothing", "face-skin", "left-eye", "right-eye", "lips",
            }
        mask = left["metadata"]["named_masks"]["face-skin"]
        assert mask != right["metadata"]["named_masks"]["face-skin"]
        assert invoke("segment", request | {"idempotency_key": "left", "positive_points": [[160, 156]]}, offline) == left

        candidate = invoke("apply", {"base_revision": head, "edits": [{
            "action": "insert", "node": {
                "id": "lift", "type": "exposure", "version": 1, "params": {"ev": 0.35}, "mask": mask,
            },
        }]}, offline)["revision"]["id"]
        invoke("save", {"revision": candidate, "expected_head": head}, offline)
        assert invoke("open", {}, offline)["head"] == candidate
        original, edited = output / "original.png", output / "edited.png"
        for revision, file in [(head, original), (candidate, edited)]:
            invoke("export", {"revision": revision, "destination": str(file), "format": "png"}, offline)
        changed = verify_export(np.asarray(Image.open(original)), np.asarray(Image.open(edited)), left["metadata"], project)
        verify = invoke("verify", {}, offline)
        scores = independent_scores(binary, environment, output)
        scores.append(independent_group(binary, environment, output))
        print(json.dumps({
            "selected_faces": [1, 2], "cli": True, "mcp": True, "offline_replay": True,
            "changed_pixels": changed, "protected_pixels_changed": 0, "revision": candidate, "verify": verify,
            "independent_scores": scores,
        }))
        if args.quality and any(not score.get("passed", True) for score in scores):
            raise SystemExit("One or more independent label gates failed")


if __name__ == "__main__":
    main()
