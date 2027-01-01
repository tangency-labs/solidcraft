//! A component dragged with its Move triad, drawn as a layer of its own.
//!
//! Each step of the drag places the component anew, and drawing it moved every mesh of the
//! component, built the model scene again and uploaded it: much of each frame on a large
//! assembly. Instead the dragged bodies are drawn from the scene built where the drag found them,
//! moved on the GPU by the drag's motion, and the rest of the model stays as it was, so a step
//! meshes, builds and uploads no geometry. The model scene is whole again as soon as anything
//! else changes: the move captured, the design edited, a section, an analysis or isocurves shown.
//!
//! A part dragged in Assemble mode is drawn the same way (#35177): its drag places the component
//! in the design at every step (one undo step for the whole drag), so the design is that step's
//! while the bodies are the ones the drag began with, moved by one rigid motion. On a 426-part
//! imported assembly the whole scene built at each step held the drag to about 6 frames a second.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use solidcraft_engine::doc::{Document, Mat, ModelState};
use solidcraft_engine::geom::Aabb3;

use super::ground::{MeshTrees, MovedBody};
use super::{GpuScene, SolveApp};
use crate::gpu::MovingLayer;

/// The most a dragged body's move may differ from the others' (per matrix entry, millimetres
/// and rotation alike) to be drawn with them.
const SAME_MOVE: f64 = 1e-7;

/// The world a model scene was built from, with its design and everything else it showed but its
/// display refinement ([`super::base_scene_key`]: a layer keeps the refinement it began with).
#[derive(Clone)]
pub(crate) struct SceneWorld {
    pub(super) world: Arc<ModelState>,
    pub(super) doc: Arc<Document>,
    base: u64,
}

/// A drag drawn as a layer: the model scene without the dragged bodies, and the dragged bodies'
/// own scene drawn moved by `delta`, both built from `from`.
pub(crate) struct DragLayer {
    from: SceneWorld,
    /// The world shown now, drawn by this layer.
    shown: Arc<ModelState>,
    /// The boxes of `from`'s bodies.
    boxes: Arc<Vec<(String, Aabb3)>>,
    /// For each body of `from`: dragged.
    moving: Vec<bool>,
    /// The layer's scenes: the same while the same bodies are dragged from the same world.
    key: u64,
    /// The drag's motion from `from` to the world shown now.
    delta: Mat,
    /// What gives the dragged bodies' boxes where they are moved to, by their place in `from`.
    bodies: Vec<Option<MovedBody>>,
    trees: MeshTrees,
    /// The model scene without the dragged bodies (built once).
    statics: Option<GpuScene>,
}

/// A whole model scene was built from the world shown now: a drag starting next draws from it.
pub(super) fn whole_scene_built(app: &mut SolveApp) {
    let world = crate::open_meshing::shown_world(app);
    let base = layer_base(app, &world);
    app.viewport.scene_world = Some(SceneWorld { world, doc: app.session.doc.clone(), base });
}

/// The view a layer is drawn in: [`super::base_scene_key`] and the colouring of the Components
/// and Surface Types views, which the whole scene's key holds beside it and which Assemble mode
/// lets a command switch while a part is dragged (#35185 review). Without it a layer built
/// before the switch went on drawing the old colours until the part was let go.
fn layer_base(app: &SolveApp, world: &Arc<ModelState>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    super::base_scene_key(app, world).hash(&mut h);
    app.session.colored_components.hash(&mut h);
    app.session.surface_types.hash(&mut h);
    h.finish()
}

/// Follow a component's drag: whether this frame draws it as a layer.
pub(super) fn follow(app: &mut SolveApp) -> bool {
    let layer = app.viewport.drag.take();
    if drawable(app) {
        app.viewport.drag = next_layer(app, layer);
    }
    app.viewport.drag.is_some()
}

