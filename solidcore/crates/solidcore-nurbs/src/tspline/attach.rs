//! A side of a T-spline cage attached to a curve, the cage's half of it: the refinement rule that
//! makes the cage one tensor B-spline next to the side, the fit of the rows there to a boundary
//! jet, the flags of the points a fit sets, and the rectangles an attached sheet's faces are cut
//! from. The kernel builds the exact faces and
//! their targets; this module keeps the cage close to them and lays the faces out.
//!
//! References: Sederberg, Zheng, Bakenov, Nasri 2003, "T-splines and T-NURCCs" (ACM ToG 22(3)),
//! §3: blending functions read off the T-mesh by rays; Sederberg, Cardon, Finnigan, North, Zheng,
//! Lyche 2004, "T-spline simplification and local refinement" (ACM ToG 23(3)), §3: knot insertion
//! keeps the surface; Scott, Li, Sederberg, Hughes 2012, "Local refinement of analysis-suitable
//! T-splines" (CMAME 213–216), §2: T-junction extensions; Piegl & Tiller, *The NURBS Book*, §5.3
//! (knot insertion, splitting a spline) and §9.2.1 (global interpolation, whose system is
//! non-singular when the parameters meet the Schoenberg–Whitney condition); de Boor, *A Practical
//! Guide to Splines*, ch. XIII (the Schoenberg–Whitney theorem).
//!
//! # Sides, rows and columns
//!
//! [`Side`] names a side of the parameter rectangle. Seen from a side, the index lines parallel to
//! it are its *rows*, counted by depth `c` from the outermost line, and the index lines across it
//! are its *columns*. With degree `p = 2h + 1` across, depths `0..h` are the hidden frame, depth
//! `h` is the edge row (the side itself), `h + 1` the first inner row and `h + 2` the second. A
//! cubic has one frame row; a linear cage has none, and its edge row is depth 0. `h` is the side's
//! own frame count ([`TSpline::frames`]); an attached side is a sheet side, which has its
//! `(p − 1)/2`, so a side with no frame lines where the degree asks for some (a side to be
//! joined) is not attached.
//!
//! # The rule
//!
//! A blending function anchored on row `c` has `h + 1` row knots on each side of its own (2003
//! §3), so it is non-zero on the first span across, between rows `h` and `h + 1`, exactly when
//! `c ≤ p`, and its knots reach row `c + h + 1`. Over that span the surface is a tensor B-spline
//! whose rows are cage rows when rows `0..=p + h + 1` are complete lines and every column with a
//! point on rows `0..=p` runs through all of them: then every function on rows `0..=p` reads the
//! same columns along its row (one knot vector along the side) and the same row knots at every
//! column (one function of the cross parameter per row). A function anchored above row `p` reaches
//! down through the complete rows to row `p − h = h + 1` at most, so it vanishes on the first span.
//!
//! A cage that is not analysis-suitable is first closed to suitability
//! ([`TSpline::closed_to_suitable`]): its T-junctions' lines are carried across
//! their faces, the new points placed by the split rule, so the sheet may shift slightly there, as
//! on a split; the lines added are reported ([`TSpline::attach_rule_closed`]). A suitable cage is
//! not touched. On the suitable cage, refining to a suitable T-mesh gives nested spaces (Scott et
//! al. 2012), so the refinement below never leaves a point without its blending function.
//!
//! [`TSpline::attach_rule`] cuts the lines that break this with [`TSpline::refine`] (knot
//! insertion, 2004 §3: the surface is unchanged; never [`TSpline::split_squares`], which moves it):
//! a partial row is carried along the whole side and a column that stops inside the band is carried
//! out to the frame. Refinement may carry further T-junctions to keep the mesh analysis-suitable
//! (Scott et al. 2012), so the cuts repeat until none is needed. Every round that does not finish
//! adds an edge; lines once complete stay so, and only the spacing cuts below add lines (at most
//! two per pair of sides), so the rounds are bounded by four times the lines, plus the spacing
//! rounds.
//! The rule is checked on the blending functions themselves (`strip`).
//!
//! Opposite attached sides `a` and `b` need their locked rows apart and their strips apart: with
//! `d` the inner rows a side locks (1 at G2, else 0), at least `max(1, d_a + d_b)` lines between
//! the two edge rows. Missing lines are added in the spans between: each new line goes to the span
//! whose pieces are longest (the first on a tie), and each span is cut evenly.
//!
//! # The fit
//!
//! Over the first span the surface is `S = A/W`, with `A = Σ_a N_a(u) Σ_c R_c(x) w_ac P_ac` and
//! `W` the same with the weights alone: `N_a` the B-splines of the side's padded knot vector `U`
//! along it, `R_c` the cross function of row `c`, and `x` the cross parameter, the T-spline's own
//! `s` or `t` (knot units, not reversed at the high sides). At the side `x = τ`, for `j ≤ 2`,
//! `A_j(u) = ∂ʲA/∂xʲ(u, τ) = Σ_a N_a(u) Σ_c R_c⁽ʲ⁾(τ) w_ac P_ac` is one spline of `U`'s space per
//! order. The weights stay as they are, so `W_j` is known, and a jet `(S, S₁, S₂)` asked of the
//! surface is one of `A` by Leibniz: `A₀ = S·W₀`, `A₁ = S₁·W₀ + S·W₁`, `A₂ = S₂·W₀ + 2·S₁·W₁ +
//! S·W₂`. The fit is then linear in the points:
//!
//! 1. Interpolate each `A_j` at the stations (below) in `U`'s space, giving column coefficients
//!    `α_j,a` (The NURBS Book §9.2.1). The collocation matrix is square and banded; [`Band`] is a
//!    symmetric solver, so it solves the normal equations, which have the same solution when the
//!    matrix is invertible.
//! 2. Per column `a`, solve `Σ_c R_c⁽ʲ⁾(τ) Q_c = α_j,a` for `j = 0..=k`, with `Q_c = w_ac P_ac`
//!    unknown on the rows `c ≤ k` and known on the others. G0 first sets the edge point to the
//!    side curve's coefficient, `α₀,a / W₀,a` (with weights 1, `P_e = C₀`: the cage's edge points
//!    are the side curve's control polygon, as [`TSpline::edge_shares`] keeps them), then solves
//!    the frame with it by the absolute formula `P_f = (C₀ − N_e P_e − N_i P_i)/N_f`; G1 solves
//!    the frame and the edge, G2 the frame, the edge and the first inner row. On a linear cage,
//!    G0 solves the edge row.
//!
//! `R_c⁽ʲ⁾(τ)` comes from each blending function's own knots. On the padded uniform knots
//! `[−1, −1, −1, 0, 1, …]` it is: frame `1/4, −3/4, 3/2`; edge `7/12, 1/4,
//! −5/2`; first inner row `1/6, 1/2, 1`; the second inner row vanishes to second order at a simple
//! knot. The 3 × 3 determinant is 3/2 and the G1 one 1/2. With weights 1 this is the Cartesian fit;
//! with other weights the surface still meets the jets at every station.
//!
//! **Stations.** `U` has `n + p` functions on `n` spans (`p` the degree along). The stations are
//! the domain's two ends, its interior knots, and `h` more in each end span at its `(h + 1)`-ths
//! (`2h` at the `(2h + 1)`-ths when there is one span): for a cubic, `0`, the middle of the first
//! span, the interior knots, the middle of the last span and `n`. Station `r` lies inside the support of
//! `N_r` (an end station at its closed end), which is the Schoenberg–Whitney condition, so the
//! collocation matrix is invertible. The frame functions' Greville points lie outside the domain,
//! where the jets do not exist, so they are not used.
//!
//! # Corners
//!
//! Two adjacent attached sides both fit the points where their rows cross. [`TSpline::fit_sides`]
//! fits the sides one after the other, each on the result so far, so the side fitted last wins
//! at a point both fit and meets its own jets given the points the others set. The winner is the
//! one tie rule of the attachment : the lower order wins, and on equal
//! orders a T side ([`Side::T0`], [`Side::T1`]) wins over an S side, whatever the order of the
//! list. The sequence is sorted by a full key: order descending, then S sides before T sides,
//! then by side; so the winner comes last. That holds on a cage of one chart. On an atlas the runs
//! are fitted in the same kind of fixed order, by their names, and a run is the T side at one of
//! its corners and the S side at another (round an n-gon, every run), so no order makes the T side
//! win at every corner: the cage's winner at a corner may be the S side, and so differ from
//! `corner_block`'s (the lower order, `a` on a tie). The faces are exact either way (they take the
//! targets, not the cage's rows); only how close the cage stays to them differs (the `run` notes).
//!
//! # Pieces
//!
//! [`TSpline::attached_pieces`] cuts the clamped one-tensor form ([`TSpline::as_one_tensor`]) into
//! rectangles of the domain: a strip along each attached side over its first span across, split
//! along the side at its chain's vertices; a corner face where two attached sides meet, split at
//! either chain's vertices inside it; and the core, the rest. Each is the tensor cut to its
//! rectangle by Boehm insertion to full multiplicity (The NURBS Book §5.3), so pieces that meet are
//! the same surface along their common side, to rounding.
//!
//! # Atlases
//!
//! On a cage of several charts a side of the sheet is a run of chart sides through joins (the
//! `run` submodule): the calls named `…_on` ([`TSpline::attach_rule_report`],
//! [`TSpline::fit_sides_on`], [`TSpline::attached_pieces_on`] and the others) name a side by its
//! chart and read it along the whole run, each chart's pieces cut from its extended copy. The
//! calls here name a side of chart 0 and go to them on an atlas, except
//! [`TSpline::attached_pieces`], whose one list of pieces is one chart's.
//!
//! # Filled sheets
//!
//! A sheet side with no corner round a ring of charts is a closed run, fitted with a periodic
//! knot vector at its knots, and a run may be pinned to its chain by stops (the `loops`
//! submodule). A run of one order and no stop, every
//! side of a one-chart cage among them, is fitted exactly as before.
//!
//! **Per-edge orders** ([`TSpline::fit_sides_pieces_on`],
//! [`TSpline::locked_pieces_on`]). A run may be cut in pieces of different orders. Each column is
//! then locked and solved to its own depth, the highest order of the pieces its function's support
//! meets (one straddling a change takes the higher); the column coefficients are interpolated for
//! the run's highest order, a station on a piece of a lower order reading the cage's own rows
//! `A_j` above that order (from the cage before the fit, held fixed). The cage only has to be
//! close: the faces take the targets. The band and the order the runs are fitted in take the run's
//! highest order. A run whose pieces share one order takes the one-order fit, call for call.
//!
//! # Thin bands
//!
//! On the saved cage a G1 side's fit moves its frame
//! and edge rows, and a G2 side's its first inner row too, and each cubic function reaches two
//! knot spans past its own row: the tangent's change spreads about two cells into the sheet, the
//! curvature's three. A *thin band* keeps it within `B = f ×` the first cell (`f` from
//! [`BAND_LEAST`] to [`BAND_MOST`]): `k + 1` lines along the side at `j B / (k + 1)`, `j = 1..=k + 1`,
//! `k` the side's highest order. The highest row the fit sets is then the edge (G1) or the line at
//! `B / 3` (G2), whose function's knots end at the line `B`: the change ends there. With one line
//! fewer it would end at the old first inner row, inside the first cell but filling it.
//!
//! The lines are complete lines along the whole run, inside rows the rule already makes complete,
//! so they add no T-junction and the cage stays analysis-suitable; its spaces nest (Scott et al.
//! 2012), and inserting them ([`TSpline::refine`], [`TSpline::refine_report`]) keeps the surface.
//! They are cut on the run's first part only, carried through the joins, and the rule's own cuts
//! complete them along the run ([`TSpline::banded_on`]): one value per line, never two a rounding
//! apart. They are derived at each build and never saved. A build fits the saved cage at G0 on a
//! banded side (the sheet follows a moving edge), adds the lines, then fits the orders above G0 on
//! the banded cage, the change staying inside `B`; the saved cage is the first fit's. Its targets
//! (the free row, the cage spans the fades and eases take, the corner faces' lengths) are read
//! from the saved cage, which the lines leave alone: the band changes how far the change reaches,
//! never the tangent. At G2 the saved cage's first inner row is then free (the tangent's handle, as
//! at G1); a band row is never edited.
//!
//! Star points: inside a star point's rings the surface is Fan and Peters' construction, which no
//! knot insertion keeps, and a band line within three ring squares of one would need its rings
//! split first. Splitting them edits the sheet and puts new points at midpoints on the user's cage,
//! so a band never asks for it: a band whose lines would need it does not fit the grid
//! ([`TSpline::banded_on`] gives none, [`TSpline::bands_fitting`] says which of several fit), and
//! its side keeps the cage's own reach.
//!
//! Choices: the Cartesian fit is written on the homogeneous numerator with the
//! weights fixed (the same fit for weights 1; for others it still meets the jets at the stations);
//! opposite attached sides get at least two spans between their edges, so their strips do not
//! overlap; degrees across other than 1 and 3 are refused; `free_direction` returns a result.

