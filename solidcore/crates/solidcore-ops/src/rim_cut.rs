//! [`solidcore::surface::rim_cut`] on plain numbers and record curves.

use solidcore::geom::vector3d::Vec3;
use solidcore::surface::rim_cut as k;
use solidcore_record::brep::{Curve, Frame, Surface};

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A cylinder or cone wall a plane cuts ([`k::RoundWall`]), with its record's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundWall {
    frame: Frame,
    wall: k::RoundWall,
}

/// The rim a plane cuts a wall in ([`k::Rim`]) as a record edge: its curve, the interval of it,
/// and whether the rim runs along the curve (or from the interval's end to its start).
#[derive(Clone, Debug, PartialEq)]
pub struct Rim {
    /// A circle on the wall's own frame, or a rational quadratic.
    pub curve: Curve,
    /// The rim's part of it.
    pub interval: [f64; 2],
    /// Whether the rim runs the way the parameter increases.
    pub forward: bool,
}

impl RoundWall {
    /// The wall a record surface is; `None` unless it is a cylinder or a cone.
    #[must_use]
    pub fn of(surface: &Surface) -> Option<Self> {
        let (frame, wall) = match surface {
            Surface::Cylinder { frame, radius } => (
                frame,
                k::RoundWall::cylinder(
                    vec(frame.origin),
                    vec(frame.x_axis),
                    vec(frame.y_axis),
                    *radius,
                ),
            ),
            Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
            } => (
                frame,
                k::RoundWall::cone(
                    vec(frame.origin),
                    vec(frame.x_axis),
                    vec(frame.y_axis),
                    *radius_at_origin,
                    *half_angle,
                ),
            ),
            _ => return None,
        };
        Some(Self {
            frame: frame.clone(),
            wall,
        })
    }

    /// Where the ruling through `p` meets the plane `(n, d)`, `n · x = d`
    /// ([`k::RoundWall::foot`]).
    #[must_use]
    pub fn foot(&self, p: [f64; 3], (n, d): ([f64; 3], f64), tol: f64) -> Option<[f64; 3]> {
        self.wall.foot(vec(p), vec(n), d, tol).map(arr)
    }

    /// How far a run of points turns round the wall ([`k::RoundWall::turn`]).
    #[must_use]
    pub fn turn(&self, points: &[[f64; 3]], tol: f64) -> Option<f64> {
        let points: Vec<Vec3> = points.iter().map(|p| vec(*p)).collect();
        self.wall.turn(&points, tol)
    }

    /// The rim the plane `(n, d)` cuts the wall in, from `start` through `turn` radians
    /// ([`k::RoundWall::rim`]).
    #[must_use]
    pub fn rim(
        &self,
        (n, d): ([f64; 3], f64),
        start: [f64; 3],
        turn: f64,
        tol: f64,
    ) -> Option<Rim> {
        Some(match self.wall.rim(vec(n), d, vec(start), turn, tol)? {
            k::Rim::Circle {
                centre,
                radius,
                interval,
                forward,
            } => Rim {
                curve: Curve::Circle {
                    frame: Frame {
                        origin: arr(centre),
                        x_axis: self.frame.x_axis,
                        y_axis: self.frame.y_axis,
                    },
                    radius,
                },
                interval,
                forward,
            },
            k::Rim::Conic { knots, homogeneous } => Rim {
                interval: [*knots.first()?, *knots.last()?],
                curve: Curve::RationalSpline { knots, homogeneous },
                forward: true,
            },
        })
    }
}

/// Whether the straight edge from `far` to `end` stays an edge with its end moved to `moved`
/// ([`k::slides_along`]).
#[must_use]
pub fn slides_along(far: [f64; 3], end: [f64; 3], moved: [f64; 3], tol: f64) -> bool {
    k::slides_along(vec(far), vec(end), vec(moved), tol)
}

/// The least and most height of `points` over the plane `(n, d)` ([`k::heights`]).
#[must_use]
pub fn heights(points: &[[f64; 3]], (n, d): ([f64; 3], f64)) -> Option<[f64; 2]> {
    let points: Vec<Vec3> = points.iter().map(|p| vec(*p)).collect();
    k::heights(&points, vec(n), d)
}

/// Points over and under the box from `low` to `high` to look at a face from ([`k::lookouts`]).
#[must_use]
pub fn lookouts(low: [f64; 3], high: [f64; 3], n: [f64; 3]) -> [[f64; 3]; 4] {
    k::lookouts(vec(low), vec(high), vec(n)).map(arr)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hole of radius 10 about z, its rim on z = 12 cut down to z = 8 where it starts: the
    /// record's circle is on the wall's frame, and a spline has no wall.
    #[test]
    fn a_record_cylinder_is_cut_on_its_own_frame() {
        let frame = Frame {
            origin: [0.0, 0.0, -1.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let surface = Surface::Cylinder {
            frame,
            radius: 10.0,
        };
        let wall = RoundWall::of(&surface).unwrap();
        let plane = ([0.0, 0.0, 1.0], 8.0);
        let start = wall.foot([10.0, 0.0, 12.0], plane, 1e-6).unwrap();
        assert_eq!(start, [10.0, 0.0, 8.0]);
        let rim = wall
            .rim(plane, start, -std::f64::consts::TAU, 1e-6)
            .unwrap();
        let Curve::Circle { frame, radius } = &rim.curve else {
            panic!("a circle: {rim:?}")
        };
        assert_eq!(frame.origin, [0.0, 0.0, 8.0]);
        assert_eq!((frame.x_axis, *radius), ([1.0, 0.0, 0.0], 10.0));
        assert_eq!(rim.interval, [-std::f64::consts::TAU, 0.0]);
        assert!(!rim.forward);
        let flat = Surface::Plane {
            origin: [0.0, 0.0, 8.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        assert!(RoundWall::of(&flat).is_none());
    }
}
