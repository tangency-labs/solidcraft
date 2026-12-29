//! Move feedback from the moved bodies' own display triangles, without a scratch design. A move
//! changes no shape, so its preview needs no evaluation: the bodies' meshes are drawn moved by
//! the move's transform. The preview from a scratch design evaluated the move and meshed the
//! bodies again for every change, so while the triad was dragged the part trailed the arrow by
//! one evaluation, longer for a larger part.
//!
//! Where the view draws a layer ([`layered`]) and the bodies share one motion, the triangles are
//! not even moved here: they are built once where the bodies stand and the GPU draws them moved
//! ([`Layer`]), so a step of the triad's drag builds and uploads nothing. Building every moved
//! triangle again at each step, with the ghost of where the bodies were, took a large assembly
//! to ten frames a second.
use solidcraft_engine::geom::prelude::*;
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_engine::doc::{Document, IDENTITY, Mat, apply_point, apply_vector, expr::Kind, mat_inverse, mat_mul, rigid};
use solidcraft_engine::geom::{Aabb3, Mesh};
use solidcraft_engine::weld_beads::{CarriedWeld, Strips};

use crate::{
    SolveApp,
    gpu::GpuScene,
    preview::{Built, Colors, Layer},
};

/// Most triangles built moved here at each change of the move, where the view draws no layer
/// ([`layered`]) and the scratch-design preview can run beside the window instead; a layer builds
/// its triangles once, so it has no such limit. In the browser the scratch design is evaluated
/// on the window thread at every change (`preview::spawn`), which costs more than building the
/// same triangles moved here, so the browser always builds them here (#17804).
const MAX_TRIANGLES: usize = 2_000_000;

/// Whether the scratch-design preview runs beside the window rather than on it.
const SCRATCH_BESIDE_WINDOW: bool = cfg!(not(target_arch = "wasm32"));

/// The most two bodies' motions may differ (per matrix entry, millimetres and rotation alike)
/// to be drawn as one layer.
const SAME_MOTION: f64 = 1e-9;

/// How far from the origin (millimetres, along any axis) bodies may stand to be drawn as a
/// layer. A layer's triangles go to the GPU as `f32` where the bodies stand and are moved there,
/// so they keep the rounding of that place wherever they land: within this reach it is under
/// 1/250 mm, at a kilometre 1/16 mm. Bodies built where they land are moved first and rounded
/// there, so bodies standing far out that move nearer are drawn finer that way.
const LAYER_REACH: f64 = 65_536.0;

/// Tells one [`Cached`] from every other, in this run.
static CACHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
pub(crate) struct MovePreview {
    cached: Option<Cached>,
    /// Bodies and the one motion in the world [`MovePreview::compute`] shows them moved by next,
    /// in place of a command's (`compute_world`).
    world: Option<(Vec<String>, Mat)>,
}

/// The world meshes of the bodies drawn (the listed bodies, and the bodies of the components
/// copied) and the frames that place them, for the design and revision they were taken from.
struct Cached {
    document: Arc<Document>,
    revision: u64,
    names: Vec<String>,
    meshes: Vec<Arc<Mesh>>,
    /// The triangles of `meshes`.
    triangles: usize,
    /// Each body's own colour and its faces' (`viewport::body_face_rgba`): a moved body keeps
    /// its look.
    looks: Vec<Look>,
    /// Whether the outline shows hidden edges dimmed (`viewport::moved_body_outline`).
    hidden_edges: bool,
    frames: Vec<Mat>,
    /// This cache and no other ([`CACHES`]): what a layer's scenes are built from.
    serial: u64,
    /// The box around the points each mesh, then each carried bead, is drawn with where it
    /// stands: a layer's extent is theirs moved. They follow the meshes alone, and are made when
    /// a layer first asks.
    rest: Option<Vec<Aabb3>>,
    /// Those points, for the boxes of a motion that turns them (they are not the boxes at rest turned).
    /// They follow the meshes alone, and are kept only once such a motion asks: a move along
    /// the axes never needs them.
    points: Option<Vec<Vec<Vec3>>>,
    /// The bodies are copied: a copy carries no weld.
    copy: bool,
    /// The welds the moved bodies carry, with their beads' meshes as the view draws them and
    /// their looks: drawn moved with them, red where the move takes them past their gap tolerance
    /// (weld playground 4f).
    welds: Vec<(CarriedWeld, Vec<(Arc<Mesh>, Look)>)>,
    /// Whether the looks were read with the process textures on.
    textures: bool,
}

/// Whether `commands` are a Move's preview (the one command this module draws).
pub(crate) fn is_move(commands: &[(String, Value)]) -> bool {
    match commands {
        [(id, _)] if id == "solid.move" => true,
        [(id, params)] if id == "timeline.redefine" => params.get("command").and_then(Value::as_str) == Some("solid.move"),
        _ => false,
    }
}

/// Whether the view draws a Move's bodies as a layer moved on the GPU
/// ([`crate::viewport::preview_layer_free`]); where not, they are built where they land.
pub(crate) fn layered(app: &SolveApp) -> bool {
    crate::viewport::preview_layer_free(app)
}

/// The motion all of `motions` are, within [`SAME_MOTION`]; none when they differ or there is none.
fn common(motions: &[Mat]) -> Option<Mat> {
    let first = motions.first()?;
    let same = |m: &Mat| m.iter().flatten().zip(first.iter().flatten()).all(|(a, b)| (a - b).abs() <= SAME_MOTION);
    motions.iter().all(same).then_some(*first)
}

/// What names a layer's scenes: the cache they are built from, the colours, whether the
/// bodies are copied (a copy leaves no ghost) and which carried welds still fit.
fn layer_key(serial: u64, colors: Colors, copy: bool, fits: &[bool]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (serial, format!("{colors:?}"), copy, fits).hash(&mut h);
    h.finish()
}

/// Whether the GPU can take `motion`: each entry is finite as the `f32` it is handed over as.
fn drawable(motion: &Mat) -> bool {
    motion.iter().flatten().all(|v| (*v as f32).is_finite())
}

/// The points `draw` draws `mesh` with, to `each`: every vertex of a triangle that has a
/// normal, once.
fn drawn_points(mesh: &Mesh, mut each: impl FnMut(Vec3)) {
    let mut seen = vec![false; mesh.positions.len()];
    for k in mesh.triangles.iter().flatten() {
        let i = *k as usize;
        if let (Some(p), Some(_), Some(seen)) = (mesh.positions.get(i), mesh.normals.get(i), seen.get_mut(i))
            && !std::mem::replace(seen, true)
        {
            each(*p);
        }
    }
}

/// `of` each body's mesh, then of each carried bead's.
fn each_drawn<T>(meshes: &[Arc<Mesh>], welds: &[(CarriedWeld, Vec<Look>)], of: impl Fn(&Mesh) -> T) -> Vec<T> {
    let beads = welds.iter().flat_map(|(weld, _)| weld.beads.iter().map(|bead| of(&bead.mesh())));
    meshes.iter().map(|mesh| of(mesh)).chain(beads).collect()
}

/// The box around `boxes`.
fn union(boxes: &[Aabb3]) -> Aabb3 {
    boxes.iter().fold(Aabb3::EMPTY, |all, b| all.union(b))
}

impl Cached {
    /// The box around each body, then each carried bead, where it stands, made once for these
    /// meshes.
    fn rest(&mut self) -> &[Aabb3] {
        let (meshes, welds) = (&self.meshes, &self.welds);
        self.rest.get_or_insert_with(|| {
            each_drawn(meshes, welds, |mesh| {
                let mut bounds = Aabb3::EMPTY;
                drawn_points(mesh, |p| bounds.add(p));
                bounds
            })
        })
    }

    /// Whether the bodies stand within [`LAYER_REACH`] of the origin (bodies with nothing to
    /// draw do).
    fn within_reach(&mut self) -> bool {
        let bodies = self.meshes.len();
        let at_rest = union(self.rest().get(..bodies).unwrap_or_default());
        at_rest.is_empty() || [at_rest.min, at_rest.max].iter().all(|p| [p.x, p.y, p.z].iter().all(|v| v.abs() <= LAYER_REACH))
    }

