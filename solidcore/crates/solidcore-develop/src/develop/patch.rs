//! A developed patch of a certified-flat surface: the bounds of the neutral surface over a parameter box.
//!
//! The neutral surface is the flat's B-spline offset by `depth` along its normal. Over a box it
//! has a proved stretch (`|D w| <= stretch |w|`), shrink (`|D w| >= shrink |w|`) and bend (normal
//! curvature at most `bend`), from the first form's eigenvalues and the shape operator's (do
//! Carmo §3-2, §3-3). The box's cells are the flat's certified cells only.
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §3-2, §3-3
//! (the shape operator, Weingarten's equations); H. Pottmann and J. Wallner, *Computational Line
//! Geometry* (2001), §6.1 (parallel surfaces); R. E. Moore, *Interval Analysis* (1966), for the
//! enclosures.
//!
//! | Rust                  | Upstream |
//! |-----------------------|----------|
//! | [`Patch`]             | (none)   |
//! | [`Unproved`]          | (none)   |
//! | [`patch`]             | (none)   |
//! | [`tangents`]          | (none)   |
//!
//! Refusals: a box that is not proved (`Unproved`) is returned as `Ok(Err(_))`; the reading
//! errors of the flat's B-spline are returned as they are.
//!
//! Deviations: no upstream counterpart. No recursion. The knot spans a box needs are the
//! flat's knot spans of its B-spline, at most the knot count of each direction.

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::blend::fillet_section::certificate::nurbs_partials_over_piece;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::develop::edge::{cross, dot, vdiv};
use crate::develop::flat::Flat;
use crate::math::Vec3;
use crate::Result;

/// Bounds over a parameter box of the neutral surface `S + depth n` and its parameters:
/// `|D(w)| <= stretch |w|` and `|D(w)| >= shrink |w|` for its differential `D`, and no normal
/// curvature above `bend`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Patch {
    /// The largest stretch of the differential over the box.
    pub stretch: f64,
    /// The least shrink of the differential over the box.
    pub shrink: f64,
    /// The largest magnitude of the normal curvature over the box.
    pub bend: f64,
}

/// Why a box has no bounds: the normal is not proved non-zero, the depth is not proved short of
/// the centres of curvature, or the box is not inside the certified cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unproved {
    /// The normal `S_u x S_v` is not proved non-zero.
    Singular,
    /// The depth is not proved short of a centre of curvature.
    Focal,
    /// The box is not inside the certified cells (or not inside the knots).
    Off,
}

/// The neutral surface's partials and the unit normal at a point, in doubles (a solver's step, no proof).
pub(crate) struct Tangents {
    /// The neutral surface's `d/du`.
    pub du: Vec3,
    /// The neutral surface's `d/dv`.
    pub dv: Vec3,
    /// The unit normal (read by the tests of the Weingarten step).
    #[cfg(test)]
    pub normal: Vec3,
}

/// One knot span of a direction with the part of a box in it.
type Part = (usize, [f64; 2]);

/// The knot spans of one direction a box needs, each with the part of the box in it, as
/// alternatives: one, the spans the box overlaps inside; or, for a box that is a single knot,
/// each span that knot bounds on its own (either closed span holds it), the lowest first. A span
/// the box only touches at its end is not needed. `None` for a box not inside the knots.
fn parts_of(knots: &[f64], p: usize, n: usize, b: Ivl) -> Option<Vec<Vec<Part>>> {
    let (Some(&first), Some(&last)) = (knots.get(p), knots.get(n)) else {
        return None;
    };
    let (lo, hi) = (b.lo, b.hi);
    if !(first <= lo && lo <= hi && hi <= last) {
        return None;
    }
    let span = |k: usize| match (knots.get(k), knots.get(k + 1)) {
        (Some(&a), Some(&c)) if a < c => Some((k, [a.max(lo), c.min(hi)], a, c)),
        _ => None,
    };
    let inside: Vec<Part> = (p..n)
        .filter_map(span)
        .filter(|&(_, _, a, c)| a < hi && lo < c)
        .map(|(k, part, _, _)| (k, part))
        .collect();
    if !inside.is_empty() {
        return Some(vec![inside]);
    }
    let bounded: Vec<Vec<Part>> = (p..n)
        .filter_map(span)
        .filter(|&(_, _, a, c)| a <= lo && hi <= c)
        .map(|(k, part, _, _)| vec![(k, part)])
        .collect();
    (!bounded.is_empty()).then_some(bounded)
}

