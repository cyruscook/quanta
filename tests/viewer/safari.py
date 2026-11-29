"""Exercise released application assets in Apple's Safari using W3C WebDriver."""
import base64
import functools
import hashlib
import json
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


def command(path, body=None, method=None):
    payload = json.dumps(body).encode() if body is not None else None
    request = Request(DRIVER + path, data=payload, method=method,
                      headers={"Content-Type": "application/json"})
    try:
        with urlopen(request, timeout=60) as response:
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


def run():
    session = command("/session", {"capabilities": {"alwaysMatch": {"browserName": "safari"}}})
    print("Safari", session["capabilities"]["browserVersion"], flush=True)
    prefix = "/session/" + session["sessionId"]
    handler = functools.partial(SimpleHTTPRequestHandler, directory=str(ROOT / "dist"))
    server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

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
    def import_snapshot(manifest, source_digest, source_bytes):
        evaluate("""
          const manifest = new File([arguments[0]], 'manifest.json');
          const name = arguments[1];
          const bytes = Uint8Array.from(atob(arguments[2]), c => c.charCodeAt(0));
          const source = new File([bytes], name);
          Object.defineProperty(manifest, 'webkitRelativePath', {value:'photo.quanta/manifest.json'});
          Object.defineProperty(source, 'webkitRelativePath', {value:'photo.quanta/blobs/' + name});
          const input = document.querySelector('#snapshot-input');
          Object.defineProperty(input, 'files', {configurable:true, value:[manifest, source]});
          try {
            input.dispatchEvent(new Event('change', {bubbles:true}));
          } finally {
            delete input.files;
          }
        """, json.dumps(manifest, separators=(",", ":")), source_digest, source_bytes)

    try:
        command(prefix + "/url", {"url": f"http://127.0.0.1:{server.server_port}/viewer/"})
        until(lambda: evaluate("""
          return !!document.querySelector('#version-welcome')?.textContent;
        """), "the Viewer to finish initializing")
        manifest = json.loads(PROJECT.read_bytes())
        manifest["version"] = 2
        manifest["project_id"] = hashlib.sha256(PROJECT.read_bytes()).hexdigest()
        manifest["source"].pop("locator", None)
        photo = PHOTO.read_bytes()
        source_digest = hashlib.sha256(photo).hexdigest()
        assert source_digest == manifest["source"]["identity"]["digest"]
        source_bytes = base64.b64encode(photo).decode()
        final = manifest["head"]
        previous = manifest["revisions"][final]["parent"]
        manifest["head"] = previous
        import_snapshot(manifest, source_digest, source_bytes)
        until(lambda: inspect()["visible"], "the rendered photograph", inspect)
        state = inspect()
        print("First snapshot", state, flush=True)
        assert state["mode"] == "Snapshot" and previous.startswith(state["b"]) and state["b"]
        manifest["head"] = final
        import_snapshot(manifest, source_digest, source_bytes)
        evaluate("document.querySelector('#all-revisions').click()")
        until(lambda: evaluate("""
          const id = arguments[0].slice(0, 7);
          return Array.from(document.querySelectorAll('#revision-list li')).some(row =>
            row.textContent.includes(id) && row.textContent.includes('Saved'));
        """, final), "the reimported saved revision", inspect)
        after = inspect()
        assert (state["a"], state["b"]) == (after["a"], after["b"])
        print("Reimport preserved the comparison.", flush=True)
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
