//! Geometric utilities, part 1: polygon and triangle measures, line / plane / circle /
//! sphere closest points and intersections, circles through points, best-fit point
//! and line, small fixed-size matrix helpers, directional derivatives and sorting
//! helpers.
//!
//! Upstream: `source/SMLib/src/SmGeomUtility.cpp`, `source/SMLib/inc/SmGeomUtility.h`.
//!
//! | Rust                                  | Upstream                                         |
//! |---------------------------------------|--------------------------------------------------|
//! | [`add_point`]                         | `sm_AddPoint` (static)                           |
//! | [`ClosestPoints`], [`ClosestPoints::add`] | `sm_AddClosestPoint` (static) and its arrays |
//! | [`polygon_area`]                      | `smgu_PolygonArea`                               |
//! | [`triangle_area_squared`]             | `smgu_TriangleAreaSquared`                       |
//! | [`triangle_decomposition`]            | `smgu_TriangleDecomposition`                     |
//! | [`parallelogram_cross_vectors`]       | `smgu_ParallelogramCrossVectors`                 |
//! | [`line_point_distance`]               | `smgu_LinePointDistance` (3d)                    |
//! | [`line_line_closest_point`]           | `smgu_LineLineClosestPoint`                      |
//! | [`line_plane_intersect`]              | `smgu_LinePlaneIntersect` (point + normal)       |
//! | [`line_plane_intersect_uv`]           | `smgu_LinePlaneIntersect` (point + two tangents) |
//! | [`line_closest_point`]                | `smgu_LineClosestPoint`                          |
//! | [`segment_point_distance`]            | `smgu_SegmentPointDistance`                      |
//! | [`segment_point_angle_deg_to_perp`]   | `smgu_SegmentPointAngleDegToPerp`                |
//! | [`circle_center_from_3_points`]       | `smgu_CircleCenterFrom3Points`                   |
//! | [`circle_from_3_points`], [`Circle3Points`] | `smgu_CircleFrom3Points`                   |
//! | [`circle_find_silhouette_points`] | `smgu_CircleFindSilhouettePoints` |
//! | [`cones_are_disjoint_perpen`]         | `smgu_ConesAreDisjointPerpen`                    |
//! | [`line_coplanar_circle_intersect`], [`line_coplanar_circle_intersect_distinct`] | `smgu_LineCoPlanarCircleIntersect` |
//! | [`line_coplanar_ellipse_touch`] | not upstream |
//! | [`circle_coplanar_circle_intersect`], [`circle_coplanar_circle_intersect_in_contact`], [`CircleCircle`] | `smgu_CircleCoPlanarCircleIntersect` |
//! | [`line_intersect_sphere`], [`LineSphere`] | `smgu_LineIntersectSphere`                   |
//! | [`intersect_three_planes`]            | `smgu_IntersectThreePlanes`                      |
//! | [`plane_evaluate_point`]              | `smgu_PlaneEvaluatePoint`                        |
//! | [`plane_drop_point`]                  | `smgu_PlaneDropPoint`                            |
//! | [`plane_point_distance`]              | `smgu_PlanePointDistance`                        |
//! | [`point_project_to_plane`]            | `smgu_PointProjectToPlane`                       |
//! | [`vector_project_to_plane`]           | `smgu_VectorProjectToPlane`                      |
//! | [`transform_point_to_start_plane`], [`StartPlanePoint`] | `smgu_TransformPointToStartPlane` |
//! | [`point_perspective_to_plane`]        | `smgu_PointPerspectiveToPlane`                   |
//! | [`vec_lin_comb_two_vectors`]          | `smgu_VecLinCombTwoVectors`                      |
//! | [`PointSetType`]                      | `SmPointSetType`                                 |
//! | [`best_fit_point_to_points`], [`BestFitPoint`] | `smgu_BestFitPointToPoints`             |
//! | [`best_fit_line_to_points`], [`BestFitLine`] | `smgu_BestFitLineToPoints` |
//! | [`vec_triple_product`]                | `smgu_VecTripleProduct`                          |
//! | [`copy_3x3`]                          | `smgu_3x3Copy`                                   |
//! | [`determinate_3x3`]                   | `smgu_3x3Determinate` (nine coefficients)        |
//! | [`determinant_3_vectors`]             | `smgu_Determinant3Vectors`                       |
//! | [`inverse_3x3`]                       | `smgu_3x3Inverse`                                |
//! | [`copy_4x4`]                          | `smgu_4x4Copy`                                   |
//! | [`determinate_4x4`]                   | `smgu_4x4Determinate`                            |
//! | [`solve_quadratic_eqn`]               | `smgu_SolveQuadraticEqn`                         |
//! | [`directional_derivs`]                | `smgu_DirectionalDerivs`                         |
//! | [`vol_directional_derivs`]            | `smgu_VolDirectionalDerivs`                      |
//! | [`is_dog_leg`]                        | `smgu_IsDogLeg` (`SmVector2d` points)            |
//! | [`add_sorted`]                        | `smgu_AddSorted`                                 |
//! | [`shell_sort_double_array`]           | `smgu_ShellSort_double_array`                    |
//! | [`double_less_than`]                  | `smgu_DoubleLessThan`                            |
//!
//! Deviations:
//! - Out-params and `SmStatus` become return values. `SM_ERR_INVALID_INPUT` (also from
//!   `ZERO_VEC_ER` and a failed `Unitize`) is [`SolidError::InvalidInput`]; `SM_ERR` is
//!   [`GeomFailure`](crate::error::geom::GeomFailure) with code 1001, `SM_ERR_WARNING` code 1023. Where upstream
//!   returns `FALSE` as a status (`smgu_CircleCenterFrom3Points` for coincident
//!   points; `FALSE` is not a valid `SmStatus` and is not `SM_SUCCESS`) the port returns
//!   [`GeomFailure`](crate::error::geom::GeomFailure) with code 0.
//! - Upstream fixed-size output arrays plus counts (`ULONG&` + `double[2]`, ...) become
//!   `Vec`s, `Option`s or enums holding exactly the values upstream sets.
//! - Statuses upstream ignores (`SE(...)` is a no-op in the release build, or the call
//!   is not checked) are ignored the same way: an ignored `Unitize` is
//!   [`Vec3::unitize_or_z`] (or the unchanged [`Vec2`]); an ignored `AngleBetween`
//!   failure yields its angle of `0`.
//! - `smgu_CircleFrom3Points` ignores the status of `CCWAngleBetween`; that call cannot
//!   fail (the projected vectors are checked against `100 * SM_EFF_ZERO_SQ` first), so
//!   the port propagates it with `?` instead of reading an uninitialised angle.
//! - `smgu_BestFitLineToPoints`' optional `SmMatrix* pOptM` (the `M(LinePt)` matrix,
//!   written only when the points are scattered) is [`BestFitLine::m`].
//! - `smgu_PolygonArea` with no points reads `sPoints[-1]` upstream; the port returns
//!   [`SolidError::InvalidInput`]. The derivative functions check the derivative array
//!   length and consumed index arithmetic (upstream reads out of bounds), returning
//!   `InvalidInput` for unrepresentable indices, and return only the directional
//!   derivatives upstream writes.
//! - `smgu_AddSorted` takes `Vec`s for `SmTArray`s; `sm_AddPoint`'s `ULONG&` count and
//!   `SmPoint3d[2]` array are a `Vec` of at most two points.
//! - [`circle_find_silhouette_points`] in perspective (`WR-11`) rotates
//!   `proj_eye_point - circle_center` as a vector about `circle_normal` and adds
//!   `circle_center`, returning `None` when `circle_normal` is degenerate; upstream
//!   negates `to_eye`, rotates a placement at `circle_center` about the global origin
//!   and scales by `circle_radius` without adding `circle_center`.
//! - [`best_fit_line_to_points`] takes the largest-eigenvalue eigenvector of a clone of
//!   the symmetric scatter matrix `M` (preserving [`BestFitLine::m`]), the least-squares
//!   line direction. Pinned v1.0.1 takes the largest eigenvector of `C = del I - M` built
//!   with un-negated off-diagonals, a perpendicular or skewed direction (`WR-10`).
//! - [`circle_coplanar_circle_intersect_in_contact`] takes two circles that overlap past
//!   touching (from outside each other or with one inside the other) by up to a contact
//!   tolerance of its own (read by [`within_contact_tol`]), apart from the near-miss band
//!   `tolerance`, as tangent (WR-787, #15429). Upstream's band for an overlap is
//!   `SM_EFF_ZERO · (1 + r1 + r2)` alone, which [`circle_coplanar_circle_intersect`]
//!   keeps (contact tolerance zero), and an overlap δ above it gives two crossings
//!   `2√(2δ r1 r2 / (r1 ± r2))` apart, far beyond δ, while the circles stay within δ of
//!   each other between them. Nested circles
//!   that stay within the contact tolerance of each other all round keep their crossings:
//!   they touch along no single point.
//!   In both functions the tangent point is on the side the smaller of the two overlaps
//!   names. Upstream takes the inside formula whenever the centres are nearer than the
//!   radii's sum by more than `SM_EFF_ZERO · (1 + |c1|)`, so circles overlapping from
//!   outside by between that and its band `SM_EFF_ZERO · (1 + r1 + r2)` got a tangent
//!   point off by the smaller radius.
//! - [`line_coplanar_circle_intersect_distinct`] takes a line that overlaps the circle past
//!   touching by up to its contact tolerance as tangent too (WR-787, #14599): upstream
//!   merges the two crossings `2√(2rδ)` apart only when they are closer than its band, so
//!   a line a hair inside a large circle crossed it twice. A circle that lies within the
//!   contact tolerance of the line all round keeps its crossings.
//! - `SM_ASSERT*` and `SM_DEBUG_CODE` blocks are not compiled upstream (release build)
//!   and are not ported.

use crate::error::geom::GeomFailure;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::matrix::Matrix;
use crate::geom::polynomial::{solve_quadratic, Roots};
use crate::geom::tol::{are_same_to_tol, is_zero, within_contact_tol};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{acos as sm_acos, sqrt as sm_sqrt, Point3, Vec3};
use crate::math::det;
use crate::math::{rad_to_deg, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};

/// `ANALYTIC_TOL_SCALE` (`SmConfig.h`).
const ANALYTIC_TOL_SCALE: f64 = 100.0;

fn invalid(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::InvalidInput { operation, reason }
}

/// `ZERO_VEC_ER(vec)`: `SM_ERR_INVALID_INPUT` unless `|vec|^2 >= SM_EFF_ZERO_SQ`
/// (so also for NaN).
fn zero_vec_er(v: Vec3, operation: &'static str) -> Result<()> {
    if v.length_squared() >= EFF_ZERO_SQ {
        Ok(())
    } else {
        Err(invalid(operation, "zero-length vector"))
    }
}

// ---- static helpers ------------------------------------------------------------------

/// Adds `pnt` to `points` (at most two distinct points) unless a point closer than
/// `tol` is already there (`sm_AddPoint`, a helper of `smgu_SegmentSegmentIntersect`).
///
/// Errors: `SM_ERR` (code 1001) when `pnt` is new and `points` already holds two (or
/// more) points; `points` is then unchanged.
pub fn add_point(points: &mut Vec<Point3>, tol: f64, pnt: Point3) -> Result<()> {
    let tol2 = tol * tol;
    for p in points.iter() {
        if pnt.distance_squared(*p) < tol2 {
            return Ok(());
        }
    }
    if points.len() > 1 {
        return Err(SolidError::geom(
            "geom::geom_utility::p1::add_point",
            GeomFailure::PointSetFull {
                points: points.len(),
            },
        ));
    }
    points.push(pnt);
    Ok(())
}

/// Up to two closest-approach candidates, ordered by distance (the arrays of
/// `smgu_SegmentSegmentClosestPoint` maintained by `sm_AddClosestPoint`).
///
/// Only the first `count` slots are meaningful.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClosestPoints {
    /// Number of candidates, 0 to 2 (`rlNumClosestPoints`).
    pub count: usize,
    /// Parameters on the first segment (`adParamSeg1`).
    pub params1: [f64; 2],
    /// Parameters on the second segment (`adParamSeg2`).
    pub params2: [f64; 2],
    /// Distances (`adDistances`).
    pub distances: [f64; 2],
}

impl ClosestPoints {
    fn set(&mut self, slot: usize, dist: f64, param1: f64, param2: f64) {
        if let (Some(a), Some(b), Some(d)) = (
            self.params1.get_mut(slot),
            self.params2.get_mut(slot),
            self.distances.get_mut(slot),
        ) {
            *a = param1;
            *b = param2;
            *d = dist;
        }
    }

    /// Merges the candidate `(dist, param1, param2)` into the list: candidates more
    /// than `tolerance` worse than the current worst are skipped, one more than
    /// `tolerance` better than the best replaces the list, others fill or shift the
    /// two slots (`sm_AddClosestPoint`).
    pub fn add(&mut self, dist: f64, param1: f64, param2: f64, tolerance: f64) {
        if self.count == 0 {
            self.set(0, dist, param1, param2);
            self.count = 1;
            return;
        }
        let last = self
            .distances
            .get(self.count - 1)
            .copied()
            .unwrap_or(f64::NAN);
        if dist > last + tolerance {
            return; // Too big of a distance skip it
        }

        if dist >= last {
            // Just off the end either skip it or add to second slot.
            if self.count == 1 {
                self.set(1, dist, param1, param2);
                self.count += 1;
            }
            return;
        }

        // Must be TRUE if (dDist < adDistances[rlNumClosestPoints-1])
        let [first, _] = self.distances;
        if dist < first - tolerance {
            // Totally new one
            self.set(0, dist, param1, param2);
            self.count = 1;
            return;
        }

        if dist > first {
            // Must fall between 0 and 1
            self.set(1, dist, param1, param2);
            self.count = 2;
            return;
        }

        // Final case is where we make 2 from 1
        self.count = 2;
        let [p1, _] = self.params1;
        let [p2, _] = self.params2;
        self.set(1, first, p1, p2);
        self.set(0, dist, param1, param2);
    }
}

// ---- polygons and triangles ----------------------------------------------------------

/// Signed area of the closed polygon `points` projected to the plane with unit normal
/// `unit_normal` (`smgu_PolygonArea`); a non-unit normal scales the result.
///
/// Errors: `InvalidInput` for an empty point list (upstream reads `sPoints[-1]`).
pub fn polygon_area(points: &[Point3], unit_normal: Vec3) -> Result<f64> {
    let Some(&first_last) = points.last() else {
        return Err(invalid("geom::geom_utility::p1::polygon_area", "no points"));
    };
    let mut last = first_last;
    let mut total_area = 0.0;
    for &curr in points {
        let cross = last.cross(curr);
        total_area += cross.dot(unit_normal);
        last = curr;
    }
    total_area /= 2.0;
    Ok(total_area)
}

/// A line prepared for repeated watertight triangle intersections. Its dominant direction
/// becomes the depth axis, with the other axes sheared into the plane across the line.
pub struct TriangleRay {
    o: Vec3,
    k: [usize; 3],
    s: [f64; 3],
}

impl TriangleRay {
    /// `None` for a direction that is zero or not finite.
    #[must_use]
    pub fn new(o: Point3, dir: Vec3) -> Option<Self> {
        let a = [dir.x.abs(), dir.y.abs(), dir.z.abs()];
        let kz = if a[0] >= a[1] && a[0] >= a[2] {
            0
        } else if a[1] >= a[2] {
            1
        } else {
            2
        };
        let dz = dir.component(kz);
        if !(dz.is_finite() && dz != 0.0) {
            return None;
        }
        let (mut kx, mut ky) = ((kz + 1) % 3, (kz + 2) % 3);
        if dz < 0.0 {
            std::mem::swap(&mut kx, &mut ky);
        }
        Some(Self {
            o,
            k: [kx, ky, kz],
            s: [dir.component(kx) / dz, dir.component(ky) / dz, 1.0 / dz],
        })
    }

    /// A vertex in the ray's frame: (x, y) across the ray, z scaled along it.
    fn frame(&self, p: Vec3) -> (f64, f64, f64) {
        let q = p - self.o;
        let z = q.component(self.k[2]);
        (
            q.component(self.k[0]) - self.s[0] * z,
            q.component(self.k[1]) - self.s[1] * z,
            self.s[2] * z,
        )
    }

    /// Signed line parameter of the hit, including shared edges. A degenerate or missed triangle has no hit.
    #[must_use]
    pub fn hit(&self, [pa, pb, pc]: [Point3; 3]) -> Option<f64> {
        let ((ax, ay, az), (bx, by, bz), (cx, cy, cz)) =
            (self.frame(pa), self.frame(pb), self.frame(pc));
        let u = cx * by - cy * bx;
        let v = ax * cy - ay * cx;
        let w = bx * ay - by * ax;
        if (u < 0.0 || v < 0.0 || w < 0.0) && (u > 0.0 || v > 0.0 || w > 0.0) {
            return None;
        }
        let det = u + v + w;
        if det == 0.0 {
            return None;
        }
        let t = (u * az + v * bz + w * cz) / det;
        t.is_finite().then_some(t)
    }
}

/// Squared area of the triangle `p0 p1 p2` (`smgu_TriangleAreaSquared`).
#[must_use]
pub fn triangle_area_squared(p0: Point3, p1: Point3, p2: Point3) -> f64 {
    let ay_bz = (p1.y - p0.y) * (p2.z - p0.z);
    let az_bx = (p1.z - p0.z) * (p2.x - p0.x);
    let ax_by = (p1.x - p0.x) * (p2.y - p0.y);

    let az_by = (p1.z - p0.z) * (p2.y - p0.y);
    let ax_bz = (p1.x - p0.x) * (p2.z - p0.z);
    let ay_bx = (p1.y - p0.y) * (p2.x - p0.x);

    ((ay_bz - az_by) * (ay_bz - az_by)
        + (az_bx - ax_bz) * (az_bx - ax_bz)
        + (ax_by - ay_bx) * (ax_by - ay_bx))
        / 4.0
}