/// The parts of the box `bx` in each direction whose cells are all certified: the first such
/// choice among [`parts_of`]'s alternatives; `None` when no choice is.
fn certified_parts(flat: &Flat, bx: [Ivl; 2]) -> Option<(Vec<Part>, Vec<Part>)> {
    let cn = flat.nurbs();
    let [u, v] = flat.range();
    let us = parts_of(u, cn.p, cn.nu, bx[0])?;
    let vs = parts_of(v, cn.q, cn.nv, bx[1])?;
    us.iter()
        .flat_map(|u| vs.iter().map(move |v| (u, v)))
        .find(|(u, v)| {
            u.iter()
                .all(|&(ku, _)| v.iter().all(|&(kv, _)| flat.covers([ku, kv])))
        })
        .map(|(u, v)| (u.clone(), v.clone()))
}

/// The bounds of one cell's piece from its partials of order 2.
fn cell_patch(
    pd: &crate::blend::fillet_section::station::Partials<Ivl>,
    depth: f64,
) -> core::result::Result<Patch, Unproved> {
    let su = pd.at(1, 0);
    let sv = pd.at(0, 1);
    let (suu, suv, svv) = (pd.at(2, 0), pd.at(1, 1), pd.at(0, 2));
    let e = dot(su, su);
    let f = dot(su, sv);
    let g = dot(sv, sv);
    let nv = cross(su, sv);
    let w2 = dot(nv, nv);
    if !(w2.lo > 0.0) {
        return Err(Unproved::Singular);
    }
    let nh = vdiv(nv, w2.sqrt());
    let l = dot(suu, nh);
    let m = dot(suv, nh);
    let n = dot(svv, nh);
    let two = Ivl::from(2.0);
    let kappa = (e * n - two * f * m + g * l) / w2;
    let focus = Ivl::from(1.0) - Ivl::from(depth) * kappa;
    if !(focus.lo > 0.0) {
        return Err(Unproved::Focal);
    }
    let diff = e - g;
    let lmax = (e + g + (diff * diff + Ivl::from(4.0) * f * f).sqrt()) / two;
    let lmin = w2 / lmax;
    let stretch = (lmax.sqrt() * Ivl::from(focus.hi.max(1.0))).hi;
    let shrink = (lmin.sqrt() * Ivl::from(focus.lo.min(1.0))).lo;
    let bend = (kappa / focus).mag();
    if !(stretch.is_finite() && bend.is_finite() && shrink.is_finite() && shrink > 0.0) {
        return Err(Unproved::Singular);
    }
    Ok(Patch {
        stretch,
        shrink,
        bend,
    })
}

/// The bounds of the neutral surface of `flat` at `depth` over the parameter box `bx`, taken over
/// the cells the box needs ([`parts_of`]); a box not inside the knots, or needing a cell that is
/// not certified, is `Off`.
///
/// # Errors
///
/// The B-spline reading errors of the certificate; `Ok(Err(_))` names an unproved box.
pub(crate) fn patch(
    flat: &Flat,
    depth: f64,
    bx: [Ivl; 2],
) -> Result<core::result::Result<Patch, Unproved>> {
    let cn = flat.nurbs();
    let Some((us, vs)) = certified_parts(flat, bx) else {
        return Ok(Err(Unproved::Off));
    };
    let mut acc: Option<Patch> = None;
    for &(ku, [ua, ub]) in &us {
        for &(kv, [va, vb]) in &vs {
            let pd = nurbs_partials_over_piece(cn, ku, kv, ua, ub, va, vb, 2)?;
            let cell = match cell_patch(&pd, depth) {
                Ok(p) => p,
                Err(why) => return Ok(Err(why)),
            };
            acc = Some(match acc {
                None => cell,
                Some(a) => Patch {
                    stretch: a.stretch.max(cell.stretch),
                    shrink: a.shrink.min(cell.shrink),
                    bend: a.bend.max(cell.bend),
                },
            });
        }
    }
    Ok(acc.ok_or(Unproved::Off))
}

