//! The smoothest patch under linear conditions: one non-rational tensor B-spline surface whose
//! control points minimise
//!
//! `J = bending·E₂ + variation·E₃ + Σ weight·(soft row)² + Σ weight·|S(u, v) − point|²`
//!
//! while every hard row holds exactly.
//!
//! - **Energies.** `E₂` is the thin-plate energy `∫ |S_uu|² + 2|S_uv|² + |S_vv|²`, `E₃` the
//!   variation of it, `∫ |S_uuu|² + 3|S_uuv|² + 3|S_uvv|² + |S_vvv|²`, both summed over the knot
//!   cells by a Gauss rule that is exact for the degrees taken. The domain is mapped onto the unit
//!   square first, so both are squared lengths, as a data residual is, and a knot vector on
//!   another scale gives the same patch. How the two directions weigh against each other is the
//!   parametrisation's, which is the caller's.
//! - **Rows.** A [`Row`] is linear in the surface and its first and second derivatives at one
//!   parameter, which covers a position, a tangent plane and a normal curvature
//!   ([`Row::position`], [`Row::tangent`], [`Row::curvature`], [`Row::bend`]).
//! - **Method.** The energies couple a control point with its neighbours only, and a row touches
//!   the `(p + 1)(q + 1)` points alive at its parameter, so everything stays in one band
//!   ([`solve`]). Linear conditions on a B-spline surface that minimises an energy: Celniker and
//!   Welch, "Linear constraints for deformable non-uniform B-spline surfaces", SI3D 1992.
//!
//! What a caller needs to choose a finer net comes back with it ([`Fit`]): which hard rows said
//! nothing new, what is left of every row and of the data, and both energies.

mod data;
mod independent;
mod rows;
mod solve;

pub use rows::{Row, Strength};

use crate::ordered_solve::{LinearSolveFailure, MAX_COORDINATES};
use crate::spline::GAUSS_8;
use crate::spline_space::{self, Space};
use data::Data;
use independent::independent;
use rows::{Layout, LocalRow};
use solve::{Stiffness, System};

/// The highest degree: the 8-point rule integrates degree 15, and the energies have twice the
/// surface's.
pub const MAX_DEGREE: usize = 7;
/// Most rows in one problem. (Thousands of hard rows all over a large net may be refused sooner, by
/// the work it takes to compare them.)
pub const MAX_ROWS: usize = 1 << 16;
/// Most data points in one problem.
pub const MAX_DATA: usize = 1 << 20;
/// The share of its energy a cell outside [`Problem::inside`] keeps, so that the points only it
/// touches stay determined.
const OUTSIDE: f64 = 1e-6;

/// A point the patch is drawn towards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Datum {
    /// Where on the patch.
    pub uv: [f64; 2],
    /// The point.
    pub point: [f64; 3],
    /// How strongly, against the energies' weights: more than nought.
    pub weight: f64,
}

/// What to fit.
#[derive(Clone, Copy, Debug)]
pub struct Problem<'a> {
    /// The spline spaces along u and v. Degrees up to [`MAX_DEGREE`]. The second derivatives (the
    /// third where [`Problem::bending`] is nought) must be integrable, so an interior knot is
    /// repeated at most `degree − 1` (`degree − 2`) times.
    pub spaces: [&'a Space; 2],
    /// The weight of the thin-plate energy `E₂`.
    pub bending: f64,
    /// The weight of its variation `E₃`. Not both weights are nought.
    pub variation: f64,
    /// Which non-empty knot cells the energies are taken over, u fastest; all of them if `None`.
    /// The others keep a millionth, which holds their points in place.
    pub inside: Option<&'a [bool]>,
    /// The conditions, hard and soft. Hard rows that nearly say the same are met too, at whatever
    /// bending that takes, down to a difference of a hundred-millionth of their length; a row
    /// nearer to what the others say counts as following from them. What comes from measurement or
    /// from another surface's samples, more of it than the net can follow, belongs in soft rows.
    pub rows: &'a [Row],
    /// The points the patch is drawn towards.
    pub data: &'a [Datum],
    /// How far a hard row may be from holding, in the row's own unit, before the fit is refused. (A
    /// row says the same when all of it is scaled: that gives it a tolerance of its own.)
    pub tolerance: f64,
}

/// The patch, and how well it does what was asked.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// The control points, u fastest.
    pub net: Vec<[f64; 3]>,
    /// How many hard rows are independent of each other.
    pub rank: usize,
    /// The hard rows that follow from the others, as indices into [`Problem::rows`], increasing.
    /// They hold too, or the fit is refused.
    pub dependent: Vec<usize>,
    /// What is left of every row, hard or soft: its left side less its value.
    pub residuals: Vec<f64>,
    /// The largest `|residual|` of a hard row.
    pub largest_hard: f64,
    /// The root mean square and the largest distance of a data point.
    pub data: [f64; 2],
    /// `E₂` over the cells inside.
    pub bending: f64,
    /// `E₃` over the cells inside.
    pub variation: f64,
}

