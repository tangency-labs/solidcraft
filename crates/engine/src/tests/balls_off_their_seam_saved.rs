//! Designs saved with STEP balls with holes that a release read without the ball's face or with a
//! part of its volume (#38757, #39482).
use super::*;

/// The design's one body: whether it is closed, with this volume and this many faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: Option<f64>, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["closed"] == volume.is_some() && b["faces"] == faces, "{when}: {m}");
    if let Some(volume) = volume {
        assert!(rel(b["volume_mm3"].as_f64().unwrap(), volume) < 1e-6, "{when}: {b} against {volume}");
    }
}

/// Opens the design `{name}.sc`: it shows the body as `saved`, then the ball whole with its volume,
/// says once that it came out differently, and is the same computed anew.
#[track_caller]
fn comes_out_whole(name: &str, saved: (Option<f64>, u64), whole: (f64, u64)) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, &format!("{name}, as saved"), saved.0, saved.1);
    let said = s.settle_recheck(true);
    assert!(matches!(said.as_slice(), [one] if one.contains("came out differently")), "{name}: {said:?}");
    holds(&mut s, &format!("{name}, rebuilt"), Some(whole.0), whole.1);
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&mut s, &format!("{name}, computed anew"), Some(whole.0), whole.1);
}

/// A ball of radius 10 with a hole of radius 2.5 whose edge runs 0.00003 mm past the sphere's pole.
/// 0.71.0 read 373.593 mm³ of it. Its volume is the ball's less the hole's, which takes 2√(R² − ρ²)
/// at each distance ρ from the parallel through the centre, integrated over its disc.
///
/// Test change (scx port, r45): the saved ball is not shown at first. scx cannot read this record, which
/// the open says, so the ball is rebuilt from the STEP file and has the volume above at once. Nothing is
/// left to compare or to undo.
#[test]
fn a_ball_with_a_hole_edge_beside_its_pole_saved_by_0_71_0_comes_out_whole() {
    let name = "ball-hole-beside-pole-0.71.0";
    let whole = Some(3_815.196_994);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let reply = run(&mut s, "doc.open", json!({"path": path}));
    let unread = "S: its saved shape could not be read, so what is shown is rebuilt and may differ from it";
    assert!(reply["warnings"].as_array().is_some_and(|said| said.iter().any(|w| w == unread)), "{name}: {reply}");
    holds(&mut s, &format!("{name}, rebuilt"), whole, 2);
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{name}: {said:?}");
    holds(&mut s, &format!("{name}, settled"), whole, 2);
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&mut s, &format!("{name}, computed anew"), whole, 2);
}

/// A ball of radius 10 with two holes of radius 2 across its seam, its sphere's axis written off
/// that seam. 0.72.0 read the walls of the holes alone. The volume is worked out the same way, the
/// holes' axes √20 and 4 from the centre.
#[test]
fn a_ball_whose_axis_is_off_its_seam_saved_by_0_72_0_comes_out_whole() {
    comes_out_whole("ball-axis-off-its-seam-0.72.0", (None, 2), (3_739.897_664, 3));
}
