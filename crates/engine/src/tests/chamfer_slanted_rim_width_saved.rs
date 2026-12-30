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
/// 0.8, which 0.70.0 refused. The design opens as saved, then shows the chamfer, with the volume
/// derived above, the note naming the step that builds now, and Undo shows it as saved.
#[test]
fn a_chamfer_into_a_chamfered_mouth_refused_by_0_70_0_builds_when_opened() {
    let whole = 232.104_099;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-into-a-bevelled-mouth-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((wedge_volume(&mut s) - whole).abs() < 1e-4, "shown as saved: {}", wedge_volume(&mut s));
    assert!(s.model.results.iter().any(|r| r.name == "Bevel" && r.error.is_some()), "0.70.0 refused the chamfer");
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Body2");
    assert!((wedge_volume(&mut s) - whole).abs() < 1e-4, "kept as saved: {}", wedge_volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((wedge_volume(&mut s) - 215.731_446).abs() < 1e-4, "rebuilt: {}", wedge_volume(&mut s));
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

/// A post of radius 4 along Z, cut off above the plane `z = 12 + slope y`, with a notch `x` in -2
/// to 0, `y` below -2, `z` above 5 across its rim.
fn notched_post(slope: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 4, "height": 20, "operation": "new", "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(
        &mut s,
        "sketch.line",
        json!({"sketch": "S", "points": [[-10, 12.0 - 10.0 * slope], [10, 12.0 + 10.0 * slope], [10, 40], [-10, 40]], "closed": true}),
    );
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.box", json!({"corner": [-2, -5, 5], "length": 2, "width": 3, "height": 30, "operation": "cut", "targets": ["P"]}));
    s
}

/// #37799: `chamfer-notched-slanted-rim-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// [`notched_post`] with a slope of 0.4 and a chamfer of 0.5 on what the notch leaves of the rim.
/// The rim is in pieces that meet at its highest point and at the post's seam. 0.69.0 used one
/// offset for all of them, and the chamfer took 1.698.
///
/// Without the notch, the volume is `192 pi`: the plane's slant adds as much on one side as it takes
/// on the other. The notch takes the integral of `7 + 0.4 y` over its part of the disk, 21.303576, so
/// 581.882213 is left.
///
/// A chamfer `d` takes, per length `ds` of rim, `d^2 sin(w) / 2`, where `w` is the angle between the
/// faces. At the angle `t` round the post, `sin(w) ds = 4 (1 + 0.16 cos^2 t) / sqrt(1.16) dt`. The
/// integral of `1 + 0.16 cos^2 t` is `F(t) = 1.08 t + 0.04 sin 2t`, and the notch takes `t` from 240
/// to 270 degrees, so `0.5 / sqrt(1.16) (F(2 pi) - 0.530846) = 2.903809`. The cross section's centre
/// is `d / 3` inside the post's wall, so it goes round 1/24 less than the rim: 2.7828, leaving
/// 579.0994. The two small ends at the notch are within the 0.03 allowed.
///
/// The design opens as saved, the note says P came out differently, and Undo shows the new chamfer.
#[test]
fn a_chamfer_0_69_0_made_too_small_on_a_notched_slanted_rim_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-notched-slanted-rim-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 580.1838486793797, 10)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = volume(&mut s);
    assert!((got - 579.0994).abs() < 0.03, "rebuilt: {got}");
}

/// The same notched rim square to the post keeps its chamfer. The post is `192 pi` and the notch
/// takes 25.570243, leaving 577.615546. The rim left is `2 pi - pi / 6` round, and the chamfer's
/// cross section of 0.125 goes round at radius `4 - 1 / 6`: 2.7598, leaving 574.8557.
#[test]
fn a_chamfer_on_a_notched_square_rim_keeps_its_size() {
    let mut s = notched_post(0.0);
    run(&mut s, "solid.chamfer", json!({"edges": [[4, 0, 12]], "body": "P", "distance": 0.5}));
    let got = volume(&mut s);
    assert!((got - 574.8557).abs() < 0.02, "{got}");
}

