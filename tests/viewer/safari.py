"""Exercise released application assets in Apple's Safari using W3C WebDriver."""
import base64
import functools
import hashlib
import json
import os
import platform
import subprocess
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[2]
DRIVER = "http://127.0.0.1:4444"
PROJECT = ROOT / "benchmarks/agentic-drive/runs/2.0.0/documents/photo-01/manifest.json"
PHOTO = ROOT / "benchmarks/agentic-drive/cases/photo-01/photo-01-source.jpg"
ORIENTED_FIXTURE = ROOT / "tests/fixtures/orientation/portrait-6.jpg"
AUTHORING_STEPS = ROOT / "tests/viewer/windows-authoring-page.js"
GRADE_PACK = ROOT / "packaging/model-packs/quanta-adaptive-grade"


def portable_files(manifest, photo, project_id, generation):
    def encode(value):
        return json.dumps(value, separators=(",", ":")).encode()

    def path(digest):
        return f"objects/sha256/{digest[:2]}/{digest[2:4]}/{digest}"

    files = {}

    def put(kind, value):
        payload = encode({"type": kind, "value": value})
        digest = hashlib.sha256(payload).hexdigest()
        files[path(digest)] = payload
        return digest

    source_digest = hashlib.sha256(photo).hexdigest()
    assert source_digest == manifest["source"]["identity"]["digest"]
    files[path(source_digest)] = photo
    source = put("source", {
        "source": {key: value for key, value in manifest["source"].items() if key != "locator"},
        "storage": {"mode": "managed", "byte_length": len(photo)},
    })
    revisions = {}
    labels = {}
    for uid, revision in manifest["revisions"].items():
        if revision.get("label") is not None:
            labels[uid] = revision["label"]
        revisions[uid] = put("revision", {
            "id": uid, "parent": revision["parent"], "recipe_digest": revision["recipe_digest"],
            "recipe": put("recipe", revision["recipe"]),
        })
    frames = {
        uid: put("frame", {"frame": frame, "settings": manifest["frame_settings"].get(uid)})
        for uid, frame in manifest["frames"].items()
    }
    catalog = put("catalog", {
        "source": source, "head": manifest["head"], "revision_index": revisions,
        "mask_index": {uid: put("mask", mask) for uid, mask in manifest["masks"].items()},
        "frame_index": frames, "idempotency_index": {}, "labels": labels,
    })
    files["manifest.json"] = encode({
        "version": 3, "project_id": project_id, "root": catalog,
        "generation": generation, "store_format": 1,
    })
    return [(name, base64.b64encode(payload).decode()) for name, payload in files.items()]


def command(path, body=None, method=None):
    payload = json.dumps(body).encode() if body is not None else None
    request = Request(DRIVER + path, data=payload, method=method,
                      headers={"Content-Type": "application/json"})
    try:
        with urlopen(request, timeout=130) as response:
            return json.load(response)["value"]
    except HTTPError as error:
        raise RuntimeError(error.read().decode()) from error


def until(check, description, diagnostics=None):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(0.2)
    detail = "" if diagnostics is None else f"\nViewer state: {diagnostics()}"
    raise AssertionError("Timed out waiting for " + description + detail)


class ViewerHandler(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, ".mjs": "text/javascript", ".wasm": "application/wasm"}

    def translate_path(self, path):
        if path.startswith("/quanta/"):
            path = "/viewer/" + path[len("/quanta/"):]
        return super().translate_path(path)


def serve_viewer():
    handler = functools.partial(ViewerHandler, directory=str(ROOT / "dist"))
    server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def qualify_authoring(prefix, browser_version):
    async_steps = AUTHORING_STEPS.read_text()
    source = base64.b64encode(ORIENTED_FIXTURE.read_bytes()).decode()

    def run_steps(method, *values):
        script = async_steps + """
          const method = arguments[0];
          const callback = arguments[arguments.length - 1];
          const values = Array.from(arguments).slice(1, -1);
          globalThis.hostedAuthoring[method](...values).then(
            result => callback({result}),
            error => callback({error: error.stack || String(error)}));
        """
        reply = command(prefix + "/execute/async", {"script": script, "args": [method, *values]})
        assert "error" not in reply, reply
        return reply.get("result")

    server = serve_viewer()
    url = f"http://127.0.0.1:{server.server_port}/quanta/viewer/"
    try:
        command(prefix + "/url", {"url": url})
        report = run_steps("renderFixture", source, os.environ.get("GITHUB_SHA"))
    finally:
        server.shutdown()
        server.server_close()

    grade_pack = {
        "manifest": base64.b64encode((GRADE_PACK / "manifest.json").read_bytes()).decode(),
        "graph": base64.b64encode((GRADE_PACK / "grade.onnx").read_bytes()).decode(),
    }
    report["grade"] = run_steps("renderGrade", grade_pack, report)
    run_steps("deleteModelCache")
    started = time.monotonic()
    command(prefix + "/url", {"url": url})
    run_steps("replayFixture", report)
    report["offlineReloadAndExportMs"] = (time.monotonic() - started) * 1000
    report["system"] = {
        "platform": platform.system(),
        "release": platform.mac_ver()[0],
        "architecture": platform.machine(),
        "cpu": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
        "logicalCpuCount": os.cpu_count(),
        "memoryBytes": int(subprocess.check_output(["sysctl", "-n", "hw.memsize"], text=True)),
    }
    report["browser"] = {"engine": "safari", "version": browser_version, "distribution": "Apple Safari"}
    path = ROOT / "target/qualification/hosted-safari.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    serialized = json.dumps(report, indent=2) + "\n"
    path.write_text(serialized)
    print(serialized, flush=True)


