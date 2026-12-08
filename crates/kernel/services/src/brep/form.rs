//! The NURBS forms of the record's analytic curves and surfaces: kernel-api's
//! [`forms`](solidcraft_kernel_api::forms) (the maths is `cad-geom`'s), re-exported here under
//! their old path, and a face's parameter box over its boundary ([`extent`]), which needs the
//! record's evaluators ([`super::eval`]) and so stays with them.

pub use solidcraft_kernel_api::forms::*;

use super::{Curve, Surface};

/// Points per edge along a loop taken for a face's extent.
const EXTENT_POINTS: usize = 32;

/// The largest value of `f` on `[a, b]`, where it rises to one peak and falls (golden section, to
/// rounding; the ends count).
fn golden_max(f: &dyn Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    const R: f64 = 0.618_033_988_749_894_8;
    let (mut a, mut b) = (a, b);
    let best = f(a).max(f(b));
    let (mut c, mut d) = (b - R * (b - a), a + R * (b - a));
    let (mut fc, mut fd) = (f(c), f(d));
    while b - a > 1e-15 * (1.0 + a.abs().max(b.abs())) {
        if fc >= fd {
            b = d;
            d = c;
            fd = fc;
            c = b - R * (b - a);
            fc = f(c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + R * (b - a);
            fd = f(d);
        }
    }
    best.max(fc).max(fd)
}

/// The parameter box of a face on `label` over its boundary: each loop's points (`loops`, in
/// order along each loop) projected onto the label, a periodic parameter unwrapped from one point
/// to the next, and each loop after the first a whole number of periods along where that keeps
/// the box smallest. What the face's NURBS form ([`surface`]) is built over; no pcurve is
/// involved.
pub fn extent(label: &Surface, loops: &[Vec<(&Curve, [f64; 2], bool)>]) -> Option<[[f64; 2]; 2]> {
    let eval = super::eval::SurfaceEval::new(label).ok()?;
    let period = eval.domain().period;
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for l in loops {
        // A loop is unwrapped from its own first point, so it can come out whole periods away
        // from the loops before it (a hole beside the seam projects to the seam's other side),
        // and a box over both is more than a turn wide.
        let (mut l_lo, mut l_hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut prev: Option<[f64; 2]> = None;
        // The loop's bounds in each direction, each with the number of poles the loop had passed
        // through when it got there; and the first and last points off a pole.
        let mut bounds: Vec<(usize, usize, f64)> = Vec::new();
        let (mut crossings, mut on_pole) = (0usize, false);
        let mut first: Option<[f64; 2]> = None;
        for (c, [t0, t1], forward) in l {
            let curve = super::eval::CurveEval::new(c).ok()?;
            // The point at `t` on the label, a periodic parameter unwrapped next to `near`.
            let at = |t: f64, near: Option<[f64; 2]>| -> Option<[f64; 2]> {
                let mut q = eval.project(curve.point(t)?, near, f64::INFINITY)?;
                if let Some(p) = near {
                    for d in 0..2 {
                        if let Some(Some(per)) = period.get(d) {
                            q[d] += ((p[d] - q[d]) / per).round() * per;
                        }
                    }
                }
                Some(q)
            };
            let mut samples: Vec<(f64, [f64; 2], [bool; 2], usize)> = Vec::with_capacity(EXTENT_POINTS + 1);
            for k in 0..=EXTENT_POINTS {
                let f = k as f64 / EXTENT_POINTS as f64;
                let t = if *forward { t0 * (1.0 - f) + t1 * f } else { t1 * (1.0 - f) + t0 * f };
                let q = at(t, prev)?;
                // At a pole the collapsed parameter is anything: it bounds nothing.
                let pole = eval.pole(q);
                if pole.iter().any(|p| *p) {
                    on_pole = first.is_some();
                } else {
                    if on_pole {
                        crossings += 1;
                        on_pole = false;
                    }
                    first = first.or(Some(q));
                    prev = Some(q);
                }
                for (d, x) in q.iter().enumerate() {
                    if !pole.get(d).copied().unwrap_or(false) {
                        bounds.push((crossings, d, *x));
                    }
                }
                samples.push((t, q, pole, crossings));
            }
            // A sample is a point of the boundary, not its extreme: each sample higher (or lower)
            // than its neighbours brackets an extreme of the edge, which is found there.
            for k in 0..samples.len() {
                let (_, q, pole, passed) = samples[k];
                let (a, b) = (samples[k.saturating_sub(1)].0, samples[(k + 1).min(samples.len() - 1)].0);
                for d in 0..2 {
                    // Next to a pole the parameter it collapses is no function of the point: a
                    // meridian's angle there is rounding, not an extreme.
                    let near_pole = |j: Option<usize>| j.and_then(|j| samples.get(j)).is_some_and(|s| s.2[d]);
                    if pole[d] || near_pole(k.checked_sub(1)) || near_pole(Some(k + 1)) {
                        continue;
                    }
                    let side = |j: usize| samples.get(j).map(|s| s.1[d]);
                    let (before, after) = (if k > 0 { side(k - 1) } else { None }, side(k + 1));
                    for sign in [1.0, -1.0] {
                        // Not lower than either neighbour and higher than one (a level run, a
                        // seam's constant angle, has no extreme between its samples).
                        let higher = |x: Option<f64>| x.is_none_or(|x| sign * q[d] >= sign * x);
                        let above = |x: Option<f64>| x.is_some_and(|x| sign * q[d] > sign * x);
                        if !(higher(before) && higher(after) && (above(before) || above(after))) {
                            continue;
                        }
                        let f = |t: f64| at(t, Some(q)).map_or(f64::NEG_INFINITY, |p| sign * p[d]);
                        let x = sign * golden_max(&f, a.min(b), a.max(b));
                        bounds.push((passed, d, x));
                    }
                }
            }
        }
        // Through a pole the loop goes on from anywhere round the periodic direction it
        // collapses, so continuing from the point before it is no measure of where: a loop
        // through a pole closes in (u, v), the pole taking up its turn (a hemisphere bounded by its
        // rim and its seam, down the seam to the pole and up it on the other side). Past the
        // first pole, the loop is moved the whole periods that close it.
        let last = prev;
        for d in 0..2 {
            let shift = match (period.get(d), first, last) {
                (Some(Some(per)), Some(f), Some(e)) if crossings > 0 => -((e[d] - f[d]) / per).round() * per,
                _ => 0.0,
            };
            for &(passed, dd, x) in &bounds {
                if dd == d {
                    let x = if passed > 0 { x + shift } else { x };
                    l_lo[d] = l_lo[d].min(x);
                    l_hi[d] = l_hi[d].max(x);
                }
            }
        }
        for d in 0..2 {
            if !(l_lo[d] <= l_hi[d]) {
                continue;
            }
            let shift = match period.get(d) {
                Some(Some(per)) if lo[d] <= hi[d] => {
                    // The whole periods around the ones that bring the loop's middle to the box's,
                    // the one giving the smallest box.
                    let k = ((lo[d] + hi[d] - l_lo[d] - l_hi[d]) / (2.0 * per)).round();
                    let span = |k: f64| hi[d].max(l_hi[d] + k * per) - lo[d].min(l_lo[d] + k * per);
                    [k, k - 1.0, k + 1.0].into_iter().min_by(|a, b| span(*a).total_cmp(&span(*b))).unwrap_or(k) * per
                }
                _ => 0.0,
            };
            lo[d] = lo[d].min(l_lo[d] + shift);
            hi[d] = hi[d].max(l_hi[d] + shift);
        }
    }
    // At most one turn round a periodic direction; a boundary that never goes round it (a face
    // bounded by its seam alone) covers the whole turn from there.
    for d in 0..2 {
        if let Some(Some(per)) = period.get(d) {
            hi[d] = if hi[d] - lo[d] <= 1e-9 * per { lo[d] + per } else { hi[d].min(lo[d] + per) };
        }
    }
    (lo[0] < hi[0] && lo[1] < hi[1]).then_some([[lo[0], hi[0]], [lo[1], hi[1]]])
}

/// The forms (`cad_geom::forms`) and a face's analytic surface (`cad_geom::surf`) run on
/// `cad-geom`'s vector maths; these pin it bit for bit to the application maths' `Vec3Geom` they
/// were written on, so every form and surface is the one built before the move.
#[cfg(test)]
mod tests {
    use cad_values::Vec3;
    use solidcraft_math::prelude::*;

    fn vectors() -> Vec<Vec3> {
        let xs = [0.0, -0.0, 1.0, -1.0, 0.1, 1e-12, 3e-10, 1e-9, 7.25, -1e154, 1e200, f64::MIN_POSITIVE, f64::INFINITY, f64::NAN];
        let mut out = Vec::new();
        for &x in &xs {
            for &y in &[0.0, 0.3, -2.5, 1e-11, 1e155] {
                for &z in &[0.0, 1.0, -0.7, 4e-10] {
                    out.push(Vec3::new(x, y, z));
                    out.push(Vec3::new(z, x, y));
                }
            }
        }
        out
    }

    fn bits(v: Vec3) -> [u64; 3] {
        [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
    }

    fn same(a: f64, b: f64) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    #[test]
    fn forms_vector_maths_is_the_application_maths() {
        let vs = vectors();
        for &a in &vs {
            assert!(same(cad_geom::vector::length(a.into()), a.len()), "len {a:?}");
            let ours = cad_geom::UnitVec3::new(a).map(cad_geom::UnitVec3::vec);
            match (ours, a.normalized()) {
                (Some(o), Some(m)) => assert!(bits(o) == bits(m) || o.x.is_nan(), "normalized {a:?}"),
                (o, m) => assert_eq!(o.is_some(), m.is_some(), "normalized {a:?}"),
            }
            for &b in vs.iter().step_by(7) {
                assert!(same(cad_geom::vector::dot(a.into(), b.into()), a.dot(b)), "dot {a:?} {b:?}");
                assert!(same(cad_geom::vector::length((a - b).into()), a.dist(b)), "dist {a:?} {b:?}");
                let (o, m) = (Vec3::from(cad_geom::vector::cross(a.into(), b.into())), a.cross(b));
                assert!([(o.x, m.x), (o.y, m.y), (o.z, m.z)].iter().all(|&(p, q)| same(p, q)), "cross {a:?} {b:?}");
            }
        }
    }
}
