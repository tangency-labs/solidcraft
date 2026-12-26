//! Squares split in two (SolidCraft's Split Lengthwise and Split Crosswise): each picked square cut
//! once through its middle, by one line, where a split in four puts a cross.
//!
//! # Which way
//!
//! The picked squares make rows: two are neighbours when they share a side, inside one chart or
//! across a join (each square's side on the join, their stretches along it overlapping once the join
//! maps one chart's values into the other's). A square's row runs the way its picked neighbours lie,
//! read in its own chart, so a row that goes round a hole through several charts runs along each
//! chart's side, whichever way the joins turn. [`RowCut::Lengthwise`] cuts every square along its
//! row, so a row of squares beside the sheet's edge gains one row of points between the edge and the
//! next row and no line across; [`RowCut::Crosswise`] cuts across it. A picked square with no picked
//! neighbour is a row of its own along its longer pair of sides, measured on the cage in 3D (each
//! side the polyline through the cage points on it; a tie runs along s).
//!
//! Where a square has picked neighbours both along and across it (a block two squares wide, an L,
//! the whole grid), the connected squares are a block, and every one is cut the same way: a block
//! runs along its longer direction as a lone square does, so the whole of a tall grid cut crosswise
//! gains a row in every row. Its length in a direction is that of the longest line of its squares
//! inside one chart (a line at a square's middle, each square it crosses counted by the mean of its
//! two sides along it, on the cage in 3D; a tie runs along s of its first picked square's chart).
//! The direction is carried from square to square, across joins as well. Round a star point it can
//! come back turned, so that along and across mean nothing: the edit is refused, naming a square.
//!
//! # The edit
//!
//! The cuts go into each chart's grid as a split's lines do (`cut_in`): each ends at its square's
//! sides, its points halfway along them by the split rule, and goes on across the frame band on the
//! cage's edge. All the cuts are one edit, carried across the joins once at the end (`carry_all`,
//! the `cage` module notes), so a row's line that crosses a join meets its neighbour's own line
//! there rather than cutting the neighbour first. As a split in four, the edit makes T-junctions at
//! the ends of a row's line and is not closed to analysis-suitability on its own: an attached side's
//! rule closes it. A picked square in a star point's rings cannot be cut alone (rule (Z)): its
//! cluster is ring-split and closed, once per cluster, as a split in four does it (the `cage` module
//! notes, Star rings), after the cuts.

use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

use super::super::star_atlas::SplitReport;
use super::super::{Dir, Side, SplineError, SplineResult, TSpline};
use super::{cut_in, missing_line, square_values, AtlasEdges, Edges};

/// Which way [`TSpline::split_squares_in_two`] cuts each picked square: along or across the row
/// or block the picked squares make (the `split_two` module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowCut {
    /// Along the row: a row of squares beside an edge gains one row of points parallel to it.
    Lengthwise,
    /// Across the row: each square cut from one of its long sides to the other.
    Crosswise,
}

/// A cluster of star points by their names across edits ([`TSpline::star_ref`]).
pub(super) type Cluster = Vec<(usize, usize)>;

/// The picked squares outside every star point's rings, and the clusters picked.
pub(super) type Picked = (Vec<Pick>, Vec<Cluster>);

/// A picked square: its chart, the parameter point that named it and its rectangle there.
pub(super) struct Pick {
    chart: usize,
    at: [f64; 2],
    rect: [[f64; 2]; 2],
}

impl TSpline {
    /// This T-spline with the squares that hold the parameter points `squares` (each `(chart, [s,
    /// t])`, as [`TSpline::split_squares_in`] takes them) cut in two through their middles, along
    /// or across the row they make (`cut`, the `split_two` module notes). The other points stay
    /// where they are; each cut's new points go on the cage, halfway along the square's sides. A
    /// square in a star point's rings splits its cluster's rings instead, once per cluster, closed
    /// to analysis-suitability, as [`TSpline::split_squares_report`] reports it. Refused: a point
    /// in no square, a chart the cage does not have, and a block that turns round a star point.
    pub fn split_squares_in_two(
        &self,
        squares: &[(usize, [f64; 2])],
        cut: RowCut,
    ) -> SplineResult<(TSpline, SplitReport)> {
        let (picks, clusters) = self.read_picks(squares)?;
        let ways: Vec<Option<Dir>> = self
            .cut_lines(&picks, cut, &self.grids())?
            .into_iter()
            .map(Some)
            .collect();
        self.cut_picks(&picks, &ways)?.ring_split_each(clusters)
    }

