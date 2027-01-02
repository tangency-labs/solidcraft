//! Joints in the browser (#1160): an eye per joint and on the Joints folder hides and shows
//! joint glyphs; Show/Hide in a joint's menu and the V key do the same. Hiding only hides the
//! drawing: the joint still constrains and drives. A hidden joint picked in the browser draws
//! highlighted until the pick goes away.

use cad_values::{Vec2, Vec3};
use egui::pos2;
use serde_json::json;

use crate::context_menu::{self, Target};
use crate::scenario::Harness;
use crate::test_support::click;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::weld_symbol_place::{Resolved, weld_tie};
use solidcraft_engine::kernel::Body;

/// What `joint_glyphs` paints for the design as it stands.
fn joint_shapes(h: &Harness) -> Vec<egui::Shape> {
    let ctx = crate::fonts::test_context();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let cam = h.app.cam;
    let proj = crate::viewport::Proj { cam, vp: cam.view_proj(4.0 / 3.0, 100.0), rect, bounds: None };
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        let painter = ui.painter().clone();
        crate::dialogs_assembly::joint_glyphs(&h.app, &painter, &proj, &crate::dialogs_assembly::world_frames(&h.app.session));
    });
    out.textures_delta.clear();
    out.shapes.into_iter().map(|clipped| clipped.shape).collect()
}

/// How many circles of this radius and rim width are painted.
fn circles(shapes: &[egui::Shape], radius: f32, width: f32) -> usize {
    shapes.iter().filter(|s| matches!(s, egui::Shape::Circle(c) if c.radius == radius && c.stroke.width == width)).count()
}

/// The default style is the ring and axis from before badges: a ring with a dot on the moving
/// joint and a square on the rigid one, whatever Highlight moving joints says. In a badge style a
/// moving joint's badge has the wide rim and a rigid one the thin rim, until Highlight moving
/// joints is off.
#[test]
fn joint_styles_draw_badges_or_the_old_ring_and_axis() {
    let mut h = harness();
    assert_eq!(h.app.preferences.joint_symbols, crate::dialogs_assembly::RING_AND_AXIS);
    for highlight in [true, false] {
        h.app.preferences.highlight_moving_joints = highlight;
        let shapes = joint_shapes(&h);
        assert_eq!(circles(&shapes, 3.5, 1.5), 1, "a dot on the hinge's ring");
        assert_eq!(shapes.iter().filter(|s| matches!(s, egui::Shape::Rect(_))).count(), 1, "a square for the rigid joint");
        assert!(shapes.iter().all(|s| !matches!(s, egui::Shape::Circle(c) if c.radius >= 9.0)), "and no badge");
    }

    h.app.preferences.joint_symbols = 1;
    h.app.preferences.highlight_moving_joints = true;
    let shapes = joint_shapes(&h);
    assert_eq!((circles(&shapes, 13.0, 2.0), circles(&shapes, 13.0, 1.0)), (1, 1), "the hinge glows and the rigid joint is quiet");

    h.app.preferences.highlight_moving_joints = false;
    assert_eq!(circles(&joint_shapes(&h), 13.0, 2.0), 2, "off, both draw alike");

    h.app.preferences.joint_symbols = 6;
    assert_eq!(circles(&joint_shapes(&h), 5.0, 1.5), 2, "dots in place of badges");
}

/// Every joint type draws something, and no two types share a pictogram.
#[test]
fn every_joint_type_has_its_own_symbol() {
    use solidcraft_engine::doc::joints::JointKind;
    let types = crate::dialogs_assembly::TYPES;
    let symbols: Vec<_> = types.iter().map(|t| crate::joint_symbols::symbol(JointKind::parse(t).unwrap())).collect();
    for (i, (name, symbol)) in types.iter().zip(&symbols).enumerate() {
        assert!(symbol.lines.iter().all(|line| line.len() > 1) && !symbol.lines.is_empty(), "{name} draws nothing");
        assert!(symbols.iter().skip(i + 1).all(|other| other != symbol), "{name} shares its symbol");
    }
}

/// Which joints draw bright: those that let their parts move, and once limits stop all a pair's
/// freedom, only the joints with the limits.
#[test]
fn bright_joints_are_the_ones_that_let_their_parts_move() {
    use solidcraft_engine::doc::joints::{Joint, JointKind};
    use std::collections::BTreeMap;
    let h = harness();
    let template = h.app.session.doc.assembly.joints[0].clone();
    let (ground, part, other) = (template.a.occurrence, template.b.occurrence, u64::MAX);
    let joint = |id: u64, kind: JointKind, limits: usize| {
        let mut j: Joint = template.clone();
        (j.id, j.kind, j.suppressed) = (id, kind, false);
        j.limits = vec![Some((-1.0, 1.0)); limits];
        j
    };
    let dof = |n: usize| BTreeMap::from([(ground, 0), (part, n), (other, n + 1)]);
    let bright = |joints: &[Joint], n: usize| crate::joint_symbols::bright_joints(joints, &dof(n), &BTreeMap::new()).into_iter().collect::<Vec<_>>();
    let (one, two) = (joint(1, JointKind::Parallel, 0), joint(2, JointKind::PointOnPlane, 0));

    assert_eq!(bright(&[one.clone(), two.clone()], 1), [1, 2], "a free axis is left: both still glow");
    assert_eq!(bright(&[one.clone(), two.clone(), joint(3, JointKind::PointOnLine, 0)], 0), Vec::<u64>::new(), "fully held: all go quiet");
    assert_eq!(bright(&[one.clone(), two.clone(), joint(3, JointKind::PointOnLine, 1)], 1), [3], "the limit takes the free axis");
    assert_eq!(bright(&[one.clone(), two.clone(), joint(3, JointKind::PointOnLine, 1)], 2), [1, 2, 3], "an axis is left unstopped");
    assert_eq!(bright(&[one.clone(), joint(3, JointKind::PointOnLine, 1)], 0), Vec::<u64>::new(), "a limit doesn't glow on a held part");
    assert_eq!(bright(&[joint(1, JointKind::Rigid, 0)], 1), Vec::<u64>::new(), "a rigid joint moves with its parts, it doesn't move them");

    // A limit on the joint to a third part says nothing about this pair.
    let mut beyond = joint(3, JointKind::Revolute, 1);
    (beyond.a.occurrence, beyond.b.occurrence) = (part, other);
    assert_eq!(bright(&[joint(1, JointKind::Slider, 0), beyond], 1), [1, 3]);

    let mut off = joint(1, JointKind::Slider, 0);
    off.suppressed = true;
    assert_eq!(bright(&[off], 1), Vec::<u64>::new());

    // Parts locked together are quiet however much they move as one in the world.
    let pair = (ground.min(part), ground.max(part));
    let locked = crate::joint_symbols::bright_joints(&[joint(1, JointKind::Slider, 0)], &dof(2), &BTreeMap::from([(pair, 0)]));
    assert!(locked.is_empty(), "the pair's own freedom decides, not the world's");
}

/// A slider that another joint locks goes quiet though both of its parts still ride on a moving
/// axis, as a spindle plate locked to a carriage does: they have freedom in the world, but none
/// against each other.
#[test]
fn parts_locked_together_on_a_moving_axis_go_quiet() {
    let mut h = Harness::new();
    h.app.home.open = false;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30), ("C", 60)], |id, p| h.app.run(id, p).unwrap());
    h.app.run("joint.as_built", json!({"type": "slider", "name": "Axis", "a": "A:1", "b": "B:1", "at": {"point": [30, 10, 5]}})).unwrap();
    h.app.run("joint.as_built", json!({"type": "slider", "name": "Second", "a": "B:1", "b": "C:1", "at": {"point": [60, 10, 5]}})).unwrap();
    h.frames(2);
    let [axis, second] = ["Axis", "Second"].map(|name| id(&h, name));
    let bright = |h: &Harness| crate::joint_symbols::bright(&h.app.session).iter().copied().collect::<Vec<_>>();
    assert_eq!(bright(&h), [axis, second], "each slider moves its part against the other");

    h.app.run("joint.as_built", json!({"type": "rigid", "name": "Lock", "a": "B:1", "b": "C:1", "at": {"point": [60, 10, 2]}})).unwrap();
    h.frames(2);
    let solved = solidcraft_engine::doc::joints::solve(&h.app.session.doc, &h.app.session.model.state());
    let c = occurrence(&h, "C:1");
    assert_eq!(solved.dof.get(&c), Some(&1), "C still rides on the first axis");
    assert_eq!(bright(&h), [axis], "and it is locked to B, so their slider has nothing left to do");
}

/// The answer comes from the solver, and stays until the construction changes.
#[test]
fn the_bright_joints_follow_the_design() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    let bright = |h: &Harness| crate::joint_symbols::bright(&h.app.session).iter().copied().collect::<Vec<_>>();
    assert_eq!(bright(&h), [hinge], "the hinge turns B, and the rigid Glue draws quiet");
    h.app.run("joint.drive", json!({"joint": "Hinge", "value": 30})).unwrap();
    assert_eq!(bright(&h), [hinge], "driving it changes no construction");
    h.app.run("joint.edit", json!({"joint": "Hinge", "suppressed": true})).unwrap();
    assert!(bright(&h).is_empty());
    assert!(crate::joint_symbols::bright(&h.app.session).get(&glue).is_none());
}

/// A limit picks which of a pair's joints draw bright, so setting one changes the bright joints
/// though the construction, and so the solve, stays. Moving the parts keeps the model geometry
/// the solve was made on.
#[test]
fn a_new_limit_changes_the_bright_joints_without_a_new_construction() {
    let mut h = Harness::new();
    h.app.home.open = false;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30)], |id, p| h.app.run(id, p).unwrap());
    h.app.run("joint.as_built", json!({"type": "slider", "name": "Rail", "a": "A:1", "b": "B:1", "at": {"point": [30, 10, 5]}})).unwrap();
    h.app.run("joint.as_built", json!({"type": "cylindrical", "name": "Rod", "a": "A:1", "b": "B:1", "at": {"point": [30, 10, 5]}})).unwrap();
    h.frames(2);
    let [rail, rod] = ["Rail", "Rod"].map(|name| id(&h, name));
    let bright = |h: &Harness| crate::joint_symbols::bright(&h.app.session).iter().copied().collect::<Vec<_>>();
    assert_eq!(bright(&h), [rail, rod], "B slides on both, and nothing stops it");

    let geometry = h.app.session.model.state();
    h.app.run("joint.drive", json!({"joint": "Rail", "value": 5})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&geometry, &h.app.session.model.state()), "moving a part keeps the model geometry");

    h.app.run("joint.limits", json!({"joint": "Rail", "min": -10, "max": 10})).unwrap();
    assert_eq!(bright(&h), [rail], "the rail's limit now shapes the slide, and the rod goes quiet");
    h.app.run("joint.limits", json!({"joint": "Rail"})).unwrap();
    assert_eq!(bright(&h), [rail, rod], "cleared, both are bright again");
}

/// A motion link holds its driven value inside that joint's limits. Pushed against one, the
/// driven joint can't move its parts, so it goes quiet; clearing the limit frees it again. That
/// limit changes how free the parts are, so a new solve finds it.
#[test]
fn a_limit_that_holds_a_linked_joint_changes_how_free_its_parts_are() {
    let mut h = Harness::new();
    h.app.home.open = false;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30), ("C", 60)], |id, p| h.app.run(id, p).unwrap());
    h.app.run("joint.as_built", json!({"type": "slider", "name": "Drive", "a": "A:1", "b": "B:1", "at": {"point": [30, 10, 5]}})).unwrap();
    h.app.run("joint.as_built", json!({"type": "slider", "name": "Follow", "a": "B:1", "b": "C:1", "at": {"point": [60, 10, 5]}})).unwrap();
    h.app.run("joint.motion_link", json!({"a": "Drive", "b": "Follow", "ratio": 1, "offset": 50})).unwrap();
    h.frames(2);
    let [drive, follow] = ["Drive", "Follow"].map(|name| id(&h, name));
    let bright = |h: &Harness| crate::joint_symbols::bright(&h.app.session).iter().copied().collect::<Vec<_>>();
    assert_eq!(bright(&h), [drive, follow], "the drive moves B, and through the link C against B");

    h.app.run("joint.limits", json!({"joint": "Follow", "min": -10, "max": 10})).unwrap();
    assert_eq!(bright(&h), [drive], "the link pushes Follow to its stop, so C no longer moves against B");
    h.app.run("joint.limits", json!({"joint": "Follow"})).unwrap();
    assert_eq!(bright(&h), [drive, follow], "cleared, the link moves C again");
}

/// Which joints Drive Joints lists: non-rigid, unsuppressed joints whose two parts can still move
/// against each other (even when limited), plus cross-joint motion-link drivers whose target moves.
#[test]
fn drivable_joints_exclude_rigid_suppressed_self_and_zero_dof_pairs() {
    use solidcraft_engine::doc::joints::{Joint, JointKind, MotionLink};
    use std::collections::BTreeMap;
    let h = harness();
    let template = h.app.session.doc.assembly.joints[0].clone();
    let (ground, part, other) = (template.a.occurrence, template.b.occurrence, u64::MAX);
    let joint = |id: u64, kind: JointKind, a: u64, b: u64, limits: usize, suppressed: bool| {
        let mut j: Joint = template.clone();
        (j.id, j.kind, j.suppressed) = (id, kind, suppressed);
        (j.a.occurrence, j.b.occurrence) = (a, b);
        j.limits = vec![Some((-1.0, 1.0)); limits];
        j
    };
    let link = |a: u64, b: u64| MotionLink {
        a,
        ia: 0,
        b,
        ib: 0,
        ratio: 1.0,
        offset: 0.0,
        coupling: None,
        lift: Vec::new(),
        carried_cam: false,
        offset_expr: None,
    };
    let pair = (ground.min(part), ground.max(part));
    let other_pair = (part.min(other), part.max(other));
    let dof = BTreeMap::from([(ground, 0), (part, 1), (other, 2)]);
    let pairs = BTreeMap::from([(pair, 0), (other_pair, 1)]);

    let joints = vec![
        joint(1, JointKind::Rigid, ground, part, 0, false),
        joint(2, JointKind::Revolute, ground, part, 0, false),
        joint(3, JointKind::Slider, part, other, 1, false),
        joint(4, JointKind::Revolute, part, part, 0, false),
        joint(5, JointKind::Revolute, ground, other, 0, true),
        joint(6, JointKind::Slider, ground, other, 0, false),
    ];
    let links = vec![link(5, 3), link(2, 2)];

    let got: Vec<u64> = crate::joint_symbols::drivable_joints(&joints, &links, &dof, &pairs).into_iter().collect();
    // 1: rigid; 2: pair_dof == 0 and only self-linked; 3: pair_dof == 1 (limits don't exclude);
    // 4: self-joint; 5: suppressed dial driving movable joint 3; 6: pair missing -> world dof max(0, 2) = 2 > 0.
    assert_eq!(got, [3, 5, 6]);

    // Both sides on one occurrence, on two parts inside it (a flexible subassembly, #26333): the
    // parts are what moves. 7: the inner arm moves; 8: both inner parts are held.
    let (base, arm, held) = (u64::MAX - 1, u64::MAX - 2, u64::MAX - 3);
    let inside = |id: u64, a: u64, b: u64| {
        let mut j = joint(id, JointKind::Revolute, part, part, 0, false);
        (j.a.inside, j.b.inside) = (vec![a], vec![b]);
        j
    };
    let dof = BTreeMap::from([(part, 0), (base, 0), (arm, 1), (held, 0)]);
    let got: Vec<u64> =
        crate::joint_symbols::drivable_joints(&[inside(7, base, arm), inside(8, base, held)], &[], &dof, &BTreeMap::new()).into_iter().collect();
    assert_eq!(got, [7]);

    // When target 3 is also locked (pair_dof == 0), suppressed dial 5 is no longer drivable.
    let all_locked = BTreeMap::from([(pair, 0), (other_pair, 0)]);
    let got_locked: Vec<u64> = crate::joint_symbols::drivable_joints(&joints[..5], &[link(5, 3)], &dof, &all_locked).into_iter().collect();
    assert!(got_locked.is_empty(), "{got_locked:?}");
}

/// Adding a rigid group or second locking joint invalidates the cached freedom solve so
/// `joint_symbols::drivable` omits the newly constrained joint.
#[test]
fn drivable_updates_when_rigid_group_or_joint_locks_pair() {
    let mut h = Harness::new();
    h.app.home.open = false;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30), ("C", 60)], |id, p| h.app.run(id, p).unwrap());
    h.app.run("joint.as_built", json!({"type": "slider", "name": "Axis", "a": "A:1", "b": "B:1", "at": {"point": [30, 10, 5]}})).unwrap();
    h.app.run("joint.as_built", json!({"type": "slider", "name": "Second", "a": "B:1", "b": "C:1", "at": {"point": [60, 10, 5]}})).unwrap();
    h.frames(2);
    let [axis, second] = ["Axis", "Second"].map(|name| id(&h, name));
    let drivable = |h: &Harness| crate::joint_symbols::drivable(&h.app.session).iter().copied().collect::<Vec<_>>();
    assert_eq!(drivable(&h), [axis, second]);

    let (b, c) = (occurrence(&h, "B:1"), occurrence(&h, "C:1"));
    h.app.run("joint.rigid_group", json!({"occurrences": [b, c]})).unwrap();
    h.frames(2);
    assert_eq!(drivable(&h), [axis], "rigid group locks B and C together");
}

/// A joint's mark is sized to the parts it joins after each click, while the frame is drawn, and
/// makes no mesh of a placed part for it: a moved copy of the part's every triangle.
#[test]
fn sizing_the_joints_marks_makes_no_mesh_of_the_placed_parts() {
    let mut h = Harness::new();
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30)], |id, p| h.app.run(id, p).unwrap());
    h.app.run("joint.as_built", json!({"type": "rigid", "name": "Glue", "a": "A:1", "b": "B:1"})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"component": "B", "translate": [0, 100, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    assert_eq!(drawn(&h), [(id(&h, "Glue"), false)]);
    let world = h.app.session.world_state().unwrap();
    let placed: Vec<_> = world.bodies.iter().filter(|b| b.placed_definition().is_some() && b.cached_mesh().is_none()).collect();
    assert!(!placed.is_empty(), "the copy is drawn from its part's own triangles");
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let _ = crate::dialogs_assembly::joint_glyph_plan(&h.app, &crate::viewport::projection(&h.app, rect));
    assert!(placed.iter().all(|b| b.cached_mesh().is_none()), "no moved copy is made");
    // The same box as the meshes': the copy stands 100 mm along Y from its part.
    let bounds = crate::dialogs_assembly::occurrence_bounds(&h.app.session, &[copy]);
    assert!((bounds.min.y - 100.0).abs() < 1e-6 && (bounds.size().x - 20.0).abs() < 1e-6, "{bounds:?}");
}

/// Components A (grounded) and B joined by a revolute "Hinge", and C held by a rigid "Glue".
fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    // The tests read the Joints folders inside placements, which start closed (#9274).
    h.app.preferences.browser_components_open = true;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30), ("C", 60)], |id, p| h.app.run(id, p).unwrap());
    h.app
        .run("joint.create", json!({"type": "revolute", "name": "Hinge", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "B:1", "face": [40, 10, 0]}}))
        .unwrap();
    h.app
        .run("joint.create", json!({"type": "rigid", "name": "Glue", "a": {"occurrence": "A:1", "face": [20, 10, 5]}, "b": {"occurrence": "C:1", "face": [60, 10, 5]}}))
        .unwrap();
    h.frames(3);
    h
}

fn id(h: &Harness, name: &str) -> u64 {
    h.app.session.doc.assembly.joints.iter().find(|j| j.name == name).unwrap().id
}

/// The id of the occurrence named `name`, such as "C:1".
fn occurrence(h: &Harness, name: &str) -> u64 {
    h.app.session.doc.occurrences.iter().find(|o| o.name == name).unwrap().id
}

fn drawn(h: &Harness) -> Vec<(u64, bool)> {
    crate::dialogs_assembly::drawn_joints(&h.app)
}

#[test]
fn eyes_hide_and_show_joints_and_the_folder_keeps_their_state() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    assert_eq!(drawn(&h), [(hinge, false), (glue, false)], "every joint draws by default");

    click(&mut h, "eye:Hinge");
    assert!(!h.app.session.joint_visible(hinge) && h.app.session.joint_visible(glue));
    assert_eq!(drawn(&h), [(glue, false)], "a hidden joint isn't drawn");
    assert!(crate::scenario::handle_at("row:Hinge").is_some(), "a hidden joint stays listed");

    // The folder's eye is its own: hiding it hides every glyph without changing a joint's
    // eye, and showing it brings back what was shown before (Hinge stays hidden).
    click(&mut h, "eye:Joints");
    assert!(drawn(&h).is_empty());
    assert!(!h.app.session.joint_visible(hinge) && h.app.session.joint_visible(glue));
    click(&mut h, "eye:Hinge");
    assert!(drawn(&h).is_empty(), "a joint shown in a hidden folder stays undrawn");
    assert!(h.app.session.folder_hidden("c0/joints"), "a joint's eye doesn't change the folder's");
    click(&mut h, "eye:Hinge");
    click(&mut h, "eye:Joints");
    assert_eq!(drawn(&h), [(glue, false)]);
    // Hiding every joint leaves the folder shown.
    click(&mut h, "eye:Glue");
    assert!(!h.app.session.folder_hidden("c0/joints"));
}

/// The Cable routes folder: a row per saved route with an eye that hides its centreline, and
/// the folder's own eye that hides them all and keeps each route's.
#[test]
fn eyes_hide_and_show_cable_routes_and_the_folder_keeps_their_state() {
    let mut h = harness();
    for (name, x) in [("Lead", 10), ("Spare", 20)] {
        h.app
            .run(
                "route.create",
                json!({"name": name, "anchors": [{"occurrence": "A:1", "point": [x, 10, 10]}, {"occurrence": "B:1", "point": [x + 30, 10, 10]}]}),
            )
            .unwrap();
    }
    h.frames(3);
    let shown = |h: &Harness| h.app.session.shown_routes().into_iter().map(|(n, _)| n).collect::<Vec<_>>();
    assert_eq!(shown(&h), ["Lead", "Spare"], "every route draws by default");
    click(&mut h, "eye:Lead");
    assert_eq!(shown(&h), ["Spare"], "a hidden route isn't drawn");
    assert!(crate::scenario::handle_at("row:Lead").is_some(), "a hidden route stays listed");
    click(&mut h, "eye:Cable routes");
    assert!(shown(&h).is_empty());
    assert!(h.app.session.folder_hidden("c0/routes"));
    click(&mut h, "eye:Cable routes");
    assert_eq!(shown(&h), ["Spare"], "the folder shown again, Lead stays hidden");
    // With only a route hidden the view's menu offers Show All, and a swap turns the routes round.
    let show_all = |h: &Harness| {
        let menu = context_menu::items(&h.app, &Target::Viewport);
        menu.into_iter().find(|i| i.id == "ui.showAll").expect("Show All").enabled
    };
    assert!(show_all(&h), "Show All brings back a hidden route");
    h.app.run("browser.swap_visibility", json!({})).unwrap();
    assert_eq!(shown(&h), ["Lead"], "the hidden route shows and the shown one is hidden");
    h.app.run("browser.swap_visibility", json!({})).unwrap();
    assert_eq!(shown(&h), ["Spare"], "swapped back");
    h.app.run("browser.show_all", json!({})).unwrap();
    assert_eq!(shown(&h), ["Lead", "Spare"]);
    assert!(!show_all(&h), "nothing is hidden any more");
    click(&mut h, "eye:Lead");
    assert_eq!(shown(&h), ["Spare"]);
    click(&mut h, "eye:Lead");
    assert_eq!(shown(&h), ["Lead", "Spare"]);
}

/// #31863: dimming alone cannot distinguish a suppressed joint when every row is dim.
#[test]
fn hidden_joints_folder_explains_placement_eyes_and_keeps_suppression_visible() {
    let mut h = harness();
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let b = occurrence(&h, "B:1");
    h.app.tree.expanded.insert(format!("o:{b}/joints"));
    h.app.run("joint.edit", json!({"joint":"Hinge","suppressed":true})).unwrap();
    h.settle();
    click(&mut h, "eye:Joints");
    assert!(drawn(&h).is_empty());
    h.step(&json!({"move":{"handle":"eye:Hinge"}})).unwrap();
    h.frames(6);
    let mut labels = Vec::new();
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                labels.push(text.galley.job.text.clone());
            }
        });
    }
    assert!(labels.iter().any(|s| s.contains("Hidden by the folder Joints")), "{labels:?}");
    assert_eq!(labels.iter().filter(|s| *s == "Suppressed").count(), 2, "root and placement rows, only for Hinge");
    click(&mut h, "eye:Hinge");
    assert!(!h.app.session.joint_visible(id(&h, "Hinge")));
    assert!(h.app.session.folder_hidden("c0/joints"));
    click(&mut h, "eye:Joints");
    assert_eq!(drawn(&h), [(id(&h, "Glue"), false)]);
}

#[test]
fn a_hidden_joint_still_drives_and_shows_while_picked() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    click(&mut h, "eye:Hinge");
    let b = |h: &Harness| {
        let c = h.app.session.doc.find_component("B").unwrap();
        h.app.session.doc.occurrence_of(c).unwrap().transform
    };
    let before = b(&h);
    h.app.run("joint.drive", json!({"joint": "Hinge", "value": 90})).unwrap();
    h.frames(3);
    assert_ne!(before, b(&h), "the hidden hinge still turns B");
    assert!(!h.app.session.joint_visible(hinge));

    // Picked in the browser, the hidden joint draws highlighted, and only while it is picked.
    click(&mut h, "row:Hinge");
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    assert!(drawn(&h).contains(&(hinge, true)), "{:?}", drawn(&h));
    assert!(!h.app.session.joint_visible(hinge), "picking doesn't show it");
    crate::viewport::select(&mut h.app, None, false, false);
    assert!(h.app.tree.picked_joints.is_empty());
    assert!(!drawn(&h).iter().any(|(j, _)| *j == hinge));
}

/// Shift-click picks the rows from the last one clicked instead of what was picked before, a joint
/// included, so Delete can't take the joint with them. With Ctrl as well the rows are added to it.
#[test]
fn a_range_of_other_rows_lets_go_of_a_picked_joint_unless_it_is_added() {
    for add in [false, true] {
        let mut h = harness();
        let hinge = id(&h, "Hinge");
        click(&mut h, "row:Hinge");
        h.step(&json!({"click": {"handle": "row:A:1"}, "ctrl": true})).unwrap();
        h.frames(3);
        assert_eq!(h.app.tree.picked_joints, [hinge], "Ctrl-click adds to the joint");
        h.step(&json!({"click": {"handle": "row:C:1"}, "shift": true, "ctrl": add})).unwrap();
        h.frames(3);
        let picked: Vec<u64> = h
            .app
            .session
            .selection
            .iter()
            .filter_map(|sel| match sel {
                solidcraft_engine::Sel::Occurrence { path } => path.last().copied(),
                _ => None,
            })
            .collect();
        assert!(["A:1", "B:1", "C:1"].iter().all(|name| picked.contains(&occurrence(&h, name))), "add={add}: {picked:?}");
        assert_eq!(h.app.tree.picked_joints, if add { vec![hinge] } else { Vec::new() }, "add={add}");
    }
}

#[test]
fn hovering_a_joint_row_lights_its_glyph_until_the_pointer_leaves() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let row = crate::scenario::handle_at("row:Hinge").unwrap();
    h.step(&json!({"move": [row.x, row.y]})).unwrap();
    assert_eq!(h.app.viewport.hover_joint, Some(hinge));
    assert!(h.app.tree.picked_joints.is_empty(), "hovering doesn't pick");
    // Lit as a hovered body's edges are: the dark core over the light halo.
    let t = solidcraft_theme::Tokens::get();
    let strokes = |h: &Harness, picked| crate::dialogs_assembly::glyph_strokes(&h.app, hinge, picked, false);
    let (core, rim) = strokes(&h, false);
    assert_eq!((core.color, rim.map(|r| r.color)), (t.hover_edge, Some(t.hover_edge_halo)));
    assert!(rim.unwrap().width > core.width);
    // Picked, it takes the selection's core and rim, hovered or not.
    let (core, rim) = strokes(&h, true);
    assert_eq!((core.color, rim.map(|r| r.color)), (t.sel_edge, Some(t.sel_edge_rim)));
    h.step(&json!({"move": [5, 5]})).unwrap();
    assert_eq!(h.app.viewport.hover_joint, None);
    assert_eq!(strokes(&h, false), (egui::Stroke::new(1.5, t.accent), None), "an unlit glyph has no rim");
}

#[test]
fn the_menu_and_the_v_key_hide_and_show_picked_joints() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    let items = context_menu::items(&h.app, &Target::Joint { id: hinge });
    let item = items.iter().find(|i| i.label == "Show/Hide").unwrap_or_else(|| panic!("no Show/Hide in {items:?}")).clone();
    assert_eq!(item.shortcut, "V");
    context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
    assert!(!h.app.session.joint_visible(hinge) && h.app.session.joint_visible(glue));
    let items = context_menu::items(&h.app, &Target::Joint { id: hinge });
    let item = items.iter().find(|i| i.label == "Show/Hide").unwrap().clone();
    context_menu::run_item(&mut h.app, &item, pos2(0.0, 0.0));
    assert!(h.app.session.joint_visible(hinge));

    // V on the joints picked in the browser.
    click(&mut h, "row:Hinge");
    h.app.tree.picked_joints.push(glue);
    context_menu::toggle_visibility(&mut h.app);
    assert!(!h.app.session.joint_visible(hinge) && !h.app.session.joint_visible(glue));
    context_menu::toggle_visibility(&mut h.app);
    assert!(h.app.session.joint_visible(hinge) && h.app.session.joint_visible(glue));
}

/// #32824: even a design with no joints has a row for each named joint origin.
#[test]
fn joint_origin_browser_eyes_selection_delete_and_undo() {
    use crate::dialogs_assembly::origin_drawn;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    h.app.run("joint.origin", json!({"face":[10,10,10]})).unwrap();
    h.app.run("joint.origin", json!({"face":[10,10,0],"name":"Base"})).unwrap();
    h.frames(3);
    let name = "Joint Origin1";
    assert!(origin_drawn(&h.app.session, name));
    click(&mut h, "eye:Joint Origin1");
    assert!(!origin_drawn(&h.app.session, name));
    assert!(origin_drawn(&h.app.session, "Base"));
    click(&mut h, "eye:Joints");
    assert!(!origin_drawn(&h.app.session, "Base"));
    click(&mut h, "eye:Joints");
    assert!(origin_drawn(&h.app.session, "Base"));
    assert!(!origin_drawn(&h.app.session, name), "the folder keeps each eye's state");

    h.app.run("select.set", json!({"items":[{"type":"body","name":"Plate"}]})).unwrap();
    click(&mut h, "row:Joint Origin1");
    assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::JointOrigin { name: name.into() }]);
    h.step(&json!({"key":"V"})).unwrap();
    assert!(origin_drawn(&h.app.session, name));
    h.step(&json!({"key":"Delete"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("row:Joint Origin1").is_none());
    assert!(h.app.session.model.state().body("Plate").is_some(), "the body selected before the row was clicked is not deleted");
    assert!(origin_drawn(&h.app.session, "Base"));
    assert_eq!(h.app.session.doc.assembly.origins.len(), 1);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("row:Joint Origin1").is_some());
    assert!(origin_drawn(&h.app.session, name));
}

#[test]
fn joint_origin_browser_menu_leaves_a_joint_of_the_same_name_alone() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    h.app.run("joint.origin", json!({"name":"Hinge","occurrence":"A:1","face":[10,10,10]})).unwrap();
    let target = Target::JointOrigin { name: "Hinge".into() };
    for action in ["browser.visibility", "ui.delete"] {
        let items = context_menu::items(&h.app, &target);
        let item = items.iter().find(|i| i.id == action).unwrap();
        context_menu::run_item(&mut h.app, item, pos2(0.0, 0.0));
        if action == "browser.visibility" {
            assert!(!h.app.session.joint_origin_visible("Hinge"));
        }
        assert!(h.app.session.joint_visible(hinge));
        assert_eq!(id(&h, "Hinge"), hinge);
    }
    assert!(h.app.session.doc.assembly.origins.is_empty());
}

