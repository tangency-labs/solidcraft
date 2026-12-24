//! A layout's atlas: the charts, joins and runs a
//! [`Layout`] becomes, with every run's stops and kinks, so the sheet is an atlas [`TSpline`] the
//! start and the attachments work on.
//!
//! # Input and output
//!
//! A [`Layout`], the spans `n` and the degree (1 or 3). Out ([`fill_plan`]): a [`FillPlan`]: the
//! charts as [`TSpline::from_charts`] takes them, chart `k` the layout's region `k`, each `n × n`
//! unit squares (knot values `0 … n`, one spacing `d = 1`), its frame lines (`(p − 1)/2`, at `−1`
//! and `n + 1`) on the sides that lie on a loop; a join for every interior region side; and for
//! each run of each loop (an opening's rim and its holes; arc lengths and places
//! measured on the run's own loop):
//! - a part of it (a chart and its side), from which [`TSpline::sheet_run`] reads the whole run;
//! - its **stops**: each split point on a loop vertex as the corner of the chart
//!   whose part starts there (`StopPin::Corner`), each passed reflex vertex pinned to the nearest
//!   chart line across its part (`StopPin::Line`), and a closed run's anchor, its first point;
//! - its **kinks**: every split point, a closed run's anchor and every passed reflex vertex, each
//!   with its chart side's column (chart, side, value along) and `λ` (below).
//!
//! **Region to chart.** Region `(q₀, q₁, q₂, q₃)` (anticlockwise) is the chart whose corner `c` is
//! `q_c`: its sides `T0 = q₀q₁`, `S1 = q₁q₂`, `T1 = q₂q₃` and `S0 = q₃q₀` as walked round it. So a
//! fan's region `k`, `(C, M_k, V_k+1, M_k+1)`, is `TSpline::polygon_cage`'s kite `k` with its joins
//! (`k`'s `S0` to `k + 1`'s `T0`), and the O-grid's ring charts have the loop as `T0` and the
//! centre as chart 4. A run of the loop goes along its chart's own parameter where its side is `T0`
//! or `S1` ([`runs_with_loop`]), against it on `T1` and `S0`.
//!
//! **Passed reflex vertices** are pinned to the chart line nearest
//! them along their region side, by arc length: knot `k = round(f n)` for the fraction `f`, which
//! must be inside the side (`1 ≤ k ≤ n − 1`) and no other passed vertex's on that side. Where one is
//! not, `n` is raised by one for the whole layout and the knots taken again, before anything is
//! built: at most up to [`MAX_SPANS`] (16), the most the Spans field takes.
//!
//! **λ at a kink**. `λ_v = ½ (ℓ₋ + ℓ₊) / d`, `ℓ∓` the arc length of the run
//! over the span before and after `v`. The run's arc length is proportional between its stops,
//! so each `ℓ` is a stop-to-stop arc length divided by that stretch's span count:
//! positive, since every arc length is validated finite and positive by the layout. A split point
//! that is not a stop lies at the place that map gives it, which the plan records
//! ([`FillPlan::boundary_at`]): the attachment's join is there.
//!
//! **λ across to another loop**. The cross speed `λ` is the along speed, a square
//! cell at the kink. In one loop's layouts a kink's column runs to a star point, with free points
//! between. With holes, a column may run straight across to another loop point: a ring's seam
//! (`c` = 1 region), or the pieces' seams and cuts through their regular middles (`c` = 2). When
//! that point is a kink too, both inner points of the column are fixed, one `λ` from each end, on
//! a column of `c n` knot units whose chord is `L` ([`FillPlan::seated`], once the loop points are
//! measured). Two things can go wrong there, and they ask for different cures:
//! - **At a smooth kink** (inside an edge, or a vertex whose turn is straight), a long `λ`
//!   crowds the column: a round rim's, `λ` 6.5 along a seam of 10 in 6 spans, leaves its free
//!   points 2 mm and folds them. The ratio of `λ` to the column's mean speed `L/(c n)` is the along
//!   spacing over the across spacing, the same at every `n`, so more spans do not cure it. A smooth
//!   kink does not need a square cell (the run is smooth through it, so its rows follow the loop
//!   whatever the speed), so its `λ` is taken down to the column's mean speed where above it.
//! - **At a corner** (a turn other than 180°), the run is still C2 across the kink, so its cage
//!   rows round the corner, and only an inner point about one along span deep holds the strip's
//!   second row inside the loop (a square rim's corners round a circular hole: at `λ` 3.0 or 5.5
//!   against the along 6.7
//!   that row came out past the side, a net turning back; at 6.7 it did not). So a corner keeps its
//!   `λ`, and the room comes from the spans instead: `λ n` is the same at every `n` (each `ℓ` is
//!   a stretch over its span count), the chord is not, so `n` is raised until every column fits.
//!
//! **The room** (one rule for both ends). Along the chord each inner point lies within its `λ` of
//! its end, so the column's middle (from one inner point to the other) spans at least
//! `L − λ_a − λ_b` of it. The rule asks it to keep at least one mean span, `L/(c n)`:
//! `λ_a + λ_b ≤ L (1 − 1/(c n))`. Then the column's control polygon runs one way along the chord
//! (variation diminishing: so does its curve, with no cusp), with room for its free points. With
//! `U = λ n` (a smooth end's taken at most `L / c`) this is `n ≥ (U_a + U_b + L/c) / L`, and the
//! least such `n` is the plan's spans, made again by [`fill_plan`] at those spans and its loop's
//! points placed again (a split point between passed reflex vertices' stops can move, since their
//! knots do not scale with `n`; the room is then taken again). Two smooth ends always fit at `c n ≥ 3`
//! (`2 L/(c n) ≤ L (1 − 1/(c n))`): only corners raise `n`. Past [`MAX_SPANS`] the fill is
//! refused naming the point and the way out. A square of side 20 round a circle of radius 5: a
//! corner's `U` 20, the circle's 7.85, `L` 9.14
//! give `n ≥ 4.05`, so 5. Round a hexagon of side 6 instead: the extra ends' `U` 4 (smooth, `L` 4)
//! and the hexagon corner's 6
//! give `n ≥ 3.5`, so 4. Round openings in two pieces: every end smooth, so 3 stays. Columns with
//! one kink keep their `λ`.
//!
//! **λ across the opening** (one loop's layouts). In a layout of one loop a kink's column
//! runs to a star point, with free points beyond it, and a smooth kink's square cell is as wrong
//! there as on a seam: the cell is as deep across as it is long along, so a long or narrow opening
//! gets first cells deeper than the opening is wide. The start then crowds or folds them, and pass
//! 2 turns that row into the neighbour's tangent plane at its full length, so a filled window of a
//! curved face rose far off it (a window 150 × 49 in a cylinder of radius 25: `λ` 32.6 against
//! about 5.4 across, the sheet 84 from the axis; a dome, and on a window with narrow tips frame
//! points far out at them). So a smooth kink's `λ` is taken down to the mean speed of its way
//! across
//! the opening, as on a seam: the straight way from the kink's loop point to the opening's middle
//! (the mean of the loop's points, [`FillPlan::boundary_at`]'s), over the knot units of the
//! column to the middle, `c n`, `c` the regions it crosses to there
//! ([`Family::regions_to_middle`]: a fan's star point is its middle, 1; the O-grid's and the
//! lens's middle lies half a region past their star points, 1.5). Corners keep their `λ` (above:
//! their rows need it), and so does a cut, whose pieces' middles are not the opening's. A round
//! hole of radius 10 at `n = 3`: `10 / 4.5 = 2.22` (the along speed was 5.24). An equilateral
//! triangle of side 20 at `n = 2`: its side's middle `10/√3` from the centroid, `λ = 5/√3`
//! (was 5). In a long opening the way to the middle is mostly along it, and Fill takes `λ` down
//! further, to the room straight across (`tspline_fill`'s notes, The room across;
//! [`FillPlan::units_across`]).
//!
//! **Spans for the ring rule** (no blending function may read one line of the sheet
//! twice along its knots, so every closed line round a region needs at least `p + 2` squares
//! across it). In the O-grid a line one square in from the centre's side, in the ring charts, goes
//! round the centre and is one line on both sides of it: a function anchored in the centre reads it
//! `n + 2` lines apart (the centre's `n` squares and one each side). In the lens the line one square
//! from a corner chart's spoke goes up through the corner chart, along the middle chart across from
//! it and back down the other corner chart: in the corner chart's extended chart its two copies are
//! `3n − 2k` lines apart for the `k`-th line, `n + 2` at the nearest (`k = n − 1`). A function's
//! knots span `p + 1` intervals, so the two copies are both among one function's knots exactly when
//! `n + 2 ≤ p + 1`: the rule asks `n ≥ p`. So the O-grid's and the lens's spans are raised to `p`
//! (3 for a cubic, which the default of 2 would break), and the corner ring's and a cut's too,
//! there conservatively: neither is derived here (the corner ring's charts turn round its centre,
//! which the atlas does not build yet; a cut's pieces meet along seams), nor for the two pieces of
//! an
//! opening with holes, raised as a cut is (their fans meet along seams too). Fans and one chart
//! keep the spans asked: their lines all end on the loop. The ring round one hole
//! needs no raise for the ring rule (its lines across end on its two loops, and a line round the
//! hole crosses `k n ≥ 8` squares, `k ≥ 4` regions, so no function's `p + 1 = 4` knot intervals
//! read it twice), but it is raised to 3 for its kinks, at either degree: every seam column of a
//! ring chart runs from a split point of the rim (row 0) to one of the hole (row `n`), each a kink
//! whose first inner point is fixed at `e + λ b`, on rows 1 and `n − 1`. At `n = 2`
//! those are one point with two different places to be, and the start can hold only one (two
//! claims on a point leave it where the plan put it, `start_roles`); `n ≥ 3` keeps them apart.
//! The spans used are [`FillPlan::spans`].
//!
//! **Small islands cut in the pieces**. A piece of the two-piece layout
//! with more sides than the largest fan is cut, and its cut lands on an island (a piece has one rim
//! side, so two loop sides about half apart pair it with an island). On a small island its first
//! cells there are about 1:10 (`λ` about 0.8 along against kites about 10 long), and the start
//! shears them: four islands of radius 3 in a pocket of radius 25 overlapped the sheet by 0.26% of the
//! opening, though the result passed the solid proof and the B-rep check. More spans do not cure
//! it (the ratio is the same at every `n`). In a plane the start is opened after (the `unfold`
//! module); on a curved face the limit stands. Two ways out are open there: fans up to 10 for the pieces, so
//! none is cut (against the 8 every fan keeps to), or `λ` at a cut's fans' middles from the
//! column's speed on the plan's cage (one loop's fans are capped by the opening's middle, above,
//! but not a cut's pieces).
//!
//! # Certificates
//!
//! [`TSpline::from_charts`]' own checks (conforming joins, fans, the ring rule, (Z)),
//! run when the cage is made ([`FillPlan::cage`]). Every value is an integer in units of `d`,
//! exact, so the joins' carried values agree bit for bit.
//!
//! # Refusals
//!
//! Sizes past [`MAX_CHARTS`], [`MAX_POINTS`] (the cage's), the start solve's
//! `ordered_solve::MAX_COORDINATES` points and `MAX_SHARED_UNKNOWNS` shared points, each naming the
//! count, the limit and what to change, before any chart is built; passed reflex vertices that
//! need more than [`MAX_SPANS`] spans. `Invalid`: a degree other than 1 or 3, spans outside 2 to
//! 16 for a cubic (rule (Z): a star point stands 2 squares from the loop) or 1 to 16 for a linear
//! cage, and positions for a cage other than one per loop point.
//!
//! # Work
//!
//! Linear in the charts and points; the passed vertices' knots taken at most [`MAX_SPANS`] times.
//!
//! Not upstream. Deviations: the cage is built from the plan in a second call ([`FillPlan::cage`]),
//! after the caller has measured the loop's points the plan names (the kernel's), so the plan is
//! made before anything is evaluated; a run is named here by its first part along the loop, and
//! the cage's own [`TSpline::sheet_run`] normalises it to its lowest chart.

