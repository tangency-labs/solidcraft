//! Where two mid-planes meet, and moving a mid-sheet's boundary edge onto that line: the
//! geometry of a joint between two mid-surfaces. A mid-sheet is the part of a wall's halfway
//! plane that its two faces share; where it meets another wall's sheet, its boundary edge there
//! stands where the wall's faces end, not on the line the two halfway planes meet in. Moving
//! the edge onto that line, and meeting the edges beside it again, extends the sheet at an inside
//! corner (an L bracket) and trims it where it runs past the other wall (a T junction).
//!
//! Where a flat wall meets a round one the joint is curved: the halfway plane meets the halfway
//! cylinder in a circle (the plane square to the axis: a tube standing on a plate, a ring round a
//! tube), an ellipse (across it at a slant), or lines (along it: a rib on a tube)
//! ([`plane_meets_cylinder`]). A bore through a flat wall crosses its halfway plane in the same
//! curve, the exact edge of the hole the sheet carries. An ellipse is read in a sheet's frame as
//! four exact rational quadratic quarters ([`ellipse_in_frame`]); a round sheet's end is carried
//! along the axis to the joint ([`along_axis_to_plane`], [`onto_cylinder`]). A flat sheet ends
//! on such a circle through exact regions about it ([`circle_joint_bands`]), and reaches all the
//! way round the wall only when it covers the whole band beside it ([`band_coverage`]).
//!
//! A sheet is a polygon of straight edges in one plane, as a list of 3D corners in order.
//! Planes and lines meet within the kernel's angular tolerance ([`Tolerances::ang_tol_rad`]) and
//! lines that are meant to cross in a plane must come within its zone tolerance of one another
//! ([`Tolerances::zone_tol_3d`]).
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.
//!
//! [`Tolerances::ang_tol_rad`]: crate::kernel::Tolerances::ang_tol_rad
//! [`Tolerances::zone_tol_3d`]: crate::kernel::Tolerances::zone_tol_3d

use crate::error::{Result, SolidError};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Point2;
use crate::nurbs::math::gamma;
use crate::prism::profile::{Area, Loop2, Region2, Seg2};
use crate::surface::face_pair::OutwardPlane;
use crate::surface::mid_sheet::{in_frame, Frame};
use std::f64::consts::TAU;

const MEET: &str = "surface::mid_joint::planes_meeting";
const MOVE: &str = "surface::mid_joint::move_edge_onto_line";

/// The most corners a polygon may have.
pub const MAX_CORNERS: usize = 100_000;

/// A line: a point on it and its unit direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line3 {
    /// A point on the line.
    pub point: Point3,
    /// The line's unit direction.
    pub direction: Vec3,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The line two planes meet in, or `None` when they are parallel within the angular tolerance
/// (whether they face the same way or opposite ways), or so near parallel that no point of the
/// line can be placed within the zone tolerance of both at this precision.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point or normal that is not finite, or a normal of zero
/// length.
pub fn planes_meeting(
    kernel: &Kernel,
    a: &OutwardPlane,
    b: &OutwardPlane,
) -> Result<Option<Line3>> {
    if !(finite(a.point) && finite(b.point) && finite(a.outward) && finite(b.outward)) {
        return Err(SolidError::InvalidInput {
            operation: MEET,
            reason: "a plane's point and normal must be finite",
        });
    }
    let (ua, ub) = (a.outward.unitize()?, b.outward.unitize()?);
    let along = ua.cross(ub);
    let sine_squared = along.length_squared();
    let tol = det::sin(kernel.tolerances.ang_tol_rad());
    // Parallel within the angular tolerance, or to working precision (no direction to unitize).
    if sine_squared <= tol * tol || sine_squared < crate::math::EFF_ZERO_SQ {
        return Ok(None);
    }
    // The point of both planes nearest the origin: with n = ua × ub and d the planes' offsets,
    // p = (da (ub × n) + db (n × ua)) / |n|^2, for p . ua = da (ua . (ub × n) = n . n), p . ub = db
    // and p . n = 0. It is built from n alone, not from 1 - (ua . ub)^2, which loses its digits
    // to cancellation as the planes near parallel.
    let (da, db) = (a.point.dot(ua), b.point.dot(ub));
    let point = ((ub.cross(along) * da) + (along.cross(ua) * db)) * (1.0 / sine_squared);
    // Planes so near parallel (under a tiny angular tolerance) that rounding moves the point off
    // either plane by more than the zone tolerance meet in no line this precision can place; nor
    // do planes whose point overflows (a NaN residual fails the test).
    let zone = kernel.tolerances.zone_tol_3d;
    if !(point.distance_along(a.point, ua).abs() <= zone
        && point.distance_along(b.point, ub).abs() <= zone)
    {
        return Ok(None);
    }
    Ok(Some(Line3 {
        point,
        direction: along.unitize()?,
    }))
}

/// Where two lines in one plane cross, or `None` when they are parallel within the angular
/// tolerance.
fn crossing(
    kernel: &Kernel,
    (p, d): (Point3, Vec3),
    (q, e): (Point3, Vec3),
) -> Result<Option<Point3>> {
    let n = d.cross(e);
    let n2 = n.length_squared();
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    if n2 <= sine * sine {
        return Ok(None);
    }
    let r = q - p;
    let (t, s) = (r.cross(e).dot(n) / n2, r.cross(d).dot(n) / n2);
    let (on_first, on_second) = (p + (d * t), q + (e * s));
    // Lines meant to cross in a plane do; skew ones are not this polygon's plane.
    if (on_first - on_second).length() > kernel.tolerances.zone_tol_3d {
        return Err(SolidError::InvalidInput {
            operation: MOVE,
            reason: "the line is not in the polygon's plane",
        });
    }
    Ok(Some(on_first))
}

/// The index after `i` among `n`, going round.
fn next(i: usize, n: usize) -> usize {
    if i + 1 >= n {
        0
    } else {
        i + 1
    }
}

/// The index before `i` among `n`, going round.
fn before(i: usize, n: usize) -> usize {
    if i == 0 {
        n.saturating_sub(1)
    } else {
        i - 1
    }
}

/// Moves edge `edge` of `polygon` (from corner `edge` to the corner after it) onto `line`, and
/// meets the edges beside it again there: the two corners of the edge slide along their
/// neighbouring edges to the line. The sheet grows where the line lies outside the polygon and
/// shrinks where it lies inside. `None` when the edge is not parallel to the line within the
/// angular tolerance, or a neighbouring edge is.
///
/// # Errors
/// [`SolidError::InvalidInput`] for fewer than three or more than [`MAX_CORNERS`] corners, a
/// corner or line that is not finite, an edge index past the corners, two corners at one place
/// where an edge's direction is needed, or a line that is not in the polygon's plane (it does
/// not meet a neighbouring edge within the zone tolerance).
pub fn move_edge_onto_line(
    kernel: &Kernel,
    polygon: &[Point3],
    edge: usize,
    line: &Line3,
) -> Result<Option<Vec<Point3>>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: MOVE,
        reason,
    };
    let n = polygon.len();
    if !(3..=MAX_CORNERS).contains(&n) {
        return Err(bad("a polygon has three or more corners, and not too many"));
    }
    if !polygon.iter().all(|p| finite(*p)) || !finite(line.point) || !finite(line.direction) {
        return Err(bad("corners and the line must be finite"));
    }
    // Before `next(edge, n)`, whose `edge + 1` would overflow at `usize::MAX`.
    if edge >= n {
        return Err(bad("an edge past the corners"));
    }
    let corner = |i: usize| {
        polygon
            .get(i)
            .copied()
            .ok_or_else(|| bad("an edge past the corners"))
    };
    let (k, k1) = (edge, next(edge, n));
    let (a, b) = (corner(k)?, corner(k1)?);
    let along = line.direction.unitize()?;
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    if (b - a).unitize()?.cross(along).length() > sine {
        return Ok(None);
    }
    let (p, q) = (corner(before(k, n))?, corner(next(k1, n))?);
    let line_of =
        |from: Point3, to: Point3| -> Result<(Point3, Vec3)> { Ok((from, (to - from).unitize()?)) };
    let target = (line.point, along);
    let Some(new_a) = crossing(kernel, line_of(p, a)?, target)? else {
        return Ok(None);
    };
    let Some(new_b) = crossing(kernel, line_of(b, q)?, target)? else {
        return Ok(None);
    };
    let moved = polygon
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if i == k {
                new_a
            } else if i == k1 {
                new_b
            } else {
                *c
            }
        })
        .collect();
    Ok(Some(moved))
}

const CYLINDER: &str = "surface::mid_joint::plane_meets_cylinder";
const CONICS: &str = "surface::mid_joint::ellipse_in_frame";
const ALONG: &str = "surface::mid_joint::along_axis_to_plane";
const ONTO: &str = "surface::mid_joint::onto_cylinder";
const RIM: &str = "surface::mid_joint::circle_off_plane";
const BANDS: &str = "surface::mid_joint::circle_joint_bands";
const COVER: &str = "surface::mid_joint::band_coverage";

/// An ellipse in space: its centre and two semi-axes at right angles (a circle when they are
/// equally long).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse3 {
    /// The centre.
    pub centre: Point3,
    /// The first semi-axis: from the centre to the ellipse, the longer one.
    pub major: Vec3,
    /// The second semi-axis, at right angles to the first.
    pub minor: Vec3,
}

