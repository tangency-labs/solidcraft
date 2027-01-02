use super::*;

/// #43272: `round-beside-an-edge-off-its-corners-0.76.0.sc`, saved by SolidCraft 0.76.0: a STEP
/// block 40 x 30 x 20 whose edge along x at y = z = 0 the file writes off its corners by
/// (3e-6, 1.2e-5, -5e-5), as files from other programs can, then a round of radius 3 on the
/// upright edge at the origin. The round cuts that edge back to a new corner at (3, 0, 0), on the
/// bottom and front faces, so the corner lies |(1.2e-5, -5e-5)| = 5.14e-5 off the edge's curve.
/// The release gave the corner a tolerance that does not cover that gap. The round takes
/// 20 (3^2 - pi 3^2 / 4) off the block's 24000.
const SAVED: &str = "src/tests/fixtures/round-beside-an-edge-off-its-corners-0.76.0.sc";

/// The block's volume after the round.
fn rounded() -> f64 {
    24000.0 - 20.0 * (9.0 - 9.0 * PI / 4.0)
}

/// Check Body's answer for the design, and its one body's volume.
fn checked(s: &mut Session) -> (String, f64) {
    let c = run(s, "inspect.check_body", json!({}));
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "P" && bodies[0]["closed"] == true, "{m}");
    (c["verdict"].as_str().unwrap_or_default().to_owned(), bodies[0]["volume_mm3"].as_f64().unwrap())
}

/// Whether each corner of the design's body lies within half its tolerance of the ends of the
/// straight edges it bounds, read from the body's record, as a check in a new process measures
/// them. The record keeps a vertex's tolerance as an intersection tolerance, twice the zone
/// tolerance the kernel gives the vertex (the part's 2e-5 for the kernel's 1e-5), and the check
/// passes a gap up to half the zone tolerance: a quarter of the record's.
fn corners_cover_their_edges(s: &Session) -> bool {
    use solidcraft_kernel::api::record::brep::Curve;
    let state = s.model.state();
    let record = state.bodies[0].body.try_record().unwrap();
    record.edges.iter().all(|e| {
        let Curve::Line { start, end } = &e.curve else { return true };
        let at = |t: f64| [0, 1, 2].map(|i| start[i] + t * (end[i] - start[i]));
        [(e.vertices[0], e.interval[0]), (e.vertices[1], e.interval[1])].into_iter().all(|(v, t)| {
            let v = &record.vertices[v as usize];
            let d = at(t);
            let gap = [0, 1, 2].map(|i| d[i] - v.point[i]).iter().map(|x| x * x).sum::<f64>().sqrt();
            gap <= v.tolerance / 4.0
        })
    })
}

/// Opened, the design is built again from the round on (its blend's result number is not the
/// release's), and the rebuilt round's corner covers the gap: the same shape as saved, so nothing
/// is said. Check Body then gives one answer, sound, at every step: after the open, with the
/// design saved and opened again, and after Compute All there, the volume the same each time. A
/// new process measures each gap of the body as saved, so a corner within half its tolerance of
/// its edges' ends in the saved record is what makes the answer the same there.
#[test]
fn a_round_beside_an_edge_off_its_corners_0_76_0_checks_the_same_rebuilt_saved_and_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(SAVED);
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(corners_cover_their_edges(&s), "opened");
    let (verdict, volume) = checked(&mut s);
    assert!(verdict == "sound" && rel(volume, rounded()) < 1e-9, "opened: {verdict}, {volume}");
    run(&mut s, "file.save", json!({"path": again}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": again}));
    assert!(corners_cover_their_edges(&s), "as saved");
    let (verdict, volume) = checked(&mut s);
    assert!(verdict == "sound" && rel(volume, rounded()) < 1e-9, "opened again: {verdict}, {volume}");
    run(&mut s, "timeline.compute_all", json!({}));
    let (verdict, volume) = checked(&mut s);
    assert!(verdict == "sound" && rel(volume, rounded()) < 1e-9, "after Compute All: {verdict}, {volume}");
}
