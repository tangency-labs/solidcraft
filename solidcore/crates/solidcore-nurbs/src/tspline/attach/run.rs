//! Attached sides of an atlas: a side of the
//! sheet is a *run* of chart sides between two sheet corners, through the straight points where
//! two charts meet on the sheet's side. What the `attach` module does along one chart's side (the
//! band rule,
//! the fit, the locked rows, the free row, the pieces) is read here along the whole run.
//!
//! # Runs
//!
//! [`TSpline::sheet_run`] walks from a chart side that is not joined to each end of it: where the
//! side across that end is joined, the point is a straight join point (two charts on the sheet's
//! side; three or more would be a slit, which the atlas refuses), and the run goes on along the
//! side of the chart across that meets the join there, found by the corner walk the atlas's fans
//! use (the `atlas` module's `walk`); where it is not joined, the point is a sheet corner and the
//! run ends. A run is named by its part in its lowest chart (the lowest side on a tie): any part
//! of a run names the same run, so an attachment saved as `(chart, side)` is normalised to it. A
//! side that comes back to itself goes round a ring of charts with no sheet corner: it is a closed
//! run ([`SheetRun::closed`], the `loops` module notes), from its anchor,
//! where its named part starts, round to the anchor. A run whose two ends are one sheet corner of
//! one chart, both of its sides there being parts of the run, meets itself
//! ([`SheetRun::meets_itself`]): it is an open run, fitted once, its last
//! columns written last.
//!
//! **The run's parameter `u`.** On the named part it is the chart's own value along the side,
//! exactly. Joins are isometric in knot units, so each other part's value `w` maps by a shift and
//! perhaps a sign, `u = u₀ ± (w − w₀)`, anchored where the walk entered the part (`w₀` the chart's
//! value at the join point, `u₀` the part before's value there): two parts meet at one value
//! exactly. Away from the anchors the map rounds, so a quantity is computed once in one of the two
//! parameters and carried, never mapped there and back where its bits matter.
//!
//! # The band rule on a run
//!
//! The one-chart rule (the `attach` module notes) asks that over the first span next to the side
//! the sheet be one tensor B-spline whose rows are cage rows. On a run it is checked part by part,
//! on the part's chart's extended chart (the `atlas` module notes), where rays run on through joins
//! by knot intervals and through star points by even steps: a planar T-spline whose surface over
//! the chart's domain, star squares aside, is the sheet's. The part's side is a sheet side of its
//! chart, so nothing is unfolded beyond it: the copy's outermost lines there are the chart's frame,
//! and the copy's side goes on along the run into the neighbours unfolded beside the chart. Over
//! the part's strip (the chart's domain along the side by its first span across), every blending
//! function of the copy that meets it in an area must be anchored on rows `0..=p` at a column of
//! the edge row, be no stand-in, have as knots along the window of the copy side's padded knot
//! vector at its column (along) and knots across that are one vector per row (across); and
//! each anchor on rows `0..=p` at a column whose functions reach the part must be a cage point.
//! That is the one-chart `strip` kept to the functions that shape the part, compared exactly in the
//! copy's own values; then over the part's strip the sheet is `Σ_a N_a(u) Σ_c R_c(x) P_ac`. All
//! parts' copies read one knot interval per line class through the joins, so the run's knot vector
//! `U` (the edge row's values in `u`, padded at the run's two ends, which are sheet corners with
//! frames) is each copy's along its part in exact arithmetic. Rule (Z) keeps star squares out of
//! every strip and corner face, and at `D ≥ 2` the anchors in a star point's rings read even knots,
//! so the check holds there as anywhere (the reviewer's derivation); stand-ins meet a
//! chart only in its star square.
//!
//! **The attach rule on a run** ([`TSpline::attach_rule_report`]) closes a cage that is not
//! analysis-suitable first ([`TSpline::closed_to_suitable_report`], its ring splits counted first),
//! then checks the band on every part and the one-chart spacing between attached sides
//! that share no corner, read on their rows' sheet-wide points so it holds through joins too (two
//! runs in different charts can come as close through a thin chart as opposite sides of one). Where
//! they do not hold, it makes them as the one-chart rule does, by refinement (knot insertion: the
//! surface stays):
//! the rows to the depth `p + h + 1` that are not complete lines of a part's chart are cut across it
//! (and, where the chart is shallower, the rows of the chart beyond its far side), the part's
//! columns that meet the band are cut out to the frame, and the spacing cuts are walked straight
//! across the charts from one side to the other; then [`TSpline::refine_report`] refines the atlas,
//! carrying each cut across the joins it reaches, splitting rings first where a cut would cross a
//! cluster (counted before anything changes and reported in `round_star`), and closing what its
//! T-junctions make. The rounds repeat until no cut is needed, and the band is then checked on every
//! part as above.
//!
//! # The fit on a run
//!
//! The fit is the one-chart fit (the `attach` module notes, The fit) on the run's strip: `U` along;
//! the
//! columns the edge row's points in run order (a join's once); each column's rows `0..=p` the
//! sheet-wide points the copy has there; each point's cross function from its own knots, read on
//! its part's copy. Jets are given in the named part's own cross parameter, as the one-chart fit
//! gives them in
//! its side's own. A part whose side is high where the named part's is low (or the other way) has
//! its cross parameter the other way round: with `x_part = τ_p + ε_p δ` and `x_named = τ_n + ε_n δ`
//! for the depth `δ` (`ε = −1` at a high side), `d/dx_named = ε_p ε_n d/dx_part`, so a cross
//! function's first derivative changes sign there and its second does not. The fitted points go
//! back into the atlas, rebuilt from its charts ([`TSpline::from_charts`]): its structure is the
//! same, so it keeps the rule.
//!
//! Two attached runs that meet at a sheet corner both fit the points where their rows cross. The
//! sides are fitted one after the other in a fixed order (order descending, then the named part's
//! S sides before T sides, then by name), so the result is deterministic. The one-chart tie rule
//! (the T
//! side wins) cannot hold at every corner of an atlas: round an n-gon every run is a T side at one
//! of its corners and an S side at the other, so the cage's winner at a corner may differ from
//! the kernel's `corner_block`'s. The cage only has to be close; the faces are exact either way.
//!
//! # Pieces and faces
//!
//! [`TSpline::attached_pieces_on`] cuts each chart as [`TSpline::attached_pieces`] cuts its one:
//! strips along its
//! attached sides, corner faces where two of them meet (a sheet corner lies in one chart), and the
//! rest less its star squares (the `star_atlas` module notes, Faces), each from the chart's
//! extended chart's one-tensor form cut to its rectangle. A run's split points (its chain's
//! vertices, in `u`) cut each part's strip where they fall inside it; the join points cut the run's
//! strips anyway, since a strip lies in one chart, and a join point is one of the side's cage
//! knots. The caller gives the split points in each part's own chart values (the `tspline_attach`
//! module of `solidcore-ops` maps each vertex once and takes the run's breaks back from those
//! values, so a vertex within the map's rounding of a join is the join and every target piece is
//! one face). [`TSpline::keyed_chart_faces`] keys such a list sheet-wide as the atlas's own faces are,
//! its star faces added: cage points by their classes, other corners by keys shared through the
//! joins, and a face side on no cage line (a strip's cut at a chain vertex) on a line of its own,
//! `(chart, direction, value)`.
//!
//! Not upstream. Deviations: the corner tie as said above;
//! spacing cuts are found by a straight walk across the charts, and two sides too close by any
//! other path are refused by name.

use std::collections::BTreeSet;

use super::super::atlas::{same_way, turn, Atlas, STAND_IN};
use super::super::mesh::Grid;
use super::super::sheet::{keyed, SheetFace, Unkeyed};
use super::super::star_atlas::{core_pieces, keyed_chart_faces as keyed_in_atlas};
use super::super::{
    frame_of, grid_domain, invalid, sheet_frames, Cut, Dir, Side, SplineError, SplineResult,
    SplitReport, TSpline,
};
use super::loops::{closed_fit_orders, closed_row_sum, closed_stations};
use super::{
    band_values, bands, fit_rows, fit_rows_orders, one_order, open_fit_orders, padded, restrict,
    split_range, stations, FitOrders, FitStrip, Piece, PieceOrder, RunBand, SideFit, View,
};
use crate::basis::{basis_derivatives, local_basis_array, Side as Limit};
use cad_geom::bezier::HPoint;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// One chart side of a run (module notes, Runs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunPart {
    /// The chart.
    pub chart: usize,
    /// Its side, a side of the sheet.
    pub side: Side,
    /// Whether the run's parameter decreases along the chart's own.
    pub reversed: bool,
    /// The side's domain along it, in the chart's own values.
    pub along: [f64; 2],
    /// A chart value and the run's parameter there, which the map passes through exactly.
    anchor: (f64, f64),
    /// The run's named part: its parameter is the chart's own.
    own: bool,
}

impl RunPart {
    /// The run's parameter at the chart's value `w` along the side.
    pub fn in_run(&self, w: f64) -> f64 {
        if self.own {
            return w;
        }
        let (w0, u0) = self.anchor;
        if self.reversed {
            u0 - (w - w0)
        } else {
            u0 + (w - w0)
        }
    }