/// The apex of a triangle with the given base and leg lengths, as
/// `(distance along the base from the left vertex, height above the base)`
/// (`smgu_TriangleDecomposition`).
///
/// Errors: `InvalidInput` when the base is zero, the legs are too short to reach
/// (`left + right < base + SM_EFF_ZERO * (1 + base)`), or the foot of the apex is
/// beyond the right leg.
pub fn triangle_decomposition(
    base_length: f64,
    left_leg_length: f64,
    right_leg_length: f64,
) -> Result<(f64, f64)> {
    const OP: &str = "geom::geom_utility::p1::triangle_decomposition";
    if is_zero(base_length) {
        return Err(invalid(OP, "zero base length"));
    }

    if left_leg_length + right_leg_length < base_length + (EFF_ZERO * (1.0 + base_length)) {
        return Err(invalid(OP, "legs shorter than the base"));
    }

    let q = (left_leg_length * left_leg_length
        - right_leg_length * right_leg_length
        - base_length * base_length)
        / (-2.0 * base_length);

    if q.abs() > right_leg_length {
        return Err(invalid(OP, "apex foot beyond the right leg"));
    }

    let height = sm_sqrt(right_leg_length * right_leg_length - q * q);
    let along = base_length - q;
    Ok((along, height))
}

/// The diagonals `(lower-left to upper-right, lower-right to upper-left)` of the
/// parallelogram with side directions `base` and `side` whose opposite sides are
/// `top_to_bottom` and `between_sides` apart (`smgu_ParallelogramCrossVectors`).
///
/// Errors: `InvalidInput` when `base` or `side` has zero length.
pub fn parallelogram_cross_vectors(
    base: Vec3,
    side: Vec3,
    distance_top_to_bottom: f64,
    distance_between_sides: f64,
) -> Result<(Vec3, Vec3)> {
    let base = base.unitize()?;
    let side = side.unitize()?;
    let angle = base.angle_between(side)?;
    let sine_angle = det::sin(angle);
    let leng_side = distance_top_to_bottom / sine_angle;
    let leng_bot = distance_between_sides / sine_angle;
    let low_left_to_up_right = base * leng_bot + side * leng_side;
    let low_right_to_up_left = side * leng_side - base * leng_bot;
    Ok((low_left_to_up_right, low_right_to_up_left))
}

// ---- lines ---------------------------------------------------------------------------

/// Distance from `test_point` to the infinite line `line_pnt + t * line_vec`, and the
/// parameter `t` of the closest line point (`0` for a degenerate line)
/// (`smgu_LinePointDistance`, 3d).
#[must_use]
pub fn line_point_distance(line_pnt: Point3, line_vec: Vec3, test_point: Point3) -> (f64, f64) {
    let line_vec_length_squared = line_vec.length_squared();
    let param = if line_vec_length_squared < EFF_ZERO_SQ {
        // Just return the 'beginning' of the degenerate line.
        0.0
    } else {
        (test_point - line_pnt).dot(line_vec) / line_vec_length_squared
    };

    let pnt = line_pnt + param * line_vec;
    let distance = pnt.distance(test_point);
    (distance, param)
}

/// Parameters `(t1, t2)` of the closest points of two infinite lines
/// `pnt_i + t_i * vec_i` (`smgu_LineLineClosestPoint`).
///
/// Errors: `SM_ERR` (1001) for a zero-length vector, parallel lines, or when a
/// line/plane intersection fails.
pub fn line_line_closest_point(
    line_pnt1: Point3,
    line_vec1: Vec3,
    line_pnt2: Point3,
    line_vec2: Vec3,
) -> Result<(f64, f64)> {
    const OP: &str = "geom::geom_utility::p1::line_line_closest_point";
    // err - zero length vectors
    if line_vec1.length_squared() < EFF_ZERO_SQ || line_vec2.length_squared() < EFF_ZERO_SQ {
        let length = line_vec1.length().min(line_vec2.length());
        return Err(SolidError::geom(OP, GeomFailure::ZeroDirection { length }));
    }

    // error - parallel or coincident lines
    let cross = line_vec1.cross(line_vec2);
    if cross.length_squared() < EFF_ZERO_SQ {
        let measure = cross.length_squared();
        return Err(SolidError::geom(OP, GeomFailure::Parallel { measure }));
    }

    // get minimum distance vector direction
    let cross = cross.unitize()?;

    // get vectors perp to line and minDistance vector
    let plane_v1 = cross.cross(line_vec1).unitize()?;
    let plane_v2 = cross.cross(line_vec2).unitize()?;

    let t1 = line_plane_intersect(line_pnt1, line_vec1, line_pnt2, plane_v2)
        .map_err(SolidError::geom_call(OP))?;
    let t2 = line_plane_intersect(line_pnt2, line_vec2, line_pnt1, plane_v1)
        .map_err(SolidError::geom_call(OP))?;
    Ok((t1, t2))
}

/// Parameter of the intersection of the line `line_pnt + t * line_vec` with the plane
/// through `plane_pnt` with normal `plane_norm` (`smgu_LinePlaneIntersect`).
///
/// Errors: `InvalidInput` for a zero-length vector; `SM_ERR` (1001) when the line is
/// parallel to the plane.
pub fn line_plane_intersect(
    line_pnt: Point3,
    line_vec: Vec3,
    plane_pnt: Point3,
    plane_norm: Vec3,
) -> Result<f64> {
    const OP: &str = "geom::geom_utility::p1::line_plane_intersect";
    zero_vec_er(line_vec, OP)?;
    zero_vec_er(plane_norm, OP)?;

    let plane_eq_d = -plane_norm.dot(plane_pnt);
    let tol = EFF_ZERO * line_vec.max_dimension() + EFF_ZERO_SQ;
    let denom = line_vec.dot(plane_norm);
    line_plane_parameter_from_offset(denom, tol, || plane_eq_d + line_pnt.dot(plane_norm))
        .ok_or_else(|| SolidError::geom(OP, GeomFailure::Parallel { measure: denom }))
}

/// The signed parameter where a line meets the plane through the given point.
/// `min_abs_dot` is the caller's positive cutoff on the absolute dot product of the
/// line direction and plane normal. Below that cutoff the line is considered parallel.
/// The offset is measured from the plane's point before projecting, preserving small
/// offsets when both points are far from the world origin. Returns no parameter for
/// invalid inputs or non-finite results.
#[must_use]
pub fn line_plane_parameter(
    line_pnt: Point3,
    line_vec: Vec3,
    plane_pnt: Point3,
    plane_norm: Vec3,
    min_abs_dot: f64,
) -> Option<f64> {
    let denom = line_vec.dot(plane_norm);
    if !(min_abs_dot.is_finite() && min_abs_dot > 0.0 && denom.is_finite()) {
        return None;
    }
    line_plane_parameter_from_offset(denom, min_abs_dot, || {
        line_pnt.distance_along(plane_pnt, plane_norm)
    })
    .filter(|parameter| parameter.is_finite())
}

fn line_plane_parameter_from_offset(
    denom: f64,
    min_abs_dot: f64,
    offset: impl FnOnce() -> f64,
) -> Option<f64> {
    if denom.abs() < min_abs_dot {
        return None;
    }
    Some(-offset() / denom)
}

/// Line parameters kept by the closed half-space on the non-positive side of the plane.
/// The caller sets the minimum absolute dot product to treat a line as non-parallel.
/// An intercept beyond a representable parameter is kept as a signed unbounded end.
/// Returns `None` when no finite parameter lies in the half-space or the input is invalid.
#[must_use]
pub fn line_halfspace_interval(
    line_pnt: Point3,
    line_vec: Vec3,
    plane_pnt: Point3,
    plane_norm: Vec3,
    min_abs_dot: f64,
) -> Option<(f64, f64)> {
    let finite = |v: Vec3| v.to_array().into_iter().all(f64::is_finite);
    let denom = line_vec.dot(plane_norm);
    if !(min_abs_dot.is_finite()
        && min_abs_dot > 0.0
        && denom.is_finite()
        && [line_pnt, line_vec, plane_pnt, plane_norm]
            .into_iter()
            .all(finite))
    {
        return None;
    }
    let offset = line_pnt.distance_along(plane_pnt, plane_norm);
    if offset.is_nan() {
        return None;
    }
    let full = (f64::NEG_INFINITY, f64::INFINITY);
    let Some(t) = line_plane_parameter_from_offset(denom, min_abs_dot, || offset) else {
        return (offset <= 0.0).then_some(full);
    };
    let (near, far) = if denom > 0.0 {
        (full.0, t)
    } else {
        (t, full.1)
    };
    (near < full.1 && far > full.0).then_some((near, far))
}

/// A point at a signed parameter along a line, `origin + parameter * direction`.
#[must_use]
pub fn line_point_at(origin: Point3, direction: Vec3, parameter: f64) -> Point3 {
    origin + direction * parameter
}

/// Intersection of the line `line_pt + t * line_vec` with the plane
/// `plane_pt + u * plane_su + v * plane_sv`, as `(t, u, v)` by Cramer's rule
/// (`smgu_LinePlaneIntersect` with plane derivatives).
///
/// Errors: `InvalidInput` for a zero-length vector or parallel `su`, `sv`; `SM_ERR`
/// (1001) when the line is parallel to the plane.
pub fn line_plane_intersect_uv(
    line_pt: Point3,
    line_vec: Vec3,
    plane_pt: Point3,
    plane_su: Vec3,
    plane_sv: Vec3,
) -> Result<(f64, f64, f64)> {
    const OP: &str = "geom::geom_utility::p1::line_plane_intersect_uv";
    zero_vec_er(line_vec, OP)?;
    zero_vec_er(plane_su, OP)?;
    zero_vec_er(plane_sv, OP)?;

    let norm = plane_su.cross(plane_sv);
    zero_vec_er(norm, OP)?;

    let tol = EFF_ZERO * line_vec.max_dimension() + EFF_ZERO_SQ;

    let diff = line_pt - plane_pt;

    let denom = line_vec.dot(norm);

    if denom.abs() < tol {
        return Err(SolidError::geom(
            OP,
            GeomFailure::Parallel { measure: denom },
        )); // Parallel case
    }

    // Cramer's rule:
    let numer_u = diff.cross(plane_sv).dot(line_vec);
    let numer_v = plane_su.cross(diff).dot(line_vec);
    let numer_t = -norm.dot(diff);

    Ok((numer_t / denom, numer_u / denom, numer_v / denom))
}

/// The finite point where a line meets the plane given by its origin and axes.
#[must_use]
pub fn line_plane_point(
    origin: Point3,
    direction: Vec3,
    plane_origin: Point3,
    plane_x: Vec3,
    plane_y: Vec3,
) -> Option<Point3> {
    let (t, _, _) =
        line_plane_intersect_uv(origin, direction, plane_origin, plane_x, plane_y).ok()?;
    let point = origin + direction * t;
    point
        .to_array()
        .into_iter()
        .all(f64::is_finite)
        .then_some(point)
}

/// Parameter of the point of the line `line_pnt + t * line_vec` closest to
/// `test_point` (`0` for a degenerate line) (`smgu_LineClosestPoint`).
#[must_use]
pub fn line_closest_point(line_pnt: Point3, line_vec: Vec3, test_point: Point3) -> f64 {
    let vec_to_pt = test_point - line_pnt;
    let line_vec_length_squared = line_vec.length_squared();

    if line_vec_length_squared < EFF_ZERO_SQ {
        // Just return the 'beginning' of the degenerate line.
        0.0
    } else {
        vec_to_pt.dot(line_vec) / line_vec_length_squared
    }
}

/// Distance from `test_point` to the segment `line_start`..`line_end` and the
/// segment parameter in `[0, 1]` of the closest point (`smgu_SegmentPointDistance`).
#[must_use]
pub fn segment_point_distance(
    line_start: Point3,
    line_end: Point3,
    test_point: Point3,
) -> (f64, f64) {
    let line_vec = line_end - line_start;

    let mut param = line_closest_point(line_start, line_vec, test_point);

    // clip to specified endPoints
    param = param.clamp(0.0, 1.0); // same as the two upstream ifs, NaN included

    let found_pnt = line_start + param * line_vec;
    let distance = found_pnt.distance(test_point);
    (distance, param)
}

/// How far, in degrees, the gap from the segment `line_start`..`line_end` to
/// `test_point` is from perpendicular to the segment, and the segment parameter of
/// the closest point (`smgu_SegmentPointAngleDegToPerp`).
///
/// The angle is `0` when the point projects inside the segment (the parameter is
/// then not clamped), lies on the segment, or the angle cannot be computed.
#[must_use]
pub fn segment_point_angle_deg_to_perp(
    line_start: Point3,
    line_end: Point3,
    test_point: Point3,
) -> (f64, f64) {
    let line_vec = line_end - line_start;
    let param = line_closest_point(line_start, line_vec, test_point);
    let clip_ext = Extent1d::from_min_max(0.0, 1.0);
    if clip_ext.contains_value(param, 0.0) {
        return (0.0, param);
    }

    let param = clip_ext.clamp_value(param);
    let seg_cl_pnt = line_start + line_vec * param;
    let vec_to_pnt = test_point - seg_cl_pnt;

    // when targetPoint is on Segment - return angle = 0.0
    if vec_to_pnt.length_squared() < EFF_ZERO_SQ {
        return (0.0, param);
    }

    // get Gap/Segment angle (0 to Pi)
    let Ok(ang) = vec_to_pnt.angle_between(line_vec) else {
        return (0.0, param); // point is on the line
    };

    // get Angle from perpendicular in degrees
    ((ang * 180.0 / PI - 90.0).abs(), param)
}

// ---- circles -------------------------------------------------------------------------

/// Center of the 2D circle through three points (`smgu_CircleCenterFrom3Points`).
///
/// Errors: [`GeomFailure`](crate::error::geom::GeomFailure) with code 0 (upstream returns `FALSE`) when two
/// points are within `SM_EFF_ZERO_SQRT * (1 + |A| + |C|)` of each other; `SM_ERR`
/// (1001) when the points are (nearly) collinear.
pub fn circle_center_from_3_points(a: Point2, b: Point2, c: Point2) -> Result<Point2> {
    const OP: &str = "geom::geom_utility::p1::circle_center_from_3_points";
    let tol = EFF_ZERO_SQRT * (1.0 + a.max_dimension() + c.max_dimension());
    let tol2 = tol * tol;
    let not_ok = || SolidError::geom(OP, GeomFailure::CoincidentPoints);
    // Do some checks for coincident points and colinear points
    if a.distance_squared(b) < tol2 || b.distance_squared(c) < tol2 || a.distance_squared(c) < tol2
    {
        return Err(not_ok());
    }
    let vec = Vec3::from(c - a);

    // Upstream calls the 3d smgu_LinePointDistance (points converted with z = 0).
    let (dist_to_line, _) = line_point_distance(Vec3::from(a), vec, Vec3::from(b));
    if dist_to_line < 2.0 * EFF_ZERO * a.distance_squared(c) {
        // Radius would be bigger than 1 / SM_EFF_ZERO.
        return Err(SolidError::geom(
            OP,
            GeomFailure::CollinearPoints {
                measure: dist_to_line,
            },
        ));
    }

    // Set up the 2x2 as described.
    let a00 = 2.0 * (a.x - b.x);
    let a01 = 2.0 * (a.y - b.y);
    let a10 = 2.0 * (b.x - c.x);
    let a11 = 2.0 * (b.y - c.y);

    let b0 = a.dot(a) - b.dot(b);
    let b1 = b.dot(b) - c.dot(c);

    let determ = a00 * a11 - a10 * a01; // Cramer's rule
    let numer0 = b0 * a11 - b1 * a01;
    let numer1 = a00 * b1 - a10 * b0;

    if determ.abs() < numer0.abs() * EFF_ZERO || determ.abs() < numer1.abs() * EFF_ZERO {
        return Err(SolidError::geom(
            OP,
            GeomFailure::CollinearPoints { measure: determ },
        ));
    }

    Ok(Point2::new(numer0 / determ, numer1 / determ))
}

/// A circular arc through three points (outputs of `smgu_CircleFrom3Points`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Circle3Points {
    /// Center point (`rCenter`).
    pub center: Point3,
    /// Unit X axis, from the center towards the start point (`rXAxis`).
    pub x_axis: Vec3,
    /// Unit Y axis, counter-clockwise from the X axis (`rYAxis`).
    pub y_axis: Vec3,
    /// Arc domain in degrees, `[0, angle]` (`rAnalDomain`).
    pub domain: Extent1d,
    /// Radius (`dRadius`).
    pub radius: f64,
}

