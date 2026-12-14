use serde_json::{Value, json};
use solidcraft_engine::Sel;

use super::*;
use crate::scenario::Harness;

fn curve(id: &str) -> Sel {
    Sel::SketchCurve { id: id.into(), sketch: None }
}

fn constraint(id: &str) -> Sel {
    Sel::SketchConstraint { id: id.into() }
}

/// A 40 x 20 rectangle being edited, with its first side dimensioned: four lines held by
/// coincident, horizontal and vertical constraints, and one dimension. Returns the harness, the
/// first side and the dimension's constraint id.
fn rectangle() -> (Harness, String, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})).unwrap();
    let side = sketch(&h).curves[0].id.clone();
    h.app.run("sketch.dimension", json!({"entities": [side], "value": 40})).unwrap();
    let dimension = sketch(&h).constraints.iter().find(|c| c.kind.is_dimension()).map(|c| c.id.clone()).unwrap();
    // Draw the palette, then open its Constraints section.
    h.run(&json!([{"frames": 3}, {"click": {"handle": "dialog:section:Constraints"}}, {"frames": 3}])).unwrap();
    (h, side, dimension)
}

fn sketch(h: &Harness) -> solidcraft_engine::sketch::Sketch {
    let id = h.app.session.active_sketch.unwrap();
    crate::open_meshing::session_world(&h.app.session).sketch(id).unwrap().sketch.clone()
}

fn solved_rows(h: &Harness, filter: &Filter) -> Vec<Row> {
    let world = crate::open_meshing::session_world(&h.app.session);
    rows(world.sketch(h.app.session.active_sketch.unwrap()).unwrap(), filter)
}

/// The ids `sketch.constraint_list` gives for `params`: the engine's own answer to what a
/// selection's rows are.
fn listed(h: &mut Harness, params: Value) -> Vec<String> {
    let reply = h.app.run("sketch.constraint_list", params).unwrap();
    reply["constraints"].as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap().to_owned()).collect()
}

fn count(name: &str) -> Option<usize> {
    crate::scenario::count_of(name).map(|n| n as usize)
}

fn rows_drawn(_h: &mut Harness, want: usize) -> Result<(), String> {
    match count("sketch_constraint_list:rows") {
        Some(n) if n == want => Ok(()),
        got => Err(format!("rows drawn: got {got:?}, want {want}")),
    }
}

fn flagged(flag: &str, id: &str) -> bool {
    crate::scenario::handle_at(&format!("sketch_constraint_list:{flag}:{id}")).is_some()
}

fn select_only(h: &mut Harness) {
    h.run(&json!([{"click": {"handle": "sketch_palette:toggle:constraint_list_selected_only"}}, {"frames": 3}])).unwrap();
}

/// A selected curve lists the constraints on it, as the engine lists them, and nothing else.
#[test]
fn the_constraint_list_shows_the_constraints_of_a_selected_curve() {
    let (mut h, side, dimension) = rectangle();
    let total = sketch(&h).constraints.len();
    let on_side = listed(&mut h, json!({"curves": [side]}));
    assert!(on_side.contains(&dimension) && on_side.len() < total, "{on_side:?} of {total}");

    rows_drawn(&mut h, total).unwrap();
    select_only(&mut h);
    h.app.session.selection = vec![curve(&side)];
    h.frames(3);
    rows_drawn(&mut h, on_side.len()).unwrap();

    let filter = Filter { curves: vec![side.clone()], points: Vec::new() };
    let ids: Vec<String> = solved_rows(&h, &filter).into_iter().map(|r| r.id).collect();
    assert_eq!(ids, on_side);
}

/// While the selection holds only constraints the filter keeps the last curves and points, so
/// clicking a row does not empty the list; an empty selection lists every constraint.
#[test]
fn selected_only_keeps_its_filter_while_only_constraints_are_selected() {
    let previous = Filter { curves: vec!["l1".into()], points: vec!["p2".into()] };
    assert_eq!(next_filter(&previous, &[constraint("c3")]), previous, "a constraint alone keeps the filter");
    assert_eq!(next_filter(&previous, &[constraint("c3"), constraint("c4")]), previous);
    let now = next_filter(&previous, &[curve("l2"), constraint("c3"), Sel::SketchPoint { id: "p5".into() }]);
    assert_eq!(now, Filter { curves: vec!["l2".into()], points: vec!["p5".into()] }, "curves and points replace it");
    assert_eq!(next_filter(&previous, &[]), Filter::default(), "nothing selected lists everything");

    let (mut h, side, dimension) = rectangle();
    let on_side = listed(&mut h, json!({"curves": [side.clone()]}));
    select_only(&mut h);
    h.app.session.selection = vec![curve(&side)];
    h.frames(3);
    rows_drawn(&mut h, on_side.len()).unwrap();
    h.app.session.selection = vec![constraint(&dimension)];
    h.frames(3);
    rows_drawn(&mut h, on_side.len()).unwrap();
    h.app.session.selection.clear();
    h.frames(3);
    let all = sketch(&h).constraints.len();
    rows_drawn(&mut h, all).unwrap();
}

