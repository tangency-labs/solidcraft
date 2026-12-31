//! The analytic surface a face lies on, with its outward side ([`Surf`]), on plain numbers: a
//! plane by its outward normal and offset, a cylinder, cone or torus by its axis, a sphere by its
//! centre, each with whether the outward side faces away from the axis or centre. Built from a
//! surface's frame ([`Axes`]: origin, x and y axes) and sizes; [`Surf::same`] tells whether two
//! faces lie on one surface with one outward side, and [`off_cylinder_face`] how far a point is
//! from a cylindrical face. The kernel interface reads the record's surfaces into these
//! (`brep_values::surf_from`).
//!
//! Moved from SolidCraft's kernel interface (`brep_values`, before that solidcore's adapter
//! `offset`) operation for operation: dot, cross and length are [`crate::vector`]'s and
//! normalizing is [`UnitVec3::new`]'s, which SolidCraft's tests pin bit for bit to the maths the
//! surfaces were written on; the cone's `tan` is [`det::tan`].

use crate::forms::Axes;
use crate::{UnitVec3, det, vector};
use cad_values::Vec3;

/// The analytic surface a face lies on, with its outward side.
#[derive(Clone, Copy, Debug)]
pub enum Surf {
    /// Outward normal and offset: n·x = d.
    Plane {
        /// The unit normal out of the material.
        n: Vec3,
        /// The plane's offset along `n`.
        d: f64,
    },
    /// Axis point and direction, radius; `convex` when the outward normal points away from
    /// the axis.
    Cylinder {
        /// A point on the axis.
        o: Vec3,
        /// The unit axis.
        a: Vec3,
        /// The radius.
        r: f64,
        /// Whether the outward normal points away from the axis.
        convex: bool,
    },
    /// Centre and radius; `convex` when the outward normal points away from the centre.
    Sphere {
        /// The centre.
        c: Vec3,
        /// The radius.
        r: f64,
        /// Whether the outward normal points away from the centre.
        convex: bool,
    },
    /// Apex, unit axis (into the cone, away from the apex) and half-angle; `convex` when the
    /// outward normal points away from the axis.
    Cone {
        /// The apex.
        v: Vec3,
        /// The unit axis, into the cone.
        a: Vec3,
        /// The half-angle, radians.
        half: f64,
        /// Whether the outward normal points away from the axis.
        convex: bool,
    },
    /// Axis point and unit axis, the tube's centre circle (radius `big` at height `h` along the
    /// axis) and the tube radius; `convex` when the outward normal points away from the tube's
    /// centre.
    Torus {
        /// A point on the axis.
        o: Vec3,
        /// The unit axis.
        a: Vec3,
        /// The radius of the tube's centre circle.
        big: f64,
        /// The height of the tube's centre circle along the axis from `o`.
        h: f64,
        /// The tube radius.
        r: f64,
        /// Whether the outward normal points away from the tube's centre.
        convex: bool,
    },
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    vector::dot(a.into(), b.into())
}

fn len(v: Vec3) -> f64 {
    vector::length(v.into())
}

fn dist(a: Vec3, b: Vec3) -> f64 {
    len(a - b)
}

/// The unit vector of `x × y`, `None` for parallel or zero axes.
fn unit_cross(x: Vec3, y: Vec3) -> Option<Vec3> {
    UnitVec3::new(Vec3::from(vector::cross(x.into(), y.into()))).map(UnitVec3::vec)
}

/// A frame's origin and its unit z axis (x × y).
fn axis([o, x, y]: Axes) -> Option<(Vec3, Vec3)> {
    Some((Vec3::from(o), unit_cross(Vec3::from(x), Vec3::from(y))?))
}

/// The sign of a face's normal: `out` when the face's normal out of the material is the
/// surface's own.
fn sign(out: bool) -> f64 {
    if out { 1.0 } else { -1.0 }
}

/// The half angle, in radians, up to which a cone is a cylinder: over a metre its radius changes
/// by less than rounding does.
const NO_SLOPE: f64 = 1e-12;

impl Surf {
    /// The plane through `origin` spanned by `u` and `v`, its outward normal `u × v` when `out`.
    /// `None` when `u` and `v` are parallel.
    #[must_use]
    pub fn plane(origin: [f64; 3], u: [f64; 3], v: [f64; 3], out: bool) -> Option<Surf> {
        let n = unit_cross(Vec3::from(u), Vec3::from(v))? * sign(out);
        Some(Surf::Plane {
            n,
            d: dot(n, Vec3::from(origin)),
        })
    }

