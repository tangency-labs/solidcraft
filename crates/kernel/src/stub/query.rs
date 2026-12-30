//! The stub build's exact record queries, under the names the solidcore build re-exports from
//! its adapter (`solidcraft_kernel::query`). The stub reads no curve or surface, so an answer
//! that can refuse refuses ([`QueryRefused`] in the stub's words), one that is an `Option` is
//! `None`, and one that can do neither (a list, a predicate) is counted through
//! [`super::unanswered`]. What the record itself says (whether an edge is a line) is read as the
//! solidcore build reads it.

use std::borrow::Cow;

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::record::brep::{Brep, Curve};

pub use solidcraft_kernel_api::query::{AxialExtent, OutlineStretch, QueryRefused, SurfacePoint};

use super::{NO_KERNEL, Never, unanswered};

/// The record a stub query of a body reads ([`Query::of`]): the stub holds no body's record, so
/// one with no faces, edges or vertices.
static NO_RECORD: Brep = Brep {
    version: solidcraft_kernel_api::record::brep::VERSION,
    tolerance: 1e-6,
    regions: Vec::new(),
    shells: Vec::new(),
    faces: Vec::new(),
    edges: Vec::new(),
    vertices: Vec::new(),
};

/// A record ready for exact queries: the record only, in the stub build.
#[derive(Debug)]
pub struct Query<'a> {
    record: &'a Brep,
}

impl<'a> Query<'a> {
    /// `record` made ready.
    #[must_use]
    pub fn new(record: &'a Brep) -> Query<'a> {
        Query { record }
    }

    /// `body` made ready: the stub reads no body's record, so the queries read one with no
    /// faces, edges or vertices, counted through [`unanswered`].
    #[must_use]
    pub fn of(_body: &'a crate::Body) -> Query<'a> {
        Query::new(unanswered("query::Query::of", &NO_RECORD))
    }

    /// The record the queries read.
    #[must_use]
    pub fn record(&self) -> &'a Brep {
        self.record
    }

    /// The body's tolerance (mm): its record's.
    #[must_use]
    pub fn tolerance(&self) -> f64 {
        self.record.tolerance
    }

    /// How many faces the body has: its record's.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.record.faces.len()
    }

    /// Face `f`'s loops in stored order, a loop of one vertex included, from the record's
    /// topology. `None` past the faces.
    #[must_use]
    pub fn face_loops(&self, f: usize) -> Option<Vec<solidcraft_kernel_api::topology::TopoLoop>> {
        solidcraft_kernel_api::topology::BodyTopology::Record(self.record).face_loops(f)
    }

    /// The point and tangent of edge `e` at `t`: none, in the stub build.
    #[must_use]
    pub fn edge_at(&self, _e: usize, _t: f64) -> Option<(Vec3, Vec3)> {
        None
    }

    /// Edge `e`'s interval on its curve: none, in the stub build.
    #[must_use]
    pub fn edge_interval(&self, _e: usize) -> Option<[f64; 2]> {
        None
    }

