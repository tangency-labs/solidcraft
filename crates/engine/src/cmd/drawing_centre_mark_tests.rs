use super::*;
use cad_geom::det::DetMath;
use cad_values::{Seg2, Vec2, Vec3};
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
use solidcraft_geom::{drawing_view::NamedView, prelude::*};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn fixture() -> (Session, u64, usize) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    let state = s.model.state();
    let mesh = state.body("Box").unwrap().mesh();
    let centre = Vec3::new(40.0, 0.0, 15.0);
    let edge = mesh.edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(9419)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([200.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, id, edge)
}

#[test]
fn add_inspect_edit_remove_and_undo() {
    let (mut s, view, edge) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let result = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": 2.0}));
    assert_eq!(result["status"], "ok");
    assert!((result["radius_mm"].as_f64().unwrap() - 6.0).abs() < 1e-9);
    let mark = result["mark"].clone();
    assert_eq!(run(&mut s, INSPECT, json!({"mark": mark}))["record"]["overshoot_mm"], 2.0);
    let unchanged = s.drawing("test").unwrap().to_json().unwrap();
    assert!(s.execute(EDIT, &json!({"mark": mark, "overshoot_mm": -1.0})).is_err());
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), unchanged);
    assert_eq!(run(&mut s, EDIT, json!({"mark": mark, "overshoot_mm": 3.0}))["changed"], json!(["overshoot_mm"]));
    run(&mut s, REMOVE, json!({"mark": mark}));
    assert!(s.execute(INSPECT, &json!({"mark": mark})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, INSPECT, json!({"mark": mark}))["record"]["overshoot_mm"], 3.0);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn selection_delete_always_reports_both_centre_annotation_lists() {
    let (mut s, view, edge) = fixture();
    let mark = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": 2.0}))["mark"].clone();
    let line =
        run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0}))["line"]
            .clone();
    let note = run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(view)}, "at": [0, -20], "content": "note"}))["note"].clone();
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let selected = |object: Value| json!({"type": "drawing", "drawing": drawing, "object": object});
    let deleted = run(&mut s, "selection.delete", json!({"items": [selected(note)]}));
    assert_eq!(deleted["centre_marks"], json!([]));
    assert_eq!(deleted["centre_lines"], json!([]));
    let deleted = run(&mut s, "selection.delete", json!({"items": [selected(json!(ids::encode(view)))]}));
    assert_eq!(deleted["centre_marks"], json!([mark]));
    assert_eq!(deleted["centre_lines"], json!([line]));
    let schema = crate::schema::output_schema_for::<crate::schema::delete::SelectionDeleteResult>();
    assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &deleted), "{deleted}");
}

#[test]
fn mark_follows_size_and_reports_a_lost_edge_until_undo() {
    let (mut s, view, edge) = fixture();
    let result = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": 2.0}));
    let mark = result["mark"].clone();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let list = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let size = list["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(6.0)).unwrap()["name"].clone();
    run(&mut s, "parameters.change", json!({"name": size, "expression": "8 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let changed = run(&mut s, INSPECT, json!({"mark": mark}));
    assert!((changed["radius_mm"].as_f64().unwrap() - 8.0).abs() < 1e-9);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let lost = run(&mut s, INSPECT, json!({"mark": mark}));
    assert_eq!(lost["status"], "lost");
    assert!(lost.get("centre").is_none());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(run(&mut s, INSPECT, json!({"mark": mark}))["status"], "ok");
}

#[test]
fn centre_mark_follows_a_rim_split_into_pieces_on_the_same_circle() {
    let (mut s, view, edge) = fixture();
    let pick = json!({"body": "Box", "index": edge});
    let mark = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": pick, "overshoot_mm": 2.0}))["mark"].clone();
    let dimension =
        run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(view), "kind": {"radial": {"edge": pick, "diameter": true}}}))["dimension"]
            .clone();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    for (x, name) in [(33.5, "Left notch"), (45.5, "Right notch")] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 1, "width": 2, "height": 2, "corner": [x, -1, 14], "operation": "cut", "targets": ["Box"], "name": name}),
        );
    }
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let measured = run(&mut s, "drawing.dimension.inspect", json!({"dimension": dimension}));
    let resolved = run(&mut s, INSPECT, json!({"mark": mark}));
    assert_eq!(measured["status"], "ok", "{measured}");
    assert_eq!(resolved["status"], "ok", "{resolved}");
    assert!((resolved["radius_mm"].as_f64().unwrap() - 6.0).abs() < 1e-6);
}

/// The slot removes the middle of the left semicircle. Each remaining arc still belongs to
/// the cylinder at (30, 0, 20), even when its projection is only part of an ellipse.
fn split_arc_plate() -> (Session, [usize; 2], usize, usize) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Plate"}));
    for x in [30, 50, 70] {
        let cut = json!({"radius": 6, "height": 52, "base": [x, -1, 20], "axis": "Y", "operation": "cut", "targets": ["Plate"]});
        run(&mut s, "solid.cylinder", cut);
    }
    let slot = json!({"corner": [29, -1, 12], "length": 2, "width": 52, "height": 10, "operation": "cut", "targets": ["Plate"]});
    run(&mut s, "solid.box", slot);
    let state = s.model.state();
    let plate = &state.body("Plate").unwrap().body;
    let centre = |x| Vec3::new(x, 0.0, 20.0);
    let rims = |x| {
        (0..plate.edge_count())
            .filter(|&i| solidcraft_kernel::edge_circle(plate, i).is_some_and(|arc| arc.center.dist(centre(x)) < 1e-7))
            .collect::<Vec<_>>()
    };
    let split = rims(30.0).try_into().unwrap();
    let (middle, right) = (rims(50.0)[0], rims(70.0)[0]);
    run(&mut s, "drawing.create", json!({}));
    (s, split, middle, right)
}

#[test]
fn coincident_split_arc_centres_keep_distinct_picks_and_explain_the_refusal() {
    use solidcraft_doc::drawing::centre_circle::HoleFit;
    let (mut s, split, _, _) = split_arc_plate();
    for name in ["front", "iso"] {
        let reply = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": name, "scale": "1:1"}));
        let view = ids::decode(reply["view"].as_str().unwrap()).unwrap();
        let edges = split.map(|index| {
            let pick = solidcraft_doc::drawing::dimension::EdgePick::Index { body: "Plate".into(), index };
            s.doc.edge_reference(&s.model, &pick, &[]).unwrap()
        });
        let fit = s.doc.hole_centres_fit(&s.model, s.drawing("test").unwrap(), view, &edges);
        let Some(HoleFit::Line(ends)) = fit else { panic!("{name}: {fit:?}") };
        // The projection may put the second point first. Either direction
        // must carry both distinct references all the way to the command.
        assert!(matches!(ends, [0, 1] | [1, 0]), "{name}: lost a picked edge: {ends:?}");
        for order in [ends, [ends[1], ends[0]]] {
            let params = circle_params(view, &order.map(|i| split[i]));
            refused_without_change(&mut s, FROM_HOLES, params, "the centre-line endpoints coincide in the view");
        }
    }
}

