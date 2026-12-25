//! The conditions of a fit: what a caller writes ([`Row`]), what it is on the control points
//! ([`LocalRow`]), and whether all of them together pin the patch down ([`determined`]).

use super::{Datum, Refusal, Result};
use crate::spline_space::Space;

/// The derivatives of the surface a row may use, in [`Row::on`]'s order.
const ORDERS: [[usize; 2]; 6] = [[0, 0], [1, 0], [0, 1], [2, 0], [1, 1], [0, 2]];

/// How a row binds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Strength {
    /// It holds exactly.
    Hard,
    /// Its square joins the energies with this weight, more than nought.
    Soft(f64),
}

/// One linear condition at one parameter: `Σ on[k]·D_k S(u, v) = value`, with `D_k S` in turn
/// `S`, `S_u`, `S_v`, `S_uu`, `S_uv` and `S_vv`, by the caller's own parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// Where on the patch.
    pub uv: [f64; 2],
    /// Take the derivatives from below a knot (elsewhere the same as from above), along u and v.
    pub below: [bool; 2],
    /// What the surface and each of its derivatives are dotted with.
    pub on: [[f64; 3]; 6],
    /// The right side.
    pub value: f64,
    /// Hard or soft.
    pub strength: Strength,
}

impl Row {
    fn hard(uv: [f64; 2], on: [[f64; 3]; 6], value: f64) -> Self {
        Self {
            uv,
            below: [false; 2],
            on,
            value,
            strength: Strength::Hard,
        }
    }

    /// `S(u, v) = point`, a row for each coordinate.
    pub fn position(uv: [f64; 2], point: [f64; 3]) -> [Self; 3] {
        let [x, y, z] = point;
        [
            ([1.0, 0.0, 0.0], x),
            ([0.0, 1.0, 0.0], y),
            ([0.0, 0.0, 1.0], z),
        ]
        .map(|(axis, value)| Self::hard(uv, [axis, ZERO, ZERO, ZERO, ZERO, ZERO], value))
    }

    /// `S_d·normal = 0`: the way `d` of the parameter plane leaves the surface along the plane
    /// with this normal.
    pub fn tangent(uv: [f64; 2], d: [f64; 2], normal: [f64; 3]) -> Self {
        Self::hard(
            uv,
            [
                ZERO,
                scaled(normal, d[0]),
                scaled(normal, d[1]),
                ZERO,
                ZERO,
                ZERO,
            ],
            0.0,
        )
    }

    /// `S_dd·normal = value`: the second derivative along `d`, off the tangent plane.
    pub fn curvature(uv: [f64; 2], d: [f64; 2], normal: [f64; 3], value: f64) -> Self {
        let [a, b] = d;
        let on = [a * a, 2.0 * a * b, b * b].map(|c| scaled(normal, c));
        let [uu, mixed, vv] = on;
        Self::hard(uv, [ZERO, ZERO, ZERO, uu, mixed, vv], value)
    }

    /// Normal curvature `kappa` along `d`, `S_dd·normal = kappa·|S_d|²`, linear about `last`, the
    /// `S_d` of the fit before (one step of Newton's method):
    /// `S_dd·normal − 2·kappa·last·S_d = −kappa·|last|²`.
    pub fn bend(uv: [f64; 2], d: [f64; 2], normal: [f64; 3], kappa: f64, last: [f64; 3]) -> Self {
        let speed: f64 = last.iter().map(|x| x * x).sum();
        let mut row = Self::curvature(uv, d, normal, -kappa * speed);
        let [_, along, across, ..] = &mut row.on;
        *along = scaled(last, -2.0 * kappa * d[0]);
        *across = scaled(last, -2.0 * kappa * d[1]);
        row
    }

    /// The same condition, soft.
    #[must_use]
    pub fn soft(self, weight: f64) -> Self {
        Self {
            strength: Strength::Soft(weight),
            ..self
        }
    }

    pub(super) fn is_valid(&self) -> bool {
        self.value.is_finite()
            && self.on.iter().flatten().all(|x| x.is_finite())
            && match self.strength {
                Strength::Hard => true,
                Strength::Soft(weight) => weight.is_finite() && weight > 0.0,
            }
    }
}

const ZERO: [f64; 3] = [0.0; 3];

fn scaled(v: [f64; 3], by: f64) -> [f64; 3] {
    v.map(|x| x * by)
}

