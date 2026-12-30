//! The minimum distance between two bodies, on their exact faces and edges.
//!
//! The display meshes prune pairs that are far apart: they lie within their chord tolerance of
//! the faces, so a mesh distance bounds the exact one from both sides. The answer itself is
//! scx_bodyq's `faces_nearest` over the two bodies' faces, edges and vertices
//! ([`body_distance`]): its certified contact search under Certified rigor, and under Fast the
//! pin adapter's projections settled from the nearest mesh triangles (scx PF4730). The named
//! measurements ([`edges_closest`] and the rest) and the touch verdict ([`bodies_touch`]) are
//! the certified search. A search the budget cuts short gives what it reached, not marked
//! exact.

use solidcraft_geom::prelude::*;
use std::sync::{Arc, OnceLock};

use scx_brep::{Brep, EdgeId, EdgeShape, FaceId};
use scx_num::budget::Budget;
use scx_num::extent1d::Extent1d;
use scx_num::interval::Ivl;
use scx_num::vector3d::{Point3, UnitVec3};
use scx_surface::Surface;
use solidcraft_geom::mesh_distance::{MeshClosest, TriangleSet};
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_math::det::DetMath;
use solidcraft_values::Vec3;

use crate::body::{Body, PointClass};
use crate::{KernelError, Result, guard};
pub use solidcraft_kernel_api::{BodyGap, Penetration};

/// Work for one scx query.
const WORK: u64 = 1 << 28;

/// Work for a certified search a measurement asks for ([`body_distance_measured`],
/// [`interiors_disjoint_measured`]): about 2.5 s. Past it the sampled arm answers the measurement, not marked exact.
const CERTIFY_WORK: u64 = 1 << 18;

fn p3(v: Vec3) -> Point3 {
    crate::scx::point([v.x, v.y, v.z])
}

fn v3(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// The minimum distance between two bodies and the points where it is reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyDistance {
    pub distance: f64,
    /// On the first body.
    pub from: Vec3,
    /// On the second body.
    pub to: Vec3,
    /// Measured on the exact faces and edges. False: measured on the meshes (a mesh body, or no
    /// answer from the exact geometry), or by a search on the exact geometry that stopped before
    /// it was done.
    ///
    /// From the queries Measure asks ([`edges_closest`], [`faces_closest`], [`segment_closest`]) it
    /// also says that the distance is proved the least, to the kernel's search resolution at the
    /// largest coordinate of the bodies, 4e-12 x (1 + that) mm. It says nothing of where the points
    /// lie, nor that no other pair is as near. [`body_distance`] may set it on a sampled answer.
    pub exact: bool,
    /// How far (mm) below `distance` the least distance may still lie, from the queries Measure asks:
    /// 0 where `exact`, else what the search had left to prove when it stopped (infinite where it
    /// proved nothing). [`body_distance`] leaves it at 0.
    pub unproved: f64,
}

/// What a search left unproved of `distance`, the bracket's lower end being `at_least`.
fn left_unproved(exact: bool, distance: f64, at_least: f64) -> f64 {
    let left = if at_least.is_nan() { f64::INFINITY } else { distance - at_least };
    if exact { 0.0 } else { left.max(0.0) }
}

/// A body made ready for distance queries: its mesh's triangles under a hierarchy, and its faces
/// and edges initialized lazily as individual exact queries need them. Share one between the
/// queries that involve its body.
pub struct DistanceShape<'a> {
    body: &'a Body,
    /// Read only once built, so shapes of one mesh where it stands may share it.
    set: Arc<TriangleSet>,
    chord: f64,
    /// The body's scx ids in its face and edge order, read once an exact query runs.
    ids: OnceLock<Option<(Vec<FaceId>, Vec<EdgeId>)>>,
}

