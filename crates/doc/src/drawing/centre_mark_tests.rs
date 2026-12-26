use std::collections::BTreeSet;

use super::*;
use crate::drawing::Source;
use crate::drawing::view::{View, ViewKind, ViewPlace};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::ids::IdSource;
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
use solidcraft_geom::drawing_view::NamedView;

fn marked() -> (Drawing, u64) {
    let mut ids = IdSource::seeded(9419);
    let sheet = Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Part", "en", "Sheet 1", sheet, None, &BTreeSet::new(), &mut ids).unwrap();
    let source = d.allocate_id(&mut ids).unwrap();
    d.sources.push(Source { id: source, path: None });
    let view = d.allocate_id(&mut ids).unwrap();
    d.add_views([Arc::new(View {
        id: view,
        sheet: d.sheets[0].id,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([50.0, 50.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    let id = d.allocate_id(&mut ids).unwrap();
    d.add_centre_marks([Arc::new(CentreMark {
        id,
        view,
        edge: ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: vec![7] }.into(),
        overshoot_mm: 2.0,
        end_overshoot_mm: None,
    })]);
    (d, id)
}

fn with_symbols_and_centres() -> (Drawing, [u64; 3]) {
    use crate::drawing::centre_line::CentreLine;
    use crate::drawing::dimension::{BodyPoint, ModelPoint};
    use crate::drawing::symbol::{Piece, Symbol};
    use cad_values::{Seg2, Vec2};
    use solidcraft_geom::paper::line::LineKind;

    let (mut d, mark) = marked();
    let mut ids = IdSource::seeded(13064);
    let line = d.allocate_id(&mut ids).unwrap();
    let point = |name: &str| {
        ModelPoint::Body(BodyPoint {
            body: "Part".into(),
            origin_feature: 1,
            edges: vec![name.into()],
            centre: true,
            end_of_first: None,
            extreme: None,
            extreme_along: None,
            path: vec![7],
        })
    };
    d.add_centre_lines([Arc::new(CentreLine {
        id: line,
        view: d.views[0].id,
        a: point("rim-a").into(),
        b: point("rim-b").into(),
        overshoot_mm: 2.0,
        end_overshoot_mm: None,
    })]);
    let symbol = d.allocate_id(&mut ids).unwrap();
    d.symbols.add([Arc::new(Symbol {
        id: symbol,
        name: "Target".into(),
        pieces: vec![Piece::Stroke { path: vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(2.0, 0.0) }], closed: false, line: LineKind::Visible }],
    })]);
    (d, [mark, line, symbol])
}

#[test]
fn symbols_and_centre_annotations_keep_distinct_saved_ids() {
    let (mut d, [mark, line, _]) = with_symbols_and_centres();
    d.validate().unwrap();
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), d);
    for id in [mark, line] {
        let mut invalid = d.clone();
        Arc::make_mut(&mut invalid.symbols[0]).id = id;
        assert!(invalid.validate().is_err(), "a symbol and centre annotation cannot share an id");
    }
    let symbols = d.symbols.clone();
    d.remove_sheet(d.sheets[0].id);
    assert!(d.centre_marks.is_empty());
    assert!(d.centre_lines.is_empty());
    assert_eq!(d.symbols, symbols, "drawing-level definitions remain after sheet removal");
}

#[test]
fn known_annotations_remain_editable_in_a_newer_drawing() {
    use crate::format::DRAWING;
    use serde_json::{Value, json};

    let (d, _) = with_symbols_and_centres();
    let mut file: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    file["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    file["future_annotations"] = json!({"policy": "keep"});
    let mut opened = Drawing::from_value(file.clone()).unwrap();
    assert_eq!(opened.centre_marks, d.centre_marks);
    assert_eq!(opened.centre_lines, d.centre_lines);
    assert_eq!(opened.symbols, d.symbols);
    assert_eq!(opened.newer_file.as_ref().unwrap().not_understood, ["field `future_annotations`"]);

    Arc::make_mut(&mut opened.centre_marks[0]).overshoot_mm = 7.0;
    opened.centre_lines.clear();
    Arc::make_mut(&mut opened.symbols[0]).name = "Edited target".into();
    let saved = opened.to_json().unwrap();
    let reopened = Drawing::from_json(&saved).unwrap();
    assert_eq!(reopened.centre_marks, opened.centre_marks);
    assert!(reopened.centre_lines.is_empty());
    assert_eq!(reopened.symbols, opened.symbols);
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["future_annotations"], file["future_annotations"]);
    assert_eq!(saved["format"], file["format"]);
}

#[test]
fn saves_and_reopens_intent_and_removes_it_with_its_sheet() {
    let (mut d, id) = marked();
    d.validate().unwrap();
    let json = d.to_json().unwrap();
    let reopened = Drawing::from_json(&json).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_mark(id).unwrap().edge.edge().unwrap().path, [7]);
    let mut without_marks = d.clone();
    without_marks.centre_marks.clear();
    let old_style = without_marks.to_json().unwrap();
    assert!(!old_style.contains("centre_marks"));
    assert!(Drawing::from_json(&old_style).unwrap().centre_marks.is_empty());
    let sheet = d.sheets[0].id;
    assert_eq!(d.on_sheet(sheet).centre_marks, [id]);
    d.remove_sheet(sheet);
    assert!(d.centre_marks.is_empty());
}