#[test]
fn oblique_centre_marks_extend_from_the_projected_rim_after_rotation_and_scale() {
    let (mut s, split, middle, right) = split_arc_plate();
    let view = run(&mut s, "drawing.view.base", json!({"sheet":"Sheet 1", "view":"iso", "scale":"1:2"}))["view"].clone();
    let id = ids::decode(view.as_str().unwrap()).unwrap();
    let single = run(&mut s, ADD, json!({"view":view,"edge":{"body":"Plate","index":split[0]},"overshoot_mm":2.0}));
    let pair = run(&mut s, FROM_HOLES, circle_params(id, &[middle, right]));
    let marks = [&single["mark"], &pair["marks"][0], &pair["marks"][1]].map(|m| ids::decode(m.as_str().unwrap()).unwrap());
    // A Y-axis circle in this isometric view has squared direction cosines
    // (1/2, 1/6, 1/3). Its unscaled 6 mm radius is 3 mm at half scale.
    let (x, y) = (3.0 * cad_geom::det::sqrt(2.0 / 5.0), 3.0 * cad_geom::det::sqrt(2.0 / 3.0));
    for (rotation, radii) in [(0, [x, y]), (90, [y, x])] {
        if rotation != 0 {
            run(&mut s, "drawing.view.edit", json!({"view":view,"set":{"rotation":rotation}}));
        }
        let drawing = s.drawing("test").unwrap().clone();
        let sheet = drawing.sheets[0].id;
        let once = crate::drawing_scene::build(&s, &drawing, sheet).unwrap();
        crate::drawing_scene::extract(&mut s, sheet).unwrap();
        crate::drawing_scene::settle(&mut s, &drawing);
        let cached = crate::drawing_scene::extract(&mut s, sheet).unwrap();
        for object in marks {
            let mark = once.centres.iter().find(|m| m.object == object).unwrap();
            assert_eq!(Some(mark), cached.centres.iter().find(|m| m.object == object));
            assert_eq!(mark.ends.len(), 4);
            for (end, radius) in mark.ends.iter().zip(radii.into_iter().cycle()) {
                let half = end.end_mm.dist(end.from_mm) / 2.0;
                assert!((half - radius - 2.0).abs() < 1e-7, "{rotation}: {end:?} has half-length {half}");
            }
        }
    }
}

#[test]
fn centre_marks_and_lines_use_split_arc_centres_but_radial_dimensions_stay_face_on() {
    let (mut s, split, middle, right) = split_arc_plate();
    let centre = |x| Vec3::new(x, 0.0, 20.0);
    let mut view = |name: &str| {
        let reply = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": name, "scale": "1:1"}));
        ids::decode(reply["view"].as_str().unwrap()).unwrap()
    };
    let (front, iso, top) = (view("front"), view("iso"), view("top"));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(iso), "set": {"rotation": 37}}));
    let point = |p: &Value| Vec3::new(p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap());
    for left in split {
        let picked = json!({"body": "Plate", "index": left});
        let pair = run(&mut s, FROM_HOLES, circle_params(iso, &[left, right]));
        let mark = run(&mut s, INSPECT, json!({"mark": pair["marks"][0]}));
        assert!(point(&mark["centre"]).dist(centre(30.0)) < 1e-7, "{mark}");
        assert!((mark["radius_mm"].as_f64().unwrap() - 6.0).abs() < 1e-7, "{mark}");
        let line = run(&mut s, "drawing.center_line.inspect", json!({"line": pair["lines"][0]}));
        for (i, x) in [30.0, 70.0].into_iter().enumerate() {
            assert!(point(&line["points"][i]).dist(centre(x)) < 1e-7, "{line}");
        }
        let drawing = s.drawing("test").unwrap();
        let markable = |id| s.doc.can_mark_open_arc(&s.model, "Plate", left, &[], &drawing.resolve_view(id).unwrap().basis);
        assert!(markable(front) && markable(iso) && !markable(top));
        let edges = [left, middle, right].map(|index| {
            let pick = solidcraft_doc::drawing::dimension::EdgePick::Index { body: "Plate".into(), index };
            s.doc.edge_reference(&s.model, &pick, &[]).unwrap()
        });
        let fit = s.doc.hole_centres_fit(&s.model, drawing, iso, &edges);
        assert!(matches!(fit, Some(solidcraft_doc::drawing::centre_circle::HoleFit::Line([0, 2] | [2, 0]))));
        let radial = |id| json!({"view": ids::encode(id), "kind": {"radial": {"edge": picked, "diameter": false}}});
        let measured = run(&mut s, "drawing.dimension.add", radial(front));
        assert!((measured["value"].as_f64().unwrap() - 6.0).abs() < 1e-7, "{measured}");
        let before = s.undo.len();
        assert!(s.execute("drawing.dimension.add", &radial(iso)).is_err());
        assert!(s.execute(ADD, &json!({"view": ids::encode(top), "edge": picked, "overshoot_mm": 2.0})).is_err());
        assert_eq!(s.undo.len(), before);
    }
}

/// The outline of a round face traces the face's rim only where the view draws that rim as a circle.
/// The plate's split hole, Ø12 along Y, has open rims: in the front view a point 6 mm right of their
/// centre is on them. In the isometric view they are ellipses, so the point 6 mm right of the centre
/// is on no rim, though a center mark can still be put on such an arc.
#[test]
fn an_outline_traces_a_rim_only_where_the_view_draws_a_circle() {
    let (mut s, [left, _], ..) = split_arc_plate();
    let mut view = |name: &str| {
        let reply = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": name, "scale": "1:1"}));
        ids::decode(reply["view"].as_str().unwrap()).unwrap()
    };
    let (front, iso) = (view("front"), view("iso"));
    let bounds = |face: usize| {
        s.doc.face_round_edges(&s.model, &solidcraft_doc::drawing::dimension::EdgePick::Index { body: "Plate".into(), index: face }, &[])
    };
    let faces = s.model.state().body("Plate").unwrap().body.face_count();
    let face = (0..faces).find(|&face| bounds(face).contains(&left)).expect("the split hole's wall");
    let rim = |id: u64| {
        let drawing = s.drawing("test").unwrap();
        let on = crate::drawing_view::view_on_sheet(&s, drawing, id, true, ADD).unwrap();
        let centre = on.centre + on.frame.to_paper(Vec3::new(30.0, 0.0, 20.0));
        let stroke = [Seg2::Arc { center: centre, radius: 6.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 }];
        crate::cmd::drawing_traced_edge(&s, id, "Plate", face, &[], &stroke, centre + Vec2::new(6.0, 0.0), true)
    };
    assert!(rim(front).is_some_and(|edge| bounds(face).contains(&edge)));
    assert_eq!(rim(iso), None);
}

