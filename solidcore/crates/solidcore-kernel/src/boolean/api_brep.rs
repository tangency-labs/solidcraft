//! High-level boolean entry points (`SM_API`): two-B-rep booleans (union, difference,
//! intersection, merge, with or without merge options, non-manifold, with the
//! intersection edges, piecewise), planar 2D booleans, N-ary booleans over a list of
//! B-reps, booleans between lists of B-reps or surfaces, and CSG trees in postfix
//! notation.
//!
//! Upstream: `source/SM_API/src/SmApiBrep.cpp`, `source/SM_API/inc/SmApiBrep.h`.
//!
//! | Rust                                          | Upstream                                     |
//! |-----------------------------------------------|----------------------------------------------|
//! | `merge_breps_inputs_are_valid` (private)      | `SmApiMergeBrepsInputsAreValid` (static)     |
//! | `merge_breps_kernel_operation` (private)      | `SmApiMergeBrepsKernelOperation` (static)    |
//! | `validate_boolean_operands` (private)         | `SmApiValidateBooleanOperands` (static)      |
//! | `merge_boolean` (private)                     | the shared body of the two-B-rep entry points |
//! | [`boolean`], [`BooleanOutcome`]               | `SmApiBoolean`                               |
//! | [`boolean_union`]                             | `SmApiBooleanUnion`                          |
//! | [`boolean_difference`]                        | `SmApiBooleanDifference`                     |
//! | [`boolean_intersection`]                      | `SmApiBooleanIntersection`                   |
//! | [`boolean_merge`]                             | `SmApiBooleanMerge`                          |
//! | [`merge_breps`]                               | `SmApiMergeBreps`                            |
//! | [`boolean_with_options`]                      | `SmApiBooleanWithOptions`                    |
//! | [`boolean_with_curves`], [`BooleanWithCurves`] | `SmApiBooleanWithCurves`                    |
//! | [`boolean_2d`], [`Boolean2dOutcome`]          | `SmApiBoolean2d`                             |
//! | [`non_manifold_boolean`]                      | `SmApiNonManifoldBoolean`                    |
//! | [`piecewise_merge`], [`PiecewiseMergeOutcome`] | `SmApiPiecewiseMerge`                       |
//! | [`boolean_lists`], [`BooleanListsResult`]     | `SmApiBooleanLists`                          |
//! | [`boolean_trees`]                             | `SmApiBooleanTrees`                          |
//! | [`tessellate_boundaries`]                     | `SmApiTessellateBoundaries`                  |
//!
//! Deviations:
//! - **Ownership.** Upstream passes `SmBrep*` operands that the kernel modifies in
//!   place (the first becomes `rpResult`) or deletes (the second). The port takes the
//!   operands by value and returns the result; a second operand upstream keeps
//!   (`SM_BO_PARTIAL_MERGE`, `SM_BO_IMPRINT_CLASSIFY`, `bKeepOtherBrep`) is handed
//!   back in [`BooleanOutcome::other`]. A `NULL` operand, the same B-rep passed twice
//!   (`SmApiValidateBooleanOperands`) and a `NULL` or duplicate list entry
//!   (`SmApiMergeBrepsInputsAreValid`) cannot be expressed with owned values, so those
//!   checks reduce to the remaining ones. Operands rejected by a two-B-rep entry point
//!   are dropped (upstream leaves them with the caller); [`merge_breps`] takes the list
//!   `&mut` and leaves it untouched on rejection, as upstream. [`boolean_2d`] hands both
//!   operands back when upstream leaves them unassigned (an operand without faces);
//!   [`piecewise_merge`] always hands the second operand back (upstream imprints but
//!   does not delete it).
//! - **Intersection edges.** [`boolean_with_curves`] returns `SmMerge::m_vEdges` (the
//!   common edges `ManifoldBoolean` collected on the first B-rep, which
//!   `NonManifoldBoolean` also runs) as ids into the result, in that order. Upstream
//!   copies the non-null pointers without checking that the edges survived the rest of
//!   the merge; an id may likewise name an edge the result no longer has.
//! - **Out-params.** `rpResult`, `rResultBreps` / `rResultSurfaces` are return values;
//!   on failure there is none (upstream clears `rpResult`).
//! - **Context.** `SmApiGetOrCreateContext()` is the caller's [`Kernel`], taken by
//!   every entry point (the merge engine reads its tolerances).
//! - **Statuses.** `SM_ERR_INVALID_INPUT` is [`SolidError::InvalidInput`]; `SM_ERR`
//!   is a [`SolidError::Failed`] whose comparison status is [`crate::error::SM_ERR`].
//! - **2D booleans.** [`boolean_2d`] runs `SmPrimitiveCreation::Boolean2D` (static
//!   upstream) on a [`PrimitiveCreation`] without primitive B-rep, as `merge::p3` does
//!   for planar list operands, with the operands' marks and an arena-only notification
//!   store ([`CopyNotifyState`]).
//! - **Piecewise merge.** [`piecewise_merge`] builds `SmMerge(*pContext, pBrep1,
//!   pBrep2)` as a merge session of a [`PrimitiveModel`] over both operands and runs its
//!   `PiecewiseMerge(NULL, FALSE, bCreateNewBrepsForFaces, rpResult)`.
//! - **Dependencies.** List folding and tree evaluation call `merge::p3`; its
//!   construction and topology calls retain narrowly scoped dependency errors. The
//!   two-B-rep entry points build the merge (`boolean.merge_p2`, through
//!   `merge::p3`'s `DependencyMerge`, which keeps it as the `boolean.merge_p4` engine),
//!   then call `SmBrep::IsManifoldSolid` (`topology.brep_p2`) and `ManifoldBoolean`
//!   (`boolean.merge_p4`) or `NonManifoldBoolean` (`boolean.merge_p3`).
//! - **List context.** `boolean_lists` takes a mutable kernel for the connected
//!   component traversal's mark locks.
//! - **Nullable tree output.** Tree operands are `Option<Brep>` slots, preserving
//!   consumed entries on failure and defined null outputs of repeated leaves.
//! - **Attributes.** Upstream's attributes live on the operands' objects, which the merge
//!   edits in place. Here each [`Brep`] owns its attributes ([`Brep::add_attribute`]):
//!   the two-B-rep entry points move both operands' attributes into the merge's store
//!   under the merge's names of their objects, the merge's notifications propagate them
//!   with SMLib's handlers, and the attributes left on the result's (and a kept other
//!   B-rep's) objects go back to those B-reps; those of objects the merge deleted are
//!   cleared as upstream's destructors do. A reference attribute on objects of both
//!   returned B-reps becomes one attribute per B-rep. [`merge_breps`] and
//!   [`boolean_trees`] do the same for every merge they run. [`boolean_lists`] carries
//!   each list B-rep's attributes into its operand copies (`SM_NO_COPY`), through the
//!   merge and to every component B-rep it returns; a reference attribute shared by
//!   several output B-reps (or with the inputs, which keep theirs) becomes one per
//!   B-rep. `SM_BO_EXTRACT_SEPARATE`'s component B-reps are not returned by any entry
//!   point here (it is rejected), so their attributes stay in the merge's store.
//! - The debug drawing (`SM_DEBUG_CODE`) and `SM_ASSERT_VALID` checks are not ported.
//! - **`SmApiTessellateBoundaries`.** The B-rep is a reference (no `NULL` check); its
//!   out-arrays are the returned [`BoundaryTessellation`], whose `complete` flag is
//!   upstream's `SM_ERR` with partial output. An invalid angle tolerance is
//!   [`SolidError::InvalidInput`] (upstream clears the arrays).
//! - **Cached topology.** Every returned B-rep has the port's own cached fields
//!   ([`crate::topology::Edge::vertices`], `Face::shell`, ..., which topology edits
//!   inside the merge do not maintain) rewritten from its use links by
//!   [`Brep::refresh_cached_topology`]; nothing else changes.

use crate::boolean::gathered::{Gathered, Held};
use crate::boolean::merge::MergeOptions;
use crate::error::boolean::{BooleanFailure, BooleanStage};
use crate::error::{ignored, Result, SolidError};
use crate::geom::a_object::BooleanOperation;
use crate::kernel::Kernel;
use crate::primitive::primitive_creation::model::PrimitiveModel;
use crate::primitive::primitive_creation::p1::PrimitiveCreation;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::{self as brep_p1, BoundaryTessellation};
use crate::topology::brep::p2::CopyNotifyState;
use crate::topology::{Brep, EdgeId};
use cad_geom::disjoint::{join_least, root};

/// The planar 2D boolean operations of [`boolean_2d`] (`Sm2DBooleanOperationType`).
pub use crate::primitive::primitive_creation::p1::Boolean2d;

const OP_BOOLEAN: &str = "boolean::api_brep::boolean";
const OP_MERGE_BREPS: &str = "boolean::api_brep::merge_breps";
const OP_PIECEWISE: &str = "boolean::api_brep::piecewise_merge";

/// The outcome of a two-B-rep boolean ([`boolean`], [`boolean_with_options`]).
#[derive(Debug)]
pub struct BooleanOutcome {
    /// `rpResult`: the first operand, modified in place by the merge.
    pub result: Brep,
    /// The second operand when the operation keeps it (`SM_BO_PARTIAL_MERGE`,
    /// `SM_BO_IMPRINT_CLASSIFY`, or [`MergeOptions::keep_other_brep`]); `None` when
    /// upstream deletes it.
    pub other: Option<Brep>,
}

/// The outcome of [`boolean_with_curves`].
#[derive(Debug)]
pub struct BooleanWithCurves {
    /// The result and the second operand when kept, as [`boolean`]'s.
    pub outcome: BooleanOutcome,
    /// `rIntersectionEdges`: the merge's common edges on the first B-rep
    /// (`SmMerge::m_vEdges`), ids into [`BooleanOutcome::result`].
    pub intersection_edges: Vec<EdgeId>,
}

/// The outcome of a successful [`boolean_2d`].
#[derive(Debug)]
pub enum Boolean2dOutcome {
    /// `rpResult`: the first operand, modified; the second was consumed.
    Result(Brep),
    /// An operand has no faces: upstream succeeds without assigning `rpResult` or
    /// deleting the second operand, so both come back unchanged.
    Unassigned {
        /// The first operand.
        brep1: Brep,
        /// The second operand (boxed: keeps the variants of similar size).
        brep2: Box<Brep>,
    },
}

/// The outcome of [`piecewise_merge`].
#[derive(Debug)]
pub struct PiecewiseMergeOutcome {
    /// `rpResult`: the first operand, modified.
    pub result: Brep,
    /// The second operand, imprinted but not deleted.
    pub other: Brep,
}

/// The outputs of [`boolean_lists`].
pub use crate::boolean::merge::p3::BooleanListsResult;

/// Validates a public N-ary boolean input list without consuming it
/// (`SmApiMergeBrepsInputsAreValid`): at least two B-reps. Upstream also rejects a
/// `NULL` or repeated entry, which owned values cannot be.
fn merge_breps_inputs_are_valid(breps: &[Brep]) -> bool {
    breps.len() >= 2
}

/// Maps the public boolean operation to `SmMerge::merge_breps`' legacy zero-based
/// operation selector (`SmApiMergeBrepsKernelOperation`): union 0, intersection 1,
/// difference 2, merge 3; `None` for every other operation.
fn merge_breps_kernel_operation(operation: BooleanOperation) -> Option<u32> {
    match operation {
        BooleanOperation::Union => Some(0),
        BooleanOperation::Intersection => Some(1),
        BooleanOperation::Difference => Some(2),
        BooleanOperation::Merge => Some(3),
        _ => None,
    }
}

/// Validates the operands of a two-B-rep boolean before the kernel modifies or
/// deletes either of them (`SmApiValidateBooleanOperands`). `SM_BO_EXTRACT_SEPARATE`
/// has no single result (upstream's kernel deletes both inputs and leaves the pieces
/// in `SmMerge` members that nothing frees). Upstream also rejects a `NULL` operand
/// and the same B-rep twice, which owned values cannot be.
fn validate_boolean_operands(operation: BooleanOperation) -> Result<()> {
    if operation == BooleanOperation::ExtractSeparate {
        return Err(SolidError::invalid_input(
            OP_BOOLEAN,
            "SM_BO_EXTRACT_SEPARATE has no single result",
        ));
    }
    Ok(())
}

/// Which `SmMerge` method a two-B-rep entry point runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MergeMethod {
    /// `ManifoldBoolean` when both operands are manifold solids
    /// (`SmBrep::IsManifoldSolid`), else `NonManifoldBoolean`.
    ByOperands,
    /// `NonManifoldBoolean` (`SmApiNonManifoldBoolean`).
    NonManifold,
}

/// One edge of a boolean operand, as [`glue_self_touching_edges`] compares them: its
/// vertices (the lower index first), its shell, its faces, and its curve's kind (the shell,
/// faces and kind only for an edge that shares its vertices with another).
struct TouchingEdge {
    edge: EdgeId,
    start: crate::topology::VertexId,
    ends: (u32, u32),
    shell: Option<crate::topology::ShellId>,
    faces: Vec<crate::topology::FaceId>,
    /// A face on both sides of the edge that is not to be glued ([`edge_faces`]).
    apart: bool,
    kind: Option<core::mem::Discriminant<crate::curve::curve::p2::CurveKind>>,
}

impl TouchingEdge {
    /// Whether `other` may be a second copy of this edge, before its geometry is compared:
    /// the same vertices and curve kind, both on faces (not wires), and neither kept apart. The
    /// faces against those already glued are checked by [`copy_pairs`]. The shells may differ: the record round trip leaves a solid touching
    /// itself in two shells joined along the line, and the kernel shares one edge between
    /// shells that touch.
    fn may_copy(&self, other: &Self) -> bool {
        self.shell.is_some()
            && other.shell.is_some()
            && !self.apart
            && !other.apart
            && self.ends == other.ends
            && self.kind.is_some()
            && self.kind == other.kind
    }
}

/// What the gluing does with a copy of a line that has one face on both of its sides (a crack
/// edge), as the tip of a notch has that runs along a face and ends inside it (#38620).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cracks {
    /// Glued like any other, at the seam of a closed surface too: for a cut, an intersect and a
    /// split ([`glue_touching_edges`]), which can part the solid at the line.
    Glued,
    /// Left apart, for a union and every other operation. A union can close the notch's open end,
    /// and the line then ends inside the face at both ends. Of a glued line the merge keeps the
    /// notch's walls only, not the face it lies in, and the next cut across it is refused.
    Left,
}

/// The edges to glue, `(surviving, to_delete, orientation)`: in each bucket of edges that
/// share their vertices (indices into `touches`), each edge not yet glued away keeps every
/// later edge that [`TouchingEdge::may_copy`] it, shares no face with it **or with any copy
/// already glued into it**, and whose curve `coincide` proves within the tolerance. So a
/// face lies on both sides of the glued edge only where it does on one of the copies, however
/// many copies a bucket holds.
///
/// # Errors
///
/// Those of `coincide`.
fn copy_pairs(
    touches: &[TouchingEdge],
    crowded: &[Vec<usize>],
    mut coincide: impl FnMut(EdgeId, EdgeId) -> Result<bool>,
) -> Result<
    Vec<(
        EdgeId,
        EdgeId,
        crate::nurbs::b_spline_surface_n_lib::p2::OrientType,
    )>,
> {
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use std::collections::BTreeSet;

    let mut pairs = Vec::new();
    let mut taken: BTreeSet<EdgeId> = BTreeSet::new();
    for bucket in crowded {
        for (n, &i) in bucket.iter().enumerate() {
            let Some(first) = touches.get(i) else {
                continue;
            };
            if taken.contains(&first.edge) {
                continue;
            }
            // the faces of the glued edge so far: this edge's and every accepted copy's
            let mut faces: BTreeSet<crate::topology::FaceId> =
                first.faces.iter().copied().collect();
            for &j in bucket.iter().skip(n + 1) {
                let Some(other) = touches.get(j) else {
                    continue;
                };
                if taken.contains(&other.edge)
                    || !first.may_copy(other)
                    || other.faces.iter().any(|f| faces.contains(f))
                    || !coincide(first.edge, other.edge)?
                {
                    continue;
                }
                let orientation = if first.start == other.start {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                };
                pairs.push((first.edge, other.edge, orientation));
                taken.insert(other.edge);
                faces.extend(other.faces.iter().copied());
            }
        }
    }
    Ok(pairs)
}

/// Not upstream: a bound `d` such that every point of curve `a` over `ia` is within `d` of a
/// point of curve `b` over `ib` and every point of `b` over `ib` within `d` of a point of `a`
/// over `ia` (their Hausdorff distance), every rounding of computing it included; `None` when
/// no bound is certain for the pair, which then is not glued.
///
/// - Two lines: each edge is the segment between its curve's points at its interval's ends
///   ([`Line::segment_over`](crate::curve::line::Line::segment_over), each end with the error
///   bound of its coordinates). With the ends paired either way round, the distance between
///   `(1 - s) a0 + s a1` and `(1 - s) b0 + s b1` is at most `(1 - s)|a0 - b0| + s|a1 - b1|`
///   (the triangle inequality), so at most the larger end distance at every `s`: both
///   segments lie within it of each other. The pairing with the smaller bound is taken; each
///   end's coordinate error `e` moves it by at most `sqrt(3) e < 2 e`.
/// - Two B-splines (no other kind: their evaluation is their NURB's), each interval inside its
///   NURB's domain: [`certified_hausdorff`](crate::nurbs::crv_deviation::certified_hausdorff)
///   of the NURBs over the two intervals, which need not be equal (two edges computed apart
///   end at parameters that differ in the last bits, #11652). Intervals that share no more
///   than a point (two edges along one curve written over unrelated parameter ranges) are
///   bounded by [`certified_chain_hausdorff`](crate::nurbs::crv_deviation::certified_chain_hausdorff)
///   instead, whatever the parameterisations; 2D NURBs have no bound. A rational NURB (positive weights) is bounded
///   through its non-rational twin, the bound grown by how far the two are apart
///   ([`unweighted`](crate::nurbs::crv_deviation::unweighted)): a STEP part's straight edge
///   written as a rational spline with weights a hair off 1 lies along a line edge beside it.
/// - An ellipse and a B-spline or another ellipse (#21801): their NURBs (the ellipse's rational
///   quadratic one) over the two intervals, bounded through the circle of the (first)
///   ellipse's center, axes and X radius
///   ([`hausdorff_about_circle`](crate::nurbs::circle_deviation::hausdorff_about_circle)),
///   whatever their parameterisations: a circular arc and a curve computed along it (an
///   intersection's section curve) are parameterised apart. A pair not running along that
///   circle, or turning half of it or more, has no bound.
/// - A line and a B-spline (either way round): the line's segment over its interval (each end
///   with its coordinates' error bound, as for two lines) against the B-spline's NURB over its
///   interval ([`certified_segment_hausdorff`](crate::nurbs::crv_deviation::certified_segment_hausdorff)),
///   whatever their parameterisations: a line edge and a curve an intersection computed
///   along it run at different speeds. A rational NURB is bounded through its non-rational
///   twin, as for two B-splines; a 2D NURB has no bound.
/// - Every other pair: no bound.
pub(crate) fn coincidence_bound(
    a: &crate::curve::curve::p2::Curve,
    ia: &crate::geom::extent1d::Extent1d,
    b: &crate::curve::curve::p2::Curve,
    ib: &crate::geom::extent1d::Extent1d,
) -> Option<f64> {
    use crate::curve::curve::p2::CurveKind;
    use crate::nurbs::crv_deviation::{certified_chain_hausdorff, certified_hausdorff, norm_up};
    use crate::nurbs::math::gamma;

    match (a.kind(), b.kind()) {
        (CurveKind::Line(la), CurveKind::Line(lb)) => {
            let [(a0, ea0), (a1, ea1)] = la.segment_over(ia)?;
            let [(b0, eb0), (b1, eb1)] = lb.segment_over(ib)?;
            let dist =
                |p: crate::Point3, q: crate::Point3| norm_up(p.x - q.x, p.y - q.y, p.z - q.z);
            let along = dist(a0, b0)?.max(dist(a1, b1)?);
            let across = dist(a0, b1)?.max(dist(a1, b0)?);
            let err = 2.0 * (ea0.max(ea1) + eb0.max(eb1));
            let bound = (along.min(across) + err) * (1.0 + gamma(2));
            bound.is_finite().then_some(bound)
        }
        (CurveKind::BSpline(ca), CurveKind::BSpline(cb)) => {
            let ((na, da), (nb, db)) = (plain_nurb(ca)?, plain_nurb(cb)?);
            let (ra, rb) = ([ia.min(), ia.max()], [ib.min(), ib.max()]);
            // intervals that overlap are bounded over their common part; ones that share no
            // more than a point, along one curve written over unrelated ranges, as a chain
            let h = if ra[0].max(rb[0]) < ra[1].min(rb[1]) {
                certified_hausdorff(&na, ra, &nb, rb).ok()?
            } else {
                certified_chain_hausdorff(&na, ra, &nb, rb).ok()?
            };
            grown(h, da + db)
        }
        (CurveKind::Line(la), CurveKind::BSpline(cb)) => line_and_spline(la, ia, cb, ib),
        (CurveKind::BSpline(ca), CurveKind::Line(lb)) => line_and_spline(lb, ib, ca, ia),
        (CurveKind::Ellipse(e), CurveKind::BSpline(cb)) => about_circle(e, e.base(), ia, cb, ib),
        (CurveKind::BSpline(ca), CurveKind::Ellipse(e)) => about_circle(e, ca, ia, e.base(), ib),
        (CurveKind::Ellipse(e), CurveKind::Ellipse(f)) => {
            about_circle(e, e.base(), ia, f.base(), ib)
        }
        _ => None,
    }
}

/// [`coincidence_bound`] of the line `l` over `il` and the B-spline `b` over `ib`; `None`
/// without one.
fn line_and_spline(
    l: &crate::curve::line::Line,
    il: &crate::geom::extent1d::Extent1d,
    b: &crate::nurbs::b_spline_curve::BSplineCurve,
    ib: &crate::geom::extent1d::Extent1d,
) -> Option<f64> {
    use crate::nurbs::crv_deviation::certified_segment_hausdorff;
    let [(a0, e0), (a1, e1)] = l.segment_over(il)?;
    let (nb, db) = plain_nurb(b)?;
    let h = certified_segment_hausdorff([a0, a1], e0.max(e1), &nb, [ib.min(), ib.max()]).ok()?;
    grown(h, db)
}

/// `b`'s NURB as [`coincidence_bound`] takes it: itself for a non-rational one, and for a
/// rational one its non-rational twin with the bound of how far the two are apart at any
/// parameter ([`unweighted`](crate::nurbs::crv_deviation::unweighted)), which a bound through
/// the twin grows by. `None` for a NURB the twin refuses (2D, a weight not positive).
fn plain_nurb(
    b: &crate::nurbs::b_spline_curve::BSplineCurve,
) -> Option<(crate::nurbs::crv_basic::Curve, f64)> {
    crate::nurbs::crv_deviation::unweighted(b.nurb_ref().ok()?).ok()
}

/// The bound `h` through the non-rational twins grown by their distance `d` from the edges'
/// own curves, rounded up; `None` past the largest number.
fn grown(h: f64, d: f64) -> Option<f64> {
    if d == 0.0 {
        return Some(h);
    }
    let bound = (h + d) * (1.0 + crate::nurbs::math::gamma(1));
    bound.is_finite().then_some(bound)
}

/// [`coincidence_bound`] of the NURBs `a` over `ia` and `b` over `ib` through the circle of
/// `e`'s center, axes and X radius; `None` without one.
fn about_circle(
    e: &crate::curve::ellipse::Ellipse,
    a: &crate::nurbs::b_spline_curve::BSplineCurve,
    ia: &crate::geom::extent1d::Extent1d,
    b: &crate::nurbs::b_spline_curve::BSplineCurve,
    ib: &crate::geom::extent1d::Extent1d,
) -> Option<f64> {
    use crate::nurbs::circle_deviation::{hausdorff_about_circle, RefCircle};
    let position = e.position();
    let circle = RefCircle {
        center: position.origin(),
        x_axis: position.x_axis(),
        y_axis: position.y_axis(),
        radius: e.radius_x,
    };
    let (na, nb) = (a.nurb_ref().ok()?, b.nurb_ref().ok()?);
    hausdorff_about_circle(na, [ia.min(), ia.max()], nb, [ib.min(), ib.max()], &circle)
        .ok()
        .flatten()
}

