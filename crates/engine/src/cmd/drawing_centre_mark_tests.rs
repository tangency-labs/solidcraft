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

/// A mark on an open arc seen obliquely, turned to lie along an edge (#35593 with #32487): each arm
/// runs 2 mm past the rim along the way it points itself. The plate's long edges are in the arc's
/// plane, so along them its 6 mm radius is foreshortened as they are, by the root of 2/3, and square
/// to them on paper by the root of 2/5: 3 mm times each at half scale. The view is turned on its
/// sheet to 0 and 90 degrees, and to 75, where the edge lies at 45 degrees and the +x arm may take
/// either of its two ways.
#[test]
fn an_oblique_mark_along_an_edge_reaches_past_the_rim_each_way_it_points() {
    let (mut s, split, ..) = split_arc_plate();
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "iso", "scale": "1:2"}))["view"].clone();
    let mark = run(&mut s, ADD, json!({"view": view, "edge": {"body": "Plate", "index": split[0]}, "overshoot_mm": 2.0}))["mark"].clone();
    run(&mut s, ALIGN, json!({"marks": [mark], "edge": [50, 0, 0]}));
    let id = ids::decode(mark.as_str().unwrap()).unwrap();
    let (along, square) = (3.0 * cad_geom::det::sqrt(2.0 / 3.0) + 2.0, 3.0 * cad_geom::det::sqrt(2.0 / 5.0) + 2.0);
    for rotation in [0, 75, 90] {
        if rotation != 0 {
            run(&mut s, "drawing.view.edit", json!({"view": view, "set": {"rotation": rotation}}));
        }
        let drawing = s.drawing("test").unwrap().clone();
        let scene = crate::drawing_scene::build(&s, &drawing, drawing.sheets[0].id).unwrap();
        let drawn = scene.centres.iter().find(|m| m.object == id).unwrap();
        assert_eq!(drawn.ends.len(), 4);
        // The plate's long edges fall 30 degrees to the right in this view, before it is turned.
        let (sin, cos) = f64::from(rotation - 30).to_radians().det_sin_cos();
        for end in &drawn.ends {
            let arm = end.end_mm - end.from_mm;
            let (half, off) = (arm.len() / 2.0, (arm.x * sin - arm.y * cos).abs() / arm.len());
            let want = if off < 0.5 { along } else { square };
            assert!((half - want).abs() < 1e-7, "{rotation}: {end:?} has half-length {half}, not {want}");
            assert!(off < 1e-7 || off > 1.0 - 1e-7, "{rotation}: {end:?} lies along the edge or square to it");
        }
    }
}

