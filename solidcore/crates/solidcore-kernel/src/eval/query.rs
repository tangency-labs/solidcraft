//! Exact queries on a B-rep record: points and tangents along its edges, how far a point is from
//! an edge, where a point lies on its faces and which way they face there, and which faces a ray
//! meets. Every answer comes from the record's own curves, surfaces and pcurves in the kernel's
//! evaluation types ([`Curve`], [`Surface`], [`Curve2`]); nothing here meshes the body. Build a
//! [`Query`] once per record: it keeps each curve and surface ready to evaluate.
//!
//! The record reaches the kernel as plain data ([`Record`]): `solidcore-ops`' `query` copies an
//! application's record into it through `solidcore-convert`.
//!
//! Not upstream: SolidCraft's record queries (`crates/feature-sheet-metal/src/query.rs`, from
//! `crates/geom/src/brep/query.rs`, MIT OR Apache-2.0), moved into the kernel with the sheet
//! development so that the application computes no geometry (docs/layers.md §1). A pcurve's or
//! edge's Bézier pieces come from the kernel's knot insertion (NLib's segment extraction and
//! Bézier decomposition) where SolidCraft used its own.
//!
//! What is exact and what is not: whether a point lies inside a face's loops is decided on its
//! pcurves' Bézier pieces exactly, or refused ([`crate::prism::profile::Loop2::holds`]); whether
//! it lies near an edge, on the edge's Bézier pieces by their hulls; a ray meets planes,
//! cylinders, cones and spheres in closed form and refuses the other surfaces. A point's
//! parameters on a surface are the evaluator's projection, and an edge's points
//! ([`Query::edge_points`]) are sampled to a sag.
//!
//! Deviations: none (no upstream counterpart). No recursion: [`ray_crossings`] and [`near`] halve
//! on explicit stacks, at most [`MAX_HALVINGS`] deep and [`MAX_PIECES`] in all.

// A comparison that is not true takes the refusing branch, so a NaN is refused too.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::math::det;
use std::cell::OnceCell;

use super::vec::{VecExt, v3};
use super::{Curve, Curve2, CurveEval, Surface, SurfaceEval, form};
use crate::math::{Vec2, Vec3};
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::prism::profile::{Loop2, MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Seg2};

/// Most pieces an edge is cut into by [`Query::edge_points`].
const MAX_EDGE_POINTS: usize = 4096;
/// Most halvings of one piece of an edge in [`Query::edge_points`].
const MAX_DEPTH: u32 = 16;
/// Newton steps of [`Query::edge_distance`].
const MAX_NEWTON: usize = 32;
/// Most halvings of one Bézier piece of an edge while [`near`] or [`ray_crossings`] decides: past
/// them a piece lies within rounding of its chord.
const MAX_HALVINGS: u32 = 52;
/// Most pieces [`near`] halves for one Bézier piece of an edge.
const MAX_PIECES: usize = 1 << 14;
/// The highest degree of a spline whose pieces are read.
const MAX_DEGREE: usize = super::spline::MAX_SPLINE_DEGREE;
/// The most knots of a spline whose pieces are read, its clamping included. A record spline of
/// `131_072` controls has at most degree 16, so at most `131_089` knots; `262_144` covers that.
const MAX_KNOTS: usize = 1 << 18;
/// Furthest a control point may be from the origin along any axis (mm) for its spline's pieces
/// to be read.
const MAX_COORDINATE: f64 = 1e12;

/// A homogeneous control point `[x w, y w, z w, w]`.
type Hom = [f64; 4];

/// A curve's Bézier pieces, each its homogeneous control points.
type Pieces = Vec<Vec<Hom>>;

/// A curve's Bézier pieces, each with the span of the parameter it covers and its homogeneous
/// control points `[x w, y w, z w, w]`.
pub(crate) type Spans = Vec<([f64; 2], Vec<[f64; 4]>)>;

/// An edge of a [`Record`]: the curve its interval is on (`None` where it could not be read), its
/// interval, and the faces it bounds, once for each time a loop uses it.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    /// The curve the edge's interval is on: its NURBS form where it has one.
    pub curve: Option<Curve>,
    /// The edge's interval, from its start vertex to its end vertex.
    pub interval: [f64; 2],
    /// The faces it bounds, once per use (a periodic face's seam twice).
    pub faces: Vec<usize>,
}

/// One oriented edge of a face's loop: its edge, whether the loop runs along it, and its pcurve.
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    /// Into the record's edges.
    pub edge: usize,
    /// Whether the loop runs along the edge.
    pub forward: bool,
    /// The edge in the face's parameters, on the edge's interval.
    pub pcurve: Curve2,
}

/// A face's loop: a single vertex (its point, where the record has it), or edge uses.
#[derive(Clone, Debug, PartialEq)]
pub enum Loop {
    /// A vertex loop's point.
    Vertex(Option<[f64; 3]>),
    /// An edge loop's uses, in the order it runs.
    Edges(Vec<Use>),
}

/// A face of a [`Record`].
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// The surface the face's parameters are on: its NURBS form where it has one (`None` where it
    /// could not be read).
    pub parameters: Option<Surface>,
    /// What the face is, as its producer names it (`None` where the kernel has no surface of
    /// that kind): a ray meets this one.
    pub surface: Option<Surface>,
    /// The modelled rectangle in its parameters, `[[u0, u1], [v0, v1]]`.
    pub domain: [[f64; 2]; 2],
    /// Whether its shell uses it along its natural normal (`None` for a face no shell lists).
    pub forward: Option<bool>,
    /// Its loops.
    pub loops: Vec<Loop>,
}

/// A B-rep record as the queries read it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Record {
    /// The edges.
    pub edges: Vec<Edge>,
    /// The faces.
    pub faces: Vec<Face>,
}

/// A record ready for exact queries (see the module docs).
#[derive(Debug)]
pub struct Query {
    record: Record,
    curves: Vec<Option<CurveEval>>,
    surfaces: Vec<Option<SurfaceEval>>,
    /// Each face's edge loops in its own parameters, as the Bézier pieces of their pcurves
    /// ([`Query::trim_loops`]), read when first asked for.
    trims: Vec<OnceCell<Option<Vec<Pieces>>>>,
    /// Each edge's Bézier pieces in space ([`Query::edge_form`]), read when first asked for.
    forms: Vec<OnceCell<Option<Pieces>>>,
}

impl Query {
    /// The record made ready: each curve and surface set up to evaluate.
    #[must_use]
    pub fn new(record: Record) -> Query {
        let curves = record
            .edges
            .iter()
            .map(|e| e.curve.as_ref().and_then(|c| CurveEval::new(c).ok()))
            .collect();
        let surfaces = record
            .faces
            .iter()
            .map(|f| f.parameters.as_ref().and_then(|s| SurfaceEval::new(s).ok()))
            .collect();
        let trims = record.faces.iter().map(|_| OnceCell::new()).collect();
        let forms = record.edges.iter().map(|_| OnceCell::new()).collect();
        Query {
            record,
            curves,
            surfaces,
            trims,
            forms,
        }
    }

    /// The record it reads.
    #[must_use]
    pub fn record(&self) -> &Record {
        &self.record
    }

    /// Edge `e`'s point and derivative at `t` on its parameter. `None` for a traced
    /// intersection curve (its tangent is not held).
    #[must_use]
    pub fn edge_at(&self, e: usize, t: f64) -> Option<(Vec3, Vec3)> {
        self.curves.get(e)?.as_ref()?.derivs(t)
    }

    /// Edge `e`'s interval on its parameter, from its start vertex to its end vertex.
    #[must_use]
    pub fn edge_interval(&self, e: usize) -> Option<[f64; 2]> {
        Some(self.record.edges.get(e)?.interval)
    }

    /// The faces edge `e` bounds, once for each time a loop uses it.
    #[must_use]
    pub fn edge_faces(&self, e: usize) -> Vec<usize> {
        self.record
            .edges
            .get(e)
            .map_or_else(Vec::new, |edge| edge.faces.clone())
    }

