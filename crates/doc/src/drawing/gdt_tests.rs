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
        name: String::new(),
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
    d.feature_frames.add([Arc::new(FeatureFrame {
        id,
        view,
        controls: edge(),
        at: [10.0, 30.0],
        characteristic,
        zone: zone(0.05),
        tolerance_text: String::new(),
        datums,
    })]);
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

/// A frame or a datum alone keeps the standard too, a drawing with only a view on it doesn't, and a
/// standard already chosen is never replaced.
#[test]
fn a_new_paper_keeps_the_standard_of_what_is_written_in_it() {
    let (iso, asme) = (Standard::Iso1101_2017Iso5459_2024, Standard::AsmeY14_5_2018);
    let on_ansi = |before: &Drawing| {
        let mut d = before.clone();
        Arc::make_mut(&mut d.sheets[0]).sheet.size = SheetSize::Standard(PaperSize::AnsiC);
        d.keep_standard(before);
        (d.gdt_standard, d.gdt_standard_in_use())
    };
    let (plain, view, mut ids) = drawing(PaperSize::A3);
    assert_eq!(on_ansi(&plain), (None, asme), "nothing written in it: the paper's");
    let mut with_datum = plain.clone();
    datum(&mut with_datum, &mut ids, view, "A");
    assert_eq!(on_ansi(&with_datum), (Some(iso), iso));
    let mut with_frame = plain.clone();
    frame(&mut with_frame, &mut ids, view, Characteristic::Flatness, &[]);
    assert_eq!(on_ansi(&with_frame), (Some(iso), iso));
    with_frame.gdt_standard = Some(asme);
    assert_eq!(on_ansi(&with_frame), (Some(asme), asme), "the one chosen");
    // A change that isn't of its paper records nothing, so the drawing saves as before.
    let mut renamed = with_datum.clone();
    renamed.name = "Other".into();
    renamed.keep_standard(&with_datum);
    assert_eq!(renamed.gdt_standard, None);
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

/// #35507: a frame on a hole's axis, picked by its rim or its wall, saves `{"axis": …}` with the
/// pick inside and reads back the same; its grammar is a feature of size's, for position and
/// concentricity only. An edge or a face's outline saved before reads as it always did.
#[test]
fn a_frame_on_a_holes_axis_saves_its_pick_and_takes_position_or_concentricity_only() {
    let (mut d, view, mut ids) = drawing(PaperSize::A3);
    datum(&mut d, &mut ids, view, "A");
    let rim = ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: vec![7] };
    let wall = ModelFace { body: "Part".into(), origin_feature: 1, name: "wall".into(), path: Vec::new() };
    let diameter = Zone { value_mm: 0.1, shape: ZoneShape::Diameter, material: Some(MaterialModifier::Maximum), projected_height_mm: None };
    let mut add = |d: &mut Drawing, controls: Controls, characteristic: Characteristic, zone: Zone| {
        let id = d.allocate_id(&mut ids).unwrap();
        let datums = vec![DatumReference { identifier: "A".into(), material: None }];
        d.feature_frames.add([Arc::new(FeatureFrame {
            id,
            view,
            controls,
            at: [10.0, 30.0],
            characteristic,
            zone,
            tolerance_text: String::new(),
            datums,
        })]);
        id
    };
    let on_rim = add(&mut d, Controls::Axis(AxisPick::Edge { edge: rim.clone(), along: Some(0.25) }), Characteristic::Position, diameter.clone());
    let coaxial = Zone { material: None, ..diameter.clone() };
    let on_wall = add(&mut d, Controls::Axis(AxisPick::Face { face: wall.clone(), end: [6.0, 0.0] }), Characteristic::Concentricity, coaxial);
    d.gdt_standard = Some(Standard::Iso1101_2017Iso5459_2024);
    d.validate().unwrap();
    let json = d.to_json().unwrap();
    let saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    let saved_controls = |id: u64| {
        let frames = saved["feature_frames"].as_array().unwrap();
        frames.iter().find(|f| f["id"] == serde_json::json!(crate::ids::encode(id))).unwrap()["controls"].clone()
    };
    assert_eq!(saved_controls(on_rim)["axis"]["edge"]["edge"]["name"], "rim", "{json}");
    assert_eq!(saved_controls(on_rim)["axis"]["edge"]["along"], 0.25, "{json}");
    assert_eq!(saved_controls(on_wall)["axis"]["face"]["face"]["name"], "wall", "{json}");
    assert_eq!(saved_controls(on_wall)["axis"]["face"]["end"], serde_json::json!([6.0, 0.0]), "{json}");
    let read = Drawing::from_json(&json).unwrap();
    assert_eq!(read.feature_frames, d.feature_frames);
    assert!(read.gdt_findings().is_empty(), "{:?}", read.gdt_findings());
    for id in [on_rim, on_wall] {
        let f = read.feature_frame(id).unwrap();
        assert_eq!(f.controls.feature(), Feature::DerivedFeatureOfSize);
        assert_eq!(f.controls.surface().feature(), Feature::Surface, "its pick is the surface it shows");
        assert_eq!(f.controls.surface().axis(), f.controls, "and that pick's axis is the frame's");
    }
    assert_eq!(read.feature_frame(on_rim).unwrap().controls.reference(), Some(Reference::Edge(&rim)));
    assert_eq!(read.feature_frame(on_wall).unwrap().controls.reference(), Some(Reference::Face(&wall)));
    // An axis for any other characteristic needs attention, with the reason; it is kept.
    let flat = add(&mut d, Controls::Axis(AxisPick::Edge { edge: rim.clone(), along: None }), Characteristic::Flatness, zone(0.05));
    let symmetry = add(&mut d, Controls::Axis(AxisPick::Face { face: wall, end: [0.0, 0.0] }), Characteristic::Symmetry, zone(0.05));
    d.validate().unwrap();
    for id in [flat, symmetry] {
        assert!(d.gdt_findings().contains(&Attention::InvalidFrame { frame: id, why: AXIS_TAKES_ONLY.into() }), "{:?}", d.gdt_findings());
    }
    assert_eq!(d.feature_frame(flat).unwrap().check(Standard::Iso1101_2017Iso5459_2024), Err(AXIS_TAKES_ONLY.into()));
    // A position frame on an edge saved before stays a surface, needing attention as it did.
    let old = add(&mut d, edge(), Characteristic::Position, diameter);
    assert!(
        d.gdt_findings()
            .iter()
            .any(|f| matches!(f, Attention::InvalidFrame { frame, why } if *frame == old && why.contains("derived feature of size")))
    );
}

