use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

use super::*;
use crate::Services;
use crate::dialogs::{Kind, apply_commands, preview_commands};

const COLORS: crate::preview::Colors = crate::preview::Colors {
    body: [1, 1, 1, 255],
    added: [2, 2, 2, 255],
    new_body: [2, 2, 2, 255],
    removed: [3, 3, 3, 100],
    lost: [5, 5, 5, 100],
    selected: [7, 7, 7, 255],
    mirrored: [6, 6, 6, 100],
    edge: [0, 0, 0, 255],
    ghost: true,
    tint_new: true,
    cut_tint: true,
    replaced_ghost: true,
    glass_new: false,
    style: 0,
    wire_edge: [0, 0, 0, 255],
    hidden_edge: [0, 0, 0, 255],
};

/// A grounded plate (100 x 100 x 10, top at z 10) and a 20 mm block above it at (30, 40, 50).
fn plate_and_block() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    for (name, size, corner) in [("Plate", [100, 100, 10], [0, 0, 0]), ("Block", [20, 20, 20], [30, 40, 50])] {
        run("component.activate", json!({"component": "root"}));
        run("component.create", json!({ "name": name }));
        run("solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
    }
    run("component.activate", json!({"component": "root"}));
    run("occurrence.ground", json!({"occurrence": "Plate:1", "grounded": true}));
    SolveApp::new(s, Services::default())
}

/// A pick of the face a point of the exact geometry lies on (the nearest face of any body).
fn face(app: &SolveApp, p: Vec3) -> Sel {
    let st = app.session.world_state().unwrap();
    let mut best: Option<(f64, Sel)> = None;
    for b in &st.bodies {
        let m = b.mesh();
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let Some([a, bb, c]) = m.tri(t) else { continue };
            let d = cad_geom::simplify::closest_on_triangle(p, a, bb, c).dist(p);
            if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best = Some((d, Sel::Face { body: b.name.clone(), index: *f as usize, point: p }));
            }
        }
    }
    best.map(|x| x.1).unwrap()
}

/// The Constrain dialog with the plate's top and the block's bottom picked.
fn picked(app: &mut SolveApp) {
    app.start("assembly.constraint.create");
    let mut d = app.dialog.take().unwrap();
    for (i, p) in [Vec3::new(5.0, 5.0, 10.0), Vec3::new(31.0, 41.0, 50.0)].into_iter().enumerate() {
        d.active = i;
        let pick = face(app, p);
        d.pick(&app.session, pick);
    }
    app.dialog = Some(d);
}

fn form(app: &mut SolveApp) -> &mut ConstrainForm {
    match app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Assembly(Asm::Constrain(f))) => f,
        _ => panic!("the Constrain dialog is not open"),
    }
}

fn shown(app: &mut SolveApp) -> (Vec<String>, egui::FullOutput) {
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |app: &mut SolveApp| {
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        crate::test_support::frame(&ctx, input, |ui| crate::dialogs::show(app, ui.ctx()))
    };
    frame(app);
    let out = frame(app);
    (crate::test_support::text_shapes(&out).map(|t| t.galley.text().to_string()).collect(), out)
}

fn occ(app: &SolveApp, name: &str) -> u64 {
    app.session.doc.occurrences.iter().find(|o| o.name == name).map(|o| o.id).unwrap_or(0)
}

/// The rules offered are those the commands accept (the engine's one table), the likeliest first:
/// every rule offered for a pair of shapes is one `fit` keeps, and every other one it refuses.
#[test]
fn the_type_row_offers_the_rules_the_references_fit() {
    use Constraint::*;
    use RefShape::*;
    assert_eq!(Constraint::fitting(Plane, Plane), [Mate, Flush, Distance, Parallel, Perpendicular, Angle]);
    assert_eq!(Constraint::fitting(Round, Round).first(), Some(&Concentric));
    assert_eq!(Constraint::fitting(Plane, Round).first(), Some(&Tangent));
    assert_eq!(Constraint::fitting(Point, Plane).first(), Some(&Distance));
    assert_eq!(Constraint::fitting(Round, Point).first(), Some(&PointOnAxis));
    // An orientation rule needs a direction on both sides: an edge has its face's, a point none.
    for c in [Parallel, Perpendicular, Angle] {
        assert!(Constraint::fitting(Edge, Edge).contains(&c) && Constraint::fitting(Edge, Plane).contains(&c), "{c:?}");
        assert!(!Constraint::fitting(Point, Point).contains(&c) && !Constraint::fitting(Point, Plane).contains(&c), "{c:?}");
    }
    // An edge still gives a position, as a point does.
    assert_eq!(Constraint::fitting(Plane, Edge).first(), Some(&Distance));
    assert_eq!(Constraint::fitting(Axis, Edge).first(), Some(&PointOnAxis));
    for a in [Plane, Round, Point, Axis, Edge] {
        for b in [Plane, Round, Point, Axis, Edge] {
            let offered = Constraint::fitting(a, b);
            for c in Constraint::ALL {
                assert_eq!(offered.contains(&c), c.fit(a, b).is_some(), "{c:?} for {a:?}, {b:?}");
            }
        }
    }
    // The dialog's picks map to the shapes the engine gives their origins: a datum plane is a
    // face centre with a `plane`, a datum axis an edge's middle with an `axis`.
    let snap = |kind, param| SnapPt { at: Vec3::ZERO, z: Vec3::Z, kind, param };
    assert_eq!(shape(&snap(SnapKind::FaceCenter, json!({"face": [0, 0, 0]}))), Plane);
    assert_eq!(shape(&snap(SnapKind::FaceCenter, json!({"occurrence": 0, "plane": "XY"}))), Plane);
    assert_eq!(shape(&snap(SnapKind::CircleCenter, json!({"circle": [0, 0, 0]}))), Round);
    assert_eq!(shape(&snap(SnapKind::EdgeMid, json!({"occurrence": 0, "axis": "Z"}))), Axis);
    assert_eq!(shape(&snap(SnapKind::EdgeMid, json!({"edge": [0, 0, 0]}))), Edge);
    assert_eq!(shape(&snap(SnapKind::Vertex, json!({"edge": [0, 0, 0], "corner": "e2"}))), Edge);
    assert_eq!(shape(&snap(SnapKind::Vertex, json!({"point": [0, 0, 0], "z": [0, 0, 1]}))), Point);
    // A datum axis and a round face: concentric first, as a shaft on an axis.
    assert_eq!(Constraint::fitting(Axis, Round).first(), Some(&Concentric));
}

/// Two faces picked: Mate is offered first, OK makes it with both references (and their
/// placements), and the block lands on the plate.
#[test]
fn two_faces_picked_make_a_mate() {
    let mut app = plate_and_block();
    picked(&mut app);
    let (text, _) = shown(&mut app);
    assert!(text.iter().any(|t| t == label(Constraint::Mate)), "{text:?}");
    let d = app.dialog.as_ref().unwrap();
    let c = apply_commands(&app, d).unwrap();
    let (id, p) = &c[0];
    assert_eq!((id.as_str(), p["type"].as_str()), ("assembly.constraint.create", Some("mate")), "{p}");
    assert!(p["a"]["face"].is_array() && p["b"]["occurrence"].is_u64(), "{p}");
    for (id, p) in c {
        app.run(&id, p).unwrap();
    }
    let j = app.session.doc.assembly.joints.first().unwrap();
    assert_eq!(j.constraint, Some(Constraint::Mate));
    // The preview of the same command moves the block (it is in the placing commands).
    let mut app = plate_and_block();
    picked(&mut app);
    let d = app.dialog.as_ref().unwrap();
    let cmds = preview_commands(&app, d).unwrap();
    assert!(crate::dialogs_assembly::world_preview(&app.session, &cmds, COLORS).is_some(), "the constraint is previewed on the placed model");
}

