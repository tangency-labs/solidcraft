//! Joint glyphs in a crowded assembly (#6404): a rigid joint draws a small square without the
//! motion axis and ring, glyphs shrink with the parts they join when zoomed out, and glyphs
//! piled on one another are drawn faint, except a picked one. Hovering a glyph names the joint
//! and its type; clicking one picks the joint before the geometry under it, and right-clicking
//! opens the joint's menu.

use serde_json::json;

use crate::dialogs_assembly::{JointGlyph, joint_glyph_at, joint_glyph_plan, joint_glyph_tip};
use crate::scenario::Harness;

/// Components A (grounded), B and C, 20 × 20 × 10 boxes (diagonal 30); B joined to A by a
/// revolute "Hinge", C by a rigid "Glue".
fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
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

/// The glyph plan with the camera `distance` mm from its target.
fn plan_at(h: &mut Harness, distance: f64) -> Vec<JointGlyph> {
    h.app.cam.distance = distance;
    h.frames(2);
    let rect = h.app.viewport.rect.expect("the viewport was laid out");
    joint_glyph_plan(&h.app, &crate::viewport::projection(&h.app, rect))
}

fn glyph(plan: &[JointGlyph], id: u64) -> &JointGlyph {
    plan.iter().find(|g| g.id == id).unwrap_or_else(|| panic!("no glyph for joint {id}: {plan:?}"))
}

#[test]
fn a_rigid_joint_draws_a_square_and_a_moving_joint_its_axis() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    let plan = plan_at(&mut h, 120.0);
    assert!(!glyph(&plan, hinge).rigid, "a revolute joint keeps its axis and ring");
    assert!(glyph(&plan, glue).rigid, "a rigid joint has no motion to show");
    let order: Vec<u64> = plan.iter().map(|g| g.id).collect();
    assert_eq!(order, [hinge, glue], "moving joints are planned (and so drawn on top) before rigid ones");
}

#[test]
fn hovering_a_glyph_names_its_joint_and_type() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    let plan = plan_at(&mut h, 120.0);
    let (at_hinge, at_glue) = (glyph(&plan, hinge).centre, glyph(&plan, glue).centre);
    assert_eq!(joint_glyph_at(&plan, at_glue + egui::vec2(3.0, -2.0)), Some(glue));
    assert_eq!(joint_glyph_at(&plan, at_hinge), Some(hinge));
    assert_eq!(joint_glyph_at(&plan, at_glue + egui::vec2(20.0, 0.0)), None, "off the glyph: no tooltip");
    assert_eq!(joint_glyph_tip(&h.app, glue).as_deref(), Some("Glue (Rigid)"));
    assert_eq!(joint_glyph_tip(&h.app, hinge).as_deref(), Some("Hinge (Revolute)"));
    // A name that already says the type is not followed by it again.
    if let Some(j) = h.app.session.doc_mut().assembly.joints.iter_mut().find(|j| j.id == glue) {
        j.name = "Rigid 7".into();
    }
    assert_eq!(joint_glyph_tip(&h.app, glue).as_deref(), Some("Rigid 7"));
    // Piled up far out, the pointer names the glyph drawn on top, not the faded one under it.
    let far = plan_at(&mut h, 20_000.0);
    assert_eq!(joint_glyph_at(&far, glyph(&far, hinge).centre), Some(hinge), "{far:?}");
}

#[test]
fn zoomed_out_glyphs_shrink_with_the_parts_they_join() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    // Close in, the screen share is the smaller: 5 % of the view height, as before.
    let near = plan_at(&mut h, 40.0);
    let view = h.app.cam.half_height() * 2.0 * 0.05;
    assert!(view < 30.0 * 0.25, "the test's close view is close enough: {view}");
    assert!((glyph(&near, hinge).len - view).abs() < 1e-9, "{near:?}");
    // Far out, a quarter of the joined boxes' diagonal (30 mm) caps it, whatever the zoom.
    for distance in [2_000.0, 20_000.0] {
        let far = plan_at(&mut h, distance);
        assert!(h.app.cam.half_height() * 2.0 * 0.05 > 7.5);
        assert!((glyph(&far, hinge).len - 7.5).abs() < 1e-6, "at {distance} mm: {far:?}");
    }
}

