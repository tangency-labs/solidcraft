use super::*;

/// The Plate's volume, faces and edges.
fn plate(s: &mut Session) -> (f64, u64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert_eq!(b["name"], "Plate", "{m}");
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap(), b["edges"].as_u64().unwrap())
}

/// #19255: `pocket-near-spline-corner-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 2 thick
/// part (`Part`) whose outline is eight cubic pieces closed at (2, 0), and a round pocket (`Pocket`)
/// of radius 0.145 about (1.85498, 0) cut 1 deep from its bottom face. The rim crosses the last piece
/// twice, 9.4e-3 and 6.8e-4 from the corner. The parameter Depth turned the cut from -1, clear of the
/// part, to 1, which 0.69.0 refused, and it saved the part whole.
///
/// A cubic piece adds `(6 p0×p1 + 3 p0×p2 + p0×p3 + 3 p1×p2 + 3 p1×p3 + 6 p2×p3) / 20` to the
/// outline's area (Green's theorem), 9.389905638349873 in all. The pocket takes the disc less the lens
/// of it outside the outline. By the same theorem about the pocket's centre, between the crossings at
/// t = 0.99450896850 and 0.99960021114 of the last piece, the lens is `r² Δφ / 2 - ∫ (x y' - y x') / 2 dt`
/// = 3.406e-7. The sliver of the part between the second crossing and the corner, 6.7e-9, is 2e-5
/// thick at most, so its walls may be taken for one: 1e-8 allows for it.
///
/// The design opens as saved, the rebuild says the pocket builds now and shows it, and Undo shows it as saved.
#[test]
fn a_pocket_near_a_spline_corner_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let whole = 2.0 * 9.389_905_638_349_873;
    let cut = whole - (std::f64::consts::PI * 0.145 * 0.145 - 3.406_112e-7);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pocket-near-spline-corner-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let refused = |s: &Session| s.model.results.iter().find(|r| r.name == "Pocket").unwrap().error.is_some();
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - whole).abs() < 1e-9, "shown as saved: {}", volume(&mut s));
    assert!(refused(&s), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!refused(&s), "it builds now: {:?}", s.model.results);
    crate::tests::rebuilt_then_undone(&mut s, &said, "Part");
    assert!((volume(&mut s) - whole).abs() < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let rebuilt = volume(&mut s);
    assert!((rebuilt - cut).abs() < 1e-8, "rebuilt: {rebuilt} against {cut}");
}

/// `patterned-holes-lug-notch-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// a 60 x 60 x 5 plate (`Base`), a hole of radius 2 through it at (10, 10) (`Hole`) patterned 3 x 3
/// at 20 (`Holes`), a 20 x 30 x 10 lug joined at x 50 to 70, y 15 to 45 (`Lug`, half over the
/// plate, refilling half of the hole at (50, 30)), and a 30 x 10 x 3 notch cut from z 3 across the
/// plate's edge at y 25 to 35 (`Notch`, through the hole at (10, 30)). Its volume is
/// 18000 - 9·20π + 4500 + 10π - (400 - 8π) = 22100 - 162π, with 25 faces and 72 edges.
///
/// The plane and cone gap certification (the `*-analytic-plane-cone-enclosures.txt` pending files)
/// rebuilds the cylinder cuts and planar trims once on open, and leaves every decision as it was. So
/// the rebuild is the same body: the same volume, faces and edges, and nothing to say or save.
#[test]
fn a_patterned_cylinder_cut_and_planar_trims_0_69_0_saved_rebuild_the_same() {
    use std::f64::consts::PI;
    let exact = 22100.0 - 162.0 * PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patterned-holes-lug-notch-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    let saved = plate(&mut s);
    assert!(rel(saved.0, exact) < 1e-9 && (saved.1, saved.2) == (25, 72), "as 0.69.0 saved it: {saved:?}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    let rebuilt = plate(&mut s);
    assert!(rel(rebuilt.0, exact) < 1e-9 && (rebuilt.1, rebuilt.2) == (25, 72), "rebuilt: {rebuilt:?}");
}

/// `spline-plate-flush-cut-0.69.0.sc`, saved by SolidCraft 0.69.0: the plate of #36480 (2 thick,
/// between y 3 and a cubic spline that runs along y = 0 in two places), cut by a box with a face on
/// y = 0 (`Trim`), then a hole of diameter 1 through its top face (`Bore`, feature 5; `Trim` is 4). The higher-order contact
/// change (#35153, the `*-ssi-higher-order-contact.txt` pending files) rebuilds the cut on open: it
/// must give the saved body again, not a refusal, and so must building it anew. The volume is the plate's area above y = 0,
/// 40 + 29/240 less 1.8391885473894636 (integrals of the cubic pieces), twice, less π/2.
#[test]
fn a_spline_plate_cut_flush_0_69_0_saved_rebuilds_the_same() {
    let exact = 2.0 * (40.0 + 29.0 / 240.0 - 1.839_188_547_389_463_6) - std::f64::consts::FRAC_PI_2;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spline-plate-flush-cut-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = plate(&mut s);
    assert!(rel(saved.0, exact) < 1e-7 && (saved.1, saved.2) == (8, 18), "as 0.69.0 saved it: {saved:?}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "nothing to say: {said:?}");
    for suppressed in [true, false] {
        run(&mut s, "timeline.suppress", json!({"feature": 4, "suppressed": suppressed}));
    }
    let rebuilt = plate(&mut s);
    assert!(rel(rebuilt.0, exact) < 1e-7 && (rebuilt.1, rebuilt.2) == (8, 18), "rebuilt: {rebuilt:?}");
}
