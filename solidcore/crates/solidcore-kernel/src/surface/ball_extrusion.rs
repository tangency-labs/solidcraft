//! Not upstream (tangency-labs/solidcraft#35904): the exact intersection of a sphere with a
//! circle extruded obliquely to its plane, of the same radius, the sphere centred on the axis.
//! The geometry is phobicdotno's analysis on that issue.
//!
//! Let the circle of radius `r` (centre `o`, plane normal `m`) be extruded along the unit
//! direction `d`: `S = o + p + t d`, with `p` in the plane square to `m` and `|p| = r`. With
//! the sphere's centre `c = o + t0 d` and its radius `r`,
//! `|S - c|^2 - r^2 = |p + (t - t0) d|^2 - r^2 = (t - t0) (t - t0 + 2 p . d)`.
//! So the two surfaces meet on two planes' worth of the extrusion, and nowhere else:
//!
//! - `t = t0`: the points `c + p`, the profile circle moved to the centre. Each is at
//!   distance `r` from `c`.
//! - `t = t0 - 2 p . d`: the points `c + p - 2 (p . d) d`, the mirror image of the first
//!   circle in the plane through `c` square to `d`. That mirroring keeps lines along `d` and
//!   distances to the axis, so it maps the extrusion's surface and the sphere onto themselves.
//!
//! Both are great circles of the sphere. They meet where `p . d = 0`, at `c +- r e1` with
//! `e1 = d x m / |d x m|`. With `e2 = m x e1` (so `e2 . d = |d x m|`) the first circle is
//! `c + r (cos a e1 + sin a e2)` and the second has `e2` mirrored, `e2 - 2 (e2 . d) d`. The
//! surfaces are tangent at the two meeting points and nearly tangent along both circles when
//! `d` is nearly along `m`, which a marching intersector does not get through; here nothing is
//! marched. With `d` along `m` the circles are one and the pair is left to the other methods.

use crate::curve::curve::Curve;
use crate::curve::ellipse::Ellipse;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::{BallBeside, Kernel};
use crate::math::{det, max2, min2, PI};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::surface::sphere::Sphere;
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::surface::Surface;

/// How closely, relative to the size of the data, the control points and the sphere must
/// match the configuration: rounding, not a modelling tolerance.
const EXACT_REL: f64 = 1e-10;

/// What rounding can move a point at coordinates of up to `reach` by, over the few steps taken
/// here: all a long extrusion may loosen a comparison by.
fn rounding(reach: f64) -> f64 {
    64.0 * f64::EPSILON * reach
}

/// The distance of `p` from the coordinate origin.
fn reach_of(p: Point3) -> f64 {
    p.distance(Point3::new(0.0, 0.0, 0.0))
}

/// A full circle: centre, radius and unit normal.
struct Circle {
    center: Point3,
    radius: f64,
    normal: Vec3,
}

/// A control point's position and weight; `None` for a 2D or non-rational point.
fn split(p: CPoint) -> Option<(Point3, f64)> {
    if p.w == NOW || p.z == NOZ || p.w <= 0.0 {
        return None;
    }
    let s = 1.0 / p.w;
    Some((Point3::new(p.x * s, p.y * s, p.z * s), p.w))
}

/// Whether `knots` are those of a clamped quadratic of `points` control points whose interior
/// knots are all doubled: a chain of rational Bezier conics.
#[allow(clippy::float_cmp)] // repeated knots as stored
fn conic_chain(knots: &[f64], points: usize) -> bool {
    let Some(interior) = knots.get(3..points) else {
        return false;
    };
    let end_triple = |w: Option<&[f64]>| matches!(w, Some([a, b, c]) if a == b && b == c);
    knots.len() == points.saturating_add(3)
        && end_triple(knots.get(..3))
        && end_triple(knots.get(points..))
        && interior.len() >= 2
        && interior.len() % 2 == 0
        && interior
            .iter()
            .step_by(2)
            .zip(interior.iter().skip(1).step_by(2))
            .all(|(a, b)| a == b)
}

