//! The router's T-splines ([`solidcraft_kernel_api::TSplines`]), as `solidcraft_kernel::tspline`:
//! a T-spline in the interface's plain form ([`TSplineDef`]) checked, its cage read, split and
//! merged, its points' weights changed, its sides attached to edge chains or sketch curves, and its
//! sheet built, by the kernel that runs the call. T-spline Surface saves and edits
//! its T-spline through these; the stub build refuses every one.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::TSplines;
use solidcraft_kernel_api::continuity::Continuity;
use solidcraft_kernel_api::record::Vec3;

pub use solidcraft_kernel_api::tspline::{
    BAND_LEAST, BAND_MOST, CageSquare, FILL_SPANS, MAX_CHARTS, MAX_POINTS, MAX_VALENCE, MAX_WEIGHT, MIN_WEIGHT, TAddedLine, TAttached, TBand,
    TBandSeam, TChain, TChart, TCurve, TDir, TFill, TFillFamily, TFillLayout, TFillRebased, TFillSaved, TFillSide, TFilled, TFlip, TJoin, TMarkClass,
    TNet, TReplace, TReplaceFit, TReplaced, TReweighted, TRimMark, TRowCut, TRuled, TRun, TSeam, TSheetSide, TSide, TSplineDef, TSplineError, TSplit,
    TStar, TTie, TTightCorners, TWeightChange, TWeightRange, sentence,
};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Body, Result, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The stub build's refusal.
#[cfg(not(feature = "solidcore"))]
fn no_kernel<T>() -> std::result::Result<T, TSplineError> {
    Err(TSplineError::Unsupported(NO_KERNEL.into()))
}

