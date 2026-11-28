#!/usr/bin/env python3
"""Materialize the fifteen reference-free cases for the manual editing benchmark."""
import argparse
from hashlib import file_digest
import json
from pathlib import Path
import shutil
import tempfile
from urllib.parse import urlparse
from urllib.request import urlopen

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[2] / "tests" / "fixtures"


def checksum(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def source_catalog():
    sources = {}
    for group in ("segmentation-held-out", "segmentation-final", "segmentation-confirmation"):
        manifest = FIXTURES / group / "manifest.json"
        for item in json.loads(manifest.read_text())["cases"]:
            sources[item["id"]] = (item["source_url"], item["source_sha256"], item["credit"])
    for item in json.loads((FIXTURES / "raw/manifest.json").read_text())["cases"]:
        if "expected" in item:
            source = item["source_url"] if item.get("cache_only") else FIXTURES / "raw" / item["file"]
            sources[item["file"]] = (source, item["sha256"], item["credit"])
    return sources


def materialize(source, destination, digest):
    if destination.exists() and checksum(destination) == digest:
        return
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        staged = Path(temp) / "source"
        if isinstance(source, Path):
            shutil.copyfile(source, staged)
        else:
            with urlopen(source, timeout=90) as response, staged.open("wb") as stream:
                shutil.copyfileobj(response, stream)
        if checksum(staged) != digest:
            raise ValueError(f"Source digest mismatch for {destination.name}")
        staged.replace(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--raw-cache", type=Path, help="reuse originals from RAW qualification")
    args = parser.parse_args()
    catalog = source_catalog()
    suite = []
    for edit in json.loads((HERE / "briefs.json").read_text()):
        key = edit["id"]
        if "source" in edit:
            source, digest, credit = (edit["source"][k] for k in ("url", "sha256", "credit"))
        else:
            source, digest, credit = catalog[key]
        if args.raw_cache and (args.raw_cache / key).is_file():
            source = args.raw_cache / key
        suffix = Path(key).suffix or Path(urlparse(str(source)).path).suffix
        case_id = Path(key).stem
        folder = args.output / case_id
        folder.mkdir(parents=True, exist_ok=True)
        photo = folder / ("source" + suffix.lower())
        materialize(source, photo, digest)
        (folder / "brief.md").write_text(edit["brief"] + "\n")
        (folder / "follow-up.md").write_text(edit["follow_up"] + "\n")
        suite.append(dict(id=case_id, source=f"{case_id}/{photo.name}", brief=f"{case_id}/brief.md",
                          follow_up=f"{case_id}/follow-up.md", credit=credit, sha256={photo.name: digest}))
    path = args.output / "manifest.json"
    path.write_text(json.dumps({"version": 1, "cases": suite}, indent=2) + "\n")
    print(path)


if __name__ == "__main__":
    main()
