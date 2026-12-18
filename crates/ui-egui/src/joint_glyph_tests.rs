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
