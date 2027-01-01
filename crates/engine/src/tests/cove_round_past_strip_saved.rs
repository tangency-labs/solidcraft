use super::*;

/// The volume and the number of the kernel's faces of A, the only body.
#[track_caller]
fn part(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["name"] == "A" && b["closed"] == true, "{m}");
    (b["volume_mm3"].as_f64().unwrap(), b["kernel"]["faces"].as_u64().unwrap())
}

/// #44820: `round-past-low-wall-0.79.0.sc`, saved by SolidCraft 0.79.0: a bar 4 wide whose low wall at x = 0 runs at
/// z = 1.5 into a cove of radius 3.5 under a ledge, on a floor that is a sphere of radius 41 about (1, 0). The edge of
/// the wall and the floor has a round of 5, more than the wall is high.
///
/// The ball rests on the cove, but 0.79.0 carried the wall on past its top and took off 24.89, with a notch above the
/// wall. The space under the rolling ball, integrated over the floor below it between the contact lines on the sphere
/// and on the cove, is 13.2067. The round may miss that by a thousandth or so, as it is fitted.
///
/// The design opens as saved and the note says A came out differently. After Undo the round takes off that volume.
#[test]
fn a_round_0_79_0_cut_into_the_bar_past_a_low_wall_rolls_on_to_the_cove() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-past-low-wall-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (saved, _) = part(&mut s);
    assert!((saved - 563.4830452).abs() < 1e-5, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let (kept, _) = part(&mut s);
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (rebuilt, _) = part(&mut s);
    assert!((588.3738434 - rebuilt - 13.2067).abs() < 0.03, "rebuilt: {rebuilt}");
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