#[test]
fn refuses_straight_edge_and_invalid_overshoot_without_mutation() {
    let (mut s, view, edge) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert!(s.execute(ADD, &json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": -1.0})).is_err());
    assert!(s.execute(ADD, &json!({"view": ids::encode(view), "edge": [40, 0, 0], "overshoot_mm": 2.0})).is_err());
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn copying_a_view_copies_its_mark_and_deleting_the_sheet_removes_it() {
    let (mut s, view, edge) = fixture();
    let original = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": 2.0}));
    let original_id = original["mark"].as_str().unwrap().to_owned();
    let note =
        run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(view)}, "at": [0, -20], "content": "Keep this note"}))["note"].clone();
    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": ids::encode(view), "sheet": sheet}));
    let copy_view = copy["view"].as_str().unwrap().to_owned();
    let copied = run(&mut s, "drawing.view.inspect", json!({"view": copy_view}));
    let copy_id = copied["centre_marks"][0].as_str().unwrap().to_owned();
    let copied_view = ids::decode(&copy_view).unwrap();
    let copy_note = s.drawing("test").unwrap().notes.iter().find(|n| n.anchor.view() == Some(copied_view)).unwrap().id;
    assert_ne!(json!(ids::encode(copy_note)), note);
    assert_eq!(
        run(&mut s, "drawing.note.inspect", json!({"note": ids::encode(copy_note)}))["record"]["content"],
        json!([{"text": "Keep this note"}])
    );
    assert_ne!(copy_id, original_id);
    let copied_mark = run(&mut s, INSPECT, json!({"mark": copy_id}));
    assert!(original["record"]["edge"].is_object());
    assert_eq!(copied_mark["record"]["edge"], original["record"]["edge"]);
    assert!(s.execute("drawing.sheet.delete", &json!({"sheet": sheet})).is_err());
    run(&mut s, "drawing.sheet.delete", json!({"sheet": sheet, "contents": "delete"}));
    assert!(s.execute(INSPECT, &json!({"mark": copy_id})).is_err());
    assert!(s.execute("drawing.note.inspect", &json!({"note": ids::encode(copy_note)})).is_err());
    assert_eq!(run(&mut s, "drawing.note.inspect", json!({"note": note}))["status"], "ok");
    assert_eq!(run(&mut s, INSPECT, json!({"mark": original_id}))["status"], "ok");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, INSPECT, json!({"mark": copy_id}))["status"], "ok");
    assert_eq!(run(&mut s, "drawing.note.inspect", json!({"note": ids::encode(copy_note)}))["status"], "ok");
}

#[test]
fn centre_line_commands_reject_coincident_points_and_support_undo() {
    let (mut s, view, _) = fixture();
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let add = "drawing.center_line.add";
    assert!(s.execute(add, &json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [0, 0, 0], "overshoot_mm": 2.0})).is_err());
    assert!(s.execute(add, &json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": -1.0})).is_err());
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    let added = run(&mut s, add, json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0}));
    assert_eq!(added["status"], "ok");
    let line = added["line"].clone();
    let saved = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!(solidcraft_doc::drawing::Drawing::from_json(&saved).unwrap().centre_lines.len(), 1);
    assert_eq!(run(&mut s, "drawing.center_line.edit", json!({"line": line, "overshoot_mm": 3.0}))["changed"], json!(["overshoot_mm"]));
    run(&mut s, "drawing.center_line.remove", json!({"line": line}));
    assert!(s.execute("drawing.center_line.inspect", &json!({"line": line})).is_err());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line": line}))["record"]["overshoot_mm"], 3.0);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn centre_line_add_and_inspect_refresh_a_stale_model() {
    let (mut s, view, _) = fixture();
    s.model.results[0].stale = true;
    let added = run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0}));
    assert!(!s.model.is_stale());
    assert_eq!(added["status"], "ok");

    s.model.results[0].stale = true;
    let inspected = run(&mut s, "drawing.center_line.inspect", json!({"line": added["line"]}));
    assert!(!s.model.is_stale());
    assert_eq!(inspected["status"], "ok");
    assert_eq!(inspected["points"], added["points"]);
}

#[test]
fn copied_centre_lines_keep_references_and_are_removed_with_their_sheet() {
    let (mut s, view, _) = fixture();
    let original = run(
        &mut s,
        "drawing.center_line.add",
        json!({
            "view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0
        }),
    );
    let line = original["line"].clone();
    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": ids::encode(view), "sheet": sheet}));
    let copied_view = run(&mut s, "drawing.view.inspect", json!({"view": copy["view"]}));
    let copied_line = copied_view["centre_lines"][0].clone();
    assert_ne!(line, copied_line);
    let copied = run(&mut s, "drawing.center_line.inspect", json!({"line": copied_line}));
    for endpoint in ["a", "b"] {
        assert!(original["record"][endpoint].is_object());
        assert_eq!(copied["record"][endpoint], original["record"][endpoint]);
    }
    assert!(s.execute("drawing.sheet.delete", &json!({"sheet": sheet})).is_err());
    run(&mut s, "drawing.sheet.delete", json!({"sheet": sheet, "contents": "delete"}));
    assert!(s.execute("drawing.center_line.inspect", &json!({"line": copied_line})).is_err());
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line": line}))["status"], "ok");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line": copied_line}))["status"], "ok");
}

