//! Refinement of an atlas : knot insertion that keeps the surface, chart by chart and across the
//! joins.
//!
//! # The grid after
//!
//! The cuts go into their charts as [`TSpline::refine`] cuts a plain grid: each one a line over its
//! range, carried on each way until a line across meets it, so that every face it crosses is split
//! whole. A line that then meets a join from one side only is carried across it, as a split's line
//! is (the `cage` module notes, Atlases: `carry_all`), so the joins stay conforming. A cut that would
//! cross a star point's rings first makes the ring splits that clear it, counted before anything
//! changes
//! (`ring_splits_in`, the `star_atlas` module notes): inside a cluster the surface is Fan and
//! Peters' construction from the cage points, which no knot insertion keeps, so the
//! rings are split (an edit, which the report names) and the cut passes outside them. A cut at
//! `x ≥ 3d` from the star point changes no point Fan and Peters read: inserting a knot in the span
//! `[3d, 4d]` (step `d`) keeps every coefficient anchored at or below `2d` (Boehm insertion, The
//! NURBS Book §5.2: only those anchored from `3d` on are made anew), and the points Fan and Peters
//! read lie within `2d`; the functions that meet a star square keep their pieces there, which depend
//! on the knots up to `3d` only (rule (Z)). Last, the new grid is closed to analysis-suitability,
//! only the conflicts its new T-junctions make (`close_report` with the points before, as a ring
//! split closes itself), so the spaces before and after nest (Scott, Li, Sederberg, Hughes 2012).
//! The grid's new points are placed by the split rule only for the moment: all of them are replaced
//! below.
//!
//! # The points after
//!
//! Each chart's surface is its extended chart's (the `atlas` module notes). The copy before and the
//! copy after are made on one layout of blocks, the copy after grown to the reach before (refining
//! only shortens the rays, so no function needs more), and every line of the copy before is a line
//! of the copy after (`line_maps`: by its block, its chart's own line and that line's value, which
//! the refinement keeps bit for bit). The copy before's blending functions become records on the
//! copy after's lines and are split by knot insertion until they are its functions (`records_onto`,
//! Sederberg et al. 2004 §3). The cuts and their closure need not be enough: a cut shortens the
//! extensions of the T-junctions it crosses, so the extended T-mesh before may not lie in the one
//! after, and the spaces then do not nest (Li and Scott 2014). For example, a row cut at `t = 2.5`
//! across a column that ends at `t = 2` splits that T-junction's function, knots `(1, 1.5, 2, 3,
//! 4)` along the column, into one anchored at `t = 2.5` on the column's line, where the mesh has no
//! vertex: the face there must be split too (violations 2 and 3, as [`TSpline::refine`] splits it).
//! Where the records need such faces split, those edges are taken back to the charts that hold them
//! (`grown_cuts`), added to the cuts, and the round starts again from the cage before; a round that
//! asks only for cuts it has made is a defect, refused by name, and every round's work (grids,
//! closures, copies rebuilt) is counted on one budget, the closure's. A chart's records are the
//! functions of its copy before that are real points' and whose support meets its domain in an
//! area: every vertex of the chart has a function after that meets the domain in an area, and a
//! function's pieces lie inside its support, so no other function reaches the chart's points. A
//! stand-in's function is no record: it is no point of the sheet, it meets the chart only in its
//! star square (the `atlas` module notes), and by (Z) and the ring splits no cut comes near enough
//! to split it.
//! An edge the records need on a line of the copy that the block holding it does not have (a line of
//! another block merged into the copy) becomes a line of that block's chart, placed by the block's
//! turn and shift (`grown_cuts`). Summed per vertex they are the copy after's points for the same surface, exactly in exact
//! arithmetic. Each chart takes its own vertices' points from its own copy; a point shared through
//! a join from the lowest chart's copy, the others' agreeing with it to rounding. A point in a star
//! point's rings keeps its record unsplit (no cut enters the rings), so it stays bit for bit, and so
//! do the star faces. The atlas is rebuilt from its charts with those points.
//!
//! A line the closure of the refined grid would carry across a cluster asks for ring splits too:
//! they are made on the cage before (where the sheet is), counted and reported as those for the
//! cuts are, and the round starts again.
//!
//! Not upstream. Deviations: none.

use super::super::atlas::{extended_with, grown_cuts, line_maps, Atlas, STAND_IN};
use super::super::refine::{records_onto, Onto};
use super::super::star_atlas::SplitReport;
use super::super::{grid_domain, invalid, Cut, SplineError, SplineResult, TSpline};
use super::{key, missing_line, AtlasEdges, Closed, Edges, MAX_CLOSE_WORK};
use cad_geom::bezier::HPoint;

/// Most cuts one refinement of an atlas takes: refinement's own limit.
const MAX_ATLAS_CUTS: usize = 1 << 12;

