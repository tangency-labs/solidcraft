//! Findings on a B-spline surface's control net ([`check_net`]): control points that nearly
//! coincide, and runs where two neighbouring lines of the net nearly meet but unevenly (a crease
//! that comes and goes along its length).
//!
//! Not upstream. A B-spline surface lies in the convex hull of its control points and a point of
//! it moves by at most the largest move of the control points its basis functions weight (the
//! basis functions of a polynomial surface are non-negative and sum to one: Piegl and Tiller,
//! *The NURBS Book*, 2nd ed., §3.4 P3.3-P3.5). So the net itself shows where the surface is made
//! unevenly, and how far a fix of the net moves the surface:
//!
//! - **Nearly coincident points.** Two control points much closer than the net's typical spacing
//!   (the median distance between neighbouring points) make the surface turn sharply in a tiny
//!   space. Joining them at their midpoint moves each by half their distance, so a polynomial
//!   surface moves by at most that much ([`NearPair::join_bound`]).
//! - **Uneven creases.** Where two neighbouring lines of the net (two u indices, or two v
//!   indices) run close along a stretch, the surface has a crease there whose sharpness follows
//!   the gaps between the lines' points. Gaps that follow a smooth law along the stretch (linear,
//!   or exponential: a crease that softens evenly) are a design; gaps that jump off that law or
//!   change direction are a crease that comes and goes ([`CreaseRun`]). The law is a least-squares
//!   fit with outliers left out one at a time (the largest residual first, while it is past three
//!   robust standard deviations of the rest: the median absolute deviation, scaled by 1.4826 for
//!   normal errors; Rousseeuw and Croux, "Alternatives to the median absolute deviation", JASA
//!   88, 1993).
//!
//! Every number is computed from the control points and knots, exactly as stored: no sampling,
//! no mesh. Deterministic: results are sorted by index. Deviations: none (no upstream
//! counterpart). No recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::Result;
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::nurbs::srf_basic::{Direction, Surface};

/// A control point by its u and v indices.
pub type Index = (usize, usize);

/// Two points closer than this times the net's typical spacing nearly coincide.
pub const NEAR_RATIO: f64 = 0.05;

/// Two neighbouring lines whose points are closer than this times the net's typical spacing run
/// close: a crease.
pub const CREASE_RATIO: f64 = 0.25;

/// The fewest points along a stretch of two close lines that make a crease run.
pub const MIN_RUN: usize = 3;

/// The smallest residual off a run's gap law that is an outlier, as a share of the run's median
/// gap (so a law fitted exactly does not call rounding an outlier).
pub const OUTLIER_FLOOR: f64 = 0.1;

/// The most nearly coincident pairs reported; past it [`NetFindings::near_truncated`] says so.
pub const MAX_NEAR_PAIRS: usize = 1000;

/// The median absolute deviation's scale to a standard deviation for normal errors.
const MAD_SCALE: f64 = 1.4826;

/// How many robust standard deviations off the law make an outlier.
const OUTLIER_SIGMAS: f64 = 3.0;

/// The fewest gaps a law is fitted to: an outlier is left out only while more remain.
const MIN_FIT: usize = 3;

/// Two control points that nearly coincide.
#[derive(Clone, Debug, PartialEq)]
pub struct NearPair {
    /// The first point, the lower index.
    pub a: Index,
    /// The second point.
    pub b: Index,
    /// How far apart they are.
    pub distance: f64,
    /// Their midpoint.
    pub midpoint: Point3,
    /// How far the surface moves at most when the two are joined at their midpoint: half their
    /// distance, for a polynomial surface; `None` for a rational one (its weights scale a move).
    pub join_bound: Option<f64>,
}

/// The kind of a run's gap law.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapLawKind {
    /// `gap = a + b s`.
    Linear,
    /// `gap = a e^(b s)`.
    Exponential,
}

/// A smooth law of a run's gaps along it, `s` the distance along the run from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapLaw {
    /// Linear or exponential.
    pub kind: GapLawKind,
    /// The gap at the run's start.
    pub a: f64,
    /// The slope (linear: gap per length) or the rate (exponential: per length).
    pub b: f64,
    /// The root mean square of the fitted gaps' residuals.
    pub rms: f64,
}

