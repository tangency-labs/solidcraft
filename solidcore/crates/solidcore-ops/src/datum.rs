//! The datum constructions for an application: the planes, lines and points a model is laid out
//! on, made from other geometry (two planes' line, three planes' point, the plane through three
//! points), and a body's faces and edges read as datums (a face's axis, centre, tangent plane,
//! the point a fraction along an edge). The kernel computes every value
//! ([`solidcore::geom::datum`]); ops checks the numbers, converts the records and calls the
//! kernel, and maps its refusal to a typed [`DatumRefusal`] with the record index it names.
//!
//! Upstream: none (SMLib has no datum constructions; SolidCraft's `construct` commands are its
//! callers).
//!
//! Frames: a [`Plane`] is its origin, a unit normal and a unit x axis square to it, with y the
//! normal cross x. A call's result gives the frame its doc names.
//!
//! Deviations: no upstream counterpart. Every refusal is decided from the model's tolerances in
//! the kernel; no call recurses.

use solidcore::error::ErrorKind;
use solidcore::geom::datum as kd;
use solidcore::topology::edge as topology;
use solidcore_record::brep::{Brep, Curve, Surface};

use crate::body::Body;
use crate::face_surface::{Exact, FaceSurface};
use crate::label::edge_curve_interval;
use crate::order::{self, Order};
use crate::session::{read_body, run, Answer};
use crate::{Error, Result};

/// A point: its three coordinates.
pub type Point = [f64; 3];

/// A line: a point of it and its direction. Ops passes the direction through; the kernel makes it
/// unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// A point of the line.
    pub origin: Point,
    /// Its direction (unitised by the kernel).
    pub direction: [f64; 3],
}

/// A plane with a frame: a point of it, its normal and an x axis in it. The kernel makes the
/// normal and x unit and x square to the normal; y is `normal × x`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    /// A point of the plane: the frame's origin.
    pub origin: Point,
    /// Its normal.
    pub normal: [f64; 3],
    /// The frame's x axis, in the plane.
    pub x: [f64; 3],
}

/// A circle: its centre, the normal of its plane and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    /// The centre.
    pub centre: Point,
    /// The normal of the circle's plane: the circle runs counter-clockwise about it.
    pub axis: [f64; 3],
    /// The radius.
    pub radius: f64,
}

/// An analytic surface by its parameters. Its directions are unitised by the kernel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Analytic {
    /// The plane through `point` with normal `normal`.
    Plane {
        /// A point of the plane.
        point: Point,
        /// Its normal.
        normal: [f64; 3],
    },
    /// The cylinder of radius `radius` about the line through `origin` along `axis`.
    Cylinder {
        /// A point of the axis.
        origin: Point,
        /// The axis.
        axis: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// The cone with apex `apex`, axis `axis` pointing into it, and half-angle `half_angle`
    /// (radians, in (0, π/2)).
    Cone {
        /// The apex.
        apex: Point,
        /// The axis, pointing into the cone.
        axis: [f64; 3],
        /// The half-angle, in radians.
        half_angle: f64,
    },
    /// The sphere of radius `radius` about `centre`.
    Sphere {
        /// The centre.
        centre: Point,
        /// The radius.
        radius: f64,
    },
    /// The torus about the line through `centre` along `axis`: its ring (major) and tube (minor)
    /// radii.
    Torus {
        /// The centre of the ring.
        centre: Point,
        /// The axis.
        axis: [f64; 3],
        /// The ring's radius.
        major: f64,
        /// The tube's radius.
        minor: f64,
    },
}

/// A point along a curve: the point, its unit tangent in the direction of travel, and how far
/// along the curve the point may lie from the exact one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Along {
    /// The point.
    pub point: Point,
    /// The unit tangent there, in the direction of travel.
    pub tangent: [f64; 3],
    /// The bound on how far along the curve the point may lie from the exact one (the kernel's;
    /// exact to rounding for a line or a circle).
    pub bound: f64,
}

/// The plane square to a curve at a place on it, turned with the curve, and the curve's centre of
/// curvature there ([`section_along_curves`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    /// Normal the unit tangent in the direction of travel, x towards the centre of curvature, y
    /// along the binormal.
    pub plane: Plane,
    /// The centre of curvature.
    pub centre: Point,
}

/// Where a point lies along a chain of curves ([`place_on_curves`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceOnCurves {
    /// The fraction of the way along the chain, by length, of the chain's point nearest it.
    pub fraction: f64,
    /// The distance between the two: 0 for a point on the chain, within the solve's tolerance.
    pub distance: f64,
    /// The chain's length.
    pub length: f64,
}

pub use cad_refusals::DatumRefusal;

/// What solidcore-ops adds to the neutral [`DatumRefusal`]: the refusal of a kernel datum failure,
/// and its stable kind.
pub trait DatumRefusalExt: Sized {
    /// The refusal of a kernel datum failure, with no record index (the record call that reads
    /// one fills it: [`at_edge`], [`at_face`]).
    fn of_kernel(failure: &kd::DatumFailure) -> Self;
    /// The stable kind of the refusal, as the kernel's failure of the same reason states it:
    /// [`ErrorKind::OutsideDomain`] for [`DatumRefusal::PastEnd`]; [`ErrorKind::InvalidInput`]
    /// for a curve or face that is not of the kind asked, for [`DatumRefusal::NoVertex`] and for
    /// [`DatumRefusal::ChainNotConnected`];
    /// [`ErrorKind::Degenerate`] for the rest.
    fn kind(&self) -> ErrorKind;
}

