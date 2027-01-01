use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #33991: `split-openings-shelled-0.69.0.sc`, saved by SolidCraft 0.69.0, holds two shells open
/// at a face that is split in two.
/// - Capsule: a cylinder of radius 5 and height 10 with a half ball on top, the ball split at
///   z = 12, wall 1. The inner side of the wall meets the ball at z = 13, so the ball is kept up
///   to there: base `25 pi`, wall `9 pi 9`, ring of the ball `18 pi`, together `124 pi`. 0.69.0 cut the
///   rim flat at z = 10, `106 pi`.
/// - Block: 30 x 16 x 14, one long top edge rounded 5 and the round split along its middle, wall 2.
///   The insides of the two walls beside the round meet before they reach it, so both walls end
///   square: a cavity 26 long, of section `12 x 10 + 25 pi / 4 - 9`. 0.69.0 built it so.
///
/// The design opens as saved, the note names the Capsule and not the Block, and Undo shows the
/// Capsule with its rim and the Block as it was.
#[test]
fn shells_open_at_split_faces_saved_by_0_69_0_keep_the_block_and_mend_the_capsule() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-openings-shelled-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let quarter = 25.0 * PI / 4.0;
    let block = 30.0 * (16.0 * 14.0 - 25.0 + quarter) - 26.0 * (12.0 * 10.0 + quarter - 9.0);
    let saved = [("Capsule", 106.0 * PI, 5), ("Block", block, 18)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Capsule came out differently") && !said.contains("Block"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Capsule", 124.0 * PI, 6), ("Block", block, 18)]);
}

/// The one body's volume and face count.
#[track_caller]
fn plate_holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (v, f) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(v, volume) < 1e-8 && f == faces, "{when}: {v}, {f} faces");
}

/// #37406: `tapered-plate-shell-0.70.0.sc`, saved by SolidCraft 0.70.0, holds a plate 20 high
/// that narrows at 45 degrees from 20 wide at x = 60 to 8 wide at x = 66 and ends flat at
/// x = 67, shelled 3 with the top open. Its section is `60 x 20 + 14 x 6 + 8 = 1292`, so 25840
/// with no shell. The cavity is 17 deep, and its section is the plate's moved in by 3: with
/// `r = sqrt 2`, `(60 - 3 r) x 14` to x = 63 - 3 r, then narrowing along the taper to x = 64,
/// `(1 + 3 r) (13 - 3 r)`, in 7 faces inside the outside's 9 and the rim. 0.70.0 kept the
/// insets `y = -+1` of the flat's sides as two more faces, which meet the taper's at
/// x = 69 - 3 r: a pocket past x = 64 on each side, a right triangle with two legs of
/// `5 - 3 r`, so `(5 - 3 r)^2` more section.
///
/// The design opens as saved, the rebuild says it came out differently and keeps it, and Undo
/// shows the square end.
#[test]
fn a_shell_past_a_short_flat_saved_by_0_70_0_is_kept_and_mends_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tapered-plate-shell-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let r = std::f64::consts::SQRT_2;
    let square = 25840.0 - 17.0 * ((60.0 - 3.0 * r) * 14.0 + (1.0 + 3.0 * r) * (13.0 - 3.0 * r));
    let pockets = square - 17.0 * (5.0 - 3.0 * r) * (5.0 - 3.0 * r);
    plate_holds(&mut s, "shown as saved", pockets, 19);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    plate_holds(&mut s, "kept as saved", pockets, 19);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    plate_holds(&mut s, "rebuilt", square, 17);
}

/// #36820: `shell-split-dome-pick-order-0.70.0.sc`, saved by SolidCraft 0.70.0, is a cylinder of
/// radius 4 and height 10 with a half ball on top, the ball split upright through the axis at 45
/// degrees and shelled 2 inward, open at both halves. 0.70.0 cut the rim flat at z = 10 for this
/// pick order, `128 pi`; the inner side of the wall meets the ball `sqrt 12` higher, so the part
/// holds `pi (128 + 16 sqrt 3)`.
///
/// The design opens as saved, the note names the part, and Undo shows it with its rim.
#[test]
fn a_shell_open_at_a_split_dome_saved_by_0_70_0_gets_its_rim_back() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-split-dome-pick-order-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", &[("P", 128.0 * PI, 5)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("P", 128.0 * PI, 5)]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", PI * (128.0 + 16.0 * 3f64.sqrt()), 6)]);
}

