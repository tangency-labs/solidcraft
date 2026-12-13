//! Convert viewport inputs and display-occlusion callbacks for the native-face query.
use crate::{selection::BoxSel, viewport::Proj};
pub(super) use exact::{PreparedFace, QueryError};
use solidcraft_engine::doc::kernel::Body;
use solidcraft_kernel::{api::Vec3, services::forms_view_queries::native_face as exact};

type Result<T> = std::result::Result<T, String>;
/// The viewport's pick projection ([`super::super::curves::projection`]) as the native-face query
/// takes it.
pub(super) fn projection(proj: &Proj) -> solidcraft_kernel::services::forms_view_queries::Projection {
    super::super::curves::projection(proj).into()
}
pub(super) fn prepare(body: &Body, native_face: usize, remaining: &mut usize) -> Result<PreparedFace> {
    exact::prepare(body.record(), native_face, remaining).map_err(|error| error.to_string())
}
pub(super) fn group_has_visible(
    faces: &[PreparedFace],
    proj: &Proj,
    area: &BoxSel,
    remaining: &mut usize,
    cancelled: impl Fn() -> bool,
    visible: &mut impl FnMut(Vec3, &mut usize) -> Result<bool>,
    occluded: &mut impl FnMut(&[[[f64; 2]; 4]], &mut usize) -> Result<bool>,
) -> Result<bool> {
    PreparedFace::group_has_visible(
        faces,
        &projection(proj),
        area,
        remaining,
        &mut |p, budget| {
            if cancelled() {
                return Err(QueryError::Cancelled);
            }
            visible(Vec3::new(p.x, p.y, p.z), budget).map_err(QueryError::Callback)
        },
        &mut |controls, budget| {
            if cancelled() {
                return Err(QueryError::Cancelled);
            }
            occluded(controls, budget).map_err(QueryError::Callback)
        },
    )
    .map_err(|error| error.to_string())
}
#[cfg(test)]
pub(super) fn diagnostic(
    face: &PreparedFace,
    proj: &Proj,
    area: &BoxSel,
    budget: usize,
    visible: &mut impl FnMut(Vec3, &mut usize) -> Result<bool>,
    occluded: &mut impl FnMut(&[[[f64; 2]; 4]], &mut usize) -> Result<bool>,
) -> String {
    face.visibility_diagnostic(
        &projection(proj),
        area,
        budget,
        &mut |p, budget| visible(Vec3::new(p.x, p.y, p.z), budget).map_err(QueryError::Callback),
        &mut |controls, budget| occluded(controls, budget).map_err(QueryError::Callback),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2};
    use solidcraft_engine::{
        doc::kernel,
        geom::bspline::{HPoint, NurbsSurface},
    };
    use solidcraft_kernel::api::record::brep::Curve2;
    use solidcraft_kernel::services::forms_view_queries::{TrimPiece, pcurve_pieces};
    use solidcraft_viewport::{Camera, Mat4};
    fn viewport() -> Proj {
        Proj {
            cam: Camera::default(),
            vp: Mat4([[0.02, 0.0, 0.0, 0.0], [0.0, -0.02, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-1.0, 1.0, 0.0, 1.0]]),
            rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0)),
            bounds: None,
        }
    }
    fn box_region(crossing: bool, a: [f32; 2], b: [f32; 2]) -> BoxSel {
        BoxSel { rect: Rect::from_min_max(pos2(a[0], a[1]), pos2(b[0], b[1])), crossing, lasso: Vec::new() }
    }
    #[test]
    fn raw_native_trim_preparation_retains_face_identity_and_hole_geometry() {
        let surface = NurbsSurface::from_homogeneous(
            [1, 1],
            [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
            vec![
                HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(20.0, 0.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(0.0, 20.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(20.0, 20.0, 0.0), 1.0),
            ],
        )
        .unwrap();
        let body = kernel::nurbs_region_sheet(
            &surface,
            &[vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], vec![[0.4, 0.4], [0.4, 0.6], [0.6, 0.6], [0.6, 0.4]]],
        )
        .unwrap();
        let face = prepare(&body, 0, &mut 1_000_000).unwrap();
        assert_eq!(face.native_face, 0);
        assert!(face.takes(&projection(&viewport()), &box_region(true, [3.0, 3.0], [5.0, 5.0]), &mut 1_000_000).unwrap());
        assert!(!face.takes(&projection(&viewport()), &box_region(true, [9.0, 9.0], [11.0, 11.0]), &mut 1_000_000).unwrap());
        assert!(prepare(&body, 100, &mut 1_000_000).is_err());
    }

    fn uv_endpoint(pieces: &[TrimPiece], first: bool) -> Option<[f64; 2]> {
        let [x, y, _, w] = if first { pieces.first()?.nominal_controls().first()? } else { pieces.last()?.nominal_controls().last()? };
        Some([x / w, y / w])
    }
    #[test]
    fn rational_pcurves_are_restricted_exactly() {
        let curve = Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[1.0, 0.0, 1.0], [1.0, 1.0, 0.5_f64.sqrt()], [0.0, 1.0, 1.0]],
        };
        let pieces = pcurve_pieces(&curve, [0.2, 0.8], &mut 1_000_000).unwrap();
        let a = solidcraft_kernel::curves::pcurve_eval(&curve, 0.2).unwrap();
        let b = solidcraft_kernel::curves::pcurve_eval(&curve, 0.8).unwrap();
        let start = uv_endpoint(&pieces, true).unwrap();
        let end = uv_endpoint(&pieces, false).unwrap();
        assert!((start[0] - a[0]).abs() < 1e-12 && (start[1] - a[1]).abs() < 1e-12);
        assert!((end[0] - b[0]).abs() < 1e-12 && (end[1] - b[1]).abs() < 1e-12);
    }
    #[test]
    fn raw_pcurve_reads_canonical_edge_endpoint_interval_rounding_without_moving_the_curve() {
        let drift = 1e-10;
        let curve = Curve2::Spline { knots: vec![drift, drift, 1.0 + drift, 1.0 + drift], points: vec![[0.0, 0.0], [1.0, 0.0]] };
        let pieces = pcurve_pieces(&curve, [0.0, 1.0], &mut 1_000_000).unwrap();
        let start = uv_endpoint(&pieces, true).unwrap();
        let end = uv_endpoint(&pieces, false).unwrap();
        assert_eq!(start, solidcraft_kernel::curves::pcurve_eval(&curve, drift).unwrap());
        assert_eq!(end, solidcraft_kernel::curves::pcurve_eval(&curve, 1.0).unwrap());
        assert!(end[0] < 1.0, "do not extend a canonical clamped read to a different saved endpoint");
    }
}
