//! The equations of a fit. With the energy's matrix `K`, its right side `f` and the hard rows
//! `A·x = b`, the minimum and the rows' multipliers `y` solve
//!
//! ```text
//! K·x + Aᵀ·y = f
//! A·x        = b
//! ```
//!
//! `K` alone may be singular, and the pair as a whole is indefinite. `K + ρ·AᵀA` is positive
//! definite and gives the same solution (the augmented Lagrangian: Benzi, Golub and Liesen,
//! "Numerical solution of saddle point problems", Acta Numerica 14, 2005). A row only touches
//! control points that meet in one knot cell, so the sum stays in `K`'s band, and one band
//! factorisation does the heavy work. The multipliers then follow by conjugate gradients on
//! `A·(K + ρ·AᵀA)⁻¹·Aᵀ`, whose spectrum gathers at `1/ρ`: a few steps, each one substitution.
//!
//! What rounding leaves goes round again, reckoned from the conditions themselves and not from
//! their products, which hold the square of what they differ by (Björck, "Stability analysis of
//! the method of seminormal equations for linear least squares problems", 1987).
//!
//! `ρ` is each row's own, against the stiffness of the control points it touches: soft rows can
//! make one part of a net a billion times stiffer than another.

use super::data::Data;
use super::rows::{Layout, LocalRow, Row, Strength};
use super::{Refusal, Result};
use crate::ordered_solve::{Band, LinearSolveFailure};

/// `ρ` of a hard row against the stiffness it meets, `Σ a²·K_ii` over its entries `a`.
const PENALTY: f64 = 1e4;
/// Most multiplications for the band's factorisation, and as many for the dependent rows.
const MAX_WORK: u64 = 1 << 34;
/// Most rounds of refinement: each at least halves what is left, or is the last.
const ROUNDS: usize = 32;
/// Most conjugate gradient steps, all rounds together.
const STEPS: usize = 1000;
/// How far the points may still be off against the net's size, or the sum above its least against
/// the sum.
const OFF: f64 = 1e-6;
/// How far off is no longer worth another round.
const DONE: f64 = 1e-15;
/// How far down a round's conjugate gradients go.
const GAIN: f64 = 1e-12;

/// A matrix that is the same for each coordinate: its upper band.
#[derive(Clone)]
pub(super) struct Stiffness {
    width: usize,
    upper: Vec<f64>,
}

impl Stiffness {
    pub(super) fn new(points: usize, band: usize) -> Result<Self> {
        let width = band + 1;
        // Three coordinates, so three times the rows and the band.
        let [points_long, width_long] = [points, width].map(|n| 3 * n as u64);
        let work = points_long
            .saturating_mul(width_long)
            .saturating_mul(width_long);
        within("multiplications to factor its band", work)?;
        let upper = vec![0.0; points * width];
        Ok(Self { width, upper })
    }

    /// Add to the entry `(a, b)`; the callers give both halves, and the upper is kept.
    pub(super) fn add(&mut self, a: usize, b: usize, value: f64) {
        if let Some(along) = b.checked_sub(a).filter(|along| *along < self.width) {
            if let Some(entry) = self.upper.get_mut(a * self.width + along) {
                *entry += value;
            }
        }
    }

    fn rows(&self) -> impl Iterator<Item = (usize, &[f64])> {
        self.upper.chunks_exact(self.width).enumerate()
    }

    /// The diagonal, an entry for each coordinate.
    fn diagonal(&self) -> Vec<f64> {
        let points = self.rows().filter_map(|(_, row)| row.first());
        points.flat_map(|&d| [d; 3]).collect()
    }

    /// `out += K·x`, each coordinate alone.
    fn apply(&self, x: &[f64], out: &mut [f64]) {
        for (a, row) in self.rows() {
            let (Some([xa, ya, za]), Some(ahead)) = (triple(x, a), x.get(3 * a..)) else {
                return;
            };
            let Some(out) = out.get_mut(3 * a..) else {
                return;
            };
            // The row to the right of the diagonal, and the column under it.
            let mut sum = [0.0; 3];
            let points = ahead.chunks_exact(3).zip(out.chunks_exact_mut(3)).zip(row);
            for (k, ((p, out), &c)) in points.enumerate() {
                if let ([px, py, pz], [ox, oy, oz], [sx, sy, sz]) = (p, out, &mut sum) {
                    *sx += c * px;
                    *sy += c * py;
                    *sz += c * pz;
                    if k > 0 {
                        *ox += c * xa;
                        *oy += c * ya;
                        *oz += c * za;
                    }
                }
            }
            for (out, sum) in out.iter_mut().zip(sum) {
                *out += sum;
            }
        }
    }
}

pub(super) fn triple(x: &[f64], a: usize) -> Option<[f64; 3]> {
    x.get(3 * a..3 * a + 3)?.try_into().ok()
}

pub(super) fn within(what: &'static str, given: u64) -> Result<()> {
    if given > MAX_WORK {
        return Err(Refusal::TooLarge {
            what,
            given,
            limit: MAX_WORK,
        });
    }
    Ok(())
}