/// The neutral surface's `d/du`, `d/dv` and unit normal at `uv`, in doubles, from the first
/// touched cell (the middles of the enclosures; no proof).
pub(crate) fn tangents(
    flat: &Flat,
    depth: f64,
    uv: [f64; 2],
) -> Result<core::result::Result<Tangents, Unproved>> {
    let cn = flat.nurbs();
    let Some((us, vs)) = certified_parts(flat, [Ivl::from(uv[0]), Ivl::from(uv[1])]) else {
        return Ok(Err(Unproved::Off));
    };
    let (Some(&(ku, [ua, ub])), Some(&(kv, [va, vb]))) = (us.first(), vs.first()) else {
        return Ok(Err(Unproved::Off));
    };
    let pd = nurbs_partials_over_piece(cn, ku, kv, ua, ub, va, vb, 2)?;
    let (su_i, sv_i) = (pd.at(1, 0), pd.at(0, 1));
    let nv = cross(su_i, sv_i);
    let w2 = dot(nv, nv);
    if !(w2.lo > 0.0) {
        return Ok(Err(Unproved::Singular));
    }
    let nh = vdiv(nv, w2.sqrt());
    let mid = |v: V3<Ivl>| Vec3 {
        x: v.x.mid(),
        y: v.y.mid(),
        z: v.z.mid(),
    };
    let (su, sv) = (mid(su_i), mid(sv_i));
    let (suu, suv, svv) = (mid(pd.at(2, 0)), mid(pd.at(1, 1)), mid(pd.at(0, 2)));
    let normal = mid(nh);
    let e = su.dot(su);
    let f = su.dot(sv);
    let g = sv.dot(sv);
    let l = suu.dot(normal);
    let m = suv.dot(normal);
    let n = svv.dot(normal);
    let d = e * g - f * f;
    if !(d > 0.0) {
        return Ok(Err(Unproved::Singular));
    }
    let nu = comb((f * m - g * l) / d, su, (f * l - e * m) / d, sv);
    let nvec = comb((f * n - g * m) / d, su, (f * m - e * n) / d, sv);
    Ok(Ok(Tangents {
        du: comb(1.0, su, depth, nu),
        dv: comb(1.0, sv, depth, nvec),
        #[cfg(test)]
        normal,
    }))
}

