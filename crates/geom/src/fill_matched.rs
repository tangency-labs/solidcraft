//! Filling a closed loop with one height field that meets the faces beside the loop with G1 or
//! G2: the surface of [`crate::fill::fill_loop`] (a bicubic B-spline height field over the loop's
//! plane, so its parameters are plane coordinates and every edge's pcurve is the edge projected
//! onto that plane, exactly), fitted to the faces' derivatives as well as to the loop.
//!
//! The formulation (Piegl & Tiller, *The NURBS Book*, §9.4.1 least squares; do Carmo,
//! *Differential Geometry of Curves and Surfaces*, §3-3 for the second fundamental form of a
//! graph):
//!
//! - **The plane and grid** are [`crate::fill::fill_loop`]'s: the surface is
//!   `S(u, v) = o + u·x + v·y + h(u, v)·n` with `h` a bicubic B-spline on a uniform grid over the
//!   projected loop's box, the heights its unknowns.
//! - **The conditions** at each station (a point of the loop with the face beside it) are linear
//!   in the heights, since every quantity of a graph is a derivative of `h`:
//!   - G0: `h(u, v)` is the station's height.
//!   - G1: the face's unit normal `N` (turned to `n`'s side) is the graph's when
//!     `h_u = −N·x / N·n` and `h_v = −N·y / N·n`.
//!   - G2: with G1, the surfaces share the curve and its tangent plane, so they agree to the
//!     second order exactly when their normal curvatures across the curve agree: along the
//!     direction `w` the face leaves the loop in (`a = w·x`, `b = w·y`),
//!     `(a² h_uu + 2ab h_uv + b² h_vv) · N·n = κ`, `κ` the face's normal curvature along `w`
//!     (its curvature vector `bend` against `N`).
//!
//!   Each row is weighed to a length on the grid's scale (the G1 rows times a cell, the G2 rows
//!   times a cell squared), and the heights minimise their squared misfit plus a small multiple
//!   of the thin-plate energy ([`FAIRNESS`]), which decides what the conditions leave free.
//! - **At a corner** of the loop the two faces' conditions meet, and where their curvatures
//!   across the corner differ (a round ending on a plane: the round's section has the round's
//!   curvature where it reaches the plane, which is flat across its own curve) no surface is G2
//!   to both there: the surface's curvature is continuous, and has to pass from one face's to the
//!   other's. A plane's G2 with G1 makes the surface flat to the second order all along its
//!   curve, so the passage is a stiff one, and asked over a few cells it pulls the surface off
//!   the loop along the whole side. The corner's own station holds the position only; the G2
//!   rows fade in over [`FADE_SHARE`] of the run from each corner to the next (a smoothstep of
//!   the distance along the loop), a stretch of the loop's own, which finer grids then resolve,
//!   and hold everywhere else. G1 rows fade likewise from a corner whose faces' tangent planes
//!   disagree (`clash`), where no surface is G1 to both.
//! - **Grids** of 4 to [`MAX_MATCHED_SPANS`] spans across the box's longer side are tried in turn,
//!   with denser sampling when a grid's cells are finer than twice the stations' step: the first
//!   whose surface is within `tol` of every station, whose normal is within `angle_tol` of the
//!   face's at every G1/G2 station clear of clashing corners, and whose normal curvature across
//!   the loop is within `curvature_tol` of the face's at every G2 station clear of the corners'
//!   fades, is the fill. One the stock weights refuse is searched once more with the curvature
//!   rows weighed harder ([`CURVATURE_RESCUE`]). Otherwise "not supported yet", with how close
//!   the best grid came.
//!
//! A loop that is not the boundary of a height field over its plane, or a face beside it that
//! stands along the plane's normal, is refused, never filled with wrong geometry. Input is
//! hostile: sizes are capped and every evaluation checked; nothing here panics.

use crate::bspline::{SplineError, SplineResult, invalid};
use crate::fill::{Grid, LoopFill, LoopFrame, MAX_LOOP_POINTS, SMOOTHNESS, check_projectable, loop_frame};
use crate::fill_general::Station;
use crate::fill_solve::Band;
use crate::prelude::*;
use cad_geom::det::DetMath;
use cad_values::Vec3;

