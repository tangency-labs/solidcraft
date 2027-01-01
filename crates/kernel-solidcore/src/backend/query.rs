//! solidcore's exact record queries ([`Queries`]): ops' `Query` itself, each method the call
//! this crate's callers made before the interface existed.

use solidcore_ops::face_surface::FaceSurface;
use solidcore_ops::query::Query;
use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Surface};
use solidcraft_kernel_api::query::{AxialExtent, OutlineStretch, Queries, QueryRefused, SurfacePoint};
use solidcraft_kernel_services::brep::eval::SurfaceEval;

use super::Solidcore;

/// solidcore's form of a record made ready for exact queries, `<Solidcore as Queries>::Query<'a>`
/// spelled as the type it is: a router holding it by this name keeps the borrow covariant in
/// `'a` (a projection through the trait would make it invariant).
pub type QueryForm<'a> = Query<'a>;

impl Queries for Solidcore {
    type Query<'a> = QueryForm<'a>;
    type FaceSurface = FaceSurface;

    fn face_surface(&self, record: &Brep, face: usize) -> Result<FaceSurface, QueryRefused> {
        FaceSurface::of(record, face).map_err(|e| QueryRefused(e.to_string()))
    }

    fn face_surface_domain(&self, surface: &FaceSurface) -> [[f64; 2]; 2] {
        surface.domain()
    }

    fn face_surface_closest(&self, surface: &FaceSurface, p: [f64; 3], guess: [f64; 2]) -> Result<SurfacePoint, QueryRefused> {
        surface
            .closest_point(p, guess)
            .map(|c| SurfacePoint { uv: c.uv, point: c.point, distance: c.distance })
            .map_err(|e| QueryRefused(e.to_string()))
    }

