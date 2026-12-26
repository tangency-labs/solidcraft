//! A bounded probe for a reachable resolution refusal, not an SSI solver.
//! The score only chooses which child to check. Every followed edge is an
//! actual edge of the reference subdivision tree, with its unmodified pieces.

use super::{subdivision, Ctx};
use crate::patches::piece::{boxes_apart, cross, loop_free, norm, pieces_apart, scale, sub, Piece};
use crate::patches::small::{newton_step, System};
#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    static ENABLE: Cell<bool> = const { Cell::new(true) };
    static COUNTS: Cell<[usize; 9]> = const { Cell::new([0; 9]) };
    static TEST_MODE: Cell<u8> = const { Cell::new(0) };
}

#[cfg(test)]
pub(super) fn test_enabled() -> bool {
    ENABLE.get()
}

#[cfg(test)]
pub(super) fn count(i: usize) {
    COUNTS.with(|c| {
        let mut k = c.get();
        if let Some(v) = k.get_mut(i) {
            *v += 1;
        }
        c.set(k);
    });
}

#[cfg(test)]
pub(super) fn test_mode() -> u8 {
    TEST_MODE.get()
}

const DEPTH: usize = 96;

fn in_bicubic_scope(p: &Piece) -> bool {
    let Some(&[_, _, _, w]) = p.c.first() else {
        return false;
    };
    // The witness follows the original weighted halves, never a normalized net.
    p.du == 3
        && p.dv == 3
        && p.c.len() == 16
        && (w == 1.0 || (w == 2.0 && p.is_exact_from_patch()))
        && p.c
            .iter()
            .all(|h| h[3] == w && h.iter().all(|x| x.is_finite()))
        && [p.u0, p.u1, p.v0, p.v1].iter().all(|x| x.is_finite())
        && p.u0 < p.u1
        && p.v0 < p.v1
}

// Same decisions and operand order as the actual no-field reference traversal.
// The probe cap is a false-negative only; a proved terminal has no point attached.
fn next_pair<'a>(a: &'a Piece, b: &'a Piece, ctx: &Ctx) -> Choice<'a> {
    if pieces_apart(a, b, ctx.pad) || loop_free(a, b) {
        return Choice::Pruned;
    }
    let Some((split_a, dir)) = subdivision(a, b, ctx.resolution) else {
        return Choice::ResolutionStop;
    };
    let p = if split_a { a } else { b };
    let [lo, hi] = p.halves(dir);
    if split_a {
        Choice::Split([(lo, b), (hi, b)], dir)
    } else {
        Choice::Split([(a, lo), (a, hi)], 2 + dir)
    }
}

enum Choice<'a> {
    Pruned,
    ResolutionStop,
    Split([(&'a Piece, &'a Piece); 2], usize),
}

fn seed_in_domain(q: [f64; 4], a: &Piece, b: &Piece) -> [f64; 4] {
    [
        (1.0 - q[0]) * a.u0 + q[0] * a.u1,
        (1.0 - q[1]) * a.v0 + q[1] * a.v1,
        (1.0 - q[2]) * b.u0 + q[2] * b.u1,
        (1.0 - q[3]) * b.v0 + q[3] * b.v1,
    ]
}

fn follows<'p>(mut a: &'p Piece, mut b: &'p Piece, ctx: &Ctx, q: [f64; 4]) -> bool {
    for _ in 0..DEPTH {
        #[cfg(test)]
        count(3);
        match next_pair(a, b, ctx) {
            Choice::Pruned => return false,
            Choice::ResolutionStop => return true,
            Choice::Split([low, high], axis) => {
                let split = match axis {
                    0 => low.0.u1,
                    1 => low.0.v1,
                    2 => low.1.u1,
                    _ => low.1.v1,
                };
                (a, b) = if q.get(axis).is_some_and(|&x| x >= split) {
                    high
                } else {
                    low
                };
            }
        }
    }
    false
}