/// Not upstream (WR-754): the coincident edges along which a solid touches itself, glued back
/// into one edge each.
///
/// A solid touching itself along a line (a hole's bottom meeting two pocket walls along a
/// segment of their corner edge) is one edge of four faces in the form the merge handles. The
/// record format writes such an edge as one edge per face pair (`split_touching`), and the
/// merge of an operand in that form gives a body that is not a closed solid, or
/// fails in `topology_intersector::p1::relate` (1001). So each group of edges with the same
/// two vertices and curve kind, whose faces are all distinct and whose curves are proved
/// within the B-rep tolerance of each other over their whole intervals
/// ([`coincidence_bound`]: a bound over the whole edge, never samples; a pair with no bound,
/// or a NaN, is not glued), is glued into its first edge (`GlueEdgesGeneral`, no gap, with
/// region nesting), whether the copies lie in one shell or in two shells that touch along the
/// line (the round trip leaves a self-touching solid in two). A copy sharing a face with the
/// edge or with a copy already glued into it is not glued ([`copy_pairs`]). Returns the number
/// of edges glued away.
///
/// A copy with one face on both of its sides (a crack edge) is glued like any other for a cut,
/// an intersect (#38620) and a split (#41061), `cracks`. A
/// notch whose tip runs along the bottom face of a block and ends inside it leaves the solid
/// touching itself along the tip, with the bottom face on both sides of the line: the record
/// writes one copy used twice by the bottom face and one between the notch's walls. Such copies
/// were left apart, and a cut that took the notch's end off, and with it the only material
/// joining the two sides, kept them one solid: the walls hung together by one copy and the two
/// halves of the bottom face by the other. The next cut that took one side away opened the
/// solid's region to the outside and lost the other side in it.
///
/// Two round walls that touch from outside (a hole beside a round cut, #41061) leave each wall on
/// both sides of the line, so the record writes one copy used twice by the one wall and one used
/// twice by the other. Either wall can have the seam of its closed surface on the line; the copy
/// is then the seam, and glues the same: its two uses keep their own trim curves, which lie a
/// period apart in the face's parameters, as in the body a boolean makes before its record is
/// written. A seam no other copy runs along is never a pair, and stays as it is.
///
/// The edges are bucketed by their vertex pair; only a bucket of two or more edges has its
/// pairs compared, so a body without self-touch costs one pass over its edges.
///
/// Not upstream (#15449): copies that do not share their vertices, each end written as two
/// vertices at one point, have those vertices glued first ([`split_end_joins`]), so that they
/// share them; when the copies are then not all glued, the operand is put back as it was
/// before the vertex glues and only the copies that shared their vertices are glued.
///
/// # Errors
///
/// Those of the topology walk and the coincidence checks; those of `GlueEdgesGeneral`, and of
/// the vertex glues (`GlueVertices`), that stand for no upstream status ([`crate::error::native_failure`]: a port invariant, a stale
/// id, an unported call, cancellation).
///
/// **A gluing that fails leaves the operand as given.** The glue is all or nothing
/// ([`glue_all_or_none`]): the operand and `k.upstream_ub_passed` are saved before
/// the first pair, and any other failure of `GlueEdgesGeneral` restores them exactly, so the
/// merge then runs as main does (0 is returned). `GlueEdgesGeneral` can fail on a valid operand, both before its
/// first change to the topology (`b.remove_from_edge_list(del)`) and after it:
/// - before: the notifications (`PreEdit`, `MergeInBrep`, each face's `PreEdit`), the
///   intervals and `curve_max_distance_between` of the same-geometry test (orientation
///   `Same`, equal intervals), the vertex reads and the shared-vertex precondition;
/// - after, for each moved use pair: the radial-sector search and its `InvalidInput` errors
///   (an edge or mate without edge use, shell, radial or region), `set_uv_trim_curve`,
///   `edge_remove` of the pair, the sector's mate and loop tests, `set_orientation`,
///   `add_oriented_eu_pair`, a surviving wire's `edge_remove` and vertex-use unlinking, the
///   surviving edge's `set_tolerance` and `destroy` of the deleted edge; then `merge_shells`,
///   `test_closure_split_region_attempt` (whose status is ignored, as upstream), `is_spine`
///   and `test_closure_split_region_edge`.
///
/// A failure at an "after" site would leave the operand half glued, so a check up front
/// cannot replace the snapshot. A snapshot the B-rep cannot take (a cleared surface owner,
/// or nesting past the copy bound) means no gluing at all.
pub(crate) fn glue_self_touching_edges(
    k: &mut Kernel,
    b: &mut Brep,
    cracks: Cracks,
) -> Result<usize> {
    let joins = split_end_joins(k, b, cracks)?;
    if joins.vertices.is_empty() {
        return Ok(glue_copies_sharing_ends(k, b, cracks)?.len());
    }
    // all or nothing over both steps: the operand as given when the copies are not all glued
    let Ok(saved) = b.snapshot() else {
        return Ok(glue_copies_sharing_ends(k, b, cracks)?.len());
    };
    let ub = k.upstream_ub_passed.clone();
    let mut glued = None;
    let mut failure = None;
    {
        // the vertex glues notify as the edge glue does (`glue_all_or_none`): through a
        // state holding the operand's attributes, and no context
        let mut state = crate::topology::brep::p2::ArenaNotifyState::with_attributes_of(b);
        for &(keep, delete) in &joins.vertices {
            if let Err(e) = crate::topology::brep::p5::glue_with_notifications(
                k,
                b,
                Some(keep),
                Some(delete),
                None,
                Some(&mut state.env(None)),
            ) {
                failure = Some(e);
                break;
            }
        }
        // after a failure the snapshot puts the attributes back with the rest
        if failure.is_none() {
            if let Err(e) = state.restore_attributes(b) {
                failure = Some(e);
            }
        }
    }
    if failure.is_none() {
        b.refresh_cached_topology();
        match glue_copies_sharing_ends(k, b, cracks) {
            Ok(pairs) => glued = Some(pairs),
            Err(e) => failure = Some(e),
        }
    }
    if let Some(pairs) = glued.as_ref() {
        if copies_all_glued(&joins.edges, pairs) {
            return Ok(pairs.len());
        }
    }
    b.restore(saved);
    k.upstream_ub_passed = ub;
    if let Some(e) = failure {
        // a port defect or a cancellation goes on; an ordinary failure merges as given
        crate::error::native_failure::<()>(Err(e))?;
    }
    Ok(glue_copies_sharing_ends(k, b, cracks)?.len())
}

/// Not upstream (#41061): the copies of each line `b` touches itself along glued back into one
/// edge, a copy with one face on both of its sides too, as a cut's operands are before their
/// merge (`glue_self_touching_edges`). For a caller that parts a solid with
/// [`BooleanOperation::Slice`], which leaves such copies apart: the two sides of the line then
/// hang together by them, and stay one solid where nothing else joins them. Returns the number
/// of edges glued away. When copies that do not share their end vertices cannot all be glued,
/// that step is undone and only the copies that share them are glued, which can still change `b`
/// and count; when that fails too, `b` is left as given and 0 is returned.
///
/// # Errors
///
/// Those of the topology walk and the coincidence checks, and those of the gluing that stand for
/// no upstream status (a port defect, a cancellation).
pub fn glue_touching_edges(k: &mut Kernel, b: &mut Brep) -> Result<usize> {
    glue_self_touching_edges(k, b, Cracks::Glued)
}

/// Whether every pair of copies in `needed` ended in one edge: the edges are joined by the
/// pairs `glued` glued (`(surviving, deleted)`, each copy glued into the first of its bucket),
/// so two copies are one edge when the glued pairs connect them, directly or through a third
/// glued into both. A pair the edge glue left apart (a third copy within the tolerance of a
/// second but not of the first) fails it, and [`glue_self_touching_edges`] then undoes the
/// vertex glues.
fn copies_all_glued(needed: &[(EdgeId, EdgeId)], glued: &[(EdgeId, EdgeId)]) -> bool {
    use std::collections::BTreeMap;

    let mut into: BTreeMap<EdgeId, EdgeId> = BTreeMap::new();
    for &(surviving, deleted) in glued {
        into.insert(deleted, surviving);
    }
    // the edge a copy ended in: a chain no longer than the number of glued pairs
    let last = |mut e: EdgeId| {
        for _ in 0..=into.len() {
            match into.get(&e) {
                Some(&s) if s != e => e = s,
                _ => break,
            }
        }
        e
    };
    needed.iter().all(|&(x, y)| last(x) == last(y))
}

/// The vertex glues [`glue_self_touching_edges`] makes before gluing the copies of a line a
/// solid touches itself along whose copies do not share their vertices, and those edge pairs,
/// which the edge glue must then glue.
struct SplitEndJoins {
    /// `(keep, delete)`: each vertex glued into the vertex of the lowest index in its join
    /// class (the vertices the copies' ends join, transitively), in the order to glue them.
    vertices: Vec<(crate::topology::VertexId, crate::topology::VertexId)>,
    /// The copies whose ends the vertex glues join.
    edges: Vec<(EdgeId, EdgeId)>,
}