/// #46125: `shell-half-of-a-split-dome-0.79.0.sc`, saved by SolidCraft 0.79.0, is the same part
/// split at 45 degrees and open at one half of the dome only. Closed, the hollow is the pin moved
/// in by 2, which leaves `pi (160 + 128 / 3 - 32 - 16 / 3)`. The open half takes away half the wall of
/// the ball, `56 pi / 3`, and 0.79.0 cut its rim flat with it. The inner
/// side of the wall meets the ball `sqrt 12` above the edge, so `pi 12 sqrt 12 / 3` of it stays.
///
/// The design opens as saved, the note names the part, and Undo shows it with its rim.
#[test]
fn a_shell_open_at_one_half_of_a_dome_saved_by_0_79_0_gets_its_rim_back() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-half-of-a-split-dome-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let flat = PI * (160.0 + 128.0 / 3.0 - 32.0 - 16.0 / 3.0 - 56.0 / 3.0);
    holds(&mut s, "shown as saved", &[("P", flat, 8)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("P", flat, 8)]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", flat + PI * 4.0 * 12f64.sqrt(), 8)]);
}

/// #46125: `shell-half-of-a-lying-split-dome-0.80.0.sc`, saved by SolidCraft 0.80.0, is the part
/// laid along -X, its dome split at 45 degrees and shelled 1 inward, open at one half. The ball's
/// poles, along Z, are on its rim there. The hollow of the closed part leaves
/// `pi (160 + 128 / 3 - 81 - 18)`, the open half takes away `37 pi / 3` of it, and 0.80.0 cut its rim
/// flat with that. The inner side of the wall meets the ball `sqrt 7` past the edge, so
/// `pi 7 sqrt 7 / 3` of it stays.
///
/// The design opens as saved, the note names the part, and Undo shows it with its rim.
#[test]
fn a_shell_open_at_one_half_of_a_lying_dome_saved_by_0_80_0_gets_its_rim_back() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-half-of-a-lying-split-dome-0.80.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let flat = PI * (160.0 + 128.0 / 3.0 - 99.0 - 37.0 / 3.0);
    holds(&mut s, "shown as saved", &[("P", flat, 9)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("P", flat, 9)]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", flat + PI * 7.0 * 7f64.sqrt() / 3.0, 8)]);
}

/// #46125: `shell-half-of-a-split-dome-filleted-inside-0.80.0.sc`, saved by SolidCraft 0.80.0, is
/// the pin with its side split too, at 225 degrees, shelled 1 inward and open at one half of the dome
/// and at the half of the side below the other, then rounded 0.5 where the bottom meets the inner side.
/// 0.80.0 kept that dome's rim, by another try at the shell, and the round names the inner side as that
/// try names it. So the shell is still made so: nothing is said, and nothing is lost.
///
/// The hollow is half of the cylinder r 3 from z = 1 to 10 and half of the cylinder r 4 there; above it
/// half of the ball r 3, and half of the ball r 4 within the cylinder r 3.
#[test]
fn a_fillet_in_a_shell_below_half_a_dome_saved_by_0_80_0_keeps_its_edge() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-half-of-a-split-dome-filleted-inside-0.80.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shelled = PI * (38.5 + 64.0 / 3.0 + 7.0 * 7f64.sqrt() / 3.0);
    // the round's section, and its moment about the inner side
    let (area, moment) = ((1.0 - PI / 4.0) / 4.0, 1.0 / 16.0 - PI / 16.0 * (0.5 - 2.0 / (3.0 * PI)));
    let round = PI * (3.0 * area - moment);
    holds(&mut s, "shown as saved", &[("P", shelled + round, 13)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", shelled + round, 13)]);
}

/// #36820: `shell-split-dome-four-rim-pieces-0.78.0.sc`, saved by SolidCraft 0.78.0, is the same
/// part split at 135 degrees. The seam of its side, the ball's and the split's two ends cut the
/// edge below the dome in four, and 0.78.0 cut the rim flat at z = 10, `128 pi`.
///
/// The design opens as saved, the note names the part, and Undo shows it with its rim.
#[test]
fn a_shell_open_at_a_dome_with_its_rim_in_four_saved_by_0_78_0_gets_its_rim_back() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-split-dome-four-rim-pieces-0.78.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", &[("P", 128.0 * PI, 5)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("P", 128.0 * PI, 5)]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", PI * (128.0 + 16.0 * 3f64.sqrt()), 6)]);
}