/// Where a plane meets a cylinder: what the halfway plane of a flat wall and the halfway
/// cylinder of a round wall have in common (the curve their joint lies on), or where a bore
/// crosses a flat wall's halfway plane (the edge of the hole the sheet carries).
#[derive(Debug, Clone, PartialEq)]
pub enum PlaneCylinder {
    /// The plane runs along the axis (the normal at right angles to it to working precision,
    /// [`EFF_ZERO`](crate::math::EFF_ZERO): a line tilted by any more leaves the cylinder): the
    /// lines it cuts the cylinder in, two, or one where it touches the cylinder (within the zone
    /// tolerance).
    Lines(Vec<Line3>),
    /// The plane crosses the axis: the exact ellipse, whose minor semi-axis is the radius and
    /// whose major one is the radius over the cosine of the angle `θ` between the plane's normal
    /// and the axis. `square`: `r·tan θ` is no more than the zone tolerance, so the circle of the
    /// radius about the centre square to the axis (a round sheet's end carried to the centre)
    /// lies within the zone tolerance of the plane along the axis everywhere (it leaves the plane
    /// by `r·tan θ·cos φ` at the angle `φ` from the major axis), and of the ellipse (the semi-axes
    /// differ by `r·(1 − cos θ) / cos θ`, no more than `r·tan θ`); a circle-only joint may be made
    /// on it. `tilted`: the plane's normal and the axis are not parallel to working precision
    /// (`sin θ` of [`EFF_ZERO`](crate::math::EFF_ZERO) or more), however small the tilt: a bore
    /// so tilted opens the two faces of a wall in two ellipses side by side, a bore not tilted in
    /// one circle.
    Ellipse {
        /// The curve.
        ellipse: Ellipse3,
        /// Whether a circle-only joint may be made on the curve: `r·tan θ` within the zone
        /// tolerance.
        square: bool,
        /// Whether the plane is tilted from square to the axis at all (to working precision).
        tilted: bool,
    },
}

/// Where `plane` meets the cylinder of `radius` about the axis through `axis_point` along
/// `axis`. `None` when the plane runs along the axis farther from it than the radius (and the
/// zone tolerance).
///
/// Along the axis (the normal `n` and the unit axis `a` at right angles to working precision),
/// the plane lies `d` from the axis and cuts the cylinder in the lines along `a` through its foot
/// on the plane moved `±r·√((1 − d/r)(1 + d/r))` along `a × n` (`√(r² − d²)`, without squaring
/// `r`). Across it, the axis meets the plane at the centre; the minor semi-axis `r` runs along
/// `a × n` (any direction in the plane when the two are parallel to working precision) and the
/// major one `r / |a · n|` along `n × (a × n)`: a point `x·m + y·M` from the centre lies
/// `√(x² + (a · n)² y²)` from the axis, `r` on the ellipse. A plane tilted within the angular
/// tolerance still gets its exact ellipse: the tolerance does not turn a section into another.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a plane, axis or radius that is not finite, a radius that is
/// not positive, a normal or axis of zero length, lines or an ellipse that cannot be placed in
/// finite numbers (a crossing so shallow that the ellipse overflows), an ellipse whose centre, as
/// placed, lies farther from the plane than the zone tolerance (an axis point so far from the
/// plane that the travel to it rounds the plane's offset away).
pub fn plane_meets_cylinder(
    kernel: &Kernel,
    plane: &OutwardPlane,
    axis_point: Point3,
    axis: Vec3,
    radius: f64,
) -> Result<Option<PlaneCylinder>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: CYLINDER,
        reason,
    };
    if !(finite(plane.point)
        && finite(plane.outward)
        && finite(axis_point)
        && finite(axis)
        && radius.is_finite())
    {
        return Err(bad("the plane, the axis and the radius must be finite"));
    }
    if radius <= 0.0 {
        return Err(bad("the radius must be positive"));
    }
    let (n, a) = (plane.outward.unitize()?, axis.unitize()?);
    let cosine = a.dot(n);
    let zone = kernel.tolerances.zone_tol_3d;
    if cosine.abs() <= crate::math::EFF_ZERO {
        // Along the axis: the axis's direction in the plane, and the way across it there.
        let along = (a - (n * cosine)).unitize()?;
        let across = along.cross(n).unitize()?;
        let d = axis_point.distance_along(plane.point, n);
        if d.abs() > radius + zone {
            return Ok(None);
        }
        let foot = axis_point - (n * d);
        let lines: Vec<Line3> = if d.abs() >= radius - zone {
            vec![Line3 {
                point: foot,
                direction: along,
            }]
        } else {
            // √(r² − d²) as r·√((1 − q)(1 + q)), q = d / r in (−1, 1): no square of r to
            // overflow.
            let q = d / radius;
            let half = radius * ((1.0 - q) * (1.0 + q)).sqrt();
            [half, -half]
                .into_iter()
                .map(|s| Line3 {
                    point: foot + (across * s),
                    direction: along,
                })
                .collect()
        };
        if !lines.iter().all(|l| finite(l.point)) {
            return Err(bad(
                "the lines the plane cuts the cylinder in cannot be placed in finite numbers",
            ));
        }
        return Ok(Some(PlaneCylinder::Lines(lines)));
    }
    // The axis meets the plane at the centre.
    let t = plane.point.distance_along(axis_point, n) / cosine;
    let centre = axis_point + (a * t);
    // The exact ellipse whatever the tilt: the minor semi-axis along a × n, the major across it.
    // Only when a × n has no direction to working precision (the plane square to the axis), any
    // direction in the plane will do, and the ellipse is the circle.
    let across = a.cross(n);
    let (minor, major, tilted) = if let Ok(m) = across.unitize() {
        (m * radius, n.cross(m) * (radius / cosine.abs()), true)
    } else {
        let other = if n.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let m = n.cross(other).unitize()?;
        (m * radius, n.cross(m) * radius, false)
    };
    if !(finite(centre) && finite(major)) {
        return Err(bad(
            "the plane crosses the cylinder too shallowly to place the ellipse",
        ));
    }
    // The centre as placed must lie on the plane: an axis given far from where it meets the plane
    // (the plane z = 1, the axis's point at z = −1e16) carries a travel that rounds away the
    // plane's own offset, and its centre would miss the plane (z = 0) while every number stays
    // finite.
    if centre.distance_along(plane.point, n).abs() > zone {
        return Err(bad(
            "the axis's point lies too far from the plane to place the centre on it in floating point",
        ));
    }
    // r·tan θ = r·(sin θ / cos θ), sin θ = |a × n| of the unit vectors: no square of the radius
    // to overflow (a square cut of any finite radius gives 0). Not tilted: 0 exactly.
    let spread = if tilted {
        radius * (across.length() / cosine.abs())
    } else {
        0.0
    };
    let square = spread <= zone;
    Ok(Some(PlaneCylinder::Ellipse {
        ellipse: Ellipse3 {
            centre,
            major,
            minor,
        },
        square,
        tilted,
    }))
}

/// A rational quadratic arc in a plane frame's coordinates: from `a` to `b` with the control
/// point `apex` weighted `w` (the ends weighted 1). A quarter of an ellipse is one exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conic2 {
    /// Its start.
    pub a: [f64; 2],
    /// Its control point.
    pub apex: [f64; 2],
    /// Its end.
    pub b: [f64; 2],
    /// The control point's weight.
    pub w: f64,
}

