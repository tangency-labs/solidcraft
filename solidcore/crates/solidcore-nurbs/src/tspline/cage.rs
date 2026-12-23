//! The cage of a T-spline as an editor shows and changes it: a flat starting grid of even squares,
//! which of its points are the hidden frame, its lines and squares, the share of a move that the
//! frame points take so the edge follows the cage's edge points, a square split in four (or in two,
//! along or across the row the picked squares make: the `split_two` module), squares that make a
//! rectangle merged into one, the grid carried across to one tensor surface, and the
//! cage closed to analysis-suitability. SolidCraft's T-spline Surface feature (#446) uses these; it
//! keeps the saved form and the choices.
//!
//! Each side reads its own frame count ([`TSpline::frames`]): the frame points, the edge shares,
//! a split's carry across the frame band and a merge's removal of it are per side, and a side
//! with no frame lines has none of them. With `(p−1)/2` on every side each function computes what
//! it computed when the count came from the degree.
//!
//! # Atlases
//!
//! On an atlas (the `atlas` module) each function reads each chart on its own: a point is a frame
//! point when it is within a sheet side's frame in a chart that holds it, a line two charts share
//! is listed once, a square names its chart and its point is read on that chart's extended chart,
//! and the edge shares run chart by chart (rows of every chart, then columns), each frame point
//! taking its share once from each line through it.
//!
//! A split whose new line reaches a join is one edit with its carry: the line
//! goes on across the join, through the neighbour's face beside it, to that face's far side, and on
//! across the frame band when that far side is a sheet side's edge row, as a split's line does. Its
//! point on the join is the split's; its points on the far side are placed by the split rule
//! (between the points beside them on their line, in the neighbour's own point table), and the
//! neighbour's other points do not move. A carry that ends on another join goes on into the next
//! chart. A merge removes a split and its carries together, unconditionally: a line of a chart that
//! meets a join where the chart across it no longer has a line is removed from the join up to the
//! first point where another line meets it, with the points only it held, whatever they have since
//! become (a line that crossed it there now starts at the crossing, as a T-junction), and so on
//! into the next chart. Squares of two charts are not merged across their join. A merge that
//! leaves a ring fewer than `p + 2` squares round is refused by the ring rule.
//!
//! # Closing to analysis-suitability
//!
//! [`TSpline::closed_to_suitable`]: while an extension along s meets one along t (on an atlas, on a
//! chart's extended chart), the T-junction of the one along s has its line carried across the face
//! beyond it, as refinement's `extend_t_junction` does (Scott, Li, Sederberg, Hughes 2012, §2), and
//! the new point on the face's far side is placed by the split rule: one edit, no refinement, so no
//! point is left without its blending function. Every round adds an edge, so it ends within the
//! grid. The lines added are reported. The surface shifts slightly near them, as on a split.
//!
//! # Star rings
//!
//! The squares of a star point's rings (its 3 × 3 squares in each sector, the `star_atlas` module)
//! are its cluster's: a split of one of them is a *ring split*: every square within two rings
//! of every star point of the cluster is split in four, as one edit with its carries, so the new
//! spacing is `d/2`, the new points are midpoints, the crosses meet across the spokes, the new
//! 3 × 3 rings lie inside the split region and its T-junctions outside them, and rule (Z) holds
//! again. The ring split then closes its own T-junctions in the same edit: only conflicts
//! with an extension from a cage point the edit made are closed, so plain splits elsewhere, which
//! stay unclosed by design, are left as they are. Every edit round a star point counts its real
//! points after it against [`MAX_POINTS`](super::MAX_POINTS).
//!
//! The closure never carries a line into a cluster: where a T-junction's line would cross a
//! square of a star point's rings, it first splits the rings as many times as the line needs, the
//! count taken before anything changes along the line's whole carried path (the `star_atlas`
//! module notes), and refuses early past [`MAX_POINTS`](super::MAX_POINTS). It then reads the cage
//! again. The ring splits are reported.
//! (Extensions are not clipped at the clusters' borders: a line that would enter one is cleared by
//! these ring splits instead.)
//!
//! A merge of a square of a cluster restores its last ring split: the lines at odd multiples
//! of `d` within the two rings of spacing `2d` round each star point go, and with them, when the
//! split's own lines alone do not give the cage back, the lines its closure carried on from there.
//! The merge is taken only when ring-splitting its result again gives this cage's lines back
//! exactly (its points may have moved: the merge drops the split's and keeps the others where they
//! are); any other merge in a cluster is refused, naming the star point.

use std::collections::{BTreeSet, HashMap};

use super::atlas::{same_way, saved_form, turn, Atlas};
use super::refine::extend_t_junction;
use super::star_atlas::{named, SplitReport};
mod refine_atlas;
mod split_two;

pub use split_two::RowCut;

use super::{
    frame_of, grid_domain, invalid, weighted_points, AddedLine, ChartDef, Cut, Dir, Join, Segment,
    Side, SplineError, SplineResult, TMesh, TSpline, MAX_POINTS,
};
use crate::basis::{local_basis, Side as Limit};
use cad_geom::bezier::HPoint;
use cad_geom::interval::gamma;
use cad_values::Vec3;

/// Most grid points the closure to analysis-suitability rebuilds, over all its rounds: a
/// deterministic work limit, as refinement's `MAX_REFINE_STEPS`.
const MAX_CLOSE_WORK: usize = 1 << 26;

/// [`MAX_CLOSE_WORK`] for a cage of several charts, whose rebuilds take longer per point (about half
/// a microsecond each, measured) and whose lines can ask for many ring splits: a few seconds. A line
/// a thousandth of a square from the star point of an eight-sided cage of 24 spans, 12 ring splits,
/// counts 6.9 million.
pub(super) const MAX_ATLAS_WORK: usize = 1 << 23;

/// `points` grid points rebuilt, counted in `work` against `most`; `what` names the job in the
/// refusal past it.
fn count_work(work: &mut usize, points: usize, most: usize, what: &str) -> SplineResult<()> {
    *work = work.saturating_add(points);
    if *work > most {
        return Err(SplineError::TooLarge(format!(
            "{what} needs more than {most} grid points of work"
        )));
    }
    Ok(())
}

/// The closure's job in [`count_work`]'s refusal.
const CLOSING: &str = "closing the cage to analysis-suitability";

/// A square of the cage ([`TSpline::cage_squares`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CageSquare {
    /// The parameter point at its middle: what [`TSpline::split_squares`] and
    /// [`TSpline::merge_squares`] take (with [`CageSquare::chart`], what
    /// [`TSpline::split_squares_in`] and [`TSpline::merge_squares_in`] take).
    pub at: [f64; 2],
    /// The surface's point there.
    pub point: Vec3,
    /// Its outline as vertex indices, in order round it (its corners and any T-junction points on
    /// its sides); on an atlas, sheet-wide points.
    pub outline: Vec<usize>,
    /// The chart it is in, whose parameters `at` is in: 0 on a plain T-spline.
    pub chart: usize,
    /// The star point in whose rings it lies (the lowest, when several): a square of a cluster,
    /// which splits and merges as its cluster's rings.
    pub star: Option<usize>,
}

impl TSpline {
    /// A flat cage over `size` (along x and y, its corner at the origin): `spans` squares each
    /// way, degree `degree` (odd) both ways. Grid line `k` has knot value `k`; the cage shows
    /// `spans + 1` evenly spaced points each way, one square of it a span of the surface. Beyond it
    /// lie the `(degree − 1)/2` frame lines at each side, ended clamped, whose points are hidden
    /// ([`TSpline::frame_vertices`]). Each point sits at its Greville point, the mean of its
    /// blending function's inner knots: the surface is exactly the rectangle, evenly parametrised
    /// (linear precision), and its edge passes through the cage's corners.
    pub fn flat_cage(size: [f64; 2], spans: [usize; 2], degree: usize) -> SplineResult<TSpline> {
        if size.iter().any(|w| !(w.is_finite() && *w > 0.0)) {
            return invalid("a cage's size must be finite and more than 0 each way");
        }
        if spans.contains(&0) || degree % 2 == 0 {
            return invalid("a cage needs at least one span each way and an odd degree");
        }
        let h = (degree - 1) / 2;
        let lines =
            |n: usize| -> Vec<f64> { (0..=n + 2 * h).map(|k| k as f64 - h as f64).collect() };
        let mesh = TMesh::tensor(lines(spans[0]), lines(spans[1]))?;
        let count = mesh.vertices().len();
        let ones = vec![1.0; count];
        let first = TSpline::new(mesh.clone(), [degree; 2], &vec![Vec3::ZERO; count], &ones)?;
        let greville = |k: &[f64]| -> f64 {
            k.get(1..=degree)
                .map_or(0.0, |w| w.iter().sum::<f64>() / degree as f64)
        };
        let points: Vec<Vec3> = (0..count)
            .map(|k| {
                let (gs, gt) = first
                    .local_knots(k)
                    .map_or((0.0, 0.0), |(ks, kt)| (greville(ks), greville(kt)));
                Vec3::new(
                    size[0] * gs / spans[0] as f64,
                    size[1] * gt / spans[1] as f64,
                    0.0,
                )
            })
            .collect();
        TSpline::new(mesh, [degree; 2], &points, &ones)
    }

    /// Whether each vertex is a frame point: on one of a side's frame lines (`(p − 1)/2` at a
    /// sheet side, none at a side to be joined), which the maths needs and the cage the user sees
    /// ends inside. On an atlas, per sheet-wide point: a frame point in any chart that holds it.
    pub fn frame_vertices(&self) -> Vec<bool> {
        let Some(atlas) = self.atlas.as_deref() else {
            return frame_flags(&self.mesh);
        };
        let mut out = vec![false; self.ctrl.len()];
        for (m, ids) in atlas.charts.iter().zip(&atlas.points) {
            for (hidden, &g) in frame_flags(m).into_iter().zip(ids) {
                if let Some(slot) = out.get_mut(g).filter(|_| hidden) {
                    *slot = true;
                }
            }
        }
        out
    }

    /// The cage's lines, as pairs of vertex indices: each cage vertex joined to the next cage
    /// vertex along a run of grid edges to its right and above it. Frame vertices are left out. On
    /// an atlas, pairs of sheet-wide points, chart by chart, a line two charts share listed once.
    pub fn cage_lines(&self) -> Vec<[usize; 2]> {
        let hidden = self.frame_vertices();
        let Some(atlas) = self.atlas.as_deref() else {
            return lines_of(&self.mesh, &hidden, None);
        };
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for (m, ids) in atlas.charts.iter().zip(&atlas.points) {
            for [a, b] in lines_of(m, &hidden, Some(ids.as_slice())) {
                if seen.insert((a.min(b), a.max(b))) {
                    out.push([a, b]);
                }
            }
        }
        out
    }

