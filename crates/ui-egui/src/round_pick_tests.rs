//! A round edge or face picked in 3D stands for its circle: an axis input (Revolve, Circular
//! Pattern, Plane at Angle, Move's Rotate) takes a circular edge or a cylinder wall as its axis,
//! kept as a reference so the feature follows it; a point input takes a circle's centre; and
//! hovering one draws the axis or centre as construction geometry.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{AxisRef, FeatureKind, PatternKind, PlaneRef};
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::Kind;
use crate::scenario::Harness;
use crate::viewport::Hit;

/// A Ø10 × 10 shaft at x = `cx` (40 mm) and a 2 × 6 profile on XZ beside it.
fn shaft() -> Harness {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "cx", "expression": "40 mm"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": ["cx", 0, 0], "radius": 5, "height": 10, "body_name": "Shaft"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XZ", "name": "Profile"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [46, -2], "p1": [48, -8]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(2);
    h
}

/// The shaft's wall, top rim and top cap, as picks. The rim is picked at the middle of its
/// polyline: its first point is the vertex where the wall's seam meets it, as near the seam as
/// the rim.
fn picks(h: &Harness) -> (Sel, Sel, Sel) {
    use solidcraft_engine::kernel::{FaceSurface, face_surface};
    let st = h.app.session.world_state().unwrap();
    let b = st.body("Shaft").unwrap();
    let face = |want: fn(&FaceSurface) -> bool, point: Vec3| {
        let index = (0..b.body.face_count()).find(|i| face_surface(&b.body, *i).is_some_and(|f| want(&f))).unwrap();
        Sel::Face { body: "Shaft".into(), index, point }
    };
    let wall = face(|f| matches!(f, FaceSurface::Cylinder { .. }), Vec3::new(45.0, 0.0, 5.0));
    let cap = face(|f| matches!(f, FaceSurface::Plane { normal, .. } if normal.z > 0.5), Vec3::new(40.0, 0.0, 10.0));
    let rim = b
        .mesh()
        .edges
        .iter()
        .enumerate()
        .find_map(|(index, e)| {
            let c = solidcraft_engine::kernel::edge_circle(&b.body, index)?;
            (c.center.z > 9.0).then(|| Sel::Edge { body: "Shaft".into(), index, point: crate::viewport::polyline_mid(e) })
        })
        .unwrap();
    (wall, rim, cap)
}

fn hit(sel: &Sel) -> Hit {
    match sel {
        Sel::Face { body, index, point } => Hit::Face { body: body.clone(), index: *index, point: *point },
        Sel::Edge { body, index, point } => Hit::Edge { body: body.clone(), index: *index, mid: *point, point: *point },
        _ => panic!("not a model pick"),
    }
}

fn along_z_through(axis: (Vec3, Vec3), x: f64) -> bool {
    let (o, d) = axis;
    d.cross(Vec3::Z).len() < 1e-9 && (o.x - x).abs() < 1e-6 && o.y.abs() < 1e-6
}

/// The command the open dialog runs, with `sel` in input `input`.
fn command_with(h: &mut Harness, cmd: &str, input: usize, sel: &Sel, setup: impl Fn(&mut crate::dialogs::Dialog)) -> Value {
    h.app.start(cmd);
    let mut d = h.app.dialog.clone().unwrap();
    setup(&mut d);
    d.active = input;
    d.inputs[input].items = vec![sel.clone()];
    let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    h.app.dialog = None;
    cmds.into_iter().find(|(c, _)| c == cmd).map(|(_, p)| p).unwrap()
}

fn profile(h: &Harness) -> Sel {
    Sel::Profile { sketch: h.app.session.doc.find_feature("Profile").unwrap().id, index: 0 }
}

#[test]
fn a_circular_edge_or_cylinder_wall_is_an_axis_and_a_flat_face_is_not() {
    let h = shaft();
    let (wall, rim, cap) = picks(&h);
    for sel in [&wall, &rim] {
        let axis = crate::dialogs::axis_of(&h.app, sel).unwrap();
        assert!(along_z_through(axis, 40.0), "{sel:?}: {axis:?}");
        assert!(axis.1.z > 0.0, "oriented the way the command finds it");
    }
    assert!(crate::dialogs::axis_of(&h.app, &cap).is_none());
}

#[test]
fn axis_inputs_take_only_edges_and_faces_that_have_an_axis() {
    let mut h = shaft();
    let (wall, rim, cap) = picks(&h);
    for cmd in ["solid.revolve", "solid.pattern.circular", "construct.plane.at_angle", "surface.revolve"] {
        h.app.start(cmd);
        let mut d = h.app.dialog.clone().unwrap();
        d.active = 1;
        assert_eq!(d.inputs[1].accept, crate::selection::AXIS_PICKS, "{cmd}");
        assert_eq!(d.candidate(&h.app.session, &hit(&wall)), Some(wall.clone()), "{cmd} takes the wall");
        assert_eq!(d.candidate(&h.app.session, &hit(&rim)), Some(rim.clone()), "{cmd} takes the rim");
        assert_eq!(d.candidate(&h.app.session, &hit(&cap)), None, "{cmd} refuses the flat cap");
        h.app.dialog = None;
    }
    // Move's Rotate too.
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.kind = crate::dialogs_move::kind(crate::dialogs_move::ROTATE, &h.app.session.doc);
    d.inputs = crate::dialogs_move::inputs(crate::dialogs_move::ROTATE);
    d.active = 1;
    assert_eq!(d.candidate(&h.app.session, &hit(&wall)), Some(wall));
    assert_eq!(d.candidate(&h.app.session, &hit(&cap)), None);
}

