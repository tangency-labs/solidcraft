//! Product extraction shares evaluated placement and appearance resolution, not viewport policy.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, Weak};

use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_kernel::history::FaceOrigin;

use crate::geom::{Aabb3, Mesh};
use crate::render::{FaceAppearance, ProductMesh, ProductScene};
use crate::{EngineError, Result, Session};
use solidcraft_geom::MeshGeom;

pub const MAX_PRODUCT_BODIES: usize = solidcraft_render::job::MAX_CPU_BODIES;

/// The shown welds' beads as the design view draws them: no bodies of the model, for pictures only.
/// Equal, and hashed alike, while they are the same beads in the same colours (they are held, so
/// no other mesh can take the place of one of theirs).
#[derive(Clone, Default)]
pub struct ShownBeads(Vec<ModelBody>);

impl ShownBeads {
    /// The beads on `world` as they are there. Those to be built again are built first, and waited for
    /// ([`Session::with_weld_beads_soon`]): built in place they would hold what the window thread asks
    /// for at every frame, which a render's preparation shares with it.
    pub fn of(s: &Session, world: Arc<ModelState>) -> Self {
        // (one turn for a build that runs already, one for what it leaves to be built)
        for _ in 0..2 {
            let _ = s.with_weld_beads_soon(world.clone());
            while s.weld_beads_building() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        Self::after(s, world.bodies.len(), &s.with_weld_beads(world))
    }

    /// [`ShownBeads::of`] for the window thread ([`Session::with_weld_beads_soon`]).
    pub fn of_soon(s: &Session, world: Arc<ModelState>) -> Self {
        Self::after(s, world.bodies.len(), &s.with_weld_beads_soon(world))
    }

    fn after(s: &Session, bodies: usize, drawn: &ModelState) -> Self {
        Self(drawn.bodies.iter().skip(bodies).filter(|b| s.body_visible(&b.name)).cloned().collect())
    }

    /// Take these beads out of `scene`, where they are the last meshes. Whether it had them.
    pub fn take_out(&self, scene: &mut ProductScene) -> bool {
        let parts = scene.meshes.len().saturating_sub(self.0.len());
        if self.0.is_empty() || !scene.meshes.iter().skip(parts).map(|m| &m.name).eq(self.0.iter().map(|b| &b.name)) {
            return false;
        }
        scene.meshes.truncate(parts);
        scene.bounds = scene.meshes.iter().fold(Aabb3::EMPTY, |bounds, m| bounds.union(&m.mesh.bounds()));
        true
    }

    /// [`ShownBeads::take_out`] when `scene` has more than `triangles` triangles or edges, or more than
    /// `bodies` bodies, with them: a design whose parts fit a picture is still drawn.
    pub(crate) fn take_out_over(&self, scene: &mut ProductScene, triangles: u64, bodies: usize) -> bool {
        let count: usize = scene.meshes.iter().map(|m| m.mesh.triangle_count()).sum();
        let edges: usize = scene.meshes.iter().map(|m| m.mesh.edges.len() + m.mesh.edge_faces.len()).sum();
        (count.max(edges) as u64 > triangles || scene.meshes.len() > bodies) && self.take_out(scene)
    }

    /// Whether `scene` was made without these beads, for want of room.
    pub fn missing_from(&self, scene: &ProductScene) -> bool {
        self.0.first().is_some_and(|bead| scene.meshes.iter().all(|m| m.name != bead.name))
    }

    /// Each bead's name, colour and mesh.
    fn seen(&self) -> impl Iterator<Item = (&str, Option<[u32; 3]>, usize)> {
        self.0.iter().map(|b| (b.name.as_str(), b.body.color().map(|c| c.map(f32::to_bits)), Arc::as_ptr(&b.mesh()) as usize))
    }
}

/// Shaded drawings choose parts by their world indices, independently of browser visibility.
/// Leave a failed part's slot empty so that later parts still get their own roles and colours.
/// The display reader reports a failure once per definition and never retries it on a frame.
pub(crate) fn for_drawing(s: &Session) -> Result<ProductScene> {
    extract_read(s, |_| true, |body| Ok(body.mesh()))
}

impl PartialEq for ShownBeads {
    fn eq(&self, other: &Self) -> bool {
        self.seen().eq(other.seen())
    }
}

impl Hash for ShownBeads {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for bead in self.seen() {
            bead.hash(state);
        }
    }
}