    /// The chart's value along the side at the run's parameter `u` on this part: the part's ends
    /// exactly, and inside the side's domain (the map's rounding kept within it).
    pub fn in_chart(&self, u: f64) -> f64 {
        if self.own {
            return u;
        }
        let [a, b] = self.range();
        let [lo, hi] = self.along;
        if u == a {
            return if self.reversed { hi } else { lo };
        }
        if u == b {
            return if self.reversed { lo } else { hi };
        }
        let (w0, u0) = self.anchor;
        let w = if self.reversed {
            w0 - (u - u0)
        } else {
            w0 + (u - u0)
        };
        w.max(lo).min(hi)
    }

    /// The part's interval of the run's parameter.
    pub fn range(&self) -> [f64; 2] {
        let [lo, hi] = self.along;
        let (a, b) = (self.in_run(lo), self.in_run(hi));
        if self.reversed {
            [b, a]
        } else {
            [a, b]
        }
    }
}

/// A knot line of the cage across a run ([`TSpline::chart_lines`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunLine {
    /// Where it meets the run, in the run's parameter.
    pub at: f64,
    /// The run's part it lies on, by its place in [`SheetRun::parts`].
    pub part: usize,
    /// Its value in that part's chart.
    pub value: f64,
}

/// A side of the sheet: a run of chart sides between two sheet corners (module notes, Runs).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetRun {
    /// The chart of its name: the lowest it crosses.
    pub chart: usize,
    /// The side of its name.
    pub side: Side,
    /// Its parts, in the run's direction.
    pub parts: Vec<RunPart>,
    /// At its start and at its end, the sheet corner: the chart there and that chart's side across
    /// the run. On a closed run, the anchor's two charts and their sides across the run there, which
    /// are joined, so no other run ends at them.
    pub ends: [(usize, Side); 2],
    /// Whether the run goes round a ring of charts with no sheet corner, from its anchor (its
    /// parameter's start, where its named part starts) round to the anchor (its end), the
    /// `loops` module notes.
    pub closed: bool,
}

impl SheetRun {
    /// Its interval of the run's parameter.
    pub fn range(&self) -> [f64; 2] {
        [
            self.parts.first().map_or(f64::NAN, |p| p.range()[0]),
            self.parts.last().map_or(f64::NAN, |p| p.range()[1]),
        ]
    }

    /// The part that holds `u`: the first whose interval does.
    pub fn part_at(&self, u: f64) -> Option<&RunPart> {
        self.parts.iter().find(|p| {
            let [a, b] = p.range();
            a <= u && u <= b
        })
    }

    /// The parameters where one part meets the next, the join points, in order.
    pub fn joins(&self) -> Vec<f64> {
        self.parts.iter().skip(1).map(|p| p.range()[0]).collect()
    }

    /// Its part on chart `chart`'s side `side`, if it has one.
    pub fn part_of(&self, chart: usize, side: Side) -> Option<&RunPart> {
        self.parts
            .iter()
            .find(|p| p.chart == chart && p.side == side)
    }

    /// Whether the run's two ends are one sheet corner: each end's side across
    /// is a part of the run, so it goes from that corner round to it. Not a closed run.
    pub fn meets_itself(&self) -> bool {
        let [(c0, y0), (c1, y1)] = self.ends;
        !self.closed && self.part_of(c0, y0).is_some() && self.part_of(c1, y1).is_some()
    }
}

/// One chart's rectangles of an attached sheet ([`TSpline::attached_pieces_on`]), each in the
/// chart's own parameters: the one-chart [`super::Pieces`], the rest cut round the chart's star
/// squares.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartPieces {
    /// The chart.
    pub chart: usize,
    /// The rest of the chart less its star squares.
    pub core: Vec<Piece>,
    /// Each attached side of the chart with its strip, along the side in the chart's own order.
    pub strips: Vec<(Side, Vec<Piece>)>,
    /// The corner faces of the chart where two attached sides meet, each named `[S side, T side]`
    /// and split at both runs' vertices inside it (by t, then by s).
    pub corners: Vec<([Side; 2], Vec<Piece>)>,
}

/// One run's fit for [`TSpline::fit_sides_on`]: a chart, its side, the order (0 to 2), and one jet
/// per station of [`TSpline::side_stations_on`], across in the named part's own parameter.
pub type RunFit<'a> = (usize, Side, usize, &'a [[[f64; 3]; 3]]);

/// One run's fit with an order per piece for [`TSpline::fit_sides_pieces_on`] : the chart and side
/// of its name, its pieces `(interval of the run's
/// parameter, order)`, and one Cartesian jet per station of [`TSpline::side_stations_on`].
pub type RunFitPieces<'a> = (usize, Side, &'a [PieceOrder], &'a [[[f64; 3]; 3]]);

/// A run with an order per piece for [`TSpline::locked_pieces_on`]: the chart and side of its
/// name and its pieces `(interval of the run's parameter, order)`.
pub type RunPieces<'a> = (usize, Side, &'a [PieceOrder]);

/// A thin band as it lies on the sheet ([`TSpline::band_trace_on`]; the `attach` module notes,
/// Thin bands): its inner edge, its width and its rectangles.
#[derive(Clone, Debug, PartialEq)]
pub struct BandTrace {
    /// The band's inner edge (the line `B` from the side) on the sheet, at the run's stations in
    /// its order: a polyline to draw.
    pub inner: Vec<Vec3>,
    /// The least and the most distance from the side to the inner edge at those stations.
    pub width: [f64; 2],
    /// Per part of the run, its chart and the band's rectangle there, in the chart's own values:
    /// the part's domain along the side by the band across it.
    pub rects: Vec<(usize, [[f64; 2]; 2])>,
}

/// A run's strip (module notes, The fit).
struct RunStrip {
    /// `U`, padded at the run's ends; a closed run's column values and its end.
    knots: Vec<f64>,
    /// Whether the run is closed.
    closed: bool,
    /// The degree along.
    degree: usize,
    /// `rows[c][a]`: the sheet-wide point on row `c` at column `a`.
    rows: Vec<Vec<usize>>,
    /// `cross[a][c]`: `[R, R′, R″]` at the side, in the named part's cross parameter.
    cross: Vec<Vec<[f64; 3]>>,
    /// The edge row's depth.
    edge: usize,
}

fn lost() -> SplineError {
    SplineError::Invalid("a side of the sheet left its charts".into())
}

/// The chart and side joined to chart `c`'s side `side`.
fn partner(atlas: &Atlas, c: usize, side: Side) -> Option<(usize, Side)> {
    atlas.joins.iter().find_map(|j| {
        if j.a == (c, side) {
            Some(j.b)
        } else if j.b == (c, side) {
            Some(j.a)
        } else {
            None
        }
    })
}

/// The side of a chart across `side` at its low or its high end along it.
fn across_at(side: Side, high: bool) -> Side {
    match (side.along(), high) {
        (Dir::S, false) => Side::S0,
        (Dir::S, true) => Side::S1,
        (Dir::T, false) => Side::T0,
        (Dir::T, true) => Side::T1,
    }
}

/// A side's domain along it.
fn along_range(g: &Grid, side: Side) -> [f64; 2] {
    let [ds, dt] = grid_domain(g);
    side.along().pick(ds, dt)
}

/// Whether the support `a` meets the rectangle `b` in an area.
fn overlaps(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
    let [[s0, s1], [t0, t1]] = a;
    let [[a0, a1], [b0, b1]] = b;
    s1 > a0 && s0 < a1 && t1 > b0 && t0 < b1
}

/// The sides of a T-spline of one chart: every chart 0.
fn plain_sides(sides: &[(usize, Side, usize)]) -> SplineResult<Vec<(Side, usize)>> {
    sides
        .iter()
        .map(|&(c, side, order)| {
            if c == 0 {
                Ok((side, order))
            } else {
                invalid(format!("no chart {c}"))
            }
        })
        .collect()
}

/// The refusal of a run the attachment rule's refinement left without the band (module notes): a
/// defect, not a refusal of the data.
fn unmade(part: &RunPart, e: &SplineError) -> SplineError {
    SplineError::Invalid(format!(
        "the attachment rule left the cage next to chart {}'s side {:?} short of one tensor B-spline ({e})",
        part.chart, part.side
    ))
}

impl TSpline {
    /// The side of the sheet that chart `chart`'s side `side` lies on, named by its lowest chart
    /// (module notes, Runs). A T-spline of one chart has its four sides, each one part. A side that
    /// closes on itself round a ring is a closed run, from where its named part starts. Refused: a
    /// joined side, and a side that meets itself other than round a ring.
    pub fn sheet_run(&self, chart: usize, side: Side) -> SplineResult<SheetRun> {
        let first = self.walk_run(chart, side)?;
        let lowest = first
            .parts
            .iter()
            .min_by_key(|p| (p.chart, p.side.index()))
            .copied();
        match lowest {
            Some(p) if (p.chart, p.side) != (chart, side) => self.walk_run(p.chart, p.side),
            _ => Ok(first),
        }
    }

