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
        along: None,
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
        runs: crate::drawing::centre_line::LineEnds::Points { a: point("rim-a"), b: point("rim-b") },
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
        runs: crate::drawing::centre_line::LineEnds::Points { a: point("rim-a"), b: point("rim-b") },
        overshoot_mm: 2.0,
        end_overshoot_mm: None,
    })]);
    d.validate().unwrap();
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_line(id).unwrap().runs.references()[0].path(), [7]);
    let sheet = d.sheets[0].id;
    assert_eq!(d.on_sheet(sheet).centre_lines, [id]);
    let mut invalid = d.clone();
    Arc::make_mut(&mut invalid.centre_lines[0]).overshoot_mm = f64::NAN;
    assert!(invalid.validate().is_err());
    let mut invalid = d.clone();
    Arc::make_mut(&mut invalid.centre_lines[0]).view = 999;
    assert!(invalid.validate().is_err());
    let mut invalid = d.clone();
    if let crate::drawing::centre_line::LineEnds::Points { a: ModelPoint::Body(bp), .. } = &mut Arc::make_mut(&mut invalid.centre_lines[0]).runs {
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

/// A pitch circle's holes follow a rename of their body, as every other centre annotation's
/// references do, so the circle still finds them (#32487).
#[test]
fn a_pitch_circles_holes_follow_a_body_rename() {
    use crate::drawing::centre_circle::CentreCircle;
    let (mut d, _) = marked();
    let mut ids = IdSource::seeded(12346);
    let id = d.allocate_id(&mut ids).unwrap();
    let hole = |body: &str, name: &str| ModelEdge { body: body.into(), origin_feature: 1, name: name.into(), path: vec![7] };
    let holes = vec![hole("Part", "rim-a"), hole("Part", "rim-b"), hole("Other", "rim-c")];
    d.add_centre_circles([Arc::new(CentreCircle { id, view: d.views[0].id, holes, overshoot_mm: 2.0 })]);
    d.rename_bodies(&std::collections::HashMap::from([("Part", "Plate")]));
    let bodies: Vec<&str> = d.centre_circle(id).unwrap().holes.iter().map(|h| h.body.as_str()).collect();
    assert_eq!(bodies, ["Plate", "Plate", "Other"], "only the renamed body's holes");
}

/// Two bodies that swap names in one rename (as a relink that syncs names does) swap in every
/// centre annotation reference, each renamed once: a second pass would swap them back.
#[test]
fn centre_annotation_references_swap_with_their_bodies_once() {
    use crate::drawing::centre_circle::CentreCircle;
    use crate::drawing::centre_line::{CentreLine, LineEnds};
    let (mut d, _) = marked();
    let mut ids = IdSource::seeded(32488);
    let (circle, line) = (d.allocate_id(&mut ids).unwrap(), d.allocate_id(&mut ids).unwrap());
    let edge = |body: &str, name: &str| ModelEdge { body: body.into(), origin_feature: 1, name: name.into(), path: vec![7] };
    let view = d.views[0].id;
    let holes = vec![edge("Alpha", "rim-a"), edge("Beta", "rim-b")];
    d.add_centre_circles([Arc::new(CentreCircle { id: circle, view, holes, overshoot_mm: 2.0 })]);
    let runs = LineEnds::Between { a: edge("Alpha", "left"), b: edge("Beta", "right") };
    d.add_centre_lines([Arc::new(CentreLine { id: line, view, runs, overshoot_mm: 2.0, end_overshoot_mm: None })]);
    d.rename_bodies(&std::collections::HashMap::from([("Alpha", "Beta"), ("Beta", "Alpha")]));
    let holes: Vec<&str> = d.centre_circle(circle).unwrap().holes.iter().map(|h| h.body.as_str()).collect();
    assert_eq!(holes, ["Beta", "Alpha"], "the pitch circle's holes");
    let LineEnds::Between { a, b } = &d.centre_line(line).unwrap().runs else { panic!("still a line between edges") };
    assert_eq!((a.body.as_str(), b.body.as_str()), ("Beta", "Alpha"), "the centre line's edges");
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

/// A newer build's field inside the drawing's centre style or automatic centre marks rule sets that
/// setting aside whole: the drawing still opens, says what it couldn't read, saves the setting back
/// as it was, and refuses an edit that would replace it (#32487).
#[test]
fn a_newer_centre_setting_is_kept_whole_and_not_replaced() {
    use crate::drawing::auto_marks::AutoCentres;
    use crate::format::DRAWING;
    use serde_json::{Value, json};

    let (mut d, _) = marked();
    d.set_centre_style(CentreStyle { extension_mm: 3.0, ..CentreStyle::DEFAULT });
    d.auto_centres = Some(AutoCentres { new_views: true, ..AutoCentres::DEFAULT });
    let original: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    for (key, what) in [("centre_style", "centre style"), ("auto_centres", "automatic centre marks rule")] {
        let mut future = original.clone();
        future["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
        future[key]["future_field"] = json!(1.5);
        let mut opened = Drawing::from_value(future.clone()).unwrap_or_else(|why| panic!("{key}: {why}"));
        let notice = &opened.newer_file.as_ref().unwrap().not_understood;
        assert!(notice.iter().any(|entry| entry == what), "{key}: {notice:?}");
        let saved: Value = serde_json::from_str(&opened.to_json().unwrap()).unwrap();
        assert_eq!(saved[key], future[key], "{key}: the setting goes back as it was");
        // An edit that sets the unread one would replace it.
        if key == "centre_style" {
            opened.set_centre_style(CentreStyle { extension_mm: 4.0, ..CentreStyle::DEFAULT });
        } else {
            opened.auto_centres = Some(AutoCentres::DEFAULT);
        }
        let error = opened.to_json().unwrap_err().to_string();
        assert!(error.contains(what) && error.contains("newer SolidCraft"), "{key}: {error}");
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
    use crate::drawing::centre_line::{CentreLine, LineEnds};
    use crate::drawing::view::QuarterTurn;
    use serde_json::{Value, json};

    let (on_model, _) = with_symbols_and_centres();
    let saved: Value = serde_json::from_str(&on_model.to_json().unwrap()).unwrap();
    assert_eq!(saved["centre_marks"][0]["edge"], json!({"body": "Part", "origin_feature": 1, "name": "rim", "path": [7]}));
    let on_model_line = saved["centre_lines"][0].clone();

    let hole = |x: f64| FlatRef::Hole { at: [x, -35.0], apart: Some(40.0), made: None };
    let mut d = on_model;
    Arc::make_mut(&mut d.centre_marks[0]).edge = MarkRim::Flat(hole(30.0));
    Arc::make_mut(&mut d.centre_lines[0]).runs = LineEnds::Cutouts { a: hole(30.0), b: hole(70.0) };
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

    // An end on the model and one on the flat are on no one view, and a cut-out has no model edge to
    // lie along.
    let mut mixed = saved["centre_lines"][0].clone();
    mixed["a"] = on_model_line["a"].clone();
    assert!(serde_json::from_value::<CentreLine>(mixed).is_err(), "one end on the model, one on the flat");
    let mut aligned = d.clone();
    Arc::make_mut(&mut aligned.centre_marks[0]).along =
        Some(ModelEdge { body: "Part".into(), origin_feature: 1, name: "slope".into(), path: vec![7] });
    let error = aligned.validate().unwrap_err().to_string();
    assert!(error.contains("can't lie along a model edge"), "{error}");

    for bad in [FlatRef::Edge { at: [0.0, 0.0], away: [1.0, 0.0] }, FlatRef::Hole { at: [f64::NAN, 0.0], apart: None, made: None }] {
        let mut invalid = d.clone();
        Arc::make_mut(&mut invalid.centre_marks[0]).edge = MarkRim::Flat(bad.clone());
        assert!(invalid.validate().is_err(), "a mark on {bad:?}");
        let mut invalid = d.clone();
        Arc::make_mut(&mut invalid.centre_lines[0]).runs = LineEnds::Cutouts { a: hole(30.0), b: bad.clone() };
        assert!(invalid.validate().is_err(), "a line to {bad:?}");
    }
}

/// A centre line between two straight edges (#32487) saves its edges as `between` and reads back as
/// it was. A line through points saves exactly the text the last release (v0.64.0) wrote, byte for
/// byte, and that release's record still reads it; it can't read a line between edges, so it sets
/// that line aside and keeps it, as `a_newer_centre_annotation_is_set_aside_and_kept` shows of this
/// build. A saved line with both shapes, or neither, is refused, and so is one naming an edge twice.
/// Renaming a body renames it in the line's edges.
#[test]
fn a_centre_line_between_edges_round_trips_and_old_lines_save_as_before() {
    use crate::drawing::centre_line::{CentreLine, LineEnds};
    use crate::drawing::dimension::{ModelEdge, ModelPoint};
    use serde_json::{Value, json};

    /// A centre line as v0.64.0 reads one.
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct ReleasedLine {
        id: String,
        view: String,
        a: ModelPoint,
        b: ModelPoint,
        overshoot_mm: f64,
    }

    let (mut d, [_, line, _]) = with_symbols_and_centres();
    let saved = serde_json::to_string(d.centre_line(line).unwrap()).unwrap();
    let rim = |name: &str| format!(r#"{{"body":"Part","origin_feature":1,"edges":["{name}"],"centre":true,"path":[7]}}"#);
    let released = format!(
        r#"{{"id":"{}","view":"{}","a":{},"b":{},"overshoot_mm":2.0}}"#,
        ids::encode(line),
        ids::encode(d.views[0].id),
        rim("rim-a"),
        rim("rim-b")
    );
    assert_eq!(saved, released, "a line through points saves as v0.64.0 wrote it");
    assert!(serde_json::from_str::<ReleasedLine>(&saved).is_ok());

    let edge = |name: &str| ModelEdge { body: "Part".into(), origin_feature: 1, name: name.into(), path: vec![7] };
    let mut ids = IdSource::seeded(32487);
    let between = d.allocate_id(&mut ids).unwrap();
    let runs = LineEnds::Between { a: edge("left"), b: edge("right") };
    d.add_centre_lines([Arc::new(CentreLine { id: between, view: d.views[0].id, runs, overshoot_mm: 2.0, end_overshoot_mm: None })]);
    d.validate().unwrap();
    let text = d.to_json().unwrap();
    let reopened = Drawing::from_json(&text).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_line(between).unwrap().runs.references().len(), 2);
    let file: Value = serde_json::from_str(&text).unwrap();
    let at = file["centre_lines"].as_array().unwrap().iter().position(|l| l["id"] == json!(ids::encode(between))).unwrap();
    let record = file["centre_lines"][at].clone();
    let saved_edge = |name: &str| json!({"body": "Part", "origin_feature": 1, "name": name, "path": [7]});
    assert_eq!(record["between"], json!([saved_edge("left"), saved_edge("right")]));
    assert!(record.get("a").is_none() && record.get("b").is_none(), "{record}");
    assert!(serde_json::from_value::<ReleasedLine>(record.clone()).is_err(), "v0.64.0 can't read it, so it sets it aside");

    let point: Value = serde_json::from_str(&rim("rim-a")).unwrap();
    let mut both = record.clone();
    both["a"] = point.clone();
    both["b"] = point.clone();
    let mut neither = record.clone();
    neither.as_object_mut().unwrap().remove("between");
    let mut half = record.clone();
    half["a"] = point;
    for broken in [both, neither, half] {
        assert!(serde_json::from_value::<CentreLine>(broken.clone()).is_err(), "{broken}");
        let mut broken_file = file.clone();
        broken_file["centre_lines"][at] = broken;
        assert!(Drawing::from_value(broken_file).is_err());
    }

    let index = d.centre_line_index(between).unwrap();
    let mut twice = d.clone();
    Arc::make_mut(&mut twice.centre_lines[index]).runs = LineEnds::Between { a: edge("left"), b: edge("left") };
    let error = twice.validate().unwrap_err().to_string();
    assert!(error.contains("one edge twice"), "{error}");
    let mut unnamed = d.clone();
    Arc::make_mut(&mut unnamed.centre_lines[index]).runs = LineEnds::Between { a: edge("left"), b: edge("") };
    assert!(unnamed.validate().is_err());

    d.rename_bodies(&std::collections::HashMap::from([("Part", "Plate")]));
    let LineEnds::Between { a, b } = &d.centre_line(between).unwrap().runs else { panic!("still a line between edges") };
    assert_eq!((a.body.as_str(), b.body.as_str()), ("Plate", "Plate"));
}

/// A drawing's centre style (#32487). With none saved, as in every drawing before it, the drawing
/// draws today's look: 2 mm past the circle and one stroke each way. A style saves as `centre_style`
/// and reads back as it was. Set back to the default it saves nothing, so the file is the one from
/// before. A template made from the drawing keeps the style, and so does a drawing made from that
/// template: the preferred template carries a style into every new drawing. A length that isn't
/// finite, is negative or is longer than a sheet is refused, and so is a key the style doesn't have.
#[test]
fn centre_style_round_trips_and_none_saves_as_before() {
    use crate::drawing::template;
    use serde_json::{Value, json};

    let (mut d, _) = marked();
    let before = d.to_json().unwrap();
    assert!(!before.contains("centre_style"), "{before}");
    assert_eq!(d.centre_style(), CentreStyle::DEFAULT);
    assert_eq!((CentreStyle::DEFAULT.extension_mm, CentreStyle::DEFAULT.gap_mm), (2.0, 0.0), "today's look");

    let mut styled = CentreStyle::DEFAULT;
    (styled.extension_mm, styled.gap_mm, styled.mark_mm) = (3.0, 1.0, 2.0);
    d.set_centre_style(styled);
    assert_eq!(d.centre_style, Some(styled));
    d.validate().unwrap();
    let text = d.to_json().unwrap();
    let reopened = Drawing::from_json(&text).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_style(), styled);
    let file: Value = serde_json::from_str(&text).unwrap();
    let saved = &file["centre_style"];
    assert_eq!((saved["extension_mm"].as_f64(), saved["gap_mm"].as_f64(), saved["mark_mm"].as_f64()), (Some(3.0), Some(1.0), Some(2.0)), "{saved}");

    let made_from = template::from_drawing(&d).unwrap();
    assert_eq!(made_from.centre_style(), styled, "the template keeps the style");
    let new = template::instantiate(&made_from, "New", &BTreeSet::new(), &mut IdSource::seeded(32487)).unwrap();
    assert_eq!(new.centre_style(), styled, "a drawing made from the template takes it");

    let mut unknown = file.clone();
    unknown["centre_style"]["dash_mm"] = json!(1.0);
    assert!(Drawing::from_value(unknown).is_err(), "a key the style doesn't have");

    d.set_centre_style(CentreStyle::DEFAULT);
    assert_eq!(d.centre_style, None);
    assert_eq!(d.to_json().unwrap(), before, "back to the default: saved as before");

    for bad in [f64::NAN, f64::INFINITY, -1.0, MAX_SIDE_MM + 1.0] {
        let each = [
            CentreStyle { extension_mm: bad, ..CentreStyle::DEFAULT },
            CentreStyle { gap_mm: bad, ..CentreStyle::DEFAULT },
            CentreStyle { mark_mm: bad, ..CentreStyle::DEFAULT },
        ];
        for style in each {
            let mut refused = d.clone();
            refused.centre_style = Some(style);
            let error = refused.validate().unwrap_err().to_string();
            assert!(error.contains("centre style"), "{style:?}: {error}");
        }
    }
}

/// A centre mark that lies along a straight edge (#32487) saves the edge as `along` and reads back
/// as it was. A mark on the sheet's axes saves exactly the text the last release (v0.64.0) wrote,
/// byte for byte, and that release's record still reads it; it can't read `along`, so it sets an
/// aligned mark aside and keeps it, as `a_newer_centre_annotation_is_set_aside_and_kept` shows of
/// this build. Put back on the axes, the drawing saves as before. An unnamed edge is refused, and a
/// body rename renames the edge's body too.
#[test]
fn an_aligned_mark_round_trips_and_unaligned_saves_as_before() {
    use serde_json::{Value, json};

    /// A centre mark as v0.64.0 reads one.
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct ReleasedMark {
        id: String,
        view: String,
        edge: ModelEdge,
        overshoot_mm: f64,
    }

    let (mut d, id) = marked();
    let before = d.to_json().unwrap();
    let saved = serde_json::to_string(d.centre_mark(id).unwrap()).unwrap();
    let released = format!(
        r#"{{"id":"{}","view":"{}","edge":{{"body":"Part","origin_feature":1,"name":"rim","path":[7]}},"overshoot_mm":2.0}}"#,
        ids::encode(id),
        ids::encode(d.views[0].id)
    );
    assert_eq!(saved, released, "a mark on the sheet's axes saves as v0.64.0 wrote it");
    assert!(serde_json::from_str::<ReleasedMark>(&saved).is_ok());

    let slope = ModelEdge { body: "Part".into(), origin_feature: 1, name: "slope".into(), path: vec![7] };
    Arc::make_mut(&mut d.centre_marks[0]).along = Some(slope.clone());
    d.validate().unwrap();
    let text = d.to_json().unwrap();
    let reopened = Drawing::from_json(&text).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.centre_mark(id).unwrap().along.as_ref(), Some(&slope));
    let file: Value = serde_json::from_str(&text).unwrap();
    let record = &file["centre_marks"][0];
    assert_eq!(record["along"], json!({"body": "Part", "origin_feature": 1, "name": "slope", "path": [7]}), "{record}");
    assert!(serde_json::from_value::<ReleasedMark>(record.clone()).is_err(), "v0.64.0 can't read it, so it sets it aside");

    let mut unnamed = d.clone();
    Arc::make_mut(&mut unnamed.centre_marks[0]).along = Some(ModelEdge { name: String::new(), ..slope.clone() });
    assert!(unnamed.validate().is_err(), "an edge with no name");

    let mut renamed = d.clone();
    renamed.rename_bodies(&std::collections::HashMap::from([("Part", "Plate")]));
    let mark = renamed.centre_mark(id).unwrap();
    assert_eq!((mark.edge.edge().map(|edge| edge.body.as_str()), mark.along.as_ref().map(|edge| edge.body.as_str())), (Some("Plate"), Some("Plate")));

    Arc::make_mut(&mut d.centre_marks[0]).along = None;
    assert_eq!(d.to_json().unwrap(), before, "back on the sheet's axes: saved as before");
}

/// The centre style's break at dimensions (#32487): 1 mm by default, today's break each side of a
/// dimension a centre mark or line crosses. A style with another break saves it as `break_mm` and
/// reads it back. A break that isn't finite, is negative or is longer than a sheet is refused.
#[test]
fn the_centre_style_break_defaults_to_today_and_round_trips() {
    let (mut d, _) = marked();
    assert_eq!(CentreStyle::DEFAULT.break_mm, 1.0, "today's break");
    let wider = CentreStyle { break_mm: 3.0, ..CentreStyle::DEFAULT };
    d.set_centre_style(wider);
    let text = d.to_json().unwrap();
    assert!(text.contains("\"break_mm\": 3.0"), "{text}");
    assert_eq!(Drawing::from_json(&text).unwrap().centre_style(), wider);
    for bad in [f64::NAN, f64::INFINITY, -1.0, MAX_SIDE_MM + 1.0] {
        let mut refused = d.clone();
        refused.centre_style = Some(CentreStyle { break_mm: bad, ..CentreStyle::DEFAULT });
        let error = refused.validate().unwrap_err().to_string();
        assert!(error.contains("centre style"), "{bad}: {error}");
    }
}

/// The centre style's breaks (#32487): by default a centre mark or line breaks at a dimension's
/// lines and text and at nothing else, as every drawing did. A style that sets neither choice saves
/// neither, and one saved without them reads as the default. Text only, and breaks at every other
/// annotation that carries text too, save as `breaks` and `break_at_text` and read back; either alone
/// is a style of its own. A choice the style doesn't have is refused.
#[test]
fn centre_breaks_save_only_when_set() {
    use serde_json::{Value, json};

    let (mut d, _) = marked();
    assert_eq!((CentreStyle::DEFAULT.breaks, CentreStyle::DEFAULT.break_at_text), (CentreBreaks::TextAndLines, false), "today's breaks");
    d.set_centre_style(CentreStyle { break_mm: 3.0, ..CentreStyle::DEFAULT });
    let lengths: Value = serde_json::from_str(&d.to_json().unwrap()).unwrap();
    let saved = &lengths["centre_style"];
    assert!(saved.get("breaks").is_none() && saved.get("break_at_text").is_none(), "{saved}");
    assert_eq!(Drawing::from_value(lengths.clone()).unwrap().centre_style(), CentreStyle { break_mm: 3.0, ..CentreStyle::DEFAULT });

    let asked = CentreStyle { breaks: CentreBreaks::Text, break_at_text: true, ..CentreStyle::DEFAULT };
    d.set_centre_style(asked);
    let text = d.to_json().unwrap();
    assert_eq!(Drawing::from_json(&text).unwrap().centre_style(), asked);
    let mut file: Value = serde_json::from_str(&text).unwrap();
    let saved = &file["centre_style"];
    assert_eq!((saved["breaks"].clone(), saved["break_at_text"].clone()), (json!("text"), json!(true)), "{saved}");
    d.set_centre_style(CentreStyle { break_at_text: true, ..CentreStyle::DEFAULT });
    assert!(d.centre_style.is_some(), "a choice alone is a style of its own");

    file["centre_style"]["breaks"] = json!("lines");
    assert!(Drawing::from_value(file).is_err(), "a choice the style doesn't have");
    d.set_centre_style(CentreStyle::DEFAULT);
    assert_eq!(d.centre_style, None, "back to the default: no style of its own");
}

/// A drawing's rule for automatic centre marks (#32487). With none saved, as in every drawing
/// before it, the drawing draws what it always drew: every kind, any radius, whole circles only,
/// and its new views start without automatic marks. A rule saves as `auto_centres` and reads back
/// as it was; set back to the default it saves nothing, so the file is the one from before. A
/// template keeps the rule, and so does a drawing made from that template. A limit out of range,
/// or a key the rule doesn't have, is refused.
#[test]
fn auto_centres_round_trip_and_none_saves_as_before() {
    use crate::drawing::auto_marks::{AutoCentres, AutoKinds};
    use crate::drawing::template;
    use serde_json::{Value, json};

    let (mut d, _) = marked();
    let base = d.views[0].id;
    let before = d.to_json().unwrap();
    assert!(!before.contains("auto_centres"), "{before}");
    let today = d.auto_centres();
    assert_eq!(today, AutoCentres::DEFAULT);
    let kinds = today.kinds;
    assert!(!today.new_views && kinds.holes && kinds.rounds && kinds.axes && kinds.bolt_circles, "{today:?}");
    assert_eq!((kinds.min_radius_mm, kinds.max_radius_mm, kinds.min_arc_deg), (0.0, None, 360.0), "any radius, whole circles");
    assert_eq!(d.auto_kinds(base), AutoKinds::DEFAULT);
    assert_eq!(d.auto_marks_for_new(base), None, "a new view starts without them, as before");

    let kinds = AutoKinds { rounds: false, min_radius_mm: 2.0, max_radius_mm: Some(8.0), min_arc_deg: 90.0, ..AutoKinds::DEFAULT };
    let rule = AutoCentres { new_views: true, kinds };
    d.set_auto_centres(rule);
    assert_eq!(d.auto_centres, Some(rule));
    d.validate().unwrap();
    let text = d.to_json().unwrap();
    let reopened = Drawing::from_json(&text).unwrap();
    assert_eq!(reopened, d);
    assert_eq!((reopened.auto_centres(), reopened.auto_kinds(base)), (rule, kinds), "its views follow the drawing's kinds");
    let file: Value = serde_json::from_str(&text).unwrap();
    let saved = &file["auto_centres"];
    assert_eq!(saved["new_views"], json!(true), "{saved}");
    let limits = (saved["kinds"]["max_radius_mm"].as_f64(), saved["kinds"]["min_arc_deg"].as_f64(), saved["kinds"]["rounds"].as_bool());
    assert_eq!(limits, (Some(8.0), Some(90.0), Some(false)), "{saved}");
    let only_new_views = AutoCentres { new_views: true, ..AutoCentres::DEFAULT };
    assert_eq!(serde_json::to_value(only_new_views).unwrap(), json!({"new_views": true}), "default kinds save nothing");

    let made_from = template::from_drawing(&d).unwrap();
    assert_eq!(made_from.auto_centres(), rule, "the template keeps the rule");
    let new = template::instantiate(&made_from, "New", &BTreeSet::new(), &mut IdSource::seeded(32487)).unwrap();
    assert_eq!(new.auto_centres(), rule, "a drawing made from the template takes it");

    for (key, value) in [("slots", json!(true)), ("kinds", json!({"slots": true}))] {
        let mut unknown = file.clone();
        unknown["auto_centres"][key] = value;
        assert!(Drawing::from_value(unknown).is_err(), "a key the rule doesn't have: {key}");
    }

    d.set_auto_centres(AutoCentres::DEFAULT);
    assert_eq!(d.auto_centres, None);
    assert_eq!(d.to_json().unwrap(), before, "back to the default: saved as before");

    for kinds in [AutoKinds { max_radius_mm: Some(0.0), ..AutoKinds::DEFAULT }, AutoKinds { min_arc_deg: 361.0, ..AutoKinds::DEFAULT }] {
        let mut bad = d.clone();
        bad.auto_centres = Some(AutoCentres { new_views: false, kinds });
        let error = bad.validate().unwrap_err().to_string();
        assert!(error.contains("the drawing's automatic centre mark"), "{kinds:?}: {error}");
    }
}

/// `drawing`'s view `id` made from view `parent`, projected to its right, with automatic marks on
/// (`marks`), in the drawing; the drawing still valid.
fn add_projected(d: &mut Drawing, id: u64, parent: u64, marks: Option<crate::drawing::view::AutoMarks>) {
    use solidcraft_geom::drawing_view::ProjectedSide;
    d.add_views([Arc::new(View {
        id,
        sheet: d.sheets[0].id,
        kind: ViewKind::Projected { parent, side: ProjectedSide::Right },
        place: ViewPlace::Aligned(200.0),
        settings: ViewOverrides::default(),
        reference_shown_percent: 0.0,
        centre_marks: marks,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
}

/// View `id`'s automatic marks in `d`, to change them.
fn marks_of(d: &mut Drawing, id: u64) -> &mut Option<crate::drawing::view::AutoMarks> {
    let at = d.view_index(id).unwrap();
    &mut Arc::make_mut(&mut d.views[at]).centre_marks
}

/// A view's own kinds (#32487): saved inside its automatic marks as `kinds`, only when set, so a
/// view without saves as before. A view with none follows its nearest parent that sets any, then
/// the drawing's, read live: a parent's change reaches its children, and the drawing's reaches a
/// view whose chain sets none. A parent whose marks are off sets none. A view's own kinds out of
/// range, or a key they don't have, are refused.
#[test]
fn a_views_own_kinds_round_trip_and_its_children_follow_them() {
    use crate::drawing::auto_marks::{AutoCentres, AutoKinds};
    use crate::drawing::view::AutoMarks;
    use serde_json::{Value, json};

    let (mut d, _) = marked();
    let base = d.views[0].id;
    let mut ids = IdSource::seeded(32489);
    let child = d.allocate_id(&mut ids).unwrap();
    add_projected(&mut d, child, base, Some(AutoMarks::default()));
    let grandchild = d.allocate_id(&mut ids).unwrap();
    add_projected(&mut d, grandchild, child, Some(AutoMarks::default()));
    let saved_marks = |text: &str, id: u64| -> Value {
        let file: Value = serde_json::from_str(text).unwrap();
        let views = file["views"].as_array().unwrap().clone();
        views.into_iter().find(|view| view["id"] == json!(crate::ids::encode(id))).unwrap()["centre_marks"].clone()
    };
    assert_eq!(saved_marks(&d.to_json().unwrap(), child), json!({}), "no kinds of its own: nothing saved");
    let follows = |d: &Drawing| [base, child, grandchild].map(|id| d.auto_kinds(id));
    assert_eq!(follows(&d), [AutoKinds::DEFAULT; 3]);

    let drawings = AutoKinds { axes: false, ..AutoKinds::DEFAULT };
    d.set_auto_centres(AutoCentres { new_views: false, kinds: drawings });
    assert_eq!(follows(&d), [drawings; 3], "the drawing's, while no view sets any");

    let own = AutoKinds { holes: false, max_radius_mm: Some(10.0), ..AutoKinds::DEFAULT };
    *marks_of(&mut d, base) = Some(AutoMarks { exclude: Vec::new(), kinds: Some(own) });
    assert_eq!(follows(&d), [own; 3], "the base view's own, which its children follow");
    assert_eq!((d.inherited_kinds(child), d.inherited_kinds(grandchild)), (Some(own), Some(own)));
    let text = d.to_json().unwrap();
    assert_eq!(Drawing::from_json(&text).unwrap(), d);
    let kinds = json!({"holes": false, "rounds": true, "axes": true, "bolt_circles": true, "min_radius_mm": 0.0, "max_radius_mm": 10.0, "min_arc_deg": 360.0});
    assert_eq!(saved_marks(&text, base), json!({"kinds": kinds}));

    let childs = AutoKinds { bolt_circles: false, ..AutoKinds::DEFAULT };
    *marks_of(&mut d, child) = Some(AutoMarks { exclude: Vec::new(), kinds: Some(childs) });
    assert_eq!(follows(&d), [own, childs, childs], "the nearest parent's");
    *marks_of(&mut d, child) = None;
    assert_eq!(follows(&d), [own; 3], "a parent whose marks are off sets none: past it to the base view");
    *marks_of(&mut d, base) = None;
    assert_eq!(follows(&d), [drawings; 3], "back to the drawing's");
    assert_eq!(d.inherited_kinds(grandchild), None);
    assert_eq!(d.inherited_kinds(grandchild + 1_000_000), None, "a view the drawing doesn't have");

    let mut bad = d.clone();
    *marks_of(&mut bad, base) = Some(AutoMarks { exclude: Vec::new(), kinds: Some(AutoKinds { min_arc_deg: -5.0, ..AutoKinds::DEFAULT }) });
    assert!(bad.validate().unwrap_err().to_string().contains("automatic centre mark arc limit"));
    let mut unknown: Value = serde_json::from_str(&text).unwrap();
    let at = d.view_index(base).unwrap();
    unknown["views"][at]["centre_marks"]["kinds"]["slots"] = json!(true);
    assert!(Drawing::from_value(unknown).is_err(), "a key the kinds don't have");
}

/// A new view takes automatic marks only when the drawing's rule starts new views with them
/// (#32487): then a base view starts with them on, and a view made from another as its parent has
/// them, on or off, never with its parent's hidden marks or its own kinds, which it follows live
/// instead. Without the rule every new view starts without them, as before.
#[test]
fn new_views_start_as_their_parent_has_automatic_marks() {
    use crate::drawing::auto_marks::{AutoCentres, AutoKinds};
    use crate::drawing::view::AutoMarks;

    let (mut d, _) = marked();
    let base = d.views[0].id;
    let child = d.allocate_id(&mut IdSource::seeded(32488)).unwrap();
    add_projected(&mut d, child, base, None);
    let starts = |d: &Drawing| (d.auto_marks_for_new(base), d.auto_marks_for_new(child));
    let hidden = ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: vec![7] };
    let own = AutoKinds { holes: false, ..AutoKinds::DEFAULT };
    *marks_of(&mut d, base) = Some(AutoMarks { exclude: vec![hidden], kinds: Some(own) });
    assert_eq!(starts(&d), (None, None), "no rule: every new view starts without them");

    d.set_auto_centres(AutoCentres { new_views: true, ..AutoCentres::DEFAULT });
    assert_eq!(starts(&d), (Some(AutoMarks::default()), Some(AutoMarks::default())), "on, and the parent's hidden marks stay its own");
    assert_eq!(d.auto_kinds(child), own, "its kinds come from its parent, live");
    *marks_of(&mut d, base) = None;
    assert_eq!(starts(&d), (Some(AutoMarks::default()), None), "a parent without them: its child starts without them");
    assert_eq!(d.auto_marks_for_new(child + 1_000_000), None, "a view the drawing doesn't have");
}