/// The list remembers its choices per document: a sketch with the same id in another tab
/// starts with the whole list, not the first tab's "selected only" filter on curves it lacks. The
/// panel host scopes the section's ids by its owning document (`panel-content` in the panel
/// runtime), so the key needs no document of its own.
#[test]
fn another_documents_sketch_does_not_take_the_lists_filter() {
    let (mut h, side, _) = rectangle();
    let first = (h.app.session.uid, h.app.session.active_sketch);
    select_only(&mut h);
    h.app.session.selection = vec![curve(&side)];
    h.frames(3);
    crate::documents::new_tab(&mut h.app);
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    let circle = sketch(&h).curves[0].id.clone();
    h.app.run("sketch.dimension", json!({"entities": [circle], "value": 5})).unwrap();
    assert_ne!(h.app.session.uid, first.0);
    assert_eq!(h.app.session.active_sketch, first.1, "the same sketch id in both documents");
    assert!(sketch(&h).curve_index(&side).is_none(), "{side} is the first document's");
    let dimension = sketch(&h).constraints.iter().find(|c| c.kind.is_dimension()).map(|c| c.id.clone()).unwrap();
    h.app.session.selection = vec![constraint(&dimension)];
    h.frames(3);
    if count("sketch_constraint_list:rows").is_none() {
        h.run(&json!([{"click": {"handle": "dialog:section:Constraints"}}, {"frames": 3}])).unwrap();
    }
    let total = sketch(&h).constraints.len();
    rows_drawn(&mut h, total).unwrap();
}

/// A click on a row selects its constraint, the shared selection the canvas uses.
#[test]
fn clicking_a_row_selects_the_constraint() {
    let (mut h, _, dimension) = rectangle();
    h.run(&json!([{"click": {"handle": format!("sketch_constraint_list:row:{dimension}")}}, {"frames": 2}])).unwrap();
    assert_eq!(h.app.session.selection, vec![constraint(&dimension)]);
    // A constraint selected elsewhere marks its row.
    let other = sketch(&h).constraints.iter().find(|c| c.id != dimension).map(|c| c.id.clone()).unwrap();
    h.app.session.selection = vec![constraint(&other)];
    h.frames(3);
    assert!(flagged("selected", &other) && !flagged("selected", &dimension));
}

/// The toggle runs `sketch.suppress`: one undo step, the row greyed and counted.
#[test]
fn the_toggle_runs_sketch_suppress() {
    let (mut h, _, dimension) = rectangle();
    let undo = h.app.session.undo.len();
    h.run(&json!([{"click": {"handle": format!("sketch_constraint_list:suppress:{dimension}")}}, {"frames": 3}])).unwrap();
    assert!(sketch(&h).constraints.iter().any(|c| c.id == dimension && c.suppressed));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(flagged("greyed", &dimension));
    assert_eq!(count("sketch_constraint_list:suppressed"), Some(1));
    h.run(&json!([{"click": {"handle": format!("sketch_constraint_list:suppress:{dimension}")}}, {"frames": 3}])).unwrap();
    assert!(sketch(&h).constraints.iter().all(|c| !c.suppressed));
}

/// A kind the engine refuses to suppress shows a disabled toggle, and a click does nothing.
#[test]
fn a_refused_kinds_toggle_is_disabled() {
    let (mut h, _, dimension) = rectangle();
    h.app.run("sketch.toggle_driven", json!({"constraint": dimension})).unwrap();
    h.frames(3);
    let row = solved_rows(&h, &Filter::default()).into_iter().find(|r| r.id == dimension).unwrap();
    assert_eq!((row.status, row.refusal), (Status::Driven, Some(Refusal::Driven)));
    assert!(flagged("suppress_disabled", &dimension));
    let undo = h.app.session.undo.len();
    h.run(&json!([{"click": {"handle": format!("sketch_constraint_list:suppress:{dimension}")}}, {"frames": 3}])).unwrap();
    assert!(sketch(&h).constraints.iter().all(|c| !c.suppressed));
    assert_eq!(h.app.session.undo.len(), undo);
}

/// A row's value is written as the canvas writes the dimension: in the design's units with the
/// Length decimals preference, an angle with the Angle decimals one (#26053). By hand: 40 mm is
/// 40 / 25.4 = 1.574803... in, which an inch label keeps to four places as it has a fourth digit
/// (1.5748 vs 1.5750), so "1.5748 in"; 40 mm with one place is "40.0 mm"; 30° with two places is
/// "30.00°". The parameter follows after " = ".
#[test]
fn a_rows_value_follows_the_design_units_and_decimals() {
    let row = |value: f64, angle: bool| Row {
        id: "c1".into(),
        kind: if angle { "AngularDimension" } else { "LinearDimension" },
        dimension: true,
        value: Some(value),
        unit: Some(if angle { "°" } else { "mm" }),
        param: Some("d1".into()),
        suppressed: false,
        status: Status::Ok,
        entities: Vec::new(),
        refusal: None,
    };
    assert_eq!(value_text(&row(40.0, false), "in", 2, 1).as_deref(), Some("1.5748 in = d1"));
    assert_eq!(value_text(&row(40.0, false), "mm", 1, 1).as_deref(), Some("40.0 mm = d1"));
    assert_eq!(value_text(&row(30.0, true), "in", 3, 2).as_deref(), Some("30.00° = d1"));
}

/// Each refusal reads as its own reason: the German offset refusal once said a pattern
/// constraint belongs to its pattern, the pattern refusal's words.
#[test]
fn the_offset_refusal_names_an_offset_in_german() {
    crate::i18n::install();
    let de = solidcraft_ui_text::Locale::for_language("de");
    let offset = de.text("sketch.constraint_list.refused_offset");
    assert!(offset.contains("Versatz") && !offset.contains("Muster"), "{offset}");
    assert_ne!(offset, de.text("sketch.constraint_list.refused_pattern"));
}
