//! Every legacy sketch popup uses the same card as the feature dialogs.
use super::*;
use crate::scenario::{self, Harness};
use crate::sketch_modify_ui::Mod;

#[test]
fn equation_forms_keep_their_own_formulas_when_switching_back() {
    let mut h = fixture();
    h.app.start("sketch.equation_curve");
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { y, end, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no equation window") };
    *y = "2 * t".into();
    *end = "90".into();
    for (option, expected, limit) in [("Explicit", "5 * sin(x)", "360"), ("Parametric", "2 * t", "90"), ("Explicit", "x * x", "12 mm")] {
        h.step(&json!({"click": {"handle": "dialog:Form"}})).unwrap();
        h.step(&json!({"click": {"handle": format!("dialog:Form:{option}")}})).unwrap();
        h.settle();
        let dialog = h.app.dialog.as_ref().unwrap();
        let cmds = apply_commands(&h.app, dialog).unwrap();
        assert_eq!(cmds[0].1["y"], expected);
        assert_eq!(cmds[0].1["end"], limit);
        if option == "Explicit" {
            let Some(Kind::SketchModify(Mod::Equation { explicit_y, explicit_range, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
                panic!("no equation window")
            };
            *explicit_y = "x * x".into();
            explicit_range[1] = "12 mm".into();
        }
    }
}

fn fixture() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[40,30]})).unwrap();
    h.frames(3);
    h
}

// ---------------------------------------------------------------------------
// #10181
// ---------------------------------------------------------------------------

/// #10181: the Project panel left open by a sketch that ends offers its context error
/// ("`sketch.project` is not available right now: no sketch is being edited") as something to
/// report: the dialog draws a "Create Issue…" button for a refusal that only says the sketch
/// is gone, which is guidance, not a failure.
#[test]
fn a_context_error_offers_no_create_issue_button_10181() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Body1"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.settle();
    h.app.session.selection = vec![Sel::Face { body: "Body1".into(), index: 5, point: cad_values::Vec3::new(20.0, 15.0, 20.0) }];
    h.app.start("sketch.project");
    h.frames(4);
    assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::SketchProject { .. })), "the Project panel opens for the live sketch");
    // The sketch ends while the Project panel is still open.
    h.app.finish_sketch();
    h.frames(4);
    if h.app.dialog.is_some() {
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
    }
    let error = h.app.dialog.as_ref().and_then(|d| d.error.clone());
    assert!(scenario::handle_at("dialog:create_issue").is_none(), "the Project panel offers its context error as something to report: {error:?}");
}

fn picked(h: &Harness, command: &str) -> Dialog {
    let mut d = Dialog::for_command(&h.app, command).unwrap();
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    if let Kind::SketchModify(k) = &d.kind
        && !d.inputs.is_empty()
    {
        d.inputs[0].items = vec![if matches!(k, Mod::Corner { .. }) {
            Sel::SketchPoint { id: sk.points.iter().find(|p| p.id != "origin").unwrap().id.clone() }
        } else {
            Sel::SketchCurve { id: sk.curves[0].id.clone(), sketch: None }
        }];
        if matches!(k, Mod::Mirror) {
            d.inputs[1].items = vec![Sel::SketchCurve { id: sk.curves[3].id.clone(), sketch: None }];
        }
        if matches!(k, Mod::PatternCirc { .. }) {
            d.inputs[1].items = vec![Sel::SketchPoint { id: "origin".into() }];
        }
    }
    if let Kind::SketchModify(Mod::Move { x, .. }) = &mut d.kind {
        *x = "2 mm".into();
    }
    d
}

fn card(h: &Harness) {
    let outer = scenario::rect_of("dialog:card").unwrap();
    for key in ["dialog:header", "dialog:hint:tool", "dialog:footer"] {
        assert!(outer.expand(1.0).contains_rect(scenario::rect_of(key).unwrap()), "{key}");
    }
    for key in ["dialog:close", "dialog:ok", "dialog:cancel"] {
        assert!(outer.contains(scenario::handle_at(key).unwrap()), "{key}");
    }
    if let Some(palette) = h.app.viewport.palette_rect {
        assert!(!palette.intersects(outer), "{outer:?} / {palette:?}");
    }
}

fn form(command: &str, labels: &[&str]) {
    let mut h = fixture();
    let d = picked(&h, command);
    let expected = apply_commands(&h.app, &d).unwrap();
    assert_eq!(expected[0].0, command);
    assert_eq!(super::command(&d.kind), Some(command));
    let before = h.app.session.doc.to_json();
    h.app.dialog = Some(d);
    h.frames(6);
    card(&h);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(apply_commands(&h.app, d).unwrap(), expected, "rendering retains all command parameters");
    assert_eq!(h.app.session.doc.to_json(), before, "preview never commits");
    for label in d.inputs.iter().map(|i| i.label).chain(labels.iter().copied()) {
        let rect = scenario::rect_of(&format!("dialog:row:{label}")).unwrap_or_else(|| panic!("{command}: missing {label}"));
        assert_eq!(rect.height(), Tokens::get().control_height);
    }
    let spec = solidcraft_engine::find_command(command).unwrap();
    assert!(h.widget(spec.label).is_some(), "header uses command label");
    assert!(!spec.icon.is_empty());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), before);
}

macro_rules! form_case {
    ($name:ident, $id:literal, [$($label:literal),*]) => {
        #[test] fn $name() { form($id, &[$($label),*]); }
    };
}

form_case!(scale, "sketch.scale", ["Factor"]);
form_case!(offset, "sketch.offset", ["Direction", "Distance", "Instances"]);
form_case!(mirror, "sketch.mirror", []);
form_case!(move_copy, "sketch.move", ["Position", "Angle"]);
form_case!(
    rectangular_pattern,
    "sketch.pattern.rectangular",
    [
        "ui.pattern_distance_type",
        "ui.quantity",
        "ui.spacing",
        "pattern.alignment",
        "ui.pattern_distance_type_2",
        "ui.quantity_2",
        "ui.spacing_2",
        "pattern.alignment_2"
    ]
);
form_case!(circular_pattern, "sketch.pattern.circular", ["Quantity", "Total angle", "Alignment"]);
form_case!(fillet, "sketch.fillet", ["Radius", "Continuity"]);
form_case!(chamfer_equal, "sketch.chamfer.equal_distance", ["Chamfer Type", "Distance"]);
form_case!(chamfer_two, "sketch.chamfer.two_distance", ["Chamfer Type", "Distance 1", "Distance 2"]);
form_case!(chamfer_angle, "sketch.chamfer.distance_angle", ["Chamfer Type", "Distance 1", "Angle"]);
form_case!(equation_curve, "sketch.equation_curve", ["Form", "Coordinates", "x(t)", "y(t)", "Start", "End", "Tolerance"]);

/// #32977: the Equation Curve window is two cards wide, so a formula with a few parameter names
/// in it can be read; the other sketch windows keep a card's width.
#[test]
fn equation_curve_window_is_wide_enough_for_a_long_formula() {
    let card = Tokens::get().form_card_width;
    let mut h = fixture();
    h.app.start("sketch.equation_curve");
    h.settle();
    assert_eq!(card_width(h.app.dialog.as_ref().expect("the equation window")), 2.0 * card);
    scenario::check(&mut h, &json!({"windows_fit": {"max_width": card * 2.5}})).expect("the window is drawn about two cards wide");
    assert!(scenario::check(&mut h, &json!({"windows_fit": {"max_width": card * 1.5}})).is_err(), "and wider than a card");
    h.app.dialog = None;
    h.app.start("sketch.offset");
    h.settle();
    assert_eq!(card_width(h.app.dialog.as_ref().expect("the offset window")), card);
}

/// Equation Curve (#8352): OK draws the curve from the window's formulas; its context menu
/// reopens the window on them, and OK then edits that curve instead of drawing another.
#[test]
fn equation_curve_window_draws_and_reopens_on_its_formulas() {
    let mut h = fixture();
    h.app.start("sketch.equation_curve");
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { form, explicit_y, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
        panic!("no equation window")
    };
    *form = 1;
    *explicit_y = "sin(90)".into();
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap().clone();
    let eq = sk.equations.first().cloned().expect("an equation curve");
    assert_eq!((eq.x.as_deref(), eq.y.as_str(), eq.end.as_str()), (None, "sin(90)", "360"));
    h.app.session.selection = vec![Sel::SketchCurve { id: eq.curve.clone(), sketch: None }];
    assert!(crate::sketch_modify_ui::selected_equation(&h.app).is_some());
    assert!(crate::sketch_modify_ui::edit_equation(&mut h.app, &eq.curve));
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { form, explicit_y, explicit_range: [_, end], .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind)
    else {
        panic!("no equation window")
    };
    assert_eq!((*form, explicit_y.as_str()), (1, "sin(90)"));
    *end = "20".into();
    let curves = sk.curves.len();
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert_eq!(sk.curves.len(), curves, "an edit, not another curve");
    assert_eq!(sk.equation_of(&eq.curve).map(|e| e.end.as_str()), Some("20"));
}

/// The window reaches the variable's unit (#9333): its checkbox draws the issue's curve, the
/// window reopens with it ticked, and unticking it reaches the curve too.
#[test]
fn equation_curve_window_gives_the_variable_its_ranges_unit() {
    use solidcraft_engine::sketch::VariableUnit;
    let mut h = fixture();
    h.app.session.execute("parameters.add", &json!({"name": "a", "expression": "10 mm"})).unwrap();
    h.app.start("sketch.equation_curve");
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { x, y, start, end, range_unit, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
        panic!("no equation window")
    };
    assert!(!*range_unit, "off to begin with");
    *x = "t".into();
    *y = "a ^ 2 / (4 * t)".into();
    *start = "a".into();
    *end = "3 * a".into();
    h.settle();
    let handle = format!("dialog:{}", solidcraft_ui_text::tr_by_id("ui.equation_variable_unit"));
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { range_unit, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no equation window") };
    assert!(*range_unit, "the click ticks it");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "the curve is made");
    let sid = h.app.session.active_sketch.unwrap();
    let eq = h.app.session.doc.sketch(sid).unwrap().equations.first().cloned().expect("an equation curve");
    assert_eq!(eq.variable_unit, VariableUnit::Range);
    assert!(crate::sketch_modify_ui::edit_equation(&mut h.app, &eq.curve));
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { y, start, end, range_unit, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
        panic!("no equation window")
    };
    assert!(*range_unit, "reopens ticked");
    *y = "t / 2".into();
    *start = "0".into();
    *end = "10".into();
    *range_unit = false;
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.sketch(sid).unwrap().equation_of(&eq.curve).map(|e| e.variable_unit), Some(VariableUnit::Number));
}

