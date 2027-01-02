//! Planarity and exact parameter curves for a tensor patch's planar chart.

use super::vec::VecExt;
use super::{Curve, Curve2, SurfaceEval};
use crate::Vec3;

/// The frame of a planar, positive-weight tensor net.
#[derive(Clone, Copy, Debug)]
pub struct PlanarTensor {
    /// A point on the plane.
    pub origin: Vec3,
    /// The first unit parameter direction.
    pub u: Vec3,
    /// The second unit parameter direction.
    pub v: Vec3,
}

impl PlanarTensor {
    /// The plane's unit normal, with the tensor's orientation when `forward`.
    #[must_use]
    pub fn oriented_normal(self, forward: bool) -> Vec3 {
        let normal = self.u.cross(self.v);
        if forward {
            normal
        } else {
            -normal
        }
    }

    /// Accept a plane only when its complete control hull lies within roundoff.
    pub fn of(surface: &SurfaceEval, domain: [[f64; 2]; 2]) -> Option<Self> {
        let SurfaceEval::Eval(super::EvalSurface::Nurbs(nurbs), _) = surface else {
            return None;
        };
        let [u, v] = domain.map(|[a, b]| (a + b) * 0.5);
        let (origin, du, dv) = surface.derivs(u, v)?;
        let u = du.normalized()?;
        let normal = u.cross(dv.normalized()?).normalized()?;
        let project = |&[x, y, z, w]: &[f64; 4]| {
            if !w.is_finite() || w <= 0.0 {
                return None;
            }
            let point = Vec3::new(x / w, y / w, z / w);
            point.is_finite().then_some(point)
        };
        let anchor = project(nurbs.ctrl().first()?)?;
        // A point's distance from the plane is read through the normal, so a coordinate's
        // rounding moves it across the plane only as far as the normal reads that coordinate:
        // by u |n|·|p| at most (u the unit roundoff, |·| componentwise), for each of its inputs'
        // roundings (the stored coordinate and the stored weight) and its own (the quotient by
        // the weight). The offset from the anchor and the dot product round by u and γ_3 of
        // |n|·|offset| ≤ |offset| (Higham's dot-product bound,
        // `docs/definitions-and-certificates.md` §4.4). So the scale is the larger of the hull's
        // extent and |n|·|p|, which by Cauchy-Schwarz is at most |p|. Far along a plane square
        // to an axis the far coordinates are not read: a curvature that tilts the normal by t
        // adds only t |p|, so a bump b over an extent L stays refused while |p| / L < 1 / (64ε),
        // about 7e13. In a slanted plane the far coordinates are read and round across it, so
        // the bound grows with them, as it does far across. The check's own rounding against
        // the plane it returns is then at most (7u + γ_3) scale (the point and the anchor three
        // times each, the offset and the dot product), about 5ε scale; the rest of the 64ε is
        // the allowance, unchanged, for the rounding the hull was made with and for the normal,
        // which is read off the derivatives at the middle.
        let across = |p: Vec3| {
            normal.x.abs() * p.x.abs() + normal.y.abs() * p.y.abs() + normal.z.abs() * p.z.abs()
        };
        let mut scale: f64 = 0.0;
        let mut distance = (origin - anchor).dot(normal).abs();
        for control in nurbs.ctrl() {
            let point = project(control)?;
            let offset = point - anchor;
            scale = scale.max(offset.len()).max(across(point));
            distance = distance.max(offset.dot(normal).abs());
        }
        if !scale.is_finite() || distance > 64.0 * f64::EPSILON * scale {
            return None;
        }
        Some(Self {
            origin,
            u,
            v: normal.cross(u),
        })
    }

    /// Whether a spline surface is proved to turn nowhere: its normal points to one side
    /// throughout ([`certify`](crate::geom::form_fill::regularity::certify)). A net in one
    /// plane doesn't say so. Its surface can run forward, turn and run back over itself inside
    /// its own outline, and then it isn't the plane's piece within that outline. `false` also
    /// where the proof is refused.
    #[must_use]
    pub fn runs_one_way(surface: &SurfaceEval) -> bool {
        let SurfaceEval::Eval(super::EvalSurface::Nurbs(nurbs), _) = surface else {
            return false;
        };
        let [u, v] = nurbs.knots();
        matches!(
            crate::geom::form_fill::regularity::certify(
                nurbs.degree(),
                [u, v],
                nurbs.count(),
                nurbs.ctrl(),
            ),
            Ok(true)
        )
    }

