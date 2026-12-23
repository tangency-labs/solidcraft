//! A Patch on one loop of a 3D sketch, saved by 0.69.0, stays on its loop (#36574).
use super::*;

/// `patch-plate-plug-0.69.0.sc`, saved by SolidCraft 0.69.0: a 40 mm square and a circle of radius 5
/// in it, made of two arcs, in one 3D sketch, and a patch on each loop: `Plate` on the square with its hole (loop 0)
/// and `Plug` on the circle (loop 1).
///
/// 0.69.0 patched the arcs' display samples, so both areas change a little when the patches are rebuilt with the
/// exact arcs: 40² − 25π and 25π. Each must stay on its own loop.
#[test]
fn a_patch_saved_by_0_69_0_stays_on_its_loop() {
    #[track_caller]
    fn holds(s: &mut Session, when: &str, want: [(&str, f64); 2]) {
        let m = run(s, "inspect.measure", json!({}));
        let got: Vec<(&str, f64)> =
            m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap(), b["area_mm2"].as_f64().unwrap())).collect();
        let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && rel(g.1, w.1) < 1e-9));
        assert!(same, "{when}: {got:?} against {want:?}");
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-plate-plug-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 1_521.480_882_683_571_7), ("Plug", 78.519_117_316_428_12)];
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved);

    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let disc = 25.0 * std::f64::consts::PI;
    let exact = [("Plate", 1600.0 - disc), ("Plug", disc)];
    holds(&mut s, "rebuilt", exact);
    run(&mut s, "timeline.redefine", json!({"feature": "PlatePatch", "command": "surface.patch", "params": {"sketch": "A", "profiles_3d": [0]}}));
    holds(&mut s, "after an edit of the patch", exact);
}

/// `patch-uneven-hole-refused-0.69.0.sc`, saved by the 0.69.0 release CLI: a sheet with an arc of
/// 100 rising 1.886 extruded 100, a hole of radius 17.885 trimmed in it, and a G1 `Patch1` of the
/// hole, which 0.69.0 refused (#38015). This build fills it: the design opens as saved, the note
/// says that it came out differently, and Undo shows the fill.
///
/// The sheet is the cylinder of radius R = (50² + 1.886²) / (2 · 1.886) = 663.721. The part of it
/// over a disc of radius r across its axis has the area ∫∫ R / √(R² − x²), which is
/// π r² (1 + r² / (8 R²)) to the fourth order in r / R: 1005.00. A G1 fill lies within 0.02 of
/// the sheet, so its area is within 0.1 of that.
#[test]
fn an_uneven_hole_s_patch_refused_by_0_69_0_is_filled_when_opened() {
    #[track_caller]
    fn area(s: &mut Session, body: &str) -> Option<f64> {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == body).and_then(|b| b["area_mm2"].as_f64())
    }
    let (r, radius) = (17.885_f64, (2500.0 + 1.886 * 1.886) / (2.0 * 1.886));
    let want = std::f64::consts::PI * r * r * (1.0 + r * r / (8.0 * radius * radius));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-uneven-hole-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(area(&mut s, "Fill"), None, "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert_eq!(area(&mut s, "Fill"), None, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = area(&mut s, "Fill").unwrap();
    assert!((got - want).abs() < 0.1, "{got} against {want}");
}