#[test]
fn quick_mates_move_on_click_and_flip_before_a_single_undoable_ok() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    h.app.preferences.constrain_quick_mates = true;
    picked(&mut h.app);
    let before = h.app.session.doc.clone();
    let history = h.app.session.undo.len();
    h.frames_after_preview(3);
    assert!(!h.app.preview.active);
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    let mate = format!("dialog:{}:{}", tr!("constrain.type"), label(Constraint::Mate));
    h.step(&json!({"click": {"handle": mate}})).unwrap();
    h.frames_after_preview(3);
    assert!(h.app.preview.active && h.app.preview.error.is_none() && h.app.preview.placed.is_some());
    assert_eq!(h.app.preview.replaced, ["Body2"]);
    assert!((h.app.preview.bounds.max.z - 30.0).abs() < 1e-6);
    assert!(crate::scenario::handle_at("dialog:Apply").is_none());
    h.step(&json!({"click": {"handle": "dialog:quick_flip"}})).unwrap();
    h.frames_after_preview(3);
    assert!(h.app.preview.active && h.app.preview.error.is_none() && h.app.preview.placed.is_some());
    assert!((h.app.preview.bounds.min.z + 10.0).abs() < 1e-6);
    assert_eq!(h.app.session.doc, before);
    assert_eq!(h.app.session.undo.len(), history);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    let [joint] = h.app.session.doc.assembly.joints.as_slice() else { panic!("expected one mate") };
    assert_eq!((joint.constraint, joint.flip), (Some(Constraint::Mate), true));
    assert_eq!(h.app.session.undo.len(), history + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.assembly.joints.is_empty());
    assert_eq!(h.app.session.undo.len(), history);
}

#[test]
fn quick_mates_repick_requires_a_fresh_choice_and_cancel_keeps_the_design() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    picked(&mut h.app);
    h.frames_after_preview(3);
    let before = h.app.session.doc.clone();
    let history = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"dialog:quick_mates"}})).unwrap();
    h.frames_after_preview(3);
    assert!(!h.app.preview.active);
    let mate = format!("dialog:{}:{}", tr!("constrain.type"), label(Constraint::Mate));
    h.step(&json!({"click":{"handle":mate}})).unwrap();
    h.frames_after_preview(3);
    assert!(h.app.preview.placed.is_some());
    let top = face(&h.app, Vec3::new(35.0, 45.0, 70.0));
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![top];
    h.frames_after_preview(3);
    assert!(!h.app.preview.active);
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    h.step(&json!({"click":{"handle":mate}})).unwrap();
    h.frames_after_preview(3);
    assert!(h.app.preview.placed.is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames_after_preview(3);
    assert!(h.app.dialog.is_none() && !h.app.preview.active);
    assert_eq!(h.app.session.doc, before);
    assert_eq!(h.app.session.undo.len(), history);
}

#[test]
fn quick_mates_defaults_off_and_persists_independently_of_dialog_values() {
    for saved in [json!({}), json!({"constrain_quick_mates":"yes"})] {
        assert!(!crate::prefs::lenient(&saved).constrain_quick_mates);
    }
    let mut app = plate_and_block();
    let mut restored = plate_and_block();
    for on in [true, false] {
        app.preferences.constrain_quick_mates = on;
        restored.load_prefs(&app.prefs());
        assert_eq!(restored.preferences.constrain_quick_mates, on);
        assert!(!restored.preferences.remember_dialog_values);
    }
}

fn choose_button(h: &mut crate::scenario::Harness, rule: Constraint) {
    let button = format!("dialog:{}:{}", tr!("constrain.type"), label(rule));
    h.step(&json!({"click": {"handle": button}})).unwrap();
    h.frames_after_preview(3);
    assert_eq!(form(&mut h.app).rule, Some(rule));
}

/// The remembered angle comes from an accepted rule, not a preview, a failed edit or a
/// cancelled one. A successful intervening Distance must not substitute its length.
#[test]
fn rule_buttons_remember_only_an_applied_angle() {
    for remember in [false, true] {
        let mut h = crate::scenario::Harness::new();
        *h.app = plate_and_block();
        h.app.preferences.constrain_quick_mates = true;
        h.app.preferences.remember_dialog_values = remember;
        picked(&mut h.app);
        h.frames(3);
        choose_button(&mut h, Constraint::Angle);
        assert_eq!(form(&mut h.app).angle, "90 deg");
        form(&mut h.app).angle = "37.25 deg".into();
        h.frames_after_preview(3);
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        h.settle();
        let j = h.app.session.doc.assembly.joints.first().expect("the angle was accepted");
        assert_eq!(j.constraint, Some(Constraint::Angle));
        assert!((j.angle.to_degrees() - 37.25).abs() < 1e-7);
        h.app.run("edit.undo", json!({})).unwrap();
        picked(&mut h.app);
        h.frames(3);
        assert!(!h.app.preview.active);
        choose_button(&mut h, Constraint::Angle);
        let expected = if remember { "37.25 deg" } else { "90 deg" };
        assert_eq!(form(&mut h.app).angle, expected);
        form(&mut h.app).angle = "11 deg".into();
        choose_button(&mut h, Constraint::Distance);
        form(&mut h.app).offset = "3 mm".into();
        h.frames_after_preview(3);
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.assembly.joints[0].constraint, Some(Constraint::Distance));
        h.app.run("edit.undo", json!({})).unwrap();
        picked(&mut h.app);
        h.frames(3);
        choose_button(&mut h, Constraint::Distance);
        assert_eq!(form(&mut h.app).offset, if remember { "3 mm" } else { "0 mm" });
        choose_button(&mut h, Constraint::Angle);
        assert_eq!(form(&mut h.app).angle, expected);
        form(&mut h.app).angle = "invalid(".into();
        h.frames_after_preview(3);
        assert!(h.app.preview.error.is_some() || !h.app.preview.active);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        picked(&mut h.app);
        h.frames(3);
        choose_button(&mut h, Constraint::Angle);
        assert_eq!(form(&mut h.app).angle, expected);
    }
}

#[test]
fn rule_buttons_keep_the_angle_when_a_point_is_replaced_by_a_plane() {
    let mut app = plate_and_block();
    app.preferences.remember_dialog_values = true;
    app.preferences.constrain_quick_mates = true;
    let mut f = start_form(&app.session.doc);
    f.recalled = Some(Recalled { rule: Constraint::Distance, offset: None, angle: Some("37.25 deg".into()) });
    let point = Constraint::fitting(RefShape::Plane, RefShape::Point);
    assert!(!point.contains(&Constraint::Angle));
    offer_recalled(&app, &mut f, &point);
    assert_eq!(f.rule, Some(Constraint::Distance));
    let planes = Constraint::fitting(RefShape::Plane, RefShape::Plane);
    assert!(planes.contains(&Constraint::Angle));
    offer_recalled(&app, &mut f, &planes);
    assert_eq!(f.angle, "37.25 deg");
    f.angle = "18 deg".into();
    offer_recalled(&app, &mut f, &planes);
    assert_eq!(f.angle, "18 deg", "leave an edit alone");
}