/// A dimension between centre marks on open arcs seen obliquely (#35593 with #32487) reads between
/// their centres: 40 mm apart, across this isometric view 40 over the root of 2. Its extension
/// lines start past the marks' arms, which run 2 mm past the rim as the view draws it: up and down,
/// the 6 mm radius times the root of 2/3.
#[test]
fn a_dimension_between_oblique_marks_starts_past_the_arms_the_view_draws() {
    let (mut s, split, _, right) = split_arc_plate();
    let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "iso", "scale": "1:1"}))["view"].clone();
    let [a, b] = [split[0], right].map(|index| {
        let mark = run(&mut s, ADD, json!({"view": view, "edge": {"body": "Plate", "index": index}, "overshoot_mm": 2.0}))["mark"].clone();
        json!({ "mark": mark })
    });
    let on = ids::decode(view.as_str().unwrap()).unwrap();
    let mut params = centres(on, a, b);
    params["kind"]["centres"]["direction"] = json!("horizontal");
    let added = run(&mut s, DIMENSION_ADD, params);
    assert_eq!((added["status"].as_str(), added["text"].as_str()), (Some("ok"), Some("28.28")), "{added}");
    let drawing = s.drawing("test").unwrap().clone();
    let read = s.doc.resolve_dimensions(&s.model, &drawing, &[ids::decode(added["dimension"].as_str().unwrap()).unwrap()]).unwrap();
    let up = drawing.resolve_view(on).unwrap().basis.y;
    let arm = 6.0 * cad_geom::det::sqrt(2.0 / 3.0) + 2.0;
    for (reach, x) in read[0].reach.iter().zip([30.0, 70.0]) {
        let [[p, q]] = reach.as_slice() else { panic!("one arm at each end: {reach:?}") };
        let centre = Vec3::new(x, 0.0, 20.0);
        let ends = [centre - up * arm, centre + up * arm];
        assert!(p.dist(ends[0]) < 1e-6 && q.dist(ends[1]) < 1e-6, "{reach:?}, not {ends:?}");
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

/// A pitch circle left lost by a deleted hole takes no new dimension: it would save with no value.
/// Its circle stays, and comes back with the hole on undo (#32487).
#[test]
fn a_lost_pitch_circle_takes_no_new_dimension() {
    let (mut s, view, rims) = plate(&bolt_circle(4, 0.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Hole 2"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(run(&mut s, CIRCLE_INSPECT, json!({"circle": circle}))["status"], "lost");
    let before = s.drawing("test").unwrap().to_json().unwrap();
    assert!(s.execute(DIMENSION_ADD, &pitch(view, &circle, None)).is_err(), "refused");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "nothing added");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(run(&mut s, DIMENSION_ADD, pitch(view, &circle, None))["status"], "ok", "found again, it takes one");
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

/// Asked for `from_centre`, a pitch circle's radial lines start at the circle's centre and end where
/// they do without it, `overshoot_mm` past each hole's rim. It is off unless asked for and then
/// leaves nothing in the file, and an edit changes only what it names (#33884).
#[test]
fn a_pitch_circles_lines_can_start_at_its_centre() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    // Each radial line's ends, by how far out from the view's middle they are (1:1, holes 30 mm out).
    let reach = |s: &mut Session, circle: &Value| -> Vec<[f64; 2]> {
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        crate::drawing_scene::extract(s, sheet).unwrap();
        let drawing = s.drawing("test").unwrap().clone();
        crate::drawing_scene::settle(s, &drawing);
        let scene = crate::drawing_scene::extract(s, sheet).unwrap();
        let id = ids::decode(circle.as_str().unwrap()).unwrap();
        let group = scene.scene.groups.iter().find(|g| g.object == id).unwrap();
        let paths = group.items.iter().filter_map(|item| match item {
            solidcraft_geom::paper::Item::Stroke { path, .. } => Some(path.as_slice()),
            _ => None,
        });
        let centre = paths
            .clone()
            .find_map(|path| match path {
                [cad_values::Seg2::Arc { center, .. }] => Some(*center),
                _ => None,
            })
            .unwrap();
        paths
            .filter_map(|path| match path {
                [cad_values::Seg2::Line { a, b }] => Some([a.dist(centre), b.dist(centre)]),
                _ => None,
            })
            .collect()
    };
    let near = |found: &[[f64; 2]], want: [f64; 2]| {
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.iter().all(|ends| (ends[0] - want[0]).abs() < 1e-9 && (ends[1] - want[1]).abs() < 1e-9), "{found:?}, not {want:?}");
    };
    let plain = run(&mut s, CIRCLE_ADD, circle_params(view, &rims));
    assert!(plain["record"].get("from_centre").is_none(), "{plain}");
    near(&reach(&mut s, &plain["circle"]), [24.0, 36.0]);

    let edit = |s: &mut Session, change: Value| {
        let mut params = json!({"circle": plain["circle"]});
        params.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        run(s, "drawing.center_circle.edit", params)["changed"].clone()
    };
    assert_eq!(edit(&mut s, json!({"from_centre": true})), json!(["from_centre"]));
    near(&reach(&mut s, &plain["circle"]), [0.0, 36.0]);
    assert_eq!(edit(&mut s, json!({"from_centre": true})), json!([]), "as it was: nothing to undo");
    assert_eq!(edit(&mut s, json!({"overshoot_mm": 5.0})), json!(["overshoot_mm"]));
    near(&reach(&mut s, &plain["circle"]), [0.0, 39.0]);
    let nothing = s.execute("drawing.center_circle.edit", &json!({"circle": plain["circle"]})).unwrap_err().to_string();
    assert!(nothing.contains("overshoot_mm, from_centre or both"), "{nothing}");
    let saved = s.drawing("test").unwrap().to_json().unwrap();
    assert_eq!(solidcraft_doc::drawing::Drawing::from_json(&saved).unwrap().to_json().unwrap(), saved);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    near(&reach(&mut s, &plain["circle"]), [24.0, 36.0]);

    // The Center Line tool's command takes it too; one or two holes make no radial lines.
    let mut params = circle_params(view, &rims);
    params["from_centre"] = json!(true);
    let made = run(&mut s, "drawing.center_marks.from_holes", params.clone());
    near(&reach(&mut s, &made["circles"][0]), [0.0, 36.0]);
    params["holes"].as_array_mut().unwrap().truncate(2);
    assert_eq!(run(&mut s, "drawing.center_marks.from_holes", params)["made"], "line");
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

const DIMENSION_ADD: &str = "drawing.dimension.add";
const DIMENSION_EDIT: &str = "drawing.dimension.edit";
const DIMENSION_INSPECT: &str = "drawing.dimension.inspect";

fn pitch(view: u64, circle: &Value, diameter: Option<bool>) -> Value {
    let mut kind = json!({"circle": circle});
    if let Some(diameter) = diameter {
        kind["diameter"] = json!(diameter);
    }
    json!({"view": ids::encode(view), "kind": {"pitch": kind}})
}

/// A pitch circle's dimension reads the circle's diameter, its PCD, by default and its radius when
/// asked, by the circle's id. Its text starts as the drawing's text for new ones, `{value} PCD`,
/// copied into it: it stays editable, and a later change of the drawing's text leaves it alone.
/// A circle the drawing doesn't have is refused, and so are a direction and a reading.
#[test]
fn a_pitch_circle_dimension_reads_its_diameter_as_a_pcd() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let pcd = run(&mut s, DIMENSION_ADD, pitch(view, &circle, None));
    assert_eq!((pcd["status"].as_str(), pcd["text"].as_str()), (Some("ok"), Some("⌀60.00 PCD")), "{pcd}");
    assert!((pcd["value"].as_f64().unwrap() - 60.0).abs() < 1e-9, "{pcd}");
    assert_eq!(pcd["record"]["kind"], json!({"pitch": {"circle": circle, "diameter": true}}));
    assert_eq!(pcd["record"]["override_text"], "{value} PCD", "its own copy of the drawing's text");
    let radius = run(&mut s, DIMENSION_ADD, pitch(view, &circle, Some(false)));
    assert_eq!(radius["text"], "R30.00 PCD", "{radius}");
    assert!((radius["value"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{radius}");

    let id = pcd["dimension"].clone();
    run(&mut s, DIMENSION_EDIT, json!({"dimension": id, "set": {"override_text": "{value} B.C.", "diameter": false}}));
    assert_eq!(run(&mut s, DIMENSION_INSPECT, json!({"dimension": id}))["text"], "R30.00 B.C.");
    let set = run(&mut s, "drawing.center_style.set", json!({"pitch_text": "{value} PCD TYP"}));
    assert_eq!(
        (set["changed"].clone(), set["own"].clone(), set["style"]["pitch_text"].clone()),
        (json!(["pitch_text"]), json!(true), json!("{value} PCD TYP"))
    );
    assert_eq!(run(&mut s, DIMENSION_INSPECT, json!({"dimension": id}))["text"], "R30.00 B.C.", "placed before: its own text");
    assert_eq!(run(&mut s, DIMENSION_ADD, pitch(view, &circle, None))["text"], "⌀60.00 PCD TYP");
    let given = json!({"view": ids::encode(view), "kind": {"pitch": {"circle": circle}}, "override_text": "PCD {value}"});
    assert_eq!(run(&mut s, DIMENSION_ADD, given)["text"], "PCD ⌀60.00", "a text given wins");
    let back = run(&mut s, "drawing.center_style.set", json!({"pitch_text": null}));
    assert_eq!((back["own"].clone(), back["style"]["pitch_text"].clone()), (json!(false), json!("{value} PCD")), "{back}");

    let before = s.drawing("test").unwrap().to_json().unwrap();
    let no_circle = s.execute(DIMENSION_ADD, &pitch(view, &json!(ids::encode(view)), None)).unwrap_err().to_string();
    assert!(no_circle.contains("the drawing has no pitch circle"), "{no_circle}");
    let direction = json!({"dimension": id, "set": {"direction": "horizontal"}});
    let refused = s.execute(DIMENSION_EDIT, &direction).unwrap_err().to_string();
    assert!(refused.contains("a pitch circle's dimension has only `diameter`"), "{refused}");
    assert!(s.execute("drawing.center_style.set", &json!({"pitch_text": "{count} PCD"})).is_err(), "a text a dimension can't show");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");
}

/// A pitch circle's dimension follows its holes as the model moves them, is lost while its circle is
/// deleted, saying why, and an undo of the delete finds the circle again. A view copied with it
/// copies the dimension onto the circle's copy.
#[test]
fn a_pitch_circle_dimension_follows_its_holes_and_is_lost_while_the_circle_is_deleted() {
    use solidcraft_doc::drawing::dimension::DimensionKind;

    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let id = run(&mut s, DIMENSION_ADD, pitch(view, &circle, None))["dimension"].clone();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let nearer = (0..3).map(|i| (90.0 + 120.0 * f64::from(i)).to_radians()).map(|a| [50.0 + 20.0 * a.det_cos(), 50.0 + 20.0 * a.det_sin()]);
    for (i, [x, z]) in nearer.enumerate() {
        run(&mut s, "timeline.edit", json!({"feature": format!("Hole {}", i + 1), "set": {"base": [x, -1, z]}}));
    }
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let moved = run(&mut s, DIMENSION_INSPECT, json!({"dimension": id}));
    assert_eq!((moved["status"].as_str(), moved["text"].as_str()), (Some("ok"), Some("⌀40.00 PCD")), "{moved}");
    assert!((moved["value"].as_f64().unwrap() - 40.0).abs() < 1e-9, "{moved}");

    run(&mut s, "drawing.center_circle.remove", json!({"circle": circle}));
    let lost = run(&mut s, DIMENSION_INSPECT, json!({"dimension": id}));
    assert_eq!(lost["status"], "lost", "{lost}");
    assert_eq!(lost["why"], format!("pitch circle `{}` no longer exists", circle.as_str().unwrap()), "{lost}");
    assert!(lost.get("value").is_none_or(Value::is_null), "nothing measured: {lost}");
    run(&mut s, "edit.undo", json!({}));
    let healed = run(&mut s, DIMENSION_INSPECT, json!({"dimension": id}));
    assert_eq!((healed["status"].as_str(), healed["text"].as_str()), (Some("ok"), Some("⌀40.00 PCD")), "{healed}");

    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": ids::encode(view), "sheet": sheet}));
    let copied_circle = run(&mut s, "drawing.view.inspect", json!({"view": copy["view"]}))["centre_circles"][0].clone();
    let copy_view = ids::decode(copy["view"].as_str().unwrap()).unwrap();
    let record = s.drawing("test").unwrap().dimensions.iter().find(|d| d.view == copy_view).map(|d| (d.id, d.kind.clone())).unwrap();
    let on = ids::decode(copied_circle.as_str().unwrap()).unwrap();
    assert_eq!(record.1, DimensionKind::Pitch { circle: on, diameter: true }, "on the circle's copy");
    let read = run(&mut s, DIMENSION_INSPECT, json!({"dimension": ids::encode(record.0)}));
    assert_eq!((read["status"].as_str(), read["text"].as_str()), (Some("ok"), Some("⌀40.00 PCD")), "{read}");
}

fn centres(view: u64, a: Value, b: Value) -> Value {
    json!({"view": ids::encode(view), "kind": {"centres": {"a": a, "b": b}}})
}

/// A dimension between centre annotations reads between their centres, or square to a centre line,
/// by their ids, and follows the holes as the model moves them. It is lost while one is deleted,
/// saying which, and an undo finds it again; a view copied with it copies it onto the copies. A
/// slanted direction to a line, a line end that is neither `a` nor `b`, and an annotation the
/// drawing doesn't have are refused without a change.
#[test]
fn a_dimension_between_centre_marks_lines_and_circles_follows_the_holes() {
    use solidcraft_doc::drawing::dimension::{CentreEnd, DimensionKind};

    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let on_view = ids::encode(view);
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let mark = run(&mut s, ADD, json!({"view": on_view, "edge": {"body": "Plate", "index": rims[0]}, "overshoot_mm": 2.0}))["mark"].clone();
    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rim}});
    let line_params = json!({"view": on_view, "a": centre(rims[1]), "b": centre(rims[2]), "overshoot_mm": 2.0});
    let line = run(&mut s, "drawing.center_line.add", line_params)["line"].clone();

    let to_circle = run(&mut s, DIMENSION_ADD, centres(view, json!({"mark": mark}), json!({"circle": circle})));
    assert_eq!((to_circle["status"].as_str(), to_circle["text"].as_str()), (Some("ok"), Some("30.00")), "{to_circle}");
    let to_line = run(&mut s, DIMENSION_ADD, centres(view, json!({"mark": mark}), json!({"line": line})));
    assert_eq!((to_line["status"].as_str(), to_line["text"].as_str()), (Some("ok"), Some("45.00")), "square to the line: {to_line}");
    assert_eq!(to_line["record"]["kind"]["centres"]["direction"], "aligned");
    let mut across = centres(view, json!({"line_end": {"line": line, "end": "a"}}), json!({"mark": mark}));
    across["kind"]["centres"]["direction"] = json!("horizontal");
    assert_eq!(run(&mut s, DIMENSION_ADD, across)["text"], "25.98", "from the line's own end, across");

    let before = s.drawing("test").unwrap().to_json().unwrap();
    let mut slanted = centres(view, json!({"mark": mark}), json!({"line": line}));
    slanted["kind"]["centres"]["direction"] = json!("vertical");
    let why = s.execute(DIMENSION_ADD, &slanted).unwrap_err().to_string();
    assert!(why.contains("a distance to a line is measured square to it"), "{why}");
    let edit = json!({"dimension": to_line["dimension"], "set": {"direction": "horizontal"}});
    let why = s.execute(DIMENSION_EDIT, &edit).unwrap_err().to_string();
    assert!(why.contains("a distance to a line is measured square to it"), "{why}");
    let third = centres(view, json!({"line_end": {"line": line, "end": "c"}}), json!({"mark": mark}));
    assert!(s.execute(DIMENSION_ADD, &third).unwrap_err().to_string().contains("a centre line's `end` is `a` or `b`"));
    let missing = centres(view, json!({"mark": on_view}), json!({"circle": circle}));
    assert!(s.execute(DIMENSION_ADD, &missing).unwrap_err().to_string().contains("the drawing has no centre mark"));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let nearer = (0..3).map(|i| (90.0 + 120.0 * f64::from(i)).to_radians()).map(|a| [50.0 + 20.0 * a.det_cos(), 50.0 + 20.0 * a.det_sin()]);
    for (i, [x, z]) in nearer.enumerate() {
        run(&mut s, "timeline.edit", json!({"feature": format!("Hole {}", i + 1), "set": {"base": [x, -1, z]}}));
    }
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let inspect = |s: &mut Session, id: &Value| run(s, DIMENSION_INSPECT, json!({"dimension": id}));
    assert_eq!(inspect(&mut s, &to_circle["dimension"])["text"], "20.00", "the holes moved in");
    assert_eq!(inspect(&mut s, &to_line["dimension"])["text"], "30.00");

    run(&mut s, "drawing.center_line.remove", json!({"line": line}));
    let lost = inspect(&mut s, &to_line["dimension"]);
    assert_eq!(lost["status"], "lost", "{lost}");
    assert_eq!(lost["why"], format!("centre line `{}` no longer exists", line.as_str().unwrap()), "{lost}");
    run(&mut s, "edit.undo", json!({}));
    let healed = inspect(&mut s, &to_line["dimension"]);
    assert_eq!((healed["status"].as_str(), healed["text"].as_str()), (Some("ok"), Some("30.00")), "{healed}");

    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": on_view, "sheet": sheet}));
    let copy_view = ids::decode(copy["view"].as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let (copied_mark, copied_line) =
        (d.centre_marks.iter().find(|m| m.view == copy_view).unwrap().id, d.centre_lines.iter().find(|l| l.view == copy_view).unwrap().id);
    let copied =
        d.dimensions.iter().find(|x| x.view == copy_view && matches!(&x.kind, DimensionKind::Centres { b: CentreEnd::Line(_), .. })).unwrap();
    let DimensionKind::Centres { a, b, .. } = &copied.kind else { panic!("a dimension between centres") };
    assert_eq!((a, b), (&CentreEnd::Mark(copied_mark), &CentreEnd::Line(copied_line)), "on the copies");
    assert_eq!(inspect(&mut s, &json!(ids::encode(copied.id)))["text"], "30.00");
}

/// A centre mark's arm along an extension line, and a centre line's overshoot past its own end,
/// serve as the extension line (ISO 129-1): a dimension between centres reaches over them, so its
/// extension line starts past them and is not drawn over them. A distance at a slant reaches over
/// no mark, whose arms lie on the sheet's axes.
#[test]
fn a_dimension_between_centres_starts_its_extension_lines_past_the_annotations() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let on_view = ids::encode(view);
    let mark = |s: &mut Session, rim: usize| {
        run(s, ADD, json!({"view": on_view, "edge": {"body": "Plate", "index": rims[rim]}, "overshoot_mm": 2.0}))["mark"].clone()
    };
    let (top, left, right) = (mark(&mut s, 0), mark(&mut s, 1), mark(&mut s, 2));
    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rims[rim]}});
    let line_params = json!({"view": on_view, "a": centre(1), "b": centre(2), "overshoot_mm": 3.0});
    let line = run(&mut s, "drawing.center_line.add", line_params)["line"].clone();
    let add = |s: &mut Session, a: Value, b: Value, direction: &str| {
        let mut params = centres(view, a, b);
        params["kind"]["centres"]["direction"] = json!(direction);
        ids::decode(run(s, DIMENSION_ADD, params)["dimension"].as_str().unwrap()).unwrap()
    };
    let across = add(&mut s, json!({"mark": left}), json!({"mark": right}), "horizontal");
    let up = add(&mut s, json!({"line_end": {"line": line, "end": "a"}}), json!({"mark": top}), "vertical");
    let slant = add(&mut s, json!({"mark": top}), json!({"mark": left}), "aligned");
    let drawing = s.drawing("test").unwrap().clone();
    let read = s.doc.resolve_dimensions(&s.model, &drawing, &[across, up, slant]).unwrap();
    let (left_hole, right_hole, top_hole) =
        (Vec3::new(24.019_237_886_466_84, 0.0, 35.0), Vec3::new(75.980_762_113_533_16, 0.0, 35.0), Vec3::new(50.0, 0.0, 80.0));
    let close = |got: &[[Vec3; 2]], want: [Vec3; 2]| matches!(got, [[p, q]] if p.dist(want[0]) < 1e-6 && q.dist(want[1]) < 1e-6);
    let z = Vec3::new(0.0, 0.0, 1.0);
    let x = Vec3::new(1.0, 0.0, 0.0);
    // Each mark's arm square to the distance: the hole's radius, 4, and the arm's overshoot, 2 at 1:1.
    let arm = |hole: Vec3, way: Vec3| [[hole - way * 6.0, hole + way * 6.0], [hole + way * 6.0, hole - way * 6.0]];
    let either = |got: &[[Vec3; 2]], hole: Vec3, way: Vec3| arm(hole, way).into_iter().any(|want| close(got, want));
    assert!(either(&read[0].reach[0], left_hole, z) && either(&read[0].reach[1], right_hole, z), "up and down the marks' arms: {:?}", read[0].reach);
    // The line's own end `a`, at the left hole, and its 3 mm overshoot out past it, away from `b`.
    assert!(close(&read[1].reach[0], [left_hole, left_hole - x * 3.0]), "the line's overshoot: {:?}", read[1].reach);
    assert!(either(&read[1].reach[1], top_hole, x), "across the top mark's arms: {:?}", read[1].reach);
    assert!(read[2].reach.iter().all(Vec::is_empty), "a slanted distance reaches over no arm: {:?}", read[2].reach);
}
/// A chain and a set can run through centre annotations (#32487): a centre mark's centre, a centre
/// line's own end and a pitch circle's centre are points among model corners, saved by id as a
/// distance between centres saves them. A chain through a deleted mark is lost, saying which, until
/// an undo; a set's lost target is repaired by naming another annotation; a set takes one as a new
/// target; a copied view's set names the copies. An annotation the drawing doesn't have, one on
/// another view and one as a linear dimension's corner are refused without a change.
#[test]
fn a_chain_and_a_set_run_through_centre_annotations() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let on_view = ids::encode(view);
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let mark = run(&mut s, ADD, json!({"view": on_view, "edge": {"body": "Plate", "index": rims[1]}, "overshoot_mm": 2.0}))["mark"].clone();
    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rim}});
    let line_params = json!({"view": on_view, "a": centre(rims[1]), "b": centre(rims[2]), "overshoot_mm": 2.0});
    let line = run(&mut s, "drawing.center_line.add", line_params)["line"].clone();
    let right_end = json!({"line_end": {"line": line, "end": "b"}});
    let texts = |reply: &Value| reply["members"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_owned()).collect::<Vec<_>>();

    // The left hole (24.02, 35), the circle's centre (50, 50) and the right hole (75.98, 35), across.
    let points = json!([{"mark": mark}, {"circle": circle}, right_end]);
    let chain = run(&mut s, DIMENSION_ADD, json!({"view": on_view, "kind": {"chain": {"points": points, "direction": "horizontal"}}}));
    assert_eq!((chain["status"].as_str(), texts(&chain)), (Some("ok"), vec!["25.98".to_owned(), "25.98".to_owned()]), "{chain}");
    let saved = &chain["record"]["kind"]["chain"]["points"];
    assert_eq!((&saved[0], &saved[1]), (&json!({"mark": mark}), &json!({"circle": circle})), "{saved}");
    assert_eq!(saved[2], json!({"line_end": {"line": line, "end": 1}}));
    let set = json!({"baseline": {"origin": [0, 0, 0], "targets": [{"mark": mark}, {"circle": circle}], "direction": "horizontal"}});
    let set = run(&mut s, DIMENSION_ADD, json!({"view": on_view, "kind": set}));
    assert_eq!(texts(&set), ["24.02", "50.00"], "from the plate's corner: {set}");
    let added = run(&mut s, DIMENSION_EDIT, json!({"dimension": set["dimension"], "set": {"targets": {"add": [right_end]}}}));
    assert_eq!(texts(&run(&mut s, DIMENSION_INSPECT, json!({"dimension": added["dimension"]}))), ["24.02", "50.00", "75.98"]);
    // Each lists the centre annotations it measures, in order: what its lines never break, and what
    // a deleted annotation loses or repairs.
    let id = |reply: &Value| ids::decode(reply.as_str().unwrap()).unwrap();
    let measured = vec![id(&mark), id(&circle), id(&line)];
    let d = s.drawing("test").unwrap();
    let annotations = |dimension: &Value| d.dimensions.iter().find(|x| x.id == id(dimension)).unwrap().kind.centre_annotations();
    assert_eq!(annotations(&chain["dimension"]), measured, "the chain's points");
    assert_eq!(annotations(&added["dimension"]), measured, "the set's origin and targets");

    let before = s.drawing("test").unwrap().to_json().unwrap();
    let chained =
        |first: Value| json!({"view": on_view, "kind": {"chain": {"points": [first, {"circle": circle}, right_end], "direction": "horizontal"}}});
    let why = s.execute(DIMENSION_ADD, &chained(json!({"mark": on_view}))).unwrap_err().to_string();
    assert!(why.contains("the drawing has no centre mark"), "{why}");
    let linear = json!({"view": on_view, "kind": {"linear": {"a": {"mark": mark}, "b": [0, 0, 0]}}});
    let why = s.execute(DIMENSION_ADD, &linear).unwrap_err().to_string();
    assert!(why.contains("a corner is"), "a linear dimension's corner is a model point: {why}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");

    run(&mut s, REMOVE, json!({"mark": mark}));
    let inspect = |s: &mut Session, id: &Value| run(s, DIMENSION_INSPECT, json!({"dimension": id}));
    let lost = inspect(&mut s, &chain["dimension"]);
    assert_eq!(lost["status"], "lost", "{lost}");
    assert_eq!(lost["why"], format!("centre mark `{}` no longer exists", mark.as_str().unwrap()), "{lost}");
    let repair = json!({"dimension": set["dimension"], "slot": 0, "pick": {"centre": {"line_end": {"line": line, "end": "a"}}}});
    let repaired = run(&mut s, DIMENSION_REPAIR, repair);
    assert_eq!((repaired["status"].as_str(), texts(&repaired)[0].as_str()), (Some("ok"), "24.02"), "the line's end at the left hole: {repaired}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(texts(&inspect(&mut s, &chain["dimension"])), ["25.98", "25.98"], "the undo finds the mark again");

    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": on_view, "sheet": sheet}));
    let copy_view = ids::decode(copy["view"].as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let copied_mark = d.centre_marks.iter().find(|m| m.view == copy_view).unwrap().id;
    let copied = d.dimensions.iter().find(|x| x.view == copy_view && x.kind.set().is_some()).unwrap();
    assert_eq!(copied.kind.centre_annotations().first(), Some(&copied_mark), "on the copies");
    assert_eq!(texts(&inspect(&mut s, &json!(ids::encode(copied.id)))), ["24.02", "50.00", "75.98"]);
    let elsewhere = chained(json!({"mark": ids::encode(copied_mark)}));
    let why = s.execute(DIMENSION_ADD, &elsewhere).unwrap_err().to_string();
    assert!(why.contains("is on another view"), "{why}");
}

/// A note's leader can end on a centre annotation of its view (#32487): its anchor on a centre mark
/// ends on the hole's centre, a branch on a centre line on the line's middle and one on a line's own
/// end there, each saved by id. An overshoot edit leaves them where they are; a model edit that moves
/// the holes moves them. A deleted mark or line loses only its own leaders, saying which, until an
/// undo; a copied view's note names the copies. A mark the drawing doesn't have, a bad id, a pitch
/// circle's radius, a third line end and a mark on another view are refused without a change.
#[test]
fn a_notes_leader_ends_on_a_centre_mark_and_a_centre_line() {
    use solidcraft_doc::drawing::dimension::CentreEnd;
    use solidcraft_doc::drawing::note::{Anchor, Branch};
    const NOTE_ADD: &str = "drawing.note.add";
    const NOTE_EDIT: &str = "drawing.note.edit";
    const NOTE_INSPECT: &str = "drawing.note.inspect";

    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let on_view = ids::encode(view);
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let mark = run(&mut s, ADD, json!({"view": on_view, "edge": {"body": "Plate", "index": rims[1]}, "overshoot_mm": 2.0}))["mark"].clone();
    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rim}});
    let line_params = json!({"view": on_view, "a": centre(rims[1]), "b": centre(rims[2]), "overshoot_mm": 2.0});
    let line = run(&mut s, "drawing.center_line.add", line_params)["line"].clone();
    let on_centre = |view: &str, pick: Value| json!({"centre": {"view": view, "centre": pick}});
    let branches = json!([{"centre": {"line": line}}, {"centre": {"line_end": {"line": line, "end": "b"}}}]);
    let params = json!({"anchor": on_centre(&on_view, json!({"mark": mark})), "at": [60, 40], "content": "Ream", "branches": branches});
    let added = run(&mut s, NOTE_ADD, params);
    let note = added["note"].clone();
    let inspect = |s: &mut Session| run(s, NOTE_INSPECT, json!({"note": note}));
    // Each leader's end, the anchor's then each branch's, in the plate's front plane (y 0).
    let ends = |reply: &Value| {
        let point = |end: &Value| end["point"].as_array().map(|p| [0, 1, 2].map(|i| p[i].as_f64().unwrap()));
        std::iter::once(reply).chain(reply["branches"].as_array().unwrap()).map(point).collect::<Vec<_>>()
    };
    let near = |reply: &Value, want: &[[f64; 2]]| {
        let found = ends(reply);
        let close = |p: &Option<[f64; 3]>, [x, z]: &[f64; 2]| {
            (*p).is_some_and(|[px, py, pz]| (px - x).abs() < 1e-6 && py.abs() < 1e-6 && (pz - z).abs() < 1e-6)
        };
        assert!(found.len() == want.len() && found.iter().zip(want).all(|(p, w)| close(p, w)), "{found:?} != {want:?}: {reply}");
    };
    // The left hole (24.02, 35), the line's middle (50, 35) and the right hole (75.98, 35).
    let (left, right) = (24.019_237_886_466_84, 75.980_762_113_533_16);
    near(&added, &[[left, 35.0], [50.0, 35.0], [right, 35.0]]);
    assert_eq!(added["record"]["anchor"], json!({"centre": {"view": on_view, "on": {"mark": mark}}}));
    assert_eq!(added["record"]["branches"], json!([{"centre": {"line": line}}, {"centre": {"line_end": {"line": line, "end": 1}}}]));
    run(&mut s, "drawing.center_line.edit", json!({"line": line, "overshoot_mm": 6.0}));
    near(&inspect(&mut s), &[[left, 35.0], [50.0, 35.0], [right, 35.0]]);
    let more = json!({"note": note, "set": {"branches": {"add": [{"centre": {"circle": circle}}]}}});
    assert_eq!(run(&mut s, NOTE_EDIT, more)["changed"], json!(["branches"]));
    near(&inspect(&mut s), &[[left, 35.0], [50.0, 35.0], [right, 35.0], [50.0, 50.0]]);
    run(&mut s, "edit.undo", json!({}));

    let refused = |s: &mut Session, pick: Value, why: &str| {
        let params = json!({"anchor": on_centre(&on_view, pick), "at": [60, 40], "content": "Ream"});
        refused_without_change(s, NOTE_ADD, params, why);
    };
    refused(&mut s, json!({"mark": on_view}), "the drawing has no centre mark");
    refused(&mut s, json!({"mark": "not an id"}), "must be a centre mark id");
    refused(&mut s, json!({"radius": {"circle": circle, "hole": 0}}), "a radius is only an angle's line");
    refused(&mut s, json!({"line_end": {"line": line, "end": "c"}}), "a centre line's `end` is `a` or `b`");

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let nearer = (0..3).map(|i| (90.0 + 120.0 * f64::from(i)).to_radians()).map(|a| [50.0 + 20.0 * a.det_cos(), 50.0 + 20.0 * a.det_sin()]);
    for (i, [x, z]) in nearer.enumerate() {
        run(&mut s, "timeline.edit", json!({"feature": format!("Hole {}", i + 1), "set": {"base": [x, -1, z]}}));
    }
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    // The holes 20 from (50, 50): the left (32.68, 40), the right (67.32, 40).
    let (left, right) = (32.679_491_924_311_23, 67.320_508_075_688_77);
    let moved = [[left, 40.0], [50.0, 40.0], [right, 40.0]];
    near(&inspect(&mut s), &moved);

    run(&mut s, REMOVE, json!({"mark": mark}));
    let lost = inspect(&mut s);
    assert_eq!((lost["status"].as_str(), lost["point"].as_array()), (Some("lost"), None), "{lost}");
    assert_eq!(lost["why"], format!("centre mark `{}` no longer exists", mark.as_str().unwrap()), "{lost}");
    let branches_ok = lost["branches"].as_array().unwrap().iter().all(|branch| branch["status"] == "ok");
    assert!(branches_ok, "the line's leaders stay: {lost}");
    run(&mut s, "drawing.center_line.remove", json!({"line": line}));
    let lines_gone = inspect(&mut s);
    let gone = format!("centre line `{}` no longer exists", line.as_str().unwrap());
    for branch in lines_gone["branches"].as_array().unwrap() {
        assert_eq!((branch["status"].as_str(), branch["why"].as_str()), (Some("lost"), Some(gone.as_str())), "{lines_gone}");
    }
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    near(&inspect(&mut s), &moved);

    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": on_view, "sheet": sheet}));
    let copy_view = ids::decode(copy["view"].as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let (copied_mark, copied_line) =
        (d.centre_marks.iter().find(|m| m.view == copy_view).unwrap().id, d.centre_lines.iter().find(|l| l.view == copy_view).unwrap().id);
    let copied = d.notes.iter().find(|n| n.anchor.view() == Some(copy_view)).unwrap();
    assert_eq!(copied.anchor, Anchor::Centre { view: copy_view, on: CentreEnd::Mark(copied_mark) }, "on the copies");
    let copied_branches = [Branch::Centre(CentreEnd::Line(copied_line)), Branch::Centre(CentreEnd::LineEnd { line: copied_line, end: 1 })];
    assert_eq!(copied.branches, copied_branches);
    near(&run(&mut s, NOTE_INSPECT, json!({"note": ids::encode(copied.id)})), &moved);
    let copied_mark = json!({"mark": ids::encode(copied_mark)});
    refused(&mut s, copied_mark.clone(), "is on another view");
    let elsewhere = json!({"note": note, "set": {"branches": {"add": [{"centre": copied_mark}]}}});
    refused_without_change(&mut s, NOTE_EDIT, elsewhere, "is on another view");
}
/// A pitch circle's centre is a point of the part at its holes' depth, so a true distance from it to
/// a hole's centre reads the pitch radius, and a true angle between two radii reads the angle the
/// view shows, whichever face's rims the circle goes through: never the view plane's offset (#32487).
#[test]
fn a_pitch_circles_centre_reads_true_at_its_holes_depth() {
    let holes = bolt_circle(4, 0.0);
    let (mut s, view, front) = plate(&holes);
    let back: Vec<usize> = {
        let state = s.model.state();
        let mesh = state.body("Plate").unwrap().mesh();
        let rim = |[x, z]: [f64; 2]| {
            let centre = Vec3::new(x, 10.0, z);
            mesh.edges.iter().position(|line| line.iter().all(|p| (p.dist(centre) - 4.0).abs() < 1e-6)).unwrap()
        };
        holes.iter().copied().map(rim).collect()
    };
    let value = |read: &Value| read["value"].as_f64().unwrap();
    for (face, rims) in [("front", front), ("back", back)] {
        let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
        let hole = json!({"point": {"centre": {"body": "Plate", "index": rims[0]}}});
        let mut distance = centres(view, json!({"circle": circle}), hole);
        distance["kind"]["centres"]["reading"] = json!("true");
        let read = run(&mut s, DIMENSION_ADD, distance);
        assert!((value(&read) - 30.0).abs() < 1e-6, "{face}: the pitch radius, true: {read}");
        let mut angle = centre_angle(view, json!({"radius": {"circle": circle, "hole": 0}}), json!({"radius": {"circle": circle, "hole": 1}}));
        angle["kind"]["centre_angle"]["reading"] = json!("true");
        let read = run(&mut s, DIMENSION_ADD, angle);
        assert!((value(&read) - 90.0).abs() < 1e-6, "{face}: from one hole to the next, true: {read}");
    }
}
fn centre_angle(view: u64, a: Value, b: Value) -> Value {
    json!({"view": ids::encode(view), "kind": {"centre_angle": {"a": a, "b": b}}})
}

