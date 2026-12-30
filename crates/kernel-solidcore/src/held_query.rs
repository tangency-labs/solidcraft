//! A body another kernel holds made ready for exact queries by that kernel
//! ([`solidcraft_kernel_api::HeldBody::queries`]) and asked in the body's own indices: what the
//! router's `Query` answers such a body with, so its record is not made for them.
//!
//! Each face and edge index is numbered into the kernel's id through the body's topology
//! ([`crate::topology::canonical`]), and each id the kernel answers with back into an index; a
//! kernel that gives no topology is not asked (its ids are never guessed), and the record
//! answers. A kernel that panics answers nothing (logged), as a query with no answer.

use solidcore_record::Vec3;
use solidcraft_kernel_api::HeldQueries;
use solidcraft_kernel_api::query::{AxialExtent, OutlineStretch, QueryRefused};

use crate::topology::Numbering;

/// A held body's exact queries, asked in its own face and edge indices ([`crate::Body::held_query`]).
pub struct HeldQuery<'a> {
    queries: Box<dyn HeldQueries + 'a>,
    numbering: &'a Numbering,
    backend: &'static str,
    faces: usize,
}

impl std::fmt::Debug for HeldQuery<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeldQuery").field("backend", &self.backend).finish_non_exhaustive()
    }
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn vec3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

impl<'a> HeldQuery<'a> {
    pub(crate) fn new(queries: Box<dyn HeldQueries + 'a>, numbering: &'a Numbering, backend: &'static str, faces: usize) -> Self {
        HeldQuery { queries, numbering, backend, faces }
    }

    /// The kernel's answer to `what`, or `none` when it panics (logged).
    fn ask<T>(&self, what: &str, none: T, f: impl FnOnce(&dyn HeldQueries) -> T) -> T {
        match crate::guard(what, || Ok(f(&*self.queries))) {
            Ok(answer) => answer,
            Err(e) => {
                log::warn!("the body {} holds gives no {what}: {e}", self.backend);
                none
            }
        }
    }

    fn face_id(&self, face: usize) -> Option<u64> {
        self.numbering.face_id(face)
    }

    fn edge_id(&self, edge: usize) -> Option<u64> {
        self.numbering.edge_id(edge)
    }

    /// Face `id`'s index; `None` for an id the body's topology does not have (logged).
    fn face_index(&self, id: u64) -> Option<usize> {
        let index = self.numbering.faces.get(&id).map(|&i| i as usize);
        if index.is_none() {
            log::warn!("the body {} holds answers with face {id}, which its topology does not have", self.backend);
        }
        index
    }

    /// Edge `id`'s index; `None` for an id the body's topology does not have (logged).
    fn edge_index(&self, id: u64) -> Option<usize> {
        let index = self.numbering.edges.get(&id).map(|&i| i as usize);
        if index.is_none() {
            log::warn!("the body {} holds answers with edge {id}, which its topology does not have", self.backend);
        }
        index
    }

    /// Edge `e`'s point and derivative at `t` on its kernel's parameter.
    #[must_use]
    pub fn edge_at(&self, e: usize, t: f64) -> Option<(Vec3, Vec3)> {
        let id = self.edge_id(e)?;
        self.ask("edge point", None, |q| q.edge_at(id, t)).map(|(p, d)| (vec3(p), vec3(d)))
    }

    /// Edge `e`'s interval on its kernel's parameter.
    #[must_use]
    pub fn edge_interval(&self, e: usize) -> Option<[f64; 2]> {
        let id = self.edge_id(e)?;
        self.ask("edge interval", None, |q| q.edge_interval(id))
    }

    /// The faces edge `e` bounds, once for each time a loop uses it. A face the topology does not
    /// have is left out (logged): a topology that lacks it cannot name it in a loop either, and
    /// every caller walks these faces as the topology's own.
    #[must_use]
    pub fn edge_faces(&self, e: usize) -> Vec<usize> {
        let Some(id) = self.edge_id(e) else { return Vec::new() };
        self.ask("edge faces", Vec::new(), |q| q.edge_faces(id)).into_iter().filter_map(|f| self.face_index(f)).collect()
    }

    /// Whether edge `e` is a straight line, as its kernel holds the curve.
    #[must_use]
    pub fn edge_is_line(&self, e: usize) -> bool {
        self.edge_id(e).is_some_and(|id| self.ask("edge kind", false, |q| q.edge_is_line(id)))
    }

