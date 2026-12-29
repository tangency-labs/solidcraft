//! Datums: the planes, lines and points a model is laid out on, constructed from other
//! geometry (two planes' line, three planes' point, the plane through three points, a face's
//! axis, the point a fraction of the way along a curve). Each construction decides whether its
//! input has one answer from the model's tolerances ([`Tolerances`]) and refuses it with a typed
//! [`DatumFailure`] when it has none (parallel planes, collinear points, a point on an axis).
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust               | Upstream |
//! |--------------------|----------|
//! | [`Line`]           | (none)   |
//! | [`Plane`]          | (none)   |
//! | [`Circle`]         | (none)   |
//! | [`Analytic`]       | (none)   |
//! | [`Tolerances`]     | (none)   |
//! | [`extent`]         | (none)   |
//! | [`tilt_within`]    | (none)   |
//! | [`surface`]        | (none)   |
//! | [`curve`]          | (none)   |
//! | [`Line::new`]      | (none)   |
//! | [`Plane::from_axes`] | (none) |
//! | [`Plane::from_normal`] | (none) |
//! | [`Plane::new`]     | (none)   |
//! | [`line_through_points`] | (none) |
//! | [`planes_meet`]    | (none)   |
//! | [`three_planes`]   | (none)   |
//! | [`line_meets_plane`] | (none) |
//! | [`lines_closest`]  | (none)   |
//! | [`plane_through_lines`] | (none) |
//! | [`plane_through_points`] | (none) |
//! | [`plane_through_line_and_point`] | (none) |
//! | [`midplane`]       | (none)   |
//! | [`plane_perpendicular_through_line`] | (none) |
//! | [`plane_square_to_line`] | (none) |
//! | [`plane_through_point`] | (none) |
//! | [`plane_at_angle`] | (none)   |
//! | [`plane_along_path`] | (none) |
//! | [`AxisFrame`]      | (none)   |
//! | [`axis_directions`] | (none)  |
//! | [`line_offset`]    | (none)   |
//! | [`line_at_angle`]  | (none)   |
//! | [`centroid`]       | (none)   |
//! | [`nearest_point`]  | (none)   |
//!
//! The free constructions are in this file; a surface's foot, normal and facing point are in
//! [`surface`]; a curve's line, circle and the point at a fraction of its length in [`curve`].
//!
//! Deviations: no upstream counterpart. No recursion.

pub use crate::error::datum::DatumFailure;
use crate::geom::tol::{context_zone_tol_3d, model_size_estimate, SmallTopoType};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;

pub mod curve;
pub mod surface;

/// A line: a point of it and its unit direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// A point of the line.
    pub origin: Point3,
    /// Its unit direction.
    pub direction: Vec3,
}

/// A plane with a frame: a point of it, its unit normal and a unit x axis in it, square to the
/// normal. Its y axis is `normal × x` ([`Plane::y`]), so (x, y, normal) is right-handed. Each
/// construction says which frame it gives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    /// A point of the plane: the frame's origin.
    pub origin: Point3,
    /// Its unit normal.
    pub normal: Vec3,
    /// The frame's unit x axis, in the plane.
    pub x: Vec3,
}

impl Plane {
    /// The frame's y axis, `normal × x`.
    #[must_use]
    pub fn y(&self) -> Vec3 {
        self.normal.cross(self.x)
    }
}

/// A circle: its centre, the unit normal of its plane and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    /// The centre.
    pub centre: Point3,
    /// The unit normal of the circle's plane: a curve runs counter-clockwise about it.
    pub axis: Vec3,
    /// The radius.
    pub radius: f64,
}

/// An analytic surface by its parameters, directions unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Analytic {
    /// The plane through `point` with unit normal `normal`.
    Plane {
        /// A point of the plane.
        point: Point3,
        /// Its unit normal.
        normal: Vec3,
    },
    /// The cylinder of radius `radius` about the line through `origin` along `axis`.
    Cylinder {
        /// A point of the axis.
        origin: Point3,
        /// The unit axis.
        axis: Vec3,
        /// The radius.
        radius: f64,
    },
    /// The cone with apex `apex`, unit axis `axis` pointing into the cone, and half-angle
    /// `half_angle` (radians, in (0, π/2)).
    Cone {
        /// The apex.
        apex: Point3,
        /// The unit axis, pointing into the cone.
        axis: Vec3,
        /// The half-angle, in radians.
        half_angle: f64,
    },
    /// The sphere of radius `radius` about `centre`.
    Sphere {
        /// The centre.
        centre: Point3,
        /// The radius.
        radius: f64,
    },
    /// The torus about the line through `centre` along `axis`: its ring (major) and tube
    /// (minor) radii.
    Torus {
        /// The centre of the ring.
        centre: Point3,
        /// The unit axis.
        axis: Vec3,
        /// The ring's radius.
        major: f64,
        /// The tube's radius.
        minor: f64,
    },
}