/// Whether the pointer picks nothing this frame: the triad drags a component drawn as a layer
/// (`layered`) or a Move dialog's bodies drawn as a preview layer (`dialogs_move::drawn_as_layer`)
/// and "Highlight what is under the pointer while Move's arrows drag a component" is off. Picking
/// the dragged bodies would mesh or raycast them where they stand at every step, rebuild the
/// highlight whenever what is under the pointer changes, and have the Browser look up its row
/// again.
pub(super) fn holds_pointer(app: &SolveApp, layered: bool, manipulator_dragging: bool) -> bool {
    let move_layer = crate::dialogs_move::drawn_as_layer(app) && (manipulator_dragging || crate::dialogs_move::dragging(app));
    // (a part dragged in Assemble mode keeps picking under the pointer, as on main: holding the
    // pointer there would change a default, #35185 review)
    ((layered && manipulator_dragging) || move_layer) && !app.preferences.move_drag_highlights
}

fn transform(delta: &Mat) -> [[f32; 4]; 4] {
    std::array::from_fn(|c| std::array::from_fn(|r| delta[c][r] as f32))
}

/// A drag can be drawn as a layer: the model is drawn on the GPU, components are moved without
/// being captured, and no section, analysis or isocurve is shown (their outlines, colours and
/// curves follow the bodies' places).
fn drawable(app: &SolveApp) -> bool {
    app.viewport.gpu.is_some() && (!app.session.pending_moves.is_empty() || crate::occurrence_drag::owns_design(app)) && plain(app)
}

/// No section, analysis, isocurve or control net is shown (their outlines, colours and curves
/// follow the bodies' places, which a layer moves on the GPU alone).
fn plain(app: &SolveApp) -> bool {
    app.session.analysis.is_none()
        && app.session.continuity.is_empty()
        && app.session.isocurves.is_empty()
        && app.session.control_nets.is_empty()
        && super::section_planes(app).is_empty()
}

/// Whether a preview may have the renderer's one moving layer for the bodies it moves: the
/// model is drawn on the GPU, no component's drag has the layer or can take it (none is moved
/// without being captured), and the view is one a layer is drawn in ([`plain`]).
pub(super) fn free_for_preview(app: &SolveApp) -> bool {
    app.viewport.gpu.is_some() && app.viewport.drag.is_none() && app.session.pending_moves.is_empty() && plain(app)
}

/// The layer drawing the world shown now: the one under way when its bodies are still dragged
/// (back where they began too), else one from the last whole scene's world; none when the world
/// is not that world with one rigid motion of some of its bodies, or nothing is dragged yet. The
/// world's body boxes are those of the layer's world, the dragged ones moved, so no step works out
/// a box from a mesh.
fn next_layer(app: &SolveApp, layer: Option<DragLayer>) -> Option<DragLayer> {
    let now = crate::open_meshing::shown_world(app);
    let base = layer_base(app, &now);
    // (an Assemble-mode drag places the component in the design at each step: the design is the
    // drag's own step, and `moved_bodies` still checks the bodies are the layer's, moved rigidly)
    let dragged = crate::occurrence_drag::owns_design(app);
    let valid = |w: &SceneWorld| w.base == base && (dragged || Arc::ptr_eq(&w.doc, &app.session.doc)) && !Arc::ptr_eq(&w.world, &now);
    // The same step of the drag (a frame without a move) draws as it did.
    let layer = match layer {
        Some(l) if Arc::ptr_eq(&l.shown, &now) && valid(&l.from) => return Some(l),
        other => other,
    };
    let (from, before) = match layer {
        Some(l) if valid(&l.from) => (l.from.clone(), Some(l)),
        _ => (app.viewport.scene_world.clone().filter(valid)?, None),
    };
    let moved = moved_bodies(&from.world, &now)?;
    let moved = match &before {
        Some(l) => still_dragged(moved, &l.moving),
        None if !moved.moving.contains(&true) => return None,
        None => moved,
    };
    let boxes = match &before {
        Some(l) => l.boxes.clone(),
        None => super::body_bounds(app, &from.world),
    };
    let key = layer_key(app, &from, &moved.moving);
    let (statics, mut bodies, mut trees) = match before {
        Some(l) if l.moving == moved.moving => (l.statics.filter(|_| l.key == key), l.bodies, l.trees),
        _ => (None, Vec::new(), MeshTrees::default()),
    };
    if bodies.is_empty() {
        let found = from.world.bodies.iter().zip(boxes.iter()).zip(&moved.moving);
        bodies = found.map(|((b, (_, bb)), moving)| moving.then(|| MovedBody::new(app, b, *bb, &mut trees))).collect();
    }
    bodies.iter_mut().flatten().for_each(|b| b.measure(app, &mut trees));
    if let Some(now_boxes) = moved_boxes(&boxes, &moved, &mut bodies) {
        let cold = |i: &usize| bodies.get(*i).and_then(Option::as_ref).is_some_and(MovedBody::cold);
        let cold = moved.from.iter().enumerate().filter_map(|(k, i)| cold(i).then_some(k)).collect();
        super::known_body_bounds(app, &now, Arc::new(now_boxes), cold);
    }
    Some(DragLayer { from, shown: now, boxes, moving: moved.moving, key, delta: moved.delta, bodies, trees, statics })
}

