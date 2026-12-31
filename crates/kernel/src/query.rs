//! The router's exact record queries ([`solidcraft_kernel_api::Queries`]): a body's record made
//! ready ([`Query`]) answers where its edges run, where a point lies on its faces and which way
//! they face, how far a point is from an edge, which faces a ray meets, and its outline.

use std::borrow::Cow;

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::record::brep::{Brep, Curve};
use solidcraft_kernel_api::{OpKind, Queries};

pub use solidcraft_kernel_api::query::{AxialExtent, OutlineStretch, QueryRefused, SurfacePoint};

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::{QueryForm, Solidcore};

/// A record ready for exact queries, in the form of the kernel answering them. This build holds
/// solidcore only, so the form is solidcore's, named by the adapter's spelling of it
/// ([`QueryForm`], the same type as `<Solidcore as Queries>::Query<'a>`): a projection through the
/// trait would make `Query` invariant in `'a`, where a borrowed record's query is covariant.
///
/// A body another kernel holds that gives its own queries
/// ([`solidcraft_kernel_api::HeldBody::queries`]) is asked through them, in its own indices, with
/// no record made; only [`Query::record`] makes its record (counted where it is asked from).
pub struct Query<'a> {
    form: Form<'a>,
}

/// What answers a [`Query`]: a record ready in the kernel's form, or the kernel holding the body.
enum Form<'a> {
    Record { record: &'a Brep, form: QueryForm<'a> },
    Held { body: &'a crate::Body, held: solidcraft_kernel_solidcore::held_query::HeldQuery<'a> },
}

