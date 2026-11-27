#!/usr/bin/env python3
"""Populate a checksum-verified cache for the large RAW conformance corpus."""

import argparse
from hashlib import file_digest
import json
from pathlib import Path
import shutil
import tempfile
from urllib.request import urlopen


def digest(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def fetch(cache):
    manifest = Path(__file__).with_name("manifest.json")
    cache.mkdir(parents=True, exist_ok=True)
    cases = json.loads(manifest.read_text(encoding="utf-8"))["cases"]
    for case in cases:
        if not case.get("cache_only"):
            continue
        destination = cache / case["file"]
        if destination.exists() and digest(destination) == case["sha256"]:
            print(f"Verified {destination}")
            continue
        with tempfile.TemporaryDirectory(dir=cache) as temporary_directory:
            temporary = Path(temporary_directory) / destination.name
            with urlopen(case["source_url"], timeout=60) as response, temporary.open("wb") as output:
                shutil.copyfileobj(response, output)
            if digest(temporary) != case["sha256"]:
                raise SystemExit(f"SHA-256 mismatch for {case['file']}")
            temporary.replace(destination)
            print(f"Verified {destination}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    fetch(parser.parse_args().cache)