/// #37481: `chamfer-two-pin-rims-0.70.0.sc`, saved by SolidCraft 0.70.0, is a bar of radius
/// R = 12.224774050643182 and length 90 along X, two pins of radius r = 4.972966415941464
/// through its top (from the bar's axis to h = R + 12 above it, 40 apart), and both rims chamfered
/// 0.827 in one step. 0.70.0 used one offset for each whole rim, so both came out too small.
///
/// Before the chamfers the part is the bar and the pins outside it, pi R^2 90 + 2 (pi r^2 h - I),
/// where I, the part of a pin inside the bar, is the integral of sqrt(R^2 - y^2) over the pin's
/// disk, 929.70187: 44159.38534.
///
/// The chamfer's size held all round a rim: at the angle `t` about the pin, its section is the chord
/// between the feet, on the bar and on the pin, of the point `rho` outside both, where
/// `rho = 0.827 sqrt((1 + q) / (1 - q))` and `q` is the dot of the two walls' normals at the feet.
/// From the pin's axis that point is `((r + rho) cos t, (r + rho) sin t,
/// sqrt((R + rho)^2 - (r + rho)^2 sin^2 t))`, and its feet are straight towards each axis. The
/// volume between those chords, the bar and the pin, integrated round the rim, is 11.03872, so the
/// rebuilt part is 44159.38534 + 2 x 11.03872 = 44181.46278. As saved, the two rims add 14.5929
/// instead of 22.0774.
///
/// The design opens as saved, the note says P came out differently, and Undo shows the new chamfers.
#[test]
fn chamfers_0_70_0_made_too_small_on_two_pin_rims_get_their_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-two-pin-rims-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 44173.97819792422, 9)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", 44181.46278, 9)]);
}

/// #37799: [`notched_post`] with a slope of 0.4, chamfered here: 2.7828 comes off 581.882213.
#[test]
fn a_chamfer_on_a_notched_slanted_rim_has_its_size() {
    let mut s = notched_post(0.4);
    run(&mut s, "solid.chamfer", json!({"edges": [[4, 0, 12]], "body": "P", "distance": 0.5}));
    let got = volume(&mut s);
    assert!((got - 579.0994).abs() < 0.03, "{got}");
}

/// #38178: a post of radius 8.5 along Z, cut off above the plane that is 12 high on the axis and
/// rises by 0.3 towards `high` (a unit vector), with a notch 2.4 wide across its rim. The notch
/// lies towards (0.8, 0.6), its inner wall 7 from the axis and its floor at z = 6. The seam of the
/// post's wall lies in the notch, so what is left of the rim is split only at its highest point.
/// With it, a point in the middle of that rim, for the chamfer to pick.
fn post_notched_near_the_top(high: [f64; 2]) -> (Session, [f64; 3]) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 8.5, "height": 22, "operation": "new", "body_name": "P"}));
    let [a, b] = high;
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-50.0 * b, 50.0 * a, 0], "x_dir": [a, b, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 3], [30, 21], [30, 60], [-30, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 100, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 6], "x_dir": [0.8, 0.6, 0], "y_dir": [-0.6, 0.8, 0]}, "name": "N"}));
    run(&mut s, "sketch.line", json!({"points": [[7, -1.2], [17, -1.2], [17, 1.2], [7, 1.2]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "N", "distance": 50, "operation": "cut", "targets": ["P"]}));
    (s, [-6.8, -5.1, 12.0 - 0.3 * (6.8 * a + 5.1 * b)])
}

/// #38178: `chamfer-notch-near-the-top-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// [`post_notched_near_the_top`] with its highest point towards (0.6, 0.8), 16.3 degrees from the
/// middle of the notch, and a chamfer of 0.2 on what is left of the rim. 0.69.0 used one offset
/// for all of it, and the chamfer took 0.595.
///
/// The post is `867 pi` without the notch: the plane's slant adds as much on one side as it takes
/// on the other. The notch takes the integral of the height over its floor, 29.061499, so
/// 2694.699331 is left. The chamfer is [`CHAMFER_NEAR_THE_TOP`].
#[test]
fn a_chamfer_0_69_0_made_too_small_near_the_top_of_a_slanted_rim_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-notch-near-the-top-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 2694.1045942910355, 9)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = volume(&mut s);
    assert!((got - (2694.699331 - CHAMFER_NEAR_THE_TOP)).abs() < 0.001, "rebuilt: {got}");
}

/// What a chamfer of 0.2 takes from [`post_notched_near_the_top`] with the notch beside the
/// highest point, integrated from the definition alone, not read from a build.
///
/// At the angle `t` round the post, from the highest point, the faces meet at `w`, where
/// `cos(pi - w) = -0.3 cos(t) / sqrt(1.09)`. A chamfer of `d` touches both at the feet of the point
/// `d tan(w / 2)` inside each, and the straight lines between the feet make its face. The amount
/// is the height from that face up to the plane, integrated over the ring the feet bound, less the
/// part of the ring in the notch. The same sum gives the 4412.79341 of the bar above.
///
/// By hand: the cross section `d^2 sin(w) / 2` along the rim left is `0.02 * 8.5 / sqrt(1.09)`
/// times the integral of `1 + 0.09 sin(t)^2`, 6.281, so 1.0227. Its centre lies `d / 3` inside the
/// post's wall, which makes its way round 1/122 shorter: 1.0143.
const CHAMFER_NEAR_THE_TOP: f64 = 1.014_09;

