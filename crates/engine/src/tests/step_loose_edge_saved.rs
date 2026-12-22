use super::*;

/// The faces, edges and vertices of the body named `name`, its area and volume (0 for a sheet),
/// and its edges' tolerances.
fn body_of(s: &mut Session, name: &str) -> ([usize; 3], [f64; 2], Vec<f64>) {
    let m = run(s, "inspect.measure", json!({}));
    let one = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no body {name}: {m}"));
    let size = [one["area_mm2"].as_f64().unwrap(), one["volume_mm3"].as_f64().unwrap_or(0.0)];
    let state = s.model.state();
    let body = &state.body(name).unwrap().body;
    let tolerances = (0..body.edge_count()).map(|e| body.edge_tolerance(e).unwrap()).collect();
    ([body.face_count(), body.edge_count(), body.vertex_count()], size, tolerances)
}

/// #36256: `step-loose-edge-patch-0.69.0.sc`, saved by the SolidCraft 0.69.0 release CLI, holds
/// an imported sheet (patch) and a plate 0.2 thick made of it (Thick). The STEP file is one small
/// spline face of NIST's public test part FTC 7 (`nist_ftc_07_asme1_rd.stp`). One of its arcs lies
/// further from its trim than half of the 1e-3 mm the reader allows a trim, so the reader gives
/// that edge twice the gap the kernel proves. 0.69.0 proved it by bisection, and this build proves
/// it on the control points (the exchange family's pending result version,
/// `exchange-edge-gap-composed-past-cutoff.txt`). Both stop within a hundredth of that allowance,
/// 1e-5 mm over the gap, so the two tolerances are at most 2e-5 mm apart.
///
/// Opened, the design is shown as saved and then rebuilt from its STEP file. A tolerance is no
/// difference in shape, so nothing is said, and the rebuilt bodies have the saved ones' faces,
/// edges, vertices, area and volume. Only the loose arc's tolerance moves.
#[test]
fn an_import_with_a_loose_edge_saved_by_0_69_0_reopens_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-loose-edge-patch-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ["patch", "Plate"].map(|name| body_of(&mut opened, name));
    assert_eq!((saved[0].0, saved[1].0), ([1, 4, 4], [6, 12, 8]));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "nothing came out differently: {said:?}");
    let rebuilt = ["patch", "Plate"].map(|name| body_of(&mut opened, name));
    for ((counts, size, _), (counts_now, size_now, _)) in saved.iter().zip(&rebuilt) {
        assert_eq!(counts, counts_now);
        assert!(size.iter().zip(size_now).all(|(a, b)| (a - b).abs() <= 1e-9 * a), "{size:?} rebuilt {size_now:?}");
    }
    let moves: Vec<f64> = saved[0].2.iter().zip(&rebuilt[0].2).map(|(a, b)| (a - b).abs()).filter(|m| *m > 0.0).collect();
    assert!(moves.len() == 1 && moves[0] <= 2e-5, "one edge's tolerance is this build's: {:?} rebuilt {:?}", saved[0].2, rebuilt[0].2);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