#[test]
fn marks_read_in_id_order_and_unknown_fields_are_refused() {
    let (mut d, id) = marked();
    let mut ids = IdSource::seeded(9420);
    let other = d.allocate_id(&mut ids).unwrap();
    let mut mark = d.centre_mark(id).unwrap().clone();
    mark.id = other;
    d.add_centre_marks([Arc::new(mark)]);
    let mut value: serde_json::Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    value["centre_marks"].as_array_mut().unwrap().reverse();
    assert_eq!(Drawing::from_value(value.clone()).unwrap(), d);
    value["centre_marks"][0]["extra"] = serde_json::json!(true);
    assert!(Drawing::from_value(value).is_err());
}

#[test]
fn rejects_invalid_values_missing_views_and_duplicate_ids() {
    let (d, id) = marked();
    for value in [-1.0, f64::NAN, f64::INFINITY, MAX_SIDE_MM + 1.0] {
        let mut bad = d.clone();
        Arc::make_mut(&mut bad.centre_marks[0]).overshoot_mm = value;
        assert!(bad.validate().is_err());
    }
    let mut bad = d.clone();
    Arc::make_mut(&mut bad.centre_marks[0]).view = 999;
    assert!(bad.validate().is_err());
    let mut bad = d.clone();
    let view_id = bad.views[0].id;
    Arc::make_mut(&mut bad.centre_marks[0]).id = view_id;
    assert!(bad.validate().is_err());
    assert_eq!(d.centre_mark(id).unwrap().overshoot_mm, 2.0);
}

#[test]
fn centre_line_records_round_trip_and_follow_sheet_lifecycle() {
    use crate::drawing::centre_line::{CentreLine, CentrePoint};
    use crate::drawing::dimension::{BodyPoint, ModelPoint};
    let (mut d, _) = marked();
    let mut ids = IdSource::seeded(12345);
    let id = d.allocate_id(&mut ids).unwrap();
    let point = |name: &str| {
        ModelPoint::Body(BodyPoint {
            body: "Part".into(),
            origin_feature: 1,
            edges: vec![name.into()],
            centre: true,
            end_of_first: None,
            extreme: None,
            extreme_along: None,
            path: vec![7],
        })
    };
    d.add_centre_lines([Arc::new(CentreLine {
        id,
        view: d.views[0].id,
        a: point("rim-a").into(),
        b: point("rim-b").into(),
        overshoot_mm: 2.0,
        end_overshoot_mm: None,
    })]);
    d.validate().unwrap();
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_line(id).unwrap().a.references()[0].path(), [7]);
    let sheet = d.sheets[0].id;
    assert_eq!(d.on_sheet(sheet).centre_lines, [id]);
    let mut invalid = d.clone();
    Arc::make_mut(&mut invalid.centre_lines[0]).overshoot_mm = f64::NAN;
    assert!(invalid.validate().is_err());
    let mut invalid = d.clone();
    Arc::make_mut(&mut invalid.centre_lines[0]).view = 999;
    assert!(invalid.validate().is_err());
    let mut invalid = d.clone();
    if let CentrePoint::Model(ModelPoint::Body(bp)) = &mut Arc::make_mut(&mut invalid.centre_lines[0]).a {
        bp.edges.clear();
    }
    let error = invalid.validate().unwrap_err().to_string();
    assert!(error.contains(&format!("centre line {}", ids::encode(id))), "{error}");
    d.remove_sheet(sheet);
    assert!(d.centre_lines.is_empty());
}

