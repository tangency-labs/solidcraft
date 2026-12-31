use super::*;

/// #42082: `conic-profile-member-0.74.0.sc`, saved by SolidCraft 0.74.0, holds one frame member,
/// `Rail`, 200 mm long along the line y = 100 of the XY plane, anchored at the centroid of its profile
/// sketch: the conic from (0, 0) to (40, 0) with control (20, 18) and weight 100, closed by its chord.
/// 0.74.0 took that centroid from even steps of the conic's parameter, at 6.9495 mm above the chord,
/// so the member's centre of mass is 0.954 mm below the line.
///
/// Opened, the rebuild says the member came out differently and keeps the saved one. Undo shows the
/// rebuilt member: the profile's exact centroid, 5.9954 mm above the chord (`frame::tests` derives
/// it from the hyperbola the conic is), lies on the line, so the centre of mass is (100, 100, 0).
/// The volume stays the profile's area times 200 mm.
#[test]
fn a_member_0_74_0_anchored_at_a_heavy_conics_centroid_is_rebuilt_with_its_centre_on_the_line() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/conic-profile-member-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let rail = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "Rail" && bodies[0]["closed"] == true, "{m}");
        let centre: Vec<f64> = bodies[0]["center_of_mass"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        (centre, bodies[0]["volume_mm3"].as_f64().unwrap())
    };
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Rail came out differently") && said.contains("Undo"), "{said}");
    let (saved, saved_volume) = rail(&mut s);
    assert!((saved[2] + 0.954_017_588).abs() < 1e-6, "kept as saved: {saved:?}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (rebuilt, volume) = rail(&mut s);
    assert!((rebuilt[0] - 100.0).abs() < 1e-6 && (rebuilt[1] - 100.0).abs() < 1e-6 && rebuilt[2].abs() < 1e-6, "{rebuilt:?}");
    assert!(rel(volume, saved_volume) < 1e-9, "{volume} against {saved_volume}");
}