/// Most spans of the height field across the box's longer side.
pub const MAX_MATCHED_SPANS: usize = 128;
/// Fewest spans (the first grid tried).
const MIN_SPANS: usize = 4;
/// The share of the run from a corner to the next over which the conditions the corner cannot
/// hold fade in.
pub const FADE_SHARE: f64 = 0.15;
/// The thin-plate energy's weight per fitted station: a thousand times
/// [`crate::fill::fill_loop`]'s. Its fill only passes through points, which leave the inside to
/// the energy alone; here the slope and curvature rows also act a little way inside the loop,
/// and with the weaker energy they pull the surface up past a plane it is G2 to, a millimetre or
/// two in from the plane's curve (by 0.06 at a box corner's r5 rounds set back 8). This weight
/// keeps it under the plane but where it passes from a round's curvature to the plane's, and
/// costs the loop little (2e-5 mm, 0.025° and 4e-4 per mm there).
const FAIRNESS: f64 = 1e3 * SMOOTHNESS;
/// A face beside the loop whose normal is closer than this cosine to square with the plane's
/// stands along the plane's normal: the height field cannot be tangent to it.
const MIN_NORMAL_COS: f64 = 0.05;

/// When the stock weights refuse a loop, its search runs once more with the curvature rows
/// weighed this much harder ([`FAIRNESS`] and the position and tangent rows unchanged): the
/// fairness energy gives way on the curvature across the loop, so a fill the stock weights miss
/// a tolerance by a little meets it with the curvature rows stronger. Only a refused loop is
/// retried, so a fill the stock weights build is untouched.
const CURVATURE_RESCUE: f64 = 4.0;

/// How near ([`Band::backward_error`]) an earlier loop's heights have to solve this loop's own
/// equations to be its fill. On a box corner's 64 x 64 grid a loop's own solution leaves 2e-11,
/// another corner's heights as much, and 8e-11 where the points are 1e-11 off, which moves no
/// height by more than 1e-9 and the surface at the loop by 2e-11.
const SAME_FILL: f64 = 1e-9;

/// What [`fill_matched`] is asked for.
#[derive(Clone, Copy, Debug)]
pub struct MatchedSpec {
    /// How far the surface may be from the loop.
    pub tol: f64,
    /// How far (radians) its normal may turn from a G1/G2 neighbour's.
    pub angle_tol: f64,
    /// How far (1/length) its normal curvature across the loop may be from a G2 neighbour's,
    /// clear of the corners' fades.
    pub curvature_tol: f64,
}

/// The fill and what it achieved.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchedFill {
    /// The height field, its plane and its deviation from the loop (no crown).
    pub fill: LoopFill,
    /// The largest angle (radians) between the surface's normal and a neighbour's at the G1/G2
    /// stations held to the angle tolerance, and at any G1/G2 station.
    pub normal_deviation: f64,
    pub normal_deviation_all: f64,
    /// The largest difference (1/length) between the surface's normal curvature across the
    /// loop and the neighbour's, at the G2 stations clear of the corners' fades, and at any G2
    /// station.
    pub curvature_mismatch: f64,
    pub curvature_mismatch_all: f64,
    /// Spans of the grid each way, and stations sampled.
    pub spans: [usize; 2],
    pub stations: usize,
    /// The control points' heights over the plane (i fastest), and how many times their stock
    /// weight the curvature rows had.
    heights: Vec<f64>,
    bias: f64,
}

/// Fill the closed loop of `sides` sides with one height field meeting each station's face as
/// its `across` asks (see the module documentation). `stations(k, ts)` samples side `k` at the
/// parameters `ts` (0 at its start, which is where side `k − 1` ends, towards 1 at its end); a
/// station at `t = 0` marked `corner` is a corner of the loop.
pub fn fill_matched(
    sides: usize,
    stations: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Station>, String>,
    spec: &MatchedSpec,
) -> SplineResult<MatchedFill> {
    fill_matched_like(sides, stations, spec, None)
}

