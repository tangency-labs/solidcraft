//! Whether a ball only just touches a wall, or only just crosses it: the contacts whose circles a
//! boolean of the two can miss, and so put them together wrongly (#31836).

use cad_values::brep::{Frame, Surface};

use crate::det;
use crate::vector::{cross, dot};

/// Whether the sphere about `centre` of `radius` and the unbounded `wall` touch, or would with the
/// sphere's radius changed by at most `reach`; `None` for a wall without a closed form (a spline,
/// a blend, a sweep) or with a frame of no direction, where this does not tell.
///
/// A sphere touches a surface at the foot of a normal through the sphere's centre as long as its
/// radius. On a surface of revolution those feet lie in the half plane through the axis and the
/// centre, continued past the axis, and so do a cone's apex and a sphere's own two feet: the
/// lengths are those of a point from lines and circles.
#[must_use]
pub fn ball_nearly_touches(
    centre: [f64; 3],
    radius: f64,
    wall: &Surface,
    reach: f64,
) -> Option<bool> {
    let near = |length: f64| (length.abs() - radius).abs() <= reach;
    Some(match wall {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => near(dot(sub(centre, *origin), unit(cross(*u_axis, *v_axis))?)),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let normal = unit(cross(sub(*u_point, *origin), sub(*v_point, *origin)))?;
            near(dot(sub(centre, *origin), normal))
        }
        Surface::Cylinder {
            frame,
            radius: wall,
        } => {
            let (off, _) = section(centre, frame)?;
            near(off - wall) || near(off + wall)
        }
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => {
            let (off, up) = section(centre, frame)?;
            let (sin, cos) = det::sin_cos(*half_angle);
            // the two sides of the cone in the half planes, `off = ±(r + up tan a)`, and the apex
            let side = |off: f64| (off - radius_at_origin) * cos - up * sin;
            let apex = || det::hypot(off, up + radius_at_origin * cos / sin);
            near(side(off)) || near(side(-off)) || (sin != 0.0 && near(apex()))
        }
        Surface::Sphere {
            frame,
            radius: wall,
        } => {
            let between = length(sub(centre, frame.origin));
            near(between - wall) || near(between + wall)
        }
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            tube_start: _,
        } => {
            let (off, up) = section(centre, frame)?;
            [off - major_radius, off + major_radius]
                .into_iter()
                .any(|out| {
                    let between = det::hypot(out, up);
                    near(between - minor_radius) || near(between + minor_radius)
                })
        }
        Surface::BallPatch {
            center,
            radius: wall,
        } => {
            let between = length(sub(centre, *center));
            near(between - wall) || near(between + wall)
        }
        _ => return None,
    })
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax - bx, ay - by, az - bz]
}

fn length(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}

/// `v` of length 1; `None` for one of no length, or not finite.
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = length(v);
    (length > 0.0 && length.is_finite()).then(|| v.map(|c| c / length))
}

/// The distance of `p` from the frame's axis and its height along it; `None` for a frame of no
/// direction.
fn section(p: [f64; 3], frame: &Frame) -> Option<(f64, f64)> {
    let axis = unit(cross(frame.x_axis, frame.y_axis))?;
    let v = sub(p, frame.origin);
    Some((length(cross(v, axis)), dot(v, axis)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REACH: f64 = 1e-3;

    /// A frame at `origin` whose axis is x.
    fn along_x(origin: [f64; 3]) -> Frame {
        Frame {
            origin,
            x_axis: [0.0, 1.0, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        }
    }

    /// The radii of the balls about `centre` that touch `wall`, each asked just inside and just
    /// outside the reach.
    fn touches(centre: [f64; 3], wall: &Surface, radii: &[f64]) {
        for r in radii {
            for (off, want) in [
                (0.0, true),
                (9e-4, true),
                (-9e-4, true),
                (2e-3, false),
                (-2e-3, false),
            ] {
                let got = ball_nearly_touches(centre, r + off, wall, REACH);
                assert_eq!(got, Some(want), "{wall:?} radius {r} {off:+}");
            }
        }
    }

    #[test]
    fn a_ball_touches_a_wall_at_each_foot_of_a_normal_through_its_centre() {
        let origin = [1.0, 2.0, 3.0];
        // 3 off the axis and 7 up it
        let centre = [8.0, 5.0, 3.0];
        let frame = || along_x(origin);
        let plane = Surface::Plane {
            origin,
            u_axis: [0.0, 2.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        };
        touches(centre, &plane, &[7.0]);
        let through = Surface::PlaneThrough {
            origin,
            u_point: [1.0, 4.0, 3.0],
            v_point: [1.0, 2.0, 8.0],
        };
        touches(centre, &through, &[7.0]);
        let cylinder = Surface::Cylinder {
            frame: frame(),
            radius: 5.0,
        };
        touches(centre, &cylinder, &[2.0, 8.0]);
        let sphere = Surface::Sphere {
            frame: frame(),
            radius: 2.0,
        };
        touches(centre, &sphere, &[58f64.sqrt() - 2.0, 58f64.sqrt() + 2.0]);
        // the tube's centres are (10, 0) and (-10, 0): 7 and 13 out, 7 up
        let torus = Surface::Torus {
            frame: frame(),
            major_radius: 10.0,
            minor_radius: 4.0,
            tube_start: 0.0,
        };
        let (near, far) = (98f64.sqrt(), 218f64.sqrt());
        touches(
            centre,
            &torus,
            &[near - 4.0, near + 4.0, far - 4.0, far + 4.0],
        );
        // 45 degrees, its apex 2 below the origin: the centre is 9 above the apex and 3 off
        let cone = Surface::Cone {
            frame: frame(),
            radius_at_origin: 2.0,
            half_angle: std::f64::consts::FRAC_PI_4,
        };
        let half = std::f64::consts::FRAC_1_SQRT_2;
        touches(centre, &cone, &[6.0 * half, 12.0 * half, 90f64.sqrt()]);
    }

    #[test]
    fn a_ball_that_plainly_crosses_or_clears_a_wall_does_not_nearly_touch_it() {
        // a dimple in a shaft: a ball of 3 about a point of the shaft's wall
        let shaft = Surface::Cylinder {
            frame: along_x([0.0; 3]),
            radius: 10.0,
        };
        assert_eq!(
            ball_nearly_touches([4.0, 10.0, 0.0], 3.0, &shaft, REACH),
            Some(false)
        );
        assert_eq!(
            ball_nearly_touches([4.0, 50.0, 0.0], 3.0, &shaft, REACH),
            Some(false)
        );
    }

    #[test]
    fn a_wall_without_a_closed_form_is_not_told() {
        let spline = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![[0.0; 3]; 2]; 2],
        };
        assert_eq!(ball_nearly_touches([0.0; 3], 1.0, &spline, REACH), None);
        let flat = Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [2.0, 0.0, 0.0],
        };
        assert_eq!(ball_nearly_touches([0.0; 3], 1.0, &flat, REACH), None);
    }
}