def run():
    session = command("/session", {"capabilities": {"alwaysMatch": {"browserName": "safari"}}})
    print("Safari", session["capabilities"]["browserVersion"], flush=True)
    prefix = "/session/" + session["sessionId"]
    command(prefix + "/timeouts", {"script": 120_000})
    server = serve_viewer()

    def evaluate(script, *args):
        return command(prefix + "/execute/sync", {"script": script, "args": args})

    def inspect():
        return evaluate("""
          return {b:document.querySelector('#id-b').textContent,
                  a:document.querySelector('#id-a').textContent,
                  mode:document.querySelector('#project-mode').textContent,
                  status:document.querySelector('#preview-status').textContent,
                  notice:document.querySelector('#notice-message').textContent,
                  visible:!!document.querySelector('#photo:not([hidden]) canvas')};
        """)

    # Supply the paths a directory picker returns. DataTransfer represents a
    # flat selection in Safari and can discard the nested folder path.
    def import_snapshot(files):
        evaluate("""
          const files = arguments[0].map(([name, serialized]) => {
            const bytes = Uint8Array.from(atob(serialized), c => c.charCodeAt(0));
            const file = new File([bytes], name.split('/').at(-1));
            Object.defineProperty(file, 'webkitRelativePath', {value:'photo.quanta/' + name});
            return file;
          });
          const input = document.querySelector('#snapshot-input');
          Object.defineProperty(input, 'files', {configurable:true, value:files});
          try {
            input.dispatchEvent(new Event('change', {bubbles:true}));
          } finally {
            delete input.files;
          }
        """, files)

    try:
        command(prefix + "/url", {"url": f"http://127.0.0.1:{server.server_port}/quanta/viewer/"})
        until(lambda: evaluate("""
          return !!document.querySelector('#version-welcome')?.textContent;
        """), "the Viewer to finish initializing")
        raw = PROJECT.read_bytes()
        manifest = json.loads(raw)
        project_id = hashlib.sha256(raw).hexdigest()
        photo = PHOTO.read_bytes()
        final = manifest["head"]
        previous = manifest["revisions"][final]["parent"]
        manifest["head"] = previous
        import_snapshot(portable_files(manifest, photo, project_id, 1))
        until(lambda: inspect()["visible"], "the rendered photograph", inspect)
        state = inspect()
        print("First snapshot", state, flush=True)
        assert state["mode"] == "Snapshot" and previous.startswith(state["b"]) and state["b"]
        manifest["head"] = final
        import_snapshot(portable_files(manifest, photo, project_id, 2))
        evaluate("""
          document.querySelector('#toggle-history').click();
          document.querySelector('#all-revisions').click();
        """)
        until(lambda: evaluate("""
          const id = arguments[0].slice(0, 7);
          return Array.from(document.querySelectorAll('#revision-list li')).some(row =>
            row.textContent.includes(id) && row.textContent.includes('Saved'));
        """, final), "the reimported saved revision", inspect)
        after = inspect()
        assert (state["a"], state["b"]) == (after["a"], after["b"])
        print("Reimport preserved the comparison.", flush=True)
        qualify_authoring(prefix, session["capabilities"]["browserVersion"])
    finally:
        server.shutdown()
        server.server_close()
        command(prefix, method="DELETE")


if __name__ == "__main__":
    with subprocess.Popen(["/usr/bin/safaridriver", "-p", "4444"]) as driver:
        try:
            def ready():
                try:
                    return command("/status").get("ready")
                except URLError:
                    return False
            until(ready, "safaridriver")
            run()
        finally:
            driver.terminate()
