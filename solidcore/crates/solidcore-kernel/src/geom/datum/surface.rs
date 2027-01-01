//! A surface's foot, normal and facing point for the analytic kinds, in closed form.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`analytic_of`]      | (none)   |
//! | [`normalised`]       | (none)   |
//! | [`axis_of`]          | (none)   |
//! | [`centre_of`]        | (none)   |
//! | [`foot_and_normal`]  | (none)   |
//! | [`facing_point`]     | (none)   |
//! | [`shared_tangent`]   | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion.

use super::{extent, tilt_within, unit_or_no_direction, Analytic, DatumFailure, Line, Tolerances};
use crate::eval::{Frame, Surface};
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::{Result, SolidError};
use std::f64::consts::FRAC_PI_2;

const OP: &str = "geom::datum::surface";

/// The analytic surface a record label is, with its parameters. Refuses (`NotAnalytic`) a
/// label that is not a plane, cylinder, cone, sphere or torus, and (`NoDirection`) a frame
/// whose axes do not give a unit normal.
pub fn analytic_of(s: &Surface) -> Result<Analytic> {
    match s {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => Ok(Analytic::Plane {
            point: vec3(*origin),
            normal: unit(vec3(*u_axis).cross(vec3(*v_axis)))?,
        }),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let o = vec3(*origin);
            Ok(Analytic::Plane {
                point: o,
                normal: unit((vec3(*u_point) - o).cross(vec3(*v_point) - o))?,
            })
        }
        Surface::Cylinder { frame, radius } => Ok(Analytic::Cylinder {
            origin: vec3(frame.origin),
            axis: frame_z(frame)?,
            radius: *radius,
        }),
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => {
            let z = frame_z(frame)?;
            let origin = vec3(frame.origin);
            let t = det::tan(*half_angle);
            if t == 0.0 {
                return Ok(Analytic::Cylinder {
                    origin,
                    axis: z,
                    radius: *radius_at_origin,
                });
            }
            // r(v) = radius_at_origin + v t vanishes at v = -radius_at_origin / t.
            Ok(Analytic::Cone {
                apex: origin - z * (*radius_at_origin / t),
                axis: if *half_angle > 0.0 { z } else { -z },
                half_angle: half_angle.abs(),
            })
        }
        Surface::Sphere { frame, radius } => Ok(Analytic::Sphere {
            centre: vec3(frame.origin),
            radius: *radius,
        }),
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            tube_start: _,
        } => Ok(Analytic::Torus {
            centre: vec3(frame.origin),
            axis: frame_z(frame)?,
            major: *major_radius,
            minor: *minor_radius,
        }),
        Surface::BallPatch { center, radius } => Ok(Analytic::Sphere {
            centre: vec3(*center),
            radius: *radius,
        }),
        _ => Err(SolidError::datum(OP, DatumFailure::NotAnalytic)),
    }
}

/// The same surface with each direction made unit. Refuses `NoDirection` for a zero direction,
/// and `invalid_input` for a radius, major or minor radius not finite and positive (a major
/// radius may be negative, more than minus the minor: a lemon's), a cone's
/// half-angle outside (0, π/2), or a coordinate not finite.
pub fn normalised(a: &Analytic) -> Result<Analytic> {
    match *a {
        Analytic::Plane { point, normal } => {
            ensure_finite(&[point, normal])?;
            Ok(Analytic::Plane {
                point,
                normal: unit(normal)?,
            })
        }
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => {
            ensure_finite(&[origin, axis])?;
            ensure_positive(radius)?;
            Ok(Analytic::Cylinder {
                origin,
                axis: unit(axis)?,
                radius,
            })
        }
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => {
            ensure_finite(&[apex, axis])?;
            if !(half_angle > 0.0 && half_angle < FRAC_PI_2) {
                return Err(SolidError::invalid_input(
                    OP,
                    "a cone's half-angle is outside (0, pi/2)",
                ));
            }
            Ok(Analytic::Cone {
                apex,
                axis: unit(axis)?,
                half_angle,
            })
        }
        Analytic::Sphere { centre, radius } => {
            ensure_finite(&[centre])?;
            ensure_positive(radius)?;
            Ok(Analytic::Sphere { centre, radius })
        }
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            ensure_finite(&[centre, axis])?;
            ensure_positive(minor)?;
            // A negative ring radius is a lemon, the inner part of a torus whose tube is wider
            // than its ring: its tube circles are about the ring point across the axis, so the
            // foot, normal and facing point below need no other change.
            if major < 0.0 && -major < minor {
                ensure_positive(-major)?;
            } else {
                ensure_positive(major)?;
            }
            Ok(Analytic::Torus {
                centre,
                axis: unit(axis)?,
                major,
                minor,
            })
        }
    }
}