/// An angle between two radii of a pitch circle reads at its centre from one hole to the next, 120°
/// for three holes and not the 60° between their lines; between centre lines, or a radius and a
/// line, it reads the smaller angle between lines. It is lost while the circle is deleted, and an
/// undo finds it again; a view copied with it copies it onto the copies. Round the other side of
/// two radii it reads the reflex angle, 240°; one radius twice and a hole the circle doesn't have
/// are refused.
#[test]
fn an_angle_at_a_pitch_circles_centre_reads_between_its_holes() {
    use solidcraft_doc::drawing::dimension::{AngleLine, DimensionKind};

    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let on_view = ids::encode(view);
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rim}});
    let line = |s: &mut Session, a: usize, b: usize| {
        run(s, "drawing.center_line.add", json!({"view": on_view, "a": centre(rims[a]), "b": centre(rims[b]), "overshoot_mm": 2.0}))["line"].clone()
    };
    let (across, slanted) = (line(&mut s, 1, 2), line(&mut s, 0, 1));
    let radius = |hole: usize| json!({"radius": {"circle": circle, "hole": hole}});
    let value = |read: &Value| read["value"].as_f64().unwrap();

    let at_centre = run(&mut s, DIMENSION_ADD, centre_angle(view, radius(0), radius(1)));
    assert_eq!(at_centre["status"], "ok", "{at_centre}");
    assert!((value(&at_centre) - 120.0).abs() < 1e-6, "from one hole to the next: {at_centre}");
    let mut round = centre_angle(view, radius(0), radius(1));
    round["kind"]["centre_angle"]["other_side"] = json!(true);
    let reflex = run(&mut s, DIMENSION_ADD, round);
    assert!((value(&reflex) - 240.0).abs() < 1e-6, "round the other side of the centre: {reflex}");
    let lines = run(&mut s, DIMENSION_ADD, centre_angle(view, json!({"line": across}), json!({"line": slanted})));
    assert!((value(&lines) - 60.0).abs() < 1e-6, "{lines}");
    let square = run(&mut s, DIMENSION_ADD, centre_angle(view, radius(0), json!({"line": across})));
    assert!((value(&square) - 90.0).abs() < 1e-6, "{square}");

    let before = s.drawing("test").unwrap().to_json().unwrap();
    let twice = s.execute(DIMENSION_ADD, &centre_angle(view, radius(0), radius(0))).unwrap_err().to_string();
    assert!(twice.contains("it names one line twice"), "no angle between a radius and itself: {twice}");
    let why = s.execute(DIMENSION_ADD, &centre_angle(view, radius(0), radius(5))).unwrap_err().to_string();
    assert!(why.contains("has no hole 5"), "{why}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");

    run(&mut s, "drawing.center_circle.remove", json!({"circle": circle}));
    let lost = run(&mut s, DIMENSION_INSPECT, json!({"dimension": at_centre["dimension"]}));
    assert_eq!(lost["status"], "lost", "{lost}");
    assert_eq!(lost["why"], format!("pitch circle `{}` no longer exists", circle.as_str().unwrap()), "{lost}");
    run(&mut s, "edit.undo", json!({}));
    assert!((value(&run(&mut s, DIMENSION_INSPECT, json!({"dimension": at_centre["dimension"]}))) - 120.0).abs() < 1e-6);

    let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let copy = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": on_view, "sheet": sheet}));
    let copy_view = ids::decode(copy["view"].as_str().unwrap()).unwrap();
    let d = s.drawing("test").unwrap().clone();
    let copied_circle = d.centre_circles.iter().find(|c| c.view == copy_view).unwrap().id;
    let angles = |on: u64| d.dimensions.iter().filter(|x| x.view == on && matches!(x.kind, DimensionKind::CentreAngle { .. })).count();
    assert_eq!(angles(copy_view), angles(view), "the copy carries each angle once, the other-side twin too");
    let at_copy = d
        .dimensions
        .iter()
        .find(|x| x.view == copy_view && matches!(&x.kind, DimensionKind::CentreAngle { b: AngleLine::Radius { .. }, other_side: false, .. }))
        .unwrap();
    let DimensionKind::CentreAngle { a: AngleLine::Radius { circle: on, .. }, .. } = &at_copy.kind else { panic!("an angle at the centre") };
    assert_eq!(*on, copied_circle, "on the circle's copy");
    let read = run(&mut s, DIMENSION_INSPECT, json!({"dimension": ids::encode(at_copy.id)}));
    assert!((value(&read) - 120.0).abs() < 1e-6, "the copy reads from one hole to the next: {read}");
}
const DIMENSION_REPAIR: &str = "drawing.dimension.repair";

