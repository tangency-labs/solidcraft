//! The minimum distance between two bodies, on their exact faces and edges.
//!
//! The display meshes find where the bodies come nearest and prune pairs that are far apart:
//! the meshes lie within their chord tolerance of the faces, so a mesh distance bounds the exact
//! one from both sides. The answer itself comes from the exact geometry. Near the nearest mesh
//! points, each body offers the face there and the edges of that face that pass close by; the
//! points are moved in turn to the nearest point of one feature from the other (alternating
//! projection) until they settle, on analytic surfaces in closed form, on other surfaces through
//! the record's point inversion ([`ExactSurface::project`]) and on curves by a bracketed search of
//! the record curve's own points. A point that settles off its face (past the
//! face's boundary) is dropped: the face's edges, offered too, then carry the minimum.
//!
//! Two features a small gap apart and curved apart (a rod beside a rod, or along a plate) hardly
//! turn the points towards each other in a round, so the rounds run out first. Where both features
//! are known in closed form, such a pair is also measured from the [`Core`] of one (a cylinder's
//! axis), where the gap is no longer small, and by a search along an edge (a pin's rim in a
//! countersink) or along a face's axis ([`along_spine`]). Every pair kept is of two points on the
//! bodies, so a pair found this way can only bring the answer closer to the minimum. The answer is
//! exact where no two features tried may come nearer: not where the rounds between two ran out while
//! the gap was closing towards less, and nothing else found where those come nearest.

use solidcraft_geom::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use cad_geom::facing::{Core, Spine, nearest_to_balls, same_way_round};
use cad_geom::least::{left_to_fall, nearest_on_curve};
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep::Curve;
use solidcraft_geom::mesh_distance::{MeshClosest, TriangleSet};
use solidcraft_geom::{Aabb3, Mesh};

use crate::api::BackendError;
use crate::api::body_values::{BodyGap, Penetration};
use crate::body::{Body, PointClass};
use crate::surface_kind::{FaceSurface, surface_of};
use crate::{KernelError, Result, guard};

pub use solidcraft_kernel_api::body_values::BodyDistance;

/// A body made ready for distance queries: its mesh's triangles under a hierarchy, and its faces
/// and edges initialized lazily as individual exact queries need them. Share one between the
/// queries that involve its body.
pub struct DistanceShape<'a> {
    body: &'a Body,
    mesh: &'a Mesh,
    /// Optional column-major rigid transform mapping `mesh` into `body`'s world frame (`None`:
    /// identity), so placed occurrences share one definition mesh without cloning it.
    mesh_transform: Option<[[f64; 4]; 4]>,
    /// Read only once built, so shapes of one mesh where it stands may share it.
    set: Arc<TriangleSet>,
    chord: f64,
    faces: OnceLock<Vec<OnceLock<Option<ExactSurface>>>>,
    edges: OnceLock<Vec<OnceLock<Option<(ExactCurve, [f64; 2])>>>>,
    surfaces: OnceLock<Vec<OnceLock<Option<FaceSurface>>>>,
}

/// Most face pairs near the nearest mesh points whose exact distance is worked out.
const MAX_FACE_PAIRS: usize = 128;
/// Most projection rounds for one pair of features.
const MAX_ROUNDS: usize = 400;
/// Most projection rounds between a feature and the other's [`Core`]. A feature curved no wider
/// than the bodies turns by at most a thousandth of what is left each round from a plane's core,
/// and is there after one or two from the others, when their axes are parallel.
const CORE_ROUNDS: usize = 32;
/// How far behind a plane its [`Core`] lies, in sizes of the larger body.
const PLANE_CORE_SIZES: f64 = 1e3;
/// Places along an edge or a [`Spine`] the distance to the other feature is read at, to find each dip.
const SPINE_SAMPLES: u32 = 32;
/// Gaps that differ by less than this, in sizes of the larger body, are one gap.
const SAME_GAP: f64 = 1e-9;

/// Column-major 4x4 affine point transform.
fn apply_point(m: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
        m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
        m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
    )
}