/// A datum feature takes no axis, and an axis keeps its pick's own rules: both are refused when
/// a drawing is read.
#[test]
fn an_axis_on_a_datum_or_with_a_bad_pick_is_refused_when_read() {
    let (mut d, view, mut ids) = drawing(PaperSize::A3);
    let rim = ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: Vec::new() };
    let id = d.allocate_id(&mut ids).unwrap();
    d.datum_features.add([Arc::new(DatumFeature {
        id,
        view,
        controls: Controls::Axis(AxisPick::Edge { edge: rim.clone(), along: None }),
        at: [0.0, -20.0],
        letters: "A".into(),
    })]);
    assert!(d.validate().unwrap_err().to_string().contains("not an axis"));
    d.datum_features.clear();
    let id = d.allocate_id(&mut ids).unwrap();
    let mut bad = FeatureFrame {
        id,
        view,
        controls: Controls::Axis(AxisPick::Edge { edge: rim, along: Some(2.0) }),
        at: [0.0, 0.0],
        characteristic: Characteristic::Position,
        zone: zone(0.1),
        tolerance_text: String::new(),
        datums: Vec::new(),
    };
    d.feature_frames.add([Arc::new(bad.clone())]);
    assert!(d.validate().is_err(), "a leader end past the edge's end");
    bad.controls = Controls::Axis(AxisPick::Face {
        face: ModelFace { body: "Part".into(), origin_feature: 1, name: "wall".into(), path: Vec::new() },
        end: [1e9, 0.0],
    });
    d.feature_frames.clear();
    d.feature_frames.add([Arc::new(bad)]);
    assert!(d.validate().is_err(), "a leader end off the paper");
    // An axis inside an axis, or a dimension's, is no record.
    for nested in [r#"{"axis":{"axis":{"edge":{}}}}"#, r#"{"axis":{"dimension":"0000000000001"}}"#] {
        assert!(serde_json::from_str::<Controls>(nested).is_err(), "{nested}");
    }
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
        tolerance_text: String::new(),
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
    bad.tolerance_text = "a word".into();
    d.feature_frames.clear();
    d.feature_frames.add([Arc::new(bad.clone())]);
    assert!(d.validate().is_err(), "a text the lettering doesn't have");
    bad.tolerance_text.clear();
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
    // On a size, runout needs a diameter, where its options are a surface's; the rest stay a size's.
    for standard in [Standard::AsmeY14_5_2018, Standard::Iso1101_2017Iso5459_2024] {
        let round = choices(standard, Feature::DiameterOfSize, CircularRunout);
        let size = choices(standard, Feature::DerivedFeatureOfSize, CircularRunout);
        for ((c, open), (_, on_size)) in round.characteristics.iter().zip(&size.characteristics) {
            if matches!(c, CircularRunout | TotalRunout) {
                assert_eq!((open.as_deref(), on_size.as_deref()), (None, Some(gdt::RUNOUT_NEEDS_SURFACE)));
            } else {
                assert_eq!(open, on_size, "{c:?}");
            }
        }
        assert!(round.needs_datum && round.datums.is_none() && round.material.is_some() && round.diameter.is_some());
    }
}