/// The circle through `start`, `mid` and `end`, with the arc domain from `start` to
/// `end` in degrees (or `[0, 360]` when `closed`) (`smgu_CircleFrom3Points`). With
/// `dimension == 2` the `z` coordinates are taken as `0`.
///
/// Errors: `SM_ERR` (1001) when `dimension` is not 2 or 3; the status of
/// `SmMatrix::SolveLinearSystem` for collinear points (`SM_ERR_WARNING` (1023) for a
/// near-singular system, which upstream also returns).
pub fn circle_from_3_points(
    start: Point3,
    mid: Point3,
    end: Point3,
    dimension: u64,
    closed: bool,
) -> Result<Circle3Points> {
    const OP: &str = "geom::geom_utility::p1::circle_from_3_points";
    if !(2..=3).contains(&dimension) {
        return Err(SolidError::geom(
            OP,
            GeomFailure::BadDimension { dimension },
        ));
    }

    let mut sp = start;
    let mut mp = mid;
    let mut ep = end;

    // When working in 2D set all Z values = 0.0
    if dimension == 2 {
        sp.z = 0.0;
        mp.z = 0.0;
        ep.z = 0.0;
    }

    // Plane data
    let p0 = (sp + mp) / 2.0;
    let n0 = mp - sp;
    let p1 = (mp + ep) / 2.0;
    let n1 = ep - mp;
    let p2 = (ep + sp) / 2.0;
    let n2 = n0.cross(n1);

    let a = Matrix::from_row_major(
        3,
        3,
        vec![n0.x, n0.y, n0.z, n1.x, n1.y, n1.z, n2.x, n2.y, n2.z],
    )?;
    let b = [p0.dot(n0), p1.dot(n1), p2.dot(n2)];

    // solve for Center Point
    let sol = a.solve_linear_system(&b)?;
    if sol.near_singular {
        return Err(SolidError::geom(OP, GeomFailure::NearlySingular));
    }
    let [x0, x1, x2] =
        <[f64; 3]>::try_from(sol.x.as_slice()).map_err(|_| invalid(OP, "linear solution size"))?;

    let n2 = n2.unitize_or_z();

    let center = Point3::new(x0, x1, x2);
    let mut x_axis = sp - center;
    let y_axis = n2.cross(x_axis);
    let radius = x_axis.length();
    x_axis /= radius;
    let y_axis = y_axis.unitize_or_z();

    // get CCW angle from XAxis to (PE-CP) about sN2
    let mut ccw_angle = if closed {
        360.0
    } else {
        n2.ccw_angle_between(x_axis, ep - center)? * (180.0 / PI)
    };
    if ccw_angle < 0.0 {
        ccw_angle += 360.0;
    }

    Ok(Circle3Points {
        center,
        x_axis,
        y_axis,
        domain: Extent1d::from_raw(0.0, ccw_angle),
        radius,
    })
}

/// The two silhouette points of a circle seen from an eye point (`perspective`) or
/// along a view direction, or `None` when there are none
/// (`smgu_CircleFindSilhouettePoints`).
///
/// In perspective, projects `eye_point_or_vector` onto the circle's plane, rotates the
/// unit direction `proj_eye_point - circle_center` as a pure vector by
/// `±acos(circle_radius / length)` about `circle_normal` and returns
/// `circle_center + dir * circle_radius` (or `None` when `circle_normal` is degenerate,
/// `circle_radius` is negative or non-finite, or the projected eye lies inside
/// `circle_radius + SM_EFF_ZERO`), `WR-11`.
pub fn circle_find_silhouette_points(
    circle_center: Point3,
    circle_normal: Vec3,
    circle_radius: f64,
    perspective: bool,
    eye_point_or_vector: Vec3,
) -> Result<Option<(Point3, Point3)>> {
    if perspective {
        let norm_sq = circle_normal.length_squared();
        if !norm_sq.is_finite() || norm_sq < EFF_ZERO_SQ {
            return Ok(None);
        }
        if !circle_radius.is_finite() || circle_radius < 0.0 {
            return Ok(None);
        }
        let proj_eye_point =
            point_project_to_plane(eye_point_or_vector, circle_center, circle_normal);
        let toward_eye = proj_eye_point - circle_center;
        let length = toward_eye.length();
        if !length.is_finite() || length < circle_radius + EFF_ZERO {
            return Ok(None);
        }
        let toward_eye = toward_eye.unitize_or_z();

        let angle_rad = sm_acos(circle_radius / length);
        let mut a2p = Axis2Placement::IDENTITY;
        a2p.rotate_about_axis(angle_rad, circle_normal);
        let to_p1 = a2p.transform_vector(toward_eye);
        a2p = Axis2Placement::IDENTITY;
        a2p.rotate_about_axis(-angle_rad, circle_normal);
        let to_p2 = a2p.transform_vector(toward_eye);

        return Ok(Some((
            circle_center + to_p1 * circle_radius,
            circle_center + to_p2 * circle_radius,
        )));
    }

    // Handle parallel projection.

    let orth_vector = circle_normal.cross(eye_point_or_vector);
    if orth_vector.length_squared() < EFF_ZERO_SQ {
        return Ok(None);
    }
    let orth_vector = orth_vector.unitize_or_z();

    Ok(Some((
        circle_center + orth_vector * circle_radius,
        circle_center - orth_vector * circle_radius,
    )))
}

/// True when two cones (axis, half angle in radians) are perpendicularly disjoint:
/// `|angle(axis1, axis2) - PI/2| > ang1 + ang2 + SM_EFF_ZERO_SQRT`
/// (`smgu_ConesAreDisjointPerpen`).
#[must_use]
pub fn cones_are_disjoint_perpen(
    cone1_vec: Vec3,
    cone1_ang_rad: f64,
    cone2_vec: Vec3,
    cone2_ang_rad: f64,
) -> bool {
    let angle = cone1_vec.angle_between(cone2_vec).unwrap_or(0.0);
    // Use angle which is less than 90 degrees.
    let angle = (angle - PI / 2.0).abs();
    angle > cone1_ang_rad + cone2_ang_rad + EFF_ZERO_SQRT
}

/// Line parameters of the intersections of a line, projected into the circle's plane,
/// with the circle (`smgu_LineCoPlanarCircleIntersect`): none, one (tangent or a miss
/// within `tolerance`) or two.
///
/// Errors: `SM_ERR` (1001) when the projected line vector is shorter than
/// `SM_EFF_ZERO * radius`.
pub fn line_coplanar_circle_intersect(
    line_pnt: Point3,
    line_vec: Vec3,
    circle_center: Point3,
    circle_normal: Vec3,
    circle_radius: f64,
    tolerance: f64,
) -> Result<Vec<f64>> {
    line_coplanar_circle_intersect_distinct(
        line_pnt,
        line_vec,
        circle_center,
        circle_normal,
        circle_radius,
        tolerance,
        tolerance,
        0.0,
    )
}

/// [`line_coplanar_circle_intersect`] with the near-miss band and the point identity
/// tolerance apart: a line passing within `tolerance` of the circle is still found
/// (none beyond it). Apart from the contact tolerance below, its two crossings are merged
/// into one tangent point only when that point (the chord's midpoint) lies within
/// `point_tolerance` of the circle. A line tangent to the circle up to rounding stays one
/// point however long its numerical chord. A line that overlaps the circle past touching by up
/// to `contact_tolerance` (not proved past it, [`within_contact_tol`]) touches it at the
/// chord's midpoint however long the chord, unless
/// the whole circle lies within `contact_tolerance` of the line; zero keeps upstream's.
///
/// Not upstream: `smgu_LineCoPlanarCircleIntersect` merges the two crossings whenever
/// they are closer than its single tolerance, and the circle intersectors call it
/// with ten times their intersection tolerance as a candidate band. Two crossings up
/// to ten intersection tolerances apart then became one point in the middle of the
/// chord, off the circle, so neither crossing was found (a box edge cutting a small
/// sphere's circle a little inside its tangent line, `boolean_api`
/// `sphere_box_edge_cutting_a_shallow_cap`). Nor does upstream have a contact tolerance
/// (WR-787, #14599): a line δ inside the circle crosses it at two points `2√(2rδ)` apart,
/// which pass that band once `r` is large (2.2e-4 for δ = 5.8e-10 at radius 10.6), while
/// the line stays within δ of the circle between them. The boolean passes
/// [`contact_tol_3d`](crate::geom::tol::contact_tol_3d) where an edge's line meets a
/// circle, as for two circles ([`circle_coplanar_circle_intersect_in_contact`]).
///
/// # Errors
/// As [`line_coplanar_circle_intersect`].
pub fn line_coplanar_circle_intersect_distinct(
    line_pnt: Point3,
    line_vec: Vec3,
    circle_center: Point3,
    circle_normal: Vec3,
    circle_radius: f64,
    tolerance: f64,
    point_tolerance: f64,
    contact_tolerance: f64,
) -> Result<Vec<f64>> {
    // project line to plane
    let line_pnt = point_project_to_plane(line_pnt, circle_center, circle_normal);
    let mut line_vec = vector_project_to_plane(line_vec, circle_normal);

    // Unitize the line vector.
    let scale = line_vec.length();
    if scale < EFF_ZERO * circle_radius {
        return Err(SolidError::geom(
            "geom::geom_utility::p1::line_coplanar_circle_intersect",
            GeomFailure::ZeroDirection { length: scale },
        ));
    }
    line_vec /= scale;

    // Drop the circle center to the line.
    let t = line_closest_point(line_pnt, line_vec, circle_center);
    let cl_pt = line_pnt + t * line_vec;

    let vec_to_cl_pt = cl_pt - circle_center;
    let dist_to_ctr_sq = vec_to_cl_pt.dot(vec_to_cl_pt);

    let dist_to_ctr = sm_sqrt(dist_to_ctr_sq);

    // 1. Check too far away.
    if dist_to_ctr > circle_radius + tolerance {
        return Ok(Vec::new());
    }

    // 2. Check for just tangent, or miss within tol: one int.
    if dist_to_ctr >= circle_radius {
        return Ok(vec![t / scale]);
    }

    // Not upstream (WR-787, #14599): an overlap below the contact tolerance touches too,
    // unless the line lies within it of the whole circle (it touches no single point).
    let size = cl_pt.max_dimension().max(circle_center.max_dimension()) + circle_radius;
    if contact_tolerance > 0.0
        && within_contact_tol(circle_radius - dist_to_ctr, contact_tolerance, size)
        && !within_contact_tol(circle_radius + dist_to_ctr, contact_tolerance, size)
    {
        return Ok(vec![t / scale]);
    }

    let dist_to_move_sq = (circle_radius + dist_to_ctr) * (circle_radius - dist_to_ctr);
    let dist_to_move = sm_sqrt(dist_to_move_sq);

    if dist_to_ctr <= circle_radius - tolerance {
        // Here there are definitely two solutions.
        return Ok(vec![(t - dist_to_move) / scale, (t + dist_to_move) / scale]);
    }

    // Next test: if the resulting intersection points will be within
    // tolerance of each other, then it's definitely one intersection. Not upstream:
    // only when their midpoint, the tangent point, also lies on the circle within
    // the point tolerance (identical to upstream when both tolerances are equal).
    if dist_to_move * 2.0 <= tolerance && circle_radius - dist_to_ctr <= point_tolerance {
        return Ok(vec![t / scale]);
    }

    // Now we're in the fuzzy area.
    let t0 = t - dist_to_move; // these are still 3d distances.
    let t1 = t + dist_to_move;

    let int_pt0 = line_pnt + t0 * line_vec;
    let dist_to_int = int_pt0.distance(circle_center);

    let error_drop_pt = (circle_radius - dist_to_ctr).abs();
    let error_int_pts = (circle_radius - dist_to_int).abs();

    if error_drop_pt < error_int_pts {
        Ok(vec![t / scale])
    } else {
        Ok(vec![t0 / scale, t1 / scale])
    }
}

/// Not upstream (#18828): whether a line touches the ellipse `center + radii[0] cos u *
/// x_axis + radii[1] sin u * y_axis` (`x_axis`, `y_axis` orthonormal) rather than cutting
/// through it, by the contact rule [`line_coplanar_circle_intersect_distinct`] applies to a
/// circle, and if so the line parameter (along `line_vec`) of the touch. The line is
/// projected into the ellipse's plane.
///
/// Take `n` the unit normal to the line in the plane pointing from the centre to the line,
/// `c` the line's distance from the centre and `h = √((a n·x)² + (b n·y)²)` the distance
/// from the centre of the ellipse's tangent line with normal `n` (`a`, `b` the radii'
/// magnitudes). The ellipse lies in the strip `|n·(p - centre)| <= h` and meets the strip's
/// edge only at its support point `centre + (a² (n·x) x + b² (n·y) y) / h`. So when `c >=
/// h` the line does not enter the ellipse and comes nearest it at the support point's drop
/// onto the line, `c - h` away; and when `c < h` the ellipse reaches `h - c` past the line.
/// For a circle `h` is the radius and the support point the centre's drop onto the line:
/// these are the circle's `d >= r` and `r - d`. The line touches when `c >= h`, or when the
/// overlap `h - c` is within `contact_tolerance` (not proved past it,
/// [`within_contact_tol`]) and the whole ellipse is not (`h + c`), as the circle's contact
/// rule; the touch is the support point's drop. Otherwise it cuts through the ellipse and
/// this returns `None`. With a `contact_tolerance` of zero the overlap is still read through
/// the rounding of its two lengths ([`within_contact_tol`]'s allowance alone), so a line
/// tangent to the ellipse touches it whichever way the last bits of `c` and `h` fall.
///
/// An ellipse with no extent across the line (`h` not positive: a radius of zero, so the
/// ellipse is a segment along the line's direction, or a point) has no support point to
/// touch at, and this returns `None` for it too.
///
/// # Errors
/// [`GeomFailure::ZeroDirection`] when the projected line vector is shorter than
/// `SM_EFF_ZERO` times the larger radius.
pub fn line_coplanar_ellipse_touch(
    line_pnt: Point3,
    line_vec: Vec3,
    center: Point3,
    x_axis: Vec3,
    y_axis: Vec3,
    radii: [f64; 2],
    contact_tolerance: f64,
) -> Result<Option<f64>> {
    const OP: &str = "geom::geom_utility::p1::line_coplanar_ellipse_touch";
    let (a, b) = (radii[0].abs(), radii[1].abs());
    let normal = x_axis.cross(y_axis);
    let line_pnt = point_project_to_plane(line_pnt, center, normal);
    let mut line_vec = vector_project_to_plane(line_vec, normal);
    let scale = line_vec.length();
    if scale < EFF_ZERO * a.max(b) {
        return Err(SolidError::geom(
            OP,
            GeomFailure::ZeroDirection { length: scale },
        ));
    }
    line_vec /= scale;
    // the line's normal in the plane, toward the line from the centre, and its distance
    let mut n = normal.unitize_or_z().cross(line_vec);
    let mut c = n.dot(line_pnt - center);
    if c < 0.0 {
        n = -n;
        c = -c;
    }
    let (nx, ny) = (n.dot(x_axis), n.dot(y_axis));
    let h = sm_sqrt((a * nx) * (a * nx) + (b * ny) * (b * ny));
    if h <= 0.0 || h.is_nan() {
        return Ok(None);
    }
    // the support point's drop onto the line: where the two come nearest
    let support = center + (a * a * nx) / h * x_axis + (b * b * ny) / h * y_axis;
    let t = (support - line_pnt).dot(line_vec);
    let nearest = line_pnt + t * line_vec;
    let size = nearest.max_dimension().max(center.max_dimension()) + a.max(b);
    let contact = contact_tolerance.max(0.0);
    let touches = c >= h
        || (within_contact_tol(h - c, contact, size) && !within_contact_tol(h + c, contact, size));
    if !touches {
        return Ok(None);
    }
    Ok(Some(t / scale))
}

/// Result of [`circle_coplanar_circle_intersect`] (`rlNumIntersections` and
/// `aIntersectionPoints`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CircleCircle {
    /// No intersection (count 0): too far apart, nested, or concentric.
    None,
    /// Tangent circles, within tolerance (count 1).
    Tangent(Point3),
    /// Two crossing points (count 2).
    Crossing(Point3, Point3),
    /// Coincident circles (count 3).
    Coincident,
}

impl CircleCircle {
    /// Upstream's `rlNumIntersections`.
    #[must_use]
    pub const fn count(&self) -> u32 {
        match self {
            Self::None => 0,
            Self::Tangent(_) => 1,
            Self::Crossing(..) => 2,
            Self::Coincident => 3,
        }
    }
}

/// Intersects two circles in the plane through circle 1 with normal `circle_normals`
/// (circle 2's center is projected into it) (`smgu_CircleCoPlanarCircleIntersect`).
///
/// Errors: from [`triangle_decomposition`] or a failed unitize in the two-point case.
pub fn circle_coplanar_circle_intersect(
    circle_normals: Vec3,
    circle1_center: Point3,
    circle1_radius: f64,
    circle2_center_in: Point3,
    circle2_radius: f64,
    tolerance: f64,
) -> Result<CircleCircle> {
    circle_coplanar_circle_intersect_in_contact(
        circle_normals,
        circle1_center,
        circle1_radius,
        circle2_center_in,
        circle2_radius,
        tolerance,
        0.0,
    )
}

