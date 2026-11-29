"""Exercise released application assets in Apple's Safari using W3C WebDriver."""
import base64
import functools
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


def until(check, description):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(0.2)
    raise AssertionError("Timed out waiting for " + description)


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
                  visible:!!document.querySelector('#photo:not([hidden]) canvas')};
        """)

    # WebDriver supplies the two local Files to the real input change handler.
    # The directory chooser itself is owned by macOS.
    def import_snapshot(manifest):
        evaluate("""
          const files = new DataTransfer();
          const manifest = new File([arguments[0]], 'manifest.json');
          const name = arguments[1];
          const bytes = Uint8Array.from(atob(arguments[2]), c => c.charCodeAt(0));
          for (const file of [manifest, new File([bytes], name, {type:'image/jpeg'})]) {
            Object.defineProperty(file, 'webkitRelativePath', {value:'photo.quanta/' + file.name});
            files.items.add(file);
          }
          const input = document.querySelector('#snapshot-input');
          input.files = files.files;
          input.dispatchEvent(new Event('change', {bubbles:true}));
        """, manifest, PHOTO.name, base64.b64encode(PHOTO.read_bytes()).decode())

    try:
        command(prefix + "/url", {"url": f"http://127.0.0.1:{server.server_port}/viewer/"})
        manifest = json.loads(PROJECT.read_bytes())
        final = manifest["head"]
        previous = manifest["revisions"][final]["parent"]
        manifest["head"] = previous
        import_snapshot(json.dumps(manifest, separators=(",", ":")))
        until(lambda: inspect()["visible"], "the rendered photograph")
        state = inspect()
        print("First snapshot", state, flush=True)
        assert state["mode"] == "Snapshot" and previous.startswith(state["b"]) and state["b"]
        import_snapshot(PROJECT.read_text())
        evaluate("document.querySelector('#all-revisions').click()")
        until(lambda: evaluate("""
          const id = arguments[0].slice(0, 7);
          return Array.from(document.querySelectorAll('#revision-list li')).some(row =>
            row.textContent.includes(id) && row.textContent.includes('Saved'));
        """, final), "the reimported saved revision")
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
