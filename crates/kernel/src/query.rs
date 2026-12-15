//! The router's exact record queries ([`solidcraft_kernel_api::Queries`]): a body's record made
//! ready ([`Query`]) answers where its edges run, where a point lies on its faces and which way
//! they face, how far a point is from an edge, which faces a ray meets, and its outline.

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::record::brep::Brep;
use solidcraft_kernel_api::{OpKind, Queries};

pub use solidcraft_kernel_api::query::{OutlineStretch, QueryRefused, SurfacePoint};

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::{QueryForm, Solidcore};

/// A record ready for exact queries, in the form of the kernel answering them. This build holds
/// solidcore only, so the form is solidcore's, named by the adapter's spelling of it
/// ([`QueryForm`], the same type as `<Solidcore as Queries>::Query<'a>`): a projection through the
/// trait would make `Query` invariant in `'a`, where a borrowed record's query is covariant.
pub struct Query<'a> {
    record: &'a Brep,
    form: QueryForm<'a>,
}

impl std::fmt::Debug for Query<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Query").field("record", &"..").finish_non_exhaustive()
    }
}

/// The kernel that answers queries.
fn kernel() -> Solidcore {
    match which(OpKind::Query) {
        Which::Solidcore => Solidcore,
    }
}

impl<'a> Query<'a> {
    /// `record` made ready. A curve or surface the kernel cannot read is one the queries cannot
    /// evaluate, as a malformed one.
    #[must_use]
    pub fn new(record: &'a Brep) -> Query<'a> {
        Query { record, form: kernel().query(record) }
    }

    /// `body` made ready: the record of the form the kernel answering queries holds it in
    /// (solidcore's own form, also behind a body the loopback holds). A body another kernel holds
    /// has its record made, and that read counted where this is asked from
    /// ([`crate::record_reads`]), until that kernel answers these queries itself.
    #[must_use]
    #[track_caller]
    pub fn of(body: &'a crate::Body) -> Query<'a> {
        let form = kernel().query_of(body);
        Query { record: kernel().query_record(&form), form }
    }

    /// The record it reads.
    #[must_use]
    pub fn record(&self) -> &'a Brep {
        self.record
    }

    /// Edge `e`'s point and derivative at `t` on its parameter. `None` for a traced intersection
    /// curve (its tangent is not held).
    #[must_use]
    pub fn edge_at(&self, e: usize, t: f64) -> Option<(Vec3, Vec3)> {
        kernel().query_edge_at(&self.form, e, t)
    }

    /// Edge `e`'s interval on its parameter, from its start vertex to its end vertex.
    #[must_use]
    pub fn edge_interval(&self, e: usize) -> Option<[f64; 2]> {
        kernel().query_edge_interval(&self.form, e)
    }

    /// The faces edge `e` bounds, once for each time a loop uses it.
    #[must_use]
    pub fn edge_faces(&self, e: usize) -> Vec<usize> {
        kernel().query_edge_faces(&self.form, e)
    }

    /// Whether edge `e` is a straight line, as the record names its curve (`false` for an edge
    /// the record does not have).
    #[must_use]
    pub fn edge_is_line(&self, e: usize) -> bool {
        self.record.edges.get(e).is_some_and(|x| matches!(x.curve, solidcraft_kernel_api::record::brep::Curve::Line { .. }))
    }

    /// Points of edge `e` from its start to its end, each with its parameter, as many as keep the
    /// curve within `sag` mm of the chords between them (a sample, not a bound).
    #[must_use]
    pub fn edge_points(&self, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>> {
        kernel().query_edge_points(&self.form, e, sag)
    }

    /// The stretches of the body's edges on its outline seen along `view` (a unit vector toward the
    /// viewer), for a body of size `size` (mm), edge by edge.
    ///
    /// # Errors
    /// The kernel's refusal.
    pub fn outline_stretches(&self, view: Vec3, size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
        kernel().query_outline_stretches(&self.form, view, size)
    }

    /// How far `p` is from edge `e`.
    #[must_use]
    pub fn edge_distance(&self, e: usize, p: Vec3, sag: f64) -> Option<f64> {
        kernel().query_edge_distance(&self.form, e, p, sag)
    }

    /// The parameters on face `f` of `p`, a point within `accept` mm of its surface.
    #[must_use]
    pub fn face_uv(&self, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        kernel().query_face_uv(&self.form, f, p, accept)
    }

    /// Face `f`'s unit normal at its parameters `uv`, out of the material.
    #[must_use]
    pub fn face_normal(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        kernel().query_face_normal(&self.form, f, uv)
    }

    /// Whether `p` lies on face `f`: within `accept` mm of its surface, and inside its loops or
    /// within `accept` mm of one of them.
    #[must_use]
    pub fn face_contains(&self, f: usize, p: Vec3, accept: f64) -> bool {
        kernel().query_face_contains(&self.form, f, p, accept)
    }

    /// The faces `p` lies on, nearest first, each with how far `p` is from it.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        kernel().query_faces_at(&self.form, p, accept)
    }

    /// The faces that face against the curves `samples` lie on, ascending: each sample a point on a
    /// curve and its direction there, a face through it meant to face along that direction crossed
    /// with `normal`.
    #[must_use]
    pub fn faces_against(&self, normal: Vec3, samples: &[(Vec3, Vec3)], accept: f64) -> Vec<usize> {
        kernel().query_faces_against(&self.form, normal, samples, accept)
    }

    /// Where the ray from `o` along `d` meets the faces ahead of `o`, no further than `reach`
    /// (`f64::INFINITY` for the whole ray): each meeting's distance, face and point, nearest first;
    /// the first face it cannot meet exactly (a torus, a spline, a revolution or a blend) and may
    /// reach as the error.
    ///
    /// # Errors
    /// The kernel's refusal.
    pub fn ray(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        kernel().query_ray(&self.form, o, d, accept, reach)
    }

    /// As [`Query::ray`], but answering what it can: the meetings with every face the ray meets
    /// exactly, nearest first, and the first face it could not test (and may reach), if any. A
    /// meeting given is certain; the untested face could come before it.
    #[must_use]
    pub fn ray_known(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        kernel().query_ray_known(&self.form, o, d, accept, reach)
    }
}

/// A body face's exact surface, in the kernel's own form: the point of it nearest a given point.
#[derive(Debug)]
pub struct FaceSurface {
    form: <Solidcore as Queries>::FaceSurface,
}

impl FaceSurface {
    /// Face `face` of `record`'s exact surface.
    ///
    /// # Errors
    /// The kernel's refusal, in its words: a face past the record's, a record it cannot convert, a
    /// face whose (u, v) are not the kernel's, a blend whose definition is not certified.
    pub fn of(record: &Brep, face: usize) -> Result<FaceSurface, QueryRefused> {
        Ok(FaceSurface { form: kernel().face_surface(record, face)? })
    }

