use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-8));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// `round-under-taller-wall-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cylinder of radius 42 and height 5
/// about Z with an arm 2 high out to x = 60. The arm's sides y = 39 and y = -39 run into the cylinder along
/// arcs of radius 10 about (sqrt(303), 49) and its mirror image. The arc and side at y = 39 have a round
/// of 1 along their top edge, and a pin of radius 0.15 (Pin) comes down from z = 6 to that round, where it follows
/// the arc. 0.69.0 made the arc's round in two faces with a seam between them.
///
/// Rebuilt, the arc's round is one face: 11 faces for 12, the note says so, and the part is the same solid.
/// Each side of the arm adds `39 (60 - t)`, the corner under the arc and less the cylinder's part past
/// `x = t`, where the arc touches the cylinder; the round takes 9.515955459281 (derived at the kernel's test
/// `a_round_whose_contact_line_stays_under_the_taller_wall_past_the_last_edge_ends_on_it`). The pin still ends
/// on the round: over its circle `5 - sqrt(1 - (11 - q)^2)`, `q` the distance from the arc's axis, comes to
/// 0.303494926868.
#[test]
fn a_round_0_69_0_made_in_two_faces_becomes_one_and_a_pin_still_ends_on_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-under-taller-wall-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let a = 303.0_f64.sqrt();
    let t = a * 42.0 / 52.0;
    let w = a - t;
    let corner = 10.0 * w - 0.5 * (w * (100.0 - w * w).sqrt() + 100.0 * (w / 10.0).det_asin());
    let past = 42.0 * 42.0 * (t / 42.0).det_acos() - t * (42.0 * 42.0 - t * t).sqrt();
    let part = 5.0 * PI * 42.0 * 42.0 + 2.0 * (2.0 * (39.0 * (60.0 - t) + corner) - past) - 9.515955459281;
    let pin = ("Pin", 0.303494926868, 3);
    let saved = [("B", part, 12), pin];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently") && said.contains("12 faces saved, 11 rebuilt"), "{said}");
    assert!(!said.contains("Pin"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("B", part, 11), pin]);
}
