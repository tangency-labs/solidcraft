use super::*;

/// A cup with a slot through its wall, the slot's outer edges chamfered by 4: the wall a cone from
/// radius 20 at the foot to radius 30 at the rim, 30 up, turned about Z with its seam at +X. The
/// slot is cut along +X (`turned`: along +Y, a quarter turn from the seam). Its left side leans
/// over the seam, which splits that side's edge at z 18.
fn chamfered_slot(s: &mut Session, turned: bool) {
    let at = |x: f64, y: f64, z: f64| if turned { json!([-y, x, z]) } else { json!([x, y, z]) };
    let across = at(0.0, 1.0, 0.0);
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [20, 0], [30, 30], [22, 30], [12, 3], [0, 3]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.revolve", json!({"sketch": "Profile", "axis": "y", "angle": "360 deg", "operation": "new", "body_name": "Cup"}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": across, "y_dir": [0, 0, 1]}, "name": "Slot"}));
    run(s, "sketch.line", json!({"points": [[3, 12], [13, 12], [25, 36], [-9, 36]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Slot", "distance": 40, "operation": "cut", "targets": ["Cup"]}));
    // the left side below and above the seam's crossing, the bottom, the right side
    let edges = [at(24.955, 1.5, 15.0), at(27.8388, -3.0, 24.0), at(22.6274, 8.0, 12.0), at(20.5609, 17.5, 21.0)];
    run(s, "solid.chamfer", json!({"edges": edges, "distance": 4}));
}

/// #35655: SolidCraft 0.70.0 saved `chamfered-slot-over-seam-0.70.0.sc` from the design above, the
/// slot over the seam. Its chamfer took 435.722 off the slotted cup (31216.184), where it took
/// 459.140 off the same cup with the slot a quarter turn from the seam. Now it takes 387.887 off
/// there. That change is not the seam's: since #38206 a chamfer between a cone and a flat measures
/// its distance on the cone.
///
/// The design opens as saved, the rebuild says it came out differently, and Undo shows the chamfer
/// the turned slot has.
#[test]
fn a_chamfered_slot_over_a_cups_seam_saved_by_0_70_0_opens_as_saved_and_says_it_differs() {
    let saved = 30780.461926222346;
    let near = |s: &mut Session, want: f64, what: &str| {
        let got = volume(s);
        assert!(rel(got, want) < 1e-9, "{what}: {got} against {want}");
    };
    let mut turned = Session::default();
    chamfered_slot(&mut turned, true);
    let want = volume(&mut turned);
    assert!((want - saved - 47.835).abs() < 1e-3, "the slot off the seam: {want}");
    let mut fresh = Session::default();
    chamfered_slot(&mut fresh, false);
    near(&mut fresh, want, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfered-slot-over-seam-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(&mut opened, saved, "shown as 0.70.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    near(&mut opened, saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(&mut opened, want, "rebuilt");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