    /// The box around each body, then each carried bead, moved by `motion`: the box of every drawn
    /// point moved, as building them moved finds it. A motion that turns nothing only shifts the
    /// box they have where they stand, which is the same box; one that turns them moves each point.
    fn moved_boxes(&mut self, motion: &Mat) -> Vec<Aabb3> {
        let turns = (0..3).any(|c| (0..4).any(|r| motion[c][r] != IDENTITY[c][r])) || motion[3][3] != 1.0;
        let around = |points: &[Vec3]| {
            let mut bounds = Aabb3::EMPTY;
            points.iter().for_each(|p| bounds.add(apply_point(motion, *p)));
            bounds
        };
        if turns {
            let (meshes, welds) = (&self.meshes, &self.welds);
            let points = self.points.get_or_insert_with(|| {
                each_drawn(meshes, welds, |mesh| {
                    let mut points = Vec::new();
                    drawn_points(mesh, |p| points.push(p));
                    points
                })
            });
            points.iter().map(|points| around(points)).collect()
        } else {
            self.rest().iter().map(|b| if b.is_empty() { Aabb3::EMPTY } else { around(&[b.min, b.max]) }).collect()
        }
    }

    /// A layer's scenes: the ghost of where the bodies are (none for a copy, or with the cut
    /// tint off), which stays, and the bodies where they stand, which the GPU draws moved. The
    /// layer draws them in their own look, outlined as picked (`draw`): the highlight leaves them
    /// to the layer (`dialogs_move::drawn_as_layer`), so a change of the move builds no triangles
    /// (#17804).
    fn rest_scenes(&self, colors: Colors, copy: bool, fits: &[bool]) -> (GpuScene, GpuScene) {
        let (mut still, mut moving) = (GpuScene::default(), GpuScene::default());
        let removed = still.color(colors.removed);
        for (mesh, look) in self.meshes.iter().zip(&self.looks) {
            draw(&mut moving, mesh, look, &IDENTITY, colors, Some(self.hidden_edges));
            if !copy && colors.cut_tint && !colors.wireframe() {
                ghost(&mut still, mesh, removed);
            }
        }
        self.draw_welds(&mut moving, &IDENTITY, colors, fits);
        (still, moving)
    }

    /// Which carried welds still fit after `motion` ([`CarriedWeld::fits`]).
    fn fits(&self, motion: &Mat) -> Vec<bool> {
        self.welds.iter().map(|(weld, _)| weld.fits(motion)).collect()
    }

    /// The carried welds' beads moved by `motion`: in their own look where they still fit, in the
    /// error red where not. No ghost and no picked outline: the beads are not what was picked.
    /// Gives each bead's box.
    fn draw_welds(&self, scene: &mut GpuScene, motion: &Mat, colors: Colors, fits: &[bool]) -> Vec<Aabb3> {
        let mut boxes = Vec::new();
        let red = Look { body: crate::viewport::c4(solidcraft_theme::Tokens::get().error), faces: Vec::new(), texture: None };
        for ((_, beads), fits) in self.welds.iter().zip(fits) {
            for (mesh, look) in beads {
                boxes.push(draw(scene, mesh, if *fits { look } else { &red }, motion, colors, None));
            }
        }
        boxes
    }
}

/// Where the components of `bodies` place them, the world for a body outside one.
fn placed_frames(app: &SolveApp, bodies: &[String]) -> Vec<Mat> {
    if app.session.doc.occurrences.is_empty() {
        return vec![IDENTITY; bodies.len()];
    }
    let frames = app.session.placed_document().body_frames(&app.session.model.state());
    bodies.iter().map(|name| frames.iter().find(|f| f.0 == *name).map_or(IDENTITY, |f| f.3)).collect()
}

impl MovePreview {
    pub(crate) fn clear(&mut self) {
        self.cached = None;
    }