/// `mesh`, a bead's, as the design view draws it ([`solidcraft_doc::weld_contact::bead_mesh`]): made
/// once for each mesh, since the Render workspace may extract its scene at every frame.
fn bead_skin(mesh: &Arc<Mesh>) -> Arc<Mesh> {
    // (a weak hold keeps the address from being another mesh's)
    static SKINS: Mutex<Vec<(Weak<Mesh>, Arc<Mesh>)>> = Mutex::new(Vec::new());
    if let Ok(skins) = SKINS.lock()
        && let Some((_, skin)) = skins.iter().find(|(of, _)| std::ptr::eq(of.as_ptr(), Arc::as_ptr(mesh)))
    {
        return skin.clone();
    }
    let skin = Arc::new(solidcraft_doc::weld_contact::bead_mesh(mesh, true));
    if let Ok(mut skins) = SKINS.lock() {
        skins.retain(|(of, _)| of.strong_count() > 0);
        skins.push((Arc::downgrade(mesh), skin.clone()));
    }
    skin
}

/// Extract authoritative, visible geometry, with the shown welds' beads after the bodies: while the
/// window has them built again, those it draws until then, as this may be asked on its thread. Does
/// not settle a live gesture implicitly.
/// `render.scene` is the explicit model-reading command for that boundary.
pub fn extract(s: &Session) -> Result<ProductScene> {
    settled(s)?;
    let world = s.world_state()?;
    let beads = if s.weld_beads_building() { ShownBeads::of_soon(s, world) } else { ShownBeads::of(s, world) };
    extract_with(s, &beads)
}

/// [`extract`] with `beads` as the welds', or with none where they are more bodies than a scene may have
/// ([`ShownBeads::missing_from`]).
pub fn extract_with(s: &Session, beads: &ShownBeads) -> Result<ProductScene> {
    let mut scene = extract_where(s, |b| s.body_visible(&b.name))?;
    if scene.meshes.len().saturating_add(beads.0.len()) > MAX_PRODUCT_BODIES {
        return Ok(scene);
    }
    for bead in &beads.0 {
        add(s, &mut scene, bead, None, bead_skin(&crate::view::picture_mesh(bead)?))?;
    }
    Ok(scene)
}

fn settled(s: &Session) -> Result<()> {
    if s.model.is_stale() {
        return Err(EngineError::Other("render scene is stale; finish the modelling gesture before previewing".into()));
    }
    Ok(())
}

/// [`extract`] for the bodies `keep` picks, whatever the browser shows: a drawing view draws every
/// body the design places. No welds' beads: they are no bodies.
pub fn extract_where(s: &Session, keep: impl Fn(&ModelBody) -> bool) -> Result<ProductScene> {
    extract_read(s, keep, crate::view::picture_mesh)
}

fn extract_read(s: &Session, keep: impl Fn(&ModelBody) -> bool, read: impl Fn(&ModelBody) -> Result<Arc<Mesh>>) -> Result<ProductScene> {
    settled(s)?;
    let world = s.world_state()?;
    extract_bodies(s, &world, None, keep, read)
}

/// A section keeps the original placement indices but a Boolean can split and
/// renumber its faces. Resolve picks on the original, including points in the
/// discarded half. Only faces traced back to the model inherit its overrides.
fn face_looks(s: &Session, body: &ModelBody, original: Option<&ModelBody>) -> Vec<(usize, solidcraft_doc::appearance::Look)> {
    let Some(original) = original.filter(|b| b.name == body.name) else {
        return s.doc.face_colors(body);
    };
    if original.body.same(&body.body) {
        return s.doc.face_colors(original);
    }
    let Some(history) = body.body.history().filter(|h| h.operands == 2) else {
        return s.doc.face_colors(body);
    };
    let looks: std::collections::BTreeMap<_, _> = s.doc.face_colors(original).into_iter().collect();
    if looks.is_empty() {
        return Vec::new();
    }
    history
        .faces
        .iter()
        .enumerate()
        .filter_map(|(index, face)| {
            let mut origins = face.origins.iter().filter_map(|origin| match origin {
                FaceOrigin::Face { operand: 0, face } => Some(face),
                _ => None,
            });
            let look = looks.get(origins.next()?)?;
            // A merged face with incompatible looks has no single inherited colour.
            origins.all(|from| looks.get(from) == Some(look)).then(|| (index, look.clone()))
        })
        .collect()
}