use super::mesh::Grid;
use super::{
    frame_of, invalid, sheet_frames, AddedLine, Cut, Dir, SplineError, SplineResult, TMesh,
    TSpline, Tensor,
};
use crate::basis::{basis_derivatives, local_basis_array, Side as Limit};
use crate::ordered_solve::{Band, LinearSolveFailure};
use cad_geom::bezier::HPoint;
use cad_values::Vec3;

mod loops;
mod run;
pub use loops::{Stop, StopPin};
pub use run::{
    BandTrace, ChartPieces, RunFit, RunFitPieces, RunLine, RunPart, RunPieces, SheetRun,
};

/// A piece of a run with its order: its interval of the
/// run's parameter and its order, 0 to 2.
pub type PieceOrder = ([f64; 2], usize);

/// The least fraction of the first cell a thin band takes (module notes, Thin bands): its lines
/// are then at least `1/30` of a cell apart at G2, so no span of a strip is a sliver.
pub const BAND_LEAST: f64 = 0.1;
/// The most fraction of the first cell a thin band takes: the band ends inside the first cell.
pub const BAND_MOST: f64 = 0.5;
/// A thin band on a run (module notes, Thin bands): the chart and side of the run's name (any of
/// its parts), the side's highest order (a G0 side has no band) and the band's fraction of the
/// first cell, from [`BAND_LEAST`] to [`BAND_MOST`].
pub type RunBand = (usize, Side, usize, f64);

/// The values across of a band's lines between a side's edge row at `at` and its first inner row at
/// `inner` (module notes, Thin bands): `k + 1` lines at `j f / (k + 1)` of the first cell, `k` the
/// order (none at G0). Refused: a fraction outside [`BAND_LEAST`, `BAND_MOST`], an order above 2, a
/// line that does not lie strictly inside the first cell.
fn band_values(at: f64, inner: f64, order: usize, fraction: f64) -> SplineResult<Vec<f64>> {
    if !(BAND_LEAST..=BAND_MOST).contains(&fraction) {
        return invalid(format!(
            "a thin band of {fraction} of the first cell ({BAND_LEAST} to {BAND_MOST})"
        ));
    }
    if order > 2 {
        return invalid(format!("order G{order} (G0 to G2)"));
    }
    if order == 0 {
        return Ok(Vec::new());
    }
    let lines = order + 1;
    let out: Vec<f64> = (1..=lines)
        .map(|j| at + (inner - at) * (fraction * j as f64 / lines as f64))
        .collect();
    let (lo, hi) = (at.min(inner), at.max(inner));
    if out.iter().any(|&x| !(lo < x && x < hi)) {
        return invalid("a thin band's line does not lie inside the first cell");
    }
    Ok(out)
}

/// A side of a T-spline's parameter rectangle, which the frame counts are kept by too.
pub use super::Side;

/// One rectangle of an attached sheet's domain with the sheet over it.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The rectangle `[[s₀, s₁], [t₀, t₁]]`.
    pub rect: [[f64; 2]; 2],
    /// The sheet's one-tensor form cut to the rectangle: a clamped tensor whose domain is `rect`.
    pub surface: Tensor,
}

/// An attached sheet cut into its faces' rectangles ([`TSpline::attached_pieces`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Pieces {
    /// The rest of the sheet, unless the strips leave none.
    pub core: Option<Piece>,
    /// Each attached side's strip, in the order the sides were given, along the side.
    pub strips: Vec<(Side, Vec<Piece>)>,
    /// The corner faces where two attached sides meet, each named `[S side, T side]`, in the
    /// order `[S0, T0]`, `[S1, T0]`, `[S0, T1]`, `[S1, T1]`, and each split at the chains' vertices
    /// inside it (by t, then by s).
    pub corners: Vec<([Side; 2], Vec<Piece>)>,
}

