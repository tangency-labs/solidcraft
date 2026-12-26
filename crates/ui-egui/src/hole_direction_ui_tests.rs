//! Which way a hole picked in the viewport drills, as the dialog's arrow shows it and as the
//! result has it: into the face that was picked (also the underside of a thin plate on XY, and a
//! round face), and, at sketch points, into the part unless Flip is on.

use serde_json::json;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::geom::prelude::*;
use solidcraft_values::Vec3;

use crate::scenario::Harness;

fn solid_at(h: &Harness, p: Vec3) -> bool {
    h.app.session.model.state().bodies.iter().any(|b| b.body.classify_point(p).unwrap() == solidcraft_engine::kernel::PointClass::Inside)
}

fn screen(h: &mut Harness, p: Vec3) -> [f64; 2] {
    h.at(&json!({"world": [p.x, p.y, p.z]})).unwrap()
}

/// The open dialog's arrow: where it stands and the outward normal it points against.
fn arrow(h: &Harness) -> (Vec3, Vec3) {
    let d = h.app.dialog.as_ref().expect("the hole dialog");
    let (at, n) = crate::canvas::anchor(&h.app, d).expect("an anchor");
    (at, n.expect("an arrow"))
}

fn last_hole_direction(h: &Harness) -> Vec3 {
    match &h.app.session.doc.features.last().unwrap().kind {
        FeatureKind::Hole { direction, .. } => solidcraft_engine::doc::literal_dir(direction).unwrap(),
        other => panic!("the last feature is not a hole: {}", other.type_name()),
    }
}

/// Test change (round 25, sc-911 G17, behaviour decision 58): the dialog's face picks, each
/// asserted to be on the round bar's wall and to lie on that exact face within the body's
/// tolerance (scx's resolution zone, `Body::tolerance`). On the pin a pick was the display mesh's
/// hit, a chord inside the face; a pick's point now comes from the exact face, so it is on the
/// surface, and no mesh depth band is asserted.
fn picks_on_the_exact_wall(h: &Harness) -> Vec<Vec3> {
    use solidcraft_math::det::DetMath as _;
    let st = h.app.session.model.state();
    let body = &st.bodies[0].body;
    let picks: Vec<(usize, Vec3)> = h
        .app
        .dialog
        .as_ref()
        .expect("the hole dialog")
        .inputs
        .iter()
        .flat_map(|i| &i.items)
        .filter_map(|s| if let solidcraft_engine::Sel::Face { index, point, .. } = s { Some((*index, *point)) } else { None })
        .collect();
    let tol = body.tolerance();
    for (index, p) in &picks {
        assert!(
            matches!(solidcraft_engine::kernel::face_surface(body, *index), Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. })),
            "the round wall is picked: face {index}"
        );
        assert!((p.x.det_hypot(p.y) - 10.0).abs() <= tol, "the pick {p:?} is on the r 10 wall within {tol}");
        assert!(body.point_lies_on_face(*index, *p, tol).unwrap().is_some(), "the pick {p:?} lies on face {index}");
    }
    picks.into_iter().map(|(_, p)| p).collect()
}

#[test]
fn a_hole_picked_under_a_thin_plate_on_xy_drills_up_into_it_as_its_arrow_shows() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [150, 100]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch": "S", "distance": 1.5})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"fit": true}})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "bottom"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    let click = screen(&mut h, Vec3::new(75.0, 50.0, 0.0));
    h.step(&json!({"click": click})).unwrap();
    h.frames(2);
    let (_, n) = arrow(&h);
    assert!(n.dist(Vec3::new(0.0, 0.0, -1.0)) < 1e-6, "the arrow stands on the underside, facing down: {n:?}");
    if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Hole { depth, opts, .. }, .. }) = h.app.dialog.as_mut() {
        *depth = "1 mm".into();
        opts.all = false;
        opts.angled = false;
    }
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog");
    // The hole goes up into the plate, 1 mm, against the arrow's normal (it used to go through).
    let dir = last_hole_direction(&h);
    assert!(dir.dist(-n) < 1e-6, "the hole drills along {dir:?}, the arrow says {:?}", -n);
    assert!(!solid_at(&h, Vec3::new(75.0, 50.0, 0.5)), "the bore starts at the underside");
    assert!(solid_at(&h, Vec3::new(75.0, 50.0, 1.25)), "and stops 1 mm in");
}