/// Only a cylinder's and a circular edge's diameter take runout, of all a dimension can measure.
#[test]
fn a_diameter_is_a_cylinders_or_a_circular_edges() {
    let face = || ModelFace { body: "Part".into(), origin_feature: 1, name: "side".into(), path: Vec::new() };
    let rim = || ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: Vec::new() };
    assert!(is_diameter(&DimensionKind::Cylinder { face: face() }));
    assert!(is_diameter(&DimensionKind::Radial { edge: rim(), diameter: true, linear: None }));
    assert!(!is_diameter(&DimensionKind::Radial { edge: rim(), diameter: false, linear: None }));
    for other in [DimensionKind::Sphere { face: face() }, DimensionKind::Cone { face: face() }, DimensionKind::Torus { face: face() }] {
        assert!(!is_diameter(&other), "{other:?}");
    }
}

/// A model annotation plane (RFC 0025) on XY in component 0, with datum A on a face and a frame on
/// an edge naming it.
fn model_plane() -> crate::annotations::AnnotationPlane {
    use crate::annotations::{AnnotationPlane, ModelControls, ModelDatum, ModelFrame, PlaneSource};
    let face = ModelFace { body: "Box".into(), origin_feature: 1, name: "f:bottom".into(), path: Vec::new() };
    let edge = ModelEdge { body: "Box".into(), origin_feature: 1, name: "f:top|f:front".into(), path: Vec::new() };
    AnnotationPlane {
        id: 10,
        component: 0,
        name: "Front".into(),
        on: PlaneSource::Plane { plane: crate::PlaneRef::Origin { name: "XZ".into() } },
        sketch: solidcraft_sketch::Sketch::new(),
        frames: vec![ModelFrame {
            id: 12,
            controls: ModelControls::Edge { edge, along: Some(0.5) },
            at: [10.0, 40.0],
            characteristic: Characteristic::Parallelism,
            zone: Zone { value_mm: 0.05, shape: ZoneShape::Width, material: None, projected_height_mm: None },
            datums: vec![DatumReference { identifier: "A".into(), material: None }],
            filters: Vec::new(),
            checks: Vec::new(),
        }],
        datums: vec![ModelDatum {
            id: 11,
            controls: ModelControls::Face { face, at: Vec3::new(40.0, 20.0, 0.0) },
            at: [0.0, -10.0],
            letters: "A".into(),
        }],
        textures: Vec::new(),
        hidden: false,
    }
}

/// Every kind of indication the surface texture record holds (#7258): each parameter in each sense
/// with each acceptance rule, each ASME unit with and without a minimum, and each symbol, lay,
/// process and all-round mark.
fn every_indication() -> Vec<solidcraft_geom::surface_texture::Indication> {
    use solidcraft_geom::surface_texture::*;
    use {AcceptanceRule as Rule, AsmeParameter as Asme, IsoParameter as Iso, ToleranceType as Sense};
    let mut specifications = Vec::new();
    for parameter in [Iso::Ra, Iso::Rz, Iso::Rp, Iso::Rv, Iso::Rq, Iso::Rmax, Iso::Rt, Iso::Pt] {
        for acceptance in [Rule::Maximum, Rule::SixteenPercent, Rule::Median] {
            let line = |tolerance, limit_um| IsoParameterLine { parameter, tolerance, limit_um, acceptance };
            specifications.push(vec![line(Sense::Upper, 0.8)]);
            specifications.push(vec![line(Sense::Upper, 0.8), line(Sense::Lower, 0.1)]);
        }
    }
    let mut specifications: Vec<Specification> = specifications.into_iter().map(|lines| Specification::Iso21920_1_2021 { lines }).collect();
    for unit in [AmplitudeUnit::Micrometre, AmplitudeUnit::Microinch] {
        for parameter in [Asme::Ra, Asme::Rq, Asme::Rz, Asme::Rt, Asme::Rp, Asme::Rv] {
            for minimum in [None, Some(0.1)] {
                specifications.push(Specification::AsmeY14_36_2018 { unit, lines: vec![AsmeParameterLine { parameter, maximum: 0.3, minimum }] });
            }
        }
    }
    let plain = |specification| Indication { specification, kind: SymbolKind::AnyProcess, lay: None, process: None, all_round: false };
    let first = specifications.first().cloned().unwrap();
    let mut all: Vec<Indication> = specifications.into_iter().map(plain).collect();
    for kind in [SymbolKind::RemovalRequired, SymbolKind::RemovalProhibited] {
        all.push(Indication { kind, ..plain(first.clone()) });
    }
    for lay in [Lay::Parallel, Lay::Perpendicular, Lay::Crossed, Lay::Multidirectional, Lay::Circular, Lay::Radial, Lay::Particulate] {
        all.push(Indication { lay: Some(lay), ..plain(first.clone()) });
    }
    all.push(Indication { process: Some("ground / geschliffen / 研削".into()), all_round: true, ..plain(first) });
    all
}

