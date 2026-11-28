#!/usr/bin/env python3
"""Reopen a retained edit on its original source and verify the exported JPEG."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
CASES = HERE.parents[1] / "cases"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("case", choices=[f"photo-{n:02d}" for n in range(1, 6)])
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    source = CASES / args.case / f"{args.case}-source.jpg"
    recorded = json.loads((HERE / "revised.json").read_text())[args.case]
    with tempfile.TemporaryDirectory() as temp:
        doc = Path(temp) / "edit.quanta"
        shutil.copytree(HERE / "documents" / args.case, doc)
        def call(command, **fields):
            request = json.dumps({"document": str(doc), **fields})
            result = subprocess.run([binary, command, "--json", "-"], input=request,
                                    capture_output=True, text=True)
            if result.returncode:
                raise SystemExit(result.stdout or result.stderr)
            return json.loads(result.stdout)
        opened = call("open", source=str(source), relink=True)
        if opened["head"] != recorded["head"]:
            raise SystemExit("Saved revision differs from the recorded revision")
        receipt = call("export", revision=opened["head"], destination=str(args.destination.resolve()),
                       format="jpeg", jpeg_quality=95)
    with args.destination.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != recorded["sha256"] or actual != receipt["digest"]:
        raise SystemExit(f"Export digest differs: {actual}")
    print(json.dumps({"case": args.case, "head": opened["head"], "sha256": actual}))


if __name__ == "__main__":
    main()