/// What a refinement of an atlas did, for the tests ([`TSpline::refine_traced`]).
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::tspline) struct Trace {
    /// The rounds it took (module notes, The points after).
    pub(in crate::tspline) rounds: usize,
    /// The largest difference, homogeneous and in the 1-norm, between a point shared through a join
    /// as its lowest chart's copy found it and as another chart's did.
    pub(in crate::tspline) spread: f64,
}

impl TSpline {
    /// The same surface with `cuts` refined in (module notes), each cut a chart and a line in that
    /// chart's own parameters, carried across the joins it reaches and closed to
    /// analysis-suitability; first, where a cut would cross a star point's rings, the ring splits
    /// that clear it, which do move the sheet there. The report names the star
    /// points of those ring splits, once per split, as numbered in the result, and the lines the
    /// closure added. Refused past [`super::super::MAX_POINTS`], naming the size. On a T-spline of
    /// one chart (every cut chart 0), [`TSpline::refine`] with an empty report.
    pub fn refine_report(&self, cuts: &[(usize, Cut)]) -> SplineResult<(TSpline, SplitReport)> {
        let (out, closed, refs) = self.refine_refs(cuts)?;
        let round_star = refs
            .iter()
            .filter_map(|&(c, corner)| out.point_at_corner(c, corner))
            .collect();
        Ok((out, SplitReport { round_star, closed }))
    }

    /// [`TSpline::refine_report`] with its ring splits' star points by their first chart corners.
    pub(in crate::tspline) fn refine_refs(&self, cuts: &[(usize, Cut)]) -> SplineResult<Closed> {
        let mut work = 0usize;
        self.refine_counted(cuts, &mut work)
    }

    /// [`TSpline::refine_refs`] on a work count shared with the caller: the grid points every
    /// round's grids, closures and copies rebuild, against the closure's `MAX_CLOSE_WORK` (one
    /// counted budget, as `close_report` keeps).
    pub(in crate::tspline) fn refine_counted(
        &self,
        cuts: &[(usize, Cut)],
        work: &mut usize,
    ) -> SplineResult<Closed> {
        self.refine_traced(cuts, work).map(|(closed, _)| closed)
    }

    /// The refinement with what tests check of it: the rounds it took and the largest difference
    /// (homogeneous, 1-norm) between a point shared through a join as the chart it was taken from
    /// and another chart holding it find it.
    pub(in crate::tspline) fn refine_traced(
        &self,
        cuts: &[(usize, Cut)],
        work: &mut usize,
    ) -> SplineResult<(Closed, Trace)> {
        if self.atlas.is_none() {
            let mut plain = Vec::with_capacity(cuts.len());
            for &(c, cut) in cuts {
                if c != 0 {
                    return invalid(format!("no chart {c}"));
                }
                plain.push(cut);
            }
            let out = self.refine(&plain)?;
            return Ok(((out, Vec::new(), Vec::new()), Trace::default()));
        }
        for &(c, cut) in cuts {
            self.check_cut(c, &cut)?;
        }
        let mut base = self.clone();
        let mut refs = Vec::new();
        let mut more: Vec<(usize, Cut)> = Vec::new();
        let mut trace = Trace::default();
        // Each round that does not finish adds at least one cut that was not there (refused by name
        // otherwise), and every round's work is counted in `work`: the count, not a round bound,
        // ends it.
        loop {
            trace.rounds += 1;
            let all: Vec<(usize, Cut)> = cuts.iter().chain(&more).copied().collect();
            let (done, grid, closed) = base.refine_round(&all, &mut refs, work)?;
            base = done;
            *work = work.saturating_add(grid.grid_points());
            if *work > MAX_CLOSE_WORK {
                return Err(SplineError::TooLarge(format!(
                    "refining the atlas needs more than {MAX_CLOSE_WORK} grid points of work"
                )));
            }
            match base.points_after(&grid, &mut trace.spread)? {
                Ok(out) => {
                    out.within_points(refs.first().copied())?;
                    return Ok(((out, closed, refs), trace));
                }
                Err(needed) => {
                    if let Some(&(c, cut)) = needed
                        .first()
                        .filter(|_| needed.iter().all(|x| all.contains(x)))
                    {
                        return invalid(format!(
                            "a defect: refining the atlas asks again for the cut {cut:?} of chart {c}, which it has made"
                        ));
                    }
                    if needed.is_empty() {
                        return invalid(
                            "a defect: a refinement of an atlas grew a copy by nothing",
                        );
                    }
                    more.extend(needed.into_iter().filter(|x| !all.contains(x)));
                }
            }
        }
    }

