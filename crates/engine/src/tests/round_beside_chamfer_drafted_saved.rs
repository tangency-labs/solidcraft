use super::*;

/// Opens a saved design of one body with 26 faces and `want` mm³, rechecks it and rebuilds it: the body stays
/// as it was saved, and nothing is said about it.
fn rebuilds_the_same(file: &str, want: f64) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let (volume, faces) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
        assert!(rel(volume, want) < 1e-9 && faces == 26, "{when}: {volume}, {faces} faces");
    };
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    holds(&mut s, "after the recheck");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
    s
}

/// `round-beside-chamfer-drafted-0.69.0.sc`, saved by the SolidCraft 0.69.0 release CLI, is #38700's plate
/// `T`, 100 x 70 x 8 with a draft of -0.25 degrees: its uprights rounded 5, its top rim chamfered 0.8 and the
/// edge between the chamfer and the wall rounded 0.36. 0.70.0 refused that round. Rebuilt, it is the same
/// solid with the same 26 faces, so nothing is said about it.
///
/// The volume is 0.69.0's own; what the round takes off is derived at the kernel's test
/// `a_small_round_beside_a_chamfer_on_a_slightly_drafted_prism_builds`.
#[test]
fn a_round_beside_a_chamfer_on_a_drafted_plate_saved_by_0_69_0_rebuilds_the_same() {
    rebuilds_the_same("round-beside-chamfer-drafted-0.69.0.sc", 55_674.540_318_236);
}

/// `round-beside-chamfer-drafted-0.71.0.sc`, saved by the SolidCraft 0.71.0 release CLI, is another such plate,
/// `A`, whose round 0.71.0 builds. It has to stay that round: made the way #38700's is made, its edges move by
/// up to 5e-4 mm, and the shell of 1.0585, open at the top, that 0.71.0 builds on it is refused.
///
/// The shell's room has walls 1.0585 from the plate's, 24.584 x 17.2088 (half sizes) at the bottom and drafted
/// 0.25 degrees, corners of 4.79 - 1.0585, and the chamfer's offset cuts 0.929 + (sqrt(2) - 1) 1.0585 off its
/// top rim both ways: 12_133.5 mm³, within 0.5 % for the cut's and the small round's own offsets.
///
/// The plate's volume is 0.71.0's own. "Certify geometry" is off for the shell, as by default in the app: with it
/// on, 0.71.0 refuses this shell too.
#[test]
fn a_round_beside_a_chamfer_on_a_drafted_plate_saved_by_0_71_0_rebuilds_the_same() {
    solidcraft_kernel::rigor::following_designs(rebuilds_and_shells);
}

fn rebuilds_and_shells() {
    let plate = 15_318.160_208_778;
    let mut s = rebuilds_the_same("round-beside-chamfer-drafted-0.71.0.sc", plate);
    run(&mut s, "solid.shell", json!({"faces": [[0.0, 0.0, 9.181]], "thickness": 1.0585}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let left = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(plate - left, 12_133.5) < 0.005, "{m}");
}