#[test]
fn rule_buttons_distinguish_copies_of_the_same_subassembly() {
    let mut h = crate::scenario::Harness::new();
    let mut s = solidcraft_engine_app::session();
    for (id, params) in [
        ("component.create", json!({"name":"Board","parent":"root"})),
        ("component.create", json!({"name":"Pin","parent":"Board"})),
        ("solid.box", json!({"length":10,"width":10,"height":10})),
        ("component.activate", json!({"component":"root"})),
        ("occurrence.copy", json!({"component":"Board","translate":[100,0,0]})),
    ] {
        s.execute(id, &params).unwrap();
    }
    *h.app = SolveApp::new(s, Services::default());
    h.app.preferences.constrain_quick_mates = true;
    h.app.start("assembly.constraint.create");
    let mut d = h.app.dialog.take().unwrap();
    for (i, p) in [Vec3::new(5.0, 5.0, 10.0), Vec3::new(105.0, 5.0, 0.0)].into_iter().enumerate() {
        d.active = i;
        d.pick(&h.app.session, face(&h.app, p));
    }
    let [(_, a), (_, b)] = picks(&h.app, &d.inputs).unwrap();
    assert_eq!(part_of(&a), part_of(&b));
    assert_ne!(a.param["path"], b.param["path"]);
    h.app.dialog = Some(d);
    h.frames_after_preview(3);
    assert!(!h.app.preview.active);
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    choose_button(&mut h, Constraint::Mate);
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].1["a"]["path"], a.param["path"]);
    assert_eq!(cmds[0].1["b"]["path"], b.param["path"]);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.settle();
    assert!(h.app.session.doc.assembly.joints.is_empty());
}

/// Pick a centre offered by the face on either side of a plate. Use the same woken
/// points, placement and outward normals as Joint, including a second, displaced part.
#[test]
fn rule_buttons_pick_hole_centres_on_either_side() {
    use solidcraft_engine::geom::Vec3Geom as _;
    for (z, normal) in [(0.0, -1.0), (10.0, 1.0)] {
        let mut h = crate::scenario::Harness::new();
        let mut s = solidcraft_engine_app::session();
        for (name, x) in [("Base", 0), ("Slide", 60)] {
            s.execute("component.create", &json!({"name":name})).unwrap();
            s.execute("solid.box", &json!({"length":40, "width":40, "height":10, "corner":[x,0,0]})).unwrap();
            s.execute("solid.cylinder", &json!({"radius":4,"height":12,"base":[x+15,20,-1],"axis":[0,0,1],"operation":"cut"})).unwrap();
            s.execute("component.activate", &json!({"component":"root"})).unwrap();
        }
        s.execute("occurrence.ground", &json!({"occurrence":"Base:1","grounded":true})).unwrap();
        *h.app = SolveApp::new(s, Services::default());
        h.app.preferences.constrain_quick_mates = true;
        h.app.start("assembly.constraint.create");
        for (side, x) in [0.0, 60.0].into_iter().enumerate() {
            let app = &mut h.app;
            let p = Vec3::new(x + 15.0, 20.0, z);
            let flat = face(app, Vec3::new(x + 3.0, 3.0, z));
            let Sel::Face { ref body, .. } = flat else { panic!("expected a face") };
            let body = body.clone();
            let points = solidcraft_engine::snap::snap_points(&app.session, &flat);
            app.viewport.woken = crate::snap_wake::Woken { item: Some(flat), points, revision: app.session.revision, ..Default::default() };
            app.dialog.as_mut().unwrap().active = side;
            let centre = Sel::Vertex { body: body.clone(), point: p };
            crate::viewport::dialog_pick(app, &crate::viewport::Hit::Vertex { body, point: p }, centre.clone());
            let d = app.dialog.as_ref().unwrap();
            let snap = snap_in(app, &d.inputs[side], &centre).unwrap();
            assert_eq!(snap.kind, SnapKind::CircleCenter);
            assert!((snap.z.z - normal).abs() < 1e-9 && snap.at.distance(p) < 1e-7);
        }
        h.frames(3);
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
        choose_button(&mut h, Constraint::Concentric);
        let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let params = &cmds[0].1;
        for side in ["a", "b"] {
            assert!(params[side]["circle"].is_array(), "{params}");
        }
        assert_ne!(params["a"]["occurrence"], params["b"]["occurrence"]);
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.assembly.joints[0].constraint, Some(Constraint::Concentric));
        let transform = joints::occurrence_world(&h.app.session.doc, occ(&h.app, "Slide:1"));
        let p = solidcraft_engine::doc::apply_point(&transform, Vec3::new(75.0, 20.0, z));
        assert!((p.x - 15.0).abs() < 1e-5 && (p.y - 20.0).abs() < 1e-5, "{p:?}");
    }
}

/// Existing constraints retain their stored origins and use the normal edit path.
#[test]
fn rule_buttons_do_not_turn_an_edit_into_another_constraint() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    h.app.preferences.constrain_quick_mates = true;
    picked(&mut h.app);
    h.frames(3);
    choose_button(&mut h, Constraint::Distance);
    form(&mut h.app).offset = "6 mm".into();
    h.frames_after_preview(3);
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.settle();
    let old = h.app.session.doc.assembly.joints[0].clone();
    h.app.dialog = edit_constraint(&h.app, old.id);
    h.frames_after_preview(3);
    assert!(crate::scenario::handle_at("dialog:quick_mates").is_none());
    assert_eq!(form(&mut h.app).rule, Some(Constraint::Distance));
    form(&mut h.app).offset = "12 mm".into();
    h.frames_after_preview(3);
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "assembly.constraint.edit");
    assert_eq!(cmds[0].1["constraint"], old.id);
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.settle();
    let [edited] = h.app.session.doc.assembly.joints.as_slice() else { panic!("expected a single edited constraint") };
    assert_eq!(edited.id, old.id);
    assert_eq!((&edited.a, &edited.b), (&old.a, &old.b));
    assert!((edited.offset - 12.0).abs() < 1e-8);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.assembly.joints[0], old);
}

/// A rule choice must be reachable on a small screen. On a new pair, opening the
/// buttons must not leave the Type menu's automatic placement active.
#[test]
fn rule_buttons_are_reachable_in_a_small_window() {
    for (width, height) in [(1280, 720), (900, 600)] {
        let mut h = crate::scenario::Harness::new();
        *h.app = plate_and_block();
        h.call("ui.resize", json!({"width":width,"height":height}));
        picked(&mut h.app);
        h.frames_after_preview(4);
        h.step(&json!({"click":{"handle":"dialog:quick_mates"}})).unwrap();
        h.frames_after_preview(4);
        assert!(!h.app.preview.active);
        choose_button(&mut h, Constraint::Angle);
        form(&mut h.app).angle = "37.25 deg".into();
        h.frames_after_preview(4);
        let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(cmds[0].1["angle"], "37.25 deg");
        choose_button(&mut h, Constraint::Mate);
        assert!(h.app.preview.placed.is_some());
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.assembly.joints.len(), 1);
    }
}

/// The Mate has its own centre-to-centre option: it is shown for a mate between two planar faces,
/// off by default, and what it says goes to the command and stays on the mate; no other rule and
/// no other reference has one (#14939).
#[test]
fn a_mate_has_a_centre_to_centre_option() {
    let mut app = plate_and_block();
    picked(&mut app);
    let (text, _) = shown(&mut app);
    let option = tr!("constrain.center_faces");
    assert!(text.iter().any(|t| t == option), "{text:?}");
    let d = app.dialog.as_ref().unwrap();
    let c = apply_commands(&app, d).unwrap();
    assert_eq!(c[0].1["center_faces"].as_bool(), Some(false), "{}", c[0].1);
    // On: the command is told, and the mate keeps the option.
    form(&mut app).center_faces = true;
    let d = app.dialog.as_ref().unwrap();
    let c = apply_commands(&app, d).unwrap();
    assert_eq!((c[0].0.as_str(), c[0].1["center_faces"].as_bool()), ("assembly.constraint.create", Some(true)), "{}", c[0].1);
    for (id, p) in c {
        app.run(&id, p).unwrap();
    }
    let j = app.session.doc.assembly.joints.first().unwrap();
    assert!(j.center_faces, "the mate keeps its option: {j:?}");
    // Another rule has no such option to show.
    let mut app = plate_and_block();
    picked(&mut app);
    form(&mut app).rule = Some(Constraint::Distance);
    let (text, _) = shown(&mut app);
    assert!(!text.iter().any(|t| t == option), "{text:?}");
    // Neither has a mate to a datum plane: the option is not shown, and none is sent.
    let mut app = plate_and_block();
    app.start("assembly.constraint.create");
    let mut d = app.dialog.take().unwrap();
    d.active = 0;
    d.pick(&app.session, Sel::Plane { name: "Plate:1/XY".into(), feature: None });
    d.active = 1;
    let pick = face(&app, Vec3::new(31.0, 41.0, 50.0));
    d.pick(&app.session, pick);
    app.dialog = Some(d);
    let (text, _) = shown(&mut app);
    assert_eq!(form(&mut app).rule, Some(Constraint::Mate), "{text:?}");
    assert!(text.iter().any(|t| t == label(Constraint::Mate)), "{text:?}");
    assert!(!text.iter().any(|t| t == option), "{text:?}");
    let d = app.dialog.as_ref().unwrap();
    let c = apply_commands(&app, d).unwrap();
    assert_eq!(c[0].1["type"], "mate", "{}", c[0].1);
    assert!(c[0].1.get("center_faces").is_none(), "{}", c[0].1);
}