/// [`circle_coplanar_circle_intersect`] with the near-miss band and the contact
/// tolerance apart: circles up to `tolerance` apart still touch (none beyond it), and
/// circles that overlap past touching (from outside each other or with one inside the
/// other) touch too while the overlap is within `contact_tolerance` (not proved past it,
/// [`within_contact_tol`]), at the point midway
/// between their nearest points; past it they cross at two points. A `contact_tolerance`
/// of zero keeps upstream's, `SM_EFF_ZERO · (1 + r1 + r2)`.
///
/// Not upstream (WR-787, #15429): upstream takes only an overlap below that zero as
/// tangent. An overlap δ above it gives two crossings `2√(2δ r1 r2 / (r1 ± r2))` apart,
/// far beyond δ, while the circles stay within δ of each other between them: two holes a
/// hair less than tangent were cut in two wall lines that bound a strip thinner than the
/// tolerance. The boolean's callers pass the system zone tolerance
/// ([`contact_tol_3d`](crate::geom::tol::contact_tol_3d)) at every site, so the walls, the
/// rims and the classifier agree; a band of ten tolerances or a radius-relative search
/// band is not a contact tolerance.
///
/// # Errors
/// As [`circle_coplanar_circle_intersect`].
pub fn circle_coplanar_circle_intersect_in_contact(
    circle_normals: Vec3,
    circle1_center: Point3,
    circle1_radius: f64,
    circle2_center_in: Point3,
    circle2_radius: f64,
    tolerance: f64,
    contact_tolerance: f64,
) -> Result<CircleCircle> {
    // project circle2 Center to circle1 Plane
    let circle2_center = point_project_to_plane(circle2_center_in, circle1_center, circle_normals);

    // check center/center distance
    let cc_dist = circle1_center.distance(circle2_center);

    // when centers are coincident
    if cc_dist < tolerance {
        return Ok(if (circle1_radius - circle2_radius).abs() < tolerance {
            CircleCircle::Coincident
        } else {
            CircleCircle::None
        });
    }

    if cc_dist > circle1_radius + circle2_radius + tolerance
        || cc_dist + circle1_radius < circle2_radius - tolerance
        || cc_dist + circle2_radius < circle1_radius - tolerance
    {
        return Ok(CircleCircle::None); // no intersections too far apart
    }

    // How far the circles overlap past touching from outside each other, and past touching
    // with one inside the other: within the contact tolerance either way they touch (#15429).
    let outside = circle1_radius + circle2_radius - cc_dist;
    let inside = cc_dist - (circle1_radius - circle2_radius).abs();
    let overlap = outside.min(inside);
    let zero = EFF_ZERO * (1.0 + circle1_radius + circle2_radius);
    // the contact as every site reads it, not proved past the tolerance
    // (`within_contact_tol`); nested circles within the contact tolerance of each other all
    // round touch nowhere in particular: only their overlap past upstream's zero is tangent
    let size = circle1_center
        .max_dimension()
        .max(circle2_center.max_dimension())
        + circle1_radius.max(circle2_radius);
    let all_round = inside < outside
        && within_contact_tol(
            (circle1_radius - circle2_radius).abs() + cc_dist,
            contact_tolerance,
            size,
        );
    let in_contact = contact_tolerance > 0.0
        && !all_round
        && within_contact_tol(overlap, contact_tolerance, size);
    if overlap < zero || in_contact {
        // Tangent intersection - from either inside or outside.
        let mut vec = circle2_center - circle1_center;
        vec /= cc_dist; // Unitize

        let (pt1, pt2) = if inside < outside {
            // Inside Cases
            if circle2_radius < circle1_radius {
                (
                    circle1_center + circle1_radius * vec,
                    circle2_center_in + circle2_radius * vec,
                )
            } else {
                (
                    circle1_center - circle1_radius * vec,
                    circle2_center_in - circle2_radius * vec,
                )
            }
        } else {
            // Outside Case
            (
                circle1_center + circle1_radius * vec,
                circle2_center_in - circle2_radius * vec,
            )
        };

        return Ok(CircleCircle::Tangent(0.5 * (pt1 + pt2)));
    }

    // arrive here when two circles intersect in two points.
    let (dist_along, height) = triangle_decomposition(cc_dist, circle1_radius, circle2_radius)?;

    // build Vec0
    let cc_vec = (circle2_center - circle1_center).unitize()?;

    // build Vec1
    let perp_vec = cc_vec.cross(circle_normals).unitize()?;

    Ok(CircleCircle::Crossing(
        circle1_center + dist_along * cc_vec + height * perp_vec,
        circle1_center + dist_along * cc_vec - height * perp_vec,
    ))
}

/// Result of [`line_intersect_sphere`] (`rlNumberResults` and `adResults`), as line
/// parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineSphere {
    /// The line is farther than the tolerance from the sphere (count 0).
    Miss,
    /// Touching, up to the tolerance outside the sphere (count 1).
    Touch(f64),
    /// Through the sphere by more than the tolerance (count 2).
    Through(f64, f64),
    /// Grazing: inside the sphere by less than the tolerance (count 3): first
    /// intersection, closest point, second intersection.
    Grazing(f64, f64, f64),
}

/// Intersects the line `line_pnt + t * line_vec` with a sphere, paying attention to
/// `tolerance` (`smgu_LineIntersectSphere`).
///
/// Errors: `InvalidInput` when `|line_vec| < SM_EFF_ZERO`; `SM_ERR` (1001) when the
/// discriminant of a two-point case is below `SM_EFF_ZERO`.
pub fn line_intersect_sphere(
    line_pnt: Vec3,
    line_vec: Vec3,
    sphere_center: Vec3,
    sphere_radius: f64,
    tolerance: f64,
) -> Result<LineSphere> {
    const OP: &str = "geom::geom_utility::p1::line_intersect_sphere";
    let length_v = line_vec.length();

    if length_v < EFF_ZERO {
        return Err(invalid(OP, "zero-length line vector"));
    }

    let unit_v = line_vec / length_v;

    let eo = sphere_center - line_pnt;
    let length_squared_eo = eo.length_squared();
    let v = eo.dot(unit_v); // projection of EO to line vector
    let b = sm_sqrt(length_squared_eo - (v * v));

    // no intersection - line further from Sphere Center than dTolerance
    if b > sphere_radius + tolerance {
        return Ok(LineSphere::Miss);
    }

    // tangent - exactly touching (SM_EFF_ZERO) to dTolerance outside the sphere
    if b > sphere_radius - EFF_ZERO * (1.0 + sphere_radius) {
        return Ok(LineSphere::Touch(v / length_v));
    }

    // compute 1/2 distance between the point solutions
    let disc = sphere_radius * sphere_radius - b * b;
    if disc < EFF_ZERO {
        // upstream: "can't really happen". Past the touch test r - b > SM_EFF_ZERO (1 + r),
        // so disc > SM_EFF_ZERO (1 + r) r, which is below SM_EFF_ZERO when r (1 + r) < 1:
        // a sphere of radius under about 0.618 can still reach here
        return Err(SolidError::geom(
            OP,
            GeomFailure::ShortChord { discriminant: disc },
        ));
    }
    let d = sm_sqrt(disc);

    // line distance lies from just about touching (SM_EFF_ZERO) to inside Sphere by dTol
    if b > sphere_radius - tolerance {
        return Ok(LineSphere::Grazing(
            (v - d) / length_v,
            v / length_v,
            (v + d) / length_v,
        ));
    }

    Ok(LineSphere::Through((v - d) / length_v, (v + d) / length_v))
}

// ---- planes --------------------------------------------------------------------------

/// The common point of three planes given by points and unit normals
/// (`smgu_IntersectThreePlanes`).
///
/// Errors: `InvalidInput` when a normal is not unit length (within `SM_EFF_ZERO`) or
/// the normals are (nearly) dependent.
pub fn intersect_three_planes(
    p1: Point3,
    v1: Vec3,
    p2: Point3,
    v2: Vec3,
    p3: Point3,
    v3: Vec3,
) -> Result<Point3> {
    const OP: &str = "geom::geom_utility::p1::intersect_three_planes";
    // First make sure vectors are unitized
    if (v1.dot(v1) - 1.0).abs() > EFF_ZERO
        || (v2.dot(v2) - 1.0).abs() > EFF_ZERO
        || (v3.dot(v3) - 1.0).abs() > EFF_ZERO
    {
        return Err(invalid(OP, "plane normal is not unit length"));
    }

    let det = determinant_3_vectors(v1, v2, v3);

    // Planes do not intersect - must be parallel
    if det.abs() < EFF_ZERO {
        return Err(invalid(OP, "parallel planes"));
    }

    let work =
        (p1.dot(v1) * v2.cross(v3)) + (p2.dot(v2) * v3.cross(v1)) + (p3.dot(v3) * v1.cross(v2));
    Ok(work / det)
}

/// The point at `uv` on the plane of a reference frame: `origin + u X + v Y`
/// (`smgu_PlaneEvaluatePoint`).
#[must_use]
pub fn plane_evaluate_point(plane: &Axis2Placement, uv: Point2) -> Point3 {
    plane.origin() + uv.x * plane.x_axis() + uv.y * plane.y_axis()
}

/// The `(X, Y)` coordinates of `point` dropped onto the plane of a reference frame
/// (`smgu_PlaneDropPoint`).
#[must_use]
pub fn plane_drop_point(plane: &Axis2Placement, point: Point3) -> Point2 {
    let vec = point - plane.origin();
    Point2::new(plane.x_axis().dot(vec), plane.y_axis().dot(vec))
}

/// Distance from `test_point` to the plane through `plane_pnt` with unit normal
/// `plane_norm` (`smgu_PlanePointDistance`).
///
/// Errors: `SM_ERR` (1001) when `|plane_norm|^2 - 1 > SM_EFF_ZERO` (a too-short normal
/// is accepted, as upstream).
pub fn plane_point_distance(
    plane_pnt: Point3,
    plane_norm: Vec3,
    test_point: Point3,
) -> Result<f64> {
    if plane_norm.length_squared() - 1.0 > EFF_ZERO {
        return Err(SolidError::geom(
            "geom::geom_utility::p1::plane_point_distance",
            GeomFailure::NormalNotUnit {
                length_squared: plane_norm.length_squared(),
            },
        ));
    }

    let proj_vec = test_point - plane_pnt;
    let dot = proj_vec.dot(plane_norm);
    Ok(dot.abs())
}

/// Normal projection of `point` onto the plane through `plane_pnt` with (not
/// necessarily unit) normal `plane_norm` (`smgu_PointProjectToPlane`).
#[must_use]
pub fn point_project_to_plane(point: Point3, plane_pnt: Point3, plane_norm: Vec3) -> Point3 {
    let k = ((point.x - plane_pnt.x) * plane_norm.x
        + (point.y - plane_pnt.y) * plane_norm.y
        + (point.z - plane_pnt.z) * plane_norm.z)
        / plane_norm.dot(plane_norm);

    point - k * plane_norm
}

/// The component of `vector` not along the unit `plane_norm`
/// (`smgu_VectorProjectToPlane`).
#[must_use]
pub fn vector_project_to_plane(vector: Vec3, plane_norm: Vec3) -> Vec3 {
    vector - (vector.dot(plane_norm)) * plane_norm
}

/// Result of [`transform_point_to_start_plane`].
#[derive(Debug, Clone, PartialEq)]
pub struct StartPlanePoint {
    /// The point rotated about the Z axis onto the X/Z half plane (`rTransformedPoint`).
    pub point: Point3,
    /// Distance from the point to the Z axis (`rdDistToZAxis`).
    pub dist_to_z_axis: f64,
    /// One angle, or two for a point on the axis or on the seam (`rlNumAngles`,
    /// `adAnglesDeg`), in degrees.
    pub angles_deg: Vec<f64>,
    /// The angle is inside the sweep interval (`bInside`).
    pub inside: bool,
}

/// Rotates `point` about the Z axis of `position` onto its X/Z half plane and returns
/// the rotation angle(s) in degrees mapped into `sweep_ivl_deg`
/// (`smgu_TransformPointToStartPlane`). Points within `dist_tol_3d` of the seam of a
/// closed sweep give two angles (both snapped to the seam when `snap_to_seams`).
///
/// Errors: propagates `CCWAngleBetween`.
pub fn transform_point_to_start_plane(
    point: Point3,
    position: &Axis2Placement,
    sweep_ivl_deg: &Extent1d,
    dist_tol_3d: f64,
    snap_to_seams: bool,
) -> Result<StartPlanePoint> {
    let center = position.origin();
    let z_axis = position.z_axis();

    // get distance from target point to Z_Axis
    let (dist_to_z_axis, _) = line_point_distance(center, z_axis, point);

    let scaled_zero = EFF_ZERO * (1.0 + point.max_dimension());

    // When Point is on the axis of revolution - no unique solutions
    if dist_to_z_axis < scaled_zero {
        return Ok(StartPlanePoint {
            point,
            dist_to_z_axis,
            angles_deg: vec![sweep_ivl_deg.min(), sweep_ivl_deg.max()],
            inside: true,
        });
    }

    let x_axis = position.x_axis();
    let vec_to_pnt = point - center;
    let ang_tol_deg = ANALYTIC_TOL_SCALE * EFF_ZERO * (1.0 + 360.0);

    // get angle in degrees about Z_Axis from X_Axis to Target Point in degrees
    let mut angle_rad = z_axis.ccw_angle_between(x_axis, vec_to_pnt)?;

    // get rid of numeric noise at zero
    if angle_rad < EFF_ZERO {
        if angle_rad > -EFF_ZERO {
            angle_rad = 0.0;
        } else {
            angle_rad += 2.0 * PI;
        }
    }
    let angle_deg = rad_to_deg(angle_rad);

    // map periodic values into interval
    let contained = sweep_ivl_deg.contains_periodic_value(angle_deg, 360.0, -1.0);
    let inside = contained.contained;
    let mut angle_deg = contained.periodic_value;

    // watchout for periodicity
    if !inside && angle_deg < 0.0 {
        angle_deg += 360.0;
    }

    // Get an angle tolerance from 3d values.
    let bdry_tol_deg = rad_to_deg(dist_tol_3d / dist_to_z_axis);

    let angles_deg = if are_same_to_tol(sweep_ivl_deg.length(), 360.0, ang_tol_deg)
        && sweep_ivl_deg
            .is_value_on_periodic_boundary(angle_deg, 360.0, bdry_tol_deg)
            .0
    {
        if snap_to_seams {
            vec![sweep_ivl_deg.min(), sweep_ivl_deg.max()]
        } else if (sweep_ivl_deg.min() - angle_deg).abs() < (sweep_ivl_deg.max() - angle_deg).abs()
        {
            vec![angle_deg, sweep_ivl_deg.max()]
        } else {
            vec![sweep_ivl_deg.min(), angle_deg]
        }
    } else {
        vec![angle_deg]
    };

    // Now rotate the point about the Z axis to the Z, X plane
    let dot_z = z_axis.dot(vec_to_pnt);
    let xy_proj = vector_project_to_plane(vec_to_pnt, z_axis);
    let x_size = xy_proj.length();
    Ok(StartPlanePoint {
        point: center + z_axis * dot_z + x_axis * x_size,
        dist_to_z_axis,
        angles_deg,
        inside,
    })
}

/// Perspective projection of `point` from `eye_point` onto the plane through
/// `plane_point` with unit normal `plane_unit_norm` (`smgu_PointPerspectiveToPlane`).
#[must_use]
pub fn point_perspective_to_plane(
    point: Point3,
    plane_point: Point3,
    plane_unit_norm: Vec3,
    eye_point: Vec3,
) -> Point3 {
    point.perspective_project_point_to_plane(plane_point, plane_unit_norm, eye_point)
}

/// `(u, v)` with `vector = u * basis1 + v * basis2` for the projection of `vector`
/// into the plane of the basis (`smgu_VecLinCombTwoVectors`).
///
/// Errors: `SM_ERR` (1001) when the basis vectors do not span a plane.
pub fn vec_lin_comb_two_vectors(basis1: Vec3, basis2: Vec3, vector: Vec3) -> Result<Point2> {
    const OP: &str = "geom::geom_utility::p1::vec_lin_comb_two_vectors";
    let a00 = basis1.dot(basis1);
    let a01 = basis1.dot(basis2);
    let a10 = a01;
    let a11 = basis2.dot(basis2);

    let det = a00 * a11 - a10 * a01;

    let b0 = basis1.dot(vector);
    let b1 = basis2.dot(vector);

    let numer0 = b0 * a11 - b1 * a01;
    let numer1 = a00 * b1 - a10 * b0;

    // `det == 0.0` in case dNumer0 or dNumer1 is 0 exactly.
    if det == 0.0 || det.abs() < numer0.abs() * EFF_ZERO || det.abs() < numer1.abs() * EFF_ZERO {
        return Err(SolidError::geom(OP, GeomFailure::Singular { measure: det }));
    }

    Ok(Point2::new(numer0 / det, numer1 / det))
}

// ---- best fit ------------------------------------------------------------------------

/// Classification of a point set (`SmPointSetType`); discriminants are the upstream
/// values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointSetType {
    /// `SM_PST_UNKNOWN`.
    Unknown = 0,
    /// `SM_PST_VOID`: empty point set.
    Void = 1,
    /// `SM_PST_POINTSIZED`: all points within tolerance of the centroid.
    PointSized = 2,
    /// `SM_PST_LINEAR`: all points within tolerance of a line through the centroid.
    Linear = 3,
    /// `SM_PST_PLANAR`: all points within tolerance of a plane through the centroid.
    Planar = 4,
    /// `SM_PST_SCATTERED`: none of the above.
    Scattered = 5,
}

impl PointSetType {
    /// Upstream enum value (`SM_PST_UNKNOWN` = 0 ... `SM_PST_SCATTERED` = 5).
    #[must_use]
    pub const fn code(self) -> i32 {
        self as i32
    }
}

/// Result of [`best_fit_point_to_points`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BestFitPoint {
    /// Void, point-sized or scattered (`eSetType`).
    pub set_type: PointSetType,
    /// Centroid (`rCenterPt`).
    pub center: Point3,
    /// Largest distance from a point to the centroid (`rdMaxGap`).
    pub max_gap: f64,
}

/// Centroid of `points` and the largest distance from it, classified against `tol_3d`
/// (`smgu_BestFitPointToPoints`).
#[must_use]
pub fn best_fit_point_to_points(points: &[Point3], tol_3d: f64) -> BestFitPoint {
    let mut center = Vec3::ZERO;
    let mut max_gap = 0.0;

    match points {
        [] => {
            return BestFitPoint {
                set_type: PointSetType::Void,
                center,
                max_gap,
            }
        }
        [only] => {
            return BestFitPoint {
                set_type: PointSetType::PointSized,
                center: *only,
                max_gap,
            }
        }
        _ => {}
    }

    for p in points {
        center += *p;
    }
    center /= points.len() as f64;

    for p in points {
        let dist2 = center.distance_squared(*p);
        if max_gap < dist2 {
            max_gap = dist2;
        }
    }
    max_gap = sm_sqrt(max_gap);

    BestFitPoint {
        set_type: if max_gap <= tol_3d {
            PointSetType::PointSized
        } else {
            PointSetType::Scattered
        },
        center,
        max_gap,
    }
}