    /// The preview of a `solid.move` (or its edit), or `None` to leave it to the scratch design:
    /// another command, values that don't evaluate, a body not shown, or, built moved here
    /// rather than drawn as a layer, more than [`MAX_TRIANGLES`] where the scratch design runs
    /// beside the window.
    pub(crate) fn compute(&mut self, app: &SolveApp, commands: &[(String, Value)], colors: Colors) -> Option<Result<Built, String>> {
        // How the bodies move: one motion in the world (Align's eased move), or a Move's values.
        enum Place {
            World(Mat),
            Move { translate: Vec3, origin: Option<Vec3>, given_axis: Option<Vec3>, angle: f64, edit: bool },
        }
        let (names, bodies, copy, place) = match self.world.take() {
            Some((bodies, motion)) => (bodies.clone(), bodies, false, Place::World(motion)),
            None => {
                let [(id, params)] = commands else { return None };
                let (editing_id, params) = match id.as_str() {
                    "solid.move" => (None, params),
                    "timeline.redefine" if params.get("command").and_then(Value::as_str) == Some("solid.move") => {
                        let key =
                            params.get("feature").and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|id| id.to_string())))?;
                        // Copies can use a captured placement or legacy local geometry, neither
                        // necessarily where today's source mesh is shown. Evaluate the saved move.
                        let feat = app.session.doc.find_feature(&key);
                        if feat.is_some_and(|f| matches!(&f.kind, solidcraft_engine::doc::FeatureKind::Move { copy: true, .. })) {
                            return None;
                        }
                        (feat.map(|f| f.id), params.get("params")?)
                    }
                    _ => return None,
                };
                // A matrix is the engine's to read (`move_matrix_params`).
                if params.get("matrix").is_some() {
                    return None;
                }
                let doc = &app.session.doc;
                let length = |v: &Value| match v {
                    Value::Number(n) => n.as_f64(),
                    Value::String(e) => doc.eval(e, Kind::Length).ok(),
                    _ => None,
                };
                let translate = match params.get("translate") {
                    Some(Value::Array(a)) if a.len() == 3 => Vec3::new(length(&a[0])?, length(&a[1])?, length(&a[2])?),
                    None => Vec3::ZERO,
                    _ => return None,
                };
                let origin = match params.get("origin") {
                    Some(Value::Array(a)) if a.len() == 3 => Some(Vec3::new(length(&a[0])?, length(&a[1])?, length(&a[2])?)),
                    None => None,
                    _ => return None,
                };
                let given_axis = match params.get("axis") {
                    Some(Value::Array(a)) if a.len() == 3 => Some(Vec3::new(a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?)),
                    None => None,
                    _ => return None,
                };
                let axis = given_axis.unwrap_or(Vec3::Z);
                let angle = match params.get("angle") {
                    None | Some(Value::Null) => 0.0,
                    Some(Value::String(e)) => doc.eval(e, Kind::Angle).ok()?,
                    Some(Value::Number(n)) => doc.eval(&n.to_string(), Kind::Angle).ok()?,
                    _ => return None,
                };
                if !(translate.is_finite() && axis.is_finite() && angle.is_finite() && origin.is_none_or(|o| o.is_finite()))
                    || (angle != 0.0 && axis.normalized().is_none())
                {
                    return None;
                }
                let mut bodies: Vec<String> = match params.get("bodies") {
                    Some(Value::Array(list)) => list.iter().map(|b| b.as_str().map(str::to_string)).collect::<Option<_>>()?,
                    None => Vec::new(),
                    Some(_) => return None,
                };
                let body_features: Vec<u64> = match params.get("body_features") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::Array(list)) => list
                        .iter()
                        .map(|v| match v {
                            Value::Number(n) => n.as_u64(),
                            Value::String(name) => doc.resolve_feature_name(name).ok().map(|f| f.id),
                            _ => None,
                        })
                        .collect::<Option<_>>()?,
                    Some(_) => return None,
                };
                if !body_features.is_empty() {
                    let st = match editing_id {
                        Some(eid) => app.session.model.state_before(eid),
                        None => crate::open_meshing::session_world(&app.session),
                    };
                    // Drop missing static bodies when dynamic features are present (matching partial-failure tolerance).
                    bodies.retain(|n| st.body(n).is_some());
                    for fid in &body_features {
                        if doc.feature(*fid).is_some_and(|f| !f.suppressed) {
                            for name in st.feature_body_names(*fid) {
                                if !bodies.iter().any(|b| b == name) {
                                    bodies.push(name.to_string());
                                }
                            }
                        }
                    }
                }
                // The components copied (`occurrences`): their bodies are drawn moved, as copies of them.
                let components: Vec<Vec<u64>> = match params.get("occurrences") {
                    None => Vec::new(),
                    Some(Value::Array(list)) => {
                        list.iter().map(|path| path.as_array()?.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>()).collect::<Option<_>>()?
                    }
                    Some(_) => return None,
                };
                if bodies.is_empty() && components.is_empty() {
                    return None;
                }
                let copy = params.get("copy").and_then(Value::as_bool) == Some(true);
                // Only a copy takes components (the engine refuses them otherwise).
                if !components.is_empty() && !copy {
                    return None;
                }
                // Welded parts move as one (#24180): the bodies welded to those moved move too, as
                // the move made at OK moves them.
                let bodies = if copy || app.session.doc.welds.is_empty() {
                    bodies
                } else {
                    let world = crate::open_meshing::session_world(&app.session);
                    let welded = app.session.doc.welded_to(&bodies).into_iter().map(|(b, _)| b).filter(|b| world.body(b).is_some());
                    bodies.iter().cloned().chain(welded).collect()
                };
                let mut names = bodies.clone();
                for path in &components {
                    names.extend(app.session.occurrence_bodies(path, true).ok()?);
                }
                let edit = id == "timeline.redefine";
                (names, bodies, copy, Place::Move { translate, origin, given_axis, angle, edit })
            }
        };
        let hidden_edges = app.preferences.show_selected_hidden_edges;
        let textures = app.preferences.process_textures;
        if self.cached.as_ref().is_none_or(|c| {
            c.revision != app.session.revision
                || !Arc::ptr_eq(&c.document, &app.session.doc)
                || c.names != names
                || c.hidden_edges != hidden_edges
                || c.copy != copy
                || c.textures != textures
        }) {
            let state = crate::open_meshing::session_world(&app.session);
            let drawn: Vec<&solidcraft_engine::doc::ModelBody> = names.iter().map(|n| state.body(n)).collect::<Option<_>>()?;
            let meshes: Vec<Arc<Mesh>> = drawn.iter().map(|b| b.mesh()).collect();
            let bead_looks = if textures { app.session.weld_bead_looks() } else { Default::default() };
            let look_of = |b: &solidcraft_engine::doc::ModelBody, mesh: &Arc<Mesh>| {
                let (body, faces) = crate::viewport::body_face_rgba(app, b);
                let texture =
                    bead_looks.get(&b.name).map(|&(look, own)| (look, own, crate::viewport::bead_strips(app, &b.name, mesh, look.puddles.is_some())));
                Look { body, faces, texture }
            };
            let looks: Vec<Look> = drawn.iter().zip(&meshes).map(|(b, mesh)| look_of(b, mesh)).collect();
            let triangles = meshes.iter().map(|m| m.triangles.len()).sum();
            // A component's copy moves in the world (`occurrence.move`), so its bodies take the world's.
            let mut frames = placed_frames(app, &bodies);
            frames.resize(names.len(), IDENTITY);
            let welds = if copy { Vec::new() } else { app.session.welds_carried_by(&state, &bodies) };
            let welds = welds
                .into_iter()
                .map(|weld| {
                    let bead = |b| {
                        let mesh = crate::viewport::drawn_mesh(app, b);
                        let look = look_of(b, &mesh);
                        (mesh, look)
                    };
                    let beads = weld.beads.iter().map(bead).collect();
                    (weld, beads)
                })
                .collect();
            self.cached = Some(Cached {
                document: app.session.doc.clone(),
                revision: app.session.revision,
                names: names.clone(),
                meshes,
                triangles,
                looks,
                hidden_edges,
                frames,
                serial: CACHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                rest: None,
                points: None,
                copy,
                welds,
                textures,
            });
        }
        let cache = self.cached.as_mut()?;
        let motions: Vec<Mat> = match place {
            Place::World(motion) => vec![motion; cache.frames.len()],
            Place::Move { translate, origin, given_axis, angle, edit } => {
                // The move in the world as a body in `frame` takes it: about the given origin and
                // axis, which are in the world; without an origin, about the frame's origin and,
                // without an axis too, its Z (`frames::map_local`). A component's copy has the
                // world's frame.
                let world = |frame: &Mat| {
                    let o = origin.unwrap_or_else(|| apply_point(frame, Vec3::ZERO));
                    let a = given_axis.unwrap_or_else(|| if origin.is_some() { Vec3::Z } else { apply_vector(frame, Vec3::Z) });
                    rigid(translate, o, a, angle)
                };
                // A solid.move splits by frame and takes the values into each body's own
                // (`frames::split_move`), so each body moves as `world` says. An edit takes them
                // into the first body's frame, and the feature applies that local move to every
                // body in its own.
                let first = *cache.frames.first()?;
                let in_first = mat_mul(&mat_mul(&mat_inverse(&first)?, &world(&first)), &first);
                let motion = |frame: &Mat| if edit { Some(mat_mul(&mat_mul(frame, &in_first), &mat_inverse(frame)?)) } else { Some(world(frame)) };
                cache.frames.iter().map(motion).collect::<Option<_>>()?
            }
        };
        // the carried welds' beads are drawn moved, so the view leaves out where they stood
        let mut replaced = if copy { Vec::new() } else { bodies };
        replaced.extend(cache.welds.iter().flat_map(|(weld, _)| weld.beads.iter().map(|b| b.name.clone())));
        let built = |scene: GpuScene, boxes: Vec<Aabb3>, layer: Option<Layer>| Built {
            interaction: None,
            scene,
            sketches: Vec::new(),
            applied: None,
            stopped: None,
            mirror_meets: None,
            points: Vec::new(),
            directions: Vec::new(),
            axes: Vec::new(),
            placed: None,
            centrelines: Vec::new(),
            routes: None,
            evaluated: None,
            report: None,
            tapered: Vec::new(),
            grown: None,
            flange_corners: Vec::new(),
            flange_faces: Vec::new(),
            plates: Vec::new(),
            members: Vec::new(),
            replaced,
            outlines: Vec::new(),
            error: None,
            refused: None,
            warning: None,
            sealed: Vec::new(),
            hole_past_body: None,
            bounds: union(&boxes),
            layer,
            joints: Vec::new(),
            plugin_view: None,
            align_motion: None,
            casts: Some(boxes),
        };
        // One motion for every body that the GPU can take, in a view that draws a layer, of
        // bodies a layer draws as finely as building them does: nothing is built at this change
        // unless the bodies, the colours or the ghost changed since the scenes were made.
        if layered(app)
            && let Some(motion) = common(&motions)
            && drawable(&motion)
            && cache.within_reach()
        {
            let fits = cache.fits(&motion);
            let key = layer_key(cache.serial, colors, copy, &fits);
            let scenes = (app.preview.layer_shown() != Some(key)).then(|| cache.rest_scenes(colors, copy, &fits));
            let boxes = cache.moved_boxes(&motion);
            return Some(Ok(built(GpuScene::default(), boxes, Some(Layer { key, scenes, motion }))));
        }
        if cache.triangles > MAX_TRIANGLES && SCRATCH_BESIDE_WINDOW {
            return None;
        }
        let mut scene = GpuScene::default();
        let removed = scene.color(colors.removed);
        let mut boxes = Vec::with_capacity(motions.len());
        for ((mesh, look), m) in cache.meshes.iter().zip(&cache.looks).zip(&motions) {
            boxes.push(draw(&mut scene, mesh, look, m, colors, Some(cache.hidden_edges)));
            if !copy && colors.cut_tint && !colors.wireframe() {
                ghost(&mut scene, mesh, removed);
            }
        }
        // bodies placed by different components move differently: their welds stay where they stand
        if let Some(motion) = common(&motions) {
            boxes.extend(cache.draw_welds(&mut scene, &motion, colors, &cache.fits(&motion)));
        }
        Some(Ok(built(scene, boxes, None)))
    }

    /// The preview of `bodies` (by their world names) moved by `motion` in the world, as a Move
    /// shows them: Align's eased move draws its part along the way with it (#21331).
    pub(crate) fn compute_world(&mut self, app: &SolveApp, bodies: &[String], motion: Mat, colors: Colors) -> Option<Result<Built, String>> {
        self.world = Some((bodies.to_vec(), motion));
        self.compute(app, &[], colors)
    }
}

/// Where a body was, as the scratch-design preview shows a body moved away: `mesh` where it
/// stands, as removed material in the colour `removed`.
fn ghost(scene: &mut GpuScene, mesh: &Mesh, removed: crate::gpu::PaletteIndex) {
    for t in &mesh.triangles {
        for k in t {
            if let (Some(p), Some(n)) = (mesh.positions.get(*k as usize), mesh.normals.get(*k as usize)) {
                scene.ghost_tri(p.to_f32(), n.to_f32(), removed);
            }
        }
    }
}

/// A body's own colour and each of its faces' (`viewport::body_face_rgba`), and a weld bead's
/// texture.
struct Look {
    body: [u8; 4],
    faces: Vec<[u8; 4]>,
    texture: Option<Texture>,
}

/// A weld bead's process texture (W73): its process's look, the colour of its own its weld has, and
/// how the mesh drawn lies along the bead.
type Texture = (solidcraft_engine::doc::weld_process::Look, Option<[u8; 3]>, Arc<Strips>);