impl GapLaw {
    /// The law's gap at `s`.
    #[must_use]
    pub fn at(&self, s: f64) -> f64 {
        match self.kind {
            GapLawKind::Linear => self.a + self.b * s,
            GapLawKind::Exponential => self.a * det::exp(self.b * s),
        }
    }
}

/// One gap of a run: between the two lines' points at one index along the run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunGap {
    /// The index along the run (the v index for lines of two u indices, else the u index).
    pub index: usize,
    /// The distance along the run from its start, along the steadier of the two lines (the one
    /// whose points bend less), so a slipped point does not move where gaps are judged.
    pub position: f64,
    /// The distance between the two points.
    pub gap: f64,
}

/// A gap off its run's law.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapOutlier {
    /// The index along the run.
    pub index: usize,
    /// The point of the two that is off its line's course (the larger second difference along
    /// its line), the one to move back.
    pub point: Index,
    /// The gap.
    pub gap: f64,
    /// The law's gap there.
    pub law_gap: f64,
    /// How far the gap is off the law: `|gap - law_gap|`.
    pub off: f64,
    /// The part along the run of the gap vector's difference from its neighbours' (their mean).
    pub along: f64,
    /// The part across the run.
    pub across: f64,
    /// Whether the point slipped along the run rather than across it (`along > across`).
    pub along_run: bool,
}

/// A stretch where two neighbouring lines of the net run close, but unevenly.
#[derive(Clone, Debug, PartialEq)]
pub struct CreaseRun {
    /// Which index the two lines differ in: [`Direction::U`] for two u indices (the run goes
    /// along v), [`Direction::V`] for two v indices.
    pub direction: Direction,
    /// The two lines' indices, `[k, k + 1]`.
    pub lines: [usize; 2],
    /// The first and last index along the run.
    pub run: [usize; 2],
    /// Each gap along the run.
    pub gaps: Vec<RunGap>,
    /// The smooth law fitted to the gaps that are not outliers.
    pub law: GapLaw,
    /// The gaps off the law.
    pub outliers: Vec<GapOutlier>,
    /// How often the gaps (outliers left out) turn from shrinking to growing or back.
    pub turns: usize,
    /// The parameter a crease knot would take: midway between the two lines' Greville
    /// abscissae in their direction.
    pub parameter: f64,
    /// The multiplicity of a sharp crease there: the degree in that direction.
    pub multiplicity: usize,
    /// The midpoint of the run's middle gap.
    pub midpoint: Point3,
}

/// What [`check_net`] finds on a net.
#[derive(Clone, Debug, PartialEq)]
pub struct NetFindings {
    /// The net's typical spacing: the median distance between neighbouring points (those apart
    /// by more than the coincidence tolerance); 0 when there is none.
    pub spacing: f64,
    /// The largest distance of a nearly coincident pair: [`NEAR_RATIO`] times the spacing.
    pub near_limit: f64,
    /// The largest gap of a crease run: [`CREASE_RATIO`] times the spacing.
    pub crease_limit: f64,
    /// The nearly coincident pairs, by index, not counting points that are one point (the ties
    /// given), pairs apart by no more than the coincidence tolerance, or pairs of a crease run.
    pub near: Vec<NearPair>,
    /// Whether more pairs nearly coincide than [`MAX_NEAR_PAIRS`].
    pub near_truncated: bool,
    /// The uneven crease runs, u lines first, then by line and start.
    pub creases: Vec<CreaseRun>,
}

/// The net of a surface, Euclidean, row by row (u index major).
struct Grid {
    rows: usize,
    cols: usize,
    points: Vec<Vec<Point3>>,
}

impl Grid {
    fn of(s: &Surface) -> Result<Self> {
        let (rows, cols) = (s.n().saturating_add(1), s.m().saturating_add(1));
        let mut points = Vec::new();
        for i in 0..rows {
            let mut row = Vec::new();
            for j in 0..cols {
                row.push(s.cpt(i, j)?.to_euclid());
            }
            points.push(row);
        }
        Ok(Grid { rows, cols, points })
    }

