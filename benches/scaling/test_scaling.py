import unittest

from scaling import measure, summarize


class Scaling(unittest.TestCase):
    def test_row_of_rectangular_holes(self):
        row = measure("holes", 100, 1)
        self.assertEqual(row["status"], "ok", row)
        self.assertEqual((row["vertices"], row["reflex"], row["holes"]), (100, 96, 24))
        self.assertEqual(row["segments"] + 1, row["nodes"] + 24)
        self.assertGreaterEqual(row["flips"], 0)
        for field in ("input_ns", "skeleton_ns", "total_ns", "rss_kib"):
            self.assertGreater(row[field], 0)

    def test_only_successes_contribute_to_normalized_costs(self):
        case = dict(family="comb", target=10, vertices=8, input_ns=24,
                    skeleton_ns=48, total_ns=72, rss_kib=2, status="ok")
        failed = dict(case, total_ns=999, status="error")
        timeout = dict(family="star", target=10, status="timeout")
        self.assertEqual(list(summarize([case, failed, timeout])), [
            ("comb", 10, 1, 2, 1, 2, 3, 256),
            ("star", 10, 0, 1, None, None, None, None),
        ])