impl DatumRefusalExt for DatumRefusal {
    fn of_kernel(failure: &kd::DatumFailure) -> Self {
        match *failure {
            kd::DatumFailure::ParallelPlanes => Self::ParallelPlanes,
            kd::DatumFailure::ParallelLines => Self::ParallelLines,
            kd::DatumFailure::LineParallelToPlane => Self::LineParallelToPlane,
            kd::DatumFailure::LineSquareToPlane => Self::LineSquareToPlane,
            kd::DatumFailure::CoincidentPoints => Self::CoincidentPoints,
            kd::DatumFailure::CollinearPoints => Self::CollinearPoints,
            kd::DatumFailure::PointOnAxis => Self::PointOnAxis,
            kd::DatumFailure::NotCoplanar => Self::NotCoplanar,
            kd::DatumFailure::NotStraight => Self::NotStraight { edge: None },
            kd::DatumFailure::NotCircular => Self::NotCircular { edge: None },
            kd::DatumFailure::NoAxis => Self::NoAxis { face: None },
            kd::DatumFailure::NoCentre => Self::NoCentre { face: None },
            kd::DatumFailure::NotAnalytic => Self::NotAnalytic { face: None },
            kd::DatumFailure::PastEnd { fraction } => Self::PastEnd { fraction },
            kd::DatumFailure::ReferenceAlongAxis => Self::ReferenceAlongAxis,
            kd::DatumFailure::BehindApex => Self::BehindApex,
            kd::DatumFailure::ArcLengthNotSolved => Self::ArcLengthNotSolved,
            kd::DatumFailure::LengthBelowFloor { asked, floor } => {
                Self::LengthBelowFloor { asked, floor }
            }
            kd::DatumFailure::NoDirection => Self::NoDirection,
            kd::DatumFailure::NoCurvature => Self::NoCurvature,
            kd::DatumFailure::NoPoints => Self::NoVertex,
            kd::DatumFailure::ChainNotConnected { after } => Self::ChainNotConnected { after },
        }
    }

    // The explicit arm lists today's degenerate refusals; the wildcard gives the same kind to
    // one cad-refusals adds before it is given its own here.
    #[allow(clippy::match_same_arms)]
    fn kind(&self) -> ErrorKind {
        match self {
            Self::PastEnd { .. } => ErrorKind::OutsideDomain,
            Self::NotStraight { .. }
            | Self::NotCircular { .. }
            | Self::NoAxis { .. }
            | Self::NoCentre { .. }
            | Self::NotAnalytic { .. }
            | Self::NoVertex
            | Self::ChainNotConnected { .. } => ErrorKind::InvalidInput,
            Self::ParallelPlanes
            | Self::ParallelLines
            | Self::LineParallelToPlane
            | Self::LineSquareToPlane
            | Self::CoincidentPoints
            | Self::CollinearPoints
            | Self::PointOnAxis
            | Self::NotCoplanar
            | Self::ReferenceAlongAxis
            | Self::BehindApex
            | Self::ArcLengthNotSolved
            | Self::LengthBelowFloor { .. }
            | Self::NoDirection
            | Self::NoCurvature => ErrorKind::Degenerate,
            // The refusal is non-exhaustive and now lives in cad-refusals; a variant added there
            // without a kind here is a degenerate input until it is given one.
            _ => ErrorKind::Degenerate,
        }
    }
}

// ---- conversions and checks (ops' part: no arithmetic here) ----

impl Answer for Line {}
impl Answer for Plane {}
impl Answer for Circle {}
impl Answer for Analytic {}
impl Answer for Along {}
impl Answer for Section {}
impl Answer for (Point, f64) {}
impl Answer for (Point, [f64; 3]) {}

/// Refuses a number that is not finite: a datum is built from finite numbers only.
fn finite(points: &[Point]) -> Result<()> {
    if points.iter().flatten().all(|c| c.is_finite()) {
        Ok(())
    } else {
        Err(Error::Argument)
    }
}

/// Refuses a scalar that is not finite.
fn finite_scalar(x: f64) -> Result<()> {
    if x.is_finite() {
        Ok(())
    } else {
        Err(Error::Argument)
    }
}

/// Refuses an analytic surface with a number that is not finite.
fn analytic_finite(a: &Analytic) -> Result<()> {
    match *a {
        Analytic::Plane { point, normal } => finite(&[point, normal]),
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => {
            finite(&[origin, axis])?;
            finite_scalar(radius)
        }
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => {
            finite(&[apex, axis])?;
            finite_scalar(half_angle)
        }
        Analytic::Sphere { centre, radius } => {
            finite(&[centre])?;
            finite_scalar(radius)
        }
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            finite(&[centre, axis])?;
            finite_scalar(major)?;
            finite_scalar(minor)
        }
    }
}

fn v(a: Point) -> solidcore::Vec3 {
    solidcore::Vec3::new(a[0], a[1], a[2])
}

fn arr(p: solidcore::Vec3) -> Point {
    [p.x, p.y, p.z]
}

fn kline(l: &Line) -> solidcore::Result<kd::Line> {
    kd::Line::new(v(l.origin), v(l.direction))
}

fn kplane(p: &Plane) -> solidcore::Result<kd::Plane> {
    kd::Plane::new(v(p.origin), v(p.normal), v(p.x))
}