    /// The squares of the cage: each grid face inside the domain with a parameter area, chart by
    /// chart.
    pub fn cage_squares(&self) -> SplineResult<Vec<CageSquare>> {
        let mut out = Vec::new();
        for chart in 0..self.chart_count() {
            let mesh = self
                .chart_mesh(chart)
                .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
            let ids = self.chart_ids(chart);
            let id = |v: usize| ids.map_or(v, |l| l.get(v).copied().unwrap_or(v));
            let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
            let [ds, dt] = grid_domain(&mesh.grid);
            for f in mesh.faces() {
                let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
                    (ks.get(f.i0), ks.get(f.i1), kt.get(f.j0), kt.get(f.j1))
                else {
                    continue;
                };
                let (s, t) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
                if !(s0 < s1 && t0 < t1 && ds[0] < s && s < ds[1] && dt[0] < t && t < dt[1]) {
                    continue;
                }
                // Round the face: along its bottom, up its right side, back along its top, down
                // its left side.
                let walk = (f.i0..f.i1)
                    .map(|i| (i, f.j0))
                    .chain((f.j0..f.j1).map(|j| (f.i1, j)))
                    .chain((f.i0 + 1..=f.i1).rev().map(|i| (i, f.j1)))
                    .chain((f.j0 + 1..=f.j1).rev().map(|j| (f.i0, j)));
                let outline: Vec<usize> = walk
                    .filter_map(|(i, j)| mesh.vertex_at(i, j))
                    .map(id)
                    .collect();
                out.push(CageSquare {
                    at: [s, t],
                    point: self.eval_in(chart, s, t)?,
                    outline,
                    chart,
                    star: self.square_star(chart, [[s0, s1], [t0, t1]]),
                });
            }
        }
        Ok(out)
    }

    /// The frame points' share of a move of the cage, added to `delta` (one move per vertex, the
    /// frame's own zero). Along a line, the edge of the surface there is, homogeneously,
    /// `N_f·B_f + N_e·B_e + N_i·B_i` with `B = (w·P, w)`: the frame point, the edge point and the one
    /// inside it, weighted by their blending functions at the edge. The frame point's weighted point
    /// moves by `a·ΔB_e + b·ΔB_i` with `a = (1 − N_e)/N_f` and `b = −N_i/N_f`, so the edge's
    /// weighted point moves by `(N_f a + N_e) ΔB_e + (N_f b + N_i) ΔB_i = ΔB_e`: the edge moves
    /// with its edge point and not with the point inside, whatever the weights. A move keeps the
    /// weights, `ΔB = (w·ΔP, 0)`, so the frame point's weight stays and it moves by
    /// `(a·w_e·ΔP_e + b·w_i·ΔP_i)/w_f`. With every weight 1 that is `a·ΔP_e + b·ΔP_i` in the same
    /// floating-point operations as the rule in ordinary points (each `·1` and `/1` exact), so
    /// cages of weights 1 move bit for bit as they did before the rule was homogeneous. Only the
    /// frame points' moves are written back; every other move stays exactly as given. A move, not
    /// a new position: frame points stay where nothing near them moved. Rows first (the side
    /// frames), then every column (the bottom and top frames, and the corners through the side
    /// frames' points). One frame line each side (a cubic); a linear cage has none.
    ///
    /// The rule holds on lines that reach the frame, which includes the lines of a split square on
    /// the cage's edge ([`TSpline::split_squares`] carries them across the frame band). A split one
    /// square in from the edge has lines that stop at its sides, with no frame point: the points of
    /// its side nearer the edge still reach the edge, so moving them moves the edge a little. Each
    /// end of a line reads its own side's frame count; a side with none (a side to be joined) has
    /// no frame point to move. On an atlas `delta` is per sheet-wide point and the charts' rows
    /// come first, then their columns (module notes).
    pub fn edge_shares(&self, delta: &mut [Vec3]) {
        let weight = |k: usize| self.ctrl.get(k).map_or(1.0, |h| h.w);
        let mut moves: Vec<HPoint> = delta
            .iter()
            .enumerate()
            .map(|(k, d)| {
                let w = weight(k);
                HPoint {
                    x: d.x * w,
                    y: d.y * w,
                    z: d.z * w,
                    w: 0.0,
                }
            })
            .collect();
        let touched = self.shares(&mut moves, Share::Rule);
        for (k, ((d, b), t)) in delta.iter_mut().zip(&moves).zip(&touched).enumerate() {
            if t.is_some() {
                *d = b.xyz() / weight(k);
            }
        }
    }

    /// [`TSpline::edge_shares`] on homogeneous changes `delta` of the weighted points (one per
    /// vertex): each frame point's `a·ΔB_e + b·ΔB_i` added to its own, its weight's share too
    /// ([`Share::Rule`]); or, for a rounding bound, the magnitudes `|a|·ΔB_e + |b|·ΔB_i` of
    /// non-negative `delta` ([`Share::Magnitude`]). Per point, whether it took a share: the edge
    /// point of the line it took its last share from (itself a frame point at a corner, whose
    /// share came along a side's frame line).
    pub(super) fn shares(&self, delta: &mut [HPoint], mode: Share) -> Vec<Option<usize>> {
        let mut touched = vec![None; delta.len()];
        let Some(atlas) = self.atlas.as_deref() else {
            let knots = |v: usize, along_s: bool| -> Vec<f64> {
                self.local_knots(v)
                    .map(|(s, t)| if along_s { s.to_vec() } else { t.to_vec() })
                    .unwrap_or_default()
            };
            let mut out = Shares {
                delta,
                touched: &mut touched,
                mode,
                seen: None,
            };
            chart_shares(&self.mesh, None, true, &knots, &mut out);
            chart_shares(&self.mesh, None, false, &knots, &mut out);
            return touched;
        };
        let mut seen = BTreeSet::new();
        let mut out = Shares {
            delta,
            touched: &mut touched,
            mode,
            seen: Some(&mut seen),
        };
        for rows in [true, false] {
            for (c, (m, ids)) in atlas.charts.iter().zip(&atlas.points).enumerate() {
                let knots = |v: usize, along_s: bool| -> Vec<f64> {
                    atlas
                        .blend_in(c, v)
                        .map(|b| if along_s { b.sv.clone() } else { b.tv.clone() })
                        .unwrap_or_default()
                };
                chart_shares(m, Some(ids.as_slice()), rows, &knots, &mut out);
            }
        }
        touched
    }

    /// This T-spline with the squares that hold the parameter points `squares` split in four
    /// through their middles: a cross in each square, ending at its sides, and nowhere else. The
    /// other points stay where they are; the five new ones go on the cage, halfway along each side
    /// of the square (between the points on that side) and at its middle. The surface changes near
    /// the split: the points round it keep their places while their blending functions change.
    ///
    /// A square on the cage's edge has its new line carried on out across the hidden frame band to
    /// the frame line, with a hidden point there (between the frame points beside it): the line
    /// then has a frame point, so the edge keeps following the cage's edge points
    /// ([`TSpline::edge_shares`]), and the frame line has the same knots as the edge line again. No
    /// point the user sees is added. On an atlas the squares are chart 0's
    /// ([`TSpline::split_squares_in`]).
    pub fn split_squares(&self, squares: &[[f64; 2]]) -> SplineResult<TSpline> {
        if self.atlas.is_some() {
            let list: Vec<(usize, [f64; 2])> = squares.iter().map(|&q| (0, q)).collect();
            return self.split_squares_in(&list);
        }
        let mut out = self.clone();
        for &[s, t] in squares {
            out = out.split_square(s, t)?;
        }
        Ok(out)
    }

    /// [`TSpline::split_squares`] with each square named by its chart and the parameter point in
    /// it. A split whose new line reaches a join carries it across (module notes). A square in a
    /// star point's rings splits its cluster's rings ([`TSpline::split_squares_report`]).
    pub fn split_squares_in(&self, squares: &[(usize, [f64; 2])]) -> SplineResult<TSpline> {
        self.split_squares_report(squares).map(|(t, _)| t)
    }