// The seed is ONLY a choice of a reachable child. Residual size or failure
// is never an enclosure, a proof of incidence, or permission to return.
fn residual(a: &Piece, b: &Piece, size: f64, [s, t, u, v]: [f64; 4]) -> Option<[f64; 6]> {
    let (x, y) = (a.evaluate(s, t), b.evaluate(u, v));
    let (n1, n2) = (cross(x.ds, x.dt), cross(y.ds, y.dt));
    let (d1, d2) = (norm(n1), norm(n2));
    if !(d1 > 0.0 && d1.is_finite() && d2 > 0.0 && d2.is_finite()) {
        return None;
    }
    let [x, y, z] = scale(sub(x.point, y.point), 1.0 / size);
    let [r, s, t] = scale(cross(scale(n1, 1.0 / d1), scale(n2, 1.0 / d2)), 0.2);
    let out = [x, y, z, r, s, t];
    out.iter().all(|x| x.is_finite()).then_some(out)
}

fn square(x: &[f64], y: &[f64]) -> f64 {
    x.iter().zip(y).map(|(x, y)| x * y).sum()
}

fn polish(a: &Piece, b: &Piece, size: f64, mut q: [f64; 4]) -> Option<[f64; 4]> {
    const H: f64 = 1.0 / 32768.0;
    let mut r = residual(a, b, size, q)?;
    let mut cost = square(&r, &r);
    let mut damping = 1e-7;
    for _ in 0..24 {
        if cost < 1e-26 {
            break;
        }
        let mut j = [[0.0; 6]; 4];
        for (k, row) in j.iter_mut().enumerate() {
            let mut qt = q;
            *qt.get_mut(k)? += H;
            let high = residual(a, b, size, qt)?;
            *qt.get_mut(k)? -= 2.0 * H;
            let low = residual(a, b, size, qt)?;
            for ((slot, h), l) in row.iter_mut().zip(high).zip(low) {
                *slot = (h - l) / (2.0 * H);
            }
        }
        let mut sys = System::new(4, 4);
        for (i, ((row, rv), gi)) in sys.j.iter_mut().zip(&mut sys.r).zip(&j).enumerate() {
            for (k, (a, gk)) in row.iter_mut().zip(&j).enumerate() {
                *a = square(gi, gk) + if i == k { damping } else { 0.0 };
            }
            *rv = -square(gi, &r);
        }
        let dq = newton_step(&sys, |_| true)?;
        let factor = dq.iter().map(|x| 4.0 * x.abs()).fold(1.0_f64, f64::max);
        let mut q_next = q;
        for (x, d) in q_next.iter_mut().zip(dq) {
            *x = (*x + d / factor).clamp(0.0, 1.0);
        }
        let r_next = residual(a, b, size, q_next)?;
        let cost_next = square(&r_next, &r_next);
        if cost_next < cost {
            q = q_next;
            r = r_next;
            cost = cost_next;
            damping *= 0.125;
        } else {
            damping *= 8.0;
        }
    }
    (cost < 1e-12).then_some(q)
}

