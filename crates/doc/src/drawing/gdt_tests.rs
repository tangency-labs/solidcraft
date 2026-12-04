use std::collections::BTreeSet;
use std::sync::Arc;

use super::*;
use crate::drawing::view::{View, ViewKind, ViewPlace};
use crate::drawing::{OnSheet, Source};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::ids::IdSource;
use solidcraft_geom::drawing_sheet::{Orientation, Sheet};
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::gdt::{MaterialModifier, ZoneShape};

fn drawing(paper: PaperSize) -> (Drawing, u64, IdSource) {
    let mut ids = IdSource::seeded(26059);
    let mut d = Drawing::new("Part", "en", "Sheet 1", Sheet::standard(paper, Orientation::Landscape), None, &BTreeSet::new(), &mut ids).unwrap();
    let source = d.allocate_id(&mut ids).unwrap();
    d.sources.push(Source { id: source, path: None });
    let view = d.allocate_id(&mut ids).unwrap();
    d.add_views([Arc::new(View {
        id: view,
        sheet: d.sheets[0].id,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([100.0, 100.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
    })]);
    (d, view, ids)
}

fn edge() -> Controls {
    Controls::Edge { edge: ModelEdge { body: "Part".into(), origin_feature: 1, name: "top".into(), path: Vec::new() }, along: None }
}

fn zone(value_mm: f64) -> Zone {
    Zone { value_mm, shape: ZoneShape::Width, material: None, projected_height_mm: None }
}

fn datum(d: &mut Drawing, ids: &mut IdSource, view: u64, letters: &str) -> u64 {
    let id = d.allocate_id(ids).unwrap();
    d.datum_features.add([Arc::new(DatumFeature { id, view, controls: edge(), at: [0.0, -20.0], letters: letters.into() })]);
    id
}

fn frame(d: &mut Drawing, ids: &mut IdSource, view: u64, characteristic: Characteristic, datums: &[&str]) -> u64 {
    let id = d.allocate_id(ids).unwrap();
    let datums = datums.iter().map(|l| DatumReference { identifier: (*l).into(), material: None }).collect();
    d.feature_frames.add([Arc::new(FeatureFrame { id, view, controls: edge(), at: [10.0, 30.0], characteristic, zone: zone(0.05), datums })]);
    id
}

#[test]
fn the_next_letter_skips_i_o_q_and_taken_ones_then_goes_to_two() {
    assert_eq!(next_letter([]).as_deref(), Some("A"));
    assert_eq!(next_letter(["A", "B"]).as_deref(), Some("C"));
    assert_eq!(next_letter(["A", "B", "C", "D", "E", "F", "G", "H"]).as_deref(), Some("J"));
    let all: Vec<String> = LETTERS.chars().map(String::from).collect();
    assert_eq!(next_letter(all.iter().map(String::as_str)).as_deref(), Some("AA"));
    assert!(check_letters("I").is_err() && check_letters("a").is_err() && check_letters("ABC").is_err());
    assert!(check_letters("AB").is_ok());
}

#[test]
fn the_standard_follows_the_first_sheet_until_one_is_chosen() {
    assert_eq!(drawing(PaperSize::A3).0.gdt_standard_in_use(), Standard::Iso1101_2017Iso5459_2024);
    let (mut d, ..) = drawing(PaperSize::AnsiB);
    assert_eq!(d.gdt_standard_in_use(), Standard::AsmeY14_5_2018);
    d.gdt_standard = Some(Standard::Iso1101_2017Iso5459_2024);
    assert_eq!(d.gdt_standard_in_use(), Standard::Iso1101_2017Iso5459_2024);
}

#[test]
fn frames_and_datums_save_and_read_back_and_an_old_drawing_saves_none() {
    let (mut d, view, mut ids) = drawing(PaperSize::A3);
    let plain = d.to_json().unwrap();
    assert!(!plain.contains("feature_frames") && !plain.contains("datum_features") && !plain.contains("gdt_standard"));
    datum(&mut d, &mut ids, view, "A");
    frame(&mut d, &mut ids, view, Characteristic::Perpendicularity, &["A"]);
    d.gdt_standard = Some(Standard::AsmeY14_5_2018);
    d.validate().unwrap();
    let read = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(read.feature_frames, d.feature_frames);
    assert_eq!(read.datum_features, d.datum_features);
    assert_eq!(read.gdt_standard, d.gdt_standard);
    assert!(read.gdt_findings().is_empty());
}

#[test]
fn a_missing_letter_a_refused_grammar_and_a_repeated_letter_need_attention_and_are_kept() {
    let (mut d, view, mut ids) = drawing(PaperSize::AnsiB);
    let first_a = datum(&mut d, &mut ids, view, "A");
    // Ids are random: the one after the first by id is the repeat.
    let second_a = datum(&mut d, &mut ids, view, "A").max(first_a);
    let names_b = frame(&mut d, &mut ids, view, Characteristic::Parallelism, &["A", "B"]);
    // Position needs a feature of size: an edge is a surface.
    let position = frame(&mut d, &mut ids, view, Characteristic::Position, &["A"]);
    d.validate().unwrap();
    let found = d.gdt_findings();
    assert!(found.contains(&Attention::MissingDatum { frame: names_b, letters: "B".into() }), "{found:?}");
    assert!(found.iter().any(|f| matches!(f, Attention::InvalidFrame { frame, .. } if *frame == position)), "{found:?}");
    assert!(found.contains(&Attention::DuplicateDatum { datum: second_a, letters: "A".into() }), "{found:?}");
    assert_eq!(d.frames_naming("A"), {
        let mut both = vec![names_b, position];
        both.sort_unstable();
        both
    });
}

#[test]
fn a_frame_on_a_removed_view_or_dimension_goes_with_it_and_a_removed_datum_leaves_its_frames() {
    let (mut d, view, mut ids) = drawing(PaperSize::A3);
    let a = datum(&mut d, &mut ids, view, "A");
    let f = frame(&mut d, &mut ids, view, Characteristic::Flatness, &[]);
    let refers = frame(&mut d, &mut ids, view, Characteristic::Parallelism, &["A"]);
    d.remove_objects(&OnSheet { datum_features: vec![a], ..Default::default() });
    assert!(d.feature_frame(refers).is_some(), "a frame naming a deleted datum stays");
    assert_eq!(d.gdt_findings(), vec![Attention::MissingDatum { frame: refers, letters: "A".into() }]);
    let on = d.with_contents(vec![view]);
    let mut both = vec![f, refers];
    both.sort_unstable();
    assert_eq!(on.feature_frames, both);
    d.remove_objects(&on);
    assert!(d.feature_frames.is_empty());
}

#[test]
fn a_damaged_record_is_refused_when_read() {
    let (mut d, view, mut ids) = drawing(PaperSize::A3);
    let id = d.allocate_id(&mut ids).unwrap();
    let mut bad = FeatureFrame {
        id,
        view,
        controls: edge(),
        at: [1e9, 0.0],
        characteristic: Characteristic::Flatness,
        zone: Zone { value_mm: 0.1, shape: ZoneShape::Width, material: Some(MaterialModifier::Maximum), projected_height_mm: None },
        datums: Vec::new(),
    };
    d.feature_frames.add([Arc::new(bad.clone())]);
    assert!(d.validate().is_err(), "a place off the paper");
    bad.at = [0.0, 0.0];
    bad.controls = Controls::Dimension(12345);
    d.feature_frames.clear();
    d.feature_frames.add([Arc::new(bad.clone())]);
    assert!(d.validate().is_err(), "a dimension the drawing doesn't have");
    bad.controls = edge();
    bad.datums = ["A", "B", "C", "D"].iter().map(|l| DatumReference { identifier: (*l).into(), material: None }).collect();
    d.feature_frames.clear();
    d.feature_frames.add([Arc::new(bad)]);
    assert!(d.validate().is_err(), "four datums");
}

#[test]
fn choices_close_what_the_pick_and_standard_refuse_with_the_reason() {
    use Characteristic::*;
    let closed = |c: &Choices, which: Characteristic| c.characteristics.iter().find(|(k, _)| *k == which).and_then(|(_, why)| why.clone());
    let surface = choices(Standard::AsmeY14_5_2018, Feature::Surface, Flatness);
    assert!(closed(&surface, Flatness).is_none() && closed(&surface, Perpendicularity).is_none());
    assert!(closed(&surface, Position).is_some(), "position needs a feature of size");
    assert!(closed(&surface, Concentricity).is_some(), "ASME has no concentricity");
    assert!(surface.material.is_some() && surface.diameter.is_some(), "a surface's flatness takes neither");
    assert!(surface.datums.is_some() && !surface.needs_datum, "form tolerances have no datums");
    let size = choices(Standard::AsmeY14_5_2018, Feature::DerivedFeatureOfSize, Position);
    assert!(closed(&size, Position).is_none());
    assert!(size.material.is_none() && size.diameter.is_none() && size.projected.is_none() && size.datums.is_none());
    let iso = choices(Standard::Iso1101_2017Iso5459_2024, Feature::DerivedFeatureOfSize, Concentricity);
    assert!(closed(&iso, Concentricity).is_none() && iso.needs_datum);
    assert!(iso.projected.is_some(), "an in-frame projected height is ASME position only");
    let runout = choices(Standard::AsmeY14_5_2018, Feature::Surface, CircularRunout);
    assert!(runout.needs_datum && runout.datums.is_none() && runout.material.is_some());
}