/// Beside the shaft, an elliptic post: a straight edge of a block and the post's rim, as picks.
fn straight_and_ellipse(h: &mut Harness) -> (Sel, Sel) {
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 40, 0], "body_name": "Block"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Oval"})).unwrap();
    h.app.run("sketch.ellipse", json!({"center": [0, 80], "major": [10, 80], "minor_radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch": "Oval", "distance": 10, "operation": "new", "body_name": "Post"})).unwrap();
    h.frames(2);
    let st = h.app.session.world_state().unwrap();
    let edge = |body: &str, want: &dyn Fn(&[Vec3]) -> bool| {
        let edges = &st.body(body).unwrap().mesh().edges;
        let index = edges.iter().position(|e| want(e)).unwrap();
        Sel::Edge { body: body.into(), index, point: crate::viewport::polyline_mid(&edges[index]) }
    };
    (edge("Block", &|_| true), edge("Post", &|e| e.len() > 2 && e.iter().all(|p| p.z > 9.0)))
}

/// #39315: these two fields lit up and held a pick that their command then refused.
#[test]
fn axis_through_edge_and_cylinder_take_only_what_their_command_builds_from() {
    let mut h = shaft();
    let (straight, ellipse) = straight_and_ellipse(&mut h);
    let (wall, rim, cap) = picks(&h);
    let cases = [
        ("construct.axis.edge", vec![&straight], vec![&rim, &ellipse]),
        ("construct.axis.through_cylinder", vec![&wall, &rim, &straight], vec![&cap, &ellipse]),
    ];
    for (cmd, takes, refuses) in cases {
        for sel in takes {
            h.app.session.selection.clear();
            h.app.start(cmd);
            let d = h.app.dialog.take().unwrap();
            assert_eq!(d.candidate(&h.app.session, &hit(sel)), Some(sel.clone()), "{cmd} takes {sel:?}");
            // Selected first, it fills the field, and the command builds the axis from it.
            h.app.session.selection = vec![sel.clone()];
            h.app.start(cmd);
            let d = h.app.dialog.take().unwrap();
            assert_eq!(d.inputs[0].items, vec![sel.clone()], "{cmd} starts with {sel:?}");
            for (id, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
                h.app.run(&id, params).unwrap();
            }
        }
        for sel in refuses {
            h.app.session.selection.clear();
            h.app.start(cmd);
            let mut d = h.app.dialog.take().unwrap();
            assert_eq!(d.candidate(&h.app.session, &hit(sel)), None, "{cmd} does not take {sel:?}");
            // The command refuses it, so the field loses nothing.
            d.inputs[0].items = vec![sel.clone()];
            for (id, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
                assert!(h.app.run(&id, params).is_err(), "{cmd} refuses {sel:?}");
            }
            h.app.session.selection = vec![sel.clone()];
            h.app.start(cmd);
            let d = h.app.dialog.take().unwrap();
            assert!(d.inputs[0].items.is_empty(), "{cmd} starts without {sel:?}");
        }
    }
}

#[test]
fn revolve_keeps_a_round_pick_as_a_reference_and_reopens_it() {
    let mut h = shaft();
    let (_, rim, _) = picks(&h);
    let p = profile(&h);
    let mut params = command_with(&mut h, "solid.revolve", 1, &rim, |d| d.inputs[0].items = vec![p.clone()]);
    assert!(params["axis"].get("edge").is_some(), "{params}");
    params["name"] = json!("Turn");
    h.app.run("solid.revolve", params).unwrap();
    let revolve_axis = |h: &Harness| match &h.app.session.doc.find_feature("Turn").unwrap().kind {
        FeatureKind::Revolve { axis, .. } => axis.clone(),
        _ => panic!("revolve"),
    };
    assert!(matches!(revolve_axis(&h), AxisRef::Model { .. }));
    // The cylinder moves; editing the revolve shows the rim where it is now and keeps the reference.
    h.app.run("parameters.change", json!({"name": "cx", "expression": "41 mm"})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Turn"}})).unwrap();
    h.frames(4);
    let d = h.app.dialog.as_ref().unwrap();
    let picked = d.inputs[1].items.first().cloned().unwrap();
    assert!(along_z_through(crate::dialogs::axis_of(&h.app, &picked).unwrap(), 41.0), "{picked:?}");
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(matches!(revolve_axis(&h), AxisRef::Model { .. }));
}

#[test]
fn circular_pattern_and_angle_plane_keep_a_cylinder_wall() {
    let mut h = shaft();
    let (wall, ..) = picks(&h);
    let params = command_with(&mut h, "solid.pattern.circular", 1, &wall, |d| d.inputs[0].items = vec![Sel::Body { name: "Shaft".into() }]);
    assert_eq!((params["axis"]["type"].as_str(), params["axis"]["name"].is_string()), (Some("face"), true), "the clicked wall by name: {params}");
    h.app.run("solid.pattern.circular", params).unwrap();
    assert!(
        h.app
            .session
            .doc
            .features
            .iter()
            .any(|f| matches!(f.kind, FeatureKind::Pattern { pattern: PatternKind::Circular { axis_ref: Some(_), .. }, .. }))
    );
    let params =
        command_with(&mut h, "construct.plane.at_angle", 1, &wall, |d| d.inputs[0].items = vec![Sel::Plane { name: "XZ".into(), feature: None }]);
    assert_eq!((params["axis"]["type"].as_str(), params["axis"]["name"].is_string()), (Some("face"), true), "the clicked wall by name: {params}");
    h.app.run("construct.plane.at_angle", params).unwrap();
    assert!(
        h.app
            .session
            .doc
            .features
            .iter()
            .any(|f| matches!(&f.kind, FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { line: Some(_), .. } }))
    );
}

