use super::*;

/// #38726: a cut 0.77.0 saved, a hole of radius 0.671 at 10.25 degrees to a rod of radius 0.897
/// that lies on a block, 1.9e-05 into its top. 0.77.0 kept the one loop in which their walls cross
/// with stretches of a second trace beside it: 31 edges, where the block's rim, the rod's and the
/// lens have 22. It opens as it was saved, the check says that it came out differently, and Undo
/// shows the rebuilt one. By hand: the block, 64 * 2.83486, and the rod above it, 8 long, less the
/// lens pi ov^2 sqrt(r R) / sin 10.25 = 4.9e-09, for ov how deep the hole goes.
#[test]
fn a_hole_that_just_clips_a_rod_0_77_0_saved_loses_its_doubled_crossing() {
    let measured = |s: &mut Session, want: f64, edges: usize, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < 1e-5, "{when}: {found}, {want}");
        // the volume is the same either way: the edges tell which body is shown
        let state = s.model.state();
        assert_eq!(state.bodies.iter().map(|b| b.body.edge_count()).collect::<Vec<_>>(), [edges], "{when}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cut-hole-clips-rod-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = 193.896983;
    measured(&mut s, volume, 31, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(said.contains("31 edges saved, 22 rebuilt"), "{said}");
    measured(&mut s, volume, 31, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, volume, 22, "rebuilt");
}