/// A pitch circle is saved with its drawing, reads back as it was, and goes with its sheet.
#[test]
fn centre_circle_records_round_trip_and_follow_sheet_lifecycle() {
    use crate::drawing::centre_circle::CentreCircle;
    let (mut d, _) = marked();
    let mut ids = IdSource::seeded(12345);
    let id = d.allocate_id(&mut ids).unwrap();
    let hole = |name: &str| ModelEdge { body: "Part".into(), origin_feature: 1, name: name.into(), path: vec![7] };
    let holes = vec![hole("rim-a"), hole("rim-b"), hole("rim-c")];
    d.add_centre_circles([Arc::new(CentreCircle { id, view: d.views[0].id, holes, overshoot_mm: 2.0 })]);
    d.validate().unwrap();
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_circle(id).unwrap().holes[2].name, "rim-c");
    let sheet = d.sheets[0].id;
    assert_eq!(d.on_sheet(sheet).centre_circles, [id]);
    // On the sheet as every other kind is, so a selection of it is kept (sheet_views::filter_selection).
    assert!(d.on_sheet(sheet).contains(id));
    d.remove_sheet(sheet);
    assert!(d.centre_circles.is_empty());
}

/// A newer build's field on one centre mark, centre line or pitch circle sets that record aside: the
/// drawing still opens, says what it couldn't read, and saves the record back as it was.
#[test]
fn a_newer_centre_annotation_is_set_aside_and_kept() {
    use crate::drawing::centre_circle::CentreCircle;
    use crate::format::DRAWING;
    use serde_json::{Value, json};

    let (mut d, _) = with_symbols_and_centres();
    let mut ids = IdSource::seeded(19943);
    let id = d.allocate_id(&mut ids).unwrap();
    let hole = |name: &str| ModelEdge { body: "Part".into(), origin_feature: 1, name: name.into(), path: vec![7] };
    d.add_centre_circles([Arc::new(CentreCircle { id, view: d.views[0].id, holes: vec![hole("a"), hole("b"), hole("c")], overshoot_mm: 2.0 })]);
    let original: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    for (key, kind) in [("centre_marks", "centre mark"), ("centre_lines", "centre line"), ("centre_circles", "pitch circle")] {
        let mut future = original.clone();
        future[key][0]["future_field"] = json!({"style": "v2"});
        assert!(Drawing::from_value(future.clone()).is_err(), "{key}: this build's own file refuses an unknown field");
        future["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
        let opened = Drawing::from_value(future.clone()).unwrap_or_else(|why| panic!("{key}: {why}"));
        let notice = &opened.newer_file.as_ref().unwrap().not_understood;
        assert!(notice.iter().any(|entry| entry.starts_with(kind)), "{key}: {notice:?}");
        let saved: Value = serde_json::from_str(&opened.to_json().unwrap()).unwrap();
        assert_eq!(saved[key], future[key], "{key}: the record goes back as it was");
    }
}

/// A centre mark's arms and a centre line's ends can each run their own length past the hole, as a
/// drag on the sheet sets them. Uneven ends save and read back as they were. Ends that are even
/// again save no `end_overshoot_mm`, so the file is as before and the last release reads it. Ends
/// evened at a new length make that the shared one. A length that isn't finite, is negative or is
/// longer than a sheet is refused in any slot.
#[test]
fn each_end_runs_its_own_length_and_saves_only_when_the_ends_differ() {
    let (mut d, [mark, line, _]) = with_symbols_and_centres();
    let even = d.to_json().unwrap();
    assert!(!even.contains("end_overshoot_mm"), "{even}");
    assert_eq!((d.centre_mark(mark).unwrap().ends(), d.centre_line(line).unwrap().ends()), ([2.0; 4], [2.0; 2]));

    Arc::make_mut(&mut d.centre_marks[0]).set_end(0, 9.0);
    Arc::make_mut(&mut d.centre_lines[0]).set_end(1, 7.0);
    let m = d.centre_mark(mark).unwrap();
    assert_eq!((m.overshoot_mm, m.end_overshoot_mm, m.ends()), (2.0, Some([9.0, 2.0, 2.0, 2.0]), [9.0, 2.0, 2.0, 2.0]));
    let l = d.centre_line(line).unwrap();
    assert_eq!((l.overshoot_mm, l.end_overshoot_mm, l.ends()), (2.0, Some([2.0, 7.0]), [2.0, 7.0]));
    d.validate().unwrap();
    let uneven = d.to_json().unwrap();
    let reopened = Drawing::from_json(&uneven).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_mark(mark).unwrap().end_overshoot_mm, Some([9.0, 2.0, 2.0, 2.0]));
    assert_eq!(reopened.centre_line(line).unwrap().end_overshoot_mm, Some([2.0, 7.0]));

    // Evened out again: no ends of their own, and the saved drawing is the one from before.
    let mut evened = d.clone();
    Arc::make_mut(&mut evened.centre_marks[0]).set_end(0, 2.0);
    Arc::make_mut(&mut evened.centre_lines[0]).set_end(1, 2.0);
    assert_eq!((evened.centre_marks[0].end_overshoot_mm, evened.centre_lines[0].end_overshoot_mm), (None, None));
    assert_eq!(evened.to_json().unwrap(), even);

    // Every arm moved to 5 mm, one by one: 5 mm is now the shared length, with no ends of their own.
    let mut longer = d.clone();
    for arm in 0..4 {
        Arc::make_mut(&mut longer.centre_marks[0]).set_end(arm, 5.0);
    }
    assert_eq!((longer.centre_marks[0].overshoot_mm, longer.centre_marks[0].end_overshoot_mm), (5.0, None));

    for bad in [f64::NAN, f64::INFINITY, -1.0, MAX_SIDE_MM + 1.0] {
        for arm in 0..4 {
            let mut refused = d.clone();
            Arc::make_mut(&mut refused.centre_marks[0]).set_end(arm, bad);
            let error = refused.validate().unwrap_err().to_string();
            assert!(error.contains("overshoot"), "arm {arm} at {bad}: {error}");
        }
        for end in 0..2 {
            let mut refused = d.clone();
            Arc::make_mut(&mut refused.centre_lines[0]).set_end(end, bad);
            let error = refused.validate().unwrap_err().to_string();
            assert!(error.contains("overshoot"), "end {end} at {bad}: {error}");
        }
    }
}

