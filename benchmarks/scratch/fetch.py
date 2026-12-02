"""Fetch only the originals listed in the frozen training and qualification splits."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import urllib.request

HERE = Path(__file__).resolve().parent


def fetch(root, record, asset):
    payload = record[asset]
    destination = root / record["corpus"] / payload["name"]
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.is_file():
        data = destination.read_bytes()
    else:
        with urllib.request.urlopen(urllib.request.Request(
            payload["download_url"], headers={"User-Agent": "Quanta photographic benchmark research"}
        ), timeout=90) as response:
            data = response.read()
    sha256 = hashlib.sha256(data).hexdigest()
    if sha256 != payload["sha256"]:
        raise ValueError(f"Dataset checksum mismatch for {destination}")
    if not destination.exists():
        temporary = destination.with_suffix(".part")
        temporary.write_bytes(data)
        temporary.replace(destination)
    return record["id"], asset, sha256


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cache", type=Path)
    parser.add_argument("--manifest", type=Path, default=HERE / "corpus.json")
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_text())
    jobs = [
        (args.cache, record, asset)
        for record in manifest["originals"]
        for asset in ("damaged", "restored", "labels", "clean")
        if asset in record
    ]
    with ThreadPoolExecutor(max_workers=6) as executor:
        for result in executor.map(lambda job: fetch(*job), jobs):
            print(*result)


if __name__ == "__main__":
    main()