    /// Project all the controls of a spline into the plane in their native parameter.
    pub fn parameter_curve(self, curve: Curve) -> Option<Curve2> {
        let point = |x, y, z, w| {
            let delta = Vec3::new(x, y, z) - self.origin * w;
            [delta.dot(self.u), delta.dot(self.v)]
        };
        Some(match curve {
            Curve::Spline { knots, points } => Curve2::Spline {
                knots,
                points: points
                    .into_iter()
                    .map(|[x, y, z]| point(x, y, z, 1.0))
                    .collect(),
            },
            Curve::RationalSpline { knots, homogeneous } => Curve2::RationalSpline {
                knots,
                homogeneous: homogeneous
                    .into_iter()
                    .map(|[x, y, z, w]| {
                        let [u, v] = point(x, y, z, w);
                        [u, v, w]
                    })
                    .collect(),
            },
            _ => return None,
        })
    }

    /// The bounded parameter box of complete positive-weight trim control hulls.
    pub fn parameter_box<'a>(curves: impl Iterator<Item = &'a Curve2>) -> Option<[[f64; 2]; 2]> {
        let mut bounds = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        for curve in curves {
            let mut add = |point: [f64; 2]| {
                if point.iter().any(|value| !value.is_finite()) {
                    return None;
                }
                for (axis, x) in bounds.iter_mut().zip(point) {
                    axis[0] = axis[0].min(x);
                    axis[1] = axis[1].max(x);
                }
                Some(())
            };
            match curve {
                Curve2::Spline { points, .. } => {
                    for &point in points {
                        add(point)?;
                    }
                }
                Curve2::RationalSpline { homogeneous, .. } => {
                    for &[x, y, w] in homogeneous {
                        if !w.is_finite() || w <= 0.0 {
                            return None;
                        }
                        add([x / w, y / w])?;
                    }
                }
            }
        }
        bounds
            .iter()
            .all(|[a, b]| a.is_finite() && b.is_finite() && a < b)
            .then_some(bounds)
    }
}

