//! Convert viewport inputs and display-occlusion callbacks for the native-face query.
use crate::{selection::BoxSel, viewport::Proj};
pub(super) use exact::{PreparedFaces, QueryError};
use solidcraft_engine::doc::kernel::Body;
use solidcraft_kernel::{api::Vec3, form_maths::Projection, forms_view as exact};

type Result<T> = std::result::Result<T, String>;
/// The viewport's pick projection ([`super::super::curves::projection`]) as the native-face query
/// takes it.
pub(super) fn projection(proj: &Proj) -> Projection {
    super::super::curves::projection(proj)
}
pub(super) fn prepare<'a>(faces: &'a mut PreparedFaces, body: &Body, native_face: usize, remaining: &mut usize) -> Result<exact::Face<'a>> {
    faces.prepare(body, native_face, remaining).map_err(|error| error.to_string())
}
pub(super) fn group_has_visible(
    faces: &PreparedFaces,
    proj: &Proj,
    area: &BoxSel,
    remaining: &mut usize,
    cancelled: impl Fn() -> bool,
    visible: &mut impl FnMut(Vec3, &mut usize) -> Result<bool>,
    occluded: &mut impl FnMut(&[[[f64; 2]; 4]], &mut usize) -> Result<bool>,
) -> Result<bool> {
    faces
        .has_visible(
            &projection(proj),
            area,
            remaining,
            &mut |p, budget| {
                if cancelled() {
                    return Err(QueryError::Cancelled);
                }
                visible(p, budget).map_err(QueryError::Callback)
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
    face: exact::Face<'_>,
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
        &mut |p, budget| visible(p, budget).map_err(QueryError::Callback),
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
        let mut faces = PreparedFaces::default();
        let face = prepare(&mut faces, &body, 0, &mut 1_000_000).unwrap();
        assert_eq!(face.native_face(), 0);
        assert!(face.takes(&projection(&viewport()), &box_region(true, [3.0, 3.0], [5.0, 5.0]), &mut 1_000_000).unwrap());
        assert!(!face.takes(&projection(&viewport()), &box_region(true, [9.0, 9.0], [11.0, 11.0]), &mut 1_000_000).unwrap());
        assert!(prepare(&mut faces, &body, 100, &mut 1_000_000).is_err());
    }
}