/// `mesh` moved by `m`, in its own look (`look`: a move makes no new surface, and what moves
/// keeps its appearance), with its edges, and outlined as picked as the view outlines it before
/// it moves (`viewport::moved_body_outline`): the same all through the move, dragged or not,
/// whatever the move type. Gives the box around the points it draws with.
fn draw(scene: &mut GpuScene, mesh: &Mesh, look: &Look, m: &Mat, colors: Colors, outline: Option<bool>) -> Aabb3 {
    let mut bounds = Aabb3::EMPTY;
    let body = scene.color(look.body);
    let faces: Vec<_> = look.faces.iter().map(|c| scene.color(*c)).collect();
    // A body with no edge to draw (a sphere, a mesh without edges) keeps its faces, so it never
    // vanishes: the view's silhouettes are only those of the bodies that stand.
    let wireframe = colors.wireframe() && mesh.edges.iter().enumerate().any(|(ei, e)| e.len() > 1 && mesh.edge_visible(ei));
    // a bead's textured faces: a palette entry each, as each one's width scales its texture
    let mut textured = std::collections::BTreeMap::new();
    if let Some((process, own, strips)) = &look.texture {
        let palette = Arc::make_mut(&mut scene.palette);
        for (face, width) in &strips.widths {
            // (the palette full: the face stays in its plain colour)
            let Some(slot) = palette.own_entry(look.faces.get(*face as usize).copied().unwrap_or(look.body)) else { break };
            let strip = Some(process.shader_numbers(*width, strips.length, *own));
            palette.set_material(slot, crate::gpu::Material { strip, ..Default::default() });
            textured.insert(*face, slot);
        }
    }
    for (ti, t) in mesh.triangles.iter().enumerate() {
        // Wireframe draws no faces; the extent below is still the moved body's.
        let face = mesh.tri_face.get(ti).copied();
        let colour = face.and_then(|f| faces.get(f as usize)).copied().unwrap_or(body);
        let places = look.texture.as_ref().and_then(|(.., strips)| *strips.corners.get(ti)?);
        let along = places.zip(face.and_then(|f| textured.get(&f).copied()));
        for (corner, k) in t.iter().enumerate() {
            let i = *k as usize;
            if let (Some(p), Some(n)) = (mesh.positions.get(i), mesh.normals.get(i)) {
                let p = apply_point(m, *p);
                bounds.add(p);
                if !wireframe {
                    let n = apply_vector(m, *n).to_f32();
                    match along.and_then(|(places, slot)| Some((*places.get(corner)?, slot))) {
                        Some((place, slot)) => scene.tri_strip(p.to_f32(), n, slot, crate::gpu::strip_value(place)),
                        None => scene.tri(p.to_f32(), n, colour),
                    }
                }
            }
        }
    }
    // In wireframe, the view's own wireframe line colour. The outline below covers a B-rep edge;
    // a mesh's outline, which is not picked, shows in it.
    let edge = scene.color(if wireframe { colors.wire_edge } else { colors.edge });
    for (ei, e) in mesh.edges.iter().enumerate() {
        // Wireframe shows the smooth edges too, as it does where the body stands.
        if !(if wireframe { mesh.edge_visible(ei) } else { mesh.shaded_edge_visible(ei) }) {
            continue;
        }
        for w in e.windows(2) {
            scene.line(apply_point(m, w[0]).to_f32(), apply_point(m, w[1]).to_f32(), edge, 1.3, false);
        }
    }
    if let Some(hidden_edges) = outline {
        crate::viewport::moved_body_outline(scene, mesh, m, hidden_edges);
    }
    bounds
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Services, SolveApp};
    use serde_json::json;

    fn app() -> SolveApp {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "body_name": "Plate"})).unwrap();
        SolveApp::new(s, Services::default())
    }

    fn colors(app: &SolveApp) -> Colors {
        let _ = app;
        Colors::from_tokens(&solidcraft_theme::Tokens::get())
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        a.dist(b) < 1e-9
    }

    /// `app` with its model drawn on a GPU: a Move's bodies are then a layer ([`layered`]).
    fn on_gpu(mut app: SolveApp) -> SolveApp {
        app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        app
    }

    /// Where the triangle vertices of `bytes` are (a scene's `tris` or `ghost`).
    fn positions(bytes: &[u8]) -> Vec<Vec3> {
        let read = |v: &[u8], at: usize| v.get(at..at + 4).map(|b| f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        bytes.as_chunks::<{ crate::gpu::TRI_SIZE }>().0.iter().filter_map(|v| Some(Vec3::new(read(v, 0)?, read(v, 4)?, read(v, 8)?))).collect()
    }

    /// A plate and a pin beside it, both at the root.
    fn plate_and_pin() -> SolveApp {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 10, "body_name": "Plate"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 6, "height": 25, "base": [45, 10, 0], "operation": "new", "body_name": "Pin"})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        app.set_origin_shown(false);
        app
    }

    /// A turn about a point and a move, of both bodies of [`plate_and_pin`].
    fn turn_and_move() -> [(String, Value); 1] {
        let p = json!({"bodies": ["Plate", "Pin"], "origin": ["15 mm", "10 mm", "0 mm"], "axis": [0, 0, 1], "angle": "35 deg", "translate": ["12 mm", "-8 mm", "5 mm"]});
        [("solid.move".to_string(), p)]
    }

    /// On a GPU a Move's bodies are a layer: their triangles where they stand, drawn moved by the
    /// motion that puts them where building them moved did, with the same extent, and the ghost
    /// left where they are. A copy leaves no ghost, and neither does the cut tint turned off.
    #[test]
    fn a_move_on_a_gpu_is_a_layer_of_the_bodies_where_they_stand() {
        let (plain, gpu, c) = (plate_and_pin(), on_gpu(plate_and_pin()), colors(&plate_and_pin()));
        let cmds = turn_and_move();
        let built = MovePreview::default().compute(&plain, &cmds, c).expect("taken here").expect("built");
        assert!(built.layer.is_none() && !built.scene.tris.is_empty(), "without a GPU the bodies are built where they land");
        let layered = MovePreview::default().compute(&gpu, &cmds, c).expect("taken here").expect("built");
        assert_eq!(layered.replaced, built.replaced);
        assert!(
            near(layered.bounds.min, built.bounds.min) && near(layered.bounds.max, built.bounds.max),
            "{:?} vs {:?}",
            layered.bounds,
            built.bounds
        );
        let layer = layered.layer.expect("a layer");
        let (still, moving) = layer.scenes.expect("its scenes, as none are shown");
        let landed: Vec<Vec3> = positions(&moving.tris).iter().map(|p| apply_point(&layer.motion, *p)).collect();
        let expected = positions(&built.scene.tris);
        assert!(!landed.is_empty() && landed.len() == expected.len(), "{} vs {}", landed.len(), expected.len());
        assert!(landed.iter().zip(&expected).all(|(a, b)| a.dist(*b) < 1e-3), "every triangle lands where it was built");
        assert_eq!(moving.lines.len(), built.scene.lines.len(), "and every edge");
        assert!(!still.ghost.is_empty() && positions(&still.ghost) == positions(&built.scene.ghost), "the ghost stays where the bodies are");
        assert!(still.tris.is_empty() && still.lines.is_empty() && moving.ghost.is_empty());
        // A copy keeps the originals: no ghost, nothing replaced.
        let mut copy = turn_and_move();
        copy[0].1["copy"] = json!(true);
        let copied = MovePreview::default().compute(&gpu, &copy, c).expect("taken here").expect("built");
        let (still, moving) = copied.layer.expect("a layer").scenes.expect("its scenes");
        assert!(copied.replaced.is_empty() && still.ghost.is_empty() && !moving.tris.is_empty());
        // Removed material left transparent: no ghost.
        let (still, _) =
            MovePreview::default().compute(&gpu, &cmds, Colors { cut_tint: false, ..c }).unwrap().unwrap().layer.unwrap().scenes.unwrap();
        assert!(still.ghost.is_empty());
    }

    /// Bodies with nothing to draw have no extent, where they stand, moved or turned, and are
    /// within a layer's reach.
    #[test]
    fn nothing_drawn_has_no_extent() {
        let app = app();
        let mut none = Cached {
            document: app.session.doc.clone(),
            revision: app.session.revision,
            names: Vec::new(),
            meshes: Vec::new(),
            triangles: 0,
            looks: Vec::new(),
            hidden_edges: false,
            frames: Vec::new(),
            serial: 0,
            rest: None,
            points: None,
            copy: false,
            welds: Vec::new(),
            textures: false,
        };
        assert!(none.within_reach());
        assert!(none.moved_boxes(&IDENTITY).is_empty());
        assert!(none.moved_boxes(&rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).is_empty(), "moved");
        assert!(none.moved_boxes(&rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, 1.0)).is_empty(), "turned");
        assert!(none.points.as_ref().is_some_and(Vec::is_empty), "the points are kept once a turn asked");
    }

    /// A move that turns nothing only shifts the bodies' box, and keeps no list of their points;
    /// the extent is the moved bodies' either way.
    #[test]
    fn a_layers_extent_is_the_moved_bodies() {
        let gpu = on_gpu(plate_and_pin());
        let c = colors(&gpu);
        for p in [
            json!({"bodies": ["Plate", "Pin"], "translate": ["12 mm", "-8 mm", "5 mm"]}),
            json!({"bodies": ["Plate", "Pin"], "translate": [0, 0, 0]}),
            json!({"bodies": ["Pin"], "origin": [0, 0, 0], "axis": [1, 0, 0], "angle": "90 deg", "translate": [0, 0, 0]}),
            turn_and_move()[0].1.clone(),
        ] {
            let built = MovePreview::default().compute(&gpu, &[("solid.move".to_string(), p.clone())], c).expect("taken here").expect("built");
            assert!(built.layer.is_some(), "{p}");
            let mut s = gpu.session.scratch();
            s.execute("solid.move", &p).unwrap();
            let world = s.world_state().unwrap();
            let moved = p["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .fold(Aabb3::EMPTY, |bb, n| bb.union(&world.body(n.as_str().unwrap()).unwrap().mesh().bounds()));
            assert!(built.bounds.min.dist(moved.min) < 1e-6 && built.bounds.max.dist(moved.max) < 1e-6, "{p}: {:?} vs {moved:?}", built.bounds);
        }
    }

    /// The scenes are made again only for what they are built from: other bodies, other colours,
    /// a copy. A change of the motion alone leaves them out, once the preview shows them.
    #[test]
    fn a_layers_scenes_are_built_once_for_their_bodies_and_colours() {
        let mut gpu = on_gpu(plate_and_pin());
        let c = colors(&gpu);
        let mut pv = MovePreview::default();
        let at = |x: f64| [("solid.move".to_string(), json!({"bodies": ["Plate", "Pin"], "translate": [x, 0, 0]}))];
        let layer = |pv: &mut MovePreview, app: &SolveApp, cmds: &[(String, Value)], c: Colors| {
            pv.compute(app, cmds, c).unwrap().unwrap().layer.expect("a layer")
        };
        let first = layer(&mut pv, &gpu, &at(10.0), c);
        assert!(first.scenes.is_some() && first.motion[3][0] == 10.0);
        // Not shown yet (the preview state has not taken them): built again for the same key.
        let again = layer(&mut pv, &gpu, &at(20.0), c);
        assert!(again.key == first.key && again.scenes.is_some());
        // Shown: a step is its motion alone.
        gpu.preview.show_layer_for_tests(first.key);
        let step = layer(&mut pv, &gpu, &at(30.0), c);
        assert!(step.key == first.key && step.scenes.is_none() && step.motion[3][0] == 30.0);
        // Other colours, a copy, other bodies: other scenes.
        let tinted = layer(&mut pv, &gpu, &at(30.0), Colors { tint_new: false, ..c });
        assert!(tinted.key != first.key && tinted.scenes.is_some());
        let mut copy = at(30.0);
        copy[0].1["copy"] = json!(true);
        let copied = layer(&mut pv, &gpu, &copy, c);
        assert!(copied.key != first.key && copied.scenes.is_some());
        let one = [("solid.move".to_string(), json!({"bodies": ["Pin"], "translate": [30, 0, 0]}))];
        let other = layer(&mut pv, &gpu, &one, c);
        assert!(other.key != first.key && other.scenes.is_some());
        // Back to the first bodies: a cache of its own, so never the first key (its scenes are gone).
        let back = layer(&mut pv, &gpu, &at(30.0), c);
        assert!(back.key != first.key && back.scenes.is_some());
    }

    /// Where the view draws no layer, or the bodies move differently, they are built where they
    /// land as before: without a GPU, with a component moved and not captured (its drag has the
    /// renderer's layer), with isocurves shown, and for bodies in differently placed components
    /// turned about their own origins.
    #[test]
    fn a_move_is_built_where_it_lands_when_it_cannot_be_a_layer() {
        let c = colors(&plate_and_pin());
        let cmds = turn_and_move();
        let built = |app: &SolveApp, cmds: &[(String, Value)]| MovePreview::default().compute(app, cmds, c).expect("taken here").expect("built");
        assert!(built(&plate_and_pin(), &cmds).layer.is_none(), "no GPU");
        let mut curves = on_gpu(plate_and_pin());
        assert!(layered(&curves) && built(&curves, &cmds).layer.is_some());
        curves.session.isocurves.push(solidcraft_engine::IsoPick { body: "Plate".into(), at: Vec3::new(15.0, 10.0, 10.0), count: 3 });
        assert!(!layered(&curves));
        let whole = built(&curves, &cmds);
        assert!(whole.layer.is_none() && !whole.scene.tris.is_empty() && !whole.scene.ghost.is_empty(), "isocurves shown");
        // Two placements of a part, one turned: a turn about each body's own origin differs.
        let mut s = solidcraft_engine_app::session();
        let part = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 15, "body_name": "Peg"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let copy = s.execute("occurrence.copy", &json!({"occurrence": part})).unwrap()["occurrence"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence": copy, "axis": [0, 0, 1], "angle": "30 deg", "translate": [60, 0, 0]})).unwrap();
        let names: Vec<String> = [part, copy].iter().map(|o| s.occurrence_bodies(&[*o], true).unwrap()[0].clone()).collect();
        let app = on_gpu(SolveApp::new(s, Services::default()));
        let turned = [("solid.move".to_string(), json!({"bodies": names, "axis": [0, 1, 0], "angle": "25 deg"}))];
        let placed = MovePreview::default().compute(&app, &turned, c).expect("taken here").expect("built");
        assert!(placed.layer.is_none() && !placed.scene.tris.is_empty(), "bodies that move differently are built where they land");
        // The same bodies moved alike are a layer.
        let alike = [("solid.move".to_string(), json!({"bodies": names, "translate": [5, 0, 0]}))];
        let placed = MovePreview::default().compute(&app, &alike, c).expect("taken here").expect("built");
        assert!(placed.layer.is_some(), "one motion for both");
        // A component moved and not captured: its drag has, or can take, the renderer's layer.
        let mut dragged = on_gpu(SolveApp::new(app.session.scratch(), Services::default()));
        let base = dragged.session.doc.occurrences.iter().find(|o| o.id == copy).map(|o| o.transform).unwrap();
        dragged.run("occurrence.move", json!({"occurrence": copy, "base_transform": base, "translate": [4, 0, 0], "capture": false})).unwrap();
        assert!(!dragged.session.pending_moves.is_empty() && !layered(&dragged), "a pending component move keeps the layer");
    }

    /// Bodies that stand beyond [`LAYER_REACH`] along any axis are built where they land, as
    /// before: a layer would draw them with the `f32` rounding of where they stand, which is
    /// coarser than that of the place a move towards the origin takes them to. Built there, they
    /// keep their size. Just inside the reach they are a layer.
    #[test]
    fn bodies_far_from_the_origin_are_built_where_they_land() {
        let pin_at = |base: [f64; 3]| {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.cylinder", &json!({"radius": 6, "height": 25, "base": base, "operation": "new", "body_name": "Pin"})).unwrap();
            on_gpu(SolveApp::new(s, Services::default()))
        };
        let c = colors(&pin_at([0.0; 3]));
        let home = |base: [f64; 3]| [("solid.move".to_string(), json!({"bodies": ["Pin"], "translate": [-base[0], -base[1], -base[2]]}))];
        let built = |base: [f64; 3]| MovePreview::default().compute(&pin_at(base), &home(base), c).expect("taken here").expect("built");
        for base in [[LAYER_REACH, 0.0, 0.0], [-LAYER_REACH, 0.0, 0.0], [0.0, LAYER_REACH, 0.0], [0.0, 0.0, LAYER_REACH], [0.0, -1.0e6, 2.0e5]] {
            let far = built(base);
            assert!(far.layer.is_none() && !far.scene.tris.is_empty() && !far.scene.ghost.is_empty(), "{base:?}: built where it lands");
            // Moved home in double precision, then rounded there: the pin is drawn within its own
            // 12 x 12 x 25 mm at the origin, to a thousandth.
            let mut drawn = Aabb3::EMPTY;
            positions(&far.scene.tris).iter().for_each(|p| drawn.add(*p));
            let (low, high) = (drawn.min, drawn.max);
            assert!(low.x >= -6.001 && low.y >= -6.001 && high.x <= 6.001 && high.y <= 6.001, "{base:?}: drawn from {low:?} to {high:?}");
            assert!(low.z.abs() < 1e-3 && (high.z - 25.0).abs() < 1e-3, "{base:?}: drawn from {low:?} to {high:?}");
        }
        for base in [[LAYER_REACH - 7.0, 0.0, 0.0], [7.0 - LAYER_REACH, 0.0, 0.0], [0.0, 0.0, LAYER_REACH - 26.0]] {
            assert!(built(base).layer.is_some(), "{base:?}: within reach");
        }
    }

    /// What the preview cannot take is refused on a GPU as without one, before a layer is thought
    /// of: a body that is not there, a value that does not evaluate, no bodies, a turn about no
    /// axis, a component not copied, a matrix. A move too far for the GPU's numbers is built
    /// where it lands as before, never handed over as a motion that is not finite.
    #[test]
    fn what_it_cannot_take_makes_no_layer_on_a_gpu() {
        let gpu = on_gpu(app());
        let c = colors(&gpu);
        let mut pv = MovePreview::default();
        for p in [
            json!({"bodies": ["Nope"], "translate": [1, 0, 0]}),
            json!({"bodies": ["Plate"], "translate": ["width + ?", 0, 0]}),
            json!({"bodies": [], "translate": [1, 0, 0]}),
            json!({"bodies": ["Plate"], "axis": [0, 0, 0], "angle": "90 deg"}),
            json!({"bodies": ["Plate"], "occurrences": [[1]], "translate": [1, 0, 0]}),
            json!({"bodies": ["Plate"], "matrix": [0, -1, 0, 30, 1, 0, 0, 0, 0, 0, 1, 0]}),
        ] {
            assert!(pv.compute(&gpu, &[("solid.move".to_string(), p.clone())], c).is_none(), "{p}: left to the scratch design");
        }
        for p in [
            json!({"bodies": ["Plate"], "translate": [1e308, 1e308, f64::MAX]}),
            json!({"bodies": ["Plate"], "translate": [0, -1e39, 0]}),
            json!({"bodies": ["Plate"], "origin": [1e200, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}),
        ] {
            let far = pv.compute(&gpu, &[("solid.move".to_string(), p.clone())], c).expect("taken here").expect("built");
            assert!(far.layer.is_none() && !far.scene.tris.is_empty(), "{p}: built where it lands");
        }
        // The largest move the GPU's numbers hold is still a layer.
        let most = json!({"bodies": ["Plate"], "translate": [1e38, 0, 0]});
        let layer = pv.compute(&gpu, &[("solid.move".to_string(), most)], c).expect("taken here").expect("built").layer.expect("a layer");
        assert!(layer.motion.iter().flatten().all(|v| (*v as f32).is_finite()));
        assert!(pv.compute(&gpu, &[("solid.move".to_string(), json!({"bodies": ["Nope"], "translate": [1, 0, 0]}))], c).is_none());
        assert!(is_move(&[("solid.move".to_string(), json!({}))]));
        assert!(is_move(&[("timeline.redefine".to_string(), json!({"command": "solid.move"}))]));
        assert!(!is_move(&[("timeline.redefine".to_string(), json!({"command": "solid.fillet"}))]));
        assert!(!is_move(&[]) && !is_move(&[("solid.extrude".to_string(), json!({}))]));
        let two = [("solid.move".to_string(), json!({})), ("solid.move".to_string(), json!({}))];
        assert!(!is_move(&two), "one command only");
    }

    /// The layer looks as the bodies built where they land did: the same picture, but for the odd
    /// pixel on an outline (the GPU moves single-precision points). Skipped without a GPU
    /// adapter.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_move_drawn_as_a_layer_looks_as_it_did_built_where_it_lands() {
        const SIZE: u32 = 192;
        let (mut plain, gpu) = (plate_and_pin(), on_gpu(plate_and_pin()));
        let c = colors(&plain);
        let cmds = turn_and_move();
        plain.fit_view();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE as f32, SIZE as f32));
        let proj = crate::viewport::projection(&plain, rect);
        let e = proj.cam.eye().to_f32();
        let eye = [e[0], e[1], e[2], if proj.cam.fov > 0.0 { 1.0 } else { 0.0 }];
        let render = |preview: GpuScene, moving: Option<(GpuScene, [[f32; 4]; 4])>| {
            crate::gpu::render_offscreen_preview(GpuScene::default(), preview, moving, proj.vp.to_f32(), proj.cam.back().to_f32(), eye, SIZE)
        };
        let built = MovePreview::default().compute(&plain, &cmds, c).unwrap().unwrap();
        let layer = MovePreview::default().compute(&gpu, &cmds, c).unwrap().unwrap().layer.expect("a layer");
        let (still, moving) = layer.scenes.expect("its scenes");
        let transform: [[f32; 4]; 4] = std::array::from_fn(|col| std::array::from_fn(|row| layer.motion[col][row] as f32));
        let (Some(none), Some(landed), Some(layered)) =
            (render(GpuScene::default(), None), render(built.scene, None), render(still, Some((moving, transform))))
        else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let differ = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
        let drawn = differ(&none, &landed);
        assert!(drawn > 500, "the preview draws the moved bodies and their ghost: {drawn} pixels");
        let off = differ(&landed, &layered);
        assert!(off * 50 < drawn, "{off} of the {drawn} pixels the preview draws differ as a layer");
    }

    /// A move's preview is the body's own triangles moved as the Move feature moves the body:
    /// no scratch design, the original hidden (replaced), and where it lands is where the
    /// feature puts it.
    #[test]
    fn a_move_is_previewed_from_the_bodys_own_triangles() {
        let app = app();
        let c = colors(&app);
        let mut pv = MovePreview::default();
        let cmds =
            [("solid.move".to_string(), json!({"bodies": ["Plate"], "translate": ["30 mm", "0 mm", "0 mm"], "axis": [0, 0, 1], "angle": "90 deg"}))];
        let built = pv.compute(&app, &cmds, c).expect("taken here").expect("built");
        assert_eq!(built.replaced, vec!["Plate".to_string()]);
        // The Move feature on the same body: the preview's extent is the moved body's.
        let mut s = app.session.scratch();
        s.execute("solid.move", &cmds[0].1).unwrap();
        let moved = crate::open_meshing::session_world(&s).body("Plate").unwrap().mesh().bounds();
        assert!(near(built.bounds.min, moved.min) && near(built.bounds.max, moved.max), "{:?} vs {moved:?}", built.bounds);
        // A copy keeps the original shown.
        let copy = [("solid.move".to_string(), json!({"bodies": ["Plate"], "translate": [0, 0, 10], "copy": true}))];
        assert!(pv.compute(&app, &copy, c).unwrap().unwrap().replaced.is_empty());
    }

    /// What moves keeps its look: the preview draws a body in its own colour and a face in the
    /// colour of its own look, never in a preview tint. It is outlined in the selection colours,
    /// as the view outlines it before it moves, built where it lands and as a layer alike.
    #[test]
    fn a_moved_body_keeps_its_look_and_is_outlined_as_picked() {
        let mut app = plate_and_pin();
        app.run("appearance.assign", json!({"bodies": ["Plate"], "color": "#3fa66a"})).unwrap();
        app.run("appearance.assign", json!({"faces": [[45.0, 10.0, 25.0]], "body": "Pin", "color": "#d9483b"})).unwrap();
        let t = solidcraft_theme::Tokens::get();
        let cmds = [("solid.move".to_string(), json!({"bodies": ["Plate", "Pin"], "translate": ["30 mm", "0 mm", "0 mm"]}))];
        let check = |palette: &[[u8; 4]], how: &str| {
            for (rgba, what) in [
                ([0x3f, 0xa6, 0x6a, 255], "Plate's own colour"),
                ([0xd9, 0x48, 0x3b, 255], "the coloured face"),
                (crate::viewport::c4(t.sel_edge), "the selection outline"),
                (crate::viewport::c4(t.sel_edge_rim), "the selection outline's halo"),
            ] {
                assert!(palette.contains(&rgba), "{how}: {what} {rgba:?} is drawn");
            }
        };
        let plain = colors(&app);
        let built = MovePreview::default().compute(&app, &cmds, plain).expect("taken here").expect("built");
        check(built.scene.palette.entries(), "built where it lands");
        let gpu = on_gpu(app);
        let layer = MovePreview::default().compute(&gpu, &cmds, plain).expect("taken here").expect("built").layer.expect("a layer");
        let (_, moving) = layer.scenes.expect("its scenes");
        check(moving.palette.entries(), "a layer");
    }

    /// In wireframe what moves is drawn by its edges alone, with no faces and no ghost, built
    /// where it lands and as a layer alike, and its extent is the same.
    #[test]
    fn a_move_in_wireframe_is_previewed_by_edges_alone() {
        let cmds = turn_and_move();
        let shaded = MovePreview::default().compute(&plate_and_pin(), &cmds, colors(&plate_and_pin())).unwrap().unwrap();
        let mut app = plate_and_pin();
        app.ui.visual_style = 2;
        let wire = crate::preview::colors(&app);
        let built = MovePreview::default().compute(&app, &cmds, wire).unwrap().unwrap();
        assert!(built.scene.tris.is_empty() && built.scene.ghost.is_empty() && !built.scene.lines.is_empty());
        assert!(near(built.bounds.min, shaded.bounds.min) && near(built.bounds.max, shaded.bounds.max));
        let wired = MovePreview::default().compute(&on_gpu(app), &cmds, wire).unwrap().unwrap();
        assert!(near(wired.bounds.min, shaded.bounds.min) && near(wired.bounds.max, shaded.bounds.max));
        let (still, moving) = wired.layer.expect("a layer").scenes.expect("its scenes");
        assert!(moving.tris.is_empty() && still.ghost.is_empty() && !moving.lines.is_empty());
    }

    /// A sphere has no edge to draw: in wireframe it keeps its faces while it moves, so it never
    /// vanishes, built where it lands and as a layer alike.
    #[test]
    fn a_moved_sphere_shows_in_wireframe() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.sphere", &json!({"radius": 8, "body_name": "Ball"})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        app.ui.visual_style = 2;
        let wire = crate::preview::colors(&app);
        let cmds = [("solid.move".to_string(), json!({"bodies": ["Ball"], "translate": ["12 mm", "0 mm", "0 mm"]}))];
        let built = MovePreview::default().compute(&app, &cmds, wire).unwrap().unwrap();
        assert!(!built.scene.tris.is_empty() && built.scene.ghost.is_empty());
        let layer = MovePreview::default().compute(&on_gpu(app), &cmds, wire).unwrap().unwrap().layer.expect("a layer");
        let (still, moving) = layer.scenes.expect("its scenes");
        assert!(!moving.tris.is_empty() && still.ghost.is_empty());
    }

    /// The outline of what moves shows its hidden edges dimmed only with Preferences' Show
    /// hidden edges of selected bodies on, as a selected body's do.
    #[test]
    fn a_moved_bodys_hidden_edges_follow_the_preference() {
        let mut app = app();
        let cmds = [("solid.move".to_string(), json!({"bodies": ["Plate"], "translate": ["30 mm", "0 mm", "0 mm"]}))];
        let mut pv = MovePreview::default();
        for on in [false, true] {
            app.preferences.show_selected_hidden_edges = on;
            let built = pv.compute(&app, &cmds, colors(&app)).expect("taken here").expect("built");
            assert_eq!(!built.scene.merged().hidden.is_empty(), on, "hidden edges drawn: {on}");
        }
    }

    /// A turn about a given origin is drawn about that point: the Move dialog names its pivot as
    /// `origin` and leaves `translate` alone, so a preview about the world origin drew the body
    /// far from where it lands. Checked at the root and on a body in a turned, placed component,
    /// where a given origin is in the world too.
    #[test]
    fn a_turn_about_a_given_origin_is_previewed_where_the_move_puts_it() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "corner": [100, 0, 0], "body_name": "Plate"})).unwrap();
        let made = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 15, "body_name": "Peg"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "30 deg", "translate": [-80, 20, 20]})).unwrap();
        let peg = s.occurrence_bodies(&[occurrence], true).unwrap()[0].clone();
        let app = SolveApp::new(s, Services::default());
        for body in ["Plate".to_string(), peg] {
            let p =
                json!({"bodies": [body], "origin": ["120 mm", "15 mm", "10 mm"], "axis": [1, 0, 0], "angle": "25 deg", "translate": ["5 mm", 0, 0]});
            let built =
                MovePreview::default().compute(&app, &[("solid.move".to_string(), p.clone())], colors(&app)).expect("taken here").expect("built");
            let mut s = app.session.scratch();
            s.execute("solid.move", &p).unwrap();
            let moved = s.world_state().unwrap().body(&body).unwrap().mesh().bounds();
            assert!(built.bounds.min.dist(moved.min) < 1e-6 && built.bounds.max.dist(moved.max) < 1e-6, "{body}: {:?} vs {moved:?}", built.bounds);
        }
    }

    /// A body in a turned, placed component turns about its component's origin, not the world's:
    /// previewed about the world's, it was drawn far from where the feature puts it.
    #[test]
    fn a_placed_body_is_previewed_where_the_feature_puts_it() {
        let mut s = solidcraft_engine_app::session();
        s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "30 deg", "translate": [130, 20, 20]})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let app = SolveApp::new(s, Services::default());
        let cmds =
            [("solid.move".to_string(), json!({"bodies": ["Body1"], "translate": ["10 mm", "-5 mm", "0 mm"], "axis": [1, 0, 0], "angle": "25 deg"}))];
        let built = MovePreview::default().compute(&app, &cmds, colors(&app)).expect("taken here").expect("built");
        let mut s = app.session.scratch();
        s.execute("solid.move", &cmds[0].1).unwrap();
        let moved = s.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
        assert!(built.bounds.min.dist(moved.min) < 1e-6 && built.bounds.max.dist(moved.max) < 1e-6, "{:?} vs {moved:?}", built.bounds);
    }

    /// Anything it can't take is left to the scratch-design preview.
    #[test]
    fn what_it_cannot_take_goes_to_the_full_preview() {
        let app = app();
        let c = colors(&app);
        let mut pv = MovePreview::default();
        for p in [
            json!({"bodies": ["Nope"], "translate": [1, 0, 0]}),
            json!({"bodies": ["Plate"], "translate": ["width + ?", 0, 0]}),
            json!({"bodies": ["Plate"], "translate": [1, 0]}),
            json!({"bodies": [], "translate": [1, 0, 0]}),
            json!({"bodies": ["Plate"], "angle": "90 deg", "origin": ["width + ?", 0, 0]}),
            json!({"bodies": ["Plate"], "angle": "90 deg", "origin": [1, 0]}),
            json!({"bodies": ["Plate"], "angle": "90 deg", "origin": "here"}),
            json!({"bodies": ["Plate"], "matrix": [0, -1, 0, 30, 1, 0, 0, 0, 0, 0, 1, 0]}),
        ] {
            assert!(pv.compute(&app, &[("solid.move".to_string(), p.clone())], c).is_none(), "{p}");
        }
        assert!(pv.compute(&app, &[("solid.extrude".to_string(), json!({}))], c).is_none());
    }

    /// A copy of a component is drawn where the copy lands: the component's bodies moved, the
    /// component itself left where it was, so the preview is not the scratch design's.
    #[test]
    fn a_component_copy_is_previewed_where_the_copy_lands() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "body_name": "Plate"})).unwrap();
        let made = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 15, "body_name": "Peg"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        let app = SolveApp::new(s, Services::default());
        let c = colors(&app);
        let mut pv = MovePreview::default();
        // The component's box is 0..20 along X; the copy lands 50 mm along.
        let copy = [("solid.move".to_string(), json!({"bodies": [], "occurrences": [[occurrence]], "copy": true, "translate": [50, 0, 0]}))];
        let built = pv.compute(&app, &copy, c).expect("taken here").expect("built");
        assert!(built.replaced.is_empty(), "a copy keeps the original shown");
        assert!(near(Vec3::new(built.bounds.min.x, 0.0, 0.0), Vec3::new(50.0, 0.0, 0.0)), "{:?}", built.bounds);
        assert!(near(Vec3::new(built.bounds.max.x, 0.0, 0.0), Vec3::new(70.0, 0.0, 0.0)), "{:?}", built.bounds);
        // With bodies listed too, the component's copy is drawn alongside the body's: the
        // component's box is 15 mm tall, the Plate 5 mm, so the height shows it is there.
        let mixed = [("solid.move".to_string(), json!({"bodies": ["Plate"], "occurrences": [[occurrence]], "copy": true, "translate": [50, 0, 0]}))];
        let built = pv.compute(&app, &mixed, c).expect("taken here").expect("built");
        assert!(near(Vec3::new(built.bounds.min.x, 0.0, 0.0), Vec3::new(50.0, 0.0, 0.0)), "{:?}", built.bounds);
        assert!(near(Vec3::new(0.0, 0.0, built.bounds.max.z), Vec3::new(0.0, 0.0, 15.0)), "{:?}", built.bounds);
    }

    /// A turned copy of a placed component turns about the world origin, as `occurrence.move`
    /// turns it, not about the origin of the component's frame as a body of it would.
    #[test]
    fn a_turned_component_copy_is_previewed_where_the_copy_lands() {
        let mut s = solidcraft_engine_app::session();
        let made = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 15, "body_name": "Peg"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence": occurrence, "translate": [100, 0, 0]})).unwrap();
        let app = SolveApp::new(s, Services::default());
        let p = json!({"bodies": [], "occurrences": [[occurrence]], "copy": true, "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"});
        let built = MovePreview::default().compute(&app, &[("solid.move".to_string(), p.clone())], colors(&app)).expect("taken here").expect("built");
        let mut s = app.session.scratch();
        let copy = s.execute("solid.move", &p).unwrap()["occurrences"][0].as_u64().unwrap();
        let mut landed = Aabb3::EMPTY;
        for name in s.occurrence_bodies(&[copy], true).unwrap() {
            landed = landed.union(&s.world_state().unwrap().body(&name).unwrap().mesh().bounds());
        }
        assert!(built.bounds.min.dist(landed.min) < 1e-6 && built.bounds.max.dist(landed.max) < 1e-6, "{:?} vs {landed:?}", built.bounds);
    }

    /// Bodies in differently turned frames move apart in the world (`frames::split_move`), each by
    /// the world vector: drawn with the first body's frame, the other moved along its own axes.
    #[test]
    fn bodies_in_differently_turned_frames_are_previewed_where_the_move_puts_them() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "body_name": "Plate"})).unwrap();
        let made = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 15, "body_name": "Peg"})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg", "translate": [100, 0, 0]})).unwrap();
        let peg = s.occurrence_bodies(&[occurrence], true).unwrap()[0].clone();
        let app = SolveApp::new(s, Services::default());
        let p = json!({"bodies": ["Plate", peg], "translate": [30, 0, 0]});
        let built = MovePreview::default().compute(&app, &[("solid.move".to_string(), p.clone())], colors(&app)).expect("taken here").expect("built");
        let mut s = app.session.scratch();
        s.execute("solid.move", &p).unwrap();
        let st = s.world_state().unwrap();
        let moved = st.body("Plate").unwrap().mesh().bounds().union(&st.body(&peg).unwrap().mesh().bounds());
        assert!(built.bounds.min.dist(moved.min) < 1e-6 && built.bounds.max.dist(moved.max) < 1e-6, "{:?} vs {moved:?}", built.bounds);
    }

    /// A T joint's stem welded to its plate with a fillet, its bead built.
    fn welded_tee() -> SolveApp {
        let mut s = solidcraft_engine::Session::default();
        s.execute("solid.box", &json!({"length":200,"width":60,"height":8,"corner":[-100,-30,-8],"operation":"new","body_name":"Plate"})).unwrap();
        s.execute("solid.box", &json!({"length":100,"width":8,"height":40,"corner":[-50,-4,0],"operation":"new","body_name":"Stem"})).unwrap();
        let state = s.world_state().unwrap();
        let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
            let body = &state.body(name).unwrap().body;
            let index = (0..body.face_count())
                .find(|&f| body.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .unwrap();
            json!({"face":p,"body":name,"index":index})
        };
        let line = [face("Plate", [0.0, 0.0, 1.0], [0.0, -20.0, 0.0]), face("Stem", [0.0, -1.0, 0.0], [0.0, -4.0, 20.0])];
        s.execute("weld.create", &json!({"weld_type":"fillet","process":"135","size":{"a":4},"picks":{"line":line}})).unwrap();
        let _ = s.with_weld_beads(s.world_state().unwrap());
        let mut app = SolveApp::new(s, Services::default());
        app.set_origin_shown(false);
        app
    }

    /// W532: a moved part's weld bead keeps its process's texture, every face of it as where it
    /// stands, built where it lands and as a layer; not with the preference off.
    #[test]
    fn a_moved_weld_bead_keeps_its_process_s_texture() {
        let cmds = [("solid.move".to_string(), json!({"bodies": ["Stem"], "translate": [0, 0, 5]}))];
        let textured = |scene: &GpuScene| scene.palette.materials().iter().filter(|m| m.strip.is_some()).count();
        let (mut plain, gpu) = (welded_tee(), on_gpu(welded_tee()));
        let c = colors(&plain);
        let carried = plain.session.welds_carried_by(&plain.session.world_state().unwrap(), &["Stem".to_string()]);
        let faces: usize = carried[0].beads.iter().map(|b| b.body.face_count()).sum();
        assert!(faces > 0);
        let mut pv = MovePreview::default();
        assert_eq!(textured(&pv.compute(&plain, &cmds, c).unwrap().unwrap().scene), faces);
        let (_, moving) = MovePreview::default().compute(&gpu, &cmds, c).unwrap().unwrap().layer.unwrap().scenes.unwrap();
        assert_eq!(textured(&moving), faces, "as a layer");
        plain.preferences.process_textures = false;
        assert_eq!(textured(&pv.compute(&plain, &cmds, c).unwrap().unwrap().scene), 0, "the switch is off");
    }

    /// Weld playground 4f: a moved part's weld goes with it, its bead left out where it stood. The
    /// part welded to it moves too (#24180 W85), so no move opens the joint's gap: the layer stays
    /// as built however far it goes. A bead carried off a part left standing turns red past its gap
    /// tolerance.
    #[test]
    fn a_moved_parts_weld_goes_with_it_and_turns_red_past_its_gap_tolerance() {
        let lift = |z: f64| [("solid.move".to_string(), json!({"bodies": ["Stem"], "translate": [0, 0, z]}))];
        let plain = welded_tee();
        let c = colors(&plain);
        let built = MovePreview::default().compute(&plain, &lift(0.2), c).unwrap().unwrap();
        assert!(built.replaced.len() > 2 && built.replaced[..2] == ["Stem", "Plate"], "the plate and the bead go too: {:?}", built.replaced);
        let bare = MovePreview::default().compute(&plate_and_pin(), &[("solid.move".to_string(), json!({"bodies": ["Pin"]}))], c);
        assert!(bare.unwrap().unwrap().replaced == ["Pin"], "no weld, nothing else left out");
        let gpu = on_gpu(welded_tee());
        let mut pv = MovePreview::default();
        let key = |pv: &mut MovePreview, z: f64| pv.compute(&gpu, &lift(z), c).unwrap().unwrap().layer.unwrap().key;
        let (near, far) = (key(&mut pv, 0.2), key(&mut pv, 5.0));
        assert_eq!(near, far, "welded parts move as one: the bead fits and nothing is built again");
        let carried = plain.session.welds_carried_by(&plain.session.world_state().unwrap(), &["Stem".to_string()]);
        let fits = |z: f64| carried[0].fits(&rigid(Vec3::new(0.0, 0.0, z), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(fits(0.2) && fits(0.3), "within ISO 5817 level C (1.3 mm)");
        assert!(!fits(5.0), "5 mm off a plate left standing the bead is drawn red");
        assert_ne!(layer_key(1, c, false, &[true]), layer_key(1, c, false, &[false]), "which draws the layer again");
        // A bead whose stem alone is moved (Align's eased move draws the bodies it is given, no others)
        // is drawn again once its gap is past the tolerance.
        let stem = ["Stem".to_string()];
        let key = |pv: &mut MovePreview, z: f64| {
            let up = rigid(Vec3::new(0.0, 0.0, z), Vec3::ZERO, Vec3::Z, 0.0);
            pv.compute_world(&gpu, &stem, up, c).unwrap().unwrap().layer.unwrap().key
        };
        let (fits, fits_too, red) = (key(&mut pv, 0.2), key(&mut pv, 0.3), key(&mut pv, 5.0));
        assert_eq!(fits, fits_too, "within ISO 5817 level C (1.3 mm) nothing is built again");
        assert_ne!(fits, red, "5 mm off the plate the bead is drawn red");
        let copy = [("solid.move".to_string(), json!({"bodies": ["Stem"], "translate": [0, 0, 5], "copy": true}))];
        assert!(MovePreview::default().compute(&plain, &copy, c).unwrap().unwrap().replaced.is_empty(), "a copy carries no weld");
    }
}
