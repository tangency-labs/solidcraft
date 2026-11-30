//! Exact queries on a B-rep record ([`Query`]): points and tangents along its edges, how far a
//! point is from an edge, where a point lies on its faces and which way they face there, and
//! which faces a ray meets. The record's curves, surfaces and pcurves are copied into the
//! kernel's evaluation types through `solidcore-convert` once, when the query is made, and every
//! answer is the kernel's ([`solidcore::eval::query`]); nothing here computes.

use solidcore::eval::query as k;
use solidcore_convert::curve_context::BodyCurveContext;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::brep::{Brep, Loop, Shell};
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

/// A record ready for exact queries (see the module docs).
#[derive(Debug)]
pub struct Query<'a> {
    record: &'a Brep,
    inner: k::Query,
}

/// A record as the kernel reads it: its edges and faces copied through `solidcore-convert`
/// once, each face told whether its shell reads it along its natural normal. A curve or
/// surface the conversion refuses (geometry too deep) is one the kernel cannot evaluate, as a
/// malformed one.
pub(crate) fn kernel_record(record: &Brep) -> k::Record {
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
    let edges = record
        .edges
        .iter()
        .map(|e| k::Edge {
            curve: solidcore_convert::curve(e.parameters()).ok(),
            interval: e.interval,
            faces: e.uses.iter().map(|u| u.face as usize).collect(),
        })
        .collect();
    let faces = record
        .faces
        .iter()
        .zip(forward)
        .map(|(f, forward)| k::Face {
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
        let curves = (!record.screw_owners.is_empty())
            .then(|| BodyCurveContext::new(record).ok())
            .flatten();
        let inner =
            k::Query::with_shared_edges(kernel_record(record), |i| curves.as_ref()?.edge(i).ok());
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

    /// A B-spline approximation of an exact on-surface edge `e` over `interval` within `tol` mm,
    /// together with its parameter interval.
    #[must_use]
    pub fn edge_spline(
        &self,
        e: usize,
        interval: [f64; 2],
        tol: f64,
    ) -> Option<(solidcore_record::brep::Curve, [f64; 2])> {
        let edge = self.record.edges.get(e)?;
        let [t0, t1] = interval;
        if !(t0.is_finite() && t1.is_finite() && t1 > t0 && tol.is_finite() && tol > 0.0) {
            return None;
        }
        let k = solidcore::Kernel::default();
        let built = match edge.parameters() {
            solidcore_record::brep::Curve::OnSurfaceRef {
                owner,
                uv_curve,
                domain,
            } => {
                let owner_rec = self.record.screw_owners.get(*owner as usize)?;
                let surface = solidcore::surface::procedural_sweep::ProceduralSweep::from_record(
                    &solidcore_convert::sweep::procedural_sweep(owner_rec),
                )
                .ok()?;
                solidcore::curve::from_parameters::on_screw_surface(
                    &k,
                    &surface,
                    &solidcore_convert::curve2(uv_curve),
                    *domain,
                    interval,
                )
                .ok()?
            }
            solidcore_record::brep::Curve::OnSurface { .. } => {
                let c = solidcore_convert::curve(edge.parameters()).ok()?;
                solidcore::curve::from_parameters::from_parameters(&k, &c, interval).ok()?
            }
            _ => return None,
        };
        let opts = solidcore::curve::curve::p1::ApproximateCurveOptions {
            create_analytics: false,
            match_parameterization: false,
            just_copy_bsplines: false,
        };
        let approx = built
            .curve
            .approximate_curve(
                &k,
                &[built.interval.min(), built.interval.max()],
                tol,
                &opts,
            )
            .ok()?;
        let rec = solidcore::curve::from_parameters::record_of(
            &k,
            &approx.curve,
            &approx.curve.natural_interval(),
        )
        .ok()?;
        let curve = solidcore_convert::record_curve(rec.curve).ok()?;
        Some((curve, rec.interval))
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
}

#[cfg(test)]
mod tests;
