//! solidcore's placement maths ([`Affine`]): each the solidcore-ops call this crate's callers
//! made before the interface existed, its refusal's words kept whole.

use solidcore_ops::{affine as ops, prism};
use solidcore_record::{Loop2, Region2, Seg2, Vec2};
use solidcraft_kernel_api::{Affine, AffineRefused, AxisRefusal, LoopPlacement, Matrix, OffsetQuad, SignedArea};

use super::Solidcore;

/// solidcore's refusal, in its words.
fn refused(e: solidcore_ops::Error) -> AffineRefused {
    AffineRefused(e.to_string())
}

/// solidcore's refusal of an axis query, by the reason it states. Those queries refuse only with
/// these three reasons; any other refusal is the numbers' (not finite).
fn axis_refused(e: solidcore_ops::Error) -> AxisRefusal {
    match e {
        solidcore_ops::Error::Refused { reason: ops::REFUSED_ZERO_AXIS, .. } => AxisRefusal::ZeroAxis,
        solidcore_ops::Error::Refused { reason: ops::REFUSED_FLAT_MAP, .. } => AxisRefusal::FlatMap,
        _ => AxisRefusal::NotFinite,
    }
}

impl Affine for Solidcore {
    fn linear_determinant(&self, matrix: &Matrix) -> f64 {
        ops::linear_determinant(matrix)
    }

    fn directed_unit(&self, axis: [f64; 3]) -> Option<[f64; 3]> {
        ops::directed_unit(axis)
    }

    fn translated_point(&self, point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
        ops::translated_point(point, by)
    }

    fn compose_turn(&self, first: [f64; 3], radians: f64, world: [f64; 3], turn: f64) -> Option<([f64; 3], f64)> {
        ops::compose_turn(first, radians, world, turn)
    }

    fn translation(&self, by: [f64; 3]) -> Result<Matrix, AffineRefused> {
        ops::translation(by).map_err(refused)
    }

    fn rotation(&self, point: [f64; 3], axis: [f64; 3], angle: f64) -> Result<Matrix, AffineRefused> {
        ops::rotation(point, axis, angle).map_err(refused)
    }

    fn scaling(&self, center: [f64; 3], factor: f64) -> Result<Matrix, AffineRefused> {
        ops::scaling(center, factor).map_err(refused)
    }

    fn then(&self, first: &Matrix, second: &Matrix) -> Result<Matrix, AffineRefused> {
        ops::then(first, second).map_err(refused)
    }

    fn inverse(&self, matrix: &Matrix) -> Result<Matrix, AffineRefused> {
        ops::inverse(matrix).map_err(refused)
    }

    fn inverse_unchecked(&self, matrix: &Matrix) -> Result<Matrix, AffineRefused> {
        ops::inverse_unchecked(matrix).map_err(refused)
    }

    fn solve_banded(&self, size: usize, band: usize, rows: &[f64], right: &[f64], least_pivot: f64) -> Option<Vec<f64>> {
        solidcore_ops::spline::solve_banded(size, band, rows, right, least_pivot)
    }

    fn apply_point(&self, matrix: &Matrix, point: [f64; 3]) -> [f64; 3] {
        ops::apply_point(matrix, point)
    }

    fn translation_between(&self, from: [f64; 3], to: [f64; 3]) -> Result<Matrix, AffineRefused> {
        ops::translation_between(from, to).map_err(refused)
    }

    fn is_rigid(&self, matrix: &Matrix, axis_tol: f64, affine_tol: f64) -> bool {
        ops::is_rigid(matrix, axis_tol, affine_tol)
    }