    /// The face's parameter box, `[[u0, u1], [v0, v1]]`, in its own (u, v).
    #[must_use]
    pub fn domain(&self) -> [[f64; 2]; 2] {
        kernel().face_surface_domain(&self.form)
    }

    /// The point of the face's surface nearest `p`, from the guess `guess` (the face's (u, v)),
    /// within the face's parameter box.
    ///
    /// # Errors
    /// The kernel's refusal: no convergence within its steps, a degenerate point.
    pub fn closest_point(&self, p: [f64; 3], guess: [f64; 2]) -> Result<SurfacePoint, QueryRefused> {
        kernel().face_surface_closest(&self.form, p, guess)
    }
}

/// The points of face `face` of `body`'s exact surface nearest each of `points`, in order: on the
/// surface as it runs over the face's parameter box, not held to its trims, each searched from
/// the middle of that box ([`FaceSurface::closest_point`]); `None` for a point with no nearest.
/// A body another kernel holds is answered by that kernel; its record is read (counted where
/// this is asked from, [`crate::record_reads`]) only when that kernel gives no answer.
///
/// # Errors
/// The kernel's refusal, in its words: a face past the body's, a record it cannot convert, a
/// face whose (u, v) are not the kernel's.
#[track_caller]
pub fn face_surface_points(body: &crate::Body, face: usize, points: &[[f64; 3]]) -> Result<Vec<Option<[f64; 3]>>, QueryRefused> {
    match which(OpKind::Query) {
        Which::Solidcore => body.face_surface_points(face, points).map_err(|e| QueryRefused(e.to_string())),
    }
}

/// Whether face `face` of `record` has a NURBS form that turns its normal against the face's own
/// (a shell's side is then read `forward != turns`). `Some(false)` without a form; `None` where
/// the form does not evaluate or the record has no such face.
#[must_use]
pub fn face_form_turns(record: &Brep, face: usize) -> Option<bool> {
    kernel().face_form_turns(record.faces.get(face)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The routed query is the answering kernel's, through the kernel interface.
    #[test]
    fn a_routed_query_is_solidcores() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let routed = Query::of(&b);
        let direct = Solidcore.query(b.record());
        assert!(std::ptr::eq(routed.record(), b.record()));
        let p = Vec3::new(1.0, 1.0, 4.0);
        assert_eq!(routed.faces_at(p, 1e-6), Solidcore.query_faces_at(&direct, p, 1e-6));
        for e in 0..b.record().edges.len() {
            assert_eq!(routed.edge_interval(e), Solidcore.query_edge_interval(&direct, e));
            assert_eq!(routed.edge_faces(e), Solidcore.query_edge_faces(&direct, e));
        }
        let o = Vec3::new(1.0, 1.0, 10.0);
        let d = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(routed.ray(o, d, 1e-6, f64::INFINITY), Solidcore.query_ray(&direct, o, d, 1e-6, f64::INFINITY));
        let view = Vec3::new(0.0, 0.0, 2.0);
        assert_eq!(routed.outline_stretches(view, 10.0), Solidcore.query_outline_stretches(&direct, view, 10.0));
    }

    /// A query borrows its record covariantly: queries of two records of different lifetimes sit
    /// in one list.
    #[test]
    fn queries_of_records_of_different_lifetimes_share_a_list() {
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let qa = Query::of(&a);
        let b = crate::box_solid(Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 1.0, 1.0)).unwrap();
        let qb = Query::of(&b);
        let both = [qa, qb];
        assert_eq!(both.iter().map(|q| q.record().faces.len()).collect::<Vec<_>>(), vec![6, 6]);
    }