/// The tolerances a datum construction decides with: `linear`, a length, for points that
/// coincide, points on one line, a point on an axis and lines in one plane; and `reach`, the
/// model's size, over which a tilt is read ([`extent`], [`tilt_within`]).
///
/// There is no angle tolerance. A direction is parallel or square to another when the tilt
/// between them (the sine of the angle off parallel or off square), carried across the region
/// the datum is used in, stays within `linear`: no point of one leaves the other's tolerance band
/// there. This is the rule of [`crate::geom::plane_height`] (a tilt is a length over an extent),
/// not a fixed angle. A fixed angle would refuse two planes that meet in a well-defined line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerances {
    /// The linear tolerance.
    pub linear: f64,
    /// The model's size: how far past its given points a datum is used.
    pub reach: f64,
}

impl Tolerances {
    /// The model's: its zone tolerance ([`context_zone_tol_3d`]) and its size estimate
    /// ([`model_size_estimate`]).
    #[must_use]
    pub fn of_model(k: &Kernel) -> Self {
        Self {
            linear: context_zone_tol_3d(k, None, SmallTopoType::NormalSize),
            reach: model_size_estimate(k),
        }
    }
}

/// The extent a tilt between the inputs' directions is read over: the diagonal of the box that
/// holds `points` (the inputs' given points: plane origins, line origins, points), at least
/// `tol.linear`, grown by `tol.reach`, the model's size.
#[must_use]
pub fn extent(points: &[Point3], tol: &Tolerances) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points {
        for (i, c) in [p.x, p.y, p.z].into_iter().enumerate() {
            if let (Some(l), Some(h)) = (lo.get_mut(i), hi.get_mut(i)) {
                *l = l.min(c);
                *h = h.max(c);
            }
        }
    }
    let [lx, ly, lz] = lo;
    let [hx, hy, hz] = hi;
    let diagonal = if points.is_empty() {
        0.0
    } else {
        Vec3::new(hx - lx, hy - ly, hz - lz).length()
    };
    diagonal.max(tol.linear) + tol.reach
}

/// Whether a tilt whose sine is `sine` moves a point by at most `tol.linear` across `extent`
/// ([`extent`]): `|sine| extent <= linear`. Directions whose tilt is within it are parallel (for
/// the sine of the angle between them) or square (for the cosine). A comparison with NaN is not
/// within.
#[must_use]
pub fn tilt_within(sine: f64, extent: f64, tol: &Tolerances) -> bool {
    sine.abs() * extent <= tol.linear
}

// ---- the free constructions ------------------------------------------------------------

use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::geom_utility::p1;
use crate::math::det;

/// Refuses a coordinate that is not finite: a datum is built from finite numbers only.
fn check_finite(points: &[Point3], op: &'static str) -> Result<()> {
    let finite = points
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
    if finite {
        Ok(())
    } else {
        Err(SolidError::invalid_input(op, "a coordinate not finite"))
    }
}

/// The unit vector along `v`, or [`DatumFailure::NoDirection`] when `v` is the zero vector (or
/// not finite). A short vector is a direction like any other: the tolerance has already decided
/// what is too short, so no second length cut is made here ([`Vec3::length_and_unit`]).
pub(super) fn unit_or_no_direction(v: Vec3, op: &'static str) -> Result<Vec3> {
    v.length_and_unit()
        .map(|(_, unit)| unit)
        .ok_or_else(|| SolidError::datum(op, DatumFailure::NoDirection))
}

/// Whether two unit directions are parallel over `ext` ([`tilt_within`] of their cross product).
fn parallel(u: Vec3, v: Vec3, ext: f64, tol: &Tolerances) -> bool {
    tilt_within(u.cross(v).length(), ext, tol)
}

impl Line {
    /// A line through `origin` along `direction` (normalised): the caller's frame.
    ///
    /// # Errors
    /// [`DatumFailure::NoDirection`] when `direction` has no length; `invalid_input` for a
    /// coordinate not finite.
    pub fn new(origin: Point3, direction: Vec3) -> Result<Self> {
        const OP: &str = "geom::datum::Line::new";
        check_finite(&[origin, direction], OP)?;
        Ok(Self {
            origin,
            direction: unit_or_no_direction(direction, OP)?,
        })
    }
}

impl Plane {
    /// The plane with origin `origin`, x axis `x` (normalised) and normal `x × y`
    /// (normalised): the frame of two in-plane axes, in the caller's frame.
    ///
    /// # Errors
    /// [`DatumFailure::NoDirection`] when `x` or `x × y` has no length.
    pub fn from_axes(origin: Point3, x: Vec3, y: Vec3) -> Result<Self> {
        const OP: &str = "geom::datum::Plane::from_axes";
        check_finite(&[origin, x, y], OP)?;
        let x = unit_or_no_direction(x, OP)?;
        let normal = unit_or_no_direction(x.cross(y), OP)?;
        Ok(Self { origin, normal, x })
    }