#[test]
fn a_hole_picked_on_a_round_bar_drills_to_its_axis_as_its_arrow_shows() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 40})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.hole"})).unwrap();
    // The side facing the viewer (-y), at mid-height.
    let click = screen(&mut h, Vec3::new(0.0, -10.0, 20.0));
    h.step(&json!({"click": click})).unwrap();
    h.frames(2);
    let picks = picks_on_the_exact_wall(&h);
    assert_eq!(picks.len(), 1, "one pick: {picks:?}");
    let (at, n) = arrow(&h);
    assert!((at.dist(Vec3::new(0.0, -10.0, 20.0))) < 0.5, "the round face is picked where clicked: {at:?}");
    assert!(n.dist(Vec3::new(0.0, -1.0, 0.0)) < 0.05, "the arrow stands out of the face, radially: {n:?}");
    if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Hole { depth, diameter, opts, .. }, .. }) = h.app.dialog.as_mut() {
        *depth = "5 mm".into();
        *diameter = "4 mm".into();
        opts.all = false;
        opts.angled = false;
    }
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let holes = h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Hole { .. })).count();
    assert_eq!(holes, 1, "one hole where it was clicked (the round face is picked whole, both halves)");
    let dir = last_hole_direction(&h);
    assert!(dir.dist(Vec3::new(0.0, 1.0, 0.0)) < 0.05, "the hole drills toward the axis: {dir:?}");
    assert!(!solid_at(&h, Vec3::new(at.x, -7.5, 20.0)), "the bore is 5 mm deep");
    assert!(solid_at(&h, Vec3::new(at.x, -4.5, 20.0)), "and stops there");
}

