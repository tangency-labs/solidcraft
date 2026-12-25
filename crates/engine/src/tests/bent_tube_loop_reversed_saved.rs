use super::*;

/// #34575: `bent-tube-loop-reversed-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported STEP file:
/// a tube with walls of radius 8 and 5, bent through two quarter circles of radius 30, with the loop of
/// its first bend's inner wall written the wrong way round. 0.69.0 read that wall as the rest of its
/// torus, so the design holds a closed solid of 26387.12 mm³.
///
/// The design is first shown as saved. Rebuilt, it's the tube: by Pappus its ring's area
/// `π (8² − 5²)` times its centre line's length `30 π`, 11547.437 mm³.
#[test]
fn a_bent_tube_0_69_0_read_with_the_rest_of_its_torus_is_rebuilt_as_the_tube() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bent-tube-loop-reversed-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let tube = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "tube" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = tube(&mut s);
    assert!(rel(saved, 26387.120515303566) < 1e-6, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("tube came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = tube(&mut s);
    assert!(rel(rebuilt, PI * (64.0 - 25.0) * 30.0 * PI) < 1e-6, "{rebuilt}");
}