/// `ellipse` read in `frame` (dropped onto the frame's plane along its normal, when it lies in
/// another, which keeps an ellipse an ellipse) as its four quarters, exact rational quadratic
/// arcs, running counter-clockwise in the frame's coordinates: from the end of one semi-axis to
/// the next, the control point at the corner of the box the two span, weighted `cos 45°`. Two
/// semi-axes `U` and `V` that are conjugate (a circle's two radii at right angles, mapped by any
/// affine map) give the ellipse `c + U cos t + V sin t`, which those quarters are.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an ellipse or frame that is not finite, an ellipse that is a
/// segment or a point in the frame (its plane at right angles to the frame's), or one so small
/// for its distance from the frame's origin that its quarters' points, placed in the frame's
/// coordinates, no longer span it (the area they span off its own by more than a millionth).
pub fn ellipse_in_frame(frame: &Frame, ellipse: &Ellipse3) -> Result<[Conic2; 4]> {
    if !(finite(ellipse.centre) && finite(ellipse.major) && finite(ellipse.minor)) {
        return Err(SolidError::InvalidInput {
            operation: CONICS,
            reason: "the ellipse must be finite",
        });
    }
    // Checks the frame, too.
    let c = in_frame(frame, ellipse.centre)?;
    // A vector's coordinates: its components along the frame's axes, read directly (adding it to
    // a distant origin first would round a short vector away).
    let read = |v: Vec3| [v.dot(frame.x), v.dot(frame.y)];
    let (u, mut v) = (read(ellipse.major), read(ellipse.minor));
    let turn = u[0] * v[1] - u[1] * v[0];
    let size = (u[0].abs() + u[1].abs()).max(v[0].abs() + v[1].abs());
    if !turn.is_finite() || turn.abs() <= size * size * 1e-12 {
        return Err(SolidError::InvalidInput {
            operation: CONICS,
            reason: "the ellipse is edge-on to the frame's plane",
        });
    }
    // Counter-clockwise: the second semi-axis a quarter turn on from the first.
    if turn < 0.0 {
        v = [-v[0], -v[1]];
    }
    let at = |s: f64, t: f64, d: [f64; 2], e: [f64; 2]| {
        [c[0] + s * d[0] + t * e[0], c[1] + s * d[1] + t * e[1]]
    };
    let (e0, e1, e2, e3) = (
        at(1.0, 0.0, u, v),
        at(0.0, 1.0, u, v),
        at(-1.0, 0.0, u, v),
        at(0.0, -1.0, u, v),
    );
    // The points as placed: the semi-axes they span (half the way between opposite ends) must
    // still be the ellipse's. Far from the frame's origin, adding a short semi-axis to the centre
    // rounds it away (a unit circle about (2^54, 0): every end at x = 2^54), and the quarters
    // would be a point or a segment.
    let half = |p: [f64; 2], q: [f64; 2]| [0.5 * (p[0] - q[0]), 0.5 * (p[1] - q[1])];
    let (pu, pv) = (half(e0, e2), half(e1, e3));
    let placed = pu[0] * pv[1] - pu[1] * pv[0];
    if !(placed.is_finite() && (placed - turn.abs()).abs() <= turn.abs() * 1e-6) {
        return Err(SolidError::InvalidInput {
            operation: CONICS,
            reason: "the ellipse is too small for its distance from the frame's origin",
        });
    }
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = |a: [f64; 2], apex: [f64; 2], b: [f64; 2]| Conic2 { a, apex, b, w };
    Ok([
        quarter(e0, at(1.0, 1.0, u, v), e1),
        quarter(e1, at(-1.0, 1.0, u, v), e2),
        quarter(e2, at(-1.0, -1.0, u, v), e3),
        quarter(e3, at(1.0, -1.0, u, v), e0),
    ])
}

/// How far `point` lies from `plane` measured along `axis` (in the axis's units of length, signed:
/// positive where the plane lies ahead along the axis). `None` when the axis runs along the plane
/// within the angular tolerance.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point, plane or axis that is not finite, a normal or
/// axis of zero length, or a distance too large to represent.
pub fn along_axis_to_plane(
    kernel: &Kernel,
    plane: &OutwardPlane,
    point: Point3,
    axis: Vec3,
) -> Result<Option<f64>> {
    if !(finite(plane.point) && finite(plane.outward) && finite(point) && finite(axis)) {
        return Err(SolidError::InvalidInput {
            operation: ALONG,
            reason: "the plane, the point and the axis must be finite",
        });
    }
    let (n, a) = (plane.outward.unitize()?, axis.unitize()?);
    let cosine = a.dot(n);
    if cosine.abs() <= det::sin(kernel.tolerances.ang_tol_rad()) {
        return Ok(None);
    }
    let distance = plane.point.distance_along(point, n) / cosine;
    if !distance.is_finite() {
        return Err(SolidError::InvalidInput {
            operation: ALONG,
            reason: "the distance along the axis to the plane is too large to represent",
        });
    }
    Ok(Some(distance))
}

/// The farthest the whole circle `centre + radius·(cos t·x + sin t·y)` (`x` and `y` its frame's
/// unit axes, at right angles) lies from `plane`, exactly and with no sampling: with `n` the plane's
/// unit normal and `m` the circle's (`x × y`, unitized), a point of the circle lies
/// `n · (centre − p) + radius·(cos t (n · x̂) + sin t (n · ŷ))` from it, whose largest size over `t`
/// is `|n · (centre − p)| + radius·√(1 − (n · m)²)`. The root is taken as `|n × m|` (the sine of
/// the angle between the two planes), which is the same number without the cancellation of
/// `1 − (n · m)²` at a small tilt.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a plane, centre, axis or radius that is not finite, a
/// negative radius, a normal of zero length, axes with no normal (parallel or of zero length), or
/// a distance too large to represent.
pub fn circle_off_plane(
    plane: &OutwardPlane,
    centre: Point3,
    x: Vec3,
    y: Vec3,
    radius: f64,
) -> Result<f64> {
    let bad = |reason| SolidError::InvalidInput {
        operation: RIM,
        reason,
    };
    if !(finite(plane.point)
        && finite(plane.outward)
        && finite(centre)
        && finite(x)
        && finite(y)
        && radius.is_finite())
    {
        return Err(bad("the plane, the circle and its radius must be finite"));
    }
    if radius < 0.0 {
        return Err(bad("the radius must not be negative"));
    }
    let n = plane.outward.unitize()?;
    let m = x
        .cross(y)
        .unitize()
        .map_err(|_| bad("the circle's axes must span a plane"))?;
    let off = centre.distance_along(plane.point, n).abs() + radius * n.cross(m).length();
    if !off.is_finite() {
        return Err(bad(
            "the circle's distance from the plane is too large to represent",
        ));
    }
    Ok(off)
}

/// Whether the whole circle of [`circle_off_plane`] lies within `tol` of `plane`.
///
/// # Errors
/// Those of [`circle_off_plane`], and a tolerance that is not finite or is negative.
pub fn circle_on_plane(
    plane: &OutwardPlane,
    centre: Point3,
    x: Vec3,
    y: Vec3,
    radius: f64,
    tol: f64,
) -> Result<bool> {
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(SolidError::InvalidInput {
            operation: RIM,
            reason: "the tolerance must be finite and not negative",
        });
    }
    Ok(circle_off_plane(plane, centre, x, y, radius)? <= tol)
}

/// `point` moved straight out from (or in toward) the axis through `axis_point` along `axis`
/// onto the cylinder of `radius` about it: the same place along the axis and the same angle
/// round it. The point moves only across the axis, by its radial offset `p − a ((p − o) · a)`
/// read from the point itself: no foot on the axis is rebuilt, so a reference point far along the
/// axis does not round the point's own place along it away.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point, axis or radius that is not finite, a radius that is
/// not positive, an axis of zero length, a point on the axis (no way out from it), or a result
/// that cannot be placed in finite numbers.
pub fn onto_cylinder(axis_point: Point3, axis: Vec3, radius: f64, point: Point3) -> Result<Point3> {
    let bad = |reason| SolidError::InvalidInput {
        operation: ONTO,
        reason,
    };
    if !(finite(axis_point) && finite(axis) && finite(point) && radius.is_finite()) {
        return Err(bad("the point, the axis and the radius must be finite"));
    }
    if radius <= 0.0 {
        return Err(bad("the radius must be positive"));
    }
    let a = axis.unitize()?;
    let rel = point - axis_point;
    let radial = rel - (a * rel.dot(a));
    let out = radial
        .unitize()
        .map_err(|_| bad("the point lies on the axis"))?;
    let moved = point + (out * (radius - radial.length()));
    if !finite(moved) {
        return Err(bad("the point moved onto the cylinder is not finite"));
    }
    Ok(moved)
}

/// A circle a flat sheet is joined to a round wall on, read in the flat sheet's frame: its
/// centre (on the wall's axis), the joint's radius (the wall's halfway radius), and the round
/// wall's inner and outer radii.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointCircle {
    /// The centre, on the round wall's axis.
    pub centre: Point2,
    /// The joint's radius: the round wall's halfway radius.
    pub radius: f64,
    /// The round wall's inner radius.
    pub inner: f64,
    /// The round wall's outer radius.
    pub outer: f64,
}

/// The regions a circle joint is made with ([`circle_joint_bands`]), each about the circle's
/// centre, in the flat sheet's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct JointBands {
    /// The disc of the round wall's outer radius: a plate the wall stands on closes its sheet
    /// over it (the wall's foot is the joint's).
    pub outer_disc: Region2,
    /// The disc of the joint's radius: what that plate's sheet leaves open.
    pub joint_disc: Region2,
    /// The disc of the wall's inner radius: what the floor of a bore keeps of its sheet.
    pub inner_disc: Region2,
    /// The ring from the inner radius out to the joint's: what the floor's sheet gains (its own
    /// holes stay open).
    pub rim: Region2,
    /// The ring from the inner radius to the outer (the wall's foot): what the floor of a bore
    /// takes away from its sheet before it gains the rim, so the sheet's other parts are kept.
    pub foot: Region2,
    /// The ring just outside the wall, as wide as the wall is thick: a plate reaches all the way
    /// round the wall when its sheet covers all of it.
    pub outside: Region2,
    /// The band just inside the bore, as wide as the wall is thick (the whole disc of the inner
    /// radius when the bore is narrower): a floor reaches all the way round when its sheet covers
    /// all of it.
    pub inside: Region2,
}

/// How much of a band a sheet covers ([`band_coverage`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// None of it.
    Clear,
    /// Some of it, not all.
    Part,
    /// All of it.
    Whole,
}

/// The full circle of `r` about `c`, one counter-clockwise arc from angle 0.
fn circle_loop(c: Point2, r: f64) -> Loop2 {
    Loop2 {
        segs: vec![Seg2::Arc {
            center: c,
            radius: r,
            start: 0.0,
            sweep: TAU,
        }],
    }
}

