//! The stub build's DXF geometry, as the router's [`crate::dxf`] asks it: the same calls the
//! kernel's [`solidcraft_kernel_api::dxf::Dxf`] answers. The stub has no kernel to convert,
//! bound or check a path, so it refuses every path and piece, takes no path item
//! ([`MAX_PATH_ITEMS`] is 0), passes no check, and answers the transforms with values no caller
//! takes for an answer (NaN).
// The refusals answer without reading their arguments.
#![allow(unused_variables)]

use solidcraft_kernel_api::dxf::{Bounds, EllipseSupport, PathRefusal, PathShape, PathStyle, ScalarEncoding, Vertex};
use solidcraft_kernel_api::record::{Seg2, Vec2};

use super::{NO_KERNEL, unanswered};

/// The most path items the stub takes: none.
pub(crate) const MAX_PATH_ITEMS: usize = 0;

/// The stub's DXF geometry ([`crate::dxf`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoDxf;

fn refused<T>(what: &str) -> Result<T, PathRefusal> {
    Err(PathRefusal { piece: None, reason: format!("DXF {what}: {NO_KERNEL}") })
}

const NAN2: Vec2 = Vec2 { x: f64::NAN, y: f64::NAN };

impl NoDxf {
    pub(crate) fn admit_path(self, segs: &[Seg2], style: PathStyle) -> Result<(), PathRefusal> {
        refused("path")
    }

    pub(crate) fn admit_piece(self, seg: &Seg2, index: usize, total: usize) -> Result<(), PathRefusal> {
        refused("piece")
    }

    pub(crate) fn recognized_path(
        self,
        segs: &[Seg2],
        closed: bool,
        style: PathStyle,
        encoding: ScalarEncoding,
    ) -> Result<Option<PathShape>, PathRefusal> {
        refused("path")
    }

    pub(crate) fn path_shapes(self, segs: &[Seg2], closed: bool, style: PathStyle, encoding: ScalarEncoding) -> Result<Vec<PathShape>, PathRefusal> {
        refused("path")
    }

    pub(crate) fn exact_piece(self, seg: &Seg2, index: usize, total: usize, encoding: ScalarEncoding) -> Result<PathShape, PathRefusal> {
        refused("piece")
    }

    pub(crate) fn bulge_arc(self, from: Vertex, to: Vec2) -> Option<Seg2> {
        unanswered("dxf::bulge_arc", None)
    }

    pub(crate) fn bulged_edge_points(self, from: Vertex, to: Vec2) -> Result<Vec<Vec2>, PathRefusal> {
        refused("bulge")
    }

    pub(crate) fn arc_fields_finite(self, a0: f64, a1: f64) -> bool {
        unanswered("dxf::arc_fields_finite", false)
    }

    pub(crate) fn distinct_degrees(self, start: f64, end: f64) -> bool {
        unanswered("dxf::distinct_degrees", false)
    }

    pub(crate) fn finite_degrees(self, angle: f64) -> bool {
        unanswered("dxf::finite_degrees", false)
    }

    pub(crate) fn finite_span(self, start: f64, end: f64) -> bool {
        unanswered("dxf::finite_span", false)
    }

    pub(crate) fn scaled_positive(self, value: f64, scale: f64) -> Result<f64, PathRefusal> {
        refused("scale")
    }

    pub(crate) fn union_bounds(self, amin: Vec2, amax: Vec2, bmin: Vec2, bmax: Vec2) -> Bounds {
        unanswered("dxf::union_bounds", Bounds { min: NAN2, max: NAN2 })
    }

    pub(crate) fn supporting_circle(self, c: Vec2, r: f64) -> Result<Bounds, PathRefusal> {
        refused("circle bounds")
    }

    pub(crate) fn ellipse_bounds(self, c: Vec2, major: Vec2, ratio: f64, t0: f64, t1: f64) -> Result<Bounds, PathRefusal> {
        refused("ellipse bounds")
    }

    pub(crate) fn point_bounds(self, points: &[Vec2]) -> Result<Bounds, PathRefusal> {
        refused("point bounds")
    }

    pub(crate) fn transformed_point(self, p: Vec2, scale: f64, translation: Vec2) -> Result<Vec2, PathRefusal> {
        refused("transform")
    }

    pub(crate) fn scaled_axis(self, axis: Vec2, scale: f64) -> Result<Vec2, PathRefusal> {
        refused("axis")
    }

    pub(crate) fn axis_nonzero(self, axis: Vec2) -> bool {
        unanswered("dxf::axis_nonzero", false)
    }

    pub(crate) fn bulged_bounds(
        self,
        vertices: &mut dyn Iterator<Item = Vertex>,
        count: usize,
        closed: bool,
        max_vertices: usize,
        max_work: usize,
    ) -> Result<Bounds, PathRefusal> {
        refused("polyline bounds")
    }

    pub(crate) fn transform_anchor(self, point: Vec2, scale: f64, translation: Vec2) -> Vec2 {
        unanswered("dxf::transform_anchor", NAN2)
    }

    pub(crate) fn scale_point(self, point: Vec2, scale: f64) -> Vec2 {
        unanswered("dxf::scale_point", NAN2)
    }

    pub(crate) fn scale_value(self, value: f64, scale: f64) -> f64 {
        unanswered("dxf::scale_value", f64::NAN)
    }

    pub(crate) fn collapsed_coordinate(self, source: Vec2, scaled: Vec2) -> bool {
        unanswered("dxf::collapsed_coordinate", true)
    }

    pub(crate) fn ellipse_support(self, center: Vec2, major: Vec2, ratio: f64) -> EllipseSupport {
        unanswered("dxf::ellipse_support", EllipseSupport::InvalidMajor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_takes_no_dxf_path() {
        let z = Vec2 { x: 0.0, y: 0.0 };
        assert!(NoDxf.point_bounds(&[z]).is_err_and(|e| e.reason.contains(NO_KERNEL)));
        assert!(!NoDxf.finite_degrees(0.0) && !NoDxf.axis_nonzero(z));
        assert!(NoDxf.collapsed_coordinate(z, z));
        assert_eq!(NoDxf.ellipse_support(z, z, 1.0), EllipseSupport::InvalidMajor);
        assert!(NoDxf.scale_value(1.0, 1.0).is_nan());
    }
}