/// [`model_plane`] with every indication on its datum's face, each its own texture from id 100.
fn textured_plane() -> crate::annotations::AnnotationPlane {
    let mut plane = model_plane();
    let controls = plane.datums[0].controls.clone();
    plane.textures = every_indication()
        .into_iter()
        .enumerate()
        .map(|(i, indication)| crate::annotations::ModelTexture { id: 100 + i as u64, controls: controls.clone(), at: [40.0, 40.0], indication })
        .collect();
    plane
}

/// #36560: every kind of surface texture record is the same after the design is saved and opened,
/// down to the last digit of its value, and its ids are the design's.
#[test]
fn every_kind_of_surface_texture_survives_saving() {
    let mut doc = crate::Document::new("Plate");
    doc.annotations.planes.push(textured_plane());
    // 8 ISO parameters × 3 rules × (one limit, two limits), 2 units × 6 ASME parameters × (maximum,
    // range), 2 more symbols, 7 lays and one with a process and the all-round mark.
    assert_eq!(doc.annotations.planes[0].textures.len(), 48 + 24 + 2 + 7 + 1);
    let json = serde_json::to_string(&doc).unwrap();
    let back: crate::Document = serde_json::from_str(&json).unwrap();
    assert_eq!(back.annotations, doc.annotations);
    assert_eq!(serde_json::to_string(&back).unwrap(), json);
    assert_eq!(back.annotations.texture(181).map(|(p, t)| (p.id, t.indication.all_round)), Some((10, true)));
    assert_eq!(back.next_item_id().unwrap(), 182);
    // Annotations without one are written as before: a release that doesn't know textures reads them.
    doc.annotations.planes[0].textures.clear();
    assert!(!serde_json::to_string(&doc.annotations).unwrap().contains("textures"));
}

#[test]
fn a_surface_texture_keeps_the_records_rules() {
    use crate::annotations::{Annotations, ModelControls};
    use solidcraft_geom::surface_texture::Specification;
    let valid = Annotations { planes: vec![textured_plane()], ..Annotations::default() };
    valid.validate().unwrap();
    // A texture alone is nothing STEP's semantic PMI can hold.
    let mut only = valid.clone();
    only.planes[0].frames.clear();
    only.planes[0].datums.clear();
    assert!(valid.has_pmi() && !only.has_pmi());
    let refused = |change: &dyn Fn(&mut crate::annotations::ModelTexture), why: &str| {
        let mut broken = valid.clone();
        change(&mut broken.planes[0].textures[0]);
        let error = broken.validate().unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
        // A design that says so is not read as if it were whole.
        let mut doc = crate::Document::new("Plate");
        doc.annotations = broken;
        assert!(serde_json::from_str::<crate::Document>(&serde_json::to_string(&doc).unwrap()).is_err());
    };
    let edge = valid.planes[0].frames[0].controls.clone();
    refused(&|t| t.id = 12, "surface texture 12 repeats an id");
    refused(&|t| t.id = 0, "surface texture 0 repeats an id");
    refused(&|t| t.controls = edge.clone(), "a surface texture goes on a face");
    refused(&|t| t.controls = ModelControls::Dimension { constraint: "d1".into() }, "a surface texture goes on a face");
    refused(&|t| t.at[1] = 1e300, "its place is at most");
    refused(
        &|t| {
            if let Specification::Iso21920_1_2021 { lines } = &mut t.indication.specification {
                lines[0].limit_um = -0.8;
            }
        },
        "ISO limit must be finite, above zero",
    );
    let mut many = valid.clone();
    let one = many.planes[0].textures[0].clone();
    many.planes[0].textures =
        (0..=crate::annotations::MAX_PER_PLANE as u64).map(|i| crate::annotations::ModelTexture { id: 1000 + i, ..one.clone() }).collect();
    assert!(many.validate().unwrap_err().to_string().contains("1000 surface textures"));
    many.planes[0].textures.pop();
    many.validate().unwrap();
}