/// The axis line of a cylinder, cone (through its apex) or torus. Refuses `NoAxis` for a plane
/// or a sphere.
pub fn axis_of(a: &Analytic) -> Result<Line> {
    match *a {
        Analytic::Cylinder { origin, axis, .. } => Ok(Line {
            origin,
            direction: axis,
        }),
        Analytic::Cone { apex, axis, .. } => Ok(Line {
            origin: apex,
            direction: axis,
        }),
        Analytic::Torus { centre, axis, .. } => Ok(Line {
            origin: centre,
            direction: axis,
        }),
        Analytic::Plane { .. } | Analytic::Sphere { .. } => {
            Err(SolidError::datum(OP, DatumFailure::NoAxis))
        }
    }
}

/// The centre of a sphere or torus. Refuses `NoCentre` for any other surface.
pub fn centre_of(a: &Analytic) -> Result<Point3> {
    match *a {
        Analytic::Sphere { centre, .. } | Analytic::Torus { centre, .. } => Ok(centre),
        Analytic::Plane { .. } | Analytic::Cylinder { .. } | Analytic::Cone { .. } => {
            Err(SolidError::datum(OP, DatumFailure::NoCentre))
        }
    }
}

/// The point of the whole surface nearest `p`, and the unit normal there. Refuses
/// `PointOnAxis` where that point is not unique (on a cylinder's or a torus's axis, on a
/// sphere's centre or on a cone's axis), `BehindApex` where a cone's nearest point is its apex
/// (`p` off the axis, behind the apex), and `invalid_input` for a non-finite `p`.
pub fn foot_and_normal(a: &Analytic, p: Point3, tol: &Tolerances) -> Result<(Point3, Vec3)> {
    ensure_finite(&[p])?;
    match *a {
        Analytic::Plane { point, normal } => Ok((p - normal * (p - point).dot(normal), normal)),
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => {
            let w = p - origin;
            let h = w.dot(axis);
            let r = w - axis * h;
            if r.length() <= tol.linear {
                return Err(SolidError::datum(OP, DatumFailure::PointOnAxis));
            }
            let rho = unit(r)?;
            Ok((origin + axis * h + rho * radius, rho))
        }
        Analytic::Sphere { centre, radius } => {
            if p.distance(centre) <= tol.linear {
                return Err(SolidError::datum(OP, DatumFailure::PointOnAxis));
            }
            let rho = unit(p - centre)?;
            Ok((centre + rho * radius, rho))
        }
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let w = p - apex;
            let r = w - axis * w.dot(axis);
            if r.length() <= tol.linear {
                return Err(SolidError::datum(OP, DatumFailure::PointOnAxis));
            }
            let rho = unit(r)?;
            let (s, c) = (det::sin(half_angle), det::cos(half_angle));
            let generator = axis * c + rho * s;
            let normal = rho * c - axis * s;
            let along = w.dot(generator);
            if along <= tol.linear {
                // The apex is the nearest point, and no one normal is there: `p` is off the
                // axis, behind the cone's apex.
                return Err(SolidError::datum(OP, DatumFailure::BehindApex));
            }
            Ok((apex + generator * along, normal))
        }
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            let w = p - centre;
            let r = w - axis * w.dot(axis);
            if r.length() <= tol.linear {
                return Err(SolidError::datum(OP, DatumFailure::PointOnAxis));
            }
            let tube = centre + unit(r)? * major;
            let q = p - tube;
            if q.length() <= tol.linear {
                // Every point of the ring's tube is as near: the ring is the nearest set.
                return Err(SolidError::datum(OP, DatumFailure::PointOnAxis));
            }
            let normal = unit(q)?;
            Ok((tube + normal * minor, normal))
        }
    }
}

