//! An edge joint origin (`Snap::Edge`) on a round edge saves an optional `round`: `[x, y, z]`, the way the pick
//! lies from the edge's circle (#44455). On a whole circle the origin is the circle's exact point that way, and
//! on an arc its exact middle. Builds before took the middle of the edge's displayed line, which on a whole
//! circle is a point nobody chose, up to 0.1 mm off the circle. No step is needed: an origin saved without
//! `round` (every older design) resolves as before, so its parts stay where they are. The last release opens a
//! design that has the field with a warning about the newer format, ignores the field and may place such a joint
//! as it did before.

#[cfg(test)]
mod tests {
    use crate::joints::Snap;
    use cad_values::Vec3;

    #[test]
    fn an_edge_origin_saves_its_pick_on_a_circle_and_an_older_one_has_none() {
        let older: Snap = serde_json::from_str(r#"{"type": "edge", "pick": [34.0, 10.0, 4.0], "edge": "F1:a|F2:b"}"#).unwrap();
        assert!(matches!(older, Snap::Edge { round: None, .. }));
        assert!(!serde_json::to_string(&older).unwrap().contains("round"));
        let mut newer = older;
        if let Snap::Edge { round, .. } = &mut newer {
            *round = Some(Vec3::X);
        }
        assert!(serde_json::to_string(&newer).unwrap().contains("round"));
        assert_eq!(serde_json::from_str::<Snap>(&serde_json::to_string(&newer).unwrap()).unwrap(), newer);
    }
}