use std::collections::{BTreeMap, BTreeSet};

use super::attach::{Stop, StopPin};
use super::{
    ChartDef, Join, Segment, Side, SplineError, SplineResult, TSpline, MAX_CHARTS, MAX_POINTS,
};
use crate::layout::{Family, Layout, LoopPos, Point};
use crate::ordered_solve::{MAX_COORDINATES, MAX_SHARED_UNKNOWNS};
use crate::plan::vec::VecExt as _;
use cad_geom::bezier::HPoint;
use cad_values::Vec3;

/// The most spans per region side.
pub const MAX_SPANS: usize = 16;

/// A region side's chart side, by its place in the region (`q_e q_e+1`).
const SIDE_OF: [Side; 4] = [Side::T0, Side::S1, Side::T1, Side::S0];

/// Whether a run named by `side` (its own part) goes along the loop: `T0` and `S1` run from the
/// region's corner `e` to `e + 1`, which is the loop's way (module notes).
#[must_use]
pub fn runs_with_loop(side: Side) -> bool {
    matches!(side, Side::T0 | Side::S1)
}

/// The parameter at the fraction `f` of an edge's interval `[a, b]`, walked from `a`
/// (`from_start`) or from `b`: the affine map each loop edge's places take ([`LoopPos::at`],
/// [`FillPlan::boundary_at`]), its ends exact (`a` and `b` themselves at `f` = 0 and 1).
#[must_use]
pub fn interval_at([a, b]: [f64; 2], f: f64, from_start: bool) -> f64 {
    let to_end = if from_start { f } else { 1.0 - f };
    if to_end == 0.0 {
        a
    } else if to_end == 1.0 {
        b
    } else if from_start {
        a + f * (b - a)
    } else {
        b - f * (b - a)
    }
}