/// The equations, factored.
pub(super) struct System<'a> {
    energies: Stiffness,
    layout: &'a Layout,
    data: &'a Data<'a>,
    /// The soft rows with their weights.
    soft: Vec<(f64, &'a LocalRow)>,
    /// The hard rows with the roots of their `ρ`: the equations are solved for rows of that
    /// length, whose `ρ` is one.
    hard: Vec<(f64, LocalRow)>,
    factor: Band,
}

impl<'a> System<'a> {
    pub(super) fn new(
        energies: Stiffness,
        layout: &'a Layout,
        data: &'a Data<'a>,
        rows: &[Row],
        locals: &'a [LocalRow],
        hard: Vec<LocalRow>,
    ) -> Result<Self> {
        let soft: Vec<(f64, &LocalRow)> = rows
            .iter()
            .zip(locals)
            .filter_map(|(row, local)| match row.strength {
                Strength::Hard => None,
                Strength::Soft(weight) => Some((weight * local.length * local.length, local)),
            })
            .collect();
        let unknowns = 3 * layout.points();

        // The data see each coordinate alone, as the energies do.
        let mut alone = energies.clone();
        data.add_to(&mut alone, layout);
        let mut diagonal = alone.diagonal();
        for (weight, row) in &soft {
            for &(unknown, a) in &row.entries {
                if let Some(d) = diagonal.get_mut(unknown) {
                    *d += weight * a * a;
                }
            }
        }
        let hard: Vec<(f64, LocalRow)> = hard
            .into_iter()
            .map(|row| {
                let entries = row.entries.iter();
                let met = entries.filter_map(|(k, a)| Some(a * a * diagonal.get(*k)?));
                ((PENALTY * met.sum::<f64>()).sqrt(), row)
            })
            .collect();
        let mut band = Band::new(unknowns, 3 * alone.width - 1)?;
        for (a, row) in alone.rows() {
            for (b, &value) in (a..).zip(row) {
                for axis in 0..3 {
                    band.add(3 * a + axis, 3 * b + axis, value);
                }
            }
        }
        let held = hard.iter().map(|(root, row)| (root * root, row));
        for (weight, row) in soft.iter().copied().chain(held) {
            for (k, &(r, a)) in row.entries.iter().enumerate() {
                for &(s, b) in row.entries.iter().skip(k) {
                    band.add(r, s, weight * a * b);
                }
            }
        }
        let factor = band.factor_rows().map_err(|refusal| match refusal {
            LinearSolveFailure::FitSingular => Refusal::Unsolved,
            other => other.into(),
        })?;
        Ok(Self {
            energies,
            layout,
            data,
            soft,
            hard,
            factor,
        })
    }

    /// The control points, three coordinates each.
    pub(super) fn solve(&self) -> Result<Vec<f64>> {
        let mut now = State {
            centre: [0.0; 3],
            x: vec![0.0; 3 * self.layout.points()],
            hold: vec![0.0; self.hard.len()],
        };
        let mut steps = STEPS;
        let mut last = f64::INFINITY;
        let mut change = Vec::new();
        for round in 0..ROUNDS {
            let hold;
            (change, hold) = self.step(&now, &mut steps)?;
            // How far the points still move is how far they were off. Once that no longer comes
            // down, rounding is all that is left.
            let moved = largest(&change);
            if !(moved < 0.5 * last) {
                break;
            }
            add_scaled(&mut now.x, 1.0, &change);
            add_scaled(&mut now.hold, 1.0, &hold);
            if moved <= DONE * largest(&now.x) {
                break;
            }
            last = moved;
            if round == 0 {
                now.move_to_centre();
            }
        }
        // The last correction is as large as what is still wrong. Either it hardly moves the
        // points, or, where little holds them, it hardly betters the sum.
        let settled = largest(&change) <= OFF * largest(&now.x)
            || self.pull(&change, now.centre, 0.0).1 <= OFF * self.pull(&now.x, now.centre, 1.0).1;
        if settled {
            Ok(now.net())
        } else {
            Err(Refusal::Unsolved)
        }
    }

    /// What pulls at each unknown of the net `x`, its points taken from `centre`: the energies,
    /// the soft rows and the data. With it their sum, which is to be the least. For a change of a
    /// net, `share` is nought: no row then asks for a value and no datum for a point, and the sum
    /// is how much that change is worth.
    ///
    /// A soft row pulls by what is left of it. `weight·value` less `weight·(what it has)` would be
    /// the same force, but two large numbers whose difference has few digits.
    fn pull(&self, x: &[f64], centre: [f64; 3], share: f64) -> (Vec<f64>, f64) {
        let mut forces = vec![0.0; x.len()];
        self.energies.apply(x, &mut forces);
        let mut sum = dot(x, &forces);
        for force in &mut forces {
            *force = -*force;
        }
        for (weight, row) in &self.soft {
            let miss = row.miss(x, centre, share);
            add(&mut forces, row, weight * miss);
            sum += weight * miss * miss;
        }
        sum += self.data.pull(self.layout, x, centre, share, &mut forces);
        (forces, sum)
    }

