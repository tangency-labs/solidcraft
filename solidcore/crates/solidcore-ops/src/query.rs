//! Exact queries on a B-rep record ([`Query`]): points and tangents along its edges, how far a
//! point is from an edge, where a point lies on its faces and which way they face there, which
//! face an edge carries on past in a direction and which holds the most of one, and which faces a
//! ray meets. The record's curves, surfaces and pcurves are copied into the kernel's evaluation
//! types through `solidcore-convert` once, when the query is made, and every answer is the
//! kernel's ([`solidcore::eval::query`]); nothing here computes.

use solidcore::eval::query as k;
pub use solidcore::eval::query::{AxialExtent, FaceHolding, FacePast};
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::brep::{Brep, Edge, Loop, Shell};
use solidcore_record::Vec3;

/// One stretch of an edge on a body's outline ([`Query::outline_stretches`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineStretch {
    /// Into the record's edges.
    pub edge: usize,
    /// Its interval on the edge's parameter.
    pub range: [f64; 2],
    /// Its points at the ends of `range`.
    pub ends: [Vec3; 2],
    /// It is the whole edge.
    pub whole: bool,
}

/// The largest circle that fits on a face ([`Query::face_narrower_than`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceWidth {
    /// Its diameter (mm).
    pub width: f64,
    /// Its centre, on the face.
    pub at: [f64; 3],
}

impl FaceWidth {
    /// How long a strip as wide as this circle is with `area` mm² (mm): exact for a rectangle and
    /// for a band round a cylinder. `None` where that is no length.
    #[must_use]
    pub fn length(&self, area: f64) -> Option<f64> {
        solidcore::eval::query::strip_length(area, self.width)
    }
}

/// A record ready for exact queries (see the module docs).
#[derive(Debug)]
pub struct Query<'a> {
    record: &'a Brep,
    inner: k::Query,
}

/// An edge as the kernel reads it, its curve copied through `solidcore-convert`.
fn kernel_edge(e: &Edge) -> k::Edge {
    k::Edge {
        curve: solidcore_convert::curve(e.parameters()).ok(),
        interval: e.interval,
        faces: e.uses.iter().map(|u| u.face as usize).collect(),
    }
}

/// How far `edge` reaches along `axis` from `origin`, computed to within `tolerance` mm
/// ([`k::Query::edge_axial_extent`]): of a record, only this edge is read.
#[must_use]
pub fn edge_axial_extent(
    edge: &Edge,
    origin: Vec3,
    axis: Vec3,
    tolerance: f64,
) -> Option<AxialExtent> {
    let one = k::Record {
        edges: vec![kernel_edge(edge)],
        faces: Vec::new(),
    };
    k::Query::new(one).edge_axial_extent(0, vec3(origin), vec3(axis), tolerance)
}

/// A record as the kernel reads it: its edges and faces copied through `solidcore-convert`
/// once, each face told whether its shell reads it along its natural normal. A curve or
/// surface the conversion refuses (geometry too deep) is one the kernel cannot evaluate, as a
/// malformed one.
pub fn kernel_record(record: &Brep) -> k::Record {
    let mut forward = vec![None; record.faces.len()];
    for shell in &record.shells {
        if let Shell::Faces { faces, .. } = shell {
            for of in faces {
                if let Some(slot) = forward.get_mut(of.face as usize) {
                    *slot = Some(of.forward);
                }
            }
        }
    }
    let edges = record.edges.iter().map(kernel_edge).collect();
    let faces = record
        .faces
        .iter()
        .zip(forward)
        .map(|(f, forward)| k::Face {
            deviation: match &f.surface {
                solidcore_record::brep::Surface::Blend { definition } => {
                    use solidcore_record::brep::blend::BlendDefinition;
                    match definition.as_ref() {
                        BlendDefinition::Procedural(d) => Some(d.bound),
                        BlendDefinition::ExactRound(_) => Some(0.0),
                        BlendDefinition::Offset(d) => Some(d.bound),
                        // net_bound compares against the offset of B, not of S.
                        BlendDefinition::BlendOffset(_) => None,
                    }
                }
                solidcore_record::brep::Surface::Sweep { definition } => Some(definition.bound),
                _ => Some(0.0),
            },
            parameters: solidcore_convert::surface(f.parameters()).ok(),
            surface: solidcore_convert::surface(&f.surface).ok(),
            domain: f.domain,
            forward,
            loops: f
                .loops
                .iter()
                .map(|l| match l {
                    Loop::Edges { edges } => k::Loop::Edges(
                        edges
                            .iter()
                            .map(|u| k::Use {
                                edge: u.edge as usize,
                                forward: u.forward,
                                pcurve: solidcore_convert::curve2(&u.pcurve),
                            })
                            .collect(),
                    ),
                    Loop::Vertex { vertex } => {
                        k::Loop::Vertex(record.vertices.get(*vertex as usize).map(|v| v.point))
                    }
                })
                .collect(),
        })
        .collect();
    k::Record { edges, faces }
}

