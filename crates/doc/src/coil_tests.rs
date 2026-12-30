use serde_json::{Value, json};

use crate::FeatureKind;

fn kind(v: Value) -> FeatureKind {
    serde_json::from_value(v).unwrap()
}

#[test]
fn an_old_coil_saves_unchanged() {
    let old = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "diameter": "40",
        "pitch": "8",
        "turns": "4",
        "section_size": "3",
        "section": "circular",
        "operation": "new_body"
    });
    assert_eq!(serde_json::to_value(kind(old.clone())).unwrap(), old);
}

#[test]
fn a_coil_cut_square_saves_its_end_cut() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "diameter": "20",
        "pitch": "7",
        "turns": "4",
        "section_size": "2",
        "section": "circular",
        "end_cut": "square",
        "operation": "new_body"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}

#[test]
fn a_coil_with_closed_ends_saves_them() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "diameter": "20",
        "pitch": "5",
        "turns": "8",
        "section_size": "2",
        "section": "circular",
        "closed_start": "1",
        "closed_end": "n",
        "ground_ends": true,
        "operation": "new_body"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}

/// The pitch along a coil of 8 turns with 2 closed at the start and half a turn at the end: the
/// closed pitch of a 2 mm wire is 2.02; the whole turn beside the start's closed ones, and the
/// half turn beside the end's, change to the coil's 5. The climb is the area under it.
#[test]
fn closed_turns_change_to_the_coils_pitch_beside_them() {
    use crate::coil_ends::ClosedTurns;
    let closed = ClosedTurns { start: 2.0, end: 0.5 };
    let law = closed.pitches(8.0, 5.0, 2.0).unwrap();
    assert_eq!(law, [(0.0, 2.02), (2.0, 2.02), (3.0, 5.0), (7.0, 5.0), (7.5, 2.02), (8.0, 2.02)]);
    let area: f64 = law.windows(2).map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) / 2.0).sum();
    assert!((closed.climb(8.0, 5.0, 2.0) - area).abs() < 1e-12, "{area}");
    // The expression the height is worked out with counts the same turns: 2 + 1/2 + (1 + 1/2) / 2.
    let text = ClosedTurns::closed_text("2", "0.5");
    let counted = crate::expr::eval_with(&text, &|_| Err(crate::DocError::Expr("no names".into()))).unwrap();
    assert_eq!((counted.v, counted.len), (3.25, 0));
    // The two changes may meet in the middle, but not overlap.
    let both = ClosedTurns { start: 1.0, end: 1.0 };
    assert_eq!(both.pitches(4.0, 5.0, 2.0).unwrap(), [(0.0, 2.02), (1.0, 2.02), (2.0, 5.0), (3.0, 2.02), (4.0, 2.02)]);
    for (closed, turns, pitch, why) in [
        (both, 3.9, 5.0, "4 revolutions, more than the coil's 3.9"),
        (both, 8.0, 2.0, "a pitch of more than 2.02 mm"),
        (ClosedTurns { start: -1.0, end: 0.0 }, 8.0, 5.0, "0 or more"),
        (ClosedTurns { start: 0.0, end: f64::NAN }, 8.0, 5.0, "0 or more"),
    ] {
        let refused = closed.pitches(turns, pitch, 2.0).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
    }
}

#[test]
fn a_coil_from_a_sketch_saves_its_sketch_and_profiles() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "sketch": 7,
        "profiles": {"type": "indices", "indices": [0]},
        "pitch": "8",
        "turns": "4",
        "section": "circular",
        "operation": "new_body"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}

#[test]
fn all_profiles_are_omitted() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "sketch": 7,
        "pitch": "8",
        "turns": "4",
        "section": "circular",
        "operation": "new_body"
    });
    let saved = serde_json::to_value(kind(v.clone())).unwrap();
    assert_eq!(saved, v);
    assert!(saved.get("profiles").is_none());
}

#[test]
fn a_triangle_coil_from_an_end_face_saves_without_a_diameter() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "axis_ref": {"type": "model", "geo": {"type": "face", "at": [5.0, 5.0, 40.0]}},
        "pitch": "8",
        "turns": "3",
        "section_size": "2",
        "section": "triangle",
        "operation": "cut"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}