    /// The run through chart `chart`'s side `side`, its parameter that side's own.
    fn walk_run(&self, chart: usize, side: Side) -> SplineResult<SheetRun> {
        let mesh = self
            .chart_mesh(chart)
            .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
        let own = RunPart {
            chart,
            side,
            reversed: false,
            along: along_range(&mesh.grid, side),
            anchor: (0.0, 0.0),
            own: true,
        };
        let mut ends = [
            (chart, across_at(side, false)),
            (chart, across_at(side, true)),
        ];
        let Some(atlas) = self.atlas.as_deref() else {
            return Ok(SheetRun {
                chart,
                side,
                parts: vec![own],
                ends,
                closed: false,
            });
        };
        if partner(atlas, chart, side).is_some() {
            return invalid(format!(
                "chart {chart}'s side {side:?} is joined to another chart: it is no side of the sheet"
            ));
        }
        let mut parts = vec![own];
        let mut closed = false;
        let limit = 4 * atlas.charts.len() + 1;
        for (forward, slot) in [(true, 1usize), (false, 0usize)] {
            if closed {
                break;
            }
            let mut cur = own;
            let mut ended = false;
            for _ in 0..limit {
                // The end of the current part the walk goes on from, along the chart's own value.
                let high = cur.reversed != forward;
                let cross = across_at(cur.side, high);
                let Some((next, entered)) = partner(atlas, cur.chart, cross) else {
                    if let Some(e) = ends.get_mut(slot) {
                        *e = (cur.chart, cross);
                    }
                    ended = true;
                    break;
                };
                // The corner is at the end of `cross` next to the run's side; in the chart across,
                // at the same end of `entered` when the two run the same way (`atlas::walk`).
                let low = matches!(cur.side, Side::S0 | Side::T0)
                    == same_way(cross, entered, turn(cross, entered));
                let other = match (entered.along(), low) {
                    (Dir::T, true) => Side::T0,
                    (Dir::T, false) => Side::T1,
                    (Dir::S, true) => Side::S0,
                    (Dir::S, false) => Side::S1,
                };
                if partner(atlas, next, other).is_some() {
                    return invalid(format!(
                        "three or more charts meet on the sheet's side at the end of chart {}'s side {:?}",
                        cur.chart, cur.side
                    ));
                }
                let at_low = matches!(entered, Side::S0 | Side::T0);
                if parts.iter().any(|p| p.chart == next && p.side == other) {
                    // round a ring of charts back to the run's own part, entering it where it
                    // starts: a closed run (the `loops` notes)
                    if forward && (next, other) == (chart, side) && at_low {
                        if let Some(e) = ends.get_mut(slot) {
                            *e = (cur.chart, cross);
                        }
                        if let Some(e) = ends.get_mut(0) {
                            *e = (chart, across_at(side, false));
                        }
                        closed = true;
                        ended = true;
                        break;
                    }
                    return Err(SplineError::Unsupported(format!(
                        "chart {chart}'s side {side:?} meets itself other than round a ring of charts, which is not built"
                    )));
                }
                let m2 = atlas.charts.get(next).ok_or_else(lost)?;
                let along = along_range(&m2.grid, other);
                let w = if at_low { along[0] } else { along[1] };
                let end = if high { cur.along[1] } else { cur.along[0] };
                let part = RunPart {
                    chart: next,
                    side: other,
                    reversed: at_low != forward,
                    along,
                    anchor: (w, cur.in_run(end)),
                    own: false,
                };
                if forward {
                    parts.push(part);
                } else {
                    parts.insert(0, part);
                }
                cur = part;
            }
            if !ended {
                return invalid(format!(
                    "chart {chart}'s side {side:?} neither ends nor closes"
                ));
            }
        }
        Ok(SheetRun {
            chart,
            side,
            parts,
            ends,
            closed,
        })
    }

    /// The runs of `sides` (`(chart, side, order)`) with their orders, after the one-chart checks:
    /// a run
    /// attached twice, an order above G2, G1 or G2 on a linear cage, a degree across other than 1
    /// or 3.
    fn runs_of(&self, sides: &[(usize, Side, usize)]) -> SplineResult<Vec<(SheetRun, usize)>> {
        let mut out: Vec<(SheetRun, usize)> = Vec::new();
        for &(chart, side, order) in sides {
            let run = self.sheet_run(chart, side)?;
            if out
                .iter()
                .any(|(r, _)| (r.chart, r.side) == (run.chart, run.side))
            {
                return invalid(format!(
                    "chart {}'s side {:?} is attached more than once",
                    run.chart, run.side
                ));
            }
            if order > 2 {
                return invalid(format!("order G{order} (G0 to G2)"));
            }
            for part in &run.parts {
                match self.degrees(part.side).1 {
                    1 if order > 0 => {
                        return Err(SplineError::Unsupported(format!(
                            "G{order} on a linear cage (a linear cage attaches at G0 only)"
                        )))
                    }
                    1 | 3 => {}
                    p => {
                        return Err(SplineError::Unsupported(format!(
                            "attaching a side of a cage of degree {p} across it (1 or 3)"
                        )))
                    }
                }
            }
            out.push((run, order));
        }
        Ok(out)
    }

    /// The columns of a run, in its order: each column's part (an index into its parts), its line
    /// along the side in that part's chart, and its run parameter. A join's column is listed once,
    /// from the part before it; a closed run's anchor once, at its start.
    fn run_columns(&self, run: &SheetRun) -> SplineResult<Vec<(usize, usize, f64)>> {
        let mut out = Vec::new();
        let mut last: Option<usize> = None;
        let mut first: Option<usize> = None;
        for (k, part) in run.parts.iter().enumerate() {
            let mesh = self.chart_mesh(part.chart).ok_or_else(lost)?;
            let ids = self.chart_points(part.chart).ok_or_else(lost)?;
            let view = View {
                g: &mesh.grid,
                side: part.side,
            };
            let edge = frame_of(mesh.grid.frames, part.side);
            let mut cols: Vec<usize> = (0..view.along())
                .filter(|&a| view.vertex(mesh, a, edge).is_some())
                .collect();
            if part.reversed {
                cols.reverse();
            }
            for (n, a) in cols.into_iter().enumerate() {
                let g = view
                    .vertex(mesh, a, edge)
                    .and_then(|v| ids.get(v).copied())
                    .ok_or_else(lost)?;
                if n == 0 && k > 0 {
                    if last != Some(g) {
                        return invalid(format!(
                            "chart {}'s side {:?} does not meet the side before it at a cage point",
                            part.chart, part.side
                        ));
                    }
                    continue;
                }
                out.push((k, a, part.in_run(view.value_along(a))));
                first = first.or(Some(g));
                last = Some(g);
            }
        }
        if run.closed {
            if out.len() < 2 || first != last {
                return invalid(format!(
                    "chart {}'s side {:?} goes round a ring but does not come back to its anchor at a cage point",
                    run.chart, run.side
                ));
            }
            out.pop();
        }
        Ok(out)
    }

    /// The run's knot vector along it, padded at its two ends (both sheet corners), and the degree
    /// along. A closed run's is its columns' values and its end, the anchor one period on, unpadded
    /// (the `loops` notes).
    fn run_knots(&self, run: &SheetRun) -> SplineResult<(Vec<f64>, usize)> {
        let (p, _) = self.degrees(run.side);
        let mut values: Vec<f64> = self.run_columns(run)?.iter().map(|c| c.2).collect();
        if run.closed {
            values.push(run.range()[1]);
        }
        if values.windows(2).any(|w| matches!(w, [a, b] if !(a <= b))) {
            return invalid(format!(
                "the knots along chart {}'s side {:?} fall out of order across a join",
                run.chart, run.side
            ));
        }
        if run.closed {
            return Ok((values, p));
        }
        Ok((padded(&values, p), p))
    }

    /// The run's strip, after and on every part (module notes, The fit).
    fn run_strip(&self, run: &SheetRun) -> SplineResult<RunStrip> {
        let atlas = self.atlas.as_deref().ok_or_else(lost)?;
        for part in &run.parts {
            check_part(atlas, part)?;
        }
        let columns = self.run_columns(run)?;
        let (knots, degree) = self.run_knots(run)?;
        let band = self.degrees(run.side).1;
        let edge = frame_of(sheet_frames(self.degree), run.side);
        let named_high = run.side.is_high();
        let mut rows: Vec<Vec<usize>> = vec![Vec::new(); band + 1];
        let mut cross = Vec::with_capacity(columns.len());
        for &(k, a, _) in &columns {
            let part = run.parts.get(k).ok_or_else(lost)?;
            let (_, e) = atlas.chart(part.chart)?;
            let copy = &e.spline;
            let view = View {
                g: &copy.mesh.grid,
                side: part.side,
            };
            let ca = part
                .side
                .along()
                .pick(e.cols.get(a), e.rows.get(a))
                .copied()
                .ok_or_else(lost)?;
            let tau = view.value_across(edge);
            let limit = if part.side.is_high() {
                Limit::Left
            } else {
                Limit::Right
            };
            let flip = part.side.is_high() != named_high;
            let mut column = Vec::with_capacity(band + 1);
            for (c, row) in rows.iter_mut().enumerate() {
                let v = view.vertex(&copy.mesh, ca, c).ok_or_else(lost)?;
                let g = e
                    .global
                    .get(v)
                    .copied()
                    .filter(|&g| g != STAND_IN)
                    .ok_or_else(lost)?;
                let b = copy.blends.get(v).ok_or_else(lost)?;
                let knots_across = part.side.across().pick(&b.sv, &b.tv);
                let [r, d1, d2, ..] = local_basis_array(knots_across, tau, limit, 2);
                row.push(g);
                column.push(if flip { [r, -d1, d2] } else { [r, d1, d2] });
            }
            cross.push(column);
        }
        Ok(RunStrip {
            knots,
            closed: run.closed,
            degree,
            rows,
            cross,
            edge,
        })
    }