    /// [`TSpline::split_squares_in`] with what it did besides the crosses (module notes, Star
    /// rings). A square in a star point's rings is not split alone: every square within two rings
    /// of every star point of its cluster is split in four (a ring split: the spacing halves, the
    /// new points at the midpoints, the crosses meeting across the spokes), and the cage is closed
    /// to analysis-suitability in the same edit, with any ring splits the closure needs first.
    /// The report names each star point ring-split, once per
    /// ring split, as numbered in the result, and the closure's lines.
    pub fn split_squares_report(
        &self,
        squares: &[(usize, [f64; 2])],
    ) -> SplineResult<(TSpline, SplitReport)> {
        let mut out = self.clone();
        let mut refs: Vec<(usize, usize)> = Vec::new();
        let mut closed = Vec::new();
        let mut work = 0usize;
        for &(chart, [s, t]) in squares {
            let cluster = out.cluster_at(chart, [s, t])?;
            if cluster.is_empty() {
                out = out.split_one(chart, s, t)?;
                continue;
            }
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

    /// One square of chart `chart` split in four, with its carries across joins.
    fn split_one(&self, chart: usize, s: f64, t: f64) -> SplineResult<TSpline> {
        match self.atlas.as_deref() {
            None if chart == 0 => self.split_square(s, t),
            None => invalid(format!("no chart {chart}")),
            Some(atlas) => {
                let mesh = atlas
                    .charts
                    .get(chart)
                    .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
                let mut edits = AtlasEdges::of(self, atlas);
                let e = edits.charts.get_mut(chart).ok_or_else(missing_line)?;
                split_in(e, mesh, s, t)?;
                edits.carry_all()?;
                edits.into_spline()
            }
        }
    }

    /// The ring split of the cluster `stars` (indices into the star list; module notes, Star
    /// rings): every square within two rings of one of its star points split in four, as one edit
    /// with the carries across the joins. Not yet closed to analysis-suitability. Refused past
    /// [`MAX_POINTS`](super::MAX_POINTS), counted on the result.
    pub(super) fn ring_split(&self, stars: &[usize]) -> SplineResult<TSpline> {
        let Some(atlas) = self.atlas.as_deref() else {
            return invalid("a cage of one chart has no star point");
        };
        let mut edits = AtlasEdges::of(self, atlas);
        for (chart, [s, t]) in atlas.ring_split_squares(stars) {
            let mesh = atlas.charts.get(chart).ok_or_else(missing_line)?;
            let e = edits.charts.get_mut(chart).ok_or_else(missing_line)?;
            split_in(e, mesh, s, t)?;
        }
        edits.carry_all()?;
        let out = edits.into_spline()?;
        out.within_points(stars.first().and_then(|&k| self.star_ref(k)))?;
        Ok(out)
    }

    /// A ring split closed in the same edit (module notes, Star rings): only the conflicts of an
    /// extension from a T-junction the edit made are closed (its lines, its closure's, its ring
    /// splits'), so lines elsewhere stay as they were. The split and its closure are counted in
    /// `work`, against [`MAX_ATLAS_WORK`].
    fn ring_split_closed(&self, stars: &[usize], work: &mut usize) -> SplineResult<Closed> {
        let before = self.vertex_set();
        let split = self.ring_split(stars)?;
        count_work(work, split.grid_points(), MAX_ATLAS_WORK, CLOSING)?;
        split.closed_in(Some(&before), work)
    }

    /// Every cage point by its chart and the bits of its parameters there.
    fn vertex_set(&self) -> BTreeSet<(usize, u64, u64)> {
        let mut out = BTreeSet::new();
        for c in 0..self.chart_count() {
            let Some(mesh) = self.chart_mesh(c) else {
                continue;
            };
            for k in 0..mesh.vertices().len() {
                if let Some((s, t)) = mesh.vertex_param(k) {
                    out.insert((c, (s + 0.0).to_bits(), (t + 0.0).to_bits()));
                }
            }
        }
        out
    }

    /// The cage's real point count against [`MAX_POINTS`](super::MAX_POINTS) after an edit that
    /// adds points, naming the star point at the chart corner `star` when the edit was round it.
    pub(super) fn within_points(&self, star: Option<(usize, usize)>) -> SplineResult<()> {
        let n = self.ctrl.len();
        if n <= MAX_POINTS {
            return Ok(());
        }
        let round = star
            .and_then(|(c, corner)| self.point_at_corner(c, corner))
            .map_or_else(String::new, |p| format!(" round {}", named(p, &self.ctrl)));
        Err(SplineError::TooLarge(format!(
            "the squares{round} would need {n} points; the most is {MAX_POINTS}"
        )))
    }

    /// The inverse of the cluster `stars`' last ring split (module notes, Star rings): the split's
    /// lines taken out round each of its star points, and those its
    /// closure carried on beyond them when the split's own lines alone do not give it back. Taken
    /// only when splitting the result again gives this cage back exactly; otherwise refused,
    /// naming the star point.
    fn merge_round(&self, stars: &[usize]) -> SplineResult<TSpline> {
        let refs: Vec<(usize, usize)> = stars.iter().filter_map(|&k| self.star_ref(k)).collect();
        let name = refs
            .first()
            .and_then(|&(c, corner)| self.point_at_corner(c, corner))
            .map_or_else(|| "a star point".to_string(), |p| named(p, &self.ctrl));
        // The structure decides, not the points: the merge drops the split's points wherever
        // they are now, and the points it keeps stay where they are.
        for outward in [false, true] {
            let Ok(coarse) = self.unsplit_rings(stars, outward) else {
                continue;
            };
            let again = coarse
                .stars_by_refs(&refs)
                .and_then(|k| coarse.ring_split_closed(&k, &mut 0));
            if let Ok((again, _, _)) = again {
                if again.chart_defs() == self.chart_defs() && again.joins() == self.joins() {
                    return Ok(coarse);
                }
            }
        }
        invalid(format!(
            "the squares round {name} merge only as the undoing of a ring split there: back to twice their spacing, with the squares round it unsplit"
        ))
    }

    /// The cage with a ring split's lines taken out round each star point of `stars` (module
    /// notes, Star rings), and with `outward` the lines that carry them on beyond.
    fn unsplit_rings(&self, stars: &[usize], outward: bool) -> SplineResult<TSpline> {
        let Some(atlas) = self.atlas.as_deref() else {
            return invalid("a cage of one chart has no star point");
        };
        let mut edits = AtlasEdges::of(self, atlas);
        for &k in stars {
            let Some(star) = atlas.star.stars.get(k) else {
                continue;
            };
            let d = star.d();
            for (c, e) in edits.charts.iter_mut().enumerate() {
                for &[(ps, _), (pt, _)] in atlas.star.places(c, k) {
                    unsplit_around(e, (ps, pt), d, outward);
                }
            }
        }
        for e in &mut edits.charts {
            drop_band_lines(e);
        }
        edits.remove_all()?;
        edits.into_spline()
    }

    fn split_square(&self, s: f64, t: f64) -> SplineResult<TSpline> {
        let mut g = Edges::of(self);
        split_in(&mut g, &self.mesh, s, t)?;
        g.into_spline(self.degree)
    }

    /// This T-spline with the squares that hold the parameter points `squares` made one. They must
    /// be two or more and together make a rectangle; the grid edges inside it go, with the points
    /// on them. Every other point stays where it is, so merging the four quarters of a split
    /// square gives back the grid before the split. On an atlas the squares are chart 0's
    /// ([`TSpline::merge_squares_in`]).
    pub fn merge_squares(&self, squares: &[[f64; 2]]) -> SplineResult<TSpline> {
        if self.atlas.is_some() {
            let list: Vec<(usize, [f64; 2])> = squares.iter().map(|&q| (0, q)).collect();
            return self.merge_squares_in(&list);
        }
        let mut g = Edges::of(self);
        merge_in(&mut g, &self.mesh, squares)?;
        g.into_spline(self.degree)
    }

    /// [`TSpline::merge_squares`] with each square named by its chart and the parameter point in
    /// it. The squares must lie in one chart: squares on both sides of a join are refused, naming
    /// the join. The lines the merge takes out of a join are taken out of the chart across it too,
    /// up to their first crossing (module notes); a merge that leaves a ring too few squares round
    /// is refused, naming the ring.
    pub fn merge_squares_in(&self, squares: &[(usize, [f64; 2])]) -> SplineResult<TSpline> {
        let chart = squares.first().map_or(0, |q| q.0);
        if let Some(&(other, _)) = squares.iter().find(|q| q.0 != chart) {
            return Err(self.across(chart, other));
        }
        // A square in a star point's rings merges its cluster's last ring split back (module
        // notes, Star rings).
        for &(c, at) in squares {
            let cluster = self.cluster_at(c, at)?;
            if !cluster.is_empty() {
                return self.merge_round(&cluster);
            }
        }
        let list: Vec<[f64; 2]> = squares.iter().map(|q| q.1).collect();
        let Some(atlas) = self.atlas.as_deref() else {
            if chart != 0 {
                return invalid(format!("no chart {chart}"));
            }
            return self.merge_squares(&list);
        };
        let mesh = atlas
            .charts
            .get(chart)
            .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
        let mut edits = AtlasEdges::of(self, atlas);
        let e = edits.charts.get_mut(chart).ok_or_else(missing_line)?;
        merge_in(e, mesh, &list)?;
        edits.remove_all()?;
        edits.into_spline()
    }

    /// [`TSpline::merge_squares_in`] on a sheet with attached sides, then their attach rule
    /// ([`TSpline::attach_rule_report`], `sides` as it takes them), as an edit
    /// of an attached sheet is kept; with no side, the merge alone. The rule carries a line that stops inside a side's
    /// band out to the frame, so a merge that takes out only part of a line running across the band
    /// (two squares side by side in the middle of a full grid) gets that part back from it: such a
    /// merge, whose result has this cage's grid (or the grid the rule gives this cage), is refused
    /// with a tip, naming the line, rather than kept as a change that changes nothing.
    pub fn merge_squares_ruled(
        &self,
        squares: &[(usize, [f64; 2])],
        sides: &[(usize, Side, usize)],
    ) -> SplineResult<(TSpline, SplitReport)> {
        let merged = self.merge_squares_in(squares)?;
        if sides.is_empty() {
            return Ok((merged, SplitReport::default()));
        }
        let (ruled, report) = merged.attach_rule_report(sides)?;
        let same = |t: &TSpline| t.chart_defs() == ruled.chart_defs() && t.joins() == ruled.joins();
        if same(self) || self.attach_rule_report(sides).is_ok_and(|(r, _)| same(&r)) {
            return Err(self.unbalanced(squares));
        }
        Ok((ruled, report))
    }

    /// The refusal of a merge the attach rule undoes ([`TSpline::merge_squares_ruled`]), naming the
    /// grid lines inside the squares' rectangle.
    fn unbalanced(&self, squares: &[(usize, [f64; 2])]) -> SplineError {
        let chart = squares.first().map_or(0, |q| q.0);
        let mut lines = Vec::new();
        if let Some(mesh) = self.chart_mesh(chart) {
            let (mut s0, mut s1, mut t0, mut t1) = (
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
            );
            for &(_, [s, t]) in squares {
                if let Ok([[a, b], [c, d]]) = square_values(mesh, s, t) {
                    s0 = s0.min(a);
                    s1 = s1.max(b);
                    t0 = t0.min(c);
                    t1 = t1.max(d);
                }
            }
            let inside = |k: &[f64], lo: f64, hi: f64| -> Vec<f64> {
                let mut v: Vec<f64> = k.iter().copied().filter(|&x| lo < x && x < hi).collect();
                v.dedup();
                v
            };
            lines.extend(
                inside(mesh.s_knots(), s0, s1)
                    .into_iter()
                    .map(|x| format!("s = {x}")),
            );
            lines.extend(
                inside(mesh.t_knots(), t0, t1)
                    .into_iter()
                    .map(|y| format!("t = {y}")),
            );
        }
        let at = if lines.is_empty() {
            String::new()
        } else {
            format!(" (at {})", lines.join(", "))
        };
        let of = if self.chart_count() > 1 {
            format!(" of chart {chart}")
        } else {
            String::new()
        };
        SplineError::Invalid(format!(
            "these squares can't be merged on their own: the line between them{at}{of} runs on across the sheet, through an attached side's band, and removing only this part would leave it unbalanced. Tip: pick the squares on both sides of the whole line, or merge squares that a split made."
        ))
    }

    /// The refusal of a merge of squares in charts `a` and `b`, naming the join between them.
    fn across(&self, a: usize, b: usize) -> SplineError {
        let join = self
            .joins()
            .iter()
            .find(|j| (j.a.0 == a && j.b.0 == b) || (j.a.0 == b && j.b.0 == a));
        match join {
            Some(j) => SplineError::Invalid(format!(
                "the squares to merge lie on both sides of the join between chart {}'s side {:?} and chart {}'s side {:?}; squares are merged within one chart",
                j.a.0, j.a.1, j.b.0, j.b.1
            )),
            None => SplineError::Invalid(format!(
                "the squares to merge lie in charts {a} and {b}; squares are merged within one chart"
            )),
        }
    }

    /// The same surface exactly with every grid line carried across the whole grid (knot
    /// insertion keeps a spline): a regular mesh, one tensor surface. If the lines cannot be
    /// carried across, this T-spline as it is. An atlas is one tensor per chart, made on each
    /// chart's extended chart ([`TSpline::sheet_faces`]), so it comes back as it is.
    #[must_use]
    pub fn as_one_tensor(&self) -> TSpline {
        if self.atlas.is_some() || self.mesh.is_regular() {
            return self.clone();
        }
        let [ds, dt] = self.domain();
        let (ks, kt) = (self.mesh.s_knots(), self.mesh.t_knots());
        let (Some(&sa), Some(&sb), Some(&ta), Some(&tb)) =
            (ks.first(), ks.last(), kt.first(), kt.last())
        else {
            return self.clone();
        };
        let inside = |k: &[f64], d: [f64; 2]| -> Vec<f64> {
            let mut v: Vec<f64> = k
                .iter()
                .copied()
                .filter(|x| d[0] < *x && *x < d[1])
                .collect();
            v.dedup();
            v
        };
        let cuts: Vec<Cut> = inside(ks, ds)
            .into_iter()
            .map(|s| Cut::S { s, t0: ta, t1: tb })
            .chain(
                inside(kt, dt)
                    .into_iter()
                    .map(|t| Cut::T { t, s0: sa, s1: sb }),
            )
            .collect();
        self.refine(&cuts)
            .ok()
            .filter(|r| r.mesh.is_regular())
            .unwrap_or_else(|| self.clone())
    }

    /// This T-spline closed to analysis-suitability (module notes), with the
    /// lines it added in the order it added them: itself and none when it is suitable already. A
    /// cage that cannot be closed is refused, naming the cause.
    pub fn closed_to_suitable(&self) -> SplineResult<(TSpline, Vec<AddedLine>)> {
        self.close_report(None).map(|(t, added, _)| (t, added))
    }

    /// [`TSpline::closed_to_suitable`] with the ring splits it made first where a line it carries
    /// would cross a cluster (module notes, Star rings): the report names
    /// their star points, once per ring split, as numbered in the result, and the lines added.
    pub fn closed_to_suitable_report(&self) -> SplineResult<(TSpline, SplitReport)> {
        let (out, closed, refs) = self.close_report(None)?;
        let round_star = refs
            .iter()
            .filter_map(|&(c, corner)| out.point_at_corner(c, corner))
            .collect();
        Ok((out, SplitReport { round_star, closed }))
    }

    /// The closure, its lines and the star points of its ring splits by their first chart corners.
    /// With `own` (the cage points before an edit), only conflicts of an extension from a T-junction
    /// that is no such point are closed, that T-junction's line carried: the edit's own.
    pub(super) fn close_report(
        &self,
        own: Option<&BTreeSet<(usize, u64, u64)>>,
    ) -> SplineResult<Closed> {
        self.closed_in(own, &mut 0)
    }

    /// [`TSpline::close_report`] counted in the caller's `work`.
    fn closed_in(
        &self,
        own: Option<&BTreeSet<(usize, u64, u64)>>,
        work: &mut usize,
    ) -> SplineResult<Closed> {
        match self.close_counted(own, work, true)? {
            Ok(closed) => Ok(closed),
            // With ring splits made in place, the closure never stops for them.
            Err(_) => invalid("a closure stopped for ring splits it was asked to make"),
        }
    }

    /// [`TSpline::close_report`] on a work count shared with the caller (`work`, the grid points
    /// rebuilt, against `MAX_CLOSE_WORK`, on an atlas `MAX_ATLAS_WORK`). With `rings` false it does not make the ring splits
    /// itself: where a line it carries would cross a cluster it stops, before anything changes, with
    /// the cluster's star points (by their first chart corners) and the number of ring splits that
    /// clear the line, for a caller that must make them on another cage (a refinement's, whose
    /// points are not yet the sheet's).
    pub(super) fn close_counted(
        &self,
        own: Option<&BTreeSet<(usize, u64, u64)>>,
        work: &mut usize,
        rings: bool,
    ) -> SplineResult<CloseOutcome> {
        let mut out = self.clone();
        let mut added = Vec::new();
        let mut refs = Vec::new();
        let most = if self.atlas.is_some() {
            MAX_ATLAS_WORK
        } else {
            MAX_CLOSE_WORK
        };
        // A counted work limit, as refinement's (`MAX_CLOSE_WORK`): each round rebuilds the cage, so
        // it counts the grid points rebuilt. On one chart a round adds at least one of the
        // `2·ns·nt` unit edges and no line, so there are at most `2·ns·nt` rounds of `ns·nt` points
        // each; on an atlas a carry may add lines, and a ring split many, so the count, not a round
        // bound, ends it.
        let stars = self
            .atlas
            .as_deref()
            .is_some_and(|a| !a.star.stars.is_empty());
        loop {
            let found = match own {
                None => out.first_conflict(),
                Some(before) => out.own_conflict(before),
            };
            let Some((chart, from)) = found else {
                return Ok(Ok((out, added, refs)));
            };
            count_work(work, out.grid_points(), most, CLOSING)?;
            if let Some((cluster, k)) = out.forced_ring_splits(chart, from)? {
                let names: Vec<(usize, usize)> =
                    cluster.iter().filter_map(|&j| out.star_ref(j)).collect();
                if !rings {
                    return Ok(Err((names, k)));
                }
                for _ in 0..k {
                    let now = out.stars_by_refs(&names)?;
                    out = out.ring_split(&now).map_err(unclosable)?;
                    // each rebuilds the whole atlas, so each is counted, not the round alone
                    count_work(work, out.grid_points(), most, CLOSING)?;
                    refs.extend(names.iter().copied());
                }
                continue;
            }
            out = out
                .close_once(chart, from, &mut added)
                .map_err(unclosable)?;
            if stars {
                out.within_points(refs.first().copied())?;
            }
        }
    }

    /// The first conflict on any chart's extended chart one of whose extensions comes from a
    /// T-junction not among `before` (by chart and parameters), and that T-junction.
    fn own_conflict(
        &self,
        before: &BTreeSet<(usize, u64, u64)>,
    ) -> Option<(usize, (usize, usize))> {
        let atlas = self.atlas.as_deref()?;
        for e in &atlas.ext {
            for (sx, tx) in e.spline.mesh.conflict_pairs(self.degree) {
                for x in [sx, tx] {
                    let Some((c, (i, j))) = e.own(x.from) else {
                        continue;
                    };
                    let Some(g) = atlas.charts.get(c).map(|m| &m.grid) else {
                        continue;
                    };
                    let (Some(&s), Some(&t)) = (g.s.get(i), g.t.get(j)) else {
                        continue;
                    };
                    if !before.contains(&(c, (s + 0.0).to_bits(), (t + 0.0).to_bits())) {
                        return Some((c, (i, j)));
                    }
                }
            }
        }
        None
    }

    /// The ring splits a carry needs: when the line the closure would carry from the T-junction
    /// `from` of
    /// chart `chart`, along its whole path through the joins, crosses squares of a cluster, the
    /// cluster and the ring splits that clear it, counted before anything changes (the
    /// `star_atlas` module notes). The carry is made on a copy of the grids and every chart's edges
    /// are read: an edge inside a square can only be the carry's, since a square is a face.
    fn forced_ring_splits(
        &self,
        chart: usize,
        from: (usize, usize),
    ) -> SplineResult<Option<(Vec<usize>, usize)>> {
        let Some(atlas) = self.atlas.as_deref() else {
            return Ok(None);
        };
        if atlas.star.stars.is_empty() {
            return Ok(None);
        }
        let (Closing::Atlas(edits), _) = self.closing(chart, from).map_err(unclosable)? else {
            return Ok(None);
        };
        self.ring_splits_in(atlas, &edits)
    }

    /// The ring splits' count for an edit not yet built (`edits`, this atlas's grids changed): the
    /// first edge of
    /// any chart inside a square of a star point's rings (an edge inside a square can only be the
    /// edit's, since a square is a face), the cluster it enters and the ring splits that clear its
    /// line, counted before anything changes (the `star_atlas` module notes).
    fn ring_splits_in(
        &self,
        atlas: &Atlas,
        edits: &AtlasEdges,
    ) -> SplineResult<Option<(Vec<usize>, usize)>> {
        for (c, e) in edits.charts.iter().enumerate() {
            let rings = atlas.ring_squares(c);
            if rings.is_empty() {
                continue;
            }
            let value = |k: &[f64], x: usize| k.get(x).copied().unwrap_or(f64::NAN);
            let inside = |r: &[[f64; 2]; 2], row: bool, w: f64, [a, b]: [f64; 2]| {
                let ([lo, hi], [p, q]) = if row { (r[1], r[0]) } else { (r[0], r[1]) };
                lo < w && w < hi && p < b && a < q
            };
            let pieces =
                e.h.iter()
                    .map(|&(i, j)| {
                        (
                            true,
                            (value(&e.t, j), value(&e.et, j)),
                            [value(&e.s, i), value(&e.s, i + 1)],
                        )
                    })
                    .chain(e.v.iter().map(|&(i, j)| {
                        (
                            false,
                            (value(&e.s, i), value(&e.es, i)),
                            [value(&e.t, j), value(&e.t, j + 1)],
                        )
                    }));
            for (row, (w, ew), range) in pieces {
                if rings.iter().any(|r| inside(r, row, w, range)) {
                    if let Some(found) =
                        atlas.ring_splits_for(&self.ctrl, c, row, (w, ew), range)?
                    {
                        return Ok(Some(found));
                    }
                }
            }
        }
        Ok(None)
    }

    /// The grid points of every chart and, on an atlas, of every extended chart: what a rebuild
    /// makes.
    pub(super) fn grid_points(&self) -> usize {
        let size = |m: &TMesh| m.grid.ns() * m.grid.nt();
        match self.atlas.as_deref() {
            None => size(&self.mesh),
            Some(a) => a
                .charts
                .iter()
                .map(size)
                .chain(a.ext.iter().map(|e| size(&e.spline.mesh)))
                .sum(),
        }
    }

    /// The first T-junction (its chart and its grid point there) whose extension along s meets an
    /// extension along t. On an atlas, the first found on any chart's extended chart, mapped back
    /// through the block that holds it: the same conflicts [`TSpline::is_analysis_suitable`] reads
    /// (module notes).
    fn first_conflict(&self) -> Option<(usize, (usize, usize))> {
        let Some(atlas) = self.atlas.as_deref() else {
            return self.mesh.conflict(self.degree).map(|e| (0, e.from));
        };
        atlas.ext.iter().find_map(|e| {
            let found = e.spline.mesh.conflict(self.degree)?;
            e.own(found.from)
        })
    }

    /// One round of the closure: the T-junction at `from` in chart `chart` has its line carried
    /// across the face beyond it, the new point placed by the split rule.
    fn close_once(
        &self,
        chart: usize,
        from: (usize, usize),
        added: &mut Vec<AddedLine>,
    ) -> SplineResult<TSpline> {
        let (edit, line) = self.closing(chart, from)?;
        added.push(line);
        match edit {
            Closing::One(e) => e.into_spline(self.degree),
            Closing::Atlas(edits) => edits.into_spline(),
        }
    }

    /// One round of the closure as an edit not yet built, with the line it adds: on an atlas
    /// carried across the joins.
    fn closing(&self, chart: usize, from: (usize, usize)) -> SplineResult<(Closing, AddedLine)> {
        let mesh = self
            .chart_mesh(chart)
            .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
        let before = &mesh.grid;
        let mut grid = before.clone();
        extend_t_junction(&mut grid, from);
        let (ns, nt) = (grid.ns(), grid.nt());
        let rows: Vec<(usize, usize)> = (0..nt)
            .flat_map(|j| (0..ns.saturating_sub(1)).map(move |i| (i, j)))
            .filter(|&(i, j)| grid.h(i, j) && !before.h(i, j))
            .collect();
        let cols: Vec<(usize, usize)> = (0..ns)
            .flat_map(|i| (0..nt.saturating_sub(1)).map(move |j| (i, j)))
            .filter(|&(i, j)| grid.v(i, j) && !before.v(i, j))
            .collect();
        let value = |k: &[f64], x: usize| k.get(x).copied().unwrap_or(f64::NAN);
        let line = match (rows.first(), rows.last(), cols.first(), cols.last()) {
            (Some(&(i0, j)), Some(&(i1, _)), None, None) => AddedLine {
                chart,
                along: Dir::S,
                at: value(&grid.t, j),
                range: [value(&grid.s, i0), value(&grid.s, i1 + 1)],
            },
            (None, None, Some(&(i, j0)), Some(&(_, j1))) => AddedLine {
                chart,
                along: Dir::T,
                at: value(&grid.s, i),
                range: [value(&grid.t, j0), value(&grid.t, j1 + 1)],
            },
            _ => return invalid("a T-junction's line carried across its face adds no one line"),
        };
        let extended = TMesh::from_grid(grid)?;
        let along_rows = !rows.is_empty();
        // The new edges, and each new vertex's point by the split rule along the line it was on.
        let place = |e: &mut Edges| -> SplineResult<()> {
            e.h.extend(rows.iter().copied());
            e.v.extend(cols.iter().copied());
            let mut fresh = Vec::new();
            for &(i, j) in extended.vertices() {
                let (Some(&a), Some(&b)) = (e.s.get(i), e.t.get(j)) else {
                    continue;
                };
                if e.at.contains_key(&key(a, b)) {
                    continue;
                }
                let p = if along_rows {
                    e.along_column(a, b)?
                } else {
                    e.along_row(b, a)?
                };
                fresh.push((key(a, b), p));
            }
            e.at.extend(fresh);
            Ok(())
        };
        match self.atlas.as_deref() {
            None => {
                let mut e = Edges::of(self);
                place(&mut e)?;
                Ok((Closing::One(e), line))
            }
            Some(atlas) => {
                let mut edits = AtlasEdges::of(self, atlas);
                let e = edits.charts.get_mut(chart).ok_or_else(missing_line)?;
                place(e)?;
                edits.carry_all()?;
                Ok((Closing::Atlas(edits), line))
            }
        }
    }
}

/// One round of the closure, not yet built.
enum Closing {
    One(Edges),
    Atlas(AtlasEdges),
}

/// Take a ring split's lines out round the star point at `(ps, pt)` of spacing `d` (module notes,
/// Star rings): every edge on a line at an odd multiple of `d` from it, within `4 d` of it (the two
/// rings, of spacing `2 d`, that the split split) and, `outward`, the edges that carry such a line
/// on from there, as the closure carried it. The lines' places are read to a quarter of the
/// spacing: every line there lies on the spacing's grid (rule (Z) before the split), so this is a
/// classification of grid lines, not a tolerance.
fn unsplit_around(e: &mut Edges, (ps, pt): (f64, f64), d: f64, outward: bool) {
    let fine = |x: f64, p: f64| {
        let r = (x - p) / d;
        let k = r.round();
        (r - k).abs() <= 0.25 && ((k.abs() - 1.0).abs() < 0.5 || (k.abs() - 3.0).abs() < 0.5)
    };
    let near = |x: f64, p: f64| (x - p).abs() <= 4.25 * d;
    let close = |x: f64, y: f64| (x - y).abs() <= 0.25 * d;
    let (s, t) = (e.s.clone(), e.t.clone());
    let at = |k: &[f64], i: usize| k.get(i).copied().unwrap_or(f64::NAN);
    e.h.retain(|&(i, j)| !(fine(at(&t, j), pt) && near(at(&s, i), ps) && near(at(&s, i + 1), ps)));
    e.v.retain(|&(i, j)| !(fine(at(&s, i), ps) && near(at(&t, j), pt) && near(at(&t, j + 1), pt)));
    if !outward {
        return;
    }
    for j in (0..t.len()).filter(|&j| fine(at(&t, j), pt)) {
        if let Some(i) = (0..s.len()).find(|&i| close(at(&s, i), ps + 4.0 * d)) {
            let mut x = i;
            while e.h.remove(&(x, j)) {
                x += 1;
            }
        }
        if let Some(i) = (0..s.len()).find(|&i| close(at(&s, i), ps - 4.0 * d)) {
            let mut x = i;
            while x > 0 && e.h.remove(&(x - 1, j)) {
                x -= 1;
            }
        }
    }
    for i in (0..s.len()).filter(|&i| fine(at(&s, i), ps)) {
        if let Some(j) = (0..t.len()).find(|&j| close(at(&t, j), pt + 4.0 * d)) {
            let mut y = j;
            while e.v.remove(&(i, y)) {
                y += 1;
            }
        }
        if let Some(j) = (0..t.len()).find(|&j| close(at(&t, j), pt - 4.0 * d)) {
            let mut y = j;
            while y > 0 && e.v.remove(&(i, y - 1)) {
                y -= 1;
            }
        }
    }
}

/// A closure's refusal, naming what it was doing.
fn unclosable(e: SplineError) -> SplineError {
    let say = |m: String| format!("the cage cannot be closed to analysis-suitability: {m}");
    match e {
        SplineError::Invalid(m) => SplineError::Invalid(say(m)),
        SplineError::Unsupported(m) => SplineError::Unsupported(say(m)),
        SplineError::TooLarge(m) => SplineError::TooLarge(say(m)),
    }
}

/// Whether each vertex of a chart is a frame point ([`TSpline::frame_vertices`]).
fn frame_flags(mesh: &TMesh) -> Vec<bool> {
    let [s0, s1, t0, t1] = mesh.grid.frames;
    let (ns, nt) = (mesh.grid.ns(), mesh.grid.nt());
    mesh.vertices()
        .iter()
        .map(|&(i, j)| i < s0 || i + s1 >= ns || j < t0 || j + t1 >= nt)
        .collect()
}

/// A chart's cage lines ([`TSpline::cage_lines`]), as pairs of sheet-wide points when `ids` gives
/// its vertices' points; `hidden` is per sheet-wide point.
fn lines_of(mesh: &TMesh, hidden: &[bool], ids: Option<&[usize]>) -> Vec<[usize; 2]> {
    let id = |k: usize| ids.map_or(k, |l| l.get(k).copied().unwrap_or(k));
    let shown = |k: usize| !hidden.get(id(k)).copied().unwrap_or(true);
    let (ns, nt) = (mesh.grid.ns(), mesh.grid.nt());
    let mut out = Vec::new();
    for (k, &(i, j)) in mesh.vertices().iter().enumerate() {
        if !shown(k) {
            continue;
        }
        let mut x = i;
        while x + 1 < ns && mesh.row_edge(x, j) {
            x += 1;
            if let Some(v) = mesh.vertex_at(x, j) {
                if shown(v) {
                    out.push([id(k), id(v)]);
                }
                break;
            }
        }
        let mut y = j;
        while y + 1 < nt && mesh.column_edge(i, y) {
            y += 1;
            if let Some(v) = mesh.vertex_at(i, y) {
                if shown(v) {
                    out.push([id(k), id(v)]);
                }
                break;
            }
        }
    }
    out
}

/// How [`TSpline::shares`] adds a frame point's share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Share {
    /// The rule: `a·ΔB_e + b·ΔB_i`.
    Rule,
    /// The magnitudes `|a|·ΔB_e + |b|·ΔB_i` of non-negative changes, which bound the rule's terms.
    Magnitude,
}

/// What a pass of [`TSpline::shares`] writes: the changes, which points took a share (from which
/// edge point), how, and on an atlas the frame points that have taken their share from a line
/// through an edge point.
struct Shares<'a> {
    delta: &'a mut [HPoint],
    touched: &'a mut [Option<usize>],
    mode: Share,
    seen: Option<&'a mut BTreeSet<(usize, usize)>>,
}

