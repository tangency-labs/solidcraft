use super::*;

/// The design of `midsurface-rounded-plate-0.69.0.sc` (#24333): a 100 x 60 x 4 plate (Plate), its
/// four corners rounded 2 (Corners) and then its top edge rounded 1 (Top), and a Midsurface of it
/// with `include_review_pairs` (Mid), since 0.69.0 left the plate's one pair for review and
/// refused the default build.
fn rounded_plate_midsurface(s: &mut Session) {
    run(s, "solid.box", json!({"length": 100, "width": 60, "height": 4, "body_name": "Plate"}));
    run(
        s,
        "solid.fillet",
        json!({"body": "Plate", "radius": 2, "edges": [[0, 0, 1.5], [100, 0, 1.5], [0, 60, 1.5], [100, 60, 1.5]], "name": "Corners"}),
    );
    run(s, "solid.fillet", json!({"body": "Plate", "radius": 1, "edges": [[50, 0, 4], [50, 60, 4], [0, 30, 4], [100, 30, 4]], "name": "Top"}));
    run(s, "surface.midsurface", json!({"body": "Plate", "body_name": "Mid", "name": "Mid", "include_review_pairs": true}));
}

/// The Midsurface sheet's faces: `(area, z of the centroid)`.
fn sheet(s: &mut Session) -> Vec<(f64, f64)> {
    let listed = run(s, "model.faces", json!({"body": "Mid"}));
    listed["faces"].as_array().unwrap().iter().map(|f| (f["area"].as_f64().unwrap(), f["centroid"][2].as_f64().unwrap())).collect()
}

/// #33954: SolidCraft 0.69.0 saved `midsurface-rounded-plate-0.69.0.sc` from the design above.
/// Its sheet pairs the plate's top and bottom planes, halfway at `z = 2`, over the top plane's
/// outline: the plate inset by the top round's 1, `98 x 58`, with its corners rounded `2 - 1 = 1`,
/// so `98 * 58 - (4 - pi) = 5683.14159...` (0.69.0 built it with an "unchecked" warning, its CLI
/// measured that area). This build tests the ray past the distant blend faces (the make and
/// offset families' pending result versions, `*-midsurface-distant-blend-pairs.txt`, and the
/// Midsurface fingerprint salt), so the saved Midsurface is rebuilt once on open. The pair is the
/// same, now high confidence, and builds the same sheet, so the open says nothing, leaves nothing
/// unsaved, and the design built fresh here has the same one face.
#[test]
fn a_midsurface_of_a_rounded_plate_saved_by_0_69_0_reopens_with_the_same_sheet() {
    let want = 98.0 * 58.0 - (4.0 - PI);
    let near = |got: Vec<(f64, f64)>, what: &str| {
        assert!(got.len() == 1 && rel(got[0].0, want) < 1e-9 && (got[0].1 - 2.0).abs() < 1e-9, "{what}: {got:?} against {want} at z = 2");
    };
    let mut fresh = Session::default();
    rounded_plate_midsurface(&mut fresh);
    near(sheet(&mut fresh), "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-rounded-plate-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(sheet(&mut opened), "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same sheet: {said:?}");
    near(sheet(&mut opened), "rebuilt");
}