/// The world shown now as the layer's world with some of its bodies moved.
struct Moved {
    /// For each body of the layer's world: moved.
    moving: Vec<bool>,
    /// For each body of the world shown now: its place in the layer's world.
    from: Vec<usize>,
    /// The moved bodies' common motion.
    delta: Mat,
}

/// Which bodies of `from` are moved in `now`, and their common motion (none moved: no motion);
/// none when a body is another or changed, or when the moved ones move differently. Bodies are
/// found by name: an opened design shows its bodies in the order they were meshed until it
/// changes, the session's world in the model's.
fn moved_bodies(from: &ModelState, now: &ModelState) -> Option<Moved> {
    if from.bodies.len() != now.bodies.len() {
        return None;
    }
    let order: Vec<usize> = if from.bodies.iter().zip(&now.bodies).all(|(a, b)| a.name == b.name) {
        (0..now.bodies.len()).collect()
    } else {
        let by_name: std::collections::HashMap<&str, usize> = from.bodies.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
        now.bodies.iter().map(|b| by_name.get(b.name.as_str()).copied()).collect::<Option<_>>()?
    };
    let mut delta: Option<Mat> = None;
    let mut moving = vec![false; from.bodies.len()];
    let mut seen = vec![false; from.bodies.len()];
    for (body, &i) in now.bodies.iter().zip(&order) {
        // Each body of `from` once (names told apart).
        if std::mem::replace(seen.get_mut(i)?, true) {
            return None;
        }
        let d = body.display_moved_from(from.bodies.get(i)?)?;
        if d == solidcraft_engine::doc::IDENTITY {
            continue;
        }
        match &delta {
            None => delta = Some(d),
            Some(common) if same_move(common, &d) => {}
            Some(_) => return None,
        }
        *moving.get_mut(i)? = true;
    }
    Some(Moved { moving, from: order, delta: delta.unwrap_or(solidcraft_engine::doc::IDENTITY) })
}

/// `moved`, with a layer's `dragged` bodies when none is moved: back where the layer's world has
/// them (the triad snapped back, or the drag came back to where it began), they are still its
/// bodies, drawn unmoved. A layer of nothing dragged would hand them all back to the model scene,
/// and the next step would take them again.
fn still_dragged(moved: Moved, dragged: &[bool]) -> Moved {
    if moved.moving.contains(&true) {
        return moved;
    }
    Moved { moving: dragged.to_vec(), ..moved }
}

/// The boxes of the world shown now from `boxes`, those of the layer's world, and its moved
/// `bodies`.
fn moved_boxes(boxes: &[(String, Aabb3)], moved: &Moved, bodies: &mut [Option<MovedBody>]) -> Option<Vec<(String, Aabb3)>> {
    moved
        .from
        .iter()
        .map(|&i| {
            let (name, bb) = boxes.get(i)?;
            Some((name.clone(), bodies.get_mut(i).and_then(Option::as_mut).map_or(*bb, |b| b.moved(&moved.delta))))
        })
        .collect()
}

fn same_move(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= SAME_MOVE)
}

