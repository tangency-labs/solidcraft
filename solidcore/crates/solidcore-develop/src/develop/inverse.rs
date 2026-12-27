//! The certified inverse of a development: the surface point a flat point folds back to.
//!
//! The development `f` of the neutral surface is a local isometry. A flat point `p` within `rho`
//! of `f(X)` lifts through `f` as the straight flat segment from `f(X)` to `p` does: a path of
//! the surface from `X` of the same length, while its parameter length stays within the box in
//! which the least stretch `s` of the neutral surface is enclosed (do Carmo §5-6, path lifting).
//! The box has half width `2 rho / s0`, so the lift stays in it and a preimage exists within
//! `rho` on the surface and `rho / s` in parameters (S. M. Rump, "Verification methods", Acta
//! Numerica 19 (2010)).
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §3-3 (the
//! Weingarten equations), §5-6 (covering maps, path lifting); S. M. Rump, "Verification methods:
//! rigorous results using floating-point arithmetic", *Acta Numerica* 19 (2010); R. E. Moore,
//! *Interval Analysis* (1966), for the enclosures.
//!
//! | Rust                  | Upstream |
//! |-----------------------|----------|
//! | [`Preimage`]          | (none)   |
//! | [`preimage`]          | (none)   |
//!
//! Refusals ([`DevelopFailure`]): `NotFinite` for a non-finite input or a target not positive;
//! `NoCertifiedInverse` when the flat point is not proved within the target; `NoCertifiedReach`
//! when the lift reaches past its box; `Singular`, `PastFocal` and `OffSurface` for the patch or
//! the Newton step that is not proved.
//!
//! Deviations: no upstream counterpart. No recursion. The Newton steps are at most
//! `INVERSE_STEPS`. The preimage is proved to exist within `bound` of the flat point and reached
//! within `reach` of the guess in parameters. It is not proved to be the only preimage in its box:
//! the development is a path integral, so its Jacobian is not enclosed over a box, and a caller
//! that needs uniqueness adds that check inside one cell.

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::develop::edge::{mid_rad, Pose};
use crate::develop::flat::Flat;
use crate::develop::patch::{patch, tangents, Unproved};
use crate::develop::walk::{carry, Join, Stand};
use crate::develop::DevelopFailure;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::{Result, SolidError};

const OP: &str = "develop::inverse";

/// The share of the target the carried stand may widen by. The other half is left for the
/// residual the step proves within the target, so no proved bound exceeds `target`.
const STAND_SHARE: f64 = 0.5;

/// The Newton steps taken at most (docs/definitions-and-certificates.md §7 invariant 12: a
/// root's enclosure runs a fixed count, 8).
const INVERSE_STEPS: usize = 8;

/// A flat point's preimage: the neutral surface's point at `uv` is within `bound` of a point whose
/// development is the flat point, and that point is within `reach` of `uv` in the parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preimage {
    /// The parameter point the preimage is found at.
    pub uv: [f64; 2],
    /// The proved distance on the neutral surface from the preimage's development to the flat point.
    pub bound: f64,
    /// The proved distance in parameters between `uv` and the preimage's parameters.
    pub reach: f64,
}

/// The refusal of a box or a step that is not proved, taken at the parameter point `t`.
pub(crate) fn refuse(why: Unproved, t: [f64; 2]) -> SolidError {
    let failure = match why {
        Unproved::Singular => DevelopFailure::Singular { t },
        Unproved::Focal => DevelopFailure::PastFocal { t },
        Unproved::Off => DevelopFailure::OffSurface { t },
    };
    SolidError::develop(OP, failure)
}

/// Whether the parameter box `bx` (`[u range, v range]`) lies within the knot range of the flat.
/// A box past it is not a box of the face: nothing is clipped or clamped to fit it.
fn inside(flat: &Flat, bx: [[f64; 2]; 2]) -> Result<bool> {
    let cn = flat.nurbs();
    match (
        cn.u.get(cn.p),
        cn.u.get(cn.nu),
        cn.v.get(cn.q),
        cn.v.get(cn.nv),
    ) {
        (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) => {
            Ok(u0 <= bx[0][0] && bx[0][1] <= u1 && v0 <= bx[1][0] && bx[1][1] <= v1)
        }
        _ => Err(SolidError::develop(OP, DevelopFailure::NotSpline)),
    }
}

fn radius(p: &Pose) -> f64 {
    mid_rad(p.point).1
}

fn mid3(v: V3<Ivl>) -> Vec3 {
    Vec3 {
        x: v.x.mid(),
        y: v.y.mid(),
        z: v.z.mid(),
    }
}

