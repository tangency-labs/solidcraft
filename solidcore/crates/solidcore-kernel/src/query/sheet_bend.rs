//! How a part of a face bends, read at stations: its least radius, and where it turns over on
//! itself. What a T-spline sheet's notes tell beside its seams.
//!
//! Upstream: none (not in SMLib).

use crate::error::{Result, SolidError};
use crate::nurbs::knots::Side;
use crate::nurbs::srf_basic::Surface;
use crate::query::face_chart::natural_normal;

fn invalid(op: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(op, reason)
}

/// The least principal radius of `face` over its part inside `rect` (in the face's own
/// parameters), from its exact first and second derivatives
/// ([`crate::eval::normal_section::principal_curvatures`]) at `stations[0] × stations[1]` evenly
/// spaced stations of that part, its edges included: the tightest bend a thin band's report
/// gives (measured at stations, no floor). Each station is
/// read from inside the part: on a knot from the span that starts there ([`Side::Left`]), at the
/// part's upper end from the one that ends there ([`Side::Right`]).
/// `None` where the face meets `rect` in no area, or the part is flat at every station.
///
/// # Errors
/// `InvalidInput` for fewer than two stations either way; the evaluation's errors.
pub fn least_radius(
    face: &Surface,
    rect: [[f64; 2]; 2],
    stations: [usize; 2],
) -> Result<Option<f64>> {
    const OP_RADIUS: &str = "query::sheet_bend::least_radius";
    let [nu, nv] = stations;
    if nu < 2 || nv < 2 {
        return Err(invalid(OP_RADIUS, "fewer than two stations"));
    }
    let r = face.parameter_bounds();
    let [[a0, a1], [b0, b1]] = rect;
    let (u0, u1, v0, v1) = (r.ul.max(a0), r.ur.min(a1), r.vb.max(b0), r.vt.min(b1));
    if !(u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let at = |lo: f64, hi: f64, i: usize, n: usize| {
        let x = lo + (hi - lo) * (i as f64 / (n - 1) as f64);
        let side = if i + 1 == n { Side::Right } else { Side::Left };
        (if i + 1 == n { hi } else { x }, side)
    };
    let mut most = 0.0f64;
    for i in 0..nu {
        let (u, su) = at(u0, u1, i, nu);
        for j in 0..nv {
            let (v, sv) = at(v0, v1, j, nv);
            let d = face.derivs(u, v, su, sv, true, 2, 2)?;
            let get = |k: usize, l: usize| {
                d.get(k)
                    .and_then(|row| row.get(l))
                    .copied()
                    .unwrap_or(crate::math::Vec3::ZERO)
            };
            let mut p: crate::eval::Partials = [[crate::math::Vec3::ZERO;
                crate::eval::MAX_PARTIAL_ORDER + 1];
                crate::eval::MAX_PARTIAL_ORDER + 1];
            for (k, row) in p.iter_mut().enumerate().take(3) {
                for (l, x) in row.iter_mut().enumerate().take(3 - k) {
                    *x = get(k, l);
                }
            }
            if let Some([k1, k2]) = crate::eval::normal_section::principal_curvatures(&p) {
                most = most.max(k1.abs()).max(k2.abs());
            }
        }
    }
    Ok((most > 0.0).then(|| 1.0 / most))
}

/// Where `face` turns over inside `rect` (in the face's own parameters): the first of
/// `stations[0] × stations[1]` evenly spaced places of that part, its edges included, whose normal
/// points against the one a station before it (`n · n' < 0`), along either parameter. `None` where
/// no two do. A sign, with no size in it. A place with no normal (a fold's own line, a pole) is
/// passed over, its neighbours compared with each other. A fold that turns over and back between two
/// stations is not seen.
///
/// # Errors
/// `InvalidInput` for fewer than two stations either way; the evaluation's errors.
pub fn turned_over(
    face: &Surface,
    rect: [[f64; 2]; 2],
    stations: [usize; 2],
) -> Result<Option<crate::math::Vec3>> {
    const OP_OVER: &str = "query::sheet_bend::turned_over";
    let [nu, nv] = stations;
    if nu < 2 || nv < 2 {
        return Err(invalid(OP_OVER, "fewer than two stations"));
    }
    let r = face.parameter_bounds();
    let [[a0, a1], [b0, b1]] = rect;
    let (u0, u1, v0, v1) = (r.ul.max(a0), r.ur.min(a1), r.vb.max(b0), r.vt.min(b1));
    if !(u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let at = |lo: f64, hi: f64, i: usize, n: usize| {
        if i + 1 == n {
            (hi, Side::Right)
        } else {
            (lo + (hi - lo) * (i as f64 / (n - 1) as f64), Side::Left)
        }
    };
    // the last normal met on each line across, and on the line walked
    let mut below: Vec<Option<crate::math::Vec3>> = vec![None; nv];
    for i in 0..nu {
        let (u, su) = at(u0, u1, i, nu);
        let mut before: Option<crate::math::Vec3> = None;
        for (j, last) in below.iter_mut().enumerate() {
            let (v, sv) = at(v0, v1, j, nv);
            let d = face.derivs(u, v, su, sv, true, 1, 1)?;
            let get = |k: usize, l: usize| d.get(k).and_then(|row| row.get(l)).copied();
            let (Some(p), Some(du), Some(dv)) = (get(0, 0), get(1, 0), get(0, 1)) else {
                return Err(invalid(OP_OVER, "a surface with no derivatives"));
            };
            let Some(n) = natural_normal(du, dv) else {
                continue;
            };
            if [before, *last].iter().flatten().any(|m| m.dot(n) < 0.0) {
                return Ok(Some(p));
            }
            before = Some(n);
            *last = Some(n);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)]

    use super::*;
    use crate::math::Vec3;
    use crate::nurbs::math::CPoint;

    const BEZ1: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

    /// A flat sheet whose parameter runs out along x, back over itself and on again (the cubic with control
    /// points at x = 0, 3, -2, 1), swept along y: its normal is turned over where it runs back, at any
    /// size. The same with its points in order is not.
    #[test]
    fn a_sheet_that_runs_back_over_itself_is_turned_over() {
        for k in [1.0, 100.0] {
            for (xs, over) in [([0.0, 3.0, -2.0, 1.0], true), ([0.0, 0.2, 0.7, 1.0], false)] {
                let net = xs
                    .iter()
                    .map(|x| {
                        [0.0, 1.0]
                            .map(|y| CPoint::from_point(Vec3::new(x * k, y * k, 0.0)))
                            .to_vec()
                    })
                    .collect();
                let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
                let s = Surface::new(net, 3, 1, knots, BEZ1.to_vec()).unwrap();
                let found = turned_over(&s, [[0.0, 1.0], [0.0, 1.0]], [17, 3]).unwrap();
                assert_eq!(found.is_some(), over, "size {k}, {xs:?}: {found:?}");
            }
        }
    }

    /// A strip of two quadratic spans across, tangent at the knot u = 1/2: control heights 0, 0, 0, 1, so
    /// the first span is flat (its three control points are) and the second is not, its second
    /// derivative at the knot included. Read over the flat span alone the strip has no bend, its last
    /// stations on the knot read from the span that ends there; over the curved one it has.
    #[test]
    fn a_part_that_ends_on_a_knot_is_read_from_inside_it() {
        let net = [[0.0, 0.0], [0.25, 0.0], [0.75, 0.0], [1.0, 1.0]]
            .iter()
            .map(|&[x, z]| {
                [0.0, 1.0]
                    .map(|y| CPoint::from_point(Vec3::new(x, y, z)))
                    .to_vec()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let s = Surface::new(net, 2, 1, knots, BEZ1.to_vec()).unwrap();
        let over = |u: [f64; 2]| least_radius(&s, [u, [0.0, 1.0]], [5, 3]).unwrap();
        assert_eq!(over([0.0, 0.5]), None, "the flat span");
        assert!(over([0.5, 1.0]).is_some_and(|r| r > 0.0), "the curved span");
    }
}