    /// The plane through `origin` with unit normal `normal`. Its x axis is the second vector
    /// of `make_unit_ortho_vectors`, as [`Axis2Placement::from_plane`] picks it, so the frame
    /// is the kernel's own.
    ///
    /// # Errors
    /// [`DatumFailure::NoDirection`] when `normal` has no length.
    pub fn from_normal(origin: Point3, normal: Vec3) -> Result<Self> {
        const OP: &str = "geom::datum::Plane::from_normal";
        check_finite(&[origin, normal], OP)?;
        let normal = unit_or_no_direction(normal, OP)?;
        let [_, x, _] = normal.make_unit_ortho_vectors(None)?;
        Ok(Self { origin, normal, x })
    }

    /// The plane through `origin` with normal `normal` and x axis `x` made square to it:
    /// `x` is projected off the normal, then normalised. The frame is in the caller's frame.
    ///
    /// # Errors
    /// [`DatumFailure::NoDirection`] when `normal` has no length or `x` lies along it.
    pub fn new(origin: Point3, normal: Vec3, x: Vec3) -> Result<Self> {
        const OP: &str = "geom::datum::Plane::new";
        check_finite(&[origin, normal, x], OP)?;
        let normal = unit_or_no_direction(normal, OP)?;
        let x = unit_or_no_direction(x - normal * normal.dot(x), OP)?;
        Ok(Self { origin, normal, x })
    }
}

/// The line through `a` and `b`, from `a` along `b - a` (unit): the caller's frame.
///
/// # Errors
/// [`DatumFailure::CoincidentPoints`] when `a` and `b` are within `tol.linear`.
pub fn line_through_points(a: Point3, b: Point3, tol: &Tolerances) -> Result<Line> {
    const OP: &str = "geom::datum::line_through_points";
    check_finite(&[a, b], OP)?;
    if a.distance(b) <= tol.linear {
        return Err(SolidError::datum(OP, DatumFailure::CoincidentPoints));
    }
    Ok(Line {
        origin: a,
        direction: unit_or_no_direction(b - a, OP)?,
    })
}

/// The line where two planes meet, in the world frame. Its origin is the point of the line
/// the kernel's two-plane solve gives; its direction is `na × nb` (unit).
///
/// The planes are parallel when the tilt of their normals over the extent of their origins
/// stays within `tol.linear` ([`extent`]).
///
/// # Errors
/// [`DatumFailure::ParallelPlanes`] when the planes are parallel (they meet in no line, or
/// coincide).
pub fn planes_meet(a: &Plane, b: &Plane, tol: &Tolerances) -> Result<Line> {
    const OP: &str = "geom::datum::planes_meet";
    check_finite(&[a.origin, a.normal, b.origin, b.normal], OP)?;
    let ext = extent(&[a.origin, b.origin], tol);
    if parallel(a.normal, b.normal, ext, tol) {
        return Err(SolidError::datum(OP, DatumFailure::ParallelPlanes));
    }
    let direction = unit_or_no_direction(a.normal.cross(b.normal), OP)?;
    // The point of the line nearest the midpoint of the origins: the third plane is square to
    // the line through that midpoint.
    let origin = three_plane_point([
        (a.origin, a.normal),
        (b.origin, b.normal),
        ((a.origin + b.origin) * 0.5, direction),
    ])
    .ok_or_else(|| SolidError::datum(OP, DatumFailure::ParallelPlanes))?;
    Ok(Line { origin, direction })
}

/// The point common to three planes `n_i . (x - o_i) = 0`, by Cramer's rule:
/// `(d1 n2 x n3 + d2 n3 x n1 + d3 n1 x n2) / det`, with `d_i = n_i . o_i` and
/// `det = n1 . (n2 x n3)`. The caller has decided from the tolerances that the normals are
/// independent; `None` only when the determinant is exactly 0 or not finite, where the division
/// has no value.
fn three_plane_point(planes: [(Point3, Vec3); 3]) -> Option<Point3> {
    let [(o1, n1), (o2, n2), (o3, n3)] = planes;
    let det = p1::determinant_3_vectors(n1, n2, n3);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let work =
        (o1.dot(n1) * n2.cross(n3)) + (o2.dot(n2) * n3.cross(n1)) + (o3.dot(n3) * n1.cross(n2));
    Some(work / det)
}