#[test]
fn create_sketch_uses_card_and_still_starts_immediately_on_plane_pick() {
    let mut h = Harness::new();
    h.app.start("sketch.create");
    h.frames(4);
    card(&h);
    assert!(scenario::rect_of("dialog:field:Plane").is_some());
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0));
    h.step(&json!({"click":{"plane":"XY"}})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!(h.app.session.active_sketch.is_some());
}

#[test]
fn intersect_dialog_filters_geometry_or_whole_bodies_and_controls_projection_link() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Post"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Post".into() }];
    h.app.start("sketch.intersect");
    h.frames(4);

    let d = h.app.dialog.as_ref().expect("Intersect opens an options dialog");
    assert!(matches!(d.kind, Kind::SketchIntersect { bodies: true, projection_link: true, construction: false }));
    assert_eq!(d.inputs[0].accept, crate::selection::BODY_OR_FEATURE);
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Post".into() }]);
    assert!(scenario::rect_of("dialog:row:ui.sketch_intersect_geometry").is_some());
    assert!(scenario::handle_at("dialog:Selection Filter").is_some());
    assert!(scenario::rect_of("dialog:row:Projection Link").is_some());

    h.step(&json!({"click":{"handle":"dialog:Selection Filter"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Selection Filter:Geometry"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].accept, super::INTERSECT_GEOMETRY);
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    h.step(&json!({"click":{"handle":"dialog:Selection Filter"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Selection Filter:Bodies"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].accept, crate::selection::BODY_OR_FEATURE);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: "Post".into() }]);
    h.step(&json!({"click":{"handle":"dialog:Projection Link"}})).unwrap();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchIntersect { projection_link: false, .. }));

    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Post".into() }];
    }
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        apply_commands(&h.app, d).unwrap(),
        vec![(
            "sketch.intersect".into(),
            json!({"strict_occurrence_references":true,"refs":[{"body":"Post","path":[]}],"projection_link":false,"construction":false})
        )]
    );
    // A model edge is cut with the plane too (#10484).
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Edge { body: "Post".into(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 10.0) }];
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(
        cmds,
        vec![(
            "sketch.intersect".into(),
            json!({"strict_occurrence_references":true,"refs":[{"edge":[0.0,0.0,10.0],"body":"Post","path":[]}],"projection_link":false,"construction":false})
        )]
    );
}

/// Intersect takes the lines of another sketch (#10484): a rectangle on XY, a sketch on a plane
/// across it, and a click on one of the rectangle's sides gives the point where it crosses.
#[test]
fn intersect_dialog_takes_a_line_of_another_sketch() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let rectangle = h.app.session.doc.features.last().unwrap().id;
    h.app.run("sketch.create", json!({"plane":"YZ","offset":20})).unwrap();
    h.app.run("view.home", json!({})).unwrap();
    h.app.start("sketch.intersect");
    h.settle();
    let d = h.app.dialog.as_ref().expect("Intersect opens an options dialog");
    assert!(matches!(d.kind, Kind::SketchIntersect { bodies: false, .. }));
    assert_eq!(d.inputs[0].accept, super::INTERSECT_GEOMETRY);

    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    // Intersect takes axes too (#40752), so a straight side comes as Project picks it: the
    // curve with its sketch. The command it sends is the same.
    let (sketch, id) = match d.inputs[0].items.as_slice() {
        [Sel::ExternalSketchCurve { sketch, id }] | [Sel::SketchCurve { id, sketch: Some(sketch) }] => (sketch, id),
        other => panic!("the side is picked: {other:?}"),
    };
    assert_eq!(*sketch, rectangle);
    let cmds = apply_commands(&h.app, d).unwrap();
    assert_eq!(
        cmds,
        vec![(
            "sketch.intersect".into(),
            json!({"strict_occurrence_references":true,"refs":[{"sketch":rectangle,"curve":id,"path":[]}],"projection_link":true,"construction":false})
        )]
    );
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let state = h.app.session.world_state().unwrap();
    let sk = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let link = &sk.sketch.links[0].id;
    let at: Vec<_> = sk.sketch.link_points(link).iter().filter_map(|p| sk.sketch.point(*p)).map(|p| sk.plane.to_world(p)).collect();
    assert_eq!(at.len(), 1, "{at:?}");
    assert!(at[0].dist(cad_values::Vec3::new(20.0, 0.0, 0.0)) < 1e-6, "{at:?}");
}

/// #40752: Intersect takes a construction plane and an axis. A click on a plane 10 above XY picks
/// it (it used to act like a click on empty space), and OK lays the line where it crosses the
/// sketch on XZ, linked to the plane; a click on the Y axis picks it too, as `{axis}`.
#[test]
fn intersect_dialog_takes_a_construction_plane_and_an_axis_40752() {
    let mut h = Harness::new();
    let plane = h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Plane1"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("sketch.create", json!({"plane": "XZ"})).unwrap();
    h.app.run("view.home", json!({})).unwrap();
    h.app.start("sketch.intersect");
    h.settle();
    let d = h.app.dialog.as_ref().expect("Intersect opens an options dialog");
    assert_eq!(d.inputs[0].accept & (crate::selection::PLANES | crate::selection::AXES), crate::selection::PLANES | crate::selection::AXES);

    h.step(&json!({"click":{"world":[4,4,10]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let [Sel::Plane { feature, .. }] = d.inputs[0].items.as_slice() else { panic!("the plane is picked: {:?}", d.inputs[0].items) };
    assert_eq!(*feature, Some(plane));
    let [(command, params)] = apply_commands(&h.app, d).unwrap().try_into().unwrap();
    assert_eq!(command, "sketch.intersect");
    assert_eq!(params["refs"].as_array().unwrap().len(), 1, "{params}");
    assert!(params["refs"][0]["plane"].is_string(), "{params}");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let state = h.app.session.world_state().unwrap();
    let sk = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.sketch.links.len(), 1);
    let link = &sk.sketch.links[0].id;
    let at: Vec<_> = sk.sketch.link_points(link).iter().filter_map(|p| sk.sketch.point(*p)).map(|p| sk.plane.to_world(p)).collect();
    assert_eq!(at.len(), 2, "{at:?}");
    assert!(at.iter().all(|p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9), "{at:?}");

    h.app.start("sketch.intersect");
    h.settle();
    h.step(&json!({"click":{"world":[0,6,0]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let [Sel::Axis { name, .. }] = d.inputs[0].items.as_slice() else { panic!("the axis is picked: {:?}", d.inputs[0].items) };
    assert_eq!(name, "Y");
    let [(_, params)] = apply_commands(&h.app, d).unwrap().try_into().unwrap();
    assert_eq!(params["refs"][0]["axis"], "Y", "{params}");
}

/// A Project of an edge and a vertex beside it names both in the status line: the curve, and
/// the point that is not one of its ends.
#[test]
fn project_status_names_a_lone_point_beside_a_curve() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Post"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":30})).unwrap();
    h.settle();
    h.app.start("sketch.project");
    h.settle();
    {
        let d = h.app.dialog.as_mut().expect("Project opens its dialog");
        d.inputs[0].items = vec![
            Sel::Edge { body: "Post".into(), index: 0, point: cad_values::Vec3::new(20.0, 0.0, 20.0) },
            Sel::Vertex { body: "Post".into(), point: cad_values::Vec3::new(40.0, 30.0, 20.0) },
        ];
    }
    h.app.status = None;
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.status.clone().map(|(text, _, error)| (text, error)), Some(("Project added 1 curve and 1 point to the sketch.".into(), false)));
}

#[test]
fn project_dialog_keeps_geometry_targets_and_can_project_whole_bodies_unlinked() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Plate".into() }];
    h.app.start("sketch.project");
    h.frames(4);

    let d = h.app.dialog.as_ref().expect("Project opens an options dialog");
    assert!(matches!(d.kind, Kind::SketchProject { bodies: true, projection_link: true, construction: false }));
    assert_eq!(d.inputs[0].accept, crate::selection::BODY_OR_FEATURE);
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Plate".into() }]);
    assert!(scenario::handle_at("dialog:Selection Filter").is_some());
    assert!(scenario::rect_of("dialog:row:Projection Link").is_some());

    h.step(&json!({"click":{"handle":"dialog:Selection Filter"}})).unwrap();
    assert!(scenario::handle_at("dialog:Selection Filter:Geometry").is_some());
    h.step(&json!({"click":{"handle":"dialog:Selection Filter:Geometry"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].accept, super::PROJECT_GEOMETRY);
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    h.step(&json!({"click":{"handle":"dialog:Selection Filter"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Selection Filter:Bodies"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Projection Link"}})).unwrap();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { projection_link: false, .. }));

    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Plate".into() }];
    }
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        apply_commands(&h.app, d).unwrap(),
        vec![(
            "sketch.project".into(),
            json!({"strict_occurrence_references":true,"refs":[{"body":"Plate","path":[]}],"projection_link":false,"construction":false})
        )]
    );
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let sketch = h.app.session.active_sketch.expect("Project leaves the sketch active");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sketch = &state.sketch(sketch).unwrap().sketch;
    assert!(sketch.links.is_empty());
    assert!(!sketch.curves.is_empty());
}