impl<'a> DistanceShape<'a> {
    /// `mesh` is `body`'s mesh, within `chord` (mm) of its faces.
    pub fn new(body: &'a Body, mesh: &'a Mesh, chord: f64) -> DistanceShape<'a> {
        Self::with_triangle_set(body, mesh, None, TriangleSet::new(mesh), chord)
    }

    /// Creates a [`DistanceShape`] from a prebuilt [`TriangleSet`] (for example one built fallibly
    /// in world coordinates from a shared definition mesh and rigid placement `mesh_transform`).
    /// Does not touch `body.record()` until an exact face or edge query runs.
    pub fn with_triangle_set(
        body: &'a Body,
        mesh: &'a Mesh,
        mesh_transform: Option<[[f64; 4]; 4]>,
        set: TriangleSet,
        chord: f64,
    ) -> DistanceShape<'a> {
        Self::with_shared_triangle_set(body, mesh, mesh_transform, Arc::new(set), chord)
    }

    /// [`DistanceShape::with_triangle_set`] with a set another shape may hold too: one built
    /// before from the same mesh and placement, so it is not built again.
    pub fn with_shared_triangle_set(
        body: &'a Body,
        mesh: &'a Mesh,
        mesh_transform: Option<[[f64; 4]; 4]>,
        set: Arc<TriangleSet>,
        chord: f64,
    ) -> DistanceShape<'a> {
        let chord = if chord.is_finite() && chord > 0.0 { chord } else { 0.0 };
        DistanceShape { body, mesh, mesh_transform, set, chord, faces: OnceLock::new(), edges: OnceLock::new(), surfaces: OnceLock::new() }
    }

    /// The box around the body: its mesh's, grown by the chord tolerance.
    pub fn bounds(&self) -> Aabb3 {
        self.set.bounds().inflated(self.chord)
    }

    /// The uninflated box around the mesh's finite triangles in world space.
    pub fn mesh_bounds(&self) -> Aabb3 {
        self.set.bounds()
    }

    /// Rough heap footprint of this shape's triangle hierarchy and lazy evaluator tables in bytes.
    pub fn estimated_bytes(&self) -> usize {
        let face_slots = self.faces.get().map_or(0, |v| v.capacity().saturating_mul(std::mem::size_of::<OnceLock<Option<ExactSurface>>>()));
        let edge_slots = self.edges.get().map_or(0, |v| v.capacity().saturating_mul(std::mem::size_of::<OnceLock<Option<(ExactCurve, [f64; 2])>>>()));
        let surf_slots = self.surfaces.get().map_or(0, |v| v.capacity().saturating_mul(std::mem::size_of::<OnceLock<Option<FaceSurface>>>()));
        self.set.estimated_bytes().saturating_add(face_slots).saturating_add(edge_slots).saturating_add(surf_slots)
    }

    /// How far the mesh may lie from the faces (mm).
    pub fn chord(&self) -> f64 {
        self.chord
    }

    /// The nearest points of the two meshes, if they come within `limit`.
    pub fn mesh_closest(&self, other: &DistanceShape, limit: f64) -> Option<MeshClosest> {
        self.set.closest(&other.set, limit)
    }

    fn face_eval(&self, face: usize) -> Option<&ExactSurface> {
        let slots = self.faces.get_or_init(|| (0..self.body.face_count()).map(|_| OnceLock::new()).collect());
        slots.get(face)?.get_or_init(|| self.body.record().faces.get(face).and_then(|f| ExactSurface::new(f.parameters()).ok())).as_ref()
    }

    fn edge_eval(&self, edge: usize) -> Option<&(ExactCurve, [f64; 2])> {
        let slots = self.edges.get_or_init(|| (0..self.body.edge_count()).map(|_| OnceLock::new()).collect());
        slots
            .get(edge)?
            .get_or_init(|| self.body.record().edges.get(edge).and_then(|e| ExactCurve::read(e.parameters()).ok().map(|c| (c, e.interval))))
            .as_ref()
    }

    fn surface(&self, face: usize) -> Option<FaceSurface> {
        let slots = self.surfaces.get_or_init(|| (0..self.body.face_count()).map(|_| OnceLock::new()).collect());
        *slots.get(face)?.get_or_init(|| surface_of(self.body.record(), face))
    }

    /// Whether feature `f` is a face in a plane.
    fn is_plane(&self, f: Feature) -> bool {
        matches!(f, Feature::Face(i) if matches!(self.surface(i), Some(FaceSurface::Plane { .. })))
    }

    /// A projected point belongs to a face only when its distance to the trimmed face is
    /// within rounding tolerance. The kernel query respects the outer loop and every hole;
    /// nearby display triangles cannot establish membership at a concave corner.
    fn on_face(&self, face: u32, p: Vec3) -> Result<bool> {
        let form = self.body.ops_body().ok_or_else(|| crate::KernelError::Failed("body distance: exact face query unavailable".into()))?;
        let (body, order) = &*form;
        let distances = body
            .face_distances(order, face as usize, &[[p.x, p.y, p.z]])
            .map_err(|e| crate::KernelError::Failed(format!("body distance: trimmed face: {e}")))?;
        let tiny = (1e-9 * self.body.size().max(1.0)).max(self.body.tolerance());
        Ok(distances.first().copied().flatten().is_some_and(|d| d <= tiny))
    }

    /// The features near mesh point `p` on face `face`: the face, and its edges within twice the chord.
    fn features(&self, face: u32, p: Vec3) -> Vec<Feature> {
        let mut out = vec![Feature::Face(face as usize)];
        let reach = 2.0 * self.chord + 1e-9 * self.body.size().max(1.0);
        let edge_count = self.body.edge_count();
        let pt = |v: Vec3| match self.mesh_transform {
            Some(m) => apply_point(&m, v),
            None => v,
        };
        for e in self.mesh.face_edges(face) {
            let Some(line) = self.mesh.edges.get(e) else { continue };
            let near = match line.as_slice() {
                [one] => pt(*one).dist(p),
                _ => line.windows(2).map(|w| p.dist_to_segment(pt(w[0]), pt(w[1]))).fold(f64::INFINITY, f64::min),
            };
            if near <= reach && e < edge_count {
                out.push(Feature::Edge(e));
            }
        }
        out
    }

    /// The point of `f` nearest `p`, with the parameter hint for the next call.
    fn project(&self, f: Feature, p: Vec3, hint: &mut Hint) -> Option<Vec3> {
        match f {
            Feature::Face(i) => {
                if let Some(q) = self.surface(i).and_then(|s| s.nearest(p)) {
                    return Some(q);
                }
                let s = self.face_eval(i)?;
                let uv = s.project(p, hint.uv, f64::INFINITY).or_else(|| s.project(p, None, f64::INFINITY))?;
                hint.uv = Some(uv);
                s.point(uv).filter(|q| q.is_finite())
            }
            Feature::Edge(i) => self.edge_nearest(i, p, hint).map(|(q, _)| q),
        }
    }

    /// The point of edge `i` nearest `p`, with the edge's direction there ([`nearest_on_curve`], from
    /// the last call's if there was one), on the record curve's own points.
    fn edge_nearest(&self, i: usize, p: Vec3, hint: &mut Hint) -> Option<(Vec3, Vec3)> {
        let (c, [t0, t1]) = self.edge_eval(i)?;
        let (t0, t1) = (*t0, *t1);
        let closed_within = 1e-9 * self.body.size().max(1.0);
        let t = nearest_on_curve(&|t| c.point(t), [t0, t1], p, SPINE_SAMPLES, hint.t, closed_within)?;
        hint.t = Some(t);
        let q = c.point(t)?;
        let h = (t1 - t0) * 1e-6;
        let dir = match c.derivs(t) {
            Some((_, d)) => d,
            None => c.point((t + h).min(t1))? - c.point((t - h).max(t0))?,
        };
        q.is_finite().then_some((q, dir))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Feature {
    Face(usize),
    Edge(usize),
}

/// The cores of feature `f` of `s`, `reach` being the larger body's size: none for a cone, a
/// spline or an edge that is not a circle, and one on each side for a plane. A circular edge's is
/// its centre, the nearest of it to what faces it in its own plane.
fn cores_of(s: &DistanceShape, f: Feature, reach: f64) -> [Option<Core>; 2] {
    let surface = match f {
        Feature::Face(i) => s.surface(i),
        Feature::Edge(i) => {
            let center = s.body.record().edges.get(i).and_then(|e| match &e.curve {
                Curve::Circle { frame, .. } => Some(Core::Point(Vec3::from(frame.origin))),
                _ => None,
            });
            return [center, None];
        }
    };
    match surface {
        Some(FaceSurface::Plane { normal, point }) => {
            let back = normal * (PLANE_CORE_SIZES * reach);
            [Some(Core::Plane { point: point - back, normal }), Some(Core::Plane { point: point + back, normal })]
        }
        Some(FaceSurface::Cylinder { origin, axis, .. }) => [Some(Core::Line { origin, axis }), None],
        Some(FaceSurface::Sphere { center, .. }) => [Some(Core::Point(center)), None],
        Some(FaceSurface::Torus { center, axis, major, .. }) => [Some(Core::Ring { center, axis, radius: major }), None],
        Some(FaceSurface::Cone { .. }) | None => [None, None],
    }
}

#[derive(Clone, Copy, Default)]
struct Hint {
    uv: Option<[f64; 2]>,
    t: Option<f64>,
}

/// A point on a feature of each of two bodies, and how far apart they are.
#[derive(Clone, Copy, Debug)]
struct Pair {
    distance: f64,
    on_a: Vec3,
    on_b: Vec3,
    /// Whether the features come no nearer round here: `false` where a search ran out on the way.
    least: bool,
}

impl Pair {
    fn new(on_a: Vec3, on_b: Vec3, least: bool) -> Option<Pair> {
        let distance = on_a.dist(on_b);
        distance.is_finite().then_some(Pair { distance, on_a, on_b, least })
    }

    /// The same points with the bodies' places exchanged.
    fn swapped(self) -> Pair {
        Pair { on_a: self.on_b, on_b: self.on_a, ..self }
    }
}

/// Two features' nearest points as the rounds leave them.
#[derive(Clone, Copy)]
struct Settled {
    pair: Pair,
    /// Whether the points came to rest before the rounds ran out.
    rested: bool,
    /// What the gap was closing towards, going by the rounds: its own where it came to rest or
    /// closed no more, and where it wasn't slowing down, less by its last quarter's fall.
    towards: f64,
}

/// Settle a pair of points on features `fa` of `a` and `fb` of `b`, starting from `pb` on `b`.
fn settle(a: &DistanceShape, fa: Feature, b: &DistanceShape, fb: Feature, pb: Vec3) -> Option<Settled> {
    let (mut ha, mut hb) = (Hint::default(), Hint::default());
    let size = a.body.size().max(b.body.size()).max(1.0);
    let scale = size.max(pb.len());
    let mut q = b.project(fb, pb, &mut hb)?;
    let mut p = a.project(fa, q, &mut ha)?;
    let mut moved = f64::INFINITY;
    let mut gaps = [f64::INFINITY; 3];
    for round in 1..=MAX_ROUNDS {
        let q2 = b.project(fb, p, &mut hb)?;
        let p2 = a.project(fa, q2, &mut ha)?;
        moved = p2.dist(p).max(q2.dist(q));
        p = p2;
        q = q2;
        if moved <= 1e-12 * scale {
            break;
        }
        // Halfway, after three quarters of the rounds and after the last.
        if round * 2 >= MAX_ROUNDS && round % (MAX_ROUNDS / 4) == 0 {
            gaps = [gaps[1], gaps[2], p.dist(q)];
        }
    }
    // Far from the origin `scale` stops the rounds at a step that is not yet small for the bodies.
    let rested = moved <= 1e-12 * size;
    // A step no larger than the coordinates' rounding is none.
    let still = rested || moved <= 64.0 * f64::EPSILON * scale;
    let left = if still { 0.0 } else { left_to_fall(gaps, 1e-12 * size).unwrap_or((gaps[1] - gaps[2]).max(0.0)) };
    let pair = Pair::new(p, q, still)?;
    Some(Settled { pair, rested, towards: pair.distance - left })
}

/// Whether feature `f` of `s` is known in closed form: an analytic surface, or a line, a circle or
/// an ellipse. A spline edge is most often fitted to the curve two faces meet in, and lies off
/// both within its tolerance. The rounds stop by such an edge wherever they run out, but a search
/// for its nearest point finds the deepest place of the fit, and gives the bodies less than
/// their gap by it (a tube coped round another: 1e-6).
fn closed_form(s: &DistanceShape, f: Feature) -> bool {
    match f {
        Feature::Face(i) => s.surface(i).is_some(),
        Feature::Edge(i) => {
            s.body.record().edges.get(i).is_some_and(|e| matches!(e.curve, Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. }))
        }
    }
}