/// The badges after each placement's name, by its label ("A:1" → ["pin"]), as drawn this frame.
fn row_badges() -> std::collections::BTreeMap<String, Vec<String>> {
    let mut out: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (name, _) in solidcraft_ui_registry::rects("row_badge:") {
        if let Some((badge, row)) = name.trim_start_matches("row_badge:").split_once(':') {
            out.entry(row.to_string()).or_default().push(badge.to_string());
        }
    }
    out
}

/// A placement that can still move shows the free badge where a grounded one shows its pin
/// (#33827): the hinged part can turn, the glued one and the grounded one can't, and a part
/// with no joint at all is free. Grounding the hinged part swaps its badge for the pin.
#[test]
fn a_placement_that_can_still_move_shows_the_free_badge() {
    let mut h = harness();
    let badges = |h: &mut Harness| {
        h.frames(2);
        let all = row_badges();
        ["A:1", "B:1", "C:1", "D:1"].map(|row| all.get(row).cloned().unwrap_or_default())
    };
    let none: Vec<String> = Vec::new();
    assert_eq!(badges(&mut h), [vec!["pin".to_string()], vec!["free".to_string()], none.clone(), none]);
    assert_eq!(crate::joint_symbols::free_placements(&h.app.session).get(&occurrence(&h, "B:1")), Some(&1), "a hinge leaves one turn");

    crate::test_support::grounded_boxes(&[("D", 90)], |id, p| h.app.run(id, p).unwrap());
    assert_eq!(badges(&mut h)[3], ["free"], "a placement with no joint is free");
    assert_eq!(crate::joint_symbols::free_placements(&h.app.session).get(&occurrence(&h, "D:1")), Some(&6));

    h.app.run("occurrence.ground", json!({"occurrence": "B:1", "grounded": true})).unwrap();
    assert_eq!(badges(&mut h)[1], ["pin"], "grounding the hinged part swaps its badge for the pin");
}

/// Each placement has a Joints folder listing the joints that attach it, beside the placement
/// each joins it to (#9130). Its rows are the root folder's joints: a click picks, the eye
/// hides, a double-click edits and the menu acts on the same joint.
#[test]
fn each_placement_lists_the_joints_that_attach_it() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let occ = |h: &Harness, name: &str| h.app.session.doc.occurrences.iter().find(|o| o.name == name).unwrap().id;
    let (a, b, c) = (occ(&h, "A:1"), occ(&h, "B:1"), occ(&h, "C:1"));
    let listed = |h: &Harness, o: u64| -> Vec<(String, String)> {
        crate::dialogs_assembly::placement_joints(&h.app.session.doc, &[o]).iter().map(|j| (j.name.clone(), j.other.clone())).collect()
    };
    let pair = |n: &str, o: &str| (n.to_string(), o.to_string());
    assert_eq!(listed(&h, a), [pair("Hinge", "B:1"), pair("Glue", "C:1")]);
    assert_eq!(listed(&h, b), [pair("Hinge", "A:1")]);
    assert_eq!(listed(&h, c), [pair("Glue", "A:1")]);
    // Remembered for the design as it is: a joint renamed is listed by its new name.
    h.app.run("joint.edit", json!({"joint": "Glue", "name": "Weld"})).unwrap();
    assert_eq!(listed(&h, c), [pair("Weld", "A:1")], "the listing follows the edited design");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(listed(&h, c), [pair("Glue", "A:1")]);

    // The folders start closed: only the root's lists rows.
    let rows = |label: &str| crate::browser::drawn_rows().into_iter().filter(|r| r.0 == label).map(|r| r.1.center().y).collect::<Vec<_>>();
    // A placement's folder is named after the design the joints belong to.
    let joints_in = format!("Joints in {}", crate::documents::tab_name(&h.app, &h.app.session));
    assert_eq!((rows("Joints").len(), rows(&joints_in).len()), (1, 3), "the root's Joints row and a folder per placement");
    assert_eq!(rows("Hinge").len(), 1);
    // Each folder heads its tree: the root's is above the design's Origin, and a placement's
    // closed folder is the row just above its own Origin.
    let order: Vec<String> = crate::browser::drawn_rows().into_iter().map(|r| r.0).collect();
    let origin = order.iter().position(|l| l == "Origin");
    assert!(
        origin.is_some_and(|o| order.iter().position(|l| l == "Joints").is_some_and(|j| j < o)),
        "the root's Joints row is above Origin: {order:?}"
    );
    for (i, _) in order.iter().enumerate().filter(|(_, l)| **l == joints_in) {
        assert_eq!(order.get(i + 1).map(String::as_str), Some("Origin"), "a placement's Joints folder is above its Origin: {order:?}");
    }

    // Opened, B's folder lists Hinge a second time, below the root's.
    h.app.tree.expanded.insert(format!("o:{b}/joints"));
    h.frames(3);
    let hinges = rows("Hinge");
    assert_eq!(hinges.len(), 2);
    assert_eq!(rows("Glue").len(), 1, "Glue doesn't attach B");
    let at = crate::scenario::handle_at("row:Hinge").unwrap();
    assert_eq!(at.y, hinges[1], "the row clicked below is B's");
    // Hovering B's row lights the glyph as the root's row does.
    h.step(&json!({"move": [at.x, at.y]})).unwrap();
    assert_eq!(h.app.viewport.hover_joint, Some(hinge));
    h.step(&json!({"move": [5, 5]})).unwrap();
    assert_eq!(h.app.viewport.hover_joint, None);

    h.step(&json!({"click": {"handle": "row:Hinge"}, "double": true})).unwrap();
    h.frames(3);
    let editing = match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(f))) => f.editing,
        _ => None,
    };
    assert_eq!(editing, Some(hinge), "a double click edits the joint");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none());

    h.app.tree.picked_joints.clear();
    click(&mut h, "row:Hinge");
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    click(&mut h, "eye:Hinge");
    assert!(!h.app.session.joint_visible(hinge), "B's eye hides the joint itself");
    click(&mut h, "eye:Hinge");
    assert!(h.app.session.joint_visible(hinge));

    // Its menu is the joint's: Delete removes Hinge, and B, which nothing joins now, has no folder.
    h.step(&json!({"click": {"handle": "row:Hinge"}, "button": "right"})).unwrap();
    h.frames(3);
    h.step(&json!({"widget": "Delete"})).unwrap();
    h.frames(3);
    assert!(h.app.session.doc.assembly.joints.iter().all(|j| j.id != hinge));
    assert!(listed(&h, b).is_empty());
    assert_eq!((rows("Joints").len(), rows(&joints_in).len()), (1, 2), "the root's, then A's and C's");
}

/// A subassembly lists the joints between its own parts in a Joints row of its own, and the
/// design's Joints row lists only the design's. Each placement lists the joints of the assembly
/// it is placed in, one level up: a joint from the design to a part inside the subassembly is the
/// design's and attaches the subassembly's placement, not the part; the part lists S's joint.
#[test]
fn a_subassembly_lists_its_own_joints_apart_from_the_designs() {
    let mut h = harness();
    let mut run = |id: &str, p: serde_json::Value| h.app.run(id, p).unwrap();
    run("component.activate", json!({"component": "root"}));
    let s = run("component.create", json!({"name": "S"}));
    let (s_component, s_occurrence) = (s["component"].as_u64().unwrap(), s["occurrence"].as_u64().unwrap());
    run("component.create", json!({"name": "P"}));
    run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 40, 0]}));
    run("component.activate", json!({"component": s_component}));
    run("component.create", json!({"name": "Q"}));
    run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [30, 40, 0]}));
    run("component.activate", json!({"component": "root"}));
    run(
        "joint.create",
        json!({"type": "slider", "name": "Slide", "a": {"occurrence": "P:1", "face": [10, 50, 10]}, "b": {"occurrence": "Q:1", "face": [40, 50, 0]}}),
    );
    run(
        "joint.create",
        json!({"type": "rigid", "name": "Bolt", "a": {"occurrence": "C:1", "face": [70, 20, 5]}, "b": {"occurrence": "P:1", "face": [10, 40, 5]}}),
    );
    h.frames(3);

    let doc = h.app.session.doc.clone();
    let p = occurrence(&h, "P:1");
    assert_eq!(doc.occurrences.iter().find(|o| o.id == p).map(|o| o.parent), Some(s_component), "P is inside S");
    for joint in ["Hinge", "Glue", "Bolt"] {
        assert!(crate::dialogs_assembly::design_owns_joint(&doc, id(&h, joint)), "{joint} is the design's");
    }
    assert!(!crate::dialogs_assembly::design_owns_joint(&doc, id(&h, "Slide")), "Slide is S's");
    let named = |list: Vec<crate::dialogs_assembly::PlacementJoint>| list.into_iter().map(|j| (j.name, j.other)).collect::<Vec<_>>();
    let pair = |name: &str, other: &str| (name.to_string(), other.to_string());
    // S's own row names both parts each joint joins.
    assert_eq!(named(crate::dialogs_assembly::owned_joints(&doc, &[s_occurrence], s_component)), [pair("Slide", "P:1 – Q:1")]);
    // P lists S's joint, one level up; the design's Bolt attaches S, two levels up from P.
    assert_eq!(named(crate::dialogs_assembly::placement_joints(&doc, &[s_occurrence, p]).to_vec()), [pair("Slide", "Q:1")]);
    assert_eq!(named(crate::dialogs_assembly::placement_joints(&doc, &[s_occurrence]).to_vec()), [pair("Bolt", "C:1")]);
    assert_eq!(crate::dialogs_assembly::joined_names(&doc, id(&h, "Bolt")), "C:1 – S:1", "the design's row names Bolt's placements");
    let labels: Vec<String> = crate::browser::drawn_rows().into_iter().map(|r| r.0).collect();
    let design = format!("Joints in {}", crate::documents::tab_name(&h.app, &h.app.session));
    assert!(labels.iter().any(|l| l == "Joints in S") && labels.contains(&design), "{labels:?}");

    // The design's row lists Bolt but not Slide; S's own row, opened, lists Slide above its Origin.
    let rows = |label: &str| crate::browser::drawn_rows().into_iter().filter(|r| r.0 == label).count();
    assert_eq!((rows("Bolt"), rows("Slide")), (1, 0));
    // A link to Slide (an assistant's answer) opens S and its own Joints row, even with S closed.
    h.app.tree.expanded.remove(&format!("o:{s_occurrence}"));
    h.app.tree.collapsed.insert(format!("o:{s_occurrence}"));
    let slide_id = id(&h, "Slide");
    assert_eq!(h.app.session.doc.assembly.joints.iter().find(|j| j.id == slide_id).unwrap().owner_path(&doc), [s_occurrence]);
    crate::browser::reveal_joint(&mut h.app, slide_id);
    h.frames(3);
    assert_eq!(rows("Slide"), 1);
    let order: Vec<String> = crate::browser::drawn_rows().into_iter().map(|r| r.0).collect();
    let slide = order.iter().position(|l| l == "Slide").unwrap();
    assert_eq!((order[slide - 1].as_str(), order[slide + 1].as_str()), ("Joints", "Origin"), "{order:?}");
}

/// #38107: a subassembly's Joints row has an eye, as the design's has: it hides the joints the
/// subassembly owns and no other, keeps each joint's own eye, and is one undo step. The design's
/// Joints folder still hides them all, and says so at the subassembly's eye.
#[test]
fn a_subassemblys_joints_row_has_an_eye_for_its_own_joints() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    let mut run = |id: &str, p: serde_json::Value| h.app.run(id, p).unwrap();
    let part = |run: &mut dyn FnMut(&str, serde_json::Value) -> serde_json::Value, inside: serde_json::Value, name: &str, x: i32| {
        run("component.activate", json!({"component": inside}));
        run("component.create", json!({"name": name}));
        run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]}));
        run("component.activate", json!({"component": "root"}));
    };
    let s = run("component.create", json!({"name": "S"}));
    let (component, placed) = (s["component"].as_u64().unwrap(), s["occurrence"].as_u64().unwrap());
    for (name, x) in [("P", 0), ("Q", 30), ("R", 60)] {
        part(&mut run, json!(component), name, x);
    }
    part(&mut run, json!("root"), "Base", 90);
    for (name, a, at, b, to) in [
        ("Slide", "P:1", [10, 10, 10], "Q:1", [40, 10, 0]),
        ("Pin", "P:1", [10, 0, 5], "R:1", [70, 0, 5]),
        ("Bolt", "Base:1", [100, 20, 5], "P:1", [10, 20, 5]),
    ] {
        run("joint.create", json!({"type": "rigid", "name": name, "a": {"occurrence": a, "face": at}, "b": {"occurrence": b, "face": to}}));
    }
    let [slide, pin, bolt] = ["Slide", "Pin", "Bolt"].map(|n| id(&h, n));
    let folder = format!("o:{placed}/joints");
    // The same row, reached as a user does: S open, its Joints row the lower of the two.
    crate::browser::reveal_joint(&mut h.app, slide);
    h.frames(3);
    let eye = |h: &Harness| {
        let rows: Vec<_> = crate::browser::drawn_rows().into_iter().filter(|r| r.0 == "Joints").map(|r| r.1.center().y).collect();
        assert_eq!(rows.len(), 2, "the design's Joints row and S's");
        let at = crate::scenario::handle_at("eye:Joints").expect("the lower row has an eye");
        assert_eq!(at.y, rows[1], "the eye is S's");
        assert_eq!(h.app.session.doc.assembly.joints.len(), 3);
        at
    };
    let shown = |h: &Harness| drawn(h).into_iter().map(|(j, _)| j).collect::<Vec<_>>();
    assert_eq!(shown(&h), [slide, pin, bolt]);

    click(&mut h, "eye:Pin");
    let steps = h.app.session.undo.len();
    let at = eye(&h);
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    assert!(h.app.session.folder_hidden(&folder));
    assert_eq!(shown(&h), [bolt], "S's joints are hidden, the design's stays");
    assert!([slide, pin, bolt].iter().all(|j| h.app.session.joint_drawn(*j) == (*j == bolt)), "the engine says the same");
    assert!(h.app.session.joint_visible(slide) && !h.app.session.joint_visible(pin), "each joint keeps its own eye");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert_eq!(shown(&h), [slide, bolt]);
    h.app.run("edit.redo", json!({})).unwrap();
    h.frames(3);
    assert_eq!(shown(&h), [bolt]);
    let at = eye(&h);
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    assert_eq!(shown(&h), [slide, bolt], "shown again, with Pin still off");

    // A named origin on S goes with S's folder, and its row, in the design's folder, says so.
    h.app.run("component.activate", json!({"component": component})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 40, 0]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("joint.origin", json!({"occurrence": "S:1", "face": [10, 50, 10], "name": "Tip"})).unwrap();
    assert_eq!(h.app.session.doc.assembly.origins[0].origin.occurrence, placed, "on S itself");
    h.frames(3);
    let tip = |h: &Harness| (crate::dialogs_assembly::origin_drawn(&h.app.session, "Tip"), h.app.session.joint_origin_folders_shown("Tip"));
    assert_eq!(tip(&h), (true, true));
    h.app.run("browser.visibility", json!({"tree_folders": [folder], "visible": false})).unwrap();
    assert_eq!(tip(&h), (false, false));
    assert!(h.app.session.joint_origin_visible("Tip"), "its own eye stays on");
    h.app.run("browser.visibility", json!({"tree_folders": [folder], "visible": true})).unwrap();

    // The design's folder hides S's joints too, whatever S's eye says, and showing every joint
    // brings S's folder back.
    h.app.run("browser.visibility", json!({"tree_folders": ["c0/joints"], "visible": false})).unwrap();
    assert!(shown(&h).is_empty() && !h.app.session.folder_hidden(&folder));
    h.app.run("browser.visibility", json!({"tree_folders": [folder], "visible": false})).unwrap();
    h.app.run("browser.visibility", json!({"folder": "joints", "visible": true})).unwrap();
    assert_eq!(shown(&h), [slide, pin, bolt]);
}

/// An assembly in an assembly: each placement lists only the joints of the assembly it is placed
/// in, one level up. XY, between X and Y inside A2 (inside A1), is A2's: X and Y list it. Bolt,
/// from the design's C to X, is the design's: it attaches A1, and neither A2 nor X lists it.
#[test]
fn a_nested_subassembly_lists_joints_one_level_deep() {
    let mut h = harness();
    let mut run = |id: &str, p: serde_json::Value| h.app.run(id, p).unwrap();
    run("component.activate", json!({"component": "root"}));
    run("component.create", json!({"name": "A1"}));
    let a2 = run("component.create", json!({"name": "A2"}));
    let a2_component = a2["component"].as_u64().unwrap();
    run("component.create", json!({"name": "X"}));
    run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0]}));
    run("component.activate", json!({"component": a2_component}));
    run("component.create", json!({"name": "Y"}));
    run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 10]}));
    run("component.activate", json!({"component": "root"}));
    run(
        "joint.create",
        json!({"type": "rigid", "name": "XY", "a": {"occurrence": "X:1", "face": [105, 5, 10]}, "b": {"occurrence": "Y:1", "face": [105, 5, 10]}}),
    );
    run(
        "joint.create",
        json!({"type": "rigid", "name": "Bolt", "a": {"occurrence": "C:1", "face": [70, 20, 5]}, "b": {"occurrence": "X:1", "face": [105, 5, 0]}}),
    );
    h.frames(3);

    let doc = h.app.session.doc.clone();
    let (a1, a2, x, y) = (occurrence(&h, "A1:1"), occurrence(&h, "A2:1"), occurrence(&h, "X:1"), occurrence(&h, "Y:1"));
    let names =
        |path: &[u64]| crate::dialogs_assembly::placement_joints(&doc, path).iter().map(|j| (j.name.clone(), j.other.clone())).collect::<Vec<_>>();
    let pair = |name: &str, other: &str| (name.to_string(), other.to_string());
    let owned: Vec<String> = crate::dialogs_assembly::owned_joints(&doc, &[a1, a2], a2_component).into_iter().map(|j| j.name).collect();
    assert_eq!(owned, ["XY"], "A2 owns XY");
    assert_eq!(names(&[a1]), [pair("Bolt", "C:1")], "the design's Bolt attaches A1, placed in the design");
    assert!(names(&[a1, a2]).is_empty(), "A2 is placed in A1, which owns no joint");
    assert_eq!(names(&[a1, a2, x]), [pair("XY", "Y:1")], "X lists A2's joint, not the design's Bolt");
    assert_eq!(names(&[a1, a2, y]), [pair("XY", "X:1")]);
    assert_eq!(crate::dialogs_assembly::joined_names(&doc, id(&h, "Bolt")), "C:1 – A1:1");
    // The top Joints row lists the design's own joints (A2's own row starts closed).
    let rows = |label: &str| crate::browser::drawn_rows().into_iter().filter(|r| r.0 == label).count();
    assert_eq!((rows("Hinge"), rows("XY")), (1, 0));

    // Editing A2 in place, or a part inside it, the top Joints row still lists the design's joints
    // and none of A2's (#42091). A2's own row lists XY: it opens, and so do the rows down to it.
    let keys = [format!("o:{a1}"), format!("o:{a1}/{a2}")];
    for (component, path) in [("A2", vec![a1, a2]), ("X", vec![a1, a2, x])] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.frames(3);
        for key in &keys {
            h.app.tree.expanded.remove(key);
            h.app.tree.collapsed.insert(key.clone());
        }
        h.frames(3);
        assert_eq!((rows("A2:1"), rows("XY")), (0, 0), "A1 is closed");
        h.app.run("component.activate", json!({"component": component, "occurrence": path.last(), "path": path})).unwrap();
        h.frames(3);
        assert_eq!((rows("Hinge"), rows("Bolt"), rows("XY")), (1, 1, 1), "editing {component} in place");
        let order: Vec<String> = crate::browser::drawn_rows().into_iter().map(|r| r.0).collect();
        let at = |label: &str| order.iter().position(|l| l == label).unwrap_or_else(|| panic!("{label} in {order:?}"));
        assert!(at("Hinge") < at("A2:1") && at("A2:1") < at("XY") && order[at("XY") - 1] == "Joints", "XY under A2 only: {order:?}");
        // Closed by hand it stays closed while A2 is edited.
        let own = format!("{}/own-joints", keys[1]);
        crate::browser::toggle(&mut h.app, &own, true);
        h.frames(3);
        assert_eq!(rows("XY"), 0, "closed by hand");
        crate::browser::toggle(&mut h.app, &own, true);
        h.frames(3);
        assert_eq!(rows("XY"), 1, "and opened again");
        h.app.tree.expanded.remove(&own);
    }
    // A link to the design's Bolt (an assistant's answer) shows it in the top row, once.
    let bolt = id(&h, "Bolt");
    let open = crate::browser::rows_start_open(&h.app);
    crate::browser::toggle(&mut h.app, "c0/joints", open);
    h.frames(3);
    assert_eq!(rows("Bolt"), 0, "the top row is closed");
    crate::browser::reveal_joint(&mut h.app, bolt);
    h.frames(3);
    assert_eq!((rows("Bolt"), rows("XY")), (1, 1), "the link shows Bolt, and A2's XY stays in A2's row");
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.frames(3);
    assert_eq!((rows("Hinge"), rows("XY")), (1, 0), "back in the design");

    // In a group of components that is closed, the rows down to A2 show only with the group open: by
    // editing A2 in place, and by a link to its joint.
    let group = h.app.run("browser.group", json!({"folder": "components", "name": "Units", "items": [a1.to_string()]})).unwrap();
    let group = format!("c0/g{}", group["group"].as_u64().unwrap());
    let xy = id(&h, "XY");
    for by_link in [false, true] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.frames(3);
        for key in keys.iter().chain([&group]) {
            h.app.tree.expanded.remove(key);
            h.app.tree.collapsed.insert(key.clone());
        }
        h.frames(3);
        assert_eq!((rows("Units"), rows("A1:1"), rows("XY")), (1, 0, 0), "the group is closed");
        if by_link {
            crate::browser::reveal_joint(&mut h.app, xy);
        } else {
            h.app.run("component.activate", json!({"component": "A2", "occurrence": a2, "path": [a1, a2]})).unwrap();
        }
        h.frames(3);
        assert_eq!((rows("A2:1"), rows("XY")), (1, 1), "in the group, by a link: {by_link}");
    }
}

/// A joint lights the faces it was picked on (#27919): each side's face on its own placement's
/// body, found by the name the joint stores. Picking the joint adds them to what the view shows
/// as selected; hovering its row or its symbol lights the same faces.
#[test]
fn a_joint_lights_the_faces_it_was_picked_on() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let joint = h.app.session.doc.assembly.joints.iter().find(|j| j.id == hinge).cloned().unwrap();
    let face_of = |side: &solidcraft_engine::doc::joints::JointOrigin| match &side.snap {
        solidcraft_engine::doc::joints::Snap::FaceCenter { face: Some(f), .. } => f.clone(),
        other => panic!("Hinge was picked on faces: {other:?}"),
    };
    let (face_a, face_b) = (face_of(&joint.a), face_of(&joint.b));

    let lit = crate::joint_references::references(&h.app, hinge);
    assert_eq!(lit.len(), 2, "one face for each side: {lit:?}");
    let st = crate::open_meshing::shown_world(&h.app);
    let named = |sel: &solidcraft_engine::Sel| match sel {
        solidcraft_engine::Sel::Face { body, index, .. } => {
            let b = st.bodies.iter().find(|b| b.name == *body).unwrap();
            solidcraft_engine::doc::naming::face_names(b)[*index].clone()
        }
        other => panic!("a face, not {other:?}"),
    };
    assert_eq!((named(&lit[0]), named(&lit[1])), (face_a, face_b), "each face is the one the joint stores");
    let a_bodies = h.app.session.occurrence_bodies(&[occurrence(&h, "A:1")], false).unwrap();
    let b_bodies = h.app.session.occurrence_bodies(&[occurrence(&h, "B:1")], false).unwrap();
    let body = |sel: &solidcraft_engine::Sel| match sel {
        solidcraft_engine::Sel::Face { body, .. } => body.clone(),
        _ => String::new(),
    };
    assert!(a_bodies.contains(&body(&lit[0])) && b_bodies.contains(&body(&lit[1])), "on A's body and B's body");

    // Picked: the faces are shown as selected, and no longer once the pick goes.
    let shown = |h: &Harness| h.app.highlighted();
    assert!(lit.iter().all(|f| !shown(&h).contains(f)));
    h.app.tree.picked_joints = vec![hinge];
    assert!(lit.iter().all(|f| shown(&h).contains(f)), "a picked joint lights its faces");
    h.app.tree.picked_joints.clear();
    assert!(lit.iter().all(|f| !shown(&h).contains(f)));

    // Hovered: its Browser row or its symbol in the view.
    assert_eq!(crate::joint_references::hovered_joint(&h.app), None);
    h.app.viewport.hover_glyph = Some(hinge);
    assert_eq!(crate::joint_references::hovered_joint(&h.app), Some(hinge), "the symbol under the pointer");
    h.app.viewport.hover_glyph = None;
    h.app.viewport.hover_joint = Some(hinge);
    assert_eq!(crate::joint_references::hovered_joint(&h.app), Some(hinge), "the Browser row under the pointer");

    // A joint that is gone lights nothing.
    assert!(crate::joint_references::references(&h.app, u64::MAX).is_empty());
}

/// A joint picked on edges lights those edges while its row is hovered, not only its faces.
#[test]
fn a_hovered_joint_lights_the_edges_it_was_picked_on() {
    use solidcraft_engine::doc::joints::Snap;
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let st = crate::open_meshing::shown_world(&h.app);
    let edge_on = |occ: &str| {
        let bodies = h.app.session.occurrence_bodies(&[occurrence(&h, occ)], false).unwrap();
        let b = st.bodies.iter().find(|b| bodies.contains(&b.name)).unwrap();
        solidcraft_engine::doc::naming::edge_names(b)[0].clone()
    };
    let (edge_a, edge_b) = (edge_on("A:1"), edge_on("B:1"));
    drop(st);
    let doc = std::sync::Arc::make_mut(&mut h.app.session.doc);
    let joint = doc.assembly.joints.iter_mut().find(|j| j.id == hinge).unwrap();
    for (side, edge) in [(&mut joint.a, edge_a), (&mut joint.b, edge_b)] {
        side.snap = Snap::Edge { pick: cad_values::Vec3::new(0.0, 0.0, 0.0), edge: Some(edge), face: None, corner: None, axis: None };
    }
    let lit = crate::joint_references::references(&h.app, hinge);
    assert!(lit.len() == 2 && lit.iter().all(|x| matches!(x, solidcraft_engine::Sel::Edge { .. })), "one edge for each side: {lit:?}");

    let lines = |h: &Harness| crate::viewport::build_highlight(&h.app).merged().lines.len();
    let dark = lines(&h);
    h.app.viewport.hover_joint = Some(hinge);
    assert!(lines(&h) > dark, "hovering the joint's row lights its edges");
}

mod delete {
    //! Joint history and Browser selection must be the target of the Delete key.
    use serde_json::{Value, json};

    use crate::scenario::Harness;

