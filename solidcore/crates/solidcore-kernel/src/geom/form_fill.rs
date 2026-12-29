//! Compatible rational boundary rows blended into a bounded Coons tensor net, moved to
//! [`solidcore_nurbs::form_fill`] with the guided fit's tensor basis ([`basis`]). The kernel keeps
//! thin wrappers in its vectors, and [`error`] gives back the error each refusal gave before.
use crate::error::nurbs::NurbsFailure;
use crate::{Result, SolidError, Vec3};

pub mod basis;
pub mod linkage;
pub mod quad_cap;
pub mod rechart;
pub mod regularity;

pub use solidcore_nurbs::form_fill::Refusal;
// the Coons corner join, which quad_cap qualifies its corners with
use solidcore_nurbs::form_fill::{compatible_corner, CORNER_JOIN_MM};

/// The kernel's error for a fill refusal: invalid input or a NURBS memory failure under the
/// operation the refusal names, as before the move.
pub fn error(refusal: Refusal) -> SolidError {
    match refusal {
        Refusal::Invalid { operation, reason } => SolidError::InvalidInput { operation, reason },
        Refusal::Memory { operation } => SolidError::nurbs(operation, NurbsFailure::Memory),
    }
}

/// Scale the fairing weight by the tolerance relative to the extent of all
/// control and guide points ([`solidcore_nurbs::form_fill::guide_regularization`]).
pub fn guide_regularization(
    controls: impl Iterator<Item = Vec3>,
    guides: impl Iterator<Item = Vec3>,
    tolerance: f64,
) -> f64 {
    solidcore_nurbs::form_fill::guide_regularization(
        controls.map(Vec3::to_array),
        guides.map(Vec3::to_array),
        tolerance,
    )
}

/// Cartesian net plus its separately retained positive weights.
pub struct CoonsNet {
    /// U-varying-fastest Cartesian controls.
    pub points: Vec<Vec3>,
    /// Positive homogeneous weights.
    pub weights: Vec<f64>,
    /// Whether any weight differs from one.
    pub rational: bool,
}