/// The unit vector of `v`; a zero vector is a vanishing rate, refused as singular.
fn unit3(v: Vec3, x: [f64; 2]) -> Result<Vec3> {
    let l = v.length();
    if !(l > 0.0) {
        return Err(refuse(Unproved::Singular, x));
    }
    Ok(Vec3 {
        x: v.x / l,
        y: v.y / l,
        z: v.z / l,
    })
}

/// One Newton step in doubles: the flat residual of `p` from the carried stand, pulled back to the
/// parameters by the neutral partials (the least squares step of the metric's normal equations).
fn step(flat: &Flat, depth: f64, x: [f64; 2], p: Point2, s: &Stand) -> Result<[f64; 2]> {
    let tg = tangents(flat, depth, x)?.map_err(|w| refuse(w, x))?;
    let m = [s.pose.point[0].mid(), s.pose.point[1].mid()];
    let dir = [s.pose.direction[0].mid(), s.pose.direction[1].mid()];
    let tau = unit3(mid3(s.frame.tangent), x)?;
    let nn = mid3(s.frame.normal);
    let r = [p.x - m[0], p.y - m[1]];
    let a = r[0] * dir[0] + r[1] * dir[1];
    let b = -r[0] * dir[1] + r[1] * dir[0];
    let w = nn.cross(tau);
    let g = Vec3 {
        x: a * tau.x + b * w.x,
        y: a * tau.y + b * w.y,
        z: a * tau.z + b * w.z,
    };
    let (du, dv) = (tg.du, tg.dv);
    let (duu, duv, dvv) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let det = duu * dvv - duv * duv;
    if !(det > 0.0) {
        return Err(refuse(Unproved::Singular, x));
    }
    let (bu, bv) = (du.dot(g), dv.dot(g));
    let xu = (dvv * bu - duv * bv) / det;
    let xv = (duu * bv - duv * bu) / det;
    Ok([x[0] + xu, x[1] + xv])
}

/// The preimage at `x`, proved from the development's residual `bound`: the box of half width
/// `2 bound / s0` about `x` holds the lift, so a preimage lies within `reach` of `x`. A point on
/// the domain's boundary is refused: its box leaves the knots.
fn verify(flat: &Flat, depth: f64, x: [f64; 2], bound: f64, target: f64) -> Result<Preimage> {
    let s0 = patch(flat, depth, [Ivl::from(x[0]), Ivl::from(x[1])])?
        .map_err(|w| refuse(w, x))?
        .shrink;
    let delta = (Ivl::from(2.0) * Ivl::from(bound) / Ivl::from(s0)).hi;
    let width = Ivl::new(-delta, delta);
    let far = [Ivl::from(x[0]) + width, Ivl::from(x[1]) + width];
    let within = inside(flat, [[far[0].lo, far[0].hi], [far[1].lo, far[1].hi]])?;
    if !within {
        return Err(SolidError::develop(
            OP,
            DevelopFailure::NoCertifiedInverse { bound, target },
        ));
    }
    let sb = patch(flat, depth, far)?.map_err(|w| refuse(w, x))?.shrink;
    let reach = (Ivl::from(bound) / Ivl::from(sb)).hi;
    if !(reach <= delta) {
        return Err(SolidError::develop(
            OP,
            DevelopFailure::NoCertifiedReach { reach, delta },
        ));
    }
    Ok(Preimage {
        uv: x,
        bound,
        reach,
    })
}