/// `u`'s fraction of `[a, b]` (`a < b`): the inverse of [`interval_at`] from `a`, exactly 0 at `a`
/// and 1 at `b`. Places a station of a run between two of its chain's vertices.
#[must_use]
pub fn fraction_in(u: f64, [a, b]: [f64; 2]) -> f64 {
    if u == a {
        0.0
    } else if u == b {
        1.0
    } else {
        (u - a) / (b - a)
    }
}

/// How fast [`interval_at`] of [`fraction_in`] runs: the parameter's change on the interval `[a, b]`
/// of an edge per unit of `u` on `[u0, u1]`, negative where they run opposite ways.
#[must_use]
pub fn interval_speed([a, b]: [f64; 2], [u0, u1]: [f64; 2], same_way: bool) -> f64 {
    let speed = (b - a) / (u1 - u0);
    if same_way {
        speed
    } else {
        -speed
    }
}

/// A run of the loop on the plan's cage (module notes).
#[derive(Clone, Debug, PartialEq)]
pub struct FillRun {
    /// The chart of its first part along the loop.
    pub chart: usize,
    /// That part's side.
    pub side: Side,
    /// The loop vertex it starts at: a corner, or a closed run's anchor.
    pub from: usize,
    /// The loop vertex it ends at: a corner, or `from` again on a closed run or a run meeting
    /// itself.
    pub to: usize,
    /// Whether it is closed (the O-grid's).
    pub closed: bool,
    /// Its stops in loop order from `from`: the loop vertex each pins and the cage place it is
    /// pinned to. A closed run's anchor first.
    pub stops: Vec<(usize, Stop)>,
}

/// A kink of a run (module notes): a split point, a closed run's anchor or a passed reflex vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kink {
    /// The run, by its place in [`FillPlan::runs`].
    pub run: usize,
    /// Its place on the loop.
    pub at: LoopPos,
    /// The loop vertex it is on, where it is on one.
    pub vertex: Option<usize>,
    /// The chart of its column.
    pub chart: usize,
    /// The chart's side on the loop the column crosses.
    pub side: Side,
    /// The column's value along that side, in the chart's own parameter.
    pub along: f64,
    /// `λ` (module notes): the cross speed asked at the kink, model units per knot unit.
    pub lambda: f64,
    /// Where the kink's column runs straight across to another loop point (module notes, λ across
    /// to another loop): the kink's loop point and that point, by their places in [`Layout::boundary`], and
    /// the regions the column crosses; none where it ends at a star point or inside a side.
    pub across: Option<(usize, usize, usize)>,
}

/// A layout's atlas, before its points (module notes).
#[derive(Clone, Debug, PartialEq)]
pub struct FillPlan {
    /// The layout.
    pub layout: Layout,
    /// The spans per region side, raised past the one asked where the ring rule or passed reflex vertices need it (module notes).
    pub spans: usize,
    /// The degree both ways.
    pub degree: usize,
    /// The charts, one per region.
    pub charts: Vec<ChartDef>,
    /// The joins.
    pub joins: Vec<Join>,
    /// The cage's points.
    pub points: usize,
    /// The points on joins and star points: the start solve's shared unknowns.
    pub shared: usize,
    /// The runs of the loop, in the layout's order.
    pub runs: Vec<FillRun>,
    /// The kinks, run by run in loop order.
    pub kinks: Vec<Kink>,
    /// Where each loop point lies ([`Layout::boundary`]'s order), split points that are not stops
    /// where the attachment's map puts them.
    pub boundary_at: Vec<LoopPos>,
}

fn invalid<T>(msg: impl Into<String>) -> SplineResult<T> {
    Err(SplineError::Invalid(msg.into()))
}

fn too_large<T>(msg: String) -> SplineResult<T> {
    Err(SplineError::TooLarge(msg))
}