fn oline(l: kd::Line) -> Line {
    Line {
        origin: arr(l.origin),
        direction: arr(l.direction),
    }
}

fn oplane(p: kd::Plane) -> Plane {
    Plane {
        origin: arr(p.origin),
        normal: arr(p.normal),
        x: arr(p.x),
    }
}

fn ocircle(c: kd::Circle) -> Circle {
    Circle {
        centre: arr(c.centre),
        axis: arr(c.axis),
        radius: c.radius,
    }
}

fn oalong(a: kd::curve::Along) -> Along {
    Along {
        point: arr(a.point),
        tangent: arr(a.tangent),
        bound: a.bound,
    }
}

/// The kernel's analytic surface, its directions unitised by the kernel.
fn kanalytic(a: &Analytic) -> solidcore::Result<kd::Analytic> {
    let raw = match *a {
        Analytic::Plane { point, normal } => kd::Analytic::Plane {
            point: v(point),
            normal: v(normal),
        },
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => kd::Analytic::Cylinder {
            origin: v(origin),
            axis: v(axis),
            radius,
        },
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => kd::Analytic::Cone {
            apex: v(apex),
            axis: v(axis),
            half_angle,
        },
        Analytic::Sphere { centre, radius } => kd::Analytic::Sphere {
            centre: v(centre),
            radius,
        },
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => kd::Analytic::Torus {
            centre: v(centre),
            axis: v(axis),
            major,
            minor,
        },
    };
    kd::surface::normalised(&raw)
}

fn oanalytic(a: &kd::Analytic) -> Analytic {
    match *a {
        kd::Analytic::Plane { point, normal } => Analytic::Plane {
            point: arr(point),
            normal: arr(normal),
        },
        kd::Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => Analytic::Cylinder {
            origin: arr(origin),
            axis: arr(axis),
            radius,
        },
        kd::Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => Analytic::Cone {
            apex: arr(apex),
            axis: arr(axis),
            half_angle,
        },
        kd::Analytic::Sphere { centre, radius } => Analytic::Sphere {
            centre: arr(centre),
            radius,
        },
        kd::Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => Analytic::Torus {
            centre: arr(centre),
            axis: arr(axis),
            major,
            minor,
        },
    }
}

/// `err` with the record edge it read set on the refusal that names an edge.
fn at_edge(err: Error, edge: usize) -> Error {
    match err {
        Error::Datum(DatumRefusal::NotStraight { .. }) => {
            Error::Datum(DatumRefusal::NotStraight { edge: Some(edge) })
        }
        Error::Datum(DatumRefusal::NotCircular { .. }) => {
            Error::Datum(DatumRefusal::NotCircular { edge: Some(edge) })
        }
        other => other,
    }
}

/// `err` with the record face it read set on the refusal that names a face.
fn at_face(err: Error, face: usize) -> Error {
    match err {
        Error::Datum(DatumRefusal::NoAxis { .. }) => {
            Error::Datum(DatumRefusal::NoAxis { face: Some(face) })
        }
        Error::Datum(DatumRefusal::NoCentre { .. }) => {
            Error::Datum(DatumRefusal::NoCentre { face: Some(face) })
        }
        Error::Datum(DatumRefusal::NotAnalytic { .. }) => {
            Error::Datum(DatumRefusal::NotAnalytic { face: Some(face) })
        }
        other => other,
    }
}

// ---- the free constructions (D5) ----

/// The line of two planes: its direction is `normal_a × normal_b`, and it runs through both.
///
/// # Errors
/// [`DatumRefusal::ParallelPlanes`] when the normals are parallel over the inputs' extent.
pub fn planes_meet(a: &Plane, b: &Plane) -> Result<Line> {
    finite(&[a.origin, a.normal, a.x, b.origin, b.normal, b.x])?;
    run("datum::planes_meet", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oline(kd::planes_meet(&kplane(a)?, &kplane(b)?, &tol)?))
    })
}

/// The point three planes share.
///
/// # Errors
/// [`DatumRefusal::ParallelPlanes`] for a parallel pair; [`DatumRefusal::ParallelLines`] when the
/// third plane is parallel to the line of the first two.
pub fn three_planes(a: &Plane, b: &Plane, c: &Plane) -> Result<Point> {
    finite(&[
        a.origin, a.normal, a.x, b.origin, b.normal, b.x, c.origin, c.normal, c.x,
    ])?;
    run("datum::three_planes", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(arr(kd::three_planes(
            &kplane(a)?,
            &kplane(b)?,
            &kplane(c)?,
            &tol,
        )?))
    })
}

/// The point where a line meets a plane.
///
/// # Errors
/// [`DatumRefusal::LineParallelToPlane`] when the line is parallel to the plane.
pub fn line_meets_plane(l: &Line, p: &Plane) -> Result<Point> {
    finite(&[l.origin, l.direction, p.origin, p.normal, p.x])?;
    run("datum::line_meets_plane", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(arr(kd::line_meets_plane(&kline(l)?, &kplane(p)?, &tol)?))
    })
}

