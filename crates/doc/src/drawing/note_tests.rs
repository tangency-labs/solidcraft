use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_geom::cell::Content;
use solidcraft_geom::drawing_sheet::{self, Orientation, PaperSize};
use solidcraft_geom::drawing_view::NamedView;

use super::*;
use crate::drawing::Source as DrawingSource;
use crate::drawing::view::{View, ViewKind, ViewPlace};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::format::DRAWING;
use crate::ids::IdSource;

const SEED: u64 = 4896;

fn text(words: &str) -> Content {
    Content(vec![Part::Text(words.into())])
}

/// A drawing on one A3 sheet with a front view, and three notes: on the sheet, on the view, and on
/// an edge in the view. Their ids, in that order.
fn noted() -> (Drawing, [u64; 3]) {
    let mut id_source = IdSource::seeded(SEED);
    let a3 = drawing_sheet::Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Noted", "en", "Sheet 1", a3, None, &BTreeSet::new(), &mut id_source).unwrap();
    let source = d.allocate_id(&mut id_source).unwrap();
    d.sources.push(DrawingSource { id: source, path: None });
    let (view, sheet) = (d.allocate_id(&mut id_source).unwrap(), d.sheets[0].id);
    let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
    d.add_views([Arc::new(View {
        id: view,
        sheet,
        kind,
        place: ViewPlace::At([150.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    let edge = ModelEdge { body: "Bolt".into(), origin_feature: 4, name: "F1:side|F2:head".into(), path: vec![3] };
    let anchors = [Anchor::Sheet(sheet), Anchor::View(view), Anchor::Edge { view, edge, along: None }];
    let mut added = [0; 3];
    for (anchor, id) in anchors.into_iter().zip(&mut added) {
        *id = d.allocate_id(&mut id_source).unwrap();
        d.notes.add([Arc::new(Note {
            id: *id,
            anchor,
            at: [40.0, 25.0],
            content: text("Break all edges").into(),
            cap_mm: None,
            wrap_mm: None,
            align: None,
            branches: Vec::new(),
            hardware: None,
            format: false,
            line_breaks: Default::default(),
        })]);
    }
    d.validate().unwrap();
    (d, added)
}

fn file(d: &Drawing) -> Value {
    serde_json::from_str(&d.to_json().unwrap()).unwrap()
}

fn note<'a>(v: &'a mut Value, id: &str) -> &'a mut Value {
    v["notes"].as_array_mut().unwrap().iter_mut().find(|x| x["id"] == id).unwrap()
}

fn refused(d: &Drawing, edit: impl FnOnce(&mut Value)) -> String {
    let mut v = file(d);
    edit(&mut v);
    Drawing::from_json(&v.to_string()).map_or_else(|e| e.to_string(), |_| "read".into())
}

/// A note saves its anchor, place, content and height, and nothing worked out, and reads back as
/// saved, the same bytes again, in any listed order. An older drawing reads with none, and a drawing
/// with none writes none.
#[test]
fn notes_save_what_they_say_and_read_back_as_saved() {
    let (d, [on_sheet, on_view, on_edge]) = noted();
    let mut v = file(&d);
    let sheet = ids::encode(d.sheets[0].id);
    let view = ids::encode(d.views[0].id);
    assert_eq!(
        *note(&mut v, &ids::encode(on_sheet)),
        json!({"id": ids::encode(on_sheet), "anchor": {"sheet": sheet}, "at": [40.0, 25.0], "content": [{"text": "Break all edges"}]})
    );
    assert_eq!(note(&mut v, &ids::encode(on_view))["anchor"], json!({"view": view}));
    assert_eq!(
        note(&mut v, &ids::encode(on_edge))["anchor"],
        json!({"edge": {"view": view, "edge": {"body": "Bolt", "origin_feature": 4, "name": "F1:side|F2:head", "path": [3]}}})
    );
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    let mut other_order = v.clone();
    other_order["notes"].as_array_mut().unwrap().reverse();
    assert_eq!(Drawing::from_json(&other_order.to_string()).unwrap(), d);
    let mut unsorted = d.clone();
    unsorted.notes.reverse();
    assert_eq!(unsorted.validate().unwrap_err().to_string(), "a drawing lists its notes by id");
    let mut none = d.clone();
    none.notes.clear();
    assert_eq!(file(&none).get("notes"), None);
    let older = json!({
        "format": DRAWING.format_string(1), "id": "0000000000002", "name": "Old", "sources": [], "language": "en",
        "sheets": [{"id": "0000000000001", "name": "S", "sheet": {"size": {"standard": "a4"}}}]
    });
    assert!(Drawing::from_json(&older.to_string()).unwrap().notes.is_empty());
}

/// An edge branch as a file saves it.
fn edge_branch() -> Value {
    json!({"edge": {"body": "Bolt", "origin_feature": 4, "name": "F1:side|F2:head", "path": [3]}})
}

/// A note on a view saves its branches by name, in order, after its anchor, and reads back as saved;
/// a note without them saves none, so an older note reads as it was.
#[test]
fn a_notes_branches_save_by_name_and_read_back() {
    let (mut d, [_, on_view, on_edge]) = noted();
    let edge = ModelEdge { body: "Bolt".into(), origin_feature: 4, name: "F1:side|F2:head".into(), path: vec![3] };
    let point = ModelPoint::Body(crate::drawing::dimension::BodyPoint {
        body: "Bolt".into(),
        origin_feature: 4,
        edges: vec!["a".into(), "b".into()],
        centre: false,
        end_of_first: None,
        extreme: None,
        path: vec![],
    });
    let at = d.notes.index_of(on_edge).unwrap();
    Arc::make_mut(d.notes.get_mut(at).unwrap()).branches = vec![Branch::Corner(point), Branch::Edge(edge)];
    d.validate().unwrap();
    let mut v = file(&d);
    let corner = json!({"corner": {"body": "Bolt", "origin_feature": 4, "edges": ["a", "b"]}});
    assert_eq!(note(&mut v, &ids::encode(on_edge))["branches"], json!([corner, edge_branch()]));
    assert_eq!(note(&mut v, &ids::encode(on_view)).get("branches"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    let noted = reopened.notes.by_id(on_edge).unwrap();
    let paths: Vec<Vec<u64>> = noted.paths().map(<[u64]>::to_vec).collect();
    assert_eq!(paths, [vec![3], vec![], vec![3]], "the anchor's, then each branch's");
}

/// What reading refuses, on both sides of every cap.
#[test]
fn the_notes_rules_are_kept_on_reading() {
    let (d, [on_sheet, on_view, on_edge]) = noted();
    let [on_sheet, on_view, on_edge] = [on_sheet, on_view, on_edge].map(ids::encode);
    let rule = |id: &str, rule: &str| format!("damaged drawing: note {id}: {rule}");
    let nothing = ids::encode(99);
    let gone = format!("it is on sheet {nothing}, which the drawing doesn't have");
    assert_eq!(refused(&d, |v| note(v, &on_sheet)["anchor"] = json!({"sheet": nothing})), rule(&on_sheet, &gone));
    let gone = format!("it is on view {nothing}, which the drawing doesn't have");
    assert_eq!(refused(&d, |v| note(v, &on_view)["anchor"] = json!({"view": nothing})), rule(&on_view, &gone));
    assert_eq!(refused(&d, |v| note(v, &on_edge)["anchor"]["edge"]["view"] = json!(nothing)), rule(&on_edge, &gone));
    let names = "a name in a reference is 1 to 512 bytes, without control characters";
    assert_eq!(refused(&d, |v| note(v, &on_edge)["anchor"]["edge"]["edge"]["body"] = json!("")), rule(&on_edge, names));
    // A circle's or an arc's outermost point is only a dimension's, along its direction (#28247).
    let outermost = json!([{"corner": {"body": "Bolt", "origin_feature": 4, "edges": ["a"], "extreme": "low"}}]);
    let e = refused(&d, |v| note(v, &on_edge)["branches"] = outermost.clone());
    assert!(e.contains("an outermost point of a circle or an arc is on a dimension measured horizontally"), "{e}");
    // Its text: some, 4096 bytes and no more, and only fields it can read.
    let content = |c: Value| refused(&d, |v| note(v, &on_view)["content"] = c);
    let words = |n: usize| json!([{"text": "x".repeat(n)}]);
    assert_eq!(content(words(4096)), "read");
    assert!(content(words(4097)).starts_with(&format!("damaged drawing: note {on_view}: ")));
    assert_eq!(content(json!([])), rule(&on_view, "it has some text"));
    let reads = "its fields read the drawing, its sheet, its component or its newest revision";
    for source in ["prompt", "row"] {
        assert_eq!(content(json!([{"field": {"source": source, "key": "x"}}])), rule(&on_view, reads), "{source}");
    }
    assert_eq!(content(json!([{"text": "Sheet "}, {"field": {"source": "sheet", "key": "number"}}])), "read");
    // A field its source doesn't have is refused when given, never on opening: the note opens.
    assert_eq!(content(json!([{"field": {"source": "component", "key": "weight"}}])), "read");
    // Branches: only on a view, 16 leaders in all, the anchor's included, each keeping a reference's rules.
    let branches = |id: &str, n: usize| refused(&d, |v| note(v, id)["branches"] = json!(vec![edge_branch(); n]));
    let most = "a note has at most 16 leaders, its anchor's included";
    assert_eq!(branches(&on_sheet, 1), rule(&on_sheet, "a note on a sheet has no branches: it points at no model"));
    assert_eq!([branches(&on_edge, 15), branches(&on_edge, 16)], ["read".to_string(), rule(&on_edge, most)]);
    assert_eq!([branches(&on_view, 16), branches(&on_view, 17)], ["read".to_string(), rule(&on_view, most)]);
    let unnamed = json!([{"edge": {"body": "", "origin_feature": 4, "name": "e", "path": []}}]);
    assert_eq!(refused(&d, |v| note(v, &on_view)["branches"] = unnamed), rule(&on_view, names));
    assert!(refused(&d, |v| note(v, &on_view)["branches"] = json!([{"face": {}}])).starts_with("damaged drawing: "));
    // Its place and height are on paper.
    let paper = rule(&on_sheet, "its place is at most 5000 mm on paper");
    let at = |at: [f64; 2]| refused(&d, |v| note(v, &on_sheet)["at"] = json!(at));
    assert_eq!([at([5000.0, -5000.0]), at([5000.001, 0.0])], ["read".to_string(), paper]);
    let cap = |mm: f64| refused(&d, |v| note(v, &on_sheet)["cap_mm"] = json!(mm));
    let height = rule(&on_sheet, "its text height is 0.5 to 100 mm");
    assert_eq!([cap(0.5), cap(100.0), cap(0.49), cap(100.1)], ["read".to_string(), "read".into(), height.clone(), height]);
    // Its id is the drawing's, and fields it doesn't know aren't read.
    let view_id = ids::encode(d.views[0].id);
    assert_eq!(refused(&d, |v| note(v, &on_sheet)["id"] = json!(view_id)), format!("damaged drawing: two objects have the id {view_id}"));
    assert!(refused(&d, |v| note(v, &on_sheet)["leader"] = json!([0, 0])).starts_with("damaged drawing: "));
    assert!(refused(&d, |v| note(v, &on_sheet)["anchor"] = json!({"page": 1})).starts_with("damaged drawing: "));
    // At most MAX_NOTES.
    let many = |n: usize| {
        let mut v = file(&d);
        let one = note(&mut v, &on_sheet).clone();
        let copies = (1..=n as u64).map(|i| {
            let mut copy = one.clone();
            copy["id"] = json!(ids::encode(i));
            copy
        });
        v["notes"] = Value::Array(copies.collect());
        Drawing::from_json(&v.to_string()).map(|d| d.notes.len()).map_err(|e| e.to_string())
    };
    assert_eq!(many(MAX_NOTES), Ok(MAX_NOTES));
    assert_eq!(many(MAX_NOTES + 1), Err(format!("damaged drawing: a drawing has at most {MAX_NOTES} notes")));
}

/// A sheet's notes are those on it and on its views, and go with it; a view's go with the view; a
/// new id never takes a note's.
#[test]
fn a_sheets_and_a_views_notes_go_with_them() {
    let (mut d, [on_sheet, on_view, on_edge]) = noted();
    let sheet = d.sheets[0].id;
    let mut all = vec![on_sheet, on_view, on_edge];
    all.sort_unstable();
    assert_eq!(d.on_sheet(sheet).notes, all);
    let mut in_view = vec![on_view, on_edge];
    in_view.sort_unstable();
    let view = d.views[0].id;
    assert_eq!(d.with_contents(vec![view]).notes, in_view);
    let mut id_source = IdSource::seeded(SEED);
    for _ in 0..64 {
        assert!(!all.contains(&d.allocate_id(&mut id_source).unwrap()), "a new id never takes a note's");
    }
    let mut without_view = d.clone();
    without_view.remove_objects(&without_view.with_contents(vec![view]));
    without_view.validate().unwrap();
    assert_eq!(without_view.notes.iter().map(|n| n.id).collect::<Vec<_>>(), [on_sheet]);
    let second = d.allocate_id(&mut id_source).unwrap();
    d.sheets.push(Arc::new(crate::drawing::Sheet { id: second, name: "Sheet 2".into(), ..(*d.sheets[0]).clone() }));
    d.remove_sheet(sheet);
    d.validate().unwrap();
    assert!(d.notes.is_empty() && d.views.is_empty());
}

/// An anchor moved to another view keeps what it names; one on a sheet stays.
#[test]
fn an_anchor_moves_to_a_view() {
    let edge = ModelEdge { body: "B".into(), origin_feature: 4, name: "e".into(), path: vec![] };
    assert_eq!(Anchor::Sheet(1).on_view(9), Anchor::Sheet(1));
    assert_eq!(Anchor::View(1).on_view(9), Anchor::View(9));
    assert_eq!(Anchor::Edge { view: 1, edge: edge.clone(), along: None }.on_view(9), Anchor::Edge { view: 9, edge, along: None });
    assert_eq!(Anchor::Sheet(1).view(), None);
    assert_eq!(Anchor::View(2).view(), Some(2));
}

/// A note's leader can end on a centre annotation of its view (#32487): its anchor and its branches
/// save `centre` with the annotation by id and read back, the same bytes again. A mark or a line on
/// another view, and a model point named as one, are refused on reading; one deleted since reads, as
/// a dimension's end does. The note lists the annotations it ends on, a copy can name others, and the
/// anchor moved to another view keeps what it names.
#[test]
fn a_note_points_at_a_centre_annotation_of_its_view() {
    use crate::drawing::centre_line::{CentreLine, LineEnds};
    use crate::drawing::centre_mark::CentreMark;
    use crate::drawing::dimension::BodyPoint;

    let (mut d, [_, on_view, _]) = noted();
    let view = d.views[0].id;
    let mut id_source = IdSource::seeded(SEED + 2);
    let [mark, line, other_view, elsewhere] = [(); 4].map(|()| d.allocate_id(&mut id_source).unwrap());
    let second = View { id: other_view, ..(*d.views[0]).clone() };
    d.add_views([Arc::new(second)]);
    let edge = ModelEdge { body: "Bolt".into(), origin_feature: 4, name: "F1:side|F2:head".into(), path: vec![3] };
    let marked = |id: u64, view: u64| Arc::new(CentreMark { id, view, edge: edge.clone(), overshoot_mm: 2.0, end_overshoot_mm: None, along: None });
    d.add_centre_marks([marked(mark, view), marked(elsewhere, other_view)]);
    let centre = |name: &str| {
        ModelPoint::Body(BodyPoint {
            body: "Bolt".into(),
            origin_feature: 4,
            edges: vec![name.into()],
            centre: true,
            end_of_first: None,
            extreme: None,
            path: vec![],
        })
    };
    let runs = LineEnds::Points { a: centre("a"), b: centre("b") };
    d.add_centre_lines([Arc::new(CentreLine { id: line, view, runs, overshoot_mm: 2.0, end_overshoot_mm: None })]);
    let at = d.notes.index_of(on_view).unwrap();
    let pointed = Arc::make_mut(d.notes.get_mut(at).unwrap());
    pointed.anchor = Anchor::Centre { view, on: CentreEnd::Mark(mark) };
    pointed.branches = vec![Branch::Centre(CentreEnd::Line(line)), Branch::Centre(CentreEnd::LineEnd { line, end: 1 })];
    d.validate().unwrap();

    let [on_view, view_id, mark_id, line_id] = [on_view, view, mark, line].map(ids::encode);
    let mut v = file(&d);
    assert_eq!(note(&mut v, &on_view)["anchor"], json!({"centre": {"view": view_id, "on": {"mark": mark_id}}}));
    assert_eq!(note(&mut v, &on_view)["branches"], json!([{"centre": {"line": line_id}}, {"centre": {"line_end": {"line": line_id, "end": 1}}}]));
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!((&reopened, reopened.to_json().unwrap()), (&d, d.to_json().unwrap()));
    let read = reopened.notes.by_id(ids::decode(&on_view).unwrap()).unwrap();
    assert_eq!(read.centre_annotations(), [mark, line, line], "the anchor's, then each branch's");
    assert_eq!(read.paths().count(), 0, "a centre annotation's references are its own");

    let rule = |rule: String| format!("damaged drawing: note {on_view}: {rule}");
    let another = rule(format!("centre mark {} is on another view", ids::encode(elsewhere)));
    let mark_there = json!({"mark": ids::encode(elsewhere)});
    assert_eq!(refused(&d, |v| note(v, &on_view)["anchor"]["centre"]["on"] = mark_there.clone()), another);
    assert_eq!(refused(&d, |v| note(v, &on_view)["branches"][0]["centre"] = mark_there), another);
    let point = json!({"point": {"body": "Bolt", "origin_feature": 4, "edges": ["a", "b"]}});
    let model = "a leader on a centre annotation names a mark, a line, a line's end or a pitch circle: a model point is a corner, an edge an edge";
    assert_eq!(refused(&d, |v| note(v, &on_view)["anchor"]["centre"]["on"] = point), rule(model.into()));
    let mut deleted = d.clone();
    let at = deleted.centre_marks.index_of(mark).unwrap();
    deleted.centre_marks.remove(at);
    deleted.validate().expect("a mark deleted since is no fault: the leader reads lost");

    let mut copy = read.clone();
    copy.centre_ends_mut().for_each(|end| *end = CentreEnd::Mark(elsewhere));
    assert_eq!(copy.centre_annotations(), [elsewhere; 3]);
    assert_eq!(copy.anchor.on_view(other_view), Anchor::Centre { view: other_view, on: CentreEnd::Mark(elsewhere) });
}

/// A note is on its own sheet, or on its view's; a view the drawing doesn't have is on none.
#[test]
fn a_note_is_on_its_sheet_or_its_views() {
    let (mut d, _) = noted();
    let (sheet, view) = (d.sheets[0].id, d.views[0].id);
    let mut id_source = IdSource::seeded(SEED + 1);
    let second = d.allocate_id(&mut id_source).unwrap();
    d.sheets.insert(0, Arc::new(crate::drawing::Sheet { id: second, name: "Sheet 0".into(), ..(*d.sheets[0]).clone() }));
    let edge = ModelEdge { body: "B".into(), origin_feature: 4, name: "e".into(), path: vec![] };
    let anchors = [Anchor::Sheet(second), Anchor::Sheet(sheet), Anchor::View(view), Anchor::Edge { view, edge, along: None }];
    assert_eq!(anchors.map(|anchor| d.sheet_of(&anchor)), [Some(0), Some(1), Some(1), Some(1)]);
    assert_eq!([Anchor::Sheet(99), Anchor::View(99)].map(|anchor| d.sheet_of(&anchor)), [None, None]);
}

/// Seeded mutations of a noted drawing's file never panic, and whatever reads again keeps the rules.
#[test]
fn mutated_note_files_read_or_are_refused() {
    let (d, _) = noted();
    let base = file(&d);
    let values =
        [json!(null), json!(0), json!(-1.5), json!(1e308), json!("x"), json!([]), json!({}), json!([1.0, 2.0]), json!({"sheet": "0000000000001"})];
    let keys = ["anchor", "at", "content", "cap_mm", "wrap_mm", "line_breaks", "id"];
    let pick = |seed: u64, salt: u64, n: usize| (((seed ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) as usize) % n;
    for seed in 1..=500u64 {
        let mut v = base.clone();
        let at = pick(seed, 1, 3);
        let value = values[pick(seed, 2, values.len())].clone();
        v["notes"][at][keys[pick(seed, 3, keys.len())]] = value;
        if let Ok(read) = Drawing::from_json(&v.to_string()) {
            read.validate().unwrap();
            assert_eq!(Drawing::from_json(&read.to_json().unwrap()).unwrap(), read, "seed {seed}");
        }
    }
}

/// A note's alignment saves as `left`, `centre` or `right` and reads back; a note with none saves none,
/// and a note saved without one has none, as before alignments, so an older drawing is the same bytes again.
#[test]
fn a_notes_alignment_saves_and_an_older_note_has_none() {
    let (mut d, [on_sheet, on_view, on_edge]) = noted();
    for (id, align) in [(on_sheet, Some(HAlign::Left)), (on_view, Some(HAlign::Right))] {
        let at = d.notes.index_of(id).unwrap();
        Arc::make_mut(d.notes.get_mut(at).unwrap()).align = align;
    }
    let mut v = file(&d);
    assert_eq!(note(&mut v, &ids::encode(on_sheet))["align"], json!("left"));
    assert_eq!(note(&mut v, &ids::encode(on_view))["align"], json!("right"));
    assert_eq!(note(&mut v, &ids::encode(on_edge)).get("align"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.notes.by_id(on_edge).unwrap().align, None);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    note(&mut v, &ids::encode(on_sheet))["align"] = json!("centre");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().notes.by_id(on_sheet).unwrap().align, Some(HAlign::Centre));
    note(&mut v, &ids::encode(on_sheet))["align"] = json!("middle");
    assert!(Drawing::from_json(&v.to_string()).is_err());
}

/// A note's wrap width saves when it sets one and reads back; a note with none saves no key, so an
/// older drawing is the same bytes again; a width outside 1 to 5000 mm, or not a number, is refused
/// (#25829).
#[test]
fn a_notes_wrap_width_saves_and_an_older_note_has_none() {
    let (mut d, [on_sheet, _, on_edge]) = noted();
    let at = d.notes.index_of(on_sheet).unwrap();
    Arc::make_mut(d.notes.get_mut(at).unwrap()).wrap_mm = Some(60.0);
    let mut v = file(&d);
    assert_eq!(note(&mut v, &ids::encode(on_sheet))["wrap_mm"], json!(60.0));
    assert_eq!(note(&mut v, &ids::encode(on_edge)).get("wrap_mm"), None);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.notes.by_id(on_edge).unwrap().wrap_mm, None);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    let id = ids::encode(on_sheet);
    let width = |w: Value| refused(&d, |v| note(v, &id)["wrap_mm"] = w);
    let rule = format!("damaged drawing: note {id}: the width it wraps to is 1 to 5000 mm");
    assert_eq!([width(json!(1.0)), width(json!(5000.0))], ["read".to_string(), "read".into()]);
    assert_eq!([width(json!(0.99)), width(json!(5000.5)), width(json!(-60.0))], [rule.clone(), rule.clone(), rule]);
    for hostile in [json!("60"), json!([60.0]), json!({})] {
        assert!(width(hostile.clone()).starts_with("damaged drawing: "), "{hostile}");
    }
}

/// How a note's lines break (#27221) is saved only where its lines can differ for it: it wraps, and says
/// Japanese or Chinese or reads a value that may be. A wrapped note saved before has none, breaks at spaces
/// and saves the same bytes again.
#[test]
fn a_notes_line_breaks_save_only_where_they_matter() {
    let (mut d, [on_sheet, ..]) = noted();
    let at = d.notes.index_of(on_sheet).unwrap();
    let id = ids::encode(on_sheet);
    let field = Content(vec![Part::Field { source: Source::Component, key: "material".into(), format: Default::default() }]);
    for (content, wrap_mm, saved) in [
        (text("すべての角を面取りすること"), Some(30.0), Some("by_script")),
        (text("すべての角を面取りすること"), None, None),
        (text("Break all edges"), Some(30.0), None),
        (field, Some(30.0), Some("by_script")),
    ] {
        let note_now = Arc::make_mut(d.notes.get_mut(at).unwrap());
        (note_now.content, note_now.wrap_mm) = (content.into(), wrap_mm);
        // As it was saved before: nothing about breaks, at spaces, and the same bytes again.
        note_now.line_breaks = LineBreaks::AtSpaces;
        let before = d.to_json().unwrap();
        assert!(!before.contains("line_breaks"));
        let read = Drawing::from_json(&before).unwrap();
        assert!(read.notes.by_id(on_sheet).unwrap().line_breaks.is_at_spaces());
        assert_eq!(read.to_json().unwrap(), before);
        // As it is saved now.
        Arc::make_mut(d.notes.get_mut(at).unwrap()).set_line_breaks();
        let mut now = file(&d);
        assert_eq!(note(&mut now, &id).get("line_breaks").and_then(Value::as_str), saved);
        assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), d);
    }
    assert!(refused(&d, |v| note(v, &id)["line_breaks"] = json!("anywhere")).starts_with("damaged drawing: "));
}

/// N1: a note saved before styles (#27221), its text with line breaks and fields, reads back what it
/// said and saves its content as it was; a styled note saves its paragraphs and reads back as saved;
/// a broken styled content is refused, naming the note.
#[test]
fn a_notes_content_saves_as_before_unless_styled() {
    let (d, [on_sheet, _, _]) = noted();
    let id = ids::encode(on_sheet);
    let older = json!([{"text": "Sheet "}, {"field": {"source": "sheet", "key": "number"}}, {"text": "\nof two\n"}]);
    let mut v = file(&d);
    note(&mut v, &id)["content"] = older.clone();
    let read = Drawing::from_json(&v.to_string()).unwrap();
    let content = &read.notes.by_id(on_sheet).unwrap().content;
    assert!(content.is_unstyled());
    assert_eq!(content.rich().paragraphs.len(), 3, "a paragraph a line");
    let mut again = file(&read);
    let saved = note(&mut again, &id)["content"].clone();
    assert_eq!(
        saved,
        json!([{"text": "Sheet "}, {"field": {"source": "sheet", "key": "number", "format": {"unit": null, "decimals": null}}}, {"text": "\nof two\n"}])
    );
    // Styled: its paragraphs, and the same bytes again.
    let styled = json!([{"runs": [{"content": {"text": "Break all edges"}, "style": {"bold": true, "underline": true}}], "align": "center"}]);
    note(&mut v, &id)["content"] = styled.clone();
    let read = Drawing::from_json(&v.to_string()).unwrap();
    assert!(!read.notes.by_id(on_sheet).unwrap().content.is_unstyled());
    assert_eq!(note(&mut file(&read), &id)["content"], styled);
    assert_eq!(Drawing::from_json(&read.to_json().unwrap()).unwrap().to_json().unwrap(), read.to_json().unwrap());
    // Broken: refused, naming the note.
    let broken = |content: Value| refused(&d, |v| note(v, &id)["content"] = content);
    assert_eq!(
        broken(json!([{"runs": [{"content": {"text": "a\nb"}, "style": {"bold": true}}]}])),
        format!("damaged drawing: note {id}: a run holds no line break: a break starts the next paragraph")
    );
    assert_eq!(broken(json!([{"runs": [], "align": "center"}])), format!("damaged drawing: note {id}: it has some text"));
    assert!(broken(json!([{"runs": [{"content": {"text": "a"}, "style": {"blink": true}}]}])).starts_with("damaged drawing: "));
}

/// A drawing saved before notes had styles opens with a plain note of any number of lines, and saves it as it
/// was: the limit on paragraphs is for styled text.
#[test]
fn a_plain_note_of_many_lines_still_reads() {
    let (d, [on_sheet, _, _]) = noted();
    let id = ids::encode(on_sheet);
    let long = json!([{"text": vec!["x"; 300].join("\n")}]);
    let mut v = file(&d);
    note(&mut v, &id)["content"] = long.clone();
    let read = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(read.notes.by_id(on_sheet).unwrap().content.rich().paragraphs.len(), 300);
    assert_eq!(note(&mut file(&read), &id)["content"], long);
    // One word of it styled: more paragraphs than styled text holds.
    let mut lines: Vec<Value> = (0..300).map(|_| json!({"runs": [{"content": {"text": "x"}}]})).collect();
    lines[7]["runs"][0]["style"] = json!({"bold": true});
    let why = refused(&d, |v| note(v, &id)["content"] = json!(lines));
    assert!(why.contains("at most 256 paragraphs"), "{why}");
}

/// A word's own text height is held to a note's.
#[test]
fn a_words_size_is_held_to_a_notes() {
    let (d, [on_sheet, _, _]) = noted();
    let id = ids::encode(on_sheet);
    let with = |size: f64| refused(&d, |v| note(v, &id)["content"] = json!([{"runs": [{"content": {"text": "a"}, "style": {"size_mm": size}}]}]));
    for size in [0.5, 7.0, 100.0] {
        assert_eq!(with(size), "read", "{size}");
    }
    for size in [0.4, 100.5, 200.0] {
        assert!(with(size).contains("text height is 0.5 to 100 mm"), "{size}: {}", with(size));
    }
}