/// A dimension on a deleted centre annotation is repaired by naming another of the view's (#32487):
/// a distance's lost mark by another mark, a PCD's lost circle by a new one, and an angle's lost
/// centre line by another line. It keeps its id, and the repair is one undo step. An end still
/// there, a model pick, an annotation the drawing doesn't have and a radius as a distance's end are
/// refused without a change.
#[test]
fn a_dimension_on_a_deleted_centre_annotation_is_repaired_by_naming_another() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let on_view = ids::encode(view);
    let circle = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let mark = |s: &mut Session, rim: usize| {
        run(s, ADD, json!({"view": on_view, "edge": {"body": "Plate", "index": rims[rim]}, "overshoot_mm": 2.0}))["mark"].clone()
    };
    let (gone, other) = (mark(&mut s, 0), mark(&mut s, 1));
    let to_circle = run(&mut s, DIMENSION_ADD, centres(view, json!({"mark": gone}), json!({"circle": circle})))["dimension"].clone();
    run(&mut s, REMOVE, json!({"mark": gone}));
    let status = |s: &mut Session, id: &Value| run(s, DIMENSION_INSPECT, json!({"dimension": id}))["status"].clone();
    assert_eq!(status(&mut s, &to_circle), "lost");

    let before = s.drawing("test").unwrap().to_json().unwrap();
    let repair = |slot: &str, pick: Value| json!({"dimension": to_circle, "slot": slot, "pick": pick});
    let refused = |s: &mut Session, p: Value| s.execute(DIMENSION_REPAIR, &p).unwrap_err().to_string();
    let why = refused(&mut s, repair("b", json!({"centre": {"circle": circle}})));
    assert!(why.contains("this centre annotation is still there"), "{why}");
    let why = refused(&mut s, repair("a", json!({"edge": [50, 0, 80]})));
    assert!(why.contains("give {centre: …}"), "{why}");
    let why = refused(&mut s, repair("a", json!({"centre": {"mark": on_view}})));
    assert!(why.contains("the drawing has no centre mark"), "{why}");
    let why = refused(&mut s, repair("a", json!({"centre": {"radius": {"circle": circle, "hole": 0}}})));
    assert!(why.contains("a radius is only an angle's line"), "{why}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");

    let repaired = run(&mut s, DIMENSION_REPAIR, repair("a", json!({"centre": {"mark": other}})));
    assert_eq!((repaired["status"].as_str(), repaired["text"].as_str()), (Some("ok"), Some("30.00")), "{repaired}");
    assert_eq!(repaired["dimension"], to_circle, "the same dimension");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(status(&mut s, &to_circle), "lost", "one undo step");

    let pcd = run(&mut s, DIMENSION_ADD, pitch(view, &circle, None))["dimension"].clone();
    run(&mut s, "drawing.center_circle.remove", json!({"circle": circle}));
    let again = run(&mut s, CIRCLE_ADD, circle_params(view, &rims))["circle"].clone();
    let repaired = run(&mut s, DIMENSION_REPAIR, json!({"dimension": pcd, "slot": "circle", "pick": {"centre": {"circle": again}}}));
    assert_eq!((repaired["status"].as_str(), repaired["text"].as_str()), (Some("ok"), Some("⌀60.00 PCD")), "{repaired}");

    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rim}});
    let line = |s: &mut Session, a: usize, b: usize| {
        run(s, "drawing.center_line.add", json!({"view": on_view, "a": centre(rims[a]), "b": centre(rims[b]), "overshoot_mm": 2.0}))["line"].clone()
    };
    let (across, slanted) = (line(&mut s, 1, 2), line(&mut s, 0, 1));
    let radius = json!({"radius": {"circle": again, "hole": 0}});
    let angle = run(&mut s, DIMENSION_ADD, centre_angle(view, json!({"line": across}), radius))["dimension"].clone();
    run(&mut s, "drawing.center_line.remove", json!({"line": across}));
    assert_eq!(status(&mut s, &angle), "lost");
    let why = refused(&mut s, json!({"dimension": angle, "slot": "a", "pick": {"centre": {"mark": other}}}));
    assert!(why.contains("an angle's line is a centre line or a pitch circle's radius"), "{why}");
    let repaired = run(&mut s, DIMENSION_REPAIR, json!({"dimension": angle, "slot": "a", "pick": {"centre": {"line": slanted}}}));
    assert_eq!(repaired["status"], "ok", "{repaired}");
    assert!((repaired["value"].as_f64().unwrap() - 30.0).abs() < 1e-6, "the radius and the slanted line: {repaired}");
}