/// Project takes a point of another sketch (#13246): a point on XY, a sketch on a plane above
/// it, and a click on the point in the Project dialog picks it, where it used to do nothing.
/// The point sits where the Project panel does not cover it.
#[test]
fn project_dialog_takes_a_point_of_another_sketch_13246() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.point", json!({"point":[30,-20],"id":"pt"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let first = h.app.session.doc.features.last().unwrap().id;
    h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap();
    h.app.run("sketch.point", json!({"point":[-30,10],"id":"own"})).unwrap();
    h.app.run("view.home", json!({})).unwrap();
    h.app.start("sketch.project");
    h.settle();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { bodies: false, .. }));
    // The sketch's own point is not something Project takes.
    h.step(&json!({"click":{"world":[-30,10,20]}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
    h.step(&json!({"click":{"world":[30,-20,0]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::ExternalSketchPoint { sketch: first, id: "pt".into() }], "the point is picked");
    let cmds = apply_commands(&h.app, d).unwrap();
    assert_eq!(
        cmds,
        vec![(
            "sketch.project".into(),
            json!({"strict_occurrence_references":true,"refs":[{"sketch":first,"point":"pt","path":[]}],"projection_link":true,"construction":false})
        )]
    );
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let state = h.app.session.world_state().unwrap();
    let sk = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert!(
        sk.sketch.points.iter().any(|p| p.id != "origin" && (p.pos.x - 30.0).abs() < 1e-6 && (p.pos.y + 20.0).abs() < 1e-6),
        "the point is projected"
    );
}

/// #25300: a sketch on a face projects the face's edges, so a click on one of those edges in
/// Project landed on the sketch's own projected line, and so did a pre-selected line. Project
/// can't take the sketch's own geometry, so OK sent nothing. Now the pre-selected line is left
/// out and the click falls through to the body's edge under the line.
#[test]
fn project_takes_the_body_edge_under_the_sketchs_own_projected_line_25300() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Body1"})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"face":[20,15,20]},"project_edges":true})).unwrap();
    h.app.run("view.home", json!({})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.expect("the sketch is open");
    let own = {
        let state = crate::open_meshing::session_world(&h.app.session);
        state.sketch(sketch).and_then(|ss| ss.sketch.curves.first().map(|c| c.id.clone())).expect("the face's edges are projected")
    };
    h.app.session.selection = vec![Sel::SketchCurve { id: own, sketch: None }];
    h.app.start("sketch.project");
    h.settle();
    let d = h.app.dialog.as_ref().expect("Project opens its dialog");
    assert!(d.inputs[0].items.is_empty(), "the sketch's own line is not taken: {:?}", d.inputs[0].items);
    // The middle of the top face's front edge, where the projected line lies on it.
    h.step(&json!({"click":{"world":[20,0,20]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert!(
        matches!(d.inputs[0].items.as_slice(), [Sel::Edge { body, .. }] if body == "Body1"),
        "the body's edge is picked: {:?}",
        d.inputs[0].items
    );
    let cmds = apply_commands(&h.app, d).expect("OK has a command to send");
    assert_eq!(cmds[0].0, "sketch.project");
}

/// Project's Geometry field takes a named construction point and makes a linked point of it
/// (#12075).
#[test]
fn project_dialog_takes_a_construction_point() {
    let mut h = Harness::new();
    let id = h.app.run("construct.point.vertex", json!({"point": {"point": [10, 5, 20]}, "name": "Point1"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("sketch.create", json!({"plane": "YZ"})).unwrap();
    h.app.start("sketch.project");
    h.frames(4);
    let point = Sel::ConstructionPoint { name: "Point1".into(), feature: None };
    {
        let d = h.app.dialog.as_mut().expect("Project opens its dialog");
        assert_ne!(d.inputs[0].accept & crate::selection::CONSTRUCTION_POINTS, 0, "the Geometry field takes construction points");
        d.inputs[0].items = vec![point];
    }
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        apply_commands(&h.app, d).unwrap(),
        vec![(
            "sketch.project".into(),
            json!({"strict_occurrence_references":true,"refs":[{"point":"Point1"}],"projection_link":true,"construction":false})
        )]
    );
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.expect("Project leaves the sketch active");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sketch = &state.sketch(sketch).unwrap().sketch;
    assert_eq!(sketch.links.len(), 1);
    assert_eq!(sketch.links[0].source, solidcraft_engine::sketch::LinkSource::ConstructionPoint { feature: id });
    assert_eq!(sketch.link_points(&sketch.links[0].id).len(), 1);
}

#[test]
fn apply_commits_once_keeps_values_and_waits_for_new_selection_ok_closes() {
    for command in ["sketch.offset", "sketch.mirror", "sketch.pattern.rectangular", "sketch.pattern.circular"] {
        let mut h = fixture();
        h.app.dialog = Some(picked(&h, command));
        h.settle();
        let before = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(1.0), "{command}");
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.settle();
        assert_eq!(h.app.session.undo.len(), undo + 1, "{command}: one Apply, one undo");
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.inputs.iter().all(|i| i.items.is_empty()));
        assert_eq!(d.active, 0);
        // Repick the original input; the numeric values are unchanged.
        let next = picked(&h, command);
        h.app.dialog.as_mut().unwrap().inputs = next.inputs;
        let after = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(before, after);
        h.settle();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{command}: OK closes");
    }
}

/// OK in the Offset dialog follows the drawing line type, as the command does (#37055): construction
/// curves in Construction mode, normal ones in Normal mode and in Centerline mode.
#[test]
fn ok_in_the_offset_dialog_follows_construction_mode() {
    for (mode, construction) in [(1, true), (0, false), (2, false)] {
        let mut h = fixture();
        crate::sketch_palette::set_mode(&mut h.app, mode);
        let sketch = |h: &Harness| h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().clone();
        let before = sketch(&h).curves.len();
        h.app.dialog = Some(picked(&h, "sketch.offset"));
        h.settle();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "mode {mode}: {:?}", h.app.status);
        let made = sketch(&h).curves.split_off(before);
        assert!(!made.is_empty() && made.iter().all(|c| c.construction == construction), "mode {mode}: {made:?}");
        crate::sketch_palette::set_mode(&mut h.app, 0);
    }
}

/// Interface › Dialog buttons › Top (#6708): Apply sits between Cancel and OK in the header row
/// and still commits once, keeping the dialog open.
#[test]
fn apply_in_the_header_row_commits_once_and_keeps_the_dialog() {
    let mut h = fixture();
    h.call("ui.prefs", json!({"dialog_buttons":"top"}));
    h.app.dialog = Some(picked(&h, "sketch.offset"));
    h.settle();
    let header = scenario::rect_of("dialog:header").unwrap();
    assert!(scenario::rect_of("dialog:footer").is_none());
    let (cancel, apply, ok) =
        (scenario::rect_of("dialog:cancel").unwrap(), scenario::rect_of("dialog:apply").unwrap(), scenario::rect_of("dialog:ok").unwrap());
    assert!(header.contains_rect(cancel) && header.contains_rect(apply) && header.contains_rect(ok));
    assert!(cancel.right() < apply.left() && apply.right() < ok.left());
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
    h.settle();
    assert_eq!(h.app.session.undo.len(), undo + 1, "one Apply, one undo");
    assert!(h.app.dialog.is_some(), "Apply keeps the dialog");
    assert_eq!(scenario::rect_of("dialog:apply"), Some(apply), "the buttons stay where they were");
}

/// Interface › Dialog buttons › Top (#9860): the sketch panel's Finish Sketch row sits above its
/// options, and below them with the preference off.
#[test]
fn sketch_panel_finish_row_follows_dialog_buttons() {
    for (placement, on_top) in [("top", true), ("bottom", false)] {
        let mut h = fixture();
        h.call("ui.prefs", json!({"dialog_buttons": placement}));
        h.settle();
        let finish = scenario::rect_of("sketch_palette:finish").unwrap_or_else(|| panic!("{placement}: no Finish Sketch"));
        let first = scenario::rect_of("sketch_palette:toggle:show_constraints").unwrap_or_else(|| panic!("{placement}: no first option"));
        if on_top {
            assert!(finish.bottom() <= first.top(), "top: Finish {finish:?} above its first option {first:?}");
        } else {
            assert!(first.bottom() <= finish.top(), "bottom: Finish {finish:?} below its first option {first:?}");
        }
        assert!(scenario::handle_at("sketch_palette:finish").is_some(), "{placement}: the handle stays");
    }
}

/// Cancel Sketch (#19961) sits beside Finish Sketch, left of it as Cancel sits left of OK in every
/// dialog footer, and follows Dialog buttons with it; the footer keeps its two rows and no row
/// covers another or the options.
#[test]
fn sketch_panel_cancel_sits_beside_finish_and_follows_dialog_buttons() {
    for (placement, on_top) in [("top", true), ("bottom", false)] {
        let mut h = fixture();
        h.call("ui.prefs", json!({"dialog_buttons": placement}));
        h.settle();
        let rect = |name: &str| scenario::rect_of(name).unwrap_or_else(|| panic!("{placement}: no {name}"));
        let (finish, look, slice, cancel) =
            (rect("sketch_palette:finish"), rect("sketch_palette:look_at"), rect("sketch_palette:slice"), rect("sketch_palette:cancel"));
        let first = rect("sketch_palette:toggle:show_constraints");
        assert_eq!((cancel.top(), cancel.bottom()), (finish.top(), finish.bottom()), "{placement}: Cancel shares Finish's row");
        assert!(cancel.right() <= finish.left(), "{placement}: Cancel {cancel:?} left of Finish {finish:?}");
        assert!((cancel.width() - finish.width()).abs() < 1.0, "{placement}: equal halves {cancel:?} {finish:?}");
        assert!(finish.bottom() <= look.top(), "{placement}: rows {finish:?} {look:?}");
        assert!(look.right() <= slice.left() && (slice.top(), slice.bottom()) == (look.top(), look.bottom()), "{placement}: Look At | Slice");
        if on_top {
            assert!(look.bottom() <= first.top(), "top: Look At {look:?} above the first option {first:?}");
        } else {
            let palette = h.app.viewport.palette_rect.unwrap();
            assert!(first.bottom() <= finish.top(), "bottom: options {first:?} above Finish {finish:?}");
            assert!(look.bottom() <= palette.bottom(), "bottom: Look At {look:?} inside the panel {palette:?}");
        }
    }
}

#[test]
fn picked_list_removes_one_item_and_field_still_activates_input() {
    let mut h = fixture();
    let mut d = picked(&h, "sketch.scale");
    let second = h.app.session.doc.sketch(1).unwrap().curves[1].id.clone();
    d.inputs[0].items.push(Sel::SketchCurve { id: second.clone(), sketch: None });
    h.app.dialog = Some(d);
    h.frames(4);
    assert!(crate::scenario::handle_at("dialog:list:Entities:0:remove").is_none(), "the list starts folded, as in every dialog");
    h.step(&json!({"click":{"handle":"dialog:list_toggle:Entities"}})).unwrap();
    h.frames(2);
    // Hovering a row lights its curve in the sketch.
    let row = crate::scenario::handle_at("dialog:list:Entities:1:remove").unwrap();
    h.call("ui.move", json!({"x": row.x, "y": row.y}));
    h.frames(2);
    assert!(matches!(&h.app.viewport.hover, Some(crate::viewport::Hit::SketchCurve { id, .. }) if *id == second), "{:?}", h.app.viewport.hover);
    h.step(&json!({"click":{"handle":"dialog:list:Entities:0:remove"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::SketchCurve { id: second, sketch: None }]);
    h.step(&json!({"click":{"handle":"dialog:Base point"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);
}

#[test]
fn panel_dimension_preserves_expression_and_command_and_ok_closes() {
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name":"span","expression":"3 mm"})).unwrap();
    h.app.dialog = Some(Dialog::edit_param(&h.app.session, "span"));
    h.frames(4);
    card(&h);
    assert!(h.ctx.memory(|m| m.focused().is_some()), "single-value popup takes keyboard focus on open");
    h.step(&json!({"click":{"handle":"dialog:span"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"2 * 5 mm"})).unwrap();
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands, vec![("parameters.change".into(), json!({"name":"span","expression":"2 * 5 mm"}))]);
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.param("span").unwrap().expr, "2 * 5 mm");
}

#[test]
fn text_and_text_move_cards_preserve_parameters_and_cancel_live_edits() {
    let mut h = fixture();
    let out = h.app.run("sketch.text", json!({"text":"II","at":[50,20],"height":8})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: out["curves"][0].as_str().unwrap().into(), sketch: None }];
    h.app.start("sketch.edit_text");
    h.frames(4);
    card(&h);
    for label in ["Text", "Font", "Style", "Alignment", "Position", "Height", "Angle", "Letter Spacing", "Line Spacing", "Path"] {
        assert!(scenario::rect_of(&format!("dialog:row:{label}")).is_some(), "{label}");
    }
    let before = h.app.session.doc.to_json();
    h.step(&json!({"text":"Changed"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    h.app.session.selection = vec![Sel::SketchCurve { id: out["curves"][0].as_str().unwrap().into(), sketch: None }];
    h.app.start("sketch.move");
    h.frames(4);
    card(&h);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::TextMove(_)));
    assert!(scenario::handle_at("dialog:Distance X").is_some());
    assert!(scenario::handle_at("dialog:Distance Y").is_some());
    assert!(scenario::handle_at("dialog:Create Copy").is_some());
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.dialog.is_none());
}

#[test]
fn apply_keeps_the_panel_open_after_asynchronous_evaluation() {
    let mut h = fixture();
    let mut d = picked(&h, "sketch.pattern.rectangular");
    let cmds = apply_commands(&h.app, &d).unwrap();
    let prepared = h.app.session.scratch().compute_commands(&cmds, None).unwrap();
    d.repeat_after_apply = true;
    h.app.dialog = Some(d);
    let (finish, done) = std::sync::mpsc::channel();
    h.app.applying =
        Some(Applying { done, ready: None, started: crate::now_ms(), cmds, seen: true, progress: Default::default(), quality: Default::default() });
    let undo = h.app.session.undo.len();
    h.frames(2);
    assert_eq!(h.app.session.undo.len(), undo);
    finish.send(Ok(prepared)).ok().unwrap();
    h.frames(3);
    assert!(h.app.applying.is_none());
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(d.inputs.iter().all(|i| i.items.is_empty()));
    assert!(!d.repeat_after_apply);
}

#[test]
fn circular_pattern_quantity_arrows_step_the_count_within_its_limits_and_keep_parameters() {
    let mut h = fixture();
    h.app.dialog = Some(picked(&h, "sketch.pattern.circular"));
    h.settle();
    let count = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::SketchModify(Mod::PatternCirc { count, .. }) => count.clone(),
        other => panic!("not a sketch pattern window: {other:?}"),
    };
    let set = |h: &mut Harness, text: &str| {
        if let Some(Kind::SketchModify(Mod::PatternCirc { count, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *count = text.into();
        }
        h.frames(2);
    };
    let sent = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["count"].clone();
    let previewed = |h: &Harness| crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["count"].clone();
    assert_eq!(count(&h), "6");
    h.step(&json!({"click":{"handle":"dialog:Quantity up"}})).unwrap();
    assert_eq!(count(&h), "7");
    assert_eq!((sent(&h), previewed(&h)), (json!("7"), json!("7")), "the preview follows the arrow as it follows typing");
    h.step(&json!({"click":{"handle":"dialog:Quantity down"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Quantity down"}})).unwrap();
    assert_eq!(count(&h), "5");
    // A circular pattern needs the original and one copy, and makes at most 500.
    set(&mut h, "2");
    h.step(&json!({"click":{"handle":"dialog:Quantity down"}})).unwrap();
    assert_eq!(count(&h), "2");
    set(&mut h, "500");
    h.step(&json!({"click":{"handle":"dialog:Quantity up"}})).unwrap();
    assert_eq!(count(&h), "500");
    // A count typed past the limit steps back inside it.
    set(&mut h, "900");
    h.step(&json!({"click":{"handle":"dialog:Quantity down"}})).unwrap();
    assert_eq!(count(&h), "500");
    // An expression keeps its parameter: the arrows adjust a trailing offset.
    h.app.run("parameters.add", json!({"name":"holes","expression":"4","unit":""})).unwrap();
    set(&mut h, "holes");
    h.step(&json!({"click":{"handle":"dialog:Quantity up"}})).unwrap();
    assert_eq!((count(&h), sent(&h)), ("holes + 1".into(), json!("holes + 1")), "the command keeps the parameter");
    for _ in 0..2 {
        h.step(&json!({"click":{"handle":"dialog:Quantity down"}})).unwrap();
    }
    assert_eq!((count(&h), sent(&h)), ("holes - 1".into(), json!("holes - 1")));
    // Text that is not a count leaves the arrows without effect.
    set(&mut h, "nothing");
    h.step(&json!({"click":{"handle":"dialog:Quantity up"}})).unwrap();
    assert_eq!(count(&h), "nothing");
}

#[test]
fn rectangular_pattern_quantity_arrows_keep_both_directions_within_the_copy_limit() {
    let mut h = fixture();
    h.app.dialog = Some(picked(&h, "sketch.pattern.rectangular"));
    h.settle();
    let counts = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::SketchModify(Mod::PatternRect { count, count2, .. }) => (count.clone(), count2.clone()),
        other => panic!("not a sketch pattern window: {other:?}"),
    };
    let (one, _) = counts(&h);
    h.step(&json!({"click":{"handle":"dialog:ui.quantity_2 up"}})).unwrap();
    assert_eq!(counts(&h), (one.clone(), "2".into()));
    if let Some(Kind::SketchModify(Mod::PatternRect { count, count2, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (*count, *count2) = ("250".into(), "2".into());
    }
    h.frames(2);
    // 250 × 2 is the 500 copies a sketch pattern makes at most.
    h.step(&json!({"click":{"handle":"dialog:ui.quantity up"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ui.quantity_2 up"}})).unwrap();
    assert_eq!(counts(&h), ("250".into(), "2".into()));
    h.step(&json!({"click":{"handle":"dialog:ui.quantity down"}})).unwrap();
    assert_eq!(counts(&h), ("249".into(), "2".into()));
}

#[test]
fn sketch_pattern_dialog_preserves_expression_text_when_applying_and_editing() {
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name":"pitch","expression":"30","unit":"mm"})).unwrap();
    for command in ["sketch.pattern.rectangular", "sketch.pattern.circular"] {
        let mut d = picked(&h, command);
        match &mut d.kind {
            Kind::SketchModify(Mod::PatternRect { count, spacing, .. }) => {
                *count = "1 + 2".into();
                *spacing = "pitch".into();
            }
            Kind::SketchModify(Mod::PatternCirc { count, angle, .. }) => {
                *count = "1 + 2".into();
                *angle = "45 deg + 45 deg".into();
            }
            _ => panic!("expected a sketch pattern dialog"),
        }
        let cmds = apply_commands(&h.app, &d).unwrap();
        assert_eq!(cmds[0].1["count"], "1 + 2");
        let (key, expression) = if command.ends_with("rectangular") { ("spacing", "pitch") } else { ("angle", "45 deg + 45 deg") };
        assert_eq!(cmds[0].1[key], expression);
        let result = h.app.run(command, cmds[0].1.clone()).unwrap();
        if command.ends_with("rectangular") {
            h.app.run("parameters.change", json!({"name":"pitch","expression":"40"})).unwrap();
        }
        assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, result["pattern"].as_str().unwrap()));
        match &h.app.dialog.as_ref().unwrap().kind {
            Kind::SketchModify(Mod::PatternRect { count, spacing, .. }) => {
                assert_eq!(count, "1 + 2");
                assert_eq!(spacing, expression);
            }
            Kind::SketchModify(Mod::PatternCirc { count, angle, .. }) => {
                assert_eq!(count, "1 + 2");
                assert_eq!(angle, expression);
            }
            _ => panic!("expected a sketch pattern dialog"),
        }
    }
}

#[test]
fn a_driven_pattern_spacing_shows_its_value_and_takes_a_new_quantity() {
    let mut h = fixture();
    let created = |r: &serde_json::Value| r["created"]["curves"][0].as_str().unwrap().to_string();
    let circle = created(&h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 2})).unwrap());
    h.app.run("sketch.constraint.fix", json!({"entity": circle, "fixed": true})).unwrap();
    let made = h.app.run("sketch.pattern.rectangular", json!({"entities": [circle], "count": 4, "spacing": 10, "dir": [1, 0]})).unwrap();
    let (pattern, k) = (made["pattern"].as_str().unwrap().to_string(), made["dimensions"][0].as_str().unwrap().to_string());
    // A line between the seed and the first copy, made equal to a 12 mm line, sets the spacing.
    let bridge = created(&h.app.run("sketch.line", json!({"points": [[0, 0], [10, 0]], "construction": true})).unwrap());
    let line = created(&h.app.run("sketch.line", json!({"points": [[0, -10], [12, -10]]})).unwrap());
    h.app.run("sketch.constraint.horizontal", json!({"line": line})).unwrap();
    h.app.run("sketch.constraint.fix", json!({"entity": format!("{line}.start"), "fixed": true})).unwrap();
    h.app.run("sketch.dimension", json!({"entities": [line], "type": "length", "value": 12})).unwrap();
    h.app.run("sketch.toggle_driven", json!({"constraint": k, "driven": true})).unwrap();
    h.app.run("sketch.constraint.equal", json!({"a": bridge, "b": line})).unwrap();
    assert!(crate::sketch_modify_ui::edit_pattern(&mut h.app, &pattern));
    let mut d = h.app.dialog.take().unwrap();
    let Kind::SketchModify(Mod::PatternRect { count, spacing, .. }) = &mut d.kind else { panic!("expected a sketch pattern dialog") };
    assert_eq!(spacing, "12 mm");
    *count = "5".into();
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["pattern"], pattern.as_str());
    h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.patterns.iter().find(|p| p.id == pattern).map(|p| p.instances.len()), Some(4));
    let driven = sk.constraints.iter().find(|c| c.id == k).unwrap();
    assert!(driven.driven && driven.kind.value().is_some_and(|v| (v - 12.0).abs() < 1e-6), "{driven:?}");
}

/// Transform scales, turns and moves what is picked as one, by handles on its box or by the
/// window's numbers, and OK applies it in a single step.
#[test]
fn transform_handles_and_fields_scale_move_and_turn_the_picks() {
    let mut h = fixture();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let ids: Vec<String> = {
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        sk.curves.iter().map(|c| c.id.clone()).collect()
    };
    let mut d = Dialog::for_command(&h.app, "sketch.transform").unwrap();
    d.inputs[0].items = ids.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.app.dialog = Some(d);
    h.frames(4);
    let state = |h: &Harness| match h.app.dialog.as_ref().map(|d| d.kind.clone()) {
        Some(Kind::SketchModify(Mod::Transform { x, y, factor, angle, frame })) => (x, y, factor, angle, frame),
        other => panic!("no transform window: {other:?}"),
    };
    // The box is the rectangle's: 30 x 20 around (25, 20).
    assert_eq!(state(&h).4, Some(([25.0, 20.0], [30.0, 20.0])));
    // The corner at (40, 30) dragged to (55, 40): one and a half times the size about the corner at (10, 10).
    h.step(&json!({"drag": [{"handle": "transform:handle:3"}, {"world": [55, 40, 0]}]})).unwrap();
    h.frames(3);
    let (x, y, factor, _, _) = state(&h);
    assert!((factor.parse::<f64>().unwrap() - 1.5).abs() < 0.05, "scaled: {factor}");
    assert!(x.starts_with("7.5") && y.starts_with("5"), "the middle moved to (32.5, 25): {x}, {y}");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in (0..sk.curves.len()).flat_map(|i| sk.polyline(i)) {
        lo = (lo.0.min(p.x), lo.1.min(p.y));
        hi = (hi.0.max(p.x), hi.1.max(p.y));
    }
    assert!((lo.0 - 10.0).abs() < 0.5 && (lo.1 - 10.0).abs() < 0.5, "the fixed corner stayed: {lo:?}");
    assert!((hi.0 - 55.0).abs() < 1.5 && (hi.1 - 40.0).abs() < 1.5, "the far corner went to (55, 40): {hi:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let top = (0..sk.curves.len()).flat_map(|i| sk.polyline(i)).fold(f64::MIN, |m, p| m.max(p.x));
    assert!((top - 40.0).abs() < 1e-6, "one undo puts it back: {top}");
}

#[test]
fn transform_applies_the_dimensioned_rectangle_shown_in_its_preview() {
    for profile in [false, true] {
        let mut h = fixture();
        for (line, value) in [("l1", 30), ("l2", 20)] {
            h.app.run("sketch.dimension", json!({"entities": [line], "type": "length", "value": value})).unwrap();
        }
        let mut dialog = Dialog::for_command(&h.app, "sketch.transform").unwrap();
        dialog.inputs[0].items = if profile {
            vec![Sel::Profile { sketch: h.app.session.active_sketch.unwrap(), index: 0 }]
        } else {
            ["l1", "l2", "l3", "l4"].map(|id| Sel::SketchCurve { id: id.into(), sketch: None }).to_vec()
        };
        h.app.dialog = Some(dialog);
        h.frames(4);
        if let Some(Kind::SketchModify(Mod::Transform { factor, angle, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *factor = "2".into();
            *angle = "30 deg".into();
        }
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let a = sk.point(sk.resolve_point("l1.start").unwrap()).unwrap();
        let b = sk.point(sk.resolve_point("l1.end").unwrap()).unwrap();
        let edge = b - a;
        assert!((edge.len() - 60.0).abs() < 1e-6, "the applied width matches Scale 2: {edge:?}");
        assert!((edge.angle().to_degrees() - 30.0).abs() < 1e-6, "the applied rotation matches Angle 30: {edge:?}");
    }
}

/// #11718: a point picked as Transform's Center is what Scale works about: the rectangle's corner
/// at (10, 10) stays while the rectangle doubles, and the handles' box is drawn about it too.
#[test]
fn transform_scales_about_a_picked_center() {
    let mut h = fixture();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let (ids, corner) = {
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let corner = sk.points.iter().find(|p| p.id != "origin" && p.pos.dist(cad_values::Vec2::new(10.0, 10.0)) < 1e-9).unwrap().id.clone();
        (sk.curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), corner)
    };
    let mut d = Dialog::for_command(&h.app, "sketch.transform").unwrap();
    assert_eq!(d.inputs.get(1).map(|i| i.label), Some("Center"), "the window takes a Center point");
    d.inputs[0].items = ids.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.app.dialog = Some(d);
    h.frames(4);
    // The corner is under the box's corner handle: with Center waiting for a pick, a click there
    // picks the point instead of starting a scale.
    h.step(&json!({"call": "ui.dialogInput", "params": {"index": 1}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"sketch": [10, 10]}})).unwrap();
    h.frames(3);
    let picked = h.app.dialog.as_ref().unwrap().inputs[1].items.clone();
    assert_eq!(picked, vec![Sel::SketchPoint { id: corner.clone() }], "the corner is the Center");
    assert!(crate::scenario::handle_at("transform:handle:5").is_some(), "with Center picked, the handles work again");
    if let Some(Kind::SketchModify(Mod::Transform { factor, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *factor = "2".into();
    }
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::SketchModify(k) = &d.kind else { panic!("no transform window") };
    let (cmd, p) = crate::sketch_modify_ui::commands(&h.app, k, &d.inputs, &d.extra).unwrap().remove(0);
    assert_eq!((cmd.as_str(), &p["center"]), ("sketch.transform", &json!(corner)), "{p}");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in (0..sk.curves.len()).flat_map(|i| sk.polyline(i)) {
        lo = (lo.0.min(p.x), lo.1.min(p.y));
        hi = (hi.0.max(p.x), hi.1.max(p.y));
    }
    assert!((lo.0 - 10.0).abs() < 1e-6 && (lo.1 - 10.0).abs() < 1e-6, "the picked corner stayed: {lo:?}");
    assert!((hi.0 - 70.0).abs() < 1e-6 && (hi.1 - 50.0).abs() < 1e-6, "twice the size away from it: {hi:?}");
}

/// #14496: a click inside the outer of two nested rectangles picks that rectangle for
/// Transform, and turning it by 45 degrees leaves the inner rectangle where it was.
#[test]
fn transform_turns_only_the_rectangle_clicked_inside_not_the_one_inside_it() {
    let mut h = fixture();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[20,15],"p1":[30,25]})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let corners = |h: &Harness, lines: &[&str]| -> Vec<cad_values::Vec2> {
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        lines.iter().map(|l| sk.point(sk.resolve_point(&format!("{l}.start")).unwrap()).unwrap()).collect()
    };
    let inner = ["l5", "l6", "l7", "l8"];
    let before = corners(&h, &inner);
    h.step(&json!({"start": "sketch.transform"})).unwrap();
    h.frames(2);
    // Between the two rectangles: the outer one's region, which has the inner one as its hole.
    h.step(&json!({"click": {"sketch": [14, 20]}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("the Transform window");
    let mut picked = crate::sketch_modify_ui::entity_ids(&h.app, &d.inputs, 0);
    picked.sort();
    assert_eq!(picked, ["l1", "l2", "l3", "l4"], "the outer rectangle alone");
    if let Some(Kind::SketchModify(Mod::Transform { angle, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *angle = "45 deg".into();
    }
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let after = corners(&h, &inner);
    for (a, b) in before.iter().zip(&after) {
        assert!(a.dist(*b) < 1e-9, "the inner rectangle stayed: {before:?} -> {after:?}");
    }
    let outer = corners(&h, &["l1"]);
    let edge = corners(&h, &["l2"])[0] - outer[0];
    assert!((edge.angle().to_degrees() - 45.0).abs() < 1e-6, "the outer rectangle turned by 45 degrees: {edge:?}");
    // The preference keeps the earlier pick: the region with the curves of its hole.
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.preferences.region_pick_takes_holes = true;
    h.settle();
    h.step(&json!({"start": "sketch.transform"})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"sketch": [14, 20]}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().expect("the Transform window");
    let mut picked = crate::sketch_modify_ui::entity_ids(&h.app, &d.inputs, 0);
    picked.sort();
    assert_eq!(picked, ["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8"], "both rectangles with the preference on");
}

/// An Intersect whose result the sketch hides (Projected Geometries off) said nothing, so it
/// looked as if the pick had done nothing, and each try laid another point on the first. The
/// status line now says what was added and why it is not shown, and the same curve again adds
/// no second point.
#[test]
fn intersect_says_what_it_added_and_that_projected_geometries_hides_it() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"YZ","offset":20})).unwrap();
    h.app.run("sketch.options", json!({"show_projected": false})).unwrap();
    h.app.run("view.home", json!({})).unwrap();
    h.settle();
    let intersect = |h: &mut Harness, at: [f64; 3]| {
        h.app.status = None;
        h.app.start("sketch.intersect");
        h.settle();
        h.step(&json!({"click":{"world":at}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        (h.app.status.clone().map(|(text, _, error)| (text, error)), sk.links.len(), sk.points.len())
    };
    let (status, links, points) = intersect(&mut h, [10.0, 0.0, 0.0]);
    assert_eq!(
        status,
        Some((
            "Intersect added 1 point to the sketch. The result is hidden because Projected Geometries is off in the sketch palette.".into(),
            false
        ))
    );
    assert_eq!(links, 1);
    // The same side again adds nothing, and the refusal is guidance: nothing to report.
    let (status, again, more) = intersect(&mut h, [10.0, 0.0, 0.0]);
    assert_eq!((again, more), (links, points), "{status:?}");
    h.frames(2);
    assert!(h.app.dialog.as_ref().and_then(|d| d.error.clone()).is_some_and(|e| e.contains("already intersected")), "{status:?}");
    assert!(scenario::handle_at("dialog:create_issue").is_none(), "no Create Issue for a pick the sketch holds");
    h.app.dialog = None;
    // Shown, the status says only what was added.
    h.app.run("sketch.options", json!({"show_projected": true})).unwrap();
    let (status, links, _) = intersect(&mut h, [10.0, 30.0, 0.0]);
    assert_eq!(status, Some(("Intersect added 1 point to the sketch.".into(), false)));
    assert_eq!(links, 2);
}

// ---------------------------------------------------------------------------
// Project: chains and marquees of another sketch's curves (#14927)
// ---------------------------------------------------------------------------

/// Sketch 1 on XY holds a two-line chain (0,0)-(20,0)-(20,20) and a lone line far from it; a
/// second sketch above it is being edited with the Project dialog open, seen from above.
fn project_chain_fixture() -> (Harness, u64, Vec<String>, String) {
    project_chain_fixture_in(false)
}

/// The same scene, with a box body beside the chain when `body` is set: its edges are model
/// geometry a marquee in Project takes.
fn project_chain_fixture_in(body: bool) -> (Harness, u64, Vec<String>, String) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    if body {
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Post"})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0],[20,20]],"infer":false})).unwrap();
    h.app.run("sketch.line", json!({"points":[[60,40],[80,40]],"infer":false,"connect":false})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let first = h.app.session.doc.features.last().unwrap().id;
    let (chain, lone) = {
        let state = h.app.session.world_state().unwrap();
        let ids: Vec<String> = state.sketch(first).unwrap().sketch.curves.iter().map(|c| c.id.clone()).collect();
        assert_eq!(ids.len(), 3, "a two-line chain and one lone line: {ids:?}");
        (ids[..2].to_vec(), ids[2].clone())
    };
    h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.step(&json!({"call": "ui.camera", "params": {"target": [40, 20, 0], "distance": 160}})).unwrap();
    h.app.start("sketch.project");
    h.settle();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { .. }));
    if !body {
        assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { bodies: false, .. }));
    }
    (h, first, chain, lone)
}

fn external_curves(h: &Harness, sketch: u64) -> Vec<String> {
    let mut ids: Vec<String> = h.app.dialog.as_ref().unwrap().inputs[0]
        .items
        .iter()
        .filter_map(|s| match s {
            Sel::ExternalSketchCurve { sketch: sk, id } if *sk == sketch => Some(id.clone()),
            _ => None,
        })
        .collect();
    ids.sort();
    ids
}

/// Double-clicking a curve of another sketch adds its whole joined chain to Geometry, as the
/// Entities dialogs do for the active sketch (#8390), and not the lone line.
#[test]
fn project_double_click_takes_the_whole_chain_of_another_sketch_14927() {
    let (mut h, first, mut chain, _) = project_chain_fixture();
    chain.sort();
    h.step(&json!({"click":{"world":[10,0,0]},"double":true})).unwrap();
    assert_eq!(external_curves(&h, first), chain, "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
    // The chain is one toggle: a second double-click takes it out again.
    h.frames(30);
    h.step(&json!({"click":{"world":[10,0,0]},"double":true})).unwrap();
    assert!(external_curves(&h, first).is_empty());
}

/// A window marquee takes the curves of other sketches that lie wholly inside it.
#[test]
fn project_window_box_takes_curves_of_other_sketches_14927() {
    let (mut h, first, mut chain, _) = project_chain_fixture();
    chain.sort();
    h.step(&json!({"drag": [{"world": [-5, -5, 0]}, {"world": [25, 25, 0]}]})).unwrap();
    assert_eq!(external_curves(&h, first), chain, "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
    // A window that cuts through a curve does not take it.
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.step(&json!({"drag": [{"world": [-5, -5, 0]}, {"world": [10, 25, 0]}]})).unwrap();
    assert!(external_curves(&h, first).is_empty(), "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
}

/// A crossing marquee takes every curve it touches, and only those.
#[test]
fn project_crossing_box_takes_the_curves_it_touches_14927() {
    let (mut h, first, mut chain, lone) = project_chain_fixture();
    chain.sort();
    h.step(&json!({"drag": [{"world": [30, 10, 0]}, {"world": [10, -5, 0]}]})).unwrap();
    assert_eq!(external_curves(&h, first), chain, "touches both lines of the chain, not {lone}");
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "sketch.project");
    assert_eq!(cmds[0].1["refs"].as_array().unwrap().len(), 2);
}

/// The curves of `sketch` in Geometry, whichever way they were picked: a click on a straight line
/// gives `SketchCurve` naming the sketch, a chain or box gives `ExternalSketchCurve`.
fn project_picked_curves(h: &Harness, sketch: u64) -> Vec<String> {
    let mut ids: Vec<String> = h.app.dialog.as_ref().unwrap().inputs[0]
        .items
        .iter()
        .filter_map(|s| match s {
            Sel::ExternalSketchCurve { sketch: sk, id } | Sel::SketchCurve { id, sketch: Some(sk) } if *sk == sketch => Some(id.clone()),
            _ => None,
        })
        .collect();
    ids.sort();
    ids
}

/// A click on a line that a double-click or box already took out of the chain takes that one
/// line out, as a click on a picked line does: it is the same item, not another one added beside it.
#[test]
fn project_click_toggles_a_curve_the_chain_already_took_14927() {
    let (mut h, first, chain, _) = project_chain_fixture();
    h.step(&json!({"click":{"world":[10,0,0]},"double":true})).unwrap();
    assert_eq!(project_picked_curves(&h, first), chain);
    h.frames(30);
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_eq!(project_picked_curves(&h, first), vec![chain[1].clone()], "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
}

/// And the other way round: a line picked by a click is not taken twice by the chain over it.
#[test]
fn project_chain_does_not_duplicate_a_curve_a_click_already_took_14927() {
    let (mut h, first, chain, _) = project_chain_fixture();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    assert_eq!(project_picked_curves(&h, first), vec![chain[0].clone()]);
    h.frames(30);
    h.step(&json!({"click":{"world":[10,0,0]},"double":true})).unwrap();
    assert_eq!(project_picked_curves(&h, first), chain, "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2);
}

/// A box over a curve a click already took does not add it a second time.
#[test]
fn project_box_does_not_duplicate_a_curve_a_click_already_took_14927() {
    let (mut h, first, chain, _) = project_chain_fixture();
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.step(&json!({"drag": [{"world": [-5, -5, 0]}, {"world": [25, 25, 0]}], "shift": true})).unwrap();
    assert_eq!(project_picked_curves(&h, first), chain, "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2);
}

/// A marquee over model edges and the curves of another sketch takes what it took before curves
/// joined it: the edges alone (#14927). Project's default marquee does not change.
#[test]
fn project_box_over_edges_and_curves_still_takes_only_the_edges_14927() {
    let (mut h, first, chain, _) = project_chain_fixture_in(true);
    h.step(&json!({"drag": [{"world": [30, 10, 0]}, {"world": [10, -5, 0]}]})).unwrap();
    let items = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert!(items.iter().any(|s| matches!(s, Sel::Edge { .. })), "the box touches an edge of the body: {items:?}");
    assert!(external_curves(&h, first).is_empty(), "no curve of {chain:?} joins the edges: {items:?}");
}

/// With a body in the design, a marquee that reaches no model geometry still takes the curves of
/// the other sketches.
#[test]
fn project_box_beside_the_model_still_takes_curves_of_other_sketches_14927() {
    let (mut h, first, _, lone) = project_chain_fixture_in(true);
    h.call("ui.camera", json!({"target":[65,35,0],"distance":180}));
    h.step(&json!({"drag": [{"world": [55, 35, 0]}, {"world": [85, 45, 0]}]})).unwrap();
    assert_eq!(external_curves(&h, first), vec![lone], "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
}

/// Dialog previews and deferred submissions carry the same explicit policy and displayed path.
/// The dialog's commands take the strict occurrence policy and the displayed copy's path;
/// executing their JSON directly on the engine proves it does not need UI session state.
#[test]
fn projection_dialog_preview_and_apply_keep_explicit_policy_and_displayed_copy() {
    for command in ["sketch.project", "sketch.intersect"] {
        let mut h = Harness::new();
        let a1 = h.app.run("component.create", json!({"name":"A"})).unwrap()["occurrence"].as_u64().unwrap();
        let source =
            h.app.run("sketch.create", json!({"plane":if command == "sketch.intersect" {"XZ"} else {"XY"}})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points":[[2,-5],[2,5]],"ids":["source"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let a2 = h.app.run("occurrence.copy", json!({"occurrence":a1})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("occurrence.move", json!({"occurrence":a2,"translate":[50,0,0]})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("component.create", json!({"name":"B"})).unwrap();
        let receiver = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch: source, id: "source".into() }];
        let commands = apply_commands(&h.app, &d).unwrap();
        assert_eq!(preview_commands(&h.app, &d).unwrap(), commands);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, command);
        assert_eq!(commands[0].1["strict_occurrence_references"], true);
        assert_eq!(commands[0].1["refs"][0]["path"], json!([a1]));
        let reply = h.app.session.execute(&commands[0].0, &commands[0].1).unwrap();
        let link = reply["links"][0]["link"].as_str().unwrap();
        let expected = Some(vec![a1]);
        assert_eq!(h.app.session.doc.sketch(receiver).unwrap().link(link).unwrap().placement.as_ref().map(|p| p.source.clone()), expected);
        h.app.run("sketch.finish", json!({})).unwrap();
        let mut reopened = solidcraft_engine::Session::default();
        reopened.doc = solidcraft_engine::doc::format::read(&h.app.session.doc.to_json()).unwrap().into();
        reopened.refresh();
        let st = reopened.model.state();
        let stored = st.sketch(receiver).unwrap().sketch.link(link).unwrap();
        assert_eq!(stored.placement.as_ref().map(|p| p.source.clone()), expected);
        assert!(!stored.lost);
    }
}

/// The projection workflow has no option any more: the removed control key is accepted and
/// ignored, the checkbox handle is gone, and no preference exports or enables anything.
#[test]
fn project_link_tools_control_key_is_gone() {
    let mut h = fixture();
    let before = h.app.session.doc.to_json();
    assert_eq!(h.call("ui.set", json!({"projectLinkTools":true}))["ok"], true, "an unknown UI key is accepted");
    assert_eq!(h.call("ui.set", json!({"projectLinkTools":"yes"}))["ok"], true, "any value for an unknown key is ignored");
    assert_eq!(h.app.session.doc.to_json(), before, "a UI key edits no design");
    h.app.start("sketch.project");
    h.frames(4);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { .. }));
    assert!(crate::scenario::handle_at("project:link-tools").is_none(), "the checkbox handle is gone");
    let exported = h.app.prefs();
    let prefs: Value = serde_json::from_str(&exported).unwrap();
    assert!(prefs.get("projectLinkTools").is_none());
    assert!(prefs["preferences"].get("project_link_tools").is_none());
    assert_eq!(h.call("ui.prefs", json!({"projection_workflow_ui":true}))["ok"], false, "the removed preference is still refused");
    h.step(&json!({"key":"Escape"})).unwrap();
}

/// A 3D sketch's equation window takes z(t) (#12662): OK draws a 3D curve, and the window
/// reopens on its formulas.
#[test]
fn equation_curve_window_lifts_the_curve_with_z_in_a_3d_sketch() {
    let mut h = fixture();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    h.app.start("sketch.equation_curve");
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { x, y, z, end, three_d, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
        panic!("no equation window")
    };
    assert!(*three_d, "the window knows the sketch is a 3D one");
    *x = "10 * cos(t)".into();
    *y = "10 * sin(t)".into();
    *z = "t".into();
    *end = "6".into();
    h.settle();
    assert!(scenario::rect_of("dialog:row:z(t)").is_some(), "a 3D sketch offers z(t)");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "the curve is made");
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap().clone();
    let eq = sk.equations.first().cloned().expect("an equation curve");
    assert_eq!(eq.z.as_deref(), Some("t"));
    assert!(sk.wire_index(&eq.curve).is_some(), "a 3D curve");
    assert!(crate::sketch_modify_ui::edit_equation(&mut h.app, &eq.curve));
    h.settle();
    let Some(Kind::SketchModify(Mod::Equation { z, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no equation window") };
    assert_eq!(z.as_str(), "t", "reopens on its z(t)");
    // Clearing the row and pressing OK takes the formula away: the curve is a plane curve again.
    z.clear();
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    let sk = h.app.session.doc.sketch(sid).unwrap().clone();
    assert!(sk.equations.iter().all(|e| e.z.is_none()), "z(t) is gone");
    assert!(sk.wire_index(&eq.curve).is_none(), "the 3D curve is gone");
    assert_eq!(sk.equations.len(), 1, "one curve, one equation");
}

/// Choose `name` in the window's Coordinates list.
fn pick_coordinates(h: &mut Harness, name: &str) {
    for handle in ["dialog:Coordinates".to_string(), format!("dialog:Coordinates:{name}")] {
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.settle();
    }
}

/// The window's Coordinates (#35574): spherical ones name the rows after their formulas and start
/// with a curve of their own, OK draws it, and the window reopens on them.
#[test]
fn equation_curve_window_takes_spherical_coordinates_in_a_3d_sketch() {
    let mut h = fixture();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    h.app.start("sketch.equation_curve");
    h.settle();
    pick_coordinates(&mut h, "Spherical");
    for row in ["r(t)", "theta(t)", "phi(t)"] {
        assert!(scenario::rect_of(&format!("dialog:row:{row}")).is_some(), "{row}");
    }
    assert!(scenario::rect_of("dialog:row:x(t)").is_none(), "the rows are named after the coordinates");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "the curve is made");
    let sid = h.app.session.active_sketch.unwrap();
    let eq = h.app.session.doc.sketch(sid).unwrap().equations.first().cloned().expect("an equation curve");
    assert_eq!(eq.coordinates, solidcraft_engine::sketch::Coordinates::Spherical);
    assert_eq!((eq.x.as_deref(), eq.y.as_str(), eq.z.as_deref()), (Some("20"), "t / 2", Some("t")));
    assert!(crate::sketch_modify_ui::edit_equation(&mut h.app, &eq.curve));
    h.settle();
    assert!(scenario::rect_of("dialog:row:theta(t)").is_some(), "reopens in its coordinates");
    // A formula somebody wrote stays when the coordinates change.
    let Some(Kind::SketchModify(Mod::Equation { x, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no equation window") };
    *x = "30".into();
    h.settle();
    pick_coordinates(&mut h, "Cylindrical");
    let Some(Kind::SketchModify(Mod::Equation { x, y, z, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no equation window") };
    assert_eq!((x.as_str(), y.as_str(), z.as_str()), ("30", "t / 2", "t"));
}

/// On the plane the choice is between x, y and polar coordinates (#35574).
#[test]
fn a_plane_sketchs_equation_window_takes_polar_coordinates() {
    let mut h = fixture();
    h.app.start("sketch.equation_curve");
    h.settle();
    h.step(&json!({"click": {"handle": "dialog:Coordinates"}})).unwrap();
    h.settle();
    assert!(scenario::rect_of("dialog:Coordinates:Polar").is_some() && scenario::rect_of("dialog:Coordinates:Spherical").is_none());
    h.step(&json!({"click": {"handle": "dialog:Coordinates:Polar"}})).unwrap();
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "the curve is made");
    let sid = h.app.session.active_sketch.unwrap();
    let eq = h.app.session.doc.sketch(sid).unwrap().equations.first().cloned().expect("an equation curve");
    assert_eq!(eq.coordinates, solidcraft_engine::sketch::Coordinates::Cylindrical);
    assert_eq!((eq.x.as_deref(), eq.y.as_str(), eq.z), (Some("t / 9"), "t", None));
}

/// A plane sketch's window offers no z(t): its curves stay on the plane.
#[test]
fn a_plane_sketchs_equation_window_offers_no_z() {
    let mut h = fixture();
    h.app.start("sketch.equation_curve");
    h.settle();
    assert!(scenario::rect_of("dialog:row:z(t)").is_none(), "no z(t) on the plane");
    // One left from a 3D curve shows until it is cleared, as OK would send it (#35574).
    for (left, shown) in [("t", true), ("", false)] {
        let Some(Kind::SketchModify(Mod::Equation { z, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no equation window") };
        *z = left.into();
        h.settle();
        assert_eq!(scenario::rect_of("dialog:row:z(t)").is_some(), shown, "z(t) = {left:?}");
    }
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.settle();
}

/// The Project dialog provides a Construction option to project references as construction geometry.
#[test]
fn project_dialog_has_construction_option_to_project_as_construction() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Plate".into() }];
    h.app.start("sketch.project");
    h.frames(4);

    let d = h.app.dialog.as_ref().expect("Project opens an options dialog");
    assert!(matches!(d.kind, Kind::SketchProject { bodies: true, projection_link: true, construction: false }));
    assert!(scenario::rect_of("dialog:row:Construction").is_some(), "Construction row exists");

    // Toggle Construction on
    h.step(&json!({"click":{"handle":"dialog:Construction"}})).unwrap();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { construction: true, .. }));

    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        apply_commands(&h.app, d).unwrap(),
        vec![(
            "sketch.project".into(),
            json!({"strict_occurrence_references":true,"refs":[{"body":"Plate","path":[]}],"projection_link":true,"construction":true})
        )]
    );

    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());

    let sketch = h.app.session.active_sketch.expect("Project leaves the sketch active");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert!(!sk.curves.is_empty(), "projected curves exist");
    assert!(sk.curves.iter().all(|c| c.construction), "all projected curves are construction");

    // Because all projected curves are construction, no profiles are formed for extrusion.
    let inspect = h.app.session.execute("sketch.inspect", &json!({"sketch": sketch})).unwrap();
    assert_eq!(inspect["profiles"].as_array().map(Vec::len), Some(0), "no profile created from construction lines");
}

/// If the project_construction preference is on, the Project dialog defaults Construction to on,
/// and toggling it off projects as normal geometry.
#[test]
fn project_dialog_respects_session_construction_and_allows_toggling_off() {
    let mut h = Harness::new();
    h.app.session.project_construction = true;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Plate".into() }];
    h.app.start("sketch.project");
    h.frames(4);

    let d = h.app.dialog.as_ref().expect("Project opens an options dialog");
    assert!(matches!(d.kind, Kind::SketchProject { construction: true, .. }), "starts with construction true");

    // Toggle Construction off
    h.step(&json!({"click":{"handle":"dialog:Construction"}})).unwrap();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { construction: false, .. }));

    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();

    let sketch = h.app.session.active_sketch.expect("Project leaves the sketch active");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert!(!sk.curves.is_empty());
    assert!(sk.curves.iter().all(|c| !c.construction), "curves are normal geometry");
    let inspect = h.app.session.execute("sketch.inspect", &json!({"sketch": sketch})).unwrap();
    assert_eq!(inspect["profiles"].as_array().map(Vec::len), Some(1), "normal geometry forms a profile");
}

/// The Intersect dialog also provides a Construction option.
#[test]
fn intersect_dialog_has_construction_option() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Post"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Post".into() }];
    h.app.start("sketch.intersect");
    h.frames(4);

    let d = h.app.dialog.as_ref().expect("Intersect opens an options dialog");
    assert!(matches!(d.kind, Kind::SketchIntersect { construction: false, .. }));
    assert!(scenario::rect_of("dialog:row:Construction").is_some());

    h.step(&json!({"click":{"handle":"dialog:Construction"}})).unwrap();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchIntersect { construction: true, .. }));

    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        apply_commands(&h.app, d).unwrap(),
        vec![(
            "sketch.intersect".into(),
            json!({"strict_occurrence_references":true,"refs":[{"body":"Post","path":[]}],"projection_link":true,"construction":true})
        )]
    );

    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();

    let sketch = h.app.session.active_sketch.expect("Intersect leaves sketch active");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert!(!sk.curves.is_empty());
    assert!(sk.curves.iter().all(|c| c.construction));
}

/// Project's Geometry filter offers Tangent chain: ticked, one pick of a rounded block's top edge
/// brings its whole smooth outline, and OK projects all of it. The Bodies filter has no edges to
/// chain, so it shows no switch, and going back to Geometry starts unticked.
#[test]
fn project_tangent_chain_projects_the_smooth_outline() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "B"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 5], [40, 0, 5], [0, 20, 5], [40, 20, 5]], "radius": 4, "tangent_chain": false})).unwrap();
    let world = crate::open_meshing::session_world(&h.app.session);
    let b = world.body("B").unwrap();
    // The straight top front edge: every point of it at y = 0, z = 10.
    let index = b.mesh().edges.iter().position(|e| e.len() > 1 && e.iter().all(|p| p.y.abs() < 1e-6 && (p.z - 10.0).abs() < 1e-6)).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 30})).unwrap();
    h.settle();
    h.app.start("sketch.project");
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].chain, Some(false), "Geometry offers the switch, off");
    let pick = Sel::Edge { body: "B".into(), index, point: cad_values::Vec3::new(20.0, 0.0, 10.0) };
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick);
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 8, "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
    // Each filter keeps its own selection. Returning to Geometry restores its chain and all eight edges.
    h.step(&json!({"click":{"handle":"dialog:Selection Filter"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Selection Filter:Bodies"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].chain, None);
    h.step(&json!({"click":{"handle":"dialog:Selection Filter"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Selection Filter:Geometry"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].chain, Some(true));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 8);
    // Confirm with the restored edges.
    h.app.status = None;
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let (text, _, error) = h.app.status.clone().expect("Project says what it added");
    assert!(!error && text.contains("8 curves"), "{text}");
}

#[test]
fn project_tangent_chain_stops_at_a_corner_in_the_source_sketch() {
    let mut h = Harness::new();
    let source = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"ids":["base"]})).unwrap();
    h.app.run("sketch.arc.center_point", json!({"center":[20,10],"start":[20,0],"end":[30,10],"id":"bend"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[30,10],[30,30],[50,30]],"ids":["rise","corner"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let target = h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap()["sketch"].as_u64().unwrap();
    h.app.start("sketch.project");
    h.settle();
    let pick = Sel::ExternalSketchCurve { sketch: source, id: "bend".into() };
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick);
    h.frames(2);
    assert_eq!(external_curves(&h, source), ["bend"]);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(external_curves(&h, source), ["base", "bend", "rise"]);
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.sketch(target).unwrap().curves.len(), 3);
}

/// When the Sketch Palette is in Construction mode, Project starts with Construction ticked.
/// Unticking it projects normal geometry without changing the palette's Construction mode.
#[test]
fn project_dialog_starts_with_construction_from_palette_and_override_produces_normal() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    crate::sketch_palette::set_mode(&mut h.app, 1);
    h.app.session.selection = vec![Sel::Body { name: "Plate".into() }];
    h.app.start("sketch.project");
    h.frames(4);

    let d = h.app.dialog.as_ref().expect("Project opens an options dialog");
    assert!(matches!(d.kind, Kind::SketchProject { construction: true, .. }), "starts ticked in Construction mode");

    // Unticking Construction overrides this projection only; the palette stays in Construction mode.
    h.step(&json!({"click":{"handle":"dialog:Construction"}})).unwrap();
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchProject { construction: false, .. }));
    assert_eq!(crate::sketch_palette::mode(&h.app), 1, "palette stays in Construction mode");

    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();

    let sketch = h.app.session.active_sketch.expect("Project leaves the sketch active");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert!(!sk.curves.is_empty(), "projected curves exist");
    assert!(sk.curves.iter().all(|c| !c.construction), "explicitly unticked Construction makes normal curves");
    assert_eq!(crate::sketch_palette::mode(&h.app), 1, "palette still in Construction mode after OK");
    crate::sketch_palette::set_mode(&mut h.app, 0);
}

/// Switching the Sketch Palette line mode while Project or Intersect is open updates the
/// dialog's Construction checkbox to match.
#[test]
fn project_and_intersect_dialogs_follow_palette_line_mode_changes() {
    for (cmd, body) in [("sketch.project", "Plate"), ("sketch.intersect", "Post")] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":body})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
        crate::sketch_palette::set_mode(&mut h.app, 1);
        h.app.session.selection = vec![Sel::Body { name: body.into() }];
        h.app.start(cmd);
        h.frames(4);

        let is_construction = |app: &crate::SolveApp| match &app.dialog.as_ref().unwrap().kind {
            Kind::SketchProject { construction, .. } | Kind::SketchIntersect { construction, .. } => *construction,
            other => panic!("unexpected dialog {other:?}"),
        };
        assert!(is_construction(&h.app), "{cmd}: starts ticked when palette is Construction");

        crate::sketch_palette::set_mode(&mut h.app, 0);
        assert!(!is_construction(&h.app), "{cmd}: unticks when palette switches to Normal");

        crate::sketch_palette::set_mode(&mut h.app, 1);
        assert!(is_construction(&h.app), "{cmd}: ticks when palette switches back to Construction");

        crate::sketch_palette::set_mode(&mut h.app, 0);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();

        let sketch = h.app.session.active_sketch.expect("sketch stays active");
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sketch).unwrap().sketch;
        assert!(!sk.curves.is_empty(), "{cmd}: curves created");
        assert!(sk.curves.iter().all(|c| !c.construction), "{cmd}: Normal mode produces normal curves");
    }
}

/// Centerline mode still turns projected lines into centerlines (#9945), although the Project
/// dialog always sends its Construction checkbox.
#[test]
fn project_in_centerline_mode_makes_centerlines() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":10})).unwrap();
    crate::sketch_palette::set_mode(&mut h.app, 2);
    h.app.session.selection = vec![Sel::Body { name: "Plate".into() }];
    h.app.start("sketch.project");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();

    let sketch = h.app.session.active_sketch.expect("Project leaves the sketch active");
    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(sketch).unwrap().sketch;
    assert!(!sk.curves.is_empty(), "projected curves exist");
    assert!(sk.curves.iter().all(|c| c.centerline), "Centerline mode makes the projected lines centerlines: {:?}", sk.curves);
    crate::sketch_palette::set_mode(&mut h.app, 0);
}

/// With Include 3D Geometry active, points of another visible sketch are pickable and clicking one
/// includes it as a 3D reference point at its true 3D position rather than projecting it onto the
/// active sketch plane (#25287).
#[test]
fn include_3d_picks_and_includes_other_sketch_points_in_3d() {
    use solidcraft_kernel::api::Vec3;
    let mut h = Harness::new();
    let src = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let pt_id = h.app.run("sketch.point", json!({"point": [25, 15]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();

    let dst = h.app.run("sketch.create", json!({"plane": "XY", "offset": 60})).unwrap()["sketch"].as_u64().unwrap();
    h.app.cam.yaw = 0.6;
    h.app.cam.pitch = 0.5;
    h.app.cam.target = Vec3::new(25.0, 15.0, 30.0);
    h.app.cam.distance = 180.0;
    h.app.start("sketch.include_3d");
    h.frames(2);

    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let world = Vec3::new(25.0, 15.0, 0.0);
    let screen = proj.to_screen(world).expect("source sketch point is on screen");
    let hits = crate::viewport::pick(&h.app, &proj, screen);
    assert!(
        hits.iter().any(|hit| matches!(hit, crate::viewport::Hit::SketchPoint { sketch, id, .. } if *sketch == src && *id == pt_id)),
        "Include 3D Geometry must pick points on other sketches: {hits:?}"
    );

    let mut tool = h.app.tool.take().expect("Include 3D Geometry tool is active");
    crate::sketch_tools::on_click(&mut h.app, &mut tool, &proj, screen);
    h.app.tool = Some(tool);
    h.frames(2);

    let state = crate::open_meshing::session_world(&h.app.session);
    let sk = &state.sketch(dst).unwrap().sketch;
    assert_eq!(sk.wires.len(), 1, "expected 1 included 3D point wire: {:?}", sk.wires);
    let wire_id = sk.wires[0].id.clone();
    assert_eq!(sk.wires[0].pts.len(), 1);
    assert!(sk.wires[0].pts[0].dist(world) < 1e-6, "included point should stay at {world:?}, got {:?}", sk.wires[0].pts[0]);
    assert_eq!(sk.points.len(), 1, "active sketch should not flatten the point onto its plane: {:?}", sk.points);

    // The included 1-point wire is also pickable with default preferences (`select_3d_curve_points` off).
    assert!(!h.app.preferences.select_3d_curve_points);
    let hits_after = crate::viewport::pick(&h.app, &proj, screen);
    let want_3d = format!("{wire_id}:0");
    assert!(
        hits_after.iter().any(|hit| matches!(hit, crate::viewport::Hit::SketchPoint3d { sketch, id, .. } if *sketch == dst && *id == want_3d)),
        "included 3D point wire must be pickable under default preferences: {hits_after:?}"
    );
}

fn auto_options(h: &mut Harness) -> &mut crate::sketch_modify_ui::auto_constrain::Options {
    let Some(Kind::SketchModify(Mod::AutoConstrain(options))) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
        panic!("missing Auto Constrain Options");
    };
    options
}

#[test]
fn auto_constrain_options_preview_cancel_apply_and_undo() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1280,"height":720}));
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,20],[110,22]],"infer":false})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let command = crate::sketch_modify_ui::auto_constrain::COMMAND;
    let (tools, _) = crate::workspace::layout("SKETCH", "CONSTRAIN", &solidcraft_engine_app::command_specs()).unwrap();
    for id in ["sketch.auto_constrain", "sketch.auto_constrain_from_datum", command] {
        assert!(tools.iter().any(|c| c.id == id), "{id}");
    }
    h.step(&json!({"start":command})).unwrap();
    h.frames_after_preview(5);
    card(&h);
    let params = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(params[0].1, json!({"tolerance":0.01,"angle_tolerance":1.0,"dimensions":true}));
    let preview = h.app.preview.auto_constrain.as_ref().unwrap();
    assert!(preview.added.iter().any(|(_, k, _)| k.is_dimension()));
    h.step(&json!({"click":{"handle":"dialog:ui.auto_constrain.dimensions"}})).unwrap();
    assert!(!auto_options(&mut h).dimensions);
    auto_options(&mut h).angle = "0.5 deg".into();
    h.frames_after_preview(5);
    let preview = h.app.preview.auto_constrain.as_ref().unwrap();
    assert!(preview.added.is_empty() && preview.moved.is_empty());
    assert_eq!(preview.dof, 4);
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0));

    auto_options(&mut h).angle = "2 deg".into();
    h.frames_after_preview(5);
    let preview = h.app.preview.auto_constrain.as_ref().unwrap();
    assert_eq!(preview.dof, 3);
    assert_eq!(preview.added.len(), 1);
    assert_eq!(preview.added[0].1.name(), "Horizontal");
    assert_eq!(preview.added[0].2, "l1");
    assert_eq!(preview.moved, "l1, l1.start, l1.end");
    let shown = h.app.preview.sketches.iter().find(|p| p.sketch.feature == sketch).unwrap();
    assert_eq!(shown.curves.len(), 1);
    let points = shown.sketch.sketch.points.clone();
    for point in points.iter().skip(1) {
        assert!((point.pos.y - 21.0).abs() < 1e-5);
    }
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.run("sketch.inspect", json!({})).unwrap()["dof"], 4);

    h.call("ui.resize", json!({"width":800,"height":540}));
    h.step(&json!({"start":command})).unwrap();
    auto_options(&mut h).angle = "2 deg".into();
    auto_options(&mut h).dimensions = false;
    h.frames_after_preview(5);
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(1.0));
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.run("sketch.inspect", json!({})).unwrap()["dof"], 3);
    let state = h.app.session.world_state().unwrap();
    assert_eq!(state.sketch(sketch).unwrap().sketch.points, points);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.run("sketch.inspect", json!({})).unwrap()["dof"], 4);
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn auto_constrain_options_counts_the_freedom_of_a_free_3d_line() {
    let mut h = Harness::new();
    h.app.run("sketch.create3d", json!({})).unwrap();
    h.app.run("sketch.line3d", json!({"points":[[17,32,45],[21,37,52]]})).unwrap();
    let solved = h.app.run("sketch.solve", json!({})).unwrap();
    assert_eq!(solved["planar_dof"], 0);
    assert_eq!(solved["dof"], 6);

    h.step(&json!({"start":"sketch.auto_constrain_options"})).unwrap();
    h.frames_after_preview(5);
    let preview = h.app.preview.auto_constrain.as_ref().unwrap();
    assert!(preview.added.is_empty());
    assert_eq!(preview.dof, 6);
}

#[test]
fn auto_constrain_tolerance_uses_design_units_and_rejects_stale_previews() {
    let mut h = Harness::new();
    h.app.run("document.units", json!({"units":"cm"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,20],[110,22]],"infer":false})).unwrap();
    h.step(&json!({"start":"sketch.auto_constrain_options"})).unwrap();
    h.frames_after_preview(5);
    assert_eq!(auto_options(&mut h).distance, "0.001 cm");
    let mut options = auto_options(&mut h).clone();
    assert!(options.ready(&h.app));
    options.distance = "0.02".into();
    assert!(!options.ready(&h.app), "a previous answer cannot enable Apply");
    for distance in ["0.02", "0.2 mm", "0.0002 m"] {
        auto_options(&mut h).distance = distance.into();
        let cmds = preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!((cmds[0].1["tolerance"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    }
    for (distance, angle) in [("", "1"), ("0 mm", "1"), ("0.1 mm", "-1 deg"), ("2 deg", "1"), ("0.1 mm", "2 mm")] {
        auto_options(&mut h).distance = distance.into();
        auto_options(&mut h).angle = angle.into();
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    }
    h.step(&json!({"key":"Escape"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
}
