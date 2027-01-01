use super::*;

/// The design of `pocket-mitre-seam-copy-0.69.0.sc`: a 40 × 40 × 20 plate (Plate), a 20 × 20
/// pocket 12 deep cut into it (Pocket), the pocket's rim edges at its inside corner `(10, 10, 20)`
/// rounded 3 mm (Rim), the plate moved by nothing (Move), and the mitre seam where the Rim's two
/// rounds meet rounded 1 mm alone, without its tangent chain (Seam).
fn pocket_seam_rounded_on_a_copy(s: &mut Session) {
    let seam = [9.121320343559642, 9.121320343559642, 19.121320343559642];
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 20, "body_name": "Plate", "name": "Plate"}));
    let pocket = json!({"corner": [10, 10, 8], "length": 20, "width": 20, "height": 20, "operation": "cut", "targets": ["Plate"], "name": "Pocket"});
    run(s, "solid.box", pocket);
    run(s, "solid.fillet", json!({"edges": [[20, 10, 20], [10, 20, 20]], "radius": "3", "body": "Plate", "name": "Rim"}));
    run(s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 0], "name": "Move"}));
    run(s, "solid.fillet", json!({"edges": [seam], "radius": "1", "tangent_chain": false, "body": "Plate", "name": "Seam"}));
}

/// The one body's volume, which must be one closed solid.
fn plate(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    assert!(m["body_count"] == 1 && body["closed"] == true, "{m}");
    body["volume_mm3"].as_f64().unwrap()
}

/// #34474 review: SolidCraft 0.69.0 saved `pocket-mitre-seam-copy-0.69.0.sc` from the design
/// above. 0.69.0 kept no rounds on record for a moved body, so the seam on the moved plate was
/// rounded as an edge of its own: one closed solid of 27120.68666370885 mm³ (its CLI measured it
/// when saving the fixture, with the default check after each feature, so this build takes the
/// saved model as it is). The moved plate now carries the Rim's
/// rounds, and the blend family's pending result version (`blend-moved-copy-keeps-its-rounds.txt`)
/// rebuilds the saved Seam once on open. The seam is between the carried rounds alone, so it is
/// taken with the rounds the plate was made by since the move (none), as 0.69.0 took it: the same
/// body, so the open says nothing and leaves nothing unsaved.
#[test]
fn a_pocket_mitre_seam_rounded_on_a_moved_copy_saved_by_0_69_0_rebuilds_as_saved() {
    let near = |v: f64, what: &str| assert!((v - 27120.68666370885).abs() <= 1e-6, "{what}: {v}, 0.69.0 saved 27120.68666370885");
    let mut fresh = Session::default();
    pocket_seam_rounded_on_a_copy(&mut fresh);
    near(plate(&mut fresh), "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pocket-mitre-seam-copy-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(plate(&mut opened), "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same body: {said:?}");
    near(plate(&mut opened), "rebuilt");
}
