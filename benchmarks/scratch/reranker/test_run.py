import unittest

import numpy as np

from run import FEATURES, extract, retained_components, threshold_on_development


class PrecisionPolicy(unittest.TestCase):
    def test_threshold_obeys_the_worst_development_original(self):
        reliable = (np.array([0.96]), np.array([True]), 1, 1_000_000)
        crowded = (
            np.repeat(0.88, 11),
            np.array([True] + [False] * 10),
            1,
            500_000,
        )
        threshold, _, viable = threshold_on_development([reliable, crowded])
        self.assertTrue(viable)
        self.assertEqual(threshold, 0.95)

    def test_retained_components_keep_the_original_coverage(self):
        labels = np.array([[0, 0, 1, 1], [2, 2, 1, 0], [2, 0, 0, 3]], dtype=np.int32)
        area = np.array([0, 3, 3, 1])
        remapped, counts = retained_components(labels, area, np.array([0.6, 0.9, 0.8]), 0.75)
        np.testing.assert_array_equal(remapped, np.array([[0, 0, 0, 0], [1, 1, 0, 0], [1, 0, 0, 2]]))
        np.testing.assert_array_equal(counts, [0, 3, 1])

    def test_no_base_proposals_uses_the_frozen_feature_layout(self):
        frame = np.zeros((4, 5, 3), dtype=np.uint8)
        confidence = np.zeros(frame.shape[:2], dtype=np.float32)
        labels, sizes, features = extract(frame, confidence)
        self.assertFalse(labels.any())
        self.assertEqual(sizes.tolist(), [0])
        self.assertEqual(features.shape, (0, len(FEATURES)))


if __name__ == "__main__":
    unittest.main()
