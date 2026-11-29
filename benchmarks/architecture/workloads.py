"""Fixed tool traces for Q-001. All coordinates are in the tool's documented frame."""

from functools import partial
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "tests/fixtures"
AGENTIC = ROOT / "benchmarks/agentic-drive"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def insert(node_id, kind, params, mask=None):
    node = {"id": node_id, "type": kind, "version": 1, "params": params}
    if mask is not None:
        node["mask"] = mask
    return {"action": "insert", "node": node}


def change(node_id, **params):
    return {"action": "set", "node_id": node_id, "params": params}


def candidate(call, label, base, *edits):
    return call(label, "apply", base_revision=base, edits=edits)["revision"]["id"]


def repeated(call, base):
    first = call("render-00", "render", revision=base, long_edge=1600)
    for iteration in range(1, 10):
        result = call(f"render-{iteration:02d}", "render", revision=base, long_edge=1600)
        if result != first:
            raise ValueError("exact repeated render differs from the initial receipt")


def siblings(call, base):
    frame = call("mask-frame", "render", revision=base, long_edge=256)["frame"]
    mask = call("mask", "mask", frame=frame["id"], geometry={
        "type": "rectangle", "x": 0, "y": 0,
        "width": frame["width"] / 2, "height": frame["height"],
    })["mask"]["id"]
    masked_edits = [insert(f"lift-{i:02d}", "exposure", {"ev": 0.01}, mask)
                    for i in range(32)]
    shared = candidate(call, "common-prefix", base, *masked_edits,
                       insert("finish", "sharpen", {"amount": 0.2}))
    for iteration in range(20):
        label = f"variant-{iteration:02d}"
        revision = candidate(call, label, shared, change("finish", amount=(iteration + 1) / 25))
        call(f"{label}-render", "render", revision=revision, long_edge=1600)


def white_balance(call, base):
    prepared = candidate(call, "common-prefix", base,
                         insert("balance", "white_balance", {}))
    for iteration in range(10):
        label = f"balance-{iteration:02d}"
        revision = candidate(call, label, prepared, change("balance", red=0.8 + iteration / 20))
        call(f"{label}-render", "render", revision=revision, long_edge=1600)


def cropped_digest(path, width, region):
    sha = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for row in range(region["y"], region["y"] + region["height"]):
            stream.seek((row * width + region["x"]) * 16)
            chunk = stream.read(region["width"] * 16)
            if len(chunk) != region["width"] * 16:
                raise ValueError("truncated full-frame RGBA f32 artifact")
            sha.update(chunk)
    return sha.hexdigest()