/// The pairs of points on features `fa` of `a` and `fb` of `b` found from the features' cores, for
/// a pair `slow` whose rounds ran out: none unless both are known in [`closed_form`]. Where one
/// lies on the other side of the faces from `slow`, the faces cross between the two, and the
/// crossing is given too. With them come those along an edge, or along a face's axis where no core
/// gave the least ([`along_spine`]).
fn settle_from_cores(a: &DistanceShape, fa: Feature, b: &DistanceShape, fb: Feature, slow: Pair) -> Vec<Pair> {
    if !closed_form(a, fa) || !closed_form(b, fb) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pair in from_cores_of_b(a, fa, b, fb, slow.on_b).into_iter().chain(from_cores_of_b(b, fb, a, fa, slow.on_a).into_iter().map(Pair::swapped)) {
        out.extend(crossing(a, fa, b, fb, slow, pair));
        out.push(pair);
    }
    if matches!((fa, fb), (Feature::Face(_), Feature::Face(_))) && out.iter().any(|pair| pair.least) {
        return out;
    }
    out.extend(along_spine(a, fa, b, fb));
    out
}

/// Where one of the features comes nearest the other along an edge, or along the axis or the ring of
/// a turned face ([`Spine`]), a pair for each such place: none where neither is either.
///
/// The gap is there a function of one parameter, so each dip of it is closed in on from both sides
/// ([`nearest_to_balls`]). The rounds have no such hold: a rim of radius `r` that stands `o` to one
/// side in a countersink turns by about `o / r` of what is left each round, and the point of the
/// countersink nearest the rim's centre, its [`Core`], may be far from both.
fn along_spine(a: &DistanceShape, fa: Feature, b: &DistanceShape, fb: Feature) -> Vec<Pair> {
    let of_b = || nearest_along((b, fb), (a, fa)).into_iter().map(Pair::swapped).collect::<Vec<_>>();
    // An edge first: it is all on its body, where a face's nearest point may lie past its boundary.
    if matches!((fa, fb), (Feature::Face(_), Feature::Edge(_))) {
        return of_b();
    }
    let along = nearest_along((a, fa), (b, fb));
    if along.is_empty() { of_b() } else { along }
}

/// The balls face `i` of `s` is the outside of, as far along its axis as the face goes.
fn spine_of(s: &DistanceShape, i: usize) -> Option<Spine> {
    let surface = s.surface(i)?;
    // The face lies between its parameters' corners. A corner without a normal is at the apex.
    let corners = |apex: Vec3| {
        let at = s.body.with_trimmed_face(i, |face| {
            let [[u0, u1], [v0, v1]] = face.uv_bounds();
            [[u0, v0], [u1, v0], [u0, v1], [u1, v1]].map(|uv| face.sample(uv).map_or(apex.into(), |at| at.point))
        });
        at.ok().flatten()
    };
    match surface {
        FaceSurface::Cylinder { origin, axis, radius } => Spine::of_cylinder(origin, axis, radius, &corners(origin)?),
        FaceSurface::Cone { apex, axis, half_angle } => Spine::of_cone(apex, axis, half_angle, &corners(apex)?),
        FaceSurface::Torus { center, axis, major, minor } if major > 0.0 => Some(Spine::Ring { center, axis, radius: major, ball: minor }),
        FaceSurface::Plane { .. } | FaceSurface::Sphere { .. } | FaceSurface::Torus { .. } => None,
    }
}