impl Pieces {
    /// Every piece: the core, the strips, then the corners.
    pub fn all(&self) -> Vec<&Piece> {
        self.core
            .iter()
            .chain(self.strips.iter().flat_map(|(_, list)| list))
            .chain(self.corners.iter().flat_map(|(_, list)| list))
            .collect()
    }
}

/// The cage next to a side where it keeps the rule: over the first span across, a tensor
/// B-spline of one knot vector along the side and one cross function per row.
struct Strip {
    side: Side,
    /// The padded knot vector along the side.
    knots: Vec<f64>,
    /// The degree along the side.
    degree: usize,
    /// `rows[c][a]`: the vertex on the row at depth `c` and column `a`, for the rows whose
    /// functions reach the first span (depths `0..=p`).
    rows: Vec<Vec<usize>>,
    /// Each row's knot value across.
    depths: Vec<f64>,
    /// The side's own value across (its edge row's).
    at: f64,
    /// The one-sided limit the cross functions are read with at the side.
    limit: Limit,
}

/// One side's fit for [`TSpline::fit_sides`]: the side, its order (0 to 2), and one Cartesian jet
/// (point, first and second cross derivative) per station of [`TSpline::side_stations`].
pub type SideFit<'a> = (Side, usize, &'a [[[f64; 3]; 3]]);

impl TSpline {
    /// The same surface, refined so that next to each attached side (`(side, order)`, order 0 to 2
    /// for G0 to G2), over its first knot span across and with the frame rows, it is one tensor
    /// B-spline whose rows are cage rows with the same knots along the side; and so that opposite
    /// attached sides have their locked rows apart and at least two spans between their edges.
    /// A cage that is not analysis-suitable is closed to suitability first, which moves the sheet
    /// slightly where it adds lines ([`TSpline::closed_to_suitable`]); after that only knot
    /// insertion ([`TSpline::refine`]): the surface does not change. A suitable cage that keeps the
    /// rule comes back as it is. See the module notes.
    ///
    /// A side listed twice, an order above 2, G1 or G2 on a linear cage and a degree across other
    /// than 1 or 3 are refused. On an atlas the sides are chart 0's, read along their runs
    /// ([`TSpline::attach_rule_report`]).
    pub fn attach_rule(&self, sides: &[(Side, usize)]) -> SplineResult<TSpline> {
        self.attach_rule_closed(sides).map(|(ts, _)| ts)
    }

    /// [`TSpline::attach_rule`], with the lines the closure to analysis-suitability added (none
    /// when the cage is suitable). On an atlas, [`TSpline::attach_rule_report`] on chart 0's sides
    /// without its ring splits.
    pub fn attach_rule_closed(
        &self,
        sides: &[(Side, usize)],
    ) -> SplineResult<(TSpline, Vec<AddedLine>)> {
        if self.atlas.is_some() {
            let on: Vec<(usize, Side, usize)> = sides.iter().map(|&(s, k)| (0, s, k)).collect();
            return self.attach_rule_report(&on).map(|(ts, r)| (ts, r.closed));
        }
        self.check_sides(sides)?;
        let (base, added) = if self.is_analysis_suitable() {
            (self.clone(), Vec::new())
        } else {
            self.closed_to_suitable()?
        };
        let g = &self.mesh.grid;
        let rounds = 4 * (g.ns() + g.nt() + 4) + 3;
        let order_of = |x: Side| sides.iter().find(|e| e.0 == x).map(|e| e.1);
        let mut out = base;
        for _ in 0..rounds {
            let (mut cuts, mut columns) = (Vec::new(), Vec::new());
            for &(side, _) in sides {
                out.tensor_cuts(side, &mut cuts, &mut columns);
            }
            if cuts.is_empty() && columns.is_empty() {
                for (low, high) in [(Side::S0, Side::S1), (Side::T0, Side::T1)] {
                    if let (Some(a), Some(b)) = (order_of(low), order_of(high)) {
                        out.spacing_cuts(low, a, b, &mut cuts);
                    }
                }
            }
            if cuts.is_empty() && columns.is_empty() {
                for &(side, _) in sides {
                    out.strip(side)?;
                }
                return Ok((out, added));
            }
            // Rows first, so a column cut meets the complete rows.
            cuts.extend(columns);
            out = out.refine(&cuts)?;
        }
        Err(SplineError::TooLarge(
            "the attachment rule needs too many refinements".into(),
        ))
    }

    /// Whether each vertex (in [`TMesh::vertices`] order) is locked by an attached side: the
    /// frame and edge rows at G0 and G1, and the first inner row too at G2, along the whole side,
    /// the hidden frame points the fit solves included. On an atlas, chart 0's sides along their
    /// runs ([`TSpline::locked_on`]), one flag per sheet-wide point.
    pub fn locked(&self, sides: &[(Side, usize)]) -> Vec<bool> {
        if self.atlas.is_some() {
            let on: Vec<(usize, Side, usize)> = sides.iter().map(|&(s, k)| (0, s, k)).collect();
            return self.locked_on(&on);
        }
        let mut out = vec![false; self.mesh.vertices().len()];
        for &(side, order) in sides {
            let view = self.view(side);
            let deepest = self.frame_rows(side) + order.min(2).saturating_sub(1);
            for (flag, &(i, j)) in out.iter_mut().zip(self.mesh.vertices()) {
                if view.depth(i, j) <= deepest {
                    *flag = true;
                }
            }
        }
        out
    }

    /// The direction of the free row of a G1 (`order` 1) or G2 (`order` 2) side at the parameter
    /// `u` along it: that row's B-spline at `u` (the first inner row at G1, the second at G2) less
    /// the side's point at `u`, over the knot distance from the side to the row's line. It points
    /// into the sheet, so at a low side it approximates `+∂S/∂x` and at a high side `−∂S/∂x`, `x`
    /// the cross parameter. The side must keep the rule ([`TSpline::attach_rule`]). On an atlas,
    /// chart 0's side along its run ([`TSpline::free_direction_on`]).
    pub fn free_direction(&self, side: Side, order: usize, u: f64) -> SplineResult<[f64; 3]> {
        if self.atlas.is_some() {
            return self.free_direction_on(0, side, order, u);
        }
        let [_, _, d] = self.free_row(side, order, u)?;
        Ok([d.x, d.y, d.z])
    }

    /// The free row's point at `u` on a T-spline of one chart, the side's point there, and the one
    /// less the other over the rows' knot distance ([`TSpline::free_direction`]).
    pub(super) fn free_row(&self, side: Side, order: usize, u: f64) -> SplineResult<[Vec3; 3]> {
        if !(1..=2).contains(&order) {
            return invalid(format!("G{order} has no free row (G1 and G2 have)"));
        }
        self.check_sides(&[(side, order)])?;
        let strip = self.strip(side)?;
        let c = self.frame_rows(side) + order;
        let (Some(row), Some(&line)) = (strip.rows.get(c), strip.depths.get(c)) else {
            return invalid(format!("side {side:?} has no free row at G{order}"));
        };
        let count = row.len();
        let (Some(&lo), Some(&hi)) = (strip.knots.get(strip.degree), strip.knots.get(count)) else {
            return invalid(format!("side {side:?} has too few knots"));
        };
        if !(lo..=hi).contains(&u) {
            return invalid(format!("{u} is not on side {side:?}"));
        }
        let (first, basis) = basis_derivatives(&strip.knots, strip.degree, count, u, 0)
            .ok_or_else(|| SplineError::Invalid(format!("no basis at {u} on side {side:?}")))?;
        let mut sum = HPoint::ZERO;
        for (i, d) in basis.iter().enumerate() {
            let control = row.get(first + i).and_then(|&v| self.ctrl.get(v));
            if let (Some(&n), Some(h)) = (d.first(), control) {
                sum += *h * n;
            }
        }
        let on_row = sum.project().ok_or_else(|| {
            SplineError::Invalid(format!("the free row of side {side:?} vanishes at {u}"))
        })?;
        let (ps, pt) = side.across().pick((strip.at, u), (u, strip.at));
        let edge = self.eval(ps, pt)?;
        let gap = (line - strip.at).abs();
        if !(gap > 0.0) {
            return invalid(format!("the free row of side {side:?} lies on the side"));
        }
        Ok([on_row, edge, (on_row - edge) / gap])
    }