    /// The squares `squares` names, as this cage has them, each once: those in no star point's
    /// rings, and the clusters whose rings hold the others, by their star points' names.
    pub(super) fn read_picks(&self, squares: &[(usize, [f64; 2])]) -> SplineResult<Picked> {
        let mut picks: Vec<Pick> = Vec::new();
        let mut clusters: Vec<Cluster> = Vec::new();
        for &(chart, at) in squares {
            let cluster = self.cluster_at(chart, at)?;
            if !cluster.is_empty() {
                let refs: Cluster = cluster.iter().filter_map(|&k| self.star_ref(k)).collect();
                if !clusters.contains(&refs) {
                    clusters.push(refs);
                }
                continue;
            }
            let mesh = self
                .chart_mesh(chart)
                .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
            let rect = square_values(mesh, at[0], at[1])?;
            if !picks.iter().any(|p| p.chart == chart && p.rect == rect) {
                picks.push(Pick { chart, at, rect });
            }
        }
        Ok((picks, clusters))
    }

    /// This cage with the rings of each of `clusters` split once and closed
    /// ([`TSpline::split_squares_report`]), and the report of it.
    pub(super) fn ring_split_each(
        self,
        clusters: Vec<Cluster>,
    ) -> SplineResult<(TSpline, SplitReport)> {
        let mut out = self;
        let mut refs: Vec<(usize, usize)> = Vec::new();
        let mut closed = Vec::new();
        let mut work = 0usize;
        for names in clusters {
            let cluster = out.stars_by_refs(&names)?;
            refs.extend(cluster.iter().filter_map(|&k| out.star_ref(k)));
            let (done, added, more) = out.ring_split_closed(&cluster, &mut work)?;
            out = done;
            closed.extend(added);
            refs.extend(more);
        }
        if !refs.is_empty() {
            out.within_points(refs.first().copied())?;
        }
        let round_star = refs
            .iter()
            .filter_map(|&(c, corner)| out.point_at_corner(c, corner))
            .collect();
        Ok((out, SplitReport { round_star, closed }))
    }

    /// The grids of this cage's charts, to cut in.
    fn grids(&self) -> AtlasEdges {
        match self.atlas.as_deref() {
            None => AtlasEdges {
                degree: self.degree,
                charts: vec![Edges::of(self)],
                joins: Vec::new(),
            },
            Some(atlas) => AtlasEdges::of(self, atlas),
        }
    }

    /// The squares `picks` (none in a star point's rings) cut as one edit, carried across the joins
    /// at the end: each in two along its way in `ways`, or in four with none.
    pub(super) fn cut_picks(&self, picks: &[Pick], ways: &[Option<Dir>]) -> SplineResult<TSpline> {
        if picks.is_empty() {
            return Ok(self.clone());
        }
        let mut edits = self.grids();
        for (p, &way) in picks.iter().zip(ways) {
            let mesh = self.chart_mesh(p.chart).ok_or_else(missing_line)?;
            let e = edits.charts.get_mut(p.chart).ok_or_else(missing_line)?;
            cut_in(e, mesh, p.at[0], p.at[1], way)?;
        }
        if self.atlas.is_none() {
            let one = edits.charts.into_iter().next().ok_or_else(missing_line)?;
            return one.into_spline(self.degree);
        }
        edits.carry_all()?;
        edits.into_spline()
    }

    /// The way each pick's cut runs in its chart ([`Dir::S`]: a row at its middle t), by its row
    /// (module notes), `edits` the grids before any cut.
    fn cut_lines(&self, picks: &[Pick], cut: RowCut, edits: &AtlasEdges) -> SplineResult<Vec<Dir>> {
        // Per pick, whether a picked neighbour lies along s and along t, in its chart.
        let mut ways = vec![[false; 2]; picks.len()];
        let mut met: Vec<[(usize, Dir); 2]> = Vec::new();
        for (a, pa) in picks.iter().enumerate() {
            for (b, pb) in picks.iter().enumerate().skip(a + 1) {
                let Some((da, db)) = self.neighbours(pa, pb, edits) else {
                    continue;
                };
                met.push([(a, da), (b, db)]);
                for (k, d) in [(a, da), (b, db)] {
                    if let Some([along_s, along_t]) = ways.get_mut(k) {
                        let slot = if d == Dir::S { along_s } else { along_t };
                        *slot = true;
                    }
                }
            }
        }
        let blocks = self.block_ways(picks, &ways, &met, edits)?;
        picks
            .iter()
            .zip(ways.iter().zip(blocks))
            .map(|(p, (way, block))| {
                let row = match (block, *way) {
                    (Some(d), _) => d,
                    (None, [true, false]) => Dir::S,
                    (None, [false, true]) => Dir::T,
                    (None, _) => {
                        let e = edits.charts.get(p.chart).ok_or_else(missing_line)?;
                        if sides_length(e, &p.rect, Dir::T) > sides_length(e, &p.rect, Dir::S) {
                            Dir::T
                        } else {
                            Dir::S
                        }
                    }
                };
                Ok(match (cut, row) {
                    (RowCut::Lengthwise, d) => d,
                    (RowCut::Crosswise, Dir::S) => Dir::T,
                    (RowCut::Crosswise, Dir::T) => Dir::S,
                })
            })
            .collect()
    }