/// #38178: the notch on either side of the rim's highest point, right on it, and 53 degrees from
/// it. The chamfer takes 1.01409, 1.01409, 1.01441, and 1.01181, all integrated as
/// [`CHAMFER_NEAR_THE_TOP`] is. In the first two, the piece of rim between the notch and the
/// highest point is shorter than the notch is wide. The other two show that the rest stays: with
/// the notch on the highest point the rim left is one edge, which 0.69.0 chamfers right too.
#[test]
fn a_chamfer_on_a_slanted_rim_has_its_size_wherever_the_notch_lies() {
    let cases = [([0.6, 0.8], CHAMFER_NEAR_THE_TOP), ([0.936, 0.352], CHAMFER_NEAR_THE_TOP), ([0.8, 0.6], 1.014_41), ([0.0, 1.0], 1.011_81)];
    let mut wrong = Vec::new();
    for (high, want) in cases {
        let (mut s, pick) = post_notched_near_the_top(high);
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": [pick], "body": "P", "distance": 0.2}));
        let removed = before - volume(&mut s);
        if (removed - want).abs() > 0.001 {
            wrong.push(format!("highest towards {high:?}: {removed} removed, not {want}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// #38178: the issue's own post of radius 8.491, whose notch lies 16 degrees from the rim's highest
/// point. A chamfer of 0.214 took 0.663. Integrated as [`CHAMFER_NEAR_THE_TOP`] is, it takes
/// 1.15963, and the issue expects 1.160.
#[test]
fn a_chamfer_beside_a_notch_near_the_highest_point_has_its_size() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 8.491, "height": 22.517922798717308, "operation": "new", "body_name": "P"}),
    );
    run(
        &mut s,
        "sketch.create",
        json!({"plane": {"origin": [-112.04580973158889, 87.05788985262956, 0.0], "x_dir": [0.6135503753039605, 0.7896555812278979, 0], "y_dir": [0, 0, 1]}, "name": "S"}),
    );
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[-70.946, -10.920320827981849], [70.946, 34.101773879588], [70.946, 175.993773879588], [-70.946, 175.993773879588]], "closed": true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 283.784, "operation": "cut", "targets": ["P"]}));
    run(
        &mut s,
        "sketch.create",
        json!({"plane": {"origin": [0, 0, 5.924696401751152], "x_dir": [0.8074614010595595, 0.5899204063252373, 0], "y_dir": [-0.5899204063252373, 0.8074614010595595, 0]}, "name": "N1"}),
    );
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[7.0449693269969025, -1.19759840762229], [16.982, -1.19759840762229], [16.982, 1.19759840762229], [7.0449693269969025, 1.19759840762229]], "closed": true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "N1", "distance": 101.80736024810385, "operation": "cut", "targets": ["P"]}));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[7.661903155156304, -3.6595520273669915, 12.16541024115538]], "body": "P", "distance": 0.214}));
    let removed = before - volume(&mut s);
    assert!((removed - 1.159_63).abs() < 0.001, "removed {removed}");
}

/// The loft of #39098: 10 high, from a circle of radius 10 to a 10 x 10 square with its middle at
/// (6, 0).
fn leaning_loft() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.line", json!({"points": [[1, -5], [11, -5], [11, 5], [1, 5], [1, -5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}], "operation": "new", "body_name": "P"}));
    s
}

/// #39098: a loft 10 high from a circle of radius 10 to a 10 x 10 square with its middle at (6, 0),
/// and a chamfer of 1 round its whole foot, picked by any of its four edges. It is 1 wide on both
/// faces all round, and nothing is said of its width; it was 0.33 wide where the walls lean least.
/// Two of the foot's edges are stored so that their first use runs against them, and got the
/// offsets of their far ends.
///
/// The triangle it takes has sides 1 and 1 at the angle `w = atan2(10, u)` between the wall and
/// the flat, `u = 10 - Q . n` for the foot's normal `n` and the square's point `Q` the wall runs to.
/// Its area `sin(w) / 2` along its centroid's way round, `(1 + cos w) / 3` inside the foot, is 26.44.
/// The walls bend a little across the foot, which is 1% of it.
#[test]
fn a_chamfer_round_a_leaning_lofts_foot_is_as_wide_as_asked() {
    for pick in [[9.210_609_940_028_85, 3.894_183_423_086_505, 0.0], [0.0, 10.0, 0.0], [-10.0, 0.0, 0.0], [0.0, -10.0, 0.0]] {
        let mut s = leaning_loft();
        let whole = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": [pick], "distance": 1, "tangent_chain": true}));
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{pick:?}: {:?}", s.model.results);
        let removed = whole - volume(&mut s);
        assert!((removed - 26.44).abs() < 0.3, "{pick:?}: {removed}");
    }
}