    fn at(&self, (i, j): Index) -> Option<Point3> {
        self.points.get(i).and_then(|r| r.get(j)).copied()
    }

    /// The lines across `d` and the points along each.
    fn extent(&self, d: Direction) -> (usize, usize) {
        if d == Direction::U {
            (self.rows, self.cols)
        } else {
            (self.cols, self.rows)
        }
    }
}

/// The index of point `k` along line `line` of direction `d`.
fn index(d: Direction, line: usize, k: usize) -> Index {
    if d == Direction::U {
        (line, k)
    } else {
        (k, line)
    }
}

/// The median of `v` (0 for none).
fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        return 0.0;
    }
    let hi = v.get(n / 2).copied().unwrap_or(0.0);
    if n % 2 == 1 {
        hi
    } else {
        let lo = v.get(n / 2 - 1).copied().unwrap_or(hi);
        0.5 * (lo + hi)
    }
}

/// The least-squares line `y = a + b x` through the points `(x, y)` that `used` keeps; `b = 0`
/// when their `x` are all one.
fn line_fit(x: &[f64], y: &[f64], used: &[bool]) -> (f64, f64) {
    let pts: Vec<(f64, f64)> = x
        .iter()
        .zip(y)
        .zip(used)
        .filter(|(_, &u)| u)
        .map(|((&x, &y), _)| (x, y))
        .collect();
    let n = pts.len() as f64;
    if n == 0.0 {
        return (0.0, 0.0);
    }
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let b = if sxx > 0.0 && (sxy / sxx).is_finite() {
        sxy / sxx
    } else {
        0.0
    };
    (my - b * mx, b)
}

/// The root mean square of `gaps` off `law` over the gaps `used` keeps.
fn rms(law: &GapLaw, s: &[f64], gaps: &[f64], used: &[bool]) -> f64 {
    let r: Vec<f64> = s
        .iter()
        .zip(gaps)
        .zip(used)
        .filter(|(_, &u)| u)
        .map(|((&s, &g), _)| (g - law.at(s)) * (g - law.at(s)))
        .collect();
    if r.is_empty() {
        return 0.0;
    }
    (r.iter().sum::<f64>() / r.len() as f64).sqrt()
}

/// The smooth law fitted to the gaps `used` keeps: the linear one, or the exponential one (a
/// line through the gaps' logarithms, when every gap kept is positive) where its residuals are
/// smaller.
fn fit(s: &[f64], gaps: &[f64], used: &[bool]) -> GapLaw {
    let (a, b) = line_fit(s, gaps, used);
    let mut law = GapLaw {
        kind: GapLawKind::Linear,
        a,
        b,
        rms: 0.0,
    };
    law.rms = rms(&law, s, gaps, used);
    let positive = gaps.iter().zip(used).all(|(&g, &u)| !u || g > 0.0);
    if positive {
        let logs: Vec<f64> = gaps
            .iter()
            .map(|g| det::ln(g.max(f64::MIN_POSITIVE)))
            .collect();
        let (la, b) = line_fit(s, &logs, used);
        let mut exp = GapLaw {
            kind: GapLawKind::Exponential,
            a: det::exp(la),
            b,
            rms: 0.0,
        };
        exp.rms = rms(&exp, s, gaps, used);
        if exp.rms.is_finite() && exp.rms < law.rms {
            law = exp;
        }
    }
    law
}

/// The Greville abscissa of control point `i` of degree `p` on `knots`: the mean of knots
/// `i + 1 ..= i + p`.
fn greville(knots: &[f64], p: usize, i: usize) -> f64 {
    let end = i.saturating_add(p).saturating_add(1);
    let Some(ks) = knots.get(i.saturating_add(1)..end) else {
        return f64::NAN;
    };
    if ks.is_empty() {
        return f64::NAN;
    }
    ks.iter().sum::<f64>() / ks.len() as f64
}