/// The opening's middle for the cap of a one-loop layout's kinks (module notes, λ across the
/// opening): the mean of the loop's points `at`, [`FillPlan::boundary_at`]'s; `None` for no point
/// or a mean that is not finite.
fn opening_middle(at: &[Vec3]) -> Option<Vec3> {
    let count = small(at.len());
    let m = at.iter().fold(Vec3::ZERO, |acc, &p| acc + p) / count;
    (count > 0.0 && m.is_finite()).then_some(m)
}

fn small(x: usize) -> f64 {
    f64::from(u32::try_from(x).unwrap_or(u32::MAX))
}

/// The chart's values along a side at the corner `e` of its region (`e` the side's first corner
/// walked round the region): `0` or `n`.
fn value_at_corner(e: usize, n: usize) -> f64 {
    match e {
        0 | 1 => 0.0,
        _ => small(n),
    }
}

/// The chart's value along region side `e`, `k` spans from the side's first corner along the loop.
fn value_along(e: usize, k: usize, n: usize) -> f64 {
    match e {
        0 | 1 => small(k),
        _ => small(n.saturating_sub(k)),
    }
}

/// The line `k` spans from region side `e`'s first corner along the loop, counted from the chart's
/// first domain line along that side.
fn index_along(e: usize, k: usize, n: usize) -> usize {
    match e {
        0 | 1 => k,
        _ => n.saturating_sub(k),
    }
}

/// The frame counts of a region whose sides `loop_side` lie on the loop.
fn frames_of(loop_side: [bool; 4], h: usize) -> [usize; 4] {
    let f = |e: usize| {
        if loop_side.get(e).copied().unwrap_or(false) {
            h
        } else {
            0
        }
    };
    // S0 is region side 3, S1 side 1, T0 side 0, T1 side 2
    [f(3), f(1), f(0), f(2)]
}

/// A chart of `n × n` unit squares with `frames`, every line complete.
fn chart(n: usize, frames: [usize; 4]) -> ChartDef {
    let [fs0, fs1, ft0, ft1] = frames;
    let line = |lo: usize, hi: usize| -> Vec<Option<f64>> {
        (0..=(lo + n + hi))
            .map(|i| Some(small(i) - small(lo)))
            .collect()
    };
    let s = line(fs0, fs1);
    let t = line(ft0, ft1);
    let (ns, nt) = (s.len(), t.len());
    let mut segments: Vec<Segment> = (0..ns)
        .map(|i| Segment::Column {
            i,
            j0: 0,
            j1: nt - 1,
        })
        .collect();
    segments.extend((0..nt).map(|j| Segment::Row {
        j,
        i0: 0,
        i1: ns - 1,
    }));
    ChartDef { s, t, segments }
}

/// The passed reflex vertices' knots (module notes) at `n` spans, or `None` where one has none.
fn passed_knots(layout: &Layout, n: usize) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    let mut taken = BTreeSet::new();
    for p in &layout.passed {
        let k = (p.fraction * small(n)).round();
        if !(k >= 1.0 && k <= small(n) - 1.0) {
            return None;
        }
        // `k` is a whole number from 1 to n − 1
        let k = (1..n).find(|&x| small(x) == k)?;
        if !taken.insert((p.run, p.side, k)) {
            return None;
        }
        out.push(k);
    }
    Some(out)
}