/// The pairs on features `fa` of `a` and `fb` of `b` where `fa` comes nearest `fb`, going along it
/// if it is an edge, or else along its [`Spine`] ([`nearest_to_balls`]). None where it has neither,
/// or where `fb` reaches into one of the spine's balls: they overlap, or `fa` is the hollow side of
/// its surface.
fn nearest_along((a, fa): (&DistanceShape, Feature), (b, fb): (&DistanceShape, Feature)) -> Vec<Pair> {
    // One that only touches a ball may read as this far in.
    let inside = SAME_GAP * a.body.size().max(b.body.size()).max(1.0);
    let facing = |ball: &dyn Fn(f64) -> Option<(Vec3, f64)>, range: [f64; 2]| {
        nearest_to_balls(ball, range, SPINE_SAMPLES, &|p| b.project(fb, p, &mut Hint::default()), inside)
    };
    let on_b = match fa {
        Feature::Edge(i) => a.edge_eval(i).map(|(curve, range)| facing(&|t| curve.point(t).map(|p| (p, 0.0)), *range)),
        Feature::Face(i) => spine_of(a, i).map(|spine| facing(&|t| spine.ball(t), spine.range())),
    };
    on_b.into_iter().flatten().filter_map(|q| Pair::new(a.project(fa, q, &mut Hint::default())?, q, true)).collect()
}

/// The pairs whose point on feature `fa` of `a` is the one nearest a core of feature `fb` of `b`,
/// looked for from `start`, a point on `fb`.
fn from_cores_of_b(a: &DistanceShape, fa: Feature, b: &DistanceShape, fb: Feature, start: Vec3) -> Vec<Pair> {
    let size = a.body.size().max(b.body.size()).max(1.0);
    let flat = |s: &DistanceShape, f: Feature| matches!(f, Feature::Face(i) if matches!(s.surface(i), Some(FaceSurface::Plane { .. })));
    if flat(a, fa) && flat(b, fb) {
        return Vec::new();
    }
    let from = |core: Core| {
        let mut hint = Hint::default();
        let mut p = a.project(fa, core.nearest(start)?, &mut hint)?;
        let mut moved = f64::INFINITY;
        for _ in 0..CORE_ROUNDS {
            let next = a.project(fa, core.nearest(p)?, &mut hint)?;
            moved = next.dist(p);
            p = next;
            if moved <= 1e-10 * size {
                break;
            }
        }
        let q = b.project(fb, p, &mut Hint::default())?;
        // The point nearest a core need not be the one nearest the feature (a countersink's, from the
        // centre of a rim in it): it is where the one nearest the feature's point is the same.
        let stays = a.project(fa, q, &mut hint)?.dist(p) <= SAME_GAP * size;
        Pair::new(p, q, moved <= 1e-10 * size && stays)
    };
    cores_of(b, fb, size).into_iter().flatten().filter_map(from).collect()
}

/// Where the features cross between the pairs `outside` and `inside`, when the bodies lie the
/// other way round at `inside`: the pair halving the way between them comes to.
fn crossing(a: &DistanceShape, fa: Feature, b: &DistanceShape, fb: Feature, outside: Pair, inside: Pair) -> Option<Pair> {
    let gap = outside.on_a - outside.on_b;
    if inside.distance == 0.0 || same_way_round(inside.on_a, inside.on_b, gap) {
        return None;
    }
    let (mut ha, mut hb) = (Hint::default(), Hint::default());
    let (mut lo, mut hi) = (outside.on_b, inside.on_b);
    let mut best = inside;
    for _ in 0..64 {
        let p = a.project(fa, (lo + hi) * 0.5, &mut ha)?;
        let q = b.project(fb, p, &mut hb)?;
        let pair = Pair::new(p, q, true)?;
        if pair.distance < best.distance {
            best = pair;
        }
        if same_way_round(p, q, gap) {
            lo = q;
        } else {
            hi = q;
        }
    }
    Some(best)
}

/// The minimum distance between the bodies of `a` and `b`, when it may be within `limit` (mm;
/// `f64::INFINITY` for any): `None` when the meshes show it is not. Overlapping bodies are not
/// told apart from touching ones here (both give 0 or the distance between their surfaces):
/// an intersection says whether they share volume.
pub fn body_distance(a: &DistanceShape, b: &DistanceShape, limit: f64) -> Result<Option<BodyDistance>> {
    let slack = 2.0 * (a.chord + b.chord);
    let Some(m) = a.mesh_closest(b, if limit.is_finite() { limit + slack } else { f64::INFINITY }) else { return Ok(None) };
    body_distance_from_mesh(a, b, m).map(Some)
}

/// [`body_distance`] once its mesh query has found `m`, for a caller that already holds it: `m`
/// is what `a.mesh_closest(b, limit + 2 * (a.chord() + b.chord()))` returned (`f64::INFINITY`
/// for any limit), so the meshes are not walked again for the nearest pair.
pub fn body_distance_from_mesh(a: &DistanceShape, b: &DistanceShape, m: MeshClosest) -> Result<BodyDistance> {
    distance_from_mesh(a, b, m, Search::WithCores)
}

/// How a pair of features whose projection rounds ran out is measured.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Search {
    /// From the features' cores as well ([`settle_from_cores`]).
    WithCores,
    /// Where the rounds left it: the answer before cores were searched, which tests compare with.
    #[cfg_attr(not(test), allow(dead_code))]
    RoundsOnly,
}