/// `a p + b q`, componentwise.
fn comb(a: f64, p: Vec3, b: f64, q: Vec3) -> Vec3 {
    Vec3 {
        x: a * p.x + b * q.x,
        y: a * p.y + b * q.y,
        z: a * p.z + b * q.z,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::flat::certify_flat;
    use crate::develop::test_surfaces::*;
    use crate::kernel::Kernel;
    use crate::math::det;
    use crate::nurbs::math::gamma;
    use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};

    const TIGHT: f64 = 1e-9;
    const AL: f64 = 0.4;

    fn unit() -> [[f64; 2]; 2] {
        [[0.0, 1.0], [0.0, 1.0]]
    }

    fn point_box(u: f64, v: f64) -> [Ivl; 2] {
        [Ivl::from(u), Ivl::from(v)]
    }

    /// A cone's patch at (0.5, 0.5) is its closed form: `|S_u| = r q`, `|S_v| = 2 / cos AL` and
    /// `kappa = -cos AL / r`, with `r = 1 + tan AL` and `q = 4 (sqrt 2 - 1)`.
    #[test]
    fn a_cones_patch_at_a_point_is_its_closed_form() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        let r = 1.0 + det::tan(AL);
        let q = 4.0 * (SQRT_2 - 1.0);
        let c = det::cos(AL);
        let p = patch(&flat, 0.0, point_box(0.5, 0.5)).unwrap().unwrap();
        let g = gamma(64);
        assert!(p.stretch >= r * q * (1.0 - g) && p.stretch <= r * q * (1.0 + TIGHT));
        assert!(p.shrink >= 2.0 / c * (1.0 - TIGHT) && p.shrink <= 2.0 / c * (1.0 + g));
        assert!(p.bend >= c / r * (1.0 - g) && p.bend <= c / r * (1.0 + TIGHT));
        let rd = r + 0.25 * c;
        let p = patch(&flat, 0.25, point_box(0.5, 0.5)).unwrap().unwrap();
        assert!(p.stretch >= rd * q * (1.0 - g) && p.stretch <= rd * q * (1.0 + TIGHT));
        assert!(p.shrink >= 2.0 / c * (1.0 - TIGHT) && p.shrink <= 2.0 / c * (1.0 + g));
        assert!(p.bend >= c / rd * (1.0 - g) && p.bend <= c / rd * (1.0 + TIGHT));
    }

    /// A wider box is never tighter, and holds the closed forms' extremes over it.
    #[test]
    fn a_wider_box_is_never_tighter() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        let point = patch(&flat, 0.0, point_box(0.5, 0.5)).unwrap().unwrap();
        let wide = patch(&flat, 0.0, [Ivl::new(0.4, 0.6), Ivl::new(0.4, 0.6)])
            .unwrap()
            .unwrap();
        assert!(wide.stretch >= point.stretch);
        assert!(wide.shrink <= point.shrink);
        assert!(wide.bend >= point.bend);
        let q = 4.0 * (SQRT_2 - 1.0);
        let c = det::cos(AL);
        let g = gamma(64);
        assert!(wide.stretch >= (1.0 + 1.2 * det::tan(AL)) * q * (1.0 - g));
        assert!(wide.shrink <= 2.0 / c * (1.0 + g));
        assert!(wide.bend >= c / (1.0 + 0.8 * det::tan(AL)) * (1.0 - g));
    }

    /// A box across a knot line takes both cells, and the cone's curvature is the same on both.
    #[test]
    fn a_box_across_a_knot_line_takes_both_cells() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &half_cone(), [[0.0, 2.0], [0.0, 1.0]]).unwrap();
        let p = patch(&flat, 0.0, [Ivl::new(0.9, 1.1), Ivl::from(0.5)])
            .unwrap()
            .unwrap();
        let r = 1.0 + det::tan(AL);
        assert!(p.bend >= det::cos(AL) / r * (1.0 - gamma(64)));
    }

    /// What is not proved is named: a focal depth, a singular point, a box off the cells.
    #[test]
    fn what_is_not_proved_is_named() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        assert_eq!(
            patch(&flat, -5.0, point_box(0.5, 0.5)).unwrap(),
            Err(Unproved::Focal)
        );
        assert_eq!(
            patch(&flat, 0.0, [Ivl::new(1.5, 1.6), Ivl::from(0.5)]).unwrap(),
            Err(Unproved::Off)
        );
        let cover = certify_flat(&k, &double_cone_cover(), [[-1.0, 1.0], [-1.0, 1.0]]).unwrap();
        assert_eq!(
            patch(&cover, 0.0, point_box(0.0, 0.0)).unwrap(),
            Err(Unproved::Singular)
        );
    }

    /// The neutral partials at (0.5, 0.5) at depth 0.25 follow Weingarten's equations.
    #[test]
    fn the_neutral_partials_follow_weingarten() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        let t = tangents(&flat, 0.25, [0.5, 0.5]).unwrap().unwrap();
        let r = 1.0 + det::tan(AL);
        let rd = r + 0.25 * det::cos(AL);
        let q = 4.0 * (SQRT_2 - 1.0);
        let c = det::cos(AL);
        let s = det::sin(AL);
        let g = gamma(64) * 8.0;
        let near = |x: f64, e: f64| (x - e).abs() <= g * e.abs().max(1.0);
        assert!(near(t.du.length(), rd * q));
        assert!(near(t.dv.length(), 2.0 / c));
        assert!(t.du.dot(t.dv).abs() <= g);
        let n = [c * FRAC_1_SQRT_2, c * FRAC_1_SQRT_2, -s];
        assert!(near(t.normal.x, n[0]) && near(t.normal.y, n[1]) && near(t.normal.z, n[2]));
    }

    /// A box reaching past the knots is not certified by its part inside them.
    #[test]
    fn a_box_past_the_knots_is_off() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &right_cone(), unit()).unwrap();
        assert_eq!(
            patch(&flat, 0.0, [Ivl::new(0.9, 1.1), Ivl::from(0.5)]).unwrap(),
            Err(Unproved::Off)
        );
    }

    /// A box on a certified cell's closed boundary needs no cell it only touches there.
    #[test]
    fn a_box_on_a_certified_cells_boundary_is_proved() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &half_cone(), [[1.0, 2.0], [0.0, 1.0]]).unwrap();
        assert!(patch(&flat, 0.0, point_box(1.0, 0.5)).unwrap().is_ok());
        let edge = patch(&flat, 0.0, [Ivl::new(1.0, 1.1), Ivl::from(0.5)]).unwrap();
        assert!(edge.is_ok(), "{edge:?}");
        assert_eq!(
            patch(&flat, 0.0, [Ivl::new(0.9, 1.1), Ivl::from(0.5)]).unwrap(),
            Err(Unproved::Off)
        );
    }
}
