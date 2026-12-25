//! One factor of a crown's rise over a patch: a spline of the patch's own space that leaves the
//! loop with its first control values at zero, and reaches one.
//!
//! A crown is added to a patch on its control points, so its rise has to be a spline of the
//! patch's space. A power of the parameter with the right contact at the loop is not one, and
//! interpolating it there leaves a slope where it should be flat: at a spoke, where two patches
//! meet, that slope is a crease. Here the conditions are the control values themselves (the
//! first `m` zero leave the end to order `m - 1`, NURBS Book §3.3; the last two equal
//! leave it level), and the values between them are the least-squares fit of the bend
//! `∫ (r'' - g'')²` to a target `g` of the smallest bend.
//!
//! **The target.** Of all rises from `g(0) = g'(0) = 0` to `g(1) = 1, g'(1) = 0`, the one with
//! the smallest greatest `|g''|` bends by 4 up to the middle and by -4 past it (the double
//! integral of `g''` is one, the integral zero: the minimum-time problem's bang-bang solution).
//! With contact of a higher order the fit rounds the step off at the loop.

use crate::ordered_solve::Band;
use crate::spline::GAUSS_8;
use crate::spline_space::{Refusal, Result, Space};
use crate::Grid;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// The greatest bend of the target.
const BEND: f64 = 4.0;
/// The weight of a corner's turn (of the slope, squared) against the bend's (its square's
/// integral): enough to leave no corner a face could see.
const CORNER: f64 = 1e4;
/// Points per span the top of a rise over two sides is looked for at.
const TOP_SAMPLES: usize = 16;

/// How far a rise goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Up from the space's start to one at its end, level there.
    Up,
    /// Up from both ends to one between them.
    Over,
}

/// The target's bend at `t` from a loop side (0) to the top (1).
fn target_bend(t: f64) -> f64 {
    if t <= 0.5 {
        BEND
    } else {
        -BEND
    }
}

/// The control values of the rise in `space`: the first `held` zero (with [`Reach::Over`] the
/// last `held` too), at most one. `held` is at least two (a rise that leaves the loop level).
/// All zero where the space has no control value clear of the held ones.
pub fn crown_rise(space: &Space, held: usize, reach: Reach) -> Result<Vec<f64>> {
    if held < 2 {
        return Err(Refusal::Input);
    }
    let (n, p) = (space.count(), space.degree());
    let [a, b] = space.domain();
    let length = b - a;
    let mut values = vec![0.0; n];
    // The control values the fit may move, and those at one (level at the end takes two).
    let free = match reach {
        Reach::Up => {
            let ones = n.saturating_sub(held).min(2);
            for v in values.iter_mut().rev().take(ones) {
                *v = 1.0;
            }
            held..n - ones
        }
        Reach::Over => held..n.saturating_sub(held),
    };
    if free.is_empty() {
        return Ok(values);
    }
    // The target's own breaks, beside the space's: the integrand is a polynomial between them.
    let mut breaks: Vec<f64> = space.knots().to_vec();
    let own: &[f64] = match reach {
        Reach::Up => &[0.5],
        Reach::Over => &[0.25, 0.5, 0.75],
    };
    breaks.extend(own.iter().map(|x| a + length * x));
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    // A space's bend is measured on the unit interval, as the target's is.
    let scale = length * length;
    let count = free.len();
    let mut lhs = Band::new(count, p).map_err(|_| Refusal::Storage)?;
    let mut rhs = vec![0.0; count];
    for pair in breaks.windows(2) {
        let [x, y] = pair else { continue };
        let (mid, half) = (0.5 * (x + y), 0.5 * (y - x));
        if !(mid > *x && mid < *y) {
            continue;
        }
        for (node, weight) in GAUSS_8 {
            let t = mid + half * node;
            let way = (t - a) / length;
            let mut want = match reach {
                Reach::Up => target_bend(way),
                // Twice as fast, so four times the bend.
                Reach::Over => 4.0 * target_bend(1.0 - (2.0 * way - 1.0).abs()),
            };
            let (first, bends) = space.basis(t, 2)?;
            for (i, d) in bends.iter().enumerate() {
                let i = first + i;
                if !free.contains(&i) {
                    want -= scale * d * values.get(i).copied().unwrap_or(0.0);
                }
            }
            for (i, d) in bends.iter().enumerate() {
                let Some(r) = (first + i).checked_sub(held).filter(|r| *r < count) else {
                    continue;
                };
                if let Some(x) = rhs.get_mut(r) {
                    *x += weight * half * scale * d * want;
                }
                for (j, e) in bends.iter().enumerate().skip(i) {
                    let s = first + j - held;
                    if s < count {
                        lhs.add(r, s, weight * half * scale * d * scale * e);
                    }
                }
            }
        }
    }
    // Where the space may turn a corner (a knot as many times as the degree) the bend does not
    // see one, and between three of them a tent costs nothing: the corner itself is held flat.
    let mut knots = space.knots().to_vec();
    knots.dedup();
    for x in knots {
        let times = space.knots().iter().filter(|k| **k == x).count();
        if x <= a || x >= b || times < p {
            continue;
        }
        let (right, after) = space.basis(x, 1)?;
        let (left, before) = space.basis_left(x, 1)?;
        let mut turn: Vec<(usize, f64)> = after
            .iter()
            .enumerate()
            .map(|(i, d)| (right + i, length * d))
            .collect();
        turn.extend(
            before
                .iter()
                .enumerate()
                .map(|(i, d)| (left + i, -length * d)),
        );
        turn.retain(|(_, d)| *d != 0.0);
        let held_turn: f64 = turn
            .iter()
            .filter(|(i, _)| !free.contains(i))
            .map(|(i, d)| d * values.get(*i).copied().unwrap_or(0.0))
            .sum();
        for (i, d) in turn.iter().filter(|(i, _)| free.contains(i)) {
            if let Some(x) = rhs.get_mut(i - held) {
                *x -= CORNER * d * held_turn;
            }
            for (j, e) in turn.iter().filter(|(j, _)| free.contains(j)) {
                lhs.add(i - held, j - held, CORNER * d * e);
            }
        }
    }
    let fit = lhs.solve(rhs).map_err(|_| Refusal::Singular)?;
    for (v, x) in values.iter_mut().skip(held).zip(fit) {
        *v = x;
    }
    if reach == Reach::Over {
        let mut top = 0.0_f64;
        for pair in space.knots().windows(2) {
            let [x, y] = pair else { continue };
            if x < y {
                for k in 0..=TOP_SAMPLES {
                    let t = x + (y - x) * k as f64 / TOP_SAMPLES as f64;
                    top = top.max(space.eval(&values, t, 0)?);
                }
            }
        }
        if !(top > 0.0 && top.is_finite()) {
            return Err(Refusal::Numerical);
        }
        for v in &mut values {
            *v /= top;
        }
    }
    Ok(values)
}