    fn assembly() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        for (name, x) in [("A", 0), ("B", 30), ("C", 60)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": "A:1", "grounded": true})).unwrap();
        for (name, kind, other, face) in [("Hinge", "revolute", "B:1", [40, 10, 0]), ("Glue", "rigid", "C:1", [70, 10, 0])] {
            h.app
                .run(
                    "joint.create",
                    json!({"type": kind, "name": name,
                "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": other, "face": face}}),
                )
                .unwrap();
        }
        h.frames(3);
        h
    }

    fn joint(h: &Harness, name: &str) -> u64 {
        h.app.session.doc.assembly.joints.iter().find(|j| j.name == name).unwrap().id
    }

    fn click(h: &mut Harness, handle: &str) {
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.frames(3);
    }

    fn features(h: &Harness) -> Value {
        serde_json::to_value(&h.app.session.doc.features).unwrap()
    }

    #[test]
    fn a_joint_history_click_replaces_the_stale_feature_before_delete_in_both_layouts() {
        for left in [false, true] {
            let mut h = assembly();
            h.app.ui.show_browser = false;
            h.app.preferences.timeline_left = left;
            h.frames(3);
            let hinge = joint(&h, "Hinge");
            let before = features(&h);
            let feature = h.app.session.doc.features.last().unwrap();
            let (id, name) = (feature.id, feature.name.clone());
            click(&mut h, &format!("timeline:{name}"));
            assert!(h.app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::Feature { id: f } if *f == id)));
            click(&mut h, "timeline-joint:Hinge");
            assert_eq!(h.app.tree.picked_joints, [hinge], "the clicked joint is the selection; left={left}");
            assert!(h.app.session.selection.is_empty(), "the old feature must not remain a Delete target");
            h.step(&json!({"key": "Delete"})).unwrap();
            assert_eq!(features(&h), before, "Delete must leave every feature intact");
            assert!(h.app.session.doc.assembly.joints.iter().all(|j| j.id != hinge));
            assert_eq!(h.app.session.doc.assembly.joints.len(), 1);
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.assembly.joints.len(), 2);
            assert_eq!(features(&h), before);
            h.app.run("edit.redo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.assembly.joints.len(), 1);
            assert_eq!(features(&h), before);
        }
    }

    #[test]
    fn browser_joint_multiselection_deletes_in_one_undo_step() {
        let mut h = assembly();
        let before = features(&h);
        click(&mut h, "row:Hinge");
        h.step(&json!({"click": {"handle": "row:Glue"}, "ctrl": true})).unwrap();
        h.frames(3);
        assert_eq!(h.app.tree.picked_joints.len(), 2);
        h.step(&json!({"key": "Backspace"})).unwrap();
        assert!(h.app.session.doc.assembly.joints.is_empty());
        assert!(h.app.tree.picked_joints.is_empty());
        assert_eq!(features(&h), before);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.assembly.joints.len(), 2);
        assert_eq!(features(&h), before);
    }

    /// #38098: Shift-click picks the joints from the one clicked last to this one, either way
    /// round, as it does for features; Ctrl+Shift adds them. The range starts from a joint in a
    /// placement's folder too, where a joint listed twice is picked once, and Delete takes it all.
    #[test]
    fn shift_click_picks_a_range_of_joints() {
        let mut h = assembly();
        for (name, x) in [("D", 90), ("E", 120)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            let b = json!({"occurrence": format!("{name}:1"), "face": [x + 10, 10, 0]});
            let a = json!({"occurrence": "A:1", "face": [10, 10, 10]});
            h.app.run("joint.create", json!({"type": "rigid", "name": format!("Fix {name}"), "a": a, "b": b})).unwrap();
        }
        h.frames(3);
        let [hinge, glue, d, e] = ["Hinge", "Glue", "Fix D", "Fix E"].map(|n| joint(&h, n));
        let shift = |h: &mut Harness, row: &str, ctrl: bool| {
            h.step(&json!({"click": {"handle": row}, "shift": true, "ctrl": ctrl})).unwrap();
            h.frames(3);
        };

        click(&mut h, "row:Hinge");
        shift(&mut h, "row:Fix D", false);
        assert_eq!(h.app.tree.picked_joints, [hinge, glue, d], "from the first to the third");
        shift(&mut h, "row:Glue", false);
        assert_eq!(h.app.tree.picked_joints, [hinge, glue], "the range starts from the same joint again");
        click(&mut h, "row:Fix E");
        shift(&mut h, "row:Fix D", false);
        assert_eq!(h.app.tree.picked_joints, [d, e], "upwards, and only the new range");
        h.step(&json!({"click": {"handle": "row:Hinge"}, "ctrl": true})).unwrap();
        h.frames(3);
        shift(&mut h, "row:Glue", true);
        assert_eq!(h.app.tree.picked_joints, [d, e, hinge, glue], "Ctrl+Shift adds the range from the joint Ctrl picked");

        // Shift with an arrow key takes the joints on the way, as on any row.
        click(&mut h, "row:Glue");
        h.step(&json!({"key": "ArrowDown", "shift": true})).unwrap();
        h.frames(3);
        assert_eq!(h.app.tree.picked_joints, [glue, d]);

        // The range replaces a selection made since the first click, and hides and deletes as one.
        click(&mut h, "row:Hinge");
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Body1"}]})).unwrap();
        h.frames(3);
        shift(&mut h, "row:Fix D", false);
        assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
        assert_eq!(h.app.tree.picked_joints, [hinge, glue, d]);
        h.step(&json!({"key": "V"})).unwrap();
        h.frames(3);
        assert_eq!([hinge, glue, d, e].map(|j| h.app.session.joint_visible(j)), [false, false, false, true]);

        // From the design's folder down into A's own, which lists all four again: each once.
        let a = h.app.session.doc.occurrences.iter().find(|o| o.name == "A:1").unwrap().id;
        h.app.tree.expanded.insert(format!("o:{a}"));
        h.app.tree.expanded.insert(format!("o:{a}/joints"));
        h.frames(3);
        let rows =
            |name: &str| -> Vec<egui::Pos2> { crate::browser::drawn_rows().into_iter().filter(|r| r.0 == name).map(|r| r.1.center()).collect() };
        // The range starts and ends at Fix D: its two rows are both in it.
        let (from, to) = (rows("Fix D"), rows("Fix D"));
        assert_eq!((from.len(), to.len()), (2, 2), "each joint has a row in both folders");
        h.step(&json!({"click": [from[0].x, from[0].y]})).unwrap();
        h.frames(3);
        h.step(&json!({"click": [to[1].x, to[1].y], "shift": true})).unwrap();
        h.frames(3);
        assert_eq!(h.app.tree.picked_joints, [d, e, hinge, glue], "across the two folders");
        click(&mut h, "row:Hinge");
        shift(&mut h, "row:Glue", false);
        assert_eq!(h.app.tree.picked_joints, [hinge, glue], "a range inside a placement's folder");

        let before = features(&h);
        h.step(&json!({"key": "Delete"})).unwrap();
        assert_eq!(h.app.session.doc.assembly.joints.iter().map(|j| j.id).collect::<Vec<_>>(), [d, e]);
        assert_eq!(features(&h), before);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.assembly.joints.len(), 4, "one undo step brings them back");
    }

    #[test]
    fn picking_a_feature_after_a_joint_replaces_the_joint_selection() {
        for left in [false, true] {
            let mut h = assembly();
            h.app.ui.show_browser = false;
            h.app.preferences.timeline_left = left;
            h.frames(3);
            click(&mut h, "timeline-joint:Hinge");
            let name = h.app.session.doc.features.last().unwrap().name.clone();
            click(&mut h, &format!("timeline:{name}"));
            assert!(h.app.tree.picked_joints.is_empty(), "joint selection must follow the feature click; left={left}");
            assert!(!h.app.session.selection.is_empty());
        }
    }

    #[test]
    fn a_joint_menu_delete_uses_its_target_despite_a_stale_feature_selection() {
        let mut h = assembly();
        let before = features(&h);
        let feature = h.app.session.doc.features.last().unwrap().id;
        h.app.run("select.set", json!({"items": [{"type": "feature", "id": feature}]})).unwrap();
        let hinge = joint(&h, "Hinge");
        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Joint { id: hinge });
        let item = items.iter().find(|i| i.label == "Delete").unwrap().clone();
        crate::context_menu::run_item(&mut h.app, &item, egui::pos2(0., 0.));
        assert_eq!(h.app.session.doc.assembly.joints.len(), 1);
        assert_eq!(features(&h), before);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.assembly.joints.len(), 2);
    }

    #[test]
    fn history_joint_ctrl_click_toggles_and_the_context_menu_selects_its_target() {
        for left in [false, true] {
            let mut h = assembly();
            h.app.ui.show_browser = false;
            h.app.preferences.timeline_left = left;
            h.frames(3);
            let (hinge, glue) = (joint(&h, "Hinge"), joint(&h, "Glue"));
            let before = features(&h);
            click(&mut h, "timeline-joint:Hinge");
            h.step(&json!({"click": {"handle": "timeline-joint:Glue"}, "ctrl": true})).unwrap();
            h.frames(3);
            assert_eq!(h.app.tree.picked_joints, [hinge, glue]);
            h.step(&json!({"click": {"handle": "timeline-joint:Hinge"}, "ctrl": true})).unwrap();
            h.frames(3);
            assert_eq!(h.app.tree.picked_joints, [glue]);
            let name = h.app.session.doc.features.last().unwrap().name.clone();
            click(&mut h, &format!("timeline:{name}"));
            h.step(&json!({"click": {"handle": "timeline-joint:Hinge"}, "button": "right"})).unwrap();
            h.frames(3);
            assert_eq!(h.app.tree.picked_joints, [hinge]);
            assert!(h.app.session.selection.is_empty());
            h.step(&json!({"widget": "Delete"})).unwrap();
            assert!(h.app.session.doc.assembly.joints.iter().all(|j| j.id != hinge));
            assert!(h.app.session.doc.assembly.joints.iter().any(|j| j.id == glue));
            assert_eq!(features(&h), before);
        }
    }

    /// A joint between two parts of an imported assembly says on the status line that they are
    /// locked together, and what to unlock, as it is made and as it is driven (#40329).
    #[test]
    fn a_joint_between_locked_parts_says_so_on_the_status_line() {
        let path = std::env::temp_dir().join(format!("solidcraft-locked-joint-{}.step", std::process::id()));
        assembly().app.run("file.export", json!({"path": path.to_string_lossy()})).unwrap();
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("file.insert_step", json!({"path": path.to_string_lossy()})).unwrap();
        let _ = std::fs::remove_file(&path);
        let part = |h: &Harness, name: &str| h.app.session.doc.occurrences.iter().find(|o| o.name.starts_with(name)).unwrap().id;
        let (a, b) = (part(&h, "A"), part(&h, "B"));
        let told = |h: &Harness| h.app.status.as_ref().is_some_and(|s| s.0.contains("locked together") && s.0.contains("Unlock Contents"));
        assert!(!told(&h));
        h.app.run("joint.as_built", json!({"type": "revolute", "a": a, "b": b, "name": "Turn"})).unwrap();
        assert!(told(&h), "{:?}", h.app.status);
        // The place it names is there: Placement > Unlock Contents, on the menu of what holds both.
        let holder = h.app.session.doc.occurrences.iter().find(|o| o.id == a).unwrap().parent;
        let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Component { id: holder });
        let placement = menu.iter().find(|i| i.label == "Placement").unwrap();
        assert!(placement.children.iter().any(|i| i.id == "component.unlock" && i.label == "Unlock Contents"));
        let reply = h.app.run("joint.drive", json!({"joint": "Turn", "value": 30})).unwrap();
        assert!(crate::dialogs_assembly::drive_stop(&reply).is_some_and(|why| why.contains("Unlock Contents")), "{reply}");

        // A joint that would also have to pull the parts apart doesn't hold: an error, said once.
        h.app.messages.clear();
        // A's underside is 10 mm below B's, which stands on A.
        let (a, b) = (json!({"occurrence": a, "face": [10, 10, 0]}), json!({"occurrence": b, "face": [10, 10, 10]}));
        h.app.run("joint.create", json!({"type": "revolute", "a": a, "b": b, "name": "Pin"})).unwrap();
        assert!(told(&h) && h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
        assert_eq!(h.app.messages.iter().filter(|m| m.text.contains("locked together")).count(), 1);
    }

    #[test]
    fn joint_delete_does_not_run_while_a_dialog_or_history_command_is_active() {
        let mut h = assembly();
        click(&mut h, "row:Hinge");
        let before = features(&h);
        h.step(&json!({"start": "solid.box"})).unwrap();
        let hinge = joint(&h, "Hinge");
        h.app.tree.picked_joints.clear();
        crate::dialogs_assembly::pick_joint(&mut h.app, hinge, false);
        assert!(h.app.dialog.is_some());
        assert_eq!(h.app.tree.picked_joints, [hinge], "the dialog guard must protect an actual joint selection");
        click(&mut h, "dialog:ui.length");
        h.step(&json!({"key": "Delete"})).unwrap();
        assert_eq!(h.app.session.doc.assembly.joints.len(), 2, "Delete belongs to the focused field");
        assert_eq!(h.app.tree.picked_joints, [hinge]);
        crate::delete::delete_selection(&mut h.app);
        assert_eq!(h.app.session.doc.assembly.joints.len(), 2, "a dialog must not delete a joint behind it");
        assert!(h.app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("dialog")), "the refusal says why");
        h.step(&json!({"key": "Escape"})).unwrap();
        let hinge = joint(&h, "Hinge");
        h.app.tree.picked_joints.clear();
        crate::dialogs_assembly::pick_joint(&mut h.app, hinge, false);
        assert_eq!(h.app.tree.picked_joints, [hinge]);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run_heavy("timeline.roll_to", json!({"position": 1})).unwrap();
        assert!(h.app.computing_since().is_some());
        crate::delete::delete_selection(&mut h.app);
        assert_eq!(h.app.session.doc.assembly.joints.len(), 2, "Delete must not race the pending history command");
        assert_eq!(features(&h), before);
    }

    #[test]
    fn delete_while_editing_that_joint_closes_edit_joint_and_deletes_it() {
        let mut h = assembly();
        let before = features(&h);
        let hinge = joint(&h, "Hinge");
        h.step(&json!({"click": {"handle": "row:Hinge"}, "double": true})).unwrap();
        h.frames(3);
        let editing = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(f))) => f.editing,
            _ => None,
        };
        assert_eq!(editing(&h), Some(hinge), "the double click opens Edit Joint");
        h.step(&json!({"key": "Delete"})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_none(), "Delete closes the Edit Joint it deletes the joint of");
        assert!(h.app.session.doc.assembly.joints.iter().all(|j| j.id != hinge));
        assert_eq!(h.app.session.doc.assembly.joints.len(), 1);
        assert_eq!(features(&h), before);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.assembly.joints.len(), 2);
        assert_eq!(features(&h), before);
        // The Browser menu's Delete on the same joint goes the same way.
        h.app.dialog = crate::dialogs_assembly::edit_joint(&h.app, hinge);
        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Joint { id: hinge });
        let item = items.iter().find(|i| i.label == "Delete").unwrap().clone();
        crate::context_menu::run_item(&mut h.app, &item, egui::pos2(0., 0.));
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.assembly.joints.len(), 1);
    }

    #[test]
    fn a_ctrl_joint_pick_does_not_leave_a_folder_as_the_delete_target() {
        let mut h = assembly();
        h.app.ui.show_browser = false;
        h.app.preferences.timeline_left = true;
        let feature = h.app.session.doc.features[0].id;
        let reply = h.app.run("timeline.group", json!({"name": "History", "features": [feature]})).unwrap();
        let group = solidcraft_engine::doc::ids::ObjectId::from_json(&reply["group"]).unwrap();
        h.app.tree.picked_timeline_groups.push(group);
        h.frames(3);
        let before = features(&h);
        let hinge = joint(&h, "Hinge");
        h.step(&json!({"click": {"handle": "timeline-joint:Hinge"}, "ctrl": true})).unwrap();
        h.frames(3);
        assert_eq!(h.app.tree.picked_joints, [hinge]);
        assert!(h.app.tree.picked_timeline_groups.is_empty());
        h.step(&json!({"key": "Delete"})).unwrap();
        assert!(h.app.session.doc.assembly.joints.iter().all(|joint| joint.id != hinge));
        assert!(h.app.session.doc.timeline_groups.iter().any(|folder| folder.id == group), "Delete must preserve the old folder");
        assert_eq!(features(&h), before);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.assembly.joints.len(), 2);
    }
}

/// Edit Joint Limits has its own id, so `ui.menuPick` tells it from Edit Joint, and it opens the
/// joint's dialog on its Limits (#10745).
#[test]
fn edit_joint_limits_opens_the_limits_and_has_its_own_id() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let items = context_menu::items(&h.app, &Target::Joint { id: hinge });
    let ids = |label: &str| items.iter().filter(|i| i.label == label).map(|i| i.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids("Edit Joint"), ["ui.editJoint"]);
    assert_eq!(ids("Edit Joint Limits"), ["ui.editJointLimits"]);

    for (item, limits) in [("ui.editJoint", false), ("ui.editJointLimits", true)] {
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        h.call("ui.menu", json!({"x": 150, "y": 400, "target": {"type": "joint", "id": hinge}}));
        assert_eq!(h.call("ui.menuPick", json!({"item": item}))["ok"], true, "{item}");
        h.frames(3);
        assert!(h.app.dialog.is_some(), "{item} opens the joint's dialog");
        assert_eq!(h.widget("Angle limits").is_some(), limits, "{item}: the Limits section open");
    }
}

fn limits_form(h: &mut Harness) -> &mut crate::dialogs_assembly::JointForm {
    let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(form)) = &mut h.app.dialog.as_mut().unwrap().kind else {
        panic!("expected Edit Joint");
    };
    form
}

#[test]
fn joint_limits_reopens_without_a_frame_gap_and_reach_preserves_the_edit() {
    let mut h = harness();
    h.app.start("joint.limits");
    h.frames(4);
    let first = limits_form(&mut h).limits_first_frame.unwrap();
    h.app.start("joint.limits");
    h.frames(2);
    assert!(limits_form(&mut h).limits_first_frame.unwrap() > first);
    h.app.start("joint.reach");
    assert_eq!(h.app.status.as_ref().unwrap().0, tr!("ui.reach_finish_edit"));
    let form = limits_form(&mut h);
    let original = form.kind;
    form.kind = crate::dialogs_assembly::TYPES.iter().position(|t| *t == "rigid").unwrap();
    h.frames(2);
    assert_eq!(limits_form(&mut h).limits_first_frame, None);
    limits_form(&mut h).kind = original;
    h.frames(2);
    assert_eq!(limits_form(&mut h).limits_first_frame, None);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn joint_limits_chooser_keeps_the_tool_in_the_detached_window() {
    let mut h = harness();
    h.app.run("joint.edit", json!({"joint": "Glue", "type": "slider"})).unwrap();
    let main = h.app.docs.views.active().id;
    let view = crate::documents::view_duplicate(&mut h.app, main).unwrap();
    h.app.run("tab.view.move_to_window", json!({"view": view})).unwrap();
    let window = h.app.docs.views.window_of(view).unwrap();
    crate::view_windows::with_strip(&mut h.app, Some(window), |app| {
        let rows = context_menu::items(app, &Target::JointLimits);
        context_menu::run_item(app, &rows[1], pos2(0.0, 0.0));
        assert_eq!(app.view_windows.child_tool_owner(app.docs.current_tab()), Some(window));
        Ok(())
    })
    .unwrap();
}

#[test]
fn suppressed_joints_are_still_editable_but_not_offered_for_motion() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    h.app.run("joint.edit", json!({"joint": hinge, "suppressed": true})).unwrap();
    assert!(crate::dialogs_assembly::limit_choices(&h.app).is_empty());
    assert!(crate::dialogs_assembly::edit_joint_limits(&h.app, hinge).is_some());
    for command in ["joint.limits", "joint.reach"] {
        h.app.start(command);
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.status.as_ref().unwrap().0, tr!("ui.joints_none_move"));
    }

    // Picking it gives Reach Point nothing to drag.
    h.app.tree.picked_joints = vec![hinge];
    h.app.status = None;
    h.app.start("joint.reach");
    assert_eq!(h.app.status.as_ref().unwrap().0, tr!("ui.joints_none_move"));

    // Joint Limits opens it while it is picked, also beside a joint that moves.
    h.app.run("joint.edit", json!({"joint": "Glue", "type": "slider"})).unwrap();
    let glue = id(&h, "Glue");
    for (picked, opens) in [(vec![], glue), (vec![hinge], hinge)] {
        h.app.tree.picked_joints = picked;
        h.app.start("joint.limits");
        h.frames(3);
        assert_eq!(limits_form(&mut h).editing, Some(opens));
        crate::dialogs::cancel(&mut h.app);
    }
}

/// #39151: Joint Limits started from the ribbon has no joint to work on. It opens the limits of the
/// picked joint, or of the only one that moves, and otherwise lists those that move. Reach Point
/// says to drag the part. Neither ends in the engine's "must be an id or a name".
#[test]
fn joint_limits_and_reach_point_work_from_the_ribbon() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let no_error = |h: &Harness| assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);

    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.start("joint.limits");
    // The scroll is animated.
    h.frames(30);
    assert!(h.widget("Angle limits").is_some(), "the hinge is the only joint that moves");
    let rect = |name: &str| crate::scenario::rect_of(name).unwrap_or_else(|| panic!("{name} is drawn"));
    let (form, limits) = (rect("dialog:body:viewport"), rect("dialog:control:Angle limits"));
    assert!(form.contains_rect(limits), "the form opens scrolled to them: {limits:?} in {form:?}");
    no_error(&h);
    crate::dialogs::cancel(&mut h.app);

    // The rigid joint has no limits: picked, it is not swapped for the hinge without asking.
    h.app.tree.picked_joints = vec![id(&h, "Glue")];
    h.app.start("joint.limits");
    h.frames(3);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.menu.target, Target::JointLimits);

    h.app.run("joint.edit", json!({"joint": "Glue", "type": "slider"})).unwrap();
    h.app.tree.picked_joints.clear();
    h.frames(2);
    let rows = context_menu::items(&h.app, &Target::JointLimits);
    assert_eq!(rows.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Hinge (Revolute)", "Glue (Slider)"]);
    h.app.start("joint.limits");
    h.frames(3);
    assert!(h.app.dialog.is_none(), "with two that move, the list asks which");
    let menu = h.call("ui.menu", json!({}));
    let items = &menu["result"]["items"];
    assert_ne!(items[0]["id"], items[1]["id"]);
    assert_eq!(h.call("ui.menuPick", json!({"item": items[1]["id"]}))["ok"], true);
    let glue = id(&h, "Glue");
    assert_eq!(limits_form(&mut h).editing, Some(glue));
    crate::dialogs::cancel(&mut h.app);

    h.app.tree.picked_joints = vec![hinge];
    h.app.start("joint.limits");
    h.frames(3);
    assert!(h.widget("Angle limits").is_some(), "the picked joint opens without the list");
    crate::dialogs::cancel(&mut h.app);

    let hint = |h: &mut Harness, id: &str| {
        h.app.status = None;
        h.app.start(id);
        h.frames(2);
        no_error(h);
        assert!(h.app.dialog.is_none(), "{id}");
        h.app.status.clone().map(|(text, ..)| text).unwrap_or_default()
    };
    assert_eq!(hint(&mut h, "joint.reach"), tr!("ui.reach_by_dragging"));
    h.app.run("assembly.drag_scope", json!({"scope": "none"})).unwrap();
    assert_eq!(hint(&mut h, "joint.reach"), tr!("ui.reach_enable_drag"));
    assert!(!crate::drag_scope::moves_parts(&h.app));
    for joint in ["Hinge", "Glue"] {
        h.app.run("joint.delete", json!({"joint": joint})).unwrap();
    }
    for id in ["joint.limits", "joint.reach"] {
        assert_eq!(hint(&mut h, id), tr!("ui.joints_none_move"), "{id}");
    }
}

/// #15331: a joint in the History renames in its row on a slower second click, as its browser
/// row does, and from its menu's Rename (the joint menu the History shares with the timeline).
#[test]
fn a_history_joint_renames_in_its_row_by_a_slow_click_or_its_menu() {
    let mut h = harness();
    h.app.run("view.history_layout", json!({"dock":"left"})).unwrap();
    h.frames(3);
    let hinge = id(&h, "Hinge");

    click(&mut h, "timeline-joint:Hinge");
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    assert!(h.app.menu.rename.is_none(), "the first click only picks the joint");
    h.frames(30);
    click(&mut h, "timeline-joint:Hinge");
    h.frames(30);
    assert!(matches!(
        h.app.menu.rename.as_ref(),
        Some(context_menu::Rename { what: context_menu::RenameWhat::Joint(j), inline: true, .. }) if *j == hinge
    ));
    assert!(crate::scenario::handle_at("history-joint-rename:Hinge").is_some(), "the name is edited in the History row");
    h.step(&json!({"text": "Pivot"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert!(h.app.menu.rename.is_none());
    assert_eq!(id(&h, "Pivot"), hinge);
    assert_eq!(h.app.tree.picked_joints, [hinge], "the renamed joint stays picked");

    // The shared joint menu has Rename, with F2 beside it, and it edits the name in the row.
    let kind = h.app.session.doc.assembly.joints.iter().find(|j| j.id == hinge).unwrap().kind;
    let items = crate::dialogs_assembly::joint_menu_items(&h.app, (hinge, kind, false));
    let rename = items.iter().find(|i| i.id == crate::dialogs_assembly::JOINT_MENU_RENAME).expect("the joint menu has Rename");
    assert_eq!(rename.shortcut, "F2");
    h.step(&json!({"click": {"handle": "timeline-joint:Pivot"}, "button": "right"})).unwrap();
    h.frames(3);
    for entry in ["Edit Joint", "Rename", "Suppress", "Delete"] {
        assert!(h.widget(entry).is_some(), "the History joint menu offers {entry}");
    }
    h.step(&json!({"widget": "Rename"})).unwrap();
    h.frames(3);
    assert!(matches!(
        h.app.menu.rename.as_ref(),
        Some(context_menu::Rename { what: context_menu::RenameWhat::Joint(j), inline: true, .. }) if *j == hinge
    ));
    assert!(crate::scenario::handle_at("history-joint-rename:Pivot").is_some(), "the menu's Rename edits the History row");
    h.step(&json!({"text": "Swivel"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert!(h.app.menu.rename.is_none());
    assert_eq!(id(&h, "Swivel"), hinge);
}

/// #15331: a joint in a placement's own Joints folder renames in its row on a slower second
/// click, as in the root's Joints folder.
#[test]
fn a_joint_in_a_placements_folder_renames_on_a_slow_second_click() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let b = h.app.session.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().id;
    // Only B's folder lists Hinge besides the root's, and `row:Hinge` is B's row (drawn last).
    h.app.tree.expanded.insert(format!("o:{b}/joints"));
    h.frames(3);

    click(&mut h, "row:Hinge");
    assert!(h.app.menu.rename.is_none(), "the first click only picks the joint");
    h.frames(30);
    click(&mut h, "row:Hinge");
    h.frames(30);
    assert!(matches!(
        h.app.menu.rename.as_ref(),
        Some(context_menu::Rename { what: context_menu::RenameWhat::Joint(j), inline: true, .. }) if *j == hinge
    ));
    assert!(crate::scenario::handle_at("rename:Hinge").is_some(), "the name is edited in B's row");
    h.step(&json!({"text": "Pivot"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert_eq!(id(&h, "Pivot"), hinge);
}

/// #15331: F2 renames the one joint picked in the browser, and the joint's menu shows F2.
#[test]
fn f2_renames_a_picked_joint() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let items = context_menu::items(&h.app, &Target::Joint { id: hinge });
    let rename = items.iter().find(|i| i.label == "Rename").unwrap_or_else(|| panic!("no Rename in {items:?}"));
    assert_eq!(rename.shortcut, "F2");

    click(&mut h, "row:Hinge");
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    h.step(&json!({"key": "F2"})).unwrap();
    h.frames(2);
    let what = h.app.menu.rename.as_ref().map(|r| (r.what.clone(), r.text.clone()));
    assert_eq!(what, Some((context_menu::RenameWhat::Joint(hinge), "Hinge".to_string())));
    h.step(&json!({"text": "Pivot"})).unwrap();
    h.frames(1);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(id(&h, "Pivot"), hinge);
}

// Constraints in the browser (#6061): a joint made as a constraint shows its rule, not its kind,
// and opens Constrain on it, not Edit Joint.

/// The harness's parts with a Mate between A and C (a constraint) beside Hinge and Glue.
fn with_mate() -> Harness {
    let mut h = harness();
    h.app.run("joint.delete", json!({"joint": "Glue"})).unwrap();
    h.app
        .run(
            "assembly.constraint.create",
            json!({"type": "mate", "name": "Mate1", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "C:1", "face": [70, 10, 0]}}),
        )
        .unwrap();
    h.frames(3);
    h
}

/// A name may have one or more copy numbers. The rule (including Center) takes priority over
/// the type of joint it is stored as. A similar name, or a name from another type, stays as typed.
#[test]
fn browser_names_follow_the_actual_joint_and_rule() {
    use crate::dialogs_assembly::{TYPES, browser_joint_name, joint_look, kind_label};
    use solidcraft_engine::doc::joints::{Constraint, JointKind};
    crate::i18n::install();
    let _ja = solidcraft_ui_text::scope("ja");
    let doc = solidcraft_engine::doc::Document::default();
    for ty in TYPES {
        let kind = JointKind::parse(ty).unwrap();
        let name = solidcraft_engine::cmd::automatic_joint_name(&doc, kind);
        let label = solidcraft_ui_text::locale().label(kind_label(kind));
        assert_ne!(label, kind_label(kind));
        assert_eq!(browser_joint_name(&name, kind, None), Some(format!("{label}ジョイント1")));
        assert_eq!(joint_look(kind, None).1, format!("{label}ジョイント"));
    }
    for (rule, name) in [
        (Constraint::Mate, "Mate"),
        (Constraint::Flush, "Flush"),
        (Constraint::Distance, "Distance"),
        (Constraint::Concentric, "Concentric"),
        (Constraint::Insert, "Insert"),
        (Constraint::Parallel, "Parallel"),
        (Constraint::Perpendicular, "Perpendicular"),
        (Constraint::Angle, "Angle"),
        (Constraint::Tangent, "Tangent"),
        (Constraint::PointOnAxis, "Point on axis"),
        (Constraint::Center, "Center"),
    ] {
        let shown = browser_joint_name(&format!("{name}12 (2)(3)"), JointKind::Planar, Some(rule));
        assert_eq!(shown, Some(format!("{}12 (2)(3)", crate::dialogs_constrain::label(rule))));
    }
    for name in ["Mate", "Mate0", "Mate01", "Mate１", "Mate 2", "Mate1(2)", "Mate1 (0)", "Mate1 (2) extra", "My Mate1", "Flush1"] {
        assert_eq!(browser_joint_name(name, JointKind::Planar, Some(Constraint::Mate)), None, "{name}");
    }
    assert_eq!(browser_joint_name("Hinge", JointKind::Revolute, None), None);
    assert_eq!(browser_joint_name("Rigid Joint1", JointKind::Revolute, None), None);
    let _en = solidcraft_ui_text::scope("en");
    assert_eq!(browser_joint_name("Mate1", JointKind::Planar, Some(Constraint::Mate)), None);
}

/// Changing the language changes what is painted, without renaming the joint or its automation handle.
#[test]
fn japanese_browser_shows_the_rule_and_joint_names_without_renaming_them() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30), ("C", 60)], |id, p| h.app.run(id, p).unwrap());
    h.app
        .run(
            "joint.create",
            json!({"type": "revolute", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "B:1", "face": [40, 10, 0]}}),
        )
        .unwrap();
    h.app
        .run(
            "assembly.constraint.create",
            json!({"type": "mate", "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": "C:1", "face": [70, 10, 0]}}),
        )
        .unwrap();
    let mate = id(&h, "Mate1");
    let hinge = id(&h, "Revolute Joint1");
    let painted = |h: &Harness, label: &str| {
        let mut found = false;
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                found |= matches!(shape, egui::Shape::Text(t) if t.galley.text() == label);
            });
        }
        found
    };
    h.app.preferences.language = "ja".into();
    let evidence = std::env::var_os("SOLIDCRAFT_BROWSER_JOINT_NAMES_EVIDENCE");
    if evidence.is_some() {
        // The offscreen harness normally installs bundled fonts only. Include the desktop CJK fallback.
        crate::fonts::setup_fonts_for(&h.ctx, "ja", "");
    }
    h.app.preferences.browser_width = 350.0;
    for (width, height) in [(1280, 720), (900, 600)] {
        h.call("ui.resize", json!({"width": width, "height": height}));
        h.frames(3);
        h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
        h.step(&json!({"move":{"handle":"row:Mate1"}})).unwrap();
        h.frames(6);
        if let Some(dir) = &evidence {
            h.picture().save(std::path::Path::new(dir).join(format!("browser-{width}.png"))).unwrap();
        }
        assert!(painted(&h, "合致1"), "missing the Mate label at {width}");
        assert!(painted(&h, "回転ジョイント1"), "missing the Revolute label at {width}");
        assert!(crate::scenario::handle_at("row:Mate1").is_some());
    }
    assert_eq!(id(&h, "Mate1"), mate);
    assert_eq!(id(&h, "Revolute Joint1"), hinge);
    h.app.preferences.language = "en".into();
    h.frames(3);
    assert!(painted(&h, "Mate1") && painted(&h, "Revolute Joint1"));
}

/// The Browser highlights the matching text in the name it paints. A number matches both
/// spellings, so it can stay highlighted in Japanese. Wildcards have no highlighted span.
#[test]
fn a_joint_search_shows_the_stored_match_only_when_the_translation_lacks_it() {
    use egui::epaint::text::ByteRangeExt;

    let mut h = with_mate();
    let mate = id(&h, "Mate1");
    h.app.preferences.language = "ja".into();
    for (query, label, expected) in
        [("mAtE", "Mate1", Some("Mate")), ("1", "合致1", Some("1")), ("ing", "Hinge", Some("ing")), ("Mate*", "合致1", None), ("", "合致1", None)]
    {
        h.app.tree.search.show();
        h.app.tree.search.text = query.to_owned();
        h.frames(3);
        let mut painted = false;
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(t) = shape
                    && t.galley.text() == label
                {
                    let strong = t.galley.job.sections.iter().find(|s| s.format.font_id == crate::ui_kit::type_face::semibold(s.format.font_id.size));
                    painted |= strong.map(|s| s.byte_range.slice(label)) == expected;
                }
            });
        }
        assert!(painted, "{query:?} should show {label} with {expected:?} emphasized");
        assert_eq!(id(&h, "Mate1"), mate);
    }
}

/// Every rule has its own icon (two of them aliases of the sketch constraints' masters) and its own
/// tooltip; a plain joint keeps the joint icon and names its kind.
#[test]
fn a_constraint_row_shows_its_rule() {
    use solidcraft_engine::doc::joints::{Constraint, JointKind};
    crate::i18n::install();
    let (icon, tip) = crate::dialogs_assembly::joint_look(JointKind::Planar, Some(Constraint::Mate));
    assert_eq!(icon, "constraint_mate");
    assert_eq!(tip, tr!("constrain.row_tip", rule = crate::dialogs_constrain::label(Constraint::Mate)));
    assert!(!tip.to_lowercase().contains("planar"), "{tip}");
    assert_eq!(crate::dialogs_assembly::joint_look(JointKind::Planar, None), ("joint", "Planar joint".to_string()));
    let mut icons = std::collections::BTreeSet::new();
    for c in Constraint::ALL {
        let (icon, _) = crate::dialogs_assembly::joint_look(JointKind::Rigid, Some(c));
        assert!(!solidcraft_look::icons::SET.resolve(icon).placeholder, "{c:?}: no icon {icon}");
        icons.insert(icon);
    }
    assert_eq!(icons.len(), Constraint::ALL.len(), "each rule has its own icon");
    // A placement's Joints folder carries the rule too.
    let h = with_mate();
    let a = h.app.session.doc.occurrences.iter().find(|o| o.name == "A:1").unwrap().id;
    let listed = crate::dialogs_assembly::placement_joints(&h.app.session.doc, &[a]);
    let mate = listed.iter().find(|j| j.name == "Mate1").unwrap();
    assert_eq!((mate.kind, mate.constraint), (JointKind::Planar, Some(Constraint::Mate)));
    assert_eq!(listed.iter().find(|j| j.name == "Hinge").unwrap().constraint, None);
}