impl<'a> Query<'a> {
    /// The record made ready. A curve or surface the conversion refuses (geometry too deep) is
    /// one the queries cannot evaluate, as a malformed one.
    #[must_use]
    pub fn new(record: &'a Brep) -> Query<'a> {
        let inner = k::Query::new(kernel_record(record));
        Query { record, inner }
    }

    /// The record it reads.
    #[must_use]
    pub fn record(&self) -> &'a Brep {
        self.record
    }

    /// Edge `e`'s point and derivative at `t` on its parameter. `None` for a traced
    /// intersection curve (its tangent is not held).
    #[must_use]
    pub fn edge_at(&self, e: usize, t: f64) -> Option<(Vec3, Vec3)> {
        self.inner
            .edge_at(e, t)
            .map(|(p, d)| (record_vec3(p), record_vec3(d)))
    }

    /// Edge `e`'s interval on its parameter, from its start vertex to its end vertex.
    #[must_use]
    pub fn edge_interval(&self, e: usize) -> Option<[f64; 2]> {
        self.inner.edge_interval(e)
    }

    /// The faces edge `e` bounds, once for each time a loop uses it.
    #[must_use]
    pub fn edge_faces(&self, e: usize) -> Vec<usize> {
        self.inner.edge_faces(e)
    }