    /// Points of edge `e` within `sag` of its chords, each with its parameter.
    #[must_use]
    pub fn edge_points(&self, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>> {
        let id = self.edge_id(e)?;
        self.ask("edge points", None, |q| q.edge_points(id, sag)).map(|points| points.into_iter().map(|(t, p)| (t, vec3(p))).collect())
    }

    /// The stretches of the body's edges on its outline seen along `view`.
    ///
    /// # Errors
    /// The kernel's refusal, or an edge its topology does not have.
    pub fn outline_stretches(&self, view: Vec3, size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
        let given = self.ask("outline", Err(QueryRefused(format!("the body {} holds gives no outline", self.backend))), |q| {
            q.outline_stretches(arr(view), size)
        })?;
        given
            .into_iter()
            .map(|s| {
                let edge = u64::try_from(s.edge).ok().and_then(|id| self.edge_index(id));
                edge.map(|edge| OutlineStretch { edge, ..s })
                    .ok_or_else(|| QueryRefused(format!("an outline on edge {}, which the body does not have", s.edge)))
            })
            .collect()
    }

    /// How far `p` is from edge `e`.
    #[must_use]
    pub fn edge_distance(&self, e: usize, p: Vec3, sag: f64) -> Option<f64> {
        let id = self.edge_id(e)?;
        self.ask("edge distance", None, |q| q.edge_distance(id, arr(p), sag))
    }

    /// The parameters on face `f` of `p`, on its kernel's surface parameters.
    #[must_use]
    pub fn face_uv(&self, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        let id = self.face_id(f)?;
        self.ask("face parameters", None, |q| q.face_uv(id, arr(p), accept))
    }

    /// Face `f`'s unit normal at its kernel's parameters `uv`, out of the material.
    #[must_use]
    pub fn face_normal(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        let id = self.face_id(f)?;
        self.ask("face normal", None, |q| q.face_normal(id, uv)).map(vec3)
    }

    /// Whether `p` lies on face `f`.
    #[must_use]
    pub fn face_contains(&self, f: usize, p: Vec3, accept: f64) -> bool {
        self.face_id(f).is_some_and(|id| self.ask("face containment", false, |q| q.face_contains(id, arr(p), accept)))
    }

    /// The faces `p` lies on, nearest first, each with how far `p` is from it. A face the topology
    /// does not have is left out (logged): no index names it, so a caller could not ask anything
    /// more of it; the faces listed are each certain.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        self.ask("faces at a point", Vec::new(), |q| q.faces_at(arr(p), accept))
            .into_iter()
            .filter_map(|(d, id)| self.face_index(id).map(|f| (d, f)))
            .collect()
    }

    /// The faces that face against the curves `samples` lie on, ascending. A face the topology
    /// does not have is left out (logged), as in [`HeldQuery::faces_at`].
    #[must_use]
    pub fn faces_against(&self, normal: Vec3, samples: &[(Vec3, Vec3)], accept: f64) -> Vec<usize> {
        let samples: Vec<([f64; 3], [f64; 3])> = samples.iter().map(|&(p, d)| (arr(p), arr(d))).collect();
        let mut faces: Vec<usize> = self
            .ask("faces against", Vec::new(), |q| q.faces_against(arr(normal), &samples, accept))
            .into_iter()
            .filter_map(|id| self.face_index(id))
            .collect();
        faces.sort_unstable();
        faces
    }

    /// Where the ray from `o` along `d` meets the faces ahead, nearest first.
    ///
    /// # Errors
    /// The first face it cannot meet exactly and may reach. A meeting with a face its topology
    /// does not have is refused the same way, as a face past the body's faces: an `Ok` lists
    /// every meeting ahead, so one cannot be left out.
    pub fn ray(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        match self.ask("ray", Err(u64::MAX), |q| q.ray(arr(o), arr(d), accept, reach)) {
            Ok(hits) => match self.hits(hits) {
                (hits, None) => Ok(hits),
                (_, Some(_)) => Err(self.faces),
            },
            Err(id) => Err(self.face_index(id).unwrap_or(self.faces)),
        }
    }

    /// As [`HeldQuery::ray`], answering what it can: the meetings up to the first with a face its
    /// topology does not have, which is then the face it could not test (past the body's faces).
    #[must_use]
    pub fn ray_known(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let (hits, untested) = self.ask("ray", (Vec::new(), Some(u64::MAX)), |q| q.ray_known(arr(o), arr(d), accept, reach));
        self.known(hits, untested)
    }