/// A stretch `k0..=k1` along which lines `a` and `a + 1` of direction `d` run close.
#[derive(Clone, Copy)]
struct Stretch {
    d: Direction,
    a: usize,
    k0: usize,
    k1: usize,
}

/// Every stretch of at least [`MIN_RUN`] points where two neighbouring lines run within
/// `limit`.
fn stretches(g: &Grid, limit: f64) -> Vec<Stretch> {
    let mut out = Vec::new();
    for d in [Direction::U, Direction::V] {
        let (lines, along) = g.extent(d);
        for a in 0..lines.saturating_sub(1) {
            let close = |k: usize| match (g.at(index(d, a, k)), g.at(index(d, a + 1, k))) {
                (Some(p), Some(q)) => p.distance(q) <= limit,
                _ => false,
            };
            let mut k = 0;
            while k < along {
                let start = k;
                while k < along && close(k) {
                    k += 1;
                }
                if k - start >= MIN_RUN {
                    out.push(Stretch {
                        d,
                        a,
                        k0: start,
                        k1: k - 1,
                    });
                }
                if k == start {
                    k += 1;
                }
            }
        }
    }
    out
}

/// The second difference of line `line` of direction `d` at `k` (one-sided at the line's ends:
/// the point's distance from the line through its next two); 0 for a line of fewer than three
/// points.
fn bend(g: &Grid, d: Direction, line: usize, k: usize) -> f64 {
    let (_, along) = g.extent(d);
    if along < 3 {
        return 0.0;
    }
    let p = |k: usize| g.at(index(d, line, k));
    if k == 0 {
        // the first point's offset from the line through the next two
        match (p(0), p(1), p(2)) {
            (Some(a), Some(b), Some(c)) => (a - (b * 2.0 - c)).length(),
            _ => 0.0,
        }
    } else if k + 1 >= along {
        // the last point's, from the line through the two before it
        match (p(k.saturating_sub(2)), p(k - 1), p(k)) {
            (Some(a), Some(b), Some(c)) => (c - (b * 2.0 - a)).length(),
            _ => 0.0,
        }
    } else {
        // an inner point's offset from its neighbours' mean
        match (p(k - 1), p(k), p(k + 1)) {
            (Some(a), Some(b), Some(c)) => (b - (a + c) * 0.5).length(),
            _ => 0.0,
        }
    }
}

