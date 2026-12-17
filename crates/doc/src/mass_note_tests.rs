//! What a component saves of its mass values (#24248): older files decode as a replacement from no
//! source, a note saves only what it says, and the values a report may use.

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
fn a_saved_inertia_with_a_negative_moment_about_an_axis_counts_as_none() {
    // Its first three are above 0, but about the axis along (1, -1, 0) it gives -1 kg m².
    let bent = decoded(r#"{"id": 11, "name": "Bent", "physical_note": {"addition": {"mass": 1.0, "inertia": [1.0, 1.0, 1.0, 2.0, 0.0, 0.0]}}}"#);
    assert_eq!(bent.mass_values(), None, "a tensor with a negative moment is no inertia a report may use");
    let slender_bent =
        decoded(r#"{"id": 13, "name": "Slender", "physical_note": {"addition": {"mass": 1.0, "inertia": [1e-4, 1e-4, 100.0, 2e-4, 0.0, 0.0]}}}"#);
    assert_eq!(slender_bent.mass_values(), None, "an anisotropic tensor with a negative minor must be rejected even when another axis is large");
    let leaning =
        decoded(r#"{"id": 12, "name": "Leaning", "physical_note": {"addition": {"mass": 1.0, "inertia": [1.0, 1.0, 1.0, 0.5, 0.0, 0.0]}}}"#);
    assert_eq!(leaning.mass_values().and_then(|(o, _)| o.inertia), Some([1.0, 1.0, 1.0, 0.5, 0.0, 0.0]));
    // A rotated slender rod rounded to 6 decimal places has a tiny ~1e-6 relative negative minor
    // (`0.25 * 0.75 - 0.433013^2 ≈ -2.58e-7`); rounding noise must not discard the whole override.
    let rounded_rod = decoded(
        r#"{"id": 14, "name": "SlenderRounded", "physical_override": {"mass": 0.4, "inertia": [0.250000, 0.750000, 1.000000, -0.433013, 0.0, 0.0]}}"#,
    );
    assert_eq!(rounded_rod.mass_values().map(|(o, _)| (o.mass, o.inertia)), Some((0.4, Some([0.250000, 0.750000, 1.000000, -0.433013, 0.0, 0.0]))));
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