/// The atlas plan of `layout` at `spans` spans and degree `degree` (module notes).
///
/// # Errors
/// The module notes' refusals.
pub fn fill_plan(layout: Layout, spans: usize, degree: usize) -> SplineResult<FillPlan> {
    if degree != 1 && degree != 3 {
        return Err(SplineError::Unsupported(format!(
            "a fill's cage is cubic or linear, not of degree {degree}"
        )));
    }
    let least = if degree == 3 { 2 } else { 1 };
    if !(least..=MAX_SPANS).contains(&spans) {
        return invalid(format!(
            "a fill of degree {degree} takes {least} to {MAX_SPANS} spans, not {spans}: rule (Z) keeps a star point 2 squares from the loop"
        ));
    }
    let h = (degree - 1) / 2;
    let count = layout.regions.len();
    if count > MAX_CHARTS {
        return too_large(format!(
            "the opening needs {count} charts; the most is {MAX_CHARTS}: make fewer of its points corners"
        ));
    }
    // the passed reflex vertices' knots, `n` raised until each has its own
    // the ring rule's spans (module notes, Spans for the ring rule)
    let mut n = match layout.family {
        Family::OGrid | Family::Lens | Family::CornerRing | Family::Cut(_) | Family::Pieces(_) => {
            spans.max(degree)
        }
        // the ring's two runs need their own first inner rows (module notes)
        Family::Ring => spans.max(3),
        Family::Fan(_) | Family::OneChart => spans,
    };
    let knots = loop {
        if let Some(k) = passed_knots(&layout, n) {
            break k;
        }
        if n >= MAX_SPANS {
            return too_large(format!(
                "the opening's passed reflex vertices need more than {MAX_SPANS} spans per side, each on its own line"
            ));
        }
        n += 1;
    };
    // the loops' sides, and each region side's owner
    let loop_sides = layout.loop_sides();
    let mut owner: BTreeMap<(Point, Point), (usize, usize)> = BTreeMap::new();
    for (r, q) in layout.regions.iter().enumerate() {
        for e in 0..4 {
            if let (Some(&a), Some(&b)) = (q.get(e), q.get((e + 1) & 3)) {
                owner.insert((a, b), (r, e));
            }
        }
    }
    let side_of = |e: usize| SIDE_OF.get(e).copied().unwrap_or(Side::T0);
    // joins, and each chart's frames
    let mut joins = Vec::new();
    let mut charts = Vec::new();
    let mut interior = 0usize;
    for (r, q) in layout.regions.iter().enumerate() {
        let mut on_loop = [false; 4];
        for e in 0..4 {
            let (Some(&a), Some(&b)) = (q.get(e), q.get((e + 1) & 3)) else {
                continue;
            };
            if loop_sides.contains(&(a, b)) {
                if let Some(x) = on_loop.get_mut(e) {
                    *x = true;
                }
                continue;
            }
            let Some(&(r2, e2)) = owner.get(&(b, a)) else {
                return invalid("a region side with no region across it: a defect of the layout");
            };
            if (r2, e2) > (r, e) {
                interior += 1;
                joins.push(Join {
                    a: (r, side_of(e)),
                    b: (r2, side_of(e2)),
                });
            }
        }
        charts.push(chart(n, frames_of(on_loop, h)));
    }
    // sizes, before anything is built
    let shared =
        interior * n.saturating_sub(1) + layout.inner.len() + layout.splits.len() * (1 + h);
    if shared > MAX_SHARED_UNKNOWNS {
        return too_large(format!(
            "the opening needs {shared} shared points; the most is {MAX_SHARED_UNKNOWNS}: use fewer spans"
        ));
    }
    let points = TSpline::point_count([degree; 2], &charts, &joins)?;
    let most = MAX_POINTS.min(MAX_COORDINATES);
    if points > most {
        return too_large(format!(
            "the opening needs {points} cage points; the most is {most}: use fewer spans"
        ));
    }
    // runs, stops and kinks
    let (pos, totals) = layout.arcs();
    let mut runs = Vec::new();
    let mut kinks = Vec::new();
    let mut at_of: BTreeMap<Point, LoopPos> = BTreeMap::new();
    for (ri, run) in layout.runs.iter().enumerate() {
        let m = run.points.len().saturating_sub(1);
        let vertex_of = |p: Point| -> Option<usize> {
            match p {
                Point::Corner(v) => Some(v),
                Point::Split(k) => layout.splits.get(k).and_then(|s| s.vertex),
                Point::Inner(_) => None,
            }
        };
        let (Some(&first), Some(&last)) = (run.points.first(), run.points.last()) else {
            return invalid("a run with no points: a defect of the layout");
        };
        let (Some(from), Some(to)) = (vertex_of(first), vertex_of(last)) else {
            return invalid("a run whose ends are on no vertex: a defect of the layout");
        };
        let l = layout.loop_of(from);
        let total = totals.get(l).copied().unwrap_or(0.0);
        let start = pos.get(from).copied().unwrap_or(0.0);
        let rel = |abs: f64| -> f64 {
            let r = abs - start;
            if r < 0.0 {
                r + total
            } else {
                r
            }
        };
        let length = if from == to {
            total
        } else {
            rel(pos.get(to).copied().unwrap_or(0.0))
        };
        // each part: its chart, its region side
        let mut parts = Vec::new();
        for w in run.points.windows(2) {
            let [a, b] = w else {
                continue;
            };
            let Some(&(r, e)) = owner.get(&(*a, *b)) else {
                return invalid("a run side in no region: a defect of the layout");
            };
            parts.push((r, e));
        }
        let Some(&(c0, e0)) = parts.first() else {
            return invalid("a run of no side: a defect of the layout");
        };
        // the stops: (loop u, run-relative arc, loop vertex, stop)
        let mut stops: Vec<(usize, f64, usize, Stop)> = Vec::new();
        if run.closed {
            stops.push((
                0,
                0.0,
                from,
                Stop {
                    chart: c0,
                    pin: StopPin::Corner(e0),
                },
            ));
        }
        for (i, p) in run.points.iter().enumerate().take(m).skip(1) {
            let Point::Split(k) = p else {
                continue;
            };
            let Some(v) = layout.splits.get(*k).and_then(|s| s.vertex) else {
                continue;
            };
            let Some(&(r, e)) = parts.get(i) else {
                continue;
            };
            stops.push((
                i * n,
                rel(pos.get(v).copied().unwrap_or(0.0)),
                v,
                Stop {
                    chart: r,
                    pin: StopPin::Corner(e),
                },
            ));
        }
        let mut passed_here = Vec::new();
        for (p, &k) in layout.passed.iter().zip(&knots) {
            if p.run != ri {
                continue;
            }
            let Some(&(r, e)) = parts.get(p.side) else {
                return invalid("a passed reflex vertex on no part: a defect of the layout");
            };
            // the frame lines before the chart's first domain line, along s and along t
            let Some(frames) = charts.get(r).map(|c| {
                let before = |line: &[Option<f64>]| {
                    line.iter()
                        .take_while(|x| matches!(x, Some(v) if *v < 0.0))
                        .count()
                };
                (before(&c.s), before(&c.t))
            }) else {
                continue;
            };
            let value = value_along(e, k, n);
            // T sides cross the s lines, S sides the t lines
            let index = match side_of(e) {
                Side::T0 | Side::T1 => frames.0,
                Side::S0 | Side::S1 => frames.1,
            } + index_along(e, k, n);
            let u = p.side * n + k;
            let arc = rel(pos.get(p.vertex).copied().unwrap_or(0.0));
            let stop = Stop {
                chart: r,
                pin: StopPin::Line(side_of(e), index),
            };
            stops.push((u, arc, p.vertex, stop));
            passed_here.push((u, p.vertex, r, e, value));
        }
        stops.sort_by_key(|s| s.0);
        // stretches between stops, with the run's ends
        let mut marks: Vec<(usize, f64)> = vec![(0, 0.0)];
        marks.extend(stops.iter().filter(|s| s.0 > 0).map(|s| (s.0, s.1)));
        marks.push((m * n, length));
        let per_span = |a: (usize, f64), b: (usize, f64)| -> f64 {
            (b.1 - a.1) / small(b.0.saturating_sub(a.0).max(1))
        };
        let stretch = |u: usize, after: bool| -> f64 {
            // the stretch holding the span after `u` (or before it)
            for w in marks.windows(2) {
                if let [a, b] = w {
                    let inside = if after {
                        a.0 <= u && u < b.0
                    } else {
                        a.0 < u && u <= b.0
                    };
                    if inside {
                        return per_span(*a, *b);
                    }
                }
            }
            0.0
        };
        let arc_at = |u: usize| -> f64 {
            for w in marks.windows(2) {
                if let [a, b] = w {
                    if a.0 <= u && u <= b.0 {
                        if u == a.0 {
                            return a.1;
                        }
                        if u == b.0 {
                            return b.1;
                        }
                        return a.1 + small(u - a.0) * per_span(*a, *b);
                    }
                }
            }
            0.0
        };
        let abs_of = |r: f64| -> f64 {
            let x = start + r;
            if x >= total {
                x - total
            } else {
                x
            }
        };
        // the run's split points and its anchor: their places and kinks
        for (i, p) in run.points.iter().enumerate() {
            let Point::Split(k) = p else {
                continue;
            };
            let interior_point = i > 0 && i < m;
            if !(interior_point || (run.closed && i == 0)) {
                continue;
            }
            let u = i * n;
            let vertex = layout.splits.get(*k).and_then(|s| s.vertex);
            let at = match vertex {
                Some(v) => LoopPos { edge: v, at: 0.0 },
                None => layout.place(l, abs_of(arc_at(u))),
            };
            at_of.insert(*p, at);
            let (before, after) = if run.closed && i == 0 {
                (stretch(m * n, false), stretch(0, true))
            } else {
                (stretch(u, false), stretch(u, true))
            };
            let Some(&(r, e)) = parts.get(i) else {
                continue;
            };
            // the column at the kink: the region's side before its corner `q_e`, across the loop
            let first = layout
                .regions
                .get(r)
                .and_then(|q| q.get((e + 3) & 3))
                .copied();
            // only the holes' layouts' columns run to another loop (module notes): a cut of
            // one loop keeps its kinks as they were
            let holes = matches!(layout.family, Family::Ring | Family::Pieces(_));
            let across = first.filter(|_| holes).and_then(|f| {
                let (far, count) = straight_to_loop(&layout, *p, f)?;
                let at_boundary = |x: Point| layout.boundary.iter().position(|&b| b == x);
                Some((at_boundary(*p)?, at_boundary(far)?, count))
            });
            kinks.push(Kink {
                run: ri,
                at,
                vertex,
                chart: r,
                side: side_of(e),
                along: value_at_corner(e, n),
                lambda: 0.5 * (before + after),
                across,
            });
        }
        for (u, v, r, e, value) in passed_here {
            kinks.push(Kink {
                run: ri,
                at: LoopPos { edge: v, at: 0.0 },
                vertex: Some(v),
                chart: r,
                side: side_of(e),
                along: value,
                lambda: 0.5 * (stretch(u, false) + stretch(u, true)),
                across: None,
            });
        }
        runs.push(FillRun {
            chart: c0,
            side: side_of(e0),
            from,
            to,
            closed: run.closed,
            stops: stops.into_iter().map(|(_, _, v, s)| (v, s)).collect(),
        });
    }
    if kinks
        .iter()
        .any(|k| !(k.lambda.is_finite() && k.lambda > 0.0))
    {
        return invalid("a kink's cross speed is not positive: a defect of the plan");
    }
    let boundary_at = layout
        .boundary
        .iter()
        .map(|&p| match p {
            Point::Corner(v) => LoopPos { edge: v, at: 0.0 },
            q => at_of
                .get(&q)
                .copied()
                .unwrap_or(LoopPos { edge: 0, at: 0.0 }),
        })
        .collect();
    Ok(FillPlan {
        layout,
        spans: n,
        degree,
        charts,
        joins,
        points,
        shared,
        runs,
        kinks,
        boundary_at,
    })
}

