#!/usr/bin/env python3
"""Tests of kernel_speed_long_term.py: `python3 -I scripts/ci/test_kernel_speed_long_term.py`."""

import datetime
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import kernel_speed_long_term as gate  # noqa: E402

G2 = "fillets/cov-fillet-g2-corner-beside-a-cylinder"


def nightly(first, count):
    """`count` nights' runs from the date `first`, with ids 1, 2, ... and commits aaa1, aaa2, ..."""
    start = datetime.date.fromisoformat(first)
    days = (start + datetime.timedelta(days=i) for i in range(count))
    return [{"id": i, "head_sha": f"aaa{i}", "created_at": f"{d}T07:50:00Z"} for i, d in enumerate(days, 1)]


def record(case, then, now, **more):
    return {"case": case, "base_seconds": then, "pr_seconds": now, "fails": [], "accepted": False, **more}


class Pick(unittest.TestCase):
    def test_a_week_is_due_on_sundays_and_a_month_on_the_first_of_them(self):
        due = {d: gate.due(datetime.date(2027, 1, d)) for d in range(1, 32)}
        self.assertEqual({d: s for d, s in due.items() if s}, {3: ["week", "month"], 10: ["week"], 17: ["week"], 24: ["week"], 31: ["week"]})
        # The 7th can be a first Sunday; the 8th can't.
        self.assertEqual(gate.due(datetime.date(2027, 2, 7)), ["week", "month"])
        self.assertEqual(gate.due(datetime.date(2027, 11, 14)), ["week"])

    def test_by_hand_the_asked_spans_are_due_on_any_day(self):
        friday = datetime.date(2027, 1, 1)
        self.assertEqual(gate.due(friday, "month week"), ["week", "month"])
        self.assertEqual(gate.due(friday, "month"), ["month"])
        with self.assertRaises(SystemExit):
            gate.due(friday, "year")

    def test_the_nearest_run_comes_first_and_none_from_another_week(self):
        runs = nightly("2026-12-01", 34)
        (week, ids), (month, old) = gate.pick(runs, datetime.date(2027, 1, 3))
        self.assertEqual((week, month), ("week", "month"))
        # 27 December is run 27, 6 December is run 6.
        self.assertEqual((ids[0], sorted(ids)), (27, list(range(24, 31))))
        self.assertEqual((old[0], sorted(old)), (6, list(range(3, 10))))
        self.assertEqual(gate.pick(runs[-5:], datetime.date(2027, 1, 3)), [("week", [30]), ("month", [])])

    def test_the_nights_between_are_those_after_the_older_build(self):
        runs = list(reversed(nightly("2026-12-27", 8)))
        self.assertEqual([r["id"] for r in gate.since(runs, 8, "aaa1")], [2, 3, 4, 5, 6, 7, 8])
        # A later run by hand isn't part of this one's span, and an unknown commit has no nights.
        self.assertEqual([r["id"] for r in gate.since(runs, 4, "aaa2")], [3, 4])
        self.assertEqual(gate.since(runs, 8, "bbb"), [])

    def test_bases_keep_the_spans_order_and_skip_empty_ones(self):
        self.assertEqual(list(gate.bases("month=b week=a").items()), [("week", "a"), ("month", "b")])
        self.assertEqual((gate.bases(""), gate.bases("week=")), ({}, {}))


class Jumps(unittest.TestCase):
    def nights(self, *pairs):
        return [(i, then, now) for i, (then, now) in enumerate(pairs, 1)]

    def test_a_recorded_step_under_two_times_is_found_on_its_night(self):
        """The times of a real case, 22 December to 1 January: 1.8 times slower on 27 December, which
        the nightly's 2x limit let pass."""
        times = [(9.20, 8.70), (9.24, 8.87), (9.54, 8.83), (8.45, 7.89), (7.97, 8.21), (7.88, 14.29)]
        times += [(15.24, 14.20), (15.68, 15.09), (14.68, 14.20), (14.71, 14.18), (14.87, 14.35)]
        self.assertEqual(gate.jumps(self.nights(*times)), [(6, 7.88, 14.29)])

    def test_a_disturbed_run_is_no_step(self):
        # One slow reading of the newer build, and one fast reading of the older.
        self.assertEqual(gate.jumps(self.nights((1.0, 1.0), (1.0, 1.9), (1.0, 1.0), (1.0, 1.1))), [])
        self.assertEqual(gate.jumps(self.nights((0.8, 0.8), (0.25, 0.5), (0.8, 0.8), (0.8, 0.8))), [])

    def test_a_slower_runner_is_no_step(self):
        # Every time doubles from the third night on, on both builds of each night.
        self.assertEqual(gate.jumps(self.nights((1.0, 1.0), (1.0, 1.0), (2.0, 2.0), (2.1, 2.0))), [])

    def test_two_steps_are_named_the_larger_first_and_small_ones_not_at_all(self):
        self.assertEqual(gate.jumps(self.nights((1.0, 1.0), (1.0, 1.4), (1.4, 1.4), (1.4, 2.6), (2.6, 2.6))), [(4, 1.4, 2.6), (2, 1.0, 1.4)])
        creeping = [(1.0 * 1.1**i, 1.0 * 1.1 ** (i + 1)) for i in range(7)]
        self.assertEqual(gate.jumps(self.nights(*creeping)), [])
        # 50 ms is a fast case's noise, however many times it is.
        self.assertEqual(gate.jumps(self.nights((0.01, 0.06), (0.06, 0.06))), [])
        self.assertEqual(gate.jumps([]), [])

    def test_a_step_taken_back_later_is_no_part_of_tonights(self):
        """The second night's step is gone on the third; only the fifth night's is still there. One
        fast reading that the next night does not find again takes nothing back."""
        times = [(1.0, 1.0), (1.0, 1.6), (1.6, 1.0), (1.0, 1.0), (1.0, 1.7), (1.7, 1.7), (1.7, 1.7)]
        self.assertEqual(gate.jumps(self.nights(*times)), [(5, 1.0, 1.7)])
        fast_once = [(1.0, 1.0), (1.0, 1.6), (1.6, 1.0), (1.6, 1.6), (1.6, 1.6), (1.6, 1.6)]
        self.assertEqual(gate.jumps(self.nights(*fast_once)), [(2, 1.0, 1.6)])
        # Taken back in part, the rest of the step is still in tonight's time.
        in_part = [(1.0, 1.0), (1.0, 2.0), (2.0, 1.5), (1.5, 1.5), (1.5, 1.5)]
        self.assertEqual(gate.jumps(self.nights(*in_part)), [(2, 1.0, 2.0)])