/// The crease run of stretch `st`, when its gaps are uneven: an outlier off their law, or a
/// turn. `None` for an even one.
fn crease(g: &Grid, s: &Surface, st: Stretch, coincident: f64) -> Option<CreaseRun> {
    let Stretch { d, a, k0, k1 } = st;
    let ks: Vec<usize> = (k0..=k1).collect();
    let mut gapv: Vec<Vec3> = Vec::new();
    let mut mids: Vec<Point3> = Vec::new();
    for &k in &ks {
        let (p, q) = (g.at(index(d, a, k))?, g.at(index(d, a + 1, k))?);
        gapv.push(q - p);
        mids.push((p + q) * 0.5);
    }
    let gaps: Vec<f64> = gapv.iter().map(|v| v.length()).collect();
    // positions and the run's direction along the steadier line (the one whose points bend
    // less), so a slipped point does not move the positions its gap is judged at
    let total = |line: usize| ks.iter().map(|&k| bend(g, d, line, k)).sum::<f64>();
    let steady = if total(a + 1) < total(a) { a + 1 } else { a };
    let mut course: Vec<Point3> = Vec::new();
    for &k in &ks {
        course.push(g.at(index(d, steady, k))?);
    }
    let mut pos = vec![0.0];
    for w in course.windows(2) {
        if let [m0, m1] = w {
            let last = pos.last().copied().unwrap_or(0.0);
            pos.push(last + m0.distance(*m1));
        }
    }
    let n = gaps.len();
    let floor = (OUTLIER_FLOOR * median(gaps.clone())).max(coincident);
    let mut used = vec![true; n];
    let (law, threshold) = loop {
        let law = fit(&pos, &gaps, &used);
        let res: Vec<f64> = pos
            .iter()
            .zip(&gaps)
            .map(|(&s, &g)| (g - law.at(s)).abs())
            .collect();
        let kept: Vec<f64> = res
            .iter()
            .zip(&used)
            .filter(|(_, &u)| u)
            .map(|(&r, _)| r)
            .collect();
        let threshold = (OUTLIER_SIGMAS * MAD_SCALE * median(kept)).max(floor);
        let worst = res
            .iter()
            .enumerate()
            .filter(|(i, _)| used.get(*i).copied().unwrap_or(false))
            .max_by(|x, y| x.1.total_cmp(y.1));
        let count = used.iter().filter(|&&u| u).count();
        match worst {
            Some((i, &r)) if count > MIN_FIT && r > threshold => {
                if let Some(u) = used.get_mut(i) {
                    *u = false;
                }
            }
            _ => break (law, threshold),
        }
    };
    // the turns of the gaps kept: sign changes of their steps past the floor
    let kept: Vec<f64> = gaps
        .iter()
        .zip(&used)
        .filter(|(_, &u)| u)
        .map(|(&g, _)| g)
        .collect();
    let mut turns = 0;
    let mut last_sign = 0.0_f64;
    for w in kept.windows(2) {
        if let [x, y] = w {
            let step = y - x;
            if step.abs() > floor {
                let sign = step.signum();
                if last_sign != 0.0 && sign != last_sign {
                    turns += 1;
                }
                last_sign = sign;
            }
        }
    }
    let mut outliers = Vec::new();
    for (x, &k) in ks.iter().enumerate() {
        let (Some(&gap), Some(&at)) = (gaps.get(x), pos.get(x)) else {
            continue;
        };
        let law_gap = law.at(at);
        let off = (gap - law_gap).abs();
        if off <= threshold {
            continue;
        }
        // the gap vector's difference from its kept neighbours' mean, split along the run
        let near: Vec<Vec3> = [x.checked_sub(1), x.checked_add(1)]
            .into_iter()
            .flatten()
            .filter(|&y| used.get(y).copied().unwrap_or(false))
            .filter_map(|y| gapv.get(y).copied())
            .collect();
        let here = gapv.get(x).copied().unwrap_or_default();
        let expected = if near.is_empty() {
            here
        } else {
            near.iter().fold(Vec3::default(), |s, v| s + *v) / near.len() as f64
        };
        let e = here - expected;
        let before = x
            .checked_sub(1)
            .and_then(|y| course.get(y))
            .or_else(|| course.get(x));
        let after = course.get(x + 1).or_else(|| course.get(x));
        let tangent = match (before, after) {
            (Some(b), Some(f)) => (*f - *b).length_and_unit().map(|(_, t)| t),
            _ => None,
        };
        let (along, across) = match tangent {
            Some(t) => {
                let l = e.dot(t);
                (l.abs(), (e - t * l).length())
            }
            None => (0.0, e.length()),
        };
        let point = if bend(g, d, a + 1, k) > bend(g, d, a, k) {
            index(d, a + 1, k)
        } else {
            index(d, a, k)
        };
        outliers.push(GapOutlier {
            index: k,
            point,
            gap,
            law_gap,
            off,
            along,
            across,
            along_run: along > across,
        });
    }
    if outliers.is_empty() && turns == 0 {
        return None;
    }
    let (knots, degree) = if d == Direction::U {
        (s.u_knots(), s.p())
    } else {
        (s.v_knots(), s.q())
    };
    let parameter = 0.5 * (greville(knots, degree, a) + greville(knots, degree, a + 1));
    let middle = mids.get(n / 2).copied().unwrap_or_default();
    Some(CreaseRun {
        direction: d,
        lines: [a, a + 1],
        run: [k0, k1],
        gaps: ks
            .iter()
            .zip(&pos)
            .zip(&gaps)
            .map(|((&index, &position), &gap)| RunGap {
                index,
                position,
                gap,
            })
            .collect(),
        law,
        outliers,
        turns,
        parameter,
        multiplicity: degree,
        midpoint: middle,
    })
}