/// Result of [`best_fit_line_to_points`].
#[derive(Debug, Clone, PartialEq)]
pub struct BestFitLine {
    /// Void, point-sized, linear or scattered (`eSetType`).
    pub set_type: PointSetType,
    /// Line point, the centroid (`rLinePt`).
    pub line_pt: Point3,
    /// Unit line direction; zero for void and point-sized sets (`rLineVec`).
    pub line_vec: Vec3,
    /// Largest distance from a point to the line (`0` for void and point-sized sets)
    /// (`rdMaxLineGap`).
    pub max_line_gap: f64,
    /// Largest distance from a point to the centroid (`rdMaxCentroidGap`).
    pub max_centroid_gap: f64,
    /// The 3x3 matrix `M(LinePt)` (upstream optional `pOptM`), computed only when the
    /// points are not point-sized.
    pub m: Option<Matrix>,
}

/// Least-squares line through `points`: the centroid and the unit eigenvector of the
/// largest eigenvalue (`vectors[2]`) of the symmetric scatter matrix
/// `M = sum_i Y_i Y_i^T` from [`Matrix::compute_3x3_eigen_vectors`], which maximises
/// `v^T M v` and so minimises the squared orthogonal residuals `del - v^T M v`,
/// classified against `tol_3d` (`smgu_BestFitLineToPoints`, `WR-10`).
///
/// Errors: from the matrix helpers (not for finite input).
pub fn best_fit_line_to_points(points: &[Point3], tol_3d: f64) -> Result<BestFitLine> {
    let fit = best_fit_point_to_points(points, tol_3d);
    let line_pt = fit.center;

    if fit.set_type != PointSetType::Scattered {
        return Ok(BestFitLine {
            set_type: fit.set_type,
            line_pt,
            line_vec: Vec3::ZERO,
            max_line_gap: 0.0,
            max_centroid_gap: fit.max_gap,
            m: None,
        });
    }

    let mut m = Matrix::new(3, 3);

    for p in points {
        let yx = p.x - line_pt.x;
        let yy = p.y - line_pt.y;
        let yz = p.z - line_pt.z;

        m.add_to(0, 0, yx * yx)?;
        m.add_to(0, 1, yx * yy)?;
        m.add_to(0, 2, yx * yz)?;
        m.add_to(1, 1, yy * yy)?;
        m.add_to(1, 2, yy * yz)?;
        m.add_to(2, 2, yz * yz)?;
    }

    // finish full symmetric M matrix
    m.set_at(1, 0, m.at(0, 1)?)?;
    m.set_at(2, 0, m.at(0, 2)?)?;
    m.set_at(2, 1, m.at(1, 2)?)?;

    // Clone M so Compute3x3EigenVectors does not mutate BestFitLine::m in place.
    let mut m_eig = m.clone();
    let (_, [_, _, largest]) = m_eig.compute_3x3_eigen_vectors()?;

    // LineVec = unitized(aEigenVectors[2]) -- largest Eigenvalue.
    let line_vec = largest.unitize_or_z();

    let mut max_line_gap = 0.0;
    for p in points {
        let (dist, _) = line_point_distance(line_pt, line_vec, *p);
        if max_line_gap < dist {
            max_line_gap = dist;
        }
    }

    Ok(BestFitLine {
        set_type: if max_line_gap <= tol_3d {
            PointSetType::Linear
        } else {
            PointSetType::Scattered
        },
        line_pt,
        line_vec,
        max_line_gap,
        max_centroid_gap: fit.max_gap,
        m: Some(m),
    })
}

// ---- small matrices ------------------------------------------------------------------

/// `a · (b × c)` of three 3-vectors given as arrays (`smgu_VecTripleProduct`).
#[must_use]
pub fn vec_triple_product(a: &[f64; 3], b: &[f64; 3], c: &[f64; 3]) -> f64 {
    let [a0, a1, a2] = *a;
    let [b0, b1, b2] = *b;
    let [c0, c1, c2] = *c;
    a0 * (b1 * c2 - c1 * b2) + a1 * (b2 * c0 - c2 * b0) + a2 * (b0 * c1 - c0 * b1)
}

/// A copy of a 3x3 matrix (`smgu_3x3Copy`).
#[must_use]
pub fn copy_3x3(from: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    *from
}

/// Determinant of the 3x3 matrix with rows `(a00 a01 a02)`, `(a10 a11 a12)`,
/// `(a20 a21 a22)` (`smgu_3x3Determinate`, coefficient overload).
#[must_use]
pub fn determinate_3x3(
    a00: f64,
    a01: f64,
    a02: f64,
    a10: f64,
    a11: f64,
    a12: f64,
    a20: f64,
    a21: f64,
    a22: f64,
) -> f64 {
    a00 * (a11 * a22 - a12 * a21) + a01 * (a12 * a20 - a10 * a22) + a02 * (a10 * a21 - a11 * a20)
}

/// Determinant of the matrix with rows `v1`, `v2`, `v3` (`smgu_Determinant3Vectors`).
#[must_use]
pub fn determinant_3_vectors(v1: Vec3, v2: Vec3, v3: Vec3) -> f64 {
    v1.x * v2.y * v3.z - v1.x * v2.z * v3.y + v1.y * v2.z * v3.x - v1.y * v2.x * v3.z
        + v1.z * v2.x * v3.y
        - v1.z * v2.y * v3.x
}

/// Inverse of the 3x3 matrix with rows `a0`, `a1`, `a2` (`smgu_3x3Inverse`).
///
/// Errors: `SM_ERR` (1001) when the determinant is zero (`SM_IS_ZERO`).
pub fn inverse_3x3(a0: &[f64; 3], a1: &[f64; 3], a2: &[f64; 3]) -> Result<[[f64; 3]; 3]> {
    let det = vec_triple_product(a0, a1, a2);

    if is_zero(det) {
        return Err(SolidError::geom(
            "geom::geom_utility::p1::inverse_3x3",
            GeomFailure::Singular { measure: det },
        ));
    }

    let [a00, a01, a02] = *a0;
    let [a10, a11, a12] = *a1;
    let [a20, a21, a22] = *a2;

    Ok([
        [
            (a22 * a11 - a21 * a12) / det,
            -(a22 * a01 - a21 * a02) / det,
            (a12 * a01 - a11 * a02) / det,
        ],
        [
            -(a22 * a10 - a20 * a12) / det,
            (a22 * a00 - a20 * a02) / det,
            -(a12 * a00 - a10 * a02) / det,
        ],
        [
            (a21 * a10 - a20 * a11) / det,
            -(a21 * a00 - a20 * a01) / det,
            (a11 * a00 - a10 * a01) / det,
        ],
    ])
}

/// A copy of a 4x4 matrix (`smgu_4x4Copy`).
#[must_use]
pub fn copy_4x4(from: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    *from
}

/// Determinant of a 4x4 matrix by cofactor expansion along the first row
/// (`smgu_4x4Determinate`).
#[must_use]
pub fn determinate_4x4(a: &[[f64; 4]; 4]) -> f64 {
    let [[a00, a01, a02, a03], [a10, a11, a12, a13], [a20, a21, a22, a23], [a30, a31, a32, a33]] =
        *a;
    a00 * (a11 * (a22 * a33 - a23 * a32)
        + a12 * (a23 * a31 - a21 * a33)
        + a13 * (a21 * a32 - a22 * a31))
        - a01
            * (a10 * (a22 * a33 - a23 * a32)
                + a12 * (a23 * a30 - a20 * a33)
                + a13 * (a20 * a32 - a22 * a30))
        + a02
            * (a10 * (a21 * a33 - a23 * a31)
                + a11 * (a23 * a30 - a20 * a33)
                + a13 * (a20 * a31 - a21 * a30))
        - a03
            * (a10 * (a21 * a32 - a22 * a31)
                + a11 * (a22 * a30 - a20 * a32)
                + a12 * (a20 * a31 - a21 * a30))
}

/// Real roots of `A x^2 + B x + C = 0` with `coefficients = [C, B, A]`
/// (`smgu_SolveQuadraticEqn`, a wrapper of `SmPolynomial::SolveQuadraticEqn`).
#[must_use]
pub fn solve_quadratic_eqn(coefficients: &[f64; 3], zero_tolerance: f64) -> Roots {
    solve_quadratic(coefficients, zero_tolerance)
}

// ---- directional derivatives ---------------------------------------------------------

fn deriv_at(derivs: &[Vec3], i: usize, op: &'static str) -> Result<Vec3> {
    derivs
        .get(i)
        .copied()
        .ok_or_else(|| invalid(op, "derivative array too short"))
}

/// Surface position and directional derivatives (up to the third) in the UV
/// direction `dir` (unitized), from `SmSurface::Evaluate` output `derivs` laid out
/// as `[(highest_u + 1) x (highest_v + 1)]` (`smgu_DirectionalDerivs`).
///
/// Returns `min(highest_u, highest_v, 3) + 1` vectors: the position, then the
/// derivatives upstream sets.
///
/// Errors: `InvalidInput` when a consumed derivative index overflows or `derivs` is
/// too short for the requested derivatives.
pub fn directional_derivs(
    dir: Vec2,
    highest_u_deriv: usize,
    highest_v_deriv: usize,
    derivs: &[Vec3],
) -> Result<Vec<Vec3>> {
    const OP: &str = "geom::geom_utility::p1::directional_derivs";
    let d = |u: usize, v: usize| {
        let i = highest_v_deriv
            .checked_add(1)
            .and_then(|stride| u.checked_mul(stride))
            .and_then(|i| i.checked_add(v))
            .ok_or_else(|| invalid(OP, "derivative index overflow"))?;
        deriv_at(derivs, i, OP)
    };

    // unitize sDir (status ignored: a zero vector stays unchanged)
    let dir = dir.unitize().unwrap_or(dir);
    let (x, y) = (dir.x, dir.y);

    let mut out = vec![deriv_at(derivs, 0, OP)?];

    if highest_u_deriv >= 1 && highest_v_deriv >= 1 {
        out.push(x * d(1, 0)? + y * d(0, 1)?);
    }

    if highest_u_deriv >= 2 && highest_v_deriv >= 2 {
        out.push(x * x * d(2, 0)? + 2.0 * x * y * d(1, 1)? + y * y * d(0, 2)?);
    }

    if highest_u_deriv >= 3 && highest_v_deriv >= 3 {
        out.push(
            x * x * x * d(3, 0)?
                + 3.0 * x * x * y * d(2, 1)?
                + 3.0 * x * y * y * d(1, 2)?
                + y * y * y * d(0, 3)?,
        );
    }

    Ok(out)
}

/// Volume position and directional derivatives (up to the third) in the UVW
/// direction `dir` (unitized; a zero vector becomes `(0, 0, 1)`), from evaluations
/// `derivs` laid out as `D[u][v][w]`, `[(n + 1)^3]` with `n = highest_deriv`
/// (`smgu_VolDirectionalDerivs`).
///
/// Returns `min(highest_deriv, 3) + 1` vectors.
///
/// Errors: `InvalidInput` when the layout stride or a consumed derivative index
/// overflows, or `derivs` is too short for the requested derivatives.
pub fn vol_directional_derivs(
    dir: Vec3,
    highest_deriv: usize,
    derivs: &[Vec3],
) -> Result<Vec<Vec3>> {
    const OP: &str = "geom::geom_utility::p1::vol_directional_derivs";
    let n1 = highest_deriv
        .checked_add(1)
        .ok_or_else(|| invalid(OP, "derivative index overflow"))?;
    let sv = |u: usize, v: usize, w: usize| {
        let i = u
            .checked_mul(n1)
            .and_then(|i| i.checked_add(v))
            .and_then(|i| i.checked_mul(n1))
            .and_then(|i| i.checked_add(w))
            .ok_or_else(|| invalid(OP, "derivative index overflow"))?;
        deriv_at(derivs, i, OP)
    };

    let dir = dir.unitize_or_z();
    let (x, y, z) = (dir.x, dir.y, dir.z);

    let mut out = vec![sv(0, 0, 0)?];

    if highest_deriv >= 1 {
        out.push(x * sv(1, 0, 0)? + y * sv(0, 1, 0)? + z * sv(0, 0, 1)?);
    }

    if highest_deriv >= 2 {
        out.push(
            x * x * sv(2, 0, 0)?
                + 2.0 * x * y * sv(1, 1, 0)?
                + 2.0 * x * z * sv(1, 0, 1)?
                + y * y * sv(0, 2, 0)?
                + 2.0 * y * z * sv(0, 1, 1)?
                + z * z * sv(0, 0, 2)?,
        );
    }

    if highest_deriv >= 3 {
        out.push(
            x * x * x * sv(3, 0, 0)?
                + 3.0 * x * x * y * sv(2, 1, 0)?
                + 3.0 * x * x * z * sv(2, 0, 1)?
                + 3.0 * x * y * y * sv(1, 2, 0)?
                + 6.0 * x * y * z * sv(1, 1, 1)?
                + 3.0 * x * z * z * sv(1, 0, 2)?
                + y * y * y * sv(0, 3, 0)?
                + 3.0 * y * y * z * sv(0, 2, 1)?
                + 3.0 * y * z * z * sv(0, 1, 2)?
                + z * z * z * sv(0, 0, 3)?,
        );
    }

    Ok(out)
}

/// True when the 2D point sequence `p0 p1 p2 p3` forms a dog leg (a 'z' shape):
/// the first and last segments are within `parall_dev_deg` of parallel and within
/// `bend_ang_deg` of perpendicular to the middle one, and the middle segment is
/// within `parall_dev_deg` of parallel to `p0 p3` (`smgu_IsDogLeg`, `SmVector2d`
/// overload).
#[must_use]
pub fn is_dog_leg(
    p0: Vec2,
    p1: Vec2,
    p2: Vec2,
    p3: Vec2,
    bend_ang_deg: f64,
    parall_dev_deg: f64,
) -> bool {
    let beg_vec = Vec3::from(p1 - p0);
    let mid_vec = Vec3::from(p2 - p1);
    let end_vec = Vec3::from(p3 - p2);
    let tot_vec = Vec3::from(p3 - p0);
    let beg_end_ang_rad = beg_vec.angle_between(end_vec).unwrap_or(0.0); // range:[0 Pi]

    rad_to_deg(beg_end_ang_rad) < parall_dev_deg
        && beg_vec.is_perpendicular_to(mid_vec, bend_ang_deg)
        && end_vec.is_perpendicular_to(mid_vec, bend_ang_deg)
        && tot_vec.is_parallel_to(mid_vec, parall_dev_deg)
}

// ---- sorting -------------------------------------------------------------------------

/// Inserts `value` into the sorted `sorted_values` before the first element that is
/// greater (`increasing`) or smaller (otherwise), and `idx` at the same position of
/// `sort_indices` (`smgu_AddSorted`).
pub fn add_sorted(
    value: f64,
    idx: u64,
    increasing: bool,
    sorted_values: &mut Vec<f64>,
    sort_indices: Option<&mut Vec<u64>>,
) {
    let found_idx = sorted_values
        .iter()
        .position(|&s| if increasing { s > value } else { s < value })
        .unwrap_or(sorted_values.len());

    sorted_values.insert(found_idx, value);
    if let Some(indices) = sort_indices {
        // `SmTArray::InsertAt` past the end grows the array with zeros.
        if found_idx >= indices.len() {
            indices.resize(found_idx, 0);
            indices.push(idx);
        } else {
            indices.insert(found_idx, idx);
        }
    }
}

/// Sorts `values` into ascending order with upstream's shell sort (gap halving, then
/// bubble passes until no swap) (`smgu_ShellSort_double_array`).
pub fn shell_sort_double_array(values: &mut [f64]) {
    let count = values.len();
    let mut flag = true;
    let mut d = count;

    while flag || d > 1 {
        flag = false; // reset flag to 0 to check for future swaps
        d = d.div_ceil(2);
        let mut ii = 0;
        while ii + d < count {
            if let (Some(&hi), Some(&lo)) = (values.get(ii + d), values.get(ii)) {
                if hi < lo {
                    values.swap(ii, ii + d);
                    flag = true; // tells swap has occurred
                }
            }
            ii += 1;
        }
    }
}