/// A repair that would make a centre dimension name one annotation twice is refused as that, before
/// anything is read: a distance's lost mark repaired onto its other end, and an angle's lost line onto
/// its other line, which would otherwise read as parallel. A refusal changes nothing.
#[test]
fn a_repair_naming_one_centre_annotation_twice_says_so() {
    let (mut s, view, rims) = plate(&bolt_circle(3, 90.0));
    let on_view = ids::encode(view);
    let mark = |s: &mut Session, rim: usize| {
        run(s, ADD, json!({"view": on_view, "edge": {"body": "Plate", "index": rims[rim]}, "overshoot_mm": 2.0}))["mark"].clone()
    };
    let (gone, other) = (mark(&mut s, 0), mark(&mut s, 1));
    let distance = run(&mut s, DIMENSION_ADD, centres(view, json!({"mark": gone}), json!({"mark": other})))["dimension"].clone();
    run(&mut s, REMOVE, json!({"mark": gone}));
    let centre = |rim: usize| json!({"centre": {"body": "Plate", "index": rim}});
    let line = |s: &mut Session, a: usize, b: usize| {
        run(s, "drawing.center_line.add", json!({"view": on_view, "a": centre(rims[a]), "b": centre(rims[b]), "overshoot_mm": 2.0}))["line"].clone()
    };
    let (across, slanted) = (line(&mut s, 1, 2), line(&mut s, 0, 1));
    let angle = run(&mut s, DIMENSION_ADD, centre_angle(view, json!({"line": across}), json!({"line": slanted})))["dimension"].clone();
    run(&mut s, "drawing.center_line.remove", json!({"line": across}));

    let before = s.drawing("test").unwrap().to_json().unwrap();
    let refused = |s: &mut Session, p: Value| s.execute(DIMENSION_REPAIR, &p).unwrap_err().to_string();
    let why = refused(&mut s, json!({"dimension": distance, "slot": "a", "pick": {"centre": {"mark": other}}}));
    assert!(why.contains("it names one end twice"), "{why}");
    let why = refused(&mut s, json!({"dimension": angle, "slot": "a", "pick": {"centre": {"line": slanted}}}));
    assert!(why.contains("it names one line twice"), "not read as parallel: {why}");
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "a refusal changes nothing");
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