/// The point common to three planes, in the world frame.
///
/// The extent is that of the three origins ([`extent`]); it decides every pair's parallelism
/// and whether the third plane is parallel to the line of the first two.
///
/// # Errors
/// [`DatumFailure::ParallelPlanes`] when any two planes are parallel;
/// [`DatumFailure::ParallelLines`] when the third is parallel to the line of the first two.
pub fn three_planes(a: &Plane, b: &Plane, c: &Plane, tol: &Tolerances) -> Result<Point3> {
    const OP: &str = "geom::datum::three_planes";
    check_finite(
        &[a.origin, a.normal, b.origin, b.normal, c.origin, c.normal],
        OP,
    )?;
    let ext = extent(&[a.origin, b.origin, c.origin], tol);
    let any_pair_parallel = [(a, b), (a, c), (b, c)]
        .iter()
        .any(|(p, q)| parallel(p.normal, q.normal, ext, tol));
    if any_pair_parallel {
        return Err(SolidError::datum(OP, DatumFailure::ParallelPlanes));
    }
    let l = planes_meet(a, b, tol)?;
    if tilt_within(l.direction.dot(c.normal), ext, tol) {
        return Err(SolidError::datum(OP, DatumFailure::ParallelLines));
    }
    three_plane_point([
        (a.origin, a.normal),
        (b.origin, b.normal),
        (c.origin, c.normal),
    ])
    .ok_or_else(|| SolidError::datum(OP, DatumFailure::ParallelLines))
}

/// The point where a line meets a plane, in the world frame: `origin + t · direction`.
///
/// The line is parallel to the plane when its direction's sine against the normal, over the
/// extent of the two origins ([`extent`]), stays within `tol.linear`.
///
/// # Errors
/// [`DatumFailure::LineParallelToPlane`] when the line lies along the plane or misses it.
pub fn line_meets_plane(l: &Line, p: &Plane, tol: &Tolerances) -> Result<Point3> {
    const OP: &str = "geom::datum::line_meets_plane";
    check_finite(&[l.origin, l.direction, p.origin, p.normal], OP)?;
    let ext = extent(&[l.origin, p.origin], tol);
    if tilt_within(l.direction.dot(p.normal), ext, tol) {
        return Err(SolidError::datum(OP, DatumFailure::LineParallelToPlane));
    }
    // `n . (o + t d - q) = 0`; the tilt decision above left `n . d` non-zero, and only an exact
    // zero (a tolerance of 0) has no value to divide by.
    let denom = l.direction.dot(p.normal);
    if denom == 0.0 {
        return Err(SolidError::datum(OP, DatumFailure::LineParallelToPlane));
    }
    let t = (p.origin - l.origin).dot(p.normal) / denom;
    Ok(l.origin + l.direction * t)
}

/// The midpoint of the closest points of two lines, and their gap (the distance between
/// those points), in the world frame. The gap lets the caller decide whether the lines meet.
///
/// # Errors
/// [`DatumFailure::ParallelLines`] when the directions are parallel over the extent of the
/// two origins ([`extent`]): the lines have no one pair of closest points.
pub fn lines_closest(a: &Line, b: &Line, tol: &Tolerances) -> Result<(Point3, f64)> {
    const OP: &str = "geom::datum::lines_closest";
    check_finite(&[a.origin, a.direction, b.origin, b.direction], OP)?;
    let ext = extent(&[a.origin, b.origin], tol);
    if parallel(a.direction, b.direction, ext, tol) {
        return Err(SolidError::datum(OP, DatumFailure::ParallelLines));
    }
    let (t1, t2) = p1::line_line_closest_point(a.origin, a.direction, b.origin, b.direction)?;
    let pa = a.origin + a.direction * t1;
    let pb = b.origin + b.direction * t2;
    Ok(((pa + pb) * 0.5, pa.distance(pb)))
}

/// The plane through two edges, in the world frame. Its origin and x are `a`'s; its normal
/// is `a × b` (unit), or `a × (b.origin - a.origin)` for parallel edges.
///
/// Parallel edges (over the extent of the two origins, [`extent`]) span a plane only when
/// they are distinct lines. Otherwise the edges must meet: their gap ([`lines_closest`]) is
/// within `tol.linear`.
///
/// # Errors
/// [`DatumFailure::CollinearPoints`] when parallel edges are one line;
/// [`DatumFailure::NotCoplanar`] when the edges are skew.
pub fn plane_through_lines(a: &Line, b: &Line, tol: &Tolerances) -> Result<Plane> {
    const OP: &str = "geom::datum::plane_through_lines";
    check_finite(&[a.origin, a.direction, b.origin, b.direction], OP)?;
    let ext = extent(&[a.origin, b.origin], tol);
    if parallel(a.direction, b.direction, ext, tol) {
        let (distance, _) = p1::line_point_distance(a.origin, a.direction, b.origin);
        if distance <= tol.linear {
            return Err(SolidError::datum(OP, DatumFailure::CollinearPoints));
        }
        let normal = unit_or_no_direction(a.direction.cross(b.origin - a.origin), OP)?;
        return Ok(Plane {
            origin: a.origin,
            normal,
            x: a.direction,
        });
    }
    let (_, gap) = lines_closest(a, b, tol)?;
    if gap > tol.linear {
        return Err(SolidError::datum(OP, DatumFailure::NotCoplanar));
    }
    let normal = unit_or_no_direction(a.direction.cross(b.direction), OP)?;
    Ok(Plane {
        origin: a.origin,
        normal,
        x: a.direction,
    })
}