    /// Points of edge `e` from its start to its end, each with its parameter: the ends, and
    /// between them as many as keep the curve within `sag` mm of the chord between two
    /// neighbours and turning less than a twentieth of a turn between them. A line is its two
    /// ends. A sample, not a bound.
    #[must_use]
    pub fn edge_points(&self, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>> {
        let curve = self.curves.get(e)?.as_ref()?;
        let [t0, t1] = self.edge_interval(e)?;
        let at = |t: f64| curve.point(t);
        let (p0, p1) = (at(t0)?, at(t1)?);
        if matches!(curve, CurveEval::Line { .. }) {
            return Some(vec![(t0, p0), (t1, p1)]);
        }
        let sag = sag.max(1e-12);
        let turn = det::cos(std::f64::consts::TAU / 20.0);
        let mut out = vec![(t0, p0)];
        // Pieces still to look at; the last pushed is looked at first, so pushing the right half
        // before the left keeps the output in order.
        let mut todo = vec![(t0, p0, t1, p1, 0u32)];
        while let Some((a, pa, b, pb, depth)) = todo.pop() {
            let m = 0.5 * (a + b);
            let pm = at(m)?;
            let chord = pb - pa;
            let off = if chord.len() > 0.0 {
                (pm - pa).cross(chord).len() / chord.len()
            } else {
                pm.dist(pa)
            };
            let bent = match (curve.derivs(a), curve.derivs(b)) {
                (Some((_, da)), Some((_, db))) => da
                    .normalized()
                    .zip(db.normalized())
                    .is_none_or(|(x, y)| x.dot(y) < turn),
                _ => false,
            };
            if (off > sag || bent || (depth == 0 && pa.dist(pb) <= sag))
                && depth < MAX_DEPTH
                && out.len() + todo.len() < MAX_EDGE_POINTS
            {
                todo.push((m, pm, b, pb, depth + 1));
                todo.push((a, pa, m, pm, depth + 1));
            } else {
                out.push((b, pb));
            }
        }
        Some(out)
    }

    /// How far `p` is from edge `e`: from its nearest point, found from the nearest of its
    /// [`Query::edge_points`] and Newton's method on the curve itself.
    #[must_use]
    pub fn edge_distance(&self, e: usize, p: Vec3, sag: f64) -> Option<f64> {
        self.edge_closest_point(e, p, sag).map(|(d, _)| d)
    }

    /// Nearest point on edge `e` to `p` and its distance, found from the nearest of its
    /// [`Query::edge_points`] and Newton's method on the curve itself.
    #[must_use]
    pub fn edge_closest_point(&self, e: usize, p: Vec3, sag: f64) -> Option<(f64, Vec3)> {
        let points = self.edge_points(e, sag)?;
        let [t0, t1] = self.edge_interval(e)?;
        let (mut t, mut best, mut best_q) = points
            .iter()
            .map(|(t, q)| (*t, q.dist(p), *q))
            .min_by(|x, y| x.1.total_cmp(&y.1))?;
        for _ in 0..MAX_NEWTON {
            let Some((q, d)) = self.edge_at(e, t) else {
                break;
            };
            let dist = q.dist(p);
            if dist < best {
                best = dist;
                best_q = q;
            }
            let dd = d.dot(d);
            if !(dd > 1e-300) {
                break;
            }
            // Held to the interval (a step that is not a number stays one, and ends the walk).
            let next = t - (q - p).dot(d) / dd;
            let next = if next < t0 {
                t0
            } else if next > t1 {
                t1
            } else {
                next
            };
            if (next - t).abs() <= 1e-15 * (1.0 + t.abs()) {
                break;
            }
            t = next;
        }
        Some((best, best_q))
    }

    /// The exact point on face `f`'s parameter surface at `uv`.
    #[must_use]
    pub fn face_point(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        self.surfaces.get(f)?.as_ref()?.point(uv)
    }

    /// The parameters on face `f` of `p`, a point within `accept` mm of its surface, brought
    /// into the face's own domain where the surface turns round.
    #[must_use]
    pub fn face_uv(&self, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        let s = self.surfaces.get(f)?.as_ref()?;
        let face = self.record.faces.get(f)?;
        let mut uv = s.project(p, None, accept)?;
        // A plane's projection takes any point: this one must lie on the surface.
        if !s.point(uv).is_some_and(|q| q.dist(p) <= accept) {
            return None;
        }
        let periods = s.domain().period;
        for (k, slot) in uv.iter_mut().enumerate() {
            if let (Some(period), Some([lo, hi])) =
                (periods.get(k).copied().flatten(), face.domain.get(k))
            {
                let middle = 0.5 * (lo + hi);
                *slot += ((middle - *slot) / period).round() * period;
            }
        }
        Some(uv)
    }

    /// Face `f`'s unit normal at its parameters `uv`, out of the material: the natural normal,
    /// turned where the face's shell uses the face against it.
    #[must_use]
    pub fn face_normal(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        let (_, su, sv) = self.surfaces.get(f)?.as_ref()?.derivs(uv[0], uv[1])?;
        let n = su.cross(sv).normalized()?;
        Some(if self.record.faces.get(f)?.forward? {
            n
        } else {
            -n
        })
    }

    /// Whether `p` lies on face `f`: within `accept` mm of its surface, and inside its loops
    /// or within `accept` mm of one of them in space (a face holds its own edges).
    #[must_use]
    pub fn face_contains(&self, f: usize, p: Vec3, accept: f64) -> bool {
        self.face_uv(f, p, accept)
            .is_some_and(|uv| self.inside(f, uv) == Some(true) || self.on_loops(f, p, accept))
    }

    /// Whether `p`, a point of face `f`'s surface, lies on the face, as [`Query::face_contains`]
    /// decides it, or `None` where that cannot be decided. When the net's search finds no point
    /// of it within `accept` of `p`, that is no proof (its starts can miss a basin): `p` is off
    /// the net, and so off the face, only where the net's whole surface lies away from it (the
    /// box of its control points, grown by `accept`, [`enclosing_box`]) and the face's domain lies
    /// within the net's; `None` otherwise, as where the net cannot be read. On the net: inside
    /// its loops (read first: an inside point needs no look at the edges), or on one of its
    /// edges; `None` where its loops cannot be read (or refuse, `p` on one within rounding) and
    /// `p` is on none of its edges. With no edge loops at all: on it for a closed surface (a
    /// sphere, a torus), `None` for any other.
    fn face_holds(&self, f: usize, p: Vec3, accept: f64) -> Option<bool> {
        let s = self.surfaces.get(f)?.as_ref()?;
        let face = self.record.faces.get(f)?;
        if s.project(p, None, accept).is_none() {
            let within = s
                .domain()
                .range
                .iter()
                .zip(&face.domain)
                .all(|(r, [lo, hi])| match r {
                    None => true,
                    Some((a, b)) => {
                        let slack = 1e-9 * (b - a).abs() + 1e-12;
                        *lo >= a - slack && *hi <= b + slack
                    }
                });
            let away = face
                .parameters
                .as_ref()
                .and_then(enclosing_box)
                .is_some_and(|(lo, hi)| outside_box(p, lo, hi, accept));
            return (within && away).then_some(false);
        }
        // A face with no edge loops (a ball cavity read from a vertex loop, or none) is the whole
        // of its surface when that closes on itself (a sphere, a torus): every point of it is
        // on the face. Any other surface cannot say where such a face ends.
        if !face.loops.iter().any(|l| matches!(l, Loop::Edges(_))) {
            return matches!(
                face.surface,
                Some(Surface::Sphere { .. } | Surface::Torus { .. })
            )
            .then_some(true);
        }
        let uv = self.face_uv(f, p, accept)?;
        match self.inside(f, uv) {
            Some(true) => Some(true),
            _ if self.on_loops(f, p, accept) => Some(true),
            other => other,
        }
    }

    /// The faces `p` lies on (see [`Query::face_contains`]), nearest first, each with how far
    /// `p` is from it.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        let mut out: Vec<(f64, usize)> = (0..self.record.faces.len())
            .filter_map(|f| {
                let uv = self.face_uv(f, p, accept)?;
                let q = self.surfaces.get(f)?.as_ref()?.point(uv)?;
                (self.inside(f, uv) == Some(true) || self.on_loops(f, p, accept))
                    .then_some((q.dist(p), f))
            })
            .collect();
        out.sort_by(|x, y| x.0.total_cmp(&y.0));
        out
    }

    /// The faces that face against the curves `samples` lie on, ascending. A sample is a point on
    /// a curve and the curve's direction there; a face through it is meant to face along that
    /// direction crossed with `normal`, as an extruded sheet's walls face (out of a region whose
    /// outer loop runs counter-clockwise about `normal`). Each face `p` lies on ([`Query::faces_at`]
    /// within `accept` mm) is judged there by its normal out of the material, the judgements of a
    /// face are summed, and a face whose sum is below zero faces against them. A face no sample
    /// lies on, a sample whose direction is along `normal` and a face with no normal there say
    /// nothing.
    #[must_use]
    pub fn faces_against(&self, normal: Vec3, samples: &[(Vec3, Vec3)], accept: f64) -> Vec<usize> {
        let mut votes = vec![0.0f64; self.record.faces.len()];
        for (p, d) in samples {
            let Some(want) = d.cross(normal).normalized() else {
                continue;
            };
            for (_, f) in self.faces_at(*p, accept) {
                let Some(n) = self
                    .face_uv(f, *p, accept)
                    .and_then(|uv| self.face_normal(f, uv))
                else {
                    continue;
                };
                if let Some(v) = votes.get_mut(f) {
                    *v += n.dot(want);
                }
            }
        }
        votes
            .iter()
            .enumerate()
            .filter(|(_, v)| **v < 0.0)
            .map(|(f, _)| f)
            .collect()
    }