#[test]
fn piled_up_glyphs_fade_but_a_picked_one_does_not() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    // Close in, the two glyphs sit apart and both draw in full.
    let near = plan_at(&mut h, 120.0);
    assert!(near.iter().all(|g| !g.faded), "{near:?}");
    // Far out, both land on a few screen points: the first is drawn, the one on it fades.
    let far = plan_at(&mut h, 20_000.0);
    assert!(glyph(&far, hinge).centre.distance(glyph(&far, glue).centre) < 3.5, "{far:?}");
    assert!(!glyph(&far, hinge).faded && glyph(&far, glue).faded, "{far:?}");
    // A picked joint comes first and never fades; the other one on it fades instead.
    h.app.tree.picked_joints.push(glue);
    let picked = plan_at(&mut h, 20_000.0);
    assert_eq!(picked[0].id, glue);
    assert!(!glyph(&picked, glue).faded && glyph(&picked, hinge).faded, "{picked:?}");
}

/// Pointer motion over a still view that lights up nothing new needs no frame, but reaching a
/// joint glyph does: its tooltip names the joint at the pointer. A frame with the pointer on a
/// glyph is not quiet either, so leaving the glyph hides the tooltip.
#[test]
fn moving_onto_a_glyph_needs_a_frame_for_its_tooltip() {
    let mut h = harness();
    let plan = plan_at(&mut h, 120.0);
    // A glyph on a face (the hinge's sits on a corner, which lights up alone).
    let (on_glyph, near) = plan
        .iter()
        .map(|g| (g.centre, crate::test_support::lit_alike_around(&h, g.centre, |p| joint_glyph_at(&plan, p).is_some())))
        .find(|(_, near)| near.len() >= 2)
        .expect("a glyph on something larger than it");
    h.frame_with(vec![egui::Event::PointerMoved(near[0])]);
    h.frames(2);
    assert!(h.app.viewport.quiet_motion.is_some(), "a still view, only hovered");
    assert!(crate::viewport::follow_pointer_without_frame(&mut h.app, &h.ctx, near[1]), "the same item, off every glyph");
    assert!(!crate::viewport::follow_pointer_without_frame(&mut h.app, &h.ctx, on_glyph), "onto the glyph");
    h.frame_with(vec![egui::Event::PointerMoved(on_glyph)]);
    h.frames(2);
    assert!(h.app.viewport.quiet_motion.is_none(), "the pointer on a glyph: its tooltip follows it");
}