/// The cell of `p` in a grid of cubes of side `cell`.
fn cell_of(p: Point3, cell: f64) -> [i64; 3] {
    [p.x, p.y, p.z].map(|c| (c / cell).floor() as i64)
}

/// The findings on `s`'s control net: its typical spacing, the nearly coincident pairs of
/// control points and the uneven crease runs (module docs). `ties` lists groups of points that
/// are one point (a closed surface's seam twins, a pole): no pair of one group nearly coincides.
/// Points apart by no more than `coincident` (the caller's tolerance of one point) are one point
/// too; a `coincident` not finite or negative is taken as 0.
///
/// # Errors
/// The surface's refusal of a control point it should hold (a malformed surface).
pub fn check_net(s: &Surface, ties: &[Vec<Index>], coincident: f64) -> Result<NetFindings> {
    let coincident = if coincident.is_finite() && coincident > 0.0 {
        coincident
    } else {
        0.0
    };
    let g = Grid::of(s)?;
    let rational = s.is_rational();
    // the typical spacing: the median distance between neighbouring points apart
    let mut steps = Vec::new();
    for d in [Direction::U, Direction::V] {
        let (lines, along) = g.extent(d);
        for line in 0..lines {
            for k in 1..along {
                if let (Some(p), Some(q)) = (g.at(index(d, line, k - 1)), g.at(index(d, line, k))) {
                    let dist = p.distance(q);
                    if dist > coincident && dist.is_finite() {
                        steps.push(dist);
                    }
                }
            }
        }
    }
    let spacing = median(steps);
    let (near_limit, crease_limit) = (NEAR_RATIO * spacing, CREASE_RATIO * spacing);
    let mut findings = NetFindings {
        spacing,
        near_limit,
        crease_limit,
        near: Vec::new(),
        near_truncated: false,
        creases: Vec::new(),
    };
    if !(spacing > 0.0 && spacing.is_finite()) {
        return Ok(findings);
    }
    let runs = stretches(&g, crease_limit);
    // the pairs of points across each run, not nearly coincident pairs of their own
    let mut in_runs: BTreeSet<(Index, Index)> = BTreeSet::new();
    for st in &runs {
        for k in st.k0..=st.k1 {
            let (p, q) = (index(st.d, st.a, k), index(st.d, st.a + 1, k));
            in_runs.insert((p.min(q), p.max(q)));
        }
    }
    findings.creases = runs
        .iter()
        .filter_map(|&st| crease(&g, s, st, coincident))
        .collect();
    if near_limit <= coincident {
        return Ok(findings);
    }
    let mut group: BTreeMap<Index, usize> = BTreeMap::new();
    for (n, members) in ties.iter().enumerate() {
        for &m in members {
            group.insert(m, n);
        }
    }
    let mut cells: BTreeMap<[i64; 3], Vec<(Index, Point3)>> = BTreeMap::new();
    for i in 0..g.rows {
        for j in 0..g.cols {
            if let Some(p) = g.at((i, j)) {
                cells
                    .entry(cell_of(p, near_limit))
                    .or_default()
                    .push(((i, j), p));
            }
        }
    }
    'search: for i in 0..g.rows {
        for j in 0..g.cols {
            let Some(p) = g.at((i, j)) else { continue };
            let [cx, cy, cz] = cell_of(p, near_limit);
            for dx in -1..=1_i64 {
                for dy in -1..=1_i64 {
                    for dz in -1..=1_i64 {
                        let key = [
                            cx.saturating_add(dx),
                            cy.saturating_add(dy),
                            cz.saturating_add(dz),
                        ];
                        let Some(there) = cells.get(&key) else {
                            continue;
                        };
                        for &(b, q) in there {
                            if b <= (i, j) {
                                continue;
                            }
                            let distance = p.distance(q);
                            if !(distance > coincident && distance <= near_limit) {
                                continue;
                            }
                            let a = (i, j);
                            let tied = matches!((group.get(&a), group.get(&b)), (Some(x), Some(y)) if x == y);
                            if tied || in_runs.contains(&(a, b)) {
                                continue;
                            }
                            if findings.near.len() >= MAX_NEAR_PAIRS {
                                findings.near_truncated = true;
                                break 'search;
                            }
                            findings.near.push(NearPair {
                                a,
                                b,
                                distance,
                                midpoint: (p + q) * 0.5,
                                join_bound: (!rational).then_some(0.5 * distance),
                            });
                        }
                    }
                }
            }
        }
    }
    findings.near.sort_by_key(|x| (x.a, x.b));
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::CPoint;

    /// A polynomial surface on the net `rows` (row `i` the points of u index `i`), clamped
    /// uniform knots of degree `p` along u and `q` along v.
    fn surface(rows: &[Vec<[f64; 3]>], p: usize, q: usize) -> Surface {
        let knots = |n: usize, d: usize| -> Vec<f64> {
            let spans = n - d;
            let mut k = vec![0.0; d + 1];
            for s in 1..spans {
                k.push(s as f64 / spans as f64);
            }
            k.extend(vec![1.0; d + 1]);
            k
        };
        let net: Vec<Vec<CPoint>> = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| CPoint::from_point(Vec3::new(c[0], c[1], c[2])))
                    .collect()
            })
            .collect();
        Surface::new(net, p, q, knots(rows.len(), p), knots(rows[0].len(), q)).unwrap()
    }

    /// A gently curved net of `rows` by `cols` points 10 apart.
    fn grid(rows: usize, cols: usize) -> Vec<Vec<[f64; 3]>> {
        (0..rows)
            .map(|i| {
                (0..cols)
                    .map(|j| {
                        let (x, y) = (10.0 * i as f64, 10.0 * j as f64);
                        [x, y, 0.01 * (x - 20.0) * (y - 30.0) / 10.0]
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_clean_net_has_no_findings() {
        let f = check_net(&surface(&grid(6, 7), 3, 3), &[], 1e-9).unwrap();
        assert!((f.spacing - 10.0).abs() < 0.1, "{f:?}");
        assert!(
            f.near.is_empty() && f.creases.is_empty() && !f.near_truncated,
            "{f:?}"
        );
    }

    #[test]
    fn two_points_0_02_apart_nearly_coincide_and_join_within_half_that() {
        let mut net = grid(6, 7);
        let p = net[2][3];
        net[2][4] = [p[0], p[1] + 0.02, p[2]];
        let f = check_net(&surface(&net, 3, 3), &[], 1e-9).unwrap();
        assert_eq!(f.near.len(), 1, "{f:?}");
        let pair = &f.near[0];
        assert_eq!((pair.a, pair.b), ((2, 3), (2, 4)));
        assert!((pair.distance - 0.02).abs() < 1e-12, "{pair:?}");
        assert_eq!(pair.join_bound, Some(0.5 * pair.distance));
        assert!((pair.midpoint.y - (p[1] + 0.01)).abs() < 1e-12);
        assert!(f.creases.is_empty(), "one pair is no run: {f:?}");
        // the same two points tied as one point are not a finding, nor are points within the
        // coincidence tolerance
        let f = check_net(&surface(&net, 3, 3), &[vec![(2, 3), (2, 4)]], 1e-9).unwrap();
        assert!(f.near.is_empty(), "{f:?}");
        let f = check_net(&surface(&net, 3, 3), &[], 0.05).unwrap();
        assert!(f.near.is_empty(), "{f:?}");
    }

    /// Two neighbouring rows (u indices 2 and 3) run close, their gaps shrinking linearly from
    /// 0.8 to 0.1 along v; one point of the second row slipped 1.5 along the run is the
    /// outlier, found as an along-run slip of that point, and the law is the linear one.
    #[test]
    fn a_crease_with_a_linear_law_and_one_slipped_point_flags_the_point() {
        let cols = 8;
        let mut net = grid(6, cols);
        let second = net[2].clone();
        for (j, (q, p)) in net[3].iter_mut().zip(&second).enumerate() {
            let gap = 0.8 - 0.1 * j as f64;
            *q = [p[0] + gap, p[1], p[2]];
        }
        // the even crease alone is a design: no finding
        let f = check_net(&surface(&net, 3, 3), &[], 1e-9).unwrap();
        assert!(f.creases.is_empty() && f.near.is_empty(), "{f:?}");
        net[3][4][1] += 1.5;
        let f = check_net(&surface(&net, 3, 3), &[], 1e-9).unwrap();
        assert_eq!(f.creases.len(), 1, "{f:?}");
        let c = &f.creases[0];
        assert_eq!(
            (c.direction, c.lines, c.run),
            (Direction::U, [2, 3], [0, cols - 1]),
            "{c:?}"
        );
        assert_eq!(c.law.kind, GapLawKind::Linear, "{c:?}");
        // 0.8 at the run's start, 0.1 less every 10 along it
        assert!(
            (c.law.a - 0.8).abs() < 1e-9 && (c.law.b + 0.01).abs() < 1e-9,
            "{c:?}"
        );
        assert_eq!(c.outliers.len(), 1, "{c:?}");
        let o = &c.outliers[0];
        assert_eq!((o.index, o.point), (4, (3, 4)), "{o:?}");
        assert!(
            o.along_run && (o.along - 1.5).abs() < 1e-9 && o.across < 1e-9,
            "{o:?}"
        );
        assert!((o.off - (o.gap - o.law_gap)).abs() < 1e-12, "{o:?}");
        assert!((o.law_gap - 0.4).abs() < 1e-9, "{o:?}");
        assert!(
            (o.gap - (0.4_f64 * 0.4 + 1.5 * 1.5).sqrt()).abs() < 1e-9,
            "{o:?}"
        );
        assert_eq!(c.turns, 0, "{c:?}");
        assert_eq!(c.multiplicity, 3);
        assert!(c.parameter > 0.0 && c.parameter < 1.0, "{c:?}");
        assert!(f.near.is_empty(), "the run's pairs are its own: {f:?}");
    }

    /// Gaps that shrink and grow again (the edge that comes and goes) turn, with or without an
    /// outlier; the run lies along u when two columns run close.
    #[test]
    fn gaps_that_come_and_go_turn() {
        let rows = 7;
        let mut net = grid(rows, 6);
        let gaps = [0.8, 0.5, 0.2, 0.5, 0.8, 0.5, 0.2];
        for (i, g) in gaps.iter().enumerate() {
            let p = net[i][1];
            net[i][2] = [p[0], p[1] + g, p[2]];
        }
        let f = check_net(&surface(&net, 3, 3), &[], 1e-9).unwrap();
        assert_eq!(f.creases.len(), 1, "{f:?}");
        let c = &f.creases[0];
        assert_eq!(
            (c.direction, c.lines, c.run),
            (Direction::V, [1, 2], [0, rows - 1]),
            "{c:?}"
        );
        assert!(c.turns + c.outliers.len() >= 1, "{c:?}");
        assert_eq!(c.gaps.len(), rows);
        assert!(
            c.gaps
                .iter()
                .zip(gaps)
                .all(|(r, g)| (r.gap - g).abs() < 1e-12),
            "{c:?}"
        );
    }

    #[test]
    fn degenerate_nets_find_nothing_and_do_not_fail() {
        // every point one point
        let one = vec![vec![[1.0, 2.0, 3.0]; 4]; 4];
        let f = check_net(&surface(&one, 3, 3), &[], 1e-9).unwrap();
        assert_eq!((f.spacing, f.near.len(), f.creases.len()), (0.0, 0, 0));
        // a 2 by 2 bilinear net, a tolerance that is no number
        let flat = vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        ];
        let f = check_net(&surface(&flat, 1, 1), &[vec![(9, 9)]], f64::NAN).unwrap();
        assert!(f.near.is_empty() && f.creases.is_empty(), "{f:?}");
        // huge coordinates
        let mut far = grid(5, 5);
        far[0][0] = [1e300, -1e300, 1e300];
        assert!(check_net(&surface(&far, 3, 3), &[], 1e-9).is_ok());
    }
}
