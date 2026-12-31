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

/// #39321's block, 40 (`len`) × 30 × 20 with a corner at the origin, and
/// the profile of [`shaft`] beside its far end.
fn block() -> Harness {
    let mut h = Harness::new();
    for (command, params) in [
        ("parameters.add", json!({"name": "len", "expression": "40 mm"})),
        ("solid.box", json!({"length": "len", "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block", "name": "Base"})),
        ("sketch.create", json!({"plane": "XZ", "name": "Profile"})),
        ("sketch.rectangle.two_point", json!({"p0": [46, -2], "p1": [48, -8]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": {"origin": [0, -10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Cut"})),
        ("sketch.line", json!({"points": [[10, -5], [10, 25]], "ids": ["cut"]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "YZ", "name": "Path"})),
        ("sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["path"]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(2);
    h
}

/// The block's edge with its middle at `at`.
fn edge_at(h: &Harness, at: Vec3) -> Sel {
    let st = h.app.session.world_state().unwrap();
    let edges = &st.body("Block").unwrap().mesh().edges;
    let index = edges.iter().position(|e| crate::viewport::polyline_mid(e).dist(at) < 1e-6).unwrap();
    Sel::Edge { body: "Block".into(), index, point: at }
}

/// The block's flat face through `at`, square to `across`.
fn face_at(h: &Harness, across: Vec3, at: Vec3) -> Sel {
    use solidcraft_engine::kernel::{FaceSurface, face_surface};
    let st = h.app.session.world_state().unwrap();
    let body = &st.body("Block").unwrap().body;
    let on = |i: &usize| {
        matches!(face_surface(body, *i), Some(FaceSurface::Plane { point, normal })
            if normal.dot(across).abs() > 0.5 && (at - point).dot(across).abs() < 1e-9)
    };
    Sel::Face { body: "Block".into(), index: (0..body.face_count()).find(on).unwrap(), point: at }
}

fn sketch_curve(h: &Harness, sketch: &str, id: &str) -> Sel {
    Sel::SketchCurve { id: id.into(), sketch: Some(h.app.session.doc.find_feature(sketch).unwrap().id) }
}

/// One tool with a pick it can follow: the command, its pick's input, the pick, and the rest of the form.
type FollowCase = (&'static str, &'static str, usize, Sel, Box<dyn Fn(&mut crate::dialogs::Dialog)>);

/// Every tool of #39321 with its pick: the block's upright edge at the far end, its top edge there
/// along Y, or the far end's face.
fn follow_cases(h: &Harness) -> Vec<FollowCase> {
    use crate::dialogs_surface::Surf;
    let upright = edge_at(h, Vec3::new(40.0, 0.0, 10.0));
    let top = edge_at(h, Vec3::new(40.0, 15.0, 20.0));
    let end = face_at(h, Vec3::X, Vec3::new(40.0, 15.0, 10.0));
    let (section, cut, path) = (profile(h), sketch_curve(h, "Cut", "cut"), sketch_curve(h, "Path", "path"));
    let block = Sel::Body { name: "Block".into() };
    let xy = Sel::Plane { name: "XY".into(), feature: None };
    let side = face_at(h, Vec3::Y, Vec3::new(20.0, 0.0, 10.0));
    let first = |sel: Sel| -> Box<dyn Fn(&mut crate::dialogs::Dialog)> { Box::new(move |d| d.inputs[0].items = vec![sel.clone()]) };
    let swept = |path: Sel, section: Sel| -> Box<dyn Fn(&mut crate::dialogs::Dialog)> {
        Box::new(move |d| {
            (d.inputs[0].items, d.inputs[1].items) = (vec![section.clone()], vec![path.clone()]);
            if let Kind::Sweep { opts, .. } | Kind::Surface(Surf::Sweep(opts)) = &mut d.kind {
                opts.orientation = 2;
            }
        })
    };
    let far = side.clone();
    vec![
        ("solid.revolve", "axis", 1, upright.clone(), first(section.clone())),
        ("surface.revolve", "axis", 1, upright.clone(), first(section.clone())),
        ("solid.pattern.circular", "axis", 1, upright.clone(), first(block.clone())),
        ("construct.plane.at_angle", "axis", 1, top.clone(), first(xy)),
        ("solid.draft", "neutral", 1, end.clone(), first(side)),
        ("solid.parting_draft", "plane", 0, end, Box::new(|_| {})),
        ("solid.pattern.rectangular", "dir1", 1, upright.clone(), first(block)),
        ("solid.sweep", "orientation", 2, upright.clone(), swept(path.clone(), section.clone())),
        ("surface.sweep", "orientation", 2, upright.clone(), swept(path, section)),
        (
            "surface.ruled",
            "direction",
            2,
            top.clone(),
            Box::new(move |d| {
                d.inputs[0].items = vec![upright.clone()];
                if let Kind::Surface(Surf::Ruled { mode, .. }) = &mut d.kind {
                    *mode = 3;
                }
            }),
        ),
        ("solid.split_face", "direction", 2, top, Box::new(move |d| (d.inputs[0].items, d.inputs[1].items) = (vec![far.clone()], vec![cut.clone()]))),
    ]
}

/// Whether the command's `key` holds the pick itself: a direction has it beside it, as `<key>_ref`.
fn sends_the_pick(params: &Value, key: &str) -> bool {
    let kept = |v: &Value| v.get("edge").or_else(|| v.get("face")).is_some() || v["type"] == json!("edge");
    kept(&params[key]) || params.get(format!("{key}_ref")).is_some_and(kept)
}

/// #39321: every tool sends the picked edge or face itself, or with Follow the Model off its place in
/// numbers, as before.
#[test]
fn every_tool_follows_its_pick_or_keeps_its_place() {
    let mut h = block();
    assert!(h.app.preferences.picks_follow_model, "on by default");
    for (command, key, input, pick, setup) in follow_cases(&h) {
        for follow in [true, false] {
            h.app.preferences.picks_follow_model = follow;
            let params = command_with(&mut h, command, input, &pick, &setup);
            assert_eq!(sends_the_pick(&params, key), follow, "{command}: {params}");
            let numbers = &params[key];
            assert!(follow || numbers.is_array() || numbers.get("origin").is_some(), "{command}: {params}");
            assert!(!params.to_string().contains("\"_"), "{command}: edit state is not a parameter: {params}");
        }
        h.app.preferences.picks_follow_model = true;
    }
}

/// #39321: a feature that follows its pick shows it again in Edit Feature, where it is now, and an
/// unchanged OK leaves the feature as it was, whatever Follow the Model is set to. Unticked in the
/// edit, the pick's place is kept instead.
#[test]
fn an_unchanged_edit_keeps_what_each_tool_follows() {
    let cases = follow_cases(&block()).len();
    for case in 0..cases {
        let mut h = block();
        let (command, key, input, pick, setup) = follow_cases(&h).swap_remove(case);
        let mut params = command_with(&mut h, command, input, &pick, &setup);
        params["name"] = json!("Made");
        h.app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        let (id, kind) = {
            let f = h.app.session.doc.find_feature("Made").unwrap();
            (f.id, f.kind.clone())
        };
        let edit = |h: &mut Harness| {
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Made"}})).unwrap();
            h.frames(4);
            let shown = &h.app.dialog.as_ref().unwrap().inputs[input].items;
            assert!(matches!(shown.as_slice(), [Sel::Edge { .. } | Sel::Face { .. }]), "{command} shows its pick: {shown:?}");
        };
        for follow in [true, false] {
            h.app.preferences.picks_follow_model = follow;
            edit(&mut h);
            h.step(&json!({"widget": "OK"})).unwrap();
            assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            assert_eq!(h.app.session.doc.feature(id).unwrap().kind, kind, "{command}, option {follow}");
        }
        edit(&mut h);
        let mut d = h.app.dialog.clone().unwrap();
        d.extra.insert(crate::follow_model::FOLLOWS.into(), json!(false));
        let sent = crate::dialogs::apply_commands(&h.app, &d).unwrap();
        let params = sent.iter().find_map(|(_, p)| p.get("params")).unwrap();
        assert!(!sends_the_pick(params, key), "{command}: {params}");
    }
}

/// #39321: To Object in Revolve sends the flat face it ends in; with Follow the Model off, or on a
/// face square to the axis, which no turn reaches, the point picked, as before.
#[test]
fn revolve_to_a_flat_face_sends_the_face() {
    let mut h = block();
    let (section, end) = (profile(&h), face_at(&h, Vec3::X, Vec3::new(40.0, 15.0, 10.0)));
    for (axis, follow, sends) in [("Y", true, true), ("Y", false, false), ("X", true, false)] {
        h.app.preferences.picks_follow_model = follow;
        let axis = Sel::Axis { name: axis.into(), feature: None };
        let params = command_with(&mut h, "solid.revolve", 1, &axis, |d| {
            d.inputs[0].items = vec![section.clone()];
            crate::dialogs::set_object(&mut d.inputs, &mut d.active, crate::dialogs::TO_OBJECT, true);
            d.inputs.iter_mut().find(|i| i.label == crate::dialogs::TO_OBJECT).unwrap().items = vec![end.clone()];
        });
        assert_eq!(params["to"].get("face").is_some(), sends, "{params}");
        assert!(sends || params["to"].is_array(), "{params}");
    }
}

/// #39321: the option is in the form while a pick can be followed, one setting for every tool, and it
/// stays as set.
#[test]
fn follow_the_model_is_one_option_shown_with_a_pick_it_applies_to() {
    let label = "Follow the model";
    let mut h = block();
    let upright = edge_at(&h, Vec3::new(40.0, 0.0, 10.0));
    for command in ["solid.pattern.circular", "solid.pattern.rectangular"] {
        h.app.start(command);
        h.frames(2);
        for (pick, shown) in [(Sel::Axis { name: "Z".into(), feature: None }, false), (upright.clone(), true)] {
            h.app.dialog.as_mut().unwrap().inputs[1].items = vec![pick];
            h.frames(2);
            assert_eq!(h.widget(label).is_some(), shown, "{command}");
        }
        if h.app.preferences.picks_follow_model {
            h.step(&json!({"widget": label})).unwrap();
            h.frames(2);
        }
        assert!(!h.app.preferences.picks_follow_model, "{command}: off, and it stays off in the next tool");
        crate::dialogs::cancel(&mut h.app);
    }
    let saved = serde_json::to_value(&h.app.preferences).unwrap();
    assert!(!crate::prefs::lenient(&saved).picks_follow_model, "kept across restarts");
}

/// Open Edit Feature on `feature`, with the model rolled back to just before it.
fn open_edit(h: &mut Harness, feature: &str) {
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": feature}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_some(), "{feature}");
}

/// What OK would send for the open edit.
fn edit_params(h: &Harness) -> Value {
    let sent = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    sent.iter().find_map(|(_, p)| p.get("params")).cloned().unwrap()
}

fn volume_of(h: &Harness, body: &str) -> f64 {
    let st = h.app.session.world_state().unwrap();
    solidcraft_engine::kernel::measure(&st.body(body).unwrap().body).unwrap().volume
}

/// Which input of `h`'s open dialog holds the pick followed by a feature made with `command`.
fn followed_input(h: &Harness, command: &str) -> usize {
    let inputs = &h.app.dialog.as_ref().unwrap().inputs;
    match command {
        "solid.revolve" => inputs.iter().position(|i| i.label == crate::dialogs::TO_OBJECT).unwrap(),
        "solid.draft" => 1,
        _ => 0,
    }
}

/// [`block`] with a bar beside it, and a feature `Made` that ends in or turns about the block's far
/// end face: a revolve about Z, a draft or a parting draft.
fn follows_the_end(command: &str) -> Harness {
    let mut h = block();
    // A box that touches the end face has a flat face of its own through the point picked.
    for (name, length, width, corner) in [("Other", 5, 30, [40, 0, 0]), ("Bar", 110, 20, [0, 50, 0])] {
        h.app.run("solid.box", json!({"length": length, "width": width, "height": 20, "corner": corner, "body_name": name, "name": name})).unwrap();
    }
    let Sel::Face { index, .. } = face_at(&h, Vec3::X, Vec3::new(40.0, 15.0, 10.0)) else { panic!("a face") };
    let end = json!({"face": [40, 15, 10], "body": "Block", "index": index, "path": []});
    let params = match command {
        "solid.revolve" => json!({"sketch": "Profile", "axis": "Z", "to": end, "operation": "new", "body_name": "Ring", "name": "Made"}),
        "solid.draft" => json!({"faces": [[20, 50, 10]], "body": "Bar", "angle": "5 deg", "neutral": end, "name": "Made"}),
        _ => json!({"plane": end, "angle": "3 deg", "method": "shrink", "body": "Bar", "name": "Made"}),
    };
    h.app.run(command, params).unwrap();
    h.frames(2);
    h
}

/// #39321: when the face a feature follows is gone, Edit Feature shows no pick and waits for one, also
/// with another flat face where the lost one was picked. OK never puts that face in its place.
#[test]
fn an_edit_never_replaces_a_lost_face_with_the_one_beside_it() {
    for command in ["solid.revolve", "solid.draft", "solid.parting_draft"] {
        let mut h = follows_the_end(command);
        let kind = |h: &Harness| h.app.session.doc.find_feature("Made").unwrap().kind.clone();
        let made = kind(&h);
        open_edit(&mut h, "Made");
        let at = followed_input(&h, command);
        let shown = &h.app.dialog.as_ref().unwrap().inputs[at].items;
        assert!(matches!(shown.as_slice(), [Sel::Face { body, .. }] if body == "Block"), "{command} shows the face it follows: {shown:?}");
        h.step(&json!({"widget": "OK"})).unwrap();
        assert_eq!(kind(&h), made, "{command}: an unchanged edit");

        h.app.run("timeline.suppress", json!({"feature": "Base", "suppressed": true, "allow_errors": true})).unwrap();
        open_edit(&mut h, "Made");
        let at = followed_input(&h, command);
        let shown = &h.app.dialog.as_ref().unwrap().inputs[at].items;
        assert!(shown.is_empty(), "{command}: {shown:?}");
        assert!(crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "{command}: OK waits for a pick");
        crate::dialogs::cancel(&mut h.app);
        assert_eq!(kind(&h), made, "{command}: the lost face stays what it follows");
    }
}

/// #39321: Follow the model unticked in the edit of a Revolve To Object on a flat face lets go of the
/// face: the revolve ends where it ended then. The option shows with a fixed axis too.
#[test]
fn follow_the_model_off_lets_go_of_the_face_a_revolve_ends_in() {
    for keep in [true, false] {
        let mut h = follows_the_end("solid.revolve");
        let before = volume_of(&h, "Ring");
        open_edit(&mut h, "Made");
        assert!(h.widget("Follow the model").is_some());
        if !keep {
            h.step(&json!({"widget": "Follow the model"})).unwrap();
            h.frames(2);
        }
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert!((volume_of(&h, "Ring") - before).abs() < 1e-6 * before, "the edit alone moves nothing");
        // The other box makes way for the longer block, whose end then stands at x = 45.
        h.app.run("parameters.change", json!({"name": "len", "expression": "45 mm"})).unwrap();
        let moved = (volume_of(&h, "Ring") - before).abs() > 1e-3 * before;
        assert_eq!(moved, keep, "{before} became {}", volume_of(&h, "Ring"));
        // Opened again, it still ends there.
        let now = volume_of(&h, "Ring");
        open_edit(&mut h, "Made");
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!((volume_of(&h, "Ring") - now).abs() < 1e-6 * now);
    }
}

/// #39321: the way a pattern runs along the edge it follows is that edge's alone. Another edge picked
/// in the edit runs as it does in a new pattern; the same edge picked again keeps its way.
#[test]
fn a_new_direction_does_not_take_the_way_of_the_one_before() {
    let mut h = block();
    let (kept, other) = (edge_at(&h, Vec3::new(40.0, 15.0, 20.0)), edge_at(&h, Vec3::new(0.0, 15.0, 20.0)));
    let body = Sel::Body { name: "Block".into() };
    let mut fresh = |pick: &Sel| {
        let params = command_with(&mut h, "solid.pattern.rectangular", 1, pick, |d| d.inputs[0].items = vec![body.clone()]);
        crate::dialogs::vec3_of(&params["dir1"]).unwrap()
    };
    let (own, new) = (fresh(&kept), fresh(&other));
    // Saved against the way a new pattern along the other edge runs.
    let was = -new;
    let params = json!({
        "bodies": ["Block"], "dir1": [was.x, was.y, was.z], "dir1_ref": {"edge": [40, 15, 20]}, "count1": 2, "spacing1": 50, "name": "Row",
    });
    h.app.run("solid.pattern.rectangular", params).unwrap();
    open_edit(&mut h, "Row");
    let sent = |h: &Harness| crate::dialogs::vec3_of(&edit_params(h)["dir1"]).unwrap();
    assert!(sent(&h).dist(was) < 1e-9);
    for (pick, want) in [(&other, new), (&kept, was)] {
        crate::dialogs::clear_input(h.app.dialog.as_mut().unwrap(), 1);
        h.app.dialog.as_mut().unwrap().inputs[1].items = vec![pick.clone()];
        assert!(sent(&h).dist(want) < 1e-9, "{pick:?}: {:?} against {want:?} (a new one: {own:?})", sent(&h));
    }
}