/// The status line reads the preview's reply while a rule is previewed, and the saved design
/// otherwise; it is drawn inside the dialog.
#[test]
fn the_status_line_reads_the_preview() {
    let mut app = plate_and_block();
    picked(&mut app);
    let block = occ(&app, "Block:1");
    app.preview.placed = Some(json!({"dof": [{"occurrence": block, "dof": 3}], "conflicts": []}));
    let (text, out) = shown(&mut app);
    let want = tr!("constrain.dof", part = "Block:1", count = "3");
    assert!(text.contains(&want), "{text:?}");
    let line = crate::test_support::text_shapes(&out).find(|t| t.galley.text() == want).unwrap();
    let at = line.galley.rect.translate(line.pos.to_vec2());
    let dialog = app.viewport.dialog_rect.expect("dialog bounds");
    assert!(dialog.contains_rect(at), "the status line at {at:?} is outside the dialog {dialog:?}");
    // Nothing previewed: the saved design, where the block is free.
    app.preview.placed = None;
    let (text, _) = shown(&mut app);
    let free = tr!("constrain.dof", part = "Block:1", count = "6");
    assert!(text.contains(&free), "{text:?}");
    // A conflict names the other constraint.
    app.preview.placed = Some(json!({"dof": [], "conflicts": [{"joint": 999, "name": "Other", "why": "off"}]}));
    let (text, _) = shown(&mut app);
    assert!(!text.iter().any(|t| t.contains("Other")), "a conflict of another part's joint is not this part's: {text:?}");
}

/// The constraints between the two parts are listed (a long name keeps its buttons in the
/// panel), and Edit loads one: OK then changes it through assembly.constraint.edit.
#[test]
fn a_listed_constraint_loads_for_editing() {
    let mut app = plate_and_block();
    let p = json!({"type": "mate", "a": {"occurrence": "Plate:1", "face": [5, 5, 10]}, "b": {"occurrence": "Block:1", "face": [31, 41, 50]},
        "name": "A constraint with a long name between the plate and the block"});
    app.run("assembly.constraint.create", p).unwrap();
    let id = app.session.doc.assembly.joints.first().unwrap().id;
    app.start("assembly.constraint.create");
    let (plate, block) = (occ(&app, "Plate:1"), occ(&app, "Block:1"));
    form(&mut app).pair = Some((plate, block));
    let (text, out) = shown(&mut app);
    assert!(text.iter().any(|t| t.starts_with("A constraint with a long name")), "{text:?}");
    // The list counts its rules.
    assert!(text.iter().any(|t| t == "1"), "no count on the list's heading: {text:?}");
    let dialog = app.viewport.dialog_rect.expect("dialog bounds");
    let delete = crate::test_support::text_shapes(&out).find(|t| t.galley.text() == solidcraft_ui_text::tr_label("Delete")).unwrap();
    assert!(!delete.galley.elided, "Delete is cut off");
    assert!(dialog.contains_rect(delete.galley.rect.translate(delete.pos.to_vec2())), "Delete is outside the dialog");
    // Edit loads it: its references are the picks, and OK changes it.
    let mut d = app.dialog.take().unwrap();
    let mut active = d.active;
    if let Kind::Assembly(Asm::Constrain(f)) = &mut d.kind {
        load(&app, f, &mut d.inputs, &mut active, id);
        f.rule = Some(Constraint::Distance);
        f.offset = "15 mm".into();
    }
    app.dialog = Some(d);
    let d = app.dialog.as_ref().unwrap();
    let c = apply_commands(&app, d).unwrap();
    assert_eq!(c[0].0, "assembly.constraint.edit", "{c:?}");
    assert_eq!((c[0].1["constraint"].clone(), c[0].1["type"].clone(), c[0].1["offset"].clone()), (json!(id), json!("distance"), json!("15 mm")));
    for (cmd, p) in c {
        app.run(&cmd, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.first().and_then(|j| j.constraint), Some(Constraint::Distance));
}

/// Picking something else after loading a constraint makes a new rule, not a change.
#[test]
fn a_new_pick_after_loading_makes_a_new_rule() {
    let mut app = plate_and_block();
    let p = json!({"type": "mate", "a": {"occurrence": "Plate:1", "face": [5, 5, 10]}, "b": {"occurrence": "Block:1", "face": [31, 41, 50]}});
    app.run("assembly.constraint.create", p).unwrap();
    let id = app.session.doc.assembly.joints.first().unwrap().id;
    app.start("assembly.constraint.create");
    let mut d = app.dialog.take().unwrap();
    let mut active = d.active;
    if let Kind::Assembly(Asm::Constrain(f)) = &mut d.kind {
        load(&app, f, &mut d.inputs, &mut active, id);
    }
    // The block's side face instead of its bottom (the block now sits on the plate).
    d.active = 1;
    let pick = face(&app, Vec3::new(50.0, 50.0, 20.0));
    d.pick(&app.session, pick);
    app.dialog = Some(d);
    let d = app.dialog.as_ref().unwrap();
    let c = apply_commands(&app, d).unwrap();
    assert_eq!(c[0].0, "assembly.constraint.create", "{c:?}");
}

/// #32769: a wrong turn into Joint should cost no extra picks on the way to Constrain.
#[test]
fn cancelling_joint_returns_the_preselection_to_constrain() {
    for cancel in [json!({"key":"Escape"}), json!({"click":{"handle":"dialog:Cancel"}})] {
        let mut h = crate::scenario::Harness::new();
        *h.app = plate_and_block();
        h.app.home.open = false;
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.frames(3);
        h.step(&json!({"click":{"world":[70,35,10]}})).unwrap();
        h.frames(30);
        h.step(&json!({"click":{"world":[43,51,70]},"ctrl":true})).unwrap();
        let picks = h.app.session.selection.clone();
        assert!(matches!(picks.as_slice(), [Sel::Face { body: a, .. }, Sel::Face { body: b, .. }] if a != b), "{picks:?}");
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        h.app.start("joint.create");
        h.frames(3);
        assert!(!h.app.session.has_selection(), "Joint owns the picks while open");
        let joint = h.app.dialog.as_mut().unwrap();
        assert_eq!(joint.inputs[0].items, picks[..1]);
        assert_eq!(joint.inputs[1].items, picks[1..]);
        // The user can change the dialog's inputs before abandoning it.
        joint.inputs[0].items.clear();
        h.frames(3);
        let revision = h.app.session.revision;
        h.step(&cancel).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "{cancel}");
        assert_eq!(h.app.session.selection, picks, "{cancel}");
        assert_eq!(h.app.highlighted(), picks, "{cancel}");
        assert_eq!(h.app.session.revision, revision, "{cancel}");
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
        h.app.start("assembly.constraint.create");
        let constrain = h.app.dialog.as_ref().unwrap();
        assert_eq!(constrain.inputs[0].items, picks[..1]);
        assert_eq!(constrain.inputs[1].items, picks[1..]);
    }
}

