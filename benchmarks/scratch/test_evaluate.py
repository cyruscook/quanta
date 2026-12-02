import unittest

import numpy as np

from evaluate import annotation_regions, brush_marks, components, measure


class ScratchEvaluation(unittest.TestCase):
    def test_single_candidate_does_not_claim_two_labels(self):
        mark = {"id": "one", "radius": 1, "points": [(4, 4), (7, 4)]}
        refs = brush_marks([mark, {**mark, "id": "two"}], (12, 10))
        candidate = np.zeros((12, 10), dtype=bool)
        candidate[refs[0].slices] = refs[0].coverage
        result = measure(*components(candidate), refs)
        self.assertEqual(result["matched"], 1)
        self.assertEqual(result["false_proposals"], 0)
        self.assertEqual(result["estimated_add_regions"], 1)
        self.assertEqual(result["missed_trace_ends"], 0)

    def test_missing_proposals_leave_both_ends_uncovered(self):
        mark = {"id": "line", "radius": 1, "points": [(1, 1), (4, 8)]}
        refs = brush_marks([mark], (10, 10))
        result = measure(*components(np.zeros((10, 10), dtype=bool)), refs)
        self.assertEqual(result["matched"], 0)
        self.assertEqual(result["missed_trace_ends"], 2)

    def test_tiny_noise_does_not_count_as_proposal(self):
        candidate = np.eye(4, dtype=bool)
        labels, areas = components(candidate)
        self.assertEqual(len(areas), 1)
        self.assertTrue((labels == 0).all())

    def test_annotations_map_from_recorded_grid(self):
        annotation = {
            "4": {
                "points": [{"x": x, "y": y} for x, y in ((2, 4), (4, 4), (4, 6), (2, 6))],
                "label": {"name": "Dust"},
            }
        }
        region, = annotation_regions(annotation, (10, 20), (30, 15))
        self.assertEqual((region.x, region.y), (3, 6))
        self.assertEqual(region.coverage.shape, (4, 4))


if __name__ == "__main__":
    unittest.main()