/// Verify that every complete positive-weight trim spline stays along one
/// side of the parameter rectangle. Require all four sides to be represented.
pub fn rectangular_trim(curves: &[Curve2], span: [[f64; 2]; 2]) -> bool {
    let epsilon = span.map(|[a, b]| ((b - a) * 1e-6).max(1e-9));
    let [[u0, u1], [v0, v1]] = span;
    let [eu, ev] = epsilon;
    let mut used = [false; 4];
    for curve in curves {
        let control = |[x, y, w]: [f64; 3], side: usize| {
            if !w.is_finite() || w <= 0.0 {
                return false;
            }
            let (u, v) = (x / w, y / w);
            match side {
                0 => (u - u0).abs() <= eu && v >= v0 - ev && v <= v1 + ev,
                1 => (u - u1).abs() <= eu && v >= v0 - ev && v <= v1 + ev,
                2 => (v - v0).abs() <= ev && u >= u0 - eu && u <= u1 + eu,
                3 => (v - v1).abs() <= ev && u >= u0 - eu && u <= u1 + eu,
                _ => false,
            }
        };
        let side = (0..4).find(|&side| match curve {
            Curve2::Spline { points, .. } => {
                !points.is_empty() && points.iter().all(|&[x, y]| control([x, y, 1.0], side))
            }
            Curve2::RationalSpline { homogeneous, .. } => {
                !homogeneous.is_empty() && homogeneous.iter().all(|&p| control(p, side))
            }
        });
        let Some(side) = side else {
            return false;
        };
        let Some(used) = used.get_mut(side) else {
            return false;
        };
        *used = true;
    }
    used.into_iter().all(|side| side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::Surface;

    #[test]
    fn parameter_bounds_refuse_nonfinite_trim_controls_and_projected_overflow() {
        for point in [
            [f64::NAN, f64::NAN],
            [f64::INFINITY, 0.0],
            [0.0, f64::NEG_INFINITY],
        ] {
            let curve = Curve2::Spline {
                knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
                points: vec![[0.0, 0.0], [1.0, 1.0], point],
            };
            assert!(PlanarTensor::parameter_box(std::iter::once(&curve)).is_none());
        }
        let curve = Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            homogeneous: vec![
                [0.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
                [f64::MAX, 0.0, f64::MIN_POSITIVE],
            ],
        };
        assert!(PlanarTensor::parameter_box(std::iter::once(&curve)).is_none());
        let curve = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, 2.0]],
        };
        assert_eq!(
            PlanarTensor::parameter_box(std::iter::once(&curve)),
            Some([[0.0, 1.0], [0.0, 2.0]])
        );
    }

    #[test]
    fn flat_tensor_projects_rational_controls_in_the_original_parameter() {
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let tensor = |z| Surface::Spline {
            u_knots: knots.clone(),
            v_knots: knots.clone(),
            points: vec![
                vec![[2.0, 3.0, 4.0], [2.0, 5.0, 4.0]],
                vec![[4.0, 3.0, 4.0], [4.0, 5.0, z]],
            ],
        };
        let plane =
            PlanarTensor::of(&SurfaceEval::new(&tensor(4.0)).unwrap(), [[0.0, 1.0]; 2]).unwrap();
        let curve = Curve::RationalSpline {
            knots: knots.clone(),
            homogeneous: vec![[2.0, 3.0, 4.0, 1.0], [8.0, 10.0, 8.0, 2.0]],
        };
        let curve = plane.parameter_curve(curve).unwrap();
        assert_eq!(curve.eval(0.0), Some([-1.0, -1.0]));
        assert_eq!(curve.eval(1.0), Some([1.0, 1.0]));
        assert!(
            PlanarTensor::of(&SurfaceEval::new(&tensor(4.001)).unwrap(), [[0.0, 1.0]; 2]).is_none()
        );
    }

    /// Whether the bilinear patch with the rows of corners `a`, `b` and `c`, `d` is taken as a
    /// plane.
    fn bilinear_is_flat(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> bool {
        let tensor = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![a, b], vec![c, d]],
        };
        PlanarTensor::of(&SurfaceEval::new(&tensor).unwrap(), [[0.0, 1.0]; 2]).is_some()
    }

    // A patch 1.7 across in the plane x + y = 8192, 5793 from the origin and as far across the
    // plane: its normal reads coordinates of 4096, which round at 4.5e-13. Its corner d pushed
    // e along y twists it: at the middle S_u = (1, -1 + e/2, 0) and S_v = (0, e/2, 1), so
    // n ∝ (-1 + e/2, -1, e/2) and c - a = (1, -1, 0) lies e / (2 √2) off the plane through a.
    // That is 1.4e-12 for e = 4e-12: 58 times inside the 64 roundings of the coordinates the
    // normal reads, |n|·|p| = 8192 / √2 = 5793 (64 × 2.2e-16 × 5793 = 8.2e-11), and 57 times
    // outside those of the patch's extent (64 × 2.2e-16 × 1.73 = 2.5e-14), which the bound
    // asked for before. 3.5e-10 for e = 1e-9 is four times beyond the new bound.
    #[test]
    fn a_tensor_far_across_its_plane_is_flat_within_the_rounding_of_its_coordinates() {
        let flat = |e: f64| {
            bilinear_is_flat(
                [4096.0, 4096.0, 0.0],
                [4096.0, 4096.0, 1.0],
                [4097.0, 4095.0, 0.0],
                [4097.0, 4095.0 + e, 1.0],
            )
        };
        assert!(flat(0.0));
        assert!(flat(4e-12));
        assert!(!flat(1e-9));
    }

    // The same patch mirrored into the plane x + y = 0, through the origin, at (4096, -4096):
    // c - a = (1, -1, 0) lies in it, and d pushed e along y puts c - a e / (2 √2) off it, as
    // above. Its normal still reads coordinates of 4096, each with its own sign, so the bound is
    // the 64 roundings of |n|·|p| = 5793 (8.2e-11): 1.4e-12 off for e = 4e-12 is flat, 3.5e-10
    // for e = 1e-9 is not. The plain dot product n · p is about 0 here and would leave the
    // extent's bound (2.5e-14), refusing e = 4e-12.
    #[test]
    fn a_tensor_across_from_the_origin_is_flat_within_the_rounding_of_its_coordinates() {
        let flat = |e: f64| {
            bilinear_is_flat(
                [4096.0, -4096.0, 0.0],
                [4096.0, -4096.0, 1.0],
                [4097.0, -4097.0, 0.0],
                [4097.0, -4097.0 + e, 1.0],
            )
        };
        assert!(flat(0.0));
        assert!(flat(4e-12));
        assert!(!flat(1e-9));
    }

    // The same twist in the plane z = 0, 8192 from the origin along it: d pushed e along z gives
    // S_u = (1, 0, e/2), S_v = (0, 1, e/2), n ∝ (-e/2, -e/2, 1), and c - a = (1, 0, 0) lies e/2
    // off the plane through a. The normal reads z, which is 0 or e, and x and y only through its
    // e/2 tilt, so |n|·|p| = 1.7e-8 at most for e = 4e-12, below the extent √2: the bound stays
    // 64 × 2.2e-16 × √2 = 2.0e-14, and 2e-12 off is curved. Measured by the distance from the
    // origin, 8193, the bound would be 1.2e-10 and take it as a plane.
    #[test]
    fn a_tensor_far_along_its_plane_stays_curved() {
        let flat = |e: f64| {
            bilinear_is_flat(
                [8192.0, 0.0, 0.0],
                [8192.0, 1.0, 0.0],
                [8193.0, 0.0, 0.0],
                [8193.0, 1.0, e],
            )
        };
        assert!(flat(0.0));
        assert!(!flat(4e-12));
    }

    #[test]
    fn planar_tensor_normal_obeys_shell_orientation() {
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let tensor = Surface::Spline {
            u_knots: knots.clone(),
            v_knots: knots,
            points: vec![
                vec![[0.0, -2.5, 0.0], [0.0, -2.5, -30.0]],
                vec![[8.0, -2.5, 0.0], [8.0, -2.5, -30.0]],
            ],
        };
        let plane = PlanarTensor::of(&SurfaceEval::new(&tensor).unwrap(), [[0.0, 1.0]; 2]).unwrap();
        assert!((plane.oriented_normal(true) - Vec3::Y).len() < 1e-14);
        assert!((plane.oriented_normal(false) + Vec3::Y).len() < 1e-14);
    }

    /// A strip `x(u)` by `v`, `x` the Bezier curve of the given controls, in the plane z = 7 far
    /// from the origin. Its area rate is `x'(u)`, whose control values are the controls' steps
    /// times the degree.
    ///
    /// - 0, 3, 1: steps 3, -2. It turns at u = 3/5 and runs back, all in one plane.
    /// - 0, 3, 1, 4: steps 3, -2, 3, so the controls don't decide it, but
    ///   x'/3 = 3 (1-u)^2 - 4 u (1-u) + 3 u^2 is least at u = 1/2, where it is 1/2.
    /// - 0, 3, -1, 2: steps 3, -4, 3, and x'/3 is -1/2 at u = 1/2: a fold inside the patch.
    /// - 0, 1, 3: steps 1, 2. It runs forward throughout.
    ///
    /// Swapping u and v, or running u backwards, turns the plane's normal with it and leaves
    /// the answer.
    #[test]
    fn a_planar_tensor_that_runs_back_over_itself_is_told_from_one_that_does_not() {
        let clamped = |degree: usize| {
            let mut knots = vec![0.0; degree + 1];
            knots.extend(vec![1.0; degree + 1]);
            knots
        };
        let cases: [(&[f64], bool); 4] = [
            (&[0.0, 3.0, 1.0], false),
            (&[0.0, 3.0, 1.0, 4.0], true),
            (&[0.0, 3.0, -1.0, 2.0], false),
            (&[0.0, 1.0, 3.0], true),
        ];
        for (xs, one_way) in cases {
            for backwards in [false, true] {
                for swapped in [false, true] {
                    let mut xs = xs.to_vec();
                    if backwards {
                        xs.reverse();
                    }
                    let at = |x: f64, y: f64| [400.0 + x, y - 300.0, 7.0];
                    let knots = clamped(xs.len() - 1);
                    let (u_knots, v_knots, points) = if swapped {
                        let rows = [0.0, 2.0]
                            .map(|y| xs.iter().map(|&x| at(x, y)).collect())
                            .to_vec();
                        (clamped(1), knots, rows)
                    } else {
                        let rows = xs.iter().map(|&x| vec![at(x, 0.0), at(x, 2.0)]).collect();
                        (knots, clamped(1), rows)
                    };
                    let surface = SurfaceEval::new(&Surface::Spline {
                        u_knots,
                        v_knots,
                        points,
                    })
                    .unwrap();
                    assert!(PlanarTensor::of(&surface, [[0.0, 1.0]; 2]).is_some());
                    assert_eq!(
                        PlanarTensor::runs_one_way(&surface),
                        one_way,
                        "{xs:?}, backwards {backwards}, swapped {swapped}"
                    );
                }
            }
        }
    }

    /// A quarter of a ring between the radii 5 and 8: the exact rational quarter circle by a
    /// radius. Its area rate is `r r' angle'`, above zero throughout, though the directions at
    /// its two ends stand square to each other.
    #[test]
    fn a_bent_flat_side_runs_one_way() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let homogeneous = [(1.0, 0.0, 1.0), (1.0, 1.0, half), (0.0, 1.0, 1.0)]
            .map(|(x, y, w): (f64, f64, f64)| {
                [5.0, 8.0]
                    .map(|r| [r * x * w, r * y * w, 2.0 * w, w])
                    .to_vec()
            })
            .to_vec();
        let ring = SurfaceEval::new(&Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous,
        })
        .unwrap();
        assert!(PlanarTensor::of(&ring, [[0.0, 1.0]; 2]).is_some());
        assert!(PlanarTensor::runs_one_way(&ring));
    }

    #[test]
    fn coincident_support_normal_obeys_chart_orientation() {
        let plane = |u_axis, v_axis| {
            SurfaceEval::new(&Surface::Plane {
                origin: [0.0; 3],
                u_axis,
                v_axis,
            })
            .unwrap()
        };
        let x = [1.0, 0.0, 0.0];
        let y = [0.0, 1.0, 0.0];
        let a = plane(x, y);
        let b = plane(y, x);
        let domain = [[0.0, 1.0]; 2];
        assert_eq!(a.opposed_to(domain, &a, domain), Some(false));
        assert_eq!(a.opposed_to(domain, &b, domain), Some(true));
    }
}