    /// The attach rule along whole runs (module notes, The band rule on a run): `sides` are
    /// `(chart, side, order)`, a side named by any part of its run. A cage that is not
    /// analysis-suitable is closed first ([`TSpline::closed_to_suitable_report`]), the report naming
    /// the star points of the ring splits that closure made and the lines it added; then every run
    /// keep the band and the sides their spacing, which refinement across the charts makes where
    /// they do not (module notes), the report naming the star points of the ring splits for its
    /// cuts too and the lines its closures added. On a
    /// T-spline of one chart (every chart 0) this is [`TSpline::attach_rule_closed`], with no ring
    /// splits.
    pub fn attach_rule_report(
        &self,
        sides: &[(usize, Side, usize)],
    ) -> SplineResult<(TSpline, SplitReport)> {
        if self.atlas.is_none() {
            let (ts, closed) = self.attach_rule_closed(&plain_sides(sides)?)?;
            return Ok((
                ts,
                SplitReport {
                    round_star: Vec::new(),
                    closed,
                },
            ));
        }
        self.runs_of(sides)?;
        // One counted budget for the closure and every refinement (the closure's `MAX_CLOSE_WORK`).
        let mut work = 0usize;
        let (mut base, mut closed, mut refs) = if self.is_analysis_suitable() {
            (self.clone(), Vec::new(), Vec::new())
        } else {
            match self.close_counted(None, &mut work, true)? {
                Ok(closed) => closed,
                Err(_) => return invalid("a closure stopped for ring splits it was asked to make"),
            }
        };
        // Every round that does not finish adds lines (rows complete once stay so, and the spacing
        // cuts add at most two per pair of sides), so the rounds are bounded by the lines, as step
        // 1's rule's are.
        let lines: usize = (0..base.chart_count())
            .filter_map(|c| base.chart_mesh(c))
            .map(|m| m.grid.ns() + m.grid.nt())
            .sum();
        for _ in 0..4 * (lines + 4) + 3 {
            let runs = base.runs_of(sides)?;
            let mut cuts = base.run_cuts(&runs)?;
            if cuts.is_empty() {
                cuts = base.spacing_cuts_on(&runs)?;
            }
            if cuts.is_empty() {
                let atlas = base.atlas.as_deref().ok_or_else(lost)?;
                for (run, _) in &runs {
                    for part in &run.parts {
                        check_part(atlas, part).map_err(|e| unmade(part, &e))?;
                    }
                    base.run_strip(run)?;
                }
                base.check_spacing(&runs)?;
                let round_star = refs
                    .iter()
                    .filter_map(|&(c, corner)| base.point_at_corner(c, corner))
                    .collect();
                return Ok((base, SplitReport { round_star, closed }));
            }
            let (next, added, more) = base.refine_counted(&cuts, &mut work)?;
            if next == base {
                let first = cuts.first().map_or_else(String::new, |(c, cut)| {
                    format!(" (the first, {cut:?} of chart {c})")
                });
                return invalid(format!(
                    "a defect: the attachment rule's cuts{first} leave the cage as it was"
                ));
            }
            closed.extend(added);
            refs.extend(more);
            base = next;
        }
        Err(SplineError::TooLarge(
            "the attachment rule needs too many refinements".into(),
        ))
    }

    /// The tensor cuts along whole runs (the `attach` module notes, The rule), each chart's in
    /// its own values, the rows first: in each part's chart the rows to the depth `p + h + 1` that
    /// are not complete lines of it, cut across the whole chart (the cut's carries take them on
    /// across the joins along the run), and where the chart is shallower than that, the rows of the
    /// chart beyond its far side, parallel to it; then the part's columns that meet rows `0..=p`
    /// without running through them out to the frame.
    fn run_cuts(&self, runs: &[(SheetRun, usize)]) -> SplineResult<Vec<(usize, Cut)>> {
        let atlas = self.atlas.as_deref().ok_or_else(lost)?;
        let (mut rows, mut columns) = (Vec::new(), Vec::new());
        for (run, _) in runs {
            for part in &run.parts {
                let p = self.degrees(part.side).1;
                let need = p + frame_of(sheet_frames(self.degree), part.side) + 1;
                let (mut c, mut side, mut above) = (part.chart, part.side, 0usize);
                for _ in 0..atlas.charts.len() {
                    let mesh = atlas.charts.get(c).ok_or_else(lost)?;
                    let view = View {
                        g: &mesh.grid,
                        side,
                    };
                    let last = view.across().saturating_sub(1);
                    // the chart's first row is the chart before's last, already read there
                    let from = usize::from(above > 0);
                    for d in from..=last.min(need.saturating_sub(above)) {
                        if !view.full(d) {
                            rows.push((c, view.row_cut(view.value_across(d))));
                        }
                    }
                    if above + last >= need {
                        break;
                    }
                    let Some((next, entered)) = partner(atlas, c, side.opposite()) else {
                        break;
                    };
                    above += last;
                    (c, side) = (next, entered);
                }
                let mesh = atlas.charts.get(part.chart).ok_or_else(lost)?;
                let view = View {
                    g: &mesh.grid,
                    side: part.side,
                };
                let last = view.across().saturating_sub(1);
                let band = p.min(last);
                for a in 0..view.along() {
                    let touches =
                        (0..=band.min(last.saturating_sub(1))).any(|c| view.cross_edge(a, c));
                    if touches && !(0..band).all(|c| view.cross_edge(a, c)) {
                        columns.push((part.chart, view.column_cut(a, band)));
                    }
                }
            }
        }
        rows.extend(columns);
        Ok(rows)
    }

    /// The spacing cuts between attached runs that share no corner and come too close
    /// ([`TSpline::check_spacing`]'s test), for the first such pair: walked straight across from a
    /// part of one, chart by chart through the joins, to the other's edge row, the missing lines
    /// added in the spans between, each to the span whose pieces are longest (the first on a tie),
    /// each span cut evenly (the `attach` module notes). None when every pair keeps its spacing, or
    /// no straight walk joins a pair that does not (which [`TSpline::check_spacing`] then refuses).
    /// A star point between two sides stands 2 squares from each, so 4 lines lie between their edge
    /// rows and no spacing cut is made.
    fn spacing_cuts_on(&self, runs: &[(SheetRun, usize)]) -> SplineResult<Vec<(usize, Cut)>> {
        let atlas = self.atlas.as_deref().ok_or_else(lost)?;
        for (i, (a, ka)) in runs.iter().enumerate() {
            for (b, kb) in runs.iter().skip(i + 1) {
                if a.ends.iter().any(|&(c, y)| b.part_of(c, y).is_some()) {
                    continue;
                }
                let need = (ka.saturating_sub(1) + kb.saturating_sub(1)).max(1);
                for part in &a.parts {
                    let Some(walk) = walk_across(atlas, part, b) else {
                        continue;
                    };
                    let mut spans: Vec<(usize, Side, f64, f64)> = Vec::new();
                    for (c, side, values) in &walk {
                        for w in values.windows(2) {
                            if let [x, y] = w {
                                spans.push((*c, *side, *x, *y));
                            }
                        }
                    }
                    let between = spans.len().saturating_sub(1);
                    if between >= need {
                        continue;
                    }
                    let mut pieces: Vec<usize> = spans.iter().map(|_| 1).collect();
                    for _ in between..need {
                        let mut best: Option<(usize, f64)> = None;
                        for (k, (&(_, _, lo, hi), &n)) in spans.iter().zip(&pieces).enumerate() {
                            let length = (hi - lo).abs() / n as f64;
                            if best.is_none_or(|(_, l)| length > l) {
                                best = Some((k, length));
                            }
                        }
                        if let Some(slot) = best.and_then(|(k, _)| pieces.get_mut(k)) {
                            *slot += 1;
                        }
                    }
                    let mut cuts = Vec::new();
                    for (&(c, side, lo, hi), &n) in spans.iter().zip(&pieces) {
                        let mesh = atlas.charts.get(c).ok_or_else(lost)?;
                        let view = View {
                            g: &mesh.grid,
                            side,
                        };
                        for j in 1..n {
                            cuts.push((c, view.row_cut(lo + (hi - lo) * j as f64 / n as f64)));
                        }
                    }
                    return Ok(cuts);
                }
            }
        }
        Ok(Vec::new())
    }

    /// Attached runs that share no sheet corner keep their locked rows and their strips apart,
    /// through any joins between them (the `attach` module notes, spacing): with `d` the
    /// inner rows a side locks (1 at G2, else 0) and `L` the lines between the two edge rows,
    /// `L ≥ max(1, d_a + d_b)`. Read on the points: `a`'s rows to the depth `h + d_a` and `b`'s to
    /// `h + d_b` share no point exactly when `d_a + d_b ≤ L`, and `a`'s to `h + 1` and `b`'s to `h`
    /// none exactly when `L ≥ 1` (`h` the frame rows, the edge row's depth). No depth passes
    /// `h + 1`, which every part's chart holds (its domain has a span), so the rows are read chart
    /// by chart and meet through the joins by their sheet-wide points: two runs in different charts
    /// come too close through a thin chart as two opposite sides of one chart do. Runs that share a
    /// corner cross there by design (the corner face). Refused when the rule's spacing cuts could not
    /// part them (no straight walk across the charts joins the two).
    fn check_spacing(&self, runs: &[(SheetRun, usize)]) -> SplineResult<()> {
        for (i, (a, ka)) in runs.iter().enumerate() {
            for (b, kb) in runs.iter().skip(i + 1) {
                if a.ends.iter().any(|&(c, y)| b.part_of(c, y).is_some()) {
                    continue;
                }
                let (da, db) = (ka.saturating_sub(1), kb.saturating_sub(1));
                let clash = |x: Vec<bool>, y: Vec<bool>| x.iter().zip(&y).any(|(p, q)| *p && *q);
                if clash(self.rows_of(a, da), self.rows_of(b, db))
                    || clash(self.rows_of(a, 1), self.rows_of(b, 0))
                {
                    return Err(SplineError::Unsupported(format!(
                        "attaching chart {}'s side {:?} and chart {}'s side {:?} needs lines added between them, and no straight walk across the charts joins the two",
                        a.chart, a.side, b.chart, b.side
                    )));
                }
            }
        }
        Ok(())
    }