    /// The stations a side is fitted at, increasing along it, in its own knot values: the
    /// domain's two ends, the interior knots, and for a cubic the middle of the first and of the
    /// last span (the thirds when the side has one span). One per function of the side's padded
    /// space, each inside its function's support (Schoenberg–Whitney); see the module notes. The
    /// side's knots are those of its edge row, so they are the fit's once the side keeps the rule.
    /// On an atlas, chart 0's side along its run ([`TSpline::side_stations_on`]), refused where
    /// that side names no run (a joined side, a ring's loop).
    pub fn side_stations(&self, side: Side) -> SplineResult<Vec<f64>> {
        if self.atlas.is_some() {
            return self.side_stations_on(0, side);
        }
        let (knots, p) = self.side_knots(side);
        Ok(stations(&knots, p))
    }

    /// This T-spline with one side's locked rows fitted to `jets`, one per station
    /// ([`TSpline::side_stations`]): the point, the first and the second derivative across the side
    /// with respect to the T-spline's own cross parameter (s or t, in knot units, not reversed at
    /// a high side). G0 (`order` 0) reads the points alone, G1 the first derivatives too, G2 all
    /// three; at G0 the edge row moves onto the side curve's coefficients and the frame follows.
    /// Only the locked rows' points change; the weights stay. The side must keep the rule
    /// ([`TSpline::attach_rule`]). See the module notes.
    pub fn fit_side(
        &self,
        side: Side,
        order: usize,
        jets: &[[[f64; 3]; 3]],
    ) -> SplineResult<TSpline> {
        self.fit_sides(&[(side, order, jets)])
    }