/// The loop point a column reaches going straight from the loop point `near` through `first`
/// (module notes, λ at a kink), and the regions it crosses: on through every regular inner point
/// (valence 4), where the straight way on is the one neighbour of the point that shares no region
/// side with the way in; `None` where it reaches a star point first.
fn straight_to_loop(layout: &Layout, near: Point, first: Point) -> Option<(Point, usize)> {
    let (mut from, mut at, mut count) = (near, first, 1usize);
    for _ in 0..layout.regions.len() {
        let Point::Inner(k) = at else {
            return Some((at, count));
        };
        if layout.inner.get(k).copied() != Some(4) {
            return None;
        }
        // the inner point's neighbours, and those beside the way in
        let mut around: Vec<Point> = Vec::new();
        let mut beside: Vec<Point> = Vec::new();
        for q in &layout.regions {
            for c in 0..4 {
                let (Some(&x), Some(&y)) = (q.get(c), q.get((c + 1) & 3)) else {
                    continue;
                };
                if x == at && !around.contains(&y) {
                    around.push(y);
                }
                if y == at && !around.contains(&x) {
                    around.push(x);
                }
            }
            if let Some(c) = q.iter().position(|&x| x == at) {
                let (before, after) = (q.get((c + 3) & 3).copied(), q.get((c + 1) & 3).copied());
                if before == Some(from) {
                    beside.extend(after);
                }
                if after == Some(from) {
                    beside.extend(before);
                }
            }
        }
        let on: Vec<Point> = around
            .iter()
            .copied()
            .filter(|&x| x != from && !beside.contains(&x))
            .collect();
        let [next] = on.as_slice() else {
            return None;
        };
        (from, at, count) = (at, *next, count + 1);
    }
    None
}