#[test]
fn centre_line_follows_model_edits_and_restores_on_undo() {
    let (mut s, view, _) = fixture();
    let added = run(
        &mut s,
        "drawing.center_line.add",
        json!({
            "view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0
        }),
    );
    let line = added["line"].clone();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let params = run(&mut s, "parameters.list", json!({"filter":"feature"}));
    let length = params["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(80.0)).unwrap()["name"].clone();
    run(&mut s, "parameters.change", json!({"name":length,"expression":"100 mm"}));
    run(&mut s, "drawing.open", json!({"drawing":drawing}));
    let changed = run(&mut s, "drawing.center_line.inspect", json!({"line":line}));
    assert_eq!(changed["status"], "ok");
    assert!((changed["points"][1][0].as_f64().unwrap() - 100.0).abs() < 1e-6);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing":drawing}));
    let restored = run(&mut s, "drawing.center_line.inspect", json!({"line":line}));
    assert_eq!(restored["status"], "ok");
    assert!((restored["points"][1][0].as_f64().unwrap() - 80.0).abs() < 1e-6);
}

#[test]
fn serde_error_conversion_keeps_the_original_message() {
    let error = serde_json::from_str::<Value>("{").unwrap_err();
    let message = error.to_string();
    assert!(matches!(EngineError::from(error), EngineError::Other(text) if text == message));
}

/// A holed box placed through an occurrence and a separate root body, with a front view.
fn placed_hole() -> (Session, u64, u64, usize) {
    let mut s = Session::default();
    let occurrence = run(&mut s, "component.create", json!({"name": "Bracket"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    let state = s.model.state();
    let centre = Vec3::new(40.0, 0.0, 15.0);
    let edge = state.body("Box").unwrap().mesh().edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6)).unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "operation": "new", "body_name": "Base"}));
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(9421)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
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
    (s, id, occurrence, edge)
}

fn refused_without_change(s: &mut Session, cmd: &str, params: Value, why: &str) {
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let steps = s.undo.len();
    let error = s.execute(cmd, &params).err().unwrap_or_else(|| panic!("accepted {cmd}: {params}"));
    assert!(error.to_string().contains(why), "{cmd} {params}: {error}");
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), (before, steps), "{cmd} {params}");
}

/// Each picked path must be drawn, including either endpoint of a line and a projected view's
/// inherited settings. A refusal changes neither the drawing nor its undo history.
#[test]
fn centre_marks_and_both_line_endpoints_require_drawn_occurrences() {
    let (mut s, view, occurrence, edge) = placed_hole();
    let v = ids::encode(view);
    let projected = run(&mut s, "drawing.view.projected", json!({"parent": v, "side": "right"}))["view"].as_str().unwrap().to_owned();
    let mark = |view: &str| json!({"view": view, "edge": {"body": "Box", "index": edge, "path": [occurrence]}, "overshoot_mm": 2.0});
    let on_part = json!({"point": [0, 0, 0], "path": [occurrence]});
    let on_root = json!([200, 0, 0]);
    let line = |view: &str, a: Value, b: Value| json!({"view": view, "a": a, "b": b, "overshoot_mm": 2.0});

    let added_mark = run(&mut s, ADD, mark(&v));
    assert_eq!(added_mark["status"], "ok");
    assert_eq!(added_mark["record"]["edge"]["path"], json!([occurrence]));
    for (a, b, slot) in [(on_part.clone(), on_root.clone(), "a"), (on_root.clone(), on_part.clone(), "b")] {
        let added = run(&mut s, "drawing.center_line.add", line(&v, a, b));
        assert_eq!(added["status"], "ok");
        assert_eq!(added["record"][slot]["path"], json!([occurrence]));
    }

    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [[occurrence]]}}));
    for (target, inherited) in [(&v, false), (&projected, true)] {
        let mut why = format!("view {target} doesn't draw that part: its hide leaves out occurrence path [{occurrence}]");
        if inherited {
            why.push_str(&format!(" (set on view {v})"));
        }
        refused_without_change(&mut s, ADD, mark(target), &why);
        refused_without_change(&mut s, "drawing.center_line.add", line(target, on_part.clone(), on_root.clone()), &why);
        refused_without_change(&mut s, "drawing.center_line.add", line(target, on_root.clone(), on_part.clone()), &why);
    }

    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": null, "source": {"occurrences": [[]]}}}));
    let why = format!("view {v} doesn't draw that part: its source draws only the occurrences it chose");
    refused_without_change(&mut s, ADD, mark(&v), &why);
    refused_without_change(&mut s, "drawing.center_line.add", line(&v, on_part.clone(), on_root.clone()), &why);
    refused_without_change(&mut s, "drawing.center_line.add", line(&v, on_root, on_part), &why);
}

/// A later hide or source exclusion keeps the annotations and warns until the edit is undone.
#[test]
fn centre_marks_and_lines_warn_when_their_view_leaves_the_part_out_later() {
    let (mut s, view, occurrence, edge) = placed_hole();
    let v = ids::encode(view);
    let mark = run(&mut s, ADD, json!({"view": v, "edge": {"body": "Box", "index": edge, "path": [occurrence]}, "overshoot_mm": 2.0}));
    let line = run(
        &mut s,
        "drawing.center_line.add",
        json!({"view": v, "a": {"point": [0, 0, 0], "path": [occurrence]}, "b": [200, 0, 0], "overshoot_mm": 2.0}),
    );
    assert_eq!(mark["status"], "ok");
    assert_eq!(line["status"], "ok");
    assert!(mark["warnings"].is_null() && line["warnings"].is_null());
    let cases = [
        (json!({"hide": [[occurrence]]}), format!("its hide leaves out occurrence path [{occurrence}]")),
        (json!({"source": {"occurrences": [[]]}}), "its source draws only the occurrences it chose".to_owned()),
    ];
    for (set, why) in cases {
        run(&mut s, "drawing.view.edit", json!({"view": v, "set": set}));
        let hidden_mark = run(&mut s, INSPECT, json!({"mark": mark["mark"]}));
        let hidden_line = run(&mut s, "drawing.center_line.inspect", json!({"line": line["line"]}));
        let warnings = json!([format!("view {v} doesn't draw this part now: {why}")]);
        assert_eq!((&hidden_mark["status"], &hidden_mark["record"], &hidden_mark["centre"]), (&json!("ok"), &mark["record"], &mark["centre"]));
        assert_eq!((&hidden_line["status"], &hidden_line["record"], &hidden_line["points"]), (&json!("ok"), &line["record"], &line["points"]));
        assert_eq!(hidden_mark["warnings"], warnings, "{hidden_mark}");
        assert_eq!(hidden_line["warnings"], warnings, "{hidden_line}");
        let mark_schema = crate::schema::output_schema_for::<crate::schema::drawing_centre_mark::MarkResult>();
        let line_schema = crate::schema::output_schema_for::<crate::schema::drawing_centre_line::LineResult>();
        assert!(crate::schema::tests::conforms(mark_schema.as_value(), mark_schema.as_value(), &hidden_mark), "{hidden_mark}");
        assert!(crate::schema::tests::conforms(line_schema.as_value(), line_schema.as_value(), &hidden_line), "{hidden_line}");
        run(&mut s, "edit.undo", json!({}));
        let restored_mark = run(&mut s, INSPECT, json!({"mark": mark["mark"]}));
        let restored_line = run(&mut s, "drawing.center_line.inspect", json!({"line": line["line"]}));
        assert_eq!(restored_mark["record"], mark["record"]);
        assert_eq!(restored_line["record"], line["record"]);
        assert!(restored_mark["warnings"].is_null() && restored_line["warnings"].is_null());
    }
}