/// [`fill_matched`] of a loop that may be `like`'s in another place, as a box's corners are: where
/// the heights of `like` solve this loop's own equations as well as a solve of them does
/// ([`SAME_FILL`]), they are its fill, checked at its own stations. Any other loop is searched.
pub fn fill_matched_like(
    sides: usize,
    stations: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Station>, String>,
    spec: &MatchedSpec,
    like: Option<&MatchedFill>,
) -> SplineResult<MatchedFill> {
    if sides == 0 || sides.saturating_mul(16) > MAX_LOOP_POINTS / 2 {
        return Err(SplineError::TooLarge(format!("a loop of {sides} sides (at most {})", MAX_LOOP_POINTS / 32)));
    }
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !(positive(spec.tol) && positive(spec.angle_tol) && positive(spec.curvature_tol)) {
        return invalid("the fill tolerances must be positive");
    }
    let mut sample = |ts: &[f64]| -> SplineResult<Vec<Vec<Station>>> {
        (0..sides)
            .map(|k| {
                let got = stations(k, ts).map_err(SplineError::Invalid)?;
                if got.len() == ts.len() && got.iter().all(finite_station) {
                    Ok(got)
                } else {
                    Err(SplineError::Invalid(format!("side {k} has no finite stations")))
                }
            })
            .collect()
    };
    if let Some(fill) = like.and_then(|like| moved_fill(&mut sample, sides, spec, like)) {
        return Ok(fill);
    }
    let mut best = Shortfall::default();
    // Each sampling's fitted and checked stations, read once: the second search takes the first's.
    let mut rounds: Vec<[Vec<Vec<Station>>; 2]> = Vec::new();
    // The stock weights first. A loop they refuse gets one more search with the curvature rows
    // weighed [`CURVATURE_RESCUE`] times harder: the fairness energy gives way on the curvature
    // across the loop, so a fill the stock weights refuse by a little meets every tolerance with
    // the curvature rows stronger. A fill the stock weights build never reaches the retry, so it
    // is bit for bit the fill the stock weights made.
    for bias in [1.0, CURVATURE_RESCUE] {
        let mut per = 16usize;
        let mut level = MIN_SPANS;
        for round in 0usize.. {
            if rounds.len() <= round {
                let fit = match rounds.last() {
                    None => sample(&(0..per).map(|i| i as f64 / per as f64).collect::<Vec<_>>())?,
                    Some([fit, check]) => fit.iter().zip(check).map(|(f, c)| f.iter().zip(c).flat_map(|(a, b)| [*a, *b]).collect()).collect(),
                };
                let check = sample(&(0..per).map(|i| (i as f64 + 0.5) / per as f64).collect::<Vec<_>>())?;
                rounds.push([fit, check]);
            }
            let Some([fit, check]) = rounds.get(round) else { break };
            let all = in_order(fit, check);
            match fit_round(&all, spec, level, bias)? {
                Round::Done(fill) => return Ok(*fill),
                Round::Denser(s, at) => {
                    best = best.min(s);
                    level = at;
                }
                Round::Exhausted(s) => {
                    best = best.min(s);
                    break;
                }
            }
            if all.len() * 2 > MAX_LOOP_POINTS {
                break;
            }
            per *= 2;
        }
    }
    Err(SplineError::Unsupported(format!(
        "filling this loop with one surface meeting its neighbours: the closest fit stays {:e} off the loop (tolerance {:e}), turns {:.4}° from \
         its neighbours (tolerance {:.4}°) and misses their curvature by {:e} (tolerance {:e})",
        best.deviation,
        spec.tol,
        best.angle.to_degrees(),
        spec.angle_tol.to_degrees(),
        best.curvature,
        spec.curvature_tol
    )))
}

/// The loop in order: fitted and checked stations alternating, side by side.
fn in_order(fit: &[Vec<Station>], check: &[Vec<Station>]) -> Vec<(Station, bool)> {
    fit.iter().zip(check).flat_map(|(f, c)| f.iter().zip(c).flat_map(|(a, b)| [(*a, true), (*b, false)])).collect()
}