#[test]
fn cancelled_preselection_respects_new_picks_and_model_changes() {
    let mut app = plate_and_block();
    let plate = face(&app, Vec3::new(5.0, 5.0, 10.0));
    let block = face(&app, Vec3::new(31.0, 41.0, 50.0));
    app.session.selection = vec![plate];
    app.start("joint.create");
    app.session.selection = vec![block.clone()];
    crate::dialogs::cancel(&mut app);
    assert_eq!(app.session.selection, vec![block], "a newer pick wins");
    app.start("joint.create");
    app.session.execute("edit.undo", &json!({})).unwrap();
    assert!(!app.session.has_selection(), "Undo clears the selection");
    crate::dialogs::cancel(&mut app);
    assert!(!app.session.has_selection(), "Cancel must not undo the selection clear from Undo");
}

#[test]
fn cancelled_preselection_stays_cleared_after_a_visibility_history_round_trip() {
    let mut app = plate_and_block();
    let hidden = app.session.visibility.hidden_origin.iter().any(|name| name == "XY");
    app.session.execute("browser.visibility", &json!({"items":["XY"],"visible":hidden})).unwrap();
    let design = app.session.design_token();
    app.session.selection = vec![face(&app, Vec3::new(5.0, 5.0, 10.0))];
    app.start("joint.create");
    app.session.execute("edit.undo", &json!({})).unwrap();
    app.session.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(app.session.design_token(), design);
    crate::dialogs::cancel(&mut app);
    assert!(!app.session.has_selection());
}

#[test]
fn cancelled_preselection_keeps_select_all_as_a_scope() {
    let mut app = plate_and_block();
    // On large assemblies Select All holds a scope instead of listing every body.
    app.session.clear_selection();
    app.session.selection_all_bodies = true;
    app.start("joint.as_built");
    assert!(!app.session.has_selection());
    crate::dialogs::cancel(&mut app);
    assert!(app.session.all_bodies_selected());
}

#[test]
fn cancelling_after_apply_leaves_the_consumed_preselection_cleared() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    h.app.session.selection = vec![face(&h.app, Vec3::new(5.0, 5.0, 10.0)), face(&h.app, Vec3::new(31.0, 41.0, 50.0))];
    h.app.start("assembly.constraint.create");
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Apply"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.assembly.joints.len(), 1);
    assert!(h.app.dialog.is_some());
    h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!(!h.app.session.has_selection());
}

/// Apply runs the rule and keeps the two parts: the picks clear, the first reference is active,
/// the defaults come back (the gap typed for one rule is not the next one's).
#[test]
fn apply_keeps_the_pair_and_starts_the_next_rule_fresh() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    picked(&mut h.app);
    {
        let f = form(&mut h.app);
        f.rule = Some(Constraint::Distance);
        f.offset = "-20 mm".into();
    }
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Apply"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.assembly.joints.first().and_then(|j| j.constraint), Some(Constraint::Distance));
    let d = h.app.dialog.as_ref().expect("the dialog stays open");
    assert!(d.inputs.iter().all(|i| i.items.is_empty()) && d.active == 0, "{:?}", d.inputs);
    let f = form(&mut h.app);
    assert_eq!((f.offset.as_str(), f.rule, f.pair.is_some()), ("0 mm", None, true));
}

/// A datum plane is a reference of its part: a plate's XY plane and the block's bottom name the
/// plate and the block, so the rule made between them is listed and the block's freedom is shown.
#[test]
fn a_datum_reference_names_its_part() {
    let mut app = plate_and_block();
    let p = json!({"type": "mate", "a": {"occurrence": "Plate:1", "plane": "XY"}, "b": {"occurrence": "Block:1", "face": [31, 41, 50]}});
    app.run("assembly.constraint.create", p).unwrap();
    app.start("assembly.constraint.create");
    let mut d = app.dialog.take().unwrap();
    d.active = 0;
    d.pick(&app.session, Sel::Plane { name: "Plate:1/XY".into(), feature: None });
    d.active = 1;
    // The block now stands on the plate's XY plane (z 0 to 20, through the plate): its top, at z 20,
    // is its own face (its bottom lies on the plate's).
    let pick = face(&app, Vec3::new(40.0, 50.0, 20.0));
    d.pick(&app.session, pick);
    app.dialog = Some(d);
    let f = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Assembly(Asm::Constrain(f))) => f.clone(),
        _ => panic!("the Constrain dialog is not open"),
    };
    let r = refs(&app, &f, &app.dialog.as_ref().unwrap().inputs).expect("both references resolve");
    assert_eq!(r.parts, [occ(&app, "Plate:1"), occ(&app, "Block:1")]);
    let (text, _) = shown(&mut app);
    assert!(text.iter().any(|t| t.starts_with("Mate1")), "the rule between them is listed: {text:?}");
    let block = tr!("constrain.dof", part = "Block:1", count = "3");
    assert!(text.contains(&block), "{text:?}");
}

/// A constraint with a point side loads for editing: the point keeps its saved origin (no snap is
/// read back from it), the Type row stays, and Change edits it.
#[test]
fn a_point_side_loads_for_editing() {
    let mut app = plate_and_block();
    let p = json!({"type": "distance", "a": {"occurrence": "Plate:1", "face": [5, 5, 10]},
        "b": {"occurrence": "Block:1", "point": [30, 40, 50]}, "offset": 40});
    app.run("assembly.constraint.create", p).unwrap();
    let id = app.session.doc.assembly.joints.first().unwrap().id;
    app.start("assembly.constraint.create");
    let mut d = app.dialog.take().unwrap();
    let mut active = d.active;
    if let Kind::Assembly(Asm::Constrain(f)) = &mut d.kind {
        load(&app, f, &mut d.inputs, &mut active, id);
        f.offset = "25 mm".into();
    }
    app.dialog = Some(d);
    let (text, _) = shown(&mut app);
    assert!(text.iter().any(|t| t == label(Constraint::Distance)), "the Type row is shown: {text:?}");
    let c = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((c[0].0.as_str(), c[0].1["constraint"].clone(), c[0].1["offset"].clone()), ("assembly.constraint.edit", json!(id), json!("25 mm")));
    for (cmd, p) in c {
        app.run(&cmd, p).unwrap();
    }
    let j = app.session.doc.assembly.joints.first().unwrap();
    assert_eq!((j.constraint, j.offset), (Some(Constraint::Distance), 25.0));
}

/// Editing only a flipped mate's gap leaves the rule's type out, so the part stays turned over;
/// changing the rule names it.
#[test]
fn a_gap_edit_keeps_a_flipped_mate_flipped() {
    let mut app = plate_and_block();
    let p = json!({"type": "mate", "a": {"occurrence": "Plate:1", "face": [5, 5, 10]}, "b": {"occurrence": "Block:1", "face": [31, 41, 50]}, "flip": true});
    app.run("assembly.constraint.create", p).unwrap();
    let j = app.session.doc.assembly.joints.first().unwrap();
    let (id, flipped) = (j.id, j.flip);
    app.start("assembly.constraint.create");
    let mut d = app.dialog.take().unwrap();
    let mut active = d.active;
    if let Kind::Assembly(Asm::Constrain(f)) = &mut d.kind {
        load(&app, f, &mut d.inputs, &mut active, id);
        f.offset = "5 mm".into();
    }
    app.dialog = Some(d);
    let c = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert!(c[0].1.get("type").is_none(), "an unchanged rule is not sent again: {}", c[0].1);
    for (cmd, p) in c {
        app.run(&cmd, p).unwrap();
    }
    let j = app.session.doc.assembly.joints.first().unwrap();
    assert_eq!((j.flip, j.offset), (flipped, 5.0), "still turned over, 5 mm off");
    // Another rule is named.
    form(&mut app).rule = Some(Constraint::Flush);
    let c = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["type"], json!("flush"), "{}", c[0].1);
}

