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
        edge: ModelEdge { body: "Part".into(), origin_feature: 1, name: "rim".into(), path: vec![7] },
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
    assert_eq!(reopened.centre_mark(id).unwrap().edge.path, [7]);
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
    use crate::drawing::centre_line::CentreLine;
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

    d.rename_body("Part", "Plate");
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
    renamed.rename_body("Part", "Plate");
    let mark = renamed.centre_mark(id).unwrap();
    assert_eq!((mark.edge.body.as_str(), mark.along.as_ref().map(|edge| edge.body.as_str())), ("Plate", Some("Plate")));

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