    /// Points of edge `e` from its start to its end, each with its parameter, as many as keep
    /// the curve within `sag` mm of the chords between them (a sample, not a bound).
    #[must_use]
    pub fn edge_points(&self, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>> {
        self.inner
            .edge_points(e, sag)
            .map(|v| v.into_iter().map(|(t, p)| (t, record_vec3(p))).collect())
    }

    /// How wide face `f` is where it is narrower than `limit` mm: the largest circle that fits on
    /// it, measured straight through space ([`solidcore::eval::query::Query::face_narrower_than`],
    /// where what is proved and what is searched is set out). `None` where a circle `limit` wide
    /// fits.
    ///
    /// # Errors
    /// [`crate::Error::Refused`] for a `limit` that is not finite and above 0, a face the record
    /// does not have, one whose surface or trims cannot be read, or one not known to lie closely
    /// enough to the surface it is measured on; [`crate::Error::Cancelled`] when the token over
    /// this thread's calls fires ([`crate::cancel`]).
    pub fn face_narrower_than(&self, f: usize, limit: f64) -> crate::Result<Option<FaceWidth>> {
        self.inner
            .face_narrower_than(f, limit, crate::cancel::current().as_ref())
            .map_err(crate::error::status)
            .map(|w| {
                w.map(|w| FaceWidth {
                    width: w.width,
                    at: [w.at.x, w.at.y, w.at.z],
                })
            })
    }

    /// The stretches of the body's edges on its outline seen along `view` (a unit vector toward
    /// the viewer), for a body of size `size` (mm): edge by edge, each with its interval on the
    /// edge's parameter, its points at the ends and whether it is the whole edge
    /// ([`solidcore::eval::outline::stretches`], where what is outline is set out, and how far
    /// its sampling sees). Each edge's own tolerance is taken from the record.
    ///
    /// # Errors
    /// [`crate::Error::Refused`] for a `view` that is not a finite unit vector, a `size` that is
    /// not finite and positive, an edge or face that cannot be read, or an edge that bounds more
    /// than two faces.
    pub fn outline_stretches(&self, view: Vec3, size: f64) -> crate::Result<Vec<OutlineStretch>> {
        let tolerance: Vec<f64> = self.record.edges.iter().map(|e| e.tolerance).collect();
        solidcore::eval::outline::stretches(&self.inner, vec3(view), size, &tolerance)
            .map_err(crate::error::status)
            .map(|v| {
                v.into_iter()
                    .map(|s| OutlineStretch {
                        edge: s.edge,
                        range: s.range,
                        ends: s.ends.map(record_vec3),
                        whole: s.whole,
                    })
                    .collect()
            })
    }

    /// How far `p` is from edge `e`.
    #[must_use]
    pub fn edge_distance(&self, e: usize, p: Vec3, sag: f64) -> Option<f64> {
        self.inner.edge_distance(e, vec3(p), sag)
    }

    /// As [`Query::edge_distance`], from `points`, the edge's own [`Query::edge_points`] taken
    /// once by a caller measuring many points from one edge: the same answer, bit for bit.
    #[must_use]
    pub fn edge_distance_from(&self, e: usize, points: &[(f64, Vec3)], p: Vec3) -> Option<f64> {
        self.inner
            .edge_distance_from(e, points.iter().map(|(t, q)| (*t, vec3(*q))), vec3(p))
    }

    /// The parameters on face `f` of `p`, a point within `accept` mm of its surface.
    #[must_use]
    pub fn face_uv(&self, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        self.inner.face_uv(f, vec3(p), accept)
    }

    /// Face `f`'s unit normal at its parameters `uv`, out of the material.
    #[must_use]
    pub fn face_normal(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        self.inner.face_normal(f, uv).map(record_vec3)
    }

    /// Exact point on face `f`'s parameter surface at `uv`.
    #[must_use]
    pub fn face_point(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        self.inner.face_point(f, uv).map(record_vec3)
    }

    /// Of the faces edge `e` bounds, the one whose direction past the edge at its parameter `t`
    /// runs most along `leave` ([`k::Query::face_past_edge`]).
    #[must_use]
    pub fn face_past_edge(&self, e: usize, t: f64, leave: Vec3, accept: f64) -> Option<FacePast> {
        self.inner.face_past_edge(e, t, vec3(leave), accept)
    }

    /// Of the faces edge `e` bounds, the one whose tangent plane at its parameter `t` holds the
    /// most of the unit direction `dir` ([`k::Query::face_holding`]).
    #[must_use]
    pub fn face_holding(&self, e: usize, t: f64, dir: Vec3, accept: f64) -> Option<FaceHolding> {
        self.inner.face_holding(e, t, vec3(dir), accept)
    }

    /// Whether face `f`'s surface folds back on itself ([`k::Query::face_folds`]).
    #[must_use]
    pub fn face_folds(&self, f: usize) -> Option<bool> {
        self.inner.face_folds(f)
    }

    /// The foot of `p` on face `f`'s surface sought from `near`, and how far `p` lies from it
    /// (the kernel's projection, however far `p` lies); `None` where it does not settle.
    #[must_use]
    pub fn face_foot(&self, f: usize, p: Vec3, near: [f64; 2]) -> Option<([f64; 2], f64)> {
        self.inner.face_foot(f, vec3(p), near)
    }

    /// Whether face `f` holds its parameters `uv` (the kernel's exact even–odd rule on its
    /// pcurves); `None` where the rule does not answer (`uv` within rounding of a loop).
    #[must_use]
    pub fn face_holds_uv(&self, f: usize, uv: [f64; 2]) -> Option<bool> {
        self.inner.face_holds_uv(f, uv)
    }

    /// Whether `p` lies on face `f`: within `accept` mm of its surface, and inside its loops or
    /// within `accept` mm of one of them.
    #[must_use]
    pub fn face_contains(&self, f: usize, p: Vec3, accept: f64) -> bool {
        self.inner.face_contains(f, vec3(p), accept)
    }

    /// The faces `p` lies on, nearest first, each with how far `p` is from it.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        self.inner.faces_at(vec3(p), accept)
    }

    /// The faces that face against the curves `samples` lie on, ascending: each sample a point on
    /// a curve and its direction there, a face through it meant to face along that direction
    /// crossed with `normal` ([`k::Query::faces_against`]).
    #[must_use]
    pub fn faces_against(&self, normal: Vec3, samples: &[(Vec3, Vec3)], accept: f64) -> Vec<usize> {
        let samples: Vec<_> = samples.iter().map(|(p, d)| (vec3(*p), vec3(*d))).collect();
        self.inner.faces_against(vec3(normal), &samples, accept)
    }