    /// Per pick, the way its block runs in its chart, or `None` where the connected picks are a row
    /// (module notes). `ways` and `met` are the picked neighbours, as `cut_lines` reads them.
    fn block_ways(
        &self,
        picks: &[Pick],
        ways: &[[bool; 2]],
        met: &[[(usize, Dir); 2]],
        edits: &AtlasEdges,
    ) -> SplineResult<Vec<Option<Dir>>> {
        let mut out = vec![None; picks.len()];
        let mut seen = vec![false; picks.len()];
        for first in 0..picks.len() {
            if seen.get(first) != Some(&false) {
                continue;
            }
            // The connected squares, each with what the first one's s is in its chart.
            let mut block: Vec<(usize, Dir)> = vec![(first, Dir::S)];
            let mut turned = None;
            let mut next = 0;
            while let Some(&(k, of_s)) = block.get(next) {
                next += 1;
                if let Some(s) = seen.get_mut(k) {
                    *s = true;
                }
                for &[a, b] in met {
                    for ((from, d_from), (to, d_to)) in [(a, b), (b, a)] {
                        if from != k {
                            continue;
                        }
                        let there = if d_from == d_to { of_s } else { other(of_s) };
                        match block.iter().find(|q| q.0 == to) {
                            Some(q) if q.1 != there => turned = Some(to),
                            Some(_) => {}
                            None => block.push((to, there)),
                        }
                    }
                }
            }
            if !block.iter().any(|q| ways.get(q.0) == Some(&[true, true])) {
                continue;
            }
            if let Some(p) = turned.and_then(|k| picks.get(k)) {
                return Err(self.turned_block(p));
            }
            let along = block_length(picks, &block, edits, false);
            let across = block_length(picks, &block, edits, true);
            for (k, of_s) in block {
                if let Some(o) = out.get_mut(k) {
                    *o = Some(if across > along { other(of_s) } else { of_s });
                }
            }
        }
        Ok(out)
    }

    /// The ways `a` and `b` lie from each other, each in its own chart, when they share a side:
    /// a grid line of one chart, or a join.
    fn neighbours(&self, a: &Pick, b: &Pick, edits: &AtlasEdges) -> Option<(Dir, Dir)> {
        if a.chart == b.chart {
            if let Some(d) = side_by_side(&a.rect, &b.rect) {
                return Some((d, d));
            }
        }
        edits.joins.iter().find_map(|j| {
            [(j.a, j.b), (j.b, j.a)].into_iter().find_map(|(from, to)| {
                let met =
                    from.0 == a.chart && to.0 == b.chart && self.across_join(a, from, b, to, edits);
                met.then(|| (from.1.across(), to.1.across()))
            })
        })
    }

    /// Whether `a` lies on chart side `from` and `b` on chart side `to` of a join, their stretches
    /// along it overlapping once `a`'s is mapped into `to`'s chart. A join's lines pair (the `cage`
    /// module notes), so a square's side on it is its neighbour's side: overlapping by half the
    /// shorter of the two is a classification of sides, not a tolerance.
    fn across_join(
        &self,
        a: &Pick,
        from: (usize, Side),
        b: &Pick,
        to: (usize, Side),
        edits: &AtlasEdges,
    ) -> bool {
        let on = |p: &Pick, (chart, side): (usize, Side)| -> Option<[f64; 2]> {
            let d = self.chart_domain(chart)?;
            let [[s0, s1], [t0, t1]] = p.rect;
            let at = match side {
                Side::S0 => s0 == d[0][0],
                Side::S1 => s1 == d[0][1],
                Side::T0 => t0 == d[1][0],
                Side::T1 => t1 == d[1][1],
            };
            at.then_some(match side.along() {
                Dir::S => [s0, s1],
                Dir::T => [t0, t1],
            })
        };
        let (Some([x0, x1]), Some([y0, y1])) = (on(a, from), on(b, to)) else {
            return false;
        };
        let (Some((u, _)), Some((v, _))) = (
            edits.carried(from, to, (x0, 0.0)),
            edits.carried(from, to, (x1, 0.0)),
        ) else {
            return false;
        };
        let (lo, hi) = (u.min(v), u.max(v));
        let overlap = hi.min(y1) - lo.max(y0);
        overlap > 0.5 * (hi - lo).min(y1 - y0)
    }

