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
/// The design opens as saved, the note says it came out differently, and Undo shows it shelled.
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
    assert!(said.contains("Body1 came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    let (least, most) = loses_between([20.9869, 7.5174], 2.0);
    let lost = shelled_volume([21.0, 7.5], 2.0) - volume(&mut s);
    assert!(lost > least && lost < most, "rebuilt: lost {lost}, not in {least}..{most}");
}
