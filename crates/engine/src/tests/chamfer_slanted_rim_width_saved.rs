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

/// #37799: [`notched_post`] with a slope of 0.4, chamfered here: 2.7828 comes off 581.882213.
#[test]
fn a_chamfer_on_a_notched_slanted_rim_has_its_size() {
    let mut s = notched_post(0.4);
    run(&mut s, "solid.chamfer", json!({"edges": [[4, 0, 12]], "body": "P", "distance": 0.5}));
    let got = volume(&mut s);
    assert!((got - 579.0994).abs() < 0.03, "{got}");
}

/// PROBE #38178, not for merging: the issue's post of radius 8.491. The issue's rim sum for the
/// chamfer is 1.160 (`d^2 sin(w) / 2` along the rim the notch leaves, good to about 2%); 0.663 is
/// removed. The captured output says what the station by station attempt failed with.
#[test]
fn probe_38178_a_notch_near_the_highest_point_of_a_slanted_rim() {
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
    assert!((removed - 1.160).abs() < 0.03, "removed {removed}");
}