/// The plane through three points, in the world frame: origin `a`, x along `b - a`, normal
/// `(b - a) × (c - a)`, right-handed in the order a, b, c.
///
/// # Errors
/// [`DatumFailure::CoincidentPoints`] when two points are within `tol.linear`;
/// [`DatumFailure::CollinearPoints`] when `c` is within `tol.linear` of the line through
/// `a` and `b`.
pub fn plane_through_points(a: Point3, b: Point3, c: Point3, tol: &Tolerances) -> Result<Plane> {
    const OP: &str = "geom::datum::plane_through_points";
    check_finite(&[a, b, c], OP)?;
    if a.distance(b) <= tol.linear || b.distance(c) <= tol.linear || a.distance(c) <= tol.linear {
        return Err(SolidError::datum(OP, DatumFailure::CoincidentPoints));
    }
    let ab = b - a;
    let (distance, _) = p1::line_point_distance(a, ab, c);
    if distance <= tol.linear {
        return Err(SolidError::datum(OP, DatumFailure::CollinearPoints));
    }
    Ok(Plane {
        origin: a,
        normal: unit_or_no_direction(ab.cross(c - a), OP)?,
        x: unit_or_no_direction(ab, OP)?,
    })
}

/// The plane through a line and a point, in the world frame: origin the line's origin, x
/// along the line, normal `direction × (p - origin)`, so the plane holds `p`.
///
/// # Errors
/// [`DatumFailure::PointOnAxis`] when `p` is within `tol.linear` of the line: every plane
/// through the line holds it.
pub fn plane_through_line_and_point(l: &Line, p: Point3, tol: &Tolerances) -> Result<Plane> {
    const OP: &str = "geom::datum::plane_through_line_and_point";
    check_finite(&[l.origin, l.direction, p], OP)?;
    let (distance, _) = p1::line_point_distance(l.origin, l.direction, p);
    if distance <= tol.linear {
        return Err(SolidError::datum(OP, DatumFailure::PointOnAxis));
    }
    Ok(Plane {
        origin: l.origin,
        normal: unit_or_no_direction(l.direction.cross(p - l.origin), OP)?,
        x: l.direction,
    })
}

/// The plane midway between two planes, in the world frame.
///
/// Parallel planes (the tilt of their normals over the extent of their origins, [`extent`],
/// within `tol.linear`): the plane half way along `a`'s normal, with `a`'s frame. Coincident
/// planes give `a` itself. Planes that meet: the bisector through their line, with x along
/// the line. Two bisector planes pass through the line, with normals `na + nb` and `na - nb`; the
/// one taken has normal `na + s nb` (unit), `s` the sign of `na . nb` (-1 when it is 0). It is
/// the one that tends to the parallel midplane as the normals tend to each other, so the result
/// is continuous across the tilt that separates parallel from meeting planes. Facing planes
/// (`na . nb < 0`) give `na - nb`, which halves the angle between `na` and `-nb`.
///
/// # Errors
/// As [`planes_meet`], for planes that meet.
pub fn midplane(a: &Plane, b: &Plane, tol: &Tolerances) -> Result<Plane> {
    const OP: &str = "geom::datum::midplane";
    check_finite(&[a.origin, a.normal, b.origin, b.normal], OP)?;
    let ext = extent(&[a.origin, b.origin], tol);
    if parallel(a.normal, b.normal, ext, tol) {
        let h = (b.origin - a.origin).dot(a.normal);
        return Ok(Plane {
            origin: a.origin + a.normal * (h * 0.5),
            normal: a.normal,
            x: a.x,
        });
    }
    let l = planes_meet(a, b, tol)?;
    let s = if a.normal.dot(b.normal) > 0.0 {
        1.0
    } else {
        -1.0
    };
    Ok(Plane {
        origin: l.origin,
        normal: unit_or_no_direction(a.normal + b.normal * s, OP)?,
        x: l.direction,
    })
}

/// The plane through a line square to a plane, in the world frame: origin the line's origin,
/// x along the line, normal `direction × p.normal` (unit).
///
/// # Errors
/// [`DatumFailure::LineSquareToPlane`] when the line's direction is parallel to the plane's
/// normal over the extent of the two origins ([`extent`]): every plane through the line is
/// square to `p`, so none is singled out.
pub fn plane_perpendicular_through_line(p: &Plane, l: &Line, tol: &Tolerances) -> Result<Plane> {
    const OP: &str = "geom::datum::plane_perpendicular_through_line";
    check_finite(&[l.origin, l.direction, p.origin, p.normal], OP)?;
    let ext = extent(&[l.origin, p.origin], tol);
    if parallel(l.direction, p.normal, ext, tol) {
        return Err(SolidError::datum(OP, DatumFailure::LineSquareToPlane));
    }
    Ok(Plane {
        origin: l.origin,
        normal: unit_or_no_direction(l.direction.cross(p.normal), OP)?,
        x: l.direction,
    })
}

