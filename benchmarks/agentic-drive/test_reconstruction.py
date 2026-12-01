#!/usr/bin/env python3
"""Exercise editor packet staging and reconstruction scoring through the benchmark CLI."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
RUNNER = ROOT / "scripts/agentic-benchmark"
SKILL = ROOT / "skills/quanta/SKILL.md"
BLACK = (0, 0, 0)
NEAR_BLACK = (3, 0, 0)
DETAIL = (0, 0, 4)


def write_image(path, pixels):
    image = Image.new("RGB", (len(pixels), 1))
    image.putdata(pixels)
    image.save(path, format="PNG")


class ReconstructionTests(unittest.TestCase):
    def setUp(self):
        temp = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(temp)
        self.stage = self.root / "staged"
        self.record = self.stage / "record" / "case-01"
        self.packet = self.stage / "editor" / "case-01"

    def runner(self, command, *args, stage=None):
        result = subprocess.run([sys.executable, RUNNER, command, stage or self.stage, *args],
                                check=True, capture_output=True, text=True)
        return result.stdout

    def stage_case(self, reference, regions=None):
        source = self.root / "source.png"
        write_image(source, [(120, 120, 120)] * len(reference))
        golden = self.root / "golden.png"
        write_image(golden, reference)
        (self.root / "reconstruction.md").write_text("Reconstruct the brief's tonal intent.\n")
        manifest = self.root / "suite.json"
        manifest.write_text(json.dumps({"version": 1, "cases": [{
            "id": "case-01",
            "source": source.name,
            "reference": golden.name,
            "reconstruction_notes": "reconstruction.md",
            "sha256": {golden.name: hashlib.sha256(golden.read_bytes()).hexdigest()},
            "black_point_regions": regions or {},
        }]}))
        self.runner("prepare", "--track", "reconstruction", "--binary", sys.executable,
                    "--editor", "test", "--arm", "test", "--suite", manifest)

    def score(self, candidate):
        # The lossless encoding gives exact boundary and channel values at the export path.
        write_image(self.record / "initial.jpg", candidate)
        result = json.loads(self.runner("reconstruct", "case-01"))
        self.assertEqual(result, json.loads((self.record / "reconstruction.json").read_text()))
        return result

    def test_paired_errors_with_equal_black_counts(self):
        self.stage_case([BLACK, DETAIL, BLACK, NEAR_BLACK, DETAIL, BLACK],
                        {"silhouette": [0, 0, 1, 1], "retained-detail": [1, 0, 2, 1]})
        self.assertEqual(set(path.name for path in self.packet.iterdir()), {
            "source.png", "brief.md", ".meter.json", "quanta", "instructions.md",
        })
        result = self.score([(4, 0, 0), BLACK, (0, 3, 0), BLACK, DETAIL, BLACK])
        self.assertAlmostEqual(result["mae_rgb8"], 14 / 18)
        metrics = result["black_point"]
        regions = metrics.pop("regions")
        self.assertEqual(metrics, {
            "near_black_threshold_rgb8": 3,
            "pixel_count": 6,
            "reference_black_pixels": 3,
            "candidate_black_pixels": 3,
            "reference_detail_pixels": 2,
            "missed_black_pixels": 1,
            "missed_black_fraction": 1 / 3,
            "lost_detail_pixels": 1,
            "lost_detail_fraction": 1 / 2,
        })
        self.assertEqual(regions["silhouette"]["bounds"], [0, 0, 1, 1])
        self.assertEqual(regions["silhouette"]["missed_black_fraction"], 1.0)
        self.assertIsNone(regions["silhouette"]["lost_detail_fraction"])
        self.assertEqual(regions["retained-detail"]["lost_detail_fraction"], 1.0)
        self.assertIsNone(regions["retained-detail"]["missed_black_fraction"])

    def test_matching_pixels(self):
        self.stage_case([BLACK, NEAR_BLACK, DETAIL])
        result = self.score([BLACK, NEAR_BLACK, DETAIL])
        self.assertEqual(result["mae_rgb8"], 0)
        self.assertEqual(result["black_point"]["missed_black_fraction"], 0)
        self.assertEqual(result["black_point"]["lost_detail_fraction"], 0)

    def test_size_mismatch(self):
        self.stage_case([BLACK, DETAIL])
        result = self.score([BLACK])
        self.assertEqual(result["output_size"], [1, 1])
        self.assertEqual(result["reference_size"], [2, 1])
        self.assertIsNone(result["mae_rgb8"])
        self.assertIsNone(result["black_point"])

    def test_methods_only_filters_intent_guidance(self):
        skill = SKILL.read_text()
        blocks = re.split(r"(?m)(?=^## )", skill)
        discovery = "## Discover photographic intents"
        self.assertIn(discovery, {block.splitlines()[0] for block in blocks})
        common_guidance = "".join(block for block in blocks if block.splitlines()[0] != discovery)
        for arm, options, expected in (
            ("full", [], skill),
            ("methods", ["--methods-only"], common_guidance),
        ):
            with self.subTest(arm=arm):
                stage = self.root / arm
                self.runner("prepare", "--binary", sys.executable, "--editor", "test", "--arm", arm,
                            "--case", "photo-01", "--skill", SKILL, *options, stage=stage)
                self.assertEqual((stage / "editor/photo-01/quanta-skill.md").read_text(), expected)

    def test_methods_only_filters_legacy_intent_headings(self):
        legacy = self.root / "legacy.md"
        intro = "# Develop a photograph with Quanta\n\n"
        common = "## Try an edit\nGeneral guidance.\n"
        legacy.write_text(intro + "".join(
            f"## {title}\nRecipe instructions.\n\n"
            for title in (
                "Warm the highlights", "Quiet green foliage",
                "Make a silhouette", "Remove a distraction",
            )
        ) + common)
        self.runner("prepare", "--binary", sys.executable, "--editor", "test", "--arm", "methods",
                    "--case", "photo-01", "--skill", legacy, "--methods-only")
        self.assertEqual((self.stage / "editor/photo-01/quanta-skill.md").read_text(), intro + common)


if __name__ == "__main__":
    unittest.main()