fn layer_key(app: &SolveApp, from: &SceneWorld, moving: &[bool]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    from.base.hash(&mut h);
    super::lod_generation(app).hash(&mut h);
    (Arc::as_ptr(&from.world) as usize).hash(&mut h);
    moving.hash(&mut h);
    h.finish()
}

/// What a drag drawn as a layer is drawn from: the world and boxes its scenes are built from, and the
/// places in it of the bodies it draws moved.
pub(super) struct DrawnFrom {
    pub world: Arc<ModelState>,
    pub boxes: Arc<Vec<(String, Aabb3)>>,
    pub moved: std::collections::HashSet<usize>,
}

/// [`DrawnFrom`] of the drag under way, when a layer draws it.
pub(super) fn drawn_from(app: &SolveApp) -> Option<DrawnFrom> {
    let layer = app.viewport.drag.as_ref()?;
    let moved = layer.moving.iter().enumerate().filter_map(|(i, m)| m.then_some(i)).collect();
    Some(DrawnFrom { world: layer.from.world.clone(), boxes: layer.boxes.clone(), moved })
}

/// A body is drawn at another step than the layer was built with: its scenes are built again.
pub(super) fn refinement_changed(app: &mut SolveApp) {
    let Some(mut layer) = app.viewport.drag.take() else { return };
    layer.key = layer_key(app, &layer.from, &layer.moving);
    layer.statics = None;
    app.viewport.drag = Some(layer);
}

/// This frame's model scene and moving layer, for a drag drawn as a layer: its scenes are built
/// once, and afterwards only the ground the model's ambient occlusion darkens follows them. The
/// ground shadow is the sketch scene's, which follows the world shown now.
pub(super) fn scenes(app: &mut SolveApp) -> Option<MovingLayer> {
    let mut layer = app.viewport.drag.take()?;
    let t0 = crate::now_ms();
    if layer.statics.is_none() {
        layer.statics = Some(build(app, &layer));
        app.viewport.build_ms = crate::now_ms() - t0;
    }
    let ground = app.ui.visual_style != 2;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    layer.key.hash(&mut h);
    if ground {
        layer.delta.iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
    }
    let key = h.finish();
    if key != app.viewport.key
        && let Some(statics) = &layer.statics
    {
        let mut sc = statics.clone();
        if ground {
            sc.ground_ao = super::ground_ao(app, super::ground_bounds(app, &layer.shown));
            super::ground::scene_built(app);
        }
        if let Ok(mut slot) = app.viewport.slot.lock() {
            *slot = Some(sc);
        }
        app.viewport.key = key;
    }
    let moving = MovingLayer { key: app.viewport.moving_key, slot: app.viewport.moving_slot.clone(), transform: transform(&layer.delta) };
    app.viewport.drag = Some(layer);
    Some(moving)
}

/// The bodies a drag drawn as a layer moves, by name.
pub(super) fn dragged_names(app: &SolveApp) -> std::collections::HashSet<&str> {
    app.viewport
        .drag
        .iter()
        .flat_map(|layer| layer.from.world.bodies.iter().zip(&layer.moving).filter(|(_, moved)| **moved).map(|(b, _)| b.name.as_str()))
        .collect()
}