/// The midpoint of the closest points of two lines, and the distance between those points (the
/// gap: zero where the lines meet).
///
/// # Errors
/// [`DatumRefusal::ParallelLines`] when the lines are parallel over the inputs' extent.
pub fn lines_closest(a: &Line, b: &Line) -> Result<(Point, f64)> {
    finite(&[a.origin, a.direction, b.origin, b.direction])?;
    run("datum::lines_closest", |k| {
        let tol = kd::Tolerances::of_model(k);
        let (mid, gap) = kd::lines_closest(&kline(a)?, &kline(b)?, &tol)?;
        Ok((arr(mid), gap))
    })
}

/// The plane through two lines, its origin on `a` and x along `a`: the plane both lie in, or
/// the plane through two parallel lines.
///
/// # Errors
/// [`DatumRefusal::CollinearPoints`] when the lines are one line; [`DatumRefusal::NotCoplanar`]
/// for skew lines.
pub fn plane_through_lines(a: &Line, b: &Line) -> Result<Plane> {
    finite(&[a.origin, a.direction, b.origin, b.direction])?;
    run("datum::plane_through_lines", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oplane(kd::plane_through_lines(
            &kline(a)?,
            &kline(b)?,
            &tol,
        )?))
    })
}

/// The plane through three points: origin `a`, x along `b − a`, normal `(b − a) × (c − a)`.
///
/// # Errors
/// [`DatumRefusal::CoincidentPoints`] or [`DatumRefusal::CollinearPoints`].
pub fn plane_through_points(a: Point, b: Point, c: Point) -> Result<Plane> {
    finite(&[a, b, c])?;
    run("datum::plane_through_points", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oplane(kd::plane_through_points(v(a), v(b), v(c), &tol)?))
    })
}

/// The plane through a line and a point: origin on the line, x along it, holding the point.
///
/// # Errors
/// [`DatumRefusal::PointOnAxis`] when the point is on the line.
pub fn plane_through_line_and_point(l: &Line, p: Point) -> Result<Plane> {
    finite(&[l.origin, l.direction, p])?;
    run("datum::plane_through_line_and_point", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oplane(kd::plane_through_line_and_point(
            &kline(l)?,
            v(p),
            &tol,
        )?))
    })
}

/// The plane halfway between two planes: for parallel planes, half way between them with `a`'s
/// frame; for planes that meet, the bisector through their line that tends to that midplane (normal
/// `na + nb` for normals on one side, `na - nb` for facing ones).
///
/// # Errors
/// Those of the kernel's plane constructions.
pub fn midplane(a: &Plane, b: &Plane) -> Result<Plane> {
    finite(&[a.origin, a.normal, a.x, b.origin, b.normal, b.x])?;
    run("datum::midplane", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oplane(kd::midplane(&kplane(a)?, &kplane(b)?, &tol)?))
    })
}

/// The plane through a line, square to a plane: origin on the line, x along it.
///
/// # Errors
/// [`DatumRefusal::LineSquareToPlane`] when the line is square to the plane.
pub fn plane_perpendicular_through_line(p: &Plane, l: &Line) -> Result<Plane> {
    finite(&[p.origin, p.normal, p.x, l.origin, l.direction])?;
    run("datum::plane_perpendicular_through_line", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oplane(kd::plane_perpendicular_through_line(
            &kplane(p)?,
            &kline(l)?,
            &tol,
        )?))
    })
}

/// The plane square to a line at a point: normal along the line.
///
/// # Errors
/// [`DatumRefusal::NoDirection`] for a line with no direction.
pub fn plane_square_to_line(l: &Line, at: Point) -> Result<Plane> {
    finite(&[l.origin, l.direction, at])?;
    run("datum::plane_square_to_line", |_| {
        Ok(oplane(kd::plane_square_to_line(&kline(l)?, v(at))?))
    })
}

/// The plane `base` moved along its normal to hold `p`, its frame kept: origin at the foot of
/// `p` on the normal line through the base's origin, the base's normal and x.
///
/// # Errors
/// [`Error::Argument`] for a number not finite.
pub fn plane_through_point(base: &Plane, p: Point) -> Result<Plane> {
    finite(&[base.origin, base.normal, base.x, p])?;
    run("datum::plane_through_point", |_| {
        Ok(oplane(kd::plane_through_point(&kplane(base)?, v(p))?))
    })
}

/// A plane turned `angle` radians about an axis (right-hand rule).
///
/// # Errors
/// [`Error::Argument`] for a number not finite.
pub fn plane_at_angle(p: &Plane, axis: &Line, angle: f64) -> Result<Plane> {
    finite(&[p.origin, p.normal, p.x, axis.origin, axis.direction])?;
    finite_scalar(angle)?;
    run("datum::plane_at_angle", |_| {
        Ok(oplane(kd::plane_at_angle(
            &kplane(p)?,
            &kline(axis)?,
            angle,
        )?))
    })
}

/// A path's unit directions at steps along it, in order, for [`plane_along_path`]
/// ([`kd::path_directions`]): `direction_at(s)` is the path's direction `s` (0 to 1) of the way
/// along it, or `None` where it has none. It runs outside a kernel call, so `direction_at` may
/// call ops itself (a point along an edge).
pub fn path_directions(mut direction_at: impl FnMut(f64) -> Option<Point>) -> Vec<Point> {
    kd::path_directions(|s| direction_at(s).map(v))
        .into_iter()
        .map(arr)
        .collect()
}