    /// The plane through `origin`, `u_point` and `v_point`, its outward normal
    /// `(u_point − origin) × (v_point − origin)` when `out`. `None` for three points on a line.
    #[must_use]
    pub fn plane_through(
        origin: [f64; 3],
        u_point: [f64; 3],
        v_point: [f64; 3],
        out: bool,
    ) -> Option<Surf> {
        let o = Vec3::from(origin);
        let n = unit_cross(Vec3::from(u_point) - o, Vec3::from(v_point) - o)? * sign(out);
        Some(Surf::Plane { n, d: dot(n, o) })
    }

    /// The cylinder of `radius` about `frame`'s z axis. `None` for a frame with parallel axes.
    #[must_use]
    pub fn cylinder(frame: Axes, radius: f64, out: bool) -> Option<Surf> {
        let (o, a) = axis(frame)?;
        Some(Surf::Cylinder {
            o,
            a,
            r: radius,
            convex: out,
        })
    }

    /// The sphere of `radius` about `center`.
    #[must_use]
    pub fn sphere(center: [f64; 3], radius: f64, out: bool) -> Surf {
        Surf::Sphere {
            c: Vec3::from(center),
            r: radius,
            convex: out,
        }
    }

    /// The cone about `frame`'s z axis with `radius_at_origin` in the frame's xy plane, opening
    /// at `half_angle` (negative: narrowing along z). Where it does not open it is the cylinder
    /// of that radius, as a kernel may hold one: it has no apex. `None` for a frame with parallel
    /// axes.
    #[must_use]
    pub fn cone(frame: Axes, radius_at_origin: f64, half_angle: f64, out: bool) -> Option<Surf> {
        if half_angle.abs() <= NO_SLOPE {
            return Surf::cylinder(frame, radius_at_origin, out);
        }
        let (o, z) = axis(frame)?;
        let apex = o + z * (-radius_at_origin / det::tan(half_angle));
        let a = if half_angle > 0.0 { z } else { -z };
        Some(Surf::Cone {
            v: apex,
            a,
            half: half_angle.abs(),
            convex: out,
        })
    }

    /// The torus about `frame`'s z axis, its tube's centre circle of `major_radius` in the frame's
    /// xy plane, the tube of `minor_radius`. `None` for a frame with parallel axes.
    #[must_use]
    pub fn torus(frame: Axes, major_radius: f64, minor_radius: f64, out: bool) -> Option<Surf> {
        let (o, a) = axis(frame)?;
        Some(Surf::Torus {
            o,
            a,
            big: major_radius,
            h: 0.0,
            r: minor_radius,
            convex: out,
        })
    }

    /// Whether `other` is this surface, with the same outward side, within `tol`.
    #[must_use]
    pub fn same(&self, other: &Surf, tol: f64) -> bool {
        match (*self, *other) {
            (Surf::Plane { n, d }, Surf::Plane { n: m, d: e }) => {
                dot(n, m) > 1.0 - 1e-9 && (d - e).abs() < tol
            }
            (
                Surf::Cylinder { o, a, r, convex },
                Surf::Cylinder {
                    o: o2,
                    a: a2,
                    r: r2,
                    convex: c2,
                },
            ) => {
                dot(a, a2).abs() > 1.0 - 1e-9
                    && (r - r2).abs() < tol
                    && convex == c2
                    && len(o2 - o - a * dot(o2 - o, a)) < tol
            }
            (
                Surf::Sphere { c, r, convex },
                Surf::Sphere {
                    c: c2,
                    r: r2,
                    convex: k2,
                },
            ) => dist(c, c2) < tol && (r - r2).abs() < tol && convex == k2,
            (
                Surf::Cone { v, a, half, convex },
                Surf::Cone {
                    v: v2,
                    a: a2,
                    half: h2,
                    convex: k2,
                },
            ) => {
                dist(v, v2) < tol
                    && dot(a, a2) > 1.0 - 1e-9
                    && (half - h2).abs() < 1e-9
                    && convex == k2
            }
            (
                Surf::Torus {
                    o,
                    a,
                    big,
                    h,
                    r,
                    convex,
                },
                Surf::Torus {
                    o: o2,
                    a: a2,
                    big: b2,
                    h: h2,
                    r: r2,
                    convex: k2,
                },
            ) => {
                dist(o + a * h, o2 + a2 * h2) < tol
                    && dot(a, a2).abs() > 1.0 - 1e-9
                    && (big - b2).abs() < tol
                    && (r - r2).abs() < tol
                    && convex == k2
            }
            _ => false,
        }
    }
}

