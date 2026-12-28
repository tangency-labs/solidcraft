use super::*;

/// The Midsurface sheet's faces, lowest first: `(z of the centroid, area)`.
fn sheet(s: &mut Session) -> Vec<(f64, f64)> {
    let listed = run(s, "model.faces", json!({"body": "Mid"}));
    let mut faces: Vec<(f64, f64)> =
        listed["faces"].as_array().unwrap().iter().map(|f| (f["centroid"][2].as_f64().unwrap(), f["area"].as_f64().unwrap())).collect();
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    faces
}

/// `midsurface-stepped-plate-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI: a plate
/// 100 x 60, 4 thick on one half and 2 on the other, flat underneath, with a Midsurface. The file
/// has no `steps` (the format's pending change `midsurface-steps.rs`), so it opens as each
/// thickness a wall of its own: 50 x 60 = 3000 mm² at z = 1 and at z = 2, nothing said and nothing
/// left unsaved. Edited to `connected`, the same stored pairs also give the face between the two
/// levels, 60 x 1 with its centroid at z = 1.5; on one level they are one face, 100 x 60 = 6000 at
/// z = 1, halfway through the thinner half since the halves cover as much. Undo takes each back.
#[test]
fn a_midsurface_of_a_stepped_plate_saved_by_0_72_0_reopens_apart_and_can_be_connected() {
    let near = |got: Vec<(f64, f64)>, want: &[(f64, f64)], what: &str| {
        let same = |((z, area), (at, of)): (&(f64, f64), &(f64, f64))| (z - at).abs() < 1e-6 && (area - of).abs() < 1e-5;
        assert!(got.len() == want.len() && got.iter().zip(want).all(same), "{what}: {got:?} against {want:?}");
    };
    let apart = [(1.0, 3000.0), (2.0, 3000.0)];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-stepped-plate-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(sheet(&mut opened), &apart, "shown as 0.72.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same sheets: {said:?}");
    near(sheet(&mut opened), &apart, "rebuilt");
    run(&mut opened, "timeline.edit", json!({"feature": "Midsurface1", "set": {"steps": "connected"}}));
    near(sheet(&mut opened), &[(1.0, 3000.0), (1.5, 60.0), (2.0, 3000.0)], "connected");
    run(&mut opened, "edit.undo", json!({}));
    near(sheet(&mut opened), &apart, "undone");
    run(&mut opened, "timeline.edit", json!({"feature": "Midsurface1", "set": {"steps": "one_level"}}));
    near(sheet(&mut opened), &[(1.0, 6000.0)], "on one level");
}