    /// The curve edge `e`'s parameter is on: its record's.
    #[must_use]
    pub fn edge_parameters(&self, e: usize) -> Option<Cow<'a, Curve>> {
        self.record.edges.get(e).map(|x| Cow::Borrowed(x.parameters()))
    }

    /// The faces edge `e` bounds: counted, since the stub reads no topology.
    #[must_use]
    pub fn edge_faces(&self, _e: usize) -> Vec<usize> {
        unanswered("query::edge_faces", Vec::new())
    }

    /// Whether edge `e` lies on a line, as its record says.
    #[must_use]
    pub fn edge_is_line(&self, e: usize) -> bool {
        self.record.edges.get(e).is_some_and(|x| matches!(x.curve, solidcraft_kernel_api::record::brep::Curve::Line { .. }))
    }

    /// Points along edge `e` within `sag`: none, in the stub build.
    #[must_use]
    pub fn edge_points(&self, _e: usize, _sag: f64) -> Option<Vec<(f64, Vec3)>> {
        None
    }

    /// The body's outline seen along `view`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn outline_stretches(&self, _view: Vec3, _size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
        Err(QueryRefused(NO_KERNEL.into()))
    }

    /// How far `p` is from edge `e`: none, in the stub build.
    #[must_use]
    pub fn edge_distance(&self, _e: usize, _p: Vec3, _sag: f64) -> Option<f64> {
        None
    }

    /// How far `p` is from edge `e`, from its points: none, in the stub build.
    #[must_use]
    pub fn edge_distance_from(&self, _e: usize, _points: &[(f64, Vec3)], _p: Vec3, _sag: f64) -> Option<f64> {
        None
    }

    /// The parameters of `p` on face `f`: none, in the stub build.
    #[must_use]
    pub fn face_uv(&self, _f: usize, _p: Vec3, _accept: f64) -> Option<[f64; 2]> {
        None
    }

    /// Face `f`'s outward normal at `uv`: none, in the stub build.
    #[must_use]
    pub fn face_normal(&self, _f: usize, _uv: [f64; 2]) -> Option<Vec3> {
        None
    }

    /// The exact point on face `f`'s surface at `uv`: none, in the stub build.
    #[must_use]
    pub fn face_point(&self, _f: usize, _uv: [f64; 2]) -> Option<Vec3> {
        None
    }

    /// The nearest point on the analytic faces inside the ball about `center`, and the faces left
    /// untested: counted, since the stub reads no face.
    #[must_use]
    pub fn closest_in_ball_known(&self, _center: Vec3, _radius: f64, _accept: f64) -> (Option<(f64, usize, Vec3)>, Vec<usize>) {
        unanswered("query::closest_in_ball_known", (None, Vec::new()))
    }

    /// Whether manifold edge `e` meets its two adjacent faces outward or inward by more than
    /// `min_angle_rad`: none, in the stub build.
    #[must_use]
    pub fn sharp_edge_side(&self, _e: usize, _min_angle_rad: f64, _accept: f64) -> Option<bool> {
        None
    }

    /// The spans of edges whose faces meet convexly by more than `min_angle_rad`: counted, since
    /// the stub reads no face.
    #[must_use]
    pub fn sharp_convex_edges(&self, _min_angle_rad: f64, _accept: f64) -> Vec<(usize, [f64; 2])> {
        unanswered("query::sharp_convex_edges", Vec::new())
    }

    /// Whether `p` lies within `margin` of any of the edge spans `edges`: counted, since the stub
    /// reads no edge.
    #[must_use]
    pub fn point_near_edges(&self, _edges: &[(usize, [f64; 2])], _p: Vec3, _margin: f64) -> bool {
        unanswered("query::point_near_edges", false)
    }

    /// `source` with its coarse flat triangles subdivided for sampling: none, in the stub build.
    #[must_use]
    pub fn subdivide_flat_edges(
        &self,
        _source: &solidcraft_kernel_api::Mesh,
        _max_edge: f64,
        _max_verts: usize,
    ) -> Option<solidcraft_kernel_api::Mesh> {
        None
    }

    /// Whether face `f` holds `p`: counted, since the stub reads no face.
    #[must_use]
    pub fn face_contains(&self, _f: usize, _p: Vec3, _accept: f64) -> bool {
        unanswered("query::face_contains", false)
    }

    /// The faces at `p`: counted, since the stub reads no face.
    #[must_use]
    pub fn faces_at(&self, _p: Vec3, _accept: f64) -> Vec<(f64, usize)> {
        unanswered("query::faces_at", Vec::new())
    }

    /// The faces turned against `normal` at `samples`: counted, since the stub reads no face.
    #[must_use]
    pub fn faces_against(&self, _normal: Vec3, _samples: &[(Vec3, Vec3)], _accept: f64) -> Vec<usize> {
        unanswered("query::faces_against", Vec::new())
    }

    /// The faces the ray from `o` along `d` meets: counted, since the stub reads no face.
    ///
    /// # Errors
    /// None in the stub build: it meets nothing, which is counted.
    pub fn ray(&self, _o: Vec3, _d: Vec3, _accept: f64, _reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        unanswered("query::ray", Ok(Vec::new()))
    }

    /// The faces the ray meets and the first face it could not decide: counted, as [`Query::ray`].
    #[must_use]
    pub fn ray_known(&self, _o: Vec3, _d: Vec3, _accept: f64, _reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        unanswered("query::ray_known", (Vec::new(), None))
    }

    /// Partial wall-segment answer, counted in the stub build.
    #[must_use]
    pub fn ray_known_in_segment(&self, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        self.ray_known(o, d, accept, reach)
    }

    /// Whether cylinder face `f` puts the angle in `v`: none, in the stub build.
    #[must_use]
    pub fn cylinder_angle_in_v(&self, _f: usize) -> Option<bool> {
        None
    }

    /// Cylinder face `f`'s axial extent from its boundary: none, in the stub build.
    #[must_use]
    pub fn cylinder_axial_extent(&self, _f: usize, _tolerance: f64) -> Option<AxialExtent> {
        None
    }
}

/// One face's surface ready for evaluation. The stub evaluates none ([`FaceSurface::of`]
/// refuses), so it holds none.
#[derive(Debug)]
pub struct FaceSurface {
    form: Never,
}

impl FaceSurface {
    /// Face `face` of `record`'s surface.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn of(_record: &Brep, _face: usize) -> Result<FaceSurface, QueryRefused> {
        Err(QueryRefused(NO_KERNEL.into()))
    }

    /// Face `face` of `body`'s surface.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn of_body(_body: &crate::Body, _face: usize) -> Result<FaceSurface, QueryRefused> {
        Err(QueryRefused(NO_KERNEL.into()))
    }

    /// The surface's parameter domain.
    #[must_use]
    pub fn domain(&self) -> [[f64; 2]; 2] {
        match self.form {}
    }

    /// The point of the surface nearest `p`.
    ///
    /// # Errors
    /// None: no surface exists in the stub build.
    pub fn closest_point(&self, _p: [f64; 3], _guess: [f64; 2]) -> Result<SurfacePoint, QueryRefused> {
        match self.form {}
    }
}

/// The points of face `face` of `body`'s surface nearest each of `points`, as the kernel holding
/// the body answers ([`crate::Body::face_surface_points`]).
///
/// # Errors
/// Where that kernel gives no answer: the stub reads no record.
pub fn face_surface_points(body: &crate::Body, face: usize, points: &[[f64; 3]]) -> Result<Vec<Option<[f64; 3]>>, QueryRefused> {
    body.face_surface_points(face, points).map_err(|e| QueryRefused(e.to_string()))
}

/// Whether face `face`'s form turns: none, in the stub build.
#[must_use]
pub fn face_form_turns(_record: &Brep, _face: usize) -> Option<bool> {
    None
}
