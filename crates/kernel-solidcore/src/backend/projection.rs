//! solidcore's planar projection ([`Projections`]): each the solidcore-ops call this crate's
//! callers made before the interface existed, its refusal's words kept whole.

use solidcore_ops::{conic_projection as conic, outline, spline_projection as spline};
use solidcore_record::brep::{Brep, Curve};
use solidcore_record::projection::{OutlinePiece, PlanarPiece, PlanarSpline, PlaneRelation, Projection};
use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{ProjectionRefused, Projections};

use super::Solidcore;

/// solidcore's refusal, in its words.
fn refused(e: solidcore_ops::Error) -> ProjectionRefused {
    ProjectionRefused(e.to_string())
}

impl Projections for Solidcore {
    const NET_WORK: usize = spline::NET_WORK;

    fn is_big_net(&self, curve: &Curve) -> bool {
        spline::is_big_net(curve)
    }

    fn plane_relation(&self, source: &Plane, target: &Plane) -> PlaneRelation {
        conic::plane_relation(source, target)
    }

    fn project_points(&self, source: &Plane, target: &Plane, points: &[Vec2]) -> Vec<Vec2> {
        conic::project_points(source, target, points)
    }

    fn project_control(
        &self,
        source: &Plane,
        target: &Plane,
        points: &[Vec2],
        degree: usize,
        metadata: Option<(&[f64], &[f64])>,
        collapse: bool,
        max_coord: f64,
    ) -> Result<Vec<Projection>, ProjectionRefused> {
        conic::project_control(source, target, points, degree, metadata, collapse, max_coord).map_err(refused)
    }

    fn project_beziers(
        &self,
        source: &Plane,
        target: &Plane,
        pieces: &[[Vec2; 4]],
        collapse: bool,
        max_coord: f64,
    ) -> Result<Vec<Projection>, ProjectionRefused> {
        conic::project_beziers(source, target, pieces, collapse, max_coord).map_err(refused)
    }

    fn project_fit(
        &self,
        source: &Plane,
        target: &Plane,
        points: &[Vec2],
        periodic: bool,
        limit: usize,
        collapse: bool,
        max_coord: f64,
    ) -> Result<Vec<Projection>, ProjectionRefused> {
        conic::project_fit(source, target, points, periodic, limit, collapse, max_coord).map_err(refused)
    }