    /// A cut the caller asks for: of a chart there, its line strictly inside that chart's domain, as
    /// [`TSpline::refine`] asks of a plain T-spline's (a line in the frame band would move the
    /// sheet's side).
    fn check_cut(&self, c: usize, cut: &Cut) -> SplineResult<()> {
        let Some([ds, dt]) = self.chart_domain(c) else {
            return invalid(format!("a cut of chart {c}, which is not there"));
        };
        let (value, [lo, hi]) = match *cut {
            Cut::S { s, .. } => (s, ds),
            Cut::T { t, .. } => (t, dt),
        };
        if !(value > lo && value < hi) {
            return invalid(format!(
                "the cut at {value} is not inside chart {c}'s domain"
            ));
        }
        Ok(())
    }

    /// One round of [`TSpline::refine_report`] (module notes): the cuts `all` with their ring
    /// splits first, for the cuts and for the lines the closure carries (made on this cage, their
    /// star points added to `refs`), carried and closed, its work counted in `work`. The cage the
    /// round was made on (this one, ring-split where it had to be) and the grid after, its points
    /// placeholders, with the lines the closure added.
    fn refine_round(
        &self,
        all: &[(usize, Cut)],
        refs: &mut Vec<(usize, usize)>,
        work: &mut usize,
    ) -> SplineResult<(TSpline, TSpline, Vec<super::super::AddedLine>)> {
        if all.len() > MAX_ATLAS_CUTS {
            return Err(SplineError::TooLarge(format!(
                "{} cuts (at most {MAX_ATLAS_CUTS})",
                all.len()
            )));
        }
        let mut base = self.clone();
        // Each pass that does not finish makes the ring splits that clear one line for good (they are
        // counted to clear it), and every pass's work is counted: the count ends it.
        loop {
            let atlas = base.atlas.as_deref().ok_or_else(missing_line)?;
            let edits = base.cut_edits(atlas, all)?;
            let need = match base.ring_splits_in(atlas, &edits)? {
                None => {
                    let before = base.vertex_set();
                    let grid = edits.into_spline()?;
                    *work = work.saturating_add(grid.grid_points());
                    match grid.close_counted(Some(&before), work, false)? {
                        Ok((grid, closed, _)) => return Ok((base, grid, closed)),
                        Err(need) => need,
                    }
                }
                Some((cluster, k)) => (
                    cluster.iter().filter_map(|&j| base.star_ref(j)).collect(),
                    k,
                ),
            };
            let (names, k) = need;
            for _ in 0..k {
                let now = base.stars_by_refs(&names)?;
                let (done, _, more) = base.ring_split_closed(&now)?;
                base = done;
                refs.extend(names.iter().copied());
                refs.extend(more);
            }
            *work = work.saturating_add(base.grid_points());
            if *work > MAX_CLOSE_WORK {
                return Err(SplineError::TooLarge(format!(
                    "refining the atlas needs more than {MAX_CLOSE_WORK} grid points of work"
                )));
            }
        }
    }

    /// This atlas's grids with `cuts` in and carried across the joins (module notes).
    fn cut_edits(&self, atlas: &Atlas, cuts: &[(usize, Cut)]) -> SplineResult<AtlasEdges> {
        let mut edits = AtlasEdges::of(self, atlas);
        for &(c, cut) in cuts {
            let e = edits
                .charts
                .get_mut(c)
                .ok_or_else(|| SplineError::Invalid(format!("no chart {c}")))?;
            cut_in(e, &cut)?;
        }
        edits.carry_all()?;
        Ok(edits)
    }