/// Where each control point stands among the unknowns: the direction that makes the band narrower
/// runs fastest, which is the one with fewer points where the degrees are the same.
pub(super) struct Layout {
    counts: [usize; 2],
    degrees: [usize; 2],
    v_fastest: bool,
}

impl Layout {
    pub(super) fn new(counts: [usize; 2], degrees: [usize; 2]) -> Self {
        let along = |v_fastest| Self {
            counts,
            degrees,
            v_fastest,
        };
        let [u_fastest, v_fastest] = [along(false), along(true)];
        if v_fastest.band() < u_fastest.band() {
            v_fastest
        } else {
            u_fastest
        }
    }

    pub(super) fn points(&self) -> usize {
        self.counts.iter().product()
    }

    /// How far apart two control points that meet in a knot cell can stand.
    pub(super) fn band(&self) -> usize {
        let ([nu, nv], [p, q]) = (self.counts, self.degrees);
        if self.v_fastest {
            p * nv + q
        } else {
            q * nu + p
        }
    }

    pub(super) fn point(&self, i: usize, j: usize) -> usize {
        let [nu, nv] = self.counts;
        if self.v_fastest {
            i * nv + j
        } else {
            j * nu + i
        }
    }

    /// The net in the callers' order, u fastest.
    pub(super) fn u_fastest(&self, net: &[[f64; 3]]) -> Vec<[f64; 3]> {
        let [nu, nv] = self.counts;
        (0..nv)
            .flat_map(|j| (0..nu).map(move |i| (i, j)))
            .filter_map(|(i, j)| net.get(self.point(i, j)).copied())
            .collect()
    }
}

/// A row on the unknowns: three coordinates a control point, scaled to length one.
pub(super) struct LocalRow {
    /// Unknown and coefficient, by unknown.
    pub(super) entries: Vec<(usize, f64)>,
    pub(super) value: f64,
    /// The length the row had.
    pub(super) length: f64,
    /// The first control point it can touch, as the unknowns count them: the same for all rows of
    /// one knot cell.
    pub(super) first: usize,
}

impl LocalRow {
    pub(super) fn new(row: &Row, spaces: [&Space; 2], layout: &Layout) -> Result<Self> {
        let basis = |axis: usize, der: usize| {
            let ([u, v], [s, t], [below_u, below_v]) = (spaces, row.uv, row.below);
            let (space, at, below) = if axis == 0 {
                (u, s, below_u)
            } else {
                (v, t, below_v)
            };
            if below {
                space.basis_left(at, der)
            } else {
                space.basis(at, der)
            }
        };
        let along = [basis(0, 0)?, basis(0, 1)?, basis(0, 2)?];
        let across = [basis(1, 0)?, basis(1, 1)?, basis(1, 2)?];
        let [(i0, _), ..] = &along;
        let [(j0, _), ..] = &across;
        let [live_u, live_v] = layout.degrees.map(|degree| degree + 1);
        let mut entries = Vec::with_capacity(3 * live_u * live_v);
        for (a, b) in (0..live_v).flat_map(|b| (0..live_u).map(move |a| (a, b))) {
            let mut on = ZERO;
            for (coefficient, [du, dv]) in row.on.iter().zip(ORDERS) {
                let x = along.get(du).and_then(|(_, n)| n.get(a)).unwrap_or(&0.0);
                let y = across.get(dv).and_then(|(_, m)| m.get(b)).unwrap_or(&0.0);
                for (on, c) in on.iter_mut().zip(coefficient) {
                    *on += c * (x * y);
                }
            }
            let point = 3 * layout.point(i0 + a, j0 + b);
            entries.extend((point..).zip(on).filter(|(_, c)| *c != 0.0));
        }
        entries.sort_unstable_by_key(|(unknown, _)| *unknown);
        let length = length(entries.iter().map(|(_, c)| *c));
        if !length.is_finite() {
            return Err(Refusal::Invalid("a row's coefficients are too large"));
        }
        // (A row on derivatives the degree does not have is empty: 0 = value.)
        let length = if length > 0.0 { length } else { 1.0 };
        for (_, c) in &mut entries {
            *c /= length;
        }
        Ok(Self {
            entries,
            value: row.value / length,
            length,
            first: layout.point(*i0, *j0),
        })
    }

    pub(super) fn times(&self, x: &[f64]) -> f64 {
        let on = |&(unknown, c): &(usize, f64)| c * x.get(unknown).copied().unwrap_or(0.0);
        self.entries.iter().map(on).sum()
    }

