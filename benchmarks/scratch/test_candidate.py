import hashlib
import json
from pathlib import Path
import unittest

import numpy as np

from evaluate import load_session


class FrozenScratchGraph(unittest.TestCase):
    def test_frozen_graph_matches_cpu_reference(self):
        directory = Path(__file__).resolve().parent / "candidate"
        inventory = json.loads((directory / "inventory.json").read_text())
        expected = inventory["reference"]
        for asset in (inventory["graph"], expected["input"], expected["output"]):
            data = (directory / asset["file"]).read_bytes()
            self.assertEqual(len(data), asset["bytes"], asset["file"])
            self.assertEqual(hashlib.sha256(data).hexdigest(), asset["sha256"], asset["file"])
        graph = directory / inventory["graph"]["file"]
        rgb = np.fromfile(directory / expected["input"]["file"], dtype="<f4").reshape(1, 3, 128, 128)
        wanted = np.fromfile(directory / expected["output"]["file"], dtype="<f4").reshape(1, 1, 128, 128)
        actual, = load_session(graph).run(["confidence"], {"srgb": rgb})
        np.testing.assert_allclose(actual, wanted, rtol=expected["rtol"], atol=expected["atol"])


if __name__ == "__main__":
    unittest.main()
