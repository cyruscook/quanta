"""CLI helpers shared by the retouch benchmark runners."""

import json
import subprocess
from pathlib import Path


def node(id_, kind, *, mask=None, version=1, **params):
    definition = dict(id=id_, type=kind, version=version, params=params)
    if mask is not None:
        definition["mask"] = mask
    return dict(action="insert", node=definition)


class Project:
    def __init__(self, binary, directory, source):
        self.binary = Path(binary).resolve(strict=True)
        self.directory = directory
        directory.mkdir()
        self.document = directory / "edit.quanta"
        self.head = self.call("open", source=str(source.resolve()))["head"]

    def call(self, command, **fields):
        body = json.dumps(dict(document=str(self.document), **fields))
        result = subprocess.run(
            [self.binary, command, "--json", "-"], input=body, text=True, capture_output=True,
        )
        if result.returncode:
            raise RuntimeError(f"{command}: {result.stdout or result.stderr}")
        return json.loads(result.stdout)

    def apply(self, revision, edits):
        return self.call("apply", base_revision=revision, edits=edits)["revision"]["id"]

    def render(self, revision, **fields):
        return self.call("render", revision=revision, **fields)

    def mask(self, frame, **geometry):
        return self.call("mask", frame=frame, geometry=geometry)["mask"]["id"]

    def export(self, revision, name, format="png", **fields):
        destination = self.directory / f"{name}.{format}"
        return self.call("export", revision=revision, destination=str(destination), format=format, **fields)

    def save(self, revision):
        self.call("save", revision=revision, expected_head=self.head)


def union(project, frame, masks):
    masks = list(masks)
    while len(masks) > 1:
        paired = [
            project.mask(frame, type="combine", operation="union", left=left, right=right)
            for left, right in zip(masks[::2], masks[1::2])
        ]
        masks = paired + (masks[-1:] if len(masks) % 2 else [])
    return masks[0]