/// A double-click on a constraint's row opens Constrain loaded on it; on a joint's row, Edit Joint.
#[test]
fn a_double_click_on_a_constraint_opens_constrain() {
    let mut h = with_mate();
    let mate = id(&h, "Mate1");
    h.step(&json!({"click": {"handle": "row:Mate1"}, "double": true})).unwrap();
    h.frames(3);
    let loaded = match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Constrain(f))) => f.editing.as_ref().map(|e| e.0),
        _ => None,
    };
    assert_eq!(loaded, Some(mate), "the double click opens Constrain on the constraint");
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs.iter().take(2).all(|i| i.items.len() == 1), "its references are picked: {:?}", d.inputs);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    let hinge = id(&h, "Hinge");
    h.step(&json!({"click": {"handle": "row:Hinge"}, "double": true})).unwrap();
    h.frames(3);
    let editing = match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(f))) => f.editing,
        _ => None,
    };
    assert_eq!(editing, Some(hinge), "a joint still opens Edit Joint");
}

/// The menu's Edit opens Constrain on a constraint too.
#[test]
fn the_menu_edits_a_constraint_in_constrain() {
    let mut h = with_mate();
    let mate = id(&h, "Mate1");
    let dialog = crate::dialogs_assembly::open_joint(&h.app, mate).expect("a dialog");
    assert!(matches!(dialog.kind, crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Constrain(_))));
    let hinge = id(&h, "Hinge");
    let dialog = crate::dialogs_assembly::open_joint(&h.app, hinge).expect("a dialog");
    assert!(matches!(dialog.kind, crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(_))));
    assert!(crate::dialogs_constrain::edit_constraint(&h.app, hinge).is_none(), "a joint isn't a constraint");
    h.frames(1);
}

/// The right-click menu names a constraint's Edit as Edit Constraint, under its rule's icon, and
/// picking it opens Constrain loaded on it; a joint's menu keeps Edit Joint.
#[test]
fn the_context_menu_edits_a_constraint_in_constrain() {
    let mut h = with_mate();
    let mate = id(&h, "Mate1");
    let items = context_menu::items(&h.app, &Target::Joint { id: mate });
    let edit = items.iter().find(|i| i.id == "ui.editJoint").expect("an Edit entry");
    assert_eq!(edit.label, "Edit Constraint");
    assert_eq!(edit.icon, "constraint_mate");
    let hinge = id(&h, "Hinge");
    let items = context_menu::items(&h.app, &Target::Joint { id: hinge });
    assert_eq!(items.iter().find(|i| i.id == "ui.editJoint").map(|i| i.label.as_str()), Some("Edit Joint"));

    h.call("ui.menu", json!({"x": 150, "y": 400, "target": {"type": "joint", "id": mate}}));
    assert_eq!(h.call("ui.menuPick", json!({"item": "ui.editJoint"}))["ok"], true);
    h.frames(3);
    let loaded = match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Constrain(f))) => f.editing.as_ref().map(|e| e.0),
        _ => None,
    };
    assert_eq!(loaded, Some(mate), "Edit Constraint opens Constrain on the constraint");
}

/// #27039: a joint the solve leaves out (its face gone) carries the error mark of a failed
/// feature on its Browser row and its History tile, a folded Joints folder and joint group carry
/// it too, and the joints that still hold carry none. Undo mends the joint and the marks go.
#[test]
fn a_joint_in_error_is_marked_in_the_browser_and_the_history() {
    let mut h = harness();
    let b = h.app.session.doc.components.iter().find(|c| c.name == "B").unwrap().id;
    let box_b = h.app.session.doc.features.iter().find(|f| f.component == b).unwrap().id;
    let marks = |of: &str| ["error", "warning"].map(|kind| crate::scenario::handle_at(&format!("status:{kind}:{of}")).is_some());
    assert_eq!(marks("Hinge"), [false, false], "a healthy joint has no mark");

    // Hinge's face on B goes with B's box.
    h.app.run("timeline.suppress", json!({"feature": box_b})).unwrap();
    h.frames(3);
    let why = h.app.session.joint_issues().errors.get(&id(&h, "Hinge")).cloned().unwrap_or_default();
    assert!(why.contains("no longer exists"), "{:?}", h.app.session.joint_issues());
    assert_eq!(marks("Hinge"), [true, false], "Hinge's row is marked in error");
    assert_eq!(marks("timeline-joint:Hinge"), [true, false], "and its History tile");
    assert_eq!(marks("Glue"), [false, false], "Glue still holds");
    assert_eq!(marks("timeline-joint:Glue"), [false, false]);
    let tip = crate::dialogs_assembly::joint_status_tip(&h.app, id(&h, "Hinge"), "Hinge", "Revolute joint", "").unwrap();
    assert!(tip.error.as_deref().is_some_and(|e| e.contains("no longer exists")), "the tooltip says why: {tip:?}");
    assert!(tip.head.contains("Hinge"), "{tip:?}");

    // Folded, the root Joints folder and the History's joint group carry the mark.
    // The placements' own Joints folders (closed, so marked too) go with the placements' rows.
    h.app.preferences.browser_components_open = false;
    h.frames(3);
    assert_eq!(marks("Joints"), [false, false], "the open root Joints folder shows its rows' marks, not its own");
    let start_open = crate::browser::rows_start_open(&h.app);
    crate::browser::toggle(&mut h.app, "c0/joints", start_open);
    h.frames(3);
    assert!(!crate::browser::is_open(&h.app, "c0/joints", start_open));
    assert_eq!(marks("Joints"), [true, false], "the folded Joints folder is marked");
    assert_eq!(h.call("ui.prefs", json!({"history_group_joints": true}))["ok"], true);
    h.frames(3);
    let grouped = crate::scenario::handles("status:error:").into_iter().any(|(handle, _)| handle.starts_with("status:error:timeline:joints"));
    assert!(grouped, "the folded joint group is marked: {:?}", crate::scenario::handles("status:"));

    // A suppressed joint is left out on purpose: no mark.
    assert_eq!(crate::dialogs_assembly::joint_status(&h.app, id(&h, "Hinge"), true), None);

    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert!(h.app.session.joint_issues().is_empty(), "{:?}", h.app.session.joint_issues());
    assert!(crate::scenario::handles("status:error:").is_empty(), "every mark goes: {:?}", crate::scenario::handles("status:"));
}

/// #31221: an annotation plane on XY offset by `1 - w` in an inch design (`w` at 0.2 in) is drawn
/// where the features would put that plane, 0.8 in (20.32 mm) up, not at the millimetre reading
/// (-4.08 mm).
#[test]
fn an_annotation_plane_offset_beside_a_parameter_is_drawn_in_the_designs_unit() {
    use solidcraft_engine::doc::annotations::{AnnotationPlane, PlaneSource};
    let mut h = Harness::new();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("parameters.add", json!({"name": "w", "expression": "0.2"})).unwrap();
    let doc = h.app.session.doc_mut();
    let id = doc.allocate_id().unwrap();
    let on = solidcraft_engine::doc::PlaneRef::Offset {
        base: Box::new(solidcraft_engine::doc::PlaneRef::Origin { name: "XY".into() }),
        distance: solidcraft_engine::doc::expr::Expr::new("1 - w"),
    };
    doc.annotations.planes.push(AnnotationPlane {
        id,
        component: 0,
        name: "Shelf".into(),
        on: PlaneSource::Plane { plane: on },
        sketch: solidcraft_engine::doc::sketch::Sketch::new(),
        frames: Vec::new(),
        datums: Vec::new(),
        hidden: false,
    });
    let z = crate::model_annotations::plane_of(&h.app, id).map_or(f64::NAN, |p| p.origin.z);
    assert!((z - 20.32).abs() < 1e-9, "the annotation plane is drawn at z {z}");
}

/// RFC 0025: beside Joints, a component with annotation planes gets an Annotations folder; each
/// plane is a row with its eye, and the folder's eye hides them all.
#[test]
fn an_annotations_folder_lists_the_planes_and_its_eyes_hide_them() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    assert!(crate::scenario::handle_at("row:Annotations").is_none());
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("row:Annotations").is_none(), "no annotations, no folder");
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("row:Annotations").is_some(), "{:?}", crate::browser::drawn_rows());
    assert!(crate::scenario::handle_at("row:Front").is_some());
    assert!(crate::scenario::handle_at("row:[A]").is_some());
    assert_eq!(crate::model_annotations::placed(&h.app).len(), 1, "the datum is drawn on the model");
    click(&mut h, "eye:Front");
    assert!(h.app.session.doc.annotations.planes[0].hidden, "the plane's eye hides it, one undo step");
    assert!(crate::model_annotations::placed(&h.app).is_empty());
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    click(&mut h, "eye:Annotations");
    assert!(h.app.session.folder_hidden("c0/annotations"));
    assert!(!h.app.session.doc.annotations.planes[0].hidden, "the folder's eye leaves each plane's own");
}

/// A double-click on an annotation plane's row enters Annotate mode on it, and its row reads
/// selected while it is the mode's plane; a double-click on a datum's row opens it in its tool.
#[test]
fn a_double_click_on_an_annotation_plane_annotates_on_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let datum = h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]})).unwrap()["id"].as_u64();
    h.frames(3);
    h.step(&json!({"click": {"handle": "row:Front"}, "double": true})).unwrap();
    h.frames(3);
    assert!(h.app.session.annotating());
    assert_eq!(h.app.session.annotation_plane_active(), Some(plane));
    assert_eq!(h.app.ui.tab, "ANNOTATE");
    h.step(&json!({"click": {"handle": "row:[A]"}, "double": true})).unwrap();
    h.frames(3);
    assert_eq!(crate::model_gdt::editing(&h.app), datum, "the datum opens in its tool");
}

/// RFC 0025 §5.2: the Annotations folder's menu shows or hides one kind of annotation at a time,
/// one undo step each, and the view leaves out the kind it hides.
#[test]
fn the_annotations_folder_menu_hides_one_kind_at_a_time() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [0, -10]})).unwrap();
    h.app
        .run(
            "annotation.frame.add",
            json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [90, 20], "characteristic": "flatness", "tolerance_mm": 0.1}),
        )
        .unwrap();
    h.frames(3);
    let labels = |h: &Harness| crate::model_annotations::folder_items(&h.app, 0).into_iter().take(3).map(|i| i.label).collect::<Vec<_>>();
    assert_eq!(labels(&h), ["Hide Dimensions", "Hide Frames", "Hide Datums"]);
    let frames = crate::model_annotations::folder_items(&h.app, 0).swap_remove(1);
    let steps = h.app.session.undo.len();
    h.app.run(&frames.id, frames.params.unwrap_or_default()).unwrap();
    assert!(h.app.session.folder_hidden("c0/annotations/frames"));
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    assert_eq!(labels(&h), ["Hide Dimensions", "Show Frames", "Hide Datums"]);
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0)));
    let shown: Vec<_> = crate::model_annotations::placed(&h.app)
        .iter()
        .filter(|p| crate::model_annotations::hit(&h.app, &proj, crate::model_annotations::screen_rect(&h.app, p, &proj).unwrap().center()).is_some())
        .map(|p| p.kind)
        .collect();
    assert_eq!(shown, [crate::model_annotations::Kind::Datum], "the frame is left out, the datum stays");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!h.app.session.folder_hidden("c0/annotations/frames"));
}

/// A frame's and datum's box is sized on screen, never in model space: zooming out on a small part
/// leaves it as big as it was, it never shrinks below the readable size, it grows with a big view
/// and with the UI scale, and a click finds it where it is drawn.
#[test]
fn model_annotations_keep_a_readable_size_on_screen_at_any_zoom() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Small"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [20, 0, 5]}, "at": [-60, -40]})).unwrap();
    h.app
        .run(
            "annotation.frame.add",
            json!({"plane": plane, "controls": {"face": [20, 0, 5]}, "at": [80, 40], "characteristic": "flatness", "tolerance_mm": 0.02}),
        )
        .unwrap();
    h.frames(3);
    let view = |w: f32, ht: f32| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, ht));
    let rects = |h: &Harness, proj: &crate::viewport::Proj| {
        crate::model_annotations::placed(&h.app)
            .iter()
            .map(|p| (p.id, crate::model_annotations::screen_rect(&h.app, p, proj).expect("in front of the camera")))
            .collect::<Vec<_>>()
    };
    let sizes =
        |h: &Harness, rect: egui::Rect| rects(h, &crate::viewport::projection(&h.app, rect)).iter().map(|(_, r)| r.size()).collect::<Vec<_>>();
    let small = view(1280.0, 720.0);
    // A click finds each where it is drawn, its panel margin included.
    let proj = crate::viewport::projection(&h.app, small);
    for (id, r) in rects(&h, &proj) {
        for at in [r.center(), r.left_top() + egui::vec2(-2.0, -2.0)] {
            assert_eq!(crate::model_annotations::hit(&h.app, &proj, at).map(|(hit, _)| hit), Some(id), "a click at {at:?} on {r:?}");
        }
    }
    let near = sizes(&h, small);
    assert_eq!(near.len(), 2);
    // The text is at least 16 points high: the datum box (about twice the text) is well over it.
    assert!(near.iter().all(|s| s.y >= 24.0), "readable in a small window: {near:?}");
    h.app.cam.distance *= 20.0;
    h.app.cam_anim = None;
    let far = sizes(&h, small);
    assert_eq!(near, far, "zooming out leaves the boxes as big on screen");
    let big = sizes(&h, view(4000.0, 2340.0));
    assert!(big.iter().zip(&near).all(|(b, n)| b.y > n.y * 3.0), "a big view draws them bigger: {big:?} vs {near:?}");
    h.app.preferences.ui_scale = 2.0;
    let scaled = sizes(&h, view(4000.0, 2340.0));
    assert!(scaled.iter().zip(&big).all(|(s, b)| s.y > b.y * 1.5), "they follow the UI scale: {scaled:?} vs {big:?}");
}

/// A design with the timeline away: its buttons are filled in the ink of the annotations.
fn no_timeline() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_timeline = false;
    h
}

/// #39544's plate: 80 × 40 × `height` mm, 10 at first, with an annotation plane on the front view.
fn plate_with_a_front_plane() -> (Harness, u64) {
    let mut h = no_timeline();
    h.app.run("parameters.add", json!({"name": "height", "expression": "10", "unit": "mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": "height", "body_name": "Plate"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    (h, plane)
}

/// Turns `h` to the standard view `view` and lets it draw.
fn look(h: &mut Harness, view: &str) {
    h.call("ui.view", json!({"view": view}));
    h.settle();
    h.frames(2);
}

/// The flat face of `body` with normal `normal`, picked at `at`.
fn flat_face(h: &Harness, body: &str, normal: [f64; 3], at: [f64; 3]) -> Sel {
    use solidcraft_engine::geom::prelude::*;
    let world = crate::open_meshing::shown_world(&h.app);
    let on = world.body(body).unwrap();
    let faces = |i: &usize| crate::viewport::cover_plane(on, *i).is_some_and(|p| p.normal().dist(normal.into()) < 1e-9);
    Sel::Face { body: body.into(), index: (0..6).find(faces).unwrap(), point: at.into() }
}

/// What a leader in `ink` ends with at `at` on the model: a dot there, an arrowhead with its tip there, or a
/// datum's triangle with the middle of its base there.
fn leader_sign(h: &Harness, ink: egui::Color32, at: Vec3) -> Option<&'static str> {
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let end = proj.to_screen(at).expect("in front of the camera");
    let near = |p: egui::Pos2| p.distance(end) < 0.1;
    h.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Circle(dot) if dot.fill == ink && near(dot.center) => Some("dot"),
        egui::Shape::Path(path) if path.closed && path.fill == ink => match path.points[..] {
            [a, b, c] if near(a) || near(b) || near(c) => Some("arrowhead"),
            [a, b, c] if near(a.lerp(b, 0.5)) || near(b.lerp(c, 0.5)) || near(c.lerp(a, 0.5)) => Some("triangle"),
            _ => None,
        },
        _ => None,
    })
}

/// The datum triangle drawn in `ink` whose base has its middle at `at` on the model: its apex, then the two
/// corners of its base.
fn datum_triangle(h: &Harness, ink: egui::Color32, at: Vec3) -> Option<[egui::Pos2; 3]> {
    let end = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()).to_screen(at).expect("in front of the camera");
    h.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Path(path) if path.closed && path.fill == ink => match path.points[..] {
            [apex, a, b] if a.lerp(b, 0.5).distance(end) < 0.1 => Some([apex, a, b]),
            _ => None,
        },
        _ => None,
    })
}

/// RFC 0025 §5.3 (#39544): a frame's leader on a face the view sees edge-on ends with an arrowhead, as on
/// an edge; on one seen as a face, with a dot. The tool's preview ends as the placed one does.
#[test]
fn a_frame_on_a_face_seen_edge_on_ends_with_an_arrowhead() {
    let (mut h, plane) = plate_with_a_front_plane();
    let mut frame = |face: [f64; 3], at: [f64; 2]| {
        let frame = json!({"plane": plane, "controls": {"face": face}, "at": at, "characteristic": "flatness", "tolerance_mm": 0.05});
        h.app.run("annotation.frame.add", frame).unwrap()["id"].as_u64().unwrap()
    };
    let (front, top) = ([15.0, 0.0, 5.0], [70.0, 20.0, 10.0]);
    let (_, on_top) = (frame(front, [24.0, 19.0]), frame(top, [60.0, 30.0]));
    let signs = |h: &Harness, ink| [front, top].map(|at| leader_sign(h, ink, at.into()));
    let ink = solidcraft_theme::Tokens::get().text;
    // From the front, the front face is seen square on and the top face as a line.
    look(&mut h, "front");
    assert_eq!(signs(&h, ink), [Some("dot"), Some("arrowhead")], "from the front");
    look(&mut h, "iso");
    assert_eq!(signs(&h, ink), [Some("dot"), Some("dot")], "both faces seen");
    look(&mut h, "front");
    // The one on the top face, edited: its own end, then each face picked for it.
    let accent = solidcraft_theme::Tokens::get().accent;
    crate::model_gdt::edit(&mut h.app, on_top);
    h.frames(3);
    assert_eq!(signs(&h, accent), [None, Some("arrowhead")], "the preview of the placed one");
    for (at, normal, expected) in [(top, [0.0, 0.0, 1.0], [None, Some("arrowhead")]), (front, [0.0, -1.0, 0.0], [Some("dot"), None])] {
        let face = flat_face(&h, "Plate", normal, at);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![face];
        h.frames(3);
        assert_eq!(signs(&h, accent), expected, "the preview with the face at {at:?} picked");
    }
}

/// #39544: on a curved face too the tool's preview ends as the placed frame does, by the face's exact normal
/// where the leader ends. A rod of radius 10 round z, 30 high: from the front the middle of its wall at
/// (0, -10, 15) has the normal (0, -1, 0), along the look, so a dot, and its outline at (-10, 0, 15) has
/// (-1, 0, 0), square to the look, so an arrowhead. From above the whole wall is seen as a line, and the first
/// point has an arrowhead too. Each is picked 0.03 mm inside the wall, as on the flat facets drawn for it, and
/// its end is looked up once, however the view turns: not again where it was picked before, nor once placed.
#[test]
fn a_frame_on_a_curved_face_ends_in_the_preview_as_it_does_once_placed() {
    let mut h = no_timeline();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 30, "body_name": "Rod"})).unwrap();
    let mut frame = |view: &str, at: [f64; 2]| {
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": view}})).unwrap()["plane"].as_u64().unwrap();
        let wall = json!({"face": [6, 8, 15]});
        let frame = json!({"plane": plane, "controls": wall, "at": at, "characteristic": "cylindricity", "tolerance_mm": 0.05});
        h.app.run("annotation.frame.add", frame).unwrap()["id"].as_u64().unwrap()
    };
    // Each box is on the side of the rod its leader ends on, so the rod doesn't hide the sign.
    let (front, top) = (frame("front", [-60.0, 40.0]), frame("top", [20.0, -40.0]));
    let (ink, accent) = (solidcraft_theme::Tokens::get().text, solidcraft_theme::Tokens::get().accent);
    let looked_up = solidcraft_engine::doc::annotations::leader_end_calls;
    let (outline, middle): ([f64; 3], [f64; 3]) = ([-10.0, 0.0, 15.0], [0.0, -10.0, 15.0]);
    let picks = [("front", front, middle, "dot", 1), ("front", front, outline, "arrowhead", 1), ("top", top, middle, "arrowhead", 0)];
    for (view, frame, end, expected, asked) in picks {
        look(&mut h, view);
        crate::model_gdt::edit(&mut h.app, frame);
        let wall = crate::open_meshing::shown_world(&h.app).body("Rod").unwrap().body.faces_within(end.into(), 1e-6).unwrap()[0].0;
        let picked = [end[0] * 0.997, end[1] * 0.997, end[2]];
        let before = looked_up();
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Face { body: "Rod".into(), index: wall, point: picked.into() }];
        h.frames(3);
        look(&mut h, "iso");
        look(&mut h, view);
        assert_eq!(leader_sign(&h, accent, end.into()), Some(expected), "the preview at {end:?} from the {view}");
        assert_eq!(looked_up() - before, asked, "look-ups for the pick at {end:?} from the {view}");
        let d = h.app.dialog.take().unwrap();
        let crate::dialogs::Kind::ModelGdt(k) = &d.kind else { panic!("the GD&T tool") };
        crate::model_gdt::run(&mut h.app, k, &d.inputs).unwrap();
        look(&mut h, view);
        assert_eq!(leader_sign(&h, ink, end.into()), Some(expected), "placed at {end:?} from the {view}");
        assert_eq!(looked_up() - before, asked, "the placed one's end is the one the preview looked up");
    }
}

/// The placed annotations' ends are looked up again only for a changed body, however often the design changes:
/// a change to another body looks up none, one to their own looks them all up in one call, and the arrow
/// follows the face.
#[test]
fn a_change_to_another_body_looks_up_no_placed_leader_again() {
    let (mut h, plane) = plate_with_a_front_plane();
    h.app.run("parameters.add", json!({"name": "other", "expression": "10", "unit": "mm"})).unwrap();
    h.app
        .run("solid.box", json!({"length": 10, "width": 10, "height": "other", "corner": [120, 0, 0], "operation": "new", "body_name": "Other"}))
        .unwrap();
    for (face, at) in [([15.0, 0.0, 5.0], [24.0, 45.0]), ([70.0, 20.0, 10.0], [60.0, 55.0])] {
        let frame = json!({"plane": plane, "controls": {"face": face}, "at": at, "characteristic": "flatness", "tolerance_mm": 0.05});
        h.app.run("annotation.frame.add", frame).unwrap();
    }
    look(&mut h, "front");
    let ink = solidcraft_theme::Tokens::get().text;
    let looked_up = solidcraft_engine::doc::annotations::leader_end_calls;
    for (name, value, top, asked) in [("other", "20 mm", 10.0, 0), ("height", "30 mm", 30.0, 1), ("other", "15 mm", 30.0, 0)] {
        let before = looked_up();
        h.app.run("parameters.change", json!({"name": name, "expression": value})).unwrap();
        look(&mut h, "front");
        let signs = [[15.0, 0.0, 5.0], [70.0, 20.0, top]].map(|at| leader_sign(&h, ink, at.into()));
        assert_eq!(signs, [Some("dot"), Some("arrowhead")], "{name} at {value}");
        assert_eq!(looked_up() - before, asked, "look-ups with {name} at {value}");
    }
}

/// In perspective a point is seen along its own line from the eye (#39544). With the eye at (0, -100, 10)
/// and the view towards the origin, a plate's top face at z = 10 is level with the eye: a line, though the
/// view's direction is atan(10 / 100) = 5.7° off it. The parallel view in that direction sees it as a face.
#[test]
fn a_face_level_with_the_eye_is_seen_edge_on_in_perspective_only() {
    use solidcraft_engine::geom::prelude::*;
    let (mut h, plane) = plate_with_a_front_plane();
    let top = [10.0, 20.0, 10.0];
    let frame = json!({"plane": plane, "controls": {"face": top}, "at": [24, 19], "characteristic": "flatness", "tolerance_mm": 0.05});
    let frame = h.app.run("annotation.frame.add", frame).unwrap()["id"].as_u64().unwrap();
    look(&mut h, "front");
    h.app.ui.auto_ortho_faces = false;
    h.app.cam.target = Vec3::ZERO;
    h.app.cam.pitch = cad_geom::det::atan2(10.0, 100.0);
    h.app.cam.distance = 10100f64.sqrt();
    let (ink, accent) = (solidcraft_theme::Tokens::get().text, solidcraft_theme::Tokens::get().accent);
    for (perspective, expected) in [(true, "arrowhead"), (false, "dot")] {
        h.app.ui.perspective = perspective;
        h.frames(3);
        assert_eq!(leader_sign(&h, ink, top.into()), Some(expected), "perspective {perspective}");
        // The tool's preview: of the placed one, then with the face picked again.
        crate::model_gdt::edit(&mut h.app, frame);
        h.frames(3);
        assert_eq!(leader_sign(&h, accent, top.into()), Some(expected), "its preview, perspective {perspective}");
        let face = flat_face(&h, "Plate", [0.0, 0.0, 1.0], top);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![face];
        h.frames(3);
        assert_eq!(leader_sign(&h, accent, top.into()), Some(expected), "the preview with the face picked, perspective {perspective}");
        assert_eq!(h.app.view_fov() > 0.0, perspective);
        assert!(h.app.cam.eye().dist(Vec3::new(0.0, -100.0, 10.0)) < 1e-9, "the eye stays level with the face");
        h.app.dialog = None;
    }
}

/// #39544: a datum on a plate's top face stays on it when the plate gets higher, and has no leader when
/// its box stands on its end.
#[test]
fn a_datum_stays_on_its_face_when_a_change_moves_it() {
    let (mut h, plane) = plate_with_a_front_plane();
    let datum = json!({"plane": plane, "controls": {"face": [60, 20, 10]}, "at": [60, 19]});
    let datum = h.app.run("annotation.datum.add", datum).unwrap()["id"].as_u64().unwrap();
    look(&mut h, "front");
    let ink = solidcraft_theme::Tokens::get().text;
    let signs = |h: &Harness| [10.0, 30.0].map(|z| leader_sign(h, ink, Vec3::new(60.0, 20.0, z)));
    assert_eq!(signs(&h), [Some("triangle"), None], "10 mm high");
    h.app.run("parameters.change", json!({"name": "height", "expression": "30 mm"})).unwrap();
    h.frames(3);
    assert_eq!(signs(&h), [None, Some("triangle")], "30 mm high");
    h.app.run("annotation.datum.edit", json!({"datum": datum, "set": {"at": [60, 30]}})).unwrap();
    h.frames(3);
    assert!(crate::model_annotations::drawn_rect(datum).is_some(), "the box is drawn");
    assert_eq!(signs(&h), [None, None], "no leader under the box");
}

/// #39544: an annotation on the outline of what is in front of it is not dimmed, whichever way its point on
/// screen is rounded, and one that something rises past is, by however little. From the front a plate's top is a
/// line, and signs with leaders from below it are over the plate's front: a datum's triangle and a frame's
/// arrowhead on the top, and an arrowhead on its back edge. A dot on the wall behind, level with the top, has its
/// upper half above the plate. A micrometre is some thousandths of a point here, the rounding a few
/// ten-thousandths at most.
#[test]
fn an_annotation_on_the_outline_is_dimmed_only_behind_a_body_that_rises_past_it() {
    let (mut h, plane) = plate_with_a_front_plane();
    h.app.run("parameters.add", json!({"name": "cover", "expression": "5", "unit": "mm"})).unwrap();
    for (name, depth, y, height) in [("Wall", 10, 60, json!(50)), ("Cover", 10, -20, json!("cover"))] {
        let body = json!({"length": 80, "width": depth, "height": height, "corner": [0, y, 0], "operation": "new", "body_name": name});
        h.app.run("solid.box", body).unwrap();
    }
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [10, 20, 10]}, "at": [10, -20]})).unwrap();
    for (controls, x) in [(json!({"face": [25, 20, 10]}), 20), (json!({"edge": {"edge": [40, 40, 10]}}), 38), (json!({"face": [70, 60, 30]}), 65)] {
        let frame = json!({"plane": plane, "controls": controls, "at": [x, -20], "characteristic": "flatness", "tolerance_mm": 0.05});
        h.app.run("annotation.frame.add", frame).unwrap();
    }
    look(&mut h, "front");
    let full = solidcraft_theme::Tokens::get().text;
    let dimmed = |h: &mut Harness, change: &str, to: f64, top: f64| {
        h.app.run("parameters.change", json!({"name": change, "expression": format!("{to} mm")})).unwrap();
        h.frames(3);
        let ends = [([10.0, 20.0, top], "triangle"), ([25.0, 20.0, top], "arrowhead"), ([40.0, 40.0, top], "arrowhead"), ([70.0, 60.0, 30.0], "dot")];
        ends.map(|(at, sign)| {
            let [shown, faint] = [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(h, ink, at.into()) == Some(sign));
            assert!(shown != faint, "the {sign} at {at:?} with the {change} {to} mm high: full {shown}, dimmed {faint}");
            faint
        })
    };
    for height in [11.0, 12.7, 17.9, 23.1, 27.3, 30.0] {
        assert_eq!(dimmed(&mut h, "height", height, height), [false; 4], "the plate {height} mm high");
    }
    for (cover, expected) in [(29.999, [false; 4]), (30.0, [false; 4]), (30.001, [true, true, true, false]), (35.0, [true; 4])] {
        assert_eq!(dimmed(&mut h, "cover", cover, 30.0), expected, "the cover {cover} mm high, the plate 30");
    }
}

