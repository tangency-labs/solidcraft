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

    def test_ten_defects_are_not_none(self):
        for n, want in ((0, compare.UNDECIDED), (1, compare.WRONG), (10, compare.WRONG), (100, compare.WRONG)):
            check = {"check": "scx_check", "got": f"check: {n} defect(s) [..], 2 undecided [..]", "want": "ok", "ok": False}
            self.assertEqual(compare.verdict({"status": "fail", "checks": [check]})[0], want, n)

    def test_an_expected_refusal_may_be_worded_differently_at_the_same_step_only(self):
        def refusal(text, right=False):
            return compare.graded({"status": "pass" if right else "fail", "refused_with": text, **({} if right else {"error": f'refused, but not because "x": {text}'})}, "c")

        old = refusal("step 2 (solid.fillet): too large", right=True)
        self.assertEqual(compare.finding(old, refusal("step 2 (solid.fillet): the round does not fit")), "as good")
        self.assertEqual(compare.finding(old, refusal("step 1 (solid.box): no such face")), compare.REWORDED)
        self.assertEqual(compare.finding(old, refusal("step 2 (solid.fillet): not supported yet")), compare.REWORDED)
        self.assertEqual(compare.finding({"verdict": compare.BUILT, "seconds": 1.0}, refusal("step 2 (solid.fillet): no")), compare.REWORDED)

    def test_a_refusal_the_case_allows_is_worse_than_the_shape_made_before(self):
        built = compare.graded({"status": "pass", "checks": [], "measured": {"volume_mm3": 5.0, "body_count": 1}, "seconds": 1.0}, "c")
        refused = compare.graded({"status": "pass", "refused_with": "step 3 (solid.combine): touching", "seconds": 1.0}, "c")
        self.assertEqual(compare.finding(built, refused), "refused")
        self.assertEqual(compare.finding(refused, built), "better")
        self.assertEqual(compare.finding(refused, refused), "as good")

    def test_a_part_that_fell_back_is_neither_as_good_nor_better(self):
        answer = {"status": "pass", "checks": [], "measured": {"volume_mm3": 5.0, "body_count": 1}, "seconds": 1.0}
        old, new = compare.graded(answer, "c"), compare.graded({**answer, "fallbacks": {"fillet: not taken": 2}}, "c")
        self.assertEqual(compare.finding(old, new), compare.FELL_BACK)
        self.assertEqual(compare.finding({"verdict": compare.REFUSED}, new), compare.FELL_BACK)
        self.assertIn(compare.FELL_BACK, compare.WORSE)
        row = {"case": "g/c", "group": "g", "common": True, "mesh_opened": False, "old": old, "new": new, "finding": compare.FELL_BACK, "worked_out_mm3": 5.0, "path": "c"}
        text, worse = compare.report([row], ("a", "b"))
        self.assertTrue(worse)
        self.assertIn("handed back to the old kernel: 1", text)

    def test_a_part_that_only_failed_another_check_may_not_be_lost(self):
        for was in (compare.OTHER, compare.UNDECIDED):
            for now in (compare.REFUSED, compare.CRASHED, compare.LATE):
                self.assertEqual(compare.finding({"verdict": was}, {"verdict": now}), compare.LOST)
        self.assertEqual(compare.finding({"verdict": compare.REFUSED}, {"verdict": compare.CRASHED}), compare.CRASHES)
        self.assertEqual(compare.finding({"verdict": compare.BUILT}, {"verdict": compare.REFUSED}), "refused, wrong before")
        self.assertTrue({compare.LOST, compare.CRASHES} <= set(compare.WORSE))

    def test_open_edges_are_a_hole_where_none_are_wanted(self):
        def edges(got, want, open_edges=8):
            return compare.verdict({"status": "fail", "mesh": {"open_edges": open_edges}, "checks": [{"check": "boundary_edges", "got": got, "want": want, "ok": False}]})[0]

        self.assertEqual(edges(4, 0), compare.WRONG)
        self.assertEqual(edges(4, 6), compare.OTHER)
        self.assertEqual(edges(1, 0, open_edges=0), compare.OTHER, "the seam of a closed ball")

    def test_a_stored_answer_is_graded_again(self):
        good = {"status": "pass", "checks": [], "measured": {"volume_mm3": 5.0, "body_count": 1}, "seconds": 1.0}
        bad = {**good, "status": "fail", "checks": [{"check": "scx_check", "got": "10 defect(s), 1 undecided", "want": "ok", "ok": False}]}
        row = {"case": "g/c", "group": "g", "finding": "not decided", "old": {"seconds": 0.5, "raw": good}, "new": {"seconds": 0.4, "raw": bad}}
        again = compare.regrade(json.loads(json.dumps(row)))
        self.assertEqual((again["finding"], again["new"]["seconds"]), ("wrong shape", 0.4))

    def test_the_centre_is_asked_for_without_being_graded(self):
        with tempfile.TemporaryDirectory() as d:
            case = Path(d) / "g" / "c"
            case.mkdir(parents=True)
            (case / "recipe.json").write_text(json.dumps({"base": "../b", "commands": [{"command": "doc.import", "params": {"path": "$CASE/x.step"}}]}))
            (case / "expected.json").write_text(json.dumps({"volume_mm3": 5}))
            copy, added = compare.asked(case, Path(d) / "home")
            self.assertTrue(added)
            recipe = json.loads((copy / "recipe.json").read_text())
            self.assertEqual(recipe["base"], str((Path(d) / "g" / "b").resolve()))
            self.assertEqual(recipe["commands"][0]["params"]["path"], str(case.resolve() / "x.step"))
        centre = {"check": "center_of_mass", "got": [1, 2, 3], "want": [0, 0, 0], "ok": False}
        self.assertEqual(compare.graded({"status": "fail", "checks": [centre], "centre_added": True}, "c")["verdict"], compare.RIGHT)
        self.assertEqual(compare.graded({"status": "fail", "checks": [centre]}, "c")["verdict"], compare.WRONG)

    def test_a_chamfer_may_be_measured_along_the_curved_face(self):
        self.assertAlmostEqual(compare.ALSO_RIGHT["cov-fillet-section-chamfer-pipe-on-plate-2"], 40264.3299, places=3)
        self.assertAlmostEqual(compare.ALSO_RIGHT["851-chamfer-knife-edge-tip-5"], 9581.5296, places=3)

        def answer(volume):
            check = {"check": "volume_mm3", "got": volume, "want": 9581.494715888108, "ok": abs(volume - 9581.494715888108) < 1e-3}
            return compare.graded({"status": "fail", "checks": [check], "measured": {"volume_mm3": volume, "body_count": 1}, "seconds": 0.1}, "851-chamfer-knife-edge-tip-5")

        self.assertEqual(compare.finding(answer(9581.4947159), answer(9581.5296)), "as good")
        within = answer(9581.5296)
        within["raw"]["checks"][0]["ok"] = True
        again = compare.graded(within["raw"], "851-chamfer-knife-edge-tip-5")
        self.assertEqual(compare.finding(answer(9581.4947159), again), "as good", "the case's own tolerance lets it pass")
        self.assertEqual(compare.finding(answer(9581.4947159), answer(9581.6)), "wrong shape")

    def test_what_differs_from_the_chosen_behaviour_is_listed_apart(self):
        name = "every-chamfer-pocket-rim-5-5-past-the-floor"

        def answer(volume):
            check = {"check": "volume_mm3", "got": volume, "want": 19265.666666666668, "ok": abs(volume - 19265.666666666668) < 1e-3}
            return compare.graded({"status": "fail", "checks": [check], "measured": {"volume_mm3": volume}, "seconds": 0.1}, name)

        groove, floor = answer(19265.666666666668), answer(compare.ALSO_RIGHT[name])
        self.assertEqual(compare.finding(groove, floor), compare.NOT_CHOSEN)
        self.assertEqual(compare.finding(groove, groove), "as good")
        self.assertEqual(compare.finding(groove, answer(19000.0)), "wrong shape")

        def built(name):
            return compare.graded({"status": "fail", "error": "succeeded where the case expects a refusal", "seconds": 0.1}, name)

        refused = compare.graded({"status": "pass", "refused_with": "step 3 (solid.fillet): too large", "seconds": 0.1}, "every-l-bracket-inside-bend-r36-refused")
        self.assertEqual(compare.finding(refused, built("every-l-bracket-inside-bend-r36-refused")), compare.NOT_CHOSEN)
        self.assertEqual(compare.finding(refused, built("another")), compare.BUILT)

    def test_a_point_where_the_skin_meets_itself_is_no_wrong_shape(self):
        def seen(got):
            return compare.verdict({"status": "fail", "checks": [{"check": "scx_check", "got": got, "want": "ok", "ok": False}]})[0]

        self.assertEqual(seen("1 defect(s) [VertexNotManifold { vertex: VertexId(8), pieces: 2 }], 0 undecided []"), compare.OTHER)
        self.assertEqual(seen("2 defect(s) [VertexNotManifold { vertex: VertexId(8), pieces: 2 }, OpenShell], 0 undecided []"), compare.WRONG)

    def test_the_other_rules_and_the_settings_a_case_leaves_out(self):
        over = parts.simpson(lambda t: 2 * math.sqrt(64 - (7 + t) ** 2) * t, 0, 1)
        self.assertAlmostEqual(compare.ALSO_RIGHT["4055-chamfer-bar-edge-over-joined-pin"], 1920 * math.pi + 29550 + over, places=4)
        # Cut off at the floor, a chamfer is 5.5 - u wide at the depth u, down to 5, with a mitre at each corner.
        cut = parts.simpson(lambda u: 100 * (5.5 - u) + 4 * (5.5 - u) ** 2, 0, 5)
        self.assertAlmostEqual(compare.ALSO_RIGHT["every-chamfer-pocket-rim-5-5-past-the-floor"], 21000 - cut, places=6)
        with tempfile.TemporaryDirectory() as d:
            case = Path(d) / "g" / "c"
            case.mkdir(parents=True)
            (case / "recipe.json").write_text(json.dumps({"commands": [{"command": "solid.box", "params": {"length": 1}}, {"command": "solid.fillet", "params": {"radius": 2}}]}))
            (case / "expected.json").write_text(json.dumps({"volume_mm3": 5}))
            copy = compare.stated(case, {"overflow": "roll_past"}, Path(d) / "out")
            steps = json.loads((copy / "recipe.json").read_text())["commands"]
            self.assertEqual([s["params"] for s in steps], [{"length": 1}, {"radius": 2, "overflow": "roll_past"}])
            self.assertEqual(json.loads((copy / "expected.json").read_text()), {"volume_mm3": 5})

    def test_a_refusal_expected_but_built(self):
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


    def test_a_volume_that_moved_and_a_body_without_a_proved_mesh(self):
        old = {"verdict": compare.RIGHT, "seconds": 1.0, "volume_mm3": 1000.0, "mesh": {"unmeshed": 0}}
        self.assertEqual(compare.finding(old, {**old, "volume_mm3": 1000.0005}), "as good")
        self.assertEqual(compare.finding(old, {**old, "volume_mm3": 1000.5}), compare.DIFFERS)
        bare = {**old, "mesh": {"unmeshed": 1}}
        self.assertEqual((compare.finding(old, bare), bare["why"]), (compare.OTHER, "no proved mesh"))
        self.assertEqual(compare.finding(old, {**bare, "verdict": compare.WRONG}), "wrong shape")
        self.assertEqual(compare.finding(old, {**old, "volume_mm3": 0.0}), compare.DIFFERS)
        sheet = {**old, "volume_mm3": 0.0, "area_mm2": 100.0, "body_count": 1, "centre": [0.0, 0.0, 0.0]}
        self.assertEqual(compare.finding(sheet, {**sheet, "volume_mm3": 1e-13}), "as good")
        for change in ({"area_mm2": 101.0}, {"body_count": 2}, {"centre": [0.0, 0.1, 0.0]}):
            self.assertEqual(compare.finding(sheet, {**sheet, **change}), compare.DIFFERS)
            failing = {**sheet, "verdict": compare.OTHER}
            self.assertEqual(compare.finding(failing, {**failing, **change}), compare.DIFFERS)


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


    def test_a_saved_design_is_compared_body_by_body(self):
        def body(volume, area=600.0, at=0.0, closed=True):
            return {"name": "B", "volume_mm3": volume, "area_mm2": area, "closed": closed, "bbox": {"min": [at, 0, 0], "max": [at + 10, 10, 10]}}

        def differs(a, b):
            return compare.other_shape({"bodies": a}, {"bodies": b})

        self.assertEqual(differs([body(1000.0), body(10.0)], [body(10.0), body(1000.0000001)]), "")
        self.assertIn("2 bodies, now 1", differs([body(1.0), body(2.0)], [body(3.0)]))
        self.assertIn("volume", differs([body(1000.0), body(500.0)], [body(1001.0), body(499.0)]))
        self.assertIn("same volume, area", differs([body(1000.0)], [body(1000.0, 601.0)]))
        self.assertIn("another place", differs([body(1000.0)], [body(1000.0, at=1.0)]))
        thin, tall = body(5.0), body(5.0)
        tall["bbox"] = {"min": [0, 0, 0], "max": [10, 10, 90]}
        noisy = {**tall, "bbox": {"min": [-1e-15, 0, 0], "max": [10, 10, 90]}}
        self.assertEqual(differs([thin, tall], [thin, noisy]), "")
        self.assertIn("closed", differs([body(1000.0)], [body(1000.0, closed=False)]))
        self.assertIn("measured", differs([body(1000.0)], [body(None)]))

        # Two bodies that change places, each in the other's box, are two other bodies.
        there = [{**body(100.0), "bbox": {"min": [50, 0, 0], "max": [60, 10, 10]}}, body(900.0)]
        swapped = [{**body(900.0), "bbox": {"min": [50, 0, 0], "max": [60, 10, 10]}}, body(100.0)]
        self.assertIn("volume", differs(there, swapped))
        self.assertEqual(differs(there, there[::-1]), "")
        off = [{**body(1000.0), "center_of_mass": [x, 5, 5]} for x in (5, 6)]
        self.assertIn("centre of mass", differs(off[:1], off[1:]))

    def test_the_bodies_of_a_design_that_fails_on_both_are_compared(self):
        def opened(volume, errors=1):
            return {"verdict": compare.REFUSED, "errors": errors, "seconds": 1.0, "bodies": [{"volume_mm3": volume, "area_mm2": 1.0, "closed": True, "bbox": None}]}

        self.assertEqual(compare.design_finding(opened(5.0), opened(5.0)), "refused on both")
        new = opened(6.0)
        self.assertEqual(compare.design_finding(opened(5.0), new), compare.OPENS_DIFFERENTLY)
        self.assertIn("a step fails on both", new["why"])
        self.assertEqual(compare.design_finding(opened(5.0), opened(6.0, 2)), "refused")

    def test_slower_is_counted_beside_any_other_finding(self):
        def row(verdict, seconds, what):
            old = {"verdict": compare.RIGHT, "seconds": 0.5, "volume_mm3": 1.0}
            return {"case": f"g/{what}", "group": "g", "common": True, "mesh_opened": False, "old": old, "new": {**old, "verdict": verdict, "seconds": seconds, "why": "", "moved": "x"},
                    "finding": what, "worked_out_mm3": 1.0, "path": "c"}

        rows = [row(compare.UNDECIDED, 3.0, compare.UNDECIDED), row(compare.RIGHT, 3.0, compare.DIFFERS), row(compare.RIGHT, 3.0, "slower"), row(compare.REFUSED, 3.0, "refused"), row(compare.RIGHT, 0.5, "as good")]
        self.assertEqual([compare.is_slower(r) for r in rows], [True, True, True, False, False])
        text, worse = compare.report(rows, ("a", "b"))
        self.assertIn("**4 of 5 are worse on b:**", text)
        self.assertIn(" 3 slower.", text)
        self.assertIn("## Slower, and listed under another finding too", text)
        self.assertTrue(worse)
        self.assertIn("Not counted as worse for that, and listed by name below: 1 that the kernel's own check can't decide, 1 whose measures differ.", text)

    def test_a_setting_left_out_is_shown_with_what_is_right(self):
        self.assertEqual(set(compare.LEFT_OUT), set(compare.STATED))
        side = {"verdict": compare.RIGHT, "seconds": 0.1, "volume_mm3": 7120.78894}
        row = {"case": "fillets/3435-fillet-larger-than-top-ring", "group": "fillets", "common": True, "mesh_opened": False, "old": side, "new": dict(side), "finding": "as good", "worked_out_mm3": 7120.78894, "path": "c",
               "left_out": {"setting": {"overflow": "roll_past"}, "volumes": [7120.78894, 7187.4337]}}
        self.assertIn("worked out by hand 7187.4337. a rolls past the far edge without saying so", compare.report([row], ("a", "b"))[0])
        for volumes in ([7187.4337, 7187.4337], [7187.4337, 7120.78894], [7120.78894, 7000.0]):
            row["left_out"]["volumes"] = volumes
            self.assertNotIn("without saying so", compare.report([row], ("a", "b"))[0])
        row["case"], row["left_out"]["volumes"] = "07-fillets/012-variable-into-rounded-corner", [47755.1259, 47678.8345]
        self.assertIn("not worked out by hand. a can't follow", compare.report([row], ("a", "b"))[0])

    def test_a_sharp_edge_along_a_round_is_worse_and_an_unreadable_end_is_not(self):
        def answer(value, name="556-fillet-edge-ending-on-curved-boss"):
            got = {"order": "g0", "worst_edge": {"next_order_metric": {"metric": "normal_angle_deg", "value": value, "edge_fraction": 0.0}}}
            return compare.graded({"status": "fail", "checks": [{"check": "continuity_order", "got": got, "want": ">= g1", "ok": False}], "measured": {"volume_mm3": 1.0}, "seconds": 0.1}, name)

        fine = compare.graded({"status": "pass", "checks": [], "measured": {"volume_mm3": 1.0}, "seconds": 0.1}, "any")
        self.assertEqual(compare.finding(fine, answer(90.0)), compare.SHARP)
        self.assertIn(compare.SHARP, compare.WORSE)
        self.assertEqual(compare.finding(answer(90.0), answer(90.0)), "as good")
        self.assertEqual(compare.finding(fine, answer(None)), compare.OTHER)
        # Not worse than a refusal that the case allows, and the old build gives.
        refused = {**fine, "refuses": True, "volume_mm3": None}
        self.assertEqual(compare.finding(refused, answer(90.0)), compare.OTHER)
        # Excused by name only while the measures are the old build's.
        block = "4174-fillet-cylinder-base-arc-ending-at-block-edge"
        self.assertEqual(compare.finding(fine, answer(90.0, block)), compare.OTHER)
        self.assertEqual(compare.finding({**fine, "volume_mm3": 1.1}, answer(90.0, block)), compare.SHARP)
        row = {"case": "fillets/556-fillet-edge-ending-on-curved-boss", "group": "fillets", "common": True, "mesh_opened": False, "old": fine, "new": answer(90.0), "finding": compare.SHARP, "worked_out_mm3": 1.0, "path": "c"}
        text = compare.report([row], ("a", "b"))[0]
        self.assertIn("90 degrees sharp: scx ends the round flat before the curved wall, by its own rule", text)
        self.assertIn("| fillets | 1 | 1 | 0 | 0 |", text)
        row = {"case": "g/part", "old": fine, "new": answer(None), "finding": compare.OTHER}
        self.assertIn("not measured along it", compare.smoothness(row))
        self.assertEqual(compare.smoothness({**row, "case": "fillets/cov-junction-tee-equal-round"}), f"smooth along the seam, not readable at its end (measured on scx {compare.MEASURED_ON[:10]})")
        self.assertEqual(compare.smoothness({**row, "new": fine}), "")

    def test_parts_without_a_proved_mesh_are_named_at_the_top(self):
        side = {"verdict": compare.RIGHT, "seconds": 0.1, "volume_mm3": 1.0, "why": ""}
        row = {"case": "g/tube", "group": "g", "common": True, "mesh_opened": True, "old": {**side, "mesh": {}}, "new": {**side, "mesh": {"unmeshed": True}}, "finding": compare.OTHER, "worked_out_mm3": 1.0, "path": "c"}
        self.assertIn("No proved mesh on b only: `g/tube`. With \"Certify geometry\" on, their GLB and STL export is refused there.", compare.report([row], ("a", "b"))[0])

    def test_a_whole_round_where_the_case_reduces_is_changed_behaviour(self):
        name, whole = "4782-fillet-two-end-verticals-past-a-full-round-reduce-fit", 24000 - compare._R10

        def answer(volume, bodies=1):
            check = {"check": "volume_mm3", "got": volume, "want": 23517.14586764426, "ok": abs(volume - 23517.14586764426) < 0.02}
            return compare.graded({"status": "fail", "checks": [check], "measured": {"volume_mm3": volume, "body_count": bodies}, "seconds": 0.1}, name)

        self.assertEqual(compare.finding(answer(23517.14586764426), answer(whole)), compare.CHANGED)
        self.assertEqual(compare.finding(answer(whole), answer(whole)), "as good")
        self.assertEqual(compare.finding(answer(23517.14586764426), answer(whole, 2)), compare.DIFFERS)
        ball = "477-fillet-cube-corner-rounds-as-wide-as-faces-reduce-fit"
        checks = [{"check": "volume_mm3", "got": compare.ALSO_RIGHT[ball], "want": 4191.9315140872695, "ok": True}, {"check": "continuity_order", "got": "Body1: no null seams", "want": ">= g1", "ok": False}]
        self.assertEqual(compare.graded({"status": "fail", "checks": checks, "measured": {}}, ball)["verdict"], compare.RIGHT)
        self.assertEqual(compare.graded({"status": "fail", "checks": checks[1:], "measured": {}}, ball)["verdict"], compare.OTHER)
        gone = {"finding": "better", "outdated": True, "old": {"verdict": compare.REFUSED}}
        self.assertEqual(compare.outdated(gone)["finding"], compare.CHANGED)
        self.assertEqual(compare.outdated({**gone, "old": {"verdict": compare.WRONG}})["finding"], "better")

    def test_the_rebuilt_bodies_of_a_saved_design_are_asked_for(self):
        fake = """#!/usr/bin/env python3
import json, sys
commands = [c["command"] for c in json.load(open(sys.argv[2]))["commands"]]
volume = 900.0 if "timeline.use_rebuilt" in commands else 1000.0
opened = {"errors": 0, "warnings": ["B came out differently. The body is kept, as the base feature B Saved Model"]}
print(json.dumps({"results": [opened, *[{} for _ in commands[2:]], {"bodies": [{"name": "B", "volume_mm3": volume, "area_mm2": 1.0, "closed": True}]}]}))
"""
        with tempfile.TemporaryDirectory() as d:
            cli, saved = Path(d) / "cli", Path(d) / "part.sc"
            cli.write_text(fake)
            cli.chmod(0o755)
            saved.write_bytes(b"")
            self.assertEqual(compare.run_design(cli, saved, 30)["volume_mm3"], 900.0)
            self.assertEqual(compare.cases_in([d]), [saved])

    def test_a_refused_design_says_which_step_failed(self):
        fake = """#!/usr/bin/env python3
import json, sys
commands = [c["command"] for c in json.load(open(sys.argv[2]))["commands"]]
opened = {"errors": 0, "warnings": ["Loft1 can't be rebuilt (the wall turns over)", "B came out differently. The body is kept, as the base feature B Saved Model"]}
if "timeline.use_rebuilt" in commands:
    print(json.dumps({"results": [opened], "error": "timeline.use_rebuilt: no longer builds `B`"}))
else:
    print(json.dumps({"results": [opened, {"bodies": [{"name": "B", "volume_mm3": 1.0, "area_mm2": 1.0, "closed": True}]}]}))
"""
        with tempfile.TemporaryDirectory() as d:
            cli, saved = Path(d) / "cli", Path(d) / "part.sc"
            cli.write_text(fake)
            cli.chmod(0o755)
            saved.write_bytes(b"")
            r = compare.run_design(cli, saved, 30)
            self.assertEqual((r["verdict"], r["why"]), (compare.REFUSED, "Loft1 can't be rebuilt (the wall turns over) Last command: timeline.use_rebuilt: no longer builds `B`"))

    def test_a_failing_step_is_named_with_its_message(self):
        fake = """#!/usr/bin/env python3
import json, sys
if "--allow-errors" in sys.argv:
    print(json.dumps({"results": [{"errors": 1, "warnings": []}, {"bodies": []}]}))
else:
    sys.exit("step 1: warning: units\\nerror: 1 timeline feature(s) failed, so nothing was written:\\n  Loft1: the wall turns over")
"""
        with tempfile.TemporaryDirectory() as d:
            cli, saved = Path(d) / "cli", Path(d) / "part.sc"
            cli.write_text(fake)
            cli.chmod(0o755)
            saved.write_bytes(b"")
            r = compare.run_design(cli, saved, 30)
        self.assertEqual((r["verdict"], r["why"]), (compare.REFUSED, "1 steps fail: Loft1: the wall turns over"))

    def test_a_harmless_warning_does_not_hide_why_a_design_is_refused(self):
        said = {"errors": 0, "warnings": ["the units were read as mm"]}
        real = compare.design_bodies
        compare.design_bodies = lambda *_: (said, None, "exit 1: B can't be measured")
        try:
            why = compare.run_design("cli", Path("part.sc"), 30)["why"]
        finally:
            compare.design_bodies = real
        self.assertEqual(why, "the units were read as mm Last command: exit 1: B can't be measured")

    def test_the_report_does_not_judge_saved_designs(self):
        side = {"verdict": compare.RIGHT, "why": "", "seconds": 1.0, "bodies": [], "volume_mm3": 0}
        row = {"case": "saved designs/a.sc", "group": compare.DESIGNS, "common": True, "mesh_opened": False, "finding": "", "old": side, "new": dict(side), "worked_out_mm3": None}
        row = compare.regrade(row)
        self.assertFalse(row["common"])
        text, worse = compare.report([row], ("old", "new"))
        self.assertFalse(worse)
        self.assertIn("is not judged", text)
        other = {**row, "finding": compare.OPENS_DIFFERENTLY}
        text += compare.report([row, other], ("old", "new"))[0]
        self.assertIn("**1 of 2 come out differently, are refused or are slower on new:**", text)
        for claim in ("worse", "Wrong or different", "wrong without a message", "right on both", "Common ones", "fell back to the old kernel,"):
            self.assertNotIn(claim, text)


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
