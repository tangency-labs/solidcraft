//! What a component saves of its mass values (#24248): older files decode as a replacement from no
//! source, a note saves only what it says, and the values a report may use.

use cad_geom::det::DetMath;

use crate::{Component, OverrideMode, OverrideSource, PhysicalNote, PhysicalOverride};

fn decoded(json: &str) -> Component {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: {json}"))
}

#[test]
fn an_older_component_decodes_as_a_replacement_from_no_source() {
    let c = decoded(r#"{"id": 3, "name": "Motor", "physical_override": {"mass": 2.0, "com": [1.0, 2.0, 3.0]}}"#);
    assert!(c.physical_note.is_none());
    let (values, mode) = c.mass_values().expect("the saved values");
    assert_eq!(mode, OverrideMode::Replace);
    assert_eq!(values.mass, 2.0);
    assert_eq!(values.com, Some([1.0, 2.0, 3.0]));
    assert_eq!(c.mass_provenance(), (None, None));
    // And it saves as it was read: no note.
    let again = serde_json::to_value(&c).unwrap();
    assert!(again.get("physical_note").is_none(), "{again}");
    assert_eq!(again["physical_override"]["mass"], 2.0);
    assert_eq!(decoded(r#"{"id": 4, "name": "Plain"}"#).mass_values(), None);
}

#[test]
fn a_note_saves_what_it_says_and_nothing_more() {
    let source_only = decoded(r#"{"id": 5, "name": "Bought", "physical_override": {"mass": 1.5}, "physical_note": {"source": "catalogue"}}"#);
    assert_eq!(source_only.mass_values().map(|(o, m)| (o.mass, m)), Some((1.5, OverrideMode::Replace)));
    assert_eq!(source_only.mass_provenance(), (Some(OverrideSource::Catalogue), None));
    let saved = serde_json::to_value(&source_only).unwrap();
    assert_eq!(saved["physical_note"], serde_json::json!({"source": "catalogue"}));
    let weighed =
        decoded(r#"{"id": 6, "name": "W", "physical_override": {"mass": 1.0}, "physical_note": {"source": "weighed", "reference": "log 7"}}"#);
    assert_eq!(weighed.mass_provenance(), (Some(OverrideSource::Weighed), Some("log 7")));
    assert!(serde_json::from_str::<Component>(r#"{"id": 7, "name": "X", "physical_note": {"source": "guess"}}"#).is_err());
}

#[test]
fn an_addition_wins_and_is_a_mode_of_its_own() {
    let added = decoded(r#"{"id": 8, "name": "Cable", "physical_note": {"addition": {"mass": 0.25}}}"#);
    assert_eq!(added.physical_override, None, "robot exports read only the replacing slot");
    let (values, mode) = added.mass_values().expect("the addition");
    assert_eq!((values.mass, mode), (0.25, OverrideMode::Add));
    // Values that are not usable numbers (a hand-edited file) count as none.
    let broken = decoded(r#"{"id": 9, "name": "Broken", "physical_override": {"mass": -1.0}}"#);
    assert_eq!(broken.mass_values(), None);
    let nothing = decoded(r#"{"id": 10, "name": "Nothing", "physical_note": {"addition": {"mass": 0.0}}}"#);
    assert_eq!(nothing.mass_values(), None);
}

#[test]
fn a_saved_inertia_with_a_negative_moment_about_an_axis_keeps_its_mass_and_is_told() {
    let saved = |inertia: [f64; 6]| {
        let c = decoded(&format!(r#"{{"id": 11, "name": "Bent", "physical_override": {{"mass": 2.5, "inertia": {inertia:?}}}}}"#));
        let (values, mode) = c.mass_values().expect("the saved values count");
        assert_eq!((values.mass, values.inertia, mode), (2.5, Some(inertia), OverrideMode::Replace));
        values.inertia_is_possible()
    };
    // Its first three are above 0, but about the axis along (1, -1, 0) it gives -1 kg m².
    assert!(!saved([1.0, 1.0, 1.0, 2.0, 0.0, 0.0]));
    // The same on two small axes beside a large one.
    assert!(!saved([1e-4, 1e-4, 100.0, 2e-4, 0.0, 0.0]));
    // Each pair of axes alone is possible, the three together are not.
    assert!(!saved([1.0, 1.0, 1.0, 0.9, 0.9, -0.9]));
    assert!(saved([1.0, 1.0, 1.0, 0.5, 0.0, 0.0]));
    assert!(saved([0.25, 0.75, 1.0, -0.433013, 0.0, 0.0]));
    assert!(PhysicalOverride { mass: 1.0, com: None, inertia: None }.inertia_is_possible());
}

/// A rod 100 times as long as it is thick, in many directions, with its inertia rounded to three
/// digits: rounding alone takes the small moment along it below 0 for about a third of them.
#[test]
fn a_thin_rods_inertia_rounded_to_three_digits_is_possible() {
    let rounded = |x: f64| format!("{x:.2e}").parse::<f64>().unwrap();
    let mut below = 0;
    for step in 0..2000 {
        // Directions spread over the half sphere (a golden angle spiral).
        let z = (f64::from(step) + 0.5) / 2000.0;
        let (turn, r) = (f64::from(step) * 2.399963, (1.0 - z * z).sqrt());
        let u = [r * turn.det_cos(), r * turn.det_sin(), z];
        // Mass 1, length 1: 1/12 across the rod, 1/20000 for its thickness.
        let along = |i: usize, j: usize| f64::from(u8::from(i == j)) * (1.0 / 12.0 + 5e-5) - u[i] * u[j] / 12.0;
        let i = [along(0, 0), along(1, 1), along(2, 2), along(0, 1), along(0, 2), along(1, 2)].map(rounded);
        below += i32::from(i[0] * i[1] < i[3] * i[3]);
        assert!(PhysicalOverride { mass: 1.0, com: None, inertia: Some(i) }.inertia_is_possible(), "{u:?}: {i:?}");
    }
    assert!(below > 0, "none of them needed the slack");
    assert!(PhysicalOverride { mass: 1.0, com: None, inertia: Some([0.0789, 0.00443, 0.0833, 0.0187, 0.000154, -0.000653]) }.inertia_is_possible());
}

#[test]
fn the_words_and_the_reference_rules() {
    assert_eq!(OverrideMode::parse("replace"), Some(OverrideMode::Replace));
    assert_eq!(OverrideMode::parse("add"), Some(OverrideMode::Add));
    assert_eq!(OverrideMode::parse("Add"), None);
    assert_eq!(OverrideMode::default(), OverrideMode::Replace);
    for source in OverrideSource::ALL {
        assert_eq!(OverrideSource::parse(source.as_str()), Some(source));
    }
    assert_eq!(OverrideSource::parse("guess"), None);
    assert!(PhysicalNote::reference_ok("datasheet rev B, p. 4"));
    assert!(PhysicalNote::reference_ok(&"x".repeat(PhysicalNote::MAX_REFERENCE_CHARS)));
    assert!(!PhysicalNote::reference_ok(&"x".repeat(PhysicalNote::MAX_REFERENCE_CHARS + 1)));
    assert!(!PhysicalNote::reference_ok("two\nlines"));
    assert!(!PhysicalNote::reference_ok("tab\there"));
    assert!(PhysicalNote::default().is_empty());
    assert!(!PhysicalNote { addition: Some(PhysicalOverride { mass: 1.0, com: None, inertia: None }), ..PhysicalNote::default() }.is_empty());
}