    fn query<'a>(&self, record: &'a Brep) -> Query<'a> {
        Query::new(record)
    }

    #[track_caller]
    fn query_of<'a>(&self, body: &'a crate::Body) -> Query<'a> {
        Query::new(body.kernel_record())
    }

    fn query_record<'a>(&self, query: &Query<'a>) -> &'a Brep
    where
        Self: 'a,
    {
        query.record()
    }

    fn query_edge_at(&self, query: &Query<'_>, e: usize, t: f64) -> Option<(Vec3, Vec3)> {
        query.edge_at(e, t)
    }

    fn query_edge_interval(&self, query: &Query<'_>, e: usize) -> Option<[f64; 2]> {
        query.edge_interval(e)
    }

    fn query_edge_faces(&self, query: &Query<'_>, e: usize) -> Vec<usize> {
        query.edge_faces(e)
    }

    fn query_edge_points(&self, query: &Query<'_>, e: usize, sag: f64) -> Option<Vec<(f64, Vec3)>> {
        query.edge_points(e, sag)
    }

    fn query_outline_stretches(&self, query: &Query<'_>, view: Vec3, size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
        query
            .outline_stretches(view, size)
            .map(|s| s.into_iter().map(|s| OutlineStretch { edge: s.edge, range: s.range, ends: s.ends, whole: s.whole }).collect())
            .map_err(|e| QueryRefused(e.to_string()))
    }

    fn query_edge_distance(&self, query: &Query<'_>, e: usize, p: Vec3, sag: f64) -> Option<f64> {
        query.edge_distance(e, p, sag)
    }

    fn query_edge_distance_from(&self, query: &Query<'_>, e: usize, points: &[(f64, Vec3)], p: Vec3) -> Option<f64> {
        query.edge_distance_from(e, points, p)
    }

    fn query_face_uv(&self, query: &Query<'_>, f: usize, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        query.face_uv(f, p, accept)
    }

    fn query_face_normal(&self, query: &Query<'_>, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        query.face_normal(f, uv)
    }

    fn query_face_point(&self, query: &Query<'_>, f: usize, uv: [f64; 2]) -> Option<Vec3> {
        query.face_point(f, uv)
    }

    fn query_face_contains(&self, query: &Query<'_>, f: usize, p: Vec3, accept: f64) -> bool {
        query.face_contains(f, p, accept)
    }

    fn query_faces_at(&self, query: &Query<'_>, p: Vec3, accept: f64) -> Vec<(f64, usize)> {
        query.faces_at(p, accept)
    }

    fn query_faces_against(&self, query: &Query<'_>, normal: Vec3, samples: &[(Vec3, Vec3)], accept: f64) -> Vec<usize> {
        query.faces_against(normal, samples, accept)
    }

    fn query_ray(&self, query: &Query<'_>, o: Vec3, d: Vec3, accept: f64, reach: f64) -> Result<Vec<(f64, usize, Vec3)>, usize> {
        query.ray(o, d, accept, reach)
    }

    fn face_form_turns(&self, face: &solidcore_record::brep::Face) -> Option<bool> {
        solidcore_ops::label::form_turns(face)
    }

    fn query_ray_known(&self, query: &Query<'_>, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        query.ray_known(o, d, accept, reach)
    }

    fn query_ray_known_in_segment(&self, query: &Query<'_>, o: Vec3, d: Vec3, accept: f64, reach: f64) -> (Vec<(f64, usize, Vec3)>, Option<usize>) {
        query.ray_known_in_segment(o, d, accept, reach)
    }

    fn query_closest_in_ball_known(&self, query: &Query<'_>, center: Vec3, radius: f64, accept: f64) -> (Option<(f64, usize, Vec3)>, Vec<usize>) {
        query.closest_in_ball_known(center, radius, accept)
    }

    fn query_sharp_edge_side(&self, query: &Query<'_>, edge: usize, min_angle_rad: f64, accept: f64) -> Option<bool> {
        query.sharp_edge_side(edge, min_angle_rad, accept)
    }

    fn query_sharp_convex_edges(&self, query: &Query<'_>, min_angle_rad: f64, accept: f64) -> Vec<(usize, [f64; 2])> {
        query.sharp_convex_edges(min_angle_rad, accept)
    }

    fn query_point_near_edges(&self, query: &Query<'_>, edges: &[(usize, [f64; 2])], p: Vec3, margin: f64) -> bool {
        query.point_near_edges(edges, p, margin)
    }

    fn subdivide_flat_edges(&self, source: &solidcore_tess::Mesh, record: &Brep, max_edge: f64, max_verts: usize) -> Option<solidcore_tess::Mesh> {
        solidcore_tess::subdivide_flat_edges(source, record, max_edge, max_verts)
    }

    fn query_cylinder_angle_in_v(&self, query: &Query<'_>, f: usize) -> Option<bool> {
        query.cylinder_angle_in_v(f)
    }

    fn query_cylinder_axial_extent(&self, query: &Query<'_>, f: usize, tolerance: f64) -> Option<AxialExtent> {
        query.cylinder_axial_extent(f, tolerance).map(|e| AxialExtent { range: e.range, within_tolerance: e.within_tolerance })
    }

    fn surface_at(&self, surface: &Surface, uv: [f64; 2]) -> Result<Option<Vec3>, QueryRefused> {
        let eval = SurfaceEval::new(surface).map_err(|e| QueryRefused(e.to_string()))?;
        Ok(eval.point(uv))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::brep::Frame;

    /// The adapter's surface evaluation is the services' `SurfaceEval`, bit for bit; a record it
    /// cannot evaluate is refused in its words.
    #[test]
    fn the_adapters_surface_at_is_surface_eval() {
        let frame = Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 0.6, 0.8] };
        let surfaces = [
            Surface::Plane { origin: [0.0, 0.0, 1.0], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
            Surface::Cylinder { frame: frame.clone(), radius: 2.5 },
            Surface::Sphere { frame: frame.clone(), radius: 1.5 },
            Surface::Torus { frame, major_radius: 4.0, minor_radius: 1.0, tube_start: 0.0 },
            Surface::Spline {
                u_knots: vec![0.0, 0.0, 1.0, 1.0],
                v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                points: vec![vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.5], [0.0, 2.0, 0.0]], vec![[1.0, 0.0, 0.0], [1.0, 1.0, 1.0], [1.0, 2.0, 0.0]]],
            },
        ];
        for surface in &surfaces {
            let eval = SurfaceEval::new(surface).unwrap();
            for uv in [[0.0, 0.0], [0.25, 0.75], [0.5, 0.4], [1.0, 1.0], [2.5, -0.5], [f64::NAN, 0.5]] {
                assert_eq!(Solidcore.surface_at(surface, uv), Ok(eval.point(uv)));
            }
        }
        let bad = Surface::Spline { u_knots: vec![0.0, 1.0], v_knots: vec![0.0, 1.0], points: vec![vec![[0.0; 3]; 3]; 3] };
        let words = SurfaceEval::new(&bad).unwrap_err().to_string();
        assert_eq!(Solidcore.surface_at(&bad, [0.5, 0.5]), Err(QueryRefused(words)));
    }

    #[test]
    fn the_query_is_solidcore_ops_query() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let routed = Solidcore.query(b.record());
        let direct = solidcore_ops::query::Query::new(b.record());
        let p = Vec3::new(1.0, 1.0, 4.0);
        assert_eq!(Solidcore.query_faces_at(&routed, p, 1e-6), direct.faces_at(p, 1e-6));
        for e in 0..b.record().edges.len() {
            assert_eq!(Solidcore.query_edge_interval(&routed, e), direct.edge_interval(e));
            assert_eq!(Solidcore.query_edge_faces(&routed, e), direct.edge_faces(e));
        }
        let o = Vec3::new(1.0, 1.0, 10.0);
        let d = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(Solidcore.query_ray(&routed, o, d, 1e-6, f64::INFINITY), direct.ray(o, d, 1e-6, f64::INFINITY));
        // a refusal carries solidcore's words whole
        let words = direct.outline_stretches(Vec3::new(0.0, 0.0, 2.0), 10.0).unwrap_err().to_string();
        assert_eq!(Solidcore.query_outline_stretches(&routed, Vec3::new(0.0, 0.0, 2.0), 10.0), Err(QueryRefused(words)));
    }

    #[test]
    fn the_face_surface_is_solidcore_ops() {
        use solidcore_ops::face_surface::FaceSurface as Direct;
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 3.0, 4.0)).unwrap();
        for f in 0..b.record().faces.len() {
            let (Ok(routed), Ok(direct)) = (Solidcore.face_surface(b.record(), f), Direct::of(b.record(), f)) else {
                assert_eq!(Solidcore.face_surface(b.record(), f).is_ok(), Direct::of(b.record(), f).is_ok());
                continue;
            };
            assert_eq!(Solidcore.face_surface_domain(&routed), direct.domain());
            let [[u0, u1], [v0, v1]] = Solidcore.face_surface_domain(&routed);
            let guess = [(u0 + u1) / 2.0, (v0 + v1) / 2.0];
            let r = Solidcore.face_surface_closest(&routed, [1.0, 1.0, 1.0], guess).ok().map(|c| (c.uv, c.point, c.distance));
            let d = direct.closest_point([1.0, 1.0, 1.0], guess).ok().map(|c| (c.uv, c.point, c.distance));
            assert_eq!(r, d);
        }
        // a refusal carries solidcore's words whole
        let words = Direct::of(b.record(), 99).unwrap_err().to_string();
        assert_eq!(Solidcore.face_surface(b.record(), 99).unwrap_err(), QueryRefused(words));
    }
}