fn distance_from_mesh(a: &DistanceShape, b: &DistanceShape, m: MeshClosest, search: Search) -> Result<BodyDistance> {
    let slack = 2.0 * (a.chord + b.chord);
    let mesh = BodyDistance { distance: m.distance, from: m.a, to: m.b, exact: false };
    if a.body.is_mesh() || b.body.is_mesh() {
        return Ok(mesh);
    }
    // The face pairs near the nearest mesh points, each with its nearest triangle pair.
    let mut seeds: HashMap<(u32, u32), MeshClosest> = HashMap::new();
    a.set.within(&b.set, m.distance + slack, |c| {
        let (Some(fa), Some(fb)) = (a.set.face(c.tri_a), b.set.face(c.tri_b)) else { return };
        let e = seeds.entry((fa, fb)).or_insert(c);
        if c.distance < e.distance {
            *e = c;
        }
    });
    let mut seeds: Vec<((u32, u32), MeshClosest)> = seeds.into_iter().collect();
    seeds.sort_by(|x, y| x.1.distance.total_cmp(&y.1.distance).then(x.0.cmp(&y.0)));
    seeds.truncate(MAX_FACE_PAIRS);
    let size = a.body.size().max(b.body.size()).max(1.0);
    let (contact_tol, same_gap) = (1e-12 * size, SAME_GAP * size);
    let tolerance = a.body.tolerance().max(b.body.tolerance());
    let best = guard("body distance", || {
        let mut best: Option<BodyDistance> = None;
        let mut tried = std::collections::HashSet::new();
        // The least that two features whose nearest points weren't found may still come to.
        let mut nearest_open = f64::INFINITY;
        for ((fa, fb), c) in &seeds {
            for xa in a.features(*fa, c.a) {
                for xb in b.features(*fb, c.b) {
                    if !tried.insert((xa, xb)) {
                        continue;
                    }
                    let Some(Settled { pair: settled, rested, towards }) = settle(a, xa, b, xb, c.b) else { continue };
                    let holds = |s: &DistanceShape, f: Feature, x: Vec3| match f {
                        Feature::Face(i) => s.on_face(i as u32, x),
                        Feature::Edge(_) => Ok(true),
                    };
                    let more = if rested || search == Search::RoundsOnly { Vec::new() } else { settle_from_cores(a, xa, b, xb, settled) };
                    // The least of the two features is known where the rounds gave it, or another search
                    // gave one as near. Two planes come nearest at an edge of one of the faces, and as
                    // their meshes lie in them, that edge is at the nearest mesh points and is tried too.
                    let known = settled.least
                        || (a.is_plane(xa) && b.is_plane(xb))
                        || more.iter().any(|pair| pair.least && pair.distance <= settled.distance + same_gap);
                    if !known && holds(a, xa, settled.on_a)? && holds(b, xb, settled.on_b)? {
                        // Nothing says how near two features in closed form come where no search found
                        // it. A spline is a fit, and is where it is to the bodies' tolerance.
                        let closed = closed_form(a, xa) && closed_form(b, xb);
                        nearest_open = nearest_open.min(if closed { 0.0 } else { towards + tolerance });
                    }
                    for Pair { distance, on_a, on_b, .. } in std::iter::once(settled).chain(more) {
                        // Whether a point is on its face is the dear part: asked only of a nearer pair.
                        if best.is_none_or(|bd| distance < bd.distance) && holds(a, xa, on_a)? && holds(b, xb, on_b)? {
                            best = Some(BodyDistance { distance, from: on_a, to: on_b, exact: true });
                            if distance <= contact_tol {
                                return Ok(best);
                            }
                        }
                    }
                }
            }
        }
        Ok(best.map(|bd| BodyDistance { exact: bd.distance <= nearest_open + same_gap, ..bd }))
    })?;
    // The exact minimum lies within the chords of the mesh's; an answer outside that went astray.
    let chords = a.chord + b.chord + 1e-9 * a.body.size().max(b.body.size()).max(1.0);
    Ok(match best {
        Some(e) if e.distance <= m.distance + chords && e.distance >= m.distance - chords => e,
        _ => mesh,
    })
}

/// Exact point witness proving two closed solids share interior volume, for catching a boolean
/// intersection that falsely returned empty (for example, a rib piercing a curved wall without
/// placing any vertex strictly inside the other solid).
///
/// Every returned point is verified by exact kernel point classification: either an exact vertex
/// or edge point of one solid that classifies strictly [`PointClass::Inside`] the other, or a
/// candidate point that classifies strictly [`PointClass::Inside`] both solids. Touching-only
/// solids never produce a witness.
pub fn overlap_witness(a: &DistanceShape, b: &DistanceShape) -> Result<Option<Vec3>> {
    if a.body.is_mesh() || b.body.is_mesh() || a.body.is_surface() || b.body.is_surface() {
        return Ok(None);
    }
    let box_a = a.body.exact_bounds()?;
    let box_b = b.body.exact_bounds()?;
    let shared = box_a.intersection(&box_b);
    if shared.is_empty() {
        return Ok(None);
    }

    // Pass 1: exact boundary points (vertices and edge samples) of one solid strictly inside the
    // other. Any boundary point of a closed solid strictly away from the other solid's boundary
    // guarantees positive shared 3D volume (never triggered by coplanar/touching faces).
    const MAX_BOUNDARY_SAMPLES: usize = 512;
    const MAX_VERIFY_HITS: usize = 32;
    for (source, other) in [(a, b), (b, a)] {
        let samples = boundary_samples_in(source, &shared, MAX_BOUNDARY_SAMPLES);
        if samples.is_empty() {
            continue;
        }
        let classes = other.body.classify_points(&samples)?;
        for (&point, _) in samples.iter().zip(classes).filter(|(_, c)| *c == PointClass::Inside).take(MAX_VERIFY_HITS) {
            if away_from_boundary(point, other.body)? {
                return Ok(Some(point));
            }
        }
    }

    // Pass 2: interior candidates near crossing/touching mesh triangles and in the shared box,
    // requiring strict `Inside` and positive exact boundary distance on BOTH bodies (catches
    // face-interior-only penetrations with zero false positives on touching faces or chord error).
    const MAX_INTERIOR_SAMPLES: usize = 512;
    let candidates = interior_candidates(a, b, &shared, MAX_INTERIOR_SAMPLES);
    if candidates.is_empty() {
        return Ok(None);
    }
    let classes_a = a.body.classify_points(&candidates)?;
    let inside_a: Vec<Vec3> = candidates.into_iter().zip(classes_a).filter_map(|(p, c)| (c == PointClass::Inside).then_some(p)).collect();
    if inside_a.is_empty() {
        return Ok(None);
    }
    let classes_b = b.body.classify_points(&inside_a)?;
    for (point, _) in inside_a.into_iter().zip(classes_b).filter(|(_, c)| *c == PointClass::Inside).take(MAX_VERIFY_HITS) {
        if away_from_boundary(point, a.body)? && away_from_boundary(point, b.body)? {
            return Ok(Some(point));
        }
    }
    Ok(None)
}

/// Whether `p` lies strictly away from `body`'s exact boundary (beyond tolerance), preventing
/// touching-face points whose raw point classification fluctuates near a boundary from being
/// misread as interior overlap witnesses.
fn away_from_boundary(p: Vec3, body: &Body) -> Result<bool> {
    let faces: Vec<usize> = (0..body.face_count()).collect();
    if faces.is_empty() {
        return Ok(false);
    }
    let tol = (body.tolerance() * 4.0).max(body.size() * 1e-7).max(1e-6);
    Ok(point_closest(p, body, Members::Faces(&faces))?.is_some_and(|d| d.distance > tol))
}

/// Exact vertices and exact edge curve samples of `shape` that lie inside `region`.
fn boundary_samples_in(shape: &DistanceShape, region: &Aabb3, cap: usize) -> Vec<Vec3> {
    let record = shape.body.record();
    let mut out = Vec::new();
    for v in &record.vertices {
        if out.len() >= cap {
            return out;
        }
        let p = Vec3::from(v.point);
        if p.is_finite() && region.contains(p) {
            out.push(p);
        }
    }
    for (i, edge) in record.edges.iter().enumerate() {
        if out.len() >= cap {
            break;
        }
        let Some((curve, [t0, t1])) = shape.edge_eval(i) else {
            continue;
        };
        if matches!(edge.curve, Curve::Line { .. }) {
            let (Some(p0), Some(p1)) = (curve.point(*t0), curve.point(*t1)) else {
                continue;
            };
            if p0.is_finite()
                && p1.is_finite()
                && let Some((u0, u1)) = clip_segment_to_box(p0, p1, region)
            {
                let d = p1 - p0;
                for frac in [0.25, 0.5, 0.75] {
                    if out.len() >= cap {
                        break;
                    }
                    let u = u0 + (u1 - u0) * frac;
                    let p = p0 + d * u;
                    if p.is_finite() && region.contains(p) {
                        out.push(p);
                    }
                }
            }
            continue;
        }
        const CURVE_STEPS: u8 = 8;
        for step in 1..CURVE_STEPS {
            if out.len() >= cap {
                break;
            }
            let t = *t0 + (*t1 - *t0) * (f64::from(step) / f64::from(CURVE_STEPS));
            if let Some(p) = curve.point(t)
                && p.is_finite()
                && region.contains(p)
            {
                out.push(p);
            }
        }
    }
    out
}

