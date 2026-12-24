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

/// #38005: `loft-foot-chamfer-square-0.71.0.sc`, saved by SolidCraft 0.71.0, is a loft from a circle
/// of radius 10 to a square of side 10, 10 above it, with a chamfer of 1 round its foot. 0.71.0 made
/// the chamfer 0.83 wide on the flat face at the square's corners, so 257.902 mm² of that face were
/// left.
///
/// With the width at 0.992 to 1.006 all round (worked out beside the kernel's test
/// `a_loft_foot_chamfer_is_as_wide_as_asked_at_the_polygons_corners`) what is left lies between the
/// circles of radius 8.994 and 9.008.
///
/// The design opens as saved, the note says A came out differently, and Undo shows the new chamfer.
#[test]
fn a_chamfer_0_71_0_made_too_narrow_at_a_loft_foots_corners_gets_its_width() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-foot-chamfer-square-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let bottom = |s: &mut Session| -> f64 {
        let found = run(s, "model.select", json!({"kind": "face"}));
        let down = |f: &&Value| f["normal"][2].as_f64().is_some_and(|z| z < -0.999);
        found["matches"].as_array().unwrap().iter().filter(down).map(|f| f["area"].as_f64().unwrap()).sum()
    };
    let shown = bottom(&mut s);
    assert!((shown - 257.9021).abs() < 1e-3, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = bottom(&mut s);
    assert!((kept - 257.9021).abs() < 1e-3, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = bottom(&mut s);
    assert!((8.994_f64 * 8.994 * std::f64::consts::PI..9.008 * 9.008 * std::f64::consts::PI).contains(&rebuilt), "rebuilt: {rebuilt}");
}
