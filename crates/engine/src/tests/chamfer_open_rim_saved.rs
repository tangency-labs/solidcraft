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