impl std::fmt::Debug for Query<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.form {
            Form::Record { .. } => f.debug_struct("Query").field("record", &"..").finish_non_exhaustive(),
            Form::Held { held, .. } => f.debug_struct("Query").field("held", held).finish_non_exhaustive(),
        }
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
        Query { form: Form::Record { record, form: kernel().query(record) } }
    }

    /// `body` made ready: by the kernel holding it, when another kernel holds it and gives its
    /// queries ([`crate::Body::held_query`]); else the record of the form the kernel answering
    /// queries holds it in (solidcore's own form). A body another kernel holds that gives no
    /// queries has its record made, and that read counted where this is asked from
    /// ([`crate::record_reads`]).
    #[must_use]
    #[track_caller]
    pub fn of(body: &'a crate::Body) -> Query<'a> {
        if let Some(held) = body.held_query() {
            return Query { form: Form::Held { body, held } };
        }
        let form = kernel().query_of(body);
        Query { form: Form::Record { record: kernel().query_record(&form), form } }
    }

    /// The record it reads: for a body another kernel holds and answers for, its record, made
    /// and counted where this is asked from.
    #[must_use]
    #[track_caller]
    pub fn record(&self) -> &'a Brep {
        match &self.form {
            Form::Record { record, .. } => record,
            Form::Held { body, .. } => (*body).record(),
        }
    }

    /// The body's tolerance (mm): the record's, or what the kernel holding it gives.
    #[must_use]
    pub fn tolerance(&self) -> f64 {
        match &self.form {
            Form::Record { record, .. } => record.tolerance,
            Form::Held { body, .. } => body.tolerance(),
        }
    }

    /// How many faces the body has.
    #[must_use]
    pub fn face_count(&self) -> usize {
        match &self.form {
            Form::Record { record, .. } => record.faces.len(),
            Form::Held { body, .. } => body.face_count(),
        }
    }

    /// Face `f`'s loops in stored order, a loop of one vertex included, from the body's topology
    /// (no record made of a body another kernel holds). `None` past the faces.
    #[must_use]
    pub fn face_loops(&self, f: usize) -> Option<Vec<solidcraft_kernel_api::topology::TopoLoop>> {
        match &self.form {
            Form::Record { record, .. } => solidcraft_kernel_api::topology::BodyTopology::Record(record).face_loops(f),
            Form::Held { body, .. } => body.topology().face_loops(f),
        }
    }

    /// Edge `e`'s point and derivative at `t` on its parameter. `None` for a traced intersection
    /// curve (its tangent is not held).
    #[must_use]
    pub fn edge_at(&self, e: usize, t: f64) -> Option<(Vec3, Vec3)> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_edge_at(form, e, t),
            Form::Held { held, .. } => held.edge_at(e, t),
        }
    }

    /// Edge `e`'s interval on its parameter, from its start vertex to its end vertex.
    #[must_use]
    pub fn edge_interval(&self, e: usize) -> Option<[f64; 2]> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_edge_interval(form, e),
            Form::Held { held, .. } => held.edge_interval(e),
        }
    }

    /// The curve edge `e`'s parameter is on: the one its intervals and [`Query::outline_stretches`]
    /// are on. A kernel may give a curve on a parameter of its own, so where the record answers these
    /// queries, the curve is the record's, whatever the kernel holding the body gives. Where that
    /// kernel answers them, the curve is its own, never the record's in its place
    /// ([`crate::Body::edge_exact`] takes that one): `None` when it gives no exact curve, or one over
    /// another interval than it answers here.
    #[must_use]
    pub fn edge_parameters(&self, e: usize) -> Option<Cow<'a, Curve>> {
        match &self.form {
            Form::Record { record, .. } => record.edges.get(e).map(|x| Cow::Borrowed(x.parameters())),
            Form::Held { body, held } => {
                let exact = body.edge_curve(e)?.exact().filter(|x| held.edge_interval(e) == Some(x.interval))?;
                Some(Cow::Owned(exact.form.unwrap_or(exact.curve)))
            }
        }
    }

    /// The faces edge `e` bounds, once for each time a loop uses it.
    #[must_use]
    pub fn edge_faces(&self, e: usize) -> Vec<usize> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_edge_faces(form, e),
            Form::Held { held, .. } => held.edge_faces(e),
        }
    }

    /// Whether edge `e` is a straight line, as the record names its curve (`false` for an edge
    /// the record does not have).
    #[must_use]
    pub fn edge_is_line(&self, e: usize) -> bool {
        match &self.form {
            Form::Record { record, .. } => {
                record.edges.get(e).is_some_and(|x| matches!(x.curve, solidcraft_kernel_api::record::brep::Curve::Line { .. }))
            }
            Form::Held { held, .. } => held.edge_is_line(e),
        }
    }

    /// Points of edge `e` from its start to its end, each with its parameter, as many as keep the
    /// curve within `sag` mm of the chords between them (a sample, not a bound).
    #[must_use]
    pub fn edge_points(&self, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_edge_points(form, e, sag),
            Form::Held { held, .. } => held.edge_points(e, sag),
        }
    }

    /// The stretches of the body's edges on its outline seen along `view` (a unit vector toward the
    /// viewer), for a body of size `size` (mm), edge by edge.
    ///
    /// # Errors
    /// The kernel's refusal.
    pub fn outline_stretches(&self, view: Vec3, size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_outline_stretches(form, view, size),
            Form::Held { held, .. } => held.outline_stretches(view, size),
        }
    }

    /// How far `p` is from edge `e`.
    #[must_use]
    pub fn edge_distance(&self, e: usize, p: Vec3, sag: f64) -> Option<f64> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_edge_distance(form, e, p, sag),
            Form::Held { held, .. } => held.edge_distance(e, p, sag),
        }
    }

    /// As [`Query::edge_distance`], from `points`, the edge's own [`Query::edge_points`] at `sag`
    /// taken once by a caller measuring many points from one edge: the same answer, bit for bit.
    /// A body another kernel holds is asked of that kernel ([`Query::edge_distance`]), its points
    /// unused.
    #[must_use]
    pub fn edge_distance_from(&self, e: usize, points: &[(f64, Vec3)], p: Vec3, sag: f64) -> Option<f64> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_edge_distance_from(form, e, points, p),
            Form::Held { held, .. } => held.edge_distance(e, p, sag),
        }
    }

    /// The parameters on face `f` of `p`, a point within `accept` mm of its surface.
    #[must_use]
    pub fn face_uv(&self, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_face_uv(form, f, p, accept),
            Form::Held { held, .. } => held.face_uv(f, p, accept),
        }
    }

    /// Face `f`'s unit normal at its parameters `uv`, out of the material.
    #[must_use]
    pub fn face_normal(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_face_normal(form, f, uv),
            Form::Held { held, .. } => held.face_normal(f, uv),
        }
    }

    /// Exact point on face `f`'s parameter surface at `uv`.
    #[must_use]
    pub fn face_point(&self, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_face_point(form, f, uv),
            Form::Held { held, .. } => held.face_point(f, uv),
        }
    }

    /// Whether `p` lies on face `f`: within `accept` mm of its surface, and inside its loops or
    /// within `accept` mm of one of them.
    #[must_use]
    pub fn face_contains(&self, f: usize, p: Vec3, accept: f64) -> bool {
        match &self.form {
            Form::Record { form, .. } => kernel().query_face_contains(form, f, p, accept),
            Form::Held { held, .. } => held.face_contains(f, p, accept),
        }
    }

    /// The faces `p` lies on, nearest first, each with how far `p` is from it.
    #[must_use]
    pub fn faces_at(&self, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_faces_at(form, p, accept),
            Form::Held { held, .. } => held.faces_at(p, accept),
        }
    }

    /// The faces that face against the curves `samples` lie on, ascending: each sample a point on a
    /// curve and its direction there, a face through it meant to face along that direction crossed
    /// with `normal`.
    #[must_use]
    pub fn faces_against(&self, normal: Vec3, samples: &[(Vec3, Vec3)], accept: f64) -> Vec<usize> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_faces_against(form, normal, samples, accept),
            Form::Held { held, .. } => held.faces_against(normal, samples, accept),
        }
    }

    /// Where the ray from `o` along `d` meets the faces ahead of `o`, no further than `reach`
    /// (`f64::INFINITY` for the whole ray): each meeting's distance, face and point, nearest first;
    /// the first face it cannot meet exactly (a torus, a spline, a revolution or a blend) and may
    /// reach as the error.
    ///
    /// # Errors
    /// The kernel's refusal.
    pub fn ray(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_ray(form, o, d, accept, reach),
            Form::Held { held, .. } => held.ray(o, d, accept, reach),
        }
    }

    /// As [`Query::ray`], but answering what it can: the meetings with every face the ray meets
    /// exactly, nearest first, and the first face it could not test (and may reach), if any. A
    /// meeting given is certain; the untested face could come before it.
    #[must_use]
    pub fn ray_known(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        match &self.form {
            Form::Record { form, .. } => kernel().query_ray_known(form, o, d, accept, reach),
            Form::Held { held, .. } => held.ray_known(o, d, accept, reach),
        }
    }

    /// Partial wall-segment answer with certified enclosures where available.
    #[must_use]
    pub fn ray_known_in_segment(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        match &self.form {
            Form::Record { form, .. } => kernel().query_ray_known_in_segment(form, o, d, accept, reach),
            Form::Held { held, .. } => held.ray_known_in_segment(o, d, accept, reach),
        }
    }

    /// Whether cylinder face `f`'s parameterisation puts the angle round its axis in `v` and its
    /// axial coordinate in `u`. `None` when `f` is out of range, not a cylinder, or cannot be
    /// read.
    #[must_use]
    pub fn cylinder_angle_in_v(&self, f: usize) -> Option<bool> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_cylinder_angle_in_v(form, f),
            Form::Held { held, .. } => held.cylinder_angle_in_v(f),
        }
    }

    /// The axial extent of cylinder face `f`'s boundary edges along its axis from its frame's
    /// origin, computed to within `tolerance` mm, together with whether every edge met
    /// `tolerance`. `None` when `f` is out of range, not a cylinder, `tolerance` is not finite
    /// and positive, an edge cannot be evaluated, or the boundary has no axial height.
    #[must_use]
    pub fn cylinder_axial_extent(&self, f: usize, tolerance: f64) -> Option<AxialExtent> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_cylinder_axial_extent(form, f, tolerance),
            Form::Held { held, .. } => held.cylinder_axial_extent(f, tolerance),
        }
    }

    /// Nearest point on the body's analytic faces strictly inside the ball about `center` of
    /// radius `radius`, and the untested non-analytic faces whose enclosing boxes may enter it.
    #[must_use]
    pub fn closest_in_ball_known(&self, center: Vec3, radius: f64, accept: f64) -> (Option<(f64, usize, Vec3)>, Vec<usize>) {
        match &self.form {
            Form::Record { form, .. } => kernel().query_closest_in_ball_known(form, center, radius, accept),
            Form::Held { held, .. } => held.closest_in_ball_known(center, radius, accept),
        }
    }

    /// Whether manifold edge `e` meets its two adjacent faces outward (`Some(true)`, convex) or
    /// inward (`Some(false)`, concave) by more than `min_angle_rad` radians; `None` when it cannot
    /// be classified.
    #[must_use]
    pub fn sharp_edge_side(&self, e: usize, min_angle_rad: f64, accept: f64) -> Option<bool> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_sharp_edge_side(form, e, min_angle_rad, accept),
            Form::Held { held, .. } => held.sharp_edge_side(e, min_angle_rad, accept),
        }
    }

    /// Parameter spans `[t_lo, t_hi]` along manifold edges whose adjacent faces meet convexly by
    /// more than `min_angle_rad` radians.
    #[must_use]
    pub fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(usize, [f64; 2])> {
        match &self.form {
            Form::Record { form, .. } => kernel().query_sharp_convex_edges(form, min_angle_rad, accept),
            Form::Held { held, .. } => held.sharp_convex_edges(min_angle_rad, accept),
        }
    }

    /// Whether `p` lies within `margin` mm of any edge span `(edge, [t_lo, t_hi])` in `edges`.
    #[must_use]
    pub fn point_near_edges(&self, edges: &[(usize, [f64; 2])], p: Vec3, margin: f64) -> bool {
        match &self.form {
            Form::Record { form, .. } => kernel().query_point_near_edges(form, edges, p, margin),
            Form::Held { held, .. } => held.point_near_edges(edges, p, margin),
        }
    }

    /// Conformingly subdivide coarse planar or straight-ruling triangles of `source` (decided from
    /// this query's exact B-rep surfaces) for analysis sampling.
    #[must_use]
    #[track_caller]
    pub fn subdivide_flat_edges(&self, source: &solidcraft_kernel_api::Mesh, max_edge: f64, max_verts: usize) -> Option<solidcraft_kernel_api::Mesh> {
        kernel().subdivide_flat_edges(source, self.record(), max_edge, max_verts)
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

    /// A body another kernel holds is queried through that kernel's own queries, in the body's
    /// indices, with no record made: the loopback's are solidcore's on its own body, so every
    /// answer is the record path's, to the bit.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_held_body_is_queried_by_its_kernel_with_no_record() {
        let drilled = drilled_block();
        let held = solidcraft_kernel_solidcore::loopback::hold(drilled.clone());
        queried_as_the_record(&held, &drilled);
    }

    /// A block drilled through: planes, a cylinder, straight and round edges.
    fn drilled_block() -> crate::Body {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        crate::boolean(&block, &rod, crate::BoolOp::Cut).unwrap().unwrap()
    }

    /// Every router query of `held` (a body another kernel holds) is asked of that kernel and
    /// answers as the record path does on `drilled`, with no record of `held` made.
    fn queried_as_the_record(held: &crate::Body, drilled: &crate::Body) {
        let (got, want) = (Query::of(held), Query::of(drilled));
        assert!(matches!(got.form, Form::Held { .. }), "asked of the kernel holding it");
        let sag = 1e-3;
        assert_eq!(got.face_count(), want.face_count());
        assert_eq!(got.tolerance().to_bits(), want.tolerance().to_bits());
        for f in 0..=drilled.face_count() {
            assert_eq!(got.face_loops(f), want.face_loops(f), "face {f}");
        }
        for e in 0..drilled.edge_count() {
            let [t0, t1] = want.edge_interval(e).unwrap();
            assert_eq!(got.edge_interval(e), Some([t0, t1]), "edge {e}");
            assert_eq!(got.edge_at(e, 0.5 * (t0 + t1)), want.edge_at(e, 0.5 * (t0 + t1)), "edge {e}");
            assert_eq!(got.edge_faces(e), want.edge_faces(e), "edge {e}");
            assert_eq!(got.edge_is_line(e), want.edge_is_line(e), "edge {e}");
            assert_eq!(got.edge_points(e, sag), want.edge_points(e, sag), "edge {e}");
            let p = Vec3::new(5.0, 5.0, 15.0);
            assert_eq!(got.edge_distance(e, p, sag), want.edge_distance(e, p, sag), "edge {e}");
            // From the edge's points on the record path; asked of the kernel holding it, whatever
            // points it is given.
            let distance = want.edge_distance(e, p, sag).map(f64::to_bits);
            let points = want.edge_points(e, sag).unwrap_or_default();
            assert_eq!(want.edge_distance_from(e, &points, p, sag).map(f64::to_bits), distance, "edge {e}");
            assert_eq!(got.edge_distance_from(e, &[], p, sag).map(f64::to_bits), distance, "edge {e}");
        }
        let points = [Vec3::new(5.0, 5.0, 30.0), Vec3::new(8.0, 5.0, 12.0), Vec3::new(0.0, 10.0, 10.0), Vec3::new(50.0, 0.0, 0.0)];
        for p in points {
            assert_eq!(got.faces_at(p, 1e-6), want.faces_at(p, 1e-6), "{p:?}");
            for f in 0..drilled.face_count() {
                assert_eq!(got.face_contains(f, p, 1e-6), want.face_contains(f, p, 1e-6), "face {f} {p:?}");
                let uv = want.face_uv(f, p, 1e-6);
                assert_eq!(got.face_uv(f, p, 1e-6), uv, "face {f} {p:?}");
                if let Some(uv) = uv {
                    assert_eq!(got.face_normal(f, uv), want.face_normal(f, uv), "face {f}");
                    assert_eq!(got.face_point(f, uv), want.face_point(f, uv), "face {f}");
                }
            }
        }
        let (o, d) = (Vec3::new(1.0, 1.0, 50.0), Vec3::new(0.0, 0.0, -1.0));
        let hits = want.ray(o, d, 1e-6, f64::INFINITY);
        assert!(hits.as_ref().is_ok_and(|h| !h.is_empty()), "the ray meets the block");
        assert_eq!(got.ray(o, d, 1e-6, f64::INFINITY), hits);
        assert_eq!(got.ray_known(o, d, 1e-6, f64::INFINITY), want.ray_known(o, d, 1e-6, f64::INFINITY));
        assert_eq!(got.ray_known_in_segment(o, d, 1e-6, 20.0), want.ray_known_in_segment(o, d, 1e-6, 20.0));
        let view = Vec3::new(0.0, 0.0, 1.0);
        let outline = want.outline_stretches(view, 40.0);
        assert!(outline.as_ref().is_ok_and(|o| !o.is_empty()), "the block has an outline");
        assert_eq!(got.outline_stretches(view, 40.0), outline);
        let samples = [(Vec3::new(10.0, 10.0, 15.0), Vec3::new(0.0, 0.0, 1.0))];
        let against = want.faces_against(Vec3::new(0.0, 1.0, 0.0), &samples, 1e-6);
        assert_eq!(got.faces_against(Vec3::new(0.0, 1.0, 0.0), &samples, 1e-6), against);
        let mut bores = 0;
        for f in 0..=drilled.face_count() {
            assert_eq!(got.cylinder_angle_in_v(f), want.cylinder_angle_in_v(f), "face {f}");
            let extent = want.cylinder_axial_extent(f, sag);
            assert_eq!(got.cylinder_axial_extent(f, sag), extent, "face {f}");
            bores += usize::from(extent.is_some());
        }
        assert!(bores > 0, "the drilled bore has an axial extent");
        let center = Vec3::new(5.0, 5.0, 28.0);
        assert_eq!(got.closest_in_ball_known(center, 5.0, 1e-6), want.closest_in_ball_known(center, 5.0, 1e-6));
        let sharp = want.sharp_convex_edges(0.1, 1e-6);
        assert!(!sharp.is_empty(), "the drilled block has sharp convex edges");
        assert_eq!(got.sharp_convex_edges(0.1, 1e-6), sharp);
        for e in 0..drilled.edge_count() {
            assert_eq!(got.sharp_edge_side(e, 0.1, 1e-6), want.sharp_edge_side(e, 0.1, 1e-6), "edge {e}");
        }
        assert!(sharp.iter().any(|&(e, _)| want.sharp_edge_side(e, 0.1, 1e-6) == Some(true)));
        for p in points {
            assert_eq!(got.point_near_edges(&sharp, p, 1.0), want.point_near_edges(&sharp, p, 1.0), "{p:?}");
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", solidcraft_kernel_solidcore::record_reads().sites);
        assert_eq!(got.record(), drilled.record(), "its record, made only when asked for");
    }

    /// A kernel whose ids are its own, not the record's indices (`1000 + 7 * index` for every
    /// face, edge and vertex), with no solidcore form of the body: its topology and its queries
    /// speak those ids, and it answers each query by mapping the id back to the record's index
    /// and asking the record path. Every router query of it answers as the record does, so a
    /// mapping the router leaves out, either way, fails.
    #[test]
    fn a_held_body_is_queried_in_its_kernels_own_ids_with_no_record() {
        use solidcraft_kernel_api::{BackendError, BackendId, Exported, HeldBody, HeldLoop, HeldQueries, HeldShell, HeldTopology};
        fn id(index: usize) -> u64 {
            1000 + 7 * index as u64
        }
        fn index(id: u64) -> Option<usize> {
            id.checked_sub(1000).filter(|d| d % 7 == 0).and_then(|d| usize::try_from(d / 7).ok())
        }
        #[derive(Debug)]
        struct Renumbered(Brep);
        struct Asked<'a>(Query<'a>);
        impl HeldBody for Renumbered {
            fn backend(&self) -> BackendId {
                BackendId("renumbered")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.0.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
                let mut t = solidcraft_kernel_api::topology::of_record(&self.0);
                let to = |i: &mut u64| *i = id(usize::try_from(*i).unwrap());
                for shell in t.regions.iter_mut().flat_map(|r| &mut r.shells) {
                    match shell {
                        HeldShell::Faces { faces, wires } => {
                            faces.iter_mut().for_each(|(f, _)| to(f));
                            wires.iter_mut().for_each(to);
                        }
                        HeldShell::Wire { edges } => edges.iter_mut().for_each(to),
                        HeldShell::Vertex { vertex } => to(vertex),
                    }
                }
                for f in &mut t.faces {
                    to(&mut f.id);
                    for l in &mut f.loops {
                        match l {
                            HeldLoop::Edges(edges) => edges.iter_mut().for_each(|(e, _)| to(e)),
                            HeldLoop::Vertex(v) => to(v),
                        }
                    }
                }
                for e in &mut t.edges {
                    to(&mut e.id);
                    e.vertices.iter_mut().for_each(to);
                }
                Some(Ok(t))
            }
            fn tolerance(&self) -> Option<f64> {
                Some(self.0.tolerance)
            }
            fn queries(&self) -> Option<Result<Box<dyn HeldQueries + '_>, BackendError>> {
                Some(Ok(Box::new(Asked(Query::new(&self.0)))))
            }
        }
        impl HeldQueries for Asked<'_> {
            fn edge_at(&self, edge: u64, t: f64) -> Option<([f64; 3], [f64; 3])> {
                self.0.edge_at(index(edge)?, t).map(|(p, d)| ([p.x, p.y, p.z], [d.x, d.y, d.z]))
            }
            fn edge_interval(&self, edge: u64) -> Option<[f64; 2]> {
                self.0.edge_interval(index(edge)?)
            }
            fn edge_faces(&self, edge: u64) -> Vec<u64> {
                index(edge).map(|e| self.0.edge_faces(e).into_iter().map(id).collect()).unwrap_or_default()
            }
            fn edge_is_line(&self, edge: u64) -> bool {
                index(edge).is_some_and(|e| self.0.edge_is_line(e))
            }
            fn edge_points(&self, edge: u64, sag: f64) -> Option<Vec<(f64, [f64; 3])>> {
                self.0.edge_points(index(edge)?, sag).map(|ps| ps.into_iter().map(|(t, p)| (t, [p.x, p.y, p.z])).collect())
            }
            fn outline_stretches(&self, view: [f64; 3], size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
                let view = Vec3::new(view[0], view[1], view[2]);
                let given = self.0.outline_stretches(view, size)?;
                Ok(given.into_iter().map(|s| OutlineStretch { edge: id(s.edge) as usize, ..s }).collect())
            }
            fn edge_distance(&self, edge: u64, point: [f64; 3], sag: f64) -> Option<f64> {
                self.0.edge_distance(index(edge)?, Vec3::new(point[0], point[1], point[2]), sag)
            }
            fn face_uv(&self, face: u64, point: [f64; 3], accept: f64) -> Option<[f64; 2]> {
                self.0.face_uv(index(face)?, Vec3::new(point[0], point[1], point[2]), accept)
            }
            fn face_normal(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
                self.0.face_normal(index(face)?, uv).map(|n| [n.x, n.y, n.z])
            }
            fn face_contains(&self, face: u64, point: [f64; 3], accept: f64) -> bool {
                index(face).is_some_and(|f| self.0.face_contains(f, Vec3::new(point[0], point[1], point[2]), accept))
            }
            fn faces_at(&self, point: [f64; 3], accept: f64) -> Vec<(f64, u64)> {
                self.0.faces_at(Vec3::new(point[0], point[1], point[2]), accept).into_iter().map(|(d, f)| (d, id(f))).collect()
            }
            fn faces_against(&self, normal: [f64; 3], samples: &[([f64; 3], [f64; 3])], accept: f64) -> Vec<u64> {
                let samples: Vec<(Vec3, Vec3)> = samples.iter().map(|(p, d)| (Vec3::new(p[0], p[1], p[2]), Vec3::new(d[0], d[1], d[2]))).collect();
                self.0.faces_against(Vec3::new(normal[0], normal[1], normal[2]), &samples, accept).into_iter().map(id).collect()
            }
            fn ray(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64> {
                let (o, d) = (Vec3::new(origin[0], origin[1], origin[2]), Vec3::new(direction[0], direction[1], direction[2]));
                self.0.ray(o, d, accept, reach).map(|hits| hits.into_iter().map(|(t, f, p)| (t, id(f), [p.x, p.y, p.z])).collect()).map_err(id)
            }
            fn ray_known(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
                let (o, d) = (Vec3::new(origin[0], origin[1], origin[2]), Vec3::new(direction[0], direction[1], direction[2]));
                let (hits, untested) = self.0.ray_known(o, d, accept, reach);
                (hits.into_iter().map(|(t, f, p)| (t, id(f), [p.x, p.y, p.z])).collect(), untested.map(id))
            }
            fn cylinder_angle_in_v(&self, face: u64) -> Option<bool> {
                self.0.cylinder_angle_in_v(index(face)?)
            }
            fn cylinder_axial_extent(&self, face: u64, tolerance: f64) -> Option<AxialExtent> {
                self.0.cylinder_axial_extent(index(face)?, tolerance)
            }
            fn face_point(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
                let p = self.0.face_point(index(face)?, uv)?;
                Some([p.x, p.y, p.z])
            }
            fn closest_in_ball_known(&self, center: [f64; 3], radius: f64, accept: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>) {
                let (closest, untested) = self.0.closest_in_ball_known(Vec3::new(center[0], center[1], center[2]), radius, accept);
                (closest.map(|(d, f, p)| (d, id(f), [p.x, p.y, p.z])), untested.into_iter().map(id).collect())
            }
            fn sharp_edge_side(&self, edge: u64, min_angle_rad: f64, accept: f64) -> Option<bool> {
                self.0.sharp_edge_side(index(edge)?, min_angle_rad, accept)
            }
            fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(u64, [f64; 2])> {
                self.0.sharp_convex_edges(min_angle_rad, accept).into_iter().map(|(e, span)| (id(e), span)).collect()
            }
            fn point_near_edges(&self, edges: &[(u64, [f64; 2])], p: [f64; 3], margin: f64) -> bool {
                let mapped: Vec<(usize, [f64; 2])> = edges.iter().filter_map(|&(e, span)| Some((index(e)?, span))).collect();
                !mapped.is_empty() && self.0.point_near_edges(&mapped, Vec3::new(p[0], p[1], p[2]), margin)
            }
        }
        let drilled = drilled_block();
        let held = crate::Body::held(std::sync::Arc::new(Renumbered(drilled.record().clone())));
        queried_as_the_record(&held, &drilled);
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