/// The preimage of `p` under the development pinned at `anchor`, sought from `near`, with
/// `bound <= target`. It proves that a preimage exists within `bound` of `p` and within `reach` of
/// `near` in parameters, on the sheet of `near` (as `Chart::param`'s `near_u`); it does not prove
/// that it is the only preimage in that box.
///
/// # Errors
///
/// `NotFinite` for a non-finite input or a target not positive; `NoCertifiedInverse` when no step
/// brings the flat point within `target`; `NoCertifiedReach` when the lift reaches past its box;
/// `Singular`, `PastFocal` and `OffSurface` for a patch or step that is not proved. Points on the
/// domain's boundary are refused: a `near`, a step or a verification box outside the knots is
/// refused, nothing is clipped or clamped to the knots.
pub fn preimage(
    k: &Kernel,
    flat: &Flat,
    depth: f64,
    anchor: &Stand,
    p: Point2,
    near: [f64; 2],
    target: f64,
) -> Result<Preimage> {
    if !(depth.is_finite()
        && target > 0.0
        && p.x.is_finite()
        && p.y.is_finite()
        && near.iter().all(|v| v.is_finite()))
    {
        return Err(SolidError::develop(OP, DevelopFailure::NotFinite));
    }
    if !inside(flat, [[near[0], near[0]], [near[1], near[1]]])? {
        return Err(SolidError::develop(
            OP,
            DevelopFailure::NoCertifiedInverse {
                bound: f64::INFINITY,
                target,
            },
        ));
    }
    let mut x = near;
    let r0 = radius(&anchor.pose);
    let budget = STAND_SHARE * target - r0;
    if !(budget > 0.0) {
        return Err(SolidError::develop(
            OP,
            DevelopFailure::NoCertifiedInverse { bound: r0, target },
        ));
    }
    let mut bound = f64::INFINITY;
    for _ in 0..INVERSE_STEPS {
        k.check_cancelled(OP)?;
        let s = carry(
            k,
            flat,
            depth,
            anchor,
            [x[0], x[1], 1.0],
            budget,
            Join::Connect { level: None },
        )?
        .joined()?
        .stand;
        let dx = Ivl::from(p.x) - s.pose.point[0];
        let dy = Ivl::from(p.y) - s.pose.point[1];
        bound = (Ivl::from(dx.mag()) * Ivl::from(dx.mag())
            + Ivl::from(dy.mag()) * Ivl::from(dy.mag()))
        .sqrt()
        .hi;
        if bound <= target {
            return verify(flat, depth, x, bound, target);
        }
        x = step(flat, depth, x, p, &s)?;
        if !inside(flat, [[x[0], x[0]], [x[1], x[1]]])? {
            return Err(SolidError::develop(
                OP,
                DevelopFailure::NoCertifiedInverse { bound, target },
            ));
        }
    }
    Err(SolidError::develop(
        OP,
        DevelopFailure::NoCertifiedInverse { bound, target },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::chart::Chart;
    use crate::develop::flat::certify_flat;
    use crate::develop::test_surfaces::*;
    use crate::develop::walk::walk_face;
    use crate::eval::{Curve2, Frame, Surface};
    use crate::kernel::Kernel;
    use crate::math::{det, Vec2};
    use crate::nurbs::math::gamma;
    use std::f64::consts::PI;

    const TARGET: f64 = 1e-6;
    const AL: f64 = 0.4;

    fn unit() -> [[f64; 2]; 2] {
        [[0.0, 1.0], [0.0, 1.0]]
    }

    fn line(a: [f64; 2], b: [f64; 2]) -> Curve2 {
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![a, b],
        }
    }

    fn theta(u: f64) -> f64 {
        det::atan2(
            2.0 * u * (1.0 - u) * std::f64::consts::FRAC_1_SQRT_2 + u * u,
            (1.0 - u) * (1.0 - u) + 2.0 * u * (1.0 - u) * std::f64::consts::FRAC_1_SQRT_2,
        )
    }

    fn std_frame() -> Frame {
        Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }

    /// The anchor of the walk of the rectangle (0.1, 0.9) x (0.2, 0.8) at `depth`: the parameter
    /// point (0.1, 0.2), heading +x along the parallel.
    fn anchor_at(k: &Kernel, flat: &Flat, depth: f64) -> Stand {
        let lp = vec![
            line([0.1, 0.2], [0.9, 0.2]),
            line([0.9, 0.2], [0.9, 0.8]),
            line([0.9, 0.8], [0.1, 0.8]),
            line([0.1, 0.8], [0.1, 0.2]),
        ];
        walk_face(k, flat, depth, &[lp], &Pose::at(Vec2::ZERO, 0.0), TARGET)
            .unwrap()
            .anchor
    }

    /// The closed-form flat point of the parameter point (u, v) at `depth`, in the anchor's flat
    /// frame: the chart's point, moved to the anchor and turned to its heading.
    fn flat_of(depth: f64, u: f64, v: f64) -> Point2 {
        let surface = Surface::Cone {
            frame: std_frame(),
            radius_at_origin: 1.0,
            half_angle: AL,
        };
        let c = Chart::of(&surface, depth).unwrap();
        let a = c.point([theta(0.1), 0.4]).unwrap();
        let q = c.point([theta(u), 2.0 * v]).unwrap();
        let h_a = -theta(0.1) * det::sin(AL) - PI / 2.0;
        let (dx, dy) = (q.x - a.x, q.y - a.y);
        let (s, co) = (det::sin(-h_a), det::cos(-h_a));
        Vec2::new(co * dx - s * dy, s * dx + co * dy)
    }

    /// A flat point folds back to its parameters, within the proved bound and reach.
    #[test]
    fn a_flat_point_folds_back_to_its_parameters() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        for depth in [0.0, 0.25] {
            let anchor = anchor_at(&k, &flat, depth);
            let p = flat_of(depth, 0.6, 0.7);
            let pre = preimage(&k, &flat, depth, &anchor, p, [0.2, 0.3], TARGET).unwrap();
            assert!(pre.bound <= TARGET);
            assert!(pre.reach > 0.0);
            let d = ((pre.uv[0] - 0.6) * (pre.uv[0] - 0.6) + (pre.uv[1] - 0.7) * (pre.uv[1] - 0.7))
                .sqrt();
            assert!(d <= pre.reach + gamma(64) * 8.0);
        }
    }

    /// The anchor folds back to itself, from a guess a rounding away from it.
    #[test]
    fn the_anchor_folds_back_to_itself() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        let anchor = anchor_at(&k, &flat, 0.0);
        let p = Vec2::ZERO;
        for near in [[0.1, 0.2], [f64::from_bits(0.1f64.to_bits() + 2), 0.2]] {
            let pre = preimage(&k, &flat, 0.0, &anchor, p, near, TARGET).unwrap();
            let d = ((pre.uv[0] - 0.1) * (pre.uv[0] - 0.1) + (pre.uv[1] - 0.2) * (pre.uv[1] - 0.2))
                .sqrt();
            assert!(d <= pre.reach + gamma(64));
            assert!(pre.bound <= TARGET);
        }
    }

    /// A point off the development has no certified inverse within the target.
    #[test]
    fn a_point_off_the_development_has_no_certified_inverse() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        let anchor = anchor_at(&k, &flat, 0.0);
        let err = preimage(
            &k,
            &flat,
            0.0,
            &anchor,
            Vec2::new(100.0, 0.0),
            [0.5, 0.5],
            TARGET,
        )
        .unwrap_err();
        match err.develop_failure() {
            Some(DevelopFailure::NoCertifiedInverse { bound, target }) => {
                assert!(bound > target);
                assert_eq!(*target, TARGET);
            }
            other => panic!("expected NoCertifiedInverse, got {other:?}"),
        }
    }

    /// Non-finite numbers and a target not positive are refused.
    #[test]
    fn bad_numbers_are_refused() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        let anchor = anchor_at(&k, &flat, 0.0);
        let kind = |r: Result<Preimage>| r.unwrap_err().develop_failure().copied();
        let nan = Vec2::new(f64::NAN, 0.0);
        assert!(matches!(
            kind(preimage(&k, &flat, 0.0, &anchor, nan, [0.5, 0.5], TARGET)),
            Some(DevelopFailure::NotFinite)
        ));
        assert!(matches!(
            kind(preimage(
                &k,
                &flat,
                0.0,
                &anchor,
                Vec2::ZERO,
                [f64::NAN, 0.5],
                TARGET
            )),
            Some(DevelopFailure::NotFinite)
        ));
        assert!(matches!(
            kind(preimage(
                &k,
                &flat,
                0.0,
                &anchor,
                Vec2::ZERO,
                [0.5, 0.5],
                0.0
            )),
            Some(DevelopFailure::NotFinite)
        ));
    }

    /// A flat point 5e-7 past the image of the edge u = 1 is refused: its verification box leaves
    /// the knots, so no preimage is proved on the face.
    #[test]
    fn a_flat_point_just_past_the_image_is_refused() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        let anchor = anchor_at(&k, &flat, 0.0);
        let on = flat_of(0.0, 1.0, 0.5);
        let d = flat_of(0.0, 1.0 + 1e-3, 0.5) - on;
        let past = on + d * (5e-7 / d.length());
        let err = preimage(&k, &flat, 0.0, &anchor, past, [1.0, 0.5], TARGET).unwrap_err();
        assert!(matches!(
            err.develop_failure(),
            Some(DevelopFailure::NoCertifiedInverse { .. })
        ));
    }

    /// A reach past the verification box's half width is refused with the reach and the half width
    /// in their own fields: the double cone's far box reaches 0.31 against a half width of 0.14.
    #[test]
    fn a_reach_past_its_box_is_refused_with_reach_and_half_width() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &double_cone_cover(), [[-1.0, 1.0], [-1.0, 1.0]]).unwrap();
        let err = verify(&flat, 0.0, [0.5, 0.5], 0.1, TARGET).unwrap_err();
        match err.develop_failure() {
            Some(DevelopFailure::NoCertifiedReach { reach, delta }) => assert!(reach > delta),
            other => panic!("expected NoCertifiedReach, got {other:?}"),
        }
    }

    /// A refusal of a box or a step names the parameter point it was taken at.
    #[test]
    fn a_refusal_names_its_parameter_point() {
        let e = refuse(Unproved::Singular, [0.25, 0.75]);
        assert_eq!(
            e.develop_failure(),
            Some(&DevelopFailure::Singular { t: [0.25, 0.75] })
        );
    }
}
