import json
from pathlib import Path
import tempfile
import unittest

from run_opus_optical_pair_audit import parse_report, read_pairs


class PairAuditTests(unittest.TestCase):
    def test_native_transverse_classified_separately_from_coplanar_area(self):
        actual = parse_report("pair\tf64\t2\t4\t18\t5\tSome([0, 3])\n"
                              "contact_classes\t1\t2\t0\t0\n"
                              "support_plane_matches\t0\n", 64, True)
        self.assertEqual(actual["classes"]["transverse"], 1)
        self.assertEqual(actual["classes"]["coplanar_area"], 2)

    def test_no_contact_witness(self):
        self.assertFalse(parse_report("pair\tf32\t2\t4\t18\t5\tNone\n", 32)["indices_found"])

    def test_wrong_report_or_out_of_range_witness_refused(self):
        for body in ("pair\tf32\t2\t4\t18\t5\tSome([2, 0])",
                     "pair\tf64\t2\t4\t18\t5\tSome([0, 0])",
                     "pair\tf32\t2\t4\t1\t9\tNone",
                     "pair\tf32\t2\t4\t18\t5\tSome([])"):
            with self.subTest(body=body), self.assertRaises(ValueError):
                parse_report(body, 32)

    def test_conflicting_native_classifier_refused(self):
        for counts in ("1\t0\t0\t0", "0\t0\t-1\t0", "99\t0\t0\t0"):
            with self.subTest(counts=counts), self.assertRaises(ValueError):
                parse_report(f"pair\tf32\t2\t4\t18\t5\tNone\n"
                             f"contact_classes\t{counts}\nsupport_plane_matches\t0\n", 32, True)

    def test_manifest_requires_order_and_unique_staged_labels(self):
        d = Path(self.enterContext(tempfile.TemporaryDirectory()))
        p = d / "private-other-pairs.json"
        pair = ["shell-00", "other-000"]
        p.write_text(json.dumps([pair]))
        self.assertEqual(read_pairs(d), [tuple(pair)])
        for rows in ([pair, pair], [pair[::-1]], [["shell-0a","other-000"]], []):
            p.write_text(json.dumps(rows))
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                read_pairs(d)