/// Parameter sub-interval `[t0, t1]` in `[0, 1]` where segment `p0..p1` lies inside `bx`.
fn clip_segment_to_box(p0: Vec3, p1: Vec3, bx: &Aabb3) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let axes = [(p0.x, p1.x - p0.x, bx.min.x, bx.max.x), (p0.y, p1.y - p0.y, bx.min.y, bx.max.y), (p0.z, p1.z - p0.z, bx.min.z, bx.max.z)];
    for (o, d, lo, hi) in axes {
        if d.abs() <= 1e-15 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d;
        let (a, b) = ((lo - o) * inv, (hi - o) * inv);
        let (enter, exit) = if a <= b { (a, b) } else { (b, a) };
        t0 = t0.max(enter);
        t1 = t1.min(exit);
        if t0 > t1 {
            return None;
        }
    }
    Some((t0, t1))
}

/// Candidate points in `region` near close/crossing mesh triangles and at the shared box centres.
fn interior_candidates(a: &DistanceShape, b: &DistanceShape, region: &Aabb3, cap: usize) -> Vec<Vec3> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<Vec3>, p: Vec3| {
        if out.len() < cap && p.is_finite() && region.contains(p) {
            out.push(p);
        }
    };
    let center = region.center();
    push(&mut out, center);
    let quarter = region.size() * 0.25;
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                push(&mut out, Vec3::new(center.x + sx * quarter.x, center.y + sy * quarter.y, center.z + sz * quarter.z));
            }
        }
    }
    let slack = 2.0 * (a.chord + b.chord);
    let mut pairs = 0usize;
    const MAX_TRI_PAIRS: usize = 64;
    a.set.within(&b.set, slack, |c| {
        if pairs >= MAX_TRI_PAIRS || out.len() >= cap {
            return;
        }
        pairs += 1;
        let mid = (c.a + c.b) * 0.5;
        push(&mut out, mid);
        if let Some([p0, p1, p2]) = a.set.triangle(c.tri_a) {
            push(&mut out, (p0 + p1 + p2) * (1.0 / 3.0));
            push(&mut out, (mid + p0) * 0.5);
            push(&mut out, (mid + p1) * 0.5);
            push(&mut out, (mid + p2) * 0.5);
        }
        if let Some([q0, q1, q2]) = b.set.triangle(c.tri_b) {
            push(&mut out, (q0 + q1 + q2) * (1.0 / 3.0));
            push(&mut out, (mid + q0) * 0.5);
            push(&mut out, (mid + q1) * 0.5);
            push(&mut out, (mid + q2) * 0.5);
        }
    });
    out
}

pub use solidcraft_kernel_api::body_values::Members;

/// The closest points of edges `edges` of `a` (over each edge's own interval) and the faces (as
/// they are trimmed) or edges `to` of `b`, on the exact curves and surfaces: the kernel's
/// minimum-distance solve of each edge's curve against `to`, never a tessellation. Between two
/// arcs that is the curve/curve minimum over both arcs, so a witness point lies on each arc, at
/// one of its ends where the curves come nearest past it. `None` when either body is a mesh body,
/// whose triangles are its geometry.
///
/// # Errors
///
/// [`KernelError::Failed`] for a B-rep body the kernel can't take, and when the kernel finds no
/// closest points or refuses the solve.
pub fn edges_closest(a: &Body, edges: &[usize], b: &Body, to: Members) -> Result<Option<BodyDistance>> {
    let (Some(form_a), Some(form_b)) = (exact_body(a)?, exact_body(b)?) else { return Ok(None) };
    let ((ops_a, order_a), (ops_b, order_b)) = (&*form_a, &*form_b);
    let (faces, to_edges) = members(to);
    let mut best: Option<BodyDistance> = None;
    for &edge in edges {
        let curve = ops_a.edge_curve(order_a, edge).map_err(|e| failed(&e))?;
        let c = ops_b.closest_to_curve(order_b, faces, to_edges, &curve).map_err(|e| failed(&e))?;
        let c = c.ok_or_else(|| KernelError::Failed("measure: the kernel found no closest points".into()))?;
        let found = BodyDistance { distance: c.distance, from: Vec3::from(c.from), to: Vec3::from(c.to), exact: true };
        if best.is_none_or(|bd| found.distance < bd.distance) {
            best = Some(found);
        }
    }
    Ok(best)
}

/// The closest points between trimmed faces of two B-rep bodies, including their exact
/// boundary curves and vertices. `None` for a mesh body, whose triangles are its geometry.
///
/// # Errors
/// [`KernelError::Failed`] when the kernel cannot take either body or answer the solve.
pub fn faces_closest(a: &Body, faces: &[usize], b: &Body, to: &[usize]) -> Result<Option<BodyDistance>> {
    if a.is_mesh() || b.is_mesh() {
        return Ok(None);
    }
    let (Some(form_a), Some(form_b)) = (exact_body(a)?, exact_body(b)?) else { return Ok(None) };
    let ((ops_a, order_a), (ops_b, order_b)) = (&*form_a, &*form_b);
    let c = ops_a.closest_faces(order_a, faces, ops_b, order_b, to).map_err(|e| failed(&e))?;
    Ok(Some(BodyDistance { distance: c.distance, from: Vec3::from(c.from), to: Vec3::from(c.to), exact: true }))
}