class Report(unittest.TestCase):
    def setUp(self):
        self.runs = nightly("2026-12-25", 8)
        self.nights = {i: {G2: record(G2, [7.9], [7.9])} for i in range(2, 9)}
        self.nights[3][G2] = record(G2, [7.88], [14.29])
        for i in range(4, 9):
            self.nights[i][G2] = record(G2, [14.3], [14.3])
        self.compared = {i: f"aaa{i - 1}" for i in range(2, 9)}
        self.slow = record(G2, [7.9, 7.8], [14.4, 14.35], fails=["slower: 14.35 s vs 7.80 s (1.8×) | why"])

    def report(self, results, base_of=None, subjects=None):
        calls = []

        def log(then, now):
            calls.append((then, now))
            return subjects or "Merge #34784: Fillet: a corner\nMerge #34784: again\n"

        text, found = gate.report(
            self.runs, 8, base_of or {"week": "aaa1"}, results, self.nights, self.compared, 1.5, "o/r", "https://run", subjects=log
        )
        return text, found, calls

    def test_a_slower_case_is_named_with_the_night_it_jumped_and_what_was_merged(self):
        accepted = record("a/accepted", [1.0], [3.0], fails=["slower"], accepted=True)
        fine = record("a/fine", [1.0], [1.4], warns=["slower: 1.4×"])
        text, found, calls = self.report({"week": {r["case"]: r for r in (self.slow, accepted, fine)}})
        self.assertEqual((found, calls), (1, [("aaa2", "aaa3")]))
        self.assertIn("### Against main of a week before, 25 December (aaa1)", text)
        self.assertIn(f"| `{G2}` | slower: 14.35 s vs 7.80 s (1.8×) / why | 14.35 s (7.80 s) | 27 December: 7.88 s to 14.29 s |", text)
        self.assertIn("27 December, where the kernel cases reach: 1 pull requests", text)
        self.assertEqual(text.count("https://github.com/o/r/pull/34784"), 1)
        self.assertIn("more than 1.5x and 0.25 s", text)
        self.assertNotIn("a/accepted", text)
        self.assertNotIn("a/fine", text)

    def test_nothing_slower_writes_no_issue(self):
        self.assertEqual(self.report({"week": {"a/fine": record("a/fine", [1.0], [1.0])}})[:2], ("", 0))
        self.assertEqual(self.report({})[:2], ("", 0))

    def test_both_spans_have_their_table_and_a_night_is_listed_once(self):
        text, found, calls = self.report({"week": {G2: self.slow}, "month": {G2: self.slow}}, {"week": "aaa2", "month": "aaa1"})
        self.assertEqual((found, len(calls)), (2, 1))
        self.assertLess(text.index("of a week before, 26 December"), text.index("of four weeks before, 25 December"))

    def test_a_span_without_results_is_not_said_to_have_run(self):
        text, found, _ = self.report({"week": {G2: self.slow}, "month": {}}, {"week": "aaa2", "month": "aaa1"})
        self.assertEqual(found, 1)
        self.assertIn("beside its build of a week before (aaa2), each pair", text)
        self.assertNotIn("four weeks before", text)

    def test_the_older_build_is_dated_by_its_first_night(self):
        """Main stood still from 25 to 27 December: the runs of these nights name one commit, and the
        list of runs gives the newest first."""
        self.runs[1]["head_sha"] = self.runs[2]["head_sha"] = "aaa1"
        self.runs.reverse()
        text, _, _ = self.report({"week": {G2: self.slow}})
        self.assertIn("### Against main of a week before, 25 December (aaa1)", text)

    def test_a_worse_mesh_or_a_case_no_night_recorded_has_no_night(self):
        mesh = record("a/mesh", [], [], fails=["mesh denser: 4006 triangles vs 1998"])
        text, found, calls = self.report({"week": {"a/mesh": mesh}})
        self.assertEqual((found, calls), (1, []))
        self.assertIn("| `a/mesh` | mesh denser: 4006 triangles vs 1998 |  | no single night", text)

    def test_a_night_without_results_is_passed_over(self):
        """The run of 29 December kept its build and no results: the next night was still compared with
        that build, so what was merged before it starts there and not a night earlier."""
        self.nights[3][G2] = record(G2, [7.9], [7.9])
        self.nights[4] = {}
        self.nights[5][G2] = record(G2, [7.88], [14.29])
        text, _, calls = self.report({"week": {G2: self.slow}})
        self.assertIn("29 December: 7.88 s to 14.29 s", text)
        self.assertEqual(calls, [("aaa4", "aaa5")])
        self.assertIn("compare/aaa4...aaa5", text)
        self.assertNotIn("can name too many", text)

    def test_a_night_that_kept_no_commit_says_that_its_list_can_be_too_long(self):
        self.nights[3][G2] = record(G2, [7.9], [7.9])
        self.nights[4] = {}
        self.nights[5][G2] = record(G2, [7.88], [14.29])
        self.compared[5] = None
        text, _, calls = self.report({"week": {G2: self.slow}})
        self.assertEqual(calls, [("aaa3", "aaa5")])
        self.assertIn("starts at the last night with results and can name too many", text)

    def test_a_long_list_gives_way_to_a_link_before_the_issue_grows_too_long(self):
        many = "".join(f"Merge #{n}: {'x' * 90}\n" for n in range(1, 900))
        text, _, _ = self.report({"week": {G2: self.slow}}, subjects=many)
        self.assertLess(len(text), 65_536)
        self.assertIn("[Everything merged before the night of 27 December](https://github.com/o/r/compare/aaa2...aaa3)", text)
        self.assertNotIn("can name too many", text)
        # A night that did not record its base says so beside the link too.
        self.compared[3] = None
        text, _, _ = self.report({"week": {G2: self.slow}}, subjects=many)
        self.assertIn("[Everything merged before the night of 27 December]", text)
        self.assertIn("can name too many", text)

    def test_a_table_of_hundreds_of_cases_ends_with_the_number_left_out(self):
        row = {f"fillets/a-case-with-a-long-name-of-its-own-{n:03}": record("", [1.0], [3.0], fails=["slower: 3.00 s vs 1.00 s (3.0×)"]) for n in range(400)}
        text, found, _ = self.report({"week": row, "month": row}, {"week": "aaa2", "month": "aaa1"})
        self.assertLess(len(text), 65_536)
        self.assertEqual(found, 800)
        # Each table shows its first cases and says how many it leaves out.
        for table in text.split("### Against main of ")[1:]:
            rows = table.count("| `fillets/")
            self.assertGreater(rows, 100)
            self.assertIn(f"\n| {400 - rows} more, in [the run](https://run)'s results |", table)