    /// What the net `x`, its points taken from `centre`, leaves of the value, `share` of it asked.
    pub(super) fn miss(&self, x: &[f64], centre: [f64; 3], share: f64) -> f64 {
        let at_centre = |&(unknown, c): &(usize, f64)| c * centre.get(unknown % 3).unwrap_or(&0.0);
        let there: f64 = self.entries.iter().map(at_centre).sum();
        share * (self.value - there) - self.times(x)
    }
}

/// The length of a vector, whose squares may be too small or too large to be numbers.
fn length(v: impl Iterator<Item = f64> + Clone) -> f64 {
    let most = v.clone().fold(0.0, |most: f64, x| most.max(x.abs()));
    if most > 0.0 {
        most * v.map(|x| (x / most) * (x / most)).sum::<f64>().sqrt()
    } else {
        0.0
    }
}

/// Refuse conditions that leave a surface without energy free to move: a polynomial of total
/// degree under `order` in the parameters, in each coordinate. The energies pin everything else.
pub(super) fn determined(
    rows: &[Row],
    data: &[Datum],
    spaces: [&Space; 2],
    order: usize,
) -> Result<()> {
    let powers: Vec<[usize; 2]> = (0..order)
        .flat_map(|total| (0..=total).map(move |b| [total - b, b]))
        .collect();
    // On [−1, 1] each way, so that the test does not depend on the parameters' scale.
    let [(mid_u, half_u), (mid_v, half_v)] = spaces.map(|space| {
        let [a, b] = space.domain();
        (0.5 * (a + b), 0.5 * (b - a))
    });
    // The derivative of xⁿ of order k, for the few of each there are.
    let power = |x: f64, n: usize, k: usize| match (n, k) {
        (_, 0) => crate::powi(x, n as i32),
        (1, 1) => 1.0,
        (2, 1) => 2.0 * x,
        (2, 2) => 2.0,
        _ => 0.0,
    };
    let size = 3 * powers.len();
    let mut gram = vec![vec![0.0; size]; size];
    let mut see = |on: &[[f64; 3]; 6], uv: [f64; 2]| {
        let (x, y) = ((uv[0] - mid_u) / half_u, (uv[1] - mid_v) / half_v);
        let mut on = *on;
        for (on, [du, dv]) in on.iter_mut().zip(ORDERS) {
            *on = on.map(|c| c / (crate::powi(half_u, du as i32) * crate::powi(half_v, dv as i32)));
        }
        let length = length(on.iter().flatten().copied());
        if length <= 0.0 {
            return;
        }
        let mut felt = vec![0.0; size];
        for (on, [du, dv]) in on.iter().zip(ORDERS) {
            for (felt, [a, b]) in felt.chunks_exact_mut(3).zip(&powers) {
                let value = power(x, *a, du) * power(y, *b, dv);
                for (felt, c) in felt.iter_mut().zip(on) {
                    *felt += c / length * value;
                }
            }
        }
        for (row, a) in gram.iter_mut().zip(&felt) {
            for (entry, b) in row.iter_mut().zip(&felt) {
                *entry += a * b;
            }
        }
    };
    for row in rows {
        see(&row.on, row.uv);
    }
    for datum in data {
        for on in Row::position(datum.uv, datum.point) {
            see(&on.on, on.uv);
        }
    }
    if positive(gram) {
        Ok(())
    } else {
        Err(Refusal::Undetermined)
    }
}

/// Whether a positive semidefinite matrix is definite: elimination on the largest diagonal entry
/// left, until none is left or the largest is rounding.
fn positive(mut gram: Vec<Vec<f64>>) -> bool {
    const ROUNDING: f64 = 1e-12;
    let largest = |gram: &[Vec<f64>]| {
        let diagonal = gram.iter().enumerate();
        let diagonal = diagonal.map(|(k, row)| (k, row.get(k).copied().unwrap_or(0.0)));
        diagonal.fold((0, 0.0), |most, at| if at.1 > most.1 { at } else { most })
    };
    let (_, scale) = largest(&gram);
    for _ in 0..gram.len() {
        let (k, pivot) = largest(&gram);
        if pivot <= ROUNDING * scale {
            return false;
        }
        let taken = gram.get(k).cloned().unwrap_or_default();
        for row in &mut gram {
            let share = row.get(k).copied().unwrap_or(0.0) / pivot;
            for (entry, t) in row.iter_mut().zip(&taken) {
                *entry -= share * t;
            }
        }
    }
    true
}