    /// The refusal of a block whose direction comes back turned round a star point, naming its
    /// square `p`.
    fn turned_block(&self, p: &Pick) -> SplineError {
        let [[s0, s1], [t0, t1]] = p.rect;
        let of = if self.chart_count() > 1 {
            format!(" of chart {}", p.chart)
        } else {
            String::new()
        };
        SplineError::Invalid(format!(
            "the picked squares go round a star point, so they have no one direction to cut along or across: the square at ({}, {}){of} is reached both ways. Tip: select the squares on one side of the star point.",
            (s0 + s1) / 2.0,
            (t0 + t1) / 2.0
        ))
    }
}

/// The other way.
fn other(d: Dir) -> Dir {
    match d {
        Dir::S => Dir::T,
        Dir::T => Dir::S,
    }
}

/// The length of `block` (each pick with what the block's first way is in its chart) along its
/// first way, or `across` it: its longest line of squares inside one chart (module notes).
fn block_length(picks: &[Pick], block: &[(usize, Dir)], edits: &AtlasEdges, across: bool) -> f64 {
    // Each square's length is read once: reading it goes through all of its chart's points.
    let squares: Vec<(&Pick, Dir, f64)> = block
        .iter()
        .filter_map(|&(k, d)| {
            let (p, d) = (picks.get(k)?, if across { other(d) } else { d });
            let long = 0.5 * sides_length(edits.charts.get(p.chart)?, &p.rect, d);
            Some((p, d, long))
        })
        .collect();
    let spans = |p: &Pick, d: Dir| match d {
        Dir::S => p.rect[1],
        Dir::T => p.rect[0],
    };
    squares
        .iter()
        .map(|&(line, d, _)| {
            let [lo, hi] = spans(line, d);
            let at = 0.5 * (lo + hi);
            squares
                .iter()
                .filter(|&&(p, pd, _)| {
                    let [lo, hi] = spans(p, d);
                    p.chart == line.chart && pd == d && lo < at && at < hi
                })
                .map(|&(_, _, long)| long)
                .sum()
        })
        .fold(0.0, f64::max)
}

/// The way `b` lies from `a` when they share a side in one chart: [`Dir::S`] beside it along s.
fn side_by_side(a: &[[f64; 2]; 2], b: &[[f64; 2]; 2]) -> Option<Dir> {
    let overlap = |x: [f64; 2], y: [f64; 2]| x[0] < y[1] && y[0] < x[1];
    let [[as0, as1], [at0, at1]] = *a;
    let [[bs0, bs1], [bt0, bt1]] = *b;
    if (as1 == bs0 || bs1 == as0) && overlap([at0, at1], [bt0, bt1]) {
        Some(Dir::S)
    } else if (at1 == bt0 || bt1 == at0) && overlap([as0, as1], [bs0, bs1]) {
        Some(Dir::T)
    } else {
        None
    }
}

/// The cage's length along the pair of sides of the square `rect` that run along `along` (its
/// bottom and top for [`Dir::S`]): each side the polyline through the cage points on it, in order.
fn sides_length(e: &Edges, rect: &[[f64; 2]; 2], along: Dir) -> f64 {
    let [[s0, s1], [t0, t1]] = *rect;
    let side = |on_row: bool, line: f64, [lo, hi]: [f64; 2]| -> f64 {
        let mut points: Vec<(f64, Vec3)> =
            e.at.iter()
                .filter_map(|(k, p)| {
                    let (s, t) = (f64::from_bits(k.0), f64::from_bits(k.1));
                    let (w, x) = if on_row { (t, s) } else { (s, t) };
                    (w == line && lo <= x && x <= hi).then_some((x, p.0))
                })
                .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        points
            .windows(2)
            .map(|pair| match pair {
                [a, b] => a.1.dist(b.1),
                _ => 0.0,
            })
            .sum()
    };
    match along {
        Dir::S => side(true, t0, [s0, s1]) + side(true, t1, [s0, s1]),
        Dir::T => side(false, s0, [t0, t1]) + side(false, s1, [t0, t1]),
    }
}