    fn projection_motion(&self, seen: &Matrix, now: &Matrix, origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Option<([[f64; 2]; 2], [f64; 2])> {
        ops::projection_motion(seen, now, origin, x, y)
    }

    fn orthonormal_axes(&self, x: [f64; 3], y: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
        ops::orthonormal_axes(x, y).map_err(refused)
    }

    fn frame_axes(&self, d: [f64; 3], v: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
        ops::frame_axes(d, v).map_err(refused)
    }

    fn axis_squared_axes(&self, x: [f64; 3], y: [f64; 3], noise: f64) -> Option<[[f64; 3]; 2]> {
        ops::axis_squared_axes(x, y, noise)
    }

    fn signed_unit_angle(&self, normal: [f64; 3], start: [f64; 3], end: [f64; 3]) -> Result<f64, AffineRefused> {
        ops::signed_unit_angle(normal, start, end).map_err(refused)
    }

    fn line_in_frame(&self, frame: &Matrix, origin: [f64; 3], direction: [f64; 3]) -> Result<([f64; 3], [f64; 3]), AffineRefused> {
        ops::line_in_frame(frame, origin, direction).map_err(refused)
    }

    fn canonical_axis_direction(&self, direction: [f64; 3]) -> [f64; 3] {
        ops::canonical_axis_direction(direction)
    }

    fn unit_axis_direction(&self, direction: [f64; 3], min_length: f64) -> Option<[f64; 3]> {
        ops::unit_axis_direction(direction, min_length)
    }

    fn placed_axis(
        &self,
        definition_to_world: &Matrix,
        world_to_author: &Matrix,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<([f64; 3], [f64; 3]), AffineRefused> {
        ops::placed_axis(definition_to_world, world_to_author, origin, direction).map_err(refused)
    }

    fn distance_along(&self, origin: [f64; 3], direction: [f64; 3], point: [f64; 3]) -> f64 {
        ops::distance_along(origin, direction, point)
    }

    fn span_along(&self, min: [f64; 3], max: [f64; 3], origin: [f64; 3], direction: [f64; 3]) -> Result<[f64; 2], AffineRefused> {
        ops::span_along(min, max, origin, direction).map_err(refused)
    }

    fn pivot_displacement(&self, matrix: &Matrix, pivot: [f64; 3]) -> Result<[f64; 3], AffineRefused> {
        ops::pivot_displacement(matrix, pivot).map_err(refused)
    }

    fn same_sense(&self, direction: [f64; 3], like: [f64; 3]) -> Option<[f64; 3]> {
        ops::same_sense(direction, like)
    }

    fn turn_between(&self, from: [f64; 3], to: [f64; 3]) -> Option<([f64; 3], f64)> {
        ops::turn_between(from, to)
    }

    fn rect_of_aspect(&self, bl: [f64; 2], br: [f64; 2], top_left: Option<[f64; 2]>, aspect: f64) -> Option<[[f64; 2]; 4]> {
        ops::rect_of_aspect(bl, br, top_left, aspect)
    }

    fn plane_onto_line(&self, origin: [f64; 3], x: [f64; 3], y: [f64; 3], at: [f64; 3], dir: [f64; 3]) -> Option<([f64; 3], [[f64; 3]; 2])> {
        ops::plane_onto_line(origin, x, y, at, dir)
    }

    fn rectangle_corner(&self, a: [f64; 2], h: [f64; 2], centered: bool, square: bool, width: Option<f64>, height: Option<f64>) -> Option<[f64; 2]> {
        ops::rectangle_corner(a, h, centered, square, width, height)
    }

    fn rectangle_three_point_dimensions(&self, a: [f64; 2], b: [f64; 2], h: [f64; 2]) -> Option<(f64, f64)> {
        ops::rectangle_three_point_dimensions(a, b, h)
    }

    fn rectangle_three_point(&self, a: [f64; 2], b: [f64; 2], h: [f64; 2], square: bool) -> Option<[[f64; 2]; 4]> {
        ops::rectangle_three_point(a, b, h, square)
    }

    fn fit_aspect(&self, bl: [f64; 3], br: [f64; 3], tl: [f64; 3], aspect: f64) -> Option<(f64, bool)> {
        ops::fit_aspect(bl, br, tl, aspect)
    }

    fn offset_quad(&self, corners: [[f64; 3]; 4], lift: f64) -> Option<OffsetQuad> {
        ops::offset_quad(corners, lift)
    }

    fn parallelogram_point(&self, corner: [f64; 3], u: [f64; 3], v: [f64; 3], s: f64, t: f64) -> [f64; 3] {
        ops::parallelogram_point(corner, u, v, s, t)
    }

    fn chord_coordinates(&self, point: Vec2, leading_x: f64, trailing_x: f64) -> Result<Vec2, AffineRefused> {
        ops::chord_coordinates(point, leading_x, trailing_x).map_err(refused)
    }

    fn counterclockwise_sweep(&self, center: Vec2, start: Vec2, end: Vec2) -> Option<f64> {
        prism::counterclockwise_sweep(center, start, end)
    }

    fn cubic_contains(&self, source: &Seg2, piece: &Seg2) -> bool {
        prism::cubic_contains(source, piece)
    }

    fn loop_circle(&self, lp: &Loop2) -> Option<(Vec2, f64)> {
        prism::loop_circle(lp)
    }

    fn loop_holds(&self, lp: &Loop2, p: Vec2) -> Option<bool> {
        prism::loop_holds(lp, p)
    }

    fn loop_placement(&self, a: &Loop2, b: &Loop2, tol: f64) -> Option<LoopPlacement> {
        Some(match prism::loop_placement(a, b, tol)? {
            prism::LoopPlacement::Inside => LoopPlacement::Inside,
            prism::LoopPlacement::Outside => LoopPlacement::Outside,
            prism::LoopPlacement::Coincident => LoopPlacement::Coincident,
            prism::LoopPlacement::Crossing => LoopPlacement::Crossing,
        })
    }

    fn region_extent_along(&self, region: &Region2, d: Vec2, eps: f64) -> Option<(f64, f64)> {
        prism::region_extent_along(region, d, eps)
    }

    fn loop_signed_area(&self, lp: &Loop2) -> Result<SignedArea, AffineRefused> {
        prism::loop_area(lp).map(|a| SignedArea { value: a.value, bound: a.bound }).map_err(AffineRefused)
    }

    fn segment_point(&self, seg: &Seg2, t: f64) -> Vec2 {
        prism::segment_point(seg, t)
    }

    fn loop_crosses_itself(&self, lp: &Loop2, tol: f64) -> Option<bool> {
        prism::loop_crosses_itself(lp, tol)
    }

    fn points_along_segment(&self, a: Vec2, b: Vec2, points: &[Vec2], tol: f64) -> Vec<f64> {
        solidcore_ops::line_split::points_along_segment(a, b, points, tol)
    }

    fn opposed_segment_splits(&self, support: [Vec2; 2], mate: [Vec2; 2], existing: &[f64], tol: f64) -> Option<([Vec2; 2], [Option<f64>; 2])> {
        solidcore_ops::line_split::opposed_segment_splits(support, mate, existing, tol)
    }

    fn segment_distance(&self, seg: &Seg2, p: Vec2) -> Option<f64> {
        prism::segment_distance(seg, p)
    }

    fn segment_crossings(&self, a: &Seg2, b: &Seg2) -> Vec<Vec2> {
        prism::segment_crossings(a, b)
    }

    fn loop_distance(&self, a: &Loop2, b: &Loop2, tolerance: f64) -> Option<f64> {
        prism::loop_distance(a, b, tolerance)
    }

    fn same_circle(&self, a: (Vec2, f64), b: (Vec2, f64), tol: f64) -> bool {
        prism::same_circle(a, b, tol)
    }

    fn note_beside(&self, at: (Vec2, f64), height: f64) -> Vec2 {
        prism::note_beside(at, height)
    }

    fn extent_along(&self, min: [f64; 3], max: [f64; 3], placement: &Matrix, axis: [f64; 3]) -> Result<f64, AxisRefusal> {
        ops::extent_along(min, max, placement, axis).map_err(axis_refused)
    }

    fn along_own_axes(&self, placement: &Matrix, axis: [f64; 3]) -> Result<bool, AxisRefusal> {
        ops::along_own_axes(placement, axis).map_err(axis_refused)
    }

    fn square_plane_offset(&self, placement: &Matrix, origin: [f64; 3], normal: [f64; 3], axis: [f64; 3]) -> Result<Option<f64>, AxisRefusal> {
        ops::square_plane_offset(placement, origin, normal, axis).map_err(axis_refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_adapters_placement_maths_is_solidcores() {
        let turn = Solidcore.rotation([1.0, 2.0, 3.0], [0.0, 0.0, 2.0], 0.7).unwrap();
        assert_eq!(turn, ops::rotation([1.0, 2.0, 3.0], [0.0, 0.0, 2.0], 0.7).unwrap());
        let back = Solidcore.inverse(&turn).unwrap();
        assert_eq!(back, ops::inverse(&turn).unwrap());
        assert_eq!(Solidcore.then(&turn, &back).unwrap(), ops::then(&turn, &back).unwrap());
        assert_eq!(Solidcore.apply_point(&turn, [4.0, 5.0, 6.0]), ops::apply_point(&turn, [4.0, 5.0, 6.0]));
        assert!(Solidcore.is_rigid(&turn, 1e-6, 1e-12));
        assert_eq!(Solidcore.pivot_displacement(&turn, [1.0, 2.0, 3.0]).unwrap(), ops::pivot_displacement(&turn, [1.0, 2.0, 3.0]).unwrap());
        assert_eq!(Solidcore.distance_along([0.0; 3], [0.0, 0.0, 2.0], [1.0, 1.0, 3.0]), 6.0);
        assert_eq!(Solidcore.span_along([0.0; 3], [1.0, 2.0, 3.0], [0.0; 3], [0.0, 0.0, 1.0]).unwrap(), [0.0, 3.0]);
        let (c, s, e) = (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        assert_eq!(Solidcore.counterclockwise_sweep(c, s, e), prism::counterclockwise_sweep(c, s, e));
        // a refusal carries solidcore's words whole
        let words = ops::rotation([0.0; 3], [0.0; 3], 1.0).unwrap_err().to_string();
        assert_eq!(Solidcore.rotation([0.0; 3], [0.0; 3], 1.0), Err(AffineRefused(words)));
        let words = ops::chord_coordinates(Vec2::new(0.5, 0.0), 1.0, 1.0).unwrap_err().to_string();
        assert_eq!(Solidcore.chord_coordinates(Vec2::new(0.5, 0.0), 1.0, 1.0), Err(AffineRefused(words)));
        // a loop's exact area and a segment's point are solidcore's, its refusal in its words
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(0.0, 2.0)]);
        let area = prism::loop_area(&square).unwrap();
        assert_eq!(Solidcore.loop_signed_area(&square), Ok(SignedArea { value: area.value, bound: area.bound }));
        assert_eq!(Solidcore.loop_signed_area(&square).unwrap().sign(), Some(true));
        let bad = Loop2 { segs: vec![Seg2::Arc { center: c, radius: f64::NAN, start: 0.0, sweep: 1.0 }] };
        let words = prism::loop_area(&bad).unwrap_err().to_string();
        assert_eq!(Solidcore.loop_signed_area(&bad), Err(AffineRefused(words)));
        let arc = Seg2::Arc { center: c, radius: 2.0, start: 0.0, sweep: std::f64::consts::PI };
        assert_eq!(Solidcore.segment_point(&arc, 0.5), prism::segment_point(&arc, 0.5));
        let cubic = Seg2::Cubic { p0: c, p1: s, p2: e, p3: Vec2::new(1.0, 1.0) };
        assert_eq!(Solidcore.segment_point(&cubic, 0.25), prism::segment_point(&cubic, 0.25));
        // the axis queries' refusals keep their kinds
        let id = ops::translation([0.0; 3]).unwrap();
        let flat = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let (lo, hi) = ([0.0; 3], [1.0, 2.0, 3.0]);
        assert_eq!(Solidcore.extent_along(lo, hi, &id, [0.0, 0.0, 1.0]), Ok(ops::extent_along(lo, hi, &id, [0.0, 0.0, 1.0]).unwrap()));
        assert_eq!(Solidcore.extent_along(lo, hi, &id, [0.0; 3]), Err(AxisRefusal::ZeroAxis));
        assert_eq!(Solidcore.along_own_axes(&flat, [1.0, 0.0, 0.0]), Err(AxisRefusal::FlatMap));
        assert_eq!(Solidcore.extent_along([f64::NAN, 0.0, 0.0], hi, &id, [1.0, 0.0, 0.0]), Err(AxisRefusal::NotFinite));
        assert_eq!(
            Solidcore.square_plane_offset(&id, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]),
            Ok(ops::square_plane_offset(&id, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]).unwrap())
        );
    }

    #[test]
    fn the_adapters_segment_crossings_and_loop_distance_are_solidcores() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        assert_eq!(Solidcore.segment_crossings(&line((0.0, 0.0), (2.0, 2.0)), &line((0.0, 2.0), (2.0, 0.0))), vec![Vec2::new(1.0, 1.0)]);
        assert!(Solidcore.segment_crossings(&line((0.0, 0.0), (1.0, 0.0)), &line((0.0, 1.0), (1.0, 1.0))).is_empty());
        let square = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 1.0, 0.0), Vec2::new(x + 1.0, 1.0), Vec2::new(x, 1.0)]);
        let gap = Solidcore.loop_distance(&square(0.0), &square(3.0), 1e-9).unwrap();
        assert!((gap - 2.0).abs() < 1e-9, "{gap}");
        assert_eq!(Solidcore.loop_distance(&square(0.0), &square(3.0), 1e-9), prism::loop_distance(&square(0.0), &square(3.0), 1e-9));
        assert_eq!(Solidcore.loop_distance(&square(0.0), &square(3.0), 0.0), None);
    }

    #[test]
    fn the_adapters_unchecked_inverse_and_banded_solve_are_solidcores() {
        let m = Solidcore.translation([1.0, 2.0, 3.0]).unwrap();
        assert_eq!(Solidcore.inverse_unchecked(&m).unwrap(), solidcore_ops::affine::inverse_unchecked(&m).unwrap());
        assert_eq!(Solidcore.inverse_unchecked(&m).unwrap(), Solidcore.inverse(&m).unwrap());
        let rows = [0.0, 2.0, -1.0, -1.0, 2.0, -1.0, -1.0, 2.0, 0.0];
        let x = Solidcore.solve_banded(3, 1, &rows, &[1.0, 0.0, 1.0], 1e-14).unwrap();
        assert!(x.iter().all(|v| (v - 1.0).abs() < 1e-12), "{x:?}");
        assert_eq!(Solidcore.solve_banded(2, 1, &[0.0, 1.0, 1.0, 1.0, 1.0, 0.0], &[1.0, 1.0], 1e-14), None);
    }
}