/// The plane square to a line, through a point, in the world frame: normal the line's
/// direction, origin `at`.
///
/// # Errors
/// As [`Plane::from_normal`].
pub fn plane_square_to_line(l: &Line, at: Point3) -> Result<Plane> {
    Plane::from_normal(at, l.direction)
}

/// The plane `base` moved along its normal to hold `p`, its frame kept: origin
/// `o + n ((p - o) . n)` (the foot of `p` on the normal line through the base's origin), and
/// the base's unit normal and x.
///
/// # Errors
/// `invalid_input` for a coordinate not finite.
pub fn plane_through_point(base: &Plane, p: Point3) -> Result<Plane> {
    const OP: &str = "geom::datum::plane_through_point";
    check_finite(&[base.origin, base.normal, base.x, p], OP)?;
    let n = base.normal;
    Ok(Plane {
        origin: base.origin + n * (p - base.origin).dot(n),
        ..*base
    })
}

/// The plane turned by `angle` (radians, right-hand rule) about the line `axis`, in the world
/// frame. Its frame turns with it: the result's origin, x and normal are the turned
/// [`Axis2Placement`]'s.
///
/// # Errors
/// `invalid_input` for an angle or coordinate not finite.
pub fn plane_at_angle(p: &Plane, axis: &Line, angle: f64) -> Result<Plane> {
    const OP: &str = "geom::datum::plane_at_angle";
    if !angle.is_finite() {
        return Err(SolidError::invalid_input(OP, "an angle not finite"));
    }
    check_finite(&[p.origin, p.x, p.y(), axis.origin, axis.direction], OP)?;
    let mut frame = Axis2Placement::new(p.origin, p.x, p.y());
    frame.rotate_about_axis_at_point(angle, axis.origin, axis.direction);
    Ok(Plane {
        origin: frame.origin(),
        normal: frame.z_axis(),
        x: frame.x_axis(),
    })
}

/// What a line built from an axis is measured in: the axis, the normal of a plane that tells the
/// directions square to it apart, and, where the axis's own sense is not dependable (an edge's,
/// which its curve gives), a direction its sense agrees with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisFrame {
    /// The axis.
    pub axis: Line,
    /// The normal of the plane the directions are read from; any length but 0.
    pub normal: Vec3,
    /// The axis is taken along the one of its two senses that goes this way. An axis square to
    /// it keeps its own sense.
    pub facing: Option<Vec3>,
}

/// The directions an [`AxisFrame`] gives, unit and right-handed in this order: `along` the axis;
/// `across` it, in the plane (`normal × along`); and `out` of the plane (`along × across`, the
/// part of the normal square to the axis, so the normal itself for an axis in the plane).
///
/// # Errors
/// [`DatumFailure::LineSquareToPlane`] for an axis square to the plane, which singles out no
/// direction across it; [`DatumFailure::NoDirection`] for a normal with no length;
/// `invalid_input` for a coordinate not finite.
pub fn axis_directions(f: &AxisFrame, tol: &Tolerances) -> Result<[Vec3; 3]> {
    const OP: &str = "geom::datum::axis_directions";
    let axis = &f.axis;
    check_finite(&[axis.origin, axis.direction, f.normal], OP)?;
    let mut along = axis.direction;
    if let Some(facing) = f.facing {
        check_finite(&[facing], OP)?;
        if along.dot(facing) < 0.0 {
            along = -along;
        }
    }
    let normal = unit_or_no_direction(f.normal, OP)?;
    if parallel(along, normal, extent(&[axis.origin], tol), tol) {
        return Err(SolidError::datum(OP, DatumFailure::LineSquareToPlane));
    }
    let across = unit_or_no_direction(normal.cross(along), OP)?;
    Ok([
        along,
        across,
        unit_or_no_direction(along.cross(across), OP)?,
    ])
}

/// The axis moved `across` and `out` along those directions of its frame ([`axis_directions`]).
///
/// # Errors
/// As [`axis_directions`]; `invalid_input` for a distance not finite, or one so large that the
/// moved origin is not.
pub fn line_offset(f: &AxisFrame, across: f64, out: f64, tol: &Tolerances) -> Result<Line> {
    const OP: &str = "geom::datum::line_offset";
    if !(across.is_finite() && out.is_finite()) {
        return Err(SolidError::invalid_input(OP, "a distance not finite"));
    }
    let [along, u, w] = axis_directions(f, tol)?;
    let origin = f.axis.origin + u * across + w * out;
    check_finite(&[origin], OP)?;
    Ok(Line {
        origin,
        direction: along,
    })
}