    /// [`TSpline::fit_side`] for several sides, `(side, order, jets)`. Where two adjacent sides
    /// both fit a point, the lower-order side's value wins; on equal orders, the T side wins (the
    /// attachment's one tie rule; the list's order does not matter). The sides are fitted one
    /// after the other, each on the result so far, in that order of precedence reversed, so the
    /// winner meets its own jets. On an atlas, chart 0's sides along their runs
    /// ([`TSpline::fit_sides_on`]), where the T side wins only at the corners where the fixed order
    /// makes it (module notes, Corners).
    pub fn fit_sides(&self, fits: &[SideFit<'_>]) -> SplineResult<TSpline> {
        if self.atlas.is_some() {
            let on: Vec<RunFit<'_>> = fits.iter().map(|&(s, k, j)| (0, s, k, j)).collect();
            return self.fit_sides_on(&on);
        }
        let sides: Vec<(Side, usize)> = fits.iter().map(|&(s, k, _)| (s, k)).collect();
        self.check_sides(&sides)?;
        let mut sequence: Vec<usize> = (0..fits.len()).collect();
        // order descending, then S sides before T sides, then by side: the winner comes last
        sequence.sort_by_key(|&i| {
            let (side, order) = fits.get(i).map_or((Side::S0, 0), |f| (f.0, f.1));
            let t_side = matches!(side, Side::T0 | Side::T1);
            (std::cmp::Reverse(order), t_side, side, i)
        });
        let mut out = self.clone();
        for i in sequence {
            if let Some(&(side, order, jets)) = fits.get(i) {
                out = out.fit_one(side, order, jets)?;
            }
        }
        Ok(out)
    }

    /// The sheet with the attached `sides` cut into its faces' rectangles: its clamped
    /// one-tensor form ([`TSpline::as_one_tensor`]) as a strip along each attached side over its
    /// first span across, split along the side at `splits` (per side, its chain's vertices, in its
    /// own parameter along); a corner face where two attached sides meet, its far sides where the
    /// other side's strip ends, split at either chain's vertices inside it; and the core, the rest.
    /// Strips stop at the corner faces. Refused when the cage cannot be carried across to one
    /// tensor surface, or when the strips of opposite sides overlap ([`TSpline::attach_rule`]
    /// keeps them apart). An atlas is cut chart by chart ([`TSpline::attached_pieces_on`]).
    pub fn attached_pieces(
        &self,
        sides: &[(Side, usize)],
        splits: &[(Side, Vec<f64>)],
    ) -> SplineResult<Pieces> {
        if self.atlas.is_some() {
            return Err(SplineError::Unsupported(
                "a sheet of several charts is cut into pieces chart by chart (attached_pieces_on)"
                    .into(),
            ));
        }
        self.check_sides(sides)?;
        let one = self.as_one_tensor();
        if !one.mesh.is_regular() {
            return Err(SplineError::Unsupported(
                "an attached sheet whose cage cannot be carried across to one tensor surface"
                    .into(),
            ));
        }
        let tensor = one.to_tensor()?.clamped()?;
        let [ds, dt] = one.domain();
        let attached = |side: Side| sides.iter().any(|&(s, _)| s == side);
        for (k, (side, values)) in splits.iter().enumerate() {
            if !attached(*side) {
                return invalid(format!(
                    "split points for side {side:?}, which is not attached"
                ));
            }
            if splits.iter().take(k).any(|(s, _)| s == side) {
                return invalid(format!("side {side:?} has two lists of split points"));
            }
            let [lo, hi] = side.along().pick(ds, dt);
            if values.iter().any(|v| !(lo..=hi).contains(v)) {
                return invalid(format!("a split point of side {side:?} is not on it"));
            }
        }
        // The end of a side's first span across.
        let first = |side: Side| -> f64 {
            let ([lo, hi], lines) = side
                .across()
                .pick((ds, one.mesh.s_knots()), (dt, one.mesh.t_knots()));
            if side.is_high() {
                lines.iter().copied().filter(|&x| x < hi).fold(lo, f64::max)
            } else {
                lines.iter().copied().filter(|&x| x > lo).fold(hi, f64::min)
            }
        };
        let end = |side: Side| attached(side).then(|| first(side));
        let s_bands = bands([Side::S0, Side::S1], ds, [end(Side::S0), end(Side::S1)])?;
        let t_bands = bands([Side::T0, Side::T1], dt, [end(Side::T0), end(Side::T1)])?;
        let points = |side: Side| {
            splits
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
        let mut out = Pieces {
            core: None,
            strips: sides.iter().map(|&(s, _)| (s, Vec::new())).collect(),
            corners: Vec::new(),
        };
        for &(t_side, t_range) in &t_bands {
            for &(s_side, s_range) in &s_bands {
                let (strip_side, list) = match (s_side, t_side) {
                    (None, None) => {
                        out.core = Some(cut(s_range, t_range)?);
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
        Ok(out)
    }

    /// The index grid seen from a side.
    fn view(&self, side: Side) -> View<'_> {
        View {
            g: &self.mesh.grid,
            side,
        }
    }

    /// The degrees along and across a side.
    fn degrees(&self, side: Side) -> (usize, usize) {
        let [ps, pt] = self.degree;
        (side.along().pick(ps, pt), side.across().pick(ps, pt))
    }

    /// The frame rows outside a side: the edge row's depth, the side's own frame count.
    fn frame_rows(&self, side: Side) -> usize {
        frame_of(self.frames(), side)
    }

    /// Refuse a side listed twice, a side to be joined (no frame lines where the degree asks for
    /// some: only a sheet side attaches), an order above G2, G1 or G2 on a linear cage, and a
    /// degree across other than 1 or 3.
    fn check_sides(&self, sides: &[(Side, usize)]) -> SplineResult<()> {
        if self.atlas.is_some() {
            return Err(SplineError::Unsupported(
                "a side of a cage of several charts is read along its run (the `…_on` calls), not on chart 0's grid alone".into(),
            ));
        }
        for (k, &(side, order)) in sides.iter().enumerate() {
            if sides.iter().take(k).any(|&(s, _)| s == side) {
                return invalid(format!("side {side:?} is attached more than once"));
            }
            if self.frame_rows(side) != frame_of(sheet_frames(self.degree), side) {
                return invalid(format!(
                    "side {side:?} is to be joined to another chart; only a side of the sheet attaches"
                ));
            }
            if order > 2 {
                return invalid(format!("order G{order} (G0 to G2)"));
            }
            match self.degrees(side).1 {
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
        Ok(())
    }

    /// The side's padded knot vector along it, from the vertices of its edge row (rays that leave
    /// the mesh repeat the end line, 2003 §3), and the degree along. On a cage of one chart the
    /// side's run is its own edge row, and both its ends repeat their end line as the rays there
    /// do; across joins the run reads on by intervals (the `run` submodule).
    fn side_knots(&self, side: Side) -> (Vec<f64>, usize) {
        let view = self.view(side);
        let (p, _) = self.degrees(side);
        let edge = self.frame_rows(side);
        let values: Vec<f64> = (0..view.along())
            .filter(|&a| view.vertex(&self.mesh, a, edge).is_some())
            .map(|a| view.value_along(a))
            .collect();
        (padded(&values, p), p)
    }

    /// The rows next to a side as one tensor B-spline over its first span, checked on the
    /// blending functions: rows `0..=p` complete, each with a vertex at every column of the edge
    /// row, each function's knots along the side the padded knot vector's window at its column,
    /// and its knots across the same at every column of its row. Refused when the side does not
    /// keep the rule.
    fn strip(&self, side: Side) -> SplineResult<Strip> {
        let view = self.view(side);
        let (p_along, p_across) = self.degrees(side);
        let edge = self.frame_rows(side);
        let band = p_across.min(view.across().saturating_sub(1));
        let (knots, _) = self.side_knots(side);
        let broken = || {
            SplineError::Invalid(format!(
                "the cage next to side {side:?} is not one tensor B-spline over its first span (apply the attachment rule first)"
            ))
        };
        let on_row = |c: usize| -> Vec<usize> {
            (0..view.along())
                .filter(|&a| view.vertex(&self.mesh, a, c).is_some())
                .collect()
        };
        let columns = on_row(edge);
        let mut rows = Vec::new();
        let mut depths = Vec::new();
        for c in 0..=band {
            if !view.full(c) || on_row(c) != columns {
                return Err(broken());
            }
            let mut row = Vec::new();
            let mut across: Option<&[f64]> = None;
            for (q, &a) in columns.iter().enumerate() {
                let v = view.vertex(&self.mesh, a, c).ok_or_else(broken)?;
                let (ks, kt) = self.local_knots(v).ok_or_else(broken)?;
                let (along_knots, across_knots) = side.along().pick((ks, kt), (kt, ks));
                if knots.get(q..q + p_along + 2) != Some(along_knots) {
                    return Err(broken());
                }
                match across {
                    None => across = Some(across_knots),
                    Some(r) if r != across_knots => return Err(broken()),
                    Some(_) => {}
                }
                row.push(v);
            }
            rows.push(row);
            depths.push(view.value_across(c));
        }
        Ok(Strip {
            side,
            knots,
            degree: p_along,
            rows,
            depths,
            at: view.value_across(edge),
            limit: if side.is_high() {
                Limit::Left
            } else {
                Limit::Right
            },
        })
    }

    /// `[R_c(τ), R_c′(τ), R_c″(τ)]` for each column `a` (outer) and row `c` (inner) of a strip:
    /// each blending function's cross function, from its own knots, and its first two
    /// derivatives at the side.
    fn cross_jets(&self, strip: &Strip) -> Vec<Vec<[f64; 3]>> {
        let count = strip.rows.first().map_or(0, Vec::len);
        (0..count)
            .map(|a| {
                strip
                    .rows
                    .iter()
                    .map(|row| {
                        row.get(a).and_then(|&v| self.local_knots(v)).map_or(
                            [0.0; 3],
                            |(ks, kt)| {
                                let knots = strip.side.across().pick(ks, kt);
                                let [r, d1, d2, ..] =
                                    local_basis_array(knots, strip.at, strip.limit, 2);
                                [r, d1, d2]
                            },
                        )
                    })
                    .collect()
            })
            .collect()
    }

    /// The cuts that make the cage keep the rule next to one side (module notes): partial rows of
    /// depth up to `p + h + 1` along the whole side (`rows`), and columns that meet rows `0..=p`
    /// without running through them out to the frame (`columns`).
    fn tensor_cuts(&self, side: Side, rows: &mut Vec<Cut>, columns: &mut Vec<Cut>) {
        let view = self.view(side);
        let p = self.degrees(side).1;
        let h = self.frame_rows(side);
        let last = view.across().saturating_sub(1);
        let band = p.min(last);
        for c in 0..=(p + h + 1).min(last) {
            if !view.full(c) {
                rows.push(view.row_cut(view.value_across(c)));
            }
        }
        for a in 0..view.along() {
            let touches = (0..=band.min(last.saturating_sub(1))).any(|c| view.cross_edge(a, c));
            if touches && !(0..band).all(|c| view.cross_edge(a, c)) {
                columns.push(view.column_cut(a, band));
            }
        }
    }

    /// The rows to add between the opposite sides `low` (the low one) and its opposite, attached at
    /// orders `a` and `b`, so their locked rows are apart and their strips do not overlap (module
    /// notes).
    fn spacing_cuts(&self, low: Side, a: usize, b: usize, cuts: &mut Vec<Cut>) {
        let view = self.view(low);
        let (h, far) = (self.frame_rows(low), self.frame_rows(low.opposite()));
        let (first, last) = (h, view.across().saturating_sub(1 + far));
        let between = last.saturating_sub(first + 1);
        let need = (a.saturating_sub(1) + b.saturating_sub(1)).max(1);
        if between >= need {
            return;
        }
        let spans: Vec<[f64; 2]> = (first..last)
            .map(|c| [view.value_across(c), view.value_across(c + 1)])
            .collect();
        let mut pieces: Vec<usize> = spans.iter().map(|_| 1).collect();
        for _ in between..need {
            let mut best: Option<(usize, f64)> = None;
            for (k, (&[lo, hi], &n)) in spans.iter().zip(&pieces).enumerate() {
                let length = (hi - lo) / n as f64;
                if best.is_none_or(|(_, l)| length > l) {
                    best = Some((k, length));
                }
            }
            if let Some(slot) = best.and_then(|(k, _)| pieces.get_mut(k)) {
                *slot += 1;
            }
        }
        for (&[lo, hi], &n) in spans.iter().zip(&pieces) {
            for j in 1..n {
                cuts.push(view.row_cut(lo + (hi - lo) * j as f64 / n as f64));
            }
        }
    }

    /// One side's locked rows fitted to its jets (module notes).
    fn fit_one(&self, side: Side, order: usize, jets: &[[[f64; 3]; 3]]) -> SplineResult<TSpline> {
        let strip = self.strip(side)?;
        let cross = self.cross_jets(&strip);
        let rows = FitStrip {
            knots: &strip.knots,
            closed: false,
            degree: strip.degree,
            rows: &strip.rows,
            cross: &cross,
            edge: self.frame_rows(side),
        };
        let ctrl = fit_rows(&self.ctrl, &rows, order, jets, &format!("side {side:?}"))?;
        TSpline::with_frames(self.mesh.clone(), self.degree, self.frames(), ctrl)
    }

    /// [`TSpline::fit_one`] with an order per piece of the side (`(interval along it, order)`):
    /// each column fitted to its lock depth ([`open_fit_orders`]).
    fn fit_one_pieces(
        &self,
        side: Side,
        pieces: &[PieceOrder],
        jets: &[[[f64; 3]; 3]],
    ) -> SplineResult<TSpline> {
        let strip = self.strip(side)?;
        let cross = self.cross_jets(&strip);
        let rows = FitStrip {
            knots: &strip.knots,
            closed: false,
            degree: strip.degree,
            rows: &strip.rows,
            cross: &cross,
            edge: self.frame_rows(side),
        };
        let orders = if let Some(k) = one_order(pieces) {
            FitOrders::One(k)
        } else {
            open_fit_orders(&strip.knots, strip.degree, pieces)?
        };
        let ctrl = fit_rows_orders(&self.ctrl, &rows, &orders, jets, &format!("side {side:?}"))?;
        TSpline::with_frames(self.mesh.clone(), self.degree, self.frames(), ctrl)
    }

    /// The points of the first inner row of `side` at its columns of lock depth 2 (a column
    /// straddling a G2 piece locks that row too), on a cage of one chart.
    fn deep_points(&self, side: Side, pieces: &[PieceOrder]) -> SplineResult<Vec<usize>> {
        let strip = self.strip(side)?;
        let FitOrders::PerColumn { columns, .. } =
            open_fit_orders(&strip.knots, strip.degree, pieces)?
        else {
            return Ok(Vec::new());
        };
        let inner = strip.rows.get(self.frame_rows(side) + 1);
        Ok(columns
            .iter()
            .enumerate()
            .filter(|(_, k)| **k >= 2)
            .filter_map(|(a, _)| inner.and_then(|row| row.get(a)).copied())
            .collect())
    }
}

/// The one order of a run's pieces, `None` where they differ or there are none.
fn one_order(pieces: &[PieceOrder]) -> Option<usize> {
    let (_, first) = *pieces.first()?;
    pieces.iter().all(|&(_, k)| k == first).then_some(first)
}

/// A strip's rows as the fit reads them (module notes, The fit): the padded knot vector along and
/// its degree, `rows[c][a]` the point (an index into the control points) on the row at depth `c`
/// and column `a`, `cross[a][c]` its `[R_c, R_c′, R_c″]` at the side, and the edge row's depth. A
/// closed run's (`closed`) knots are its columns' values and its end, read periodically (the
/// `loops` notes).
struct FitStrip<'a> {
    knots: &'a [f64],
    closed: bool,
    degree: usize,
    rows: &'a [Vec<usize>],
    cross: &'a [Vec<[f64; 3]>],
    edge: usize,
}

/// The orders a strip's fit reads: one for
/// the whole run, or per column its lock depth (the highest order of the pieces its function's
/// support meets) and per station the order of the piece its jet comes from, whose rows above that
/// order are the cage's own (read before the fit and held fixed).
enum FitOrders {
    /// One order for every column and station: the fit of sides of one order.
    One(usize),
    /// Per column and per station.
    PerColumn {
        columns: Vec<usize>,
        stations: Vec<usize>,
    },
}

impl FitOrders {
    /// The highest order.
    fn top(&self) -> SplineResult<usize> {
        match self {
            Self::One(k) => Ok(*k),
            Self::PerColumn { columns, .. } => columns
                .iter()
                .copied()
                .max()
                .ok_or_else(|| SplineError::Invalid("orders for a run with no column".into())),
        }
    }

    /// Column `a`'s lock depth.
    fn column(&self, a: usize) -> SplineResult<usize> {
        match self {
            Self::One(k) => Ok(*k),
            Self::PerColumn { columns, .. } => columns
                .get(a)
                .copied()
                .ok_or_else(|| SplineError::Invalid(format!("no order for column {a}"))),
        }
    }

    /// The order of station `s`'s jet.
    fn station(&self, s: usize) -> SplineResult<usize> {
        match self {
            Self::One(k) => Ok(*k),
            Self::PerColumn { stations, .. } => stations
                .get(s)
                .copied()
                .ok_or_else(|| SplineError::Invalid(format!("no order for station {s}"))),
        }
    }

    /// Whether the lists fit `count` columns and stations, each order at most 2.
    fn fits(&self, count: usize) -> bool {
        match self {
            // the fit of sides of one order, which refuses an order above 2 where it solves the
            // rows
            Self::One(_) => true,
            Self::PerColumn { columns, stations } => {
                columns.len() == count
                    && stations.len() == count
                    && columns.iter().chain(stations).all(|&k| k <= 2)
            }
        }
    }
}

/// The highest order of a run's pieces (`(interval of the run's parameter, order)`) that meet
/// `support` in an interval, or touch it where none does, each piece also read shifted by each of
/// `shifts`. Refused where no piece meets it: the pieces do not cover the
/// run there.
fn piece_orders_at(
    pieces: &[PieceOrder],
    support: [f64; 2],
    shifts: &[f64],
) -> SplineResult<usize> {
    let [s0, s1] = support;
    let meet = |open: bool| {
        pieces
            .iter()
            .flat_map(|&([lo, hi], k)| shifts.iter().map(move |&d| ([lo + d, hi + d], k)))
            .filter(|&([lo, hi], _)| {
                if open {
                    lo < s1 && hi > s0
                } else {
                    lo <= s1 && hi >= s0
                }
            })
            .map(|(_, k)| k)
            .max()
    };
    meet(true)
        .or_else(|| meet(false))
        .ok_or_else(|| SplineError::Invalid(format!("no piece of the run at {support:?}")))
}

/// The orders of an open strip's columns and stations from its pieces: a column's the highest
/// order of the pieces its function's support meets (in an interval; touching only where none
/// does), a station's the highest of the pieces that hold it (the piece its jet is read from).
fn open_fit_orders(knots: &[f64], degree: usize, pieces: &[PieceOrder]) -> SplineResult<FitOrders> {
    let count = knots.len().saturating_sub(degree + 1);
    let columns = (0..count)
        .map(|a| match (knots.get(a), knots.get(a + degree + 1)) {
            (Some(&s0), Some(&s1)) => piece_orders_at(pieces, [s0, s1], &[0.0]),
            _ => invalid(format!("no support for column {a}")),
        })
        .collect::<SplineResult<Vec<usize>>>()?;
    let stations = stations(knots, degree)
        .into_iter()
        .map(|x| piece_orders_at(pieces, [x, x], &[0.0]))
        .collect::<SplineResult<Vec<usize>>>()?;
    Ok(FitOrders::PerColumn { columns, stations })
}

/// The control points `ctrl` with a strip's locked rows fitted to `jets`, one per station of its
/// knot vector (module notes, The fit); `name` names the side in refusals.
fn fit_rows(
    ctrl: &[HPoint],
    strip: &FitStrip<'_>,
    order: usize,
    jets: &[[[f64; 3]; 3]],
    name: &str,
) -> SplineResult<Vec<HPoint>> {
    fit_rows_orders(ctrl, strip, &FitOrders::One(order), jets, name)
}

/// [`fit_rows`] with an order per column and per station ([`FitOrders`]):
/// the column coefficients interpolated for the rows `0..=` the highest order, a station's rows
/// above its own order the cage's own `A_j` there; column `a` solves its rows `0..=` its depth, the
/// G0 edge placement where that is 0. With one order, [`fit_rows`]'s arithmetic, step for step.
fn fit_rows_orders(
    ctrl: &[HPoint],
    strip: &FitStrip<'_>,
    orders: &FitOrders,
    jets: &[[[f64; 3]; 3]],
    name: &str,
) -> SplineResult<Vec<HPoint>> {
    let order = orders.top()?;
    let stations = if strip.closed {
        loops::closed_stations(strip.knots)
    } else {
        stations(strip.knots, strip.degree)
    };
    let count = strip.rows.first().map_or(0, Vec::len);
    if stations.len() != count || jets.len() != count {
        return invalid(format!(
            "{} jets for the {} stations of {name}",
            jets.len(),
            stations.len()
        ));
    }
    if !orders.fits(count) {
        return invalid(format!("orders that do not fit the columns of {name}"));
    }
    if stations.windows(2).any(|w| matches!(w, [a, b] if !(a < b))) {
        return Err(SplineError::Unsupported(format!(
            "fitting {name}, which has repeated knots along it"
        )));
    }
    if jets
        .iter()
        .any(|jet| jet.iter().take(order + 1).flatten().any(|x| !x.is_finite()))
    {
        return invalid("a jet is not finite");
    }
    let cross = strip.cross;
    // `W_j` per column: Σ_c R_c⁽ʲ⁾(τ) w_c.
    let column_weights: Vec<[f64; 3]> = cross
        .iter()
        .enumerate()
        .map(|(a, rows)| {
            let mut w = [0.0; 3];
            for (row, r) in strip.rows.iter().zip(rows) {
                let wc = row.get(a).and_then(|&v| ctrl.get(v)).map_or(0.0, |h| h.w);
                for (slot, rj) in w.iter_mut().zip(r) {
                    *slot += rj * wc;
                }
            }
            w
        })
        .collect();
    let own = Own { ctrl, orders };
    let alpha = if strip.closed {
        loops::interpolate_closed(strip, &stations, &column_weights, jets, order, &own, name)?
    } else {
        interpolate(strip, &stations, &column_weights, jets, order, &own, name)?
    };
    // Per column, the solved rows from the column coefficients. At G0 on a cage with a frame,
    // the edge point first becomes the side curve's coefficient (`α₀,a / W₀,a`, so with
    // weights 1 the edge row is the side curve's control polygon), and the frame row then
    // solves the absolute formula with it.
    let edge = strip.edge;
    let mut out = ctrl.to_vec();
    for (a, rows) in cross.iter().enumerate() {
        let order = orders.column(a)?;
        if order == 0 && edge > 0 {
            let coefficient = alpha.first().and_then(|column| column.get(a)).copied();
            let weight = column_weights.get(a).map(|w| w[0]);
            let vertex = strip.rows.get(edge).and_then(|row| row.get(a)).copied();
            if let (Some(c0), Some(w0), Some(v)) = (coefficient, weight, vertex) {
                let point = c0 / w0;
                if !(w0 > 0.0 && point.is_finite()) {
                    return invalid(format!(
                        "the edge of {name} cannot be placed at its column {a}"
                    ));
                }
                if let Some(slot) = out.get_mut(v) {
                    *slot = HPoint::weighted(point, slot.w);
                }
            }
        }
        let mut m = [[0.0; 3]; 3];
        let mut rhs = [Vec3::ZERO; 3];
        for (j, (mj, rj)) in m.iter_mut().zip(rhs.iter_mut()).enumerate().take(order + 1) {
            *rj = alpha
                .get(j)
                .and_then(|column| column.get(a))
                .copied()
                .unwrap_or(Vec3::ZERO);
            for (c, (row, r)) in strip.rows.iter().zip(rows).enumerate() {
                let rjc = r.get(j).copied().unwrap_or(0.0);
                if c <= order {
                    if let Some(slot) = mj.get_mut(c) {
                        *slot = rjc;
                    }
                } else if let Some(h) = row.get(a).and_then(|&v| out.get(v)) {
                    *rj -= h.xyz() * rjc;
                }
            }
        }
        let q = solve_small(m, rhs, order).ok_or_else(|| {
            SplineError::Invalid(format!(
                "the rows of {name} cannot be solved at its column {a}"
            ))
        })?;
        for (row, qc) in strip.rows.iter().zip(q).take(order + 1) {
            if let Some(slot) = row.get(a).and_then(|&v| out.get_mut(v)) {
                *slot = HPoint {
                    x: qc.x,
                    y: qc.y,
                    z: qc.z,
                    w: slot.w,
                };
            }
        }
    }
    Ok(out)
}

/// The cage's own rows, which a station on a piece of a lower order is fitted to above its order
/// (read from the cage before the fit and held fixed).
struct Own<'a> {
    ctrl: &'a [HPoint],
    orders: &'a FitOrders,
}

impl Own<'_> {
    /// Whether some station reads rows of the cage's own.
    fn mixed(&self) -> bool {
        matches!(self.orders, FitOrders::PerColumn { .. })
    }

    /// `targets` at station `s` with its rows above its piece's order made the cage's own
    /// `A_j = Σ_a N_a Σ_c R_c⁽ʲ⁾ Q_ac`, `basis` the station's columns with their `N_a`.
    fn keep(
        &self,
        strip: &FitStrip<'_>,
        s: usize,
        basis: &[(usize, f64)],
        targets: &mut [Vec3; 3],
    ) -> SplineResult<()> {
        let k = self.orders.station(s)?;
        for j in (k + 1)..=self.orders.top()? {
            let mut sum = Vec3::ZERO;
            for &(a, na) in basis {
                let Some(rows) = strip.cross.get(a) else {
                    continue;
                };
                for (row, r) in strip.rows.iter().zip(rows) {
                    let rj = r.get(j).copied().unwrap_or(0.0);
                    if let Some(h) = row.get(a).and_then(|&v| self.ctrl.get(v)) {
                        sum += h.xyz() * (na * rj);
                    }
                }
            }
            if let Some(slot) = targets.get_mut(j) {
                *slot = sum;
            }
        }
        Ok(())
    }
}

/// An open strip's column coefficients `α_j,a` for the orders `0..=order` (module notes, The fit,
/// step 1): the targets `A_j` interpolated at the stations in `U`'s space, by the banded normal
/// equations; a station's rows above its piece's order the cage's own ([`Own`]).
fn interpolate(
    strip: &FitStrip<'_>,
    stations: &[f64],
    column_weights: &[[f64; 3]],
    jets: &[[[f64; 3]; 3]],
    order: usize,
    own: &Own<'_>,
    name: &str,
) -> SplineResult<Vec<Vec<Vec3>>> {
    let count = strip.rows.first().map_or(0, Vec::len);
    // The interpolation's normal equations and their right-hand sides, one per order.
    let mut normal = Band::new(count, strip.degree).map_err(solve_error)?;
    let mut sums: Vec<Vec<Vec3>> = (0..=order).map(|_| vec![Vec3::ZERO; count]).collect();
    for (s, (&x, jet)) in stations.iter().zip(jets).enumerate() {
        let (first, basis) = basis_derivatives(strip.knots, strip.degree, count, x, 0)
            .ok_or_else(|| SplineError::Invalid(format!("no basis at station {x} of {name}")))?;
        let n: Vec<f64> = basis
            .iter()
            .map(|d| d.first().copied().unwrap_or(0.0))
            .collect();
        let mut wj = [0.0; 3];
        for (i, ni) in n.iter().enumerate() {
            if let Some(cw) = column_weights.get(first + i) {
                for (slot, c) in wj.iter_mut().zip(cw) {
                    *slot += ni * c;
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
            let basis: Vec<(usize, f64)> =
                n.iter().enumerate().map(|(i, &v)| (first + i, v)).collect();
            own.keep(strip, s, &basis, &mut targets)?;
        }
        for (i, &ni) in n.iter().enumerate() {
            for (l, &nl) in n.iter().enumerate().skip(i) {
                normal.add(first + i, first + l, ni * nl);
            }
            for (sum, target) in sums.iter_mut().zip(targets) {
                if let Some(slot) = sum.get_mut(first + i) {
                    *slot += target * ni;
                }
            }
        }
    }
    let factor = normal.factor_rows().map_err(solve_error)?;
    let mut alpha: Vec<Vec<Vec3>> = Vec::new();
    for sum in &sums {
        let coordinate = |f: fn(&Vec3) -> f64| {
            factor
                .substitute(sum.iter().map(f).collect())
                .map_err(solve_error)
        };
        let (xs, ys, zs) = (
            coordinate(|v| v.x)?,
            coordinate(|v| v.y)?,
            coordinate(|v| v.z)?,
        );
        alpha.push(
            xs.into_iter()
                .zip(ys)
                .zip(zs)
                .map(|((x, y), z)| Vec3::new(x, y, z))
                .collect(),
        );
    }
    Ok(alpha)
}

/// The index grid seen from a side: rows by depth from the outermost line, columns along.
#[derive(Clone, Copy)]
struct View<'a> {
    g: &'a Grid,
    side: Side,
}

impl View<'_> {
    /// The number of index lines across the side (its rows).
    fn across(self) -> usize {
        self.side.across().pick(self.g.ns(), self.g.nt())
    }

    /// The number of index lines along the side (its columns).
    fn along(self) -> usize {
        self.side.along().pick(self.g.ns(), self.g.nt())
    }

    /// The grid index of the row at depth `c`.
    fn line(self, c: usize) -> Option<usize> {
        let n = self.across();
        if c >= n {
            return None;
        }
        Some(if self.side.is_high() { n - 1 - c } else { c })
    }

    /// The depth of grid point `(i, j)` from the side.
    fn depth(self, i: usize, j: usize) -> usize {
        let x = self.side.across().pick(i, j);
        if self.side.is_high() {
            self.across().saturating_sub(1).saturating_sub(x)
        } else {
            x
        }
    }

    /// The grid point on column `a` and the row at depth `c`.
    fn point(self, a: usize, c: usize) -> Option<(usize, usize)> {
        let x = self.line(c)?;
        Some(match self.side.across() {
            Dir::S => (x, a),
            Dir::T => (a, x),
        })
    }

    /// The vertex on column `a` and the row at depth `c`.
    fn vertex(self, mesh: &TMesh, a: usize, c: usize) -> Option<usize> {
        let (i, j) = self.point(a, c)?;
        mesh.vertex_at(i, j)
    }

    /// The row at depth `c` is a complete line.
    fn full(self, c: usize) -> bool {
        let Some(x) = self.line(c) else {
            return false;
        };
        let g = self.g;
        match self.side.across() {
            Dir::T => (0..g.ns().saturating_sub(1)).all(|i| g.h(i, x)),
            Dir::S => (0..g.nt().saturating_sub(1)).all(|j| g.v(x, j)),
        }
    }

    /// The unit edge of column `a` between the rows at depths `c` and `c + 1` is present.
    fn cross_edge(self, a: usize, c: usize) -> bool {
        let (Some(x), Some(y)) = (self.line(c), self.line(c + 1)) else {
            return false;
        };
        let lo = x.min(y);
        match self.side.across() {
            Dir::T => self.g.v(a, lo),
            Dir::S => self.g.h(lo, a),
        }
    }

    /// The knot value of the row at depth `c`.
    fn value_across(self, c: usize) -> f64 {
        let g = self.g;
        self.line(c)
            .and_then(|x| self.side.across().pick(g.s.get(x), g.t.get(x)))
            .copied()
            .unwrap_or(f64::NAN)
    }

    /// The knot value of column `a`.
    fn value_along(self, a: usize) -> f64 {
        let g = self.g;
        self.side
            .along()
            .pick(g.s.get(a), g.t.get(a))
            .copied()
            .unwrap_or(f64::NAN)
    }

    /// A row at `value` across, cut along the whole side, frame columns included.
    fn row_cut(self, value: f64) -> Cut {
        let (lo, hi) = (
            self.value_along(0),
            self.value_along(self.along().saturating_sub(1)),
        );
        match self.side.across() {
            Dir::S => Cut::S {
                s: value,
                t0: lo,
                t1: hi,
            },
            Dir::T => Cut::T {
                t: value,
                s0: lo,
                s1: hi,
            },
        }
    }

    /// Column `a` cut from the outermost row to the row at depth `depth`.
    fn column_cut(self, a: usize, depth: usize) -> Cut {
        let (x, y) = (self.value_across(0), self.value_across(depth));
        let (lo, hi, value) = (x.min(y), x.max(y), self.value_along(a));
        match self.side.across() {
            Dir::S => Cut::T {
                t: value,
                s0: lo,
                s1: hi,
            },
            Dir::T => Cut::S {
                s: value,
                t0: lo,
                t1: hi,
            },
        }
    }
}

/// The knot vector of a degree-`p` B-spline whose functions are those of a row of T-spline
/// vertices at `values`: the end values repeated `(p + 1)/2` more times, as rays that leave the
/// mesh repeat the end line (2003 §3; [`TSpline::to_tensor`] pads the same way). The ends of a run
/// of one chart are where its rays leave the mesh; a run across joins pads only its ends at sheet
/// corners.
fn padded(values: &[f64], p: usize) -> Vec<f64> {
    let h = p.div_ceil(2);
    let (Some(&first), Some(&last)) = (values.first(), values.last()) else {
        return Vec::new();
    };
    std::iter::repeat_n(first, h)
        .chain(values.iter().copied())
        .chain(std::iter::repeat_n(last, h))
        .collect()
}

/// The stations of a degree-`p` space on `knots` (module notes): the domain's ends, its interior
/// knots, and `(p − 1)/2` more in each end span at its even fractions (`p − 1` in a lone span).
fn stations(knots: &[f64], p: usize) -> Vec<f64> {
    let count = knots.len().saturating_sub(p + 1);
    let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(count)) else {
        return Vec::new();
    };
    let inner = knots.get(p + 1..count).unwrap_or_default();
    let h = p.saturating_sub(1) / 2;
    let fill =
        |a: f64, b: f64, n: usize| (1..=n).map(move |j| a + (b - a) * j as f64 / (n + 1) as f64);
    let mut out = vec![lo];
    match (inner.first(), inner.last()) {
        (Some(&first), Some(&last)) => {
            out.extend(fill(lo, first, h));
            out.extend_from_slice(inner);
            out.extend(fill(last, hi, h));
        }
        _ => out.extend(fill(lo, hi, 2 * h)),
    }
    out.push(hi);
    out
}

/// The bands of the domain `[lo, hi]` across one parameter: the low side's strip, the middle and
/// the high side's strip, with `ends` where each attached side's strip ends (`None` for a side
/// that is not attached). Refused when the two strips overlap.
fn bands(
    [low, high]: [Side; 2],
    [lo, hi]: [f64; 2],
    ends: [Option<f64>; 2],
) -> SplineResult<Vec<(Option<Side>, [f64; 2])>> {
    let [a, b] = ends;
    let (from, to) = (a.unwrap_or(lo), b.unwrap_or(hi));
    if from > to {
        return invalid(format!(
            "the strips of sides {low:?} and {high:?} overlap (apply the attachment rule first)"
        ));
    }
    let mut out = Vec::new();
    if a.is_some() {
        out.push((Some(low), [lo, from]));
    }
    if from < to {
        out.push((None, [from, to]));
    }
    if b.is_some() {
        out.push((Some(high), [to, hi]));
    }
    Ok(out)
}

/// `[lo, hi]` cut at the values strictly inside it, in order.
fn split_range([lo, hi]: [f64; 2], at: &[f64]) -> Vec<[f64; 2]> {
    let mut inner: Vec<f64> = at.iter().copied().filter(|&x| lo < x && x < hi).collect();
    inner.sort_by(f64::total_cmp);
    inner.dedup();
    let mut out = Vec::new();
    let mut start = lo;
    for x in inner {
        out.push([start, x]);
        start = x;
    }
    out.push([start, hi]);
    out
}

/// A clamped tensor cut to the rectangle `rect` of its domain: each row of control points cut by
/// Boehm insertion ([`crate::knot_cut::segment_guide_data`], NURBS Book §5.3), as
/// [`Tensor::clamped`] cuts to the whole domain.
pub(super) fn restrict(tensor: &Tensor, rect: [[f64; 2]; 2]) -> SplineResult<Tensor> {
    let mut out = tensor.clone();
    for (d, [lo, hi]) in rect.into_iter().enumerate() {
        let [nu, nv] = out.count()?;
        let p = out.degree.get(d).copied().unwrap_or(0);
        let (along, lines) = if d == 0 { (nu, nv) } else { (nv, nu) };
        let knots = out.knots.get(d).cloned().unwrap_or_default();
        let at = |i: usize, j: usize| out.ctrl.get(j * nu + i).copied().unwrap_or(HPoint::ZERO);
        let mut cut_knots = Vec::new();
        let mut rows = Vec::new();
        for line in 0..lines {
            let row: Vec<[f64; 4]> = (0..along)
                .map(|k| if d == 0 { at(k, line) } else { at(line, k) })
                .map(|h| [h.x, h.y, h.z, h.w])
                .collect();
            let (k, r) = crate::knot_cut::segment_guide_data(p, &knots, &row, lo, hi)
                .map_err(|e| SplineError::Invalid(e.to_string()))?;
            cut_knots = k;
            rows.push(r);
        }
        let point = |[x, y, z, w]: [f64; 4]| HPoint { x, y, z, w };
        let len = rows.first().map_or(0, Vec::len);
        let mut ctrl = Vec::new();
        if d == 0 {
            for r in &rows {
                ctrl.extend(r.iter().copied().map(point));
            }
        } else {
            for j in 0..len {
                ctrl.extend(
                    rows.iter()
                        .map(|r| r.get(j).copied().map_or(HPoint::ZERO, point)),
                );
            }
        }
        if let Some(k) = out.knots.get_mut(d) {
            *k = cut_knots;
        }
        out.ctrl = ctrl;
    }
    out.count()?;
    Ok(out)
}

/// The system `Σ_c m[j][c]·x_c = r_j` for `j, c ≤ k` (`k` at most 2), by Cramer's rule; `None`
/// when it is singular or its solution is not finite.
fn solve_small(m: [[f64; 3]; 3], r: [Vec3; 3], k: usize) -> Option<[Vec3; 3]> {
    let [[a, b, c], [d, e, f], [g, h, i]] = m;
    let [r0, r1, r2] = r;
    let x = match k {
        0 => {
            if a == 0.0 {
                return None;
            }
            [r0 / a, Vec3::ZERO, Vec3::ZERO]
        }
        1 => {
            let det = a * e - b * d;
            if det == 0.0 {
                return None;
            }
            [(r0 * e - r1 * b) / det, (r1 * a - r0 * d) / det, Vec3::ZERO]
        }
        2 => {
            let (m0, m1, m2) = (e * i - f * h, d * i - f * g, d * h - e * g);
            let det = a * m0 - b * m1 + c * m2;
            if det == 0.0 {
                return None;
            }
            [
                (r0 * m0 - (r1 * i - r2 * f) * b + (r1 * h - r2 * e) * c) / det,
                ((r1 * i - r2 * f) * a - r0 * m1 + (r2 * d - r1 * g) * c) / det,
                ((r2 * e - r1 * h) * a - (r2 * d - r1 * g) * b + r0 * m2) / det,
            ]
        }
        _ => return None,
    };
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// The interpolation's refusal in a spline's words.
fn solve_error(error: LinearSolveFailure) -> SplineError {
    match error {
        LinearSolveFailure::TooLarge | LinearSolveFailure::Allocation => {
            SplineError::TooLarge(format!("the side's interpolation: {error}"))
        }
        _ => SplineError::Invalid(format!("the side's interpolation: {error}")),
    }
}

#[cfg(test)]
mod tests;
