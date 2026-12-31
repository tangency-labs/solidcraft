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