#[test]
fn move_rotates_about_a_cylinder_wall_and_moves_from_a_circle_centre() {
    use crate::dialogs_move::{POINT_TO_POINT, ROTATE, inputs, kind, params};
    let mut h = shaft();
    h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [60, 0, 0], "body_name": "Lug"})).unwrap();
    let (wall, rim, _) = picks(&h);
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.kind = kind(ROTATE, &h.app.session.doc);
    d.inputs = inputs(ROTATE);
    d.inputs[0].items = vec![Sel::Body { name: "Lug".into() }];
    d.inputs[1].items = vec![wall.clone()];
    let p = params(&h.app, &d).unwrap();
    let a: Vec<f64> = serde_json::from_value(p["axis"].clone()).unwrap();
    assert!((a[2].abs() - 1.0).abs() < 1e-9, "about the shaft's axis: {a:?}");
    // The chips say what the round picks stand for.
    let label = |d: &crate::dialogs::Dialog, i: usize, sel: &Sel| {
        crate::dialogs::selection_label(&h.app.session, crate::prefs::OriginPlaneNames::Xyz, d, &d.inputs[i], sel)
    };
    let wall_label = label(&d, 1, &wall);
    assert!(wall_label.starts_with("Shaft · face ") && wall_label.ends_with(" axis"), "{wall_label}");
    assert!(label(&d, 1, &rim).ends_with("· circle axis"), "{}", label(&d, 1, &rim));
    // Point to Point from the rim: from its centre.
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.inputs[0].items = vec![Sel::Body { name: "Lug".into() }];
    assert!(label(&d, 1, &rim).ends_with("· circle centre"), "{}", label(&d, 1, &rim));
    d.inputs[1].items = vec![rim];
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    let p = params(&h.app, &d).unwrap();
    assert_eq!(p["translate"], json!(["-40 mm", "0 mm", "-10 mm"]), "the rim's centre onto the origin");
}

#[test]
fn move_takes_the_centre_of_a_circle_in_a_placed_component_where_it_is_shown() {
    use crate::dialogs_move::{POINT_TO_POINT, inputs, kind, params};
    let mut h = shaft();
    h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [60, 0, 0], "body_name": "Lug"})).unwrap();
    h.app.run("component.from_bodies", json!({"bodies": ["Shaft"]})).unwrap();
    let occ = h.app.session.doc.occurrences[0].id;
    // A design's first part is grounded when it is made.
    h.app.run("occurrence.ground", json!({"occurrence": occ, "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occ, "translate": [0, 30, 0]})).unwrap();
    h.frames(2);
    // The rim as picked in the viewport: on the shaft where the occurrence puts it.
    let (_, rim, _) = picks(&h);
    let Sel::Edge { point, .. } = &rim else { panic!("{rim:?}") };
    assert!((point.y - 30.0).abs() < 5.0 + 1e-6, "picked in the world: {point:?}");
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.inputs[0].items = vec![Sel::Body { name: "Lug".into() }];
    d.inputs[1].items = vec![rim];
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    let p = params(&h.app, &d).unwrap();
    assert_eq!(p["translate"], json!(["-40 mm", "-30 mm", "-10 mm"]), "the centre where the component shows it");
}

#[test]
fn point_inputs_take_a_circles_centre() {
    let mut h = shaft();
    let (_, rim, _) = picks(&h);
    // A construction point keeps the edge, and lands on its centre.
    h.app.start("construct.point.vertex");
    let d = h.app.dialog.clone().unwrap();
    let got = d.candidate(&h.app.session, &hit(&rim)).unwrap();
    assert!(matches!(got, Sel::Edge { .. }), "{got:?}");
    let mut d = d;
    d.inputs[0].items = vec![got];
    let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    h.app.dialog = None;
    for (c, p) in cmds {
        h.app.run(&c, p).unwrap();
    }
    let points = solidcraft_engine::view::construction_points(&h.app.session);
    assert!(points.iter().any(|p| p.2.dist(Vec3::new(40.0, 0.0, 10.0)) < 1e-6), "{points:?}");
    // Revolve's To Object takes the centre as a point.
    h.app.start("solid.revolve");
    let mut d = h.app.dialog.clone().unwrap();
    d.inputs.push(crate::selection::SelInput::new("To Object", crate::selection::FACES | crate::selection::VERTICES, false));
    d.active = d.inputs.len() - 1;
    let got = d.candidate(&h.app.session, &hit(&rim));
    let Some(Sel::Vertex { body, point }) = &got else { panic!("{got:?}") };
    assert_eq!(body, "Shaft");
    assert!(point.dist(Vec3::new(40.0, 0.0, 10.0)) < 1e-6, "{point:?}");
    h.app.dialog = None;
    // A hole placed from the top rim goes at its centre, on the cap under the cursor.
    let (_, _, cap) = picks(&h);
    h.app.start("solid.hole");
    let d = h.app.dialog.clone().unwrap();
    let hits = [hit(&rim), hit(&cap)];
    let snap = d.face_snap(&h.app.session, &hits, true);
    let Some(Sel::Face { point, .. }) = d.candidate_on(&h.app.session, &hit(&rim), snap.as_ref()) else { panic!("no place") };
    assert!(point.dist(Vec3::new(40.0, 0.0, 10.0)) < 1e-6, "{point:?}");
}

#[test]
fn hovering_a_round_pick_draws_its_axis_or_centre() {
    let mut h = shaft();
    let (wall, rim, cap) = picks(&h);
    h.app.start("solid.revolve");
    if let Some(d) = h.app.dialog.as_mut() {
        d.active = 1;
    }
    for (sel, lines) in [(&wall, 1), (&rim, 1), (&cap, 0)] {
        h.app.viewport.hover = Some(hit(sel));
        let (axes, centres) = crate::viewport::round_pick_feedback(&h.app);
        assert_eq!(axes.len(), lines, "{sel:?}");
        assert!(centres.is_empty());
        for (a, b) in axes {
            assert!(along_z_through((a, (b - a).normalized().unwrap()), 40.0), "{a:?} {b:?}");
        }
    }
    // With the axis picked, it stays drawn.
    h.app.viewport.hover = None;
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[1].items = vec![rim.clone()];
    }
    assert_eq!(crate::viewport::round_pick_feedback(&h.app).0.len(), 1);
    // In a point input a circle shows its centre.
    h.app.dialog = None;
    h.app.start("construct.point.vertex");
    h.app.viewport.hover = Some(hit(&rim));
    let (axes, centres) = crate::viewport::round_pick_feedback(&h.app);
    assert!(axes.is_empty());
    assert_eq!(centres.len(), 1);
    assert!(centres[0].dist(Vec3::new(40.0, 0.0, 10.0)) < 1e-6);
    assert!(!matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Revolve { .. })));
}