    /// Where the ray from `o` along `d` meets the faces ahead of `o`, no further than `reach`
    /// (`f64::INFINITY` for the whole ray): each meeting's distance, face and point, nearest first.
    /// A face the ray cannot meet exactly (a torus, a spline, a revolution or a blend) is left out
    /// when the ray passes clear of a box the whole surface lies in; a `reach` no further than
    /// `accept` gives no meetings.
    ///
    /// # Errors
    /// The first face the ray cannot meet exactly and cannot rule out: its box (a spline's control
    /// points, a torus's sphere, grown by `accept`) meets the ray within `reach`, or it has none (a
    /// revolution, a blend); or a face whose surface (a plane, a cylinder, any analytic one) the
    /// ray meets within `reach` where the face cannot say whether the point is on it: its
    /// parameters or its loops not readable, or (readable geometry is no guarantee) its
    /// parameter net's search finding no point there while the net's box does not rule one out.
    pub fn ray(
        &self,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
    ) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        self.inner.ray(vec3(o), vec3(d), accept, reach).map(|v| {
            v.into_iter()
                .map(|(s, f, q)| (s, f, record_vec3(q)))
                .collect()
        })
    }

    /// As [`Query::ray`], but answering what it can: the meetings with every face the ray meets
    /// exactly or rules out by its box, nearest first, and the first face it can do neither for,
    /// if any ([`k::Query::ray_known`]). A meeting given is certain; the untested face is an
    /// unknown that could come before it.
    #[must_use]
    pub fn ray_known(
        &self,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
    ) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let (hits, untested) = self.inner.ray_known(vec3(o), vec3(d), accept, reach);
        (
            hits.into_iter()
                .map(|(s, f, q)| (s, f, record_vec3(q)))
                .collect(),
            untested,
        )
    }

    /// Partial wall-segment answer using certified enclosures for unreadable faces.
    #[must_use]
    pub fn ray_known_in_segment(
        &self,
        o: Vec3,
        d: Vec3,
        accept: f64,
        reach: f64,
    ) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let (hits, untested) = self
            .inner
            .ray_known_in_segment(vec3(o), vec3(d), accept, reach);
        (
            hits.into_iter()
                .map(|(s, f, q)| (s, f, record_vec3(q)))
                .collect(),
            untested,
        )
    }

    /// Nearest point on the body's analytic faces strictly inside the ball about `center` of
    /// radius `radius`, and the untested non-analytic faces whose enclosing boxes may enter it
    /// ([`k::Query::closest_in_ball_known`]).
    #[must_use]
    pub fn closest_in_ball_known(
        &self,
        center: Vec3,
        radius: f64,
        accept: f64,
    ) -> (Option<(f64, usize, Vec3)>, Vec<usize>) {
        let (best, untested) = self
            .inner
            .closest_in_ball_known(vec3(center), radius, accept);
        (best.map(|(d, f, q)| (d, f, record_vec3(q))), untested)
    }

    /// Whether manifold edge `e` meets its two adjacent faces outward (`Some(true)`, convex) or
    /// inward (`Some(false)`, concave) by more than `min_angle_rad` radians
    /// ([`k::Query::sharp_edge_side`]).
    #[must_use]
    pub fn sharp_edge_side(&self, e: usize, min_angle_rad: f64, accept: f64) -> Option<bool> {
        self.inner.sharp_edge_side(e, min_angle_rad, accept)
    }

    /// Parameter spans `[t_lo, t_hi]` along manifold edges whose adjacent faces meet convexly by
    /// more than `min_angle_rad` radians ([`k::Query::sharp_convex_edges`]).
    #[must_use]
    pub fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(usize, [f64; 2])> {
        self.inner.sharp_convex_edges(min_angle_rad, accept)
    }

    /// Whether `p` lies within `margin` mm of any edge span in `edges`
    /// ([`k::Query::point_near_edges`]).
    #[must_use]
    pub fn point_near_edges(&self, edges: &[(usize, [f64; 2])], p: Vec3, margin: f64) -> bool {
        self.inner.point_near_edges(edges, vec3(p), margin)
    }

    /// Cylinder frame, radius, boundary extent, and side from exact geometry.
    #[must_use]
    pub fn cylinder_face(
        &self,
        f: usize,
        tolerance: f64,
    ) -> Option<(Vec3, Vec3, f64, [f64; 2], bool)> {
        let (origin, axis, radius, range, internal) = self.inner.cylinder_face(f, tolerance)?;
        Some((
            record_vec3(origin),
            record_vec3(axis),
            radius,
            range,
            internal,
        ))
    }

    /// Whether cylinder face `f`'s parameterisation puts the angle round its axis in `v` and the
    /// height in `u` ([`k::Query::cylinder_angle_in_v`]).
    #[must_use]
    pub fn cylinder_angle_in_v(&self, f: usize) -> Option<bool> {
        self.inner.cylinder_angle_in_v(f)
    }

    /// The axial extent of cylinder face `f`'s boundary edges along its axis from its frame's
    /// origin, computed to within `tolerance` mm ([`k::Query::cylinder_axial_extent`]).
    #[must_use]
    pub fn cylinder_axial_extent(&self, f: usize, tolerance: f64) -> Option<AxialExtent> {
        self.inner.cylinder_axial_extent(f, tolerance)
    }
}

#[cfg(test)]
mod tests;