/// The plane that lies along a path at `origin`, where the path runs along `tangent`: it holds
/// the tangent (its x axis), stands square to the plane the path turns in, and faces out of the
/// path's turn, or the side of the one of `walls` (outward face normals at `origin`) nearest its
/// normal ([`kd::plane_along_path`]). `directions` are the path's, from [`path_directions`].
///
/// # Errors
/// [`Error::Argument`] for a number of `origin`, `tangent` or `directions` not finite; the
/// datum refusals of [`kd::plane_along_path`] (a straight path, a tangent square to the path's
/// plane).
pub fn plane_along_path(
    origin: Point,
    tangent: Point,
    walls: &[Point],
    directions: &[Point],
) -> Result<Plane> {
    finite(&[origin, tangent])?;
    finite(directions)?;
    let walls: Vec<solidcore::Vec3> = walls.iter().map(|w| v(*w)).collect();
    let directions: Vec<solidcore::Vec3> = directions.iter().map(|d| v(*d)).collect();
    run("datum::plane_along_path", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oplane(kd::plane_along_path(
            v(origin),
            v(tangent),
            &walls,
            &directions,
            &tol,
        )?))
    })
}

/// The centroid of two or more points.
///
/// # Errors
/// [`Error::Argument`] for fewer than two points, or a number not finite.
pub fn centroid(points: &[Point]) -> Result<Point> {
    if points.len() < 2 {
        return Err(Error::Argument);
    }
    finite(points)?;
    run("datum::centroid", |_| {
        let pts: Vec<solidcore::Vec3> = points.iter().map(|p| v(*p)).collect();
        Ok(arr(kd::centroid(&pts)?))
    })
}

/// The line through two points, along `b − a`.
///
/// # Errors
/// [`DatumRefusal::CoincidentPoints`] for points that coincide.
pub fn line_through_points(a: Point, b: Point) -> Result<Line> {
    finite(&[a, b])?;
    run("datum::line_through_points", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oline(kd::line_through_points(v(a), v(b), &tol)?))
    })
}

/// The frame of a plane from its origin and two axes: normal `x × y`, x as given.
///
/// # Errors
/// [`DatumRefusal::NoDirection`] for an axis with no length.
pub fn plane_from_axes(origin: Point, x: [f64; 3], y: [f64; 3]) -> Result<Plane> {
    finite(&[origin, x, y])?;
    run("datum::plane_from_axes", |_| {
        Ok(oplane(kd::Plane::from_axes(v(origin), v(x), v(y))?))
    })
}

/// The y axis of a plane's frame, `normal × x`.
///
/// # Errors
/// As [`kd::Plane::new`]: [`DatumRefusal::NoDirection`] for a normal or x with no length.
pub fn plane_y(p: &Plane) -> Result<Point> {
    finite(&[p.origin, p.normal, p.x])?;
    run("datum::plane_y", |_| Ok(arr(kplane(p)?.y())))
}

// ---- the surfaces (D6) ----

/// The point of an analytic surface nearest `p`, and the unit normal there.
///
/// # Errors
/// [`DatumRefusal::PointOnAxis`] where the nearest point is not unique, [`DatumRefusal::BehindApex`]
/// where a cone's nearest point is its apex.
pub fn surface_foot_and_normal(s: &Analytic, p: Point) -> Result<(Point, [f64; 3])> {
    analytic_finite(s)?;
    finite(&[p])?;
    run("datum::surface_foot_and_normal", |k| {
        let tol = kd::Tolerances::of_model(k);
        let (foot, normal) = kd::surface::foot_and_normal(&kanalytic(s)?, v(p), &tol)?;
        Ok((arr(foot), arr(normal)))
    })
}

/// The point on an analytic surface where it turns towards `towards`: its normal projected square
/// to the axis, turned `angle` radians about it, on `at`'s side.
///
/// # Errors
/// [`DatumRefusal::ReferenceAlongAxis`], [`DatumRefusal::NoAxis`] (a sphere turned by a
/// non-zero angle) and [`DatumRefusal::BehindApex`] (a cone's apex), as the kernel gives them.
pub fn facing_point(s: &Analytic, at: Point, towards: [f64; 3], angle: f64) -> Result<Point> {
    analytic_finite(s)?;
    finite(&[at, towards])?;
    finite_scalar(angle)?;
    run("datum::facing_point", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(arr(kd::surface::facing_point(
            &kanalytic(s)?,
            v(at),
            v(towards),
            angle,
            &tol,
        )?))
    })
}

/// The axis of a cylinder, cone or torus.
///
/// # Errors
/// [`DatumRefusal::NoAxis`] for a plane or a sphere.
pub fn surface_axis(s: &Analytic) -> Result<Line> {
    analytic_finite(s)?;
    run("datum::surface_axis", |_| {
        Ok(oline(kd::surface::axis_of(&kanalytic(s)?)?))
    })
}

/// The centre of a sphere or torus.
///
/// # Errors
/// [`DatumRefusal::NoCentre`] for another kind.
pub fn surface_centre(s: &Analytic) -> Result<Point> {
    analytic_finite(s)?;
    run("datum::surface_centre", |_| {
        Ok(arr(kd::surface::centre_of(&kanalytic(s)?)?))
    })
}

// ---- the curves (D6) ----