/// One pass of [`TSpline::shares`] over a chart: its rows inside the frames, along s (`rows`), or
/// every column, along t. `knots(v, along_s)` gives vertex `v`'s local knots along the line; `ids`
/// maps the chart's vertices to the sheet-wide points the changes are indexed by.
fn chart_shares(
    mesh: &TMesh,
    ids: Option<&[usize]>,
    rows: bool,
    knots: &dyn Fn(usize, bool) -> Vec<f64>,
    out: &mut Shares<'_>,
) {
    let [s0, s1, t0, t1] = mesh.grid.frames;
    let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
    let (ns, nt) = (ks.len(), kt.len());
    let id = |v: usize| ids.map_or(v, |l| l.get(v).copied().unwrap_or(v));
    if rows {
        let local = |v: usize| knots(v, true);
        for j in t0..nt.saturating_sub(t1) {
            let row: Vec<(usize, usize, usize)> = (0..ns)
                .filter_map(|i| mesh.vertex_at(i, j).map(|v| (i, v, id(v))))
                .collect();
            edge_share_line(&row, [s0, s1], ks, &local, out);
        }
    } else {
        let local = |v: usize| knots(v, false);
        for i in 0..ns {
            let column: Vec<(usize, usize, usize)> = (0..nt)
                .filter_map(|j| mesh.vertex_at(i, j).map(|v| (j, v, id(v))))
                .collect();
            edge_share_line(&column, [t0, t1], kt, &local, out);
        }
    }
}