/// A field for one point of the model (`SelInput::point`), in the window it belongs to.
fn point_field(h: &mut Harness, cmd: &str, label: &str) -> usize {
    h.app.start(cmd);
    let d = h.app.dialog.as_mut().unwrap();
    if let Kind::AnglePlane { direction_only, through_axis, .. } = &mut d.kind {
        (*direction_only, *through_axis) = (true, false);
        crate::dialogs::show_angle_pivot(d, true);
    }
    d.active = d.inputs.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("{cmd} has no {label}"));
    d.active
}

/// The pick `hit` gives the active field, after the pointer went over `over`, which wakes the
/// snap points of that edge as it does in the view: there only what the field takes is the hover,
/// and a point of the edge that didn't wake is not there to be picked.
fn point_pick(h: &mut Harness, over: Option<&Sel>, hit: &Hit) -> Option<Sel> {
    let takes = |h: &Harness, hit: &Hit| h.app.dialog.as_ref().unwrap().candidate(&h.app.session, hit);
    if let Some(edge) = over {
        let edge = self::hit(edge);
        h.app.viewport.woken = Default::default();
        h.app.viewport.hover = takes(h, &edge).map(|_| edge.clone());
        crate::snap_wake::update(&mut h.app, &[edge], false, None);
        if let Hit::Vertex { point, .. } = hit
            && !h.app.viewport.woken.points.iter().any(|p| p.at.dist(*point) < 1e-6)
        {
            return None;
        }
    }
    takes(h, hit)
}

/// #39319: a vertex, a sketch point, a construction point, the centre of a circle, the middle of
/// an edge and the origin are each offered to every field for one point of the model. A plane
/// keeps what was picked and goes through it. Cell Grid and Living Hinge keep the place alone, so
/// they take only what they took before: neither the middle of an edge, and Living Hinge no
/// sketch point and no construction point.
#[test]
fn every_point_field_takes_every_kind_of_model_point() {
    let mut h = shaft();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [60, 0, 0], "body_name": "Block"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Marks"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point": [12, 7], "id": "mark"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let pin = h.app.run("construct.point.vertex", json!({"point": {"vertex": [80, 10, 6]}, "name": "Pin"})).unwrap()["feature"].as_u64().unwrap();
    h.frames(2);
    let (_, rim, _) = picks(&h);
    let edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(65.0, 0.0, 6.0)).unwrap();
    let corner = Vec3::new(60.0, 10.0, 6.0);
    let middle = Vec3::new(70.0, 0.0, 6.0);
    // What it is, the edge the pointer comes over, the hit, where it is, and the reference kept.
    let kinds: [(&str, Option<&Sel>, Hit, Vec3, Value); 6] = [
        ("vertex", None, Hit::Vertex { body: "Block".into(), point: corner }, corner, json!({"vertex": [60.0, 10.0, 6.0]})),
        (
            "sketch point",
            None,
            Hit::SketchPoint { sketch, id: "mark".into(), at: cad_values::Vec2::new(12.0, 7.0) },
            Vec3::new(12.0, 7.0, 0.0),
            json!({"sketch": sketch, "point": "mark"}),
        ),
        ("construction point", None, Hit::ConstructionPoint { name: "Pin".into(), feature: Some(pin) }, Vec3::new(80.0, 10.0, 6.0), Value::Null),
        ("circle centre", Some(&rim), hit(&rim), Vec3::new(40.0, 0.0, 10.0), json!("centre")),
        ("edge middle", Some(&edge), Hit::Vertex { body: "Block".into(), point: middle }, middle, json!("middle")),
        ("origin", None, Hit::Vertex { body: String::new(), point: Vec3::ZERO }, Vec3::ZERO, json!({"type": "origin"})),
    ];
    let keeps = |reference: &Value, want: &Value| match want {
        Value::Null => reference["construct_point"].to_string().contains(&pin.to_string()) || reference["construct_point"] == "Pin",
        Value::String(kind) => reference["type"] == "snap" && reference["kind"] == json!(kind),
        whole => reference == whole,
    };
    // Offset Plane keeps the round edge that was picked, which stands for its centre (#40242).
    let Sel::Edge { point: on_rim, .. } = &rim else { panic!("{rim:?}") };
    let rim_kept = json!({"edge": [on_rim.x, on_rim.y, on_rim.z]});
    for (cmd, label, key) in [("construct.plane.offset", "Through point", "through"), ("construct.plane.at_angle", "Pivot", "pivot")] {
        for (kind, over, hit, at, want) in &kinds {
            let want = if (key, *kind) == ("through", "circle centre") { &rim_kept } else { want };
            let input = point_field(&mut h, cmd, label);
            let sel = point_pick(&mut h, *over, hit).unwrap_or_else(|| panic!("{cmd}, {label}: no {kind}"));
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![Sel::Plane { name: "XZ".into(), feature: None }];
            if key == "pivot" {
                d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
            }
            d.active = input;
            d.pick(&h.app.session, sel);
            let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            h.app.dialog = None;
            let (command, params) = commands.into_iter().next().unwrap();
            assert!(keeps(&params[key], want), "{cmd}, {label}, {kind}: {}", params[key]);
            let id = h.app.run(&command, params).unwrap()["feature"].as_u64().unwrap();
            let plane = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.0 == id).unwrap().2;
            // The Pivot is taken straight onto the base plane, XZ.
            let on = if key == "pivot" { Vec3::new(at.x, 0.0, at.z) } else { *at };
            assert!((on - plane.origin).dot(plane.normal()).abs() < 1e-6, "{cmd}, {label}, {kind}: {plane:?} misses {on:?}");
        }
    }
    for (cmd, refused) in
        [("solid.cell_grid", &["edge middle"][..]), ("solid.living_hinge", &["sketch point", "construction point", "edge middle"][..])]
    {
        for (kind, over, hit, at, _) in &kinds {
            point_field(&mut h, cmd, "Anchor");
            let sel = point_pick(&mut h, *over, hit);
            assert_eq!(sel.is_none(), refused.contains(kind), "{cmd}, Anchor, {kind}: {sel:?}");
            if let Some(sel) = sel {
                let place = crate::dialogs_cell_grid::anchor_point(&h.app, &sel).unwrap();
                assert!(place.dist(*at) < 1e-6, "{cmd}, Anchor, {kind}: {place:?}");
            }
            h.app.dialog = None;
        }
    }
}