/// The regions circle joint `c` is made with: the discs of the wall's outer radius, of the
/// joint's and of the wall's inner radius, the rings from the inner radius to the joint's and to
/// the outer radius, the ring a wall thickness wide just outside the wall and the band a wall thickness wide just inside
/// the bore. Circles are exact full arcs; holes run clockwise.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a circle that is not finite, radii not ordered `0 < inner ≤
/// radius ≤ outer` with `inner < outer`, or a band too wide to represent.
pub fn circle_joint_bands(c: &JointCircle) -> Result<JointBands> {
    let bad = |reason| SolidError::InvalidInput {
        operation: BANDS,
        reason,
    };
    if !(c.centre.x.is_finite()
        && c.centre.y.is_finite()
        && c.radius.is_finite()
        && c.inner.is_finite()
        && c.outer.is_finite())
    {
        return Err(bad("the circle must be finite"));
    }
    if c.inner <= 0.0 || c.radius < c.inner || c.outer < c.radius || c.outer <= c.inner {
        return Err(bad(
            "the radii must run 0 < inner <= radius <= outer, inner < outer",
        ));
    }
    let width = c.outer - c.inner;
    let beyond = c.outer + width;
    if !beyond.is_finite() {
        return Err(bad("the band outside the wall is too wide to represent"));
    }
    let disc = |r: f64| Region2 {
        outer: circle_loop(c.centre, r),
        holes: Vec::new(),
    };
    let ring = |from: f64, to: f64| Region2 {
        outer: circle_loop(c.centre, to),
        holes: vec![circle_loop(c.centre, from).reversed()],
    };
    Ok(JointBands {
        outer_disc: disc(c.outer),
        joint_disc: disc(c.radius),
        inner_disc: disc(c.inner),
        rim: ring(c.inner, c.radius),
        foot: ring(c.inner, c.outer),
        outside: ring(c.outer, beyond),
        inside: if c.inner > width {
            ring(c.inner - width, c.inner)
        } else {
            disc(c.inner)
        },
    })
}

/// The area `regions` cover: each region's outer loop's area less its holes', summed (loops
/// read whichever way they run).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a malformed segment.
pub fn regions_area(regions: &[Region2]) -> Result<f64> {
    Ok(regions_area_bounded(regions)?.value)
}

/// [`regions_area`] with a proved bound on its rounding: each loop's own bound, and the sum's,
/// `gamma(k + 1)` times the sum of the loops' sizes for `k` loops (Higham §3.1).
fn regions_area_bounded(regions: &[Region2]) -> Result<Area> {
    let mut value = 0.0;
    let mut bound = 0.0;
    let mut size = 0.0;
    let mut terms = 0;
    for r in regions {
        for (i, lp) in r.loops().enumerate() {
            let a = lp.signed_area()?;
            let v = a.value.abs();
            value += if i == 0 { v } else { -v };
            bound += a.bound;
            size += v;
            terms += 1;
        }
    }
    Ok(Area {
        value,
        bound: bound + gamma(terms + 1) * size,
    })
}

/// A length a segment does not exceed: a line's and an arc's own (`|r · sweep|`), a Bézier's or
/// a conic's control polygon (the curve lies in the polygon's convex hull, so is no longer).
fn length_at_most(s: &Seg2) -> f64 {
    match s {
        Seg2::Line { a, b } => a.distance(*b),
        Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs(),
        Seg2::Cubic { p0, p1, p2, p3 } => p0.distance(*p1) + p1.distance(*p2) + p2.distance(*p3),
        Seg2::Conic { a, apex, b, .. } => a.distance(*apex) + apex.distance(*b),
        Seg2::Bezier { n, p } => {
            let used = usize::from(*n) + 1;
            p.iter()
                .take(used)
                .zip(p.iter().skip(1).take(used.saturating_sub(1)))
                .map(|(x, y)| x.distance(*y))
                .sum()
        }
    }
}

/// How much of `band` a sheet covers, from `touched`, what of the sheet lies in the band (the
/// two intersected): [`Coverage::Clear`] for an area of at most `tol²` (`tol` a length),
/// [`Coverage::Whole`] when it falls short of the band's area by at most `tol` times the band's
/// perimeter (outer loop and holes) plus the two areas' proved rounding bounds, else
/// [`Coverage::Part`]. The allowance is the most a sheet whose edges lie within `tol` of the
/// band's edges can leave uncovered: a strip `tol` wide along every edge of the band.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `tol` that is not finite or is negative, a malformed
/// segment, or a band whose allowance is not finite.
pub fn band_coverage(touched: &[Region2], band: &Region2, tol: f64) -> Result<Coverage> {
    let bad = |reason| SolidError::InvalidInput {
        operation: COVER,
        reason,
    };
    if !tol.is_finite() || tol < 0.0 {
        return Err(bad("the tolerance must be finite and not negative"));
    }
    let touched = regions_area_bounded(touched)?;
    if touched.value <= tol * tol {
        return Ok(Coverage::Clear);
    }
    let whole = regions_area_bounded(std::slice::from_ref(band))?;
    let perimeter: f64 = band.loops().flat_map(|l| &l.segs).map(length_at_most).sum();
    let allowance = tol * perimeter + whole.bound + touched.bound;
    if !allowance.is_finite() {
        return Err(bad("the band's edge is too long to represent"));
    }
    Ok(if whole.value - touched.value <= allowance {
        Coverage::Whole
    } else {
        Coverage::Part
    })
}