/// Blend bottom, top, left, right rows running with their normalized parameters
/// ([`solidcore_nurbs::form_fill::coons`]).
pub fn coons(degree: [usize; 2], knots: [&[f64]; 2], sides: [&[[f64; 4]]; 4]) -> Result<CoonsNet> {
    let net = solidcore_nurbs::form_fill::coons(degree, knots, sides).map_err(error)?;
    Ok(CoonsNet {
        points: net
            .points
            .into_iter()
            .map(|[x, y, z]| Vec3::new(x, y, z))
            .collect(),
        weights: net.weights,
        rational: net.rational,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guided_fairing_scales_with_the_diagonal_of_the_whole_fit() {
        let controls = [Vec3::ZERO];
        let guides = [Vec3::new(3000.0, 4000.0, 0.0)];
        let weight = guide_regularization(controls.into_iter(), guides.into_iter(), 0.001);
        assert!((weight - 2e-9).abs() < 1e-22);
        assert_eq!(
            guide_regularization(controls.into_iter(), [].into_iter(), 0.001),
            1e-7
        );
    }

    #[test]
    fn coons_preserves_directed_rational_quarter_cylinder_rows() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let bottom = [[1., 0., 0., 1.], [w, w, 0., w], [0., 1., 0., 1.]];
        let top = bottom.map(|[x, y, z, w]| [x, y, z + 2. * w, w]);
        let left = [bottom[0], top[0]];
        let right = [bottom[2], top[2]];
        let u = [0., 0., 0., 1., 1., 1.];
        let v = [0., 0., 1., 1.];
        let net = coons([2, 1], [&u, &v], [&bottom, &top, &left, &right]).unwrap();
        assert_eq!(net.weights, [1., w, 1., 1., w, 1.]);
        assert_eq!(
            net.points,
            [
                Vec3::X,
                Vec3::new(1., 1., 0.),
                Vec3::Y,
                Vec3::new(1., 0., 2.),
                Vec3::new(1., 1., 2.),
                Vec3::new(0., 1., 2.)
            ]
        );
        assert!(net.rational);
    }

    #[test]
    fn coons_has_exact_bilinear_reproduction_and_checked_input_budgets() {
        let knots = [0., 0., 0., 0., 1., 1., 1., 1.];
        let t = [0., 1. / 3., 2. / 3., 1.];
        let bottom = t.map(|x| [x, 0., 0., 1.]);
        let top = t.map(|x| [x, 1., x, 1.]);
        let left = t.map(|y| [0., y, 0., 1.]);
        let right = t.map(|y| [1., y, y, 1.]);
        let net = coons([3, 3], [&knots, &knots], [&bottom, &top, &left, &right]).unwrap();
        for (point, (y, x)) in net.points.iter().zip(
            t.into_iter()
                .flat_map(|y| t.into_iter().map(move |x| (y, x))),
        ) {
            assert!((point.x - x).abs() < 1e-15);
            assert!((point.y - y).abs() < 1e-15);
            assert!((point.z - x * y).abs() < 1e-15);
        }
        assert!(!net.rational);
        assert!(coons(
            [usize::MAX, 3],
            [&knots, &knots],
            [&bottom, &top, &left, &right]
        )
        .is_err());
        assert!(coons(
            [3, 3],
            [&knots, &knots],
            [&bottom[..3], &top, &left, &right]
        )
        .is_err());
        let mut bad = bottom;
        bad[0][3] = -1.;
        assert!(coons([3, 3], [&knots, &knots], [&bad, &top, &left, &right]).is_err());
    }

    #[test]
    fn coons_refuses_nonunit_domains_and_every_invalid_overwritten_endpoint() {
        let knots = [0., 0., 1., 1.];
        let bottom = [[0., 0., 0., 1.], [1., 0., 0., 1.]];
        let top = [[0., 1., 0., 1.], [1., 1., 0., 1.]];
        let left = [bottom[0], top[0]];
        let right = [bottom[1], top[1]];
        assert!(coons(
            [1, 1],
            [&[2., 2., 3., 3.], &knots],
            [&bottom, &top, &left, &right]
        )
        .is_err());
        for endpoint in 0..2 {
            for weight in [0., -1., f64::NAN, f64::INFINITY] {
                let mut invalid = left;
                invalid[endpoint][3] = weight;
                assert!(
                    coons([1, 1], [&knots, &knots], [&bottom, &top, &invalid, &right]).is_err()
                );
                let mut invalid = right;
                invalid[endpoint][3] = weight;
                assert!(coons([1, 1], [&knots, &knots], [&bottom, &top, &left, &invalid]).is_err());
            }
        }
    }

    #[test]
    fn coons_qualifies_tolerated_corner_joins_and_preserves_their_existing_owner() {
        let knots = [0., 0., 1., 1.];
        let bottom = [[0., 0., 0., 1.], [1., 0., 0., 1.]];
        let top = [[0., 1., 0., 1.], [1., 1., 0., 1.]];
        let mut left = [bottom[0], top[0]];
        let right = [bottom[1], top[1]];
        left[0][0] = 1e-10;
        left[0][3] = 1. + 128. * f64::EPSILON;
        let accepted = coons([1, 1], [&knots, &knots], [&bottom, &top, &left, &right]).unwrap();
        assert_eq!(accepted.points[0], Vec3::ZERO);
        assert_eq!(accepted.weights[0], 1.);
        left[0][0] = 1e-3;
        assert!(coons([1, 1], [&knots, &knots], [&bottom, &top, &left, &right]).is_err());
        left[0][0] = 0.;
        left[0][3] = 1. + 512. * f64::EPSILON;
        assert!(coons([1, 1], [&knots, &knots], [&bottom, &top, &left, &right]).is_err());
    }

    /// `guide_regularization` and the corner test of `coons` as solidcore had them before the
    /// move, on its `Vec3` and `Extent3d`, kept verbatim as the oracle the moved ones are
    /// pinned to.
    mod oracle {
        use crate::Vec3;
        pub(super) fn guide_regularization(
            controls: impl Iterator<Item = Vec3>,
            mut guides: impl Iterator<Item = Vec3>,
            tolerance: f64,
        ) -> f64 {
            const UNCONSTRAINED: f64 = 1e-7;
            let Some(first) = guides.next() else {
                return UNCONSTRAINED;
            };
            let mut extent = crate::geom::extent3d::Extent3d::from_point(first);
            for point in controls.chain(guides) {
                extent.add_point(point);
            }
            UNCONSTRAINED.min(0.01 * tolerance / extent.min().distance(extent.max()).max(tolerance))
        }
        pub(super) fn compatible_corner(a: [f64; 4], b: [f64; 4]) -> bool {
            let [ax, ay, az, aw] = a;
            let [bx, by, bz, bw] = b;
            Vec3::new(ax / aw, ay / aw, az / aw).distance(Vec3::new(bx / bw, by / bw, bz / bw))
                <= 1e-9
                && (aw - bw).abs() <= 256.0 * f64::EPSILON * aw.max(bw)
        }
    }

    /// The moved fairing weight and Coons corner test give the oracle's answers: the weight's
    /// bits over seeded point clouds and tolerances, and over seeded bilinear patches whose left
    /// corner is moved around the 1e-9 join and the 256-ulp weight bounds, the same accept or
    /// refuse, with the accepted net's points the projection `Vec3::new(x / w, ..)` bit for bit.
    #[test]
    fn the_moved_fairing_weight_and_corner_test_match_the_kernel_ones() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for case in 0..2000 {
            let scale = [1e-6, 1.0, 1e4][case % 3];
            let cloud: Vec<Vec3> = (0..=(case % 7))
                .map(|_| Vec3::new(next() * scale, next() * scale, next() * scale))
                .collect();
            let guides: Vec<Vec3> = (0..case % 4)
                .map(|_| Vec3::new(next() * scale, -next() * scale, next()))
                .collect();
            let tolerance = [1e-6, 1e-3, 0.1][case % 3];
            let moved =
                guide_regularization(cloud.iter().copied(), guides.iter().copied(), tolerance);
            let kernel = oracle::guide_regularization(
                cloud.iter().copied(),
                guides.iter().copied(),
                tolerance,
            );
            assert_eq!(moved.to_bits(), kernel.to_bits(), "case {case}");
        }
        let knots = [0., 0., 1., 1.];
        let (mut accepted, mut refused) = (0, 0);
        for case in 0..4000 {
            let w = 0.5 + next();
            let corner = |x: f64, y: f64| [x * w, y * w, (x + y) * w, w];
            let bottom = [corner(0., 0.), corner(1., 0.)];
            let top = [corner(0., 1.), corner(1., 1.)];
            let mut left = [bottom[0], top[0]];
            let right = [bottom[1], top[1]];
            let offset =
                [0.0, 5e-10, 9.9e-10, 1e-9, 1.01e-9, 2e-9][case % 6] * (next() - 0.5) * 2.0;
            let ulps = [0.0, 128.0, 255.0, 256.0, 257.0, 400.0][(case / 6) % 6] * f64::EPSILON;
            left[0][0] += offset * w;
            left[0][3] *= 1.0 + ulps * (next() - 0.5) * 2.0;
            let expect = oracle::compatible_corner(bottom[0], left[0]);
            let net = coons([1, 1], [&knots, &knots], [&bottom, &top, &left, &right]);
            assert_eq!(net.is_ok(), expect, "case {case}");
            if let Ok(net) = net {
                accepted += 1;
                for (point, [x, y, z, w]) in net
                    .points
                    .iter()
                    .zip([bottom[0], bottom[1], top[0], top[1]])
                {
                    assert_eq!(
                        point.to_array().map(f64::to_bits),
                        Vec3::new(x / w, y / w, z / w).to_array().map(f64::to_bits)
                    );
                }
            } else {
                refused += 1;
            }
        }
        assert!(
            accepted > 500 && refused > 500,
            "{accepted} accepted, {refused} refused"
        );
    }

    /// A refusal reads as the kernel error it maps to, word for word: the app reads the moved
    /// functions' refusals as text and must keep the words it read through the kernel.
    #[test]
    fn a_fill_refusal_reads_as_its_kernel_error() {
        for refusal in [
            Refusal::Invalid {
                operation: "geom::form_fill::coons",
                reason: "Coons rows do not match their knot spaces",
            },
            Refusal::Invalid {
                operation: "geom::form_fill::basis",
                reason: "invalid fixed tensor weights",
            },
            Refusal::Memory {
                operation: "geom::form_fill::coons",
            },
        ] {
            assert_eq!(error(refusal).to_string(), refusal.to_string());
        }
    }
}
