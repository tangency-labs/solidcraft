use crate::tests::{w23_add_parts_list, w23_assert_table_on_paper};
use cad_geom::det::DetMath;
use std::collections::BTreeSet;

use cad_values::{Vec2, Vec3};
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::paper::text::TextRun;

use super::*;
use crate::drawing_dimension_paper::GAP_MM;
use crate::drawing_dimension_paper::tests::measured;
use crate::drawing_scene::tests::{in_the_model, milestone_plate_script, reopened};
use crate::schema::tests::conforms;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = output_schema_for::<DimensionResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply) || !id.starts_with("drawing.dimension"), "{id}: {reply}");
    reply
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(ADD, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

/// A box 80 x 40 x 30 mm along X, Y and Z from the origin, called Box, and a drawing of it, open,
/// with its front view at 1:1: the session and the view's id.
fn front_view() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    drawn_from_the_front(s)
}

/// A drawing of `s`, open, with its front view at 1:1: the session and the view's id.
fn drawn_from_the_front(s: Session) -> (Session, u64) {
    drawn_from(s, NamedView::Front)
}

/// A drawing of `s`, open, with its view from `named` at 1:1: the session and the view's id.
fn drawn_from(mut s: Session, named: NamedView) -> (Session, u64) {
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(4896)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let kind = ViewKind::Base { source, view: ViewDirection::Named(named) };
    let settings = ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() };
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind,
        place: ViewPlace::At([200.0, 150.0]),
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, id)
}

#[test]
fn asme_metric_dimensions_omit_trailing_zeros() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 20, "height": 0.5, "body_name": "Box"}));
    run(
        &mut s,
        "drawing.create",
        json!({
            "units": "mm",
            "projection": "third",
            "first_sheet_paper": {"size": {"standard": "ansi_b"}, "orientation": "landscape"}
        }),
    );
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [100, 100]}));
    let width = json!({"overall": {"body": "Box", "direction": "horizontal"}});
    let height = json!({"overall": {"body": "Box", "direction": "vertical"}});
    let dimension = run(&mut s, ADD, json!({"view": view["view"], "kind": width}));
    reads(&dimension, 50.0, "50");
    reads(&run(&mut s, ADD, json!({"view": view["view"], "kind": height})), 0.5, "0.5");
    // A fractional override falls back to the profile's decimal presentation in millimetres.
    let fractional = run(&mut s, ADD, json!({"view": view["view"], "kind": height, "length_format": "fractional_inch", "offset_mm": 20}));
    assert_eq!(fractional["record"]["length_format"], json!({"fractional_inch": {"denominator": 16}}));
    reads(&fractional, 0.5, "0.5");
    let scene = run(&mut s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let id = ids::decode(dimension["dimension"].as_str().unwrap()).unwrap();
    let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|group| group["object"] == id).unwrap();
    assert!(group["items"].as_array().unwrap().iter().any(|item| item["text"] == "50"), "{group}");
}

#[test]
fn setting_a_drafting_profile_reformats_existing_dimensions_and_undo_restores_them() {
    let (mut s, view) = front_view();
    run(&mut s, "drawing.set", json!({"units": "mm"}));
    let dimension = add(&mut s, view, json!({"overall": {"body": "Box", "direction": "horizontal"}}));
    reads(&dimension, 80.0, "80.00");
    let id = ids::decode(dimension["dimension"].as_str().unwrap()).unwrap();
    let scene_shows = |s: &mut Session, text: &str| {
        let scene = run(s, "drawing.scene", json!({"sheet": "Sheet 1"}));
        let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|group| group["object"] == id).unwrap();
        assert!(group["items"].as_array().unwrap().iter().any(|item| item["text"] == text), "{group}");
    };
    scene_shows(&mut s, "80.00");
    run(&mut s, "drawing.set", json!({"profile": "asme_y14_5"}));
    scene_shows(&mut s, "80");
    run(&mut s, "edit.undo", json!({}));
    scene_shows(&mut s, "80.00");
}

/// The index of the box's edge from `a` to `b`, as `{body, index}` names it.
fn edge_index(s: &Session, a: [f64; 3], b: [f64; 3]) -> usize {
    let (a, b) = (Vec3::from(a), Vec3::from(b));
    let state = s.model.state();
    let body = &state.body("Box").unwrap().body;
    let joins = |[p, q]: [Vec3; 2]| (p.dist(a) < 1e-9 && q.dist(b) < 1e-9) || (p.dist(b) < 1e-9 && q.dist(a) < 1e-9);
    let ends = |e: usize| body.edge_curve(e).map(|curve| curve.interval().map(|t| curve.point(t).unwrap()));
    (0..body.edge_count()).position(|e| ends(e).is_some_and(joins)).unwrap()
}

/// The index of the box's edge whose every point is `radius` from `centre`, as `{body, index}`
/// names it: one of a circle's or an arc's.
fn round_index(s: &Session, centre: [f64; 3], radius: f64) -> usize {
    let centre = Vec3::from(centre);
    let state = s.model.state();
    let mesh = state.body("Box").unwrap().mesh();
    mesh.edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - radius).abs() < 1e-6)).unwrap()
}

fn edit(s: &mut Session, dimension: &Value, set: Value) -> Value {
    s.execute(EDIT, &json!({"dimension": dimension, "set": set})).unwrap_or_else(|e| panic!("{EDIT}: {e}"))
}

fn add(s: &mut Session, view: u64, kind: Value) -> Value {
    run(s, ADD, json!({"view": ids::encode(view), "kind": kind}))
}

// #36629: the reviewer names both dimensions, even when their numbers agree.
const COMPARE: &str = "drawing.dimension.compare";

fn reviewed_width() -> (Session, Value) {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "80 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 40, "height": 30, "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let ends = json!([{"vertex": [0, 0, 30], "body": "Box"}, {"vertex": [80, 0, 30], "body": "Box"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "type": "horizontal", "entities": ends, "text_at": [40, 42]}));
    let constraint = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    run(&mut s, "sketch.dimension_tolerance", json!({"sketch": plane, "dimension": constraint, "tolerance": {"plus": 0.2, "minus": 0.1}}));
    let (mut s, view) = drawn_from_the_front(s);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = ids::encode(view);
    let width = run(&mut s, ADD, json!({"view": view, "kind": {"length": {"edge": [40, 0, 30]}}, "tolerance": {"lower": 79.9, "upper": 80.2}}));
    (s, json!({"plane": plane, "constraint": constraint, "sheet": sheet, "view": view, "dimension": width["dimension"], "path": []}))
}

fn comparison(s: &mut Session, pair: &Value) -> Value {
    let (doc, steps, dirty, values) = (s.doc.clone(), s.undo.len(), s.is_dirty(), s.dimension_values.clone());
    let reply = s.execute(COMPARE, pair).unwrap();
    let schema = output_schema_for::<crate::schema::drawing_dimension::ComparisonResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!((s.undo.len(), s.is_dirty()), (steps, dirty));
    assert_eq!(s.dimension_values, values);
    reply
}

#[test]
fn a_reviewed_width_compares_physical_limits_across_scales_and_display_units() {
    let (mut s, pair) = reviewed_width();
    let first = comparison(&mut s, &pair);
    assert_eq!(first["status"], "equivalent", "{first}");
    assert_eq!(first["scale"], 1.0);
    assert_eq!(first["model"], json!({"nominal": 80.0, "lower": 79.9, "upper": 80.2}));
    run(&mut s, "drawing.view.edit", json!({"view": pair["view"], "set": {"scale": "2:1", "rotation": 90}}));
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let turned = comparison(&mut s, &pair);
    assert_eq!(turned["status"], "equivalent", "{turned}");
    assert_eq!(turned["scale"], 2.0);
    assert_eq!(turned["model_unit"], "mm");
    assert_eq!(turned["sheet_unit"], "in");
    assert_eq!(turned["unit"], "mm");
    assert_eq!(turned["on_sheet"], first["on_sheet"]);
    assert_eq!(turned["differences"], json!([]));
}

#[test]
fn a_reviewed_detail_can_confirm_only_the_width_its_region_contains() {
    let (mut s, mut pair) = reviewed_width();
    let request = json!({"parent": pair["view"], "boundary": {"rectangle": {"min": [-1, 25], "max": [81, 31]}},
        "scale": "2:1", "place": {"at": [150, 70]}});
    let detail = run(&mut s, "drawing.view.detail", request)["view"].clone();
    let kind = json!({"length": {"edge": [40, 0, 30]}});
    let second = run(&mut s, ADD, json!({"view": detail, "kind": kind, "tolerance": {"plus": 0.2, "minus": 0.1}}));
    pair["dimension"] = second["dimension"].clone();
    assert_eq!(comparison(&mut s, &pair)["status"], "unresolved", "the reviewed view is still the parent");
    pair["view"] = detail;
    let before = comparison(&mut s, &pair);
    assert_eq!(before["status"], "equivalent", "{before}");
    assert_eq!(before["scale"], 2.0);
    let crop = json!({"rectangle": {"min": [10, 25], "max": [81, 31]}});
    run(&mut s, "drawing.view.edit", json!({"view": pair["view"], "set": {"boundary": crop}}));
    let after = comparison(&mut s, &pair);
    assert_eq!(after["status"], "unresolved", "{after}");
    assert_eq!(after["differences"], json!([]));
}

#[test]
fn a_reviewed_width_uses_the_current_model_and_keeps_absolute_sheet_limits() {
    let (mut s, pair) = reviewed_width();
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "80.05 mm"}));
    // A view must keep at least one visible body when the measured one is hidden.
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [88, 0, 0], "body_name": "Other"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let live = comparison(&mut s, &pair);
    assert_eq!(live["status"], "changed", "{live}");
    assert_eq!(live["differences"], json!(["lower", "upper"]));
    for side in ["model", "on_sheet"] {
        assert!((live[side]["nominal"].as_f64().unwrap() - 80.05).abs() < 1e-8);
    }
    assert!((live["model"]["lower"].as_f64().unwrap() - 79.95).abs() < 1e-8);
    assert_eq!(live["on_sheet"]["lower"], 79.9);
    run(&mut s, "drawing.view.edit", json!({"view": pair["view"], "set": {"hide_bodies": [{"path": [], "body": "Box"}]}}));
    let hidden = comparison(&mut s, &pair);
    assert_eq!(hidden["status"], "unresolved", "{hidden}");
    assert_eq!(hidden["differences"], json!([]));
}

#[test]
fn a_reviewed_width_waits_for_the_model_checks_to_settle() {
    let (mut s, pair) = reviewed_width();
    let finish = s.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
    // Even a finished batch can still have a refusal the model has not taken in.
    finish();
    assert!(s.model.checking_features());
    let pending = comparison(&mut s, &pair);
    assert_eq!(pending["status"], "unresolved", "{pending}");
    assert!(pending["model"].is_null());
    assert!(s.model.checking_features(), "comparison must leave the checks to the caller");
    s.settle_feature_checks(true);
    assert_eq!(comparison(&mut s, &pair)["status"], "equivalent");
}

#[test]
fn a_reviewed_width_with_a_free_end_is_unresolved_even_when_the_values_agree() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "80 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 40, "height": 30, "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].clone();
    let free = run(&mut s, "sketch.point", json!({"sketch": plane, "point": [80, 30], "connect": false}));
    let ends = json!([{"vertex": [0, 0, 30], "body": "Box"}, free["point"]]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "type": "horizontal", "entities": ends, "text_at": [40, 42]}));
    let constraint = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let (mut s, view) = drawn_from_the_front(s);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let width = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let pair =
        json!({"plane": plane, "constraint": constraint, "sheet": sheet, "view": ids::encode(view), "dimension": width["dimension"], "path": []});
    let same = comparison(&mut s, &pair);
    assert_eq!(same["status"], "unresolved", "{same}");
    assert!(same["why"].as_str().unwrap().contains("unlinked"));

    // The part and sheet grow together. The free point still at 80 mm proves no difference.
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "90 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let grown = comparison(&mut s, &pair);
    assert_eq!(grown["status"], "unresolved", "{grown}");
    assert_eq!(grown["differences"], json!([]));
}

#[test]
fn a_reviewed_width_with_one_frozen_end_cannot_confirm_a_match() {
    let (mut s, pair) = reviewed_width();
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    let link = s.doc.annotations.planes[0].sketch.links[0].id.clone();
    run(&mut s, "sketch.freeze_link", json!({"sketch": pair["plane"], "link": link}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let frozen = comparison(&mut s, &pair);
    assert_eq!(frozen["status"], "unresolved", "{frozen}");
    assert!(frozen["why"].as_str().unwrap().contains("frozen"));
    assert_eq!(frozen["differences"], json!([]));
}

#[test]
fn a_reviewed_angle_reports_both_limits_in_degrees() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    let edges = json!([{"edge": [0, 0, 15], "body": "Box"}, {"edge": [40, 0, 0], "body": "Box"}]);
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "type": "angle", "entities": edges, "text_at": [10, 10], "tolerance": {"plus": 0.5, "minus": 0.25}}),
    );
    let constraint = s.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let (mut s, view) = drawn_from_the_front(s);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = ids::encode(view);
    let kind = json!({"angle": {"a": [40, 0, 0], "b": [0, 0, 15]}});
    let angle = run(&mut s, ADD, json!({"view": view, "kind": kind, "tolerance": {"lower": 89.75, "upper": 90.5}}));
    let pair = json!({"plane": plane, "constraint": constraint, "sheet": sheet, "view": view, "dimension": angle["dimension"], "path": []});
    let result = comparison(&mut s, &pair);
    assert_eq!(result["status"], "equivalent", "{result}");
    assert_eq!(result["unit"], "deg");
    for side in ["model", "on_sheet"] {
        assert!((result[side]["lower"].as_f64().unwrap() - 89.75).abs() < 1e-8);
        assert!((result[side]["upper"].as_f64().unwrap() - 90.5).abs() < 1e-8);
    }
}

#[test]
fn a_reviewed_width_reports_each_limit_separately_before_rounding() {
    let (mut s, pair) = reviewed_width();
    for (tolerance, expected) in [
        (json!({"lower": 79.9, "upper": 80.201}), json!(["upper"])),
        (json!({"lower": 79.8, "upper": 80.2}), json!(["lower"])),
        (Value::Null, json!(["lower", "upper"])),
    ] {
        edit(&mut s, &pair["dimension"], json!({"tolerance": tolerance}));
        let changed = comparison(&mut s, &pair);
        assert_eq!(changed["status"], "changed", "{changed}");
        assert_eq!(changed["differences"], expected);
    }
}

fn block_in_assembly() -> (Session, u64) {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    (s, part["occurrence"].as_u64().unwrap())
}

#[test]
fn a_reviewed_root_dimension_follows_a_singly_placed_part_only() {
    let (mut s, first) = block_in_assembly();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].clone();
    let edge = json!([{"edge": [0, 0, 15], "body": "Box"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "type": "vertical", "entities": edge, "text_at": [-20, 15]}));
    let annotation = &s.doc.annotations.planes[0];
    assert_eq!(annotation.component, 0);
    assert!(annotation.sketch.links[0].placement.is_none());
    let constraint = annotation.sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let (mut s, view) = drawn_from_the_front(s);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let path = json!([first]);
    let height = add(&mut s, view, json!({"length": {"edge": {"point": [0, 0, 15], "path": path}}}));
    let pair =
        json!({"plane": plane, "constraint": constraint, "sheet": sheet, "view": ids::encode(view), "dimension": height["dimension"], "path": path});
    let single = comparison(&mut s, &pair);
    assert_eq!(single["status"], "equivalent", "{single}");
    assert_eq!(single["model"]["nominal"], 30.0);

    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let link = s.doc.annotations.planes[0].sketch.links[0].id.clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sketch.freeze_link", json!({"sketch": plane, "link": link}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let frozen = comparison(&mut s, &pair);
    assert_eq!(frozen["status"], "unresolved", "{frozen}");
    assert!(frozen["why"].as_str().unwrap().contains("frozen"));

    // The original link recorded no occurrence. A second copy makes its source uncertain.
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sketch.resume_link", json!({"sketch": plane, "link": link}));
    run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}));
    assert!(!s.doc.annotations.planes[0].sketch.links[0].frozen);
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let copies = comparison(&mut s, &pair);
    assert_eq!(copies["status"], "unresolved", "{copies}");
    assert_eq!(copies["differences"], json!([]));
}

#[test]
fn a_reviewed_root_dimension_with_a_source_path_matches_only_that_copy() {
    let (mut s, first) = block_in_assembly();
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].clone();
    let edge = json!([{"edge": [100, 0, 15], "body": "Box", "path": [copy]}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "type": "vertical", "entities": edge, "text_at": [90, 15]}));
    let sketch = &s.doc.annotations.planes[0].sketch;
    assert_eq!(sketch.links[0].placement.as_ref().unwrap().source, [copy]);
    let constraint = sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let (mut s, view) = drawn_from_the_front(s);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    // Both sheet dimensions measure 30 mm and each agrees with its reviewed path.
    for (x, occurrence, expected) in [(0, first, "unresolved"), (100, copy, "equivalent")] {
        let height = add(&mut s, view, json!({"length": {"edge": {"point": [x, 0, 15], "path": [occurrence]}}}));
        let pair = json!({"plane": plane, "constraint": constraint, "sheet": sheet, "view": ids::encode(view),
                          "dimension": height["dimension"], "path": [occurrence]});
        let result = comparison(&mut s, &pair);
        assert_eq!(result["status"], expected, "{result}");
    }
}

#[test]
fn a_reviewed_placement_is_required_even_for_identical_copies() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"component": part["component"], "on": {"view": "front"}}))["plane"].clone();
    let edge = json!([{"edge": [0, 0, 15], "body": "Box"}]);
    run(&mut s, "sketch.dimension", json!({"sketch": plane, "type": "vertical", "entities": edge, "text_at": [-20, 15]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [100, 0, 0]}))["occurrence"].clone();
    let (mut s, view) = drawn_from_the_front(s);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let length = |at: [i32; 3]| json!({"length": {"edge": {"point": at, "path": [part["occurrence"]]}}});
    let height = add(&mut s, view, length([0, 0, 15]));
    let mut pair =
        json!({"plane": plane, "constraint": "k1", "sheet": sheet, "view": ids::encode(view), "dimension": height["dimension"], "path": [copy]});
    let wrong = comparison(&mut s, &pair);
    assert_eq!(wrong["status"], "unresolved", "{wrong}");
    assert_eq!(wrong["differences"], json!([]));
    pair["path"] = json!([part["occurrence"]]);
    let right = comparison(&mut s, &pair);
    assert_eq!(right["status"], "equivalent", "{right}");
    assert_eq!(right["model"]["nominal"], 30.0);
    // The supplied pair wins even though the view still holds a dimension of exactly 30.
    pair["dimension"] = add(&mut s, view, length([40, 0, 30]))["dimension"].clone();
    let other = comparison(&mut s, &pair);
    assert_eq!(other["status"], "changed", "{other}");
    assert_eq!(other["differences"], json!(["nominal"]));
}

#[test]
fn a_reviewed_pair_never_falls_back_to_matching_by_value() {
    let (mut s, pair) = reviewed_width();
    for key in ["path", "plane", "constraint", "sheet", "view", "dimension"] {
        let mut missing = pair.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(s.execute(COMPARE, &missing).is_err(), "{missing}");
        let mut wrong = pair.clone();
        wrong[key] = match key {
            "path" => json!([99]),
            "plane" => json!(99),
            "constraint" => json!("unknown"),
            _ => json!(ids::encode(99)),
        };
        let reply = comparison(&mut s, &wrong);
        assert_eq!(reply["status"], "unresolved", "{key}: {reply}");
        assert!(reply["why"].is_string());
        assert_eq!(reply["differences"], json!([]));
    }
    edit(&mut s, &pair["dimension"], json!({"tolerance": null, "override_text": "80"}));
    let overridden = comparison(&mut s, &pair);
    assert_eq!(overridden["status"], "unresolved", "{overridden}");
    assert_eq!(overridden["differences"], json!([]));
}

#[test]
fn a_reviewed_edge_split_in_two_is_ambiguous_even_with_a_last_good_width() {
    let (mut s, pair) = reviewed_width();
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, INSPECT, json!({"dimension": pair["dimension"]}));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 5, "height": 5, "corner": [35, -1, 26], "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let split = comparison(&mut s, &pair);
    assert_eq!(split["status"], "ambiguous", "{split}");
    assert!(split["why"].is_string());
    assert_eq!(split["differences"], json!([]));
}

fn reads(reply: &Value, value: f64, text: &str) {
    assert_eq!((reply["status"].as_str(), reply["text"].as_str()), (Some("ok"), Some(text)), "{reply}");
    assert!((reply["value"].as_f64().unwrap() - value).abs() < 1e-9, "{reply}");
}

/// A dimension added by points or by edges is saved by the edges' names, and reads as the front
/// view shows the box: its bottom front corners 80 apart, its top front edge 80 long, and that
/// edge square to the left front edge.
#[test]
fn a_dimension_is_added_by_points_or_edges_and_saved_by_name() {
    let (mut s, view) = front_view();
    let steps = s.undo.len();
    let by_points = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0], "direction": "horizontal"}}));
    reads(&by_points, 80.0, "80.00");
    assert_eq!((by_points["exact"].clone(), by_points["foreshortened"].clone()), (json!(true), json!(false)));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let record = &by_points["record"];
    // Below the box's bottom edge, away from the box.
    assert_eq!((&record["offset_mm"], &record["text"], &record["decimals"]), (&json!(-10.0), &json!("centred"), &json!(2)), "the defaults");
    let corner = &record["kind"]["linear"]["a"];
    assert_eq!((corner["body"].as_str(), corner["edges"].as_array().map(Vec::len)), (Some("Box"), Some(3)), "a box corner: three edges");
    assert!(corner.get("point").is_none() && corner.to_string().contains('|'), "names, not the point: {corner}");
    // The same corners by two of their edges each.
    let bottom = edge_index(&s, [0.0, 0.0, 0.0], [80.0, 0.0, 0.0]);
    let (left, right) = (edge_index(&s, [0.0, 0.0, 0.0], [0.0, 0.0, 30.0]), edge_index(&s, [80.0, 0.0, 0.0], [80.0, 0.0, 30.0]));
    let edge = |index: usize| json!({"body": "Box", "index": index});
    let by_edges = add(&mut s, view, json!({"linear": {"a": {"edges": [edge(bottom), edge(left)]}, "b": {"edges": [edge(right), edge(bottom)]}}}));
    reads(&by_edges, 80.0, "80.00");
    // The top front edge's length, by a point on it and by its index, saves the same name.
    let top = edge_index(&s, [0.0, 0.0, 30.0], [80.0, 0.0, 30.0]);
    let at = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let indexed = add(&mut s, view, json!({"length": {"edge": edge(top)}}));
    reads(&at, 80.0, "80.00");
    assert_eq!(at["record"]["kind"], indexed["record"]["kind"]);
    let square = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}, "decimals": 1}));
    reads(&square, 90.0, "90.0°");
    // Inspect reads each one back as add answered it.
    let id = by_points["dimension"].clone();
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": id})), by_points);
    // The view lists them, in id order.
    let mut added: Vec<u64> =
        [&by_points, &by_edges, &at, &indexed, &square].iter().filter_map(|r| r["dimension"].as_str().and_then(ids::decode)).collect();
    added.sort_unstable();
    let listed = run(&mut s, "drawing.view.inspect", json!({"view": ids::encode(view)}))["dimensions"].clone();
    assert_eq!(listed, json!(added.into_iter().map(ids::encode).collect::<Vec<_>>()));
}

/// A dimension added now carries no `extension_from_point` mark and saves none, so its extension
/// lines start past a visible edge in line with them (#32542); only an older drawing's are marked.
#[test]
fn a_dimension_added_now_is_drawn_the_new_way() {
    let (mut s, view) = front_view();
    add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let drawing = s.drawing(ADD).unwrap();
    assert!(!drawing.dimensions.is_empty() && drawing.dimensions.iter().all(|one| !one.extension_from_point));
    assert!(!drawing.to_json().unwrap().contains("extension_from_point"));
}

/// Placing reads the new dimension on the caller's drawing and takes it out again: `add` and
/// `from_model` both place on a drawing they keep using.
#[test]
fn placing_leaves_the_callers_dimensions_as_they_were() {
    let (mut s, view) = front_view();
    add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let mut record = Drawing::clone(s.drawing(ADD).unwrap());
    let ids = |d: &Drawing| d.dimensions.iter().map(|d| d.id).collect::<Vec<_>>();
    let before = ids(&record);
    let kind = record.dimensions[0].kind.clone();
    let new = NewDimension {
        view,
        kind,
        offset_mm: None,
        text: None,
        decimals: None,
        override_text: None,
        text_height: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        tolerance: None,
        role: None,
        tolerance_from: None,
        choose_diameter: false,
        fit_sheet: false,
        clear_face_ends: false,
    };
    let (dimension, read) = placed(&mut s, &mut record, ADD, new).unwrap().unwrap_or_else(|e| panic!("{}", e.error()));
    assert!(!before.contains(&dimension.id) && read.is_some_and(|r| r.status == Status::Ok));
    assert_eq!(ids(&record), before);
}

/// An undone add takes the dimension out, and a redo puts it back.
#[test]
fn an_added_dimension_is_one_undo_step() {
    let (mut s, view) = front_view();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let p = json!({"view": ids::encode(view), "kind": {"length": {"edge": [40, 0, 30]}}, "offset_mm": -12.5, "text": {"at": [0, 40]}});
    let added = run(&mut s, ADD, p);
    let after = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!((added["record"]["offset_mm"].clone(), added["record"]["text"].clone()), (json!(-12.5), json!({"at": [0.0, 40.0]})));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after);
}

/// What a dry run of add with `p` answers, with its `dry_run: true` taken off.
fn previewed(s: &mut Session, p: &Value) -> Value {
    let mut dry = p.clone();
    dry["dry_run"] = json!(true);
    let mut reply = run(s, ADD, dry);
    assert_eq!(reply.as_object_mut().and_then(|o| o.remove("dry_run")), Some(json!(true)), "{reply}");
    reply
}

/// What add says refusing `p`, which a dry run of it says too.
fn refused_alike(s: &mut Session, p: &Value) -> String {
    let mut dry = p.clone();
    dry["dry_run"] = json!(true);
    let e = refused(s, dry);
    assert_eq!(e, refused(s, p.clone()), "{p}");
    e
}

/// A dry run of add answers what the add made next answers, where it would sit on its sheet included,
/// and changes nothing: not the design, the drawing, its undo steps, whether it needs saving or the
/// values read. An explicit `false` is an add.
#[test]
fn a_dry_run_answers_what_add_would_add_and_changes_nothing() {
    let (mut s, view) = front_view();
    let v = ids::encode(view);
    let kinds = [
        json!({"length": {"edge": [40, 0, 0]}}),
        json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0], "direction": "horizontal"}}),
        json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}),
        json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}),
    ];
    let mut answers = Vec::new();
    for kind in kinds {
        let p = json!({"view": v, "kind": kind});
        let (doc, steps, dirty, values) = (s.doc.clone(), s.undo.len(), s.is_dirty(), s.dimension_values.clone());
        let before = s.drawing("test").unwrap().to_json().unwrap();
        let dry = previewed(&mut s, &p);
        assert!(dry.get("layout").is_some(), "{kind}: a dry run says where its dimension would sit: {dry}");
        assert!(Arc::ptr_eq(&s.doc, &doc), "{kind}: the same design");
        assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len(), s.is_dirty()), (before, steps, dirty), "{kind}");
        assert_eq!(s.dimension_values, values, "{kind}: no last good value kept");
        let added = run(&mut s, ADD, p);
        assert_eq!(s.undo.len(), steps + 1, "{kind}");
        assert!(added.get("dry_run").is_none(), "{added}");
        assert_eq!(dry, added);
        answers.push(dry);
    }
    // The bottom edge's length, below it; the bottom corners 80 apart; the top edge square to the
    // left one; and the chain from the bottom left corner to the top right one, 80 across and 30 up.
    reads(&answers[0], 80.0, "80.00");
    assert_eq!(answers[0]["record"]["offset_mm"], json!(-10.0), "below the bottom edge");
    reads(&answers[1], 80.0, "80.00");
    reads(&answers[2], 90.0, "90.00°");
    let chain = &answers[3];
    assert_eq!((chain["status"].as_str(), chain["members"].as_array().map(Vec::len)), (Some("ok"), Some(2)), "{chain}");
    assert!((chain["value"].as_f64().unwrap() - (80f64 * 80.0 + 30.0 * 30.0).sqrt()).abs() < 1e-9, "{chain}");
    let steps = s.undo.len();
    let added = run(&mut s, ADD, json!({"view": v, "kind": {"length": {"edge": [40, 0, 30]}}, "dry_run": false}));
    assert_eq!(s.undo.len(), steps + 1, "an explicit false is an add");
    assert!(added.get("dry_run").is_none(), "{added}");
    let id = added["dimension"].as_str().and_then(ids::decode).unwrap();
    assert!(s.drawing("test").unwrap().dimension(id).is_some());
}

/// A dry run takes no id: after three of them, the next add's id is the one a copy of the session
/// made before them gives, and each dry run answered with it.
#[test]
fn a_dry_run_takes_no_id() {
    let (mut s, view) = front_view();
    let mut twin = s.scratch();
    let p = json!({"view": ids::encode(view), "kind": {"length": {"edge": [40, 0, 30]}}});
    let previews: Vec<Value> = (0..3).map(|_| previewed(&mut s, &p)["dimension"].clone()).collect();
    let added = run(&mut s, ADD, p.clone())["dimension"].clone();
    assert_eq!(run(&mut twin, ADD, p)["dimension"], added);
    assert_eq!(previews, vec![added; 3]);
}

/// A dry run on a hole's rim reads its diameter, as the add saves it by default (read before the
/// default is set, the rim is a radius), and on a fillet's quarter arc its radius: each the add's
/// answer.
#[test]
fn a_dry_run_of_a_holes_rim_reads_its_diameter() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 5, "body": "Box"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let fillet = json!({"body": "Box", "index": round_index(&s, [75.0, 0.0, 25.0], 5.0)});
    for (edge, value, text, diameter) in [(hole, 12.0, "⌀12.00", Some(json!(true))), (fillet, 5.0, "R5.00", None)] {
        let p = json!({"view": ids::encode(view), "kind": {"radial": {"edge": edge}}});
        let dry = previewed(&mut s, &p);
        reads(&dry, value, text);
        assert_eq!(dry["record"]["kind"]["radial"].get("diameter"), diameter.as_ref(), "{dry}");
        assert_eq!(dry, run(&mut s, ADD, p));
    }
}

/// A dry run is refused as the add is, in the same words, and changes nothing: no edge at the
/// point, a view the drawing hasn't got, a radial dimension on a straight edge, too many decimals,
/// a part the view's hide leaves out, and a `dry_run` that isn't true or false.
#[test]
fn a_dry_run_is_refused_as_add_is() {
    let state = |s: &Session| (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len(), s.ids.seed());
    let (mut s, view) = front_view();
    let v = ids::encode(view);
    let before = state(&s);
    let cases = [
        (json!({"view": v, "kind": {"length": {"edge": [40, 20, 15]}}}), "no edge at [40, 20, 15]"),
        (json!({"view": ids::encode(99), "kind": {"length": {"edge": [40, 0, 30]}}}), "the drawing has no view"),
        (json!({"view": v, "kind": {"radial": {"edge": [40, 0, 30]}}}), "isn't a circle or an arc"),
        (json!({"view": v, "kind": {"length": {"edge": [40, 0, 30]}}, "decimals": 7}), "at most 6 decimals"),
    ];
    for (p, why) in cases {
        let e = refused_alike(&mut s, &p);
        assert!(e.contains(why), "{p}: {e}");
    }
    let e = refused(&mut s, json!({"view": v, "kind": {"length": {"edge": [40, 0, 30]}}, "dry_run": "yes"}));
    assert!(e.contains("dry_run"), "{e}");
    assert_eq!(state(&s), before);
    // A corner on a part the view's hide leaves out, as in
    // `a_dimension_is_refused_on_a_part_its_view_leaves_out`.
    let mut s = Session::default();
    let block = run(&mut s, "component.create", json!({"name": "Block"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 10, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "Base"}));
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [[block]]}}));
    let before = state(&s);
    let linear = json!({"view": v, "kind": {"linear": {"a": [100, 0, 0], "b": {"point": [20, 0, 0], "path": [block]}}}});
    let e = refused_alike(&mut s, &linear);
    assert!(e.contains(&format!("view {v} doesn't draw that part: its hide leaves out occurrence path [{block}]")), "{e}");
    assert_eq!(state(&s), before);
}

/// The offset `add` saved for a dimension of `kind` on `view`, with `more` params.
fn offset_of(s: &mut Session, view: u64, kind: Value, more: Value) -> f64 {
    let mut p = json!({"view": ids::encode(view), "kind": kind});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    run(s, ADD, p)["record"]["offset_mm"].as_f64().unwrap()
}

/// A new linear, length or chain dimension sits on the side of its line away from the box: below
/// the bottom edge, above the top one, left of the left one and right of the right one. Radial and
/// angle dimensions keep +10.
#[test]
fn a_new_dimension_sits_away_from_what_it_measures() {
    let (mut s, view) = front_view();
    let mut offset = |kind: Value| offset_of(&mut s, view, kind, json!({}));
    assert_eq!(offset(json!({"length": {"edge": [40, 0, 0]}})), -10.0, "below the bottom edge");
    assert_eq!(offset(json!({"length": {"edge": [40, 0, 30]}})), 10.0, "above the top edge");
    assert_eq!(offset(json!({"length": {"edge": [0, 0, 15]}})), 10.0, "left of the left edge");
    assert_eq!(offset(json!({"length": {"edge": [80, 0, 15]}})), -10.0, "right of the right edge");
    assert_eq!(offset(json!({"linear": {"a": [80, 0, 0], "b": [80, 0, 30], "direction": "vertical"}})), -10.0, "the right corners");
    assert_eq!(offset(json!({"angle": {"a": [40, 0, 0], "b": [0, 0, 15]}})), 10.0, "an angle keeps +10");
}

/// An L-shape's view isn't centred on its outline's middle, so the material decides: right of the
/// step's upright edge (on the middle's own upright line) and above its flat one. A line with
/// material on both sides goes away from the middle of the view's box.
#[test]
fn an_l_shapes_inner_edges_take_the_open_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 30, "corner": [0, 0, 30], "operation": "join", "targets": ["Box"]}));
    let (mut s, view) = drawn_from_the_front(s);
    let mut offset = |kind: Value| offset_of(&mut s, view, kind, json!({}));
    assert_eq!(offset(json!({"length": {"edge": [40, 0, 45]}})), -10.0, "right of the upright inner edge");
    assert_eq!(offset(json!({"length": {"edge": [60, 0, 30]}})), 10.0, "above the flat inner edge");
    let across = json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 30], "direction": "horizontal"}});
    assert_eq!(offset(across), -10.0, "inside the part, away from the box's middle (40, 30)");
    let bottom = json!({"chain": {"points": [[0, 0, 0], [40, 0, 30], [80, 0, 0]], "direction": "horizontal"}});
    assert_eq!(offset(bottom), -10.0, "a chain by its first and last points: below the bottom");
}

/// A slot's floor and walls have their material on the side the middle of the view's box would
/// send them, so only the material puts them in the open: above the floor, into the slot from
/// each wall.
#[test]
fn a_slots_floor_and_walls_take_the_open_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 40, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 50, "height": 35, "corner": [20, -5, 10], "operation": "cut", "targets": ["Block"]}));
    let (mut s, view) = drawn_from_the_front(s);
    let mut offset = |kind: Value| offset_of(&mut s, view, kind, json!({}));
    assert_eq!(offset(json!({"length": {"edge": [30, 0, 10]}})), 10.0, "above the floor, below the box's middle (30, 20)");
    assert_eq!(offset(json!({"length": {"edge": [20, 0, 25]}})), -10.0, "right of the left wall");
    assert_eq!(offset(json!({"length": {"edge": [40, 0, 25]}})), 10.0, "left of the right wall");
}

/// A line through the middle of the view's box with material on both sides (a symmetric pair of
/// corners) takes the fixed rule: above.
#[test]
fn a_line_through_the_views_middle_goes_above() {
    let (mut s, view) = front_view();
    let corners = json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 30], "direction": "horizontal"}});
    assert_eq!(offset_of(&mut s, view, corners, json!({})), 10.0);
}

/// An offset given keeps its sign, wherever the material is.
#[test]
fn an_offset_given_keeps_its_sign() {
    let (mut s, view) = front_view();
    assert_eq!(offset_of(&mut s, view, json!({"length": {"edge": [40, 0, 0]}}), json!({"offset_mm": 10})), 10.0, "into the box");
    assert_eq!(offset_of(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}), json!({"offset_mm": -5})), -5.0, "into the box");
}

/// At the upper-right sheet edge the unbroken 80 mm span extends 20 mm past the drawing space.
/// The 20..60 mm break with a 5 mm gap removes 35 mm, so the shortened span fits horizontally.
/// Only its inward (negative) offset fits vertically; the fit check must use those same anchors.
#[test]
fn a_broken_views_default_dimension_fits_using_its_shortened_paper_span() {
    let (mut s, view) = front_view();
    let record = &s.drawing("test").unwrap().sheets[0];
    let paper = record.sheet.size_mm().unwrap();
    let space = record.drawing_space().unwrap();
    let view = ids::encode(view);
    run(&mut s, "drawing.view.edit", json!({"view":view,"set":{"place":{"at":[space.max.x-20.0,paper.y-15.0-11.0]}}}));
    run(&mut s, "drawing.view.break", json!({"view":view,"angle_rad":-std::f64::consts::FRAC_PI_2,"breaks":[{"start":20,"end":60,"gap_mm":5}]}));
    let kind = json!({"linear":{"a":[0,0,30],"b":[80,0,30],"direction":"horizontal"}});
    let automatic = run(&mut s, ADD, json!({"view":view,"kind":kind}));
    let manual = run(&mut s, ADD, json!({"view":view,"kind":kind,"offset_mm":10.0}));
    reads(&automatic, 80.0, "80.00");
    assert_eq!(automatic["record"]["offset_mm"], json!(-10.0));
    assert_eq!(manual["record"]["offset_mm"], json!(10.0));
    let sheet = sheet_now(&s);
    let bounds = drawn_box(&sheet, &automatic);
    assert!(space.contains(bounds.min) && space.contains(bounds.max), "the default dimension {bounds:?} leaves {space:?}");
    assert!(drawn_box(&sheet, &manual).max.y > paper.y);
}

/// A copied view's dimensions are copies with ids of their own, measuring the same, and one undo
/// step takes the copy and them out.
#[test]
fn a_copied_view_takes_copies_of_its_dimensions() {
    let (mut s, view) = front_view();
    let original = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"length": {"edge": [40, 0, 30]}}, "text": {"at": [0, 25]}}));
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let reply = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": ids::encode(view), "sheet": "Sheet 1", "position_mm": [100, 100]}));
    let copy = reply["view"].clone();
    let listed = run(&mut s, "drawing.view.inspect", json!({"view": copy}))["dimensions"].clone();
    let [copied] = listed.as_array().map(Vec::as_slice).unwrap_or_default() else { panic!("one copied dimension: {listed}") };
    assert_ne!(copied, &original["dimension"]);
    let read = run(&mut s, INSPECT, json!({"dimension": copied}));
    reads(&read, 80.0, "80.00");
    assert_eq!(read["view"], copy);
    let (mine, theirs) = (&read["record"], &original["record"]);
    assert_eq!((&mine["kind"], &mine["text"], &mine["offset_mm"]), (&theirs["kind"], &theirs["text"], &theirs["offset_mm"]));
    // The original keeps its own.
    assert_eq!(run(&mut s, "drawing.view.inspect", json!({"view": ids::encode(view)}))["dimensions"], json!([original["dimension"]]));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// An edit changes only what it is given and names only what changed; the same values again
/// change nothing and add no undo step, and `null` shows the number again.
#[test]
fn an_edit_names_what_it_changed_and_the_same_again_changes_nothing() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let id = added["dimension"].clone();
    let steps = s.undo.len();
    let set = json!({"offset_mm": -15, "text": {"at": [5, 30]}, "decimals": 1, "override_text": "SEE NOTE", "reading": "true"});
    assert_eq!(edit(&mut s, &id, set.clone())["changed"], json!(["offset_mm", "text", "decimals", "override_text", "reading"]));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let read = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!((read["status"].as_str(), read["text"].as_str()), (Some("overridden"), Some("SEE NOTE")), "{read}");
    assert_eq!(read["record"]["kind"]["length"]["edge"], added["record"]["kind"]["length"]["edge"], "what it measures stays");
    let bytes = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!(edit(&mut s, &id, set)["changed"], json!([]));
    assert_eq!((s.undo.len(), s.drawing("test").unwrap().to_json().unwrap()), (steps + 1, bytes), "nothing changed: no undo step");
    assert_eq!(edit(&mut s, &id, json!({"override_text": null}))["changed"], json!(["override_text"]));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 80.0, "80.0");
}

/// Each end of a dimension ends as its sheet's lines do until it is given a style of its own. An edit
/// changes only the end it names, `null` hands that end back to the sheet's, and an unknown name is
/// refused.
#[test]
fn each_end_of_a_dimension_ends_as_its_sheet_does_or_as_it_is_told() {
    let (mut s, view) = front_view();
    let ends = |r: &Value| [r["first_end"].as_str().unwrap().to_owned(), r["second_end"].as_str().unwrap().to_owned()];
    let plain = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    assert_eq!(ends(&plain), ["filled_arrow", "filled_arrow"], "{plain}");
    assert!(plain["record"].get("first_end").is_none() && plain["record"].get("second_end").is_none(), "not saved until chosen: {plain}");
    let dotted = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"length": {"edge": [40, 0, 30]}}, "first_end": "dot"}));
    assert_eq!(ends(&dotted), ["dot", "filled_arrow"], "{dotted}");
    assert_eq!(dotted["record"]["first_end"], "dot");
    assert!(dotted["record"].get("second_end").is_none(), "{dotted}");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "terminator": "oblique"}));
    let (plain_id, dotted_id) = (plain["dimension"].clone(), dotted["dimension"].clone());
    let inspected = |s: &mut Session, id: &Value| ends(&run(s, INSPECT, json!({"dimension": id})));
    assert_eq!(inspected(&mut s, &plain_id), ["oblique", "oblique"], "the sheet's");
    assert_eq!(inspected(&mut s, &dotted_id), ["dot", "oblique"], "its own first end, the sheet's second");
    let steps = s.undo.len();
    assert_eq!(edit(&mut s, &dotted_id, json!({"second_end": "none"}))["changed"], json!(["second_end"]));
    assert_eq!(edit(&mut s, &dotted_id, json!({"second_end": "none"}))["changed"], json!([]));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!(inspected(&mut s, &dotted_id), ["dot", "none"], "the end left out stays");
    assert_eq!(edit(&mut s, &dotted_id, json!({"first_end": null}))["changed"], json!(["first_end"]));
    assert_eq!(inspected(&mut s, &dotted_id), ["oblique", "none"], "back to the sheet's, alone");
    for key in ["first_end", "second_end"] {
        let mut p = json!({"view": ids::encode(view), "kind": {"length": {"edge": [40, 0, 30]}}});
        p[key] = json!("arrow");
        let why = refused(&mut s, p);
        assert!(why.contains(key) || why.contains("must be one of"), "{why}");
    }
}

/// The reply says which end each arrow is at, by the points as they were given: swapping them swaps
/// the ends and leaves the arrows where they were.
#[test]
fn a_dimensions_first_end_is_at_the_point_given_first() {
    let (mut s, view) = front_view();
    let mut first_tip = |a: [i32; 3], b: [i32; 3]| {
        let r = add(&mut s, view, json!({"linear": {"a": a, "b": b, "direction": "horizontal"}}));
        let arrows = r["layout"]["arrows"].as_array().unwrap_or_else(|| panic!("{r}")).clone();
        assert_eq!(arrows.len(), 2, "{r}");
        let at = |end: &str| arrows.iter().find(|one| one["end"] == end).unwrap_or_else(|| panic!("{r}"))["tip"][0].as_f64().unwrap();
        (at("first"), at("second"))
    };
    let (first, second) = first_tip([0, 0, 0], [80, 0, 0]);
    assert!(first < second, "{first} {second}");
    assert_eq!(first_tip([80, 0, 0], [0, 0, 0]), (second, first));
}

/// A radial dimension on a hole through the box is a diameter by default (its rim is two halves,
/// each half a turn), and on a fillet's quarter arc a radius; as asked, the hole reads its radius,
/// and an edit turns one into the other and back. It takes no direction, reading or side.
#[test]
fn a_radial_dimension_reads_a_hole_and_an_edit_makes_it_a_diameter() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 5, "body": "Box"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let across = add(&mut s, view, json!({"radial": {"edge": hole}}));
    reads(&across, 12.0, "⌀12.00");
    assert_eq!(across["record"]["kind"]["radial"]["diameter"], json!(true), "{across}");
    let fillet = json!({"body": "Box", "index": round_index(&s, [75.0, 0.0, 25.0], 5.0)});
    let arc = add(&mut s, view, json!({"radial": {"edge": fillet}}));
    reads(&arc, 5.0, "R5.00");
    assert_eq!(arc["record"]["kind"]["radial"].get("diameter"), None, "{arc}");
    reads(&add(&mut s, view, json!({"radial": {"edge": fillet, "diameter": true}})), 10.0, "⌀10.00");
    let radius = add(&mut s, view, json!({"radial": {"edge": hole, "diameter": false}}));
    reads(&radius, 6.0, "R6.00");
    let id = radius["dimension"].clone();
    assert_eq!(edit(&mut s, &id, json!({"diameter": true}))["changed"], json!(["diameter"]));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 12.0, "⌀12.00");
    assert_eq!(edit(&mut s, &id, json!({"diameter": false}))["changed"], json!(["diameter"]));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 6.0, "R6.00");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for set in [json!({"direction": "horizontal"}), json!({"reading": "true"}), json!({"other_side": true})] {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains("a radial dimension has only `diameter`"), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A hole's diameter shown as a linear dimension: added so, it is a diameter without asking; an
/// edit turns a leader into a horizontal one and back, one undo step each, and it reads the same
/// number. Only a diameter is shown so, never `aligned`, and no other kind takes `linear`.
#[test]
fn a_hole_diameter_is_shown_as_a_linear_dimension_and_back() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let upright = add(&mut s, view, json!({"radial": {"edge": hole, "linear": "vertical"}}));
    reads(&upright, 12.0, "⌀12.00");
    let kind = &upright["record"]["kind"]["radial"];
    assert_eq!((&kind["diameter"], &kind["linear"]), (&json!(true), &json!("vertical")), "{upright}");

    let id = add(&mut s, view, json!({"radial": {"edge": hole}}))["dimension"].clone();
    let steps = s.undo.len();
    assert_eq!(edit(&mut s, &id, json!({"linear": "horizontal"}))["changed"], json!(["offset_mm", "linear"]));
    let inspected = run(&mut s, INSPECT, json!({"dimension": id}));
    reads(&inspected, 12.0, "⌀12.00");
    assert_eq!(inspected["record"]["kind"]["radial"]["linear"], json!("horizontal"), "{inspected}");
    assert_eq!(edit(&mut s, &id, json!({"linear": null}))["changed"], json!(["offset_mm", "linear"]));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": id}))["record"]["kind"]["radial"].get("linear"), None);
    assert_eq!(s.undo.len(), steps + 2, "one undo step each");

    let radius = add(&mut s, view, json!({"radial": {"edge": hole, "diameter": false}}))["dimension"].clone();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for (id, set, why) in [
        (&id, json!({"linear": "aligned"}), "a circle has no segment to align with"),
        (&radius, json!({"linear": "horizontal"}), "a radius is never shown as a linear dimension"),
        (&length, json!({"linear": "horizontal"}), "`linear` is a radial diameter's"),
    ] {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A linear diameter's line lies outside its circle, however large: one added so is 10 mm past the
/// rim, a leader turned into one keeps how far past the rim it was, and turned back it is as it was.
/// An offset given with the change is kept as given, and text placed on the sheet stays where it is.
#[test]
fn a_linear_diameters_line_lies_outside_a_large_hole() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 13, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 13.0)});
    let offset = |s: &mut Session, id: &Value| run(s, INSPECT, json!({"dimension": id}))["record"]["offset_mm"].as_f64().unwrap();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;

    let added = add(&mut s, view, json!({"radial": {"edge": hole, "linear": "horizontal"}}))["dimension"].clone();
    assert!(near(offset(&mut s, &added).abs(), 23.0), "added 10 mm past the rim: {}", offset(&mut s, &added));

    let id = add(&mut s, view, json!({"radial": {"edge": hole}}))["dimension"].clone();
    edit(&mut s, &id, json!({"offset_mm": 4}));
    edit(&mut s, &id, json!({"linear": "vertical"}));
    assert!(near(offset(&mut s, &id), 17.0), "as far past the rim as the leader was: {}", offset(&mut s, &id));
    edit(&mut s, &id, json!({"linear": "horizontal"}));
    assert!(near(offset(&mut s, &id), 17.0), "another way moves nothing: {}", offset(&mut s, &id));
    edit(&mut s, &id, json!({"linear": null}));
    assert!(near(offset(&mut s, &id), 4.0), "back as it was: {}", offset(&mut s, &id));
    edit(&mut s, &id, json!({"linear": "horizontal", "offset_mm": 5}));
    assert!(near(offset(&mut s, &id), 5.0), "a given offset is kept: {}", offset(&mut s, &id));

    let placed = add(&mut s, view, json!({"radial": {"edge": hole}}))["dimension"].clone();
    edit(&mut s, &placed, json!({"text": {"at": [6, 40]}}));
    edit(&mut s, &placed, json!({"linear": "horizontal"}));
    let text = run(&mut s, INSPECT, json!({"dimension": placed}))["record"]["text"]["at"].clone();
    assert!(near(text[0].as_f64().unwrap(), 6.0) && near(text[1].as_f64().unwrap(), 40.0), "placed text stays: {text}");
    assert!(offset(&mut s, &placed) > 30.0, "its line runs under the text: {}", offset(&mut s, &placed));

    // On a view turned on its sheet too: the text's place is on the view's own axes, which turn with it.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"rotation": 90}}));
    for linear in [json!(null), json!("horizontal"), json!("vertical")] {
        edit(&mut s, &placed, json!({"linear": linear}));
        let text = run(&mut s, INSPECT, json!({"dimension": placed}))["record"]["text"]["at"].clone();
        let stays = near(text[0].as_f64().unwrap(), 6.0) && near(text[1].as_f64().unwrap(), 40.0);
        assert!(stays, "placed text stays on a turned view, {linear}: {text}");
    }
}

/// A dimension's text direction: a new one follows its drawing (none of its own); an edit sets it
/// level or aligned and clears it with `null`, one undo step each; a direction it doesn't know is
/// refused and changes nothing.
#[test]
fn an_edit_sets_a_dimensions_own_text_direction_and_clears_it() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    assert_eq!(added["record"].get("text_direction"), None, "{added}");
    let id = added["dimension"].clone();
    let steps = s.undo.len();
    let own = |s: &mut Session| run(s, INSPECT, json!({"dimension": id}))["record"].get("text_direction").cloned();
    assert_eq!(edit(&mut s, &id, json!({"text_direction": "unidirectional"}))["changed"], json!(["text_direction"]));
    assert_eq!(own(&mut s), Some(json!("unidirectional")));
    assert_eq!(edit(&mut s, &id, json!({"text_direction": "aligned"}))["changed"], json!(["text_direction"]));
    assert_eq!(own(&mut s), Some(json!("aligned")));
    assert_eq!(edit(&mut s, &id, json!({"text_direction": null}))["changed"], json!(["text_direction"]));
    assert_eq!(own(&mut s), None);
    assert_eq!(s.undo.len(), steps + 3, "one undo step each");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert!(s.execute(EDIT, &json!({"dimension": id, "set": {"text_direction": "sideways"}})).is_err());
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A radial dimension on the circle where a countersink meets its bore reads the bore's diameter
/// from above (#22308), as the bore's rim on the bottom face does: the kernel holds that edge as a
/// spline, one closed edge since its bore starts on the cone's seam (#14424), and picked by its
/// index it reads as the bore's circle. The issue's point on it reads its diameter by default.
#[test]
fn a_radial_dimension_reads_where_a_countersink_meets_its_bore() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Box"}));
    let hole = json!({"position": [15, 20, 10], "diameter": 4.5, "type": "countersink", "cs_diameter": 9, "cs_angle": 90});
    run(&mut s, "solid.hole", hole);
    let (mut s, view) = drawn_from(s, NamedView::Top);
    // The countersink's 90° cone meets the 2.25 mm bore 2.25 mm below the 4.5 mm rim.
    // The one piece, by its name: the edge between the bore's side and the countersink's.
    let pieces: Vec<usize> = {
        let state = s.model.state();
        let names = solidcraft_doc::naming::edge_names(state.body("Box").unwrap());
        names.iter().enumerate().filter(|(_, name)| name.starts_with("F2:bore:side:0|F2:csink:side:0")).map(|(i, _)| i).collect()
    };
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    let mut named = BTreeSet::new();
    for index in pieces {
        let across = add(&mut s, view, json!({"radial": {"edge": {"body": "Box", "index": index}, "diameter": true}}));
        reads(&across, 4.5, "⌀4.50");
        named.insert(across["record"]["kind"]["radial"]["edge"]["name"].as_str().unwrap().to_string());
    }
    assert_eq!(named.len(), 1, "{named:?}");
    for at in [[17.25, 20.0, 7.75], [17.25, 20.0, 0.0]] {
        let across = add(&mut s, view, json!({"radial": {"edge": at}}));
        reads(&across, 4.5, "⌀4.50");
        assert_eq!(across["record"]["kind"]["radial"]["diameter"], json!(true), "{at:?}: {across}");
    }
}

/// A point on a curved edge names it wherever it falls between the edge's chords, a little way off it
/// names nothing, and a point on a straight edge is that edge however near a curved one is.
#[test]
fn a_point_on_a_curved_edge_finds_it_between_its_chords() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 5, "body": "Box"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let rim = |radius: f64, degrees: f64| {
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        json!([40.0 + radius * cos, 0.0, 15.0 + radius * sin])
    };
    // The hole's rim is one closed edge, and every point on it names that edge.
    let mut named = BTreeSet::new();
    for step in 0..55 {
        let at = add(&mut s, view, json!({"radial": {"edge": rim(6.0, 3.3 + 6.5 * f64::from(step))}}));
        reads(&at, 12.0, "⌀12.00");
        named.insert(at["record"]["kind"]["radial"]["edge"]["name"].as_str().unwrap().to_string());
    }
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(refused(&mut s, json!({"view": ids::encode(view), "kind": {"radial": {"edge": rim(7.0, 20.0)}}})).contains("no edge"));
    let (sin, cos) = 45f64.to_radians().det_sin_cos();
    reads(&add(&mut s, view, json!({"radial": {"edge": [75.0 + 5.0 * cos, 0.0, 25.0 + 5.0 * sin]}})), 5.0, "R5.00");
    reads(&add(&mut s, view, json!({"length": {"edge": [74.99, 0, 30]}})), 75.0, "75.00");
}

/// A point on a hole's rim names that rim however thin the plate is (#42580). The plate is
/// 400 × 400 × 0.3 with a Ø12 hole through its middle: its rims are circles of radius 6 about
/// (200, 200), one at z = 0.3 and one at z = 0, so a point on one is 0.3 from the other. That is
/// less than the chord tolerance the plate is drawn to, a thousandth of its 565.7 diagonal, and it
/// names the rim it lies on wherever it falls on it. The middle of a 10° chord of a rim is on
/// neither: 6 (1 - cos 5°) = 0.023 off its own and 0.3 from the other, both within that tolerance,
/// so it is refused.
#[test]
fn a_point_on_a_thin_plates_hole_names_the_rim_it_lies_on() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 400, "width": 400, "height": 0.3, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 2, "base": [200, 200, -1], "axis": "Z", "operation": "cut", "targets": ["Box"]}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let mut rims = BTreeSet::new();
    for z in [0.3, 0.0] {
        let by_index = json!({"radial": {"edge": {"body": "Box", "index": round_index(&s, [200.0, 200.0, z], 6.0)}}});
        let rim = add(&mut s, view, by_index)["record"]["kind"]["radial"]["edge"]["name"].clone();
        for step in 0..12 {
            let (sin, cos) = (3.3 + 30.0 * f64::from(step)).to_radians().det_sin_cos();
            let at = json!([200.0 + 6.0 * cos, 200.0 + 6.0 * sin, z]);
            let across = add(&mut s, view, json!({"radial": {"edge": at}}));
            reads(&across, 12.0, "⌀12.00");
            assert_eq!(across["record"]["kind"]["radial"]["edge"]["name"], rim, "{at}");
        }
        let middle = 200.0 + 6.0 * 5f64.to_radians().det_cos();
        let e = refused(&mut s, json!({"view": ids::encode(view), "kind": {"radial": {"edge": [middle, 200.0, z]}}}));
        assert!(e.contains("is on 2 edges") && e.contains("its body and index"), "{e}");
        rims.insert(rim.as_str().unwrap().to_string());
    }
    assert_eq!(rims.len(), 2, "{rims:?}");
}

/// A point near the rim of a hole with a pin in it never names the other part's rim (#42580): a
/// Ø40.2 hole through the middle of a 200 × 200 × 20 block and a Ø40 pin as high as the block, so
/// their rims lie 0.1 apart on the top face. A point on either rim names that one. The middle of a
/// 32nd of the hole's rim drawn straight is 20.1 cos 5.625° = 20.003 from the axis: 0.097 off the
/// hole's rim and 0.003 off the pin's, each within the tolerance its body is drawn to. It is on
/// neither, and the nearer is the wrong one, so it is refused.
#[test]
fn a_point_between_a_pin_and_its_hole_never_names_the_wrong_part() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 200, "height": 20, "body_name": "Block"}));
    let hole = json!({"radius": 20.1, "height": 22, "base": [100, 100, -1], "axis": "Z", "operation": "cut", "targets": ["Block"]});
    run(&mut s, "solid.cylinder", hole);
    let pin = json!({"radius": 20, "height": 20, "base": [100, 100, 0], "axis": "Z", "operation": "new", "body_name": "Pin"});
    run(&mut s, "solid.cylinder", pin);
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let at = |radius: f64, turn: f64| {
        let (sin, cos) = turn.to_radians().det_sin_cos();
        json!([100.0 + radius * cos, 100.0 + radius * sin, 20.0])
    };
    let middle = 20.1 * 5.625f64.to_radians().det_cos();
    for piece in 0..32 {
        let turn = 11.25 * f64::from(piece) + 5.625;
        for (radius, body, across, text) in [(20.1, "Block", 40.2, "⌀40.20"), (20.0, "Pin", 40.0, "⌀40.00")] {
            let rim = add(&mut s, view, json!({"radial": {"edge": at(radius, turn)}}));
            reads(&rim, across, text);
            assert_eq!(rim["record"]["kind"]["radial"]["edge"]["body"].as_str(), Some(body), "piece {piece}");
        }
        let e = refused(&mut s, json!({"view": ids::encode(view), "kind": {"radial": {"edge": at(middle, turn)}}}));
        assert!(e.contains("is on 2 edges") && e.contains("its body and index"), "piece {piece}: {e}");
    }
}

/// A round edge the view sees edge-on is drawn as a line, and its length is that line's (#19950):
/// a Ø10 boss's end circle on the box's right side spans 10 up the sheet; a half Ø10 rod along the
/// box's top shows its end half circle 5 high, its top between its two ends; and a 4 mm fillet's
/// quarter arc on the front top edge shows 4 high. Each is read from the circle the edge lies on,
/// not from its mesh. A hole's rim the view sees round is no line, and stays refused.
#[test]
fn a_round_edge_seen_edge_on_reads_the_length_of_its_line() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [80, 20, 15], "axis": "X", "operation": "join", "targets": ["Box"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 80, "base": [0, 20, 30], "axis": "X", "operation": "join", "targets": ["Box"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 30]], "radius": 4, "body": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 42, "base": [20, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let (sin, cos) = 45f64.to_radians().det_sin_cos();
    let boss_end = json!({"body": "Box", "index": round_index(&s, [100.0, 20.0, 15.0], 5.0)});
    reads(&add(&mut s, view, json!({"length": {"edge": boss_end}})), 10.0, "10.00");
    reads(&add(&mut s, view, json!({"length": {"edge": boss_end, "direction": "vertical"}})), 10.0, "10.00");
    reads(&add(&mut s, view, json!({"length": {"edge": [100.0, 20.0 - 5.0 * cos, 15.0 + 5.0 * sin]}})), 10.0, "10.00");
    reads(&add(&mut s, view, json!({"length": {"edge": [0.0, 20.0 + 5.0 * cos, 30.0 + 5.0 * sin]}})), 5.0, "5.00");
    reads(&add(&mut s, view, json!({"length": {"edge": [80.0, 4.0 - 4.0 * cos, 26.0 + 4.0 * sin]}})), 4.0, "4.00");
    let rim = json!({"view": ids::encode(view), "kind": {"length": {"edge": [20.0 + 3.0 * cos, 0.0, 15.0 + 3.0 * sin]}}});
    let e = refused(&mut s, rim);
    assert!(e.contains("isn't straight"), "{e}");
}

/// A round edge seen edge-on works as a line in two-pick dimensions too (#25581): an angle against
/// a perpendicular or slanted straight edge, or against another edge-on round edge, reads its
/// exact angle (not foreshortened) and survives the rim being split into pieces on one circle; two
/// parallel edges are refused as parallel rather than "isn't straight"; and a face-on circle stays
/// refused as not straight.
#[test]
fn a_round_edge_seen_edge_on_measures_angles_and_linear_distances() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 6, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 12, "height": 12, "base": [40, 25, 6], "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 2.5, "height": 10, "base": [80, 25, 3], "axis": "X", "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 25, 6]], "distance": 3, "body": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 1.5, "height": 52, "base": [15, -1, 3], "axis": "Y", "operation": "cut", "targets": ["Plate"]}));
    let (mut s, view) = drawn_from(s, NamedView::Front);

    let top_rim = json!([40, 13, 18]);
    let side_rim = json!([90, 22.5, 3]);
    let plate_bottom = json!([40, 0, 0]);
    let plate_left = json!([0, 0, 1.5]);
    let chamfer = json!([1.5, 0, 4.5]);

    // Angle between edge-on boss top rim and vertical plate edge, chamfer edge, and side boss rim.
    let perp = add(&mut s, view, json!({"angle": {"a": plate_left, "b": top_rim}}));
    reads(&perp, 90.0, "90.00°");
    assert_eq!(perp["foreshortened"], json!(false), "{perp}");

    let slant = add(&mut s, view, json!({"angle": {"a": chamfer, "b": top_rim}}));
    reads(&slant, 45.0, "45.00°");
    assert_eq!(slant["foreshortened"], json!(false), "{slant}");

    let obtuse = add(&mut s, view, json!({"angle": {"a": chamfer, "b": top_rim, "other_side": true}}));
    reads(&obtuse, 135.0, "135.00°");

    let two_rims = add(&mut s, view, json!({"angle": {"a": top_rim, "b": side_rim}}));
    reads(&two_rims, 90.0, "90.00°");
    assert_eq!(two_rims["foreshortened"], json!(false), "{two_rims}");

    // Parallel edge-on rim + plate bottom edge is refused as parallel, not "isn't straight".
    let par = refused(&mut s, json!({"view": ids::encode(view), "kind": {"angle": {"a": plate_bottom, "b": top_rim}}}));
    assert!(par.contains("parallel"), "{par}");

    // Face-on hole rim is still not a line and stays refused as "isn't straight".
    let (sin, cos) = 45f64.to_radians().det_sin_cos();
    let face_on = json!([15.0 + 1.5 * cos, 0.0, 3.0 + 1.5 * sin]);
    let err = refused(&mut s, json!({"view": ids::encode(view), "kind": {"angle": {"a": plate_bottom, "b": face_on}}}));
    assert!(err.contains("isn't straight"), "{err}");

    // Linear height from plate bottom corner to boss top rim centre reads 18.00.
    let height = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": {"centre": top_rim}, "direction": "vertical"}}));
    reads(&height, 18.0, "18.00");

    // Splitting the top rim into two arcs on one circle keeps both Angle and Linear measured.
    let drawing = s.drawing("test").unwrap().id;
    let slant_id = slant["dimension"].as_str().unwrap().to_string();
    let height_id = height["dimension"].as_str().unwrap().to_string();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 40, "height": 6, "corner": [38, 5, 14], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));

    let slant_after = run(&mut s, INSPECT, json!({"dimension": slant_id}));
    reads(&slant_after, 45.0, "45.00°");
    let height_after = run(&mut s, INSPECT, json!({"dimension": height_id}));
    reads(&height_after, 18.0, "18.00");
}

/// A linear dimension measures from the centre of a hole or an arc, each named by its edge: the
/// hole through the box about (40, 15) on the front, and the fillet's quarter arc about (75, 25).
/// A straight edge has no centre, and a centre's edge has no path of its own.
#[test]
fn a_linear_dimension_measures_from_a_holes_centre() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 5, "body": "Box"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let centre = |at: [f64; 3], radius: f64| json!({"centre": {"body": "Box", "index": round_index(&s, at, radius)}});
    let (hole, arc) = (centre([40.0, 0.0, 15.0], 6.0), centre([75.0, 0.0, 25.0], 5.0));
    let along = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": hole, "direction": "horizontal"}}));
    reads(&along, 40.0, "40.00");
    let saved = &along["record"]["kind"]["linear"]["b"];
    assert_eq!((saved["centre"].clone(), saved["edges"].as_array().map(Vec::len)), (json!(true), Some(1)), "{saved}");
    reads(&add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": hole, "direction": "vertical"}})), 15.0, "15.00");
    reads(&add(&mut s, view, json!({"linear": {"a": hole, "b": arc, "direction": "horizontal"}})), 35.0, "35.00");
    reads(&add(&mut s, view, json!({"linear": {"a": hole, "b": arc, "direction": "vertical"}})), 10.0, "10.00");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let v = ids::encode(view);
    let linear = |a: Value| json!({"view": v, "kind": {"linear": {"a": a, "b": [80, 0, 0]}}});
    let cases = [
        (linear(json!({"centre": [40, 0, 30]})), "isn't a circle or an arc: a centre is a circle's or an arc's"),
        (linear(json!({"centre": {"point": [40, 0, 30], "path": [1]}})), "{centre: a circle or an arc}"),
        (linear(json!({"centre": [40, 0, 30], "edges": [[40, 0, 30], [0, 0, 15]]})), "{centre: a circle or an arc}"),
        (linear(json!({"centre": [40, 20, 15]})), "no edge at [40, 20, 15]"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// The centre of an edge the view sees as a circle, though the model's curve is not one (where a
/// cross hole meets a cylinder): a Ø20 post 30 tall on the origin with a Ø6 hole through it along
/// Y at height 15. On the front view the hole's rim on the post's near side is drawn as a circle
/// of radius 3 about (0, 15), and `radial` reads its Ø6.00 (#25975 family). `{centre}` of it must
/// work too: its centre sits at height 15, so a linear dimension from the centre of the post's
/// foot circle (0, 0, 0) up to it, vertical, reads 15 - 0 = 15.00.
#[test]
fn a_centre_of_an_edge_round_in_the_view_though_not_in_the_model_is_measured_from() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [0, 0, 0], "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [0, -15, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let (mut s, view) = drawn_from(s, NamedView::Front);
    let rim = json!([3.0, -(91f64).sqrt(), 15.0]);
    reads(&add(&mut s, view, json!({"radial": {"edge": rim, "diameter": true}})), 6.0, "⌀6.00");
    let foot = json!({"centre": {"body": "Box", "index": round_index(&s, [0.0, 0.0, 0.0], 10.0)}});
    let up = add(&mut s, view, json!({"linear": {"a": foot, "b": {"centre": rim}, "direction": "vertical"}}));
    reads(&up, 15.0, "15.00");
}

/// The issue's other case (#35510): a post of radius 10 on the Z axis cut by a plane tilted 30°
/// about X (the plane z cos 30° - y sin 30° = 20). Its cut edge is an ellipse in the model, but
/// the top view, looking along the post's axis, draws it as the post's circle: Ø20.00, centred on
/// the axis at (0, 0) whatever the tilt. A `{centre}` from that edge to the centre of a pin of
/// radius 2 standing at (25, 7) reads the closed-form 25.00 across and 7.00 up the view.
#[test]
fn a_slanted_cuts_edge_seen_along_the_post_is_measured_from_the_posts_axis() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 0], "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 30, "center": [0, 0, 35], "body_name": "Cut", "operation": "new"}));
    run(&mut s, "solid.move", json!({"bodies": ["Cut"], "origin": [0, 0, 0], "axis": [1, 0, 0], "angle": "30 deg"}));
    run(&mut s, "solid.combine", json!({"operation": "cut", "target": "Box", "tools": ["Cut"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 40, "base": [25, 7, 0], "body_name": "Pin", "operation": "new"}));
    let (mut s, top) = drawn_from(s, NamedView::Top);
    // Where the cut edge crosses y = 0 (off the +X seam): z = 20 / cos 30°.
    let slant = json!([-10.0, 0.0, 20.0 / 30f64.to_radians().det_cos()]);
    reads(&add(&mut s, top, json!({"radial": {"edge": slant, "diameter": true}})), 20.0, "⌀20.00");
    let pin = json!({"centre": [23.0, 7.0, 40.0]});
    let across = add(&mut s, top, json!({"linear": {"a": {"centre": slant}, "b": pin, "direction": "horizontal"}}));
    reads_about(&across, 25.0);
    assert_eq!(across["text"].as_str(), Some("25.00"), "{across}");
    let up = add(&mut s, top, json!({"linear": {"a": {"centre": slant}, "b": pin, "direction": "vertical"}}));
    reads_about(&up, 7.0);
    assert_eq!(up["text"].as_str(), Some("7.00"), "{up}");
}

/// The same post and cross hole: the rim's centre as the front view reads it has no depth of its
/// own (it is where the kernel starts the edge, about y = -10 to -9.54), so a true (aligned) length
/// from the foot's centre (0, 0, 0) to it would read about 17.9 from an arbitrary depth. It is
/// refused as needing 3D points (#35510); on the top view the rim is no circle at all, and its
/// `{centre}` stays refused as before.
#[test]
fn a_centre_read_only_in_the_view_has_no_true_length_and_none_where_the_view_sees_no_circle() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [0, 0, 0], "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [0, -15, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let (mut s, view) = drawn_from(s, NamedView::Front);
    let rim = json!([3.0, -(91f64).sqrt(), 15.0]);
    let foot = json!({"centre": {"body": "Box", "index": round_index(&s, [0.0, 0.0, 0.0], 10.0)}});
    let aligned = json!({"view": ids::encode(view), "kind": {"linear": {"a": foot, "b": {"centre": rim}, "reading": "true"}}});
    match s.execute(ADD, &aligned) {
        Err(e) => assert!(e.to_string().contains("3D points"), "{e}"),
        Ok(reply) => assert_ne!(reply["status"].as_str(), Some("ok"), "an arbitrary depth was read as true: {reply}"),
    }
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [0, 0, 0], "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [0, -15, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let foot = json!({"centre": {"body": "Box", "index": round_index(&s, [0.0, 0.0, 0.0], 10.0)}});
    let (mut s, top) = drawn_from(s, NamedView::Top);
    let e = refused(&mut s, json!({"view": ids::encode(top), "kind": {"linear": {"a": foot, "b": {"centre": rim}}}}));
    assert!(e.contains("isn't a circle or an arc"), "{e}");
}

/// The same post and cross hole, measured up from the foot of a pin that is then deleted. The
/// rim's centre, a circle only in the view, is still found, so a repair of that slot is refused and
/// changes nothing. The lost slot takes the post's foot (0, 0, 0), and reads 15 - 0 = 15.00 again.
#[test]
fn a_centre_read_only_in_the_view_is_not_repaired_while_it_is_found() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [0, 0, 0], "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [0, -15, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 30, "base": [25, 0, 0], "body_name": "Pin", "operation": "new", "name": "Pin"}));
    let (mut s, view) = drawn_from(s, NamedView::Front);
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let rim = json!({"centre": [3.0, -(91f64).sqrt(), 15.0]});
    let up = add(&mut s, view, json!({"linear": {"a": {"centre": [23, 0, 0]}, "b": rim, "direction": "vertical"}}));
    reads(&up, 15.0, "15.00");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Pin"}));
    run(&mut s, "drawing.open", drawing);
    let id = up["dimension"].clone();
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": id}))["status"], "lost");
    let foot = json!({"corner": {"centre": {"body": "Box", "index": round_index(&s, [0.0, 0.0, 0.0], 10.0)}}});
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let kept = json!({"dimension": id, "slot": "b", "pick": foot});
    let e = s.execute(REPAIR, &kept).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {kept}"));
    assert!(e.contains("this reference still finds what it names"), "{e}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    reads(&run(&mut s, REPAIR, json!({"dimension": id, "slot": "a", "pick": foot})), 15.0, "15.00");
}

/// A chain from the box's bottom front corner through the centres of holes at 10, 30 and 60 along
/// it reads 10, 20 and 30, adding up to its overall 60 within 1e-9, and shows its members' numbers,
/// not one of its own. Its direction is its one setting. It keeps its rules: its points in order
/// along its line, 3 to 64 of them (counted before any is looked up), and no text instead.
#[test]
fn a_chain_reads_holes_at_10_30_and_60_as_10_20_and_30() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    for x in [10, 30, 60] {
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 42, "base": [x, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    }
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let hole = |x: f64| json!({"centre": {"body": "Box", "index": round_index(&s, [x, 0.0, 15.0], 3.0)}});
    let (h10, h30, h60) = (hole(10.0), hole(30.0), hole(60.0));
    let steps = s.undo.len();
    let chain = add(&mut s, view, json!({"chain": {"points": [[0, 0, 0], h10, h30, h60], "direction": "horizontal"}}));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!((chain["status"].as_str(), chain.get("text")), (Some("ok"), None), "{chain}");
    let members = |reply: &Value| {
        let listed = reply["members"].as_array().cloned().unwrap_or_default();
        listed.iter().map(|m| (m["value"].as_f64().unwrap_or(f64::NAN), m["text"].as_str().unwrap_or("").to_string())).collect::<Vec<_>>()
    };
    let read = members(&chain);
    assert_eq!(read.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>(), ["10.00", "20.00", "30.00"]);
    assert!(read.iter().zip([10.0, 20.0, 30.0]).all(|((value, _), part)| (value - part).abs() < 1e-9), "{read:?}");
    let overall = chain["value"].as_f64().unwrap();
    assert!((overall - 60.0).abs() < 1e-9 && (read.iter().map(|(value, _)| value).sum::<f64>() - overall).abs() < 1e-9, "{chain}");
    assert_eq!(chain["record"]["kind"]["chain"]["points"].as_array().map(Vec::len), Some(4));
    // A direction given against the chain's way reads the same.
    let id = chain["dimension"].clone();
    assert_eq!(edit(&mut s, &id, json!({"direction": {"along": [-1, 0]}}))["changed"], json!(["direction"]));
    assert_eq!(members(&run(&mut s, INSPECT, json!({"dimension": id}))), read);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for (set, why) in [
        (json!({"reading": "true"}), "a chain has only `direction`"),
        (json!({"other_side": true}), "a chain has only `direction`"),
        (json!({"diameter": true}), "`diameter` is a radial dimension's"),
        (json!({"override_text": "60"}), "a chain shows its members' numbers, never a text instead"),
    ] {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    let v = ids::encode(view);
    let chained = |points: Value| json!({"view": v, "kind": {"chain": {"points": points, "direction": "horizontal"}}});
    let nowhere = json!([1e6, 1e6, 1e6]);
    let cases = [
        (chained(json!([h10, h60, h30])), "a chain's points run one way along its line"),
        (chained(json!([h10, h60])), "a chain has 3 to 64 points"),
        (chained(Value::Array(vec![nowhere.clone(); 65])), "a chain has 3 to 64 points"),
        (chained(json!([h10, nowhere, h60])), "no corner at"),
        (json!({"view": v, "kind": {"chain": {"points": [h10, h30, h60], "reading": "true"}}}), "unknown field `reading`"),
        (json!({"view": v, "kind": {"chain": {"points": [h10, h30, h60]}}, "override_text": "60"}), "never a text instead"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A baseline set from the box's bottom front corner to the centres of holes at x = 10, 30 and 60
/// (z = 15), and a fourth at x = 30 (z = 5), read horizontally: 30, 10, 60 and 30 again, in target
/// order, its value the farthest, 60. Two targets at one distance are two members, not refused. It
/// shows its members' numbers, not one of its own, and keeps its rules: 2 to 64 targets (counted
/// before any is looked up), no text instead, and no target before its origin or in line with it.
#[test]
fn a_baseline_set_reads_each_hole_from_its_origin() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    for (x, z) in [(10, 15), (30, 15), (60, 15), (30, 5)] {
        let cut = json!({"radius": 3, "height": 42, "base": [x, -1, z], "axis": "Y", "operation": "cut", "targets": ["Box"]});
        run(&mut s, "solid.cylinder", cut);
    }
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let hole = |x: f64, z: f64| json!({"centre": {"body": "Box", "index": round_index(&s, [x, 0.0, z], 3.0)}});
    let (h10, h30, h60, low) = (hole(10.0, 15.0), hole(30.0, 15.0), hole(60.0, 15.0), hole(30.0, 5.0));
    let steps = s.undo.len();
    let set = add(&mut s, view, json!({"baseline": {"origin": [0, 0, 0], "targets": [h30, h10, h60, low], "direction": "horizontal"}}));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!((set["status"].as_str(), set.get("text")), (Some("ok"), None), "{set}");
    assert!((set["value"].as_f64().unwrap() - 60.0).abs() < 1e-9, "{set}");
    // From the bottom corner, below the box: away from its middle, as a chain's.
    assert_eq!(set["record"]["offset_mm"], json!(-10.0), "{set}");
    let members = |reply: &Value| {
        let listed = reply["members"].as_array().cloned().unwrap_or_default();
        listed.iter().map(|m| (m["value"].as_f64().unwrap_or(f64::NAN), m["text"].as_str().unwrap_or("").to_string())).collect::<Vec<_>>()
    };
    let read = members(&set);
    assert_eq!(read.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>(), ["30.00", "10.00", "60.00", "30.00"]);
    assert!(read.iter().zip([30.0, 10.0, 60.0, 30.0]).all(|((value, _), x)| (value - x).abs() < 1e-9), "{read:?}");
    let saved = &set["record"]["kind"]["baseline"];
    assert_eq!((saved["origin"].is_object(), saved["targets"].as_array().map(Vec::len)), (true, Some(4)), "{saved}");
    let id = set["dimension"].clone();
    assert_eq!(members(&run(&mut s, INSPECT, json!({"dimension": id}))), read);

    // Targets out and in: the same dimension, one undo step, the numbers as the list is now.
    let steps = s.undo.len();
    let changed = edit(&mut s, &id, json!({"targets": {"remove": [3, 0], "add": [h30]}}));
    assert_eq!((changed["changed"].clone(), changed["dimension"].clone()), (json!(["targets"]), id.clone()), "{changed}");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let texts = |s: &mut Session| members(&run(s, INSPECT, json!({"dimension": id}))).into_iter().map(|(_, t)| t).collect::<Vec<_>>();
    assert_eq!(texts(&mut s), ["10.00", "60.00", "30.00"]);
    assert_eq!(s.drawing("test").unwrap().dimensions.len(), 1, "one object");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let nowhere = json!([1e6, 1e6, 1e6]);
    for (set, why) in [
        (json!({"reading": "true"}), "a set has only `direction` and `targets`"),
        (json!({"other_side": true}), "a set has only `direction` and `targets`"),
        (json!({"diameter": true}), "`diameter` is a radial dimension's"),
        (json!({"override_text": "60"}), "a set shows each target's number, never a text instead"),
        (json!({"targets": {"remove": [1, 1]}}), "`targets.remove` names each target once"),
        (json!({"targets": {"remove": [3]}}), "`targets.remove` numbers this set's targets, 0 to 2"),
        (json!({"targets": {"remove": [0, 1]}}), "a baseline set has 2 to 64 targets"),
        (json!({"targets": {"add": [nowhere]}}), "no corner at"),
        (json!({"targets": {"add": Value::Array(vec![nowhere.clone(); 65])}}), "a baseline set has 2 to 64 targets"),
        // The box's top corner over the origin: no distance from it, horizontally.
        (json!({"targets": {"add": [[0, 0, 30]]}}), "a target in line with its origin has no distance to dimension"),
    ] {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    // `targets` is a set's alone.
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let p = json!({"dimension": length, "set": {"targets": {"add": [h10]}}});
    assert!(s.execute(EDIT, &p).err().is_some_and(|e| e.to_string().contains("`targets` is a set's")), "{p}");
    run(&mut s, "edit.undo", json!({}));

    let v = ids::encode(view);
    let based = |origin: &Value, targets: Value| json!({"baseline": {"origin": origin, "targets": targets, "direction": "horizontal"}});
    let corner = json!([0, 0, 0]);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let cases = [
        (based(&corner, json!([h10])), "a baseline set has 2 to 64 targets"),
        (based(&corner, Value::Array(vec![nowhere.clone(); 65])), "a baseline set has 2 to 64 targets"),
        (based(&corner, json!([h10, nowhere])), "no corner at"),
        (based(&h30, json!([h10, h60])), "a target lies before its origin along the line"),
        (based(&h30, json!([low, h60])), "a target in line with its origin has no distance to dimension"),
        (json!({"baseline": {"origin": corner, "targets": [h10, h30], "reading": "true"}}), "unknown field `reading`"),
    ];
    for (kind, why) in cases {
        let e = refused(&mut s, json!({"view": v, "kind": kind}));
        assert!(e.contains(why), "{kind}: {e}");
    }
    let e = refused(&mut s, json!({"view": v, "kind": based(&corner, json!([h10, h30])), "override_text": "60"}));
    assert!(e.contains("never a text instead"), "{e}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    // 64 targets are kept: the 65 above are refused by their count alone.
    let most = add(&mut s, view, based(&corner, Value::Array(vec![h10.clone(); 64])));
    assert_eq!(members(&most).len(), 64, "{most}");
}

/// An edit of a set's targets is checked by its numbers and its count before any target is looked
/// up: one more target on a set at its limit, a number past its end or given twice, or targets on a
/// dimension that isn't a set are refused for that, even when what it adds names nothing.
#[test]
fn a_set_edit_is_counted_before_any_target_is_looked_up() {
    let (mut s, view) = front_view();
    let full = json!({"baseline": {"origin": [0, 0, 0], "targets": vec![json!([80, 0, 0]); 64], "direction": "horizontal"}});
    let full = add(&mut s, view, full)["dimension"].clone();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let nowhere = json!([1e6, 1e6, 1e6]);
    let cases = [
        (&full, json!({"add": [nowhere]}), "a baseline set has 2 to 64 targets"),
        (&full, json!({"remove": [64], "add": [nowhere]}), "`targets.remove` numbers this set's targets, 0 to 63"),
        (&full, json!({"remove": [0, 0], "add": [nowhere]}), "`targets.remove` names each target once"),
        (&length, json!({"add": [nowhere]}), "`targets` is a set's"),
    ];
    // Every case is tried, so a failure lists each wrong answer.
    let wrong: Vec<String> = cases
        .into_iter()
        .filter_map(|(dimension, targets, why)| {
            let p = json!({"dimension": dimension, "set": {"targets": targets}});
            let e = s.execute(EDIT, &p).err().map_or_else(|| "accepted".to_string(), |e| e.to_string());
            (!e.contains(why) || e.contains("no corner")).then(|| format!("{why}: {e}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A hole whose rims are two half circles each, with no seam edge in the file
/// (`tests/step-regressions/block_hole_two_half_arc_rims.step`, and `..._reversed.step`, whose top
/// rim runs the other way round so that both its halves start at x = 25). Import gives the wall a
/// seam at x = 35, so the rim vertex there has three edges; the one at x = 25 has only its two half
/// circles, which meet at both vertices, so their names alone find two corners. Picked as a point,
/// the vertex at 25 is saved with which end of its first edge it is, whichever way the edges run,
/// and both read as they are: 25 and 35 from the block's left side. A corner that its edges find
/// alone (the vertex at 35, the block's corner) saves no end.
#[test]
fn a_corner_where_two_half_circles_meet_at_both_ends_reads_the_end_picked() {
    let files = [
        ("forward", include_str!("../../../../tests/step-regressions/block_hole_two_half_arc_rims.step")),
        ("reversed", include_str!("../../../../tests/step-regressions/block_hole_two_half_arc_rims_reversed.step")),
    ];
    for (which, text) in files {
        let dir = std::env::temp_dir().join(format!("solidcraft-half-arcs-{which}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let step = dir.join("block.step");
        std::fs::write(&step, text).unwrap();
        let mut s = Session::default();
        let ins = run(&mut s, "file.insert_step", json!({"path": step.to_string_lossy()}));
        let import = ins["feature"].as_u64().unwrap();
        s.model.result(import).and_then(|r| r.import_report.clone()).unwrap().settled().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let (mut s, view) = drawn_from_the_front(s);
        let set = add(&mut s, view, json!({"ordinate": {"origin": [0, 0, 20], "targets": [[25, 20, 20], [35, 20, 20]], "direction": "horizontal"}}));
        let texts: Vec<&str> = set["members"].as_array().into_iter().flatten().filter_map(|m| m["text"].as_str()).collect();
        assert_eq!((set["status"].as_str(), texts), (Some("ok"), vec!["25.00", "35.00"]), "{which}: {set}");
        let ordinate = &set["record"]["kind"]["ordinate"];
        let (near, far) = (&ordinate["targets"][0], &ordinate["targets"][1]);
        let edges = |t: &Value| t["edges"].as_array().map_or(0, Vec::len);
        let end = near["end_of_first"].as_str();
        assert_eq!(edges(near), 2, "{which}: {set}");
        assert!(matches!(end, Some("start" | "end")), "{which}: {set}");
        assert_eq!((edges(far), far.get("end_of_first")), (3, None), "{which}: {set}");
        assert!(ordinate["origin"].get("end_of_first").is_none(), "{which}: {set}");
        let again = run(&mut s, INSPECT, json!({"dimension": set["dimension"]}));
        assert_eq!(again["status"].as_str(), Some("ok"), "{which}: {again}");
    }
}

/// A block whose top-back-right vertex is written 0.0005 mm off the corner (40, 30, 20) on each axis
/// (`tests/step-regressions/block_vertex_off_its_edges.step`): each of its three edges then ends
/// 0.0005 mm from the corner along a different axis. A corner picked at any of those exact ends, or
/// at the corner itself, is the vertex they all use, and reads its distance from the block's left
/// side: 40, to within the vertex's offset. A point nowhere near a vertex is still refused.
#[test]
fn a_corner_is_found_at_any_exact_end_of_its_edges_when_the_vertex_sits_off_them() {
    let dir = std::env::temp_dir().join(format!("solidcraft-vertex-off-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("block.step");
    std::fs::write(&step, include_str!("../../../../tests/step-regressions/block_vertex_off_its_edges.step")).unwrap();
    let mut s = Session::default();
    let ins = run(&mut s, "file.insert_step", json!({"path": step.to_string_lossy()}));
    let import = ins["feature"].as_u64().unwrap();
    s.model.result(import).and_then(|r| r.import_report.clone()).unwrap().settled().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let (mut s, view) = drawn_from_the_front(s);
    for at in [[40.0005, 30.0, 20.0], [40.0, 30.0005, 20.0], [40.0, 30.0, 20.0005], [40.0, 30.0, 20.0]] {
        let set = add(&mut s, view, json!({"ordinate": {"origin": [0, 0, 20], "targets": [at], "direction": "horizontal"}}));
        assert_eq!(set["status"].as_str(), Some("ok"), "{at:?}: {set}");
        let value = set["members"][0]["value"].as_f64().unwrap();
        assert!((value - 40.0).abs() <= 1e-3, "{at:?} reads {value}: {set}");
        assert_eq!(set["record"]["kind"]["ordinate"]["targets"][0]["edges"].as_array().map(Vec::len), Some(3), "{at:?}: {set}");
    }
    let nowhere = refused(
        &mut s,
        json!({"view": ids::encode(view), "kind": {"ordinate": {"origin": [0, 0, 20], "targets": [[40.01, 30.0, 20.0]], "direction": "horizontal"}}}),
    );
    assert!(nowhere.contains("no corner at"), "{nowhere}");
}

/// The same imported block, with a separate 8 x 9 x 7 box whose corner sits 0.0005 mm beyond the
/// block's displaced vertex, inside that vertex's tolerance but not at any exact end of the
/// block's edges. The box's own corner is at the point picked, so the box is picked there, and a
/// length between its two front corners reads its 8 mm; the block's corner still reads 40.
#[test]
fn an_exact_corner_of_another_body_inside_an_imported_vertex_tolerance_is_that_bodys() {
    let dir = std::env::temp_dir().join(format!("solidcraft-vertex-near-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("block.step");
    std::fs::write(&step, include_str!("../../../../tests/step-regressions/block_vertex_off_its_edges.step")).unwrap();
    let mut s = Session::default();
    let ins = run(&mut s, "file.insert_step", json!({"path": step.to_string_lossy()}));
    let import = ins["feature"].as_u64().unwrap();
    s.model.result(import).and_then(|r| r.import_report.clone()).unwrap().settled().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let p = [40.001, 30.0005, 20.0005];
    {
        let state = s.model.state();
        let body = &state.bodies[0].body;
        let near = (0..body.vertex_count())
            .filter_map(|v| Some((body.vertex_point(v)?.dist(Vec3::from(p)), body.vertex_tolerance(v)?)))
            .find(|(d, _)| *d < 1e-3)
            .unwrap();
        assert!(near.0 < near.1, "the box's corner should lie inside the vertex's tolerance: {near:?}");
    }
    run(&mut s, "solid.box", json!({"length": 8, "width": 9, "height": 7, "corner": p, "operation": "new", "body_name": "Nearby"}));
    let (mut s, view) = drawn_from_the_front(s);
    let length = add(&mut s, view, json!({"linear": {"a": p, "b": [48.001, 30.0005, 20.0005], "direction": "horizontal"}}));
    reads(&length, 8.0, "8.00");
    assert_eq!(length["record"]["kind"]["linear"]["a"]["body"].as_str(), Some("Nearby"), "{length}");
    let block = add(&mut s, view, json!({"ordinate": {"origin": [0, 0, 20], "targets": [[40.0, 30.0, 20.0]], "direction": "horizontal"}}));
    let value = block["members"][0]["value"].as_f64().unwrap();
    assert!((value - 40.0).abs() <= 1e-3, "the block's corner reads {value}: {block}");
}

/// An ordinate set from the box's bottom front corner to the box's top corner over it and holes at
/// x = 10, 30 and 60 (z = 15), read horizontally: 0, 10, 30 and 60, in target order, its value the
/// farthest, below the box as a chain from the origin to its last target would be. A target in line with its origin reads 0, as the origin shows. It follows a model
/// edit: the hole at 30 moved to 40 reads 40. It keeps a set's rules, with 1 to 64 targets, so its
/// last target can't be taken out. A target before its origin reads negative (#15539): from the
/// hole at 30, the holes read -20, 0 and 30, and a set wholly before its origin reads negative too;
/// a model edit that moves a target across its origin changes its sign.
#[test]
fn an_ordinate_set_reads_each_hole_and_follows_a_model_edit() {
    let (mut s, view) = front_view();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    for x in [10, 30, 60] {
        let cut =
            json!({"radius": 3, "height": 42, "base": [x, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": format!("H{x}")});
        run(&mut s, "solid.cylinder", cut);
    }
    run(&mut s, "drawing.open", drawing.clone());
    let hole = |x: f64| json!({"centre": {"body": "Box", "index": round_index(&s, [x, 0.0, 15.0], 3.0)}});
    let (h10, h30, h60) = (hole(10.0), hole(30.0), hole(60.0));
    let steps = s.undo.len();
    let set = add(&mut s, view, json!({"ordinate": {"origin": [0, 0, 0], "targets": [[0, 0, 30], h10, h30, h60], "direction": "horizontal"}}));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!((set["status"].as_str(), set.get("text")), (Some("ok"), None), "{set}");
    assert!((set["value"].as_f64().unwrap() - 60.0).abs() < 1e-9, "{set}");
    assert!(set["record"]["kind"]["ordinate"]["targets"].as_array().is_some_and(|t| t.len() == 4), "{set}");
    let read = |reply: &Value| {
        let listed = reply["members"].as_array().cloned().unwrap_or_default();
        listed.iter().map(|m| m["text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()
    };
    assert_eq!(read(&set), ["0.00", "10.00", "30.00", "60.00"]);
    assert_eq!(set["record"]["offset_mm"], json!(-10.0), "{set}");
    // From the middle hole, on the #13052 plate: the one before it reads negative, itself 0.
    let middle = add(&mut s, view, json!({"ordinate": {"origin": h30, "targets": [h10, h30, h60], "direction": "horizontal"}}));
    assert_eq!((middle["status"].as_str(), read(&middle)), (Some("ok"), vec!["-20.00".to_string(), "0.00".into(), "30.00".into()]), "{middle}");
    let values = middle["members"].as_array().unwrap().iter().map(|m| m["value"].as_f64().unwrap()).collect::<Vec<_>>();
    assert!(values.iter().zip([-20.0, 0.0, 30.0]).all(|(v, x)| (v - x).abs() < 1e-9) && values.len() == 3, "{values:?}");
    assert!((middle["value"].as_f64().unwrap() - 30.0).abs() < 1e-9, "how far the farthest is: {middle}");
    let id = set["dimension"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "H30", "set": {"base": [40, -1, 15]}}));
    run(&mut s, "drawing.open", drawing.clone());
    // Picked again: the edit may number the edges anew.
    let at = |s: &Session, x: f64| json!({"centre": {"body": "Box", "index": round_index(s, [x, 0.0, 15.0], 3.0)}});
    let (h10, h40, far) = (at(&s, 10.0), at(&s, 40.0), at(&s, 60.0));
    let moved = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!((moved["status"].as_str(), read(&moved)), (Some("ok"), vec!["0.00".to_string(), "10.00".into(), "40.00".into(), "60.00".into()]));

    assert_eq!(edit(&mut s, &id, json!({"targets": {"remove": [3, 0]}}))["changed"], json!(["targets"]));
    assert_eq!(read(&run(&mut s, INSPECT, json!({"dimension": id}))), ["10.00", "40.00"]);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for (set, why) in [
        (json!({"targets": {"remove": [0, 1]}}), "an ordinate set has 1 to 64 targets"),
        (json!({"reading": "true"}), "a set has only `direction` and `targets`"),
        (json!({"override_text": "60"}), "a set shows each target's number, never a text instead"),
    ] {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    let v = ids::encode(view);
    let ordinate =
        |origin: &Value, targets: Value| json!({"view": v, "kind": {"ordinate": {"origin": origin, "targets": targets, "direction": "horizontal"}}});
    let (corner, nowhere) = (json!([0, 0, 0]), json!([1e6, 1e6, 1e6]));
    for (p, why) in [
        (ordinate(&corner, json!([])), "an ordinate set has 1 to 64 targets"),
        (ordinate(&corner, Value::Array(vec![nowhere.clone(); 65])), "an ordinate set has 1 to 64 targets"),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    // Targets on both sides of its origin, whatever their order: the one before it reads negative.
    assert_eq!(read(&run(&mut s, ADD, ordinate(&h40, json!([h10, far])))), ["-30.00", "20.00"]);
    // One target is a set: beside its origin's 0.
    assert_eq!(read(&run(&mut s, ADD, ordinate(&corner, json!([h10])))), ["10.00"]);
    // Its line runs right whichever side the target is on: one before its origin reads negative.
    let before_it = run(&mut s, ADD, ordinate(&far, json!([h40])));
    assert_eq!(read(&before_it), ["-20.00"]);
    // The hole at 40 moved past the one at 60 crosses its origin: it reads positive.
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "H30", "set": {"base": [75, -1, 15]}}));
    run(&mut s, "drawing.open", drawing);
    let crossed = run(&mut s, INSPECT, json!({"dimension": before_it["dimension"]}));
    assert_eq!((crossed["status"].as_str(), read(&crossed)), (Some("ok"), vec!["15.00".to_string()]), "{crossed}");
}

/// In metres a 4 mm hole reads ⌀0.004, as its callout does, and not ⌀0.00 (#43636): its tolerance has
/// as many decimals, an ordinate at its origin still reads 0, one 4 mm before it reads -0.004, and a
/// second unit too coarse for it shows its first digit. In millimetres nothing changes.
#[test]
fn a_small_hole_in_metres_reads_its_size_as_its_callout_does() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.hole", json!({"position": [4, 20, 30], "diameter": 4, "name": "Hole"}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let rim = json!({"body": "Box", "index": round_index(&s, [4.0, 20.0, 30.0], 2.0)});
    let hole = add(&mut s, view, json!({"radial": {"edge": rim}}));
    reads(&hole, 4.0, "⌀4.00");
    let kind = json!({"ordinate": {"origin": {"centre": rim}, "targets": [[0, 0, 30], {"centre": rim}, [80, 0, 30]], "direction": "horizontal"}});
    let set = add(&mut s, view, kind);
    let read = |reply: &Value| reply["members"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(read(&set), ["-4.00", "0.00", "76.00"]);

    run(&mut s, "drawing.set", json!({"units": "m"}));
    let id = hole["dimension"].clone();
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 4.0, "⌀0.004");
    let callout = run(&mut s, "drawing.hole_callout", json!({"feature": 2}));
    assert_eq!(callout["text"], json!("⌀0.004 THRU"), "{callout}");
    assert_eq!(read(&run(&mut s, INSPECT, json!({"dimension": set["dimension"]}))), ["-0.004", "0.00", "0.08"]);

    edit(&mut s, &id, json!({"tolerance": {"plus": 0.001, "minus": 0.001}}));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 4.0, "⌀0.004 ±0.001");
    edit(&mut s, &id, json!({"tolerance": null, "alternate_unit": {"unit": "in", "decimals": 0, "place": "brackets"}}));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 4.0, "⌀0.004 [0.2 in]");
    // What the sheet prints is what was read.
    let sheet = sheet_now(&s);
    let hole = ids::decode(id.as_str().unwrap()).unwrap();
    let group = sheet.scene.groups.iter().find(|g| g.object == hole).unwrap();
    let printed = group.items.iter().any(|item| matches!(item, solidcraft_geom::paper::Item::Text(run) if run.text.contains("0.004")));
    assert!(printed, "{:?}", group.items);
}

/// A corner 30 mm above the origin has a zero horizontal ordinate. On paper the origin's
/// leader and 0 cover that distance, and the corner 80 mm along still gets its own leader.
#[test]
fn an_ordinate_set_prints_one_zero_at_its_origin() {
    use solidcraft_geom::paper::Item;

    let (mut s, view) = front_view();
    let kind = json!({"ordinate": {"origin": [0, 0, 0], "targets": [[0, 0, 30], [80, 0, 0]], "direction": "horizontal"}});
    let added = add(&mut s, view, kind);
    assert_eq!(added["status"].as_str(), Some("ok"), "{added}");

    let sheet = sheet_now(&s);
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    let group = sheet.scene.groups.iter().find(|g| g.object == id).unwrap();
    let labels: Vec<_> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text(run) => Some(run.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["0", "80.00"]);
    let (leaders, _, _) = drawn_parts(&sheet, &added);
    assert_eq!(leaders.len(), 2, "{leaders:?}");
}

/// Each leader of ordinate set `added` on `sheet`, from its point out: its start, how far that is from
/// the nearest solid line of a view (exactly), how much of the leader lies within 0.05 mm of one
/// (sampled every 0.01 mm), and its far end. With the box round the views' solid lines.
fn leaders_by_the_outline(sheet: &crate::drawing_scene::SheetScene, added: &Value) -> (Vec<(Vec2, f64, f64, Vec2)>, Aabb2) {
    use solidcraft_geom::paper::{Item, ObjectKind};
    let views = sheet.scene.groups.iter().filter(|g| g.kind == ObjectKind::View).flat_map(|g| &g.items);
    let outline: Vec<_> = views
        .filter_map(|item| match item {
            Item::Stroke { path, pattern: None, .. } => Some(path.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let near = |q: Vec2| outline.iter().map(|seg| seg.distance_to(q)).fold(f64::INFINITY, f64::min);
    let leaders = drawn_parts(sheet, added).0.into_iter().map(|line| {
        let mut on = 0.0;
        for piece in line.windows(2) {
            let (a, b) = (piece[0], piece[1]);
            let n = ((a.dist(b) / 0.01).ceil() as usize).max(1);
            on += (0..n).filter(|k| near(a + (b - a) * ((*k as f64 + 0.5) / n as f64)) <= 0.05).count() as f64 * a.dist(b) / n as f64;
        }
        (line[0], near(line[0]), on, line[line.len() - 1])
    });
    let outline_box = outline.iter().fold(Aabb2::EMPTY, |b, seg| b.union(&seg.bounds()));
    (leaders.collect(), outline_box)
}

/// The leader of an ordinate set whose point is a round edge's extreme in the view leaves along the
/// circle's tangent, so a gap laid along it clears the circle by only sqrt(r^2 + g^2) - r. A disc of
/// radius 20 and thickness 10 (axis Z, its rim's vertex turned to (20, 0, 10)) seen from the top at
/// 1:1: a set from that vertex to the rim's centre, on its default side. Each leader starts at least the
/// 1 mm gap clear of the circle (ASME Y14.5 extension lines), the vertex's where the circle is 1 mm
/// away along the tangent, sqrt(21^2 - 20^2) = sqrt(41) mm along, not 1 mm (0.025 mm clear). No leader
/// is drawn along the circle: the centre's crosses it. The set's line is 10 past the disc, not 10 past
/// its points, inside the disc.
#[test]
fn an_ordinate_leader_from_a_round_edges_extreme_starts_a_gap_clear_of_it() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [0, 0, 0], "axis": "Z", "body_name": "Box"}));
    // The rim's vertex wherever the cylinder starts its circle, turned to +X.
    let seam = {
        let state = s.model.state();
        let body = &state.bodies[0].body;
        (0..body.vertex_count()).filter_map(|v| body.vertex_point(v)).find(|p| (p.z - 10.0).abs() < 1e-9).unwrap()
    };
    let turn = -seam.y.det_atan2(seam.x).to_degrees();
    run(&mut s, "solid.move", json!({"bodies": ["Box"], "axis": [0, 0, 1], "angle": turn, "origin": [0, 0, 0]}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let rim = json!({"centre": {"body": "Box", "index": round_index(&s, [0.0, 0.0, 10.0], 20.0)}});
    let set = add(&mut s, view, json!({"ordinate": {"origin": [20, 0, 10], "targets": [rim], "direction": "horizontal"}}));
    let offset = set["record"]["offset_mm"].as_f64().unwrap();
    assert_eq!((set["status"].as_str(), offset.abs()), (Some("ok"), 10.0), "{set}");
    let side = offset.signum();
    let (leaders, outline) = leaders_by_the_outline(&sheet_now(&s), &set);
    assert_eq!(leaders.len(), 2, "{leaders:?}");
    assert!((outline.size().y - 40.0).abs() < 1e-6, "the circle: {outline:?}");
    let line = if side > 0.0 { outline.max.y + 10.0 } else { outline.min.y - 10.0 };
    for (start, clear, on, end) in &leaders {
        assert!(*clear >= GAP_MM - 1e-6, "a leader from {start:?} starts {clear} mm from the circle");
        assert!(*on <= 0.15, "a leader from {start:?} runs {on} mm along the circle");
        assert!((end.y - line).abs() < 1e-6, "its line is 10 past the disc, at {line}: {end:?}");
    }
    let (centre_y, vertex_x) = (outline.center().y, outline.max.x);
    let vertex = leaders.iter().find(|(start, ..)| (start.x - vertex_x).abs() < 1e-6).unwrap();
    assert!((vertex.0.y - (centre_y + side * 41f64.sqrt())).abs() < 1e-3, "the vertex's leader starts sqrt(41) along: {vertex:?}");
}

/// The leader of an ordinate set whose points are corners on the side away from its line leaves along
/// the part's side edge. The 60 x 40 x 20 block from the front at 1:1, a set from its corner (0, 0, z)
/// to (60, 0, z), 10 above or below: whichever side its corners are on, each leader starts 1 mm past
/// the block's outline on the set's side and ends 10 past it, never on the block's 20 mm side edge,
/// so its numbers stand outside the view. Corners on the set's side keep the leader they had: a gap
/// off the corner. Inspect's layout is where the sheet draws it, read before the sheet is drawn.
#[test]
fn an_ordinate_leader_from_a_corner_never_runs_along_its_edge() {
    for (z, offset) in [(0.0, 10.0), (20.0, 10.0), (0.0, -10.0), (20.0, -10.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Box"}));
        let (mut s, view) = drawn_from_the_front(s);
        let kind = json!({"ordinate": {"origin": [0.0, 0.0, z], "targets": [[60.0, 0.0, z]], "direction": "horizontal"}});
        let set = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": kind, "offset_mm": offset}));
        let read = run(&mut s, INSPECT, json!({"dimension": set["dimension"]}));
        let sheet = sheet_now(&s);
        let (leaders, outline) = leaders_by_the_outline(&sheet, &set);
        let strokes = drawn_parts(&sheet, &set).0;
        for line in layout_lines(&read, "extension_lines") {
            assert!(strokes.iter().any(|drawn| same_points(drawn, &line, 1e-9)), "z {z}, {offset}: {line:?} isn't drawn: {strokes:?}");
        }
        // The block's outline, 20 high, and its side the set is on.
        assert!((outline.size().y - 20.0).abs() < 1e-6, "{outline:?}");
        let (edge, side) = if offset > 0.0 { (outline.max.y, 1.0) } else { (outline.min.y, -1.0) };
        assert_eq!(leaders.len(), 2, "z {z}, {offset}: {leaders:?}");
        for (start, clear, on, end) in &leaders {
            let what = format!("z {z}, offset {offset}: the leader {start:?} to {end:?}, {clear} mm clear, {on} mm on the outline");
            assert!((start.y - (edge + side * GAP_MM)).abs() < 1e-6 && (end.y - (edge + side * 10.0)).abs() < 1e-6, "{what}");
            assert!(*clear >= GAP_MM - 1e-6 && *on == 0.0, "{what}");
        }
    }
}

/// An ordinate set with an offset shorter than its leaders need keeps them: its line stands no nearer
/// the outline than a gap where they start, a jog's room and a gap of leader (4 mm). The block from the
/// front, a set along its top corners at 1, 0.5, 0 and -0.5 mm: two leaders each time, from 1 mm past
/// the outline on the set's side (above for 0) out to 4 mm past it, none dropped or running back.
#[test]
fn an_ordinate_set_with_a_short_offset_keeps_its_leaders() {
    for offset in [1.0, 0.5, 0.0, -0.5] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Box"}));
        let (mut s, view) = drawn_from_the_front(s);
        let kind = json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}});
        let set = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": kind, "offset_mm": offset}));
        let sheet = sheet_now(&s);
        let block = view_boundary(&sheet, view);
        let (edge, side) = if offset < 0.0 { (block.min.y, -1.0) } else { (block.max.y, 1.0) };
        let (leaders, _) = leaders_by_the_outline(&sheet, &set);
        assert_eq!(leaders.len(), 2, "offset {offset}: {leaders:?}");
        for (start, clear, _, end) in &leaders {
            let what = format!("offset {offset}: the leader {start:?} to {end:?}, {clear} mm clear");
            assert!((start.y - (edge + side * GAP_MM)).abs() < 1e-6 && (end.y - (edge + side * 4.0)).abs() < 1e-6, "{what}");
        }
    }
}

/// The 60 x 40 x 20 block on a drawing, open, from the front at 1:1 centred at (200, 150), and a view
/// of it from each of `others` at 1:1 centred on its point: the session, the front view's id and the
/// others', in order.
fn the_block_beside(others: &[(NamedView, [f64; 2])]) -> (Session, u64, Vec<u64>) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "body_name": "Box"}));
    let (mut s, front) = drawn_from_the_front(s);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let mut ids = Vec::new();
    for (named, at) in others {
        let id = d.allocate_id(&mut ids::IdSource::seeded(4896)).unwrap();
        let settings = ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() };
        d.add_views([Arc::new(View {
            id,
            sheet,
            kind: ViewKind::Base { source, view: ViewDirection::Named(*named) },
            place: ViewPlace::At(*at),
            settings,
            reference_shown_percent: 0.0,
            centre_marks: None,
            breaks: None,
            label: None,
            rotation: 0.0,
            name: String::new(),
        })]);
        ids.push(id);
    }
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, front, ids)
}

/// The box view `id` stands in on `sheet`: its boundary.
fn view_boundary(sheet: &crate::drawing_scene::SheetScene, id: u64) -> Aabb2 {
    let placed = sheet.objects.iter().find(|o| o.kind == solidcraft_geom::paper::ObjectKind::View && o.object == id);
    placed.and_then(|o| o.boundary_mm).unwrap_or_else(|| panic!("view {id} isn't on the sheet"))
}

/// The box round all `added` draws on `sheet`: its leaders and its numbers' glyphs.
fn drawn_box(sheet: &crate::drawing_scene::SheetScene, added: &Value) -> Aabb2 {
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    let group = sheet.scene.groups.iter().find(|g| g.object == id).unwrap_or_else(|| panic!("{added} isn't drawn"));
    crate::drawing_scene::group_bounds(group, &sheet.scene.fonts)
}

/// A block ends 11 mm below the top of the paper. The usual 10 mm offset leaves too little
/// room for the extension lines and text. The other side fits, while an explicit offset
/// still puts the dimension where it was requested.
#[test]
fn a_default_linear_dimension_uses_the_side_inside_the_drawing_space() {
    let (mut s, view) = front_view();
    let record = &s.drawing("test").unwrap().sheets[0];
    let paper = record.sheet.size_mm().unwrap();
    let space = record.drawing_space().unwrap();
    let view = ids::encode(view);
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"place": {"at": [200.0, paper.y - 15.0 - 11.0]}}}));
    let kind = json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 30], "direction": "horizontal"}});
    let automatic = run(&mut s, ADD, json!({"view": view, "kind": kind}));
    let manual = run(&mut s, ADD, json!({"view": view, "kind": kind, "offset_mm": 10.0}));
    let sheet = sheet_now(&s);
    let bounds = drawn_box(&sheet, &automatic);
    assert!(space.contains(bounds.min) && space.contains(bounds.max), "the default dimension {bounds:?} leaves {space:?}");
    assert_eq!(automatic["record"]["offset_mm"], json!(-10.0));
    assert_eq!(manual["record"]["offset_mm"], json!(10.0));
    assert!(drawn_box(&sheet, &manual).max.y > paper.y);
}

/// The box's lower edge is 4 mm above the title block. The usual 10 mm offset puts its
/// dimension text inside the block, while the opposite offset clears it.
#[test]
fn a_default_linear_dimension_keeps_clear_of_the_title_block() {
    let (mut s, view) = front_view();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "compact"}));
    let view = ids::encode(view);
    run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"place": {"at": [350.0, 78.0]}}}));
    let record = &s.drawing("test").unwrap().sheets[0];
    let space = record.drawing_space().unwrap();
    let block = record.title_block_outline().unwrap().unwrap();
    let kind = json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0], "direction": "horizontal"}});
    let automatic = run(&mut s, ADD, json!({"view": view, "kind": kind}));
    let manual = run(&mut s, ADD, json!({"view": view, "kind": kind, "offset_mm": -10.0}));
    let sheet = sheet_now(&s);
    let requested = drawn_box(&sheet, &manual);
    assert!(space.contains(requested.min) && space.contains(requested.max), "the requested dimension {requested:?} leaves {space:?}");
    assert!(block.overlaps(&requested), "the requested dimension {requested:?} misses the title block {block:?}");
    let bounds = drawn_box(&sheet, &automatic);
    assert!(!block.overlaps(&bounds), "the default dimension {bounds:?} overlaps the title block {block:?}");
    assert!(space.contains(bounds.min) && space.contains(bounds.max), "the default dimension {bounds:?} leaves {space:?}");
    assert_eq!(automatic["record"]["offset_mm"], json!(10.0));
    assert_eq!(manual["record"]["offset_mm"], json!(-10.0));
}

/// A chain can flip above its points. The taller block's baseline needs both a flip and a
/// shorter offset to bring its outer row inside the border.
#[test]
fn default_chain_and_baseline_sets_fit_inside_the_drawing_space() {
    for (baseline, height, bottom, fitted_offset) in [(false, 30.0, 11.0, 10.0), (true, 251.0, 17.0, 7.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": height, "body_name": "Block"}));
        run(&mut s, "solid.chamfer", json!({"body": "Block", "edges": [[80, 20, height]], "distance": 10}));
        run(&mut s, "drawing.create", json!({"template": "iso-a3-part", "omit_first_sheet_title_block": true}));
        let view = run(
            &mut s,
            "drawing.view.base",
            json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200.0, bottom + height * 0.5]}),
        )["view"]
            .clone();
        let middle = [70.0, 0.0, height];
        let kind = if baseline {
            json!({"baseline": {"origin": [0, 0, 0], "targets": [middle, [80.0, 0.0, 0.0]], "direction": "horizontal"}})
        } else {
            json!({"chain": {"points": [[0.0, 0.0, 0.0], middle, [80.0, 0.0, 0.0]], "direction": "horizontal"}})
        };
        let automatic = run(&mut s, ADD, json!({"view": view, "kind": kind}));
        let manual = run(&mut s, ADD, json!({"view": view, "kind": kind, "offset_mm": -10.0}));
        let opposite = run(&mut s, ADD, json!({"view": view, "kind": kind, "offset_mm": 10.0}));
        let sheet = sheet_now(&s);
        let space = s.drawing("test").unwrap().sheets[0].drawing_space().unwrap();
        let fits = |bounds: Aabb2| space.contains(bounds.min) && space.contains(bounds.max);
        let bounds = drawn_box(&sheet, &automatic);
        assert!(fits(bounds), "default set {kind} draws at {bounds:?}, outside {space:?}");
        assert_eq!(automatic["record"]["offset_mm"], json!(fitted_offset));
        assert_eq!(manual["record"]["offset_mm"], json!(-10.0));
        assert!(drawn_box(&sheet, &manual).min.y < 0.0);
        assert_eq!(fits(drawn_box(&sheet, &opposite)), !baseline);
    }
}

/// An ordinate set moved out past its view's outline keeps off the next view. The block from the front,
/// and from the top 15 mm above it, as standard views stand about 20 mm apart: a set along the block's
/// top corners, 10 above, would put its 60.00 over the top view. It goes 10 below instead, where
/// nothing stands, its leaders still starting a gap clear of the block; nothing of it is over the top
/// view, and Check Drawing lists nothing overlapping.
#[test]
fn an_ordinate_set_keeps_off_the_view_beside_its_own() {
    let (mut s, front, others) = the_block_beside(&[(NamedView::Top, [200.0, 195.0])]);
    let kind = json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}});
    let set = run(&mut s, ADD, json!({"view": ids::encode(front), "kind": kind, "offset_mm": 10.0}));
    let sheet = sheet_now(&s);
    let (block, top) = (view_boundary(&sheet, front), view_boundary(&sheet, others[0]));
    assert!((top.min.y - block.max.y - 15.0).abs() < 1e-6 && (block.size().y - 20.0).abs() < 1e-6, "{block:?} {top:?}");
    // 10 above, the set's 60.00 would stand from 171 to past 175, inside the top view.
    let drawn = drawn_box(&sheet, &set);
    assert!(drawn.intersection(&top).is_empty(), "the set {drawn:?} is over the top view {top:?}");
    let (leaders, _) = leaders_by_the_outline(&sheet, &set);
    assert_eq!(leaders.len(), 2, "{leaders:?}");
    for (start, clear, on, end) in &leaders {
        let what = format!("the leader {start:?} to {end:?}, {clear} mm clear, {on} mm on the outline");
        assert!((start.y - (block.min.y - GAP_MM)).abs() < 1e-6 && (end.y - (block.min.y - 10.0)).abs() < 1e-6, "{what}");
        assert!(*clear >= GAP_MM - 1e-6 && *on == 0.0, "{what}");
    }
    let check = run(&mut s, "drawing.check", json!({}));
    let findings = check["findings"].as_array().cloned().unwrap_or_default();
    assert!(findings.iter().all(|f| f["kind"] != "overlapping_views"), "{check}");
}

/// A Dimension tool's preview of an ordinate set keeps off the view beside its own as the sheet will: laid
/// out on a copy of the session that draws no views, it reads their boxes as the page last drew them. The
/// block and its top view 15 mm above, as above: the preview draws the set 10 below, where the sheet does.
#[test]
fn an_ordinate_sets_preview_keeps_off_the_view_beside_its_own_as_the_sheet_will() {
    let (mut s, front, _) = the_block_beside(&[(NamedView::Top, [200.0, 195.0])]);
    let kind = json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}});
    let params = json!({"view": ids::encode(front), "kind": kind, "offset_mm": 10.0});
    let first = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    run(&mut s, "drawing.scene", json!({"sheet": first}));
    let preview = preview_scene(&s, &params).unwrap_or_else(|e| panic!("preview_scene: {e}"));
    let set = run(&mut s, ADD, params);
    let drawn = drawn_box(&sheet_now(&s), &set);
    let previewed = crate::drawing_scene::group_bounds(&preview.groups[0], &preview.fonts);
    assert!(previewed.min.dist(drawn.min) < 1e-6 && previewed.max.dist(drawn.max) < 1e-6, "previewed {previewed:?}, drawn {drawn:?}");
}

/// A preview reads a view changed since the page last drew it as the sheet will draw it, not as it was. The
/// block and its top view 15 mm above, as above, shown; then the top view goes to 1:4, 15 by 10 mm, well
/// clear of a set 10 above the block. The preview draws the set there, as the sheet does, not below it as
/// the top view's old box would put it.
#[test]
fn an_ordinate_sets_preview_reads_a_view_changed_since_the_page_drew_it_as_the_sheet_will() {
    let (mut s, front, others) = the_block_beside(&[(NamedView::Top, [200.0, 195.0])]);
    let kind = json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}});
    let params = json!({"view": ids::encode(front), "kind": kind, "offset_mm": 10.0});
    let first = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    run(&mut s, "drawing.scene", json!({"sheet": first}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(others[0]), "set": {"scale": "1:4"}}));
    let preview = preview_scene(&s, &params).unwrap_or_else(|e| panic!("preview_scene: {e}"));
    let set = run(&mut s, ADD, params);
    let sheet = sheet_now(&s);
    let (drawn, block) = (drawn_box(&sheet, &set), view_boundary(&sheet, front));
    assert!(drawn.min.y > block.max.y, "the sheet draws the set {drawn:?} below the block {block:?}");
    let previewed = crate::drawing_scene::group_bounds(&preview.groups[0], &preview.fonts);
    assert!(previewed.min.dist(drawn.min) < 1e-6 && previewed.max.dist(drawn.max) < 1e-6, "previewed {previewed:?}, drawn {drawn:?}");
}

/// What a Dimension tool shows at one step of the pointer: its preview, and what its text snaps to.
type ShownAtStep = (String, std::result::Result<Value, String>);

fn previews_and_snaps_at_steps(s: &Session, steps: &[Value]) -> Vec<ShownAtStep> {
    let scene = |p| format!("{:?}", preview_scene(s, p).unwrap_or_else(|e| panic!("{p}: {e}")).groups);
    steps.iter().map(|p| (scene(p), preview_snaps(s, p).map_err(|e| e.to_string()))).collect()
}

/// Checks that the tool shows on `s` at each of `steps` what it showed `before`.
fn assert_tool_shows_the_same_at_steps(s: &Session, steps: &[Value], before: &[ShownAtStep], when: &str) {
    let now = previews_and_snaps_at_steps(s, steps);
    assert_eq!(now.len(), before.len(), "{when}");
    let other = steps.iter().zip(now.iter().zip(before)).filter(|(_, (now, before))| now != before);
    let other: Vec<&Value> = other.map(|(step, _)| step).collect();
    assert!(other.is_empty(), "{when}: the tool shows something else at {other:?}");
}

/// What this thread did since the last ask that a preview has no need to: the designs it copied, the
/// worlds it placed, the views it measured, the views it drew and the hidden sets it worked out.
fn preview_work_since_last_ask() -> [usize; 5] {
    let (measured, drawn) = (crate::drawing_view::VIEWS_MEASURED.take(), crate::drawing_scene::VIEWS_DRAWN_ALONE.take());
    let (placed, hidden) = (crate::tests::WORLDS_PLACED.take(), crate::occurrences::DESIGN_HIDDEN_BUILDS.take());
    [crate::tests::doc_copies::take(), placed, measured, drawn, hidden]
}

/// An assembly on two sheets, as the Dimension tool meets one: a Frame with a Base of 120 x 80 x 10 mm
/// and, in it, a Bracket whose drilled Block of 30 x 20 x 15 mm is turned 25° about Y and moved to
/// (40, 20, 30); the Frame again, 150 along Y; and a Lid over it all that the browser hides. What the
/// design shows is drawn from the front at 1:1 and from the top at 1:2 on the first sheet, and from the
/// right at 1:2 on the second.
struct TiltedBrackets {
    s: Session,
    /// The front, top and right views.
    views: [String; 3],
    /// The Frame's two placements.
    frames: [u64; 2],
    bracket: u64,
    /// How far the Brackets were raised since, in mm.
    raised: f64,
}

fn tilted_brackets_on_two_sheets() -> TiltedBrackets {
    let mut s = Session::default();
    let placed = |s: &mut Session, id: &str, p: Value| run(s, id, p)["occurrence"].as_u64().unwrap();
    let frame = placed(&mut s, "component.create", json!({"name": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 10, "body_name": "Base"}));
    let bracket = placed(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 15, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [15, 10, 0], "axis": [0, 0, 1], "radius": 4, "height": 15, "operation": "cut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let turned = json!({"occurrence": bracket, "axis": [0, 1, 0], "angle": "25 deg", "translate": [40, 20, 30], "capture": true});
    run(&mut s, "occurrence.move", turned);
    let second = placed(&mut s, "occurrence.copy", json!({"occurrence": frame, "translate": [0, 150, 0]}));
    run(&mut s, "component.create", json!({"name": "Cover"}));
    let lid = json!({"length": 120, "width": 80, "height": 3, "corner": [0, 0, 60], "body_name": "Lid", "operation": "new"});
    run(&mut s, "solid.box", lid);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "browser.visibility", json!({"items": ["Lid"], "visible": false}));
    run(&mut s, "drawing.create", json!({}));
    run(&mut s, "drawing.sheet.add", json!({"name": "Second"}));
    let views = [("Sheet 1", "front", [120, 90], "1:1"), ("Sheet 1", "top", [300, 150], "1:2"), ("Second", "right", [200, 150], "1:2")];
    let views = views.map(|(sheet, view, at, scale)| {
        let p = json!({"sheet": sheet, "view": view, "position_mm": at, "scale": scale, "shows": "design"});
        run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap().to_string()
    });
    TiltedBrackets { s, views, frames: [frame, second], bracket, raised: 0.0 }
}

/// Draws both sheets of [`tilted_brackets_on_two_sheets`], as the app does when each is opened.
fn draw_both_sheets_of_brackets(s: &mut Session) {
    for sheet in ["Sheet 1", "Second"] {
        run(s, "drawing.scene", json!({"sheet": sheet}));
    }
}

/// What a click with the Dimension tool asks for over [`tilted_brackets_on_two_sheets`]: each kind with
/// its ends on the turned blocks and the bases, on every view, with the pointer on either side or on the
/// text (its drag, alone), and placed by default.
fn dimension_steps_over_brackets(a: &TiltedBrackets) -> Vec<(Value, Option<Value>)> {
    let turn = cad_geom::affine::rotation([0.0; 3], [0.0, 1.0, 0.0], 25f64.to_radians()).unwrap();
    // A point of a block where the design places it, picked through its frame's placement.
    let block = |p: [f64; 3], frame: usize| {
        let [x, y, z] = cad_geom::affine::apply_point(&turn, p);
        json!({"point": [x + 40.0, y + 20.0 + 150.0 * frame as f64, z + 30.0 + a.raised], "path": [a.frames[frame], a.bracket]})
    };
    let base = |p: [f64; 3]| json!({"point": p, "path": [a.frames[0]]});
    let (near, far) = (block([0.0; 3], 0), block([30.0, 0.0, 0.0], 0));
    let (corner, end) = (base([0.0, 0.0, 10.0]), base([120.0, 0.0, 10.0]));
    let across = json!({"linear": {"a": block([0.0; 3], 1), "b": block([0.0, 20.0, 0.0], 1), "direction": "aligned"}});
    let line = |x: f64, y: f64| json!({"line_through_mm": [x, y]});
    let text = |x: f64, y: f64| json!({"text_to_mm": [x, y]});
    let [front, top, right] = &a.views;
    let asked = [
        (front, json!({"linear": {"a": &near, "b": &far, "direction": "aligned"}}), vec![line(130.0, 125.0), line(130.0, 70.0), text(118.0, 128.0)]),
        (
            front,
            json!({"linear": {"a": &corner, "b": block([30.0, 0.0, 15.0], 0), "direction": "horizontal"}}),
            vec![line(120.0, 130.0), text(120.0, 60.0)],
        ),
        (front, json!({"length": {"edge": block([15.0, 0.0, 15.0], 0)}}), vec![line(130.0, 132.0), text(118.0, 128.0)]),
        (front, json!({"chain": {"points": [&corner, &near, &far, &end], "direction": "horizontal"}}), vec![line(120.0, 130.0), line(120.0, 50.0)]),
        (
            front,
            json!({"baseline": {"origin": &corner, "targets": [&near, &far], "direction": "horizontal"}}),
            vec![line(120.0, 135.0), line(120.0, 50.0)],
        ),
        (
            front,
            json!({"ordinate": {"origin": base([0.0; 3]), "targets": [&near, &far], "direction": "horizontal"}}),
            vec![line(120.0, 50.0), line(120.0, 140.0)],
        ),
        (right, across.clone(), vec![line(200.0, 180.0), line(200.0, 130.0)]),
        (top, across, vec![line(340.0, 180.0)]),
    ];
    let mut steps = Vec::new();
    for (view, kind, drags) in asked {
        for drag in drags.into_iter().map(Some).chain([None]) {
            steps.push((json!({"view": view, "kind": &kind}), drag));
        }
    }
    steps
}

/// The parameters of one of [`dimension_steps_over_brackets`], its drag among them.
fn dimension_step_with_its_drag((asked, drag): &(Value, Option<Value>)) -> Value {
    let mut p = asked.clone();
    if let Some(drag) = drag.as_ref().and_then(Value::as_object) {
        p.as_object_mut().unwrap().extend(drag.clone());
    }
    p
}

/// A Dimension tool's preview goes over no part of an assembly (#32755): once its pages are drawn, the
/// previews and snaps of every kind, on views of both sheets, copy no design, place no body, measure and
/// draw no view and work out no hidden part again. They are what a session with nothing kept works out by
/// doing all that: before the pages are drawn, from the pages, once the turned Brackets were raised, and
/// once the browser shows the Lid, when the pages are out of date and again when they are drawn. Nor do
/// they leave anything behind that holds the design, its placed bodies or its model.
#[test]
fn a_preview_on_an_assembly_copies_places_measures_and_draws_nothing() {
    let mut a = tilted_brackets_on_two_sheets();
    let raise = json!({"occurrence": a.bracket, "translate": [0, 0, 5], "capture": true});
    let show = json!({"items": ["Lid"], "visible": true});
    for edit in [None, Some(("occurrence.move", raise)), Some(("browser.visibility", show))] {
        let when = edit.as_ref().map_or("first drawn", |(id, _)| *id);
        if let Some((id, p)) = edit {
            run(&mut a.s, id, p);
            a.raised = 5.0;
        }
        let steps: Vec<Value> = dimension_steps_over_brackets(&a).iter().map(dimension_step_with_its_drag).collect();
        let afresh = a.s.scratch();
        *afresh.world_cache.lock().unwrap() = None;
        *afresh.design_hidden_cache.lock().unwrap() = None;
        let anew = previews_and_snaps_at_steps(&afresh, &steps);
        preview_work_since_last_ask();
        assert_tool_shows_the_same_at_steps(&a.s, &steps, &anew, &format!("{when}, the pages out of date"));
        let [copied, _, measured, drawn, _] = preview_work_since_last_ask();
        assert!(copied == 0 && measured >= steps.len() && drawn > 0, "{when}: {copied} copied, {measured} measured, {drawn} drawn");

        draw_both_sheets_of_brackets(&mut a.s);
        let world = a.s.world_state().unwrap();
        let held = |s: &Session| [Arc::strong_count(&s.doc), Arc::weak_count(&s.doc), Arc::strong_count(&world), Arc::strong_count(&s.model.state())];
        let before = held(&a.s);
        preview_work_since_last_ask();
        assert_tool_shows_the_same_at_steps(&a.s, &steps, &anew, &format!("{when}, from the pages"));
        let done = preview_work_since_last_ask();
        assert_eq!(done, [0; 5], "{when}: designs copied, worlds placed, views measured, views drawn, hidden sets worked out");
        assert_eq!(held(&a.s), before, "{when}: what holds the design, its placed bodies and its model");
    }
}

/// A click places on an assembly what the tool previewed, and leaves the pages' views as they are
/// (#32755): each of the dimensions a preview shows is added without a body placed or a view measured or
/// drawn again, and the sheets draw each where its preview was.
#[test]
fn a_click_places_the_previewed_dimension_and_keeps_the_pages_views() {
    let mut a = tilted_brackets_on_two_sheets();
    draw_both_sheets_of_brackets(&mut a.s);
    let world = a.s.world_state().unwrap();
    let (mut previewed, mut done) = (Vec::new(), Vec::new());
    for step in &dimension_steps_over_brackets(&a) {
        let p = dimension_step_with_its_drag(step);
        let preview = preview_scene(&a.s, &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        preview_work_since_last_ask();
        let added = run(&mut a.s, ADD, p.clone());
        let [_, placed, measured, drawn, _] = preview_work_since_last_ask();
        done.push([placed, measured, drawn]);
        previewed.push((p, added, crate::drawing_scene::group_bounds(&preview.groups[0], &preview.fonts)));
    }
    assert_eq!(done, vec![[0; 3]; done.len()], "for each: worlds placed, views measured, views drawn");
    assert!(Arc::ptr_eq(&world, &a.s.world_state().unwrap()), "the bodies were placed again");
    let d = a.s.drawing("test").unwrap().clone();
    let sheets: Vec<_> = d.sheets.iter().map(|sheet| crate::drawing_scene::build(&a.s, &d, sheet.id).unwrap()).collect();
    for (p, added, preview) in &previewed {
        let sheet = &sheets[usize::from(p["view"] == json!(&a.views[2]))];
        let drawn = drawn_box(sheet, added);
        assert!(preview.min.dist(drawn.min) < 1e-6 && preview.max.dist(drawn.max) < 1e-6, "{p}: previewed {preview:?}, drawn {drawn:?}");
    }
}

/// A new dimension dragged as it is placed lies where a placed one is dragged to, though no side is
/// worked out for it first: the drag would replace it. On a drawing whose pages aren't drawn its view is
/// measured twice, for the drag and for the answer, not a third time for that side (#32755).
#[test]
fn a_new_dimensions_drag_works_out_no_side_for_it_to_replace() {
    let mut a = tilted_brackets_on_two_sheets();
    let mut measured = Vec::new();
    for step in dimension_steps_over_brackets(&a) {
        let p = dimension_step_with_its_drag(&step);
        let (asked, Some(drag)) = step else { continue };
        preview_work_since_last_ask();
        let dragged = run(&mut a.s, ADD, p.clone());
        measured.push(preview_work_since_last_ask()[2]);
        let placed = run(&mut a.s, ADD, asked);
        let (_, moved) = drag_to(&mut a.s, &placed, drag);
        for field in ["offset_mm", "text"] {
            assert_eq!(dragged["record"][field], moved["record"][field], "{p}: {field}");
        }
    }
    assert_eq!(measured, vec![2; measured.len()], "the views measured for each dragged dimension");
}

/// A Dimension tool's preview, asked for at every step of the pointer, takes its view's lines and the boxes
/// of the views beside it from what the page last drew (#32755): once the page is drawn, neither the
/// preview nor its snaps draw a view, for a part and for a design of placed components alike, and both
/// are what a session whose page was never drawn works out by drawing its views. A view the page would
/// draw otherwise now is still drawn.
#[test]
fn a_dimensions_preview_draws_no_view_its_page_has_drawn() {
    use crate::drawing_scene::VIEWS_DRAWN_ALONE;
    for assembly in [false, true] {
        let (mut s, front, others) = the_block_beside(&[(NamedView::Top, [200.0, 195.0])]);
        if assembly {
            run(&mut s, "component.create", json!({"name": "Bracket"}));
            run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [0, 0, 40], "operation": "new"}));
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        let first = ids::encode(s.drawing("test").unwrap().sheets[0].id);
        let kinds = [
            json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}}),
            json!({"linear": {"a": [0.0, 0.0, 20.0], "b": [60.0, 0.0, 20.0], "direction": "horizontal"}}),
        ];
        let at = |kind: &Value, offset: f64| json!({"view": ids::encode(front), "kind": kind, "offset_mm": offset});
        let steps: Vec<Value> = kinds.iter().flat_map(|kind| [8.0, 10.0, 23.0].map(|offset| at(kind, offset))).collect();
        VIEWS_DRAWN_ALONE.take();
        let by_drawing = previews_and_snaps_at_steps(&s, &steps);
        assert!(VIEWS_DRAWN_ALONE.take() >= steps.len(), "with no page drawn each preview draws its view");
        run(&mut s, "drawing.scene", json!({"sheet": first}));
        VIEWS_DRAWN_ALONE.take();
        assert_tool_shows_the_same_at_steps(&s, &steps, &by_drawing, &format!("assembly {assembly}, from the page"));
        assert_eq!(VIEWS_DRAWN_ALONE.take(), 0, "assembly {assembly}: a preview drew a view the page has");
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(others[0]), "set": {"scale": "1:4"}}));
        VIEWS_DRAWN_ALONE.take();
        previews_and_snaps_at_steps(&s, &steps);
        assert!(VIEWS_DRAWN_ALONE.take() > 0, "assembly {assembly}: a view changed since the page drew it is drawn");
    }
}

/// An ordinate set is laid out among the views of its own sheet, so a view on another sheet leaves it
/// as it is: the drawing's standing, which reads every sheet's views at once, still has it current.
#[test]
fn an_ordinate_set_kept_off_its_sheets_views_stays_current_beside_another_sheet() {
    let (mut s, front, _) = the_block_beside(&[(NamedView::Top, [200.0, 195.0])]);
    let kind = json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}});
    let set = run(&mut s, ADD, json!({"view": ids::encode(front), "kind": kind, "offset_mm": 10.0}));
    let set = ids::decode(set["dimension"].as_str().unwrap()).unwrap();
    let first = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let stale = |s: &mut Session| {
        let d = s.drawing("test").unwrap().clone();
        crate::drawing_scene::standing(s, &d).annotations
    };
    run(&mut s, "drawing.scene", json!({"sheet": first}));
    assert!(!stale(&mut s).contains(&set), "the set is out of date on its own sheet");
    let other = run(&mut s, "drawing.sheet.add", json!({"name": "Other"}))["sheet"].clone();
    run(&mut s, "drawing.view.base", json!({"sheet": other, "view": "right", "scale": "1:1", "position_mm": [200, 150]}));
    run(&mut s, "drawing.scene", json!({"sheet": other}));
    run(&mut s, "drawing.scene", json!({"sheet": first}));
    assert!(!stale(&mut s).contains(&set), "a view on another sheet put the set out of date");
}

/// A set moved to keep off another view never leaves the paper: where no place on it is clear, it stays
/// where it was and Check Drawing lists the view it is over. The block from the front 15 mm above the
/// paper's bottom edge, with its top view 15 mm above it: 10 below, the set's numbers would run off the
/// paper, and nearer above they still reach into the top view, so it stays 10 above.
#[test]
fn an_ordinate_set_kept_off_another_view_never_leaves_the_paper() {
    let (mut s, front, others) = the_block_beside(&[(NamedView::Top, [200.0, 70.0])]);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [200.0, 25.0]}}}));
    let kind = json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}});
    let set = run(&mut s, ADD, json!({"view": ids::encode(front), "kind": kind, "offset_mm": 10.0}));
    let sheet = sheet_now(&s);
    let (block, top) = (view_boundary(&sheet, front), view_boundary(&sheet, others[0]));
    assert!((block.min.y - 15.0).abs() < 1e-6 && (top.min.y - block.max.y - 15.0).abs() < 1e-6, "{block:?} {top:?}");
    let size = s.drawing("test").unwrap().sheets[0].sheet.size_mm().unwrap();
    let paper = Aabb2 { min: Vec2::ZERO, max: size };
    let drawn = drawn_box(&sheet, &set);
    assert!(paper.contains(drawn.min) && paper.contains(drawn.max), "the set {drawn:?} leaves the paper {paper:?}");
    let (leaders, _) = leaders_by_the_outline(&sheet, &set);
    assert_eq!(leaders.len(), 2, "{leaders:?}");
    for (start, _, _, end) in &leaders {
        assert!((start.y - (block.max.y + GAP_MM)).abs() < 1e-6 && (end.y - (block.max.y + 10.0)).abs() < 1e-6, "{start:?} to {end:?}");
    }
    let check = run(&mut s, "drawing.check", json!({}));
    let findings = check["findings"].as_array().cloned().unwrap_or_default();
    assert!(findings.iter().all(|f| f["kind"] != "outside_sheet"), "{check}");
    let over: Vec<_> = findings.iter().filter(|f| f["kind"] == "overlapping_views").map(|f| f["object"]["id"].clone()).collect();
    assert_eq!(over, [set["dimension"].clone()], "{check}");
}

/// A set stays inside its sheet's drawing space, not only on the paper: ISO 5457 and ASME Y14.1 keep the
/// drawing inside the border, as a view is held ([`crate::drawing_view::Room`]). The block from the
/// front 28 mm above the paper's bottom edge, 18 above the border: a set along its bottom corners, 10
/// below, would stay on the paper but run its numbers past the border into the margin. It goes 10 above
/// instead, where the drawing space holds it, and stays clear of the title block.
#[test]
fn an_ordinate_set_keeps_inside_the_border_not_only_on_the_paper() {
    let (mut s, front, _) = the_block_beside(&[]);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [120.0, 38.0]}}}));
    let kind = json!({"ordinate": {"origin": [0.0, 0.0, 0.0], "targets": [[60.0, 0.0, 0.0]], "direction": "horizontal"}});
    let set = run(&mut s, ADD, json!({"view": ids::encode(front), "kind": kind, "offset_mm": -10.0}));
    let sheet = sheet_now(&s);
    let block = view_boundary(&sheet, front);
    assert!((block.min.y - 28.0).abs() < 1e-6, "{block:?}");
    let d = s.drawing("test").unwrap().clone();
    let room = crate::drawing_view::Room::on(&d.sheets[0], "test").unwrap();
    assert!(room.space.min.y > 0.0 && room.space.min.y < block.min.y, "the border lies between the paper's edge and the block: {room:?}");
    let drawn = drawn_box(&sheet, &set);
    assert!(room.holds(&drawn), "the set {drawn:?} leaves the drawing space {room:?}");
    let (leaders, _) = leaders_by_the_outline(&sheet, &set);
    assert_eq!(leaders.len(), 2, "{leaders:?}");
    for (start, _, _, end) in &leaders {
        assert!((start.y - (block.max.y + GAP_MM)).abs() < 1e-6 && (end.y - (block.max.y + 10.0)).abs() < 1e-6, "{start:?} to {end:?}");
    }
    let check = run(&mut s, "drawing.check", json!({}));
    let findings = check["findings"].as_array().cloned().unwrap_or_default();
    assert!(findings.iter().all(|f| f["kind"] != "outside_sheet"), "{check}");
}

/// Where no place keeps a set off the views round its own, it stays where it was and Check Drawing lists
/// it over the view it overlaps. The block from the front, with views 8 mm above it (from the top) and
/// below it (from the bottom): 10 out on either side its line runs inside one, and even at 7 out (the
/// nearest it comes) its numbers reach into it. The set stays 10 above, and is listed over the top view.
#[test]
fn an_ordinate_set_with_no_place_clear_of_the_views_round_it_is_listed_over_one() {
    let (mut s, front, others) = the_block_beside(&[(NamedView::Top, [200.0, 188.0]), (NamedView::Bottom, [200.0, 112.0])]);
    let kind = json!({"ordinate": {"origin": [0.0, 0.0, 20.0], "targets": [[60.0, 0.0, 20.0]], "direction": "horizontal"}});
    let set = run(&mut s, ADD, json!({"view": ids::encode(front), "kind": kind, "offset_mm": 10.0}));
    let sheet = sheet_now(&s);
    let (block, top, bottom) = (view_boundary(&sheet, front), view_boundary(&sheet, others[0]), view_boundary(&sheet, others[1]));
    assert!((top.min.y - block.max.y - 8.0).abs() < 1e-6 && (block.min.y - bottom.max.y - 8.0).abs() < 1e-6, "{top:?} {block:?} {bottom:?}");
    let (leaders, _) = leaders_by_the_outline(&sheet, &set);
    assert_eq!(leaders.len(), 2, "{leaders:?}");
    for (start, _, _, end) in &leaders {
        assert!((start.y - (block.max.y + GAP_MM)).abs() < 1e-6 && (end.y - (block.max.y + 10.0)).abs() < 1e-6, "{start:?} to {end:?}");
    }
    let check = run(&mut s, "drawing.check", json!({}));
    let findings = check["findings"].as_array().cloned().unwrap_or_default();
    let over: Vec<_> = findings.iter().filter(|f| f["kind"] == "overlapping_views").collect();
    let listed = json!({"kind": "overlapping_views", "sheet": ids::encode(s.drawing("test").unwrap().sheets[0].id),
        "object": {"kind": "dimension", "id": set["dimension"]}, "why": format!("it is drawn over views: {}", ids::encode(others[0]))});
    assert_eq!(over, [&listed], "{check}");
}

/// A model edit that moves a target before its origin, or into line with it, leaves the set in the
/// drawing, unmeasurable and saying why, never a panic, and Check Drawing lists it with the same
/// why; moved on, it reads again.
#[test]
fn a_model_edit_can_make_a_baseline_set_unmeasurable() {
    let (mut s, view) = front_view();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    for (name, x, z) in [("Origin", 10, 15), ("Far", 60, 15), ("Moved", 30, 5)] {
        let cut = json!({"radius": 3, "height": 42, "base": [x, -1, z], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": name});
        run(&mut s, "solid.cylinder", cut);
    }
    run(&mut s, "drawing.open", drawing.clone());
    let hole = |x: f64, z: f64| json!({"centre": {"body": "Box", "index": round_index(&s, [x, 0.0, z], 3.0)}});
    let kind = json!({"baseline": {"origin": hole(10.0, 15.0), "targets": [hole(30.0, 5.0), hole(60.0, 15.0)], "direction": "horizontal"}});
    let id = add(&mut s, view, kind)["dimension"].clone();
    let moved_to = |s: &mut Session, x: i32| {
        run(s, "drawing.close", json!({}));
        run(s, "timeline.edit", json!({"feature": "Moved", "set": {"base": [x, -1, 5]}}));
        run(s, "drawing.open", drawing.clone());
        run(s, INSPECT, json!({"dimension": id}))
    };
    for (x, why) in [(5, "a target lies before its origin along the line"), (10, "a target in line with its origin has no distance to dimension")] {
        let read = moved_to(&mut s, x);
        assert_eq!((read["status"].as_str(), read["why"].as_str()), (Some("unmeasurable"), Some(why)), "x = {x}: {read}");
        s.doc.drawings.iter().for_each(|d| d.validate().unwrap());
        // Check Drawing lists it, with the same why.
        let check = run(&mut s, "drawing.check", json!({}));
        let findings = check["findings"].as_array().cloned().unwrap_or_default();
        let listed = findings.iter().find(|f| f["object"]["id"] == id).unwrap_or_else(|| panic!("x = {x}: {check}"));
        let seen = (listed["kind"].as_str(), listed["object"]["kind"].as_str(), listed["why"].as_str());
        assert_eq!(seen, (Some("unmeasurable"), Some("dimension"), Some(why)), "x = {x}: {check}");
    }
    let read = moved_to(&mut s, 40);
    let values = read["members"].as_array().unwrap().iter().map(|m| m["value"].as_f64().unwrap()).collect::<Vec<_>>();
    assert_eq!(read["status"].as_str(), Some("ok"), "{read}");
    assert!(values.iter().zip([30.0, 50.0]).all(|(v, x)| (v - x).abs() < 1e-9) && values.len() == 2, "{values:?}");

    // Its origin's hole deleted, then a target's: each lost, and each repaired by its slot.
    let values = |reply: &Value| reply["members"].as_array().unwrap().iter().map(|m| m["value"].as_f64().unwrap()).collect::<Vec<_>>();
    for (feature, slot, corner, read) in [("Origin", json!("origin"), [0, 0, 0], [40.0, 60.0]), ("Far", json!(1), [80, 0, 0], [40.0, 80.0])] {
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "timeline.delete", json!({"feature": feature}));
        run(&mut s, "drawing.open", drawing.clone());
        assert_eq!(run(&mut s, INSPECT, json!({"dimension": id}))["status"], "lost", "{feature}");
        let repaired = run(&mut s, REPAIR, json!({"dimension": id, "slot": slot, "pick": {"corner": corner}}));
        assert_eq!(repaired["status"], "ok", "{repaired}");
        assert!(values(&repaired).iter().zip(read).all(|(v, x)| (v - x).abs() < 1e-9), "{feature}: {repaired}");
    }
}

/// A cylinder's diameter is read between its silhouettes: a boss of radius 5 along X on the box's
/// right face, seen side on from the front, reads Ø10.00, picked by a point on it or by its body
/// and index, and saved by its face's name; it takes no settings. A flat face, a fillet's quarter
/// round (one of its silhouettes isn't on it) and a hole the view sees end-on are refused, with
/// the drawing unchanged.
#[test]
fn a_cylinders_diameter_is_read_between_its_silhouettes() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [80, 20, 15], "axis": "X", "operation": "join", "targets": ["Box"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 30]], "radius": 4, "body": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 42, "base": [20, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    // 30° round from the boss's top, away from where its two half faces meet.
    let on_boss = [90.0, 22.5, 15.0 + 5.0 * 30f64.to_radians().det_cos()];
    let boss = add(&mut s, view, json!({"cylinder": {"face": on_boss}}));
    reads(&boss, 10.0, "⌀10.00");
    assert_eq!((boss["exact"].clone(), boss["foreshortened"].clone()), (json!(true), json!(false)), "{boss}");
    let saved = boss["record"]["kind"]["cylinder"]["face"].clone();
    assert!(saved["body"] == "Box" && saved["name"].as_str().is_some_and(|n| !n.is_empty()), "{saved}");
    let index = {
        let state = s.model.state();
        solidcraft_doc::appearance::face_index_at(state.body("Box").unwrap(), Vec3::from(on_boss)).unwrap()
    };
    let by_index = add(&mut s, view, json!({"cylinder": {"face": {"body": "Box", "index": index}}}));
    assert_eq!(by_index["record"]["kind"], boss["record"]["kind"]);
    let id = boss["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for (set, why) in [
        (json!({"direction": "horizontal"}), "a cylinder's diameter has no direction, reading or side"),
        (json!({"reading": "true"}), "a cylinder's diameter has no direction, reading or side"),
        (json!({"diameter": false}), "`diameter` is a radial dimension's"),
    ] {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    let v = ids::encode(view);
    let cylinder = |face: Value| json!({"view": v, "kind": {"cylinder": {"face": face}}});
    let on_fillet = [40.0, 4.0 - 4.0 * 45f64.to_radians().det_cos(), 26.0 + 4.0 * 45f64.to_radians().det_sin()];
    let cases = [
        (cylinder(json!([40, 0, 10])), "isn't a cylinder"),
        (cylinder(json!(on_fillet)), "isn't a whole cylinder in this view"),
        (cylinder(json!([23, 20, 15])), "the cylinder is seen end-on in this view"),
        (cylinder(json!([200, 200, 200])), "no face at [200, 200, 200]"),
        (cylinder(json!({"body": "Box", "index": 9999})), "body `Box` has no face 10000 (index 9999)"),
        (cylinder(json!({"body": "Box"})), "a face is a point on it"),
        (cylinder(json!({"body": 7, "index": 0})), "a face's `body` is its name"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A sphere's size, as ISO 129-1 writes it: a ball of radius 10 is a whole sphere, so it reads
/// SØ20.00, picked by a point on it or by its body and index, and saved by its face's name. A ball
/// of radius 10 on the end of a Ø16 rod is part of a sphere, so it reads SR10.00. It takes no settings. A flat face is
/// refused, and a sphere named as a cylinder keeps the cylinder's own words, with the drawing
/// unchanged.
#[test]
fn a_spheres_size_is_its_diameter_when_whole_and_its_radius_when_part() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [140, 20, 15], "operation": "new", "body_name": "Ball"}));
    // Not the rod's own radius: a ball as wide as its rod meets it along a tangent.
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [-60, 20, 15], "axis": "X", "operation": "new", "body_name": "Rod"}));
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [-60, 20, 15], "operation": "join", "targets": ["Rod"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    // Off every pole and seam: 10 from each centre along (±1, -1, 1) / √3.
    let along = 10.0 / 3f64.sqrt();
    let (on_ball, on_dome) = ([140.0 + along, 20.0 - along, 15.0 + along], [-60.0 - along, 20.0 - along, 15.0 + along]);
    let ball = add(&mut s, view, json!({"sphere": {"face": on_ball}}));
    reads(&ball, 20.0, "S⌀20.00");
    let saved = ball["record"]["kind"]["sphere"]["face"].clone();
    assert!(saved["body"] == "Ball" && saved["name"].as_str().is_some_and(|n| !n.is_empty()), "{saved}");
    let index = {
        let state = s.model.state();
        solidcraft_doc::appearance::face_index_at(state.body("Ball").unwrap(), Vec3::from(on_ball)).unwrap()
    };
    let by_index = add(&mut s, view, json!({"sphere": {"face": {"body": "Ball", "index": index}}}));
    assert_eq!(by_index["record"]["kind"], ball["record"]["kind"]);
    reads(&add(&mut s, view, json!({"sphere": {"face": on_dome}})), 10.0, "SR10.00");
    let id = ball["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for (set, why) in [
        (json!({"direction": "horizontal"}), "a sphere's size has no direction, reading or side"),
        (json!({"diameter": true}), "`diameter` is a radial dimension's"),
    ] {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    let v = ids::encode(view);
    let cases = [
        (json!({"view": v, "kind": {"sphere": {"face": [40, 0, 10]}}}), "isn't a sphere"),
        (json!({"view": v, "kind": {"cylinder": {"face": on_ball}}}), "isn't a cylinder"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// #32589: the round of a round part's edge is a piece of a torus, and no dimension read its
/// radius: picked as a cylinder it was refused with "isn't a cylinder". A Ø40 disc 10 high with
/// its top rim rounded 2.5 reads R2.50 on the front view, which is square to its axis: there the
/// round's outline is a quarter circle of radius 2.5 about (ring radius 17.5, 7.5 up). It is
/// saved by its face's name and takes no settings. The same disc with its axis towards the viewer
/// shows the round as a ring, not its radius, and says which view to use; a flat face is no
/// rounded edge; and the round named as a cylinder keeps the cylinder's own words.
#[test]
fn a_rounded_edge_of_a_round_part_reads_its_radius_on_a_side_view() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [300, 20, 0], "axis": "Z", "operation": "new", "body_name": "Disc"}));
    run(&mut s, "solid.fillet", json!({"edges": [[320, 20, 10]], "radius": 2.5}));
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [400, 20, 15], "axis": "Y", "operation": "new", "body_name": "Facing"}));
    run(&mut s, "solid.fillet", json!({"edges": [[420, 30, 15]], "radius": 2.5}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    // Half way round each round's quarter, 45° about the axis from any seam: 17.5 + 2.5 cos 45°
    // from the axis and 7.5 + 2.5 sin 45° along it.
    let (out, up) = ((17.5 + 2.5 * 45f64.to_radians().det_cos()) / 2f64.sqrt(), 7.5 + 2.5 * 45f64.to_radians().det_sin());
    let (on_round, on_facing) = ([300.0 + out, 20.0 - out, up], [400.0 + out, 20.0 + up, 15.0 + out]);
    let round = add(&mut s, view, json!({"torus": {"face": on_round}}));
    reads(&round, 2.5, "R2.50");
    let saved = round["record"]["kind"]["torus"]["face"].clone();
    assert!(saved["body"] == "Disc" && saved["name"].as_str().is_some_and(|n| !n.is_empty()), "{saved}");
    let id = round["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let p = json!({"dimension": id, "set": {"direction": "horizontal"}});
    let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
    assert!(e.contains("a rounded edge's radius has no direction, reading or side"), "{e}");
    let v = ids::encode(view);
    let cases = [
        (json!({"view": v, "kind": {"torus": {"face": on_facing}}}), "only on a view square to its axis"),
        (json!({"view": v, "kind": {"torus": {"face": [40, 0, 10]}}}), "isn't a rounded edge of a round part"),
        (json!({"view": v, "kind": {"cylinder": {"face": on_round}}}), "isn't a cylinder"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// #32589's ticket had the round as the side of a revolved sketch arc, not a fillet: a profile
/// with a quarter arc of radius 2.5 at its outer top corner, revolved about Z into the same Ø40
/// disc 10 high. The arc's face reads R2.50 on the front view just as the fillet's does.
#[test]
fn a_revolved_arcs_round_reads_its_radius_on_a_side_view() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    let turn = 45f64.to_radians();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    // The XZ plane's sketch has its y down the model's Z, so the profile is drawn below its x axis.
    run(&mut s, "sketch.line", json!({"points": [[17.5, -10], [0, -10], [0, 0], [20, 0], [20, -7.5]]}));
    let through = [17.5 + 2.5 * turn.det_cos(), 7.5 + 2.5 * turn.det_sin()];
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, -7.5], "end": [17.5, -10], "through": [through[0], -through[1]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Turned"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    // Half way round the arc, 45° about the axis from the profile's plane, towards the viewer.
    let out = through[0] / 2f64.sqrt();
    let round = add(&mut s, view, json!({"torus": {"face": [out, -out, through[1]]}}));
    reads(&round, 2.5, "R2.50");
    assert_eq!(round["record"]["kind"]["torus"]["face"]["body"], "Turned", "{round}");
}

/// #34092: a barrel turned from a profile whose side is an arc of radius 50 through (20, 0) and
/// (17.69696, ±15), its centre 30 past the axis: the side is a lemon-shaped piece of a torus whose
/// tube is wider than its ring. The front view reads its widest diameter, 40 at z = 0, as its
/// overall width and between the side's tangents picked on either side, saved against the side
/// face by name; its height still reads 30 between its flat ends. A view that leans to the axis
/// isn't square to the torus, so its tangents there aren't asked.
#[test]
fn a_barrels_widest_diameter_reads_between_its_curved_sides_tangents() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -15], [17.69696, -15]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [17.69696, -15], "through": [20, 0], "end": [17.69696, 15]}));
    run(&mut s, "sketch.line", json!({"points": [[17.69696, 15], [0, 15], [0, -15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Barrel"}));
    let (mut s, view) = drawn_from_the_front(s);
    let width = add(&mut s, view, json!({"overall": {"body": "Barrel"}}));
    reads(&width, 40.0, "40.00");
    let saved = &width["record"]["kind"]["faces"];
    assert!(saved["a"]["body"] == "Barrel" && saved["a"]["name"] == saved["b"]["name"] && saved["direction"] == "horizontal", "{saved}");
    let picked = add(&mut s, view, json!({"faces": {"a": [-20, 0, 0], "b": [20, 0, 0], "direction": "horizontal"}}));
    reads(&picked, 40.0, "40.00");
    assert_eq!(picked["record"]["kind"], width["record"]["kind"]);
    reads(&add(&mut s, view, json!({"overall": {"body": "Barrel", "direction": "vertical"}})), 30.0, "30.00");
}

/// A round cut away on one side: the Ø40 disc with its top rim rounded 2.5, then everything left
/// of its axis above the round's start (z 7.5) cut off. The tube's circle on the left has no
/// torus on it any more, though its middle still lies on the body, at the disc's side: the
/// radius is drawn on the quarter arc that is left, on the right, 35 mm and more from where it
/// was drawn on the whole round.
#[test]
fn a_round_cut_away_on_one_side_reads_its_radius_on_the_side_that_is_left() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [300, 20, 0], "axis": "Z", "operation": "new", "body_name": "Disc"}));
    run(&mut s, "solid.fillet", json!({"edges": [[320, 20, 10]], "radius": 2.5}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let (out, up) = ((17.5 + 2.5 * 45f64.to_radians().det_cos()) / 2f64.sqrt(), 7.5 + 2.5 * 45f64.to_radians().det_sin());
    let whole = add(&mut s, view, json!({"torus": {"face": [300.0 + out, 20.0 - out, up]}}));
    reads(&whole, 2.5, "R2.50");
    let tip = |reply: &Value| reply["layout"]["arrows"][0]["tip"][0].as_f64().unwrap_or_else(|| panic!("no arrow: {reply}"));
    let id = whole["dimension"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"corner": [270, -10, 7.5], "length": 30, "width": 60, "height": 5, "operation": "cut", "targets": ["Disc"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let half = run(&mut s, "drawing.dimension.inspect", json!({"dimension": id}));
    reads(&half, 2.5, "R2.50");
    // The arrow is on the right arc: the arcs' nearest points are 35 mm apart at 1:1.
    assert!(tip(&half) - tip(&whole) > 35.0 - 1e-6, "{} then {}", tip(&whole), tip(&half));
}

/// The edge an outline traces (#33716): a fillet seen square and a torus seen along its axis draw
/// their outline where a tangent edge runs, and that edge is named; a whole cylinder's outline runs
/// along none.
#[test]
fn an_outline_of_a_blend_traces_an_edge_and_a_whole_cylinders_none() {
    // The outline line of `make`'s part nearest `at` in a 1:1 view, the edge it traces there, and
    // the radius or length that edge measures.
    let traced = |make: &[(&str, Value)], look: &str, at: Vec2, kind: &str| -> Option<f64> {
        let mut s = Session::default();
        for (command, params) in make {
            run(&mut s, command, params.clone());
        }
        run(&mut s, "drawing.create", json!({}));
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": look, "scale": "1:1", "position_mm": [200, 150]}));
        let sheet = s.doc.drawings[0].sheets[0].id;
        let view = s.doc.drawings[0].views[0].id;
        let hit = crate::drawing_scene::line_at(&mut s, sheet, at, 0.5).unwrap().unwrap_or_else(|| panic!("nothing at {at:?}"));
        let solidcraft_kernel::hlr::Source::Silhouette { face } = hit.source else { panic!("an outline at {at:?}: {hit:?}") };
        let index = super::traced_edge(&s, view, &hit.body.body, face, &hit.body.path, &hit.path, at, false)?;
        let edge = json!({"body": hit.body.body, "index": index, "path": hit.body.path});
        let kind = if kind == "radial" { json!({"radial": {"edge": edge}}) } else { json!({"length": {"edge": edge}}) };
        let added = run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(view), "kind": kind}));
        added["value"].as_f64()
    };
    // A 40 x 20 plate, its +y top edge filleted: the outline at the top of its view from above.
    let plate = [
        ("solid.box", json!({"length": 40, "width": 20, "height": 8, "corner": [0, -10, 0], "body_name": "Plate"})),
        ("solid.fillet", json!({"edges": [[20, 10, 8]], "radius": 2, "tangent_chain": false})),
    ];
    let value = traced(&plate, "top", Vec2::new(210.0, 160.0), "length").unwrap();
    assert!((value - 40.0).abs() < 1e-6, "{value}");
    // A disc with its top rim filleted: the outline is the rim where the torus runs into the side.
    let disc = [
        ("solid.cylinder", json!({"radius": 10, "height": 6, "base": [0, 0, 0], "axis": "Z", "body_name": "Disc"})),
        ("solid.fillet", json!({"edges": [[10, 0, 6]], "radius": 2, "tangent_chain": false})),
    ];
    let value = traced(&disc, "top", Vec2::new(190.0, 150.0), "radial").unwrap();
    assert!((value - 20.0).abs() < 1e-6, "Ø: {value}");
    // A rod seen side on: its outline lines run between its rims, along no edge.
    let rod = [("solid.cylinder", json!({"radius": 6, "height": 40, "base": [0, 0, 0], "axis": "X", "body_name": "Rod"}))];
    assert_eq!(traced(&rod, "front", Vec2::new(200.0, 156.0), "length"), None);
}

/// A cone's included angle, between its two silhouettes: a Ø20 pin's top rim chamfered 2 across
/// and 2 down is a cone of half-angle 45°, so the front view, whose plane holds its axis, reads
/// 90.00°, with the 2 decimals every dimension starts with, saved by its face's name. Chamfered 1 across and 3 down it reads 2·atan(1/3), 36.87°;
/// 3 across and 1 down, 2·atan(3), 143.13°. It takes no settings. A flat face is refused, and a
/// cone named as a cylinder keeps the cylinder's own words, with the drawing unchanged.
/// The outline a view draws of a curved face, read for the Dimension tool (#27328): on the Sample
/// Plate's front view, a rounded corner (a fillet's quarter round) shows only its outer
/// silhouette, the boss both of its. Between the two corners both silhouettes are far; from a
/// corner to the boss's left side, the corner's far and the boss's near. Picks that name nothing,
/// or a point that isn't a number, read nothing and never panic.
#[test]
fn an_outline_on_the_sheet_reads_its_cylinder_and_side() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]}));
    let view = ids::decode(view["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    // At 1:1 the part's box (x 0..80, z 0..22) is centred on (200, 150).
    let mut outline_at = |at: Vec2| {
        let hit = crate::drawing_scene::line_at(&mut s, sheet, at, 1.0).unwrap().unwrap_or_else(|| panic!("nothing at {at:?}"));
        let solidcraft_kernel::hlr::Source::Silhouette { face } = hit.source else { panic!("not an outline at {at:?}: {:?}", hit.source) };
        (face, outline(&s, view, &hit.body.body, face, &hit.body.path, at).unwrap_or_else(|| panic!("no outline at {at:?}")))
    };
    let ((left_face, left), (_, right), (_, boss)) =
        (outline_at(Vec2::new(160.0, 143.0)), outline_at(Vec2::new(240.0, 143.0)), outline_at(Vec2::new(188.0, 155.0)));
    assert!(!left.whole() && !right.whole() && boss.whole(), "{left:?} {right:?} {boss:?}");
    use SilhouetteSide::{Far, Near};
    assert_eq!(left.sides(&right), Some([Far, Far]));
    assert_eq!(right.sides(&left), Some([Far, Far]));
    assert_eq!(left.sides(&boss), Some([Far, Near]));
    // On one axis the sides are named by the way across it (as two walls of a bore are), so an outline
    // with itself is near one way and far the other: one line, no distance apart.
    let [a, b] = left.sides(&left).expect("an outline with itself names its sides");
    assert_ne!(a, b, "one silhouette with itself");

    let at = Vec2::new(160.0, 143.0);
    for (body, face, path, at) in [
        ("Plate", 100_000, &[][..], at),
        ("Nothing", left_face, &[][..], at),
        ("Plate", left_face, &[7u64][..], at),
        ("Plate", left_face, &[][..], Vec2::new(f64::NAN, f64::INFINITY)),
    ] {
        let read = outline(&s, view, body, face, path, at);
        assert!(read.is_none() || at.x.is_nan(), "{body} {face} {path:?}: {read:?}");
    }
    assert_eq!(outline(&s, view + 1, "Plate", left_face, &[], at), None, "no such view");
}

/// The side a picked outline is on is told however close a cylinder's two outlines are on paper:
/// two pins of 1 mm radius, 1 m apart, at 1:100, each drawn as two lines 0.02 mm apart.
#[test]
fn an_outline_of_a_tiny_cylinder_is_the_side_picked() {
    let mut s = Session::default();
    for (name, x) in [("Left", 0), ("Right", 1000)] {
        run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 500, "base": [x, 0, 0], "operation": "new", "body_name": name}));
    }
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:100", "position_mm": [200, 150]}));
    let view = ids::decode(view["view"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    // The box's middle (500, 250) is at (200, 150), so the pins' axes are at x = 195 and 205.
    let mut face_at = |x: f64| {
        let hit = crate::drawing_scene::line_at(&mut s, sheet, Vec2::new(x, 150.0), 0.5).unwrap().unwrap();
        let solidcraft_kernel::hlr::Source::Silhouette { face } = hit.source else { panic!("not an outline: {:?}", hit.source) };
        (hit.body.body, face)
    };
    let pins = [face_at(195.0), face_at(205.0)];
    let at = |pin: usize, x: f64| outline(&s, view, &pins[pin].0, pins[pin].1, &[], Vec2::new(x, 150.0)).unwrap();
    use SilhouetteSide::{Far, Near};
    for (a, side_a) in [(194.99, Far), (195.01, Near)] {
        for (b, side_b) in [(204.99, Near), (205.01, Far)] {
            assert_eq!(at(0, a).sides(&at(1, b)), Some([side_a, side_b]), "{a} {b}");
        }
    }
}

#[test]
fn a_cones_angle_is_read_between_its_silhouettes() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    // A point halfway down each chamfer, an eighth of a turn round from the front.
    let pin = |s: &mut Session, x: f64, name: &str, across: f64, down: f64| {
        let base = json!({"radius": 10, "height": 20, "base": [x, 20, 0], "axis": "Z", "operation": "new", "body_name": name});
        run(s, "solid.cylinder", base);
        run(s, "solid.chamfer", json!({"edges": [[x + 10.0, 20, 20]], "distance": across, "distance2": down, "body": name}));
        let (r, turn) = (10.0 - across / 2.0, -std::f64::consts::FRAC_PI_4);
        [x + r * turn.det_cos(), 20.0 + r * turn.det_sin(), 20.0 - down / 2.0]
    };
    let (even, steep, flat) = (pin(&mut s, 140.0, "Even", 2.0, 2.0), pin(&mut s, 180.0, "Steep", 1.0, 3.0), pin(&mut s, 220.0, "Flat", 3.0, 1.0));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let reads_near = |reply: &Value, degrees: f64, text: &str| {
        assert_eq!((reply["status"].as_str(), reply["text"].as_str()), (Some("ok"), Some(text)), "{reply}");
        assert!((reply["value"].as_f64().unwrap() - degrees).abs() < 1e-6 && reply["foreshortened"] != json!(true), "{reply}");
    };
    let square = add(&mut s, view, json!({"cone": {"face": even}}));
    reads_near(&square, 90.0, "90.00°");
    let saved = square["record"]["kind"]["cone"]["face"].clone();
    assert!(saved["body"] == "Even" && saved["name"].as_str().is_some_and(|n| !n.is_empty()), "{saved}");
    reads_near(&add(&mut s, view, json!({"cone": {"face": steep}})), 2.0 * (1f64 / 3.0).det_atan().to_degrees(), "36.87°");
    reads_near(&add(&mut s, view, json!({"cone": {"face": flat}})), 2.0 * 3f64.det_atan().to_degrees(), "143.13°");
    let id = square["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let p = json!({"dimension": id, "set": {"direction": "horizontal"}});
    let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
    assert!(e.contains("a cone's angle has no direction, reading or side"), "{e}");
    let v = ids::encode(view);
    let cases = [
        (json!({"view": v, "kind": {"cone": {"face": [40, 0, 10]}}}), "isn't a cone"),
        (json!({"view": v, "kind": {"cylinder": {"face": even}}}), "isn't a cylinder"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// Two bosses along X on the box's right face, radius 5 at z = 15 and radius 3 at z = 25, in the
/// front view: near to near 2, near to far 8, far to near 12 and far to far 18, saved by each
/// face's name and side; up the view the same. Two faces of one boss make its Ø10, which takes no
/// direction. Its edit takes a direction only. Refused, with the drawing unchanged: a flat face, a
/// fillet's quarter round on the side its silhouette isn't on, a hole seen end-on, and a side that
/// is neither near nor far.
#[test]
fn two_cylinders_read_between_the_silhouettes_given() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    for (radius, z) in [(5, 15), (3, 25)] {
        let boss = json!({"radius": radius, "height": 20, "base": [80, 20, z], "axis": "X", "operation": "join", "targets": ["Box"]});
        run(&mut s, "solid.cylinder", boss);
    }
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 30]], "radius": 4, "body": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 42, "base": [20, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    // Each 30° round from its boss's top, away from where its two half faces meet.
    let on = |r: f64, z: f64| json!([90.0, 20.0 + r * 30f64.to_radians().det_sin(), z + r * 30f64.to_radians().det_cos()]);
    let (big, small) = (on(5.0, 15.0), on(3.0, 25.0));
    let between = |a: &str, b: &str| json!({"silhouettes": {"a": {"face": big, "side": a}, "b": {"face": small, "side": b}}});
    for (a, b, value) in [("near", "near", 2.0), ("near", "far", 8.0), ("far", "near", 12.0), ("far", "far", 18.0)] {
        let added = add(&mut s, view, between(a, b));
        reads(&added, value, &format!("{value:.2}"));
        assert_eq!((added["exact"].clone(), added["foreshortened"].clone()), (json!(true), json!(false)), "{added}");
        let saved = &added["record"]["kind"]["silhouettes"];
        assert!(saved["a"]["side"] == a && saved["b"]["side"] == b && saved["direction"] == "aligned", "{saved}");
        assert_eq!(saved["a"]["face"]["body"], "Box", "{saved}");
        let up = edit(&mut s, &added["dimension"], json!({"direction": "vertical"}));
        assert_eq!(up["changed"], json!(["direction"]), "{up}");
        reads(&run(&mut s, INSPECT, json!({"dimension": added["dimension"]})), value, &format!("{value:.2}"));
    }
    let other_half = on(-5.0, 15.0);
    let one = add(&mut s, view, json!({"silhouettes": {"a": {"face": big, "side": "near"}, "b": {"face": other_half, "side": "far"}}}));
    reads(&one, 10.0, "⌀10.00");
    assert!(one["record"]["kind"]["cylinder"]["face"]["name"].is_string(), "{one}");
    let id = add(&mut s, view, between("near", "near"))["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let e = s.execute(EDIT, &json!({"dimension": id, "set": {"reading": "true"}})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("only `direction`"), "{e}");
    let v = ids::encode(view);
    let with =
        |b: Value, side: &str| json!({"view": v, "kind": {"silhouettes": {"a": {"face": big, "side": "near"}, "b": {"face": b, "side": side}}}});
    let on_fillet = [40.0, 4.0 - 4.0 * 45f64.to_radians().det_cos(), 26.0 + 4.0 * 45f64.to_radians().det_sin()];
    let halves = json!({"view": v, "kind": {"silhouettes": {"a": {"face": big, "side": "near"}, "b": {"face": other_half, "side": "far"},
        "direction": "vertical"}}});
    let cases = [
        (halves, "takes no direction"),
        (with(json!([40, 0, 10]), "near"), "isn't a cylinder"),
        (with(json!(on_fillet), "near"), "near silhouette in this view isn't on it"),
        (with(json!([23, 20, 15]), "near"), "the cylinder is seen end-on in this view"),
        (with(small.clone(), "left"), "unknown variant `left`"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A dimension whose edge is filleted away has no value, and gives the one it last read this
/// session as its last good value.
#[test]
fn a_dimension_that_cant_be_measured_gives_its_last_good_value() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    reads(&added, 80.0, "80.00");
    assert!(added.get("last_good").is_none(), "measured now: {added}");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.fillet", json!({"body": "Box", "radius": 5, "edges": [[40, 0, 30]]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert!(read.get("value").is_none() && read["status"] != json!("ok"), "{read}");
    assert_eq!(read["last_good"], json!(80.0), "{read}");
    // A read isn't in the document: a session on it, with no file in between, has none.
    let mut fresh = Session::new((*s.doc).clone());
    run(&mut fresh, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    assert!(run(&mut fresh, INSPECT, json!({"dimension": added["dimension"]})).get("last_good").is_none());
}

/// The public #24224 plate and boss, with the boss at the given x and a front view centred on (200, 150).
fn unequal_width_faces(scale: &str, boss_x: f64) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":80, "width":50, "height":8, "body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"diameter":24, "height":14, "base":[boss_x,25,8], "operation":"join", "targets":["Plate"]}));
    let (mut s, view) = drawn_from_the_front(s);
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(drawing.views.iter_mut().find(|v| v.id == view).unwrap()).settings.scale = Some(scale.parse().unwrap());
    s.doc_mut().put_drawing(Arc::new(drawing));
    (s, view)
}

fn dimension_line_at_x(reply: &Value, x: f64) {
    let lines = layout_lines(reply, "dimension_lines");
    assert!(!lines.is_empty() && lines.iter().flatten().all(|p| (p.x - x).abs() < 1e-6), "line at {x}: {reply}");
}

#[test]
fn new_face_dimensions_clear_the_farther_end_on_either_side() {
    for (scale, factor) in [("1:1", 1.0), ("2:1", 2.0)] {
        let (mut s, view) = unequal_width_faces(scale, 40.0);
        let kind = |z: i32, reverse: bool| {
            let (a, b) = (json!([5, 5, z]), json!([40, 25, 22]));
            let (a, b) = if reverse { (b, a) } else { (a, b) };
            json!({"faces":{"a":a, "b":b}})
        };
        // Sharing the boss face must not put either line inside the plate. Separating colliding
        // texts is a different layout decision; this correction does not stagger the lines.
        for z in [0, 8] {
            let added = add(&mut s, view, kind(z, false));
            let value = (22 - z) as f64;
            reads(&added, value, &format!("{value:.2}"));
            dimension_line_at_x(&added, 200.0 - 40.0 * factor - 10.0);
        }
        for offset in [10.0, 20.0, -10.0, -20.0, 0.0, -0.0] {
            for reverse in [false, true] {
                let reply = run(&mut s, ADD, json!({"view":ids::encode(view), "kind":kind(8, reverse), "offset_mm":offset}));
                let left = offset >= 0.0;
                let x = 200.0 + if left { -40.0 * factor } else { 40.0 * factor } - offset;
                dimension_line_at_x(&reply, x);
                let extensions = layout_lines(&reply, "extension_lines");
                assert!(
                    extensions.iter().all(|line| {
                        let (a, b) = (line.first().unwrap(), line.last().unwrap());
                        if left { b.x < a.x } else { b.x > a.x }
                    }),
                    "extension lines run outward: {reply}"
                );
            }
        }
        let equal = add(&mut s, view, json!({"faces":{"a":[5,5,0], "b":[5,5,8]}}));
        reads(&equal, 8.0, "8.00");
        dimension_line_at_x(&equal, 200.0 - 40.0 * factor - 10.0);
        assert_eq!(equal["record"]["offset_mm"], json!(10.0), "equal ends need no conversion");
        let overall = add(&mut s, view, json!({"overall":{"body":"Plate", "direction":"vertical"}}));
        reads(&overall, 22.0, "22.00");
        assert!(overall["record"]["kind"]["faces"].is_object());
        dimension_line_at_x(&overall, 200.0 - 40.0 * factor - 10.0);
    }
}

#[test]
fn face_offset_clearance_leaves_saved_and_dragged_placements_alone() {
    let (mut s, view) = unequal_width_faces("2:1", 40.0);
    let kind = json!({"faces":{"a":[5,5,8], "b":[40,25,22]}});
    let request = json!({"view":ids::encode(view), "kind":kind.clone()});
    let drawing = s.drawing("test").unwrap().id;
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let mut dry = request.clone();
    dry["dry_run"] = json!(true);
    let preview = run(&mut s, ADD, dry);
    dimension_line_at_x(&preview, 110.0);
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    let automatic = run(&mut s, ADD, request.clone());
    dimension_line_at_x(&automatic, 110.0);
    assert_eq!(automatic["record"]["offset_mm"], preview["record"]["offset_mm"]);

    // A saved midpoint offset retains its old placement, including a line inside the plate.
    let old = run(&mut s, ADD, request.clone());
    edit(&mut s, &old["dimension"], json!({"offset_mm":10.0}));
    let old = run(&mut s, INSPECT, json!({"dimension":old["dimension"]}));
    let old_x = layout_lines(&old, "dimension_lines")[0][0].x;
    assert!((old_x - 138.0).abs() < 0.1, "legacy midpoint placement: {old}");
    let mut explicit = request.clone();
    explicit["line_through_mm"] = json!([100.0, 150.0]);
    let explicit = run(&mut s, ADD, explicit);
    dimension_line_at_x(&explicit, 100.0);
    let mut text = request;
    text["text_to_mm"] = json!([100.0, 160.0]);
    let text = run(&mut s, ADD, text);
    let centre = layout_boxes(&text)[0].iter().copied().fold(Vec2::ZERO, |a, b| a + b) * 0.25;
    assert!(centre.dist(Vec2::new(100.0, 160.0)) < 1e-6, "{text}");
    let mut moved = Vec::new();
    for x in [102.0, 298.0] {
        let added = add(&mut s, view, kind.clone());
        edit(&mut s, &added["dimension"], json!({"line_through_mm":[x, 150]}));
        let current = run(&mut s, INSPECT, json!({"dimension":added["dimension"]}));
        reads(&current, 14.0, "14.00");
        dimension_line_at_x(&current, x);
        moved.push(current);
    }

    let mut opened = reopened(&mut s, drawing, "unequal-face-placements.sc");
    for saved in [automatic, old, explicit, text].into_iter().chain(moved) {
        let now = run(&mut opened, INSPECT, json!({"dimension":saved["dimension"]}));
        for field in ["kind", "offset_mm", "text"] {
            assert_eq!(now["record"][field], saved["record"][field], "{field}");
        }
        for key in ["dimension_lines", "extension_lines"] {
            assert_eq!(layout_lines(&now, key), layout_lines(&saved, key), "{key}");
        }
    }
}

/// When only the opposite side fits, its own farther end must determine the saved offset.
#[test]
fn an_overall_face_dimension_keeps_its_clearance_when_the_sheet_chooses_the_other_side() {
    let (mut s, view) = unequal_width_faces("2:1", 30.0);
    let room = s.drawing("test").unwrap().sheets[0].drawing_space().unwrap();
    let centre_x = room.min.x + 84.0;
    run(&mut s, "drawing.view.edit", json!({"view":ids::encode(view),"set":{"place":{"at":[centre_x,150.0]}}}));
    let overall_kind = json!({"overall":{"body":"Plate","direction":"vertical"}});
    let asked_left = run(&mut s, ADD, json!({"view":ids::encode(view),"kind":overall_kind.clone(),"offset_mm":10.0}));
    dimension_line_at_x(&asked_left, centre_x - 90.0);
    let automatic = add(&mut s, view, overall_kind);
    reads(&automatic, 22.0, "22.00");
    dimension_line_at_x(&automatic, centre_x + 90.0);
    let left = asked_left["record"]["offset_mm"].as_f64().unwrap();
    let right = automatic["record"]["offset_mm"].as_f64().unwrap();
    assert!(right < -left, "the farther end is farther from the midpoint on the right: {left}, {right}");
}

/// Two flat faces the view sees edge-on: the box's ends read 80 across it and 80 along the view, each
/// saved by its name; an edit takes a direction only. Refused, with the drawing unchanged: a face the
/// view sees face on, one plane, a round face, and a direction along the faces.
#[test]
fn two_flat_faces_read_the_distance_between_them() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 42, "base": [20, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let added = add(&mut s, view, json!({"faces": {"a": [0, 20, 15], "b": [80, 20, 15]}}));
    reads(&added, 80.0, "80.00");
    assert_eq!((added["exact"].clone(), added["foreshortened"].clone()), (json!(true), json!(false)), "{added}");
    let saved = &added["record"]["kind"]["faces"];
    assert!(saved["a"]["body"] == "Box" && saved["b"]["name"].is_string() && saved["direction"] == "aligned", "{saved}");
    let by_index = {
        let state = s.model.state();
        solidcraft_doc::appearance::face_index_at(state.body("Box").unwrap(), Vec3::new(0.0, 20.0, 15.0)).unwrap()
    };
    let same = add(&mut s, view, json!({"faces": {"a": {"body": "Box", "index": by_index}, "b": [80, 20, 15]}}));
    assert_eq!(same["record"]["kind"], added["record"]["kind"]);
    let id = added["dimension"].clone();
    assert_eq!(edit(&mut s, &id, json!({"direction": "horizontal"}))["changed"], json!(["direction"]));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 80.0, "80.00");
    let e = s.execute(EDIT, &json!({"dimension": id, "set": {"reading": "true"}})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("only `direction`"), "{e}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let v = ids::encode(view);
    let faces = |a: Value, b: Value, direction: Value| json!({"view": v, "kind": {"faces": {"a": a, "b": b, "direction": direction}}});
    let cases = [
        (faces(json!([40, 0, 10]), json!([80, 20, 15]), json!("aligned")), "isn't edge-on"),
        (faces(json!([0, 10, 10]), json!([0, 30, 10]), json!("aligned")), "one plane"),
        (faces(json!([23, 20, 15]), json!([80, 20, 15]), json!("aligned")), "isn't flat"),
        (faces(json!([0, 20, 15]), json!([80, 20, 15]), json!("vertical")), "run along the direction"),
        (faces(json!([0, 20, 15]), json!([200, 200, 200]), json!("aligned")), "no face at [200, 200, 200]"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// The front box with its four edges along Y (the corners the front view sees) rounded to R5, drawn:
/// the session and the front view's id.
fn rounded_front_view() -> (Session, u64) {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 20, 0], [80, 20, 0], [0, 20, 30], [80, 20, 30]], "radius": 5, "body": "Box"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    (s, view)
}

/// An overall size reads a body's width or height in the view with its rounded corners included
/// (#20123): the box with R5 corners is 80 wide and 30 high in the front view, where its top edge
/// reads 70. It is saved as the dimension between the two bounding faces, by name, and a missing
/// body or a view with no flat face square to the axis is refused with the drawing unchanged.
#[test]
fn an_overall_size_reads_the_width_of_a_plate_with_rounded_corners() {
    let (mut s, view) = rounded_front_view();
    let top = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    reads(&top, 70.0, "70.00");
    let width = add(&mut s, view, json!({"overall": {"body": "Box"}}));
    reads(&width, 80.0, "80.00");
    assert_eq!((width["exact"].clone(), width["record"]["kind"]["faces"]["direction"].clone()), (json!(true), json!("aligned")), "{width}");
    let height = add(&mut s, view, json!({"overall": {"body": "Box", "direction": "vertical"}}));
    reads(&height, 30.0, "30.00");
    // The same dimension as one picked between the side faces, so it is saved and repaired as that kind.
    let picked = add(&mut s, view, json!({"faces": {"a": [0, 20, 15], "b": [80, 20, 15]}}));
    assert_eq!(width["record"]["kind"], picked["record"]["kind"]);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let v = ids::encode(view);
    for (kind, why) in
        [(json!({"overall": {"body": "Nope"}}), "no body `Nope`"), (json!({"overall": {"body": "Box", "direction": "diagonal"}}), "diagonal")]
    {
        let e = refused(&mut s, json!({"view": v, "kind": kind}));
        assert!(e.contains(why), "{e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// Puts a 20 mm cube into `s` as a mesh, through an STL file in a temporary folder of its own named
/// after `test`: the mesh body's name.
fn insert_mesh_cube(s: &mut Session, test: &str) -> String {
    let dir = std::env::temp_dir().join(format!("solidcraft-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [150, 0, 0], "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    run(s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let state = s.model.state();
    state.bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap()
}

/// A dimension, balloon, centre mark or datum given a mesh body's edge or face by index says that
/// it is a mesh body and that Convert Mesh is the way out, with or without the mesh's path; a name
/// no body has keeps its own message. After Convert Mesh the same pick is taken (#41170).
#[test]
fn a_mesh_bodys_edge_is_refused_as_a_mesh_with_the_way_out() {
    let mut s = Session::default();
    let mesh = insert_mesh_cube(&mut s, "dimension-mesh-edge");
    let placed = s.doc.occurrences.first().map(|o| o.id).unwrap();
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let edge = json!({"body": mesh, "index": 0});
    let said = format!("`{mesh}` is a mesh body, which has no edges or faces to pick; use Convert Mesh to make it a solid first");
    for (id, p) in [
        (ADD, json!({"view": v, "kind": {"length": {"edge": edge}}})),
        (ADD, json!({"view": v, "kind": {"length": {"edge": {"body": mesh, "index": 0, "path": [placed]}}}})),
        (ADD, json!({"view": v, "kind": {"faces": {"a": edge, "b": {"body": mesh, "index": 1}}}})),
        ("drawing.balloon.add", json!({"view": v, "edge": edge, "at": [0, 0]})),
        ("drawing.center_mark.add", json!({"view": v, "edge": edge, "overshoot_mm": 2})),
        ("drawing.gdt.datum.add", json!({"view": v, "controls": {"edge": edge}, "at": [0, 30]})),
    ] {
        let why = s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {id} {p}"));
        assert!(why.contains(&said), "{id} {p}: {why}");
    }
    let overall = refused(&mut s, json!({"view": v, "kind": {"overall": {"body": mesh}}}));
    assert!(overall.contains("mesh body") && overall.contains("use Convert Mesh to make it a solid first"), "{overall}");
    let missing = refused(&mut s, json!({"view": v, "kind": {"length": {"edge": {"body": "Nope", "index": 0}}}}));
    assert!(missing.contains("no body `Nope`") && !missing.contains("mesh"), "{missing}");
    run(&mut s, "mesh.convert", json!({"body": mesh}));
    // The front view shows four of the cube's edges end on; the others can be measured.
    let measured = (0..12).filter(|i| s.execute(ADD, &json!({"view": v, "kind": {"length": {"edge": {"body": mesh, "index": i}}}})).is_ok()).count();
    assert_eq!(measured, 8, "the converted cube's edges can be picked");
}

/// An overall size for a body name that doesn't exist says so and names the bodies there are; for
/// the name of a feature, it says that is a feature; only a mesh body is refused as a mesh (#30345).
#[test]
fn an_overall_size_for_a_missing_body_names_the_bodies_there_are() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "name": "Part1", "body_name": "Box"}));
    let mesh = insert_mesh_cube(&mut s, "overall-mesh");
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let mut refusal = |body: &str| refused(&mut s, json!({"view": v, "kind": {"overall": {"body": body}}}));
    let missing = refusal("Missing1");
    assert!(missing.contains("no body `Missing1`: the bodies are `Box`"), "{missing}");
    assert!(!missing.contains("mesh") && !missing.contains("feature"), "{missing}");
    let feature = refusal("Part1");
    assert!(feature.contains("no body `Part1`: `Part1` is a feature, not a body; the bodies are `Box`"), "{feature}");
    let meshed = refusal(&mesh);
    assert!(meshed.contains(&format!("body `{mesh}` is a mesh body, which has no exact faces to measure")), "{meshed}");
    reads(&add(&mut s, view, json!({"overall": {"body": "Box"}})), 80.0, "80.00");
}

/// A 40 x 30 x 1.5 mm plate, called Box, centred on the origin and turned 45° about Y in the model,
/// with `lobe` (when given) a disc of that radius joined to its +X end first; and a drawing of it,
/// open, with a view along the plate's face normal at 1:1: the session and the view's id.
fn turned_plate(lobe: Option<f64>) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 1.5, "corner": [-20, -15, -0.75], "body_name": "Box"}));
    if let Some(radius) = lobe {
        run(&mut s, "solid.cylinder", json!({"radius": radius, "height": 1.5, "base": [20, 0, -0.75], "operation": "join"}));
    }
    run(&mut s, "solid.move", json!({"bodies": ["Box"], "translate": [0, 0, 0], "axis": [0, 1, 0], "angle": 45}));
    run(&mut s, "drawing.create", json!({}));
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let base = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": {"direction": [r, 0, r], "up": [0, 1, 0]}, "scale": "1:1"}));
    let view = ids::decode(base["view"].as_str().unwrap()).unwrap();
    (s, view)
}

/// An overall size reads a plate turned in the model on a view square to it: the plate turned 45°
/// about Y, drawn along its face normal, is 40 wide and 30 high, as the dimension picked between
/// its end faces reads. Its box in the design's frame reaches 1.5 mm farther along the view's width
/// than its end faces, which refused the width as a rounded side would be. A disc joined to one
/// end reaches 5 mm past it, to its arc's tangent.
#[test]
fn an_overall_size_reads_a_plate_turned_in_the_model_on_a_view_square_to_it() {
    let (mut s, view) = turned_plate(None);
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let picked = add(&mut s, view, json!({"faces": {"a": [-20.0 * r, 0, 20.0 * r], "b": [20.0 * r, 0, -20.0 * r]}}));
    reads(&picked, 40.0, "40.00");
    let width = add(&mut s, view, json!({"overall": {"body": "Box"}}));
    reads(&width, 40.0, "40.00");
    assert_eq!(width["exact"], json!(true), "{width}");
    let height = add(&mut s, view, json!({"overall": {"body": "Box", "direction": "vertical"}}));
    reads(&height, 30.0, "30.00");

    // The disc's arc, seen end-on, bounds it there: 20 + 20 + 5.
    let (mut lobed, view) = turned_plate(Some(5.0));
    let width = add(&mut lobed, view, json!({"overall": {"body": "Box"}}));
    reads(&width, 45.0, "45.00");
}

/// An 80 x 40 x 10 mm plate along X, Y and Z from the origin, called Box, with a disc of radius 20
/// joined at the middle of its +X end (a full-round end), and with `both` another at its -X end
/// (a slot's outline); and a drawing of it, open, with its view from `named` at 1:1.
fn round_ended_plate(both: bool, named: NamedView) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "body_name": "Box"}));
    let ends: &[f64] = if both { &[80.0, 0.0] } else { &[80.0] };
    for x in ends {
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [x, 20, 0], "operation": "join"}));
    }
    drawn_from(s, named)
}

/// An overall size goes to the tangent of a round where a round bounds the body (ASME Y14.5
/// dimensions an overall size to the tangents of arcs): the plate with one full-round end is 100
/// wide from its flat end to its arc's tangent, seen end-on from the top or as a silhouette from the
/// front, and with both ends round 120 between the two arcs' tangents. It is saved as a `faces`
/// dimension measured along the view's width, by the faces' names, and reads exactly. Its height
/// in the top view is between its flat sides, as before. A shaft of radius 20 with a flat at
/// x = 12 is 32 across from the flat to its arc's tangent.
#[test]
fn an_overall_size_reads_to_the_tangent_of_a_round_end() {
    for (both, named, wide) in
        [(false, NamedView::Top, 100.0), (false, NamedView::Front, 100.0), (true, NamedView::Top, 120.0), (true, NamedView::Front, 120.0)]
    {
        let (mut s, view) = round_ended_plate(both, named);
        let width = add(&mut s, view, json!({"overall": {"body": "Box"}}));
        reads(&width, wide, &format!("{wide:.2}"));
        let saved = &width["record"]["kind"]["faces"];
        assert_eq!((saved["direction"].clone(), width["exact"].clone()), (json!("horizontal"), json!(true)), "{both} {named:?}: {width}");
        // It reads the same again, as the drawing finds it.
        reads(&run(&mut s, INSPECT, json!({"dimension": width["dimension"]})), wide, &format!("{wide:.2}"));
    }
    let (mut s, view) = round_ended_plate(false, NamedView::Top);
    let height = add(&mut s, view, json!({"overall": {"body": "Box", "direction": "vertical"}}));
    reads(&height, 40.0, "40.00");
    assert_eq!(height["record"]["kind"]["faces"]["direction"], json!("aligned"), "{height}");

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Shaft"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 60, "height": 12, "corner": [12, -30, -1], "operation": "cut", "targets": ["Shaft"]}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let across = add(&mut s, view, json!({"overall": {"body": "Shaft"}}));
    reads(&across, 32.0, "32.00");
}

/// A sphere centred at x = 4 with radius 10, cut at x = 7, reaches x = 14 at its tangent.
/// The remaining cap is 7 mm wide in the front view. Its centre and opposite tangent were cut off.
#[test]
fn an_overall_size_reads_to_the_tangent_of_a_spherical_cap() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [4, 0, 0], "body_name": "Cap"}));
    run(&mut s, "solid.box", json!({"length": 25, "width": 40, "height": 40, "corner": [-18, -20, -20], "operation": "cut", "targets": ["Cap"]}));
    let (mut s, view) = drawn_from_the_front(s);
    let added = s.execute(ADD, &json!({"view": ids::encode(view), "kind": {"overall": {"body": "Cap"}}}));
    assert!(added.is_ok(), "{added:?}");
    let added = added.unwrap();
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    reads(&read, 7.0, "7.00");
    // The view centres the cap's outline at (200, 150) at 1:1. The tangent is half the
    // 7 mm width to its right, at mid-height. The outline, a circle of 10, runs up from there and is
    // a gap (1) aside sqrt(10² - 9²) further up: the extension line starts a gap above that (#44296).
    let tangent_start = Vec2::new(200.0 + 7.0 / 2.0, 150.0 + 19.0_f64.sqrt() + GAP_MM);
    let extensions = layout_lines(&read, "extension_lines");
    assert!(extensions.iter().any(|line| line.first().is_some_and(|start| start.dist(tangent_start) < 1e-9)), "{read}");
}

/// #28319: a bar 100 mm long at its foot and 80 at its head, mitred at its right end (a profile on
/// XY from (0, 0) to (100, 0), up the slant to (80, 20) and back to (0, 20), 20 deep along Z). Its
/// left end is the only flat face square to its length, so a faces dimension can't bound it; the
/// mitre's far corners do. From the top the mitre is seen edge-on and from the front face on, and
/// both read 100 between corners. Its 20 mm width still reads between two flat faces.
#[test]
fn a_mitred_members_overall_length_reads_to_the_mitres_far_corner() {
    let mitred = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [80, 20], [0, 20], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 20, "body_name": "Member"}));
        s
    };
    for named in [NamedView::Top, NamedView::Front] {
        let (mut s, view) = drawn_from(mitred(), named);
        let length = add(&mut s, view, json!({"overall": {"body": "Member", "direction": "horizontal"}}));
        reads(&length, 100.0, "100.00");
        assert!(length["record"]["kind"]["linear"].is_object(), "{named:?}: {length}");
        assert_eq!(length["record"]["kind"]["linear"]["direction"], json!("horizontal"), "{named:?}: {length}");
    }
    let (mut s, view) = drawn_from(mitred(), NamedView::Top);
    let width = add(&mut s, view, json!({"overall": {"body": "Member", "direction": "vertical"}}));
    reads(&width, 20.0, "20.00");
    assert!(width["record"]["kind"]["faces"].is_object(), "{width}");
    // A frame of 40 x 40 x 3 tube mitred at its corners, on a 600 x 400 rectangle: each member's
    // long points are shared with the member it meets, and still name its own corners.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]}));
    run(&mut s, "sketch.finish", json!({}));
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube, "corner": "mitre"}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let lengths: Vec<f64> = ["Rect Tube 40x40x3", "Rect Tube 40x40x3 (2)"]
        .into_iter()
        .flat_map(|body| ["horizontal", "vertical"].map(|direction| (body, direction)))
        .filter_map(|(body, direction)| {
            s.execute(ADD, &json!({"view": ids::encode(view), "kind": {"overall": {"body": body, "direction": direction}}})).ok()
        })
        .map(|reply| {
            // Its corners are picked at one depth, so the length isn't foreshortened.
            assert_eq!(reply["foreshortened"], json!(false), "{reply}");
            reply["value"].as_f64().unwrap()
        })
        .collect();
    assert!(lengths.iter().any(|v| (v - 640.0).abs() < 1e-6) && lengths.iter().any(|v| (v - 440.0).abs() < 1e-6), "{lengths:?}");
    assert_eq!(lengths.len(), 4, "each member's length and depth: {lengths:?}");
}

/// A cone's height reads from its apex to its base (#28319): its base is its only flat face square
/// to its height, and its apex is the corner at the other extreme, so it is a linear dimension. A
/// dome (half a sphere) reads the same way, from its pole to its base.
#[test]
fn a_cones_overall_height_reads_from_its_apex_to_its_base() {
    let mut s = Session::default();
    run(&mut s, "solid.cone", json!({"radius": 10, "height": 16, "body_name": "Cone"}));
    let (mut s, view) = drawn_from_the_front(s);
    let height = add(&mut s, view, json!({"overall": {"body": "Cone", "direction": "vertical"}}));
    reads(&height, 16.0, "16.00");
    assert_eq!(height["record"]["kind"]["linear"]["direction"], "vertical", "{height}");
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "body_name": "Dome"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -20], "length": 40, "width": 40, "height": 20, "operation": "cut", "targets": ["Dome"]}));
    let (mut s, view) = drawn_from_the_front(s);
    reads(&add(&mut s, view, json!({"overall": {"body": "Dome", "direction": "vertical"}})), 10.0, "10.00");
}

/// A round pipe mitred at its ends has no corner at its long points, only the ellipses its rims are
/// there, so its length reads between the points where those turn back (#28319). A frame of 40 mm
/// pipe on a 600 x 400 rectangle: 600 + 2 x 20 = 640 and 400 + 2 x 20 = 440 from the top, and 40
/// high seen along a member. An L's member, square at its free end, is 600 + 20 = 620. With a pipe
/// of 60 mm the same dimension reads 660, and turned by 90° the 640 long member is 640 high.
#[test]
fn a_mitred_round_pipes_overall_length_reads_between_its_long_points() {
    let pipes = |points: serde_json::Value, turned: bool| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "D", "expression": "40", "unit": "mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
        run(&mut s, "sketch.line", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
        let tube = json!({"kind": "round_tube", "diameter": "D", "wall": 3});
        run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": tube, "corner": "mitre", "body_name": "Pipe"}));
        if turned {
            run(&mut s, "solid.move", json!({"bodies": ["Pipe"], "translate": [0, 0, 0], "axis": [0, 0, 1], "angle": 90}));
        }
        s
    };
    let overall = |body: &str, direction: &str| json!({"overall": {"body": body, "direction": direction}});
    let rectangle = || json!([[0, 0], [600, 0], [600, 400], [0, 400], [0, 0]]);
    let (mut s, view) = drawn_from(pipes(rectangle(), false), NamedView::Top);
    for (body, direction, size) in [("Pipe", "horizontal", 640.0), ("Pipe (2)", "vertical", 440.0), ("Pipe (3)", "horizontal", 640.0)] {
        let length = add(&mut s, view, overall(body, direction));
        reads(&length, size, &format!("{size:.2}"));
        assert_eq!(length["foreshortened"], json!(false), "{length}");
    }
    let length = add(&mut s, view, overall("Pipe", "horizontal"));
    assert_eq!(length["record"]["kind"]["linear"]["a"]["extreme"], json!("low"), "{length}");
    // Seen upside down, the view's horizontal runs the other way: the ends stay where they are.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"view": {"direction": [0, 0, -1], "up": [0, -1, 0]}}}));
    reads(&run(&mut s, INSPECT, json!({"dimension": length["dimension"]})), 640.0, "640.00");
    in_the_model(&mut s, "parameters.change", json!({"name": "D", "expression": "60"}));
    reads(&run(&mut s, INSPECT, json!({"dimension": length["dimension"]})), 660.0, "660.00");
    let (mut s, view) = drawn_from(pipes(rectangle(), false), NamedView::Front);
    reads(&add(&mut s, view, overall("Pipe", "horizontal")), 640.0, "640.00");
    reads(&add(&mut s, view, overall("Pipe (2)", "vertical")), 40.0, "40.00");
    let (mut s, view) = drawn_from(pipes(json!([[0, 0], [600, 0], [600, 400]]), false), NamedView::Top);
    reads(&add(&mut s, view, overall("Pipe", "horizontal")), 620.0, "620.00");
    reads(&add(&mut s, view, overall("Pipe (2)", "vertical")), 420.0, "420.00");
    let (mut s, view) = drawn_from(pipes(rectangle(), true), NamedView::Top);
    reads(&add(&mut s, view, overall("Pipe", "vertical")), 640.0, "640.00");
}

/// The outermost point of an ellipse keeps the side it was picked on, and where the edge was cut
/// away on that side the dimension says so instead of reading to the other end (#28319). The upper
/// half of an ellipse with radii 10 and 5 about the origin, seen from the top with upwards at
/// (1, 1)/sqrt(2), reaches sqrt((10² + 5²) / 2) = 7.906 up, and the post's corner is
/// 40/sqrt(2) = 28.284 below the origin: 36.190. With upwards at (0.2, 1), over its length 1.0198,
/// it reads (sqrt(2² + 5²) + 40) / 1.0198 = 44.504. Upwards at (1, -0.1) that side is cut away,
/// and the ellipse turns back only at its other end. While the other end of the dimension is lost,
/// this one still finds its point, so it isn't repaired.
#[test]
fn an_ellipses_outermost_point_is_never_swapped_for_its_other_end() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": 10, "body_name": "Half"}));
    let below = json!({"length": 40, "width": 20, "height": 30, "corner": [-20, -20, -10], "operation": "cut", "targets": ["Half"]});
    run(&mut s, "solid.box", below);
    let post = json!({"length": 5, "width": 5, "height": 10, "corner": [0, -40, 0], "operation": "new", "body_name": "Post"});
    run(&mut s, "solid.box", post);
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let up = |s: &mut Session, way: [f64; 2]| {
        let set = json!({"view": {"direction": [0, 0, -1], "up": [way[0], way[1], 0]}});
        run(s, "drawing.view.edit", json!({"view": ids::encode(view), "set": set}));
    };
    up(&mut s, [1.0, 1.0]);
    let side = json!({"extreme": {"point": [0, 5, 10]}, "side": "high"});
    let height = add(&mut s, view, json!({"linear": {"a": side, "b": [0, -40, 10], "direction": "vertical"}}));
    let read = |s: &mut Session| run(s, INSPECT, json!({"dimension": height["dimension"]}));
    reads(&height, (125.0f64 / 2.0).sqrt() + 40.0 / 2f64.sqrt(), "36.19");
    for way in [[-1.0, -1.0], [1.0, 1.0]] {
        up(&mut s, way);
        reads(&read(&mut s), (125.0f64 / 2.0).sqrt() + 40.0 / 2f64.sqrt(), "36.19");
    }
    for way in [[0.2, 1.0], [-0.2, -1.0]] {
        up(&mut s, way);
        reads(&read(&mut s), (29f64.sqrt() + 40.0) / 1.04f64.sqrt(), "44.50");
    }
    for way in [[1.0, -0.1], [-1.0, 0.1]] {
        up(&mut s, way);
        let cut = read(&mut s);
        assert_eq!(cut["status"], json!("unmeasurable"), "{cut}");
        assert!(cut["why"].as_str().is_some_and(|why| why.contains("no outermost point along the direction measured")), "{cut}");
    }
    up(&mut s, [1.0, 1.0]);
    let post = height["record"]["kind"]["linear"]["b"]["origin_feature"].clone();
    in_the_model(&mut s, "timeline.delete", json!({"feature": post}));
    assert_eq!(read(&mut s)["status"], json!("lost"));
    let pick = json!({"corner": {"centre": {"point": [0, 5, 10]}}});
    let refusal = s.execute(REPAIR, &json!({"dimension": height["dimension"], "slot": "a", "pick": pick})).unwrap_err().to_string();
    assert!(refusal.contains("this reference still finds what it names"), "{refusal}");
}

/// A dimension on a view turned about its own line of sight (#28319, #32740). A plate 100 x 60 seen from
/// the top, 60 tall on the paper with its dimension line to the right. Turned exactly half round, the
/// dimension goes with the picture: still 60, its line on the plate's same side, now the paper's left.
/// Turned 90 degrees, upright stays upright on the paper, where the plate is now 100 tall. A note goes with
/// the picture either way: a point (x, y) from the view's middle is at (-x, -y) half round, and at (-y, x)
/// with the model's x upwards.
#[test]
fn a_view_turned_half_round_keeps_its_dimensions_and_one_turned_by_90_degrees_measures_upright() {
    for (up, value, text, offset, note_at) in
        [([0.0, -1.0], 60.0, "60.00", 12.0, [-30.0, -12.0]), ([1.0, 0.0], 100.0, "100.00", -12.0, [-12.0, 30.0])]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        let (mut s, view) = drawn_from(s, NamedView::Top);
        let on = ids::encode(view);
        let kind = json!({"linear": {"a": [0, 0, 10], "b": [100, 60, 10], "direction": "vertical"}});
        let tall = run(&mut s, ADD, json!({"view": on, "kind": kind, "offset_mm": -12}));
        reads(&tall, 60.0, "60.00");
        run(&mut s, "drawing.note.add", json!({"anchor": {"view": on}, "at": [30, 12], "content": "Here"}));
        run(&mut s, "drawing.view.edit", json!({"view": on, "set": {"view": {"direction": [0, 0, -1], "up": [up[0], up[1], 0]}}}));
        let now = run(&mut s, INSPECT, json!({"dimension": tall["dimension"]}));
        reads(&now, value, text);
        assert_eq!(now["record"]["kind"]["linear"]["direction"], json!("vertical"), "up {up:?}: {now}");
        assert_eq!(now["record"]["offset_mm"], json!(offset), "up {up:?}: {now}");
        let at = Vec2::from(s.drawing("test").unwrap().notes[0].at);
        assert!((at - Vec2::from(note_at)).len() < 1e-9, "up {up:?}: {at:?}");
    }
}

/// A rod turned 30° about Y has no flat face square to the front view's height, and no corner at its
/// highest point: its rims' outermost points bound it, 40 cos 30° + 2 x 10 sin 30° = 44.64 apart
/// (#28319).
#[test]
fn a_turned_rods_overall_height_reads_between_its_rims() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Rod"}));
    run(&mut s, "solid.move", json!({"bodies": ["Rod"], "translate": [0, 0, 0], "axis": [0, 1, 0], "angle": 30}));
    let (mut s, view) = drawn_from_the_front(s);
    let height = add(&mut s, view, json!({"overall": {"body": "Rod", "direction": "vertical"}}));
    reads(&height, 20.0 * 3f64.sqrt() + 10.0, "44.64");
}

/// A ball stretched to an egg and turned 30° about Y has no flat face, no round and no edge that
/// reaches its height, so its height is refused, saying why (#28319).
#[test]
fn a_refused_overall_size_says_no_flat_face_bounds_it() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "body_name": "Egg"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Egg"], "factors": [1, 1, 2]}));
    run(&mut s, "solid.move", json!({"bodies": ["Egg"], "translate": [0, 0, 0], "axis": [0, 1, 0], "angle": 30}));
    let (mut s, view) = drawn_from_the_front(s);
    let refusal = refused(&mut s, json!({"view": ids::encode(view), "kind": {"overall": {"body": "Egg", "direction": "vertical"}}}));
    assert!(refusal.contains("no flat face square to the view's height"), "{refusal}");
}

/// An overall size of a round body is its diameter where no two flat faces bound it (#25951): a
/// disc of radius 20 and height 10 along Z, called Disc, seen side on from the front, is Ø40 wide
/// between its silhouettes (the cylinder kind) and 10 high between its end faces (the faces kind,
/// as before). Seen end on from the top, it is Ø40 across its rim's circle both ways (a diameter).
/// A box still reads between its two flat faces.
#[test]
fn an_overall_size_of_a_round_body_is_its_diameter() {
    let disc = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Disc"}));
        s
    };
    let (mut s, front) = drawn_from(disc(), NamedView::Front);
    let width = add(&mut s, front, json!({"overall": {"body": "Disc"}}));
    reads(&width, 40.0, "⌀40.00");
    assert_eq!(width["exact"], json!(true), "{width}");
    assert!(width["record"]["kind"]["cylinder"]["face"]["body"] == "Disc", "{width}");
    let height = add(&mut s, front, json!({"overall": {"body": "Disc", "direction": "vertical"}}));
    reads(&height, 10.0, "10.00");
    assert!(height["record"]["kind"].get("faces").is_some(), "{height}");

    let (mut s, top) = drawn_from(disc(), NamedView::Top);
    for direction in ["horizontal", "vertical"] {
        let across = add(&mut s, top, json!({"overall": {"body": "Disc", "direction": direction}}));
        reads(&across, 40.0, "⌀40.00");
        assert_eq!(across["record"]["kind"]["radial"]["diameter"], json!(true), "{direction}: {across}");
    }

    let (mut s, view) = front_view();
    let width = add(&mut s, view, json!({"overall": {"body": "Box"}}));
    reads(&width, 80.0, "80.00");
    assert!(width["record"]["kind"].get("faces").is_some(), "{width}");
}

/// #28247: a ring of outer radius `R` = 50 and inner radius 40, 10 high along Z from the origin,
/// called Ring, and a drawing of it, open, with its top view at 1:1. The top view sees both rims
/// face on, so no corner marks the points on their left and right: the session and the view's id.
fn ring_from_the_top() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "50", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": "R", "height": 10, "body_name": "Ring"}));
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 12, "base": [0, 0, -1], "operation": "cut", "targets": ["Ring"]}));
    drawn_from(s, NamedView::Top)
}

/// A horizontal or vertical dimension across a ring seen face on ends at its rims' outermost
/// points (#28247): from x = -50 to 50 the outer rim reads 2 x 50 = 100, from -40 to 40 the inner
/// rim reads 2 x 40 = 80, and from y = -50 to 50 vertically 100 again; a baseline set from x = -50
/// reads 90 to the inner rim and 100 to the outer, a chain across both rims 10, 80 and 10, and an
/// ordinate set from x = -50 reads 10 and 100. A point picked where no corner is saves its rim's
/// edge by name, as the outermost point that lies least far (`low`) or farthest (`high`) along the
/// dimension. After the design is saved and opened again the same record reads the same, and with
/// `R` changed to 60 while the drawing is closed, the outer ones read 2 x 60 = 120.
#[test]
fn a_dimension_across_a_ring_seen_face_on_ends_at_its_rims_outermost_points() {
    let (mut s, top) = ring_from_the_top();
    let across =
        |s: &mut Session, a: [f64; 3], b: [f64; 3], direction: &str| add(s, top, json!({"linear": {"a": a, "b": b, "direction": direction}}));
    let outer = across(&mut s, [-50.0, 0.0, 10.0], [50.0, 0.0, 10.0], "horizontal");
    reads(&outer, 100.0, "100.00");
    assert_eq!(outer["exact"], json!(true), "{outer}");
    let a = &outer["record"]["kind"]["linear"]["a"];
    assert_eq!((a["extreme"].clone(), a["edges"].as_array().map(Vec::len)), (json!("low"), Some(1)), "{outer}");
    let inner = across(&mut s, [-40.0, 0.0, 10.0], [40.0, 0.0, 10.0], "horizontal");
    reads(&inner, 80.0, "80.00");
    let upright = across(&mut s, [0.0, -50.0, 10.0], [0.0, 50.0, 10.0], "vertical");
    reads(&upright, 100.0, "100.00");
    let kind = &upright["record"]["kind"]["linear"];
    assert_eq!([kind["a"]["extreme"].clone(), kind["b"]["extreme"].clone()], [json!("low"), json!("high")], "{upright}");
    assert_eq!(kind["a"]["edges"], kind["b"]["edges"], "one rim at both ends: {upright}");
    // A baseline set from the outer rim's left: to the inner rim's right 50 + 40 = 90, to the outer's 100.
    let set = add(&mut s, top, json!({"baseline": {"origin": [-50, 0, 10], "targets": [[40, 0, 10], [50, 0, 10]], "direction": "horizontal"}}));
    let read = set["members"].as_array().cloned().unwrap_or_default();
    let read: Vec<_> = read.iter().map(|m| m["text"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(read, ["90.00", "100.00"], "{set}");
    assert_eq!(set["record"]["kind"]["baseline"]["origin"]["extreme"], json!("low"), "{set}");
    let texts = |reply: &Value| -> Vec<String> {
        reply["members"].as_array().cloned().unwrap_or_default().iter().map(|m| m["text"].as_str().unwrap_or("").to_string()).collect()
    };
    // A chain across both rims reads 50 - 40 = 10, 2 x 40 = 80 and 10 again; an ordinate set from
    // the outer rim's left reads 10 to the inner rim's left and 100 to the outer's right.
    let points = json!([[-50, 0, 10], [-40, 0, 10], [40, 0, 10], [50, 0, 10]]);
    let chain = add(&mut s, top, json!({"chain": {"points": points, "direction": "horizontal"}}));
    assert_eq!(texts(&chain), ["10.00", "80.00", "10.00"], "{chain}");
    let ordinate = add(&mut s, top, json!({"ordinate": {"origin": [-50, 0, 10], "targets": [[-40, 0, 10], [50, 0, 10]], "direction": "horizontal"}}));
    assert_eq!(texts(&ordinate), ["10.00", "100.00"], "{ordinate}");

    let drawing = s.drawing("test").unwrap().id;
    let mut opened = reopened(&mut s, drawing, "ring-across.sc");
    for (added, value, text) in [(&outer, 100.0, "100.00"), (&inner, 80.0, "80.00"), (&upright, 100.0, "100.00")] {
        let read = run(&mut opened, INSPECT, json!({"dimension": added["dimension"]}));
        reads(&read, value, text);
        assert_eq!(read["record"]["kind"], added["record"]["kind"], "{read}");
    }
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "60"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    for (added, value, text) in [(&outer, 120.0, "120.00"), (&upright, 120.0, "120.00"), (&inner, 80.0, "80.00")] {
        let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
        reads(&read, value, text);
        assert_eq!(read["record"]["kind"], added["record"]["kind"], "the rims' reference moved: {read}");
    }
}

/// A dimension to a ring's outermost points keeps the direction it was added with (#28247): another
/// direction would measure to other points, so editing it is refused and the drawing stays as it
/// was, while the same direction is kept. A set's new target where no corner is can be a rim's
/// outermost point along the set's direction, as add names it: from the outer rim's left, the inner
/// rim's left reads 50 - 40 = 10.
#[test]
fn a_dimension_to_a_rims_outermost_point_keeps_its_direction() {
    let (mut s, top) = ring_from_the_top();
    let outer = add(&mut s, top, json!({"linear": {"a": [-50, 0, 10], "b": [50, 0, 10], "direction": "horizontal"}}));
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for direction in [json!("vertical"), json!("aligned"), json!({"along": [1, 1]})] {
        let edit = json!({"dimension": outer["dimension"], "set": {"direction": direction}});
        let e = s.execute(EDIT, &edit).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {edit}"));
        assert!(e.contains("measures along the direction it was added with"), "{direction}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    s.execute(EDIT, &json!({"dimension": outer["dimension"], "set": {"direction": "horizontal", "offset_mm": 20}})).unwrap();
    reads(&run(&mut s, INSPECT, json!({"dimension": outer["dimension"]})), 100.0, "100.00");

    let set = add(&mut s, top, json!({"baseline": {"origin": [-50, 0, 10], "targets": [[40, 0, 10], [50, 0, 10]], "direction": "horizontal"}}));
    s.execute(EDIT, &json!({"dimension": set["dimension"], "set": {"targets": {"add": [[-40, 0, 10]]}}})).unwrap();
    let read = run(&mut s, INSPECT, json!({"dimension": set["dimension"]}));
    let texts: Vec<_> =
        read["members"].as_array().cloned().unwrap_or_default().iter().map(|m| m["text"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(texts, ["90.00", "100.00", "10.00"], "{read}");
    assert_eq!(read["record"]["kind"]["baseline"]["targets"][2]["extreme"], json!("low"), "{read}");
}

/// A dimension to a disc's outermost point keeps its number when its view is reversed (#36404).
/// A disc of radius 50 at the origin, and a plate from x = 100: the gap is 100 - 50 = 50, and it is
/// 50 from behind, and from above with the paper turned half round, where the dimension runs the
/// other way over the same point. Two discs, radius 20 at x = 0 and radius 10 at x = 100, are
/// 100 - 20 - 10 = 70 apart, and 100 + 20 - 10 = 110 from the far side of the first to the near side
/// of the second, from either way. Seen from the right the measure is square to the one picked, and
/// neither side of the rim is the point: it says so.
#[test]
fn a_dimension_to_an_outermost_point_keeps_its_number_when_its_view_is_reversed() {
    let turn = |s: &mut Session, view: u64, to: Value| run(s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"view": to}}));
    let half_round = json!({"direction": [0, 0, -1], "up": [0, -1, 0]});
    for (from, reversed) in [(NamedView::Front, json!("back")), (NamedView::Top, half_round)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "corner": [100, -30, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 10, "operation": "new", "body_name": "Disc", "name": "Disc1"}));
        let (mut s, view) = drawn_from(s, from);
        let gap = add(&mut s, view, json!({"linear": {"a": [50, 0, 10], "b": [100, -30, 10], "direction": "horizontal"}}));
        reads(&gap, 50.0, "50.00");
        turn(&mut s, view, reversed);
        reads(&run(&mut s, INSPECT, json!({"dimension": gap["dimension"]})), 50.0, "50.00");
        turn(&mut s, view, json!("right"));
        let read = run(&mut s, INSPECT, json!({"dimension": gap["dimension"]}));
        assert_eq!(read["status"].as_str(), Some("unmeasurable"), "{read}");
        assert!(read["why"].as_str().is_some_and(|why| why.contains("square to the one measured now")), "{read}");
        // With the disc gone the reference is lost, whichever way the view stands, so it can be repaired.
        let drawing = ids::encode(s.drawing("test").unwrap().id);
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "timeline.delete", json!({"feature": "Disc1"}));
        run(&mut s, "drawing.open", json!({"drawing": drawing}));
        assert_eq!(run(&mut s, INSPECT, json!({"dimension": gap["dimension"]}))["status"].as_str(), Some("lost"));
    }

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Large"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "base": [100, 0, 0], "operation": "new", "body_name": "Small"}));
    let (mut s, view) = drawn_from(s, NamedView::Front);
    let across = |s: &mut Session, a: f64| add(s, view, json!({"linear": {"a": [a, 0, 10], "b": [90, 0, 10], "direction": "horizontal"}}));
    let (near, far) = (across(&mut s, 20.0), across(&mut s, -20.0));
    for way in ["front", "back"] {
        turn(&mut s, view, json!(way));
        reads(&run(&mut s, INSPECT, json!({"dimension": near["dimension"]})), 70.0, "70.00");
        reads(&run(&mut s, INSPECT, json!({"dimension": far["dimension"]})), 110.0, "110.00");
    }
}

/// In a tilted view the direction measured also runs along the disc's axis; that part says nothing
/// about the side of the circle (#36404). A disc of radius 50 at the origin, seen from a corner:
/// upwards on the paper is (1, 1, 2)/sqrt(6), whose point of the rim is 50 (1, 1, 0)/sqrt(2). From
/// the opposite corner upwards is (-1, -1, 2)/sqrt(6), and the same point is measured to the
/// plate's corner (100, -30, 10): |(100 - 35.355) (-1) + (-30 - 35.355) (-1)|/sqrt(6) = 0.290.
#[test]
fn an_outermost_point_keeps_its_side_when_a_tilted_view_is_turned_round() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "corner": [100, -30, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 10, "operation": "new", "body_name": "Disc"}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let turn = |s: &mut Session, x: f64| {
        run(s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"view": {"direction": [x, x, -1.0], "up": [x / 2.0, x / 2.0, 1.0]}}}));
    };
    turn(&mut s, 1.0);
    let r = 50.0 / 2.0_f64.sqrt();
    let up = add(&mut s, view, json!({"linear": {"a": [r, r, 10], "b": [100, -30, 10], "direction": "vertical"}}));
    let away = ((100.0 - r) + (-30.0 - r)).abs() / 6.0_f64.sqrt();
    let value = |s: &mut Session| run(s, INSPECT, json!({"dimension": up["dimension"]}))["value"].as_f64().unwrap();
    assert!((value(&mut s) - away).abs() < 1e-6);
    turn(&mut s, -1.0);
    assert!((value(&mut s) - away).abs() < 1e-6, "{} is not {away}", value(&mut s));
}

/// A dimension across a disc is taken in every direction, also where it ends close to the place the
/// rim's edge starts (#36399): the side's straight seam edge ends there, about 35.13 degrees round,
/// and never keeps the rim from being found. Across a disc of radius R it reads 2 x R, with its ends
/// either way round.
#[test]
fn a_dimension_across_a_disc_ends_close_to_where_its_rim_starts() {
    for radius in [5.0, 50.0, 200.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": radius, "height": 10, "operation": "new", "body_name": "Disc"}));
        let (mut s, top) = drawn_from(s, NamedView::Top);
        for degrees in [34.8_f64, 35.0, 35.1, 35.128, 35.2, 35.3, 35.5, 215.0] {
            let (sin, cos) = cad_geom::det::sin_cos(degrees.to_radians());
            let (x, y) = (radius * cos, radius * sin);
            let across = json!({"linear": {"a": [-x, -y, 10], "b": [x, y, 10], "direction": {"along": [cos, sin]}}});
            let read = s.execute(ADD, &json!({"view": ids::encode(top), "kind": across})).unwrap_or_else(|e| panic!("R {radius} at {degrees}: {e}"));
            let value = read["value"].as_f64().unwrap_or_else(|| panic!("R {radius} at {degrees}: {read}"));
            assert!((value - 2.0 * radius).abs() < 1e-6, "R {radius} at {degrees}: {read}");
        }
    }
}

/// When the rim no longer reaches its outermost point the dimension says so (#28247): a ring's
/// outer rim saved at its left, x = -50, then a 15 x 10 notch cut through the ring's left side
/// from x = -60 to -45, so the rim stops short of x = -50. The dimension reads as unmeasurable.
#[test]
fn a_dimension_to_a_rims_outermost_point_says_when_the_rim_no_longer_reaches_it() {
    let (mut s, top) = ring_from_the_top();
    let outer = add(&mut s, top, json!({"linear": {"a": [-50, 0, 10], "b": [50, 0, 10], "direction": "horizontal"}}));
    reads(&outer, 100.0, "100.00");
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    let notch = json!({"length": 15, "width": 10, "height": 14, "corner": [-60, -5, -2], "operation": "cut", "targets": ["Ring"]});
    run(&mut s, "solid.box", notch);
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let read = run(&mut s, INSPECT, json!({"dimension": outer["dimension"]}));
    assert_eq!(read["status"].as_str(), Some("unmeasurable"), "{read}");
    assert!(read["why"].as_str().is_some_and(|why| why.contains("doesn't reach its circle's outermost point")), "{read}");
}

/// A rim another body's rim lies on is the one the view draws (#25952, #28247): a 2 mm lid of
/// radius 50 on the ring, a separate body, has its lower rim on the ring's outer one. While both
/// are drawn, the point on them is refused; with the lid hidden, the ring's rim is measured, 100.
/// A hidden 10 x 40 x 2 bar on the ring's left has its straight lower edge through the rim's
/// outermost point, along y at x = -50 and z = 10: it never keeps the drawn rim from being found.
#[test]
fn a_rim_another_bodys_rim_lies_on_is_the_one_the_view_draws() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 10, "body_name": "Ring"}));
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 12, "base": [0, 0, -1], "operation": "cut", "targets": ["Ring"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 2, "base": [0, 0, 10], "operation": "new", "body_name": "Lid"}));
    let bar = json!({"length": 10, "width": 40, "height": 2, "corner": [-60, -20, 10], "operation": "new", "body_name": "Bar"});
    run(&mut s, "solid.box", bar);
    let (mut s, top) = drawn_from(s, NamedView::Top);
    let v = ids::encode(top);
    let across = json!({"view": v, "kind": {"linear": {"a": [-50, 0, 10], "b": [50, 0, 10], "direction": "horizontal"}}});
    refused(&mut s, across.clone());
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide_bodies": [{"path": [], "body": "Lid"}, {"path": [], "body": "Bar"}]}}));
    let added = run(&mut s, ADD, across);
    reads(&added, 100.0, "100.00");
    let a = &added["record"]["kind"]["linear"]["a"];
    assert_eq!((a["body"].as_str(), a["extreme"].as_str()), (Some("Ring"), Some("low")), "{added}");
}

/// A ring placed through a part turned a quarter turn about x (#28247): its axis runs along y, so
/// the front view sees it face on. Its rim at the part's z = 0 lies at y = 0 whichever way it
/// turned. Measured on the paper across, from x = -50 to 50, and up, from z = -50 to 50, the outer
/// rim reads 100 both ways, its ends the least and the farthest along each direction, saved
/// through the part's occurrence.
#[test]
fn a_rims_outermost_point_is_found_through_a_turned_part() {
    let mut s = Session::default();
    let ring = run(&mut s, "component.create", json!({"name": "Ring"}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 10, "body_name": "Ring", "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 12, "base": [0, 0, -1], "operation": "cut", "targets": ["Ring"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": ring, "axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0], "space": "world", "move_grounded": true}),
    );
    let (mut s, front) = drawn_from_the_front(s);
    let at = |p: [f64; 3]| json!({"point": p, "path": [ring]});
    let across = add(&mut s, front, json!({"linear": {"a": at([-50.0, 0.0, 0.0]), "b": at([50.0, 0.0, 0.0]), "direction": "horizontal"}}));
    reads(&across, 100.0, "100.00");
    assert_eq!(across["record"]["kind"]["linear"]["a"]["extreme"], json!("low"), "{across}");
    let up = add(&mut s, front, json!({"linear": {"a": at([0.0, 0.0, -50.0]), "b": at([0.0, 0.0, 50.0]), "direction": "vertical"}}));
    reads(&up, 100.0, "100.00");
    let kind = &up["record"]["kind"]["linear"];
    let mut ends = [kind["a"]["extreme"].as_str(), kind["b"]["extreme"].as_str()];
    ends.sort_unstable();
    assert_eq!(ends, [Some("high"), Some("low")], "{up}");
    assert_eq!(kind["a"]["path"], json!([ring]), "{up}");
}

/// A point on a ring's rim is its outermost point only along the dimension's own direction
/// (#28247): measured aligned there is none, so the corner's refusal stands, and so it does for a
/// point on the rim that isn't the outermost one horizontally (x = 30, y = 40 on the outer rim).
/// A point off every edge is no corner either.
#[test]
fn a_point_on_a_rim_is_its_outermost_point_only_along_the_dimensions_direction() {
    let (mut s, top) = ring_from_the_top();
    let v = ids::encode(top);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let linear = |a: Value, b: Value, direction: &str| json!({"view": v, "kind": {"linear": {"a": a, "b": b, "direction": direction}}});
    let cases = [
        (linear(json!([-50, 0, 10]), json!([0, 50, 10]), "aligned"), "no corner at [-50, 0, 10]"),
        (linear(json!([30, 40, 10]), json!([-50, 0, 10]), "horizontal"), "no corner at [30, 40, 10]"),
        (linear(json!([-45, 0, 10]), json!([-50, 0, 10]), "horizontal"), "no corner at [-45, 0, 10]"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

/// A bar 80 long with round ends of radius 6 and no flat end face (a 68 x 12 x 5 box from x = 6,
/// joined to cylinders of radius 6 about x = 6 and x = 74), seen from the top: its overall length
/// reads between its ends' outermost points, 6 + 68 + 6 = 80 (#28247).
#[test]
fn a_bars_length_over_its_round_ends_reads_between_their_outermost_points() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 68, "width": 12, "height": 5, "corner": [6, -6, 0], "body_name": "Bar"}));
    for x in [6, 74] {
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 5, "base": [x, 0, 0], "operation": "join", "targets": ["Bar"]}));
    }
    let (mut s, top) = drawn_from(s, NamedView::Top);
    let length = add(&mut s, top, json!({"linear": {"a": [0, 0, 5], "b": [80, 0, 5], "direction": "horizontal"}}));
    reads(&length, 80.0, "80.00");
    let kind = &length["record"]["kind"]["linear"];
    assert_eq!([kind["a"]["extreme"].clone(), kind["b"]["extreme"].clone()], [json!("low"), json!("high")], "{length}");
}

/// A shaft or sphere of radius 20 with the side past x = 12 cut away is 32 mm wide in the front
/// view, from the tangent at x = -20 to the flat at x = 12. Each is saved as a faces dimension.
#[test]
fn an_overall_size_of_a_body_with_one_flat_reads_to_its_round() {
    let flatted = |solid: &str, params: Value| {
        let mut s = Session::default();
        run(&mut s, solid, params);
        run(&mut s, "solid.box", json!({"length": 20, "width": 50, "height": 70, "corner": [12, -25, -25], "operation": "cut", "targets": ["D"]}));
        drawn_from(s, NamedView::Front)
    };
    let (mut s, front) = flatted("solid.cylinder", json!({"radius": 20, "height": 20, "base": [0, 0, -10], "body_name": "D"}));
    let across = add(&mut s, front, json!({"overall": {"body": "D"}}));
    reads(&across, 32.0, "32.00");
    assert!(across["record"]["kind"].get("faces").is_some(), "{across}");

    let (mut s, front) = flatted("solid.sphere", json!({"radius": 20, "center": [0, 0, 0], "body_name": "D"}));
    let across = add(&mut s, front, json!({"overall": {"body": "D"}}));
    reads(&across, 32.0, "32.00");
    assert!(across["record"]["kind"].get("faces").is_some(), "{across}");
}

/// A length whose edge stops short of its body, where a corner is rounded, says so and where the
/// overall size is (#20123): the top edge of the rounded plate reads 70 of 80. The same edge of the
/// plain box, and an edge the body reaches no farther than, say nothing.
#[test]
fn a_length_shorter_than_its_body_says_so() {
    let (mut s, view) = rounded_front_view();
    let top = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let warned = top["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    assert!(warned.contains("70.00") && warned.contains("80.00") && warned.contains("overall"), "{top}");
    // Inspect says it again, as it is read now.
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": top["dimension"]}))["warnings"], top["warnings"]);
    let (mut plain, view) = front_view();
    let edge = add(&mut plain, view, json!({"length": {"edge": [40, 0, 30]}}));
    reads(&edge, 80.0, "80.00");
    assert!(edge.get("warnings").is_none_or(|w| w.as_array().is_some_and(Vec::is_empty)), "{edge}");
}

/// The material surface and the pocket floor already name real faces. Their depth can be placed
/// on a full section. It keeps its paper position through save, reopen, a change to the depth and undo.
#[test]
fn a_pocket_depth_can_be_placed_on_a_full_section() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    run(&mut s, "parameters.change", json!({"name": "depth", "expression": "3 mm", "unit": "mm"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [55, 20, "10 mm - depth"], "operation": "cut"}));
    run(&mut s, "drawing.create", json!({"template": "iso-a3-part"}));
    let (drawing, sheet) = {
        let d = s.drawing("test").unwrap();
        (d.id, ids::encode(d.sheets[0].id))
    };
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [90, 220]}));
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({"parent": top["view"], "line": {"kind": "full", "points": [[-10, 30], [110, 30]], "arrows": "left"}, "place": {"at": [270, 220]}}),
    );
    let position = [330.0, 221.0];
    let added = run(
        &mut s,
        ADD,
        json!({
            "view": section["view"],
            "kind": {"faces": {"a": [70, 30, 7], "b": [45, 30, 10], "direction": "vertical"}},
            "text_to_mm": position,
        }),
    );
    let dimension = &added["dimension"];
    let mut opened = reopened(&mut s, drawing, "section-depth.sc");
    let check = |session: &mut Session, value, text| {
        let read = run(session, INSPECT, json!({"dimension": dimension}));
        reads(&read, value, text);
        assert!(read["exact"] == true && read["foreshortened"] == false, "{read}");
        assert!(box_centre(&read).dist(Vec2::from(position)) < 1e-9, "{read}");
        assert_eq!(read["record"]["kind"], added["record"]["kind"], "{read}");
    };
    check(&mut s, 3.0, "3.00");
    check(&mut opened, 3.0, "3.00");
    for (command, params, value, text) in
        [("parameters.change", json!({"name": "depth", "expression": "4 mm"}), 4.0, "4.00"), ("edit.undo", json!({}), 3.0, "3.00")]
    {
        run(&mut opened, "drawing.close", json!({}));
        run(&mut opened, command, params);
        run(&mut opened, "drawing.open", json!({"drawing": ids::encode(drawing)}));
        check(&mut opened, value, text);
    }
    let folder = crate::tests::Folder::new("section-depth-pdf");
    let path = folder.path("section-depth.pdf");
    let exported = run(&mut opened, "drawing.export", json!({"sheet": sheet, "format": "pdf", "path": path}));
    assert!(
        exported["dimensions"].as_array().unwrap().iter().any(|d| d["dimension"] == *dimension && d["view"] == section["view"] && d["drawn"] == true),
        "{exported}"
    );
    assert!(std::fs::read(path).unwrap().starts_with(b"%PDF-"));
}

/// A section of its cut face alone takes the dimensions of the part's faces it shows edge-on (#37702):
/// 16 mm across the bar and 10 mm up, whether it is turned into the front view or drawn beside it, and
/// 20 mm once the bar is that wide.
#[test]
fn a_cut_face_alone_takes_the_bodys_dimensions() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "16 mm"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": "W", "height": 10, "center": [0, 0, 0], "body_name": "Bar"}));
    run(&mut s, "drawing.create", json!({}));
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let front = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [210, 148.5]}));
    let mut across = Vec::new();
    for only in ["revolved", "removed"] {
        let line = json!({"kind": "full", "points": [[210, 135], [210, 160]], "arrows": "right"});
        let section = run(&mut s, "drawing.view.section", json!({"parent": front["view"], "line_mm": line, "cut_only": only}));
        for (direction, value, text) in [("horizontal", 16.0, "16.00"), ("vertical", 10.0, "10.00")] {
            let kind = json!({"overall": {"body": "Bar", "direction": direction}});
            let added = run(&mut s, ADD, json!({"view": section["view"], "kind": kind, "offset_mm": 10}));
            reads(&added, value, text);
            assert_eq!(added["exact"], true, "{added}");
            if direction == "horizontal" {
                across.push(added["dimension"].clone());
            }
        }
    }
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "20 mm"}));
    run(&mut s, "drawing.open", drawing);
    for dimension in across {
        reads(&run(&mut s, INSPECT, json!({"dimension": dimension})), 20.0, "20.00");
    }
}

/// A dimension says its feature failed, with why, and that it is suppressed: the words a script reads.
#[test]
fn a_dimension_says_its_feature_failed_or_is_suppressed() {
    let (mut s, view) = front_view();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 5, "body": "Box", "name": "Round"}));
    run(&mut s, "drawing.open", drawing.clone());
    let fillet = json!({"body": "Box", "index": round_index(&s, [75.0, 0.0, 25.0], 5.0)});
    let id = add(&mut s, view, json!({"radial": {"edge": fillet}}))["dimension"].clone();
    let status = |s: &mut Session, change: &str, p: Value| {
        run(s, "drawing.close", json!({}));
        run(s, change, p);
        run(s, "drawing.open", drawing.clone());
        run(s, INSPECT, json!({"dimension": id}))
    };
    let read = status(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
    assert_eq!(read["status"], "suppressed", "{read}");
    let read = status(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": false}));
    assert_eq!(read["status"], "ok", "{read}");
    let read = status(&mut s, "timeline.reorder", json!({"feature": "Round", "position": 0, "allow_errors": true}));
    assert_eq!(read["status"], "failed", "{read}");
    assert!(read["why"].as_str().is_some_and(|why| !why.is_empty()), "{read}");
}
/// A setting its kind hasn't got, and a value the record would refuse, are refused with the
/// drawing unchanged; an angle takes its other side.
#[test]
fn an_edit_refuses_what_the_dimension_cant_take() {
    let (mut s, view) = front_view();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let angle = add(&mut s, view, json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}))["dimension"].clone();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let nothing = json!(ids::encode(99));
    let cases = [
        (&length, json!({"other_side": true}), "`other_side` is an angle's"),
        (&angle, json!({"direction": "horizontal"}), "an angle has no `direction`"),
        (&length, json!({"diameter": true}), "`diameter` is a radial dimension's"),
        (&length, json!({"decimals": 7}), "at most 6 decimals"),
        (&length, json!({"offset_mm": 1e9}), "on paper"),
        (&length, json!({"override_text": ""}), "instead of its number is 1 to"),
        (&length, json!({"offset_mm": null}), ""),
        (&length, json!({"edge": [0, 0, 0]}), "edge"),
        (&nothing, json!({"decimals": 1}), "the drawing has no dimension"),
    ];
    for (id, set, why) in cases {
        let p = json!({"dimension": id, "set": set});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    assert_eq!(edit(&mut s, &angle, json!({"other_side": true}))["changed"], json!(["other_side"]));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": angle}))["record"]["kind"]["angle"]["other_side"], json!(true));
}

/// A pick that doesn't name one thing, and a dimension the record would refuse, are refused
/// with the drawing unchanged.
#[test]
fn a_pick_that_names_nothing_or_several_things_is_refused() {
    let (mut s, view) = front_view();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let v = ids::encode(view);
    let length = |edge: Value| json!({"view": v, "kind": {"length": {"edge": edge}}});
    let linear = |a: Value| json!({"view": v, "kind": {"linear": {"a": a, "b": [80, 0, 0]}}});
    let cases = [
        (length(json!([40, 20, 15])), "no edge at [40, 20, 15]"),
        (length(json!([0, 0, 0])), "[0, 0, 0] is on 3 edges"),
        (length(json!({"body": "Nope", "index": 0})), "no body `Nope`"),
        (length(json!({"body": "Box", "index": 999})), "body `Box` has no edge 999"),
        (length(json!({"point": [40, 0, 30], "index": 1})), "an edge is a point on it"),
        (linear(json!([40, 0, 0])), "no corner at [40, 0, 0]"),
        (linear(json!({"edges": [{"point": [40, 0, 0]}, {"point": [40, 40, 30]}]})), "the corner's edges don't meet"),
        (linear(json!({"edges": [{"point": [40, 0, 0], "path": [1]}]})), "each without a path of its own"),
        (json!({"view": v, "kind": {"length": {"edge": [40, 0, 30]}}, "decimals": 7}), "at most 6 decimals"),
        (json!({"view": v, "kind": {"length": {"edge": [40, 0, 30]}}, "offset_mm": 1e9}), "on paper"),
        (json!({"view": ids::encode(99), "kind": {"length": {"edge": [40, 0, 30]}}}), "the drawing has no view"),
        (json!({"view": v, "kind": {"radius": {"edge": [40, 0, 30]}}}), "radius"),
        (json!({"view": v, "kind": {"radial": {"edge": [40, 0, 30]}}}), "isn't a circle or an arc"),
        (json!({"view": v, "kind": {"radial": {"edge": [0, 20, 0]}}}), "isn't a circle in this view (it isn't parallel to it)"),
        (json!({"view": v, "kind": {"radial": {"edge": [40, 0, 30], "diameter": 1}}}), "must be true or false"),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    let e = s.execute(INSPECT, &json!({"dimension": ids::encode(99)})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("the drawing has no dimension"), "{e}");
}

/// Every place a value can go in `v`, as JSON pointers: `v` itself, then each member and item.
fn places(v: &Value, at: String, out: &mut Vec<String>) {
    out.push(at.clone());
    match v {
        Value::Object(o) => o.iter().for_each(|(k, x)| places(x, format!("{at}/{k}"), out)),
        Value::Array(l) => l.iter().enumerate().for_each(|(i, x)| places(x, format!("{at}/{i}"), out)),
        _ => {}
    }
}

/// A hostile value in each place of each command's parameters, at every depth (picks, paths,
/// corners' edges, a chain's points, a set's origin and targets, the edit's settings and drags and a
/// set's targets edit, the first add's `dry_run`): never a panic, and the drawing keeps its rules.
#[test]
fn hostile_dimension_params_never_panic() {
    let (mut s, view) = front_view();
    let id = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    // Aligned from the first corner to the last, each corner past the one before.
    let chain = add(&mut s, view, json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}))["dimension"].clone();
    // A radial dimension and a chain on a hole that is then deleted: lost, so a repair goes as far as
    // its slot and its pick.
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    let cut = json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"});
    run(&mut s, "solid.cylinder", cut);
    run(&mut s, "drawing.open", drawing.clone());
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let lost = add(&mut s, view, json!({"radial": {"edge": hole}}))["dimension"].clone();
    let through = json!({"chain": {"points": [[0, 0, 0], {"centre": hole}, [80, 0, 0]], "direction": "horizontal"}});
    let lost_chain = add(&mut s, view, through)["dimension"].clone();
    let around = json!({"baseline": {"origin": [0, 0, 0], "targets": [{"centre": hole}, [80, 0, 0]], "direction": "horizontal"}});
    let lost_set = add(&mut s, view, around)["dimension"].clone();
    let set = add(&mut s, view, json!({"baseline": {"origin": [0, 0, 0], "targets": [[80, 0, 0], [80, 0, 30]]}}))["dimension"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    run(&mut s, "drawing.open", drawing);
    let v = json!(ids::encode(view));
    let corner = json!({"edges": [{"body": "Box", "index": 0}, {"point": [0, 0, 15]}], "path": [1]});
    let calls = [
        (
            ADD,
            json!({"view": v, "kind": {"linear": {"a": [0, 0, 0], "b": corner, "direction": {"along": [1, 0]}, "reading": "projected"}},
            "offset_mm": 5, "text": {"at": [1, 2]}, "decimals": 1, "override_text": "x", "dry_run": true}),
        ),
        (ADD, json!({"view": v, "kind": {"angle": {"a": {"point": [40, 0, 30], "path": [1]}, "b": [0, 0, 15], "other_side": true}}})),
        (ADD, json!({"view": v, "kind": {"radial": {"edge": {"body": "Box", "index": 0, "path": [1]}, "diameter": true}}})),
        (
            ADD,
            json!({"view": v, "kind": {"faces": {"a": {"body": "Box", "index": 0, "path": [1]}, "b": [80, 20, 15], "direction": {"along": [1, 0]}}}}),
        ),
        (
            ADD,
            json!({"view": v, "kind": {"chain": {"points": [[0, 0, 0], {"centre": {"body": "Box", "index": 0}, "path": [1]}, corner, [80, 0, 0]],
            "direction": "horizontal"}}}),
        ),
        (EDIT, json!({"dimension": chain, "set": {"direction": {"along": [1, 1]}, "decimals": 3}})),
        (
            ADD,
            json!({"view": v, "kind": {"baseline": {"origin": corner, "targets": [{"centre": {"body": "Box", "index": 0}, "path": [1]}, [80, 0, 0]],
            "direction": "horizontal"}}}),
        ),
        (EDIT, json!({"dimension": set, "set": {"direction": "vertical", "targets": {"remove": [0], "add": [[0, 0, 30], corner]}}})),
        (ADD, json!({"view": v, "kind": {"ordinate": {"origin": [80, 0, 0], "targets": [corner, [0, 0, 0]], "direction": {"along": [-1, 0]}}}})),
        (ADD, json!({"view": v, "kind": {"cylinder": {"face": {"body": "Box", "index": 0, "path": [1]}}}})),
        (
            ADD,
            json!({"view": v, "kind": {"silhouettes": {"a": {"face": {"body": "Box", "index": 0, "path": [1]}, "side": "near"},
            "b": {"face": [0, 0, 15], "side": "far"}, "direction": {"along": [1, 1]}}}}),
        ),
        (
            EDIT,
            json!({"dimension": id, "set": {"offset_mm": 5, "text": "centred", "decimals": 1, "override_text": null, "direction": "vertical",
            "reading": "projected"}}),
        ),
        (EDIT, json!({"dimension": id, "set": {"text_to_mm": [210, 180], "decimals": 1}})),
        (EDIT, json!({"dimension": chain, "set": {"line_through_mm": [150, 190], "direction": "horizontal"}})),
        (INSPECT, json!({"dimension": id})),
        (REPAIR, json!({"dimension": lost, "slot": "edge", "pick": {"edge": {"body": "Box", "index": 0}}})),
        (REPAIR, json!({"dimension": lost_chain, "slot": 1, "pick": {"corner": {"edges": [{"body": "Box", "index": 0}, {"point": [0, 0, 15]}]}}})),
        (REPAIR, json!({"dimension": lost_set, "slot": "origin", "pick": {"corner": [0, 0, 0]}})),
        (REPAIR, json!({"dimension": lost_set, "slot": 0, "pick": {"corner": [80, 0, 30]}})),
    ];
    let many = |v: Value| Value::Array(vec![v; 1000]);
    let mut values = crate::tests::hostile_values();
    values.extend([
        json!({"body": "Box", "index": u64::MAX}),
        json!({"edges": []}),
        json!({"edges": many(json!([0, 0, 0]))}),
        many(json!(1)),
        json!([1e308, 0, 0]),
        json!("x".repeat(600)),
        // The last point a chain may have: past the lost chain's three.
        json!(63),
    ]);
    let mut internal = Vec::new();
    for (cmd, template) in calls {
        let mut at = Vec::new();
        places(&template, String::new(), &mut at);
        for (place, value) in at.iter().flat_map(|place| values.iter().map(move |value| (place, value))) {
            let mut p = template.clone();
            if let Some(slot) = p.pointer_mut(place) {
                *slot = value.clone();
            }
            let mut copy = s.scratch();
            if let Err(crate::EngineError::Internal(_, msg)) = copy.execute(cmd, &p) {
                internal.push(format!("{cmd} {p}: {msg}"));
            }
            copy.doc.drawings.iter().for_each(|d| d.validate().unwrap());
        }
    }
    assert!(internal.is_empty(), "dimension commands panicked:\n{}", internal.join("\n"));
}

/// A dimension on a reference part's edge: added by its occurrence, reading its length, and the same
/// after the part stops being reference. The finder doesn't ask what a part's type is.
#[test]
fn a_dimension_can_measure_a_reference_parts_edge() {
    let mut s = Session::default();
    let block = run(&mut s, "component.create", json!({"name": "Block"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 10, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Block", "bom_type": "reference"}));
    let (mut s, view) = drawn_from_the_front(s);
    let edge = json!({"point": [10, 0, 10], "path": [block]});
    let added = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"length": {"edge": edge}}}));
    assert!((added["value"].as_f64().unwrap() - 20.0).abs() < 1e-9, "{added}");
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "component.metadata.set", json!({"component": "Block", "bom_type": "normal"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert_eq!((&read["status"], &read["value"]), (&json!("ok"), &added["value"]), "{read}");
}

/// A dimension attaches only to parts its view draws. One with a corner on a part the view's hide
/// leaves out is refused, and so is a chain whose last point is there, a set whose origin is there
/// and a set's edit that adds a target there, with the drawing left as it was. With the part drawn
/// again it is added; a later hide keeps it, and inspect warns until the edit is undone.
#[test]
fn a_dimension_is_refused_on_a_part_its_view_leaves_out() {
    let mut s = Session::default();
    let block = run(&mut s, "component.create", json!({"name": "Block"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 10, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "Base"}));
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let on_block = |p: [f64; 3]| json!({"point": p, "path": [block]});
    let linear = json!({"view": v, "kind": {"linear": {"a": [100, 0, 0], "b": on_block([20.0, 0.0, 0.0])}}});
    let chain = json!({"view": v, "kind": {"chain": {"points": [[100, 0, 0], [110, 0, 0], on_block([20.0, 0.0, 10.0])]}}});
    let set = json!({"view": v, "kind": {"baseline": {"origin": on_block([20.0, 0.0, 0.0]), "targets": [[100, 0, 0], [110, 0, 0]]}}});
    let up = json!({"baseline": {"origin": [100, 0, 0], "targets": [[110, 0, 10], [100, 0, 10]], "direction": "vertical"}});
    let on_base = run(&mut s, ADD, json!({"view": v, "kind": up}))["dimension"].clone();
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [[block]]}}));
    let words = format!("its hide leaves out occurrence path [{block}]");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for p in [linear.clone(), chain, set] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(&format!("view {v} doesn't draw that part: {words}")), "{p}: {e}");
    }
    let p = json!({"dimension": on_base, "set": {"targets": {"add": [on_block([20.0, 0.0, 10.0])]}}});
    let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
    assert!(e.contains(&format!("view {v} doesn't draw that part: {words}")), "{p}: {e}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": null}}));
    let added = run(&mut s, ADD, linear);
    assert!(added["warnings"].is_null(), "{added}");
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [[block]]}}));
    let warned = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert_eq!(warned["warnings"], json!([format!("view {v} doesn't draw this part now: {words}")]), "{warned}");
    run(&mut s, "edit.undo", json!({}));
    assert!(run(&mut s, INSPECT, json!({"dimension": added["dimension"]}))["warnings"].is_null());
}

/// A box with an 80 mm dimension on its top front edge, read once, and the drawing closed: the
/// session, the drawing's id and the dimension's.
fn read_once() -> (Session, u64, u64) {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    run(&mut s, "drawing.close", json!({}));
    (s, drawing, ids::decode(added["dimension"].as_str().unwrap()).unwrap())
}

/// Fillets away the edge the [`read_once`] dimension measures.
fn lose_the_edge(s: &mut Session) {
    run(s, "solid.fillet", json!({"body": "Box", "radius": 5, "edges": [[40, 0, 30]]}));
}

fn inspect_of(s: &mut Session, dimension: u64) -> Value {
    run(s, INSPECT, json!({"dimension": ids::encode(dimension)}))
}

/// A lost dimension still says what it last read after the design is saved and opened again, in
/// either form of the file. It stays lost, with no value and no text, and a read of it leaves
/// nothing to save.
#[test]
fn a_lost_dimension_keeps_its_last_good_value_after_reopening() {
    for name in [format!("part.{}", solidcraft_io::DESIGN_EXT), "part.json".to_string()] {
        let (mut s, drawing, dimension) = read_once();
        lose_the_edge(&mut s);
        let mut opened = reopened(&mut s, drawing, &name);
        let read = inspect_of(&mut opened, dimension);
        assert_eq!(read["status"], json!("lost"), "{name}: {read}");
        assert!(read.get("value").is_none() && read.get("text").is_none(), "{name}, never its value: {read}");
        assert_eq!(read["last_good"], json!(80.0), "{name}: {read}");
        assert!(!opened.is_dirty(), "{name}: a read leaves nothing to save");
    }
}

/// After a fillet takes the edge a length measures, inspect says it is lost and lists leads. The
/// one that is the fillet's 80 long edge on the front, passed back as it stands, repairs it: it
/// reads 80 again, with its id, view, offset, text place and decimals, and only its edge's name
/// changed, as one undo step. A linear dimension from the corner the fillet took is repaired by a
/// corner the fillet made.
#[test]
fn fillet_then_repair_reads_again_with_the_same_id_and_place() {
    let (mut s, view) = front_view();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let p = json!({"view": ids::encode(view), "kind": {"length": {"edge": [40, 0, 30]}}, "offset_mm": -12.5, "text": {"at": [0, 40]}});
    let id = run(&mut s, ADD, p)["dimension"].clone();
    let corner = add(&mut s, view, json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 0], "direction": "horizontal"}}))["dimension"].clone();
    run(&mut s, "drawing.close", json!({}));
    lose_the_edge(&mut s);
    run(&mut s, "drawing.open", drawing);
    let lost = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!(lost["status"], "lost", "{lost}");
    let front = json!({"edge": {"body": "Box", "index": edge_index(&s, [0.0, 0.0, 25.0], [80.0, 0.0, 25.0])}});
    let pick = lost["candidates"].as_array().and_then(|c| c.iter().find(|c| **c == front)).cloned();
    let pick = pick.unwrap_or_else(|| panic!("the fillet's front edge is a lead: {lost}"));
    let steps = s.undo.len();
    let repaired = run(&mut s, REPAIR, json!({"dimension": id, "slot": "edge", "pick": pick}));
    reads(&repaired, 80.0, "80.00");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!((&repaired["dimension"], &repaired["view"]), (&id, &lost["view"]));
    let (before, after) = (&lost["record"], &repaired["record"]);
    assert_ne!(after["kind"]["length"]["edge"]["name"], before["kind"]["length"]["edge"]["name"], "{repaired}");
    let mut renamed = before.clone();
    renamed["kind"]["length"]["edge"]["name"] = after["kind"]["length"]["edge"]["name"].clone();
    assert_eq!(&renamed, after, "only the edge's name changed");
    assert_eq!((&after["offset_mm"], &after["text"], &after["decimals"]), (&json!(-12.5), &json!({"at": [0.0, 40.0]}), &json!(2)));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": corner}))["status"], "lost");
    let moved = run(&mut s, REPAIR, json!({"dimension": corner, "slot": "a", "pick": {"corner": [0, 0, 25]}}));
    reads(&moved, 80.0, "80.00");
}

/// A repair is one undo step: undone, the record is as it was and reads lost with the same leads,
/// because reading never rewrote it; redone, it reads 80. Repaired, it reads ok, so the same pick
/// again is refused and adds no step.
#[test]
fn a_repair_is_one_undo_step_and_undone_is_lost_again() {
    let (mut s, drawing, dimension) = read_once();
    lose_the_edge(&mut s);
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let lost = inspect_of(&mut s, dimension);
    assert!(lost["candidates"].as_array().is_some_and(|c| !c.is_empty()), "{lost}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let front = edge_index(&s, [0.0, 0.0, 25.0], [80.0, 0.0, 25.0]);
    let p = json!({"dimension": ids::encode(dimension), "slot": "edge", "pick": {"edge": {"body": "Box", "index": front}}});
    let steps = s.undo.len();
    run(&mut s, REPAIR, p.clone());
    let after = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!(s.undo.len(), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    let again = inspect_of(&mut s, dimension);
    assert_eq!((&again["status"], &again["candidates"]), (&json!("lost"), &lost["candidates"]), "{again}");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after);
    reads(&inspect_of(&mut s, dimension), 80.0, "80.00");
    let steps = s.undo.len();
    let e = s.execute(REPAIR, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
    assert!(e.contains("it reads ok: only a lost or ambiguous reference is repaired"), "{e}");
    assert_eq!((s.undo.len(), s.drawing("test").unwrap().to_json().unwrap()), (steps, after));
}

/// A repair that doesn't fit is refused with its reason, and the drawing and its undo steps stay as
/// they were: a slot the dimension hasn't got, a pick of another kind, a pick that names nothing or
/// several edges or an edge the body hasn't got, a pick with a path of its own, a radial dimension
/// repaired to a straight edge, a corner still found of a dimension whose other corner is lost,
/// silhouettes repaired onto the other's cylinder, a dimension that reads, one the drawing hasn't
/// got, and unknown keys.
#[test]
fn a_bad_repair_pick_changes_nothing() {
    let (mut s, view) = front_view();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    let cut = json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"});
    run(&mut s, "solid.cylinder", cut);
    // Two bosses along X on the right face, as two_cylinders_read_between_the_silhouettes_given has them.
    for (radius, z, name) in [(5, 15, "Big"), (3, 25, "Small")] {
        let boss = json!({"radius": radius, "height": 20, "base": [80, 20, z], "axis": "X", "operation": "join", "targets": ["Box"], "name": name});
        run(&mut s, "solid.cylinder", boss);
    }
    run(&mut s, "drawing.open", drawing.clone());
    let on = |r: f64, z: f64| json!([90.0, 20.0 + r * 30f64.to_radians().det_sin(), z + r * 30f64.to_radians().det_cos()]);
    let between = json!({"silhouettes": {"a": {"face": on(5.0, 15.0), "side": "near"}, "b": {"face": on(3.0, 25.0), "side": "near"}}});
    let silhouettes = add(&mut s, view, between)["dimension"].clone();
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let radial = add(&mut s, view, json!({"radial": {"edge": hole}}))["dimension"].clone();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let linear = add(&mut s, view, json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 0]}}))["dimension"].clone();
    let ok = add(&mut s, view, json!({"length": {"edge": [40, 0, 0]}}))["dimension"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    run(&mut s, "timeline.delete", json!({"feature": "Small"}));
    lose_the_edge(&mut s);
    run(&mut s, "drawing.open", drawing);
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": silhouettes}))["status"], "lost");
    let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let call = |dimension: &Value, slot: Value, pick: Value| json!({"dimension": dimension, "slot": slot, "pick": pick});
    let front = json!({"edge": [40, 0, 25]});
    let cases = [
        (call(&length, json!("b"), front.clone()), "slots are `edge`"),
        (call(&length, json!(5), front.clone()), "slots are `edge`"),
        (call(&linear, json!("edge"), front.clone()), "slots are `a` and `b`, its corners"),
        (call(&length, json!("edge"), json!({"face": [40, 20, 0]})), "this reference is an edge: give {edge: …}"),
        (call(&linear, json!("a"), front.clone()), "this reference is a corner: give {corner: …}"),
        (call(&length, json!("edge"), json!({"edge": [40, 20, 15]})), "no edge at [40, 20, 15]"),
        (call(&length, json!("edge"), json!({"edge": [0, 0, 0]})), "[0, 0, 0] is on 3 edges"),
        (call(&length, json!("edge"), json!({"edge": {"body": "Box", "index": 999}})), "body `Box` has no edge 999"),
        (call(&length, json!("edge"), json!({"edge": {"point": [40, 0, 25], "path": [1]}})), "a repair's pick has no `path`"),
        (call(&length, json!("edge"), json!({"edge": [40, 0, 25], "face": [40, 20, 0]})), "a pick is {edge: an edge}"),
        (call(&radial, json!("edge"), json!({"edge": [40, 0, 0]})), "isn't a circle or an arc"),
        (call(&linear, json!("b"), json!({"corner": [80, 0, 0]})), "this reference still finds what it names"),
        (call(&silhouettes, json!("a"), json!({"face": on(5.0, 15.0)})), "this reference still finds what it names"),
        (call(&silhouettes, json!("b"), json!({"face": on(-5.0, 15.0)})), "both silhouettes would be on one cylinder"),
        (call(&ok, json!("edge"), front.clone()), "it reads ok: only a lost or ambiguous reference is repaired"),
        (call(&json!(ids::encode(99)), json!("edge"), front.clone()), "the drawing has no dimension"),
        (json!({"dimension": length, "slot": "edge", "pick": front, "set": {}}), "unknown field `set`"),
    ];
    for (p, why) in cases {
        let e = s.execute(REPAIR, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));
}

/// A notch splits the top front edge, so its length reads ambiguous and lists both pieces. The left
/// piece, passed back as it stands, repairs it to read that piece's 35, as one undo step.
#[test]
fn an_ambiguous_length_is_repaired_to_one_piece() {
    let (mut s, drawing, dimension) = read_once();
    run(&mut s, "solid.box", json!({"length": 10, "width": 5, "height": 5, "corner": [35, -1, 26], "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let split = inspect_of(&mut s, dimension);
    assert_eq!(split["status"], "ambiguous", "{split}");
    let left = json!({"edge": {"body": "Box", "index": edge_index(&s, [0.0, 0.0, 30.0], [35.0, 0.0, 30.0])}});
    assert!(split["candidates"].as_array().is_some_and(|c| c.contains(&left)), "{split}");
    let steps = s.undo.len();
    let repaired = run(&mut s, REPAIR, json!({"dimension": ids::encode(dimension), "slot": "edge", "pick": left}));
    reads(&repaired, 35.0, "35.00");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
}

/// A face split into pieces names each piece after the faces around it, up to 512 bytes, and an
/// edge after the faces on its sides, so an edge of such a piece has a longer name (#24361). A
/// 100 x 20 x 10 block with 25 notches along its top front edge, then a slot that splits its top in
/// two, names the left piece in 509 bytes and that piece's end edge in more than 512. A length and
/// a note on that edge, a note on its corner and a linear dimension from the corner are taken, and
/// after a save and an open each finds the same edge and corner again: the same value, the same
/// place on the sheet. The right piece's end edge, whose name is short, is the control.
#[test]
fn an_edge_whose_name_is_past_512_bytes_is_dimensioned_and_found_again_after_reopening() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 10, "body_name": "Block"}));
    for i in 0..25 {
        let corner = [2.0 + 1.5 * f64::from(i), -1.0, 9.0];
        run(&mut s, "solid.box", json!({"length": 1, "width": 2, "height": 2, "corner": corner, "operation": "cut", "body_name": "Block"}));
    }
    run(&mut s, "solid.box", json!({"length": 2, "width": 30, "height": 4, "corner": [49, -5, 8], "operation": "cut", "body_name": "Block"}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let drawing = s.drawing("test").unwrap().id;
    let left = add(&mut s, view, json!({"length": {"edge": [0, 10, 10]}}));
    reads(&left, 20.0, "20.00");
    let long = left["record"]["kind"]["length"]["edge"]["name"].as_str().unwrap().len();
    assert!(long > 512, "the left end edge's name is {long} bytes");
    let right = add(&mut s, view, json!({"length": {"edge": [100, 10, 10]}}));
    reads(&right, 20.0, "20.00");
    let short = right["record"]["kind"]["length"]["edge"]["name"].as_str().unwrap().len();
    assert!(short < 512, "the right end edge's name is {short} bytes");
    let across = add(&mut s, view, json!({"linear": {"a": [0, 20, 10], "b": [100, 20, 10], "direction": "horizontal"}}));
    reads(&across, 100.0, "100.00");
    let corner = across["record"]["kind"]["linear"]["a"]["edges"].as_array().unwrap();
    assert!(corner.iter().any(|edge| edge.as_str().unwrap().len() > 512), "the left corner names the long edge: {corner:?}");
    let note = |s: &mut Session, anchor: Value| {
        let added = s.execute("drawing.note.add", &json!({"anchor": anchor, "at": [100, 250], "content": "Deburr"})).unwrap();
        assert_eq!(added["status"], "ok", "{added}");
        added["note"].clone()
    };
    let on_edge = note(&mut s, json!({"edge": {"view": ids::encode(view), "edge": [0, 10, 10]}}));
    let on_corner = note(&mut s, json!({"corner": {"view": ids::encode(view), "corner": [0, 20, 10]}}));
    let dimensions = [&left, &right, &across].map(|d| ids::decode(d["dimension"].as_str().unwrap()).unwrap());
    let found = |s: &mut Session| {
        let dimensions = dimensions.map(|d| {
            let read = inspect_of(s, d);
            assert_eq!(read["status"], "ok", "{read}");
            // A save keeps the value it last read beside the record.
            let mut record = read["record"].clone();
            record.as_object_mut().unwrap().remove("last_good");
            [read["value"].clone(), read["text"].clone(), read["exact"].clone(), read["layout"].clone(), record]
        });
        let notes = [&on_edge, &on_corner].map(|n| {
            let read = s.execute("drawing.note.inspect", &json!({"note": n})).unwrap();
            assert_eq!(read["status"], "ok", "{read}");
            [&read["point"], &read["exact"], &read["record"]].map(Value::clone)
        });
        (dimensions, notes)
    };
    let before = found(&mut s);
    let [x, y, z] = [0, 1, 2].map(|i| before.1[1][0][i].as_f64().unwrap());
    assert!(Vec3::from([x, y, z]).dist(Vec3::from([0.0, 20.0, 10.0])) < 1e-9, "the corner note points at the left corner: {:?}", before.1[1][0]);
    let mut opened = reopened(&mut s, drawing, "long-edge-names.sc");
    assert_eq!(found(&mut opened), before, "each finds what it found before the save");
}

/// Each slot reaches its own reference of each kind of dimension, and every other slot is refused:
/// `slot` on records made up for it, with no model.
#[test]
fn each_slot_reaches_its_own_reference() {
    let edge = |name: &str| ModelEdge { body: "Box".into(), origin_feature: 1, name: format!("edge {name}"), path: Vec::new() };
    let point = |name: &str| {
        ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
            body: "Box".into(),
            origin_feature: 1,
            edges: vec![format!("corner {name}")],
            centre: false,
            end_of_first: None,
            extreme: None,
            extreme_along: None,
            path: Vec::new(),
        })
    };
    let face = |name: &str| ModelFace { body: "Box".into(), origin_feature: 1, name: format!("face {name}"), path: Vec::new() };
    let side = |name: &str| Silhouette { face: face(name), side: solidcraft_doc::drawing::measure::SilhouetteSide::Far };
    let (direction, reading) = (LinearDirection::Aligned, Reading::Projected);
    let (a, b) = (SlotParam::A, SlotParam::B);
    let mut kinds = [
        (DimensionKind::Linear { a: point("a"), b: point("b"), direction, reading }, vec![(a, "corner a"), (b, "corner b")]),
        (DimensionKind::Length { edge: edge("e"), direction, reading }, vec![(SlotParam::Edge, "edge e")]),
        (DimensionKind::Angle { a: edge("a").into(), b: AngleArm::axis(face("b")), reading, other_side: false }, vec![(a, "edge a"), (b, "face b")]),
        (DimensionKind::Radial { edge: edge("e"), diameter: false, linear: None }, vec![(SlotParam::Edge, "edge e")]),
        (
            DimensionKind::Chain { points: vec![point("0"), point("1")], direction },
            vec![(SlotParam::Point(0), "corner 0"), (SlotParam::Point(1), "corner 1")],
        ),
        (DimensionKind::Cylinder { face: face("f") }, vec![(SlotParam::Face, "face f")]),
        (DimensionKind::Sphere { face: face("f") }, vec![(SlotParam::Face, "face f")]),
        (DimensionKind::Cone { face: face("f") }, vec![(SlotParam::Face, "face f")]),
        (DimensionKind::Silhouettes { a: side("a"), b: side("b"), direction }, vec![(a, "face a"), (b, "face b")]),
        (DimensionKind::Faces { a: face("a"), b: face("b"), direction }, vec![(a, "face a"), (b, "face b")]),
    ];
    let every = [a, b, SlotParam::Edge, SlotParam::Face, SlotParam::Point(0), SlotParam::Point(1), SlotParam::Point(2)];
    for (kind, slots) in &mut kinds {
        for wanted in every {
            let reached = match slot(kind, wanted) {
                Ok(Slot::Edge(e)) => Some(e.name.clone()),
                Ok(Slot::Point(ModelPoint::Body(p))) => Some(p.edges.concat()),
                Ok(Slot::Point(ModelPoint::Intersection(_))) => Some("intersection".into()),
                Ok(Slot::Point(ModelPoint::Crossing(c))) => Some(c.crossing.edge.name.clone()),
                Ok(Slot::Point(ModelPoint::Centre(_))) => Some("centre point".into()),
                Ok(Slot::Face(f)) => Some(f.name.clone()),
                Ok(Slot::Centre(_)) => Some("centre annotation".into()),
                Ok(Slot::Arm(AngleArm::Edge(e))) => Some(e.name.clone()),
                Ok(Slot::Arm(AngleArm::Axis(line))) => Some(line.axis.name.clone()),
                Err(e) => {
                    assert!(e.to_string().contains("this dimension's slots are"), "{e}");
                    None
                }
            };
            let expected = slots.iter().find(|(s, _)| *s == wanted).map(|(_, name)| name.to_string());
            assert_eq!(reached, expected, "{wanted:?} of {kind:?}");
        }
    }
}
/// A centre kind's slots (#32487): a pitch circle's dimension's `circle`, and `a` and `b` of a
/// dimension between centres or of an angle between centre lines. A centre annotation there is a
/// centre slot; a model point or edge among them is the model slot a linear or angle dimension has.
#[test]
fn each_centre_slot_reaches_its_own_reference() {
    use solidcraft_doc::drawing::dimension::{AngleLine, CentreEnd};

    let edge = ModelEdge { body: "Box".into(), origin_feature: 1, name: "edge e".into(), path: Vec::new() };
    let point = ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
        body: "Box".into(),
        origin_feature: 1,
        edges: vec!["corner p".into()],
        centre: false,
        end_of_first: None,
        extreme: None,
        extreme_along: None,
        path: Vec::new(),
    });
    let (direction, reading) = (LinearDirection::Aligned, Reading::Projected);
    let reached = |kind: &mut DimensionKind, wanted: SlotParam| match slot(kind, wanted) {
        Ok(Slot::Centre(_)) => Some("centre annotation".to_string()),
        Ok(Slot::Point(ModelPoint::Body(p))) => Some(p.edges.concat()),
        Ok(Slot::Edge(e)) => Some(e.name.clone()),
        Ok(_) => Some("another slot".into()),
        Err(e) => {
            assert!(e.to_string().contains("this dimension's slots are"), "{e}");
            None
        }
    };
    let mut pitch = DimensionKind::Pitch { circle: 7, diameter: true };
    assert_eq!(reached(&mut pitch, SlotParam::Circle).as_deref(), Some("centre annotation"));
    assert_eq!(reached(&mut pitch, SlotParam::A), None);
    let mut centres = DimensionKind::Centres { a: CentreEnd::Mark(7), b: CentreEnd::Point(point), direction, reading };
    assert_eq!(reached(&mut centres, SlotParam::A).as_deref(), Some("centre annotation"));
    assert_eq!(reached(&mut centres, SlotParam::B).as_deref(), Some("corner p"));
    assert_eq!(reached(&mut centres, SlotParam::Circle), None);
    let mut angle =
        DimensionKind::CentreAngle { a: AngleLine::Edge(edge.clone()), b: AngleLine::Radius { circle: 7, hole: edge }, reading, other_side: false };
    assert_eq!(reached(&mut angle, SlotParam::A).as_deref(), Some("edge e"));
    assert_eq!(reached(&mut angle, SlotParam::B).as_deref(), Some("centre annotation"), "a radius is named by its circle");
}

/// A read changes nothing in the document: no undo step, nothing to save, the same document. Only
/// the file's copy has the value, and a session that read nothing copies nothing.
#[test]
fn a_read_stays_out_of_the_document() {
    let (mut s, drawing, dimension) = read_once();
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let path = std::env::temp_dir().join(format!("solidcraft-last-good-read-{}.json", std::process::id()));
    run(&mut s, "file.save_as", json!({"path": path}));
    let (doc, steps) = (s.doc.clone(), s.undo.len());
    inspect_of(&mut s, dimension);
    assert!(Arc::ptr_eq(&s.doc, &doc) && s.undo.len() == steps && !s.is_dirty());
    assert_eq!(s.doc.drawing(drawing).unwrap().dimension(dimension).unwrap().last_good, None, "only in the file's copy");
    assert_eq!(s.design().drawing(drawing).unwrap().dimension(dimension).unwrap().last_good, Some(80.0));
    let opened = Session::new(solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap());
    let _ = std::fs::remove_file(&path);
    assert!(matches!(opened.design(), std::borrow::Cow::Borrowed(_)), "nothing read: nothing to copy");
    assert_eq!(opened.doc.drawing(drawing).unwrap().dimension(dimension).unwrap().last_good, Some(80.0));
    let bytes = solidcraft_io::write_design(&opened.design()).unwrap();
    assert_eq!(solidcraft_io::write_design(&solidcraft_io::read_design(&bytes).unwrap()).unwrap(), bytes, "save, open, save: the same bytes");
}

/// A saved value is only ever what it last read: measured now, a dimension reads the model and has
/// no last good value, whatever the file said. A newer read replaces the saved one, in the session
/// and through the next save.
#[test]
fn a_saved_last_good_value_never_reads_as_the_value() {
    let (mut s, drawing, dimension) = read_once();
    s.dimension_values.insert((drawing, dimension), 55.5);
    let mut opened = reopened(&mut s, drawing, "seeded.json");
    let read = inspect_of(&mut opened, dimension);
    reads(&read, 80.0, "80.00");
    assert_eq!(read["record"]["last_good"], json!(55.5), "as saved");
    assert!(read.get("last_good").is_none(), "measured now: {read}");
    run(&mut opened, "drawing.close", json!({}));
    lose_the_edge(&mut opened);
    run(&mut opened, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    assert_eq!(inspect_of(&mut opened, dimension)["last_good"], json!(80.0), "this session's read comes first");
    run(&mut opened, "drawing.close", json!({}));
    let mut again = reopened(&mut opened, drawing, "again.json");
    assert_eq!(inspect_of(&mut again, dimension)["last_good"], json!(80.0), "and replaces the saved one");
}

/// An angle saves its last good value in radians and gives it in degrees, as it gives its value.
#[test]
fn a_lost_angle_gives_its_saved_value_in_degrees() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    let added = add(&mut s, view, json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}));
    let dimension = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    run(&mut s, "drawing.close", json!({}));
    lose_the_edge(&mut s);
    let mut opened = reopened(&mut s, drawing, "angle.json");
    let read = inspect_of(&mut opened, dimension);
    assert_eq!(read["status"], json!("lost"), "{read}");
    assert!((read["record"]["last_good"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{read}");
    assert!((read["last_good"].as_f64().unwrap() - 90.0).abs() < 1e-9, "{read}");
}

/// A model can read past the largest number a drawing saves: that value isn't saved, so the file
/// still opens, and the dimension has none.
#[test]
fn a_value_past_what_a_drawing_saves_leaves_the_file_able_to_open() {
    let (mut s, drawing, dimension) = read_once();
    s.dimension_values.insert((drawing, dimension), 2e9);
    let mut opened = reopened(&mut s, drawing, "huge.json");
    assert!(inspect_of(&mut opened, dimension)["record"].get("last_good").is_none());
}

/// A background save runs on a scratch copy of the session, and an autosave on its own snapshot:
/// both keep what the dimensions last read, so a recovered design has it too.
#[test]
fn background_saves_and_autosaves_keep_the_last_good_value() {
    let (s, drawing, dimension) = read_once();
    let last_good = |doc: &solidcraft_doc::Document| doc.drawing(drawing).unwrap().dimension(dimension).unwrap().last_good;
    assert_eq!(last_good(&s.scratch().design()), Some(80.0));
    let dir = std::env::temp_dir().join(format!("solidcraft-last-good-autosave-{}", std::process::id()));
    let mut saver = crate::recovery::Autosaver::new(&dir, std::time::Duration::from_secs(3600)).unwrap();
    assert!(saver.save(&s).unwrap());
    drop(saver);
    let found = crate::recovery::orphans(&dir);
    let (doc, _) = crate::recovery::load(&dir, &found[0].id).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(last_good(&doc), Some(80.0));
}

/// What this session read goes with this design: opening another one starts with none, so it can't
/// reach that design's file, even a copy with the same ids.
#[test]
fn opening_a_design_starts_with_no_last_good_values() {
    let (mut s, _, _) = read_once();
    let path = std::env::temp_dir().join(format!("solidcraft-last-good-open-{}.json", std::process::id()));
    std::fs::write(&path, solidcraft_io::write_design(&s.doc).unwrap()).unwrap();
    run(&mut s, "doc.open", json!({"path": path}));
    let _ = std::fs::remove_file(&path);
    assert!(s.dimension_values.is_empty());
}

/// A view copied to a sheet brings its dimensions with what they saved: the same references, read
/// on the same view direction.
#[test]
fn a_copied_dimension_keeps_its_saved_value() {
    let (mut s, drawing, dimension) = read_once();
    let mut opened = reopened(&mut s, drawing, "copy.json");
    let view = opened.drawing("test").unwrap().dimension(dimension).unwrap().view;
    run(&mut opened, "drawing.view.copy_to_sheet", json!({"view": ids::encode(view), "sheet": "Sheet 1", "position_mm": [100, 100]}));
    let d = opened.drawing("test").unwrap();
    let copy = d.dimensions.iter().find(|x| x.id != dimension).unwrap();
    assert_eq!(copy.last_good, Some(80.0));
}

fn workshop_plate_round_index(s: &Session, body: &str, centre: [f64; 3], radius: f64) -> usize {
    let centre = Vec3::from(centre);
    let state = s.model.state();
    let mesh = state.body(body).unwrap().mesh();
    mesh.edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - radius).abs() < 1e-6)).unwrap()
}

/// One command-script plate with two independently authored, positioned bore dimensions.
fn workshop_plate_dimensions() -> (Session, u64, Value, Value) {
    let (mut s, top) = milestone_plate_script();
    let top = top["view"].clone();
    let drawing = s.drawing("test").unwrap().id;
    let bore1 = json!({"body": "Plate", "index": workshop_plate_round_index(&s, "Plate", [20.0, 20.0, 20.0], 5.0)});
    let bore2 = json!({"body": "Plate", "index": workshop_plate_round_index(&s, "Plate", [60.0, 50.0, 20.0], 5.0)});
    let first = run(&mut s, "drawing.dimension.add", json!({"view": top, "kind": {"radial": {"edge": bore1}}, "text": {"at": [12.0, 24.0]}}));
    let second = run(&mut s, "drawing.dimension.add", json!({"view": top, "kind": {"radial": {"edge": bore2}}, "text": {"at": [-18.0, 15.0]}}));
    reads(&first, 10.0, "⌀10.00");
    reads(&second, 10.0, "⌀10.00");
    assert_ne!(first["dimension"], second["dimension"], "each bore needs its own dimension");
    (s, drawing, first, second)
}

/// A lost workshop bore retains its last Ø10 measurement without becoming a live value.
fn reads_lost_bore(reply: &Value) {
    assert_eq!(reply["status"], "lost", "{reply}");
    assert!(reply.get("value").is_none(), "{reply}");
    assert!(reply["why"].as_str().is_some_and(|why| !why.is_empty()), "{reply}");
    assert!(reply["last_good"].as_f64().is_some_and(|value| (value - 10.0).abs() < 1e-9), "last measured diameter must stay ⌀10: {reply}");
}

/// Changing Bore1's diameter updates its measurement without rebinding the reference.
#[test]
fn changing_a_bores_diameter_keeps_its_dimension() {
    let (mut s, drawing, first, second) = workshop_plate_dimensions();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "bore1_d", "expression": "12 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));

    let changed = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(changed["record"]["kind"], first["record"]["kind"], "Bore1 reference moved");
    reads(&changed, 12.0, "⌀12.00");
    let other = run(&mut s, "drawing.dimension.inspect", json!({"dimension": second["dimension"]}));
    assert_eq!(other["record"]["kind"], second["record"]["kind"], "Bore2 reference moved");
    reads(&other, 10.0, "⌀10.00");
}

/// Deleting Bore1 loses its own measured reference without rebinding it to Bore2.
#[test]
fn deleting_a_bore_loses_its_dimension_and_never_moves_it() {
    let (mut s, drawing, first, second) = workshop_plate_dimensions();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Bore1"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));

    let lost = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(lost["record"]["kind"], first["record"]["kind"], "deleted Bore1 reference moved");
    reads_lost_bore(&lost);
    let surviving = run(&mut s, "drawing.dimension.inspect", json!({"dimension": second["dimension"]}));
    assert_eq!(surviving["record"]["kind"], second["record"]["kind"], "Bore2 reference moved");
    reads(&surviving, 10.0, "⌀10.00");
}

/// Undo and redo of a bore resize leave the authored drawing and labels unchanged.
#[test]
fn undo_and_redo_a_diameter_change_keep_its_dimension() {
    let (mut s, drawing, first, second) = workshop_plate_dimensions();
    let authored = s.drawing("test").unwrap().to_json().unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "bore1_d", "expression": "12 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let changed = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(changed["record"]["kind"], first["record"]["kind"]);
    reads(&changed, 12.0, "⌀12.00");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), authored, "model undo changed the authored drawing");
    let undone = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(undone["record"]["kind"], first["record"]["kind"]);
    reads(&undone, 10.0, "⌀10.00");
    let other = run(&mut s, "drawing.dimension.inspect", json!({"dimension": second["dimension"]}));
    assert_eq!(other["record"]["kind"], second["record"]["kind"]);
    reads(&other, 10.0, "⌀10.00");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), authored, "model redo changed the authored drawing");
    let redone = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(redone["record"]["kind"], first["record"]["kind"]);
    reads(&redone, 12.0, "⌀12.00");
    let other = run(&mut s, "drawing.dimension.inspect", json!({"dimension": second["dimension"]}));
    assert_eq!(other["record"]["kind"], second["record"]["kind"]);
    reads(&other, 10.0, "⌀10.00");
}

/// Undo and redo of deleting Bore1 preserve both authored references and their positions.
#[test]
fn undo_and_redo_a_deleted_bore_restore_its_dimension() {
    let (mut s, drawing, first, second) = workshop_plate_dimensions();
    let authored = s.drawing("test").unwrap().to_json().unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Bore1"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let deleted = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(deleted["record"]["kind"], first["record"]["kind"]);
    reads_lost_bore(&deleted);
    let other = run(&mut s, "drawing.dimension.inspect", json!({"dimension": second["dimension"]}));
    assert_eq!(other["record"]["kind"], second["record"]["kind"]);
    reads(&other, 10.0, "⌀10.00");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), authored, "undo changed authored drawing");
    let recovered = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(recovered["record"]["kind"], first["record"]["kind"]);
    reads(&recovered, 10.0, "⌀10.00");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), authored, "redo changed authored drawing");
    let lost_again = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
    assert_eq!(lost_again["record"]["kind"], first["record"]["kind"]);
    reads_lost_bore(&lost_again);
    let other = run(&mut s, "drawing.dimension.inspect", json!({"dimension": second["dimension"]}));
    assert_eq!(other["record"]["kind"], second["record"]["kind"]);
    reads(&other, 10.0, "⌀10.00");
}

/// Save/reopen keeps the workshop plate's references, authored positions and lost value.
#[test]
fn reopening_a_plate_keeps_dimensions_and_a_lost_bores_last_value() {
    for state in ["unchanged", "resized", "deleted"] {
        let (mut s, drawing, first, second) = workshop_plate_dimensions();
        run(&mut s, "drawing.close", json!({}));
        match state {
            "resized" => {
                run(&mut s, "parameters.change", json!({"name": "bore1_d", "expression": "12 mm"}));
            }
            "deleted" => {
                run(&mut s, "timeline.delete", json!({"feature": "Bore1"}));
            }
            _ => {}
        }
        run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
        if state == "deleted" {
            let lost = run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
            assert_eq!(lost["record"]["kind"], first["record"]["kind"]);
            reads_lost_bore(&lost);
        } else {
            let expected = if state == "resized" { 12.0 } else { 10.0 };
            let text = if state == "resized" { "⌀12.00" } else { "⌀10.00" };
            reads(&run(&mut s, "drawing.dimension.inspect", json!({"dimension": first["dimension"]})), expected, text);
        }
        let mut opened = reopened(&mut s, drawing, &format!("w23a-e2e04-{state}.solidcraft"));
        let bore1 = run(&mut opened, "drawing.dimension.inspect", json!({"dimension": first["dimension"]}));
        let bore2 = run(&mut opened, "drawing.dimension.inspect", json!({"dimension": second["dimension"]}));
        assert_eq!(bore1["record"]["kind"], first["record"]["kind"], "{state}: Bore1 reference changed");
        assert_eq!(bore2["record"]["kind"], second["record"]["kind"], "{state}: Bore2 reference changed");
        assert_eq!(bore1["record"]["text"], first["record"]["text"], "{state}: Bore1 label moved");
        assert_eq!(bore2["record"]["text"], second["record"]["text"], "{state}: Bore2 label moved");
        reads(&bore2, 10.0, "⌀10.00");
        match state {
            "resized" => reads(&bore1, 12.0, "⌀12.00"),
            "deleted" => reads_lost_bore(&bore1),
            _ => reads(&bore1, 10.0, "⌀10.00"),
        }
    }
}

/// The workshop plate's width as a dimension between its two side faces, which the top view sees
/// edge-on (R1, #11871). It reads 80; with the width changed to 100 while the drawing is closed, the
/// same dimension reads 100 when it is opened again, and 80 after the change is undone.
#[test]
fn the_plates_width_between_its_side_faces_follows_a_width_change() {
    let (mut s, top) = milestone_plate_script();
    let top = top["view"].clone();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let width = run(&mut s, ADD, json!({"view": top, "kind": {"faces": {"a": [50, 0, 10], "b": [50, 80, 10]}}}));
    reads(&width, 80.0, "80.00");
    let after = |s: &mut Session, id: &str, p: Value| {
        run(s, "drawing.close", json!({}));
        run(s, id, p);
        run(s, "drawing.open", drawing.clone());
        let read = run(s, INSPECT, json!({"dimension": width["dimension"]}));
        assert_eq!(read["record"]["kind"], width["record"]["kind"], "the side faces' reference moved: {read}");
        read
    };
    reads(&after(&mut s, "parameters.change", json!({"name": "width", "expression": "100 mm"})), 100.0, "100.00");
    reads(&after(&mut s, "edit.undo", json!({})), 80.0, "80.00");
}

/// Bore1 suppressed reads `suppressed`, not lost (#11823), and keeps its reference; on again, the
/// same dimension reads Ø10 `ok`; deleted, it is lost and never moves to Bore2. Bore2 reads Ø10
/// throughout. Every model edit is made with the drawing closed.
#[test]
fn a_suppressed_bore_says_so_and_its_dimension_comes_back() {
    let (mut s, drawing, first, second) = workshop_plate_dimensions();
    let drawing = json!({"drawing": ids::encode(drawing)});
    let after = |s: &mut Session, id: &str, p: Value| {
        run(s, "drawing.close", json!({}));
        run(s, id, p);
        run(s, "drawing.open", drawing.clone());
        let [one, two] = [&first, &second].map(|d| run(s, INSPECT, json!({"dimension": d["dimension"]})));
        assert_eq!(one["record"]["kind"], first["record"]["kind"], "Bore1 reference moved: {one}");
        assert_eq!(two["record"]["kind"], second["record"]["kind"], "Bore2 reference moved: {two}");
        reads(&two, 10.0, "⌀10.00");
        one
    };
    let off = after(&mut s, "timeline.suppress", json!({"feature": "Bore1", "suppressed": true}));
    assert_eq!(off["status"], "suppressed", "{off}");
    let on = after(&mut s, "timeline.suppress", json!({"feature": "Bore1", "suppressed": false}));
    reads(&on, 10.0, "⌀10.00");
    reads_lost_bore(&after(&mut s, "timeline.delete", json!({"feature": "Bore1"})));
}

/// What the plate's five dimensions read on its own model: Bore1 Ø, Bore2 Ø, the width, the length
/// and Bore1's centre to Bore2's.
const PLATE: [f64; 5] = [10.0, 10.0, 80.0, 100.0, 50.0];

/// The workshop plate's top view with five dimensions: Bore1 Ø10, Bore2 Ø10, the width between the
/// side faces (80), the length between the ends (100) and Bore1's centre to Bore2's, aligned (50;
/// they are 40 across and 30 up), each centre named by its bore's rim (#9249). The session, the
/// view's id and the five as added, in that order.
fn plate_with_five() -> (Session, u64, [Value; 5]) {
    let (mut s, _, first, second) = workshop_plate_dimensions();
    let view = first["view"].clone();
    let rim = |s: &Session, at: [f64; 3]| json!({"centre": {"body": "Plate", "index": workshop_plate_round_index(s, "Plate", at, 5.0)}});
    let (one, two) = (rim(&s, [20.0, 20.0, 20.0]), rim(&s, [60.0, 50.0, 20.0]));
    let mut put = |kind: Value| run(&mut s, ADD, json!({"view": view, "kind": kind}));
    let width = put(json!({"faces": {"a": [50, 0, 10], "b": [50, 80, 10]}}));
    let length = put(json!({"faces": {"a": [0, 40, 10], "b": [100, 40, 10]}}));
    let centres = put(json!({"linear": {"a": one, "b": two}}));
    let five = [first, second, width, length, centres];
    read_as(&mut s, &five, PLATE);
    let view = ids::decode(view.as_str().unwrap()).unwrap();
    (s, view, five)
}

/// Each of `five` read now, by the reference it was added with: `ok` with `values` in order, the
/// bores' as diameters.
fn read_as(s: &mut Session, five: &[Value; 5], values: [f64; 5]) {
    for (i, (added, value)) in five.iter().zip(values).enumerate() {
        let read = run(s, INSPECT, json!({"dimension": added["dimension"]}));
        assert_eq!(read["record"]["kind"], added["record"]["kind"], "dimension {i}'s reference moved: {read}");
        let text = if i < 2 { format!("⌀{value:.2}") } else { format!("{value:.2}") };
        reads(&read, value, &text);
    }
}

/// Each of the plate's parameters changed with the drawing closed moves only what it drives: Bore1's
/// diameter to 12, Bore2's to 8, the width to 100 and the length to 120, each read and undone back to
/// the plate with the authored drawing unchanged; then all four at once, undone one by one to the
/// plate and redone to all four. The bores' centres stay 50 apart throughout.
#[test]
fn the_plates_five_dimensions_follow_each_parameter_and_its_undo() {
    let (mut s, _, five) = plate_with_five();
    let authored = s.drawing("test").unwrap().to_json().unwrap();
    let changes = [("bore1_d", "12 mm", 0, 12.0), ("bore2_d", "8 mm", 1, 8.0), ("width", "100 mm", 2, 100.0), ("length", "120 mm", 3, 120.0)];
    for (name, expression, at, value) in changes {
        in_the_model(&mut s, "parameters.change", json!({"name": name, "expression": expression}));
        let mut values = PLATE;
        values[at] = value;
        read_as(&mut s, &five, values);
        in_the_model(&mut s, "edit.undo", json!({}));
        read_as(&mut s, &five, PLATE);
        assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), authored, "{name}: the model's undo changed the authored drawing");
    }
    let all = [12.0, 8.0, 100.0, 120.0, 50.0];
    for (name, expression, _, _) in changes {
        in_the_model(&mut s, "parameters.change", json!({"name": name, "expression": expression}));
    }
    read_as(&mut s, &five, all);
    for _ in changes {
        in_the_model(&mut s, "edit.undo", json!({}));
    }
    read_as(&mut s, &five, PLATE);
    for _ in changes {
        in_the_model(&mut s, "edit.redo", json!({}));
    }
    read_as(&mut s, &five, all);
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), authored, "the model's redo changed the authored drawing");
}

/// Bore1's centre to Bore2's, each named by its rim (R2, #9249): 50 aligned, 40 across and 30 up the
/// top view. A new diameter moves no centre; Bore1 suppressed, all three say so; deleted, all three
/// are lost with their last values and read nothing else, while Bore2 reads Ø10; undone, they read
/// again; deleted again, they keep their last values through save and reopen.
#[test]
fn the_bores_centres_stay_put_and_a_lost_bore_takes_its_centre_dimensions() {
    let (mut s, view, five) = plate_with_five();
    let id = s.drawing("test").unwrap().id;
    let rim = |s: &Session, at: [f64; 3]| json!({"centre": {"body": "Plate", "index": workshop_plate_round_index(s, "Plate", at, 5.0)}});
    let (one, two) = (rim(&s, [20.0, 20.0, 20.0]), rim(&s, [60.0, 50.0, 20.0]));
    let mut put =
        |direction: &str| run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"linear": {"a": one, "b": two, "direction": direction}}}));
    let (across, up) = (put("horizontal"), put("vertical"));
    let three = [five[4].clone(), across, up];
    let values = [50.0, 40.0, 30.0];
    let read = |s: &mut Session| -> Vec<Value> {
        let one = |d: &Value| {
            let read = run(s, INSPECT, json!({"dimension": d["dimension"]}));
            assert_eq!(read["record"]["kind"], d["record"]["kind"], "a centre's reference moved: {read}");
            read
        };
        three.iter().map(one).collect()
    };
    let all_ok = |reads_now: Vec<Value>| {
        for (r, v) in reads_now.iter().zip(values) {
            reads(r, v, &format!("{v:.2}"));
        }
    };
    let all_lost = |reads_now: Vec<Value>| {
        for (r, v) in reads_now.iter().zip(values) {
            assert_eq!(r["status"], "lost", "{r}");
            assert!(r.get("value").is_none() && r.get("text").is_none(), "a lost centre reads nothing: {r}");
            assert!(r["why"].as_str().is_some_and(|why| !why.is_empty()), "{r}");
            assert!(r["last_good"].as_f64().is_some_and(|last| (last - v).abs() < 1e-9), "its last value is {v}: {r}");
        }
    };
    all_ok(read(&mut s));
    in_the_model(&mut s, "parameters.change", json!({"name": "bore1_d", "expression": "12 mm"}));
    all_ok(read(&mut s));
    in_the_model(&mut s, "edit.undo", json!({}));
    in_the_model(&mut s, "timeline.suppress", json!({"feature": "Bore1", "suppressed": true}));
    assert!(read(&mut s).iter().all(|r| r["status"] == "suppressed" && r.get("value").is_none()), "{:?}", read(&mut s));
    in_the_model(&mut s, "timeline.suppress", json!({"feature": "Bore1", "suppressed": false}));
    all_ok(read(&mut s));
    in_the_model(&mut s, "timeline.delete", json!({"feature": "Bore1"}));
    all_lost(read(&mut s));
    reads(&run(&mut s, INSPECT, json!({"dimension": five[1]["dimension"]})), 10.0, "⌀10.00");
    in_the_model(&mut s, "edit.undo", json!({}));
    all_ok(read(&mut s));
    in_the_model(&mut s, "edit.redo", json!({}));
    all_lost(read(&mut s));
    let mut opened = reopened(&mut s, id, "w23a-centres.solidcraft");
    all_lost(read(&mut opened));
}

/// Sheet 1 of the drawing open, drawn at once, as the sheet page and an export draw it.
fn sheet_now(s: &Session) -> crate::drawing_scene::SheetScene {
    let d = s.drawing("test").unwrap().clone();
    crate::drawing_scene::build(s, &d, d.sheets[0].id).unwrap()
}

/// `added`'s lines on `sheet` as JSON, if it is drawn.
fn lines_of(sheet: &crate::drawing_scene::SheetScene, added: &Value) -> Option<Value> {
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    sheet.scene.groups.iter().find(|g| g.object == id).map(|g| serde_json::to_value(g).unwrap())
}

/// Whether `a` and `b` are the same JSON, every whole number exactly and every other within 1e-9:
/// a model evaluated again can move a point by a rounding.
fn near_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_u64(), y.as_u64()) {
            (Some(x), Some(y)) => x == y,
            _ => x.as_f64().zip(y.as_f64()).is_some_and(|(x, y)| (x - y).abs() < 1e-9),
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| near_json(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| near_json(v, w))),
        _ => a == b,
    }
}

/// Whether two of [`lines_of`]'s answers are the same lines, as [`near_json`] has it.
fn same_lines(a: &Option<Value>, b: &Option<Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => near_json(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// `sheet`'s scene as JSON.
fn scene_of(sheet: &crate::drawing_scene::SheetScene) -> Value {
    serde_json::to_value(&sheet.scene).unwrap()
}

/// Where `added` stands on `sheet`.
fn state_of<'a>(sheet: &'a crate::drawing_scene::SheetScene, added: &Value) -> &'a crate::drawing_scene::DimensionState {
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    sheet.dimensions.iter().find(|d| d.dimension == id).unwrap()
}

/// How far apart the tips of `added`'s two arrowheads are on `sheet`, in paper millimetres.
fn tips_apart(sheet: &crate::drawing_scene::SheetScene, added: &Value) -> f64 {
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    let group = sheet.scene.groups.iter().find(|g| g.object == id).unwrap();
    let tips: Vec<cad_values::Vec2> = group
        .items
        .iter()
        .filter_map(|item| match item {
            solidcraft_geom::paper::Item::Fill { region } => Some(region.outer.segs[0].start()),
            _ => None,
        })
        .collect();
    assert_eq!(tips.len(), 2, "{}: {tips:?}", added["dimension"]);
    tips[0].dist(tips[1])
}

/// The box round view `view`'s lines on `sheet`, as `[min, max]` on paper.
fn view_box(sheet: &crate::drawing_scene::SheetScene, view: u64) -> [[f64; 2]; 2] {
    let o = sheet.objects.iter().find(|o| o.object == view).unwrap();
    [[o.bounds_mm.min.x, o.bounds_mm.min.y], [o.bounds_mm.max.x, o.bounds_mm.max.y]]
}

/// Whether two boxes are the same within 1e-6 mm.
fn same_box(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-6)
}

/// The plate's sheet as the model has it (#8288 E2E-01 to E2E-04 on paper; no text yet): its top
/// view at 1:2 round (150, 180), 50 x 40, with all five dimensions drawn, the width's arrowheads 40
/// apart, the length's 50 and the centres' 25. Bore1 at Ø12 redraws the view and Bore1's dimension,
/// and the others stay where they were. Bore1 deleted leaves out its two dimensions, which
/// `drawing.scene` and `drawing.status` say are lost, keeps the other three where they were and
/// still exports. Each undo draws the sheet again as it was, every point within 1e-9 mm, and exports
/// the same SVG. The length at 120 widens the view to 60 round the same place and the length's
/// arrowheads to 60, and a save and reopen draws the same sheet.
#[test]
fn the_plates_sheet_draws_what_the_model_has_and_the_same_after_undo() {
    let (mut s, view, five) = plate_with_five();
    let id = s.drawing("test").unwrap().id;
    let svg = |s: &mut Session| run(s, "drawing.export", json!({"sheet": "Sheet 1"}))["svg"].as_str().unwrap().to_string();
    let view_lines =
        |sheet: &crate::drawing_scene::SheetScene| sheet.scene.groups.iter().find(|g| g.object == view).map(|g| serde_json::to_value(g).unwrap());
    let base = sheet_now(&s);
    let base_svg = svg(&mut s);
    let as_it_was = |s: &mut Session, label: &str| {
        assert!(near_json(&scene_of(&sheet_now(s)), &scene_of(&base)), "{label}: the sheet isn't drawn as it was");
        assert_eq!(svg(s), base_svg, "{label}: the export isn't the one it was");
    };
    assert!(base.views.iter().all(|v| v.status.name() == "drawn"), "{:?}", base.views);
    assert!(same_box(view_box(&base, view), [[125.0, 160.0], [175.0, 200.0]]), "{:?}", view_box(&base, view));
    for added in &five {
        let state = state_of(&base, added);
        assert!(state.drawn && state.status == Status::Ok, "{state:?}");
    }
    for (at, apart) in [(2, 40.0), (3, 50.0), (4, 25.0)] {
        assert!((tips_apart(&base, &five[at]) - apart).abs() < 1e-6, "dimension {at}: {}", tips_apart(&base, &five[at]));
    }

    in_the_model(&mut s, "parameters.change", json!({"name": "bore1_d", "expression": "12 mm"}));
    let wider = sheet_now(&s);
    assert!(!same_lines(&lines_of(&wider, &five[0]), &lines_of(&base, &five[0])), "Bore1's dimension is drawn at ⌀12");
    assert!(!same_lines(&view_lines(&wider), &view_lines(&base)), "the view draws Bore1 at ⌀12");
    for added in &five[1..] {
        assert!(same_lines(&lines_of(&wider, added), &lines_of(&base, added)), "only Bore1's dimension changes: {}", added["dimension"]);
    }
    in_the_model(&mut s, "edit.undo", json!({}));
    as_it_was(&mut s, "Bore1 at 12 undone");

    in_the_model(&mut s, "timeline.delete", json!({"feature": "Bore1"}));
    let lost = sheet_now(&s);
    for added in [&five[0], &five[4]] {
        let state = state_of(&lost, added);
        assert!(!state.drawn && matches!(state.status, Status::Lost(..)), "{state:?}");
        assert_eq!(lines_of(&lost, added), None, "a lost dimension draws nothing");
    }
    for added in &five[1..4] {
        assert!(state_of(&lost, added).drawn, "{:?}", state_of(&lost, added));
        assert!(same_lines(&lines_of(&lost, added), &lines_of(&base, added)), "{} is drawn as it was", added["dimension"]);
    }
    assert!(view_lines(&lost).is_some(), "the view is still drawn");
    let status = run(&mut s, "drawing.status", json!({}));
    let word =
        |added: &Value| status["dimensions"].as_array().unwrap().iter().find(|d| d["dimension"] == added["dimension"]).map(|d| d["status"].clone());
    let words: Vec<Option<Value>> = five.iter().map(word).collect();
    assert_eq!(words, ["lost", "ok", "ok", "ok", "lost"].map(|w| Some(json!(w))).to_vec(), "{status}");
    assert_ne!(svg(&mut s), base_svg, "the sheet with Bore1 lost still exports, without it");
    in_the_model(&mut s, "edit.undo", json!({}));
    as_it_was(&mut s, "Bore1's delete undone");

    in_the_model(&mut s, "parameters.change", json!({"name": "length", "expression": "120 mm"}));
    let longer = sheet_now(&s);
    assert!(same_box(view_box(&longer, view), [[120.0, 160.0], [180.0, 200.0]]), "{:?}", view_box(&longer, view));
    for (at, apart) in [(2, 40.0), (3, 60.0), (4, 25.0)] {
        assert!((tips_apart(&longer, &five[at]) - apart).abs() < 1e-6, "dimension {at}: {}", tips_apart(&longer, &five[at]));
    }
    assert!(five.iter().all(|added| state_of(&longer, added).drawn));
    let opened = reopened(&mut s, id, "w23a-sheet.solidcraft");
    // Saved, the design takes its file's name, which its title block shows (#19009): the sheet
    // is compared once it has its name.
    let saved = sheet_now(&s);
    let again = sheet_now(&opened);
    assert!(near_json(&scene_of(&again), &scene_of(&saved)), "the reopened sheet draws the same");
}

/// Fillets that take the plate's corners leave its faces measured (#11871): the upright edge where
/// the near end meets the front side, rounded 5, and the top edge along the front side, rounded 2.
/// The width still reads 80 and the length 100, and the bores and their centres as they were; each
/// fillet undone, the same.
#[test]
fn fillets_on_the_plates_corners_leave_its_five_dimensions_read() {
    let (mut s, _, five) = plate_with_five();
    for (edge, radius) in [([0, 0, 10], 5), ([50, 0, 20], 2)] {
        in_the_model(&mut s, "solid.fillet", json!({"body": "Plate", "radius": radius, "edges": [edge]}));
        read_as(&mut s, &five, PLATE);
        in_the_model(&mut s, "edit.undo", json!({}));
        read_as(&mut s, &five, PLATE);
    }
}

/// A dimension on a hole that an undo took away stays lost when a new hole is made, whatever id the
/// new hole gets (gap 2 on #4892, #5308): Bore3, Ø6 at (80, 20), gets a dimension; the hole is
/// undone, and the dimension is lost with its last value 6; then Bore4, Ø8 at (80, 60), is made.
/// The dimension stays lost with its last value 6 and reads nothing of Bore4, and Bore1 and Bore2
/// still read Ø10. Every model edit is made with the drawing closed.
#[test]
fn a_new_hole_never_takes_the_dimension_of_an_undone_one() {
    let (mut s, _, first, second) = workshop_plate_dimensions();
    let hole = |name: &str, at: [f64; 3], diameter: f64| json!({"position": at, "direction": [0, 0, -1], "diameter": diameter, "name": name, "type": "simple"});
    in_the_model(&mut s, "solid.hole", hole("Bore3", [80.0, 20.0, 20.0], 6.0));
    let rim = json!({"body": "Plate", "index": workshop_plate_round_index(&s, "Plate", [80.0, 20.0, 20.0], 3.0)});
    let on_bore3 = run(&mut s, ADD, json!({"view": first["view"], "kind": {"radial": {"edge": rim}}}));
    reads(&on_bore3, 6.0, "⌀6.00");
    let lost_as_bore3 = |read: &Value| {
        assert_eq!(read["record"]["kind"], on_bore3["record"]["kind"], "Bore3's reference moved: {read}");
        assert_eq!(read["status"], "lost", "Bore3's dimension reads another hole: {read}");
        assert!(read.get("value").is_none() && read.get("text").is_none(), "a lost dimension reads nothing: {read}");
        assert!(read["last_good"].as_f64().is_some_and(|last| (last - 6.0).abs() < 1e-9), "its last value is 6: {read}");
    };
    in_the_model(&mut s, "edit.undo", json!({}));
    lost_as_bore3(&run(&mut s, INSPECT, json!({"dimension": on_bore3["dimension"]})));
    in_the_model(&mut s, "solid.hole", hole("Bore4", [80.0, 60.0, 20.0], 8.0));
    lost_as_bore3(&run(&mut s, INSPECT, json!({"dimension": on_bore3["dimension"]})));
    for bore in [&first, &second] {
        reads(&run(&mut s, INSPECT, json!({"dimension": bore["dimension"]})), 10.0, "⌀10.00");
    }
}

/// The lost reference of `added`, read now: `lost` with Bore1's last Ø10, its record as `record`.
fn lost_again(s: &mut Session, added: &Value, record: &Value) -> Value {
    let read = run(s, INSPECT, json!({"dimension": added["dimension"]}));
    reads_lost_bore(&read);
    assert_eq!(&read["record"], record, "a lost dimension keeps its record: {read}");
    read
}

/// The edge name in a radial dimension's record.
fn rim_name(record: &Value) -> &Value {
    &record["kind"]["radial"]["edge"]["name"]
}

/// Bore1's rim rounded 1 with the drawing closed (#4892 B5): its edge is gone, so Bore1's
/// dimension is lost with its last Ø10 and some leads, and Bore2 still reads Ø10. Repaired to the
/// circle where the round meets the bore, 1 below the top, it reads Ø10 again as one undo step, with
/// its id, view and text place, and only the edge's name changed. Undone it's lost with the same
/// leads, redone it reads; the same after save and reopen, where the file's copy also keeps the last
/// value. With the round undone the repaired reference is lost and stays as it was put, and with the
/// round redone it reads again. The repair undone and then the round,
/// Bore1's dimension reads Ø10 by its first record.
#[test]
fn a_rounded_bore_rim_is_lost_and_a_repair_reads_it_again() {
    let (mut s, id, first, second) = workshop_plate_dimensions();
    in_the_model(&mut s, "solid.fillet", json!({"body": "Plate", "radius": 1, "edges": [[25, 20, 20]]}));
    let lost = lost_again(&mut s, &first, &first["record"]);
    reads(&run(&mut s, INSPECT, json!({"dimension": second["dimension"]})), 10.0, "⌀10.00");
    let leads = lost["candidates"].as_array().cloned().unwrap_or_default();
    let pick = json!({"edge": {"body": "Plate", "index": workshop_plate_round_index(&s, "Plate", [20.0, 20.0, 19.0], 5.0)}});
    assert!(leads.contains(&pick), "the bore's circle 1 below the top is a lead: {leads:?}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let steps = s.undo.len();
    let repaired = run(&mut s, REPAIR, json!({"dimension": first["dimension"], "slot": "edge", "pick": pick}));
    reads(&repaired, 10.0, "⌀10.00");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!((&repaired["dimension"], &repaired["view"]), (&first["dimension"], &first["view"]));
    assert_ne!(rim_name(&repaired["record"]), rim_name(&first["record"]), "{repaired}");
    let mut renamed = first["record"].clone();
    renamed["kind"]["radial"]["edge"]["name"] = rim_name(&repaired["record"]).clone();
    assert_eq!(renamed, repaired["record"], "only the edge's name changed");
    assert_eq!(repaired["record"]["text"], json!({"at": [12.0, 24.0]}));
    let after = s.drawing("test").unwrap().to_json().unwrap();

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "the repair undone");
    let again = lost_again(&mut s, &first, &first["record"]);
    assert_eq!(again["candidates"], lost["candidates"], "the same leads");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after, "the repair redone");
    reads(&run(&mut s, INSPECT, json!({"dimension": first["dimension"]})), 10.0, "⌀10.00");

    let mut opened = reopened(&mut s, id, "w23-repair-rounded-rim.solidcraft");
    let read = run(&mut opened, INSPECT, json!({"dimension": first["dimension"]}));
    reads(&read, 10.0, "⌀10.00");
    // The file's copy of a record also keeps its last good value.
    let mut saved = read["record"].clone();
    let last_good = saved.as_object_mut().and_then(|record| record.remove("last_good"));
    // The bore measures 10 to within rounding (9.999999999999995 on solidcore), as `reads` takes it.
    assert!(last_good.as_ref().and_then(Value::as_f64).is_some_and(|v| (v - 10.0).abs() < 1e-9), "{read}");
    assert_eq!(saved, repaired["record"], "the repair is saved");

    in_the_model(&mut s, "edit.undo", json!({}));
    let unrounded = run(&mut s, INSPECT, json!({"dimension": first["dimension"]}));
    assert_eq!(unrounded["status"], "lost", "the repaired edge is the round's: {unrounded}");
    assert_eq!(unrounded["record"], repaired["record"], "and the repair stays as it was put");
    reads(&run(&mut s, INSPECT, json!({"dimension": second["dimension"]})), 10.0, "⌀10.00");
    in_the_model(&mut s, "edit.redo", json!({}));
    reads(&run(&mut s, INSPECT, json!({"dimension": first["dimension"]})), 10.0, "⌀10.00");

    run(&mut s, "edit.undo", json!({}));
    lost_again(&mut s, &first, &first["record"]);
    in_the_model(&mut s, "edit.undo", json!({}));
    let back = run(&mut s, INSPECT, json!({"dimension": first["dimension"]}));
    reads(&back, 10.0, "⌀10.00");
    assert_eq!(back["record"], first["record"], "the first record reads again");
}

/// Bore1 deleted with the drawing closed: its dimension is lost and never reads Bore2 by itself. Its
/// leads come only from the features that named its edge, so they are the plate's and Bore2's rim
/// isn't among them. Repaired to Bore2's rim on purpose, it reads Ø10 by the name Bore2's own dimension has, as one
/// undo step. Bore1's delete undone, the repaired dimension stays on Bore2; the repair undone, it
/// reads Bore1 by its first record again.
#[test]
fn a_deleted_bores_dimension_reads_bore2_only_when_repaired_to_it() {
    let (mut s, _, first, second) = workshop_plate_dimensions();
    in_the_model(&mut s, "timeline.delete", json!({"feature": "Bore1"}));
    let lost = lost_again(&mut s, &first, &first["record"]);
    let rim = json!({"edge": {"body": "Plate", "index": workshop_plate_round_index(&s, "Plate", [60.0, 50.0, 20.0], 5.0)}});
    let leads = lost["candidates"].as_array().cloned().unwrap_or_default();
    assert!(!leads.is_empty() && !leads.contains(&rim), "leads come from the plate, never Bore2's rim: {leads:?}");
    let steps = s.undo.len();
    let repaired = run(&mut s, REPAIR, json!({"dimension": first["dimension"], "slot": "edge", "pick": rim}));
    reads(&repaired, 10.0, "⌀10.00");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!(rim_name(&repaired["record"]), rim_name(&second["record"]), "Bore2's rim, as Bore2's dimension names it: {repaired}");
    assert_eq!((&repaired["dimension"], &repaired["record"]["text"]), (&first["dimension"], &json!({"at": [12.0, 24.0]})));
    reads(&run(&mut s, INSPECT, json!({"dimension": second["dimension"]})), 10.0, "⌀10.00");

    in_the_model(&mut s, "edit.undo", json!({}));
    let kept = run(&mut s, INSPECT, json!({"dimension": first["dimension"]}));
    reads(&kept, 10.0, "⌀10.00");
    assert_eq!(kept["record"], repaired["record"], "a repair stays where it was put");
    run(&mut s, "edit.undo", json!({}));
    let back = run(&mut s, INSPECT, json!({"dimension": first["dimension"]}));
    reads(&back, 10.0, "⌀10.00");
    assert_eq!(back["record"], first["record"], "Bore1 by its first record again");
}

/// The plate renamed Base with the drawing closed keeps its five dimensions (gap 1 on #4892, #5308):
/// each reads as before, and by the reference it was added with once the rename is undone. Today a
/// reference names its body, so a rename loses all five.
#[test]
fn renaming_the_plate_keeps_its_five_dimensions() {
    let (mut s, _, five) = plate_with_five();
    in_the_model(&mut s, "body.rename", json!({"body": "Plate", "name": "Base"}));
    for (i, (added, value)) in five.iter().zip(PLATE).enumerate() {
        let text = if i < 2 { format!("⌀{value:.2}") } else { format!("{value:.2}") };
        reads(&run(&mut s, INSPECT, json!({"dimension": added["dimension"]})), value, &text);
    }
    in_the_model(&mut s, "edit.undo", json!({}));
    read_as(&mut s, &five, PLATE);
}

/// Redo and a drawing's own undo after a rename: the five dimensions still name the body as the
/// model does.
#[test]
fn a_renamed_plates_dimensions_survive_redo_and_drawing_undo() {
    let (mut s, _, five) = plate_with_five();
    in_the_model(&mut s, "body.rename", json!({"body": "Plate", "name": "Base"}));
    in_the_model(&mut s, "edit.undo", json!({}));
    in_the_model(&mut s, "edit.redo", json!({}));
    let named_base = |s: &mut Session| {
        for (added, value) in five.iter().zip(PLATE).take(4) {
            let read = run(s, INSPECT, json!({"dimension": added["dimension"]}));
            assert_eq!(read["status"], "ok", "{value}: {read}");
            assert!(!read["record"]["kind"].to_string().contains("Plate"), "{read}");
        }
    };
    named_base(&mut s);
    // The drawing's last step, which added the fifth, was saved while the body was still the plate.
    run(&mut s, "edit.undo", json!({}));
    named_base(&mut s);
}

/// A body name with a line break is refused, as the drawing's references could not keep it: the
/// five dimensions still read as the plate's.
#[test]
fn a_rename_to_a_name_with_a_line_break_is_refused() {
    let (mut s, _, five) = plate_with_five();
    let refused = crate::drawing_scene::tests::with_the_model(&mut s, |s| {
        s.execute("body.rename", &json!({"body": "Plate", "name": "Base\nPlate"})).expect_err("a line break in a body name")
    });
    assert!(refused.to_string().contains("control characters"), "{refused}");
    read_as(&mut s, &five, PLATE);
}

/// A point of a reply, `[x, y]`.
fn xy(v: &Value) -> Vec2 {
    Vec2::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
}

/// `reply`'s layout lines under `key` (`extension_lines` or `dimension_lines`), point by point.
fn layout_lines(reply: &Value, key: &str) -> Vec<Vec<Vec2>> {
    let lines = reply["layout"][key].as_array().unwrap_or_else(|| panic!("no layout.{key}: {reply}"));
    lines.iter().map(|line| line.as_array().unwrap().iter().map(xy).collect()).collect()
}

/// `reply`'s layout arrows: each tip, and the unit direction it points in.
fn layout_arrows(reply: &Value) -> Vec<(Vec2, Vec2)> {
    let arrows = reply["layout"]["arrows"].as_array().unwrap_or_else(|| panic!("no layout.arrows: {reply}"));
    arrows.iter().map(|arrow| (xy(&arrow["tip"]), xy(&arrow["points"]))).collect()
}

/// `reply`'s layout text boxes, corner by corner.
fn layout_boxes(reply: &Value) -> Vec<Vec<Vec2>> {
    let boxes = reply["layout"]["text_boxes"].as_array().unwrap_or_else(|| panic!("no layout.text_boxes: {reply}"));
    boxes.iter().map(|corners| corners.as_array().unwrap().iter().map(xy).collect()).collect()
}

/// Every point of `reply`'s layout, in order: its extension lines', its dimension lines', its arrows'
/// tips and its text boxes' corners.
fn layout_points(reply: &Value) -> Vec<Vec2> {
    let lines = ["extension_lines", "dimension_lines"].into_iter().flat_map(|key| layout_lines(reply, key)).flatten();
    lines.chain(layout_arrows(reply).into_iter().map(|(tip, _)| tip)).chain(layout_boxes(reply).into_iter().flatten()).collect()
}

/// Whether `a` and `b` are the same points, each within `tolerance` mm.
fn same_points(a: &[Vec2], b: &[Vec2], tolerance: f64) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.dist(*q) <= tolerance)
}

/// What `added`'s group on `sheet` draws: its strokes point by point, its arrowheads' tips and its
/// text runs.
fn drawn_parts<'a>(sheet: &'a crate::drawing_scene::SheetScene, added: &Value) -> (Vec<Vec<Vec2>>, Vec<Vec2>, Vec<&'a TextRun>) {
    use solidcraft_geom::paper::Item;
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    let group = sheet.scene.groups.iter().find(|g| g.object == id).unwrap_or_else(|| panic!("{} isn't drawn", added["dimension"]));
    let (mut strokes, mut tips, mut runs) = (Vec::new(), Vec::new(), Vec::new());
    for item in &group.items {
        match item {
            Item::Stroke { path, .. } => strokes.push(std::iter::once(path[0].start()).chain(path.iter().map(|seg| seg.end())).collect()),
            Item::Fill { region } => tips.push(region.outer.segs[0].start()),
            Item::Text(text) => runs.push(text),
            Item::Picture(_) => {}
        }
    }
    (strokes, tips, runs)
}

/// Sheet 1 of the drawing open as a command reads it ([`crate::drawing_scene::as_shown`]): for a
/// deferred drawing, what its last update drew.
fn shown_now(s: &mut Session) -> crate::drawing_scene::SheetScene {
    let d = s.drawing("test").unwrap().clone();
    crate::drawing_scene::as_shown(s, &d, d.sheets[0].id).unwrap()
}

/// What `drawing.scene` says of `added` on the drawing's first sheet: its `why`.
fn scene_why(s: &mut Session, added: &Value) -> Value {
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let scene = run(s, "drawing.scene", json!({"sheet": sheet}));
    let listed = scene["dimensions"].as_array().and_then(|all| all.iter().find(|d| d["dimension"] == added["dimension"]));
    listed.map(|d| d["why"].clone()).unwrap_or_else(|| panic!("{} isn't listed: {scene}", added["dimension"]))
}

/// Inspect says where a dimension sits on its sheet, in paper mm from the sheet's lower-left corner.
/// The front view at 1:1 has the middle of the box's outline (x 40, z 15) on its centre (200, 150),
/// so the top front edge (z 30, x 0 to 80) is at y 150 + 30 - 15 = 165, from x 200 - 40 = 160 to 240.
/// Its length sits 10 above it by default: the dimension line at 175 from tip to tip; the extension
/// lines from the gap above the edge (166) to the overshoot past the line (175 + 2 = 177); an arrow
/// at each end pointing out; and the text's box over x 200, as wide as "80.00" measures, from the gap
/// above the line (176) to the capitals' 3.5 above that (179.5).
#[test]
fn inspect_says_where_a_dimension_sits_on_its_sheet() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert!(read.get("layout_why").is_none(), "{read}");
    let at = Vec2::new;
    // Left to right, whichever end of the edge is read first.
    let mut extensions = layout_lines(&read, "extension_lines");
    extensions.sort_by(|a, b| a[0].x.total_cmp(&b[0].x));
    assert_eq!(extensions.len(), 2, "{read}");
    assert!(same_points(&extensions[0], &[at(160.0, 166.0), at(160.0, 177.0)], 1e-9), "{read}");
    assert!(same_points(&extensions[1], &[at(240.0, 166.0), at(240.0, 177.0)], 1e-9), "{read}");
    let along = layout_lines(&read, "dimension_lines");
    assert!(along.len() == 1 && same_points(&along[0], &[at(160.0, 175.0), at(240.0, 175.0)], 1e-9), "{read}");
    let arrows: Vec<Vec2> = layout_arrows(&read).into_iter().flat_map(|(tip, dir)| [tip, dir]).collect();
    assert!(same_points(&arrows, &[at(160.0, 175.0), at(-1.0, 0.0), at(240.0, 175.0), at(1.0, 0.0)], 1e-9), "{read}");
    let half = measured("80.00") * 0.5;
    let boxes = layout_boxes(&read);
    let corners = [at(200.0 - half, 176.0), at(200.0 + half, 176.0), at(200.0 + half, 179.5), at(200.0 - half, 179.5)];
    assert!(boxes.len() == 1 && same_points(&boxes[0], &corners, 1e-9), "{read}");
}

/// The layout is where the sheet draws it, exactly, with no tolerance: on the plate's sheet, each of
/// the five dimensions' extension lines is one of its group's strokes, its arrows' tips are its
/// arrowheads' tips, and each label has one box. Its runs share the first corner as their origin,
/// even when ⌀ and the number use different fonts. Drawing the sheet leaves the layout unchanged.
/// With the view moved from (150, 180) to (162, 173), every point
/// moves by (12, -7) (within a rounding: the centre is added to the point once, not in two steps).
#[test]
fn the_layout_is_where_the_sheet_draws_it() {
    let (mut s, view, five) = plate_with_five();
    let read = |s: &mut Session| five.iter().map(|added| run(s, INSPECT, json!({"dimension": added["dimension"]}))).collect::<Vec<_>>();
    let before = read(&mut s);
    let sheet = sheet_now(&s);
    for (added, reply) in five.iter().zip(&before) {
        let (strokes, tips, runs) = drawn_parts(&sheet, added);
        for line in layout_lines(reply, "extension_lines") {
            assert!(strokes.contains(&line), "{}: {line:?} isn't drawn: {strokes:?}", added["dimension"]);
        }
        let arrows: Vec<Vec2> = layout_arrows(reply).into_iter().map(|(tip, _)| tip).collect();
        assert_eq!(arrows, tips, "{}", added["dimension"]);
        let boxes = layout_boxes(reply);
        assert_eq!(boxes.len(), 1, "{}", added["dimension"]);
        let label: String = runs.iter().map(|run| run.text.as_str()).collect();
        assert_eq!(label, reply["text"].as_str().unwrap(), "{}", added["dimension"]);
        for run in runs {
            assert_eq!(run.origin, boxes[0][0], "{}", added["dimension"]);
        }
    }
    assert_eq!(read(&mut s), before, "the same once the sheet is drawn");

    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"place": {"at": [162.0, 173.0]}}}));
    let by = Vec2::new(12.0, -7.0);
    for (was, now) in before.iter().zip(read(&mut s)) {
        let moved: Vec<Vec2> = layout_points(was).into_iter().map(|p| p + by).collect();
        assert!(same_points(&layout_points(&now), &moved, 1e-9), "{was} {now}");
        let directions = |reply: &Value| layout_arrows(reply).into_iter().map(|(_, dir)| dir).collect::<Vec<_>>();
        assert_eq!(directions(&now), directions(was));
    }
}

/// A detail at 3:1 would put the hidden corner (0, 60) at (-69, 275) on the sheet.
/// Check both the distant corner and one outside the circle but still on the sheet.
#[test]
fn detail_linear_dimension_needs_both_corners_in_the_region() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 12, "corner": [70, 30, 0], "operation": "cut"}));
    run(&mut s, "drawing.create", json!({"first_sheet_paper": {"size": {"standard": "a4"}, "orientation": "landscape"}}));
    let drawing = s.drawing("test").unwrap().id;
    let top = run(
        &mut s,
        "drawing.view.base",
        json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "visual_style": "visible_hidden", "position_mm": [90, 130]}),
    );
    let detail = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": top["view"], "boundary": {"circle": {"centre": [98, 5], "radius": 8}}, "scale": "3:1", "place": {"at": [225, 110]}}),
    );
    let view = &detail["view"];
    let dimension =
        |a: [i32; 3], b: [i32; 3]| json!({"view": view, "kind": {"linear": {"a": a, "b": b, "direction": "vertical", "reading": "projected"}}});
    let inside = [100, 0, 30];
    let before = s.drawing("test").unwrap().to_json().unwrap();
    for request in [dimension([0, 60, 30], inside), dimension(inside, [70, 30, 0])] {
        let why = refused(&mut s, request);
        assert!(why.contains("outside the detail"), "{why}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);

    // Both points lie on the rectangle. The vertical distance is 30 model mm even at 3:1.
    let region = |s: &mut Session, boundary: Value| {
        run(s, "drawing.view.edit", json!({"view": view, "set": {"boundary": boundary}}));
    };
    region(&mut s, json!({"rectangle": {"min": [90, 0], "max": [100, 30]}}));
    assert!(refused(&mut s, dimension([70, 30, 0], inside)).contains("outside the detail"));
    let added = run(&mut s, ADD, dimension([90, 30, 0], inside));
    reads(&added, 30.0, "30.00");
    assert!(lines_of(&sheet_now(&s), &added).is_some());
    let id = &added["dimension"];

    // (90, 30) lies in the circle's bounding box but outside its radius (4² + 16² > 16²).
    // An edited region must not leave the old extension lines in the export or lose the picks.
    region(&mut s, json!({"circle": {"centre": [94, 14], "radius": 16}}));
    let read = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!(read["status"], "unmeasurable", "{read}");
    assert!(read.get("layout").is_none() && read.get("value").is_none(), "{read}");
    assert_eq!(read["last_good"], json!(30.0), "{read}");
    assert!(lines_of(&sheet_now(&s), &added).is_none());
    let check = run(&mut s, "drawing.check", json!({}));
    assert!(
        check["findings"].as_array().unwrap().iter().any(|f| f["object"]["id"] == *id && f["kind"] == "unmeasurable" && f["why"] == read["why"]),
        "{check}"
    );
    let mut s = reopened(&mut s, drawing, "detail.sc");
    assert!(lines_of(&sheet_now(&s), &added).is_none());
    region(&mut s, json!({"circle": {"centre": [95, 15], "radius": 20}}));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 30.0, "30.00");
    assert!(lines_of(&sheet_now(&s), &added).is_some());
}

/// A dimension that isn't drawn has no layout, and says why where its status doesn't, in the words the
/// sheet uses. Lost (its edge filleted away): no layout, and nothing more than its status. Its view
/// drawing nothing (its only part, Block, hidden, as a file can hold it: a placeholder) or in a shaded
/// style with lines (which the sheet can't draw yet): "its view isn't drawn", as `drawing.scene` says.
/// Its view drawing an exploded view (set after the add, as a file can hold it) is no longer one of
/// these: it is drawn where that view draws its parts (#13048), so it has a layout, its arrows' tips
/// where the sheet draws its arrowheads, and `drawing.check` holds nothing back.
#[test]
fn a_dimension_not_drawn_has_no_layout_and_says_why() {
    let (mut s, drawing, dimension) = read_once();
    lose_the_edge(&mut s);
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let lost = inspect_of(&mut s, dimension);
    assert_eq!(lost["status"], json!("lost"), "{lost}");
    assert!(lost.get("layout").is_none() && lost.get("layout_why").is_none(), "{lost}");

    let not_drawn = json!("its view isn't drawn");
    let mut s = Session::default();
    let block = run(&mut s, "component.create", json!({"name": "Block"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 10, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (mut s, view) = drawn_from_the_front(s);
    let on_block = add(&mut s, view, json!({"length": {"edge": {"point": [10, 0, 10], "path": [block]}}}));
    assert!(on_block.get("layout").is_some(), "drawn before the hide: {on_block}");
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == view).unwrap();
    Arc::make_mut(record).settings.hide = Some(vec![vec![block.as_u64().unwrap()]].into());
    s.doc_mut().put_drawing(Arc::new(d));
    let hidden = run(&mut s, INSPECT, json!({"dimension": on_block["dimension"]}));
    assert!(hidden.get("layout").is_none(), "{hidden}");
    assert_eq!((&hidden["layout_why"], &scene_why(&mut s, &on_block)), (&not_drawn, &not_drawn), "{hidden}");

    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    crate::drawing_scene::tests::not_drawable_yet(&mut s, view);
    let shaded = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert!(shaded.get("layout").is_none(), "{shaded}");
    assert_eq!((&shaded["layout_why"], &scene_why(&mut s, &added)), (&not_drawn, &not_drawn), "{shaded}");

    // Two components, as an exploded view pulls components apart; Apart lifts the Bolt 50.
    let mut s = Session::default();
    let bolt = run(&mut s, "component.create", json!({"name": "Bolt"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Bolt", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Nut"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "Nut", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": bolt, "translate": [0, 0, 50]}]}));
    let (mut s, view) = drawn_from_the_front(s);
    let on_bolt = add(&mut s, view, json!({"length": {"edge": {"point": [5, 0, 10], "path": [bolt]}}}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let record = d.views.iter_mut().find(|v| v.id == view).unwrap();
    Arc::make_mut(record).settings.exploded = Some(solidcraft_doc::drawing_view::Exploded::View(s.doc.assembly.exploded[0].id));
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    let apart = run(&mut s, INSPECT, json!({"dimension": on_bolt["dimension"]}));
    assert!(apart.get("layout").is_some() && apart.get("layout_why").is_none(), "{apart}");
    let tips: Vec<Vec2> = layout_arrows(&apart).into_iter().map(|(tip, _)| tip).collect();
    let (_, drawn, _) = drawn_parts(&sheet_now(&s), &on_bolt);
    assert_eq!(tips, drawn, "the layout is where the sheet draws the bolt, moved apart");
    let check = run(&mut s, "drawing.check", json!({}));
    let of_bolt = |f: &&Value| f["kind"] == "out_of_date" && f["object"]["id"] == on_bolt["dimension"];
    assert!(check["findings"].as_array().is_some_and(|all| !all.iter().any(|f| of_bolt(&f))), "{check}");
}

/// Add and repair answer with the layout inspect gives. The top front edge's length, added, answers
/// what inspect then answers, layout and all. Lost to a fillet of 5, it has none. Repaired to the
/// fillet's front edge, it has its layout again: that edge is at z 25, so at y 150 + 25 - 15 = 160 on
/// the sheet (the box's outline is still 0 to 30 high, its middle at z 15), and its line 10 above it
/// at 170, from x 160 to 240, the arrows pointing out; inspect then gives the same layout.
#[test]
fn add_and_repair_answer_with_the_layout_inspect_gives() {
    let (mut s, view) = front_view();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    assert!(added.get("layout").is_some(), "{added}");
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": added["dimension"]})), added);
    run(&mut s, "drawing.close", json!({}));
    lose_the_edge(&mut s);
    run(&mut s, "drawing.open", drawing);
    let lost = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert!(lost["status"] == "lost" && lost.get("layout").is_none(), "{lost}");
    let front = json!({"edge": {"body": "Box", "index": edge_index(&s, [0.0, 0.0, 25.0], [80.0, 0.0, 25.0])}});
    let repaired = run(&mut s, REPAIR, json!({"dimension": added["dimension"], "slot": "edge", "pick": front}));
    reads(&repaired, 80.0, "80.00");
    let arrows: Vec<Vec2> = layout_arrows(&repaired).into_iter().flat_map(|(tip, dir)| [tip, dir]).collect();
    let want = [Vec2::new(160.0, 170.0), Vec2::new(-1.0, 0.0), Vec2::new(240.0, 170.0), Vec2::new(1.0, 0.0)];
    assert!(same_points(&arrows, &want, 1e-9), "{repaired}");
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": added["dimension"]}))["layout"], repaired["layout"]);
}

/// A layout follows the drawing's units in its text alone: the top front edge's length in an inch
/// drawing reads "3.15" (80 / 25.4 = 3.1496062992125986, and a new dimension's 2 decimals round
/// that), with the lines and arrows it has in millimetres, and each box as wide as its own text
/// measures over the same middle (x 200).
#[test]
fn a_layout_follows_the_drawings_units() {
    let (mut s, view) = front_view();
    let mm = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let inches = run(&mut s, INSPECT, json!({"dimension": mm["dimension"]}));
    assert_eq!(inches["text"], json!("3.15"), "{inches}");
    for key in ["extension_lines", "dimension_lines"] {
        assert_eq!(layout_lines(&inches, key), layout_lines(&mm, key), "{key}");
    }
    assert_eq!(layout_arrows(&inches), layout_arrows(&mm));
    // The box's first two corners, on the line's side: its width, and its middle.
    let across = |reply: &Value| {
        let corners = &layout_boxes(reply)[0];
        (corners[1].x - corners[0].x, (corners[0].x + corners[1].x) * 0.5)
    };
    for (reply, text) in [(&inches, "3.15"), (&mm, "80.00")] {
        let (width, middle) = across(reply);
        assert!((width - measured(text)).abs() < 1e-9 && (middle - 200.0).abs() < 1e-9, "{text}: {reply}");
    }
}

/// An inch drawing honours the decimals a dimension asks for (#25623). A box 38.1 mm long is 1.5 in
/// (38.1 / 25.4 = 1.5000000000000002). With 0, 1, 2 and 3 decimals its length reads "2", "1.5",
/// "1.50" and "1.500". The same length in millimetres reads "38" and "38.1" at 0 and 1 decimals.
#[test]
fn an_inch_dimension_shows_the_decimals_it_asks_for() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 38.1, "width": 10, "height": 10, "body_name": "Box"}));
    let (mut s, view) = drawn_from_the_front(s);
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let view_id = ids::encode(view);
    let kind = json!({"length": {"edge": [19.05, 0, 10]}});
    for (decimals, text) in [(0, "2"), (1, "1.5"), (2, "1.50"), (3, "1.500")] {
        let added = run(&mut s, ADD, json!({"view": view_id, "kind": kind, "decimals": decimals}));
        reads(&added, 38.1, text);
        assert_eq!(added["record"]["decimals"], json!(decimals), "{added}");
    }
    run(&mut s, "drawing.set", json!({"units": "mm"}));
    reads(&run(&mut s, ADD, json!({"view": view_id, "kind": kind, "decimals": 0})), 38.1, "38");
    reads(&run(&mut s, ADD, json!({"view": view_id, "kind": kind, "decimals": 1})), 38.1, "38.1");
}

/// A half-way inch length rounds as the tolerance beside it does, whatever the conversion left in
/// its last binary digit. A box 34.925 mm long is 1 3/8 in, which reads back as 1.3749999999999998
/// in: at 2 decimals it reads "1.38" (with a ±0.005 in tolerance, "1.38 ±0.005"), as 2 3/8 in (60.325
/// mm, 2.375 in exactly) does "2.38".
#[test]
fn a_half_way_inch_dimension_rounds_as_its_tolerance_does() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 34.925, "width": 10, "height": 10, "body_name": "Box"}));
    let (mut s, view) = drawn_from_the_front(s);
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let view_id = ids::encode(view);
    let kind = json!({"length": {"edge": [17.4625, 0, 10]}});
    reads(&run(&mut s, ADD, json!({"view": view_id, "kind": kind, "decimals": 2})), 34.925, "1.38");
    let toleranced = json!({"view": view_id, "kind": kind, "decimals": 2, "tolerance": {"plus": 0.005, "minus": 0.005}});
    reads(&run(&mut s, ADD, toleranced), 34.925, "1.38 ±0.005");
}

#[test]
fn a_decimal_override_uses_the_drafting_profiles_decimal_marker() {
    use solidcraft_doc::display_units::DecimalMarker;
    use solidcraft_doc::drafting_profile::DraftingProfile;

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 34.925, "width": 10, "height": 10, "body_name": "Box"}));
    let (mut s, view) = drawn_from_the_front(s);
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    let mut profile = DraftingProfile::default();
    profile.number.marker = DecimalMarker::Comma;
    drawing.drafting_profile = Some(profile);
    s.doc_mut().put_drawing(Arc::new(drawing));
    run(&mut s, "drawing.set", json!({"units": "in", "length_format": "fractional_inch"}));

    let view = ids::encode(view);
    let kind = json!({"length": {"edge": [17.4625, 0, 10]}});
    reads(&run(&mut s, ADD, json!({"view": view, "kind": kind, "decimals": 2})), 34.925, "1 3/8");
    let decimal = json!({"view": view, "kind": kind, "decimals": 2, "length_format": "decimal"});
    reads(&run(&mut s, ADD, decimal), 34.925, "1,38");
}

/// In a deferred drawing the layout reads the model as it is now, as `value` and `text` do, while the
/// sheet shows what its last update drew. The plate's length changed from 100 to 120 with the drawing
/// closed: the length's arrows are 60 apart in the layout (120 at 1:2), at x 150 - 30 = 120 and
/// 150 + 30 = 180 round the view's centre, while the sheet still holds its update's 50 apart. Updated
/// and drawn, the sheet's arrowheads are where the layout's tips are.
#[test]
fn a_layout_reads_the_model_as_it_is_now_in_a_deferred_drawing() {
    let (mut s, _, five) = plate_with_five();
    let length = &five[3];
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    assert!((tips_apart(&shown_now(&mut s), length) - 50.0).abs() < 1e-6);
    in_the_model(&mut s, "parameters.change", json!({"name": "length", "expression": "120 mm"}));
    let read = run(&mut s, INSPECT, json!({"dimension": length["dimension"]}));
    reads(&read, 120.0, "120.00");
    let tips: Vec<Vec2> = layout_arrows(&read).into_iter().map(|(tip, _)| tip).collect();
    let mut xs: Vec<f64> = tips.iter().map(|tip| tip.x).collect();
    xs.sort_by(f64::total_cmp);
    assert!(xs.len() == 2 && (xs[0] - 120.0).abs() < 1e-6 && (xs[1] - 180.0).abs() < 1e-6, "{read}");
    assert!((tips_apart(&shown_now(&mut s), length) - 50.0).abs() < 1e-6, "the sheet holds its update's lines");
    run(&mut s, "drawing.update", json!({}));
    let (_, drawn, _) = drawn_parts(&shown_now(&mut s), length);
    assert!(same_points(&tips, &drawn, 1e-9), "{tips:?} {drawn:?}");
}

/// That `reply` reads ok and `value` to within what the joints' solve places parts to.
fn reads_about(reply: &Value, value: f64) {
    assert_eq!(reply["status"].as_str(), Some("ok"), "{reply}");
    assert!((reply["value"].as_f64().unwrap() - value).abs() < 1e-6, "{reply}");
}

/// [`crate::drawing_scene::tests::hinge_pair`] with a second top view at 1:1 on (150, 250), in a
/// position of its own: Hinge at 90°, the leaf turned up. The session, the view of the design's
/// placement, the posed one and the leaf's occurrence.
fn hinge_posed() -> (Session, u64, u64, u64) {
    let (mut s, designed, _) = crate::drawing_scene::tests::hinge_pair();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let pose = json!([{"joint": "Hinge", "values": [90]}]);
    let p = json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [150, 250], "pose": pose});
    let posed = ids::decode(run(&mut s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap();
    let leaf = s.doc.occurrences.iter().find(|o| o.name.starts_with("Leaf")).map(|o| o.id).unwrap();
    (s, designed, posed, leaf)
}

/// From the plate's far top corner (0, 0, 2) to the leaf's free top corner, (0, 40, 2) as designed,
/// along y: vertical in a top view.
fn plate_to_free_edge(leaf: u64) -> Value {
    json!({"linear": {"a": [0, 0, 2], "b": {"point": [0, 40, 2], "path": [leaf]}, "direction": "vertical"}})
}

/// A view in a position of its own measures its parts where it draws them (#13048). With the leaf
/// flat, its free corner is 40 from the plate's far edge; turned up 90° about the hinge line (y 20,
/// z 0), (0, 40, 2) goes to (0, 20 - 2, 0 + 20), 18 from it. The leaf's own free edge is 40 long in both.
#[test]
fn a_posed_view_measures_its_parts_where_it_draws_them() {
    let (mut s, designed, posed, leaf) = hinge_posed();
    reads_about(&add(&mut s, designed, plate_to_free_edge(leaf)), 40.0);
    reads_about(&add(&mut s, posed, plate_to_free_edge(leaf)), 18.0);
    let free_edge = json!({"length": {"edge": {"point": [20, 40, 2], "path": [leaf]}}});
    reads_about(&add(&mut s, designed, free_edge.clone()), 40.0);
    reads_about(&add(&mut s, posed, free_edge), 40.0);
}

/// A posed view's dimension reads its own position, not the design's: Hinge driven to 45° in the design
/// moves the designed view's reading to 20 + 20 cos 45° - 2 sin 45° = 20 + 18 / √2 = 32.7279, and leaves
/// the posed view's at 18.
#[test]
fn driving_the_design_moves_a_designed_views_dimension_and_not_a_posed_ones() {
    let (mut s, designed, posed, leaf) = hinge_posed();
    let on_designed = add(&mut s, designed, plate_to_free_edge(leaf))["dimension"].clone();
    let on_posed = add(&mut s, posed, plate_to_free_edge(leaf))["dimension"].clone();
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "values": [45]}));
    run(&mut s, "drawing.open", drawing);
    reads_about(&run(&mut s, INSPECT, json!({"dimension": on_designed})), 20.0 + 18.0 / 2f64.sqrt());
    reads_about(&run(&mut s, INSPECT, json!({"dimension": on_posed})), 18.0);
}

/// A plate 100 x 60 x 10 mm from the origin; a 10 mm cube in component Bolt at (0, 0, 20), and one in
/// component Nut at (30, 0, 20), as an exploded view needs two components; exploded view Apart, moving
/// the Bolt 50 mm up; and a drawing, open, with two front views at 1:1, one assembled at (100, 150) and
/// one drawing Apart at (300, 150). The session, the two views and the Bolt's occurrence.
fn bolt_apart() -> (Session, [u64; 2], u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"}));
    let bolt = run(&mut s, "component.create", json!({"name": "Bolt"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 20], "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Nut"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 20], "body_name": "Nut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": bolt, "translate": [0, 0, 50]}]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let view = |s: &mut Session, at: [f64; 2], exploded: &str| {
        let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": at, "exploded": exploded});
        ids::decode(run(s, "drawing.view.base", p)["view"].as_str().unwrap()).unwrap()
    };
    let views = [view(&mut s, [100.0, 150.0], "assembled"), view(&mut s, [300.0, 150.0], "Apart")];
    (s, views, bolt)
}

/// An exploded view measures its parts where it draws them (#13048): the plate's top (z 10) to the
/// bolt's top (z 30) reads 20 assembled and 50 more, 70, with the bolt moved up; the bolt's own height
/// reads 10 in both.
#[test]
fn an_exploded_view_measures_its_parts_where_it_draws_them() {
    let (mut s, [assembled, exploded], bolt) = bolt_apart();
    let tops = json!({"linear": {"a": [0, 0, 10], "b": {"point": [0, 0, 30], "path": [bolt]}, "direction": "vertical"}});
    reads_about(&add(&mut s, assembled, tops.clone()), 20.0);
    reads_about(&add(&mut s, exploded, tops), 70.0);
    let height = json!({"length": {"edge": {"point": [0, 0, 25], "path": [bolt]}}});
    reads_about(&add(&mut s, assembled, height.clone()), 10.0);
    reads_about(&add(&mut s, exploded, height), 10.0);
}

/// How far `p` is from the line `line` runs along, however far it runs.
fn off_the_line(line: &[Vec2], p: Vec2) -> f64 {
    let along = (line[1] - line[0]).normalized().unwrap();
    (p - line[0]).dot(along.perp()).abs()
}

/// The centre of `reply`'s first text box: the mean of its corners.
fn box_centre(reply: &Value) -> Vec2 {
    layout_boxes(reply)[0].iter().fold(Vec2::ZERO, |sum, corner| sum + *corner) * 0.25
}

/// `added` edited by `set` (a drag), then inspected: what the edit changed, and the answer.
fn drag_to(s: &mut Session, added: &Value, set: Value) -> (Value, Value) {
    let changed = edit(s, &added["dimension"], set)["changed"].clone();
    (changed, run(s, INSPECT, json!({"dimension": added["dimension"]})))
}

/// [`front_view`] with a hole of radius 6 through the box's middle, from front to back: its rim is at
/// (200, 150) on the sheet, the view's centre.
fn holed_front_view() -> (Session, u64) {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    (s, view)
}

/// A dimension's text is a template: `{value}` is its measured number, so the words round it are
/// kept and the number follows the model. A text without it is shown instead of the number, as it
/// always was; `{{` and `}}` are a brace each; a brace alone, or another name in braces, is refused.
#[test]
fn a_dimensions_text_with_value_in_it_follows_the_model() {
    let (mut s, view) = holed_front_view();
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let id = add(&mut s, view, json!({"radial": {"edge": hole}}))["dimension"].clone();
    let steps = s.undo.len();
    assert_eq!(edit(&mut s, &id, json!({"override_text": "2× {value} THRU"}))["changed"], json!(["override_text"]));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let read = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!(
        (read["status"].as_str(), read["text"].as_str()),
        (Some("ok"), Some("2× ⌀12.00 THRU")),
        "it measures, so it is not typed over: {read}"
    );
    assert_eq!(read["measured_text"], "⌀12.00", "what it reads with no text of its own: {read}");
    assert_eq!(read["record"]["override_text"], "2× {value} THRU", "the template is what is saved");

    // The hole made larger: the number follows, the words stay.
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    let cut = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": cut.to_string(), "set": {"radius": 8}}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let read = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!(read["text"], "2× ⌀16.00 THRU", "{read}");
    edit(&mut s, &id, json!({"decimals": 1}));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": id}))["text"], "2× ⌀16.0 THRU", "its decimals are the number's");

    // Words alone hide the number; doubled braces are braces.
    edit(&mut s, &id, json!({"override_text": "SEE NOTE"}));
    let read = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!((read["status"].as_str(), read["text"].as_str()), (Some("overridden"), Some("SEE NOTE")), "{read}");
    edit(&mut s, &id, json!({"override_text": "{{value}} = {value}"}));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": id}))["text"], "{value} = ⌀16.0");

    let before = s.drawing("test").unwrap().to_json().unwrap();
    for (text, why) in [
        ("2× {value", "a `{` on its own"),
        ("{value}}", "a `}` on its own"),
        ("{count}× {value}", "`{count}` is not something a dimension's text can show"),
    ] {
        let p = json!({"dimension": id, "set": {"override_text": text}});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{text}: {e}");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refused text changes nothing");
}

/// A dimension's line dragged through a point of its sheet (`line_through_mm`, in paper mm from the
/// sheet's lower-left corner) passes through it, where inspect's layout and so the sheet draw it. The
/// top front edge's length (the edge at y 165 from x 160 to 240, its line 10 above it at 175) through
/// (200, 190): offset 25, one undo step, its line from (160, 190) to (240, 190). Through (120, 140),
/// below the edge and past its end: offset -25, its line at 140. Through (10, 140), on that line
/// already: nothing changes, and no undo step.
#[test]
fn a_line_dragged_through_a_sheet_point_passes_through_it() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let steps = s.undo.len();
    let at = Vec2::new;
    for (to, offset, y) in [([200.0, 190.0], 25.0, 190.0), ([120.0, 140.0], -25.0, 140.0)] {
        let (changed, read) = drag_to(&mut s, &added, json!({"line_through_mm": to}));
        assert_eq!(changed, json!(["offset_mm"]), "{to:?}: {read}");
        assert!((read["record"]["offset_mm"].as_f64().unwrap() - offset).abs() < 1e-9, "{to:?}: {read}");
        let along = layout_lines(&read, "dimension_lines");
        assert!(along.len() == 1 && same_points(&along[0], &[at(160.0, y), at(240.0, y)], 1e-9), "{to:?}: {read}");
    }
    assert_eq!(s.undo.len(), steps + 2, "one undo step each");
    let bytes = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!(drag_to(&mut s, &added, json!({"line_through_mm": [10, 140]})).0, json!([]));
    assert_eq!((s.undo.len(), s.drawing("test").unwrap().to_json().unwrap()), (steps + 2, bytes), "nothing changed: no undo step");
}

/// A set's line dragged through a sheet point runs through it past what the set measures (the box's
/// front, from y 135 to 165). A baseline from the bottom left corner to the right corners: through
/// (200, 190), offset 25 and its nearest line there; through (200, 120), offset -15 and its nearest
/// line there. An ordinate from the top left corner to the bottom right: every leader ends at the point's
/// height, above the view or below it.
#[test]
fn a_sets_line_is_dragged_through_a_sheet_point() {
    let (mut s, view) = front_view();
    let baseline = add(&mut s, view, json!({"baseline": {"origin": [0, 0, 0], "targets": [[80, 0, 0], [80, 0, 30]], "direction": "horizontal"}}));
    for (y, offset, above) in [(190.0, 25.0, true), (120.0, -15.0, false)] {
        let (changed, read) = drag_to(&mut s, &baseline, json!({"line_through_mm": [200, y]}));
        assert_eq!(changed, json!(["offset_mm"]), "{y}: {read}");
        assert!((read["record"]["offset_mm"].as_f64().unwrap() - offset).abs() < 1e-9, "{y}: {read}");
        let heights = layout_lines(&read, "dimension_lines").into_iter().flatten().map(|p| p.y);
        let nearest = if above { heights.fold(f64::INFINITY, f64::min) } else { heights.fold(f64::NEG_INFINITY, f64::max) };
        assert!((nearest - y).abs() < 1e-9, "{y}: {read}");
    }
    let ordinate = add(&mut s, view, json!({"ordinate": {"origin": [0, 0, 30], "targets": [[80, 0, 0]], "direction": "horizontal"}}));
    for y in [190.0, 120.0] {
        let (_, read) = drag_to(&mut s, &ordinate, json!({"line_through_mm": [200, y]}));
        let leaders = layout_lines(&read, "extension_lines");
        assert!(leaders.len() == 2 && leaders.iter().all(|l| l.last().is_some_and(|end| (end.y - y).abs() < 1e-9)), "{y}: {read}");
    }
}

/// Each kind's line goes through the point it is dragged through. A length, below the box; a chain
/// up the box's front and right side, slanting from first to last, all its members' lines; the
/// distance between the box's side faces (seen edge-on at x 160 and 240, from y 135 to 165), above
/// the box, on their top ends, and below it, on their bottom ends. An angle between the top and the
/// left front edges, which meet at (160, 165): its arc, round there, through the point. A hole's
/// diameter, its rim round (200, 150): its text turned to the point, as far out as before.
#[test]
fn each_kind_takes_a_line_through_a_sheet_point() {
    let (mut s, view) = holed_front_view();
    let at = Vec2::new;
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let chain = add(&mut s, view, json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}));
    let faces = add(&mut s, view, json!({"faces": {"a": [0, 20, 15], "b": [80, 20, 15]}}));
    for (added, p) in [(&length, at(185.0, 112.0)), (&chain, at(150.0, 190.0)), (&faces, at(200.0, 180.0)), (&faces, at(200.0, 120.0))] {
        let (_, read) = drag_to(&mut s, added, json!({"line_through_mm": [p.x, p.y]}));
        let lines = layout_lines(&read, "dimension_lines");
        assert!(!lines.is_empty() && lines.iter().all(|line| off_the_line(line, p) < 1e-9), "{p:?}: {read}");
    }

    let angle = add(&mut s, view, json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}));
    let (p, vertex) = (at(200.0, 190.0), at(160.0, 165.0));
    let (_, read) = drag_to(&mut s, &angle, json!({"line_through_mm": [p.x, p.y]}));
    let arcs = layout_lines(&read, "dimension_lines");
    assert!(!arcs.is_empty() && arcs.iter().flatten().all(|q| (q.dist(vertex) - p.dist(vertex)).abs() < 1e-9), "{read}");

    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let radial = add(&mut s, view, json!({"radial": {"edge": hole}}));
    let (p, centre) = (at(230.0, 190.0), at(200.0, 150.0));
    let (changed, read) = drag_to(&mut s, &radial, json!({"line_through_mm": [p.x, p.y]}));
    assert_eq!(changed, json!(["text"]), "{read}");
    let text = box_centre(&read);
    assert!((text - centre).normalized().unwrap().dist((p - centre).normalized().unwrap()) < 1e-9, "{read}");
    assert!((text.dist(centre) - (6.0 + read["record"]["offset_mm"].as_f64().unwrap())).abs() < 1e-9, "{read}");
}

/// A text dragged to a point of its sheet (`text_to_mm`) has its box's centre there: a length's, the
/// distance between the side faces', an angle's and a hole's diameter's, each moved off its line; and
/// a text of two lines, its box taller, as the length's.
#[test]
fn a_text_dragged_to_a_sheet_point_is_centred_there() {
    let (mut s, view) = holed_front_view();
    let at = Vec2::new;
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    let kinds = [
        (json!({"length": {"edge": [40, 0, 30]}}), at(215.0, 185.0)),
        (json!({"faces": {"a": [0, 20, 15], "b": [80, 20, 15]}}), at(230.0, 112.0)),
        (json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}), at(190.0, 140.0)),
        (json!({"radial": {"edge": hole}}), at(130.0, 190.0)),
    ];
    for (kind, p) in kinds {
        let added = add(&mut s, view, kind);
        let (changed, read) = drag_to(&mut s, &added, json!({"text_to_mm": [p.x, p.y]}));
        assert!(changed.as_array().unwrap().contains(&json!("text")), "{changed}");
        assert!(box_centre(&read).dist(p) < 1e-9, "{p:?}: {read}");
    }
    let two_lines = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    edit(&mut s, &two_lines["dimension"], json!({"override_text": "SEE\nNOTE"}));
    let p = at(170.0, 120.0);
    let (_, read) = drag_to(&mut s, &two_lines, json!({"text_to_mm": [p.x, p.y]}));
    let corners = &layout_boxes(&read)[0];
    assert!(corners[3].dist(corners[0]) > 5.0 && box_centre(&read).dist(p) < 1e-9, "{read}");
}

/// A dragged text's place is kept from its view's centre, so it moves with its view: the view moved from
/// (200, 150) to (212, 143) moves the text's centre by (12, -7).
#[test]
fn a_drag_keeps_its_place_when_the_view_moves() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    drag_to(&mut s, &added, json!({"text_to_mm": [215, 185]}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"place": {"at": [212.0, 143.0]}}}));
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert!(box_centre(&read).dist(Vec2::new(227.0, 178.0)) < 1e-9, "{read}");
}

/// A drag on a turned view lands where it is dropped, and saves what the same drag saves on the view
/// unturned (#13044): the offset and the text's place are kept on the view's own axes. The front view
/// turned a quarter turn about its centre (200, 150): the top front edge then runs up at x 185, from
/// y 110 to 190. Its line dragged through (160, 150), where the turn takes (200, 190), runs from
/// (160, 110) to (160, 190) with offset 25; its text dragged to (165, 165), where the turn takes
/// (215, 185), is centred there. Both are saved as the unturned drags save them.
#[test]
fn a_drag_on_a_turned_view_saves_what_it_saves_unturned() {
    let drags = |turn: f64, line: [f64; 2], text: [f64; 2]| {
        let (mut s, view) = front_view();
        run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"rotation": turn}}));
        let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
        let (_, along) = drag_to(&mut s, &added, json!({"line_through_mm": line}));
        let (_, read) = drag_to(&mut s, &added, json!({"text_to_mm": text}));
        (along, read)
    };
    let (_, flat) = drags(0.0, [200.0, 190.0], [215.0, 185.0]);
    let (along, turned) = drags(90.0, [160.0, 150.0], [165.0, 165.0]);
    let lines = layout_lines(&along, "dimension_lines");
    let ends = |line: &Vec<Vec2>| line.iter().all(|q| (q.x - 160.0).abs() < 1e-9) && line.iter().any(|q| (q.y - 110.0).abs() < 1e-9);
    assert!(lines.len() == 1 && ends(&lines[0]) && lines[0].iter().any(|q| (q.y - 190.0).abs() < 1e-9), "{along}");
    assert!(box_centre(&turned).dist(Vec2::new(165.0, 165.0)) < 1e-9, "{turned}");
    fn close(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-9,
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| close(x, y)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w))),
            _ => a == b,
        }
    }
    for field in ["offset_mm", "text"] {
        assert!(close(&turned["record"][field], &flat["record"][field]), "{field}: turned {turned}, unturned {flat}");
    }
    // The line drag alone saves the 25 mm on paper; the text drag then moves the line to the text, turned or not.
    assert!((along["record"]["offset_mm"].as_f64().unwrap() - 25.0).abs() < 1e-9, "{along}");
}

/// A drag lands where an exploded view draws its dimension (#13048): from the bolt's top corner, lifted
/// 50 by Apart, across to the plate's top corner, horizontal; its line dragged through (300, 200)
/// runs through it there, not 25 higher, where the design's own bolt would put it.
#[test]
fn a_drag_lands_where_an_exploded_view_draws_it() {
    let (mut s, [_, exploded], bolt) = bolt_apart();
    let tops = json!({"linear": {"a": {"point": [0, 0, 30], "path": [bolt]}, "b": [100, 0, 10], "direction": "horizontal"}});
    let added = add(&mut s, exploded, tops);
    let (_, read) = drag_to(&mut s, &added, json!({"line_through_mm": [300, 200]}));
    let lines = layout_lines(&read, "dimension_lines");
    assert!(!lines.is_empty() && lines.iter().flatten().all(|q| (q.y - 200.0).abs() < 1e-9), "{read}");
}

/// A drag with no place to put the dimension is refused, in words that say why, and the drawing and its
/// undo steps are as they were: a chain's text (each sits on its member); a line between the side faces'
/// ends (no offset draws it there); a drag with the fields it sets, or two drags; a point that puts the
/// text or the line off the paper; a dimension whose view the sheet can't draw (shaded with lines); and
/// one that lost its edge.
#[test]
fn a_drag_that_cant_place_is_refused_and_changes_nothing() {
    let (mut s, view) = front_view();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let chain = add(&mut s, view, json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}))["dimension"].clone();
    let faces = add(&mut s, view, json!({"faces": {"a": [0, 20, 15], "b": [80, 20, 15]}}))["dimension"].clone();
    let baseline = json!({"baseline": {"origin": [0, 0, 0], "targets": [[80, 0, 0], [80, 0, 30]], "direction": "horizontal"}});
    let set = add(&mut s, view, baseline)["dimension"].clone();
    fn refuses(s: &mut Session, cases: &[(&Value, Value, &str)]) {
        let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
        for (id, set, why) in cases {
            let p = json!({"dimension": id, "set": set});
            let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
            assert!(e.contains(why), "{p}: {e}");
        }
        assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));
    }
    refuses(
        &mut s,
        &[
            (&chain, json!({"text_to_mm": [200, 190]}), "a chain's or a set's texts sit on their members"),
            (&faces, json!({"line_through_mm": [200, 150]}), "the dimension line cannot be placed between the measured ends. Place it past an end."),
            (&set, json!({"line_through_mm": [200, 150]}), "outside what it measures"),
            (&set, json!({"text_to_mm": [200, 120]}), "a chain's or a set's texts sit on their members"),
            (&length, json!({"text_to_mm": [200, 190], "text": "centred"}), "a drag sets `offset_mm` and `text` itself"),
            (&length, json!({"line_through_mm": [200, 190], "offset_mm": 5}), "a drag sets `offset_mm` and `text` itself"),
            (&length, json!({"text_to_mm": [200, 190], "line_through_mm": [200, 190]}), "a drag each"),
            (&length, json!({"text_to_mm": [1e8, 0]}), "on paper"),
            (&length, json!({"line_through_mm": [0, 1e8]}), "on paper"),
        ],
    );
    let ordinate = json!({"ordinate": {"origin": [0, 0, 0], "targets": [[80, 0, 0]], "direction": "horizontal"}});
    let why = refused(&mut s, json!({"view": ids::encode(view), "kind": ordinate, "line_through_mm": [200, 150]}));
    assert!(why.contains("outside what it measures"), "{why}");
    crate::drawing_scene::tests::not_drawable_yet(&mut s, view);
    refuses(&mut s, &[(&length, json!({"line_through_mm": [200, 190]}), "its view isn't drawn")]);

    let (mut s, drawing, dimension) = read_once();
    lose_the_edge(&mut s);
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    let lost = json!(ids::encode(dimension));
    refuses(&mut s, &[(&lost, json!({"line_through_mm": [200, 190]}), "what it measures has no place to draw on its view")]);
}

/// A dimension made ready to drag and laid out a way off is, byte for byte, what is drawn for it alone
/// on its sheet once `drawing.object.move` moves it that way: a length, a hole's diameter, an angle,
/// the distance between the box's side faces, a length on the view turned 30° and a horizontal length
/// on a broken view. Making it ready and laying it out change nothing: the drawing, its undo steps and
/// the session's revision stay as they were.
#[test]
fn a_dragged_dimensions_scene_is_its_scene_after_the_move() {
    fn alone(s: &Session, id: u64) -> Value {
        let d = s.drawing("test").unwrap().clone();
        let dimension = d.dimension(id).unwrap();
        let mut sessions = crate::drawing_view::ViewSessions::new(s);
        let read = sessions.read_on(&d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions).unwrap();
        let (.., scene) = alone_on_sheet(s, &d, dimension, &read[0]).unwrap_or_else(|why| panic!("{why:?}"));
        serde_json::to_value(scene).unwrap()
    }
    fn dragged_and_moved(s: &mut Session, view: u64, kind: Value, by: Vec2, what: &str) {
        let id = ids::decode(add(s, view, kind)["dimension"].as_str().unwrap()).unwrap();
        let before = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len(), s.revision);
        let drag = DimensionDrag::new(s, id).unwrap_or_else(|e| panic!("{what}: {e}"));
        let shown = serde_json::to_value(drag.scene(by).unwrap_or_else(|e| panic!("{what}: {e}"))).unwrap();
        let after = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len(), s.revision);
        assert_eq!(after, before, "{what}: making it ready and laying it out change nothing");
        let reply = run(s, "drawing.object.move", json!({"objects": [ids::encode(id)], "by_mm": [by.x, by.y]}));
        assert!(reply.get("not_moved").is_none(), "{what}: {reply}");
        assert_eq!(shown, alone(s, id), "{what}: the drag shows what the move draws");
    }
    let (mut s, view) = holed_front_view();
    let hole = json!({"body": "Box", "index": round_index(&s, [40.0, 0.0, 15.0], 6.0)});
    dragged_and_moved(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}), Vec2::new(15.0, 12.0), "a length");
    dragged_and_moved(&mut s, view, json!({"radial": {"edge": hole}}), Vec2::new(-20.0, 25.0), "a diameter");
    dragged_and_moved(&mut s, view, json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}), Vec2::new(5.0, 8.0), "an angle");
    dragged_and_moved(&mut s, view, json!({"faces": {"a": [0, 20, 15], "b": [80, 20, 15]}}), Vec2::new(10.0, 8.0), "between faces");

    let (mut s, view) = front_view();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"rotation": 30.0}}));
    dragged_and_moved(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}), Vec2::new(12.0, 10.0), "on a turned view");

    let (mut s, view) = front_view();
    let breaks = json!({"view": ids::encode(view), "angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": [{"start": 20, "end": 60, "gap_mm": 5}]});
    run(&mut s, "drawing.view.break", breaks);
    let across = json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 30], "direction": "horizontal"}});
    dragged_and_moved(&mut s, view, across, Vec2::new(6.0, 9.0), "on a broken view");
}

/// A drag reads its dimension once and sets its text once, when it is made ready; laid out again and
/// again as the pointer moves, it reads nothing and sets no text. The move command reads and sets
/// once too, where it read twice and set the text three times.
#[test]
fn a_dimension_drag_reads_its_dimension_once() {
    use crate::drawing_dimension_paper::dimension_texts;
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    drag_reads::take();
    dimension_texts::take();
    let drag = DimensionDrag::new(&s, id).unwrap();
    assert_eq!((drag_reads::take(), dimension_texts::take()), (1, 1), "made ready: read once, its text set once");
    for k in 0..20 {
        drag.scene(Vec2::new(f64::from(k), 0.5 * f64::from(k))).unwrap();
    }
    assert_eq!((drag_reads::take(), dimension_texts::take()), (0, 0), "laid out 20 times: nothing read or set again");
    run(&mut s, "drawing.object.move", json!({"objects": [added["dimension"]], "by_mm": [5, 4]}));
    assert_eq!((drag_reads::take(), dimension_texts::take()), (1, 1), "the move reads once and sets its text once");
}

/// A chain's texts sit on its members, so a drag of one of them is refused in the words edit's
/// `text_to_mm` refuses it in.
#[test]
fn a_chains_text_drag_is_refused_in_its_own_words() {
    let (mut s, view) = front_view();
    let chain = add(&mut s, view, json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}));
    let drag = DimensionDrag::new(&s, ids::decode(chain["dimension"].as_str().unwrap()).unwrap()).unwrap();
    let why = drag.ready.at(Drag::Text(Vec2::new(200.0, 190.0)), Some(&drag.text)).unwrap_err().to_string();
    assert!(why.contains("a chain's or a set's texts sit on their members: drag its line"), "{why}");
}

/// A dimension whose text waits for a font to fall back to has no size to drag by yet: made ready, its
/// place and its scene are refused in those words, and the move leaves it where it is and says why,
/// with no undo step. The character is this test's alone.
#[test]
fn a_text_waiting_for_its_font_is_not_dragged() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    // Held back, so the drag sees the text waiting however fast the search thread is.
    let hold = solidcraft_sketch::fallback::gate::hold('\u{30fe}');
    edit(&mut s, &added["dimension"], json!({"override_text": "\u{30fe} 80"}));
    let drag = DimensionDrag::new(&s, id).unwrap();
    let by = Vec2::new(5.0, 4.0);
    for why in [drag.place(by).err(), drag.scene(by).err()] {
        let why = why.map(|e| e.to_string()).unwrap_or_default();
        assert!(why.contains(TEXT_WAITS), "{why}");
    }
    let before = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let reply = run(&mut s, "drawing.object.move", json!({"objects": [added["dimension"]], "by_mm": [by.x, by.y]}));
    assert_eq!(reply["not_moved"][0]["why"], TEXT_WAITS, "{reply}");
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), before, "nothing moved, no undo step");
    drop(hold);
}

/// [`front_view`]'s box with an 8 mm hole through it from front to back, its centre halfway along and halfway up:
/// a set's middle point, as main finds a set's points only at corners and centres.
fn front_view_with_a_hole() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    drawn_from_the_front(s)
}

/// The set kinds a drag holds by their line, each `(kind, what)`, on the front view of [`front_view_with_a_hole`]'s box.
fn sets_on_the_front() -> [(Value, &'static str); 3] {
    let middle = json!({"centre": [44, 0, 15]});
    [
        (json!({"chain": {"points": [[0, 0, 0], middle, [80, 0, 0]], "direction": "horizontal"}}), "a chain"),
        (json!({"baseline": {"origin": [0, 0, 0], "targets": [middle, [80, 0, 30]], "direction": "horizontal"}}), "a baseline set"),
        (json!({"ordinate": {"origin": [0, 0, 0], "targets": [middle, [80, 0, 30]], "direction": "horizontal"}}), "an ordinate set"),
    ]
}

/// A chain's, a baseline set's and an ordinate set's texts sit on their members, so a drag holds
/// each by its line: a chain's shared line, a baseline set's nearest one, an ordinate set's leaders'
/// end. Held there, a drag by nothing lays it out where it is. Moved a way out from its view, on a
/// plain view and on one turned 30°, it is laid out byte for byte as `drawing.object.move` draws it,
/// and the move puts it where `drawing.dimension.edit`'s `line_through_mm` through that line's point
/// moved the same way does.
#[test]
fn a_chains_line_drags_to_where_its_move_puts_it() {
    fn alone(s: &Session, id: u64, view: u64) -> Value {
        let d = s.drawing("test").unwrap().clone();
        let read = crate::drawing_view::ViewSessions::new(s).read_on(&d, &[(id, view)], solidcraft_doc::Document::resolve_dimensions).unwrap();
        let (.., scene) = alone_on_sheet(s, &d, d.dimension(id).unwrap(), &read[0]).unwrap_or_else(|why| panic!("{why:?}"));
        serde_json::to_value(scene).unwrap()
    }
    for turned in [0.0, 30.0] {
        for (kind, what) in sets_on_the_front() {
            let (mut s, view) = front_view_with_a_hole();
            if turned != 0.0 {
                run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"rotation": turned}}));
            }
            let added = add(&mut s, view, kind);
            let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
            let drag = DimensionDrag::new(&s, id).unwrap_or_else(|e| panic!("{what}, turned {turned}: {e}"));
            let Ok(Drag::Line(at)) = drag.grip.clone() else { panic!("{what}, turned {turned}: held by its line: {:?}", drag.grip) };
            let still = serde_json::to_value(drag.scene(Vec2::ZERO).unwrap_or_else(|e| panic!("{what}, turned {turned}: {e}"))).unwrap();
            assert!(near_json(&still, &alone(&s, id, view)), "{what}, turned {turned}: held where it is, a drag by nothing leaves it there");
            // Out from its view's centre, so a set stays outside what it measures.
            let out = at - s.drawing("test").unwrap().view_centre(view).unwrap();
            let by = out * (8.0 / out.len());
            let shown = serde_json::to_value(drag.scene(by).unwrap_or_else(|e| panic!("{what}, turned {turned}: {e}"))).unwrap();
            let reply = run(&mut s, "drawing.object.move", json!({"objects": [added["dimension"]], "by_mm": [by.x, by.y]}));
            assert!(reply.get("not_moved").is_none(), "{what}, turned {turned}: {reply}");
            assert_eq!(shown, alone(&s, id, view), "{what}, turned {turned}: the drag shows what the move draws");
            let moved = serde_json::to_value(s.drawing("test").unwrap().dimension(id).unwrap()).unwrap();
            run(&mut s, "edit.undo", json!({}));
            edit(&mut s, &added["dimension"], json!({"line_through_mm": [at.x + by.x, at.y + by.y]}));
            let edited = serde_json::to_value(s.drawing("test").unwrap().dimension(id).unwrap()).unwrap();
            assert_eq!(moved, edited, "{what}, turned {turned}: the move and the edit's line drag agree");
        }
    }
}

/// A chain's line moves only across: a way along the line leaves its offset as it was, and a way
/// across it changes the offset by that much.
#[test]
fn moving_a_chain_moves_its_line_across_only() {
    let (mut s, view) = front_view_with_a_hole();
    let [(chain, _), ..] = sets_on_the_front();
    let added = add(&mut s, view, chain);
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    let offset = |s: &Session| s.drawing("test").unwrap().dimension(id).unwrap().offset_mm;
    let before = offset(&s);
    run(&mut s, "drawing.object.move", json!({"objects": [added["dimension"]], "by_mm": [7, 0]}));
    assert!((offset(&s) - before).abs() < 1e-9, "along the line: {before} -> {}", offset(&s));
    run(&mut s, "drawing.object.move", json!({"objects": [added["dimension"]], "by_mm": [0, -6]}));
    assert!(((offset(&s) - before).abs() - 6.0).abs() < 1e-9, "across it, by 6: {before} -> {}", offset(&s));
}

/// A set moved to a line inside what it measures stays where it is: the move says why in the set's
/// own words, changes nothing and adds no undo step.
#[test]
fn a_set_moved_inside_what_it_measures_stays_in_its_own_words() {
    let (mut s, view) = front_view_with_a_hole();
    let [_, (baseline, _), _] = sets_on_the_front();
    let added = add(&mut s, view, baseline);
    let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
    let Ok(Drag::Line(at)) = DimensionDrag::new(&s, id).unwrap().grip else { panic!("held by its line") };
    // Its nearest line moved through the view's centre: halfway up the box, between its outermost points.
    let by = s.drawing("test").unwrap().view_centre(view).unwrap() - at;
    let before = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let reply = run(&mut s, "drawing.object.move", json!({"objects": [added["dimension"]], "by_mm": [by.x, by.y]}));
    let why = reply["not_moved"][0]["why"].as_str().unwrap_or_default();
    assert!(why.contains("outside what it measures"), "{reply}");
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), before, "nothing moved, no undo step");
}

/// A dimension on a view turned 90° keeps reading the same value (#13044's acceptance): the box's 80
/// mm width, measured horizontally on the view's own axes. Its line turns with the view, so it runs up
/// the sheet, and its text reads along it, up. Turned 180°, its line is horizontal again on the other
/// side of the view's centre, as the box turned, and its text still reads left to right, not upside
/// down. Turned back, it lays out exactly as before.
#[test]
fn a_turned_views_dimension_reads_the_same_and_turns_with_it() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0], "direction": "horizontal"}}));
    let id = added["dimension"].clone();
    let layout = |s: &mut Session| run(s, INSPECT, json!({"dimension": id}));
    let line = |v: &Value| -> (Vec2, Vec2) {
        let points = v["layout"]["dimension_lines"][0].as_array().unwrap();
        let at = |p: &Value| Vec2::new(p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
        (at(&points[0]), at(points.last().unwrap()))
    };
    let reads_along = |v: &Value| {
        let corners = &v["layout"]["text_boxes"][0];
        let at = |i: usize| Vec2::new(corners[i][0].as_f64().unwrap(), corners[i][1].as_f64().unwrap());
        (at(1) - at(0)).normalized().unwrap()
    };
    let before = layout(&mut s);
    let (a, b) = line(&before);
    assert!((a.y - b.y).abs() < 1e-9 && a.y < 150.0, "horizontal, below the view's centre: {before}");
    let turn = |s: &mut Session, degrees: f64| {
        s.execute("drawing.view.edit", &json!({"view": ids::encode(view), "set": {"rotation": degrees}})).unwrap();
    };

    turn(&mut s, 90.0);
    let upright = layout(&mut s);
    reads(&upright, 80.0, "80.00");
    let (a, b) = line(&upright);
    assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() > 70.0, "it runs up the sheet: {upright}");
    assert!((reads_along(&upright) - Vec2::new(0.0, 1.0)).len() < 1e-9, "its text reads up: {upright}");

    turn(&mut s, 180.0);
    let half = layout(&mut s);
    reads(&half, 80.0, "80.00");
    let (a, b) = line(&half);
    assert!((a.y - b.y).abs() < 1e-9 && a.y > 150.0, "horizontal, above the view's centre: {half}");
    assert!((reads_along(&half) - Vec2::X).len() < 1e-9, "its text reads left to right: {half}");

    turn(&mut s, 0.0);
    assert_eq!(layout(&mut s), before, "turned back, as before");
}

/// An edit of a set's targets is read where its view draws its parts, as add reads the set
/// (#13048), with its picks in the design's frame, as add's are. From the nut's bottom (z 20, not
/// moved), the bolt's bottom corner (z 20 as the design places it) is in line with the origin on
/// the assembled view, so it is refused there; the exploded view draws it 50 higher, so there it is
/// added and reads 50.
#[test]
fn a_set_targets_edit_reads_where_its_view_draws_its_parts() {
    let (mut s, views, bolt) = bolt_apart();
    let nut = s.doc.occurrences.iter().find(|o| o.name.starts_with("Nut")).map(|o| o.id).unwrap();
    let on = |x: f64, z: f64, path: u64| json!({"point": [x, 0.0, z], "path": [path]});
    let set = json!({"baseline": {"origin": on(30.0, 20.0, nut), "targets": [on(30.0, 30.0, nut), on(0.0, 30.0, bolt)], "direction": "vertical"}});
    let [assembled, exploded] = views.map(|view| add(&mut s, view, set.clone())["dimension"].clone());
    let bottom = json!({"targets": {"add": [on(0.0, 20.0, bolt)]}});
    let p = json!({"dimension": assembled, "set": bottom});
    let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
    assert!(e.contains("a target in line with its origin has no distance to dimension"), "{e}");
    assert_eq!(edit(&mut s, &exploded, bottom)["changed"], json!(["targets"]));
    let read = run(&mut s, INSPECT, json!({"dimension": exploded}));
    let values: Vec<f64> = read["members"].as_array().unwrap().iter().map(|m| m["value"].as_f64().unwrap()).collect();
    assert!(values.len() == 3 && values.iter().zip([10.0, 60.0, 50.0]).all(|(v, want)| (v - want).abs() < 1e-6), "{read}");
}

/// A view's `hide_bodies` leaves out one body of the design's own (#22107): a dimension with a corner
/// on it is refused in words that name the body, and the drawing is left as it was; one added before
/// warns until the edit is undone. A dimension on the body it still draws is added.
#[test]
fn a_dimension_is_refused_on_a_body_its_view_leaves_out() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "Door"}));
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let across = json!({"view": v, "kind": {"linear": {"a": [80, 0, 0], "b": [100, 0, 0], "direction": "horizontal"}}});
    let added = run(&mut s, ADD, across.clone());
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide_bodies": [{"path": [], "body": "Door"}]}}));
    let words = "its hide leaves out body `Door`";
    let warned = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert_eq!(warned["warnings"], json!([format!("view {v} doesn't draw this part now: {words}")]), "{warned}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let e = refused(&mut s, across);
    assert!(e.ends_with(&format!("view {v} doesn't draw that part: {words}")), "{e}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    let on_box = run(&mut s, ADD, json!({"view": v, "kind": {"linear": {"a": [0, 0, 0], "b": [80, 0, 0], "direction": "horizontal"}}}));
    reads(&on_box, 80.0, "80.00");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(run(&mut s, INSPECT, json!({"dimension": added["dimension"]}))["warnings"].is_null());
}

/// A corner two of the design's own bodies share can be dimensioned when the view hides one of
/// them (#25952). The shared corner is the top front corner of a 20 × 30 × 10 box and the bottom
/// front corner of a 20 × 30 × 15 box stacked on it. While both are drawn, that point is refused
/// as a corner of more than one body. After the upper box is hidden, an ordinate from the lower
/// box's origin to that corner reads 10 mm, the height of the lower box, and the corner is saved
/// on the lower box. A corner only the hidden box has is still refused because the view does not
/// draw that box.
#[test]
fn a_shared_corner_is_dimensioned_when_the_other_body_is_hidden() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Lower", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 15, "corner": [0, 0, 10], "body_name": "Upper", "operation": "new"}));
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let kind = json!({"ordinate": {"origin": [0, 0, 0], "targets": [[20, 0, 10]], "direction": "vertical"}});
    let shared = json!({"view": v, "kind": kind});
    let e = refused(&mut s, shared.clone());
    assert!(e.contains("[20, 0, 10] is a corner of more than one body"), "{e}");
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide_bodies": [{"path": [], "body": "Upper"}]}}));
    let added = run(&mut s, ADD, shared);
    assert_eq!(added["record"]["kind"]["ordinate"]["targets"][0]["body"], json!("Lower"), "{added}");
    assert_eq!((added["status"].as_str(), added.get("text")), (Some("ok"), None), "{added}");
    assert!((added["value"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{added}");
    // Members are the targets. The origin is not one of them; a target in line with it would read 0.
    let members: Vec<String> = added["members"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(members, ["10.00"], "{added}");
    let only_upper = json!({"view": v, "kind": {"linear": {"a": [0, 0, 25], "b": [20, 0, 25], "direction": "horizontal"}}});
    let e = refused(&mut s, only_upper);
    assert!(e.contains("doesn't draw that part") && e.contains("Upper"), "{e}");
}

/// The same for the parts of an assembly, whose corner is picked without an occurrence path
/// (#44554): of two 100 mm boxes end to end, each its own component, the one the view hides doesn't
/// make the corner between them ambiguous, whether its occurrence or its body is hidden. The
/// dimension is saved on the box drawn, and a corner only the hidden box has is refused as not drawn.
#[test]
fn a_corner_shared_with_a_hidden_part_is_dimensioned_without_a_path() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 80, "body_name": "Left"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 80, "corner": [100, 0, 0], "operation": "new", "body_name": "Right"}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["Left", "Right"]}));
    let path = |s: &Session, body: &str| s.doc.first_path(s.doc.model_body_component(s.model.state().body(body).unwrap()));
    let (left, right) = (path(&s, "Left"), path(&s, "Right"));
    assert!(left.len() == 1 && right.len() == 1 && left != right, "{left:?} {right:?}");
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let across = |a: i32, b: i32| json!({"view": v, "kind": {"linear": {"a": [a, 0, 0], "b": [b, 0, 0], "direction": "horizontal"}}});
    let e = refused(&mut s, across(0, 100));
    assert!(e.contains("[100, 0, 0] is a corner of more than one body"), "{e}");
    for (set, drawn, ends, hidden) in [
        (json!({"hide": [right]}), "Left", (0, 100), 200),
        (json!({"hide": null, "hide_bodies": [{"path": right, "body": "Right"}]}), "Left", (0, 100), 200),
        (json!({"hide": [left], "hide_bodies": null}), "Right", (100, 200), 0),
    ] {
        run(&mut s, "drawing.view.edit", json!({"view": v, "set": set}));
        let added = run(&mut s, ADD, across(ends.0, ends.1));
        let kind = &added["record"]["kind"]["linear"];
        assert_eq!((&kind["a"]["body"], &kind["b"]["body"]), (&json!(drawn), &json!(drawn)), "{set}: {added}");
        assert!((added["value"].as_f64().unwrap() - 100.0).abs() < 1e-9, "{set}: {added}");
        assert!(run(&mut s, INSPECT, json!({"dimension": added["dimension"]}))["warnings"].is_null(), "{set}");
        let e = refused(&mut s, across(100, hidden));
        assert!(e.contains("doesn't draw that part"), "{set}: {e}");
    }
}

/// A view of another configuration names a part by where that configuration keeps it (follow-up to
/// #44554): the design moves the box into component A, whose occurrence the view hides, and the row
/// the view draws leaves the box out of A. Its corners are named and its dimension has no warning; a
/// view of the design itself leaves the box out.
#[test]
fn a_corner_is_named_where_the_views_configuration_keeps_its_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 80, "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "operation": "new_body", "body_name": "Other"}));
    run(&mut s, "component.create", json!({"name": "A", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Box"], "component": "A"}));
    let transfer = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::BodyTransfer { .. })).unwrap().name.clone();
    run(&mut s, "config.configure", json!({"params": [], "features": [transfer]}));
    run(&mut s, "config.row", json!({"name": "In A", "values": {(format!("suppress:{transfer}")): false}}));
    run(&mut s, "config.row", json!({"name": "Apart", "values": {(format!("suppress:{transfer}")): true}}));
    run(&mut s, "config.activate", json!({"row": "In A"}));
    let hidden = s.doc.first_path(s.doc.model_body_component(s.model.state().body("Box").unwrap()));
    assert_eq!(hidden.len(), 1, "the design keeps the box in A");
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let across = json!({"view": v, "kind": {"linear": {"a": [0, 0, 0], "b": [100, 0, 0], "direction": "horizontal"}}});
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [hidden]}}));
    let e = refused(&mut s, across.clone());
    assert!(e.contains("doesn't draw that part"), "{e}");
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"configuration": "Apart"}}));
    let added = run(&mut s, ADD, across);
    assert!((added["value"].as_f64().unwrap() - 100.0).abs() < 1e-9, "{added}");
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert!(read["warnings"].is_null(), "{read}");
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"configuration": "active"}}));
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert!(read["warnings"][0].as_str().is_some_and(|w| w.contains("doesn't draw this part now")), "{read}");
}

/// A body the view's configuration leaves out keeps the place the design gives it: hidden there, it
/// takes no part in naming a corner it shares with a body the view draws.
#[test]
fn a_corner_shared_with_a_hidden_part_the_views_configuration_leaves_out_is_named() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 80, "body_name": "Left"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 80, "corner": [100, 0, 0], "operation": "new", "body_name": "Right"}));
    let right_box = s.doc.features.last().unwrap().name.clone();
    run(&mut s, "component.from_bodies", json!({"bodies": ["Right"]}));
    let right = s.doc.first_path(s.doc.model_body_component(s.model.state().body("Right").unwrap()));
    assert_eq!(right.len(), 1, "the design keeps it in a component");
    run(&mut s, "config.configure", json!({"params": [], "features": [right_box]}));
    run(&mut s, "config.row", json!({"name": "Both", "values": {(format!("suppress:{right_box}")): false}}));
    run(&mut s, "config.row", json!({"name": "Left only", "values": {(format!("suppress:{right_box}")): true}}));
    run(&mut s, "config.activate", json!({"row": "Both"}));
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [right], "configuration": "Left only"}}));
    let across = json!({"view": v, "kind": {"linear": {"a": [0, 0, 0], "b": [100, 0, 0], "direction": "horizontal"}}});
    let added = run(&mut s, ADD, across);
    let kind = &added["record"]["kind"]["linear"];
    assert_eq!((&kind["a"]["body"], &kind["b"]["body"]), (&json!("Left"), &json!("Left")), "{added}");
}

/// A view that shows only what the design shows (#22107) leaves out a body hidden in the browser: a
/// dimension on it is refused in words that say so, and one added before warns until the body is
/// shown again. A view of every body still takes it.
#[test]
fn a_dimension_is_refused_on_a_body_the_design_hides() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "Door"}));
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let across = json!({"view": v, "kind": {"linear": {"a": [80, 0, 0], "b": [100, 0, 0], "direction": "horizontal"}}});
    let added = run(&mut s, ADD, across.clone());
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"shows": "design"}}));
    assert!(run(&mut s, INSPECT, json!({"dimension": added["dimension"]}))["warnings"].is_null(), "nothing hidden yet");
    run(&mut s, "browser.visibility", json!({"items": ["Door"], "visible": false}));
    let words = "it's hidden in the design and the view shows only what the design shows";
    let warned = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    assert_eq!(warned["warnings"], json!([format!("view {v} doesn't draw this part now: {words}")]), "{warned}");
    let e = refused(&mut s, across.clone());
    assert!(e.ends_with(&format!("view {v} doesn't draw that part: {words}")), "{e}");
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"shows": "all"}}));
    run(&mut s, ADD, across);
    run(&mut s, "browser.visibility", json!({"items": ["Door"], "visible": true}));
    assert!(run(&mut s, INSPECT, json!({"dimension": added["dimension"]}))["warnings"].is_null());
}

/// A 80 x 40 x 30 mm box with a Ø10 boss along X on its right face and a Ø12 through-bore along Z
/// at (30, 20), plus a drawing with a Top base view at (100, 230), a Front base view at (100, 120)
/// and a full section view cut along Y = 20 (arrows left of the +X line: looking toward +Y, the Front direction, so it is not mirrored) at (280, 145),
/// all at 1:1. Returns `(session, top, front, section, on_boss, on_bore)`.
fn sectioned_cylinder_views() -> (Session, u64, u64, u64, [f64; 3], [f64; 3]) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [80, 20, 15], "axis": "X", "operation": "join", "targets": ["Box"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 32, "base": [30, 20, -1], "axis": "Z", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = ids::decode(
        run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [100.0, 230.0]}))["view"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let front = ids::decode(
        run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [100.0, 120.0]}))["view"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let section = ids::decode(
        run(
            &mut s,
            "drawing.view.section",
            json!({
                "parent": ids::encode(top),
                "line": {"kind": "full", "points": [[-10.0, 20.0], [110.0, 20.0]], "arrows": "left"},
                "place": {"at": [280.0, 145.0]}
            }),
        )["view"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let angle = 30f64.to_radians();
    let on_boss = [90.0, 20.0 - 5.0 * angle.det_sin(), 15.0 + 5.0 * angle.det_cos()];
    let on_bore = [30.0 + 6.0 * angle.det_cos(), 20.0 - 6.0 * angle.det_sin(), 15.0];
    (s, top, front, section, on_boss, on_bore)
}

/// Asserts that `section_reply` has the same view-relative `offset_mm`, `text` (when `check_text`
/// is true) and `layout` (shifted by `shift` from `front` to `section`) as `base_reply`.
fn assert_matches_base_layout(base_reply: &Value, section_reply: &Value, shift: Vec2, check_text: bool) {
    assert!(section_reply.get("layout").is_some() && section_reply.get("layout_why").is_none(), "{section_reply}");
    let base_off = base_reply["record"]["offset_mm"].as_f64().unwrap();
    let sec_off = section_reply["record"]["offset_mm"].as_f64().unwrap();
    assert!((sec_off - base_off).abs() < 1e-9, "offset mismatch: base={base_off}, section={sec_off}");
    if check_text {
        match (&base_reply["record"]["text"], &section_reply["record"]["text"]) {
            (Value::Object(b), Value::Object(sec)) if b.contains_key("at") && sec.contains_key("at") => {
                assert!(xy(&b["at"]).dist(xy(&sec["at"])) < 1e-9, "text mismatch: {b:?} vs {sec:?}");
            }
            (b, sec) => assert_eq!(sec, b, "text mismatch"),
        }
    }
    for key in ["extension_lines", "dimension_lines"] {
        let base_lines = layout_lines(base_reply, key);
        let sec_lines = layout_lines(section_reply, key);
        assert_eq!(sec_lines.len(), base_lines.len(), "{key}: {section_reply}");
        for (b, sec) in base_lines.iter().zip(&sec_lines) {
            let shifted: Vec<Vec2> = b.iter().map(|p| *p + shift).collect();
            assert!(same_points(sec, &shifted, 1e-9), "{key}: base={b:?} shifted={shifted:?} section={sec:?}");
        }
    }
    let base_arrows = layout_arrows(base_reply);
    let sec_arrows = layout_arrows(section_reply);
    assert_eq!(sec_arrows.len(), base_arrows.len(), "arrows: {section_reply}");
    for ((btip, bdir), (stip, sdir)) in base_arrows.iter().zip(&sec_arrows) {
        assert!(stip.dist(*btip + shift) < 1e-9 && sdir.dist(*bdir) < 1e-9, "arrows: {base_arrows:?} vs {sec_arrows:?}");
    }
    let base_boxes = layout_boxes(base_reply);
    let sec_boxes = layout_boxes(section_reply);
    assert_eq!(sec_boxes.len(), base_boxes.len(), "boxes: {section_reply}");
    for (b, sec) in base_boxes.iter().zip(&sec_boxes) {
        let shifted: Vec<Vec2> = b.iter().map(|p| *p + shift).collect();
        assert!(same_points(sec, &shifted, 1e-9), "boxes: {b:?} vs {sec:?}");
    }
}

/// Drag placement of cylinder dimensions (`text_to_mm` and `line_through_mm`) works on a full
/// section view (#509) identically to the base view, in `add` (with and without `dry_run`),
/// `preview_scene`, `edit`, and `drawing.scene`, for both an external boss and a cut-open bore.
#[test]
fn a_cylinders_drag_placement_works_on_a_full_section_view() {
    let (mut s, _, front, section, on_boss, on_bore) = sectioned_cylinder_views();
    let shift = Vec2::new(180.0, 25.0);
    let f = ids::encode(front);
    let sec = ids::encode(section);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);

    for (face, value, text, base_text_pt, base_line_pt) in
        [(on_boss, 10.0, "⌀10.00", [165.0, 138.0], [165.0, 120.0]), (on_bore, 12.0, "⌀12.00", [85.0, 150.0], [80.0, 145.0])]
    {
        let sec_text_pt = [base_text_pt[0] + shift.x, base_text_pt[1] + shift.y];
        let sec_line_pt = [base_line_pt[0] + shift.x, base_line_pt[1] + shift.y];
        let kind = json!({"cylinder": {"face": face}});

        // `text_to_mm`: add on base vs dry_run + preview_scene + add on full section view.
        let base_text = run(&mut s, ADD, json!({"view": f, "kind": kind, "text_to_mm": base_text_pt}));
        reads(&base_text, value, text);

        let sec_text_params = json!({"view": sec, "kind": kind, "text_to_mm": sec_text_pt});
        let scene_preview = preview_scene(&s, &sec_text_params).unwrap_or_else(|e| panic!("preview_scene text_to_mm: {e}"));
        assert!(!scene_preview.groups.is_empty() && !scene_preview.groups[0].items.is_empty(), "{scene_preview:?}");
        let dry_text = previewed(&mut s, &sec_text_params);
        let added_text = run(&mut s, ADD, sec_text_params);
        assert_eq!(dry_text, added_text);
        reads(&added_text, value, text);
        assert!(box_centre(&added_text).dist(Vec2::from(sec_text_pt)) < 1e-9, "{added_text}");
        assert_matches_base_layout(&base_text, &added_text, shift, true);

        // `line_through_mm`: add on base vs dry_run + preview_scene + add on full section view.
        let base_line = run(&mut s, ADD, json!({"view": f, "kind": kind, "line_through_mm": base_line_pt}));
        reads(&base_line, value, text);

        let sec_line_params = json!({"view": sec, "kind": kind, "line_through_mm": sec_line_pt});
        let scene_preview = preview_scene(&s, &sec_line_params).unwrap_or_else(|e| panic!("preview_scene line_through_mm: {e}"));
        assert!(!scene_preview.groups.is_empty() && !scene_preview.groups[0].items.is_empty(), "{scene_preview:?}");
        let dry_line = previewed(&mut s, &sec_line_params);
        let added_line = run(&mut s, ADD, sec_line_params);
        assert_eq!(dry_line, added_line);
        reads(&added_line, value, text);
        let lines = layout_lines(&added_line, "dimension_lines");
        assert!(!lines.is_empty() && lines.iter().all(|l| off_the_line(l, Vec2::from(sec_line_pt)) < 1e-9), "{added_line}");
        assert_matches_base_layout(&base_line, &added_line, shift, false);

        // `drawing.scene` draws both section-view dimensions without `why`.
        let scene = run(&mut s, "drawing.scene", json!({"sheet": sheet}));
        for dim in [&added_text["dimension"], &added_line["dimension"]] {
            let entry =
                scene["dimensions"].as_array().unwrap().iter().find(|d| d["dimension"] == *dim).unwrap_or_else(|| panic!("missing {dim} in {scene}"));
            assert_eq!((entry["status"].as_str(), entry["drawn"].as_bool()), (Some("ok"), Some(true)), "{entry}");
            assert!(entry.get("why").is_none(), "{entry}");
        }
    }

    // `drawing.dimension.edit` dragging an existing section-view cylinder dimension.
    let base_dim = add(&mut s, front, json!({"cylinder": {"face": on_boss}}));
    let (_, base_edit_line) = drag_to(&mut s, &base_dim, json!({"line_through_mm": [115.0, 120.0]}));
    let (_, base_edit_text) = drag_to(&mut s, &base_dim, json!({"text_to_mm": [120.0, 102.0]}));

    let sec_dim = add(&mut s, section, json!({"cylinder": {"face": on_boss}}));
    reads(&sec_dim, 10.0, "⌀10.00");

    let (changed, dragged_line) = drag_to(&mut s, &sec_dim, json!({"line_through_mm": [295.0, 145.0]}));
    assert_eq!(changed, json!(["offset_mm"]), "{dragged_line}");
    let lines = layout_lines(&dragged_line, "dimension_lines");
    assert!(!lines.is_empty() && lines.iter().all(|l| off_the_line(l, Vec2::new(295.0, 145.0)) < 1e-9), "{dragged_line}");
    assert_matches_base_layout(&base_edit_line, &dragged_line, shift, false);

    let (changed, dragged_text) = drag_to(&mut s, &sec_dim, json!({"text_to_mm": [300.0, 127.0]}));
    assert!(changed.as_array().unwrap().contains(&json!("text")), "{changed}");
    assert!(box_centre(&dragged_text).dist(Vec2::new(300.0, 127.0)) < 1e-9, "{dragged_text}");
    assert_matches_base_layout(&base_edit_text, &dragged_text, shift, true);
}

/// Refusal cases for cylinder drag placement on section views (#509): dragging `line_through_mm`
/// between a cylinder's ends on a full section view is refused with advice to place it past an end. Drag
/// placement on a shaded full section still works. A saved aligned section, which cannot be
/// drawn, refuses both placements without changing the drawing or its undo history.
#[test]
fn a_cylinders_drag_on_undrawn_or_invalid_section_is_refused() {
    let (mut s, top, _, section, on_boss, on_bore) = sectioned_cylinder_views();
    let sec = ids::encode(section);
    let sec_boss = add(&mut s, section, json!({"cylinder": {"face": on_boss}}))["dimension"].clone();
    let sec_bore = add(&mut s, section, json!({"cylinder": {"face": on_bore}}))["dimension"].clone();

    let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    for p in [
        json!({"view": sec, "kind": {"cylinder": {"face": on_boss}}, "line_through_mm": [320.0, 145.0]}),
        json!({"view": sec, "kind": {"cylinder": {"face": on_bore}}, "line_through_mm": [260.0, 145.0]}),
    ] {
        let e = refused_alike(&mut s, &p);
        assert!(e.contains("the dimension line cannot be placed between the measured ends. Place it past an end."), "{p}: {e}");
    }
    for (id, pt) in [(&sec_boss, [320.0, 145.0]), (&sec_bore, [260.0, 145.0])] {
        let p = json!({"dimension": id, "set": {"line_through_mm": pt}});
        let e = s.execute(EDIT, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains("the dimension line cannot be placed between the measured ends. Place it past an end."), "{p}: {e}");
    }
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));

    // An "aligned" section view can't be made yet, so no dimension can be dragged on one.
    let aligned = json!({
        "parent": ids::encode(top),
        "line": {"kind": "aligned", "points": [[50.0, 45.0], [50.0, 20.0], [110.0, 20.0]], "arrows": "right"},
        "place": {"at": [280.0, 230.0]}
    });
    let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let e = s.execute("drawing.view.section", &aligned).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {aligned}"));
    assert!(e.contains("not supported yet: an aligned section"), "{e}");
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));

    // Shading changes no dimension. The boss has radius 5, so both drag previews read diameter 10.
    run(&mut s, "drawing.view.edit", json!({"view": sec, "set": {"visual_style": "shaded"}}));
    let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let drags = [
        json!({"view": sec, "kind": {"cylinder": {"face": on_boss}}, "text_to_mm": [345.0, 163.0]}),
        json!({"view": sec, "kind": {"cylinder": {"face": on_boss}}, "line_through_mm": [345.0, 145.0]}),
    ];
    for p in &drags {
        let dry = previewed(&mut s, p);
        reads(&dry, 10.0, "⌀10.00");
    }
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));

    // A saved aligned cut can still be opened. Keep the same first leg and arrow side
    // as the full section so the X-axis boss stays side-on for these dimension drags.
    s.edit_drawing(EDIT, |d| {
        use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
        let points = vec![Vec2::new(-10.0, 20.0), Vec2::new(50.0, 20.0), Vec2::new(50.0, 45.0)];
        let v = d.views.iter_mut().find(|v| v.id == section).unwrap();
        let ViewKind::Section { line, .. } = &mut std::sync::Arc::make_mut(v).kind else { panic!("expected a section") };
        *line = CuttingLine::new(SectionKind::Aligned, points, ArrowSide::Left).unwrap();
        Ok(())
    })
    .unwrap();
    let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    for p in &drags {
        let e = refused_alike(&mut s, p);
        assert!(e.contains("its view isn't drawn"), "{p}: {e}");
    }
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));
}

/// A drawing whose units are micrometres spelled with Greek mu (`\u{3bc}m`) scales dimension
/// numbers, `{value}` templates, layout boxes, undo/redo and saved drawings identically to `\u{b5}m`
/// and `um`: 25.4 mm reads 25400.00 and a 6 mm hole reads Ø6000.00.
#[test]
fn dimensions_follow_greek_mu_drawing_units_across_templates_undo_and_reopen() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 25.4, "width": 20, "height": 10, "body_name": "Box"}));
    let (mut s, view) = drawn_from_the_front(s);
    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 22, "base": [12.7, -1, 5], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));

    let plain_length = add(&mut s, view, json!({"length": {"edge": [12.7, 0, 10]}}))["dimension"].clone();
    let templated_linear = run(
        &mut s,
        ADD,
        json!({
            "view": ids::encode(view),
            "kind": {"linear": {"a": [0, 0, 0], "b": [25.4, 0, 0], "direction": "horizontal"}},
            "override_text": "L = {value}",
        }),
    )["dimension"]
        .clone();
    let hole = json!({"body": "Box", "index": round_index(&s, [12.7, 0.0, 5.0], 3.0)});
    let templated_radial = run(
        &mut s,
        ADD,
        json!({
            "view": ids::encode(view),
            "kind": {"radial": {"edge": hole}},
            "override_text": "2× {value} THRU",
        }),
    )["dimension"]
        .clone();

    let assert_texts = |s: &mut Session, plain: &str, linear: &str, radial_num: &str, radial: &str| {
        let len_reply = run(s, INSPECT, json!({"dimension": plain_length}));
        reads(&len_reply, 25.4, plain);
        assert_eq!(len_reply["measured_text"], json!(plain), "{len_reply}");

        let lin_reply = run(s, INSPECT, json!({"dimension": templated_linear}));
        reads(&lin_reply, 25.4, linear);
        assert_eq!(lin_reply["measured_text"], json!(plain), "{lin_reply}");

        let rad_reply = run(s, INSPECT, json!({"dimension": templated_radial}));
        reads(&rad_reply, 6.0, radial);
        assert_eq!(rad_reply["measured_text"], json!(radial_num), "{rad_reply}");
    };

    assert_texts(&mut s, "25.40", "L = 25.40", "⌀6.00", "2× ⌀6.00 THRU");

    for unit in ["\u{3bc}m", "\u{b5}m", "um"] {
        run(&mut s, "drawing.set", json!({"units": unit}));
        assert_eq!(run(&mut s, "drawing.inspect", json!({}))["units"], json!({"fixed": {"unit": unit}}));
        assert_texts(&mut s, "25400.00", "L = 25400.00", "⌀6000.00", "2× ⌀6000.00 THRU");
    }

    run(&mut s, "drawing.set", json!({"units": "mm"}));
    assert_texts(&mut s, "25.40", "L = 25.40", "⌀6.00", "2× ⌀6.00 THRU");

    run(&mut s, "drawing.set", json!({"units": "\u{3bc}m"}));
    let microns = run(&mut s, INSPECT, json!({"dimension": plain_length}));
    let corners = &layout_boxes(&microns)[0];
    assert!(((corners[1].x - corners[0].x) - measured("25400.00")).abs() < 1e-9, "{microns}");
    assert_texts(&mut s, "25400.00", "L = 25400.00", "⌀6000.00", "2× ⌀6000.00 THRU");

    run(&mut s, "edit.undo", json!({}));
    assert_texts(&mut s, "25.40", "L = 25.40", "⌀6.00", "2× ⌀6.00 THRU");

    run(&mut s, "edit.redo", json!({}));
    assert_texts(&mut s, "25400.00", "L = 25400.00", "⌀6000.00", "2× ⌀6000.00 THRU");

    let mut opened = reopened(&mut s, drawing, "greek-mu-units.solidcraft");
    assert_eq!(run(&mut opened, "drawing.inspect", json!({}))["units"], json!({"fixed": {"unit": "\u{3bc}m"}}));
    assert_texts(&mut opened, "25400.00", "L = 25400.00", "⌀6000.00", "2× ⌀6000.00 THRU");
}

/// On an ASME drawing (ANSI B by default, or ISO A3 switched via `drawing.gdt.standard`), linear
/// dimensions place horizontal unidirectional text inside a broken dimension line
/// (ASME Y14.5-2018 §1.7.1), including when dragged or on a rotated view; switching to ISO
/// immediately invalidates the sheet cache back to aligned text above an unbroken line (ISO 129-1).
#[test]
fn asme_dimensions_use_unidirectional_horizontal_text_in_a_broken_line() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 20, "height": 30, "body_name": "Box"}));
    run(
        &mut s,
        "drawing.create",
        json!({
            "projection": "third",
            "units": "mm",
            "first_sheet_paper": {"size": {"standard": "ansi_b"}, "orientation": "landscape"},
            "line_group": "0.7",
        }),
    );
    let mut d = (**s.drawing("test").unwrap()).clone();
    let view = d.allocate_id(&mut ids::IdSource::seeded(4896)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    d.add_views([Arc::new(View {
        id: view,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([200.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        label: None,
        rotation: 0.0,
        breaks: None,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));

    let horiz = add(&mut s, view, json!({"length": {"edge": [25, 0, 30]}}))["dimension"].clone();
    let vert = add(&mut s, view, json!({"length": {"edge": [0, 0, 15]}}))["dimension"].clone();
    let diag = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": [50, 0, 30], "direction": "aligned"}}))["dimension"].clone();

    let scene_text_angle = |s: &mut Session, dim: &Value| -> f64 {
        let dim_id = ids::decode(dim.as_str().unwrap()).unwrap();
        let scene = run(s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
        let group = scene["scene"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["kind"] == "dimension" && g["object"].as_u64() == Some(dim_id))
            .unwrap_or_else(|| panic!("no dimension group for {dim}: {scene}"));
        let text = group["items"].as_array().unwrap().iter().find(|item| item["kind"] == "text").unwrap_or_else(|| panic!("no text item in {group}"));
        text["angle"].as_f64().unwrap()
    };

    for dim in [&horiz, &vert, &diag] {
        let angle = scene_text_angle(&mut s, dim);
        assert!(angle.abs() < 1e-9, "ASME dimension {dim} text angle should be 0, got {angle}");
        let inspected = run(&mut s, INSPECT, json!({"dimension": dim}));
        let lines = layout_lines(&inspected, "dimension_lines");
        assert_eq!(lines.len(), 2, "ASME dimension {dim} line should be broken in two: {inspected}");
        let corners = &layout_boxes(&inspected)[0];
        assert!(
            corners[1].x > corners[0].x && (corners[1].y - corners[0].y).abs() < 1e-9,
            "ASME text box {dim} should run horizontally: {corners:?}"
        );
    }

    // Vertical dimension text centre sits directly on the vertical dimension line (not shifted left).
    let vert_inspect = run(&mut s, INSPECT, json!({"dimension": &vert}));
    let vert_lines = layout_lines(&vert_inspect, "dimension_lines");
    let vert_box = &layout_boxes(&vert_inspect)[0];
    let vert_centre = (vert_box[0] + vert_box[1] + vert_box[2] + vert_box[3]) * 0.25;
    assert!((vert_centre.x - vert_lines[0][0].x).abs() < 1e-9, "text centred on vertical line: {vert_centre:?} {vert_lines:?}");

    // Dragging the vertical dimension's text lands its box centre exactly on the target point.
    let target = Vec2::new(155.0, 155.0);
    edit(&mut s, &vert, json!({"text_to_mm": [target.x, target.y]}));
    let dragged_inspect = run(&mut s, INSPECT, json!({"dimension": &vert}));
    let dragged_box = &layout_boxes(&dragged_inspect)[0];
    let dragged_centre = (dragged_box[0] + dragged_box[1] + dragged_box[2] + dragged_box[3]) * 0.25;
    assert!(dragged_centre.dist(target) < 1e-9, "dragged ASME text centre {dragged_centre:?} != {target:?}");

    // Turning the view 90° keeps ASME text horizontal on the sheet with a broken dimension line.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"rotation": 90.0}}));
    assert!(scene_text_angle(&mut s, &horiz).abs() < 1e-9, "rotated view ASME text stays horizontal");
    let rotated_horiz = run(&mut s, INSPECT, json!({"dimension": &horiz}));
    assert_eq!(layout_lines(&rotated_horiz, "dimension_lines").len(), 2, "rotated ASME line stays broken: {rotated_horiz}");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"rotation": 0.0}}));

    // Switching the drawing's standard to ISO invalidates the scene cache and switches to aligned text above an unbroken line.
    run(&mut s, "drawing.gdt.standard", json!({"standard": "iso"}));
    let iso_angle = scene_text_angle(&mut s, &vert);
    assert!((iso_angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "ISO vertical text angle should be pi/2, got {iso_angle}");
    let iso_vert = run(&mut s, INSPECT, json!({"dimension": &vert}));
    assert_eq!(layout_lines(&iso_vert, "dimension_lines").len(), 1, "ISO line should be unbroken: {iso_vert}");

    // Switching back to ASME restores unidirectional horizontal text.
    run(&mut s, "drawing.gdt.standard", json!({"standard": "asme"}));
    assert!(scene_text_angle(&mut s, &vert).abs() < 1e-9, "restored ASME text angle should be 0");
    let asme_again = run(&mut s, INSPECT, json!({"dimension": &vert}));
    assert_eq!(layout_lines(&asme_again, "dimension_lines").len(), 2, "restored ASME line should be broken: {asme_again}");

    // On a default ISO A3 drawing, dimensions start aligned and switch to unidirectional when ASME is chosen.
    let (mut iso_s, iso_view) = front_view();
    let iso_sheet = iso_s.drawing("test").unwrap().sheets[0].id;
    let iso_dim = add(&mut iso_s, iso_view, json!({"length": {"edge": [0, 0, 15]}}))["dimension"].clone();
    let iso_dim_id = ids::decode(iso_dim.as_str().unwrap()).unwrap();
    let iso_scene_angle = |s: &mut Session| -> f64 {
        let scene = run(s, "drawing.scene", json!({"sheet": ids::encode(iso_sheet)}));
        let group = scene["scene"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["kind"] == "dimension" && g["object"].as_u64() == Some(iso_dim_id))
            .unwrap();
        group["items"].as_array().unwrap().iter().find(|item| item["kind"] == "text").unwrap()["angle"].as_f64().unwrap()
    };
    assert!((iso_scene_angle(&mut iso_s) - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "A3 default is ISO aligned");
    run(&mut iso_s, "drawing.gdt.standard", json!({"standard": "asme"}));
    assert!(iso_scene_angle(&mut iso_s).abs() < 1e-9, "A3 switched to ASME is unidirectional");
}

/// Adding, editing, undoing, reopening, exporting, and checking drawing dimensions with
/// symmetric ± deviations, unequal stacked deviations, limits, and ISO 286 fit codes (#26390).
#[test]
fn a_dimension_tolerance_or_fit_adds_edits_undoes_reopens_exports_and_passes_check() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 24, "base": [10, -2, 10], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let (mut s, view) = drawn_from_the_front(s);
    let drawing = s.drawing("test").unwrap().id;
    let view_id = ids::encode(view);

    // 1. Symmetric ± deviation: 20 ±0.1
    let sym = run(
        &mut s,
        ADD,
        json!({"view": view_id, "kind": {"length": {"edge": [10, 0, 20]}}, "decimals": 0, "tolerance": {"plus": 0.1, "minus": 0.1}}),
    );
    reads(&sym, 20.0, "20 ±0.1");
    assert_eq!(sym["measured_text"], json!("20"));
    assert_eq!(sym["record"]["tolerance"], json!({"plus": 0.1, "minus": 0.1}));

    // 2. Limits: 20.1 / 19.9
    let lim = run(
        &mut s,
        ADD,
        json!({"view": view_id, "kind": {"length": {"edge": [10, 0, 0]}}, "decimals": 0, "tolerance": {"upper": 20.1, "lower": 19.9}}),
    );
    reads(&lim, 20.0, "20.1/19.9");
    assert_eq!(lim["record"]["tolerance"], json!({"upper": 20.1, "lower": 19.9}));

    // 3. Fit code on hole diameter: Ø12 H7
    let hole = json!({"body": "Box", "index": round_index(&s, [10.0, 0.0, 10.0], 6.0)});
    let fit = run(&mut s, ADD, json!({"view": view_id, "kind": {"radial": {"edge": hole}}, "decimals": 0, "tolerance": {"fit": "H7"}}));
    reads(&fit, 12.0, "⌀12 H7");
    assert_eq!(fit["record"]["tolerance"], json!({"fit": "H7"}));

    // `drawing.check` sees none of these as Overridden (unlike raw override_text without {value}).
    let checked = run(&mut s, "drawing.check", json!({}));
    assert_eq!(checked["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "overridden").count(), 0, "{checked}");

    // Edit to unequal stacked deviations, undo, redo, and clear with `null`.
    let sym_id = sym["dimension"].clone();
    let edited = edit(&mut s, &sym_id, json!({"tolerance": {"plus": 0.2, "minus": 0.05}}));
    assert_eq!(edited["changed"], json!(["tolerance"]));
    reads(&run(&mut s, INSPECT, json!({"dimension": sym_id})), 20.0, "20 +0.20/−0.05");

    run(&mut s, "edit.undo", json!({}));
    reads(&run(&mut s, INSPECT, json!({"dimension": sym_id})), 20.0, "20 ±0.1");
    run(&mut s, "edit.redo", json!({}));
    reads(&run(&mut s, INSPECT, json!({"dimension": sym_id})), 20.0, "20 +0.20/−0.05");

    // SVG and DXF export succeed with stacked deviations, stacked limits, and fit code.
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    assert!(run(&mut s, "drawing.export", json!({"sheet": sheet, "format": "svg"}))["svg"].as_str().is_some());
    assert!(run(&mut s, "drawing.export", json!({"sheet": sheet, "format": "dxf"}))["dxf"].as_str().is_some());

    // Save and reopen preserves all tolerance records and formatted texts.
    let mut opened = reopened(&mut s, drawing, "dimension-tolerance.solidcraft");
    reads(&run(&mut opened, INSPECT, json!({"dimension": sym_id})), 20.0, "20 +0.20/−0.05");
    reads(&run(&mut opened, INSPECT, json!({"dimension": lim["dimension"]})), 20.0, "20.1/19.9");
    reads(&run(&mut opened, INSPECT, json!({"dimension": fit["dimension"]})), 12.0, "⌀12 H7");

    // Clearing tolerance restores plain nominal display.
    let cleared = edit(&mut opened, &sym_id, json!({"tolerance": null}));
    assert_eq!(cleared["changed"], json!(["tolerance"]));
    reads(&run(&mut opened, INSPECT, json!({"dimension": sym_id})), 20.0, "20");
    assert_eq!(run(&mut opened, INSPECT, json!({"dimension": sym_id}))["record"].get("tolerance"), None);
}

/// Tolerance conversions follow drawing units (`in` <-> `mm`) and degrees on angle dimensions,
/// compose with `{value}` templates, warn when rounding moves nominal outside tolerance, and
/// refuse invalid inputs.
#[test]
fn tolerance_respects_drawing_units_angles_overrides_and_refusals() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 25.4, "width": 10, "height": 10, "body_name": "Box"}));
    let (mut s, view) = drawn_from_the_front(s);
    let view_id = ids::encode(view);

    // Inch drawing scales tolerance input from inches and stays physical when switched back to mm.
    run(&mut s, "drawing.set", json!({"units": "in"}));
    let inch_dim =
        run(&mut s, ADD, json!({"view": view_id, "kind": {"length": {"edge": [12.7, 0, 10]}}, "tolerance": {"plus": 0.01, "minus": 0.01}}));
    reads(&inch_dim, 25.4, "1.00 ±0.01");
    run(&mut s, "drawing.set", json!({"units": "mm"}));
    reads(&run(&mut s, INSPECT, json!({"dimension": inch_dim["dimension"]})), 25.4, "25.40 ±0.254");

    // Angle dimension takes degrees and prints degree marks on tolerances; fit code is refused.
    let top_edge = json!({"body": "Box", "index": edge_index(&s, [0.0, 0.0, 10.0], [25.4, 0.0, 10.0])});
    let left_edge = json!({"body": "Box", "index": edge_index(&s, [0.0, 0.0, 0.0], [0.0, 0.0, 10.0])});
    let ang = run(
        &mut s,
        ADD,
        json!({"view": view_id, "kind": {"angle": {"a": top_edge, "b": left_edge}}, "decimals": 0, "tolerance": {"plus": 0.5, "minus": 0.5}}),
    );
    reads(&ang, 90.0, "90° ±0.5°");
    let bad_angle_fit = s.execute(ADD, &json!({"view": view_id, "kind": {"angle": {"a": top_edge, "b": left_edge}}, "tolerance": {"fit": "H7"}}));
    assert!(bad_angle_fit.is_err());

    // Override template with `{value}` combines cleanly with tolerance.
    let wrapped = edit(&mut s, &inch_dim["dimension"], json!({"override_text": "W = {value}"}));
    assert_eq!(wrapped["changed"], json!(["override_text"]));
    reads(&run(&mut s, INSPECT, json!({"dimension": inch_dim["dimension"]})), 25.4, "W = 25.40 ±0.254");

    // Rounding nominal outside tolerance surfaces a warning in inspect.
    let rounded_out = run(
        &mut s,
        ADD,
        json!({"view": view_id, "kind": {"length": {"edge": [12.7, 0, 0]}}, "decimals": 0, "tolerance": {"plus": 0.1, "minus": 0.1}}),
    );
    assert!(
        rounded_out["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|t| t.contains("outside its tolerance"))),
        "{rounded_out}"
    );

    // Invalid tolerances are refused.
    for bad in [
        json!({"plus": 0.1, "minus": -0.1}),
        json!({"plus": 0.0, "minus": 0.0}),
        json!({"upper": 19.9, "lower": 20.1}),
        json!({"fit": "H99"}),
        json!({"fit": "I7"}),
    ] {
        let err = refused(&mut s, json!({"view": view_id, "kind": {"length": {"edge": [12.7, 0, 10]}}, "tolerance": bad}));
        assert!(!err.is_empty());
    }
}

/// A new drawing with a comma profile writes a dimension's tolerance and both its limits with a comma, and one
/// that prints as it was saved with the point it had. Setting the profile again gives it the comma too.
#[test]
fn a_drawings_decimal_mark_reaches_tolerances_and_limits() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 62.5, "width": 30, "height": 10, "body_name": "Plate"}));
    let (mut s, view) = drawn_from_the_front(s);
    let v = ids::encode(view);
    let mut add_with =
        |tolerance: Value| run(&mut s, ADD, json!({"view": v, "kind": {"overall": {"body": "Plate"}}, "tolerance": tolerance}))["dimension"].clone();
    let dimensions = [
        add_with(json!({"plus": 0.05, "minus": 0.05})),
        add_with(json!({"plus": 0.1, "minus": 0.05})),
        add_with(json!({"upper": 62.6, "lower": 62.45})),
    ];
    let said = |s: &mut Session| dimensions.each_ref().map(|id| run(s, INSPECT, json!({"dimension": id}))["text"].as_str().unwrap().to_string());
    assert_eq!(said(&mut s), ["62.50 ±0.05", "62.50 +0.10/−0.05", "62.60/62.45"]);
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    let comma = ["62,50 ±0,05", "62,50 +0,10/−0,05", "62,60/62,45"];
    assert_eq!(said(&mut s), comma);
    s.edit_drawing("test", |d| {
        d.prints_as_saved = true;
        Ok(())
    })
    .unwrap();
    assert_eq!(said(&mut s), ["62,50 ±0.05", "62,50 +0.10/−0.05", "62.60/62.45"], "as it was saved");
    run(&mut s, "drawing.set", json!({"profile": "iso_129_1"}));
    assert_eq!(said(&mut s), comma);
    run(&mut s, "drawing.set", json!({"show_units": true}));
    assert_eq!(said(&mut s), comma.map(|text| format!("{text} mm")), "with the unit after it");
}

/// First cylindrical face index of `body` in `s`, for picking cylinder axes cleanly in tests.
fn cylinder_face_index(s: &Session, body: &str) -> usize {
    let state = s.model.state();
    let b = state.bodies.iter().find(|b| b.name == body).unwrap();
    (0..b.body.face_count())
        .find(|&f| matches!(solidcraft_kernel::face_surface(&b.body, f), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })))
        .unwrap()
}

/// Virtual sharp / axis-to-axis dimensioning across separate components of a 57.3° piping elbow:
/// aligned, horizontal, vertical, and true-length dimensions, dry-run, centre line, note anchor,
/// SVG/DXF export, save/reopen, feature coverage, and hidden-occurrence refusal & warning.
#[test]
fn a_piping_elbow_dimensions_axis_to_axis_across_occurrences_at_arbitrary_angle() {
    let mut s = Session::default();
    let angle_deg: f64 = 57.3;
    let angle = angle_deg.to_radians();
    let leg_len = 100.0;
    let p2_x = leg_len * angle.det_cos();
    let p2_z = leg_len * angle.det_sin();

    // Pipe 1 (horizontal along -X, leaving a 20 mm elbow gap before P1 = (0, 0, 0)).
    let occ1 = run(&mut s, "component.create", json!({"name": "Pipe1"}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 50, "base": [-70, 0, 0], "axis": "X", "body_name": "Pipe1"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Pipe 2 (tilted at 57.3° in XZ plane, axis passing through P1 = (0, 0, 0) and P2 = (p2_x, 0, p2_z),
    // stopping 20 mm shy of each elbow intersection).
    let occ2 = run(&mut s, "component.create", json!({"name": "Pipe2"}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 60, "base": [20, 0, 0], "axis": "X", "body_name": "Pipe2"}));
    run(&mut s, "solid.move", json!({"bodies": ["Pipe2"], "axis": [0, 1, 0], "angle": -angle_deg}));
    run(&mut s, "component.activate", json!({"component": 0}));

    // Pipe 3 (vertical along +Z through P2, starting 20 mm above P2).
    let occ3 = run(&mut s, "component.create", json!({"name": "Pipe3"}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 50, "base": [p2_x, 0, p2_z + 20.0], "axis": "Z", "body_name": "Pipe3"}));
    run(&mut s, "component.activate", json!({"component": 0}));

    let f1 = cylinder_face_index(&s, "Pipe1");
    let f2 = cylinder_face_index(&s, "Pipe2");
    let f3 = cylinder_face_index(&s, "Pipe3");

    let (mut s, view) = drawn_from_the_front(s);
    let drawing = s.drawing("test").unwrap().id;
    let view_id = ids::encode(view);

    let p1 = json!({
        "intersection": {
            "a": {"axis": {"body": "Pipe1", "index": f1, "path": [occ1]}},
            "b": {"axis": {"body": "Pipe2", "index": f2, "path": [occ2]}}
        }
    });
    let p2 = json!({
        "intersection": {
            "a": {"axis": {"body": "Pipe2", "index": f2, "path": [occ2]}},
            "b": {"axis": {"body": "Pipe3", "index": f3, "path": [occ3]}}
        }
    });

    // Dry run answers the exact aligned distance without mutating the drawing.
    let dry = run(&mut s, ADD, json!({"view": view_id, "kind": {"linear": {"a": p1, "b": p2}}, "dry_run": true}));
    assert_eq!(dry["dry_run"], json!(true));
    reads(&dry, leg_len, "100.00");
    assert_eq!(s.drawing("test").unwrap().dimensions.len(), 0);

    // Aligned, horizontal, vertical, and true-length dimensions across the tilted pipe.
    let aligned = run(&mut s, ADD, json!({"view": view_id, "kind": {"linear": {"a": p1, "b": p2}}}));
    reads(&aligned, leg_len, "100.00");
    assert_eq!(aligned["exact"], json!(true));
    assert_eq!(aligned["foreshortened"], json!(false));
    assert!(aligned["layout"].is_object(), "{aligned}");

    let horiz = run(&mut s, ADD, json!({"view": view_id, "kind": {"linear": {"a": p1, "b": p2, "direction": "horizontal"}}}));
    reads(&horiz, p2_x, &format!("{p2_x:.2}"));

    let vert = run(&mut s, ADD, json!({"view": view_id, "kind": {"linear": {"a": p1, "b": p2, "direction": "vertical"}}}));
    reads(&vert, p2_z, &format!("{p2_z:.2}"));

    let true_len = run(&mut s, ADD, json!({"view": view_id, "kind": {"linear": {"a": p1, "b": p2, "reading": "true"}}}));
    reads(&true_len, leg_len, "100.00");

    // Centre line between the two axis intersections.
    let cl = run(&mut s, "drawing.center_line.add", json!({"view": view_id, "a": p1, "b": p2, "overshoot_mm": 3.0}));
    assert_eq!(cl["status"], json!("ok"));
    assert_eq!(cl["exact"], json!(true));

    // Note anchored directly to virtual sharp P2.
    let note =
        run(&mut s, "drawing.note.add", json!({"anchor": {"corner": {"view": view_id, "corner": p2}}, "at": [40.0, 40.0], "content": "57.3° ELBOW"}));
    assert_eq!(note["status"], json!("ok"));
    let tip = note["point"].as_array().unwrap();
    assert!((tip[0].as_f64().unwrap() - p2_x).abs() < 1e-6 && (tip[2].as_f64().unwrap() - p2_z).abs() < 1e-6, "{note}");

    // Export SVG & DXF and save/reopen preserve all intersection dimensions cleanly.
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    assert!(run(&mut s, "drawing.export", json!({"sheet": sheet, "format": "svg"}))["svg"].as_str().is_some());
    assert!(run(&mut s, "drawing.export", json!({"sheet": sheet, "format": "dxf"}))["dxf"].as_str().is_some());

    let mut opened = reopened(&mut s, drawing, "piping-virtual-sharp.solidcraft");
    reads(&run(&mut opened, INSPECT, json!({"dimension": aligned["dimension"]})), leg_len, "100.00");

    // Hiding Pipe3 triggers a drawn warning on inspect and refuses new dimensions referencing Pipe3.
    run(&mut s, "drawing.view.edit", json!({"view": view_id, "set": {"hide": [[occ3]]}}));
    let inspected = run(&mut s, INSPECT, json!({"dimension": aligned["dimension"]}));
    assert!(
        inspected["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|t| t.contains("doesn't draw this part now"))),
        "{inspected}"
    );
    let hidden_err = refused(&mut s, json!({"view": view_id, "kind": {"linear": {"a": p1, "b": p2}}}));
    assert!(hidden_err.contains("doesn't draw that part"), "{hidden_err}");
}

/// Filleted corner virtual sharp (edge ∩ edge), cylinder axis ∩ straight edge, chain/baseline/ordinate
/// sets with virtual sharps, parametric update, feature coverage, and lost/repair lifecycle.
#[test]
fn a_filleted_corner_virtual_sharp_recovers_original_size_updates_and_repairs() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 32, "base": [40, 20, -1], "axis": "Z", "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 6, "body": "Box"}));
    let (mut s, view) = drawn_from_the_front(s);
    let view_id = ids::encode(view);

    // Top-front edge (shortened from 80 to 74 by R6 fillet) and right-front vertical edge (shortened from 30 to 24).
    let top_edge = json!({"body": "Box", "index": edge_index(&s, [0.0, 0.0, 30.0], [74.0, 0.0, 30.0])});
    let right_edge = json!({"body": "Box", "index": edge_index(&s, [80.0, 0.0, 0.0], [80.0, 0.0, 24.0])});
    let bore_face = cylinder_face_index(&s, "Box");

    let virtual_top_right = json!({"intersection": {"a": {"edge": top_edge}, "b": {"edge": right_edge}}});
    let bore_on_top = json!({"intersection": {"a": {"axis": {"body": "Box", "index": bore_face}}, "b": {"edge": top_edge}}});

    // Edge ∩ edge virtual sharp recovers the exact 80 mm unfilleted box length (measured horizontally
    // from the back-bottom-left corner at x = 0 so slot `a` stays intact when we fillet the front-right edge below).
    let overall =
        run(&mut s, ADD, json!({"view": view_id, "kind": {"linear": {"a": [0, 40, 0], "b": virtual_top_right, "direction": "horizontal"}}}));
    reads(&overall, 80.0, "80.00");
    assert_eq!(overall["exact"], json!(true));

    // Axis ∩ edge virtual sharp places the vertical bore axis onto the top edge (40 mm from left corner).
    let to_bore = run(&mut s, ADD, json!({"view": view_id, "kind": {"linear": {"a": [0, 0, 30], "b": bore_on_top, "direction": "horizontal"}}}));
    reads(&to_bore, 40.0, "40.00");

    // Chain, baseline, and ordinate sets accept intersection points alongside regular corners.
    let chain = run(
        &mut s,
        ADD,
        json!({"view": view_id, "kind": {"chain": {"points": [[0, 0, 30], bore_on_top, virtual_top_right], "direction": "horizontal"}}}),
    );
    assert_eq!(chain["status"], json!("ok"));
    assert_eq!(chain["members"][0]["text"], json!("40.00"));
    assert_eq!(chain["members"][1]["text"], json!("40.00"));

    let baseline = run(
        &mut s,
        ADD,
        json!({"view": view_id, "kind": {"baseline": {"origin": [0, 0, 30], "targets": [bore_on_top, virtual_top_right], "direction": "horizontal"}}}),
    );
    assert_eq!(baseline["status"], json!("ok"));
    assert_eq!(baseline["members"][1]["text"], json!("80.00"));

    let ordinate = run(
        &mut s,
        ADD,
        json!({"view": view_id, "kind": {"ordinate": {"origin": [0, 0, 30], "targets": [virtual_top_right], "direction": "horizontal"}}}),
    );
    assert_eq!(ordinate["status"], json!("ok"));
    assert_eq!(ordinate["members"][0]["text"], json!("80.00"));

    // Coverage reports both the Box and Cylinder (hole) features as covered.
    let checked = run(&mut s, "drawing.check", json!({}));
    let coverage = checked["coverage"].as_array().unwrap();
    assert!(coverage.iter().any(|c| c["name"] == "Box1" && c["state"] == "covered"), "{checked}");
    assert!(coverage.iter().any(|c| c["name"] == "Cylinder1" && c["state"] == "covered"), "{checked}");

    // Parametric edit: changing Box length from 80 mm to 100 mm updates the virtual sharp dimension.
    let list = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let length_param = list["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(80.0)).unwrap()["name"].clone();
    run(&mut s, "parameters.change", json!({"name": length_param, "expression": "100 mm"}));
    reads(&run(&mut s, INSPECT, json!({"dimension": overall["dimension"]})), 100.0, "100.00");

    // Suppressing the hole feature marks the axis ∩ edge dimension as suppressed, then ok again.
    run(&mut s, "timeline.suppress", json!({"feature": "Cylinder1", "suppressed": true}));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": to_bore["dimension"]}))["status"], json!("suppressed"));
    run(&mut s, "timeline.suppress", json!({"feature": "Cylinder1", "suppressed": false}));
    reads(&run(&mut s, INSPECT, json!({"dimension": to_bore["dimension"]})), 40.0, "40.00");

    // Filleting the right-front vertical edge breaks `overall`'s virtual sharp (lost with candidates),
    // and `drawing.dimension.repair` repairs slot `b` to another intersection.
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 12]], "radius": 3, "body": "Box"}));
    let lost = run(&mut s, INSPECT, json!({"dimension": overall["dimension"]}));
    assert_eq!(lost["status"], json!("lost"), "{lost}");
    assert!(!lost["candidates"].as_array().unwrap().is_empty(), "{lost}");

    // Repair refuses a pick carrying `path` on an inner line (repair keeps existing paths).
    let top_back = json!([20.0, 40.0, 30.0]);
    let back_right = json!([100.0, 40.0, 12.0]);
    let top_with_path = json!({"point": [20.0, 40.0, 30.0], "path": []});
    let repair_path_err = s
        .execute(
            REPAIR,
            &json!({
                "dimension": overall["dimension"],
                "slot": "b",
                "pick": {"corner": {"intersection": {"a": {"edge": top_with_path}, "b": {"edge": back_right}}}}
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(repair_path_err.contains("no `path`"), "{repair_path_err}");

    // Repair slot `b` to intersect the back-top edge and back-right vertical edge (exact 3D virtual sharp at x = 100, y = 40, z = 30).
    let repaired = run(
        &mut s,
        REPAIR,
        json!({
            "dimension": overall["dimension"],
            "slot": "b",
            "pick": {"corner": {"intersection": {"a": {"edge": top_back}, "b": {"edge": back_right}}}}
        }),
    );
    reads(&repaired, 100.0, "100.00");
}

/// Skew lines project onto the view plane (foreshortened, refusing `reading: "true"` and views
/// where a line is seen end-on); parallel lines, non-axial faces, and hostile inputs are refused.
#[test]
fn skew_parallel_and_hostile_intersection_picks_behave_strictly() {
    let mut s = Session::default();
    // Pipe A along X at y = 0, z = 10; Pipe B along Z at x = 60, y = 25 (skew by 25 mm in Y).
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 40, "base": [0, 0, 10], "axis": "X", "body_name": "PipeA"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 40, "base": [60, 25, 0], "axis": "Z", "body_name": "PipeB"}));
    // Pipe C parallel to Pipe A (along X at y = 0, z = 40).
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 40, "base": [0, 0, 40], "axis": "X", "body_name": "PipeC"}));
    // A box for flat-face refusal and a regular corner reference.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-20, 0, 10], "body_name": "RefBox"}));

    let fa = cylinder_face_index(&s, "PipeA");
    let fb = cylinder_face_index(&s, "PipeB");
    let fc = cylinder_face_index(&s, "PipeC");

    let (mut s, front) = drawn_from_the_front(s);
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = ids::decode(
        run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [280, 150]}))["view"].as_str().unwrap(),
    )
    .unwrap();
    let front_id = ids::encode(front);
    let top_id = ids::encode(top);

    let skew = json!({"intersection": {"a": {"axis": {"body": "PipeA", "index": fa}}, "b": {"axis": {"body": "PipeB", "index": fb}}}});
    let parallel = json!({"intersection": {"a": {"axis": {"body": "PipeA", "index": fa}}, "b": {"axis": {"body": "PipeC", "index": fc}}}});

    // Front view (XZ): skew axes cross in projection at (60, _, 10); horizontal distance from (-20, 0, 10) is 80 mm.
    let proj = run(&mut s, ADD, json!({"view": front_id, "kind": {"linear": {"a": [-20, 0, 10], "b": skew, "direction": "horizontal"}}}));
    reads(&proj, 80.0, "80.00");
    assert_eq!(proj["foreshortened"], json!(true));

    // True reading on a skew intersection is refused.
    let true_err = refused(&mut s, json!({"view": front_id, "kind": {"linear": {"a": [-20, 0, 10], "b": skew, "reading": "true"}}}));
    assert!(true_err.contains("skew"), "{true_err}");

    // Top view (XY): Pipe B is seen end-on, so the skew intersection is refused.
    let end_on_err = refused(&mut s, json!({"view": top_id, "kind": {"linear": {"a": [-20, 0, 10], "b": skew}}}));
    assert!(end_on_err.contains("end-on"), "{end_on_err}");

    // Parallel lines are refused.
    let par_err = refused(&mut s, json!({"view": front_id, "kind": {"linear": {"a": [-20, 0, 10], "b": parallel}}}));
    assert!(par_err.contains("parallel"), "{par_err}");

    // Same line twice is refused.
    let same = json!({"intersection": {"a": {"axis": {"body": "PipeA", "index": fa}}, "b": {"axis": {"body": "PipeA", "index": fa}}}});
    let same_err = refused(&mut s, json!({"view": front_id, "kind": {"linear": {"a": [-20, 0, 10], "b": same}}}));
    assert!(same_err.contains("distinct"), "{same_err}");

    // Flat face passed to `axis` is refused.
    let flat_face = json!({"intersection": {"a": {"axis": {"body": "RefBox", "index": 0}}, "b": {"axis": {"body": "PipeB", "index": fb}}}});
    let flat_err = refused(&mut s, json!({"view": front_id, "kind": {"linear": {"a": [-20, 0, 10], "b": flat_face}}}));
    assert!(flat_err.contains("cylinder or cone"), "{flat_err}");

    // Hostile schema inputs: outer `path` combined with inner `path`, unknown keys, missing `b`.
    let both_paths = json!({
        "intersection": {
            "a": {"axis": {"body": "PipeA", "index": fa, "path": [1]}},
            "b": {"axis": {"body": "PipeB", "index": fb}}
        },
        "path": [1]
    });
    let both_err = refused(&mut s, json!({"view": front_id, "kind": {"linear": {"a": [-20, 0, 10], "b": both_paths}}}));
    assert!(both_err.contains("not both"), "{both_err}");

    let missing_b = json!({"intersection": {"a": {"axis": {"body": "PipeA", "index": fa}}}});
    assert!(!refused(&mut s, json!({"view": front_id, "kind": {"linear": {"a": [-20, 0, 10], "b": missing_b}}})).is_empty());

    // Note anchored to skew intersection on Top view (where Pipe B is end-on) is refused.
    let note_err = s
        .execute("drawing.note.add", &json!({"anchor": {"corner": {"view": top_id, "corner": skew}}, "at": [10.0, 10.0], "content": "BAD"}))
        .unwrap_err()
        .to_string();
    assert!(note_err.contains("end-on"), "{note_err}");
}

/// Dimension `id`'s snaps (`drawing.dimension.snaps`), checked against its schema.
fn snaps_of(s: &mut Session, id: &Value) -> Value {
    let reply = s.execute(SNAPS, &json!({"dimension": id})).unwrap_or_else(|e| panic!("{SNAPS}: {e}"));
    let schema = output_schema_for::<SnapsResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// The sheet point of `snaps`' across snap of `kind` (and `steps` or `[num, den]`), with its text in
/// the middle: where its text's centre goes for its line to stand there.
fn snap_point(snaps: &Value, kind: &str, detail: Option<Value>) -> Vec2 {
    let unit = xy(&snaps["unit"]);
    let find = |list: &str, kind: &str, detail: Option<&Value>| {
        let all = snaps[list].as_array().unwrap();
        let hit = all.iter().find(|s| s["kind"] == kind && detail.is_none_or(|d| s["steps"] == *d || s["fraction"] == *d));
        hit.unwrap_or_else(|| panic!("no {list} snap {kind} {detail:?}: {snaps}"))["at_mm"].as_f64().unwrap()
    };
    let (across, along) = (find("across", kind, detail.as_ref()), find("along", "centre", None));
    unit * along + unit.perp() * across
}

/// The offset a dimension's text dragged to `p` gives it.
fn offset_dragged_to(s: &mut Session, id: &Value, p: Vec2) -> f64 {
    edit(s, id, json!({"text_to_mm": [p.x, p.y]}));
    let read = run(s, INSPECT, json!({"dimension": id}));
    read["record"]["offset_mm"].as_f64().unwrap()
}

/// The box's top front edge, measured across the front view, `offset` above it.
fn top_edge(s: &mut Session, view: u64, offset: f64) -> Value {
    let kind = json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 30], "direction": "horizontal"}});
    run(s, ADD, json!({"view": ids::encode(view), "kind": kind, "offset_mm": offset}))["dimension"].clone()
}

/// A dimension alone on its sheet snaps to the part offset from what it measures, and its text to
/// the middle between its extension lines; its text taken there gives the part offset back.
#[test]
fn a_dimension_alone_snaps_to_the_part_offset_and_its_middle() {
    let (mut s, view) = front_view();
    let id = top_edge(&mut s, view, 23.0);
    let snaps = snaps_of(&mut s, &id);
    let kinds: Vec<&str> = snaps["across"].as_array().unwrap().iter().filter_map(|s| s["kind"].as_str()).collect();
    assert_eq!(kinds, ["part_offset"], "{snaps}");
    let p = snap_point(&snaps, "part_offset", None);
    assert!((offset_dragged_to(&mut s, &id, p) - 10.0).abs() < 1e-9);
    // The middle along is the middle of the edge: the view's centre on the sheet.
    let along = snaps["along"][0]["at_mm"].as_f64().unwrap();
    assert!((along.abs() - 200.0).abs() < 1e-9, "{snaps}");
    // Its text's centre is where the drag starts from: centred, so on the middle; its line is one piece.
    let unit = xy(&snaps["unit"]);
    assert!((xy(&snaps["text_mm"]).dot(unit) - along).abs() < 1e-9, "{snaps}");
    assert_eq!(snaps["lines_mm"].as_array().map(Vec::len), Some(1), "{snaps}");
    assert_eq!(snaps["extensions_mm"].as_array().map(Vec::len), Some(2), "{snaps}");
}

/// In a drawing with a dimension spacing of its own, the part offset is that spacing, where a new
/// dimension is placed: a dimension dragged there stands that far from the part, and one still being
/// placed is offered the same place. Set back to the default it is 10 mm again (#35993).
#[test]
fn a_dragged_dimension_snaps_to_the_drawings_own_spacing() {
    let (mut s, view) = front_view();
    let id = top_edge(&mut s, view, 23.0);
    let kind = json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 30], "direction": "horizontal"}});
    let params = json!({"view": ids::encode(view), "kind": kind, "offset_mm": 30});
    for spacing in [14.0, 10.0] {
        s.execute(SPACING, &json!({"offset_mm": spacing})).unwrap();
        let snaps = snaps_of(&mut s, &id);
        let at = snap_point(&snaps, "part_offset", None);
        let placing = preview_snaps(&s, &params).unwrap();
        assert!((snap_point(&placing, "part_offset", None) - at).len() < 1e-9, "{spacing}: {placing}");
        let offset = offset_dragged_to(&mut s, &id, at);
        assert!((offset - spacing).abs() < 1e-9, "{spacing}: snapped {offset}: {snaps}");
    }
}

/// A drag the sheet shows where it goes hasn't moved its dimension: asked with the way so far
/// (`by_mm`), its snaps are those it has once moved that far, across the part as well, and asking
/// moves nothing.
#[test]
fn a_dimension_asked_with_its_way_so_far_snaps_where_the_move_puts_it() {
    let (mut s, view) = front_view();
    let id = top_edge(&mut s, view, 23.0);
    // Far enough down to take its line under the part, and a short way along. Both place it with
    // the same arithmetic, so the answers are the same to the bit.
    for way in [[0.0, -60.0], [7.5, 2.0]] {
        let (undo, before) = (s.undo.len(), s.drawing(SNAPS).unwrap().clone());
        let asked = s.execute(SNAPS, &json!({"dimension": id, "by_mm": way})).unwrap();
        assert_eq!(s.undo.len(), undo, "asking takes no undo step");
        assert!(s.drawing(SNAPS).unwrap() == &before, "asking moves nothing");
        run(&mut s, "drawing.object.move", json!({"objects": [id], "by_mm": way}));
        assert_eq!(asked, snaps_of(&mut s, &id), "by {way:?}");
        run(&mut s, "edit.undo", json!({}));
    }
    let still = s.execute(SNAPS, &json!({"dimension": id, "by_mm": [0, 0]})).unwrap();
    assert_eq!(still, snaps_of(&mut s, &id), "[0, 0] is where it is");
}

/// A way past what a move takes is refused when snaps are asked for it, in the words the move
/// refuses it in: snaps never answer for a move that can't be made. Nothing moves either way.
#[test]
fn a_snaps_ask_past_the_moves_limit_is_refused_as_the_move_is() {
    let (mut s, view) = front_view();
    let id = top_edge(&mut s, view, 23.0);
    let before = s.drawing(SNAPS).unwrap().clone();
    for way in [[100_001.0, 0.0], [0.0, -2.0e5], [1.0e300, 1.0e300]] {
        let asked = s.execute(SNAPS, &json!({"dimension": id, "by_mm": way}));
        let moved = s.execute("drawing.object.move", &json!({"objects": [id], "by_mm": way}));
        let (Err(asked), Err(moved)) = (asked, moved) else { panic!("by {way:?}: both are refused") };
        let (asked, moved) = (asked.to_string(), moved.to_string());
        assert!(asked.contains("`by_mm` is a finite way on paper"), "by {way:?}: {asked}");
        assert_eq!(asked.replace(SNAPS, "drawing.object.move"), moved, "by {way:?}: in the same words");
    }
    assert!(s.drawing(SNAPS).unwrap() == &before, "nothing moved");
}

/// A dimension being placed snaps where it will once placed, beside the same neighbours; asking
/// adds nothing and takes no undo step.
#[test]
fn a_dimension_being_placed_snaps_as_the_placed_one_will() {
    let (mut s, view) = front_view();
    top_edge(&mut s, view, 30.0);
    let kind = json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 30], "direction": "horizontal"}});
    let params = json!({"view": ids::encode(view), "kind": kind, "offset_mm": 23});
    let (count, steps) = (s.drawing(ADD).unwrap().dimensions.len(), s.undo.len());
    let mut placing = preview_snaps(&s, &params).unwrap();
    assert_eq!((s.drawing(ADD).unwrap().dimensions.len(), s.undo.len()), (count, steps), "nothing added");
    let id = run(&mut s, ADD, params)["dimension"].clone();
    let mut placed = snaps_of(&mut s, &id);
    assert!(placed["across"].as_array().is_some_and(|a| a.len() > 1), "{placed}");
    for reply in [&mut placing, &mut placed] {
        reply.as_object_mut().unwrap().remove("dimension");
    }
    assert_eq!(placing, placed);
}

/// Beside two parallel dimensions, a dimension snaps a spacing short of the nearer one and to the
/// middle of the gap between them; a vertical one on the sheet and a chain's members give nothing.
#[test]
fn a_dimension_snaps_to_spacings_and_fractions_of_its_parallel_neighbours() {
    let (mut s, view) = front_view();
    let id = top_edge(&mut s, view, 23.0);
    top_edge(&mut s, view, 30.0);
    top_edge(&mut s, view, 50.0);
    run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"linear": {"a": [0, 0, 0], "b": [0, 0, 30], "direction": "vertical"}}}));
    let snaps = snaps_of(&mut s, &id);
    let spaced = snap_point(&snaps, "spacing", Some(json!(1)));
    let between = snap_point(&snaps, "fraction", Some(json!([1, 2])));
    let third = snap_point(&snaps, "fraction", Some(json!([1, 3])));
    assert!((offset_dragged_to(&mut s, &id, spaced) - 23.0).abs() < 1e-9, "30 less 7: {snaps}");
    assert!((offset_dragged_to(&mut s, &id, between) - 40.0).abs() < 1e-9, "half of 30 to 50: {snaps}");
    assert!((offset_dragged_to(&mut s, &id, third) - (30.0 + 20.0 / 3.0)).abs() < 1e-9, "{snaps}");
    // Only the horizontal ones are its neighbours: two of them give at most six spacings each.
    let spacings = snaps["across"].as_array().unwrap().iter().filter(|s| s["kind"] == "spacing").count();
    assert!(spacings <= 12, "{snaps}");
}

/// A dimension's spacing beside a parallel one follows its text height, as a set's line spacing
/// does: at a 7 mm text it snaps 14 mm short of its neighbour, twice the 3.5 mm text's 7 mm.
#[test]
fn a_dimensions_snap_spacing_follows_its_text_height() {
    let (mut s, view) = front_view();
    let id = top_edge(&mut s, view, 23.0);
    top_edge(&mut s, view, 30.0);
    edit(&mut s, &id, json!({"text_height": 7.0}));
    let snaps = snaps_of(&mut s, &id);
    let spaced = snap_point(&snaps, "spacing", Some(json!(1)));
    assert!((offset_dragged_to(&mut s, &id, spaced) - 16.0).abs() < 1e-9, "30 less 14: {snaps}");
}

/// Only dimensions on its own sheet are its neighbours, and in a turned view they still count: a
/// view turned a quarter turn snaps the same spacing along the sheet's other axis.
#[test]
fn its_neighbours_are_on_its_sheet_and_turn_with_its_view() {
    let (mut s, view) = front_view();
    let id = top_edge(&mut s, view, 23.0);
    top_edge(&mut s, view, 30.0);
    let other = run(&mut s, "drawing.sheet.add", json!({"name": "Other"}))["sheet"].clone();
    let there = run(&mut s, "drawing.view.base", json!({"sheet": other, "view": "front", "scale": "1:1", "position_mm": [200, 150]}))["view"].clone();
    let kind = json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 30], "direction": "horizontal"}});
    run(&mut s, ADD, json!({"view": there, "kind": kind, "offset_mm": 16.0}));
    // One neighbour on its sheet: spacings, but no gap to divide.
    let snaps = snaps_of(&mut s, &id);
    assert!(snaps["across"].as_array().unwrap().iter().all(|s| s["kind"] != "fraction"), "another sheet leaked in: {snaps}");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"rotation": 90.0}}));
    let turned = snaps_of(&mut s, &id);
    let unit = xy(&turned["unit"]);
    assert!(unit.x.abs() < 1e-9 && (unit.y.abs() - 1.0).abs() < 1e-9, "{turned}");
    let spaced = snap_point(&turned, "spacing", Some(json!(1)));
    assert!((offset_dragged_to(&mut s, &id, spaced) - 23.0).abs() < 1e-9, "30 less 7, turned: {turned}");
}

/// A dimension whose text isn't dragged (a chain's members) has no snaps, and an id that isn't a
/// dimension, or a request that isn't one, is refused in words.
#[test]
fn a_chain_has_no_snaps_and_a_bad_request_is_refused() {
    let (mut s, view) = front_view();
    let chain = add(&mut s, view, json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}))["dimension"].clone();
    let snaps = snaps_of(&mut s, &chain);
    assert_eq!((snaps["across"].as_array().map(Vec::len), snaps["along"].as_array().map(Vec::len)), (Some(0), Some(0)), "{snaps}");
    for bad in [
        json!({}),
        json!({"dimension": "nope"}),
        json!({"dimension": ids::encode(987_654)}),
        json!({"dimension": chain, "extra": 1}),
        json!({"dimension": chain, "by_mm": [1]}),
        json!({"dimension": chain, "by_mm": "far"}),
    ] {
        let refused = s.execute(SNAPS, &bad).err().map(|e| e.to_string());
        assert!(refused.as_deref().is_some_and(|why| why.contains(SNAPS)), "{bad}: {refused:?}");
    }
}

/// An angle's text isn't dragged along a line: it asks for snaps and is given none (a radial or
/// an ordinate one is left as it was in the same way).
#[test]
fn an_angle_has_no_snaps() {
    let (mut s, view) = front_view();
    let angle = add(&mut s, view, json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}))["dimension"].clone();
    let snaps = snaps_of(&mut s, &angle);
    assert_eq!((snaps["across"].as_array().map(Vec::len), snaps["along"].as_array().map(Vec::len)), (Some(0), Some(0)), "{snaps}");
}

/// On a flat pattern view, at 1:1 and 1:2, the part offset a dragged dimension snaps to is where
/// placing it puts it ([`a_flat_dimension_goes_outside_the_flat`]): 10 mm on paper past the flat's
/// outline, on the side placing chose.
#[test]
fn on_a_flat_pattern_the_part_offset_snap_is_where_placing_puts_it() {
    for (scale, factor) in [("1:1", 1.0), ("1:2", 0.5)] {
        let (mut s, view, _) = flat_plate(scale, 0);
        let o = flat_oracle(&mut s);
        let blank = add_flat(&mut s, view, json!({"flat_distance": {"a": {"edge": [50, o.low]}, "b": {"edge": [50, o.high]}}}));
        let placed = blank["record"]["offset_mm"].as_f64().unwrap_or_else(|| panic!("{blank}"));
        let id = blank["dimension"].clone();
        let snaps = snaps_of(&mut s, &id);
        let snapped = offset_dragged_to(&mut s, &id, snap_point(&snaps, "part_offset", None));
        assert!((snapped - placed).abs() < 1e-6, "{scale}: snapped {snapped}, placed {placed}: {snaps}");
        assert!((snapped.abs() - (50.0 * factor + 10.0)).abs() < 1e-6, "{scale}: {snapped}");
    }
}

#[test]
fn repair_refuses_missing_occurrence_without_changing_the_sheet() {
    for deferred in [false, true] {
        let (mut s, named) = crate::tests::w23_assembly_sheet();
        let first = named["first_holder"];
        let second = named["second_holder"];
        let block = named["block"];
        let exec = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        exec(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
        let created = exec(&mut s, "drawing.create", json!({}));
        assert_eq!(created["sheets"][0]["size_mm"], json!([594.0, 420.0]));
        let open = s.open_drawing;
        assert!(open.is_some());
        let sheet = crate::tests::sheet_of(&s);
        let top =
            exec(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
        let list = crate::tests::id_of(&w23_add_parts_list(&mut s, json!(sheet)));
        let balloons = [(first, [50.0, 10.0, 40.0], [0.0, 60.0]), (second, [50.0, 50.0, 40.0], [40.0, 60.0])].map(|(holder, point, at)| {
            let reply = exec(
                &mut s,
                "drawing.balloon.add",
                json!({"view": top, "edge": {"point": point, "path": [holder, block]}, "at": at, "parts_list": ids::encode(list)}),
            );
            assert_eq!((&reply["status"], &reply["occurrence"]), (&json!("ok"), &json!([holder, block])), "{reply}");
            reply["balloon"].as_str().unwrap().to_owned()
        });
        assert_ne!(balloons[0], balloons[1]);
        let dims = [(first, [50.0, 10.0, 40.0]), (second, [50.0, 50.0, 40.0])].map(|(holder, point)| {
            let reply =
                exec(&mut s, "drawing.dimension.add", json!({"view": top, "kind": {"length": {"edge": {"point": point, "path": [holder, block]}}}}));
            assert_eq!(reply["status"], "ok", "{reply}");
            reply
        });
        assert_ne!(dims[0]["dimension"], dims[1]["dimension"]);
        let check_dims = |s: &mut Session, lost: bool| {
            for (i, dim) in dims.iter().enumerate() {
                let read = exec(s, "drawing.dimension.inspect", json!({"dimension": dim["dimension"]}));
                assert_eq!(read["status"], if lost && i == 1 { "lost" } else { "ok" }, "{read}");
                assert_eq!(read["record"], dim["record"]);
                if !lost || i == 0 {
                    assert_eq!(read["value"], dim["value"]);
                }
            }
        };
        let counts = |holders: &str| [["1", "BP-100", "1"], ["2", "HL-300", holders], ["3", "SC-M6", "4"]].map(|row| row.map(String::from).to_vec());
        let inspect = |s: &mut Session, balloon: &str| exec(s, "drawing.balloon.inspect", json!({"balloon": balloon}));
        let check_sheet = |s: &mut Session, holders: &str, lost: bool| {
            assert_eq!(s.open_drawing, open);
            w23_assert_table_on_paper(s, list, &["item", "part_number", "quantity"], &counts(holders));
            let scene = exec(s, "drawing.scene", json!({"sheet": sheet}));
            for (i, balloon) in balloons.iter().enumerate() {
                let removed = lost && i == 1;
                let info = inspect(s, balloon);
                let word = scene["balloons"].as_array().unwrap().iter().find(|b| b["balloon"] == json!(balloon)).unwrap();
                let id = ids::decode(balloon).unwrap();
                let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|g| g["object"] == json!(id)).unwrap();
                assert_eq!(info["occurrence"], json!([if i == 0 { first } else { second }, block]));
                assert_eq!(info["status"], if removed { "lost" } else { "ok" });
                assert_eq!(info["row_status"], if removed { "not_found" } else { "ok" });
                assert_eq!((&word["status"], &word["row_status"], &word["drawn"]), (&info["status"], &info["row_status"], &json!(true)));
                assert_eq!(group["kind"], "balloon");
                let items = group["items"].as_array().unwrap();
                let text = items.iter().filter(|item| item["kind"] == "text").collect::<Vec<_>>();
                let fills = items.iter().filter(|item| item["kind"] == "fill").count();
                if removed {
                    assert!(text.is_empty() && fills == 0, "{group}");
                    assert!(items.iter().any(|item| item["kind"] == "stroke" && item["closed"] == true), "{group}");
                } else {
                    assert_eq!((&info["item"], &word["item"]), (&json!("2"), &json!("2")));
                    assert_eq!(info["parts_list"], json!(ids::encode(list)));
                    assert_eq!(text.len(), 1);
                    assert_eq!(text[0]["text"], "2");
                    assert_eq!(fills, 1);
                }
            }
            assert_eq!(s.drawing("test").unwrap().balloons.len(), 2);
        };
        exec(&mut s, "drawing.set", json!({"updates": if deferred {"deferred"} else {"automatic"}}));
        exec(&mut s, "drawing.update", json!({}));
        check_sheet(&mut s, "2", false);
        check_dims(&mut s, false);
        let before = inspect(&mut s, &balloons[1])["record"].clone();
        exec(&mut s, "selection.delete", json!({"occurrences": [second]}));
        assert_eq!(s.open_drawing, open, "the model edit must not close the sheet");
        let status = exec(&mut s, "drawing.status", json!({}));
        assert!(status["waiting"].as_u64().unwrap() > 0, "{status}");
        if deferred {
            let held = exec(&mut s, "drawing.scene", json!({"sheet": sheet}));
            assert!(held["out_of_date"].as_array().unwrap().contains(&top), "{held}");
            exec(&mut s, "drawing.update", json!({}));
        }
        check_sheet(&mut s, "1", true);
        check_dims(&mut s, true);
        let saved = s.drawing("test").unwrap().to_json().unwrap();
        let undo_steps = s.undo.len();
        for dim in &dims {
            let p = json!({"dimension": dim["dimension"], "slot": "edge", "pick": {"edge": [50.0, 10.0, 40.0]}});
            assert!(s.execute("drawing.dimension.repair", &p).is_err(), "repair must not silently retarget an occurrence");
            assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), saved);
            assert_eq!(s.undo.len(), undo_steps);
        }
        check_sheet(&mut s, "1", true);
        check_dims(&mut s, true);
        assert_eq!(inspect(&mut s, &balloons[1])["record"], before, "the lost balloon keeps its original reference");
    }
}

#[test]
fn repair_retargets_an_edge_inside_the_surviving_occurrence() {
    let (mut s, _) = crate::tests::w23_assembly_sheet();
    let exec = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let occurrence = exec(&mut s, "component.create", json!({"name": "RepairCoupon"}))["occurrence"].clone();
    exec(
        &mut s,
        "solid.box",
        json!({"length": 80, "width": 40, "height": 30, "corner": [300, 0, 0], "body_name": "RepairCoupon", "operation": "new"}),
    );
    exec(&mut s, "component.activate", json!({"component": "root"}));
    exec(&mut s, "drawing.create", json!({}));
    let sheet = crate::tests::sheet_of(&s);
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let view = exec(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let added = exec(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"length": {"edge": {"point": [340, 0, 30], "path": [occurrence]}}}, "offset_mm": -12.5}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    assert_eq!(added["value"], json!(80.0));
    exec(&mut s, "drawing.close", json!({}));
    exec(&mut s, "component.activate", json!({"component": "RepairCoupon"}));
    exec(&mut s, "solid.fillet", json!({"body": "RepairCoupon", "radius": 5, "edges": [[340, 0, 30]]}));
    exec(&mut s, "component.activate", json!({"component": "root"}));
    exec(&mut s, "drawing.open", json!({"drawing": drawing}));
    let id = added["dimension"].clone();
    let lost = exec(&mut s, "drawing.dimension.inspect", json!({"dimension": id}));
    assert_eq!(lost["status"], "lost", "{lost}");
    let steps = s.undo.len();
    let repaired = exec(&mut s, "drawing.dimension.repair", json!({"dimension": id, "slot": "edge", "pick": {"edge": [340, 0, 25]}}));
    assert_eq!(repaired["status"], "ok", "{repaired}");
    assert_eq!(repaired["value"], json!(80.0));
    assert_eq!(repaired["dimension"], id);
    assert_eq!(repaired["view"], view);
    assert_eq!(s.undo.len(), steps + 1);
    let mut expected = lost["record"].clone();
    let name = repaired["record"]["kind"]["length"]["edge"]["name"].clone();
    assert_ne!(expected["kind"]["length"]["edge"]["name"], name);
    expected["kind"]["length"]["edge"]["name"] = name;
    assert_eq!(repaired["record"], expected);
}

#[test]
fn undoing_and_redoing_dimension_repair_preserves_the_occurrence() {
    let (mut s, _) = crate::tests::w23_assembly_sheet();
    let exec = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let occurrence = exec(&mut s, "component.create", json!({"name": "RepairCoupon"}))["occurrence"].clone();
    exec(
        &mut s,
        "solid.box",
        json!({"length": 80, "width": 40, "height": 30, "corner": [300, 0, 0], "body_name": "RepairCoupon", "operation": "new"}),
    );
    exec(&mut s, "component.activate", json!({"component": "root"}));
    exec(&mut s, "drawing.create", json!({}));
    let sheet = crate::tests::sheet_of(&s);
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let view = exec(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let added = exec(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"length": {"edge": {"point": [340, 0, 30], "path": [occurrence]}}}, "offset_mm": -12.5}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    assert_eq!(added["value"], json!(80.0));
    exec(&mut s, "drawing.close", json!({}));
    exec(&mut s, "component.activate", json!({"component": "RepairCoupon"}));
    exec(&mut s, "solid.fillet", json!({"body": "RepairCoupon", "radius": 5, "edges": [[340, 0, 30]]}));
    exec(&mut s, "component.activate", json!({"component": "root"}));
    exec(&mut s, "drawing.open", json!({"drawing": drawing}));
    let id = added["dimension"].clone();
    let lost = exec(&mut s, "drawing.dimension.inspect", json!({"dimension": id}));
    assert_eq!(lost["status"], "lost", "{lost}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let steps = s.undo.len();
    let repaired = exec(&mut s, "drawing.dimension.repair", json!({"dimension": id, "slot": "edge", "pick": {"edge": [340, 0, 25]}}));
    assert_eq!(repaired["status"], "ok", "{repaired}");
    assert_eq!(repaired["value"], json!(80.0));
    assert_eq!(repaired["dimension"], id);
    assert_eq!(repaired["view"], view);
    assert_eq!(s.undo.len(), steps + 1);
    let mut expected = lost["record"].clone();
    let name = repaired["record"]["kind"]["length"]["edge"]["name"].clone();
    assert_ne!(expected["kind"]["length"]["edge"]["name"], name);
    expected["kind"]["length"]["edge"]["name"] = name;
    assert_eq!(repaired["record"], expected);
    let after = s.drawing("test").unwrap().to_json().unwrap();
    exec(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    let undone = exec(&mut s, "drawing.dimension.inspect", json!({"dimension": id}));
    assert_eq!(undone["status"], "lost");
    assert_eq!(undone["record"], lost["record"]);
    exec(&mut s, "edit.redo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after);
    let redone = exec(&mut s, "drawing.dimension.inspect", json!({"dimension": id}));
    assert_eq!(redone["status"], "ok");
    assert_eq!(redone["value"], json!(80.0));
    assert_eq!(redone["record"], repaired["record"]);
}

#[test]
fn repaired_dimension_survives_save_reopen_and_svg_export() {
    let (mut s, _) = crate::tests::w23_assembly_sheet();
    // Keep the explicitly named design stable across the first Save As.
    s.doc_mut().name = "W23 Repair Roundtrip".into();
    s.user_named = true;
    let exec = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let occurrence = exec(&mut s, "component.create", json!({"name": "RepairCoupon"}))["occurrence"].clone();
    exec(
        &mut s,
        "solid.box",
        json!({"length": 80, "width": 40, "height": 30, "corner": [300, 0, 0], "body_name": "RepairCoupon", "operation": "new"}),
    );
    exec(&mut s, "component.activate", json!({"component": "root"}));
    exec(&mut s, "drawing.create", json!({}));
    let sheet = crate::tests::sheet_of(&s);
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let view = exec(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let added = exec(
        &mut s,
        "drawing.dimension.add",
        json!({"view": view, "kind": {"length": {"edge": {"point": [340, 0, 30], "path": [occurrence]}}}, "offset_mm": -12.5}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    assert_eq!(added["value"], json!(80.0));
    exec(&mut s, "drawing.close", json!({}));
    exec(&mut s, "component.activate", json!({"component": "RepairCoupon"}));
    exec(&mut s, "solid.fillet", json!({"body": "RepairCoupon", "radius": 5, "edges": [[340, 0, 30]]}));
    exec(&mut s, "component.activate", json!({"component": "root"}));
    exec(&mut s, "drawing.open", json!({"drawing": drawing}));
    let id = added["dimension"].clone();
    let lost = exec(&mut s, "drawing.dimension.inspect", json!({"dimension": id}));
    assert_eq!(lost["status"], "lost", "{lost}");
    let steps = s.undo.len();
    let repaired = exec(&mut s, "drawing.dimension.repair", json!({"dimension": id, "slot": "edge", "pick": {"edge": [340, 0, 25]}}));
    assert_eq!(repaired["status"], "ok", "{repaired}");
    assert_eq!(repaired["value"], json!(80.0));
    assert_eq!(repaired["dimension"], id);
    assert_eq!(repaired["view"], view);
    assert_eq!(s.undo.len(), steps + 1);
    let mut expected = lost["record"].clone();
    let name = repaired["record"]["kind"]["length"]["edge"]["name"].clone();
    assert_ne!(expected["kind"]["length"]["edge"]["name"], name);
    expected["kind"]["length"]["edge"]["name"] = name;
    assert_eq!(repaired["record"], expected);
    let mut record: Value = serde_json::from_str(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
    assert!(record["dimensions"][0].get("last_good").is_none());
    assert_eq!(record["dimensions"][0]["id"], id);
    record["dimensions"][0]["last_good"] = json!(80.0);
    let mut saved_dimension = repaired["record"].clone();
    saved_dimension["last_good"] = json!(80.0);
    let folder = crate::tests::Folder::new("w23-repair-roundtrip");
    let path = folder.path("repair-roundtrip.solidcraft");
    let drawing_id = s.drawing("test").unwrap().id;
    exec(&mut s, "file.save", json!({"path": path}));
    let svg = exec(&mut s, "drawing.export", json!({"sheet": sheet}))["svg"].as_str().unwrap().to_owned();
    assert!(svg.contains("<svg"));
    let mut opened = Session::default();
    exec(&mut opened, "doc.open", json!({"path": path}));
    exec(&mut opened, "drawing.open", json!({"drawing": ids::encode(drawing_id)}));
    assert_eq!(s.doc.name, "W23 Repair Roundtrip");
    assert_eq!(opened.doc.name, s.doc.name);
    let actual: Value = serde_json::from_str(&opened.drawing("test").unwrap().to_json().unwrap()).unwrap();
    assert_eq!(actual, record, "saved drawing must preserve every field and persist last_good");
    let read = exec(&mut opened, "drawing.dimension.inspect", json!({"dimension": id}));
    assert_eq!(read["status"], "ok");
    assert_eq!(read["value"], json!(80.0));
    assert_eq!(read["record"], saved_dimension);
    let exported = exec(&mut opened, "drawing.export", json!({"sheet": sheet}));
    assert!(w23_same_svg(&svg, exported["svg"].as_str().unwrap()), "drawing changed after reopening");
}

#[derive(Clone, Debug)]
struct W23SvgNode {
    tag: String,
    attrs: std::collections::BTreeMap<String, String>,
    children: Vec<W23SvgNode>,
    text: String,
}

// The drawing exporter emits static SVG, with lettering represented by paths.
// Keep every attribute except IDs; resolve local references by their target
// content. Reject unsupported dynamic/CSS constructs rather than ignore them.
fn w23_svg_tree(svg: &str) -> W23SvgNode {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(svg);
    let mut stack = Vec::<W23SvgNode>::new();
    let mut root = None;
    loop {
        let event = reader.read_event().unwrap();
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let tag = std::str::from_utf8(e.name().as_ref()).unwrap().to_owned();
                assert!(
                    !matches!(tag.as_str(), "style" | "script" | "text" | "tspan" | "foreignObject" | "animate" | "set"),
                    "unsupported SVG element {tag}"
                );
                let attrs = e
                    .attributes()
                    .map(|a| {
                        let a = a.unwrap();
                        (std::str::from_utf8(a.key.as_ref()).unwrap().to_owned(), std::str::from_utf8(a.value.as_ref()).unwrap().to_owned())
                    })
                    .collect();
                stack.push(W23SvgNode { tag, attrs, children: Vec::new(), text: String::new() });
                if matches!(event, Event::Start(_)) {
                    continue;
                }
            }
            Event::End(_) => {}
            Event::Text(e) => {
                let text = std::str::from_utf8(e.as_ref()).unwrap();
                if !text.trim().is_empty() {
                    stack.last_mut().unwrap().text.push_str(text);
                }
                continue;
            }
            Event::Decl(_) | Event::Comment(_) => continue,
            Event::Eof => break,
            other => panic!("unsupported SVG event {other:?}"),
        }
        let node = stack.pop().unwrap();
        if let Some(parent) = stack.last_mut() {
            parent.children.push(node);
        } else {
            assert!(root.replace(node).is_none());
        }
    }
    assert!(stack.is_empty());
    let root = root.unwrap();
    assert_eq!(root.tag, "svg");
    root
}

fn w23_svg_signature(root: &W23SvgNode) -> String {
    use std::collections::BTreeMap;
    fn collect<'a>(node: &'a W23SvgNode, ids: &mut BTreeMap<String, &'a W23SvgNode>) {
        if let Some(id) = node.attrs.get("id") {
            assert!(ids.insert(id.clone(), node).is_none(), "duplicate SVG ID");
        }
        for child in &node.children {
            collect(child, ids);
        }
    }
    fn signature(node: &W23SvgNode, ids: &BTreeMap<String, &W23SvgNode>, active: &mut Vec<String>) -> String {
        let resolve = |id: &str, active: &mut Vec<String>| {
            assert!(!active.iter().any(|x| x == id), "cyclic SVG reference");
            active.push(id.to_owned());
            let target = signature(ids.get(id).expect("missing SVG reference"), ids, active);
            active.pop();
            target
        };
        let attrs: Vec<_> = node
            .attrs
            .iter()
            .filter(|(k, _)| k.as_str() != "id")
            .map(|(k, v)| {
                let value = if matches!(k.as_str(), "href" | "xlink:href") && v.starts_with('#') {
                    resolve(&v[1..], active)
                } else {
                    let mut rest = v.as_str();
                    let mut out = String::new();
                    while let Some(at) = rest.find("url(#") {
                        out.push_str(&rest[..at]);
                        let tail = &rest[at + 5..];
                        let end = tail.find(')').expect("unterminated SVG reference");
                        out.push_str(&format!("url({})", resolve(&tail[..end], active)));
                        rest = &tail[end + 1..];
                    }
                    out.push_str(rest);
                    out
                };
                (k, value)
            })
            .collect();
        let mut children: Vec<_> = node.children.iter().map(|c| signature(c, ids, active)).collect();
        if matches!(node.tag.as_str(), "svg" | "g" | "defs") {
            children.sort();
        }
        serde_json::to_string(&(&node.tag, attrs, &node.text, children)).unwrap()
    }
    let mut ids = BTreeMap::new();
    collect(root, &mut ids);
    signature(root, &ids, &mut Vec::new())
}

// Structural equality catches even subpixel geometry changes. Rendering also
// checks paint order, which must not be discarded by the structural comparison.
fn w23_svg_render(svg: &str, scale: f32) -> (u32, u32, Vec<u8>) {
    let mut options = resvg::usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = resvg::usvg::Tree::from_data(svg.as_bytes(), &options).unwrap();
    let size = tree.size();
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).unwrap();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    (width, height, pixmap.data().to_vec())
}

fn w23_same_svg(a: &str, b: &str) -> bool {
    w23_svg_signature(&w23_svg_tree(a)) == w23_svg_signature(&w23_svg_tree(b))
        && [1.0, 2.0].into_iter().all(|scale| w23_svg_render(a, scale) == w23_svg_render(b, scale))
}

#[test]
fn svg_comparison_accepts_renumbered_ids_and_independent_order() {
    let a = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs><path id="a" d="M0 0H5V5H0Z"/><path id="b" d="M0 0H2V2H0Z"/></defs><use href="#a" x="2"/><use href="#b" x="20"/></svg>"##;
    let b = r##"<svg height="40" width="40" xmlns="http://www.w3.org/2000/svg"><defs><path id="y" d="M0 0H2V2H0Z"/><path d="M0 0H5V5H0Z" id="x"/></defs><use x="20" href="#y"/><use x="2" href="#x"/></svg>"##;
    assert!(w23_same_svg(a, b));
}

#[test]
fn svg_comparison_rejects_drawing_changes() {
    let a = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><path d="M0 0H20V20H0Z" fill="red"/><path d="M5 5H25V25H5Z" fill="blue"/></svg>"##;
    for changed in [
        a.replace("H20", "H21"),
        a.replace("M5 5", "M6 5"),
        a.replace("blue", "green"),
        a.replace(r#"<path d="M5 5H25V25H5Z" fill="blue"/>"#, ""),
        a.replace(
            r#"<path d="M0 0H20V20H0Z" fill="red"/><path d="M5 5H25V25H5Z" fill="blue"/>"#,
            r#"<path d="M5 5H25V25H5Z" fill="blue"/><path d="M0 0H20V20H0Z" fill="red"/>"#,
        ),
    ] {
        assert!(!w23_same_svg(a, &changed), "{changed}");
    }
}

/// #30320: the issue's dome, a profile on YZ whose spline side starts on the axis (from (0, 0)
/// through (4, 0) and (8, 2) to (12, 5), then up to (12, 8), across to (0, 8) and down the axis),
/// revolved about Z. Its curved face closes to a point at the origin, the end of one edge only.
/// On a full section through the axis, that tip is a corner: the dome's height from it to the
/// centre of the top rim reads 8, the tip saved by its one edge's name as the end of it no other
/// edge reaches, and reads 8 again after the design is saved and opened.
#[test]
fn a_domes_tip_on_its_axis_is_a_corner() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Prof"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [4, 0], [8, 2], [12, 5]]}));
    run(&mut s, "sketch.line", json!({"points": [[12, 5], [12, 8], [0, 8], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Prof", "axis": "Z"}));
    run(&mut s, "drawing.create", json!({"template": "iso-a3-part", "projection": "first"}));
    let (drawing, sheet) = {
        let d = s.drawing("test").unwrap();
        (d.id, ids::encode(d.sheets[0].id))
    };
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "2:1", "position_mm": [100, 180]}));
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({"parent": top["view"], "line": {"kind": "full", "points": [[-20, 0], [20, 0]], "arrows": "left"}, "place": {"at": [260, 180]}}),
    );
    let kind = json!({"linear": {"a": [0, 0, 0], "b": {"centre": [12, 0, 8]}, "direction": "vertical"}});
    let added = run(&mut s, ADD, json!({"view": section["view"], "kind": kind}));
    reads(&added, 8.0, "8.00");
    let tip = &added["record"]["kind"]["linear"]["a"];
    assert_eq!(tip["edges"].as_array().map(Vec::len), Some(1), "the tip, by its one edge: {tip}");
    assert!(tip.get("centre").is_none() && tip["end_of_first"] == json!("alone"), "{tip}");
    // The same tip by its one edge, the seam that ends there: the same reference, reading 8.
    let (body, seam) = {
        let state = s.model.state();
        let b = state.bodies.first().unwrap();
        let at_tip = |p: Option<&Vec3>| p.is_some_and(|p| p.dist(Vec3::ZERO) < 1e-9);
        let seam = b.mesh().edges.iter().position(|line| at_tip(line.first()) || at_tip(line.last())).unwrap();
        (b.name.clone(), seam)
    };
    let by_edge = json!({"linear": {"a": {"edges": [{"body": body, "index": seam}]}, "b": {"centre": [12, 0, 8]}, "direction": "vertical"}});
    let by_edge = run(&mut s, ADD, json!({"view": section["view"], "kind": by_edge}));
    reads(&by_edge, 8.0, "8.00");
    assert_eq!(by_edge["record"]["kind"]["linear"]["a"], *tip);
    let mut opened = reopened(&mut s, drawing, "dome-tip.sc");
    let read = run(&mut opened, INSPECT, json!({"dimension": added["dimension"]}));
    reads(&read, 8.0, "8.00");
    assert_eq!(read["record"]["kind"], added["record"]["kind"]);
}

/// A dimension added as a reference reads in parentheses and one made basic reads plain (its box
/// is drawn on the paper); an edit changes the role and names it, undo puts it back, a reopened
/// design keeps it, and a tolerance on a reference or basic dimension is refused.
#[test]
fn a_dimension_role_adds_edits_undoes_reopens_and_refuses_a_tolerance() {
    let (mut s, view) = front_view();
    let drawing = s.drawing("test").unwrap().id;
    let view_id = ids::encode(view);
    let edge = json!({"length": {"edge": [40, 0, 30]}});
    let reference = run(&mut s, ADD, json!({"view": view_id, "kind": edge, "decimals": 0, "role": "auxiliary"}));
    reads(&reference, 80.0, "(80)");
    assert_eq!(reference["record"]["role"], json!("auxiliary"));
    let id = reference["dimension"].clone();

    assert_eq!(edit(&mut s, &id, json!({"role": "exact"}))["changed"], json!(["role"]));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 80.0, "80");
    assert_eq!(edit(&mut s, &id, json!({"role": "exact"}))["changed"], json!([]), "the same role changes nothing");
    run(&mut s, "edit.undo", json!({}));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 80.0, "(80)");
    run(&mut s, "edit.redo", json!({}));

    let tolerance = s.execute(EDIT, &json!({"dimension": id, "set": {"tolerance": {"plus": 0.1, "minus": 0.1}}}));
    assert!(tolerance.is_err_and(|e| e.to_string().contains("takes no tolerance")), "a basic dimension takes no tolerance");
    let both = json!({"view": view_id, "kind": edge, "role": "auxiliary", "tolerance": {"plus": 0.1, "minus": 0.1}});
    assert!(refused(&mut s, both).contains("takes no tolerance"));

    let mut opened = reopened(&mut s, drawing, "dimension-role.solidcraft");
    let read = run(&mut opened, INSPECT, json!({"dimension": id}));
    assert_eq!(read["record"]["role"], json!("exact"), "{read}");
    assert_eq!(edit(&mut opened, &id, json!({"role": "normal"}))["changed"], json!(["role"]));
    assert_eq!(run(&mut opened, INSPECT, json!({"dimension": id}))["record"].get("role"), None, "normal is not saved");
}

/// The flat pattern view's plate ([`crate::drawing_scene::tests::plate`]) with a Ø10 cut-out
/// through its base at (30, 35), and a flat pattern view of it at `scale`, turned `turn` degrees: the
/// session, the view's id and the flange's feature id.
fn flat_plate(scale: &str, turn: u16) -> (Session, u64, Value) {
    let mut s = Session::default();
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 35], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let flange = run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    run(&mut s, "drawing.create", json!({}));
    let reply = run(&mut s, "drawing.view.flat", json!({"sheet": "Sheet 1", "scale": scale, "turn": turn, "position_mm": [200, 150]}));
    (s, ids::decode(reply["view"].as_str().unwrap()).unwrap(), flange["feature"].clone())
}

/// What the flat of [`flat_plate`] measures, read from `sheet.flat_pattern`'s own reply (its
/// outline points, its bend table and its cut-out's shape), not from what the dimension names: the
/// bend line's y, the outline's lowest and highest y and lowest x, the free edge's y (the outline's
/// extreme on the flange's side of the bend) and the cut-out's centre.
struct FlatOracle {
    bend_y: f64,
    low: f64,
    high: f64,
    left: f64,
    free: f64,
    hole: [f64; 2],
}

fn flat_oracle(s: &mut Session) -> FlatOracle {
    let flat = in_the_model(s, "sheet.flat_pattern", json!({}));
    let points: Vec<[f64; 2]> = flat["outline"][0].as_array().unwrap().iter().map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]).collect();
    let low = points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let high = points.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    let left = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let bend = &flat["bends"][0];
    let (start, end) = (bend["start"][1].as_f64().unwrap(), bend["end"][1].as_f64().unwrap());
    assert!((start - end).abs() < 1e-9, "the bend runs along x: {bend}");
    let free = if (low - start).abs() < (high - start).abs() { low } else { high };
    let shape = &flat["cutout_shapes"][0];
    let centre = &shape["circle"]["center"];
    FlatOracle { bend_y: start, low, high, left, free, hole: [centre[0].as_f64().unwrap(), centre[1].as_f64().unwrap()] }
}

/// The dimension `kind` added on view `view`, as inspect answers for it.
fn add_flat(s: &mut Session, view: u64, kind: Value) -> Value {
    run(s, ADD, json!({"view": ids::encode(view), "kind": kind}))
}

fn value_of(reply: &Value) -> f64 {
    reply["value"].as_f64().unwrap_or_else(|| panic!("no value: {reply}"))
}

/// The tips of a linear dimension's two arrows on paper, as inspect lays it out: where its line
/// meets its extension lines.
fn dimension_line(reply: &Value) -> [Vec2; 2] {
    let arrows = reply["layout"]["arrows"].as_array().unwrap_or_else(|| panic!("no layout: {reply}"));
    let tip = |a: &Value| Vec2::new(a["tip"][0].as_f64().unwrap(), a["tip"][1].as_f64().unwrap());
    [tip(&arrows[0]), tip(&arrows[1])]
}

/// On a flat pattern view (#19754), at 1:1 and 1:2 and turned a quarter: the free edge of the
/// flange to its bend line, the blank's length, the cut-out's diameter and its distance from the
/// left edge read as `sheet.flat_pattern` reports the flat; each laid out at the view's scale, its
/// extension lines starting where the view draws what it measures.
#[test]
fn a_flat_pattern_view_dimensions_its_flat() {
    for (scale, factor, turn) in [("1:1", 1.0, 0), ("1:2", 0.5, 0), ("1:1", 1.0, 90)] {
        let (mut s, view, _) = flat_plate(scale, turn);
        let o = flat_oracle(&mut s);
        let to_bend = add_flat(&mut s, view, json!({"flat_distance": {"a": {"edge": [50, o.free]}, "b": {"bend": 1}}}));
        assert!((value_of(&to_bend) - (o.free - o.bend_y).abs()).abs() < 1e-9, "{scale} {turn}: {to_bend}");
        let blank = add_flat(&mut s, view, json!({"flat_distance": {"a": {"edge": [50, o.low]}, "b": {"edge": [50, o.high]}}}));
        assert!((value_of(&blank) - (o.high - o.low)).abs() < 1e-9, "{scale} {turn}: {blank}");
        let diameter = add_flat(&mut s, view, json!({"flat_radial": {"hole": {"hole": o.hole}}}));
        assert!((value_of(&diameter) - 10.0).abs() < 1e-9, "{diameter}");
        assert!(diameter["text"].as_str().unwrap().starts_with('⌀'), "{diameter}");
        let from_left = add_flat(&mut s, view, json!({"flat_distance": {"a": {"hole": o.hole}, "b": {"edge": [o.left, o.hole[1]]}}}));
        assert!((value_of(&from_left) - (o.hole[0] - o.left)).abs() < 1e-9 && (o.hole[0] - o.left - 30.0).abs() < 1e-9, "{from_left}");
        for reply in [&to_bend, &blank, &from_left] {
            assert_eq!(reply["status"], "ok", "{reply}");
            let [a, b] = dimension_line(reply);
            assert!((a.dist(b) - value_of(reply) * factor).abs() < 1e-6, "{scale} {turn}: {} on paper for {}: {reply}", a.dist(b), value_of(reply));
        }
        // Each extension line of the blank starts on the outline edge it measures from, as the sheet draws it.
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        for line in blank["layout"]["extension_lines"].as_array().unwrap() {
            let p = &line[0];
            let at = json!({"sheet": ids::encode(sheet), "point_mm": [p[0], p[1]], "band_mm": GAP_MM + 0.1});
            let found = s.execute("drawing.scene.line", &at).unwrap();
            assert!(found["flat"]["place"].get("edge").is_some(), "{scale} {turn}: {found} at {p}");
        }
    }
}

/// A pick on a detail of a flat pattern view gives back what the region shows of the place, for the
/// Dimension tool to light, and the whole of it beside, which a dimension measures. An edge that runs
/// out of a round region is cut at its circle. A cut-out that leaves a rectangle and comes in again at
/// each side is four arcs. A cut-out wholly inside is whole. At the region's border a place is found
/// where it shows, and not by the part of it past the border. In a drawing updated on request, a
/// region changed since still shows what it showed, and that is what is picked.
#[test]
fn a_pick_on_a_detail_of_a_flat_view_is_cut_to_its_region() {
    let (mut s, flat, _) = flat_plate("1:1", 0);
    let mut detail = |region: Value, scale: &str, at: [f64; 2]| {
        let p = json!({"parent": ids::encode(flat), "boundary": region, "scale": scale, "place": {"at": at}});
        run(&mut s, "drawing.view.detail", p)["view"].clone()
    };
    let round_view = detail(json!({"circle": {"centre": [20, 35], "radius": 22}}), "2:1", [340.0, 150.0]);
    detail(json!({"rectangle": {"min": [26, 31], "max": [34, 39]}}), "4:1", [340.0, 250.0]);
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let mut pick = |x: f64, y: f64| crate::drawing_scene::flat_line_at(&mut s, sheet, Vec2::new(x, y), 1.0, true).unwrap();
    // A point of the flat in the round detail, and in the square one.
    let round = |x: f64, y: f64| (340.0 + (x - 20.0) * 2.0, 150.0 + (y - 35.0) * 2.0);
    let square = |x: f64, y: f64| (340.0 + (x - 30.0) * 4.0, 250.0 + (y - 35.0) * 4.0);

    // The left edge: 20 of the region's 22 mm from its middle.
    let half = 84f64.sqrt();
    let (x, y) = round(0.0, 35.0);
    let edge = pick(x + 0.5, y).unwrap();
    assert!((edge.distance_mm - 0.5).abs() < 1e-9, "{edge:?}");
    let [Seg2::Line { a, b }] = edge.path[..] else { panic!("one line: {edge:?}") };
    let (low, high) = if a.y < b.y { (a, b) } else { (b, a) };
    assert!(low.dist(Vec2::new(x, y - 2.0 * half)) < 1e-6 && high.dist(Vec2::new(x, y + 2.0 * half)) < 1e-6, "{edge:?}");
    let Seg2::Line { a, b } = edge.whole else { panic!("a line: {edge:?}") };
    let top = if a.y > b.y { a } else { b };
    assert!(top.dist(Vec2::new(x, y + 50.0)) < 1e-6 && a.dist(b) > 100.0, "the whole edge: {edge:?}");

    // On paper 0.9 mm from the edge in the region, by its border: past the border where the edge is
    // nearest, and further than the band from the end that shows.
    let (x, y) = round(0.45, 45.0);
    assert_eq!(pick(x, y), None);
    // Just below the end that shows, the edge is under the pointer.
    let (x, y) = round(0.45, 35.0 + half - 0.5);
    assert!(matches!(pick(x, y), Some(hit) if hit.place == edge.place && hit.path == edge.path));

    // The cut-out, whole in the round region.
    let (x, y) = round(35.0, 35.0);
    let hole = pick(x, y).unwrap();
    assert_eq!(hole.path, [hole.whole]);
    // In the square one, 4 mm to each side of its centre, only the four stretches by the corners.
    let slant = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let (x, y) = square(30.0 + slant, 35.0 + slant);
    let corners = pick(x, y).unwrap();
    assert_eq!((corners.place, corners.path.len()), (hole.place, 4), "{:?}", corners.path);
    let sweep = std::f64::consts::FRAC_PI_2 - 2.0 * 0.8f64.det_acos();
    for arc in &corners.path {
        let Seg2::Arc { center, radius, sweep: swept, .. } = *arc else { panic!("an arc: {arc:?}") };
        assert!(center.dist(Vec2::new(340.0, 250.0)) < 1e-6 && (radius - 20.0).abs() < 1e-6 && (swept.abs() - sweep).abs() < 1e-6, "{arc:?}");
    }
    assert!(matches!(corners.whole, Seg2::Arc { sweep, .. } if sweep == std::f64::consts::TAU));

    // On the flat pattern view itself nothing is cut.
    let whole = pick(150.0, 170.0).unwrap();
    assert_eq!((whole.place, whole.path), (edge.place, vec![whole.whole]));

    // Made larger, then too small for the edge, while the drawing waits for an update: the sheet still
    // shows the edge as it did.
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    let (x, y) = round(0.0, 35.0);
    for radius in [30, 10] {
        run(&mut s, "drawing.view.edit", json!({"view": round_view, "set": {"boundary": {"circle": {"centre": [20, 35], "radius": radius}}}}));
        let held = crate::drawing_scene::flat_line_at(&mut s, sheet, Vec2::new(x + 0.5, y), 1.0, true).unwrap();
        assert!(held.as_ref().is_some_and(|hit| hit.path == edge.path), "changed to {radius}: {held:?}");
    }
    run(&mut s, "drawing.update", json!({}));
    assert_eq!(crate::drawing_scene::flat_line_at(&mut s, sheet, Vec2::new(x + 0.5, y), 1.0, true).unwrap(), None, "drawn again, without the edge");
}

/// On a detail of a flat pattern view (#35304), a flat pattern dimension reads the flat's own size and is
/// laid out at the detail's scale: the cut-out's centre is 30 mm from the left edge, 60 on paper at
/// 2:1, and its diameter 10. One that measures to the right edge, or along the whole bend line, past
/// the region, is refused, and so is one of the model's edges. A pick finds the flat's cut-out in the
/// region, and nothing past its circle. Saved and opened again, both read the same.
#[test]
fn a_detail_of_a_flat_view_dimensions_its_flat() {
    let (mut s, flat, _) = flat_plate("1:1", 0);
    let region = json!({"circle": {"centre": [20, 35], "radius": 22}});
    let made =
        run(&mut s, "drawing.view.detail", json!({"parent": ids::encode(flat), "boundary": region, "scale": "2:1", "place": {"at": [340, 150]}}));
    let detail = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let from_left = add_flat(&mut s, detail, json!({"flat_distance": {"a": {"hole": [30, 35]}, "b": {"edge": [0, 35]}}}));
    let [a, b] = dimension_line(&from_left);
    assert!((value_of(&from_left) - 30.0).abs() < 1e-9 && (a.dist(b) - 60.0).abs() < 1e-6, "{from_left}");
    let diameter = add_flat(&mut s, detail, json!({"flat_radial": {"hole": {"hole": [30, 35]}}}));
    assert!((value_of(&diameter) - 10.0).abs() < 1e-9, "{diameter}");
    for (kind, why) in [
        (json!({"flat_distance": {"a": {"hole": [30, 35]}, "b": {"edge": [100, 35]}}}), "outside the detail"),
        (json!({"flat_length": {"line": {"bend": 1}}}), "outside the detail"),
        (json!({"length": {"edge": [50, 60, 2]}}), "nothing on it points at the model"),
    ] {
        let said = refused(&mut s, json!({"view": ids::encode(detail), "kind": kind}));
        assert!(said.contains(why), "{kind}: {said}");
    }
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let mut under = |x: f64, y: f64| {
        let at = [340.0 + (x - 20.0) * 2.0, 150.0 + (y - 35.0) * 2.0];
        s.execute("drawing.scene.line", &json!({"sheet": sheet, "point_mm": at, "band_mm": 1.0})).unwrap()
    };
    let hole = under(35.0, 35.0);
    assert!(hole["flat"]["place"].get("hole").is_some(), "{hole}");
    // On the left edge 21 mm above the region's middle: in its box, 29 mm from its centre.
    let past = under(0.0, 56.0);
    assert!(past.get("flat").is_none_or(Value::is_null), "{past}");

    let drawing = s.open_drawing.unwrap();
    let mut opened = reopened(&mut s, drawing, "flat-detail-dimensions.sc");
    for added in [&from_left, &diameter] {
        let p = json!({"dimension": added["dimension"]});
        assert_eq!(run(&mut opened, INSPECT, p.clone())["value"], run(&mut s, INSPECT, p)["value"]);
    }
}

/// A flat with tear reliefs, whose cuts the view draws (#39391), measures its edges and bend line as before:
/// a cut is no edge of it, though each lies in line with a side of the flange. By hand
/// ([`crate::cmd::drawing_view::tests::torn_sheet`]): the sheet is 40 across, the flange 40 − 2 · 10 = 20, and
/// its free edge is 13 + π/2 (1 + 0.5) / 2 = 14.178097 from the bend line. Saved and opened again, each reads
/// and lies the same.
#[test]
fn a_flat_with_tear_reliefs_keeps_its_dimensions() {
    let mut s = crate::cmd::drawing_view::tests::torn_sheet(10.0, 10.0);
    let reply = run(&mut s, "drawing.view.flat", json!({"sheet": "Sheet 1", "scale": "2:1", "position_mm": [200, 150]}));
    let view = ids::decode(reply["view"].as_str().unwrap()).unwrap();
    let free = 71.0 + std::f64::consts::PI * 0.75;
    let mut added = Vec::new();
    for (a, b, want) in [
        (json!({"edge": [30, 0]}), json!({"edge": [30, 40]}), 40.0),
        (json!({"edge": [66, 10]}), json!({"edge": [66, 30]}), 20.0),
        (json!({"edge": [free, 20]}), json!({"bend": 1}), 13.0 + std::f64::consts::PI * 0.375),
    ] {
        let made = add_flat(&mut s, view, json!({"flat_distance": {"a": a, "b": b}}));
        assert!(made["status"] == "ok" && (value_of(&made) - want).abs() < 1e-6, "{want}: {made}");
        added.push(made["dimension"].clone());
    }
    let drawing = s.open_drawing.unwrap();
    let mut opened = reopened(&mut s, drawing, "torn-flat-dimensions.sc");
    for d in &added {
        let [was, now] = [&mut s, &mut opened].map(|s| run(s, INSPECT, json!({"dimension": d})));
        assert_eq!((&was["value"], &was["layout"], &was["status"]), (&now["value"], &now["layout"], &now["status"]), "{d}");
    }
}

/// A flat pattern dimension placed with no offset lies outside the flat, 10 mm on paper past its
/// outline on the nearer side, at 1:1 and 1:2: the blank's length between the flat's bottom and top
/// edges, measured at their middle (x = 50 of a flat 100 wide), sits 50 + 10 mm from there at
/// 1:1 and 25 + 10 at 1:2, never across the flat. With the drawing's dimension spacing set to 14 mm
/// (#32542) it sits 50 + 14 mm from there at 1:1.
#[test]
fn a_flat_dimension_goes_outside_the_flat() {
    for (scale, factor, spacing) in [("1:1", 1.0, 10.0), ("1:2", 0.5, 10.0), ("1:1", 1.0, 14.0)] {
        let (mut s, view, _) = flat_plate(scale, 0);
        if spacing != 10.0 {
            s.execute(SPACING, &json!({"offset_mm": spacing})).unwrap();
        }
        let o = flat_oracle(&mut s);
        let blank = add_flat(&mut s, view, json!({"flat_distance": {"a": {"edge": [50, o.low]}, "b": {"edge": [50, o.high]}}}));
        let offset = blank["record"]["offset_mm"].as_f64().unwrap_or_else(|| panic!("{blank}"));
        assert!((offset.abs() - (50.0 * factor + spacing)).abs() < 1e-6, "{scale}, spacing {spacing}: {offset}");
    }
}

/// A flat pattern dimension follows the flat: a taller flange moves the free edge, a smaller
/// K-factor moves the bend line, and each reads what `sheet.flat_pattern` reports then; saved and
/// opened again it reads the same. A second flange elsewhere leaves it on its own bend line;
/// suppressing its flange then loses it, while the cut-out's, which names no bend, still reads.
#[test]
fn a_flat_pattern_dimension_follows_its_flat() {
    let (mut s, view, flange) = flat_plate("1:1", 0);
    let o = flat_oracle(&mut s);
    let to_bend = add_flat(&mut s, view, json!({"flat_distance": {"a": {"edge": [50, o.free]}, "b": {"bend": 1}}}));
    let to_bend = to_bend["dimension"].clone();
    let blank = add_flat(&mut s, view, json!({"flat_distance": {"a": {"edge": [50, o.low]}, "b": {"edge": [50, o.high]}}}))["dimension"].clone();
    let hole = add_flat(&mut s, view, json!({"flat_distance": {"a": {"hole": o.hole}, "b": {"edge": [o.left, o.hole[1]]}}}))["dimension"].clone();
    let read = |s: &mut Session, d: &Value| run(s, INSPECT, json!({"dimension": d}));
    let before = value_of(&read(&mut s, &to_bend));
    in_the_model(&mut s, "timeline.edit", json!({"feature": flange, "set": {"height": 30}}));
    let o = flat_oracle(&mut s);
    let taller = value_of(&read(&mut s, &to_bend));
    assert!((taller - (o.free - o.bend_y).abs()).abs() < 1e-9 && (taller - before - 10.0).abs() < 1e-6, "{before} → {taller}");
    assert!((value_of(&read(&mut s, &blank)) - (o.high - o.low)).abs() < 1e-9);
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.3, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    in_the_model(&mut s, "sheet.manage_rules", rule);
    let o = flat_oracle(&mut s);
    let k = value_of(&read(&mut s, &to_bend));
    assert!((k - (o.free - o.bend_y).abs()).abs() < 1e-9 && (k - taller).abs() > 1e-3, "{taller} → {k}");
    assert!((value_of(&read(&mut s, &blank)) - (o.high - o.low)).abs() < 1e-9);
    let drawing = s.open_drawing.unwrap();
    let mut opened = reopened(&mut s, drawing, "flat-dimensions.sc");
    for d in [&to_bend, &blank, &hole] {
        assert_eq!(read(&mut s, d)["value"], read(&mut opened, d)["value"], "{d}");
    }
    // A second flange, on the far edge, is another bend line and moves the blank's far edge: the
    // dimension to the first bend line still reads it, the blank reads its new length.
    in_the_model(&mut s, "sheet.flange", json!({"edges": [[50, 60, 2]], "height": 15}));
    let o = flat_oracle(&mut s);
    assert!((value_of(&read(&mut s, &to_bend)) - k).abs() < 1e-9, "{}", read(&mut s, &to_bend));
    assert!((value_of(&read(&mut s, &blank)) - (o.high - o.low)).abs() < 1e-9, "{}", read(&mut s, &blank));
    // Its own flange suppressed, the dimension to its bend line is lost: the other bend line is far
    // from where it was, and is never taken for it.
    in_the_model(&mut s, "timeline.suppress", json!({"feature": flange, "suppressed": true}));
    assert_eq!(read(&mut s, &to_bend)["status"], "lost", "{}", read(&mut s, &to_bend));
    assert_eq!(read(&mut s, &hole)["status"], "ok", "{}", read(&mut s, &hole));
}

/// A plate with a flange, and two Ø8 and Ø4 holes cut through its base 8 mm apart, each by its own
/// cut (`solid.extrude` cutting a sketch circle): the session, the flat pattern view, and the two
/// cuts' feature ids.
fn cut_plate() -> (Session, u64, [Value; 2]) {
    let mut s = Session::default();
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    let mut cuts = Vec::new();
    for (name, x, r) in [("Big", 70, 4), ("Small", 78, 2)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [x, 35], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
        let cut = run(
            &mut s,
            "solid.extrude",
            json!({"sketch": name, "profiles": "all", "distance": "6 mm", "direction": "symmetric", "operation": "cut"}),
        );
        cuts.push(cut["feature"].clone());
    }
    run(&mut s, "drawing.create", json!({}));
    let reply = run(&mut s, "drawing.view.flat", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [200, 150]}));
    let view = ids::decode(reply["view"].as_str().unwrap()).unwrap();
    (s, view, [cuts[0].clone(), cuts[1].clone()])
}

/// The centre of the round cut-out of `radius` on the flat, as `sheet.flat_pattern` reports it.
fn cut_out_centre(s: &mut Session, radius: f64) -> [f64; 2] {
    let flat = in_the_model(s, "sheet.flat_pattern", json!({}));
    let shapes = flat["cutout_shapes"].as_array().unwrap();
    let circle = shapes.iter().find(|c| (c["circle"]["radius"].as_f64().unwrap_or(0.0) - radius).abs() < 1e-9).unwrap();
    [circle["circle"]["center"][0].as_f64().unwrap(), circle["circle"]["center"][1].as_f64().unwrap()]
}

/// A flat pattern diameter on a hole a cut made saves the cut that made it, and reads it saved and
/// opened again and after a K-factor change. With its cut suppressed the dimension is lost, though
/// the other cut's hole is 8 mm from where it was, inside the 10 mm reach: it is never measured
/// instead. A dimension to a bend line saves the flange its bend makes.
#[test]
fn a_flat_dimension_on_a_cut_hole_follows_its_cut() {
    let (mut s, view, [big, _]) = cut_plate();
    let centre = cut_out_centre(&mut s, 4.0);
    let diameter = add_flat(&mut s, view, json!({"flat_radial": {"hole": {"hole": centre}}}));
    assert!((value_of(&diameter) - 8.0).abs() < 1e-9, "{diameter}");
    let made = &diameter["record"]["kind"]["flat_radial"]["hole"]["hole"]["made"];
    assert_eq!(made["Hole"]["feature"].as_u64(), big.as_u64(), "{}", diameter["record"]["kind"]);
    let to_bend = add_flat(&mut s, view, json!({"flat_distance": {"a": {"hole": centre}, "b": {"bend": 1}}}));
    assert!(to_bend["record"]["kind"]["flat_distance"]["b"]["bend"]["made"].is_string(), "{to_bend}");
    let (diameter, to_bend) = (diameter["dimension"].clone(), to_bend["dimension"].clone());
    let read = |s: &mut Session, d: &Value| run(s, INSPECT, json!({"dimension": d}));
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.3, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    in_the_model(&mut s, "sheet.manage_rules", rule);
    assert!((value_of(&read(&mut s, &diameter)) - 8.0).abs() < 1e-9);
    assert_eq!(read(&mut s, &to_bend)["status"], "ok", "{}", read(&mut s, &to_bend));
    let drawing = s.open_drawing.unwrap();
    let mut opened = reopened(&mut s, drawing, "cut-hole-dimension.sc");
    assert_eq!(read(&mut s, &diameter)["value"], read(&mut opened, &diameter)["value"]);
    in_the_model(&mut s, "timeline.suppress", json!({"feature": big, "suppressed": true}));
    assert_eq!(read(&mut s, &diameter)["status"], "lost", "{}", read(&mut s, &diameter));
    assert_eq!(read(&mut s, &to_bend)["status"], "lost", "{}", read(&mut s, &to_bend));
}

/// A stepped plate, the review's case: an L-shaped 2 mm base, 100 wide to y = 40 and 50 wide to
/// y = 60, with a flange of 20 on its y = 60 edge. On the flat two outline edges face +y: the
/// flange's free edge (x 0 to 50) and the step at y = 40 (x 50 to 100). A dimension from the free
/// edge to the bottom edge follows a flange grown by 4 mm, within the 10 mm reach (five
/// thicknesses), and reads what `sheet.flat_pattern` reports. Grown by 25 mm the free edge is
/// beyond the reach and the step is another edge facing +y, so the dimension is ambiguous: it never
/// reads the step instead. Grown back, it reads the free edge again.
#[test]
fn a_flat_edge_moved_beyond_its_reach_beside_another_facing_its_way_is_ambiguous() {
    let mut s = Session::default();
    let rule = json!({"name": "T2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 40], [50, 40], [50, 60], [0, 60], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let flange = run(&mut s, "sheet.flange", json!({"edges": [[25, 60, 2]], "height": 20}))["feature"].clone();
    run(&mut s, "drawing.create", json!({}));
    let reply = run(&mut s, "drawing.view.flat", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [200, 150]}));
    let view = ids::decode(reply["view"].as_str().unwrap()).unwrap();
    // The outline's highest y on the flange's side (x < 50) is its free edge; the lowest, its bottom.
    let ys = |s: &mut Session| {
        let flat = in_the_model(s, "sheet.flat_pattern", json!({}));
        let points: Vec<[f64; 2]> = flat["outline"][0].as_array().unwrap().iter().map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]).collect();
        let free = points.iter().filter(|p| p[0] < 50.0 - 1e-6).map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        let low = points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        let step = points.iter().filter(|p| p[0] > 50.0 + 1e-6).map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        (free, low, step)
    };
    let (free, low, step) = ys(&mut s);
    assert!(free > 60.0 && (step - 40.0).abs() < 1e-9, "free edge {free}, step {step}");
    let added = add_flat(&mut s, view, json!({"flat_distance": {"a": {"edge": [25, free]}, "b": {"edge": [50, low]}}}));
    assert!((value_of(&added) - (free - low)).abs() < 1e-9, "{added}");
    let d = added["dimension"].clone();
    let read = |s: &mut Session| run(s, INSPECT, json!({"dimension": d}));
    in_the_model(&mut s, "timeline.edit", json!({"feature": flange, "set": {"height": 24}}));
    let (moved, low, _) = ys(&mut s);
    assert!((moved - free - 4.0).abs() < 1e-6, "{free} → {moved}");
    let near = read(&mut s);
    assert_eq!(near["status"], "ok", "{near}");
    assert!((value_of(&near) - (moved - low)).abs() < 1e-9, "{near}");
    in_the_model(&mut s, "timeline.edit", json!({"feature": flange, "set": {"height": 45}}));
    let (far, _, _) = ys(&mut s);
    assert!((far - free - 25.0).abs() < 1e-6, "{free} → {far}");
    let beyond = read(&mut s);
    assert_eq!(beyond["status"], "ambiguous", "{beyond}");
    in_the_model(&mut s, "timeline.edit", json!({"feature": flange, "set": {"height": 20}}));
    let back = read(&mut s);
    assert_eq!(back["status"], "ok", "{back}");
    assert!((value_of(&back) - (free - low)).abs() < 1e-9, "{back}");
}

/// A flat pattern dimension goes only on a flat pattern view, names places the flat has, and a
/// saved one names finite places: each refused in words, nothing added.
#[test]
fn flat_pattern_dimensions_refuse_what_the_flat_has_not() {
    let (mut s, flat, _) = flat_plate("1:1", 0);
    let base = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [80, 80]}));
    let asks = [
        (base["view"].clone(), json!({"flat_radial": {"hole": {"hole": [30, -35]}}}), "goes on a flat pattern view"),
        (json!(ids::encode(flat)), json!({"flat_distance": {"a": {"bend": 0}, "b": {"edge": [0, 0]}}}), "has no bend 0"),
        (json!(ids::encode(flat)), json!({"flat_distance": {"a": {"bend": 99}, "b": {"edge": [0, 0]}}}), "has no bend 99"),
        (json!(ids::encode(flat)), json!({"flat_length": {"line": {"hole": [30, -35]}}}), "straight edge's or a bend line's"),
        (json!(ids::encode(flat)), json!({"flat_radial": {"hole": {"edge": [0, 0]}}}), "isn't round"),
        (json!(ids::encode(flat)), json!({"flat_distance": {"a": {"bend": 1}, "b": {"edge": [0, 30]}}}), "aren't parallel"),
    ];
    for (view, kind, why) in asks {
        let (record, steps) = (s.drawing("test").unwrap().clone(), s.undo.len());
        let e = refused(&mut s, json!({"view": view, "kind": kind}));
        assert!(e.contains(why), "{kind}: {e}");
        assert_eq!((s.drawing("test").unwrap().clone(), s.undo.len()), (record, steps), "{kind}");
    }
    // Points far off the flat name its nearest places all the same, saved where those lie.
    let far = add_flat(&mut s, flat, json!({"flat_length": {"line": {"edge": [1e300, -1e300]}}}));
    assert_eq!(far["status"], "ok", "{far}");
    // A record saved by hand with a direction longer than a unit, or a place not finite, is refused.
    use solidcraft_doc::drawing::flat_ref::FlatRef;
    for bad in [FlatRef::Edge { at: [0.0, 0.0], away: [5.0, 0.0] }, FlatRef::Hole { apart: None, made: None, at: [f64::INFINITY, 0.0] }] {
        let mut d = (**s.drawing("test").unwrap()).clone();
        let at = d.dimensions.len() - 1;
        Arc::make_mut(&mut d.dimensions[at]).kind =
            DimensionKind::FlatLength { body: "Plate".into(), line: bad.clone(), direction: LinearDirection::Aligned };
        assert!(d.validate().is_err(), "{bad:?}");
    }
}

/// A linear dimension between two edge-on circular rims (a stepped shaft's end face and step)
/// resolves `reach` to each rim's exact projected extent so its extension lines start a gap
/// outside the rims instead of from the shaft's centre inside the part.
#[test]
fn edge_on_circle_linear_dimension_extension_lines_start_outside_rim() {
    use crate::drawing_dimension_paper::{LineRole, TextDirection, ViewShape, paper_group};
    use solidcraft_geom::paper::line::LineGroup;
    use solidcraft_sketch::PaperFonts;

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "X", "body_name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 20, "base": [20, 0, 0], "axis": "X", "operation": "join"}));
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]}));
    let (rim_left, rim_step) = {
        let state = s.model.state();
        let mesh = state.body("Shaft").unwrap().mesh();
        let at_x = |x: f64, r: f64| {
            mesh.edges
                .iter()
                .position(|l| !l.is_empty() && l.iter().all(|p| (p.x - x).abs() < 1e-4 && (cad_geom::det::hypot(p.y, p.z) - r).abs() < 1e-3))
                .unwrap()
        };
        (at_x(0.0, 10.0), at_x(20.0, 6.0))
    };
    let kind = json!({
        "linear": {
            "a": {"centre": {"body": "Shaft", "index": rim_left}},
            "b": {"centre": {"body": "Shaft", "index": rim_step}},
            "direction": "horizontal"
        }
    });
    let above = run(&mut s, ADD, json!({"view": view["view"], "kind": kind, "line_through_mm": [200, 170]}));
    reads(&above, 20.0, "20.00");
    let below = run(&mut s, ADD, json!({"view": view["view"], "kind": kind, "line_through_mm": [200, 130]}));
    reads(&below, 20.0, "20.00");

    let drawing = &s.doc.drawings[0];
    let view_id = drawing.views[0].id;
    let centre = drawing.view_centre(view_id).unwrap();
    let on_sheet = crate::drawing_view::on_sheet(&s, drawing, view_id, "test").unwrap();
    let frame = crate::drawing_view::view_frame(&drawing.resolve_view(view_id).unwrap(), &on_sheet.extents, centre, "test").unwrap();
    let above_id = solidcraft_doc::ids::decode(above["dimension"].as_str().unwrap()).unwrap();
    let below_id = solidcraft_doc::ids::decode(below["dimension"].as_str().unwrap()).unwrap();
    let dim_ids = [above_id, below_id];
    let resolved = s.doc.resolve_dimensions(&s.model, drawing, &dim_ids).unwrap();
    let fonts = PaperFonts::new("", "en", true);

    for ((id, r), sign) in dim_ids.into_iter().zip(&resolved).zip([1.0, -1.0]) {
        let dim = drawing.dimensions.iter().find(|d| d.id == id).unwrap();
        assert!(!r.reach[0].is_empty() && !r.reach[1].is_empty(), "both edge-on rims supply reach: {:?}", r.reach);
        let paper = paper_group(
            dim,
            r,
            &frame,
            0.0,
            None,
            LineGroup::DEFAULT,
            [EndStyle::default(); 2],
            TextDirection::Aligned,
            &fonts,
            ViewShape::default(),
            3.5,
        )
        .unwrap();
        let exts: Vec<&Vec<Vec2>> = paper.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).map(|(_, l)| l).collect();
        assert_eq!(exts.len(), 2);
        // Left rim R10, step rim R6; gap is 1.0 mm, so extension starts sit at centre.y ± 11.0
        // and centre.y ± 7.0 (strictly outside the shaft body, never starting at centre ± 1.0).
        assert!((exts[0][0].y - (centre.y + sign * 11.0)).abs() < 1e-6, "left ext start {:?}", exts[0][0]);
        assert!((exts[1][0].y - (centre.y + sign * 7.0)).abs() < 1e-6, "step ext start {:?}", exts[1][0]);
    }
}

/// A flanged bush cut through its axis (#33758): a shaft Ø30 x 40 on a flange Ø60 x 8, a Ø12 bore
/// through both, and four Ø9 bolt holes on a Ø45 circle at 45°, so the cut misses them. Its top view
/// is at 1:1 and the full section A-A through the axis is placed with its centre at (280, 145): the
/// cut half spans x -30..30 and z 0..40, so paper x is 280 + x and paper y is 125 + z. The session,
/// the section's id and the sheet's id.
fn sectioned_bush() -> (Session, u64, u64) {
    sectioned_bush_at(0.0)
}

/// [`sectioned_bush`] with its cutting line at `y` (0: through the axis), across the top view.
fn sectioned_bush_at(y: f64) -> (Session, u64, u64) {
    let mut s = Session::default();
    let cylinder = |s: &mut Session, radius: f64, height: f64, base: [f64; 3], operation: &str| {
        let mut p = json!({"radius": radius, "height": height, "base": base, "axis": "Z", "operation": operation});
        if operation == "new" {
            p["body_name"] = json!("Bush");
        } else {
            p["targets"] = json!(["Bush"]);
        }
        run(s, "solid.cylinder", p);
    };
    cylinder(&mut s, 15.0, 40.0, [0.0, 0.0, 0.0], "new");
    cylinder(&mut s, 30.0, 8.0, [0.0, 0.0, 0.0], "join");
    cylinder(&mut s, 6.0, 42.0, [0.0, 0.0, -1.0], "cut");
    let on_circle = 22.5 * std::f64::consts::FRAC_1_SQRT_2;
    for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
        cylinder(&mut s, 4.5, 10.0, [x * on_circle, y * on_circle, -1.0], "cut");
    }
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let top = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [100.0, 230.0]}));
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({"parent": top["view"], "line": {"kind": "full", "points": [[-40.0, y], [40.0, y]], "arrows": "left"}, "place": {"at": [280.0, 145.0]}}),
    );
    (s, ids::decode(section["view"].as_str().unwrap()).unwrap(), sheet)
}

/// A line clicked on a section view names the part's own face or edge, the one drawn under the
/// pointer, as the Dimension tool sends it (#33758): the view draws the cut half, whose edges and
/// faces are numbered afresh, but every command reads a pick on the whole part. The bore's two
/// walls are the bore's outline (Ø12), the shaft's and the flange's are theirs (Ø30, Ø60), and the
/// flange's top, seen edge-on, is the flange's rim, 60 long on paper. Before the fix the cut half's
/// numbers named other edges of the part: a bolt hole the section doesn't show (Ø9.00), or a line
/// not clicked.
#[test]
fn a_section_views_lines_name_the_parts_own_faces_and_edges() {
    let (mut s, section, sheet) = sectioned_bush();
    let pick = |s: &mut Session, x: f64, y: f64| {
        let hit = crate::drawing_scene::line_at(s, sheet, Vec2::new(x, y), 0.5).unwrap().unwrap_or_else(|| panic!("nothing at ({x}, {y})"));
        assert_eq!((hit.view, hit.body.body.as_str()), (section, "Bush"), "({x}, {y})");
        hit.source
    };
    let named = |index: usize| json!({"body": "Bush", "index": index, "path": []});
    for (walls, value, text) in [([274.0, 286.0], 12.0, "⌀12.00"), ([265.0, 295.0], 30.0, "⌀30.00")] {
        for x in walls {
            let solidcraft_kernel::hlr::Source::Silhouette { face } = pick(&mut s, x, 155.0) else {
                panic!("the wall at x = {x} isn't its surface's outline: {:?}", pick(&mut s, x, 155.0))
            };
            reads(&add(&mut s, section, json!({"cylinder": {"face": named(face)}})), value, text);
        }
    }
    for x in [250.0, 310.0] {
        let solidcraft_kernel::hlr::Source::Silhouette { face } = pick(&mut s, x, 129.0) else { panic!("the flange's wall at x = {x}") };
        reads(&add(&mut s, section, json!({"cylinder": {"face": named(face)}})), 60.0, "⌀60.00");
    }
    let solidcraft_kernel::hlr::Source::Edge { edge, .. } = pick(&mut s, 302.0, 133.0) else { panic!("the flange's top isn't an edge") };
    reads(&add(&mut s, section, json!({"length": {"edge": named(edge)}})), 60.0, "60.00");
}

/// A cut straight across a round part names the part's own round edges (#33758): on a section of the
/// bush across its shaft at z = 20, seen from either side, and on a half section, whose other half is
/// not cut, the shaft's circle is Ø30 and the bore's Ø12 all the way round. Before, the cut circles
/// were named as the surfaces' outlines and refused, as a cylinder seen end-on has none.
#[test]
fn a_cut_straight_across_a_round_part_names_its_round_edges() {
    for (kind, points, arrows) in [
        ("full", json!([[-40.0, 20.0], [40.0, 20.0]]), "right"),
        ("full", json!([[-40.0, 20.0], [40.0, 20.0]]), "left"),
        ("half", json!([[-40.0, 20.0], [0.0, 20.0], [0.0, 60.0]]), "right"),
    ] {
        let (mut s, _, sheet) = sectioned_bush();
        let front =
            run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "front", "scale": "1:1", "position_mm": [100.0, 80.0]}));
        let line = json!({"kind": kind, "points": points, "arrows": arrows});
        let made = run(&mut s, "drawing.view.section", json!({"parent": front["view"], "line": line, "place": {"at": [280.0, 60.0]}}));
        let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
        for (radius, text) in [(15.0, "⌀30.00"), (6.0, "⌀12.00")] {
            for degrees in [20.0_f64, 110.0, 200.0, 290.0] {
                let turn = degrees.to_radians();
                let at = Vec2::new(280.0 + radius * turn.det_cos(), 60.0 + radius * turn.det_sin());
                let hit =
                    crate::drawing_scene::line_at(&mut s, sheet, at, 0.5).unwrap().unwrap_or_else(|| panic!("{kind} {arrows}: nothing at {at:?}"));
                assert_eq!(hit.view, section, "{kind} {arrows}: {at:?}");
                let solidcraft_kernel::hlr::Source::Edge { edge, .. } = hit.source else {
                    panic!("{kind} {arrows}: {at:?} isn't a round edge: {:?}", hit.source)
                };
                let named = json!({"body": "Bush", "index": edge, "path": []});
                reads(&add(&mut s, section, json!({"radial": {"edge": named, "diameter": true}})), 2.0 * radius, text);
            }
        }
    }
}

/// The round edge is found on the whole part (#33758): a Ø6 port from a block's front face into its
/// Ø20 bore has its one round edge on that face, which the cut takes away. The port's circle on the
/// cut face is that edge still, not the port's end in the bore, which is no circle.
#[test]
fn a_cut_across_a_port_names_the_round_edge_the_cut_took_away() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, 0], "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 42, "base": [-21, 0, 20], "axis": "X", "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 21, "base": [0, -21, 20], "axis": "Y", "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let top = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [100.0, 230.0]}));
    let line = json!({"kind": "full", "points": [[-40.0, -15.0], [40.0, -15.0]], "arrows": "left"});
    let made = run(&mut s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": [280.0, 145.0]}}));
    let section = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let hit = crate::drawing_scene::line_at(&mut s, sheet, Vec2::new(283.0, 145.0), 0.5).unwrap().expect("the port's circle");
    let solidcraft_kernel::hlr::Source::Edge { edge, .. } = hit.source else { panic!("not a round edge: {:?}", hit.source) };
    let circle = solidcraft_kernel::edge_circle(&s.model.state().body("Block").unwrap().body, edge).expect("a circle");
    assert!((circle.center.y + 20.0).abs() < 1e-9 && (circle.radius - 3.0).abs() < 1e-9, "the edge on the front face: {circle:?}");
    reads(&add(&mut s, section, json!({"radial": {"edge": {"body": "Block", "index": edge, "path": []}, "diameter": true}})), 6.0, "⌀6.00");
}

/// An edge the cut leaves whole, behind it, names the part's edge whole (#33758; adapted from
/// @anonymouze's test in 45f5d81650): a 10 mm boss on the back of a plate, off the cut, its top edge
/// seen 10 above the section's centre, is the plate's edge at z = 20 from end to end.
#[test]
fn an_edge_the_cut_leaves_whole_names_the_parts_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [-20, -10, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 5, "height": 10, "corner": [-5, 5, 10], "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let top =
        run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"]
            .clone();
    // Its arrows keep the side the boss is on.
    let line = json!({"kind": "full", "points": [[-40.0, 0.0], [40.0, 0.0]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    let view = ids::decode(section.as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let centre = crate::drawing_scene::views_on(&s, &d, sheet).unwrap().into_iter().find(|(id, ..)| *id == view).map(|(.., c)| c).unwrap();
    let hit = crate::drawing_scene::line_at(&mut s, sheet, centre + Vec2::new(0.0, 10.0), 0.3).unwrap().unwrap();
    let solidcraft_kernel::hlr::Source::Edge { edge, .. } = hit.source else { panic!("an edge: {hit:?}") };
    let model = EdgePick::Index { body: "Plate".into(), index: edge };
    let ends = s.doc.edge_line(&s.model, &model, &[]).unwrap();
    assert!(ends.iter().all(|p| (p.z - 20.0).abs() < 1e-9) && (ends[0].x - ends[1].x).abs() > 9.0, "{ends:?}");
}

/// Every line a click finds on the section names an edge of the part that is drawn there, or the
/// outline of a cylinder of the part that is drawn there (#33758). A grid of clicks 1 mm apart over
/// the whole view: each edge picked, and each cylinder's silhouette picked, passes within the click's
/// reach once projected on the section's plane. Cut through the axis, and 4 mm off it, where the cut
/// crosses the bore and the shaft inside their outlines: there a cut line is no outline. The holes
/// the cut misses are never named away from where they are drawn.
#[test]
fn every_line_clicked_on_a_section_is_drawn_where_it_was_clicked() {
    for y in [0.0, 4.0] {
        lines_clicked_on_a_section_are_drawn_there(y);
    }
}

fn lines_clicked_on_a_section_are_drawn_there(y: f64) {
    use cad_geom::vec_geom::Vec3Geom;
    let (mut s, section, sheet) = sectioned_bush_at(y);
    assert!(crate::drawing_scene::line_at(&mut s, sheet, Vec2::new(302.0, 133.0), 0.5).unwrap().is_some(), "the flange's top isn't picked");
    let state = s.model.state();
    let edges = state.body("Bush").unwrap().mesh().edges.clone();
    let (mut on_edges, mut on_outlines) = (0, 0);
    for i in 0..=60 {
        for j in 0..=40 {
            let at = Vec2::new(250.0 + f64::from(i), 125.0 + f64::from(j));
            let Some(hit) = crate::drawing_scene::line_shown_at(&mut s, sheet, at, 0.5).unwrap() else { continue };
            // On the section's plane: x across, z up, the cut at y = 0.
            let model = Vec3::new(at.x - 280.0, 0.0, at.y - 125.0);
            match hit.source {
                solidcraft_kernel::hlr::Source::Edge { edge, .. } => {
                    let line = edges.get(edge).unwrap_or_else(|| panic!("{at:?}: the part has no edge {edge}"));
                    let off = line
                        .windows(2)
                        .map(|w| model.dist_to_segment(Vec3::new(w[0].x, 0.0, w[0].z), Vec3::new(w[1].x, 0.0, w[1].z)))
                        .fold(f64::INFINITY, f64::min);
                    assert!(off < 0.6, "{at:?} names edge {edge}, {off} mm away on the section's plane (cut at y = {y})");
                    on_edges += 1;
                }
                solidcraft_kernel::hlr::Source::Silhouette { face } => {
                    let read =
                        outline(&s, section, "Bush", face, &[], at).unwrap_or_else(|| panic!("{at:?} names face {face}, no cylinder of the part"));
                    let c = read.seen.cylinder;
                    let on = c.origin + read.way * c.radius;
                    let (on, along) = (Vec3::new(on.x, 0.0, on.z), Vec3::new(c.axis.x, 0.0, c.axis.z) * 100.0);
                    let off = model.dist_to_segment(on - along, on + along);
                    assert!(off < 0.6, "{at:?} names the outline of face {face}, {off} mm away on the section's plane (cut at y = {y})");
                    on_outlines += 1;
                }
            }
        }
    }
    // Off the axis every outline is behind the cut face: only the cut through the axis shows them.
    assert!(on_edges > 20 && (y != 0.0 || on_outlines > 20), "cut at y = {y}: {on_edges} edges and {on_outlines} outlines clicked");
}

/// A section's lines are named on the part once per cut, as the cut is made, never per pick
/// (#33758): once the view is drawn, a hundred picks over it, with and without drawing, read the
/// cut's history no more.
#[test]
fn a_sections_part_names_are_read_once_per_cut_not_per_pick() {
    let (mut s, _, sheet) = sectioned_bush();
    assert!(crate::drawing_scene::line_at(&mut s, sheet, Vec2::new(274.0, 155.0), 0.5).unwrap().is_some());
    assert!(crate::drawing_view::part_names_made::take() >= 1, "the cut was named");
    for i in 0..50 {
        let at = Vec2::new(250.0 + 1.2 * f64::from(i), 155.0);
        crate::drawing_scene::line_at(&mut s, sheet, at, 0.5).unwrap();
        crate::drawing_scene::line_shown_at(&mut s, sheet, at, 0.5).unwrap();
    }
    assert_eq!(crate::drawing_view::part_names_made::take(), 0, "no pick read it again");
}

/// A step: the 80 x 40 x 30 box with a 40 x 40 x 30 block joined on top of its left half, as in
/// `an_l_shapes_inner_edges_take_the_open_side`. From the front at 1:1 its outline (x 0 to 80, z 0 to
/// 60) has its middle on the view's centre (200, 150), so a point (x, z) is at (160 + x, 120 + z): the
/// riser from (200, 150) to (200, 180), the base's top edge from (200, 150) to (240, 150) and the
/// block's top edge from (160, 180) to (200, 180).
fn step() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 30, "corner": [0, 0, 30], "operation": "join", "targets": ["Box"]}));
    s
}

/// Each of `reply`'s extension lines from its start, lowest first.
fn extensions_by_height(reply: &Value) -> Vec<Vec<Vec2>> {
    let mut lines = layout_lines(reply, "extension_lines");
    lines.sort_by(|a, b| a[0].y.total_cmp(&b[0].y));
    lines
}

/// #32542: a single-edge pick of the step's riser starts its extension lines where a pick between
/// corners does, each a gap past the outer end of the visible edge it is in line with, so none runs
/// along the base's top edge. With the line through x 260, right of the part: the lower extension line
/// starts a gap past the base edge's right end (241, 150), the upper one a gap past the riser's top
/// corner (201, 180); the riser's length and the linear between the base edge's right end and the
/// riser's top, vertical, draw the same extension lines. With the line through x 140, left of it: the
/// lower one starts a gap past the base edge's left end (199, 150) and the upper one a gap past the top
/// edge's left end (159, 180), for both picks.
#[test]
fn a_single_edge_length_on_a_step_starts_its_extension_lines_where_the_two_edge_pick_does() {
    let (mut s, view) = drawn_from_the_front(step());
    let v = ids::encode(view);
    let riser = json!({"length": {"edge": [40, 0, 45]}});
    let corners = json!({"linear": {"a": [80, 0, 30], "b": [40, 0, 60], "direction": "vertical"}});
    for (x, lower, upper) in [(260.0, 241.0, 201.0), (140.0, 199.0, 159.0)] {
        let through = json!([x, 165.0]);
        let by_edge = run(&mut s, ADD, json!({"view": v, "kind": riser, "line_through_mm": through}));
        let by_corners = run(&mut s, ADD, json!({"view": v, "kind": corners, "line_through_mm": through}));
        reads(&by_edge, 30.0, "30.00");
        reads(&by_corners, 30.0, "30.00");
        let (edge, two) = (extensions_by_height(&by_edge), extensions_by_height(&by_corners));
        assert!(edge.len() == 2 && two.len() == 2, "{by_edge} {by_corners}");
        for (one, other) in edge.iter().zip(&two) {
            assert!(same_points(one, other, 1e-9), "line through x {x}: {edge:?} and {two:?}");
        }
        let starts = [edge[0][0], edge[1][0]];
        assert!(same_points(&starts, &[Vec2::new(lower, 150.0), Vec2::new(upper, 180.0)], 1e-9), "line through x {x}: {edge:?}");
    }
}

/// An end with no visible edge in line keeps the start it had: the box's top right edge chamfered
/// 10 (front view at 1:1: x 0 to 80 and z 0 to 30 on (200, 150), so (x, z) at (160 + x, 135 + z)), and
/// its top edge's length (x 0 to 70) with its line above. Its right end meets the chamfer's slanted line,
/// not one in line, so its extension line starts a gap above the corner (230, 166); its left end's side
/// edge runs down, away from the line, so its starts a gap above that corner (160, 166).
#[test]
fn an_extension_from_an_end_with_no_edge_in_line_is_unchanged() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[80, 20, 30]], "distance": 10, "body": "Box"}));
    let (mut s, view) = drawn_from_the_front(s);
    let top = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"length": {"edge": [35, 0, 30]}}, "line_through_mm": [200.0, 180.0]}));
    reads(&top, 70.0, "70.00");
    let mut starts: Vec<Vec2> = layout_lines(&top, "extension_lines").iter().map(|line| line[0]).collect();
    starts.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(same_points(&starts, &[Vec2::new(160.0, 166.0), Vec2::new(230.0, 166.0)], 1e-9), "{top}");
}

/// #44296's part: a 60 x 40 plate with its corners rounded, from above at 3:2 on (90, 130), its width
/// between its side faces with its line above. The top of the view is at y 160. With R10 the sides end at
/// y 145 and the round (15 on paper) is 1 mm aside sqrt(15² - 14²) = 5.385 further up, so each line starts at
/// 151.385; with R0.76 (1.14 on paper) at 158.86 + sqrt(1.14² - 0.14²) + 1 = 160.991, a gap above the view.
#[test]
fn a_width_between_rounded_corners_starts_its_extension_lines_past_the_rounds() {
    for (radius, y) in [(10.0, 146.0 + 29.0_f64.sqrt()), (0.76, 159.86 + (1.14_f64 * 1.14 - 0.14 * 0.14).sqrt())] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
        run(&mut s, "solid.fillet", json!({"edges": [[60, 0, 5], [60, 40, 5], [0, 0, 5], [0, 40, 5]], "radius": radius}));
        run(&mut s, "drawing.create", json!({"name": "D", "template": "iso-a4-part", "first_sheet_name": "S"}));
        run(&mut s, "drawing.view.base", json!({"sheet": "S", "view": "top", "scale": "3:2", "position_mm": [90, 130]}));
        let faces = json!({"faces": {"a": [0, 20, 5], "b": [60, 20, 5], "direction": "horizontal"}});
        let width = run(&mut s, ADD, json!({"view": "Top", "kind": faces, "offset_mm": 30}));
        let mut starts: Vec<Vec2> = layout_lines(&width, "extension_lines").iter().map(|line| line[0]).collect();
        starts.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(same_points(&starts, &[Vec2::new(45.0, y), Vec2::new(135.0, y)], 1e-6), "R{radius}: {width}");
    }
}

/// Both ends on edges in line: a slot's floor (the 60 x 40 x 40 block of
/// `a_slots_floor_and_walls_take_the_open_side`, from the front at 1:1 on (200, 150), so (x, z) at
/// (170 + x, 130 + z)), its length with its line above the block. Each extension line starts a gap past
/// the top of the wall above its end (y 171), not at the floor (y 141).
#[test]
fn both_ends_on_in_line_edges_start_past_both_outer_ends() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 40, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 50, "height": 35, "corner": [20, -5, 10], "operation": "cut", "targets": ["Block"]}));
    let (mut s, view) = drawn_from_the_front(s);
    let floor = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"length": {"edge": [30, 0, 10]}}, "line_through_mm": [200.0, 180.0]}));
    reads(&floor, 20.0, "20.00");
    let mut starts: Vec<Vec2> = layout_lines(&floor, "extension_lines").iter().map(|line| line[0]).collect();
    starts.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(same_points(&starts, &[Vec2::new(190.0, 171.0), Vec2::new(210.0, 171.0)], 1e-9), "{floor}");
}

/// Inspect lays a length that reaches past an edge out as the sheet draws it: each of the step riser's
/// extension lines, as inspect answers before the sheet is drawn, is one of its group's strokes, the
/// lower one starting past the base's top edge.
#[test]
fn a_reaching_length_inspects_where_the_sheet_draws_it() {
    let (mut s, view) = drawn_from_the_front(step());
    let added = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": {"length": {"edge": [40, 0, 45]}}, "line_through_mm": [260.0, 165.0]}));
    let read = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    let lines = extensions_by_height(&read);
    assert!(lines.len() == 2 && lines[0][0].dist(Vec2::new(241.0, 150.0)) < 1e-9, "{read}");
    let (strokes, ..) = drawn_parts(&sheet_now(&s), &added);
    for line in &lines {
        assert!(strokes.contains(line), "{line:?} isn't drawn: {strokes:?}");
    }
}

/// The rule reads the lines each view draws: in a full section of the step (cut along Y = 20 from its
/// top view, looking toward +Y, so it shows the step as the front view does) the riser's length, its line
/// right of the part, starts its lower extension line past the cut base edge's outer end, 40 further
/// right than its upper one. In a 1:1 detail of the riser's foot whose rectangle cuts the base's top
/// edge 25 right of the riser, the lower one starts past the detail's drawn edge, 25 further right.
#[test]
fn a_section_and_a_detail_view_reach_past_their_visible_edges() {
    let mut s = step();
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let base = |s: &mut Session, view: &str, at: [f64; 2]| {
        run(s, "drawing.view.base", json!({"sheet": sheet, "view": view, "scale": "1:1", "position_mm": at}))["view"].clone()
    };
    let top = base(&mut s, "top", [100.0, 230.0]);
    let front = base(&mut s, "front", [100.0, 120.0]);
    let cut =
        json!({"parent": top, "line": {"kind": "full", "points": [[-10.0, 20.0], [110.0, 20.0]], "arrows": "left"}, "place": {"at": [280.0, 145.0]}});
    let section = run(&mut s, "drawing.view.section", cut)["view"].clone();
    // The front view's riser foot is at (100, 120): the rectangle holds the riser and 25 of the base edge.
    let region = json!({"parent": front, "boundary_mm": {"rectangle": {"min": [85.0, 110.0], "max": [125.0, 155.0]}}, "scale": "1:1"});
    let detail = run(&mut s, "drawing.view.detail", region)["view"].clone();
    for (view, offset, reach) in [(section, -60.0, 40.0), (detail, -40.0, 25.0)] {
        let added = run(&mut s, ADD, json!({"view": view, "kind": {"length": {"edge": [40, 0, 45]}}, "offset_mm": offset}));
        reads(&added, 30.0, "30.00");
        let lines = extensions_by_height(&added);
        assert_eq!(lines.len(), 2, "{added}");
        let (lower, upper) = (lines[0][0], lines[1][0]);
        assert!((lower.x - upper.x - reach).abs() < 1e-6 && (upper.y - lower.y - 30.0).abs() < 1e-6, "{view}: {lower:?} {upper:?}");
    }
}

/// A chain and a baseline set start each point's extension line past the visible edge in line with
/// it, as a length does: up the step from its bottom left corner (160, 120) to the base edge's right
/// end (240, 150) and the riser's top (200, 180), vertical, their lines right of the part (through
/// x 260). The bottom corner's starts a gap past the bottom edge's right end (241, 120), not off the
/// corner (161, 120); the base edge's end has nothing in line on its right (241, 150); the riser's top
/// starts past its own corner (201, 180), the top edge running away from the line. The baseline's
/// origin is the bottom corner, its targets the other two.
#[test]
fn a_chain_and_a_baseline_on_a_step_start_each_extension_past_its_in_line_edge() {
    let (mut s, view) = drawn_from_the_front(step());
    let v = ids::encode(view);
    let chain = json!({"chain": {"points": [[0, 0, 0], [80, 0, 30], [40, 0, 60]], "direction": "vertical"}});
    let baseline = json!({"baseline": {"origin": [0, 0, 0], "targets": [[80, 0, 30], [40, 0, 60]], "direction": "vertical"}});
    let want = [Vec2::new(241.0, 120.0), Vec2::new(241.0, 150.0), Vec2::new(201.0, 180.0)];
    for kind in [chain, baseline] {
        let added = run(&mut s, ADD, json!({"view": v, "kind": kind, "line_through_mm": [260.0, 150.0]}));
        assert_eq!(added["status"].as_str(), Some("ok"), "{added}");
        let starts: Vec<Vec2> = extensions_by_height(&added).iter().map(|line| line[0]).collect();
        assert!(same_points(&starts, &want, 1e-9), "{kind}: {starts:?}");
    }
}

/// Each of `reply`'s extension lines' starts, leftmost first.
fn extension_starts_by_x(reply: &Value) -> Vec<Vec2> {
    let mut starts: Vec<Vec2> = layout_lines(reply, "extension_lines").iter().map(|line| line[0]).collect();
    starts.sort_by(|a, b| a.x.total_cmp(&b.x));
    starts
}

/// An end attached to a point two bodies share takes the one its view draws, as `add` does (#24290,
/// #32542): the section hides the rod, so [15, 0, 0] is where the tube's bore crosses the cut, and
/// the dimension from the tube's outside reads its wall, 15.
#[test]
fn attach_takes_the_corner_of_the_body_its_view_draws() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 60, "height": 40, "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "operation": "cut", "targets": ["Tube"]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "operation": "new", "body_name": "Rod"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"].clone();
    let line = json!({"kind": "full", "points": [[-40.0, 0.0], [40.0, 0.0]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    run(&mut s, "drawing.view.edit", json!({"view": section, "set": {"hide_bodies": [{"path": [], "body": "Rod"}]}}));
    let added = run(&mut s, ADD, linear(&section, [30.0, 0.0, 0.0], [-30.0, 0.0, 0.0], "horizontal"));
    let attached = run(&mut s, ATTACH, json!({"dimension": added["dimension"], "slot": "b", "pick": {"corner": [15, 0, 0]}}));
    assert_eq!(attached["record"]["kind"]["linear"]["b"]["crossing"]["edge"]["body"], json!("Tube"), "{attached}");
    assert!((attached["value"].as_f64().unwrap() - 15.0).abs() < 1e-9, "{attached}");
}

/// #32542: attach moves one end of a dimension that reads onto another corner, as one undo step,
/// keeping its id, view, offset, text place and decimals. On the step ([`step`]), a horizontal linear
/// from the bottom left corner (160, 120) to the riser's foot (200, 150), its line above the part,
/// reads 40, its extension lines starting past the outline's left side (160, 181) and past the riser
/// (200, 181). Its end `b` attached to the base edge's far corner (240, 150) reads 80, and that end's
/// extension line starts a gap above the corner (240, 151): none runs along the riser or the base's
/// top edge. Undone, the drawing is as it was; redone, as the attach left it.
#[test]
fn attach_moves_one_end_to_another_corner_in_one_undo_step() {
    let (mut s, view) = drawn_from_the_front(step());
    let kind = json!({"linear": {"a": [0, 0, 0], "b": [40, 0, 30], "direction": "horizontal"}});
    let added = run(&mut s, ADD, json!({"view": ids::encode(view), "kind": kind, "line_through_mm": [200.0, 200.0], "decimals": 1}));
    reads(&added, 40.0, "40.0");
    assert!(same_points(&extension_starts_by_x(&added), &[Vec2::new(160.0, 181.0), Vec2::new(200.0, 181.0)], 1e-9), "{added}");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let steps = s.undo.len();
    let attached = run(&mut s, ATTACH, json!({"dimension": added["dimension"], "slot": "b", "pick": {"corner": [80, 0, 30]}}));
    reads(&attached, 80.0, "80.0");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!((&attached["dimension"], &attached["view"]), (&added["dimension"], &added["view"]));
    let (was, now) = (&added["record"], &attached["record"]);
    for field in ["offset_mm", "text", "decimals"] {
        assert_eq!(was[field], now[field], "{field} stays");
    }
    assert_eq!(was["kind"]["linear"]["a"], now["kind"]["linear"]["a"], "end `a` stays");
    assert_ne!(was["kind"]["linear"]["b"], now["kind"]["linear"]["b"], "end `b` moved");
    assert!(same_points(&extension_starts_by_x(&attached), &[Vec2::new(160.0, 181.0), Vec2::new(240.0, 151.0)], 1e-9), "{attached}");
    let after = s.drawing("test").unwrap().to_json().unwrap();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), after);
}

/// An attach that doesn't fit is refused in add's words, and the drawing and its undo steps stay as
/// they were: both ends on one point, a pick of another kind than the slot's reference, a slot the
/// dimension hasn't got, a length's end given an edge, a pick that names nothing, a dimension the
/// drawing hasn't got, and unknown keys.
#[test]
fn attach_refuses_both_ends_on_one_point() {
    let (mut s, view) = front_view();
    let linear = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0]}}))["dimension"].clone();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let call = |dimension: &Value, slot: Value, pick: Value| json!({"dimension": dimension, "slot": slot, "pick": pick});
    let cases = [
        (call(&linear, json!("b"), json!({"corner": [0, 0, 0]})), "a segment or edge has no length"),
        (call(&linear, json!("a"), json!({"edge": [40, 0, 30]})), "this reference is a corner: give {corner: …}"),
        (call(&linear, json!("edge"), json!({"corner": [80, 0, 30]})), "slots are `a` and `b`, its corners"),
        (call(&length, json!("edge"), json!({"corner": [80, 0, 30]})), "this reference is an edge: give {edge: …}"),
        (call(&length, json!("a"), json!({"edge": [40, 0, 0]})), "a length's ends `a` and `b` take {corner: …}"),
        (call(&length, json!("edge"), json!({"edge": [40, 20, 15]})), "no edge at [40, 20, 15]"),
        (call(&json!(ids::encode(99)), json!("a"), json!({"corner": [0, 0, 0]})), "the drawing has no dimension"),
        (json!({"dimension": linear, "slot": "a", "pick": {"corner": [0, 0, 30]}, "set": {}}), "unknown field `set`"),
    ];
    for (p, why) in cases {
        let e = s.execute(ATTACH, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps));
}

/// #32542 Q3: a corner given for one end of a length makes it a linear dimension from the length's
/// other end, measuring the way the length did, in one undo step with its id and place kept. The box's
/// top front edge's length is aligned, so it measures along the view's x. Given the bottom right corner
/// (80, 0, 0) for one end: with the left end kept, it reads 80 along x, though the two corners are not
/// level; with the right end kept, the two corners line up across x, so it is refused as reading 0.
#[test]
fn attach_turns_a_length_into_a_linear_along_its_old_direction() {
    let (mut s, view) = front_view();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}));
    let id = length["dimension"].clone();
    let p = |slot: &str| json!({"dimension": id, "slot": slot, "pick": {"corner": [80, 0, 0]}});
    let tried = ["a", "b"].map(|slot| s.scratch().execute(ATTACH, &p(slot)).map(drop).map_err(|e| e.to_string()));
    let slot = match &tried {
        [Ok(()), Err(e)] if e.contains("would read 0") => "a",
        [Err(e), Ok(())] if e.contains("would read 0") => "b",
        other => panic!("one end keeps the top left corner, the other the top right: {other:?}"),
    };
    let steps = s.undo.len();
    let linear = run(&mut s, ATTACH, p(slot));
    reads(&linear, 80.0, "80.00");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!(linear["dimension"], id);
    for field in ["offset_mm", "text", "decimals"] {
        assert_eq!(linear["record"][field], length["record"][field], "{field} stays");
    }
    let record: Dimension = serde_json::from_value(linear["record"].clone()).unwrap();
    let DimensionKind::Linear { direction: LinearDirection::Along(along), reading: Reading::Projected, .. } = record.kind else {
        panic!("a linear dimension along the length's line: {linear}")
    };
    assert!(along.y.abs() < 1e-9 && along.x.abs() > 1.0, "{linear}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": id}))["record"], length["record"], "undone, the length again");
}

/// A dry run of attach answers what the attach made next answers, and changes nothing: not the
/// drawing, its undo steps or whether it needs saving. The box's bottom corners, the right one moved to
/// the top right corner: 85.44 aligned.
#[test]
fn attach_dry_run_changes_nothing() {
    let (mut s, view) = front_view();
    let id = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0]}}))["dimension"].clone();
    let p = json!({"dimension": id, "slot": "b", "pick": {"corner": [80, 0, 30]}});
    let before = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len(), s.is_dirty());
    let mut dry = p.clone();
    dry["dry_run"] = json!(true);
    let mut answered = run(&mut s, ATTACH, dry);
    assert_eq!(answered.as_object_mut().and_then(|o| o.remove("dry_run")), Some(json!(true)), "{answered}");
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len(), s.is_dirty()), before);
    let attached = run(&mut s, ATTACH, p);
    assert!(attached.get("dry_run").is_none(), "{attached}");
    assert_eq!(answered, attached);
    reads(&attached, 7300f64.sqrt(), "85.44");
}

/// A hostile value in each place of attach's parameters, at every depth (the slot, the pick's kind,
/// its corner's edges and path, an intersection's lines, `dry_run`): never a panic, and the drawing
/// keeps its rules.
#[test]
fn hostile_attach_params_never_panic() {
    let (mut s, view) = front_view();
    let linear = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0]}}))["dimension"].clone();
    let length = add(&mut s, view, json!({"length": {"edge": [40, 0, 30]}}))["dimension"].clone();
    let chain = add(&mut s, view, json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}))["dimension"].clone();
    let corner = json!({"edges": [{"body": "Box", "index": 0}, {"point": [0, 0, 15]}], "path": [1]});
    let calls = [
        json!({"dimension": linear, "slot": "b", "pick": {"corner": corner}, "dry_run": true}),
        json!({"dimension": length, "slot": "a", "pick": {"corner": [80, 0, 0]}}),
        json!({"dimension": length, "slot": "edge", "pick": {"edge": {"body": "Box", "index": 0, "path": [1]}}}),
        json!({"dimension": chain, "slot": 1, "pick": {"corner": {"intersection": {"a": {"edge": [40, 0, 30]}, "b": {"axis": [0, 0, 15]}}}}}),
    ];
    let mut values = crate::tests::hostile_values();
    values.extend([json!({"body": "Box", "index": u64::MAX}), json!({"edges": []}), json!([1e308, 0, 0]), json!("x".repeat(600)), json!(63)]);
    let mut internal = Vec::new();
    for template in calls {
        let mut at = Vec::new();
        places(&template, String::new(), &mut at);
        for (place, value) in at.iter().flat_map(|place| values.iter().map(move |value| (place, value))) {
            let mut p = template.clone();
            if let Some(slot) = p.pointer_mut(place) {
                *slot = value.clone();
            }
            let mut copy = s.scratch();
            if let Err(crate::EngineError::Internal(_, msg)) = copy.execute(ATTACH, &p) {
                internal.push(format!("{p}: {msg}"));
            }
            copy.doc.drawings.iter().for_each(|d| d.validate().unwrap());
        }
    }
    assert!(internal.is_empty(), "attach panicked:\n{}", internal.join("\n"));
}

/// #32542 F9: a corner can be the middle of a straight edge, `{midpoint: an edge}`, saved by the
/// edge's name as a corner of one edge with `end_of_first: midpoint`. On the box's front view a
/// horizontal linear from the bottom left corner to the middle of the top front edge reads 40; its end
/// `b` attached onto the middle of the right front edge reads 80, in one undo step. The middle of a
/// cylinder's rim is refused (a round edge has no straight middle), and so are a midpoint given beside
/// another way to name a point and a midpoint's edge with a path of its own (it is on the corner's
/// body), the drawing unchanged.
#[test]
fn a_dimension_measures_to_an_edges_midpoint_and_an_end_attaches_onto_one() {
    let (mut s, view) = front_view();
    let added = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": {"midpoint": [40, 0, 30]}, "direction": "horizontal"}}));
    reads(&added, 40.0, "40.00");
    let b = &added["record"]["kind"]["linear"]["b"];
    assert_eq!((b["end_of_first"].as_str(), b["edges"].as_array().map(Vec::len)), (Some("midpoint"), Some(1)), "{added}");
    let steps = s.undo.len();
    let attached = run(&mut s, ATTACH, json!({"dimension": added["dimension"], "slot": "b", "pick": {"corner": {"midpoint": [80, 0, 15]}}}));
    reads(&attached, 80.0, "80.00");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let before = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    for b in [json!({"midpoint": [40, 0, 30], "point": [0, 0, 30]}), json!({"midpoint": {"point": [40, 0, 30], "path": [1]}})] {
        let p = json!({"view": ids::encode(view), "kind": {"linear": {"a": [0, 0, 0], "b": b}}});
        assert!(s.execute(ADD, &p).is_err(), "accepted: {p}");
    }
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), before);

    let mut shaft = Session::default();
    run(&mut shaft, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "X", "body_name": "Shaft"}));
    let (mut shaft, view) = drawn_from_the_front(shaft);
    let rim = json!({"midpoint": [0.0, 7.0710678118654755, 7.0710678118654755]});
    let e = refused(&mut shaft, json!({"view": ids::encode(view), "kind": {"linear": {"a": rim, "b": [20, 0, 10]}}}));
    assert!(e.contains("isn't straight"), "{e}");
}

/// #39050: the straight sides of a loft's slot sections are splines in the model, and every
/// reference that takes a straight edge takes them. On a loft from a slot 51 by 44 to one 66 by 10 at
/// 103, seen from the top: between the middles of the upper slot's two sides, 10, and of the lower
/// one's, 44; from the corner of a block at (50, -20, 103) to where its edge along Y meets the line
/// of the upper slot's side at y = 5, 25; and an auxiliary view folds along that side. A round end
/// is still no straight edge.
#[test]
fn a_lofts_straight_spline_edges_are_straight_edges() {
    let mut s = Session::default();
    for (name, z, half, width) in [("Bottom", 0.0, 25.5, 44.0), ("Top", 103.0, 33.0, 10.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.slot.overall", json!({"p0": [-half, 0], "p1": [half, 0], "width": width}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom"}, {"sketch": "Top"}]}));
    run(&mut s, "solid.box", json!({"corner": [50, -20, 93], "length": 10, "width": 40, "height": 10, "body_name": "Block"}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    for (z, y, value, text) in [(103.0, 5.0, 10.0, "10.00"), (0.0, 22.0, 44.0, "44.00")] {
        let middles = json!({"linear": {"a": {"midpoint": [0, y, z]}, "b": {"midpoint": [0, -y, z]}, "direction": "vertical"}});
        reads(&add(&mut s, view, middles), value, text);
    }
    let sharp = json!({"intersection": {"a": {"edge": [0, 5, 103]}, "b": {"edge": [50, 0, 103]}}});
    reads(&add(&mut s, view, json!({"linear": {"a": [50, -20, 103], "b": sharp, "direction": "vertical"}})), 25.0, "25.00");
    run(&mut s, "drawing.view.auxiliary", json!({"parent": ids::encode(view), "edge": [0, 5, 103]}));

    let round = json!({"linear": {"a": {"midpoint": [33, 0, 103]}, "b": [50, -20, 103], "direction": "vertical"}});
    let e = refused(&mut s, json!({"view": ids::encode(view), "kind": round}));
    assert!(e.contains("isn't straight"), "{e}");
}

/// #32542 Q1: `drawing.dimension_spacing.set`. With no offset it changes nothing, adds no undo step and
/// answers the default, the 10 mm a new dimension has always taken. Set to 14 mm, in one undo step, a
/// new dimension given no offset is placed 14 mm from what it measures, on the side it takes by
/// itself, and one already placed keeps its 10 mm. Undo puts the spacing back; set back to 10 the
/// drawing keeps none. An offset that is 0, negative, longer than a sheet or not a number, and a key
/// the spacing doesn't have, are refused with nothing changed.
#[test]
fn the_drawings_dimension_spacing_places_new_dimensions_and_keeps_placed_ones() {
    let (mut s, view) = front_view();
    let saved = |s: &Session| (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let first = add(&mut s, view, json!({"linear": {"a": [0, 0, 0], "b": [80, 0, 0], "direction": "horizontal"}}));
    assert_eq!(first["record"]["offset_mm"], json!(-10.0), "below the bottom edge: {first}");
    let before = saved(&s);
    let read = s.execute(SPACING, &json!({})).unwrap();
    assert_eq!(
        (read["spacing"].clone(), read["own"].clone(), read["changed"].clone()),
        (json!({"offset_mm": 10.0}), json!(false), json!([])),
        "{read}"
    );
    assert_eq!(saved(&s), before, "no change, no undo step");

    let set = s.execute(SPACING, &json!({"offset_mm": 14})).unwrap();
    assert_eq!((set["changed"].clone(), set["own"].clone(), s.undo.len()), (json!(["offset_mm"]), json!(true), before.1 + 1), "{set}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s).0, before.0, "undo puts the spacing back");
    run(&mut s, "edit.redo", json!({}));
    let second = add(&mut s, view, json!({"linear": {"a": [0, 0, 30], "b": [80, 0, 30], "direction": "horizontal"}}));
    assert_eq!(second["record"]["offset_mm"], json!(14.0), "above the top edge: {second}");
    // Each read by its own id: the drawing's list isn't kept in the order the dimensions were added.
    let offset = |added: &Value| {
        let id = ids::decode(added["dimension"].as_str().unwrap()).unwrap();
        s.drawing("test").unwrap().dimension(id).unwrap().offset_mm
    };
    assert_eq!([offset(&first), offset(&second)], [-10.0, 14.0], "the first keeps its offset");

    for params in [json!({"offset_mm": 0}), json!({"offset_mm": -1}), json!({"offset_mm": 1e9}), json!({"offset_mm": "wide"}), json!({"gap_mm": 1})] {
        let unchanged = saved(&s);
        assert!(s.execute(SPACING, &params).is_err(), "accepted: {params}");
        assert_eq!(saved(&s), unchanged, "{params}");
    }
    let back = s.execute(SPACING, &json!({"offset_mm": 10})).unwrap();
    assert_eq!((back["own"].clone(), s.drawing("test").unwrap().dimension_spacing), (json!(false), None), "{back}");
}

/// A linear dimension between two face-on holes with centre marks starts each extension line
/// 1.0 mm past the end of that hole's centre mark (radius + overshoot + gap) rather than from the
/// centre of the hole.
#[test]
fn hole_centre_mark_linear_dimension_extension_lines_start_past_mark_end() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 6, "corner": [-50, -30, 0], "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [-20, 0, 6], "direction": [0, 0, -1], "diameter": 8, "targets": ["Plate"]}));
    run(&mut s, "solid.hole", json!({"position": [20, 0, 6], "direction": [0, 0, -1], "diameter": 12, "targets": ["Plate"]}));
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [200, 150]}));
    let (rim_a, rim_b) = {
        let state = s.model.state();
        let mesh = state.body("Plate").unwrap().mesh();
        let at_xy = |cx: f64, r: f64| {
            mesh.edges
                .iter()
                .position(|l| !l.is_empty() && l.iter().all(|p| (p.z - 6.0).abs() < 1e-4 && (cad_geom::det::hypot(p.x - cx, p.y) - r).abs() < 1e-3))
                .unwrap()
        };
        (at_xy(-20.0, 4.0), at_xy(20.0, 6.0))
    };
    run(&mut s, "drawing.center_mark.add", json!({"view": view["view"], "edge": {"body": "Plate", "index": rim_a}, "overshoot_mm": 2.0}));
    run(&mut s, "drawing.center_mark.add", json!({"view": view["view"], "edge": {"body": "Plate", "index": rim_b}, "overshoot_mm": 2.0}));
    let kind = json!({
        "linear": {
            "a": {"centre": {"body": "Plate", "index": rim_a}},
            "b": {"centre": {"body": "Plate", "index": rim_b}},
            "direction": "horizontal"
        }
    });
    let added = run(&mut s, ADD, json!({"view": view["view"], "kind": kind, "line_through_mm": [200, 195]}));
    reads(&added, 40.0, "40.00");

    // Inspect lays out the dimension via `alone_on_sheet` (with `view_shape_now` centre strokes).
    let inspected = run(&mut s, INSPECT, json!({"dimension": added["dimension"]}));
    let exts: Vec<[f64; 2]> = inspected["layout"]["extension_lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let p = l[0].as_array().unwrap();
            [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]
        })
        .collect();
    assert_eq!(exts.len(), 2, "two extension lines: {inspected}");
    // Left hole: R4 + 2 mm overshoot + 1 mm gap = 7 mm above view centre (150 -> 157).
    // Right hole: R6 + 2 mm overshoot + 1 mm gap = 9 mm above view centre (150 -> 159).
    assert!((exts[0][1] - 157.0).abs() < 1e-4, "left hole ext start {:?}", exts[0]);
    assert!((exts[1][1] - 159.0).abs() < 1e-4, "right hole ext start {:?}", exts[1]);
}

/// A linear dimension between a hole centre and a parallel straight edge (or between two parallel
/// straight edges) anchored at the edge's far corner starts its extension line 1.0 mm past the
/// nearest end of that edge instead of running back over the edge.
#[test]
fn linear_dimension_between_hole_and_edge_picks_nearest_edge_end() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 20, "height": 6, "corner": [-60, -10, 0], "body_name": "Bar"}));
    run(&mut s, "solid.hole", json!({"position": [45, 0, 6], "direction": [0, 0, -1], "diameter": 8, "targets": ["Bar"]}));
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [200, 150]}));
    let hole_rim = {
        let state = s.model.state();
        let mesh = state.body("Bar").unwrap().mesh();
        mesh.edges
            .iter()
            .position(|l| !l.is_empty() && l.iter().all(|p| (p.z - 6.0).abs() < 1e-4 && (cad_geom::det::hypot(p.x - 45.0, p.y) - 4.0).abs() < 1e-3))
            .unwrap()
    };
    run(&mut s, "drawing.center_mark.add", json!({"view": view["view"], "edge": {"body": "Bar", "index": hole_rim}, "overshoot_mm": 2.0}));

    // Anchor the top edge via its FAR (left) corner [-60, 10, 6], as Picked::end does when the
    // edge's first vertex is on the left, while placing the vertical dimension on the RIGHT side
    // at x = 270 (10 mm right of the bar's right end at x = 260).
    let kind = json!({
        "linear": {
            "a": {"centre": {"body": "Bar", "index": hole_rim}},
            "b": [-60, 10, 6],
            "direction": "vertical"
        }
    });
    let on_right = run(&mut s, ADD, json!({"view": view["view"], "kind": kind, "line_through_mm": [270, 155]}));
    reads(&on_right, 10.0, "10.00");
    let inspected_right = run(&mut s, INSPECT, json!({"dimension": on_right["dimension"]}));
    let exts_right: Vec<[f64; 2]> = inspected_right["layout"]["extension_lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| [l[0][0].as_f64().unwrap(), l[0][1].as_f64().unwrap()])
        .collect();
    assert_eq!(exts_right.len(), 2);
    // Hole centre mark ends at 200 + 45 + 4 + 2 = 251 -> extension starts at 252.0.
    // Top edge right end is at 200 + 60 = 260 -> extension starts at 261.0 (not 141.0!).
    assert!((exts_right[0][0] - 252.0).abs() < 1e-4, "hole ext on right {:?}", exts_right[0]);
    assert!((exts_right[1][0] - 261.0).abs() < 1e-4, "top edge ext on right {:?}", exts_right[1]);

    // Placed on the LEFT side at x = 130 (10 mm left of the bar's left end at x = 140), the top
    // edge's extension starts at 139.0 (1 mm left of its left end).
    let on_left = run(&mut s, ADD, json!({"view": view["view"], "kind": kind, "line_through_mm": [130, 155]}));
    reads(&on_left, 10.0, "10.00");
    let inspected_left = run(&mut s, INSPECT, json!({"dimension": on_left["dimension"]}));
    let exts_left: Vec<[f64; 2]> = inspected_left["layout"]["extension_lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| [l[0][0].as_f64().unwrap(), l[0][1].as_f64().unwrap()])
        .collect();
    assert_eq!(exts_left.len(), 2);
    assert!((exts_left[0][0] - 238.0).abs() < 1e-4, "hole ext on left {:?}", exts_left[0]);
    assert!((exts_left[1][0] - 139.0).abs() < 1e-4, "top edge ext on left {:?}", exts_left[1]);
}

/// The inclined hole of #33251: a shaft Ø40 x 60 along Z from the origin, called Shaft, and a hole
/// Ø6 through it, called Hole, whose axis runs at `tilt` (30°) above X in the XZ plane and crosses
/// the shaft's axis at z = 30: 60° to the shaft's axis. Seen from the front, both axes lie in the
/// view's plane.
fn inclined_hole() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "30 deg"}));
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [0, 0, 0], "axis": "Z", "body_name": "Shaft"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 80, "base": ["-40 mm * cos(tilt)", 0, "30 mm - 40 mm * sin(tilt)"],
        "axis": ["cos(tilt)", 0, "sin(tilt)"], "operation": "cut", "targets": ["Shaft"], "name": "Hole"}),
    );
    s
}

/// A point on the hole's wall and one on the shaft's, as `{axis}` picks their faces.
const HOLE_WALL: [f64; 3] = [0.0, 3.0, 30.0];
const SHAFT_WALL: [f64; 3] = [0.0, 20.0, 5.0];

/// An angle takes a cylinder's axis as a line (#33251): the hole's axis reads 60° to the shaft's,
/// 120° on its other side, 60° as a true angle; an edge beside an axis as angles always took one
/// (the shaft's top rim, seen edge-on, square to its axis). The edge is saved bare, as before, and
/// the axis by its face. It follows the model, the hole tilted to 45°, and reads the same once the
/// design is saved and opened again.
#[test]
fn an_angle_reads_between_a_holes_axis_and_a_shafts() {
    let (mut s, view) = drawn_from_the_front(inclined_hole());
    let drawing = s.drawing("test").unwrap().id;
    let (hole, shaft) = (json!({"axis": HOLE_WALL}), json!({"axis": SHAFT_WALL}));
    let between = add(&mut s, view, json!({"angle": {"a": hole, "b": shaft}}));
    reads(&between, 60.0, "60.00°");
    assert_eq!((between["exact"].as_bool(), between["foreshortened"].as_bool()), (Some(true), Some(false)), "{between}");
    reads(&add(&mut s, view, json!({"angle": {"a": hole, "b": shaft, "other_side": true}})), 120.0, "120.00°");
    reads(&add(&mut s, view, json!({"angle": {"a": hole, "b": shaft, "reading": "true"}})), 60.0, "60.00°");
    let rim = add(&mut s, view, json!({"angle": {"a": [20, 0, 60], "b": shaft}}));
    reads(&rim, 90.0, "90.00°");
    let saved = &rim["record"]["kind"]["angle"];
    assert!(saved["a"]["body"].as_str() == Some("Shaft") && saved["a"].get("axis").is_none(), "{saved}");
    assert_eq!(saved["b"]["axis"]["body"], json!("Shaft"), "{saved}");
    // `{edge}` names an edge as an intersection's line does, the same edge.
    let wrapped = add(&mut s, view, json!({"angle": {"a": {"edge": [20, 0, 60]}, "b": shaft}}));
    assert_eq!(wrapped["record"]["kind"], rim["record"]["kind"]);

    let id = between["dimension"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "45 deg"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    reads(&run(&mut s, INSPECT, json!({"dimension": id})), 45.0, "45.00°");

    let mut opened = reopened(&mut s, drawing, "inclined-hole.solidcraft");
    reads(&run(&mut opened, INSPECT, json!({"dimension": id})), 45.0, "45.00°");

    // The shaft renamed: both axes follow it.
    in_the_model(&mut opened, "body.rename", json!({"body": "Shaft", "name": "Rod"}));
    let renamed = run(&mut opened, INSPECT, json!({"dimension": id}));
    reads(&renamed, 45.0, "45.00°");
    assert_eq!(renamed["record"]["kind"]["angle"]["a"]["axis"]["body"], json!("Rod"), "{renamed}");
    assert_eq!(renamed["record"]["kind"]["angle"]["b"]["axis"]["body"], json!("Rod"), "{renamed}");
}

/// An axis out of the view's plane reads as the view shows it, foreshortened, and as a true angle
/// in space: a hole at 60° to the shaft's axis, leaning towards the viewer, reads atan(0.75 / 0.5)
/// = 56.31° from the front and 60° true.
#[test]
fn an_axis_out_of_the_views_plane_reads_foreshortened() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [0, 0, 0], "axis": "Z", "body_name": "Shaft"}));
    // Its axis (0.75, √3/4, 0.5), a unit vector, through (0, 0, 30).
    let axis = [0.75, 3f64.sqrt() / 4.0, 0.5];
    let base = [-40.0 * axis[0], -40.0 * axis[1], 30.0 - 40.0 * axis[2]];
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 80, "base": base, "axis": axis, "operation": "cut", "targets": ["Shaft"]}));
    let (mut s, view) = drawn_from_the_front(s);
    // On the hole's wall: 3 from its axis at (0, 0, 30), square to it in the XZ plane.
    let across = [-0.5 / 0.75f64.det_hypot(0.5), 0.0, 0.75 / 0.75f64.det_hypot(0.5)];
    let wall = [3.0 * across[0], 3.0 * across[1], 30.0 + 3.0 * across[2]];
    let lines = json!({"a": {"axis": wall}, "b": {"axis": SHAFT_WALL}});
    let seen = add(&mut s, view, json!({"angle": lines}));
    let shown = 0.75f64.det_atan2(0.5).to_degrees();
    reads(&seen, shown, &format!("{shown:.2}°"));
    assert_eq!(seen["foreshortened"], json!(true), "{seen}");
    let mut true_lines = lines.clone();
    true_lines["reading"] = json!("true");
    let in_space = add(&mut s, view, json!({"angle": true_lines}));
    assert_eq!(in_space["text"], json!("60.00°"), "{in_space}");
    assert!((in_space["value"].as_f64().unwrap() - 60.0).abs() < 1e-9, "{in_space}");
}

/// An axis on a part placed in an assembly is found through its occurrence path: two pipes, each
/// its own component's, at 57.3° to each other.
#[test]
fn an_angle_takes_the_axis_of_a_placed_part() {
    let mut s = Session::default();
    let one = run(&mut s, "component.create", json!({"name": "Pipe1"}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 50, "base": [-70, 0, 0], "axis": "X", "body_name": "Pipe1"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let two = run(&mut s, "component.create", json!({"name": "Pipe2"}))["occurrence"].clone();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 60, "base": [20, 0, 0], "axis": "X", "body_name": "Pipe2"}));
    run(&mut s, "solid.move", json!({"bodies": ["Pipe2"], "axis": [0, 1, 0], "angle": -57.3}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (f1, f2) = (cylinder_face_index(&s, "Pipe1"), cylinder_face_index(&s, "Pipe2"));
    let (mut s, view) = drawn_from_the_front(s);
    let a = json!({"axis": {"body": "Pipe1", "index": f1, "path": [one]}});
    let b = json!({"axis": {"body": "Pipe2", "index": f2, "path": [two]}});
    let between = add(&mut s, view, json!({"angle": {"a": a, "b": b, "other_side": true}}));
    reads(&between, 180.0 - 57.3, "122.70°");
    assert_eq!(between["record"]["kind"]["angle"]["b"]["axis"]["path"], json!([two]), "{between}");
}

/// An axis the view looks along draws no line, so an angle to it is refused: the shaft's from the
/// top. A face with no axis is refused as an intersection's line is, and a line given as both an
/// edge and an axis is refused by its shape.
#[test]
fn an_angle_to_an_axis_the_view_cannot_draw_is_refused() {
    let (mut s, top) = drawn_from(inclined_hole(), NamedView::Top);
    let end_on = refused_alike(&mut s, &json!({"view": ids::encode(top), "kind": {"angle": {"a": {"axis": HOLE_WALL}, "b": {"axis": SHAFT_WALL}}}}));
    assert!(end_on.contains("looks along"), "{end_on}");
    let (mut s, view) = drawn_from_the_front(inclined_hole());
    let view = ids::encode(view);
    let flat = refused_alike(&mut s, &json!({"view": view, "kind": {"angle": {"a": {"axis": [0, 0, 60]}, "b": {"axis": SHAFT_WALL}}}}));
    assert!(flat.contains("has no axis"), "{flat}");
    let both = refused(&mut s, json!({"view": view, "kind": {"angle": {"a": {"axis": HOLE_WALL, "edge": [20, 0, 60]}, "b": {"axis": SHAFT_WALL}}}}));
    assert!(both.contains("a line is {edge: an edge} or {axis: a cylinder or cone face}"), "{both}");
    // An edge given wrongly gets an edge's own answer; a shape that is no line, the shapes a line takes.
    let shaft = json!({"axis": SHAFT_WALL});
    let index = refused(&mut s, json!({"view": view, "kind": {"angle": {"a": {"body": "Shaft", "index": -1}, "b": shaft}}}));
    assert!(index.contains("an edge's `index` is a whole number"), "{index}");
    let path = refused(&mut s, json!({"view": view, "kind": {"angle": {"a": {"body": "Shaft", "index": 0, "path": [0]}, "b": shaft}}}));
    assert!(path.contains("`path` is the ids of at most"), "{path}");
    let neither = refused(&mut s, json!({"view": view, "kind": {"angle": {"a": "the hole", "b": shaft}}}));
    assert!(neither.contains("an angle's line is an edge"), "{neither}");
    assert!(s.drawing("test").unwrap().dimensions.is_empty());
}

/// A cone's axis is a line too: a cone cut into the box, upright, square to its top front edge.
#[test]
fn an_angle_takes_a_cones_axis() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.cone", json!({"base": [40, 20, 5], "radius": 10, "height": 20, "operation": "cut", "targets": ["Box"]}));
    let (mut s, view) = drawn_from_the_front(s);
    // Halfway up, the cone's radius is 5.
    let wall = [40.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 20.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2, 15.0];
    reads(&add(&mut s, view, json!({"angle": {"a": {"axis": wall}, "b": [40, 0, 30]}})), 90.0, "90.00°");
}

/// An angle's axis lost with its hole is repaired by a face of the new one, and only by a face: an
/// edge goes to an edge's line.
#[test]
fn a_lost_axis_of_an_angle_is_repaired_by_a_face() {
    let (mut s, view) = drawn_from_the_front(inclined_hole());
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let id = add(&mut s, view, json!({"angle": {"a": {"axis": HOLE_WALL}, "b": {"axis": SHAFT_WALL}}}))["dimension"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 80, "base": ["-40 mm * cos(tilt)", 0, "30 mm - 40 mm * sin(tilt)"],
        "axis": ["cos(tilt)", 0, "sin(tilt)"], "operation": "cut", "targets": ["Shaft"], "name": "Again"}),
    );
    run(&mut s, "drawing.open", drawing);
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": id}))["status"], "lost");
    let edge = s.execute(REPAIR, &json!({"dimension": id, "slot": "a", "pick": {"edge": [20, 0, 60]}})).unwrap_err().to_string();
    assert!(edge.contains("this reference is an axis"), "{edge}");
    let flat = s.execute(REPAIR, &json!({"dimension": id, "slot": "a", "pick": {"face": [0, 0, 60]}})).unwrap_err().to_string();
    assert!(flat.contains("has no axis"), "{flat}");
    let repaired = run(&mut s, REPAIR, json!({"dimension": id, "slot": "a", "pick": {"face": HOLE_WALL}}));
    reads(&repaired, 60.0, "60.00°");
}

/// A tube Ø60 x 40 with a Ø30 bore, the bore's top edge chamfered 4 mm, drawn from the top, and a
/// full section of it along y = `cut_y` of the top view (#24290): the session, the top view's id
/// and the section's.
fn sectioned_tube(cut_y: f64) -> (Session, Value, Value) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 60, "height": 40}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[-15, 0, 40]], "distance": 4}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"].clone();
    let line = json!({"kind": "full", "points": [[-40.0, cut_y], [40.0, cut_y]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    (s, top, section)
}

fn linear(view: &Value, a: [f64; 3], b: [f64; 3], direction: &str) -> Value {
    json!({"view": view, "kind": {"linear": {"a": a, "b": b, "direction": direction}}})
}

/// The corners a section draws where its cut crosses a round edge, which are no vertices of the
/// model (a circle's one vertex is its seam), are a linear dimension's points: the tube's wall
/// reads 15 across the section, the chamfer's depth 4, and the same depth in a detail of the
/// section, each saved as the edge and where the cut crosses it (#24290).
#[test]
fn a_section_dimensions_to_where_its_cut_crosses_a_round_edge() {
    let (mut s, top, section) = sectioned_tube(0.0);
    let wall = run(&mut s, ADD, linear(&section, [30.0, 0.0, 0.0], [15.0, 0.0, 0.0], "horizontal"));
    assert_eq!(wall["status"], json!("ok"), "{wall}");
    assert!((wall["value"].as_f64().unwrap() - 15.0).abs() < 1e-9, "{wall}");
    assert_eq!(wall["foreshortened"], json!(false), "{wall}");
    assert!(wall["record"]["kind"]["linear"]["a"]["crossing"]["edge"]["name"].is_string(), "saved as a crossing: {wall}");

    let depth = run(&mut s, ADD, linear(&section, [-19.0, 0.0, 40.0], [-15.0, 0.0, 36.0], "vertical"));
    assert_eq!(depth["status"], json!("ok"), "{depth}");
    assert!((depth["value"].as_f64().unwrap() - 4.0).abs() < 1e-9, "{depth}");

    // A detail of the section keeps its cut, so the same corners are found there.
    let detail = run(
        &mut s,
        "drawing.view.detail",
        json!({"parent": section, "boundary": {"circle": {"centre": [-17.0, 38.0], "radius": 6.0}}, "scale": "5:1"}),
    )["view"]
        .clone();
    let in_detail = run(&mut s, ADD, linear(&detail, [-19.0, 0.0, 40.0], [-15.0, 0.0, 36.0], "vertical"));
    assert_eq!(in_detail["status"], json!("ok"), "{in_detail}");
    assert!((in_detail["value"].as_f64().unwrap() - 4.0).abs() < 1e-9, "{in_detail}");

    // A point where no edge crosses the cut is still no corner. A view that isn't a section has no
    // cut to cross: there the same points are the rims' outermost points to the right (#28247).
    assert!(refused(&mut s, linear(&section, [40.0, 0.0, 0.0], [15.0, 0.0, 0.0], "horizontal")).contains("no corner at"));
    let rims = run(&mut s, ADD, linear(&top, [30.0, 0.0, 0.0], [15.0, 0.0, 0.0], "horizontal"));
    let rim = &rims["record"]["kind"]["linear"]["a"];
    assert!(rim.get("crossing").is_none() && rim["extreme"] == json!("high"), "{rims}");
    assert!((rims["value"].as_f64().unwrap() - 15.0).abs() < 1e-9, "{rims}");
}

/// A dimension to where a section's cut crosses a round edge follows the model: the tube's wall
/// reads 15 through save and reopen, 14 once its bore grows from Ø30 to Ø32, and 15 again on undo.
#[test]
fn a_section_crossing_follows_the_model_through_save_and_reopen() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "bore", "expression": "30 mm", "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 60, "height": 40}));
    run(&mut s, "solid.cylinder", json!({"diameter": "bore", "height": 40, "operation": "cut"}));
    run(&mut s, "drawing.create", json!({}));
    let (drawing, sheet) = {
        let d = s.drawing("test").unwrap();
        (d.id, ids::encode(d.sheets[0].id))
    };
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"].clone();
    let line = json!({"kind": "full", "points": [[-40.0, 0.0], [40.0, 0.0]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    let added = run(&mut s, ADD, linear(&section, [30.0, 0.0, 0.0], [15.0, 0.0, 0.0], "horizontal"));
    let dimension = &added["dimension"];
    let check = |session: &mut Session, value: f64| {
        let read = run(session, INSPECT, json!({"dimension": dimension}));
        assert_eq!(read["status"], json!("ok"), "{read}");
        assert!((read["value"].as_f64().unwrap() - value).abs() < 1e-9, "{read}");
        assert!(read["exact"] == true && read["foreshortened"] == false, "{read}");
        assert_eq!(read["record"]["kind"], added["record"]["kind"], "{read}");
    };
    let mut opened = reopened(&mut s, drawing, "section-crossing.sc");
    check(&mut opened, 15.0);
    for (command, params, value) in [("parameters.change", json!({"name": "bore", "expression": "32 mm"}), 14.0), ("edit.undo", json!({}), 15.0)] {
        run(&mut opened, "drawing.close", json!({}));
        run(&mut opened, command, params);
        run(&mut opened, "drawing.open", json!({"drawing": ids::encode(drawing)}));
        check(&mut opened, value);
    }
}

/// A rod Ø30 in the tube's Ø30 bore: where the cut crosses the bore's bottom rim it crosses the
/// rod's too, so the point names two edges and is refused. Once the section hides the rod, the
/// point is the tube's, and the wall reads 15 (#24290, as #25952 for a corner).
#[test]
fn a_crossing_two_bodies_share_is_the_one_the_view_draws() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 60, "height": 40, "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "operation": "cut", "targets": ["Tube"]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "operation": "new", "body_name": "Rod"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"].clone();
    let line = json!({"kind": "full", "points": [[-40.0, 0.0], [40.0, 0.0]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    let wall = linear(&section, [30.0, 0.0, 0.0], [15.0, 0.0, 0.0], "horizontal");
    let e = refused(&mut s, wall.clone());
    assert!(e.contains("[15, 0, 0] is where 2 edges cross the section's cut"), "{e}");
    run(&mut s, "drawing.view.edit", json!({"view": section, "set": {"hide_bodies": [{"path": [], "body": "Rod"}]}}));
    let added = run(&mut s, ADD, wall);
    assert_eq!(added["record"]["kind"]["linear"]["b"]["crossing"]["edge"]["body"], json!("Tube"), "{added}");
    assert_eq!(added["status"], json!("ok"), "{added}");
    assert!((added["value"].as_f64().unwrap() - 15.0).abs() < 1e-9, "{added}");
}

/// A half section cuts with two planes, and a point on its cut is no corner of the model: it is
/// refused in words that say why, as only a full section's cut gives where an edge crosses it.
#[test]
fn a_half_section_refuses_a_crossing_in_words_that_say_why() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 60, "height": 40}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "operation": "cut"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"].clone();
    let line = json!({"kind": "half", "points": [[-40.0, 0.0], [0.0, 0.0], [0.0, -40.0]], "arrows": "left"});
    let half = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    let e = refused(&mut s, linear(&half, [-30.0, 0.0, 0.0], [-15.0, 0.0, 0.0], "horizontal"));
    assert!(e.contains("no corner at [-30, 0, 0]: a half section cuts with more than one plane"), "{e}");
}

/// A baseline set on the tube's section, from where the cut crosses the outer rim on the left,
/// takes the bore's two crossings as its targets, and the outer rim's on the right when an edit
/// adds it: 15, 45 and 60 from its origin (#24290).
#[test]
fn a_baseline_set_takes_crossings_as_its_origin_and_targets() {
    let (mut s, _, section) = sectioned_tube(0.0);
    let targets = json!([[-15.0, 0.0, 0.0], [15.0, 0.0, 0.0]]);
    let kind = json!({"baseline": {"origin": [-30.0, 0.0, 0.0], "targets": targets, "direction": "horizontal"}});
    let set = run(&mut s, ADD, json!({"view": section, "kind": kind}));
    assert_eq!(set["status"], json!("ok"), "{set}");
    let edited = edit(&mut s, &set["dimension"], json!({"targets": {"add": [[30.0, 0.0, 0.0]]}}));
    let read = run(&mut s, INSPECT, json!({"dimension": set["dimension"]}));
    let values: Vec<f64> = read["members"].as_array().unwrap().iter().map(|m| m["value"].as_f64().unwrap()).collect();
    assert!(values.len() == 3 && values.iter().zip([15.0, 45.0, 60.0]).all(|(v, want)| (v - want).abs() < 1e-9), "{edited} {read}");
}

/// A crossing is lost when its edge no longer crosses the cut, though the edge is still there: a
/// Ø10 hole through an 80 x 40 x 10 plate, cut through its axis, moved 10 mm off the cut. The lost
/// end is repaired by a point where the cut crosses another edge, and the plate's width, 80, reads.
#[test]
fn a_crossing_lost_off_the_cut_is_repaired_by_a_new_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "corner": [-40, -20, 0], "body_name": "Plate"}));
    let hole = json!({"diameter": 10, "height": 12, "base": [20, 0, -1], "operation": "cut", "targets": ["Plate"], "name": "Hole"});
    run(&mut s, "solid.cylinder", hole);
    run(&mut s, "drawing.create", json!({}));
    let (drawing, sheet) = {
        let d = s.drawing("test").unwrap();
        (json!({"drawing": ids::encode(d.id)}), ids::encode(d.sheets[0].id))
    };
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"].clone();
    let line = json!({"kind": "full", "points": [[-50.0, 0.0], [50.0, 0.0]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    let added = run(&mut s, ADD, linear(&section, [-40.0, 0.0, 10.0], [15.0, 0.0, 10.0], "horizontal"));
    assert!((added["value"].as_f64().unwrap() - 55.0).abs() < 1e-9, "{added}");
    let id = &added["dimension"];
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"base": [20, 10, -1]}}));
    run(&mut s, "drawing.open", drawing);
    let lost = run(&mut s, INSPECT, json!({"dimension": id}));
    assert_eq!(lost["status"], json!("lost"), "{lost}");
    let repaired = run(&mut s, REPAIR, json!({"dimension": id, "slot": "b", "pick": {"corner": [40, 0, 10]}}));
    assert_eq!(repaired["status"], json!("ok"), "{repaired}");
    assert!((repaired["value"].as_f64().unwrap() - 80.0).abs() < 1e-9, "{repaired}");
    assert!(repaired["record"]["kind"]["linear"]["b"]["crossing"].is_object(), "{repaired}");
}

/// A cut off the axis crosses the tube's rims where they meet its plane: the wall there reads
/// √(30² − 10²) − √(15² − 10²) = 17.10 (#24290).
#[test]
fn a_section_off_the_axis_dimensions_to_its_own_crossings() {
    let (mut s, _, section) = sectioned_tube(10.0);
    let (outer, bore) = (800f64.sqrt(), 125f64.sqrt());
    let wall = run(&mut s, ADD, linear(&section, [outer, 10.0, 0.0], [bore, 10.0, 0.0], "horizontal"));
    assert_eq!(wall["status"], json!("ok"), "{wall}");
    assert!((wall["value"].as_f64().unwrap() - (outer - bore)).abs() < 1e-9, "{wall}");
}

/// A tube of Ø60 × 40 with a Ø30 bore, a box of 5 mm from each of `corners`, and the tube's wall
/// dimensioned on a section through its axis that hides every box, to where the cut crosses the
/// bore's bottom rim, at [15, 0, 0]: the dimension's reply.
fn wall_past_hidden_boxes(corners: &[[f64; 3]]) -> Value {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 60, "height": 40, "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 40, "operation": "cut", "targets": ["Tube"]}));
    let mut hidden = Vec::new();
    for (i, corner) in corners.iter().enumerate() {
        let name = format!("Box{}", i + 1);
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": corner, "operation": "new", "body_name": name}));
        hidden.push(json!({"path": [], "body": name}));
    }
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let top = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [80.0, 150.0]}))["view"].clone();
    let line = json!({"kind": "full", "points": [[-40.0, 0.0], [40.0, 0.0]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": top, "line": line}))["view"].clone();
    run(&mut s, "drawing.view.edit", json!({"view": section, "set": {"hide_bodies": hidden}}));
    run(&mut s, ADD, linear(&section, [30.0, 0.0, 0.0], [15.0, 0.0, 0.0], "horizontal"))
}

/// A corner only a body the section leaves out has is no corner the section draws: where its cut
/// crosses a drawn edge at the same point, that crossing is the corner. A box hidden from the
/// tube's section has a corner where the cut crosses the bore's bottom rim, and the wall still
/// reads 15, from the tube.
#[test]
fn a_crossing_the_section_draws_wins_over_a_hidden_corner() {
    let wall = wall_past_hidden_boxes(&[[15.0, 0.0, 0.0]]);
    assert_eq!(wall["record"]["kind"]["linear"]["b"]["crossing"]["edge"]["body"], json!("Tube"), "{wall}");
    assert!((wall["value"].as_f64().unwrap() - 15.0).abs() < 1e-9, "{wall}");
}

/// Two hidden bodies with a corner at the same crossing don't make it ambiguous either: one box in
/// the tube's wall and one below the tube, meeting at [15, 0, 0], both hidden, and the wall still
/// reads 15, from the tube.
#[test]
fn a_crossing_the_section_draws_wins_over_a_corner_hidden_bodies_share() {
    let wall = wall_past_hidden_boxes(&[[15.0, 0.0, 0.0], [10.0, -5.0, -5.0]]);
    assert_eq!(wall["record"]["kind"]["linear"]["b"]["crossing"]["edge"]["body"], json!("Tube"), "{wall}");
    assert!((wall["value"].as_f64().unwrap() - 15.0).abs() < 1e-9, "{wall}");
}

/// A dimension takes the drawing's second unit unless it chooses (#22084): `none`, or a unit of its
/// own, on `drawing.dimension.add` or `edit`, and `drawing` takes the drawing's again. The box's top
/// edge, 80 mm, reads 3.15 in after it or 8.0 cm under it; an angle never shows one; a word or record
/// it can't read is refused with nothing changed.
#[test]
fn a_dimension_shows_the_drawings_second_unit_or_its_own() {
    let (mut s, view) = front_view();
    let view = ids::encode(view);
    run(&mut s, "drawing.set", json!({"units": "mm", "alternate_unit": {"unit": "in", "decimals": 2, "place": "brackets"}}));
    let added = run(&mut s, ADD, json!({"view": view, "kind": {"length": {"edge": [40, 0, 30]}}, "decimals": 0}))["dimension"].clone();
    let text = |s: &mut Session| run(s, INSPECT, json!({"dimension": added}))["text"].as_str().map(str::to_owned);
    assert_eq!(text(&mut s).as_deref(), Some("80 [3.15 in]"), "the drawing's");
    s.execute(EDIT, &json!({"dimension": added, "set": {"alternate_unit": "none"}})).unwrap();
    assert_eq!(text(&mut s).as_deref(), Some("80"), "none of its own");
    s.execute(EDIT, &json!({"dimension": added, "set": {"alternate_unit": {"unit": "cm", "decimals": 1, "place": "below"}}})).unwrap();
    assert_eq!(text(&mut s).as_deref(), Some("80\n8.0 cm"), "its own, under the first");
    s.execute(EDIT, &json!({"dimension": added, "set": {"alternate_unit": "drawing"}})).unwrap();
    assert_eq!(text(&mut s).as_deref(), Some("80 [3.15 in]"), "the drawing's again");
    // With a tolerance, the limits it allows, rounded inward: 79.9 to 80.1 mm is 3.146 to 3.153 in.
    let own = json!({"unit": "in", "decimals": 3, "place": "brackets"});
    s.execute(EDIT, &json!({"dimension": added, "set": {"alternate_unit": own, "tolerance": {"plus": 0.1, "minus": 0.1}}})).unwrap();
    let toleranced = text(&mut s).unwrap();
    assert!(toleranced.starts_with("80") && toleranced.ends_with(" [3.153/3.146 in]"), "{toleranced}");
    s.execute(EDIT, &json!({"dimension": added, "set": {"alternate_unit": "drawing", "tolerance": null}})).unwrap();
    let steps = s.undo.len();
    for hostile in [json!("inches"), json!({"unit": "deg", "decimals": 1, "place": "below"}), json!({"unit": "in"}), json!(2)] {
        assert!(s.execute(EDIT, &json!({"dimension": added, "set": {"alternate_unit": hostile.clone()}})).is_err(), "{hostile}: accepted");
        assert_eq!(s.undo.len(), steps, "{hostile}: nothing changed");
    }
    let own = json!({"unit": "in", "decimals": 2, "place": "brackets"});
    let angle = run(&mut s, ADD, json!({"view": view, "kind": {"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}, "decimals": 1, "alternate_unit": own}));
    assert_eq!(run(&mut s, INSPECT, json!({"dimension": angle["dimension"]}))["text"], json!("90.0°"), "an angle shows none");
}

/// `drawing.set`'s `show_units` (#34893) writes the drawing's unit after its lengths, each of a chain's
/// too, and before a second unit; an angle keeps its degree sign, and off, the numbers stand alone
/// again. Anything but true or false is refused with nothing changed.
#[test]
fn a_drawing_shows_its_unit_after_each_length_when_asked() {
    let (mut s, view) = front_view();
    let view = ids::encode(view);
    let mut added = |kind: Value| run(&mut s, ADD, json!({"view": view, "kind": kind, "decimals": 1}))["dimension"].clone();
    let length = added(json!({"length": {"edge": [40, 0, 30]}}));
    let angle = added(json!({"angle": {"a": [40, 0, 30], "b": [0, 0, 15]}}));
    let chain = added(json!({"chain": {"points": [[0, 0, 0], [80, 0, 0], [80, 0, 30]]}}));
    let ordinate = added(json!({"ordinate": {"origin": [0, 0, 0], "targets": [[80, 0, 0]], "direction": "horizontal"}}));
    let texts = |s: &mut Session| {
        let mut text = |of: &Value| run(s, INSPECT, json!({"dimension": of}));
        let members: Vec<Value> = text(&chain)["members"].as_array().unwrap().iter().map(|m| m["text"].clone()).collect();
        json!([text(&length)["text"], text(&angle)["text"], members])
    };
    let set = |s: &mut Session, p: Value| run(s, "drawing.set", p);
    set(&mut s, json!({"units": "mm"}));
    // The chain reads along the line of its two ends, 80 across and 30 up: 80²/85.44 and 30²/85.44.
    let plain = json!(["80.0", "90.0°", ["74.9", "10.5"]]);
    assert_eq!(texts(&mut s), plain, "off until asked for");
    let origin = |s: &Session| {
        let sheet = sheet_now(s);
        let group = sheet.scene.groups.iter().find(|g| Some(g.object) == ordinate.as_str().and_then(ids::decode)).unwrap();
        let text =
            |item: &solidcraft_geom::paper::Item| if let solidcraft_geom::paper::Item::Text(run) = item { Some(run.text.clone()) } else { None };
        group.items.iter().filter_map(text).collect::<Vec<_>>()
    };
    assert_eq!(origin(&s), ["0", "80.0"]);
    set(&mut s, json!({"show_units": true}));
    assert_eq!(origin(&s), ["0 mm", "80.0 mm"], "an ordinate set's origin too");
    assert_eq!(texts(&mut s), json!(["80.0 mm", "90.0°", ["74.9 mm", "10.5 mm"]]));
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["show_units"], json!(true));
    set(&mut s, json!({"alternate_unit": {"unit": "in", "decimals": 2, "place": "brackets"}}));
    assert_eq!(texts(&mut s)[0], json!("80.0 mm [3.15 in]"));
    set(&mut s, json!({"alternate_unit": null, "units": "in", "length_format": "fractional_inch", "fraction_denominator": 8}));
    assert_eq!(texts(&mut s)[0], json!("3 1/8 in"), "after a fraction, in the drawing's unit");
    let steps = s.undo.len();
    for hostile in [json!("mm"), json!(1), json!(null)] {
        assert!(s.execute("drawing.set", &json!({"show_units": hostile.clone()})).is_err(), "{hostile}: accepted");
        assert_eq!(s.undo.len(), steps, "{hostile}: nothing changed");
    }
    set(&mut s, json!({"show_units": false, "units": "mm", "length_format": "decimal"}));
    assert_eq!(texts(&mut s), plain, "off, as before");
}

/// #38838: a dimension can end at the centre of a slot, given by either of its round ends. A slot of
/// radius 4 between (30, 20) and (30, 40) is 30 from both edges of the plate, whichever end names it;
/// when the slot grows, its dimension follows the middle. The arc of a rounded corner, two arcs that
/// bend the same way, and a straight edge name no slot, and nothing is added.
#[test]
fn a_dimension_measures_to_the_centre_of_a_slot_and_follows_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "top", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[100, 60, 2.5]], "radius": 6}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [30, 20], "p1": [30, "top"], "width": 8}));
    // A band whose two round ends bend the same way.
    run(&mut s, "sketch.arc.center_point", json!({"center": [60, 30], "start": [60, 25], "end": [60, 35]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [80, 30], "start": [80, 25], "end": [80, 35]}));
    run(&mut s, "sketch.line", json!({"points": [[60, 25], [80, 25]]}));
    run(&mut s, "sketch.line", json!({"points": [[60, 35], [80, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "cut"}));
    let (mut s, view) = drawn_from(s, NamedView::Top);
    let to = |end: [f64; 3], direction: &str| json!({"linear": {"a": [0, 0, 5], "b": {"slot_centre": end}, "direction": direction}});
    reads(&add(&mut s, view, to([30.0, 44.0, 5.0], "horizontal")), 30.0, "30.00");
    reads(&add(&mut s, view, to([30.0, 16.0, 5.0], "vertical")), 30.0, "30.00");
    let up = add(&mut s, view, to([30.0, 44.0, 5.0], "vertical"));
    reads(&up, 30.0, "30.00");
    let b = &up["record"]["kind"]["linear"]["b"];
    assert_eq!((b["end_of_first"].as_str(), b["edges"].as_array().map(Vec::len)), (Some("slot_centre"), Some(2)), "{up}");

    let corner = 94.0 + 6.0 * std::f64::consts::FRAC_1_SQRT_2;
    for no_slot in [[corner, corner - 40.0, 5.0], [65.0, 30.0, 5.0], [26.0, 30.0, 5.0]] {
        let e = refused(&mut s, json!({"view": ids::encode(view), "kind": to(no_slot, "vertical")}));
        assert!(e.contains("isn't a round end of a slot"), "{no_slot:?}: {e}");
    }
    let both = json!({"slot_centre": [30, 44, 5], "centre": [30, 44, 5]});
    refused(&mut s, json!({"view": ids::encode(view), "kind": {"linear": {"a": [0, 0, 5], "b": both}}}));

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "top", "expression": "46 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    // The sketch solver puts the longer slot where the parameter asks to within its own tolerance:
    // the dimension reads the middle between the two arc centres exactly as they are.
    let state = s.model.state();
    let centres: Vec<f64> = state
        .sketches
        .iter()
        .flat_map(|solved| solved.sketch.curves.iter().map(move |curve| (solved, curve)))
        .filter_map(|(solved, curve)| match curve.kind {
            solidcraft_sketch::CurveKind::Arc { c, .. } => solved.sketch.point(c),
            _ => None,
        })
        .filter(|centre| (centre.x - 30.0).abs() < 1.0)
        .map(|centre| centre.y)
        .collect();
    let [one, other] = centres[..] else { panic!("the slot's two arcs: {centres:?}") };
    let middle = (one + other) / 2.0;
    assert!((middle - 33.0).abs() < 1e-4, "the slot grew: {centres:?}");
    reads(&run(&mut s, "drawing.dimension.inspect", json!({"dimension": up["dimension"]})), middle, "33.00");

    // The band's end in place of one of the slot's: two round edges of the plate, but of no slot, so
    // the dimension is lost and reads nothing halfway between them.
    let band = add(&mut s, view, json!({"linear": {"a": [0, 0, 5], "b": {"centre": [65, 30, 5]}, "direction": "vertical"}}));
    let band_end = band["record"]["kind"]["linear"]["b"]["edges"][0].as_str().unwrap().to_string();
    let id = ids::decode(up["dimension"].as_str().unwrap()).unwrap();
    let mut record = (**s.drawing("test").unwrap()).clone();
    let dimension = record.dimensions.iter_mut().find(|d| d.id == id).unwrap();
    let DimensionKind::Linear { b: ModelPoint::Body(point), .. } = &mut Arc::make_mut(dimension).kind else { panic!("{up}") };
    point.edges[1] = band_end;
    s.edit_drawing("test", |d| {
        *d = record;
        Ok(())
    })
    .unwrap();
    let lost = run(&mut s, INSPECT, json!({"dimension": up["dimension"]}));
    assert_eq!((lost["status"].as_str(), lost.get("value")), (Some("lost"), None), "{lost}");
}

/// A doorstop seen from the front: a block 40 wide and 30 high with a half-round top of radius 20,
/// centred 30 up at x = 20, and a hole of radius `R` = 5 through it at that centre.
fn doorstop() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "5", "unit": "mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 30, "body_name": "Stop"}));
    let top = json!({"radius": 20, "height": 10, "base": [20, 0, 30], "axis": "Y", "operation": "join", "targets": ["Stop"]});
    run(&mut s, "solid.cylinder", top);
    let hole = json!({"radius": "R", "height": 12, "base": [20, -1, 30], "axis": "Y", "operation": "cut", "targets": ["Stop"]});
    run(&mut s, "solid.cylinder", hole);
    drawn_from_the_front(s)
}

/// The index of the doorstop's edge on its front face whose every point passes `on`.
fn stop_edge(s: &Session, on: impl Fn(Vec3) -> bool) -> usize {
    let state = s.model.state();
    let mesh = state.body("Stop").unwrap().mesh();
    mesh.edges.iter().position(|line| line.iter().all(|p| p.y.abs() < 1e-9 && on(*p))).unwrap()
}

/// The sides of a round edge a dimension can end on (#35223), found from the picked edge: from the
/// bottom edge to the half-round top the centre reads 30 and the far side 30 + 20 = 50, and the near
/// side, z = 10, isn't on the arc. To the hole the near side reads 30 - 5 = 25, the centre 30 and the
/// far side 30 + 5 = 35; with `R` changed to 8 they read 22, 30 and 38.
#[test]
fn a_round_edges_near_and_far_sides_are_dimensioned_to() {
    let (mut s, front) = doorstop();
    let up = Vec2::new(0.0, 1.0);
    let from_top_centre = |p: Vec3, radius: f64| (p.dist(Vec3::new(20.0, 0.0, 30.0)) - radius).abs() < 1e-6;
    // The half-round top is two edges, met where the cylinder's halves join, at (3.6, 41.5) from
    // the front: the one to the right of there is the one that reaches the top, x = 20.
    let arc = stop_edge(&s, |p| from_top_centre(p, 20.0) && p.z > 30.0 - 1e-9 && p.x > 3.0);
    let hole = stop_edge(&s, |p| from_top_centre(p, 5.0));
    let bottom = stop_edge(&s, |p| p.z.abs() < 1e-9);
    let side = |s: &Session, edge: usize, high: bool| picked_extreme(s, front, "Stop", edge, &[], up, high);
    assert!(side(&s, arc, true).unwrap().dist(Vec3::new(20.0, 0.0, 50.0)) < 1e-9);
    assert_eq!(side(&s, arc, false), None, "the arc doesn't reach its circle's lowest point");
    assert!(side(&s, hole, false).unwrap().dist(Vec3::new(20.0, 0.0, 25.0)) < 1e-9);
    assert!(side(&s, hole, true).unwrap().dist(Vec3::new(20.0, 0.0, 35.0)) < 1e-9);
    assert!(picked_face_across(&s, front, "Stop", bottom, &[], up).is_some(), "the bottom face");
    assert_eq!(picked_face_across(&s, front, "Stop", bottom, &[], Vec2::new(1.0, 0.0)), None, "no face beside it is square to x");

    let to = |s: &mut Session, a: Value| add(s, front, json!({"linear": {"a": a, "b": [0, 0, 0], "direction": "vertical"}}));
    let point = |p: Vec3| json!([p.x, p.y, p.z]);
    let centre = |edge: usize| json!({"centre": {"body": "Stop", "index": edge}});
    let top_centre = to(&mut s, centre(arc));
    reads_about(&top_centre, 30.0);
    let overall = point(side(&s, arc, true).unwrap());
    let overall = to(&mut s, overall);
    reads_about(&overall, 50.0);
    let near = point(side(&s, hole, false).unwrap());
    let near = to(&mut s, near);
    reads_about(&near, 25.0);
    let middle = to(&mut s, centre(hole));
    reads_about(&middle, 30.0);
    let far = point(side(&s, hole, true).unwrap());
    let far = to(&mut s, far);
    reads_about(&far, 35.0);

    let drawing = s.drawing("test").unwrap().id;
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "8"}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
    for (added, value) in [(&near, 22.0), (&middle, 30.0), (&far, 38.0), (&overall, 50.0), (&top_centre, 30.0)] {
        reads_about(&run(&mut s, INSPECT, json!({"dimension": added["dimension"]})), value);
    }
}

/// The indices of `Stop`'s edges on its front face along the circle of radius 20 about (20, 0, 30),
/// above that centre.
fn top_arcs(s: &Session) -> Vec<usize> {
    let state = s.model.state();
    let mesh = state.body("Stop").unwrap().mesh();
    let on = |p: &Vec3| p.y.abs() < 1e-9 && p.z > 30.0 - 1e-9 && (p.dist(Vec3::new(20.0, 0.0, 30.0)) - 20.0).abs() < 1e-6;
    (0..mesh.edges.len()).filter(|&i| mesh.edges[i].iter().all(on)).collect()
}

/// The least and the greatest x of edge `edge` of `Stop`.
fn x_range(s: &Session, edge: usize) -> [f64; 2] {
    let state = s.model.state();
    let mesh = state.body("Stop").unwrap().mesh();
    mesh.edges[edge].iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p.x), hi.max(p.x)])
}

/// A half-round top the model splits into two edges is one arc in the drawing, so its far side is
/// found from either piece (#35223). A block 2 `T` = 40 wide and `H` = 30 high with a round top of
/// radius `T` = 20 made by joining a cylinder: the arc is split where the cylinder's wall starts and
/// ends, left of the top. From the bottom edge the far side reads `H` + `T`: 30 + 20 = 50 from each
/// piece, 35 + 20 = 55 with `H` at 35, and 35 + 25 = 60 with `T` at 25 too.
#[test]
fn a_split_arcs_far_side_is_dimensioned_to_from_either_piece() {
    let mut s = Session::default();
    for (name, value) in [("T", "20"), ("H", "30")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value, "unit": "mm"}));
    }
    run(&mut s, "solid.box", json!({"length": "2*T", "width": 10, "height": "H", "body_name": "Stop"}));
    let top = json!({"radius": "T", "height": 10, "base": ["T", 0, "H"], "axis": "Y", "operation": "join", "targets": ["Stop"]});
    run(&mut s, "solid.cylinder", top);
    let (mut s, front) = drawn_from_the_front(s);

    let arcs = top_arcs(&s);
    assert!(arcs.len() > 1, "the model splits the arc: {arcs:?}");
    let short = arcs.iter().filter(|&&e| x_range(&s, e)[1] < 19.0 || x_range(&s, e)[0] > 21.0).count();
    assert_eq!(short, arcs.len() - 1, "one piece reaches the top, x = 20, and the others stop short of it");
    let up = Vec2::new(0.0, 1.0);
    let mut added = Vec::new();
    for &arc in &arcs {
        let far = picked_extreme(&s, front, "Stop", arc, &[], up, true).unwrap();
        assert!(far.dist(Vec3::new(20.0, 0.0, 50.0)) < 1e-9, "edge {arc}: {far:?}");
        assert_eq!(picked_extreme(&s, front, "Stop", arc, &[], up, false), None, "no piece reaches the circle's lowest point");
        let reply = add(&mut s, front, json!({"linear": {"a": [far.x, far.y, far.z], "b": [0, 0, 0], "direction": "vertical"}}));
        reads_about(&reply, 50.0);
        assert_eq!(reply["record"]["kind"]["linear"]["a"]["extreme"], json!("high"), "{reply}");
        added.push(reply["dimension"].clone());
    }

    let drawing = ids::encode(s.drawing("test").unwrap().id);
    for (name, value, height) in [("H", "35", 55.0), ("T", "25", 60.0)] {
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
        run(&mut s, "drawing.open", json!({"drawing": drawing}));
        for dimension in &added {
            reads_about(&run(&mut s, INSPECT, json!({"dimension": dimension})), height);
        }
    }
}

/// A side named by its edge keeps the arc picked where a point can't (#35223). A Ø10 pin in the
/// doorstop's Ø10 hole puts two arcs at each side of the hole, about (20, 30): from the bottom edge
/// the near side reads 30 - 5 = 25 and the far side 30 + 5 = 35, and with `R` at 8 they read 22 and
/// 38. A section view takes no outermost point.
#[test]
fn a_holes_side_is_dimensioned_to_with_a_pin_in_it() {
    let (mut s, front) = doorstop();
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    let pin = json!({"radius": "R", "height": 10, "base": [20, 0, 30], "axis": "Y", "operation": "new", "body_name": "Pin"});
    run(&mut s, "solid.cylinder", pin);
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let hole = stop_edge(&s, |p| (p.dist(Vec3::new(20.0, 0.0, 30.0)) - 5.0).abs() < 1e-6);
    let side = |side: &str| json!({"extreme": {"body": "Stop", "index": hole}, "side": side});
    let kind = |a: Value| json!({"linear": {"a": a, "b": [0, 0, 0], "direction": "vertical"}});
    let near = add(&mut s, front, kind(side("low")));
    reads_about(&near, 25.0);
    let far = add(&mut s, front, kind(side("high")));
    reads_about(&far, 35.0);
    assert_eq!(far["record"]["kind"]["linear"]["a"]["body"], json!("Stop"), "{far}");
    assert_eq!(far["record"]["kind"]["linear"]["a"]["extreme"], json!("high"), "{far}");

    let line = json!({"kind": "full", "points": [[-5, 30], [45, 30]], "arrows": "left"});
    let section = run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [200, 60]}}));
    let refused = s.execute(ADD, &json!({"view": section["view"], "kind": kind(side("high"))})).unwrap_err().to_string();
    assert!(refused.contains("section view"), "{refused}");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "8"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    for (added, value) in [(&near, 22.0), (&far, 38.0)] {
        reads_about(&run(&mut s, INSPECT, json!({"dimension": added["dimension"]})), value);
    }
}

/// The arc picked keeps its dimension where another body's corner is exactly at its highest point
/// (#35223): a block 40 wide and 30 high with a round top of radius `T` = 20, and a small block of
/// its own with a corner at (20, 0, 50). The far side of the arc reads 30 + 20 = 50, and with `T`
/// at 22 it reads 30 + 22 = 52, where the other body's corner stays at 50.
#[test]
fn an_arcs_far_side_isnt_taken_for_another_bodys_corner_there() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "T", "expression": "20", "unit": "mm"}));
    run(&mut s, "solid.box", json!({"length": "2*T", "width": 10, "height": 30, "body_name": "Stop"}));
    let top = json!({"radius": "T", "height": 10, "base": ["T", 0, 30], "axis": "Y", "operation": "join", "targets": ["Stop"]});
    run(&mut s, "solid.cylinder", top);
    let tag = json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 50], "operation": "new", "body_name": "Tag"});
    run(&mut s, "solid.box", tag);
    let (mut s, front) = drawn_from_the_front(s);
    let arc = top_arcs(&s).into_iter().find(|&e| x_range(&s, e)[0] < 20.0 + 1e-6 && x_range(&s, e)[1] > 20.0 - 1e-6).unwrap();
    let a = json!({"extreme": {"body": "Stop", "index": arc}, "side": "high"});
    let added = add(&mut s, front, json!({"linear": {"a": a, "b": [0, 0, 0], "direction": "vertical"}}));
    reads_about(&added, 50.0);
    assert_eq!(added["record"]["kind"]["linear"]["a"]["body"], json!("Stop"), "{added}");

    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "22"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    reads_about(&run(&mut s, INSPECT, json!({"dimension": added["dimension"]})), 52.0);
}

/// An arc of the same circle across a gap isn't the arc picked (#35223): a slot 4 wide from x = 26
/// to 30, cut down through the doorstop's round top, leaves an arc on its right from x = 30, where
/// the circle is 30 + sqrt(400 - 100) = 47.3 high, down to x = 40. It doesn't reach the top at
/// (20, 50), so it has no far side; every piece left of the slot has it.
#[test]
fn an_arc_across_a_gap_doesnt_lend_its_far_side() {
    let (mut s, front) = doorstop();
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    let slot = json!({"length": 4, "width": 12, "height": 20, "corner": [26, -1, 40], "operation": "cut", "targets": ["Stop"]});
    run(&mut s, "solid.box", slot);
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let (right, left): (Vec<usize>, Vec<usize>) = top_arcs(&s).into_iter().partition(|&e| x_range(&s, e)[0] > 28.0);
    assert!(!right.is_empty() && !left.is_empty(), "the slot leaves an arc on each side: {left:?}, {right:?}");
    let far = |edge: usize| picked_extreme(&s, front, "Stop", edge, &[], Vec2::new(0.0, 1.0), true);
    for edge in right {
        assert_eq!(far(edge), None, "edge {edge}, right of the slot");
    }
    for edge in left {
        assert!(far(edge).unwrap().dist(Vec3::new(20.0, 0.0, 50.0)) < 1e-9, "edge {edge}, left of the slot");
    }
}
