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
