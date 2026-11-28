#!/usr/bin/env python3
"""Replay the archived beach edit with an installed Quanta CLI. Requires Pillow."""
import argparse
from hashlib import file_digest
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from PIL import Image, ImageChops, ImageStat

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parent / "agentic-drive/cases/photo-01/photo-01-source.jpg"
EXPECTED_PNG = "e1b34407096fb7586a2c70cae89c5786630771551dfba1b1875f5c214f27d525"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    binary, output = args.binary.resolve(), args.output.resolve()
    with tempfile.TemporaryDirectory() as directory:
        document = Path(directory) / "beach.quanta"
        document.mkdir()
        shutil.copy(HERE / "manifest.json", document)
        def call(command, **fields):
            request = json.dumps(dict(document=str(document), **fields))
            result = subprocess.run([binary, command, "--json", "-"], input=request,
                                    text=True, capture_output=True, check=True)
            return json.loads(result.stdout)
        opened = call("open", source=str(SOURCE), relink=True)
        call("export", revision=opened["head"], destination=str(output), format="png")
    with output.open("rb") as stream:
        digest = file_digest(stream, "sha256").hexdigest()
    with Image.open(output) as image, Image.open(HERE / "reference.jpg") as reference:
        if image.size != reference.size:
            raise ValueError(f"Unexpected replay dimensions {image.size}, expected {reference.size}")
        diff = ImageChops.difference(image.convert("RGB"), reference.convert("RGB"))
        mae = sum(ImageStat.Stat(diff).mean) / 3
    print(json.dumps(dict(revision=opened["head"], sha256=digest, rgb_mae_8bit=round(mae, 3))))
    if digest != EXPECTED_PNG:
        raise SystemExit("Archived PNG digest differs")


if __name__ == "__main__":
    main()
