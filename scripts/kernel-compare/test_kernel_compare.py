#!/usr/bin/env python3
"""python3 -I scripts/kernel-compare/test_kernel_compare.py: the grading, and formulas worked out a second way."""
import json
import math
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import compare  # noqa: E402
import parts  # noqa: E402


def graded(*bad, status="fail"):
    return {"status": status, "checks": [{"check": c, "got": 1, "want": 2, "ok": False} for c in bad]}


class Grading(unittest.TestCase):
    def test_another_count_of_faces_is_right(self):
        self.assertEqual(compare.verdict(graded("faces", "edges", "surface_types"))[0], compare.RIGHT)

    def test_a_volume_that_is_off_is_wrong(self):
        self.assertEqual(compare.verdict(graded("faces", "volume_mm3"))[0], compare.WRONG)

    def test_a_message_is_a_refusal_and_a_panic_a_crash(self):
        self.assertEqual(compare.verdict({"status": "fail", "error": "Fillet1: too large"})[0], compare.REFUSED)
        self.assertEqual(compare.verdict({"status": "crash", "error": "panicked"})[0], compare.CRASHED)

    def test_a_shape_that_only_fails_another_check_is_counted_apart(self):
        self.assertEqual(compare.verdict(graded("continuity_order"))[0], compare.OTHER)
        self.assertEqual(compare.verdict(graded("continuity_order", "bbox.min"))[0], compare.WRONG)
        self.assertEqual(compare.verdict(graded("scx_check"))[0], compare.WRONG)
        undecided = {"check": "scx_check", "got": "check: 0 defect(s) [], 2 undecided [..]", "want": "ok", "ok": False}
        self.assertEqual(compare.verdict({"status": "fail", "checks": [undecided]})[0], compare.UNDECIDED)

    def test_an_expected_refusal_may_be_worded_differently(self):
        self.assertEqual(compare.verdict({"status": "fail", "error": 'refused, but not because "x": y'})[0], compare.RIGHT)
        self.assertEqual(compare.verdict({"status": "fail", "error": "succeeded where the case expects a refusal"})[0], compare.BUILT)

    def test_findings(self):
        def f(old, new, a=1.0, b=1.0):
            return compare.finding({"verdict": old, "seconds": a}, {"verdict": new, "seconds": b})

        right, wrong, refused = compare.RIGHT, compare.WRONG, compare.REFUSED
        self.assertEqual(f(right, wrong), "wrong shape")
        self.assertEqual(f(refused, wrong), "wrong shape")
        self.assertEqual(f(right, refused), "refused")
        self.assertEqual(f(refused, right), "better")
        self.assertEqual(f(wrong, wrong), "wrong on both")
        self.assertEqual(f(right, right, 0.1, 0.3), "as good", "0.2 s more")
        self.assertEqual(f(right, right, 1.0, 1.9), "as good", "under twice")
        self.assertEqual(f(right, right, 0.2, 0.5), "slower")


    def test_a_volume_that_moved_and_a_body_that_cannot_be_shown(self):
        old = {"verdict": compare.RIGHT, "seconds": 1.0, "volume_mm3": 1000.0, "mesh": {"unmeshed": 0}}
        self.assertEqual(compare.finding(old, {**old, "volume_mm3": 1000.0005}), "as good")
        self.assertEqual(compare.finding(old, {**old, "volume_mm3": 1000.5}), compare.DIFFERS)
        self.assertEqual(compare.finding(old, {**old, "mesh": {"unmeshed": 1}}), "wrong shape")


    def test_an_outdated_case_asks_for_the_volume_of_the_whole_round(self):
        with tempfile.TemporaryDirectory() as d:
            base, case = Path(d) / "g" / "base", Path(d) / "g" / "top"
            for f, recipe in ((base, {"commands": [{"command": "solid.box"}]}), (case, {"base": "../base", "commands": [{"command": "solid.fillet"}]})):
                f.mkdir(parents=True)
                (f / "recipe.json").write_text(json.dumps(recipe))
            copy = compare.by_volume(case, 100.0, Path(d) / "out")
            self.assertEqual([c["command"] for c in json.loads((copy / "recipe.json").read_text())["commands"]], ["solid.box", "solid.fillet"])
            low, high = json.loads((copy / "expected.json").read_text())["volume_mm3"]
            self.assertTrue(low < 100 < high)


class Volumes(unittest.TestCase):
    def test_a_blend_is_the_inset_summed_over_the_depth(self):
        r, length, turn = 3.0, 40.0, math.pi
        for kind, inset in (("fillet", lambda z: r - math.sqrt(r * r - (r - z) ** 2)), ("chamfer", lambda z: r - z)):
            # The circle's slope is infinite at the top: z = r t^2 takes that away.
            by_layers = parts.simpson(lambda t: (length * inset(r * t * t) - turn * inset(r * t * t) ** 2) * 2 * r * t, 0, 1)
            self.assertAlmostEqual(parts.blend(kind, r, length, turn), by_layers, places=6)

    def test_a_tub_rounded_to_its_middle_is_half_a_ball(self):
        self.assertAlmostEqual(parts.tub(10, 10, 5, 5), 2 / 3 * math.pi * 125, places=9)

    def test_every_run_writes_the_same_parts(self):
        with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
            self.assertEqual(parts.write(a, 1), len(parts.FAMILIES))
            parts.write(b, 1)
            files = sorted(p.relative_to(a) for p in Path(a).rglob("*.json"))
            self.assertEqual(len(files), 2 * len(parts.FAMILIES))
            for f in files:
                self.assertEqual((Path(a) / f).read_bytes(), (Path(b) / f).read_bytes(), f)

    def test_a_turned_outline_with_rounds_is_the_cylinder_less_its_rim(self):
        outline = [(0, 0), (10, 0), (10, 7), (0, 7)]
        self.assertAlmostEqual(parts.turned(outline, {2: 2}), 700 * math.pi - parts.blend("fillet", 2, 20 * math.pi, math.pi), places=9)
        stepped = [(0, 0), (10, 0), (10, 3), (4, 3), (4, 9), (0, 9)]
        filled = 300 * math.pi + 96 * math.pi + parts.blend("fillet", 1.5, 8 * math.pi, -math.pi)
        self.assertAlmostEqual(parts.turned(stepped, {3: 1.5}), filled, places=9)

    def test_a_cavity_is_moved_in_from_every_wall_but_the_open_one(self):
        inner = parts.moved_in([(0, 0), (10, 0), (10, 7), (0, 7)], 1, 2)
        for got, want in zip(inner, [(0, 1), (9, 1), (9, 7), (0, 7)]):
            self.assertAlmostEqual(got[0], want[0])
            self.assertAlmostEqual(got[1], want[1])


if __name__ == "__main__":
    unittest.main()