/// A visible joint takes a click on its glyph before the face, edge or vertex the glyph lies on:
/// the joint is picked, not the geometry under it. A plain second click keeps it picked, and
/// Ctrl+click takes it out again.
#[test]
fn clicking_a_glyph_picks_its_joint_over_the_geometry_under_it() {
    let mut h = harness();
    let (hinge, glue) = (id(&h, "Hinge"), id(&h, "Glue"));
    // The hinge's glyph sits on a corner and the glue's on a face centre: either way the joint
    // is the pick, not the vertex or face under it.
    for joint in [("Hinge", hinge), ("Glue", glue)] {
        h.step(&json!({"click": {"handle": format!("joint-glyph:{}", joint.0)}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.tree.picked_joints, [joint.1]);
        assert!(h.app.session.selection.is_empty(), "the joint takes the click, not the geometry under it ({})", joint.0);
        // Past egui's double-click window, so the next click is a plain one.
        h.frames(30);
    }
    h.step(&json!({"click": {"handle": "joint-glyph:Glue"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.picked_joints, [glue], "a plain click on the only pick keeps it");
    h.frames(30);
    h.step(&json!({"click": {"handle": "joint-glyph:Glue"}, "ctrl": true})).unwrap();
    h.frames(2);
    assert!(h.app.tree.picked_joints.is_empty(), "Ctrl+click takes the joint out");
}

/// Ctrl+click can add a face beside the sole picked joint. A plain click on the joint then
/// replaces that geometry, as a plain click on any other pick does, and keeps the joint.
#[test]
fn a_plain_glyph_click_clears_geometry_added_after_the_joint() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    h.step(&json!({"click": {"handle": "joint-glyph:Hinge"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    h.frames(30);
    // A face of the first leaf, well away from the glyph.
    h.step(&json!({"click": {"world": [2.0, 2.0, 10.0]}, "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.picked_joints, [hinge], "the joint stays picked with the face added");
    assert!(!h.app.session.selection.is_empty(), "the Ctrl+click adds the face");
    h.frames(30);
    h.step(&json!({"click": {"handle": "joint-glyph:Hinge"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.picked_joints, [hinge], "the plain click keeps the joint picked");
    assert!(h.app.session.selection.is_empty(), "the plain click replaces the geometry added after it");
}

/// Hovering a glyph lights the joint and leaves the face, edge or vertex under it unlit, so the
/// click that follows has one obvious target.
#[test]
fn hovering_a_glyph_lights_the_joint_not_the_geometry_under_it() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let at = crate::scenario::handle_at("joint-glyph:Hinge").expect("the glyph is drawn and has a handle");
    h.step(&json!({"move": [at.x, at.y]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.viewport.hover_glyph, Some(hinge));
    assert!(h.app.viewport.hover.is_none(), "the glyph takes the hover, not the corner under it");
    let t = solidcraft_theme::Tokens::get();
    let (core, rim) = crate::dialogs_assembly::glyph_strokes(&h.app, hinge, false, false);
    assert_eq!((core.color, rim.map(|r| r.color)), (t.hover_edge, Some(t.hover_edge_halo)));
    h.step(&json!({"move": [5.0, 5.0]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.viewport.hover_glyph, None, "away from the glyph, it is no longer lit");
}

/// A right-click on a glyph picks the joint and opens the joint's own menu, not the viewport's.
#[test]
fn right_clicking_a_glyph_opens_the_joints_menu() {
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    h.step(&json!({"click": {"handle": "joint-glyph:Hinge"}, "button": "right"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.picked_joints, [hinge]);
    assert_eq!(h.app.menu.target, crate::context_menu::Target::Joint { id: hinge });
    assert!(h.app.viewport.context_menu.is_some());
}

/// #31636: the pick, the paint and the quiet-motion check ask for the glyph plan in one frame,
/// with the same view and joints. It is made once and handed out again: frames hovering a glyph
/// with nothing changing make no new plan, and a zoom or a pick, which change it, make one.
#[test]
fn a_still_hover_makes_the_glyph_plan_once() {
    let made = || crate::dialogs_assembly::GLYPH_PLANS_MADE.with(std::cell::Cell::get);
    let mut h = harness();
    let hinge = id(&h, "Hinge");
    let plan = plan_at(&mut h, 120.0);
    h.frame_with(vec![egui::Event::PointerMoved(glyph(&plan, hinge).centre)]);
    h.frames(2);
    let before = made();
    h.frames(10);
    assert_eq!(made(), before, "ten still hover frames plan the glyphs again");
    plan_at(&mut h, 200.0);
    assert!(made() > before, "a zoom changes the plan");
    let before = made();
    h.app.tree.picked_joints = vec![hinge];
    h.frames(1);
    assert!(made() > before, "a pick changes the plan");
    let rect = h.app.viewport.rect.expect("the viewport was laid out");
    assert!(glyph(&joint_glyph_plan(&h.app, &crate::viewport::projection(&h.app, rect)), hinge).picked);
}

/// #31636: the grid the plan fades piled-up glyphs with gives the answer of the rule as written
/// (each glyph against every one placed before it), for glyphs spread out, piled up, of mixed
/// reach, picked ones among them, and far off the screen.
#[test]
fn the_fade_grid_agrees_with_testing_every_pair() {
    use super::faded_marks;
    let fades = |c: egui::Pos2, rc: f32, centre: egui::Pos2, r: f32| c.distance(centre) < rc.max(r);
    // The rule as it is written: each glyph against every one placed before it.
    let faded_marks_pairwise = |marks: &[(egui::Pos2, f32, bool)]| {
        let mut placed: Vec<(egui::Pos2, f32)> = Vec::new();
        let mut faded = Vec::with_capacity(marks.len());
        for &(centre, r, picked) in marks {
            let fade = !picked && placed.iter().any(|(c, rc)| fades(*c, *rc, centre, r));
            if !fade {
                placed.push((centre, r));
            }
            faded.push(fade);
        }
        faded
    };
    let faded_marks = |marks: &[(egui::Pos2, f32, bool)]| faded_marks(marks, fades);
    // A fixed sequence, the same on every run.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) as f32) / ((1u64 << 31) as f32)
    };
    // (how many, the side of the square they fall in, smallest and largest reach, one in how many picked)
    let cases =
        [(400, 2000.0, 6.0, 6.0, 0), (400, 30.0, 6.0, 6.0, 0), (600, 800.0, 4.0, 40.0, 7), (300, 5.0e9, 10.0, 30.0, 0), (1, 10.0, 6.0, 6.0, 0)];
    for (count, side, low, high, picked_every) in cases {
        let marks: Vec<(egui::Pos2, f32, bool)> = (0..count)
            .map(|i| {
                let centre = egui::pos2(next() * side - side / 2.0, next() * side - side / 2.0);
                (centre, low + next() * (high - low), picked_every > 0 && i % picked_every == 0)
            })
            .collect();
        let (grid, pairs) = (faded_marks(&marks), faded_marks_pairwise(&marks));
        assert_eq!(grid, pairs, "{count} glyphs in {side}, reach {low} to {high}");
        if side == 30.0 {
            assert!(pairs.iter().filter(|faded| **faded).count() > count / 2, "piled up: most fade");
        }
    }
    assert!(faded_marks(&[]).is_empty());
    // A reach that is not a number takes the rule as written.
    let odd = [(egui::pos2(0.0, 0.0), f32::NAN, false), (egui::pos2(1.0, 0.0), 6.0, false)];
    assert_eq!(faded_marks(&odd), faded_marks_pairwise(&odd));
}

/// Multi-body assembly with visible joints whose bodies have not been meshed yet.
fn cold_assembly_app() -> crate::SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("component.create", &json!({"name": "Base", "grounded": true})).unwrap();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0]})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();

    s.execute("component.create", &json!({"name": "Rotor", "grounded": false})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [40, 10, 0], "radius": 10, "height": 25})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();

    s.execute("component.create", &json!({"name": "Cover", "grounded": false})).unwrap();
    s.execute("solid.box", &json!({"length": 15, "width": 15, "height": 8, "corner": [70, 0, 0]})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();

    s.execute("joint.as_built", &json!({"type": "revolute", "name": "Hinge", "a": "Base:1", "b": "Rotor:1"})).unwrap();
    s.execute("joint.as_built", &json!({"type": "rigid", "name": "CoverLock", "a": "Base:1", "b": "Cover:1"})).unwrap();

    let mut app = crate::SolveApp::new(s, crate::Services::default());
    app.home.open = false;
    app
}

fn test_proj(app: &crate::SolveApp) -> (egui::Rect, crate::viewport::Proj) {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let proj = crate::viewport::projection(app, rect);
    (rect, proj)
}

#[test]
fn joint_glyph_plan_skips_cold_bodies_while_open_meshing_is_active() {
    super::OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
    let mut app = cold_assembly_app();
    let world = app.session.world_state().unwrap();
    assert_eq!(world.bodies.len(), 3);
    assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()), "precondition: all bodies start cold");

    crate::open_meshing::without_threads(|| crate::open_meshing::start(&mut app, None));
    assert!(crate::open_meshing::active(&app), "open meshing must be active");
    assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()), "open_meshing::start must leave bodies cold");

    let (rect, proj) = test_proj(&app);
    let plan = joint_glyph_plan(&app, &proj);
    assert!(plan.is_empty(), "joint glyphs must be deferred while open meshing is active: {plan:?}");

    let ctx = crate::fonts::test_context();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        let painter = ui.painter().clone();
        crate::dialogs_assembly::joint_glyphs(&app, &painter, &proj, &crate::dialogs_assembly::world_frames(&app.session));
    });
    out.textures_delta.clear();

    let meshed = world.bodies.iter().filter(|b| b.mesh_in_place_made()).count();
    let bounded = world.bodies.iter().filter(|b| b.mesh_bounds_made()).count();
    assert_eq!(meshed, 0, "joint glyph drawing must mesh 0 cold bodies while open meshing is active");
    assert_eq!(bounded, 0, "joint glyph drawing must compute 0 mesh bounds while open meshing is active");

    // Also guard the framing window before `open_meshing::start` runs (`open_meshing_next`).
    app.open_meshing = None;
    app.open_meshing_next = true;
    assert!(joint_glyph_plan(&app, &proj).is_empty(), "joint glyphs must also wait while open_meshing_next is set");
    assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()), "still 0 bodies meshed");
}

#[test]
fn occurrence_sizes_uses_outline_bounds_for_cold_bodies_and_refreshes_once_meshed() {
    super::OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
    let mut app = cold_assembly_app();
    app.cam.distance = 20_000.0;
    let world = app.session.world_state().unwrap();
    assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()), "precondition: all bodies start cold");

    // Defense in depth: calling `occurrence_sizes` directly on cold bodies must not tessellate
    // and must not poison `OCCURRENCE_SIZES` with provisional outline bounds.
    let cold_sizes = super::occurrence_sizes(&app.session);
    assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made()), "occurrence_sizes must not mesh cold bodies");
    assert!(world.bodies.iter().all(|b| !b.mesh_bounds_made()), "occurrence_sizes must not compute mesh_bounds on cold bodies");
    assert_eq!(cold_sizes.len(), 3, "every occurrence gets a provisional outline diagonal: {cold_sizes:?}");
    assert!(cold_sizes.values().all(|d| d.is_finite() && *d > 0.0), "provisional sizes must be positive: {cold_sizes:?}");
    assert!(super::OCCURRENCE_SIZES.with(|o| o.borrow().is_none()), "provisional outline sizes must not populate exact OCCURRENCE_SIZES cache");
    assert_eq!(super::occurrence_sizes(&app.session), cold_sizes, "repeated provisional call keeps exact same outline sizes");
    assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()), "repeated provisional call stays cold");

    // Start open meshing, verify deferral, then finish background warming at the same revision.
    let rev_before = app.session.revision;
    crate::open_meshing::without_threads(|| crate::open_meshing::start(&mut app, None));
    assert!(crate::open_meshing::active(&app));
    let (_, proj_during) = test_proj(&app);
    assert!(joint_glyph_plan(&app, &proj_during).is_empty());
    assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()));

    let repeated = crate::open_meshing::repeated_parts(&world);
    let q = solidcraft_engine::doc::display_quality::DisplayQuality::Normal;
    for b in &world.bodies {
        crate::open_meshing::warm(b, false, false, &repeated, q);
    }
    let ctx = crate::fonts::test_context();
    crate::open_meshing::refresh(&mut app, 1e6);
    crate::open_meshing::tick(&mut app, &ctx);
    assert!(!crate::open_meshing::active(&app), "open meshing should now be complete");
    assert_eq!(app.session.revision, rev_before, "completing open meshing keeps the same session revision");

    app.cam.distance = 20_000.0;
    let cam = app.cam;
    let (_, proj) = test_proj(&app);
    let after_plan = joint_glyph_plan(&app, &proj);
    assert_eq!(after_plan.len(), 2, "both visible joints must appear once meshing completes: {after_plan:?}");

    // Cache is now populated for this revision with exact mesh-bounds diagonals.
    let cached = super::OCCURRENCE_SIZES
        .with(|o| o.borrow().as_ref().filter(|(k, _)| *k == app.session.revision).map(|(_, v)| v.clone()))
        .expect("OCCURRENCE_SIZES should be cached once every body is meshed");
    let model = app.session.model.state();
    let by_name = crate::preview::by_name(&world);
    let mut expected_boxes: std::collections::HashMap<u64, solidcraft_engine::geom::Aabb3> = std::collections::HashMap::new();
    for (name, _, path, _) in app.session.doc.body_frames(&model) {
        let b = by_name.get(name.as_str()).unwrap();
        let bb = b.mesh_bounds();
        let owners: Vec<u64> = if path.is_empty() { vec![0] } else { path.clone() };
        for o in owners {
            let e = expected_boxes.entry(o).or_default();
            *e = e.union(&bb);
        }
    }
    for (occ, bb) in expected_boxes {
        let got = cached.get(&occ).copied().expect("occurrence size present");
        assert!((got - bb.diagonal()).abs() < 1e-12, "occ {occ}: got {got}, expected {}", bb.diagonal());
    }

    // Compare against a fresh assembly meshed directly without ever running the cold path.
    super::OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
    let mut reference = cold_assembly_app();
    let ref_world = reference.session.world_state().unwrap();
    for b in &ref_world.bodies {
        let _ = b.mesh_bounds();
    }
    reference.cam = cam;
    let (_, ref_proj) = test_proj(&reference);
    let reference_plan = joint_glyph_plan(&reference, &ref_proj);
    assert_eq!(after_plan, reference_plan, "final joint glyph plan must match fresh meshed computation identically");
}

