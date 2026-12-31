//! The cage side of a filled sheet's attachments: closed
//! runs and stops, read along a run of an atlas as the `run` module reads an open run.
//!
//! # Closed runs
//!
//! A sheet side with no corner, which [`TSpline::sheet_run`] refused as "not yet built", goes
//! round a ring of charts back to its own part: it is a closed run
//! ([`SheetRun::closed`]), from its anchor round to itself. The anchor is where the run's named part
//! (its lowest chart, the `run` notes) starts in that chart's own value: a join point of the ring,
//! deterministic whatever part names the run. Its parameter runs from the anchor's value `u_0` to
//! `u_0 + P`, `P` the run's length in knot units; both ends are the anchor. Its columns are the
//! edge row's points round the loop, the anchor's once.
//!
//! **Its knot vector is periodic**: no padding, since it has no end. The run's B-spline of degree
//! `p = 2h + 1` at column `a` has the knots `u_(a−h−1) … u_(a+h+1)` read round the loop (each
//! value past the anchor one period on or back), which is the extended chart's own function there
//! (the ring rule keeps at least `p + 2` crossings round, so no function meets itself). It is
//! evaluated as the unclamped spline on `t_(−p) … t_(n+p)`, `t_i = u_(i mod n) + P ⌊i/n⌋`, whose
//! function `j` is column `j − h` round the loop ([`Periodic`]). The band rule/ is checked
//! part by part on the parts' extended charts as for an open run.
//!
//! **Stations: the `n` knots only.** One station per column; the span middles are not taken, since
//! for an even `n` the uniform cubic's symbol there, `(1, 23, 23, 1)/48`, vanishes at `ω = −1`, while
//! at the knots it is `(1, 4, 1)/6`, `(4 + 2 cos ω)/6 ≥ 1/3`, never 0. That symbol covers uniform
//! knots; for any spacing, a periodic spline of odd degree interpolating at its knots exists and is
//! unique (Ahlberg, Nilson and Walsh, *The Theory of Splines and Their Applications*, 1967, the
//! periodic splines of odd degree; Schoenberg's cardinal case at uniform knots), so the cyclic
//! collocation matrix `M` is invertible and `MᵀM` positive definite.
//!
//! **The solve.** `MᵀM` couples two columns only where both functions live at one station, at most
//! `p` apart round the loop. With the first `p` columns shared, no two other columns are coupled
//! through the anchor, so they form one banded block: [`Normal::blocks`] eliminates it onto the
//! `p` shared columns by its Schur complement (`p × p`, dense) and [`Normal::solve_columns`] solves
//! every coordinate and order with one factorisation. That is the banded solve with a rank-`p`
//! correction, linear in the columns. Like the open run's fit (the `attach` notes, The fit), it
//! solves the normal equations, which square `M`'s condition number: a cage's knots round a ring
//! are its charts' lines, one spacing per chart before refinement and halved by each refinement,
//! so the spacings' ratios, and with them `M`'s condition, stay those of an open run's, which the
//! same solver takes. A pivot that fails is refused as the open fit's is. Then each column's rows
//! are solved from the coefficients exactly as on an open run.
//!
//! # Stops
//!
//! A stop pins a join point of the run (a chart's corner, [`StopPin::Corner`]) or a chart line
//! crossing the run (a passed reflex vertex's knot, [`StopPin::Line`]) to a vertex of the chain:
//! [`TSpline::run_stops`] gives each stop's run parameter, and the chain's vertices are placed with
//! arc length proportional between the stops (the kernel's `chain::split_points_pinned`), each edge's
//! map affine.
//!
//! # Certificates
//!
//! The band rule as the `run` module checks it, on the functions; the open fit's square banded
//! systems (Schoenberg–Whitney at its stations) and the closed one's cyclic system, positive
//! definite when its collocation is invertible (a pivot failure is refused as the open fit's is).
//!
//! # Refusals
//!
//! A stop on a chart or corner the atlas lacks, off the run, or two stops out of order along it:
//! `Invalid`, naming the stop. `Unsupported`: a closed run of even degree along (every cage here is
//! odd), or with fewer columns than its degree and one (the atlas's ring rule makes at least
//! `p + 2`, so no valid cage reaches it). Nothing else for valid input.
//!
//! # Work
//!
//! Linear in the run's columns: the basis, the banded block's factorisation (`O(n p²)`) and the
//! `p × p` complement's, bounded by the ordered solve's `MAX_COORDINATES`; no loop depends on the
//! data otherwise.
//!
//! Not upstream. Deviations: none.