/// A refused Apply keeps both picks and the values typed, with the reason, so one wrong value is
/// corrected without picking again.
#[test]
fn a_refused_apply_keeps_the_picks() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    picked(&mut h.app);
    form(&mut h.app).offset = "no such length".into();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Apply"}})).unwrap();
    h.frames(2);
    assert!(h.app.session.doc.assembly.joints.is_empty());
    let d = h.app.dialog.as_ref().expect("the dialog stays open");
    assert!(d.inputs.iter().all(|i| i.items.len() == 1), "{:?}", d.inputs);
    let f = form(&mut h.app);
    assert_eq!(f.offset, "no such length");
    assert!(f.error.is_some());
}

#[test]
fn center_mode_accepts_a_round_face_and_restores_ordinary_picking_when_switched_off() {
    let mut app = plate_and_block();
    app.run("component.create", json!({"name": "Pin", "grounded": false})).unwrap();
    app.run("solid.cylinder", json!({"radius": 4, "height": 10, "base": [120, 20, 0]})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    let (Asm::Constrain(mut f), mut inputs) = start(&app).unwrap() else { panic!("the Constrain form") };
    let mut active = 0;
    let round = face(&app, Vec3::new(124., 20., 5.));
    inputs[0].items.push(round.clone());
    f.center = true;
    switch_inputs(&app, &mut f, &mut inputs, &mut active, (false, false));
    assert_eq!(inputs.iter().map(|i| i.accept).collect::<Vec<_>>(), [PLANAR_FACES, PLANAR_FACES, SNAPS]);
    for (input, point) in inputs.iter_mut().zip([[0., 20., 5.], [100., 20., 5.], [124., 20., 5.]]) {
        input.items.push(face(&app, Vec3::from(point)));
    }
    let cmds = commands(&app, &f, &inputs).unwrap();
    assert_eq!(cmds[0].0, "joint.create");
    assert_eq!(cmds[0].1["type"], "line_on_plane");
    let pin = occ(&app, "Pin:1");
    assert_eq!(cmds[0].1["b"]["occurrence"], pin);
    let preview = crate::dialogs_assembly::world_preview(&app.session, &cmds, COLORS).unwrap().unwrap();
    let report = preview.placed.expect("the round Center preview reports placement");
    let dof = report["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == pin).unwrap();
    assert_eq!(dof["dof"], 4);
    f.center_pair = true;
    switch_inputs(&app, &mut f, &mut inputs, &mut active, (true, false));
    assert_eq!(inputs.len(), 4);
    assert_eq!(active, 2, "the cylinder is not a planar face");
    assert!(inputs[2].items.is_empty());
    assert!(commands(&app, &f, &inputs).is_err());
    f.center = false;
    switch_inputs(&app, &mut f, &mut inputs, &mut active, (true, true));
    assert_eq!(inputs[0].items.as_slice(), std::slice::from_ref(&round), "the ordinary pick survives the planar modes");
    assert_eq!(inputs.iter().map(|i| (i.label, i.accept)).collect::<Vec<_>>(), [("Reference 1", SNAPS), ("Reference 2", SNAPS)]);
    assert!(active < inputs.len());
    f.center = true;
    f.center_pair = false;
    switch_inputs(&app, &mut f, &mut inputs, &mut active, (false, true));
    assert_eq!(inputs[2].items, [round], "the center-by-reference draft also survives");
}

/// The moving part is the one the engine moves: the second reference, or the first when the rule
/// wants the plane first (a point picked before the plate's face for a distance).
#[test]
fn the_freedom_line_follows_the_moving_part() {
    let r = Refs { shapes: [RefShape::Point, RefShape::Plane], faces: [false, false], parts: [7, 3], params: None };
    assert_eq!(held_and_moving(&r, Some(Constraint::Distance)), (3, 7), "swapped: the point's part moves");
    let r = Refs { shapes: [RefShape::Plane, RefShape::Plane], faces: [true, true], parts: [3, 7], params: None };
    assert_eq!(held_and_moving(&r, Some(Constraint::Mate)), (3, 7));
    assert_eq!(held_and_moving(&r, None), (3, 7));
}

/// Two pins added to `app`, each a 5 mm cylinder 10 mm high on its own part: one standing at
/// (75, 20) on the plate, one above it at z 40. Their side faces fit only the round rules.
fn add_pins(app: &mut SolveApp) {
    let s = &mut app.session;
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    for (name, z) in [("Lower pin", 10), ("Upper pin", 40)] {
        run("component.activate", json!({"component": "root"}));
        run("component.create", json!({ "name": name }));
        run("solid.cylinder", json!({"radius": 5, "height": 10, "base": [75, 20, z]}));
    }
    run("component.activate", json!({"component": "root"}));
}

/// The Constrain dialog with the two pins' side faces picked.
fn pins_picked(app: &mut SolveApp) {
    app.start("assembly.constraint.create");
    pick_again(app, [Vec3::new(80.0, 20.0, 15.0), Vec3::new(80.0, 20.0, 45.0)]);
}

/// Replace both references of the open dialog with the faces at `points`.
fn pick_again(app: &mut SolveApp, points: [Vec3; 2]) {
    let mut d = app.dialog.take().unwrap();
    for (i, p) in points.into_iter().enumerate() {
        d.active = i;
        d.inputs[i].items.clear();
        let pick = face(app, p);
        d.pick(&app.session, pick);
    }
    app.dialog = Some(d);
}

/// A Distance applied with Apply, then the window closed. With Remember command dialog values on,
/// the next Constrain on two faces offers Distance with its 15 mm, but not Flip, which belonged to
/// the faces picked before (#27345). With the preference off, it offers Mate at 0 mm, as before.
#[test]
fn a_new_constrain_offers_the_last_rule_applied_when_remembering_values() {
    for remember in [true, false] {
        let mut h = crate::scenario::Harness::new();
        *h.app = plate_and_block();
        h.app.preferences.remember_dialog_values = remember;
        picked(&mut h.app);
        {
            let f = form(&mut h.app);
            f.rule = Some(Constraint::Distance);
            f.offset = "15 mm".into();
            f.flip = true;
        }
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:Apply"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.assembly.joints.first().and_then(|j| j.constraint), Some(Constraint::Distance));
        // The next rule in the same window: nothing is picked yet, so no rule is chosen.
        assert_eq!(form(&mut h.app).rule, None, "remember {remember}");
        h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none());

        picked(&mut h.app);
        shown(&mut h.app);
        let want = if remember { (Some(Constraint::Distance), "15 mm") } else { (Some(Constraint::Mate), "0 mm") };
        let f = form(&mut h.app);
        assert_eq!((f.rule, f.offset.as_str(), f.flip), (want.0, want.1, false), "remember {remember}");
        let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let rule = want.0.map(Constraint::name);
        assert_eq!((c[0].1["type"].as_str(), c[0].1["offset"].as_str(), c[0].1.get("flip")), (rule, Some(want.1), None), "{}", c[0].1);
    }
}

/// The plate and the block in a design whose unit is `units`.
fn plate_and_block_in(units: &str) -> SolveApp {
    let mut app = plate_and_block();
    app.run("document.units", json!({ "units": units })).unwrap();
    app
}

/// The Offset starts at 0 in the design's unit, in a new dialog and after Apply, and a bare number
/// typed there is in that unit, by OK and by Apply (#32639).
#[test]
fn a_new_offset_is_in_the_designs_unit() {
    for (units, zero, mm) in [("mm", "0 mm", 2.0), ("in", "0 in", 50.8)] {
        for button in ["dialog:OK", "dialog:Apply"] {
            let mut h = crate::scenario::Harness::new();
            *h.app = plate_and_block_in(units);
            picked(&mut h.app);
            assert_eq!(form(&mut h.app).offset, zero);
            form(&mut h.app).rule = Some(Constraint::Distance);
            form(&mut h.app).offset = "2".into();
            h.frames(3);
            h.step(&json!({"click": {"handle": button}})).unwrap();
            h.frames(2);
            let j = h.app.session.doc.assembly.joints.first().expect("the constraint is made");
            assert!((j.offset - mm).abs() < 1e-9, "{button} in {units}: {} mm", j.offset);
            if button == "dialog:Apply" {
                assert_eq!(form(&mut h.app).offset, zero, "the next rule");
            }
        }
    }
}

/// A listed constraint's offset shows in the design's unit, and OK with it unchanged keeps the
/// exact value, also one that inches would round. An expression shows and stays as typed; a
/// tangent's gap, which the engine keeps as text in mm, shows in the design's unit too (#32639).
#[test]
fn a_loaded_offset_shows_in_the_designs_unit_and_keeps_its_value() {
    let third = 100.0 / 3.0;
    for (units, offset, text) in [
        ("in", json!(12.7), "0.5 in"),
        ("in", json!(third), "1.31233595801 in"),
        ("mm", json!(12.7), "12.7 mm"),
        ("mm", json!(third), "33.3333333333 mm"),
        ("in", json!("gap + 1 mm"), "gap + 1 mm"),
    ] {
        let mut app = plate_and_block_in(units);
        app.run("parameters.add", json!({"name": "gap", "expression": "4 mm"})).unwrap();
        let p = json!({"type": "distance", "a": {"occurrence": "Plate:1", "face": [5, 5, 10]}, "b": {"occurrence": "Block:1", "face": [31, 41, 50]}, "offset": offset});
        app.run("assembly.constraint.create", p).unwrap();
        let before = app.session.doc.assembly.joints.first().unwrap().clone();
        app.dialog = edit_constraint(&app, before.id);
        assert_eq!(form(&mut app).offset, text);
        for (id, p) in apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap() {
            app.run(&id, p).unwrap();
        }
        let after = app.session.doc.assembly.joints.first().unwrap();
        assert_eq!((after.offset, &after.exprs.offset), (before.offset, &before.exprs.offset), "{text}");
    }

    let mut app = plate_and_block();
    add_pins(&mut app);
    app.run("document.units", json!({"units": "in"})).unwrap();
    app.start("assembly.constraint.create");
    pick_again(&mut app, [Vec3::new(5.0, 5.0, 10.0), Vec3::new(80.0, 20.0, 45.0)]);
    form(&mut app).rule = Some(Constraint::Tangent);
    form(&mut app).offset = "12.7 mm".into();
    for (id, p) in apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap() {
        app.run(&id, p).unwrap();
    }
    let before = app.session.doc.assembly.joints.first().unwrap().clone();
    assert_eq!((before.offset, before.exprs.offset.as_deref()), (17.7, Some("12.7 mm")), "the gap and the 5 mm radius");
    app.dialog = edit_constraint(&app, before.id);
    assert_eq!(form(&mut app).offset, "0.5 in");
    for (id, p) in apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap() {
        app.run(&id, p).unwrap();
    }
    let after = app.session.doc.assembly.joints.first().unwrap();
    assert_eq!((after.offset, &after.exprs.offset), (before.offset, &before.exprs.offset));
}

/// A remembered offset keeps its length when the design's unit changes before the next Constrain,
/// and shows in the new unit; with the same unit it comes back as typed. A rule that has no offset
/// to recall leaves the Offset at 0 in the new unit (#32639).
#[test]
fn a_remembered_offset_follows_a_changed_design_unit() {
    for (rule, typed, units, want) in [
        (Constraint::Distance, "2", "mm", "50.8 mm"),
        (Constraint::Distance, "12.7 mm", "in", "12.7 mm"),
        (Constraint::Mate, "0 in", "mm", "0 mm"),
        (Constraint::Distance, "gap", "mm", "gap"),
        (Constraint::Parallel, "0 in", "mm", "0 mm"),
    ] {
        let mut app = plate_and_block_in("in");
        app.run("parameters.add", json!({"name": "gap", "expression": "4 mm"})).unwrap();
        app.preferences.remember_dialog_values = true;
        picked(&mut app);
        form(&mut app).rule = Some(rule);
        form(&mut app).offset = typed.into();
        let d = app.dialog.take().unwrap();
        crate::dialogs::remember(&mut app, &d);
        app.run("document.units", json!({ "units": units })).unwrap();
        picked(&mut app);
        shown(&mut app);
        let f = form(&mut app);
        assert_eq!((f.rule, f.offset.as_str()), (Some(rule), want), "{typed} in inches, then {units}");
    }
}

/// A Distance applied with OK is remembered too, but two pins do not fit it: the next Constrain
/// on them offers the round rule it always offers first, Concentric, with no distance (#27345).
/// Concentric was only the likeliest rule, so when two faces replace the picks in the same window,
/// it offers Distance again. A rule chosen in the Type row stays when the picks change.
#[test]
fn a_remembered_rule_that_does_not_fit_the_picks_leaves_the_usual_rule() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    add_pins(&mut h.app);
    h.app.preferences.remember_dialog_values = true;
    picked(&mut h.app);
    {
        let f = form(&mut h.app);
        f.rule = Some(Constraint::Distance);
        f.offset = "15 mm".into();
    }
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.assembly.joints.first().and_then(|j| j.constraint), Some(Constraint::Distance));

    pins_picked(&mut h.app);
    shown(&mut h.app);
    let f = form(&mut h.app);
    assert_eq!((f.rule, f.offset.as_str()), (Some(Constraint::Concentric), "0 mm"));
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["type"].as_str(), Some("concentric"), "{}", c[0].1);

    let faces = [Vec3::new(5.0, 5.0, 10.0), Vec3::new(31.0, 41.0, 50.0)];
    pick_again(&mut h.app, faces);
    shown(&mut h.app);
    let f = form(&mut h.app);
    assert_eq!((f.rule, f.offset.as_str()), (Some(Constraint::Distance), "15 mm"));
    // Flush chosen in the Type row, then other faces picked: Flush stays.
    form(&mut h.app).rule = Some(Constraint::Flush);
    shown(&mut h.app);
    pick_again(&mut h.app, [Vec3::new(95.0, 95.0, 10.0), Vec3::new(49.0, 59.0, 50.0)]);
    shown(&mut h.app);
    assert_eq!(form(&mut h.app).rule, Some(Constraint::Flush));
}

