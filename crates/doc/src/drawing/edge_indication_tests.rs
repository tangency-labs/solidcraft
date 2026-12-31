use std::collections::BTreeSet;
use std::sync::Arc;

use super::*;
use crate::drawing::Source;
use crate::drawing::view::{View, ViewKind, ViewPlace};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::ids::IdSource;
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::edge_indication::{Direction, Limits, Sign};

/// An A3 sheet with one front view of the drawing's own design.
fn drawing() -> (Drawing, u64, IdSource) {
    let mut ids = IdSource::seeded(37705);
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

fn burr() -> Indication {
    Indication { limits: Limits::One { sign: Sign::Plus, size_mm: 0.3 }, direction: None, all_round: false }
}

fn record(id: u64, view: u64) -> EdgeIndication {
    let edge = ModelEdge { body: "Part".into(), origin_feature: 1, name: "top".into(), path: Vec::new() };
    EdgeIndication { id, view, edge, along: None, at: [10.0, 20.0], indication: burr() }
}

fn placed(d: &mut Drawing, ids: &mut IdSource, view: u64) -> u64 {
    let id = d.allocate_id(ids).unwrap();
    d.edge_indications.add([Arc::new(record(id, view))]);
    id
}

#[test]
fn edge_indications_save_and_read_back_and_a_drawing_without_any_saves_none() {
    let (mut d, view, mut ids) = drawing();
    let plain = d.to_json().unwrap();
    assert!(!plain.contains("edge_indications"));
    assert!(Drawing::from_json(&plain).unwrap().edge_indications.is_empty(), "an older drawing opens unchanged");
    let first = placed(&mut d, &mut ids, view);
    let second = d.allocate_id(&mut ids).unwrap();
    let whole = Indication { limits: Limits::Two { upper_mm: -0.2, lower_mm: -0.5 }, direction: Some(Direction::Vertical), all_round: true };
    d.edge_indications.add([Arc::new(EdgeIndication { along: Some(0.25), indication: whole, ..record(second, view) })]);
    d.validate().unwrap();
    let json = d.to_json().unwrap();
    let read = Drawing::from_json(&json).unwrap();
    assert_eq!(read.edge_indications, d.edge_indications);
    assert!(read.has_object(first) && read.has_object(second));
    let saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    let plain = saved["edge_indications"].as_array().unwrap().iter().find(|e| e["id"] == crate::ids::encode(first)).unwrap();
    assert_eq!(plain["indication"], serde_json::json!({"limits": {"one": {"sign": "plus", "size_mm": 0.3}}}), "only what is set is saved");
    assert!(plain.get("along").is_none());
}

#[test]
fn an_edge_indication_goes_with_its_view_and_with_its_body_when_that_is_renamed() {
    let (mut d, view, mut ids) = drawing();
    let id = placed(&mut d, &mut ids, view);
    let renamed = crate::drawing::with_bodies_renamed(&d, &[("Part", "Bracket")]).unwrap();
    assert_eq!(renamed.edge_indication(id).unwrap().edge.body, "Bracket");
    let on = d.with_contents(vec![view]);
    assert_eq!(on.edge_indications, vec![id]);
    assert!(on.contains(id) && !on.is_empty());
    d.remove_objects(&on);
    assert!(d.edge_indication(id).is_none());
}

#[test]
fn a_damaged_edge_indication_is_refused() {
    let (d, view, mut ids) = drawing();
    let id = d.allocate_id(&mut ids).unwrap();
    let good = record(id, view);
    let with = |record: EdgeIndication| {
        let mut d = d.clone();
        d.edge_indications.add([Arc::new(record)]);
        d.validate()
    };
    with(good.clone()).unwrap();
    let limits = |size_mm: f64| Indication { limits: Limits::One { sign: Sign::Plus, size_mm }, ..burr() };
    for (bad, why) in [
        (EdgeIndication { at: [1e9, 0.0], ..good.clone() }, "a place off the paper"),
        (EdgeIndication { at: [f64::NAN, 0.0], ..good.clone() }, "a place that is no number"),
        (EdgeIndication { along: Some(1.5), ..good.clone() }, "a leader past the edge's end"),
        (EdgeIndication { along: Some(f64::NAN), ..good.clone() }, "a leader at no place"),
        (EdgeIndication { view: 12345, ..good.clone() }, "a view the drawing doesn't have"),
        (EdgeIndication { indication: limits(0.0), ..good.clone() }, "a limit of nothing"),
        (EdgeIndication { indication: limits(f64::INFINITY), ..good.clone() }, "a limit without end"),
    ] {
        assert!(with(bad).is_err(), "{why}");
    }
    let mut crowded = d.clone();
    let many: Vec<_> = (0..=MAX_EDGE_INDICATIONS).map(|_| Arc::new(record(d.allocate_id(&mut ids).unwrap(), view))).collect();
    crowded.edge_indications.add(many);
    assert!(crowded.validate().is_err(), "more than {MAX_EDGE_INDICATIONS}");
}

#[test]
fn a_newer_drawings_edge_indication_this_build_cant_read_is_kept_on_save() {
    use crate::format::DRAWING;
    use serde_json::json;

    let (mut d, view, mut ids) = drawing();
    placed(&mut d, &mut ids, view);
    let mut file: serde_json::Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    file["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    file["edge_indications"][0]["future"] = json!(true);
    let opened = Drawing::from_value(file.clone()).unwrap();
    assert!(opened.edge_indications.is_empty(), "set aside, not read");
    let unread = &opened.newer_file.as_ref().unwrap().not_understood;
    assert!(unread.iter().any(|why| why.starts_with("edge indication")), "{unread:?}");
    let saved: serde_json::Value = serde_json::from_str(&opened.to_json().unwrap()).unwrap();
    assert_eq!(saved["edge_indications"], file["edge_indications"]);
}

#[test]
fn an_edge_that_is_gone_loses_only_the_leader() {
    let (mut d, view, mut ids) = drawing();
    let id = placed(&mut d, &mut ids, view);
    let (status, point) = crate::Document::new("Part").resolve_edge_indication(&crate::Model::default(), d.edge_indication(id).unwrap());
    assert!(matches!(status, Status::Lost(..)) && point.is_none(), "{status:?}");
    assert!(d.edge_indication(id).is_some());
}