use super::super::{grid_domain, invalid, Dir, Side, SplineError, SplineResult, TSpline};
use super::run::SheetRun;
use super::{piece_orders_at, solve_error, FitOrders, FitStrip, Own, PieceOrder};
use crate::basis::basis_derivatives;
use crate::ordered_solve::Normal;
use cad_geom::bezier::HPoint;
use cad_values::Vec3;

/// A closed run's B-splines along it (module notes): `n` columns at `u_0 < … < u_(n−1)`, period
/// `P = u_n − u_0`, degree `p = 2h + 1`, read as the unclamped spline on `t_(−p) … t_(n+p)`.
pub(super) struct Periodic {
    ext: Vec<f64>,
    degree: usize,
    n: usize,
    h: usize,
}

impl Periodic {
    /// From `knots`, the run's column values `u_0 < … < u_(n−1)` and its end `u_n = u_0 + P`.
    /// Refused: an even degree, fewer than `p + 1` columns, values out of order or not finite.
    pub(super) fn new(knots: &[f64], degree: usize) -> SplineResult<Self> {
        if degree % 2 == 0 {
            return Err(SplineError::Unsupported(format!(
                "a closed run of degree {degree} along it (odd degrees)"
            )));
        }
        let n = knots.len().saturating_sub(1);
        // (the atlas's ring rule makes at least `p + 2` squares round a ring: no valid cage has
        // fewer columns here)
        if n < degree + 1 {
            return Err(SplineError::Unsupported(format!(
                "a closed run of {n} columns round a ring for degree {degree} (at least {})",
                degree + 1
            )));
        }
        if knots
            .windows(2)
            .any(|w| matches!(w, [a, b] if !(a < b && a.is_finite() && b.is_finite())))
        {
            return invalid("the knots round a closed run are out of order");
        }
        let (Some(&first), Some(&end)) = (knots.first(), knots.last()) else {
            return invalid("a closed run with no knots");
        };
        let period = end - first;
        if !(period > 0.0 && period.is_finite()) {
            return invalid("a closed run of no length");
        }
        let at = |i: usize| {
            knots
                .get(i)
                .copied()
                .ok_or_else(|| SplineError::Invalid("a closed run's knot is missing".into()))
        };
        let mut ext = Vec::new();
        for i in 0..=(n + 2 * degree) {
            // t_(i − p)
            let t = if i < degree {
                at(n - degree + i)? - period
            } else if i < n + degree {
                at(i - degree)?
            } else if i == n + degree {
                end
            } else {
                at(i - degree - n)? + period
            };
            ext.push(t);
        }
        if ext.windows(2).any(|w| matches!(w, [a, b] if !(a < b))) {
            return invalid("the knots round a closed run are out of order");
        }
        Ok(Self {
            ext,
            degree,
            n,
            h: degree / 2,
        })
    }

    /// The columns alive at `u` (in `[u_0, u_n]`) with their B-spline's value and derivatives up to
    /// `order` (element `k` the `k`-th), each column once, in the order of the spline's functions.
    pub(super) fn basis(&self, u: f64, order: usize) -> Option<Vec<(usize, Vec<f64>)>> {
        let (first, ders) =
            basis_derivatives(&self.ext, self.degree, self.n + self.degree, u, order)?;
        let mut out: Vec<(usize, Vec<f64>)> = Vec::new();
        for (i, d) in ders.into_iter().enumerate() {
            let j = first + i;
            let column = if j < self.h {
                j + self.n - self.h
            } else if j - self.h >= self.n {
                j - self.h - self.n
            } else {
                j - self.h
            };
            match out.iter_mut().find(|(c, _)| *c == column) {
                Some((_, sum)) => {
                    for (s, x) in sum.iter_mut().zip(&d) {
                        *s += x;
                    }
                }
                None => out.push((column, d)),
            }
        }
        Some(out)
    }
}

