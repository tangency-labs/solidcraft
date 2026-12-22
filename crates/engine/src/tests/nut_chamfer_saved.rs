use super::*;

/// #36333: SolidCraft 0.69.0 saved `hex-prism-nut-chamfer-0.69.0.sc` from the issue's
/// `prism-axis-at-origin.json`: the hexagonal prism, 16 across its flats and 12 long along X,
/// less a cone ring revolved about the X axis through the origin that cuts its six corners at
/// one end. 0.69.0 built it (2655.983705552186 mm³ by its CLI when saving the fixture); the
/// same cut with the axis origin at (50, 0, 0) failed. This build reads the flats lying a hair
/// inside the ring's rim as one touch at every origin (the boolean family's pending result
/// version, `boolean-line-a-hair-inside-a-rim.txt`), so the saved cut is rebuilt once on open
/// and gives the same body: the closed form 2655.983705552185 of `solidcore-ops`'s
/// `hex_prism_less_cone_ring_volume`. The open says nothing and leaves nothing unsaved.
#[test]
fn a_nut_chamfer_saved_by_0_69_0_reopens_unchanged() {
    let want = 2655.983_705_552_185;
    let volume = |s: &mut Session, what: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{what}: {m}");
        let v = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!(rel(v, want) < 1e-9, "{what}: {v} vs {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hex-prism-nut-chamfer-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    volume(&mut opened, "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same body: {said:?}");
    volume(&mut opened, "rebuilt");
}
