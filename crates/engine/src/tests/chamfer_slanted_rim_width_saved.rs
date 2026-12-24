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
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-7));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #36151: `chamfer-slanted-rim-width-0.69.0.sc`, saved by SolidCraft 0.69.0, is a round bar of radius 8
/// leaning 25 degrees, cut level at z = 20, with a chamfer of 1 around the slanted rim. The angle
/// between the side and the top changes along the rim, but 0.69.0 used one offset for all of it, so
/// the chamfer was narrower than 1 on most of the rim.
///
/// Rebuilt, it is 1 wide on both faces everywhere. The volume is integrated from that alone, not read
/// from a build. Along the bar `z = L + x tan(25)` is the top, with `L = 20 / cos(25)`. At the angle `f`
/// around it the faces meet at `w`, where `cos(pi - w) = -sin(25) cos(f)`, so a chamfer of 1 touches
/// both at the feet of the point `r = tan(w / 2)` inside each. The straight lines between the feet
/// make the chamfer's face; the volume under it and under the rest of the top is 4412.79341.
///
/// The design opens as saved, the note says Bar came out differently, and Undo shows the new chamfer.
#[test]
fn a_chamfer_0_69_0_made_too_narrow_on_a_slanted_rim_gets_its_width() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-slanted-rim-width-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Bar", 4425.011391302964, 5)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Bar came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Bar", 4412.79341025, 5)]);
}

/// Body2's volume.
#[track_caller]
fn wedge_volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let wedge = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Body2").unwrap();
    wedge["volume_mm3"].as_f64().unwrap()
}

/// #38632's part. Body1 is an arm 10 high whose long side runs from (15, 0) to (95, 3), with a hole
/// of radius 1.5 along y at x = 88, z = 5, whose slanted mouth on that side is chamfered `mouth`.
/// Body2 is the strip x 35..95, y 0..4, z 4..6, less the arm: a long wedge, and the tongue of the
/// strip that stands in the hole and fills its mouth.
fn wedge_beside_a_mouth(mouth: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arm"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [15, 0], [95, 3], [95, 30], [0, 30], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Arm", "profiles": "all", "distance": 10, "operation": "new_body"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [88, 5], "radius": 1.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "profiles": "all", "distance": 70, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[86.5, 2.68125, 5]], "distance": mouth}));
    run(&mut s, "solid.box", json!({"corner": [35, 0, 4], "length": 60, "width": 4, "height": 2, "operation": "new_body"}));
    run(&mut s, "solid.combine", json!({"target": "Body2", "tools": ["Body1"], "operation": "cut", "keep_tools": true}));
    s
}

/// #38632: a chamfer along the wedge's lower long edge ends in the face that fills the chamfered
/// mouth. 0.70.0 refused it from 0.33 up, as larger than the faces allow.
///
/// The volumes are integrated from the part's shape, not read from a build. The mouth's face is made
/// of straight lines between its two rims. At the angle `f` round the hole, `q` is the cosine
/// between the side's normal `(-3, 80) / sqrt(6409)` and the direction out from the hole's axis, the
/// point `r = mouth (1 + q) / sqrt(1 - q^2)` inside both faces has its feet on them there, and a line
/// joins the feet. The wedge is 3 / 80 (80^2 - 20^2) / 2 * 2 = 225, the tongue 1.2625 * 5.519842 =
/// 6.968801 inside the hole's radius, and the rest fills the mouth: 232.104099 for a mouth of 0.25 and
/// 231.990580 for 0.1. A chamfer of `d` takes the corner `p + q < d` (`p` into the wedge from its
/// side, `q` up from its underside), from the strip's end at x = 35, or from y = 0 where the wedge is
/// thinner than `p`, to those lines carried on past the rim: 6.414256 for 0.5 and 16.372653 for 0.8
/// with a mouth of 0.25, and 16.424857 for 0.8 with 0.1.
#[test]
fn a_chamfer_ends_in_the_face_that_fills_a_chamfered_mouth() {
    for (mouth, size, want) in [(0.25, 0.3, 229.790_132), (0.25, 0.5, 225.689_843), (0.25, 0.8, 215.731_446), (0.1, 0.8, 215.565_723)] {
        let mut s = wedge_beside_a_mouth(mouth);
        run(&mut s, "solid.chamfer", json!({"body": "Body2", "edges": [[65, 1.875, 4]], "distance": size}));
        let got = wedge_volume(&mut s);
        assert!((got - want).abs() < 1e-4, "mouth {mouth}, chamfer {size}: {got} against {want}");
    }
}

/// #38632: `chamfer-into-a-bevelled-mouth-refused-0.70.0.sc`, saved by the 0.70.0 release CLI, is
/// [`wedge_beside_a_mouth`] with a mouth of 0.25 and `Bevel`, the wedge's chamfer, made 0.3 and then
/// 0.8, which 0.70.0 refused. The design opens as saved, the note says that it came out differently,
/// and Undo shows the chamfer, with the volume derived above.
#[test]
fn a_chamfer_into_a_chamfered_mouth_refused_by_0_70_0_builds_when_opened() {
    let whole = 232.104_099;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-into-a-bevelled-mouth-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((wedge_volume(&mut s) - whole).abs() < 1e-4, "shown as saved: {}", wedge_volume(&mut s));
    assert!(s.model.results.iter().any(|r| r.name == "Bevel" && r.error.is_some()), "0.70.0 refused the chamfer");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((wedge_volume(&mut s) - whole).abs() < 1e-4, "kept as saved: {}", wedge_volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((wedge_volume(&mut s) - 215.731_446).abs() < 1e-4, "rebuilt: {}", wedge_volume(&mut s));
}