/// The orders of a closed strip's columns and stations from its pieces (`(interval of the run's
/// parameter, order)`), as the open strip's are read: a column's the highest
/// order of the pieces its function's support meets round the loop (the pieces read a period back
/// and on too), a station's the highest of the pieces that hold it, the anchor's held by the first
/// piece and the last. `knots` are the run's column values and its end.
///
/// Refused: [`Periodic::new`]'s refusals.
pub(super) fn closed_fit_orders(
    knots: &[f64],
    degree: usize,
    pieces: &[PieceOrder],
) -> SplineResult<FitOrders> {
    let periodic = Periodic::new(knots, degree)?;
    let (Some(&first), Some(&end)) = (knots.first(), knots.last()) else {
        return invalid("a closed run with no knots");
    };
    let period = end - first;
    let shifts = [-period, 0.0, period];
    let n = periodic.n;
    let mut columns = vec![0usize; n];
    for j in 0..n + degree {
        let (Some(&s0), Some(&s1)) = (periodic.ext.get(j), periodic.ext.get(j + degree + 1)) else {
            continue;
        };
        let column = if j < periodic.h {
            j + n - periodic.h
        } else if j - periodic.h >= n {
            j - periodic.h - n
        } else {
            j - periodic.h
        };
        if let Some(slot) = columns.get_mut(column) {
            *slot = (*slot).max(piece_orders_at(pieces, [s0, s1], &shifts)?);
        }
    }
    // the anchor's station is held by the first piece at the run's start and by the last at its
    // end, the anchor one period on (read there exactly, not by a shift)
    let stations = closed_stations(knots)
        .into_iter()
        .map(|x| -> SplineResult<usize> {
            let here = piece_orders_at(pieces, [x, x], &[0.0])?;
            if x == first {
                Ok(here.max(piece_orders_at(pieces, [end, end], &[0.0])?))
            } else {
                Ok(here)
            }
        })
        .collect::<SplineResult<Vec<usize>>>()?;
    Ok(FitOrders::PerColumn { columns, stations })
}

/// A closed run's stations (module notes): its `n` column values, the end (the anchor again) left
/// out.
pub(super) fn closed_stations(knots: &[f64]) -> Vec<f64> {
    let n = knots.len().saturating_sub(1);
    knots.get(..n).map(<[f64]>::to_vec).unwrap_or_default()
}

/// A closed run's column coefficients `α_j,a` (the `attach` notes, The fit, step 1) for the orders
/// `0..=order`: the targets `A_j` interpolated at the stations in the periodic space, by the normal
/// equations of the cyclic collocation, one factorisation for every coordinate and order.
pub(super) fn interpolate_closed(
    strip: &FitStrip<'_>,
    stations: &[f64],
    column_weights: &[[f64; 3]],
    jets: &[[[f64; 3]; 3]],
    order: usize,
    own: &Own<'_>,
    name: &str,
) -> SplineResult<Vec<Vec<Vec3>>> {
    let periodic = Periodic::new(strip.knots, strip.degree)?;
    let count = periodic.n;
    // The cyclic normal matrix couples columns at most `p` apart round the loop: with the first
    // `p` columns shared, the others are one banded patch (module notes).
    let owner: Vec<Option<usize>> = (0..count)
        .map(|a| if a < strip.degree { None } else { Some(0) })
        .collect();
    let mut normal = Normal::blocks(owner).map_err(solve_error)?;
    let mut sums: Vec<Vec<Vec3>> = (0..=order).map(|_| vec![Vec3::ZERO; count]).collect();
    for (s, (&x, jet)) in stations.iter().zip(jets).enumerate() {
        let basis = periodic
            .basis(x, 0)
            .ok_or_else(|| SplineError::Invalid(format!("no basis at station {x} of {name}")))?;
        let n: Vec<(usize, f64)> = basis
            .iter()
            .map(|(a, d)| (*a, d.first().copied().unwrap_or(0.0)))
            .collect();
        let mut wj = [0.0; 3];
        for &(a, na) in &n {
            if let Some(cw) = column_weights.get(a) {
                for (slot, c) in wj.iter_mut().zip(cw) {
                    *slot += na * c;
                }
            }
        }
        let [w0, w1, w2] = wj;
        let [s0, s1, s2] = (*jet).map(Vec3::from);
        let mut targets = [
            s0 * w0,
            s1 * w0 + s0 * w1,
            s2 * w0 + s1 * (2.0 * w1) + s0 * w2,
        ];
        if own.mixed() {
            own.keep(strip, s, &n, &mut targets)?;
        }
        for &(a, na) in &n {
            for &(b, nb) in &n {
                normal.add(a, b, na * nb);
            }
            for (sum, target) in sums.iter_mut().zip(targets) {
                if let Some(slot) = sum.get_mut(a) {
                    *slot += target * na;
                }
            }
        }
    }
    let mut columns: Vec<Vec<f64>> = Vec::new();
    for sum in &sums {
        columns.push(sum.iter().map(|v| v.x).collect());
        columns.push(sum.iter().map(|v| v.y).collect());
        columns.push(sum.iter().map(|v| v.z).collect());
    }
    let solved = normal.solve_columns(&columns).map_err(solve_error)?;
    let mut alpha = Vec::new();
    for xyz in solved.chunks_exact(3) {
        let [xs, ys, zs] = xyz else {
            return invalid(format!("the interpolation of {name} lost a coordinate"));
        };
        alpha.push(
            xs.iter()
                .zip(ys)
                .zip(zs)
                .map(|((x, y), z)| Vec3::new(*x, *y, *z))
                .collect(),
        );
    }
    Ok(alpha)
}

