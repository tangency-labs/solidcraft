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
//! Deviations: none (no upstream counterpart). No recursion: [`ray_crossings`], [`near`] and
//! [`bezier_axial_extent`] halve on explicit stacks, at most [`MAX_HALVINGS`] deep and
//! [`MAX_PIECES`] in all; [`segment_clears_net`] halves patches at most [`MAX_PATCH_HALVINGS`]
//! deep and [`MAX_PATCH_PIECES`] in all.

// A comparison that is not true takes the refusing branch, so a NaN is refused too.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::math::det;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use super::vec::{v3, VecExt};
use super::{form, Curve, Curve2, CurveEval, Frame, Surface, SurfaceEval};
use crate::math::{Vec2, Vec3};
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::prism::profile::{Loop2, Seg2, MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE};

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
/// Most halvings of one Bézier patch of a face's net while [`segment_clears_net`] decides.
const MAX_PATCH_HALVINGS: u32 = 24;
/// Most patches [`segment_clears_net`] halves for one ray.
const MAX_PATCH_PIECES: usize = 1 << 10;
/// Most steps along one ray while [`segment_clears_torus`] decides.
const MAX_TORUS_STEPS: usize = 64;
/// Furthest a control point may be from the origin along any axis (mm) for its spline's pieces
/// to be read.
const MAX_COORDINATE: f64 = 1e12;
/// Below this, in mm, an edge's ends share a place round a cylinder's axis (an axial side).
const AXIAL_NEAR: f64 = 1e-6;
/// Sample intervals along a curved edge when classifying its dihedral turn.
const SHARP_EDGE_SAMPLES: usize = 16;

/// Manifold setup for an edge whose two adjacent faces' dihedral turn is read.
struct SharpEdgePair {
    face0: (usize, bool, bool),
    face1: (usize, bool, bool),
    interval: [f64; 2],
    both_planes: bool,
}

/// How two adjacent faces meet at one parameter along their shared edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeTurnAt {
    /// Faces turn outward (material inside the corner).
    Outward,
    /// Faces turn inward (material outside the corner, a valley).
    Inward,
    /// Faces meet within `min_angle_rad` (tangent or smooth at this sample).
    Smooth,
}

/// The axial extent of a cylinder face's boundary along its axis, measured from its frame's
/// origin ([`Query::cylinder_axial_extent`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxialExtent {
    /// Minimum and maximum projection along the cylinder's unit axis from its frame's origin
    /// (`[lo, hi]` with `lo < hi`).
    pub range: [f64; 2],
    /// Whether every boundary edge's axial extent met the requested tolerance (not capped by a
    /// subdivision budget).
    pub within_tolerance: bool,
}

/// A homogeneous control point `[x w, y w, z w, w]`.
type Hom = [f64; 4];

/// A curve's Bézier pieces, each its homogeneous control points.
type Pieces = Vec<Vec<Hom>>;

/// A curve's Bézier pieces, each with the span of the parameter it covers and its homogeneous
/// control points `[x w, y w, z w, w]`.
pub(crate) type Spans = Vec<([f64; 2], Vec<[f64; 4]>)>;

/// A Bézier patch: rows of homogeneous control points, their weights above 0.
type Patch = Vec<Vec<Hom>>;