/// A mark and a line on round cut-outs of a flat pattern save them as `{"hole": …}`, read back as they
/// were, and are kept only on a flat pattern view: on a view of the model, or naming another place of the
/// flat, the drawing is refused. A mark on a model edge is saved as it always was.
#[test]
fn a_flats_cut_outs_are_saved_and_belong_on_a_flat_pattern_view() {
    use crate::drawing::centre_line::CentrePoint;
    use crate::drawing::view::QuarterTurn;
    use serde_json::{Value, json};

    let (on_model, _) = with_symbols_and_centres();
    let saved: Value = serde_json::from_str(&on_model.to_json().unwrap()).unwrap();
    assert_eq!(saved["centre_marks"][0]["edge"], json!({"body": "Part", "origin_feature": 1, "name": "rim", "path": [7]}));

    let hole = |x: f64| FlatRef::Hole { at: [x, -35.0], apart: Some(40.0), made: None };
    let mut d = on_model;
    Arc::make_mut(&mut d.centre_marks[0]).edge = MarkRim::Flat(hole(30.0));
    let line = Arc::make_mut(&mut d.centre_lines[0]);
    (line.a, line.b) = (CentrePoint::Flat(hole(30.0)), CentrePoint::Flat(hole(70.0)));
    let error = d.validate().unwrap_err().to_string();
    assert!(error.contains("on a flat pattern view"), "{error}");

    let source = d.sources[0].id;
    Arc::make_mut(&mut d.views[0]).kind = ViewKind::Flat { source, body: "Part".into(), turn: QuarterTurn::None };
    d.validate().unwrap();
    let saved = d.to_json().unwrap();
    assert_eq!(Drawing::from_json(&saved).unwrap(), d);
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["centre_marks"][0]["edge"], json!({"hole": {"at": [30.0, -35.0], "apart": 40.0}}));
    assert_eq!(saved["centre_lines"][0]["b"], json!({"hole": {"at": [70.0, -35.0], "apart": 40.0}}));

    for bad in [FlatRef::Edge { at: [0.0, 0.0], away: [1.0, 0.0] }, FlatRef::Hole { at: [f64::NAN, 0.0], apart: None, made: None }] {
        let mut invalid = d.clone();
        Arc::make_mut(&mut invalid.centre_marks[0]).edge = MarkRim::Flat(bad.clone());
        assert!(invalid.validate().is_err(), "a mark on {bad:?}");
        let mut invalid = d.clone();
        Arc::make_mut(&mut invalid.centre_lines[0]).b = CentrePoint::Flat(bad.clone());
        assert!(invalid.validate().is_err(), "a line to {bad:?}");
    }
}