/// A centre line between two straight edges (#32487). The box's bottom and top edges, parallel, give
/// the line midway between them from end to end; its bottom and left edges, an L corner, give the 45
/// degree line out of the corner as far as the shorter edge reaches along it. Each is one undo step,
/// saves its two edges and reads back like any centre line. A pair with no centre line is refused,
/// saying why, with nothing changed: a round edge, an edge seen end on, two edges on one line in the
/// view, one edge twice.
#[test]
fn between_adds_in_one_undo_step_and_refuses_bad_pairs() {
    const BETWEEN: &str = "drawing.center_line.between";
    let (mut s, view, rim) = fixture();
    let v = ids::encode(view);
    let pair = |a: Value, b: Value| json!({"view": v, "a": a, "b": b, "overshoot_mm": 2.0});
    // Each end's x and z, in order: the front view sees the box's x and z as they are.
    let ends = |reply: &Value| {
        let mut ends: Vec<[f64; 2]> = (0..2).map(|i| [reply["points"][i][0].as_f64().unwrap(), reply["points"][i][2].as_f64().unwrap()]).collect();
        ends.sort_by(|p, q| p.partial_cmp(q).unwrap());
        ends
    };
    let near = |got: Vec<[f64; 2]>, want: [[f64; 2]; 2]| got.iter().zip(want).all(|(g, w)| (g[0] - w[0]).abs() < 1e-6 && (g[1] - w[1]).abs() < 1e-6);
    let before = s.drawing("test").unwrap().to_json().unwrap();
    let steps = s.undo.len();

    let midline = run(&mut s, BETWEEN, pair(json!([40, 0, 0]), json!([40, 0, 30])));
    assert_eq!((midline["status"].clone(), s.undo.len()), (json!("ok"), steps + 1), "one undo step: {midline}");
    assert!(near(ends(&midline), [[0.0, 15.0], [80.0, 15.0]]), "{midline}");
    assert_eq!(midline["record"]["between"].as_array().map(Vec::len), Some(2), "{midline}");
    assert!(midline["record"].get("a").is_none(), "{midline}");
    assert_eq!(run(&mut s, "drawing.center_line.inspect", json!({"line": midline["line"]}))["points"], midline["points"]);

    let corner = run(&mut s, BETWEEN, pair(json!([40, 0, 0]), json!([0, 0, 15])));
    assert_eq!(corner["status"], "ok", "{corner}");
    assert!(near(ends(&corner), [[0.0, 0.0], [15.0, 15.0]]), "{corner}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before);

    let bottom = json!([40, 0, 0]);
    refused_without_change(&mut s, BETWEEN, pair(json!({"body": "Box", "index": rim}), bottom.clone()), "isn't straight");
    refused_without_change(&mut s, BETWEEN, pair(json!([0, 20, 0]), bottom.clone()), "is seen end on");
    refused_without_change(&mut s, BETWEEN, pair(json!([40, 0, 30]), json!([40, 40, 30])), "lie on one line");
    refused_without_change(&mut s, BETWEEN, pair(bottom.clone(), bottom.clone()), "one edge twice");
    refused_without_change(&mut s, BETWEEN, json!({"view": v, "a": bottom.clone(), "b": [40, 0, 30], "overshoot_mm": -1.0}), "overshoot");
}

/// `drawing.center_style.set` (#32487): with no length it changes nothing, adds no undo step and
/// answers the default. Each length given replaces the drawing's own and the rest stay, in one undo
/// step, and the reply names what changed. Set back to the default the drawing keeps no style and
/// saves as before. A length that is negative, longer than a sheet or not a number, and a key the
/// style doesn't have, are refused with nothing changed.
#[test]
fn center_style_set_changes_only_what_it_names_in_one_undo_step() {
    let (mut s, _, _) = fixture();
    let saved = |s: &Session| s.drawing("test").unwrap().to_json().unwrap();
    let before = saved(&s);
    let steps = s.undo.len();
    let read = run(&mut s, STYLE, json!({}));
    assert_eq!(
        (read["style"]["extension_mm"].clone(), read["style"]["gap_mm"].clone(), read["own"].clone()),
        (json!(2.0), json!(0.0), json!(false)),
        "{read}"
    );
    assert_eq!((read["changed"].clone(), s.undo.len(), saved(&s)), (json!([]), steps, before.clone()));

    let set = run(&mut s, STYLE, json!({"gap_mm": 1.5}));
    assert_eq!((set["changed"].clone(), set["own"].clone(), s.undo.len()), (json!(["gap_mm"]), json!(true), steps + 1), "{set}");
    assert_eq!(set["style"]["extension_mm"], json!(2.0), "the rest stay: {set}");
    let both = run(&mut s, STYLE, json!({"extension_mm": 4.0, "mark_mm": 2.5}));
    assert_eq!(both["changed"], json!(["extension_mm", "mark_mm"]), "{both}");
    assert_eq!(s.drawing("test").unwrap().centre_style().gap_mm, 1.5);
    assert_eq!(run(&mut s, STYLE, json!({"extension_mm": 4.0}))["changed"], json!([]), "the same length again");
    assert_eq!(s.undo.len(), steps + 2, "and no step for it");

    let back = run(&mut s, STYLE, json!({"extension_mm": 2.0, "gap_mm": 0.0, "mark_mm": 3.0}));
    assert_eq!(back["own"], json!(false), "{back}");
    assert_eq!(saved(&s), before, "back to the default: saved as before");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.drawing("test").unwrap().centre_style().extension_mm, 4.0, "undo puts the style back");

    for (params, why) in [
        (json!({"gap_mm": -1.0}), "centre style"),
        (json!({"mark_mm": 6000.0}), "centre style"),
        (json!({"extension_mm": "far"}), "extension_mm"),
        (json!({"dash_mm": 1.0}), "dash_mm"),
    ] {
        refused_without_change(&mut s, STYLE, params, why);
    }
}