/// The homogeneous sum of `row`'s points (indices into `ctrl`) with a closed run's B-splines at `u`
/// (its run parameter, in `[u_0, u_n]`), `knots` the run's column values and its end.
pub(super) fn closed_row_sum(
    knots: &[f64],
    degree: usize,
    row: &[usize],
    ctrl: &[HPoint],
    u: f64,
    name: &str,
) -> SplineResult<HPoint> {
    let periodic = Periodic::new(knots, degree)?;
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return invalid(format!("{name} has too few knots"));
    };
    if !(lo..=hi).contains(&u) {
        return invalid(format!("{u} is not on {name}"));
    }
    let basis = periodic
        .basis(u, 0)
        .ok_or_else(|| SplineError::Invalid(format!("no basis at {u} on {name}")))?;
    let mut sum = HPoint::ZERO;
    for (a, d) in &basis {
        let control = row.get(*a).and_then(|&g| ctrl.get(g));
        if let (Some(&n), Some(h)) = (d.first(), control) {
            sum += *h * n;
        }
    }
    Ok(sum)
}

/// Where a stop is on the cage: a corner of its chart (0 at `(s₀, t₀)`, 1 at
/// `(s₁, t₀)`, 2 at `(s₁, t₁)`, 3 at `(s₀, t₁)`, the chart's domain corners), or the chart's line
/// `index` crossing its side `side` (a value of the lines along that side, `s` for `T` sides).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopPin {
    /// A corner of the chart: a join point of the run (or the anchor of a closed run).
    Corner(usize),
    /// A line of the chart crossing the run at its side: a passed reflex vertex's knot.
    Line(Side, usize),
}

/// A stop (module notes, Stops): a place of the cage on a run, named by its chart as an
/// attachment's stops are saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    /// The chart.
    pub chart: usize,
    /// Where on the chart.
    pub pin: StopPin,
}

impl TSpline {
    /// Each stop's parameter along `run` (module notes, Stops), in the stops' order, which must
    /// be the run's: a corner on two parts of the run (the corner of a run meeting itself) is read
    /// on the first. Refused: a chart the cage lacks, a corner past 3, a line past the chart's
    /// lines, a stop off the run, and two stops out of order along it.
    pub fn run_stops(&self, run: &SheetRun, stops: &[Stop]) -> SplineResult<Vec<f64>> {
        let mut out: Vec<f64> = Vec::new();
        for (k, stop) in stops.iter().enumerate() {
            let mesh = self.chart_mesh(stop.chart).ok_or_else(|| {
                SplineError::Invalid(format!("stop {k}: no chart {}", stop.chart))
            })?;
            let [[s0, s1], [t0, t1]] = grid_domain(&mesh.grid);
            let found = match stop.pin {
                StopPin::Corner(c) => {
                    let (s, t) = match c {
                        0 => (s0, t0),
                        1 => (s1, t0),
                        2 => (s1, t1),
                        3 => (s0, t1),
                        _ => {
                            return invalid(format!(
                                "stop {k}: chart {}'s corner {c} (corners 0 to 3)",
                                stop.chart
                            ))
                        }
                    };
                    run.parts
                        .iter()
                        .filter(|p| p.chart == stop.chart)
                        .find_map(|p| {
                            let (on, w) = match p.side {
                                Side::S0 => (s == s0, t),
                                Side::S1 => (s == s1, t),
                                Side::T0 => (t == t0, s),
                                Side::T1 => (t == t1, s),
                            };
                            let [lo, hi] = p.along;
                            (on && (w == lo || w == hi)).then(|| p.in_run(w))
                        })
                }
                StopPin::Line(side, index) => {
                    let lines = match side.along() {
                        Dir::S => mesh.s_knots(),
                        Dir::T => mesh.t_knots(),
                    };
                    let w = lines.get(index).copied().ok_or_else(|| {
                        SplineError::Invalid(format!(
                            "stop {k}: chart {} has no line {index} along its side {side:?}",
                            stop.chart
                        ))
                    })?;
                    run.part_of(stop.chart, side).and_then(|p| {
                        let [lo, hi] = p.along;
                        (lo <= w && w <= hi).then(|| p.in_run(w))
                    })
                }
            };
            let Some(u) = found else {
                return invalid(format!(
                    "stop {k} (chart {}, {:?}) is not on chart {}'s side {:?}",
                    stop.chart, stop.pin, run.chart, run.side
                ));
            };
            if out.last().is_some_and(|&before| !(before < u)) {
                return invalid(format!(
                    "stop {k} comes before the stop ahead of it along chart {}'s side {:?}",
                    run.chart, run.side
                ));
            }
            out.push(u);
        }
        Ok(out)
    }
}
