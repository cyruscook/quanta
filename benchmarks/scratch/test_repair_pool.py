import unittest

import numpy as np

from repair_pool import proposal_coverage, rectangles


class PoolProposalReplay(unittest.TestCase):
    def test_runs_cross_rows_and_only_selected_proposals_apply(self):
        selected = {
            "id": 3,
            "rect": [1, 2, 4, 3],
            "coverage": {"layout": "row-major", "inside_runs": [[2, 4], [10, 2]]},
        }
        other = {"id": 4, "rect": [0, 0, 1, 1], "coverage": {"layout": "row-major", "inside_runs": [[0, 1]]}}
        coverage = proposal_coverage([selected, other], [3], (8, 7))
        self.assertEqual(list(rectangles(coverage)), [(3, 2, 2, 1), (1, 3, 2, 1), (3, 4, 2, 1)])

    def test_repeated_rows_share_one_rectangle(self):
        coverage = np.zeros((4, 5), dtype=bool)
        coverage[1:4, 1:3] = True
        self.assertEqual(list(rectangles(coverage)), [(1, 1, 2, 3)])

    def test_invalid_runs_and_unknown_acceptance_fail(self):
        invalid = {
            "id": 1,
            "rect": [1, 2, 4, 3],
            "coverage": {"layout": "row-major", "inside_runs": [[2, 100]]},
        }
        for accepted in ([1], [2], [1, 1]):
            with self.subTest(accepted=accepted):
                with self.assertRaises(ValueError):
                    proposal_coverage([invalid], accepted, (8, 7))


if __name__ == "__main__":
    unittest.main()
