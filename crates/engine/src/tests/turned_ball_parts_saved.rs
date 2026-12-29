use super::*;

/// The volume and face count of the design's one body.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let got = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(got.0, volume) < 1e-9 && got.1 == faces, "{when}: {got:?} against {volume} and {faces} faces");
}

/// Opens the design `turned-ball-parts-{name}.sc` as saved and rebuilds it: the same volume and
/// faces both times, with nothing said and nothing unsaved.
#[track_caller]
fn reopens(name: &str, volume: f64, faces: u64) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/turned-ball-parts-{name}.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, &format!("{name}, shown as saved"), volume, faces);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{name}, the same body: {said:?}");
    holds(&mut s, &format!("{name}, rebuilt"), volume, faces);
}

/// The volume of a ball of radius 6 that lacks `degrees` about its axis.
fn ball_without(degrees: f64) -> f64 {
    4.0 / 3.0 * PI * 216.0 * (360.0 - degrees) / 360.0
}

/// Two balls of radius 6 about one centre, the first turned until its axis lies flat, each less
/// a quarter about z, joined. The designs SolidCraft 0.69.0 saved open and rebuild to the same
/// body: the corner of the second ball's cut, a rounding off that ball's pole, is the pole.
///
/// - Quarters from 45 and 120 degrees: both lack 120 to 135, 15 degrees, so the ball's face and
///   the wedge's two.
/// - Quarters from 60 and 160 degrees: they lie apart, so the whole ball, one face.
/// - Quarters from 60 and 120 degrees: both lack 120 to 150. 0.69.0 held the ball's face in one
///   piece where this version has three: the same solid, so it is shown as rebuilt.
#[test]
fn turned_ball_parts_joined_by_0_69_0_reopen_as_saved() {
    reopens("joined-0.69.0", ball_without(15.0), 3);
    reopens("whole-0.69.0", ball_without(0.0), 1);
    reopens("edges-0.69.0", ball_without(30.0), 3);
}

/// The same with SolidCraft 0.70.0, which took every latitude on a sphere from the distance to
/// its axis.
///
/// - Quarters from 45 and 100 degrees, the first ball's axis flat: both lack 100 to 135. 0.70.0
///   held the ball's face in one piece where this version has four: the same solid, so it is shown
///   as rebuilt.
/// - Quarters from 45 and 135 degrees, the first ball's axis 50 degrees off z: the whole ball.
///   Only the latitudes of 0.70.0 build it: the join is refused the first time and made by the
///   second try.
#[test]
fn turned_ball_parts_joined_by_0_70_0_reopen_as_saved() {
    reopens("edges-0.70.0", ball_without(35.0), 3);
    reopens("whole-0.70.0", ball_without(0.0), 1);
}

/// Joins that build only with a pole kept off the merged face (#38337): the first ball turned
/// about z, y and z.
///
/// - By 120, 30 and 40 degrees, quarters from 45 and 135 degrees: they lie apart, so the whole
///   ball, one face.
/// - By 220, 200 and 290 degrees, quarters from 130 and 180 degrees: both lack 180 to 220, 40
///   degrees, so the ball's face and the wedge's two.
#[test]
fn turned_ball_parts_joined_beside_a_pole_by_0_70_0_reopen_as_saved() {
    reopens("pole-whole-0.70.0", ball_without(0.0), 1);
    reopens("pole-cut-0.70.0", ball_without(40.0), 3);
}

/// #42940: a tube of radius 5 and 40 long whose circle leans by 0.5 or 1 degree, cut by a ball of its
/// own radius in the middle. 0.75.0 left one of the two ends and lost the other without a word, and
/// saved that. The cut at 1 degree is right now, two ends of 1308.7583 each (the tube's `1000 pi cos`
/// less what it shares with the ball, by Gauss' rule), and the one at half a degree is refused.
///
/// Both open with the end that was saved, the note says that the tube came out differently, and it is
/// kept; Undo shows what this version makes of the steps.
#[test]
fn a_leaning_tube_cut_in_half_by_0_75_0_opens_as_saved() {
    for (name, saved, rebuilt, refused) in [("half", 1308.9371278887468, 3141.4730313679224, true), ("one", 1308.7576991068563, 2617.516580, false)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/ball-in-{name}-degree-tube-0.75.0.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        holds(&mut s, &format!("{name}, shown as saved"), saved, 3);
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Tube came out differently"), "{name}: {said}");
        holds(&mut s, &format!("{name}, kept as saved"), saved, 3);

        run(&mut s, "edit.undo", json!({}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert_eq!(errors.len(), usize::from(refused), "{name}: {errors:?}");
        let m = run(&mut s, "inspect.measure", json!({}));
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, rebuilt) < 1e-7, "{name}, rebuilt: {got}, not {rebuilt}");
    }
}
