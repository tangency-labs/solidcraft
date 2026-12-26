//! A body the view draws from its display plan is planned once, though its box is asked first
//! ([`super::plan_before_mesh`]): the reference mesh takes the plan the scene draws. Made the
//! other way round, a large assembly's new bodies were each planned twice on the window thread.

use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_engine::doc::display_quality::DisplayQuality;
use solidcraft_engine::doc::{ModelBody, ModelState};

/// A harness whose view draws bodies from their display plans (`tess`), or not.
fn harness(tess: bool) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.viewport.gpu =
        Some(crate::gpu::GpuTarget { format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm, depth: None, samples: 1, tess, oit: false, edges: false });
    h
}

/// A world of one new round body: a record of its own, nothing meshed or planned yet.
fn cold_world() -> Arc<ModelState> {
    let body = solidcraft_engine::kernel::cylinder(Vec3::ZERO, Vec3::Z, 20.0, 50.0).unwrap();
    let mut world = ModelState::default();
    world.bodies.push(ModelBody::new("Body1".into(), body, 1));
    Arc::new(world)
}

#[test]
fn a_body_whose_box_is_asked_first_is_planned_once() {
    let h = harness(true);
    assert_eq!(crate::prefs::drawn_quality(&h.app), DisplayQuality::Normal);
    let world = cold_world();
    let b = &world.bodies[0];
    assert!(!b.mesh_in_place_made());
    let boxes = super::body_bounds(&h.app, &world);
    assert!(b.mesh_in_place_made(), "the box is its mesh's");
    // The plan the scene draws next is the one the mesh took: the body is not planned again.
    let (plan, work) = solidcraft_engine::kernel::profile::capture(|| b.gpu_plan_at(DisplayQuality::Normal));
    assert!(plan.is_some());
    assert_eq!(work.tessellate_ms, 0.0, "the body was planned a second time for the scene");
    // The same mesh, to the bit, as a body planned for its mesh alone, and the same box.
    let alone = cold_world();
    let (a, b) = (alone.bodies[0].mesh(), b.mesh());
    assert_eq!(a.positions, b.positions);
    assert_eq!(a.normals, b.normals);
    assert_eq!(a.triangles, b.triangles);
    assert_eq!(a.tri_face, b.tri_face);
    assert_eq!(a.edges, b.edges);
    assert_eq!(boxes[0].1, alone.bodies[0].mesh_bounds());
}

/// A view that draws no plans (no GPU tessellation) makes none for a box.
#[test]
fn a_view_drawing_no_plans_makes_none_for_a_box() {
    let h = harness(false);
    let world = cold_world();
    let _ = super::body_bounds(&h.app, &world);
    let (_, work) = solidcraft_engine::kernel::profile::capture(|| world.bodies[0].display_plan_at(DisplayQuality::Normal));
    assert!(work.tessellate_ms > 0.0, "a plan was made though no view draws it");
}

/// Outside Normal display quality (for example, Fine), `body_bounds` must fall back to the cold
/// body's outline instead of forcing Normal tessellation on the window thread, and building the
/// model scene must plan the body only at the drawn quality — never at Normal and Fine both (#33128).
#[test]
fn outside_normal_quality_body_bounds_uses_outline_and_scene_plans_once() {
    let mut h = harness(true);
    let previous = solidcraft_engine::doc::display_quality::current();
    h.app.preferences.display_quality = "fine".into();
    crate::prefs::apply(&mut h.app, &h.ctx);
    solidcraft_engine::doc::display_quality::set_current(previous);
    assert_eq!(crate::prefs::drawn_quality(&h.app), DisplayQuality::Fine);

    h.app.viewport.rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
    h.app.session.execute("solid.cylinder", &serde_json::json!({"base": [0, 0, 0], "radius": 20, "height": 50})).unwrap();
    let world = crate::open_meshing::session_world(&h.app.session);
    let b = &world.bodies[0];
    assert!(!b.mesh_in_place_made() && !b.plan_mesh_in_place_made(DisplayQuality::Fine));

    let (boxes, bounds_work) = solidcraft_engine::kernel::profile::capture(|| super::body_bounds(&h.app, &world));
    assert_eq!(bounds_work.tessellate_ms, 0.0, "body_bounds must not tessellate a cold body outside Normal quality");
    assert!(!b.mesh_in_place_made(), "body_bounds must not trigger Normal mesh_in_place on a cold body");
    assert_eq!(boxes[0].1, b.outline_bounds(), "cold body outside Normal quality falls back to outline_bounds");

    let scene = super::build_scene(&h.app);
    assert!(!scene.planned.is_empty(), "the cylinder is drawn from its Fine display plan");
    assert!(!b.mesh_in_place_made(), "building the Fine scene must not plan or mesh at Normal quality");
    assert!(b.plan_mesh_in_place_made(DisplayQuality::Fine), "the Fine plan mesh was built once");

    let (plan, plan_work) = solidcraft_engine::kernel::profile::capture(|| b.gpu_plan_at(DisplayQuality::Fine));
    assert!(plan.is_some());
    assert_eq!(plan_work.tessellate_ms, 0.0, "the Fine plan was reused, not planned a second time");

    let (boxes_after, after_work) = solidcraft_engine::kernel::profile::capture(|| super::body_bounds(&h.app, &world));
    assert_eq!(after_work.tessellate_ms, 0.0, "upgrading body_bounds from the ready Fine mesh does not retessellate");
    assert!(!b.mesh_in_place_made(), "upgrading body_bounds from the Fine mesh still does not mesh at Normal");
    assert!(!boxes_after[0].1.is_empty());
}

/// Hidden cold bodies must not be tessellated synchronously by `body_bounds` (#33128).
#[test]
fn hidden_cold_body_is_not_meshed_by_body_bounds() {
    let mut h = harness(true);
    assert_eq!(crate::prefs::drawn_quality(&h.app), DisplayQuality::Normal);
    let world = cold_world();
    let b = &world.bodies[0];
    h.app.session.visibility.hidden_bodies.push(b.name.clone());
    assert!(!b.mesh_in_place_made());
    let (boxes, work) = solidcraft_engine::kernel::profile::capture(|| super::body_bounds(&h.app, &world));
    assert_eq!(work.tessellate_ms, 0.0, "hidden cold body must not be tessellated by body_bounds");
    assert!(!b.mesh_in_place_made());
    assert_eq!(boxes[0].1, b.outline_bounds());
}