/// A spline surface's Bézier patches ([`net_patches`]).
#[derive(Debug)]
struct NetPatches {
    /// Each patch with the box of its control points.
    patches: Vec<(Patch, (Vec3, Vec3))>,
    /// What rounding can put a control point of a patch off by (mm): 1e-12 of the net's largest
    /// coordinate, far above the units in the last place that knot insertion and halving lose.
    slack: f64,
}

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
    /// Certified distance from the parameter net to the definition; absent if unknown.
    pub deviation: Option<f64>,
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
    /// Each face's box in space ([`Query::may_lie_on`]), read when first asked for.
    boxes: Vec<OnceCell<Option<(Vec3, Vec3)>>>,
    /// Each freeform face's Bézier patches ([`Query::segment_clears_face`]), read when first asked
    /// for.
    patches: Vec<OnceCell<Option<NetPatches>>>,
    /// How many faces [`Query::faces_at`] has projected a point onto.
    #[cfg(test)]
    projected: std::cell::Cell<usize>,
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
        let boxes = record.faces.iter().map(|_| OnceCell::new()).collect();
        let patches = record.faces.iter().map(|_| OnceCell::new()).collect();
        Query {
            record,
            curves,
            surfaces,
            trims,
            forms,
            boxes,
            patches,
            #[cfg(test)]
            projected: std::cell::Cell::new(0),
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
        self.edge_closest_point_from(e, points, p)
    }

    /// As [`Query::edge_distance`], from `points`, the edge's own [`Query::edge_points`] taken
    /// once by a caller measuring many points from one edge: the same answer, bit for bit.
    #[must_use]
    pub fn edge_distance_from(
        &self,
        e: usize,
        points: impl IntoIterator<Item = (f64, Vec3)>,
        p: Vec3,
    ) -> Option<f64> {
        self.edge_closest_point_from(e, points, p).map(|(d, _)| d)
    }

    #[must_use]
    fn edge_closest_point_from(
        &self,
        e: usize,
        points: impl IntoIterator<Item = (f64, Vec3)>,
        p: Vec3,
    ) -> Option<(f64, Vec3)> {
        let [t0, t1] = self.edge_interval(e)?;
        let (mut t, mut best, mut best_q) = points
            .into_iter()
            .map(|(t, q)| (t, q.dist(p), q))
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

    /// The foot of `p` on face `f`'s parameter surface, sought from `near`: its parameters and
    /// how far `p` lies from it. The surface's own projection (closed form on a plane or an
    /// analytic surface; else Gauss–Newton from `near`, then from the surface's starts), taken
    /// however far `p` lies. `None` where it does not settle. Whether the foot lies inside the
    /// face is [`Query::face_holds_uv`]'s to say.
    #[must_use]
    pub fn face_foot(&self, f: usize, p: Vec3, near: [f64; 2]) -> Option<([f64; 2], f64)> {
        let s = self.surfaces.get(f)?.as_ref()?;
        let uv = s.project(p, Some(near), f64::INFINITY)?;
        let q = s.point(uv)?;
        let d = q.dist(p);
        d.is_finite().then_some((uv, d))
    }

    /// Whether face `f` holds its parameters `uv`: inside its loops by the exact even–odd rule on
    /// its pcurves' Bézier pieces (the private `inside`). `None` where that rule does not answer
    /// (`uv` on a loop or within rounding of one) and where a pcurve can't be read so.
    #[must_use]
    pub fn face_holds_uv(&self, f: usize, uv: [f64; 2]) -> Option<bool> {
        self.inside(f, uv)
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

    /// Whether `p` may lie within `accept` mm of face `f`'s parameter surface. A "no" is a proof:
    /// [`Query::face_uv`] finds only points of that surface inside its own parameter range, the
    /// whole of it lies in the box of its control points ([`enclosing_box`]), and `p` is further
    /// than `accept` from that box. A surface with no such box may hold any point.
    fn may_lie_on(&self, f: usize, p: Vec3, accept: f64) -> bool {
        let bounds = self.boxes.get(f).and_then(|cell| {
            *cell.get_or_init(|| enclosing_box(self.record.faces.get(f)?.parameters.as_ref()?))
        });
        bounds.is_none_or(|(lo, hi)| !outside_box(p, lo, hi, accept))
    }

    /// The faces `p` lies on (see [`Query::face_contains`]), nearest first, each with how far
    /// `p` is from it. `p` is projected only onto the faces whose box it is near
    /// ([`Query::may_lie_on`]): a projection is a search of the whole surface.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        let mut out: Vec<(f64, usize)> = (0..self.record.faces.len())
            .filter(|f| self.may_lie_on(*f, p, accept))
            .filter_map(|f| {
                #[cfg(test)]
                self.projected.set(self.projected.get() + 1);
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
        self.ray_known_unless_clear(o, d, accept, reach, |_| false)
    }

    /// [`Query::ray_known`] for a short segment inside or beside a wall. One box round a whole
    /// freeform face says little there (a wall standing on a lofted plate lies in the plate's box
    /// from end to end), so a face the ray is not met on exactly is also ruled out where the
    /// segment is proved clear of the surface itself ([`Query::segment_clears_face`]).
    /// Unreadable definitions are excluded only by their certified parameter-net enclosure.
    #[must_use]
    pub fn ray_known_in_segment(
        &self,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
    ) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        self.ray_known_unless_clear(o, d, accept, reach, |f| {
            self.segment_clears_face(f, o, d, accept, reach)
        })
    }

    /// Whether the ray from `o` along `d` is proved to meet no point of face `f`'s surface within
    /// `reach`, for a face it is not met on exactly: a torus by its distance
    /// ([`segment_clears_torus`]), a spline by the hulls of its Bézier patches
    /// ([`segment_clears_net`]), and a face with no readable surface by its parameter net's, as far
    /// off as the net may lie from the definition ([`Query::face_box`]). `false` says nothing.
    fn segment_clears_face(&self, f: usize, o: Vec3, d: Vec3, accept: f64, reach: f64) -> bool {
        let (Some(face), Some(d)) = (self.record.faces.get(f), d.normalized()) else {
            return false;
        };
        let (net, deviation) = match (&face.surface, &face.parameters) {
            (
                Some(Surface::Torus {
                    frame,
                    major_radius,
                    minor_radius,
                    ..
                }),
                _,
            ) => {
                return segment_clears_torus(
                    frame,
                    [*major_radius, *minor_radius],
                    o,
                    d,
                    accept,
                    reach,
                );
            }
            (Some(s @ (Surface::Spline { .. } | Surface::RationalSpline { .. })), _) => (s, 0.0),
            (None, Some(net)) => {
                let (Some((lo, hi)), Some(deviation)) = (self.face_box(f), face.deviation) else {
                    return false;
                };
                if !ray_reaches_box(o, d, lo, hi, accept, reach) {
                    return true;
                }
                (net, deviation)
            }
            _ => return false,
        };
        self.patches
            .get(f)
            .and_then(|cell| cell.get_or_init(|| net_patches(net)).as_ref())
            .is_some_and(|net| segment_clears_net(net, o, d, accept + deviation, reach))
    }

    /// [`Query::ray_known`], with a face the ray can neither meet exactly nor rule out by its box
    /// left out where `clear` proves the ray meets no point of it.
    fn ray_known_unless_clear(
        &self,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
        clear: impl Fn(usize) -> bool,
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
                if !clear(f) {
                    untested = untested.or(Some(f));
                }
                continue;
            };
            let Some(met) = ray_surface(surface, o, d) else {
                // Not met exactly: a face whose whole surface lies in a box the ray passes clear
                // of is not met at all; any other is left untested.
                match enclosing_box(surface) {
                    Some((lo, hi)) if !ray_reaches_box(o, d, lo, hi, accept, reach) => {}
                    _ if clear(f) => {}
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
                    let mut face_untested = false;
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
                                    if let Some((d, q)) =
                                        self.exact_analytic_edge_closest(oe.edge, center)
                                    {
                                        if d < limit {
                                            limit = d;
                                            best = Some((d, f, q));
                                        }
                                        continue;
                                    }
                                    // Non-analytic boundary edge: if its Bézier convex-hull
                                    // enclosure proves it stays outside `limit`, it cannot beat
                                    // `limit`.
                                    let proven_outside = self
                                        .forms
                                        .get(oe.edge)
                                        .and_then(|cell| {
                                            cell.get_or_init(|| self.edge_form(oe.edge)).as_ref()
                                        })
                                        .is_some_and(|pieces| {
                                            !pieces.iter().any(|c| near(c, center, limit))
                                        });
                                    if proven_outside {
                                        continue;
                                    }
                                    // Otherwise keep the sampled Newton solve only as a real
                                    // boundary witness to tighten `limit`, and leave `f` in
                                    // `untested` because a local walk cannot enclose the global
                                    // trim minimum on a curved spline or traced edge.
                                    if let Some((d, q)) =
                                        self.edge_closest_point(oe.edge, center, sag)
                                    {
                                        if d < limit {
                                            limit = d;
                                            best = Some((d, f, q));
                                        }
                                    }
                                    face_untested = true;
                                }
                            }
                        }
                    }
                    if face_untested {
                        untested.push(f);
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

    /// Exact global closest point on an analytic edge (`Line`, `Polyline`, `Circle`) over its
    /// interval `[t0, t1]`. Returns `None` for non-analytic edges (`Ellipse`, `Spline`,
    /// `RationalSpline`, `SurfaceIntersection`).
    fn exact_analytic_edge_closest(&self, e: usize, p: Vec3) -> Option<(f64, Vec3)> {
        let edge = self.record.edges.get(e)?;
        let [t0, t1] = edge.interval;
        if !(t0.is_finite() && t1.is_finite() && t1 >= t0) {
            return None;
        }
        match edge.curve.as_ref()? {
            Curve::Line { start, end } => {
                let a0 = v3(*start);
                let dir = v3(*end) - a0;
                let a = a0 + dir * t0;
                let b = a0 + dir * t1;
                let ab = b - a;
                let l2 = ab.len2();
                let u = if l2 > 0.0 {
                    ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let q = a + ab * u;
                Some((p.dist(q), q))
            }
            Curve::Polyline { points } => {
                let mut best: Option<(f64, Vec3)> = None;
                for (i, pair) in points.windows(2).enumerate() {
                    let (Some(&p0), Some(&p1)) = (pair.first(), pair.get(1)) else {
                        continue;
                    };
                    let (lo, hi) = ((t0 - i as f64).max(0.0), (t1 - i as f64).min(1.0));
                    if !(lo <= hi) {
                        continue;
                    }
                    let a0 = v3(p0);
                    let dir = v3(p1) - a0;
                    let a = a0 + dir * lo;
                    let b = a0 + dir * hi;
                    let ab = b - a;
                    let l2 = ab.len2();
                    let u = if l2 > 0.0 {
                        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let q = a + ab * u;
                    let d = p.dist(q);
                    if best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, q));
                    }
                }
                best
            }
            Curve::Circle { frame, radius } => {
                if !(radius.is_finite() && *radius > 0.0) {
                    return None;
                }
                let origin = v3(frame.origin);
                let x = v3(frame.x_axis);
                let y = v3(frame.y_axis);
                let eval = |t: f64| origin + (x * det::cos(t) + y * det::sin(t)) * *radius;
                let q0 = eval(t0);
                let mut best = (p.dist(q0), q0);
                let q1 = eval(t1);
                let d1 = p.dist(q1);
                if d1 < best.0 {
                    best = (d1, q1);
                }
                let rel = p - origin;
                let cx = rel.dot(x);
                let cy = rel.dot(y);
                if cx * cx + cy * cy > 1e-24 {
                    let mut theta = det::atan2(cy, cx);
                    let tau = std::f64::consts::TAU;
                    let k = ((t0 - theta) / tau).ceil();
                    theta += k * tau;
                    if theta >= t0 && theta <= t1 {
                        let qt = eval(theta);
                        let dt = p.dist(qt);
                        if dt < best.0 {
                            best = (dt, qt);
                        }
                    }
                }
                Some(best)
            }
            _ => None,
        }
    }

    /// Manifold setup for an edge whose two adjacent faces' dihedral turn is read: each face
    /// `(face_index, face_forward, use_forward)`, the edge's finite increasing interval, and
    /// whether both faces are planes.
    fn sharp_edge_pair(&self, e: usize) -> Option<SharpEdgePair> {
        let edge = self.record.edges.get(e)?;
        // Collect up to two distinct adjacent faces.
        let mut f0: Option<usize> = None;
        let mut f1: Option<usize> = None;
        for &f in &edge.faces {
            if f0 == Some(f) || f1 == Some(f) {
                continue;
            }
            if f0.is_none() {
                f0 = Some(f);
            } else if f1.is_none() {
                f1 = Some(f);
            } else {
                return None;
            }
        }
        let (f0, f1) = (f0?, f1?);
        let u0_fwd = self.unique_edge_use_forward(f0, e)?;
        let u1_fwd = self.unique_edge_use_forward(f1, e)?;
        let f0_fwd = self.record.faces.get(f0)?.forward?;
        let f1_fwd = self.record.faces.get(f1)?.forward?;
        let [t0, t1] = edge.interval;
        if !(t0.is_finite() && t1.is_finite() && t1 > t0) {
            return None;
        }
        let both_planes = matches!(
            (
                self.record.faces.get(f0).and_then(|f| f.surface.as_ref()),
                self.record.faces.get(f1).and_then(|f| f.surface.as_ref()),
            ),
            (Some(Surface::Plane { .. }), Some(Surface::Plane { .. }))
        );
        Some(SharpEdgePair {
            face0: (f0, f0_fwd, u0_fwd),
            face1: (f1, f1_fwd, u1_fwd),
            interval: [t0, t1],
            both_planes,
        })
    }

    /// How edge `e` at parameter `t` meets its two adjacent faces (`face0`, `face1`, each
    /// `(face_index, face_forward, use_forward)`) relative to the angle whose cosine is `cos_max`.
    /// `None` when evaluation fails or the two faces disagree on the sign (or yield zero/NaN).
    fn edge_turn_at(
        &self,
        e: usize,
        face0: (usize, bool, bool),
        face1: (usize, bool, bool),
        t: f64,
        cos_max: f64,
        accept: f64,
    ) -> Option<EdgeTurnAt> {
        let (f0, f0_fwd, u0_fwd) = face0;
        let (f1, f1_fwd, u1_fwd) = face1;
        let (pt, deriv) = self.edge_at(e, t)?;
        let tang = deriv.normalized()?;
        let n0 = self
            .face_uv(f0, pt, accept)
            .and_then(|uv| self.face_normal(f0, uv))?;
        let n1 = self
            .face_uv(f1, pt, accept)
            .and_then(|uv| self.face_normal(f1, uv))?;
        if n0.dot(n1) >= cos_max {
            return Some(EdgeTurnAt::Smooth);
        }
        // In-face direction from edge `e` into each face: `natural_normal x loop_tangent`.
        let nat0 = if f0_fwd { n0 } else { -n0 };
        let nat1 = if f1_fwd { n1 } else { -n1 };
        let u0 = if u0_fwd { tang } else { -tang };
        let u1 = if u1_fwd { tang } else { -tang };
        let d0 = nat0.cross(u0).dot(n1);
        let d1 = nat1.cross(u1).dot(n0);
        if d0 < 0.0 && d1 < 0.0 {
            Some(EdgeTurnAt::Outward)
        } else if d0 > 0.0 && d1 > 0.0 {
            Some(EdgeTurnAt::Inward)
        } else {
            None
        }
    }

    /// Whether edge `e` at parameter `t` meets its two adjacent faces (`face0`, `face1`, each
    /// `(face_index, face_forward, use_forward)`) convexly by more than the angle whose cosine is
    /// `cos_max`.
    fn edge_sharp_convex_at(
        &self,
        e: usize,
        face0: (usize, bool, bool),
        face1: (usize, bool, bool),
        t: f64,
        cos_max: f64,
        accept: f64,
    ) -> Option<bool> {
        match self.edge_turn_at(e, face0, face1, t, cos_max, accept)? {
            EdgeTurnAt::Outward => Some(true),
            EdgeTurnAt::Inward | EdgeTurnAt::Smooth => Some(false),
        }
    }

    /// Sample fraction along `[t0, t1]` for station `k` of `0..=SHARP_EDGE_SAMPLES`, inset from
    /// both endpoints so endpoint projections stay away from vertices.
    fn sharp_edge_sample_frac(k: usize) -> f64 {
        match k {
            0 => 1e-3,
            SHARP_EDGE_SAMPLES => 1.0 - 1e-3,
            _ => k as f64 / SHARP_EDGE_SAMPLES as f64,
        }
    }

    /// Which side of manifold edge `e` turns outward (`Some(true)`, convex) or inward
    /// (`Some(false)`, concave) where its two adjacent faces turn by more than `min_angle_rad`
    /// radians. `None` when the edge cannot be classified: invalid angle, missing or non-manifold
    /// face adjacency, missing or ambiguous face/use orientation, non-finite interval, evaluation
    /// failure, disagreeing face signs, only smooth samples, or mixed outward and inward samples.
    #[must_use]
    pub fn sharp_edge_side(&self, e: usize, min_angle_rad: f64, accept: f64) -> Option<bool> {
        if !(min_angle_rad.is_finite()
            && min_angle_rad > 0.0
            && min_angle_rad < std::f64::consts::PI)
        {
            return None;
        }
        let pair = self.sharp_edge_pair(e)?;
        let cos_max = det::cos(min_angle_rad);
        let [t0, t1] = pair.interval;
        if pair.both_planes {
            let mid = 0.5 * (t0 + t1);
            return match self.edge_turn_at(e, pair.face0, pair.face1, mid, cos_max, accept)? {
                EdgeTurnAt::Outward => Some(true),
                EdgeTurnAt::Inward => Some(false),
                EdgeTurnAt::Smooth => None,
            };
        }
        let dt = t1 - t0;
        let mut saw_outward = false;
        let mut saw_inward = false;
        for k in 0..=SHARP_EDGE_SAMPLES {
            let t = t0 + dt * Self::sharp_edge_sample_frac(k);
            match self.edge_turn_at(e, pair.face0, pair.face1, t, cos_max, accept) {
                Some(EdgeTurnAt::Outward) => saw_outward = true,
                Some(EdgeTurnAt::Inward) => saw_inward = true,
                Some(EdgeTurnAt::Smooth) | None => {}
            }
        }
        match (saw_outward, saw_inward) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    /// Parameter spans `[t_lo, t_hi]` along manifold edges of the body whose two adjacent faces
    /// meet convexly (outward corner) by more than `min_angle_rad` radians. Smooth edges, seams,
    /// and concave edges are excluded. Constant-dihedral edges (e.g. plane–plane) return their
    /// full interval; varying curved edges return only their sharp convex parameter spans.
    #[must_use]
    pub fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(usize, [f64; 2])> {
        if !(min_angle_rad.is_finite()
            && min_angle_rad > 0.0
            && min_angle_rad < std::f64::consts::PI)
        {
            return Vec::new();
        }
        let cos_max = det::cos(min_angle_rad);
        let mut out = Vec::new();
        for e in 0..self.record.edges.len() {
            let Some(pair) = self.sharp_edge_pair(e) else {
                continue;
            };
            let (face0, face1, [t0, t1]) = (pair.face0, pair.face1, pair.interval);
            if pair.both_planes {
                let mid = 0.5 * (t0 + t1);
                if self.edge_sharp_convex_at(e, face0, face1, mid, cos_max, accept) == Some(true) {
                    out.push((e, [t0, t1]));
                }
                continue;
            }
            // Curved face pair: sample across `[t0, t1]` (including near both endpoints) so
            // varying-dihedral edges emit only their sharp convex spans rather than whole edges.
            let dt = t1 - t0;
            let mut flags = [false; SHARP_EDGE_SAMPLES + 1];
            let mut evaluated = 0usize;
            for (k, slot) in flags.iter_mut().enumerate() {
                let t = t0 + dt * Self::sharp_edge_sample_frac(k);
                if let Some(sharp) = self.edge_sharp_convex_at(e, face0, face1, t, cos_max, accept)
                {
                    evaluated += 1;
                    *slot = sharp;
                }
            }
            if evaluated == 0 {
                continue;
            }
            if flags.iter().all(|&b| b) {
                out.push((e, [t0, t1]));
                continue;
            }
            let mut k = 0usize;
            while k <= SHARP_EDGE_SAMPLES {
                if !flags.get(k).copied().unwrap_or(false) {
                    k += 1;
                    continue;
                }
                let start_k = k;
                while k < SHARP_EDGE_SAMPLES && flags.get(k + 1).copied().unwrap_or(false) {
                    k += 1;
                }
                let end_k = k;
                let lo = if start_k == 0 {
                    t0
                } else {
                    t0 + dt * ((start_k as f64 - 0.5) / SHARP_EDGE_SAMPLES as f64)
                };
                let hi = if end_k == SHARP_EDGE_SAMPLES {
                    t1
                } else {
                    t0 + dt * ((end_k as f64 + 0.5) / SHARP_EDGE_SAMPLES as f64)
                };
                if hi > lo {
                    out.push((e, [lo, hi]));
                }
                k += 1;
            }
        }
        out
    }

    /// Whether `p` lies within `margin` mm of any edge span `(e, [s0, s1])` in `edges`, decided
    /// on their exact curves.
    #[must_use]
    pub fn point_near_edges(&self, edges: &[(usize, [f64; 2])], p: Vec3, margin: f64) -> bool {
        if !(margin.is_finite() && margin > 0.0) {
            return false;
        }
        edges
            .iter()
            .any(|&(e, span)| self.near_edge_span(e, span, p, margin))
    }

    /// Whether `p` lies within `accept` mm of edge `e`'s curve restricted to `span`.
    fn near_edge_span(&self, e: usize, span: [f64; 2], p: Vec3, accept: f64) -> bool {
        const STEPS: usize = 32;
        let Some(edge) = self.record.edges.get(e) else {
            return false;
        };
        let [t0, t1] = edge.interval;
        if span[0] <= t0 && span[1] >= t1 {
            return self.near_edge(e, p, accept);
        }
        if let Some(pieces) = self.edge_form_on(e, span) {
            return pieces.iter().any(|c| near(c, p, accept));
        }
        // Traced intersection curve without a NURBS form: sample along `span`.
        let [s0, s1] = span;
        if !(s0.is_finite() && s1.is_finite() && s1 >= s0) {
            return false;
        }
        for k in 0..=STEPS {
            let t = s0 + (s1 - s0) * (k as f64 / STEPS as f64);
            if self
                .curves
                .get(e)
                .and_then(|c| c.as_ref())
                .and_then(|c| c.point(t))
                .is_some_and(|q| q.dist(p) <= accept)
            {
                return true;
            }
        }
        false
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

    /// Cylinder frame, radius, exact boundary extent, and inward-facing side of face `f`.
    /// The extent is certified to `tolerance`; unreadable boundaries give no answer.
    #[must_use]
    pub fn cylinder_face(
        &self,
        f: usize,
        tolerance: f64,
    ) -> Option<(Vec3, Vec3, f64, [f64; 2], bool)> {
        let face = self.record.faces.get(f)?;
        let Surface::Cylinder { frame, radius } = face.surface.as_ref()? else {
            return None;
        };
        let origin = v3(frame.origin);
        let axis = v3(frame.x_axis).cross(v3(frame.y_axis)).normalized()?;
        let extent = self.cylinder_axial_extent(f, tolerance)?;
        if !extent.within_tolerance {
            return None;
        }
        let [[u0, u1], [v0, v1]] = face.domain;
        let uv = [0.5 * (u0 + u1), 0.5 * (v0 + v1)];
        let point = self.surfaces.get(f)?.as_ref()?.point(uv)?;
        let offset = point - origin;
        let radial = offset - axis * offset.dot(axis);
        let internal = self.face_normal(f, uv)?.dot(radial) < 0.0;
        Some((origin, axis, *radius, extent.range, internal))
    }

    /// Whether cylinder face `f`'s parameterisation puts the angle round its axis in `v` and its
    /// axial coordinate in `u` (as an extruded ring's bore does), rather than the standard angle
    /// in `u` and height in `v`. Checked from the NURBS form's derivatives at the domain midpoint
    /// when the face carries a spline form, and otherwise from the parameter spans of its axial
    /// edges' pcurves (seam and axial sides). `None` when `f` is out of range, not a cylinder,
    /// has a degenerate frame, or has unreadable axial pcurves.
    #[must_use]
    pub fn cylinder_angle_in_v(&self, f: usize) -> Option<bool> {
        let face = self.record.faces.get(f)?;
        let Some(Surface::Cylinder { frame, .. }) = face.surface.as_ref() else {
            return None;
        };
        let axis = v3(frame.x_axis).cross(v3(frame.y_axis)).normalized()?;
        if matches!(
            face.parameters,
            Some(Surface::Spline { .. } | Surface::RationalSpline { .. })
        ) {
            if let Some(eval) = self.surfaces.get(f).and_then(|s| s.as_ref()) {
                let [[u0, u1], [v0, v1]] = face.domain;
                if let Some((_, su, sv)) = eval.derivs(0.5 * (u0 + u1), 0.5 * (v0 + v1)) {
                    let su_along = su.dot(axis).abs();
                    let su_perp = (su - axis * su.dot(axis)).len();
                    let sv_along = sv.dot(axis).abs();
                    let sv_perp = (sv - axis * sv.dot(axis)).len();
                    if su_along.is_finite()
                        && su_perp.is_finite()
                        && sv_along.is_finite()
                        && sv_perp.is_finite()
                    {
                        if su_along > su_perp && sv_perp > sv_along {
                            return Some(true);
                        }
                        if sv_along > sv_perp && su_perp > su_along {
                            return Some(false);
                        }
                    }
                }
            }
        }
        let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
        for l in &face.loops {
            let Loop::Edges(edges) = l else { continue };
            for oe in edges {
                *uses.entry(oe.edge).or_insert(0) += 1;
            }
        }
        let mut axial = BTreeSet::new();
        for (&e, &count) in &uses {
            if count >= 2 {
                axial.insert(e);
                continue;
            }
            let Some(curve) = self.curves.get(e).and_then(|c| c.as_ref()) else {
                continue;
            };
            let Some([t0, t1]) = self.edge_interval(e) else {
                continue;
            };
            let (Some(a), Some(b)) = (curve.point(t0), curve.point(t1)) else {
                continue;
            };
            if !(a.is_finite() && b.is_finite()) {
                continue;
            }
            let d = b - a;
            let along = d.dot(axis);
            let perp = d - axis * along;
            if perp.len() <= AXIAL_NEAR && along.abs() > AXIAL_NEAR {
                axial.insert(e);
            }
        }
        let mut reach = [0.0_f64; 2];
        let mut seen = false;
        for l in &face.loops {
            let Loop::Edges(edges) = l else { continue };
            for oe in edges {
                if !axial.contains(&oe.edge) {
                    continue;
                }
                let span = pcurve_span(&oe.pcurve)?;
                reach[0] = reach[0].max(span[0]);
                reach[1] = reach[1].max(span[1]);
                seen = true;
            }
        }
        Some(seen && reach[0] > reach[1])
    }

    /// The axial extent of cylinder face `f`'s boundary edges along its axis from its frame's
    /// origin, computed to within `tolerance` mm.
    ///
    /// Lines, polylines, circles and ellipses are evaluated in closed form. Splines and rational
    /// splines are enclosed by their Bézier pieces' convex hulls and halved (de Casteljau) until
    /// every unpruned piece lies within `tolerance` of the achieved `[lo, hi]`, or until the
    /// halving budget ([`MAX_HALVINGS`], [`MAX_PIECES`]) is reached, in which case
    /// [`AxialExtent::within_tolerance`] is `false`. Traced intersection edges are sampled with
    /// tangent checks and also report `within_tolerance = false` if their subdivision budget is
    /// reached. `None` when `f` is out of range, not a cylinder, `tolerance` is not finite and
    /// positive, any boundary edge cannot be evaluated, or the boundary has no axial height.
    #[must_use]
    pub fn cylinder_axial_extent(&self, f: usize, tolerance: f64) -> Option<AxialExtent> {
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return None;
        }
        let face = self.record.faces.get(f)?;
        let Some(Surface::Cylinder { frame, .. }) = face.surface.as_ref() else {
            return None;
        };
        let origin = v3(frame.origin);
        let axis = v3(frame.x_axis).cross(v3(frame.y_axis)).normalized()?;
        if !origin.is_finite() {
            return None;
        }
        let mut edges = BTreeSet::new();
        for l in &face.loops {
            let Loop::Edges(uses) = l else { continue };
            for oe in uses {
                edges.insert(oe.edge);
            }
        }
        if edges.is_empty() {
            return None;
        }
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut within_tolerance = true;
        let mut spline_edges: Vec<Pieces> = Vec::new();
        let mut intersection_edges: Vec<usize> = Vec::new();

        // First pass: exact analytic edges and spline endpoints seed `[lo, hi]` so Bézier pieces
        // whose hulls already sit inside `[lo - tolerance, hi + tolerance]` prune immediately.
        for &e in &edges {
            let edge = self.record.edges.get(e)?;
            let [t0, t1] = edge.interval;
            if !(t0.is_finite() && t1.is_finite()) {
                return None;
            }
            match edge.curve.as_ref()? {
                Curve::Line { start, end } => {
                    let (a, d) = (v3(*start), v3(*end) - v3(*start));
                    for t in [t0, t1] {
                        let h = axial_height(a + d * t, origin, axis)?;
                        lo = lo.min(h);
                        hi = hi.max(h);
                    }
                }
                Curve::Polyline { points } => {
                    let [a, b] = polyline_axial_extent(points, [t0, t1], origin, axis)?;
                    lo = lo.min(a);
                    hi = hi.max(b);
                }
                Curve::Circle { frame, radius } => {
                    let [a, b] =
                        conic_axial_extent(frame, [*radius, *radius], [t0, t1], origin, axis)?;
                    lo = lo.min(a);
                    hi = hi.max(b);
                }
                Curve::Ellipse { frame, radii } => {
                    let [a, b] = conic_axial_extent(frame, *radii, [t0, t1], origin, axis)?;
                    lo = lo.min(a);
                    hi = hi.max(b);
                }
                c @ (Curve::Spline { .. } | Curve::RationalSpline { .. }) => {
                    if t0 == t1 {
                        let p = self.curves.get(e)?.as_ref()?.point(t0)?;
                        let h = axial_height(p, origin, axis)?;
                        lo = lo.min(h);
                        hi = hi.max(h);
                        continue;
                    }
                    let pieces = if t0 < t1 {
                        self.forms
                            .get(e)?
                            .get_or_init(|| self.edge_form(e))
                            .as_ref()?
                            .clone()
                    } else {
                        spline_pieces(c, [t1, t0])?
                    };
                    if pieces.is_empty() {
                        return None;
                    }
                    for piece in &pieces {
                        for h in [piece.first()?, piece.last()?] {
                            if !(h[3] > 0.0) {
                                return None;
                            }
                            let z = axial_height(point_of(*h)?, origin, axis)?;
                            lo = lo.min(z);
                            hi = hi.max(z);
                        }
                    }
                    spline_edges.push(pieces);
                }
                Curve::SurfaceIntersection { .. } => {
                    intersection_edges.push(e);
                }
            }
        }

        for pieces in spline_edges {
            let met = bezier_axial_extent(pieces, origin, axis, tolerance, &mut lo, &mut hi)?;
            within_tolerance &= met;
        }
        for e in intersection_edges {
            let met =
                self.sample_edge_axial_extent(e, origin, axis, tolerance, &mut lo, &mut hi)?;
            within_tolerance &= met;
        }

        (lo.is_finite() && hi.is_finite() && lo < hi).then_some(AxialExtent {
            range: [lo, hi],
            within_tolerance,
        })
    }

    /// Sample a traced intersection edge `e` to within `tolerance` mm of its chords, updating
    /// `[lo, hi]` with every sample's height along `(origin, axis)`. Returns `Some(true)` when
    /// every piece satisfied `tolerance` and tangent-turn bounds without hitting the subdivision
    /// budget, `Some(false)` when the budget capped subdivision, and `None` when the curve fails
    /// to evaluate.
    fn sample_edge_axial_extent(
        &self,
        e: usize,
        origin: Vec3,
        axis: Vec3,
        tolerance: f64,
        lo: &mut f64,
        hi: &mut f64,
    ) -> Option<bool> {
        let curve = self.curves.get(e)?.as_ref()?;
        let [t0, t1] = self.edge_interval(e)?;
        let (p0, p1) = (curve.point(t0)?, curve.point(t1)?);
        let (h0, h1) = (
            axial_height(p0, origin, axis)?,
            axial_height(p1, origin, axis)?,
        );
        *lo = lo.min(h0).min(h1);
        *hi = hi.max(h0).max(h1);
        let turn = det::cos(std::f64::consts::TAU / 20.0);
        let mut accepted = 1usize;
        let mut todo = vec![(t0, p0, t1, p1, 0u32)];
        let mut within_tolerance = true;
        while let Some((a, pa, b, pb, depth)) = todo.pop() {
            let m = 0.5 * (a + b);
            let pm = curve.point(m)?;
            let hm = axial_height(pm, origin, axis)?;
            *lo = lo.min(hm);
            *hi = hi.max(hm);
            let chord = pb - pa;
            let off = if chord.len() > 0.0 {
                (pm - pa).cross(chord).len() / chord.len()
            } else {
                pm.dist(pa)
            };
            let bent = match (curve.parameter_derivs(a), curve.parameter_derivs(b)) {
                (Some((_, da)), Some((_, db))) => da
                    .normalized()
                    .zip(db.normalized())
                    .is_none_or(|(x, y)| x.dot(y) < turn),
                _ => false,
            };
            let needs_split = off > tolerance || bent || (depth == 0 && pa.dist(pb) <= tolerance);
            if needs_split {
                if depth < MAX_DEPTH && accepted + todo.len() < MAX_EDGE_POINTS {
                    todo.push((m, pm, b, pb, depth + 1));
                    todo.push((a, pa, m, pm, depth + 1));
                } else {
                    within_tolerance = false;
                    accepted += 1;
                }
            } else {
                accepted += 1;
            }
        }
        Some(within_tolerance)
    }

    /// A parameter net's convex hull, widened by its certified deviation, encloses
    /// the definition only when the face's domain
    /// is contained in the net's domain. This remains useful when its exact surface
    /// kind is unavailable: failure to intersect that kind is local to this box.
    fn face_box(&self, f: usize) -> Option<(Vec3, Vec3)> {
        let face = self.record.faces.get(f)?;
        let deviation = face.deviation?;
        if !(deviation.is_finite() && deviation >= 0.0) {
            return None;
        }
        let net = self.surfaces.get(f)?.as_ref()?;
        let within = net
            .domain()
            .range
            .iter()
            .zip(&face.domain)
            .all(|(r, [lo, hi])| match r {
                None => true,
                Some((a, b)) => *lo >= *a && *hi <= *b,
            });
        if !within {
            return None;
        }
        let (lo, hi) = enclosing_box(face.parameters.as_ref()?)?;
        // Flat nets do not certify a spatial enclosure: retain uncertainty.
        if lo.x >= hi.x || lo.y >= hi.y || lo.z >= hi.z {
            return None;
        }
        let padding = Vec3::new(deviation, deviation, deviation);
        let (lo, hi) = (lo - padding, hi + padding);
        (lo.x.is_finite()
            && lo.y.is_finite()
            && lo.z.is_finite()
            && hi.x.is_finite()
            && hi.y.is_finite()
            && hi.z.is_finite())
        .then_some((lo, hi))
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

    /// Edge `e`'s Bézier pieces in space over its interval, on its NURBS form.
    fn edge_form(&self, e: usize) -> Option<Pieces> {
        let edge = self.record.edges.get(e)?;
        self.edge_form_on(e, edge.interval)
    }

    /// Edge `e`'s Bézier pieces in space over `[t0, t1]`, on its NURBS form: a line's own segment,
    /// a polyline's segments, a circle's or an ellipse's rational arcs ([`form::curve`]), a
    /// spline's own pieces. `None` for a traced intersection, which has no such form.
    fn edge_form_on(&self, e: usize, [t0, t1]: [f64; 2]) -> Option<Pieces> {
        let edge = self.record.edges.get(e)?;
        if !(t0.is_finite() && t1.is_finite() && t1 > t0) {
            return None;
        }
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

/// A Bézier piece split at its middle (de Casteljau): its two halves. Each of the degree's levels
/// halves two coordinates and adds them. The sum rounds once; a half is exact but where it
/// underflows ([`HALVING_UNDERFLOW`]). Halving before adding keeps the mean of finite
/// coordinates finite.
pub fn halves<const N: usize>(c: &[[f64; N]]) -> (Vec<[f64; N]>, Vec<[f64; N]>) {
    split_at(c, 0.5)
}

/// What one level of [`halves`] can put a coordinate off by where halving underflows, beside
/// its sum's rounding: each of the two halves loses at most half the smallest positive number,
/// and a sum that small is exact. A bound on a halved piece adds this once a level.
pub const HALVING_UNDERFLOW: f64 = f64::from_bits(1);

/// Split Bernstein controls of `N` coordinates at a parameter on the unit interval.
pub(crate) fn split_at<const N: usize>(
    c: &[[f64; N]],
    fraction: f64,
) -> (Vec<[f64; N]>, Vec<[f64; N]>) {
    let mut q = c.to_vec();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while let (Some(&first), Some(&last)) = (q.first(), q.last()) {
        left.push(first);
        right.push(last);
        q = q
            .iter()
            .zip(q.iter().skip(1))
            .map(|(a, b)| {
                let mut between = *a;
                for (m, b) in between.iter_mut().zip(b) {
                    *m = *m * (1.0 - fraction) + b * fraction;
                }
                between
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

/// Height of `p` along unit `axis` from `origin`, when finite.
fn axial_height(p: Vec3, origin: Vec3, axis: Vec3) -> Option<f64> {
    if !p.is_finite() {
        return None;
    }
    let h = (p - origin).dot(axis);
    h.is_finite().then_some(h)
}

/// The `(u, v)` parameter spans of a pcurve's dehomogenised control points. `None` when a weight
/// is not positive and finite, a control point is not finite, or the pcurve has no points.
fn pcurve_span(pcurve: &Curve2) -> Option<[f64; 2]> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    match pcurve {
        Curve2::Spline { points, .. } => {
            if points.is_empty() {
                return None;
            }
            for p in points {
                if !(p[0].is_finite() && p[1].is_finite()) {
                    return None;
                }
                lo[0] = lo[0].min(p[0]);
                hi[0] = hi[0].max(p[0]);
                lo[1] = lo[1].min(p[1]);
                hi[1] = hi[1].max(p[1]);
            }
        }
        Curve2::RationalSpline { homogeneous, .. } => {
            if homogeneous.is_empty() {
                return None;
            }
            for h in homogeneous {
                if !(h[2].is_finite() && h[2] > 0.0) {
                    return None;
                }
                let (u, v) = (h[0] / h[2], h[1] / h[2]);
                if !(u.is_finite() && v.is_finite()) {
                    return None;
                }
                lo[0] = lo[0].min(u);
                hi[0] = hi[0].max(u);
                lo[1] = lo[1].min(v);
                hi[1] = hi[1].max(v);
            }
        }
    }
    let span = [hi[0] - lo[0], hi[1] - lo[1]];
    (span[0].is_finite() && span[1].is_finite()).then_some(span)
}

/// Exact axial extent of a polyline over `interval` along `(origin, axis)`.
fn polyline_axial_extent(
    points: &[[f64; 3]],
    interval: [f64; 2],
    origin: Vec3,
    axis: Vec3,
) -> Option<[f64; 2]> {
    let n = points.len();
    if n == 0 {
        return None;
    }
    let [t0, t1] = interval;
    let (a, b) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
    if n == 1 {
        let h = axial_height(v3(*points.first()?), origin, axis)?;
        return Some([h, h]);
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut seen = false;
    for (i, pair) in points.windows(2).enumerate() {
        let (Some(&p0), Some(&p1)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let seg_lo = (a - i as f64).max(0.0);
        let seg_hi = (b - i as f64).min(1.0);
        if seg_lo <= seg_hi {
            let (v0, v1) = (v3(p0), v3(p1));
            let d = v1 - v0;
            let h0 = axial_height(v0 + d * seg_lo, origin, axis)?;
            let h1 = axial_height(v0 + d * seg_hi, origin, axis)?;
            lo = lo.min(h0).min(h1);
            hi = hi.max(h0).max(h1);
            seen = true;
        }
    }
    // Include clamped ends if the interval falls outside `[0, n - 1]`.
    if a < 0.0 {
        let h = axial_height(v3(*points.first()?), origin, axis)?;
        lo = lo.min(h);
        hi = hi.max(h);
        seen = true;
    }
    if b > (n - 1) as f64 {
        let h = axial_height(v3(*points.last()?), origin, axis)?;
        lo = lo.min(h);
        hi = hi.max(h);
        seen = true;
    }
    seen.then_some([lo, hi])
}

/// Exact axial extent of a circle or ellipse over `interval` along `(origin, axis)`, in closed
/// form: `h(t) = h0 + ca cos(t) + cb sin(t)` has stationary points at `atan2(cb, ca) + k π`.
fn conic_axial_extent(
    frame: &Frame,
    radii: [f64; 2],
    interval: [f64; 2],
    origin: Vec3,
    axis: Vec3,
) -> Option<[f64; 2]> {
    let [t0, t1] = interval;
    if !(t0.is_finite() && t1.is_finite() && radii[0].is_finite() && radii[1].is_finite()) {
        return None;
    }
    let (a, b) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
    let o = v3(frame.origin);
    let x = v3(frame.x_axis);
    let y = v3(frame.y_axis);
    if !(o.is_finite() && x.is_finite() && y.is_finite()) {
        return None;
    }
    let h0 = (o - origin).dot(axis);
    let ca = radii[0] * x.dot(axis);
    let cb = radii[1] * y.dot(axis);
    if !(h0.is_finite() && ca.is_finite() && cb.is_finite()) {
        return None;
    }
    if b - a >= std::f64::consts::TAU {
        let amp = det::hypot(ca, cb);
        let (lo, hi) = (h0 - amp, h0 + amp);
        return (lo.is_finite() && hi.is_finite()).then_some([lo, hi]);
    }
    let eval = |t: f64| -> Option<f64> {
        let (s, c) = det::sin_cos(t);
        let h = h0 + ca * c + cb * s;
        h.is_finite().then_some(h)
    };
    let (ha, hb) = (eval(a)?, eval(b)?);
    let mut lo = ha.min(hb);
    let mut hi = ha.max(hb);
    if ca != 0.0 || cb != 0.0 {
        let theta = det::atan2(cb, ca);
        for cand in [theta, theta + std::f64::consts::PI] {
            let offset = (cand - a).rem_euclid(std::f64::consts::TAU);
            if offset.is_finite() && offset < b - a {
                let h = eval(a + offset)?;
                lo = lo.min(h);
                hi = hi.max(h);
            }
        }
    }
    Some([lo, hi])
}

/// Height range `[min, max]` of a homogeneous Bézier piece's control points (weights strictly
/// positive), which encloses the piece's axial height by the convex-hull property.
fn piece_axial_bounds(c: &[Hom], origin: Vec3, axis: Vec3) -> Option<[f64; 2]> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for h in c {
        if !(h[3] > 0.0) {
            return None;
        }
        let z = axial_height(point_of(*h)?, origin, axis)?;
        lo = lo.min(z);
        hi = hi.max(z);
    }
    (lo.is_finite() && hi.is_finite()).then_some([lo, hi])
}

/// Tighten `[lo, hi]` with the axial extremes of rational Bézier `pieces` to within `tolerance`
/// mm by convex-hull pruning and de Casteljau halving on an explicit stack. Returns `Some(true)`
/// when every piece was certified within `tolerance`, `Some(false)` when [`MAX_HALVINGS`] or
/// [`MAX_PIECES`] was reached on an unpruned piece, and `None` on non-positive weights or
/// non-finite coordinates.
fn bezier_axial_extent(
    pieces: Pieces,
    origin: Vec3,
    axis: Vec3,
    tolerance: f64,
    lo: &mut f64,
    hi: &mut f64,
) -> Option<bool> {
    let mut todo: Vec<(Vec<Hom>, u32)> = Vec::new();
    for piece in pieces {
        let [pmin, pmax] = piece_axial_bounds(&piece, origin, axis)?;
        if pmin < *lo - tolerance || pmax > *hi + tolerance {
            todo.push((piece, 0));
        }
    }
    let mut halved = 0usize;
    let mut within_tolerance = true;
    while let Some((c, depth)) = todo.pop() {
        let [pmin, pmax] = piece_axial_bounds(&c, origin, axis)?;
        if pmin >= *lo - tolerance && pmax <= *hi + tolerance {
            continue;
        }
        if depth >= MAX_HALVINGS || halved >= MAX_PIECES {
            within_tolerance = false;
            continue;
        }
        halved += 1;
        let (left, right) = halves(&c);
        if let Some(mid_h) = left.last() {
            if !(mid_h[3] > 0.0) {
                return None;
            }
            let mid_z = axial_height(point_of(*mid_h)?, origin, axis)?;
            *lo = lo.min(mid_z);
            *hi = hi.max(mid_z);
        }
        let [lmin, lmax] = piece_axial_bounds(&left, origin, axis)?;
        let [rmin, rmax] = piece_axial_bounds(&right, origin, axis)?;
        let need_l = lmin < *lo - tolerance || lmax > *hi + tolerance;
        let need_r = rmin < *lo - tolerance || rmax > *hi + tolerance;
        if need_l && need_r {
            let l_excess = (*lo - lmin).max(lmax - *hi);
            let r_excess = (*lo - rmin).max(rmax - *hi);
            if l_excess >= r_excess {
                todo.push((right, depth + 1));
                todo.push((left, depth + 1));
            } else {
                todo.push((left, depth + 1));
                todo.push((right, depth + 1));
            }
        } else if need_l {
            todo.push((left, depth + 1));
        } else if need_r {
            todo.push((right, depth + 1));
        }
    }
    Some(within_tolerance)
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
/// to rounding). Also the even–odd rule of `query::loop_nesting` on planar pieces (`z` unread).
pub fn ray_crossings(ctrl: &[Hom], p: Vec2) -> Option<usize> {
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
    match surface {
        Surface::Spline { points, .. } => box_of(points.iter().flatten().copied()),
        Surface::RationalSpline { homogeneous, .. } => {
            if !homogeneous
                .iter()
                .flatten()
                .all(|h| h[3].is_finite() && h[3] > 0.0)
            {
                return None;
            }
            box_of(
                homogeneous
                    .iter()
                    .flatten()
                    .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]),
            )
        }
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            ..
        } => {
            let reach = major_radius.abs() + minor_radius.abs();
            let c = frame.origin;
            box_of(
                [
                    [c[0] - reach, c[1] - reach, c[2] - reach],
                    [c[0] + reach, c[1] + reach, c[2] + reach],
                ]
                .into_iter(),
            )
        }
        _ => None,
    }
}

/// The box `(min, max)` of `points`; `None` with none, or one that is not finite.
fn box_of(points: impl Iterator<Item = [f64; 3]>) -> Option<(Vec3, Vec3)> {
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

/// The box of the control points of `patch`, which its surface lies in (its weights are above 0).
fn patch_box(patch: &[Vec<Hom>]) -> Option<(Vec3, Vec3)> {
    box_of(
        patch
            .iter()
            .flatten()
            .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]),
    )
}

/// The Bézier patches of a B-spline or NURBS surface: each row of its net in its pieces along v
/// ([`bezier_pieces`]), then each column of those along u. `None` for any other surface and for a
/// net whose pieces cannot be read ([`spline_shape`]).
fn net_patches(surface: &Surface) -> Option<NetPatches> {
    let (u_knots, v_knots, net): (_, _, Patch) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            u_knots,
            v_knots,
            points
                .iter()
                .map(|row| row.iter().map(|q| [q[0], q[1], q[2], 1.0]).collect())
                .collect(),
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (u_knots, v_knots, homogeneous.clone()),
        _ => return None,
    };
    let whole = [f64::NEG_INFINITY, f64::INFINITY];
    let rows = net
        .iter()
        .map(|row| bezier_pieces(v_knots, row, whole))
        .collect::<Option<Vec<Pieces>>>()?;
    let mut patches = Vec::new();
    for along_v in 0..rows.first()?.len() {
        let strip = rows
            .iter()
            .map(|row| row.get(along_v))
            .collect::<Option<Vec<&Vec<Hom>>>>()?;
        let columns = (0..strip.first()?.len())
            .map(|j| {
                let column = strip
                    .iter()
                    .map(|row| row.get(j).copied())
                    .collect::<Option<Vec<Hom>>>()?;
                bezier_pieces(u_knots, &column, whole)
            })
            .collect::<Option<Vec<Pieces>>>()?;
        for along_u in 0..columns.first()?.len() {
            let patch = columns
                .iter()
                .map(|column| column.get(along_u).cloned())
                .collect::<Option<Patch>>()?;
            let bounds = patch_box(&patch)?;
            patches.push((patch, bounds));
        }
    }
    let (lo, hi) = enclosing_box(surface)?;
    let largest = [lo, hi]
        .iter()
        .flat_map(|v| [v.x, v.y, v.z])
        .fold(0.0_f64, |m, c| m.max(c.abs()));
    (!patches.is_empty()).then_some(NetPatches {
        patches,
        slack: largest * 1e-12,
    })
}

/// `patch` with its rows and columns changed over: the same surface.
fn turned(patch: &[Vec<Hom>]) -> Patch {
    let columns = patch.first().map_or(0, Vec::len);
    (0..columns)
        .map(|j| patch.iter().filter_map(|row| row.get(j).copied()).collect())
        .collect()
}

/// `patch` halved (de Casteljau, [`halves`]) across its longer way: the one with the widest step
/// between two neighbouring control points.
fn halved(patch: Patch) -> [Patch; 2] {
    let widest = |rows: &Patch| {
        rows.iter()
            .flat_map(|row| row.iter().zip(row.iter().skip(1)))
            .filter_map(|(a, b)| Some(point_of(*a)?.dist(point_of(*b)?)))
            .fold(0.0_f64, f64::max)
    };
    let across = turned(&patch);
    let rows = if widest(&patch) >= widest(&across) {
        patch
    } else {
        across
    };
    let (first, second): (Patch, Patch) = rows.iter().map(|row| halves(row)).unzip();
    [first, second]
}

/// Whether the ray from `o` along unit `d` is proved to meet no point within `accept` of the
/// surface `net` holds, no further than `reach` along it. A patch lies in the box of its control
/// points, so one whose box the ray passes clear of is not met; any other is halved, and `true` is
/// said when no piece is left. `false` past [`MAX_PATCH_HALVINGS`] of one patch (the ray meets it,
/// or all but touches it) or [`MAX_PATCH_PIECES`] in all.
fn segment_clears_net(net: &NetPatches, o: Vec3, d: Vec3, accept: f64, reach: f64) -> bool {
    let grown = accept + net.slack;
    let reaches = |(lo, hi): (Vec3, Vec3)| ray_reaches_box(o, d, lo, hi, grown, reach);
    let mut todo: Vec<(Patch, u32)> = net
        .patches
        .iter()
        .filter(|(_, bounds)| reaches(*bounds))
        .map(|(patch, _)| (patch.clone(), 0))
        .collect();
    let mut count = 0usize;
    while let Some((patch, depth)) = todo.pop() {
        if depth >= MAX_PATCH_HALVINGS || count >= MAX_PATCH_PIECES {
            return false;
        }
        count += 1;
        for half in halved(patch) {
            let Some(bounds) = patch_box(&half) else {
                return false;
            };
            if reaches(bounds) {
                todo.push((half, depth + 1));
            }
        }
    }
    true
}

/// Whether the ray from `o` along unit `d` is proved to meet no point within `accept` of the torus
/// of radii `[major, minor]` on `frame`, no further than `reach` along it. A point of the torus lies
/// `minor` from its centre circle's nearest or (on the inside of one that crosses itself) furthest
/// point, so a point is at least the least difference of those two distances from `minor` off the
/// surface: the ray is clear that far on, and is read again from there. `false` where it comes
/// within `accept` and rounding, or past [`MAX_TORUS_STEPS`].
fn segment_clears_torus(
    frame: &Frame,
    [major, minor]: [f64; 2],
    o: Vec3,
    d: Vec3,
    accept: f64,
    reach: f64,
) -> bool {
    let centre = v3(frame.origin);
    let Some(axis) = v3(frame.x_axis).cross(v3(frame.y_axis)).normalized() else {
        return false;
    };
    let (major, minor) = (major.abs(), minor.abs());
    let pad = accept.abs() + (centre.len() + o.len() + major + minor + reach) * 1e-8;
    if !pad.is_finite() {
        return false;
    }
    let mut along = 0.0;
    for _ in 0..MAX_TORUS_STEPS {
        let from = o + d * along - centre;
        let up = from.dot(axis);
        let out = (from - axis * up).len();
        let gap = [out - major, out + major]
            .map(|w| ((w * w + up * up).sqrt() - minor).abs())
            .into_iter()
            .fold(f64::INFINITY, f64::min)
            - pad;
        if !(gap > 0.0) {
            return false;
        }
        along += gap;
        if along >= reach {
            return true;
        }
    }
    false
}

/// Whether `p` lies outside the box `lo`..`hi` grown by `accept`, 1e-8 of the box's size and 1e-12
/// of the largest coordinate, so rounding never puts a point of the box outside it: far from the
/// origin a control point dropped from its weight and the evaluated surface differ by units in the
/// last place of the coordinate, whatever the box's size.
fn outside_box(p: Vec3, lo: Vec3, hi: Vec3, accept: f64) -> bool {
    let size = (hi.x - lo.x).max(hi.y - lo.y).max(hi.z - lo.z).max(0.0);
    let far = [lo, hi, p]
        .iter()
        .flat_map(|v| [v.x, v.y, v.z])
        .fold(0.0_f64, |m, c| m.max(c.abs()));
    let pad = accept.abs() + size * 1e-8 + far * 1e-12;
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
        enclosing_box, ray_crossings, ray_reaches_box, ray_surface, Face, Hom, Query, Record,
    };
    use crate::eval::{Frame, Surface};
    use crate::math::{Vec2, Vec3};

    /// `n` walls standing on a zigzag along x (pitch 1, 1 deep), 10 high and leaning 0.3 along y at
    /// one top corner, so none is flat; every second one is used against its natural normal. With
    /// each wall's middle and the way the zigzag runs there.
    fn zigzag_walls(n: usize) -> (Query, Vec<(Vec3, Vec3)>) {
        let at = |i: usize| (i as f64, (i % 2) as f64);
        let side = |from: [f64; 2], to: [f64; 2]| super::Use {
            edge: 0,
            forward: true,
            pcurve: super::Curve2::Spline {
                knots: vec![0., 0., 1., 1.],
                points: vec![from, to],
            },
        };
        let mut faces = Vec::new();
        let mut middles = Vec::new();
        for i in 0..n {
            let ((x0, y0), (x1, y1)) = (at(i), at(i + 1));
            faces.push(Face {
                deviation: Some(0.0),
                parameters: Some(Surface::Spline {
                    u_knots: vec![0., 0., 1., 1.],
                    v_knots: vec![0., 0., 1., 1.],
                    points: vec![
                        vec![[x0, y0, 0.], [x0, y0, 10.]],
                        vec![[x1, y1, 0.], [x1, y1 + 0.3, 10.]],
                    ],
                }),
                surface: None,
                domain: [[0., 1.], [0., 1.]],
                forward: Some(i % 2 == 0),
                loops: vec![super::Loop::Edges(vec![
                    side([0., 0.], [1., 0.]),
                    side([1., 0.], [1., 1.]),
                    side([1., 1.], [0., 1.]),
                    side([0., 1.], [0., 0.]),
                ])],
            });
            // The mean of the four corners: a bilinear wall's point at (1/2, 1/2).
            let middle = Vec3::new(0.5 * (x0 + x1), 0.5 * (y0 + y1) + 0.075, 5.);
            middles.push((middle, Vec3::new(x1 - x0, y1 - y0, 0.)));
        }
        let edges = vec![super::Edge {
            curve: None,
            interval: [0., 1.],
            faces: Vec::new(),
        }];
        (Query::new(Record { edges, faces }), middles)
    }

    /// Which walls face against the curve they stand on is read with work in step with the number
    /// of walls: a wall's middle is near the boxes of that wall and at most its two neighbours, so
    /// `n` middles are projected onto at most 3 n walls, not n². Every second wall is turned, and
    /// those are the ones found.
    #[test]
    fn faces_against_many_walls_projects_onto_the_walls_near_each_sample() {
        for n in [40, 80] {
            let (q, middles) = zigzag_walls(n);
            let against = q.faces_against(Vec3::Z, &middles, 1e-6);
            assert_eq!(against, (1..n).step_by(2).collect::<Vec<_>>());
            let projected = q.projected.get();
            assert!((n..=3 * n).contains(&projected), "{n} walls: {projected}");
        }
    }

    /// Far from the origin the box of a weighted wall and the wall's evaluated points round apart: at
    /// 1e10 mm a unit in the last place is 2e-6 mm. A face that holds a point near the tolerance is
    /// still found there.
    #[test]
    fn a_face_far_from_the_origin_is_found_at_every_point_it_holds() {
        let accept = 4e-6;
        let (near, _) = zigzag_walls(1);
        let mut held = 0;
        for i in 0..40 {
            let x = 1e10 + 0.37 * f64::from(i);
            let row = |y: f64, w: f64| vec![[x * w, y * w, 0., w], [x * w, y * w, 10. * w, w]];
            let mut record = near.record().clone();
            record.faces[0].parameters = Some(Surface::RationalSpline {
                u_knots: vec![0., 0., 1., 1.],
                v_knots: vec![0., 0., 1., 1.],
                homogeneous: vec![row(0., 0.7), row(1., 1.3)],
            });
            let q = Query::new(record);
            for uv in [[0.3, 0.4], [0.5, 0.5], [0.8, 0.7]] {
                let on = q.face_point(0, uv).unwrap();
                for off in [-1., -0.9, -0.5, 0., 0.5, 0.9, 1.] {
                    let p = on + Vec3::X * (off * accept);
                    if q.face_contains(0, p, accept) {
                        held += 1;
                        assert_eq!(q.faces_at(p, accept).len(), 1, "x {x} uv {uv:?} off {off}");
                    }
                }
            }
        }
        assert!(held > 400, "{held}");
    }

    /// The faces found at a point are those that hold it when every face is asked, with the point
    /// on a wall, off it by less than the tolerance, off it by more, and far away. The last wall
    /// stands in the plane y = 0 with a box of no thickness: only the tolerance decides there.
    #[test]
    fn faces_at_a_point_are_those_that_hold_it_when_every_face_is_asked() {
        let (q, middles) = zigzag_walls(9);
        let mut record = q.record().clone();
        let mut flat = record.faces[0].clone();
        flat.parameters = Some(Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![
                vec![[20., 0., 0.], [20., 0., 10.]],
                vec![[21., 0., 0.], [21., 0., 10.]],
            ],
        });
        record.faces.push(flat);
        let q = Query::new(record);
        let accept = 1e-3;
        let on = Vec3::new(20.5, 0., 5.);
        for off in [0., 0.9 * accept, -0.9 * accept] {
            let found = q.faces_at(on + Vec3::Y * off, accept);
            assert_eq!(found.iter().map(|x| x.1).collect::<Vec<_>>(), [9], "{off}");
        }
        for off in [1.1 * accept, -1.1 * accept, 50.] {
            assert_eq!(q.faces_at(on + Vec3::Y * off, accept), [], "{off}");
        }
        for (middle, _) in middles {
            for off in [0., 0.5 * accept, 3. * accept, 0.2] {
                let p = middle + Vec3::Y * off;
                let mut found: Vec<usize> = q.faces_at(p, accept).iter().map(|x| x.1).collect();
                found.sort_unstable();
                let asked: Vec<usize> = (0..q.record().faces.len())
                    .filter(|f| q.face_contains(*f, p, accept))
                    .collect();
                assert_eq!(found, asked, "{p:?}");
            }
        }
    }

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
    fn an_unreadable_face_only_affects_rays_that_reach_its_parameter_net() {
        // The unknown patch is in [10,11] x [0,1] with z in [1,2]. It cannot block
        // the wall segment at x=0, but must remain unknown at x=10.5.
        let q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(Surface::Spline {
                    u_knots: vec![0., 0., 1., 1.],
                    v_knots: vec![0., 0., 1., 1.],
                    points: vec![
                        vec![[10., 0., 1.], [10., 1., 1.]],
                        vec![[11., 0., 2.], [11., 1., 2.]],
                    ],
                }),
                surface: None,
                domain: [[0., 1.], [0., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        // An unreadable definition remains unknown to the general query, even
        // when its net is distant. Only the segment query uses that certificate.
        assert_eq!(
            q.ray_known(Vec3::new(0., 0.5, 0.), Vec3::Z, 1e-9, 4.),
            (Vec::new(), Some(0))
        );
        assert_eq!(q.ray(Vec3::new(0., 0.5, 0.), Vec3::Z, 1e-9, 4.), Err(0));
        assert_eq!(
            q.ray_known_in_segment(Vec3::new(0., 0.5, 0.), Vec3::Z, 1e-9, 4.),
            (Vec::new(), None)
        );
        assert_eq!(
            q.ray_known_in_segment(Vec3::new(10.5, 0.5, 0.), Vec3::Z, 1e-9, 4.),
            (Vec::new(), Some(0))
        );
        assert_eq!(
            q.ray_known_in_segment(Vec3::new(10.5, 0.5, 0.), Vec3::Z, 1e-9, 0.5),
            (Vec::new(), None)
        );
    }

    /// One face alone, on the whole of `surface` (named, or its parameters only).
    fn one_face(surface: Surface, named: bool, deviation: f64) -> Query {
        Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                deviation: Some(deviation),
                parameters: Some(surface.clone()),
                surface: named.then_some(surface),
                domain: [[0., 1.], [0., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        })
    }

    /// #38592: an arch over x = 0 to 20, 10 wide in y: the parabola on (0, 0), (10, 20), (20, 0) in
    /// x and z, 10 high in the middle, cut in two spans there (its control points are then at the
    /// middles of the two legs). Its control points' box runs to z = 10 and holds the space under
    /// it, and one round the parabola's own three to z = 20 the space above it too. A segment there
    /// is clear of the arch, and is proved so on its patches; one that meets it is not. The same
    /// arch with a middle weight of 1/2 is (2 · 1/2 · 20 / 4) / (3 / 4) = 20/3 high.
    #[test]
    fn a_segment_under_or_over_a_curved_face_is_clear_of_it() {
        let row = |x: f64, z: f64| vec![[x, 0., z], [x, 10., z]];
        let spans = Surface::Spline {
            u_knots: vec![0., 0., 0., 0.5, 1., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![row(0., 0.), row(5., 10.), row(15., 10.), row(20., 0.)],
        };
        let weighted =
            |x: f64, z: f64, w: f64| vec![[x * w, 0., z * w, w], [x * w, 10. * w, z * w, w]];
        let arch = |w: f64| Surface::RationalSpline {
            u_knots: vec![0., 0., 0., 1., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            homogeneous: vec![
                weighted(0., 0., 1.),
                weighted(10., 20., w),
                weighted(20., 0., 1.),
            ],
        };
        let clear = (Vec::new(), None);
        let unknown = (Vec::new(), Some(0));
        for (surface, top) in [(spans, 10.), (arch(1.), 10.), (arch(0.5), 20. / 3.)] {
            for named in [true, false] {
                let q = one_face(surface.clone(), named, 0.);
                let up = |from: f64, reach: f64| {
                    q.ray_known_in_segment(Vec3::new(10., 5., from), Vec3::Z, 1e-9, reach)
                };
                assert_eq!(up(2., 3.), clear, "{top} {named}");
                assert_eq!(up(top - 0.5, 0.4), clear, "{top} {named}");
                assert_eq!(up(top + 0.5, 4.), clear, "{top} {named}");
                assert_eq!(up(2., top), unknown, "{top} {named}");
                // along the arch's own ruling, on it
                let on = Vec3::new(10., 1., top);
                let ruling = q.ray_known_in_segment(on, Vec3::Y, 1e-9, 4.);
                assert_eq!(ruling, unknown, "{top} {named}");
                // the general query says nothing past the box
                let general = q.ray_known(Vec3::new(10., 5., 2.), Vec3::Z, 1e-9, 3.);
                assert_eq!(general, unknown, "{top} {named}");
            }
            // The definition may lie 1 off its net: 2 below it is clear, 0.5 below is not.
            let q = one_face(surface, false, 1.);
            let up =
                |from: f64| q.ray_known_in_segment(Vec3::new(10., 5., from), Vec3::Z, 1e-9, 0.1);
            assert_eq!(up(top - 2.), clear, "{top}");
            assert_eq!(up(top - 0.5), unknown, "{top}");
        }
    }

    /// #38602: a flat wall beside a bend's torus round, in the sphere round the whole torus. The
    /// torus of radii 28 and 5 about z: over its ring at height 10 it is 5 below, and its hole is
    /// open. One of radii 1 and 3 crosses itself: from its centre its inner sheet is 3 - 1 = 2 away
    /// across the axis and √(3² - 1²) = 2.83 along it.
    #[test]
    fn a_segment_beside_or_through_a_torus_is_clear_of_it() {
        let torus = |major_radius: f64, minor_radius: f64| {
            let surface = Surface::Torus {
                frame: Frame {
                    origin: [0., 0., 0.],
                    x_axis: [1., 0., 0.],
                    y_axis: [0., 1., 0.],
                },
                major_radius,
                minor_radius,
                tube_start: 0.,
            };
            one_face(surface, true, 0.)
        };
        let untested = |q: &Query, from: Vec3, d: Vec3, reach: f64| {
            let (hits, untested) = q.ray_known_in_segment(from, d, 1e-9, reach);
            assert_eq!(hits, Vec::new());
            untested.is_some()
        };
        let ring = torus(28., 5.);
        let over = Vec3::new(28., 0., 10.);
        assert!(!untested(&ring, over, Vec3::X, 3.));
        assert!(!untested(&ring, over, -Vec3::Z, 4.9));
        assert!(untested(&ring, over, -Vec3::Z, 5.1));
        assert!(!untested(&ring, Vec3::new(0., 0., -10.), Vec3::Z, 20.));
        // inside the tube, up to its wall and past it
        let inside = Vec3::new(28., 0., 0.);
        assert!(!untested(&ring, inside, Vec3::Z, 4.9));
        assert!(untested(&ring, inside, Vec3::Z, 5.1));
        let crossed = torus(1., 3.);
        let centre = Vec3::new(0., 0., 0.);
        for (d, wall) in [(Vec3::X, 2.), (Vec3::Z, 8.0_f64.sqrt())] {
            assert!(!untested(&crossed, centre, d, wall - 0.05), "{d:?}");
            assert!(untested(&crossed, centre, d, wall + 0.05), "{d:?}");
        }
    }

    #[test]
    fn a_faces_deviation_keeps_rays_outside_its_bare_net_untested() {
        let q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(Surface::Spline {
                    u_knots: vec![0., 0., 1., 1.],
                    v_knots: vec![0., 0., 1., 1.],
                    points: vec![
                        vec![[10., 0., 1.], [10., 1., 1.]],
                        vec![[11., 0., 2.], [11., 1., 2.]],
                    ],
                }),
                surface: None,
                domain: [[0., 1.], [0., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        // x=9.5 misses [10,11], but lies inside its deviation-1 enclosure.
        for (deviation, untested) in [
            (Some(1.0), Some(0)),
            (Some(0.0), None),
            (None, Some(0)),
            (Some(-1.0), Some(0)),
            (Some(f64::NAN), Some(0)),
            (Some(f64::INFINITY), Some(0)),
        ] {
            let mut record = q.record.clone();
            record.faces[0].deviation = deviation;
            let q = Query::new(record);
            assert_eq!(
                q.ray_known_in_segment(Vec3::new(9.5, 0.5, 0.), Vec3::Z, 1e-9, 4.),
                (Vec::new(), untested),
                "{deviation:?}"
            );
        }
    }

    #[test]
    fn a_flat_parameter_net_does_not_prune_a_named_surface() {
        // This plane's patch is [10,11] x [0,1] at z=1. Its zero z
        // extent must not certify exclusion of the separately named support.
        let q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(Surface::Spline {
                    u_knots: vec![0., 0., 1., 1.],
                    v_knots: vec![0., 0., 1., 1.],
                    points: vec![
                        vec![[10., 0., 1.], [10., 1., 1.]],
                        vec![[11., 0., 1.], [11., 1., 1.]],
                    ],
                }),
                surface: Some(Surface::Plane {
                    origin: [0., 0., 1.],
                    u_axis: [1., 0., 0.],
                    v_axis: [0., 1., 0.],
                }),
                domain: [[0., 1.], [0., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        assert_eq!(q.face_box(0), None);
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
                deviation: Some(0.0),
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
                deviation: Some(0.0),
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
                deviation: Some(0.0),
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
                deviation: Some(0.0),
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
                deviation: Some(0.0),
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
                deviation: Some(0.0),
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
    fn exact_analytic_edge_closest_handles_line_and_circle_arc() {
        use crate::eval::vec::VecExt;
        // Quarter circle of radius 2 in XY from t = 0 to pi/2.
        let frame = Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        };
        let q = Query::new(Record {
            edges: vec![super::Edge {
                curve: Some(crate::eval::Curve::Circle { frame, radius: 2.0 }),
                interval: [0.0, std::f64::consts::FRAC_PI_2],
                faces: vec![0],
            }],
            faces: Vec::new(),
        });
        // Interior point along 45 deg: closest point is (sqrt(2), sqrt(2), 0).
        let (d, pt) = q
            .exact_analytic_edge_closest(0, Vec3::new(3.0, 3.0, 0.0))
            .unwrap();
        let expected = Vec3::new(2.0_f64.sqrt(), 2.0_f64.sqrt(), 0.0);
        assert!(pt.dist(expected) < 1e-12, "pt = {pt:?}");
        assert!((d - (3.0 * 2.0_f64.sqrt() - 2.0)).abs() < 1e-12, "d = {d}");
        // Outside arc range (negative y): clamped to start endpoint (2, 0, 0).
        let (_, pt_end) = q
            .exact_analytic_edge_closest(0, Vec3::new(2.0, -3.0, 0.0))
            .unwrap();
        assert!(
            pt_end.dist(Vec3::new(2.0, 0.0, 0.0)) < 1e-12,
            "pt = {pt_end:?}"
        );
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

    /// A cylinder face whose parameterisation puts the angle in `v` (either via a NURBS form
    /// whose `u` runs along the axis or via swapped pcurves on its axial edges) is distinguished
    /// from the standard angle-in-`u` form; a non-cylinder face returns `None`.
    #[test]
    fn cylinder_angle_in_v_detects_swapped_form_and_pcurves() {
        let frame = Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        };
        let cyl = Surface::Cylinder { frame, radius: 2.5 };
        let line_pcurve = |a: [f64; 2], b: [f64; 2]| crate::eval::Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![a, b],
        };
        let seam = super::Edge {
            curve: Some(crate::eval::Curve::Line {
                start: [2.5, 0., 0.],
                end: [2.5, 0., 4.],
            }),
            interval: [0., 1.],
            faces: vec![0, 0],
        };
        // Analytic face with seam pcurve running along v -> angle in u (`false`).
        let standard = Query::new(Record {
            edges: vec![seam.clone()],
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(cyl.clone()),
                surface: Some(cyl.clone()),
                domain: [[0., std::f64::consts::TAU], [0., 4.]],
                forward: Some(false),
                loops: vec![super::Loop::Edges(vec![
                    super::Use {
                        edge: 0,
                        forward: true,
                        pcurve: line_pcurve([0., 0.], [0., 4.]),
                    },
                    super::Use {
                        edge: 0,
                        forward: false,
                        pcurve: line_pcurve([0., 0.], [0., 4.]),
                    },
                ])],
            }],
        });
        assert_eq!(standard.cylinder_angle_in_v(0), Some(false));
        assert_eq!(standard.cylinder_angle_in_v(1), None);

        // Analytic face with seam pcurve running along u -> angle in v (`true`).
        let swapped = Query::new(Record {
            edges: vec![seam.clone()],
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(cyl.clone()),
                surface: Some(cyl.clone()),
                domain: [[0., 4.], [0., std::f64::consts::TAU]],
                forward: Some(false),
                loops: vec![super::Loop::Edges(vec![
                    super::Use {
                        edge: 0,
                        forward: true,
                        pcurve: line_pcurve([0., 0.], [4., 0.]),
                    },
                    super::Use {
                        edge: 0,
                        forward: false,
                        pcurve: line_pcurve([0., 0.], [4., 0.]),
                    },
                ])],
            }],
        });
        assert_eq!(swapped.cylinder_angle_in_v(0), Some(true));

        // NURBS form whose u varies along z (height) and v varies around the cylinder (angle).
        let nurbs_height_in_u = Surface::Spline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 1., 1.],
            points: vec![
                vec![[2.5, 0., 0.], [0., 2.5, 0.]],
                vec![[2.5, 0., 4.], [0., 2.5, 4.]],
            ],
        };
        let nurbs_q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(nurbs_height_in_u),
                surface: Some(cyl.clone()),
                domain: [[0., 1.], [0., 1.]],
                forward: Some(false),
                loops: Vec::new(),
            }],
        });
        assert_eq!(nurbs_q.cylinder_angle_in_v(0), Some(true));

        // Non-cylinder face -> None.
        let plane = Surface::Plane {
            origin: [0.; 3],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        };
        let plane_q = Query::new(Record {
            edges: Vec::new(),
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(plane.clone()),
                surface: Some(plane),
                domain: [[0., 1.], [0., 1.]],
                forward: Some(true),
                loops: Vec::new(),
            }],
        });
        assert_eq!(plane_q.cylinder_angle_in_v(0), None);
    }

    /// A radius-100 cylinder with bottom z = 0 and an elliptical top rim
    /// `p(t) = (100 cos t, 100 sin t, 200 - 20 sin t)` reaches z = 220 at `t = 3π/2`.
    /// Both the closed-form conic path (`Curve::Ellipse`, over the full loop and over `[π, 2π]`
    /// where both endpoints and the chord sit at z = 200) and the 3-arc rational NURBS path
    /// (where `t = 3π/2` is strictly interior to the arc `[4π/3, 2π]`, neither an endpoint nor the
    /// midpoint) recover `[0, 220]` within `1e-5` mm with `within_tolerance = true`.
    #[test]
    fn cylinder_axial_extent_finds_elliptical_rim_peak_for_conic_and_nurbs() {
        let cyl_frame = Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        };
        let cyl = Surface::Cylinder {
            frame: cyl_frame.clone(),
            radius: 100.,
        };
        let pcurve = crate::eval::Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![[0., 0.], [1., 0.]],
        };
        let bottom = super::Edge {
            curve: Some(crate::eval::Curve::Circle {
                frame: cyl_frame.clone(),
                radius: 100.,
            }),
            interval: [0., std::f64::consts::TAU],
            faces: vec![0],
        };
        let r_y = crate::math::det::hypot(100., 20.);
        let ellipse_frame = Frame {
            origin: [0., 0., 200.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 100. / r_y, -20. / r_y],
        };
        for interval in [
            [0., std::f64::consts::TAU],
            [std::f64::consts::PI, std::f64::consts::TAU],
        ] {
            let top = super::Edge {
                curve: Some(crate::eval::Curve::Ellipse {
                    frame: ellipse_frame.clone(),
                    radii: [100., r_y],
                }),
                interval,
                faces: vec![0],
            };
            let q = Query::new(Record {
                edges: vec![bottom.clone(), top],
                faces: vec![Face {
                    deviation: Some(0.0),
                    parameters: Some(cyl.clone()),
                    surface: Some(cyl.clone()),
                    domain: [[0., 220.], [0., std::f64::consts::TAU]],
                    forward: Some(false),
                    loops: vec![super::Loop::Edges(vec![
                        super::Use {
                            edge: 0,
                            forward: true,
                            pcurve: pcurve.clone(),
                        },
                        super::Use {
                            edge: 1,
                            forward: true,
                            pcurve: pcurve.clone(),
                        },
                    ])],
                }],
            });
            let ext = q.cylinder_axial_extent(0, 1e-5).unwrap();
            assert!(ext.within_tolerance, "{ext:?}");
            assert!(
                ext.range[0].abs() < 1e-9 && (ext.range[1] - 220.0).abs() < 1e-9,
                "interval={interval:?}: {ext:?}"
            );
        }

        // Exact 3-arc (120 deg each) rational quadratic NURBS of the same ellipse.
        // The peak z = 220 at t = 3π/2 lies strictly inside the third arc [4π/3, 2π].
        let s3 = 3.0_f64.sqrt();
        let w = 0.5_f64;
        let pt = |x: f64, y: f64, wt: f64| [x * wt, y * wt, (200.0 - 0.2 * y) * wt, wt];
        let nurbs_top = super::Edge {
            curve: Some(crate::eval::Curve::RationalSpline {
                knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 3.],
                homogeneous: vec![
                    pt(100., 0., 1.0),
                    pt(100., 100. * s3, w),
                    pt(-50., 50. * s3, 1.0),
                    pt(-200., 0., w),
                    pt(-50., -50. * s3, 1.0),
                    pt(100., -100. * s3, w),
                    pt(100., 0., 1.0),
                ],
            }),
            interval: [0., 3.],
            faces: vec![0],
        };
        let q_nurbs = Query::new(Record {
            edges: vec![bottom, nurbs_top],
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(cyl.clone()),
                surface: Some(cyl),
                domain: [[0., 220.], [0., std::f64::consts::TAU]],
                forward: Some(false),
                loops: vec![super::Loop::Edges(vec![
                    super::Use {
                        edge: 0,
                        forward: true,
                        pcurve: pcurve.clone(),
                    },
                    super::Use {
                        edge: 1,
                        forward: true,
                        pcurve,
                    },
                ])],
            }],
        });
        let ext = q_nurbs.cylinder_axial_extent(0, 1e-5).unwrap();
        assert!(ext.within_tolerance, "{ext:?}");
        assert!(
            ext.range[0].abs() < 1e-9 && (ext.range[1] - 220.0).abs() <= 1e-5,
            "{ext:?}"
        );
    }

    /// When a spline edge hits the halving budget before meeting `tolerance`, the query reports
    /// `within_tolerance = false` instead of claiming exactness; when an edge cannot be read, the
    /// query returns `None`.
    #[test]
    fn cylinder_axial_extent_reports_capped_subdivision_and_unreadable_edges() {
        let frame = Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        };
        let cyl = Surface::Cylinder {
            frame: frame.clone(),
            radius: 10.,
        };
        let pcurve = crate::eval::Curve2::Spline {
            knots: vec![0., 0., 1., 1.],
            points: vec![[0., 0.], [1., 0.]],
        };
        let bottom = super::Edge {
            curve: Some(crate::eval::Curve::Circle { frame, radius: 10. }),
            interval: [0., std::f64::consts::TAU],
            faces: vec![0],
        };
        // 4000 asymmetric quadratic Bézier arches alternating [10, 12, 10.5] and [10.5, 12, 10]:
        // each arch's peak (~11.1429) lies off its midpoint (t = 4/7 or 3/7), so each arch needs
        // multiple halvings to tighten its hull to 1e-5 mm, exceeding MAX_PIECES (16384).
        let spans = 4000usize;
        let mut knots = vec![0., 0., 0.];
        for i in 1..spans {
            knots.push(i as f64);
            knots.push(i as f64);
        }
        knots.extend([spans as f64, spans as f64, spans as f64]);
        let mut points = vec![[10., 0., 10.]];
        for i in 0..spans {
            let end_z = if i % 2 == 0 { 10.5 } else { 10.0 };
            points.push([10., 0., 12.]);
            points.push([10., 0., end_z]);
        }
        let capped_top = super::Edge {
            curve: Some(crate::eval::Curve::Spline { knots, points }),
            interval: [0., spans as f64],
            faces: vec![0],
        };
        let q = Query::new(Record {
            edges: vec![bottom.clone(), capped_top],
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(cyl.clone()),
                surface: Some(cyl.clone()),
                domain: [[0., 12.], [0., std::f64::consts::TAU]],
                forward: Some(false),
                loops: vec![super::Loop::Edges(vec![
                    super::Use {
                        edge: 0,
                        forward: true,
                        pcurve: pcurve.clone(),
                    },
                    super::Use {
                        edge: 1,
                        forward: true,
                        pcurve: pcurve.clone(),
                    },
                ])],
            }],
        });
        let ext = q.cylinder_axial_extent(0, 1e-5).unwrap();
        assert!(
            !ext.within_tolerance,
            "capped subdivision must report false: {ext:?}"
        );

        // Unreadable edge -> None (never falls back to ends and middle).
        let bad = Query::new(Record {
            edges: vec![
                bottom,
                super::Edge {
                    curve: None,
                    interval: [0., 1.],
                    faces: vec![0],
                },
            ],
            faces: vec![Face {
                deviation: Some(0.0),
                parameters: Some(cyl.clone()),
                surface: Some(cyl),
                domain: [[0., 10.], [0., std::f64::consts::TAU]],
                forward: Some(false),
                loops: vec![super::Loop::Edges(vec![
                    super::Use {
                        edge: 0,
                        forward: true,
                        pcurve: pcurve.clone(),
                    },
                    super::Use {
                        edge: 1,
                        forward: true,
                        pcurve,
                    },
                ])],
            }],
        });
        assert_eq!(bad.cylinder_axial_extent(0, 1e-5), None);
    }
}