/// The point a fraction of the way along a curve over `interval` (by arc length from
/// `interval[0]`), with its unit tangent in the direction of travel and its bound. Ops converts
/// the record's curve; the kernel makes the point (exact for a line or a circle).
///
/// # Errors
/// [`DatumRefusal::PastEnd`] for a fraction outside 0 to 1; [`Error::Argument`] for a curve the
/// record refuses or a number not finite.
pub fn point_along_curve(curve: &Curve, interval: [f64; 2], fraction: f64) -> Result<Along> {
    finite_scalar(interval[0])?;
    finite_scalar(interval[1])?;
    finite_scalar(fraction)?;
    let c = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("datum::point_along_curve", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oalong(kd::curve::point_at_fraction(
            k, &c, interval, fraction, &tol,
        )?))
    })
}

/// The point a fraction of the way along a chain of curves, each over its interval (its own
/// parameter), by arc length from the first's start: the piece's point, its unit tangent and
/// the bound the kernel proves for the whole chain ([`kd::curve::point_at_fraction_of_chain`]).
///
/// # Errors
/// [`DatumRefusal::PastEnd`] for a fraction outside 0 to 1, [`DatumRefusal::LengthBelowFloor`]
/// for a bound past the tolerance, [`DatumRefusal::ChainNotConnected`] for curves not head to
/// tail; [`Error::Argument`] for no curves, a curve the record refuses or a number not finite.
pub fn point_along_curves(curves: &[(Curve, [f64; 2])], fraction: f64) -> Result<Along> {
    finite_scalar(fraction)?;
    let converted = chain_curves(curves)?;
    run("datum::point_along_curves", |k| {
        let tol = kd::Tolerances::of_model(k);
        let pieces: Vec<(&solidcore::eval::Curve, [f64; 2])> =
            converted.iter().map(|(c, i)| (c, *i)).collect();
        Ok(oalong(kd::curve::point_at_fraction_of_chain(
            k, &pieces, fraction, &tol,
        )?))
    })
}

/// A chain's record curves as the kernel's, each over its interval.
fn chain_curves(curves: &[(Curve, [f64; 2])]) -> Result<Vec<(solidcore::eval::Curve, [f64; 2])>> {
    if curves.is_empty() {
        return Err(Error::Argument);
    }
    let mut converted = Vec::new();
    for (curve, interval) in curves {
        finite_scalar(interval[0])?;
        finite_scalar(interval[1])?;
        let c = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
        converted.push((c, *interval));
    }
    Ok(converted)
}

/// The plane square to a chain of curves a fraction of the way along it, where
/// [`point_along_curves`] puts its point, turned with the curve there: normal the tangent in the
/// direction of travel (`reversed` travels from the chain's end), x towards the centre of
/// curvature, y along the binormal ([`kd::curve::section_at_fraction_of_chain`]).
///
/// # Errors
/// [`DatumRefusal::NoCurvature`] where the curve does not bend (a line, a straight stretch, an
/// inflection), [`DatumRefusal::NoDirection`] where it has no tangent, and those of
/// [`point_along_curves`].
pub fn section_along_curves(
    curves: &[(Curve, [f64; 2])],
    fraction: f64,
    reversed: bool,
) -> Result<Section> {
    finite_scalar(fraction)?;
    let converted = chain_curves(curves)?;
    run("datum::section_along_curves", |k| {
        let tol = kd::Tolerances::of_model(k);
        let pieces: Vec<(&solidcore::eval::Curve, [f64; 2])> =
            converted.iter().map(|(c, i)| (c, *i)).collect();
        let s = kd::curve::section_at_fraction_of_chain(k, &pieces, fraction, reversed, &tol)?;
        Ok(Section {
            plane: oplane(s.plane),
            centre: arr(s.centre),
        })
    })
}

/// Where along a chain of curves (each its record, the interval of it walked and whether it is
/// walked from that interval's end) the point `p` lies: the fraction of the chain's length up to its
/// point nearest `p`, which [`point_along_curves`] gives back for a chain walked forwards. Each
/// piece's nearest point is [`crate::curve::closest_point_over`]'s, and lengths are
/// [`crate::curve::arc_length`]'s. Of two places as near to within the linear tolerance (where two
/// pieces meet, or the ends of a closed chain) the first is taken.
///
/// # Errors
/// [`Error::Argument`] for no curves, a curve the record refuses, a number not finite, or a chain
/// with no length; those of the two calls named.
pub fn place_on_curves(chain: &[(Curve, [f64; 2], bool)], p: Point) -> Result<PlaceOnCurves> {
    let tol = run("datum::place_on_curves", |k| {
        Ok(kd::Tolerances::of_model(k).linear)
    })?;
    let mut length = 0.0;
    let mut best: Option<(f64, f64)> = None;
    for (curve, [lo, hi], reversed) in chain {
        let (lo, hi) = (*lo, *hi);
        let whole = crate::curve::arc_length(curve, Some([lo, hi]))?;
        if let Some(near) = crate::curve::closest_point_over(curve, [lo, hi], p, tol)? {
            // The longer side is the one measured: a place at an end leaves the other no length.
            let at = near.parameter.max(lo).min(hi);
            let from_lo = if at - lo < hi - at {
                whole - crate::curve::arc_length(curve, Some([at, hi]))?
            } else {
                crate::curve::arc_length(curve, Some([lo, at]))?
            };
            let along = if *reversed { whole - from_lo } else { from_lo };
            if best.is_none_or(|(_, distance)| near.distance < distance - tol) {
                best = Some((length + along, near.distance));
            }
        }
        length += whole;
    }
    let (at, distance) = best.ok_or(Error::Argument)?;
    let fraction = cad_geom::chain::fraction_at(length, at).ok_or(Error::Argument)?;
    Ok(PlaceOnCurves {
        fraction,
        distance,
        length,
    })
}