    /// Per sheet-wide point, whether it lies on a run's rows from the frame to the edge row's depth
    /// plus `extra`, each part's rows in its chart.
    fn rows_of(&self, run: &SheetRun, extra: usize) -> Vec<bool> {
        let mut out = vec![false; self.ctrl.len()];
        for part in &run.parts {
            let (Some(mesh), Some(ids)) =
                (self.chart_mesh(part.chart), self.chart_points(part.chart))
            else {
                continue;
            };
            let view = View {
                g: &mesh.grid,
                side: part.side,
            };
            let deepest = frame_of(mesh.grid.frames, part.side) + extra;
            for (&(i, j), &g) in mesh.vertices().iter().zip(&ids) {
                if view.depth(i, j) <= deepest {
                    if let Some(flag) = out.get_mut(g) {
                        *flag = true;
                    }
                }
            }
        }
        out
    }

    /// Whether each sheet-wide point is locked by an attached side (`(chart, side, order)`): its
    /// frame and edge rows at G0 and G1, and the first inner row too at G2, along the whole run,
    /// each part's rows in its chart. On a T-spline of one chart, [`TSpline::locked`]. A side that
    /// names no run (a joined side, a ring's loop) locks nothing: such a side never passes
    /// [`TSpline::attach_rule_report`], so the attach's own path, which has, reads
    /// [`TSpline::try_locked_on`], which refuses it.
    pub fn locked_on(&self, sides: &[(usize, Side, usize)]) -> Vec<bool> {
        if self.atlas.is_none() {
            let plain: Vec<(Side, usize)> = sides
                .iter()
                .filter(|s| s.0 == 0)
                .map(|&(_, side, order)| (side, order))
                .collect();
            return self.locked(&plain);
        }
        let mut out = vec![false; self.ctrl.len()];
        for &(chart, side, order) in sides {
            let Ok(run) = self.sheet_run(chart, side) else {
                continue;
            };
            let rows = self.rows_of(&run, order.min(2).saturating_sub(1));
            for (flag, on) in out.iter_mut().zip(rows) {
                *flag |= on;
            }
        }
        out
    }

    /// [`TSpline::locked_on`], refusing a side that names no run of the sheet, or a chart that is
    /// not there.
    pub fn try_locked_on(&self, sides: &[(usize, Side, usize)]) -> SplineResult<Vec<bool>> {
        if self.atlas.is_none() {
            plain_sides(sides)?;
        } else {
            for &(chart, side, _) in sides {
                self.sheet_run(chart, side)?;
            }
        }
        Ok(self.locked_on(sides))
    }

    /// The stations a run is fitted at, in its parameter: [`TSpline::side_stations`] along the
    /// whole run (its ends, its interior knots, the middles of its end spans for a cubic). On a
    /// T-spline of one chart, [`TSpline::side_stations`].
    pub fn side_stations_on(&self, chart: usize, side: Side) -> SplineResult<Vec<f64>> {
        if self.atlas.is_none() {
            plain_sides(&[(chart, side, 0)])?;
            return self.side_stations(side);
        }
        let run = self.sheet_run(chart, side)?;
        let (knots, p) = self.run_knots(&run)?;
        if run.closed {
            return Ok(closed_stations(&knots));
        }
        Ok(stations(&knots, p))
    }