/// The heights of `like` as the fill of this loop ([`fill_matched_like`]). A loop moved by a
/// rotation or a mirror has its plane, its first axis and its grid moved with it ([`loop_frame`]);
/// only which way the normal and the second axis point may differ, so each way is tried.
fn moved_fill(
    sample: &mut dyn FnMut(&[f64]) -> SplineResult<Vec<Vec<Station>>>,
    sides: usize,
    spec: &MatchedSpec,
    like: &MatchedFill,
) -> Option<MatchedFill> {
    let per = like.stations / (2 * sides);
    if per == 0 || per * 2 * sides != like.stations {
        return None;
    }
    // (what a sampling refuses here, the search refuses in its turn)
    let mut at = |shift: f64| sample(&(0..per).map(|i| (i as f64 + shift) / per as f64).collect::<Vec<_>>()).ok();
    let (fit, check) = (at(0.0)?, at(0.5)?);
    let on = Layout::new(&in_order(&fit, &check)).ok()?;
    let spans = on.spans(like.spans.into_iter().max()?);
    if spans != like.spans || !on.holds(spans) {
        return None;
    }
    let grid = Grid::new(spans, on.lo, on.hi);
    let [cu, cv] = grid.count;
    if like.heights.len() != cu * cv {
        return None;
    }
    let mut own: Option<(Near, Vec<f64>)> = None;
    for turned in [false, true] {
        for up in [1.0, -1.0] {
            let line = |j: usize| if turned { cv - 1 - j } else { j };
            let heights: Vec<f64> = (0..cv).flat_map(|j| like.heights.iter().skip(line(j) * cu).take(cu)).map(|h| h * up).collect();
            let got = achieved(&grid, &heights, &on.rows, &on.frame).ok()?;
            if !meets(&got, spec) {
                continue;
            }
            if own.is_none() {
                let mut near = Near::new(cu, cu * cv)?;
                let rhs = equations(&grid, &on.rows, like.bias, &mut |r, s, v| near.add(r, s, v)).ok()?;
                own = Some((near, rhs));
            }
            let (near, rhs) = own.as_ref()?;
            if near.backward_error(&heights, rhs) <= SAME_FILL {
                return on.fill(&grid, heights, got, spans, like.bias).ok();
            }
        }
    }
    None
}

fn finite_station(s: &Station) -> bool {
    s.p.is_finite() && s.across.is_none_or(|a| a.leave.is_finite() && a.normal.is_finite() && a.bend.is_none_or(|b| b.is_finite()))
}

/// How close a grid came.
#[derive(Clone, Copy, Debug)]
struct Shortfall {
    deviation: f64,
    angle: f64,
    curvature: f64,
}

impl Default for Shortfall {
    fn default() -> Shortfall {
        Shortfall { deviation: f64::INFINITY, angle: f64::INFINITY, curvature: f64::INFINITY }
    }
}

impl Shortfall {
    /// The closer of two, by how many times its tolerance each misses.
    fn min(self, other: Shortfall) -> Shortfall {
        let worst = |s: &Shortfall| s.deviation + s.angle + s.curvature;
        if worst(&other) < worst(&self) { other } else { self }
    }
}

enum Round {
    Done(Box<MatchedFill>),
    /// Denser sampling is needed for the grid of this level (the coarser ones fell short).
    Denser(Shortfall, usize),
    Exhausted(Shortfall),
}

/// A station as the fit takes it: its place over the plane, its height, and what the face beside
/// it asks there, in the plane's terms.
struct Row {
    q: [f64; 2],
    h: f64,
    fitted: bool,
    /// G1: the height field's gradient there, and the face's unit normal on `n`'s side.
    gradient: Option<([f64; 2], Vec3)>,
    /// G2: the leave direction's plane components `(a, b)` and the second derivative of `h`
    /// along them, `κ / N·n`, with `κ` itself.
    curvature: Option<([f64; 2], f64, f64)>,
    /// How near the station is to a corner, and to a clashing corner: its distance along the
    /// loop to the nearer of the two around it, as a share of the run between them (0 at a
    /// corner, ½ midway; 1 with no corner).
    to_corner: f64,
    to_clash: f64,
    corner: bool,
}