/// How far `p` is from a cylindrical face: its distance off the cylinder of `radius` about the
/// axis through `axis_point` along the unit `axis`, plus how far it lies past the face's extent
/// `[start, end]` along the axis (measured from `axis_point`).
#[must_use]
pub fn off_cylinder_face(
    axis_point: Vec3,
    axis: Vec3,
    radius: f64,
    [start, end]: [f64; 2],
    p: Vec3,
) -> f64 {
    let v = p - axis_point;
    let along = dot(v, axis);
    (len(v - axis * along) - radius).abs() + (start - along).max(along - end).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XY: Axes = [[1.0, 2.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

    #[test]
    fn a_cone_that_does_not_open_is_a_cylinder() {
        for half in [0.0, -0.0, 1e-13] {
            let made = Surf::cone(XY, 1.5, half, true).unwrap();
            assert!(
                made.same(&Surf::cylinder(XY, 1.5, true).unwrap(), 1e-9),
                "{half}: {made:?}"
            );
        }
        let opens = Surf::cone(XY, 1.5, 1e-6, true);
        assert!(matches!(opens, Some(Surf::Cone { .. })));
    }

    #[test]
    fn a_point_is_off_a_cylinder_face_by_its_radius_gap_and_its_overrun() {
        let (o, z) = (Vec3::from([0.0, 0.0, 1.0]), Vec3::from([0.0, 0.0, 1.0]));
        // On the face: radius 2, within 0..3 along the axis.
        assert_eq!(
            off_cylinder_face(o, z, 2.0, [0.0, 3.0], Vec3::from([2.0, 0.0, 2.0])),
            0.0
        );
        // 1 outside the cylinder and 1 past the far end.
        assert_eq!(
            off_cylinder_face(o, z, 2.0, [0.0, 3.0], Vec3::from([0.0, 3.0, 5.0])),
            2.0
        );
        // On the axis: off by the radius, before the near end by 0.5.
        assert_eq!(
            off_cylinder_face(o, z, 2.0, [0.0, 3.0], Vec3::from([0.0, 0.0, 0.5])),
            2.5
        );
    }

    #[test]
    fn planes_face_out_of_the_material() {
        let Some(Surf::Plane { n, d }) =
            Surf::plane([0.0, 0.0, 5.0], [2.0, 0.0, 0.0], [0.0, 3.0, 0.0], false)
        else {
            panic!("a plane")
        };
        assert_eq!((<[f64; 3]>::from(n), d), ([0.0, 0.0, -1.0], -5.0));
        // The plane z = 5 through three of its points, facing up: the same plane as from its axes.
        let through = Surf::plane_through([0.0, 0.0, 5.0], [1.0, 0.0, 5.0], [0.0, 1.0, 5.0], true)
            .expect("three points");
        assert!(through.same(
            &Surf::plane([7.0, 8.0, 5.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], true).expect("a plane"),
            1e-12
        ));
        assert!(Surf::plane([0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], true).is_none());
    }

    #[test]
    fn a_cone_has_its_apex_where_the_radius_runs_out() {
        // Radius 1 at the origin, opening at 45 degrees: the apex is 1 below the origin.
        let Some(Surf::Cone { v, a, half, .. }) =
            Surf::cone(XY, 1.0, std::f64::consts::FRAC_PI_4, true)
        else {
            panic!("a cone")
        };
        assert!(
            dist(v, Vec3::from([1.0, 2.0, 2.0])) < 1e-12 && <[f64; 3]>::from(a) == [0.0, 0.0, 1.0]
        );
        assert_eq!(half, std::f64::consts::FRAC_PI_4);
        // Narrowing along z: the axis turns over and the half-angle is its size.
        let Some(Surf::Cone { a, half, .. }) =
            Surf::cone(XY, 1.0, -std::f64::consts::FRAC_PI_4, true)
        else {
            panic!("a cone")
        };
        assert_eq!(
            (<[f64; 3]>::from(a), half),
            ([0.0, 0.0, -1.0], std::f64::consts::FRAC_PI_4)
        );
    }

    #[test]
    fn same_surfaces_need_the_same_outward_side() {
        let c = Surf::cylinder(XY, 2.0, true).expect("a cylinder");
        // The same axis, from another point on it and running the other way.
        let moved = Surf::cylinder(
            [[1.0, 2.0, -7.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            2.0,
            true,
        )
        .expect("a cylinder");
        assert!(c.same(&moved, 1e-9));
        assert!(!c.same(&Surf::cylinder(XY, 2.0, false).expect("a cylinder"), 1e-9));
        assert!(
            Surf::sphere([0.0; 3], 1.0, true)
                .same(&Surf::sphere([0.0; 3], 1.0 + 1e-12, true), 1e-9)
        );
        assert!(!Surf::sphere([0.0; 3], 1.0, true).same(&c, 1e-9));
        let t = Surf::torus(XY, 5.0, 1.0, true).expect("a torus");
        assert!(t.same(&t, 1e-9));
        assert!(!t.same(
            &Surf::torus(XY, 5.0 + 1e-3, 1.0, true).expect("a torus"),
            1e-9
        ));
    }
}