#[test]
fn occurrence_sizes_caches_provisional_sizes_for_cold_masked_body_and_refreshes_once_meshed() {
    super::OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
    let app = cold_assembly_app();
    let world = app.session.world_state().unwrap();
    assert_eq!(world.bodies.len(), 3);

    // Warm all bodies except body 0 (simulating a hidden/masked cold body while others are meshed).
    let repeated = crate::open_meshing::repeated_parts(&world);
    let q = solidcraft_engine::doc::display_quality::DisplayQuality::Normal;
    for b in world.bodies.iter().skip(1) {
        crate::open_meshing::warm(b, false, false, &repeated, q);
    }
    assert!(!world.bodies[0].mesh_in_place_made() && !world.bodies[0].mesh_bounds_made(), "masked body 0 starts cold");

    let rev_before = app.session.revision;
    let first = super::occurrence_sizes(&app.session);
    for _ in 0..15 {
        let again = super::occurrence_sizes(&app.session);
        assert_eq!(again, first);
    }
    assert!(!world.bodies[0].mesh_in_place_made() && !world.bodies[0].mesh_bounds_made(), "occurrence_sizes must leave masked body 0 cold");
    assert!(super::OCCURRENCE_SIZES.with(|o| o.borrow().is_none()), "exact OCCURRENCE_SIZES must stay empty while a body is cold");

    // Once the masked body finishes meshing at the same revision, exact sizes replace provisional ones.
    let _ = world.bodies[0].mesh_bounds();
    let refreshed = super::occurrence_sizes(&app.session);
    assert_eq!(app.session.revision, rev_before);
    assert!(super::OCCURRENCE_SIZES.with(|o| o.borrow().as_ref().is_some_and(|(k, _)| *k == rev_before)));
    assert_eq!(super::occurrence_sizes(&app.session), refreshed);
}

