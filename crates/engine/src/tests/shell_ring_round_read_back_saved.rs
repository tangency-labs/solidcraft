use super::*;

/// #44571: `shelled-ring-0.76.0.sc`, saved by SolidCraft 0.76.0, is a STEP file SolidCraft wrote,
/// imported: a quarter ring, the rectangle 25 <= r <= 200, −150 <= z <= 0 turned a quarter turn
/// about Z, its outer bottom edge rounded with radius 20 and shelled to walls of 10, open at one flat
/// end. Shell's inner round is in the file as a rational spline, and 0.76.0 read it as a torus the
/// kernel's check refused: the design holds the ring, and its import says the part needs repair.
///
/// The design is first shown as saved, with the import's warning. The body it holds is read through
/// the same reader as the file, so its round keeps its spline too, and the kernel's check of the
/// body passes (0.76.0's reading of it fails test 3). Rebuilt, the body passes the check, and the
/// ring is the same: 1259721.2836 mm³, the closed form that `step_export_bytes.rs` derives for it.
#[test]
fn a_shelled_ring_0_76_0_read_back_needing_repair_is_rebuilt_with_nothing_to_repair() {
    const VOLUME: f64 = 1_259_721.283_637_714;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-ring-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let ring = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "shelled-ring" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    // The kernel's check of the body as it is shown: "errors" where the part needs repair.
    let verdict = |s: &mut Session| run(s, "inspect.check_body", json!({"body": "shelled-ring"}))["verdict"].clone();
    let saved = ring(&mut s);
    assert!(rel(saved, VOLUME) < 1e-8, "shown as saved: {saved}");
    let warned = s.model.results.iter().any(|r| r.warning.as_deref().is_some_and(|w| w.contains("needs repair")));
    assert!(warned, "shown as saved: {:?}", s.model.results);
    assert_eq!(verdict(&mut s), "sound", "shown as saved");
    s.settle_recheck(true);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let warned = s.model.results.iter().any(|r| r.warning.as_deref().is_some_and(|w| w.contains("needs repair")));
    assert!(!warned, "rebuilt: {:?}", s.model.results);
    assert_eq!(verdict(&mut s), "sound", "rebuilt");
    let rebuilt = ring(&mut s);
    assert!(rel(rebuilt, VOLUME) < 1e-8, "rebuilt: {rebuilt}");
}