/// Displacements of a control net (u fastest) by a product of two crown rises.
/// `normal` gives the unit normal at each movable control's knot averages.
/// On a single patch `axis` is the unit normal at the summit. A quilt has no
/// common axis here, its rises are coupled by the join equations.
///
/// In a bend the inward normals converge. For a control step e, the new
/// step has component |e|² + e·(d₁ − d₀) along e, before division by |e|.
/// When it runs out, the two sides can exchange places at the summit.
/// Use one direction for the entire rise in that case. This leaves the
/// projection perpendicular to the axis unchanged, even for rational nets
/// (the weights are fixed), and leaves every held row at zero.
///
/// # Errors
///
/// Mismatched net and rise dimensions or non-finite displacements.
pub fn crown_offsets(
    points: &[Vec3],
    [u, v]: [&[f64]; 2],
    height: f64,
    axis: Option<Vec3>,
    normal: impl Fn(usize, usize) -> Option<Vec3>,
) -> Result<Grid<Option<Vec3>>> {
    let count = [u.len(), v.len()];
    if points.is_empty() || u.len().checked_mul(v.len()) != Some(points.len()) {
        return Err(Refusal::CurveDefinition);
    }
    let mut offsets = Grid::from_fn(count, |i, j| {
        let (a, b) = (u.get(i)?, v.get(j)?);
        Some(normal(i, j)? * (height * a * b))
    })
    .ok_or(Refusal::Storage)?;
    let contraction = |stride: usize, k: usize| {
        let Some(prev) = k.checked_sub(stride) else {
            return 0.0;
        };
        let (Some(p), Some(q)) = (points.get(k), points.get(prev)) else {
            return 0.0;
        };
        let shift = |at: usize| match offsets.cells().get(at) {
            Some(Some(d)) => *d,
            _ => Vec3::ZERO,
        };
        let step = *p - *q;
        if step.len2() > 0.0 {
            step.dot(shift(prev) - shift(k)) / step.len2()
        } else {
            0.0
        }
    };
    let squeeze = axis.map_or(0.0, |_| {
        (0..points.len()).fold(0.0_f64, |most, k| {
            let v_step = most.max(contraction(u.len(), k));
            if k.checked_rem(u.len()) == Some(0) {
                v_step
            } else {
                v_step.max(contraction(1, k))
            }
        })
    });
    if let Some(up) = axis.filter(|_| squeeze >= 1.0) {
        // A parallel displacement loses the fullness supplied by the sides
        // moving inwards. Give the summit a level shoulder. The cubic taking
        // 0 to 0 and 1 to 1 with zero slope and bend at 1 is 1 − (1 − r)³.
        // It is monotone and keeps the order of contact at the rim.
        let shoulder = |r: f64| r * (3.0 - r * (3.0 - r));
        // The normal travel that brings the controls together is height / squeeze.
        // Beyond twice that travel their separation would grow again in reverse.
        // Only broaden the part within that diameter. Further travel adds the
        // original rise, so a deep crown does not drag its shoulders down with it.
        let broad = height * (2.0 / squeeze).min(1.0);
        let rise = v.iter().flat_map(|&b| {
            u.iter()
                .map(move |&a| broad * shoulder(a) * shoulder(b) + (height - broad) * a * b)
        });
        for (offset, h) in offsets.cells_mut().iter_mut().zip(rise) {
            if let Some(d) = offset {
                *d = up * h;
            }
        }
    }
    if offsets.cells().iter().flatten().any(|d| !d.is_finite()) {
        return Err(Refusal::Numerical);
    }
    Ok(offsets)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "crown_rise_tests.rs"]
mod tests;