/// The area `regions` cover when more than `tol²` (`tol` a length), else 0: what of a sheet is
/// still filled over openings once its joints are made.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `tol` that is not finite or is negative, or a malformed
/// segment.
pub fn area_left(regions: &[Region2], tol: f64) -> Result<f64> {
    if !tol.is_finite() || tol < 0.0 {
        return Err(SolidError::InvalidInput {
            operation: COVER,
            reason: "the tolerance must be finite and not negative",
        });
    }
    let left = regions_area(regions)?;
    Ok(if left > tol * tol { left } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;

    fn kernel() -> Kernel {
        Kernel::new(&KernelOptions::default())
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn plane(point: Vec3, outward: Vec3) -> OutwardPlane {
        OutwardPlane { point, outward }
    }

    /// The area of a planar polygon of 3D corners.
    fn area(corners: &[Point3]) -> f64 {
        let mut sum = Vec3::new(0.0, 0.0, 0.0);
        for i in 0..corners.len() {
            sum += corners[i].cross(corners[(i + 1) % corners.len()]);
        }
        sum.length() * 0.5
    }

    #[test]
    fn two_perpendicular_planes_meet_in_the_line_through_both() {
        // y = 1 and x = 1 meet along the z direction through (1, 1, anything).
        let k = kernel();
        let a = plane(v(5.0, 1.0, 3.0), v(0.0, 1.0, 0.0));
        let b = plane(v(1.0, -4.0, 9.0), v(2.0, 0.0, 0.0));
        let line = planes_meeting(&k, &a, &b).unwrap().unwrap();
        assert!(line.direction.z.abs() > 1.0 - 1e-12, "{line:?}");
        assert!(line.direction.x.abs() < 1e-12 && line.direction.y.abs() < 1e-12);
        assert!(
            (line.point.x - 1.0).abs() < 1e-12 && (line.point.y - 1.0).abs() < 1e-12,
            "{line:?}"
        );
        // At an angle: x + y = 2 and x - y = 0 meet where x = y = 1.
        let s = 0.5_f64.sqrt();
        let c = plane(v(1.0, 1.0, 0.0), v(s, s, 0.0));
        let d = plane(v(7.0, 7.0, 0.0), v(s, -s, 0.0));
        let line = planes_meeting(&k, &c, &d).unwrap().unwrap();
        assert!(
            (line.point.x - 1.0).abs() < 1e-12 && (line.point.y - 1.0).abs() < 1e-12,
            "{line:?}"
        );
    }

    #[test]
    fn parallel_planes_do_not_meet_whichever_way_they_face() {
        let k = kernel();
        let a = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        assert_eq!(
            planes_meeting(&k, &a, &plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0))).unwrap(),
            None
        );
        assert_eq!(
            planes_meeting(&k, &a, &plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, -1.0))).unwrap(),
            None
        );
    }

    #[test]
    fn nearly_parallel_planes_under_no_angular_tolerance_meet_on_both_or_not_at_all() {
        let mut k = kernel();
        k.tolerances.ang_tol_deg = 0.0;
        let zone = k.tolerances.zone_tol_3d;
        // x = 1 and the plane through (1, 0, 0) with normal (1, 2^-27, 0): they meet in the line
        // through (1, 0, 0) along z, which is its point nearest the origin. (1 - c^2 rounds to
        // 0 here, and the old form gave the origin, 1 off the first plane.)
        let a = plane(v(1.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let b = plane(v(1.0, 0.0, 0.0), v(1.0, det::powi(2.0_f64, -27), 0.0));
        let line = planes_meeting(&k, &a, &b).unwrap().unwrap();
        assert!((line.point - v(1.0, 0.0, 0.0)).length() < 1e-12, "{line:?}");
        assert!(line.direction.z.abs() > 1.0 - 1e-12, "{line:?}");
        // Whatever the tilt down to the last bits, a line given lies on both planes.
        for e in 20..=60 {
            let t = det::powi(2.0_f64, -e);
            let c = plane(v(3.0, -7.0, 2.0), v(1.0, 1.0, 0.0));
            let d = plane(v(-5.0, 4.0, 9.0), v(1.0 + t, 1.0, 0.0));
            if let Some(l) = planes_meeting(&k, &c, &d).unwrap() {
                for p in [&c, &d] {
                    let n = p.outward.unitize().unwrap();
                    assert!(
                        l.point.distance_along(p.point, n).abs() <= zone,
                        "2^-{e}: {l:?}"
                    );
                }
            }
        }
        // The plane through (M, M, 0) with normal (1, 1, 0) (M = f64::MAX) and z = 0 meet in the
        // line through (M, M, 0) along (1, -1, 0), but its point nearest the origin, (M, M, 0), is
        // built from the offset M·√2, which overflows: the point comes out (inf, inf, NaN), off
        // both planes by NaN. No point can be placed, so none is given.
        let far = plane(v(f64::MAX, f64::MAX, 0.0), v(1.0, 1.0, 0.0));
        let floor = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        assert_eq!(planes_meeting(&k, &far, &floor).unwrap(), None);
    }

    #[test]
    fn an_l_brackets_two_sheets_meet_on_their_joint_line_and_total_the_closed_form() {
        // A 2 mm L bracket, legs 40 and 30 mm outside, 20 mm wide (profile (0,0) (40,0) (40,2)
        // (2,2) (2,30) (0,30), extruded along z). Leg A's halfway plane is y = 1: its faces
        // y = 0 (x 0..40) and y = 2 (x 2..40) share x 2..40. Leg B's is x = 1: faces x = 0 (y
        // 0..30) and x = 2 (y 2..30) share y 2..30.
        let k = kernel();
        let sheet_a = [
            v(2.0, 1.0, 0.0),
            v(40.0, 1.0, 0.0),
            v(40.0, 1.0, 20.0),
            v(2.0, 1.0, 20.0),
        ];
        let sheet_b = [
            v(1.0, 2.0, 0.0),
            v(1.0, 30.0, 0.0),
            v(1.0, 30.0, 20.0),
            v(1.0, 2.0, 20.0),
        ];
        let joint = planes_meeting(
            &k,
            &plane(v(0.0, 1.0, 0.0), v(0.0, 1.0, 0.0)),
            &plane(v(1.0, 0.0, 0.0), v(1.0, 0.0, 0.0)),
        )
        .unwrap()
        .unwrap();
        // Before: 38 x 20 and 28 x 20.
        assert!((area(&sheet_a) - 760.0).abs() < 1e-9 && (area(&sheet_b) - 560.0).abs() < 1e-9);
        // The edges at x = 2 (corner 3 to corner 0) and y = 2 (corner 3 to corner 0) move on.
        let a = move_edge_onto_line(&k, &sheet_a, 3, &joint)
            .unwrap()
            .unwrap();
        let b = move_edge_onto_line(&k, &sheet_b, 3, &joint)
            .unwrap()
            .unwrap();
        assert!(
            a.iter().any(|p| (p.x - 1.0).abs() < 1e-12
                && (p.y - 1.0).abs() < 1e-12
                && p.z.abs() < 1e-12),
            "{a:?}"
        );
        assert!(
            b.iter().any(|p| (p.x - 1.0).abs() < 1e-12
                && (p.y - 1.0).abs() < 1e-12
                && (p.z - 20.0).abs() < 1e-12),
            "{b:?}"
        );
        assert!((area(&a) - 780.0).abs() < 1e-9, "{}", area(&a));
        assert!((area(&b) - 580.0).abs() < 1e-9, "{}", area(&b));
        assert!((area(&a) + area(&b) - 1360.0).abs() < 1e-9);
    }

    #[test]
    fn an_edge_past_the_line_is_trimmed_back_to_it() {
        // A sheet 40 x 20 in z = 0; a wall stands on the line x = 5: the sheet is trimmed to 35.
        let k = kernel();
        let sheet = [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 20.0, 0.0),
            v(0.0, 20.0, 0.0),
        ];
        let wall = Line3 {
            point: v(5.0, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        let trimmed = move_edge_onto_line(&k, &sheet, 3, &wall).unwrap().unwrap();
        assert!((area(&trimmed) - 700.0).abs() < 1e-9, "{trimmed:?}");
    }

    #[test]
    fn an_edge_that_cannot_move_onto_the_line_is_none_and_nonsense_is_refused() {
        let k = kernel();
        let sheet = [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 20.0, 0.0),
            v(0.0, 20.0, 0.0),
        ];
        // The edge at x = 0 is not parallel to a line along x.
        let across = Line3 {
            point: v(5.0, 0.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        assert_eq!(move_edge_onto_line(&k, &sheet, 3, &across).unwrap(), None);
        // A line out of the sheet's plane does not meet its neighbouring edges.
        let off = Line3 {
            point: v(5.0, 0.0, 3.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert!(move_edge_onto_line(&k, &sheet, 3, &off).is_err());
        // Index past the corners, too few corners, non-finite input.
        let on = Line3 {
            point: v(5.0, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert!(move_edge_onto_line(&k, &sheet, 4, &on).is_err());
        assert!(move_edge_onto_line(&k, &sheet, usize::MAX, &on).is_err());
        // The last edge (corner 3 back to corner 0) wraps round and is the one that moves.
        assert!(move_edge_onto_line(&k, &sheet, 3, &on).unwrap().is_some());
        assert!(move_edge_onto_line(&k, &sheet[..2], 0, &on).is_err());
        let nan = [v(f64::NAN, 0.0, 0.0), sheet[1], sheet[2], sheet[3]];
        assert!(move_edge_onto_line(&k, &nan, 3, &on).is_err());
        let nan_line = Line3 {
            point: v(0.0, f64::INFINITY, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert!(move_edge_onto_line(&k, &sheet, 3, &nan_line).is_err());
    }

    /// The distance of `p` from the z axis.
    fn off_z(p: Point3) -> f64 {
        (p.x * p.x + p.y * p.y).sqrt()
    }

    #[test]
    fn a_plane_square_to_a_cylinder_meets_it_in_a_circle_of_its_radius() {
        // A tube's halfway cylinder (radius 9 about z) and a plate's halfway plane z = 2.
        let k = kernel();
        let plane = plane(v(5.0, 7.0, 2.0), v(0.0, 0.0, -1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse,
            square,
            tilted,
        }) = plane_meets_cylinder(&k, &plane, v(0.0, 0.0, -30.0), v(0.0, 0.0, 3.0), 9.0).unwrap()
        else {
            panic!("no circle");
        };
        assert!(square && !tilted);
        assert!(
            (ellipse.centre - v(0.0, 0.0, 2.0)).length() < 1e-12,
            "{ellipse:?}"
        );
        assert!((ellipse.major.length() - 9.0).abs() < 1e-12);
        assert!((ellipse.minor.length() - 9.0).abs() < 1e-12);
        assert!(ellipse.major.dot(ellipse.minor).abs() < 1e-12);
        assert!(ellipse.major.z.abs() < 1e-12 && ellipse.minor.z.abs() < 1e-12);
    }

    #[test]
    fn a_tilted_plane_meets_a_cylinder_in_an_ellipse_of_radius_over_cosine() {
        // A bore of radius 3 along z through the plane tilted 30 degrees about y through
        // (0, 0, 1): semi-axes 3 and 3 / cos 30, area 9 pi / cos 30.
        let k = kernel();
        // sin 30° and cos 30°, closed form.
        let (s, c) = (0.5, 3f64.sqrt() / 2.0);
        let tilted = plane(v(0.0, 0.0, 1.0), v(s, 0.0, c));
        let Some(PlaneCylinder::Ellipse {
            ellipse, square, ..
        }) = plane_meets_cylinder(&k, &tilted, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 3.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square);
        assert!((ellipse.centre - v(0.0, 0.0, 1.0)).length() < 1e-12);
        assert!((ellipse.minor.length() - 3.0).abs() < 1e-12);
        assert!((ellipse.major.length() - 3.0 / c).abs() < 1e-12);
        // Every point of it lies on the cylinder and in the plane.
        for i in 0..16 {
            let t = f64::from(i) * TAU / 16.0;
            let (sin_t, cos_t) = det::sin_cos(t);
            let p = ellipse.centre + (ellipse.major * cos_t) + (ellipse.minor * sin_t);
            assert!((off_z(p) - 3.0).abs() < 1e-12, "{p:?}");
            assert!(
                p.distance_along(tilted.point, tilted.outward).abs() < 1e-12,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_plane_along_the_axis_meets_a_cylinder_in_two_lines_one_or_none() {
        // A rib's halfway plane x = 0 and a tube's halfway cylinder of radius 9 about z: the
        // lines along z through (0, 9) and (0, -9). x = 9 touches it; x = 10 misses it.
        let k = kernel();
        let rib = plane(v(0.0, 4.0, 0.0), v(1.0, 0.0, 0.0));
        let Some(PlaneCylinder::Lines(lines)) =
            plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 5.0), v(0.0, 0.0, -1.0), 9.0).unwrap()
        else {
            panic!("no lines");
        };
        assert_eq!(lines.len(), 2);
        let mut ys: Vec<f64> = lines.iter().map(|l| l.point.y).collect();
        ys.sort_by(f64::total_cmp);
        assert!(
            (ys[0] + 9.0).abs() < 1e-12 && (ys[1] - 9.0).abs() < 1e-12,
            "{lines:?}"
        );
        assert!(lines
            .iter()
            .all(|l| l.point.x.abs() < 1e-12 && l.direction.z.abs() > 1.0 - 1e-12));
        let touching = plane(v(9.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let one = plane_meets_cylinder(&k, &touching, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0);
        assert!(matches!(one.unwrap(), Some(PlaneCylinder::Lines(l)) if l.len() == 1));
        let apart = plane(v(10.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let none = plane_meets_cylinder(&k, &apart, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0);
        assert_eq!(none.unwrap(), None);
        // Nonsense is refused.
        let zero = plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 0.0);
        assert!(zero.is_err());
        let nan = plane_meets_cylinder(&k, &rib, v(f64::NAN, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0);
        assert!(nan.is_err());
    }

    /// The rational quadratic arc's point at `t`.
    fn conic_at(q: &Conic2, t: f64) -> [f64; 2] {
        let (b0, b1, b2) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * q.w, t * t);
        let d = b0 + b1 + b2;
        [
            (b0 * q.a[0] + b1 * q.apex[0] + b2 * q.b[0]) / d,
            (b0 * q.a[1] + b1 * q.apex[1] + b2 * q.b[1]) / d,
        ]
    }

    #[test]
    fn an_ellipse_reads_in_a_frame_as_four_exact_quarters_counter_clockwise() {
        // The tilted bore's ellipse above (semi-axes 3 / cos 30 along x', 3 along y) read in the
        // frame of the plane z = 1 (axes x and -y, so that the minor axis turns clockwise there):
        // dropped onto it, the ellipse x² / (3 / cos 30 · cos 30)² + y² / 9 = 1, a circle of 3.
        let k = kernel();
        // sin 30° and cos 30°, closed form.
        let (s, c) = (0.5, 3f64.sqrt() / 2.0);
        let tilted = plane(v(0.0, 0.0, 1.0), v(s, 0.0, c));
        let Some(PlaneCylinder::Ellipse { ellipse, .. }) =
            plane_meets_cylinder(&k, &tilted, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 3.0).unwrap()
        else {
            panic!("no ellipse");
        };
        let frame = Frame {
            origin: v(1.0, 2.0, 1.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, -1.0, 0.0),
        };
        let quarters = ellipse_in_frame(&frame, &ellipse).unwrap();
        // Closed, each quarter ending where the next starts.
        for k in 0..4 {
            assert_eq!(quarters[k].b, quarters[(k + 1) % 4].a);
        }
        // Every point lies 3 from the centre, (-1, 2) in the frame.
        for q in &quarters {
            for i in 0..=8 {
                let [x, y] = conic_at(q, f64::from(i) / 8.0);
                let r = ((x + 1.0) * (x + 1.0) + (y - 2.0) * (y - 2.0)).sqrt();
                assert!((r - 3.0).abs() < 1e-12, "{q:?} {x} {y}");
            }
        }
        // Counter-clockwise: the shoelace sum of the quarters' ends and apexes is positive.
        let turn: f64 = quarters
            .iter()
            .map(|q| q.a[0] * q.b[1] - q.b[0] * q.a[1])
            .sum();
        assert!(turn > 0.0);
        // In the tilted plane's own frame, it is the ellipse itself: a point a quarter of the
        // way along the first quarter lies on x² / a² + y² / b² = 1.
        let own = Frame {
            origin: v(0.0, 0.0, 1.0),
            x: v(c, 0.0, -s),
            y: v(0.0, 1.0, 0.0),
        };
        let quarters = ellipse_in_frame(&own, &ellipse).unwrap();
        let (a, b) = (3.0 / c, 3.0);
        for q in &quarters {
            let [x, y] = conic_at(q, 0.25);
            assert!(
                (x * x / (a * a) + y * y / (b * b) - 1.0).abs() < 1e-12,
                "{x} {y}"
            );
        }
        // Edge-on to the frame's plane: refused.
        let side = Frame {
            origin: v(0.0, 0.0, 0.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 0.0, 1.0),
        };
        let flat = Ellipse3 {
            centre: v(0.0, 0.0, 0.0),
            major: v(0.0, 2.0, 0.0),
            minor: v(0.0, 0.0, 0.0),
        };
        assert!(ellipse_in_frame(&side, &flat).is_err());
    }

    #[test]
    fn a_point_is_read_along_the_axis_to_a_plane_and_moved_onto_a_cylinder() {
        let k = kernel();
        // The tube's end at z = 4 and the plate's halfway plane z = 2: 2 back along +z.
        let half = plane(v(30.0, -30.0, 2.0), v(0.0, 0.0, 1.0));
        let d = along_axis_to_plane(&k, &half, v(10.0, 0.0, 4.0), v(0.0, 0.0, 5.0)).unwrap();
        assert!(d.is_some_and(|d| (d + 2.0).abs() < 1e-12), "{d:?}");
        // An axis along the plane never reaches it.
        let none = along_axis_to_plane(&k, &half, v(10.0, 0.0, 4.0), v(1.0, 0.0, 0.0)).unwrap();
        assert_eq!(none, None);
        // (6, 8, 4) is 10 from the z axis: on radius 9 it is (5.4, 7.2, 4).
        let p = onto_cylinder(v(0.0, 0.0, -7.0), v(0.0, 0.0, 2.0), 9.0, v(6.0, 8.0, 4.0)).unwrap();
        assert!((p - v(5.4, 7.2, 4.0)).length() < 1e-12, "{p:?}");
        assert!(onto_cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0, v(0.0, 0.0, 4.0)).is_err());
        assert!(onto_cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), -1.0, v(1.0, 0.0, 4.0)).is_err());
    }

    #[test]
    fn a_plane_tilted_within_the_angular_tolerance_still_meets_a_cylinder_in_its_exact_ellipse() {
        // Under a 5 degree angular tolerance. The plane through the origin with normal
        // (20, 0, 1) / √401 is tilted about 2.9 degrees off the z axis: not along it, so no lines
        // (a line along the plane at that tilt leaves the cylinder). The radius-1 cylinder about
        // z meets it in the ellipse of semi-axes 1 and 1 / cos = √401.
        let mut k = kernel();
        k.tolerances.ang_tol_deg = 5.0;
        let rib = plane(v(0.0, 0.0, 0.0), v(20.0, 0.0, 1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse, square, ..
        }) = plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square);
        assert!((ellipse.minor.length() - 1.0).abs() < 1e-12, "{ellipse:?}");
        assert!(
            (ellipse.major.length() - 401f64.sqrt()).abs() < 401f64.sqrt() * 1e-12,
            "{ellipse:?}"
        );
        let n = rib.outward.unitize().unwrap();
        for p in [
            ellipse.centre + ellipse.major,
            ellipse.centre - ellipse.major,
            ellipse.centre + ellipse.minor,
            ellipse.centre - ellipse.minor,
        ] {
            assert!((off_z(p) - 1.0).abs() < 1e-12, "{p:?}");
            assert!(p.distance_along(rib.point, n).abs() < 1e-12, "{p:?}");
        }
        // A cut 1 in 20 off square to a radius-10 cylinder, within the angular tolerance too, is
        // the ellipse of semi-axes 10 and 10 √401 / 20, no circle of 10.
        let skew = plane(v(0.0, 0.0, 2.0), v(0.0, 1.0, 20.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse, square, ..
        }) = plane_meets_cylinder(&k, &skew, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square);
        assert!((ellipse.minor.length() - 10.0).abs() < 1e-12, "{ellipse:?}");
        assert!(
            (ellipse.major.length() - 401f64.sqrt() / 2.0).abs() < 1e-12,
            "{ellipse:?}"
        );
        // 1 in 10^6 off square (tan θ = 10^-6): r·tan θ = 9e-6 for radius 9, within the zone
        // tolerance 1e-5: a circle, and tilted.
        let nearly = plane(v(0.0, 0.0, 2.0), v(0.0, 1e-6, 1.0));
        let met = plane_meets_cylinder(&k, &nearly, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0);
        assert!(
            matches!(
                met.unwrap(),
                Some(PlaneCylinder::Ellipse {
                    square: true,
                    tilted: true,
                    ..
                })
            ),
            "nearly square"
        );
    }

    #[test]
    fn a_slight_tilt_is_no_circle_when_the_rim_leaves_the_plane() {
        // A radius-9 halfway cylinder about z and a plane of slope 1 in 10^4 (normal (0, 10^-4,
        // 1)): the semi-axes 9 and 9 √(1 + 10^-8) differ by about 4.5e-8, within the zone
        // tolerance 1e-5, but the end of the round sheet (the circle of 9 square to z) leaves the
        // plane by up to 9 · 10^-4 along z: no circle.
        let k = kernel();
        let slope = plane(v(0.0, 0.0, 2.0), v(0.0, 1e-4, 1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse,
            square,
            tilted,
        }) = plane_meets_cylinder(&k, &slope, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square && tilted, "{ellipse:?}");
        assert!(ellipse.major.length() - 9.0 < 1e-7, "{ellipse:?}");
        // A radius-1 bore tilted 1 in 4096: its semi-axes 1 and √(1 + 2^-24) differ by about
        // 3e-8, but it is tilted (its two mouths through a 4 mm plate lie 4/4096 apart), and
        // r·tan θ = 1/4096 is past the zone tolerance.
        let bore = plane(v(0.0, 0.0, 2.0), v(0.0, 1.0, 4096.0));
        let met = plane_meets_cylinder(&k, &bore, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0);
        assert!(
            matches!(
                met.unwrap(),
                Some(PlaneCylinder::Ellipse {
                    square: false,
                    tilted: true,
                    ..
                })
            ),
            "slight bore"
        );
    }

    #[test]
    fn a_square_cut_of_a_huge_radius_is_square() {
        // r = 1e155 (r² overflows): the plane z = 2 square to the z axis meets it in the circle of
        // r, square and not tilted; its semi-axes are r long each.
        let k = kernel();
        let floor = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse,
            square,
            tilted,
        }) = plane_meets_cylinder(&k, &floor, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1e155).unwrap()
        else {
            panic!("no circle");
        };
        assert!(square && !tilted, "{ellipse:?}");
        assert!(finite(ellipse.major) && finite(ellipse.minor));
        assert_eq!(ellipse.centre, v(0.0, 0.0, 2.0));
        // Slanted 1 in 20 at that radius: r·tan θ = 5e153, no circle.
        let skew = plane(v(0.0, 0.0, 2.0), v(0.0, 1.0, 20.0));
        let met = plane_meets_cylinder(&k, &skew, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1e155);
        assert!(matches!(
            met.unwrap(),
            Some(PlaneCylinder::Ellipse {
                square: false,
                tilted: true,
                ..
            })
        ));
    }

    #[test]
    fn an_ellipse_its_quarters_cannot_place_is_refused() {
        // A unit circle about (2^54, 0, 0), read in a frame at the origin: 2^54 ± 1 rounds to
        // 2^54 (the spacing there is 4), so every end of its quarters would have x = 2^54.
        // Refused. In a frame centred on it, it is the unit circle's quarters.
        let far = det::powi(2.0_f64, 54);
        let circle = Ellipse3 {
            centre: v(far, 0.0, 0.0),
            major: v(1.0, 0.0, 0.0),
            minor: v(0.0, 1.0, 0.0),
        };
        let frame = |x: f64| Frame {
            origin: v(x, 0.0, 0.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 1.0, 0.0),
        };
        assert!(ellipse_in_frame(&frame(0.0), &circle).is_err());
        let quarters = ellipse_in_frame(&frame(far), &circle).unwrap();
        assert_eq!(quarters[0].a, [1.0, 0.0]);
        assert_eq!(quarters[0].apex, [1.0, 1.0]);
        assert_eq!(quarters[0].b, [0.0, 1.0]);
        assert_eq!(quarters[2].a, [-1.0, 0.0]);
    }

    #[test]
    fn a_huge_radius_gives_finite_lines_along_the_axis() {
        // r = 1e155 (r² overflows): the plane x = 0 through the z axis cuts it in the lines
        // through (0, ±1e155, 0) along z.
        let k = kernel();
        let rib = plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let Some(PlaneCylinder::Lines(lines)) =
            plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1e155).unwrap()
        else {
            panic!("no lines");
        };
        let mut ys: Vec<f64> = lines.iter().map(|l| l.point.y).collect();
        ys.sort_by(f64::total_cmp);
        assert_eq!(ys, vec![-1e155, 1e155], "{lines:?}");
        assert!(lines.iter().all(|l| finite(l.point) && l.point.x == 0.0));
        // Radius 9 still gives the lines through (0, ±9).
        let Some(PlaneCylinder::Lines(lines)) =
            plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0).unwrap()
        else {
            panic!("no lines");
        };
        let mut ys: Vec<f64> = lines.iter().map(|l| l.point.y).collect();
        ys.sort_by(f64::total_cmp);
        assert_eq!(ys, vec![-9.0, 9.0], "{lines:?}");
    }

    #[test]
    fn an_ellipse_far_from_the_origin_reads_as_the_same_quarters() {
        // A unit circle about a frame origin at (2^53, 0, 0) (where 2^53 + 1 rounds to 2^53)
        // reads as the same four quarters as the unit circle about the origin.
        let far = det::powi(2.0_f64, 53);
        let at = |x: f64| {
            let frame = Frame {
                origin: v(x, 0.0, 0.0),
                x: v(1.0, 0.0, 0.0),
                y: v(0.0, 1.0, 0.0),
            };
            let circle = Ellipse3 {
                centre: v(x, 0.0, 0.0),
                major: v(1.0, 0.0, 0.0),
                minor: v(0.0, 1.0, 0.0),
            };
            ellipse_in_frame(&frame, &circle).unwrap()
        };
        let (near_origin, far_off) = (at(0.0), at(far));
        assert_eq!(near_origin, far_off);
        assert_eq!(far_off[0].a, [1.0, 0.0]);
        assert_eq!(far_off[0].b, [0.0, 1.0]);
        assert_eq!(far_off[0].apex, [1.0, 1.0]);
    }

    #[test]
    fn a_distance_along_the_axis_too_large_to_represent_is_refused() {
        // From z = -1e308 to the plane z = 1e308 along z: 2e308, past the largest float.
        let k = kernel();
        let high = plane(v(0.0, 0.0, 1e308), v(0.0, 0.0, 1.0));
        let low = v(0.0, 0.0, -1e308);
        assert!(along_axis_to_plane(&k, &high, low, v(0.0, 0.0, 1.0)).is_err());
        // An axis along the plane is still None, and a finite crossing Some.
        assert_eq!(
            along_axis_to_plane(&k, &high, low, v(1.0, 0.0, 0.0)).unwrap(),
            None
        );
        assert_eq!(
            along_axis_to_plane(&k, &high, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0)).unwrap(),
            Some(1e308)
        );
    }

    #[test]
    fn an_ellipse_whose_centre_would_miss_the_plane_is_refused() {
        // The plane z = 1 square to the z axis, the axis given through (0, 0, -1e16): the travel
        // 1e16 + 1 rounds to 1e16 and the centre would land at z = 0, 1 off the plane, with every
        // number finite. Refused. The same axis given through the origin, or 1e6 below it, puts
        // the centre at (0, 0, 1) exactly, square.
        let k = kernel();
        let floor = plane(v(0.0, 0.0, 1.0), v(0.0, 0.0, 1.0));
        let far = plane_meets_cylinder(&k, &floor, v(0.0, 0.0, -1e16), v(0.0, 0.0, 1.0), 9.0);
        assert!(
            matches!(far, Err(SolidError::InvalidInput { .. })),
            "{far:?}"
        );
        for z in [0.0, -1e6] {
            let Some(PlaneCylinder::Ellipse {
                ellipse,
                square,
                tilted,
            }) = plane_meets_cylinder(&k, &floor, v(0.0, 0.0, z), v(0.0, 0.0, 1.0), 9.0).unwrap()
            else {
                panic!("no ellipse from z = {z}");
            };
            assert_eq!(ellipse.centre, v(0.0, 0.0, 1.0));
            assert!(square && !tilted);
        }
    }

    #[test]
    fn a_tilted_circle_is_bounded_whole_not_at_points_on_it() {
        // The unit circle about the origin in the frame x = (2, 1, 2) / 3, y = (-2, 2, 1) / 3
        // (unit, at right angles; normal m = x × y = (-1, -2, 2) / 3), against the plane z = 0:
        // a point at angle t lies (2 cos t + sin t) / 3 from it, at most √(4 + 1) / 3 = √5 / 3
        // (= √(1 − (n · m)²) with n · m = 2 / 3), at t = atan(1 / 2), 26.6 degrees: between the
        // points at 0 and 45 degrees, which lie 2 / 3 and √2 / 2 from it. Eight points a quarter
        // of a right angle apart (nine along the edge, its ends one point) all lie within 0.72 of
        // the plane; the circle does not.
        let floor = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let (x, y) = (
            v(2.0, 1.0, 2.0) * (1.0 / 3.0),
            v(-2.0, 2.0, 1.0) * (1.0 / 3.0),
        );
        let off = circle_off_plane(&floor, v(0.0, 0.0, 0.0), x, y, 1.0).unwrap();
        let expected = 5f64.sqrt() / 3.0;
        assert!((off - expected).abs() < 1e-15, "{off} against {expected}");
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let at = [
            (1.0, 0.0),
            (h, h),
            (0.0, 1.0),
            (-h, h),
            (-1.0, 0.0),
            (-h, -h),
            (0.0, -1.0),
            (h, -h),
        ];
        let sampled = at
            .iter()
            .map(|(c, s)| (x * *c + y * *s).z.abs())
            .fold(0.0, f64::max);
        assert!((sampled - h).abs() < 1e-15, "{sampled}");
        let tol = 0.72;
        assert!(sampled <= tol && off > tol, "{sampled} {off}");
        assert!(!circle_on_plane(&floor, v(0.0, 0.0, 0.0), x, y, 1.0, tol).unwrap());
        assert!(circle_on_plane(&floor, v(0.0, 0.0, 0.0), x, y, 1.0, 0.75).unwrap());
        // The centre 0.01 off the plane adds 0.01; radius 9 scales the tilt's part.
        let off = circle_off_plane(&floor, v(5.0, -3.0, 0.01), x, y, 9.0).unwrap();
        let expected = 0.01 + 3.0 * 5f64.sqrt();
        assert!((off - expected).abs() < 1e-13, "{off} against {expected}");
    }

    #[test]
    fn a_circle_in_the_plane_is_zero_off_it_and_bad_input_is_refused() {
        // Radius 9 about (3, 4, 2) square to z, against z = 2 (either way out): 0 exactly.
        for out in [1.0, -1.0] {
            let half = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, out));
            let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
            assert_eq!(
                circle_off_plane(&half, v(3.0, 4.0, 2.0), x, y, 9.0).unwrap(),
                0.0
            );
            assert!(circle_on_plane(&half, v(3.0, 4.0, 2.0), x, y, 9.0, 0.0).unwrap());
        }
        let half = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0));
        let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        for r in [f64::NAN, f64::INFINITY, -1.0] {
            assert!(
                circle_off_plane(&half, v(0.0, 0.0, 2.0), x, y, r).is_err(),
                "{r}"
            );
        }
        assert!(circle_off_plane(&half, v(0.0, 0.0, 2.0), x, x, 1.0).is_err());
        assert!(circle_off_plane(
            &plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 0.0)),
            v(0.0, 0.0, 2.0),
            x,
            y,
            1.0
        )
        .is_err());
        assert!(circle_on_plane(&half, v(0.0, 0.0, 2.0), x, y, 1.0, f64::NAN).is_err());
        assert!(circle_on_plane(&half, v(0.0, 0.0, 2.0), x, y, 1.0, -1.0).is_err());
    }

    #[test]
    fn a_point_is_moved_onto_a_cylinder_whatever_point_of_the_axis_is_given() {
        // The z axis through (0, 0, 0) and through (0, 0, -1e16) (where 1e16 + 1 rounds to
        // 1e16): (6, 8, 1) is 10 from it, and on radius 9 is (5.4, 7.2, 1) either way.
        for z in [0.0, -1e16] {
            let p = onto_cylinder(v(0.0, 0.0, z), v(0.0, 0.0, 1.0), 9.0, v(6.0, 8.0, 1.0)).unwrap();
            assert!((p - v(5.4, 7.2, 1.0)).length() < 1e-12, "{z}: {p:?}");
            assert_eq!(p.z, 1.0, "{z}: {p:?}");
        }
    }

    /// A tube of radii 8 and 10 on a plate, joined on its halfway radius 9 about (3, -4).
    fn tube_circle() -> JointCircle {
        JointCircle {
            centre: Point2::new(3.0, -4.0),
            radius: 9.0,
            inner: 8.0,
            outer: 10.0,
        }
    }

    #[test]
    fn a_tubes_joint_bands_are_exact_circles_of_the_walls_radii() {
        use std::f64::consts::PI;
        let b = circle_joint_bands(&tube_circle()).unwrap();
        let area = |r: &Region2| regions_area(std::slice::from_ref(r)).unwrap();
        let close = |x: f64, y: f64| (x - y).abs() <= y * 1e-12;
        // Discs of 10, 9 and 8: 100 pi, 81 pi, 64 pi. The rim 8..9: 17 pi. Outside the wall,
        // 10..12: 44 pi. Inside the bore, 6..8: 28 pi.
        assert!(close(area(&b.outer_disc), 100.0 * PI), "{b:?}");
        assert!(close(area(&b.joint_disc), 81.0 * PI), "{b:?}");
        assert!(close(area(&b.inner_disc), 64.0 * PI), "{b:?}");
        assert!(close(area(&b.rim), 17.0 * PI), "{b:?}");
        // The wall's foot, 8..10: 36 pi.
        assert!(close(area(&b.foot), 36.0 * PI), "{b:?}");
        assert!(close(area(&b.outside), 44.0 * PI), "{b:?}");
        assert!(close(area(&b.inside), 28.0 * PI), "{b:?}");
        // Each a single full arc about the centre; holes clockwise.
        let Seg2::Arc { center, sweep, .. } = b.outside.holes[0].segs[0] else {
            panic!("{b:?}")
        };
        assert_eq!((center.x, center.y, sweep), (3.0, -4.0, -TAU));
        // A bore narrower than the wall is thick: its whole disc is the band inside it.
        let narrow = JointCircle {
            centre: Point2::new(0.0, 0.0),
            radius: 2.0,
            inner: 1.0,
            outer: 3.0,
        };
        let b = circle_joint_bands(&narrow).unwrap();
        assert!(
            b.inside.holes.is_empty() && close(area(&b.inside), PI),
            "{b:?}"
        );
    }

    #[test]
    fn nonsense_joint_circles_are_refused() {
        let c = tube_circle();
        for bad in [
            JointCircle {
                radius: f64::NAN,
                ..c
            },
            JointCircle {
                centre: Point2::new(f64::INFINITY, 0.0),
                ..c
            },
            JointCircle { inner: 0.0, ..c },
            JointCircle { radius: 11.0, ..c },
            JointCircle {
                inner: 10.0,
                radius: 10.0,
                ..c
            },
            JointCircle {
                outer: 1e308,
                radius: 1e308,
                ..c
            },
        ] {
            assert!(circle_joint_bands(&bad).is_err(), "{bad:?}");
        }
        let b = circle_joint_bands(&c).unwrap();
        assert!(band_coverage(&[], &b.outside, f64::NAN).is_err());
        assert!(area_left(&[], -1.0).is_err());
    }

    #[test]
    fn a_band_is_covered_whole_in_part_or_not_at_all() {
        let c = tube_circle();
        let b = circle_joint_bands(&c).unwrap();
        // All of the ring outside the wall; half its width (10..11); nothing; a sliver of area
        // 1e-14 against a tolerance of 1e-6 (1e-12 of area) is nothing.
        assert_eq!(
            band_coverage(std::slice::from_ref(&b.outside), &b.outside, 1e-6).unwrap(),
            Coverage::Whole
        );
        let half = circle_joint_bands(&JointCircle {
            inner: 9.0,
            radius: 9.5,
            ..c
        })
        .unwrap();
        // The ring 10..11 (the band outside a wall of radii 9 and 10).
        assert_eq!(
            band_coverage(std::slice::from_ref(&half.outside), &b.outside, 1e-6).unwrap(),
            Coverage::Part
        );
        assert_eq!(
            band_coverage(&[], &b.outside, 1e-6).unwrap(),
            Coverage::Clear
        );
        let sliver = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line {
                        a: Point2::new(0.0, 0.0),
                        b: Point2::new(1e-7, 0.0),
                    },
                    Seg2::Line {
                        a: Point2::new(1e-7, 0.0),
                        b: Point2::new(1e-7, 1e-7),
                    },
                    Seg2::Line {
                        a: Point2::new(1e-7, 1e-7),
                        b: Point2::new(0.0, 0.0),
                    },
                ],
            },
            holes: Vec::new(),
        };
        assert_eq!(
            band_coverage(std::slice::from_ref(&sliver), &b.outside, 1e-6).unwrap(),
            Coverage::Clear
        );
        // What is left filled over: the disc of 10 counts, the sliver does not.
        let left = area_left(std::slice::from_ref(&b.outer_disc), 1e-6).unwrap();
        assert!(
            (left - 100.0 * std::f64::consts::PI).abs() < 1e-10,
            "{left}"
        );
        assert_eq!(area_left(std::slice::from_ref(&sliver), 1e-6).unwrap(), 0.0);
    }

    #[test]
    fn a_band_is_whole_only_within_tol_times_its_perimeter() {
        // The ring 10..12 outside the tube's wall, perimeter 2 pi (10 + 12) = 44 pi, at tol 1e-6:
        // the allowance is 44 pi 1e-6 (about 1.382e-4). Covered to 12 - d, the sheet misses
        // pi (144 - (12 - d)²) = pi d (24 - d). d = 1.7e-6 misses about 1.282e-4, under it:
        // whole. d = 2e-6 misses about 1.508e-4, 9 % over it: part. The old rule (a millionth of
        // the band's 44 pi) allowed the same 1.382e-4 whatever tol was; at tol 1e-7 the
        // allowance is a tenth of it and d = 2e-7 is part too.
        let c = tube_circle();
        let b = circle_joint_bands(&c).unwrap();
        let short = |d: f64| Region2 {
            outer: circle_loop(c.centre, 12.0 - d),
            holes: vec![circle_loop(c.centre, 10.0).reversed()],
        };
        assert_eq!(
            band_coverage(std::slice::from_ref(&b.outside), &b.outside, 1e-6).unwrap(),
            Coverage::Whole
        );
        assert_eq!(
            band_coverage(&[short(1.7e-6)], &b.outside, 1e-6).unwrap(),
            Coverage::Whole
        );
        assert_eq!(
            band_coverage(&[short(2e-6)], &b.outside, 1e-6).unwrap(),
            Coverage::Part
        );
        assert_eq!(
            band_coverage(&[short(1.7e-7)], &b.outside, 1e-7).unwrap(),
            Coverage::Whole
        );
        assert_eq!(
            band_coverage(&[short(2e-7)], &b.outside, 1e-7).unwrap(),
            Coverage::Part
        );
    }
}
