import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from run_opus_component_audit import classify
from run_opus_optical_pair_audit import compare, parse_report, read_pairs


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

    def inputs(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        binary = directory / "unused-binary"
        binary.touch()
        pair = ["shell-00", "other-1000"]
        (directory / "private-other-pairs.json").write_text(json.dumps([pair]))
        for bits in (32, 64):
            for label in pair:
                (directory / f"{label}.world{bits}").write_bytes(label.encode())
        receipt = directory / "receipt.json"
        return directory, binary, pair, receipt

    def test_native_reads_snapshots_not_reopened_sources(self):
        directory, binary, pair, receipt = self.inputs()
        paths = []

        def contact(args, **_):
            bits = int(args[1][-2:])
            for path, label in zip(args[-2:], pair):
                self.assertNotEqual(path.parent, directory)
                self.assertEqual(path.parent.stat().st_mode & 0o777, 0o700)
                original = directory / path.name
                original.write_bytes(b"replacement just before native read")
                self.assertEqual(path.read_bytes(), label.encode())
                original.write_bytes(label.encode())
                paths.append(path)
            return subprocess.CompletedProcess(args, 0, stdout=f"pair\tf{bits}\t2\t4\t18\t5\tNone\n")

        with patch("run_opus_optical_pair_audit.subprocess.run", side_effect=contact):
            summary, details = compare(binary, directory)
        self.assertEqual(summary["no_surface_contact_both"], 1)
        self.assertTrue(all(not path.exists() for path in paths))
        self.assertEqual(details[0]["diagnostics"][0]["subject_sha256"], hashlib.sha256(pair[1].encode()).hexdigest())
        receipt.write_text(json.dumps(details))

        def component(args, **_):
            path = args[-1]
            if args[1] == "--certify-shell":
                self.assertEqual(path.read_bytes(), pair[0].encode())
                return subprocess.CompletedProcess(args, 0, stdout="certified\n")
            original = directory / path.name
            original.write_bytes(b"component replacement just before native read")
            self.assertEqual(path.read_bytes(), pair[1].encode())
            original.write_bytes(pair[1].encode())
            bits = int(path.name[-2:])
            return subprocess.CompletedProcess(args, 0, stdout=f"f{bits}\t1\t0\t0\t6\n")

        with patch("run_opus_component_audit.subprocess.run", side_effect=component):
            self.assertEqual(classify(binary, directory, receipt, set())[0]["outside_both"], 1)
        # No executable is needed here: a mismatched pinned mesh must refuse before any launch.
        (directory / f"{pair[1]}.world64").write_bytes(b"wrong mesh")
        for flags in ([], ["-O"]):
            with self.subTest(flags=flags):
                output = directory / "bad-output.json"
                result = subprocess.run([sys.executable, *flags, str(Path(__file__).with_name(
                    "run_opus_component_audit.py")), str(binary), str(directory), str(receipt), str(output)],
                    capture_output=True, text=True)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("audit refused", result.stderr)
                self.assertFalse(output.exists())
