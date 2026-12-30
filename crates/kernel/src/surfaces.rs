//! Surface bodies (open shells) and the operations that turn them into solids: Patch (a face
//! filling a closed loop of edges, or a planar sketch region), Stitch (surfaces sharing edges
//! sewn into one body, a solid when they close), Thicken (a surface offset along its normals
//! into a solid), copying, removing, turning over and taking apart faces of a body, extending a
//! surface, and sheets swept from sketch curves (surface extrude, revolve, sweep and loft).
//!
//! Everything is scx's: each operation calls scx on the body's scx form and holds the result.
//! History comes from scx's changes where a body is edited, and from the faces scx names for each
//! profile segment where a sheet is made from sketch curves.

use scx_brep::op::Outcome as _;
use solidcraft_geom::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use scx_brep::{Changes, EdgeId, Entity, FaceId, Origin};
use scx_num::units::Length;
use scx_num::vector3d::Alignment;
use solidcraft_geom::bspline::NurbsSurface;
use solidcraft_kernel_api::HeldHistory;
use solidcraft_kernel_api::history::{Change, FaceProv};
use solidcraft_values::{Plane, Region2, Seg2, Vec2, Vec3};

use crate::body::Body;
use crate::history::{FaceOrigin, History};
use crate::loft_shape::{self, LoftShape, LoftShown, frame_of, make_error, section_of, segment_of, xp, xv};
use crate::scx::gaps::{Gap, unported};
use crate::scx::{ScxBody, with_cx};
use crate::surface_trim::{FurtherSide, OtherThere, ShortSides};
use crate::{KernelError, Result};

impl Body {
    /// A surface body: some shell does not close (an edge bounds a face on one side only).
    pub fn is_surface(&self) -> bool {
        self.held_body().and_then(|h| h.is_sheet()).unwrap_or(false)
    }

    /// A copy of the body whose material regions are empty space, so STEP and IGES export its
    /// closed shells as closed surfaces rather than solids, keeping colour, paint and material:
    /// [`as_surface`] without its history. The body itself when no region of it holds material.
    pub fn as_closed_surface(&self) -> Result<Body> {
        if !self.is_mesh() && self.material_region_count() == 0 {
            return Ok(self.clone());
        }
        Ok(as_surface(self)?.without_history().with_color(self.color()).with_paint(self.paint().cloned()).with_material(self.material().cloned()))
    }

    /// The number of open boundary edges, read from exact topology. A face's periodic seam
    /// is used twice and is not open. Mesh bodies are errors.
    pub fn open_edge_count(&self) -> Result<usize> {
        self.require_brep("open boundary edges")?;
        Ok(scx_stitch::open_edges(self.scx()?).len())
    }
}

/// The open edges of `b` (each used by one face; a seam or a pole is not open), in id order:
/// scx's own answer (`scx_stitch::open_edges`).
pub fn open_edges(b: &scx_brep::Brep) -> Vec<scx_brep::EdgeId> {
    scx_stitch::open_edges(b)
}

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn failed(what: impl Into<String>) -> KernelError {
    KernelError::Failed(what.into())
}

/// scx's error in `what` as the kernel's.
fn scx_err(what: &str, e: impl std::fmt::Display) -> KernelError {
    KernelError::Failed(format!("{what}: {e}"))
}

// ---- Bodies of scx results -----------------------------------------------------------------

/// The body scx made by editing `operands` (operand 0 the body edited), with the history its
/// `changes` give.
fn made_body(body: scx_brep::Brep, changes: &Changes, operands: &[&Body]) -> Result<Body> {
    let ops = operands.iter().map(|b| b.scx_held()).collect::<Result<Vec<_>>>()?;
    let held = crate::scx::made(body, changes, &ops).map_err(KernelError::from)?;
    Ok(Body::held(held).with_kernel_history(operands))
}

/// Each face's origins in a sheet built from sketch curves, by scx face.
pub(crate) type Roles = HashMap<FaceId, Vec<FaceOrigin>>;

/// A body made from nothing (or new over `operands`): every face generated, from the origins
/// `roles` give it, every edge new.
pub(crate) fn fresh(brep: scx_brep::Brep, roles: &Roles, operands: &[&Body]) -> Body {
    let mut held = ScxBody::hold(brep);
    let faces = held.ids().faces.clone();
    let edges = held.ids().edges.len();
    let faces = faces
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut origins = roles.get(f).cloned().unwrap_or_default();
            origins.sort_unstable();
            origins.dedup();
            (i as u64, FaceProv { origins, change: Change::Generated })
        })
        .collect();
    held.history = Some(HeldHistory { operands: operands.len(), faces, edges: (0..edges).map(|j| (j as u64, Vec::new())).collect() });
    Body::of_scx(held).with_kernel_history(operands)
}

/// The face of operand `k` a face of an edited body comes from: its own id when scx kept it.
fn source_of(changes: &Changes, f: FaceId) -> Option<(usize, FaceId)> {
    match changes.faces.origins(f) {
        None => Some((0, f)),
        Some(list) => list.iter().find_map(|o| match *o {
            Origin::Face(x) => Some((0, x)),
            Origin::Operand(op, Entity::Face(x)) => Some((op.index(), x)),
            _ => None,
        }),
    }
}

/// `roles` of the faces of a body carried to the body scx made from it with `changes`.
fn carried(body: &scx_brep::Brep, changes: &Changes, roles: &[&Roles]) -> Roles {
    body.faces()
        .filter_map(|f| {
            let (k, x) = source_of(changes, f.id())?;
            Some((f.id(), roles.get(k)?.get(&x)?.clone()))
        })
        .collect()
}

/// The pieces of a sheet (each an scx body with its faces' roles) as one body, unsewn, its faces
/// turned to the sides `sides` gives them ([`faced`]) when given.
fn sheet_of(pieces: Vec<(scx_brep::Brep, Roles)>, sides: Option<&[Side]>) -> Result<Body> {
    if pieces.len() == 1 {
        let mut pieces = pieces;
        let (brep, roles) = pieces.pop().ok_or_else(|| invalid("nothing to make a sheet of"))?;
        let (brep, roles) = faced(brep, roles, sides)?;
        return Ok(fresh(brep, &roles, &[]));
    }
    if pieces.is_empty() {
        return Err(invalid("nothing to make a sheet of"));
    }
    let breps: Vec<&scx_brep::Brep> = pieces.iter().map(|(b, _)| b).collect();
    let done = with_cx(|cx| scx_stitch::gather(&breps, cx)).map_err(|e| scx_err("gathering the sheet's pieces", e))?;
    let roles: Vec<&Roles> = pieces.iter().map(|(_, r)| r).collect();
    let roles = carried(&done.body, &done.changes, &roles);
    let (brep, roles) = faced(done.body, roles, sides)?;
    Ok(fresh(brep, &roles, &[]))
}

/// The side a sheet's wall faces at a point of the segment it was swept from: the segment's
/// number, the point, and the way the face should face there.
type Side = (usize, Vec3, Vec3);

/// The sides of the walls swept from `segs` on `plane` (numbered from `base`): at each segment's
/// middle, its direction (turned round when `backwards`) crossed with the plane's normal, each
/// point and direction moved by `place`.
fn sides_of(plane: &Plane, segs: &[Seg2], base: usize, backwards: bool, place: impl Fn(Vec3, bool) -> Vec3) -> Vec<Side> {
    let n = plane.normal();
    segs.iter()
        .enumerate()
        .map(|(i, s)| {
            let d = plane.dir_to_world(s.derivative(0.5));
            let d = if backwards { d * -1.0 } else { d };
            (base + i, place(plane.to_world(s.point_at(0.5)), true), place(d.cross(n), false))
        })
        .collect()
}

/// The sheet `brep` with each face turned over where it faces away from the side `sides` gives
/// the segment it was swept from, at the sample point on it; a face no sample lies on keeps its
/// side, and a closed body (a solid) is left as it is.
fn faced(brep: scx_brep::Brep, roles: Roles, sides: Option<&[Side]>) -> Result<(scx_brep::Brep, Roles)> {
    let Some(sides) = sides else { return Ok((brep, roles)) };
    if scx_stitch::open_edges(&brep).is_empty() {
        return Ok((brep, roles));
    }
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    let mut turn: Vec<FaceId> = Vec::new();
    for f in brep.faces().map(|f| f.id()) {
        let Some(origins) = roles.get(&f) else { continue };
        let segments = origins.iter().filter_map(|o| match *o {
            FaceOrigin::Profile { segment } => Some(segment),
            _ => None,
        });
        let samples: Vec<&Side> = segments.flat_map(|k| sides.iter().filter(move |s| s.0 == k)).collect();
        for &(_, p, want) in samples {
            let on = scx_bodyq::closest_to_point(&brep, &[f], &[], xp(p), &mut budget, &stop).ok().flatten();
            if !on.is_some_and(|c| c.distance.mm() <= 1e-6 * (1.0 + p.len())) {
                continue;
            }
            let Ok(Some(n)) = scx_bodyq::face_normal_at(&brep, f, xp(p), &mut budget, &stop) else { continue };
            if crate::loft_shape::sv(n).dot(want) < 0.0 {
                turn.push(f);
            }
            break;
        }
    }
    if turn.is_empty() {
        return Ok((brep, roles));
    }
    with_cx(|cx| {
        let mut draft = brep.edit();
        draft.turn_over(cx.doc, &turn).map_err(|e| scx_err("facing the sheet's faces", format!("{e:?}")))?;
        let (turned, changes) = draft.finish(cx.doc).map_err(|e| scx_err("facing the sheet's faces", format!("{e:?}")))?;
        let roles = carried(&turned, &changes, &[&roles]);
        Ok((turned, roles))
    })
}

/// The roles of faces swept from segments numbered from `base`: `walls[i]` from segment `base + i`.
fn wall_roles(roles: &mut Roles, walls: impl IntoIterator<Item = (usize, FaceId)>, base: usize) {
    for (i, f) in walls {
        roles.entry(f).or_default().push(FaceOrigin::Profile { segment: base + i });
    }
}

/// The face ids of the walls scx names per segment.
fn wall_faces(w: &scx_make::Wall) -> Vec<FaceId> {
    w.faces()
}

/// Options for [`morph_surface`].
#[derive(Clone, Debug, PartialEq)]
pub struct MorphOptions {
    /// Projection onto the base surface.
    pub projection: MorphProjection,
    /// How offsets from the base surface are carried to the control surface.
    pub map_mode: MorphMapMode,
    /// Deformation scale (`1.0` the full control surface, `0.0` none).
    pub scale: f64,
    /// Reverse the normalized `u` parameter between the surfaces.
    pub flip_u: bool,
    /// Reverse the normalized `v` parameter between the surfaces.
    pub flip_v: bool,
    /// Swap normalized `(u, v)` between the surfaces.
    pub swap_uv: bool,
    /// Refitting tolerance in millimetres.
    pub tolerance: f64,
    /// The target faces to deform (indices in its face order); `None` or empty: every face.
    pub faces: Option<Vec<usize>>,
}

/// Projection onto the base surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MorphProjection {
    /// Closest point.
    Normal,
    /// Along a fixed direction.
    Direction([f64; 3]),
}

/// How offsets from the base surface are carried onto the control surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MorphMapMode {
    /// The signed normal distance along the control surface's normal.
    NormalToNormal,
    /// The offset vector itself.
    Translate,
}

/// Morph `target` by mapping `base`'s face `base_face` onto `control`'s face `control_face`
/// (scx's `scx_deform::morph`). Its history is over `[target]`.
pub fn morph_surface(target: &Body, base: &Body, base_face: usize, control: &Body, control_face: usize, options: &MorphOptions) -> Result<Body> {
    if crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("morph"));
    }
    target.require_brep("Morph")?;
    base.require_brep("Morph base surface")?;
    control.require_brep("Morph target surface")?;
    let refused = |e: scx_deform::MorphRefusal| invalid(format!("Morph: {e}"));
    let base_ref = scx_deform::Reference::of_face(base.scx()?, base.face_id(base_face)?).map_err(refused)?;
    let control_ref = scx_deform::Reference::of_face(control.scx()?, control.face_id(control_face)?).map_err(refused)?;
    let projection = match options.projection {
        MorphProjection::Normal => scx_deform::Projection::Normal,
        MorphProjection::Direction([x, y, z]) => scx_deform::Projection::Along {
            direction: xv(Vec3::new(x, y, z)).normalized().ok_or_else(|| invalid("Morph: a projection direction of no length"))?,
            within: Length::from_mm(base.size().max(1.0) * 10.0),
        },
    };
    let carry = match options.map_mode {
        MorphMapMode::NormalToNormal => scx_deform::Carry::NormalToNormal,
        MorphMapMode::Translate => scx_deform::Carry::Translate,
    };
    let uv = scx_deform::UvMatch { swap: options.swap_uv, flip_u: options.flip_u, flip_v: options.flip_v };
    let map = scx_deform::SurfaceMorph::new(base_ref, control_ref, projection, carry, uv, options.scale).map_err(refused)?;
    let faces = match &options.faces {
        Some(list) if !list.is_empty() => list.iter().map(|f| target.face_id(*f)).collect::<Result<Vec<_>>>()?,
        _ => Vec::new(),
    };
    let which = if faces.is_empty() { scx_deform::Faces::All } else { scx_deform::Faces::Only(&faces) };
    let aim = Length::from_mm(if options.tolerance.is_finite() && options.tolerance > 0.0 { options.tolerance } else { 1e-3 });
    let done = with_cx(|cx| scx_deform::morph(target.scx()?, &map, which, aim, cx).map_err(|e| scx_err("Morph", e)))?;
    made_body(done.body, &done.changes, &[target])
}

/// `body` (made by an operation on `operands`) with the history that every face and edge is new to
/// it.
pub(crate) fn all_new(body: Body, operands: &[&Body]) -> Result<Body> {
    let brep = body.scx()?.clone();
    Ok(fresh(brep, &Roles::new(), operands))
}

/// The faces `picked` of `body` (each with whether to turn it over) as their own body, each the
/// body's face, every edge the body's. History is over `[body]`.
pub(crate) fn taken(body: &Body, picked: &[(usize, bool)]) -> Result<Body> {
    body.require_brep("faces of a body")?;
    let ids = body.ids().ok_or_else(|| invalid("a mesh body has no faces"))?;
    let b = body.scx()?;
    let keep: BTreeSet<FaceId> = picked.iter().map(|&(f, _)| body.face_id(f)).collect::<Result<_>>()?;
    let rest: Vec<FaceId> = ids.faces.iter().copied().filter(|f| !keep.contains(f)).collect();
    let mut turn = Vec::new();
    for &(f, flip) in picked {
        let id = body.face_id(f)?;
        // A sheet faces along its faces' natural normals: a face taken out of a solid whose
        // material lies along its natural normal (its front side solid) is turned over, so it
        // faces the way it faced out of the solid, as solidcore's copied faces do.
        let inward = !rest.is_empty() && b.face(id).is_some_and(|x| x.shell(scx_brep::FaceSide::Front).region().is_solid());
        if flip != inward && !turn.contains(&id) {
            turn.push(id);
        }
    }
    with_cx(|cx| {
        let (brep, changes) = if rest.is_empty() {
            (b.clone(), Changes::default())
        } else {
            let r = scx_local::remove_faces(b, &rest, cx).map_err(|e| scx_err("taking faces out of a body", e))?;
            (r.done.body, r.done.changes)
        };
        if turn.is_empty() {
            return made_body(brep, &changes, &[body]);
        }
        let mut draft = brep.edit();
        draft.turn_over(cx.doc, &turn).map_err(|e| match e {
            // scx turns the faces of a sheet with one shell round both sides only (scx PF12274).
            scx_brep::ReverseError::NotSheet { .. } => invalid(
                "this surface is closed and belongs to a solid's skin, so its direction can't be turned yet. To thicken the other way, use a negative thickness",
            ),
            e => scx_err("turning faces over", format!("{e:?}")),
        })?;
        let (turned, more) = draft.finish(cx.doc).map_err(|e| scx_err("turning faces over", format!("{e:?}")))?;
        // Each face is the body's own (turned over or not), each edge the body's.
        let mut held = ScxBody::hold(turned);
        let faces = held
            .ids()
            .faces
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let before = source_of(&more, *f).and_then(|(_, x)| source_of(&changes, x)).and_then(|(_, x)| ids.face_index(x));
                let prov = match before {
                    Some(face) => FaceProv {
                        origins: vec![FaceOrigin::Face { operand: 0, face }],
                        change: if ids.faces.get(face).is_some_and(|x| turn.contains(x)) { Change::Modified } else { Change::Kept },
                    },
                    None => FaceProv { origins: Vec::new(), change: Change::Generated },
                };
                (i as u64, prov)
            })
            .collect();
        let edges = held
            .ids()
            .edges
            .iter()
            .enumerate()
            .map(|(j, e)| {
                (j as u64, ids.edge_index(*e).map(|edge| solidcraft_kernel_api::history::EdgeOrigin::Edge { operand: 0, edge }).into_iter().collect())
            })
            .collect();
        held.history = Some(HeldHistory { operands: 1, faces, edges });
        Ok(Body::of_scx(held).with_kernel_history(&[body]))
    })
}

// ---- NURBS faces --------------------------------------------------------------------------

/// A NURBS surface as scx's.
fn scx_nurbs_surface(n: &NurbsSurface) -> Result<scx_nurbs_surface::NurbsSurface<3>> {
    let [nu, nv] = n.count();
    let [ku, kv] = n.knots().clone();
    let degree = |k: &Vec<f64>, c: usize| k.len().checked_sub(c + 1).filter(|d| *d >= 1).ok_or_else(|| invalid("a surface's knots"));
    let (du, dv) = (degree(&ku, nu)?, degree(&kv, nv)?);
    let bad = |e: scx_nurbs::NurbsError| invalid(format!("a NURBS surface: {e}"));
    let bad_net = |e: scx_nurbs_surface::NurbsSurfaceError| invalid(format!("a NURBS surface: {e}"));
    let u = scx_nurbs::KnotVector::new(du, ku).map_err(bad)?;
    let v = scx_nurbs::KnotVector::new(dv, kv).map_err(bad)?;
    let mut points = Vec::with_capacity(nu * nv);
    let mut weights = Vec::with_capacity(nu * nv);
    for i in 0..nu {
        for j in 0..nv {
            let h = n.point(i, j);
            if !(h.w.is_finite() && h.w > 0.0) {
                return Err(invalid("a NURBS surface weight that is not positive"));
            }
            points.push([h.x / h.w, h.y / h.w, h.z / h.w]);
            weights.push(h.w);
        }
    }
    let rational = weights.iter().any(|w| *w != 1.0);
    let net = scx_nurbs_surface::Net::new(nu, nv, points).map_err(bad_net)?;
    let weights = if rational { Some(scx_nurbs_surface::Net::new(nu, nv, weights).map_err(bad_net)?) } else { None };
    scx_nurbs_surface::NurbsSurface::new(u, v, net, weights).map_err(bad_net)
}

/// One face: the whole of the NURBS surface `n`, as a surface body with no history
/// (`scx_make::nurbs_sheet`).
pub(crate) fn tensor_sheet(n: &NurbsSurface) -> Result<Body> {
    let [nu, nv] = n.count();
    if nu < 2 || nv < 2 {
        return Err(invalid("a face needs at least 2 x 2 control points"));
    }
    let s = scx_nurbs_surface(n)?;
    let made = with_cx(|cx| scx_make::nurbs_sheet(s, None, cx)).map_err(|e| make_error("a NURBS face", e))?;
    Ok(Body::of_brep(made.body))
}

// ---- Patches ----------------------------------------------------------------------------

/// A sketch loop's segments as scx's, in its plane's frame.
fn segments(segs: &[Seg2]) -> Result<Vec<scx_planar::Segment>> {
    segs.iter().map(segment_of).collect()
}

/// A planar surface filling a sketch region (`scx_make::sheet`). Its history has no operands: the
/// face is new.
pub fn patch_region(plane: &Plane, region: &Region2) -> Result<Body> {
    if !crate::build::frame_ok(plane) {
        return Err(invalid("patch frame is not finite and orthonormal"));
    }
    let frame = frame_of(plane)?;
    let outer = segments(&region.outer.segs)?;
    let holes = region.holes.iter().map(|h| segments(&h.segs)).collect::<Result<Vec<_>>>()?;
    with_cx(|cx| {
        let r = scx_planar::Region::new(outer, holes, cx.doc.resolution()).map_err(|e| invalid(format!("patch region: {e}")))?;
        let made = scx_make::sheet(&[r], &frame, cx).map_err(|e| make_error("patch region", e))?;
        Ok(fresh(made.body, &Roles::new(), &[]))
    })
}

/// The edge of a body nearest a point, within 5% of the body's size: its index in the body's
/// edge order.
pub(crate) fn edge_near(body: &Body, p: Vec3) -> Option<usize> {
    let held = body.scx_held().ok()?;
    let edges = &held.ids().edges;
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    let near = scx_bodyq::closest_to_point(held.brep(), &[], edges, xp(p), &mut budget, &stop).ok()??;
    let Entity::Edge(e) = near.member else { return None };
    (near.distance.mm() <= body.size() * 0.05 + 1e-6).then(|| held.ids().edge_index(e)).flatten()
}

/// `e`, the edge of `body` picked by `p`, for a surface built on a rim (Ruled Surface, Surface
/// Patch, Surface Extend): where `e` is the seam of a turned or an extruded face
/// ([`runs_down_its_face`]) and another edge is as near, that edge. Where a cone's seam meets its
/// rim, the point is the rim's (#41013). The seam of a coil or a bent pipe runs along it, as a path
/// a user may pick, and stays.
pub(crate) fn rim_for_seam(body: &Body, e: usize, p: Vec3) -> usize {
    let Ok(held) = body.scx_held() else { return e };
    let (brep, all) = (held.brep(), &held.ids().edges);
    let seam = |id: EdgeId| runs_down_its_face(brep, id);
    let Some(&picked) = all.get(e).filter(|id| seam(**id)) else { return e };
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    let mut nearest = |edges: &[EdgeId]| scx_bodyq::closest_to_point(brep, &[], edges, xp(p), &mut budget, &stop).ok().flatten();
    let Some(here) = nearest(&[picked]) else { return e };
    let others: Vec<EdgeId> = all.iter().copied().filter(|&id| !seam(id)).collect();
    // As near: within a billionth of the body's size.
    let on = body.size() * 1e-9 + 1e-9;
    match nearest(&others) {
        Some(rim) if rim.distance.mm() <= here.distance.mm() + on => {
            let Entity::Edge(id) = rim.member else { return e };
            held.ids().edge_index(id).unwrap_or(e)
        }
        _ => e,
    }
}

/// Whether `edge` closes a turned or an extruded face onto itself, smoothly, and runs down it: the
/// line that closes a cylinder's or a cone's side, a ball's meridian, the profile of a turned
/// face. Where an extruded face meets itself at a corner the edge is a real one, not a seam.
fn runs_down_its_face(brep: &scx_brep::Brep, id: EdgeId) -> bool {
    use scx_curve::Curve;
    use scx_surface::{Definition, Surface};
    let Some(edge) = brep.edge(id) else { return false };
    let uses: Vec<_> = edge.uses().collect();
    let ([a, b], scx_brep::EdgeShape::Curve { curve, .. }) = (uses.as_slice(), edge.shape()) else { return false };
    if a.face().id() != b.face().id() {
        return false;
    }
    match a.face().surface() {
        Surface::Cylinder(_) | Surface::Cone(_) => matches!(curve, Curve::Line(_)),
        Surface::Sphere(_) => matches!(curve, Curve::Circle(_)),
        Surface::Procedural(p) => match p.definition() {
            Definition::Revolution(_) => edge.start().id() != edge.end().id(),
            Definition::Extrusion(_) => matches!(curve, Curve::Line(_)) && crate::smooth_edges::tangent_join(brep, id),
            _ => false,
        },
        _ => false,
    }
}

/// The edges of a body the points `at` pick, one per point (main's #38869): each the edge nearest its
/// point ([`edge_near`]), but at a point where a face's own seam ends on an open edge of the sheet
/// (where a round tube's seam meets its rim, [r, 0, h]) that open edge, as [`rim_at_seam_end`] finds
/// it. Such a point stays on the seam where another of the points picks the same seam along its length
/// or at its other end: the rims at its two ends are no one chain.
pub(crate) fn edges_picked(body: &Body, at: &[Vec3]) -> Vec<Option<usize>> {
    let on = body.size() * 1e-9 + 1e-9;
    let nearest: Vec<Option<usize>> = at.iter().map(|p| edge_near(body, *p)).collect();
    let rims: Vec<Option<usize>> = nearest.iter().zip(at).map(|(e, p)| rim_at_seam_end(body, on, *p, (*e)?)).collect();
    let along = |seam: usize| {
        let mut on_seam = nearest.iter().zip(&rims).zip(at).filter(|((e, _), _)| **e == Some(seam)).map(|((_, rim), p)| (rim, *p));
        let Some((rim, first)) = on_seam.next() else { return false };
        rim.is_none() || on_seam.any(|(rim, p)| rim.is_none() || p.dist(first) > 2.0 * on)
    };
    nearest
        .iter()
        .zip(&rims)
        .map(|(e, rim)| match (*e, *rim) {
            (Some(seam), Some(rim)) if !along(seam) => Some(rim),
            _ => *e,
        })
        .collect()
}

/// The edge of `body` a pick at `p` takes instead of `taken`, the edge found nearest it: where
/// `taken` is a face's own seam and `p` is at its end (within `on`), the first open edge of that face
/// (used once) that ends there too. `None` where the pick stays: also where the seam ends on an edge
/// between two faces, as a coil's does on its end section, since a path along the seam is picked by
/// its end there.
fn rim_at_seam_end(body: &Body, on: f64, p: Vec3, taken: usize) -> Option<usize> {
    let held = body.scx_held().ok()?;
    let brep = held.brep();
    let ends_here = |e: scx_brep::Edge<'_>| {
        let at = |v: scx_brep::VertexId| brep.vertex(v).is_some_and(|v| crate::loft_shape::sp(v.point()).dist(p) <= on);
        e.ends().into_iter().any(at)
    };
    let faces = |e: scx_brep::Edge<'_>| -> Vec<FaceId> { e.uses().map(|u| u.face().id()).collect() };
    let seam = brep.edge(*held.ids().edges.get(taken)?)?;
    let around = faces(seam);
    let &[face, _, ..] = around.as_slice() else { return None };
    if around.iter().any(|f| *f != face) || !ends_here(seam) {
        return None;
    }
    // (another sheet of the body can have an edge that ends there too)
    held.ids().edges.iter().position(|&id| brep.edge(id).is_some_and(|e| faces(e).as_slice() == [face] && ends_here(e)))
}

/// A chain of a body's edges: each edge (its index in the body's edge order) and whether the
/// chain runs along it.
pub(crate) type Chain = Vec<(usize, bool)>;

/// A surface filling a closed loop of a body's edges (each picked by a point on it): see
/// [`crate::fill`]. Its history is over `[body]`.
pub fn patch_edges(body: &Body, at: &[Vec3]) -> Result<Body> {
    body.require_brep("patch")?;
    if at.is_empty() || at.len() > 10_000 {
        return Err(invalid("pick the edges of a closed loop"));
    }
    crate::fill::patch_loop(body, at, 0.0)
}

/// The vertices at the ends of edge `e` of `body` (its index), start then end.
fn edge_ends(body: &Body, e: usize) -> Option<[scx_brep::VertexId; 2]> {
    let id = body.edge_id(e).ok()?;
    let edge = body.scx().ok()?.edge(id)?;
    Some(edge.ends())
}

/// The edges of `body` picked by points on them, chained end to end (each turned to run along the
/// chain), and whether the chain closes: a closed loop starts with the last edge picked; an open
/// chain runs from the free end met first in pick order. Edges that branch, or form more than one
/// chain, are refused.
pub(crate) fn picked_chain(body: &Body, at: &[Vec3]) -> Result<(Chain, bool)> {
    chained(body, picked_edges(body, at, false)?)
}

/// [`picked_chain`] of rims: a pick where a seam meets a rim is the rim's ([`rim_for_seam`]), one
/// where a sharp edge ends on a rim that closes there is that edge's ([`sharp_edge_at_rims_end`]).
pub(crate) fn picked_rim_chain(body: &Body, at: &[Vec3]) -> Result<(Chain, bool)> {
    let (chain, closed, _) = rim_chain_of_picks(body, at)?;
    Ok((chain, closed))
}

/// [`picked_rim_chain`], with the edge each of `at` was taken to pick.
pub(crate) fn rim_chain_of_picks(body: &Body, at: &[Vec3]) -> Result<(Chain, bool, Vec<usize>)> {
    let mut picked: Vec<usize> = Vec::with_capacity(at.len());
    for p in at {
        let e = edge_near(body, *p).ok_or_else(|| invalid(format!("no edge at {p}")))?;
        picked.push(rim_for_seam(body, e, *p));
    }
    let taken: Vec<usize> = at
        .iter()
        .zip(&picked)
        .map(|(p, &e)| {
            // A rim another pick takes too is meant, wherever this one lies on it.
            let alone = picked.iter().filter(|&&other| other == e).count() == 1;
            if alone { sharp_edge_at_rims_end(body, e, *p).unwrap_or(e) } else { e }
        })
        .collect();
    let mut edges: Vec<usize> = Vec::new();
    for &e in &taken {
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    let (chain, closed) = chained(body, edges)?;
    Ok((chain, closed, taken))
}

/// The edge a pick at `p` means instead of `rim`, the edge found there: where `rim` closes on itself
/// at `p` and a sharp edge between a face and itself ends there too (the upright edge of an extruded
/// drop), that edge. A closed rim has no end of its own to pick, so its point there is the other
/// edge's end, at the foot and at the top alike, whichever scx numbers first (#41088). A smooth
/// seam is no such edge: there the rim stays ([`rim_for_seam`]).
fn sharp_edge_at_rims_end(body: &Body, rim: usize, p: Vec3) -> Option<usize> {
    let held = body.scx_held().ok()?;
    let (brep, all) = (held.brep(), &held.ids().edges);
    // At the point: within a billionth of the body's size.
    let on = body.size() * 1e-9 + 1e-9;
    let closes = |e: scx_brep::Edge<'_>| e.start().id() == e.end().id();
    let is_here = |v: scx_brep::Vertex<'_>| loft_shape::sp(v.point()).dist(p) <= on;
    let picked = brep.edge(*all.get(rim)?)?;
    if !closes(picked) || !is_here(picked.start()) {
        return None;
    }
    all.iter().position(|&id| {
        brep.edge(id).is_some_and(|e| {
            let faces: Vec<FaceId> = e.uses().map(|u| u.face().id()).collect();
            !closes(e) && matches!(faces.as_slice(), [a, b] if a == b) && (is_here(e.start()) || is_here(e.end()))
        }) && crate::smooth_edges::sharp_join(brep, id)
    })
}

/// [`picked_chain`] where a pick takes the whole edge the user sees: every piece a seam of a
/// curved surface cuts the picked edge into ([`crate::topo::whole_edge`] between two faces,
/// [`crate::topo::whole_rim`] on a sheet's rim), so the two halves of a mirrored body give
/// mirrored chains from mirrored picks, wherever the seam lies (#27910).
pub(crate) fn picked_whole_chain(body: &Body, at: &[Vec3]) -> Result<(Chain, bool)> {
    chained(body, picked_edges(body, at, true)?)
}

/// The edges of `body` the points `at` pick ([`edges_picked`]), each once, in pick order; with `whole`, each
/// with the other pieces of the edge the user sees after it. An edge in so many pieces that the
/// gathering stopped at its limit ([`crate::topo::MAX_PIECES`]) may not be whole: only its
/// picked piece is taken.
fn picked_edges(body: &Body, at: &[Vec3], whole: bool) -> Result<Vec<usize>> {
    let mut edges: Vec<usize> = Vec::new();
    for (p, e) in at.iter().zip(edges_picked(body, at)) {
        let e = e.ok_or_else(|| invalid(format!("no edge at {p}")))?;
        let pieces = if whole {
            match crate::topo::whole_edge(body, e) {
                one if one.len() == 1 => crate::topo::whole_rim(body, e),
                pieces => pieces,
            }
        } else {
            Vec::new()
        };
        let pieces = if pieces.len() < crate::topo::MAX_PIECES { pieces } else { Vec::new() };
        for e in std::iter::once(e).chain(pieces) {
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
    }
    Ok(edges)
}

/// [`picked_chain`]'s chain of `edges`, in pick order.
fn chained(body: &Body, edges: Vec<usize>) -> Result<(Chain, bool)> {
    let ends = |e: usize| edge_ends(body, e);
    let mut uses: HashMap<scx_brep::VertexId, usize> = HashMap::new();
    for &e in &edges {
        for v in ends(e).ok_or_else(|| invalid("an edge reference"))? {
            *uses.entry(v).or_default() += 1;
        }
    }
    if uses.values().any(|n| *n > 2) {
        return Err(invalid("the edges branch: pick one chain"));
    }
    let open_end = edges.iter().find_map(|&e| ends(e)?.into_iter().find(|v| uses.get(v) == Some(&1)));
    let mut pool = edges;
    let (first, closed) = match open_end {
        Some(v) => {
            let k = pool.iter().position(|&e| ends(e).is_some_and(|x| x.contains(&v))).ok_or_else(|| invalid("no edges"))?;
            let e = pool.remove(k);
            ((e, ends(e).is_some_and(|x| x[0] == v)), false)
        }
        None => ((pool.pop().ok_or_else(|| invalid("no edges"))?, true), true),
    };
    let head = |(e, forward): (usize, bool)| ends(e).map(|x| if forward { x[1] } else { x[0] });
    let start = ends(first.0).map(|x| if first.1 { x[0] } else { x[1] });
    let mut at_v = head(first);
    let mut chain = vec![first];
    while !(closed && at_v == start) {
        let Some(v) = at_v else { break };
        let Some(k) = pool.iter().position(|&e| ends(e).is_some_and(|x| x.contains(&v))) else { break };
        let e = pool.remove(k);
        let link = (e, ends(e).is_some_and(|x| x[0] == v));
        at_v = head(link);
        chain.push(link);
    }
    if !pool.is_empty() {
        let what = if closed { "the edges form more than one loop" } else { "the edges form more than one chain" };
        return Err(invalid(what));
    }
    Ok((chain, closed))
}

// ---- Faces of a body --------------------------------------------------------------------

/// Index of the face nearest a point, by the exact distance to each trimmed face (a tie goes
/// to the first face). A display mesh's vertices miss a face whose triangles have none near the
/// point, such as a concave floor picked inside its notch. So a pick on a body the kernel can't
/// measure is an error, saying why. A body of one face has no other to pick, so nothing is
/// measured there.
pub(crate) fn nearest_face(body: &Body, p: Vec3) -> Result<usize> {
    if !p.is_finite() {
        return Err(invalid("no face there: the picked point is not finite"));
    }
    // A mesh body counts as one face, so this is asked before that shortcut.
    if body.is_mesh() {
        return Err(invalid("face pick: a mesh body has no exact faces"));
    }
    if body.face_count() == 1 {
        return Ok(0);
    }
    body.nearest_face_measured(p)?.map(|(_, f)| f).ok_or_else(|| invalid("no face there"))
}

/// The cap closing one free rim of `body` (its edges picked by points on them) on face `face` of
/// `support`: the support face's surface, kept exactly, bounded by the rim, which may stand off it
/// by up to `tolerance` (`scx_repair::patch_on_face`). The cap comes back alone, as a surface body
/// of one face sharing the rim's edges; its history is over the closed body scx made.
pub fn patch_edges_on_face(body: &Body, at: &[Vec3], support: &Body, face: usize, tolerance: f64) -> Result<Body> {
    body.require_brep("supported cap")?;
    support.require_brep("supported cap")?;
    if at.is_empty() || at.len() > 4096 || at.iter().any(|p| !p.is_finite()) || !tolerance.is_finite() || !(1e-9..=1.0).contains(&tolerance) {
        return Err(invalid("a supported cap needs 1..4096 finite edge picks and a bounded tolerance"));
    }
    let mut edges = Vec::new();
    for p in at {
        let e = match body.nearest_edge(*p, (body.size() * 1e-4).max(1e-6))? {
            Some((e, d)) if d <= tolerance.max(body.size() * 1e-4) => e,
            _ => return Err(invalid("the supported cap pick is not on a free edge")),
        };
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    let held = body.scx_held()?;
    let under = support.scx_held()?;
    let ids = edges.iter().map(|e| body.edge_id(*e)).collect::<Result<Vec<_>>>()?;
    let on = support.face_id(face)?;
    let done = with_cx(|cx| scx_repair::patch_on_face(held.brep(), &ids, under.brep(), on, Length::from_mm(tolerance), cx))
        .map_err(|e| invalid(format!("cannot cap the rim on the support face: {e}")))?;
    crate::scx::warned::say_all("cap", None, &done.done.report.warnings);
    let closed = Body::held(crate::scx::made(done.done.body, &done.done.changes, &[held]).map_err(KernelError::from)?);
    // The cap is the one face not from `body`.
    let history = closed.history().ok_or_else(|| invalid("the capped body has no history"))?;
    let caps: Vec<usize> = history
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { operand: 0, .. })))
        .map(|(k, _)| k)
        .collect();
    match caps.as_slice() {
        [cap] => taken(&closed, &[(*cap, false)]),
        _ => Err(invalid(format!("the capped body has {} new faces, not one", caps.len()))),
    }
}

/// The faces picked by points on them (each once, in the order picked); every face when no point
/// is given.
fn picked_faces(body: &Body, at: &[Vec3]) -> Result<Vec<usize>> {
    if at.len() > 10_000 {
        return Err(invalid("too many faces picked"));
    }
    if at.is_empty() {
        return Ok((0..body.face_count()).collect());
    }
    let mut chosen = Vec::new();
    for p in at {
        let i = nearest_face(body, *p)?;
        if !chosen.contains(&i) {
            chosen.push(i);
        }
    }
    Ok(chosen)
}

/// Faces of a body copied out as a surface body (faces picked by points on them). Its history is
/// over `[body]`: the faces and their edges are the body's.
pub fn copy_faces(body: &Body, at: &[Vec3]) -> Result<Body> {
    body.require_brep("copy faces")?;
    if at.is_empty() {
        return Err(invalid("pick the faces to copy"));
    }
    let chosen = picked_faces(body, at)?;
    taken(body, &chosen.into_iter().map(|f| (f, false)).collect::<Vec<_>>())
}

/// A body's faces as a surface body (main's `as_surface`, #35137): the same faces, edges and
/// vertices, every region empty space instead of material, so a closed solid becomes a closed
/// surface; a surface body comes back as it is. Its history is over `[body]`: each face and edge
/// the body's, kept.
///
/// # Errors
/// A mesh body; scx's refusal of the edit.
pub fn as_surface(body: &Body) -> Result<Body> {
    body.require_brep("as surface")?;
    let b = body.scx()?;
    let solid: Vec<scx_brep::RegionId> = b.regions().filter(|r| r.is_solid()).map(|r| r.id()).collect();
    if solid.is_empty() {
        return made_body(b.clone(), &Changes::default(), &[body]);
    }
    with_cx(|cx| {
        let mut draft = b.edit();
        for r in solid {
            if let Some(rec) = draft.region_mut(r) {
                rec.solid = false;
            }
        }
        let (brep, changes) = draft.finish(cx.doc).map_err(|e| scx_err("a solid as a surface", format!("{e:?}")))?;
        made_body(brep, &changes, &[body])
    })
}

/// [`as_surface`] undone (main's `fill_closed_shells`): the same faces, edges and vertices, the
/// space inside each closed shell material again, or empty where it lies in a shell around
/// material (a cavity). Open shells stay as they are. Its history is over `[body]`: each face and
/// edge the body's, kept.
///
/// A region is material when an odd number of walls lie between it and the outside: the walls are
/// the faces with another region behind them, so an open sheet, with one region on both sides, is
/// none.
///
/// # Errors
/// A mesh body; scx's refusal of the edit.
pub fn fill_closed_shells(body: &Body) -> Result<Body> {
    body.require_brep("fill closed shells")?;
    let b = body.scx()?;
    let Some(outside) = b.regions().find(|r| r.is_outside()).map(|r| r.id()) else {
        return made_body(b.clone(), &Changes::default(), &[body]);
    };
    // The regions either side of each wall.
    let mut beside: HashMap<scx_brep::RegionId, Vec<scx_brep::RegionId>> = HashMap::new();
    for f in b.faces() {
        let [front, back] = [scx_brep::FaceSide::Front, scx_brep::FaceSide::Back].map(|side| f.shell(side).region().id());
        if front != back {
            beside.entry(front).or_default().push(back);
            beside.entry(back).or_default().push(front);
        }
    }
    let mut material: HashMap<scx_brep::RegionId, bool> = HashMap::from([(outside, false)]);
    let mut queue = std::collections::VecDeque::from([(outside, false)]);
    while let Some((region, solid)) = queue.pop_front() {
        for next in beside.get(&region).into_iter().flatten() {
            if !material.contains_key(next) {
                material.insert(*next, !solid);
                queue.push_back((*next, !solid));
            }
        }
    }
    with_cx(|cx| {
        let mut draft = b.edit();
        for (region, solid) in material {
            if let Some(rec) = draft.region_mut(region) {
                rec.solid = solid;
            }
        }
        let (brep, changes) = draft.finish(cx.doc).map_err(|e| scx_err("a surface as a solid", format!("{e:?}")))?;
        made_body(brep, &changes, &[body])
    })
}

/// Face `face` of a body alone, as a surface body of one face (its edges and vertices only).
pub(crate) fn face_sheet(body: &Body, face: usize) -> Result<Body> {
    body.require_brep("face sheet")?;
    if face >= body.face_count() {
        return Err(invalid("the body has no such face"));
    }
    taken(body, &[(face, false)])
}

/// The faces of a surface body sewn between, by their edges: each edge's two faces when it has
/// two uses, of different faces.
fn face_pairs(body: &Body) -> Vec<(usize, usize)> {
    (0..body.edge_count())
        .filter_map(|e| match use_faces(body, e).as_slice() {
            [u, v] if u != v => Some((*u, *v)),
            _ => None,
        })
        .collect()
}

/// The faces a fillet or chamfer made, by the body's history (its rounds), in face order: each
/// face made from an edge, and each face that lies on no input face and borders one of those (a
/// corner the rounds meet at); refused when there are none, and when a face that borders no
/// round lies on no input face either (main's `rounds_of`).
fn rounds_of(body: &Body) -> Result<Vec<usize>> {
    let history = body.history().ok_or_else(|| invalid("the body has no history to tell its round by"))?;
    let from_edge = |f: &crate::history::FaceProv| f.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { .. }));
    let from_face = |f: &crate::history::FaceProv| f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. }));
    let by_edge: Vec<bool> = history.faces.iter().map(from_edge).collect();
    let mut borders_a_round = vec![false; history.faces.len()];
    for (u, v) in face_pairs(body) {
        for (x, y) in [(u, v), (v, u)] {
            if by_edge.get(y).copied().unwrap_or(false)
                && let Some(slot) = borders_a_round.get_mut(x)
            {
                *slot = true;
            }
        }
    }
    let mut rounds = Vec::new();
    for (k, f) in history.faces.iter().enumerate() {
        if from_edge(f) {
            rounds.push(k);
        } else if !from_face(f) {
            if !borders_a_round.get(k).copied().unwrap_or(false) {
                return Err(invalid("the rounded body's history does not say where one of its faces came from"));
            }
            rounds.push(k);
        }
    }
    if rounds.is_empty() {
        return Err(invalid("the body has no round"));
    }
    Ok(rounds)
}

/// The root of `k`'s set in the union-find forest `up`, halving the path on the way.
fn set_root(up: &mut [usize], mut k: usize) -> usize {
    while let Some(&p) = up.get(k).filter(|&&p| p != k) {
        let grand = up.get(p).copied().unwrap_or(p);
        if let Some(slot) = up.get_mut(k) {
            *slot = grand;
        }
        k = grand;
    }
    k
}

/// `i`'s and `j`'s sets in `up` joined under the smaller root.
fn set_join(up: &mut [usize], i: usize, j: usize) {
    let (ri, rj) = (set_root(up, i), set_root(up, j));
    if let Some(slot) = up.get_mut(ri.max(rj)) {
        *slot = ri.min(rj);
    }
}

/// The faces of a rounded body besides its rounds, in the pieces they make: faces that share an
/// edge are in one piece, and the rounds between two surfaces part them.
struct Pieces {
    /// Each face's piece (numbered in the order of each piece's first face), `None` for a round.
    piece: Vec<Option<usize>>,
    /// How many pieces there are.
    count: usize,
}

impl Pieces {
    fn of(body: &Body, rounds: &[usize]) -> Pieces {
        let n = body.face_count();
        let kept = |f: usize| f < n && !rounds.contains(&f);
        let mut up: Vec<usize> = (0..n).collect();
        for (u, v) in face_pairs(body) {
            if kept(u) && kept(v) {
                set_join(&mut up, u, v);
            }
        }
        let mut number: Vec<Option<usize>> = vec![None; n];
        let mut piece = vec![None; n];
        let mut count = 0;
        for f in (0..n).filter(|&f| kept(f)) {
            let k = set_root(&mut up, f);
            let id = match number.get(k).copied().flatten() {
                Some(id) => id,
                None => {
                    if let Some(slot) = number.get_mut(k) {
                        *slot = Some(count);
                    }
                    count += 1;
                    count - 1
                }
            };
            if let Some(slot) = piece.get_mut(f) {
                *slot = Some(id);
            }
        }
        Pieces { piece, count }
    }

    fn piece_of(&self, f: usize) -> Option<usize> {
        self.piece.get(f).copied().flatten()
    }
}

/// `rounds` in groups that share edges, each group in face order, the groups in the order of the
/// first input edge any of their faces was made from.
fn round_groups(body: &Body, rounds: &[usize]) -> Result<Vec<Vec<usize>>> {
    let history = body.history().ok_or_else(|| invalid("the body has no history to tell its round by"))?;
    let mut up: Vec<usize> = (0..rounds.len()).collect();
    for (u, v) in face_pairs(body) {
        if let (Some(i), Some(j)) = (rounds.iter().position(|&f| f == u), rounds.iter().position(|&f| f == v)) {
            set_join(&mut up, i, j);
        }
    }
    let seam_of = |face: usize| {
        history
            .faces
            .get(face)
            .and_then(|f| f.origins.iter().filter_map(|o| if let FaceOrigin::Edge { edge, .. } = o { Some(*edge) } else { None }).min())
    };
    let mut groups: Vec<(Option<usize>, Vec<usize>)> = Vec::new();
    for (i, &face) in rounds.iter().enumerate() {
        let root = set_root(&mut up, i);
        let root_face = rounds.get(root).copied().ok_or_else(|| invalid("round group"))?;
        match groups.iter_mut().find(|(_, g)| g.first() == Some(&root_face)) {
            Some((seam, g)) => {
                g.push(face);
                *seam = match (*seam, seam_of(face)) {
                    (Some(x), Some(y)) => Some(x.min(y)),
                    (x, y) => x.or(y),
                };
            }
            None => groups.push((seam_of(face), vec![face])),
        }
    }
    groups.sort_by_key(|(seam, _)| seam.unwrap_or(usize::MAX));
    Ok(groups.into_iter().map(|(_, g)| g).collect())
}

/// The faces of a surface body rounded between two surfaces along one seam or more, as surface
/// bodies: the surface at `a` (every face joined to the face nearest `a` other than through the
/// rounds), then the rounds, rounds that share an edge together as one body, in the order of the
/// seam edges they were made from. Their histories are over `[body]`. A point nearer a round than
/// its own face, two points on one piece, and a body whose faces besides the rounds make more
/// than two pieces are refused (main's multi-seam `rounded_parts`).
pub fn rounded_parts(body: &Body, a: Vec3, b: Vec3) -> Result<(Body, Vec<Body>)> {
    body.require_brep("rounded parts")?;
    let rounds = rounds_of(body)?;
    let pieces = Pieces::of(body, &rounds);
    let (fa, _) = picks_off_the_rounds(body, a, b, &rounds, &pieces)?;
    if pieces.count > 2 {
        return Err(invalid(format!(
            "the body is not two surfaces and the rounds between them: its faces besides the rounds are {} separate pieces (a surface cut into more than one piece, or a body of separate sheets), which only trim `both` keeps",
            pieces.count
        )));
    }
    let piece = pieces.piece_of(fa).ok_or_else(|| invalid("the face at the first point is a round"))?;
    let faces: Vec<(usize, bool)> = (0..body.face_count()).filter(|&f| pieces.piece_of(f) == Some(piece)).map(|f| (f, false)).collect();
    let face = taken(body, &faces)?;
    let groups =
        round_groups(body, &rounds)?.iter().map(|g| taken(body, &g.iter().map(|&k| (k, false)).collect::<Vec<_>>())).collect::<Result<Vec<_>>>()?;
    Ok((face, groups))
}

/// How many separate pieces the faces of `body` make: faces that share an edge are in one piece.
///
/// # Errors
/// A mesh body.
pub fn face_pieces(body: &Body) -> Result<usize> {
    body.require_brep("face pieces")?;
    Ok(Pieces::of(body, &[]).count)
}

/// The faces at `a` and `b` of a surface body rounded between two surfaces, refused as
/// [`rounded_parts`] refuses them, for a body that is kept whole.
pub fn check_round_picks(body: &Body, a: Vec3, b: Vec3) -> Result<()> {
    body.require_brep("rounded picks")?;
    let rounds = rounds_of(body)?;
    picks_off_the_rounds(body, a, b, &rounds, &Pieces::of(body, &rounds)).map(|_| ())
}

/// The faces nearest `a` and `b`, when neither is one of `rounds` and they lie on different
/// `pieces`.
fn picks_off_the_rounds(body: &Body, a: Vec3, b: Vec3, rounds: &[usize], pieces: &Pieces) -> Result<(usize, usize)> {
    let (fa, fb) = (nearest_face(body, a)?, nearest_face(body, b)?);
    if rounds.contains(&fa) || rounds.contains(&fb) {
        return Err(invalid("pick a point on each surface that is farther from the seam than the radius"));
    }
    if pieces.piece_of(fa) == pieces.piece_of(fb) {
        return Err(invalid(
            "the body is not two surfaces and the rounds between them: the faces at the two points are joined other than through the rounds (pick a point on each surface)",
        ));
    }
    Ok((fa, fb))
}

/// A body's faces taken apart: each picked face (by points on it; every face when none are given)
/// its own surface body, and the faces left, if any, one surface body. Histories are over
/// `[body]`: each face is the body's.
pub fn unstitch(body: &Body, at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    body.require_brep("unstitch")?;
    let n = body.face_count();
    if n < 2 {
        return Err(invalid("the body has one face: nothing to unstitch"));
    }
    let chosen = picked_faces(body, at)?;
    let pieces = chosen.iter().map(|f| taken(body, &[(*f, false)])).collect::<Result<Vec<_>>>()?;
    let rest: Vec<(usize, bool)> = (0..n).filter(|f| !chosen.contains(f)).map(|f| (f, false)).collect();
    let rest = if rest.is_empty() { None } else { Some(taken(body, &rest)?) };
    Ok((pieces, rest))
}

/// A body opened along the picked edges (by points on them): each picked edge, shared by two or
/// more faces, becomes an open edge of each face, and its ends come apart where the faces round
/// them no longer join (main's #35672). Nothing else changes: the faces, their surfaces and every
/// curve are the body's own. A solid opened is a surface body. The faces stay one body unless the
/// cuts separate a set of joined faces: each set cut off it (all but the one holding its first
/// face) is a surface body of its own, in the order of its first face, and the faces left are one
/// body. Histories are over `[body]`: each face is the body's, each edge the body's edge it is or
/// was opened from.
///
/// scx has no edit that opens an edge: the faces are taken apart and sewn again along every edge
/// but the picked ones (`scx_stitch::stitch_along`), and the open edges are counted afterwards.
///
/// # Errors
/// No point, a point near no edge, an edge that bounds one face only (open already), a solid with
/// a cavity (whose closed inner shell would read as a solid of its own), a mesh body; not
/// supported yet: a face's own seam.
pub fn unstitch_edges(body: &Body, at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    body.require_brep("unstitch")?;
    if at.is_empty() {
        return Err(invalid("pick the edges to open"));
    }
    if at.len() > 10_000 {
        return Err(invalid("too many edges picked"));
    }
    if body.scx()?.regions().any(|r| r.is_solid() && r.shells().nth(1).is_some()) {
        return Err(invalid("the body is a solid with a cavity: unstitch its faces first"));
    }
    let mut opened: BTreeSet<usize> = BTreeSet::new();
    for p in at {
        let e = edge_near(body, *p).ok_or_else(|| invalid(format!("no edge at {p}")))?;
        let faces = use_faces(body, e);
        if faces.len() < 2 {
            let site = crate::failure::location::Site { point: Some(*p), edge: Some(e), body: Some(body.clone()), ..Default::default() };
            return Err(invalid(format!("the edge at ({:.3}, {:.3}, {:.3}) bounds one face only: it is open already", p.x, p.y, p.z)).at(site));
        }
        if faces.iter().enumerate().any(|(i, f)| faces.iter().skip(i + 1).any(|g| f == g)) {
            return Err(unported(Gap::SheetsAndWires, "opening a face along its own seam: split the face there instead").into());
        }
        opened.insert(e);
    }
    let whole = joined_sets(body, |_| true);
    let cut = joined_sets(body, |e| !opened.contains(&e));
    // The faces left: each set of joined faces holding the first face of a set joined before.
    let (mut left, mut cut_off): (Vec<usize>, Vec<Vec<usize>>) = (Vec::new(), Vec::new());
    for set in cut {
        if set.first().is_some_and(|f| whole.iter().any(|w| w.first() == Some(f))) {
            left.extend(set);
        } else {
            cut_off.push(set);
        }
    }
    left.sort_unstable();
    let pieces = cut_off.iter().map(|set| opened_piece(body, set, &opened)).collect::<Result<Vec<_>>>()?;
    Ok((pieces, Some(opened_piece(body, &left, &opened)?)))
}

/// The sets of faces of `body` joined through the edges `through` takes, each ascending, in the
/// order of their first faces.
fn joined_sets(body: &Body, through: impl Fn(usize) -> bool) -> Vec<Vec<usize>> {
    let n = body.face_count();
    let mut up: Vec<usize> = (0..n).collect();
    let root = |up: &[usize], mut f: usize| {
        while let Some(&g) = up.get(f)
            && g != f
        {
            f = g;
        }
        f
    };
    for e in (0..body.edge_count()).filter(|&e| through(e)) {
        let faces = use_faces(body, e);
        for pair in faces.windows(2) {
            let [a, b] = [pair[0], pair[1]].map(|f| root(&up, f));
            // The lower face stays the root, so a set is known by its first face.
            if let Some(slot) = up.get_mut(a.max(b)) {
                *slot = a.min(b);
            }
        }
    }
    let mut sets: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for f in 0..n {
        sets.entry(root(&up, f)).or_default().push(f);
    }
    sets.into_values().collect()
}

/// The faces `set` of `body` as a surface body, joined as they are but along the edges `opened`:
/// one face of each such edge is taken apart from the others and sewn back along its other edges.
fn opened_piece(body: &Body, set: &[usize], opened: &BTreeSet<usize>) -> Result<Body> {
    let within = |e: usize| -> Vec<usize> { use_faces(body, e).into_iter().filter(|f| set.contains(f)).collect() };
    // Every face of an opened edge but one is a sheet of its own.
    let mut single: BTreeSet<usize> = BTreeSet::new();
    for &e in opened {
        for f in within(e).into_iter().filter(|f| !single.contains(f)).skip(1).collect::<Vec<_>>() {
            single.insert(f);
        }
    }
    let rest: Vec<usize> = set.iter().copied().filter(|f| !single.contains(f)).collect();
    let mut groups: Vec<Vec<usize>> = if rest.is_empty() { Vec::new() } else { vec![rest] };
    groups.extend(single.iter().map(|f| vec![*f]));
    let mut sheets = groups
        .iter()
        .map(|g| holding_nothing(taken(body, &g.iter().map(|f| (*f, false)).collect::<Vec<_>>())?, &[body]))
        .collect::<Result<Vec<_>>>()?;
    let made = if sheets.len() == 1 {
        sheets.pop().ok_or_else(|| failed("opening an edge left no faces"))?
    } else {
        let sheet_of = |f: usize| groups.iter().position(|g| g.contains(&f));
        let mut seams = Vec::new();
        for e in (0..body.edge_count()).filter(|e| !opened.contains(e)) {
            let on: Vec<usize> = within(e).into_iter().filter_map(sheet_of).collect();
            // Faces taken out of a body keep its edges' ids, the edge running the same way.
            let id = body.edge_id(e)?;
            for (i, &a) in on.iter().enumerate() {
                for &b in on.iter().skip(i + 1).filter(|b| **b != a) {
                    seams.push(scx_stitch::Seam { sheets: [a, b], edges: [id, id] });
                }
            }
        }
        let breps = sheets.iter().map(Body::scx).collect::<Result<Vec<_>>>()?;
        let sewn = with_cx(|cx| scx_stitch::stitch_along(&breps, &seams, Length::from_mm(0.0), scx_stitch::Want::Sheets, cx))
            .map_err(|e| scx_err("unstitch: the faces beside an opened edge", e))?;
        let refs: Vec<&Body> = sheets.iter().collect();
        let made = made_body(sewn.done.body, &sewn.done.changes, &refs)?;
        let no_history = || failed("unstitch: the opened body has no history");
        let parts = sheets.iter().map(|s| s.history().ok_or_else(no_history)).collect::<Result<Vec<_>>>()?;
        let history = made.history().ok_or_else(no_history)?.clone().over(&parts)?;
        made.with_history(history, &[body])?
    };
    // Every edge the picks don't name is joined as it was.
    let want: usize = (0..body.edge_count())
        .map(|e| match within(e).len() {
            n if opened.contains(&e) => n,
            1 => 1,
            _ => 0,
        })
        .sum();
    let open = made.open_edge_count()?;
    if open != want || made.face_count() != set.len() {
        return Err(failed(format!("unstitch: the opened body has {open} open edges, not {want}")));
    }
    Ok(made)
}

/// `body`, made from `operands`, holding nothing: a surface where its shells close
/// ([`as_surface`]), its faces, edges and history as they were.
fn holding_nothing(body: Body, operands: &[&Body]) -> Result<Body> {
    if body.material_region_count() == 0 {
        return Ok(body);
    }
    Ok(crate::record::after(as_surface(&body)?, &body, &crate::record::counts(operands)))
}

/// A surface body with the picked faces (by points on them; every face when none are given) turned
/// over. A solid is refused (its faces face out). The history is over `[body]`.
pub fn reverse_faces(body: &Body, at: &[Vec3]) -> Result<Body> {
    body.require_brep("reverse normal")?;
    if !body.is_surface() {
        return Err(invalid("a solid's faces face out: unstitch it into surfaces first"));
    }
    let chosen = picked_faces(body, at)?;
    taken(body, &(0..body.face_count()).map(|f| (f, chosen.contains(&f))).collect::<Vec<_>>())
}

/// The faces of sheet body `was` that `now` has in the same place facing the other way: each face's
/// index in `was` and the point inside it that was looked at. A face that could not be compared is
/// not listed: [`sheet_facings`] tells it apart. None for a solid (its faces face out) or a mesh.
pub fn faces_turned_over(was: &Body, now: &Body) -> Vec<(usize, Vec3)> {
    sheet_facings(was, now).turned
}

/// How the faces of one sheet body face in another ([`sheet_facings`]). A face in neither list
/// faces the same way in both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetFacings {
    /// The faces that face the other way, each with the point inside it that was looked at.
    pub turned: Vec<(usize, Vec3)>,
    /// The faces whose facing could not be compared: the other body has no face there, or faces
    /// there that face opposite ways, or a side that can't be read.
    pub unavailable: Vec<usize>,
}

/// Which way each face of sheet body `was` faces in `now`, at a point inside it. Empty for a solid
/// or a mesh, on either side.
pub fn sheet_facings(was: &Body, now: &Body) -> SheetFacings {
    let mut out = SheetFacings::default();
    if !was.is_surface() || !now.is_surface() {
        return out;
    }
    let reach = was.tolerance().max(now.tolerance()).max(1e-6);
    // A body that states a loose tolerance may have the same face a little further off: it is looked
    // for within what is stated, but never further than this (mm).
    const LOOSE: f64 = 0.01;
    let stated = |b: &Body| (0..b.vertex_count()).filter_map(|v| b.vertex_tolerance(v)).fold(0.0, f64::max);
    let loose = stated(was).max(stated(now)).min(LOOSE);
    // `Some(None)`: the same way.
    let compare = |face: usize| -> Option<Option<Vec3>> {
        let p = was.point_inside_face(face).ok()?;
        let up = xv(was.face_normal_at(face, p).ok()??);
        // How face `g` of `now` faces at `p`, against this one.
        let faces = |g: usize| now.face_normal_at(g, p).ok().flatten().map(|n| up.alignment(xv(n), std::f64::consts::FRAC_PI_3));
        // Most often the same face has the same number: no search then.
        if matches!(now.point_lies_on_face(face, p, reach), Ok(Some(_))) && faces(face) == Some(Alignment::Same) {
            return Some(None);
        }
        let mut there: Vec<_> = now.faces_within(p, reach).ok()?.iter().map(|(g, _)| faces(*g)).collect();
        if there.is_empty() && loose > reach {
            // `p` is not on such a face, which has a normal only where it is: at its nearest point.
            let across = |g: usize| -> Option<Alignment> {
                let foot = Vec3::from(now.closest_to_point(&[g], &[], p.into()).ok()??.to);
                now.face_normal_at(g, foot).ok().flatten().map(|n| up.alignment(xv(n), std::f64::consts::FRAC_PI_3))
            };
            there = now.faces_within(p, loose).ok()?.iter().map(|(g, _)| across(*g)).collect();
        }
        let all = |way: Alignment| !there.is_empty() && there.iter().all(|f| *f == Some(way));
        if all(Alignment::Opposite) { Some(Some(p)) } else { all(Alignment::Same).then_some(None) }
    };
    for face in 0..was.face_count() {
        match compare(face) {
            Some(Some(p)) => out.turned.push((face, p)),
            Some(None) => {}
            None => out.unavailable.push(face),
        }
    }
    out
}

/// Whether every face of sheet body `body` lies, facing either way, on a face of one of `others` in
/// the same place, or one of theirs lies on it (a sheet trimmed or grown since). A face with no
/// point inside it to look at is not shown.
pub fn every_face_shown(body: &Body, others: &[&Body]) -> bool {
    // A point inside `face` of `a` lies on a face of `b` that is tangent to it there; `on`: on
    // that face alone.
    let lies = |a: &Body, face: usize, b: &Body, on: Option<usize>| -> bool {
        let reach = a.tolerance().max(b.tolerance()).max(1e-6);
        let Ok(p) = a.point_inside_face(face) else { return false };
        let Ok(Some(up)) = a.face_normal_at(face, p) else { return false };
        let tangent = |g: usize| {
            let there = b.face_normal_at(g, p).ok().flatten().map(|n| xv(up).alignment(xv(n), std::f64::consts::FRAC_PI_3));
            matches!(there, Some(Alignment::Same | Alignment::Opposite))
        };
        match on {
            Some(g) => matches!(b.point_lies_on_face(g, p, reach), Ok(Some(_))) && tangent(g),
            None => b.faces_within(p, reach).is_ok_and(|there| there.iter().any(|(g, _)| tangent(*g))),
        }
    };
    (0..body.face_count())
        .all(|f| others.iter().any(|other| lies(body, f, other, None) || (0..other.face_count()).any(|g| lies(other, g, body, Some(f)))))
}

/// A body with some of its faces (indices in its face order) taken away and the gap left open
/// (`scx_local::remove_faces`). Deleting every face is refused. The history is over `[body]`.
pub fn remove_faces(body: &Body, faces: &[usize]) -> Result<Body> {
    Ok(faces_taken_away(body, faces)?.inherit_split_lines(&[body]))
}

/// [`remove_faces`] without the body's split lines: for a step inside another operation whose
/// body carries lines that operation does not keep (a Surface Trim's split, whose new edges are
/// its cut, not lines split on purpose).
pub(crate) fn faces_taken_away(body: &Body, faces: &[usize]) -> Result<Body> {
    body.require_brep("Delete Face")?;
    if faces.is_empty() {
        return Err(invalid("no faces given"));
    }
    if (0..body.face_count()).all(|f| faces.contains(&f)) {
        return Err(invalid("that would delete every face of the body: to remove the body, select the body itself (not its faces) and delete it"));
    }
    let ids = faces.iter().map(|f| body.face_id(*f)).collect::<Result<Vec<_>>>()?;
    let r = with_cx(|cx| scx_local::remove_faces(body.scx()?, &ids, cx).map_err(|e| scx_err("Delete Face", e)))?;
    made_body(r.done.body, &r.done.changes, &[body])
}

/// Why an emboss on a freeform face has no slab of only the part of the face under its profiles
/// ([`emboss_slab_under`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoCroppedSlab {
    /// A piece of the face under the profiles reaches a pole, where the face cannot be offset.
    Pole,
    /// The pick is as near two sides of the body under a profile.
    TwoSides,
    /// No piece of the face was found under the profiles, or no slab came of those found.
    NoPiece,
}

/// The slab between offsets `lo` and `hi` of only the part of freeform face `face` of `body`
/// under the profiles `regions` on `plane`, picked near `at` (main's #21347 emboss of a large
/// freeform face; `scx_offset::slab_under`, the pin's `emboss_slab_under`): the body cut to the
/// profiles' boxes widened by `hi - lo`, the piece of the face nearest `at` under each, offset by
/// `lo` and thickened out by `hi - lo`. The slab has no history: the caller joins it to the body.
///
/// # Errors
/// Bad input (no profiles, `lo` and `hi` not finite or not in order, a face that is not one of
/// `body`'s), or the cut, the offset or the thicken refused.
pub fn emboss_slab_under(
    body: &Body,
    face: usize,
    at: Vec3,
    plane: &Plane,
    regions: &[Region2],
    lo: f64,
    hi: f64,
) -> Result<std::result::Result<Body, NoCroppedSlab>> {
    body.require_brep("emboss")?;
    if regions.is_empty() || !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Err(invalid("an emboss needs profiles and a height range from low to high"));
    }
    let id = body.face_id(face)?;
    let frame = crate::route::planar::frame(plane).ok_or_else(|| invalid("the emboss's sketch plane has no frame"))?;
    // The profiles at the body's own resolution, as the slab is cut from that body.
    let res = body.scx()?.resolution();
    let profiles = regions.iter().map(|r| crate::prism::loose::checked(r, res)).collect::<Result<Vec<_>>>()?;
    let at = crate::scx::point([at.x, at.y, at.z]);
    let slab = with_cx(|cx| scx_offset::slab_under(body.scx()?, id, at, &frame, &profiles, lo, hi, cx).map_err(|e| scx_err("emboss", e)))?;
    Ok(match slab {
        Ok(brep) => Ok(Body::of_brep(brep)),
        Err(scx_offset::NoCroppedSlab::Pole) => Err(NoCroppedSlab::Pole),
        Err(scx_offset::NoCroppedSlab::TwoSides) => Err(NoCroppedSlab::TwoSides),
        Err(scx_offset::NoCroppedSlab::NoPiece) => Err(NoCroppedSlab::NoPiece),
    })
}

/// The faces of edge `e`'s uses in `sewn`, one per use.
pub(crate) fn use_faces(sewn: &Body, e: usize) -> Vec<usize> {
    sewn.topology().edge_uses(e).into_iter().flatten().map(|u| u.face as usize).collect()
}

/// Which of the bodies sewn into `sewn` its face `face` came from; `None` where its history does not
/// say, or names several.
fn sewn_from(sewn: &Body, face: usize) -> Option<usize> {
    let mut operands = sewn.history()?.faces.get(face)?.origins.iter().filter_map(|o| match o {
        crate::history::FaceOrigin::Face { operand, .. } => Some(*operand),
        _ => None,
    });
    let first = operands.next()?;
    operands.all(|o| o == first).then_some(first)
}

/// Whether a surface body sewn from several (by [`stitch`], whose history it carries) has an edge that
/// joins faces of two of them. More than two faces may share it (scx D194): two parts of one sheet and
/// another that ends on the line between them. That edge joins them, though it is no seam a blend can
/// run along ([`sewn_seams`]).
///
/// # Errors
/// A mesh body; a body whose history does not say where the faces at an edge came from.
pub fn sewn_meet(sewn: &Body) -> Result<bool> {
    sewn.require_brep("sewn seams")?;
    for e in 0..sewn.topology().edge_count() {
        let faces = use_faces(sewn, e);
        let from: Option<Vec<usize>> = faces.iter().map(|f| sewn_from(sewn, *f)).collect();
        match from {
            Some(from) if from.windows(2).any(|w| matches!(w, [a, b] if a != b)) => return Ok(true),
            None if faces.len() > 1 => return Err(invalid("the sewn body's history does not say which surface each face was sewn from")),
            _ => {}
        }
    }
    Ok(false)
}

/// The seams of a surface body sewn from two (by [`stitch`], whose history it carries): each
/// seam its edges between a face sewn from the first body and a face sewn from the second (in
/// the body's edge order), edges that meet at a vertex, directly or through other such edges, in
/// one seam; the seams in the order of their first edge. Each body's own edges (a crease, or a
/// periodic face's own seam) and free edges are no seam's (main's `sewn_seams`, Surface
/// Fillet/Chamfer of a multi-face seam). Without the history saying which body a face was sewn
/// from, a body of two faces has every edge between them as its seam; a body of more faces is
/// refused.
///
/// # Errors
/// A mesh body; a body of more than two faces whose history does not say where each came from.
pub fn sewn_seams(sewn: &Body) -> Result<Vec<Vec<usize>>> {
    sewn.require_brep("sewn seams")?;
    let topology = sewn.topology();
    let two_faces = topology.face_count() == 2;
    let mut seam_edges = Vec::new();
    for e in 0..topology.edge_count() {
        let [u, v] = use_faces(sewn, e)[..] else { continue };
        if u == v {
            continue;
        }
        let across = match (sewn_from(sewn, u), sewn_from(sewn, v)) {
            (Some(ou), Some(ov)) => ou != ov,
            _ if two_faces => true,
            _ => {
                return Err(invalid(
                    "the sewn body's history does not say which surface each face was sewn from, so its seams can't be told from a surface's own edges",
                ));
            }
        };
        if across {
            seam_edges.push(e);
        }
    }
    // Edges that share a vertex are one seam: each edge joined to the first seam edge seen at
    // each of its vertices, the smaller root kept.
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while let Some(&next) = up.get(i) {
            if next == i {
                break;
            }
            i = next;
        }
        i
    }
    let mut up: Vec<usize> = (0..seam_edges.len()).collect();
    let mut at_vertex: std::collections::BTreeMap<u32, usize> = std::collections::BTreeMap::new();
    for (i, &e) in seam_edges.iter().enumerate() {
        let Some(ends) = topology.edge_vertices(e) else { continue };
        for v in ends {
            match at_vertex.get(&v).copied() {
                Some(j) => {
                    let (ri, rj) = (root(&mut up, i), root(&mut up, j));
                    if let Some(slot) = up.get_mut(ri.max(rj)) {
                        *slot = ri.min(rj);
                    }
                }
                None => {
                    at_vertex.insert(v, i);
                }
            }
        }
    }
    let mut seams: Vec<Vec<usize>> = Vec::new();
    let mut seam_of_root: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for (i, &e) in seam_edges.iter().enumerate() {
        let k = root(&mut up, i);
        match seam_of_root.get(&k).and_then(|&s| seams.get_mut(s)) {
            Some(seam) => seam.push(e),
            None => {
                seam_of_root.insert(k, seams.len());
                seams.push(vec![e]);
            }
        }
    }
    Ok(seams)
}

/// Whether two surface bodies sewn into `sewn` (by [`stitch`], whose history it carries) were
/// sewn along whole edges: no edge of either input is sewn in part and left free in part (as a
/// cut edge longer than the edge it meets is, split where the shorter one ends; main's
/// `sewn_along_whole_edges`).
///
/// # Errors
/// A body with no history.
pub fn sewn_along_whole_edges(sewn: &Body) -> Result<bool> {
    let history = sewn.history().ok_or_else(|| invalid("the sewn body has no history"))?;
    let inputs = |e: usize| {
        history.edges.get(e).into_iter().flat_map(|h| h.origins.iter()).filter_map(|o| match o {
            crate::history::EdgeOrigin::Edge { operand, edge } => Some((*operand, *edge)),
            crate::history::EdgeOrigin::Meet { .. } => None,
        })
    };
    let mut sewn_inputs = BTreeSet::new();
    let mut free_inputs = BTreeSet::new();
    for e in 0..sewn.topology().edge_count() {
        match use_faces(sewn, e)[..] {
            [u, v] if u != v => sewn_inputs.extend(inputs(e)),
            [_] => free_inputs.extend(inputs(e)),
            _ => {}
        }
    }
    Ok(sewn_inputs.is_disjoint(&free_inputs))
}

/// The faces of `solid` that a seam with `sheet` runs across, copied out as one surface body: the
/// face picked at `at` ([`nearest_face`]) and every face joined to it by an edge through faces
/// the sheet cuts through ([`faces_cut`]) or the seam runs straight on into ([`Seam::runs_into`]: a
/// sheet that only rests on the next face of a split one, or ends inside it); a face the sheet only
/// touches (from the side cut away, or along an edge it ends on, as a wall of the pocket the sheet
/// stands in) is not one. `kept` is the point on the part of the
/// sheet that stays. The faces keep `solid`'s order and the history is over `[solid]`, as
/// [`copy_faces`]'s is. `None` where the sheet cuts the picked face alone, or not even that one.
/// With `extend`, a sheet that stops short of the picked face is first extended to it, as
/// [`crate::mutual_trim`] extends it: a face its extension ends on or cuts through is crossed. An
/// arch short of the faces at both its ends comes down to them at both, so the faces under each
/// foot are crossed, not only those under the nearer one, and the first side it is extended at
/// besides the nearest is told with them. With [`ShortSides::Nearest`] it is extended at the
/// nearest alone, for a trim that does so.
pub fn faces_crossed_from(
    solid: &Body,
    sheet: &Body,
    at: Vec3,
    kept: Vec3,
    extend: bool,
    sides: ShortSides,
) -> Result<Option<(Body, Option<FurtherSide>)>> {
    solid.require_brep("faces a seam crosses")?;
    sheet.require_brep("faces a seam crosses")?;
    let start = nearest_face(solid, at)?;
    let rim: Vec<usize> = (0..sheet.edge_count()).filter(|&e| use_faces(sheet, e).len() == 1).collect();
    let touch = (solid.size() + sheet.size()) * 1e-6 + 1e-9;
    // Extended, the sheet ends on the picked face, so its own edges as they were are what a cut
    // must keep clear of, not the ones it grew.
    let clear = Rim { sheet, edges: &rim };
    let picked = face_sheet(solid, start)?;
    let mut grown = if extend { crate::surface_trim::extended_to_face(sheet, &picked)? } else { None };
    let mut further = None;
    // Which other sides of the sheet come down depends on the faces cut, and which faces are
    // crossed on the sides that came down: each pass adds a side and keeps those before, so this
    // ends. (A side that meets none of the faces found adds none; the trim lets it go.) Only the
    // first pass may let the nearest go, where it can't be grown together with the others.
    // What refuses a further side leaves the faces found before it, as the nearest side's stand alone.
    let mut found: Option<Vec<usize>> = None;
    let faces = loop {
        let faces = match (crossed_by(solid, grown.as_ref().map_or(sheet, |g| &g.body), &clear, start, kept, touch), found.take()) {
            (Ok(faces), _) => faces,
            (Err(e), Some(before)) if !crate::surface_trim::halted(&e) => break before,
            (Err(e), _) => return Err(e),
        };
        let Some(g) = grown.as_ref().filter(|_| sides == ShortSides::Every) else { break faces };
        let taken = if faces.len() < 2 { picked.clone() } else { copied(solid, &faces)? };
        let Some((on, first)) = crate::surface_trim::grown_on_for(sheet, g, &picked, &taken, at, further.is_none())? else { break faces };
        found = Some(faces);
        grown = Some(on);
        further =
            further.or(Some(FurtherSide { surface: "first", at: Some(first), left_short: None, nearest_let_go: false, there: OtherThere::Cut }));
    };
    if faces.len() < 2 {
        return Ok(None);
    }
    Ok(Some((copied(solid, &faces)?, further)))
}

/// The faces `faces` of `solid`, in face order, as one surface body, its history over `[solid]`.
fn copied(solid: &Body, faces: &[usize]) -> Result<Body> {
    let picked: Vec<(usize, bool)> = faces.iter().map(|f| (*f, false)).collect();
    taken(solid, &picked)
}

/// The face `start` of `solid` and every face joined to it that the seam with `sheet_now` (the
/// sheet, extended or not) runs across, in face order ([`faces_crossed_from`]); `clear` the open
/// edges of the sheet before it was extended.
fn crossed_by(solid: &Body, sheet_now: &Body, clear: &Rim<'_>, start: usize, kept: Vec3, touch: f64) -> Result<Vec<usize>> {
    let all: Vec<usize> = (0..solid.face_count()).collect();
    let mut cut = vec![false; all.len()];
    for face in 0..sheet_now.face_count() {
        let tool = crate::splitface::SplitTool::Face { body: sheet_now, face };
        match faces_cut(solid, &all, &tool, sheet_now, clear, touch)? {
            Some(by_face) => cut.iter_mut().zip(by_face).for_each(|(c, p)| *c |= p),
            // One face the tool stops inside refuses the split of them all: each face alone.
            None => {
                for f in &all {
                    if let (Some(c), Some(by_face)) = (cut.get_mut(*f), faces_cut(solid, &[*f], &tool, sheet_now, clear, touch)?) {
                        *c |= by_face.get(*f).copied().unwrap_or(false);
                    }
                }
            }
        }
    }
    let seam = Seam::new(solid, sheet_now, start, kept, touch)?;
    let mut met = cut.get(start).copied().unwrap_or(false);
    for e in crate::surface_kind::face_edge_indices(solid, start) {
        met = met || seam.runs_into(e, None, start)?;
    }
    // Where the seam only comes up to the picked face's edge (it ends on a split line, or within
    // the touch distance past it), it is the seam of the face it runs straight on into from there:
    // the picked face alone would take a round of no length to speak of.
    if !met {
        cut.fill(false);
    }
    let mut faces = vec![start];
    let mut next = 0;
    while let Some(&f) = faces.get(next) {
        next += 1;
        for n in crate::surface_kind::face_neighbours(solid, f) {
            if faces.contains(&n) {
                continue;
            }
            let mut on = cut.get(n).copied().unwrap_or(false);
            if !on {
                let beside = crate::surface_kind::face_edge_indices(solid, n);
                for e in crate::surface_kind::face_edge_indices(solid, f).into_iter().filter(|e| beside.contains(e)) {
                    on = on || seam.runs_into(e, Some(f), n)?;
                }
            }
            if on {
                faces.push(n);
            }
        }
    }
    faces.sort_unstable();
    Ok(faces)
}

/// The seam of two faces with a sheet runs straight on where its directions in them are within
/// this angle (radians) of each other: over a split line, or into a face that meets the other
/// tangent.
const STRAIGHT: f64 = 5e-3;

/// A seam of `solid` with `sheet` followed over the solid's edges ([`faces_crossed_from`]).
struct Seam<'a> {
    solid: &'a Body,
    sheet: &'a Body,
    /// 1 where the sheet's kept part stands outside the solid, -1 where it lies inside.
    side: f64,
    touch: f64,
    /// How far into a face the seam is followed: the longest step first, then shorter ones, for a
    /// sheet that ends just past the edge.
    steps: Vec<f64>,
}

impl<'a> Seam<'a> {
    /// The seam from the face `start`, the sheet kept at `kept`.
    fn new(solid: &'a Body, sheet: &'a Body, start: usize, kept: Vec3, touch: f64) -> Result<Self> {
        use crate::distance::{Members, point_closest};
        let foot = point_closest(kept, solid, Members::Faces(&[start]))?.map_or(kept, |c| c.to);
        let inside = Self::normal(solid, start, foot)?.is_some_and(|n| crate::seam_ends::lies_behind(kept, foot, n));
        let mut steps = vec![solid.size().min(sheet.size()) * 1e-3];
        while let Some(shorter) = steps.last().map(|s| s * 0.25).filter(|s| *s > touch) {
            steps.push(shorter);
        }
        if steps.last().is_some_and(|s| *s > touch) {
            steps.push(touch);
        }
        Ok(Seam { solid, sheet, side: if inside { -1.0 } else { 1.0 }, touch, steps })
    }

    /// The normal of a face at a point of it; none where it has none (an apex).
    fn normal(body: &Body, face: usize, at: Vec3) -> Result<Option<Vec3>> {
        match body.face_normal_at(face, at) {
            Err(KernelError::Invalid(_)) => Ok(None),
            n => n,
        }
    }

    /// Whether the seam runs from where the sheet meets the edge `edge` on into `face` beside it:
    /// a step on from there along both surfaces is a point of the face, off its edges, and of
    /// the sheet, and the sheet stands there on the side it is kept on (or passes through). The
    /// step is tried down to the touch distance, so a sheet that ends just past the edge counts. A
    /// sheet as wide as the solid touches the solid's sides too, from the side cut away. Coming
    /// from the face `from`, the seam must run straight on across the edge ([`STRAIGHT`]): at a
    /// corner of the solid a sheet that does not cut the next face only rests its side on it.
    fn runs_into(&self, edge: usize, from: Option<usize>, face: usize) -> Result<bool> {
        use crate::distance::{Members, edges_closest, point_closest};
        let all: Vec<usize> = (0..self.sheet.face_count()).collect();
        let Some(meet) = edges_closest(self.solid, &[edge], self.sheet, Members::Faces(&all))?.filter(|c| c.distance <= self.touch) else {
            return Ok(false);
        };
        let Some(normal) = Self::normal(self.solid, face, meet.from)? else { return Ok(false) };
        let left = match from {
            Some(from) => match Self::normal(self.solid, from, meet.from)? {
                Some(n) => Some(n),
                None => return Ok(false),
            },
            None => None,
        };
        let bounds = crate::surface_kind::face_edge_indices(self.solid, face);
        let apart = |p: Vec3, of: &Body, to: Members| -> Result<f64> { Ok(point_closest(p, of, to)?.map_or(f64::INFINITY, |c| c.distance)) };
        for &f in &all {
            if apart(meet.from, self.sheet, Members::Faces(&[f]))? > self.touch {
                continue;
            }
            let Some(across) = Self::normal(self.sheet, f, meet.to)? else { continue };
            let Some(along) = crate::seam_ends::seam_direction(across, normal) else { continue };
            if left.is_some_and(|n| !crate::seam_ends::seam_runs_straight_on(across, n, normal, STRAIGHT)) {
                continue;
            }
            for (step, way) in self.steps.iter().flat_map(|&s| [(s, s), (s, -s)]) {
                let near = 0.05 * step;
                let p = meet.from + along * way;
                // The sheet may stand off the edge by the distance it meets it within.
                if apart(p, self.solid, Members::Faces(&[face]))? > near
                    || apart(p, self.solid, Members::Edges(&bounds))? <= near
                    || apart(p, self.sheet, Members::Faces(&all))? > near + meet.distance
                {
                    continue;
                }
                let out = normal * (self.side * step);
                if apart(p + out, self.sheet, Members::Faces(&all))? <= apart(p - out, self.sheet, Members::Faces(&all))? + near {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// The open edges of a sheet a seam's cut must keep clear of ([`faces_cut`]).
struct Rim<'a> {
    sheet: &'a Body,
    edges: &'a [usize],
}

/// For each face of `body`, whether `sheet` cuts through it: where the exact split of `faces`
/// by `tool` (a face of `sheet`, as it stands) parts it, the middle of a cut (an edge between two
/// of its pieces) lies on `sheet` and off `rim` (its open edges), within `touch`. A
/// planar tool splits along its whole plane, so a cut that runs past the sheet, or along an edge
/// the sheet only ends on, is no crossing. Every face uncut where the tool misses them all;
/// `None` where the split is refused as bad input (the tool stops inside a face without parting
/// any). Any other failure, a cancel among them, is an error.
fn faces_cut(body: &Body, faces: &[usize], tool: &crate::splitface::SplitTool, sheet: &Body, rim: &Rim<'_>, touch: f64) -> Result<Option<Vec<bool>>> {
    let mut cut = vec![false; body.face_count()];
    let (split, map) = match crate::splitface::split_if_crossed(body, faces, tool).map_err(KernelError::from) {
        Ok(Some(split)) => split,
        Ok(None) => return Ok(Some(cut)),
        Err(KernelError::Invalid(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let all: Vec<usize> = (0..sheet.face_count()).collect();
    for e in 0..split.edge_count() {
        let [u, v] = use_faces(&split, e)[..] else { continue };
        let (Some(&fu), Some(&fv)) = (map.get(u), map.get(v)) else { continue };
        if u == v || fu != fv || cut.get(fu).copied().unwrap_or(true) {
            continue;
        }
        let Some(p) = crate::curvature_comb::edge_middle(&split, e)? else { continue };
        let near = |of: &Body, to: crate::distance::Members| -> Result<f64> {
            crate::distance::point_closest(p, of, to)?
                .map(|c| c.distance)
                .ok_or_else(|| KernelError::Failed("faces a seam crosses: the distance to the sheet can't be measured".into()))
        };
        let inside = near(sheet, crate::distance::Members::Faces(&all))? <= touch
            && (rim.edges.is_empty() || near(rim.sheet, crate::distance::Members::Edges(rim.edges))? > touch);
        if inside && let Some(c) = cut.get_mut(fu) {
            *c = true;
        }
    }
    Ok(Some(cut))
}

/// Sew surface bodies along edges that coincide (`scx_stitch::stitch`): one body, a solid when
/// the faces close up. scx sews at its document's resolution, so `tol` is not used. The result's
/// history is over `bodies`.
pub fn stitch(bodies: &[&Body], tol: f64) -> Result<Body> {
    let _ = tol;
    stitch_using(bodies, None)
}

/// Sew for the explicit Sew command at its requested gap (main #30637): open edges and ends of
/// different bodies within `tol` of each other are sewn, and nothing further apart
/// (`scx_stitch::stitch_within`, the pin's stitch at a caller's tolerance; a `tol` that is not
/// finite and above 0 sews at the resolution, as [`stitch`]). A gap wider than [`WIDEST_GAP`]
/// is refused ([`within_widest_gap`]). The result's history is over `bodies`.
pub fn stitch_at_requested_tolerance(bodies: &[&Body], tol: f64) -> Result<Body> {
    stitch_using(bodies, Some(tol))
}

/// [`stitch`] for sheets that are to face one way (main's #41608): a sheet that meets the others
/// facing the other way is turned over. scx's stitch always does so (the smaller set of faces is
/// turned), so this is [`stitch`], named for the callers that count on it.
pub fn stitch_sheets(bodies: &[&Body], tol: f64) -> Result<Body> {
    stitch(bodies, tol)
}

/// [`stitch_sheets`] at the gap asked for, as [`stitch_at_requested_tolerance`].
pub fn stitch_sheets_at_requested_tolerance(bodies: &[&Body], tol: f64) -> Result<Body> {
    stitch_at_requested_tolerance(bodies, tol)
}

/// [`stitch`] (with `requested`, [`stitch_at_requested_tolerance`]) for a result that stays a
/// surface (main's #34787): where its shells close it holds nothing, as [`as_surface`] makes a
/// solid, so [`Body::is_surface`] says a surface and its volume is 0. A later stitch of it makes
/// the solid. Its faces, edges and history are the stitch's. `one_way` asks for its sheets to face one
/// way ([`stitch_sheets`]), which scx's stitch does whether asked or not.
pub fn stitch_as_surface(bodies: &[&Body], tol: f64, requested: bool, one_way: bool) -> Result<Body> {
    let _ = one_way;
    holding_nothing(if requested { stitch_at_requested_tolerance(bodies, tol)? } else { stitch(bodies, tol)? }, bodies)
}

/// [`stitch`], the result's faces numbered by the `rank` of the body each came from (one rank a
/// body, lowest first): scx numbers a sewn body's faces in the order its sheets are given, so they
/// are given by rank. The history is over `bodies` as given.
pub fn stitch_ranked(bodies: &[&Body], tol: f64, rank: &[usize]) -> Result<Body> {
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by_key(|k| rank.get(*k).copied().unwrap_or(usize::MAX));
    let ranked: Vec<&Body> = order.iter().filter_map(|k| bodies.get(*k).copied()).collect();
    let sewn = stitch(&ranked, tol)?;
    let Some(history) = sewn.history().cloned() else { return Ok(sewn) };
    let given: Vec<Option<usize>> = order.iter().map(|k| Some(*k)).collect();
    let history = history.renumbered(&given, bodies.len())?;
    sewn.with_history(history, bodies)
}

/// The body each face of `bodies` sewn as [`stitch`] sews them comes from, in the sewn body's
/// face order; `None` where the sewing keeps no history. For numbering another body's faces like
/// it ([`stitch_ranked`]).
pub fn stitch_order(bodies: &[&Body], tol: f64) -> Result<Option<Vec<usize>>> {
    let sewn = stitch(bodies, tol)?;
    let body_of = |f: &FaceProv| {
        f.origins.iter().find_map(|o| match o {
            FaceOrigin::Face { operand, .. } => Some(*operand),
            _ => None,
        })
    };
    Ok(sewn.history().and_then(|h| h.faces.iter().map(body_of).collect()))
}

/// [`stitch`], or [`stitch_at_requested_tolerance`] within `gap`.
fn stitch_using(bodies: &[&Body], gap: Option<f64>) -> Result<Body> {
    if bodies.is_empty() {
        return Err(invalid("nothing to stitch"));
    }
    let breps = bodies.iter().map(|b| b.require_brep("stitch").and_then(|()| b.scx())).collect::<Result<Vec<_>>>()?;
    let s = with_cx(|cx| match gap {
        Some(gap) => scx_stitch::stitch_within(&breps, scx_num::units::Length::from_mm(gap), scx_stitch::Want::Closed, cx),
        None => scx_stitch::stitch(&breps, scx_stitch::Want::Closed, cx),
    });
    #[cfg(test)]
    {
        let labels: Vec<String> = (0..breps.len()).map(|i| format!("sheet{i}")).collect();
        let files: Vec<(&str, &scx_brep::Brep)> = labels.iter().map(String::as_str).zip(breps.iter().copied()).collect();
        let answer = match &s {
            Ok(s) => format!("Ok: {} faces; report {:#?}", s.done.body.faces().count(), s.report),
            Err(e) => format!("Err: {e}\n{e:#?}"),
        };
        crate::test_repro::call(
            "stitch",
            &files,
            &format!(
                "scx_stitch::stitch(&[sheet0 .. sheet{}], Want::Closed, cx) on with_cx (PlainCx::with_budget(work_budget()))\n{answer}\n",
                breps.len() - 1
            ),
        );
        if let Ok(s) = &s {
            crate::test_repro::call("stitch-result", &[("stitched", &s.done.body)], "the body scx_stitch::stitch returned\n");
        }
    }
    let s = s.map_err(|e| scx_err("stitch", e))?;
    if gap.is_some() {
        within_widest_gap(&s.report)?;
    }
    crate::scx::warned::say_all("stitch", None, &s.done.report.warnings);
    made_body(s.done.body, &s.done.changes, bodies)
}

/// The widest gap (mm) the Sew command closes, whatever tolerance is asked for: main's #41913, whose
/// kernel holds an edge joined across half a millimetre at the widest tolerance a body may have (1 mm).
const WIDEST_GAP: f64 = 0.5;

/// Refuses a stitch that joined ends or edges further apart than [`WIDEST_GAP`], by the distances
/// scx measured. The message names no size: which of several gaps is meant would be a guess.
fn within_widest_gap(report: &scx_stitch::StitchReport) -> Result<()> {
    let edges = report.joined.iter().map(|j| j.gap).chain(report.split.iter().map(|s| s.gap));
    let mut gaps = edges.chain(report.identified.iter().map(|v| v.spread));
    if gaps.all(|g| g.mm() <= WIDEST_GAP) {
        return Ok(());
    }
    Err(invalid(
        "stitch: a gap that would be joined is too wide to close. Move the surfaces closer together, use a smaller tolerance, or fill the gap with a surface first",
    ))
}

/// A surface body thickened into a solid: offset along the faces' normals by `thickness`
/// (negative: against them), or by half each way when `symmetric` (scx's thicken). A body of
/// several sheets is thickened sheet by sheet and the walls united ([`thicken_sheet_by_sheet`]).
/// A wall that leaves a part of the sheet out is refused ([`with_every_face`]). A failure of the
/// kernel's says what else to try ([`with_ways_out`]).
pub fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    thicken_to(body, thickness, symmetric, ThickenSide::Outside)
}

/// Which side of a closed sheet that records its inside a positive thickness goes to. Any other sheet
/// grows along its faces' normals either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThickenSide {
    /// Its outside, whichever way its faces look (scx PF11450, behaviour decision 249).
    #[default]
    Outside,
    /// The way its faces look, where they all look one way: a step saved before the rule above.
    AsFacesLook,
}

/// [`thicken`] to the side `side` says.
pub(crate) fn thicken_to(body: &Body, thickness: f64, symmetric: bool, side: ThickenSide) -> Result<Body> {
    let wall = thicken_as_built(body, thickness, symmetric, side).map_err(|refused| with_ways_out(body, symmetric, refused))?;
    if !body.is_surface() {
        return Ok(wall);
    }
    let ways = growth(body, side)?;
    with_every_face(body, &|face, _| thickness * ways.get(face).copied().unwrap_or(1.0), symmetric, wall)
}

/// Whether the sheet `body`, which closes on itself, tells the space it encloses from the outside at every
/// face, so that a thickness can go to its outside (scx's D196). One made with a single shell round both
/// sides of its faces, as a tube swept once round is, tells nothing (scx PF11954): it grows the way the faces look.
pub fn closed_sheet_records_its_inside(body: &Body) -> Result<bool> {
    Ok(body.is_surface() && crate::offset_backend::closed_sides(body)?.iter().all(Option::is_some))
}

/// For each face of `body`, 1 where a positive thickness grows its wall along the face's normal, -1 where
/// it grows against it: a face of a closed sheet that looks into it, thickened outward.
fn growth(body: &Body, side: ThickenSide) -> Result<Vec<f64>> {
    let sides = crate::offset_backend::closed_sides(body)?;
    // (faces that look different ways never had one side: such a sheet grows outward, saved or not)
    let looks_out: BTreeSet<_> = sides.iter().flatten().filter(|(_, looks_in)| !looks_in).map(|(inside, _)| *inside).collect();
    let against = |(inside, looks_in)| looks_in && (side == ThickenSide::Outside || looks_out.contains(&inside));
    Ok(sides.into_iter().map(|f| if f.is_some_and(against) { -1.0 } else { 1.0 }).collect())
}

/// `refused`, the kernel's failure to thicken the sheet `body`, with what else to try where it has
/// two faces or more, each flat or a cylinder's (main's #41760). Thickened one by one, half to each
/// side, every face's wall reaches over its neighbours' at the seams, so Combine joins them into one
/// solid; to one side only, two walls can meet in no more than a line. Where one side of the sheet is
/// refused the other may build. Any other refusal is left as it is, one that says what to change
/// among them, and so is a stop.
fn with_ways_out(body: &Body, symmetric: bool, refused: KernelError) -> KernelError {
    const ONE_BY_ONE: &str = "; Unstitch the surface, thicken its faces one by one, half to each side (Symmetric), and join the walls with Combine";
    let kernels = matches!(refused.peeled(), KernelError::Failed(_) | KernelError::Refused(_)) && !crate::watch::stopped();
    let already = ["thicken its faces one by one", "take it apart there with Unstitch"].iter().any(|said| refused.to_string().contains(said));
    let faces = body.face_count();
    let plain = |face: usize| {
        matches!(crate::surface_kind::face_surface(body, face), Some(crate::FaceSurface::Plane { .. } | crate::FaceSurface::Cylinder { .. }))
    };
    if !kernels || !body.is_surface() || faces < 2 || already || !(0..faces).all(plain) {
        return refused;
    }
    let other_side = if symmetric { "" } else { ", or try the other side" };
    crate::failure::and_said(refused, &format!("{ONE_BY_ONE}{other_side}"))
}

/// `wall`, thickened from `sheet` by `thickness` at each face and point of it (half each way where `symmetric`), or its refusal
/// where part of the sheet is left out of it (main's #41938: a floor beside one with walls went
/// missing from a valid solid). To one side the sheet is the wall's own skin, half each way it runs
/// through the middle, so no point of it is ever outside a whole wall. One that reads as outside is
/// no proof: the part is missing only where the wall's skins aren't on both sides of it either. A
/// wall that can't be asked passes: nothing shows it is wrong.
pub(crate) fn with_every_face(sheet: &Body, thickness: &dyn Fn(usize, Vec3) -> f64, symmetric: bool, wall: Body) -> Result<Body> {
    match missing_part(sheet, thickness, symmetric, &wall) {
        Ok(None) => Ok(wall),
        Ok(Some(at)) => {
            let mm = crate::blend::trimmed_mm;
            Err(failed(format!(
                "thicken: the wall would be missing the part of the sheet at ({}, {}, {}) mm: unstitch the sheet, thicken its faces one by one, then join them with Combine",
                mm(at.x),
                mm(at.y),
                mm(at.z)
            ))
            .at(crate::failure::location::Site::point(at)))
        }
        Err(stopped) if crate::watch::stopped() => Err(stopped),
        Err(_) => Ok(wall),
    }
}

/// A point of `sheet` whose part of it `wall` leaves out, as [`with_every_face`] asks for it: of the
/// point inside each face and the middles of its larger triangles, moved onto the face.
fn missing_part(sheet: &Body, thickness: &dyn Fn(usize, Vec3) -> f64, symmetric: bool, wall: &Body) -> Result<Option<Vec3>> {
    /// How many triangles' middles of each face are asked for.
    const ASKED_A_FACE: usize = 8;
    let tolerance = crate::display_tolerance(sheet.size());
    let mesh = sheet.mesh(&tolerance)?;
    let mut asked: Vec<(usize, Vec3)> = Vec::new();
    for face in 0..sheet.face_count() {
        asked.push((face, sheet.point_inside_face(face)?));
        let mut own: Vec<(f64, Vec3)> = mesh
            .triangles
            .iter()
            .zip(&mesh.tri_face)
            .filter(|(_, f)| usize::try_from(**f).is_ok_and(|f| f == face))
            .filter_map(|(t, _)| mesh.tri(t))
            .map(|[a, b, c]| ((b - a).cross(c - a).len(), (a + b + c) / 3.0))
            .collect();
        own.sort_by(|a, b| b.0.total_cmp(&a.0));
        let middles: Vec<[f64; 3]> = own.iter().take(ASKED_A_FACE).map(|(_, p)| [p.x, p.y, p.z]).collect();
        let on_face = sheet.closest_to_points(&[face], &middles)?;
        asked.extend(on_face.into_iter().flatten().map(|near| (face, Vec3::from(near.to))));
    }
    let classes = wall.classify_points(&asked.iter().map(|(_, at)| *at).collect::<Vec<_>>())?;
    let skin: Vec<usize> = (0..wall.face_count()).collect();
    let parts = if symmetric { [0.5, -0.5] } else { [0.0, 1.0] };
    for ((face, at), _) in asked.into_iter().zip(classes).filter(|(_, class)| *class == crate::PointClass::Outside) {
        // (no normal at a pole or an apex: the face's other points say)
        let Some(normal) = sheet.face_normal_at(face, at)? else { continue };
        let thickness = thickness(face, at);
        let skins = parts.map(|part| {
            let p = at + normal * (part * thickness);
            [p.x, p.y, p.z]
        });
        let near = wall.closest_to_points(&skin, &skins)?;
        if !near.iter().all(|near| near.is_some_and(|near| near.distance <= 0.1 * thickness.abs())) {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// [`thicken`] without the look at what it left out.
fn thicken_as_built(body: &Body, thickness: f64, symmetric: bool, side: ThickenSide) -> Result<Body> {
    body.require_brep("thicken")?;
    if thickness.is_finite() && thickness.abs() > 1e6 {
        return Err(invalid("thicken: the thickness must be at most 1000000 mm either way"));
    }
    if body.is_surface() {
        let sheets = Pieces::of(body, &[]);
        // (an edge that joins three faces or more parts the sheet into pieces here too: scx's refusal
        // names that edge)
        if sheets.count > 1 && crate::scx::many_faces::first(body.scx()?).is_none() {
            // Named by this body's faces, not by a sheet's own.
            crate::scx::ops::offset::one_side_to_thicken(body.held_body().ok_or_else(|| invalid("a mesh body has no B-rep"))?)?;
            let walls = thicken_sheet_by_sheet(body, &sheets, thickness, symmetric, side)?;
            // Only a centred wall can recover a mitre across an open seam. Keep
            // walls that stayed apart sheet by sheet.
            if !symmetric || walls.material_region_count() >= sheets.count {
                return Ok(walls);
            }
            let corner = open_corner(body, &sheets, thickness)?;
            return match mitred_walls(body, &sheets, corner.map(|c| c.gap), thickness, &walls) {
                Ok(Some(whole)) => Ok(whole),
                Err(e) if crate::watch::stopped() => Err(e),
                Ok(None) | Err(_) => {
                    if let Some(OpenCorner { at, .. }) = corner {
                        let words = crate::validation::warned_at(
                            format!(
                                "thicken: the sheets don't touch along the edge at ({:.3}, {:.3}, {:.3}), so each was thickened on its own and \
                                 the corner between them is left with a notch: extend one sheet to the other to fill it",
                                at.x, at.y, at.z
                            ),
                            crate::failure::location::Site::point(at),
                        );
                        crate::validation::notice_once(words, Vec::new());
                    }
                    Ok(walls)
                }
            };
        }
    }
    thicken_whole(body, thickness, symmetric, side)
}

/// Where sheets of one body meet at an angle without touching ([`open_corner`]).
#[derive(Clone, Copy, Debug)]
struct OpenCorner {
    /// The middle of the first such edge.
    at: Vec3,
    /// How far apart (mm) the sheets are there: the widest of the gaps between such edges, measured
    /// from the middle of each.
    gap: f64,
}

/// The free edges of one of the `sheets` of `body` that run beside a free edge of another within half
/// the `thickness`, where the two sheets meet at an angle: their centred walls, each made on its own,
/// end at those edges and leave a notch along the outside of the corner. `None` where there are none.
fn open_corner(body: &Body, sheets: &Pieces, thickness: f64) -> Result<Option<OpenCorner>> {
    // An edge of one face is free; the face says which sheet it bounds.
    let free: Vec<(usize, usize)> = (0..body.edge_count())
        .filter_map(|e| match body.topology().edge_faces(e).as_slice() {
            [face] => Some((e, *face)),
            _ => None,
        })
        .collect();
    let reach = thickness.abs() / 2.0;
    let mut found: Option<OpenCorner> = None;
    for &(edge, face) in &free {
        let Some(at) = crate::curvature_comb::edge_middle(body, edge)? else { continue };
        let others = free.iter().filter(|(_, f)| sheets.piece_of(*f) != sheets.piece_of(face));
        for &(other, beside) in others {
            let near = crate::distance::point_closest(at, body, crate::distance::Members::Edges(&[other]))?;
            let Some(near) = near.filter(|d| d.distance <= reach) else { continue };
            let normals = body.face_normal_at(face, at)?.zip(body.face_normal_at(beside, near.to)?);
            if normals.is_some_and(|(a, b)| !crate::point_path::directions_parallel(a, b, 1e-3)) {
                let first = found.map_or(at, |c| c.at);
                found = Some(OpenCorner { at: first, gap: found.map_or(0.0, |c| c.gap).max(near.distance) });
            }
        }
    }
    Ok(found)
}

/// The `sheets` of `body` stitched across the `gap` measured at its open corners, a surface with its
/// history over `body`. The gap comes from the sheets themselves, so nothing further apart than the
/// corners are is joined; the resolution is added since scx proves each distance from above. `None`
/// where that joins none of them, or only by turning a sheet over against the one beside it: a wall
/// goes to the sides the sheets have.
fn joined_across(body: &Body, sheets: &Pieces, gap: f64) -> Result<Option<Body>> {
    let parts = sheet_groups(sheets)?.iter().map(|picked| taken(body, picked)).collect::<Result<Vec<_>>>()?;
    let sewn = stitch_as_surface(&parts.iter().collect::<Vec<_>>(), gap + body.scx()?.resolution().zone().mm(), true, false)?;
    let history = sewn.history().cloned().and_then(|mut h| {
        let inner = parts.iter().map(Body::history).collect::<Option<Vec<_>>>()?;
        h.substitute_all(&inner).ok()?;
        h.renumber(&vec![Some(0); parts.len()], 1).ok()?;
        Some(h)
    });
    let sewn = sewn.with_checked_history(history, &[(body.face_count(), body.edge_count())]);
    let now = Pieces::of(&sewn, &[]);
    let Some(history) = sewn.history().filter(|_| now.count < sheets.count) else { return Ok(None) };
    let facings = sheet_facings(body, &sewn);
    if !facings.unavailable.is_empty() {
        return Ok(None);
    }
    // A joined sheet may be turned over whole: half each way, that is the same wall.
    let mut turned: Vec<Option<bool>> = vec![None; now.count];
    for (face, made) in history.faces.iter().enumerate() {
        let Some(of_sheet) = now.piece_of(face).and_then(|p| turned.get_mut(p)) else { return Ok(None) };
        for origin in &made.origins {
            let FaceOrigin::Face { operand: 0, face: source } = origin else { return Ok(None) };
            let over = facings.turned.iter().any(|(f, _)| f == source);
            if *of_sheet.get_or_insert(over) != over {
                return Ok(None);
            }
        }
    }
    Ok(Some(sewn))
}

/// Every sheet of `body` thickened together by scx.
fn thicken_whole(body: &Body, thickness: f64, symmetric: bool, side: ThickenSide) -> Result<Body> {
    crate::scx::ops::offset::one_side_to_thicken(body.held_body().ok_or_else(|| invalid("a mesh body has no B-rep"))?)?;
    Ok(crate::offset_backend::thicken(body, thickness, symmetric, side)?.with_kernel_history(&[body]))
}

/// `wall`, thickened from `sheet`, with each of its walls recorded as made in place of every open edge
/// of the sheet it stands on. scx makes one wall over edges on one line and names the first of them;
/// a constant Thicken keeps that name, as saved designs have it.
pub(crate) fn naming_every_edge(sheet: &Body, wall: Body) -> Result<Body> {
    let Some(mut history) = wall.history().cloned() else { return Ok(wall) };
    let edge_of = |o: &FaceOrigin| if let FaceOrigin::Edge { operand: 0, edge } = o { Some(*edge) } else { None };
    let named: BTreeSet<usize> = history.faces.iter().flat_map(|f| f.origins.iter().filter_map(edge_of)).collect();
    let is_wall = |f: &FaceProv| !f.origins.is_empty() && f.origins.iter().all(|o| edge_of(o).is_some());
    let walls: Vec<usize> = (0..).zip(&history.faces).filter(|(_, f)| is_wall(f)).map(|(i, _)| i).collect();
    let on = sheet.scx()?.resolution().zone().mm();
    for edge in (0..sheet.edge_count()).filter(|e| !named.contains(e) && sheet.topology().edge_faces(*e).len() == 1) {
        let Some(at) = crate::curvature_comb::edge_middle(sheet, edge)? else { continue };
        for &face in &walls {
            let near = wall.closest_to_points(&[face], &[[at.x, at.y, at.z]])?;
            if near.iter().flatten().any(|near| near.distance <= on)
                && let Some(made) = history.faces.get_mut(face)
            {
                made.origins.push(FaceOrigin::Edge { operand: 0, edge });
            }
        }
    }
    Ok(wall.with_checked_history(Some(history), &[(sheet.face_count(), sheet.edge_count())]))
}

/// Thickening together can fill the notches left by the union, but also lose a wall
/// (#40614) or fill a cavity. Preserve the union's separate solids and cavities, and
/// require both skins of every face, even when the total volume looks right. `None` where the
/// sheets thickened together are not that wall. Sheets that stand a `gap` apart at their corners are
/// stitched across it first ([`joined_across`]): scx thickens one sheet at a time.
fn mitred_walls(body: &Body, sheets: &Pieces, gap: Option<f64>, thickness: f64, walls: &Body) -> Result<Option<Body>> {
    let whole = match gap {
        None => thicken_whole(body, thickness, true, ThickenSide::Outside)?,
        Some(gap) => {
            let Some(joined) = joined_across(body, sheets, gap)? else { return Ok(None) };
            let whole = thicken_whole(&joined, thickness, true, ThickenSide::Outside)?;
            // The wall's history over `body`, through the sheets joined.
            let history = whole.history().cloned().zip(joined.history()).and_then(|(mut h, inner)| h.substitute(0, inner).ok().map(|()| h));
            whole.with_checked_history(history, &[(body.face_count(), body.edge_count())])
        }
    };
    if whole.is_surface() || whole.material_region_count() != walls.material_region_count() || whole.shell_count() != walls.shell_count() {
        return Ok(None);
    }
    // Each face of the sheet has two skins: two faces of the wall made of it alone.
    let Some(history) = whole.history() else { return Ok(None) };
    let mut skins = vec![0usize; body.face_count()];
    for f in &history.faces {
        if let [FaceOrigin::Face { operand: 0, face } | FaceOrigin::Offset { operand: 0, face }] = f.origins.as_slice()
            && let Some(n) = skins.get_mut(*face)
        {
            *n += 1;
        }
    }
    if skins.iter().any(|n| *n < 2) || whole.validated_volume()? < walls.validated_volume()? || !whole.validity().is_empty() {
        return Ok(None);
    }
    Ok((crate::validation::failing_check(&whole)? == crate::validation::Checked::Passed).then_some(whole))
}

/// The faces of each of the `sheets`, as [`taken`] takes them.
fn sheet_groups(sheets: &Pieces) -> Result<Vec<Vec<(usize, bool)>>> {
    let mut groups = vec![Vec::new(); sheets.count];
    for (f, piece) in sheets.piece.iter().enumerate() {
        let group = piece.and_then(|i| groups.get_mut(i)).ok_or_else(|| invalid("thicken: a face has no sheet"))?;
        group.push((f, false));
    }
    Ok(groups)
}

/// A sheet continues across an edge shared by two faces. Stitch can put several sheets in
/// one shell at a shared vertex. Thickening them together can turn one wall inside out, so
/// thicken each sheet on its own and unite the walls where they overlap.
fn thicken_sheet_by_sheet(body: &Body, sheets: &Pieces, thickness: f64, symmetric: bool, side: ThickenSide) -> Result<Body> {
    let groups = sheet_groups(sheets)?;
    let over_body = [(body.face_count(), body.edge_count())];
    let mut made: Option<Body> = None;
    for picked in &groups {
        let part = taken(body, picked)?;
        let wall = thicken_whole(&part, thickness, symmetric, side)?;
        // The wall's history over `body`, through the sheet taken from it.
        let history = wall.history().cloned().zip(part.history()).and_then(|(mut h, inner)| h.substitute(0, inner).ok().map(|()| h));
        let wall = wall.with_checked_history(history, &over_body);
        made = Some(match made {
            None => wall,
            Some(so_far) => {
                let joined =
                    crate::boolean(&so_far, &wall, crate::BoolOp::Union)?.ok_or_else(|| invalid("thicken: the union of the sheet walls is empty"))?;
                let history = joined.history().cloned().zip(so_far.history()).zip(wall.history()).and_then(|((mut h, a), b)| {
                    h.substitute(1, b).ok()?;
                    h.substitute(0, a).ok()?;
                    h.renumber(&[Some(0), Some(0)], 1).ok()?;
                    Some(h)
                });
                joined.with_checked_history(history, &over_body)
            }
        });
    }
    made.ok_or_else(|| invalid("thicken: no faces"))
}

/// Form a symmetric wall by joining two one-sided half walls. Require the join
/// to keep both offset skins whole and remove the common source skin.
pub fn thicken_opposite_sides(body: &Body, thickness: f64) -> Result<(Body, History)> {
    use crate::history::BodyHistory as _;

    let half = thickness.abs() / 2.0;
    let front = crate::thicken(body, half, false)?;
    let back = crate::thicken(body, -half, false)?;
    let joined = crate::boolean(&front, &back, crate::BoolOp::Union)?.ok_or_else(|| failed("symmetric Thicken did not join the two half walls"))?;
    if joined.is_surface() || joined.shell_count() != 1 || joined.material_region_count() != 1 {
        return Err(failed("symmetric Thicken did not join the two half walls into one solid"));
    }

    let missing_history = || failed("symmetric Thicken could not retain the offset face history");
    let histories = [front.history().ok_or_else(missing_history)?, back.history().ok_or_else(missing_history)?];
    let join_history = joined.history().ok_or_else(missing_history)?;
    join_history.check(&joined, &[&front, &back])?;

    // Keep the side's operand number until both sets of offset faces have
    // been verified. The common skin must have no descendant in the union.
    let mut history = join_history.clone();
    for (side, half_history) in histories.into_iter().enumerate().rev() {
        history.substitute(side, half_history)?;
    }
    history.check(&joined, &[body, body])?;
    let mut skins = BTreeSet::new();
    for (face, joined_face) in history.faces.iter().zip(&join_history.faces) {
        for origin in &face.origins {
            match *origin {
                FaceOrigin::Face { .. } => return Err(failed("symmetric Thicken kept part of the common skin")),
                FaceOrigin::Offset { operand, face } if joined_face.change == Change::Kept => {
                    skins.insert((operand, face));
                }
                _ => {}
            }
        }
    }
    if skins.len() != 2 * body.face_count() {
        return Err(failed("symmetric Thicken could not keep both offset skins whole"));
    }
    // The document needs the side-aware history to distinguish the paired faces
    // by origin even when they share the same source face and neighboring names.
    let mut normalized = history.clone();
    normalized.renumber(&[Some(0), Some(0)], 1)?;
    Ok((joined.with_history(normalized, &[body])?, history))
}

/// The faces `picked` of `body` (indices in its face order) offset by `distance` along their
/// normals into sheets, stitched where their offsets meet within `tolerance`
/// (`scx_offset::offset_sheets`). A distance of zero copies the faces. Each face is the offset
/// of the one it came from.
pub fn offset_faces(body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    body.require_brep("offset faces")?;
    if distance == 0.0 {
        let copy = taken(body, &picked.iter().map(|f| (*f, false)).collect::<Vec<_>>())?;
        let history = copy.history().cloned().map(|mut h| {
            for face in &mut h.faces {
                face.change = Change::Generated;
                for o in &mut face.origins {
                    if let FaceOrigin::Face { operand, face } = *o {
                        *o = FaceOrigin::Offset { operand, face };
                    }
                }
            }
            h
        });
        return Ok(copy.with_checked_history(history, &[(body.face_count(), body.edge_count())]));
    }
    if !distance.is_finite() {
        return Err(invalid("the offset distance is not finite"));
    }
    let asks = picked.iter().map(|f| Ok((body.face_id(*f)?, Length::from_mm(distance)))).collect::<Result<Vec<_>>>()?;
    let aim = if tolerance.is_finite() && tolerance > 0.0 { tolerance } else { 1e-3 };
    let s = with_cx(|cx| scx_offset::offset_sheets(body.scx()?, &asks, aim, cx).map_err(|e| scx_err("offset faces", e)))?;
    crate::scx::warned::say_all("offset", Some(body), &s.done.report.warnings);
    // scx's changes are over the sheets it stitched, one a face, not over `body`: the faces it
    // says each asked face went to give the history.
    let mut roles = Roles::new();
    for (made, &face) in s.faces.iter().zip(picked) {
        roles.entry(made.face).or_default().push(FaceOrigin::Offset { operand: 0, face });
    }
    Ok(fresh(s.done.body, &roles, &[body]))
}

/// [`offset_faces`] with the picked faces' sharp edges kept joined (main #32959,
/// [`crate::OffsetCorners::Extended`]): each face extended until its offset meets its
/// neighbour's, or trimmed where they cross, so they keep sharing the edge.
///
/// Where the faces' offsets keep sharing every edge picked faces share (a single face, faces
/// meeting smoothly, components none of which turns), that is the face-by-face offset itself,
/// as main builds it. An edge three or more of them share has no one way their offsets meet
/// across it: they move apart, as main moves them, with an [`OffsetKeptApart`] naming that edge.
/// Any other sharp edge the faces share needs the joined construction, which scx has no
/// counterpart of yet (`scx_offset::offset_sheets` moves each face on its own): refused as
/// unported, naming the faces, never built apart in silence.
///
/// # Errors
/// Those of [`offset_faces`]; the unported refusal above.
pub fn offset_faces_joined(body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<(Body, Vec<crate::OffsetKeptApart>)> {
    let apart = offset_faces(body, picked, distance, tolerance)?;
    let on: BTreeSet<usize> = picked.iter().copied().collect();
    let topology = body.topology();
    let mut shared = 0usize;
    for e in 0..body.edge_count() {
        let faces: Vec<usize> = topology.edge_faces(e).into_iter().filter(|f| on.contains(f)).collect();
        if faces.len() >= 3 {
            let note = crate::OffsetKeptApart {
                faces: picked.to_vec(),
                defect: crate::OffsetKeptApart::EDGE_OF_THREE.to_owned(),
                stage: None,
                cause: None,
                unextended: None,
                face: None,
                edge: Some(e),
            };
            return Ok((apart, vec![note]));
        }
        if faces.len() == 2 {
            shared += 1;
        }
    }
    let moved = apart.topology();
    let still = (0..apart.edge_count()).filter(|&e| moved.edge_faces(e).len() >= 2).count();
    if still >= shared {
        return Ok((apart, Vec::new()));
    }
    let faces: Vec<String> = picked.iter().map(|&f| solidcraft_values::numbering::shown(f).to_string()).collect();
    Err(crate::route::unported(
        Gap::JoinedSheetOffset,
        format!(
            "Surface Offset with corners extended: faces {} turn across a sharp edge they share, and scx has no joined sheet offset (each face extended to meet its neighbour or trimmed where they cross, main #32959); set Corners to Apart to offset each face on its own",
            faces.join(", ")
        ),
    ))
}

/// A surface extended: the chosen edges (picked by points on them) carried outward by
/// `distance` along the surface (`scx_local::extend_sheet`, the surface's natural continuation).
/// The result's history is over `[body]`.
pub fn extend(body: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    body.require_brep("extend")?;
    if !(distance.is_finite() && distance > 0.0) {
        return Err(invalid("the extension distance must be positive"));
    }
    let mut edges: Vec<EdgeId> = Vec::new();
    for p in at {
        let e = edge_near(body, *p).ok_or_else(|| invalid(format!("no edge at {p}")))?;
        let id = body.edge_id(rim_for_seam(body, e, *p))?;
        if !edges.contains(&id) {
            edges.push(id);
        }
    }
    let done = with_cx(|cx| {
        scx_local::extend_sheet(body.scx()?, &edges, Length::from_mm(distance), scx_local::Continuation::Natural, scx_local::Measure::AllAlong, cx)
            .map_err(|e| scx_err("extend", e))
    })?;
    made_body(done.body, &done.changes, &[body])
}

// ---- Sheets swept from sketch curves ------------------------------------------------------

/// Most curve chains one surface sweep takes.
const MAX_CHAINS: usize = 10_000;

fn check_chains(chains: &[Vec<Seg2>], what: &str) -> Result<()> {
    if chains.is_empty() || chains.len() > MAX_CHAINS {
        return Err(invalid(format!("pick the curves or profiles to {what}")));
    }
    for c in chains {
        if c.is_empty() || c.len() > 4096 {
            return Err(invalid("a curve chain has no curves, or too many"));
        }
        if c.iter().any(|s| !(s.start().is_finite() && s.end().is_finite())) {
            return Err(invalid("a curve chain is not finite"));
        }
        if c.windows(2).any(|w| w[0].end().dist(w[1].start()) > 1e-6) {
            return Err(invalid("a curve chain has a gap: its curves must run end to end"));
        }
    }
    Ok(())
}

/// A chain's segments as an scx polycurve, in sketch coordinates mapped by `f` (a rigid map of
/// the sketch plane onto the frame's).
fn polycurve(chain: &[Seg2], f: impl Fn(Vec2) -> Vec2 + Copy, res: scx_num::units::Resolution) -> Result<scx_planar::Polycurve> {
    let arc = solidcraft_geom::ArcMap::rigid(f);
    let segs = chain.iter().map(|s| segment_of(&s.mapped(f, arc))).collect::<Result<Vec<_>>>()?;
    scx_planar::Polycurve::new(segs, res).map_err(|e| invalid(format!("a curve chain: {e}")))
}

/// A surface extruded from chains of sketch segments on `plane`: each chain moved straight from
/// `start` to `end` along the plane normal (`scx_make::extrude_sheet_arcs_joined`: a run of arcs of
/// one circle is one wall, as the pin joins them before it extrudes). The walls form one
/// surface body with no caps. Its history has no operands: each face is new, from the segment it
/// was swept from (numbered on across the chains).
pub fn extrude_sheet(plane: &Plane, chains: &[Vec<Seg2>], start: f64, end: f64) -> Result<Body> {
    extruded_sheet(plane, chains, start, end, None)
}

/// [`extrude_sheet`] with each run of segments that `one_curve` says are pieces of one curve
/// swept into one face (`scx_make::extrude_sheet_arcs_joined`).
pub fn extrude_sheet_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    start: f64,
    end: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    extruded_sheet(plane, chains, start, end, Some(one_curve))
}

/// Which segments of `chain` go on the curve of the one before them: `one_curve` of each
/// neighbouring pair, a closed chain's first after its last; none without `one_curve`.
fn chain_joins(chain: &[Seg2], one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>) -> Vec<bool> {
    let Some(one_curve) = one_curve else { return Vec::new() };
    let n = chain.len();
    let closed = matches!((chain.first(), chain.last()), (Some(a), Some(b)) if n > 1 && a.start().dist(b.end()) <= 1e-6);
    (0..n)
        .map(|i| match i {
            0 if closed => chain.last().zip(chain.first()).is_some_and(|(s, t)| one_curve(s, t)),
            0 => false,
            _ => chain.get(i - 1).zip(chain.get(i)).is_some_and(|(s, t)| one_curve(s, t)),
        })
        .collect()
}

fn extruded_sheet(plane: &Plane, chains: &[Vec<Seg2>], start: f64, end: f64, one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>) -> Result<Body> {
    if !crate::build::frame_ok(plane) {
        return Err(invalid("extrude frame is not finite and orthonormal"));
    }
    if !(start.is_finite() && end.is_finite() && start.abs() < 1e7 && end.abs() < 1e7) {
        return Err(invalid("extrude distance is not finite"));
    }
    let (lo, hi) = if end >= start { (start, end) } else { (end, start) };
    if hi - lo < 1e-6 {
        return Err(invalid("extrude distance is zero"));
    }
    check_chains(chains, "extrude")?;
    let frame = frame_of(plane)?;
    let span = scx_make::Span::new(Length::from_mm(lo), Length::from_mm(hi));
    let mut pieces = Vec::with_capacity(chains.len());
    let mut sides = Vec::new();
    let mut base = 0;
    let up = plane.normal() * lo;
    for chain in chains {
        sides.extend(sides_of(plane, chain, base, false, |v, point| if point { v + up } else { v }));
        let joins = chain_joins(chain, one_curve);
        let made = with_cx(|cx| {
            let profile = polycurve(chain, |p| p, cx.doc.resolution())?;
            scx_make::extrude_sheet_arcs_joined(&profile, &joins, &frame, span, cx).map_err(|e| make_error("surface extrude", e))
        })?;
        crate::scx::warned::say_all("surface extrude", None, &made.warnings());
        let mut roles = Roles::new();
        wall_roles(&mut roles, made.faces.walls.iter().copied().enumerate(), base);
        base += chain.len();
        pieces.push((made.body, roles));
    }
    sheet_of(pieces, Some(&sides))
}

/// [`extrude_sheet`] with leaning walls: the side walls of [`crate::extrude_tapered_between`]'s
/// solids, without their caps. Each region's solid is built and its caps left out, so what the
/// solid refuses is refused here for the same reason. Each face comes from the profile segments
/// the solid's wall does, numbered through the regions in order.
pub fn extrude_sheet_tapered(plane: &Plane, regions: &[Region2], corners: &[crate::DraftCorner], start: f64, end: f64, taper: f64) -> Result<Body> {
    if !crate::build::frame_ok(plane) {
        return Err(invalid("extrude frame is not finite and orthonormal"));
    }
    if !(start.is_finite() && end.is_finite() && start.abs() < 1e7 && end.abs() < 1e7) {
        return Err(invalid("extrude distance is not finite"));
    }
    if regions.is_empty() || regions.len() > MAX_CHAINS {
        return Err(invalid("pick the profiles to extrude"));
    }
    if corners.len() != regions.len() {
        return Err(invalid("a tapered extrude takes one corner rule for each profile"));
    }
    let loops: Vec<Vec<Seg2>> = crate::numbered::profile_loops(regions).map(|l| l.segs.clone()).collect();
    check_chains(&loops, "extrude")?;
    let closes = |c: &Vec<Seg2>| c.first().zip(c.last()).is_some_and(|(first, last)| last.end().dist(first.start()) <= 1e-6);
    if !loops.iter().all(closes) {
        return Err(invalid("a taper needs closed profiles: a chain of curves is open"));
    }
    let base = plane.offset(start);
    let sign = if end >= start { 1.0 } else { -1.0 };
    let mut pieces = Vec::with_capacity(regions.len());
    let mut first = 0;
    for (region, corner) in regions.iter().zip(corners) {
        let solid = crate::extrude_tapered_between(&base, region, 0.0, (end - start).abs(), 0.0, sign, taper, *corner)?;
        let made = solid.history().ok_or_else(|| failed("surface extrude: the tapered solid has no history"))?;
        let held = solid.scx_held()?;
        let is_cap = |f: &crate::history::FaceProv| f.origins.iter().any(|o| matches!(o, FaceOrigin::Cap { .. }));
        let mut caps = Vec::new();
        let mut roles = Roles::new();
        for (i, f) in made.faces.iter().enumerate() {
            let id = held.ids().faces.get(i).copied().ok_or_else(|| failed("surface extrude: the solid's history names a face it has not"))?;
            if is_cap(f) {
                caps.push(id);
                continue;
            }
            let through = f.origins.iter().map(|o| match *o {
                FaceOrigin::Profile { segment } => FaceOrigin::Profile { segment: segment + first },
                other => other,
            });
            roles.insert(id, through.collect());
        }
        if caps.is_empty() || caps.len() == made.faces.len() {
            return Err(failed("surface extrude: the walls of the tapered solid could not be told from its caps"));
        }
        let r = with_cx(|cx| scx_local::remove_faces(held.brep(), &caps, cx)).map_err(|e| scx_err("surface extrude: leaving out the caps", e))?;
        let roles = carried(&r.done.body, &r.done.changes, &[&roles]);
        pieces.push((r.done.body, roles));
        first += region.loops().map(|l| l.segs.len()).sum::<usize>();
    }
    sheet_of(pieces, None)
}

/// A surface revolved from chains of sketch segments on `plane` about the sketch line through
/// `axis_origin` along `axis_dir`: each chain turned from `start` through `sweep` radians (a full
/// turn at most), positive angles carrying it toward the sketch normal (`scx_make::revolve_open`).
/// The walls form one surface body with no caps; its history has no operands: every face is new,
/// from the segment it was swept from.
pub fn revolve_sheet(plane: &Plane, chains: &[Vec<Seg2>], axis_origin: Vec2, axis_dir: Vec2, start: f64, sweep: f64) -> Result<Body> {
    revolved_sheet(plane, chains, (axis_origin, axis_dir), start, sweep, true, None)
}

/// [`revolve_sheet`] with each run of segments that `one_curve` says are pieces of one curve
/// turned into one face (`scx_make::revolve_open`'s joins).
#[allow(clippy::too_many_arguments)]
pub fn revolve_sheet_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    axis_origin: Vec2,
    axis_dir: Vec2,
    start: f64,
    sweep: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    revolved_sheet(plane, chains, (axis_origin, axis_dir), start, sweep, true, Some(one_curve))
}

/// [`revolve_sheet`] as designs saved before it faced its faces built it: each face as scx
/// builds it, whichever way the curve runs.
pub fn revolve_sheet_legacy_sides(plane: &Plane, chains: &[Vec<Seg2>], axis_origin: Vec2, axis_dir: Vec2, start: f64, sweep: f64) -> Result<Body> {
    revolved_sheet(plane, chains, (axis_origin, axis_dir), start, sweep, false, None)
}

fn revolved_sheet(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    (axis_origin, axis_dir): (Vec2, Vec2),
    start: f64,
    sweep: f64,
    face: bool,
    one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
) -> Result<Body> {
    use std::f64::consts::TAU;
    if !crate::build::frame_ok(plane) || !axis_origin.is_finite() || !axis_dir.is_finite() {
        return Err(invalid("revolve frame is not finite and orthonormal"));
    }
    if !(start.is_finite() && sweep.is_finite() && start.abs() <= TAU && sweep.abs() <= TAU + 1e-9) {
        return Err(invalid("revolve angles must be finite, a full turn at most"));
    }
    if sweep.abs() < 1e-6 {
        return Err(invalid("revolve angle is zero"));
    }
    check_chains(chains, "revolve")?;
    let d = axis_dir.normalized().ok_or_else(|| invalid("revolve axis has no direction"))?;
    let side = |p: Vec2| d.cross(p - axis_origin);
    let o = plane.to_world(axis_origin);
    let n = plane.normal().normalized().ok_or_else(|| invalid("revolve frame has no normal"))?;
    let axis = plane.dir_to_world(d).normalized().ok_or_else(|| invalid("revolve frame has no axis"))?;
    let turn = if sweep.abs() >= TAU - 1e-9 {
        scx_make::Turn::Full
    } else if sweep > 0.0 {
        scx_make::Turn::Partial { from: start, to: start + sweep }
    } else {
        scx_make::Turn::Partial { from: start + sweep, to: start }
    };
    let mut pieces = Vec::with_capacity(chains.len());
    let mut sides = Vec::new();
    let mut base = 0;
    for chain in chains {
        let pts: Vec<Vec2> = chain.iter().flat_map(|s| s.polyline(1e-3)).collect();
        if pts.iter().any(|p| side(*p) < -1e-7) && pts.iter().any(|p| side(*p) > 1e-7) {
            return Err(invalid("the curves cross the revolve axis"));
        }
        let far = pts.iter().copied().max_by(|a, c| side(*a).abs().total_cmp(&side(*c).abs())).filter(|p| side(*p).abs() >= 1e-7);
        let Some(far) = far else { return Err(invalid("the curves lie on the revolve axis")) };
        let closed = matches!((chain.first(), chain.last()), (Some(a), Some(b)) if a.start().dist(b.end()) <= 1e-6);
        if closed && pts.iter().any(|p| side(*p).abs() < 1e-7) {
            return Err(invalid("not supported yet: a closed curve touching the revolve axis"));
        }
        // scx turns about the frame's y axis, its x axis toward -z for a positive angle: the
        // profile on the frame's -x side turns toward the sketch normal.
        let mut y = axis;
        let mut x = y.cross(n);
        if (plane.to_world(far) - o).dot(x) > 0.0 {
            y = y * -1.0;
            x = x * -1.0;
        }
        let frame = scx_num::frame::Frame::new(xp(o), xv(n), xv(x)).ok_or_else(|| invalid("revolve frame"))?;
        // The chain as it stands `start` round, where the sheet passes through it.
        let round = |v: Vec3, point: bool| {
            if point { crate::build::rotate_about(v, o, y, start) } else { crate::build::rotate_about(v, Vec3::ZERO, y, start) }
        };
        if face {
            sides.extend(sides_of(plane, chain, base, false, round));
        } else {
            // The pin's turn axis k: the frame's y, against it for a negative sweep.
            let k = if sweep < 0.0 { y * -1.0 } else { y };
            let raw = legacy_revolve_sides(plane, chain, base, (axis_origin, d), k, round);
            if matches!(turn, scx_make::Turn::Full) {
                let along = sides_of(plane, chain, base, false, round);
                sides.extend(one_side_by_majority(raw, along, |k| chain.get(k - base), d, sweep > 0.0));
            } else {
                sides.extend(raw);
            }
        }
        let to_frame = |p: Vec2| {
            let w = plane.to_world(p) - o;
            Vec2::new(w.dot(x), w.dot(y))
        };
        let joins = chain_joins(chain, one_curve);
        let made = with_cx(|cx| {
            let profile = polycurve(chain, to_frame, cx.doc.resolution())?;
            let mut made = scx_make::revolve_open(&profile, &joins, &frame, turn, cx).map_err(|e| make_error("surface revolve", e))?;
            crate::scx::warned::say_all("surface revolve", None, &made.warnings());
            // A sheet that closes on itself (a half circle with its ends on the axis, a closed
            // curve turned a whole turn) bounds a solid: it is one, outward, its faces' ids kept.
            if scx_stitch::open_edges(&made.body).is_empty() {
                made.body = scx_stitch::sew(&made.body, scx_stitch::Want::Solid, cx).map_err(|e| scx_err("closing the revolved sheet", e))?.done.body;
            }
            Ok::<_, KernelError>(made)
        })?;
        let mut roles = Roles::new();
        for walls in &made.faces.walls {
            for (i, w) in walls.iter().enumerate() {
                wall_roles(&mut roles, wall_faces(w).into_iter().map(|f| (i, f)), base);
            }
        }
        base += chain.len();
        pieces.push((made.body, roles));
    }
    sheet_of(pieces, Some(sides.as_slice()))
}

/// Whether `s` is a line square to the axis direction `d`: turned about the axis, a flat ring.
fn square_to(s: &Seg2, d: Vec2) -> bool {
    let Seg2::Line { a, b } = *s else { return false };
    let flat = |v: Vec2| xv(Vec3::new(v.x, v.y, 0.0));
    flat(b - a).is_perpendicular_to(flat(d), 1e-9)
}

/// The sides of a legacy revolve's walls after a full turn (APP-163, decision 237). The pin faces
/// such a sheet as one, the way most of its walls would face on their own; with as many either way,
/// as the chain's first wall would. On its own a wall faces the side `raw` gives it, but a flat
/// ring the other one than in a partial turn, and a free-form wall (one for each span) by the way
/// its curve runs and turns. `along` is one side of the chain throughout; `d` the axis direction.
///
/// Measured on solidcore 0.70.0 and 0.76.0, not read: SMLib makes the choice.
fn one_side_by_majority<'a>(raw: Vec<Side>, along: Vec<Side>, seg: impl Fn(usize) -> Option<&'a Seg2>, d: Vec2, forward: bool) -> Vec<Side> {
    let vote = |segment: usize, side: Vec3| -> Option<bool> {
        let s = seg(segment)?;
        if !matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }) {
            return Some(!forward);
        }
        // None: a line on the axis, which leaves no wall.
        let own = raw.iter().find(|r| r.0 == segment)?.2;
        Some((xv(own).alignment(xv(side), std::f64::consts::FRAC_PI_3) == Alignment::Same) != square_to(s, d))
    };
    let votes: Vec<bool> = along.iter().filter_map(|&(segment, _, side)| vote(segment, side)).collect();
    let Some(&first) = votes.first() else { return Vec::new() };
    let with = votes.iter().filter(|v| **v).count();
    let against = votes.len() - with;
    let keep = if with == against { first } else { with > against };
    if keep {
        return along;
    }
    along.into_iter().map(|(segment, at, side)| (segment, at, side * -1.0)).collect()
}

/// The sides of the walls the pin's legacy revolve (designs saved before `faced`) gives, each
/// along its surface's own normal there, whichever way the curve runs (sc-911 G29, scx PF4623;
/// solidcore's raw SMLib revolve, kernel-solidcore `revolved_sheet` without `faced_by_curves`):
/// a plane square to the axis faces against the turn axis `k`; a cylinder or cone away from the
/// axis; a sphere or torus away from its arc's centre. Free-form walls are left as scx builds
/// them (not probed on the pin).
fn legacy_revolve_sides(
    plane: &Plane,
    chain: &[Seg2],
    base: usize,
    (axis_origin, d): (Vec2, Vec2),
    k: Vec3,
    place: impl Fn(Vec3, bool) -> Vec3,
) -> Vec<Side> {
    chain
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let m = s.point_at(0.5);
            let want = match *s {
                Seg2::Line { a, b } => {
                    let t = b - a;
                    let len = (t.x * t.x + t.y * t.y).sqrt();
                    if len <= 0.0 || !len.is_finite() {
                        return None;
                    }
                    if square_to(s, d) {
                        k * -1.0
                    } else {
                        let w = m - axis_origin;
                        let along = w.x * d.x + w.y * d.y;
                        let r = w - d * along;
                        if (r.x * r.x + r.y * r.y).sqrt() < 1e-9 {
                            return None;
                        }
                        place(plane.dir_to_world(r), false)
                    }
                }
                Seg2::Arc { center, .. } => place(plane.dir_to_world(m - center), false),
                _ => return None,
            };
            Some((base + i, place(plane.to_world(m), true), want))
        })
        .collect()
}

/// A surface swept from chains of sketch segments on `plane` along a path
/// (`scx_make::sweep_open` along lines and arcs where it builds the walls, else
/// `scx_paths::sweep_point_path_open`). The walls form one surface body with no caps; its
/// history has no operands: every face is new.
pub fn sweep_sheet(plane: &Plane, chains: &[Vec<Seg2>], path: &[crate::PathSeg]) -> Result<Body> {
    sweep_sheet_with(plane, chains, path, &crate::SweepControl::default())
}

/// scx's refusal of a surface sweep: a profile it does not place on the path is the
/// oblique-profile gap.
fn sheet_sweep_error(e: scx_make::MakeError) -> KernelError {
    if matches!(e, scx_make::MakeError::Refused(scx_make::Refusal::Placement { .. })) {
        return unported(Gap::ObliqueProfile, format!("a surface sweep of curves scx does not place on the path: {e}")).into();
    }
    crate::sweeps::path_refused(&e).map_or_else(|| make_error("surface sweep", e), KernelError::from)
}

/// [`sweep_sheet`] with sweep options: orientation, twist, end scale and guide rails as scx's
/// path frame takes them. Along lines and arcs where scx's exact sweep builds the walls, each
/// wall names the segment it was swept from; the skinned sweep (a free-form path, laws or rails
/// through corners) gives its faces no segment.
pub fn sweep_sheet_with(plane: &Plane, chains: &[Vec<Seg2>], path: &[crate::PathSeg], ctl: &crate::SweepControl) -> Result<Body> {
    swept_sheet(plane, chains, path, ctl, None)
}

/// [`sweep_sheet_with`], each run of segments of a chain that `one_curve` says are pieces of one
/// curve swept into one wall where given ([`chain_joins`]; `scx_make::sweep_open_joined`,
/// `scx_paths::sweep_point_path_open_joined`).
fn swept_sheet(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &[crate::PathSeg],
    ctl: &crate::SweepControl,
    one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
) -> Result<Body> {
    ctl.check()?;
    if !crate::build::frame_ok(plane) {
        return Err(invalid("sweep frame is not finite and orthonormal"));
    }
    check_chains(chains, "sweep")?;
    if path.is_empty() || path.len() > 1000 {
        return Err(invalid("the path needs 1…1000 segments"));
    }
    let how = crate::scx::ops::sweep::path_frame(&crate::sweep_api::options(ctl)).map_err(KernelError::from)?;
    let spans = crate::sweep_api::spans(path);
    let segs = spans.iter().map(crate::scx::ops::sweep::space_seg).collect::<std::result::Result<Vec<_>, _>>().map_err(KernelError::from)?;
    let exact = crate::scx::ops::sweep::exact_pieces(&spans).map_err(KernelError::from)?;
    let first = segs.first().ok_or_else(|| invalid("the path has no start"))?;
    let t0 = first.tangents().map(|(t, _)| crate::loft_shape::sv(t)).ok_or_else(|| invalid("a path segment has no direction"))?;
    let start = crate::loft_shape::sp(first.start());
    let n = plane.normal().normalized().ok_or_else(|| invalid("sweep frame has no normal"))?;
    // The curves' frame: on their plane, at the path's start where that lies on it (else the
    // start's foot on it), z the normal turned along the path (a parallel profile's as drawn).
    let foot = start - n * (start - plane.origin).dot(n);
    let z = if ctl.orientation == crate::SweepOrientation::Parallel || n.dot(t0) >= 0.0 { n } else { n * -1.0 };
    let frame = scx_num::frame::Frame::new(xp(foot), xv(z), xv(plane.x)).ok_or_else(|| invalid("sweep frame"))?;
    let fy = z.cross(plane.x);
    let to_frame = |p: Vec2| {
        let w = plane.to_world(p) - foot;
        Vec2::new(w.dot(plane.x), w.dot(fy))
    };
    let mut pieces = Vec::with_capacity(chains.len());
    let mut base = 0;
    for chain in chains {
        let joins = chain_joins(chain, one_curve);
        let made = with_cx(|cx| {
            let res = cx.doc.resolution();
            let profile = polycurve(chain, to_frame, res)?;
            if let Some(exact) = &exact {
                // The path read for this chain's reach (scx smooths short bridges only knowing it).
                let route =
                    scx_make::sweep_path_reaching(exact, scx_make::chain_reach(&profile), res).map_err(|e| invalid(format!("sweep path: {e}")))?;
                if scx_make::has_walls(&route, &how, res) {
                    let made = scx_make::sweep_open_joined(&profile, &joins, &frame, &route, &how, cx).map_err(sheet_sweep_error)?;
                    crate::scx::warned::say_all("surface sweep", None, &made.warnings());
                    let mut roles = Roles::new();
                    for piece in &made.faces.walls {
                        for walls in piece {
                            for (i, w) in walls.iter().enumerate() {
                                wall_roles(&mut roles, wall_faces(w).into_iter().map(|f| (i, f)), base);
                            }
                        }
                    }
                    return Ok((made.body, roles));
                }
            }
            let route = scx_paths::PointPath { pieces: vec![scx_paths::PathPiece::Segs(segs.clone())] };
            let mut budget = crate::scx::budget();
            let made = scx_paths::sweep_point_path_open_joined(&profile, &joins, &frame, &route, &how, cx, &mut budget).map_err(|e| match e {
                scx_paths::PathSweepCause::Make(m) => sheet_sweep_error(m),
                e => failed(format!("surface sweep: {e:?}")),
            })?;
            crate::scx::warned::say_all("surface sweep", None, &made.warnings());
            Ok::<_, KernelError>((made.body, Roles::new()))
        })?;
        base += chain.len();
        pieces.push(made);
    }
    sheet_of(pieces, None)
}

/// A surface swept from chains of sketch segments on `plane` along a 3D polyline path.
pub fn sweep_sheet_points(plane: &Plane, chains: &[Vec<Seg2>], path: &[Vec3]) -> Result<Body> {
    sweep_sheet_points_with(plane, chains, path, &crate::SweepControl::default())
}

/// [`sweep_sheet_points`] with sweep options (see [`sweep_sheet_with`]).
pub fn sweep_sheet_points_with(plane: &Plane, chains: &[Vec<Seg2>], path: &[Vec3], ctl: &crate::SweepControl) -> Result<Body> {
    let pts = crate::sweep_path::clean(path)?;
    let segs: Vec<crate::PathSeg> = pts.windows(2).map(|w| crate::PathSeg::Line { a: w[0], b: w[1] }).collect();
    sweep_sheet_with(plane, chains, &segs, ctl)
}

/// A surface swept from chains of sketch segments on `plane` along a path through 3D sketch curves
/// ([`crate::PointPath`]).
pub fn sweep_sheet_point_path_with(plane: &Plane, chains: &[Vec<Seg2>], path: &crate::PointPath, ctl: &crate::SweepControl) -> Result<Body> {
    sweep_sheet_with(plane, chains, &path.segs()?, ctl)
}

/// [`sweep_sheet_with`] with each run of free-form segments of one degree that `one_curve` says
/// are pieces of one curve (the spans of one spline or ellipse) swept as that curve into one wall
/// (`scx_make::sweep_open_joined`). A twist, an end scale, guide rails or an orientation direction
/// sweep a wall per segment, as scx's joined sweep does under laws or rails.
pub fn sweep_sheet_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &[crate::PathSeg],
    ctl: &crate::SweepControl,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    let joining = |s: &Seg2, t: &Seg2| crate::build::makes_one_wall(s, t, one_curve);
    swept_sheet(plane, chains, path, ctl, Some(&joining))
}

/// [`sweep_sheet_whole_curves`] along a path through 3D sketch curves.
pub fn sweep_sheet_point_path_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &crate::PointPath,
    ctl: &crate::SweepControl,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    sweep_sheet_whole_curves(plane, chains, &path.segs()?, ctl, one_curve)
}

// ---- Sheet lofts -----------------------------------------------------------------------------

/// A surface lofted through two or more sections, each a chain of sketch segments on its plane,
/// all open or all closed. Walls only, no caps; the history has no operands: every face is new,
/// from the segments it runs over.
pub fn loft_sheet(sections: &[(Plane, Vec<Seg2>)]) -> Result<Body> {
    loft_sheet_with_rails(sections, &[], crate::RailFit::Scale)
}

/// [`loft_sheet`] following guide rails (polylines from the first section to the last, through
/// every section's curve), `fit` saying how they reshape the sections between.
pub fn loft_sheet_with_rails(sections: &[(Plane, Vec<Seg2>)], rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    lofted_sheet(sections, None, rails, fit, true, &LoftShape::default())
}

/// [`loft_sheet_with_rails`] where the pieces of one drawn curve are one curve for the loft:
/// `joins[s][i]` says that piece `i` of section `s` comes from the same sketch curve as piece
/// `i - 1` (for a closed section, piece 0 as the last).
pub fn loft_sheet_with_rails_joined(sections: &[(Plane, Vec<Seg2>)], joins: &[Vec<bool>], rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    lofted_sheet(sections, Some(joins), rails, fit, true, &LoftShape::default())
}

/// [`loft_sheet_with_rails_joined`] as designs saved before it faced its faces built it: each
/// wall as scx builds it, whichever way the sections run.
pub fn loft_sheet_with_rails_legacy_sides(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
) -> Result<Body> {
    lofted_sheet(sections, Some(joins), rails, fit, false, &LoftShape::default())
}

/// [`loft_sheet_with_rails_joined`] with its shape control: `shape`'s connectors pair across the
/// sections, and its ends leave as it says (refused with rails). With `faced`, the walls face as
/// [`loft_sheet_with_rails_joined`]'s do; without, as scx builds them.
pub fn loft_sheet_shaped(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    faced: bool,
    shape: &LoftShape,
) -> Result<Body> {
    lofted_sheet(sections, Some(joins), rails, fit, faced, shape)
}

/// A section of a surface loft in space: either a planar chain of sketch segments on its plane,
/// or a chain of 3D sketch curves ([`crate::PointPath`]).
#[derive(Clone, Debug)]
pub enum SpaceLoftSection {
    Planar { plane: Plane, segs: Vec<Seg2> },
    Space(crate::PointPath),
}

/// [`loft_sheet_with_rails`] for sections that include 3D sketch curves, all open.
pub fn loft_sheet_space_with_rails(sections: &[SpaceLoftSection], rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    lofted_sheet_space(sections, None, rails, fit, true)
}

/// [`loft_sheet_space_with_rails`] where the pieces of one drawn curve are one curve for the loft.
///
/// `homogeneous_spacing` asks for the sections' spacing of before #33625
/// ([`crate::LoftShape::homogeneous_spacing`]); scx spaces them by points on them either way.
///
/// `steady` as [`crate::LoftShape::steady_halves`].
pub fn loft_sheet_space_with_rails_joined(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    let _ = (homogeneous_spacing, steady);
    lofted_sheet_space(sections, Some(joins), rails, fit, true)
}

/// [`loft_sheet_space_with_rails_joined`] as designs saved before it faced its faces built it:
/// each wall as scx builds it.
///
/// `homogeneous_spacing` asks for the sections' spacing of before #33625
/// ([`crate::LoftShape::homogeneous_spacing`]); scx spaces them by points on them either way.
///
/// `steady` as [`crate::LoftShape::steady_halves`].
pub fn loft_sheet_space_with_rails_legacy_sides(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    let _ = (homogeneous_spacing, steady);
    lofted_sheet_space(sections, Some(joins), rails, fit, false)
}

/// The refusal of connectors in a loft through 3D sketch curves: scx pairs such sections by their
/// lengths alone and takes no connector on them (`scx_make::loft::loft_open_space`).
fn space_connectors_unported() -> KernelError {
    unported(Gap::Sweeps, "a loft with connectors through 3D sketch curves").into()
}

/// The sections and connectors of a loft through 3D sketch curves, checked as main checks them
/// before it matches them.
fn check_space_connectors(sections: &[SpaceLoftSection], connectors: &[Vec<crate::SpaceLoftPoint>]) -> Result<()> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(invalid("a loft needs 2…50 sections"));
    }
    if sections.iter().any(space_loft_section_closed) {
        return Err(KernelError::Failed("not supported yet: connectors on a closed section in a loft through 3D sketch curves".into()));
    }
    for (c, at) in connectors.iter().enumerate() {
        if at.len() != sections.len() {
            return Err(invalid(format!(
                "loft connector {} has {} points: it needs one on each of the {} sections, in order",
                c + 1,
                at.len(),
                sections.len()
            )));
        }
    }
    Ok(())
}

/// The connectors a surface loft through open 3D sketch sections shows (#34055): each given one
/// (its place in `connectors`) and each pair of vertices the match finds by itself (`None`), with
/// its point on every section in loft order.
///
/// # Errors
/// As [`loft_sheet_space_connected`] for sections and connectors it refuses. Unported: scx does
/// not say how it pairs sections in space.
///
/// `steady` as [`crate::LoftShape::steady_halves`].
pub fn loft_space_shown(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<crate::SpaceLoftPoint>],
    steady: bool,
) -> Result<Vec<(Option<usize>, Vec<crate::SpaceLoftPoint>)>> {
    let _ = (joins, steady);
    check_space_connectors(sections, connectors)?;
    Err(space_connectors_unported())
}

/// The points the loft [`loft_space_shown`] shows pairs with the one at the fraction of a piece of
/// a section (`(section, piece, fraction)`): one on every section. `None` where there is no such
/// point.
///
/// # Errors
/// As [`loft_space_shown`].
///
/// `steady` as [`crate::LoftShape::steady_halves`].
pub fn loft_space_paired(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<crate::SpaceLoftPoint>],
    (section, _piece, _fraction): (usize, usize, f64),
    steady: bool,
) -> Result<Option<Vec<crate::SpaceLoftPoint>>> {
    let _ = (joins, steady);
    check_space_connectors(sections, connectors)?;
    if section >= sections.len() {
        return Ok(None);
    }
    Err(space_connectors_unported())
}

/// [`loft_sheet_space_with_rails_joined`] without rails, with `connectors` (#34055): each a point
/// on every section, in order, pairing those points as connectors pair the points of planar sketch
/// sections. Without connectors it is that loft.
///
/// # Errors
/// As [`loft_sheet_space_with_rails_joined`]; invalid input for a connector with not one point a
/// section; not supported yet for closed sections. Unported with any connector.
///
/// `steady` as [`crate::LoftShape::steady_halves`].
pub fn loft_sheet_space_connected(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<crate::SpaceLoftPoint>],
    faced: bool,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    let _ = (homogeneous_spacing, steady);
    if connectors.is_empty() {
        return lofted_sheet_space(sections, Some(joins), &[], crate::RailFit::default(), faced);
    }
    check_space_connectors(sections, connectors)?;
    Err(space_connectors_unported())
}

/// Whether a section of a loft through 3D sketch curves ([`loft_sheet_space_with_rails`]) is
/// closed: a planar one whose ends meet at the sketch chain's join tolerance
/// ([`loft_section_closed`]), a 3D one whose path ends within 1e-6 mm of where it starts. A
/// section with no curves, or a path that does not read, is not.
#[must_use]
pub fn space_loft_section_closed(sec: &SpaceLoftSection) -> bool {
    match sec {
        SpaceLoftSection::Planar { segs, .. } => !segs.is_empty() && loft_section_closed(segs),
        SpaceLoftSection::Space(path) => {
            path.segs_by_piece().ok().and_then(|segs| Some(segs.first()?.0.start().dist(segs.last()?.0.end()) <= 1e-6)).unwrap_or(false)
        }
    }
}

/// Whether a section's ends meet as its curves meet each other: a 3D path's within
/// [`crate::PATH_JOIN`], where the path goes further from its start than that; a planar one's as
/// [`space_loft_section_closed`] says. Wider than that for a path: for a loft whose other sections
/// say it is one of closed sections, so that a loft of open sections stays one (main's #37918).
#[must_use]
pub fn space_loft_section_meets(sec: &SpaceLoftSection) -> bool {
    let SpaceLoftSection::Space(path) = sec else { return space_loft_section_closed(sec) };
    if space_loft_section_closed(sec) {
        return true;
    }
    let Ok(segs) = path.segs_by_piece() else { return false };
    let (Some((first, _)), Some((last, _))) = (segs.first(), segs.last()) else { return false };
    let start = first.start();
    let near = |p: Vec3| p.dist(start) <= crate::PATH_JOIN;
    near(last.end()) && segs.iter().any(|(s, _)| s.along(0.5).is_some_and(|(p, _)| !near(p)))
}

/// Whether the ends of an ordered planar section meet, at the sketch chain's join tolerance.
/// This distinguishes a loop from an open chain; it does not validate the section.
#[must_use]
pub fn loft_section_closed(chain: &[Seg2]) -> bool {
    match (chain.first(), chain.last()) {
        (Some(first), Some(last)) => last.end().dist(first.start()) <= 1e-6,
        _ => false,
    }
}

/// An uncapped loft through two closed planar sketch sections with a single G1 end
/// (`scx_make::loft::loft_sheet_planar_g1`). The given segments are the position constraints and
/// name the walls, numbered section after section; `tangent_at` selects section 0 or 1, `crown`
/// (-0.9 to 3) shapes that end, and `faced` sets the side of the sheet as in
/// [`loft_sheet_with_rails`].
pub fn loft_sheet_planar_g1(sections: &[(Plane, Vec<Seg2>); 2], tangent_at: usize, crown: f64, faced: bool) -> Result<Body> {
    let at = match tangent_at {
        0 => scx_make::loft::End::Start,
        1 => scx_make::loft::End::End,
        _ => return Err(invalid("a G1 loft's tangent end is its first or last section")),
    };
    if !sheet_sections_closed(sections)? {
        return Err(invalid("a G1 loft's sections must both be closed"));
    }
    let [first, last] = [&sections[0], &sections[1]].map(|(plane, chain)| section_of(plane, chain));
    let (first, last) = (first?, last?);
    let made =
        with_cx(|cx| scx_make::loft::loft_sheet_planar_g1(&first, &last, at, crown, faced, cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
    crate::validation::loft_warnings(&made.warnings());
    // Each wall from the given segments it runs over, numbered section after section.
    let bases = section_bases(sections.iter().map(|(_, c)| c.len()));
    let mut roles = Roles::new();
    for face in &made.faces {
        let list = roles.entry(face.face).or_default();
        for c in &face.sources {
            if let Some(base) = bases.get(c.section) {
                list.push(FaceOrigin::Profile { segment: base + c.curve });
            }
        }
    }
    Ok(fresh(made.body, &roles, &[]))
}

/// Whether a sheet loft's `sections` are all closed (`true`) or all open, checked as a loft takes
/// them: 2 to 50 sections, each with curves, on a frame, its chain valid.
fn sheet_sections_closed(sections: &[(Plane, Vec<Seg2>)]) -> Result<bool> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(invalid("a loft needs 2…50 sections"));
    }
    let closed: Vec<bool> = sections
        .iter()
        .map(|(_, c)| match (c.first(), c.last()) {
            (Some(_), Some(_)) if c.len() <= 4096 => Ok(loft_section_closed(c)),
            _ => Err(invalid("a loft section has no curves, or too many")),
        })
        .collect::<Result<_>>()?;
    let all_closed = closed.iter().all(|c| *c);
    if !all_closed && closed.iter().any(|c| *c) {
        return Err(invalid("the loft sections must be all open or all closed"));
    }
    for (plane, chain) in sections {
        if !crate::build::frame_ok(plane) {
            return Err(invalid("a loft section's frame is not finite and orthonormal"));
        }
        check_chains(std::slice::from_ref(chain), "loft")?;
    }
    Ok(all_closed)
}

/// The sections as scx's, each with its joins (`joins[s][i]`: piece `i` goes on the drawn curve
/// of the piece before it; an open chain's first piece follows none).
fn scx_sections(sections: &[(Plane, Vec<Seg2>)], joins: Option<&[Vec<bool>]>, closed: bool) -> Result<Vec<scx_make::loft::Section>> {
    sections
        .iter()
        .enumerate()
        .map(|(k, (plane, chain))| {
            let s = section_of(plane, chain)?;
            Ok(match joins {
                Some(j) => {
                    let flags = (0..chain.len()).map(|i| (closed || i > 0) && j.get(k).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect();
                    s.with_joins(flags)
                }
                None => s,
            })
        })
        .collect()
}

/// The first segment number of each section, numbered section after section.
fn section_bases(counts: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut next = 0;
    counts
        .into_iter()
        .map(|c| {
            next += c;
            next - c
        })
        .collect()
}

/// A rail fit as scx's.
fn rail_fit(fit: crate::RailFit) -> scx_make::RailFit {
    match fit {
        // As the solid loft: one warp, square to the rails, for new and saved lofts (#36339).
        crate::RailFit::Scale | crate::RailFit::LeaningWarp => scx_make::RailFit::Scale,
        crate::RailFit::Stretch => scx_make::RailFit::Stretch,
    }
}

/// The loft's ends as scx takes them.
fn loft_how(shape: &LoftShape) -> Result<scx_make::loft::Loft> {
    let (connectors, _) = loft_shape::Pins { connectors: &shape.connectors, guides: &[] }.ops(false);
    let mut how = loft_shape::loft_by(shape.angle_rule).with_connectors(connectors);
    if let Some([a, b]) = shape.ends(false)? {
        how = how.with_ends(a, b);
    } else if !shape.leaves_default() {
        let [a, b] = shape.leaves(false)?;
        how = how.with_ends(scx_make::loft::LoftEnd::Leave(a), scx_make::loft::LoftEnd::Leave(b));
    }
    Ok(how)
}

/// The sheet of the open sections' loft (`scx_make::loft::loft_open`), each face from the
/// section segments it runs over.
fn open_sheet(made: scx_make::Made<scx_make::loft::LoftSheet>, bases: &[usize], sides: Option<&[Side]>) -> Result<Body> {
    let mut roles = Roles::new();
    for face in &made.faces.faces {
        let list = roles.entry(face.face).or_default();
        for c in &face.sources {
            if let Some(base) = bases.get(c.section) {
                list.push(FaceOrigin::Profile { segment: base + c.curve });
            }
        }
    }
    let (brep, roles) = faced(made.body, roles, sides)?;
    crate::validation::loft_warnings(&made.faces.warnings);
    Ok(fresh(brep, &roles, &[]))
}

/// The sides of the walls the pin's legacy loft (designs saved before `faced`) gives: SMLib's
/// skin normal, the way across the sections crossed with the way the first section runs, the
/// sections in solidcore's canonical order (kernel-solidcore `lofted_sheet` / `sheet_matched`
/// without `faced_at_section`; `build::loft_reversed`: last first when the step from the first
/// section's centre to the last's has a negative largest component; each section wound as the
/// first). Sampled at the middle of each segment of that first section (sc-911 G29, scx PF4623).
/// A closed section counts counter-clockwise about its plane's normal, whichever way it was drawn
/// (APP-163, decision 237).
fn legacy_loft_sides(sections: &[(Plane, Vec<Seg2>)], closed: bool) -> Option<Vec<Side>> {
    let centre = |(plane, segs): &(Plane, Vec<Seg2>)| {
        let n = segs.len().max(1) as f64;
        let sum = segs.iter().fold(Vec2::ZERO, |acc, s| acc + s.point_at(0.5));
        plane.to_world(sum * (1.0 / n))
    };
    let (first, last) = (sections.first()?, sections.last()?);
    let step = centre(last) - centre(first);
    let big = [step.x, step.y, step.z].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.0);
    let reversed = closed && big < 0.0;
    let (lead, next, base) = if reversed {
        (last, sections.get(sections.len().checked_sub(2)?)?, section_bases(sections.iter().map(|(_, c)| c.len())).last().copied()?)
    } else {
        (first, sections.get(1)?, 0)
    };
    let (plane, segs) = lead;
    let backwards = closed && solidcraft_values::Loop2 { segs: segs.clone() }.signed_area() < 0.0;
    let across = (centre(next) - centre(lead)) * if backwards { -1.0 } else { 1.0 };
    Some(
        segs.iter()
            .enumerate()
            .map(|(i, s)| {
                let t = plane.dir_to_world(s.derivative(0.5));
                (base + i, plane.to_world(s.point_at(0.5)), across.cross(t))
            })
            .collect(),
    )
}

/// The sides the walls of a loft face at its first section (`segs` on `plane`): its segments'
/// directions crossed with its normal, counted counter-clockwise about the normal when `closed`
/// (so out of the region it bounds).
fn first_section_sides(plane: &Plane, segs: &[Seg2], closed: bool) -> Vec<Side> {
    let backwards = closed && solidcraft_values::Loop2 { segs: segs.to_vec() }.signed_area() < 0.0;
    sides_of(plane, segs, 0, backwards, |v, _| v)
}

/// The degree across the sections of a sheet lofted through its sections' curves as given.
const SHEET_DEGREE: usize = 3;

/// A planar chain's segments as exact NURBS curves in space.
pub(crate) fn chain_curves(plane: &Plane, chain: &[Seg2]) -> Result<Vec<scx_nurbs::NurbsCurve<3>>> {
    chain
        .iter()
        .map(|s| crate::loft_rails::loft_curve(&crate::loft_rails::path_seg_nurbs(&crate::PathSeg::Curve { plane: *plane, seg: *s })?))
        .collect()
}

/// Curves as scx's patch sides, each over its own domain.
pub(crate) fn patch_sides(curves: &[scx_nurbs::NurbsCurve<3>]) -> Vec<scx_make::PatchSide> {
    curves
        .iter()
        .map(|c| {
            let interval = c.domain();
            scx_make::PatchSide::new(scx_curve::Curve::Nurbs(Arc::new(c.clone())), interval)
        })
        .collect()
}

/// The direction of the line every control point of `curve` lies within `zone` of (through its
/// first and farthest points): the curve is straight, as it lies in the hull of its control
/// points. `None` for a curve that is not.
fn straight(curve: &scx_nurbs::NurbsCurve<3>, zone: f64) -> Option<Vec3> {
    let pts: Vec<Vec3> = curve.points().iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let a = pts.first().copied()?;
    let far = pts.iter().copied().max_by(|p, q| p.dist(a).total_cmp(&q.dist(a)))?;
    let d = (far - a).normalized()?;
    pts.iter().all(|p| (*p - a - d * (*p - a).dot(d)).len() <= zone).then_some(d)
}

/// The middle of a curve's control points (a straight section's: the middle of its line, near
/// enough to place the plane through it).
fn middle(curve: &scx_nurbs::NurbsCurve<3>) -> Vec3 {
    let pts = curve.points();
    let sum = pts.iter().fold(Vec3::ZERO, |s, p| s + Vec3::new(p[0], p[1], p[2]));
    sum * (1.0 / pts.len().max(1) as f64)
}

/// The sheet lofted through open sections (each its curves, joined into one, and its plane when
/// it lies in one) held to guide `rails` (`scx_make::loft::loft_rails_space`): its one face from
/// every section segment.
fn rails_space(
    curves: &[Vec<scx_nurbs::NurbsCurve<3>>],
    planes: &[Option<Plane>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    counts: &[usize],
    sides: Option<&[Side]>,
    count: usize,
    open: Option<&[scx_make::loft::OpenSection]>,
) -> Result<Body> {
    crate::sweeps::check_rail_count(rails.len())?;
    let first = planes.first().and_then(Option::as_ref);
    let rails = rails.iter().map(|r| loft_shape::rail_curve(r, first)).collect::<Result<Vec<_>>>()?;
    let made = with_cx(|cx| {
        let zone = cx.doc.resolution().zone().mm();
        let joined = match open {
            // Matched as the pin's app matches open sections (`open_sections` / `open_space_sections`:
            // runs paired, a section running against the one before it turned round).
            Some(given) => {
                scx_make::loft::open_space_curves(given, cx).map_err(|e| sheet_loft_error(e, count))?.into_iter().map(|c| c.curve).collect::<Vec<_>>()
            }
            None => curves
                .iter()
                .enumerate()
                .map(|(k, c)| scx_make::loft::joined_pieces(c, zone).map_err(|e| invalid(format!("loft section {}: {e}", k + 1))))
                .collect::<Result<Vec<_>>>()?,
        };
        let lines: Vec<Option<Vec3>> = joined.iter().map(|c| straight(c, zone)).collect();
        let middles: Vec<Vec3> = joined.iter().map(middle).collect();
        let mut given = Vec::with_capacity(curves.len());
        for (k, (curve, plane)) in joined.into_iter().zip(planes).enumerate() {
            let plane = match (plane, lines.get(k).copied().flatten()) {
                // A straight section lies in every plane through its line, so the plane it was
                // drawn in says nothing about the loft (#4056): it takes the plane through its
                // line facing most nearly as the nearest curved section does, or along the loft
                // when every section is straight.
                (Some(p), Some(d)) => {
                    let facing = (1..planes.len())
                        .flat_map(|j| [k.checked_sub(j), Some(k + j)])
                        .flatten()
                        .find(|&j| lines.get(j).is_some_and(Option::is_none) && planes.get(j).is_some_and(Option::is_some))
                        .and_then(|j| planes.get(j).copied().flatten())
                        .map(|q| q.normal());
                    let mid = middles.get(k).copied().unwrap_or(p.origin);
                    let along = middles.get(k + 1).map(|q| *q - mid).or_else(|| k.checked_sub(1).and_then(|j| middles.get(j)).map(|q| mid - *q));
                    let n = [facing, along]
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r.normalized())
                        .map(|r| r - d * r.dot(d))
                        .find(|n| n.len() > 1e-6)
                        .and_then(|n| n.normalized())
                        .unwrap_or_else(|| p.normal());
                    Some((xp(mid), xv(n).normalized().ok_or_else(|| invalid("a loft section's plane has no normal"))?))
                }
                (Some(p), None) => Some((xp(p.origin), xv(p.normal()).normalized().ok_or_else(|| invalid("a loft section's plane has no normal"))?)),
                (None, _) => None,
            };
            given.push(scx_make::loft::CurveSection { curve, plane });
        }
        let size = loft_shape::points_size(given.iter().flat_map(|s| s.curve.points().iter().map(|p| Vec3::new(p[0], p[1], p[2]))));
        let tolerance = crate::loft_shape::rail_tolerance(cx, size).map_err(|_| invalid("the loft's tolerance"))?;
        scx_make::loft::loft_rails_space(&given, &rails, rail_fit(fit), tolerance, scx_make::loft::SpaceEnds::Open, cx)
            .map_err(|e| sheet_loft_error(e, count))
    })?;
    crate::validation::loft_warnings(&made.warnings());
    let faces = match &made.faces.skin {
        scx_make::loft::SpaceSkin::Sheet(f) => vec![*f],
        scx_make::loft::SpaceSkin::Tube(fs) => fs.clone(),
        scx_make::loft::SpaceSkin::Solid { walls, .. } => walls.clone(),
    };
    let total: usize = counts.iter().sum();
    let mut roles = Roles::new();
    for f in faces {
        roles.entry(f).or_default().extend((0..total).map(|segment| FaceOrigin::Profile { segment }));
    }
    let (brep, roles) = faced(made.body, roles, sides)?;
    Ok(fresh(brep, &roles, &[]))
}

/// Refuses, by name, a surface loft with free ends and no rails between closed `sections` that all
/// lie in one plane (main's #33031 makes the ring between them, face by face): scx's loft takes no
/// two neighbours in one plane.
pub(crate) fn refuse_ring_in_one_plane(sections: &[(Plane, Vec<Seg2>)]) -> Result<()> {
    if let [(first, _), rest @ ..] = sections
        && !rest.is_empty()
        && rest.iter().all(|(plane, _)| crate::planar::same_plane(first, plane))
    {
        return Err(unported(Gap::Sweeps, "a surface loft between closed sections that lie in one plane (scx PF11209)").into());
    }
    Ok(())
}

fn lofted_sheet(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    face: bool,
    shape: &LoftShape,
) -> Result<Body> {
    let all_closed = sheet_sections_closed(sections)?;
    let sides = match sections.first() {
        Some((plane, segs)) if face => Some(first_section_sides(plane, segs, all_closed)),
        _ => legacy_loft_sides(sections, all_closed),
    };
    let joins = joins.filter(|j| !j.is_empty());
    if joins.is_none() && !shape.is_plain() {
        return Err(invalid("a loft's connectors and end angles need its sections' runs of one curve"));
    }
    shape.refuse_leave_with_rails(rails.len())?;
    if rails.len() > 2 && !shape.connectors.is_empty() {
        return Err(loft_shape::refuse_many_rails());
    }
    let given = scx_sections(sections, joins, all_closed)?;
    let bases = section_bases(sections.iter().map(|(_, c)| c.len()));
    let counts: Vec<usize> = sections.iter().map(|(_, c)| c.len()).collect();
    if !all_closed {
        if !shape.free_ends() {
            return Err(invalid("a surface loft of open sections takes its square ends from loft_sheet_square_ends, not its shape"));
        }
        if !rails.is_empty() || !shape.leaves_default() {
            if !shape.connectors.is_empty() {
                return Err(invalid("a surface loft of open sections along guide rails, or with end angles, takes no connectors: remove them"));
            }
            let curves = sections.iter().map(|(p, c)| chain_curves(p, c)).collect::<Result<Vec<_>>>()?;
            if !rails.is_empty() {
                let planes = sections.iter().map(|(p, _)| Some(*p)).collect::<Vec<_>>();
                let open: Vec<scx_make::loft::OpenSection> = given.iter().cloned().map(scx_make::loft::OpenSection::Flat).collect();
                return rails_space(&curves, &planes, rails, fit, &counts, sides.as_deref(), sections.len(), Some(&open));
            }
            // End angles: the sheet through the sections' curves as given (`loft_sheet`), its
            // ends left as the shape says.
            let leaves = shape.leaves(false)?;
            let patches: Vec<Vec<scx_make::PatchSide>> = curves.iter().map(|c| patch_sides(c)).collect();
            let made = with_cx(|cx| loft_shape::sheet_by(&patches, SHEET_DEGREE, leaves, shape.angle_rule, cx))
                .map_err(|e| sheet_loft_error(e, sections.len()))?;
            return open_sheet(made, &bases, sides.as_deref());
        }
        let (connectors, _) = loft_shape::Pins { connectors: &shape.connectors, guides: &[] }.ops(false);
        let made = with_cx(|cx| scx_make::loft::loft_open(&given, &connectors, cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
        return open_sheet(made, &bases, sides.as_deref());
    }
    if rails.is_empty() && shape.free_ends() {
        refuse_ring_in_one_plane(sections)?;
    }
    let how = loft_how(shape)?;
    let drawn = rails;
    let rails = drawn.iter().map(|r| loft_shape::rail_curve(r, sections.first().map(|(p, _)| p))).collect::<Result<Vec<_>>>()?;
    let made = with_cx(|cx| {
        if rails.is_empty() {
            scx_make::loft::loft(&given, &how, cx)
        } else {
            let size = loft_shape::sections_size(sections.iter().map(|(p, segs)| (p, segs.as_slice())));
            let tolerance = crate::loft_shape::rail_tolerance(cx, size)?;
            scx_make::loft::loft_rails(&given, &how, &rails, rail_fit(fit), tolerance, cx)
        }
    })
    .map_err(|e| {
        let given: Vec<(&Plane, &[Seg2])> = sections.iter().map(|(p, segs)| (p, segs.as_slice())).collect();
        loft_shape::rail_off_section(&e, &given, drawn, false).unwrap_or_else(|| sheet_loft_error(e, sections.len()))
    })?;
    capless_sheet(made, &bases, &counts, sides.as_deref())
}

/// The sheet through closed flat sections, in order, through their own curves
/// (`scx_make::loft::loft_uncapped`); `joins` as in [`loft_sheet_with_rails_joined`]. Where all are
/// `smooth` the loft has one wall, paired from where each curve starts, which is only how it was drawn:
/// it starts at the shortest of the pairs scx finds between the sections' joints instead.
pub(crate) fn loft_closed_sheet(sections: &[(Plane, Vec<Seg2>)], joins: &[Vec<bool>], smooth: bool) -> Result<Body> {
    if !sheet_sections_closed(sections)? {
        return Err(invalid("the loft sections must all be closed"));
    }
    let given = scx_sections(sections, Some(joins), true)?;
    let mut shape = LoftShape::default();
    if smooth {
        let long = |pair: &LoftShown| {
            let at: Option<Vec<Vec3>> =
                pair.points.iter().zip(sections).map(|(p, (plane, segs))| Some(plane.to_world(segs.get(p.piece)?.point_at(p.fraction)))).collect();
            at.map_or(f64::INFINITY, |at| at.windows(2).map(|w| w[0].dist(w[1])).sum())
        };
        let pairs = loft_shown(sections, &[], &[], &shape, false)?;
        shape.connectors.extend(pairs.into_iter().min_by(|a, b| long(a).total_cmp(&long(b))).map(|pair| pair.points));
    }
    let how = loft_how(&shape)?;
    let made = with_cx(|cx| scx_make::loft::loft_uncapped(&given, &how, cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
    let counts: Vec<usize> = sections.iter().map(|(_, c)| c.len()).collect();
    let sides = sections.first().map(|(plane, segs)| first_section_sides(plane, segs, true));
    capless_sheet(made, &section_bases(counts.iter().copied()), &counts, sides.as_deref())
}

/// The walls of a closed sections' solid loft, its caps left out: each face from the section
/// segments it runs over.
fn capless_sheet(made: scx_make::Made<scx_make::loft::LoftFaces>, bases: &[usize], counts: &[usize], sides: Option<&[Side]>) -> Result<Body> {
    // The solid's walls, its caps left out.
    let caps: Vec<FaceId> = [made.faces.start, made.faces.end].into_iter().flatten().collect();
    let mut roles = Roles::new();
    for (j, f) in made.faces.walls.iter().enumerate() {
        for ((on, base), _) in made.faces.sources.iter().zip(bases).zip(counts) {
            for s in on.get(j).into_iter().flatten() {
                roles.entry(*f).or_default().push(FaceOrigin::Profile { segment: base + s });
            }
        }
    }
    let (brep, roles) = if caps.is_empty() {
        (made.body, roles)
    } else {
        let r = with_cx(|cx| scx_local::remove_faces(&made.body, &caps, cx)).map_err(|e| scx_err("surface loft: leaving out the caps", e))?;
        let roles = carried(&r.done.body, &r.done.changes, &[&roles]);
        (r.done.body, roles)
    };
    let (brep, roles) = faced(brep, roles, sides)?;
    crate::validation::loft_warnings(&made.faces.warnings);
    Ok(fresh(brep, &roles, &[]))
}

/// Whether a planar sketch chain spans a plane of its own: a section [`loft_sheet_square_ends`]
/// can be square to. A straight chain spans none (`scx_curve::plane_of` finds no single plane).
#[must_use]
pub fn loft_section_spans_plane(chain: &[Seg2]) -> bool {
    let Some(xy) = Plane::new(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)) else { return false };
    let path: Vec<crate::PathSeg> = chain.iter().map(|s| crate::PathSeg::Curve { plane: xy, seg: *s }).collect();
    !path.is_empty() && crate::PathSeg::plane_normal(&path, 1e-9).is_some()
}

/// [`loft_sheet_shaped`] whose ends meet the straight extrusion of their section square to its
/// plane (#20545), as a solid loft's do: `continuity[e]` `g0` passes through that section, `g1`
/// leaves it square to its plane, `g2` also with no bend across it, `g3` also with no change of
/// that bend, all exactly (`scx_make::loft::LoftEnd::Square`). `crown[e]` (−0.9 to 3) scales how
/// fast a square end leaves: 0 at the speed of the straight way to the next section. Closed
/// sections are lofted as the solid loft is and its caps left out; open ones through
/// `scx_make::loft::loft_sheet_with_ends`, their curves as given. At least one end is above `g0`.
///
/// # Errors
/// Both ends `g0`, an end past `g3`, a crown outside −0.9 to 3, and what scx refuses.
///
/// `homogeneous_spacing` asks for the sections' spacing of before #33625
/// ([`crate::LoftShape::homogeneous_spacing`]); scx spaces them by points on them either way.
/// `control_point_ends` as [`crate::LoftShape::control_point_ends`]: scx has one way for an end to
/// leave either way.
///
/// `steady` as [`crate::LoftShape::steady_halves`].
pub fn loft_sheet_square_ends(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    faced: bool,
    continuity: [crate::Continuity; 2],
    crown: [f64; 2],
    homogeneous_spacing: bool,
    control_point_ends: bool,
    steady: bool,
) -> Result<Body> {
    let _ = (homogeneous_spacing, control_point_ends, steady);
    use scx_make::loft::LoftEnd;
    if continuity == [crate::Continuity::G0; 2] {
        return Err(invalid("a surface loft with square ends needs an end above g0"));
    }
    let mut ends = [LoftEnd::Free; 2];
    for ((end, g), c) in ends.iter_mut().zip(continuity).zip(crown) {
        let g = crate::continuity_order::built_by(g, crate::Construction::LoftEnds)?;
        if !(-0.9..=3.0).contains(&c) {
            return Err(invalid("a surface loft's crown must be within -0.9 and 3"));
        }
        if g != crate::Continuity::G0 {
            *end = LoftEnd::Square { weight: 1.0 + c, order: g.order() };
        }
    }
    let all_closed = sheet_sections_closed(sections)?;
    let sides = match sections.first() {
        Some((plane, segs)) if faced => Some(first_section_sides(plane, segs, all_closed)),
        _ => None,
    };
    let bases = section_bases(sections.iter().map(|(_, c)| c.len()));
    let counts: Vec<usize> = sections.iter().map(|(_, c)| c.len()).collect();
    if all_closed {
        let given = scx_sections(sections, Some(joins).filter(|j| !j.is_empty()), true)?;
        let [a, b] = ends;
        // Square ends ask no angle for the rule to hold.
        let how = loft_shape::loft_by(crate::LoftAngleRule::AlongEnd).with_ends(a, b);
        let made = with_cx(|cx| scx_make::loft::loft(&given, &how, cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
        return capless_sheet(made, &bases, &counts, sides.as_deref());
    }
    let curves = sections.iter().map(|(p, c)| chain_curves(p, c)).collect::<Result<Vec<_>>>()?;
    let patches: Vec<Vec<scx_make::PatchSide>> = curves.iter().map(|c| patch_sides(c)).collect();
    let made = with_cx(|cx| scx_make::loft::loft_sheet_with_ends(&patches, ends, cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
    open_sheet(made, &bases, sides.as_deref())
}

/// The lofted sheet `body` kept between two of the sections it runs through (main's #37711):
/// `sections` are all of them as the loft was given them, `keep` the indices of the two, each wall
/// cut back, exactly, to the lines of its surface those sections lie along. scx has no such cut
/// yet, so it is refused by name.
///
/// # Errors
/// A `keep` that does not name two of the sections; otherwise not supported yet.
pub fn loft_sheet_relimited(body: &Body, sections: &[SpaceLoftSection], keep: [usize; 2]) -> Result<Body> {
    body.require_brep("stopping a loft at its sections")?;
    let [a, b] = keep;
    if a == b || a.max(b) >= sections.len() {
        return Err(invalid("the loft cannot stop at those sections: pick two different sections of it"));
    }
    Err(unported(Gap::Sweeps, "stopping a surface loft at two of the sections it runs through").into())
}

/// scx's refusal of [`lofted_sheet_space`]'s loft without rails in the app's words: more curves
/// in all its sections than the skin takes is a size ([`KernelError::TooLarge`]), as the pin's
/// `lofted_sheet_space` refuses it against `solidcore_ops::sweep::MAX_CURVES` (16384, scx's
/// [`scx_make::loft::MAX_SECTION_CURVES`]); the rest as [`sheet_loft_error`].
fn space_loft_error(e: scx_make::MakeError, count: usize) -> KernelError {
    if let scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(scx_make::loft::LoftRefusal::TooManyCurves { count: curves })) = &e {
        return KernelError::TooLarge(
            format!(
                "a surface loft takes at most {} curves in all its sections and stations, this one has {curves}",
                scx_make::loft::MAX_SECTION_CURVES
            )
            .into(),
        );
    }
    sheet_loft_error(e, count)
}

/// scx's refusal of a sheet loft in the app's words.
fn sheet_loft_error(e: scx_make::MakeError, count: usize) -> KernelError {
    if let scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(r)) = &e {
        return loft_shape::refusal(r, count, false);
    }
    if let Some(k) = loft_shape::leave_refused(&e, false) {
        return k;
    }
    make_error("surface loft", e)
}

/// The most pieces one section of [`lofted_sheet_space`] takes (the pin's
/// `MAX_SPACE_SECTION_PIECES`, kernel-solidcore `surfaces.rs`).
const MAX_SPACE_SECTION_PIECES: usize = 4096;

/// A section of [`lofted_sheet_space`] of `n` pieces, checked as the pin's `open_space_sections`
/// checks it: past [`MAX_SPACE_SECTION_PIECES`] a size the loft through the sections' own curves
/// does not take ([`KernelError::TooLarge`], the pin's `too_many_pieces`), which a caller may
/// build another way (the app blends such sections); none at all is invalid input.
fn space_section_pieces(n: usize) -> Result<()> {
    if n > MAX_SPACE_SECTION_PIECES {
        return Err(KernelError::TooLarge(format!("a loft section takes at most {MAX_SPACE_SECTION_PIECES} pieces, this one has {n}").into()));
    }
    if n == 0 {
        return Err(invalid("a loft section has no curves"));
    }
    Ok(())
}

/// A 3D sketch section's pieces as scx's patch sides, and whether each joins the one before it.
fn space_sides(path: &crate::PointPath, joined: bool) -> Result<(Vec<scx_make::PatchSide>, Vec<bool>)> {
    let segs = path.segs_by_piece()?;
    space_section_pieces(segs.len())?;
    let mut sides = Vec::with_capacity(segs.len());
    for (s, _) in &segs {
        let c = crate::loft_rails::loft_curve(&crate::loft_rails::path_seg_nurbs(s)?)?;
        let interval = c.domain();
        sides.push(scx_make::PatchSide::new(scx_curve::Curve::Nurbs(Arc::new(c)), interval));
    }
    let joins = (0..segs.len()).map(|i| joined && i > 0 && segs.get(i - 1).zip(segs.get(i)).is_some_and(|(a, b)| a.1 == b.1)).collect();
    Ok((sides, joins))
}

fn lofted_sheet_space(
    sections: &[SpaceLoftSection],
    joins: Option<&[Vec<bool>]>,
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    face: bool,
) -> Result<Body> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(invalid("a loft needs 2…50 sections"));
    }
    if !rails.is_empty() {
        // Along guide rails: each section one curve (`scx_make::loft::loft_rails_space`).
        let mut curves = Vec::with_capacity(sections.len());
        let mut planes = Vec::with_capacity(sections.len());
        for sec in sections {
            match sec {
                SpaceLoftSection::Planar { plane, segs } => {
                    if !crate::build::frame_ok(plane) {
                        return Err(invalid("a loft section's frame is not finite and orthonormal"));
                    }
                    space_section_pieces(segs.len())?;
                    check_chains(std::slice::from_ref(segs), "loft")?;
                    curves.push(chain_curves(plane, segs)?);
                    planes.push(Some(*plane));
                }
                SpaceLoftSection::Space(path) => {
                    let segs = path.segs()?;
                    space_section_pieces(segs.len())?;
                    curves.push(
                        segs.iter().map(|s| crate::loft_rails::loft_curve(&crate::loft_rails::path_seg_nurbs(s)?)).collect::<Result<Vec<_>>>()?,
                    );
                    planes.push(None);
                }
            }
        }
        let counts: Vec<usize> = curves.iter().map(Vec::len).collect();
        let sides = space_loft_sides(sections, face)?;
        // Open sections are paired and turned as the pin's app does (`open_space_sections`, the
        // twin of sc-911 G7 [71]'s planar route); with a closed section, every section is
        // lofted as drawn (1e-6, the sketch's closing tolerance, as `loft_section_closed`).
        let closed = |s: &SpaceLoftSection| match s {
            SpaceLoftSection::Planar { segs, .. } => loft_section_closed(segs),
            SpaceLoftSection::Space(path) => {
                let points = path.points();
                points.first().zip(points.last()).is_some_and(|(a, b)| points.len() > 2 && a.dist(*b) <= 1e-6)
            }
        };
        let open = if sections.iter().any(closed) { None } else { Some(open_space_sections(sections, joins.filter(|j| !j.is_empty()))?.0) };
        return rails_space(&curves, &planes, rails, fit, &counts, sides.as_deref(), sections.len(), open.as_deref());
    }
    let (given, counts) = open_space_sections(sections, joins.filter(|j| !j.is_empty()))?;
    let made = with_cx(|cx| scx_make::loft::loft_open_space(&given, cx)).map_err(|e| space_loft_error(e, sections.len()))?;
    let sides = space_loft_sides(sections, face)?;
    open_sheet(made, &section_bases(counts), sides.as_deref())
}

/// The sides the walls of a loft through 3D sketch curves face. With `face`, a planar first section
/// gives them as in a planar loft ([`first_section_sides`]). Otherwise they are the pin's skin
/// normals, as in [`legacy_loft_sides`]: the way across from the first section to the next crossed
/// with the way the first one runs. scx's own faces look the other way, so Thicken and Offset
/// Surface went to the other side of such a loft than in the design the release saved. `None`, scx's
/// own sides, where a section is closed.
fn space_loft_sides(sections: &[SpaceLoftSection], face: bool) -> Result<Option<Vec<Side>>> {
    if let (true, Some(SpaceLoftSection::Planar { plane, segs })) = (face, sections.first()) {
        return Ok(Some(first_section_sides(plane, segs, false)));
    }
    if sections.iter().any(space_loft_section_closed) {
        return Ok(None);
    }
    // Each segment of a section at its middle, with its direction there.
    let middles = |sec: &SpaceLoftSection| -> Result<Vec<Option<(Vec3, Vec3)>>> {
        Ok(match sec {
            SpaceLoftSection::Planar { plane, segs } => {
                segs.iter().map(|s| Some((plane.to_world(s.point_at(0.5)), plane.dir_to_world(s.derivative(0.5))))).collect()
            }
            SpaceLoftSection::Space(path) => path.segs_by_piece()?.iter().map(|(s, _)| s.along(0.5)).collect(),
        })
    };
    let centre = |m: &[Option<(Vec3, Vec3)>]| {
        let n = m.iter().flatten().count().max(1) as f64;
        m.iter().flatten().fold(Vec3::ZERO, |sum, (p, _)| sum + *p) * (1.0 / n)
    };
    let (Some(first), Some(next)) = (sections.first(), sections.get(1)) else { return Ok(None) };
    let lead = middles(first)?;
    let across = centre(&middles(next)?) - centre(&lead);
    Ok(Some(lead.iter().enumerate().filter_map(|(i, m)| m.map(|(p, t)| (i, p, across.cross(t)))).collect()))
}

/// Open loft sections, planar or in space, as scx's open sections, with each one's curve
/// count; `joins` as the loft gives them. A closed planar section is refused.
fn open_space_sections(sections: &[SpaceLoftSection], joins: Option<&[Vec<bool>]>) -> Result<(Vec<scx_make::loft::OpenSection>, Vec<usize>)> {
    let mut given = Vec::with_capacity(sections.len());
    let mut counts = Vec::with_capacity(sections.len());
    for (k, sec) in sections.iter().enumerate() {
        match sec {
            SpaceLoftSection::Planar { plane, segs } => {
                if !crate::build::frame_ok(plane) {
                    return Err(invalid("a loft section's frame is not finite and orthonormal"));
                }
                space_section_pieces(segs.len())?;
                check_chains(std::slice::from_ref(segs), "loft")?;
                if loft_section_closed(segs) {
                    return Err(KernelError::Failed("not supported yet: a closed section in a loft through 3D sketch curves".into()));
                }
                let mut s = section_of(plane, segs)?;
                if let Some(j) = joins {
                    s = s.with_joins((0..segs.len()).map(|i| i > 0 && j.get(k).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect());
                }
                counts.push(segs.len());
                given.push(scx_make::loft::OpenSection::Flat(s));
            }
            SpaceLoftSection::Space(path) => {
                let (sides, flags) = space_sides(path, joins.is_some())?;
                counts.push(sides.len());
                let mut s = scx_make::loft::SpaceSection::new(sides);
                if joins.is_some() {
                    s.joins = Some(flags);
                }
                given.push(scx_make::loft::OpenSection::Space(s));
            }
        }
    }
    Ok((given, counts))
}

/// The end frames of the sheet [`loft_sheet_shaped`] builds ([`crate::loft_sheet_end_frames`]),
/// at the middle of each end section's first curve, in the order the sections are given.
pub(crate) fn loft_sheet_end_frames(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    shape: &LoftShape,
) -> Result<[crate::LoftEndFrame; 2]> {
    let _ = fit;
    let all_closed = sheet_sections_closed(sections)?;
    if !rails.is_empty() {
        // A loft along rails takes no end angle: scx gives no frames of its skin.
        return Err(unported(Gap::Sweeps, "the end frames of a surface loft along guide rails").into());
    }
    let middle = scx_make::loft::SectionPoint { segment: 0, fraction: 0.5 };
    if !all_closed {
        // The sheet end angles build: through the curves as given.
        let patches = sections.iter().map(|(p, c)| Ok(patch_sides(&chain_curves(p, c)?))).collect::<Result<Vec<_>>>()?;
        let frames = with_cx(|cx| scx_make::loft::loft_sheet_end_frames(&patches, SHEET_DEGREE, [middle; 2], cx))
            .map_err(|e| sheet_loft_error(e, sections.len()))?;
        return Ok(frames.map(crate::LoftEndFrame::of));
    }
    let given = scx_sections(sections, Some(joins).filter(|j| !j.is_empty()), true)?;
    let how = loft_how(shape)?;
    let frames = with_cx(|cx| scx_make::loft::loft_end_frames(&given, &how, [middle; 2], cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
    Ok(frames.map(crate::LoftEndFrame::of))
}

/// The connectors a loft through `sections` (closed or open, in the order given) shows
/// ([`crate::loft_shown`]): every connector given, and each pairing the loft finds by itself
/// (on open sections, other than their starts and ends). `ring`: a surface loft with both ends g0.
pub(crate) fn loft_shown(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    shape: &LoftShape,
    ring: bool,
) -> Result<Vec<LoftShown>> {
    let closed = sheet_sections_closed(sections)?;
    if ring && closed && rails.is_empty() {
        refuse_ring_in_one_plane(sections)?;
    }
    let given = scx_sections(sections, Some(joins).filter(|j| !j.is_empty()), closed)?;
    let (connectors, _) = loft_shape::Pins { connectors: &shape.connectors, guides: &[] }.ops(false);
    if closed {
        let rails = rails.iter().map(|r| loft_shape::rail_curve(r, sections.first().map(|(p, _)| p))).collect::<Result<Vec<_>>>()?;
        let how = loft_shape::loft_by(shape.angle_rule).with_connectors(connectors);
        let list = with_cx(|cx| scx_make::loft::loft_connectors(&given, &how, &rails, cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
        return Ok(loft_shape::shown(list, false));
    }
    let list = with_cx(|cx| scx_make::loft::open_connectors(&given, &connectors, cx)).map_err(|e| sheet_loft_error(e, sections.len()))?;
    let last = sections.first().map_or(0, |(_, c)| c.len().saturating_sub(1));
    let at_end = |c: &scx_make::loft::Connector| {
        c.points.first().is_some_and(|p| (p.segment == 0 && p.fraction <= 1e-9) || (p.segment == last && p.fraction >= 1.0 - 1e-9))
    };
    Ok(loft_shape::shown(list.into_iter().filter(|c| c.given.is_some() || !at_end(c)).collect(), false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{box_solid, cylinder, measure, trim};
    use solidcraft_math::det::DetMath as _;
    use solidcraft_values::Loop2;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    /// Where a seam ends on a rim, both are at no distance: a surface built on a rim takes the rim
    /// (#41013), whichever comes first in the body's edges. Off the rim along the seam, the seam is
    /// nearer and is taken.
    #[test]
    fn a_pick_where_a_seam_meets_a_rim_takes_the_rim() {
        let (o, z) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let turned = |pts: &[[f64; 2]]| crate::build::revolve_about_axis(o, Vec3::new(0.0, 0.0, -1.0), pts).pop().unwrap();
        let cone = turned(&[[0.0, 0.0], [13.685, 0.0], [6.883555, 20.722], [0.0, 20.722]]);
        let post = cylinder(o, z, 5.0, 10.0).unwrap();
        let ball = crate::sphere(o, 10.0).unwrap();
        let slab = cylinder(Vec3::new(0.0, 0.0, -6.0), z, 30.0, 14.0).unwrap();
        let ball = crate::boolean(&ball, &slab, crate::BoolOp::Intersect).unwrap().unwrap();
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU }];
        let tube = extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        for (name, body) in [("cone", cone), ("cylinder", post), ("ball", ball), ("tube", tube)] {
            let brep = body.scx().unwrap();
            let seams: Vec<usize> = (0..body.edge_count()).filter(|&e| runs_down_its_face(brep, body.edge_id(e).unwrap())).collect();
            let [seam] = seams[..] else { panic!("{name}: {seams:?}") };
            let edge = brep.edge(body.edge_id(seam).unwrap()).unwrap();
            for v in [edge.start(), edge.end()] {
                let q = v.point();
                let p = Vec3::new(q.x, q.y, q.z);
                let rim = rim_for_seam(&body, seam, p);
                assert_ne!(rim, seam, "{name} at {p:?}");
                assert_eq!(rim_for_seam(&body, rim, p), rim, "{name} at {p:?}");
                assert_eq!(picked_rim_chain(&body, &[p]).unwrap().0.len(), 1, "{name} at {p:?}");
            }
            let middle = crate::edge_middle(&body, seam).unwrap().unwrap();
            assert_eq!(rim_for_seam(&body, seam, middle), seam, "{name}");
        }
    }

    /// Walls swept from an open line, an open arc and a closed square: areas are length × height,
    /// no caps, and stitching two patches onto the square's walls closes the box.
    #[test]
    fn extrude_sheet_of_open_and_closed_chains() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let s = extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 5.0).unwrap();
        assert!(s.is_surface() && s.face_count() == 1);
        assert!(rel(measure(&s).unwrap().area, 50.0) < 1e-9);
        // A quarter arc of radius 4, swept from -1 to 2: area r θ h.
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 4.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 }];
        let a = measure(&extrude_sheet(&Plane::XY, &[arc], 2.0, -1.0).unwrap()).unwrap().area;
        let want = 4.0 * std::f64::consts::FRAC_PI_2 * 3.0;
        assert!(rel(a, want) < 1e-3, "{a} vs {want}"); // (measured on meshes)
        // A line then a line back up: one chain, two faces.
        let bent = vec![line[0], Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 6.0) }];
        assert_eq!(extrude_sheet(&Plane::XY, &[bent], 0.0, 1.0).unwrap().face_count(), 2);
        // A closed square: four walls, open at both ends; with a patch on each end, a solid box.
        let sq = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let walls = extrude_sheet(&Plane::XY, std::slice::from_ref(&sq.outer.segs), 0.0, 4.0).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4);
        assert!(rel(measure(&walls).unwrap().area, 160.0) < 1e-9);
        let (bottom, top) = (patch_region(&Plane::XY, &sq).unwrap(), patch_region(&Plane::XY.offset(4.0), &sq).unwrap());
        let closed = stitch(&[&walls, &bottom, &top], 1e-6).unwrap();
        assert!(!closed.is_surface());
        assert!(rel(measure(&closed).unwrap().volume, 400.0) < 1e-9);
    }

    /// Tapered sheets against their closed forms. A square of side a leaning out by α over a
    /// height h: four trapezoids between sides a and a + 2 h tan α, each h / cos α tall along the
    /// slope, so 4 (a + h tan α) h / cos α. A circle: a cone's frustum, π (r + r′) h / cos α with
    /// r′ = r + h tan α. A profile with a hole: its hole's wall leans the other way, as on
    /// [`crate::extrude_tapered`]'s solid, whose area less its two caps the walls have. The loop
    /// at the start is the profile as drawn, whichever way the sheet goes from there.
    #[test]
    fn extrude_sheet_tapered_walls_have_their_closed_form_areas() {
        use std::f64::consts::PI;
        let corner = [crate::DraftCorner::default()];
        let sq = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        let (h, alpha) = (10.0, 10f64.to_radians());
        let grow = h * alpha.det_tan();
        let walls = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&sq), &corner, 0.0, h, alpha).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4);
        assert_eq!(walls.open_edge_count().unwrap(), 8, "open at both ends");
        let m = measure(&walls).unwrap();
        let want = 4.0 * (20.0 + grow) * h / alpha.det_cos();
        assert!(rel(m.area, want) < 1e-9, "{} vs {want}", m.area);
        // The top loop is the square grown by h tan α on every side; the bottom the square drawn.
        assert!((m.bbox.min.x + grow).abs() < 1e-9 && (m.bbox.max.x - 20.0 - grow).abs() < 1e-9, "{:?}", m.bbox);
        assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - h).abs() < 1e-9, "{:?}", m.bbox);
        // A patch on each end closes it into the frustum, h/3 (A + A′ + √(A A′)): the walls
        // face out of the profile.
        let top = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(-grow, -grow),
                Vec2::new(20.0 + grow, -grow),
                Vec2::new(20.0 + grow, 20.0 + grow),
                Vec2::new(-grow, 20.0 + grow),
            ]),
            holes: vec![],
        };
        let closed = stitch(&[&walls, &patch_region(&Plane::XY, &sq).unwrap(), &patch_region(&Plane::XY.offset(h), &top).unwrap()], 1e-6).unwrap();
        assert!(!closed.is_surface());
        let side = 20.0 + 2.0 * grow;
        let volume = h / 3.0 * (400.0 + side * side + 20.0 * side);
        assert!(rel(measure(&closed).unwrap().volume, volume) < 1e-9);
        // Downward from 3 above the plane, leaning in: the square as drawn at 3, smaller at -7.
        let down = measure(&extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&sq), &corner, 3.0, 3.0 - h, -alpha).unwrap()).unwrap();
        let want = 4.0 * (20.0 - grow) * h / alpha.det_cos();
        assert!(rel(down.area, want) < 1e-9, "{} vs {want}", down.area);
        assert!((down.bbox.max.z - 3.0).abs() < 1e-9 && (down.bbox.min.z - 3.0 + h).abs() < 1e-9, "{:?}", down.bbox);
        assert!(down.bbox.min.x.abs() < 1e-9 && (down.bbox.max.x - 20.0).abs() < 1e-9, "widest at the start: {:?}", down.bbox);
        // A circle of radius 5 leaning in by 10° over 10: a cone's frustum.
        let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
        let cone = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&disc), &corner, 0.0, h, -alpha).unwrap();
        assert!(cone.is_surface());
        let m = measure(&cone).unwrap();
        let want = PI * (5.0 + 5.0 - grow) * h / alpha.det_cos();
        assert!(rel(m.area, want) < 1e-3, "{} vs {want}", m.area); // (measured on meshes)
        assert!((m.bbox.max.x - 5.0).abs() < 1e-6, "{:?}", m.bbox);
        // The square with a round hole, 5° outward: the walls of the solid, which is the solid's
        // area less its caps (the ring at the bottom, the grown square less the shrunk hole on top).
        let ring = Region2 { outer: sq.outer.clone(), holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 4.0)] };
        let beta = 5f64.to_radians();
        let g = h * beta.det_tan();
        let sheet = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&ring), &corner, 0.0, h, beta).unwrap();
        assert!(sheet.is_surface());
        let want = 4.0 * (20.0 + g) * h / beta.det_cos() + PI * (4.0 + 4.0 - g) * h / beta.det_cos();
        let area = measure(&sheet).unwrap().area;
        assert!(rel(area, want) < 1e-3, "{area} vs {want}");
        let solid = measure(&crate::extrude_tapered(&Plane::XY, &ring, h, 1.0, beta, corner[0]).unwrap()).unwrap().area;
        let caps = (400.0 - PI * 16.0) + ((20.0 + 2.0 * g).det_powi(2) - PI * (4.0 - g).det_powi(2));
        assert!(rel(area, solid - caps) < 1e-3, "{area} vs {}", solid - caps);
        // A circle of radius r leaning in by 60° closes at its centre r / tan 60° up, before the
        // far end: the sheet is the cone to that apex, as the solid's is, π r · r / sin 60°.
        let steep = 60f64.to_radians();
        let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
        let m = measure(&extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&disc), &corner, 0.0, h, -steep).unwrap()).unwrap();
        let want = PI * 5.0 * 5.0 / steep.det_sin();
        assert!(rel(m.area, want) < 1e-3, "{} vs {want}", m.area);
        assert!((m.bbox.max.z - 5.0 / steep.det_tan()).abs() < 1e-6 && m.bbox.min.z.abs() < 1e-6, "{:?}", m.bbox);
    }

    /// What a tapered sheet refuses: a loop that does not close, a taper of a right angle or
    /// more, no distance, and numbers that are not finite.
    #[test]
    fn extrude_sheet_tapered_refuses_bad_input() {
        let corner = [crate::DraftCorner::default()];
        let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
        let one = std::slice::from_ref(&disc);
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, 10.0, 0.1).is_ok());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, 10.0, std::f64::consts::FRAC_PI_2).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, 10.0, f64::NAN).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 2.0, 2.0, 0.1).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, f64::INFINITY, 0.1).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, &[], &[], 0.0, 10.0, 0.1).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &[], 0.0, 10.0, 0.1).is_err(), "no corner rule for the profile");
        let open = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
                ],
            },
            holes: vec![],
        };
        let e = extrude_sheet_tapered(&Plane::XY, &[open], &corner, 0.0, 10.0, 0.1).unwrap_err();
        assert!(e.to_string().contains("closed"), "{e}");
    }

    /// A hole the taper drives through the outer wall still builds a sheet of the walls that
    /// remain (#33460). A 20 mm square with a hole of radius 4 at its middle, asked for 10 tall
    /// and drafted 30° inward: each wall moves d = z / √3. The hole meets a side at d = 3 and
    /// covers the corners at d = 24 − 14√2, and the solid ends there. Up to that distance the
    /// section is the inset square less the part of the disk still inside it, and the sheet is
    /// that solid's walls.
    #[test]
    fn a_tapered_sheet_builds_when_a_hole_breaks_the_side() {
        use std::f64::consts::PI;
        let corner = [crate::DraftCorner::default()];
        let ring = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 4.0)],
        };
        let angle = 30f64.to_radians();
        let sheet = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&ring), &corner, 0.0, 10.0, -angle).unwrap();
        assert!(sheet.is_surface());
        let solid = crate::extrude_tapered(&Plane::XY, &ring, 10.0, 1.0, -angle, corner[0]).unwrap();
        assert!(solid.validity().is_empty(), "{:?}", solid.validity());
        let d_end = 24.0 - 14.0 * 2.0_f64.sqrt();
        let z_end = d_end / angle.det_tan();
        let (sheet_m, solid_m) = (measure(&sheet).unwrap(), measure(&solid).unwrap());
        assert!((solid_m.bbox.max.z - z_end).abs() < 1e-9 && solid_m.bbox.min.z.abs() < 1e-9, "{:?}", solid_m.bbox);
        assert!(
            (sheet_m.bbox.max.z - z_end).abs() < 1e-9 && sheet_m.bbox.min.x.abs() < 1e-9 && (sheet_m.bbox.max.x - 20.0).abs() < 1e-9,
            "{:?}",
            sheet_m.bbox
        );
        // Area of the section and the length of its outline, against the distance d the walls move.
        let section = |d: f64| {
            let (half, radius) = (10.0 - d, 4.0 + d);
            if radius <= half {
                return (4.0 * half * half - PI * radius * radius, 8.0 * half + 2.0 * PI * radius);
            }
            let past = (radius * radius - half * half).max(0.0).sqrt();
            let cap = (half / radius).clamp(-1.0, 1.0).det_acos();
            let area = 4.0 * half * half - PI * radius * radius + 4.0 * radius * radius * cap - 4.0 * half * past;
            // What is left of the four sides, plus the circle's arc that is still inside the square.
            let outline = 8.0 * half - 8.0 * past + 2.0 * PI * radius - 8.0 * radius * cap;
            (area, outline)
        };
        // Exact while the disk is inside the square (d from 0 to 3). From the first touch to the
        // corners, Gauss–Legendre, 8 nodes, on 32 pieces.
        let (area_inside, outline_inside) = (876.0 - 93.0 * PI, 204.0 + 33.0 * PI);
        let (nodes, weights) = (
            [0.183_434_642_495_649_8, 0.525_532_409_916_329, 0.796_666_477_413_626_7, 0.960_289_856_497_536_3],
            [0.362_683_783_378_362, 0.313_706_645_877_887_3, 0.222_381_034_453_374_5, 0.101_228_536_290_376_3],
        );
        let pieces = 32.0;
        let (area_rest, outline_rest) = (0..32).fold((0.0, 0.0), |(area, outline), k| {
            let (d0, dd) = (3.0 + k as f64 * (d_end - 3.0) / pieces, (d_end - 3.0) / pieces);
            let mid = d0 + 0.5 * dd;
            let both = nodes.iter().zip(weights).fold((0.0, 0.0), |(area, outline), (x, w)| {
                let (a0, p0) = section(mid - 0.5 * dd * x);
                let (a1, p1) = section(mid + 0.5 * dd * x);
                (area + w * (a0 + a1), outline + w * (p0 + p1))
            });
            (area + both.0 * 0.5 * dd, outline + both.1 * 0.5 * dd)
        });
        // dz = √3 dd and the walls lean at 30°, so a wall's area is twice the integral of its outline.
        let want_volume = (area_inside + area_rest) / angle.det_tan();
        let want_area = 2.0 * (outline_inside + outline_rest);
        assert!(rel(solid_m.volume, want_volume) < 1e-8, "{} vs {want_volume}", solid_m.volume);
        assert!(rel(sheet_m.area, want_area) < 1e-5, "{} vs {want_area}", sheet_m.area);
        let bottom = 400.0 - 16.0 * PI;
        assert!(rel(sheet_m.area, solid_m.area - bottom) < 1e-6, "{} vs {}", sheet_m.area, solid_m.area - bottom);
    }

    /// Sheets revolved about the sketch's y axis, against their analytic areas: a cylinder (and a
    /// quarter of one, started a quarter turn round), cones with the apex at either end, a sphere
    /// from a half circle, and a square's ring (Pappus: 2π × centroid distance × length).
    #[test]
    fn revolve_sheet_areas() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let sheet = |chain: Vec<Seg2>, start: f64, sweep: f64| {
            revolve_sheet(&Plane::XY, &[chain], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), start, sweep).unwrap()
        };
        let rev = |chain: Vec<Seg2>, start: f64, sweep: f64| measure(&sheet(chain, start, sweep)).unwrap().area;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let close = |a: f64, want: f64| assert!(rel(a, want) < 2e-3, "{a} vs {want}"); // (measured on meshes)
        close(rev(vec![line((3.0, 0.0), (3.0, 4.0))], 0.0, 2.0 * PI), 2.0 * PI * 3.0 * 4.0);
        close(rev(vec![line((3.0, 0.0), (3.0, 4.0))], FRAC_PI_2, FRAC_PI_2), FRAC_PI_2 * 3.0 * 4.0);
        close(rev(vec![line((0.0, 0.0), (3.0, 4.0))], 0.0, 2.0 * PI), PI * 3.0 * 5.0);
        close(rev(vec![line((3.0, 4.0), (0.0, 0.0))], 0.0, 2.0 * PI), PI * 3.0 * 5.0);
        assert!(sheet(vec![line((3.0, 0.0), (3.0, 4.0))], 0.0, 1.0).is_surface());
        // Closing shells are solids, outward: a sphere from a half circle, a square's ring.
        let half = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 2.0, start: -FRAC_PI_2, sweep: PI };
        let ball = measure(&sheet(vec![half], 0.0, 2.0 * PI)).unwrap();
        close(ball.area, 4.0 * PI * 4.0);
        close(ball.volume, 4.0 / 3.0 * PI * 8.0);
        assert!(sheet(vec![half], 0.0, PI).is_surface());
        let sq = Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(2.0, 1.0)]);
        let ring = measure(&sheet(sq.segs.clone(), 0.0, 2.0 * PI)).unwrap();
        close(ring.area, 2.0 * PI * (2.0 + 3.0 + 2.5 + 2.5));
        close(ring.volume, 2.0 * PI * 2.5);
    }

    #[test]
    fn revolve_sheet_refuses_bad_input() {
        let rev = |chain: Vec<Seg2>, sweep: f64| revolve_sheet(&Plane::XY, &[chain], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, sweep);
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        assert!(rev(vec![line((-1.0, 0.0), (1.0, 1.0))], 1.0).is_err(), "crosses the axis");
        assert!(rev(vec![line((0.0, 0.0), (0.0, 1.0))], 1.0).is_err(), "on the axis");
        assert!(rev(vec![line((1.0, 0.0), (1.0, 1.0))], 0.0).is_err(), "zero angle");
        assert!(rev(vec![line((1.0, 0.0), (1.0, 1.0))], 7.0).is_err(), "more than a turn");
        assert!(rev(vec![line((1.0, 0.0), (1.0, 1.0))], f64::NAN).is_err());
        let touching = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)]);
        assert!(rev(touching.segs, 1.0).is_err(), "a closed curve touching the axis");
        assert!(revolve_sheet(&Plane::XY, &[], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, 1.0).is_err());
        assert!(revolve_sheet(&Plane::XY, &[vec![line((1.0, 0.0), (1.0, 1.0))]], Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.0), 0.0, 1.0).is_err());
    }

    /// A line along x swept up z: straight (length × height), then on round a quarter turn
    /// (a quarter cylinder of radius 5 about an axis along x: 10 × 5π/2, the arc taking up the
    /// line's far edge), and along a path with a corner (mitred ruled walls, 10 × both legs); a
    /// closed square's four walls; a 3D point path.
    #[test]
    fn sweep_sheet_areas() {
        use crate::PathSeg;
        use std::f64::consts::FRAC_PI_2;
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let up = PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 5.0) };
        let area = |b: &Body| measure(b).unwrap().area;
        let straight = sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[up]).unwrap();
        assert!(straight.is_surface() && rel(area(&straight), 50.0) < 1e-9);
        let bend = PathSeg::Arc { a: Vec3::new(0.0, 0.0, 5.0), center: Vec3::new(0.0, 5.0, 5.0), axis: -Vec3::X, angle: FRAC_PI_2 };
        let smooth = sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[up, bend]).unwrap();
        assert!(smooth.is_surface());
        let want = 50.0 + 10.0 * 5.0 * FRAC_PI_2;
        assert!(rel(area(&smooth), want) < 2e-3, "{} vs {want}", area(&smooth)); // (measured on meshes)
        let over = PathSeg::Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(0.0, 5.0, 5.0) };
        let cornered = sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[up, over]).unwrap();
        assert!(cornered.is_surface() && rel(area(&cornered), 100.0) < 1e-9, "{}", area(&cornered));
        let sq = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)]);
        let walls = sweep_sheet(&Plane::XY, std::slice::from_ref(&sq.segs), &[up]).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4 && rel(area(&walls), 80.0) < 1e-9);
        let pts: Vec<Vec3> = (0..=10).map(|i| Vec3::new(0.0, 0.0, i as f64)).collect();
        assert!(rel(area(&sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &pts).unwrap()), 100.0) < 1e-6);
        // A point path through a quarter circle of radius 30 in the YZ plane: the path is its
        // lines (no wall is fitted through the points), a wall along each of the 40, together
        // 10 × the polyline's length, within 10⁻⁴ of the cylinder's 10 × 15π.
        let arc: Vec<Vec3> = (0..=40)
            .map(|i| {
                let t = i as f64 / 40.0 * FRAC_PI_2;
                Vec3::new(0.0, 30.0 * (1.0 - t.det_cos()), 30.0 * t.det_sin())
            })
            .collect();
        let curved = sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &arc).unwrap();
        assert_eq!(curved.face_count(), 40, "a wall along each line");
        let want = 10.0 * 30.0 * FRAC_PI_2;
        assert!(rel(area(&curved), want) < 2e-3, "{} vs {want}", area(&curved)); // (measured on meshes)
        // A bent chain along the same path: two walls along each line, sharing every seam: the
        // profile's two segments at each of the 41 points and its three vertices along each of
        // the 40 lines.
        let bent = vec![line[0], Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 5.0) }];
        let two = sweep_sheet_points(&Plane::XY, &[bent], &arc).unwrap();
        assert_eq!(two.face_count(), 2 * 40);
        assert_eq!(two.edge_count(), 2 * 41 + 3 * 40, "the walls share their seams");
    }

    /// A line swept along a closed 3D sketch spline (eight fit points round a circle of radius 20)
    /// follows the spline exactly: one wall, closed round the path, not a wall along each line of
    /// the spline's samples (#17828). In a plane, the line square to it, the wall is a band of the
    /// line's length times the spline's: its length from its exact spans, not its samples.
    #[test]
    fn sweep_sheet_along_a_closed_spline_is_one_closed_wall() {
        use crate::{PathPiece, PointPath, SpaceBezier, SweepControl};
        let ring = |z: &dyn Fn(usize) -> f64| -> Vec<Vec3> {
            (0..=8)
                .map(|i| {
                    let t = std::f64::consts::TAU * (i % 8) as f64 / 8.0;
                    Vec3::new(20.0 * t.det_cos(), 20.0 * t.det_sin(), z(i % 8))
                })
                .collect()
        };
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 5.0) }];
        let flat = ring(&|_| 0.0);
        let path = PointPath { pieces: vec![PathPiece::Spline { fit: flat.clone(), reversed: false }] };
        // The profile stands on the path's start, square to it: x out from the centre, y up.
        let plane = Plane { origin: Vec3::new(20.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let band = sweep_sheet_point_path_with(&plane, std::slice::from_ref(&line), &path, &SweepControl::default()).unwrap();
        let length: f64 =
            solidcraft_geom::catmull_rom::beziers(&flat).unwrap().into_iter().map(|p| SpaceBezier::cubic(p).unwrap().length().unwrap()).sum();
        // One wall, its two ends one seam: the seam and the line's two ends round the path.
        assert!(band.is_surface() && band.face_count() == 1 && band.edge_count() == 3, "{} faces, {} edges", band.face_count(), band.edge_count());
        let area = measure(&band).unwrap().area;
        assert!(rel(area, 5.0 * length) < 1e-6, "{area} vs {}", 5.0 * length);
    }

    /// The reported path of #17828: fit points round a circle of radius 20 up and down by 5 in
    /// turn, a line out from it in the plane of the path's start (a plane holding the path's
    /// direction there). Its frame closes round the path, so the wall does too.
    #[test]
    fn sweep_sheet_along_a_wavy_closed_spline_closes_its_wall() {
        use crate::{PathPiece, PointPath, SweepControl};
        let ring = |z: &dyn Fn(usize) -> f64| -> Vec<Vec3> {
            (0..=8)
                .map(|i| {
                    let t = std::f64::consts::TAU * (i % 8) as f64 / 8.0;
                    Vec3::new(20.0 * t.det_cos(), 20.0 * t.det_sin(), z(i % 8))
                })
                .collect()
        };
        // As the reported path: the fit points up and down by 5 in turn, a line out from it in
        // the plane of the path's start. Its frame closes round the path, so the wall does too.
        let wavy = ring(&|i| if i % 2 == 0 { 9.0 } else { 4.0 });
        let path = PointPath { pieces: vec![PathPiece::Spline { fit: wavy, reversed: false }] };
        let flat_at = Plane { origin: Vec3::new(0.0, 0.0, 9.0), x: Vec3::X, y: Vec3::Y };
        let radial = vec![Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(28.0, 0.0) }];
        let wall = sweep_sheet_point_path_with(&flat_at, &[radial], &path, &SweepControl::default()).unwrap();
        assert!(wall.is_surface() && wall.face_count() == 1 && wall.edge_count() == 3, "{} faces, {} edges", wall.face_count(), wall.edge_count());
    }

    #[test]
    fn sweep_sheet_refuses_bad_input() {
        use crate::PathSeg;
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let up = PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 5.0) };
        assert!(sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[]).is_err());
        assert!(sweep_sheet(&Plane::XY, &[], &[up]).is_err());
        assert!(sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[PathSeg::Line { a: Vec3::ZERO, b: Vec3::ZERO }]).is_err());
        let no_axis = PathSeg::Arc { a: Vec3::ZERO, center: Vec3::new(0.0, 5.0, 0.0), axis: Vec3::ZERO, angle: 1.0 };
        assert!(sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[no_axis]).is_err());
        assert!(sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &[Vec3::ZERO]).is_err());
        assert!(sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &[Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0)]).is_err());
        let nan = crate::PointPath::polyline(vec![Vec3::ZERO, Vec3::new(0.0, 0.0, f64::NAN), Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 10.0)]);
        assert!(sweep_sheet_point_path_with(&Plane::XY, std::slice::from_ref(&line), &nan, &crate::SweepControl::default()).is_err());
    }

    /// Sheets lofted between open lines and closed loops: a ruled strip (even when the second
    /// line runs the other way, or is in two pieces: one flat face, the first line split in half
    /// to match and both halves in one skin), a smooth strip through three, the walls between two
    /// squares, and a cylinder through three circles.
    #[test]
    fn loft_sheet_areas() {
        use std::f64::consts::PI;
        let at = |z: f64| Plane::XY.offset(z);
        let line = |a: f64, b: f64| Seg2::Line { a: Vec2::new(a, 0.0), b: Vec2::new(b, 0.0) };
        let area = |b: &Body| measure(b).unwrap().area;
        let strip = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(0.0, 10.0)])]).unwrap();
        assert!(strip.is_surface() && rel(area(&strip), 50.0) < 1e-6, "{}", area(&strip));
        let turned = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(10.0, 0.0)])]).unwrap();
        assert!(rel(area(&turned), 50.0) < 1e-6, "not twisted: {}", area(&turned));
        let pieces = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(0.0, 5.0), line(5.0, 10.0)])]).unwrap();
        assert!(rel(area(&pieces), 50.0) < 1e-6 && pieces.face_count() == 1, "{}", area(&pieces));
        let three = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(0.0, 10.0)]), (at(10.0), vec![line(0.0, 10.0)])]).unwrap();
        assert!(rel(area(&three), 100.0) < 1e-3, "{}", area(&three)); // (measured on meshes)
        let sq = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
        let walls = loft_sheet(&[(at(0.0), sq.segs.clone()), (at(4.0), sq.segs.clone())]).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4 && rel(area(&walls), 160.0) < 1e-6, "{}", area(&walls));
        let circle = Loop2::circle(Vec2::ZERO, 2.0).segs;
        let tube = loft_sheet(&[(at(0.0), circle.clone()), (at(5.0), circle.clone()), (at(10.0), circle)]).unwrap();
        assert!(tube.is_surface());
        let want = 2.0 * PI * 2.0 * 10.0;
        assert!(rel(area(&tube), want) < 2e-3, "{} vs {want}", area(&tube)); // (measured on meshes)
    }

    #[test]
    fn loft_sheet_refuses_bad_input() {
        let at = |z: f64| Plane::XY.offset(z);
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let sq = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0)]).segs;
        assert!(loft_sheet(&[(at(0.0), line.clone())]).is_err(), "one section");
        assert!(loft_sheet(&[(at(0.0), line.clone()), (at(1.0), sq)]).is_err(), "open and closed");
        assert!(loft_sheet(&[(at(0.0), line.clone()), (at(1.0), vec![])]).is_err(), "an empty section");
        let gap = vec![line[0], Seg2::Line { a: Vec2::new(11.0, 0.0), b: Vec2::new(12.0, 0.0) }];
        assert!(loft_sheet(&[(at(0.0), line.clone()), (at(1.0), gap)]).is_err(), "a section with a gap");
        let nan = vec![Seg2::Line { a: Vec2::new(f64::NAN, 0.0), b: Vec2::new(1.0, 0.0) }];
        assert!(loft_sheet(&[(at(0.0), line), (at(1.0), nan)]).is_err());
    }

    #[test]
    fn extrude_sheet_refuses_bad_input() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        assert!(extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 0.0).is_err());
        assert!(extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, f64::NAN).is_err());
        assert!(extrude_sheet(&Plane::XY, &[], 0.0, 1.0).is_err());
        assert!(extrude_sheet(&Plane::XY, &[vec![]], 0.0, 1.0).is_err());
        let gap = vec![line[0], Seg2::Line { a: Vec2::new(11.0, 0.0), b: Vec2::new(12.0, 0.0) }];
        assert!(extrude_sheet(&Plane::XY, &[gap], 0.0, 1.0).is_err());
        let nan = vec![Seg2::Line { a: Vec2::new(0.0, f64::NAN), b: Vec2::new(1.0, 0.0) }];
        assert!(extrude_sheet(&Plane::XY, &[nan], 0.0, 1.0).is_err());
    }

    /// A box taken apart into its six faces (each a 10 × 10 surface) and stitched back into
    /// the same solid; two picked faces come off on their own, the other four stay together;
    /// a one-face body has nothing to take apart.
    #[test]
    fn unstitch_a_box_and_stitch_it_back() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (pieces, rest) = unstitch(&b, &[]).unwrap();
        assert!(rest.is_none() && pieces.len() == 6);
        for p in &pieces {
            assert!(p.is_surface() && p.face_count() == 1 && rel(measure(p).unwrap().area, 100.0) < 1e-9);
        }
        let back = stitch(&pieces.iter().collect::<Vec<_>>(), 1e-6).unwrap();
        assert!(!back.is_surface() && rel(measure(&back).unwrap().volume, 1000.0) < 1e-9);
        let (two, rest) = unstitch(&b, &[Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 5.0, 0.0)]).unwrap();
        let rest = rest.unwrap();
        assert!(two.len() == 2 && rest.is_surface() && rest.face_count() == 4);
        assert!(unstitch(&two[0], &[]).is_err());
    }

    /// The four walls of a 20 mm square tube (#34051): one sheet of 4 faces, 12 edges (4 between
    /// the walls, 8 round the rims, all 8 open) and 8 vertices.
    fn square_tube() -> Body {
        let corners = [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)];
        let segs: Vec<Seg2> = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
        extrude_sheet(&Plane::XY, &[segs], 0.0, 20.0).unwrap()
    }

    /// Faces, edges, vertices and open edges of a body.
    fn counts(b: &Body) -> (usize, usize, usize, usize) {
        (b.face_count(), b.edge_count(), b.vertex_count(), b.open_edge_count().unwrap())
    }

    /// The tube opened along its edge at (0, 0) (#34051): that edge becomes one open edge on each
    /// of its two walls (12 + 1 = 13 edges, 8 + 2 = 10 open), both from (0, 0, 0) to (0, 0, 20),
    /// so 20 long; each of its ends, where only the cut joined the two walls, becomes two vertices
    /// (8 + 2 = 10). The walls stay one body, 4 × 20 × 20 = 1600 mm², each face the tube's own.
    /// Opened along the opposite edge at (20, 20) too, it falls into two Ls of two walls, each
    /// 2 × 400 = 800 mm² with 1 shared edge, 2 cut edges and 4 rim edges (7, 6 of them open) and
    /// 6 vertices; the L holding the tube's first face keeps the tube's place.
    #[test]
    fn a_tube_opened_along_an_edge_stays_one_body() {
        let tube = square_tube();
        assert_eq!(counts(&tube), (4, 12, 8, 8));
        let (pieces, rest) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        let open = rest.unwrap();
        assert!(pieces.is_empty());
        assert_eq!(counts(&open), (4, 13, 10, 10));
        assert!(open.is_surface() && rel(measure(&open).unwrap().area, 1600.0) < 1e-9);
        // The edges along the axis, each with its length.
        let on_axis = |b: &Body| -> Vec<(usize, f64)> {
            let ends = b.edge_ends(1e-3).unwrap();
            let on = |p: Vec3| p.x.abs() < 1e-9 && p.y.abs() < 1e-9;
            ends.iter().enumerate().filter(|(_, [a, b])| on(*a) && on(*b)).map(|(e, [a, b])| (e, a.dist(*b))).collect()
        };
        let cut = on_axis(&open);
        assert_eq!(cut.len(), 2);
        assert!(cut.iter().all(|(e, l)| (l - 20.0).abs() < 1e-9 && use_faces(&open, *e).len() == 1), "{cut:?}");
        // Both cut edges come from the one edge of the tube at (0, 0), the others from their own.
        let kept = open.history().unwrap();
        assert!(kept.faces.iter().all(|f| f.change == Change::Kept));
        let axis = on_axis(&tube)[0].0;
        for (e, _) in cut {
            assert_eq!(kept.edges[e].origins, [crate::history::EdgeOrigin::Edge { operand: 0, edge: axis }]);
        }

        let (pieces, rest) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(20.0, 20.0, 10.0)]).unwrap();
        let rest = rest.unwrap();
        assert_eq!(pieces.len(), 1);
        for l in [&rest, &pieces[0]] {
            assert_eq!(counts(l), (2, 7, 6, 6));
            assert!(rel(measure(l).unwrap().area, 800.0) < 1e-9);
        }
    }

    /// An edge picked that bounds one face only is open already: refused, naming the point. The
    /// same edge picked twice opens once. A pick near no edge is refused.
    #[test]
    fn an_open_edge_is_not_opened_again() {
        let tube = square_tube();
        let rim = unstitch_edges(&tube, &[Vec3::new(10.0, 0.0, 0.0)]).unwrap_err();
        assert!(rim.to_string().contains("the edge at (10.000, 0.000, 0.000) bounds one face only"), "{rim}");
        let (_, once) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 15.0)]).unwrap();
        assert_eq!(counts(&once.unwrap()), (4, 13, 10, 10));
        let (_, open) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        assert!(unstitch_edges(&open.unwrap(), &[Vec3::new(0.0, 0.0, 10.0)]).is_err());
        assert!(unstitch_edges(&tube, &[Vec3::new(500.0, 500.0, 500.0)]).is_err());
        assert!(unstitch_edges(&tube, &[]).is_err());
    }

    /// A 20 mm box opened along one edge: a surface body of its 6 faces, 6 × 400 = 2400 mm², the
    /// cut edge open on each of its two faces (12 + 1 = 13 edges, 2 open). Its ends keep their
    /// vertices (8): the third face at each corner still joins the two walls round it.
    #[test]
    fn a_box_opened_along_an_edge_is_one_surface_body() {
        let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let (pieces, rest) = unstitch_edges(&b, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        let open = rest.unwrap();
        assert!(pieces.is_empty() && open.is_surface());
        assert_eq!(counts(&open), (6, 13, 8, 2));
        assert!(rel(measure(&open).unwrap().area, 2400.0) < 1e-9);
    }

    /// An L of two walls (#34051), 50 and 80 long and 40 high, opened along the edge they share:
    /// two bodies of one wall each, 50 × 40 = 2000 and 80 × 40 = 3200 mm², as Unstitch taking
    /// either face out leaves them.
    #[test]
    fn an_l_opened_along_its_corner_is_two_bodies_as_unstitched_faces() {
        let l = vec![Seg2::Line { a: Vec2::new(0.0, 50.0), b: Vec2::new(0.0, 0.0) }, Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(80.0, 0.0) }];
        let l = extrude_sheet(&Plane::XY, &[l], 0.0, 40.0).unwrap();
        let areas = |bodies: Vec<Body>| {
            let mut a: Vec<f64> = bodies.iter().map(|b| measure(b).unwrap().area).collect();
            a.sort_by(f64::total_cmp);
            a
        };
        let (pieces, rest) = unstitch_edges(&l, &[Vec3::new(0.0, 0.0, 20.0)]).unwrap();
        let opened = areas(pieces.into_iter().chain(rest).collect());
        let (pieces, rest) = unstitch(&l, &[Vec3::new(40.0, 0.0, 20.0)]).unwrap();
        let taken = areas(pieces.into_iter().chain(rest).collect());
        assert_eq!((opened.len(), taken.len()), (2, 2));
        for (k, want) in [2000.0, 3200.0].into_iter().enumerate() {
            assert!(rel(opened[k], want) < 1e-9 && rel(taken[k], want) < 1e-9, "{opened:?} {taken:?}");
        }
    }

    /// A whole turn of a 10 mm circle extruded 20 (#34051): one face whose seam at (10, 0) it uses
    /// twice, its two rims closed edges each from one vertex on the seam (3 edges, 2 vertices, the
    /// 2 rims open). Opened along the seam: the seam an edge for each use (4 edges, 2 more open),
    /// and each rim's ends, joined only through the seam, apart (2 + 2 = 4 vertices). The area
    /// stays 2π × 10 × 20.
    #[test]
    #[ignore = "scx PF9936: opening a face along its own seam is refused by name"]
    fn a_whole_turn_opened_along_its_seam_stays_one_sheet() {
        let circle = vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: std::f64::consts::TAU }];
        let tube = extrude_sheet(&Plane::XY, &[circle], 0.0, 20.0).unwrap();
        assert_eq!(counts(&tube), (1, 3, 2, 2));
        assert!((0..tube.edge_count()).any(|e| use_faces(&tube, e) == [0, 0]));
        let (pieces, rest) = unstitch_edges(&tube, &[Vec3::new(10.0, 0.0, 10.0)]).unwrap();
        let slit = rest.unwrap();
        assert!(pieces.is_empty());
        assert_eq!(counts(&slit), (1, 4, 4, 4));
        assert!(rel(measure(&slit).unwrap().area, std::f64::consts::TAU * 200.0) < 1e-6);
    }

    /// A solid cylinder of radius 10 and height 20 (3 faces; 3 edges: two rims and the side's
    /// seam; 2 vertices) opened along its bottom rim (#34051), a closed edge and the bottom cap's
    /// only edge: the cap comes off as a surface body of its own, a disc of area π·10² with its
    /// rim (1 face, 1 edge, 1 vertex, 1 open), and the side and top stay one surface body, area
    /// 2π·10·20 + π·10², with a rim of their own (2 faces; the copy of the rim, the top rim and the
    /// seam; 2 vertices; 1 open edge).
    #[test]
    fn a_cylinder_opened_along_a_rim_lets_its_cap_go() {
        use std::f64::consts::PI;
        let c = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
        assert_eq!(counts(&c), (3, 3, 2, 0));
        let (pieces, rest) = unstitch_edges(&c, &[Vec3::new(0.0, 10.0, 0.0)]).unwrap();
        let mut bodies: Vec<Body> = pieces.into_iter().chain(rest).collect();
        bodies.sort_by_key(Body::face_count);
        let [cap, wall] = bodies.as_slice() else { panic!("two bodies: {}", bodies.len()) };
        assert!(cap.is_surface() && wall.is_surface());
        assert_eq!((counts(cap), counts(wall)), ((1, 1, 1, 1), (2, 3, 2, 1)));
        assert!(rel(measure(cap).unwrap().area, PI * 100.0) < 1e-6);
        assert!(rel(measure(wall).unwrap().area, PI * 400.0 + PI * 100.0) < 1e-6);
    }

    /// Three walls 10 wide and 5 high on one edge along (0, 0, z) (#34051): each wall extruded on
    /// its own, then sewn.
    fn three_walls() -> Body {
        let arm = |x: f64, y: f64| extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(x, y) }]], 0.0, 5.0).unwrap();
        let walls = [arm(10.0, 0.0), arm(-10.0, 0.0), arm(0.0, 10.0)];
        stitch(&walls.iter().collect::<Vec<_>>(), 0.0).unwrap()
    }

    /// The three walls opened along the edge they share (#34051): the edge is one for each of its
    /// three uses, and its ends one vertex for each wall: three bodies of one wall (4 edges, 4
    /// vertices, all 4 edges open), 10 × 5 = 50 mm² each.
    #[test]
    fn an_edge_of_three_faces_opens_into_three() {
        let t = three_walls();
        assert!((0..t.edge_count()).any(|e| use_faces(&t, e).len() == 3), "the three walls share their edge");
        assert_eq!(counts(&t), (3, 10, 8, 9));
        let (pieces, rest) = unstitch_edges(&t, &[Vec3::new(0.0, 0.0, 2.5)]).unwrap();
        assert_eq!(pieces.len(), 2);
        for wall in pieces.iter().chain(rest.as_ref()) {
            assert_eq!(counts(wall), (1, 4, 4, 4));
            assert!(rel(measure(wall).unwrap().area, 50.0) < 1e-9);
        }
    }

    /// A cylinder's side is one face that uses its seam twice: scx can't open a face along its own
    /// seam, which is refused by name.
    #[test]
    fn a_seam_of_one_face_is_not_opened() {
        let can = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let e = unstitch_edges(&can, &[Vec3::new(10.0, 0.0, 10.0)]).unwrap_err().to_string();
        assert!(e.contains("along its own seam"), "{e}");
    }

    /// The faces of a 10 mm box at `points`, each alone, sewn into one surface body.
    fn sewn_box_faces(b: &Body, points: &[Vec3]) -> Body {
        let faces: Vec<Body> = points.iter().map(|p| face_sheet(b, nearest_face(b, *p).unwrap()).unwrap()).collect();
        stitch(&faces.iter().collect::<Vec<_>>(), 0.0).unwrap()
    }

    /// The top, the front and the right face of a box, and a square apart from them, sewn with a
    /// rank each (#39192): the faces come in the order of the ranks. The history says which body each face and edge came from, and
    /// each edge's faces, as the renumbered body has them.
    #[test]
    fn stitch_ranked_numbers_the_faces_by_their_bodies_ranks() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut bodies: Vec<Body> = [Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0)]
            .map(|at| sewn_box_faces(&b, &[at]).without_history())
            .into();
        let far = box_solid(Vec3::new(50.0, 0.0, 0.0), Vec3::new(60.0, 10.0, 10.0)).unwrap();
        bodies.push(sewn_box_faces(&far, &[Vec3::new(55.0, 5.0, 10.0)]).without_history());
        let refs: Vec<&Body> = bodies.iter().collect();
        // Test change (port): main keeps the three faces that meet together (their shell); scx
        // numbers every face by its body's rank, so the square between two of them comes between.
        for (rank, want) in [([0, 1, 2, 3], [0, 1, 2, 3]), ([3, 2, 1, 0], [3, 2, 1, 0]), ([2, 0, 3, 1], [1, 3, 0, 2]), ([1, 3, 2, 0], [3, 0, 2, 1])] {
            let sewn = stitch_ranked(&refs, 0.0, &rank).unwrap();
            crate::history::BodyHistory::check(sewn.history().unwrap(), &sewn, &refs).unwrap();
            for (f, k) in want.into_iter().enumerate() {
                assert_eq!(sewn.history().unwrap().faces[f].origins, [FaceOrigin::Face { operand: k, face: 0 }], "{rank:?}: face {f}");
                let (_, at) = sewn.face_centroid(f).unwrap().unwrap();
                let (_, was) = bodies[k].face_centroid(0).unwrap().unwrap();
                assert!(at.dist(was) < 1e-9, "{rank:?}: face {f} at {at:?}, body {k} at {was:?}");
            }
            assert_eq!((sewn.face_count(), sewn.edge_count()), (4, 9 + 4), "three seams, six edges round them, the square's four");
        }
    }

    /// A box's six faces (20 mm) stitched to stay a surface: one closed shell round an empty
    /// region, 6 · 400 = 2400 in area, volume 0, its history the stitch's. The surface z = 8 trims
    /// it: the bottom and four walls 8 high, 400 + 4 · 20 · 8 = 1040, and it trims that surface to
    /// the 400 inside. Thickened half a millimetre each way it is the hollow box
    /// 21³ - 19³ = 2402. Stitched again it is the solid, 8000.
    #[test]
    fn a_stitch_that_stays_a_surface_is_trimmed_thickened_and_made_a_solid() {
        use crate::history::BodyHistory as _;
        let cube = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let sides = [(10.0, 10.0, 0.0), (10.0, 10.0, 20.0), (0.0, 10.0, 10.0), (20.0, 10.0, 10.0), (10.0, 0.0, 10.0), (10.0, 20.0, 10.0)];
        let sides: Vec<Body> = sides.iter().map(|&(x, y, z)| copy_faces(&cube, &[Vec3::new(x, y, z)]).unwrap()).collect();
        let refs: Vec<&Body> = sides.iter().collect();
        for requested in [false, true] {
            let shell = stitch_as_surface(&refs, 0.0, requested, false).unwrap();
            assert!(shell.is_surface() && shell.material_region_count() == 0);
            assert_eq!((shell.face_count(), shell.shell_count(), shell.open_edge_count().unwrap()), (6, 1, 0));
            assert!(shell.validity().is_empty(), "{:?}", shell.validity());
            let m = measure(&shell).unwrap();
            assert!(rel(m.area, 2400.0) < 1e-9 && m.volume.abs() < 1e-9, "{} {}", m.area, m.volume);
            let h = shell.history().unwrap();
            h.check(&shell, &refs).unwrap();
            assert_eq!(h.operands, 6);

            let at = Plane::XY.offset(8.0);
            let square = Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(25.0, -5.0), Vec2::new(25.0, 25.0), Vec2::new(-5.0, 25.0)]);
            let knife = patch_region(&at, &Region2 { outer: square, holes: vec![] }).unwrap();
            let (low, inside) = (Vec3::new(10.0, 10.0, 0.0), Vec3::new(10.0, 10.0, 8.0));
            let cut = crate::trim_sheet_keep(&shell, &knife, crate::TrimKeep::Side(low)).unwrap();
            let (a, b) = crate::mutual_trim(&shell, &knife, crate::TrimKeep::Side(low), crate::TrimKeep::Side(inside), false).unwrap();
            for part in [&cut, &a] {
                assert!(rel(measure(part).unwrap().area, 1040.0) < 1e-9 && part.face_count() == 5 && part.open_edge_count().unwrap() == 4);
            }
            assert!(rel(measure(&b).unwrap().area, 400.0) < 1e-9);
            assert!(crate::trim_sheet_keep(&cube, &knife, crate::TrimKeep::Side(low)).is_err(), "a solid is not trimmed");

            let wall = thicken(&shell, 1.0, true).unwrap();
            assert_eq!((wall.shell_count(), wall.material_region_count()), (2, 1));
            assert!(rel(measure(&wall).unwrap().volume, 2402.0) < 1e-7, "{}", measure(&wall).unwrap().volume);

            let solid = stitch(&[&shell], 0.0).unwrap();
            assert!(!solid.is_surface() && rel(measure(&solid).unwrap().volume, 8000.0) < 1e-9);
        }
        // An open result is the stitch's own.
        let open = stitch_as_surface(&refs[1..], 0.0, true, false).unwrap();
        assert!(open.is_surface() && open.open_edge_count().unwrap() == 4);
    }

    /// A stitch of a box's six faces and a square apart from them stays one surface body of a
    /// closed shell and an open one. STEP and IGES keep both (#35269 writes a closed surface's
    /// shell): seven faces come back, 6 · 400 + 100 = 2500 in area, none of them a solid's in STEP.
    #[test]
    fn a_surface_of_a_closed_and_an_open_shell_is_exported_whole() {
        let cube = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let sides = [(10.0, 10.0, 0.0), (10.0, 10.0, 20.0), (0.0, 10.0, 10.0), (20.0, 10.0, 10.0), (10.0, 0.0, 10.0), (10.0, 20.0, 10.0)];
        let mut parts: Vec<Body> = sides.iter().map(|&(x, y, z)| copy_faces(&cube, &[Vec3::new(x, y, z)]).unwrap()).collect();
        let square = Loop2::polygon(&[Vec2::new(40.0, 0.0), Vec2::new(50.0, 0.0), Vec2::new(50.0, 10.0), Vec2::new(40.0, 10.0)]);
        parts.push(patch_region(&Plane::XY, &Region2 { outer: square, holes: vec![] }).unwrap());
        let refs: Vec<&Body> = parts.iter().collect();
        let both = stitch_as_surface(&refs, 0.0, true, false).unwrap();
        assert!(both.is_surface() && both.material_region_count() == 0);
        assert_eq!((both.face_count(), both.shell_count(), both.open_edge_count().unwrap()), (7, 2, 4));

        let step = crate::step_export(&[&both], "t").unwrap();
        assert_eq!(step.matches("ADVANCED_FACE(").count(), 7, "{step}");
        assert_eq!((step.matches("CLOSED_SHELL(").count(), step.matches("OPEN_SHELL(").count()), (1, 1), "{step}");
        assert!(!step.contains("MANIFOLD_SOLID_BREP("), "{step}");
        let body = crate::ExportBody { name: "Both".into(), body: &both, color: None };
        let iges = crate::iges_export_bodies(&[body], &crate::StepHeader::default()).unwrap();
        for (kind, read) in [("STEP", crate::step_import(&step).unwrap()), ("IGES", crate::iges_import(&iges).unwrap())] {
            let faces: usize = read.bodies.iter().map(|b| b.body.face_count()).sum();
            let area: f64 = read.bodies.iter().map(|b| measure(&b.body).unwrap().area).sum();
            assert!(faces == 7 && rel(area, 2500.0) < 1e-9, "{kind}: {faces} faces, area {area}");
            assert!(kind == "IGES" || read.bodies.iter().all(|b| b.body.is_surface()), "{kind}: a surface came back a solid");
        }
    }

    /// A curved closed surface stitched to stay one: a cylinder's side and ends (radius 5, 10
    /// long), 2π · 5 · 10 + 2 · π · 5² = 150π in area, volume 0, and sound: its measure of no
    /// material is 0, which is no fault in a surface. Stitched again it is the solid π · 5² · 10
    /// = 250π.
    #[test]
    fn a_curved_stitch_that_stays_a_surface_is_sound() {
        use std::f64::consts::PI;
        let can = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let parts: Vec<Body> = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 10.0)]
            .iter()
            .map(|&p| copy_faces(&can, &[p]).unwrap())
            .collect();
        let refs: Vec<&Body> = parts.iter().collect();
        for requested in [false, true] {
            let shell = stitch_as_surface(&refs, 0.0, requested, false).unwrap();
            assert!(shell.is_surface() && shell.material_region_count() == 0);
            assert_eq!((shell.face_count(), shell.shell_count(), shell.open_edge_count().unwrap()), (3, 1, 0));
            assert!(shell.validity().is_empty(), "{:?}", shell.validity());
            let m = measure(&shell).unwrap();
            assert!(rel(m.area, 150.0 * PI) < 1e-9 && m.volume.abs() < 1e-9, "{} {}", m.area, m.volume);
            let solid = stitch(&[&shell], 0.0).unwrap();
            assert!(!solid.is_surface() && rel(measure(&solid).unwrap().volume, 250.0 * PI) < 1e-9, "{}", measure(&solid).unwrap().volume);
        }
    }

    /// scx cannot cut a loft back to its sections: refused by name, and two sections that are not
    /// the loft's as invalid input.
    #[test]
    fn a_loft_stopped_at_its_sections_is_refused_by_name() {
        let line = |z: f64| (Plane::XY.offset(z), vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(10.0, 0.0) }]);
        let sections = [line(0.0), line(5.0), line(9.0)];
        let sheet = loft_sheet(&sections).unwrap();
        let sections = sections.map(|(plane, segs)| SpaceLoftSection::Planar { plane, segs });
        let e = loft_sheet_relimited(&sheet, &sections, [0, 1]).unwrap_err().to_string();
        assert!(e.contains("stopping a surface loft"), "{e}");
        assert!(matches!(loft_sheet_relimited(&sheet, &sections, [1, 3]), Err(KernelError::Invalid(_))));
    }

    /// A patch thickened along its normal grows up; turned over, the same thickness grows down.
    /// A solid's faces are not turned over.
    #[test]
    fn reverse_faces_turns_the_thicken_side() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let up = measure(&thicken(&s, 2.0, false).unwrap()).unwrap().bbox;
        let turned = reverse_faces(&s, &[]).unwrap();
        assert!(turned.is_surface() && turned.face_count() == 1);
        let down = measure(&thicken(&turned, 2.0, false).unwrap()).unwrap().bbox;
        assert!((up.min.z - down.min.z - 2.0).abs() < 1e-9 && (up.max.z - down.max.z - 2.0).abs() < 1e-9, "{up:?} vs {down:?}");
        assert!(reverse_faces(&box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap(), &[]).is_err());
    }

    /// scx PF11450 (D196, behaviour decision 249): the faces of a 10 mm cube, holding nothing, grow by 1 to
    /// their outside, 12^3 - 10^3; a step from before
    /// goes the way they look: outward here. Half each way is the same. Turning such faces over is refused in
    /// plain words until scx allows it.
    #[test]
    fn a_closed_sheet_that_records_its_inside_grows_outward() {
        let cube = as_surface(&box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap()).unwrap();
        for picks in [&[][..], &[Vec3::new(5.0, 5.0, 10.0)]] {
            let e = reverse_faces(&cube, picks).unwrap_err().to_string();
            assert!(e.contains("use a negative thickness") && !e.contains("NotSheet"), "{e}");
        }
        let grown = |b: &Body, t: f64, symmetric: bool, side: ThickenSide| measure(&thicken_to(b, t, symmetric, side).unwrap()).unwrap().volume;
        let (out, inward) = (1728.0 - 1000.0, 1000.0 - 512.0);
        for side in [ThickenSide::Outside, ThickenSide::AsFacesLook] {
            for (t, want) in [(1.0, out), (-1.0, inward)] {
                let v = grown(&cube, t, false, side);
                assert!((v - want).abs() < 1e-6, "{side:?}, {t}: {v} not {want}");
            }
            let v = grown(&cube, 2.0, true, side);
            assert!((v - (1728.0 - 512.0)).abs() < 1e-6, "{side:?}, each way: {v}");
        }
    }

    /// Two squares side by side, at x 0..10 and 10..20 on z = 0, sewn into one sheet. With the
    /// second turned over, that face alone is told, at a point of it, whichever body is asked
    /// about the other and whatever the faces' numbers; against itself none is. A square lying 1
    /// above is not in the same place, and a solid's faces are never told.
    #[test]
    fn a_face_turned_over_in_place_is_told_and_no_other() {
        let square = |x: f64, z: f64| {
            let corners = [Vec2::new(x, 0.0), Vec2::new(x + 10.0, 0.0), Vec2::new(x + 10.0, 10.0), Vec2::new(x, 10.0)];
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY };
            patch_region(&plane, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
        };
        let (left, right) = (square(0.0, 0.0), square(10.0, 0.0));
        let two = stitch(&[&left, &right], 0.0).unwrap();
        assert_eq!(two.face_count(), 2);
        assert!(faces_turned_over(&two, &two).is_empty());
        let one_over = reverse_faces(&two, &[Vec3::new(15.0, 5.0, 0.0)]).unwrap();
        for (was, now) in [(&two, &one_over), (&one_over, &two)] {
            let told = faces_turned_over(was, now);
            assert!(matches!(told.as_slice(), [(_, p)] if p.x > 10.0), "{told:?}");
        }
        let other_order = stitch(&[&right, &left], 0.0).unwrap();
        assert!(faces_turned_over(&two, &other_order).is_empty());
        assert_eq!(faces_turned_over(&two, &reverse_faces(&other_order, &[]).unwrap()).len(), 2);
        assert!(faces_turned_over(&left, &reverse_faces(&square(0.0, 1.0), &[]).unwrap()).is_empty());
        // Not in the same place is not the same way: it is told apart.
        assert_eq!(sheet_facings(&two, &left), SheetFacings { turned: vec![], unavailable: vec![1] });
        assert_eq!(sheet_facings(&two, &one_over).unavailable, [0usize; 0]);
        assert_eq!(sheet_facings(&left, &square(0.0, 1.0)).unavailable, [0]);
        let solid = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 1.0)).unwrap();
        assert!(faces_turned_over(&left, &solid).is_empty() && faces_turned_over(&solid, &left).is_empty());
    }

    /// Two squares side by side are shown by themselves turned over, by a smaller square lying on
    /// each, and not by one of them alone, by squares 1 above, or by squares standing through them.
    #[test]
    fn a_sheet_is_shown_where_each_of_its_faces_is_in_place() {
        let square = |plane: Plane, x: f64, size: f64| {
            let corners = [Vec2::new(x, 0.0), Vec2::new(x + size, 0.0), Vec2::new(x + size, size), Vec2::new(x, size)];
            patch_region(&plane, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
        };
        let (left, right) = (square(Plane::XY, 0.0, 10.0), square(Plane::XY, 10.0, 10.0));
        let two = stitch(&[&left, &right], 0.0).unwrap();
        let turned = reverse_faces(&two, &[]).unwrap();
        assert!(every_face_shown(&two, &[&two]) && every_face_shown(&two, &[&turned]) && every_face_shown(&two, &[&right, &left]));
        let (small_left, small_right) = (square(Plane::XY, 0.5, 1.0), square(Plane::XY, 18.0, 1.0));
        assert!(every_face_shown(&two, &[&small_left, &small_right]) && every_face_shown(&small_left, &[&two]));
        assert!(!every_face_shown(&two, &[&left]) && !every_face_shown(&two, &[]));
        let above = Plane { origin: Vec3::new(0.0, 0.0, 1.0), ..Plane::XY };
        assert!(!every_face_shown(&two, &[&square(above, 0.0, 10.0), &square(above, 10.0, 10.0)]));
        let through = Plane::new(Vec3::new(0.0, 5.0, -5.0), Vec3::X, Vec3::Z).unwrap();
        assert!(!every_face_shown(&two, &[&square(through, 0.0, 10.0), &square(through, 10.0, 10.0)]));
    }

    /// A half tube wall (the arc of radius 5 from 0 to π, swept 10 up z) thickens out by 1 to the
    /// half tube between radii 5 and 6, π/2·(36 − 25)·10; turned over, in to the one between 4
    /// and 5, π/2·(25 − 16)·10, and so does its half x > 0 trimmed off after the turn, half of
    /// that (#13640). A square patch of 10 with a hole of 2 at its middle, turned over and
    /// trimmed at x = 5, keeps (100 − 4)/2 = 48, and thickened by 1 it grows on its turned side.
    #[test]
    fn a_turned_tube_wall_and_a_turned_holed_patch_keep_their_sides() {
        use std::f64::consts::PI;
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI }];
        let wall = extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap();
        let volume = |b: &Body| measure(&thicken(b, 1.0, false).unwrap()).unwrap().volume;
        let (out, inward) = (PI / 2.0 * 11.0 * 10.0, PI / 2.0 * 9.0 * 10.0);
        assert!(rel(volume(&wall), out) < 1e-9, "{} vs {out}", volume(&wall));
        let turned = reverse_faces(&wall, &[]).unwrap();
        assert!(rel(volume(&turned), inward) < 1e-9, "{} vs {inward}", volume(&turned));
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap());
        let quarter = trim(&turned, &cut, Vec3::new(4.0, 3.0, 5.0)).unwrap();
        assert!(rel(measure(&quarter).unwrap().area, 25.0 * PI) < 1e-6, "{}", measure(&quarter).unwrap().area);
        assert!(rel(volume(&quarter), inward / 2.0) < 1e-9, "{} vs {}", volume(&quarter), inward / 2.0);

        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
        let hole = Loop2::polygon(&[Vec2::new(4.0, 4.0), Vec2::new(4.0, 6.0), Vec2::new(6.0, 6.0), Vec2::new(6.0, 4.0)]);
        let patch = patch_region(&Plane::XY, &Region2 { outer: square, holes: vec![hole] }).unwrap();
        let z = |b: &Body| {
            let bb = measure(&thicken(b, 1.0, false).unwrap()).unwrap().bbox;
            (bb.min.z, bb.max.z)
        };
        let (lo, hi) = z(&patch);
        let up: f64 = if hi > 0.5 { 1.0 } else { -1.0 };
        assert!((lo.min(hi) - up.min(0.0)).abs() < 1e-9 && (lo.max(hi) - up.max(0.0)).abs() < 1e-9, "{lo}..{hi}");
        let turned = reverse_faces(&patch, &[]).unwrap();
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let half = trim(&turned, &cut, Vec3::new(1.0, 1.0, 0.0)).unwrap();
        assert!(rel(measure(&half).unwrap().area, 48.0) < 1e-9, "{}", measure(&half).unwrap().area);
        for b in [&turned, &half] {
            let (lo, hi) = z(b);
            assert!((lo - (-up).min(0.0)).abs() < 1e-9 && (hi - (-up).max(0.0)).abs() < 1e-9, "{lo}..{hi} vs up {up}");
        }
    }

    /// Every analytic kind a sheet face of revolution holds (a cone, a sphere's zone, a torus's
    /// zone) turns over: turned, the face trims, and its offset by d and thickening by t are
    /// the unturned face's by −d and −t (its side is the other one, its surface the same)
    /// (#13640). None of them refuses its turn.
    #[test]
    fn turned_faces_of_revolution_offset_and_thicken_the_other_way() {
        use std::f64::consts::PI;
        let revolved = |seg: Seg2| revolve_sheet(&Plane::XZ, &[vec![seg]], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, PI).unwrap();
        let sheets = [
            ("cone", revolved(Seg2::Line { a: Vec2::new(2.0, 0.0), b: Vec2::new(6.0, 8.0) })),
            ("sphere zone", revolved(Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: -1.0, sweep: 2.0 })),
            ("torus zone", revolved(Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 2.0, start: 0.0, sweep: 2.0 })),
        ];
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(0.5, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        for (name, s) in &sheets {
            let all: Vec<usize> = (0..s.face_count()).collect();
            let turned = reverse_faces(s, &[]).unwrap_or_else(|e| panic!("{name}: {e}"));
            trim(&turned, &cut, Vec3::new(4.0, 0.1, 1.0)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let area = |b: &Body, d: f64| measure(&crate::offset_surface(b, &all, d, 0.01).unwrap()).unwrap().area;
            let volume = |b: &Body, t: f64| measure(&thicken(b, t, false).unwrap()).unwrap().volume;
            assert!(rel(area(&turned, 0.5), area(s, -0.5)) < 1e-9, "{name}: {} vs {}", area(&turned, 0.5), area(s, -0.5));
            assert!(rel(volume(&turned, 0.5), volume(s, -0.5)) < 1e-9, "{name}: {} vs {}", volume(&turned, 0.5), volume(s, -0.5));
        }
    }

    /// An L of two walls (30 along x at y = 0, then 20 along y at x = 30, 20 up z) with only the
    /// first turned over: each face keeps its own side, the first's −y now +y and the second's
    /// +x as it was, and trimmed at x = 10 the half kept faces so too (#13640). Its faces face
    /// apart, so Thicken, which grows a sheet one way, refuses it by name (on main it gave the
    /// slabs of the faces' natural sides, the turn ignored). Both turned, the walls thicken into
    /// the corner's inside, (30·2 + 20·2 − 2·2)·20 = 1920.
    #[test]
    fn a_sheet_turned_in_part_keeps_each_faces_side() {
        let l =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(30.0, 0.0) }, Seg2::Line { a: Vec2::new(30.0, 0.0), b: Vec2::new(30.0, 20.0) }];
        let s = extrude_sheet(&Plane::XY, &[l], 0.0, 20.0).unwrap();
        let sides = |b: &Body| {
            let mut v: Vec<(i64, Vec3)> =
                b.faces(0.01).unwrap().iter().map(|f| ((f.centroid.x * 1e3).round() as i64, f.plane_normal.unwrap())).collect();
            v.sort_by_key(|(x, _)| *x);
            v
        };
        let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-9;
        let before = sides(&s);
        let m = reverse_faces(&s, &[Vec3::new(10.0, 0.0, 10.0)]).unwrap();
        let after = sides(&m);
        assert!(near(before[0].1, Vec3::new(0.0, -1.0, 0.0)) && near(before[1].1, Vec3::X), "{before:?}");
        assert!(near(after[0].1, Vec3::Y) && near(after[1].1, Vec3::X), "{after:?}");
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(10.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let half = sides(&trim(&m, &cut, Vec3::new(20.0, 0.0, 5.0)).unwrap());
        assert!(half.len() == 2 && near(half[0].1, Vec3::Y) && near(half[1].1, Vec3::X), "{half:?}");
        let e = thicken(&m, 2.0, false).unwrap_err().to_string();
        assert_eq!(
            e,
            "invalid input: not supported yet: thickening a sheet whose faces face different ways (faces 0 and 1): turn them to one side with Reverse Normal first"
        );
        // turned to one side, it thickens: both walls turned, into the corner's inside
        let both = reverse_faces(&s, &[]).unwrap();
        assert!(rel(measure(&thicken(&both, 2.0, false).unwrap()).unwrap().volume, 1920.0) < 1e-9);
    }

    /// A wall (the line y = 0 from x = 0 to 10, swept 10 up z) offset by 2 moves to y = ±2 along
    /// its normal; turned over, the same offset moves it 2 the other way, and so does a half of
    /// it trimmed off at x = 5 after the turn (#13640). Thickened by 1, the turned wall grows on
    /// that side too.
    #[test]
    fn a_turned_wall_offsets_and_thickens_to_its_new_side() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let wall = extrude_sheet(&Plane::XY, &[line], 0.0, 10.0).unwrap();
        let turned = reverse_faces(&wall, &[]).unwrap();
        let y = |b: &Body| {
            let bb = measure(b).unwrap().bbox;
            (bb.min.y, bb.max.y)
        };
        let (a, _) = y(&crate::offset_surface(&wall, &[0], 2.0, 0.01).unwrap());
        let side = if a > 1.0 { 1.0 } else { -1.0 };
        assert!(((a - 2.0 * side).abs()) < 1e-9, "{a}");
        let (b, _) = y(&crate::offset_surface(&turned, &[0], 2.0, 0.01).unwrap());
        assert!((b + 2.0 * side).abs() < 1e-9, "{b} vs side {side}");
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let half = crate::trim(&turned, &cut, Vec3::new(1.0, 0.0, 5.0)).unwrap();
        let (c, _) = y(&crate::offset_surface(&half, &[0], 2.0, 0.01).unwrap());
        assert!((c + 2.0 * side).abs() < 1e-9, "{c} vs side {side}");
        let (lo, hi) = y(&thicken(&turned, 1.0, false).unwrap());
        let (want_lo, want_hi) = if side > 0.0 { (-1.0, 0.0) } else { (0.0, 1.0) };
        assert!((lo - want_lo).abs() < 1e-9 && (hi - want_hi).abs() < 1e-9, "{lo}..{hi} vs side {side}");
        let (lo, hi) = y(&thicken(&half, 1.0, false).unwrap());
        assert!((lo - want_lo).abs() < 1e-9 && (hi - want_hi).abs() < 1e-9, "half: {lo}..{hi} vs side {side}");
    }

    /// A box's top taken away without healing: a five-face surface; patching the opening and
    /// stitching closes the same box. Every face, or none, is refused.
    #[test]
    fn remove_faces_leaves_the_gap_open() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let top = nearest_face(&b, Vec3::new(5.0, 5.0, 10.0)).unwrap();
        let open = remove_faces(&b, &[top]).unwrap();
        assert!(open.is_surface() && open.face_count() == 5);
        assert!(rel(measure(&open).unwrap().area, 500.0) < 1e-9);
        let lid = patch_edges(&open, &[Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)])
            .unwrap();
        assert!(lid.is_surface() && lid.face_count() == 1);
        let back = stitch(&[&open, &lid], 1e-6).unwrap();
        assert!(!back.is_surface() && rel(measure(&back).unwrap().volume, 1000.0) < 1e-9);
        assert!(remove_faces(&b, &(0..6).collect::<Vec<_>>()).is_err());
        assert!(remove_faces(&b, &[]).is_err());
    }

    /// Faces that are not planes or cylinders thicken onto fitted surfaces. A sphere's cap above
    /// z = 5 (polar angles to 60°: solid angle π) thickened out by 1 is that sector of the shell
    /// between radii 10 and 11, π/3·(11³ − 10³); a torus patch (a symmetric share of the torus, by its area) thickened out by 1 is that
    /// share of the shell 2π²R((r+1)² − r²).
    /// A sphere cap (radius 10, z > 5) thickened inward by its full radius closes at the centre:
    /// the spherical sector, 2/3·π·R²·h with h = 5 (1047.198), a valid solid. Past the radius
    /// the offset turns inside out: refused.
    // scx answered our bug: thickening by exactly the radius gives the sector, which is right.
    #[test]
    fn thicken_a_cap_to_its_centre_is_its_sector() {
        use crate::sphere;
        let ball = sphere(Vec3::ZERO, 10.0).unwrap();
        let caps = crate::split_by_plane(&ball, &Plane::from_normal(Vec3::new(0.0, 0.0, 5.0), Vec3::Z).unwrap()).unwrap();
        let cap = caps.into_iter().find(|b| measure(b).unwrap().bbox.min.z > 5.0 - 1e-6).unwrap();
        let patch = copy_faces(&cap, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        let sector = thicken(&patch, -10.0, false).unwrap();
        assert!(!sector.is_surface());
        assert!(crate::validation::failing_check(&sector).unwrap().passed());
        let want = 2.0 / 3.0 * std::f64::consts::PI * 100.0 * 5.0;
        let v = measure(&sector).unwrap().volume;
        assert!(rel(v, want) < 3e-3, "{v} vs {want}");
        assert!(thicken(&patch, -10.5, false).is_err(), "past the radius");
    }

    #[test]
    fn thicken_curved_faces_onto_fitted_surfaces() {
        use crate::{sphere, torus};
        use std::f64::consts::PI;
        let ball = sphere(Vec3::ZERO, 10.0).unwrap();
        let caps = crate::split_by_plane(&ball, &Plane::from_normal(Vec3::new(0.0, 0.0, 5.0), Vec3::Z).unwrap()).unwrap();
        let cap = caps.into_iter().find(|b| measure(b).unwrap().bbox.min.z > 5.0 - 1e-6).unwrap();
        let patch = copy_faces(&cap, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        assert!(rel(measure(&patch).unwrap().area, 2.0 * PI * 10.0 * 5.0) < 2e-3, "the cap");
        let shell = thicken(&patch, 1.0, false).unwrap();
        assert!(!shell.is_surface());
        let want = PI / 3.0 * (1331.0 - 1000.0);
        let v = measure(&shell).unwrap().volume;
        assert!(rel(v, want) < 3e-3, "{v} vs {want}"); // (measured on meshes)
        // Thickened by -10 the cap closes at its centre: `thicken_a_cap_to_its_centre_is_its_sector`.
        // A torus patch (R 20, r 5): between the tube radii r and r + 1 over its own angles, θ round
        // the tube and φ round the axis (read off its mesh): the volume is
        // Δφ·[R((r+1)² − r²)/2·Δθ + ((r+1)³ − r³)/3·(sin θ1 − sin θ0)].
        // The kernel makes a torus one face: the patch is the piece of it with x, y > 0 and z > 1
        // (bounded by iso lines both ways: planes through the axis, and z = 1 round the tube).
        let mut ring = torus(Vec3::ZERO, 20.0, 5.0).unwrap();
        for (o, n) in [(Vec3::ZERO, Vec3::X), (Vec3::ZERO, Vec3::Y), (Vec3::new(0.0, 0.0, 1.0), Vec3::Z)] {
            let pieces = crate::split_by_plane(&ring, &Plane::from_normal(o, n).unwrap()).unwrap();
            ring = pieces.into_iter().find(|b| (measure(b).unwrap().bbox.min - o).dot(n) > -1e-6).unwrap();
        }
        let (c, s) = (std::f64::consts::FRAC_PI_4.det_cos(), std::f64::consts::FRAC_PI_4.det_sin());
        let face = copy_faces(&ring, &[Vec3::new((20.0 + 5.0 * c) * c, (20.0 + 5.0 * c) * s, 5.0 * s)]).unwrap();
        let mesh = face.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        let angles: Vec<(f64, f64)> =
            mesh.positions.iter().map(|p| (p.z.det_atan2((p.x * p.x + p.y * p.y).sqrt() - 20.0), p.y.det_atan2(p.x))).collect();
        let span = |f: &dyn Fn(&(f64, f64)) -> f64| {
            let (lo, hi) = angles.iter().map(f).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
            (lo, hi)
        };
        let ((t0, t1), (p0, p1)) = (span(&|a| a.0), span(&|a| a.1));
        assert!(t1 - t0 < PI && p1 - p0 < PI, "a patch within half a turn each way: {t0}..{t1}, {p0}..{p1}");
        let (r, rr, big) = (5.0f64, 6.0f64, 20.0);
        let want = (p1 - p0) * (big * (rr * rr - r * r) / 2.0 * (t1 - t0) + (rr.det_powi(3) - r.det_powi(3)) / 3.0 * (t1.det_sin() - t0.det_sin()));
        let v = measure(&thicken(&face, 1.0, false).unwrap()).unwrap().volume;
        assert!(rel(v, want) < 3e-3, "{v} vs {want}"); // (measured on meshes)
    }

    fn open_rectangle(origin: Vec3, x: Vec3, y: Vec3, w: f64, h: f64) -> Body {
        let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)]);
        patch_region(&Plane { origin, x, y }, &Region2 { outer, holes: vec![] }).unwrap()
    }

    fn check_open_walls(sheet: &Body, thickness: f64, symmetric: bool, volume: f64, topology: (usize, usize, usize)) {
        assert!(Pieces::of(sheet, &[]).count > 1);
        let wall = thicken(sheet, thickness, symmetric).unwrap();
        crate::validation::check_kept(&wall).unwrap();
        assert!(wall.validity().is_empty(), "{:?}", wall.validity());
        let got = measure(&wall).unwrap().volume;
        assert!(rel(got, volume) < 1e-9, "{got} vs {volume}");
        assert_eq!((wall.face_count(), wall.shell_count(), wall.material_region_count()), topology);
    }

    /// Two square floors of side s beside each other, the second with a wall of height h up from
    /// each of its two edges square to their seam, thickened by t half each way (#41938: the first
    /// floor was left out, s²t too little, without a word). Half each way the mitres cancel along both
    /// creases: V = 2(s² + sh)t. A refusal that names the missing part is as true.
    #[test]
    fn thicken_two_floors_half_each_way_leaves_neither_out() {
        for s in [30.0, 50.0, 400.0] {
            let h = 0.4 * s;
            let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
            let faces = [
                open_rectangle(Vec3::ZERO, y, x, s, s),
                open_rectangle(x * s, y, x, s, s),
                open_rectangle(x * s, x, z, s, h),
                open_rectangle(Vec3::new(s, s, 0.0), x, z, s, h),
            ];
            let sheet = stitch(&faces.iter().rev().collect::<Vec<_>>(), 1e-6).unwrap();
            assert_eq!((sheet.face_count(), sheet.shell_count()), (4, 1), "side {s}");
            for t in [0.01 * s, 0.04 * s] {
                match thicken(&sheet, t, true) {
                    Ok(wall) => {
                        let (v, want) = (measure(&wall).unwrap().volume, 2.0 * (s * s + s * h) * t);
                        assert!(rel(v, want) < 1e-9 && wall.validity().is_empty(), "side {s}, by {t}: {v}, not {want}");
                    }
                    Err(e) => assert!(e.to_string().contains("missing the part of the sheet"), "side {s}, by {t}: {e}"),
                }
            }
        }
    }

    /// #38869, review: where a tube's seam meets its rim, (5, 0, 10), the tube's own rim is taken, not an
    /// open edge of another sheet that ends there too; with a pick along the seam, the seam stays.
    #[test]
    fn a_seams_end_takes_the_rim_of_its_own_face() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU }];
        let tube = extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        let (at, middle) = (Vec3::new(5.0, 0.0, 10.0), Vec3::new(5.0, 0.0, 5.0));
        let fin = open_rectangle(at, Vec3::X, Vec3::Z, 4.0, 4.0);
        for others in [vec![], vec![&fin]] {
            let sheets: Vec<&scx_brep::Brep> = std::iter::once(&tube).chain(others).map(|b| b.scx().unwrap()).collect();
            let (both, _) = scx_brep::compound(&sheets, &scx_brep::Document::default()).unwrap();
            let body = Body::of_brep(both);
            let seam = edge_near(&body, middle).unwrap();
            assert_eq!(edges_picked(&body, &[middle]), vec![Some(seam)]);
            let rim = rim_at_seam_end(&body, 1e-8, at, seam).unwrap();
            // The tube's own rim: a closed edge, its middle across the tube.
            let far = crate::curvature_comb::edge_middle(&body, rim).unwrap().unwrap();
            assert!(far.dist(Vec3::new(-5.0, 0.0, 10.0)) < 1e-9, "{far:?}");
            assert_eq!(rim_at_seam_end(&body, 1e-8, middle, seam), None);
            let both = edges_picked(&body, &[at, middle]);
            assert!(both.iter().zip([at, middle]).all(|(e, p)| *e == edge_near(&body, p)), "{both:?}");
        }
    }

    /// The refusal of a gap too wide to close: what helps, and no size, which would be a guess.
    #[track_caller]
    fn assert_too_wide_a_gap(stitched: Result<Body>) {
        let refused = stitched.unwrap_err().to_string();
        assert!(refused.contains("too wide to close") && refused.contains("use a smaller tolerance"), "{refused}");
        assert!(!refused.contains(|c: char| c.is_ascii_digit()), "{refused}");
    }

    /// #41913: two square sheets, one level and one upright, `gap` above it. Up to half a millimetre
    /// they are sewn, both sheets whole and six edges open. Over it a joined corner would need a
    /// tolerance above the 1 mm a body may have, so the refusal says the gap is too wide and what
    /// helps. The upright sheet leaning away (its lower edge 0.2 mm up at one end and 2 mm at the
    /// other) is refused for its wider end.
    ///
    /// Test change: main asks for an area of 2 s^2, as solidcore leaves the gap open in one tolerant
    /// edge. scx keeps the level sheet's edge and draws the upright one down to it, so no gap is
    /// left: s^2 + s (s + gap) = 2 s^2 + gap s.
    #[test]
    fn a_stitch_across_too_wide_a_gap_says_so_and_what_helps() {
        for side in [100.0, 1000.0] {
            let slab = box_solid(Vec3::ZERO, Vec3::new(side, side, side)).unwrap();
            let level = copy_faces(&slab, &[Vec3::new(side / 2.0, side / 2.0, 0.0)]).unwrap();
            let upright = |gap: f64| {
                let raised = box_solid(Vec3::new(0.0, 0.0, gap), Vec3::new(side, side, side + gap)).unwrap();
                copy_faces(&raised, &[Vec3::new(0.0, side / 2.0, gap + side / 2.0)]).unwrap()
            };
            for stays_surface in [false, true] {
                let sewn = |wall: &Body| {
                    if stays_surface {
                        stitch_as_surface(&[&level, wall], 10.0, true, false)
                    } else {
                        stitch_at_requested_tolerance(&[&level, wall], 10.0)
                    }
                };
                for gap in [0.0, 0.1, 0.4, 0.49] {
                    let body = sewn(&upright(gap)).unwrap();
                    assert_eq!((body.face_count(), body.open_edge_count().unwrap()), (2, 6), "{side} {gap}");
                    assert!(rel(measure(&body).unwrap().area, 2.0 * side * side + gap * side) < 1e-6, "{side} {gap}");
                }
                for gap in [0.50001, 0.501, 1.0, 5.0] {
                    assert_too_wide_a_gap(sewn(&upright(gap)));
                }
            }
        }
        let upright = |low: f64, high: f64| {
            let corners = [(0.0, low), (100.0, high), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| Vec2::new(x, y));
            let segs = (0..4).map(|k| Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] }).collect();
            let plane = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
            let slab = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 5.0).unwrap().remove(0);
            copy_faces(&slab, &[Vec3::new(0.0, 50.0, 50.0)]).unwrap()
        };
        let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 100.0)).unwrap();
        let level = copy_faces(&slab, &[Vec3::new(50.0, 50.0, 0.0)]).unwrap();
        assert_too_wide_a_gap(stitch_at_requested_tolerance(&[&level, &upright(0.2, 2.0)], 10.0));
        assert_eq!(stitch_at_requested_tolerance(&[&level, &upright(0.2, 0.4)], 10.0).unwrap().open_edge_count().unwrap(), 6);
    }

    /// #41913: a round and a square tube with a lid below them. The seam closes on itself, so its
    /// corners need a wider tolerance than the straight seam's: a lid 0.24 mm below is sewn, the
    /// tube's top the only rim left open.
    ///
    /// Test change: main refuses a lid from 0.3 mm on, as its corners round a closed seam take four
    /// times the gap as their tolerance. Here the gap itself is judged, the same everywhere: 0.45 mm
    /// is sewn, and 0.55 mm refused without naming a gap or a limit.
    #[test]
    fn a_tube_with_a_lid_too_far_below_it_is_refused_without_a_wrong_size() {
        let round = |from: f64, to: f64| cylinder(Vec3::new(0.0, 0.0, from), Vec3::Z, 10.0, to - from).unwrap();
        let square = |from: f64, to: f64| box_solid(Vec3::new(-10.0, -10.0, from), Vec3::new(10.0, 10.0, to)).unwrap();
        let sides = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y].map(|d| d * 10.0 + Vec3::Z * 10.0);
        let round_tube = copy_faces(&round(0.0, 20.0), &[sides[0]]).unwrap();
        let square_tube = copy_faces(&square(0.0, 20.0), &sides).unwrap();
        for (tube, open) in [(&round_tube, 1), (&square_tube, 4)] {
            let sewn = |gap: f64| {
                let below = if open == 1 { round(-gap - 5.0, -gap) } else { square(-gap - 5.0, -gap) };
                let lid = copy_faces(&below, &[Vec3::new(0.0, 0.0, -gap)]).unwrap();
                stitch_at_requested_tolerance(&[tube, &lid], 1.0)
            };
            assert_eq!(sewn(0.24).unwrap().open_edge_count().unwrap(), open);
            assert_eq!(sewn(0.45).unwrap().open_edge_count().unwrap(), open);
            assert_too_wide_a_gap(sewn(0.55));
        }
    }

    /// #41872: two upright sheets joined along an edge, the taller one curved, thickened away from
    /// the corner between them. Over the shorter one's top the taller wall's offset steps from the
    /// corner to its own end, along an arc: a straight segment there is 0.0007 mm off it. The
    /// volume is that of the two at the lower height, and the taller wall's strip above:
    /// `t (r + t / 2) angle` in section. The issue works out 437.885 and 496.421 mm³ for the first
    /// pair by hand.
    #[test]
    fn a_curved_sheet_taller_than_the_one_it_joins_thickens_away_from_the_corner() {
        use std::f64::consts::{FRAC_PI_2, PI};
        // a wall of `radius` that leaves the corner at the origin along `heading` and turns left
        // over `angle`, or a straight one `length` long
        let arc = |heading: f64, radius: f64, angle: f64, height: f64| {
            let center = Vec2::new(-radius * heading.det_sin(), radius * heading.det_cos());
            let seg = Seg2::Arc { center, radius, start: heading - FRAC_PI_2, sweep: angle };
            extrude_sheet(&Plane::XY, &[vec![seg]], 0.0, height).unwrap()
        };
        let straight = |heading: f64, length: f64, height: f64| {
            let end = Vec2::new(length * heading.det_cos(), length * heading.det_sin());
            extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: end }]], 0.0, height).unwrap()
        };
        let volume = |a: &Body, b: &Body, t: f64| {
            let made = thicken(&stitch_at_requested_tolerance(&[a, b], 0.0).unwrap(), t, false).unwrap();
            assert!(!made.is_surface() && made.validity().is_empty(), "{:?}", made.validity());
            measure(&made).unwrap().volume
        };
        // the arc of the issue: 53.130 degrees
        let (heading, angle) = (24_f64.det_atan2(7.0) + FRAC_PI_2, 4_f64.det_atan2(3.0));
        for t in [0.5, 1.0, 2.0] {
            let strip = t * (25.0 + 0.5 * t) * angle;
            let level = volume(&arc(heading, 25.0, angle, 20.0), &straight(-FRAC_PI_2, 20.0, 20.0), t);
            for height in [20.1, 25.0, 60.0] {
                let v = volume(&arc(heading, 25.0, angle, height), &straight(-FRAC_PI_2, 20.0, 20.0), t);
                assert!((v - level - (height - 20.0) * strip).abs() < 1e-6 * v, "{t} {height}: {v}");
            }
            if t == 0.5 {
                assert!((level - 437.885).abs() < 1e-3, "{level}");
                assert!((level + 5.0 * strip - 496.421).abs() < 1e-3, "{level}");
            }
        }
        // two arcs, the second bending the other way round the corner
        for radius in [25.0, 100.0] {
            let second = |height: f64| arc(PI, 40.0, 0.4, height);
            let first = |height: f64| arc(0.5, radius, 0.3, height);
            let t = 1.0;
            let level = volume(&first(20.0), &second(20.0), t);
            let v = volume(&first(25.0), &second(20.0), t);
            let strips = [radius - 0.5 * t, radius + 0.5 * t].map(|r| level + 5.0 * t * r * 0.3);
            assert!(strips.iter().any(|want| (v - want).abs() < 1e-6 * v), "{radius}: {v}, not one of {strips:?}");
        }
    }

    /// Each outward-facing rectangle stops g short of every edge. A centred wall mitres
    /// to the neighbouring planes. Outward slabs on their own stay apart, leaving the
    /// box empty and contributing just their areas times the thickness.
    #[test]
    fn thicken_across_open_box_seams() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let g = 0.0001;
        let (w, d, h) = (100.0 - 2.0 * g, 60.0 - 2.0 * g, 20.0 - 2.0 * g);
        let walls = [
            open_rectangle(Vec3::new(g, 0.0, g), x, z, w, h),
            open_rectangle(Vec3::new(g, 60.0, g), z, x, h, w),
            open_rectangle(Vec3::new(0.0, g, g), z, y, h, d),
            open_rectangle(Vec3::new(100.0, g, g), y, z, d, h),
            open_rectangle(Vec3::new(g, g, 0.0), y, x, d, w),
            open_rectangle(Vec3::new(g, g, 20.0), x, y, w, d),
        ];
        let full = stitch(&walls.iter().collect::<Vec<_>>(), 1e-5).unwrap();
        let shell = 102.0 * 62.0 * 22.0 - 98.0 * 58.0 * 18.0;
        check_open_walls(&full, 2.0, true, shell, (12, 2, 1));
        check_open_walls(&full, 2.0, false, 4.0 * (w * d + w * h + d * h), (36, 6, 6));

        // With just the two walls, only their common edge gains the missing strip.
        let corner = stitch(&[&walls[0], &walls[2]], 1e-5).unwrap();
        check_open_walls(&corner, 2.0, true, 2.0 * (w + d + 2.0 * g) * h, (8, 1, 1));
    }

    /// Across a right-angle seam the mitre restores g to both legs. Facing apart
    /// (#40614), the independent slabs overlap in a square of side 0.5 − g.
    #[test]
    fn thicken_across_an_open_fold_keeps_both_walls() {
        let g = 0.0001;
        let legs = 31.0 + 25.0;
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let a = open_rectangle(x * g, x, z, 31.0, 18.5);
        let b = open_rectangle(y * g, z, y, 18.5, 25.0);
        let apart = open_rectangle(y * g, y, z, 25.0, 18.5);
        check_open_walls(&stitch(&[&a, &b], 1e-5).unwrap(), 1.0, true, (legs + 2.0 * g) * 18.5, (8, 1, 1));
        check_open_walls(&stitch(&[&a, &apart], 1e-5).unwrap(), 1.0, true, (legs - (0.5 - g) * (0.5 - g)) * 18.5, (10, 1, 1));
    }

    /// The first fold of `thicken_across_an_open_fold_keeps_both_walls`, thickened half each way and
    /// mitred across its open seam: its top and its foot are one L each, on an edge of either leg, and
    /// each is recorded as made in place of both edges where every edge is asked for.
    /// Test change: main asks [`thicken`] too, which leaves the two without an origin there; here it
    /// names each after the first of its edges, as designs saved with scx have it.
    #[test]
    fn a_wall_mitred_across_an_open_fold_names_every_edge_it_stands_on() {
        let g = 0.0001;
        let a = open_rectangle(Vec3::X * g, Vec3::X, Vec3::Z, 31.0, 18.5);
        let b = open_rectangle(Vec3::Y * g, Vec3::Z, Vec3::Y, 18.5, 25.0);
        let sheet = stitch(&[&a, &b], 1e-5).unwrap();
        let wall = naming_every_edge(&sheet, thicken(&sheet, 1.0, true).unwrap()).unwrap();
        let volume = measure(&wall).unwrap().volume;
        assert!(rel(volume, (31.0 + 25.0 + 2.0 * g) * 18.5) < 1e-9, "{volume}");
        let faces = &wall.history().expect("a history").faces;
        let on_edges = |f: &&crate::history::FaceProv| {
            f.origins.len() == 2 && f.origins.iter().all(|o| matches!(o, crate::history::FaceOrigin::Edge { operand: 0, .. }))
        };
        assert_eq!((faces.len(), faces.iter().filter(on_edges).count()), (8, 2), "{faces:?}");
        assert!(faces.iter().all(|f| !f.origins.is_empty()), "{faces:?}");
    }

    /// Two sheets that meet at an angle are thickened as one across the gap between them, whatever it
    /// is up to half the thickness: the corner is filled and nothing is said. Where one faces the other
    /// way they are thickened each on its own, and the feature says that the corner has a notch. Sheets
    /// that stand apart or run on in one plane say nothing.
    #[test]
    fn thicken_across_an_open_corner_says_that_it_left_a_notch() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let said = |sheets: &[&Body]| {
            crate::validation::take_feature_notices();
            let wall = thicken(&stitch(sheets, 1e-5).unwrap(), 1.0, true).unwrap();
            (measure(&wall).unwrap().volume, crate::validation::take_feature_notices().iter().any(|n| n.contains("left with a notch")))
        };
        let legs = |g: f64| (open_rectangle(x * g, x, z, 31.0, 18.5), open_rectangle(y * g, z, y, 18.5, 25.0));
        for g in [0.0001, 0.01, 0.1] {
            // Filled, the wall is the two legs to the corner by the height.
            let (a, b) = legs(g);
            let (volume, notch) = said(&[&a, &b]);
            let filled = (56.0 + 2.0 * g) * 18.5;
            assert!(rel(volume, filled) < 1e-9 && !notch, "{g}: {volume} of {filled}, said: {notch}");
        }
        let g = 0.0001;
        let (a, _) = legs(g);
        // The two walls overlap in a square of side 0.5 - g: a notch is left, and said.
        let (volume, notch) = said(&[&a, &open_rectangle(y * g, y, z, 25.0, 18.5)]);
        let open = (56.0 - (0.5 - g) * (0.5 - g)) * 18.5;
        assert!(rel(volume, open) < 1e-9 && notch, "{volume} of {open}, said: {notch}");
        let away = open_rectangle(Vec3::new(0.0, 3.0, 0.0), z, y, 18.5, 25.0);
        assert!(!said(&[&a, &away]).1, "3 mm from the corner");
        let on = open_rectangle(x * (31.0 + 2.0 * g), x, z, 10.0, 18.5);
        assert!(!said(&[&a, &on]).1, "in one plane");
    }

    /// Opposite L sections, each 20 high. Their four legs total 105. Each inside mitre
    /// subtracts a square of side t, each outside mitre adds one, and a centred wall has
    /// neither correction. Where the heights overlap, the two outside walls share two
    /// such squares, the centred walls share one and the inside walls share no area.
    #[test]
    fn thicken_stitched_folded_sheets_keeps_both_walls() {
        let folded = |x, y, z| {
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY };
            let lines = vec![Seg2::Line { a: Vec2::new(x, 0.0), b: Vec2::ZERO }, Seg2::Line { a: Vec2::ZERO, b: Vec2::new(0.0, y) }];
            extrude_sheet(&plane, &[lines], 0.0, 20.0).unwrap()
        };
        let a = folded(30.0, 25.0, 0.0);
        for z in [20.0, -20.0, 10.0, 15.0, 25.0] {
            let b = folded(-28.0, -22.0, z);
            let sheet = stitch(&[&a, &b], 1e-3).unwrap();
            let overlap = (20.0 - z.abs()).max(0.0);
            for t in [1.0, 2.0] {
                let straight = 20.0 * 105.0 * t;
                for (d, symmetric, want) in [
                    (t, false, straight - 40.0 * t * t),
                    (-t, false, straight + (40.0 - 2.0 * overlap) * t * t),
                    (t, true, straight - overlap * t * t),
                ] {
                    let case = format!("z={z}, thickness={d}, symmetric={symmetric}");
                    let wall = thicken(&sheet, d, symmetric).unwrap_or_else(|e| panic!("{case}: {e}"));
                    let got = measure(&wall).unwrap().volume;
                    assert!(rel(got, want) < 1e-9, "{case}: {got} vs {want}");
                    assert!(wall.validity().is_empty(), "{case}: {:?}", wall.validity());
                    let joined = z.abs() <= 20.0 && (symmetric || d < 0.0);
                    assert_eq!(wall.material_region_count(), if joined { 1 } else { 2 }, "{case}");
                }
            }
        }
    }

    /// Three faces of a box meeting at a corner (sharp edges), thickened out by 1: each face's
    /// offset extended until the offsets meet, as CAD thickens across a convex sharp edge: three
    /// slabs, a 1 × 1 × 10 block along each sharp edge and a unit cube at the corner, 3·100 + 3·10 + 1 = 331 = 11³ − 10³; a closed solid that every check accepts.
    /// Into the inside corner, and half each way, the same with the offsets trimmed where they
    /// cross.
    #[test]
    fn thicken_a_box_corner_across_its_sharp_edges() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let corner = copy_faces(&b, &[Vec3::new(5.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0)]).unwrap();
        assert!(corner.is_surface() && corner.face_count() == 3);
        let t = thicken(&corner, 1.0, false).unwrap();
        assert!(!t.is_surface());
        let want = 300.0 + 30.0 + 1.0;
        let v = measure(&t).unwrap().volume;
        assert!(rel(v, want) < 1e-9, "{v} vs {want}");
        assert!(t.validity().is_empty(), "{:?}", t.validity());
        // Into the inside corner the offsets are trimmed where they meet: 10³ − 9³; half each way,
        // 10.5³ − 9.5³.
        for (t, symmetric, want) in [(-1.0, false, 1000.0 - 729.0), (1.0, true, 10.5f64.det_powi(3) - 9.5f64.det_powi(3))] {
            let t = thicken(&corner, t, symmetric).unwrap();
            let v = measure(&t).unwrap().volume;
            assert!(rel(v, want) < 1e-9 && t.validity().is_empty(), "{v} vs {want}");
        }
    }

    /// A half circle of radius 5 extruded 10 as a sheet on each origin plane, thickened by 1, 2
    /// and 4 out, in and half each way: a half tube between radii r0 and r1, π/2·(r1² − r0²)·10,
    /// closed by a half ring at each end and a strip along each side (6 faces, 12 edges, 8
    /// vertices), that every check accepts. The end rings lie square to the extrusion whatever
    /// axis it runs along (#13348: off the XY plane the rings went onto planes through the axis).
    #[test]
    fn thicken_a_half_tube_on_every_origin_plane() {
        use std::f64::consts::PI;
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI }];
        for (name, plane) in [("XY", Plane::XY), ("YZ", Plane::YZ), ("XZ", Plane::XZ)] {
            let sheet = extrude_sheet(&plane, std::slice::from_ref(&arc), 0.0, 10.0).unwrap();
            for t in [1.0, 2.0, 4.0] {
                for (thickness, symmetric, r0, r1) in [(t, false, 5.0, 5.0 + t), (-t, false, 5.0 - t, 5.0), (t, true, 5.0 - t / 2.0, 5.0 + t / 2.0)] {
                    let what = format!("{name}, {thickness} mm, symmetric {symmetric}");
                    let b = thicken(&sheet, thickness, symmetric).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(!b.is_surface() && b.shell_count() == 1, "{what}");
                    assert_eq!((b.face_count(), b.edge_count(), b.vertex_count()), (6, 12, 8), "{what}");
                    assert!(b.validity().is_empty(), "{what}: {:?}", b.validity());
                    let (v, want) = (measure(&b).unwrap().volume, PI / 2.0 * (r1 * r1 - r0 * r0) * 10.0);
                    assert!(rel(v, want) < 1e-9, "{what}: {v} vs {want}");
                    // The four flat faces: the rings square to the extrusion at 0 and 10 along it,
                    // the strips in the sketch's x axis' plane through the axis.
                    let n = plane.normal().normalized().unwrap();
                    let mut rings = Vec::new();
                    let mut strips = 0;
                    for f in (0..b.face_count()).filter_map(|i| b.planar_face(i)) {
                        let m = f.normal().normalized().unwrap();
                        if (m.dot(n).abs() - 1.0).abs() < 1e-9 {
                            rings.push(f.origin.dot(n));
                        } else {
                            assert!(
                                (m.dot(plane.y).abs() - 1.0).abs() < 1e-9 && f.origin.dot(plane.y).abs() < 1e-9,
                                "{what}: a strip off the axis plane: {f:?}"
                            );
                            strips += 1;
                        }
                    }
                    rings.sort_by(f64::total_cmp);
                    assert!(
                        rings.len() == 2 && rings[0].abs() < 1e-9 && (rings[1] - 10.0).abs() < 1e-9 && strips == 2,
                        "{what}: rings at {rings:?}, {strips} strips"
                    );
                }
            }
        }
    }

    /// A flat patch whose outline has a half circle: the 10 x 10 square with a half disc of radius 5
    /// on its top side (the arc from (10, 10) over (5, 15) to (0, 10)). Thickened 2 (and half each
    /// way), the solid is the prism of that outline, not of the chord polygon the arc spans.
    /// Area A = 100 + 12.5 pi; volume = 2 A = 278.5398; centre of mass y = (100 * 5 + 12.5 pi *
    /// (10 + 4 * 5 / (3 pi))) / A = 7.0082; surface = 2 A + 2 * (30 + 5 pi) = 369.9557 (two caps and
    /// the walls, perimeter 30 + 5 pi); six faces (two caps, three line walls, one arc wall).
    #[test]
    fn thicken_a_patch_with_a_half_circle_edge_keeps_the_arc() {
        use std::f64::consts::PI;
        let (a, b, c) = (Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0));
        let origin = Vec2::new(0.0, 0.0);
        let segs = vec![
            Seg2::Line { a: origin, b: a },
            Seg2::Line { a, b },
            Seg2::Arc { center: Vec2::new(5.0, 10.0), radius: 5.0, start: 0.0, sweep: PI },
            Seg2::Line { a: c, b: origin },
        ];
        let patch = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }).unwrap();
        let area = 100.0 + 12.5 * PI;
        let cy = (100.0 * 5.0 + 12.5 * PI * (10.0 + 20.0 / (3.0 * PI))) / area;
        for (symmetric, z0, z1) in [(true, -1.0, 1.0), (false, 0.0, 2.0)] {
            let what = format!("symmetric {symmetric}");
            let t = thicken(&patch, 2.0, symmetric).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(t.face_count(), 6, "{what}");
            assert!(t.validity().is_empty(), "{what}: {:?}", t.validity());
            let m = measure(&t).unwrap();
            assert!(rel(m.volume, 2.0 * area) < 1e-9, "{what}: volume {} vs {}", m.volume, 2.0 * area);
            assert!(rel(m.area, 2.0 * area + 2.0 * (30.0 + 5.0 * PI)) < 1e-9, "{what}: area {}", m.area);
            assert!((m.centroid.y - cy).abs() < 1e-6 && (m.centroid.z - 0.5 * (z0 + z1)).abs() < 1e-9, "{what}: {:?}", m.centroid);
            assert!(
                (m.bbox.max.y - 15.0).abs() < 1e-6 && (m.bbox.min.z - z0).abs() < 1e-9 && (m.bbox.max.z - z1).abs() < 1e-9,
                "{what}: {:?}",
                m.bbox
            );
        }
    }

    /// A half-disc sector: radius 5, the arc of sweep pi from (5, 0) over (0, 5) to (-5, 0), closed by
    /// the diameter through the centre. Area A = 12.5 pi = 39.2699. Thickened by t (one side, either
    /// way, or half each way) the solid is the prism of the sector, volume t * A: 2 A = 78.5398 for 2
    /// and 1e-3 A = 0.0392699 for 1e-3. Each variant is that volume or refused in words, never a
    /// different volume reported valid.
    #[test]
    fn thicken_a_half_disc_sector_is_its_prism_or_refused() {
        use std::f64::consts::PI;
        let segs = vec![
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-5.0, 0.0), b: Vec2::new(5.0, 0.0) },
        ];
        let patch = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }).unwrap();
        let area = 12.5 * PI;
        for (t, symmetric) in [(2.0, true), (2.0, false), (-2.0, false), (1e-3, true)] {
            let what = format!("thickness {t} symmetric {symmetric}");
            match thicken(&patch, t, symmetric) {
                Err(e) => assert!(!e.to_string().is_empty(), "{what}: refused without words"),
                Ok(body) => {
                    assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
                    let m = measure(&body).unwrap();
                    assert!(rel(m.volume, t.abs() * area) < 1e-9, "{what}: volume {} vs {}", m.volume, t.abs() * area);
                }
            }
        }
    }

    /// A saddle B-spline patch thickened by 1.5 holds the volume its offsets sweep: by Steiner,
    /// the offset's area is quadratic in the distance, so Simpson's rule over sampled offsets
    /// (Offset Surface at 0, ¾ and 1.5) is exact.
    #[test]
    fn thicken_a_bspline_patch_by_its_sampled_offsets() {
        let b = box_solid(Vec3::new(-14.0, -14.0, 0.0), Vec3::new(14.0, 14.0, 20.0)).unwrap();
        let tool = crate::cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let cup = crate::boolean(&b, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
        let rim = [Vec3::new(14.0, 0.0, z(14.0)), Vec3::new(0.0, 14.0, z(0.0)), Vec3::new(-14.0, 0.0, z(-14.0)), Vec3::new(0.0, -14.0, z(0.0))];
        let cover = patch_edges(&cup, &rim).unwrap();
        let t = 1.5;
        let area = |d: f64| measure(&crate::offset_surface(&cover, &[0], d, 0.01).unwrap()).unwrap().area;
        let want = t / 6.0 * (area(0.0) + 4.0 * area(t / 2.0) + area(t));
        let v = measure(&thicken(&cover, t, false).unwrap()).unwrap().volume;
        assert!(rel(v, want) < 2e-3, "{v} vs {want}"); // (measured on meshes)
    }

    /// A cone frustum's side (radii 10 and 5, 10 high) thickened out by 1: a cone has no Gaussian
    /// curvature, so its offset's area grows linearly and the volume is t·π·L·(r1 + r2 + t·cos β),
    /// L the slant length and β the angle between the normal and the radius (cos β = 10/L).
    #[test]
    fn thicken_a_cone_frustum_side() {
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(5.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let frustum = crate::revolve(&xz, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 2.0 * std::f64::consts::PI).unwrap().remove(0);
        // The side comes in several pieces round the axis: picked all the way round.
        let round: Vec<Vec3> =
            (0..8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_4).map(|a| Vec3::new(7.5 * a.det_cos(), 7.5 * a.det_sin(), 5.0)).collect();
        let side = copy_faces(&frustum, &round).unwrap();
        let l = 125f64.sqrt();
        assert!(rel(measure(&side).unwrap().area, std::f64::consts::PI * 15.0 * l) < 2e-3, "the whole side");
        let v = measure(&thicken(&side, 1.0, false).unwrap()).unwrap().volume;
        let want = std::f64::consts::PI * l * (15.0 + 10.0 / l);
        assert!(rel(v, want) < 3e-3, "{v} vs {want}"); // (measured on meshes)
    }

    #[test]
    fn patch_and_thicken_a_square() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        assert!(s.is_surface());
        let t = thicken(&s, 2.0, false).unwrap();
        assert!(!t.is_surface());
        assert!(rel(measure(&t).unwrap().volume, 200.0) < 1e-9);
        let t = thicken(&s, 2.0, true).unwrap();
        let m = measure(&t).unwrap();
        assert!(rel(m.volume, 200.0) < 1e-9 && (m.bbox.min.z + 1.0).abs() < 1e-9, "{:?}", m.bbox);
    }

    #[test]
    fn thicken_a_cylinder_side_and_a_box_top() {
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        // The side of the cylinder cut in half at x = 0, offset outward by 1: half of a ring.
        let halves = crate::split_by_plane(&c, &Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap()).unwrap();
        let cut = halves.into_iter().find(|b| measure(b).unwrap().bbox.min.x > -1e-6).unwrap();
        // (It comes in pieces round the axis: picked all the way round.)
        let round: Vec<Vec3> = (-4..=4).map(|k| f64::from(k) * 0.35).map(|a| Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), 10.0)).collect();
        let half = copy_faces(&cut, &round).unwrap();
        assert!(rel(measure(&half).unwrap().area, std::f64::consts::PI * 10.0 * 20.0) < 1e-3, "the half side");
        let v = measure(&thicken(&half, 1.0, false).unwrap()).unwrap().volume;
        let want = std::f64::consts::PI * (121.0 - 100.0) / 2.0 * 20.0;
        assert!(rel(v, want) < 3e-4, "{v} vs {want}"); // (measured on meshes)
        // The whole side (one face, closed round its seam): the whole ring, inward.
        let side = copy_faces(&c, &[Vec3::new(7.0, 7.0, 10.0)]).unwrap();
        assert_eq!(side.face_count(), 1);
        let v = measure(&thicken(&side, -1.0, false).unwrap()).unwrap().volume;
        let want = std::f64::consts::PI * (100.0 - 81.0) * 20.0;
        assert!(rel(v, want) < 3e-4, "{v} vs {want}"); // (measured on meshes)
        // Two faces meeting at a sharp edge: two slabs and, the offsets extended until they
        // meet, the 1 × 1 × 10 block along the edge: 2·100 + 10.
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let two = copy_faces(&b, &[Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0)]).unwrap();
        let v = measure(&thicken(&two, 1.0, false).unwrap()).unwrap().volume;
        assert!(rel(v, 210.0) < 1e-9, "{v}");
    }

    #[test]
    fn thicken_a_sphere_patch_across_its_faces_seam() {
        thicken_a_sphere_patch_across_its_seam(52.5);
    }

    /// The face of the cap below, R 50 (#23077 found it refused the same way).
    #[test]
    fn thicken_a_sphere_patch_across_the_seam_of_the_face_below() {
        thicken_a_sphere_patch_across_its_seam(50.0);
    }

    #[test]
    fn stitch_six_faces_into_a_box_and_patch_a_hole() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pts = [
            Vec3::new(5.0, 10.0, 0.0),
            Vec3::new(5.0, 10.0, 30.0),
            Vec3::new(0.0, 10.0, 15.0),
            Vec3::new(10.0, 10.0, 15.0),
            Vec3::new(5.0, 0.0, 15.0),
            Vec3::new(5.0, 20.0, 15.0),
        ];
        let parts: Vec<Body> = pts.iter().map(|p| copy_faces(&b, &[*p]).unwrap()).collect();
        let refs: Vec<&Body> = parts.iter().collect();
        let s = stitch(&refs, 0.0).unwrap();
        assert!(!s.is_surface());
        assert!(rel(measure(&s).unwrap().volume, 6000.0) < 1e-9);
        // Five faces leave an open box; patching the top's edges closes it again.
        let open = stitch(&[refs[0], refs[2], refs[3], refs[4], refs[5]], 0.0).unwrap();
        assert!(open.is_surface());
        let lid =
            patch_edges(&open, &[Vec3::new(5.0, 0.0, 30.0), Vec3::new(10.0, 10.0, 30.0), Vec3::new(5.0, 20.0, 30.0), Vec3::new(0.0, 10.0, 30.0)])
                .unwrap();
        let closed = stitch(&[&open, &lid], 0.0).unwrap();
        assert!(!closed.is_surface());
        assert!(rel(measure(&closed).unwrap().volume, 6000.0) < 1e-9);
    }

    #[test]
    fn extend_a_planar_surface() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let e = extend(&s, &[Vec3::new(10.0, 5.0, 0.0)], 5.0).unwrap();
        assert!(rel(measure(&e).unwrap().area, 150.0) < 1e-9);
        let e = extend(&s, &[Vec3::new(10.0, 5.0, 0.0), Vec3::new(5.0, 10.0, 0.0)], 5.0).unwrap();
        assert!(rel(measure(&e).unwrap().area, 225.0) < 1e-9);
        assert!(extend(&s, &[Vec3::new(10.0, 5.0, 0.0)], -1.0).is_err());
    }

    /// A tool that misses the whole surface is `None` from the trim that asks, for callers that
    /// go on with the surface as it is (Surface Extend's up-to cuts read the refusal's words
    /// before, #32938), and the same refusal in the same words from the trim that does not; a
    /// tool that cuts is the same trim from both.
    #[test]
    fn a_trim_tells_a_tool_that_misses_without_its_words() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let keep = [Vec3::new(1.0, 5.0, 0.0)];
        let beside = crate::SplitTool::Plane(Plane::new(Vec3::new(30.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        assert!(crate::surface_trim::trim_keep_if_crossed(&s, &beside, crate::TrimKeep::Regions(&keep)).unwrap().is_none());
        assert_eq!(
            crate::trim_keep(&s, &beside, crate::TrimKeep::Regions(&keep)).unwrap_err(),
            KernelError::Invalid("the tool does not cross the selected faces".into())
        );
        let across = crate::SplitTool::Plane(Plane::new(Vec3::new(3.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let asked = crate::surface_trim::trim_keep_if_crossed(&s, &across, crate::TrimKeep::Regions(&keep)).unwrap().unwrap();
        let plain = crate::trim_keep(&s, &across, crate::TrimKeep::Regions(&keep)).unwrap();
        assert!(rel(measure(&asked).unwrap().area, 30.0) < 1e-9);
        assert!(rel(measure(&plain).unwrap().area, 30.0) < 1e-9);
    }

    #[test]
    fn trim_keeps_one_side() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let pl = Plane::new(Vec3::new(3.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let t = trim(&s, &crate::SplitTool::Plane(pl), Vec3::new(1.0, 5.0, 0.0)).unwrap();
        assert!(rel(measure(&t).unwrap().area, 30.0) < 1e-9);
        let t = trim(&s, &crate::SplitTool::Plane(pl), Vec3::new(8.0, 5.0, 0.0)).unwrap();
        assert!(rel(measure(&t).unwrap().area, 70.0) < 1e-9);
    }
    /// The unit normals at `p` of the faces of `body` that pass through it.
    fn normals_through(body: &Body, p: Vec3) -> Vec<Vec3> {
        (0..body.face_count())
            .filter(|f| body.closest_to_point(&[*f], &[], [p.x, p.y, p.z]).ok().flatten().is_some_and(|c| c.distance < 1e-6))
            .filter_map(|f| body.face_normal_at(f, p).ok().flatten())
            .collect()
    }

    /// A revolved sheet's faces face the side Surface Extrude's do, the curve's direction crossed
    /// with the sketch normal: out of a square profile on every wall, and along a single line the
    /// way it runs. The legacy build keeps each face along its surface's own normal, so two of the
    /// square's walls face into it there.
    #[test]
    fn revolve_sheet_faces_follow_the_curves() {
        use std::f64::consts::FRAC_PI_2;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        // The unit normal of the face of `body` whose surface passes through `p`.
        let normal = |body: &Body, p: Vec3| {
            let found = normals_through(body, p);
            assert_eq!(found.len(), 1, "one face through {p:?}: {found:?}");
            found[0]
        };
        let near = |a: Vec3, b: Vec3| assert!(a.dist(b) < 1e-6, "{a:?} vs {b:?}");
        let sq = Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(2.0, 1.0)]);
        let walls = [
            (Vec3::new(2.0, 0.5, 0.0), Vec3::new(-1.0, 0.0, 0.0)),
            (Vec3::new(3.0, 0.5, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(2.5, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
            (Vec3::new(2.5, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        ];
        for (start, sweep) in [(0.0, FRAC_PI_2), (-FRAC_PI_2 / 2.0, FRAC_PI_2), (0.0, -FRAC_PI_2)] {
            let ring = revolve_sheet(&Plane::XY, std::slice::from_ref(&sq.segs), Vec2::ZERO, Vec2::new(0.0, 1.0), start, sweep).unwrap();
            assert!(ring.is_surface());
            for (p, out) in walls {
                near(normal(&ring, p), out);
            }
        }
        // The legacy build (designs saved before `faced`) keeps the pin's sides: solidcore faced
        // two walls into the square (sc-911 G29, ruling 12-16 'older designs keep their sides').
        let legacy = revolve_sheet_legacy_sides(&Plane::XY, std::slice::from_ref(&sq.segs), Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, FRAC_PI_2).unwrap();
        let inward = walls.iter().filter(|(p, out)| normal(&legacy, *p).dot(*out) < 0.0).count();
        assert_eq!(inward, 2, "the legacy build faces two walls into the square");
        for (a, b, side) in [((3.0, 0.0), (3.0, 1.0), 1.0), ((3.0, 1.0), (3.0, 0.0), -1.0)] {
            let wall = revolve_sheet(&Plane::XY, &[vec![line(a, b)]], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, FRAC_PI_2).unwrap();
            near(normal(&wall, Vec3::new(3.0, 0.5, 0.0)), Vec3::new(side, 0.0, 0.0));
        }
    }

    /// A legacy revolve's full turn faces one way throughout: the way most of its walls would face
    /// on their own, and in a tie the chain's first (APP-163, decision 237: solidcore's sides).
    /// Which side it is shows in the volume thickened by 1, worked out by hand.
    #[test]
    fn a_legacy_revolve_turned_whole_faces_one_way() {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let sheet =
            |segs: Vec<Seg2>, sweep: f64| revolve_sheet_legacy_sides(&Plane::XY, &[segs], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, sweep).unwrap();
        // A flat ring on its own, whichever way it is drawn: a full turn faces it against the way
        // a partial one does.
        for (sweep, up) in [(TAU, -1.0), (-TAU, 1.0), (FRAC_PI_2, 1.0), (-FRAC_PI_2, -1.0)] {
            for ring in [line((5.0, 3.0), (15.0, 3.0)), line((15.0, 3.0), (5.0, 3.0))] {
                let n = normals_through(&sheet(vec![ring], sweep), Vec3::new(10.0, 3.0, 0.0));
                assert_eq!(n.len(), 1, "sweep {sweep}: {n:?}");
                assert!((n[0].y - up).abs() < 1e-9, "sweep {sweep}: {n:?}");
            }
        }
        let thick = |segs: Vec<Seg2>, sweep: f64, t: f64| {
            let body = thicken(&sheet(segs, sweep), t, false).unwrap();
            measure(&body).unwrap().volume
        };
        let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-6 * want, "{what}: {got}, by hand {want}");
        // The ring 5 to 15 at height 3 and the tube from its rim up to 9: one wall each, so the
        // first of the chain decides. Outside is under the ring and round the tube.
        let outside = PI * (15.0 * 15.0 - 5.0 * 5.0) + PI * (16.0 * 16.0 - 15.0 * 15.0) * 7.0;
        let inside = PI * (14.0 * 14.0 - 5.0 * 5.0) + PI * (15.0 * 15.0 - 14.0 * 14.0) * 6.0;
        let ring_first = || vec![line((5.0, 3.0), (15.0, 3.0)), line((15.0, 3.0), (15.0, 9.0))];
        let tube_first = || vec![line((15.0, 9.0), (15.0, 3.0)), line((15.0, 3.0), (5.0, 3.0))];
        near(thick(ring_first(), TAU, 1.0), outside, "ring first");
        near(thick(ring_first(), TAU, -1.0), inside, "ring first, the other way");
        near(thick(ring_first(), -TAU, 1.0), inside, "ring first, turned back");
        near(thick(ring_first(), -TAU, -1.0), outside, "ring first, turned back, the other way");
        near(thick(tube_first(), TAU, 1.0), outside, "tube first");
        near(thick(tube_first(), -TAU, 1.0), outside, "tube first, turned back");
        // Walls count, not their area: two low tubes, 3 and 30 round, outvote the wide ring between.
        let low = || vec![line((3.0, 0.0), (3.0, 4.0)), line((3.0, 4.0), (30.0, 4.0)), line((30.0, 4.0), (30.0, 8.0))];
        let want = PI * (4.0 * 4.0 - 3.0 * 3.0) * 3.0 + PI * (31.0 * 31.0 - 3.0 * 3.0) + PI * (31.0 * 31.0 - 30.0 * 30.0) * 4.0;
        near(thick(low(), TAU, 1.0), want, "two tubes and a ring");
        near(thick(low(), -TAU, 1.0), want, "two tubes and a ring, turned back");
    }

    /// Free-form walls in the vote of a legacy revolve's full turn (APP-163): one each, by the way
    /// the curve runs and turns.
    #[test]
    fn a_legacy_revolve_counts_its_free_form_walls() {
        use std::f64::consts::TAU;
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let bow = Seg2::Cubic { p0: p(9.0, 0.0), p1: p(11.0, 3.0), p2: p(8.0, 6.0), p3: p(12.0, 9.0) };
        let up = |segs: Vec<Seg2>, sweep: f64| {
            let sheet = revolve_sheet_legacy_sides(&Plane::XY, &[segs], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, sweep).unwrap();
            let n = normals_through(&sheet, Vec3::new(6.0, 0.0, 0.0));
            assert_eq!(n.len(), 1, "{n:?}");
            n[0].y
        };
        let ring = line(p(4.0, 0.0), p(9.0, 0.0));
        // Spline and ring: a tie, the ring first. With a tube on top both others outvote the
        // spline, or it and the ring the tube, as it is turned.
        let tube = line(p(12.0, 9.0), p(12.0, 14.0));
        assert!((up(vec![ring, bow], TAU) + 1.0).abs() < 1e-9);
        assert!((up(vec![ring, bow], -TAU) - 1.0).abs() < 1e-9);
        assert!((up(vec![ring, bow, tube], TAU) + 1.0).abs() < 1e-9);
        assert!((up(vec![ring, bow, tube], -TAU) + 1.0).abs() < 1e-9);
        // Drawn the other way the spline faces the other way too: with the ring, not against it,
        // and so also against a tube under it.
        let post = line(p(4.0, 0.0), p(4.0, -5.0));
        let back = Seg2::Cubic { p0: p(12.0, 9.0), p1: p(8.0, 6.0), p2: p(11.0, 3.0), p3: p(9.0, 0.0) };
        assert!((up(vec![back, line(p(9.0, 0.0), p(4.0, 0.0))], TAU) + 1.0).abs() < 1e-9);
        assert!((up(vec![back, line(p(9.0, 0.0), p(4.0, 0.0)), post], -TAU) - 1.0).abs() < 1e-9);
    }

    /// A quarter turn of a square profile, its faces facing out of it, trimmed and split by the
    /// plane through the axis halfway round: each wall left keeps facing out (#13640, #19447).
    /// Some of its faces are turned over in the record (`forward: false`), which the kernel
    /// refused before #13640 (the faces numbered unlike the record).
    #[test]
    fn a_revolved_profile_trims_and_splits_with_its_walls_facing_out() {
        use std::f64::consts::FRAC_PI_8;
        let sq = Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(2.0, 1.0)]);
        let ring =
            revolve_sheet(&Plane::XY, std::slice::from_ref(&sq.segs), Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, std::f64::consts::FRAC_PI_2).unwrap();
        // the turn runs from +x towards +z or -z about +y
        let s = if measure(&ring).unwrap().bbox.max.z > 1.0 { 1.0 } else { -1.0 };
        let radial = |a: f64| Vec3::new(a.det_cos(), 0.0, s * a.det_sin());
        // a point on each wall at angle a round the turn, with the way it faces out of the square
        let walls = |a: f64| {
            [
                (radial(a) * 2.0 + Vec3::Y * 0.5, radial(a) * -1.0),
                (radial(a) * 3.0 + Vec3::Y * 0.5, radial(a)),
                (radial(a) * 2.5, Vec3::new(0.0, -1.0, 0.0)),
                (radial(a) * 2.5 + Vec3::Y, Vec3::Y),
            ]
        };
        let normal = |body: &Body, p: Vec3| {
            let found = normals_through(body, p);
            // after the split, a wall's two pieces share its surface: they must face alike
            let first = *found.first().unwrap_or_else(|| panic!("no face through {p:?}"));
            assert!(found.iter().all(|n| n.dist(first) < 1e-9), "faces through {p:?} disagree: {found:?}");
            first
        };
        let faces_out = |body: &Body, a: f64| {
            for (p, out) in walls(a) {
                let n = normal(body, p);
                assert!(n.dist(out) < 1e-6, "at {p:?}: {n:?} vs {out:?}");
            }
        };
        faces_out(&ring, FRAC_PI_8);
        let halfway = Plane::new(Vec3::ZERO, Vec3::Y, radial(2.0 * FRAC_PI_8)).unwrap();
        let tool = crate::SplitTool::Plane(halfway);
        let kept = trim(&ring, &tool, walls(FRAC_PI_8)[1].0).unwrap();
        assert_eq!(kept.face_count(), 4);
        faces_out(&kept, FRAC_PI_8);
        let all: Vec<usize> = (0..ring.face_count()).collect();
        let split = crate::split_faces(&ring, &all, &tool).unwrap();
        assert_eq!(split.face_count(), 8);
        faces_out(&split, FRAC_PI_8);
        faces_out(&split, 3.0 * FRAC_PI_8);
    }

    /// A lofted sheet's walls face the side Surface Extrude's would at the first section: a cone
    /// between two circles faces out from its axis, in either section order and with a circle
    /// drawn either way round, as a solid loft's faces do; a strip between two lines faces its
    /// first line's direction crossed with the sketch normal. The legacy build faces the cone in.
    #[test]
    fn loft_sheet_faces_follow_the_first_section() {
        use std::f64::consts::TAU;
        let at = |z: f64| Plane::XY.offset(z);
        let circle = |r: f64, sweep: f64| vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep }];
        // The unit normal of the face of `body` whose surface passes through `p`.
        let normal = |body: &Body, p: Vec3| {
            let found = normals_through(body, p);
            assert_eq!(found.len(), 1, "one face through {p:?}: {found:?}");
            found[0]
        };
        // On the cone from radius 10 at z = 0 to radius 6 at z = 20, its outward normal.
        let (p, out) = (Vec3::new(0.0, 7.6923, 11.5385), Vec3::new(0.0, 5.0, 1.0).normalized().unwrap());
        let on_cone = Vec3::new(0.0, 10.0 - 4.0 * p.z / 20.0, p.z);
        for (a, b) in [((0.0, 10.0, TAU), (20.0, 6.0, TAU)), ((20.0, 6.0, TAU), (0.0, 10.0, TAU)), ((0.0, 10.0, -TAU), (20.0, 6.0, -TAU))] {
            let cone = loft_sheet(&[(at(a.0), circle(a.1, a.2)), (at(b.0), circle(b.1, b.2))]).unwrap();
            let n = normal(&cone, on_cone);
            assert!(n.dot(out) > 0.999, "{a:?} to {b:?}: {n:?}");
        }
        // The legacy build (designs saved before `faced`) keeps the pin's inward cone (sc-911 G29).
        let legacy =
            loft_sheet_with_rails_legacy_sides(&[(at(0.0), circle(10.0, TAU)), (at(20.0), circle(6.0, TAU))], &[], &[], crate::RailFit::Scale)
                .unwrap();
        assert!(normal(&legacy, on_cone).dot(out) < -0.999);
        let line = |a: f64, b: f64| Seg2::Line { a: Vec2::new(a, 0.0), b: Vec2::new(b, 0.0) };
        for (first, side) in [(line(0.0, 10.0), -1.0), (line(10.0, 0.0), 1.0)] {
            let strip = loft_sheet(&[(at(0.0), vec![first]), (at(5.0), vec![line(0.0, 10.0)])]).unwrap();
            let n = normal(&strip, Vec3::new(5.0, 0.0, 2.5));
            assert!((n.y - side).abs() < 1e-9, "{first:?}: {n:?}");
        }
    }

    /// A legacy loft between closed outlines takes each counter-clockwise about its plane's
    /// normal, whichever way it was drawn (APP-163, decision 237): with the normal along the way
    /// the loft runs it faces in, against it out. Rectangles 20 x 10 and 12 x 6, 20 apart, on z.
    #[test]
    fn a_legacy_loft_of_closed_outlines_faces_by_their_plane_and_not_by_how_they_were_drawn() {
        use solidcraft_values::Loop2;
        let up = |z: f64| Plane::XY.offset(z);
        // The same planes with x and y changed over, so that their normal is -z.
        let down = |z: f64| Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::Y, y: Vec3::X };
        for (turned, side) in [(false, 1.0), (true, -1.0)] {
            for (clockwise, height) in [(false, 20.0), (true, 20.0), (false, -20.0), (true, -20.0)] {
                let rect = |a: f64, z: f64| {
                    let (w, h) = if turned { (a / 2.0, a) } else { (a, a / 2.0) };
                    let mut corners = [(-w, -h), (w, -h), (w, h), (-w, h)].map(|(x, y)| Vec2::new(x, y));
                    if clockwise {
                        corners.reverse();
                    }
                    (if turned { down(z) } else { up(z) }, Loop2::polygon(&corners).segs)
                };
                let sheet = loft_sheet_with_rails_legacy_sides(&[rect(10.0, 0.0), rect(6.0, height)], &[], &[], crate::RailFit::Scale).unwrap();
                // Halfway up, the wall on the y = -4 side; inwards is +y there.
                let through = normals_through(&sheet, Vec3::new(0.0, -4.0, height / 2.0));
                assert_eq!(through.len(), 1, "one wall there: {through:?}");
                let n = through[0];
                assert!(n.y * side > 0.99, "turned {turned}, clockwise {clockwise}, to {height}: {n:?}");
            }
        }
    }

    /// A sheet lofted through three open sections of two cubics each, meeting tangent at x = 5
    /// at a height and with handles that change from one plane to the next, is one sheet: its
    /// two walls share the seam between them (#14048, where each column was skinned on its own
    /// and the walls ended up to 0.33 mm apart, with an edge of their own each). Split Body by
    /// either wall then cuts a box it crosses into two closed bodies, each the box's five faces
    /// it reaches and the two walls' pieces, whose volumes add up to the box.
    #[test]
    fn loft_sheet_walls_through_three_sections_share_their_seam() {
        let at = |z: f64| Plane::XY.offset(z);
        // y at the ends and at the join, the join's handles to the left and to the right
        let chain = |ends: f64, join: f64, left: f64, right: f64| {
            let p = Vec2::new;
            vec![
                Seg2::Cubic { p0: p(0.0, ends), p1: p(2.0, ends), p2: p(5.0 - left, join), p3: p(5.0, join) },
                Seg2::Cubic { p0: p(5.0, join), p1: p(5.0 + right, join), p2: p(8.0, ends), p3: p(10.0, ends) },
            ]
        };
        let sheet =
            loft_sheet(&[(at(0.0), chain(0.0, 0.0, 1.0, 1.0)), (at(5.0), chain(1.0, 6.0, 3.0, 0.5)), (at(10.0), chain(0.0, 2.0, 0.5, 2.5))]).unwrap();
        assert_eq!((sheet.face_count(), sheet.edge_count(), sheet.vertex_count()), (2, 7, 6), "the walls share one seam");
        assert_eq!(sheet.open_edge_count().unwrap(), 6, "free edges: the sheet's rim only");
        let bx = crate::box_solid(Vec3::new(1.0, -5.0, 1.0), Vec3::new(9.0, 10.0, 9.0)).unwrap();
        for face in 0..2 {
            let parts = crate::split_body(&bx, &crate::SplitTool::Face { body: &sheet, face }).unwrap();
            let got: Vec<_> = parts.iter().map(|b| (!b.is_surface(), b.face_count(), b.lumps().unwrap().len())).collect();
            assert_eq!(got, vec![(true, 7, 1); 2], "split by wall {face}");
            let v: f64 = parts.iter().map(|b| measure(b).unwrap().volume).sum();
            assert!(rel(v, 8.0 * 15.0 * 8.0) < 1e-9, "split by wall {face}: {v}");
        }
    }

    /// A small round patch of a sphere shell's face, cut by a cylinder about a radial line,
    /// thickened by 0.03 (#23077: across the face's seam the wall merge's topology test left
    /// an offset face on a surface turned the whole way round under its old domain, and the
    /// export refused its trims as off the spline's knot range). The cap: polar angles 0 to
    /// 0.5 between radii `outer` − 1 and `outer`, revolved a whole turn about Z, so its seam
    /// lies in the XZ plane at x > 0. The patch: the outer face within a = 2.655 of the radial
    /// line at polar angle 0.25, in the seam's plane (two faces, across the seam) and turned 1
    /// rad about Z (one face, off it). The same case thickened out is a kernel case
    /// (`shell/23077-thicken-sphere-patch-across-its-seam*`); this one goes through
    /// SolidCraft's export, where the refusal was met.
    ///
    /// Thicken offsets the face along its normals, radially, and closes its sides along them:
    /// thickened from radius R0 to R1 the slab is the cone of half angle α (sin α = a/R, the
    /// patch's rim) between them, 2π(1 − cos α)(R1³ − R0³)/3, with R0, R1 = R, R + t out and
    /// R ∓ t/2 half each way. Inside the rim, the slab within r < a of the line is
    /// 2π/3·[ρ³ − (ρ² − r²)^(3/2)] from R0 to R1, wherever the seam runs (the issue's off-seam
    /// slices, 0.178217758, 0.411164981 and 0.060449535 between radii 0, 1.375, 2.5 and 2.625
    /// on the R 52.5 face, are these).
    ///
    /// The bound, from the input's tolerance τ (the patch's largest edge tolerance), never the
    /// result's: the measure integrates to 10⁻⁸ relative. A rim within τ of both the sphere
    /// and the cylinder r (normals at 90° − α_r, sin α_r = r/R) lies at most
    /// τ(1 + sin α_r)/cos α_r from the exact circle along the sphere; the walls carry it out
    /// radially, by at most R1/R, and the walls are at most 2πr·t·R1/R across, so the volume
    /// moves by at most 2πr·t·(R1/R)²·τ(1 + sin α_r)/cos α_r. The result's own edge
    /// tolerances stay within τ·R1/R, the offset of the input's.
    fn thicken_a_sphere_patch_across_its_seam(outer: f64) {
        use crate::profiles::{ProfileCurve, revolve_curves};
        use std::f64::consts::{PI, TAU};
        let (a, t, top, inner) = (2.655, 0.03, 0.5f64, outer - 1.0);
        let arc = |r: f64| ProfileCurve::Arc { center: [0.0; 3], axis: [0.0, 1.0, 0.0], reference: [0.0, 0.0, 1.0], radius: r, start: 0.0, end: top };
        let at = |r: f64| [r * top.det_sin(), 0.0, r * top.det_cos()];
        // 1 − (1 − x)^(3/2) without cancellation.
        let shell = |x: f64| -(1.5 * (-x).det_ln_1p()).det_exp_m1();
        let tau = |b: &Body| (0..b.edge_count()).filter_map(|e| b.edge_tolerance(e)).fold(b.tolerance(), f64::max);
        let profile = [
            ProfileCurve::Line { start: [0.0, 0.0, inner], end: [0.0, 0.0, outer] },
            arc(outer),
            ProfileCurve::Line { start: at(outer), end: at(inner) },
            arc(inner),
        ];
        let cap = revolve_curves(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, false, None).unwrap();
        let face = (0..cap.face_count())
            .find(|f| measure(&crate::offset_surface(&cap, &[*f], 0.0, 0.01).unwrap()).unwrap().bbox.max.z > outer - 0.1)
            .unwrap();
        let sheet = crate::offset_surface(&cap, &[face], 0.0, 0.01).unwrap();
        // The slab from R0 to R1 (its cone, and within r of the line), and the bound above.
        let cone = |r0: f64, r1: f64| {
            let s = a / outer;
            2.0 * PI * s * s / (1.0 + (1.0 - s * s).sqrt()) * (r1.det_powi(3) - r0.det_powi(3)) / 3.0
        };
        let within =
            |r: f64, r0: f64, r1: f64| 2.0 * PI / 3.0 * (r1.det_powi(3) * shell((r / r1).det_powi(2)) - r0.det_powi(3) * shell((r / r0).det_powi(2)));
        let bound = |v: f64, r: f64, r1: f64, tau: f64| {
            let s = r / outer;
            1e-8 * v + 2.0 * PI * r * t * (r1 / outer).det_powi(2) * tau * (1.0 + s) / (1.0 - s * s).sqrt()
        };
        // scx keeps no seam inside the patch (the disc needs none), so across the seam it is one
        // face and one edge too, not solidcore's two halves; the volumes below hold either way.
        for (turn, counts, what) in [(0.0f64, [1, 1, 3, 3, 2], "across the seam"), (1.0, [1, 1, 3, 3, 2], "off the seam")] {
            let what = format!("R {outer}, {what}");
            let dir = Vec3::new(0.25f64.det_sin() * turn.det_cos(), 0.25f64.det_sin() * turn.det_sin(), 0.25f64.det_cos());
            let tube = |r: f64| cylinder(dir * (outer - 20.0), dir, r, 40.0).unwrap();
            let patch = crate::boolean(&sheet, &tube(a), crate::BoolOp::Intersect).unwrap().unwrap();
            assert_eq!([patch.face_count(), patch.edge_count()], [counts[0], counts[1]], "{what}: the patch");
            let tau0 = tau(&patch);
            eprintln!("{what}: τ = {tau0}");
            let mut sides = vec![(t, false, outer, outer + t)];
            if turn == 0.0 {
                sides.push((t, true, outer - t / 2.0, outer + t / 2.0));
            }
            for (thickness, symmetric, r0, r1) in sides {
                let what = format!("{what}, symmetric {symmetric}");
                let slab = thicken(&patch, thickness, symmetric).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(!slab.is_surface() && slab.validity().is_empty(), "{what}: {:?}", slab.validity());
                assert_eq!([slab.face_count(), slab.edge_count(), slab.vertex_count()], [counts[2], counts[3], counts[4]], "{what}");
                assert!(tau(&slab) <= tau0 * r1 / outer, "{what}: the slab's tolerance {} past {tau0}", tau(&slab));
                let (v, want) = (measure(&slab).unwrap().volume, cone(r0, r1));
                let room = bound(want, a, r1, tau0);
                eprintln!("{what}: {v} vs {want}: off by {:e}, bound {room:e}", (v - want).abs());
                assert!((v - want).abs() <= room, "{what}: {v} vs {want}");
                if symmetric || turn != 0.0 {
                    continue;
                }
                // The slab across the seam, cut within 1.375, 2.5 and 2.625 of the line.
                for r in [1.375, 2.5, 2.625] {
                    let core = crate::boolean(&slab, &tube(r), crate::BoolOp::Intersect).unwrap().unwrap();
                    assert!(core.validity().is_empty(), "{what}, within {r}: {:?}", core.validity());
                    let (v, want) = (measure(&core).unwrap().volume, within(r, r0, r1));
                    let room = bound(want, r, r1, tau0);
                    eprintln!("{what}, within {r}: {v} vs {want}: off by {:e}, bound {room:e}", (v - want).abs());
                    assert!((v - want).abs() <= room, "{what}, within {r}: {v} vs {want}");
                }
            }
        }
    }
}

#[cfg(test)]
mod requested_tolerance_tests {
    use super::*;
    use crate::{box_solid, measure};

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    /// Main's #30637 test: a lid lifted by `gap` leaves four pairs of rim edges unless the
    /// requested tolerance spans that gap: closed topology is [6, 12, 8], open is [6, 16, 12].
    #[test]
    fn a_lifted_cube_lid_sews_only_within_the_requested_tolerance() {
        for gap in [1e-5, 2e-5, 5e-5] {
            let cube = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
            let points = [
                Vec3::new(0.5, 0.5, 0.0),
                Vec3::new(0.5, 0.5, 1.0),
                Vec3::new(0.5, 0.0, 0.5),
                Vec3::new(0.5, 1.0, 0.5),
                Vec3::new(0.0, 0.5, 0.5),
                Vec3::new(1.0, 0.5, 0.5),
            ];
            let faces: Vec<Body> = points
                .iter()
                .enumerate()
                .map(|(i, point)| {
                    let face = copy_faces(&cube, &[*point]).unwrap();
                    if i == 1 { crate::transform(&face, Vec3::new(0.0, 0.0, gap), Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0).unwrap() } else { face }
                })
                .collect();
            let refs: Vec<&Body> = faces.iter().collect();
            for tolerance in [1e-4, 1e-6, 1e-9] {
                let sewn = stitch_at_requested_tolerance(&refs, tolerance).unwrap();
                let joins = gap < tolerance;
                assert_eq!(!sewn.is_surface(), joins, "gap {gap}, tolerance {tolerance}");
                assert_eq!(
                    [sewn.face_count(), sewn.edge_count(), sewn.vertex_count()],
                    if joins { [6, 12, 8] } else { [6, 16, 12] },
                    "gap {gap}, tolerance {tolerance}"
                );
            }
        }
    }

    /// The faces a seam runs across (#32434). The box x -10..10, y -5..5, z -10..0. A sheet in
    /// y = 0 (x -15..15, z -15..5) cuts its top, bottom and both ends and misses its front and back:
    /// the four faces it cuts, joined round the ring, are taken from a pick on the top (the
    /// faces' box is the box's). A sheet in x = 0 exactly as wide as the box (y -5..5, z -5..5)
    /// cuts the top alone, its sides lying on the front and back without cutting them: `None`.
    #[test]
    fn faces_crossed_from_takes_the_faces_a_seam_runs_across() {
        let bx = box_solid(Vec3::new(-10.0, -5.0, -10.0), Vec3::new(10.0, 5.0, 0.0)).unwrap();
        let top = Vec3::new(0.0, 3.5, 0.0);
        let slab = box_solid(Vec3::new(-15.0, -1.0, -15.0), Vec3::new(15.0, 0.0, 5.0)).unwrap();
        let ring = face_sheet(&slab, nearest_face(&slab, Vec3::new(0.0, 0.0, -5.0)).unwrap()).unwrap();
        let taken = faces_crossed_from(&bx, &ring, top, Vec3::new(0.0, 0.0, 3.0), false, ShortSides::Every).unwrap().expect("four faces").0;
        assert!(taken.is_surface() && taken.face_count() == 4, "{}", taken.face_count());
        // Test change (port): main reads `outline_bounds`, exact there for planes; the port's is
        // grown by each entity's accuracy, so the exact box is read.
        let b = taken.exact_bounds().unwrap();
        let near = |a: Vec3, w: Vec3| a.dist(w) < 1e-9;
        assert!(near(b.min, Vec3::new(-10.0, -5.0, -10.0)) && near(b.max, Vec3::new(10.0, 5.0, 0.0)), "{b:?}");
        let wall = box_solid(Vec3::new(-1.0, -5.0, -5.0), Vec3::new(0.0, 5.0, 5.0)).unwrap();
        let wall = face_sheet(&wall, nearest_face(&wall, Vec3::new(0.0, 0.0, 0.0)).unwrap()).unwrap();
        assert!(faces_crossed_from(&bx, &wall, top, Vec3::new(0.0, 0.0, 4.0), false, ShortSides::Every).unwrap().is_none());
        // Nor with `extend`, which it does not need.
        assert!(faces_crossed_from(&bx, &wall, top, Vec3::new(0.0, 0.0, 4.0), true, ShortSides::Every).unwrap().is_none());
    }

    /// A sheet that stops 3 above the top of a box split in two at y = 0 crosses neither half as
    /// it stands; extended to the top it ends on both, and both are taken (the top's 20 × 10 =
    /// 200), but not the front and back, which its sides (as wide as the box) end on.
    #[test]
    fn faces_crossed_from_extends_a_sheet_that_stops_short() {
        let bx = box_solid(Vec3::new(-10.0, -5.0, -10.0), Vec3::new(10.0, 5.0, 0.0)).unwrap();
        let across = crate::splitface::SplitTool::Plane(Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap());
        let bx = crate::split_faces(&bx, &[nearest_face(&bx, Vec3::ZERO).unwrap()], &across).unwrap();
        let wall = box_solid(Vec3::new(-1.0, -5.0, 3.0), Vec3::new(0.0, 5.0, 8.0)).unwrap();
        let wall = face_sheet(&wall, nearest_face(&wall, Vec3::new(0.0, 0.0, 5.0)).unwrap()).unwrap();
        let pick = Vec3::new(5.0, -3.0, 0.0);
        assert!(faces_crossed_from(&bx, &wall, pick, Vec3::new(0.0, 0.0, 4.0), false, ShortSides::Every).unwrap().is_none());
        let taken =
            faces_crossed_from(&bx, &wall, pick, Vec3::new(0.0, 0.0, 4.0), true, ShortSides::Every).unwrap().expect("both halves of the top").0;
        assert_eq!(taken.face_count(), 2);
        let area = crate::measure(&taken).unwrap().area;
        assert!((area - 200.0).abs() < 1e-9, "{area}");
    }

    /// An arch (radius 5 about z = 1, y −4…4, from (5, 1) over the top through 185°) that stops
    /// short of the top of a box at both its feet, the one at x < 0 nearer (#36215). The top is
    /// split into a front strip (y −4…0) under both feet and a back split at x = 0, a half under
    /// each. Extended, both feet come down, so all three faces (the top's 16 × 8 = 128) are
    /// crossed, picked on the strip or on the half under either foot. Picked on a top split at
    /// x = 0 alone, only the picked half has a cut in it: `None`.
    #[test]
    fn faces_crossed_from_takes_the_faces_under_both_feet_of_an_arch() {
        let bx = box_solid(Vec3::new(-8.0, -4.0, -10.0), Vec3::new(8.0, 4.0, 0.0)).unwrap();
        let split = |b: &Body, at: Vec3, plane: Plane| {
            crate::split_faces(b, &[nearest_face(b, at).unwrap()], &crate::splitface::SplitTool::Plane(plane)).unwrap()
        };
        let across_y = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let across_x = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 1.0), radius: 5.0, start: 0.0, sweep: 185.0_f64.to_radians() }];
        let arch = extrude_sheet(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[arc], -4.0, 4.0).unwrap();
        let top = Vec3::new(0.0, -1.0, 6.0);
        let strip = split(&bx, Vec3::ZERO, across_y);
        let three = split(&strip, Vec3::new(1.0, 2.0, 0.0), across_x);
        for pick in [Vec3::new(0.0, -2.0, 0.0), Vec3::new(-2.0, 2.0, 0.0), Vec3::new(2.0, 2.0, 0.0)] {
            let (taken, further) = faces_crossed_from(&three, &arch, pick, top, true, ShortSides::Every).unwrap().expect("the faces under both feet");
            assert!((further.unwrap().at.unwrap() - Vec3::new(5.0, 0.0, 1.0)).len() < 1e-9, "the foot at x > 0");
            assert_eq!(taken.face_count(), 3, "{pick:?}");
            let area = crate::measure(&taken).unwrap().area;
            assert!((area - 128.0).abs() < 1e-9, "{pick:?}: {area}");
        }
        // The nearest side alone (x < 0): the strip and the half behind it under that foot, 64 + 32.
        let (near, further) =
            faces_crossed_from(&three, &arch, Vec3::new(0.0, -2.0, 0.0), top, true, ShortSides::Nearest).unwrap().expect("two faces");
        assert_eq!(further, None);
        assert_eq!(near.face_count(), 2);
        assert!((crate::measure(&near).unwrap().area - 96.0).abs() < 1e-9);
        let halves = split(&bx, Vec3::ZERO, across_x);
        assert!(faces_crossed_from(&halves, &arch, Vec3::new(-2.0, 1.0, 0.0), top, true, ShortSides::Every).unwrap().is_none());
    }

    /// An arch whose nearer end comes down beside the box, and can't be brought down together with
    /// the farther one (#36215): radius 5 about z = 4, y −4…4, from −50° over the top to 150°, over a
    /// box x −20…2 with its top z = 0 split at y = 0. The −50° end comes down at x = 3, the other at
    /// x = −3, and one extension of both would wrap past a full turn. The farther end alone crosses
    /// both halves of the top (22 × 8 = 176), and it is the side told, at (−5 cos 30°, 0, 6.5).
    #[test]
    fn faces_crossed_from_takes_the_faces_under_the_far_end_where_the_near_one_cant_come_down_too() {
        let bx = box_solid(Vec3::new(-20.0, -4.0, -10.0), Vec3::new(2.0, 4.0, 0.0)).unwrap();
        let across = crate::splitface::SplitTool::Plane(Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap());
        let bx = crate::split_faces(&bx, &[nearest_face(&bx, Vec3::ZERO).unwrap()], &across).unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 4.0), radius: 5.0, start: -50.0_f64.to_radians(), sweep: 200.0_f64.to_radians() }];
        let arch = extrude_sheet(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[arc], -4.0, 4.0).unwrap();
        for y in [-2.0, 2.0] {
            let (pick, top) = (Vec3::new(0.0, y, 0.0), Vec3::new(0.0, -1.0, 9.0));
            let (taken, further) = faces_crossed_from(&bx, &arch, pick, top, true, ShortSides::Every).unwrap().expect("both halves of the top");
            assert_eq!(taken.face_count(), 2, "{y}");
            assert!((crate::measure(&taken).unwrap().area - 176.0).abs() < 1e-9, "{y}");
            assert!((further.unwrap().at.unwrap() - Vec3::new(-2.5 * 3.0_f64.sqrt(), 0.0, 6.5)).len() < 1e-9, "{y}");
        }
    }

    /// A wall 1 high standing 1 in from the path (from (-1, 0, 0) to (-1, 0, 1)) swept along 20 up
    /// y, a right-angle corner and a half turn of radius 4 about (0, 16) bending on to the left
    /// (#42844). Before the corner it is cut 1 tan 45° short of it: 19. Round the arc it runs on a
    /// circle of radius 3 about (0, 16), which stands 4 sin 45° behind the plane halving the
    /// corner (normal (-1, 1)/√2): the wall is past that plane from a = asin(4 sin 45° / 3) - π/4
    /// = 0.44556 round the arc to π - π/4 - asin(4 sin 45° / 3) = 1.12524, and behind it again
    /// from there on, far from the corner, where the cut keeps it: 19 + 3 (π - a). Then the path
    /// the other way round, from the end of the arc, the wall on YZ there 1 toward the centre.
    #[test]
    fn a_sweep_corner_keeps_the_walls_that_cross_its_plane_again_further_on() {
        use crate::PathSeg;
        use solidcraft_math::det::DetMath;
        use std::f64::consts::{FRAC_PI_4, PI};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let wall = |a: Vec2, b: Vec2| vec![vec![Seg2::Line { a, b }]];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let round = PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 16.0), axis: Vec3::Z, angle: PI };
        let a = (4.0 * FRAC_PI_4.det_sin() / 3.0).det_asin() - FRAC_PI_4;
        let want = 19.0 + 3.0 * (PI - a);
        let swept = sweep_sheet(&Plane::XZ, &wall(Vec2::new(-1.0, 0.0), Vec2::new(-1.0, -1.0)), &[up, round]).unwrap();
        let got = measure(&swept).unwrap().area;
        assert!(rel(got, want) < 1e-6, "{got} vs {want}");
        let side = Plane { origin: at(0.0, 12.0), ..Plane::YZ };
        let swept = sweep_sheet(&side, &wall(Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0)), &[round.reversed(), up.reversed()]).unwrap();
        let got = measure(&swept).unwrap().area;
        assert!(rel(got, want) < 1e-6, "{got} vs {want}");
    }

    /// A circle of radius 1 swept along 20 up y, a right-angle corner and a half turn about
    /// (0, 20 - r) bending on to the left (#42844). The arc's centre stands r sin 45° behind the
    /// plane halving the corner, so the arc comes at most r (1 - sin 45°) past it, an eighth of a
    /// turn on. With r = 3 that is 0.8787, and the circle's inside stays behind the plane round the
    /// whole arc: no cut on the plane parts the walls beside the corner from those further on, and
    /// the sweep is refused where the path turns back, at (0, 17) + 3 (-1, 1)/√2. With r = 3.5
    /// (1.0251) and 4 (1.1716) the whole circle comes past the plane, and each point of it, d in
    /// from the path (d = cos φ), runs on a circle of radius r - d: before the corner 20 - d
    /// long, carried on past it -d where d < 0, and round the arc (r - d) π less, where d > 0,
    /// (r - d) (asin(r sin 45° / (r - d)) - π/4) before it comes past the plane. The area is that
    /// summed over the circle.
    #[test]
    fn a_sweep_corner_into_an_arc_that_turns_back_before_the_circle_is_past_its_plane_is_refused() {
        use crate::PathSeg;
        use solidcraft_math::det::DetMath;
        use std::f64::consts::{FRAC_PI_4, PI, TAU};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let circle = vec![vec![Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: TAU }]];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let round = |r: f64| PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 20.0 - r), axis: Vec3::Z, angle: PI };
        let err = sweep_sheet(&Plane::XZ, &circle, &[up, round(3.0)]).unwrap_err().to_string();
        assert!(err.contains("(0.000, 20.000, 0.000) the path turns back at (-2.121, 19.121, 0.000)"), "{err}");
        for r in [3.5, 4.0] {
            let n = 100_000;
            let want: f64 = (0..n)
                .map(|i| {
                    let d = (TAU * (f64::from(i) + 0.5) / f64::from(n)).det_cos();
                    let arc = if d > 0.0 { PI - ((r * FRAC_PI_4.det_sin() / (r - d)).det_asin() - FRAC_PI_4) } else { PI };
                    (20.0 - d + (-d).max(0.0) + (r - d) * arc) * TAU / f64::from(n)
                })
                .sum();
            let got = measure(&sweep_sheet(&Plane::XZ, &circle, &[up, round(r)]).unwrap()).unwrap().area;
            assert!(rel(got, want) < 1e-6, "{r}: {got} vs {want}");
        }
    }

    /// A profile of one parabola on XZ, square to the path, reaching in from it (along -x) as far
    /// as `1 - 4 (t - 65/128)²` (controls -0.031494140625, 1.999755859375, 0.031005859375): 1 at
    /// its farthest, between two of 65 samples of it, which reach only 0.999755859375. Swept along
    /// 20 up y, a right-angle corner and a half turn of radius r = 3.413796788256595 bending on to
    /// the left, which comes r (1 - sin 45°) = 0.9998779296875 past the plane halving the corner:
    /// the profile's farthest point stays 1.22e-4 behind that plane, and the sweep is refused.
    #[test]
    fn a_free_form_profile_at_a_corner_is_measured_to_its_farthest_point() {
        use crate::PathSeg;
        use std::f64::consts::PI;
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let parabola = vec![vec![Seg2::Conic {
            a: Vec2::new(0.031_494_140_625, 0.0),
            apex: Vec2::new(-1.999_755_859_375, -0.5),
            b: Vec2::new(-0.031_005_859_375, -1.0),
            w: 1.0,
        }]];
        let r = 3.413_796_788_256_595;
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let round = PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 20.0 - r), axis: Vec3::Z, angle: PI };
        let err = sweep_sheet(&Plane::XZ, &parabola, &[up, round]).unwrap_err().to_string();
        assert!(err.contains("the path turns back"), "{err}");
    }

    /// A circle of radius 1 on XZ swept along 20 up y, a right-angle corner, 10 along x, a half
    /// turn of radius 10 and 6 back: the path runs on past the plane halving the corner, and
    /// only the walls at the corner are cut there. Each run's tube is 2π × 1 × its length (the
    /// mitre's cut averages out to the centre line, and a half torus is 2π × its tube radius ×
    /// its centre line by Pappus): 2π × (20 + 10 + 10π + 6). Then the path the other way round,
    /// from the end of the 6, with the circle on YZ there.
    #[test]
    fn a_sweep_corner_trims_only_the_walls_beside_it() {
        use crate::PathSeg;
        use std::f64::consts::{PI, TAU};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let circle = |center: Vec2| vec![Seg2::Arc { center, radius: 1.0, start: 0.0, sweep: TAU }];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let over = PathSeg::Line { a: at(0.0, 20.0), b: at(10.0, 20.0) };
        let round = PathSeg::Arc { a: at(10.0, 20.0), center: at(10.0, 10.0), axis: -Vec3::Z, angle: PI };
        let last = PathSeg::Line { a: at(10.0, 0.0), b: at(4.0, 0.0) };
        let area = |plane: &Plane, center: Vec2, path: &[PathSeg]| {
            let swept = sweep_sheet(plane, std::slice::from_ref(&circle(center)), path).unwrap();
            assert!(swept.is_surface());
            measure(&swept).unwrap().area
        };
        let want = TAU * (36.0 + 10.0 * PI);
        let got = area(&Plane::XZ, Vec2::ZERO, &[up, over, round, last]);
        assert!(rel(got, want) < 2e-3, "{got} vs {want}");
        let turned = [last.reversed(), round.reversed(), over.reversed(), up.reversed()];
        let side = Plane { origin: at(4.0, 0.0), ..Plane::YZ };
        let got = area(&side, Vec2::ZERO, &turned);
        assert!(rel(got, want) < 2e-3, "{got} vs {want}");
    }
}