/// `dval1 < dval2` (`smgu_DoubleLessThan`).
#[must_use]
pub fn double_less_than(dval1: f64, dval2: f64) -> bool {
    dval1 < dval2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_plane_point_is_the_point_on_both_inputs() {
        let origin = Vec3::new(4.0, 5.0, 7.0);
        let plane = Vec3::new(0.0, 0.0, 3.0);
        let direction = Vec3::new(1.0, 0.0, -2.0);
        assert_eq!(
            line_plane_point(origin, direction, plane, Vec3::X, Vec3::Y),
            Some(Vec3::new(6.0, 5.0, 3.0))
        );
        assert_eq!(
            line_plane_point(origin, Vec3::X, plane, Vec3::X, Vec3::Y),
            None
        );
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// The ellipse `centre + 3 cos u * x + 2 sin u * y` in a tilted plane, for the
    /// line/ellipse touch tests: its centre, axes and radii.
    fn tilted_ellipse() -> (Point3, Vec3, Vec3, [f64; 2]) {
        let x = v(1.0, 1.0, 0.0).unitize_or_z();
        let y = v(-1.0, 1.0, 1.0).unitize_or_z();
        let y = (y - x * y.dot(x)).unitize_or_z();
        (v(10.0, -4.0, 2.5), x, y, [3.0, 2.0])
    }

    /// The point of the tilted ellipse at angle `u` and its unit tangent there.
    fn ellipse_at(u: f64) -> (Point3, Vec3) {
        let (c, x, y, [a, b]) = tilted_ellipse();
        let p = c + a * det::cos(u) * x + b * det::sin(u) * y;
        let t = (-a * det::sin(u) * x + b * det::cos(u) * y).unitize_or_z();
        (p, t)
    }

    /// Where the line from `p` along `dir` touches the tilted ellipse, if it does.
    fn ellipse_touch(p: Point3, dir: Vec3, contact: f64) -> Option<Point3> {
        let (c, x, y, r) = tilted_ellipse();
        line_coplanar_ellipse_touch(p, dir, c, x, y, r, contact)
            .unwrap()
            .map(|t| p + t * dir)
    }

    /// Not upstream (#18828): the line/ellipse touch rule. A tangent touches at its tangent
    /// point whatever its direction and wherever it starts; a line a hair inside a tangent
    /// touches at the drop of the tangent point only within the contact tolerance; a line
    /// outside the ellipse comes nearest it at the drop of the support point; a line
    /// through the centre and a chord between two well-separated points cut through it.
    #[test]
    fn a_line_touches_an_ellipse_only_within_the_contact_tolerance_of_tangent() {
        let (c, x, y, _) = tilted_ellipse();
        for u in [0.0, 0.5 * PI, 0.7, 2.0, 4.1] {
            let (p, t) = ellipse_at(u);
            for (start, dir) in [(p - 0.8 * t, t), (p + 1.3 * t, -2.0 * t)] {
                // (a tangent's rounding can put it a hair inside: the boolean's contact
                // tolerance takes it, as for a circle)
                let touch = ellipse_touch(start, dir, 1e-5).expect("a tangent touches");
                assert!(touch.distance(p) < 1e-12, "u {u}: {touch:?} vs {p:?}");
                // and with no contact tolerance its rounding alone does not make it a cut
                let touch = ellipse_touch(start, dir, 0.0).expect("a tangent touches");
                assert!(touch.distance(p) < 1e-12, "u {u}: {touch:?} vs {p:?}");
            }
        }
        // 1e-6 inside the tangent at u = 0.7: a touch within a contact tolerance of 1e-5,
        // at the tangent point's drop; a cut with none, or with a contact tolerance of 1e-7
        let (p, t) = ellipse_at(0.7);
        let inward = (c - p - t * (c - p).dot(t)).unitize_or_z();
        let inside = p + 1e-6 * inward;
        let touch = ellipse_touch(inside - t, t, 1e-5).expect("within the contact tolerance");
        assert!(touch.distance(inside) < 1e-9, "{touch:?}");
        assert!(ellipse_touch(inside - t, t, 0.0).is_none());
        assert!(ellipse_touch(inside - t, t, 1e-7).is_none());
        // 1e-3 outside the tangent at u = 2.0: nearest at the tangent point's drop
        let (p, t) = ellipse_at(2.0);
        let outward = (p - c - t * (p - c).dot(t)).unitize_or_z();
        let near = ellipse_touch(p + 1e-3 * outward, t, 0.0).expect("outside");
        assert!(near.distance(p + 1e-3 * outward) < 1e-12);
        // through the centre, and a chord between u = 0.3 and u = 2.6, cut through it
        for dir in [x, y, x + y] {
            assert!(ellipse_touch(c + 0.25 * dir, dir, 1e-5).is_none());
        }
        let (p0, _) = ellipse_at(0.3);
        let (p1, _) = ellipse_at(2.6);
        assert!(ellipse_touch(p0, p1 - p0, 1e-5).is_none());
        // a tiny ellipse within the contact tolerance of the line all round is cut, as a
        // circle is
        let tiny = line_coplanar_ellipse_touch(
            v(-1.0, 0.0, 0.0),
            Vec3::X,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            [3e-6, 2e-6],
            1e-5,
        )
        .unwrap();
        assert!(tiny.is_none());
        // an ellipse with one radius zero is a segment: along the line's direction it has
        // no extent across the line and no support point to touch at
        let flat = |radii| {
            line_coplanar_ellipse_touch(
                v(0.0, 1.0, 0.0),
                Vec3::X,
                Point3::ZERO,
                Vec3::X,
                Vec3::Y,
                radii,
                1e-5,
            )
            .unwrap()
        };
        assert!(flat([2.0, 0.0]).is_none());
        assert!(flat([0.0, 0.0]).is_none());
        // and a line with no direction in the ellipse's plane is refused, as for a circle
        let along_normal = line_coplanar_ellipse_touch(
            p,
            Vec3::Z,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            [3.0, 2.0],
            0.0,
        );
        assert!(along_normal.is_err());
    }

    /// Not upstream (#18828): an ellipse whose radii differ by 1e-9 touches a line exactly
    /// where the circle rule says the circle of the same radius does, and at the same point.
    #[test]
    fn a_near_circle_ellipse_touches_where_its_circle_does() {
        let (c, r) = (v(1.0, 2.0, 3.0), 5.0);
        for (p, dir, contact) in [
            (v(-10.0, 7.0, 3.0), Vec3::X, 0.0),
            (v(-10.0, 7.0 - 1e-6, 3.0), Vec3::X, 1e-5),
            (v(-10.0, 7.0 - 1e-6, 3.0), Vec3::X, 0.0),
            (v(-10.0, 7.2, 3.0), Vec3::X, 1e-5),
            (v(-10.0, 3.5, 3.0), v(1.0, 0.1, 0.0), 1e-5),
        ] {
            let circle =
                line_coplanar_circle_intersect_distinct(p, dir, c, Vec3::Z, r, 0.0, 0.0, contact)
                    .unwrap();
            let ellipse =
                line_coplanar_ellipse_touch(p, dir, c, Vec3::X, Vec3::Y, [r + 1e-9, r], contact)
                    .unwrap();
            match (circle.as_slice(), ellipse) {
                ([t], Some(e)) => assert!(((t - e) * dir.length()).abs() < 1e-6, "{p:?}"),
                // (the circle rule with no band finds no point for a miss; the touch rule
                // names where the line comes nearest)
                ([], Some(_)) => assert!(p.y > 7.0, "{p:?}"),
                ([_, _], None) => {}
                (cs, e) => panic!("{p:?}: circle {cs:?}, ellipse {e:?}"),
            }
        }
    }

    #[test]
    fn polygon_area_unit_square() {
        let pts = [v(0., 0., 0.), v(1., 0., 0.), v(1., 1., 0.), v(0., 1., 0.)];
        assert_eq!(polygon_area(&pts, Vec3::Z).unwrap(), 1.0);
        assert_eq!(polygon_area(&pts, -Vec3::Z).unwrap(), -1.0);
        assert!(polygon_area(&[], Vec3::Z).is_err());
    }

    #[test]
    fn triangle_measures() {
        let a2 = triangle_area_squared(v(0., 0., 0.), v(2., 0., 0.), v(0., 2., 0.));
        assert_eq!(a2, 4.0);
        let (along, h) = triangle_decomposition(2.0, 5.0f64.sqrt(), 5.0f64.sqrt()).unwrap();
        assert!((along - 1.0).abs() < 1e-12 && (h - 2.0).abs() < 1e-12);
        assert!(triangle_decomposition(0.0, 1.0, 1.0).is_err());
        assert!(triangle_decomposition(4.0, 1.0, 1.0).is_err());
    }

    #[test]
    fn line_helpers() {
        let (d, t) = line_point_distance(Vec3::ZERO, v(2., 0., 0.), v(1., 1., 0.));
        assert_eq!((d, t), (1.0, 0.5));
        let (d, t) = line_point_distance(Vec3::ZERO, Vec3::ZERO, v(0., 3., 4.));
        assert_eq!((d, t), (5.0, 0.0));
        let (t1, t2) =
            line_line_closest_point(Vec3::ZERO, Vec3::X, v(0., 0., 1.), Vec3::Y).unwrap();
        assert!(t1.abs() < 1e-15 && t2.abs() < 1e-15);
        assert!(line_line_closest_point(Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X).is_err());
        assert_eq!(
            line_plane_intersect(Vec3::ZERO, Vec3::Z, v(0., 0., 3.), Vec3::Z).unwrap(),
            3.0
        );
        assert!(matches!(
            line_plane_intersect(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::Z),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            line_plane_intersect(Vec3::ZERO, Vec3::X, Vec3::ZERO, Vec3::Z),
            Err(e) if e.upstream_status() == Some(1001)
        ));
        let (t, u, w) =
            line_plane_intersect_uv(v(1., 2., 5.), -Vec3::Z, Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        assert_eq!((t, u, w), (5.0, 1.0, 2.0));
        let (d, p) = segment_point_distance(Vec3::ZERO, Vec3::X, v(2., 1., 0.));
        assert_eq!(p, 1.0);
        assert!((d - 2f64.sqrt()).abs() < 1e-15);
        let (a, p) = segment_point_angle_deg_to_perp(Vec3::ZERO, Vec3::X, v(0.5, 1., 0.));
        assert_eq!((a, p), (0.0, 0.5));
        let (a, p) = segment_point_angle_deg_to_perp(Vec3::ZERO, Vec3::X, v(2., 1., 0.));
        assert_eq!(p, 1.0);
        assert!((a - 45.0).abs() < 1e-12);
    }

    #[test]
    fn line_plane_parameter_uses_the_caller_cutoff_and_relative_origin() {
        let origin = v(1e16, 1e16, 4.0);
        let plane = v(1e16, 1e16, 3.0);
        let direction = v(0.0, 0.0, 2.0);
        let parameter = line_plane_parameter(origin, direction, plane, v(1.0, 1.0, 1.0), 1e-9);
        // Subtracting the world-coordinate projections would lose the 1 mm offset.
        assert_eq!(parameter, Some(-0.5));
        assert_eq!(line_point_at(origin, direction, parameter.unwrap()), plane);

        let point = v(0.0, 0.0, 1e-9);
        assert_eq!(
            line_plane_parameter(Vec3::ZERO, v(1.0, 0.0, 0.5e-9), point, Vec3::Z, 1e-9),
            None
        );
        assert_eq!(
            line_plane_parameter(Vec3::ZERO, v(1.0, 0.0, 1e-9), point, Vec3::Z, 1e-9),
            Some(1.0)
        );
        assert_eq!(
            line_plane_parameter(Vec3::ZERO, v(f64::NAN, 0.0, 1.0), point, Vec3::Z, 1e-9),
            None
        );
        assert_eq!(
            line_plane_parameter(
                Vec3::ZERO,
                v(f64::MAX, 0.0, 0.0),
                Vec3::X,
                v(2.0, 0.0, 0.0),
                1e-9
            ),
            None
        );
        assert_eq!(
            line_plane_parameter(
                v(f64::MAX, 0.0, 0.0),
                Vec3::X,
                v(-f64::MAX, 0.0, 0.0),
                Vec3::X,
                1e-9
            ),
            None
        );
    }

    #[test]
    fn line_halfspace_interval_keeps_the_right_side_and_parallel_lines() {
        let full = (f64::NEG_INFINITY, f64::INFINITY);
        let clip = |line_pnt, line_vec, plane_pnt| {
            line_halfspace_interval(line_pnt, line_vec, plane_pnt, Vec3::Z, 1e-12)
        };
        assert_eq!(
            clip(Vec3::ZERO, Vec3::Z, v(0.0, 0.0, 5.0)),
            Some((full.0, 5.0))
        );
        assert_eq!(
            clip(Vec3::ZERO, -Vec3::Z, v(0.0, 0.0, -5.0)),
            Some((5.0, full.1))
        );
        assert_eq!(clip(-Vec3::Z, Vec3::X, Vec3::ZERO), Some(full));
        assert_eq!(clip(Vec3::ZERO, Vec3::X, Vec3::ZERO), Some(full));
        assert_eq!(clip(Vec3::Z, v(1.0, 0.0, 0.5e-12), Vec3::ZERO), None);
    }

    #[test]
    fn line_halfspace_interval_handles_intercepts_that_overflow() {
        let d = v(0.75_f64.sqrt(), 0.0, 0.5);
        let full = (f64::NEG_INFINITY, f64::INFINITY);
        let plane = v(0.0, 0.0, 1e308);
        for direction in [d, -d] {
            assert_eq!(
                line_halfspace_interval(Vec3::ZERO, direction, plane, Vec3::Z, 1e-12),
                Some(full)
            );
            assert_eq!(
                line_halfspace_interval(Vec3::ZERO, direction, -plane, Vec3::Z, 1e-12),
                None
            );
            assert_eq!(
                line_plane_parameter(Vec3::ZERO, direction, plane, Vec3::Z, 1e-12),
                None
            );
        }
    }

    #[test]
    fn circles() {
        let c = circle_center_from_3_points(
            Point2::new(1., 0.),
            Point2::new(0., 1.),
            Point2::new(-1., 0.),
        )
        .unwrap();
        assert!(c.x.abs() < 1e-15 && c.y.abs() < 1e-15);
        assert!(matches!(
            circle_center_from_3_points(
                Point2::new(1., 0.),
                Point2::new(1., 0.),
                Point2::new(2., 0.)
            ),
            Err(e) if e.upstream_status() == Some(0)
        ));
        let c =
            circle_from_3_points(v(1., 0., 0.), v(0., 1., 0.), v(-1., 0., 0.), 3, false).unwrap();
        assert!((c.radius - 1.0).abs() < 1e-15);
        assert!((c.domain.max() - 180.0).abs() < 1e-9);
        assert!(
            circle_from_3_points(v(1., 0., 0.), v(0., 1., 0.), v(-1., 0., 0.), 4, false).is_err()
        );
        assert!(
            circle_from_3_points(v(0., 0., 0.), v(1., 0., 0.), v(2., 0., 0.), 3, false).is_err()
        );

        let hits =
            line_coplanar_circle_intersect(v(-5., 0., 1.), Vec3::X, Vec3::ZERO, Vec3::Z, 1.0, 1e-6)
                .unwrap();
        assert_eq!(hits, vec![4.0, 6.0]);
        let r =
            circle_coplanar_circle_intersect(Vec3::Z, Vec3::ZERO, 1.0, v(2., 0., 0.), 1.0, 1e-6)
                .unwrap();
        assert_eq!(r, CircleCircle::Tangent(v(1., 0., 0.)));
        let r = circle_coplanar_circle_intersect(Vec3::Z, Vec3::ZERO, 1.0, Vec3::ZERO, 1.0, 1e-6)
            .unwrap();
        assert_eq!(r.count(), 3);
        let r =
            circle_coplanar_circle_intersect(Vec3::Z, Vec3::ZERO, 1.0, v(1., 0., 0.), 1.0, 1e-6)
                .unwrap();
        assert_eq!(r.count(), 2);
    }

    /// WR-787: two circles overlapping past touching by δ below the contact tolerance touch
    /// midway between their nearest points, as circles that far apart do, also where δ is
    /// beyond the near-miss band: from outside (radii 2.5, and 2 and 3 about centres far
    /// from the origin, circle 2 a hair off circle 1's plane) and one inside the other
    /// (radii 3 and 1, either way round). Without a contact tolerance (upstream's) and past
    /// it they cross at two points `2√(2δ r1 r2 / (r1 ± r2))` apart.
    #[test]
    fn circles_overlapping_below_the_contact_tolerance_touch() {
        let far = v(1e3, -2e3, 50.0);
        let in_contact = |c1: Vec3, r1: f64, c2: Vec3, r2: f64| {
            circle_coplanar_circle_intersect_in_contact(Vec3::Z, c1, r1, c2, r2, 1e-5, 2e-5)
                .unwrap()
        };
        let touch = |r: CircleCircle, want: Vec3| match r {
            CircleCircle::Tangent(p) => assert!(p.distance(want) < 1e-12, "{p:?}, want {want:?}"),
            other => panic!("{other:?}, want a tangent point at {want:?}"),
        };
        for delta in [1e-9, 1.5e-5] {
            touch(
                in_contact(Vec3::ZERO, 2.5, v(5.0 - delta, 0., 0.), 2.5),
                v(2.5 - delta / 2.0, 0., 0.),
            );
            touch(
                in_contact(far, 2.0, far + v(0., 5.0 - delta, 0.), 3.0),
                far + v(0., 2.0 - delta / 2.0, 0.),
            );
            touch(
                in_contact(Vec3::ZERO, 2.5, v(5.0 - delta, 0., 1e-3), 2.5),
                v(2.5 - delta / 2.0, 0., 0.5e-3),
            );
            touch(
                in_contact(Vec3::ZERO, 3.0, v(2.0 + delta, 0., 0.), 1.0),
                v(3.0 + delta / 2.0, 0., 0.),
            );
            touch(
                in_contact(v(2.0 + delta, 0., 0.), 1.0, Vec3::ZERO, 3.0),
                v(3.0 + delta / 2.0, 0., 0.),
            );
        }
        // nested circles within the contact tolerance all round (equal radii, centres 7e-6
        // apart) keep their two crossings, on either side of the line of centres
        let hit = circle_coplanar_circle_intersect_in_contact(
            Vec3::Z,
            Vec3::ZERO,
            2.5,
            v(7e-6, 0., 0.),
            2.5,
            5e-6,
            1e-5,
        )
        .unwrap();
        let CircleCircle::Crossing(p, q) = hit else {
            panic!("nearly coincident: two crossings expected, {hit:?}");
        };
        assert!(
            (p.y + q.y).abs() < 1e-9 && (p.y.abs() - 2.5).abs() < 1e-6,
            "{p:?} {q:?}"
        );
        // without a contact tolerance, an overlap from outside below upstream's zero (2e-12
        // at radius 1) touches midway on the outside, not a radius off towards circle 1
        touch(
            circle_coplanar_circle_intersect(
                Vec3::Z,
                Vec3::ZERO,
                1.0,
                v(2.0 - 2e-12, 0., 0.),
                1.0,
                1e-6,
            )
            .unwrap(),
            v(1.0 - 1e-12, 0., 0.),
        );
        // without a contact tolerance (δ = 1e-9, within the band) and past it (δ = 1e-4):
        // two crossings, 2√(2δ r1 r2 / (r1 + r2)) apart from outside and
        // 2√(2δ r1 r2 / (r1 − r2)) inside, to first order in δ
        for (delta, contact) in [(1e-9, 0.0), (1e-4, 2e-5)] {
            for (r1, c2, r2, denom) in [
                (2.5, v(5.0 - delta, 0., 0.), 2.5, 5.0),
                (3.0, v(2.0 + delta, 0., 0.), 1.0, 2.0),
            ] {
                let hit = circle_coplanar_circle_intersect_in_contact(
                    Vec3::Z,
                    Vec3::ZERO,
                    r1,
                    c2,
                    r2,
                    1e-5,
                    contact,
                )
                .unwrap();
                let CircleCircle::Crossing(p, q) = hit else {
                    panic!("{c2:?}, contact {contact}: two crossings expected, {hit:?}");
                };
                let want = 2.0 * (2.0 * delta * r1 * r2 / denom).sqrt();
                assert!(
                    (p.distance(q) - want).abs() < 1e-3 * want,
                    "{} vs {want}",
                    p.distance(q)
                );
            }
        }
    }

    /// A line 1.2e-5 inside a circle of radius 3e-4 crosses it twice, 1.66e-4 apart.
    /// With a near-miss band of 2e-4 (ten intersection tolerances, as the circle
    /// intersectors pass) the upstream merge made that one point mid-chord, 1.2e-5 off the
    /// circle; merged only when the midpoint is on the circle within the intersection
    /// tolerance 5e-6, both crossings stay.
    #[test]
    fn crossings_farther_apart_than_the_point_tolerance_stay_two() {
        let (r, d) = (3e-4, 3e-4 - 1.2e-5);
        let line = v(-1e-3, d, 0.0);
        let merged =
            line_coplanar_circle_intersect(line, Vec3::X, Vec3::ZERO, Vec3::Z, r, 2e-4).unwrap();
        assert_eq!(merged.len(), 1);
        assert!((merged[0] - 1e-3).abs() < 1e-15);
        let hits = line_coplanar_circle_intersect_distinct(
            line,
            Vec3::X,
            Vec3::ZERO,
            Vec3::Z,
            r,
            2e-4,
            5e-6,
            0.0,
        )
        .unwrap();
        assert_eq!(hits.len(), 2);
        for t in hits {
            let p = line + t * Vec3::X;
            assert!((p.length() - r).abs() < 1e-15, "{t}");
        }
    }

    /// A contact at the tolerance is one decision whichever copy of the circles a site has.
    /// A boss of radius 2.4 at x = 17.60001 on the flat top (z = 15) of a ball of radius 25
    /// cut at that height (stress corpus S0051) overhangs the rim, a circle of radius 20, by
    /// exactly the contact tolerance, 1e-5. The boolean meets that pair as the edges' own
    /// circles and as the faces' intersection curves, whose centres and radii differ by a
    /// few roundings: the overlap read 9.99999999962e-6 from one copy and 1.0000000000673e-5
    /// from another, so one site touched where another crossed. Every copy now touches,
    /// at the point midway, 5e-6 past the rim, and so does a line exactly the tolerance
    /// inside a circle; an overlap proved past the tolerance (by 1e-11) crosses at every
    /// copy, `2√(2δ r1 r2 / (r1 − r2))` = 0.0148 apart to first order.
    #[test]
    fn a_contact_at_the_tolerance_is_one_decision_at_every_copy() {
        let boss = (v(17.60001, 0.0, 15.0), 2.4);
        let copies = [
            (
                v(
                    -4.139_201_635_374_940_5e-14,
                    -1.024_462_510_578_263_2e-14,
                    14.999_999_999_999_964,
                ),
                20.000_000_000_000_004,
            ),
            (
                v(-1.065_814_103_640_150_3e-14, 0.0, 15.0),
                20.000_000_000_000_001,
            ),
            (v(0.0, 0.0, 15.0), 20.0),
        ];
        for (centre, radius) in copies {
            for (c1, r1, c2, r2) in [
                (centre, radius, boss.0, boss.1),
                (boss.0, boss.1, centre, radius),
            ] {
                let hit = circle_coplanar_circle_intersect_in_contact(
                    Vec3::Z,
                    c1,
                    r1,
                    c2,
                    r2,
                    1e-5,
                    1e-5,
                )
                .unwrap();
                let CircleCircle::Tangent(p) = hit else {
                    panic!("{c1:?} r {r1} and {c2:?} r {r2}: {hit:?}, want a touch");
                };
                assert!(p.distance(v(20.000_005, 0.0, 15.0)) < 1e-9, "{p:?}");
            }
        }
        let past = v(17.600_010_000_01, 0.0, 15.0);
        let hit = circle_coplanar_circle_intersect_in_contact(
            Vec3::Z,
            v(0.0, 0.0, 15.0),
            20.0,
            past,
            2.4,
            1e-5,
            1e-5,
        )
        .unwrap();
        let CircleCircle::Crossing(p, q) = hit else {
            panic!("an overlap past the tolerance crosses: {hit:?}");
        };
        let delta: f64 = 1.000_001e-5;
        let chord = 2.0 * (2.0 * delta * 20.0 * 2.4 / (20.0 - 2.4)).sqrt();
        // (to first order in δ)
        assert!((p.distance(q) - chord).abs() < 1e-4 * chord, "{p:?} {q:?}");
        // a line the tolerance inside a circle of radius 20 about (17.6, 3, 15)
        let hits = line_coplanar_circle_intersect_distinct(
            v(0.0, 3.0 + 20.0 - 1e-5, 15.0),
            Vec3::X,
            v(17.6, 3.0, 15.0),
            Vec3::Z,
            20.0,
            1e-4,
            1e-5,
            1e-5,
        )
        .unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0] - 17.6).abs() < 1e-9, "{hits:?}");
    }

    /// A line tangent to a circle of radius 3 up to rounding (1e-12 inside) has a
    /// numerical chord of 4.9e-6, more than a point tolerance of 1e-6, but its
    /// midpoint is on the circle: one tangent point, as upstream gives.
    #[test]
    fn line_tangent_up_to_rounding_stays_one_point() {
        let r = 3.0;
        let line = v(-10.0, r - 1e-12, 0.0);
        let hits = line_coplanar_circle_intersect_distinct(
            line,
            Vec3::X,
            Vec3::ZERO,
            Vec3::Z,
            r,
            1e-5,
            1e-6,
            0.0,
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert!((hits[0] - 10.0).abs() < 1e-12);
    }

    /// WR-787 for a line: a line δ inside a circle below the contact tolerance (1e-5) touches
    /// it at the chord's midpoint, also where the chord `2√(2rδ)` passes the band of 2e-4
    /// (radius 10.5667 and δ = 5.8e-10 as in #14599, and radius 500 about a centre far from
    /// the origin). Without a contact tolerance (upstream's) and past it the two crossings
    /// stay, and so do those of a circle the line stays within the contact tolerance of all
    /// round (radius 3e-6).
    #[test]
    fn lines_overlapping_a_circle_below_the_contact_tolerance_touch() {
        let far = v(1e3, -2e3, 50.0);
        let hits = |c: Vec3, r: f64, delta: f64, contact: f64| {
            let line = c + v(-2.0 * r, r - delta, 0.0);
            let t = line_coplanar_circle_intersect_distinct(
                line,
                Vec3::X,
                c,
                Vec3::Z,
                r,
                2e-4,
                2e-5,
                contact,
            )
            .unwrap();
            (t, line)
        };
        for (c, r) in [(Vec3::ZERO, 10.566_666_676_584_8), (far, 500.0)] {
            for delta in [5.8e-10, 9.9e-6] {
                let (t, line) = hits(c, r, delta, 1e-5);
                assert_eq!(t.len(), 1, "r {r}, δ {delta}: {t:?}");
                let p = line + t[0] * Vec3::X;
                assert!(p.distance(c + v(0.0, r - delta, 0.0)) < 1e-9, "{p:?}");
            }
            for (delta, contact) in [(5.8e-10, 0.0), (2e-5, 1e-5)] {
                let (t, line) = hits(c, r, delta, contact);
                let [t0, t1] = t[..] else {
                    panic!("r {r}, δ {delta}, contact {contact}: two crossings expected, {t:?}");
                };
                let want = 2.0 * (2.0 * r * delta).sqrt();
                assert!(
                    ((t1 - t0) - want).abs() < 1e-2 * want,
                    "{} vs {want}",
                    t1 - t0
                );
                for t in [t0, t1] {
                    let p = line + t * Vec3::X;
                    assert!((p.distance(c) - r).abs() < 1e-9, "{p:?}");
                }
            }
        }
        // a circle within the contact tolerance of the line all round, with a band below
        // its size
        let t = line_coplanar_circle_intersect_distinct(
            v(-1e-5, 1e-7, 0.0),
            Vec3::X,
            Vec3::ZERO,
            Vec3::Z,
            3e-6,
            1e-7,
            1e-8,
            1e-5,
        )
        .unwrap();
        assert_eq!(t.len(), 2, "{t:?}");
    }

    #[test]
    fn sphere_and_planes() {
        let r = line_intersect_sphere(v(-5., 0., 0.), Vec3::X, Vec3::ZERO, 1.0, 1e-6).unwrap();
        assert_eq!(r, LineSphere::Through(4.0, 6.0));
        let r = line_intersect_sphere(v(-5., 2., 0.), Vec3::X, Vec3::ZERO, 1.0, 1e-6).unwrap();
        assert_eq!(r, LineSphere::Miss);
        assert!(line_intersect_sphere(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, 1.0, 1e-6).is_err());
        let p = intersect_three_planes(
            v(1., 0., 0.),
            Vec3::X,
            v(0., 2., 0.),
            Vec3::Y,
            v(0., 0., 3.),
            Vec3::Z,
        )
        .unwrap();
        assert_eq!(p, v(1., 2., 3.));
        assert!(intersect_three_planes(
            Vec3::ZERO,
            Vec3::X,
            Vec3::ZERO,
            Vec3::X,
            Vec3::ZERO,
            Vec3::Z
        )
        .is_err());
        assert_eq!(
            plane_point_distance(Vec3::ZERO, Vec3::Z, v(1., 1., -2.)).unwrap(),
            2.0
        );
        assert!(plane_point_distance(Vec3::ZERO, v(0., 0., 2.), Vec3::Z).is_err());
        assert_eq!(
            point_project_to_plane(v(1., 1., 5.), Vec3::ZERO, v(0., 0., 2.)),
            v(1., 1., 0.)
        );
        let a2p = Axis2Placement::new(v(1., 1., 1.), Vec3::X, Vec3::Y);
        let p = plane_evaluate_point(&a2p, Point2::new(2., 3.));
        assert_eq!(p, v(3., 4., 1.));
        assert_eq!(plane_drop_point(&a2p, p), Point2::new(2., 3.));
    }

    #[test]
    fn start_plane() {
        let a2p = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let sweep = Extent1d::from_min_max(0.0, 360.0);
        let r = transform_point_to_start_plane(v(0., 2., 1.), &a2p, &sweep, 1e-6, true).unwrap();
        assert_eq!(r.angles_deg.len(), 1);
        assert!((r.angles_deg[0] - 90.0).abs() < 1e-12);
        assert!((r.point - v(2., 0., 1.)).length() < 1e-12);
        let r = transform_point_to_start_plane(v(2., 0., 1.), &a2p, &sweep, 1e-6, true).unwrap();
        assert_eq!(r.angles_deg, vec![0.0, 360.0]);
        let r = transform_point_to_start_plane(v(0., 0., 1.), &a2p, &sweep, 1e-6, true).unwrap();
        assert_eq!(r.angles_deg, vec![0.0, 360.0]);
    }

    #[test]
    fn best_fit() {
        let r = best_fit_point_to_points(&[], 1e-6);
        assert_eq!(r.set_type, PointSetType::Void);
        let pts = [v(0., 0., 0.), v(1., 0., 0.), v(2., 0., 0.), v(3., 0., 0.)];
        let l = best_fit_line_to_points(&pts, 1e-6).unwrap();
        // WR-10: the line runs along the points (pinned v1.0.1 gave a perpendicular
        // direction and called them scattered).
        assert_eq!(l.set_type, PointSetType::Linear);
        assert!(l.line_vec.x.abs() > 1.0 - 1e-12);
        assert!(l.max_line_gap <= 1e-15);
        assert!(l.m.is_some());
        let pts = [v(0., 0., 0.), v(1., 0., 0.), v(0., 1., 0.)];
        let l = best_fit_line_to_points(&pts, 1e-6).unwrap();
        assert_eq!(l.set_type, PointSetType::Scattered);
    }

    #[test]
    fn small_matrices() {
        let m = [[2.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 8.0]];
        assert_eq!(copy_3x3(&m), m);
        assert_eq!(determinate_3x3(2., 0., 0., 0., 4., 0., 0., 0., 8.), 64.0);
        let inv = inverse_3x3(&m[0], &m[1], &m[2]).unwrap();
        assert_eq!(inv, [[0.5, 0.0, 0.0], [0.0, 0.25, 0.0], [0.0, 0.0, 0.125]]);
        assert!(inverse_3x3(&[1., 0., 0.], &[1., 0., 0.], &[0., 0., 1.]).is_err());
        let mut id4 = [[0.0; 4]; 4];
        for (i, row) in id4.iter_mut().enumerate() {
            row[i] = 2.0;
        }
        assert_eq!(determinate_4x4(&id4), 16.0);
        assert_eq!(copy_4x4(&id4), id4);
        assert_eq!(determinant_3_vectors(Vec3::X, Vec3::Y, Vec3::Z), 1.0);
        assert_eq!(
            vec_triple_product(&[1., 0., 0.], &[0., 1., 0.], &[0., 0., 1.]),
            1.0
        );
        assert_eq!(
            &*solve_quadratic_eqn(&[-1.0, 0.0, 1.0], 1e-12),
            &[1.0, -1.0]
        );
    }

    #[test]
    fn derivs() {
        // f(u, v) = (u, v, u*v): layout [u][v] with hu = hv = 1.
        let d = [Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::Z];
        let r = directional_derivs(Vec2::new(3.0, 0.0), 1, 1, &d).unwrap();
        assert_eq!(r, vec![Vec3::ZERO, Vec3::X]);
        assert!(directional_derivs(Vec2::new(1.0, 0.0), 2, 2, &d).is_err());
        let mut vd = vec![Vec3::ZERO; 8];
        vd[4] = Vec3::X; // Du
        vd[2] = Vec3::Y; // Dv
        vd[1] = Vec3::Z; // Dw
        let r = vol_directional_derivs(v(0., 0., 2.), 1, &vd).unwrap();
        assert_eq!(r, vec![Vec3::ZERO, Vec3::Z]);
    }

    #[test]
    fn derivs_address_overflow() {
        let surface_op = "geom::geom_utility::p1::directional_derivs";
        let volume_op = "geom::geom_utility::p1::vol_directional_derivs";
        assert_eq!(
            directional_derivs(Vec2::new(1.0, 0.0), 1, usize::MAX, &[Vec3::ZERO; 2]),
            Err(invalid(surface_op, "derivative index overflow"))
        );
        assert_eq!(
            vol_directional_derivs(Vec3::Z, usize::MAX, &[Vec3::ZERO; 4]),
            Err(invalid(volume_op, "derivative index overflow"))
        );
        let k = 1usize << (usize::BITS / 2);
        assert_eq!(
            vol_directional_derivs(Vec3::Z, k, &[Vec3::ZERO]),
            Err(invalid(volume_op, "derivative index overflow"))
        );
        // Zero coefficients still consume the same derivative entries.
        assert_eq!(
            directional_derivs(Vec2::ZERO, 1, usize::MAX, &[Vec3::ZERO; 2]),
            Err(invalid(surface_op, "derivative index overflow"))
        );
        // Surface position is read before its branch-local stride arithmetic.
        assert_eq!(
            directional_derivs(Vec2::ZERO, 1, usize::MAX, &[]),
            Err(invalid(surface_op, "derivative array too short"))
        );
        // Volume checks n+1 before reading position, but not unused products.
        assert_eq!(
            vol_directional_derivs(Vec3::ZERO, usize::MAX, &[]),
            Err(invalid(volume_op, "derivative index overflow"))
        );
        assert_eq!(
            vol_directional_derivs(Vec3::ZERO, k, &[]),
            Err(invalid(volume_op, "derivative array too short"))
        );
    }

    #[test]
    fn derivs_position_short_and_zero_directions() {
        let p = v(7.0, -2.0, 5.0);
        let surface_op = "geom::geom_utility::p1::directional_derivs";
        let volume_op = "geom::geom_utility::p1::vol_directional_derivs";
        for (hu, hv) in [(0, 0), (0, usize::MAX), (usize::MAX, 0), (0, 4), (4, 0)] {
            assert_eq!(directional_derivs(Vec2::ZERO, hu, hv, &[p]), Ok(vec![p]));
            assert_eq!(
                directional_derivs(Vec2::ZERO, hu, hv, &[]),
                Err(invalid(surface_op, "derivative array too short"))
            );
        }
        assert_eq!(vol_directional_derivs(Vec3::ZERO, 0, &[p]), Ok(vec![p]));
        assert_eq!(
            vol_directional_derivs(Vec3::ZERO, 0, &[]),
            Err(invalid(volume_op, "derivative array too short"))
        );
        for order in 1..=4 {
            assert_eq!(
                directional_derivs(Vec2::ZERO, order, order, &[p]),
                Err(invalid(surface_op, "derivative array too short"))
            );
            assert_eq!(
                vol_directional_derivs(Vec3::ZERO, order, &[p]),
                Err(invalid(volume_op, "derivative array too short"))
            );
        }
        let mut surface = [v(2.0, 3.0, 4.0); 16];
        surface[0] = p;
        assert_eq!(
            directional_derivs(Vec2::ZERO, 3, 3, &surface),
            Ok(vec![p, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO])
        );
        let volume = [v(2.0, 3.0, 4.0); 64];
        assert_eq!(
            vol_directional_derivs(Vec3::ZERO, 3, &volume),
            vol_directional_derivs(Vec3::Z, 3, &volume)
        );
        assert_eq!(
            vol_directional_derivs(Vec3::ZERO, 3, &volume).unwrap(),
            vec![volume[0]; 4]
        );
    }

    fn mixed_deriv(u: usize, v: usize, w: usize) -> Vec3 {
        let (u, v, w) = (u as f64, v as f64, w as f64);
        Vec3::new(
            1.0 + u + 4.0 * v + 16.0 * w,
            2.0 + u * v + w,
            3.0 + u - v * w,
        )
    }

    #[test]
    fn derivs_surface_mixed_orders_and_strides() {
        let dir = Vec2::new(3.0, -4.0);
        let unit = dir.unitize().unwrap();
        let (x, y) = (unit.x, unit.y);
        let d = |u, v| mixed_deriv(u, v, 0);
        let expected = [
            d(0, 0),
            x * d(1, 0) + y * d(0, 1),
            x * x * d(2, 0) + 2.0 * x * y * d(1, 1) + y * y * d(0, 2),
            x * x * x * d(3, 0)
                + 3.0 * x * x * y * d(2, 1)
                + 3.0 * x * y * y * d(1, 2)
                + y * y * y * d(0, 3),
        ];
        // Order four is a Rust layout control, not an upstream order-four guarantee.
        for (hu, hv) in [(1, 1), (2, 2), (3, 3), (4, 4), (1, 4), (4, 2)] {
            let mut buffer = [Vec3::ZERO; 25];
            for u in 0..=hu {
                for v in 0..=hv {
                    buffer[u * (hv + 1) + v] = d(u, v);
                }
            }
            let order = hu.min(hv).min(3);
            // Only the consumed prefix is needed, not the full declared rectangle.
            let end = order * (hv + 1) + 1;
            assert_eq!(
                directional_derivs(dir, hu, hv, &buffer[..end]).unwrap(),
                expected[..=order]
            );
        }
    }

    #[test]
    fn derivs_volume_mixed_orders_and_strides() {
        let dir = v(2.0, -3.0, 6.0);
        let unit = dir.unitize_or_z();
        let (x, y, z) = (unit.x, unit.y, unit.z);
        let d = mixed_deriv;
        let expected = [
            d(0, 0, 0),
            x * d(1, 0, 0) + y * d(0, 1, 0) + z * d(0, 0, 1),
            x * x * d(2, 0, 0)
                + 2.0 * x * y * d(1, 1, 0)
                + 2.0 * x * z * d(1, 0, 1)
                + y * y * d(0, 2, 0)
                + 2.0 * y * z * d(0, 1, 1)
                + z * z * d(0, 0, 2),
            x * x * x * d(3, 0, 0)
                + 3.0 * x * x * y * d(2, 1, 0)
                + 3.0 * x * x * z * d(2, 0, 1)
                + 3.0 * x * y * y * d(1, 2, 0)
                + 6.0 * x * y * z * d(1, 1, 1)
                + 3.0 * x * z * z * d(1, 0, 2)
                + y * y * y * d(0, 3, 0)
                + 3.0 * y * y * z * d(0, 2, 1)
                + 3.0 * y * z * z * d(0, 1, 2)
                + z * z * z * d(0, 0, 3),
        ];
        // Order four preserves the existing Rust stride, not an upstream guarantee.
        for order in 1usize..=4 {
            let n1 = order + 1;
            let mut buffer = [Vec3::ZERO; 125];
            for u in 0..=order {
                for v in 0..=order {
                    for w in 0..=order {
                        buffer[(u * n1 + v) * n1 + w] = d(u, v, w);
                    }
                }
            }
            let consumed_order = order.min(3);
            let end = consumed_order * n1 * n1 + 1;
            assert_eq!(
                vol_directional_derivs(dir, order, &buffer[..end]).unwrap(),
                expected[..=consumed_order]
            );
        }
    }

    #[test]
    fn misc() {
        assert!(cones_are_disjoint_perpen(Vec3::X, 0.1, Vec3::X, 0.1));
        assert!(!cones_are_disjoint_perpen(Vec3::X, 0.1, Vec3::Y, 0.1));
        let mut s = vec![1.0, 3.0];
        let mut ix = vec![0, 1];
        add_sorted(2.0, 7, true, &mut s, Some(&mut ix));
        assert_eq!(s, vec![1.0, 2.0, 3.0]);
        assert_eq!(ix, vec![0, 7, 1]);
        let mut a = [5.0, -1.0, 3.0, 3.0, 0.0, 9.0, -7.0];
        shell_sort_double_array(&mut a);
        assert_eq!(a, [-7.0, -1.0, 0.0, 3.0, 3.0, 5.0, 9.0]);
        assert!(double_less_than(1.0, 2.0));
        assert!(is_dog_leg(
            Vec2::new(0., 0.),
            Vec2::new(0., 1.),
            Vec2::new(3., 1.),
            Vec2::new(3., 2.),
            35.0,
            45.0
        ));
        let mut pts = Vec::new();
        add_point(&mut pts, 1e-6, Vec3::ZERO).unwrap();
        add_point(&mut pts, 1e-6, Vec3::ZERO).unwrap();
        add_point(&mut pts, 1e-6, Vec3::X).unwrap();
        assert!(add_point(&mut pts, 1e-6, Vec3::Y).is_err());
        assert_eq!(pts.len(), 2);
        let mut cp = ClosestPoints::default();
        cp.add(2.0, 0.1, 0.2, 1e-3);
        cp.add(1.0, 0.3, 0.4, 1e-3);
        assert_eq!(cp.count, 1);
        assert_eq!(cp.distances[0], 1.0);
        cp.add(1.0005, 0.5, 0.6, 1e-3);
        assert_eq!(cp.count, 2);
        let (p1, p2) = circle_find_silhouette_points(Vec3::ZERO, Vec3::Z, 1.0, false, Vec3::X)
            .unwrap()
            .unwrap();
        assert_eq!((p1, p2), (Vec3::Y, -Vec3::Y));
        assert!(
            circle_find_silhouette_points(Vec3::ZERO, Vec3::Z, 1.0, true, v(0.5, 0., 1.))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn wr11_perspective_origin_circle_to_eye_sign() {
        let c = Vec3::ZERO;
        let n = Vec3::Z;
        let r = 1.0;
        let eye = v(2.0, 0.0, 3.0);
        let half_rt3 = 3.0f64.sqrt() * 0.5;

        let fixed = circle_find_silhouette_points(c, n, r, true, eye);
        let (p1, p2) = fixed.unwrap().unwrap();
        assert!((p1 - v(0.5, half_rt3, 0.0)).length() < 1e-14);
        assert!((p2 - v(0.5, -half_rt3, 0.0)).length() < 1e-14);
        for p in [p1, p2] {
            assert!(p.x > 0.0);
            assert!(((p - c).length() - r).abs() < 1e-14);
            assert!((p - c).dot(n).abs() < 1e-14);
            assert!((p - eye).dot(p - c).abs() < 1e-14);
        }
    }

    #[test]
    fn wr11_perspective_translated_tilted_circle_and_non_unit_normal() {
        let c = v(10.0, -4.0, 3.0);
        let n_unit = v(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0);
        let n_scaled = v(2.0, 4.0, 4.0);
        let u1 = v(2.0 / 3.0, -2.0 / 3.0, 1.0 / 3.0);
        let v1 = v(2.0 / 3.0, 1.0 / 3.0, -2.0 / 3.0);
        let r = 3.0;
        let eye = c + 5.0 * u1 + 7.0 * n_unit;

        let fixed = circle_find_silhouette_points(c, n_unit, r, true, eye);
        let (p1, p2) = fixed.unwrap().unwrap();
        let exp1 = c + r * (0.6 * u1 + 0.8 * v1);
        let exp2 = c + r * (0.6 * u1 - 0.8 * v1);
        assert!((p1 - exp1).length() < 1e-13);
        assert!((p2 - exp2).length() < 1e-13);
        for p in [p1, p2] {
            assert!(((p - c).length() - r).abs() < 1e-13);
            assert!((p - c).dot(n_unit).abs() < 1e-13);
            assert!((p - eye).dot(p - c).abs() < 1e-13);
        }

        let scaled = circle_find_silhouette_points(c, n_scaled, r, true, eye);
        let (s1, s2) = scaled.unwrap().unwrap();
        assert!((s1 - p1).length() < 1e-13);
        assert!((s2 - p2).length() < 1e-13);
    }

    #[test]
    fn wr11_inside_radius_parallel_and_degenerate() {
        let c = v(10.0, -4.0, 3.0);
        let n = v(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0);
        let u1 = v(2.0 / 3.0, -2.0 / 3.0, 1.0 / 3.0);
        let r = 3.0;

        for dist in [0.0, 1.5, r] {
            let inside_eye = c + dist * u1 + 4.0 * n;
            let on = circle_find_silhouette_points(c, n, r, true, inside_eye);
            assert_eq!(on.unwrap(), None);
        }

        let far_eye = c + 5.0 * u1 + 4.0 * n;
        let zero_n = circle_find_silhouette_points(c, Vec3::ZERO, r, true, far_eye);
        assert_eq!(zero_n.unwrap(), None);
        let neg_r = circle_find_silhouette_points(c, n, -1.0, true, far_eye);
        assert_eq!(neg_r.unwrap(), None);

        let view_dir = v(1.0, -0.5, 0.25);
        let par_on = circle_find_silhouette_points(c, n, r, false, view_dir);
        let (q1, q2) = par_on.unwrap().unwrap();
        for q in [q1, q2] {
            assert!(((q - c).length() - r).abs() < 1e-13);
            assert!((q - c).dot(n).abs() < 1e-13);
            assert!((q - c).dot(view_dir).abs() < 1e-13);
        }
        let par_axis = circle_find_silhouette_points(c, n, r, false, n);
        assert_eq!(par_axis.unwrap(), None);

        assert!(circle_find_silhouette_points(c, n, r, true, far_eye)
            .unwrap()
            .is_some());
    }

    /// WR-10: collinear points along each axis are Linear, along the points; pinned
    /// v1.0.1 returned the perpendicular `perp_v101` with gap 3 and called them
    /// Scattered (Planar for the plane fit).
    #[test]
    fn wr10_axis_aligned_collinear_points() {
        use crate::geom::geom_utility::p2::best_fit_plane_to_points;

        let tol = 1e-6;
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let pts = [-3.0 * axis, Vec3::ZERO, 3.0 * axis];

            let line = best_fit_line_to_points(&pts, tol).unwrap();
            assert_eq!(line.set_type, PointSetType::Linear);
            assert!(line.line_vec.dot(axis).abs() > 1.0 - 1e-12);
            assert!(line.max_line_gap <= 1e-15);

            let plane = best_fit_plane_to_points(&pts, tol).unwrap();
            assert_eq!(plane.set_type, PointSetType::Linear);
            assert!(plane.normal.dot(axis).abs() > 1.0 - 1e-12);
            assert!(plane.max_plane_gap <= 1e-15);
        }

        // Asymmetric translated X-axis collinear set (pinned v1.0.1: +z, gap 8/3).
        let shift = v(5.0, -4.0, 2.0);
        let asym = [shift - 2.0 * Vec3::X, shift, shift + 3.0 * Vec3::X];
        let asym_line = best_fit_line_to_points(&asym, tol).unwrap();
        assert_eq!(asym_line.set_type, PointSetType::Linear);
        assert!(asym_line.line_vec.dot(Vec3::X).abs() > 1.0 - 1e-12);
        assert!(asym_line.max_line_gap <= 1e-15);

        // Void and PointSized early exits.
        let void = best_fit_line_to_points(&[], tol).unwrap();
        assert_eq!(void.set_type, PointSetType::Void);
        let tiny = [v(1.0, 2.0, 3.0), v(1.0 + 1e-8, 2.0, 3.0)];
        let tiny_line = best_fit_line_to_points(&tiny, tol).unwrap();
        assert_eq!(tiny_line.set_type, PointSetType::PointSized);
        assert_eq!(tiny_line.line_vec, Vec3::ZERO);
        assert!(tiny_line.m.is_none());
    }

    /// The sum of squared orthogonal distances from `pts` to the line through their
    /// centroid along unit `dir`, recomputed from the points.
    fn squared_residual(pts: &[Point3], dir: Vec3) -> f64 {
        let c = pts.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / pts.len() as f64);
        pts.iter()
            .map(|p| {
                let d = *p - c;
                d.dot(d) - d.dot(dir) * d.dot(dir)
            })
            .sum()
    }

    /// WR-10 (golden `best_fit_line_rect`, a 10 x 6 rectangle): the line runs along the
    /// long side, gap 3, and no other direction has a smaller squared residual. Pinned
    /// v1.0.1 returned the short side, gap 5.83.
    #[test]
    fn wr10_rectangle_line_minimises_squared_residual() {
        let rect = [
            v(0.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(10.0, 6.0, 0.0),
            v(0.0, 6.0, 0.0),
        ];
        let line = best_fit_line_to_points(&rect, 1e-6).unwrap();
        assert_eq!(line.set_type, PointSetType::Scattered);
        assert!(line.line_vec.dot(Vec3::X).abs() > 1.0 - 1e-12);
        assert!((line.max_line_gap - 3.0).abs() < 1e-12);
        let best = squared_residual(&rect, line.line_vec);
        for i in 0..360 {
            let a = f64::from(i).to_radians();
            let dir = v(det::cos(a), det::sin(a), 0.0);
            assert!(best <= squared_residual(&rect, dir) + 1e-9);
        }
        assert!(best < squared_residual(&rect, Vec3::Y));
    }

    #[test]
    fn wr10_general_oblique_collinear_and_noisy_line() {
        use crate::geom::geom_utility::p2::best_fit_plane_to_points;

        // Oblique collinear line where all off-diagonal entries of M are non-zero.
        let dir = v(2.0, 1.0, -3.0);
        let unit_dir = dir.unitize().unwrap();
        let origin = v(4.0, -1.5, 2.0);
        let pts = [-2.0, -0.5, 1.0, 3.5].map(|t| origin + t * dir);

        let line = best_fit_line_to_points(&pts, 1e-6).unwrap();
        let m = line.m.as_ref().unwrap();
        assert!(m.at(0, 1).unwrap().abs() > 1.0);
        assert!(m.at(0, 2).unwrap().abs() > 1.0);
        assert!(m.at(1, 2).unwrap().abs() > 1.0);
        assert_eq!(line.set_type, PointSetType::Linear);
        assert!(line.line_vec.dot(unit_dir).abs() > 1.0 - 1e-12);
        assert!(line.max_line_gap < 1e-14);

        let plane = best_fit_plane_to_points(&pts, 1e-6).unwrap();
        assert_eq!(plane.set_type, PointSetType::Linear);
        assert!(plane.normal.dot(unit_dir).abs() > 1.0 - 1e-12);
        assert!(plane.max_plane_gap < 1e-14);

        // Noisy near-collinear points with orthogonal perturbation eps = 1e-4.
        let perp = dir.cross(Vec3::Y).unitize().unwrap();
        let eps = 1e-4;
        let noisy = [
            origin - 10.0 * unit_dir + eps * perp,
            origin - 5.0 * unit_dir - eps * perp,
            origin + 5.0 * unit_dir - eps * perp,
            origin + 10.0 * unit_dir + eps * perp,
        ];
        let noisy_tight = best_fit_line_to_points(&noisy, 1e-5).unwrap();
        assert_eq!(noisy_tight.set_type, PointSetType::Scattered);
        assert!(noisy_tight.line_vec.dot(unit_dir).abs() > 1.0 - 1e-12);
        assert!((noisy_tight.max_line_gap - eps).abs() < 1e-13);

        let noisy_loose = best_fit_line_to_points(&noisy, 2e-4).unwrap();
        assert_eq!(noisy_loose.set_type, PointSetType::Linear);
        assert!(noisy_loose.line_vec.dot(unit_dir).abs() > 1.0 - 1e-12);
        assert!((noisy_loose.max_line_gap - eps).abs() < 1e-13);

        // Tilted planar rectangle on x + 2y - z = 4: BestFitLine.m stays unmodified
        // so best_fit_plane_to_points recovers the exact plane normal.
        let n_unit = v(1.0, 2.0, -1.0).unitize().unwrap();
        let u1 = v(2.0, -1.0, 0.0).unitize().unwrap();
        let u2 = n_unit.cross(u1);
        let center = v(1.0, 1.0, -1.0);
        let rect = [
            center - 4.0 * u1 - 1.5 * u2,
            center + 4.0 * u1 - 1.5 * u2,
            center + 4.0 * u1 + 1.5 * u2,
            center - 4.0 * u1 + 1.5 * u2,
        ];
        let rect_line = best_fit_line_to_points(&rect, 1e-6).unwrap();
        assert_eq!(rect_line.set_type, PointSetType::Scattered);
        assert!(rect_line.line_vec.dot(u1).abs() > 1.0 - 1e-12);

        let rect_plane = best_fit_plane_to_points(&rect, 1e-6).unwrap();
        assert_eq!(rect_plane.set_type, PointSetType::Planar);
        assert!(rect_plane.normal.dot(n_unit).abs() > 1.0 - 1e-12);
        assert!(rect_plane.max_plane_gap < 1e-13);
    }
}
