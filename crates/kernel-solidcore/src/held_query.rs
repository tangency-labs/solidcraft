//! A body another kernel holds made ready for exact queries by that kernel
//! ([`solidcraft_kernel_api::HeldBody::queries`]) and asked in the body's own indices: what the
//! router's `Query` answers such a body with, so its record is not made for them.
//!
//! Each face and edge index is numbered into the kernel's id through the body's topology
//! ([`crate::topology::canonical`]), and each id the kernel answers with back into an index; a
//! kernel that gives no topology numbers its ids as the record's indices. A kernel that panics
//! answers nothing (logged), as a query with no answer.

use solidcore_record::Vec3;
use solidcraft_kernel_api::HeldQueries;
use solidcraft_kernel_api::query::{OutlineStretch, QueryRefused};

use crate::topology::Numbering;

/// A held body's exact queries, asked in its own face and edge indices ([`crate::Body::held_query`]).
pub struct HeldQuery<'a> {
    queries: Box<dyn HeldQueries + 'a>,
    numbering: Option<&'a Numbering>,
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
    pub(crate) fn new(queries: Box<dyn HeldQueries + 'a>, numbering: Option<&'a Numbering>, backend: &'static str, faces: usize) -> Self {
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
        match self.numbering {
            Some(n) => n.face_id(face),
            None => u64::try_from(face).ok(),
        }
    }

    fn edge_id(&self, edge: usize) -> Option<u64> {
        match self.numbering {
            Some(n) => n.edge_id(edge),
            None => u64::try_from(edge).ok(),
        }
    }

    /// Face `id`'s index; `None` for an id the body's topology does not have (logged).
    fn face_index(&self, id: u64) -> Option<usize> {
        let index = match self.numbering {
            Some(n) => n.faces.get(&id).map(|&i| i as usize),
            None => usize::try_from(id).ok(),
        };
        if index.is_none() {
            log::warn!("the body {} holds answers with face {id}, which its topology does not have", self.backend);
        }
        index
    }

    /// Edge `id`'s index; `None` for an id the body's topology does not have (logged).
    fn edge_index(&self, id: u64) -> Option<usize> {
        let index = match self.numbering {
            Some(n) => n.edges.get(&id).map(|&i| i as usize),
            None => usize::try_from(id).ok(),
        };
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

    /// The faces edge `e` bounds, once for each time a loop uses it.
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

    /// The faces `p` lies on, nearest first, each with how far `p` is from it.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        self.ask("faces at a point", Vec::new(), |q| q.faces_at(arr(p), accept))
            .into_iter()
            .filter_map(|(d, id)| self.face_index(id).map(|f| (d, f)))
            .collect()
    }

    /// The faces that face against the curves `samples` lie on, ascending.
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
    /// The first face it cannot meet exactly and may reach; a face its topology does not have
    /// reads as one past the body's faces.
    pub fn ray(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        match self.ask("ray", Err(u64::MAX), |q| q.ray(arr(o), arr(d), accept, reach)) {
            Ok(hits) => Ok(self.hits(hits)),
            Err(id) => Err(self.face_index(id).unwrap_or(self.faces)),
        }
    }

    /// As [`HeldQuery::ray`], answering what it can.
    #[must_use]
    pub fn ray_known(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        let (hits, untested) = self.ask("ray", (Vec::new(), Some(u64::MAX)), |q| q.ray_known(arr(o), arr(d), accept, reach));
        (self.hits(hits), untested.map(|id| self.face_index(id).unwrap_or(self.faces)))
    }

    fn hits(&self, hits: Vec<(f64, u64, [f64; 3])>) -> Vec<(f64, usize, Vec3)> {
        hits.into_iter().filter_map(|(t, id, p)| self.face_index(id).map(|f| (t, f, vec3(p)))).collect()
    }
}