    /// This atlas's surface on `grid`'s charts (module notes, The points after): `grid` is this
    /// atlas refined, its points placeholders. Where a chart's copy needs faces split that `grid`
    /// has not (the records grew it), those edges instead, each a cut of the chart that holds it,
    /// for the next round. A point shared through a join is taken from its lowest chart; `spread`
    /// keeps the largest difference (homogeneous, 1-norm) another chart's copy finds for it.
    fn points_after(
        &self,
        grid: &TSpline,
        spread: &mut f64,
    ) -> SplineResult<Result<TSpline, Vec<(usize, Cut)>>> {
        let (Some(before), Some(after)) = (self.atlas.as_deref(), grid.atlas.as_deref()) else {
            return invalid("a refinement of an atlas that is no atlas");
        };
        let reach: Vec<[usize; 4]> = before.ext.iter().map(|e| e.reach).collect();
        let defs = grid.chart_defs();
        let copies = extended_with(grid.degree, &defs, &after.joins, &grid.ctrl, &reach)?;
        let mut ctrl: Vec<Option<HPoint>> = vec![None; grid.ctrl.len()];
        for (c, (old, new)) in before.ext.iter().zip(&copies).enumerate() {
            let [ms, mt] = line_maps(before, after, old, new)?;
            // The records (module notes, The points after): the functions of the copy before that
            // are real points' (a stand-in's is no point of the sheet, and by (Z) and the ring
            // splits no cut comes near enough to split one, so it would only stay a stand-in's) and
            // whose support meets
            // the chart's domain in an area. Every vertex of the chart, its frame and join points
            // included, has a function after that meets the domain in an area, and a function's
            // pieces lie inside its support, so no other function reaches the chart's points.
            let [[a0, a1], [b0, b1]] = before
                .charts
                .get(c)
                .map(|m| grid_domain(&m.grid))
                .ok_or_else(missing_line)?;
            let take: Vec<bool> = old
                .spline
                .blends
                .iter()
                .zip(&old.global)
                .map(|(b, &g)| {
                    let [[s0, s1], [t0, t1]] = b.support();
                    g != STAND_IN && s1 > a0 && s0 < a1 && t1 > b0 && t0 < b1
                })
                .collect();
            let sums = match records_onto(&old.spline, [&ms, &mt], &new.spline.mesh, &take)? {
                Onto::Points(sums) => sums,
                Onto::Grown(grown) => return Ok(Err(grown_cuts(new, &after.charts, &grown)?)),
            };
            let (Some(mesh), Some(ids)) = (after.charts.get(c), after.points.get(c)) else {
                return Err(missing_line());
            };
            for (&(i, j), &g) in mesh.vertices().iter().zip(ids) {
                let Some(slot) = ctrl.get_mut(g) else {
                    continue;
                };
                let k = new
                    .cols
                    .get(i)
                    .zip(new.rows.get(j))
                    .and_then(|(&x, &y)| new.spline.mesh.vertex_at(x, y));
                let here = k.and_then(|k| sums.get(k).copied().flatten());
                match (*slot, here) {
                    (None, _) => *slot = here,
                    (Some(a), Some(b)) => {
                        let d = a - b;
                        *spread = spread.max(d.x.abs() + d.y.abs() + d.z.abs() + d.w.abs());
                    }
                    (Some(_), None) => {}
                }
            }
        }
        let ctrl = ctrl
            .into_iter()
            .map(|p| {
                p.ok_or_else(|| {
                    SplineError::Invalid(
                        "a point of the refined cage that no function before reaches".into(),
                    )
                })
            })
            .collect::<SplineResult<Vec<HPoint>>>()?;
        TSpline::from_charts(grid.degree, &defs, &after.joins, ctrl).map(Ok)
    }
}

/// The cut `cut` (a column `s` over `[t0, t1]`, or a row) into the grid `e` (module notes): its line
/// inserted, its unit edges over the range and on each way until a line across meets it, and its
/// new points placed for the moment by the split rule along the lines across.
fn cut_in(e: &mut Edges, cut: &Cut) -> SplineResult<()> {
    let (row, value, [a, b]) = match *cut {
        Cut::S { s, t0, t1 } => (false, s, [t0, t1]),
        Cut::T { t, s0, s1 } => (true, t, [s0, s1]),
    };
    if !(value.is_finite() && a.is_finite() && b.is_finite() && a < b) {
        return invalid("a cut needs finite numbers and a range");
    }
    let line = if row {
        e.insert_t(value)?
    } else {
        e.insert_s(value)?
    };
    let along: Vec<f64> = if row { e.s.clone() } else { e.t.clone() };
    let n = along.len();
    let crossed: Vec<usize> = along
        .windows(2)
        .enumerate()
        .filter(|(_, w)| {
            // Faces overlapping the range, and faces of no width inside it (a repeated knot), as
            // `refine`'s `cut_column` takes them.
            matches!(w, [p, q] if q.min(b) - p.max(a) > 0.0 || (p == q && *p >= a && *q <= b))
        })
        .map(|(x, _)| x)
        .collect();
    let (Some(&first), Some(&last)) = (crossed.first(), crossed.last()) else {
        return invalid(format!("the cut at {value} crosses no face"));
    };
    let (mut lo, mut hi) = (first, last + 1);
    while lo > 0 && !e.meets(row, line, lo) {
        lo -= 1;
    }
    while hi + 1 < n && !e.meets(row, line, hi) {
        hi += 1;
    }
    for x in lo..hi {
        e.add(row, line, x);
    }
    let mut fresh = Vec::new();
    for x in lo..=hi {
        if !(x == lo || x == hi || e.meets(row, line, x)) {
            continue;
        }
        let (s, t) = e.on_line(row, line, x).ok_or_else(missing_line)?;
        if e.at.contains_key(&key(s, t)) {
            continue;
        }
        let p = if row {
            e.along_column(s, t)?
        } else {
            e.along_row(t, s)?
        };
        fresh.push((key(s, t), p));
    }
    e.at.extend(fresh);
    Ok(())
}