/// Host references must not be read or retained as the geometry of another design's view.
#[test]
fn centre_annotations_do_not_read_or_reuse_host_geometry_for_another_design() {
    let (mut s, view, edge) = fixture();
    let mark = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": 2.0}))["mark"]
        .as_str()
        .unwrap()
        .to_owned();
    let line =
        run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0}))["line"]
            .as_str()
            .unwrap()
            .to_owned();
    let (mark_id, line_id) = (ids::decode(&mark).unwrap(), ids::decode(&line).unwrap());
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    crate::drawing_scene::extract(&mut s, sheet).unwrap();
    let drawing = s.drawing("test").unwrap().clone();
    crate::drawing_scene::settle(&mut s, &drawing);
    let host = crate::drawing_scene::extract(&mut s, sheet).unwrap();
    assert!(host.scene.groups.iter().any(|g| g.object == mark_id) && host.scene.groups.iter().any(|g| g.object == line_id));

    // The linked design is a real, readable file with different geometry. Reading it as a
    // drawing source is a later upstream feature; never substitute the host's references.
    let folder = crate::tests::Folder::new("centre-another-design");
    let path = folder.path("foreign.sc");
    let mut foreign = Session::default();
    run(&mut foreign, "solid.box", json!({"length": 24, "width": 12, "height": 8, "body_name": "Foreign"}));
    run(&mut foreign, "file.save", json!({"path": path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path}));
    assert!(reopened.model.state().body("Foreign").is_some());
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    drawing.sources[0].path = Some(path);
    drawing.validate().unwrap();
    let source = drawing.sources[0].id;
    assert!(matches!(s.drawn(&drawing, source), Err(crate::Undrawn::Linked)));
    s.doc_mut().put_drawing(Arc::new(drawing));
    let saved = s.drawing("test").unwrap().to_json().unwrap();
    for (cmd, params) in [
        (ADD, json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": 2.0})),
        (EDIT, json!({"mark": mark, "overshoot_mm": 3.0})),
        (INSPECT, json!({"mark": mark})),
        ("drawing.center_line.add", json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0})),
        ("drawing.center_line.edit", json!({"line": line, "overshoot_mm": 3.0})),
        ("drawing.center_line.inspect", json!({"line": line})),
    ] {
        let why = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(why.contains("another design"), "{cmd}: {why}");
        assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), saved, "{cmd} changed the drawing");
    }
    let drawing = s.drawing("test").unwrap().clone();
    let once = crate::drawing_scene::build(&s, &drawing, sheet).unwrap();
    let shown = crate::drawing_scene::extract(&mut s, sheet).unwrap();
    for (path, scene) in [("one-shot", &once.scene), ("cached", shown.scene.as_ref())] {
        assert!(!scene.groups.iter().any(|g| g.object == mark_id || g.object == line_id), "{path} retained host annotations");
    }
    for failures in [&once.annotation_failures, &shown.annotation_failures] {
        for id in [mark_id, line_id] {
            assert!(failures.iter().any(|f| f.object == id && f.reason.contains("another design")), "{failures:?}");
        }
    }
    // Reusing the cached linked answer after returning to the host would hide valid annotations.
    let mut drawing = (**s.drawing("test").unwrap()).clone();
    drawing.sources[0].path = None;
    drawing.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(drawing));
    let restored = crate::drawing_scene::extract(&mut s, sheet).unwrap();
    assert!(restored.scene.groups.iter().any(|g| g.object == mark_id));
    assert!(restored.scene.groups.iter().any(|g| g.object == line_id));
}

const CIRCLE_ADD: &str = "drawing.center_circle.add";
const CIRCLE_INSPECT: &str = "drawing.center_circle.inspect";