/// #39544: a hole seen along its axis is an outline too, and an annotation on its wall is not dimmed when its
/// leader comes through the part. The facets drawn for the wall are up to 0.1% of the block's 53.9 mm inside
/// its radius of 6 mm, and the front of the block is drawn up to them, over the wall's own line. A cover in
/// front with a hole of 5.9 mm reaches past every facet, and hides the wall.
#[test]
fn an_annotation_on_a_holes_wall_is_dimmed_only_behind_a_smaller_hole() {
    use cad_geom::det::DetMath;
    let mut h = no_timeline();
    h.app.run("parameters.add", json!({"name": "opening", "expression": "7", "unit": "mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
    let cover = json!({"length": 40, "width": 5, "height": 30, "corner": [0, -20, 0], "operation": "new", "body_name": "Cover"});
    h.app.run("solid.box", cover).unwrap();
    for (body, radius, base) in [("Block", json!(6), [20, -1, 15]), ("Cover", json!("opening"), [20, -21, 15])] {
        let hole = json!({"radius": radius, "height": 22, "base": base, "axis": "Y", "operation": "cut", "targets": [body]});
        h.app.run("solid.cylinder", hole).unwrap();
    }
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    // Round the hole, 10 mm behind the front, each with its box farther out the same way.
    let ends: Vec<([f64; 3], &str)> = [0.0_f64, 37.0, 90.0, 131.0, 180.0, 223.0, 270.0, 311.0]
        .into_iter()
        .enumerate()
        .map(|(i, degrees)| {
            let (sin, cos) = degrees.to_radians().det_sin_cos();
            let (end, at) = ([20.0 + 6.0 * cos, 10.0, 15.0 + 6.0 * sin], [20.0 + 40.0 * cos, 15.0 + 40.0 * sin]);
            let on = json!({"plane": plane, "controls": {"face": end}, "at": at});
            if i % 2 == 0 {
                h.app.run("annotation.datum.add", on).unwrap();
                return (end, "triangle");
            }
            let mut frame = on;
            frame["characteristic"] = json!("cylindricity");
            frame["tolerance_mm"] = json!(0.05);
            h.app.run("annotation.frame.add", frame).unwrap();
            (end, "arrowhead")
        })
        .collect();
    look(&mut h, "front");
    let full = solidcraft_theme::Tokens::get().text;
    for (opening, expected) in [(7.0, false), (5.9, true), (6.5, false), (6.0, false)] {
        h.app.run("parameters.change", json!({"name": "opening", "expression": format!("{opening} mm")})).unwrap();
        h.frames(3);
        for (at, sign) in &ends {
            let signs = [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(&h, ink, (*at).into()) == Some(*sign));
            assert_eq!(signs, [!expected, expected], "the {sign} at {at:?} in full and dimmed, the cover's hole {opening} mm");
        }
    }
}

/// #39544: what is in front of an annotation's end hides it by where its sign is drawn, however far the facets
/// of a curved face lie off that face. A frame's dot is 2.5 / 16 of the text in radius, and the text 16 points
/// high or 2.5% of the view: at most 3.9 points in this window, 1000 high. Zoomed in to 100 points a millimetre
/// on a cylinder 100 mm wide and 800 long, the middle of a facet, from one corner of the wall to the next `gap`
/// round it, is drawn `50 (1 - cos(gap / 2)) cos(turn)` mm beside the dot. A sheet 8 points wide over the dot
/// hides it, also as a part of the cylinder's own body, and one 4 points wide leaves both sides of it to be seen.
#[test]
fn an_annotation_behind_a_narrow_sheet_is_dimmed_by_where_its_sign_is() {
    let mut h = no_timeline();
    h.app.run("parameters.add", json!({"name": "wide", "expression": "0.08", "unit": "mm"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 50, "height": 800, "body_name": "Rod"})).unwrap();
    let mesh = crate::open_meshing::shown_world(&h.app).body("Rod").unwrap().mesh();
    let mut turns: Vec<f64> = mesh.positions.iter().filter(|p| p.y < -1.0).map(|p| cad_geom::det::atan2(-p.y, p.x)).collect();
    turns.sort_by(f64::total_cmp);
    let (from, to) = turns.windows(2).map(|w| (w[0], w[1])).find(|(from, to)| to - from > 1e-6 && *to > 42.0_f64.to_radians()).unwrap();
    let turn = (from + to) / 2.0;
    let end = Vec3::new(50.0 * cad_geom::det::cos(turn), -50.0 * cad_geom::det::sin(turn), 400.0);
    let beside = 50.0 * (1.0 - cad_geom::det::cos((to - from) / 2.0)) * cad_geom::det::cos(turn) * 100.0;
    assert!(beside > 4.1, "the facet is drawn {beside} points beside the dot");
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let face = json!({"face": [end.x, end.y, end.z]});
    let frame = json!({"plane": plane, "controls": face, "at": [end.x + 1.0, 401.5], "characteristic": "cylindricity", "tolerance_mm": 0.05});
    h.app.run("annotation.frame.add", frame).unwrap();
    let left = format!("{} mm - wide / 2", end.x);
    let sheet = json!({"length": "wide", "width": 5, "height": 420, "corner": [left, -60, 390], "operation": "new", "body_name": "Sheet"});
    h.app.run("solid.box", sheet).unwrap();
    look(&mut h, "front");
    let across = |h: &Harness| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let [a, b] = [end, Vec3::new(end.x + 1.0, end.y, end.z)].map(|p| proj.to_screen(p).unwrap());
        f64::from(b.x - a.x)
    };
    h.app.cam.target = end;
    h.app.cam.distance *= across(&h) / 100.0;
    h.frames(3);
    assert!((across(&h) - 100.0).abs() < 0.01, "{} points a millimetre", across(&h));
    let full = solidcraft_theme::Tokens::get().text;
    let dimmed = |h: &mut Harness, wide: f64| {
        h.app.run("parameters.change", json!({"name": "wide", "expression": format!("{wide} mm")})).unwrap();
        h.frames(3);
        let [shown, faint] = [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(h, ink, end) == Some("dot"));
        assert!(shown != faint, "the sheet {wide} mm wide: full {shown}, dimmed {faint}");
        faint
    };
    assert_eq!([0.08, 0.04].map(|wide| dimmed(&mut h, wide)), [true, false], "a sheet of its own");
    // Over the top, clear of its rim, for the wall to keep its facets.
    for (width, y, z, targets) in [(20, -20, 800, json!(["Rod"])), (60, -60, 806, json!(["Rod", "Sheet"]))] {
        let arm = json!({"length": 4, "width": width, "height": 10, "corner": [end.x - 2.0, y, z], "operation": "join", "targets": targets});
        h.app.run("solid.box", arm).unwrap();
    }
    assert_eq!(crate::open_meshing::shown_world(&h.app).bodies.len(), 1, "the arms join the sheet to the rod");
    assert_eq!([0.08, 0.04].map(|wide| dimmed(&mut h, wide)), [true, false], "a sheet of the same body");
}

/// #39544: a datum on a size dimension has its triangle on the dimension line, at the point of it
/// nearest the box, as on a drawing sheet (#31806), and so has the tool's preview of it. The whole base is on
/// the slanted line, and the leader comes to the apex, on the box's side. A frame on the dimension keeps its
/// arrow to the hole's centre.
#[test]
fn a_datum_on_a_diameter_has_its_triangle_on_the_dimension_line() {
    use solidcraft_engine::geom::prelude::*;
    let (mut h, _) = plate_with_a_front_plane();
    let hole = json!({"base": [40, 20, 0], "axis": [0, 0, 1], "diameter": 20, "height": "height", "operation": "cut", "targets": ["Plate"]});
    h.app.run("solid.cylinder", hole).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "top"}})).unwrap()["plane"].as_u64().unwrap();
    let size = json!({"sketch": plane, "entities": [{"edge": [50, 20, 10], "body": "Plate"}], "type": "diameter", "text_at": [62, 34]});
    h.app.run("sketch.dimension", size).unwrap();
    let dimension = h.app.session.doc.annotations.planes[1].sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
    let on_it = json!({"dimension": dimension});
    let datum = h.app.run("annotation.datum.add", json!({"plane": plane, "controls": on_it, "at": [66, 8]})).unwrap()["id"].as_u64().unwrap();
    look(&mut h, "top");
    let top = crate::model_annotations::plane_of(&h.app, plane).unwrap();
    let centre = top.to_world(Vec2::new(40.0, 20.0));
    // The line runs from the hole's centre (40, 20) towards the text at (62, 34), 26.08 mm away, and the
    // foot of the square from the box, about 17 mm along it, is past the rim (10) and before the text.
    let foot = |h: &Harness| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let placed = crate::model_annotations::placed(&h.app);
        let on_screen = placed.iter().find(|p| p.id == datum).and_then(|p| crate::model_annotations::screen_rect(&h.app, p, &proj)).unwrap();
        let away = crate::dim_view::on_plane(&proj, &top, on_screen.center()).unwrap();
        let along = [22.0 / 680f64.sqrt(), 14.0 / 680f64.sqrt()];
        let reach = (away.x - 40.0) * along[0] + (away.y - 20.0) * along[1];
        assert!((14.0..20.0).contains(&reach), "{reach}");
        top.to_world(Vec2::new(40.0 + along[0] * reach, 20.0 + along[1] * reach))
    };
    // How far, in points, each corner of the triangle is off the line on screen, to the right of its run from
    // the centre up to the text: the side the box is on. Its base is 2 x 6 wide and its apex 7 off it, times
    // how much larger than their smallest the signs are drawn.
    let square_on_the_line = |h: &Harness, ink| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let [from, to] = [(40.0, 20.0), (62.0, 34.0)].map(|(x, y)| proj.to_screen(top.to_world(Vec2::new(x, y))).unwrap());
        let run = (to - from).normalized();
        let right = egui::vec2(-run.y, run.x);
        let [apex, a, b] = datum_triangle(h, ink, foot(h)).expect("a triangle on the line");
        let grow = crate::model_annotations::pixels_per_mm(proj.rect, h.app.preferences.ui_scale) * 3.5 / 16.0;
        for (corner, off) in [(apex, 7.0), (a, 0.0), (b, 0.0)] {
            assert!(((corner - from).dot(right) - off * grow).abs() < 0.05, "{corner:?} is {} off", (corner - from).dot(right));
        }
        assert!((a.distance(b) - 12.0 * grow).abs() < 0.05, "{a:?} to {b:?}");
        let to_apex = |s: &egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::LineSegment { points, .. } if points[1].distance(apex) < 0.05);
        assert!(h.shapes.iter().any(to_apex), "the leader comes to the apex");
    };
    let (ink, accent) = (solidcraft_theme::Tokens::get().text, solidcraft_theme::Tokens::get().accent);
    assert_eq!([foot(&h), centre].map(|at| leader_sign(&h, ink, at)), [Some("triangle"), None]);
    square_on_the_line(&h, ink);
    crate::model_gdt::edit(&mut h.app, datum);
    h.frames(3);
    assert_eq!([foot(&h), centre].map(|at| leader_sign(&h, accent, at)), [Some("triangle"), None], "the preview");
    square_on_the_line(&h, accent);
    // Its dimension picked again in Feature: the preview still ends as the placed one does.
    let picked = solidcraft_engine::Sel::SketchConstraint { id: format!("{plane}:{dimension}") };
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![picked];
    h.frames(3);
    assert_eq!([foot(&h), centre].map(|at| leader_sign(&h, accent, at)), [Some("triangle"), None], "the preview of a pick");
    square_on_the_line(&h, accent);
    h.app.dialog = None;

    let position = json!({"plane": plane, "controls": on_it, "at": [10, 45], "characteristic": "position", "tolerance_mm": 0.1, "diameter": true});
    h.app.run("annotation.frame.add", position).unwrap();
    h.frames(3);
    assert_eq!([foot(&h), centre].map(|at| leader_sign(&h, ink, at)), [Some("triangle"), Some("arrowhead")], "a frame's line is as it was");
    // With the plane's dimensions hidden there is no line for the triangle to sit on.
    h.app.run("browser.visibility", json!({"tree_folders": ["c0/annotations/dimensions"], "visible": false})).unwrap();
    h.frames(3);
    assert_eq!([foot(&h), centre].map(|at| leader_sign(&h, ink, at)), [None, Some("arrowhead")], "without the dimension");
}

/// RFC 0025 §5.3 (#39544): an annotation whose leader ends behind the model is drawn dimmed, however thin
/// the part, and one on a face the view sees, or sees edge-on, is not. Wireframe hides nothing.
#[test]
fn an_annotation_that_ends_behind_the_model_is_drawn_dimmed() {
    let mut h = no_timeline();
    // A sheet 1 mm thick, its large faces to the front and the back.
    h.app.run("solid.box", json!({"length": 80, "width": 1, "height": 40, "body_name": "Sheet"})).unwrap();
    // A block 20 mm deep with a hole of 6 mm radius through it, front to back, in a component placed 100 mm
    // to the right: the hole is round (120, 15).
    let housing = h.app.run("component.create", json!({"name": "Housing", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
    let hole = json!({"radius": 6, "height": 22, "base": [20, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Block"]});
    h.app.run("solid.cylinder", hole).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": housing["occurrence"], "translate": [100, 0, 0]})).unwrap();
    let mut plane = |component: &serde_json::Value| {
        h.app.run("annotation.plane.add", json!({"component": component, "on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap()
    };
    let (sheet, block) = (plane(&json!(0)), plane(&housing["component"]));
    let mut datum = |plane: u64, face: [f64; 3], at: [f64; 2]| {
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": face}, "at": at})).unwrap()["id"].as_u64().unwrap()
    };
    let front = datum(sheet, [20.0, 0.0, 20.0], [20.0, 60.0]);
    let back = datum(sheet, [60.0, 1.0, 20.0], [60.0, 60.0]);
    let top = datum(sheet, [40.0, 0.5, 40.0], [40.0, 60.0]);
    // The hole's wall, 3 mm in from the front on its left side and 10 mm in on its right.
    let left = datum(block, [114.0, 3.0, 15.0], [0.0, 60.0]);
    let right = datum(block, [126.0, 10.0, 15.0], [40.0, 60.0]);
    let ends =
        [(front, [20.0, 0.0, 20.0]), (back, [60.0, 1.0, 20.0]), (top, [40.0, 0.5, 40.0]), (left, [114.0, 3.0, 15.0]), (right, [126.0, 10.0, 15.0])];
    // The ones dimmed: their triangles stand on their ends in 45% of the ink, the others' in all of it.
    let dimmed = |h: &Harness| {
        let ink = solidcraft_theme::Tokens::get().text;
        let has = |ink: egui::Color32, at: [f64; 3]| leader_sign(h, ink, at.into()) == Some("triangle");
        let mut dimmed = Vec::new();
        for (id, at) in ends {
            let (full, faint) = (has(ink, at), has(ink.gamma_multiply(0.45), at));
            assert!(full != faint, "annotation {id} at {at:?}: full {full}, dimmed {faint}");
            if faint {
                dimmed.push(id);
            }
        }
        dimmed
    };
    // From the front, upper right, the eye is towards (1, -1, 1). The back is behind the sheet, 1 mm away.
    // In the hole, the line to the eye from its left side leaves the front at (117, 0, 18),
    // 4.2 mm from the axis: through the mouth. From its right side it leaves at (136, 0, 25), through the block.
    look(&mut h, "iso");
    assert_eq!(dimmed(&h), [back, right], "from the upper right");
    // Square to the sheet, its top face and the hole's walls are seen as lines: not hidden.
    look(&mut h, "front");
    assert_eq!(dimmed(&h), [back], "from the front");
    look(&mut h, "back");
    assert_eq!(dimmed(&h), [front], "from the back");
    look(&mut h, "iso");
    h.app.ui.visual_style = 2;
    h.frames(2);
    assert_eq!(dimmed(&h), Vec::<u64>::new(), "wireframe draws no faces");
}

/// #39544: an annotation is dimmed behind a body that covers all of the sign its leader ends with, as it is
/// drawn: the base of a datum's triangle, level under its box, reaches 6 points to each side of its end, and a
/// frame's dot 2.5. A cover that ends 3 or 5 points past their ends hides the dot and leaves a corner of the
/// triangle, one that ends 2 points past leaves both, and one that ends 8 points past hides both.
#[test]
fn an_annotation_is_dimmed_only_behind_a_body_that_covers_all_of_its_sign() {
    let mut h = no_timeline();
    h.app.run("parameters.add", json!({"name": "cover", "expression": "50", "unit": "mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 80, "width": 10, "height": 40, "body_name": "Plate"})).unwrap();
    // 10 mm in front of the plate, from its left side to past the annotations' ends at x = 40.
    let cover = json!({"length": "cover", "width": 10, "height": 40, "corner": [0, -20, 0], "operation": "new", "body_name": "Cover"});
    h.app.run("solid.box", cover).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let (triangle, dot) = ([40.0, 0.0, 25.0], [40.0, 0.0, 10.0]);
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": triangle}, "at": [40, 60]})).unwrap();
    let frame = json!({"plane": plane, "controls": {"face": dot}, "at": [50, -20], "characteristic": "flatness", "tolerance_mm": 0.05});
    h.app.run("annotation.frame.add", frame).unwrap();
    look(&mut h, "front");
    let cam = h.app.cam;
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let [from, to] = [40.0, 41.0].map(|x| proj.to_screen(Vec3::new(x, 0.0, 25.0)).unwrap());
    // How much larger than their smallest the signs are drawn, in mm of the model.
    let grow = crate::model_annotations::pixels_per_mm(proj.rect, h.app.preferences.ui_scale) * 3.5 / 16.0;
    let mm = f64::from(grow / from.distance(to));
    let full = solidcraft_theme::Tokens::get().text;
    for (past, expected) in [(2.0, [false, false]), (3.0, [false, true]), (5.0, [false, true]), (8.0, [true, true])] {
        let length = format!("{:.6} mm", 40.0 + past * mm);
        h.app.run("parameters.change", json!({"name": "cover", "expression": length})).unwrap();
        h.frames(3);
        assert_eq!(h.app.cam, cam, "the same view");
        let dimmed = [(triangle, "triangle"), (dot, "dot")].map(|(at, sign)| {
            let [shown, faint] = [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(&h, ink, at.into()) == Some(sign));
            assert!(shown != faint, "the {sign} {past} points past: full {shown}, dimmed {faint}");
            faint
        });
        assert_eq!(dimmed, expected, "the triangle and the dot, the cover ending {past} points past their ends");
    }
}

/// #39544: a body at 0% opacity isn't drawn and hides nothing: an annotation behind it is drawn in full from
/// then on, and dimmed again once the body is back, with the view at rest all the while.
#[test]
fn an_annotation_is_dimmed_only_while_the_body_in_front_of_it_is_drawn() {
    let mut h = no_timeline();
    h.app.run("solid.box", json!({"length": 80, "width": 10, "height": 40, "body_name": "Plate"})).unwrap();
    // 10 mm in front of the plate.
    let cover = json!({"length": 80, "width": 10, "height": 40, "corner": [0, -20, 0], "operation": "new", "body_name": "Cover"});
    h.app.run("solid.box", cover).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let at = [40.0, 0.0, 20.0];
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": at}, "at": [40, 60]})).unwrap();
    look(&mut h, "front");
    let cam = h.app.cam;
    let full = solidcraft_theme::Tokens::get().text;
    let signs = |h: &Harness| [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(h, ink, at.into()));
    assert_eq!(signs(&h), [None, Some("triangle")], "behind the cover");
    for (percent, expected) in [(0, [Some("triangle"), None]), (100, [None, Some("triangle")])] {
        h.app.run("browser.opacity", json!({"percent": percent, "bodies": ["Cover"]})).unwrap();
        h.frames(2);
        assert_eq!(signs(&h), expected, "the cover at {percent}%");
        assert_eq!(h.app.cam, cam, "the view is at rest");
    }
}

/// #39544: in perspective a sign is as deep all over as its end, though the rays to its rim are not parallel to
/// the one to its end. With the eye at (0, -400, 0) and an angle of 45°, the view is 2 · 400 · tan 22.5° =
/// 331.4 mm high at the plate, the text 2.5% of that, and the dot's rim 2.5 / 16 of the text: 1.29 mm (or more,
/// in a small window) past its end at (120, 0, 0). The ray to (121.29, 0, 0) meets the plate at 417.985 mm and
/// a cover 0.2 mm in front of it at 417.776, and its point nearest the dot's end is at 417.610, nearer than
/// both: measured there, the cover would be behind the dot. The dot is dimmed as in a parallel view, and
/// without the cover it is seen in both.
#[test]
fn an_annotation_beside_the_middle_of_a_perspective_view_is_dimmed_behind_a_thin_cover() {
    let mut h = no_timeline();
    let plate = json!({"length": 400, "width": 10, "height": 100, "corner": [-200, 0, -50], "body_name": "Plate"});
    h.app.run("solid.box", plate).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let end = [120.0, 0.0, 0.0];
    let frame = json!({"plane": plane, "controls": {"face": end}, "at": [120, 60], "characteristic": "flatness", "tolerance_mm": 0.05});
    h.app.run("annotation.frame.add", frame).unwrap();
    look(&mut h, "front");
    h.app.ui.auto_ortho_faces = false;
    h.app.preferences.perspective_fov = std::f64::consts::FRAC_PI_4;
    h.app.cam.target = Vec3::ZERO;
    h.app.cam.distance = 400.0;
    let full = solidcraft_theme::Tokens::get().text;
    let signs = |h: &mut Harness| {
        [true, false].map(|perspective| {
            h.app.ui.perspective = perspective;
            h.frames(3);
            assert_eq!(h.app.view_fov() > 0.0, perspective);
            [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(h, ink, end.into()))
        })
    };
    assert_eq!(signs(&mut h), [[Some("dot"), None]; 2], "on the plate's front, in perspective and in parallel");
    let cover = json!({"length": 40, "width": 0.1, "height": 40, "corner": [100, -0.2, -20], "operation": "new", "body_name": "Cover"});
    h.app.run("solid.box", cover).unwrap();
    assert_eq!(signs(&mut h), [[None, Some("dot")]; 2], "behind the cover, in perspective and in parallel");
}

/// #39544: a section's cut face hides what is behind it, as it does for a click. From the front, a section at
/// y = 45 takes a block 40 mm deep and a plate beside it away, and nothing is in front of an end on either.
/// Moved to y = 20 with the view at rest, it leaves the back half of the block, with its cut face 20 mm in front
/// of the end on the block's back and no other face before it; in front of the plate it passes through the air,
/// and hides nothing there. Nor does the cut of a block that an Isolate left see-through.
#[test]
fn an_annotation_is_dimmed_behind_the_cut_face_of_a_section() {
    let mut h = no_timeline();
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 40, "body_name": "Block"})).unwrap();
    let plate = json!({"length": 40, "width": 10, "height": 40, "corner": [100, 30, 0], "operation": "new", "body_name": "Plate"});
    h.app.run("solid.box", plate).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let ends = [[40.0, 40.0, 20.0], [120.0, 30.0, 20.0]];
    for end in ends {
        let frame = json!({"plane": plane, "controls": {"face": end}, "at": [end[0], 60], "characteristic": "flatness", "tolerance_mm": 0.05});
        h.app.run("annotation.frame.add", frame).unwrap();
    }
    look(&mut h, "front");
    let cam = h.app.cam;
    let full = solidcraft_theme::Tokens::get().text;
    let dimmed = |h: &Harness| {
        ends.map(|end| {
            let [shown, faint] = [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(h, ink, end.into()) == Some("dot"));
            assert!(shown != faint, "at {end:?}: full {shown}, dimmed {faint}");
            faint
        })
    };
    assert_eq!(dimmed(&h), [true, false], "behind the whole block, and on the plate's front");
    for (y, expected) in [(45, [false, false]), (20, [true, false])] {
        h.app.run("inspect.section", json!({"plane": {"origin": [0, y, 0], "normal": [0, -1, 0]}})).unwrap();
        h.frames(3);
        assert_eq!(dimmed(&h), expected, "with a section at y = {y}");
        assert_eq!(h.app.cam, cam, "the view is at rest");
    }
    h.app.run("view.isolate_others", json!({"show": "transparent"})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Plate"], "visible": true, "isolate": true})).unwrap();
    h.settle();
    h.frames(2);
    assert_eq!(dimmed(&h), [false, false], "the block see-through");
}

/// #39544: the cut face of a section hides an end from an eye in the part the section takes away too. The
/// block reaches from y = -60 to -20, the section leaves its back half, from y = -40 on, and the end is on its
/// back. In perspective the eye stands 60 mm in front of the end, before the block, and then 30 mm, at y = -50.
#[test]
fn an_annotation_is_dimmed_behind_a_cut_face_seen_from_inside_the_part_cut_away() {
    let mut h = no_timeline();
    let block = json!({"length": 80, "width": 40, "height": 40, "corner": [0, -60, 0], "body_name": "Block"});
    h.app.run("solid.box", block).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let end = [40.0, -20.0, 20.0];
    let frame = json!({"plane": plane, "controls": {"face": end}, "at": [40, 30], "characteristic": "flatness", "tolerance_mm": 0.05});
    h.app.run("annotation.frame.add", frame).unwrap();
    h.app.run("inspect.section", json!({"plane": {"origin": [0, -40, 0], "normal": [0, -1, 0]}})).unwrap();
    look(&mut h, "front");
    h.app.ui.auto_ortho_faces = false;
    h.app.ui.perspective = true;
    h.app.preferences.perspective_fov = std::f64::consts::FRAC_PI_4;
    h.app.cam.target = end.into();
    let full = solidcraft_theme::Tokens::get().text;
    for distance in [60.0, 30.0] {
        h.app.cam.distance = distance;
        h.frames(3);
        assert!(h.app.view_fov() > 0.0);
        let signs = [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(&h, ink, end.into()));
        assert_eq!(signs, [None, Some("dot")], "from {distance} mm");
        // A click there finds the cut face as well.
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let cut = crate::view_pick::section_cap_point(&h.app, &proj, proj.to_screen(end.into()).unwrap());
        assert!(cut.is_some_and(|p| (p.y + 40.0).abs() < 1e-6), "from {distance} mm: {cut:?}");
    }
}

/// #39544: a body wholly behind the eye has no cut face in front of it, however many walls the ray goes
/// through in it. The comb has 40 fins from y = -220 to -102, the eye stands at y = -80.
#[test]
fn a_comb_behind_the_eye_has_no_cut_face_in_front_of_it() {
    let mut h = no_timeline();
    let mut outline = vec![[80.0, -220.0]];
    for fin in 0..40 {
        let y = -220.0 + 3.0 * f64::from(fin);
        outline.extend([[0.0, y], [0.0, y + 1.0], [60.0, y + 1.0], [60.0, y + 3.0]]);
    }
    outline.push([80.0, -100.0]);
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": outline, "closed": true, "infer": false})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 40, "body_name": "Comb"})).unwrap();
    h.app.run("inspect.section", json!({"plane": {"origin": [0, -40, 0], "normal": [0, -1, 0]}})).unwrap();
    look(&mut h, "front");
    h.app.ui.auto_ortho_faces = false;
    h.app.ui.perspective = true;
    h.app.preferences.perspective_fov = std::f64::consts::FRAC_PI_4;
    let ahead = Vec3::new(40.0, -20.0, 20.0);
    h.app.cam.target = ahead;
    h.app.cam.distance = 60.0;
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let cut = crate::view_pick::section_cap_point(&h.app, &proj, proj.to_screen(ahead).unwrap());
    assert!(cut.is_none(), "{cut:?}");
}

/// The facets a hollow face is drawn with lie in front of the exact face its leader ends on, and do not
/// hide that end: seen square on, at the bottom of a groove, the annotation is not dimmed (#39544).
/// So it is on each placement of the part.
#[test]
fn an_annotation_in_a_groove_is_not_dimmed_by_the_grooves_own_facets() {
    let mut h = no_timeline();
    let part = h.app.run("component.create", json!({"name": "Part"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
    // A round groove 6 mm deep along Y in the middle of the top, its axis in the top face.
    let groove = json!({"radius": 6, "height": 22, "base": [20, -1, 30], "axis": "Y", "operation": "cut", "targets": ["Block"]});
    h.app.run("solid.cylinder", groove).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let copy = json!({"occurrence": part["occurrence"], "translate": [50, 0, 0]});
    let second = h.app.run("occurrence.copy", copy).unwrap()["occurrence"].as_u64().unwrap();
    let plane = json!({"component": part["component"], "on": {"view": "top"}});
    let plane = h.app.run("annotation.plane.add", plane).unwrap()["plane"].as_u64().unwrap();
    // 3° up its side, off the corners between facets, which lie on the exact face.
    let (across, down) = cad_geom::det::sin_cos(3f64.to_radians());
    let at = [20.0 + 6.0 * across, 10.0, 30.0 - 6.0 * down];
    let on_second = [at[0] + 50.0, at[1], at[2]];
    for (face, x) in [(json!(at), 0), (json!({"point": on_second, "path": [second]}), 90)] {
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": face}, "at": [x, 40]})).unwrap();
    }
    look(&mut h, "top");
    for at in [at, on_second] {
        assert_eq!(leader_sign(&h, solidcraft_theme::Tokens::get().text, at.into()), Some("triangle"), "in the full ink at {at:?}");
    }
}

/// #39544: the near wall of a thin rod hides an end on its far wall, though both are one face. The rod is
/// 2 mm across and 200 mm long, so a face's own facets may be 2.4 mm in front of it (four times 0.3% of the
/// 200 mm diagonal), and the near wall is no farther. From the back nothing is in front of the end.
#[test]
fn an_annotation_on_the_far_wall_of_a_thin_rod_is_dimmed() {
    let mut h = no_timeline();
    h.app.run("solid.cylinder", json!({"radius": 1, "height": 200, "body_name": "Rod"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    // 3° round from the middle of the far wall, off the corners between facets, which lie on the exact face.
    let (across, far) = cad_geom::det::sin_cos(3f64.to_radians());
    let end = [across, far, 90.0];
    let frame = json!({"plane": plane, "controls": {"face": end}, "at": [8, 95], "characteristic": "cylindricity", "tolerance_mm": 0.05});
    h.app.run("annotation.frame.add", frame).unwrap();
    let full = solidcraft_theme::Tokens::get().text;
    for (view, expected) in [("front", [None, Some("dot")]), ("back", [Some("dot"), None])] {
        look(&mut h, view);
        // Near enough that the whole dot is over the rod.
        h.app.cam.target = Vec3::new(0.0, 0.0, 90.0);
        h.app.cam.distance = 40.0;
        h.frames(3);
        let signs = [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(&h, ink, end.into()));
        assert_eq!(signs, expected, "from the {view}");
    }
}

/// #39544: a face is hidden by the same face of another placement of its part, however near. A sheet of
/// 80 x 40 mm without a thickness and its copy 1 mm behind it: a face's own facets may be 1.07 mm in front
/// of it (four times 0.3% of the sheet's 89.4 mm diagonal), so only which placement it is tells them apart.
#[test]
fn an_annotation_is_dimmed_behind_another_placement_of_its_part() {
    let mut h = no_timeline();
    let part = h.app.run("component.create", json!({"name": "Part"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Line"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [80, 0]], "ids": ["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "Line", "curves": ["l1"], "distance": 40, "body_name": "Sheet"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let copy = json!({"occurrence": part["occurrence"], "translate": [0, 1, 0]});
    let second = h.app.run("occurrence.copy", copy).unwrap()["occurrence"].as_u64().unwrap();
    let plane = json!({"component": part["component"], "on": {"view": "front"}});
    let plane = h.app.run("annotation.plane.add", plane).unwrap()["plane"].as_u64().unwrap();
    let (on_first, on_second) = ([20.0, 0.0, 20.0], [60.0, 1.0, 20.0]);
    for (face, x) in [(json!(on_first), 20), (json!({"point": on_second, "path": [second]}), 60)] {
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": face}, "at": [x, 60]})).unwrap();
    }
    let full = solidcraft_theme::Tokens::get().text;
    let (shown, dimmed) = ([Some("triangle"), None], [None, Some("triangle")]);
    for (view, expected) in [("front", [shown, dimmed]), ("back", [dimmed, shown])] {
        look(&mut h, view);
        let signs = [on_first, on_second].map(|at| [full, full.gamma_multiply(0.45)].map(|ink| leader_sign(&h, ink, at.into())));
        assert_eq!(signs, expected, "from the {view}");
    }
}

/// #39544: on a dimension line a datum's triangle has its whole base on the line and its leader comes to its
/// apex; on a level line that is the triangle the leader pointed at the box anyway. On screen, y down.
#[test]
fn a_datum_triangle_stands_square_on_its_dimension_line() {
    use crate::model_annotations::{Kind, ScreenEnd, leader};
    use egui::{Rect, vec2};
    let ink = solidcraft_theme::Tokens::get().text;
    let drawn = |centre: egui::Pos2, square: Option<egui::Vec2>| {
        let rect = Rect::from_center_size(centre, vec2(50.0, 22.0));
        let (line, sign) = leader(rect, ScreenEnd { at: pos2(0.0, 0.0), square }, Kind::Datum, false, ink, 1.0)?;
        let egui::Shape::Path(triangle) = sign else { panic!("a triangle") };
        Some([line.to_vec(), triangle.points].concat())
    };
    let near = |points: Option<Vec<egui::Pos2>>, expected: [(f32, f32); 5]| {
        let points = points.expect("a leader");
        let close = points.len() == 5 && points.iter().zip(expected).all(|(p, (x, y))| p.distance(pos2(x, y)) < 1e-3);
        assert!(close, "{points:?}, not {expected:?}");
    };
    // A line up to the right along (4, -3)/5; square to it, up to the left, is (-3, -4)/5. The box's centre
    // is 50 that way from the line's point (0, 0): (-30, -40), so its lower right corner is (-5, -29) and the
    // leader starts there. The apex is 7 that way, (-4.2, -5.6), and the base's corners are 6 along the line
    // each way, (4.8, -3.6) and (-4.8, 3.6), both on it: 3x + 4y = 0.
    near(drawn(pos2(-30.0, -40.0), Some(vec2(-0.6, -0.8))), [(-5.0, -29.0), (-4.2, -5.6), (-4.2, -5.6), (-4.8, 3.6), (4.8, -3.6)]);
    // A level line under the box: the same triangle as one that points along its leader, which the line ends in.
    let level = [(0.0, -29.0), (0.0, -7.0), (0.0, -7.0), (-6.0, 0.0), (6.0, 0.0)];
    near(drawn(pos2(0.0, -40.0), Some(vec2(0.0, -1.0))), level);
    near(drawn(pos2(0.0, -40.0), None), [level[0], (0.0, 0.0), level[2], level[3], level[4]]);
    // The box on the line's end draws none, whatever way the triangle would point.
    assert_eq!(drawn(pos2(0.0, 0.0), Some(vec2(0.0, -1.0))), None);
}

/// The size of a model annotation's paper mm on screen: a floor that follows the UI scale (it is in
/// points), the view's share above it, and nothing silly from a bad scale or an empty view.
#[test]
fn model_annotation_scale_has_a_floor_and_grows_with_the_view() {
    use crate::model_annotations::pixels_per_mm;
    let view = |ht: f32| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, ht));
    let floor = pixels_per_mm(view(400.0), 1.0);
    // 16 points of text on a 3.5 mm paper layout.
    assert!((floor - 16.0 / 3.5).abs() < 1e-4, "{floor}");
    assert_eq!(pixels_per_mm(view(0.0), 1.0), floor);
    assert_eq!(pixels_per_mm(view(400.0), f32::NAN), floor);
    // 2.5 % of a 2000-point view: 50 points of text.
    assert!((pixels_per_mm(view(2000.0), 1.0) - 50.0 / 3.5).abs() < 1e-3);
    assert!((pixels_per_mm(view(1000.0), 2.0) - 50.0 / 3.5).abs() < 1e-3, "the UI scale counts as a bigger view");
    assert!(pixels_per_mm(view(f32::INFINITY), 1.0).is_finite());
}

/// RFC 0025 §5.2: notes sit in the root's Annotations folder, after the planes. A hidden note keeps
/// its row, and its eye brings it back (no more undo to see it again); the Notes eye hides them all.
#[test]
fn notes_sit_in_the_annotations_folder_and_a_hidden_note_comes_back_from_its_row() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let note = h.app.run("note.add", json!({"anchor": [40, 20, 30], "text": "Deburr all edges\nafter cutting"})).unwrap()["note"].as_u64().unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("row:Annotations").is_some(), "a note alone shows the folder");
    assert!(crate::scenario::handle_at("row:Notes").is_some());
    assert!(crate::scenario::handle_at("row:Deburr all edges…").is_some(), "{:?}", crate::browser::drawn_rows());
    h.app.run("note.update", json!({"note": note, "hidden": true})).unwrap();
    h.frames(3);
    click(&mut h, "eye:Deburr all edges…");
    assert!(!h.app.session.doc.notes[0].hidden, "its row's eye shows it again");
    assert!(crate::model_annotations::note_shown(&h.app, &h.app.session.doc.notes[0]));
    click(&mut h, "eye:Notes");
    assert!(!crate::model_annotations::note_shown(&h.app, &h.app.session.doc.notes[0]), "the Notes eye hides them all");
    assert!(!h.app.session.doc.notes[0].hidden, "each note keeps its own");
}

/// #29110: an annotation is deleted from its own menu. A right-click on a datum's or note's row in
/// the Annotations folder, on a plane dimension's text in the view, or on a plane's row opens that
/// one's menu, and its Delete removes it, one undo step each.
#[test]
fn a_right_click_on_an_annotation_opens_its_menu_and_delete_removes_it() {
    fn right_click(h: &mut Harness, at: egui::Pos2) {
        h.step(&json!({"click": [at.x, at.y], "button": "right"})).unwrap();
        h.frames(2);
    }
    fn delete(h: &mut Harness, id: &str) {
        let steps = h.app.session.undo.len();
        let r = crate::scenario::rect_of(&format!("menu:{id}")).unwrap_or_else(|| panic!("no {id} in {:?}", h.app.menu.target));
        h.step(&json!({"click": [r.center().x, r.center().y]})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.undo.len(), steps + 1, "{id}: one undo step");
    }
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let datum = h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]})).unwrap()["id"]
        .as_u64()
        .unwrap();
    let entities = json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}]);
    h.app.run("sketch.dimension", json!({"sketch": plane, "entities": entities, "type": "vertical", "text_at": [-20, 15]})).unwrap();
    let note = ObjectId::from_json(&h.app.run("note.add", json!({"anchor": [40, 20, 30], "text": "Deburr"})).unwrap()["note"]).unwrap();
    h.frames(3);

    let row = |name: &str| crate::scenario::handle_at(&format!("row:{name}")).unwrap_or_else(|| panic!("no row {name}"));
    right_click(&mut h, row("[A]"));
    assert_eq!(h.app.menu.target, Target::Annotation { id: datum });
    delete(&mut h, "ui.deleteAnnotation");
    assert!(h.app.session.doc.annotations.planes[0].datums.is_empty(), "the datum is gone");

    right_click(&mut h, row("Deburr"));
    assert_eq!(h.app.menu.target, Target::Note { id: note });
    delete(&mut h, "ui.deleteNote");
    assert!(h.app.session.doc.notes.is_empty(), "the note is gone");

    let (dim_plane, id, text) = crate::dim_view::model_drawn().into_iter().next().expect("the plane dimension is drawn");
    assert_eq!(dim_plane, plane);
    right_click(&mut h, text);
    assert_eq!(h.app.menu.target, Target::PlaneDimension { plane, id });
    delete(&mut h, "ui.deletePlaneDimension");
    assert!(h.app.session.doc.annotations.planes[0].sketch.constraints.iter().all(|c| !c.kind.is_dimension()), "the dimension is gone");

    right_click(&mut h, row("Front"));
    assert_eq!(h.app.menu.target, Target::AnnotationPlane { id: plane });
    delete(&mut h, "ui.deleteAnnotationPlane");
    assert!(h.app.session.doc.annotations.planes.is_empty(), "the plane is gone");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.annotations.planes.len(), 1, "undo brings the plane back");
}

/// RFC 0025 §4.1: a note written in Annotate mode lies on the mode's plane: it is listed under the
/// plane, not in Notes; hiding the plane hides it; deleting the plane deletes it, one undo step.
#[test]
fn a_note_written_in_annotate_mode_lies_on_its_plane() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}, "name": "Front notes"})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("annotation.begin", json!({"plane": plane})).unwrap();
    let draft = crate::model_notes::Draft { anchor: Some([40.0, 0.0, 15.0]), text: "Break sharp edges".into(), ..Default::default() };
    let cmds = crate::model_notes::commands(&h.app, &draft, &[]).unwrap();
    assert_eq!(cmds[0].1["plane"], json!(plane), "on the mode's plane");
    h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let loose = ObjectId::from_json(&h.app.run("note.add", json!({"anchor": [0, 0, 30], "text": "Loose note"})).unwrap()["note"]).unwrap();
    let note = &h.app.session.doc.notes[0];
    assert_eq!((note.component, note.plane), (0, Some(plane)));
    h.frames(3);
    let rows = crate::browser::drawn_rows();
    let at = |label: &str| rows.iter().find(|r| r.0 == label).map(|r| r.1.min.y).unwrap_or_else(|| panic!("{label} in {rows:?}"));
    assert!(at("Front notes") < at("Break sharp edges") && at("Break sharp edges") < at("Notes"), "under its plane, before Notes: {rows:?}");
    assert!(at("Notes") < at("Loose note"), "a note on no plane stays in Notes");
    // Hiding the plane hides its note; the loose one stays.
    h.app.run("annotation.plane.edit", json!({"plane": plane, "set": {"hidden": true}})).unwrap();
    let shown = |h: &Harness, id: ObjectId| {
        h.app.session.doc.notes.iter().find(|n| n.id == id).is_some_and(|n| crate::model_annotations::note_shown(&h.app, n))
    };
    let first = h.app.session.doc.notes[0].id;
    assert!(!shown(&h, first) && shown(&h, loose));
    // Deleting the plane takes its note, one step that Undo brings back.
    h.app.run("annotation.plane.delete", json!({"plane": plane})).unwrap();
    assert_eq!(h.app.session.doc.notes.iter().map(|n| n.id).collect::<Vec<_>>(), [loose]);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.notes.len(), 2);
}

/// RFC 0025 §6.2: dragging a frame's or datum's box moves it on its plane, with the shared drag
/// (`dim_view`'s, as a plane dimension's text moves): one undo step for the whole drag, and a click
/// still opens it in its tool.
#[test]
fn dragging_a_datum_moves_it_on_its_plane_in_one_step() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let datum = h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [40, -10]})).unwrap()["id"]
        .as_u64()
        .unwrap();
    h.step(&json!({"camera": {"yaw": 0.0, "pitch": 0.0}})).unwrap();
    h.frames(3);
    let rect = crate::model_annotations::drawn_rect(datum).expect("the datum's box is drawn");
    let (from, to) = (rect.center(), rect.center() + egui::vec2(80.0, 0.0));
    let steps = h.app.session.undo.len();
    h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]], "steps": 6})).unwrap();
    h.frames(2);
    let at = h.app.session.doc.annotations.planes[0].datums[0].at;
    assert!(at[0] > 45.0 && (at[1] + 10.0).abs() < 1e-6, "moved along the plane's x only: {at:?}");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step for the whole drag");
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    assert!(h.app.dialog.is_none(), "a drag opens no tool");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.annotations.planes[0].datums[0].at, [40.0, -10.0]);
}