/// A flat cage over `size` (along x and y, its corner at the origin): `spans` squares each way,
/// degree `degree` both ways.
///
/// # Errors
/// [`TSplineError`]: a size, span count or degree the kernel refuses; always in the stub build.
pub fn flat_cage(size: [f64; 2], spans: [usize; 2], degree: usize) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_flat_cage(size, spans, degree),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// A flat polygon of `n` sides inscribed in the `size[0] × size[1]` ellipse round the origin (a
/// corner on +y): `n` charts of `spans × spans` squares round one star point at the origin, degree
/// `degree` both ways.
///
/// # Errors
/// [`TSplineError`]: a side count, size, span count or degree the kernel refuses; always in the
/// stub build.
pub fn polygon_cage(n: usize, size: [f64; 2], spans: usize, degree: usize) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_polygon_cage(n, size, spans, degree),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The star points of `ts`, with the note each one's result needs: none on a cage of one chart.
///
/// # Errors
/// As [`check`].
pub fn stars(ts: &TSplineDef) -> std::result::Result<Vec<TStar>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_stars(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The sides of the sheet `ts` makes: every chart side not joined to another, with the control
/// points along it.
///
/// # Errors
/// As [`check`].
pub fn sides(ts: &TSplineDef) -> std::result::Result<Vec<TSheetSide>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_sides(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The name of the side of the sheet that chart `chart`'s side `side` lies on: the run of chart
/// sides between two corners of the sheet, named by its lowest chart's side, as an attachment is
/// saved. On a cage of one chart, `(0, side)`.
///
/// # Errors
/// As [`check`]; a chart the cage does not have, a joined side, a loop round a ring of charts (not
/// yet built); always in the stub build.
pub fn sheet_run(ts: &TSplineDef, chart: usize, side: TSide) -> std::result::Result<(usize, TSide), TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_sheet_run(ts, chart, side),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The net of `ts` from one build: its lines, squares, frame points, star points and sheet sides.
///
/// # Errors
/// As [`check`].
pub fn net(ts: &TSplineDef) -> std::result::Result<TNet, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_net(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` checked, as the kernel holds it: its points and weights as the kernel reads them back, its
/// runs the maximal ones.
///
/// # Errors
/// [`TSplineError::Invalid`]: a malformed mesh, or points or weights that do not match it; always
/// in the stub build.
pub fn check(ts: &TSplineDef) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_check(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// Whether each control point of `ts` is a frame point: hidden, it follows the cage's edge.
///
/// # Errors
/// As [`check`].
pub fn frame_vertices(ts: &TSplineDef) -> std::result::Result<Vec<bool>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_frame_vertices(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The cage's lines, as pairs of control point indices.
///
/// # Errors
/// As [`check`].
pub fn cage_lines(ts: &TSplineDef) -> std::result::Result<Vec<[usize; 2]>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_cage_lines(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The cage's squares, with the surface's point at each one's middle.
///
/// # Errors
/// As [`check`].
pub fn cage_squares(ts: &TSplineDef) -> std::result::Result<Vec<CageSquare>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_cage_squares(ts),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `delta`, one move per control point, with the frame points' moves set so the edge follows the
/// cage's edge points.
///
/// # Errors
/// As [`check`].
pub fn edge_shares(ts: &TSplineDef, delta: &mut [Vec3]) -> std::result::Result<(), TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_edge_shares(ts, delta),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The weights of `ts` with the picked control points' changed by `change`, and the hidden frame
/// points' weights and places with their share ([`TReweighted`]).
///
/// # Errors
/// As [`check`]; picks, a factor or weights the kernel refuses (a weight outside [`MIN_WEIGHT`] to
/// [`MAX_WEIGHT`] among them); always in the stub build.
pub fn weighted(ts: &TSplineDef, picks: &[usize], change: TWeightChange<'_>) -> std::result::Result<TReweighted, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_weighted(ts, picks, change),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The factors the picked control points' weights may be scaled by ([`TWeightRange`]).
///
/// # Errors
/// As [`weighted`]'s picks; always in the stub build.
pub fn weight_range(ts: &TSplineDef, picks: &[usize]) -> std::result::Result<TWeightRange, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_weight_range(ts, picks),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` with the squares that hold the parameter points `squares` split in four, each square
/// `(chart, [s, t])`; a square in a star point's rings splits its cluster's rings ([`TSplit`]).
///
/// # Errors
/// As [`check`]; a point in no square, a chart the cage does not have.
pub fn split(ts: &TSplineDef, squares: &[(usize, [f64; 2])]) -> std::result::Result<TSplit, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_split(ts, squares),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` with the squares that hold the parameter points `squares` made one, each square
/// `(chart, [s, t])`, all in one chart.
///
/// # Errors
/// As [`check`]; squares that do not make a rectangle, or lie in two charts.
pub fn merge(ts: &TSplineDef, squares: &[(usize, [f64; 2])]) -> std::result::Result<TSplineDef, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_merge(ts, squares),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` with the squares that hold the parameter points `squares` cut in two through their middles,
/// along or across the row they make ([`TRowCut`]), each square `(chart, [s, t])`; a square in a
/// star point's rings splits its cluster's rings ([`TSplit`]).
///
/// # Errors
/// As [`split`]; squares that make no one row, with the tip to pick one.
pub fn split_in_two(ts: &TSplineDef, squares: &[(usize, [f64; 2])], cut: TRowCut) -> std::result::Result<TSplit, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_split_in_two(ts, squares, cut),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// [`merge`], then the attachment rule for `sides` (`(chart, side, order)`), as
/// [`attach_rule`] takes them, on its result ([`TRuled`]); with none, the merge alone.
///
/// # Errors
/// As [`merge`] and [`attach_rule`]; a merge the rule would undo, naming the line, with a tip.
pub fn merge_ruled(
    ts: &TSplineDef,
    squares: &[(usize, [f64; 2])],
    sides: &[(usize, TSide, Continuity)],
) -> std::result::Result<TRuled, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_merge_ruled(ts, squares, sides),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// `ts` as a surface body; with `one_face`, its grid lines carried across first so the sheet is one
/// tensor face. Marks the Loft operation's family used, as a T-spline Surface's saved results name
/// it (a sheet through control points, as a boundary patch is one through curves).
///
/// # Errors
/// The kernel's refusal; always in the stub build.
pub fn sheet(ts: &TSplineDef, one_face: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            crate::held_kernel::only_solidcore(&[], OpKind::TSplines.name())?;
            Solidcore.tspline_sheet(ts, one_face)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("a T-spline sheet: {NO_KERNEL}"))),
    }
}

/// [`sheet`], with the notes its result carries from the same build: one per star point whose ring
/// is degenerate. Marks the Loft operation's family used, as [`sheet`] does.
///
/// # Errors
/// As [`sheet`].
pub fn sheet_noted(ts: &TSplineDef, one_face: bool) -> Result<(Body, Vec<String>)> {
    let _ = which(OpKind::Loft);
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            crate::held_kernel::only_solidcore(&[], OpKind::TSplines.name())?;
            Solidcore.tspline_sheet_noted(ts, one_face)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("a T-spline sheet: {NO_KERNEL}"))),
    }
}