impl FillPlan {
    /// The plan with its kinks seated on the loop's points (module notes, λ across to another
    /// loop): `place` the loop's point at a place ([`FillPlan::boundary_at`]'s, as the caller
    /// evaluates them for [`FillPlan::cage`]). Its spans are raised until every column joining two
    /// kinks has room for their inner points, the loop's points placed again after each raise (a
    /// split point between passed reflex vertices, whose stops sit on knots that do not scale with
    /// `n`, moves), then each smooth kink's `λ` is taken down to its column's mean speed where above
    /// it: across to the other loop, or in a layout of one loop to the opening's middle (module
    /// notes, λ across the opening). The plan and its loop's points, in [`Layout::boundary`]'s
    /// order.
    ///
    /// # Errors
    /// `Unsupported` where the room needs more than [`MAX_SPANS`] spans, naming the point and the
    /// way out; `Invalid` for a place that is not finite, or two loop points a column joins that
    /// coincide (a defect); [`fill_plan`]'s; `place`'s.
    pub fn seated(
        self,
        place: &mut dyn FnMut(LoopPos) -> SplineResult<Vec3>,
    ) -> SplineResult<(FillPlan, Vec<Vec3>)> {
        let mut plan = self;
        let mut at = plan.places(place)?;
        for _ in 0..=MAX_SPANS {
            let need = plan.spans_for_room(&at)?;
            if need <= plan.spans {
                break;
            }
            if need > MAX_SPANS {
                let near = plan.tightest(&at)?;
                return Err(SplineError::Unsupported(format!(
                    "the opening's loops come too close at {near:?} for the corner there: its cells need {need} spans a side, the most is {MAX_SPANS}: move the hole away from the rim there, or make that corner straight"
                )));
            }
            plan = fill_plan(plan.layout.clone(), need, plan.degree)?;
            at = plan.places(place)?;
        }
        let n = small(plan.spans);
        let caps: Vec<Option<f64>> = plan
            .kinks
            .iter()
            .map(|k| {
                let (near, far, count) = k.across?;
                if !plan.smooth(k) {
                    return None;
                }
                let chord = at.get(near)?.dist(*at.get(far)?);
                Some(chord / (small(count) * n))
            })
            .collect();
        // one loop's layouts: a smooth kink's column runs to a star point, and its room is the
        // way from the kink to the opening's middle (module notes, λ across the opening)
        let middle = opening_middle(&at);
        let reach = plan.layout.family.regions_to_middle();
        let caps: Vec<Option<f64>> = caps
            .into_iter()
            .zip(&plan.kinks)
            .map(|(cap, k)| {
                if cap.is_some() || k.across.is_some() || !plan.smooth(k) {
                    return cap;
                }
                let (Some(o), Some(c)) = (middle, reach) else {
                    return None;
                };
                let v = plan
                    .boundary_at
                    .iter()
                    .position(|b| *b == k.at)
                    .and_then(|i| at.get(i))?;
                let room = v.dist(o) / (c * n);
                (room.is_finite() && room > 0.0).then_some(room)
            })
            .collect();
        for (k, cap) in plan.kinks.iter_mut().zip(caps) {
            if let Some(cap) = cap {
                k.lambda = k.lambda.min(cap);
            }
        }
        if plan
            .kinks
            .iter()
            .any(|k| !(k.lambda.is_finite() && k.lambda > 0.0))
        {
            return invalid("a kink's cross speed is not positive: a defect of the plan");
        }
        Ok((plan, at))
    }

    /// The knot units a smooth kink's column runs from the loop to the loop across, in a layout of
    /// one loop: twice its way to the opening's middle (module notes, λ across the opening); `None`
    /// where that rule does not apply ([`Family::regions_to_middle`]).
    #[must_use]
    pub fn units_across(&self) -> Option<f64> {
        let regions = self.layout.family.regions_to_middle()?;
        Some(2.0 * regions * small(self.spans))
    }

    /// The loop's points at [`FillPlan::boundary_at`], by `place`.
    fn places(
        &self,
        place: &mut dyn FnMut(LoopPos) -> SplineResult<Vec3>,
    ) -> SplineResult<Vec<Vec3>> {
        let mut at = Vec::new();
        for &pos in &self.boundary_at {
            let p = place(pos)?;
            if !p.is_finite() {
                return invalid("a loop point that is not finite");
            }
            at.push(p);
        }
        Ok(at)
    }

    /// Whether kink `k` is smooth (module notes): inside an edge, or on a vertex whose turn is
    /// straight, 180° exactly (the kernel's `rim_turn` snaps a turn within the check's angle).
    #[must_use]
    pub fn smooth(&self, k: &Kink) -> bool {
        k.vertex
            .is_none_or(|v| self.layout.vertices.get(v).is_some_and(|x| x.turn == 180.0))
    }

    /// The columns joining two kinks: each with its two kinks, its chord and its regions.
    fn kink_columns(&self, at: &[Vec3]) -> SplineResult<Vec<(usize, usize, f64, usize)>> {
        let mut out = Vec::new();
        for (a, k) in self.kinks.iter().enumerate() {
            let Some((near, far, count)) = k.across else {
                continue;
            };
            let Some(b) = self
                .kinks
                .iter()
                .position(|o| o.across == Some((far, near, count)))
            else {
                continue;
            };
            if b < a {
                continue;
            }
            let (Some(&p), Some(&q)) = (at.get(near), at.get(far)) else {
                return invalid("a kink's column off the loop's points: a defect of the plan");
            };
            let chord = p.dist(q);
            if !(chord.is_finite() && chord > 0.0) {
                return invalid("a kink's column joins two loop points that coincide: a defect");
            }
            out.push((a, b, chord, count));
        }
        Ok(out)
    }

    /// A kink's speed on a column of `chord` over `count` regions, times the spans (module notes):
    /// a corner's `λ n` (its along speed, the same at any `n`); a smooth kink's at most the
    /// column's, `chord / count`.
    fn unit_speed(&self, k: &Kink, chord: f64, count: usize) -> f64 {
        let along = k.lambda * small(self.spans);
        if self.smooth(k) {
            along.min(chord / small(count))
        } else {
            along
        }
    }