    /// The meetings `hits` of the kernel's faces, up to the first with a face its topology does not
    /// have, and the face not tested: that one, else `untested`.
    fn known(&self, hits: Vec<(f64, u64, [f64; 3])>, untested: Option<u64>) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let (hits, unknown) = self.hits(hits);
        (hits, unknown.or_else(|| untested.map(|id| self.face_index(id).unwrap_or(self.faces))))
    }

    /// As [`HeldQuery::ray_known`], for a short ray through a wall
    /// ([`HeldQueries::ray_known_in_segment`]).
    #[must_use]
    pub fn ray_known_in_segment(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let (hits, untested) = self.ask("ray", (Vec::new(), Some(u64::MAX)), |q| q.ray_known_in_segment(arr(o), arr(d), accept, reach));
        self.known(hits, untested)
    }

    /// Whether cylinder face `f`'s parameters put the angle round its axis in `v`.
    #[must_use]
    pub fn cylinder_angle_in_v(&self, f: usize) -> Option<bool> {
        let id = self.face_id(f)?;
        self.ask("cylinder parameters", None, |q| q.cylinder_angle_in_v(id))
    }

    /// The axial extent of cylinder face `f`'s boundary edges along its axis, to within
    /// `tolerance` mm, with whether every edge met it.
    #[must_use]
    pub fn cylinder_axial_extent(&self, f: usize, tolerance: f64) -> Option<AxialExtent> {
        let id = self.face_id(f)?;
        self.ask("cylinder axial extent", None, |q| q.cylinder_axial_extent(id, tolerance))
    }

    /// Exact point on face `f`'s parameter surface at `uv`.
    #[must_use]
    pub fn face_point(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        let id = self.face_id(f)?;
        self.ask("face point", None, |q| q.face_point(id, uv)).map(vec3)
    }

    /// Nearest point on the body's analytic faces strictly inside the ball about `center` of
    /// radius `radius`, and the untested non-analytic faces whose enclosing boxes may enter it.
    #[must_use]
    pub fn closest_in_ball_known(&self, center: Vec3, radius: f64, accept: f64) -> (Option<(f64, usize, Vec3)>, Vec<usize>) {
        let (closest, untested) = self.ask("closest in ball", (None, vec![u64::MAX]), |q| q.closest_in_ball_known(arr(center), radius, accept));
        let mut untested: Vec<usize> = untested.into_iter().map(|id| self.face_index(id).unwrap_or(self.faces)).collect();
        let closest = match closest {
            Some((d, id, p)) => match self.face_index(id) {
                Some(f) => Some((d, f, vec3(p))),
                None => {
                    untested.push(self.faces);
                    None
                }
            },
            None => None,
        };
        (closest, untested)
    }

    /// Whether manifold edge `e` meets its two adjacent faces outward (`Some(true)`, convex) or
    /// inward (`Some(false)`, concave) by more than `min_angle_rad` radians. `None` when the edge
    /// cannot be classified or the kernel gives no answer.
    #[must_use]
    pub fn sharp_edge_side(&self, e: usize, min_angle_rad: f64, accept: f64) -> Option<bool> {
        let id = self.edge_id(e)?;
        self.ask("sharp edge side", None, |q| q.sharp_edge_side(id, min_angle_rad, accept))
    }

    /// Parameter spans `[t_lo, t_hi]` along manifold edges whose adjacent faces meet convexly by
    /// more than `min_angle_rad` radians.
    #[must_use]
    pub fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(usize, [f64; 2])> {
        self.ask("sharp convex edges", Vec::new(), |q| q.sharp_convex_edges(min_angle_rad, accept))
            .into_iter()
            .filter_map(|(id, span)| Some((self.edge_index(id)?, span)))
            .collect()
    }

    /// Whether `p` lies within `margin` mm of any edge span `(edge, [t_lo, t_hi])` in `edges`.
    #[must_use]
    pub fn point_near_edges(&self, edges: &[(usize, [f64; 2])], p: Vec3, margin: f64) -> bool {
        let mapped: Vec<(u64, [f64; 2])> = edges.iter().filter_map(|&(e, span)| Some((self.edge_id(e)?, span))).collect();
        if mapped.is_empty() {
            return false;
        }
        self.ask("point near edges", false, |q| q.point_near_edges(&mapped, arr(p), margin))
    }

    /// The meetings in the body's faces, nearest first, up to the first with a face its topology
    /// does not have; that one as past the body's faces.
    fn hits(&self, hits: Vec<(f64, u64, [f64; 3])>) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let mut out = Vec::with_capacity(hits.len());
        for (t, id, p) in hits {
            match self.face_index(id) {
                Some(f) => out.push((t, f, vec3(p))),
                None => return (out, Some(self.faces)),
            }
        }
        (out, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kernel whose rays meet a face its topology does not have (id 9999) after a real one.
    struct Unknown;

    impl HeldQueries for Unknown {
        fn edge_at(&self, _: u64, _: f64) -> Option<([f64; 3], [f64; 3])> {
            None
        }
        fn edge_interval(&self, _: u64) -> Option<[f64; 2]> {
            None
        }
        fn edge_faces(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn edge_is_line(&self, _: u64) -> bool {
            false
        }
        fn edge_points(&self, _: u64, _: f64) -> Option<Vec<(f64, [f64; 3])>> {
            None
        }
        fn outline_stretches(&self, _: [f64; 3], _: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
            Ok(Vec::new())
        }
        fn edge_distance(&self, _: u64, _: [f64; 3], _: f64) -> Option<f64> {
            None
        }
        fn face_uv(&self, _: u64, _: [f64; 3], _: f64) -> Option<[f64; 2]> {
            None
        }
        fn face_normal(&self, _: u64, _: [f64; 2]) -> Option<[f64; 3]> {
            None
        }
        fn face_contains(&self, _: u64, _: [f64; 3], _: f64) -> bool {
            false
        }
        fn faces_at(&self, _: [f64; 3], _: f64) -> Vec<(f64, u64)> {
            Vec::new()
        }
        fn faces_against(&self, _: [f64; 3], _: &[([f64; 3], [f64; 3])], _: f64) -> Vec<u64> {
            Vec::new()
        }
        fn ray(&self, _: [f64; 3], _: [f64; 3], _: f64, _: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64> {
            Ok(vec![(1.0, 0, [0.0; 3]), (2.0, 9999, [0.0; 3]), (3.0, 1, [0.0; 3])])
        }
        fn ray_known(&self, _: [f64; 3], _: [f64; 3], _: f64, _: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
            (vec![(1.0, 0, [0.0; 3]), (2.0, 9999, [0.0; 3]), (3.0, 1, [0.0; 3])], None)
        }
        fn cylinder_angle_in_v(&self, _: u64) -> Option<bool> {
            None
        }
        fn cylinder_axial_extent(&self, _: u64, _: f64) -> Option<AxialExtent> {
            None
        }
        fn face_point(&self, _: u64, _: [f64; 2]) -> Option<[f64; 3]> {
            None
        }
        fn closest_in_ball_known(&self, _: [f64; 3], _: f64, _: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>) {
            (None, Vec::new())
        }
        fn sharp_edge_side(&self, _: u64, _: f64, _: f64) -> Option<bool> {
            None
        }
        fn sharp_convex_edges(&self, _: f64, _: f64) -> Vec<(u64, [f64; 2])> {
            Vec::new()
        }
        fn point_near_edges(&self, _: &[(u64, [f64; 2])], _: [f64; 3], _: f64) -> bool {
            false
        }
    }

    /// A meeting with a face the body's topology does not have is never left out of a ray: the
    /// ray is refused (a face past the body's faces), and `ray_known` keeps the meetings before
    /// it and reports it as the face it could not test.
    #[test]
    fn a_ray_meeting_an_unknown_face_is_refused_not_shortened() {
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let (_, numbering) = crate::topology::canonical(&crate::topology::of_record(solid.record())).unwrap();
        let faces = solid.face_count();
        let q = HeldQuery::new(Box::new(Unknown), &numbering, "unknown", faces);
        let (o, d) = (Vec3::new(0.5, 0.5, 5.0), Vec3::new(0.0, 0.0, -1.0));
        assert_eq!(q.ray(o, d, 1e-6, f64::INFINITY), Err(faces));
        let (hits, untested) = q.ray_known(o, d, 1e-6, f64::INFINITY);
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), vec![1.0], "only the meeting before it");
        assert_eq!(untested, Some(faces));
        assert_eq!(q.ray_known_in_segment(o, d, 1e-6, f64::INFINITY), (hits, untested), "by default the same answer");
    }

    /// A kernel that gives queries but no topology is not asked: its ids are not the record's
    /// indices by any promise, so the record answers (the router's `Query` takes the record form).
    #[test]
    fn a_kernel_with_queries_but_no_topology_is_not_asked() {
        #[derive(Debug)]
        struct NoTopology(solidcore_record::brep::Brep);
        impl solidcraft_kernel_api::HeldBody for NoTopology {
            fn backend(&self) -> solidcraft_kernel_api::BackendId {
                solidcraft_kernel_api::BackendId("no-topology")
            }
            fn export(&self) -> Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
                Ok(solidcraft_kernel_api::Exported { record: self.0.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn queries(&self) -> Option<Result<Box<dyn HeldQueries + '_>, solidcraft_kernel_api::BackendError>> {
                Some(Ok(Box::new(Unknown)))
            }
        }
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let held = crate::Body::held(std::sync::Arc::new(NoTopology(solid.record().clone())));
        assert!(held.held_query().is_none(), "no topology: the record answers");
    }
}