class Files(unittest.TestCase):
    def test_records_are_read_from_every_folder_and_a_cut_file_is_passed_over(self):
        with tempfile.TemporaryDirectory() as d:
            for name, text in (("a", json.dumps([record("a/1", [1.0], [2.0])])), ("b/c", json.dumps([record("b/2", [], [])])), ("cut", "[{")):
                os.makedirs(os.path.join(d, name))
                with open(os.path.join(d, name, "perf.json"), "w", encoding="utf-8") as f:
                    f.write(text)
            self.assertEqual(sorted(gate.read(d)), ["a/1", "b/2"])
            self.assertEqual(gate.read(os.path.join(d, "none")), {})

    def test_the_commit_a_night_was_compared_with_is_read_beside_its_results(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertIsNone(gate.compared_with(d))
            for name, text in (("kernel-speed-results-0", "\n"), ("kernel-speed-results-1", "ab" * 20 + "\n")):
                os.makedirs(os.path.join(d, name))
                with open(os.path.join(d, name, "BASE_SHA"), "w", encoding="utf-8") as f:
                    f.write(text)
            # A runner that could not read the commit wrote an empty line.
            self.assertEqual(gate.compared_with(d), "ab" * 20)

    def test_the_rigs_push_filter_is_read_whole(self):
        with open(os.path.join(HERE, "..", "..", gate.RIG), encoding="utf-8") as f:
            paths = gate.rig_paths(f.read())
        self.assertIn(":(glob)solidcore/**", paths)
        self.assertIn(":(glob)xtask/src/kernel_perf.rs", paths)
        self.assertTrue(all(p.startswith(":(glob)") and '"' not in p and " " not in p for p in paths), paths)


if __name__ == "__main__":
    unittest.main()