/// The circle a curve is: exact for a circle label ([`kd::curve::circle_of`]).
///
/// # Errors
/// [`DatumRefusal::NotCircular`] (no edge index) for any other curve; [`Error::Argument`] for
/// a curve the record refuses.
pub fn curve_circle(curve: &Curve) -> Result<Circle> {
    let c = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("datum::curve_circle", |_| {
        Ok(ocircle(kd::curve::circle_of(&c)?))
    })
}

// ---- a body's edges and faces (D6) ----

/// The kernel curve of record edge `edge`'s label.
fn edge_curve(record: &Brep, edge: usize) -> Result<solidcore::eval::Curve> {
    let e = record.edges.get(edge).ok_or(Error::Argument)?;
    solidcore_convert::curve(&e.curve).map_err(|_| Error::Argument)
}

/// The line an edge's curve is.
///
/// # Errors
/// [`DatumRefusal::NotStraight`] with the edge's index for a curve that is not straight.
pub fn edge_line(record: &Brep, edge: usize) -> Result<Line> {
    let c = edge_curve(record, edge)?;
    run("datum::edge_line", |k| {
        let tol = kd::Tolerances::of_model(k);
        Ok(oline(kd::curve::line_of(&c, &tol)?))
    })
    .map_err(|e| at_edge(e, edge))
}

/// The circle an edge's curve is.
///
/// # Errors
/// [`DatumRefusal::NotCircular`] with the edge's index: only a circle label is certified.
pub fn edge_circle(record: &Brep, edge: usize) -> Result<Circle> {
    let e = record.edges.get(edge).ok_or(Error::Argument)?;
    curve_circle(&e.curve).map_err(|err| at_edge(err, edge))
}

/// How an edge runs beside a point ([`edge_beside`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBeside {
    /// The unit direction the edge runs in where it is nearest the point, either way along it.
    pub direction: [f64; 3],
    /// How far the point is from the edge's line or circle, continued past the edge's ends; from
    /// the edge itself for any other curve.
    pub across: f64,
    /// How far past the edge's end the point lies along that line or circle: 0 beside the edge,
    /// and for any other curve.
    pub past: f64,
    /// How far the point is from the farther end of the edge; `None` for a closed edge.
    pub to_end: Option<f64>,
}

/// How record edge `edge` of `body` runs beside `p`: which way, how far off across it and how far
/// past its end ([`kd::curve::beside`]). `record` is `body`'s, in `order`. `None` where the edge
/// has no point nearest `p` or no direction there.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges or a number not finite; any other kernel error.
pub fn edge_beside(
    body: &Body,
    order: &Order,
    record: &Brep,
    edge: usize,
    p: Point,
) -> Result<Option<EdgeBeside>> {
    let to_end = farther_end(record, edge, p)?;
    let Some(near) = body.edge_closest_point(order, edge, p)? else {
        return Ok(None);
    };
    // A label that is no kernel curve (a traced one) is no line and no circle.
    if let Ok(label) = edge_curve(record, edge) {
        let whole = run("datum::edge_beside", |k| {
            let tol = kd::Tolerances::of_model(k);
            kd::curve::beside(&label, v(p), near.distance, &tol)
        })?;
        if let Some(b) = whole {
            return Ok(Some(EdgeBeside {
                direction: arr(b.tangent),
                across: b.across,
                past: b.past,
                to_end,
            }));
        }
    }
    let e = order::edge(order, edge)?;
    let direction = read_body("datum::edge_beside", body, |k, b| {
        let curve = topology::curve(b, e)?
            .ok_or_else(|| solidcore::SolidError::null_pointer("ops::edge_beside"))?;
        // From inside the edge at either end.
        let at_start = near.parameter <= topology::interval(b, e)?.min();
        let jet = curve.evaluate(k, near.parameter, 1, at_start, true)?;
        Ok(jet.get(1).and_then(|d| cad_geom::vector::unit(arr(*d))))
    })?;
    Ok(direction.map(|direction| EdgeBeside {
        direction,
        across: near.distance,
        past: 0.0,
        to_end,
    }))
}

/// How far `p` is from the farther end of record edge `edge`; `None` for a closed edge.
fn farther_end(record: &Brep, edge: usize, p: Point) -> Result<Option<f64>> {
    let [start, end] = record.edges.get(edge).ok_or(Error::Argument)?.vertices;
    if start == end {
        return Ok(None);
    }
    let to = |i: u32| -> Result<f64> {
        let vertex = record.vertices.get(i as usize).ok_or(Error::Argument)?;
        Ok(crate::measure::point_distance(p, vertex.point)?.value)
    };
    Ok(Some(to(start)?.max(to(end)?)))
}

/// A face's analytic surface, or `None` when its surface is of another kind. A blend is analytic
/// only where its definition is a torus ([`Exact::Torus`]).
fn face_kind(record: &Brep, face: usize) -> Result<Option<Analytic>> {
    let f = record.faces.get(face).ok_or(Error::Argument)?;
    match &f.surface {
        Surface::Blend { .. } => match FaceSurface::of(record, face)?.exact() {
            Exact::Torus {
                centre,
                axis,
                major,
                minor,
            } => Ok(Some(Analytic::Torus {
                centre: *centre,
                axis: *axis,
                major: *major,
                minor: *minor,
            })),
            _ => Ok(None),
        },
        label => {
            let s = solidcore_convert::surface(label).map_err(|_| Error::Argument)?;
            run("datum::face_kind", |_| match kd::surface::analytic_of(&s) {
                Ok(a) => Ok(Some(oanalytic(&a))),
                Err(e) if e.datum_failure() == Some(&kd::DatumFailure::NotAnalytic) => Ok(None),
                Err(e) => Err(e),
            })
        }
    }
}