/// #46115: `shell-dome-beside-hole-flat-rim-0.79.0.sc`, saved by SolidCraft 0.79.0, holds two pins of
/// radius 20 and height 36 with a half ball on top and an upright hole of radius 4, 9 beside the
/// axis, shelled open at the ball. 0.79.0 cut both rims flat where the ball begins.
/// - Pin, wall 10: 48869.613705 as saved. The cavity is the pin within the radius 10 and above
///   z = 10, less the cylinder of radius 14 about the hole, so 55622.684033 is left.
/// - Thick, wall 14: 54260.586570 as saved. The cylinder of radius 18 about the hole holds all of
///   the cavity, so there is none: the shell is refused, and the pin stays solid, 59299.638372.
///
/// The volumes are slices along z, each a disc less what it shares with the hole's, worked out
/// without the kernel. The design opens as saved, the note names both, and Undo shows them rebuilt.
#[test]
fn pins_open_at_a_dome_beside_a_hole_saved_by_0_79_0_say_what_changed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-dome-beside-hole-flat-rim-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = |s: &mut Session, when: &str, want: [(&str, f64); 2]| {
        let m = run(s, "inspect.measure", json!({}));
        for (name, volume) in want {
            let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name);
            let got = body.and_then(|b| b["volume_mm3"].as_f64()).unwrap_or_else(|| panic!("{when}: no {name} in {m}"));
            assert!(rel(got, volume) < 1e-9, "{when}: {name} {got} against {volume}");
        }
    };
    let saved = [("Pin", 48_869.613_705_024_6), ("Thick", 54_260.586_569_901_8)];
    shown(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Pin") && said.contains("Thick"), "{said}");
    shown(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    let refused: Vec<&str> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(
        refused.len() == 1 && refused[0].contains("a wall of 14 mm: the walls around the part's holes and cuts leave no room for a hollow"),
        "{refused:?}"
    );
    shown(&mut s, "rebuilt", [("Pin", 55_622.684_032_8), ("Thick", 59_299.638_372_4)]);
}

/// #38184: `shell-loft-seam-at-start-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a loft
/// 7.4 high through two closed splines, shelled 1.56 inward and open at its top. A connector put
/// the loft's seam at 5/6 of both splines, where 0.69.0 built the shell; it was then moved to
/// their start, where 0.69.0 refused the shell for a vertex beside the seam. So the design holds
/// the solid loft and the refusal on the Hollow step.
///
/// Both volumes are integrated apart from the kernel, from the ruled wall between the splines and
/// its exact offset (see solidcore's `a_loft_of_closed_splines_shells_wherever_its_seam_starts`):
/// the loft holds 4900.211660 and the cavity 2521.401571, so the shell 2378.810089. It has 5
/// faces: the wall, its offset, the bottom, the cavity's floor and the ring at the top.
///
/// The design opens as saved, then shelled, the note naming the shell and the Dish, and Undo shows it
/// as saved.
#[test]
fn a_loft_shell_with_its_seam_at_the_start_refused_by_0_69_0_builds_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-loft-seam-at-start-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused: Vec<&str> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(refused.len() == 1 && refused[0].contains("Face Near missing Seam"), "0.69.0 refused the shell: {refused:?}");
    let solid = [("Dish", 4_900.211_660, 3)];
    holds(&mut s, "shown as saved", &solid);
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Dish");
    holds(&mut s, "kept as saved", &solid);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (got, want) = (volume(&mut s), 2_378.810_089);
    assert!(rel(got, want) < 1e-6, "rebuilt: {got} against {want}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!((&m["body_count"], &m["bodies"][0]["faces"]), (&json!(1), &json!(5)), "{m}");
}

/// Two cubics that meet at (17, 4.5), closed by the lines y = 18 and x = 0, extruded 10. The
/// first ends along (4, 3); `p1`, the second control point of the second, sets the angle it
/// leaves at.
fn two_cubics_extruded(s: &mut Session, p1: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    for points in [[[0.0, 0.0], [7.0, 0.0], [13.0, 1.5], [17.0, 4.5]], [[17.0, 4.5], p1, [23.0, 12.0], [24.0, 18.0]]] {
        run(s, "sketch.spline.control_point", json!({"points": points, "connect": false}));
    }
    run(s, "sketch.line", json!({"points": [[24, 18], [0, 18], [0, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": "10 mm"}));
}

fn shelled_volume(p1: [f64; 2], wall: f64) -> f64 {
    let mut s = Session::default();
    two_cubics_extruded(&mut s, p1);
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[6, 14, 10]], "thickness": wall}));
    let state = s.model.state();
    let body = &state.body("Body1").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    volume(&mut s)
}

/// How much less than the tangent outline's shell the shell with `p1` must hold. With
/// p1 = (21, 7.5) the cubics are tangent. Moving it by d inwards keeps the outline convex and
/// inside the tangent one, and takes `a` from its area, which is linear in one control point:
/// `a = -(3 cross(P0, d) + 3/2 cross(d, P2) + 3/2 cross(d, P3)) / 10`, with P0 = (17, 4.5),
/// P2 = (23, 12) and P3 = (24, 18). The cavity is the outline's inward offset, 10 - wall high.
/// Offsets of nested convex regions stay nested, and their perimeters are ordered, so the
/// cavity loses between nothing and `a` of its section. The wall's volume, 10 times the outline
/// less the cavity, then loses between `wall * a` and `10 a`.
fn loses_between(p1: [f64; 2], wall: f64) -> (f64, f64) {
    let d = [p1[0] - 21.0, p1[1] - 7.5];
    let from_p0 = 17.0 * d[1] - 4.5 * d[0];
    let to_p2 = d[0] * 12.0 - d[1] * 23.0;
    let to_p3 = d[0] * 18.0 - d[1] * 24.0;
    let a = -(3.0 * from_p0 + 1.5 * to_p2 + 1.5 * to_p3) / 10.0;
    (wall * a, 10.0 * a)
}

/// #36252: cubics that meet a quarter of a degree off tangent, and, as their neighbour, about
/// five degrees off.
#[test]
fn a_shell_builds_where_two_cubics_meet_off_tangent() {
    for wall in [1.0, 2.0] {
        let tangent = shelled_volume([21.0, 7.5], wall);
        for p1 in [[20.9869, 7.5174], [20.7232, 7.8372]] {
            let (least, most) = loses_between(p1, wall);
            let lost = tangent - shelled_volume(p1, wall);
            assert!(lost > least && lost < most, "wall {wall}, p1 {p1:?}: lost {lost}, not in {least}..{most}");
        }
    }
}

/// #36252: `shell-spline-joint-0.69.0.sc`, saved by SolidCraft 0.69.0, is the quarter-degree
/// outline shelled with the parameter Wall, changed from 3 mm to 2 mm, which 0.69.0 refused. It
/// saved the extrusion unshelled: ten times its section, which is 346.5 for the tangent outline
/// (half the sum of the cross products along it) less the 0.075195 of `loses_between`.
///
/// The design opens as saved, then shelled, the note naming the shell and the body, and Undo shows
/// it as saved.
#[test]
fn a_shell_off_tangent_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-spline-joint-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = |s: &Session| s.model.results.iter().find(|r| r.name == "Shell1").unwrap().error.clone();
    let saved = [("Body1", 3464.24805, 6)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refused(&s).is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refused(&s), None, "it builds now");
    assert!(said.contains("Shell1 failed when this design was saved") && said.contains("so Body1 is shown as rebuilt"), "{said}");
    let (least, most) = loses_between([20.9869, 7.5174], 2.0);
    let lost = shelled_volume([21.0, 7.5], 2.0) - volume(&mut s);
    assert!(lost > least && lost < most, "rebuilt: lost {lost}, not in {least}..{most}");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "Undo: as saved", &saved);
}
