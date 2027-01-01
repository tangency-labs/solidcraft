//! The analytic surfaces a mesh's facets are fitted to (plane, cylinder, cone, sphere, torus): the
//! signed distance of a point from one, and its unit normal there.

use cad_values::Vec3;

use crate::det;
use crate::vector::{cross, dot};

/// An analytic surface by its placement: points and unit directions in the caller's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Analytic {
    /// The plane through `origin`.
    Plane {
        /// A point of the plane.
        origin: [f64; 3],
        /// The unit normal.
        normal: [f64; 3],
    },
    /// The cylinder about the line through `point`.
    Cylinder {
        /// The axis' unit direction.
        axis: [f64; 3],
        /// A point on the axis.
        point: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// The cone with its `apex` on the axis.
    Cone {
        /// The axis' unit direction, into the cone.
        axis: [f64; 3],
        /// The apex.
        apex: [f64; 3],
        /// The angle between the axis and the surface, radians.
        half_angle: f64,
    },
    /// The sphere about `center`.
    Sphere {
        /// The centre.
        center: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// The torus about the line through `center`.
    Torus {
        /// The axis' unit direction.
        axis: [f64; 3],
        /// The centre of the circle the tube runs on.
        center: [f64; 3],
        /// The radius of that circle.
        major: f64,
        /// The tube's radius.
        minor: f64,
    },
}

impl Analytic {
    /// The signed distance of `q` from the surface, positive the way [`Analytic::unit_normal`]
    /// points.
    #[must_use]
    pub fn signed_distance(&self, q: [f64; 3]) -> f64 {
        match *self {
            Analytic::Plane { origin, normal } => dot(sub(q, origin), normal),
            Analytic::Cylinder {
                axis,
                point,
                radius,
            } => norm(radial(q, point, axis)) - radius,
            Analytic::Cone {
                axis,
                apex,
                half_angle,
            } => {
                let d = sub(q, apex);
                let z = dot(d, axis);
                let r = sub(d, scale(axis, z));
                norm(r) * det::cos(half_angle) - z * det::sin(half_angle)
            }
            Analytic::Sphere { center, radius } => norm(sub(q, center)) - radius,
            Analytic::Torus {
                axis,
                center,
                major,
                minor,
            } => norm(sub(q, tube_centre(q, axis, center, major))) - minor,
        }
    }

    /// The one of `points` farthest from the surface, with its signed distance.
    #[must_use]
    pub fn farthest(&self, points: impl IntoIterator<Item = [f64; 3]>) -> Option<([f64; 3], f64)> {
        points
            .into_iter()
            .map(|p| (p, self.signed_distance(p)))
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
    }

    /// The unit normal at (the point of the surface nearest) `q`.
    #[must_use]
    pub fn unit_normal(&self, q: [f64; 3]) -> [f64; 3] {
        match *self {
            Analytic::Plane { normal, .. } => normal,
            Analytic::Cylinder { axis, point, .. } => unit(radial(q, point, axis)),
            Analytic::Cone {
                axis,
                apex,
                half_angle,
            } => {
                let d = sub(q, apex);
                let z = dot(d, axis);
                let r = sub(d, scale(axis, z));
                let rn = norm(r);
                if rn < 1e-12 {
                    return axis;
                }
                let u = scale(r, 1.0 / rn);
                unit(sub(
                    scale(u, det::cos(half_angle)),
                    scale(axis, det::sin(half_angle)),
                ))
            }
            Analytic::Sphere { center, .. } => unit(sub(q, center)),
            Analytic::Torus {
                axis,
                center,
                major,
                ..
            } => {
                let v = sub(q, tube_centre(q, axis, center, major));
                let vn = norm(v);
                if vn > 1e-12 { scale(v, 1.0 / vn) } else { axis }
            }
        }
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    (Vec3::from(a) - Vec3::from(b)).into()
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    (Vec3::from(a) * s).into()
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The unit vector along `v`; z for a vector of next to no length.
fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = norm(v);
    if n > 1e-14 {
        v.map(|c| c / n)
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// From the line through `point` along `axis` out to `q`.
fn radial(q: [f64; 3], point: [f64; 3], axis: [f64; 3]) -> [f64; 3] {
    let d = sub(q, point);
    sub(d, scale(axis, dot(d, axis)))
}

/// The point of a torus's tube-centre circle nearest `q`.
fn tube_centre(q: [f64; 3], axis: [f64; 3], center: [f64; 3], major: f64) -> [f64; 3] {
    let r = radial(q, center, axis);
    let rn = norm(r);
    let u = if rn > 1e-12 {
        scale(r, 1.0 / rn)
    } else {
        perp_of(axis)
    };
    (Vec3::from(center) + Vec3::from(scale(u, major))).into()
}

/// A perpendicular to `a`, from the coordinate axis it is smallest along.
fn perp_of(a: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = a.map(f64::abs);
    let e = if x < y {
        if x < z {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        }
    } else if y < z {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    unit(cross(a, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At (3, 4, 0) from a cylinder of radius 2 about z: 5 - 2, along (0.6, 0.8, 0). At (6, 0, 8)
    /// from a sphere of radius 5: 10 - 5, along (0.6, 0, 0.8). At (6, 0, 0) from a torus of radii 4
    /// and 1: 6 - 4 - 1, along x. At (5, 0, 0) from a cone about z with tan(half) = 3/4: 5 cos =
    /// 4, along (cos, 0, -sin).
    #[test]
    fn distances_and_normals_of_the_analytic_surfaces() {
        let z = [0.0, 0.0, 1.0];
        let o = [0.0; 3];
        let cases = [
            (
                Analytic::Cylinder {
                    axis: z,
                    point: o,
                    radius: 2.0,
                },
                [3.0, 4.0, 0.0],
                3.0,
                [0.6, 0.8, 0.0],
            ),
            (
                Analytic::Sphere {
                    center: o,
                    radius: 5.0,
                },
                [6.0, 0.0, 8.0],
                5.0,
                [0.6, 0.0, 0.8],
            ),
            (
                Analytic::Torus {
                    axis: z,
                    center: o,
                    major: 4.0,
                    minor: 1.0,
                },
                [6.0, 0.0, 0.0],
                1.0,
                [1.0, 0.0, 0.0],
            ),
            (
                Analytic::Cone {
                    axis: z,
                    apex: o,
                    half_angle: det::atan2(3.0, 4.0),
                },
                [5.0, 0.0, 0.0],
                4.0,
                [0.8, 0.0, -0.6],
            ),
        ];
        for (s, q, off, normal) in cases {
            assert!((s.signed_distance(q) - off).abs() < 1e-12, "{s:?}");
            let n = s.unit_normal(q);
            assert!(norm(sub(n, normal)) < 1e-12, "{s:?}: {n:?}");
        }
    }
}