#[test]
fn model_annotations_are_saved_with_the_design_and_an_older_design_has_none() {
    let mut doc = crate::Document::new("Plate");
    doc.annotations.planes.push(model_plane());
    doc.annotations.standards.insert(0, Standard::AsmeY14_5_2018);
    let json = serde_json::to_string(&doc).unwrap();
    let back: crate::Document = serde_json::from_str(&json).unwrap();
    assert_eq!(back.annotations, doc.annotations);
    // Model references keep the drawing dimension's saved shape.
    let saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    let datum = &saved["annotations"]["planes"][0]["datums"][0]["controls"]["face"]["face"];
    assert_eq!(*datum, serde_json::json!({"body": "Box", "origin_feature": 1, "name": "f:bottom"}));
    // Ids are shared with every other item of the design.
    assert!(doc.next_item_id().unwrap() > 12);
    // An older design: no annotations at all, and none written back.
    let old: crate::Document = serde_json::from_str(&serde_json::to_string(&crate::Document::new("Old")).unwrap()).unwrap();
    assert!(old.annotations.is_empty());
    assert!(!serde_json::to_string(&old).unwrap().contains("annotations"));
}

#[test]
fn model_annotations_keep_the_gdt_rules_and_list_what_needs_attention_per_component() {
    use crate::annotations::Annotations;
    let mut a = Annotations { planes: vec![model_plane()], ..Annotations::default() };
    a.validate().unwrap();
    assert!(a.findings("mm").is_empty(), "{:?}", a.findings("mm"));
    assert_eq!(a.standard_in_use(0, "mm"), Standard::Iso1101_2017Iso5459_2024);
    assert_eq!(a.standard_in_use(0, "in"), Standard::AsmeY14_5_2018);
    assert_eq!(a.next_datum_letter(0).as_deref(), Some("B"));
    assert_eq!(a.frames_naming(0, "A"), vec![12]);
    // Another component has its own letters: its frame naming A finds no datum.
    let mut other = model_plane();
    (other.id, other.component, other.frames[0].id, other.datums[0].id) = (20, 7, 22, 21);
    other.datums.clear();
    a.planes.push(other);
    assert_eq!(a.findings("mm"), vec![Attention::MissingDatum { frame: 22, letters: "A".into() }]);
    // A repeated letter in one component, and a grammar the standard refuses.
    let mut twice = model_plane();
    (twice.id, twice.frames[0].id, twice.datums[0].id) = (30, 32, 31);
    twice.frames[0].characteristic = Characteristic::Concentricity;
    a.planes.push(twice);
    a.standards.insert(0, Standard::AsmeY14_5_2018);
    let findings = a.findings("mm");
    assert!(findings.contains(&Attention::DuplicateDatum { datum: 31, letters: "A".into() }), "{findings:?}");
    assert!(findings.iter().any(|f| matches!(f, Attention::InvalidFrame { frame: 32, .. })), "{findings:?}");
    // The records' own rules.
    let mut bad = Annotations { planes: vec![model_plane(), model_plane()], ..Annotations::default() };
    assert!(bad.validate().unwrap_err().to_string().contains("repeats an id"));
    bad.planes.truncate(1);
    bad.planes[0].datums[0].letters = "I".into();
    assert!(bad.validate().is_err());
    bad.planes[0].datums[0].letters = "A".into();
    bad.planes[0].name = String::new();
    assert!(bad.validate().is_err());
    bad.planes[0].name = "Front".into();
    bad.planes[0].frames[0].controls = crate::annotations::ModelControls::Dimension { constraint: "d9".into() };
    assert!(bad.validate().unwrap_err().to_string().contains("size dimension"));
    // A file that breaks them is refused, as a drawing that breaks its records' rules is.
    let mut doc = crate::Document::new("Plate");
    doc.annotations = bad;
    assert!(serde_json::from_str::<crate::Document>(&serde_json::to_string(&doc).unwrap()).is_err());
}
