//! The General Tolerance window (#36553).

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::Vec3Geom;

use super::*;
use crate::scenario::Harness;

/// An 80 x 40 x 30 box with, on its front plane, its height without a tolerance and its length with ±0.05:
/// the plane and the two dimensions' ids.
fn block() -> (Harness, u64, [String; 2]) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let corner = |at: [f64; 3]| json!({"vertex": at, "body": "Box"});
    let height = json!({"sketch": plane, "entities": [corner([0.0, 0.0, 0.0]), corner([0.0, 0.0, 30.0])], "type": "vertical", "text_at": [-20, 15]});
    let length = json!({"sketch": plane, "entities": [{"edge": [40, 0, 0], "body": "Box"}], "type": "horizontal", "text_at": [40, -15],
                        "tolerance": {"plus": 0.05, "minus": 0.05}});
    for dimension in [height, length] {
        h.app.run("sketch.dimension", dimension).unwrap();
    }
    let sketch = &h.app.session.doc.annotations.plane(plane).unwrap().sketch;
    let ids: Vec<String> = sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.clone()).collect();
    (h, plane, ids.try_into().unwrap())
}

fn form(h: &mut Harness) -> &mut Form {
    let Some(Kind::GeneralTolerance(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the window is open") };
    k
}

fn row(up_to: &str, deviation: &str) -> Row {
    Row { up_to: up_to.into(), deviation: deviation.into() }
}

fn dimension(plane: u64, id: &str) -> Sel {
    Sel::SketchConstraint { id: format!("{plane}:{id}") }
}

fn face(x: f64, y: f64, z: f64, index: usize) -> Sel {
    Sel::Face { body: "Box".into(), index, point: Vec3::new(x, y, z) }
}

/// The table is typed, OK saves it as one step, and the window opens on what is saved. A dimension says
/// what holds for it and where that is from: the general tolerance, or its own.
#[test]
fn a_table_is_typed_and_a_dimension_says_where_its_tolerance_is_from() {
    let (mut h, plane, [height, length]) = block();
    h.app.start(SET);
    h.frames(3);
    let k = form(&mut h);
    assert!(k.table && !k.surface && k.rows == [Row::default()], "{k:?}");
    k.rows = vec![row("6", "0.1"), row("30", "0,2"), row("", "0.3")];
    k.angle = "1".into();
    k.text = "company standard 4711".into();
    h.frames(3);
    assert!(h.app.session.doc.annotations.general.is_empty(), "what OK would do is only asked");
    let steps = h.app.session.undo.len();
    crate::dialogs::confirm(&mut h.app);
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");

    let of = name(&h.app, 0);
    assert_eq!(holds(&h.app, &dimension(plane, &height)).text, format!("30 ±0.2, from the general tolerance of {of}"));
    let own = holds(&h.app, &dimension(plane, &length)).text;
    assert!(own.ends_with(", its own tolerance"), "{own}");
    h.app.run("sketch.dimension_tolerance", json!({"sketch": plane, "dimension": length, "tolerance": null})).unwrap();
    assert_eq!(holds(&h.app, &dimension(plane, &length)).text, format!("80 ±0.3, from the general tolerance of {of}"));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(holds(&h.app, &dimension(plane, &length)).text, own, "undo brings its own back");

    h.app.start(SET);
    h.frames(3);
    let k = form(&mut h);
    assert_eq!(k.rows, [row("6", "0.1"), row("30", "0.2"), row("", "0.3")]);
    assert_eq!((k.angle.as_str(), k.text.as_str(), k.sizes, k.distances, k.angles), ("1", "company standard 4711", true, false, true));
    // Nothing left in it takes it away.
    (k.table, k.text) = (false, String::new());
    h.frames(2);
    crate::dialogs::confirm(&mut h.app);
    h.frames(3);
    assert!(h.app.session.doc.annotations.general.is_empty());
    assert_eq!(holds(&h.app, &dimension(plane, &height)).text, format!("None: {of} has no general tolerance"));
}

/// A click on a dimension's value picks it into the open window, and its menu opens the window on it.
#[test]
fn a_dimension_is_picked_by_its_value_and_from_its_menu() {
    let (mut h, plane, [height, _]) = block();
    h.app.run(SET, json!({"sizes": {"ranges": [{"deviation": 0.2}]}})).unwrap();
    h.call("ui.view", json!({"view": "front"}));
    h.frames(4);
    let value = |id: &str| crate::dim_view::model_drawn().into_iter().find(|(of, own, _)| *of == plane && own == id).unwrap().2;
    h.app.start(SET);
    h.frames(3);
    let at = value(&height);
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[ASKED].items, [dimension(plane, &height)]);
    h.app.dialog = None;
    h.frames(2);
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::PlaneDimension { plane, id: height.clone() });
    let item = menu.iter().find(|item| item.id == "ui.generalTolerance").unwrap();
    assert_eq!(item.params, Some(json!({"plane": plane, "dimension": height})));
    open(&mut h.app, 0, Some(dimension(plane, &height)));
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[ASKED].items, [dimension(plane, &height)]);
    assert_eq!(form(&mut h).rows, [row("", "0.2")]);
}