/// A frame on a box's right side and a datum on its underside, seen from the front with their boxes over
/// the front face and its top edge, which neither controls: the harness, and for the frame and the datum
/// its id and the point on screen where that edge is behind its box.
fn annotations_over_the_front_face() -> (Harness, [(u64, egui::Pos2); 2]) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    let frame = json!({"plane": plane, "controls": {"face": [80, 20, 15]}, "at": [30, 25.5], "characteristic": "flatness", "tolerance_mm": 0.1});
    let datum = json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [12, 25.5]});
    let ids = [("annotation.frame.add", frame, 35), ("annotation.datum.add", datum, 12)]
        .map(|(id, p, x)| (h.app.run(id, p).unwrap()["id"].as_u64().unwrap(), x));
    h.step(&json!({"camera": {"yaw": 0.0, "pitch": 0.0}})).unwrap();
    h.frames(3);
    let placed = ids.map(|(id, x)| {
        let rect = crate::model_annotations::drawn_rect(id).expect("its box is drawn");
        let [x, y] = h.at(&json!({"world": [x, 0, 30]})).unwrap();
        let edge = pos2(x as f32, y as f32);
        assert!(rect.contains(edge), "the edge at {edge:?} is behind {rect:?}");
        let behind = [rect.center(), edge].map(|at| {
            h.step(&json!({"move": [at.x, at.y]})).unwrap();
            h.app.viewport.hover.clone()
        });
        use crate::viewport::Hit;
        assert!(matches!(&behind, [Some(Hit::Face { point, .. }), Some(Hit::Edge { .. })] if point.y.abs() < 1e-6), "behind the box: {behind:?}");
        (id, edge)
    });
    (h, placed)
}

/// What placed frame or datum `id` controls, and its place.
fn annotation(h: &Harness, id: u64) -> (solidcraft_engine::doc::annotations::ModelControls, [f64; 2]) {
    let plane = &h.app.session.doc.annotations.planes[0];
    let frame = plane.frames.iter().find(|f| f.id == id).map(|f| (f.controls.clone(), f.at));
    frame.or_else(|| plane.datums.iter().find(|d| d.id == id).map(|d| (d.controls.clone(), d.at))).expect("it is on the plane")
}

/// What Feature holds in the open window.
fn feature(h: &Harness) -> &[solidcraft_engine::Sel] {
    h.app.dialog.as_ref().map(|d| &d.inputs[0].items[..]).expect("the window is open")
}

/// #44085: a double-click on a frame or datum opens it, and its second click does not pick the face or edge
/// behind the box: after OK it controls what it did. So it is when the second click comes too late for a
/// double-click (after 0.5 s; egui waits 0.3 s), and when the hand drifts off the box between the two (5 points;
/// egui allows 6).
#[test]
fn a_double_click_on_a_frame_or_datum_keeps_what_it_controls() {
    let (mut h, ids) = annotations_over_the_front_face();
    for (id, on_edge) in ids {
        let before = annotation(&h, id);
        let rect = crate::model_annotations::drawn_rect(id).expect("its box is drawn");
        let side = rect.left_center() + egui::vec2(1.0, 0.0);
        let off = side - egui::vec2(5.0, 0.0);
        for (how, first, second, wait) in [
            ("a double-click", rect.center(), rect.center(), 0),
            ("a double-click over an edge", on_edge, on_edge, 0),
            ("two clicks", rect.center(), rect.center(), 30),
            ("a drift", side, off, 0),
        ] {
            for (pos, wait) in [(first, wait), (second, 30)] {
                h.app.synthetic.push(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    let button = egui::PointerButton::Primary;
                    h.app.synthetic.push(egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() });
                }
                if wait > 0 {
                    h.settle();
                    h.frames(wait);
                }
            }
            assert_eq!(crate::model_gdt::editing(&h.app), Some(id), "{how} opens it");
            assert!(feature(&h).is_empty(), "{how} picks nothing: {:?}", feature(&h));
            crate::dialogs::confirm(&mut h.app);
            h.frames(3);
            assert!(h.app.dialog.is_none(), "{how}: OK closes the window");
            assert_eq!(annotation(&h, id), before, "{how} changes nothing");
        }
    }
}

/// #44085: with a frame's or datum's window open, its own box covers what is behind it: nothing there lights up,
/// and a drag from the box selects nothing. A click beside the box still picks another face for Feature, and
/// after Move a click places the box, also where it stood.
#[test]
fn an_open_frame_or_datum_covers_the_model_only_where_its_box_is() {
    let (mut h, ids) = annotations_over_the_front_face();
    for (id, _) in ids {
        let (before, at) = annotation(&h, id);
        let c = crate::model_annotations::drawn_rect(id).expect("its box is drawn").center();
        h.step(&json!({"click": [c.x, c.y]})).unwrap();
        h.frames(30);
        assert_eq!(crate::model_gdt::editing(&h.app), Some(id));
        assert!(h.app.viewport.hover.is_none(), "nothing behind the box lights up: {:?}", h.app.viewport.hover);
        h.step(&json!({"drag": [[c.x, c.y], {"world": [-10, 0, 35]}], "steps": 6})).unwrap();
        assert!(feature(&h).is_empty(), "a drag from the box selects nothing: {:?}", feature(&h));
        // Move, then a click where the box stood: its place goes there, and Feature stays empty.
        h.step(&json!({"click": {"handle": "dialog:action:model_gdt_move"}})).unwrap();
        h.step(&json!({"click": [c.x, c.y]})).unwrap();
        h.frames(30);
        assert!(feature(&h).is_empty(), "Move's click only places it: {:?}", feature(&h));
        // Beside both boxes and the window, the front face.
        h.step(&json!({"click": {"world": [20, 0, 26]}})).unwrap();
        assert!(matches!(feature(&h), [solidcraft_engine::Sel::Face { point, .. }] if point.y.abs() < 1e-6), "{:?}", feature(&h));
        crate::dialogs::confirm(&mut h.app);
        h.frames(30);
        let (after, moved) = annotation(&h, id);
        assert_ne!(after, before, "it controls the front face now");
        assert!(moved[1] > at[1] + 0.5, "moved up to the middle of where its box stood: {at:?} to {moved:?}");
    }
}

/// RFC 0025 §4.6 (S1W): a weld's symbol is drawn on the model at its joint, from the weld's own
/// record, and listed under Weld Symbols in the root's Annotations folder; that group's eye hides
/// them all, one undo step.
#[test]
fn a_welds_symbol_is_drawn_at_its_joint_and_its_eye_hides_it() {
    let mut h = Harness::new();
    h.app.ui.show_browser = true;
    // a weld is placed on its joint (no weld placed nowhere, 18 Dec): a plate on a base
    let [id] = plated_base(&mut h, 1, 20.0, false)[..] else { panic!("one weld") };
    h.frames(3);
    let rect = crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn");
    assert!(rect.width() > 10.0 && rect.height() > 10.0, "{rect:?}");
    assert!(crate::scenario::handle_at("row:Weld Symbols").is_some(), "{:?}", crate::browser::drawn_rows());
    assert!(crate::scenario::handle_at("row:W1").is_some());
    // its row says its size and shape (W87), and its own eye hides it alone
    let caption = crate::model_weld_symbols::caption(&crate::model_weld_symbols::worked(&h.app)[0], |_| true);
    assert!(caption.starts_with("W1 ") && caption.contains('4') && caption.contains('⊿'), "{caption}");
    click(&mut h, "eye:W1");
    h.frames(2);
    assert!(crate::model_weld_symbols::drawn_rect(id).is_none(), "its own eye hides it");
    assert!(crate::model_weld_symbols::shown(&h.app), "the group stays shown");
    click(&mut h, "eye:W1");
    h.frames(2);
    assert!(crate::model_weld_symbols::drawn_rect(id).is_some());
    let steps = h.app.session.undo.len();
    click(&mut h, "eye:Weld Symbols");
    h.frames(2);
    assert!(!crate::model_weld_symbols::shown(&h.app), "the group's eye hides them");
    assert!(crate::model_weld_symbols::drawn_rect(id).is_none());
    assert_eq!(h.app.session.undo.len(), steps + 1);
}

/// #46200: a weld's bead and symbol are hidden with its parts, by an Isolate as by their eyes, and come back with
/// one of them. The beads that exports read stay, and isolating the weld itself shows its bead without its parts.
#[test]
fn a_weld_is_hidden_with_all_its_parts_and_not_with_one() {
    let mut h = Harness::new();
    let ids = plated_base(&mut h, 2, 20.0, false);
    let corner = json!({"length": 10, "width": 10, "height": 10, "corner": [80, 0, 0], "operation": "new", "body_name": "Third"});
    h.app.run("solid.box", corner).unwrap();
    let shown = |h: &mut Harness| {
        h.frames(3);
        let world = crate::open_meshing::shown_world(&h.app);
        ids.iter()
            .map(|id| {
                let names = h.app.session.weld_bead_names(&[*id]);
                let bead = !names.is_empty() && names.iter().all(|name| world.body(name).is_some());
                (bead, crate::model_weld_symbols::drawn_rect(*id).is_some())
            })
            .collect::<Vec<_>>()
    };
    let (on, off) = ((true, true), (false, false));
    assert_eq!(shown(&mut h), [on, on]);
    let beads = h.app.session.weld_beads().len();
    h.app.run("browser.visibility", json!({"items": ["P0"], "visible": false})).unwrap();
    assert_eq!(shown(&mut h), [on, on], "the base is still shown");
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
    assert_eq!(shown(&mut h), [off, on], "P1 is still shown");
    h.app.run("browser.visibility", json!({"items": ["Base", "P0"], "visible": true})).unwrap();
    assert_eq!(shown(&mut h), [on, on]);
    h.app.run("browser.visibility", json!({"items": ["Third"], "visible": true, "isolate": true})).unwrap();
    assert_eq!(shown(&mut h), [off, off], "isolated without them");
    assert_eq!(h.app.session.weld_beads().len(), beads, "what exports read is as before");
    h.app.run("browser.visibility", json!({"visible": true, "unisolate": true})).unwrap();
    assert_eq!(shown(&mut h), [on, on]);
    h.app.run("browser.visibility", json!({"items": ["Base", "P0", "P1"], "visible": false})).unwrap();
    assert_eq!(shown(&mut h), [off, off]);
    let key = solidcraft_engine::Session::weld_bead_key(ids[0]);
    h.app.run("browser.visibility", json!({"tree_folders": [key], "visible": true, "isolate": true})).unwrap();
    assert!(shown(&mut h)[0].0, "the weld isolated shows its bead");
    h.app.run("browser.visibility", json!({"visible": true, "unisolate": true})).unwrap();

    // one weld isolated while a part is: its bead shows, until a part is isolated again
    h.app.run("browser.visibility", json!({"items": ["Base", "P0", "P1"], "visible": true})).unwrap();
    for _ in 0..2 {
        h.app.run("browser.visibility", json!({"items": ["Third"], "visible": true, "isolate": true})).unwrap();
        assert_eq!(shown(&mut h), [off, off]);
        h.app.run("browser.visibility", json!({"tree_folders": [key], "visible": true, "isolate": true})).unwrap();
        let world = shown(&mut h);
        assert!(world[0].0 && !world[1].0, "{world:?}");
    }
    h.app.run("browser.visibility", json!({"visible": true, "unisolate": true})).unwrap();
    assert_eq!(shown(&mut h), [on, on], "Unisolate brings back all of it");
}

/// #46200: a weld put at a fixed point has no body in its picks but the part its point goes with: it is hidden with
/// that part. One at a point on no part stays.
#[test]
fn a_weld_at_a_fixed_point_is_hidden_with_the_part_it_goes_with() {
    let mut h = Harness::new();
    let ids = plated_base(&mut h, 2, 20.0, false);
    for (id, part) in ids.iter().zip([Some("P0"), None]) {
        let weld = h.app.session.doc_mut().welds.iter_mut().find(|w| w.id == *id).unwrap();
        for pick in weld.settings.picks.values_mut().flatten() {
            pick.body = None;
            pick.from_edges = part.map(|part| solidcraft_engine::doc::weld::FromEdges { part: Some(part.into()), ..Default::default() });
        }
    }
    let gone = |h: &Harness| crate::hidden_welds::with_their_parts(&h.app.session).iter().copied().collect::<Vec<_>>();
    assert!(gone(&h).is_empty());
    h.app.run("browser.visibility", json!({"items": ["P0", "P1", "Base"], "visible": false})).unwrap();
    assert_eq!(gone(&h), [ids[0]]);
}

/// W927b: a click on the Welds folder's eye hides the beads of every weld and dims the folder, one undo step, and leaves each
/// weld's own eye; the next click brings back those that were shown.
#[test]
fn the_welds_folder_s_eye_is_clicked_in_the_browser_w927b() {
    let mut h = Harness::new();
    h.app.ui.show_browser = true;
    let ids = plated_base(&mut h, 2, 60.0, false);
    h.frames(3);
    let drawn = |h: &Harness| {
        let beads = h.app.session.weld_beads();
        [ids[0], ids[1]].map(|id| h.app.session.weld_bead_names(&[id]).iter().any(|name| beads.iter().any(|bead| bead.name == *name)))
    };
    assert_eq!(drawn(&h), [true, true]);
    let steps = h.app.session.undo.len();
    click(&mut h, "eye:Welds");
    h.frames(2);
    assert!(h.app.session.welds_folder_hidden(), "{:?}", crate::browser::drawn_rows());
    assert_eq!((drawn(&h), h.app.session.undo.len()), ([false, false], steps + 1));
    assert!(crate::scenario::handle_at("row:Welds").is_some(), "the folder stays listed");
    click(&mut h, "eye:Welds");
    h.frames(2);
    assert!(!h.app.session.welds_folder_hidden());
    assert_eq!(drawn(&h), [true, true]);
    // one weld hidden on its own stays so
    let key = solidcraft_engine::Session::weld_bead_key(ids[1]);
    h.app.run("browser.visibility", json!({"tree_folders": [key], "visible": false})).unwrap();
    for shown in [[false, false], [true, false]] {
        click(&mut h, "eye:Welds");
        h.frames(2);
        assert_eq!(drawn(&h), shown);
    }
}

/// W64: the Welds folder by review mark lists its groups as far as the review goes, not in the order of the welds.
#[test]
fn the_review_groups_stand_in_the_order_of_the_review_w979r() {
    let mut h = Harness::new();
    h.app.ui.show_browser = true;
    h.app.preferences.browser_rows_start_closed = false;
    let ids = plated_base(&mut h, 4, 40.0, false);
    for (id, mark) in [(ids[0], "approved"), (ids[1], "checked"), (ids[3], "draft")] {
        h.app.run("weld.review", json!({"ids": [id], "review": mark})).unwrap();
    }
    crate::browser::regroup_welds(&mut h.app, "welds", Some("review"));
    h.app.tree.weld_kind_folders.insert("welds".into());
    h.frames(3);
    let marks = ["ui.weld.review_group.none", "ui.weld.review.draft", "ui.weld.review.checked", "ui.weld.review.approved"];
    let marks = marks.map(crate::i18n::tr_dyn);
    let drawn: Vec<String> = crate::browser::drawn_rows().into_iter().map(|row| row.0).filter(|label| marks.contains(label)).collect();
    assert_eq!(drawn, marks);
}

/// W834: an a 3 at the two ends of a part, one 20 high and one 2 high, where legs of 2 fit (a 1.41): the symbol's row names
/// both sizes, as the two symbols in the view do.
#[test]
fn a_symbol_s_row_names_each_size_of_its_weld_w834() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for block in [
        json!({"length": 200, "width": 100, "height": 10, "corner": [-50, -50, -10], "operation": "new", "body_name": "Plate"}),
        json!({"length": 50, "width": 20, "height": 20, "corner": [0, -10, 0], "operation": "new", "body_name": "Step"}),
        json!({"length": 50, "width": 20, "height": 2, "corner": [50, -10, 0], "operation": "join", "targets": ["Step"]}),
    ] {
        h.app.run("solid.box", block).unwrap();
    }
    let state = h.app.session.model.state();
    let pick = |name: &str, p: [f64; 3]| {
        let index = state.body(name).unwrap().body.nearest_face(p.into()).unwrap().1;
        json!({"face": p, "body": name, "index": index})
    };
    let line = [pick("Step", [0.0, 0.0, 10.0]), pick("Plate", [-5.0, 0.0, 0.0]), pick("Step", [100.0, 0.0, 1.0]), pick("Plate", [105.0, 0.0, 0.0])];
    h.app.run("weld.create", json!({"weld_type": "fillet", "size": {"a": 3}, "face": "flat", "picks": {"line": line}})).unwrap();
    let caption = crate::model_weld_symbols::caption(&crate::model_weld_symbols::worked(&h.app)[0], |_| true);
    assert!(caption.starts_with("W1 a3 ⊿ + a1.4 ⊿"), "{caption}");
}

/// W135: a plate's hole filled with no part under it is drawn without the plug's sign, with words in
/// the tail; a sheet put under the hole brings the sign back, the symbol saved being the plug's.
#[test]
fn a_hole_welded_shut_has_no_plug_sign_on_the_model_until_a_part_lies_under_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let plate = |name: &str, z: f64| json!({"length": 40, "width": 40, "height": 8, "corner": [-20, -20, z], "operation": "new", "body_name": name});
    h.app.run("solid.box", plate("Plate", 0.0)).unwrap();
    h.app.run("solid.hole", json!({"position": [0, 0, 8], "direction": [0, 0, -1], "diameter": 12, "targets": ["Plate"]})).unwrap();
    let state = h.app.session.model.state();
    let top = state.body("Plate").unwrap().body.face_hits_by_ray([14.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap();
    let top = top.into_iter().find(|hit| (hit.point[2] - 8.0).abs() < 1e-6).unwrap();
    let picks = json!({"hole": [{"face": top.point, "body": "Plate", "index": top.face}]});
    h.app.run("weld.create", json!({"weld_type": "plug", "picks": picks})).unwrap();
    let caption = |h: &Harness| crate::model_weld_symbols::caption(&crate::model_weld_symbols::worked(&h.app)[0], |_| true);
    let shut = caption(&h);
    assert!(shut.ends_with("hole welded shut") && !shut.contains('⊓'), "{shut}");
    h.app.run("solid.box", plate("Under", -8.0)).unwrap();
    let plug = caption(&h);
    assert!(plug.contains('⊓') && !plug.contains("hole welded shut"), "{plug}");
}

/// W628: a plug's hole is read from the parts once and kept. A parameter nothing uses, and its bead made a body
/// (which fills the hole, and is no part of it), read nothing again and the sign keeps its d12; the hole drilled to
/// 14 is read again and says d14, a part added far off reads it again to the same, and each undo says what was.
#[test]
fn a_plug_s_hole_is_read_again_only_when_a_part_changes_w628() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let plate =
        |name: &str, x: f64, z: f64| json!({"length": 40, "width": 40, "height": 8, "corner": [x, -20, z], "operation": "new", "body_name": name});
    h.app.run("parameters.add", json!({"name": "d", "expression": "12", "unit": "mm"})).unwrap();
    h.app.run("solid.box", plate("Plate", -20.0, 0.0)).unwrap();
    h.app.run("solid.hole", json!({"position": [0, 0, 8], "direction": [0, 0, -1], "diameter": "d", "targets": ["Plate"]})).unwrap();
    h.app.run("solid.box", plate("Under", -20.0, -8.0)).unwrap();
    let state = h.app.session.model.state();
    let top = state.body("Plate").unwrap().body.face_hits_by_ray([14.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap();
    let top = top.into_iter().find(|hit| (hit.point[2] - 8.0).abs() < 1e-6).unwrap();
    let picks = json!({"hole": [{"face": top.point, "body": "Plate", "index": top.face}]});
    h.app.run("weld.create", json!({"weld_type": "plug", "picks": picks})).unwrap();
    let says = |h: &Harness, size: &str| {
        let caption = crate::model_weld_symbols::caption(&crate::model_weld_symbols::worked(&h.app)[0], |_| true);
        assert!(caption.contains(size) && caption.contains('⊓'), "{caption}, not {size}");
        crate::model_weld_symbols::hole_reads()
    };
    let reads = says(&h, "d12");

    h.app.run("parameters.add", json!({"name": "k", "expression": "4", "unit": ""})).unwrap();
    assert_eq!(says(&h, "d12"), reads, "no part changed");
    h.app.run("weld.to_bodies", json!({})).unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 3, "the bead is a body");
    assert_eq!(says(&h, "d12"), reads, "a bead made a body is no part");

    h.app.run("parameters.change", json!({"name": "d", "expression": "14"})).unwrap();
    assert_eq!(says(&h, "d14"), reads + 1, "the plate changed");
    h.app.run("solid.box", plate("Far", 500.0, 0.0)).unwrap();
    assert_eq!(says(&h, "d14"), reads + 2, "every part counts");
    h.app.run("edit.undo", json!({})).unwrap();
    says(&h, "d14");
    h.app.run("edit.undo", json!({})).unwrap();
    says(&h, "d12");
}

/// A spot weld on a box's top, seen from the front, and its symbol drawn: the harness and the id.
fn front_spot_weld() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let spot = json!({"weld_type": "spot", "size": {"d": "6"}, "picks": {"point": [{"point": [40, 20, 30]}]}});
    let id = h.app.run("weld.create", spot).unwrap()["id"].as_u64().unwrap();
    h.step(&json!({"camera": {"yaw": 0.0, "pitch": 0.0}})).unwrap();
    h.frames(3);
    (h, id)
}

/// T135: a section across the box in front of the spot (y 20) and one behind it: the one that cuts the
/// spot away takes its symbol too, the other leaves it, and a section taken off brings it back.
#[test]
fn a_section_that_cuts_a_weld_away_hides_its_symbol() {
    let drawn = |at: i32| {
        let (mut h, id) = front_spot_weld();
        h.app.run("inspect.section", json!({"plane": "XZ", "offset": at})).unwrap();
        h.frames(3);
        let shown = crate::model_weld_symbols::drawn_rect(id).is_some();
        h.app.session.section.clear();
        h.frames(3);
        assert!(crate::model_weld_symbols::drawn_rect(id).is_some(), "back without the section");
        shown
    };
    // (the plane looks to -y: these lie at y 10 and 30. Whichever side of it is hidden, one of the two hides y 20)
    assert_ne!(drawn(-10), drawn(-30));
}

/// W17 (#28067): dragging a weld's symbol moves its elbow with the shared drag, on the plane of
/// the joint's frame that faces the screen, and saves the place in that frame
/// (`weld.symbol.place {offset}`): one undo step for the whole drag, and the symbol is drawn where
/// it was dropped.
#[test]
fn dragging_a_weld_symbol_moves_its_elbow_in_the_welds_frame_in_one_step() {
    let (mut h, id) = front_spot_weld();
    let before = crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn");
    let (from, to) = (before.center(), before.center() + egui::vec2(80.0, 0.0));
    let steps = h.app.session.undo.len();
    h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]], "steps": 6})).unwrap();
    h.frames(2);
    // The point's frame: along x, toward the side (up, z), across both (-y, toward the viewer).
    let offset = h.app.session.doc.welds[0].symbol_place.and_then(|p| p.offset).expect("the drag saved a place");
    assert!(offset[0] > 1.0 && offset[1] > 0.0 && offset[2] == 0.0, "moved on the face-on plane, right and still above: {offset:?}");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step for the whole drag");
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
    let after = crate::model_weld_symbols::drawn_rect(id).expect("still drawn");
    assert!((after.center().x - to.x).abs() < 4.0 && (after.center().y - to.y).abs() < 4.0, "drawn where it was dropped: {after:?} vs {to:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.welds[0].symbol_place, None);
}