/// Why there is no fit.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum Refusal {
    /// The problem is not one this fits.
    #[error("invalid fit: {0}")]
    Invalid(&'static str),
    /// The problem is past the size the solver is made for, decided from its counts.
    #[error("the fit is too large: {given} {what} (at most {limit})")]
    TooLarge {
        /// What there is too much of.
        what: &'static str,
        /// How much was given.
        given: u64,
        /// The most there may be.
        limit: u64,
    },
    /// The hard rows cannot all hold within the tolerance.
    #[error("row {row} contradicts the other hard rows: {residual:e} is left of it")]
    Contradiction {
        /// The row, an index into [`Problem::rows`].
        row: usize,
        /// What is left of it with the rows it depends on held.
        residual: f64,
    },
    /// A hard row does not hold closely enough, though it is independent of the others: the
    /// tolerance is finer than double precision is on these numbers.
    #[error("row {row} cannot be held within the tolerance: {residual:e} is left of it")]
    Missed {
        /// The row, an index into [`Problem::rows`].
        row: usize,
        /// What is left of it.
        residual: f64,
    },
    /// The rows and the data leave a surface without energy free to move.
    #[error("the conditions do not determine the patch")]
    Undetermined,
    /// The equations are too close to singular to be solved in double precision: weights many
    /// powers of ten apart, or hard rows that nearly follow from one another and ask for more than
    /// that little difference can give.
    #[error("the conditions or their weights differ too much for the fit to be solved closely")]
    Unsolved,
    /// The band solver's own refusal.
    #[error(transparent)]
    Band(#[from] LinearSolveFailure),
}

impl From<spline_space::Refusal> for Refusal {
    fn from(_: spline_space::Refusal) -> Self {
        Self::Invalid("a parameter or a knot vector")
    }
}

type Result<T> = core::result::Result<T, Refusal>;

/// Fit the patch.
pub fn fit(problem: &Problem<'_>) -> Result<Fit> {
    let order = check(problem)?;
    let [u, v] = problem.spaces;
    let layout = Layout::new([u.count(), v.count()], [u.degree(), v.degree()]);
    let unknowns = 3 * layout.points();
    if unknowns > MAX_COORDINATES {
        return Err(Refusal::TooLarge {
            what: "coordinates",
            given: unknowns as u64,
            limit: MAX_COORDINATES as u64,
        });
    }

    // (Before anything else is built: it refuses a band that would take too long.)
    let mut energies = Stiffness::new(layout.points(), layout.band())?;
    let locals = problem
        .rows
        .iter()
        .map(|row| LocalRow::new(row, [u, v], &layout))
        .collect::<Result<Vec<_>>>()?;
    rows::determined(problem.rows, problem.data, [u, v], order)?;
    let data = Data::new(problem.data, [u, v])?;
    let energy = Energy::new([u, v], problem.inside)?;
    energy.add_to(&mut energies, &layout, [problem.bending, problem.variation]);
    let hard = problem.rows.iter().zip(&locals).enumerate();
    let hard = hard.filter(|(_, (row, _))| row.strength == Strength::Hard);
    let hard = hard.map(|(index, (_, local))| (index, local)).collect();
    let (kept, dependent) = independent(hard)?;
    let system = System::new(energies, &layout, &data, problem.rows, &locals, kept)?;
    let x = system.solve()?;
    measured(problem, &locals, &data, &layout, &energy, &x, dependent)
}

/// The net `x` with what it leaves of every condition.
fn measured(
    problem: &Problem<'_>,
    locals: &[LocalRow],
    data: &Data<'_>,
    layout: &Layout,
    energy: &Energy,
    x: &[f64],
    dependent: Vec<usize>,
) -> Result<Fit> {
    let residuals: Vec<f64> = locals
        .iter()
        .map(|row| -row.miss(x, [0.0; 3], 1.0) * row.length)
        .collect();
    let hard = problem.rows.iter().zip(&residuals).enumerate();
    let hard = hard.filter(|(_, (row, _))| row.strength == Strength::Hard);
    let hard: Vec<(usize, f64)> = hard.map(|(k, (_, left))| (k, left.abs())).collect();
    let worst = hard
        .iter()
        .copied()
        .reduce(|a, b| if b.1 <= a.1 { a } else { b });
    let (row, residual) = worst.unwrap_or_default();
    if !(residual <= problem.tolerance) {
        return Err(if dependent.contains(&row) {
            Refusal::Contradiction { row, residual }
        } else {
            Refusal::Missed { row, residual }
        });
    }
    let distances = data.distances(layout, x);
    let points = x.chunks_exact(3);
    let net: Vec<[f64; 3]> = points.filter_map(|p| p.try_into().ok()).collect();
    let [bending, variation] = energy.of(layout, &net);
    let numbers = distances.iter().chain([&bending, &variation]);
    if !numbers.chain(&residuals).all(|x| x.is_finite()) {
        return Err(Refusal::Invalid(
            "the numbers are too large to measure the fit",
        ));
    }
    Ok(Fit {
        net: layout.u_fastest(&net),
        rank: hard.len() - dependent.len(),
        dependent,
        residuals,
        largest_hard: residual,
        data: distances,
        bending,
        variation,
    })
}

/// The problem's numbers and shape; the order of the lowest derivative its energies weigh.
fn check(problem: &Problem<'_>) -> Result<usize> {
    let invalid = |reason| Err(Refusal::Invalid(reason));
    let weights = [problem.bending, problem.variation];
    if weights.iter().any(|w| !w.is_finite() || *w < 0.0) || weights == [0.0; 2] {
        return invalid("the energies' weights are finite, not negative and not both nought");
    }
    if !problem.tolerance.is_finite() || problem.tolerance <= 0.0 {
        return invalid("the tolerance is a finite number above nought");
    }
    for (what, given, limit) in [
        ("rows", problem.rows.len(), MAX_ROWS),
        ("data points", problem.data.len(), MAX_DATA),
    ] {
        if given > limit {
            return Err(Refusal::TooLarge {
                what,
                given: given as u64,
                limit: limit as u64,
            });
        }
    }
    let order = if problem.bending > 0.0 { 2 } else { 3 };
    for space in problem.spaces {
        if !(order..=MAX_DEGREE).contains(&space.degree()) {
            return invalid("the energy needs a degree of 2 (3 for the variation alone) to 7");
        }
        // A knot repeated `degree − order + 2` times leaves a break the energy does not see.
        let repeats = space.degree() - order + 2;
        let inner = space.degree() + 1..space.count();
        let inner = space.knots().get(inner).unwrap_or_default();
        if inner.windows(repeats).any(|w| w.first() == w.last()) {
            return invalid("an interior knot is repeated too often for the energy");
        }
    }
    let on_patch = |uv: [f64; 2]| {
        uv.iter().zip(problem.spaces).all(|(t, space)| {
            let [a, b] = space.domain();
            (a..=b).contains(t)
        })
    };
    if !problem.rows.iter().all(|row| on_patch(row.uv))
        || !problem.data.iter().all(|datum| on_patch(datum.uv))
    {
        return invalid("a parameter is not on the patch");
    }
    if !problem.rows.iter().all(Row::is_valid) {
        return invalid(
            "a row has a number that is not finite, or a weight that is not above nought",
        );
    }
    if !problem.data.iter().all(|datum| {
        datum.point.iter().all(|x| x.is_finite()) && datum.weight.is_finite() && datum.weight > 0.0
    }) {
        return invalid("a data point is not finite, or its weight is not above nought");
    }
    Ok(order)
}

/// One direction of the patch, cut at its knots.
struct Axis {
    spans: Vec<Span>,
    /// Live basis functions on a span.
    live: usize,
}

/// A non-empty knot span.
struct Span {
    /// The first basis function alive on it.
    first: usize,
    /// At each Gauss node, the live functions' derivatives of order 0 … 3 by the parameter on
    /// `[0, 1]`, times the square root of the node's weight.
    nodes: Vec<[Vec<f64>; 4]>,
    /// The integrals of the products of every pair of live functions, for each order.
    products: Vec<[f64; 4]>,
}

impl Axis {
    fn new(space: &Space) -> Result<Self> {
        let live = space.degree() + 1;
        // On `[0, 1]`, where a domain far from nought does not round the nodes.
        let [a, b] = space.domain();
        let knots = space.knots().iter().map(|t| (t - a) / (b - a)).collect();
        let space = Space::new(space.degree(), knots)?;
        let mut spans = Vec::new();
        for ends in space.knots().windows(2) {
            let &[lo, hi] = ends else { continue };
            if lo >= hi {
                continue;
            }
            let (mid, half) = (0.5 * (lo + hi), 0.5 * (hi - lo));
            let mut first = 0;
            let mut nodes = Vec::with_capacity(GAUSS_8.len());
            let mut products = vec![[0.0; 4]; live * live];
            for (node, weight) in GAUSS_8 {
                let root = (weight * half).sqrt();
                let mut at = [const { Vec::new() }; 4];
                for (order, values) in at.iter_mut().enumerate() {
                    (first, *values) = space.basis(mid + half * node, order)?;
                    for x in values.iter_mut() {
                        *x *= root;
                    }
                    let pairs = values
                        .iter()
                        .flat_map(|x| values.iter().map(move |y| x * y));
                    for (product, xy) in products.iter_mut().zip(pairs) {
                        if let Some(product) = product.get_mut(order) {
                            *product += xy;
                        }
                    }
                }
                nodes.push(at);
            }
            spans.push(Span {
                first,
                nodes,
                products,
            });
        }
        Ok(Self { spans, live })
    }
}

/// Both energies of the patch, cell by cell.
struct Energy {
    axes: [Axis; 2],
    /// How much of its energy each cell carries, u fastest.
    shares: Vec<f64>,
}

impl Energy {
    fn new([u, v]: [&Space; 2], inside: Option<&[bool]>) -> Result<Self> {
        let axes = [Axis::new(u)?, Axis::new(v)?];
        let cells = axes.iter().map(|axis| axis.spans.len()).product();
        let shares = match inside {
            None => vec![1.0; cells],
            Some(inside) if inside.len() == cells => inside
                .iter()
                .map(|&inside| if inside { 1.0 } else { OUTSIDE })
                .collect(),
            Some(_) => return Err(Refusal::Invalid("one flag for every knot cell")),
        };
        Ok(Self { axes, shares })
    }

    /// Every knot cell with its share, u fastest.
    fn cells(&self) -> impl Iterator<Item = (&Span, &Span, f64)> {
        let [u, v] = &self.axes;
        let cells = v
            .spans
            .iter()
            .flat_map(|v| u.spans.iter().map(move |u| (u, v)));
        cells
            .zip(&self.shares)
            .map(|((u, v), share)| (u, v, *share))
    }

    fn add_to(&self, stiffness: &mut Stiffness, layout: &Layout, [w2, w3]: [f64; 2]) {
        let [live_u, live_v] = [&self.axes[0], &self.axes[1]].map(|axis| axis.live);
        for (u, v, share) in self.cells() {
            let along = (0..live_u).flat_map(|a| (0..live_u).map(move |c| (a, c)));
            for ((a, c), [u0, u1, u2, u3]) in along.zip(&u.products) {
                let across = (0..live_v).flat_map(|b| (0..live_v).map(move |d| (b, d)));
                for ((b, d), [v0, v1, v2, v3]) in across.zip(&v.products) {
                    let bending = u2 * v0 + 2.0 * (u1 * v1) + u0 * v2;
                    let variation = u3 * v0 + 3.0 * (u2 * v1 + u1 * v2) + u0 * v3;
                    stiffness.add(
                        layout.point(u.first + a, v.first + b),
                        layout.point(u.first + c, v.first + d),
                        share * (w2 * bending + w3 * variation),
                    );
                }
            }
        }
    }

    /// `E₂` and `E₃` of a net over the cells inside, as the sums of squares they are: a product
    /// with the matrix would lose half the digits on a fine net.
    fn of(&self, layout: &Layout, net: &[[f64; 3]]) -> [f64; 2] {
        let mut energies = [0.0; 2];
        for (u, v, share) in self.cells() {
            if share < 1.0 {
                continue;
            }
            for across in &v.nodes {
                // Across v first: what each order there makes of every row of points.
                let rows = across.each_ref().map(|across| {
                    let row = |a: usize| {
                        let points = (0..self.axes[1].live)
                            .filter_map(|b| net.get(layout.point(u.first + a, v.first + b)));
                        blend(across, points)
                    };
                    (0..self.axes[0].live).map(row).collect::<Vec<_>>()
                });
                for along in &u.nodes {
                    let squared = |du: usize, dv: usize| {
                        let (Some(along), Some(row)) = (along.get(du), rows.get(dv)) else {
                            return 0.0;
                        };
                        blend(along, row.iter()).iter().map(|x| x * x).sum::<f64>()
                    };
                    let [bending, variation] = &mut energies;
                    *bending += squared(2, 0) + 2.0 * squared(1, 1) + squared(0, 2);
                    *variation +=
                        squared(3, 0) + 3.0 * (squared(2, 1) + squared(1, 2)) + squared(0, 3);
                }
            }
        }
        energies
    }
}

/// `Σ value·point`.
fn blend<'a>(values: &[f64], points: impl Iterator<Item = &'a [f64; 3]>) -> [f64; 3] {
    let mut sum = [0.0; 3];
    for (value, point) in values.iter().zip(points) {
        for (sum, p) in sum.iter_mut().zip(point) {
            *sum += value * p;
        }
    }
    sum
}

#[cfg(test)]
#[path = "variational_fit_tests.rs"]
mod tests;