    #[test]
    fn a_routed_face_surface_is_solidcores() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 4.0)).unwrap();
        for f in 0..b.record().faces.len() {
            let (Ok(routed), Ok(direct)) = (FaceSurface::of(b.record(), f), Solidcore.face_surface(b.record(), f)) else {
                assert_eq!(FaceSurface::of(b.record(), f).is_ok(), Solidcore.face_surface(b.record(), f).is_ok());
                continue;
            };
            assert_eq!(routed.domain(), Solidcore.face_surface_domain(&direct));
            let [[u0, u1], [v0, v1]] = routed.domain();
            let guess = [(u0 + u1) / 2.0, (v0 + v1) / 2.0];
            assert_eq!(routed.closest_point([1.0, 1.0, 1.0], guess), Solidcore.face_surface_closest(&direct, [1.0, 1.0, 1.0], guess));
        }
        assert_eq!(FaceSurface::of(b.record(), 99).unwrap_err(), Solidcore.face_surface(b.record(), 99).unwrap_err());
    }

    /// The points of a face's surface nearest given points, on a body a kernel outside the tree
    /// holds, are that kernel's: each face's answers, for points whose feet lie on the faces, are
    /// those of a face of solidcore's box of the same corners, and the probe is never asked for a
    /// record.
    #[test]
    fn face_surface_points_of_a_probe_box_are_its_kernels() {
        use solidcraft_kernel_probe::ProbeBox;
        let (lo, hi) = ([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]);
        let held = crate::Body::held(std::sync::Arc::new(ProbeBox::new(lo, hi).unwrap()));
        let solid = crate::box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
        // Within the box on every axis, so each point's foot on a face's plane lies on the face: how far
        // a plane's parameter box reaches past its face is each kernel's own.
        let points = [[5.0, 10.0, 15.0], [2.0, 3.0, 4.0], [9.0, 19.0, 29.0], [1.0, 18.0, 0.5]];
        let per_face = |b: &crate::Body| {
            let mut all: Vec<Vec<[i64; 3]>> = (0..6)
                .map(|f| face_surface_points(b, f, &points).unwrap().into_iter().map(|p| p.unwrap().map(|x| (x * 1e6).round() as i64)).collect())
                .collect();
            all.sort_unstable();
            all
        };
        assert_eq!(per_face(&held), per_face(&solid));
        assert!(face_surface_points(&held, 6, &points).is_err(), "a face past the body's is refused");
        let probe = held.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).unwrap();
        assert_eq!(probe.exports(), 0, "the router asked the probe for a record");
    }
}