#[test]
fn flip_drills_holes_at_sketch_points_the_other_way() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    // A point on a plane through the middle of the block: by itself the hole goes down from the top.
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "P"})).unwrap();
    h.app.run("sketch.point", json!({"point": [10, 10], "id": "q"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("P").unwrap().id;
    h.step(&json!({"start": "solid.hole"})).unwrap();
    if let Some(d) = h.app.dialog.as_mut() {
        if let crate::dialogs::Kind::Hole { depth, opts, .. } = &mut d.kind {
            opts.multiple = true;
            opts.all = false;
            opts.angled = false;
            *depth = "5 mm".into();
        }
        d.inputs = vec![crate::selection::SelInput::new("Points", crate::selection::POINTS, true)];
        d.inputs[0].items = vec![solidcraft_engine::Sel::SketchPoint { id: format!("{sketch}:q") }];
    }
    h.frames(2);
    // The arrow shows the way the hole goes: down from the top, and up once Flip is on.
    let (_, n) = arrow(&h);
    assert!(n.dist(Vec3::new(0.0, 0.0, 1.0)) < 1e-9, "unflipped, the hole goes down: the arrow stands on +z ({n:?})");
    h.app.dialog.as_mut().unwrap().extra.insert("flip".into(), json!(true));
    h.frames(2);
    let (_, n) = arrow(&h);
    assert!(n.dist(Vec3::new(0.0, 0.0, -1.0)) < 1e-9, "flipped, it goes up: {n:?}");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK closed the dialog: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(!solid_at(&h, Vec3::new(10.0, 10.0, 2.5)), "flipped: the hole comes up from the bottom");
    assert!(solid_at(&h, Vec3::new(10.0, 10.0, 17.5)), "and not down from the top");
    assert!(!solidcraft_engine::view::sketch_shown(&h.app.session, sketch), "the Hole used its points sketch");
    // Edit Feature shows Flip on, and OK keeps it.
    let id = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
    h.frames(4);
    let d = h.app.dialog.as_ref().expect("the hole dialog");
    assert_eq!(d.extra.get("flip"), Some(&json!(true)));
    assert_eq!(h.app.session.feature_edit_sketch, Some(sketch), "editing shows its points to pick");
    assert!(solidcraft_engine::view::sketch_shown(&h.app.session, sketch), "editing shows its points to pick");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(!solid_at(&h, Vec3::new(10.0, 10.0, 2.5)) && solid_at(&h, Vec3::new(10.0, 10.0, 17.5)));
    assert_eq!(h.app.session.feature_edit_sketch, None);
    assert!(!solidcraft_engine::view::sketch_shown(&h.app.session, sketch));
}

/// #36538: seen from the top, a click beside a point of the sketch on the top face takes that
/// point, though one of the sketch under the block lies nearer the cursor. A hidden point with no
/// visible one beside it can still be picked, and in wireframe, which hides nothing, the nearest
/// point is taken as before.
#[test]
fn a_click_takes_the_sketch_point_in_view_before_one_behind_the_part() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let at = |h: &mut Harness, x: f64, y: f64, z: f64| h.at(&json!({"world": [x, y, z]})).unwrap();
    // The top point stands 5 points to the right of the bottom one on screen.
    let under = at(&mut h, 10.0, 10.0, 0.0);
    let (o, x, y) = (at(&mut h, 10.0, 10.0, 20.0), at(&mut h, 11.0, 10.0, 20.0), at(&mut h, 10.0, 11.0, 20.0));
    let top = [10.0 + (under[0] + 5.0 - o[0]) / (x[0] - o[0]), 10.0 + (under[1] - o[1]) / (y[1] - o[1])];
    let mut sketches = Vec::new();
    for (name, z, points) in [("Top", 20.0, vec![("t", top)]), ("Bottom", 0.0, vec![("b", [10.0, 10.0]), ("alone", [30.0, 20.0])])] {
        h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name})).unwrap();
        for (id, point) in points {
            h.app.run("sketch.point", json!({"point": point, "id": id})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        sketches.push(h.app.session.doc.find_feature(name).unwrap().id);
    }
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let near = at(&mut h, 10.0, 10.0, 0.0);
    let shown = at(&mut h, top[0], top[1], 20.0);
    let apart = (shown[0] - near[0]).abs() + (shown[1] - near[1]).abs();
    assert!((3.0..7.5).contains(&apart), "both points are under the cursor: {apart}");
    let alone = at(&mut h, 30.0, 20.0, 0.0);
    let picked = |h: &mut Harness, clicks: &[[f64; 2]]| {
        h.step(&json!({"start": "solid.hole"})).unwrap();
        if let Some(d) = h.app.dialog.as_mut() {
            if let crate::dialogs::Kind::Hole { opts, .. } = &mut d.kind {
                opts.multiple = true;
                opts.all = false;
                opts.angled = false;
            }
            d.inputs = vec![crate::selection::SelInput::new("Points", crate::selection::POINTS, true)];
        }
        h.frames(2);
        for click in clicks {
            h.step(&json!({"click": click})).unwrap();
        }
        h.frames(2);
        // The dialog says so while the points come from more than one sketch, and only then.
        let items = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
        let note = crate::dialogs::hole_sketches_note(&h.app.session, h.app.dialog.as_ref().unwrap());
        assert_eq!(note.is_some_and(|text| text.contains("Top, Bottom")), items.len() > 1, "{items:?}");
        h.step(&json!({"key": "Escape"})).unwrap();
        items
    };
    let point = |sketch: u64, id: &str| solidcraft_engine::Sel::SketchPoint { id: format!("{sketch}:{id}") };
    assert_eq!(picked(&mut h, &[near, alone]), [point(sketches[0], "t"), point(sketches[1], "alone")]);

    // Beside a step both points are in view, each on its own face: the nearest wins, also with the
    // cursor over the upper face, which the lower point lies behind.
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10, "corner": [40, 0, 0], "operation": "new_body"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let edge = at(&mut h, 40.0, 15.0, 20.0);
    for (name, z, id, right) in [("Upper", 20.0, "u", -6.0), ("Lower", 10.0, "l", 2.0)] {
        // The point `right` of the step's edge on screen.
        let (o, x) = (at(&mut h, 40.0, 15.0, z), at(&mut h, 41.0, 15.0, z));
        let px = 40.0 + (edge[0] + right - o[0]) / (x[0] - o[0]);
        h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name})).unwrap();
        h.app.run("sketch.point", json!({"point": [px, 15.0], "id": id})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        sketches.push(h.app.session.doc.find_feature(name).unwrap().id);
    }
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.settle();
    let edge = at(&mut h, 40.0, 15.0, 20.0);
    assert_eq!(picked(&mut h, &[[edge[0] - 1.0, edge[1]]]), [point(sketches[3], "l")], "the nearest, on the lower face");
    assert_eq!(picked(&mut h, &[[edge[0] - 4.0, edge[1]]]), [point(sketches[2], "u")], "the nearest, on the upper face");

    h.app.ui.visual_style = 2;
    h.frames(2);
    assert_eq!(picked(&mut h, &[near]), [point(sketches[1], "b")]);
}