/// The frame points at both ends of one line, given as its vertices `(line index, vertex, point)`
/// in order (`vertex` for its local knots, `point` its index in the changes), with `frames[0]`
/// frame lines at its low end and `frames[1]` at its high end of the lines `knots`; `local` gives
/// a vertex's local knots along the line. An end with one frame line (a cubic's sheet side): its
/// point takes the share [`TSpline::edge_shares`] says, once per frame and edge point when `seen`
/// keeps count. An end with none (a linear cage, or a side to be joined) has no frame point.
fn edge_share_line(
    line: &[(usize, usize, usize)],
    frames: [usize; 2],
    knots: &[f64],
    local: &dyn Fn(usize) -> Vec<f64>,
    out: &mut Shares<'_>,
) {
    let n = knots.len();
    if n < 3 {
        return;
    }
    let [low, high_frames] = frames;
    for (h, high) in [(low, false), (high_frames, true)] {
        if h != 1 {
            continue;
        }
        let edge_line = if high { n - 1 - h } else { h };
        let Some(e) = line.iter().position(|&(x, _, _)| x == edge_line) else {
            continue;
        };
        let frame_line = if high { edge_line + 1 } else { edge_line - 1 };
        let frame = line
            .iter()
            .find(|&&(x, _, _)| x == frame_line)
            .map(|&(_, v, p)| (v, p));
        let inner = if high {
            e.checked_sub(1).and_then(|i| line.get(i))
        } else {
            line.get(e + 1)
        };
        let (
            Some((frame, frame_at)),
            Some(&(_, inner, inner_at)),
            Some(&(_, edge, edge_at)),
            Some(&u),
        ) = (frame, inner, line.get(e), knots.get(edge_line))
        else {
            continue;
        };
        if let Some(seen) = out.seen.as_deref_mut() {
            if !seen.insert((frame_at, edge_at)) {
                continue;
            }
        }
        let side = if high { Limit::Left } else { Limit::Right };
        let value = |v: usize| {
            local_basis(&local(v), u, side, 0)
                .first()
                .copied()
                .unwrap_or(0.0)
        };
        let (nf, ne, ni) = (value(frame), value(edge), value(inner));
        if !(nf > 0.0) {
            continue;
        }
        let at = |v: usize| out.delta.get(v).copied().unwrap_or(HPoint::ZERO);
        let share = match out.mode {
            Share::Rule => at(edge_at) * ((1.0 - ne) / nf) - at(inner_at) * (ni / nf),
            Share::Magnitude => {
                at(edge_at) * ((1.0 - ne) / nf).abs() + at(inner_at) * (ni / nf).abs()
            }
        };
        if let Some(d) = out.delta.get_mut(frame_at) {
            *d += share;
        }
        if let Some(t) = out.touched.get_mut(frame_at) {
            *t = Some(edge_at);
        }
    }
}

/// Split the square of `mesh` that holds `(s, t)` in four in the grid `g` ([`TSpline::split_squares`]).
fn split_in(g: &mut Edges, mesh: &TMesh, s: f64, t: f64) -> SplineResult<()> {
    cut_in(g, mesh, s, t, None)
}