/// Picking a 180° semicircular slot arc (on a blind slot floor, where the floor face normal points
/// opposite the cylinder end axis) and a round hole in the Constrain dialog offers Concentric and
/// applies cleanly without falling back to a static Point (#30846).
#[test]
fn concentric_between_blind_slot_arc_and_round_hole_succeeds_in_dialog() {
    let mut s = solidcraft_engine_app::session();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("component.create", json!({"name": "Pegboard"}));
    run("solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [0, 0, 20]}));
    run("solid.cylinder", json!({"base": [30, 30, 19], "axis": [0, 0, 1], "radius": 4, "height": 7, "operation": "cut"}));
    run("component.activate", json!({"component": "root"}));
    run("occurrence.ground", json!({"occurrence": "Pegboard:1", "grounded": true}));

    run("component.create", json!({"name": "Lower"}));
    run("solid.box", json!({"length": 60, "width": 60, "height": 10, "corner": [50, 20, 0]}));
    run("sketch.create", json!({"plane": {"face": [51, 21, 10]}}));
    run("sketch.slot.center_to_center", json!({"p0": [80, 40], "p1": [80, 50], "width": 8}));
    run("sketch.finish", json!({}));
    run("solid.extrude", json!({"distance": 4, "direction": "negative", "operation": "cut"}));
    run("component.activate", json!({"component": "root"}));

    let mut app = SolveApp::new(s, Services::default());
    let round_edge_at = |app: &SolveApp, centre: Vec3| -> Sel {
        let st = app.session.world_state().unwrap();
        for b in &st.bodies {
            let m = b.mesh();
            for (i, e) in m.edges.iter().enumerate() {
                if let Some(ec) = solidcraft_engine::kernel::edge_circle(&b.body, i)
                    && (ec.center.x - centre.x).abs() < 1e-4
                    && (ec.center.y - centre.y).abs() < 1e-4
                    && (ec.center.z - centre.z).abs() < 1e-4
                {
                    let pt = e.get(e.len() / 2).copied().unwrap_or(ec.start);
                    return Sel::Edge { body: b.name.clone(), index: i, point: pt };
                }
            }
        }
        panic!("no circular edge centred at {centre:?}");
    };

    let slot_arc = round_edge_at(&app, Vec3::new(80.0, 50.0, 6.0));
    let hole_rim = round_edge_at(&app, Vec3::new(30.0, 30.0, 25.0));

    app.start("assembly.constraint.create");
    let mut d = app.dialog.take().unwrap();
    d.active = 0;
    d.pick(&app.session, slot_arc);
    d.active = 1;
    d.pick(&app.session, hole_rim);
    app.dialog = Some(d);
    shown(&mut app);
    assert_eq!(form(&mut app).rule, Some(Constraint::Concentric));

    let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "assembly.constraint.create");
    assert_eq!(cmds[0].1["type"], json!("concentric"));
    for (id, p) in cmds {
        app.run(&id, p).unwrap();
    }
    assert_eq!(app.session.doc.assembly.joints.len(), 1);
    assert_eq!(app.session.doc.assembly.joints[0].constraint, Some(Constraint::Concentric));
    let lower_occ = occ(&app, "Lower:1");
    let t = joints::occurrence_world(&app.session.doc, lower_occ);
    let aligned = solidcraft_engine::doc::apply_point(&t, Vec3::new(80.0, 50.0, 6.0));
    assert!((aligned.x - 30.0).abs() < 1e-5 && (aligned.y - 30.0).abs() < 1e-5, "{aligned:?}");

    // Straight-edge midpoint offered from a vertical face keeps picked_snap's +Z in Constrain
    // (face_tied only applies to circle-centre picks).
    let mut app_mid = plate_and_block();
    app_mid.start("assembly.constraint.create");
    let mut d = app_mid.dialog.take().unwrap();
    let mid_sel = Sel::Vertex { body: "Plate:1".into(), point: Vec3::new(100.0, 20.0, 5.0) };
    d.inputs[0].items.push(mid_sel.clone());
    d.inputs[0].from_face.push((
        mid_sel.clone(),
        solidcraft_engine::snap::SnapKind::Middle,
        solidcraft_engine::snap::SnapSource {
            face: Some(Vec3::new(100.0, 20.0, 5.0)),
            normal: Some(Vec3::X),
            edge: Some(Vec3::new(100.0, 20.0, 5.0)),
            slot_faces: None,
        },
    ));
    let other_face = face(&app_mid, Vec3::new(10.0, 20.0, 10.0));
    d.inputs[1].items.push(other_face);
    let [(s0, snap0), _] = picks(&app_mid, &d.inputs).expect("midpoint pick resolves");
    assert_eq!(s0, mid_sel);
    assert!(snap0.z.x.abs() < 1e-6 && snap0.z.y.abs() < 1e-6 && (snap0.z.z - 1.0).abs() < 1e-6, "expected +Z, got {:?}", snap0.z);

    // A pointed cone picked near its apex shows its base rim (matching the engine), never the apex.
    let mut cone_s = solidcraft_engine_app::session();
    cone_s.execute("solid.cone", &json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "top_radius": 0, "height": 20})).unwrap();
    let st = cone_s.model.state();
    let b = &st.bodies[0];
    let cone_idx = (0..b.body.face_count()).find(|&f| solidcraft_engine::kernel::cone_face(&b.body, f).is_some()).expect("cone face");
    let near_tip = Sel::Face { body: b.name.clone(), index: cone_idx, point: Vec3::new(1.0, 0.0, 18.0) };
    let snap = crate::dialogs_assembly::snap_of(&cone_s, &near_tip).expect("cone snap");
    assert!(snap.at.z.abs() < 1e-5, "pointed cone snap must lie on base rim z=0, got {:?}", snap.at);
}