    /// Where the ray from `o` along `d` meets the faces ahead of `o` (further than `accept`, and no
    /// further than `reach`; `f64::INFINITY` for the whole ray):
    /// each meeting's distance along `d` (a unit vector), face and point, nearest first. Faces on
    /// planes, cylinders, cones and spheres (a ball patch's sphere too) are met exactly. A face on
    /// a torus, a spline, a revolution or a blend is not met exactly here yet, and an answer
    /// without it could miss a meeting, unless the ray passes clear of a box the whole surface
    /// lies in ([`enclosing_box`]: a spline's control points, a torus's sphere), which proves it
    /// meets no point of the face: such a face is left out, and the answer is still exact. A
    /// `reach` no further than `accept` holds no meeting: the answer is empty.
    ///
    /// # Errors
    /// The first face the ray cannot meet exactly and may reach: its enclosing box (grown by
    /// `accept`) meets the ray within `reach`, or it has none; or a face whose surface (a plane,
    /// a cylinder, any the ray meets exactly) it meets within `reach` where the face cannot say
    /// whether the point is on it: its parameters or its loops cannot be read, or its parameter
    /// net's search finds no point there while the net's box does not rule one out.
    pub fn ray(
        &self,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
    ) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        match self.ray_known(o, d, accept, reach) {
            (_, Some(f)) => Err(f),
            (out, None) => Ok(out),
        }
    }

    /// As [`Query::ray`], but answering what it can: the meetings with every face the ray meets
    /// exactly (or rules out by its box), nearest first, and the first face it can neither meet
    /// exactly nor rule out, if any: a freeform face whose box the ray reaches, or a face whose
    /// surface it meets where the face cannot say whether the point is on it (its parameters or
    /// its loops cannot be read). The meetings are exact and complete for the faces they cover;
    /// with a face left untested, one of its meetings could come before any of them. A caller
    /// that only needs to know whether some face lies on the ray (a blocker) can take a meeting
    /// it is given as certain, and the untested face as an unknown.
    #[must_use]
    pub fn ray_known(
        &self,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
    ) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let Some(d) = d.normalized() else {
            return (Vec::new(), None);
        };
        // No distance lies past `accept` and within `reach` (a NaN bound holds none either).
        if reach.is_nan() || accept.is_nan() || reach <= accept {
            return (Vec::new(), None);
        }
        let mut out = Vec::new();
        let mut untested = None;
        for (f, face) in self.record.faces.iter().enumerate() {
            let Some(surface) = face.surface.as_ref() else {
                untested = untested.or(Some(f));
                continue;
            };
            let Some(met) = ray_surface(surface, o, d) else {
                // Not met exactly: a face whose whole surface lies in a box the ray passes clear
                // of is not met at all; any other is left untested.
                match enclosing_box(surface) {
                    Some((lo, hi)) if !ray_reaches_box(o, d, lo, hi, accept, reach) => {}
                    _ => untested = untested.or(Some(f)),
                }
                continue;
            };
            for s in met {
                if !(s > accept && s <= reach) {
                    continue;
                }
                let q = o + d * s;
                // A face whose parameters cannot be read cannot say whether the meeting is on
                // it: untested, not passed over.
                // A meeting the face cannot place (its parameters or its loops cannot be read)
                // leaves it untested, not passed over.
                match self.face_holds(f, q, accept) {
                    Some(true) => out.push((s, f, q)),
                    Some(false) => {}
                    None => untested = untested.or(Some(f)),
                }
            }
        }
        out.sort_by(|x, y| x.0.total_cmp(&y.0));
        (out, untested)
    }

    /// The nearest point on the body's faces strictly inside the ball about `center` of radius
    /// `radius`, answering for every analytic face (planes, cylinders, cones, spheres, ball
    /// patches) and ruling out non-analytic faces whose enclosing box lies outside the ball.
    ///
    /// Returns `(best, untested)`:
    /// - `best`: `Some((distance, face, point))` for the nearest point found with
    ///   `distance < radius` across all tested faces;
    /// - `untested`: face indices whose surfaces are not tested in closed form (splines, tori,
    ///   revolutions, blends, or faces whose trim membership could not be decided) and whose
    ///   enclosing box does not prove them outside the ball.
    #[must_use]
    pub fn closest_in_ball_known(
        &self,
        center: Vec3,
        radius: f64,
        accept: f64,
    ) -> (Option<(f64, usize, Vec3)>, Vec<usize>) {
        if !(radius.is_finite() && radius > 0.0 && accept.is_finite() && accept >= 0.0) {
            return (None, Vec::new());
        }
        let mut best: Option<(f64, usize, Vec3)> = None;
        let mut limit = radius;
        let mut untested = Vec::new();
        let mut deferred = Vec::new();
        let sag = (radius * 1e-2).max(accept).max(1e-6);
        // Pass 1: test all analytic faces first so `limit` tightens as much as possible before
        // checking enclosing boxes of non-analytic faces.
        for (f, face) in self.record.faces.iter().enumerate() {
            let Some(surface) = face.surface.as_ref() else {
                untested.push(f);
                continue;
            };
            let Some((surf_dist, foot)) = closest_on_surface(surface, center) else {
                deferred.push((f, surface));
                continue;
            };
            if !(surf_dist < limit) {
                continue;
            }
            let Some(foot_pt) = foot else {
                // Degenerate axis/center case on cylinder, cone, or sphere: let the general solver decide.
                untested.push(f);
                continue;
            };
            match self.face_holds(f, foot_pt, accept) {
                Some(true) => {
                    limit = surf_dist;
                    best = Some((surf_dist, f, foot_pt));
                }
                Some(false) => {
                    // Closest point on the trimmed face must lie on one of its boundary loops.
                    for l in &face.loops {
                        match l {
                            Loop::Vertex(Some(vp)) => {
                                let q = v3(*vp);
                                let d = q.dist(center);
                                if d < limit {
                                    limit = d;
                                    best = Some((d, f, q));
                                }
                            }
                            Loop::Vertex(None) => {}
                            Loop::Edges(uses) => {
                                for oe in uses {
                                    if !self.near_edge(oe.edge, center, limit) {
                                        continue;
                                    }
                                    if let Some((d, q)) =
                                        self.edge_closest_point(oe.edge, center, sag)
                                    {
                                        if d < limit {
                                            limit = d;
                                            best = Some((d, f, q));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                None => untested.push(f),
            }
        }
        // Pass 2: cull non-analytic faces against the tightened `limit` ball.
        for (f, surface) in deferred {
            match enclosing_box(surface) {
                Some((lo, hi)) if box_clears_ball(center, limit, lo, hi, accept) => {}
                _ => untested.push(f),
            }
        }
        (best, untested)
    }

    /// The shrunk inscribed-ball radius for a ball tangent to the surface at `p` (with inward unit
    /// normal `n`) and passing through boundary point `q`: `|q - p|² / (2 n·(q - p))`.
    /// Returns `None` when `q` is not strictly on the inward side of the tangent plane, coincides
    /// with `p` within `accept`, or does not shrink `r`.
    #[must_use]
    pub fn shrink_ball_radius(p: Vec3, n: Vec3, q: Vec3, r: f64, accept: f64) -> Option<f64> {
        let delta = q - p;
        let d2 = delta.len2();
        let proj = n.dot(delta);
        if !(d2.is_finite() && proj.is_finite() && d2 > accept * accept && proj > accept) {
            return None;
        }
        let next = d2 / (2.0 * proj);
        (next.is_finite() && next > 0.0 && next < r).then_some(next)
    }

    /// Manifold edges of the body whose two adjacent faces meet convexly (outward corner) by more
    /// than `min_angle_rad` radians. Smooth edges, seams, and concave edges are excluded.
    #[must_use]
    pub fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<usize> {
        if !(min_angle_rad.is_finite()
            && min_angle_rad > 0.0
            && min_angle_rad < std::f64::consts::PI)
        {
            return Vec::new();
        }
        let cos_max = det::cos(min_angle_rad);
        let mut out = Vec::new();
        for (e, edge) in self.record.edges.iter().enumerate() {
            // Collect up to two distinct adjacent faces.
            let mut f0: Option<usize> = None;
            let mut f1: Option<usize> = None;
            let mut more = false;
            for &f in &edge.faces {
                if f0 == Some(f) || f1 == Some(f) {
                    continue;
                }
                if f0.is_none() {
                    f0 = Some(f);
                } else if f1.is_none() {
                    f1 = Some(f);
                } else {
                    more = true;
                    break;
                }
            }
            let (Some(f0), Some(f1)) = (f0, f1) else {
                continue;
            };
            if more {
                continue;
            }
            let Some(u0_fwd) = self.unique_edge_use_forward(f0, e) else {
                continue;
            };
            let Some(u1_fwd) = self.unique_edge_use_forward(f1, e) else {
                continue;
            };
            let Some(f0_fwd) = self.record.faces.get(f0).and_then(|f| f.forward) else {
                continue;
            };
            let Some(f1_fwd) = self.record.faces.get(f1).and_then(|f| f.forward) else {
                continue;
            };
            let [t0, t1] = edge.interval;
            if !(t0.is_finite() && t1.is_finite() && t1 > t0) {
                continue;
            }
            let mut convex = false;
            for frac in [0.5, 0.25, 0.75] {
                let t = t0 + (t1 - t0) * frac;
                let Some((pt, deriv)) = self.edge_at(e, t) else {
                    continue;
                };
                let Some(tang) = deriv.normalized() else {
                    continue;
                };
                let (Some(n0), Some(n1)) = (
                    self.face_uv(f0, pt, accept)
                        .and_then(|uv| self.face_normal(f0, uv)),
                    self.face_uv(f1, pt, accept)
                        .and_then(|uv| self.face_normal(f1, uv)),
                ) else {
                    continue;
                };
                if n0.dot(n1) >= cos_max {
                    continue;
                }
                // In-face direction from edge `e` into each face: `natural_normal x loop_tangent`.
                let nat0 = if f0_fwd { n0 } else { -n0 };
                let nat1 = if f1_fwd { n1 } else { -n1 };
                let u0 = if u0_fwd { tang } else { -tang };
                let u1 = if u1_fwd { tang } else { -tang };
                let in0 = nat0.cross(u0);
                let in1 = nat1.cross(u1);
                if in0.dot(n1) < 0.0 && in1.dot(n0) < 0.0 {
                    convex = true;
                    break;
                }
            }
            if convex {
                out.push(e);
            }
        }
        out
    }

    /// Whether `p` lies within `margin` mm of any edge in `edges`, decided on their exact curves.
    #[must_use]
    pub fn point_near_edges(&self, edges: &[usize], p: Vec3, margin: f64) -> bool {
        if !(margin.is_finite() && margin > 0.0) {
            return false;
        }
        edges.iter().any(|&e| self.near_edge(e, p, margin))
    }

    /// Orientation of edge `e` in face `f`'s loops, if `e` appears exactly once on `f`.
    fn unique_edge_use_forward(&self, f: usize, e: usize) -> Option<bool> {
        let face = self.record.faces.get(f)?;
        let mut found: Option<bool> = None;
        for l in &face.loops {
            let Loop::Edges(uses) = l else { continue };
            for u in uses {
                if u.edge == e {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(u.forward);
                }
            }
        }
        found
    }

    /// Whether `uv` lies inside face `f`, decided on its pcurves themselves by the even–odd rule
    /// over all its edge loops. Each loop is the planar loop of its pcurves' Bézier pieces
    /// ([`planar`]), which the kernel says holds a point or not exactly, or refuses
    /// ([`Loop2::holds`]). `None` where it refuses (`uv` on a loop or within rounding of it) and
    /// where a pcurve can't be read so.
    fn inside(&self, f: usize, uv: [f64; 2]) -> Option<bool> {
        let loops = self
            .trims
            .get(f)?
            .get_or_init(|| self.trim_loops(f))
            .as_ref()?;
        let p = Vec2::new(uv[0], uv[1]);
        let mut odd = false;
        for ring in loops {
            odd ^= match ring
                .iter()
                .map(|c| planar(c, p))
                .collect::<Option<Vec<Seg2>>>()
            {
                Some(segs) => Loop2 { segs }.holds(p)?,
                // A piece of a degree no profile segment holds: the ring's crossings of a ray
                // from `p`, counted on its pieces themselves.
                None => {
                    ring.iter()
                        .map(|c| ray_crossings(c, p))
                        .sum::<Option<usize>>()?
                        % 2
                        == 1
                }
            };
        }
        Some(odd)
    }

    /// Whether `p` lies within `accept` mm of one of face `f`'s loops, measured in space: from
    /// the curve of one of its edges ([`near`]), or a vertex loop's point. An edge with no NURBS
    /// form (a traced intersection) is measured by [`Query::edge_distance`].
    fn on_loops(&self, f: usize, p: Vec3, accept: f64) -> bool {
        let Some(face) = self.record.faces.get(f) else {
            return false;
        };
        face.loops.iter().any(|l| match l {
            Loop::Edges(edges) => edges.iter().any(|oe| self.near_edge(oe.edge, p, accept)),
            Loop::Vertex(point) => point.is_some_and(|v| v3(v).dist(p) <= accept),
        })
    }

    /// Whether `p` lies within `accept` mm of edge `e`'s curve (see [`Query::on_loops`]).
    fn near_edge(&self, e: usize, p: Vec3, accept: f64) -> bool {
        match self
            .forms
            .get(e)
            .map(|cell| cell.get_or_init(|| self.edge_form(e)))
        {
            Some(Some(pieces)) => pieces.iter().any(|c| near(c, p, accept)),
            _ => self
                .edge_distance(e, p, accept)
                .is_some_and(|d| d <= accept),
        }
    }

    /// Face `f`'s edge loops in its parameters, each the Bézier pieces of its pcurves in the order
    /// the loop runs (homogeneous `(u·w, v·w, 0, w)`). `None` where a pcurve is not a valid
    /// B-spline.
    fn trim_loops(&self, f: usize) -> Option<Vec<Pieces>> {
        let face = self.record.faces.get(f)?;
        let mut out = Vec::new();
        for l in &face.loops {
            let Loop::Edges(edges) = l else { continue };
            let mut ring = Vec::new();
            for oe in edges {
                let (knots, ctrl): (&[f64], Vec<Hom>) = match &oe.pcurve {
                    Curve2::Spline { knots, points } => (
                        knots,
                        points.iter().map(|q| [q[0], q[1], 0.0, 1.0]).collect(),
                    ),
                    Curve2::RationalSpline { knots, homogeneous } => (
                        knots,
                        homogeneous
                            .iter()
                            .map(|h| [h[0], h[1], 0.0, h[2]])
                            .collect(),
                    ),
                };
                let mut pieces = bezier_pieces(knots, &ctrl, oe.pcurve.interval()?)?;
                if !oe.forward {
                    pieces.reverse();
                    for c in &mut pieces {
                        c.reverse();
                    }
                }
                ring.extend(pieces);
            }
            out.push(ring);
        }
        Some(out)
    }

    /// Edge `e`'s Bézier pieces in space over its interval, on its NURBS form: a line's own
    /// segment, a polyline's segments, a circle's or an ellipse's rational arcs
    /// ([`form::curve`]), a spline's own pieces. `None` for a traced intersection, which has no
    /// such form.
    fn edge_form(&self, e: usize) -> Option<Pieces> {
        let edge = self.record.edges.get(e)?;
        let [t0, t1] = edge.interval;
        let line = |a: Vec3, b: Vec3| vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]];
        match edge.curve.as_ref()? {
            Curve::Line { start, end } => {
                let (a, d) = (v3(*start), v3(*end) - v3(*start));
                Some(vec![line(a + d * t0, a + d * t1)])
            }
            Curve::Polyline { points } => {
                // Segment i spans [i, i + 1] of the parameter.
                let mut out = Vec::new();
                for (i, pair) in points.windows(2).enumerate() {
                    let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                        continue;
                    };
                    let (a, d) = (v3(a), v3(b) - v3(a));
                    let (lo, hi) = ((t0 - i as f64).max(0.0), (t1 - i as f64).min(1.0));
                    if lo < hi {
                        out.push(line(a + d * lo, a + d * hi));
                    }
                }
                Some(out)
            }
            c @ (Curve::Circle { .. } | Curve::Ellipse { .. }) => {
                let (nurbs, interval) = form::curve(c, [t0, t1])?;
                spline_pieces(&nurbs, interval)
            }
            c @ (Curve::Spline { .. } | Curve::RationalSpline { .. }) => spline_pieces(c, [t0, t1]),
            Curve::SurfaceIntersection { .. } => None,
        }
    }
}

/// The Bézier pieces of spline `c` (a B-spline or NURBS curve) over `interval`.
fn spline_pieces(c: &Curve, interval: [f64; 2]) -> Option<Pieces> {
    match c {
        Curve::Spline { knots, points } => {
            let ctrl: Vec<Hom> = points.iter().map(|q| [q[0], q[1], q[2], 1.0]).collect();
            bezier_pieces(knots, &ctrl, interval)
        }
        Curve::RationalSpline { knots, homogeneous } => bezier_pieces(knots, homogeneous, interval),
        _ => None,
    }
}

/// Whether `knots` and the homogeneous control points `ctrl` make a B-spline whose pieces can be
/// read: a degree from 1 to [`MAX_DEGREE`], `n + degree + 1` knots for `n` points (at most
/// [`MAX_KNOTS`]), knots that never decrease and a domain of some length, no inner knot repeated
/// more than the degree, positive weights that can be divided by, and points no further than
/// [`MAX_COORDINATE`] from the origin. Its degree and domain.
fn spline_shape(knots: &[f64], ctrl: &[Hom]) -> Option<(usize, f64, f64)> {
    let n = ctrl.len();
    let p = knots.len().checked_sub(n.checked_add(1)?)?;
    if !(1..=MAX_DEGREE).contains(&p) || n <= p || knots.len() + 2 * p > MAX_KNOTS {
        return None;
    }
    if !knots.iter().all(|k| k.is_finite())
        || knots.iter().zip(knots.iter().skip(1)).any(|(a, b)| b < a)
    {
        return None;
    }
    let (lo, hi) = (*knots.get(p)?, *knots.get(n)?);
    if !(lo < hi) {
        return None;
    }
    for run in knots.get(p + 1..n)?.chunk_by(|a, b| a == b) {
        if let Some(&u) = run.first() {
            if run.len() > p && lo < u && u < hi {
                return None;
            }
        }
    }
    for h in ctrl {
        let w = h[3];
        if !(w.is_finite() && w >= f64::MIN_POSITIVE) {
            return None;
        }
        let q = [h[0] / w, h[1] / w, h[2] / w];
        if !q.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORDINATE) {
            return None;
        }
    }
    Some((p, lo, hi))
}

/// The Bézier pieces over `[a, b]` of the B-spline on `knots` with homogeneous control points
/// `ctrl` ([`bezier_spans`]), without their spans.
fn bezier_pieces(knots: &[f64], ctrl: &[Hom], ab: [f64; 2]) -> Option<Pieces> {
    Some(
        bezier_spans(knots, ctrl, ab)?
            .into_iter()
            .map(|(_, piece)| piece)
            .collect(),
    )
}

/// The Bézier pieces over `[a, b]` of the B-spline on `knots` with homogeneous control points
/// `ctrl`, each with the span of the parameter it covers: the curve's segment over the part of
/// `[a, b]` within its domain, by knot insertion, decomposed into its Bézier pieces, one per span
/// of some length, in order. `None` for a curve that is not a valid B-spline ([`spline_shape`]).
pub fn bezier_spans(knots: &[f64], ctrl: &[[f64; 4]], [a, b]: [f64; 2]) -> Option<Spans> {
    let (p, lo, hi) = spline_shape(knots, ctrl)?;
    let (from, to) = (a.max(lo), b.min(hi));
    if !(from < to) {
        return Some(Vec::new());
    }
    let cpts: Vec<CPoint> = ctrl
        .iter()
        .map(|h| CPoint {
            x: h[0],
            y: h[1],
            z: h[2],
            w: h[3],
        })
        .collect();
    let curve = crate::nurbs::crv_basic::Curve::new(cpts, p, knots.to_vec()).ok()?;
    let clamped = |k: &[f64]| {
        let same = |run: &[f64], u: f64| run.iter().all(|x| *x == u);
        k.get(..=p).is_some_and(|r| same(r, lo)) && k.len() > p && {
            let start = k.len() - p - 1;
            k.get(start..).is_some_and(|r| same(r, hi))
        }
    };
    let segment = if from == lo && to == hi && clamped(knots) {
        curve
    } else {
        curve.extract_seg(from, to).ok()?
    };
    let pieces = segment.decompose_bez().ok()?;
    let hom = |c: &CPoint| {
        let z = if c.z == NOZ { 0.0 } else { c.z };
        if c.w == NOW {
            [c.x, c.y, z, 1.0]
        } else {
            [c.x, c.y, z, c.w]
        }
    };
    // A piece's knots are its span's two ends, each `p + 1` times.
    let out: Spans = pieces
        .iter()
        .map(|piece| {
            let (s0, s1) = piece.param_bounds();
            ([s0, s1], piece.cpts().iter().map(hom).collect())
        })
        .collect();
    out.iter()
        .flat_map(|(_, piece)| piece)
        .all(|h| h.iter().all(|x| x.is_finite()) && h[3] > 0.0)
        .then_some(out)
}

/// A Bézier piece split at its middle (de Casteljau): its two halves.
pub(crate) fn halves(c: &[Hom]) -> (Vec<Hom>, Vec<Hom>) {
    split_at(c, 0.5)
}

/// Split homogeneous Bernstein controls at a parameter on the unit interval.
pub(crate) fn split_at(c: &[Hom], fraction: f64) -> (Vec<Hom>, Vec<Hom>) {
    let mut q = c.to_vec();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while let (Some(&first), Some(&last)) = (q.first(), q.last()) {
        left.push(first);
        right.push(last);
        q = q
            .iter()
            .zip(q.iter().skip(1))
            .map(|(a, b)| {
                [
                    a[0] * (1.0 - fraction) + b[0] * fraction,
                    a[1] * (1.0 - fraction) + b[1] * fraction,
                    a[2] * (1.0 - fraction) + b[2] * fraction,
                    a[3] * (1.0 - fraction) + b[3] * fraction,
                ]
            })
            .collect();
    }
    right.reverse();
    (left, right)
}

/// The point of a homogeneous control point, where its weight can be divided by and the point
/// is finite.
fn point_of(h: Hom) -> Option<Vec3> {
    let p = Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    (h[3].abs() > f64::MIN_POSITIVE && p.is_finite()).then_some(p)
}

/// The distance from `p` to the segment from `a` to `b`.
fn dist_to_segment(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let l2 = ab.len2();
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.dist(a + ab * t)
}

/// A Bézier piece `c` of a pcurve (homogeneous, its weights above 0) as a segment of a planar
/// loop, to tell whether the loop holds `p`. A polynomial piece is itself: of degree 1 a line, 2
/// a conic of weight 1, 3 a cubic, up to [`MAX_BEZIER_DEGREE`] a Bézier. A rational line is the
/// line between its ends, and a rational quadratic its conic with its end weights made 1
/// (`w₁/√(w₀w₂)`: the same curve). A rational piece of a higher degree is taken as seen from
/// `p`: `p + w(t)(c(t) − p)`, the polynomial curve on the homogeneous coefficients, which lies
/// the same way from `p` as `c(t)` at every `t` since every weight is above 0. It crosses every
/// line through `p` where `c` does, on the same side of `p`, so the even–odd rule reads the same
/// of it. `None` past [`MAX_BEZIER_DEGREE`].
fn planar(c: &[Hom], p: Vec2) -> Option<Seg2> {
    let n = c
        .len()
        .checked_sub(1)
        .filter(|n| (1..=MAX_BEZIER_DEGREE).contains(n))?;
    let w0 = c.first()?[3];
    let rational = c.iter().any(|h| h[3] != w0);
    let pts: Vec<Vec2> = if rational && n > 2 {
        c.iter()
            .map(|h| p + Vec2::new(h[0] - p.x * h[3], h[1] - p.y * h[3]))
            .collect()
    } else {
        c.iter()
            .map(|h| Vec2::new(h[0] / h[3], h[1] / h[3]))
            .collect()
    };
    Some(match (pts.as_slice(), c) {
        ([a, b], _) => Seg2::Line { a: *a, b: *b },
        ([a, apex, b], [h0, h1, h2]) => Seg2::Conic {
            a: *a,
            apex: *apex,
            b: *b,
            w: if rational {
                h1[3] / (h0[3] * h2[3]).sqrt()
            } else {
                1.0
            },
        },
        ([p0, p1, p2, p3], _) => Seg2::Cubic {
            p0: *p0,
            p1: *p1,
            p2: *p2,
            p3: *p3,
        },
        _ => {
            let mut q = [Vec2::ZERO; MAX_BEZIER_CTRL];
            for (slot, x) in q.iter_mut().zip(&pts) {
                *slot = *x;
            }
            Seg2::Bezier {
                n: u8::try_from(n).ok()?,
                p: q,
            }
        }
    })
}

/// How many times the ray from `p` along +x crosses the Bézier piece `ctrl` (homogeneous, its
/// weights above 0), an end on the ray's line counting as above it, as [`Loop2::holds`] reads
/// ends. Decided on the piece itself: its height above the line times its weight is a polynomial
/// whose Bernstein coefficients are `w_i (y_i - p.y)`, so with one sign among them the piece keeps
/// to one side, and with one change of sign it crosses the line once (variation diminishing), on
/// the side of `p` its hull lies on when all of the hull lies on one side. Anything else is
/// halved, at most [`MAX_HALVINGS`] deep: `None` where that does not settle it (`p` on the piece,
/// to rounding).
fn ray_crossings(ctrl: &[Hom], p: Vec2) -> Option<usize> {
    let mut count = 0usize;
    let mut todo = vec![(ctrl.to_vec(), MAX_HALVINGS)];
    while let Some((c, depth)) = todo.pop() {
        if c.iter().any(|h| !(h[3] > 0.0)) {
            return None;
        }
        let above: Vec<bool> = c.iter().map(|h| h[1] - p.y * h[3] >= 0.0).collect();
        let changes = above
            .iter()
            .zip(above.iter().skip(1))
            .filter(|(a, b)| a != b)
            .count();
        if changes == 0 || c.iter().all(|h| h[0] < p.x * h[3]) {
            continue;
        }
        if changes == 1 && c.iter().all(|h| h[0] > p.x * h[3]) {
            count += 1;
            continue;
        }
        let depth = depth.checked_sub(1)?;
        let (a, b) = halves(&c);
        todo.push((b, depth));
        todo.push((a, depth));
    }
    Some(count)
}

/// Whether some point of the Bézier piece `ctrl` (homogeneous, its weights above 0) lies within
/// `reach` of `p`, decided on the piece itself. Its ends lie on it, and all of it within the hull
/// of its control points, so within the largest distance of a control point from its chord (the
/// segment between its ends) of that chord; a piece whose control points all lie on its chord (a
/// line) is its chord. A piece with an end within `reach` is near; one whose chord lies further
/// from `p` than `reach` and that distance is not; a line is near when its chord is; any other
/// is halved (de Casteljau) until one of those says. A piece halved [`MAX_HALVINGS`] times lies
/// within rounding of its chord, which is within `reach`, and so is near. Past [`MAX_PIECES`]
/// halvings in all a piece is near when its chord lies within `reach` and that distance.
fn near(ctrl: &[Hom], p: Vec3, reach: f64) -> bool {
    let mut todo = vec![(ctrl.to_vec(), 0u32)];
    let mut halved = 0usize;
    while let Some((c, depth)) = todo.pop() {
        let Some(pts) = c
            .iter()
            .map(|h| point_of(*h))
            .collect::<Option<Vec<Vec3>>>()
        else {
            continue;
        };
        let (Some(&a), Some(&b)) = (pts.first(), pts.last()) else {
            continue;
        };
        if a.dist(p) <= reach || b.dist(p) <= reach {
            return true;
        }
        let stray = pts
            .iter()
            .map(|q| dist_to_segment(*q, a, b))
            .fold(0.0, f64::max);
        let gap = dist_to_segment(p, a, b);
        if stray == 0.0 && gap <= reach {
            return true;
        }
        if !(gap <= reach + stray) || stray == 0.0 {
            continue;
        }
        halved += 1;
        if depth >= MAX_HALVINGS || halved > MAX_PIECES {
            return true;
        }
        let (left, right) = halves(&c);
        todo.push((right, depth + 1));
        todo.push((left, depth + 1));
    }
    false
}

/// Where the line `o + s d` (unit `d`) meets `surface`: the values of `s`. Planes, cylinders,
/// cones and spheres, and a ball patch on its sphere; `None` for the other surfaces, which this
/// does not meet exactly yet.
/// A box `(min, max)` the whole of `surface` lies in, for the surfaces a ray is not met on exactly:
/// a B-spline lies in the convex hull of its control points, so in their box; a NURBS surface too
/// when every weight is positive (its points are then convex combinations of the control points
/// dropped from their weights); a torus lies in the sphere of radius R + r about its centre.
/// `None` for a revolution, for a NURBS surface with a weight that is not positive, and for any
/// coordinate that is not finite: the ray is then refused, as before.
fn enclosing_box(surface: &Surface) -> Option<(Vec3, Vec3)> {
    fn of(points: impl Iterator<Item = [f64; 3]>) -> Option<(Vec3, Vec3)> {
        let mut bounds: Option<(Vec3, Vec3)> = None;
        for p in points {
            if !p.iter().all(|c| c.is_finite()) {
                return None;
            }
            let v = v3(p);
            bounds = Some(match bounds {
                None => (v, v),
                Some((lo, hi)) => (
                    Vec3::new(lo.x.min(v.x), lo.y.min(v.y), lo.z.min(v.z)),
                    Vec3::new(hi.x.max(v.x), hi.y.max(v.y), hi.z.max(v.z)),
                ),
            });
        }
        bounds
    }
    match surface {
        Surface::Spline { points, .. } => of(points.iter().flatten().copied()),
        Surface::RationalSpline { homogeneous, .. } => {
            if !homogeneous
                .iter()
                .flatten()
                .all(|h| h[3].is_finite() && h[3] > 0.0)
            {
                return None;
            }
            of(homogeneous
                .iter()
                .flatten()
                .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]))
        }
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            ..
        } => {
            let reach = major_radius.abs() + minor_radius.abs();
            let c = frame.origin;
            of([
                [c[0] - reach, c[1] - reach, c[2] - reach],
                [c[0] + reach, c[1] + reach, c[2] + reach],
            ]
            .into_iter())
        }
        _ => None,
    }
}

