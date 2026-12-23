use super::*;

/// The design of `chamfer-open-rim-inclined-hole-0.67.0.sc`: a 40 x 40 x 10 plate cut by a hole
/// of radius 5 leaning 30 degrees, a box cut 3 deep from the top across the rim where the hole's
/// side splits it (x > -3.7, y > -0.6), and the rim's open arc left on the top, one edge from
/// about 130 to 353 degrees round the hole, chamfered 1. Along the arc the wedge varies between
/// 60 and 120 degrees.
fn open_inclined_rim_chamfered(s: &mut Session) {
    let (sn, cs) = (0.5_f64, 3f64.sqrt() / 2.0);
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [-15.0 * sn, 0, -15.0 * cs], "axis": [sn, 0, cs], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.box", json!({"corner": [-3.7, -0.6, -3], "length": 23.7, "width": 20.6, "height": 3, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[-5.0 / cs / 2f64.sqrt(), -5.0 / 2f64.sqrt(), 0]], "distance": 1}));
}

/// T-7073: SolidCraft 0.67.0 saved `chamfer-open-rim-inclined-hole-0.67.0.sc` from the design
/// above, when an equal chamfer on a single open edge kept one offset taken at one wedge (the
/// plate's volume then was 13742.096760314786 mm3). This build holds its setback at every
/// station (the blend family's pending result version, `blend-open-chamfer-stationwise.txt`),
/// so the saved chamfer is not this build's result: opened, it is shown as saved, the rebuild
/// says the plate came out differently and keeps it, and Undo shows it rebuilt, as the design
/// built fresh here.
#[test]
fn an_open_rim_chamfer_saved_by_0_67_0_says_it_came_out_differently() {
    let saved_volume = 13742.096760314786;
    let mut fresh = Session::default();
    open_inclined_rim_chamfered(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-4, "held at every station, the chamfer differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-open-rim-inclined-hole-0.67.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// The volume of a cylinder of radius `r` and height `h` about Z, standing on z = 0, with
/// everything past the plane `x = x0 + m z` cut off, where the plane leaves the cylinder below
/// its top. At the height z the part is the disc's share with `x < t`, `t = x0 + m z`, of the area
/// `A(t) = r^2 (pi / 2 + asin(t / r)) + t sqrt(r^2 - t^2)`, whose integral over t is
/// `t A(t) + 2/3 (r^2 - t^2)^1.5`. From `t = r` up the disc is whole.
fn cut_cylinder(r: f64, h: f64, x0: f64, m: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let summed = |t: f64| {
        let half = (r * r - t * t).max(0.0).sqrt();
        t * (r * r * (pi / 2.0 + cad_geom::det::asin(t / r)) + t * half) + 2.0 / 3.0 * half * half * half
    };
    (summed(r) - summed(x0)) / m + pi * r * r * (h - (r - x0) / m)
}

/// #38168: `chamfer-no-room-under-the-top-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cylinder of
/// radius 14.54 and height 22.36 with a slanted cut that leaves its wall 0.003 below the top, and
/// a chamfer of 0.432 on the slanted edge. 0.69.0 took 29.647 off, where a chamfer of that size
/// takes 5.583: it used one offset for the whole edge, 0.432 at its highest point and 1.47 at its
/// ends. There is no room on the wall for the chamfer, so it is refused.
///
/// The design opens as saved, the note says B came out differently, and Undo shows the cylinder
/// without the chamfer, with the reason on the chamfer.
#[test]
fn a_chamfer_0_69_0_made_too_wide_under_the_top_is_kept_and_its_refusal_said() {
    let plain = cut_cylinder(14.54, 22.36, -2.532, 0.7636);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-no-room-under-the-top-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 10914.546907013364;
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - plain).abs() < 1e-3, "rebuilt: {} against {plain}", volume(&mut s));
    let refused = s
        .model
        .results
        .iter()
        .any(|r| r.name == "Chamfer1" && r.error.as_deref().is_some_and(|e| e.contains("larger than the faces beside its edges allow")));
    assert!(refused, "{:?}", s.model.results);
}