/// `ts` refined, without changing its surface, so each side in `sides` (`(chart, side, order)`, on
/// a cage of several charts the whole side of the sheet it lies on) can be attached at its order,
/// with the lines added first to close it to analysis-suitability ([`TRuled`]).
///
/// # Errors
/// As [`check`]; an order the cage cannot take (G1 and up on a linear cage, G3 and up on any), a
/// side [`sheet_run`] refuses, a cage of several charts that would need refining across its joins
/// (not yet built).
pub fn attach_rule(ts: &TSplineDef, sides: &[(usize, TSide, Continuity)]) -> std::result::Result<TRuled, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_attach_rule(ts, sides),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// Whether each control point of `ts` is locked by attaching `sides` (`(chart, side, order)`, as
/// [`attach_rule`] takes them): the points the attachment sets, which a move may not take.
///
/// # Errors
/// As [`check`]; an order past G2.
pub fn locked(ts: &TSplineDef, sides: &[(usize, TSide, Continuity)]) -> std::result::Result<Vec<bool>, TSplineError> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_locked(ts, sides),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => no_kernel(),
    }
}

/// The bodies whose edges the sides in `ties` run along.
#[cfg(feature = "solidcore")]
fn tied<'a>(ties: &[TTie<'a, Body>]) -> Vec<&'a Body> {
    ties.iter()
        .filter_map(|tie| match &tie.chain {
            solidcraft_kernel_api::tspline::TChain::Edges { target, .. } => Some(*target),
            _ => None,
        })
        .collect()
}

/// `ts` as a surface body with its sides tied to edge chains of other bodies or to sketch curves
/// (`ties`), with the
/// cage as fitted, its locked points, how each side meets its chain, and the flip widgets. Marks
/// the Loft operation's family used, as [`sheet`] does.
///
/// # Errors
/// The kernel's refusal, naming its cause; always in the stub build.
pub fn attached_sheet(ts: &TSplineDef, ties: &[TTie<'_, Body>]) -> Result<TAttached<Body>> {
    let _ = which(OpKind::Loft);
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            crate::held_kernel::only_solidcore(&tied(ties), OpKind::TSplines.name())?;
            Solidcore.tspline_attached_sheet(ts, ties)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("an attached T-spline sheet: {NO_KERNEL}"))),
    }
}

/// The opening `fill` names filled with a T-spline sheet, sewn into its body or a body of its own
/// ([`TFilled`]); a saved fill built again from the start its rim gives now plus its offsets. Marks
/// the Loft operation's family used, as [`sheet`] does.
///
/// # Errors
/// The kernel's refusal, naming its cause and a way out; always in the stub build.
pub fn fill(fill: &TFill<'_, Body>) -> Result<TFilled<Body>> {
    let _ = which(OpKind::Loft);
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            crate::held_kernel::only_solidcore(&[fill.target], OpKind::TSplines.name())?;
            Solidcore.tspline_fill(fill)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("a T-spline fill: {NO_KERNEL}"))),
    }
}

/// `cage`, the cage of the fill `fill` names, after an edit of its grid, rebased: closed under its
/// sides' rule, the start solved on it, the offsets its absolute points less the start
/// ([`TFillRebased`]).
///
/// # Errors
/// The kernel's refusal, naming its cause; always in the stub build.
pub fn fill_rebase(fill: &TFill<'_, Body>, cage: &TSplineDef) -> Result<TFillRebased> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_fill_rebase(fill, cage),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("rebasing a T-spline fill: {NO_KERNEL}"))),
    }
}

/// The face `replace` names replaced by a T-spline sheet sewn into its body ([`TReplaced`]); a saved
/// replacement built again from the start and fit on its grid plus its offsets. Marks the Loft
/// operation's family used, as [`sheet`] does.
///
/// # Errors
/// The kernel's refusal, naming its cause and a way out; always in the stub build.
pub fn replace(replace: &TReplace<'_, Body>) -> Result<TReplaced<Body>> {
    let _ = which(OpKind::Loft);
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            crate::held_kernel::only_solidcore(&[replace.target], OpKind::TSplines.name())?;
            Solidcore.tspline_replace(replace)
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("a T-spline replacement: {NO_KERNEL}"))),
    }
}

/// [`fill_rebase`] for a replacement ([`TReplace`]).
///
/// # Errors
/// The kernel's refusal, naming its cause; always in the stub build.
pub fn replace_rebase(replace: &TReplace<'_, Body>, cage: &TSplineDef) -> Result<TFillRebased> {
    match which(OpKind::TSplines) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tspline_replace_rebase(replace, cage),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("rebasing a T-spline replacement: {NO_KERNEL}"))),
    }
}