/// #39098: the foot of [`leaning_loft`] with its four edges named one by one, in each of their 24
/// orders. The same chamfer comes out every time: the 26.44 above. Named so that the edge at
/// (0, 10) came before the one at (10, 0) and that one before the one at (0, -10), it took 10.48.
#[test]
fn a_leaning_lofts_foot_chamfer_is_the_same_whatever_order_its_edges_are_named_in() {
    let picks = [[-10, 0, 0], [0, 10, 0], [10, 0, 0], [0, -10, 0]];
    let mut s = leaning_loft();
    let whole = volume(&mut s);
    let mut wrong = Vec::new();
    for order in 0..256 {
        let order = [order / 64, order / 16 % 4, order / 4 % 4, order % 4];
        if (0..4).any(|i| !order.contains(&i)) {
            continue;
        }
        let edges = order.map(|i| picks[i]);
        run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": 1, "tangent_chain": false}));
        let removed = whole - volume(&mut s);
        let quiet = s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none());
        if !quiet || (removed - 26.44).abs() > 0.3 {
            wrong.push(format!("{edges:?}: {removed}"));
        }
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// #39098: lofts from a circle to a square that stands beside it, so that the wall on the square's
/// far side is nearly upright, and an equal chamfer round the whole foot. It takes what the sum of
/// [`a_chamfer_round_a_leaning_lofts_foot_is_as_wide_as_asked`] gives, with `u = r - Q . n` over the
/// loft's height, to 3% for the walls' bend across the foot:
///
/// - r 10.112, a square of 11.98 at (-3.51, 4.949), 8.094 high, 1.248 wide: 40.516 mm³;
/// - r 9.599, a square of 7.318 at (5.759, 0), 22.039 high, 0.563 wide: 8.942 mm³.
#[test]
fn a_chamfer_round_a_loft_foot_under_an_upright_wall_is_as_wide_as_asked() {
    let foot = json!([[10.112, 0, 0], [0, -10.112, 0], [0, 10.112, 0], [-10.112, 0, 0]]);
    let one = json!([[9.183_850_103_987_245, -2.792_435_902_128_01, 0]]);
    let cases = [
        (10.112, 11.98, [-3.51, 4.949], 8.094, json!({"edges": foot, "distance": 1.248, "tangent_chain": false}), 40.516),
        (9.599, 7.318, [5.759, 0.0], 22.039, json!({"edges": one, "distance": 0.563, "tangent_chain": true}), 8.942),
    ];
    for (radius, side, middle, height, chamfer, want) in cases {
        let [x, y] = middle;
        let h = side / 2.0;
        let square = [[x - h, y - h], [x + h, y - h], [x + h, y + h], [x - h, y + h], [x - h, y - h]];
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": height}));
        run(&mut s, "sketch.line", json!({"points": square}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}], "operation": "new", "body_name": "P"}));
        let whole = volume(&mut s);
        run(&mut s, "solid.chamfer", chamfer);
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{radius}: {:?}", s.model.results);
        let removed = whole - volume(&mut s);
        assert!((removed - want).abs() < 0.03 * want, "{radius}: {removed}, not {want}");
    }
}

/// #39098: `chamfer-round-a-loft-foot-0.72.0.sc`, saved by the 0.72.0 release CLI, is
/// [`leaning_loft`] with a chamfer of 1 picked at (0, 10, 0), which 0.72.0 made 0.33 wide at its
/// narrowest. It opens as saved, the note says that P came out differently, and Undo shows the
/// chamfer as wide as asked, which takes the 26.44 of
/// [`a_chamfer_round_a_leaning_lofts_foot_is_as_wide_as_asked`].
#[test]
fn a_chamfer_0_72_0_made_too_narrow_round_a_loft_foot_gets_its_width() {
    let whole = volume(&mut leaning_loft());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-round-a-loft-foot-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - 1_967.461_706).abs() < 1e-5, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!((kept - saved).abs() < 1e-9, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let removed = whole - volume(&mut s);
    assert!((removed - 26.44).abs() < 0.3, "rebuilt: {removed}");
}