/// A box 80 x 40 x 30 with two Ø8 holes through it along Y, at x = 20 and 50 and z = 15, and its top
/// right edge chamfered 10 along the top and 5 down the side ("Slope"), so the chamfer's front edge
/// runs from (70, 30) to (80, 25) in x and z, falling a half for each one across. A 1:1 front view
/// sees x and z as they are. The session, the view and a mark on each hole's front rim.
fn chamfered_box() -> (Session, u64, [Value; 2]) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    for (x, name) in [(20, "Left hole"), (50, "Right hole")] {
        let hole = json!({"radius": 4, "height": 42, "base": [x, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": name});
        run(&mut s, "solid.cylinder", hole);
    }
    run(&mut s, "solid.chamfer", json!({"edges": [[80, 20, 30]], "distance": 10, "distance2": 5, "body": "Box", "name": "Slope"}));
    run(&mut s, "drawing.create", json!({}));
    let view =
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 150]}))["view"].clone();
    let marks = [20, 50].map(|x| run(&mut s, ADD, json!({"view": view, "edge": [x + 4, 0, 15], "overshoot_mm": 2.0}))["mark"].clone());
    (s, ids::decode(view.as_str().unwrap()).unwrap(), marks)
}

/// Centre marks turned to lie along a straight edge (#32487). Before, each mark's first stroke (from
/// its -x arm's end to its +x arm's end) runs along the sheet's x. Aligned to the chamfer's edge in
/// one undo step, it falls a half for each one across, the edge's slope as the view draws it,
/// running rightwards, as long as before (2 x (4 + 2)). The same alignment again changes nothing.
/// When the chamfer turns (5 down becomes 2) the marks turn with it. With the chamfer gone the marks
/// are back on the sheet's axes, and their inspect reply says why; undo brings the turn back. Put
/// back on the axes in one step, the marks save the bytes they saved before. A list empty or with
/// a mark twice, an unknown mark, a round edge, an edge seen end on, marks on two views and an
/// unknown key are each refused with nothing changed.
#[test]
fn aligned_marks_turn_with_their_edge_in_one_undo_step() {
    use solidcraft_geom::paper::Item;
    use solidcraft_kernel::api::record::Seg2;
    let (mut s, view, marks) = chamfered_box();
    // The marks as the drawing saves them: the model changes below may move what else it saves.
    let saved = |s: &Session| serde_json::from_str::<Value>(&s.drawing("test").unwrap().to_json().unwrap()).unwrap()["centre_marks"].to_string();
    let before = saved(&s);
    let slope = json!([75, 0, 27.5]);
    // Each mark's first stroke on paper, as (dx, dy, length), once its view is drawn.
    let first_strokes = |s: &mut Session| -> Vec<[f64; 3]> {
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        crate::drawing_scene::extract(s, sheet).unwrap();
        let drawing = s.drawing("test").unwrap().clone();
        crate::drawing_scene::settle(s, &drawing);
        let scene = crate::drawing_scene::extract(s, sheet).unwrap();
        marks
            .iter()
            .map(|mark| {
                let id = ids::decode(mark.as_str().unwrap()).unwrap();
                let group =
                    scene.scene.groups.iter().find(|g| g.object == id).unwrap_or_else(|| panic!("not drawn: {:?}", scene.annotation_failures));
                let Some(Item::Stroke { path, .. }) = group.items.first() else { panic!("{:?}", group.items) };
                let [Seg2::Line { a, b }] = path.as_slice() else { panic!("{path:?}") };
                [b.x - a.x, b.y - a.y, a.dist(*b)]
            })
            .collect()
    };
    let falls = |strokes: &[[f64; 3]], slope: f64| {
        strokes.iter().all(|[dx, dy, length]| *dx > 0.0 && ((dy / dx).abs() - slope).abs() < 1e-9 && (length - 12.0).abs() < 1e-9)
    };
    assert!(falls(&first_strokes(&mut s), 0.0), "on the sheet's axes: {:?}", first_strokes(&mut s));

    let steps = s.undo.len();
    let aligned = run(&mut s, ALIGN, json!({"marks": marks, "edge": slope}));
    assert_eq!((aligned["changed"].clone(), s.undo.len()), (json!(marks), steps + 1), "both, in one undo step: {aligned}");
    let record = run(&mut s, INSPECT, json!({"mark": marks[0]}))["record"].clone();
    assert_eq!(record["along"]["body"], "Box", "{record}");
    let strokes = first_strokes(&mut s);
    assert!(falls(&strokes, 0.5), "along the chamfer's edge: {strokes:?}");
    assert_eq!(run(&mut s, ALIGN, json!({"marks": marks, "edge": slope}))["changed"], json!([]), "the same again");
    assert_eq!(s.undo.len(), steps + 1, "and no step for it");

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    let list = run(&mut s, "parameters.list", json!({"filter": "feature"}));
    let down = list["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(5.0)).unwrap()["name"].clone();
    run(&mut s, "parameters.change", json!({"name": down, "expression": "2 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let strokes = first_strokes(&mut s);
    assert!(falls(&strokes, 0.2), "the marks turn with the chamfer: {strokes:?}");

    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Slope"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let lost = run(&mut s, INSPECT, json!({"mark": marks[0]}));
    assert_eq!(lost["status"], "ok", "its circle is still there: {lost}");
    let warned = lost["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|w| w.contains("drawn on the sheet's axes"));
    assert!(warned, "{lost}");
    let strokes = first_strokes(&mut s);
    assert!(falls(&strokes, 0.0), "back on the sheet's axes: {strokes:?}");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let strokes = first_strokes(&mut s);
    assert!(falls(&strokes, 0.5), "undo brings the turn back: {strokes:?}");

    let steps = s.undo.len();
    let back = run(&mut s, ALIGN, json!({"marks": marks, "edge": null}));
    assert_eq!((back["changed"].clone(), s.undo.len()), (json!(marks), steps + 1), "{back}");
    assert_eq!(saved(&s), before, "back on the sheet's axes: the marks save as before");

    let other =
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [200, 60]}))["view"].clone();
    let elsewhere = run(&mut s, ADD, json!({"view": other, "edge": [24, 0, 15], "overshoot_mm": 2.0}))["mark"].clone();
    let one = |edge: Value| json!({"marks": [marks[0]], "edge": edge});
    for (params, why) in [
        (json!({"marks": [], "edge": slope}), "1 to 10000 centre marks"),
        (json!({"marks": [marks[0], marks[0]], "edge": slope}), "twice"),
        (json!({"marks": [ids::encode(view)], "edge": slope}), "no centre mark"),
        (json!({"marks": [marks[0], elsewhere], "edge": slope}), "more than one view"),
        (one(json!([24, 0, 15])), "isn't straight"),
        (one(json!([0, 20, 0])), "is seen end on"),
        (json!({"marks": [marks[0]], "edge": slope, "turn": 30}), "turn"),
    ] {
        refused_without_change(&mut s, ALIGN, params, why);
    }
}

/// `drawing.center_style.set` takes the break at dimensions too (#32487): 1 mm unless set, set in
/// one undo step and named in the reply. A negative break is refused with nothing changed.
#[test]
fn center_style_set_takes_the_break_at_dimensions() {
    let (mut s, _, _) = fixture();
    assert_eq!(run(&mut s, STYLE, json!({}))["style"]["break_mm"], json!(1.0));
    let steps = s.undo.len();
    let set = run(&mut s, STYLE, json!({"break_mm": 2.5}));
    assert_eq!((set["changed"].clone(), set["style"]["break_mm"].clone(), s.undo.len()), (json!(["break_mm"]), json!(2.5), steps + 1), "{set}");
    refused_without_change(&mut s, STYLE, json!({"break_mm": -0.5}), "centre style");
}

/// `drawing.center_style.set` takes the breaks choice too (#32487): until set, the reply shows
/// today's, a dimension's text and lines and no breaks at other text. Both are set in one undo step and
/// named in the reply. Set back, the drawing keeps no style and saves as before. A choice the style
/// doesn't have, or a switch that isn't true or false, is refused with nothing changed.
#[test]
fn center_style_set_takes_the_breaks_choice() {
    let (mut s, _, _) = fixture();
    let saved = |s: &Session| s.drawing("test").unwrap().to_json().unwrap();
    let before = saved(&s);
    let read = run(&mut s, STYLE, json!({}));
    assert_eq!((read["style"]["breaks"].clone(), read["style"]["break_at_text"].clone()), (json!("text_and_lines"), json!(false)), "{read}");
    let steps = s.undo.len();
    let set = run(&mut s, STYLE, json!({"breaks": "text", "break_at_text": true}));
    assert_eq!((set["changed"].clone(), set["own"].clone(), s.undo.len()), (json!(["breaks", "break_at_text"]), json!(true), steps + 1), "{set}");
    assert_eq!((set["style"]["breaks"].clone(), set["style"]["break_at_text"].clone()), (json!("text"), json!(true)), "{set}");
    let back = run(&mut s, STYLE, json!({"breaks": "text_and_lines", "break_at_text": false}));
    assert_eq!((back["own"].clone(), saved(&s)), (json!(false), before), "back to the default: saved as before");
    refused_without_change(&mut s, STYLE, json!({"breaks": "lines"}), "breaks");
    refused_without_change(&mut s, STYLE, json!({"break_at_text": "yes"}), "break_at_text");
}

/// #38838: a centre mark on a whole slot sits halfway between its round ends, lies along the slot and
/// runs 2 mm past its outline. The plate's slot is 8 wide between centres (30, 20) and (30, `top`),
/// `top` = 40, so its mark is at (30, 30), 20 + 8 + 2 x 2 long up the sheet and 8 + 2 x 2 across.
/// The second slot, between (60, 20) and (80, 35), leans 3 up for each 4 across: 25 + 6 + 4 along
/// it. When the first slot grows to 46 its mark follows. A dimension to the mark reads to the slot's
/// centre. An edge that ends no slot is refused, as is turning a slot's mark along another edge, and
/// without `slot` the mark is at the one end's own centre, as before.
#[test]
fn a_mark_on_a_whole_slot_sits_at_its_centre_and_follows_it() {
    use solidcraft_geom::paper::Item;
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "top", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 5, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [30, 20], "p1": [30, "top"], "width": 8}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0": [60, 20], "p1": [80, 35], "width": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "cut"}));
    run(&mut s, "drawing.create", json!({}));
    let view =
        run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1", "position_mm": [200, 150]}))["view"].clone();
    // The two strokes of mark `mark` on paper, from its -x arm's end to its +x arm's end and the same up.
    let strokes = |s: &mut Session, mark: &Value| -> [Vec2; 2] {
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        crate::drawing_scene::extract(s, sheet).unwrap();
        let drawing = s.drawing("test").unwrap().clone();
        crate::drawing_scene::settle(s, &drawing);
        let scene = crate::drawing_scene::extract(s, sheet).unwrap();
        let id = ids::decode(mark.as_str().unwrap()).unwrap();
        let group = scene.scene.groups.iter().find(|g| g.object == id).unwrap_or_else(|| panic!("not drawn: {:?}", scene.annotation_failures));
        let runs: Vec<Vec2> = group
            .items
            .iter()
            .map(|item| match item {
                Item::Stroke { path, .. } => match path.as_slice() {
                    [Seg2::Line { a, b }] => *b - *a,
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            })
            .collect();
        runs.try_into().unwrap_or_else(|runs| panic!("two strokes: {runs:?}"))
    };
    let near = |got: Vec2, x: f64, y: f64| (got.x - x).abs() < 1e-3 && (got.y - y).abs() < 1e-3;
    let at = |reply: &Value, x: f64, y: f64| {
        let centre: [f64; 3] = serde_json::from_value(reply["centre"].clone()).unwrap();
        assert!((centre[0] - x).abs() < 1e-4 && (centre[1] - y).abs() < 1e-4, "at {x}, {y}: {reply}");
    };
    let steps = s.undo.len();
    let upright = run(&mut s, ADD, json!({"view": view, "edge": [30, 44, 5], "overshoot_mm": 2.0, "slot": true}));
    assert_eq!(s.undo.len(), steps + 1);
    at(&upright, 30.0, 30.0);
    assert!((upright["radius_mm"].as_f64().unwrap() - 4.0).abs() < 1e-9, "{upright}");
    let [across, up] = strokes(&mut s, &upright["mark"]);
    assert!(near(across, 12.0, 0.0) && near(up, 0.0, 32.0), "{across:?} {up:?}");

    // (80, 35) and 3 further along (0.8, 0.6): the slot's upper end.
    let leaning = run(&mut s, ADD, json!({"view": view, "edge": [82.4, 36.8, 5], "overshoot_mm": 2.0, "slot": true}));
    at(&leaning, 70.0, 27.5);
    let [along, square] = strokes(&mut s, &leaning["mark"]);
    assert!(near(along, 35.0 * 0.8, 35.0 * 0.6) && near(square, -10.0 * 0.6, 10.0 * 0.8), "{along:?} {square:?}");

    // Seen from a corner the slot's side is 4 / sqrt(2) from its middle, further than the leaning
    // ellipse of its end is straight across, and both arms pass the outline by the 2 mm.
    let iso = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "iso", "scale": "1:1", "position_mm": [80, 80]}))["view"].clone();
    let oblique = run(&mut s, ADD, json!({"view": iso, "edge": [30, 44, 5], "overshoot_mm": 2.0, "slot": true}));
    let mut long = strokes(&mut s, &oblique["mark"]).map(|run| run.len());
    long.sort_by(f64::total_cmp);
    let want = [2.0 * 8.0_f64.sqrt() + 4.0, 28.0 * (2.0_f64 / 3.0).sqrt() + 4.0];
    assert!(long.iter().zip(want).all(|(got, want)| (got - want).abs() < 1e-3), "{long:?}, not {want:?}");

    let one_end = run(&mut s, ADD, json!({"view": view, "edge": [30, 44, 5], "overshoot_mm": 2.0}));
    at(&one_end, 30.0, 40.0);
    assert!(one_end["record"].get("slot").is_none(), "{one_end}");

    for (edge, why) in [([26, 30, 5], "isn't a round end of a slot"), ([50, 0, 5], "isn't a round end of a slot")] {
        refused_without_change(&mut s, ADD, json!({"view": view, "edge": edge, "overshoot_mm": 2.0, "slot": true}), why);
    }
    refused_without_change(&mut s, ALIGN, json!({"marks": [one_end["mark"], upright["mark"]], "edge": [50, 0, 5]}), "marks a whole slot");

    let kind = json!({"centres": {"a": {"mark": upright["mark"]}, "b": {"mark": leaning["mark"]}, "direction": "horizontal"}});
    let apart = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": kind}));
    assert!((apart["value"].as_f64().unwrap() - 40.0).abs() < 1e-4, "{apart}");

    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "parameters.change", json!({"name": "top", "expression": "46 mm"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    // The sketch solver grows the slot to within its own tolerance, and its width a little with it: the
    // mark fits the slot as it is.
    let state = s.model.state();
    let centres: Vec<Vec2> = state
        .sketches
        .iter()
        .flat_map(|solved| solved.sketch.curves.iter().map(move |curve| (solved, curve)))
        .filter_map(|(solved, curve)| match curve.kind {
            solidcraft_sketch::CurveKind::Arc { c, .. } => solved.sketch.point(c),
            _ => None,
        })
        .filter(|centre| (centre.x - 30.0).abs() < 1.0)
        .collect();
    let [one, other] = centres[..] else { panic!("the slot's two arcs: {centres:?}") };
    let (middle, between) = ((one + other) * 0.5, (other - one).len());
    assert!((middle.y - 33.0).abs() < 0.01 && (between - 26.0).abs() < 0.01, "the slot grew: {centres:?}");
    let grown = run(&mut s, INSPECT, json!({"mark": upright["mark"]}));
    at(&grown, middle.x, middle.y);
    let width = 2.0 * grown["radius_mm"].as_f64().unwrap();
    let [across, up] = strokes(&mut s, &upright["mark"]);
    let fits = (across.len() - width - 4.0).abs() < 1e-3 && (up.len() - between - width - 4.0).abs() < 1e-3;
    assert!(fits, "it grows with the slot, {width} wide: {across:?} {up:?}");

    // A notch in a round end leaves the end in pieces: that is no slot any more, and its mark is lost.
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [82.4, 36.8], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "cut"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert_eq!(run(&mut s, INSPECT, json!({"mark": leaning["mark"]}))["status"], "lost");
    assert_eq!(run(&mut s, INSPECT, json!({"mark": upright["mark"]}))["status"], "ok");
}
