//! Patches saved by 0.69.0 and rebuilt: one on a loop of a 3D sketch stays on its loop (#36574), and a three-sided one
//! takes its shape from the hole, not from the order of the picks (#33730).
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

/// `patch-prism-pole-0.69.0.sc`, saved by SolidCraft 0.69.0: a 2 mm prism on the right triangle (0, 0), (10, 0),
/// (0, 10), its top removed, patched again g1 with a crown of 0.25 (`Patch1`) and stitched.
///
/// The prism mirrors in the plane x = y, so with the patch's pole at the right angle the solid does too, and its centre
/// of mass has x = y. 0.69.0 put the pole at the start of the edge picked last, here an acute corner.
#[test]
fn a_three_sided_patch_saved_by_0_69_0_rebuilds_the_same_for_every_pick_order() {
    #[track_caller]
    fn measured(s: &mut Session) -> (f64, [f64; 2]) {
        let m = run(s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        let centre = &body["center_of_mass"];
        (body["volume_mm3"].as_f64().unwrap(), [centre[0].as_f64().unwrap(), centre[1].as_f64().unwrap()])
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-prism-pole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // The volume the file was saved with.
    let saved = 297.567_666_511_169_25;
    let (volume, [x, y]) = measured(&mut s);
    assert!(rel(volume, saved) < 1e-9 && (x - y).abs() > 0.1, "shown as saved: {volume} at {x}, {y}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(measured(&mut s).0, saved) < 1e-9, "kept as saved");

    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (rebuilt, [x, y]) = measured(&mut s);
    assert!((x - y).abs() < 1e-6, "rebuilt: {x}, {y}");
    let (a, b, c) = ([5.0, 0.0, 2.0], [5.0, 5.0, 2.0], [0.0, 5.0, 2.0]);
    for edges in [[a, b, c], [b, c, a], [c, a, b], [a, c, b], [b, a, c], [c, b, a]] {
        let params = json!({"edges": edges, "continuity": "g1", "crown": 0.25});
        run(&mut s, "timeline.redefine", json!({"feature": "Patch1", "command": "surface.patch", "params": params}));
        let (volume, [x, y]) = measured(&mut s);
        assert!(rel(volume, rebuilt) < 1e-6 && (x - y).abs() < 1e-6, "{edges:?}: {volume} at {x}, {y}");
    }
}