/// The stations in the plane `f`'s terms, with their distances to the corners along the loop.
fn rows(all: &[(Station, bool)], f: &LoopFrame) -> SplineResult<Vec<Row>> {
    let m = all.len();
    // Arc length along the loop (chords), and where its corners are.
    let mut s = vec![0.0f64; m + 1];
    for k in 0..m {
        let (Some((a, _)), Some((b, _))) = (all.get(k), all.get((k + 1) % m)) else { return invalid("stations") };
        let next = s.get(k).copied().unwrap_or(0.0) + a.p.dist(b.p);
        if let Some(slot) = s.get_mut(k + 1) {
            *slot = next;
        }
    }
    let total = s.get(m).copied().unwrap_or(0.0);
    if !(total > 0.0 && total.is_finite()) {
        return invalid("the loop has no length");
    }
    let at = |k: usize| s.get(k).copied().unwrap_or(0.0);
    let corners: Vec<f64> = (0..m).filter(|&k| all.get(k).is_some_and(|(st, _)| st.corner)).map(at).collect();
    let clashes: Vec<f64> = (0..m).filter(|&k| all.get(k).is_some_and(|(st, _)| st.clash)).map(at).collect();
    let share = |list: &[f64], x: f64| {
        if list.is_empty() {
            return 1.0;
        }
        let back = list.iter().map(|c| (x - c).rem_euclid(total)).fold(f64::INFINITY, f64::min);
        let ahead = list.iter().map(|c| (c - x).rem_euclid(total)).filter(|d| *d > 0.0).fold(total, f64::min);
        let run = back + ahead;
        if run > 0.0 { back.min(ahead) / run } else { 0.0 }
    };
    let mut out = Vec::with_capacity(m);
    for (k, (st, fitted)) in all.iter().enumerate() {
        let d = st.p - f.o;
        let q = [d.dot(f.x), d.dot(f.y)];
        let mut gradient = None;
        let mut curvature = None;
        if let Some(a) = st.across {
            let normal = a.normal.normalized().ok_or_else(|| SplineError::Invalid("a neighbour's normal has no direction".into()))?;
            let side = if normal.dot(f.n) >= 0.0 { 1.0 } else { -1.0 };
            let nn = normal * side;
            let c = nn.dot(f.n);
            if !(c > MIN_NORMAL_COS) {
                return Err(SplineError::Unsupported("filling a loop beside a face that stands along the fill's normal".into()));
            }
            gradient = Some(([-nn.dot(f.x) / c, -nn.dot(f.y) / c], nn));
            if let Some(bend) = a.bend {
                let kappa = bend.dot(nn);
                let w = a.leave;
                curvature = Some(([w.dot(f.x), w.dot(f.y)], kappa / c, kappa));
            }
        }
        out.push(Row {
            q,
            h: d.dot(f.n),
            fitted: *fitted,
            gradient,
            curvature,
            to_corner: share(&corners, at(k)),
            to_clash: share(&clashes, at(k)),
            corner: st.corner,
        });
    }
    Ok(out)
}

