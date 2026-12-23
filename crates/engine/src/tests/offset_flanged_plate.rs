//! Offset Face on the top of a plate with a flange: the bend's inside round follows the top down
//! and its outside round stays.

use super::*;

/// The volume of the only body and its number of faces.
fn sheet(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
}

/// `offset-flanged-plate-0.69.0.sc`, saved by SolidCraft 0.69.0: an 80 x 50 plate of 2.5 mm sheet
/// with a 15 mm flange on its long edge, bent with 2.5 mm inside, its top moved in by 1 mm. It
/// opens as it was. The top and the inside round go down together, over the 47.5 mm from the
/// plate's far edge to the flange's inside, so a move by `d` takes off `80 * 47.5 * d`. By 2 mm
/// it was refused ("its offset's loops cross"); it leaves 12178.0972 - 7600 = 4578.0972 mm³, and
/// the bend's two rounds, whose names later features keep.
#[test]
fn the_top_of_a_flanged_plate_from_0_69_0_moves_in_by_most_of_its_thickness() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-flanged-plate-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    let round = |r: f64, turn: f64| turn * std::f64::consts::PI / 4.0 * r * r;
    let whole = 80.0 * (2.5 * 45.0 + round(5.0, 1.0) - round(2.5, 1.0) + 2.5 * 10.0);
    let at = |s: &mut Session, d: f64| {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{d}: {errors:?}");
        let (volume, faces) = sheet(s);
        let want = whole - 80.0 * 47.5 * d;
        assert!(rel(volume, want) < 1e-6 && faces == 10, "{d}: {volume} with {faces} faces, against {want}");
    };
    at(&mut s, 1.0);
    for d in [2.0, 2.25, 0.5, 1.0] {
        run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -d}}));
        at(&mut s, d);
    }
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -2}}));
    let (volume, _) = sheet(&mut s);
    assert!((volume - 4578.097).abs() < 1e-3, "{volume}");
}