    /// [`TSpline::fit_sides`] along whole runs (module notes, The fit): `(chart, side, order,
    /// jets)`, the jets at [`TSpline::side_stations_on`], across in the named part's own parameter.
    /// The runs must keep the band ([`TSpline::attach_rule_report`]). On a T-spline of one chart,
    /// [`TSpline::fit_sides`].
    pub fn fit_sides_on(&self, fits: &[RunFit<'_>]) -> SplineResult<TSpline> {
        if self.atlas.is_none() {
            let mut plain: Vec<SideFit<'_>> = Vec::with_capacity(fits.len());
            for &(c, side, order, jets) in fits {
                plain_sides(&[(c, side, order)])?;
                plain.push((side, order, jets));
            }
            return self.fit_sides(&plain);
        }
        let sides: Vec<(usize, Side, usize)> = fits.iter().map(|&(c, s, k, _)| (c, s, k)).collect();
        let runs = self.runs_of(&sides)?;
        let mut sequence: Vec<usize> = (0..fits.len()).collect();
        // order descending, then S sides before T sides, then by name (module notes)
        sequence.sort_by_key(|&i| {
            let (chart, side, order) = runs
                .get(i)
                .map_or((0, Side::S0, 0), |(r, k)| (r.chart, r.side, *k));
            let t_side = matches!(side, Side::T0 | Side::T1);
            (std::cmp::Reverse(order), t_side, chart, side, i)
        });
        let mut out = self.clone();
        for i in sequence {
            if let (Some((run, order)), Some(&(_, _, _, jets))) = (runs.get(i), fits.get(i)) {
                out = out.fit_run(run, *order, jets)?;
            }
        }
        Ok(out)
    }

    /// One run's locked rows fitted to its jets, the atlas rebuilt with the new points.
    fn fit_run(
        &self,
        run: &SheetRun,
        order: usize,
        jets: &[[[f64; 3]; 3]],
    ) -> SplineResult<TSpline> {
        let strip = self.run_strip(run)?;
        let rows = FitStrip {
            knots: &strip.knots,
            closed: strip.closed,
            degree: strip.degree,
            rows: &strip.rows,
            cross: &strip.cross,
            edge: strip.edge,
        };
        let name = format!("chart {}'s side {:?}", run.chart, run.side);
        let ctrl = fit_rows(&self.ctrl, &rows, order, jets, &name)?;
        TSpline::from_charts(self.degree, &self.chart_defs(), self.joins(), ctrl)
    }

    /// [`TSpline::fit_sides_on`] with an order per piece of each run (per-edge orders): `(chart,
    /// side, pieces, jets)`, `pieces` the run's pieces in
    /// its parameter with their orders. Each column is fitted to its lock depth, the highest order
    /// of the pieces its function's support meets; a station's jet rows above the order of the
    /// piece it lies on (the highest of those that hold it) are not read: the cage's own rows there
    /// are fitted, read before the fit. The band and the order of the fits take each run's highest
    /// order. A run whose pieces share one order is fitted as [`TSpline::fit_sides_on`] fits it.
    ///
    /// # Errors
    /// [`TSpline::fit_sides_on`]'s, and `Invalid` for a run with no piece or a piece's order above
    /// G2.
    pub fn fit_sides_pieces_on(&self, fits: &[RunFitPieces<'_>]) -> SplineResult<TSpline> {
        for &(chart, side, pieces, _) in fits {
            if pieces.is_empty() || pieces.iter().any(|&(_, k)| k > 2) {
                return invalid(format!(
                    "chart {chart}'s side {side:?}: a fit needs its pieces, each of G0 to G2"
                ));
            }
        }
        let top = |p: &[PieceOrder]| p.iter().map(|&(_, k)| k).max().unwrap_or(0);
        let sides: Vec<(usize, Side, usize)> =
            fits.iter().map(|&(c, s, p, _)| (c, s, top(p))).collect();
        if self.atlas.is_none() {
            let plain = plain_sides(&sides)?;
            self.check_sides(&plain)?;
            let mut sequence: Vec<usize> = (0..fits.len()).collect();
            // as `fit_sides`: order descending, then S sides before T sides, then by side
            sequence.sort_by_key(|&i| {
                let (side, order) = plain.get(i).copied().unwrap_or((Side::S0, 0));
                let t_side = matches!(side, Side::T0 | Side::T1);
                (std::cmp::Reverse(order), t_side, side, i)
            });
            let mut out = self.clone();
            for i in sequence {
                if let Some(&(_, side, pieces, jets)) = fits.get(i) {
                    out = out.fit_one_pieces(side, pieces, jets)?;
                }
            }
            return Ok(out);
        }
        let runs = self.runs_of(&sides)?;
        let mut sequence: Vec<usize> = (0..fits.len()).collect();
        // as `fit_sides_on`: order descending, then S sides before T sides, then by name
        sequence.sort_by_key(|&i| {
            let (chart, side, order) = runs
                .get(i)
                .map_or((0, Side::S0, 0), |(r, k)| (r.chart, r.side, *k));
            let t_side = matches!(side, Side::T0 | Side::T1);
            (std::cmp::Reverse(order), t_side, chart, side, i)
        });
        let mut out = self.clone();
        for i in sequence {
            if let (Some((run, _)), Some(&(_, _, pieces, jets))) = (runs.get(i), fits.get(i)) {
                out = out.fit_run_pieces(run, pieces, jets)?;
            }
        }
        Ok(out)
    }

    /// One run's locked rows fitted with an order per piece ([`TSpline::fit_sides_pieces_on`]).
    fn fit_run_pieces(
        &self,
        run: &SheetRun,
        pieces: &[PieceOrder],
        jets: &[[[f64; 3]; 3]],
    ) -> SplineResult<TSpline> {
        let strip = self.run_strip(run)?;
        let rows = FitStrip {
            knots: &strip.knots,
            closed: strip.closed,
            degree: strip.degree,
            rows: &strip.rows,
            cross: &strip.cross,
            edge: strip.edge,
        };
        let orders = match one_order(pieces) {
            Some(k) => FitOrders::One(k),
            None if strip.closed => closed_fit_orders(&strip.knots, strip.degree, pieces)?,
            None => open_fit_orders(&strip.knots, strip.degree, pieces)?,
        };
        let name = format!("chart {}'s side {:?}", run.chart, run.side);
        let ctrl = fit_rows_orders(&self.ctrl, &rows, &orders, jets, &name)?;
        TSpline::from_charts(self.degree, &self.chart_defs(), self.joins(), ctrl)
    }

    /// [`TSpline::try_locked_on`] with an order per piece of each run (`(chart, side, pieces)`): a
    /// run whose pieces share one order locks as [`TSpline::locked_on`]
    /// locks it; any other its frame and edge rows along its whole length, and its first inner row
    /// at the columns of lock depth 2 (those whose function's support meets a G2 piece), as its
    /// fit sets them ([`TSpline::fit_sides_pieces_on`]).
    ///
    /// # Errors
    /// [`TSpline::try_locked_on`]'s, a run with no piece, and the band's refusal where the run does
    /// not keep it.
    pub fn locked_pieces_on(&self, sides: &[RunPieces<'_>]) -> SplineResult<Vec<bool>> {
        let mut base: Vec<(usize, Side, usize)> = Vec::new();
        let mut deep: Vec<RunPieces<'_>> = Vec::new();
        for &(chart, side, pieces) in sides {
            match one_order(pieces) {
                Some(k) => base.push((chart, side, k)),
                None if pieces.is_empty() => {
                    return invalid(format!("chart {chart}'s side {side:?} has no piece"))
                }
                None => {
                    base.push((chart, side, 0));
                    if pieces.iter().any(|&(_, k)| k >= 2) {
                        deep.push((chart, side, pieces));
                    }
                }
            }
        }
        let mut out = self.try_locked_on(&base)?;
        for (chart, side, pieces) in deep {
            let points = if self.atlas.is_none() {
                self.deep_points(side, pieces)?
            } else {
                let run = self.sheet_run(chart, side)?;
                let strip = self.run_strip(&run)?;
                let orders = if strip.closed {
                    closed_fit_orders(&strip.knots, strip.degree, pieces)?
                } else {
                    open_fit_orders(&strip.knots, strip.degree, pieces)?
                };
                let FitOrders::PerColumn { columns, .. } = orders else {
                    continue;
                };
                let inner = strip.rows.get(strip.edge + 1);
                columns
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| **k >= 2)
                    .filter_map(|(a, _)| inner.and_then(|row| row.get(a)).copied())
                    .collect()
            };
            for g in points {
                if let Some(flag) = out.get_mut(g) {
                    *flag = true;
                }
            }
        }
        Ok(out)
    }

    /// [`TSpline::free_direction`] along a run: the free row's B-spline at `u` (the run's
    /// parameter) less the sheet's point there, over the knot distance from the side to the row's
    /// line in the part that holds `u`. On a T-spline of one chart, [`TSpline::free_direction`].
    pub fn free_direction_on(
        &self,
        chart: usize,
        side: Side,
        order: usize,
        u: f64,
    ) -> SplineResult<[f64; 3]> {
        let [_, _, d] = self.free_row_on(chart, side, order, u)?;
        Ok([d.x, d.y, d.z])
    }

    /// The point of the free row [`TSpline::free_direction_on`] reads at `u`: where the sheet's own
    /// points beside the side lie, whatever the side is attached to.
    pub fn free_point_on(
        &self,
        chart: usize,
        side: Side,
        order: usize,
        u: f64,
    ) -> SplineResult<[f64; 3]> {
        let [p, _, _] = self.free_row_on(chart, side, order, u)?;
        Ok([p.x, p.y, p.z])
    }

    /// [`TSpline::free_row`] along a run.
    fn free_row_on(
        &self,
        chart: usize,
        side: Side,
        order: usize,
        u: f64,
    ) -> SplineResult<[Vec3; 3]> {
        let Some(atlas) = self.atlas.as_deref() else {
            plain_sides(&[(chart, side, order)])?;
            return self.free_row(side, order, u);
        };
        if !(1..=2).contains(&order) {
            return invalid(format!("G{order} has no free row (G1 and G2 have)"));
        }
        let run = self.sheet_run(chart, side)?;
        self.runs_of(&[(chart, side, order)])?;
        let strip = self.run_strip(&run)?;
        let c = strip.edge + order;
        let name = || format!("chart {}'s side {:?}", run.chart, run.side);
        let Some(row) = strip.rows.get(c) else {
            return invalid(format!("{} has no free row at G{order}", name()));
        };
        let sum = if strip.closed {
            closed_row_sum(&strip.knots, strip.degree, row, &self.ctrl, u, &name())?
        } else {
            let count = row.len();
            let (Some(&lo), Some(&hi)) = (strip.knots.get(strip.degree), strip.knots.get(count))
            else {
                return invalid(format!("{} has too few knots", name()));
            };
            if !(lo..=hi).contains(&u) {
                return invalid(format!("{u} is not on {}", name()));
            }
            let (first, basis) = basis_derivatives(&strip.knots, strip.degree, count, u, 0)
                .ok_or_else(|| SplineError::Invalid(format!("no basis at {u} on {}", name())))?;
            let mut sum = HPoint::ZERO;
            for (i, d) in basis.iter().enumerate() {
                let control = row.get(first + i).and_then(|&g| self.ctrl.get(g));
                if let (Some(&n), Some(h)) = (d.first(), control) {
                    sum += *h * n;
                }
            }
            sum
        };
        let on_row = sum.project().ok_or_else(|| {
            SplineError::Invalid(format!("the free row of {} vanishes at {u}", name()))
        })?;
        let edge = self.run_point(&run, u)?;
        let part = run.part_at(u).ok_or_else(lost)?;
        let (_, e) = atlas.chart(part.chart)?;
        let view = View {
            g: &e.spline.mesh.grid,
            side: part.side,
        };
        let gap = (view.value_across(c) - view.value_across(strip.edge)).abs();
        if !(gap > 0.0) {
            return invalid(format!("the free row of {} lies on the side", name()));
        }
        Ok([on_row, edge, (on_row - edge) / gap])
    }

    /// The sheet's point on a run at its parameter `u`: on the part that holds it, at the chart's
    /// value there. On a T-spline of one chart, its side's point at `u` ([`TSpline::eval`]).
    pub fn run_point(&self, run: &SheetRun, u: f64) -> SplineResult<Vec3> {
        let part = run.part_at(u).ok_or_else(|| {
            SplineError::Invalid(format!(
                "{u} is not on chart {}'s side {:?}",
                run.chart, run.side
            ))
        })?;
        let mesh = self.chart_mesh(part.chart).ok_or_else(lost)?;
        let [ds, dt] = grid_domain(&mesh.grid);
        let w = part.in_chart(u);
        let (s, t) = match part.side {
            Side::S0 => (ds[0], w),
            Side::S1 => (ds[1], w),
            Side::T0 => (w, dt[0]),
            Side::T1 => (w, dt[1]),
        };
        if self.atlas.is_some() {
            self.eval_in(part.chart, s, t)
        } else {
            self.eval(s, t)
        }
    }

    /// Where the strip of chart `chart`'s side `side` ends across, in the chart's own values: its
    /// first knot line inside the domain from the side (where [`TSpline::attached_pieces_on`] cuts).
    pub fn first_span(&self, chart: usize, side: Side) -> SplineResult<f64> {
        let mesh = self
            .chart_mesh(chart)
            .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
        let [ds, dt] = grid_domain(&mesh.grid);
        let (lines, [lo, hi]) = side
            .across()
            .pick((mesh.s_knots(), ds), (mesh.t_knots(), dt));
        Ok(if side.is_high() {
            lines.iter().copied().filter(|&x| x < hi).fold(lo, f64::max)
        } else {
            lines.iter().copied().filter(|&x| x > lo).fold(hi, f64::min)
        })
    }

    /// The cuts of `bands`' lines (the `attach` module notes, Thin bands): each band's lines on its
    /// run's first part, in that chart's own values, cut along the whole chart side; the joins carry
    /// them on, and the rule's cuts complete them along the run ([`TSpline::banded_on`]). None for a
    /// G0 side.
    fn band_cuts(&self, bands: &[RunBand]) -> SplineResult<Vec<(usize, Cut)>> {
        let mut out = Vec::new();
        for &(chart, side, order, fraction) in bands {
            let run = self.sheet_run(chart, side)?;
            let part = run.parts.first().ok_or_else(lost)?;
            let mesh = self.chart_mesh(part.chart).ok_or_else(lost)?;
            let view = View {
                g: &mesh.grid,
                side: part.side,
            };
            let edge = frame_of(mesh.grid.frames, part.side);
            let (at, inner) = (view.value_across(edge), view.value_across(edge + 1));
            for x in band_values(at, inner, order, fraction)? {
                out.push((part.chart, view.row_cut(x)));
            }
        }
        Ok(out)
    }

    /// This cage with `bands`' lines added (the `attach` module notes, Thin bands): the same
    /// surface, refined so that next to each banded run `k + 1` complete lines lie at
    /// `j f / (k + 1)` of its first cell. `sides` are the attached sides as the rule was made for
    /// (`(chart, side, order)`, the banded ones among them); this cage keeps the rule for them
    /// ([`TSpline::attach_rule_report`]), and so does the result. A G0 band adds no line; with none,
    /// this cage as it is. `None` where the bands do not fit this grid: their lines would split a
    /// star point's rings, take the grid past its size, or be completed along the run only by lines
    /// of the closure.
    ///
    /// # Errors
    /// A band's fraction outside [`super::BAND_LEAST`] to [`super::BAND_MOST`], its order above G2;
    /// the refinement's refusals.
    pub fn banded_on(
        &self,
        sides: &[(usize, Side, usize)],
        bands: &[RunBand],
    ) -> SplineResult<Option<TSpline>> {
        let cuts = self.band_cuts(bands)?;
        if cuts.is_empty() {
            return Ok(Some(self.clone()));
        }
        let (cut, report) = match self.refine_report(&cuts) {
            Err(SplineError::TooLarge(_)) => return Ok(None),
            refined => refined?,
        };
        if !report.round_star.is_empty() {
            return Ok(None);
        }
        let (out, rule) = cut.attach_rule_report(sides)?;
        if !rule.round_star.is_empty() || !rule.closed.is_empty() {
            return Ok(None);
        }
        Ok(Some(out))
    }

    /// Which of `bands` fit this grid together ([`TSpline::banded_on`]): all of them where they do,
    /// else each in turn that fits beside those taken before it.
    ///
    /// # Errors
    /// [`TSpline::banded_on`]'s.
    pub fn bands_fitting(
        &self,
        sides: &[(usize, Side, usize)],
        bands: &[RunBand],
    ) -> SplineResult<Vec<RunBand>> {
        if self.banded_on(sides, bands)?.is_some() {
            return Ok(bands.to_vec());
        }
        let mut fit = Vec::new();
        for &band in bands {
            fit.push(band);
            if self.banded_on(sides, &fit)?.is_none() {
                fit.pop();
            }
        }
        Ok(fit)
    }

    /// A thin band as it lies on `sheet` (the `attach` module notes, Thin bands): this cage is the
    /// saved one, whose first cell sets the band's width `B = f ×` that cell, and `sheet` the cage
    /// the sheet is built from (this one with the band's lines, fitted). The band's inner edge at
    /// the run's stations, the least and most distance from the side to it there, and its
    /// rectangle in each part's chart.
    ///
    /// # Errors
    /// The band's refusals as [`TSpline::banded_on`]'s; a G0 band (it has none); a run
    /// the two cages do not share; an evaluation's refusal.
    pub fn band_trace_on(&self, sheet: &TSpline, band: RunBand) -> SplineResult<BandTrace> {
        let (chart, side, order, fraction) = band;
        if order == 0 {
            return invalid("a G0 side has no thin band");
        }
        let run = self.sheet_run(chart, side)?;
        if sheet.sheet_run(chart, side)? != run {
            return invalid("a thin band on a run the sheet's cage does not share");
        }
        // per part: its band's values across, the side's and the inner edge's
        let mut across = Vec::with_capacity(run.parts.len());
        let mut rects = Vec::with_capacity(run.parts.len());
        for part in &run.parts {
            let mesh = self.chart_mesh(part.chart).ok_or_else(lost)?;
            let view = View {
                g: &mesh.grid,
                side: part.side,
            };
            let edge = frame_of(mesh.grid.frames, part.side);
            let (at, inner) = (view.value_across(edge), view.value_across(edge + 1));
            let lines = band_values(at, inner, order, fraction)?;
            let x = lines.last().copied().ok_or_else(lost)?;
            let band = [at.min(x), at.max(x)];
            let rect = match part.side.across() {
                Dir::S => [band, part.along],
                Dir::T => [part.along, band],
            };
            across.push((at, x));
            rects.push((part.chart, rect));
        }
        let eval = |c: usize, s: f64, t: f64| {
            if sheet.atlas.is_some() {
                sheet.eval_in(c, s, t)
            } else {
                sheet.eval(s, t)
            }
        };
        let mut inner = Vec::new();
        let (mut least, mut most) = (f64::INFINITY, 0.0f64);
        for u in self.side_stations_on(chart, side)? {
            let (k, part) = run
                .parts
                .iter()
                .enumerate()
                .find(|(_, p)| {
                    let [a, b] = p.range();
                    a <= u && u <= b
                })
                .ok_or_else(lost)?;
            let &(at, x) = across.get(k).ok_or_else(lost)?;
            let w = part.in_chart(u);
            let point = |depth: f64| match part.side.across() {
                Dir::S => eval(part.chart, depth, w),
                Dir::T => eval(part.chart, w, depth),
            };
            let (on_side, on_edge) = (point(at)?, point(x)?);
            let d = (on_edge - on_side).length();
            least = least.min(d);
            most = most.max(d);
            inner.push(on_edge);
        }
        if inner.is_empty() || !(least.is_finite() && most.is_finite()) {
            return invalid("a thin band with no station on the sheet");
        }
        Ok(BandTrace {
            inner,
            width: [least, most],
            rects,
        })
    }

    /// The knot lines along a run inside its domain, in its parameter and its order (a join's
    /// once).
    pub fn run_lines(&self, run: &SheetRun) -> Vec<f64> {
        self.chart_lines(run).into_iter().map(|l| l.at).collect()
    }

    /// [`TSpline::run_lines`], each with the part it lies on and its value in that part's chart: a
    /// caller that puts a place of its own on a line takes both values from here, so it cuts its
    /// faces on the chart's own line and never maps the place back (a join's line on the part it
    /// ends).
    pub fn chart_lines(&self, run: &SheetRun) -> Vec<RunLine> {
        let mut out: Vec<RunLine> = Vec::new();
        for (k, part) in run.parts.iter().enumerate() {
            let Some(mesh) = self.chart_mesh(part.chart) else {
                continue;
            };
            let lines = part.side.along().pick(mesh.s_knots(), mesh.t_knots());
            let [lo, hi] = part.along;
            let mut here: Vec<RunLine> = lines
                .iter()
                .copied()
                .filter(|&x| lo <= x && x <= hi)
                .map(|w| RunLine {
                    at: part.in_run(w),
                    part: k,
                    value: w,
                })
                .collect();
            if part.reversed {
                here.reverse();
            }
            let skip = usize::from(
                matches!((out.last(), here.first()), (Some(a), Some(b)) if a.at == b.at),
            );
            out.extend(here.into_iter().skip(skip));
        }
        out
    }

    /// The sheet with the attached `sides` (`(chart, side, order)`) cut into its faces' rectangles
    /// chart by chart (module notes, Pieces and faces): on every chart the strips, corner faces
    /// and the rest, the rest less its star squares, each from the chart's extended chart's
    /// one-tensor form. `splits` are per part of an attached run (its chart and side) the chain's
    /// vertices in that chart's own values, the values its strip is cut at: the caller maps each
    /// vertex once, so its target pieces and these faces meet at one value (the `tspline_attach`
    /// module of `solidcore-ops`). On a T-spline of one chart, [`TSpline::attached_pieces`] as its
    /// one chart, its side's values the run's.
    pub fn attached_pieces_on(
        &self,
        sides: &[(usize, Side, usize)],
        splits: &[((usize, Side), Vec<f64>)],
    ) -> SplineResult<Vec<ChartPieces>> {
        let Some(atlas) = self.atlas.as_deref() else {
            let plain = plain_sides(sides)?;
            let mut list = Vec::with_capacity(splits.len());
            for ((c, side), values) in splits {
                plain_sides(&[(*c, *side, 0)])?;
                list.push((*side, values.clone()));
            }
            let p = self.attached_pieces(&plain, &list)?;
            return Ok(vec![ChartPieces {
                chart: 0,
                core: p.core.into_iter().collect(),
                strips: p.strips,
                corners: p.corners,
            }]);
        };
        let runs = self.runs_of(sides)?;
        for (k, ((c, side), values)) in splits.iter().enumerate() {
            let Some(part) = runs.iter().find_map(|(r, _)| r.part_of(*c, *side)) else {
                return invalid(format!(
                    "split points for chart {c}'s side {side:?}, which is no part of an attached side"
                ));
            };
            let [lo, hi] = part.along;
            if values.iter().any(|v| !(lo..=hi).contains(v)) {
                return invalid(format!(
                    "a split point of chart {c}'s side {side:?} is not on it"
                ));
            }
            if splits.iter().take(k).any(|(x, _)| x == &(*c, *side)) {
                return invalid(format!(
                    "chart {c}'s side {side:?} has two lists of split points"
                ));
            }
        }
        let mut out = Vec::with_capacity(atlas.charts.len());
        for c in 0..atlas.charts.len() {
            let mut attached: Vec<(Side, Vec<f64>)> = Vec::new();
            for (run, _) in &runs {
                for part in run.parts.iter().filter(|p| p.chart == c) {
                    let cuts = splits
                        .iter()
                        .find(|(x, _)| *x == (c, part.side))
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default();
                    attached.push((part.side, cuts));
                }
            }
            out.push(chart_pieces(atlas, c, &attached)?);
        }
        Ok(out)
    }

    /// Faces of chart rectangles (`(chart, face)`, each face's `sheet` in its chart's own
    /// parameters) keyed sheet-wide, the sheet's star faces added after them (module notes, Pieces
    /// and faces). On a T-spline of one chart, [`keyed`].
    pub fn keyed_chart_faces(&self, faces: Vec<(usize, Unkeyed)>) -> SplineResult<Vec<SheetFace>> {
        match self.atlas.as_deref() {
            None => {
                if let Some((c, _)) = faces.iter().find(|(c, _)| *c != 0) {
                    return invalid(format!("no chart {c}"));
                }
                keyed(faces.into_iter().map(|(_, f)| f).collect())
            }
            Some(a) => keyed_in_atlas(a, self.ctrl.len(), faces),
        }
    }
}

/// and on one part, read on its chart's extended chart (module notes, The band rule
/// on a run).
fn check_part(atlas: &Atlas, part: &RunPart) -> SplineResult<()> {
    let (mesh, e) = atlas.chart(part.chart)?;
    let copy = &e.spline;
    let side = part.side;
    let view = View {
        g: &copy.mesh.grid,
        side,
    };
    let (p_along, p_across) = copy.degrees(side);
    let edge = frame_of(mesh.grid.frames, side);
    let broken = |why: &str| {
        SplineError::Invalid(format!(
            "the cage next to chart {}'s side {side:?} is not one tensor B-spline over its first span: {why}",
            part.chart
        ))
    };
    let columns: Vec<usize> = (0..view.along())
        .filter(|&a| view.vertex(&copy.mesh, a, edge).is_some())
        .collect();
    let values: Vec<f64> = columns.iter().map(|&a| view.value_along(a)).collect();
    let knots = padded(&values, p_along);
    let [lo, hi] = part.along;
    let (at, inner) = (view.value_across(edge), view.value_across(edge + 1));
    let across = [at.min(inner), at.max(inner)];
    let rect = match side.across() {
        Dir::S => [across, [lo, hi]],
        Dir::T => [[lo, hi], across],
    };
    let mut rows: Vec<Option<Vec<f64>>> = vec![None; p_across + 1];
    let mut strip: BTreeSet<usize> = BTreeSet::new();
    for (q, &a) in columns.iter().enumerate() {
        let (Some(&first), Some(&last)) = (knots.get(q), knots.get(q + p_along + 1)) else {
            return Err(broken("a column has no knots along the side"));
        };
        if !(first < hi && last > lo) {
            continue;
        }
        for (c, row) in rows.iter_mut().enumerate() {
            let v = view
                .vertex(&copy.mesh, a, c)
                .ok_or_else(|| broken("a row stops short of a column"))?;
            if e.global.get(v).is_none_or(|&g| g == STAND_IN) {
                return Err(broken("a stand-in at a star point reaches the strip"));
            }
            let b = copy
                .blends
                .get(v)
                .ok_or_else(|| broken("a point without its function"))?;
            let (along_knots, across_knots) = side.along().pick((&b.sv, &b.tv), (&b.tv, &b.sv));
            if knots.get(q..q + p_along + 2) != Some(along_knots.as_slice()) {
                return Err(broken(
                    "a function's knots along the side are not the side's",
                ));
            }
            if row.as_ref().is_some_and(|r| r != across_knots) {
                return Err(broken("the functions of a row differ across the side"));
            }
            if row.is_none() {
                *row = Some(across_knots.clone());
            }
            strip.insert(v);
        }
    }
    if copy
        .blends
        .iter()
        .enumerate()
        .any(|(v, b)| overlaps(b.support(), rect) && !strip.contains(&v))
    {
        return Err(broken(
            "a function from beyond the strip's rows and columns reaches it",
        ));
    }
    Ok(())
}

/// The rows walked straight across from `part`'s edge row to the edge row of a part of `other`
/// opposite it, chart by chart through the joins: per chart, its side the walk enters by and the
/// values of its rows in the walk's order, from the edge row (or the join entered) to the other's
/// edge row (or the join left by). None when the walk meets the sheet's side first.
fn walk_across(
    atlas: &Atlas,
    part: &RunPart,
    other: &SheetRun,
) -> Option<Vec<(usize, Side, Vec<f64>)>> {
    let (mut c, mut side) = (part.chart, part.side);
    let mut out = Vec::new();
    for step in 0..atlas.charts.len() {
        let mesh = atlas.charts.get(c)?;
        let view = View {
            g: &mesh.grid,
            side,
        };
        let far = side.opposite();
        let ends_here = other.part_of(c, far).is_some();
        let first = if step == 0 {
            frame_of(mesh.grid.frames, side)
        } else {
            0
        };
        let tail = if ends_here {
            frame_of(mesh.grid.frames, far)
        } else {
            0
        };
        let last = view.across().checked_sub(1 + tail)?;
        out.push((
            c,
            side,
            (first..=last).map(|d| view.value_across(d)).collect(),
        ));
        if ends_here {
            return Some(out);
        }
        (c, side) = partner(atlas, c, far)?;
    }
    None
}

/// One chart's pieces (module notes, Pieces and faces), its attached sides with their split points
/// in its own values.
fn chart_pieces(
    atlas: &Atlas,
    c: usize,
    attached: &[(Side, Vec<f64>)],
) -> SplineResult<ChartPieces> {
    let (mesh, e) = atlas.chart(c)?;
    let stars: Vec<[[f64; 2]; 2]> = atlas
        .star
        .squares
        .iter()
        .filter(|q| q.chart == c)
        .map(|q| q.rect)
        .collect();
    let [ds, dt] = grid_domain(&mesh.grid);
    let one = e.spline.as_one_tensor();
    if !one.mesh.is_regular() {
        return Err(SplineError::Unsupported(format!(
            "chart {c} cannot be carried across to one tensor face, and the Bézier elements of a sheet of several charts are not yet built"
        )));
    }
    let tensor = one.tensor_form()?.clamped()?;
    let is = |side: Side| attached.iter().any(|(s, _)| *s == side);
    let first = |side: Side| -> f64 {
        let (lines, [lo, hi]) = side
            .across()
            .pick((mesh.s_knots(), ds), (mesh.t_knots(), dt));
        if side.is_high() {
            lines.iter().copied().filter(|&x| x < hi).fold(lo, f64::max)
        } else {
            lines.iter().copied().filter(|&x| x > lo).fold(hi, f64::min)
        }
    };
    let end = |side: Side| is(side).then(|| first(side));
    let s_bands = bands([Side::S0, Side::S1], ds, [end(Side::S0), end(Side::S1)])?;
    let t_bands = bands([Side::T0, Side::T1], dt, [end(Side::T0), end(Side::T1)])?;
    let points = |side: Side| {
        attached
            .iter()
            .find(|(s, _)| *s == side)
            .map(|(_, v)| v.as_slice())
            .unwrap_or_default()
    };
    let cut = |s: [f64; 2], t: [f64; 2]| -> SplineResult<Piece> {
        Ok(Piece {
            rect: [s, t],
            surface: restrict(&tensor, [s, t])?,
        })
    };
    let mut out = ChartPieces {
        chart: c,
        core: Vec::new(),
        strips: attached.iter().map(|(s, _)| (*s, Vec::new())).collect(),
        corners: Vec::new(),
    };
    for &(t_side, t_range) in &t_bands {
        for &(s_side, s_range) in &s_bands {
            let (strip_side, list) = match (s_side, t_side) {
                (None, None) => {
                    for [s, t] in core_pieces([s_range, t_range], &stars) {
                        out.core.push(cut(s, t)?);
                    }
                    continue;
                }
                (Some(a), Some(b)) => {
                    let mut list = Vec::new();
                    for t in split_range(t_range, points(a)) {
                        for s in split_range(s_range, points(b)) {
                            list.push(cut(s, t)?);
                        }
                    }
                    out.corners.push(([a, b], list));
                    continue;
                }
                (Some(a), None) => (
                    a,
                    split_range(t_range, points(a))
                        .into_iter()
                        .map(|t| cut(s_range, t))
                        .collect::<SplineResult<Vec<_>>>()?,
                ),
                (None, Some(b)) => (
                    b,
                    split_range(s_range, points(b))
                        .into_iter()
                        .map(|s| cut(s, t_range))
                        .collect::<SplineResult<Vec<_>>>()?,
                ),
            };
            if let Some(slot) = out.strips.iter_mut().find(|(s, _)| *s == strip_side) {
                slot.1 = list;
            }
        }
    }
    // Stand-ins never shape a piece (the `atlas` module notes): checked on their supports, so a
    // copy that broke the argument is refused, not cut.
    let rects: Vec<[[f64; 2]; 2]> = out
        .core
        .iter()
        .chain(out.strips.iter().flat_map(|(_, l)| l))
        .chain(out.corners.iter().flat_map(|(_, l)| l))
        .map(|p| p.rect)
        .collect();
    if e.spline
        .blends
        .iter()
        .zip(&e.global)
        .filter(|(_, g)| **g == STAND_IN)
        .any(|(b, _)| rects.iter().any(|&r| overlaps(b.support(), r)))
    {
        return invalid(format!(
            "chart {c}: a stand-in at a star point would shape a face of the sheet"
        ));
    }
    Ok(out)
}