/// A 100 x 10 x 100 plate with holes of radius 4 through it, one cut each, at `holes` (x, z), and
/// a front view that sees every hole face-on. Answers each hole's front rim edge, in hole order.
fn plate(holes: &[[f64; 2]]) -> (Session, u64, Vec<usize>) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 10, "height": 100, "body_name": "Plate"}));
    for (i, [x, z]) in holes.iter().enumerate() {
        let name = format!("Hole {}", i + 1);
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 4, "height": 12, "base": [x, -1, z], "axis": "Y", "operation": "cut", "targets": ["Plate"], "name": name}),
        );
    }
    let state = s.model.state();
    let mesh = state.body("Plate").unwrap().mesh();
    let rims = holes
        .iter()
        .map(|[x, z]| {
            let centre = Vec3::new(*x, 0.0, *z);
            mesh.edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - 4.0).abs() < 1e-6)).unwrap()
        })
        .collect();
    run(&mut s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(19942)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([200.0, 150.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    (s, id, rims)
}

/// `n` holes evenly round a 30 mm radius about (50, 50), the first at `from` degrees.
fn bolt_circle(n: usize, from: f64) -> Vec<[f64; 2]> {
    (0..n).map(|i| (from + 360.0 * i as f64 / n as f64).to_radians()).map(|a| [50.0 + 30.0 * a.det_cos(), 50.0 + 30.0 * a.det_sin()]).collect()
}

fn circle_params(view: u64, rims: &[usize]) -> Value {
    let holes: Vec<Value> = rims.iter().map(|edge| json!({"body": "Plate", "index": edge})).collect();
    json!({"view": ids::encode(view), "holes": holes, "overshoot_mm": 2.0})
}

#[test]
fn a_pitch_circle_goes_through_its_holes_and_follows_them() {
    for n in [3, 4, 6] {
        let (mut s, view, rims) = plate(&bolt_circle(n, 15.0));
        let before = s.drawing("test").unwrap().to_json().unwrap();
        let added = run(&mut s, CIRCLE_ADD, circle_params(view, &rims));
        assert_eq!(added["status"], "ok", "{n}: {added}");
        assert!((added["radius_mm"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{n}: {added}");
        let centre = &added["centre"];
        assert!((centre[0].as_f64().unwrap() - 50.0).abs() < 1e-9 && (centre[2].as_f64().unwrap() - 50.0).abs() < 1e-9, "{centre}");
        assert_eq!(added["holes"].as_array().unwrap().len(), n);
        let circle = added["circle"].clone();
        assert_eq!(run(&mut s, "drawing.center_circle.edit", json!({"circle": circle, "overshoot_mm": 3.0}))["changed"], json!(["overshoot_mm"]));
        run(&mut s, "drawing.center_circle.remove", json!({"circle": circle}));
        assert!(s.execute(CIRCLE_INSPECT, &json!({"circle": circle})).is_err());
        for _ in 0..3 {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    }
    // A hole made larger keeps the circle; a hole deleted leaves it lost until the undo.
    let (mut s, view, rims) = plate(&bolt_circle(4, 0.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let list = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let size = list["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(4.0)).unwrap()["name"].clone();
    run(&mut s, "parameters.change", json!({"name": size, "expression": "5 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let changed = run(&mut s, CIRCLE_INSPECT, json!({"circle": circle}));
    assert_eq!(changed["status"], "ok", "{changed}");
    let radii: Vec<f64> = changed["holes"].as_array().unwrap().iter().map(|h| h["radius_mm"].as_f64().unwrap()).collect();
    assert!(radii.iter().any(|r| (r - 5.0).abs() < 1e-9) && radii.iter().any(|r| (r - 4.0).abs() < 1e-9), "{radii:?}");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Hole 2"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let lost = run(&mut s, CIRCLE_INSPECT, json!({"circle": circle}));
    assert_eq!(lost["status"], "lost", "{lost}");
    assert!(lost.get("centre").is_none());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(run(&mut s, CIRCLE_INSPECT, json!({"circle": circle}))["status"], "ok");
}

#[test]
fn a_pitch_circle_is_refused_unless_every_centre_is_on_it() {
    let mut off = bolt_circle(4, 0.0);
    off[2][0] -= 0.1;
    let line = [[20.0, 50.0], [50.0, 50.0], [80.0, 50.0]];
    for (holes, why) in [(off, "off it"), (line.to_vec(), "one line")] {
        let (mut s, view, rims) = plate(&holes);
        let before = s.drawing("test").unwrap().to_json().unwrap();
        let refused = s.execute(CIRCLE_ADD, &circle_params(view, &rims)).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
        assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    }
}

#[test]
fn a_pitch_circle_needs_its_holes_face_on_and_sound_input() {
    let (mut s, view, rims) = plate(&bolt_circle(4, 45.0));
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let refuse = |s: &mut Session, params: Value, why: &str| {
        let refused = s.execute(CIRCLE_ADD, &params).unwrap_err().to_string();
        assert!(refused.contains(why), "{why}: {refused}");
    };
    refuse(&mut s, circle_params(view, &rims[..2]), "3 to 1024 holes");
    refuse(&mut s, circle_params(view, &[]), "3 to 1024 holes");
    refuse(&mut s, circle_params(view, &vec![rims[0]; 1025]), "3 to 1024 holes");
    refuse(&mut s, circle_params(view, &[rims[0], rims[1], rims[0]]), "twice");
    for overshoot in [-1.0, 1e9] {
        let mut params = circle_params(view, &rims);
        params["overshoot_mm"] = json!(overshoot);
        refuse(&mut s, params, "overshoot");
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
    // The top view sees every hole edge-on: no circle.
    let mut d = (**s.drawing("test").unwrap()).clone();
    let top = d.allocate_id(&mut ids::IdSource::seeded(19943)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    d.add_views([Arc::new(View {
        id: top,
        sheet,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Top) },
        place: ViewPlace::At([200.0, 50.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert!(s.execute(CIRCLE_ADD, &circle_params(top, &rims)).is_err());
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn a_pitch_circle_draws_two_chain_half_circles_and_a_radial_line_per_hole() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::record::Seg2;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let (mut s, view, rims) = plate(&bolt_circle(4, 45.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let id = ids::decode(circle.as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    // The view draws on its job: wait for it, so the circle is resolved on the view as drawn.
    crate::drawing_scene::extract(&mut s, sheet).unwrap();
    let drawing = s.drawing("test").unwrap().clone();
    crate::drawing_scene::settle(&mut s, &drawing);
    let scene = crate::drawing_scene::extract(&mut s, sheet).unwrap();
    let group = scene.scene.groups.iter().find(|g| g.object == id).unwrap_or_else(|| panic!("not drawn: {:?}", scene.annotation_failures));
    assert_eq!(group.kind, ObjectKind::CentreLine);
    let paths: Vec<_> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Stroke { path, pattern: Some(_), .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    // Two half circles about one centre, split a quarter turn either side of the first hole, so a
    // dash sits on the first hole and opposite it.
    let round: Vec<_> = paths.iter().flatten().filter(|seg| matches!(seg, Seg2::Arc { .. })).collect();
    let [Seg2::Arc { center, radius, start, sweep }, Seg2::Arc { center: other, radius: r2, start: s2, sweep: w2 }] = round.as_slice() else {
        panic!("{round:?}")
    };
    for (r, w) in [(radius, sweep), (r2, w2)] {
        assert!((r - 30.0).abs() < 1e-9 && (w - PI).abs() < 1e-12, "{round:?}");
    }
    assert!(center.dist(*other) < 1e-9, "{round:?}");
    // The same angle, a whole number of turns apart.
    let same = |a: f64, b: f64| ((a - b).rem_euclid(TAU) + 1e-9).rem_euclid(TAU) < 2e-9;
    assert!(same(*s2, start + PI), "together a full turn: {round:?}");
    let radial: Vec<_> = paths.iter().flatten().filter_map(|seg| if let Seg2::Line { a, b } = seg { Some((*a, *b)) } else { None }).collect();
    assert_eq!(radial.len(), 4, "{radial:?}");
    let first = (radial[0].0 + radial[0].1) * 0.5 - *center;
    assert!(same(*start, first.y.det_atan2(first.x) - FRAC_PI_2), "split a quarter turn before the first hole: {round:?} {first:?}");
    for (a, b) in radial {
        // 2 x (hole radius 4 + overshoot 2), along the line from the circle's centre.
        assert!((a.dist(b) - 12.0).abs() < 1e-9, "{a:?} {b:?}");
        assert!((b - a).cross(a - *center).abs() < 1e-6 * a.dist(*center), "radial: {a:?} {b:?} about {center:?}");
    }
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let deleted = run(&mut s, "selection.delete", json!({"items": [{"type": "drawing", "drawing": drawing, "object": circle}]}));
    assert_eq!(deleted["centre_circles"], json!([circle]));
    assert!(s.execute(CIRCLE_INSPECT, &json!({"circle": circle})).is_err());
}

/// A hole on a pitch circle has no cross of its own, but someone can still add one with the centre
/// mark tool: the two are separate annotations, both are drawn, and removing either keeps the other.
#[test]
fn a_hole_on_a_pitch_circle_can_still_take_its_own_centre_mark() {
    let (mut s, view, rims) = plate(&bolt_circle(4, 45.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let mark = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"body": "Plate", "index": rims[0]}, "overshoot_mm": 2.0}))["mark"].clone();
    let id = |v: &Value| ids::decode(v.as_str().unwrap()).unwrap();
    let (circle_id, mark_id) = (id(&circle), id(&mark));
    // The view draws on its job: wait for it, then say which of the two the sheet shows.
    let drawn = |s: &mut Session| {
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        crate::drawing_scene::extract(s, sheet).unwrap();
        let drawing = s.drawing("test").unwrap().clone();
        crate::drawing_scene::settle(s, &drawing);
        let scene = crate::drawing_scene::extract(s, sheet).unwrap();
        [circle_id, mark_id].map(|object| scene.scene.groups.iter().any(|g| g.object == object))
    };
    assert_eq!(drawn(&mut s), [true, true], "the circle and the hole's own cross");
    run(&mut s, "drawing.center_circle.remove", json!({"circle": circle}));
    assert_eq!(drawn(&mut s), [false, true], "removing the circle keeps the cross");
    assert_eq!(run(&mut s, INSPECT, json!({"mark": mark}))["status"], "ok");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, REMOVE, json!({"mark": mark}));
    assert_eq!(drawn(&mut s), [true, false], "removing the cross keeps the circle");
    assert_eq!(run(&mut s, CIRCLE_INSPECT, json!({"circle": circle}))["status"], "ok");
}

#[test]
fn copying_a_view_copies_its_pitch_circle() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let original = run(&mut s, CIRCLE_ADD, circle_params(view, &rims));
    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": ids::encode(view), "sheet": sheet}));
    let copied = run(&mut s, "drawing.view.inspect", json!({"view": copy["view"]}))["centre_circles"][0].clone();
    assert_ne!(copied, original["circle"]);
    assert_eq!(run(&mut s, CIRCLE_INSPECT, json!({"circle": copied}))["record"]["holes"], original["record"]["holes"]);
    run(&mut s, "drawing.sheet.delete", json!({"sheet": sheet, "contents": "delete"}));
    assert!(s.execute(CIRCLE_INSPECT, &json!({"circle": copied})).is_err());
    assert_eq!(run(&mut s, CIRCLE_INSPECT, json!({"circle": original["circle"]}))["status"], "ok");
}

/// A pitch circle keeps its holes when their body is renamed, as a centre mark does.
#[test]
fn renaming_the_body_keeps_its_pitch_circle() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 15.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    crate::drawing_scene::tests::in_the_model(&mut s, "body.rename", json!({"body": "Plate", "name": "Base"}));
    let renamed = run(&mut s, CIRCLE_INSPECT, json!({"circle": circle}));
    assert_eq!(renamed["status"], "ok", "{renamed}");
    assert!(renamed["record"]["holes"].as_array().unwrap().iter().all(|hole| hole["body"] == "Base"), "{renamed}");
}

const FROM_HOLES: &str = "drawing.center_marks.from_holes";

/// Adding, inspecting and making pitch circles read the model, so a stale one is brought up to date
/// first, as a centre line's do.
#[test]
fn pitch_circle_add_inspect_and_from_holes_refresh_a_stale_model() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 15.0));
    s.model.results[0].stale = true;
    let added = run(&mut s, CIRCLE_ADD, circle_params(view, &rims));
    assert!(!s.model.is_stale());
    assert_eq!(added["status"], "ok", "{added}");
    s.model.results[0].stale = true;
    assert_eq!(run(&mut s, CIRCLE_INSPECT, json!({"circle": added["circle"]}))["status"], "ok");
    assert!(!s.model.is_stale());
    s.model.results[0].stale = true;
    assert_eq!(run(&mut s, FROM_HOLES, circle_params(view, &rims[..1]))["made"], "mark");
    assert!(!s.model.is_stale());
}

/// A pitch circle picked with its view, as a box selection takes both, moves with the view: the
/// move goes ahead and says the circle stays on its holes.
#[test]
fn a_pitch_circle_moves_with_its_view() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 15.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let reply = run(&mut s, "drawing.object.move", json!({"objects": [ids::encode(view), circle], "by_mm": [10, 0]}));
    assert_eq!(reply["moved"], json!([ids::encode(view)]), "{reply}");
    assert_eq!(reply["not_moved"][0]["object"], circle, "{reply}");
}

/// The centre mark tool's one command: holes picked in one view make a centre mark (1 hole), a
/// centre mark on each and a centre line between them (2), or a pitch circle (3 or more), each as
/// one undo step. One hole a pitch circle already holds still gets its own mark.
#[test]
fn picked_holes_make_a_mark_a_line_or_a_pitch_circle_in_one_step() {
    let (mut s, view, rims) = plate(&bolt_circle(4, 45.0));
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let cases: [(&[usize], &str, [usize; 3]); 4] =
        [(&rims[..1], "mark", [1, 0, 0]), (&rims[..2], "line", [3, 1, 0]), (&rims, "circle", [3, 1, 1]), (&rims[2..3], "mark", [4, 1, 1])];
    for (holes, made, counts) in cases {
        let steps = s.undo.len();
        let reply = run(&mut s, FROM_HOLES, circle_params(view, holes));
        assert_eq!(reply["made"], made, "{} holes: {reply}", holes.len());
        let d = s.drawing("test").unwrap();
        assert_eq!([d.centre_marks.len(), d.centre_lines.len(), d.centre_circles.len()], counts, "{} holes", holes.len());
        assert_eq!(s.undo.len(), steps + 1, "{} holes: one undo step", holes.len());
        for mark in reply["marks"].as_array().unwrap() {
            assert_eq!(run(&mut s, INSPECT, json!({"mark": mark}))["status"], "ok", "{reply}");
        }
        for line in reply["lines"].as_array().unwrap() {
            assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line": line}))["status"], "ok", "{reply}");
        }
        for circle in reply["circles"].as_array().unwrap() {
            let found = run(&mut s, CIRCLE_INSPECT, json!({"circle": circle}));
            assert!((found["radius_mm"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{found}");
        }
    }
    for _ in 0..4 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);
}

#[test]
fn picked_holes_are_refused_with_nothing_changed() {
    let mut off = bolt_circle(4, 0.0);
    off[2][0] -= 0.1;
    let (mut s, view, rims) = plate(&off);
    let state = s.model.state();
    // The plate's bottom front edge, a straight one.
    let straight =
        state.body("Plate").unwrap().mesh().edges.iter().position(|line| line.iter().all(|p| p.y.abs() < 1e-9 && p.z.abs() < 1e-9)).unwrap();
    let before = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
    let refuse = |s: &mut Session, params: Value, why: &str| {
        let refused = s.execute(FROM_HOLES, &params).unwrap_err().to_string();
        assert!(refused.contains(why), "{why}: {refused}");
        assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), before, "{why}");
    };
    refuse(&mut s, circle_params(view, &[]), "1 to 1024 holes");
    refuse(&mut s, circle_params(view, &vec![rims[0]; 1025]), "1 to 1024 holes");
    refuse(&mut s, circle_params(view, &[rims[0], rims[0]]), "twice");
    refuse(&mut s, circle_params(view, &[rims[0], rims[1], rims[0]]), "twice");
    refuse(&mut s, circle_params(view, &rims), "off it");
    for overshoot in [-1.0, 1e9] {
        let mut params = circle_params(view, &rims[..1]);
        params["overshoot_mm"] = json!(overshoot);
        refuse(&mut s, params, "overshoot");
    }
    // A straight edge is no hole: whatever the words, nothing is added.
    assert!(s.execute(FROM_HOLES, &circle_params(view, &[straight])).is_err());
    assert!(s.execute(FROM_HOLES, &circle_params(view, &[rims[0], straight])).is_err());
    assert_eq!((s.drawing("test").unwrap().to_json().unwrap(), s.undo.len()), before);
}

/// A drag on one end of a centre mark or centre line runs one edit with `end`: only that end changes,
/// in one undo step, and the same length again changes nothing. Evened out again, the drawing saves as
/// it did before. Without `end`, every end takes the one length. A length that is no number, negative
/// or longer than a sheet, and an end the record doesn't have, are refused with nothing changed.
#[test]
fn one_end_of_a_mark_or_line_edits_in_one_undo_step() {
    const LINE_EDIT: &str = "drawing.center_line.edit";
    let (mut s, view, edge) = fixture();
    let mark = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"body": "Box", "index": edge}, "overshoot_mm": 2.0}))["mark"].clone();
    let line =
        run(&mut s, "drawing.center_line.add", json!({"view": ids::encode(view), "a": [0, 0, 0], "b": [80, 0, 0], "overshoot_mm": 2.0}))["line"]
            .clone();
    let saved = |s: &Session| s.drawing("test").unwrap().to_json().unwrap();
    let mark_record = |s: &mut Session| run(s, INSPECT, json!({"mark": mark}))["record"].clone();
    let even = saved(&s);
    assert!(!even.contains("end_overshoot_mm"), "{even}");

    let steps = s.undo.len();
    assert_eq!(run(&mut s, EDIT, json!({"mark": mark, "overshoot_mm": 9.0, "end": "+x"}))["changed"], json!(["end_overshoot_mm"]));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let record = mark_record(&mut s);
    assert_eq!((&record["overshoot_mm"], &record["end_overshoot_mm"]), (&json!(2.0), &json!([9.0, 2.0, 2.0, 2.0])), "only +x");
    assert_eq!(run(&mut s, EDIT, json!({"mark": mark, "overshoot_mm": 9.0, "end": "+x"}))["changed"], json!([]));
    assert_eq!(s.undo.len(), steps + 1, "the same length again adds no step");
    let uneven = saved(&s);

    assert_eq!(run(&mut s, EDIT, json!({"mark": mark, "overshoot_mm": 2.0, "end": "+x"}))["changed"], json!(["end_overshoot_mm"]));
    assert_eq!(saved(&s), even, "even again: saved as before, with no ends of their own");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s), uneven, "undo puts the uneven arms back");

    assert_eq!(run(&mut s, EDIT, json!({"mark": mark, "overshoot_mm": 3.0}))["changed"], json!(["overshoot_mm", "end_overshoot_mm"]));
    let record = mark_record(&mut s);
    assert_eq!((&record["overshoot_mm"], record.get("end_overshoot_mm")), (&json!(3.0), None), "without `end` every arm takes it");

    let steps = s.undo.len();
    assert_eq!(run(&mut s, LINE_EDIT, json!({"line": line, "overshoot_mm": 7.0, "end": "b"}))["changed"], json!(["end_overshoot_mm"]));
    assert_eq!(s.undo.len(), steps + 1);
    let record = run(&mut s, "drawing.center_line.inspect", json!({"line": line}))["record"].clone();
    assert_eq!((&record["overshoot_mm"], &record["end_overshoot_mm"]), (&json!(2.0), &json!([2.0, 7.0])), "only past b");

    for (cmd, params, why) in [
        (EDIT, json!({"mark": mark, "overshoot_mm": null, "end": "+y"}), "overshoot_mm"),
        (EDIT, json!({"mark": mark, "overshoot_mm": -1.0, "end": "+y"}), "overshoot"),
        (EDIT, json!({"mark": mark, "overshoot_mm": 1e9, "end": "-y"}), "overshoot"),
        (EDIT, json!({"mark": mark, "overshoot_mm": 4.0, "end": "up"}), "`end` must be one of +x, +y, -x, -y"),
        (EDIT, json!({"mark": mark, "overshoot_mm": 4.0, "end": "a"}), "`end` must be one of +x, +y, -x, -y"),
        (LINE_EDIT, json!({"line": line, "overshoot_mm": null, "end": "a"}), "overshoot_mm"),
        (LINE_EDIT, json!({"line": line, "overshoot_mm": -1.0, "end": "a"}), "overshoot"),
        (LINE_EDIT, json!({"line": line, "overshoot_mm": 1e9, "end": "b"}), "overshoot"),
        (LINE_EDIT, json!({"line": line, "overshoot_mm": 4.0, "end": "+x"}), "`end` must be one of a, b"),
    ] {
        refused_without_change(&mut s, cmd, params, why);
    }
}