/// The line that crosses the axis and is tilted from it: by `tilt` radians from `along` towards
/// `across`, that tilt then turned by `turn` radians about the axis, towards `out`
/// ([`axis_directions`], right-hand rule). It crosses the axis `at` along it from the foot of
/// the one of `starts` that lies furthest back, or from the axis's origin when there is none.
/// Every angle gives a line: at a `tilt` of 0 it runs along the axis.
///
/// # Errors
/// As [`axis_directions`]; `invalid_input` for an angle, distance or coordinate not finite.
pub fn line_at_angle(
    f: &AxisFrame,
    starts: &[Point3],
    at: f64,
    tilt: f64,
    turn: f64,
    tol: &Tolerances,
) -> Result<Line> {
    const OP: &str = "geom::datum::line_at_angle";
    if !(at.is_finite() && tilt.is_finite() && turn.is_finite()) {
        return Err(SolidError::invalid_input(
            OP,
            "an angle or distance not finite",
        ));
    }
    check_finite(starts, OP)?;
    let [along, u, w] = axis_directions(f, tol)?;
    let start = starts
        .iter()
        .map(|p| (*p - f.axis.origin).dot(along))
        .min_by(f64::total_cmp)
        .unwrap_or(0.0);
    let origin = f.axis.origin + along * (start + at);
    check_finite(&[origin], OP)?;
    let towards = u * det::cos(turn) + w * det::sin(turn);
    Ok(Line {
        origin,
        direction: unit_or_no_direction(along * det::cos(tilt) + towards * det::sin(tilt), OP)?,
    })
}

/// How many even steps [`path_directions`] first reads a path's direction at.
const PATH_STEPS: u32 = 16;
/// At most this many of a path's directions read in all, however many steps are halved.
const PATH_READS_MAX: usize = 256;
/// A step narrower than this (of the path's length, 0 to 1) is not halved again: a corner
/// between two curves stays sharp however small the step round it.
const PATH_STEP_NARROWEST: f64 = 1e-6;

/// A path's unit directions at steps along it, in order, for [`plane_along_path`].
/// `direction_at(s)` gives the direction `s` (0 to 1) of the way along; a step where it gives
/// none, or one with no length, is left out. The path is read at [`PATH_STEPS`] even steps, and
/// each step again at its middle; a step that turns a right angle or more on either side of its
/// middle is halved until neither does (or it is [`PATH_STEP_NARROWEST`] wide, or
/// [`PATH_READS_MAX`] reads are made), so no step's turn reads the wrong way round. It decides by
/// the signs of directions' dot products only, so it needs no tolerance, and it calls
/// `direction_at` and nothing else.
pub fn path_directions(mut direction_at: impl FnMut(f64) -> Option<Vec3>) -> Vec<Vec3> {
    let mut read = |s: f64| {
        direction_at(s)
            .and_then(Vec3::length_and_unit)
            .map(|(_, unit)| (s, unit))
    };
    let even: Vec<(f64, Vec3)> = (0..=PATH_STEPS)
        .filter_map(|k| read(f64::from(k) / f64::from(PATH_STEPS)))
        .collect();
    let mut reads = PATH_STEPS as usize + 1;
    let mut directions: Vec<Vec3> = even.first().map(|&(_, d)| d).into_iter().collect();
    for (&start, &end) in even.iter().zip(even.iter().skip(1)) {
        // From `from`, reach each of `ahead` in turn (the last first): a sharp half is reached
        // through its own middle.
        let mut from = start;
        let mut ahead = vec![end];
        while let Some(&to) = ahead.last() {
            let middle = if reads < PATH_READS_MAX && to.0 - from.0 > PATH_STEP_NARROWEST {
                reads += 1;
                read(0.5 * (from.0 + to.0))
            } else {
                None
            };
            if let Some(m) = middle {
                if from.1.dot(m.1) <= 0.0 || m.1.dot(to.1) <= 0.0 {
                    ahead.push(m);
                    continue;
                }
                directions.push(m.1);
            }
            directions.push(to.1);
            from = to;
            ahead.pop();
        }
    }
    directions
}