/// Cut the square of `mesh` that holds `(s, t)` through its middle in the grid `g`: in four with
/// `only` none ([`TSpline::split_squares`]), else in two by the one line along `only` (a row for
/// [`Dir::S`], [`TSpline::split_squares_in_two`]). Each line ends at the square's sides, its new
/// points halfway along them (between the points on that side), and the cross's middle point
/// halfway up its column; on the cage's edge a line goes on across the frame band. The four-way
/// cut makes its points, lines and band edges in the order it always has.
fn cut_in(g: &mut Edges, mesh: &TMesh, s: f64, t: f64, only: Option<Dir>) -> SplineResult<()> {
    let [[s0, s1], [t0, t1]] = square_values(mesh, s, t)?;
    let (sm, tm) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
    // A column at the middle s (running along t), a row at the middle t.
    let (column, row) = (only != Some(Dir::S), only != Some(Dir::T));
    // The new points, from the cage before the cuts.
    let mut fresh = Vec::new();
    let mut ends = None;
    if column {
        let (bottom, top) = (g.along_row(t0, sm)?, g.along_row(t1, sm)?);
        fresh.extend([((sm, t0), bottom), ((sm, t1), top)]);
        ends = Some((bottom, top));
    }
    if row {
        let (left, right) = (g.along_column(s0, tm)?, g.along_column(s1, tm)?);
        fresh.extend([((s0, tm), left), ((s1, tm), right)]);
    }
    if let (Some((bottom, top)), true) = (ends, row) {
        fresh.push(((sm, tm), lerp(bottom, top, (tm - t0) / (t1 - t0))));
    }
    let x = if column { Some(g.insert_s(sm)?) } else { None };
    let y = if row { Some(g.insert_t(tm)?) } else { None };
    let (i0, i1, j0, j1) = (
        g.s_index(s0)?,
        g.s_index(s1)?,
        g.t_index(t0)?,
        g.t_index(t1)?,
    );
    if let Some(x) = x {
        g.v.extend((j0..j1).map(|j| (x, j)));
    }
    if let Some(y) = y {
        g.h.extend((i0..i1).map(|i| (i, y)));
    }
    for ((a, b), point) in fresh {
        g.at.entry(key(a, b)).or_insert(point);
    }
    // On the cage's edge, the new line goes on across the frame band of that side (a side
    // with no frame lines has no band). Each entry: a column (its line, the row k) or a row.
    let [s0f, s1f, t0f, t1f] = g.frames;
    let (ns, nt) = (g.s.len(), g.t.len());
    let mut band = Vec::new();
    if let Some(x) = x {
        if t0f > 0 && j0 == t0f {
            band.extend((0..j0).map(|j| (true, x, j)));
        }
        if t1f > 0 && j1 + 1 + t1f == nt {
            band.extend((j1..nt - 1).map(|j| (true, x, j)));
        }
    }
    if let Some(y) = y {
        if s0f > 0 && i0 == s0f {
            band.extend((0..i0).map(|i| (false, y, i)));
        }
        if s1f > 0 && i1 + 1 + s1f == ns {
            band.extend((i1..ns - 1).map(|i| (false, y, i)));
        }
    }
    for (in_column, line, k) in band {
        // A column edge from row k to k + 1, or a row edge from column k to k + 1; the point at
        // its far end from the cage, on the frame line.
        let (far, point) = if in_column {
            let far = if k < j0 { k } else { k + 1 };
            let tf = g.t.get(far).copied().ok_or_else(missing_line)?;
            g.v.insert((line, k));
            ((sm, tf), g.along_row(tf, sm)?)
        } else {
            let far = if k < i0 { k } else { k + 1 };
            let sf = g.s.get(far).copied().ok_or_else(missing_line)?;
            g.h.insert((k, line));
            ((sf, tm), g.along_column(sf, tm)?)
        };
        g.at.entry(key(far.0, far.1)).or_insert(point);
    }
    Ok(())
}

/// Merge the squares of `mesh` that hold the points `squares` in the grid `g`
/// ([`TSpline::merge_squares`]).
fn merge_in(g: &mut Edges, mesh: &TMesh, squares: &[[f64; 2]]) -> SplineResult<()> {
    let mut rects: Vec<[[f64; 2]; 2]> = Vec::with_capacity(squares.len());
    for &[s, t] in squares {
        let r = square_values(mesh, s, t)?;
        if !rects.contains(&r) {
            rects.push(r);
        }
    }
    let lo = |f: fn(&[[f64; 2]; 2]) -> f64| rects.iter().map(f).fold(f64::INFINITY, f64::min);
    let hi = |f: fn(&[[f64; 2]; 2]) -> f64| rects.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    let (s0, s1) = (lo(|r| r[0][0]), hi(|r| r[0][1]));
    let (t0, t1) = (lo(|r| r[1][0]), hi(|r| r[1][1]));
    let area: f64 = rects
        .iter()
        .map(|r| (r[0][1] - r[0][0]) * (r[1][1] - r[1][0]))
        .sum();
    let whole = (s1 - s0) * (t1 - t0);
    if rects.len() < 2 || (area - whole).abs() > 1e-9 * whole {
        return invalid("the squares to merge must be two or more that make one rectangle");
    }
    let (ks, kt) = (g.s.clone(), g.t.clone());
    let at = |k: &[f64], i: usize| k.get(i).copied().unwrap_or(f64::NAN);
    g.h.retain(|&(i, j)| {
        !(t0 < at(&kt, j) && at(&kt, j) < t1 && s0 <= at(&ks, i) && at(&ks, i + 1) <= s1)
    });
    g.v.retain(|&(i, j)| {
        !(s0 < at(&ks, i) && at(&ks, i) < s1 && t0 <= at(&kt, j) && at(&kt, j + 1) <= t1)
    });
    drop_band_lines(g);
    Ok(())
}

/// A split's line carried across the frame band goes with the line it carried on: every line
/// whose edges all lie in frame bands goes. Each end of a line reads its own side's band.
fn drop_band_lines(g: &mut Edges) {
    let [s0f, s1f, t0f, t1f] = g.frames;
    let (ns, nt) = (g.s.len(), g.t.len());
    let only_band = |edges: &BTreeSet<(usize, usize)>, column: bool| -> BTreeSet<usize> {
        // An edge's line, and its place along that line.
        let split = |e: &(usize, usize)| if column { (e.0, e.1) } else { (e.1, e.0) };
        let (n, lo, hi) = if column {
            (nt, t0f, t1f)
        } else {
            (ns, s0f, s1f)
        };
        let lines: BTreeSet<usize> = edges.iter().map(|e| split(e).0).collect();
        lines
            .into_iter()
            .filter(|&l| {
                edges
                    .iter()
                    .map(split)
                    .filter(|e| e.0 == l)
                    .all(|(_, along)| along < lo || along + 1 + hi >= n)
            })
            .collect()
    };
    let (columns, rows) = (only_band(&g.v, true), only_band(&g.h, false));
    g.v.retain(|e| !columns.contains(&e.0));
    g.h.retain(|e| !rows.contains(&e.1));
}

/// The parameter rectangle `[[s0, s1], [t0, t1]]` of the grid face that holds `(s, t)` strictly
/// inside.
fn square_values(mesh: &TMesh, s: f64, t: f64) -> SplineResult<[[f64; 2]; 2]> {
    let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
    mesh.faces()
        .into_iter()
        .find_map(|f| {
            let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
                (ks.get(f.i0), ks.get(f.i1), kt.get(f.j0), kt.get(f.j1))
            else {
                return None;
            };
            (s0 < s && s < s1 && t0 < t && t < t1).then_some([[s0, s1], [t0, t1]])
        })
        .ok_or_else(|| {
            SplineError::Invalid(format!(
                "no grid square holds the parameter point ({s}, {t}) inside it"
            ))
        })
}

fn missing_line() -> SplineError {
    SplineError::Invalid("a grid line is missing".into())
}