/// Both picked parts grounded: the dialog says the rule would move neither, as the Joint dialog
/// does, and Unground frees the moving part. The Type row shows each rule with its icon.
#[test]
fn both_parts_grounded_offers_to_unground_the_moving_one() {
    let mut h = crate::scenario::Harness::new();
    *h.app = plate_and_block();
    h.app.run("occurrence.ground", json!({"occurrence": "Block:1", "grounded": true})).unwrap();
    picked(&mut h.app);
    h.frames(3);
    let why = tr!("joint.moves_neither", joint = label(Constraint::Mate), a = "Plate:1", b = "Block:1");
    let (text, _) = shown(&mut h.app);
    assert!(text.contains(&why), "{why:?} not in {text:?}");
    assert!(crate::scenario::rect_of("dialog:dropdown_icon:constraint_mate").is_some(), "the Type row has no rule icon");
    // Under the picks, above the rule's own rows, so it shows without scrolling.
    let line = |t: &str| text.iter().position(|x| x == t);
    assert!(line(&why) < line(tr!("constrain.type")), "the warning is not above Type: {text:?}");
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:constrain_unground"}})).unwrap();
    h.frames(2);
    let block = occ(&h.app, "Block:1");
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == block && !o.grounded), "the block is still grounded");
    let (text, _) = shown(&mut h.app);
    assert!(!text.contains(&why), "the warning stays after Unground: {text:?}");
}

/// With Center on, the dialog makes a Center rule, whatever Type was left at: the grounded warning
/// names Center, not the Mate picked before Center was ticked.
#[test]
fn center_mode_names_the_center_rule() {
    let mut f = ConstrainForm { rule: Some(Constraint::Mate), ..Default::default() };
    assert_eq!(rule_shown(&f), Some(Constraint::Mate));
    f.center = true;
    assert_eq!(rule_shown(&f), Some(Constraint::Center));
    f.rule = None;
    assert_eq!(rule_shown(&f), Some(Constraint::Center), "Center before any Type");
}

/// How free the moving part is shows above the rules between the two parts, not after the last.
#[test]
fn the_freedom_line_is_above_the_rule_list() {
    let mut app = plate_and_block();
    let p = json!({"type": "mate", "a": {"occurrence": "Plate:1", "face": [5, 5, 10]}, "b": {"occurrence": "Block:1", "face": [31, 41, 50]}, "name": "Lid"});
    app.run("assembly.constraint.create", p).unwrap();
    app.start("assembly.constraint.create");
    let pair = (occ(&app, "Plate:1"), occ(&app, "Block:1"));
    form(&mut app).pair = Some(pair);
    let (_, out) = shown(&mut app);
    let top = |start: &str| crate::test_support::text_shapes(&out).find(|t| t.galley.text().starts_with(start)).map(|t| t.pos.y).unwrap();
    let freedom = tr!("constrain.dof", part = "Block:1", count = "3");
    // A section's heading is drawn in capitals.
    let heading = tr!("constrain.between").to_uppercase();
    assert!(top(&freedom) < top(&heading) && top(&heading) < top("Lid ("));
}
