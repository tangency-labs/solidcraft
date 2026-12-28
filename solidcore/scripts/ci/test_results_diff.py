"""results_diff.py: refusals, moves and what a PR body declares (result files are synthetic)."""
import json
import os
import tempfile
import unittest

import results_diff as r


def write(d, unit, rows):
    with open(os.path.join(d, f"{unit}.jsonl"), "w", encoding="utf-8") as f:
        f.write(json.dumps({"unit": unit, "format": 2}) + "\n")
        for name, row in sorted(rows.items()):
            f.write(json.dumps({"case": name, "input_hash": "0", **row}) + "\n")


BUILT = {"values": {"volume": [1.0]}, "ints": {"status": [0]}}


class ResultsDiff(unittest.TestCase):
    def dirs(self, base, head):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        b, h = os.path.join(t.name, "b"), os.path.join(t.name, "h")
        os.mkdir(b)
        os.mkdir(h)
        write(b, "u.x", base)
        write(h, "u.x", head)
        return b, h

    def test_unchanged_passes_everywhere(self):
        b, h = self.dirs({"a": BUILT}, {"a": BUILT})
        self.assertEqual(r.run(b, h, "")[0], False)
        self.assertEqual(r.run(b, h, None)[0], False)

    def test_an_error_where_main_built_is_a_new_refusal(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"error": "nl_error"}})
        self.assertEqual(r.compare(b, h).new_refusals, ["u.x/a"])
        self.assertTrue(r.run(b, h, "Results change: yes")[0], "a refusal needs its own line")
        self.assertFalse(r.run(b, h, "Results change: yes\nNew refusal: u.x/a: proved invalid\n")[0])

    def test_a_status_array_turning_non_zero_is_a_refusal(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"values": {"volume": [1.0]}, "ints": {"status": [-1]}}})
        self.assertEqual(r.compare(b, h).new_refusals, ["u.x/a"])

    def test_a_status_followed_by_counts_reads_only_the_status(self):
        self.assertFalse(r.refused({"ints": {"api_status_vertex_edge_face_counts": [0, 24, 48, 26]}}))
        self.assertTrue(r.refused({"ints": {"api_status_vertex_edge_face_counts": [1001, 0, 0, 0]}}))
        self.assertTrue(r.refused({"ints": {"mass_status": [3]}}))
        self.assertFalse(r.refused({"ints": {"edgeuse.0.ids_statuses": [4, 0]}}), "sub-item statuses")

    def test_a_record_that_turns_into_an_error_is_a_refusal(self):
        def rec(v):
            return {"values": {"rec": v}}
        def long(top):
            return rec({"n": 30, "m": [1.0, 1.0, 1.0, 1.0, 0.0, top]})
        b, h = self.dirs(
            {"a": rec([1.0, 2.0]), "b": long(7.0), "c": long(1001.0), "d": rec([-2.0]), "e": rec([3.0, -2.0])},
            {"a": rec([-2.0]), "b": long(1001.0), "c": rec([1001.0, 1.0]), "d": rec([4.0]), "e": rec([3.0, -2.5])},
        )
        rep = r.compare(b, h)
        self.assertEqual(rep.new_refusals, ["u.x/a", "u.x/b"])
        self.assertEqual(rep.fixed, ["u.x/d"])
        self.assertEqual(rep.moved, ["u.x/c", "u.x/e"], "an error before and after is only a move")

    def test_a_long_status_array_kept_as_measures(self):
        self.assertTrue(r.refused({"values": {"status": {"n": 40, "m": [-3.0, 3.0, 0, 0, -1, 0]}}}))
        self.assertFalse(r.refused({"values": {"status": {"n": 40, "m": [0.0, 0.0, 0, 0, 0, 0]}}}))
        self.assertTrue(r.refused({"ints": {"status": {"n": 40, "sum": 2, "moment": 1}}}))

    def test_a_refusal_that_now_builds_is_fixed_never_failed(self):
        b, h = self.dirs({"a": {"error": "nl_error"}}, {"a": BUILT})
        self.assertEqual(r.compare(b, h).fixed, ["u.x/a"])
        self.assertFalse(r.run(b, h, "")[0])

    def test_a_moved_value_fails_a_pr_that_does_not_declare_it(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"values": {"volume": [2.0]}, "ints": {"status": [0]}}})
        self.assertTrue(r.run(b, h, "Speed-up only.")[0])
        self.assertFalse(r.run(b, h, "results change: Yes, the rim is now tangent")[0])
        self.assertFalse(r.run(b, h, None)[0], "outside a PR it is reported, not failed")

    def test_added_and_removed_cases_are_moves(self):
        b, h = self.dirs({"a": BUILT}, {"b": BUILT})
        rep = r.compare(b, h)
        self.assertEqual((rep.added, rep.removed), (["u.x/b"], ["u.x/a"]))
        self.assertTrue(r.run(b, h, "")[0])

    def test_input_hash_alone_is_not_a_move(self):
        b, h = self.dirs({"a": BUILT}, {"a": BUILT})
        with open(os.path.join(h, "u.x.jsonl"), encoding="utf-8") as f:
            text = f.read().replace('"input_hash": "0"', '"input_hash": "1"')
        with open(os.path.join(h, "u.x.jsonl"), "w", encoding="utf-8") as f:
            f.write(text)
        self.assertFalse(r.run(b, h, "")[0])

    def test_a_body_that_turns_unsound_fails_even_when_declared(self):
        sound = {**BUILT, "soundness": {"bodies": 1, "unsound": 0}}
        broken = {**BUILT, "soundness": {"bodies": 1, "unsound": 1, "first": "sound=false"}}
        b, h = self.dirs({"a": sound}, {"a": broken})
        self.assertEqual(r.compare(b, h).new_unsound, ["u.x/a"])
        self.assertTrue(r.run(b, h, "Results change: yes")[0])
        self.assertTrue(r.run(b, h, None)[0], "a truth fails in the queue as well")

    def test_a_refusal_that_now_builds_an_unsound_body_fails(self):
        broken = {**BUILT, "soundness": {"bodies": 1, "unsound": 1}}
        b, h = self.dirs({"a": {"error": "status_1001"}}, {"a": broken})
        rep = r.compare(b, h)
        self.assertEqual((rep.new_unsound, rep.fixed), (["u.x/a"], ["u.x/a"]))
        self.assertTrue(r.run(b, h, "Results change: yes")[0])

    def test_soundness_alone_is_not_a_move_and_unknown_base_is_not_judged(self):
        b, h = self.dirs({"a": BUILT}, {"a": {**BUILT, "soundness": {"bodies": 1, "unsound": 1}}})
        rep = r.compare(b, h)
        self.assertEqual((rep.moved, rep.new_unsound), ([], []))
        self.assertFalse(r.run(b, h, "")[0])

    def test_nightly_a_declared_move_is_expected_and_listed(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"values": {"volume": [2.0]}, "ints": {"status": [0]}}})
        prs = [
            {"number": 1, "title": "speed", "url": "u1", "body": "Faster."},
            {"number": 2, "title": "fillet", "url": "u2", "body": "Results change: yes, `u.x/a`\n"},
        ]
        failed, text = r.issue_text(b, h, prs)
        self.assertFalse(failed)
        self.assertIn("u.x/a: values.volume: [1.0] -> [2.0]", text)
        self.assertIn("[2](u2) `fillet`: declares `Results change: yes`", text)
        self.assertIn("[1](u1) `speed`: declares no results change", text)

    def test_nightly_a_note_covers_its_own_family_only(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"values": {"volume": [2.0]}, "ints": {"status": [0]}}})
        other = {"number": 1, "title": "t", "url": "u", "body": "Results change: yes"}
        failed, text = r.issue_text(b, h, [other])
        self.assertTrue(failed, "somebody else's line covers nothing it does not name")
        self.assertIn("moved and declared by no pull request: 1\n  u.x/a", text)
        note = {**other, "files": ["crates/kernel/src/result_versions/pending/blend-foot.txt"]}
        self.assertTrue(r.covers(note, "blend.fillet_corner_p3/gen0001"))
        self.assertFalse(r.covers(note, "boolean.x/gen0001"))
        self.assertFalse(r.covers(note, "intersect.x/gen0001"))

    def test_nightly_a_long_list_still_fits_in_a_comment(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"error": "nl_error"}})
        prs = [{"number": n, "title": "t" * 200, "url": "https://github.com/o/r/pull/1", "body": ""} for n in range(400)]
        failed, text = r.issue_text(b, h, prs)
        self.assertTrue(failed)
        self.assertLess(len(text), 56_000)
        self.assertIn("u.x/a", text)
        self.assertIn("Cut here", text)
        self.assertNotIn("//github.com/", text, "no back-reference on every pull request")

    def test_a_body_names_a_unit_or_case_only_with_its_line(self):
        def says(body):
            return r.covers({"body": body}, "intersect.drop_p1/gen0011")
        self.assertTrue(says("Results change: yes, intersect.drop_p1/gen0011."))
        self.assertTrue(says("**Results change:** only `intersect.drop_p1`\n"))
        self.assertTrue(says("Saved results change: `intersect.drop_p1`"))
        self.assertFalse(says("Results change: yes\n\nOne case moves, `trim0312` of `intersect.drop_p1`"),
                         "one named case does not cover its unit")
        self.assertFalse(says("Results change: yes, `intersect.drop_p1/gen0012`"))
        self.assertFalse(says("Results change: yes, `gen0011` of another unit"))
        self.assertFalse(says("Results change: yes, `intersect.drop_p12`"))
        self.assertFalse(says("Results change: no. I ran intersect.drop_p1/gen0011"))
        self.assertTrue(r.covers({"body": "Results change: yes. Moved: `sweep5-letter_g-e1-r1.0`"},
                                 "blend.x/sweep5-letter_g-e1-r1.0"))

    def test_nightly_an_undeclared_move_fails_and_nothing_moved_writes_no_issue(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"values": {"volume": [2.0]}, "ints": {"status": [0]}}})
        failed, text = r.issue_text(b, h, [])
        self.assertTrue(failed)
        self.assertIn("every move is unexpected", text)
        b, h = self.dirs({"a": BUILT}, {"a": BUILT})
        self.assertEqual(r.issue_text(b, h, []), (False, None))

    def test_nightly_a_new_refusal_needs_its_own_line_in_some_pr(self):
        b, h = self.dirs({"a": BUILT}, {"a": {"error": "nl_error"}})
        yes = {"number": 3, "title": "t", "url": "u", "body": "Results change: yes"}
        self.assertTrue(r.issue_text(b, h, [yes])[0])
        named = {**yes, "body": "Results change: yes\nNew refusal: u.x/a: proved invalid\n"}
        self.assertFalse(r.issue_text(b, h, [yes, named])[0])

    def test_prune_known_drops_only_listed_cases(self):
        b, h = self.dirs({"a": BUILT, "b": BUILT}, {"a": BUILT, "b": BUILT})
        with open(os.path.join(h, "known_failing.json"), "w", encoding="utf-8") as f:
            json.dump({"u.x": {"b": "#1: wrong"}}, f)
        self.assertEqual(r.prune_known(h), 1)
        self.assertEqual(sorted(r.load(os.path.join(h, "u.x.jsonl"))), ["a"])


if __name__ == "__main__":
    unittest.main()