impl Body {
    /// Whether any pair of exact trimmed faces lies within `tol`.
    /// Face boxes and analytic cylinder radius bands reject faces with no possible partner
    /// within `tol`; the faces left are solved in one
    /// exact closest-face query. `None` means bounds are unavailable and the caller must use
    /// the full exact closest-face query.
    ///
    /// # Errors
    /// Returns an error when the exact closest-face solve fails.
    pub fn touches_within(&self, other: &Body, tol: f64) -> Result<Option<bool>> {
        if !tol.is_finite() || tol < 0.0 {
            return Ok(None);
        }
        let (Some(boxes_a), Some(boxes_b)) = (self.face_boxes(), other.face_boxes()) else { return Ok(None) };
        let cylinders = |body: &Body, count: usize| {
            (0..count)
                .map(|i| {
                    let form = body.ops_body()?;
                    let (ops, order) = &*form;
                    ops.face_cylinder_band(order, i, tol).ok()?
                })
                .collect::<Vec<_>>()
        };
        let (cylinders_a, cylinders_b) = (cylinders(self, boxes_a.len()), cylinders(other, boxes_b.len()));
        let rejects = |cylinder: Option<&Option<cad_geom::cylinder::RadiusBand>>, bounds: &Aabb3| {
            cylinder.and_then(Option::as_ref).is_some_and(|band| band.excludes_box(bounds.min.into(), bounds.max.into()))
        };
        // Only faces with a partner whose box comes within tol can touch: the Euclidean box gap
        // is a lower bound on the exact face gap. Those faces go to one exact solve, which
        // copies both bodies once and searches the selections together.
        let (mut near_a, mut near_b) = (vec![false; boxes_a.len()], vec![false; boxes_b.len()]);
        for (a, ba) in boxes_a.iter().enumerate() {
            for (b, bb) in boxes_b.iter().enumerate() {
                if ba.distance_to_box(bb) <= tol && !rejects(cylinders_a.get(a), bb) && !rejects(cylinders_b.get(b), ba) {
                    if let Some(x) = near_a.get_mut(a) {
                        *x = true;
                    }
                    if let Some(x) = near_b.get_mut(b) {
                        *x = true;
                    }
                }
            }
        }
        let faces_a: Vec<usize> = near_a.iter().enumerate().filter_map(|(i, &n)| n.then_some(i)).collect();
        let faces_b: Vec<usize> = near_b.iter().enumerate().filter_map(|(i, &n)| n.then_some(i)).collect();
        if faces_a.is_empty() || faces_b.is_empty() {
            return Ok(Some(false));
        }
        let (Some(form_a), Some(form_b)) = (exact_body(self)?, exact_body(other)?) else { return Ok(None) };
        let ((ops_a, order_a), (ops_b, order_b)) = (&*form_a, &*form_b);
        let closest = ops_a.closest_faces(order_a, &faces_a, ops_b, order_b, &faces_b).map_err(|e| failed(&e))?;
        Ok(Some(closest.distance <= tol))
    }
}

/// The closest points of `p` and the faces or edges `to` of `b`, as [`edges_closest`] measures
/// them; `from` is `p`. `None` for a mesh body.
///
/// # Errors
///
/// [`KernelError::Failed`] for a B-rep body the kernel can't take, and when the kernel finds no
/// closest point or refuses the solve.
pub fn point_closest(p: Vec3, b: &Body, to: Members) -> Result<Option<BodyDistance>> {
    // A body another kernel holds: its kernel's nearest point, when it gives one, so no record
    // is made.
    if let Some(given) = b.held_closest_to_point(p, to) {
        let found = given?.ok_or_else(|| KernelError::Failed("measure: the kernel found no closest point".into()))?;
        return Ok(Some(BodyDistance { distance: found.1, from: p, to: found.0, exact: true }));
    }
    let Some(form_b) = exact_body(b)? else { return Ok(None) };
    let (ops_b, order_b) = &*form_b;
    let (faces, edges) = members(to);
    let c = ops_b.closest_to_point(order_b, faces, edges, [p.x, p.y, p.z]).map_err(|e| failed(&e))?;
    let c = c.ok_or_else(|| KernelError::Failed("measure: the kernel found no closest point".into()))?;
    Ok(Some(BodyDistance { distance: c.distance, from: Vec3::from(c.from), to: Vec3::from(c.to), exact: true }))
}

/// For each of `points`, its distance to every face of `b`, in face order, as [`point_closest`]
/// measures them one by one. All of it is one kernel call, so the body is copied once and not for
/// each face and point (#38879). `None` for a mesh body.
///
/// # Errors
///
/// As [`point_closest`]'s, for any of the faces.
pub(crate) fn points_to_every_face(points: &[Vec3], b: &Body) -> Result<Option<Vec<Vec<f64>>>> {
    if b.held_body().is_some() {
        // Another kernel answers face by face, and copies no record to do it.
        let to = |p: &Vec3, face: usize| point_closest(*p, b, Members::Faces(&[face])).map(|found| found.map(|c| c.distance));
        return points.iter().map(|p| (0..b.face_count()).map(|face| to(p, face)).collect()).collect();
    }
    let Some(form) = exact_body(b)? else { return Ok(None) };
    let (ops, order) = &*form;
    let at: Vec<_> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
    // The reach only leaves out faces further than it: none here.
    let rows = ops.face_distances_within(order, &at, f64::MAX).map_err(|e| failed(&e))?;
    let none = || KernelError::Failed("measure: the kernel found no closest point".into());
    (0..points.len()).map(|j| rows.iter().map(|row| row.get(j).copied().flatten().ok_or_else(none)).collect()).collect::<Result<_>>().map(Some)
}

/// The closest points of a bounded line segment and the selected faces or edges of a body.
/// `from` lies on the segment, including its ends. A mesh body gives `None`.
///
/// # Errors
///
/// [`KernelError::Failed`] when the kernel cannot take the body or measure the segment.
pub fn segment_closest(start: Vec3, end: Vec3, body: &Body, to: Members) -> Result<Option<BodyDistance>> {
    let Some(form) = exact_body(body)? else { return Ok(None) };
    let (ops, order) = &*form;
    let (faces, edges) = members(to);
    let c = ops.closest_to_segment(order, faces, edges, start.into(), end.into()).map_err(|e| failed(&e))?;
    let c = c.ok_or_else(|| KernelError::Failed("measure: the kernel found no closest points".into()))?;
    Ok(Some(BodyDistance { distance: c.distance, from: Vec3::from(c.from), to: Vec3::from(c.to), exact: true }))
}

/// Certified non-boolean test for whether two solid B-rep bodies share no interior volume
/// (pure contact or disjoint, never penetrating).
///
/// Returns `Some(true)` when certified disjoint or flush contact with no interior overlap,
/// `Some(false)` when real interior overlap is proved, and `None` for mesh bodies, conversion
/// errors, or undecided geometry.
pub fn interiors_disjoint(a: &Body, b: &Body) -> Option<bool> {
    // Two bodies one other kernel holds: its answer, when it gives one, so no record is made.
    if let (Some(ha), Some(hb)) = (a.held_body(), b.held_body())
        && ha.backend() == hb.backend()
        && let Some(given) = crate::guard("interiors disjoint", || ha.interiors_disjoint(hb).transpose().map_err(crate::KernelError::from))
            .unwrap_or_else(|e| {
                log::warn!("the bodies {} holds give no interference answer ({e}); their records answer", ha.backend());
                None
            })
    {
        return given;
    }
    let (Some(form_a), Some(form_b)) = (exact_body(a).ok()?, exact_body(b).ok()?) else {
        return None;
    };
    let ((ops_a, _), (ops_b, _)) = (&*form_a, &*form_b);
    ops_a.interiors_disjoint(ops_b).ok().flatten()
}