/// The full circle, run once, that the rational quadratic `row` is; `None` when it is not one.
fn circle_of(row: &[(Point3, f64)]) -> Option<Circle> {
    // three quadratic pieces or more, each below a half turn
    let (&(p0, _), &(p1, _), &(p2, _)) = (row.first()?, row.get(2)?, row.get(4)?);
    let (a, b) = (p1 - p0, p2 - p0);
    let n = a.cross(b);
    let n2 = n.dot(n);
    if n2 <= 0.0 {
        return None;
    }
    let center = p0 + (b.cross(n) * a.dot(a) + n.cross(a) * b.dot(b)) * (0.5 / n2);
    let radius = (p0 - center).length();
    let normal = n * (1.0 / sqrt(n2));
    let zone = EXACT_REL * (1.0 + radius);
    let on_circle = |p: Point3| {
        let v = p - center;
        (v.length() - radius).abs() <= zone && v.dot(normal).abs() <= zone
    };
    let mut turn = 0.0;
    let mut pieces = 0_usize;
    for piece in row.windows(3).step_by(2) {
        let &[(q0, w0), (q1, w1), (q2, w2)] = piece else {
            return None;
        };
        let (v0, v2) = (q0 - center, q2 - center);
        let sine = v0.cross(v2).dot(normal);
        let cosine = v0.dot(v2);
        let half_cos2 = 0.5 * (1.0 + cosine / (radius * radius));
        // a conic is this arc when its ends are on the circle, its middle point is on both
        // end tangents and in the plane, and its weight is the cosine of half the angle
        let arc = on_circle(q0)
            && on_circle(q2)
            && sine > 0.0
            && (q1 - center).dot(normal).abs() <= zone
            && (q1 - q0).dot(v0).abs() <= zone * radius
            && (q1 - q2).dot(v2).abs() <= zone * radius
            && (w1 * w1 - half_cos2 * w0 * w2).abs() <= EXACT_REL * w0 * w2
            && (w0 - w2).abs() <= EXACT_REL * w0;
        if !arc {
            return None;
        }
        turn += det::atan2(sine, cosine);
        pieces = pieces.saturating_add(1);
    }
    let closed = row
        .first()
        .zip(row.last())
        .is_some_and(|(s, e)| s.0.distance(e.0) <= zone);
    let once = (turn - 2.0 * PI).abs() <= 1e-6;
    (pieces >= 3 && closed && once).then_some(Circle {
        center,
        radius,
        normal,
    })
}

/// A full circle extruded along a straight line.
struct Extrusion {
    circle: Circle,
    /// The extrusion's whole vector, from the circle at the start of the linear parameter.
    vector: Vec3,
    /// The part of the vector the domain covers, as fractions.
    part: [f64; 2],
}

/// `spline` over `domain` as a whole turn of an extruded circle; `None` for anything else.
fn extrusion_of(spline: &BSplineSurface, domain: &Extent2d) -> Option<Extrusion> {
    let net = spline.gw_nurb()?;
    // which parameter is the straight one
    let linear_u = match (net.p(), net.n(), net.q(), net.m()) {
        (1, 1, 2, _) => true,
        (2, _, 1, 1) => false,
        _ => return None,
    };
    let (points, knots) = if linear_u {
        (net.m().checked_add(1)?, net.v_knots())
    } else {
        (net.n().checked_add(1)?, net.u_knots())
    };
    if !conic_chain(knots, points) {
        return None;
    }
    let row = |end: usize| -> Option<Vec<(Point3, f64)>> {
        (0..points)
            .map(|i| {
                let p = if linear_u {
                    net.cpt(end, i)
                } else {
                    net.cpt(i, end)
                };
                split(p.ok()?)
            })
            .collect()
    };
    let (first, last) = (row(0)?, row(1)?);
    let circle = circle_of(&first)?;
    let vector = last.first()?.0 - first.first()?.0;
    let zone = EXACT_REL * (1.0 + circle.radius)
        + rounding(reach_of(circle.center) + circle.radius + vector.length());
    let translated = first.iter().zip(&last).all(|(a, b)| {
        (b.0 - a.0 - vector).length() <= zone && (a.1 - b.1).abs() <= EXACT_REL * a.1
    });
    if !translated {
        return None;
    }
    let natural = spline.natural_uv_domain();
    let (along, around, linear, turn) = if linear_u {
        (
            domain.u_interval(),
            domain.v_interval(),
            natural.u_interval(),
            natural.v_interval(),
        )
    } else {
        (
            domain.v_interval(),
            domain.u_interval(),
            natural.v_interval(),
            natural.u_interval(),
        )
    };
    let slack = EXACT_REL * turn.length();
    if around.min() > turn.min() + slack || around.max() < turn.max() - slack {
        return None;
    }
    let part = |x: f64| (x - linear.min()) / linear.length();
    Some(Extrusion {
        circle,
        vector,
        part: [part(along.min()), part(along.max())],
    })
}

