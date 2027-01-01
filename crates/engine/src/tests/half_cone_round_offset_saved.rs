use super::*;

/// Two designs saved by SolidCraft 0.70.0 (#13802, #16349): a half cone, its top edge rounded and the
/// round offset inwards by a twentieth of its radius. The cut runs beside the cone's seam, and 0.70.0
/// left a strip of the wall there as a face of its own, so the offset's round was saved as the blend
/// of one piece of the wall (`F1:side#2`, and `F1:side#[F1:bottom]`). The wall is one face now, and
/// so is the round: the saved pick still finds it, on opening and when the whole design is rebuilt.
///
/// The volumes are those of the same half cones rounded 0.105 and 1.05: the section at each height,
/// half a disc and the strip up to the cutting plane, integrated over the wall and the round.
#[test]
fn half_cones_with_an_offset_round_saved_by_0_70_0_keep_their_pick() {
    for (file, saved, volume) in [
        ("half-cone-round-offset-small-0.70.0.sc", "F5:blend(F1:side#2|F1:top)", 362.84696592123555),
        ("half-cone-round-offset-large-0.70.0.sc", "F6:blend(F1:side#[F1:bottom]|F1:top)", 36272.9867815804),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!(s.doc.to_json().contains(saved), "{file}: the pick as it was saved");
        let holds = |s: &mut Session, when: &str| {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}, {when}: {:?}", s.model.results);
            let m = run(s, "inspect.measure", json!({}));
            let [body] = m["bodies"].as_array().unwrap().as_slice() else { panic!("{file}, {when}: {m}") };
            assert_eq!(body["faces"], 5, "{file}, {when}");
            assert!(rel(body["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{file}, {when}: {body}");
        };
        holds(&mut s, "shown as saved");
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("no longer exists"), "{file}: {said}");
        holds(&mut s, "checked again");
        for suppressed in [true, false] {
            run(&mut s, "timeline.suppress", json!({"feature": 1, "suppressed": suppressed}));
        }
        holds(&mut s, "rebuilt from its first step");
    }
}
