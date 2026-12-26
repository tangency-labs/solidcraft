use std::collections::BTreeSet;
use std::sync::Arc;

use super::*;
use crate::drafting_profile::DraftingProfile;
use crate::drawing::Source;
use crate::drawing::dimension::{ModelEdge, ModelFace};
use crate::drawing::view::{View, ViewKind, ViewPlace};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::ids::IdSource;
use solidcraft_feature_weld::symbol_drawing::{Convention, IdentificationLine, Kind, Size, Weld, WeldSide};
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
use solidcraft_geom::drawing_view::NamedView;

fn drawing() -> (Drawing, u64, IdSource) {
    let mut ids = IdSource::seeded(33763);
    let mut d =
        Drawing::new("Part", "en", "Sheet 1", Sheet::standard(PaperSize::A3, Orientation::Landscape), None, &BTreeSet::new(), &mut ids).unwrap();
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

fn face() -> Controls {
    Controls::Face { face: ModelFace { body: "Part".into(), origin_feature: 1, name: "bore".into(), path: Vec::new() }, end: [5.0, -3.0] }
}

fn fillet() -> Weld {
    Weld {
        arrow_side: Some(WeldSide {
            kind: Kind::Fillet,
            size: Some(Size::Leg(3.0)),
            length_mm: None,
            intermittent: None,
            contour: None,
            gap_mm: None,
            angle_deg: None,
        }),
        other_side: None,
        all_round: false,
        field: false,
        tail: None,
    }
}

fn annotation(d: &mut Drawing, ids: &mut IdSource, view: u64) -> u64 {
    let id = d.allocate_id(ids).unwrap();
    d.weld_annotations.add([Arc::new(WeldAnnotation { id, view, controls: edge(), at: [10.0, 20.0], weld: fillet(), system_b: false })]);
    id
}

#[test]
fn weld_annotations_save_and_read_back_and_a_drawing_without_any_saves_none() {
    let (mut d, view, mut ids) = drawing();
    let plain = d.to_json().unwrap();
    assert!(!plain.contains("weld_annotations"));
    let id = annotation(&mut d, &mut ids, view);
    d.validate().unwrap();
    let json = d.to_json().unwrap();
    assert!(json.contains("weld_annotations"));
    let read = Drawing::from_json(&json).unwrap();
    assert_eq!(read.weld_annotations, d.weld_annotations);
    assert_eq!(read.weld_annotation(id), d.weld_annotation(id));
    assert!(read.has_object(id));

    // An older drawing: the field absent, the record opening unchanged.
    let old = Drawing::from_json(&plain).unwrap();
    assert!(old.weld_annotations.is_empty());
    // The convention is never saved: only `system_b` is, and only when set.
    let saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(saved["weld_annotations"][0].get("convention").is_none(), "no convention is saved: {saved}");
    assert!(saved["weld_annotations"][0].get("system_b").is_none(), "system_b false is not saved: {saved}");
    // A record saved without system_b reads as system A.
    let defaulted = Drawing::from_value(saved).unwrap();
    assert!(!defaulted.weld_annotation(id).unwrap().system_b);
    // system_b true is saved and read back.
    let mut b = d.clone();
    b.weld_annotations.clear();
    b.weld_annotations.add([Arc::new(WeldAnnotation { id, view, controls: edge(), at: [10.0, 20.0], weld: fillet(), system_b: true })]);
    let json_b = b.to_json().unwrap();
    let saved_b: serde_json::Value = serde_json::from_str(&json_b).unwrap();
    assert_eq!(saved_b["weld_annotations"][0]["system_b"], serde_json::json!(true), "{json_b}");
    assert!(Drawing::from_json(&json_b).unwrap().weld_annotation(id).unwrap().system_b);
}

#[test]
fn the_drafting_profile_picks_the_convention() {
    let library = DraftingProfile::library();
    let profile = |id: &str| library.iter().find(|p| p.id == id).unwrap();
    for iso in [profile("iso_decimal_point"), profile("iso_129_1")] {
        assert_eq!(drawn_convention(iso, false), Convention::Iso2553_2019A { identification: IdentificationLine::Below });
        assert_eq!(drawn_convention(iso, true), Convention::Iso2553_2019B);
    }
    let asme = profile("asme_y14_5");
    assert_eq!(drawn_convention(asme, false), Convention::AwsA2_4_2020);
    assert_eq!(drawn_convention(asme, true), Convention::AwsA2_4_2020, "the ASME profile draws AWS whatever system_b says");
    // The id is only a name: a company's copy draws what the profile it was made from does.
    let shop = |of: &DraftingProfile| DraftingProfile { id: "shop".into(), ..of.clone() };
    assert_eq!(drawn_convention(&shop(asme), false), Convention::AwsA2_4_2020);
    assert_eq!(drawn_convention(&shop(profile("iso_129_1")), true), Convention::Iso2553_2019B);
}

#[test]
fn a_weld_on_a_removed_view_goes_with_it() {
    let (mut d, view, mut ids) = drawing();
    let id = annotation(&mut d, &mut ids, view);
    let on = d.with_contents(vec![view]);
    assert_eq!(on.weld_annotations, vec![id]);
    assert!(on.contains(id));
    d.remove_objects(&on);
    assert!(d.weld_annotations.is_empty());
    assert!(d.weld_annotation(id).is_none());
}

#[test]
fn a_damaged_weld_annotation_is_refused_when_read() {
    let (mut d, view, mut ids) = drawing();
    let mut bad = WeldAnnotation { id: d.allocate_id(&mut ids).unwrap(), view, controls: edge(), at: [1e9, 0.0], weld: fillet(), system_b: true };
    let set = |d: &mut Drawing, record: WeldAnnotation| {
        d.weld_annotations.clear();
        d.weld_annotations.add([Arc::new(record)]);
    };
    set(&mut d, bad.clone());
    assert!(d.validate().is_err(), "an elbow off the paper");

    bad.at = [f64::NAN, 0.0];
    set(&mut d, bad.clone());
    assert!(d.validate().is_err(), "an elbow that is not a finite place");

    bad.at = [0.0, 0.0];
    bad.controls = Controls::Dimension(12345);
    set(&mut d, bad.clone());
    assert!(d.validate().is_err(), "a weld symbol does not point at a dimension");

    bad.controls = match edge() {
        Controls::Edge { edge, .. } => Controls::Edge { edge, along: Some(1.5) },
        other => other,
    };
    set(&mut d, bad.clone());
    assert!(d.validate().is_err(), "where its leader ends along its edge is a part of it from 0 to 1");

    bad.controls = edge();
    bad.view = 12345;
    set(&mut d, bad.clone());
    assert!(d.validate().is_err(), "on a view the drawing doesn't have");

    bad.view = view;
    bad.weld = Weld { arrow_side: None, other_side: None, all_round: false, field: false, tail: None };
    set(&mut d, bad);
    assert!(d.validate().is_err(), "a weld with no kind and no tail");
}

#[test]
fn more_weld_annotations_than_the_cap_are_refused() {
    let (mut d, view, mut ids) = drawing();
    let new_ids: Vec<u64> = (0..=MAX_WELD_ANNOTATIONS).map(|_| d.allocate_id(&mut ids).unwrap()).collect();
    for id in new_ids {
        d.weld_annotations.add([Arc::new(WeldAnnotation { id, view, controls: edge(), at: [0.0, 0.0], weld: fillet(), system_b: true })]);
    }
    assert!(d.validate().is_err(), "more than {MAX_WELD_ANNOTATIONS} weld annotations");
}

#[test]
fn a_newer_drawings_weld_annotation_this_build_cant_read_is_kept_on_save() {
    use crate::format::DRAWING;
    use serde_json::json;

    let (mut d, view, mut ids) = drawing();
    annotation(&mut d, &mut ids, view);
    let mut file: serde_json::Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    file["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    file["weld_annotations"][0]["future"] = json!(true);
    let opened = Drawing::from_value(file.clone()).unwrap();
    assert!(opened.weld_annotations.is_empty(), "the unreadable record is set aside, not read");
    assert!(
        opened.newer_file.as_ref().unwrap().not_understood.iter().any(|why| why.starts_with("weld annotation")),
        "{:?}",
        opened.newer_file.as_ref().unwrap().not_understood
    );
    let saved: serde_json::Value = serde_json::from_str(&opened.to_json().unwrap()).unwrap();
    assert_eq!(saved["weld_annotations"], file["weld_annotations"]);
    assert_eq!(saved["format"], file["format"]);
}

#[test]
fn resolving_a_weld_whose_reference_is_gone_loses_only_its_leader() {
    let (mut d, view, mut ids) = drawing();
    let id = annotation(&mut d, &mut ids, view);
    let record = d.weld_annotation(id).unwrap().clone();
    let doc = crate::Document::new("Part");
    let (status, point) = doc.resolve_weld(&crate::Model::default(), &d, &record);
    assert!(matches!(status, Status::Lost(..)), "{status:?}");
    assert!(point.is_none());
    // The record itself is untouched: it is still on the drawing, waiting on its reference.
    assert_eq!(d.weld_annotation(id), Some(&record));
}

#[test]
fn a_weld_on_a_curved_face_outline_saves_and_reads_back() {
    let (mut d, view, mut ids) = drawing();
    let id = d.allocate_id(&mut ids).unwrap();
    d.weld_annotations.add([Arc::new(WeldAnnotation { id, view, controls: face(), at: [10.0, 20.0], weld: fillet(), system_b: true })]);
    d.validate().unwrap();
    let read = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(read.weld_annotations, d.weld_annotations);
    assert!(matches!(read.weld_annotation(id).unwrap().controls, Controls::Face { ref end, .. } if *end == [5.0, -3.0]));
}

#[test]
fn a_template_refuses_weld_annotations_and_from_drawing_drops_them_with_their_view() {
    let (mut d, view, mut ids) = drawing();
    annotation(&mut d, &mut ids, view);
    let err = crate::drawing::template::check(&d).unwrap_err().to_string();
    assert!(err.contains("weld annotations"), "{err}");
    let made = crate::drawing::template::from_drawing(&d).unwrap();
    assert!(made.weld_annotations.is_empty() && made.views.is_empty(), "a template drops the view and its welds");
    assert_eq!(d.weld_annotations.len(), 1, "the source drawing is unchanged");
}

#[test]
fn renaming_a_body_rewrites_what_a_weld_annotation_points_at() {
    let (mut d, view, mut ids) = drawing();
    let id = annotation(&mut d, &mut ids, view);
    let renamed = crate::drawing::with_bodies_renamed(&d, &[("Part", "Bracket")]).expect("the drawing names Part");
    let controls = &renamed.weld_annotation(id).unwrap().controls;
    assert!(matches!(controls, Controls::Edge { edge, .. } if edge.body == "Bracket"), "{controls:?}");
    renamed.validate().unwrap();
}