/// The smoothstep `3t² − 2t³` of `share / FADE_SHARE` (1 from [`FADE_SHARE`] on).
fn fade(share: f64) -> f64 {
    let t = (share / FADE_SHARE).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The height field's derivatives at `q`: `[h, h_u, h_v, h_uu, h_uv, h_vv]`.
fn derivatives(grid: &Grid, heights: &[f64], q: [f64; 2]) -> Option<[f64; 6]> {
    let cu = *grid.count.first()?;
    let mut out = [0.0; 6];
    for (slot, (ru, rv)) in out.iter_mut().zip([(0, 0), (1, 0), (0, 1), (2, 0), (1, 1), (0, 2)]) {
        let (i0, bu) = grid.basis_derivative(0, q[0], ru)?;
        let (j0, bv) = grid.basis_derivative(1, q[1], rv)?;
        let mut s = 0.0;
        for (b, wv) in bv.iter().enumerate() {
            for (a, wu) in bu.iter().enumerate() {
                s += wu * wv * heights.get((j0 + b) * cu + i0 + a)?;
            }
        }
        *slot = s;
    }
    out.iter().all(|x| x.is_finite()).then_some(out)
}

/// The upper half of a grid's matrix as [`equations`] adds it up, by its entries alone: a control
/// height meets only those within three of it each way, 28 of the hundreds a [`Band`]'s row holds.
/// Enough to multiply by, not to solve.
struct Near {
    /// Control points along the grid's first direction.
    across: usize,
    /// Row `r`: the columns `r + 7-wide stretch`, the stretches a line of the grid apart.
    rows: Vec<[f64; 28]>,
}

impl Near {
    /// `None` for a grid too narrow for its stretches to stand apart.
    fn new(across: usize, n: usize) -> Option<Near> {
        (across >= 7).then(|| Near { across, rows: vec![[0.0; 28]; n] })
    }

    /// Adds `v` at `(r, s)`, `r <= s`; the lower half is the same, as [`Band::add`] has it.
    fn add(&mut self, r: usize, s: usize, v: f64) {
        let Some(d) = s.checked_sub(r) else { return };
        let (line, along) = ((d + 3) / self.across, (d + 3) % self.across);
        if along < 7
            && let Some(x) = self.rows.get_mut(r).and_then(|row| row.get_mut(7 * line + along))
        {
            *x += v;
        }
    }

    /// [`Band::backward_error`], its sums in the same order.
    fn backward_error(&self, x: &[f64], b: &[f64]) -> f64 {
        if x.len() != self.rows.len() || b.len() != x.len() {
            return f64::INFINITY;
        }
        // (left of each equation, and the size of its terms)
        let mut sums: Vec<(f64, f64)> = b.iter().map(|b| (*b, b.abs())).collect();
        for (r, (row, xr)) in self.rows.iter().zip(x).enumerate() {
            for (at, a) in row.iter().enumerate().filter(|(_, a)| **a != 0.0) {
                let Some(s) = (r + self.across * (at / 7) + at % 7).checked_sub(3) else { continue };
                let Some(xs) = x.get(s) else { break };
                let mut take = |at: usize, term: f64| {
                    if let Some((left, size)) = sums.get_mut(at) {
                        *left -= term;
                        *size += term.abs();
                    }
                };
                take(r, a * xs);
                if s > r {
                    take(s, a * xr);
                }
            }
        }
        let mut worst = 0.0f64;
        for (left, size) in sums {
            if !(left.is_finite() && size.is_finite()) {
                return f64::INFINITY;
            }
            if size > 0.0 {
                worst = worst.max(left.abs() / size);
            }
        }
        worst
    }
}

/// One grid's fit of the rows: the normal equations of the weighed rows and the energy, their
/// matrix and right-hand side.
fn system(grid: &Grid, rows: &[Row], bias: f64) -> SplineResult<(Band, Vec<f64>)> {
    let [cu, cv] = grid.count;
    let mut band = Band::new(cu * cv, 3 * cu + 3)?;
    let rhs = equations(grid, rows, bias, &mut |r, s, v| band.add(r, s, v))?;
    Ok((band, rhs))
}

/// The heights of one grid's fit of the rows ([`system`]).
fn solve(grid: &Grid, rows: &[Row], bias: f64) -> SplineResult<Vec<f64>> {
    let (band, rhs) = system(grid, rows, bias)?;
    band.solve(rhs).map_err(Into::into)
}

/// The equations of [`system`]: each entry of the matrix added by `enter`, row, column and value,
/// both halves of it. Gives the right-hand side.
fn equations(grid: &Grid, rows: &[Row], bias: f64, enter: &mut dyn FnMut(usize, usize, f64)) -> SplineResult<Vec<f64>> {
    let cell = grid.cell(0).max(grid.cell(1));
    let [cu, cv] = grid.count;
    let n = cu * cv;
    let mut rhs = vec![0.0; n];
    let mut add = |terms: &[(usize, f64)], value: f64, weight: f64| {
        let w2 = weight * weight;
        for &(r, cr) in terms {
            if let Some(slot) = rhs.get_mut(r) {
                *slot += w2 * cr * value;
            }
            for &(s, cs) in terms {
                enter(r, s, w2 * cr * cs);
            }
        }
    };
    let mut fitted = 0usize;
    for row in rows.iter().filter(|r| r.fitted) {
        let basis = |r: [usize; 2]| -> SplineResult<(usize, [f64; 4], usize, [f64; 4])> {
            let (Some((i0, bu)), Some((j0, bv))) = (grid.basis_derivative(0, row.q[0], r[0]), grid.basis_derivative(1, row.q[1], r[1])) else {
                return invalid("a loop point is off the grid");
            };
            Ok((i0, bu, j0, bv))
        };
        // The 16 control heights a derivative of order `r` at the station draws on, scaled.
        let terms = |r: [usize; 2], scale: f64| -> SplineResult<Vec<(usize, f64)>> {
            let (i0, bu, j0, bv) = basis(r)?;
            let mut t = Vec::with_capacity(16);
            for (b, wv) in bv.iter().enumerate() {
                for (a, wu) in bu.iter().enumerate() {
                    t.push(((j0 + b) * cu + i0 + a, wu * wv * scale));
                }
            }
            Ok(t)
        };
        add(&terms([0, 0], 1.0)?, row.h, 1.0);
        fitted += 1;
        if row.corner {
            continue;
        }
        if let Some((g, _)) = row.gradient {
            let w = cell * fade(row.to_clash);
            if w > 0.0 {
                add(&terms([1, 0], 1.0)?, g[0], w);
                add(&terms([0, 1], 1.0)?, g[1], w);
            }
        }
        if let Some(([a, b], second, _)) = row.curvature {
            let w = bias * cell * cell * fade(row.to_corner) * fade(row.to_clash);
            if w > 0.0 {
                // a² h_uu + 2ab h_uv + b² h_vv, the three derivatives' terms summed per control
                // height.
                let mut sum: Vec<(usize, f64)> = Vec::with_capacity(48);
                for (r, s) in [([2, 0], a * a), ([1, 1], 2.0 * a * b), ([0, 2], b * b)] {
                    for (idx, v) in terms(r, s)? {
                        match sum.iter_mut().find(|(i, _)| *i == idx) {
                            Some(slot) => slot.1 += v,
                            None => sum.push((idx, v)),
                        }
                    }
                }
                add(&sum, second, w);
            }
        }
    }
    let lambda = FAIRNESS * fitted as f64 / n as f64 * grid.cell(0) * grid.cell(1);
    grid.energy(lambda, &mut |(i, j), (k, l), e| enter(j * cu + i, l * cu + k, e));
    Ok(rhs)
}

/// Whether what a grid achieves ([`achieved`]) is within every tolerance.
fn meets(&[dev, ang, _, cur, _]: &[f64; 5], spec: &MatchedSpec) -> bool {
    dev <= spec.tol && ang <= spec.angle_tol && cur <= spec.curvature_tol
}

/// What a fitted grid achieves at the rows: the deviation from the loop, the normal's angle to
/// the neighbours' (held stations, all), the curvature mismatch (held stations, all).
fn achieved(grid: &Grid, heights: &[f64], rows: &[Row], f: &LoopFrame) -> SplineResult<[f64; 5]> {
    let reach = FADE_SHARE;
    let (mut dev, mut ang, mut ang_all, mut cur, mut cur_all) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for row in rows {
        let Some([h, hu, hv, huu, huv, hvv]) = derivatives(grid, heights, row.q) else { return invalid("the fit is not finite") };
        dev = dev.max((h - row.h).abs());
        if row.corner {
            continue;
        }
        let up = (1.0 + hu * hu + hv * hv).sqrt();
        let normal = (f.n - f.x * hu - f.y * hv) * (1.0 / up);
        if let Some((_, nn)) = row.gradient {
            let a = normal.dot(nn).clamp(-1.0, 1.0).det_acos();
            ang_all = ang_all.max(a);
            if row.to_clash >= reach {
                ang = ang.max(a);
            }
        }
        if let Some(([a, b], _, kappa)) = row.curvature {
            // The normal curvature along the unit tangent of the surface over (a, b): the second
            // fundamental form over the first.
            let t = f.x * a + f.y * b + f.n * (a * hu + b * hv);
            let ii = (a * a * huu + 2.0 * a * b * huv + b * b * hvv) / up;
            let k = ii / t.len2().max(1e-300);
            let miss = (k - kappa).abs();
            cur_all = cur_all.max(miss);
            if row.to_corner >= reach && row.to_clash >= reach {
                cur = cur.max(miss);
            }
        }
    }
    Ok([dev, ang, ang_all, cur, cur_all])
}

/// Stations laid over their plane: its frame, what each asks there, the box round them, and the
/// fitted stations' largest step each way.
struct Layout {
    frame: LoopFrame,
    rows: Vec<Row>,
    lo: [f64; 2],
    hi: [f64; 2],
    step: [f64; 2],
}

impl Layout {
    fn new(all: &[(Station, bool)]) -> SplineResult<Layout> {
        let fitted: Vec<Vec3> = all.iter().filter(|(_, f)| *f).map(|(s, _)| s.p).collect();
        let frame = loop_frame(&fitted)?;
        let points: Vec<Vec3> = all.iter().map(|(s, _)| s.p).collect();
        let rows = rows(all, &frame)?;
        let uv: Vec<[f64; 2]> = rows.iter().map(|r| r.q).collect();
        check_projectable(&points, &uv)?;
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for q in &uv {
            for d in 0..2 {
                lo[d] = lo[d].min(q[d]);
                hi[d] = hi[d].max(q[d]);
            }
        }
        for d in 0..2 {
            let pad = 0.01 * (hi[d] - lo[d]);
            lo[d] -= pad;
            hi[d] += pad;
        }
        if !(lo[0] < hi[0] && lo[1] < hi[1] && (hi[0] - lo[0]).is_finite() && (hi[1] - lo[1]).is_finite()) {
            return invalid("the loop's extent is not finite");
        }
        let fq: Vec<[f64; 2]> = rows.iter().filter(|r| r.fitted).map(|r| r.q).collect();
        let mut step = [0.0f64; 2];
        for k in 0..fq.len() {
            let (p, q) = (fq.get(k).copied().unwrap_or([0.0; 2]), fq.get((k + 1) % fq.len()).copied().unwrap_or([0.0; 2]));
            for d in 0..2 {
                step[d] = step[d].max((q[d] - p[d]).abs());
            }
        }
        Ok(Layout { frame, rows, lo, hi, step })
    }

    fn extent(&self) -> [f64; 2] {
        [self.hi[0] - self.lo[0], self.hi[1] - self.lo[1]]
    }

    /// The spans each way of the grid of `level` across the longer side.
    fn spans(&self, level: usize) -> [usize; 2] {
        let extent = self.extent();
        let longer = extent[0].max(extent[1]);
        extent.map(|e| ((e / longer * level as f64).ceil() as usize).clamp(1, level))
    }

    /// Whether the stations are dense enough for that grid: one finer than twice their largest
    /// step waits for denser sampling.
    fn holds(&self, spans: [usize; 2]) -> bool {
        let extent = self.extent();
        (0..2).all(|d| extent[d] / spans[d] as f64 >= 2.0 * self.step[d])
    }

    /// The fill of the net `heights` on `grid`, which `got` ([`achieved`]).
    fn fill(&self, grid: &Grid, heights: Vec<f64>, got: [f64; 5], spans: [usize; 2], bias: f64) -> SplineResult<MatchedFill> {
        let LoopFrame { o, x, y, n, counter_clockwise } = self.frame;
        let [deviation, ang, ang_all, cur, cur_all] = got;
        let fill = LoopFill {
            surface: grid.surface(&heights, o, x, y, n)?,
            origin: o,
            axes: [x, y],
            normal: n,
            counter_clockwise,
            deviation,
            evaluations: self.rows.len(),
            crown: 0.0,
            crowned: 0,
            crown_drift: 0.0,
        };
        Ok(MatchedFill {
            fill,
            normal_deviation: ang,
            normal_deviation_all: ang_all,
            curvature_mismatch: cur,
            curvature_mismatch_all: cur_all,
            spans,
            stations: self.rows.len(),
            heights,
            bias,
        })
    }
}

/// One round: the grids from `level` up, on these stations, the curvature rows weighed `bias`
/// times their stock weight.
fn fit_round(all: &[(Station, bool)], spec: &MatchedSpec, level: usize, bias: f64) -> SplineResult<Round> {
    let on = Layout::new(all)?;
    let mut best = Shortfall::default();
    let mut level = level;
    while level <= MAX_MATCHED_SPANS {
        let spans = on.spans(level);
        let holds = on.holds(spans);
        if !holds && level > MIN_SPANS {
            return Ok(Round::Denser(best, level));
        }
        let grid = Grid::new(spans, on.lo, on.hi);
        let heights = solve(&grid, &on.rows, bias)?;
        let got = achieved(&grid, &heights, &on.rows, &on.frame)?;
        let [deviation, angle, _, curvature, _] = got;
        best = best.min(Shortfall { deviation, angle, curvature });
        if holds && meets(&got, spec) {
            return Ok(Round::Done(Box::new(on.fill(&grid, heights, got, spans, bias)?)));
        }
        if !holds {
            return Ok(Round::Denser(best, level));
        }
        level *= 2;
    }
    Ok(Round::Exhausted(best))
}

#[cfg(test)]
#[path = "fill_matched_tests.rs"]
mod tests;