/// The layer's model scene without the dragged bodies (no ground), and the dragged
/// bodies' scene put in the moving slot; both from the blocks the last scene built where they
/// come back the same.
fn build(app: &mut SolveApp, layer: &DragLayer) -> GpuScene {
    let world = &layer.from.world;
    let moved = |i: usize| layer.moving.get(i).copied().unwrap_or(false);
    let mut kept = app.viewport.blocks.lock().map(|mut b| std::mem::take(&mut *b)).unwrap_or_default();
    let (mut statics, mut made, _) = super::body_scene(app, world, |i| !moved(i), false, &mut kept);
    let (moving, made_moving, _) = super::body_scene(app, world, moved, false, &mut kept);
    made.extend(made_moving);
    super::keep_body_tris(app, &made);
    if let Ok(mut b) = app.viewport.blocks.lock() {
        *b = made;
    }
    if let Ok(mut slot) = app.viewport.moving_slot.lock() {
        *slot = Some(moving);
    }
    app.viewport.moving_key = layer.key;
    // The assembly around a part edited in place stays where it is.
    crate::edit_in_place::draw_context(app, &mut statics);
    statics
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A session with a body that stays and a placed copy of a part, moved off the part.
    fn two_parts() -> (solidcraft_engine::Session, u64) {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "body_name": "Stays"})).unwrap();
        let first = s.execute("component.create", &json!({"name": "Part"})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4, "body_name": "Block", "operation": "new"})).unwrap();
        let dragged = s.execute("occurrence.copy", &json!({"occurrence": first})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence": dragged, "translate": [20, 0, 0]})).unwrap();
        (s, dragged)
    }

    fn with_gpu(app: &mut SolveApp) {
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
    }

    /// Whole bodies light by drawing the model's own triangles again, but a drag drawn as a layer
    /// moves its bodies' triangles on the GPU from where the drag found them: a selected dragged
    /// body lights its triangles where it stands, and a body that stays reuses the model's.
    #[test]
    fn a_selected_body_dragged_as_a_layer_lights_where_it_stands() {
        let (mut s, dragged) = two_parts();
        // Nothing faded (faded bodies are built apart): the design itself active.
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        let mut app = SolveApp::new(s, crate::Services::default());
        app.set_origin_shown(false);
        with_gpu(&mut app);
        let _ = super::super::build_scene(&app);
        whole_scene_built(&mut app);
        let before = app.session.world_state().unwrap();
        let base = app.session.doc.occurrences.iter().find(|o| o.id == dragged).map(|o| o.transform).unwrap();
        app.run("occurrence.move", json!({"occurrence": dragged, "base_transform": base, "translate": [4, 0, 0], "capture": false})).unwrap();
        assert!(follow(&mut app));
        let world = app.session.world_state().unwrap();
        let moving = world.bodies.iter().find(|b| before.body(&b.name).is_some_and(|w| w.mesh_bounds().min.x != b.mesh_bounds().min.x)).unwrap();
        let moving = moving.name.clone();
        let select = |app: &mut SolveApp, names: &[&str]| {
            app.session.selection = names.iter().map(|n| solidcraft_engine::Sel::Body { name: (*n).to_string() }).collect();
            super::super::build_highlight(app)
        };
        let stays = select(&mut app, &["Stays"]);
        assert_eq!(stays.selected_blocks.len(), 1, "a body that stays reuses the model's triangles");
        assert!(stays.merged().tris.is_empty());
        let lit = select(&mut app, &[moving.as_str()]);
        assert!(lit.selected_blocks.is_empty() && lit.selected_planned.is_empty() && lit.selected_instanced.is_empty());
        let tris = lit.merged().tris;
        assert!(!tris.is_empty(), "the dragged body lights its own triangles");
        let xs: Vec<f32> = tris
            .as_chunks::<{ crate::gpu::TRI_SIZE }>()
            .0
            .iter()
            .filter_map(|v| v.get(..4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])))
            .collect();
        assert!(xs.iter().all(|x| *x > 23.9), "lit where the drag put it: {xs:?}");
    }

    /// A dragged body drawn from a plan that is fine in one box alone leaves that box as it moves: the
    /// layer draws it at the chosen level (#42225 review), built again once, and the steps after build
    /// nothing. A drag that found every body at the chosen level builds its layer once, as before.
    #[test]
    fn a_dragged_body_is_not_drawn_from_a_plan_of_one_part() {
        let q = solidcraft_engine::doc::display_quality::DisplayQuality::Fine;
        for part_only in [true, false] {
            let (s, dragged) = two_parts();
            let mut app = SolveApp::new(s, crate::Services::default());
            app.preferences.display_quality = "fine".into();
            with_gpu(&mut app);
            let _ = super::super::build_scene(&app);
            whole_scene_built(&mut app);
            let before = app.session.world_state().unwrap();
            let base = app.session.doc.occurrences.iter().find(|o| o.id == dragged).map(|o| o.transform).unwrap();
            let (mut keys, mut built) = (Vec::new(), Vec::new());
            for step in 1..4 {
                let by = json!({"occurrence": dragged, "base_transform": base, "translate": [f64::from(step), 0, 0], "capture": false});
                app.run("occurrence.move", by).unwrap();
                assert!(follow(&mut app), "step {step}: drawn as a layer");
                if step == 1 && part_only {
                    // The plan it was drawn from before the drag, and the layer with it.
                    let body = before.bodies.iter().find(|b| dragged_names(&app).contains(b.name.as_str())).unwrap();
                    let corner = body.mesh_bounds();
                    app.viewport
                        .lod
                        .lock()
                        .unwrap()
                        .force_part(body, &Aabb3 { min: corner.min, max: corner.min + cad_values::Vec3::new(1.0, 1.0, 1.0) });
                    assert_eq!(app.viewport.lod.lock().unwrap().coarser_rests(q).len(), 1);
                }
                let moving = scenes(&mut app).unwrap();
                let _ = moving.slot.lock().unwrap().take();
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
                let proj = super::super::projection(&app, rect);
                super::super::leave_coarser_rests(&mut app, &proj, rect, q);
                assert!(app.viewport.lod.lock().unwrap().coarser_rests(q).is_empty(), "step {step}: no plan of a part is left");
                let moving = scenes(&mut app).unwrap();
                built.push(moving.slot.lock().unwrap().take().is_some());
                keys.push(moving.key);
            }
            assert_eq!(built, [part_only, false, false], "built again once, for the step it left");
            assert!(keys[0] == keys[1] && keys[1] == keys[2], "{keys:?}");
        }
    }

    /// While the triad drags a component drawn as a layer, the pointer picks nothing; "Highlight
    /// what is under the pointer while Move's arrows drag a component" picks and highlights as
    /// before (#7273). A pointer that isn't dragging the triad picks either way.
    #[test]
    fn a_layer_drag_picks_under_the_pointer_only_with_its_preference() {
        let (s, dragged) = two_parts();
        let mut app = SolveApp::new(s, crate::Services::default());
        with_gpu(&mut app);
        let _ = super::super::build_scene(&app);
        whole_scene_built(&mut app);
        let base = app.session.doc.occurrences.iter().find(|o| o.id == dragged).map(|o| o.transform).unwrap();
        app.run("occurrence.move", json!({"occurrence": dragged, "base_transform": base, "translate": [4, 0, 0], "capture": false})).unwrap();
        let layered = follow(&mut app);
        assert!(layered, "the drag is drawn as a layer");
        assert!(!app.preferences.move_drag_highlights, "off by default");
        assert!(holds_pointer(&app, layered, true), "the triad's drag picks nothing");
        assert!(!holds_pointer(&app, layered, false), "a pointer that isn't dragging the triad picks");
        crate::prefs::set(&mut app, &json!({"move_drag_highlights": true})).unwrap();
        assert!(app.preferences.move_drag_highlights, "the control channel sets it");
        assert!(!holds_pointer(&app, layered, true), "with the preference the drag picks under the pointer");
    }

    /// While the triad drags a Move/Copy dialog's bodies drawn as a preview layer
    /// (`dialogs_move::drawn_as_layer`), the pointer picks nothing unless `move_drag_highlights`
    /// is enabled: otherwise every drag step crossing a face behind the arrow raycasts and
    /// rebuilds the highlight scene.
    #[test]
    fn a_move_dialog_preview_layer_drag_holds_pointer_unless_preference_is_on() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        with_gpu(&mut app);
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        app.start("solid.move");
        app.preview.show_layer_for_tests(1);
        assert!(crate::dialogs_move::drawn_as_layer(&app));
        assert!(!app.preferences.move_drag_highlights, "off by default");
        assert!(!holds_pointer(&app, false, false), "idle Move dialog still picks under the pointer");
        assert!(holds_pointer(&app, false, true), "dragging the triad holds the pointer");
        if let Some(d) = app.dialog.as_mut() {
            d.extra.insert("drag0".into(), json!([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]));
        }
        assert!(crate::dialogs_move::dragging(&app));
        assert!(holds_pointer(&app, false, false), "active Move drag holds the pointer even before gizmo flag");
        crate::prefs::set(&mut app, &json!({"move_drag_highlights": true})).unwrap();
        assert!(!holds_pointer(&app, false, true), "preference re-enables picking during Move drag");
    }

    /// Isocurve Analysis draws its curves where the bodies are, so a drag with them shown
    /// draws the model whole, as with a section or an analysis.
    #[test]
    fn a_drag_with_isocurves_shown_is_not_drawn_as_a_layer() {
        let (s, dragged) = two_parts();
        let mut app = SolveApp::new(s, crate::Services::default());
        with_gpu(&mut app);
        let base = app.session.doc.occurrences.iter().find(|o| o.id == dragged).map(|o| o.transform).unwrap();
        app.run("occurrence.move", json!({"occurrence": dragged, "base_transform": base, "translate": [4, 0, 0], "capture": false})).unwrap();
        assert!(drawable(&app), "a plain drag is drawn as a layer");
        let at = cad_values::Vec3::new(2.5, 2.5, 5.0);
        app.session.isocurves.push(solidcraft_engine::IsoPick { body: "Stays".into(), at, count: 3 });
        assert!(!drawable(&app), "with isocurves shown the model is drawn whole");
    }

    /// An opened design shows its bodies in the order they were meshed until it changes, and the
    /// session's world (a drag's first step) in the model's: the drag finds each body by name,
    /// and its boxes come in the order of the world shown now.
    #[test]
    fn a_drag_finds_its_bodies_by_name_in_another_order() {
        let (mut s, dragged) = two_parts();
        let mut meshed = (*s.world_state().unwrap()).clone();
        meshed.bodies.reverse();
        let base = s.doc.occurrences.iter().find(|o| o.id == dragged).map(|o| o.transform).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": dragged, "base_transform": base, "translate": [3, 0, 0], "capture": false})).unwrap();
        let now = s.world_state().unwrap();
        assert!(now.bodies.len() >= 3 && now.bodies.iter().zip(&meshed.bodies).any(|(a, b)| a.name != b.name));

        let moved = moved_bodies(&meshed, &now).unwrap();
        let dragged_now =
            now.bodies.iter().position(|b| meshed.body(&b.name).is_some_and(|w| w.mesh_bounds().min.x != b.mesh_bounds().min.x)).unwrap();
        let dragged_meshed = meshed.bodies.iter().position(|b| b.name == now.bodies[dragged_now].name).unwrap();
        assert_eq!(moved.moving, (0..meshed.bodies.len()).map(|i| i == dragged_meshed).collect::<Vec<_>>());
        assert!(now.bodies.iter().zip(&moved.from).all(|(b, &i)| meshed.bodies[i].name == b.name));
        assert!((moved.delta[3][0] - 3.0).abs() < 1e-9 && moved.delta[3][1].abs() < 1e-9);

        let boxes: Vec<(String, Aabb3)> = meshed.bodies.iter().map(|b| (b.name.clone(), b.mesh_bounds())).collect();
        let mut trees = MeshTrees::default();
        let app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let found = meshed.bodies.iter().zip(&boxes).zip(&moved.moving);
        let mut bodies: Vec<_> = found.map(|((b, (_, bb)), m)| m.then(|| MovedBody::new(&app, b, *bb, &mut trees))).collect();
        let shown = moved_boxes(&boxes, &moved, &mut bodies).unwrap();
        for (i, ((name, bb), b)) in shown.iter().zip(&now.bodies).enumerate() {
            assert_eq!(name, &b.name);
            let was = boxes[moved.from[i]].1;
            let shift = if i == dragged_now { 3.0 } else { 0.0 };
            assert!((bb.min.x - was.min.x - shift).abs() < 1e-9 && (bb.max.x - was.max.x - shift).abs() < 1e-9, "{name}");
        }

        // Two bodies of one name: no telling them apart.
        let mut twins = meshed.clone();
        twins.bodies[1].name = twins.bodies[0].name.clone();
        assert!(moved_bodies(&twins, &now).is_none());
    }
}