/// Synthetic benchmark measuring first-frame `joint_glyph_plan` and `occurrence_sizes` cost on a
/// cold multi-part assembly with visible joints while `open_meshing::active(app)` is true.
/// Run with:
/// `cargo test --release -p solidcraft-ui-egui --lib -- dialogs_assembly::joint_glyph_tests::bench_joint_glyph_plan_during_open_meshing --ignored --nocapture --exact`
#[test]
#[ignore = "manual open-meshing joint glyph benchmark"]
fn bench_joint_glyph_plan_during_open_meshing() {
    const PARTS: usize = 64;
    const SAMPLES: usize = 9;

    let mut template = solidcraft_engine_app::session();
    for i in 0..PARTS {
        let name = format!("Part{i:02}");
        template.execute("component.create", &json!({"name": name, "grounded": i == 0})).unwrap();
        let x = (i % 8) as f64 * 45.0;
        let y = (i / 8) as f64 * 45.0;
        let radius = 10.0 + (i % 5) as f64 * 0.5;
        template.execute("solid.cylinder", &json!({"base": [x, y, 0.0], "radius": radius, "height": 24.0})).unwrap();
        template.execute("component.activate", &json!({"component": "root"})).unwrap();
    }
    for i in 1..16 {
        let kind = if i % 2 == 0 { "rigid" } else { "revolute" };
        template
            .execute("joint.as_built", &json!({"type": kind, "name": format!("Joint{i:02}"), "a": "Part00:1", "b": format!("Part{i:02}:1")}))
            .unwrap();
    }
    let saved_model = template.model.saved(&template.doc).expect("save template model");
    let doc_template = (*template.doc).clone();

    let mut plan_us = Vec::with_capacity(SAMPLES);
    let mut plan_tess_ms = Vec::with_capacity(SAMPLES);
    let mut plan_meshed_total = 0usize;
    let mut occ_us = Vec::with_capacity(SAMPLES);
    let mut occ_tess_ms = Vec::with_capacity(SAMPLES);
    let mut occ_meshed_total = 0usize;
    let mut masked100_us = Vec::with_capacity(SAMPLES);
    let mut masked100_meshed_total = 0usize;

    for _ in 0..SAMPLES {
        super::OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
        let s = solidcraft_engine::Session::opened(doc_template.clone(), Some(&saved_model));
        let mut app = crate::SolveApp::new(s, crate::Services::default());
        app.home.open = false;
        let world = app.session.world_state().unwrap();
        assert_eq!(world.bodies.len(), PARTS);
        assert!(world.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()));
        crate::open_meshing::without_threads(|| crate::open_meshing::start(&mut app, None));
        let (_, proj) = test_proj(&app);

        let t0 = std::time::Instant::now();
        let (plan, work) = solidcraft_engine::kernel::profile::capture(|| std::hint::black_box(joint_glyph_plan(&app, &proj)));
        let dt_us = t0.elapsed().as_secs_f64() * 1e6;
        std::hint::black_box(plan);
        plan_us.push(dt_us);
        plan_tess_ms.push(work.tessellate_ms);
        plan_meshed_total += world.bodies.iter().filter(|b| b.mesh_in_place_made()).count();

        super::OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
        let s2 = solidcraft_engine::Session::opened(doc_template.clone(), Some(&saved_model));
        let world2 = s2.world_state().unwrap();
        assert!(world2.bodies.iter().all(|b| !b.mesh_in_place_made() && !b.mesh_bounds_made()));
        let t1 = std::time::Instant::now();
        let (sizes, work2) = solidcraft_engine::kernel::profile::capture(|| std::hint::black_box(super::occurrence_sizes(&s2)));
        let dt2_us = t1.elapsed().as_secs_f64() * 1e6;
        std::hint::black_box(sizes);
        occ_us.push(dt2_us);
        occ_tess_ms.push(work2.tessellate_ms);
        occ_meshed_total += world2.bodies.iter().filter(|b| b.mesh_in_place_made()).count();

        super::OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
        let s3 = solidcraft_engine::Session::opened(doc_template.clone(), Some(&saved_model));
        let world3 = s3.world_state().unwrap();
        let repeated3 = crate::open_meshing::repeated_parts(&world3);
        let q3 = solidcraft_engine::doc::display_quality::DisplayQuality::Normal;
        for b in world3.bodies.iter().skip(1) {
            crate::open_meshing::warm(b, false, false, &repeated3, q3);
        }
        assert!(!world3.bodies[0].mesh_in_place_made() && !world3.bodies[0].mesh_bounds_made());
        let t2 = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(super::occurrence_sizes(&s3));
        }
        masked100_us.push(t2.elapsed().as_secs_f64() * 1e6);
        masked100_meshed_total += usize::from(world3.bodies[0].mesh_in_place_made() || world3.bodies[0].mesh_bounds_made());
    }

    let stats = |v: &mut Vec<f64>| -> (f64, f64) {
        v.sort_by(f64::total_cmp);
        let med = v[v.len() / 2];
        let p95 = v[(v.len() * 95).div_ceil(100).saturating_sub(1).min(v.len() - 1)];
        (med, p95)
    };
    let (plan_med_us, plan_p95_us) = stats(&mut plan_us);
    let (plan_tess_med, plan_tess_p95) = stats(&mut plan_tess_ms);
    let (occ_med_us, occ_p95_us) = stats(&mut occ_us);
    let (occ_tess_med, occ_tess_p95) = stats(&mut occ_tess_ms);
    let (masked100_med_us, masked100_p95_us) = stats(&mut masked100_us);
    println!(
        "BENCH_OPENREST parts={PARTS} samples={SAMPLES} plan_med_us={plan_med_us:.1} plan_p95_us={plan_p95_us:.1} plan_tess_med_ms={plan_tess_med:.3} plan_tess_p95_ms={plan_tess_p95:.3} plan_meshed={plan_meshed_total} occ_med_us={occ_med_us:.1} occ_p95_us={occ_p95_us:.1} occ_tess_med_ms={occ_tess_med:.3} occ_tess_p95_ms={occ_tess_p95:.3} occ_meshed={occ_meshed_total} masked100_med_us={masked100_med_us:.1} masked100_p95_us={masked100_p95_us:.1} masked100_meshed={masked100_meshed_total}"
    );
}