/// #39319: the field that places a primitive takes these points too, a round edge as its centre.
/// The commands keep the place alone, as X, Y and Z, so the primitive follows nothing it was put
/// on, and a field is not offered a point it did not take before: that waits for a command that
/// keeps the point picked.
#[test]
fn primitives_go_to_the_points_their_fields_take() {
    let mut h = shaft();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [60, 0, 0], "body_name": "Block"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Marks"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point": [12, 7], "id": "mark"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let pin = h.app.run("construct.point.vertex", json!({"point": {"vertex": [80, 10, 6]}, "name": "Pin"})).unwrap()["feature"].as_u64().unwrap();
    h.frames(2);
    let (_, rim, _) = picks(&h);
    let edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(65.0, 0.0, 6.0)).unwrap();
    let corner = Vec3::new(60.0, 10.0, 6.0);
    let middle = Vec3::new(70.0, 0.0, 6.0);
    // What it is, the edge the pointer comes over, the hit, and where it is.
    let kinds: [(&str, Option<&Sel>, Hit, Vec3); 6] = [
        ("vertex", None, Hit::Vertex { body: "Block".into(), point: corner }, corner),
        ("sketch point", None, Hit::SketchPoint { sketch, id: "mark".into(), at: cad_values::Vec2::new(12.0, 7.0) }, Vec3::new(12.0, 7.0, 0.0)),
        ("construction point", None, Hit::ConstructionPoint { name: "Pin".into(), feature: Some(pin) }, Vec3::new(80.0, 10.0, 6.0)),
        ("circle centre", Some(&rim), hit(&rim), Vec3::new(40.0, 0.0, 10.0)),
        ("edge middle", Some(&edge), Hit::Vertex { body: "Block".into(), point: middle }, middle),
        ("origin", None, Hit::Vertex { body: String::new(), point: Vec3::ZERO }, Vec3::ZERO),
    ];
    // What each field leaves out. These lists only get shorter.
    let point = &["construction point"][..];
    // The Cylinder and Cone stand on a face, or on a point of a body.
    let stands = &["sketch point", "construction point", "edge middle", "origin"][..];
    for (cmd, label, left_out) in [
        ("solid.box", "Point", point),
        ("solid.sphere", "Point", point),
        ("solid.torus", "Point", point),
        ("solid.wedge", "Point", point),
        ("solid.cylinder", "Face", stands),
        ("solid.cone", "Face", stands),
    ] {
        for (kind, over, hit, at) in &kinds {
            point_field(&mut h, cmd, label);
            let sel = point_pick(&mut h, *over, hit);
            assert_eq!(sel.is_none(), left_out.contains(kind), "{cmd}, {label}, {kind}: {sel:?}");
            if let Some(sel) = sel {
                let place = crate::primitive_placement::world_point(&h.app.session, &sel).unwrap();
                assert!(place.dist(*at) < 1e-6, "{cmd}, {label}, {kind}: {place:?}, not {at:?}");
            }
            h.app.dialog = None;
        }
    }
}