/// W17: the arrowhead of a weld at a point has nowhere to slide; dragging it moves the symbol and
/// never the part under it (a one-face groove's plate was dragged away, 14 Dec).
#[test]
fn dragging_a_point_welds_arrowhead_moves_its_symbol_not_the_part() {
    let (mut h, id) = front_spot_weld();
    let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("the symbol is drawn");
    let to = arrow + egui::vec2(60.0, -20.0);
    let steps = h.app.session.undo.len();
    h.step(&json!({"drag": [[arrow.x, arrow.y], [to.x, to.y]], "steps": 6})).unwrap();
    h.frames(2);
    let place = h.app.session.doc.welds[0].symbol_place.expect("the drag moved the symbol");
    assert!(place.offset.is_some() && place.along.is_none(), "{place:?}");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one step, the symbol's alone");
}

/// W17: a click on a weld's symbol selects its weld, as its Welds row does, and the symbol glows;
/// a double-click opens the weld in the Weld panel.
#[test]
fn a_click_on_a_weld_symbol_selects_its_weld_and_a_double_click_edits_it() {
    let (mut h, id) = front_spot_weld();
    let at = crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn").center();
    assert!(!crate::model_weld_symbols::drawn_glow(id), "no glow before it is picked");
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(1);
    assert_eq!(h.app.tree.selected_weld, Some(id));
    assert!(crate::model_weld_symbols::drawn_glow(id), "the selected weld's symbol is drawn glowing");
    assert!(h.app.dialog.is_none(), "a click opens nothing");
    h.step(&json!({"click": [at.x, at.y], "double": true})).unwrap();
    h.frames(1);
    let editing = match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Weld(state)) => state.editing,
        _ => None,
    };
    assert_eq!(editing, Some(id), "the double-click opened the weld in its panel");
}

/// W124: a right-click on a weld's symbol in the view opens the symbol's menu, and V there hides the
/// symbol and not the bead, one undo step.
#[test]
fn a_right_click_on_a_weld_symbol_opens_its_menu_and_v_hides_it() {
    let (mut h, id) = front_spot_weld();
    let at = crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn").center();
    let steps = h.app.session.undo.len();
    h.step(&json!({"click": [at.x, at.y], "button": "right"})).unwrap();
    h.frames(1);
    assert!(h.app.viewport.context_menu.is_some(), "a menu opened");
    assert_eq!(h.app.menu.target, Target::WeldSymbol { id });
    h.step(&json!({"key": "V"})).unwrap();
    h.frames(2);
    assert!(crate::model_weld_symbols::drawn_rect(id).is_none(), "V hides the symbol");
    assert!(!h.app.session.weld_hidden(id), "the bead stays");
    assert_eq!(h.app.session.undo.len(), steps + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert!(crate::model_weld_symbols::drawn_rect(id).is_some(), "undone");
}

/// A plate standing on another, a fillet weld along its foot, seen at an angle: the harness and the
/// weld's id.
fn fillet_weld() -> (Harness, u64) {
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 60, "height": 8, "body_name": "Base"})).unwrap();
    h.app.run("solid.box", json!({"length": 8, "width": 40, "height": 50, "corner": [36, 10, 8], "operation": "new", "body_name": "Plate"})).unwrap();
    // The face of `body` whose outward normal is `n`.
    let face = |h: &Harness, body: &str, n: [f64; 3]| {
        let state = h.app.session.model.state();
        let b = &state.body(body).unwrap().body;
        (0..b.face_count())
            .find(|&f| b.planar_face(f).and_then(|p| p.x.cross(p.y).normalized()).is_some_and(|m| m.dot(cad_values::Vec3::from(n)) > 1.0 - 1e-9))
            .unwrap()
    };
    let (top, side) = (face(&h, "Base", [0.0, 0.0, 1.0]), face(&h, "Plate", [1.0, 0.0, 0.0]));
    let picks = json!({"line": [{"face": [60, 30, 8], "body": "Base", "index": top}, {"face": [44, 30, 30], "body": "Plate", "index": side}]});
    let id = h.app.run("weld.create", json!({"weld_type": "fillet", "size": {"a": "4"}, "picks": picks})).unwrap()["id"].as_u64().unwrap();
    h.step(&json!({"camera": {"yaw": -0.785, "pitch": 0.615}})).unwrap();
    h.frames(3);
    (h, id)
}

/// W17 (#28080): dragging a weld symbol's arrowhead slides it along its joint
/// (`weld.symbol.place {along}`), one undo step, and the symbol stays where it was.
#[test]
fn dragging_a_weld_symbols_arrow_slides_it_along_the_joint_in_one_step() {
    let (mut h, id) = fillet_weld();
    let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("the symbol is drawn at its joint");
    let steps = h.app.session.undo.len();
    let to = arrow + egui::vec2(40.0, -25.0);
    h.step(&json!({"drag": [[arrow.x, arrow.y], [to.x, to.y]], "steps": 6})).unwrap();
    h.frames(2);
    let place = h.app.session.doc.welds[0].symbol_place.expect("the drag saved a place");
    let along = place.along.expect("the arrow's place along the run");
    assert!((along - 0.5).abs() > 0.05 && (0.0..=1.0).contains(&along), "slid along the joint: {along}");
    assert_eq!(place.offset, None, "the symbol itself stays where it was");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step for the whole drag");
    assert!(crate::dim_view::dragged().is_none(), "the drag ended");
}

/// W555: From/To 0 to 10 of a 40 mm joint: the arrow stands 15 off the joint's middle, on the bead. The symbol
/// dragged is where it was dropped; the arrow slid then takes the symbol along from there, the offset saved
/// from the arrow and no more from the joint's middle: 15 less or more along the joint.
#[test]
fn a_weld_symbol_with_its_arrow_off_the_middle_is_dragged_from_where_it_stands_w555() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 60, "height": 8, "body_name": "Base"})).unwrap();
    h.app.run("solid.box", json!({"length": 8, "width": 40, "height": 50, "corner": [36, 10, 8], "operation": "new", "body_name": "Plate"})).unwrap();
    let face = |body: &str, at: [f64; 3]| {
        let index = h.app.session.model.state().body(body).unwrap().body.nearest_face(at.into()).unwrap().1;
        json!({"face": at, "body": body, "index": index})
    };
    let picks = json!({"line": [face("Base", [60.0, 30.0, 8.0]), face("Plate", [44.0, 30.0, 30.0])]});
    let weld = json!({"weld_type": "fillet", "size": {"a": "4"}, "picks": picks, "extent": ["0 mm", "10 mm"]});
    let id = h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap();
    h.step(&json!({"camera": {"yaw": -0.785, "pitch": 0.615}})).unwrap();
    h.frames(3);
    let from = crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn").center();
    let to = from + egui::vec2(60.0, -40.0);
    h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]], "steps": 6})).unwrap();
    h.frames(2);
    let after = crate::model_weld_symbols::drawn_rect(id).expect("still drawn").center();
    assert!((after - to).length() < 4.0, "drawn where it was dropped: {after:?}, not {to:?}");
    let offset = |h: &Harness| h.app.session.doc.welds[0].symbol_place.and_then(|p| p.offset).expect("a place is saved");
    let before = offset(&h);
    let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("the arrow is drawn");
    h.step(&json!({"drag": [[arrow.x, arrow.y], [arrow.x + 40.0, arrow.y - 25.0]], "steps": 6})).unwrap();
    h.frames(2);
    let slid = offset(&h);
    assert!(h.app.session.doc.welds[0].symbol_place.is_some_and(|p| p.along.is_some()));
    let by: [f64; 3] = std::array::from_fn(|k| (slid[k] - before[k]).abs());
    assert!((by[0] - 15.0).abs() < 1e-3 && by[1] < 1e-9 && by[2] < 1e-9, "{before:?}, {slid:?}");
}

/// W625: a bar r 20 standing on a plate, clicked in front, at (40, 10): the arrow dragged to the right slides round
/// its foot, 20 from the bar's middle (40, 30) on the plate's top at z 8, one undo step. It stood still, the symbol
/// moving in its place.
#[test]
fn dragging_a_weld_symbols_arrow_slides_it_round_a_bar_w625() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 60, "height": 8, "body_name": "Base"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [40, 30, 8], "radius": 20, "height": 40, "operation": "new", "body_name": "Bar"})).unwrap();
    let face = |body: &str, at: [f64; 3]| {
        let index = h.app.session.model.state().body(body).unwrap().body.nearest_face(at.into()).unwrap().1;
        json!({"face": at, "body": body, "index": index})
    };
    let picks = json!({"line": [face("Bar", [40.0, 10.0, 30.0]), face("Base", [40.0, 4.0, 8.0])]});
    let id = h.app.run("weld.create", json!({"weld_type": "fillet", "size": {"a": "4"}, "picks": picks})).unwrap()["id"].as_u64().unwrap();
    h.step(&json!({"camera": {"yaw": 0.0, "pitch": 0.8}})).unwrap();
    h.frames(3);
    let at = |h: &Harness| crate::model_weld_symbols::worked(&h.app)[0].place().expect("a place").arrow;
    let before = at(&h);
    assert!((before[0] - 40.0).abs() < 0.1 && (before[1] - 10.0).abs() < 0.1 && (before[2] - 8.0).abs() < 0.1, "{before:?}");
    let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("the symbol is drawn at its joint");
    let steps = h.app.session.undo.len();
    h.step(&json!({"drag": [[arrow.x, arrow.y], [arrow.x + 60.0, arrow.y]], "steps": 6})).unwrap();
    h.frames(2);
    let place = h.app.session.doc.welds[0].symbol_place.expect("the drag saved a place");
    assert!(place.along.is_some() && place.offset.is_none(), "{place:?}");
    let [x, y, z] = at(&h);
    let off = ((x - 40.0) * (x - 40.0) + (y - 30.0) * (y - 30.0)).sqrt();
    assert!(x > 42.0 && y < 30.0 && (off - 20.0).abs() < 0.05 && (z - 8.0).abs() < 0.05, "{x} {y} {z}");
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step for the whole drag");
}

/// pg2 group 6: the symbols on the model are drawn as the weld panel draws them, ISO 2553 A's
/// dashed line below on either side (pg2-2); the weld open in its panel draws the panel's symbol
/// as it stands, before Done (W3); three spots in one weld draw a symbol each, and grouped, the
/// even row draws one, d ○ n (e) (6.3).
#[test]
fn weld_symbols_on_the_model_follow_the_panel_and_draw_each_spot() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let points = |y: f64| json!({"point": [{"point": [10, y, 30]}, {"point": [30, y, 30]}, {"point": [50, y, 30]}]});
    let each = h.app.run("weld.create", json!({"weld_type": "spot", "size": {"d": "6"}, "picks": points(10.0)})).unwrap()["id"].as_u64().unwrap();
    // a row of its own: the same spots twice are one weld already there (edit it instead)
    let once =
        h.app.run("weld.create", json!({"weld_type": "spot", "size": {"d": "6"}, "picks": points(30.0), "spots_grouped": true})).unwrap()["id"]
            .as_u64()
            .unwrap();
    h.frames(3);
    assert_eq!(crate::model_weld_symbols::drawn_count(each), 3);
    assert_eq!(crate::model_weld_symbols::drawn_count(once), 1);
    let mut record = h.app.session.doc.welds[0].clone();
    for side in ["arrow", "other"] {
        record.settings.side = side.into();
        let below = solidcraft_feature_weld::symbol_drawing::Convention::Iso2553_2019A {
            identification: solidcraft_feature_weld::symbol_drawing::IdentificationLine::Below,
        };
        assert_eq!(record.settings.convention(), Ok(below), "{side}");
    }
    crate::dialogs_weld::edit(&mut h.app, once);
    h.frames(2);
    let saved = crate::model_weld_symbols::drawn_rect(once).expect("drawn while it is edited");
    if let Some(crate::dialogs::Kind::Weld(state)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        state.panel.process = "135 tail shown at once".into();
    }
    h.frames(2);
    let live = crate::model_weld_symbols::drawn_rect(once).expect("drawn while it is edited");
    assert!(live.width() > saved.width() + 20.0, "the tail typed in the panel is drawn: {saved:?} -> {live:?}");
    assert_eq!(crate::model_weld_symbols::drawn_count(once), 1, "the panel keeps the row grouped");
}

/// Two welds' spots, 60 mm one behind the other seen from the front, so that their symbols fall on one
/// place of the screen; and the view left alone until it counts as still.
fn spot_welds_in_line() -> (Harness, [u64; 2]) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 100, "height": 30, "body_name": "Box"})).unwrap();
    let ids = [20, 80].map(|y| {
        let spot = json!({"weld_type": "spot", "size": {"d": "6"}, "picks": {"point": [{"point": [40, y, 30]}]}});
        h.app.run("weld.create", spot).unwrap()["id"].as_u64().unwrap()
    });
    h.step(&json!({"camera": {"yaw": 0.0, "pitch": 0.0}})).unwrap();
    h.frames_at_rest(0.5, 0.016);
    (h, ids)
}

/// W532: symbols of two welds that fall on one place are drawn clear of each other; at places the user
/// chose they stay.
#[test]
fn two_welds_symbols_do_not_lie_over_each_other() {
    let (mut h, ids) = spot_welds_in_line();
    let rects = || ids.map(|id| crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn"));
    let [a, b] = rects();
    assert!(!a.intersects(b), "{a:?} {b:?}");
    assert!(a.left() < b.right() && b.left() < a.right(), "one over the other, not beside it: {a:?} {b:?}");
    for id in ids {
        h.app.run("weld.symbol.place", json!({"id": id, "offset": [0, 0, 0]})).unwrap();
    }
    h.frames_at_rest(0.5, 0.016);
    let [a, b] = rects();
    assert!(a.intersects(b), "a place the user chose is kept: {a:?} {b:?}");
}

/// W532: symbols move clear of each other only once the view stands still. Turned to look from above,
/// where the spots lie 60 mm apart, the one moved aside keeps its place by its arrow, then goes back
/// once; turned to the front again it lies over the other until the view stands, then moves once.
#[test]
fn weld_symbols_move_clear_only_once_the_view_stands_still() {
    let (mut h, [first, second]) = spot_welds_in_line();
    let rect = |id: u64| crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn");
    let by_arrow = |id: u64| rect(id).center() - crate::model_weld_symbols::drawn_arrow(id).expect("the symbol is drawn");
    let aside = by_arrow(second);
    assert!((aside - by_arrow(first)).length() > 10.0, "moved aside: {aside:?}");
    for pitch in [0.4, 0.8, 1.2] {
        h.step(&json!({"camera": {"yaw": 0.0, "pitch": pitch}})).unwrap();
        assert!((by_arrow(second) - aside).length() < 1.0, "kept at {pitch}: {:?}", by_arrow(second));
    }
    h.frames_at_rest(0.5, 0.016);
    assert!((by_arrow(second) - by_arrow(first)).length() < 1.0, "nothing to be clear of: its default place");
    h.step(&json!({"camera": {"yaw": 0.0, "pitch": 0.0}})).unwrap();
    assert!(rect(first).intersects(rect(second)), "not moved while the view moves");
    h.frames_at_rest(0.5, 0.016);
    let stands = rect(second);
    assert!(!rect(first).intersects(stands) && (by_arrow(second) - aside).length() < 1.0, "moved once it stands: {stands:?}");
    h.frames_at_rest(0.5, 0.016);
    assert_eq!(rect(second), stands, "and stays");
}

/// W550: with its tail's items below each other a symbol on the model is narrower and higher, and still
/// drawn clear of another at the same place; its row keeps the tail on one line. Four items are three
/// steps of 1.25 lettering heights and a line, 4.7 or more; on one line the symbol is some 2.5 high.
#[test]
fn a_weld_symbol_with_its_tail_below_itself_stays_clear_of_the_next_w550() {
    let (mut h, first) = front_spot_weld();
    let spot = json!({"weld_type": "spot", "size": {"d": "6"}, "position": "PA", "filler": "ISO 14341-A G 3Si1", "wps": "WPS-0147 rev 3",
        "tail_text": "grind flush on site", "picks": {"point": [{"point": [40, 30, 30]}]}});
    let second = h.app.run("weld.create", spot).unwrap()["id"].as_u64().unwrap();
    // (symbols move clear of each other once the view stands still: W532)
    h.frames_at_rest(0.5, 0.016);
    let rect = |id: u64| crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn");
    let row = |h: &Harness| {
        let welds = crate::model_weld_symbols::worked(&h.app);
        crate::model_weld_symbols::caption(welds.iter().find(|w| w.id == second).unwrap(), |_| true)
    };
    let (one_line, named) = (rect(second), row(&h));
    h.app.run("weld.symbol.look", json!({"id": second, "look": {"tail_lines": true}})).unwrap();
    h.frames(2);
    let below = rect(second);
    assert!(below.height() > 1.5 * one_line.height() && below.width() < one_line.width() - 100.0, "{one_line:?} -> {below:?}");
    assert!(!below.intersects(rect(first)), "{below:?} over {:?}", rect(first));
    assert_eq!(row(&h), named);
    h.app.run("weld.symbol.look", json!({"id": second, "look": {}})).unwrap();
    h.frames(2);
    assert_eq!(rect(second), one_line, "off: as before");
}

/// W79, H42: on a bevel cut in the model the arrow line's last piece points at the cut plate (ISO 2553:2019 4.6.3). Two
/// plates of 10, 2 apart, the right one chamfered 8 at the top. The arrow line comes (-36, 28) / 45.607 = (-0.7894, 0.6139)
/// and its last 0.4, 18.243, leans halfway to the cut plate. From the front that is (1, 0): along (0.2106, 0.6139) /
/// 0.6491 = (0.3245, 0.9459), starting (-5.92, -17.26) from the arrow. From behind it is (-1, 0): along (-1.7894, 0.6139) /
/// 1.8918 = (-0.9459, 0.3245), starting (17.26, -5.92). As a V, both plates cut, the line stays straight.
#[test]
fn a_bent_arrow_line_points_at_the_plate_bevelled_in_the_model_w881b() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("Left", -41), ("Right", 1)] {
        let plate = json!({"length": 40, "width": 60, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name});
        h.app.run("solid.box", plate).unwrap();
    }
    h.app.run("solid.chamfer", json!({"body": "Right", "edges": [[1, 30, 10]], "distance": 8})).unwrap();
    let (near, state) = ([-5.0, 30.0, 10.0], h.app.session.model.state());
    let left = &state.body("Left").expect("the square plate").body;
    let top = left.face_within(near.into(), 1e-3).unwrap().expect("its top");
    let weld = json!({"weld_type": "butt", "groove": "bevel", "face": "flat", "size": {"h": 1},
        "picks": {"groove": [{"face": near, "body": "Left", "index": top}]}});
    let id = h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap();
    h.app.run("weld.symbol.look", json!({"look": {"jogged": true}})).unwrap();
    for (yaw, [x, y]) in [(0.0, [-5.92, -17.26]), (std::f64::consts::PI, [17.26, -5.92])] {
        h.step(&json!({"camera": {"yaw": yaw, "pitch": 0.0}})).unwrap();
        h.frames_at_rest(0.5, 0.016);
        let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("the symbol is drawn");
        let off = crate::model_weld_symbols::drawn_bend(id).expect("a bevel bends the line") - arrow;
        assert!((off.x - x).abs() < 0.05 && (off.y - y).abs() < 0.05, "yaw {yaw}: {off:?}, not {x} {y}");
    }
    // the same joint with the left plate cut too, a V: either may be cut, no bend
    h.app.run("weld.delete", json!({"id": id})).unwrap();
    h.app.run("solid.chamfer", json!({"body": "Left", "edges": [[-1, 30, 10]], "distance": 8})).unwrap();
    let state = h.app.session.model.state();
    let near = [-15.0, 30.0, 10.0];
    let top = state.body("Left").unwrap().body.face_within(near.into(), 1e-3).unwrap().expect("its top");
    let weld = json!({"weld_type": "butt", "groove": "v", "face": "flat", "size": {"h": 1},
        "picks": {"groove": [{"face": near, "body": "Left", "index": top}]}});
    let id = h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap();
    h.frames_at_rest(0.5, 0.016);
    assert!(crate::model_weld_symbols::drawn_arrow(id).is_some(), "the symbol is drawn");
    assert_eq!(crate::model_weld_symbols::drawn_bend(id), None, "a V's line stays straight");
}

/// W79: the arrow line bends where the look asks for it. The elbow stands (36, -28) from the arrow, 45.607 long, so the
/// line leans less to the vertical: its last 0.4, 18.243, runs along (-36, 28) / 45.607 + (0, 1) made unit,
/// (-0.4393, 0.8983), and starts (8.01, -16.39) from the arrow. A square groove's line stays straight.
#[test]
fn a_weld_symbol_s_arrow_line_bends_where_its_look_asks_w79() {
    let (mut h, id) = front_spot_weld();
    let bend = || crate::model_weld_symbols::drawn_bend(id);
    assert_eq!(bend(), None, "straight unless asked");
    h.app.run("weld.symbol.look", json!({"look": {"jogged": true}})).unwrap();
    h.frames(3);
    let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("the symbol is drawn");
    let off = bend().expect("the design asks for it") - arrow;
    assert!((off.x - 8.01).abs() < 0.05 && (off.y + 16.39).abs() < 0.05, "{off:?}");
    h.app.run("weld.symbol.look", json!({"id": id, "look": {"jogged": false}})).unwrap();
    h.frames(3);
    assert_eq!(bend(), None, "the weld's own look wins");
}

/// W51: two spot welds of one size have one symbol with an arrow to each from its menu, and a symbol each again; one
/// whose symbol looks otherwise has its own meanwhile. A weld of three spots has one symbol with three arrows.
#[test]
fn one_weld_symbol_has_an_arrow_to_each_of_several_same_welds_w51() {
    use crate::model_weld_symbols::{drawn_arrow, drawn_count, drawn_rect, drawn_signs};
    let (mut h, first) = front_spot_weld();
    let spot = |points: serde_json::Value| json!({"weld_type": "spot", "size": {"d": "6"}, "picks": {"point": points}});
    let second = h.app.run("weld.create", spot(json!([{"point": [70, 20, 30]}]))).unwrap()["id"].as_u64().unwrap();
    h.frames(3);
    assert_eq!(drawn_signs(), 2);
    let own = drawn_arrow(second).unwrap();
    h.app.run("weld.symbol.place", json!({"id": first, "with": [second]})).unwrap();
    h.frames(3);
    assert_eq!((drawn_signs(), drawn_count(first), drawn_count(second)), (1, 1, 1));
    assert_eq!(drawn_arrow(second), Some(own), "its arrow lands where it did");
    assert!(!drawn_rect(second).unwrap().is_positive());
    let menu = |h: &Harness| crate::browser::weld_symbol_items(&h.app, second).into_iter().find(|item| item.id == "weld.symbol.place");
    assert_eq!(menu(&h).and_then(|item| item.params), Some(json!({"id": first, "with": []})));
    h.app.run("weld.symbol.look", json!({"id": second, "look": {"font_size": 20}})).unwrap();
    h.frames(3);
    assert_eq!(drawn_signs(), 2, "no longer the same");
    h.app.run("weld.symbol.look", json!({"id": second})).unwrap();
    h.app.run("weld.symbol.place", json!({"id": first, "with": []})).unwrap();
    h.frames(3);
    assert_eq!(drawn_signs(), 2);
    assert!(menu(&h).is_none(), "one weld of one spot");
    let row = json!([{"point": [10, 35, 30]}, {"point": [30, 35, 30]}, {"point": [60, 35, 30]}]);
    let three = h.app.run("weld.create", spot(row)).unwrap()["id"].as_u64().unwrap();
    h.frames(3);
    assert_eq!((drawn_signs(), drawn_count(three)), (5, 3));
    h.app.run("weld.symbol.place", json!({"id": three, "with": [three]})).unwrap();
    h.frames(3);
    assert_eq!((drawn_signs(), drawn_count(three)), (3, 3));
}

/// W51: a symbol of two lines moved down clear of others is laid out anew: with its elbow under the arrow its lines
/// go on downwards, so that the first operation's still stands nearest the arrowhead. Three spot welds on one place of
/// the screen show a V and the run on its back in AWS: the second moves up, the third down, for both places above are
/// taken. Down is by the symbol's height, over 3 times its lettering of 10 or more, and 4: past the 28 points its
/// elbow stood over the arrow.
#[test]
fn a_symbol_of_two_lines_moved_under_its_arrow_is_laid_out_downwards_w51() {
    let (mut h, [first, second]) = spot_welds_in_line();
    let spot = json!({"weld_type": "spot", "size": {"d": "6"}, "picks": {"point": [{"point": [40, 50, 30]}]}});
    let third = h.app.run("weld.create", spot).unwrap()["id"].as_u64().unwrap();
    for weld in &mut h.app.session.doc_mut().welds {
        let set = json!({"arrow_side": {"sign": "single_v_butt"}, "other_side": {"sign": "backing_run"}});
        weld.settings.symbol_by_hand = Some(serde_json::from_value(set).unwrap());
        weld.settings.symbol_standard = "aws_a2_4_2020".into();
        weld.symbol = None;
    }
    h.frames_at_rest(0.5, 0.016);
    let rect = |id: u64| crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn");
    for (id, under) in [(first, false), (second, false), (third, true)] {
        let elbow = crate::model_weld_symbols::drawn_elbow(id).expect("the symbol is drawn");
        let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("the symbol is drawn");
        assert_eq!(elbow.y > arrow.y, under, "{id}: elbow {elbow:?}, arrow {arrow:?}");
        // (from the first line's elbow the greater part lies away from the arrow)
        assert_eq!(rect(id).center().y > elbow.y, under, "{id}: elbow {elbow:?}, ink {:?}", rect(id));
    }
    assert!(!rect(third).intersects(rect(first)) && !rect(third).intersects(rect(second)), "still clear of both");
}

/// W532: the way a symbol 100 x 30 moves clear of others as large, 4 points between them.
#[test]
fn a_weld_symbol_moves_the_shorter_way_clear_of_the_others() {
    let at = |y: f32| egui::Rect::from_min_size(egui::pos2(0.0, y), egui::vec2(100.0, 30.0));
    let by = |taken: &[f32]| crate::model_weld_symbols::clear_of(at(0.0), &taken.iter().map(|y| at(*y)).collect::<Vec<_>>());
    assert_eq!(by(&[]), 0.0);
    assert_eq!(by(&[40.0]), 0.0, "10 clear");
    assert_eq!(by(&[0.0]), -34.0, "the same place: up by 30 + 4");
    assert_eq!(by(&[20.0]), -14.0, "up: its bottom, 30, to 20 - 4");
    assert_eq!(by(&[-20.0]), 14.0, "down: its top, 0, to 10 + 4");
    assert_eq!(by(&[0.0, -34.0]), 34.0, "the place above is taken: below");
    assert_eq!(by(&[0.0, -34.0, 34.0]), -68.0, "both are: two up");
    assert_eq!(by(&[0.0, -34.0, 34.0, -68.0, 68.0]), 0.0, "five there already: it stays");
}

/// W79: the design's default font size scales every weld symbol on the model, a weld's own size wins
/// over it, and the look set in the open panel shows before Done.
#[test]
fn weld_symbols_on_the_model_take_their_own_look_over_the_designs() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let spot = |at: i32, look: serde_json::Value| json!({"weld_type": "spot", "size": {"d": "6"}, "picks": {"point": [{"point": [at, 20, 30]}]}, "symbol_look": look});
    let plain = h.app.run("weld.create", spot(20, serde_json::Value::Null)).unwrap()["id"].as_u64().unwrap();
    let own = h.app.run("weld.create", spot(60, json!({"font_size": 10}))).unwrap()["id"].as_u64().unwrap();
    h.frames(3);
    let height = |id: u64| crate::model_weld_symbols::drawn_rect(id).expect("drawn").height();
    let (plain_before, own_before) = (height(plain), height(own));
    h.app.run("weld.symbol.look", json!({"look": {"font_size": 40, "colour": [200, 30, 30]}})).unwrap();
    h.frames(2);
    assert!(height(plain) > 1.8 * plain_before, "the design's size scales it: {plain_before} -> {}", height(plain));
    assert!((height(own) - own_before).abs() < 0.5, "its own size wins: {own_before} -> {}", height(own));
    crate::dialogs_weld::edit(&mut h.app, own);
    h.frames(2);
    if let Some(crate::dialogs::Kind::Weld(state)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        state.panel.symbol_look.font_size = Some(40.0);
    }
    h.frames(2);
    assert!(height(own) > 1.8 * own_before, "the panel's size shows before Done: {own_before} -> {}", height(own));
}

/// #24180 W18: each weld's row under Weld Symbols has its own eye. It hides that weld's symbol
/// only, one undo step, and the row stays (faded) so the symbol comes back from it.
#[test]
fn a_weld_rows_eye_hides_only_its_own_symbol() {
    let mut h = Harness::new();
    h.app.ui.show_browser = true;
    // two welds each placed on a joint of its own (no weld placed nowhere, 18 Dec)
    let [first, second] = plated_base(&mut h, 2, 40.0, false)[..] else { panic!("two welds") };
    h.frames(3);
    assert!(crate::model_weld_symbols::drawn_rect(first).is_some() && crate::model_weld_symbols::drawn_rect(second).is_some());
    let steps = h.app.session.undo.len();
    click(&mut h, "eye:W2");
    h.frames(2);
    assert!(h.app.session.visibility.hidden_weld_symbols.contains(&second), "W2's own symbol is hidden");
    assert!(crate::model_weld_symbols::drawn_rect(second).is_none(), "W2's symbol is not drawn");
    assert!(crate::model_weld_symbols::drawn_rect(first).is_some(), "W1's still is");
    assert!(crate::model_weld_symbols::shown(&h.app), "the group stays shown");
    assert_eq!(h.app.session.undo.len(), steps + 1);
    assert!(crate::scenario::handle_at("row:W2").is_some(), "its row stays, to bring it back");
    click(&mut h, "eye:W2");
    h.frames(2);
    assert!(crate::model_weld_symbols::drawn_rect(second).is_some(), "the row's eye shows it again");
}

/// W64: in the Welds folder listed by type and size, a group's eye hides the beads of its welds alone, one undo step,
/// and shows them again.
#[test]
fn the_eye_of_a_type_and_size_hides_its_welds() {
    let mut h = Harness::new();
    h.app.ui.show_browser = true;
    let ids = plated_base(&mut h, 3, 40.0, false);
    // the third is another size: a group of its own
    h.app.session.doc_mut().welds[2].settings.size.insert("a".into(), 5.0);
    h.app.tree.weld_kind_folders.insert("welds".into());
    h.frames(3);
    if crate::scenario::handle_at("eye:Fillet a4").is_none() {
        click(&mut h, "fold:Welds");
        h.frames(2);
    }
    let hidden = |h: &Harness| ids.iter().map(|id| h.app.session.weld_hidden(*id)).collect::<Vec<_>>();
    let steps = h.app.session.undo.len();
    click(&mut h, "eye:Fillet a4");
    assert_eq!(hidden(&h), [true, true, false]);
    assert_eq!(h.app.session.undo.len(), steps + 1);
    click(&mut h, "eye:Fillet a4");
    assert_eq!(hidden(&h), [false; 3]);
}