/// The point over the surface where it turns towards `towards` (its normal projected square to
/// the axis, turned `angle` about it, on `at`'s side), at `at`'s height along the axis. A cone's
/// radius there is `h tan(half_angle)`, `h` being `at`'s height above the apex. Refuses
/// `ReferenceAlongAxis` when `towards` is parallel to the axis, `NoAxis` for a sphere turned by
/// a non-zero angle, `BehindApex` for a cone where `at` is no higher than the apex (within
/// `tol.linear`), and `invalid_input` for a non-finite input.
pub fn facing_point(
    a: &Analytic,
    at: Point3,
    towards: Vec3,
    angle: f64,
    tol: &Tolerances,
) -> Result<Point3> {
    ensure_finite(&[at, towards])?;
    if !angle.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "the facing angle is not finite",
        ));
    }
    match *a {
        Analytic::Plane { .. } => Ok(at),
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => {
            let d = around(axis, origin, at, towards, angle, tol)?;
            let w = at - origin;
            Ok(origin + axis * w.dot(axis) + d * radius)
        }
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let d = around(axis, apex, at, towards, angle, tol)?;
            let h = (at - apex).dot(axis);
            if h <= tol.linear {
                return Err(SolidError::datum(OP, DatumFailure::BehindApex));
            }
            Ok(apex + axis * h + d * (h * det::tan(half_angle)))
        }
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            // On the outer equator, where the tube's normal points along the turned direction: on
            // a lemon (`major` negative) its own widest circle, `minor - |major|` from the axis.
            let d = around(axis, centre, at, towards, angle, tol)?;
            Ok(centre + d * (major + minor))
        }
        Analytic::Sphere { centre, radius } => {
            if angle != 0.0 {
                return Err(SolidError::datum(OP, DatumFailure::NoAxis));
            }
            let mut t = unit(towards)?;
            if t.dot(at - centre) < 0.0 {
                t = -t;
            }
            Ok(centre + t * radius)
        }
    }
}