/// A drawing section supplies its cut bodies in world order and the original
/// state they were cut from. All other products use their own face topology.
pub(crate) fn extract_state(s: &Session, world: &ModelState, original: Option<&ModelState>) -> Result<ProductScene> {
    extract_bodies(s, world, original, |_| true, |body| Ok(body.mesh()))
}

fn extract_bodies(
    s: &Session,
    world: &ModelState,
    original: Option<&ModelState>,
    keep: impl Fn(&ModelBody) -> bool,
    read: impl Fn(&ModelBody) -> Result<Arc<Mesh>>,
) -> Result<ProductScene> {
    settled(s)?;
    let mut scene = ProductScene { meshes: Vec::new(), bounds: Aabb3::EMPTY };
    for (index, body) in world.bodies.iter().enumerate().filter(|(_, b)| keep(b)) {
        if scene.meshes.len() >= MAX_PRODUCT_BODIES {
            return Err(EngineError::Other("render scene exceeds 262144 bodies".into()));
        }
        let mesh = read(body)?;
        add(s, &mut scene, body, original.and_then(|state| state.bodies.get(index)), mesh)?;
    }
    Ok(scene)
}

/// Add `body` to `scene`, drawn as `mesh`, in the looks the design gives it: those of `original`,
/// where it is cut from that ([`face_looks`]).
fn add(s: &Session, scene: &mut ProductScene, body: &ModelBody, original: Option<&ModelBody>, mesh: Arc<Mesh>) -> Result<()> {
    if scene.meshes.len() >= MAX_PRODUCT_BODIES {
        return Err(EngineError::Other("render scene exceeds 262144 bodies".into()));
    }
    scene.bounds = scene.bounds.union(&mesh.bounds());
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let color = s.doc.body_color(body).map(|c| c.map(to8)).unwrap_or([176, 186, 198]);
    let faces = face_looks(s, body, original)
        .into_iter()
        .map(|(face, look)| {
            Ok(FaceAppearance {
                face: u32::try_from(face).map_err(|_| EngineError::Other("render face index exceeds the mesh contract".into()))?,
                color: look.color,
                opacity: look.opacity.clamp(0.0, 1.0),
                surface: look.opaque_surface().map_err(|e| EngineError::Other(e.to_string()))?,
                transmission: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let surface = s.doc.model_body_look(body).map(|l| l.opaque_surface()).transpose().map_err(|e| EngineError::Other(e.to_string()))?.flatten();
    scene.meshes.try_reserve(1).map_err(|_| EngineError::Other("could not reserve captured render bodies".into()))?;
    scene.meshes.push(ProductMesh {
        name: body.name.clone(),
        mesh,
        color,
        opacity: s.doc.model_body_opacity(body).clamp(0.0, 1.0),
        surface,
        transmission: None,
        faces,
    });
    Ok(())
}

/// For each of `scene`'s meshes, the shared mesh it is drawn from and the placement that moves
/// it there (column-major, as the document's placements): a part placed by several occurrences
/// is the same definition mesh moved, and any other body is its own mesh, unmoved. A renderer
/// that draws one copy of the triangles at many placements can use it; the scene's own
/// world-space meshes stay authoritative. `None` for a mesh that is not, or no longer, the
/// body's mesh.
pub fn placements(s: &Session, scene: &ProductScene) -> Vec<Option<(Arc<Mesh>, crate::doc::Mat)>> {
    // A model that cannot be placed has no bodies whose meshes the scene could share.
    let Ok(world) = s.world_state() else {
        return scene.meshes.iter().map(|_| None).collect();
    };
    let bodies: std::collections::HashMap<&str, &crate::doc::ModelBody> = world.bodies.iter().map(|b| (b.name.as_str(), b)).collect();
    scene
        .meshes
        .iter()
        .map(|m| {
            let body = bodies.get(m.name.as_str())?;
            // Only the mesh this body has (made once and kept): a scene from another state
            // names other meshes.
            if !body.cached_mesh().is_some_and(|mesh| Arc::ptr_eq(&mesh, &m.mesh)) {
                return None;
            }
            Some(body.mesh_in_place())
        })
        .collect()
}

/// The picture a scene is meshed for: its camera, its size in pixels and the most triangles the
/// whole scene may have in it.
#[derive(Clone, Copy, Debug)]
pub struct Picture {
    pub camera: solidcraft_viewport::Camera,
    pub width: u32,
    pub height: u32,
    pub max_triangles: usize,
}

/// `scene` with the bodies whose facets would show in `picture` meshed finer (#39249). A body's
/// own mesh follows its curves to a thousandth of its size, so on a long body a small curved
/// section comes out as straight pieces; the viewport draws such a body finer as it comes near, and
/// so does this, to [`display_quality::PICTURE_PX`] where the body is nearest the camera.
///
/// The bodies with the largest error go first, each as fine as leaves the scene within
/// `max_triangles`. A body keeps the mesh it has when `keep` names its index, when it is flat, a
/// mesh, out of the picture or fine enough, or when it cannot be planned finer. `None`: they all do.
///
/// [`display_quality::PICTURE_PX`]: crate::doc::display_quality::PICTURE_PX
pub fn refined_for_picture(
    s: &Session,
    scene: &ProductScene,
    picture: &Picture,
    keep: impl Fn(usize) -> bool,
    cancel: &solidcraft_render::job::CancelToken,
) -> Result<Option<ProductScene>> {
    use crate::doc::display_quality::{picture_growth, picture_refinement, picture_step};
    let world = s.world_state()?;
    let bodies: std::collections::HashMap<&str, &ModelBody> = world.bodies.iter().map(|b| (b.name.as_str(), b)).collect();
    let mut coarse = Vec::new();
    for (index, drawn) in scene.meshes.iter().enumerate() {
        let Some(&body) = bodies.get(drawn.name.as_str()) else { continue };
        // Only a body drawn from its own mesh: not a stage panel or a screen of the same name.
        let own = body.cached_mesh().is_some_and(|mesh| std::sync::Arc::ptr_eq(&mesh, &drawn.mesh));
        if !own || keep(index) || body.body.is_mesh() {
            continue;
        }
        let size = body.body.size();
        let px_per_mm = picture_scale(picture, &drawn.mesh.bounds());
        let step = picture_refinement(size, px_per_mm);
        if step > 0 && !is_flat(body) {
            coarse.push((size * px_per_mm, index, body, size, step));
        }
    }
    coarse.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut total: usize = scene.meshes.iter().map(|m| m.mesh.triangle_count()).sum();
    // The copies of a part share one refinement, made where the part is defined.
    let mut made = std::collections::HashMap::new();
    let mut refined: Option<ProductScene> = None;
    for (_, index, body, size, wanted) in coarse {
        let Some(own) = scene.meshes.get(index).map(|m| m.mesh.triangle_count()) else { continue };
        let left = picture.max_triangles.saturating_sub(total.saturating_sub(own));
        // A step whose triangles could pass the limit is not made.
        let mut step = wanted;
        while step > 0 && own as f64 * picture_growth(size, step) > left as f64 {
            step -= 1;
        }
        let definition = std::sync::Arc::as_ptr(&body.refinement_identity()) as *const () as usize;
        while step > 0 {
            cancel.check().map_err(crate::render_jobs::job_error)?;
            let (quality, k) = picture_step(step);
            let Some(source) = made.entry((definition, step)).or_insert_with(|| body.refined_source(quality, k)) else { break };
            let count = source.1.triangle_count();
            if count > left {
                step -= 1;
                continue;
            }
            // No more triangles than it had: as fine already, and it keeps its shared mesh.
            if count > own {
                let mesh = body.refined_mesh_in_place(&source.1);
                let scene = refined.get_or_insert_with(|| scene.clone());
                if let Some(drawn) = scene.meshes.get_mut(index) {
                    scene.bounds = scene.bounds.union(&mesh.bounds());
                    drawn.mesh = mesh;
                    total = total - own + count;
                }
            }
            break;
        }
    }
    Ok(refined)
}

/// Whether a body has no curve to mesh finer: straight edges and flat faces only. Its mesh does not
/// tell: a shallow arc on the outline of a flat sheet is one chord there.
fn is_flat(body: &ModelBody) -> bool {
    let body = &body.body;
    if !(0..body.face_count()).all(|face| body.planar_face(face).is_some()) {
        return false;
    }
    let query = solidcraft_kernel::query::Query::of(body);
    (0..body.edge_count()).all(|edge| query.edge_is_line(edge))
}

/// The pixels a millimetre takes in `picture` where the box `b` comes nearest its camera; 0 when no
/// part of the box is in the picture.
fn picture_scale(picture: &Picture, b: &Aabb3) -> f64 {
    let (w, h) = (f64::from(picture.width), f64::from(picture.height));
    let corners = [b.min.x, b.max.x]
        .into_iter()
        .flat_map(|x| [b.min.y, b.max.y].map(|y| (x, y)))
        .flat_map(|(x, y)| [b.min.z, b.max.z].map(|z| cad_values::Vec3::new(x, y, z)));
    let (mut left, mut right, mut top, mut bottom) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    let (mut ahead, mut behind, mut scale) = (false, false, 0.0_f64);
    for corner in corners {
        match picture.camera.to_screen(corner, w, h, 1.0) {
            Some((px, py, _)) => {
                ahead = true;
                (left, right) = (left.min(px), right.max(px));
                (top, bottom) = (top.min(py), bottom.max(py));
            }
            None => behind = true,
        }
        scale = scale.max(h / (2.0 * picture.camera.half_height_at(corner)));
    }
    // A box with corners behind the eye reaches past the camera, and its place in the picture is
    // not bounded by the corners in front of it.
    let shown = ahead && (behind || (left < w && right > 0.0 && top < h && bottom > 0.0));
    if shown { scale } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sel;
    use crate::render::*;
    use serde_json::json;
    use solidcraft_geom::Vec3Geom;
    use solidcraft_kernel::api::record::Vec3;
    use solidcraft_viewport::{Camera, UpAxis};

    /// A part placed twice is two product meshes moved from one shared mesh; a body of the root
    /// is its own mesh, unmoved, and a mesh from another state names nothing.
    #[test]
    fn placements_name_the_shared_mesh_of_placed_copies() {
        let mut s = Session::default();
        let part = s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
        s.execute("component.activate", &json!({"component":0})).unwrap();
        s.execute("occurrence.copy", &json!({"component":part["component"],"translate":[30,0,0]})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":part["occurrence"],"translate":[10,0,0]})).unwrap();
        s.execute("solid.box", &json!({"length":5,"width":5,"height":5,"corner":[0,40,0],"body_name":"Root"})).unwrap();
        let scene = extract(&s).unwrap();
        let placed = placements(&s, &scene);
        assert_eq!(placed.len(), scene.meshes.len());
        let copies: Vec<_> = scene.meshes.iter().zip(&placed).filter(|(m, _)| !m.name.starts_with("Root")).collect();
        assert_eq!(copies.len(), 2);
        let sources: Vec<_> = copies.iter().map(|(_, p)| p.as_ref().map(|(source, _)| source.clone()).expect("a placed copy")).collect();
        assert!(Arc::ptr_eq(&sources[0], &sources[1]), "both placements share one mesh");
        for (m, p) in &copies {
            let (source, transform) = p.as_ref().unwrap();
            let moved = crate::doc::apply_point(transform, source.positions[0]);
            assert!(moved.dist(m.mesh.positions[0]) < 1e-9, "the shared mesh moved is the product mesh");
        }
        let root = scene.meshes.iter().position(|m| m.name.starts_with("Root")).unwrap();
        let (own, unmoved) = placed[root].as_ref().unwrap();
        assert!(Arc::ptr_eq(own, &scene.meshes[root].mesh) && crate::doc::is_identity(unmoved), "a root body is its own mesh, unmoved");
        let mut other = scene.clone();
        other.meshes[0].mesh = Arc::new((*other.meshes[0].mesh).clone());
        assert!(placements(&s, &other)[0].is_none(), "another mesh under the same name");
    }

    /// A picture of a box and two copies of a ball: the balls are meshed finer from one refinement,
    /// the box keeps its very mesh, and the triangle limit, a body to keep and a camera turned away
    /// each leave the scene as it is.
    #[test]
    fn a_picture_refines_the_curved_bodies_it_shows_within_the_triangle_limit() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[-40,0,0],"body_name":"Block"})).unwrap();
        s.execute("solid.sphere", &json!({"radius":10,"body_name":"Ball"})).unwrap();
        s.execute("solid.pattern.rectangular", &json!({"bodies":["Ball"],"dir1":[1,0,0],"count1":2,"spacing1":30})).unwrap();
        let scene = extract(&s).unwrap();
        assert_eq!(scene.meshes.len(), 3);
        // 10000 px over 80 mm, 125 px/mm: a ball's chord, a thousandth of its box's 35 mm diagonal, is
        // 4.3 px.
        let camera = Camera { distance: 100.0, fov: 0.0, ..Default::default() };
        let picture = Picture { camera, width: 10_000, height: 10_000, max_triangles: 1_000_000 };
        let cancel = solidcraft_render::job::CancelToken::default();
        let refine = |picture: &Picture, keep: &dyn Fn(usize) -> bool| refined_for_picture(&s, &scene, picture, keep, &cancel).unwrap();
        let triangles = |scene: &ProductScene| scene.meshes.iter().map(|m| m.mesh.triangle_count()).sum::<usize>();
        let finer = refine(&picture, &|_| false).expect("the balls are meshed finer");
        for (before, after) in scene.meshes.iter().zip(&finer.meshes) {
            assert_eq!(before.name, after.name);
            if before.name == "Block" {
                assert!(Arc::ptr_eq(&before.mesh, &after.mesh), "a flat body keeps its mesh");
            } else {
                assert!(after.mesh.triangle_count() > before.mesh.triangle_count(), "{}", before.name);
                assert!(after.mesh.positions.len() == after.mesh.normals.len() && after.mesh.tri_face.len() == after.mesh.triangle_count());
            }
        }
        let limit = triangles(&finer) - 1;
        let bounded = refine(&Picture { max_triangles: limit, ..picture }, &|_| false);
        assert!(bounded.is_none_or(|scene| triangles(&scene) <= limit), "never past the limit");
        assert!(refine(&Picture { max_triangles: triangles(&scene), ..picture }, &|_| false).is_none(), "no triangle to spare");
        assert!(refine(&picture, &|_| true).is_none(), "every body is to be kept");
        let away = Camera { target: Vec3::new(0.0, 0.0, 1000.0), ..camera };
        assert!(refine(&Picture { camera: away, ..picture }, &|_| false).is_none(), "nothing is in the picture");
    }

    /// A ball that needs step 5 has 20 times its triangles there at most, as its chord is a
    /// twentieth: a limit of 24 times leaves room for it. Counted as double a step, 32 times, it was
    /// left at step 4.
    #[test]
    fn a_picture_takes_the_step_whose_triangles_fit_the_limit() {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"radius":10,"body_name":"Ball"})).unwrap();
        let scene = extract(&s).unwrap();
        let triangles = |scene: &ProductScene| scene.meshes.iter().map(|m| m.mesh.triangle_count()).sum::<usize>();
        // 20000 px over 80 mm, 250 px/mm: the ball's chord, a thousandth of its box's 34.6 mm
        // diagonal, is 8.7 px, 0.54 px at step 4 and 0.43 px at step 5.
        let camera = Camera { distance: 100.0, fov: 0.0, ..Default::default() };
        let picture = Picture { camera, width: 20_000, height: 20_000, max_triangles: 10_000_000 };
        let cancel = solidcraft_render::job::CancelToken::default();
        let refine = |picture: &Picture| refined_for_picture(&s, &scene, picture, |_| false, &cancel).unwrap().expect("the ball is meshed finer");
        let wanted = triangles(&refine(&picture));
        let limit = 24 * triangles(&scene);
        assert!(wanted <= limit, "{wanted} triangles wanted, {limit} allowed");
        assert_eq!(triangles(&refine(&Picture { max_triangles: limit, ..picture })), wanted);
    }

    /// A flat sheet whose top edge is an arc 0.3 mm high over 600 mm: within its mesh's 0.6 mm chord
    /// the arc is one straight piece, and 3 px off at 10 px/mm.
    #[test]
    fn a_picture_refines_a_flat_sheets_shallow_curved_edge() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY","name":"Outline"})).unwrap();
        s.execute("sketch.line", &json!({"points":[[300,0],[300,-20],[-300,-20],[-300,0]]})).unwrap();
        s.execute("sketch.arc.three_point", &json!({"start":[-300,0],"end":[300,0],"through":[0,0.3]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("surface.patch", &json!({"sketch":"Outline","body_name":"Sheet"})).unwrap();
        let scene = extract(&s).unwrap();
        assert_eq!(scene.meshes.len(), 1);
        let longest = |scene: &ProductScene| scene.meshes[0].mesh.edges.iter().map(Vec::len).max().unwrap();
        assert_eq!(longest(&scene), 2, "every edge is one straight piece");
        let camera = Camera { pitch: std::f64::consts::FRAC_PI_2, distance: 125.0, fov: 0.0, ..Default::default() };
        let picture = Picture { camera, width: 7_000, height: 1_000, max_triangles: 1_000_000 };
        let cancel = solidcraft_render::job::CancelToken::default();
        let finer = refined_for_picture(&s, &scene, &picture, |_| false, &cancel).unwrap().expect("the sheet is meshed finer");
        assert!(longest(&finer) > 2, "the arc is drawn as one");
    }

    #[test]
    fn product_scene_keeps_placed_appearances_and_meshes_without_design_overlays() {
        let mut s = Session::default();
        let component = s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
        s.execute("appearance.assign", &json!({"bodies":["Block"],"color":"#20a080","opacity":0.4})).unwrap();
        s.execute("appearance.assign", &json!({"faces":[[5,5,10]],"color":"#ff0000","opacity":0.7})).unwrap();
        s.execute("component.activate", &json!({"component":0})).unwrap();
        s.execute("occurrence.copy", &json!({"component":component["component"],"translate":[30,0,0]})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":component["occurrence"],"translate":[10,0,0]})).unwrap();
        let doc = s.doc.clone();
        s.evaluations = 0;
        let first = extract(&s).unwrap();
        assert_eq!(first.meshes.len(), 2);
        assert_eq!(first.bounds.min, Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(first.bounds.max, Vec3::new(40.0, 10.0, 10.0));
        for m in &first.meshes {
            assert_eq!(m.color, [32, 160, 128]);
            assert_eq!(m.opacity, 0.4);
            assert!(m.faces.iter().any(|f| f.color == [255, 0, 0] && f.opacity == 0.7));
            assert!(Arc::ptr_eq(&m.mesh, &s.world_state().unwrap().body(&m.name).unwrap().mesh()));
        }
        s.selection = vec![Sel::Body { name: first.meshes[0].name.clone() }];
        s.section = vec![crate::SectionPlane { id: 1, origin: Vec3::ZERO, normal: Vec3::X }];
        s.analysis = Some(crate::SurfaceAnalysis::Zebra { stripes: 10.0, light: None });
        let after = extract(&s).unwrap();
        for (a, b) in first.meshes.iter().zip(&after.meshes) {
            assert!(Arc::ptr_eq(&a.mesh, &b.mesh));
            assert_eq!((a.color, a.opacity, &a.faces), (b.color, b.opacity, &b.faces));
        }
        s.active_component = component["component"].as_u64().unwrap();
        let active = extract(&s).unwrap();
        assert_eq!(active.bounds.min, first.bounds.min);
        assert_eq!(active.meshes[1].opacity, 0.4, "no active-component fading");
        s.visibility.hidden_bodies.push(first.meshes[1].name.clone());
        assert_eq!(extract(&s).unwrap().meshes.len(), 1);
        assert_eq!(extract_where(&s, |_| true).unwrap().meshes.len(), 2, "every body, the hidden one too");
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(s.evaluations, 0);
    }

    #[test]
    fn stale_geometry_requires_an_explicit_model_read_and_camera_apply_preserves_staleness() {
        let mut s = Session::default();
        for (id, p) in [
            ("sketch.create", json!({"plane":"XY"})),
            ("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[25,20]})),
            ("sketch.dimension", json!({"entities":["l1"],"value":20})),
            ("sketch.dimension", json!({"entities":["l2"],"value":15})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance":5})),
            ("sketch.edit", json!({"sketch":"Sketch1","restore_marker":false})),
            ("sketch.drag", json!({"entity":"l1.start","from":[5,5],"to":[4,5],"live":true})),
        ] {
            s.execute(id, &p).unwrap();
        }
        assert!(s.model.is_stale());
        assert!(extract(&s).is_err());
        s.evaluations = 0;
        let camera = Camera { up: UpAxis::Y, roll: 0.25, ..Default::default() };
        s.execute("render.settings.set", &json!({"name":"Photo","set":{"camera":camera}})).unwrap();
        let doc = s.doc.clone();
        let undo = s.undo.len();
        s.execute("render.settings.apply", &json!({"name":"Photo"})).unwrap();
        assert_eq!(s.camera, Some(camera));
        assert!(s.model.is_stale());
        assert_eq!(s.evaluations, 0);
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(s.undo.len(), undo);
        let metadata = s.execute("render.scene", &json!({})).unwrap();
        assert!(!s.model.is_stale());
        assert!(s.evaluations > 0);
        assert_eq!(metadata["overlays"], false);
        assert_eq!(metadata["bodies"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn host_capabilities_are_validated_runtime_only_and_survive_new_design() {
        let mut s = Session::default();
        let viewport = ExecutorDescriptor {
            id: ExecutorId::new("gpu-viewport").unwrap(),
            availability: Availability::Available,
            profiles: vec![RenderProfile {
                mode: RenderMode::Preview,
                operation: RenderOperation::Viewport,
                formats: Vec::new(),
                features: Vec::new(),
            }],
            limits: RenderLimits::default(),
            scratch: ScratchLayout { sample_scale: 1, sample_bytes_per_pixel: 8, output_bytes_per_pixel: 8, encoding_bytes_per_pixel: 0 },
        };
        let doc = s.doc.clone();
        s.set_render_viewport(Some(viewport.clone())).unwrap();
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(s.evaluations, 0);
        assert!(!s.is_dirty());
        let backend = s.render_backend();
        s.replace_design(Session::default());
        assert_eq!(s.render_viewport(), Some(&viewport));
        assert_eq!(s.render_backend(), backend);
        assert_eq!(backend.executors.len(), 2);
        assert_eq!(s.scratch().render_backend(), backend);
        let mut invalid = viewport;
        invalid.id = ExecutorId::new("cpu-raster").unwrap();
        assert!(s.set_render_viewport(Some(invalid)).is_err());
        assert_eq!(s.render_backend(), backend);
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(s.render_backend(), backend);
        assert!(!s.doc.to_json().contains("gpu-viewport"));
        s.set_render_viewport(None).unwrap();
        assert_eq!(s.render_backend(), builtin_backend());
    }

    #[test]
    fn imported_looks_survive_product_extraction_and_design_overrides() {
        let body = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0))
            .unwrap()
            .with_color(Some([0.2, 0.6, 0.8]))
            .with_paint(Some(crate::kernel::Paint { opacity: 0.4, faces: Vec::new(), name: None, layer: None }));
        let step = crate::kernel::step_export_bodies(
            &[crate::kernel::ExportBody { name: "Imported glass".into(), body: &body, color: body.color() }],
            &Default::default(),
        )
        .unwrap();
        let mut document = crate::doc::Document::default();
        document
            .add_feature(
                crate::doc::FeatureKind::Import {
                    file: "original-generated.step".into(),
                    step: step.into(),
                    components: Vec::new(),
                    skip: Vec::new(),
                    records: None,
                    body_index: None,
                },
                None,
            )
            .unwrap();
        let mut s = Session::new(document);
        let first = extract(&s).unwrap();
        assert_eq!(first.meshes[0].color, [51, 153, 204]);
        assert!((first.meshes[0].opacity - 0.4).abs() < 1e-6);
        let name = first.meshes[0].name.clone();
        s.execute("appearance.assign", &json!({"bodies":[name],"color":"#336699","opacity":0.7})).unwrap();
        let changed = extract(&s).unwrap();
        assert_eq!(changed.meshes[0].color, [51, 102, 153]);
        assert_eq!(changed.meshes[0].opacity, 0.7);
        assert!(Arc::ptr_eq(&first.meshes[0].mesh, &changed.meshes[0].mesh));
    }
}