/// The surface profile with its datums and a face left out. The status bar says of one selected face which
/// profile holds, and a part without one says nothing.
#[test]
fn a_face_says_which_surface_profile_holds() {
    let (mut h, plane, _) = block();
    let index = |h: &Harness, at: [f64; 3]| {
        let state = h.app.session.model.state();
        let faces = state.body("Box").unwrap().body.faces(0.01).unwrap();
        faces.iter().min_by(|a, b| a.centroid.distance(at.into()).total_cmp(&b.centroid.distance(at.into()))).unwrap().index
    };
    let [front, right] = [index(&h, [40.0, 0.0, 15.0]), index(&h, [80.0, 20.0, 15.0])];
    h.app.session.selection = vec![face(40.0, 0.0, 15.0, front)];
    assert_eq!(crate::status_bar::selection_summary(&h.app).as_deref(), Some("1 face of Box"));
    for at in [[60, 20, 0], [0, 20, 15]] {
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [0, -10]})).unwrap();
    }
    h.app.session.selection.clear();
    h.app.start(SET);
    let k = form(&mut h);
    (k.table, k.surface) = (false, true);
    (k.tolerance, k.datums) = ("0.3".into(), "a, B".into());
    h.app.dialog.as_mut().unwrap().inputs[EXCEPT].items = vec![face(80.0, 20.0, 15.0, right)];
    h.frames(3);
    crate::dialogs::confirm(&mut h.app);
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let of = name(&h.app, 0);
    h.app.session.selection = vec![face(40.0, 0.0, 15.0, front)];
    let said = format!("Surface profile 0.3 | A | B, from the general tolerance of {of}");
    assert_eq!(crate::status_bar::selection_summary(&h.app), Some(format!("1 face of Box · {said}")));
    assert_eq!(holds(&h.app, &face(80.0, 20.0, 15.0, right)).text, "No general surface profile: this face is left out");
    // The window has the face again, and OK with nothing changed changes nothing.
    h.app.session.selection.clear();
    h.app.start(SET);
    h.frames(2);
    let left_out = &h.app.dialog.as_ref().unwrap().inputs[EXCEPT].items;
    assert!(matches!(left_out.as_slice(), [Sel::Face { index, .. }] if *index == right), "{left_out:?}");
    let (doc, steps) = (h.app.session.doc.clone(), h.app.session.undo.len());
    crate::dialogs::confirm(&mut h.app);
    h.frames(2);
    assert_eq!((&h.app.session.doc.annotations, h.app.session.undo.len()), (&doc.annotations, steps));
}

/// The dimensions a newer standard takes the tolerance from are named before OK, and distances can't be
/// chosen with it. What isn't a number is refused in place.
#[test]
fn the_window_names_what_loses_its_tolerance() {
    let (mut h, _, _) = block();
    h.app.run("solid.box", json!({"corner": [60, -1, 20], "length": 21, "width": 42, "height": 11, "operation": "cut"})).unwrap();
    let plane = h.app.session.doc.annotations.planes[0].id;
    let corner = |at: [f64; 3]| json!({"vertex": at, "body": "Box"});
    let step = json!({"sketch": plane, "entities": [corner([0.0, 0.0, 30.0]), corner([80.0, 0.0, 20.0])], "type": "vertical", "text_at": [95, 25]});
    h.app.run("sketch.dimension", step).unwrap();
    let old = json!({"standard": "iso2768_1_1989", "sizes": {"ranges": [{"deviation": 0.2}]}, "applies_to": ["sizes", "distances"]});
    h.app.run(SET, old).unwrap();
    h.app.start(SET);
    h.frames(2);
    let k = form(&mut h);
    assert!(k.distances && k.standard == 1, "{k:?}");
    k.standard = 2;
    h.frames(3);
    let said = form(&mut h).preview.said.clone().unwrap().unwrap();
    assert_eq!(named(&h.app, &said["loses"]), "10", "{said}");
    crate::dialogs::confirm(&mut h.app);
    h.frames(2);
    let general = &h.app.session.doc.annotations.general[0];
    assert_eq!((general.standard, general.applies_to.contains(&Covers::Distances)), (Some(Edition::Iso2768Of2026), false));

    h.app.start(SET);
    form(&mut h).rows[0].deviation = "x".into();
    h.frames(2);
    crate::dialogs::confirm(&mut h.app);
    h.frames(2);
    let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
    assert!(format!("{refused:?}").contains("`x` is not a number"), "{refused:?}");
}

/// A CSV file fills the table. One that can't be read changes nothing.
#[test]
fn a_file_fills_the_table() {
    let path = std::env::temp_dir().join(format!("solidcraft-36553-ui-{}.csv", std::process::id()));
    let mut h = Harness::new();
    h.app.start(SET);
    std::fs::write(&path, "up_to_mm,deviation_mm\n6,0.1\n,0.3\nangle_deg,0.5\n").unwrap();
    load_table(&mut h.app, path.to_str().unwrap());
    let k = form(&mut h);
    assert_eq!((k.unit.as_str(), k.angle.as_str()), ("mm", "0.5"));
    assert_eq!(k.rows, [row("6", "0.1"), row("", "0.3")]);
    std::fs::write(&path, "6,0.1\n").unwrap();
    load_table(&mut h.app, path.to_str().unwrap());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(form(&mut h).rows.len(), 2);
}