/// Reopening Edit Joint on a slider picked on a block corner (whose face normal is +X) draws the
/// unchanged origin gizmo at the saved corner along X rather than recomputing the edge midpoint
/// and edge direction from the lossy `Sel::Edge` pick (#32129).
#[test]
fn edit_joint_gizmo_keeps_saved_corner_origin_and_axis() {
    let mut h = Harness::new();
    h.app.home.open = false;
    crate::test_support::grounded_boxes(&[("A", 0), ("B", 30)], |id, p| h.app.run(id, p).unwrap());
    let created = h
        .app
        .run(
            "joint.create",
            json!({
                "type": "slider",
                "name": "Slide",
                "a": {"occurrence": "A:1", "edge": [20, 0, 5], "corner": [20, 0, 10], "on": [20, 10, 5]},
                "b": {"occurrence": "B:1", "edge": [30, 0, 5], "corner": [30, 0, 10], "on": [30, 10, 5]}
            }),
        )
        .unwrap();
    let jid = created["joint"].as_u64().unwrap();
    h.frames(2);
    let mut d = crate::dialogs_assembly::edit_joint(&h.app, jid).expect("Edit Joint dialog");
    let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(ref f)) = d.kind else { panic!("expected Joint form") };
    // Side A was saved as a corner on the +X face; `side_pick` yields an edge whose own snap sits
    // at the edge midpoint (z = 5) pointing along Z instead of the saved corner (z = 10) along X.
    let saved_a = super::saved_joint_side_snap(&h.app, f, 0, &d.inputs[0]).expect("unchanged side A keeps saved snap");
    assert!((saved_a.at.x - 20.0).abs() < 1e-6 && saved_a.at.y.abs() < 1e-6 && (saved_a.at.z - 10.0).abs() < 1e-6, "at={:?}", saved_a.at);
    assert!(saved_a.z.x.abs() > 0.999 && saved_a.z.z.abs() < 1e-6, "z={:?}", saved_a.z);
    assert_eq!(saved_a.kind, crate::dialogs_assembly::SnapKind::Vertex);
    let lossy = super::snap_in(&h.app, &d.inputs[0], &d.inputs[0].items[0]).expect("lossy edge snap");
    assert!(lossy.at.z < 6.0 && lossy.z.z.abs() > 0.999, "confirm side_pick alone loses corner and normal: {lossy:?}");
    let saved_b = super::saved_joint_side_snap(&h.app, f, 1, &d.inputs[1]).expect("unchanged side B keeps saved snap");
    assert!((saved_b.at.x - 20.0).abs() < 1e-6 && saved_b.at.y.abs() < 1e-6 && (saved_b.at.z - 10.0).abs() < 1e-6, "b.at={:?}", saved_b.at);
    assert!(saved_b.z.x.abs() > 0.999 && saved_b.z.z.abs() < 1e-6, "b.z={:?}", saved_b.z);
    assert_eq!(saved_b.kind, crate::dialogs_assembly::SnapKind::Vertex);
    // A same-selection re-pick that carries `from_face` still matches `apply_commands` and keeps
    // the saved origin gizmo.
    let same = d.inputs[0].items[0].clone();
    d.inputs[0].from_face.push((same, solidcraft_engine::snap::SnapKind::End, solidcraft_engine::snap::SnapSource::default()));
    let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(ref f)) = d.kind else { panic!("expected Joint form") };
    let re_picked = super::saved_joint_side_snap(&h.app, f, 0, &d.inputs[0]).expect("same pick with from_face keeps saved snap");
    assert!((re_picked.at.x - 20.0).abs() < 1e-6 && (re_picked.at.z - 10.0).abs() < 1e-6, "re_picked.at={:?}", re_picked.at);
    // An uncaptured occurrence move is reflected via `placed_document()` when no preview is active.
    let occ_a = h.app.session.doc.assembly.joints.iter().find(|j| j.id == jid).unwrap().a.occurrence;
    let mut moved = solidcraft_engine::doc::IDENTITY;
    moved[3][0] = 10.0;
    h.app.session.pending_moves.insert(occ_a, moved);
    let shifted_a = super::saved_joint_side_snap(&h.app, f, 0, &d.inputs[0]).expect("pending move updates saved snap");
    assert!(
        (shifted_a.at.x - 30.0).abs() < 1e-6 && shifted_a.at.y.abs() < 1e-6 && (shifted_a.at.z - 10.0).abs() < 1e-6,
        "shifted_a.at={:?}",
        shifted_a.at
    );
    h.app.session.pending_moves.clear();
    // Changing the input drops back to `snap_in` instead of keeping the saved origin.
    d.inputs[0].items.clear();
    let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(ref f)) = d.kind else { panic!("expected Joint form") };
    assert!(super::saved_joint_side_snap(&h.app, f, 0, &d.inputs[0]).is_none());
}