/// Not upstream (#15449): the vertices to glue so that two copies of a line a solid touches
/// itself along share their ends, for [`glue_copies_sharing_ends`] to glue the copies.
///
/// A solid that touches itself along a line can be written with a copy of the line per face
/// pair, and with a copy of each end vertex too: two vertices at one point, each the end of one
/// copy. The record format gives each shell vertices of its own, so a solid whose two shells
/// touch along a line comes back from any record round trip in that form (SolidCraft's body
/// between features; `split_touching` shares the ends only within one shell): a housing whose
/// wall meets its floor plate along the wall's inner edge, in the report. The copies then share
/// no vertex, so [`glue_copies_sharing_ends`], which buckets edges by their vertex pair, never
/// compares them, and the merge goes on with the two copies: it relates the other operand's
/// edge along the line to one of them only, its faces flood across the other, and a union that
/// fills the notch beside the line deleted the wall's underside and lost the wall's solid to the
/// outside (refused by WR-619).
///
/// Two vertices coincide when their distance, every rounding included ([`norm_up`]), is
/// within the tolerance of each; the glue grows the kept vertex's tolerance to cover the
/// glued one's (`GlueVertices`), which is no change for the bit-identical copies a round trip
/// writes. Only vertices that two copies need are glued: two edges on faces,
/// of one curve kind, sharing no face, whose ends coincide pairwise (or are one vertex)
/// with at least one pair two vertices, and whose curves [`coincidence_bound`] proves within the
/// B-rep tolerance, as [`TouchingEdge::may_copy`] and [`copy_pairs`] compare a bucket's edges.
/// The vertices a glue joins are a class (copies share ends with copies); every two vertices of a
/// class must coincide, not only those of one copy pair, so a chain whose ends lie apart is not
/// glued. Coincident vertices that no such pair of copies needs (a solid touching itself at a
/// point only) are left as they are, and no vertex is glued when a glue would put both ends of
/// an edge in one class (an edge shorter than the tolerances, which would close on itself).
///
/// The search is a grid per tolerance scale ([`tolerance_scale`]): each vertex is entered in
/// the grids of every scale up to its own and looks for partners in its own grid, in its cell
/// and the 26 around it, so a pair is found by its vertex of the smaller tolerance in cells
/// sized to it, and one loose vertex does not make every vertex a candidate. A vertex of zero
/// tolerance, or whose coordinates are too far out for its cells, pairs only with vertices at
/// its exact point. The search polls cancellation once per vertex.
///
/// # Errors
///
/// Those of the topology walk; [`SolidError::Cancelled`] when the boolean is cancelled.
fn split_end_joins(k: &Kernel, b: &Brep, cracks: Cracks) -> Result<SplitEndJoins> {
    use crate::nurbs::crv_deviation::norm_up;
    use crate::topology::{edge, vertex, VertexId};
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    const OP: &str = "boolean::api_brep::split_end_joins";
    let none = || SplitEndJoins {
        vertices: Vec::new(),
        edges: Vec::new(),
    };
    // every vertex with its point, tolerance and grid scale
    let mut points = Vec::new();
    for &v in b.vertex_list() {
        let data = b.vertex(v)?;
        let (p, tol) = (data.point, data.tolerance);
        if !tol.is_finite() || tol < 0.0 || !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        {
            continue;
        }
        points.push((p, tol, tolerance_scale(tol, p), v));
    }
    if points.is_empty() {
        return Ok(none());
    }
    if points.len() == 1 {
        k.check_cancelled(OP)?;
        return Ok(none());
    }
    let mut scales: Vec<Option<i32>> = points.iter().map(|&(_, _, s, _)| s).collect();
    scales.sort_unstable();
    scales.dedup();
    // the coincident vertex pairs (lower index first); lookup-only hash grids feed this
    // deterministic `BTreeSet` so pair discovery order never affects downstream output.
    let mut close: BTreeSet<(VertexId, VertexId)> = BTreeSet::new();
    if scales.len() == 1 {
        // Every vertex shares one tolerance scale: cache each vertex's cell once and probe
        // `(0, 0, 0)` with `j > i` plus only the 13 lexicographically positive neighbor
        // offsets so every pair of adjacent cells is checked once instead of twice.
        const FORWARD_OFFSETS: [[i64; 3]; 13] = [
            [0, 0, 1],
            [0, 1, -1],
            [0, 1, 0],
            [0, 1, 1],
            [1, -1, -1],
            [1, -1, 0],
            [1, -1, 1],
            [1, 0, -1],
            [1, 0, 0],
            [1, 0, 1],
            [1, 1, -1],
            [1, 1, 0],
            [1, 1, 1],
        ];
        if let Some(&own) = scales.first() {
            let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
            let mut cells: Vec<[i64; 3]> = Vec::new();
            for (i, &(p, _, _, _)) in points.iter().enumerate() {
                let cell = grid_cell(own, p);
                cells.push(cell);
                grid.entry(cell).or_default().push(i);
            }
            for (i, (&(p, tp, _, v), &cell)) in points.iter().zip(&cells).enumerate() {
                k.check_cancelled(OP)?;
                if let Some(bucket) = grid.get(&cell) {
                    for &j in bucket {
                        if j <= i {
                            continue;
                        }
                        let Some(&(q, tq, _, w)) = points.get(j) else {
                            continue;
                        };
                        let Some(d) = norm_up(q.x - p.x, q.y - p.y, q.z - p.z) else {
                            continue;
                        };
                        if d <= tp.min(tq) {
                            close.insert((v.min(w), v.max(w)));
                        }
                    }
                }
                if own.is_some() {
                    let [cx, cy, cz] = cell;
                    for [dx, dy, dz] in FORWARD_OFFSETS {
                        let key = [
                            cx.saturating_add(dx),
                            cy.saturating_add(dy),
                            cz.saturating_add(dz),
                        ];
                        if let Some(bucket) = grid.get(&key) {
                            for &j in bucket {
                                let Some(&(q, tq, _, w)) = points.get(j) else {
                                    continue;
                                };
                                let Some(d) = norm_up(q.x - p.x, q.y - p.y, q.z - p.z) else {
                                    continue;
                                };
                                if d <= tp.min(tq) {
                                    close.insert((v.min(w), v.max(w)));
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        // each scale's grid holds the vertices of that scale and of every coarser one
        let mut grids: Vec<HashMap<[i64; 3], Vec<usize>>> =
            (0..scales.len()).map(|_| HashMap::new()).collect();
        for (i, &(p, _, own, _)) in points.iter().enumerate() {
            for (&s, grid) in scales.iter().zip(grids.iter_mut()) {
                if s > own {
                    break;
                }
                grid.entry(grid_cell(s, p)).or_default().push(i);
            }
        }
        for (i, &(p, tp, own, v)) in points.iter().enumerate() {
            k.check_cancelled(OP)?;
            let Ok(scale_idx) = scales.binary_search(&own) else {
                continue;
            };
            let Some(grid) = grids.get(scale_idx) else {
                continue;
            };
            let [cx, cy, cz] = grid_cell(own, p);
            let reach: i64 = i64::from(own.is_some());
            for dx in -reach..=reach {
                for dy in -reach..=reach {
                    for dz in -reach..=reach {
                        let key = [
                            cx.saturating_add(dx),
                            cy.saturating_add(dy),
                            cz.saturating_add(dz),
                        ];
                        for &j in grid.get(&key).into_iter().flatten() {
                            if j == i {
                                continue;
                            }
                            let Some(&(q, tq, _, w)) = points.get(j) else {
                                continue;
                            };
                            let Some(d) = norm_up(q.x - p.x, q.y - p.y, q.z - p.z) else {
                                continue;
                            };
                            if d <= tp.min(tq) {
                                close.insert((v.min(w), v.max(w)));
                            }
                        }
                    }
                }
            }
        }
    }
    if close.is_empty() {
        return Ok(none());
    }
    let coincide = |x: VertexId, y: VertexId| x == y || close.contains(&(x.min(y), x.max(y)));
    let tol = b.tolerance();
    let mut pairs: BTreeMap<(EdgeId, EdgeId), [(VertexId, VertexId); 2]> = BTreeMap::new();
    for &(v, w) in &close {
        for e in vertex::edges(b, v, None)? {
            for f in vertex::edges(b, w, None)? {
                if e == f || pairs.contains_key(&(e.min(f), e.max(f))) {
                    continue;
                }
                let (Some(ve), Some(wf)) = (
                    edge::other_vertex(b, e, Some(v))?,
                    edge::other_vertex(b, f, Some(w))?,
                ) else {
                    continue;
                };
                if ve == v || wf == w || !coincide(ve, wf) {
                    continue;
                }
                let (Some(x), Some(y)) = (copy_of(b, e, cracks)?, copy_of(b, f, cracks)?) else {
                    continue;
                };
                if x.kind != y.kind || x.faces.iter().any(|g| y.faces.contains(g)) {
                    continue;
                }
                let (de, df) = (b.edge(e)?, b.edge(f)?);
                let (Some(ce), Some(cf)) = (de.curve.as_ref(), df.curve.as_ref()) else {
                    continue;
                };
                // written so that a NaN bound or tolerance refuses
                if !coincidence_bound(ce, &de.interval, cf, &df.interval).is_some_and(|d| d <= tol)
                {
                    continue;
                }
                pairs.insert((e.min(f), e.max(f)), [(v, w), (ve, wf)]);
            }
        }
    }
    // each vertex a pair needs glued into the lowest index of its join class
    let mut root: BTreeMap<VertexId, VertexId> = BTreeMap::new();
    for ends in pairs.values() {
        for &(x, y) in ends {
            let (rx, ry) = (join_root(&root, x), join_root(&root, y));
            if rx != ry {
                root.insert(rx.max(ry), rx.min(ry));
            }
        }
    }
    if !classes_coincide(&root, coincide) {
        return Ok(none());
    }
    // no edge may end up closed on itself: both its ends in one class
    for &e in b.edge_list() {
        let Some(start) = edge::start_vertex(b, e)? else {
            continue;
        };
        let Some(end) = edge::other_vertex(b, e, Some(start))? else {
            continue;
        };
        if start != end && join_root(&root, start) == join_root(&root, end) {
            return Ok(none());
        }
    }
    let mut vertices: Vec<(VertexId, VertexId)> = root
        .keys()
        .map(|&v| (join_root(&root, v), v))
        .filter(|&(r, v)| r != v)
        .collect();
    vertices.sort_unstable_by_key(|&(_, v)| v);
    Ok(SplitEndJoins {
        vertices,
        edges: pairs.into_keys().collect(),
    })
}

/// Whether every two vertices of each join class of `root` ([`split_end_joins`]) coincide:
/// a class joined through a shared neighbour (A with B, B with C) holds pairs no copy pair
/// compared (A with C), and gluing it would put a vertex past another's tolerance.
fn classes_coincide(
    root: &std::collections::BTreeMap<crate::topology::VertexId, crate::topology::VertexId>,
    coincide: impl Fn(crate::topology::VertexId, crate::topology::VertexId) -> bool,
) -> bool {
    use std::collections::BTreeMap;

    let mut classes: BTreeMap<crate::topology::VertexId, Vec<crate::topology::VertexId>> =
        BTreeMap::new();
    for &v in root.keys().chain(root.values()) {
        let members = classes.entry(join_root(root, v)).or_default();
        if !members.contains(&v) {
            members.push(v);
        }
    }
    classes.values().all(|members| {
        members
            .iter()
            .enumerate()
            .all(|(i, &x)| members.iter().skip(i + 1).all(|&y| coincide(x, y)))
    })
}

/// The grid scale of a vertex of tolerance `tol` at `p` ([`split_end_joins`]): `s` such that
/// the cells, 2^s wide, are at least twice the tolerance, so a partner within the tolerance lies
/// at most one cell away on each axis (the quotients' roundings are far below a cell's half).
/// `None` (exact points only) for a zero or subnormal tolerance, and where a coordinate over the
/// cell size passes 2^62, past which the cell indices would saturate.
fn tolerance_scale(tol: f64, p: crate::math::Point3) -> Option<i32> {
    let twice = 2.0 * tol;
    if !(twice.is_normal() && twice > 0.0) {
        return None;
    }
    // the binary exponent of `twice` (a normal number), so twice < 2^(e + 1)
    let e = i32::try_from((twice.to_bits() >> 52) & 0x7ff).ok()? - 1023;
    let s = e.checked_add(1)?;
    let cell = power_of_two(s)?;
    let far = 4.611_686_018_427_388e18; // 2^62
    [p.x, p.y, p.z]
        .iter()
        .all(|c| (c / cell).abs() < far)
        .then_some(s)
}

/// 2^s, exactly, for a normal power of two; `None` outside the normal exponents.
fn power_of_two(s: i32) -> Option<f64> {
    let biased = u64::try_from(s.checked_add(1023)?).ok()?;
    (1..=2046)
        .contains(&biased)
        .then(|| f64::from_bits(biased << 52))
}

/// The cell of `p` in the grid of scale `s` ([`tolerance_scale`]); at `None`, its exact point
/// (`+ 0.0` makes -0 and 0 one).
fn grid_cell(s: Option<i32>, p: crate::math::Point3) -> [i64; 3] {
    match s.and_then(power_of_two) {
        // a saturating cast; `tolerance_scale` keeps the quotients below 2^62
        #[allow(clippy::cast_possible_truncation)]
        Some(cell) => [p.x, p.y, p.z].map(|c| (c / cell).floor() as i64),
        None => [p.x, p.y, p.z].map(|c| i64::from_ne_bytes((c + 0.0).to_bits().to_ne_bytes())),
    }
}

/// The vertex `v` is joined to in `root` ([`split_end_joins`]): the end of its chain, which is
/// no longer than the number of vertices joined.
fn join_root(
    root: &std::collections::BTreeMap<crate::topology::VertexId, crate::topology::VertexId>,
    mut v: crate::topology::VertexId,
) -> crate::topology::VertexId {
    for _ in 0..=root.len() {
        match root.get(&v) {
            Some(&r) if r != v => v = r,
            _ => break,
        }
    }
    v
}

/// The shell of an edge's first face use, its faces (each once) and whether it is kept apart, as
/// [`glue_copies_sharing_ends`] and [`split_end_joins`] both judge a copy. An edge with a face on
/// both of its sides is, where `cracks` leaves them.
fn edge_faces(
    b: &Brep,
    e: EdgeId,
    cracks: Cracks,
) -> Result<(
    Option<crate::topology::ShellId>,
    Vec<crate::topology::FaceId>,
    bool,
)> {
    use crate::topology::edgeuse::p1 as eu1;

    let mut shell = None;
    let mut faces = Vec::new();
    for &eu in &b.edge(e)?.edgeuses {
        let Some(fu) = eu1::faceuse(b, eu)? else {
            continue;
        };
        if let Some(f) = b.faceuse(fu)?.face {
            faces.push(f);
        }
        if shell.is_none() {
            shell = eu1::faceuse_shell(b, fu)?;
        }
    }
    faces.sort_unstable();
    // each side of the edge a face lies on holds two of its uses (an edge use and its mate)
    let apart = cracks == Cracks::Left && faces.chunk_by(|x, y| x == y).any(|uses| uses.len() > 2);
    faces.dedup();
    Ok((shell, faces, apart))
}

/// An edge as [`split_end_joins`] compares it with another: its faces and curve kind, `None`
/// for a wire edge, an edge without a curve or one kept apart, as [`TouchingEdge::may_copy`]
/// refuses them.
fn copy_of(b: &Brep, e: EdgeId, cracks: Cracks) -> Result<Option<TouchingEdge>> {
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(None);
    };
    let kind = Some(core::mem::discriminant(curve.kind()));
    let Some(start) = crate::topology::edge::start_vertex(b, e)? else {
        return Ok(None);
    };
    let (shell, faces, apart) = edge_faces(b, e, cracks)?;
    Ok((shell.is_some() && !apart).then_some(TouchingEdge {
        edge: e,
        start,
        ends: (0, 0),
        shell,
        faces,
        apart,
        kind,
    }))
}

/// [`glue_self_touching_edges`] of the copies that share their two vertices: the pairs glued,
/// `(surviving, deleted)`, all of them or none ([`glue_all_or_none`]).
fn glue_copies_sharing_ends(
    k: &mut Kernel,
    b: &mut Brep,
    cracks: Cracks,
) -> Result<Vec<(EdgeId, EdgeId)>> {
    use std::collections::BTreeMap;

    use crate::topology::brep::p7::glue_edges_general;
    use crate::topology::edge;

    let tol = b.tolerance();
    // Every edge with a curve and two vertices, by vertex pair.
    let mut touches: Vec<TouchingEdge> = Vec::new();
    let mut buckets: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for &e in b.edge_list() {
        let data = b.edge(e)?;
        if data.curve.is_none() {
            continue;
        }
        let Some(start) = edge::start_vertex(b, e)? else {
            continue;
        };
        let Some(end) = edge::other_vertex(b, e, Some(start))? else {
            continue;
        };
        if start == end {
            continue;
        }
        let (a, z) = (start.index(), end.index());
        let ends = (a.min(z), a.max(z));
        buckets.entry(ends).or_default().push(touches.len());
        touches.push(TouchingEdge {
            edge: e,
            start,
            ends,
            shell: None,
            faces: Vec::new(),
            apart: false,
            kind: None,
        });
    }
    let crowded: Vec<Vec<usize>> = buckets.into_values().filter(|v| v.len() > 1).collect();
    // The shells, faces and curve kinds of the edges that share their vertices.
    for &i in crowded.iter().flatten() {
        let Some(touch) = touches.get_mut(i) else {
            continue;
        };
        let data = b.edge(touch.edge)?;
        let Some(curve) = data.curve.as_ref() else {
            continue;
        };
        touch.kind = Some(core::mem::discriminant(curve.kind()));
        (touch.shell, touch.faces, touch.apart) = edge_faces(b, touch.edge, cracks)?;
    }
    // Whether the two edges' curves are proved within `tol` of each other.
    let coincide = |b: &Brep, x: EdgeId, y: EdgeId| -> Result<bool> {
        let (dx, dy) = (b.edge(x)?, b.edge(y)?);
        let (Some(cx), Some(cy)) = (dx.curve.as_ref(), dy.curve.as_ref()) else {
            return Ok(false);
        };
        // written so that a NaN bound or tolerance refuses
        Ok(coincidence_bound(cx, &dx.interval, cy, &dy.interval).is_some_and(|d| d <= tol))
    };
    let pairs = copy_pairs(&touches, &crowded, |x, y| coincide(b, x, y))?;
    let glued = glue_all_or_none(
        k,
        b,
        &pairs,
        |k, b, &(surviving, to_delete, orientation), env| {
            glue_edges_general(
                k,
                b,
                Some(surviving),
                orientation,
                0.0,
                true,
                Some(to_delete),
                None,
                env,
            )
        },
    )?;
    // all or none: every pair, or none when a pair failed
    Ok(if glued == pairs.len() {
        pairs
            .iter()
            .map(|&(surviving, deleted, _)| (surviving, deleted))
            .collect()
    } else {
        Vec::new()
    })
}

/// One pair to glue: `(surviving, to_delete, orientation)`.
type GluePair = (
    EdgeId,
    EdgeId,
    crate::nurbs::b_spline_surface_n_lib::p2::OrientType,
);

/// Runs `glue` on every pair, all or nothing ([`glue_self_touching_edges`]'s errors): the
/// operand and `k.upstream_ub_passed` are saved first, and when a pair fails they
/// are put back exactly, so the merge then runs as on main. An ordinary failure
/// ([`crate::error::native_failure`]) returns 0; a port defect or a cancellation is returned.
/// No snapshot ([`Brep::snapshot`]) means nothing is glued. Returns the number of pairs
/// glued.
///
/// # Errors
///
/// The failures of `glue` that stand for no upstream status; those of restoring the
/// operand's attributes after a gluing that succeeded.
fn glue_all_or_none(
    k: &mut Kernel,
    b: &mut Brep,
    pairs: &[GluePair],
    mut glue: impl FnMut(
        &mut Kernel,
        &mut Brep,
        &GluePair,
        &mut crate::topology::edge::NotifyEnv<'_>,
    ) -> Result<()>,
) -> Result<usize> {
    use crate::topology::brep::p2::ArenaNotifyState;

    if pairs.is_empty() {
        return Ok(0);
    }
    let Ok(saved) = b.snapshot() else {
        return Ok(0);
    };
    let ub = k.upstream_ub_passed.clone();
    let mut state = ArenaNotifyState::with_attributes_of(b);
    let mut failure = None;
    for pair in pairs {
        if let Err(e) = glue(k, b, pair, &mut state.env(None)) {
            failure = Some(e);
            break;
        }
    }
    if let Some(e) = failure {
        // the snapshot holds the attributes too: the store moved out is dropped
        drop(state);
        b.restore(saved);
        k.upstream_ub_passed = ub;
        // a port defect or a cancellation goes on; an ordinary failure merges as given
        crate::error::native_failure::<()>(Err(e))?;
        return Ok(0);
    }
    state.restore_attributes(b)?;
    b.refresh_cached_topology();
    Ok(pairs.len())
}

/// The body shared by the two-B-rep entry points after validation: build the merge
/// (`SmMerge sMerge(*pContext, pBrep1, pBrep2)`, or with `0, 0, &sOptions` when
/// `options` is given), then run `ManifoldBoolean` when both operands are manifold
/// solids (`SmBrep::IsManifoldSolid`) and `NonManifoldBoolean` otherwise.
fn merge_boolean(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
    options: Option<MergeOptions>,
) -> Result<BooleanOutcome> {
    merge_boolean_by(k, brep1, brep2, operation, options, MergeMethod::ByOperands)
        .map(|(outcome, _)| outcome)
}

/// [`merge_boolean`] running `method`, with the merge's common edges on the first
/// B-rep (`SmMerge::m_vEdges`) as it left them.
fn merge_boolean_by(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
    options: Option<MergeOptions>,
    method: MergeMethod,
) -> Result<(BooleanOutcome, Vec<EdgeId>)> {
    merge_boolean_with_driver(
        k,
        brep1,
        brep2,
        operation,
        options,
        method,
        crate::boolean::merge::p3::DependencyMerge::carrying_attributes(),
    )
    .map(|(outcome, edges, _)| (outcome, edges))
}

type MergeOutcome = (BooleanOutcome, Vec<EdgeId>, Option<BooleanFailure>);

fn merge_boolean_with_driver(
    k: &mut Kernel,
    mut brep1: Brep,
    mut brep2: Brep,
    operation: BooleanOperation,
    options: Option<MergeOptions>,
    method: MergeMethod,
    driver: crate::boolean::merge::p3::DependencyMerge,
) -> Result<MergeOutcome> {
    use crate::geom::tol::{MODEL_SIZE_ESTIMATE, USE_DEFAULT, ZONE_TOL_3D};

    // A model with its own finer scale can supply the scale of a default operand
    // that cuts it. Leave the sizing of two default operands to the caller.
    if matches!(method, MergeMethod::ByOperands)
        && options.is_none()
        && matches!(
            operation,
            BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
        )
        && k.context.stored_model_size_estimate() == USE_DEFAULT
        && k.tolerances.model_size_estimate == MODEL_SIZE_ESTIMATE
        && k.tolerances.zone_tol_3d == ZONE_TOL_3D
    {
        crate::boolean::operand_tolerances::size_default_peer(k, &mut brep1, &mut brep2)?;
    }

    // Only snapshot operands when one carries a sub-default tolerance strictly finer than the
    // other's: ordinary booleans pay no snapshot cost, and only a `FaceLoopsTouch` refusal
    // retries after tightening the coarser operand to the finer one's tolerance.
    let retry_backup = if crate::boolean::operand_tolerances::has_sub_default_finer(&brep1, &brep2)
    {
        let ub = k.upstream_ub_passed.clone();
        match (brep1.snapshot(), brep2.snapshot()) {
            (Ok(s1), Ok(s2)) => Some((s1, s2, ub, driver.fresh_copy())),
            (Err(e), _) | (_, Err(e)) if e.is_unported_or_cancelled() => return Err(e),
            _ => None,
        }
    } else {
        None
    };

    match run_merge_boolean_with_driver(k, brep1, brep2, operation, options, method, driver) {
        Ok(res) => Ok(res),
        Err(err)
            if matches!(err.boolean_failure(), Some(BooleanFailure::FaceLoopsTouch))
                && retry_backup.is_some() =>
        {
            let Some((s1, s2, ub, retry_driver)) = retry_backup else {
                return Err(err);
            };
            k.upstream_ub_passed = ub;
            let mut retry1 = Brep::new();
            retry1.restore(s1);
            let mut retry2 = Brep::new();
            retry2.restore(s2);
            if crate::boolean::operand_tolerances::tighten_coarse_to_sub_default_finer(
                k,
                &mut retry1,
                &mut retry2,
            )? {
                match run_merge_boolean_with_driver(
                    k,
                    retry1,
                    retry2,
                    operation,
                    options,
                    method,
                    retry_driver,
                ) {
                    Ok(res) => return Ok(res),
                    Err(retry_err) if retry_err.is_unported_or_cancelled() => {
                        return Err(retry_err);
                    }
                    Err(_) => {}
                }
            }
            Err(err)
        }
        Err(err) => Err(err),
    }
}

/// Runs one attempt of [`merge_boolean_with_driver`] under its zone-tolerance and trim-refit
/// scopes.
fn run_merge_boolean_with_driver(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
    options: Option<MergeOptions>,
    method: MergeMethod,
    driver: crate::boolean::merge::p3::DependencyMerge,
) -> Result<MergeOutcome> {
    use crate::geom::tol::{UNINIT_TOL, USE_DEFAULT};

    struct RestoreZone<'a> {
        kernel: &'a mut Kernel,
        previous: f64,
    }
    impl Drop for RestoreZone<'_> {
        fn drop(&mut self) {
            self.kernel.tolerances.zone_tol_3d = self.previous;
        }
    }

    // Curve intersection and trim classification use the kernel's zone for
    // temporary geometry. The system default can collapse a shallow transverse
    // cut onto an edge of a finer operand. Use the larger stored zone of the two
    // operands, bounded above by the caller's zone.
    let held = k.tolerances.zone_tol_3d;
    let (first_zone, second_zone) = (brep1.tolerance(), brep2.tolerance());
    if [first_zone, second_zone].into_iter().all(|zone| {
        zone.is_finite() && zone > 0.0 && zone != UNINIT_TOL && zone != USE_DEFAULT && zone < held
    }) {
        k.tolerances.zone_tol_3d = first_zone.max(second_zone);
    }
    let scope = RestoreZone {
        kernel: k,
        previous: held,
    };
    // (not upstream, tangency-labs/solidcraft#26422) the trims the boolean rebuilds on loose
    // edges are fitted tightly where a loose fit would raise the edge again
    // (`Caches::refit_loose_trims`)
    scope.kernel.with_loose_trim_refit(|k| {
        // (not upstream, tangency-labs/solidcraft#36787) two round walls that lean apart by a hair
        // are one wall where both faces reach. Where a boolean of such walls is refused (their
        // rims can stand farther apart than the merge closes), it runs once more with the walls
        // apart, and that answer stands: no boolean is lost to taking them as one.
        let leaning = match leaning_walls_try(k, &brep1, &brep2, &driver) {
            Err(error) if stopped(&error) => return Err(error),
            prepared => prepared.unwrap_or(None),
        };
        // (not upstream) before that, where a grown corner stands beside an edge of the other
        // operand, with that corner tightened to the gap between them, so that what is built this
        // way stays the same
        let corner = match grown_corner_try(k, &brep1, &brep2, &driver) {
            Err(error) if stopped(&error) => return Err(error),
            prepared => prepared.unwrap_or(None),
        };
        let first =
            merge_boolean_past_loose_vertices(k, brep1, brep2, operation, options, method, driver);
        let Err(error) = first else {
            return first;
        };
        if let (true, Some((mut brep1, mut brep2, driver))) =
            (merged_vertex_reaches(&error), corner)
        {
            k.check_cancelled(OP_BOOLEAN)?;
            let again = match crate::boolean::operand_tolerances::tighten_grown_corners(
                k, &mut brep1, &mut brep2,
            ) {
                Ok(false) => None,
                Ok(true) => Some(merge_boolean_with_driver_in(
                    k, brep1, brep2, operation, options, method, driver,
                )),
                Err(e) => Some(Err(e)),
            };
            match again {
                Some(Err(again)) if !stopped(&again) => {}
                Some(built_or_stopped) => return built_or_stopped,
                None => {}
            }
        }
        if let Some((brep1, brep2, driver)) = leaning {
            if !stopped(&error) {
                k.check_cancelled(OP_BOOLEAN)?;
                return k.with_leaning_walls_apart(|k| {
                    merge_boolean_past_loose_vertices(
                        k, brep1, brep2, operation, options, method, driver,
                    )
                });
            }
        }
        Err(error)
    })
}

/// Copies of two operands and of the driver, for another try of a boolean.
type Retry = (Brep, Brep, crate::boolean::merge::p3::DependencyMerge);

fn retry_copies(
    brep1: &Brep,
    brep2: &Brep,
    driver: crate::boolean::merge::p3::DependencyMerge,
) -> Result<Retry> {
    Ok((
        brep1.clone_standing_for_self_keeping_definitions()?,
        brep2.clone_standing_for_self_keeping_definitions()?,
        driver,
    ))
}

/// Copies for the try with [`crate::boolean::operand_tolerances::tighten_grown_corners`];
/// `None` where it has no corner to tighten.
///
/// # Errors
///
/// Those of the corner search and of the copies.
fn grown_corner_try(
    k: &Kernel,
    brep1: &Brep,
    brep2: &Brep,
    driver: &crate::boolean::merge::p3::DependencyMerge,
) -> Result<Option<Retry>> {
    let Some(again) = driver.unstarted_copy() else {
        return Ok(None);
    };
    if !crate::boolean::operand_tolerances::has_grown_corner(k, brep1, brep2)? {
        return Ok(None);
    }
    retry_copies(brep1, brep2, again).map(Some)
}

/// Copies of `breps` for a second try of their boolean with
/// [`Kernel::with_leaning_walls_apart`]; `None` when no face of one shares a leaning wall with a
/// face of another (or the kernel keeps such walls apart already), so that the try would be the
/// first one again. For a caller that refuses results by tests of its own, which the second try
/// inside each boolean here never sees.
///
/// # Errors
///
/// Those of the faces' surfaces, tolerances and boxes, and of the copies.
pub fn leaning_walls_copies(k: &Kernel, breps: &[&Brep]) -> Result<Option<Vec<Brep>>> {
    if !crate::query::face::p1::breps_share_a_leaning_wall(k, breps)? {
        return Ok(None);
    }
    breps
        .iter()
        .map(|b| b.clone_standing_for_self_keeping_definitions())
        .collect::<Result<_>>()
        .map(Some)
}

/// [`leaning_walls_copies`] of two operands, with a copy of the driver.
fn leaning_walls_try(
    k: &Kernel,
    brep1: &Brep,
    brep2: &Brep,
    driver: &crate::boolean::merge::p3::DependencyMerge,
) -> Result<Option<Retry>> {
    let Some(again) = driver.unstarted_copy() else {
        return Ok(None);
    };
    let copies = leaning_walls_copies(k, &[brep1, brep2])?;
    Ok(copies
        .and_then(|c| <[Brep; 2]>::try_from(c).ok())
        .map(|[a, b]| (a, b, again)))
}

/// [`merge_boolean_with_driver_in`], with a second try past loose vertices.
fn merge_boolean_past_loose_vertices(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
    options: Option<MergeOptions>,
    method: MergeMethod,
    driver: crate::boolean::merge::p3::DependencyMerge,
) -> Result<MergeOutcome> {
    // (not upstream, tangency-labs/solidcraft#24694) a boolean refused because a merged
    // vertex would reach a vertex it does not bound, on an operand with a loose vertex,
    // runs once more with a curve meeting such a vertex only within half its tolerance of
    // its edges' ends too (`Caches::loose_vertex_reach`). Every boolean that builds today
    // keeps its result; when the second try fails too, the first error stands.
    // A failure to prepare it leaves the first try as it is; a cancellation passes up.
    let second = match second_try(k, &brep1, &brep2, &driver) {
        Err(error) if stopped(&error) => return Err(error),
        prepared => prepared.unwrap_or(None),
    };
    let first = merge_boolean_with_driver_in(k, brep1, brep2, operation, options, method, driver);
    let Err(error) = first else {
        return first;
    };
    let Some((brep1, brep2, driver)) = second else {
        return Err(error);
    };
    if !merged_vertex_reaches(&error) {
        return Err(error);
    }
    k.check_cancelled(OP_BOOLEAN)?;
    match k.with_loose_vertex_reach(|k| {
        merge_boolean_with_driver_in(k, brep1, brep2, operation, options, method, driver)
    }) {
        Err(again) if !stopped(&again) => Err(error),
        built_or_stopped => built_or_stopped,
    }
}

/// Copies of the operands and of the driver for a second try with
/// [`Kernel::with_loose_vertex_reach`]; `None` when neither operand has a loose vertex.
///
/// # Errors
///
/// Those of the loose vertex search and of the copies.
fn second_try(
    k: &Kernel,
    brep1: &Brep,
    brep2: &Brep,
    driver: &crate::boolean::merge::p3::DependencyMerge,
) -> Result<Option<Retry>> {
    use crate::intersect::curve_class::p5::has_loose_vertex;

    let Some(again) = driver.unstarted_copy() else {
        return Ok(None);
    };
    if !has_loose_vertex(k, brep1)? && !has_loose_vertex(k, brep2)? {
        return Ok(None);
    }
    retry_copies(brep1, brep2, again).map(Some)
}

/// Whether `error`, or an error it comes from, is a cancellation or a spent work limit: no
/// second try follows one.
#[must_use]
pub fn stopped(error: &SolidError) -> bool {
    std::iter::successors(Some(error), |e| e.cause())
        .any(|e| e.is_cancelled() || matches!(e, SolidError::OutOfFuel { .. }))
}

/// Whether `error`, or an error it comes from, is a merge refused because a merged vertex
/// would reach a vertex it does not bound ([`BooleanFailure::MergedVertexReaches`]), and no
/// cancellation.
fn merged_vertex_reaches(error: &SolidError) -> bool {
    use crate::error::boolean::BooleanFailure;
    let chain = || std::iter::successors(Some(error), |e| e.cause());
    !chain().any(SolidError::is_cancelled)
        && chain().any(|e| {
            matches!(
                e.boolean_failure(),
                Some(BooleanFailure::MergedVertexReaches { .. })
            )
        })
}

/// [`merge_boolean_with_driver`] in its trim refit mode.
fn merge_boolean_with_driver_in(
    k: &mut Kernel,
    mut brep1: Brep,
    mut brep2: Brep,
    operation: BooleanOperation,
    options: Option<MergeOptions>,
    method: MergeMethod,
    driver: crate::boolean::merge::p3::DependencyMerge,
) -> Result<MergeOutcome> {
    // (not upstream) counted, for tests of how many booleans an operation runs
    k.work_counters.add_boolean();
    // (not upstream: WR-754) the operands' self-touch edge copies glued first
    let cracks = match operation {
        BooleanOperation::Difference | BooleanOperation::Intersection => Cracks::Glued,
        _ => Cracks::Left,
    };
    glue_self_touching_edges(k, &mut brep1, cracks)?;
    glue_self_touching_edges(k, &mut brep2, cracks)?;
    // (not upstream: #13802, #16349) read-only check for an unattributed full-period
    // cylinder/cone seam grazing a peer planar face. We always try the merge with the
    // operands' original seams first so every case that already succeeds keeps its exact
    // faces and picks; only if that attempt fails or leaves a grazing-seam sliver do we
    // replay on snapshotted operands with the grazing seam rotated away.
    let seam_plan = if matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
    ) && options.is_none_or(|o| !o.keep_other_brep)
    {
        find_grazing_operand_seams(k, &brep1, &brep2, operation)?
    } else {
        GrazingSeamPlan::default()
    };
    let retry_state = if seam_plan.is_empty() {
        None
    } else {
        let max_input_tol = max_entity_tolerance(&brep1).max(max_entity_tolerance(&brep2));
        match (driver.fresh_for_retry(), brep1.snapshot(), brep2.snapshot()) {
            (Some(retry_driver), Ok(s1), Ok(s2)) => Some((
                retry_driver,
                s1,
                s2,
                k.upstream_ub_passed.clone(),
                max_input_tol,
            )),
            _ => None,
        }
    };

    let attempt1 = run_boolean_merge_attempt(k, brep1, brep2, operation, options, method, driver);
    let Some((retry_driver, s1, s2, saved_ub, max_input_tol)) = retry_state else {
        return attempt1;
    };
    let needs_retry = match &attempt1 {
        Err(e) if e.is_cancelled() => return attempt1,
        Err(_) => true,
        Ok((outcome, _, _)) => {
            has_grazing_seam_sliver(k, &outcome.result, &seam_plan)?
                || has_blown_tolerance(&outcome.result, max_input_tol)
        }
    };
    if !needs_retry {
        return attempt1;
    }

    let attempt1_ub = k.upstream_ub_passed.clone();
    k.upstream_ub_passed = saved_ub;
    let mut retry_b1 = Brep::new();
    retry_b1.restore(s1);
    let mut retry_b2 = Brep::new();
    retry_b2.restore(s2);
    if !apply_grazing_seam_plan(k, &mut retry_b1, &mut retry_b2, &seam_plan)? {
        k.upstream_ub_passed = attempt1_ub;
        return attempt1;
    }
    match run_boolean_merge_attempt(
        k,
        retry_b1,
        retry_b2,
        operation,
        options,
        method,
        retry_driver,
    ) {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(out2) => {
            let out2_bad = has_grazing_seam_sliver(k, &out2.0.result, &seam_plan)?
                || has_blown_tolerance(&out2.0.result, max_input_tol);
            if attempt1.is_err() || !out2_bad {
                Ok(out2)
            } else {
                k.upstream_ub_passed = attempt1_ub;
                attempt1
            }
        }
        Err(_) => {
            k.upstream_ub_passed = attempt1_ub;
            attempt1
        }
    }
}

/// Runs one boolean merge attempt on `brep1` and `brep2` with `driver` and validates the
/// solid result.
fn run_boolean_merge_attempt(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
    options: Option<MergeOptions>,
    method: MergeMethod,
    mut driver: crate::boolean::merge::p3::DependencyMerge,
) -> Result<MergeOutcome> {
    // SmMerge sMerge(*pContext, pBrep1, pBrep2) (or 0, 0, &sOptions): tolerance and
    // angle 0, both computed by the constructor.
    use crate::boolean::merge::p3::BooleanDriver;
    let primary_orig_slots = u32::try_from(brep1.faces().slot_count()).unwrap_or(u32::MAX);
    let other_orig_slots = u32::try_from(brep2.faces().slot_count()).unwrap_or(u32::MAX);
    let mut primary = Some(brep1);
    let mut other = Some(brep2);
    driver.construct(k, &mut primary, &mut other, 0.0, 0.0, options.as_ref())?;
    let manifold_solids = match (&primary, &other) {
        (Some(_), Some(_)) if method == MergeMethod::NonManifold => false,
        (Some(a), Some(b)) => is_manifold_solid(a)? && is_manifold_solid(b)?,
        _ => return Err(SolidError::invalid_input(OP_BOOLEAN, "null operand")),
    };
    // m_bManifoldBoolean and m_vTI's lamina-edge control of the constructed merge
    let mut manifold = true;
    let mut lamina_edges = 0;
    let outcome = if manifold_solids {
        driver.manifold_boolean(
            k,
            &mut primary,
            &mut other,
            &mut manifold,
            &mut lamina_edges,
            operation,
            None,
        )
    } else {
        crate::boolean::merge::p3::non_manifold_boolean(
            k,
            &mut driver,
            &mut primary,
            &mut other,
            &mut manifold,
            &mut lamina_edges,
            operation,
        )
    };
    let result = match outcome {
        Ok(res) => res,
        Err(err) => {
            return Err(maybe_operand_self_intersects(
                k,
                err,
                primary.as_mut(),
                other.as_mut(),
                primary_orig_slots,
                other_orig_slots,
            ));
        }
    };
    let mut result = result.ok_or_else(|| {
        SolidError::boolean_null_defect(
            OP_BOOLEAN,
            BooleanStage::Merge,
            "the Boolean returned no result B-rep, though it leaves the result unset only \
             for an extraction, which the operand checks refused before it ran",
        )
    })?;
    // (not upstream: the port's cached topology fields, true again for the caller)
    result.refresh_cached_topology();
    if let Some(o) = other.as_mut() {
        o.refresh_cached_topology();
    }
    let edges = driver
        .engine()
        .map(|engine| engine.state.edges.clone())
        .unwrap_or_default();
    move_seams_off_new_edges(k, &mut result, &edges)?;
    if manifold_solids {
        if let Err(err) = solid_result_holds(k, &mut result, operation) {
            return Err(maybe_operand_self_intersects(
                k,
                err,
                Some(&mut result),
                other.as_mut(),
                primary_orig_slots,
                other_orig_slots,
            ));
        }
        if let Err(err) = faces_loops_apart(k, &mut result, &edges) {
            return Err(maybe_operand_self_intersects(
                k,
                err,
                Some(&mut result),
                other.as_mut(),
                primary_orig_slots,
                other_orig_slots,
            ));
        }
    }
    let empty_crossing = driver
        .engine()
        .and_then(|engine| engine.state.empty_crossing);
    Ok((BooleanOutcome { result, other }, edges, empty_crossing))
}

/// On a Boolean refusal path, runs a bounded probe for non-adjacent crossing faces on the
/// surviving operand faces. Restrict the search to the original face slots. A split can narrow
/// the trim in one of those slots, so a failed probe on the survivors leaves `err` unchanged.
fn maybe_operand_self_intersects(
    k: &Kernel,
    err: SolidError,
    primary: Option<&mut Brep>,
    other: Option<&mut Brep>,
    primary_orig_slots: u32,
    other_orig_slots: u32,
) -> SolidError {
    use crate::query::self_intersection::{
        face_boxes, find_non_adjacent_crossing, SelfIntersectionProbeOptions,
        DEFAULT_MAX_PAIR_TESTS,
    };
    const MAX_FOCUS_BOXES: usize = 64;

    if err.is_cancelled()
        || err.is_port_failure()
        || matches!(
            err,
            SolidError::InvalidInput { .. } | SolidError::Unported { .. }
        )
        || matches!(
            err.boolean_failure(),
            Some(BooleanFailure::NoRadialEdgeUse | BooleanFailure::OperandSelfIntersects { .. })
        )
    {
        return err;
    }

    let focus_primary = match other.as_deref().map(|b| {
        k.with_diagnostic_query(|query| {
            face_boxes(query, b, Some(other_orig_slots), MAX_FOCUS_BOXES)
        })
    }) {
        Some(Ok(boxes)) => boxes,
        Some(Err(stop)) if stop.is_cancelled() => return stop,
        None | Some(Err(_)) => Vec::new(),
    };
    let focus_other = match primary.as_deref().map(|b| {
        k.with_diagnostic_query(|query| {
            face_boxes(query, b, Some(primary_orig_slots), MAX_FOCUS_BOXES)
        })
    }) {
        Some(Ok(boxes)) => boxes,
        Some(Err(stop)) if stop.is_cancelled() => return stop,
        None | Some(Err(_)) => Vec::new(),
    };

    for (brep, max_slot, focus, in_other) in [
        (primary, primary_orig_slots, focus_primary, false),
        (other, other_orig_slots, focus_other, true),
    ] {
        let Some(brep) = brep else {
            continue;
        };
        let edit = brep.editing_enabled();
        brep.set_editing_enabled(false);
        let opts = SelfIntersectionProbeOptions::default()
            .with_max_pair_tests(DEFAULT_MAX_PAIR_TESTS)
            .with_max_face_slot(Some(max_slot))
            .with_focus_boxes(focus);
        let probed =
            k.with_diagnostic_query(|query| find_non_adjacent_crossing(query, brep, &opts));
        brep.set_editing_enabled(edit);
        match probed {
            Ok(Some(hit)) => {
                let [face_a, face_b] = hit.faces();
                return SolidError::boolean(
                    OP_BOOLEAN,
                    BooleanFailure::OperandSelfIntersects {
                        face_a,
                        face_b,
                        in_other,
                        at: hit.point(),
                    },
                );
            }
            Err(stop) if stop.is_cancelled() => return stop,
            Ok(None) | Err(_) => {}
        }
    }
    err
}

/// Not upstream (tangency-labs/solidcraft#4280): the seam of each periodic face along the
/// boolean's new edges `edges` moved off the face's boundary where the face fails a seam check
/// ([`crate::heal::periodic_seams::move_seams_of`]: the widest gap the boundary leaves round
/// the turn, the face's topology and every point of it unchanged).
///
/// A seam is where the surface's parameterisation closes, not a feature of the body
/// (docs/booleans.md, "Seams and poles"). An operand's seam can lie along the other operand's
/// face, so the boolean's new edge runs beside it within the tolerance and ends a hair off it:
/// a round groove swept along a flat face, whose tube's seam lies in that face, leaves the
/// groove's edge 1.2e-5 beside the tube's seam where the flat face ends. The seam test refuses
/// such a face (test 36, "Face Near missing Seam"), though the face is whole and its boundary
/// stays on one side of the seam. Moved into the gap the face leaves, the seam meets no edge.
///
/// Only a face that a new edge runs along the seam of is checked
/// ([`crate::heal::periodic_seams::runs_along_seam`]): an edge that crosses a seam, as a hole's
/// circle crosses its cylinder's, leaves no such problem, and the checks cost a classification
/// of the face's edges.
///
/// A face whose seam cannot be moved so (it has no gap, or the moved seam fails the checks or
/// grows a tolerance) is left as the merge made it. Only cancellation stops the boolean: a
/// move that fails is rolled back.
///
/// # Errors
/// [`SolidError::Cancelled`] when stopped, and those of the face walk.
fn move_seams_off_new_edges(k: &mut Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    let mut faces = Vec::new();
    for &e in edges {
        if b.edge(e).is_err() {
            continue;
        }
        for f in crate::topology::edge::faces(b, e, None)? {
            if !seen.contains(&f)
                && matches!(
                    crate::heal::periodic_seams::runs_along_seam(k, b, e, f),
                    Ok(true)
                )
            {
                seen.insert(f);
                faces.push(f);
            }
        }
    }
    if faces.is_empty() {
        return Ok(());
    }
    // A seam the repair can't move leaves the result as it was; only a cancel stops the boolean.
    match crate::heal::periodic_seams::move_seams_of(k, b, &faces) {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(()),
    }
}

struct PlannedSeamMove {
    face: crate::topology::FaceId,
    seam_edge: EdgeId,
    angle_dir: crate::nurbs::b_spline_surface::p1::SurfParamType,
    origin: crate::math::Point3,
    z: crate::math::Vec3,
    seam_radial: crate::math::Vec3,
    tol: f64,
    angles: Vec<f64>,
}

#[derive(Default)]
struct GrazingSeamPlan {
    primary: Vec<PlannedSeamMove>,
    other: Vec<PlannedSeamMove>,
}

impl GrazingSeamPlan {
    fn is_empty(&self) -> bool {
        self.primary.is_empty() && self.other.is_empty()
    }
}

/// Not upstream (#13802, #16349): read-only pre-scan that finds any plain full-period
/// cylinder or cone face on either operand whose straight seam edge transversely grazes a
/// planar face of the other operand, and ranks non-grazing relocation angles for fallback
/// retry if the untouched merge fails or leaves a grazing-seam sliver.
///
/// A seam on a closed periodic surface is an arbitrary parameterisation cut, not a geometric
/// feature. When it runs nearly parallel to and crosses (or lies within a few tolerances of)
/// a planar face of the peer transversely — as when a rounded plane misses a cylinder's axis
/// by ~4.5e-7 rad and drifts 2.35e-5 mm off the seam at one cap — the intersector splits the
/// seam and either fails or leaves a long near-coincident sliver face between the seam and the
/// intersection curve. Rotating the seam in place on retry preserves the operand's exact point
/// set, entity ids, and attributes while growing no tolerance
/// (`heal::periodic_seams::relocate_full_period_seam`).
///
/// A seam lying on a tangent contact with a peer plane is left alone so tangent contacts keep
/// their unsplit topology (#21104).
fn find_grazing_operand_seams(
    k: &Kernel,
    primary: &Brep,
    other: &Brep,
    operation: BooleanOperation,
) -> Result<GrazingSeamPlan> {
    let (prefer_outside_primary, prefer_outside_other) = match operation {
        BooleanOperation::Union => (false, false),
        BooleanOperation::Difference => (false, true),
        _ => (true, true),
    };
    Ok(GrazingSeamPlan {
        primary: plan_grazing_seams_against(k, primary, other, prefer_outside_primary)?,
        other: plan_grazing_seams_against(k, other, primary, prefer_outside_other)?,
    })
}

fn apply_grazing_seam_plan(
    k: &mut Kernel,
    primary: &mut Brep,
    other: &mut Brep,
    plan: &GrazingSeamPlan,
) -> Result<bool> {
    let mut moved = false;
    for (brep, moves) in [(primary, &plan.primary), (other, &plan.other)] {
        for mv in moves {
            if brep.face(mv.face).is_err() || brep.edge(mv.seam_edge).is_err() {
                continue;
            }
            match crate::heal::periodic_seams::relocate_full_period_seam(
                k,
                brep,
                mv.face,
                mv.seam_edge,
                mv.angle_dir,
                &mv.angles,
            ) {
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(true) => moved = true,
                Ok(false) | Err(_) => {}
            }
        }
    }
    Ok(moved)
}

fn max_entity_tolerance(b: &Brep) -> f64 {
    let e_max = b
        .edges()
        .iter()
        .map(|(_, e)| e.tolerance)
        .filter(|t| t.is_finite())
        .fold(0.0_f64, f64::max);
    let v_max = b
        .vertices()
        .iter()
        .map(|(_, v)| v.tolerance)
        .filter(|t| t.is_finite())
        .fold(0.0_f64, f64::max);
    e_max.max(v_max)
}

/// Returns `true` if `result` has any edge or vertex whose stored tolerance exceeds
/// `SmBrep::Test #59` (`1000 * brep.tolerance()`) / `Test #82` (`2000 * brep.tolerance()`)
/// and `max_input_tol`. Unlike running a full Level 2 check, this reads only the stored
/// tolerances in `O(E + V)` and never triggers a retry on any cut that `main` passes.
fn has_blown_tolerance(result: &Brep, max_input_tol: f64) -> bool {
    let edge_limit = (result.tolerance() * 1000.0).max(max_input_tol);
    let vert_limit = (result.tolerance() * 2000.0).max(max_input_tol);
    result
        .edges()
        .iter()
        .any(|(_, e)| e.tolerance.is_finite() && e.tolerance > edge_limit)
        || result
            .vertices()
            .iter()
            .any(|(_, v)| v.tolerance.is_finite() && v.tolerance > vert_limit)
}

/// Checks whether a boolean result contains a narrow, elongated sliver face on a cylinder or
/// cone bordering one of the original grazing seams in `plan` (as left by #16349 when the
/// intersector splits a grazing seam instead of refusing).
fn has_grazing_seam_sliver(k: &Kernel, result: &Brep, plan: &GrazingSeamPlan) -> Result<bool> {
    use crate::surface::surface::SurfaceKind;
    use crate::topology::face::p4 as fp4;

    const MAX_SLIVER_RAD: f64 = 0.05;
    const MIN_ASPECT_RATIO: f64 = 20.0;

    for &f in result.face_list() {
        let Some(surface) = result.face(f)?.surface.as_ref() else {
            continue;
        };
        let SurfaceKind::Cone(cone) = surface.kind() else {
            continue;
        };
        let (cone_origin, cone_x, cone_y) = cone.rev.position.canonical();
        let cone_z = cone_x.cross(cone_y);

        for mv in plan.primary.iter().chain(plan.other.iter()) {
            if cone_z.dot(mv.z).abs() < 1.0 - 1e-6 {
                continue;
            }
            let delta = cone_origin - mv.origin;
            let perp = delta - mv.z * delta.dot(mv.z);
            if perp.length() > mv.tol * 10.0 + 1e-6 {
                continue;
            }

            let seam_tangent = mv.z.cross(mv.seam_radial);
            let mut min_abs_theta = f64::INFINITY;
            let mut max_abs_theta = 0.0_f64;
            let mut v_min = f64::INFINITY;
            let mut v_max = f64::NEG_INFINITY;
            let mut r_max = 0.0_f64;
            let mut has_radial = false;

            for e in fp4::edges(result, f, None, false, None)? {
                let ed = result.edge(e)?;
                let Some(curve) = ed.curve.as_ref() else {
                    continue;
                };
                for frac in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let p = curve.evaluate_point(k, ed.interval.evaluate(frac))?;
                    let dp = p - mv.origin;
                    let v = dp.dot(mv.z);
                    v_min = v_min.min(v);
                    v_max = v_max.max(v);
                    let rad = dp - mv.z * v;
                    let r = rad.length();
                    if r > crate::math::EFF_ZERO {
                        has_radial = true;
                        r_max = r_max.max(r);
                        let theta =
                            crate::math::det::atan2(rad.dot(seam_tangent), rad.dot(mv.seam_radial))
                                .abs();
                        min_abs_theta = min_abs_theta.min(theta);
                        max_abs_theta = max_abs_theta.max(theta);
                    }
                }
            }
            if !(has_radial && v_min.is_finite() && v_max.is_finite()) {
                continue;
            }
            let circ_width = r_max * max_abs_theta;
            let seam_gap = r_max * min_abs_theta;
            let axial_span = v_max - v_min;
            let sliver_band = (mv.tol * 100.0).max(2e-3);
            let seam_touch = (mv.tol * 2.0).max(1e-5);
            if max_abs_theta < MAX_SLIVER_RAD
                && circ_width <= sliver_band
                && seam_gap <= seam_touch
                && axial_span > circ_width * MIN_ASPECT_RATIO
                && axial_span > mv.tol * 10.0
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

struct PeerPlane {
    origin: crate::math::Point3,
    normal: crate::math::Vec3,
    bbox: crate::geom::extent3d::Extent3d,
}

fn clip_segment_to_box(
    p0: crate::math::Point3,
    p1: crate::math::Point3,
    bbox: &crate::geom::extent3d::Extent3d,
    margin: f64,
) -> Option<(f64, f64)> {
    let mut t_lo = 0.0_f64;
    let mut t_hi = 1.0_f64;
    for (a, b, lo, hi) in [
        (p0.x, p1.x, bbox.min.x - margin, bbox.max.x + margin),
        (p0.y, p1.y, bbox.min.y - margin, bbox.max.y + margin),
        (p0.z, p1.z, bbox.min.z - margin, bbox.max.z + margin),
    ] {
        let d = b - a;
        if d.abs() <= crate::math::EFF_ZERO {
            if a < lo || a > hi {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let (t0, t1) = ((lo - a) * inv, (hi - a) * inv);
            t_lo = t_lo.max(t0.min(t1));
            t_hi = t_hi.min(t0.max(t1));
            if t_lo > t_hi {
                return None;
            }
        }
    }
    Some((t_lo, t_hi))
}

fn segment_grazes_plane(
    p0: crate::math::Point3,
    p1: crate::math::Point3,
    dir: crate::math::Vec3,
    surface_check: Option<(crate::math::Vec3, f64)>,
    tol: f64,
    plane: &PeerPlane,
) -> bool {
    const MAX_SIN_ANGLE: f64 = 1e-2;
    let margin = (tol * 10.0).max(1e-4);
    let box_margin = margin.max(1e-2);

    let Some((t_lo, t_hi)) = clip_segment_to_box(p0, p1, &plane.bbox, box_margin) else {
        return false;
    };
    if plane.normal.dot(dir).abs() >= MAX_SIN_ANGLE {
        return false;
    }
    let seg = p1 - p0;
    let s_lo = (p0 + seg * t_lo - plane.origin).dot(plane.normal);
    let s_hi = (p0 + seg * t_hi - plane.origin).dot(plane.normal);
    let max_offset = s_lo.abs().max(s_hi.abs());
    if let Some((surf_normal, radius)) = surface_check {
        if max_offset <= crate::math::EFF_ZERO * 1000.0 {
            // Exact coincidence over the overlapping span (within `has_near_misses`'s 1e-9
            // threshold) puts the intersection line directly on the seam with no sliver.
            return false;
        }
        // Analytic tangency test: a plane tangent to the cylinder/cone along this generator
        // within contact tolerance `tol` both aligns with `±surf_normal` (cross-section
        // sagitta `radius * (1 - |surf_normal · plane.normal|) <= tol`) and keeps the seam
        // within `tol` of the plane (`max_offset <= tol`). Any transverse cut — including a
        // parallel-normal plane sunk deeper than `tol` into the cylinder — fails this test.
        let sagitta = radius * (1.0 - surf_normal.dot(plane.normal).abs());
        if sagitta <= tol && max_offset <= tol {
            return false;
        }
    }
    (s_lo * s_hi <= 0.0) || s_lo.abs().min(s_hi.abs()) <= margin
}

fn plan_grazing_seams_against(
    k: &Kernel,
    a: &Brep,
    b: &Brep,
    prefer_outside: bool,
) -> Result<Vec<PlannedSeamMove>> {
    use crate::curve::curve::CurveKind;
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::{edge, face::p4 as fp4, vertex};
    use std::f64::consts::PI;

    // 31 non-zero multiples of PI/16 plus ±PI/32 so even a slim cut wedge has a candidate
    // generator with both ends strictly inside the removed region.
    const STEP_16: f64 = PI / 16.0;
    const STEP_32: f64 = PI / 32.0;

    // Fast pre-scan: collect plain full-period cylinder/cone seam candidates on `a`.
    struct SeamCandidate {
        face: crate::topology::FaceId,
        seam_edge: EdgeId,
        angle_dir: SurfParamType,
        origin: crate::math::Point3,
        x: crate::math::Vec3,
        y: crate::math::Vec3,
        z: crate::math::Vec3,
        seam_radial: crate::math::Vec3,
        v0: f64,
        v1: f64,
        r0: f64,
        r1: f64,
        p0: crate::math::Point3,
        p1: crate::math::Point3,
        dir: crate::math::Vec3,
        surf_normal: crate::math::Vec3,
        tol: f64,
    }

    let mut candidate_angles = Vec::new();
    for i in 1..32_u8 {
        candidate_angles.push(f64::from(i) * STEP_16);
    }
    candidate_angles.push(STEP_32);
    candidate_angles.push(63.0 * STEP_32);

    let mut seam_candidates = Vec::new();
    for &f in a.face_list() {
        let Some(surface) = a.face(f)?.surface.as_ref() else {
            continue;
        };
        let SurfaceKind::Cone(cone) = surface.kind() else {
            continue;
        };
        let angle_dir = if cone.rev.swap_uv {
            SurfParamType::V
        } else {
            SurfParamType::U
        };
        let mut seam_edge = None;
        for e in fp4::edges(a, f, None, false, None)? {
            if edge::face_on_both_sides(a, e, f)? {
                seam_edge = Some(e);
                break;
            }
        }
        let Some(seam_edge) = seam_edge else {
            continue;
        };
        let (Some(va), Some(vb)) = edge::start_end_vertices(a, seam_edge)? else {
            continue;
        };
        if va == vb {
            continue;
        }
        // Only relocate on a plain full-turn face whose seam vertices each meet only the
        // seam and one closed circular boundary edge (no features anchored to the seam).
        if vertex::edges(a, va, None)?.len() != 2 || vertex::edges(a, vb, None)?.len() != 2 {
            continue;
        }
        let edge_rec = a.edge(seam_edge)?;
        let Some(curve) = edge_rec.curve.as_ref() else {
            continue;
        };
        if !matches!(curve.kind(), CurveKind::Line(_)) {
            continue;
        }
        let p0 = curve.evaluate_point(k, edge_rec.interval.min())?;
        let p1 = curve.evaluate_point(k, edge_rec.interval.max())?;
        let Ok(dir) = (p1 - p0).unitize() else {
            continue;
        };
        let (origin, x, y) = cone.rev.position.canonical();
        let z = x.cross(y);
        let d0 = p0 - origin;
        let d1 = p1 - origin;
        let v0 = d0.dot(z);
        let v1 = d1.dot(z);
        let rad0 = d0 - z * v0;
        let rad1 = d1 - z * v1;
        let r0 = rad0.length();
        let r1 = rad1.length();
        if !(r0.is_finite() && r1.is_finite() && r0.max(r1) > crate::math::EFF_ZERO) {
            continue;
        }
        let Ok(radial) = (if r0 >= r1 { rad0 } else { rad1 }).unitize() else {
            continue;
        };
        let Ok(surf_normal) = z.cross(radial).cross(dir).unitize() else {
            continue;
        };
        seam_candidates.push(SeamCandidate {
            face: f,
            seam_edge,
            angle_dir,
            origin,
            x,
            y,
            z,
            seam_radial: radial,
            v0,
            v1,
            r0,
            r1,
            p0,
            p1,
            dir,
            surf_normal,
            tol: edge_rec.tolerance.max(a.tolerance()).max(b.tolerance()),
        });
    }
    if seam_candidates.is_empty() {
        return Ok(Vec::new());
    }

    // Collect planar faces of `b` using their loose (non-memoizing) bounding boxes so
    // the pre-scan never populates `face_box_memo` or solves edge curves on untouched faces.
    let mut planes = Vec::new();
    for &gf in b.face_list() {
        let Some(surface) = b.face(gf)?.surface.as_ref() else {
            continue;
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            continue;
        };
        let fbox = crate::query::api_queries::face_bounding_box(k, b, gf, false)?;
        let (origin, x, y) = plane.position().canonical();
        let normal = x.cross(y);
        planes.push(PeerPlane {
            origin,
            normal,
            bbox: fbox,
        });
    }
    if planes.is_empty() {
        return Ok(Vec::new());
    }

    let mut b_box: Option<crate::geom::extent3d::Extent3d> = None;
    let mut planned = Vec::new();
    for cand in seam_candidates {
        if a.face(cand.face).is_err() || a.edge(cand.seam_edge).is_err() {
            continue;
        }
        if !planes.iter().any(|pl| {
            segment_grazes_plane(
                cand.p0,
                cand.p1,
                cand.dir,
                Some((cand.surf_normal, cand.r0.max(cand.r1))),
                cand.tol,
                pl,
            )
        }) {
            continue;
        }
        let b_box = if let Some(existing) = b_box {
            existing
        } else {
            let mut acc = crate::geom::extent3d::Extent3d::new();
            for &gf in b.face_list() {
                let fbox = crate::query::api_queries::face_bounding_box(k, b, gf, false)?;
                acc = acc.union(&fbox);
            }
            b_box = Some(acc);
            acc
        };
        // Score candidate rotation angles: reject any that also graze a peer plane (whether
        // transversely or tangentially), and prefer angles where both ends of the generator
        // (and its midpoint) lie on the side removed by the boolean (then farthest from all
        // peer planes).
        let in_removed_side = |p: crate::math::Point3| -> bool {
            let outside_box = p.x < b_box.min.x
                || p.x > b_box.max.x
                || p.y < b_box.min.y
                || p.y > b_box.max.y
                || p.z < b_box.min.z
                || p.z > b_box.max.z;
            if prefer_outside {
                outside_box
            } else {
                !outside_box
            }
        };
        let mut ranked: Vec<(bool, f64, f64)> = Vec::new();
        for &theta in &candidate_angles {
            let (sin, cos) = crate::math::det::sin_cos(theta);
            let radial = cand.x * cos + cand.y * sin;
            let q0 = cand.origin + cand.z * cand.v0 + radial * cand.r0;
            let q1 = cand.origin + cand.z * cand.v1 + radial * cand.r1;
            let Ok(qdir) = (q1 - q0).unitize() else {
                continue;
            };
            if planes
                .iter()
                .any(|pl| segment_grazes_plane(q0, q1, qdir, None, cand.tol, pl))
            {
                continue;
            }
            let mid = q0 + (q1 - q0) * 0.5;
            let preferred = in_removed_side(q0) && in_removed_side(q1) && in_removed_side(mid);
            let min_plane_dist = planes
                .iter()
                .flat_map(|pl| {
                    [q0, mid, q1]
                        .into_iter()
                        .map(|pt| (pt - pl.origin).dot(pl.normal).abs())
                })
                .fold(f64::INFINITY, f64::min);
            ranked.push((preferred, min_plane_dist, theta));
        }
        ranked.sort_by(|x, y| y.0.cmp(&x.0).then_with(|| y.1.total_cmp(&x.1)));
        let angles: Vec<f64> = ranked.into_iter().map(|(_, _, theta)| theta).collect();
        if angles.is_empty() {
            continue;
        }
        planned.push(PlannedSeamMove {
            face: cand.face,
            seam_edge: cand.seam_edge,
            angle_dir: cand.angle_dir,
            origin: cand.origin,
            z: cand.z,
            seam_radial: cand.seam_radial,
            tol: cand.tol,
            angles,
        });
    }
    Ok(planned)
}

/// Not upstream (tangency-labs/solidcraft#33627): every face of the result on one of the
/// boolean's new edges `edges` that has two loops or more keeps them apart in its UV space
/// (`SmFace::Test #38`). Where the operands touch exactly beside each other (two pins of radius r
/// 2r apart cut into a block's face, a box a hair off one of them), the face's loops touch, a
/// contact no manifold body holds; the result was returned with the check failing. It is
/// refused by name ([`BooleanFailure::FaceLoopsTouch`]). Only faces on new edges are read, so
/// faces the boolean did not change cost nothing; a test that cannot be run proves nothing and
/// passes.
///
/// # Errors
///
/// [`BooleanFailure::FaceLoopsTouch`]; cancellation and unported calls of the test.
fn faces_loops_apart(k: &Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for &e in edges {
        if b.edge(e).is_err() {
            continue;
        }
        for f in crate::topology::edge::faces(b, e, None)? {
            if !seen.insert(f) {
                continue;
            }
            if crate::topology::face::p2::loops(b, f, false, None)?.len() < 2 {
                continue;
            }
            match crate::topology::face::assert_tests::assert_test_face38(k, b, f) {
                Ok(false) => {
                    return Err(SolidError::boolean(
                        OP_BOOLEAN,
                        BooleanFailure::FaceLoopsTouch,
                    ));
                }
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Ok(true) | Err(_) => {}
            }
        }
    }
    Ok(())
}

/// Not upstream (#37969): no face of the difference or intersection `b` is left between two edges
/// that coincide (`SmFace::Test #33`). Two boxes whose corner edges lie 2e-5 apart came back with
/// such a face, or as two of them alone, once the stretch of their crossing outside a face was
/// left out ([`crate::kernel::WorkCounters::crossings_outside_a_face`]): only then is it asked,
/// and only of a face with one loop of two edges. The application's booleans collapse such a face where the two edges are proved one
/// (`collapse_proved_coincident_two_edge_faces`) and check the rest themselves, so they call the
/// merge without this.
///
/// # Errors
///
/// [`crate::error::boolean::BooleanFailure::Defect`]; cancellation and unported calls of the
/// test. A test that cannot be run proves nothing and passes.
fn no_coincident_two_edge_face(k: &Kernel, b: &mut Brep) -> Result<()> {
    for f in b.face_list().to_vec() {
        let [l] = crate::topology::face::p2::loops(b, f, false, None)?[..] else {
            continue;
        };
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        if crate::topology::loopuse::edgeuses(b, lu, None, None)?.len() != 2 {
            continue;
        }
        match crate::topology::face::assert_tests::assert_test_face33(k, b, f) {
            Ok(false) => {
                return Err(SolidError::boolean_defect(
                    OP_BOOLEAN,
                    BooleanStage::Merge,
                    "the result has a face between two edges that coincide: the solids meet in a \
                     strip too thin for the merge to close",
                ));
            }
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Ok(true) | Err(_) => {}
        }
    }
    Ok(())
}

fn is_manifold_solid(brep: &Brep) -> Result<bool> {
    crate::topology::brep::p2::is_manifold_solid(brep)
}

/// Not upstream (#37969): the faces of `b` with void on both sides, and the others, which bound
/// material (a region the kernel is unsure of counts as material). The first bound nothing and
/// are left out of the body later: a hair's sliver of a wall between two that touch does no harm.
fn faces_between_voids(b: &Brep) -> Result<[Vec<crate::topology::FaceId>; 2]> {
    let (mut hollow, mut bounding) = (Vec::new(), Vec::new());
    for &f in b.face_list() {
        let (one, other) = crate::topology::face::p2::faceuses(b, f)?;
        let mut void_sides = 0;
        for fu in [one, other].into_iter().flatten() {
            if let Some(r) = crate::topology::edgeuse::p1::faceuse_region(b, fu)? {
                void_sides += i32::from(b.region(r)?.is_void() == 1);
            }
        }
        if void_sides == 2 {
            hollow.push(f);
        } else {
            bounding.push(f);
        }
    }
    Ok([hollow, bounding])
}

/// Not upstream (#37969): whether the point `at` lies on one of `faces` of `b` within `tol`. A
/// point that cannot be classified on a face is not on it.
fn on_one_of(
    k: &Kernel,
    b: &mut Brep,
    faces: &[crate::topology::FaceId],
    (at, tol): (crate::math::Point3, f64),
) -> Result<bool> {
    for &f in faces {
        if ignored(crate::query::face::p1::point_on_face(k, b, f, at, tol))?
            .flatten()
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream (#37969): which of `points`, each with its tolerance, lie only on faces of `b`
/// that have void on both sides, and on no face that bounds material: a point of an operand that
/// is on nothing else shows that the operand was lost. Without such a face, the common case, no
/// point is looked at.
///
/// # Errors
///
/// The B-rep walks'; a cancellation or an unported step of the classifications.
pub fn held_between_voids_only(
    k: &Kernel,
    b: &Brep,
    points: &[(crate::math::Point3, f64)],
) -> Result<Vec<bool>> {
    let [hollow, bounding] = faces_between_voids(b)?;
    if hollow.is_empty() {
        return Ok(vec![false; points.len()]);
    }
    let mut scratch = b.clone_sharing_surface_caches();
    points
        .iter()
        .map(|&p| {
            Ok(on_one_of(k, &mut scratch, &hollow, p)?
                && !on_one_of(k, &mut scratch, &bounding, p)?)
        })
        .collect()
}

/// Not upstream (#37969): the first of `points`, each with its tolerance, that lies on a face of
/// `b` that bounds material.
///
/// # Errors
///
/// Those of [`held_between_voids_only`].
pub fn first_on_boundary(
    k: &Kernel,
    b: &Brep,
    points: &[(crate::math::Point3, f64)],
) -> Result<Option<usize>> {
    let [_, bounding] = faces_between_voids(b)?;
    let mut scratch = b.clone_sharing_surface_caches();
    for (i, &p) in points.iter().enumerate() {
        if on_one_of(k, &mut scratch, &bounding, p)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Not upstream: whether each of `points`, each with its tolerance, can lie on a face of `b`
/// that bounds material: `false` only where one of them lies on none. A point with a vertex of
/// `b` beside it lies there; one without is looked for on the faces ([`first_on_boundary`]),
/// which fires no ray, and after a few such found there the rest are taken to lie there too.
///
/// # Errors
///
/// A cancellation; a read of the B-rep.
pub fn can_hold_all(k: &Kernel, b: &Brep, points: &[(crate::math::Point3, f64)]) -> Result<bool> {
    const LOOKED_FOR: usize = 8;
    let mut vertices = Vec::new();
    for &v in b.vertex_list() {
        vertices.push(b.vertex(v)?.point);
    }
    vertices.sort_by(|p, q| p.x.total_cmp(&q.x));
    let at_a_vertex = |&(at, tol): &(crate::math::Point3, f64)| {
        let from = vertices.partition_point(|p| p.x < at.x - tol);
        let near = vertices.get(from..).unwrap_or_default().iter();
        near.take_while(|p| p.x <= at.x + tol)
            .any(|p| p.distance(at) <= tol)
    };
    for &alone in points.iter().filter(|p| !at_a_vertex(p)).take(LOOKED_FOR) {
        match first_on_boundary(k, b, &[alone]) {
            Ok(None) => return Ok(false),
            Err(stop) if stop.is_cancelled() => return Err(stop),
            // (a read that fails is no evidence)
            Ok(Some(_)) | Err(_) => {}
        }
    }
    Ok(true)
}

/// Not upstream: the post-condition of the union, intersection or difference of two manifold
/// solids, read exactly from the result's B-rep (its region labels and its edges' faces), never
/// from a mesh. A result that keeps faces must hold material: one whose every region is void
/// has volume 0 though faces are left, which no such operation gives (an empty result has no
/// faces left). And at each edge with more than two faces, where the result's radial order
/// is the merge's reading of faces that meet there (a tool face tangent to a wall along a line
/// it touches, the wall's sweep ending there or not), the faces must read in order
/// round the edge, as the validity check's radial walk reads them
/// (`edges_read_in_radial_order`, which needs no naming scheme and runs no other test of
/// the edge, so a valid result is never refused by it). Such edges are few, so the check
/// costs little. Either failure is the kernel's, and refused in
/// words rather than returned as a body.
///
/// # Errors
///
/// [`SolidError::Failed`] ([`crate::error::boolean::BooleanFailure::ResultBoundsNoMaterial`]
/// or [`crate::error::boolean::BooleanFailure::Defect`]) for a result that fails either
/// check; those of the check.
fn solid_result_holds(
    k: &mut Kernel,
    result: &mut Brep,
    operation: BooleanOperation,
) -> Result<()> {
    if !matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Intersection | BooleanOperation::Difference
    ) || result.face_list().is_empty()
    {
        return Ok(());
    }
    let mut material = false;
    for r in brep_p1::regions(result, None)? {
        // a region the kernel is unsure of counts as material: only void is refused
        if result.region(r)?.is_void() != 1 {
            material = true;
            break;
        }
    }
    if !material {
        return Err(SolidError::boolean(
            OP_BOOLEAN,
            BooleanFailure::ResultBoundsNoMaterial,
        ));
    }
    let mut crowded = Vec::new();
    for e in brep_p1::edges(result, None)? {
        if crate::topology::edge::faces(result, e, None)?.len() > 2 {
            crowded.push(e);
        }
    }
    if crowded.is_empty() {
        return Ok(());
    }
    // the radial order alone, read from the geometry: it needs no naming scheme, which a
    // result of B-reps recording none lacks though it is valid
    if !crate::topology::brep::validation::edges_read_in_radial_order(k, result, &crowded)? {
        return Err(SolidError::boolean_defect(
            OP_BOOLEAN,
            BooleanStage::Merge,
            "the result of two solids has an edge where more than two faces meet whose faces \
             do not read in order round it: the merge put a face in the wrong sector there",
        ));
    }
    Ok(())
}

/// Booleans two B-reps (`SmApiBoolean`): `brep1` is modified into the result; `brep2`
/// is consumed (returned in [`BooleanOutcome::other`] for the operations upstream keeps
/// it for).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for `SM_BO_EXTRACT_SEPARATE`; otherwise the merge's
/// error ([`SolidError::Unported`] until `SmMerge` is ported).
pub fn boolean(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
) -> Result<BooleanOutcome> {
    validate_boolean_operands(operation)?;
    merge_boolean(k, brep1, brep2, operation, None)
}

/// Runs a Boolean for a caller that can refute an empty result from the original operands.
/// A found crossing is evidence for that refusal and never turns an empty result into an error.
///
/// # Errors
/// The same as [`boolean`].
pub fn boolean_with_empty_crossing_diagnostic(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
) -> Result<(Brep, Option<BooleanFailure>)> {
    validate_boolean_operands(operation)?;
    merge_boolean_with_driver(
        k,
        brep1,
        brep2,
        operation,
        None,
        MergeMethod::ByOperands,
        crate::boolean::merge::p3::DependencyMerge::carrying_attributes()
            .with_empty_crossing_diagnostic(),
    )
    .map(|(outcome, _, crossing)| (outcome.result, crossing))
}

/// Unites two B-reps (`SmApiBooleanUnion`); `brep2` is consumed.
///
/// # Errors
///
/// The merge's error ([`SolidError::Unported`] until `SmMerge` is ported).
pub fn boolean_union(k: &mut Kernel, brep1: Brep, brep2: Brep) -> Result<Brep> {
    validate_boolean_operands(BooleanOperation::Union)?;
    merge_boolean(k, brep1, brep2, BooleanOperation::Union, None).map(|o| o.result)
}

/// Unions two B-reps while constraining unmated faces of `brep2` to regions bordered by
/// every mated edge on the union's kept void side (recovery for grazing radial-sector
/// misclassifications in `make_faceuse`).
///
/// # Errors
///
/// The merge's error.
pub fn boolean_union_constrained(k: &mut Kernel, brep1: Brep, brep2: Brep) -> Result<Brep> {
    validate_boolean_operands(BooleanOperation::Union)?;
    merge_boolean_with_driver(
        k,
        brep1,
        brep2,
        BooleanOperation::Union,
        None,
        MergeMethod::ByOperands,
        crate::boolean::merge::p3::DependencyMerge::carrying_attributes()
            .with_constrain_mated_regions(true),
    )
    .map(|(o, _, _)| o.result)
}

/// Combines non-empty mutually disjoint closed manifold solids sharing the same B-rep tolerance
/// into one B-rep in linear time via `SmBrep::MergeBrep`, preserving every operand's attributes
/// and running [`crate::boolean::apart`]'s merge tail and post-boolean tolerance update once on
/// the combined result.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an empty list; otherwise those of tolerance matching,
/// [`crate::topology::brep::p3::merge_brep`], or the union tail.
pub fn combine_disjoint_breps(k: &mut Kernel, breps: Vec<Brep>) -> Result<Brep> {
    combine_disjoint_boxed_breps(k, breps.into_iter().map(|b| (b, None)).collect())
}

/// [`combine_disjoint_breps`] of B-reps given with their certified boxes
/// ([`crate::boolean::apart::certified_union_box`]), where they are known. The tolerances of a
/// B-rep and the ones before it are matched only where [`Gathered`] can't show that this
/// changes nothing.
fn combine_disjoint_boxed_breps(
    k: &mut Kernel,
    breps: Vec<(Brep, Option<crate::geom::extent3d::Extent3d>)>,
) -> Result<Brep> {
    use crate::topology::brep::p2::{
        brep_ref, copy_source_ref, seed_brep_attributes, ArenaNotifyState,
    };
    use crate::topology::brep::p3::{merge_brep, reseed_records, KeyScheme};
    use crate::topology::loopuse::{entity_of_notify_key, notify_ref};
    use crate::topology::topology::NotifyRecords;

    let mut it = breps.into_iter();
    let Some((mut target, first_box)) = it.next() else {
        return Err(SolidError::invalid_input(
            "boolean::api_brep::combine_disjoint_breps",
            "combine_disjoint_breps requires at least one B-rep",
        ));
    };
    if it.as_slice().is_empty() {
        return Ok(target);
    }
    let mut state = ArenaNotifyState {
        records: NotifyRecords::new(),
        attributes: target.take_attributes(),
    };
    // (two B-reps are compared once either way)
    let mut gathered = match first_box.filter(|_| it.len() > 1) {
        Some(held) => Held::of(k, &target, &held)?.map(|held| Gathered::new(&target, held)),
        None => None,
    };
    for (mut source, source_box) in it {
        k.check_cancelled("boolean::api_brep::combine_disjoint_breps")?;
        gathered = matched_into_group(k, &mut target, gathered, &mut source, source_box)?;
        if !state.records.is_empty() {
            let scheme = KeyScheme {
                key_of: &notify_ref,
                entity_of: &entity_of_notify_key,
                brep_key: brep_ref(&target).key,
                serial: k.context.issued_brep_serial(target.notify_identity()),
            };
            reseed_records(&mut state.records, &mut target, &scheme);
        }
        let src_store = source.take_attributes();
        let src_keys: Vec<crate::geom::attribute::ObjectKey> = src_store
            .attributed_objects()
            .into_iter()
            .filter_map(entity_of_notify_key)
            .map(|e| copy_source_ref(e).key)
            .collect();
        if let Err(err) = seed_brep_attributes(&mut state.attributes, src_store, &copy_source_ref) {
            let _ = state.restore_attributes(&mut target);
            return Err(err);
        }
        let merged = merge_brep(
            k,
            &mut state.env(None),
            &mut target,
            &source,
            &copy_source_ref,
            None,
            None,
            false,
        );
        for key in src_keys {
            let handles = state.attributes.attributes(key);
            for h in handles {
                let _ = state.attributes.remove_attribute(key, h, false);
            }
        }
        if let Err(err) = merged {
            let _ = state.restore_attributes(&mut target);
            return Err(err);
        }
        k.work_counters.add_apart_union();
    }
    state.restore_attributes(&mut target)?;
    crate::boolean::apart::finish_side_by_side_tail(k, &mut target)?;
    let _ = crate::topology::brep::validation::update_tolerances_after_boolean(k, &mut target)?;
    Ok(target)
}

/// Matches the tolerances of `source` and the group `target`
/// ([`crate::boolean::operand_tolerances::matched_tolerances`]), unless `gathered`, what is known
/// of the group, shows that nothing would change. What is then known of the group with
/// `source` in it: `None` once a tolerance was changed.
fn matched_into_group(
    k: &mut Kernel,
    target: &mut Brep,
    gathered: Option<Gathered>,
    source: &mut Brep,
    source_box: Option<crate::geom::extent3d::Extent3d>,
) -> Result<Option<Gathered>> {
    use crate::boolean::operand_tolerances::matched_tolerances;

    let (Some(mut gathered), Some(source_box)) = (gathered, source_box) else {
        matched_tolerances(k, target, source)?;
        return Ok(None);
    };
    let Some(next) = Held::of(k, source, &source_box)? else {
        matched_tolerances(k, target, source)?;
        return Ok(None);
    };
    let stays = gathered.stays_as_it_is(k, target, source, &next)?;
    if !stays || cfg!(debug_assertions) {
        let before = (target.write_stamps(), source.write_stamps());
        matched_tolerances(k, target, source)?;
        let same = before == (target.write_stamps(), source.write_stamps());
        debug_assert!(
            same || !stays,
            "a skipped tolerance match changes an operand"
        );
        if !same {
            return Ok(None);
        }
    }
    gathered.add(next);
    Ok(Some(gathered))
}

/// Unites `breps` into a single B-rep using certified AABB connected-component decomposition
/// ([`crate::boolean::apart`]), linear-time disjoint merges ([`combine_disjoint_breps`]),
/// hub-and-spoke spoke batching, and 3D Morton spatial ordering for overlapping pairs.
///
/// Each pairwise or batched result gets
/// [`crate::topology::brep::validation::update_tolerances_after_boolean`] before participating in
/// the next level.
///
/// # Errors
///
/// Those of certified bounding-box queries, tolerance matching, disjoint merges, or pairwise
/// unions.
pub fn union_all_breps(k: &mut Kernel, breps: Vec<Brep>) -> Result<Option<Brep>> {
    union_all_breps_with(k, breps, |kernel, pairs| {
        let mut out = Vec::new();
        for (a, b) in pairs {
            out.push(union_two_breps_serial(kernel, a, b)?);
        }
        Ok(out)
    })
}

/// Like [`union_all_breps`], but delegates each level's overlapping pairwise unions to
/// `run_pairs` (e.g. `solidcore-ops` runs independent pairs on worker threads while `solidcore`
/// itself stays serial).
///
/// Each pair `(a, b)` returned by `run_pairs` must already have had tolerance matching and
/// [`crate::topology::brep::validation::update_tolerances_after_boolean`] applied, and the
/// output vector must match the length and order of `pairs`.
///
/// # Errors
///
/// Those of certified bounding-box queries, disjoint merges, or `run_pairs`.
pub fn union_all_breps_with<F>(
    k: &mut Kernel,
    breps: Vec<Brep>,
    mut run_pairs: F,
) -> Result<Option<Brep>>
where
    F: FnMut(&mut Kernel, Vec<(Brep, Brep)>) -> Result<Vec<Brep>>,
{
    if breps.len() <= 1 {
        return Ok(breps.into_iter().next());
    }
    let mut items = Vec::new();
    for (index, mut brep) in breps.into_iter().enumerate() {
        let bbox = crate::boolean::apart::certified_union_box(k, &mut brep)?;
        items.push(UnionItem { index, brep, bbox });
    }
    let Some(merged) = reduce_union_items(k, items, &mut run_pairs)? else {
        return Ok(None);
    };
    Ok(Some(merged.brep))
}

struct UnionItem {
    index: usize,
    brep: Brep,
    bbox: Option<crate::geom::extent3d::Extent3d>,
}

fn union_two_breps_serial(k: &mut Kernel, mut a: Brep, mut b: Brep) -> Result<Brep> {
    use crate::boolean::apart::{union_if_apart, Apart};
    crate::boolean::operand_tolerances::matched_tolerances(k, &mut a, &mut b)?;
    let mut brep = match union_if_apart(k, a, b)? {
        Apart::United(r) => *r,
        Apart::NotProved(ba, bb) => boolean(k, *ba, *bb, BooleanOperation::Union)?.result,
    };
    let _ = crate::topology::brep::validation::update_tolerances_after_boolean(k, &mut brep)?;
    Ok(brep)
}

fn boxes_disjoint_same_tol(a: &UnionItem, b: &UnionItem) -> bool {
    a.brep.tolerance().partial_cmp(&b.brep.tolerance()) == Some(core::cmp::Ordering::Equal)
        && matches!((a.bbox, b.bbox), (Some(ba), Some(bb)) if ba.are_disjoint(&bb, 0.0))
}

fn dsu_find(parent: &mut [usize], mut x: usize) -> usize {
    while let Some(&p) = parent.get(x) {
        if p == x {
            break;
        }
        if let Some(&gp) = parent.get(p) {
            if let Some(slot) = parent.get_mut(x) {
                *slot = gp;
            }
        }
        x = p;
    }
    x
}

fn dsu_union(parent: &mut [usize], u: usize, v: usize) {
    let ru = dsu_find(parent, u);
    let rv = dsu_find(parent, v);
    if ru != rv {
        let (lo, hi) = (ru.min(rv), ru.max(rv));
        if let Some(slot) = parent.get_mut(hi) {
            *slot = lo;
        }
    }
}

/// Partition `items` into connected components under AABB overlap without materializing an edge
/// list. Items with unknown (`None`) bounding boxes are conservatively connected to all other
/// items in O(n) unions.
fn partition_overlap_components(items: Vec<UnionItem>) -> Vec<Vec<UnionItem>> {
    let n = items.len();
    if n <= 1 {
        return if n == 0 { Vec::new() } else { vec![items] };
    }
    if items.iter().any(|it| it.bbox.is_none()) {
        // Any unboxed item conservatively overlaps every other item, collapsing all items into
        // one component without scanning boxed pairs.
        return vec![items];
    }
    let mut boxed: Vec<(usize, crate::geom::extent3d::Extent3d)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if let Some(b) = item.bbox {
            boxed.push((i, b));
        }
    }
    boxed.sort_by(|(_, a), (_, b)| a.min().x.total_cmp(&b.min().x));
    let mut parent: Vec<usize> = (0..n).collect();
    for (pos, &(i, ba)) in boxed.iter().enumerate() {
        for &(j, bb) in boxed.iter().skip(pos + 1) {
            if bb.min().x > ba.max().x {
                break;
            }
            if dsu_find(&mut parent, i) != dsu_find(&mut parent, j) && !ba.are_disjoint(&bb, 0.0) {
                dsu_union(&mut parent, i, j);
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<UnionItem>> =
        std::collections::BTreeMap::new();
    for (i, item) in items.into_iter().enumerate() {
        let root = dsu_find(&mut parent, i);
        groups.entry(root).or_default().push(item);
    }
    let mut components: Vec<Vec<UnionItem>> = groups.into_values().collect();
    components.sort_by_key(|c| c.iter().map(|it| it.index).min().unwrap_or(usize::MAX));
    components
}

/// Compute each item's AABB-overlap degree saturated at `cap`, using a streaming x-sweep without
/// retaining an edge list.
fn saturated_overlap_degrees(items: &[UnionItem], cap: usize) -> Vec<usize> {
    let n = items.len();
    let mut boxed: Vec<(usize, crate::geom::extent3d::Extent3d)> = Vec::new();
    let mut unboxed_count = 0_usize;
    for (i, item) in items.iter().enumerate() {
        match item.bbox {
            Some(b) => boxed.push((i, b)),
            None => unboxed_count += 1,
        }
    }
    let mut degree = vec![unboxed_count.min(cap); n];
    if unboxed_count > 0 {
        let unboxed_deg = n.saturating_sub(1).min(cap);
        for (i, item) in items.iter().enumerate() {
            if item.bbox.is_none() {
                if let Some(slot) = degree.get_mut(i) {
                    *slot = unboxed_deg;
                }
            }
        }
    }
    boxed.sort_by(|(_, a), (_, b)| a.min().x.total_cmp(&b.min().x));
    for (pos, &(i, ba)) in boxed.iter().enumerate() {
        for &(j, bb) in boxed.iter().skip(pos + 1) {
            if bb.min().x > ba.max().x {
                break;
            }
            let di = degree.get(i).copied().unwrap_or(cap);
            let dj = degree.get(j).copied().unwrap_or(cap);
            if di >= cap && dj >= cap {
                continue;
            }
            if !ba.are_disjoint(&bb, 0.0) {
                if let Some(slot) = degree.get_mut(i) {
                    *slot = slot.saturating_add(1).min(cap);
                }
                if let Some(slot) = degree.get_mut(j) {
                    *slot = slot.saturating_add(1).min(cap);
                }
            }
        }
    }
    degree
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::manual_clamp
)]
fn morton_key(p: crate::math::Point3, overall: crate::geom::extent3d::Extent3d) -> u64 {
    fn spread(v: u64) -> u64 {
        let mut x = v & 0x1f_ffff;
        x = (x | (x << 32)) & 0x001f_0000_0000_ffff;
        x = (x | (x << 16)) & 0x001f_0000_ff00_00ff;
        x = (x | (x << 8)) & 0x100f_00f0_0f00_f00f;
        x = (x | (x << 4)) & 0x10c3_0c30_c30c_30c3;
        x = (x | (x << 2)) & 0x1249_2492_4924_9249;
        x
    }
    const SCALE: f64 = ((1_u32 << 21) - 1) as f64;
    let quant = |val: f64, lo: f64, hi: f64| -> u64 {
        let span = hi - lo;
        if !(span > 0.0 && span.is_finite()) {
            return 0;
        }
        let norm = ((val - lo) / span).max(0.0).min(1.0);
        if norm.is_nan() {
            return 0;
        }
        (norm * SCALE) as u64
    };
    let min = overall.min();
    let max = overall.max();
    let qx = quant(p.x, min.x, max.x);
    let qy = quant(p.y, min.y, max.y);
    let qz = quant(p.z, min.z, max.z);
    spread(qx) | (spread(qy) << 1) | (spread(qz) << 2)
}

fn sort_morton(items: &mut [UnionItem]) {
    let mut overall = crate::geom::extent3d::Extent3d::new();
    for it in &*items {
        if let Some(b) = it.bbox {
            overall = overall.union(&b);
        }
    }
    if overall.has_negative_volume() {
        items.sort_by_key(|it| it.index);
        return;
    }
    items.sort_by_key(|it| match it.bbox {
        Some(b) => (0_u8, morton_key(b.mid(), overall), it.index),
        None => (1_u8, 0_u64, it.index),
    });
}

fn union_two_items<F>(
    k: &mut Kernel,
    a: UnionItem,
    b: UnionItem,
    run_pairs: &mut F,
) -> Result<UnionItem>
where
    F: FnMut(&mut Kernel, Vec<(Brep, Brep)>) -> Result<Vec<Brep>>,
{
    let index = a.index.min(b.index);
    if boxes_disjoint_same_tol(&a, &b) {
        let mut brep = combine_disjoint_breps(k, vec![a.brep, b.brep])?;
        let bbox = crate::boolean::apart::certified_union_box(k, &mut brep)?;
        return Ok(UnionItem { index, brep, bbox });
    }
    let mut results = run_pairs(k, vec![(a.brep, b.brep)])?;
    let mut brep = results.pop().ok_or_else(|| {
        SolidError::invalid_input(
            "boolean::api_brep::union_two_items",
            "missing pairwise union result",
        )
    })?;
    let bbox = crate::boolean::apart::certified_union_box(k, &mut brep)?;
    Ok(UnionItem { index, brep, bbox })
}

fn reduce_union_items<F>(
    k: &mut Kernel,
    items: Vec<UnionItem>,
    run_pairs: &mut F,
) -> Result<Option<UnionItem>>
where
    F: FnMut(&mut Kernel, Vec<(Brep, Brep)>) -> Result<Vec<Brep>>,
{
    if items.len() <= 1 {
        return Ok(items.into_iter().next());
    }
    let components = partition_overlap_components(items);
    if components.len() == 1 {
        let Some(comp) = components.into_iter().next() else {
            return Ok(None);
        };
        return Ok(Some(reduce_union_component(k, comp, 0, run_pairs)?));
    }
    let mut disjoint: Vec<UnionItem> = Vec::new();
    for comp in components {
        disjoint.push(reduce_union_component(k, comp, 0, run_pairs)?);
    }
    combine_disjoint_union_items(k, disjoint, run_pairs).map(Some)
}

fn combine_disjoint_union_items<F>(
    k: &mut Kernel,
    items: Vec<UnionItem>,
    run_pairs: &mut F,
) -> Result<UnionItem>
where
    F: FnMut(&mut Kernel, Vec<(Brep, Brep)>) -> Result<Vec<Brep>>,
{
    let mut by_tol: std::collections::BTreeMap<u64, Vec<UnionItem>> =
        std::collections::BTreeMap::new();
    let mut fallback = Vec::new();
    for item in items {
        let tol = item.brep.tolerance();
        if item.bbox.is_some() && tol.is_finite() && tol > 0.0 {
            by_tol.entry(tol.to_bits()).or_default().push(item);
        } else {
            fallback.push(item);
        }
    }
    let mut merged_groups: Vec<UnionItem> = Vec::new();
    for group in by_tol.into_values() {
        if group.len() >= 2 {
            let index = group.iter().map(|x| x.index).min().unwrap_or(0);
            let breps = group.into_iter().map(|item| (item.brep, item.bbox));
            let mut brep = combine_disjoint_boxed_breps(k, breps.collect())?;
            let bbox = crate::boolean::apart::certified_union_box(k, &mut brep)?;
            merged_groups.push(UnionItem { index, brep, bbox });
        } else if let Some(single) = group.into_iter().next() {
            merged_groups.push(single);
        }
    }
    merged_groups.sort_by_key(|x| x.index);
    let mut acc: Option<UnionItem> = None;
    for item in merged_groups.into_iter().chain(fallback) {
        acc = Some(match acc {
            Some(prev) => union_two_items(k, prev, item, run_pairs)?,
            None => item,
        });
    }
    acc.ok_or_else(|| {
        SolidError::invalid_input(
            "boolean::api_brep::combine_disjoint_union_items",
            "empty component list",
        )
    })
}

const MAX_HUB_SPLIT_DEPTH: usize = 16;

fn reduce_union_component<F>(
    k: &mut Kernel,
    mut comp: Vec<UnionItem>,
    depth: usize,
    run_pairs: &mut F,
) -> Result<UnionItem>
where
    F: FnMut(&mut Kernel, Vec<(Brep, Brep)>) -> Result<Vec<Brep>>,
{
    if comp.len() == 1 {
        if let Some(only) = comp.pop() {
            return Ok(only);
        }
    }
    if depth < MAX_HUB_SPLIT_DEPTH && comp.len() >= 5 {
        let hub_threshold = (comp.len() >> 1).max(4);
        let degree = saturated_overlap_degrees(&comp, hub_threshold);
        let has_hub = degree.iter().any(|&d| d >= hub_threshold);
        let has_spoke = degree.iter().any(|&d| d < hub_threshold);
        if has_hub && has_spoke {
            let mut hubs = Vec::new();
            let mut spokes = Vec::new();
            for (item, deg) in comp.into_iter().zip(degree) {
                if deg >= hub_threshold {
                    hubs.push(item);
                } else {
                    spokes.push(item);
                }
            }
            let spoke_components = partition_overlap_components(spokes);
            if spoke_components.len() > 1 {
                let mut reduced_spokes = Vec::new();
                for sc in spoke_components {
                    reduced_spokes.push(reduce_union_component(k, sc, depth + 1, run_pairs)?);
                }
                let combined_spokes = combine_disjoint_union_items(k, reduced_spokes, run_pairs)?;
                let mut all = hubs;
                all.push(combined_spokes);
                return reduce_pairwise_morton(k, all, run_pairs);
            }
            let mut restored = hubs;
            for sc in spoke_components {
                restored.extend(sc);
            }
            comp = restored;
        }
    }
    reduce_pairwise_morton(k, comp, run_pairs)
}

fn reduce_pairwise_morton<F>(
    k: &mut Kernel,
    mut level: Vec<UnionItem>,
    run_pairs: &mut F,
) -> Result<UnionItem>
where
    F: FnMut(&mut Kernel, Vec<(Brep, Brep)>) -> Result<Vec<Brep>>,
{
    if level.len() >= 5 {
        sort_morton(&mut level);
    }
    while level.len() > 1 {
        let mut next: Vec<UnionItem> = Vec::new();
        let mut bool_indices: Vec<usize> = Vec::new();
        let mut bool_pairs: Vec<(Brep, Brep)> = Vec::new();
        let mut it = level.into_iter();
        while let Some(a) = it.next() {
            match it.next() {
                Some(b) => {
                    if boxes_disjoint_same_tol(&a, &b) {
                        let index = a.index.min(b.index);
                        let mut brep = combine_disjoint_breps(k, vec![a.brep, b.brep])?;
                        let bbox = crate::boolean::apart::certified_union_box(k, &mut brep)?;
                        next.push(UnionItem { index, brep, bbox });
                    } else {
                        bool_indices.push(a.index.min(b.index));
                        bool_pairs.push((a.brep, b.brep));
                    }
                }
                None => next.push(a),
            }
        }
        if !bool_pairs.is_empty() {
            let results = run_pairs(k, bool_pairs)?;
            if results.len() != bool_indices.len() {
                return Err(SolidError::invalid_input(
                    "boolean::api_brep::reduce_pairwise_morton",
                    "pairwise union runner returned mismatched count",
                ));
            }
            for (index, mut brep) in bool_indices.into_iter().zip(results) {
                let bbox = crate::boolean::apart::certified_union_box(k, &mut brep)?;
                next.push(UnionItem { index, brep, bbox });
            }
        }
        next.sort_by_key(|it| it.index);
        level = next;
    }
    level.pop().ok_or_else(|| {
        SolidError::invalid_input(
            "boolean::api_brep::reduce_pairwise_morton",
            "empty union level",
        )
    })
}

/// Subtracts `brep2` from `brep1` (`SmApiBooleanDifference`); `brep2` is consumed.
///
/// # Errors
///
/// The merge's error ([`SolidError::Unported`] until `SmMerge` is ported).
pub fn boolean_difference(k: &mut Kernel, brep1: Brep, brep2: Brep) -> Result<Brep> {
    validate_boolean_operands(BooleanOperation::Difference)?;
    let left_out = k.work_counters.crossings_outside_a_face();
    let mut result = merge_boolean(k, brep1, brep2, BooleanOperation::Difference, None)?.result;
    if k.work_counters.crossings_outside_a_face() > left_out {
        no_coincident_two_edge_face(k, &mut result)?;
    }
    Ok(result)
}

/// Intersects two B-reps (`SmApiBooleanIntersection`); `brep2` is consumed.
///
/// # Errors
///
/// The merge's error ([`SolidError::Unported`] until `SmMerge` is ported).
pub fn boolean_intersection(k: &mut Kernel, brep1: Brep, brep2: Brep) -> Result<Brep> {
    validate_boolean_operands(BooleanOperation::Intersection)?;
    let left_out = k.work_counters.crossings_outside_a_face();
    let mut result = merge_boolean(k, brep1, brep2, BooleanOperation::Intersection, None)?.result;
    if k.work_counters.crossings_outside_a_face() > left_out {
        no_coincident_two_edge_face(k, &mut result)?;
    }
    Ok(result)
}

/// Merges `brep2` into `brep1` (`SmApiBooleanMerge`); `brep2` is consumed.
///
/// # Errors
///
/// The merge's error ([`SolidError::Unported`] until `SmMerge` is ported).
pub fn boolean_merge(k: &mut Kernel, brep1: Brep, brep2: Brep) -> Result<Brep> {
    validate_boolean_operands(BooleanOperation::Merge)?;
    merge_boolean(k, brep1, brep2, BooleanOperation::Merge, None).map(|o| o.result)
}

/// Applies one boolean operation across a list of at least two B-reps
/// (`SmApiMergeBreps`). The list is validated first and left untouched on rejection;
/// once validation passes the B-reps are consumed (the list is drained), as upstream.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for fewer than two B-reps or an operation other than
/// union, intersection, difference or merge; otherwise the merge's error
/// (including [`SolidError::Unported`] for missing merge-engine dependencies).
#[allow(clippy::ptr_arg)] // the list is drained on success, as upstream consumes it
pub fn merge_breps(
    k: &mut Kernel,
    breps: &mut Vec<Brep>,
    operation: BooleanOperation,
) -> Result<Brep> {
    // The output is valid only on success. Reject every unsafe list shape before the
    // kernel has a chance to consume it.
    let kernel_operation = match merge_breps_kernel_operation(operation) {
        Some(op) if merge_breps_inputs_are_valid(breps) => op,
        _ => {
            return Err(SolidError::invalid_input(
                OP_MERGE_BREPS,
                "fewer than two B-reps or an operation other than union, intersection, difference or merge",
            ))
        }
    };
    // `SmMerge::merge_breps(rBreps, lKernelOperation, rpResult)`, then `SM_ERR` when it
    // succeeds without a result.
    let mut result = crate::boolean::merge::p3::merge_breps(
        k,
        breps,
        kernel_operation,
        None,
        &mut crate::boolean::merge::p3::DependencyMerge::carrying_attributes(),
    )?;
    // (not upstream: the port's cached topology fields, true again for the caller)
    result.refresh_cached_topology();
    Ok(result)
}

/// Booleans two B-reps with full merge-option control (`SmApiBooleanWithOptions`):
/// cookie cutter, imprinting, post-processing, imprint-and-classify and keeping the
/// second operand.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for `SM_BO_EXTRACT_SEPARATE`; otherwise the merge's
/// error ([`SolidError::Unported`] until `SmMerge` is ported).
pub fn boolean_with_options(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
    options: MergeOptions,
) -> Result<BooleanOutcome> {
    validate_boolean_operands(operation)?;
    merge_boolean(k, brep1, brep2, operation, Some(options))
}

/// Booleans two B-reps and returns the intersection edges on the result
/// (`SmApiBooleanWithCurves`): as [`boolean`], plus `SmMerge::m_vEdges`, the common
/// edges the merge found on the first B-rep, in its order.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for `SM_BO_EXTRACT_SEPARATE`; otherwise the merge's
/// error.
pub fn boolean_with_curves(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
) -> Result<BooleanWithCurves> {
    validate_boolean_operands(operation)?;
    let (outcome, edges) =
        merge_boolean_by(k, brep1, brep2, operation, None, MergeMethod::ByOperands)?;
    Ok(BooleanWithCurves {
        outcome,
        intersection_edges: edges,
    })
}

/// Booleans two B-reps with `NonManifoldBoolean` whatever their kind
/// (`SmApiNonManifoldBoolean`): `brep1` is modified into the result; `brep2` is
/// consumed (returned in [`BooleanOutcome::other`] for the operations upstream keeps it
/// for).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for `SM_BO_EXTRACT_SEPARATE`; otherwise the merge's
/// error.
pub fn non_manifold_boolean(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: BooleanOperation,
) -> Result<BooleanOutcome> {
    validate_boolean_operands(operation)?;
    merge_boolean_by(k, brep1, brep2, operation, None, MergeMethod::NonManifold)
        .map(|(outcome, _)| outcome)
}

/// Merges each face of `brep2` into `brep1` in turn (`SmApiPiecewiseMerge`,
/// `SmMerge::PiecewiseMerge(NULL, FALSE, bCreateNewBrepsForFaces, rpResult)`), each
/// through a stand-alone sheet B-rep when `create_new_breps_for_faces`. `brep2` is
/// imprinted, not deleted.
///
/// # Errors
///
/// The merge's error; `SM_ERR` if the merge's result were not `brep1` (upstream's
/// `PiecewiseMerge` always returns its first operand, so this does not happen).
pub fn piecewise_merge(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    create_new_breps_for_faces: bool,
) -> Result<PiecewiseMergeOutcome> {
    use crate::sweep::topology_sweep::access::SweepAccess;
    validate_boolean_operands(BooleanOperation::PartialMerge)?;
    let mut model = PrimitiveModel::new(k, brep1);
    let other_id = model.add_brep(brep2)?;
    // SmMerge sMerge(*pContext, pBrep1, pBrep2): tolerance and angle 0, both computed
    let merge = model.new_merge(
        PrimitiveModel::MAIN,
        PrimitiveModel::MAIN,
        other_id,
        0.0,
        0.0,
    )?;
    let merged = model.piecewise_merge(merge, false, create_new_breps_for_faces);
    model.delete_merge(merge);
    let result_id = merged?;
    if result_id != PrimitiveModel::MAIN {
        // PiecewiseMerge's result is its first operand
        return Err(SolidError::boolean_defect(
            OP_PIECEWISE,
            BooleanStage::Tree,
            "the piecewise merge returned another B-rep than its first operand, though it \
             always merges into its first operand and returns it",
        ));
    }
    let mut other = model.take_brep(other_id)?;
    let mut result = model.into_brep()?;
    // (not upstream: the port's cached topology fields, true again for the caller)
    result.refresh_cached_topology();
    other.refresh_cached_topology();
    Ok(PiecewiseMergeOutcome { result, other })
}

/// Not upstream (#27249): the faces of `faces` (faces of `b`) that touch with their boundaries
/// apart, directly or through others, as groups of indices into `faces`. Two faces touch so
/// when they share no vertex and an edge of one meets an edge of the other within `b`'s
/// tolerance. Their tight boxes ([`crate::query::api_queries::face_bounding_box`]) and those
/// of the two edges, each grown by the tolerance, must not be disjoint (`AreDisjoint`, a
/// prefilter on numeric boxes). A pair of edges whose curves are proved apart by the
/// tolerance ([`Curve::proved_apart`] on their outward native hulls, never samples) does not
/// meet; any other pair is intersected (`GlobalCurveIntersect` within the tolerance), and
/// meets when that finds a point or a range. So a group holds only faces that meet, and two
/// close edges the proof cannot settle cost an intersection, not a union.
///
/// Faces that share a vertex are taken to be related where they meet (an earlier boolean
/// gave them that vertex) and are not grouped by that pair; a face wholly inside another,
/// its boundary away from the other's, is not grouped either (whether the 2D boolean takes
/// such an operand right is not settled here).
///
/// The 2D boolean (`SmApiBoolean2d`) relates the entities of its two operands, never those of
/// one operand to each other, so an operand whose faces touch with their boundaries apart (a
/// sheet of one face per closed outline) gives a wrong result or is refused there; uniting
/// each group first gives the faces one vertex at each touch. Each face is in exactly one
/// group, the groups in the order of their least index. Per-vertex and per-edge tolerances
/// larger than `b`'s are not taken. Every two faces' boxes are compared, so the test grows
/// with the square of the number of faces.
///
/// # Errors
///
/// Those of the box queries, the proofs and the intersections;
/// `BooleanFailure::EdgeWithoutCurve` (class `invalid_input`) for an edge with no curve;
/// [`SolidError::Cancelled`] when the call is cancelled.
pub fn faces_that_meet(
    k: &Kernel,
    b: &Brep,
    faces: &[crate::topology::FaceId],
) -> Result<Vec<Vec<usize>>> {
    const OP: &str = "boolean::api_brep::faces_that_meet";
    let grow = b.tolerance();
    // each face's grown box, vertices, and edges with their grown boxes
    let mut boxes = Vec::new();
    let mut corners = Vec::new();
    let mut rims = Vec::new();
    for &f in faces {
        k.check_cancelled(OP)?;
        let mut tight = crate::query::api_queries::face_bounding_box(k, b, f, true)?;
        tight.expand_absolute(grow);
        boxes.push(tight);
        let mut own = crate::topology::face::p4::vertices(b, f, None, false, None)?;
        own.sort_unstable();
        own.dedup();
        corners.push(own);
        let mut edges = Vec::new();
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            if edges.iter().any(|&(seen, _)| seen == e) {
                continue;
            }
            let mut edge_box = crate::query::api_queries::edge_bounding_box(k, b, e, true)?;
            edge_box.expand_absolute(grow);
            edges.push((e, edge_box));
        }
        rims.push(edges);
    }
    // whether faces `i` and `j` touch with their boundaries apart
    let touch = |i: usize, j: usize| -> Result<bool> {
        let (Some(vi), Some(vj)) = (corners.get(i), corners.get(j)) else {
            return Ok(false);
        };
        if vi.iter().any(|v| vj.binary_search(v).is_ok()) {
            return Ok(false);
        }
        let (Some(ei), Some(ej)) = (rims.get(i), rims.get(j)) else {
            return Ok(false);
        };
        for &(e, ref ebox) in ei {
            for &(h, ref hbox) in ej {
                if ebox.are_disjoint(hbox, 0.0) {
                    continue;
                }
                let (de, dh) = (b.edge(e)?, b.edge(h)?);
                let (Some(ce), Some(ch)) = (de.curve.as_ref(), dh.curve.as_ref()) else {
                    return Err(SolidError::boolean(OP, BooleanFailure::EdgeWithoutCurve));
                };
                // the proof settles most near pairs cheaply; the rest are intersected
                if ce.proved_apart(k, de.interval, ch, dh.interval, grow)? {
                    continue;
                }
                let met = ce.global_curve_intersect::<crate::topology::ObjectHandle>(
                    k,
                    &de.interval,
                    ch,
                    &dh.interval,
                    grow,
                    &crate::curve::curve::p8::CurveIntersectOptions::default(),
                )?;
                if !met.is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    };
    let n = boxes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    for (i, x) in boxes.iter().enumerate() {
        k.check_cancelled(OP)?;
        for (j, y) in boxes.iter().enumerate().skip(i + 1) {
            if x.are_disjoint(y, 0.0) || !touch(i, j)? {
                continue;
            }
            join_least(&mut parent, i, j);
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_of: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        let r = root(&mut parent, i);
        let at = if let Some(at) = group_of.get(r).copied().flatten() {
            at
        } else {
            groups.push(Vec::new());
            let at = groups.len() - 1;
            if let Some(slot) = group_of.get_mut(r) {
                *slot = Some(at);
            }
            at
        };
        if let Some(group) = groups.get_mut(at) {
            group.push(i);
        }
    }
    Ok(groups)
}

/// The planar 2D boolean of two B-reps whose faces all lie on one plane
/// (`SmApiBoolean2d`, `SmPrimitiveCreation::Boolean2D`): union, intersection, A minus
/// B, exclusive or or merge of their regions. On success with faces on both sides the
/// first operand is modified into the result and the second consumed; an operand
/// without faces leaves both unchanged ([`Boolean2dOutcome::Unassigned`]). Both
/// operands' edge attributes ([`Brep::add_attribute`]) carry through to the
/// corresponding result edges. If coincident edges carry attributes with the same
/// identifier, only one attribute with that identifier is propagated to the
/// result edge; which operand's attribute is retained is unspecified. Use distinct
/// identifiers when both attributes must be retained. When input edges are merged,
/// attributes apply to the resulting edge and do not identify source subintervals.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for surfaces that are not coincident planes; those of
/// the boolean.
pub fn boolean_2d(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: Boolean2d,
) -> Result<Boolean2dOutcome> {
    boolean_2d_observed(k, brep1, brep2, operation, None)
}

/// The same planar boolean with complete input-edge source sets carried through
/// its existing split, copy, coincidence, merge and cleanup notifications.
/// Unknown or incompletely observed history stays unknown.
///
/// # Errors
/// Those of the geometric boolean.
pub fn boolean_2d_with_edge_history(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: Boolean2d,
    first: &super::edge_history::EdgeSources,
    second: &super::edge_history::EdgeSources,
    history: &mut super::edge_history::BoundaryHistory,
) -> Result<(Boolean2dOutcome, super::edge_history::EdgeSources)> {
    super::edge_history::run(k, brep1, brep2, operation, first, second, history)
}

pub(super) fn boolean_2d_observed(
    k: &mut Kernel,
    brep1: Brep,
    brep2: Brep,
    operation: Boolean2d,
    context: Option<&mut crate::geom::context::Context>,
) -> Result<Boolean2dOutcome> {
    use crate::topology::topology_traverser::Marks;
    let mut primary = brep1;
    let mut other = brep2;
    let mut primary_marks = Marks::default();
    let mut other_marks = Marks::default();
    let mut result = None;
    {
        // Both operands carry attributes under distinct notification identities.
        let mut state = CopyNotifyState::with_attributes_of(&mut other, &mut primary)?;
        let r = PrimitiveCreation::boolean_2d_keyed(
            k,
            &mut primary,
            &mut other,
            operation,
            &mut result,
            (&mut primary_marks, &mut other_marks),
            &mut state.env(context),
            Some(&crate::topology::brep::p2::copy_source_ref),
        );
        let restored =
            state.restore_attributes(&mut other, result.as_mut().unwrap_or(&mut primary));
        r?;
        restored?;
    }
    Ok(match result {
        Some(mut result) => {
            // (not upstream: the port's cached topology fields, true again for the caller)
            result.refresh_cached_topology();
            Boolean2dOutcome::Result(result)
        }
        None => Boolean2dOutcome::Unassigned {
            brep1: primary,
            brep2: Box::new(other),
        },
    })
}

/// Booleans two lists of B-reps or surfaces (`SmApiBooleanLists`, wrapping
/// `SmMerge::BooleanLists`). `operation` is `0` intersect, `1` union, `2` exclusive
/// or, `3` A minus B, `4` B minus A. The inputs are not modified.
///
/// # Errors
///
/// The first dependency error reached by `merge::p3::boolean_lists`.
pub fn boolean_lists(
    k: &mut Kernel,
    breps1: &[Brep],
    surfaces1: &[Surface],
    breps2: &[Brep],
    surfaces2: &[Surface],
    operation: i32,
) -> Result<BooleanListsResult> {
    let mut out = crate::boolean::merge::p3::boolean_lists(
        k, breps1, surfaces1, breps2, surfaces2, operation, None,
    )?;
    // (not upstream: the port's cached topology fields, true again for the caller)
    for b in &mut out.breps {
        b.refresh_cached_topology();
    }
    Ok(out)
}

/// Combines B-reps by CSG trees in postfix notation (`SmApiBooleanTrees`, wrapping
/// `SmMerge::BooleanTrees`): a node `>= 0` is an index into `breps`, `-1` to `-6` are
/// union, intersection, difference, merge, exclusive or and slice. On success
/// `breps` holds one result per tree followed by the unused B-reps.
///
/// # Errors
///
/// Dependency errors, or `InvalidInput` for an out-of-range executed leaf or
/// a binary operation that would dereference a null operand upstream.
pub fn boolean_trees(
    k: &mut Kernel,
    breps: &mut Vec<Option<Brep>>,
    post_fix_trees: &[i64],
) -> Result<()> {
    crate::boolean::merge::p3::boolean_trees(
        k,
        breps,
        post_fix_trees,
        None,
        &mut crate::boolean::merge::p3::DependencyMerge::carrying_attributes(),
    )?;
    // (not upstream: the port's cached topology fields, true again for the caller)
    for b in breps.iter_mut().flatten() {
        b.refresh_cached_topology();
    }
    Ok(())
}

/// `SmApiTessellateBoundaries`: the edges of `b` as polylines within
/// `angle_tol_deg` ([`brep_p1::tessellate_boundaries`], `SmBrep::TessellateBoundaries`).
///
/// # Errors
///
/// Those of [`brep_p1::tessellate_boundaries`].
pub fn tessellate_boundaries(
    k: &Kernel,
    b: &Brep,
    angle_tol_deg: f64,
) -> Result<BoundaryTessellation> {
    brep_p1::tessellate_boundaries(k, b, angle_tol_deg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::context::MarkType;
    use crate::math::det;

    /// A geometry curve over a cubic NURB on `knots` with the control points `pts`.
    fn cubic(pts: &[[f64; 3]], knots: Vec<f64>) -> crate::curve::curve::p2::Curve {
        use crate::curve::curve::p2::{Curve, CurveKind};
        use crate::nurbs::b_spline_curve::p1::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let pw = pts
            .iter()
            .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
            .collect();
        let nurb = crate::nurbs::crv_basic::Curve::new(pw, 3, knots).unwrap();
        Curve::new(CurveKind::BSpline(BSplineCurve::from_nurb(nurb, 3, false)))
    }

    fn segment(a: [f64; 3], z: [f64; 3]) -> crate::curve::curve::p2::Curve {
        use crate::curve::curve::p2::{Curve, CurveKind};
        let p = |v: [f64; 3]| crate::math::Point3::new(v[0], v[1], v[2]);
        Curve::new(CurveKind::Line(crate::curve::line::Line::from_points(
            p(a),
            p(z),
            3,
        )))
    }

    /// What [`glue_all_or_none`] must put back: the edge list and every edge's uses,
    /// tolerance and interval, and the counts of faces and vertices.
    fn fingerprint(b: &Brep) -> String {
        let edges: Vec<String> = b
            .edge_list()
            .iter()
            .map(|&e| {
                let d = b.edge(e).unwrap();
                format!("{e:?} {:?} {} {:?}", d.edgeuses, d.tolerance, d.interval)
            })
            .collect();
        format!("{edges:?} {} {}", b.faces().len(), b.vertices().len())
    }

    fn unit_box(k: &mut Kernel) -> Brep {
        crate::primitive::api_primitives::create_box(k, crate::math::Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap()
    }

    /// A gluing whose second pair fails after the first changed the operand and noted an
    /// upstream UB: the operand and the upstream-UB list are put back exactly.
    /// An ordinary failure (`InvalidInput`) then lets the merge go on (0 glued); a failure
    /// that stands for no upstream status (`NotFound`, a stale id) is returned.
    #[test]
    fn a_failed_gluing_restores_the_operand_and_the_ub_list() {
        use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
        let stale = SolidError::NotFound {
            operation: "test",
            entity: crate::error::EntityRef::Edge(EdgeId::from_index(9999)),
        };
        for (failure, propagates) in [
            (SolidError::invalid_input("test", "a broken link"), false),
            (stale, true),
        ] {
            let mut k = Kernel::default();
            let mut b = unit_box(&mut k);
            let (before, ub) = (fingerprint(&b), k.upstream_ub_passed.clone());
            let e = b.edge_list()[0];
            let pairs = [(e, e, OrientType::Same), (e, e, OrientType::Same)];
            let mut failure = Some(failure);
            let mut first = true;
            let r = glue_all_or_none(&mut k, &mut b, &pairs, |k, b, &(e, _, _), _| {
                if first {
                    first = false;
                    b.edge_mut(e)?.tolerance = 7.0;
                    k.note_upstream_ub("test");
                    return Ok(());
                }
                Err(failure.take().unwrap())
            });
            assert_eq!(r.is_err(), propagates, "{r:?}");
            if !propagates {
                assert_eq!(r.unwrap(), 0);
            }
            assert_eq!(fingerprint(&b), before);
            assert_eq!(k.upstream_ub_passed, ub);
        }
    }

    /// The real `GlueEdgesGeneral` through [`glue_all_or_none`]: two box edges that do not
    /// share both vertices fail its precondition (an ordinary failure: nothing glued, the
    /// operand as given), and a stale edge id is returned as an error, the operand again as
    /// given.
    #[test]
    fn glue_edges_general_failures_leave_the_operand_as_given() {
        use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
        use crate::topology::brep::p7::glue_edges_general;
        let mut k = Kernel::default();
        let mut b = unit_box(&mut k);
        let before = fingerprint(&b);
        let list = b.edge_list().to_vec();
        let (e0, far) = (
            list[0],
            *list
                .iter()
                .find(|&&f| {
                    let ends = |x| {
                        let s = crate::topology::edge::start_vertex(&b, x).unwrap();
                        (s, crate::topology::edge::other_vertex(&b, x, s).unwrap())
                    };
                    let ((a, z), (c, d)) = (ends(list[0]), ends(f));
                    a != c && a != d && z != c && z != d
                })
                .unwrap(),
        );
        let glue = |k: &mut Kernel,
                    b: &mut Brep,
                    &(s, d, o): &GluePair,
                    env: &mut crate::topology::edge::NotifyEnv<'_>| {
            glue_edges_general(k, b, Some(s), o, 0.0, true, Some(d), None, env)
        };
        let r = glue_all_or_none(&mut k, &mut b, &[(e0, far, OrientType::Same)], glue);
        assert_eq!(r.unwrap(), 0);
        assert_eq!(fingerprint(&b), before);
        let r = glue_all_or_none(
            &mut k,
            &mut b,
            &[(e0, EdgeId::from_index(9999), OrientType::Same)],
            glue,
        );
        assert!(r.is_err(), "{r:?}");
        assert_eq!(fingerprint(&b), before);
    }

    /// A [`TouchingEdge`] for [`copy_pairs`]: edge `e` between vertices 1 and 2 on `faces`
    /// in shell 0, a line.
    fn touching(e: u32, faces: &[u32]) -> TouchingEdge {
        use crate::topology::{FaceId, ShellId, VertexId};
        let line = segment([0.0; 3], [1.0, 0.0, 0.0]);
        TouchingEdge {
            edge: EdgeId::from_index(e),
            start: VertexId::from_index(1),
            ends: (1, 2),
            shell: Some(ShellId::from_index(0)),
            faces: faces.iter().map(|&f| FaceId::from_index(f)).collect(),
            apart: false,
            kind: Some(core::mem::discriminant(line.kind())),
        }
    }

    fn glued(touches: &[TouchingEdge], coincide: bool) -> Vec<(u32, u32)> {
        let bucket: Vec<usize> = (0..touches.len()).collect();
        copy_pairs(touches, &[bucket], |_, _| Ok(coincide))
            .unwrap()
            .into_iter()
            .map(|(a, b, _)| (a.index(), b.index()))
            .collect()
    }

    /// Split-end copies are kept glued only when every pair that needed its vertices glued ended
    /// in one edge (#15449). Three copies A, B, C of a line: A and B within the tolerance, B and C
    /// within it, A and C not, so the edge glue (each copy into the first of the bucket it
    /// matches) glues B into A and leaves C. The pair B, C then lies apart and the vertex glues
    /// are undone; with C also glued into A, or B and C both into A through a chain, it holds.
    #[test]
    fn split_end_copies_are_kept_only_when_every_needed_pair_ends_in_one_edge() {
        let e = EdgeId::from_index;
        let (a, b, c) = (e(1), e(2), e(3));
        // nothing needed, nothing glued
        assert!(copies_all_glued(&[], &[]));
        // the pair glued directly, either way round
        assert!(copies_all_glued(&[(a, b)], &[(a, b)]));
        assert!(copies_all_glued(&[(a, b)], &[(b, a)]));
        // a needed pair the glue did not touch
        assert!(!copies_all_glued(&[(a, b)], &[]));
        // A-B and B-C needed, only B into A glued: C stays apart
        assert!(!copies_all_glued(&[(a, b), (b, c)], &[(a, b)]));
        // both into A: B and C end in one edge
        assert!(copies_all_glued(&[(a, b), (b, c)], &[(a, b), (a, c)]));
        // a chain: C into B, B into A
        assert!(copies_all_glued(&[(a, c)], &[(b, c), (a, b)]));
    }

    /// The vertices one glue joins are a class, and every two of them must coincide, not only the
    /// pairs a copy pair compared (#15449): A, B, C on a line at 0, 0.75 t and 1.5 t with
    /// tolerance t give A-B and B-C but not A-C, and the class {A, B, C} is refused; with A-C too
    /// it is kept. Two separate classes are judged each on its own.
    #[test]
    fn a_join_class_whose_ends_lie_apart_is_refused() {
        use crate::topology::VertexId;
        use std::collections::{BTreeMap, BTreeSet};

        let v = VertexId::from_index;
        let (a, b, c, d, f) = (v(1), v(2), v(3), v(4), v(5));
        // B and C joined into A, F into D (each class into its lowest index)
        let mut root = BTreeMap::new();
        root.insert(b, a);
        root.insert(c, a);
        root.insert(f, d);
        let pairs = |list: &[(VertexId, VertexId)]| -> BTreeSet<(VertexId, VertexId)> {
            list.iter().map(|&(x, y)| (x.min(y), x.max(y))).collect()
        };
        let coincide = |close: BTreeSet<(VertexId, VertexId)>| {
            move |x: VertexId, y: VertexId| x == y || close.contains(&(x.min(y), x.max(y)))
        };
        // A-B, B-C, D-F: A and C lie apart
        let chain = pairs(&[(a, b), (b, c), (d, f)]);
        assert!(!classes_coincide(&root, coincide(chain)));
        // with A-C too, both classes hold
        let all = pairs(&[(a, b), (b, c), (a, c), (d, f)]);
        assert!(classes_coincide(&root, coincide(all)));
        // the second class alone failing refuses as well
        let no_df = pairs(&[(a, b), (b, c), (a, c)]);
        assert!(!classes_coincide(&root, coincide(no_df)));
    }

    /// A vertex's grid scale makes its cells at least twice its tolerance, a power of two; zero
    /// and subnormal tolerances, and coordinates too far out for the cells, search exact points
    /// only; a partner within the tolerance is at most one cell away on each axis.
    #[test]
    fn a_grid_scale_holds_every_partner_within_the_tolerance_one_cell_away() {
        use crate::math::Point3;

        let o = Point3::new(0.0, 0.0, 0.0);
        for tol in [5e-4, 1e-7, 1.0, 0.75, 3.0e3] {
            let s = tolerance_scale(tol, o).unwrap();
            let cell = power_of_two(s).unwrap();
            assert!(cell >= 2.0 * tol && cell <= 4.0 * tol, "{tol}: cell {cell}");
            // a partner at the tolerance on each axis, from a point just below a cell boundary
            let p = Point3::new(cell - 1e-3 * tol, 7.0 * cell - 1e-3 * tol, -3.0 * cell);
            let q = Point3::new(p.x + tol, p.y - tol, p.z + tol);
            let (cp, cq) = (grid_cell(Some(s), p), grid_cell(Some(s), q));
            assert!(cp.iter().zip(&cq).all(|(x, y)| (x - y).abs() <= 1), "{tol}");
        }
        assert_eq!(tolerance_scale(0.0, o), None);
        assert_eq!(tolerance_scale(f64::MIN_POSITIVE / 4.0, o), None);
        assert_eq!(tolerance_scale(1e-9, Point3::new(1e12, 0.0, 0.0)), None);
        // exact cells: -0 and 0 are one point
        let z = grid_cell(None, Point3::new(-0.0, 0.0, 0.0));
        assert_eq!(z, grid_cell(None, o));
    }

    /// Three coincident edges in one bucket: the copies are checked against every face
    /// already glued, not only the first edge's, so no two copies of one face are glued into one
    /// edge. True copies on distinct faces all glue into the first, one with a face on both of
    /// its sides too (#38620); unproved geometry glues nothing.
    #[test]
    fn copies_are_checked_against_every_face_already_glued() {
        // two copies on face 5 and a first edge on faces 1, 2: only one copy on face 5 joins
        let t = [
            touching(0, &[1, 2]),
            touching(1, &[5, 6]),
            touching(2, &[5, 7]),
        ];
        assert_eq!(glued(&t, true), vec![(0, 1)]);
        // three copies on distinct faces all glue into the first
        let t = [
            touching(0, &[1, 2]),
            touching(1, &[3, 4]),
            touching(2, &[5, 6]),
        ];
        assert_eq!(glued(&t, true), vec![(0, 1), (0, 2)]);
        // a copy with face 5 on both of its sides glues to one on two others, as first or as
        // copy: the tip of a notch in the bottom face and the notch's two walls
        let t = [touching(0, &[5]), touching(1, &[3, 4])];
        assert_eq!(glued(&t, true), vec![(0, 1)]);
        let t = [touching(0, &[3, 4]), touching(1, &[5])];
        assert_eq!(glued(&t, true), vec![(0, 1)]);
        // but not one kept apart
        let mut t = [touching(0, &[5]), touching(1, &[3, 4])];
        t[0].apart = true;
        assert_eq!(glued(&t, true), Vec::<(u32, u32)>::new());
        t.reverse();
        assert_eq!(glued(&t, true), Vec::<(u32, u32)>::new());
        // nor to a copy that has face 5 as well
        let t = [touching(0, &[5]), touching(1, &[5, 3])];
        assert_eq!(glued(&t, true), Vec::<(u32, u32)>::new());
        // a shared face with the first edge, or no coincidence proof: nothing
        let t = [touching(0, &[1, 2]), touching(1, &[2, 3])];
        assert_eq!(glued(&t, true), Vec::<(u32, u32)>::new());
        let t = [touching(0, &[1, 2]), touching(1, &[3, 4])];
        assert_eq!(glued(&t, false), Vec::<(u32, u32)>::new());
    }

    /// Two lines between the same ends, either way round, are within rounding of each other;
    /// a line whose far end is 3e-6 off is bounded by at least that (the bound is sound) and
    /// barely more (it is tight), so with a tolerance of 1e-6 it is not glued.
    #[test]
    fn the_coincidence_bound_of_two_lines_is_their_end_distance() {
        let ivl = crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0);
        let a = segment([1.0, 2.0, 3.0], [11.0, 2.0, 3.0]);
        let same = segment([1.0, 2.0, 3.0], [11.0, 2.0, 3.0]);
        let reversed = segment([11.0, 2.0, 3.0], [1.0, 2.0, 3.0]);
        for b in [&same, &reversed] {
            let d = coincidence_bound(&a, &ivl, b, &ivl).unwrap();
            assert!(d <= 1e-13, "{d}");
        }
        let off = segment([1.0, 2.0, 3.0], [11.0, 2.0 + 3e-6, 3.0]);
        let d = coincidence_bound(&a, &ivl, &off, &ivl).unwrap();
        assert!((3e-6..=3e-6 + 1e-13).contains(&d), "{d}");
        assert!(d > 1e-6);
        // a NaN end has no bound
        let nan = segment([1.0, 2.0, 3.0], [f64::NAN, 2.0, 3.0]);
        assert!(coincidence_bound(&a, &ivl, &nan, &ivl).is_none());
    }

    /// #21801: a circular arc (an ellipse, its rational quadratic NURB) and a polynomial
    /// cubic along it, raised by 1e-6, parameterised apart (as a section curve along a fillet
    /// is): the pair has a certified bound, at least the cubic's sampled distance from the
    /// circle (a lower bound of the Hausdorff distance) and within three times it; before
    /// the fix an ellipse against a B-spline had none. A cubic half a turn away has none.
    #[test]
    fn an_arc_and_a_cubic_along_it_have_a_bound() {
        use crate::curve::curve::p2::{Curve, CurveKind};
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::geom::extent1d::Extent1d;
        use crate::math::{Point3, Vec3};
        let k = Kernel::default();
        let (r, rise) = (1.15, 1e-6);
        let half_pi = std::f64::consts::FRAC_PI_2;
        let arc = Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            // the ellipse's domain is in degrees
            Extent1d::from_min_max(0.0, 90.0),
            r,
            &EllipseOptions::default(),
        )
        .unwrap();
        let knots = arc.base().nurb_ref().unwrap().knots().to_vec();
        let ia = Extent1d::from_min_max(knots[0], knots[knots.len() - 1]);
        let arc = Curve::new(CurveKind::Ellipse(arc));
        // two Hermite spans of the quarter (ends and tangents on the circle)
        let along = |a0: f64, dz: f64| {
            let h = half_pi / 2.0;
            let t = 4.0 / 3.0 * det::tan(h / 4.0);
            let mut pts = vec![];
            for i in 0..2 {
                let (a, b) = (a0 + h * f64::from(i), a0 + h * f64::from(i + 1));
                let p = |u: f64| [r * det::cos(u), r * det::sin(u)];
                let d = |u: f64| [-r * det::sin(u), r * det::cos(u)];
                let (pa, pb, da, db) = (p(a), p(b), d(a), d(b));
                if i == 0 {
                    pts.push([pa[0], pa[1], dz]);
                }
                pts.push([pa[0] + t * da[0], pa[1] + t * da[1], dz]);
                pts.push([pb[0] - t * db[0], pb[1] - t * db[1], dz]);
                pts.push([pb[0], pb[1], dz]);
            }
            cubic(
                &pts,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
            )
        };
        let ib = Extent1d::from_min_max(0.0, 2.0);
        let b = along(0.0, rise);
        // each point's distance from the circle: a lower bound of the Hausdorff distance
        let off_circle = (0..=2000)
            .map(|i| {
                let p = b.evaluate_point(&k, f64::from(i) / 1000.0).unwrap();
                (det::powi(det::hypot(p.x, p.y) - r, 2) + p.z * p.z).sqrt()
            })
            .fold(0.0, f64::max);
        assert!(off_circle >= rise);
        for d in [
            coincidence_bound(&arc, &ia, &b, &ib).unwrap(),
            coincidence_bound(&b, &ib, &arc, &ia).unwrap(),
        ] {
            assert!(
                d >= off_circle && d <= 3.0 * off_circle,
                "{d} vs {off_circle}"
            );
        }
        let off = along(std::f64::consts::PI, 0.0);
        assert!(coincidence_bound(&arc, &ia, &off, &ib).is_none());
    }

    /// The real defect three samples miss: two cubics between the same ends, one straight and
    /// one with a bump of 1e-4 confined to its first eighth (one control point lifted, whose
    /// basis function vanishes outside [0, 1/8]). At t = 1/4, 1/2 and 3/4 they agree exactly,
    /// which the sampled check accepted; the bound over the whole span is at least the bump's
    /// height there, so the pair is not glued. A copy of the straight cubic is within the bound's rounding allowance.
    #[test]
    fn a_bump_between_the_samples_is_not_coincident() {
        let knots = vec![
            0.0, 0.0, 0.0, 0.0, 0.0625, 0.125, 0.1875, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0,
        ];
        // the Greville abscissae, so the straight cubic is the line x = 10 t
        let greville: Vec<f64> = (0..10)
            .map(|i| (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0)
            .collect();
        let straight: Vec<[f64; 3]> = greville.iter().map(|&g| [10.0 * g, 0.0, 0.0]).collect();
        let mut bumped = straight.clone();
        bumped[1][1] = 1e-4;
        let (a, b) = (
            cubic(&straight, knots.clone()),
            cubic(&bumped, knots.clone()),
        );
        let k = Kernel::default();
        for t in [0.25, 0.5, 0.75] {
            let (p, q) = (
                a.evaluate_point(&k, t).unwrap(),
                b.evaluate_point(&k, t).unwrap(),
            );
            assert_eq!(p.distance(q), 0.0, "t = {t}");
        }
        let peak = (0..=1000)
            .map(|i| {
                let t = 0.125 * f64::from(i) / 1000.0;
                a.evaluate_point(&k, t)
                    .unwrap()
                    .distance(b.evaluate_point(&k, t).unwrap())
            })
            .fold(0.0, f64::max);
        let ivl = crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0);
        let d = coincidence_bound(&a, &ivl, &b, &ivl).unwrap();
        assert!(peak > 1e-5 && d >= peak, "bound {d}, peak {peak}");
        assert!(d > 1e-6);
        let copy = cubic(&straight, knots.clone());
        let d = coincidence_bound(&a, &ivl, &copy, &ivl).unwrap();
        // the hull bound charges the rounding of its refinement and elevation
        assert!(d <= 1e-11, "{d}");
        // over half its interval the copy ends 5 short of the straight cubic's end (x = 10 t)
        let half = crate::geom::extent1d::Extent1d::from_min_max(0.0, 0.5);
        let d = coincidence_bound(&a, &ivl, &copy, &half).unwrap();
        assert!(d >= 5.0, "{d}");
        // a line along the straight cubic is within rounding of it; the bumped one is not
        let line = segment([0.0; 3], [10.0, 0.0, 0.0]);
        let d = coincidence_bound(&a, &ivl, &line, &ivl).unwrap();
        assert!(d <= 1e-10, "{d}");
        let d = coincidence_bound(&line, &ivl, &b, &ivl).unwrap();
        assert!(d >= peak, "bound {d}, peak {peak}");
    }

    /// A line edge and a curve an intersection computed along it, as where a straight wall
    /// stands on the line where a small rounding of the other body starts (the wall meets the
    /// rounding along the line edge, a cubic at its own speed): the pair has a certified
    /// bound, so two edges of one operand at one place are known as one. The cubic runs from
    /// x = 0 to 10 with its inner control points at x = 1 and 7, so it does not keep pace with
    /// the line's parameter, which pairing equal parameters would read as far apart. Lifted
    /// by h in its middle, the bound is at least the lift's peak, 3/4 h, and at most h and
    /// rounding (each gate at the part-scale floor, 1e-10); a cubic ending 1 short is at least
    /// 1 from the line's end; either way round, and with the line reversed, the bound is the
    /// same.
    #[test]
    fn a_line_and_a_cubic_along_it_at_another_speed_are_one_edge() {
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let ivl = crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0);
        let line = segment([0.0; 3], [10.0, 0.0, 0.0]);
        let reversed = segment([10.0, 0.0, 0.0], [0.0; 3]);
        let along = cubic(
            &[[0.0; 3], [1.0, 0.0, 0.0], [7.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
            knots.clone(),
        );
        for l in [&line, &reversed] {
            let d = coincidence_bound(l, &ivl, &along, &ivl).unwrap();
            assert!(d <= 1e-10, "{d}");
            let back = coincidence_bound(&along, &ivl, l, &ivl).unwrap();
            assert_eq!(d, back);
        }
        let h = 1e-4;
        let lifted = cubic(
            &[[0.0; 3], [1.0, h, 0.0], [7.0, h, 0.0], [10.0, 0.0, 0.0]],
            knots.clone(),
        );
        let d = coincidence_bound(&line, &ivl, &lifted, &ivl).unwrap();
        assert!((0.75 * h..=h + 1e-10).contains(&d), "{d}");
        let short = cubic(
            &[[0.0; 3], [1.0, 0.0, 0.0], [7.0, 0.0, 0.0], [9.0, 0.0, 0.0]],
            knots.clone(),
        );
        let d = coincidence_bound(&line, &ivl, &short, &ivl).unwrap();
        assert!((1.0..=1.0 + 1e-10).contains(&d), "{d}");
        // part of the cubic, over the part of the line it runs along
        let first = crate::geom::extent1d::Extent1d::from_min_max(0.0, 0.5);
        let mid = along.evaluate_point(&Kernel::default(), 0.5).unwrap();
        let to_mid = segment([0.0; 3], [mid.x, mid.y, mid.z]);
        let d = coincidence_bound(&to_mid, &ivl, &along, &first).unwrap();
        assert!(d <= 1e-10, "{d}");
    }

    /// A STEP part's two edges along one curve, written over unrelated parameter ranges (as
    /// in an imported drip tray: `[2.66, 2.96]` against `[0, 0.5]`) and 1e-4 apart: pairing
    /// equal parameters has no bound for them, so the bound comes from the chain of segments,
    /// within a few percent of the gap, either way round.
    #[test]
    fn two_cubics_along_one_curve_over_unrelated_ranges_have_a_bound() {
        let h = 1e-4;
        let bow = [[0.0; 3], [1.0, 0.3, 0.0], [2.0, 0.3, 0.0], [3.0, 0.0, 0.0]];
        let lifted = bow.map(|[x, y, z]| [x, y, z + h]);
        let a = cubic(&bow, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        let (lo, hi) = (2.656, 2.957);
        let b = cubic(&lifted, vec![lo, lo, lo, lo, hi, hi, hi, hi]);
        let ia = crate::geom::extent1d::Extent1d::from_min_max(0.0, 1.0);
        let ib = crate::geom::extent1d::Extent1d::from_min_max(lo, hi);
        for (x, ix, y, iy) in [(&a, &ia, &b, &ib), (&b, &ib, &a, &ia)] {
            let d = coincidence_bound(x, ix, y, iy).unwrap();
            assert!((h..=1.05 * h).contains(&d), "{d}");
        }
    }

    /// #11652: two edges at one place in the boolean of an imported body with the half-space box
    /// of Split Body (the report's `RhinoPlakat.sc`, plane XY), as the kernel held them: cubics
    /// through the same 22 control points to about 1e-15, between the same two vertices, each
    /// with two faces. Computed apart, their knots, and so their intervals, differ in the last
    /// bits (`0.00012764260588014642` against `…645`, `126.8710252329722` against `…217`).
    /// They are proved within far less than their tolerances (8.86e-5 each), so #16991's pinch
    /// exception (`edges_coincide`) relates the other operand's edge to only one of them.
    #[test]
    fn two_edges_whose_ends_differ_by_rounding_are_proved_coincident() {
        #[rustfmt::skip] // one control point per line
        let a_points = [
            [156.0578566425621, 99.86439419188874, 7.49400541496626e-16],
            [150.5818825877453, 100.1386840106007, 7.493897724062234e-16],
            [145.10590793006884, 100.41296179401826, 5.551115123125783e-17],
            [139.6299326177337, 100.68722650624295, 5.551115123125783e-17],
            [134.1539148106672, 100.96149334682005, 5.551115123125783e-17],
            [128.677896359317, 101.2357473237368, 4.961309141293668e-16],
            [123.20187747919184, 101.50999273876144, 4.961309141293668e-16],
            [110.88083499507144, 102.12704492275914, 4.961309141293668e-16],
            [98.5597904443212, 102.74405584050828, 2.1467203015212988e-16],
            [86.23874741728524, 103.3610971836975, 2.1467203015212988e-16],
            [80.76272828778677, 103.63533778098956, 2.1467203015212988e-16],
            [75.28670944763674, 103.90958415606923, 4.4994390158148434e-17],
            [69.81069097348343, 104.18383783893943, 4.4994390158148434e-17],
            [64.3346724995315, 104.45809152179953, 4.4994390158148434e-17],
            [58.85865439969237, 104.7323526745608, -4.794545294638242e-16],
            [53.382636427839834, 105.00661638264718, -4.794545294638242e-16],
            [47.90661845949938, 105.28088009055766, -4.794545294638242e-16],
            [42.430600626725905, 105.55514650533922, -4.0015318735950843e-16],
            [36.95458224280134, 105.82940191546724, -4.0015318735950843e-16],
            [34.41831277492078, 105.9564258906151, -4.0015318735950843e-16],
            [31.882043182242988, 106.0834473740443, 4.571367831276203e-16],
            [29.345773356827202, 106.21046421013982, 5.708602497135071e-16],
        ];
        let a_knots = [
            (0.00012764260588014642, 4),
            (16.448645532770932, 3),
            (32.89729106692796, 3),
            (69.90674353031204, 3),
            (86.35538908873193, 3),
            (102.80403464654692, 3),
            (119.25268019381248, 3),
            (126.8710252329722, 4),
        ];
        #[rustfmt::skip] // one control point per line
        let b_points = [
            [156.0578566425621, 99.86439419188874, 4.163336341579674e-16],
            [150.5818825877453, 100.1386840106007, 4.163270650128218e-16],
            [145.10590793006884, 100.41296179401824, -6.938893903907228e-18],
            [139.6299326177337, 100.68722650624294, -6.938893903907228e-18],
            [134.1539148106672, 100.96149334682003, -6.938893903907228e-18],
            [128.677896359317, 101.23574732373677, -3.2959746043559335e-16],
            [123.20187747919182, 101.50999273876141, -3.2959746043559335e-16],
            [110.88083499507142, 102.12704492275911, -3.2959746043559335e-16],
            [98.55979044432118, 102.7440558405083, -5.2909066017292616e-17],
            [86.23874741728523, 103.36109718369751, -5.2909066017292616e-17],
            [80.76272828778676, 103.63533778098957, -5.2909066017292616e-17],
            [75.28670944763674, 103.90958415606923, 3.08455518072126e-17],
            [69.81069097348343, 104.18383783893943, 3.08455518072126e-17],
            [64.33467249953148, 104.45809152179955, 3.08455518072126e-17],
            [58.858654399692355, 104.7323526745608, 6.305719835175694e-16],
            [53.38263642783981, 105.00661638264718, 6.305719835175694e-16],
            [47.90661845949936, 105.28088009055766, 6.305719835175694e-16],
            [42.430600626725884, 105.55514650533921, 4.279037601867926e-16],
            [36.95458224280132, 105.82940191546723, 4.279037601867926e-16],
            [34.41831277492077, 105.95642589061507, 4.279037601867926e-16],
            [31.882043182242978, 106.08344737404431, 3.6067510972517887e-16],
            [29.345773356827205, 106.21046421013982, 3.5175691932567927e-16],
        ];
        let b_knots = [
            (0.00012764260588014645, 4),
            (16.448645532770932, 3),
            (32.89729106692798, 3),
            (69.90674353031204, 3),
            (86.35538908873191, 3),
            (102.80403464654694, 3),
            (119.25268019381248, 3),
            (126.87102523297217, 4),
        ];
        let expand = |runs: &[(f64, usize)]| -> Vec<f64> {
            runs.iter()
                .flat_map(|&(k, m)| std::iter::repeat_n(k, m))
                .collect()
        };
        let (a, b) = (
            cubic(&a_points, expand(&a_knots)),
            cubic(&b_points, expand(&b_knots)),
        );
        // each edge's interval is its knots' domain
        let domain = |runs: &[(f64, usize)]| {
            crate::geom::extent1d::Extent1d::from_min_max(runs[0].0, runs[runs.len() - 1].0)
        };
        let (ia, ib) = (domain(&a_knots), domain(&b_knots));
        for (x, ix, y, iy) in [(&a, &ia, &b, &ib), (&b, &ib, &a, &ia)] {
            let d = coincidence_bound(x, ix, y, iy).unwrap();
            assert!(d <= 1e-9, "{d}");
        }
    }

    /// `TestSmTessellateBoundaries` (`tests/SM_API_test/src/TestSmBrep.cpp:1328`): a
    /// box's 12 edges are 2 points each; an edge without curve has none and makes the
    /// result incomplete; an invalid angle tolerance is refused.
    #[test]
    fn tessellate_boundaries_of_a_box() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::ZERO,
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let t = tessellate_boundaries(&k, &b, 5.0).unwrap();
        assert!(t.complete);
        assert_eq!(t.edges.len(), 12);
        assert_eq!(t.vertex_counts, vec![2; 12]);
        assert_eq!(t.points.len(), 24);

        b.edge_mut(t.edges[0]).unwrap().curve = None;
        let t = tessellate_boundaries(&k, &b, 5.0).unwrap();
        assert!(!t.complete);
        assert_eq!(t.vertex_counts.len(), 12);
        assert_eq!(t.vertex_counts[0], 0);
        assert_eq!(t.points.len(), 22);

        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(
                tessellate_boundaries(&k, &b, bad),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }

    const ALL: [BooleanOperation; 11] = [
        BooleanOperation::Unknown,
        BooleanOperation::Union,
        BooleanOperation::Intersection,
        BooleanOperation::Difference,
        BooleanOperation::ExclusiveOr,
        BooleanOperation::Merge,
        BooleanOperation::PartialMerge,
        BooleanOperation::Imprint,
        BooleanOperation::ImprintClassify,
        BooleanOperation::ExtractSeparate,
        BooleanOperation::Slice,
    ];

    #[test]
    fn kernel_operation_mapping() {
        for op in ALL {
            let expect = match op {
                BooleanOperation::Union => Some(0),
                BooleanOperation::Intersection => Some(1),
                BooleanOperation::Difference => Some(2),
                BooleanOperation::Merge => Some(3),
                _ => None,
            };
            assert_eq!(merge_breps_kernel_operation(op), expect, "{op:?}");
        }
    }

    #[test]
    fn extract_separate_is_rejected() {
        let mut k = Kernel::default();
        let e = boolean(
            &mut k,
            Brep::new(),
            Brep::new(),
            BooleanOperation::ExtractSeparate,
        )
        .unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }));
        let e = boolean_with_options(
            &mut k,
            Brep::new(),
            Brep::new(),
            BooleanOperation::ExtractSeparate,
            MergeOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }));
    }

    /// Whether `call` reached the merge engine: it takes a mark (`SmNewMarkAndLock`),
    /// which the API's input validation never does. (On the empty operands of these
    /// tests its outcome is not compared with upstream.)
    fn reaches_merge<T>(k: &mut Kernel, call: impl FnOnce(&mut Kernel) -> Result<T>) -> bool {
        let next = k.context.current_mark(MarkType::NoMark);
        let _ = call(k);
        k.context.current_mark(MarkType::NoMark) != next
    }

    #[test]
    fn valid_operands_reach_the_merge() {
        let mut k = Kernel::default();
        for op in ALL {
            if op == BooleanOperation::ExtractSeparate {
                continue;
            }
            // The merge is built with a computed tolerance; the empty operands are not
            // manifold solids, and NonManifoldBoolean runs merge_p4's ManifoldBoolean on
            // the constructed engine.
            assert!(
                reaches_merge(&mut k, |k| boolean(k, Brep::new(), Brep::new(), op)),
                "{op:?}"
            );
        }
        assert!(reaches_merge(&mut k, |k| boolean_union(
            k,
            Brep::new(),
            Brep::new()
        )));
        assert!(reaches_merge(&mut k, |k| boolean_difference(
            k,
            Brep::new(),
            Brep::new()
        )));
        assert!(reaches_merge(&mut k, |k| boolean_intersection(
            k,
            Brep::new(),
            Brep::new()
        )));
        assert!(reaches_merge(&mut k, |k| boolean_merge(
            k,
            Brep::new(),
            Brep::new()
        )));
    }

    #[test]
    fn merge_breps_rejects_without_consuming() {
        let mut k = Kernel::default();
        for n in 0..2 {
            let mut breps: Vec<Brep> = (0..n).map(|_| Brep::new()).collect();
            let e = merge_breps(&mut k, &mut breps, BooleanOperation::Union).unwrap_err();
            assert!(matches!(e, SolidError::InvalidInput { .. }));
            assert_eq!(breps.len(), n);
        }
        for op in ALL {
            let mut breps: Vec<Brep> = (0..3).map(|_| Brep::new()).collect();
            if merge_breps_kernel_operation(op).is_some() {
                // The merge is constructed and runs.
                assert!(
                    reaches_merge(&mut k, |k| merge_breps(k, &mut breps, op)),
                    "{op:?}"
                );
            } else {
                let e = merge_breps(&mut k, &mut breps, op).unwrap_err();
                assert!(matches!(e, SolidError::InvalidInput { .. }), "{op:?}");
                assert_eq!(breps.len(), 3);
            }
        }
    }

    #[test]
    fn lists_and_trees_reach_the_merge() {
        let mut k = Kernel::default();
        let e = boolean_lists(&mut k, &[Brep::new()], &[], &[Brep::new()], &[], 1).unwrap_err();
        // the list operands are copied (topology.brep_p3) and the merge engine runs
        // (topology.brep_p4 is ported); on empty operands it fails in the engine
        assert!(
            !e.is_unported() && e.operation().starts_with("boolean::merge"),
            "{e:?}"
        );
        let mut breps = vec![Some(Brep::new()), Some(Brep::new())];
        let tree = vec![0, 1, -1];
        // The merge is constructed and runs.
        assert!(reaches_merge(&mut k, |k| boolean_trees(
            k, &mut breps, &tree
        )));
    }
    #[test]
    fn tree_api_preserves_defined_null_outputs_and_failure_slots() {
        let mut k = Kernel::default();
        let mut breps = vec![Some(Brep::new()), Some(Brep::new())];
        boolean_trees(&mut k, &mut breps, &[0, 0]).unwrap();
        assert_eq!(breps.len(), 3);
        assert!(breps.first().unwrap().is_some());
        assert!(breps.get(1).unwrap().is_none());
        assert!(breps.get(2).unwrap().is_some());
        let mut breps = vec![Some(Brep::new()), Some(Brep::new())];
        assert!(boolean_trees(&mut k, &mut breps, &[0, -1]).is_err());
        assert!(breps.first().unwrap().is_none());
        assert!(breps.get(1).unwrap().is_some());
    }

    #[test]
    fn combine_disjoint_breps_preserves_every_entity_attribute() {
        use crate::geom::attribute::{ids, Attribute, AttributeValue, Behavior};
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p1;
        use crate::EntityRef;

        let mut k = Kernel::default();
        let n = 100_u32;
        let mut breps = Vec::new();
        for i in 0..n {
            let mut b = create_box(
                &mut k,
                Point3::new(f64::from(i) * 20.0, 0.0, 0.0),
                10.0,
                10.0,
                10.0,
            )
            .unwrap();
            for (fi, f) in (0_u32..).zip(p1::faces(&b, None).unwrap()) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::with_value(
                        ids::USER_1,
                        Behavior::Copy,
                        AttributeValue::Long(i64::from(i) * 100 + i64::from(fi)),
                    ),
                )
                .unwrap();
            }
            for (ei, e) in (0_u32..).zip(p1::edges(&b, None).unwrap()) {
                b.add_attribute(
                    EntityRef::Edge(e),
                    Attribute::with_value(
                        ids::USER_1,
                        Behavior::Copy,
                        AttributeValue::Long(100_000 + i64::from(i) * 100 + i64::from(ei)),
                    ),
                )
                .unwrap();
            }
            breps.push(b);
        }
        let merged = combine_disjoint_breps(&mut k, breps).unwrap();
        let faces = p1::faces(&merged, None).unwrap();
        let edges = p1::edges(&merged, None).unwrap();
        assert_eq!(faces.len(), (n as usize) * 6);
        assert_eq!(edges.len(), (n as usize) * 12);
        let mut face_tags: Vec<i64> = faces
            .iter()
            .map(|&f| {
                merged
                    .entity_attributes(EntityRef::Face(f))
                    .into_iter()
                    .find(|(_, a)| a.attribute_id() == ids::USER_1)
                    .and_then(|(_, a)| match a.value() {
                        AttributeValue::Long(v) => Some(*v),
                        _ => None,
                    })
                    .expect("missing face attribute")
            })
            .collect();
        face_tags.sort_unstable();
        let expected_faces: Vec<i64> = (0..n)
            .flat_map(|i| (0..6_u32).map(move |fi| i64::from(i) * 100 + i64::from(fi)))
            .collect();
        assert_eq!(face_tags, expected_faces);

        let mut edge_tags: Vec<i64> = edges
            .iter()
            .map(|&e| {
                merged
                    .entity_attributes(EntityRef::Edge(e))
                    .into_iter()
                    .find(|(_, a)| a.attribute_id() == ids::USER_1)
                    .and_then(|(_, a)| match a.value() {
                        AttributeValue::Long(v) => Some(*v),
                        _ => None,
                    })
                    .expect("missing edge attribute")
            })
            .collect();
        edge_tags.sort_unstable();
        let expected_edges: Vec<i64> = (0..n)
            .flat_map(|i| (0..12_u32).map(move |ei| 100_000 + i64::from(i) * 100 + i64::from(ei)))
            .collect();
        assert_eq!(edge_tags, expected_edges);
    }

    #[test]
    fn split_end_joins_single_and_multi_scale_match_exact_pairs() {
        use crate::math::Vec3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::vertex;

        let mut k = Kernel::default();
        // Two boxes touching along the shared edge (x=10, y=10, z in [0,10]):
        // vertices along that edge coincide while living on separate shells.
        let a = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let b = create_box(&mut k, Vec3::new(10.0, 10.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let combined = combine_disjoint_breps(&mut k, vec![a, b]).unwrap();

        // Case 1: Single tolerance scale across all vertices (exercises the 14-cell half grid).
        let single = split_end_joins(&k, &combined, Cracks::Left).unwrap();
        assert_eq!(single.vertices.len(), 2);
        assert_eq!(single.edges.len(), 1);
        for &(keep, drop) in &single.vertices {
            let p = combined.vertex(keep).unwrap().point;
            let q = combined.vertex(drop).unwrap().point;
            assert!((p - q).length() <= 1e-6);
        }

        // Case 2: Perturb one shared vertex slightly across a cell boundary within tol and mix
        // tolerances (zero, tight 1e-6, and coarse 1e-2) so multi-scale grid runs.
        let mut multi_b = combined;
        let v_list = multi_b.vertex_list().to_vec();
        let (keep0, drop0) = single.vertices[0];
        multi_b.vertex_mut(drop0).unwrap().point += Vec3::new(2.0e-7, -2.0e-7, 1.0e-7);
        for (idx, &v) in v_list.iter().enumerate() {
            if v == keep0 || v == drop0 {
                continue;
            }
            if idx % 3 == 0 {
                multi_b.vertex_mut(v).unwrap().tolerance = 1.0e-2;
            } else if idx % 3 == 1 && !single.vertices.iter().any(|&(a, b)| a == v || b == v) {
                multi_b.vertex_mut(v).unwrap().tolerance = 0.0;
            }
        }
        let multi = split_end_joins(&k, &multi_b, Cracks::Left).unwrap();
        assert_eq!(multi.vertices, single.vertices);
        assert_eq!(multi.edges, single.edges);
        // Sanity check: every joined vertex pair still has live incident edges.
        for &(keep, drop) in &multi.vertices {
            assert!(!vertex::edges(&multi_b, keep, None).unwrap().is_empty());
            assert!(!vertex::edges(&multi_b, drop, None).unwrap().is_empty());
        }

        // Case 3: Singleton vertex polls cancellation / fuel once before returning no joins,
        // while an empty B-rep stays poll-free.
        let empty_b = Brep::default();
        let mut one_v_b = Brep::default();
        let _ = one_v_b.add_vertex(Vec3::ZERO);
        let mut k_zero_fuel = Kernel::default();
        k_zero_fuel.set_cancel_token(crate::kernel::CancelToken::with_fuel(0));
        assert!(split_end_joins(&k_zero_fuel, &empty_b, Cracks::Left).is_ok());
        assert!(matches!(
            split_end_joins(&k_zero_fuel, &one_v_b, Cracks::Left),
            Err(SolidError::OutOfFuel { .. })
        ));
    }
}