/// `n` plates standing on a base `pitch` mm apart, a fillet weld on each (`holes`: the base is also
/// drilled in the gaps): the weld ids, in the plates' order.
fn plated_base(h: &mut Harness, n: usize, pitch: f64, holes: bool) -> Vec<u64> {
    h.app.home.open = false;
    let at = |i: usize| pitch * i as f64;
    h.app
        .run("solid.box", json!({"length": at(n) + 10.0, "width": 40, "height": 8, "corner": [-10, -20, 0], "operation": "new", "body_name": "Base"}))
        .unwrap();
    if holes {
        for i in 0..n {
            h.app.run("solid.hole", json!({"position": [at(i) + 14.0, 10, 8], "direction": [0, 0, -1], "diameter": 4, "targets": ["Base"]})).unwrap();
        }
    }
    for i in 0..n {
        h.app
            .run(
                "solid.box",
                json!({"length": 8, "width": 40, "height": 32, "corner": [at(i), -20, 8], "operation": "new", "body_name": format!("P{i}"), "name": format!("p{i}")}),
            )
            .unwrap();
    }
    (0..n).map(|i| weld_plate(h, "Base", &format!("P{i}"), at(i))).collect()
}

/// A fillet weld where the plate `plate`, 8 mm thick from `x`, stands on the top (z = 8) of
/// `base`, on the plate's +x side: the weld id.
fn weld_plate(h: &mut Harness, base: &str, plate: &str, x: f64) -> u64 {
    let state = h.app.session.model.state();
    let hit = |body: &str, from: [f64; 3], dir: [f64; 3], axis: usize, at: f64| {
        let hits = state.body(body).unwrap().body.face_hits_by_ray(from, dir).unwrap();
        hits.into_iter().find(|hit| (hit.point[axis] - at).abs() < 1e-6).unwrap()
    };
    let side = hit(plate, [x + 14.0, 0.0, 20.0], [-1.0, 0.0, 0.0], 0, x + 8.0);
    let top = hit(base, [x + 14.0, 0.0, 50.0], [0.0, 0.0, -1.0], 2, 8.0);
    let weld = json!({"weld_type": "fillet", "size": {"a": 4}, "process": "135", "picks": {"line": [
        {"face": side.point, "body": plate, "index": side.face},
        {"face": top.point, "body": base, "index": top.face}
    ]}});
    h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap()
}

/// Each weld's id and where its symbol stands, as the view works them out now.
fn places(h: &Harness) -> Vec<(u64, Option<Resolved>)> {
    crate::model_weld_symbols::worked(&h.app).iter().map(|w| (w.id, w.place())).collect()
}

/// Weld `id`'s place with the kernel asked directly, as the view did before it kept ties.
fn place_direct(h: &Harness, id: u64) -> Option<Resolved> {
    let state = h.app.session.model.state();
    let record = h.app.session.doc.welds.iter().find(|w| w.id == id).unwrap();
    let parts: Vec<(&str, &Body)> = record
        .settings
        .picks
        .values()
        .flatten()
        .filter_map(|p| p.body.as_deref())
        .filter_map(|name| state.body(name).map(|b| (name, &b.body)))
        .collect();
    weld_tie(&record.settings, &parts).ok().flatten().map(|tie| tie.resolve(&record.symbol_place.unwrap_or_default()))
}

/// A change that touches no weld, or one only of them, finds again only the joints it touches:
/// adding a parameter finds none; moving a part finds its weld's, equal to asking the kernel
/// directly, and undoing the move finds it once more. The joints are apart, each on a base of its
/// own: a part takes every part welded to it along (W85), and with one base both joints would move.
#[test]
fn weld_symbols_find_again_only_the_joints_a_change_touches() {
    let mut h = Harness::new();
    let mut ids = plated_base(&mut h, 1, 20.0, false);
    for (name, corner, size) in [("Base2", [90, -20, 0], [30, 40, 8]), ("P1", [100, -20, 8], [8, 40, 32])] {
        let [length, width, height] = size;
        let plate = json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new", "body_name": name});
        h.app.run("solid.box", plate).unwrap();
    }
    ids.push(weld_plate(&mut h, "Base2", "P1", 100.0));
    let first = places(&h);
    assert!(first.iter().all(|p| p.1.is_some()), "{first:?}");
    let calls = crate::model_weld_symbols::tie_calls();
    assert!(calls >= 2, "each weld was found once: {calls}");

    h.app.run("parameters.add", json!({"name": "k", "expression": "4", "unit": ""})).unwrap();
    assert_eq!(places(&h), first, "the same places");
    assert_eq!(crate::model_weld_symbols::tie_calls(), calls, "no weld found again");

    h.app.run("solid.move", json!({"bodies": ["P1"], "translate": [3, 0, 0]})).unwrap();
    let moved = places(&h);
    assert_eq!(crate::model_weld_symbols::tie_calls(), calls + 1, "only the moved part's weld");
    assert_eq!(moved[0], first[0]);
    assert_ne!(moved[1], first[1], "its symbol follows the part");
    assert_eq!(moved[1].1, place_direct(&h, ids[1]));

    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(places(&h), first, "back where it was");
    assert!(crate::model_weld_symbols::tie_calls() <= calls + 2, "the undone weld alone is found again");
}

/// A configuration row that turns a weld off leaves no symbol for it on the model, and turning it
/// back on brings the symbol back where it was (#24180 W36).
#[test]
fn a_weld_a_configuration_suppresses_shows_no_symbol() {
    let mut h = Harness::new();
    let ids = plated_base(&mut h, 2, 20.0, false);
    let first = places(&h);
    assert_eq!(first.iter().map(|p| p.0).collect::<Vec<_>>(), ids, "both symbols");
    h.app.run("config.configure", json!({"welds": [ids[0]]})).unwrap();
    h.app.run("config.row", json!({"name": "Without W1", "values": {"suppress_weld:W1": true}})).unwrap();

    // (a suppressed weld is listed with its place, but not drawn)
    let drawn = |h: &Harness| crate::model_weld_symbols::worked(&h.app).iter().filter(|w| !w.suppressed).map(|w| w.id).collect::<Vec<_>>();
    h.app.run("config.activate", json!({"row": "Without W1"})).unwrap();
    assert_eq!(drawn(&h), [ids[1]], "W1 is off: no symbol");
    h.app.run("config.activate", json!({"row": "Default"})).unwrap();
    assert_eq!((drawn(&h), places(&h)), (ids, first), "W1 is on again: its symbol is back");
}

/// A weld column in the configurations panel works like the other suppression columns: its heading
/// says what it does, its cells are check boxes, and × takes it out with its cells.
#[test]
fn a_weld_column_in_the_configurations_panel_has_boxes_and_can_be_removed() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    let ids = plated_base(&mut h, 2, 20.0, false);
    h.app.run("config.configure", json!({"welds": ids})).unwrap();
    h.app.run("config.row", json!({"name": "Bare"})).unwrap();
    h.app.start("config.table");
    h.frames(4);

    h.step(&json!({"click": {"handle": "config:cell:Bare:suppress_weld:W1"}})).unwrap();
    h.frames(2);
    let suppressed = |h: &Harness| h.app.session.doc.welds.iter().map(|w| w.suppressed).collect::<Vec<_>>();
    h.step(&json!({"click": {"handle": "config:activate:Bare"}})).unwrap();
    h.frames(4);
    assert_eq!(suppressed(&h), [true, false], "the box ticked for W1 alone");
    h.step(&json!({"click": {"handle": "config:activate:Default"}})).unwrap();
    h.frames(4);

    let heading = crate::scenario::rect_of("dialog:column:configuration_table:Suppress Weld: W1").unwrap();
    h.step(&json!({"move": [heading.center().x, heading.center().y]})).unwrap();
    h.frames(2);
    let remove = crate::scenario::rect_of("dialog:button:Suppress Weld: W1:×").unwrap();
    h.step(&json!({"click": [remove.center().x, remove.center().y]})).unwrap();
    h.frames(4);
    let configs = &h.app.session.doc.configs;
    assert_eq!(configs.columns, [solidcraft_engine::doc::config::Column::SuppressWeld(ids[1])]);
    assert!(configs.rows.iter().all(|row| row.cells.len() == 1), "its cells went with it");
}

/// W661: five welds whose symbol stands at the place clicked or is found from it: a fillet by its foot edge, a spot, a
/// stud, a butt weld by one wall of its 2 mm gap (6 thick: ISO 9692-1:2004 Table 1 has no such gap over 8), a surfacing weld. All parts moved 500 along x, farther than any is wide,
/// then turned a quarter about z through the origin, (x, y, z) to (-y, x, z): the arrows go along, and the symbols put 30
/// off their joints by hand. The surfacing weld covers its face, so its arrow stands anywhere on it.
#[test]
fn symbols_at_the_place_clicked_go_with_moved_and_turned_parts_w661() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let boxes = [
        ("Base", [80.0, 60.0, 8.0], [0.0, 0.0, 0.0]),
        ("Plate", [8.0, 40.0, 50.0], [36.0, 10.0, 8.0]),
        ("Lo", [60.0, 40.0, 1.5], [0.0, 100.0, 0.0]),
        ("Up", [60.0, 40.0, 1.5], [0.0, 100.0, 1.5]),
        ("Deck", [60.0, 40.0, 10.0], [0.0, 200.0, 0.0]),
        ("Left", [40.0, 60.0, 6.0], [0.0, 300.0, 4.0]),
        ("Right", [40.0, 60.0, 6.0], [42.0, 300.0, 4.0]),
        ("Pad", [40.0, 40.0, 8.0], [0.0, 400.0, 0.0]),
    ];
    for (name, [length, width, height], corner) in boxes {
        let block = json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new", "body_name": name});
        h.app.run("solid.box", block).unwrap();
    }
    let state = h.app.session.model.state();
    let on = |body: &str, at: [f64; 3]| json!({"body": body, "face": at, "index": state.body(body).unwrap().body.nearest_face(at.into()).unwrap().1});
    let edge = state.body("Plate").unwrap().body.nearest_edge([44.0, 30.0, 8.0].into(), 1e-6).unwrap().unwrap().0;
    let welds = [
        json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": [{"body": "Plate", "edge": [44, 30, 8], "index": edge}]}}),
        json!({"weld_type": "spot", "size": {"d": 5}, "picks": {"point": [on("Up", [20.0, 110.0, 3.0])]}}),
        json!({"weld_type": "stud", "size": {"d": 12}, "process": "783", "picks": {"point": [on("Deck", [20.0, 215.0, 10.0])]}}),
        json!({"weld_type": "butt", "groove": "square", "face": "flat", "size": {"h": 1}, "picks": {"groove": [on("Left", [40.0, 330.0, 7.0])]}}),
        json!({"weld_type": "surfacing", "size": {"t": 2}, "picks": {"area": [on("Pad", [20.0, 420.0, 8.0])]}}),
    ];
    let ids = welds.map(|weld| h.app.run("weld.create", weld).unwrap()["id"].as_u64().unwrap());
    for id in &ids[..2] {
        h.app.run("weld.symbol.place", json!({"id": id, "offset": [0, 30, 0]})).unwrap();
    }
    // 30 off the foot, halfway between the plate's side and the base's top
    let leg = 30.0 * std::f64::consts::FRAC_1_SQRT_2;
    let stand = |h: &Harness| ids.map(|id| places(h).into_iter().find(|p| p.0 == id).and_then(|p| p.1).expect("it has a place"));
    let near = |p: [f64; 3], q: [f64; 3]| p.iter().zip(q).all(|(a, b)| (a - b).abs() < 1e-6);
    let check = |h: &Harness, when: &str, to: &dyn Fn([f64; 3]) -> [f64; 3]| {
        let at = stand(h);
        for (k, was) in [[44.0, 30.0, 8.0], [20.0, 110.0, 3.0], [20.0, 215.0, 10.0], [41.0, 330.0, 10.0]].into_iter().enumerate() {
            assert!(near(at[k].arrow, to(was)), "weld {k} {when}: {:?}, not {:?}", at[k].arrow, to(was));
        }
        for (k, was) in [[44.0 + leg, 30.0, 8.0 + leg], [20.0, 110.0, 33.0]].into_iter().enumerate() {
            assert!(near(at[k].elbow.unwrap(), to(was)), "symbol {k} {when}: {:?}, not {:?}", at[k].elbow, to(was));
        }
        let (a, b, p) = (to([0.0, 400.0, 8.0]), to([40.0, 440.0, 8.0]), at[4].arrow);
        let over = |k: usize| (a[k].min(b[k])..=a[k].max(b[k])).contains(&p[k]);
        assert!(over(0) && over(1) && (p[2] - 8.0).abs() < 1e-6, "surfacing {when}: {p:?}");
    };
    check(&h, "as placed", &|p| p);
    let bodies = boxes.map(|(name, ..)| name);
    h.app.run("solid.move", json!({"bodies": bodies, "translate": [500, 0, 0]})).unwrap();
    check(&h, "moved", &|[x, y, z]| [x + 500.0, y, z]);
    h.app.run("solid.move", json!({"bodies": bodies, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]})).unwrap();
    check(&h, "turned", &|[x, y, z]| [-y, x + 500.0, z]);
    h.app.run("edit.undo", json!({})).unwrap();
    check(&h, "the turn undone", &|[x, y, z]| [x + 500.0, y, z]);
    h.app.run("edit.undo", json!({})).unwrap();
    check(&h, "the move undone", &|p| p);
}

/// W661: in an assembly the parts stand where their components have them, and so does the symbol: the stem's component
/// moved 500 along x, the arrow is still at the middle of its foot edge, 50 from its end.
#[test]
fn a_symbol_goes_with_a_moved_component_w661() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut stem = 0;
    for (name, size, corner) in [("Plate", [200, 60, 8], [-100, -30, -8]), ("Stem", [100, 8, 40], [-50, -4, 0])] {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        stem = h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        let block = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": name});
        h.app.run("solid.box", block).unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let edge = h.app.session.world_state().unwrap().body("Stem").unwrap().body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
    let weld = json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": [{"body": "Stem", "index": edge, "edge": [0, -4, 0]}]}});
    h.app.run("weld.create", weld).unwrap();
    let check = |h: &Harness, end: f64| {
        let left = h.app.session.world_state().unwrap().body("Stem").unwrap().body.exact_bounds().unwrap().min.x;
        assert!((left - end).abs() < 1e-6, "the stem's end is at {left}, not {end}");
        let arrow = places(h)[0].1.expect("it has a place").arrow;
        assert!((arrow[0] - left - 50.0).abs() < 1e-6 && (arrow[1] + 4.0).abs() < 1e-6 && arrow[2].abs() < 1e-6, "{arrow:?}");
    };
    check(&h, -50.0);
    h.app.run("occurrence.move", json!({"occurrence": stem, "translate": [500, 0, 0]})).unwrap();
    check(&h, 450.0);
}

/// The menus that add a column offer the design's welds, as the first column and beside others: by
/// name and number with the parts each is on. One pointed at lights up with its parts, one picked
/// gets a suppression column and is no longer offered (#44731).
#[test]
fn the_add_column_menu_offers_welds_and_lights_the_one_pointed_at() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    let ids = plated_base(&mut h, 2, 20.0, false);
    h.app.session.doc_mut().welds[1].label = Some("Foot".into());
    h.app.start("config.table");
    h.frames(4);
    let (first, second) = ("Suppress Weld: W1 (Base, P0)", "Suppress Weld: Foot (W2, Base, P1)");
    let open = |h: &mut Harness| {
        h.step(&json!({"click": {"handle": "dialog:menu:Add Column"}})).unwrap();
        h.frames(2);
        // the filter narrows the long list to the welds
        h.step(&json!({"text": "Suppress Weld"})).unwrap();
        h.frames(2);
    };

    open(&mut h);
    assert!(h.widget(second).is_some(), "a weld with a name of its own says its number too");
    let row = crate::scenario::rect_of(&format!("menu:{first}")).unwrap().center();
    h.step(&json!({"move": [row.x, row.y]})).unwrap();
    h.frames(3);
    let lit = h.app.viewport.hover_bodies.clone();
    let beads = h.app.session.weld_bead_names(&ids[..1]);
    assert!(!beads.is_empty() && beads.iter().all(|bead| lit.contains(bead)), "{lit:?}");
    assert!(lit.contains(&"Base".to_owned()) && lit.contains(&"P0".to_owned()) && !lit.contains(&"P1".to_owned()), "{lit:?}");
    h.step(&json!({"click": [row.x, row.y]})).unwrap();
    h.frames(4);
    let column = |id: u64| solidcraft_engine::doc::config::Column::SuppressWeld(id);
    assert_eq!(h.app.session.doc.configs.columns, [column(ids[0])], "the first column started the table");
    assert!(!h.app.viewport.hover_bodies.contains(&beads[0]), "the light went with the menu");

    open(&mut h);
    assert!(h.widget(first).is_none(), "W1 has its column");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(4);
    let doc = &h.app.session.doc;
    assert_eq!(doc.configs.columns, [column(ids[0]), column(ids[1])]);
    assert!(doc.welds.iter().all(|w| !w.suppressed), "adding a column changes no weld");
}

/// Moving a symbol by `weld.symbol.place` asks the kernel for nothing: the joint is where it was.
#[test]
fn moving_a_weld_symbol_finds_no_joint_again() {
    let mut h = Harness::new();
    let ids = plated_base(&mut h, 2, 20.0, false);
    let first = places(&h);
    let calls = crate::model_weld_symbols::tie_calls();
    h.app.run("weld.symbol.place", json!({"id": ids[0], "along": 0.25, "offset": [2, 30, -4]})).unwrap();
    let placed = places(&h);
    assert_ne!(placed[0], first[0], "the symbol moved");
    assert_eq!(placed[1], first[1]);
    assert_eq!(placed[0].1, place_direct(&h, ids[0]));
    assert_eq!(crate::model_weld_symbols::tie_calls(), calls, "no joint found again");
}

/// Two designs may hold a weld of the same id on other parts: what one found is never given to the
/// other.
#[test]
fn two_designs_with_the_same_weld_id_do_not_share_a_tie() {
    let (mut a, mut b) = (Harness::new(), Harness::new());
    assert_eq!(plated_base(&mut a, 2, 20.0, false), plated_base(&mut b, 2, 30.0, false), "the same ids");
    let (pa, pb) = (places(&a), places(&b));
    assert_ne!(pa, pb, "other parts, other places");
    for _ in 0..2 {
        assert_eq!(places(&a), pa);
        assert_eq!(places(&b), pb);
    }
    assert_eq!(pa[1].1, place_direct(&a, pa[1].0));
    assert_eq!(pb[1].1, place_direct(&b, pb[1].0));
}

/// A deleted weld's tie goes with it, and a design with no weld keeps none.
#[test]
fn a_deleted_welds_tie_is_forgotten() {
    let mut h = Harness::new();
    let ids = plated_base(&mut h, 2, 20.0, false);
    places(&h);
    assert_eq!(crate::model_weld_symbols::kept_ties(), ids);
    h.app.run("weld.delete", json!({"id": ids[0]})).unwrap();
    places(&h);
    assert_eq!(crate::model_weld_symbols::kept_ties(), [ids[1]]);
    h.app.run("weld.delete", json!({"id": ids[1]})).unwrap();
    places(&h);
    assert!(crate::model_weld_symbols::kept_ties().is_empty());
}

/// A weld left with no symbol to draw keeps no tie, so its parts are not held for nothing.
#[test]
fn a_weld_with_no_symbol_keeps_no_tie() {
    let mut h = Harness::new();
    let ids = plated_base(&mut h, 2, 20.0, false);
    places(&h);
    assert_eq!(crate::model_weld_symbols::kept_ties(), ids);
    // A fillet with no size has no symbol.
    let weld = h.app.session.doc_mut().welds.iter_mut().find(|w| w.id == ids[0]).unwrap();
    weld.symbol = None;
    weld.settings.size.clear();
    h.app.run("parameters.add", json!({"name": "k", "expression": "4", "unit": ""})).unwrap();
    assert_eq!(places(&h).len(), 1, "one weld still has a symbol");
    assert_eq!(crate::model_weld_symbols::kept_ties(), [ids[1]]);
}

/// B29-9: in AWS a fillet sized by throat and laid in counted lengths had no symbol in the view, and
/// nothing said so. It is drawn, a4 as its leg, 4 x √2 = 5.66, 5.7 to a tenth, and 10 long at 20 as
/// 10-20.
#[test]
fn an_aws_fillet_by_throat_in_lengths_is_drawn_in_the_view() {
    let mut h = Harness::new();
    let id = plated_base(&mut h, 1, 20.0, false)[0];
    let weld = &mut h.app.session.doc_mut().welds[0];
    weld.settings.symbol_standard = "aws_a2_4_2020".into();
    weld.settings.size_by_leg = false;
    weld.settings.size = [("a".to_owned(), 4.0)].into();
    weld.settings.spans = Some(solidcraft_engine::doc::weld::WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 20.0 });
    weld.symbol = weld.settings.symbol().ok();
    h.app.run("parameters.add", json!({"name": "k", "expression": "4", "unit": ""})).unwrap();
    h.frames(3);
    assert!(crate::model_weld_symbols::drawn_rect(id).is_some(), "the symbol is drawn");
    let caption = crate::model_weld_symbols::caption(&crate::model_weld_symbols::worked(&h.app)[0], |_| true);
    assert!(caption.contains("5.7") && caption.contains("10-20"), "{caption}");
}

/// Prints the time `worked` takes after a change that touches no weld, with the ties kept and with
/// them forgotten each time: `cargo test -p solidcraft-ui-egui --lib weld_symbols_bench -- --ignored
/// --nocapture`. Run it in a `profiling` build for times that mean something.
#[test]
#[ignore = "a measure, not a check"]
fn weld_symbols_bench() {
    const WELDS: usize = 100;
    const ROUNDS: usize = 5;
    println!("| Base | Ties | ms per pass | ms per weld |");
    println!("|---|---|---|---|");
    for holes in [false, true] {
        let mut h = Harness::new();
        plated_base(&mut h, WELDS, 20.0, holes);
        // Every weld found once, so that a kept pass measures only what a change costs.
        crate::model_weld_symbols::worked(&h.app);
        for kept in [true, false] {
            let mut spent = std::time::Duration::ZERO;
            for round in 0..ROUNDS {
                h.app.run("parameters.add", json!({"name": format!("k{}{round}", u8::from(kept)), "expression": "4", "unit": ""})).unwrap();
                if !kept {
                    crate::model_weld_symbols::forget_ties();
                }
                let began = std::time::Instant::now();
                let shown = crate::model_weld_symbols::worked(&h.app);
                spent += began.elapsed();
                assert_eq!(shown.iter().filter(|w| w.place().is_some()).count(), WELDS, "every weld is found");
            }
            let pass = spent.as_secs_f64() * 1e3 / ROUNDS as f64;
            println!(
                "| {} | {} | {pass:.3} | {:.4} |",
                if holes { "100 holes" } else { "plain" },
                if kept { "kept" } else { "forgotten" },
                pass / WELDS as f64
            );
        }
    }
}

/// RFC 0025: what is lost reads lost, never vanishes. A plane whose construction plane is deleted
/// keeps its annotations where they were, marked lost, and a hidden plane's lost annotation is
/// still marked in the Browser.
#[test]
fn a_lost_annotation_plane_keeps_its_annotations_in_place_and_hidden_ones_still_read_lost() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base": {"face": [40, 20, 30]}, "offset": 5, "name": "Above"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"plane": "Above"}, "name": "Top notes"})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 30]}, "at": [0, -10]})).unwrap();
    h.frames(3);
    let placed = crate::model_annotations::placed(&h.app);
    assert_eq!(placed.len(), 1);
    assert!(!placed[0].lost);
    h.app.run("timeline.delete", json!({"feature": "Above"})).unwrap();
    h.frames(3);
    let placed = crate::model_annotations::placed(&h.app);
    assert_eq!(placed.len(), 1, "the datum stays where it was last found");
    assert!(placed[0].lost, "its plane is lost");
    assert!(crate::scenario::handle_at("status:warning:Top notes").is_some(), "{:?}", crate::scenario::handles("status:"));
    assert!(crate::scenario::handle_at("status:warning:[A]").is_some(), "{:?}", crate::scenario::handles("status:"));
    click(&mut h, "eye:Top notes");
    h.frames(3);
    assert!(h.app.session.doc.annotations.planes[0].hidden);
    assert!(crate::model_annotations::placed(&h.app).is_empty(), "a hidden plane draws nothing");
    assert!(crate::scenario::handle_at("status:warning:[A]").is_some(), "hidden, it still reads lost: {:?}", crate::scenario::handles("status:"));
}

/// RFC 0025, §5.3: an annotation plane's dimensions draw on the model and fade as the plane turns
/// edge-on, gone within 10° of it; a drag on one's value moves its text on its plane, as in a
/// sketch, in one undo step.
#[test]
fn a_plane_dimension_fades_edge_on_and_its_text_drags_on_its_plane() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "top"}})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("sketch.dimension", json!({"sketch": plane, "entities": [{"edge": [40, 0, 30], "body": "Box"}], "text_at": [40, -10]})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    h.frames(3);
    let (_, id, at) = crate::dim_view::model_drawn().into_iter().find(|d| d.0 == plane).expect("drawn, seen square on");
    let text = |h: &Harness| h.app.session.doc.annotations.planes[0].sketch.constraints.iter().find(|c| c.id == id).and_then(|c| c.text);
    let (before, undo) = (text(&h), h.app.session.undo.len());
    h.step(&json!({"drag": [[at.x, at.y], [at.x + 60.0, at.y]], "steps": 6})).unwrap();
    h.frames(2);
    let after = text(&h);
    assert!(after.is_some() && after != before, "the text moved on the plane: {before:?} -> {after:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
    assert!(h.app.session.doc.annotations.planes[0].sketch.constraints.iter().all(|c| !c.kind.is_dimension() || c.driven), "still driven");
    // Seen edge-on, from the front, the top plane's dimensions are gone.
    h.call("ui.view", json!({"view": "front"}));
    h.settle();
    h.frames(3);
    assert!(crate::dim_view::model_drawn().iter().all(|d| d.0 != plane), "{:?}", crate::dim_view::model_drawn());
}

/// The arrow keys reach joints (#27402 follow-up): a joint's row is an item, so Down and Up pick
/// the joints in turn, Up from the first stops on the Joints folder without changing the pick,
/// and a key back onto the joint picked alone keeps it picked, where a second plain click would
/// unpick it. Left goes out to the folder and closes it; Enter on a joint edits it.
#[test]
fn the_arrow_keys_pick_joints_and_stop_on_their_folder() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    let key = |h: &mut Harness, key: &str| {
        h.step(&json!({"key": key})).unwrap();
        h.frames(2);
    };
    click(&mut h, "row:Hinge");
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    // A motion link picked as well is let go: the joint a key moves onto is the pick alone.
    h.app.tree.picked_links = vec![0];
    key(&mut h, "ArrowDown");
    assert_eq!(h.app.tree.picked_joints, [glue], "Down picks the next joint");
    assert!(h.app.tree.picked_links.is_empty(), "alone: the link is let go");
    key(&mut h, "ArrowUp");
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    key(&mut h, "ArrowUp");
    assert_eq!(h.app.tree.picked_joints, [hinge], "on the Joints folder the pick stays");
    key(&mut h, "ArrowDown");
    assert_eq!(h.app.tree.picked_joints, [hinge], "back onto the joint picked alone: still picked");
    key(&mut h, "ArrowLeft");
    assert_eq!(h.app.tree.picked_joints, [hinge], "out to the folder");
    key(&mut h, "ArrowLeft");
    assert!(crate::scenario::handle_at("row:Hinge").is_none(), "Left again closes the folder");
    key(&mut h, "ArrowRight");
    key(&mut h, "ArrowRight");
    assert_eq!(h.app.tree.picked_joints, [hinge], "Right opens it and goes in to Hinge");
    key(&mut h, "Enter");
    let editing = match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(f))) => f.editing,
        _ => None,
    };
    assert_eq!(editing, Some(hinge), "Enter edits the joint, as a double click does");
}

/// A joint picked in the browser is no part of the view's selection, yet Delete takes it: the
/// ring's Delete and a mouse gesture's are on whenever the Delete key has something to act on.
#[test]
fn the_rings_delete_is_on_for_a_joint_picked_in_the_browser() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    h.step(&json!({"click": {"handle": "row:Hinge"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    assert!(!h.app.session.has_selection());
    let ring = crate::context_menu::radial_items(&h.app).into_iter().find(|i| i.id == "ui.delete").unwrap();
    assert!(ring.enabled, "the ring's Delete");
    assert!(crate::mouse_gesture::item(&h.app, "delete").unwrap().enabled, "a gesture's Delete");
    crate::context_menu::run_item(&mut h.app, &ring, egui::pos2(300.0, 300.0));
    h.frames(3);
    assert!(h.app.session.doc.assembly.joints.iter().all(|j| j.id != hinge));
}

/// A note selected, then a joint picked in the browser: Delete takes the joint, and the note stays.
#[test]
fn delete_after_picking_a_joint_leaves_the_note_that_was_selected() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let note = ObjectId::from_json(&h.app.run("note.add", json!({"anchor": [0, 0, 10], "text": "Keep me"})).unwrap()["note"]).unwrap();
    h.frames(3);
    crate::model_notes::select(&mut h.app, Some(note));
    h.frames(2);
    h.step(&json!({"click": {"handle": "row:Hinge"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    h.step(&json!({"key": "Delete"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.notes.len(), 1, "the note stays");
    assert!(h.app.session.doc.assembly.joints.iter().all(|j| j.id != hinge), "the joint goes");
    // In a workspace with no model view, nothing has let the note go before the key.
    let glue = id(&h, "Glue");
    crate::model_notes::select(&mut h.app, Some(note));
    h.app.tree.picked_joints = vec![glue];
    crate::delete::delete_selection(&mut h.app);
    assert_eq!(h.app.session.doc.notes.len(), 1, "the note still stays");
    // A History folder picked earlier goes when a note is selected: Delete takes the note.
    h.app.tree.picked_timeline_groups = vec![solidcraft_engine::doc::ids::ObjectId::numbered(1)];
    crate::model_notes::select(&mut h.app, Some(note));
    assert!(h.app.tree.picked_timeline_groups.is_empty());
}

/// #41133: with two Model tiles side by side a weld's symbol is clicked and dragged, and its
/// arrowhead slides, in either tile, though the other tile drew its own symbols last.
#[test]
fn a_weld_symbol_is_picked_and_dragged_in_each_of_two_tiles() {
    let (mut h, id) = fillet_weld();
    assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
    h.frames(6);
    let tiles: Vec<u64> = h.app.docs.views.views().iter().map(|view| view.id).collect();
    let uncovered =
        |h: &Harness, at: egui::Pos2, tile: u64| assert!(!crate::shell::covered(&h.app, at), "no panel lies there in tile {tile}: {at:?}");
    for tile in tiles {
        h.app.tree.selected_weld = None;
        crate::documents::focus_view(&mut h.app, tile);
        h.frames(6);
        // A tile is half as wide as the window the camera was set for: further back, the symbol fits.
        h.app.cam.distance *= 2.0;
        h.frames(6);
        // The shown tile is drawn last, so the lists between frames are its own.
        let at = crate::model_weld_symbols::drawn_rect(id).expect("the symbol is drawn").center();
        uncovered(&h, at, tile);
        let shown = h.app.viewport.rect.expect("the tile is drawn");
        assert!(shown.shrink(40.0).contains(at), "the symbol lies inside tile {tile}: {at:?} in {shown:?}");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tree.selected_weld, Some(id), "tile {tile}: the click selects the weld at {at:?}");

        h.step(&json!({"drag": [[at.x, at.y], [at.x + 30.0, at.y - 30.0]], "steps": 6})).unwrap();
        h.frames(2);
        let place = h.app.session.doc.welds[0].symbol_place.expect("the symbol moved");
        assert!(place.offset.is_some() && place.along.is_none(), "tile {tile}: {place:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(4);

        let arrow = crate::model_weld_symbols::drawn_arrow(id).expect("its arrowhead is drawn");
        uncovered(&h, arrow, tile);
        h.step(&json!({"drag": [[arrow.x, arrow.y], [arrow.x + 40.0, arrow.y - 25.0]], "steps": 6})).unwrap();
        h.frames(2);
        let place = h.app.session.doc.welds[0].symbol_place.expect("the arrowhead slid");
        assert!(place.along.is_some() && place.offset.is_none(), "tile {tile}: {place:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(4);
    }
}