/// A point and weight in proportion `f` of the way from `a` to `b`.
fn lerp(a: (Vec3, f64), b: (Vec3, f64), f: f64) -> (Vec3, f64) {
    (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
}

/// A parameter point as a key (knot values are shared, so equal points have equal bits).
fn key(s: f64, t: f64) -> (u64, u64) {
    ((s + 0.0).to_bits(), (t + 0.0).to_bits())
}

/// The point at `x` between the nearest of `on` (positions along a line, with their points)
/// below and above it.
fn between(on: &[(f64, (Vec3, f64))], x: f64) -> SplineResult<(Vec3, f64)> {
    let below = on
        .iter()
        .filter(|(a, _)| *a <= x)
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let above = on
        .iter()
        .filter(|(a, _)| *a >= x)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match (below, above) {
        (Some(&(a, pa)), Some(&(b, pb))) if b > a => Ok(lerp(pa, pb, (x - a) / (b - a))),
        (Some(&(_, pa)), Some(_)) => Ok(pa),
        _ => invalid("a split's side has no points on both ends"),
    }
}

/// The grid as a split or a merge changes it: the knot values of its lines, the unit edges present
/// (row edge `(i, j)` from line `i` to `i + 1` on row `j`, column edge `(i, j)` from row `j` to
/// `j + 1` on column `i`), and each vertex's point and weight by its parameters. On an atlas, one
/// per chart, each in its own parameters, so a join's points are found in the chart that holds the
/// line.
struct Edges {
    s: Vec<f64>,
    t: Vec<f64>,
    /// The frame counts of the T-spline the grid came from, which the result keeps.
    frames: [usize; 4],
    /// Each column's and row's rounding bound (the atlas module notes): 0 on a plain T-spline and
    /// for a split's new lines, the derivation's on an atlas's carried lines.
    es: Vec<f64>,
    et: Vec<f64>,
    h: BTreeSet<(usize, usize)>,
    v: BTreeSet<(usize, usize)>,
    at: HashMap<(u64, u64), (Vec3, f64)>,
}

impl Edges {
    fn of(ts: &TSpline) -> Edges {
        Edges::of_mesh(&ts.mesh, None, |k| ts.ctrl.get(k).copied())
    }

    /// A chart's grid with its lines' rounding bounds (none: all 0), `point_of(k)` its vertex `k`'s
    /// control point.
    fn of_mesh(
        mesh: &TMesh,
        errors: Option<&[Vec<f64>; 2]>,
        point_of: impl Fn(usize) -> Option<HPoint>,
    ) -> Edges {
        let (s, t) = (mesh.s_knots().to_vec(), mesh.t_knots().to_vec());
        let bounds = |w: usize, n: usize| -> Vec<f64> {
            (0..n)
                .map(|x| {
                    errors
                        .and_then(|e| e.get(w))
                        .and_then(|l| l.get(x))
                        .copied()
                        .unwrap_or(0.0)
                })
                .collect()
        };
        let (es, et) = (bounds(0, s.len()), bounds(1, t.len()));
        let (ns, nt) = (s.len(), t.len());
        let h = (0..nt)
            .flat_map(|j| (0..ns.saturating_sub(1)).map(move |i| (i, j)))
            .filter(|&(i, j)| mesh.row_edge(i, j))
            .collect();
        let v = (0..ns)
            .flat_map(|i| (0..nt.saturating_sub(1)).map(move |j| (i, j)))
            .filter(|&(i, j)| mesh.column_edge(i, j))
            .collect();
        let mut at = HashMap::new();
        for (k, &(i, j)) in mesh.vertices().iter().enumerate() {
            let point = point_of(k).and_then(|c| c.project().map(|p| (p, c.w)));
            if let (Some(&a), Some(&b), Some(point)) = (s.get(i), t.get(j), point) {
                at.insert(key(a, b), point);
            }
        }
        Edges {
            s,
            t,
            frames: mesh.grid.frames,
            es,
            et,
            h,
            v,
            at,
        }
    }

    fn s_index(&self, x: f64) -> SplineResult<usize> {
        self.s.iter().position(|&k| k == x).ok_or_else(missing_line)
    }
    fn t_index(&self, y: f64) -> SplineResult<usize> {
        self.t.iter().position(|&k| k == y).ok_or_else(missing_line)
    }

    /// The point on row `t` at `s`, between the vertices of that row on either side of it.
    fn along_row(&self, t: f64, s: f64) -> SplineResult<(Vec3, f64)> {
        let row = (t + 0.0).to_bits();
        let on: Vec<(f64, (Vec3, f64))> = self
            .at
            .iter()
            .filter(|(k, _)| k.1 == row)
            .map(|(k, p)| (f64::from_bits(k.0), *p))
            .collect();
        between(&on, s)
    }
    /// The point on column `s` at `t`, between the vertices of that column on either side of it.
    fn along_column(&self, s: f64, t: f64) -> SplineResult<(Vec3, f64)> {
        let column = (s + 0.0).to_bits();
        let on: Vec<(f64, (Vec3, f64))> = self
            .at
            .iter()
            .filter(|(k, _)| k.0 == column)
            .map(|(k, p)| (f64::from_bits(k.1), *p))
            .collect();
        between(&on, t)
    }

    /// Add the column line `x` (or find it): row edges across it are split in two.
    fn insert_s(&mut self, x: f64) -> SplineResult<usize> {
        if let Some(i) = self.s.iter().position(|&k| k == x) {
            return Ok(i);
        }
        let Some(at) = self.s.iter().position(|&k| k > x).filter(|&i| i > 0) else {
            return invalid("a split lies outside the grid");
        };
        self.s.insert(at, x);
        if at <= self.es.len() {
            self.es.insert(at, 0.0);
        }
        self.h = std::mem::take(&mut self.h)
            .into_iter()
            .flat_map(|(i, j)| {
                if i + 1 == at {
                    vec![(i, j), (i + 1, j)]
                } else if i >= at {
                    vec![(i + 1, j)]
                } else {
                    vec![(i, j)]
                }
            })
            .collect();
        self.v = std::mem::take(&mut self.v)
            .into_iter()
            .map(|(i, j)| if i >= at { (i + 1, j) } else { (i, j) })
            .collect();
        Ok(at)
    }

    /// Add the row line `y` (or find it): column edges across it are split in two.
    fn insert_t(&mut self, y: f64) -> SplineResult<usize> {
        if let Some(j) = self.t.iter().position(|&k| k == y) {
            return Ok(j);
        }
        let Some(at) = self.t.iter().position(|&k| k > y).filter(|&j| j > 0) else {
            return invalid("a split lies outside the grid");
        };
        self.t.insert(at, y);
        if at <= self.et.len() {
            self.et.insert(at, 0.0);
        }
        self.v = std::mem::take(&mut self.v)
            .into_iter()
            .flat_map(|(i, j)| {
                if j + 1 == at {
                    vec![(i, j), (i, j + 1)]
                } else if j >= at {
                    vec![(i, j + 1)]
                } else {
                    vec![(i, j)]
                }
            })
            .collect();
        self.h = std::mem::take(&mut self.h)
            .into_iter()
            .map(|(i, j)| if j >= at { (i, j + 1) } else { (i, j) })
            .collect();
        Ok(at)
    }

    /// Lines left with no edge of their own go (the edges across them join).
    fn prune(&mut self) {
        while let Some(i) = (0..self.s.len()).find(|&i| !self.v.iter().any(|&(a, _)| a == i)) {
            self.s.remove(i);
            if i < self.es.len() {
                self.es.remove(i);
            }
            self.h = std::mem::take(&mut self.h)
                .into_iter()
                .filter(|&(a, _)| a != i)
                .map(|(a, j)| if a > i { (a - 1, j) } else { (a, j) })
                .collect();
            self.v = std::mem::take(&mut self.v)
                .into_iter()
                .map(|(a, j)| if a > i { (a - 1, j) } else { (a, j) })
                .collect();
        }
        while let Some(j) = (0..self.t.len()).find(|&j| !self.h.iter().any(|&(_, b)| b == j)) {
            self.t.remove(j);
            if j < self.et.len() {
                self.et.remove(j);
            }
            self.v = std::mem::take(&mut self.v)
                .into_iter()
                .filter(|&(_, b)| b != j)
                .map(|(i, b)| if b > j { (i, b - 1) } else { (i, b) })
                .collect();
            self.h = std::mem::take(&mut self.h)
                .into_iter()
                .map(|(i, b)| if b > j { (i, b - 1) } else { (i, b) })
                .collect();
        }
    }

    /// The unit edges as segments, columns then rows.
    fn segments(&self) -> Vec<Segment> {
        self.v
            .iter()
            .map(|&(i, j)| Segment::Column {
                i,
                j0: j,
                j1: j + 1,
            })
            .chain(self.h.iter().map(|&(i, j)| Segment::Row {
                j,
                i0: i,
                i1: i + 1,
            }))
            .collect()
    }

    /// Each vertex's point and weight, in `mesh`'s vertex order.
    fn points_of(&self, mesh: &TMesh) -> SplineResult<(Vec<Vec3>, Vec<f64>)> {
        let mut points = Vec::with_capacity(mesh.vertices().len());
        let mut weights = Vec::with_capacity(mesh.vertices().len());
        for &(i, j) in mesh.vertices() {
            let (Some(&a), Some(&b)) = (self.s.get(i), self.t.get(j)) else {
                return invalid("a grid line is missing");
            };
            let Some(&(p, w)) = self.at.get(&key(a, b)) else {
                return invalid("this change leaves a grid point without a control point");
            };
            points.push(p);
            weights.push(w);
        }
        Ok((points, weights))
    }

    /// The grid as a T-spline of `degree` with the frame counts it came with: lines left with no
    /// edge of their own go (the edges across them join), each vertex takes its point, and the
    /// result is checked.
    fn into_spline(mut self, degree: [usize; 2]) -> SplineResult<TSpline> {
        self.prune();
        let segments = self.segments();
        let mesh = TMesh::from_segments(self.s.clone(), self.t.clone(), &segments)?;
        let (points, weights) = self.points_of(&mesh)?;
        TSpline::with_frames(
            mesh,
            degree,
            self.frames,
            weighted_points(&points, &weights)?,
        )
    }

    /// The values along a side's lines: t for [`Side::S0`] and [`Side::S1`].
    fn along(&self, side: Side) -> &[f64] {
        match side.along() {
            Dir::S => &self.s,
            Dir::T => &self.t,
        }
    }

    /// Their rounding bounds.
    fn along_errors(&self, side: Side) -> &[f64] {
        match side.along() {
            Dir::S => &self.es,
            Dir::T => &self.et,
        }
    }

    /// The row (`row`) or column at `w` with the rounding bound `e`: the line there already when one
    /// agrees with it within the two bounds (one line of the sheet, carried by two derivations),
    /// else a new one, which keeps `e`.
    fn line_at(&mut self, row: bool, w: f64, e: f64) -> SplineResult<usize> {
        let (values, errors) = if row {
            (&self.t, &self.et)
        } else {
            (&self.s, &self.es)
        };
        let same = values
            .iter()
            .zip(errors)
            .position(|(&v, &ev)| agree(w, e, v, ev));
        if let Some(at) = same {
            return Ok(at);
        }
        let at = if row {
            self.insert_t(w)?
        } else {
            self.insert_s(w)?
        };
        let slot = if row {
            self.et.get_mut(at)
        } else {
            self.es.get_mut(at)
        };
        if let Some(slot) = slot {
            *slot = e;
        }
        Ok(at)
    }

    /// The crossing values of `side` with their rounding bounds.
    fn crossings(&self, side: Side) -> Vec<(f64, f64)> {
        let (values, errors) = (self.along(side), self.along_errors(side));
        self.crossing_values(side)
            .into_iter()
            .map(|w| {
                let e = values
                    .iter()
                    .position(|&v| v == w)
                    .and_then(|x| errors.get(x))
                    .copied()
                    .unwrap_or(0.0);
                (w, e)
            })
            .collect()
    }

    /// The values along `side` where a line crosses it: an edge leaves the side's point inward.
    fn crossing_values(&self, side: Side) -> Vec<f64> {
        let (ns, nt) = (self.s.len(), self.t.len());
        let rows = |x: usize| -> Vec<f64> {
            (0..nt)
                .filter(|&j| self.h.contains(&(x, j)))
                .filter_map(|j| self.t.get(j).copied())
                .collect()
        };
        let columns = |y: usize| -> Vec<f64> {
            (0..ns)
                .filter(|&i| self.v.contains(&(i, y)))
                .filter_map(|i| self.s.get(i).copied())
                .collect()
        };
        match side {
            Side::S0 => rows(0),
            Side::S1 => rows(ns.saturating_sub(2)),
            Side::T0 => columns(0),
            Side::T1 => columns(nt.saturating_sub(2)),
        }
    }

    /// The parameter point `x` along the line `line` (a row when `row`, else a column).
    fn on_line(&self, row: bool, line: usize, x: usize) -> Option<(f64, f64)> {
        if row {
            Some((*self.s.get(x)?, *self.t.get(line)?))
        } else {
            Some((*self.s.get(line)?, *self.t.get(x)?))
        }
    }

    /// Whether a line across meets the line `line` (a row when `row`) at its point `x`.
    fn meets(&self, row: bool, line: usize, x: usize) -> bool {
        if row {
            self.v.contains(&(x, line)) || (line > 0 && self.v.contains(&(x, line - 1)))
        } else {
            self.h.contains(&(line, x)) || (line > 0 && self.h.contains(&(line - 1, x)))
        }
    }

    /// Add the unit edge of the line `line` (a row when `row`) from its point `x` to `x + 1`.
    fn add(&mut self, row: bool, line: usize, x: usize) {
        if row {
            self.h.insert((x, line));
        } else {
            self.v.insert((line, x));
        }
    }

    /// Take that edge out; whether it was there.
    fn take(&mut self, row: bool, line: usize, x: usize) -> bool {
        if row {
            self.h.remove(&(x, line))
        } else {
            self.v.remove(&(line, x))
        }
    }
}

/// Carry a line across a joined side into its chart (module notes): the line at `w` along `side`,
/// from the side through the face beside it to that face's far side, and on across the frame band
/// when that far side is a sheet side's edge row. Its point on the side is `point`, the chart
/// across's; each new point on the far side is placed by the split rule along the line it is on.
fn carry(e: &mut Edges, side: Side, (w, ew): (f64, f64), point: (Vec3, f64)) -> SplineResult<()> {
    let row = side.along() == Dir::T;
    let line = e.line_at(row, w, ew)?;
    let n = if row { e.s.len() } else { e.t.len() };
    let rising = matches!(side, Side::S0 | Side::T0);
    let start = if rising { 0 } else { n.saturating_sub(1) };
    let far = if rising {
        (1..n).find(|&x| e.meets(row, line, x))
    } else {
        (0..n.saturating_sub(1))
            .rev()
            .find(|&x| e.meets(row, line, x))
    }
    .ok_or_else(|| {
        SplineError::Invalid("a line carried across a join meets no line across its face".into())
    })?;
    let f = frame_of(e.frames, side.opposite());
    let edge_row = if rising { n.saturating_sub(1 + f) } else { f };
    let band = f > 0 && far == edge_row;
    let (lo, hi) = match (rising, band) {
        (true, false) => (start, far),
        (true, true) => (start, n.saturating_sub(1)),
        (false, false) => (far, start),
        (false, true) => (0, start),
    };
    for x in lo..hi {
        e.add(row, line, x);
    }
    let ends: Vec<usize> = match (rising, band) {
        (_, false) => vec![far],
        (true, true) => (far..n).collect(),
        (false, true) => (0..=far).collect(),
    };
    let (s, t) = e.on_line(row, line, start).ok_or_else(missing_line)?;
    e.at.entry(key(s, t)).or_insert(point);
    let mut fresh = Vec::with_capacity(ends.len());
    for x in ends {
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

/// Take a line that meets `side` at `w` along it out of its chart (module notes), from the side up
/// to the first point where another line meets it, and the frame-band lines that leaves.
fn remove_carry(e: &mut Edges, side: Side, w: f64) -> SplineResult<()> {
    let row = side.along() == Dir::T;
    let Some(line) = e.along(side).iter().position(|&x| x == w) else {
        return invalid("a line that meets a join is not in its chart");
    };
    let n = if row { e.s.len() } else { e.t.len() };
    let rising = matches!(side, Side::S0 | Side::T0);
    let mut x = if rising { 0 } else { n.saturating_sub(1) };
    for _ in 0..n {
        let edge = if rising {
            x
        } else {
            match x.checked_sub(1) {
                Some(p) => p,
                None => break,
            }
        };
        if !e.take(row, line, edge) {
            break;
        }
        x = if rising { x + 1 } else { edge };
        if e.meets(row, line, x) {
            break;
        }
    }
    drop_band_lines(e);
    Ok(())
}

/// Whether the values `x` and `y`, with the rounding bounds `ex` and `ey` of their distances from
/// the exact values their saved values give, are one value in exact arithmetic: the atlas module
/// notes' test `|x̂ − ŷ| ≤ (e_x + e_y)(1 + γ₄)`, the factor covering the test's own subtraction.
fn agree(x: f64, ex: f64, y: f64, ey: f64) -> bool {
    (x - y).abs() <= (ex + ey) * (1.0 + gamma(4))
}

/// An atlas's grids as an edit changes them (module notes): one [`Edges`] per chart, and the joins.
struct AtlasEdges {
    degree: [usize; 2],
    charts: Vec<Edges>,
    joins: Vec<Join>,
}

impl AtlasEdges {
    fn of(ts: &TSpline, atlas: &Atlas) -> AtlasEdges {
        let charts = atlas
            .charts
            .iter()
            .zip(&atlas.points)
            .zip(&atlas.errors)
            .map(|((m, ids), errors)| {
                Edges::of_mesh(m, Some(errors), |k| {
                    ids.get(k).and_then(|&g| ts.ctrl.get(g)).copied()
                })
            })
            .collect();
        AtlasEdges {
            degree: ts.degree,
            charts,
            joins: atlas.joins.clone(),
        }
    }

    /// `to`'s value along its side of the point at `w` (rounding bound `ew`) along `from`'s side, by
    /// the join map from `to`'s first line, and its rounding bound: the atlas module notes'
    /// derivation, `o ± (w − a₀)` with `e = (e_o + e_w + e_a₀ + γ₂(|o| + |w| + |a₀|))(1 + γ₄)`.
    fn carried(
        &self,
        from: (usize, Side),
        to: (usize, Side),
        (w, ew): (f64, f64),
    ) -> Option<(f64, f64)> {
        let (ef, et) = (self.charts.get(from.0)?, self.charts.get(to.0)?);
        let same = same_way(from.1, to.1, turn(from.1, to.1));
        let (af, at) = (ef.along(from.1), et.along(to.1));
        let (ef_err, et_err) = (ef.along_errors(from.1), et.along_errors(to.1));
        let r = if same { 0 } else { af.len().checked_sub(1)? };
        let (reference, er) = (*af.get(r)?, ef_err.get(r).copied().unwrap_or(0.0));
        let (origin, eo) = (*at.first()?, et_err.first().copied().unwrap_or(0.0));
        let d = w - reference;
        let v = if same { origin + d } else { origin - d };
        let e = (eo + ew + er + gamma(2) * (origin.abs() + w.abs() + reference.abs()))
            * (1.0 + gamma(4));
        Some((v, e))
    }

    /// A value (with its bound) along `from`'s side where a line crosses it and none that agrees
    /// with it crosses `to`'s side.
    fn unpaired(&self, from: (usize, Side), to: (usize, Side)) -> Option<(f64, f64)> {
        let here = self.charts.get(from.0)?.crossings(from.1);
        let there = self.charts.get(to.0)?.crossings(to.1);
        here.into_iter().find(|&w| {
            self.carried(from, to, w)
                .is_some_and(|(x, ex)| !there.iter().any(|&(y, ey)| agree(x, ex, y, ey)))
        })
    }

    /// Carry every line that meets a join from one side only across it (a split's carry).
    fn carry_all(&mut self) -> SplineResult<()> {
        let rounds: usize = self
            .charts
            .iter()
            .map(|e| 4 * (e.s.len() + e.t.len()))
            .sum();
        for _ in 0..=rounds {
            let mut found = None;
            for j in &self.joins {
                for (from, to) in [(j.a, j.b), (j.b, j.a)] {
                    if found.is_none() {
                        found = self.unpaired(from, to).map(|w| (from, to, w));
                    }
                }
            }
            let Some((from, to, w)) = found else {
                return Ok(());
            };
            let x = self.carried(from, to, w).ok_or_else(missing_line)?;
            let w = w.0;
            let point = self
                .charts
                .get(from.0)
                .and_then(|e| {
                    let (s, t) = match from.1 {
                        Side::S0 => (*e.s.first()?, w),
                        Side::S1 => (*e.s.last()?, w),
                        Side::T0 => (w, *e.t.first()?),
                        Side::T1 => (w, *e.t.last()?),
                    };
                    e.at.get(&key(s, t)).copied()
                })
                .ok_or_else(|| {
                    SplineError::Invalid("a line that meets a join has no point there".into())
                })?;
            let e = self.charts.get_mut(to.0).ok_or_else(missing_line)?;
            carry(e, to.1, x, point)?;
        }
        Err(SplineError::TooLarge(
            "carrying lines across the joins does not settle".into(),
        ))
    }

    /// Every point a join shares given its lowest chart's place and weight (module notes, Atlases).
    /// An edit places a new point on a join in each chart whose squares it splits there, each by
    /// the split rule on that chart's own lines and points: the same point in exact arithmetic, but
    /// two computations, which can part by a rounding (a ring split round each of an O-grid's star
    /// points, at 3 spans, split the squares on both sides of its joins), and the atlas takes a
    /// shared point only when every chart gives it the same. A carried line's point is copied, so
    /// it is the lowest chart's already. A point round several joins settles within one pass per
    /// chart.
    fn share_joined(&mut self) -> SplineResult<()> {
        let joins = self.joins.clone();
        let place = |side: Side, e: &Edges, w: f64| -> Option<(u64, u64)> {
            let (s, t) = match side {
                Side::S0 => (*e.s.first()?, w),
                Side::S1 => (*e.s.last()?, w),
                Side::T0 => (w, *e.t.first()?),
                Side::T1 => (w, *e.t.last()?),
            };
            Some(key(s, t))
        };
        for _ in 0..self.charts.len() {
            let mut changed = false;
            for j in &joins {
                let (first, then) = if j.a.0 <= j.b.0 {
                    (j.a, j.b)
                } else {
                    (j.b, j.a)
                };
                let (Some(ef), Some(et)) = (self.charts.get(first.0), self.charts.get(then.0))
                else {
                    return Err(missing_line());
                };
                let there = et.crossings(then.1);
                let mut copies = Vec::new();
                for w in ef.crossings(first.1) {
                    let Some((x, ex)) = self.carried(first, then, w) else {
                        continue;
                    };
                    let Some(&(y, _)) = there.iter().find(|&&(y, ey)| agree(x, ex, y, ey)) else {
                        continue;
                    };
                    let from = place(first.1, ef, w.0).and_then(|k| ef.at.get(&k).copied());
                    let to = place(then.1, et, y);
                    if let (Some(p), Some(k)) = (from, to) {
                        if et.at.get(&k).is_some_and(|q| *q != p) {
                            copies.push((k, p));
                        }
                    }
                }
                let e = self.charts.get_mut(then.0).ok_or_else(missing_line)?;
                for (k, p) in copies {
                    e.at.insert(k, p);
                    changed = true;
                }
            }
            if !changed {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Take out every line that meets a join from one side only (a merge's carry), up to its first
    /// crossing.
    fn remove_all(&mut self) -> SplineResult<()> {
        let rounds: usize = self
            .charts
            .iter()
            .map(|e| 4 * (e.s.len() + e.t.len()))
            .sum();
        for _ in 0..=rounds {
            let mut found = None;
            for j in &self.joins {
                for (from, to) in [(j.a, j.b), (j.b, j.a)] {
                    if found.is_none() {
                        found = self.unpaired(from, to).map(|w| (from, w));
                    }
                }
            }
            let Some((from, (w, _))) = found else {
                return Ok(());
            };
            let e = self.charts.get_mut(from.0).ok_or_else(missing_line)?;
            remove_carry(e, from.1, w)?;
        }
        Err(SplineError::TooLarge(
            "taking lines out of the joins does not settle".into(),
        ))
    }

    /// The grids as an atlas: each chart's lines left with no edge go, its vertices take their
    /// points, and [`TSpline::from_chart_points`] checks the result (the ring rule among its
    /// checks).
    fn into_spline(mut self) -> SplineResult<TSpline> {
        self.share_joined()?;
        let mut defs = Vec::with_capacity(self.charts.len());
        let mut points = Vec::with_capacity(self.charts.len());
        for mut e in self.charts {
            e.prune();
            let segments = e.segments();
            let mesh = TMesh::from_segments(e.s.clone(), e.t.clone(), &segments)?;
            let (p, w) = e.points_of(&mesh)?;
            points.push(weighted_points(&p, &w)?);
            defs.push(ChartDef {
                s: e.s.iter().map(|&v| Some(v)).collect(),
                t: e.t.iter().map(|&v| Some(v)).collect(),
                segments,
            });
        }
        // Saved as `chart_defs` saves them: carried values are derived again, with their bounds,
        // so the edit's result is the atlas its saved form builds.
        saved_form(&mut defs, &self.joins)?;
        TSpline::from_chart_points(self.degree, &defs, &self.joins, &points)
    }
}

/// A closure's result: the closed cage, the lines it added, and the star points its ring splits
/// went round, each by its first chart corner `(chart, corner)`.
pub(super) type Closed = (TSpline, Vec<AddedLine>, Vec<(usize, usize)>);

/// A counted closure's outcome: the closed cage, or, when it would carry a line into a star
/// point's rings and may not split them, the ring splits that clear them (by first chart corner)
/// and their count.
pub(super) type CloseOutcome = Result<Closed, (Vec<(usize, usize)>, usize)>;
