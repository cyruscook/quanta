#!/usr/bin/env python3
"""Generate checksum-described 24 and 48 MP JPEG load fixtures from benchmark photo 03."""

import argparse
from pathlib import Path

from PIL import Image, ImageOps, __version__, features

from workloads import AGENTIC, digest, verify_sources


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    args.destination.mkdir(parents=True, exist_ok=True)
    source, expected = verify_sources(None, None)["photo-03"]
    if digest(source) != expected:
        raise ValueError(f"{source.name} does not match {AGENTIC / 'manifest.json'}")
    rows = []
    with Image.open(source) as photo:
        photo = ImageOps.exif_transpose(photo).convert("RGB")
        for name, size in (("jpeg-24mp.jpg", (6000, 4000)), ("jpeg-48mp.jpg", (8000, 6000))):
            image = ImageOps.fit(photo, size, Image.Resampling.LANCZOS)
            path = args.destination / name
            image.save(path, format="JPEG", quality=90, subsampling=0, optimize=False)
            rows.append(f"{digest(path)}  {name}")
    (args.destination / "sha256sums").write_text("\n".join(rows) + "\n")
    print(f"Pillow {__version__}, JPEG {features.version_codec('jpg')}, source {expected}")
    print(*rows, sep="\n")


if __name__ == "__main__":
    main()
