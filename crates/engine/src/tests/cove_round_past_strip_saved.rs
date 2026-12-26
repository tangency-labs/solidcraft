use super::*;

/// The volume and the number of the kernel's faces of A, the only body.
#[track_caller]
fn part(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["name"] == "A" && b["closed"] == true, "{m}");
    (b["volume_mm3"].as_f64().unwrap(), b["kernel"]["faces"].as_u64().unwrap())
}

/// #24318: `cove-round-past-strip-0.69.0.sc`, saved by SolidCraft 0.69.0, is a block whose front leans in,
/// turns through a narrow cove of radius 6.5 about (y 14, z 32.5) and goes on upright at y = 20.5. The edge
/// of its flat side x = 15 with the leaning front and the cove has a round of 2, which ends on the bevel
/// x + z = 46, and a hole of diameter 4 and depth 6 goes into the upright front beside it.
///
/// Near the bevel the ball rests on the upright front, but 0.69.0 carried the cove on there and took off
/// 23.6041717. At a depth `d` under the front the round takes the last `h = 2 - sqrt(4 - (2 - d)^2)` before
/// x = 15. Integrated over `d` from 0 to 2, along the leaning front, the cove (radius `6.5 + d`) and the
/// upright front, each cut by the bevel, that is 23.60433734197. The block without it is 34271.8322844085.
///
/// The design opens as saved and the note says A came out differently. After Undo the round takes off that
/// volume, in two more faces, and the hole still takes its `24 pi`.
#[test]
fn a_round_0_69_0_carried_past_a_cove_rests_on_the_next_face_and_a_hole_beside_it_stays() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cove-round-past-strip-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let drilled = 34271.8322844085 - 24.0 * PI;
    let (saved, faces) = part(&mut s);
    assert!((saved - (drilled - 23.6041717)).abs() < 1e-5 && faces == 18, "shown as saved: {saved}, {faces} faces");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("18 faces saved, 20 rebuilt"), "{said}");
    let (kept, faces) = part(&mut s);
    assert!((kept - saved).abs() < 1e-6 && faces == 18, "kept as saved: {kept}, {faces} faces");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (rebuilt, faces) = part(&mut s);
    assert!((rebuilt - (drilled - 23.60433734197)).abs() < 1e-5 && faces == 20, "rebuilt: {rebuilt}, {faces} faces");
}

/// The block of #40653 as A, the only body, and a point of the edge to round. Its side goes up at y = 12,
/// turns through a cove of radius `cove` (a round of the hollow corner at z = 20) and leans out to
/// (y 22, z 40). Its end x = 15 stops at a line across the cove, `cove (1 - cos 30 deg)` above the cove's
/// lower tangent line, and leans back 30 degrees above that line. The point is on the end's edge with the
/// cove, 0.12 below the line.
fn block_with_a_cove_under_a_leaning_end(s: &mut Session, cove: f64) -> [f64; 3] {
    let low = 20.0 - cove * (5.0_f64.sqrt() - 2.0);
    let line = low + cove * (1.0 - 0.75_f64.sqrt());
    let top = 15.0 - (46.0 - line) / 3.0_f64.sqrt();
    run(s, "sketch.create", json!({"plane": {"origin": [-50, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
    run(s, "sketch.line", json!({"points": [[-13, 0], [12, 0], [12, 20], [22, 40], [-13, 40], [-13, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "P", "distance": 100, "operation": "new", "body_name": "A"}));
    run(s, "solid.fillet", json!({"body": "A", "edges": [[0, 12, 20]], "radius": cove}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 70, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "E"}));
    run(s, "sketch.line", json!({"points": [[15, -6], [15, line], [top, 46], [90, 46], [90, -6], [15, -6]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "E", "distance": 140, "operation": "cut", "targets": ["A"]}));
    let z = line - 0.12;
    [15.0, 12.0 + cove - (cove * cove - (z - low) * (z - low)).sqrt(), z]
}

/// The volume and the number of the kernel's faces of the only body.
#[track_caller]
fn only_body(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["closed"] == true, "{m}");
    (b["volume_mm3"].as_f64().unwrap(), b["kernel"]["faces"].as_u64().unwrap())
}

/// The blocks of #40653 the rounds below are made on: the cove's radius, the round's, the block's volume
/// and what the round takes. The ball rests on the end's plane and on the side: at a depth `d` under the
/// side the round takes the last `r - sqrt(2 r d - d^2)` before the end. Integrated over `d` from 0 to `r`
/// under the wall, the cove (radius `cove + d`) and the leaning side, each cut by the end, that is
/// 80.752139755347 of the first block's 67705.178226469793 and 45.463202515228 of the second's
/// 67638.421511255254.
const ROUNDS_UNDER_A_LEANING_END: [(f64, f64, f64, f64); 2] =
    [(4.0, 4.2, 67705.178226469793, 80.752139755347), (6.0, 3.2, 67638.421511255254, 45.463202515228)];

/// #40653: a round of the end's edge under the line, wide enough that its cut by the leaning end reaches
/// the leaning side, stopped with "Fillet Surface Computation Failure" where the last ball's foot on the
/// end's plane is farther past the end face than half the plane's length: 4.2 beside a cove of 4 on the
/// block as drawn (3.2 beside a cove of 6 built). Either round is three more faces.
#[test]
fn a_round_past_a_cove_under_a_leaning_end_builds_on_the_block_as_drawn() {
    for (cove, radius, block, taken) in ROUNDS_UNDER_A_LEANING_END {
        let mut s = Session::default();
        let edge = block_with_a_cove_under_a_leaning_end(&mut s, cove);
        let (drawn, faces) = only_body(&mut s);
        assert!((drawn - block).abs() < 1e-6 && faces == 9, "cove {cove}: {drawn}, {faces} faces");
        run(&mut s, "solid.fillet", json!({"body": "A", "edges": [edge], "radius": radius}));
        let (rounded, faces) = only_body(&mut s);
        assert!((rounded - (block - taken)).abs() < 1e-5 && faces == 12, "cove {cove}: {rounded}, {faces} faces");
    }
}

/// #40653: the same rounds on the block read back from a STEP file, whose end face's plane is held as long
/// as the face alone: there the round of 3.2 beside the cove of 6 stopped too, which the block as drawn
/// took.
#[test]
fn a_round_past_a_cove_under_a_leaning_end_builds_on_the_block_read_from_a_step_file() {
    let dir = tempfile::tempdir().unwrap();
    for (cove, radius, block, taken) in ROUNDS_UNDER_A_LEANING_END.into_iter().rev() {
        let step = dir.path().join(format!("cove-{cove}.step"));
        let mut s = Session::default();
        let edge = block_with_a_cove_under_a_leaning_end(&mut s, cove);
        run(&mut s, "file.export_step", json!({"path": step}));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": step}));
        let (read, faces) = only_body(&mut s);
        assert!((read - block).abs() < 1e-6 && faces == 9, "cove {cove}: {read}, {faces} faces");
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": radius}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "cove {cove}: {:?}", s.model.results);
        let (rounded, faces) = only_body(&mut s);
        assert!((rounded - (block - taken)).abs() < 1e-5 && faces == 12, "cove {cove}: {rounded}, {faces} faces");
    }
}