/// #39319: a field for one point leaves a sketch point on another copy of its part, by a hover, a
/// click and a selection made before the command: it has no reference to that copy, so OK failed.
/// The point where the part is edited stays a pick, and so does the middle of an edge.
#[test]
fn a_point_field_leaves_a_sketch_point_on_another_copy() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "B", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let plane = json!({"origin": [0.0, 0.0, 10.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]});
    h.app.run("sketch.create", json!({"plane": plane, "name": "S"})).unwrap();
    h.app.run("sketch.point", json!({"point": [5.0, 5.0], "id": "q"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let first = h.app.session.doc.occurrences[0].id;
    let copy = h.app.run("occurrence.copy", json!({"occurrence": first, "translate": [0, 40, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    h.frames(2);
    let own = Hit::SketchPoint { sketch, id: "q".into(), at: cad_values::Vec2::new(5.0, 5.0) };
    let other = Hit::PlacedSketchPoint { sketch, id: "q".into(), path: vec![copy], at: Vec3::new(5.0, 45.0, 10.0) };
    let placed = Sel::PlacedSketchPoint { sketch, id: "q".into(), path: vec![copy] };
    let edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(2.0, 0.0, 10.0)).unwrap();
    let Sel::Edge { body, point, .. } = &edge else { panic!("{edge:?}") };
    let middle = Hit::Vertex { body: body.clone(), point: Vec3::new(5.0, point.y, 10.0) };
    for (cmd, label) in [("construct.plane.offset", "Through point"), ("construct.plane.at_angle", "Pivot"), ("solid.cell_grid", "Anchor")] {
        let input = point_field(&mut h, cmd, label);
        assert_eq!(point_pick(&mut h, None, &other), None, "{cmd}, {label}: the point on the copy");
        assert_eq!(point_pick(&mut h, None, &own), Some(Sel::SketchPoint { id: format!("{sketch}:q") }), "{cmd}, {label}: the part's own point");
        // Cell Grid keeps the place alone, so it is not offered the middle of an edge.
        if cmd != "solid.cell_grid" {
            assert!(point_pick(&mut h, Some(&edge), &middle).is_some(), "{cmd}, {label}: the middle of an edge");
        }
        let mut d = h.app.dialog.take().unwrap();
        d.pick(&h.app.session, placed.clone());
        assert!(d.inputs[input].items.is_empty(), "{cmd}, {label}: {:?}", d.inputs[input].items);
        // Selected before the command starts, it goes into none of its fields.
        h.app.session.selection = vec![placed.clone()];
        point_field(&mut h, cmd, label);
        let d = h.app.dialog.take().unwrap();
        assert!(!d.inputs.iter().any(|i| i.items.contains(&placed)), "{cmd}: {:?}", d.inputs);
        h.app.session.selection.clear();
    }
}

/// A Pivot picked in the middle of an edge is still sent as that middle after the pointer has woken
/// more points than the dialog remembers. As a bare vertex it would be the nearest corner.
#[test]
fn a_picked_middle_outlasts_the_points_woken_after_it() {
    use solidcraft_engine::snap::{SnapKind, SnapPoint, snap_points};
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"})).unwrap();
    h.frames(2);
    let edge = |h: &Harness, at: Vec3| crate::dialogs::edge_sel(&h.app.session, at).unwrap();
    let pivot = point_field(&mut h, "construct.plane.at_angle", "Pivot");
    let front = edge(&h, Vec3::new(10.0, 0.0, 20.0));
    let woken = snap_points(&h.app.session, &front);
    let middle = woken.iter().find(|p| p.kind == SnapKind::Middle).unwrap().at;
    assert!(middle.dist(Vec3::new(20.0, 0.0, 20.0)) < 1e-9, "{middle:?}");
    h.app.viewport.snapped = woken.into_iter().map(|p| (front.clone(), p)).collect();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    d.inputs[pivot].items = vec![Sel::Vertex { body: "Box".into(), point: middle }];
    let sent = |h: &Harness| crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["pivot"].clone();
    let picked = sent(&h);
    assert_eq!((&picked["type"], &picked["kind"]), (&json!("snap"), &json!("middle")), "{picked}");
    // Many other points woken since, then one more edge under the pointer.
    let others =
        (0..300).map(|i| (front.clone(), SnapPoint { at: Vec3::new(1000.0 + f64::from(i), 0.0, 0.0), kind: SnapKind::End, body: "Box".into() }));
    h.app.viewport.snapped.extend(others);
    let hover = |h: &mut Harness, at: Vec3| {
        let Sel::Edge { body, index, point } = edge(h, at) else { panic!("an edge") };
        h.app.viewport.hover = Some(Hit::Edge { body, index, mid: point, point });
        crate::snap_wake::update(&mut h.app, &[], false, None);
    };
    hover(&mut h, Vec3::new(10.0, 30.0, 0.0));
    assert_eq!(h.app.viewport.snapped.len(), 257, "the pick and 256 others: the oldest are forgotten");
    assert_eq!(sent(&h), picked);
    // A field holding more picks than that still remembers the middle woken next.
    let picks = h.app.viewport.snapped.iter().map(|(_, p)| Sel::Vertex { body: "Box".into(), point: p.at }).collect();
    h.app.dialog.as_mut().unwrap().inputs[pivot].items = picks;
    hover(&mut h, Vec3::new(10.0, 30.0, 20.0));
    let next = h.app.viewport.woken.points.iter().find(|p| p.kind == SnapKind::Middle).unwrap().at;
    assert!(next.dist(Vec3::new(20.0, 30.0, 20.0)) < 1e-9, "{next:?}");
    assert!(crate::snap_wake::snapped(&h.app, next).is_some() && crate::snap_wake::snapped(&h.app, middle).is_some());
}

/// #39319: a Pivot picked in the middle of an edge stays the middle. The plane follows it, an
/// edit keeps the saved point until another is picked, and it goes with "Use axis direction only".
#[test]
fn plane_at_angle_keeps_its_pivot_in_the_middle_of_an_edge() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "l", "expression": "40 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "l", "width": 30, "height": 20, "body_name": "Box"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
    h.frames(40);
    let pivot = point_field(&mut h, "construct.plane.at_angle", "Pivot");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    // The pointer over the top front edge wakes its middle; the click there takes it.
    h.step(&json!({"move": {"world": [10, 0, 20]}})).unwrap();
    h.step(&json!({"click": {"world": [20, 0, 20]}})).unwrap();
    let picked = &h.app.dialog.as_ref().unwrap().inputs[pivot].items;
    assert!(
        matches!(picked.as_slice(), [Sel::Vertex { body, point }] if body == "Box" && point.dist(Vec3::new(20.0, 0.0, 20.0)) < 1e-6),
        "{picked:?}"
    );
    let (command, params) = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().into_iter().next().unwrap();
    h.app.dialog = None;
    let id = h.app.run(&command, params).unwrap()["feature"].as_u64().unwrap();
    let misses = |h: &Harness, p: Vec3| {
        let plane = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.0 == id).unwrap().2;
        (p - plane.origin).dot(plane.normal()).abs()
    };
    assert!(misses(&h, Vec3::new(20.0, 0.0, 0.0)) < 1e-6);
    // The box gets longer, and the middle of its edge moves.
    h.app.run("parameters.change", json!({"name": "l", "expression": "80 mm"})).unwrap();
    assert!(misses(&h, Vec3::new(40.0, 0.0, 0.0)) < 1e-6, "the plane follows the middle");
    // Edit Feature, with nothing woken: OK sends the saved point back.
    h.app.viewport.snapped.clear();
    let sent = |h: &Harness, d: &crate::dialogs::Dialog| crate::dialogs::apply_commands(&h.app, d).unwrap()[0].1["params"].clone();
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let kept = sent(&h, &d);
    assert_eq!((&kept["pivot"]["type"], &kept["pivot"]["kind"]), (&json!("snap"), &json!("middle")), "{kept}");
    h.app.run("timeline.redefine", json!({"feature": id, "command": "construct.plane.at_angle", "params": kept})).unwrap();
    assert!(misses(&h, Vec3::new(40.0, 0.0, 0.0)) < 1e-6, "an unchanged edit keeps the pivot");
    // Without the row, the saved point is not sent; with another point, that one is.
    let mut without = d.clone();
    if let Kind::AnglePlane { direction_only, .. } = &mut without.kind {
        *direction_only = false;
    }
    crate::dialogs::show_angle_pivot(&mut without, false);
    assert!(sent(&h, &without).get("pivot").is_none_or(Value::is_null));
    d.active = d.inputs.iter().position(|i| i.label == "Pivot").unwrap();
    d.pick(&h.app.session, Sel::Vertex { body: String::new(), point: Vec3::ZERO });
    assert_eq!(sent(&h, &d)["pivot"], json!({"type": "origin"}));
}

/// #39319: what a plane goes through is what was picked, however many more snap points the pointer
/// wakes before OK. The window remembers the last 256; past those a middle or a centre was sent as a
/// vertex, and the plane stayed where it was or was refused. The middle of the box's edge moves from
/// x = 20 to 40 and the centre of the rod's end from z = 40 to 80 as `l` goes from 40 to 80.
#[test]
fn a_plane_keeps_the_snap_point_picked_for_it_after_many_more_were_woken() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "l", "expression": "40 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "l", "width": 30, "height": 20, "body_name": "Box"})).unwrap();
    let rod = json!({"base": [100, 0, 0], "radius": 10, "height": "l", "operation": "new", "body_name": "Rod"});
    h.app.run("solid.cylinder", rod).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
    h.frames(40);
    // 12 edges each, with 8 ends and 12 middles between them.
    let mut more = Vec::new();
    for i in 0..15 {
        let x = 200.0 + 20.0 * f64::from(i);
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new"})).unwrap();
        for (a, b) in [(0.0, 0.0), (0.0, 10.0), (10.0, 0.0), (10.0, 10.0)] {
            more.extend([Vec3::new(x + 4.0, a, b), Vec3::new(x + a, 4.0, b), Vec3::new(x + a, b, 4.0)]);
        }
    }
    h.frames(2);
    let more: Vec<Sel> = more.into_iter().map(|at| crate::dialogs::edge_sel(&h.app.session, at).unwrap()).collect();
    let middle = ("middle", [10, 0, 20], Vec3::new(20.0, 0.0, 20.0), Vec3::new(40.0, 0.0, 20.0));
    let centre = ("centre", [100, -10, 40], Vec3::new(100.0, 0.0, 40.0), Vec3::new(100.0, 0.0, 80.0));
    for (cmd, label, key) in [("construct.plane.offset", "Through point", "through"), ("construct.plane.at_angle", "Pivot", "pivot")] {
        // An offset plane goes through the point. One at an angle turns about a line in its base,
        // through the pivot dropped square onto it, so there the point moves along the base.
        let turned = label == "Pivot";
        for ((kind, wake, at, moved), offset, angled) in [(middle, "YZ", "XY"), (centre, "XY", "YZ")] {
            let what = format!("{cmd}, {label}, the {kind}");
            let base = if turned { angled } else { offset };
            let on = |p: Vec3| match (turned, base) {
                (false, _) => p,
                (true, "XY") => Vec3::new(p.x, p.y, 0.0),
                (true, _) => Vec3::new(0.0, p.y, p.z),
            };
            let input = point_field(&mut h, cmd, label);
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![Sel::Plane { name: base.into(), feature: None }];
            if turned {
                d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
            }
            h.step(&json!({"move": {"world": wake}})).unwrap();
            h.step(&json!({"click": {"world": [at.x, at.y, at.z]}})).unwrap();
            let picked = h.app.dialog.as_ref().unwrap().inputs[input].items.clone();
            let [Sel::Vertex { point, .. }] = picked.as_slice() else { panic!("{what}: {picked:?}") };
            assert!(point.dist(at) < 1e-6, "{what}: {point:?}");
            assert!(crate::snap_wake::snapped(&h.app, *point).is_some(), "{what} was woken");
            h.app.dialog.as_mut().unwrap().active = input;
            for edge in &more {
                let edge = hit(edge);
                h.app.viewport.woken = Default::default();
                h.app.viewport.hover = Some(edge.clone());
                crate::snap_wake::update(&mut h.app, &[edge], false, None);
            }
            assert!(crate::snap_wake::snapped(&h.app, *point).is_none(), "{what} is no longer among the points remembered");
            let (command, params) = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
            assert_eq!((&params[key]["type"], &params[key]["kind"]), (&json!("snap"), &json!(kind)), "{what}: {params}");
            // Another point takes its place, and a cleared field has none.
            let mut d = h.app.dialog.take().unwrap();
            d.active = input;
            let mut other = d.clone();
            crate::dialogs_frame::pick(&h.app, &mut other, Sel::Vertex { body: String::new(), point: Vec3::ZERO });
            assert_eq!(crate::dialogs::apply_commands(&h.app, &other).unwrap()[0].1[key], json!({"type": "origin"}), "{what}");
            crate::dialogs::clear_input(&mut d, input);
            assert!(crate::dialogs::apply_commands(&h.app, &d).unwrap()[0].1.get(key).is_none_or(Value::is_null), "{what} cleared");
            let id = h.app.run(&command, params).unwrap()["feature"].as_u64().unwrap();
            let misses = |h: &Harness, p: Vec3| {
                let plane = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.0 == id).unwrap().2;
                (p - plane.origin).dot(plane.normal()).abs()
            };
            assert!(misses(&h, on(at)) < 1e-6, "{what}");
            assert!(misses(&h, on(moved)) > 1.0, "{what}: not yet where it goes");
            h.app.run("parameters.change", json!({"name": "l", "expression": "80 mm"})).unwrap();
            assert!(misses(&h, on(moved)) < 1e-6, "{what}: the plane follows it");
            h.app.run("parameters.change", json!({"name": "l", "expression": "40 mm"})).unwrap();
        }
    }
}

/// A Plane at Angle about a sketch line keeps its side as the line turns past 135 degrees
/// (#38476) and its Pivot in the middle of an edge (#39319): both hold through an edit that
/// changes nothing, and another Pivot leaves the side alone.
#[test]
fn an_edited_plane_about_a_sketch_line_keeps_its_side_and_its_pivot() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "A", "expression": "134 deg"})).unwrap();
    h.app.run("parameters.add", json!({"name": "l", "expression": "40 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "l", "width": 30, "height": 20, "body_name": "Box"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points": [["0 mm", "0 mm"], ["20 mm*cos(A)", "20 mm*sin(A)"]], "ids": ["hinge"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let middle = json!({"type": "snap", "kind": "middle", "at": [20, 0, 0], "of": {"type": "edge", "at": [20, 0, 0]}});
    let axis = json!({"sketch": sketch, "curve": "hinge"});
    let params = json!({"base": "XY", "axis": axis, "angle": "30 deg", "direction_only": true, "pivot": middle});
    let id = h.app.run("construct.plane.at_angle", params).unwrap()["feature"].as_u64().unwrap();
    // Z turned by 30 degrees about the line as it is drawn, through `pivot`.
    let check = |h: &Harness, line: f64, pivot: Vec3, when: &str| {
        let plane = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.0 == id).unwrap().2;
        let (sin, cos) = cad_geom::det::sin_cos(line.to_radians());
        let normal = Vec3::new(0.5 * sin, -0.5 * cos, 0.75_f64.sqrt());
        assert!(plane.normal().dist(normal) < 1e-6, "{when}: {:?}, not {normal:?}", plane.normal());
        assert!((pivot - plane.origin).dot(normal).abs() < 1e-6, "{when}: {plane:?} misses {pivot:?}");
    };
    check(&h, 134.0, Vec3::new(20.0, 0.0, 0.0), "made");
    h.app.run("parameters.change", json!({"name": "A", "expression": "136 deg"})).unwrap();
    h.app.run("parameters.change", json!({"name": "l", "expression": "80 mm"})).unwrap();
    check(&h, 136.0, Vec3::new(40.0, 0.0, 0.0), "the line turned, the box longer");
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let handle = crate::dialogs::angle_axis(&h.app, &d).unwrap().1;
    assert!(handle.y > 0.6, "the handle turns the way the plane does: {handle:?}");
    let redefine = |h: &mut Harness, d: &crate::dialogs::Dialog| {
        let params = crate::dialogs::apply_commands(&h.app, d).unwrap()[0].1["params"].clone();
        h.app.run("timeline.redefine", json!({"feature": id, "command": "construct.plane.at_angle", "params": params})).unwrap();
        params
    };
    let kept = redefine(&mut h, &d);
    assert_eq!((&kept["pivot"]["type"], &kept["pivot"]["kind"]), (&json!("snap"), &json!("middle")), "{kept}");
    check(&h, 136.0, Vec3::new(40.0, 0.0, 0.0), "edited with nothing changed");
    h.app.run("parameters.change", json!({"name": "l", "expression": "60 mm"})).unwrap();
    check(&h, 136.0, Vec3::new(30.0, 0.0, 0.0), "the pivot still follows after the edit");
    d.active = d.inputs.iter().position(|i| i.label == "Pivot").unwrap();
    d.pick(&h.app.session, Sel::Vertex { body: String::new(), point: Vec3::ZERO });
    redefine(&mut h, &d);
    check(&h, 136.0, Vec3::ZERO, "edited with the origin as the pivot");
}

/// Offset Plane's Through point, a round edge with no snap woken: the plane goes through its
/// centre, not the vertex on the edge (#40242).
#[test]
fn offset_plane_through_a_round_edge_goes_through_its_centre() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"base": [0, 0, 20], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Rod"})).unwrap();
    h.frames(2);
    let rim = {
        let st = h.app.session.world_state().unwrap();
        let b = st.body("Rod").unwrap();
        let mesh = b.mesh();
        let (index, e) = mesh
            .edges
            .iter()
            .enumerate()
            .find(|(index, _)| solidcraft_engine::kernel::edge_circle(&b.body, *index).is_some_and(|c| c.center.x > 39.0))
            .unwrap();
        // A point on the edge off the height of its centre.
        let point = *e.iter().max_by(|a, b| a.z.total_cmp(&b.z)).unwrap();
        Sel::Edge { body: "Rod".into(), index, point }
    };
    h.app.start("construct.plane.offset");
    let mut d = h.app.dialog.clone().unwrap();
    d.active = 1;
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    let picked = d.candidate(&h.app.session, &hit(&rim)).unwrap();
    // The preview is drawn there too.
    let shown = crate::dialogs_cell_grid::anchor_point(&h.app, &picked).unwrap();
    assert!((shown.z - 20.0).abs() < 1e-6, "{shown:?}");
    d.inputs[1].items = vec![picked];
    let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    h.app.dialog = None;
    let (_, p) = cmds.into_iter().find(|(c, _)| c == "construct.plane.offset").unwrap();
    let made = h.app.run("construct.plane.offset", p.clone()).unwrap();
    h.frames(2);
    let st = h.app.session.world_state().unwrap();
    let id = made["feature"].as_u64().unwrap();
    let built = &st.construct.iter().find(|c| c.feature == id).unwrap().geom;
    let solidcraft_engine::doc::construct::ConstructGeom::Plane(plane) = built else { panic!("{built:?}") };
    assert!((plane.origin.z - 20.0).abs() < 1e-6, "{p}: {:?}", plane.origin);
}