impl<'a> DistanceShape<'a> {
    /// `mesh` is `body`'s mesh, within `chord` (mm) of its faces.
    pub fn new(body: &'a Body, mesh: &'a Mesh, chord: f64) -> DistanceShape<'a> {
        Self::with_triangle_set(body, TriangleSet::new(mesh), chord)
    }

    /// Creates a [`DistanceShape`] from a prebuilt [`TriangleSet`] (for example one built fallibly
    /// in world coordinates from a shared definition mesh and its rigid placement), within
    /// `chord` of `body`, which is in the same place. Does not read the body's B-rep until an
    /// exact query runs.
    pub fn with_triangle_set(body: &'a Body, set: TriangleSet, chord: f64) -> DistanceShape<'a> {
        Self::with_shared_triangle_set(body, Arc::new(set), chord)
    }

    /// [`DistanceShape::with_triangle_set`] with a set another shape may hold too: one built
    /// before from the same mesh and placement, so it is not built again.
    pub fn with_shared_triangle_set(body: &'a Body, set: Arc<TriangleSet>, chord: f64) -> DistanceShape<'a> {
        let chord = if chord.is_finite() && chord > 0.0 { chord } else { 0.0 };
        DistanceShape { body, set, chord, ids: OnceLock::new() }
    }

    /// The box around the body: its mesh's, grown by the chord tolerance.
    pub fn bounds(&self) -> Aabb3 {
        self.set.bounds().inflated(self.chord)
    }

    /// The uninflated box around the mesh's finite triangles in world space.
    pub fn mesh_bounds(&self) -> Aabb3 {
        self.set.bounds()
    }

    /// Rough heap footprint of this shape's triangle hierarchy and id tables in bytes.
    pub fn estimated_bytes(&self) -> usize {
        let ids = self.ids.get().and_then(Option::as_ref).map_or(0, |(f, e)| {
            f.capacity().saturating_mul(std::mem::size_of::<FaceId>()).saturating_add(e.capacity().saturating_mul(std::mem::size_of::<EdgeId>()))
        });
        self.set.estimated_bytes().saturating_add(ids)
    }

    /// How far the mesh may lie from the faces (mm).
    pub fn chord(&self) -> f64 {
        self.chord
    }

    /// The nearest points of the two meshes, if they come within `limit`.
    pub fn mesh_closest(&self, other: &DistanceShape, limit: f64) -> Option<MeshClosest> {
        self.set.closest(&other.set, limit)
    }

    fn brep(&self) -> Option<&Brep> {
        self.body.scx().ok()
    }

    /// The body's scx face ids, read once.
    fn face_ids(&self) -> Option<&[FaceId]> {
        self.ids.get_or_init(|| self.body.ids().map(|ids| (ids.faces.clone(), ids.edges.clone()))).as_ref().map(|(f, _)| f.as_slice())
    }
}

/// The minimum distance between the bodies of `a` and `b`, when it may be within `limit` (mm;
/// `f64::INFINITY` for any): `None` when the meshes show it is not. Overlapping bodies are not
/// told apart from touching ones here (both give 0 or the distance between their surfaces):
/// an intersection says whether they share volume.
///
/// Certified, the search has the whole of a query's work: for a contact sweep, which steps by the
/// distance and must not be given one too long. A measurement asks [`body_distance_measured`].
pub fn body_distance(a: &DistanceShape, b: &DistanceShape, limit: f64) -> Result<Option<BodyDistance>> {
    body_distance_on(a, b, limit, WORK)
}

/// [`body_distance`] for a measurement (Clearance): certified, the search has [`CERTIFY_WORK`], and
/// where that runs out the distance is sampled, as [`crate::rigor::Rigor::Fast`] does, and not
/// marked exact.
pub fn body_distance_measured(a: &DistanceShape, b: &DistanceShape, limit: f64) -> Result<Option<BodyDistance>> {
    body_distance_on(a, b, limit, CERTIFY_WORK)
}

fn body_distance_on(a: &DistanceShape, b: &DistanceShape, limit: f64, certify_work: u64) -> Result<Option<BodyDistance>> {
    let slack = 2.0 * (a.chord + b.chord);
    let Some(m) = a.mesh_closest(b, if limit.is_finite() { limit + slack } else { f64::INFINITY }) else { return Ok(None) };
    let mesh = BodyDistance { distance: m.distance, from: m.a, to: m.b, exact: false, unproved: 0.0 };
    if a.body.is_mesh() || b.body.is_mesh() {
        return Ok(Some(mesh));
    }
    let (Some(ra), Some(rb)) = (a.brep(), b.brep()) else { return Ok(Some(mesh)) };
    let (Some(fa), Some(fb)) = (a.face_ids(), b.face_ids()) else { return Ok(Some(mesh)) };
    // The face pairs near the nearest mesh points, each with its nearest triangle pair: the
    // seeds of scx's sampled arm (the pin adapter's mesh walk, `body_distance_from_mesh`;
    // scx dedupes the pairs, keeps the 128 nearest and tries the edges near each seed).
    let mut seeds: Vec<scx_bodyq::NearSeed> = Vec::new();
    a.set.within(&b.set, m.distance + slack, |c| {
        let face = |s: &DistanceShape, ids: &[FaceId], t: u32| s.set.face(t).and_then(|f| ids.get(f as usize).copied());
        if let (Some(x), Some(y)) = (face(a, fa, c.tri_a), face(b, fb, c.tri_b)) {
            seeds.push(scx_bodyq::NearSeed { a: (x, p3(c.a)), b: (y, p3(c.b)) });
        }
    });
    let seeds = scx_bodyq::Seeds { pairs: &seeds, chord: [a.chord, b.chord] };
    let stop = crate::scx::call_stop();
    // Bracketed to a 64th of the bodies' resolution (scx's zone, 1e-5 mm by default), as scx
    // brackets its own searches: fine enough for a contact sweep that stops a part to 1e-6 mm,
    // and coarse enough that a gap along a continuum of equal distances (two coaxial cylinders'
    // rims) is not chased to a few ulps (1e-13 of the size took over 300 s for the 51 angles of
    // the hinge clearance test, a 64th of the zone 16 s).
    let width = ra.resolution().zone().mm().max(rb.resolution().zone().mm()) / 64.0;
    // Under the call's rigor (scx PF4730, DST3): Certified is scx's certified contact search;
    // Fast settles from the mesh seeds by projections, as the pin's adapter does.
    let proofs = crate::scx::call_proofs();
    let certified = proofs == scx_brep::op::Proofs::Prove;
    // Certified, a measurement's search gets a budget it can afford (CERTIFY_WORK). Where the
    // nearest points form a continuum (a pin in its bore, coplanar faces a hair apart, linked
    // rings) the bracket closes only once its cells shrink to the gap, which took the whole
    // 240 s budget; there the answer is the sampled arm's, the pin's own walk, not marked exact.
    let mut budget = Budget::new(if certified { certify_work } else { WORK });
    let found =
        guard("body distance", || Ok(scx_bodyq::faces_nearest(ra, fa, rb, fb, &seeds, scx_surface::Aim::Width(width), proofs, &mut budget, &stop)))?;
    let found = match found {
        Err(scx_bodyq::ContactError::Short { why, .. }) if certified && certify_work < WORK && why != scx_surface::Short::Stopped => {
            let mut budget = Budget::new(WORK);
            let sampled = scx_brep::op::Proofs::Sample;
            match guard("body distance", || {
                Ok(scx_bodyq::faces_nearest(ra, fa, rb, fb, &seeds, scx_surface::Aim::Width(width), sampled, &mut budget, &stop))
            })? {
                Ok(d) => Err(d.settle_with(|mark| log::debug!("body distance taken on a sample: {:?}", mark.site()))),
                Err(e) => Ok(Err(e)),
            }
        }
        other => Ok(other),
    };
    // A search cut short gives the points it reached, measured on the exact faces but not
    // certified to the aim: not exact. So does the sampled fallback (`Err` above).
    let (gap, exact, sampled) = match found {
        Err(gap) => (gap, false, true),
        Ok(Ok(d)) => {
            let sampled = d.is_sampled();
            let gap = d.settle_with(|mark| log::debug!("body distance taken on a sample: {:?}", mark.site()));
            (gap, true, sampled)
        }
        Ok(Err(scx_bodyq::ContactError::Short { reached, .. })) => (reached, false, !certified),
        Ok(Err(scx_bodyq::ContactError::Query(e))) => return Err(failed(&e)),
    };
    let Some(w) = gap.witness else { return Ok(Some(mesh)) };
    let (from, to) = (v3(w.a.point), v3(w.b.point));
    // A gap no wider than the bracket is a contact: points that close are one point to scx.
    let distance = from.dist(to);
    let distance = if distance <= width { 0.0 } else { distance };
    // A sampled answer lies within the chords of the meshes' (the pin's rule): one outside
    // that went astray, and the mesh answer stands.
    let chords = a.chord + b.chord + 1e-9 * a.body.size().max(b.body.size()).max(1.0);
    if sampled && !(distance <= m.distance + chords && distance >= m.distance - chords) {
        return Ok(Some(mesh));
    }
    Ok(Some(BodyDistance { distance, from, to, exact, unproved: 0.0 }))
}

/// Whether bodies `a` and `b`, as point sets, come within `tol` (mm) of each other, by scx_bodyq's
/// certified contact search (`scx_bodyq::contact`, aimed at `tol`, [`scx_bodyq::Contact::meets`]):
/// `Some(true)` when their boundaries' gap is at most `tol` or their interiors overlap,
/// `Some(false)` when the gap is above it and the interiors are apart, `None` when that is not
/// decided (the gap straddles `tol`, the interiors are undecided, the search ran out of budget)
/// and for a mesh body.
///
/// # Errors
/// [`KernelError::Failed`] for a body the kernel can't take or a query it refuses.
pub fn bodies_touch(a: &Body, b: &Body, tol: f64) -> Result<Option<bool>> {
    let (Some(ra), Some(rb)) = (exact_body(a)?, exact_body(b)?) else { return Ok(None) };
    let stop = crate::scx::call_stop();
    let mut budget = Budget::new(WORK);
    // Decided where the gap is clear of `tol`; within a small share of it, left undecided.
    let aim = scx_surface::Aim::near(tol);
    match guard("touch", || Ok(scx_bodyq::contact(ra, rb, aim, &mut budget, &stop)))? {
        Ok(c) => Ok(c.meets(tol)),
        Err(scx_bodyq::ContactError::Short { .. }) => Ok(None),
        Err(scx_bodyq::ContactError::Query(e)) => Err(failed(&e)),
    }
}

impl Body {
    /// Whether the exact trimmed faces of this body and `other` come within `tol` (main's
    /// `Body::touches_within`, #33040), by scx's certified contact search ([`bodies_touch`]).
    /// `None` where the search leaves it undecided or for a mesh body: the caller decides
    /// another way.
    ///
    /// # Errors
    /// As [`bodies_touch`].
    pub fn touches_within(&self, other: &Body, tol: f64) -> Result<Option<bool>> {
        if !tol.is_finite() || tol < 0.0 {
            return Ok(None);
        }
        bodies_touch(self, other, tol)
    }
}

/// Whether bodies `a` and `b` (both exact) meet within `reach` (mm): their boundaries come within
/// it or their interiors share material, certified by scx_bodyq's contact search on the exact
/// geometry ([`Body::meets`], main's #32820).
///
/// # Errors
/// [`KernelError::Stopped`] when the job is stopped, [`KernelError::ContactUndecided`] when the
/// search proves neither answer (the gap straddles `reach`, the interiors are undecided or the
/// budget ran out), [`KernelError::Failed`] for a query scx refuses.
pub(crate) fn meets_within(a: &Body, b: &Body, reach: f64) -> Result<bool> {
    const WHAT: &str = "contact test";
    let stopped = || KernelError::Stopped(format!("{WHAT} cancelled"));
    if crate::stop::current().is_some_and(|s| s.is_stopped()) {
        return Err(stopped());
    }
    let (ra, rb) = (a.scx()?, b.scx()?);
    let stop = crate::scx::call_stop();
    let mut budget = Budget::new(WORK);
    let undecided = |words: String| KernelError::ContactUndecided(format!("{WHAT} at {reach} mm is undecided: {words}"));
    match guard(WHAT, || Ok(scx_bodyq::contact(ra, rb, scx_surface::Aim::near(reach), &mut budget, &stop)))? {
        Ok(c) => c.meets(reach).ok_or_else(|| {
            undecided(format!(
                "the boundaries' gap is between {} and {} mm and the interiors are {:?}",
                c.closest.gap.lower(),
                c.closest.gap.upper(),
                c.interiors
            ))
        }),
        Err(scx_bodyq::ContactError::Short { why: scx_surface::Short::Stopped, .. }) => Err(stopped()),
        Err(e @ scx_bodyq::ContactError::Short { .. }) => Err(undecided(e.to_string())),
        Err(scx_bodyq::ContactError::Query(e)) => Err(failed(&e)),
    }
}

/// The faces of `body` (indices in its face order) that can hold a point within `reach` (mm) of
/// `other`: those whose certified boxes meet the region where the two bodies' certified boxes,
/// each grown by `reach`, overlap. In id order; empty where the boxes are farther apart than
/// `reach`. `None` (take every face) for a mesh body, a body the kernel can't take or box, or a
/// `reach` that is not finite and non-negative.
///
/// Nothing within `reach` is missed: scx's body box holds every face, edge and vertex grown by
/// its accuracy, and a face's box holds the face and its rim, so for points `p` of `body` and `q`
/// of `other` with `|p - q| <= reach`, `p` lies in `body`'s box and in `other`'s grown by `reach`,
/// so in the region; and `Brep::faces_meeting` gives every face with a point within the
/// resolution of the region (and every face with no box), the face holding `p` among them.
pub fn faces_near(body: &Body, other: &Body, reach: f64) -> Result<Option<Vec<usize>>> {
    if body.is_mesh() || other.is_mesh() || !(reach.is_finite() && reach >= 0.0) {
        return Ok(None);
    }
    let (Ok(a), Ok(b)) = (body.scx(), other.scx()) else { return Ok(None) };
    let (Some(box_a), Some(box_b)) = (a.bounding_box(), b.bounding_box()) else { return Ok(None) };
    let (Some(grown_a), Some(grown_b)) = (box_a.expanded(reach), box_b.expanded(reach)) else { return Ok(None) };
    let Some(region) = grown_a.intersect(grown_b) else { return Ok(Some(Vec::new())) };
    let Some(ids) = body.ids() else { return Ok(None) };
    let mut faces = Vec::new();
    for face in a.faces_meeting(region) {
        match ids.face_index(face.id()) {
            Some(i) => faces.push(i),
            // A face the body's order does not have: take every face rather than guess.
            None => return Ok(None),
        }
    }
    faces.sort_unstable();
    faces.dedup();
    Ok(Some(faces))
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
    let Some(brep) = shape.brep() else { return Vec::new() };
    let mut out = Vec::new();
    for v in brep.vertices() {
        if out.len() >= cap {
            return out;
        }
        let p = v3(v.point());
        if p.is_finite() && region.contains(p) {
            out.push(p);
        }
    }
    for edge in brep.edges() {
        if out.len() >= cap {
            break;
        }
        let EdgeShape::Curve { curve, interval } = edge.shape() else { continue };
        let (t0, t1) = (interval.min(), interval.max());
        if let scx_curve::Curve::Line(_) = curve {
            let (p0, p1) = (v3(curve.point(t0)), v3(curve.point(t1)));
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
            let t = t0 + (t1 - t0) * (f64::from(step) / f64::from(CURVE_STEPS));
            let p = v3(curve.point(t));
            if p.is_finite() && region.contains(p) {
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

/// Faces or edges of a body, by their index in the body's face or edge order: what one item of a
/// measurement is on the body's exact B-rep ([`edges_closest`], [`point_closest`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Members<'a> {
    Faces(&'a [usize]),
    Edges(&'a [usize]),
}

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
    let (Some(ra), Some(rb)) = (exact_body(a)?, exact_body(b)?) else { return Ok(None) };
    let (faces, to_edges) = members(b, to)?;
    let mut found = Vec::with_capacity(edges.len());
    for &edge in edges {
        let id = a.edge_id(edge)?;
        let Some(EdgeShape::Curve { curve, interval }) = ra.edge(id).map(|e| e.shape()) else {
            return Err(KernelError::Invalid(format!("measure: edge {edge} has no curve")));
        };
        found.push(curve_closest(curve, *interval, rb, &faces, &to_edges, a.size().max(b.size()), &|| largest_coordinate(&[a, b]))?);
    }
    Ok(least_of(&found))
}

/// What one contact search came to: the points it reached, and the least distance it left possible.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Searched {
    pub(crate) nearest: BodyDistance,
    at_least: f64,
}

/// The nearest of `found`, an exact one before another as near. Exact only when that one is and no
/// other search that stopped short left a nearer pair possible: a stop is always told where its
/// own distance is the answer.
fn least_of(found: &[Searched]) -> Option<BodyDistance> {
    let nearer = |x: &BodyDistance, y: &BodyDistance| x.distance.total_cmp(&y.distance).then(y.exact.cmp(&x.exact));
    let best = found.iter().map(|s| s.nearest).min_by(nearer)?;
    let exact = best.exact && found.iter().all(|s| s.nearest.exact || s.at_least >= best.distance);
    let at_least = found.iter().map(|s| if s.nearest.exact { s.nearest.distance } else { s.at_least }).fold(f64::INFINITY, f64::min);
    Some(BodyDistance { exact, unproved: left_unproved(exact, best.distance, at_least), ..best })
}

/// The closest points of `curve` over `over` and the faces and edges of `body`: `size` is the
/// bodies' size, `scale` gives the largest coordinate of the curve and the body ([`proved`]).
pub(crate) fn curve_closest(
    curve: &scx_curve::Curve,
    over: Extent1d,
    body: &Brep,
    faces: &[FaceId],
    edges: &[EdgeId],
    size: f64,
    scale: &dyn Fn() -> f64,
) -> Result<Searched> {
    let stop = crate::scx::call_stop();
    let mut budget = Budget::new(WORK);
    let (gap, short) = reached(scx_bodyq::curve_contact(curve, over, body, faces, edges, aim(size), &mut budget, &stop))?;
    let w = gap.witness.ok_or_else(|| KernelError::Failed("measure: the kernel found no closest points".into()))?;
    let (from, to) = polished(curve, over, body, &w).unwrap_or((w.on_curve, w.on_body.point));
    let (from, to) = (v3(from), v3(to));
    let (distance, at_least) = (from.dist(to), gap.gap.lower());
    let exact = proved(short, at_least, distance, scale);
    let unproved = left_unproved(exact, distance, at_least);
    Ok(Searched { nearest: BodyDistance { distance, from, to, exact, unproved }, at_least })
}

/// Most Newton steps of [`polished`].
const POLISH_STEPS: usize = 50;

/// `t`, a parameter of `c`, as the parameter of the same point nearest `over`: a closed curve's
/// (a circle's, an ellipse's) turned by whole turns toward it, then held to it.
fn into_interval(c: &scx_curve::Curve, t: f64, over: Extent1d) -> f64 {
    let turn = std::f64::consts::TAU;
    let t = if matches!(c, scx_curve::Curve::Circle(_) | scx_curve::Curve::Ellipse(_)) && t.is_finite() {
        let below = over.min() + ((t - over.min()) / turn).floor() * turn;
        // The two turns of `t` either side of the interval's start: the one in it, or nearer it.
        let (a, b) = (below, below + turn);
        let gap = |x: f64| {
            if x < over.min() {
                over.min() - x
            } else if x > over.max() {
                x - over.max()
            } else {
                0.0
            }
        };
        if gap(a) <= gap(b) { a } else { b }
    } else {
        t
    };
    t.clamp(over.min(), over.max())
}

/// The witness `w` of a curve contact settled onto the exact closest points near it, where the
/// body's point is on an edge or a vertex: the contact search brackets the distance, but where
/// the distance is flat (two curves running nearly parallel) its witness can sit well off the
/// closest points. To a vertex: the curve's foot on it (its inversion, or an end of its
/// interval); to an edge: the pair of curve parameters where the squared distance is least
/// (Newton's method from the witness, each parameter held to its interval). Kept only when no
/// farther apart than the witness, so it is a witness too. `None` (the witness stands) for a
/// face's point, a curve scx cannot invert, a step that does not settle, or a farther pair.
fn polished(c1: &scx_curve::Curve, i1: Extent1d, body: &Brep, w: &scx_bodyq::CurveWitness) -> Option<(Point3, Point3)> {
    use scx_nurbs::Approach;
    let d0 = w.on_curve.distance(w.on_body.point);
    let found = match w.on_body.entity {
        scx_brep::Entity::Vertex(v) => {
            let q = body.vertex(v)?.point();
            let foot = c1.invert(q, Some(&i1)).ok()?;
            let mut feet = vec![c1.point(i1.min()), c1.point(i1.max())];
            if let scx_num::invert::Inversion::Inside(f) = foot {
                feet.push(f.point);
            }
            let p = feet.into_iter().min_by(|a, b| a.distance(q).total_cmp(&b.distance(q)))?;
            (p, q)
        }
        scx_brep::Entity::Edge(e) => {
            let EdgeShape::Curve { curve: c2, interval: i2 } = body.edge(e)?.shape() else { return None };
            let (c2, i2) = (c2, *i2);
            let s0 = c2.invert(w.on_body.point, Some(&i2)).ok()?.foot().at;
            let (mut t, mut s) = (into_interval(c1, w.at, i1), into_interval(c2, s0, i2));
            let mut settled = false;
            for _ in 0..POLISH_STEPS {
                let (a, b) = (c1.jet::<2>(t, Approach::Above), c2.jet::<2>(s, Approach::Above));
                let d = a.point - b.point;
                let (a1, a2, b1, b2) = (a.d[0], a.d[1], b.d[0], b.d[1]);
                // The gradient and Hessian of |C1(t) - C2(s)|^2 / 2.
                let (gt, gs) = (d.dot(a1), -d.dot(b1));
                let (htt, hss, hts) = (a1.dot(a1) + d.dot(a2), b1.dot(b1) - d.dot(b2), -a1.dot(b1));
                let det = htt * hss - hts * hts;
                if !(det > 0.0 && htt > 0.0) {
                    return None;
                }
                let (nt, ns) = (t - (hss * gt - hts * gs) / det, s - (htt * gs - hts * gt) / det);
                let held = |x: f64, i: Extent1d| x < i.min() || x > i.max();
                // A parameter the step takes past its interval stays at the end; the other
                // takes its own step along its curve alone.
                let (nt, ns) = match (held(nt, i1), held(ns, i2)) {
                    (false, false) => (nt, ns),
                    (true, false) => (nt.clamp(i1.min(), i1.max()), s - gs / hss),
                    (false, true) => (t - gt / htt, ns.clamp(i2.min(), i2.max())),
                    (true, true) => (nt, ns),
                };
                let (nt, ns) = (nt.clamp(i1.min(), i1.max()), ns.clamp(i2.min(), i2.max()));
                let moved = (nt - t).abs().max((ns - s).abs());
                (t, s) = (nt, ns);
                if moved <= 1e-15 * (1.0 + t.abs().max(s.abs())) {
                    settled = true;
                    break;
                }
            }
            if !settled {
                return None;
            }
            (c1.point(t), c2.point(s))
        }
        _ => return None,
    };
    // No farther than the witness, but for the rounding of its own distance (a few ulps of the
    // coordinates): the witness's pair can come out a hair nearer than the exact one.
    let d = found.0.distance(found.1);
    let scale = [found.0, found.1, w.on_curve, w.on_body.point].iter().map(|p| p.x.abs().max(p.y.abs()).max(p.z.abs())).fold(1.0, f64::max);
    (d.is_finite() && d <= d0 + 64.0 * f64::EPSILON * scale).then_some(found)
}

/// How fine a contact search brackets the distance: 1e-13 of the bodies' size (a few hundred
/// ulps of their coordinates); a search that can cut no finer ends short with what it reached.
fn aim(size: f64) -> scx_surface::Aim {
    scx_surface::Aim::Width(1e-13 * size.max(1.0))
}

/// What a contact search reached, and why it ended before its aim, if it did.
fn reached<G>(found: std::result::Result<G, scx_bodyq::ContactError<G>>) -> Result<(G, Option<scx_surface::Short>)> {
    match found {
        Ok(g) => Ok((g, None)),
        Err(scx_bodyq::ContactError::Short { reached, why }) => Ok((reached, Some(why))),
        Err(scx_bodyq::ContactError::Query(e)) => Err(failed(&e)),
    }
}

/// The largest coordinate (mm, of any axis, without its sign) of `bodies` in their own frame. A body
/// that cannot be boxed adds nothing: the smaller value is the stricter one.
pub(crate) fn largest_coordinate(bodies: &[&Body]) -> f64 {
    let boxes = bodies.iter().filter_map(|b| b.exact_bounds().ok()).filter(|b| !b.is_empty());
    boxes.flat_map(|b| [b.min, b.max]).map(largest_of).fold(0.0, f64::max)
}

fn largest_of(p: Vec3) -> f64 {
    p.x.abs().max(p.y.abs()).max(p.z.abs())
}

/// Whether a search that asked for [`aim`]'s width proved `distance`, the one reported, between two
/// points it found: it met the width, or could cut no finer (`Short::Precision`) with no pair of
/// points nearer than `distance` by more than the kernel's search resolution, scx's `Aim::finest`,
/// 4e-12 x (1 + the largest coordinate) mm:
/// `at_least`, the bracket's lower end, is within it of `distance`. Away from the origin that is
/// coarser than the width asked for, which goes by the bodies' size alone. A search the budget or
/// the caller ended proved nothing, however narrow. `scale` gives the largest coordinate the search
/// read, asked for only where it matters.
fn proved(short: Option<scx_surface::Short>, at_least: f64, distance: f64, scale: &dyn Fn() -> f64) -> bool {
    use scx_surface::{Aim, Short};
    match short {
        None => true,
        Some(Short::Precision) => matches!(Aim::finest(scale()), Aim::Width(finest) if distance - at_least <= finest),
        Some(_) => false,
    }
}

/// Work for the first look of [`faces_closest`], about 0.05 s: it finds the closest points, and proves them where no
/// others are nearly as close.
const FIRST_WORK: u64 = 1 << 14;

/// How far (radians) a flat face may lie off square to the way between two closest points to be tried as the divider:
/// the points are found to about 1e-6 mm along the faces.
const SQUARE_TO_THE_WAY: f64 = 1e-4;

/// At least how far apart (mm) the faces are, by a plane between them: the best of the flat faces square to the way
/// between the closest points `found`. `None` where there is none, or scx gives no range.
///
/// Stands in for scx, whose `faces_contact` does not try a divider (asked for: drop/solidcraft/faces-contact-divider;
/// this goes when it does). Where a round wall is cut on a slant along a flat face, as the foot of a tube on a sloping
/// rail, its whole rim is equally near, and the search's bound comes up only as it splits that rim: 2e-5 mm short
/// after 2.4 s, with the closest points exact from the start.
fn parted_by_a_plane(a: (&Brep, &[FaceId]), b: (&Brep, &[FaceId]), found: (Point3, Point3)) -> Option<f64> {
    let way: Vec3 = v3(found.1) - v3(found.0);
    let flat = [a, b].into_iter().flat_map(|(body, faces)| faces.iter().filter_map(|&f| body.face(f)));
    flat.filter_map(|face| match face.surface() {
        Surface::Plane(p) => Some((p.frame().origin(), p.frame().z())),
        _ => None,
    })
    .filter(|(_, d)| solidcraft_math::affine::directions_parallel([d.as_vec().x, d.as_vec().y, d.as_vec().z], way.into(), SQUARE_TO_THE_WAY))
    .filter_map(|(about, d)| parted_along(a, b, about, d))
    .max_by(f64::total_cmp)
}

/// The way between two bodies' faces along one direction, proved: at least how far (mm) all of `faces` of `a` lie from
/// all of `to` of `b` across the planes square to `d`, by scx's own enclosures rounded outward ([`range_along`]).
/// `None` where scx gives no range.
fn parted_along((a, faces): (&Brep, &[FaceId]), (b, to): (&Brep, &[FaceId]), about: Point3, d: UnitVec3) -> Option<f64> {
    let (ra, rb) = (range_along(a, faces, about, d)?, range_along(b, to, about, d)?);
    let gap = (rb - ra).lo.max((ra - rb).lo);
    // `d`'s length is 1 to a few roundings.
    Some((Ivl::from(gap) / Ivl::new(1.0 - 1e-15, 1.0 + 1e-15)).lo)
}

/// An enclosure of `d . (p - about)` over the points `p` of `faces`. A flat face's extremes lie on its edges, and so do
/// a cylinder's whose axis is not square to `d`: from any point inside, a straight line of the face leads farther along
/// `d`, up to an edge. Those are read from their edges' curves ([`Curve::reach_along_within`]), wider by what the rim
/// records of its accuracy; every other face from its surface over its parameter box, which can be wider than the face.
fn range_along(body: &Brep, faces: &[FaceId], about: Point3, d: UnitVec3) -> Option<Ivl> {
    let (mut budget, stop) = (Budget::new(FIRST_WORK), crate::scx::call_stop());
    let mut all: Option<Ivl> = None;
    for &id in faces {
        let face = body.face(id)?;
        let straight = match face.surface() {
            Surface::Plane(_) => true,
            Surface::Cylinder(c) => c.frame().z().dot(d.as_vec()).abs() > 1e-6,
            _ => false,
        };
        let range = if straight {
            let off = face.rim_accuracy().map_or(0.0, |r| r.length().mm());
            let mut rim: Option<Ivl> = None;
            for used in face.loops().flat_map(|l| l.uses()) {
                let EdgeShape::Curve { curve, interval } = used.edge().shape() else { return None };
                let [low, high] = curve.reach_along_within((interval.min(), interval.max()), d.as_vec(), about, &mut budget, &stop).ok()??;
                let reach = low.hull(high) + Ivl::new(-off, off);
                rim = Some(rim.map_or(reach, |r| r.hull(reach)));
            }
            rim?
        } else {
            let at = |v: f64, o: f64| Ivl::from(v) * Ivl::from(o);
            let (v, o) = (d.as_vec(), about);
            scx_bodyq::face_range_along(face, v).ok()? - (at(v.x, o.x) + at(v.y, o.y) + at(v.z, o.z))
        };
        all = Some(all.map_or(range, |r| r.hull(range)));
    }
    all
}

/// The closest points between trimmed faces of two B-rep bodies, including their exact
/// boundary curves and vertices. `None` for a mesh body, whose triangles are its geometry.
///
/// # Errors
/// [`KernelError::Failed`] when the kernel cannot take either body or answer the solve.
pub fn faces_closest(a: &Body, faces: &[usize], b: &Body, to: &[usize]) -> Result<Option<BodyDistance>> {
    let (Some(ra), Some(rb)) = (exact_body(a)?, exact_body(b)?) else { return Ok(None) };
    let fa = faces.iter().map(|&f| a.face_id(f)).collect::<Result<Vec<_>>>()?;
    let fb = to.iter().map(|&f| b.face_id(f)).collect::<Result<Vec<_>>>()?;
    let stop = crate::scx::call_stop();
    let size = a.size().max(b.size());
    let search = |work: u64| reached(scx_bodyq::faces_contact(ra, &fa, rb, &fb, aim(size), &mut Budget::new(work), &stop));
    let (mut gap, mut short) = search(FIRST_WORK)?;
    let mut at_least = gap.gap.lower();
    if matches!(short, Some(scx_surface::Short::Exhausted(_))) {
        let found = gap.witness.as_ref().map(|w| (w.a.point, w.b.point));
        let apart = found.and_then(|(p, q)| Some((p.distance(q), parted_by_a_plane((ra, &fa), (rb, &fb), (p, q))?)));
        match apart {
            Some((distance, apart)) if proved(Some(scx_surface::Short::Precision), apart, distance, &|| largest_coordinate(&[a, b])) => {
                (at_least, short) = (apart, Some(scx_surface::Short::Precision));
            }
            _ => {
                (gap, short) = search(WORK)?;
                at_least = gap.gap.lower();
            }
        }
    }
    let w = gap.witness.ok_or_else(|| KernelError::Failed("measure: the kernel found no closest points".into()))?;
    let (from, to) = (v3(w.a.point), v3(w.b.point));
    let distance = from.dist(to);
    let exact = proved(short, at_least, distance, &|| largest_coordinate(&[a, b]));
    Ok(Some(BodyDistance { distance, from, to, exact, unproved: left_unproved(exact, distance, at_least) }))
}

/// The width (mm) at which [`faces_meet_within`] leaves a gap at the reach undecided, where a
/// share of the reach would be finer: scx's resolution.
const REACH_WIDTH: f64 = 1e-5;

/// Whether trimmed faces `faces` of `a` come within `reach` (mm) of the faces `to` of `b`: the
/// contact search of [`faces_closest`], which ends as soon as the gap is surely above or below the
/// reach. `None` when that is not decided: the gap is the reach to within a thousandth of it (or
/// [`REACH_WIDTH`]), or the search was cut short before it told.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body or a reach that is negative or not finite,
/// [`KernelError::Failed`] when the kernel cannot take either body or answer the query.
pub fn faces_meet_within(a: &Body, faces: &[usize], b: &Body, to: &[usize], reach: f64) -> Result<Option<bool>> {
    if !(reach.is_finite() && reach >= 0.0) {
        return Err(KernelError::Invalid(format!("measure: a reach of {reach} mm")));
    }
    let (Some(ra), Some(rb)) = (exact_body(a)?, exact_body(b)?) else {
        return Err(KernelError::Invalid("measure: a mesh body has no exact faces".into()));
    };
    let fa = faces.iter().map(|&f| a.face_id(f)).collect::<Result<Vec<_>>>()?;
    let fb = to.iter().map(|&f| b.face_id(f)).collect::<Result<Vec<_>>>()?;
    let stop = crate::scx::call_stop();
    let mut budget = Budget::new(WORK);
    let aim = scx_surface::Aim::Decide { allowance: reach, width: (scx_surface::NEAR * reach).max(REACH_WIDTH) };
    let found = match scx_bodyq::faces_contact(ra, &fa, rb, &fb, aim, &mut budget, &stop) {
        Ok(g) => g,
        Err(scx_bodyq::ContactError::Short { reached, .. }) => reached,
        Err(scx_bodyq::ContactError::Query(e)) => return Err(failed(&e)),
    };
    Ok(found.gap.exceeds(reach).map(|past| !past))
}

/// The closest points of `p` and the faces or edges `to` of `b`, as [`edges_closest`] measures
/// them; `from` is `p`. `None` for a mesh body.
///
/// # Errors
///
/// [`KernelError::Failed`] for a B-rep body the kernel can't take, and when the kernel finds no
/// closest point or refuses the solve.
pub fn point_closest(p: Vec3, b: &Body, to: Members) -> Result<Option<BodyDistance>> {
    let Some(rb) = exact_body(b)? else { return Ok(None) };
    let (faces, edges) = members(b, to)?;
    let stop = crate::scx::call_stop();
    let mut budget = Budget::new(WORK);
    let c = scx_bodyq::closest_to_point(rb, &faces, &edges, p3(p), &mut budget, &stop).map_err(|e| failed(&e))?;
    let c = c.ok_or_else(|| KernelError::Failed("measure: the kernel found no closest point".into()))?;
    Ok(Some(BodyDistance { distance: c.distance.mm(), from: p, to: v3(c.point), exact: true, unproved: 0.0 }))
}

/// The point of `b` farthest from `p`, on its exact vertices, edges and trimmed faces; `from` is
/// `p`. `None` for a mesh body. scx has no such search yet (row PF10448), so an exact body is
/// refused by name.
///
/// # Errors
///
/// [`KernelError::Failed`] for a B-rep body the kernel can't take, and `unported` for any other.
pub fn point_farthest(_p: Vec3, b: &Body) -> Result<Option<BodyDistance>> {
    if exact_body(b)?.is_none() {
        return Ok(None);
    }
    Err(crate::scx::gaps::unported(crate::scx::gaps::Gap::Helper, "the point of a body farthest from a point (PF10448)").into())
}

/// The closest points of a bounded line segment and the selected faces or edges of a body.
/// `from` lies on the segment, including its ends. A mesh body gives `None`.
///
/// # Errors
///
/// [`KernelError::Failed`] when the kernel cannot take the body or measure the segment.
pub fn segment_closest(start: Vec3, end: Vec3, body: &Body, to: Members) -> Result<Option<BodyDistance>> {
    let Some(rb) = exact_body(body)? else { return Ok(None) };
    let Ok(line) = scx_curve::Line::new(p3(start), crate::scx::vector([end.x - start.x, end.y - start.y, end.z - start.z])) else {
        // Too short to have a direction: a point.
        return point_closest(start, body, to);
    };
    let (faces, edges) = members(body, to)?;
    let over = Extent1d::new(0.0, 1.0).ok_or_else(|| KernelError::Failed("measure: segment range".into()))?;
    let scale = || largest_coordinate(&[body]).max(largest_of(start)).max(largest_of(end));
    curve_closest(&scx_curve::Curve::Line(line), over, rb, &faces, &edges, body.size(), &scale).map(|s| Some(s.nearest))
}

/// Certified non-boolean test for whether two solid B-rep bodies share no interior volume
/// (pure contact or disjoint, never penetrating), on the whole of a query's work: for modelling,
/// where an undecided pair can change the result. A measurement asks
/// [`interiors_disjoint_measured`].
///
/// Returns `Some(true)` when certified disjoint or flush contact with no interior overlap,
/// `Some(false)` when real interior overlap is proved, and `None` for mesh bodies, bodies the
/// kernel can't take, or undecided geometry.
pub fn interiors_disjoint(a: &Body, b: &Body) -> Option<bool> {
    interiors_disjoint_on(a, b, false)
}

/// [`interiors_disjoint`] for a measurement (Clearance, Interference), which has other tests for a
/// pair it leaves undecided: on [`CERTIFY_WORK`] for each of scx's two queries, and the contact
/// query aimed at the bodies' zone, the only width the interiors' answer reads. On the whole of
/// the work, scx's interference spent 240 s on some far poses of a pin in a plate before giving up,
/// and the contact query as long on two linked rings.
pub fn interiors_disjoint_measured(a: &Body, b: &Body) -> Option<bool> {
    interiors_disjoint_on(a, b, true)
}

fn interiors_disjoint_on(a: &Body, b: &Body, measured: bool) -> Option<bool> {
    let (Some(ra), Some(rb)) = (exact_body(a).ok()?, exact_body(b).ok()?) else {
        return None;
    };
    // scx's interference answers this very question for two solids (PF2681): apart, touching
    // within the coincidence (a pin a hair off its hole), or overlapping. Where it can't say
    // (a sheet, a gap at the coincidence itself), the contact query below decides.
    let told = if measured {
        crate::scx::with_cx_within(CERTIFY_WORK, |cx| scx_boolean::interference(ra, rb, cx))
    } else {
        crate::scx::with_cx(|cx| scx_boolean::interference(ra, rb, cx))
    };
    match told {
        Ok(scx_boolean::Interference::Apart { .. } | scx_boolean::Interference::Touch { .. }) => return Some(true),
        Ok(scx_boolean::Interference::Overlap { .. }) => return Some(false),
        // PF6864: what they share is not proved thinner than the resolution, and scx's own contact
        // search left the interiors open. A finer search is long and settles no more (a pin
        // exactly the resolution off its hole: 90 s), so nothing is known of the pair.
        Err(scx_boolean::BooleanError::Refused(scx_boolean::BooleanRefusal::ThinnerThanResolution { .. })) => return None,
        Err(_) => {}
    }
    let stop = crate::scx::call_stop();
    let (mut budget, asked) = if measured {
        let width = ra.resolution().zone().mm().max(rb.resolution().zone().mm());
        (Budget::new(CERTIFY_WORK), scx_surface::Aim::Width(width))
    } else {
        (Budget::new(WORK), aim(a.size().max(b.size())))
    };
    let contact = scx_bodyq::contact(ra, rb, asked, &mut budget, &stop).ok()?;
    match contact.interiors {
        scx_bodyq::Interiors::Disjoint => Some(true),
        scx_bodyq::Interiors::Overlap => Some(false),
        scx_bodyq::Interiors::Undecided => None,
    }
}

/// The first two of `bodies` (their positions, the lower first) that are solids sharing material.
/// `None` where no two do, or where it could not be worked out: only an overlap found counts.
/// Surface and mesh bodies are passed over, and only solids whose exact boxes meet are compared.
///
/// A body in several pieces is compared piece by piece, as the boolean often
/// fails on pieces that touch; where its pieces can't be told, it is compared whole. The pieces of
/// one body are not compared with each other.
///
/// Bodies that touch share no material, nor do ones into each other by so little that sewing them at
/// `tol` (0: none given) still gives a body of the right volume ([`only_touch`]).
///
/// # Errors
///
/// The watch's or the caller's stop.
pub fn first_overlap(bodies: &[&Body], tol: f64) -> Result<Option<[usize; 2]>> {
    let (mut pieces, mut of) = (Vec::new(), Vec::new());
    for (at, body) in bodies.iter().enumerate().filter(|(_, b)| !b.is_mesh() && !b.is_surface()) {
        let own = solid_pieces(body)?.unwrap_or_else(|| vec![(*body).clone()]);
        of.resize(of.len() + own.len(), at);
        pieces.extend(own);
    }
    let mut pairs: Vec<_> = crate::ops::overlapping_piece_pairs(&pieces)
        .into_iter()
        .filter_map(|[i, j]| Some(([*of.get(i)?, *of.get(j)?], pieces.get(i)?, pieces.get(j)?)))
        .filter(|([a, b], ..)| a != b)
        .collect();
    pairs.sort_by_key(|&(at, ..)| at);
    for (at, a, b) in pairs {
        if share_material(a, b, tol)? {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// Whether two pieces of `body` share material: a solid closed inside another's by a stitch of
/// loose faces at `tol`. `false` too where they only touch or it could not be worked out, as for
/// [`first_overlap`].
///
/// # Errors
///
/// The watch's or the caller's stop.
pub fn pieces_overlap(body: &Body, tol: f64) -> Result<bool> {
    let Some(pieces) = solid_pieces(body)? else { return Ok(false) };
    for [i, j] in crate::ops::overlapping_piece_pairs(&pieces) {
        if let (Some(a), Some(b)) = (pieces.get(i), pieces.get(j))
            && share_material(a, b, tol)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The solids `body` is made of, or `None` where they can't be told. Errors only on a stop. A lump
/// of an scx body is a region of material with every shell round it, so it keeps its voids.
fn solid_pieces(body: &Body) -> Result<Option<Vec<Body>>> {
    match body.lumps() {
        Err(e) if stop(&e) => Err(e),
        Err(e) => {
            log::debug!("overlap: a body could not be cut into its solids: {e}");
            Ok(None)
        }
        Ok(pieces) => Ok(Some(pieces)),
    }
}

/// Whether `e`, or the watch, says to stop.
fn stop(e: &KernelError) -> bool {
    crate::watch::stopped() || matches!(e, KernelError::Stopped(_))
}

/// The most material two solids that touch share, as a share of their volumes together: a stitch
/// counts it twice, so its volume is wrong by as much.
const TOUCH_SHARE: f64 = 1e-5;

/// How far (mm) two solids that touch may be into each other whatever the tolerance.
const TOUCH_DEPTH: f64 = 0.01;

/// Whether two solids sharing the material `shared`, measured as `part`, only touch: they are into
/// each other by no more than a stitch takes for one place anyway (a millionth of their size, or
/// their own tolerance where that is wider), or by no more than [`TOUCH_DEPTH`] or `tol` and so
/// little that the sewn body has the right volume. Parts of an import are often that far off.
///
/// The volume alone can't tell: a thin wire right through a plate shares little with it. Nor can how
/// thick the shared part is: that wire's is as thin as the wire. So no point taken on it may be
/// deeper under the skin of either solid, nor, for a tolerance as wide as a plate is thick, deeper
/// than a quarter of that solid's mean thickness: a pin right through is half the plate deep. Where
/// the depth can't be measured they are taken to overlap.
fn only_touch(part: &crate::MassMeasure, shared: &Body, (a, b): (&Body, &Body), tol: f64) -> Result<bool> {
    let one_place = (1e-6 * a.size().max(b.size()) + 1e-6).max(a.tolerance()).max(b.tolerance());
    // A thin part's area is twice its face's, so it is `2 volume / area` thick.
    if 2.0 * part.volume <= one_place * part.area {
        return Ok(true);
    }
    let depth = if tol.is_finite() { tol.max(TOUCH_DEPTH) } else { TOUCH_DEPTH };
    let (Ok(ma), Ok(mb)) = (crate::measure_mass(a), crate::measure_mass(b)) else { return Ok(false) };
    if part.volume > TOUCH_SHARE * (ma.volume.abs() + mb.volume.abs()) {
        return Ok(false);
    }
    for (solid, m) in [(a, &ma), (b, &mb)] {
        // Its mean thickness is `2 volume / area`, as a thin part's.
        let depth = depth.min(0.5 * m.volume.abs() / m.area);
        match deepest(shared, solid) {
            // As deep as that, to rounding, is within it.
            Ok(d) if d <= depth * (1.0 + 1e-6) + 1e-9 => {}
            Ok(_) => return Ok(false),
            Err(e) if stop(&e) => return Err(e),
            Err(e) => {
                log::debug!("overlap: how deep two solids are into each other could not be measured: {e}");
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// At most about how many nodes of a shared part's mesh [`deepest`] measures from.
const DEPTH_POINTS: usize = 128;

/// How deep `shared`, material of `solid`, lies under its skin: the greatest exact distance to its
/// faces from a corner of `shared`, a point inside each of its faces or a node of its display mesh.
/// An error where a face gives no point or a point no distance.
fn deepest(shared: &Body, solid: &Body) -> Result<f64> {
    let xyz = |p: Vec3| [p.x, p.y, p.z];
    let mut points: Vec<[f64; 3]> = (0..shared.vertex_count()).filter_map(|v| shared.vertex_point(v)).map(xyz).collect();
    for face in 0..shared.face_count() {
        points.push(xyz(shared.point_inside_face(face)?));
    }
    // The nodes of its display mesh lie on its faces and edges.
    let mesh = shared.mesh(&crate::display_tolerance(shared.size()))?;
    let stride = mesh.positions.len().div_ceil(DEPTH_POINTS).max(1);
    points.extend(mesh.positions.iter().step_by(stride).map(|p| xyz(*p)));
    let faces: Vec<usize> = (0..solid.face_count()).collect();
    let found: Option<Vec<f64>> = solid.closest_to_points(&faces, &points)?.into_iter().map(|c| c.map(|c| c.distance)).collect();
    found
        .and_then(|d| d.into_iter().reduce(f64::max))
        .ok_or_else(|| KernelError::Failed("a face of the shared part gave no point, or a point no distance".into()))
}

/// Whether two solids share material when sewn at `tol` ([`first_overlap`]).
fn share_material(a: &Body, b: &Body, tol: f64) -> Result<bool> {
    let disjoint = interiors_disjoint(a, b);
    if disjoint == Some(true) {
        return Ok(false);
    }
    // The certificate leaves most curved overlaps open: the part the two share decides. The boolean
    // can fail or misread a pair in one order of the two only (#31908), so the other is tried too.
    for (first, second) in [(a, b), (b, a)] {
        let shared = crate::validating(crate::Validation::EachStep, || crate::boolean(first, second, crate::BoolOp::Intersect)).0;
        match shared.and_then(|part| part.map(|p| crate::measure_mass(&p).map(|m| (m, p))).transpose()) {
            Ok(Some((part, body))) if !only_touch(&part, &body, (a, b), tol)? => match misread(&part, &body, a, b) {
                None => return Ok(true),
                Some(why) => log::debug!("overlap: {why}"),
            },
            Ok(_) => return Ok(false),
            Err(e) if stop(&e) => return Err(e),
            Err(e) => log::debug!("overlap: the part two solids share could not be made: {e}"),
        }
    }
    Ok(disjoint == Some(false))
}

/// Why `shared`, measured as `part`, can't be what `a` and `b` share, or can't be checked. One as
/// big as the smaller of them is looked at itself: what they share has all its material in both.
fn misread(part: &crate::MassMeasure, shared: &Body, a: &Body, b: &Body) -> Option<String> {
    let (Ok(ma), Ok(mb)) = (crate::measure_mass(a), crate::measure_mass(b)) else {
        return Some("not checked: one of the two solids could not be measured".into());
    };
    if let Some(why) = overlap_out_of_bounds(part.volume, &part.bbox, (ma.volume, &ma.bbox), (mb.volume, &mb.bbox)) {
        return Some(why);
    }
    let whole = part.volume >= ma.volume.abs().min(mb.volume.abs()) * WHOLE_BODY_SHARE;
    match whole.then(|| material_in_both(shared, a, b)).flatten() {
        Some(true) => None,
        Some(false) => Some("not checked: the shared part has material outside one of the two bodies; the boolean misread this pair".into()),
        None => whole_body_overlap_contradicted(part.volume, part.centroid, (ma.volume, mb.volume), a, b),
    }
}

/// Whether the points taken in the material of `shared` all lie inside both `a` and `b` (`true`),
/// or one lies outside either (`false`). `None` when they can't tell: there are none, one lies on
/// a face, or the kernel fails.
fn material_in_both(shared: &Body, a: &Body, b: &Body) -> Option<bool> {
    let points = shared.material_points(WHOLE_BODY_PROBE_FACES).ok()?;
    let mut classes = a.classify_points(&points).ok()?;
    classes.extend(b.classify_points(&points).ok()?);
    if classes.contains(&PointClass::Outside) {
        return Some(false);
    }
    (!classes.is_empty() && classes.iter().all(|&c| c == PointClass::Inside)).then_some(true)
}

/// Why a shared part of this volume and box can't be that of two bodies of these volumes and
/// boxes: it is no bigger than the smaller body and lies inside both boxes. A boolean that
/// misreads a pair can hand back a whole body (#21553). `None`: the part fits.
pub fn overlap_out_of_bounds(volume: f64, bbox: &Aabb3, (va, ba): (f64, &Aabb3), (vb, bb): (f64, &Aabb3)) -> Option<String> {
    let smaller = va.abs().min(vb.abs());
    let size = ba.diagonal().max(bb.diagonal()).max(1.0);
    if volume > smaller * (1.0 + 1e-6) + 1e-9 * size.det_powi(3) {
        return Some(format!(
            "not checked: the shared part measured {volume:.3} mm³, more than the smaller body's {smaller:.3} mm³; the boolean misread this pair"
        ));
    }
    let tol = 1e-6 * size;
    let axes = [
        (bbox.min.x, bbox.max.x, ba.min.x.max(bb.min.x), ba.max.x.min(bb.max.x)),
        (bbox.min.y, bbox.max.y, ba.min.y.max(bb.min.y), ba.max.y.min(bb.max.y)),
        (bbox.min.z, bbox.max.z, ba.min.z.max(bb.min.z), ba.max.z.min(bb.max.z)),
    ];
    if !axes.iter().all(|&(min, max, low, high)| min >= low - tol && max <= high + tol) {
        return Some("not checked: the shared part reaches outside where the two bodies' boxes overlap; the boolean misread this pair".into());
    }
    None
}

/// How many of the smaller body's faces [`whole_body_overlap_contradicted`] probes under at most.
pub const WHOLE_BODY_PROBE_FACES: usize = 64;

/// The share of the smaller body's volume from which an overlap claims the whole of it.
const WHOLE_BODY_SHARE: f64 = 1.0 - 1e-3;

/// Verifies a claimed whole-body overlap (`volume >= 0.999 * min(va, vb)`) via exact point
/// classification: if the boolean claims that essentially all of the smaller body sits inside the
/// other body, at least one point in the smaller body's material must not classify strictly
/// [`PointClass::Outside`] the enclosing body.
///
/// The points are the kernel's, one just under each face of the smaller body
/// ([`Body::material_points`]), so they lie in its material whatever its
/// shape: in the walls of a hollow tube, whose centre and box quarter points all fall in the hole.
/// For these input-body probes only `all_outside` refuses the overlap, because a single outside
/// probe under a tiny protrusion (such as a stem or chamfer tip clearing a plate) does not
/// contradict a genuine 99.99%+ overlap. When the overlap claims 99.99%+ of the smaller body, the
/// measured overlap's own `centroid` is also checked: it speaks against the claim if it lies
/// strictly inside the smaller body yet strictly outside the other body.
///
/// Such points do not refuse an overlap that is short of the whole smaller body when they may lie
/// in just the part it leaves out, such as a thin bore of the other body through a ball's centre
/// ([`centre_left_out`]).
///
/// When no material point can be sampled (or `material_points` fails), the pair is reported as not
/// checked rather than silently accepted.
pub fn whole_body_overlap_contradicted(volume: f64, centroid: Vec3, (va, vb): (f64, f64), a: &Body, b: &Body) -> Option<String> {
    let smaller_vol = va.abs().min(vb.abs());
    if !smaller_vol.is_finite() || smaller_vol <= 0.0 || volume < smaller_vol * WHOLE_BODY_SHARE {
        return None;
    }
    let (inner, outer) = if va.abs() <= vb.abs() { (a, b) } else { (b, a) };
    if inner.is_mesh() || outer.is_mesh() || inner.is_surface() || outer.is_surface() {
        return None;
    }
    let interior = match inner.material_points(WHOLE_BODY_PROBE_FACES) {
        Ok(points) if !points.is_empty() => points,
        Ok(_) => {
            return Some(
                "not checked: the shared part equals the whole smaller body, yet no material point of the smaller body could be sampled to verify it"
                    .into(),
            );
        }
        Err(e) => {
            return Some(format!("not checked: the shared part equals the whole smaller body, and sampling its material points failed ({e})"));
        }
    };
    // A failed or cancelled classification leaves the claim unverified, like failed sampling above; no
    // exact body reaches this error in a test without a stub kernel.
    let outer_classes = match outer.classify_points(&interior) {
        Ok(classes) => classes,
        Err(e) => {
            return Some(format!(
                "not checked: the shared part equals the whole smaller body, and classifying its material points against the other body failed ({e})"
            ));
        }
    };
    let all_outside = outer_classes.iter().all(|&c| c == PointClass::Outside);
    let centroid_outside = (all_outside || volume >= smaller_vol * (1.0 - 1e-4))
        && centroid.is_finite()
        && inner.classify_point(centroid).ok() == Some(PointClass::Inside)
        && outer.classify_point(centroid).ok() == Some(PointClass::Outside);
    let may_be_left_out = centroid_outside && centre_left_out(centroid, smaller_vol - volume, inner, outer);
    if (all_outside || centroid_outside) && !may_be_left_out {
        return Some(
            "not checked: the shared part equals the whole smaller body, yet its interior points classify outside the other body; the boolean misread this pair"
                .into(),
        );
    }
    None
}

/// Whether `centre`, inside `inner` and outside `outer`, may lie in just the volume `left_out` of
/// `inner` that their overlap leaves out. A face of `outer` must then lie in the material of
/// `inner`, so nearer than any of `inner` (none does for a pin in its bore), and the ball up to
/// it, which they surely do not share, must fit in `left_out`: twice as much, for rounding, as a
/// closed ball-shaped void is just such a ball. `false` too when nothing is left out, to the
/// accuracy of measured volumes, or a distance can't be found.
fn centre_left_out(centre: Vec3, left_out: f64, inner: &Body, outer: &Body) -> bool {
    let to_faces = |body: &Body| {
        let faces: Vec<usize> = (0..body.face_count()).collect();
        point_closest(centre, body, Members::Faces(&faces)).ok().flatten().map(|d| d.distance)
    };
    let (Some(to_inner), Some(to_outer)) = (to_faces(inner), to_faces(outer)) else { return false };
    let ball = 4.0 / 3.0 * std::f64::consts::PI * to_outer.det_powi(3);
    to_outer < to_inner * (1.0 - 1e-6) && ball <= 2.0 * left_out
}

/// Whether what two solids share is too thin for scx to say that it is anything at all (PF6864):
/// they meet within the resolution, and it can prove neither an overlap nor none.
pub fn overlap_too_thin_to_tell(a: &Body, b: &Body) -> bool {
    let (Ok(Some(ra)), Ok(Some(rb))) = (exact_body(a), exact_body(b)) else { return false };
    let told = crate::scx::with_cx(|cx| scx_boolean::interference(ra, rb, cx));
    matches!(told, Err(scx_boolean::BooleanError::Refused(scx_boolean::BooleanRefusal::ThinnerThanResolution { .. })))
}

/// Work units of one scx query that one of [`solid_gap_at`]'s polls stands for: main's allowance of
/// 1536 polls a pair is then a search of a few hundredths of a second, half a second at most.
const GAP_POLL: u64 = 16;

/// The width (mm) a gap to report is closed to where that takes little more work: a design's tolerance.
const GAP_FINE: f64 = 1e-6;

/// The gap between two placed solids (main's `solid_gap_at`, #36159), by scx's certified contact
/// search: its distance to within `precision` (mm), with the error the search proves and a point
/// of each solid, in world coordinates, that far apart. Solids that overlap have a gap of 0.
/// [`BodyGap::Apart`] where the gap is proved above `cutoff` (which may be infinite), and
/// [`BodyGap::WorkLimit`] where it is not decided: `remaining` polls ran out (each stands for
/// [`GAP_POLL`] of scx's work units), whether the solids overlap is not proved, or the
/// coordinates are too coarse for `precision`. Two solids within `precision` of each other have a gap
/// between 0 and that distance either way, so they are always told.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body, a placement that is not a finite affine matrix, a
/// `precision` that is not finite and positive or a `cutoff` that is negative or not a number;
/// [`KernelError::Stopped`] when the work is stopped; [`KernelError::Failed`] for a body or a query
/// scx refuses.
pub fn solid_gap_at(
    (a, a_frame): (&Body, &[[f64; 4]; 4]),
    (b, b_frame): (&Body, &[[f64; 4]; 4]),
    precision: f64,
    cutoff: f64,
    remaining: &mut usize,
) -> Result<BodyGap> {
    const WHAT: &str = "gap measurement";
    if a.is_mesh() || b.is_mesh() {
        return Err(KernelError::Invalid("a solid gap requires two B-rep bodies".into()));
    }
    let invalid = || KernelError::Invalid("a gap needs valid placements, positive precision and a non-negative cutoff".into());
    if !(precision.is_finite() && precision > 0.0) || cutoff.is_nan() || cutoff < 0.0 {
        return Err(invalid());
    }
    // Their common translation is cancelled before the solids are moved: at a distant placement
    // the rounded world coordinates lose a small clearance.
    let ([near_a, near_b], rounding) = recentred_pair(a_frame, b_frame).map_err(|_| invalid())?;
    let (pa, pb) = (crate::transform_matrix(a, near_a)?, crate::transform_matrix(b, near_b)?);
    let grown = |x: &Body| x.exact_bounds().map(|bounds| bounds.inflated(x.tolerance() + rounding));
    if cutoff.is_finite() && grown(&pa)?.distance_to_box(&grown(&pb)?) > cutoff {
        return Ok(BodyGap::Apart);
    }
    if *remaining == 0 {
        return Ok(BodyGap::WorkLimit);
    }
    let (ra, rb) = (pa.scx()?, pb.scx()?);
    let stop = crate::scx::call_stop();
    let mut budget = Budget::new(WORK.min(GAP_POLL.saturating_mul(*remaining as u64)));
    let aim = if cutoff.is_finite() { scx_surface::Aim::Bound { allowance: cutoff, width: precision } } else { scx_surface::Aim::Width(precision) };
    let mut found = guard(WHAT, || Ok(scx_bodyq::contact(ra, rb, aim, &mut budget, &stop)))?;
    // A gap to report, not a contact to find: closed to what a design holds where that takes
    // little more work, as main's search ends far inside the precision asked for.
    if cutoff.is_infinite()
        && let Ok(contact) = &found
        && contact.interiors == scx_bodyq::Interiors::Disjoint
        && contact.closest.gap.upper() - contact.closest.gap.lower() > GAP_FINE
    {
        let left = (*remaining as u64).saturating_mul(GAP_POLL).saturating_sub(budget.used());
        let mut finer = Budget::new(left.min(budget.used().saturating_mul(4).max(64 * GAP_POLL)));
        let again = guard(WHAT, || Ok(scx_bodyq::contact(ra, rb, scx_surface::Aim::Width(GAP_FINE), &mut finer, &stop)))?;
        *remaining = remaining.saturating_sub(usize::try_from(finer.used().div_ceil(GAP_POLL)).unwrap_or(usize::MAX));
        if let Ok(closer) = again
            && closer.interiors == scx_bodyq::Interiors::Disjoint
        {
            found = Ok(closer);
        }
    }
    // At least one poll: a search that spends none still set the pair up.
    let polls = usize::try_from(budget.used().div_ceil(GAP_POLL)).unwrap_or(usize::MAX);
    *remaining = remaining.saturating_sub(polls.max(1));
    let world = |p: Vec3| {
        let [x, y, z, _] = a_frame[3];
        p + Vec3::new(x, y, z)
    };
    // Boundaries within the precision of each other: the gap is between 0 and that distance,
    // also where the search does not tell whether the solids only touch.
    let touching = |witness: Option<scx_bodyq::Witness>| {
        let w = witness?;
        let (p, q) = (v3(w.a.point), v3(w.b.point));
        let distance = p.dist(q);
        (distance <= precision).then(|| BodyGap::Within { distance, error: distance + rounding, at: [world(p), world(q)] })
    };
    let contact = match found {
        Ok(contact) => contact,
        Err(scx_bodyq::ContactError::Short { why: scx_surface::Short::Stopped, .. }) => {
            return Err(KernelError::Stopped(format!("{WHAT} cancelled")));
        }
        Err(scx_bodyq::ContactError::Short { reached, .. }) => return Ok(touching(reached.witness).unwrap_or(BodyGap::WorkLimit)),
        Err(scx_bodyq::ContactError::Query(e)) => return Err(failed(&e)),
    };
    let gap = contact.closest.gap;
    match contact.interiors {
        scx_bodyq::Interiors::Undecided => Ok(touching(contact.closest.witness).unwrap_or(BodyGap::WorkLimit)),
        scx_bodyq::Interiors::Disjoint if gap.lower() > cutoff + rounding => Ok(BodyGap::Apart),
        scx_bodyq::Interiors::Disjoint => {
            let Some(w) = contact.closest.witness else { return Ok(BodyGap::WorkLimit) };
            let distance = v3(w.a.point).dist(v3(w.b.point));
            Ok(BodyGap::Within { distance, error: (distance - gap.lower()).max(0.0) + rounding, at: [world(v3(w.a.point)), world(v3(w.b.point))] })
        }
        scx_bodyq::Interiors::Overlap => {
            // A point of one's boundary that is in the other, for both: where the boundaries cross
            // the witness itself, else the one inside the other. A search that ends as soon as the
            // boundaries are past the cutoff has no witness: one solid, or a shell of it, is then
            // inside the other, and with it every point of a face.
            let of_face = |inner: &Body, outer: &Body| {
                (0..inner.face_count()).filter_map(|face| inner.point_inside_face(face).ok()).find(|&p| outer.contains(p))
            };
            let witness = contact.closest.witness.and_then(|w| {
                let (p, q) = (v3(w.a.point), v3(w.b.point));
                if pb.contains(p) { Some(p) } else { pa.contains(q).then_some(q) }
            });
            let Some(at) = witness.or_else(|| of_face(&pa, &pb)).or_else(|| of_face(&pb, &pa)) else { return Ok(BodyGap::WorkLimit) };
            Ok(BodyGap::Within { distance: 0.0, error: 0.0, at: [world(at), world(at)] })
        }
    }
}

/// How deep two placed solids pass into each other (main's `penetration_at`, retest batch #4740: the
/// contact sweep's depth): the greatest depth either body's boundary reaches inside the other,
/// enclosed in a [`Penetration::Bracket`], with `a` placed by `a_frame` and `b` by `b_frame`.
///
/// On scx, from `scx_boolean::interference` of the placed solids: apart or touching is
/// `[0, 0]`; overlapping is `[0, upper]` with `upper` the top of scx's bracket on the shortest
/// translation that separates them, which bounds the boundary depth from above (a boundary point
/// of one body `d` inside the other stays inside it under any translation shorter than `d`). scx
/// gives no lower bound on the boundary depth itself, so the lower end is 0 and a caller that needs
/// one decides by shared volume (as main does for its own undecided pairs). A query scx cannot
/// answer (a sheet, an unsupported case) is [`Penetration::Undecided`]; scx's budget running out
/// is [`Penetration::WorkLimit`]. Each exact query is one unit of `remaining`. Unlike main, the
/// placements are not recentred first (main's cad-geom `affine::recenter_pair`): scx measures the
/// solids where the frames put them.
///
/// # Errors
/// [`KernelError::Invalid`] for a `tol` that is not finite and positive; [`KernelError::Stopped`]
/// when the work is stopped; a mesh body's or a placement's errors.
pub fn penetration_at(a: &Body, a_frame: &[[f64; 4]; 4], b: &Body, b_frame: &[[f64; 4]; 4], tol: f64, remaining: &mut usize) -> Result<Penetration> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(KernelError::Invalid("contact tolerance must be finite and positive".into()));
    }
    if a.is_mesh() || b.is_mesh() {
        return Err(KernelError::Failed("penetration requires two B-rep bodies".into()));
    }
    // A boundary's depth inside a body is a closed solid's: scx's interference measures solids,
    // and an open sheet bounds no inside, so a pair with one has no depth bracket (as main's
    // search gives none) and its caller decides it otherwise.
    if a.is_surface() || b.is_surface() {
        return Ok(Penetration::Undecided);
    }
    let (pa, pb) = (crate::transform_matrix(a, *a_frame)?, crate::transform_matrix(b, *b_frame)?);
    let grown = |x: &Body| x.exact_bounds().map(|bb| bb.inflated(2.0 * x.tolerance()));
    if !grown(&pa)?.meets(&grown(&pb)?) {
        return Ok(Penetration::Bracket([0.0, 0.0]));
    }
    let Some(left) = remaining.checked_sub(1) else { return Ok(Penetration::WorkLimit) };
    *remaining = left;
    let (ra, rb) = (pa.scx()?, pb.scx()?);
    match guard("penetration", || Ok(crate::scx::with_cx(|cx| scx_boolean::interference(ra, rb, cx))))? {
        Ok(scx_boolean::Interference::Apart { .. } | scx_boolean::Interference::Touch { .. }) => Ok(Penetration::Bracket([0.0, 0.0])),
        Ok(scx_boolean::Interference::Overlap { depth }) => Ok(Penetration::Bracket([0.0, depth.upper()])),
        Err(scx_boolean::BooleanError::Cancelled) => Err(KernelError::Stopped("penetration cancelled".into())),
        Err(scx_boolean::BooleanError::Exhausted { .. }) => Ok(Penetration::WorkLimit),
        Err(_) => Ok(Penetration::Undecided),
    }
}

/// Both placements moved by the translation that takes `a`'s translation to the origin, and an
/// upper bound on how far rounding put `b`'s moved translation from the exact difference of the
/// two (main's cad-geom `affine::recenter_pair`): a pair placed far from the origin is measured
/// near it, where its coordinates keep their small gaps. scx's `Affine::recentred_pair`, on the
/// kernel's 4×4 matrices (rows 0 to 2 the axes' images, row 3 the translation).
///
/// # Errors
/// [`KernelError::Invalid`] for a matrix whose fourth column is not `(0, 0, 0, 1)`, a number
/// that is not finite, or a moved placement or bound that is not finite.
pub fn recentred_pair(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> Result<([[[f64; 4]; 4]; 2], f64)> {
    use scx_num::math::Affine;
    let refused = |e: scx_num::error::NumError| KernelError::Invalid(format!("recentred placements: {e}"));
    let (a, b) = (Affine::try_from(*a).map_err(refused)?, Affine::try_from(*b).map_err(refused)?);
    let ([a, b], error) = Affine::recentred_pair(&a, &b).map_err(refused)?;
    Ok(([a.into(), b.into()], error))
}

/// `body`'s exact B-rep for a measurement: `None` for a mesh body, whose triangles are its
/// geometry, and an error for a B-rep body the kernel can't take, which is never measured on its
/// display mesh instead.
fn exact_body(body: &Body) -> Result<Option<&Brep>> {
    if body.is_mesh() {
        return Ok(None);
    }
    body.scx().map(Some)
}

/// The scx face and edge ids of `to`.
fn members(body: &Body, to: Members) -> Result<(Vec<FaceId>, Vec<EdgeId>)> {
    Ok(match to {
        Members::Faces(faces) => (faces.iter().map(|&f| body.face_id(f)).collect::<Result<_>>()?, Vec::new()),
        Members::Edges(edges) => (Vec::new(), edges.iter().map(|&e| body.edge_id(e)).collect::<Result<_>>()?),
    })
}

fn failed(e: &scx_bodyq::BodyqError) -> KernelError {
    KernelError::Failed(format!("measure: {e}"))
}

#[cfg(test)]
#[path = "distance_tests.rs"]
mod tests;