def regions(call, revision, long_edge):
    settings = {"revision": revision, "long_edge": long_edge}
    full = call("full-grid", "render", **settings)
    width, height = (full["frame"][dim] for dim in ("width", "height"))
    for label, region in [
        ("top-left", {"x": 0, "y": 0, "width": 8, "height": 6}),
        ("center", {"x": width // 2 - 128, "y": height // 2 - 128, "width": 256, "height": 256}),
        ("bottom-right", {"x": width - 8, "y": height - 6, "width": 8, "height": 6}),
    ]:
        output = call(label, "render", **settings, region=region)
        expected = cropped_digest(full["pixels"]["path"], width, region)
        actual = output["pixel_digest"]
        dimensions = output["frame"]["width"], output["frame"]["height"]
        if (actual != expected or dimensions != (region["width"], region["height"])
                or output["settings"]["region"] != region):
            raise ValueError(f"{label} does not match the independently sliced full frame")


def pointwise(call, base, *, long_edge=1600, sharpen=False):
    edits = [insert("lift", "exposure", {"ev": 0.25}),
             insert("color", "saturation", {"factor": 0.85})]
    if sharpen:
        edits.append(insert("finish", "sharpen", {"amount": 0.3, "radius": 2.0}))
    revision = candidate(call, "develop", base, *edits)
    regions(call, revision, long_edge)


def geometry(call, base):
    frame = call("oriented-frame", "render", revision=base)["frame"]
    settings = {"width": frame["width"] - 2, "height": frame["height"] - 2, "x": 1, "y": 1}
    prepared = candidate(call, "warp", base,
                         insert("perspective", "perspective",
                                {"top_left_x": 0.03, "top_right_y": 0.02,
                                 "bottom_right_x": 0.97, "bottom_left_y": 0.98}),
                         insert("finish", "sharpen", {"amount": 0.2}))
    for iteration, (size, profile) in enumerate([(448, "srgb"), (512, "linear_srgb"), (576, "working")]):
        extent = {**settings, "x": 1 + iteration,
                  "width": settings["width"] - iteration}
        revision = candidate(call, f"crop-{iteration}", prepared, insert("crop", "crop", extent))
        call(f"view-{iteration}", "render", revision=revision, long_edge=size, profile=profile)
    regions(call, prepared, 512)


def observations(call, base):
    frame = call("base-render", "render", revision=base, long_edge=256)["frame"]
    x, y = frame["width"] / 2, frame["height"] / 2
    target = call("repair-mask", "mask", frame=frame["id"], geometry={
        "type": "rectangle", "x": x, "y": y, "width": 6, "height": 6,
    })["mask"]["id"]
    revision = candidate(call, "repair", base, insert("repair", "remove", {
        "frame": frame["id"], "guides": [[[x - 12, y + 3], [x + 3, y + 3]]], "grain": 0,
    }, target))
    settings = {"revision": revision, "long_edge": 256}
    rendered = call("render", "render", **settings)
    call("measure", "measure", **settings)
    call("compare", "compare", **settings, other_revision=base, mode="statistics")
    for iteration in range(5):
        call(f"segment-{iteration}", "segment", revision=revision, frame=rendered["frame"]["id"],
             model="sam3.1", positive_points=[[x + iteration, y]],
             idempotency_key=f"refine-{iteration}", seed=17)
    call("export", "export", **settings, destination="observed.png", format="png")
    call("save", "save", revision=revision, expected_head=base)


def exports(call, base):
    for fmt in ("png", "jpeg", "tiff"):
        call(fmt, "export", revision=base, destination=f"full.{fmt}", format=fmt)


def parallel(call, base):
    settings = {"revision": base, "long_edge": 1600}
    responses = call("mixed-batch", "mcp_batch", requests=[
        ("render", dict(settings)),
        ("render", dict(settings)),
        ("render", dict(settings)),
        ("render", dict(settings)),
        ("measure", dict(settings)),
    ])
    first = responses[0]
    if responses[:4] != [first] * 4 or responses[4]["frame"] != first["frame"]:
        raise ValueError("concurrent observations returned inconsistent results")


def history(call, base):
    current = candidate(call, "initial-edit", base, insert("lift", "exposure", {"ev": 0.1}))
    first = current
    for iteration in range(500):
        current = candidate(call, f"retain-{iteration:03d}", current,
                            change("lift", ev=0.15 if iteration % 2 == 0 else 0.1))
    outcomes = []
    for name, revision in (("first", first), ("last", current)):
        authored = call(f"describe-{name}", "describe", revision=revision)["revision"]
        rendered = call(f"render-{name}", "render", revision=revision, long_edge=256)
        outcomes.append((authored["recipe_digest"], rendered["pixel_digest"]))
    if first == current or outcomes[0] != outcomes[1]:
        raise ValueError("equal remembered recipes must have distinct revisions and equal pixels")


def verify_sources(raw_cache, dataset):
    inputs = {}
    manifest = json.loads((AGENTIC / "manifest.json").read_text())
    for case in manifest["cases"]:
        path = AGENTIC / case["source"]
        inputs[case["id"]] = (path, case["sha256"][path.name])
    raw_manifest = json.loads((FIXTURES / "raw/manifest.json").read_text())
    raw = {case["file"]: case["sha256"] for case in raw_manifest["cases"]}
    inputs["portrait-dng"] = (FIXTURES / "raw/portrait.dng", raw["portrait.dng"])
    if raw_cache is not None:
        for name in ("canon-7d.CR2", "raspberry-pi-hq-pydng.dng", "canon-5d3-adobe-linear.dng"):
            inputs[name] = (raw_cache / name, raw[name])
    orientation_manifest = json.loads((FIXTURES / "orientation/cases.json").read_text())
    name = "portrait-6.jpg"
    inputs["orientation-6"] = (FIXTURES / "orientation" / name,
                               next(case["sha256"] for case in orientation_manifest["cases"]
                                    if case["file"] == name))
    if dataset is not None:
        for line in dataset.read_text().splitlines():
            checksum, name = line.split(maxsplit=1)
            path = dataset.parent / name
            inputs[path.stem] = (path, checksum)
    return inputs


def scenarios(inputs):
    traces = {f"repeat-{i:02d}": (f"photo-{i:02d}", repeated) for i in range(1, 6)}
    traces.update({
        "late-siblings": ("photo-03", siblings),
        "raw-white-balance": ("portrait-dng", white_balance),
        "pointwise-roi": ("photo-01", pointwise),
        "source-grid-roi": ("photo-01", partial(pointwise, long_edge=None, sharpen=True)),
        "oriented-warp-roi": ("orientation-6", geometry),
        "mixed-observations": ("photo-04", observations),
        "full-export": ("photo-05", exports),
        "mcp-fanout": ("photo-03", parallel),
        "retained-history": ("orientation-6", history),
    })
    for name in ("canon-7d.CR2", "raspberry-pi-hq-pydng.dng", "canon-5d3-adobe-linear.dng"):
        if name in inputs:
            traces[f"raw-wb-{name}"] = (name, white_balance)
    if "canon-7d.CR2" in inputs:
        traces["raw-full-export"] = ("canon-7d.CR2", exports)
    for name in ("jpeg-24mp", "jpeg-48mp"):
        if name in inputs:
            traces[f"repeat-{name}"] = (name, repeated)
            traces[f"export-{name}"] = (name, exports)
    return traces
