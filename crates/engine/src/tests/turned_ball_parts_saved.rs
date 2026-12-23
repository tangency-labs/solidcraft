use super::*;

/// The volume and face count of the design's one body.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let got = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(got.0, volume) < 1e-9 && got.1 == 3, "{when}: {got:?} against {volume} and 3 faces");
}

/// Two balls of radius 6 about one centre, the first turned until its axis lies flat, lack the
/// quarters from 45 to 135 and from 120 to 210 degrees about z. Joined they lack only the 15
/// degrees both do: `4/3 pi 6^3 * 345 / 360`, in the ball's face and the wedge's two. The design
/// SolidCraft 0.69.0 saved opens and rebuilds to the same body, with nothing said and nothing
/// unsaved: the corner of the second ball's wedge, a rounding off that ball's pole, is the pole.
#[test]
fn turned_ball_parts_joined_by_0_69_0_reopen_as_saved() {
    let want = 4.0 / 3.0 * PI * 216.0 * 345.0 / 360.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/turned-ball-parts-joined-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", want);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    holds(&mut s, "rebuilt", want);
}