/// The points where a plane that touches cylinders `a` and `b` touches them, at the heights of
/// `at_a` and `at_b` along the axes. Two cylinders side by side have up to four such planes, two
/// with both on one side and two between them. `sides` names the one to take: whether it runs
/// between them, and whether it touches `a` on the left, seen along `a`'s axis from `a` towards
/// `b`. With none, it is the one whose touching lines turn least from `at_a` and `at_b` about
/// their axes. The sides taken come back with the points. Refuses `AxesNotParallel`,
/// `NoSharedTangent` where the cylinders have no such plane or share an axis (within
/// `tol.linear`), and `invalid_input` for a surface that is no cylinder or a non-finite input.
pub fn shared_tangent(
    a: &Analytic,
    at_a: Point3,
    b: &Analytic,
    at_b: Point3,
    sides: Option<[bool; 2]>,
    tol: &Tolerances,
) -> Result<([Point3; 2], [bool; 2])> {
    ensure_finite(&[at_a, at_b])?;
    let (
        Analytic::Cylinder {
            origin: oa,
            axis,
            radius: ra,
        },
        Analytic::Cylinder {
            origin: ob,
            axis: axis_b,
            radius: rb,
        },
    ) = (*a, *b)
    else {
        return Err(SolidError::invalid_input(
            OP,
            "a shared tangent plane needs two cylinders",
        ));
    };
    let reach = extent(&[at_a, at_b, oa, ob], tol);
    if !tilt_within(axis.cross(axis_b).length(), reach, tol) {
        return Err(SolidError::datum(OP, DatumFailure::AxesNotParallel));
    }
    let square = |w: Vec3| w - axis * w.dot(axis);
    let apart = square(ob - oa);
    let distance = apart.length();
    if distance <= tol.linear {
        return Err(SolidError::datum(OP, DatumFailure::NoSharedTangent));
    }
    let along = unit(apart)?;
    let across = axis.cross(along);
    // The way each pick lies from its axis; one on the axis says nothing.
    let way = |at: Point3, origin: Point3| {
        let r = square(at - origin);
        if r.length() > tol.linear {
            unit(r)
        } else {
            Ok(r * 0.0)
        }
    };
    let (way_a, way_b) = (way(at_a, oa)?, way(at_b, ob)?);
    let mut best: Option<(f64, Vec3, [bool; 2])> = None;
    // `side`: 1 where both cylinders lie on one side of the plane, -1 where it runs between them.
    // A normal `n` from `a`'s axis has n . apart = ra - side rb.
    for side in [1.0, -1.0] {
        let reach_along = ra - side * rb;
        if reach_along.abs() > distance + tol.linear {
            continue;
        }
        let cos = (reach_along / distance).clamp(-1.0, 1.0);
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        for turn in [1.0, -1.0] {
            let these = [side < 0.0, turn > 0.0];
            if sides.is_some_and(|wanted| wanted != these) {
                continue;
            }
            let n = along * cos + across * (sin * turn);
            let score = n.dot(way_a) + side * n.dot(way_b);
            if best.is_none_or(|(least, ..)| score > least) {
                best = Some((score, n, these));
            }
        }
    }
    let Some((_, n, taken)) = best else {
        return Err(SolidError::datum(OP, DatumFailure::NoSharedTangent));
    };
    let n = unit(n)?;
    let foot = |at: Point3, origin: Point3| origin + axis * (at - origin).dot(axis);
    // Between the cylinders, `b` lies on the other side of the plane.
    let reach_b = if taken[0] { -rb } else { rb };
    Ok((
        [foot(at_a, oa) + n * ra, foot(at_b, ob) + n * reach_b],
        taken,
    ))
}

/// The direction round `axis` through `anchor` that `towards` picks out, turned `angle` about
/// the axis and on `at`'s side. Refuses
/// `ReferenceAlongAxis` when `towards` is parallel to the axis, within the tolerance over the
/// extent of `at` and `anchor`.
fn around(
    axis: Vec3,
    anchor: Point3,
    at: Point3,
    towards: Vec3,
    angle: f64,
    tol: &Tolerances,
) -> Result<Vec3> {
    let t = unit(towards)?;
    if tilt_within(t.cross(axis).length(), extent(&[at, anchor], tol), tol) {
        return Err(SolidError::datum(OP, DatumFailure::ReferenceAlongAxis));
    }
    let d0 = unit(t - axis * t.dot(axis))?;
    let mut d = d0 * det::cos(angle) + axis.cross(d0) * det::sin(angle);
    let w = at - anchor;
    let r = w - axis * w.dot(axis);
    if d.dot(r) < 0.0 {
        d = -d;
    }
    Ok(d)
}

fn vec3(a: [f64; 3]) -> Vec3 {
    Vec3::from_array(a)
}

/// The unit normal of a frame: its x axis crossed with its y axis.
fn frame_z(frame: &Frame) -> Result<Vec3> {
    unit(vec3(frame.x_axis).cross(vec3(frame.y_axis)))
}

/// `v` made unit; a direction with no length is refused.
fn unit(v: Vec3) -> Result<Vec3> {
    unit_or_no_direction(v, OP)
}

fn ensure_finite(points: &[Vec3]) -> Result<()> {
    if points
        .iter()
        .all(|p| p.to_array().iter().all(|c| c.is_finite()))
    {
        Ok(())
    } else {
        Err(SolidError::invalid_input(OP, "a coordinate is not finite"))
    }
}

fn ensure_positive(radius: f64) -> Result<()> {
    if radius.is_finite() && radius > 0.0 {
        Ok(())
    } else {
        Err(SolidError::invalid_input(
            OP,
            "a radius is not finite and positive",
        ))
    }
}

#[cfg(test)]
mod tests;