/// The arcs, as angles in radians, of the half circle from `base` (0 or pi) on which
/// `|sin|` lies in `[low, high]`, itself within `[0, 1]`.
fn half_arcs(base: f64, low: f64, high: f64) -> Vec<[f64; 2]> {
    let angle = |q: f64| det::atan2(q, sqrt(max2(0.0, 1.0 - q * q)));
    let (a, b) = (angle(low), angle(high));
    if high >= 1.0 {
        vec![[base + a, base + PI - a]]
    } else {
        vec![[base + a, base + b], [base + PI - b, base + PI - a]]
    }
}

/// The two circles in which the ball and the extruded circle meet, each split where they
/// cross and cut to the extrusion's length; `None` for any other pair of surfaces or
/// domains, which the general intersection takes. No UV curves, as for the sphere's other
/// exact circles. With them, where the ball stands out beside the tube: square to the axis the
/// tube's section is an ellipse, `r` along `e1` and `r (m . d)` along `e1 x d`.
///
/// # Errors
///
/// Those of the ball's natural domain and of the arcs' construction.
pub(crate) fn intersect(
    k: &Kernel,
    spline: &BSplineSurface,
    domain: &Extent2d,
    ball: &Sphere,
    ball_surface: (&Surface, &Extent2d),
    tolerance: f64,
) -> Result<Option<(SurfaceIntersection, BallBeside)>> {
    let Some(tube) = extrusion_of(spline, domain) else {
        return Ok(None);
    };
    let Circle {
        center: o,
        radius,
        normal,
    } = tube.circle;
    let length = tube.vector.length();
    let c = ball.base.position.origin();
    // the length and the place add their rounding only: a long tube is no reason to take a
    // ball of another radius for one of this
    let zone = EXACT_REL * (1.0 + radius) + rounding(reach_of(o) + reach_of(c) + radius + length);
    if length <= zone || (ball.radius - radius).abs() > zone {
        return Ok(None);
    }
    let d = tube.vector * (1.0 / length);
    let t0 = (c - o).dot(d);
    if (c - o - d * t0).length() > zone {
        return Ok(None);
    }
    let side = d.cross(normal);
    let sine = side.length();
    // the second circle's largest distance along the axis from the first
    let reach = 2.0 * radius * sine;
    if reach <= tolerance {
        return Ok(None);
    }
    // the whole ball only
    let (surface, ball_domain) = ball_surface;
    let whole = surface.natural_uv_domain_with_nurb(k)?;
    if !(ball_domain.contains_point(whole.min(), EXACT_REL)
        && ball_domain.contains_point(whole.max(), EXACT_REL))
    {
        return Ok(None);
    }
    let e1 = side * (1.0 / sine);
    let e2 = normal.cross(e1);
    let mirrored = e2 - d * (2.0 * e2.dot(d));
    let [lo, hi] = [tube.part[0] * length, tube.part[1] * length];
    // the centre at an end of the tube, within the tolerance, is at that end: the parts of the
    // second circle this drops or adds lie within the tolerance of the first
    let at = if (t0 - lo).abs() <= tolerance {
        lo
    } else if (t0 - hi).abs() <= tolerance {
        hi
    } else {
        t0
    };

    let mut out = SurfaceIntersection::default();
    for (y_axis, drop) in [(e2, 0.0), (mirrored, reach)] {
        for (base, sign) in [(0.0, 1.0), (PI, -1.0)] {
            // on this half the axial position is `at - sign * drop * |sin|`
            let (low, high) = if drop > 0.0 {
                let (a, b) = (sign * (at - hi) / drop, sign * (at - lo) / drop);
                (max2(0.0, min2(a, b)), min2(1.0, max2(a, b)))
            } else if at >= lo && at <= hi {
                (0.0, 1.0)
            } else {
                continue;
            };
            if low > high {
                continue;
            }
            for [from, to] in half_arcs(base, low, high) {
                if radius * (to - from) <= tolerance {
                    continue;
                }
                let interval = Extent1d::from_min_max(from * 180.0 / PI, to * 180.0 / PI);
                let arc = Ellipse::create_canonical_circle(
                    k,
                    &Axis2Placement::new(c, e1, y_axis),
                    radius,
                    Some(&interval),
                    None,
                )?;
                out.curves_3d.push(Curve::from(arc));
                out.surface1_uv_curves.push(None);
                out.surface2_uv_curves.push(None);
                out.curve_types.push(TsectCurveType::Crossing);
                out.deviations.push(0.0);
            }
        }
    }
    let aside = e1.cross(d) * (0.5 * radius * (1.0 + normal.dot(d).abs()));
    let beside = BallBeside {
        center: [c.x, c.y, c.z],
        radius,
        out: [aside.x, aside.y, aside.z],
    };
    Ok((!out.curves_3d.is_empty()).then_some((out, beside)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intersect::api_intersectors::intersect_surfaces;
    use crate::kernel::{ContactReadings, TiltedTubes};
    use crate::nurbs::b_spline_curve::BSplineCurve;

    /// A circle of radius 1 about the origin on the plane turned `deg` about z from square to
    /// x, swept 20 along x, and the ball of radius 1 at `(x, 0, 0)`.
    #[allow(clippy::disallowed_methods)] // the test's own angles
    fn tube_and_ball(k: &Kernel, deg: f64, x: f64) -> (Surface, Surface, [f64; 2]) {
        let (s, c) = det::sin_cos(deg.to_radians());
        let section = Axis2Placement::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(-s, c, 0.0),
        );
        let mut circle = Ellipse::create_canonical_circle(k, &section, 1.0, None, None).unwrap();
        let profile: &mut BSplineCurve = &mut circle.base;
        let tube = BSplineSurface::create_linear_sweep(profile, Vec3::new(20.0, 0.0, 0.0)).unwrap();
        let at = Axis2Placement::new(
            Point3::new(x, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let ball = Sphere::create_canonical(k, &at, 1.0).unwrap();
        (Surface::from(tube), Surface::from(ball), [s, c])
    }

    /// Every point of every curve is at distance 1 from the ball's centre `(x, 0, 0)` and, as
    /// a point `q + t x` with `q` on the section plane `c q_x + s q_y = 0`, at distance 1 from
    /// the section's centre in `q`, with `t` on the tube's `[0, 20]`. Returns the total length:
    /// by the mirroring, the part of the second circle beyond an end is the other half of it.
    fn check(curves: &[Curve], k: &Kernel, [s, c]: [f64; 2], x: f64) -> f64 {
        let mut total = 0.0;
        for curve in curves {
            let ivl = curve.natural_interval();
            let mut last: Option<Point3> = None;
            for i in 0..=256_u32 {
                let t = ivl.min() + ivl.length() * f64::from(i) / 256.0;
                let p = curve.evaluate_point(k, t).unwrap();
                let ball = (p - Point3::new(x, 0.0, 0.0)).length();
                assert!((ball - 1.0).abs() < 1e-9, "off the ball: {p:?}");
                // the tube's axis runs along x, the section plane is c x + s y = 0
                let along = p.x + s * p.y / c;
                let q = p - Vec3::new(along, 0.0, 0.0);
                assert!((q.length() - 1.0).abs() < 1e-9, "off the tube: {p:?}");
                assert!(along > -1e-6 && along < 20.0 + 1e-6, "past an end: {p:?}");
                if let Some(a) = last {
                    total += a.distance(p);
                }
                last = Some(p);
            }
        }
        total
    }

    /// Doubled interior knots only: an odd one left over is no chain of conics.
    #[test]
    fn a_leftover_knot_is_no_chain_of_conics() {
        let (a, b) = (1.0 / 3.0, 2.0 / 3.0);
        let paired = [0.0, 0.0, 0.0, a, a, b, b, 1.0, 1.0, 1.0];
        assert!(conic_chain(&paired, 7));
        let odd = [0.0, 0.0, 0.0, a, a, b, b, 5.0 / 6.0, 1.0, 1.0, 1.0];
        assert!(!conic_chain(&odd, 8));
    }

    /// A tube 1e6 long and a ball 1e-4 larger than it, at its middle: not this configuration,
    /// however long the tube is. The ball of its own radius is.
    #[test]
    fn a_long_tube_does_not_take_a_ball_of_another_radius() {
        let k = Kernel::default();
        let (s, c) = det::sin_cos(5.0_f64.to_radians());
        let section = Axis2Placement::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(-s, c, 0.0),
        );
        let mut circle = Ellipse::create_canonical_circle(&k, &section, 1.0, None, None).unwrap();
        let profile: &mut BSplineCurve = &mut circle.base;
        let tube = BSplineSurface::create_linear_sweep(profile, Vec3::new(1e6, 0.0, 0.0)).unwrap();
        let at = Axis2Placement::new(
            Point3::new(5e5, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        for (radius, met) in [(1.0, true), (1.0001, false)] {
            let ball = Sphere::create_canonical(&k, &at, radius).unwrap();
            let whole = Surface::from(Sphere::create_canonical(&k, &at, radius).unwrap());
            let over = whole.natural_uv_domain_with_nurb(&k).unwrap();
            let domain = tube.natural_uv_domain();
            let found = intersect(&k, &tube, &domain, &ball, (&whole, &over), 1e-6).unwrap();
            assert_eq!(found.is_some(), met, "{radius}");
        }
    }

    #[test]
    fn a_ball_on_a_tilted_tube_meets_it_in_two_great_circles() {
        let mut k = Kernel::default();
        // met and noted, and left to the general intersection until the circles are asked for
        let (tube, ball, _) = tube_and_ball(&k, 1.0, 10.0);
        let _ = intersect_surfaces(&k, &tube, &ball);
        assert!(k.contact_readings().tilted_tubes().met());
        k.set_contact_readings(
            ContactReadings::default().with_tilted_tubes(TiltedTubes::by_circles()),
        );
        for deg in [0.001, 0.1, 1.0, 5.0, 20.0] {
            // inside the tube's length both circles are whole, 4 pi in all
            let (tube, ball, turn) = tube_and_ball(&k, deg, 10.0);
            for (a, b) in [(&tube, &ball), (&ball, &tube)] {
                let (curves, status) = intersect_surfaces(&k, a, b);
                status.unwrap();
                assert_eq!(curves.len(), 4, "{deg}");
                let total = check(&curves, &k, turn, 10.0);
                assert!((total - 4.0 * PI).abs() < 1e-3, "{deg}: {total}");
            }
            // at the far end, the profile circle and the half of its mirror image on the tube
            let (tube, ball, turn) = tube_and_ball(&k, deg, 20.0);
            let (curves, status) = intersect_surfaces(&k, &tube, &ball);
            status.unwrap();
            let total = check(&curves, &k, turn, 20.0);
            assert!((total - 3.0 * PI).abs() < 1e-3, "{deg}: {total}");
        }
    }
}