/// Whether `p` lies outside the box `lo`..`hi` grown by `accept` and 1e-8 of the box's size (as
/// [`ray_reaches_box`] grows it, so rounding never puts a point of the box outside it).
fn outside_box(p: Vec3, lo: Vec3, hi: Vec3, accept: f64) -> bool {
    let size = (hi.x - lo.x).max(hi.y - lo.y).max(hi.z - lo.z).max(0.0);
    let pad = accept.abs() + size * 1e-8;
    p.x < lo.x - pad
        || p.x > hi.x + pad
        || p.y < lo.y - pad
        || p.y > hi.y + pad
        || p.z < lo.z - pad
        || p.z > hi.z + pad
}

/// Whether the ray from `o` along unit `d` may reach the box `[lo, hi]` ahead of `o`, no further
/// than `reach` along it (the slab test: the ray's spans inside each pair of parallel faces,
/// intersected). The box is grown by
/// `accept` and by a hundred-millionth of its size and of `o`'s distance, so that rounding in the
/// test never leaves out a face the ray could meet: a "no" is a proof, a "yes" only a maybe.
fn ray_reaches_box(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3, accept: f64, reach: f64) -> bool {
    // Each axis as (origin, direction, low, high).
    let axes = [
        (o.x, d.x, lo.x, hi.x),
        (o.y, d.y, lo.y, hi.y),
        (o.z, d.z, lo.z, hi.z),
    ];
    let size = axes.iter().fold(0.0_f64, |m, &(oc, _, l, h)| {
        m.max(h - l).max(l.abs()).max(h.abs()).max(oc.abs())
    });
    let pad = accept.abs() + size * 1e-8;
    let (mut near, mut far) = (
        0.0_f64,
        if reach.is_nan() {
            f64::INFINITY
        } else {
            reach + pad
        },
    );
    for (oc, dc, l, h) in axes {
        let (a, b) = (l - pad, h + pad);
        if dc.abs() <= f64::MIN_POSITIVE {
            if oc < a || oc > b {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((a - oc) / dc, (b - oc) / dc);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
        if near > far {
            return false;
        }
    }
    true
}

/// Whether the box `[lo, hi]` (grown by `accept` and rounding) lies strictly outside the open ball
/// about `center` of radius `radius`. A `true` answer proves no point of the box lies within
/// `radius` of `center`.
fn box_clears_ball(center: Vec3, radius: f64, lo: Vec3, hi: Vec3, accept: f64) -> bool {
    let size = (hi.x - lo.x).max(hi.y - lo.y).max(hi.z - lo.z).max(0.0);
    let pad = accept.abs() + size * 1e-8;
    let dx = (lo.x - pad - center.x)
        .max(0.0)
        .max(center.x - (hi.x + pad));
    let dy = (lo.y - pad - center.y)
        .max(0.0)
        .max(center.y - (hi.y + pad));
    let dz = (lo.z - pad - center.z)
        .max(0.0)
        .max(center.z - (hi.z + pad));
    (dx * dx + dy * dy + dz * dz).sqrt() >= radius
}

/// Closed-form distance and foot from `center` to an infinite analytic `surface`.
/// Returns `None` for non-analytic surfaces (`Torus`, `Spline`, `RationalSpline`,
/// `PlacedRevolution`). Returns `Some((dist, None))` when `center` lies on the symmetry axis of a
/// cylinder, cone, or sphere center so the closest foot is not unique.
fn closest_on_surface(surface: &Surface, center: Vec3) -> Option<(f64, Option<Vec3>)> {
    let plane = |origin: Vec3, n: Vec3| -> Option<(f64, Option<Vec3>)> {
        let n = n.normalized()?;
        let d = (center - origin).dot(n);
        Some((d.abs(), Some(center - n * d)))
    };
    let sphere = |origin: Vec3, radius: f64| -> Option<(f64, Option<Vec3>)> {
        let r = radius.abs();
        let w = center - origin;
        let rho = w.len();
        if rho <= 1e-12 * r.max(1.0) {
            return Some((r, None));
        }
        let foot = origin + w * (r / rho);
        Some(((rho - r).abs(), Some(foot)))
    };
    match surface {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => plane(v3(*origin), v3(*u_axis).cross(v3(*v_axis))),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let c = v3(*origin);
            plane(c, (v3(*u_point) - c).cross(v3(*v_point) - c))
        }
        Surface::Cylinder { frame, radius } => {
            let r = radius.abs();
            let c = v3(frame.origin);
            let z = v3(frame.x_axis).cross(v3(frame.y_axis)).normalized()?;
            let w = center - c;
            let h = w.dot(z);
            let radial = w - z * h;
            let rho = radial.len();
            if rho <= 1e-12 * r.max(1.0) {
                return Some((r, None));
            }
            let foot = c + z * h + radial * (r / rho);
            Some(((rho - r).abs(), Some(foot)))
        }
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => {
            let c = v3(frame.origin);
            let z = v3(frame.x_axis).cross(v3(frame.y_axis)).normalized()?;
            let w = center - c;
            let h = w.dot(z);
            let radial = w - z * h;
            let rho = radial.len();
            let s = det::sin(*half_angle);
            let ca = det::cos(*half_angle);
            let u = (rho - *radius_at_origin) * s + h * ca;
            let r_foot = *radius_at_origin + u * s;
            if r_foot < 0.0 {
                // Clamped to the cone apex where radius = 0.
                if s.abs() <= 1e-15 {
                    return None;
                }
                let h_apex = -(*radius_at_origin) * ca / s;
                let apex = c + z * h_apex;
                return Some((center.dist(apex), Some(apex)));
            }
            let h_foot = u * ca;
            if rho <= 1e-12 * r_foot.max(1.0) {
                let d = (r_foot * r_foot + (h - h_foot) * (h - h_foot)).sqrt();
                return Some((d, None));
            }
            let foot = c + z * h_foot + radial * (r_foot / rho);
            let dr = rho - r_foot;
            let dh = h - h_foot;
            Some(((dr * dr + dh * dh).sqrt(), Some(foot)))
        }
        Surface::Sphere { frame, radius } => sphere(v3(frame.origin), *radius),
        Surface::BallPatch {
            center: origin,
            radius,
        } => sphere(v3(*origin), *radius),
        Surface::Torus { .. }
        | Surface::Spline { .. }
        | Surface::RationalSpline { .. }
        | Surface::PlacedRevolution { .. } => None,
    }
}

fn ray_surface(surface: &Surface, o: Vec3, d: Vec3) -> Option<Vec<f64>> {
    let roots = |a: f64, b: f64, c: f64| -> Vec<f64> {
        if a.abs() <= 1e-300 {
            return if b.abs() > 1e-300 {
                vec![-c / b]
            } else {
                Vec::new()
            };
        }
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return Vec::new();
        }
        // The root that doesn't cancel first, the other from their product.
        let q = -0.5 * (b + b.signum() * disc.sqrt());
        let mut r = vec![q / a];
        if q.abs() > 1e-300 {
            r.push(c / q);
        }
        r
    };
    let plane = |origin: Vec3, n: Vec3| -> Vec<f64> {
        let den = d.dot(n);
        if den.abs() <= 1e-15 * n.len() {
            Vec::new()
        } else {
            vec![(origin - o).dot(n) / den]
        }
    };
    let sphere = |center: Vec3, radius: f64| -> Vec<f64> {
        let w = o - center;
        roots(1.0, 2.0 * w.dot(d), w.dot(w) - radius * radius)
    };
    Some(match surface {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => plane(v3(*origin), v3(*u_axis).cross(v3(*v_axis))),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let c = v3(*origin);
            plane(c, (v3(*u_point) - c).cross(v3(*v_point) - c))
        }
        Surface::Cylinder { frame, radius } => {
            let (c, z) = (v3(frame.origin), v3(frame.x_axis).cross(v3(frame.y_axis)));
            let (w, dd) = ((o - c) - z * (o - c).dot(z), d - z * d.dot(z));
            roots(dd.dot(dd), 2.0 * w.dot(dd), w.dot(w) - radius * radius)
        }
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => {
            // r(v) = r0 + v tan(half), v along z; the radial distance squared is r(v)².
            let (c, z) = (v3(frame.origin), v3(frame.x_axis).cross(v3(frame.y_axis)));
            let k = det::tan(*half_angle);
            let (w, dd) = ((o - c) - z * (o - c).dot(z), d - z * d.dot(z));
            let (h, dh) = ((o - c).dot(z), d.dot(z));
            let (r, dr) = (radius_at_origin + h * k, dh * k);
            roots(
                dd.dot(dd) - dr * dr,
                2.0 * (w.dot(dd) - r * dr),
                w.dot(w) - r * r,
            )
            .into_iter()
            .filter(|s| radius_at_origin + (h + dh * s) * k >= 0.0)
            .collect()
        }
        Surface::Sphere { frame, radius } => sphere(v3(frame.origin), *radius),
        Surface::BallPatch { center, radius } => sphere(v3(*center), *radius),
        Surface::Torus { .. }
        | Surface::Spline { .. }
        | Surface::RationalSpline { .. }
        | Surface::PlacedRevolution { .. } => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Face, Hom, Query, Record, enclosing_box, ray_crossings, ray_reaches_box, ray_surface,
    };
    use crate::eval::{Frame, Surface};
    use crate::math::{Vec2, Vec3};

    /// A ball patch lies on its sphere, so a ray meets it where it meets the sphere: from
    /// (−5, 2, 3) along x, the sphere of radius 2 about (1, 2, 3) is met 6 ∓ 2 along, at 4 and 8
    /// (s² − 12 s + 32 = 0). A torus is not met exactly yet: no answer, rather than none met.
    #[test]
    fn a_ray_meets_a_ball_patch_on_its_sphere_and_refuses_a_torus() {
        let ball = Surface::BallPatch {
            center: [1., 2., 3.],
            radius: 2.,
        };
        let mut met = ray_surface(&ball, Vec3::new(-5., 2., 3.), Vec3::X).unwrap_or_default();
        met.sort_by(f64::total_cmp);
        assert_eq!(met, vec![4., 8.]);
        let frame = Frame {
            origin: [0.; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        };
        let torus = Surface::Torus {
            frame,
            major_radius: 5.,
            minor_radius: 1.,
            tube_start: 0.,
        };
        assert_eq!(ray_surface(&torus, Vec3::new(-10., 0., 0.), Vec3::X), None);
    }

    /// A trim piece of a degree no profile segment holds (a line elevated to degree 14, as a fold's
    /// pcurves come) is read on the piece itself: the line from (0, 0) to (2, 2) crosses y = 1 at
    /// x = 1, so the ray along +x from (0.5, 1) crosses it once and the one from (1.5, 1) not at all;
    /// from (1, 1), on the piece, the halvings never settle. The same line with weights 1, 2, 1 ... (a
    /// rational piece) is the same line, read the same way.
    #[test]
    fn a_trim_piece_past_degree_nine_is_read_on_itself() {
        let line = |w: &dyn Fn(usize) -> f64| -> Vec<Hom> {
            (0..=14)
                .map(|i| {
                    let (s, w) = (i as f64 / 14.0, w(i));
                    [2.0 * s * w, 2.0 * s * w, 0.0, w]
                })
                .collect()
        };
        for ctrl in [
            line(&|_| 1.0),
            line(&|i| if i % 2 == 0 { 1.0 } else { 2.0 }),
        ] {
            assert_eq!(ray_crossings(&ctrl, Vec2::new(0.5, 1.0)), Some(1));
            assert_eq!(ray_crossings(&ctrl, Vec2::new(1.5, 1.0)), Some(0));
            assert_eq!(ray_crossings(&ctrl, Vec2::new(0.5, 3.0)), Some(0));
            assert_eq!(ray_crossings(&ctrl, Vec2::new(1.0, 1.0)), None);
        }
    }

    /// A spline's box is its control points', a NURBS surface's its points dropped from their
    /// weights (none when a weight is not positive), a torus's the cube round its sphere of
    /// radius R + r; a ray passing clear of the box reaches no point of it, and one into it may.
    #[test]
    fn a_ray_passing_clear_of_a_freeform_surfaces_box_cannot_meet_it() {
        let spline = Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![
                vec![[0., 0., 0.], [0., 2., 1.]],
                vec![[3., 0., -1.], [3., 2., 4.]],
            ],
        };
        let (lo, hi) = enclosing_box(&spline).unwrap();
        assert_eq!((lo, hi), (Vec3::new(0., 0., -1.), Vec3::new(3., 2., 4.)));
        // Above it along x, beside it along z, and behind the ray's start: clear.
        assert!(!ray_reaches_box(
            Vec3::new(-5., 1., 9.),
            Vec3::X,
            lo,
            hi,
            1e-9,
            f64::INFINITY
        ));
        assert!(!ray_reaches_box(
            Vec3::new(1., 7., -5.),
            Vec3::Z,
            lo,
            hi,
            1e-9,
            f64::INFINITY
        ));
        assert!(!ray_reaches_box(
            Vec3::new(9., 1., 1.),
            Vec3::X,
            lo,
            hi,
            1e-9,
            f64::INFINITY
        ));
        // Through it, from inside it, and along one of its faces: may meet.
        assert!(ray_reaches_box(
            Vec3::new(-5., 1., 1.),
            Vec3::X,
            lo,
            hi,
            1e-9,
            f64::INFINITY
        ));
        assert!(ray_reaches_box(
            Vec3::new(1., 1., 1.),
            Vec3::Z,
            lo,
            hi,
            1e-9,
            f64::INFINITY
        ));
        assert!(ray_reaches_box(
            Vec3::new(-5., 2., 4.),
            Vec3::X,
            lo,
            hi,
            1e-9,
            f64::INFINITY
        ));
        let d = Vec3::new(1., 1., 0.) * (0.5_f64).sqrt();
        assert!(ray_reaches_box(
            Vec3::new(-1., -1., 0.),
            d,
            lo,
            hi,
            1e-9,
            f64::INFINITY
        ));
        // Through it, but stopping short of it: clear.
        assert!(!ray_reaches_box(
            Vec3::new(-5., 1., 1.),
            Vec3::X,
            lo,
            hi,
            1e-9,
            4.0
        ));
        assert!(ray_reaches_box(
            Vec3::new(-5., 1., 1.),
            Vec3::X,
            lo,
            hi,
            1e-9,
            5.5
        ));
        let weighted = Surface::RationalSpline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            homogeneous: vec![
                vec![[0., 0., 0., 1.], [0., 4., 2., 2.]],
                vec![[6., 0., 0., 2.], [3., 2., 1., 1.]],
            ],
        };
        assert_eq!(
            enclosing_box(&weighted),
            Some((Vec3::new(0., 0., 0.), Vec3::new(3., 2., 1.)))
        );
        let unweighted = Surface::RationalSpline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            homogeneous: vec![
                vec![[0., 0., 0., 1.], [0., 4., 2., 0.]],
                vec![[6., 0., 0., 2.], [3., 2., 1., 1.]],
            ],
        };
        assert_eq!(enclosing_box(&unweighted), None);
        // A weight that is no finite number (its point would read as the origin) gives no box.
        for bad in [f64::INFINITY, f64::NAN] {
            let malformed = Surface::RationalSpline {
                u_knots: vec![0., 0., 1., 1.],
                v_knots: vec![0., 0., 1., 1.],
                homogeneous: vec![
                    vec![[0., 0., 0., 1.], [0., 4., 2., bad]],
                    vec![[6., 0., 0., 2.], [3., 2., 1., 1.]],
                ],
            };
            assert_eq!(enclosing_box(&malformed), None, "{bad}");
        }
        let torus = Surface::Torus {
            frame: Frame {
                origin: [1., 2., 3.],
                x_axis: [1., 0., 0.],
                y_axis: [0., 0., 1.],
            },
            major_radius: 5.,
            minor_radius: 1.,
            tube_start: 0.,
        };
        assert_eq!(
            enclosing_box(&torus),
            Some((Vec3::new(-5., -4., -3.), Vec3::new(7., 8., 9.)))
        );
    }

    #[test]
    fn a_ray_meeting_a_faces_plane_off_its_net_misses_it() {
        // A face on the plane z = 1 whose parameter net covers only x = 2 to 3 (y = 0 to 1): the
        // ray up from x = 0 meets the plane, but off the net, so off the face: a definite miss,
        // not an untested face.
        let plane = Surface::Plane {
            origin: [0., 0., 1.],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        };
        let net = Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![
                vec![[2., 0., 1.], [2., 1., 1.]],
                vec![[3., 0., 1.], [3., 1., 1.]],
            ],
        };
        let q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                parameters: Some(net),
                surface: Some(plane),
                domain: [[0., 1.], [0., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        assert_eq!(
            q.ray_known(Vec3::new(0., 0.5, 0.), Vec3::Z, 1e-9, 2.0),
            (Vec::new(), None)
        );
        assert_eq!(
            q.ray(Vec3::new(0., 0.5, 0.), Vec3::Z, 1e-9, 2.0),
            Ok(Vec::new())
        );
    }

    #[test]
    fn a_ray_meeting_a_faces_plane_off_its_net_but_inside_the_nets_box_leaves_it_untested() {
        // A face on z = 1 whose net is a square turned 45 degrees (corners on the axes at 1), so
        // its box is [-1, 1] by [-1, 1]: the ray up through (0.8, 0.8) meets the plane off the
        // net (the net's search finds no point within accept) but inside its box, which cannot
        // rule a point out. That is no proof of a miss: the face is untested, not passed over.
        let plane = Surface::Plane {
            origin: [0., 0., 1.],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        };
        let net = Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![
                vec![[0., -1., 1.], [-1., 0., 1.]],
                vec![[1., 0., 1.], [0., 1., 1.]],
            ],
        };
        let q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                parameters: Some(net),
                surface: Some(plane),
                domain: [[0., 1.], [0., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        let o = Vec3::new(0.8, 0.8, 0.);
        assert_eq!(q.ray_known(o, Vec3::Z, 1e-9, 2.0), (Vec::new(), Some(0)));
        assert_eq!(q.ray(o, Vec3::Z, 1e-9, 2.0), Err(0));
        // Outside the box (x = 2), a definite miss.
        assert_eq!(
            q.ray_known(Vec3::new(2., 0., 0.), Vec3::Z, 1e-9, 2.0),
            (Vec::new(), None)
        );
    }

    #[test]
    fn a_ball_face_bounded_by_a_vertex_loop_is_met_where_its_sphere_is() {
        // One face, the whole sphere of radius 2 about the origin, bounded by a vertex loop (a
        // ball cavity as a STEP file gives it): the ray along x from (-5, 0, 0) meets it at 3 and
        // 7, both on the face. With no loops on a plane, nothing says where the face ends: the
        // face is untested.
        let frame = Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        };
        let ball = Surface::Sphere { frame, radius: 2. };
        let q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                parameters: Some(ball.clone()),
                surface: Some(ball),
                domain: [
                    [0., std::f64::consts::TAU],
                    [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2],
                ],
                forward: Some(false),
                loops: vec![super::Loop::Vertex(Some([0., 0., 2.]))],
            }],
        });
        let (hits, untested) = q.ray_known(Vec3::new(-5., 0., 0.), Vec3::X, 1e-9, 10.0);
        assert!(
            untested.is_none() && hits.len() == 2,
            "{hits:?} {untested:?}"
        );
        assert!(
            (hits[0].0 - 3.0).abs() < 1e-9 && (hits[1].0 - 7.0).abs() < 1e-9,
            "{hits:?}"
        );
        let plane = Surface::Plane {
            origin: [0., 0., 1.],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        };
        let open = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                parameters: Some(plane.clone()),
                surface: Some(plane),
                domain: [[-1., 1.], [-1., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        assert_eq!(
            open.ray_known(Vec3::ZERO, Vec3::Z, 1e-9, 2.0),
            (Vec::new(), Some(0))
        );
    }

    #[test]
    fn a_face_whose_loop_cannot_be_read_is_untested_where_the_ray_meets_it() {
        // The plane z = 1 with readable parameters, bounded by one loop whose pcurve is no
        // curve the kernel can read (a spline with no knots) along an edge with no curve: the
        // ray up from the origin meets the plane well away from any edge, and whether that is
        // inside the loop cannot be said.
        let plane = Surface::Plane {
            origin: [0., 0., 1.],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        };
        let q = Query::new(Record {
            edges: vec![super::Edge {
                curve: None,
                interval: [0., 1.],
                faces: vec![0],
            }],
            faces: vec![Face {
                parameters: Some(plane.clone()),
                surface: Some(plane),
                domain: [[-1., 1.], [-1., 1.]],
                forward: Some(true),
                loops: vec![super::Loop::Edges(vec![super::Use {
                    edge: 0,
                    forward: true,
                    pcurve: crate::eval::Curve2::Spline {
                        knots: Vec::new(),
                        points: Vec::new(),
                    },
                }])],
            }],
        });
        assert_eq!(
            q.ray_known(Vec3::ZERO, Vec3::Z, 1e-9, 5.0),
            (Vec::new(), Some(0))
        );
        assert_eq!(q.ray(Vec3::ZERO, Vec3::Z, 1e-9, 5.0), Err(0));
    }

    #[test]
    fn a_face_the_ray_meets_but_cannot_evaluate_is_untested_not_passed_over() {
        // One face on the plane z = 1 with no parameters the kernel can read: the ray up from
        // the origin meets its surface 1 out but cannot say whether the point is on the face.
        let plane = Surface::Plane {
            origin: [0., 0., 1.],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        };
        let q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                parameters: None,
                surface: Some(plane),
                domain: [[-1., 1.], [-1., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        assert_eq!(
            q.ray_known(Vec3::ZERO, Vec3::Z, 1e-9, 5.0),
            (Vec::new(), Some(0))
        );
        assert_eq!(q.ray(Vec3::ZERO, Vec3::Z, 1e-9, 5.0), Err(0));
        // Short of it, or away from it, nothing is in doubt.
        assert_eq!(
            q.ray_known(Vec3::ZERO, Vec3::Z, 1e-9, 0.5),
            (Vec::new(), None)
        );
        assert_eq!(q.ray(Vec3::ZERO, -Vec3::Z, 1e-9, 5.0), Ok(Vec::new()));
    }

    #[test]
    fn shrink_ball_radius_computes_exact_tangent_sphere() {
        // Point on plane z = 0 with inward normal +Z; boundary point at (2, 0, 2).
        // Sphere tangent at (0, 0, 0) passing through (2, 0, 2) has center (0, 0, 2) and radius 2:
        // |q - p|^2 / (2 * n.(q - p)) = (4 + 4) / (2 * 2) = 2.
        let p = Vec3::ZERO;
        let n = Vec3::Z;
        let q = Vec3::new(2.0, 0.0, 2.0);
        let r = Query::shrink_ball_radius(p, n, q, 5.0, 1e-9).unwrap();
        assert!((r - 2.0).abs() < 1e-12, "r = {r}");
        // Does not grow a smaller radius.
        assert_eq!(Query::shrink_ball_radius(p, n, q, 1.5, 1e-9), None);
        // Rejects a point behind the tangent plane or coincident with p.
        assert_eq!(
            Query::shrink_ball_radius(p, n, Vec3::new(2.0, 0.0, -1.0), 5.0, 1e-9),
            None
        );
        assert_eq!(Query::shrink_ball_radius(p, n, p, 5.0, 1e-9), None);
    }

    #[test]
    fn closest_on_surface_matches_closed_form_analytics() {
        use super::{box_clears_ball, closest_on_surface};
        use crate::eval::vec::VecExt;
        let frame = Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        };
        let cyl = Surface::Cylinder {
            frame: frame.clone(),
            radius: 3.0,
        };
        let (d, foot) = closest_on_surface(&cyl, Vec3::new(5.0, 0.0, 4.0)).unwrap();
        assert!((d - 2.0).abs() < 1e-12);
        assert!(foot.unwrap().dist(Vec3::new(3.0, 0.0, 4.0)) < 1e-12);

        // 45-degree cone r(z) = z (r0 = 0, half_angle = pi/4): point (0, 0, 2) has dist sqrt(2).
        let cone = Surface::Cone {
            frame,
            radius_at_origin: 0.0,
            half_angle: std::f64::consts::FRAC_PI_4,
        };
        let (d_axis, foot_axis) = closest_on_surface(&cone, Vec3::new(0.0, 0.0, 2.0)).unwrap();
        assert!((d_axis - 2.0_f64.sqrt()).abs() < 1e-12 && foot_axis.is_none());
        // Below the apex: clamped to apex (0, 0, 0).
        let (d_below, foot_below) = closest_on_surface(&cone, Vec3::new(1.0, 0.0, -2.0)).unwrap();
        assert!((d_below - 5.0_f64.sqrt()).abs() < 1e-12);
        assert!(foot_below.unwrap().dist(Vec3::ZERO) < 1e-12);

        // Box clearance against a ball.
        let (lo, hi) = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(12.0, 2.0, 2.0));
        assert!(box_clears_ball(Vec3::new(0.0, 1.0, 1.0), 9.5, lo, hi, 1e-6));
        assert!(!box_clears_ball(
            Vec3::new(0.0, 1.0, 1.0),
            10.5,
            lo,
            hi,
            1e-6
        ));
    }
}