    /// The correction, to the points and to the multipliers, that takes away what both equations
    /// have left; at most `steps` steps, which it counts down.
    fn step(&self, now: &State, steps: &mut usize) -> Result<(Vec<f64>, Vec<f64>)> {
        let (mut forces, _) = self.pull(&now.x, now.centre, 1.0);
        add_scaled(&mut forces, -1.0, &self.spread(&now.hold));
        let hard = self.hard.iter();
        let gaps: Vec<f64> = hard
            .map(|(root, row)| root * row.miss(&now.x, now.centre, 1.0))
            .collect();
        add_scaled(&mut forces, 1.0, &self.spread(&gaps));
        let mut dx = self.factor.substitute(forces)?;
        let mut hold = vec![0.0; self.hard.len()];

        // Conjugate gradients on the multipliers; `dx` follows them.
        let mut miss = self.across(&dx);
        add_scaled(&mut miss, -1.0, &gaps);
        let mut way = miss.clone();
        let mut size = dot(&miss, &miss);
        let enough = GAIN * GAIN * dot(&gaps, &gaps).max(size);
        while size > enough && *steps > 0 {
            *steps -= 1;
            let moved = self.factor.substitute(self.spread(&way))?;
            let answer = self.across(&moved);
            let far = size / dot(&way, &answer);
            if !far.is_finite() || far <= 0.0 {
                break;
            }
            add_scaled(&mut hold, far, &way);
            add_scaled(&mut dx, -far, &moved);
            add_scaled(&mut miss, -far, &answer);
            let next = dot(&miss, &miss);
            let keep = next / size;
            size = next;
            for (way, miss) in way.iter_mut().zip(&miss) {
                *way = miss + keep * *way;
            }
        }
        Ok((dx, hold))
    }

    /// `A·x`.
    fn across(&self, x: &[f64]) -> Vec<f64> {
        let hard = self.hard.iter();
        hard.map(|(root, row)| root * row.times(x)).collect()
    }

    /// `Aᵀ·y`.
    fn spread(&self, y: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; 3 * self.layout.points()];
        for ((root, row), y) in self.hard.iter().zip(y) {
            add(&mut out, row, root * y);
        }
        out
    }
}

/// Where a solve stands.
struct State {
    /// The points are taken from here, so that a patch far from the origin keeps its digits.
    centre: [f64; 3],
    x: Vec<f64>,
    /// The hard rows' multipliers.
    hold: Vec<f64>,
}

impl State {
    /// Take the points from their middle, along each axis where that is further from the origin
    /// than they are from it. (Where it is not, those near the origin would lose digits.)
    fn move_to_centre(&mut self) {
        for (axis, centre) in self.centre.iter_mut().enumerate() {
            let along = self.x.iter().skip(axis).step_by(3);
            let ends = along.fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], x| {
                [low.min(*x), high.max(*x)]
            });
            let [low, high] = ends;
            let middle = 0.5 * low + 0.5 * high;
            if middle.is_finite() && middle.abs() > 0.5 * high - 0.5 * low {
                *centre = middle;
                for x in self.x.iter_mut().skip(axis).step_by(3) {
                    *x -= middle;
                }
            }
        }
    }

    /// The points themselves.
    fn net(mut self) -> Vec<f64> {
        for point in self.x.chunks_exact_mut(3) {
            add_scaled(point, 1.0, &self.centre);
        }
        self.x
    }
}

/// `x += by·row`.
fn add(x: &mut [f64], row: &LocalRow, by: f64) {
    for &(unknown, c) in &row.entries {
        if let Some(x) = x.get_mut(unknown) {
            *x += by * c;
        }
    }
}

pub(super) fn add_scaled(x: &mut [f64], by: f64, y: &[f64]) {
    for (x, y) in x.iter_mut().zip(y) {
        *x += by * y;
    }
}

/// The largest of some lengths (not a number once one is).
fn largest(x: &[f64]) -> f64 {
    x.iter().map(|x| x.abs()).fold(
        0.0,
        |most, x| {
            if x <= most || most.is_nan() {
                most
            } else {
                x
            }
        },
    )
}

/// The dot product, summed in four lanes (a fixed order, so the same bits everywhere).
pub(super) fn dot(x: &[f64], y: &[f64]) -> f64 {
    let (heads, tails) = (x.chunks_exact(4), y.chunks_exact(4));
    let rest: f64 = heads
        .remainder()
        .iter()
        .zip(tails.remainder())
        .map(|(x, y)| x * y)
        .sum();
    let mut lanes = [0.0; 4];
    for (x, y) in heads.zip(tails) {
        for (lane, (x, y)) in lanes.iter_mut().zip(x.iter().zip(y)) {
            *lane += x * y;
        }
    }
    lanes.iter().sum::<f64>() + rest
}