    /// The spans every column joining two kinks needs (module notes): the least `n` with
    /// `(U_a + U_b) / n ≤ chord (1 − 1/(c n))`, that is `n ≥ (U_a + U_b + chord / c) / chord`.
    fn spans_for_room(&self, at: &[Vec3]) -> SplineResult<usize> {
        let mut need = self.spans;
        for (a, b, chord, count) in self.kink_columns(at)? {
            let (Some(ka), Some(kb)) = (self.kinks.get(a), self.kinks.get(b)) else {
                continue;
            };
            let units = self.unit_speed(ka, chord, count) + self.unit_speed(kb, chord, count);
            let least = (units + chord / small(count)) / chord;
            if !least.is_finite() {
                return invalid("a kink's column of no length: a defect of the plan");
            }
            let n = (1..=MAX_SPANS + 1)
                .find(|&n| small(n) >= least)
                .unwrap_or(MAX_SPANS + 1);
            need = need.max(n);
        }
        Ok(need)
    }

    /// The loop point of the column that needs the most spans, for the refusal.
    fn tightest(&self, at: &[Vec3]) -> SplineResult<Vec3> {
        let mut best: Option<(f64, Vec3)> = None;
        for (a, b, chord, count) in self.kink_columns(at)? {
            let (Some(ka), Some(kb)) = (self.kinks.get(a), self.kinks.get(b)) else {
                continue;
            };
            let units = self.unit_speed(ka, chord, count) + self.unit_speed(kb, chord, count);
            let least = (units + chord / small(count)) / chord;
            let near = ka.across.and_then(|x| at.get(x.0).copied());
            if let Some(p) = near.filter(|_| best.is_none_or(|(l, _)| least > l)) {
                best = Some((least, p));
            }
        }
        best.map(|(_, p)| p)
            .ok_or_else(|| SplineError::Invalid("no column needs spans: a defect".into()))
    }

    /// The plan's cage with its points placed for a start (module notes): `at` the loop's points
    /// in [`Layout::boundary`]'s order, at [`FillPlan::boundary_at`]. Each inner point goes halfway
    /// from the loop points' centroid to the mean of the loop points of its regions, and every cage
    /// point at its chart's bilinear map of its region's corners at its parameters (frames
    /// extrapolated), weight 1: a plane loop gives a plane cage. Its points only have to be near
    /// the loop for the attachment to pair its sides with their chains; the start sets them.
    ///
    /// # Errors
    /// `Invalid` for a count of `at` other than the loop points'; [`TSpline::from_charts`]'.
    pub fn cage(&self, at: &[Vec3]) -> SplineResult<TSpline> {
        let first = TSpline::from_charts(
            [self.degree; 2],
            &self.charts,
            &self.joins,
            vec![HPoint::weighted(Vec3::ZERO, 1.0); self.points],
        )?;
        self.seat(&first, at)
    }

    /// `cage`, a cage of this plan's charts and spans whose T-mesh edits may have split or merged,
    /// with its points placed as [`FillPlan::cage`] places the plan's own (each at its chart's
    /// bilinear map, weight 1), so that a start solved on it depends on the loop and the T-mesh
    /// alone, never on where its points were: on the plan's own T-mesh, that very cage.
    ///
    /// # Errors
    /// As [`FillPlan::cage`]; `Invalid` for a cage of other charts.
    pub fn seat(&self, cage: &TSpline, at: &[Vec3]) -> SplineResult<TSpline> {
        if cage.chart_count() != self.charts.len() {
            return invalid("a cage whose charts are not the plan's");
        }
        let layout = &self.layout;
        if at.len() != layout.boundary.len() || at.iter().any(|p| !p.is_finite()) {
            return invalid(format!(
                "{} places for a loop of {} points",
                at.len(),
                layout.boundary.len()
            ));
        }
        let mut place: BTreeMap<Point, Vec3> = layout
            .boundary
            .iter()
            .copied()
            .zip(at.iter().copied())
            .collect();
        let centroid = at.iter().fold(Vec3::ZERO, |s, &p| s + p) * (1.0 / small(at.len().max(1)));
        for k in 0..layout.inner.len() {
            let mut sum = Vec3::ZERO;
            let mut count = 0usize;
            let mut seen = BTreeSet::new();
            for q in layout
                .regions
                .iter()
                .filter(|q| q.contains(&Point::Inner(k)))
            {
                for p in q {
                    if let (false, Some(&x)) = (matches!(p, Point::Inner(_)), place.get(p)) {
                        if seen.insert(*p) {
                            sum += x;
                            count += 1;
                        }
                    }
                }
            }
            let mean = if count == 0 {
                centroid
            } else {
                sum * (1.0 / small(count))
            };
            place.insert(Point::Inner(k), centroid + (mean - centroid) * 0.5);
        }
        let mut home: Vec<Option<(usize, usize)>> = vec![None; cage.points().len()];
        for c in 0..self.charts.len() {
            for (v, g) in cage
                .chart_points(c)
                .unwrap_or_default()
                .into_iter()
                .enumerate()
            {
                if let Some(slot) = home.get_mut(g) {
                    slot.get_or_insert((c, v));
                }
            }
        }
        let n = small(self.spans);
        let mut ctrl = Vec::new();
        for slot in &home {
            let Some((c, v)) = *slot else {
                return invalid("a cage point in no chart: a defect of the plan");
            };
            let (Some(q), Some((s, t))) = (
                layout.regions.get(c),
                cage.chart_mesh(c).and_then(|m| m.vertex_param(v)),
            ) else {
                return invalid("a chart with no region: a defect of the plan");
            };
            let corner = |i: usize| {
                q.get(i)
                    .and_then(|p| place.get(p))
                    .copied()
                    .unwrap_or(centroid)
            };
            let (u, w) = (s / n, t / n);
            let p = corner(0) * ((1.0 - u) * (1.0 - w))
                + corner(1) * (u * (1.0 - w))
                + corner(2) * (u * w)
                + corner(3) * ((1.0 - u) * w);
            ctrl.push(HPoint::weighted(p, 1.0));
        }
        TSpline::from_charts(cage.degree(), &cage.chart_defs(), cage.joins(), ctrl)
    }
}
