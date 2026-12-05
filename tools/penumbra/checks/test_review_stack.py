import copy
import unittest

from check_review_stack import audit, unique_record


def row(number, base, head, digit):
    return (f"| [#{number}](https://github.com/tangency-labs/solidcraft/pull/{number}) "
            f"| `{base}` → `{head}` | `{digit * 10}` | 1 | Review |")


def capture(number, base, head, digit):
    return dict(number=number, baseRefName=base, headRefName="penumbra/review/" + head,
                headRefOid=digit * 40, isDraft=True, state="OPEN", mergeStateStatus="UNKNOWN")


class StackTest(unittest.TestCase):
    def setUp(self):
        self.rows = [row(3, "main", "core", "a"), row(2, "core", "optics", "b"),
                     row(1, "core", "animation", "c")]
        self.entries = {3: capture(3, "main", "core", "a"),
                        2: capture(2, "penumbra/review/core", "optics", "b"),
                        1: capture(1, "penumbra/review/core", "animation", "c")}

    def check(self, rows=None, entries=None):
        return audit("\n".join(self.rows if rows is None else rows),
                     self.entries if entries is None else entries)

    def test_independent_lanes_with_unknown_merge_state_are_not_green_ci(self):
        result = self.check()
        self.assertEqual(result["draft_heads_verified"], 3)
        self.assertFalse(result["ci_verified"])
        self.assertFalse(result["enqueue_authorized"])

    def test_missing_extra_unordered_or_swapped_parent(self):
        for rows in (self.rows[:-1], list(reversed(self.rows)), self.rows + self.rows,
                     self.rows[:2] + [row(1, "optics", "animation", "c")]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                self.check(rows=rows)

    def test_wrong_document_link_not_silently_ignored(self):
        self.rows[0] = self.rows[0].replace("pull/3", "pull/4")
        with self.assertRaises(ValueError):
            self.check()

    def test_stale_ref_wrong_id_merged_and_non_draft_rejected(self):
        for change in (dict(headRefOid="d" * 40), dict(headRefOid="a" * 10),
                       dict(number=True), dict(state="MERGED"), dict(isDraft=1),
                       dict(headRefName="optics"), dict(mergeStateStatus=None)):
            entries = copy.deepcopy(self.entries)
            entries[2].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.check(entries=entries)

    def test_duplicate_json_key(self):
        with self.assertRaises(ValueError):
            unique_record([("isDraft", False), ("isDraft", True)])
