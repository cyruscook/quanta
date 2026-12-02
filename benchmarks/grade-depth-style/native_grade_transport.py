"""Exercise a real installed adaptive grade through the native CLI and stdio MCP."""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import subprocess



HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / "tests/fixtures/segmentation-held-out"


def cli(binary, env, command, arguments):
    result = subprocess.run(
        [binary, command, "--json", "-"],
        input=json.dumps(arguments), text=True, capture_output=True, env=env, check=False,
    )
    body = json.loads(result.stdout)
    if result.returncode != 0:
        raise RuntimeError(f"{command}: {body} {result.stderr}")
    return body


@contextmanager
def mcp(binary, env):
    with subprocess.Popen(
        [binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env,
    ) as server:
        identifier = 0

        def request(method, params):
            nonlocal identifier
            identifier += 1
            message = {"jsonrpc": "2.0", "method": method, "id": identifier, "params": params}
            server.stdin.write(json.dumps(message) + "\n")
            server.stdin.flush()
            for line in server.stdout:
                response = json.loads(line)
                if response.get("id") == identifier:
                    if "error" in response:
                        raise RuntimeError(response["error"])
                    return response["result"]
            raise RuntimeError("MCP closed before answering")

        request("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "grade-feasibility", "version": "1"},
        })
        server.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
        server.stdin.flush()
        assert any(tool["name"] == "quanta_grade" for tool in request("tools/list", {})["tools"])

        def call(command, arguments):
            reply = request("tools/call", {"name": "quanta_" + command.replace("-", "_"),
                                           "arguments": arguments})
            if reply.get("isError", False):
                raise RuntimeError(reply)
            return reply["structuredContent"]

        try:
            yield call
        finally:
            server.stdin.close()
            server.wait(timeout=30)


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("cli", type=Path)
    args.add_argument("mcp", type=Path)
    args.add_argument("directory", type=Path)
    args.add_argument("--packaged", action="store_true",
                      help="Use only the standard library for the downloaded-product smoke test")
    config = args.parse_args()
    work = config.directory.resolve()
    work.mkdir(parents=True, exist_ok=True)
    project = str(work / "photo.quanta")
    env = os.environ.copy()
    call = lambda cmd, req: cli(config.cli.resolve(), env, cmd, {"document": project, **req})
    original = FIXTURES / "lunar-astronaut.png"
    label = next(case for case in json.loads((FIXTURES / "manifest.json").read_text())["cases"]
                 if case["id"] == "lunar-astronaut")
    assert hashlib.sha256(original.read_bytes()).hexdigest() == label["input_sha256"]
    head = call("open", {"source": str(original)})["head"]
    description = call("describe", {})
    assert description["model_packs"][0]["status"] == "installed"
    frame = call("render", {"revision": head, "targets": ["receipt"]})["frame"]
    mask = call("mask", {"frame": frame["id"], "geometry": {
        "type": "polygon", "points": label["outline"], "feather": 0,
    }})["mask"]["id"]

    full = call("grade", {"revision": head, "id": "full_grade", "strength": 1})
    gentle_request = {"revision": head, "id": "gentle_grade", "strength": 0.45,
                      "idempotency_key": "gentle-grade"}
    gentle = call("grade", gentle_request)
    assert gentle == call("grade", gentle_request)
    with mcp(config.mcp.resolve(), env) as tool:
        subject = tool("grade", {"document": project, "revision": head, "id": "subject_grade",
                                  "strength": 0.75, "mask": mask})
    revisions = [candidate["revision"]["id"] for candidate in [full, gentle, subject]]
    assert len(set(revisions)) == 3
    assert call("describe", {})["head"] == head
    assert len({candidate["inference"]["lut_sha256"] for candidate in [full, gentle, subject]}) == 1
    selected = subject["revision"]["id"]
    call("save", {"revision": selected, "expected_head": head})

    # Reopen with both pack locations absent and inference explicitly disabled.
    offline = env.copy()
    offline.pop("QUANTA_MODEL_PACKS_DIR", None)
    offline.pop("QUANTA_ONNXRUNTIME_LIBRARY", None)
    offline["QUANTA_DISABLE_INFERENCE"] = "1"
    export = str(work / "grade.png")
    with mcp(config.mcp.resolve(), offline) as tool:
        reopened = tool("open", {"document": project})
        assert reopened["head"] == selected
        exported = tool("export", {"document": project, "revision": selected,
                                    "destination": export, "format": "png"})
        zero = tool("apply", {"document": project, "base_revision": selected, "edits": [
            {"action": "set", "node_id": "subject_grade", "params": {"strength": 0}}
        ]})
    zero = cli(config.cli.resolve(), offline, "render", {
        "document": project, "revision": zero["revision"]["id"], "targets": ["receipt"],
    })
    if config.packaged:
        original_digest = call("render", {"revision": head, "targets": ["receipt"]})["pixel_digest"]
        assert zero["pixel_digest"] == original_digest
        assert exported["pixel_digest"] != original_digest
        print(json.dumps({"selected": selected, "exported": exported["digest"],
                          "lut": subject["inference"]["lut_sha256"], "zero_strength_exact": True}))
        return
    import numpy as np
    from grade_replay import linear_to_srgb, sample_table, srgb_to_linear
    base = call("render", {"revision": head, "targets": ["pixels", "receipt"]})
    final = call("render", {"revision": selected, "targets": ["pixels", "receipt"]})
    coverage = call("render", {"revision": head, "coverage": mask, "targets": ["pixels"]})
    pixels = lambda result: np.fromfile(result["pixels"]["path"], "<f4").reshape(-1, 4)
    before, after, opacity = pixels(base), pixels(final), pixels(coverage)[:, :1]
    outside = opacity[:, 0] == 0
    assert outside.any() and (~outside).any()
    assert before[outside].tobytes() == after[outside].tobytes()
    assert before[:, 3].tobytes() == after[:, 3].tobytes()

    digest = subject["inference"]["lut_sha256"]
    lut_path = Path(project) / "objects/sha256" / digest[:2] / digest[2:4] / digest
    assert hashlib.sha256(lut_path.read_bytes()).hexdigest() == digest
    table = np.fromfile(lut_path, "<f4").reshape(33, 33, 33, 3)
    encoded = np.clip(before[:, :3].astype(np.float64), 0, 1)
    source = srgb_to_linear(encoded)
    mapped = srgb_to_linear(sample_table(table, encoded))
    expected = linear_to_srgb(source + (mapped - source) * 0.75 * opacity)
    error = float(np.max(np.abs(after[:, :3] - expected)))
    gate = json.loads((HERE / "gates.json").read_text())["adaptive_lut"]
    assert error <= gate["independent_replay_rgba_max_absolute_error"], error
    assert zero["pixel_digest"] == base["pixel_digest"]
    assert exported["pixel_digest"] != base["pixel_digest"]
    print(json.dumps({
        "revisions": revisions, "selected": selected, "lut_sha256": subject["inference"]["lut_sha256"],
        "reopened_export_digest": exported["pixel_digest"], "zero_strength_exact": True,
        "protected_pixels_exact": int(outside.sum()), "independent_replay_max_absolute_error": error,
    }, indent=2))


if __name__ == "__main__":
    main()