pub(super) fn witness(a: &Piece, b: &Piece, ctx: &Ctx) -> bool {
    #[cfg(test)]
    count(0);
    let in_scope = in_bicubic_scope(a)
        && in_bicubic_scope(b)
        && ctx.pad.is_finite()
        && ctx.pad >= 0.0
        && ctx.resolution.is_finite()
        && ctx.resolution > 0.0;
    if !in_scope || boxes_apart(a.bounds(), b.bounds(), ctx.pad) {
        return false;
    }
    #[cfg(test)]
    count(1);
    match next_pair(a, b, ctx) {
        Choice::Pruned => {
            #[cfg(test)]
            count(2);
            return false;
        }
        Choice::ResolutionStop => {
            #[cfg(test)]
            count(5);
            return true;
        }
        Choice::Split(..) => {}
    }
    if follows(a, b, ctx, seed_in_domain([0.5; 4], a, b)) {
        #[cfg(test)]
        count(5);
        return true;
    }
    let size = a.size().max(b.size());
    if !(size.is_finite() && size > 0.0) {
        #[cfg(test)]
        count(8);
        return false;
    }
    for q in [[0.5; 4], [0.5, 0.125, 0.5, 0.125], [0.5, 0.875, 0.5, 0.875]] {
        #[cfg(test)]
        count(4);
        if polish(a, b, size, q).is_some_and(|seed| follows(a, b, ctx, seed_in_domain(seed, a, b)))
        {
            #[cfg(test)]
            count(5);
            return true;
        }
    }
    #[cfg(test)]
    count(8);
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patches::intersect::{intersect_bodies, Options};
    use crate::patches::patch::Patch;
    use crate::patches::Error;

    // Two cubic graphs with the same (s,t) coordinates and a squared
    // separation in s. The cubic degree elevation of the quadratic uses
    // the exact dyadic numerators [3,-1,-1,3]/256.
    fn graph(lift: bool) -> Patch {
        let mut poles = Vec::new();
        for (i, z) in [3.0, -1.0, -1.0, 3.0].into_iter().enumerate() {
            for j in 0..4 {
                poles.push([
                    i as f64 / 3.0,
                    f64::from(j) / 3.0,
                    (f64::from(u8::from(i == 3)) + f64::from(u8::from(j == 3))) / 64.0
                        + if lift { z / 256.0 } else { 0.0 },
                ]);
            }
        }
        let k = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 4,
            v_count: 4,
            poles,
            weights: None,
            u_knots: k.clone(),
            v_knots: k,
            analytic: None,
        }
    }

    fn run(enabled: bool, test_mode: u8, budget: usize, resolution: f64) -> (String, [usize; 9]) {
        ENABLE.set(enabled);
        COUNTS.set([0; 9]);
        TEST_MODE.set(test_mode);
        let res = intersect_bodies(
            &[graph(false)],
            &[graph(true)],
            &Options {
                resolution,
                budget,
                ..Options::default()
            },
        );
        TEST_MODE.set(0);
        let k = COUNTS.get();
        ENABLE.set(true);
        let signature = match res {
            Err(Error::Tangent { at, detail }) => {
                format!("Tangent:{:?}:{detail}", at.map(|p| p.map(f64::to_bits)))
            }
            Err(e) => format!("{e:?}"),
            Ok(answer) => format!("{answer:?}"),
        };
        (signature, k)
    }

    #[test]
    fn witness_no_forms_uses_the_real_exact_refusal_and_original_budget_branches() {
        for budget in [0, 64] {
            let old = run(false, 1, budget, Options::default().resolution);
            let new = run(true, 1, budget, Options::default().resolution);
            assert_eq!(new.1[5..8], [1, 0, 1], "{:?}", new.1);
            assert_eq!(new.0, old.0);
            if budget == 0 {
                assert!(old.0.starts_with("Tangent:"), "{}", old.0);
            }
        }
    }

    #[test]
    fn replay_preserves_the_original_resolution_stop() {
        let old = run(false, 1, 64, 2.0);
        let new = run(true, 1, 64, 2.0);
        assert_eq!(new.1[5..8], [1, 0, 1], "{:?}", new.1);
        assert!(old.0.contains("touch or coincide near"), "{}", old.0);
        assert_eq!(new.0, old.0);
    }

    #[test]
    fn ordinary_first_pass_dispatches_without_an_opt_in() {
        assert!(test_enabled());
        COUNTS.set([0; 9]);
        let _ = intersect_bodies(&[graph(false)], &[graph(true)], &Options::default());
        let k = COUNTS.get();
        assert_eq!(k[5..8], [1, 1, 0], "{k:?}");
    }

    #[test]
    fn bounded_scope_rejects_a_varying_weight_net() {
        let mut b = graph(true);
        let mut weights = vec![1.0; 16];
        weights[5] = 1.0 + f64::EPSILON;
        b.weights = Some(weights);
        let options = Options {
            budget: 64,
            ..Options::default()
        };
        COUNTS.set([0; 9]);
        let on = intersect_bodies(&[graph(false)], std::slice::from_ref(&b), &options);
        assert_eq!(COUNTS.get()[1..8], [0; 7]);
        ENABLE.set(false);
        let off = intersect_bodies(&[graph(false)], &[b], &options);
        ENABLE.set(true);
        assert_eq!(format!("{on:?}"), format!("{off:?}"));
    }

    #[test]
    fn fitted_error_is_not_replaced_by_probe_or_first_pass_diagnostic() {
        let old = run(false, 2, 64, Options::default().resolution);
        let new = run(true, 2, 64, Options::default().resolution);
        assert_eq!(new.1[5..8], [1, 1, 0], "{:?}", new.1);
        assert!(
            old.0.contains("test failure from the fitted retry"),
            "{}",
            old.0
        );
        assert_eq!(new.0, old.0);
    }
}