    fn project_arcs(&self, source: &Plane, target: &Plane, arcs: &[Seg2], max_coord: f64) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
        conic::project_arcs(source, target, arcs, max_coord).map_err(refused)
    }

    fn classify_pieces(&self, target: &Plane, pieces: &[PlanarPiece], limit: usize, max_coord: f64) -> Result<Vec<Projection>, ProjectionRefused> {
        conic::classify_pieces(target, pieces, limit, max_coord).map_err(refused)
    }

    fn classify_pieces_within(
        &self,
        target: &Plane,
        pieces: &[PlanarPiece],
        limit: usize,
        max_coord: f64,
        nets: &mut usize,
    ) -> Result<Vec<Projection>, ProjectionRefused> {
        conic::classify_pieces_within(target, pieces, limit, max_coord, nets).map_err(refused)
    }

    fn project_curve(
        &self,
        curve: &Curve,
        interval: [f64; 2],
        forward: bool,
        ends: [Vec3; 2],
        plane: &Plane,
        tol: f64,
        work: &mut usize,
    ) -> Option<Vec<PlanarPiece>> {
        spline::project_curve(curve, interval, forward, ends, plane, tol, work)
    }

    #[allow(clippy::too_many_arguments)]
    fn project_curve_within(
        &self,
        curve: &Curve,
        interval: [f64; 2],
        forward: bool,
        ends: [Vec3; 2],
        plane: &Plane,
        tol: f64,
        work: &mut usize,
        nets: &mut usize,
    ) -> Option<Vec<PlanarPiece>> {
        spline::project_curve_within(curve, interval, forward, ends, plane, tol, work, nets)
    }

    fn projected_edge_within(
        &self,
        body: &Brep,
        plane: &Plane,
        index: usize,
        tol: f64,
        limit: usize,
        max_coord: f64,
        nets: &mut usize,
    ) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
        spline::projected_edge_within(body, plane, index, tol, limit, max_coord, nets).map_err(refused)
    }

    fn projected_part(
        &self,
        curve: &Curve,
        interval: [f64; 2],
        ends: [Vec3; 2],
        plane: &Plane,
        tol: f64,
        limit: usize,
        max_coord: f64,
    ) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
        spline::projected_part(curve, interval, ends, plane, tol, limit, max_coord).map_err(refused)
    }

    fn projected_edge(
        &self,
        body: &Brep,
        plane: &Plane,
        index: usize,
        tol: f64,
        limit: usize,
        max_coord: f64,
    ) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
        spline::projected_edge(body, plane, index, tol, limit, max_coord).map_err(refused)
    }

    fn tidy_stretch(&self, geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
        outline::tidy_stretch(geom)
    }

    fn tidy_silhouette(&self, geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
        outline::tidy_silhouette(geom)
    }

    fn near(&self, g: &OutlinePiece, p: Vec2, tol: f64) -> bool {
        outline::near(g, p, tol)
    }

    fn meet_at_shared_ends(&self, geom: Vec<OutlinePiece>, gap: f64) -> Vec<OutlinePiece> {
        outline::meet_at_shared_ends(geom, gap)
    }

    fn round_conics(&self, geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
        outline::round_conics(geom)
    }

    fn drop_coincident(&self, geom: Vec<OutlinePiece>, tol: f64) -> Vec<OutlinePiece> {
        outline::drop_coincident(geom, tol)
    }

    fn interior_line_indexes(&self, geom: &[OutlinePiece], tol: f64) -> Option<Vec<usize>> {
        outline::interior_line_indexes(geom, tol)
    }

    fn split_spline_at(&self, spline: &PlanarSpline, at: &[Vec2], tol: f64) -> Result<Option<Vec<PlanarSpline>>, ProjectionRefused> {
        spline::split_spline_at(spline, at, tol).map_err(refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapter's projection is solidcore-ops' own, a refusal in its words.
    #[test]
    fn the_adapters_projection_is_solidcore_ops() {
        let s = Solidcore;
        let (a, b) = (Plane::XY, Plane::XZ);
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(5.0, -2.0)];
        assert_eq!(s.plane_relation(&a, &b), conic::plane_relation(&a, &b));
        assert_eq!(s.project_points(&a, &Plane::XY, &pts), conic::project_points(&a, &Plane::XY, &pts));
        let fit = s.project_fit(&a, &Plane::XY, &pts, false, 100, false, 1e6).unwrap();
        assert_eq!(fit, conic::project_fit(&a, &Plane::XY, &pts, false, 100, false, 1e6).unwrap());
        let line = vec![OutlinePiece::Line(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)), OutlinePiece::Line(Vec2::new(1.0, 1e-9), Vec2::new(2.0, 0.0))];
        assert_eq!(s.meet_at_shared_ends(line.clone(), 1e-6), outline::meet_at_shared_ends(line.clone(), 1e-6));
        let across = vec![
            OutlinePiece::Line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
            OutlinePiece::Line(Vec2::new(0.0, 5.0), Vec2::new(10.0, 5.0)),
            OutlinePiece::Line(Vec2::new(2.0, 0.0), Vec2::new(2.0, 5.0)),
        ];
        assert_eq!(s.interior_line_indexes(&across, 1e-6), outline::interior_line_indexes(&across, 1e-6));
        assert_eq!(s.tidy_silhouette(line.clone()), outline::tidy_silhouette(line.clone()));
        assert!(s.near(&line[0], Vec2::new(0.5, 1e-9), 1e-6));
        assert_eq!(<Solidcore as Projections>::NET_WORK, spline::NET_WORK);
        // a refusal carries solidcore's words whole (a coordinate past the limit)
        let far = [Vec2::new(0.0, 0.0), Vec2::new(1e9, 0.0)];
        let direct = conic::project_control(&a, &Plane::XY, &far, 1, None, false, 1.0).map_err(|e| ProjectionRefused(e.to_string()));
        assert_eq!(s.project_control(&a, &Plane::XY, &far, 1, None, false, 1.0), direct);
    }
}