/// A face's analytic surface.
///
/// # Errors
/// [`DatumRefusal::NotAnalytic`] with the face's index for a surface of another kind.
pub fn face_analytic(record: &Brep, face: usize) -> Result<Analytic> {
    face_kind(record, face)?.ok_or(Error::Datum(DatumRefusal::NotAnalytic { face: Some(face) }))
}

/// The axis of a face's cylinder, cone or torus.
///
/// # Errors
/// [`DatumRefusal::NoAxis`] with the face's index for any other face.
pub fn face_axis(record: &Brep, face: usize) -> Result<Line> {
    match face_kind(record, face)? {
        Some(a) => surface_axis(&a).map_err(|e| at_face(e, face)),
        None => Err(Error::Datum(DatumRefusal::NoAxis { face: Some(face) })),
    }
}

/// The centre of a face's sphere or torus.
///
/// # Errors
/// [`DatumRefusal::NoCentre`] with the face's index for any other face.
pub fn face_centre(record: &Brep, face: usize) -> Result<Point> {
    match face_kind(record, face)? {
        Some(a) => surface_centre(&a).map_err(|e| at_face(e, face)),
        None => Err(Error::Datum(DatumRefusal::NoCentre { face: Some(face) })),
    }
}

/// The point of a face nearest `at`, and the unit normal there. An analytic face is taken in
/// closed form; any other face is the kernel's nearest point of its surface within the face's
/// parameter box, found by a local Newton iteration from the middle of the box (the nearest
/// point of the face's own surface, not of the trimmed face: the trim loops do not bound it).
///
/// # Errors
/// The kernel's refusals, with the face's index where it names one.
pub fn face_foot_and_normal(record: &Brep, face: usize, at: Point) -> Result<(Point, [f64; 3])> {
    finite(&[at])?;
    if let Some(a) = face_kind(record, face)? {
        return surface_foot_and_normal(&a, at).map_err(|e| at_face(e, face));
    }
    let surface = FaceSurface::of(record, face)?;
    let closest = surface.closest_point_from_middle(at)?;
    let normal = surface.normal(closest.uv)?;
    Ok((closest.point, normal))
}

/// The plane tangent to a face at the point of it nearest `at`: origin there, normal the face's.
///
/// # Errors
/// As [`face_foot_and_normal`].
pub fn tangent_plane(record: &Brep, face: usize, at: Point) -> Result<Plane> {
    let (foot, normal) = face_foot_and_normal(record, face, at)?;
    run("datum::tangent_plane", |_| {
        Ok(oplane(kd::Plane::from_normal(v(foot), v(normal))?))
    })
}

/// The line along a face's normal at the point of it nearest `at`.
///
/// # Errors
/// As [`face_foot_and_normal`].
pub fn normal_line(record: &Brep, face: usize, at: Point) -> Result<Line> {
    let (foot, normal) = face_foot_and_normal(record, face, at)?;
    run("datum::normal_line", |_| {
        Ok(oline(kd::Line::new(v(foot), v(normal))?))
    })
}

/// The point a fraction of the way along an edge from its start (the start of its interval).
/// SolidCraft flips it to the direction it draws.
///
/// # Errors
/// [`DatumRefusal::PastEnd`] for a fraction outside 0 to 1.
pub fn point_along_edge(record: &Brep, edge: usize, fraction: f64) -> Result<Along> {
    let e = record.edges.get(edge).ok_or(Error::Argument)?;
    let interval = edge_curve_interval(e).ok_or(Error::Argument)?;
    point_along_curve(&e.curve, interval, fraction)
}

/// The plane square to an edge a fraction of the way along it from its start, turned with the
/// edge's curve there ([`section_along_curves`]).
///
/// # Errors
/// As [`section_along_curves`].
pub fn section_along_edge(
    record: &Brep,
    edge: usize,
    fraction: f64,
    reversed: bool,
) -> Result<Section> {
    let e = record.edges.get(edge).ok_or(Error::Argument)?;
    let interval = edge_curve_interval(e).ok_or(Error::Argument)?;
    section_along_curves(&[(e.curve.clone(), interval)], fraction, reversed)
}

/// The vertex nearest `p` (the lowest index on a tie) and its point.
///
/// # Errors
/// [`DatumRefusal::NoVertex`] for a body with no vertex.
pub fn nearest_vertex(record: &Brep, p: Point) -> Result<(usize, Point)> {
    finite(&[p])?;
    let points: Vec<solidcore::Vec3> = record.vertices.iter().map(|x| v(x.point)).collect();
    let index = run("datum::nearest_vertex", |_| {
        Ok(kd::nearest_point(&points, v(p))?.0)
    })?;
    let point = record.vertices.get(index).ok_or(Error::Argument)?.point;
    Ok((index, point))
}

#[cfg(test)]
// The tests check against closed forms (unit normals, distances); ops itself computes none.
#[allow(clippy::disallowed_methods)]
mod tests;
