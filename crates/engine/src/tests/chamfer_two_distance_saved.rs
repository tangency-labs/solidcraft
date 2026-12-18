use super::*;

/// The design of `chamfer-two-distance-inclined-hole-0.67.0.sc`: a 40 x 40 x 10 plate cut by a
/// hole of radius 5 leaning 30 degrees, its closed rim on the top chamfered 1 on the top (the
/// face facing up) and 0.8 on the hole's wall. The rim's wedge runs from 60 to 120 degrees.
fn inclined_hole_chamfered(s: &mut Session) {
    let (sn, cs) = (0.5_f64, 3f64.sqrt() / 2.0);
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [-15.0 * sn, 0, -15.0 * cs], "axis": [sn, 0, cs], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[0, 5.0, 0]], "distance": 1, "distance2": 0.8}));
}

/// T-7073: SolidCraft 0.67.0 saved `chamfer-two-distance-inclined-hole-0.67.0.sc` from the design
/// above, when a chamfer by two distances on a closed rim kept one pair of offsets taken at one
/// wedge (the plate's volume then was 15087.72649724808 mm3). This build holds both setbacks at
/// every station (the blend family's pending result version,
/// `blend-two-distance-chamfer-stationwise.txt`), so the saved chamfer is
/// not this build's result: opened, it is shown as saved, the rebuild says the plate came out
/// differently and keeps it, and Undo shows it rebuilt, as the design built fresh here.
#[test]
fn a_two_distance_rim_chamfer_saved_by_0_67_0_says_it_came_out_differently() {
    let saved_volume = 15087.72649724808;
    let mut fresh = Session::default();
    inclined_hole_chamfered(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-4, "held at every station, the chamfer differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-two-distance-inclined-hole-0.67.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}