/// Find the gap between two placed solids to an absolute precision in millimetres.
/// The returned points are in world coordinates. A gap within the precision of zero
/// can be reported as zero, including when the two solids overlap.
pub fn solid_gap_at(
    (a, frame_a): (&Body, &[[f64; 4]; 4]),
    (b, frame_b): (&Body, &[[f64; 4]; 4]),
    precision: f64,
    cutoff: f64,
    remaining: &mut usize,
) -> Result<BodyGap> {
    guard("solid_gap_at", || {
        if a.is_mesh() || b.is_mesh() {
            return Err(KernelError::Invalid("a solid gap requires two B-rep bodies".into()));
        }
        let placement = solidcore_ops::contact::GapPlacement::new(frame_a, frame_b, precision, cutoff)
            .map_err(|_| KernelError::Invalid("a gap needs valid placements, positive precision and a non-negative cutoff".into()))?;
        if cutoff.is_finite()
            && placement
                .boxes_apart((a.exact_bounds()?, a.tolerance()), (b.exact_bounds()?, b.tolerance()))
                .map_err(|e| KernelError::Failed(format!("measure: {e}")))?
        {
            return Ok(BodyGap::Apart);
        }
        if *remaining == 0 || !placement.can_measure() {
            return Ok(BodyGap::WorkLimit);
        }
        let [local_a, local_b] = placement.frames();
        let a = crate::transform_matrix(a, local_a)?;
        let b = crate::transform_matrix(b, local_b)?;
        let (Some(a), Some(b)) = (exact_body(&a)?, exact_body(&b)?) else {
            return Err(KernelError::Invalid("a solid gap requires two B-rep bodies".into()));
        };
        match a.0.solid_gap(&b.0, &placement, remaining) {
            Ok(Some(gap)) => {
                let (distance, error, witness) = gap.into_parts();
                Ok(BodyGap::Within { distance, error, at: witness.map(Vec3::from) })
            }
            Ok(None) => Ok(BodyGap::Apart),
            Err(solidcore_ops::Error::ContactUndecided { .. } | solidcore_ops::Error::OutOfFuel { .. }) => Ok(BodyGap::WorkLimit),
            Err(solidcore_ops::Error::Cancelled) => Err(KernelError::Stopped("gap measurement cancelled".into())),
            Err(e) => Err(failed(&e)),
        }
    })
}

/// Bound the penetration of two placed solids. The box check distinguishes
/// separation from shallow overlap before moving either solid.
pub fn penetration_at(a: &Body, a_frame: &[[f64; 4]; 4], b: &Body, b_frame: &[[f64; 4]; 4], tol: f64, remaining: &mut usize) -> Result<Penetration> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(KernelError::Invalid("contact tolerance must be finite and positive".into()));
    }
    // Cancel their common translation before moving the solids. At a distant
    // placement the rounded world coordinates can lose a small clearance.
    let ([a_frame, b_frame], rounding) =
        cad_geom::affine::recenter_pair(a_frame, b_frame).map_err(|_| KernelError::Failed("measure: invalid argument".into()))?;
    let bounds = |body: &Body, frame| -> Result<Aabb3> {
        let b = body.exact_bounds()?;
        let (lo, hi) = solidcore_ops::affine::transformed_box(frame, b.min.into(), b.max.into()).map_err(|e| failed(&e))?;
        Ok(Aabb3 { min: Vec3::from(lo), max: Vec3::from(hi) }.inflated(2.0 * body.tolerance()))
    };
    let (aabb, bbb) = (bounds(a, &a_frame)?, bounds(b, &b_frame)?.inflated_outward(rounding));
    if !aabb.meets(&bbb) {
        return Ok(Penetration::Bracket([0.0, 0.0]));
    }
    if !aabb.may_penetrate(&bbb, tol) {
        return Ok(Penetration::Bracket([0.0, tol]));
    }
    let a = crate::transform_matrix(a, a_frame)?;
    let b = crate::transform_matrix(b, b_frame)?;
    let depth = penetration(&a, &b, tol, remaining)?;
    // Boundary depth changes by at most the unrepresented translation.
    if let Penetration::Bracket([lo, hi]) = depth
        && rounding > 0.0
    {
        use cad_geom::interval::Interval;
        let bound = Interval { lo, hi }.add(Interval { lo: -rounding, hi: rounding });
        return Ok(Penetration::Bracket([bound.lo.max(0.0), bound.hi]));
    }
    Ok(depth)
}

/// Deepest penetration of either boundary inside the other body, on the trimmed faces.
/// The caller interprets the returned bracket at its tolerance. A mesh body returns an error.
pub(crate) fn penetration(a: &Body, b: &Body, tol: f64, remaining: &mut usize) -> Result<Penetration> {
    crate::guard("penetration", || {
        if let (Some(ha), Some(hb)) = (a.held_body(), b.held_body())
            && ha.backend() == hb.backend()
            && let Some(answer) = ha.penetration(hb, tol, remaining).transpose().map_err(|e| match e {
                BackendError::Cancelled(message) => KernelError::Stopped(message),
                e => KernelError::from(e),
            })?
        {
            return Ok(answer);
        }
        let (Some(a), Some(b)) = (exact_body(a)?, exact_body(b)?) else {
            return Err(KernelError::Failed("penetration requires two B-rep bodies".into()));
        };
        match a.0.penetration(&b.0, tol, remaining) {
            Ok(Some((lower, upper))) => Ok(Penetration::Bracket([lower, upper])),
            Ok(None) => Ok(Penetration::Undecided),
            Err(solidcore_ops::Error::OutOfFuel { .. }) => Ok(Penetration::WorkLimit),
            Err(solidcore_ops::Error::Cancelled) => Err(KernelError::Stopped("penetration cancelled".into())),
            Err(e) => Err(failed(&e)),
        }
    })
}

/// `body`'s exact B-rep for a measurement: `None` for a mesh body, whose triangles are its
/// geometry, and an error for a B-rep body the kernel can't take, which is never measured on its
/// display mesh instead.
fn exact_body(body: &Body) -> Result<Option<crate::body::OpsForm>> {
    if body.is_mesh() {
        return Ok(None);
    }
    body.ops_body()
        .map(Some)
        .ok_or_else(|| KernelError::Failed("measure: exact measurement is unavailable: the kernel could not take the body".into()))
}

/// The face and edge lists of `to`.
fn members<'a>(to: Members<'a>) -> (&'a [usize], &'a [usize]) {
    match to {
        Members::Faces(faces) => (faces, &[]),
        Members::Edges(edges) => (&[], edges),
    }
}

fn failed(e: &solidcore_ops::Error) -> KernelError {
    KernelError::Failed(format!("measure: {e}"))
}

#[cfg(test)]
#[path = "distance_tests.rs"]
mod tests;