/// The plane that lies along a path at `origin`, where the path runs along `tangent`: it holds
/// the tangent, its x axis, and stands square to the plane the path turns in. `directions` are
/// the path's unit directions at steps along it, in order ([`path_directions`]).
///
/// The path's plane is square to the turns between neighbouring directions, each counted the
/// same way round as the widest, so a path that bends both ways (an S) has one too. The plane
/// faces out of the way the path turns in all: on a loop, out of the loop on every stretch, a
/// hollow one too; an open path that turns as much each way faces out of its first bend. Where
/// one of `walls` (the outward normals of the faces the path runs along at `origin`; one not
/// finite is left out) is within 60° of the plane's normal either way, the plane faces the side
/// the nearest such wall faces: out of the material, on a hole's rim too. Whether the path turns
/// at all, and whether the tangent leaves its plane, are decided over the model's extent at
/// `origin` ([`tilt_within`]).
///
/// # Errors
/// [`DatumFailure::NoDirection`] for a straight path, which turns in no plane, or a `tangent`
/// with no length; [`DatumFailure::LineSquareToPlane`] where the tangent is square to the
/// path's plane (a path that leaves its plane there); `invalid_input` for a coordinate of
/// `origin`, `tangent` or `directions` not finite.
pub fn plane_along_path(
    origin: Point3,
    tangent: Vec3,
    walls: &[Vec3],
    directions: &[Vec3],
    tol: &Tolerances,
) -> Result<Plane> {
    const OP: &str = "geom::datum::plane_along_path";
    check_finite(&[origin, tangent], OP)?;
    check_finite(directions, OP)?;
    let tangent = unit_or_no_direction(tangent, OP)?;
    let ext = extent(&[origin], tol);
    let turns: Vec<(Vec3, f64)> = directions
        .iter()
        .zip(directions.iter().skip(1))
        .map(|(a, b)| (a.cross(*b), a.dot(*b)))
        .collect();
    let widest = turns
        .iter()
        .map(|t| t.0)
        .max_by(|a, b| a.length().total_cmp(&b.length()))
        .unwrap_or(Vec3::ZERO);
    let spanned = turns.iter().fold(Vec3::ZERO, |sum, (c, _)| {
        if c.dot(widest) < 0.0 {
            sum - *c
        } else {
            sum + *c
        }
    });
    if tilt_within(spanned.length(), ext, tol) {
        return Err(SolidError::datum(OP, DatumFailure::NoDirection));
    }
    let axis = unit_or_no_direction(spanned, OP)?;
    // The path turns anticlockwise in all about the axis it keeps; a path that turns as much
    // each way, about its first bend.
    let angles: Vec<f64> = turns
        .iter()
        .map(|(c, cos)| det::atan2(c.dot(axis), *cos))
        .collect();
    let total: f64 = angles.iter().sum();
    let sense = if tilt_within(total, ext, tol) {
        angles
            .iter()
            .copied()
            .find(|a| !tilt_within(*a, ext, tol))
            .unwrap_or(1.0)
    } else {
        total
    };
    let up = if sense < 0.0 { -axis } else { axis };
    let out = tangent.cross(up);
    if tilt_within(out.length(), ext, tol) {
        return Err(SolidError::datum(OP, DatumFailure::LineSquareToPlane));
    }
    let normal = unit_or_no_direction(out, OP)?;
    let wall = walls
        .iter()
        .filter_map(|w| w.length_and_unit().map(|(_, unit)| unit.dot(normal)))
        .filter(|cos| cos.abs() >= 0.5)
        .max_by(|a, b| a.abs().total_cmp(&b.abs()));
    let normal = match wall {
        Some(cos) if cos < 0.0 => -normal,
        _ => normal,
    };
    Ok(Plane {
        origin,
        normal,
        x: tangent,
    })
}

/// The centroid of points (their mean), in the world frame.
///
/// # Errors
/// `invalid_input` for fewer than two points or a coordinate not finite.
pub fn centroid(points: &[Point3]) -> Result<Point3> {
    const OP: &str = "geom::datum::centroid";
    if points.len() < 2 {
        return Err(SolidError::invalid_input(OP, "fewer than two points"));
    }
    check_finite(points, OP)?;
    let count = f64::from(
        u32::try_from(points.len())
            .map_err(|_| SolidError::invalid_input(OP, "more points than a u32 counts"))?,
    );
    let sum = points.iter().fold(Vec3::ZERO, |acc, p| acc + *p);
    Ok(sum * (1.0 / count))
}

/// The index and distance of the point nearest `p`, in the world frame. Ties go to the lowest
/// index.
///
/// # Errors
/// [`DatumFailure::NoPoints`] for no points; `invalid_input` for a coordinate not finite.
pub fn nearest_point(points: &[Point3], p: Point3) -> Result<(usize, f64)> {
    const OP: &str = "geom::datum::nearest_point";
    if points.is_empty() {
        return Err(SolidError::datum(OP, DatumFailure::NoPoints));
    }
    check_finite(points, OP)?;
    check_finite(&[p], OP)?;
    let mut best: Option<(usize, f64)> = None;
    for (i, q) in points.iter().enumerate() {
        let d = q.distance(p);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.ok_or_else(|| SolidError::datum(OP, DatumFailure::NoPoints))
}

#[cfg(test)]
mod tests;
