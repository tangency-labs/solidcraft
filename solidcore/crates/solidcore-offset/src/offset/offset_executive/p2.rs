//! Solid offset, extended offset, shell ownership and the full public API prefixes.
//!
//! Upstream: `source/SMLib/src/SmOffsetExecutive.cpp` (100–129, 146–359,
//! 379–1053, 1062–1924), `source/SMLib/inc/SmOffsetExecutive.h`,
//! `source/SMLib/src/SmBrep.cpp` (493–537, empty-constructor region metadata),
//! `source/SM_API/src/SmApiBrep.cpp` (2350–2431, 2438–2463).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`offset_brep`] | `SmOffsetExecutive::OffsetBrep` |
//! | [`OffsetExecutive::shell_brep`], [`ShellOutcome`] | both `SmOffsetExecutive::ShellBrep` overloads, including input ownership |
//! | [`OffsetExecutive::do_solid_offset`] | `SmOffsetExecutive::DoSolidOffset` |
//! | [`OffsetExecutive::do_extended_offset`] | `SmOffsetExecutive::DoExtendedOffset` |
//! | `order_edgeuses_by_brep` (private) | `sm_OrderEdgeusesByBrep` |
//! | [`api_shell_brep_full`], [`ShellCopyIdentities`] | `SmApiShellBrepFull` (and its working copy's identities) |
//! | [`api_offset_brep_full`] | `SmApiOffsetBrepFull` |
//! | [`offset_brep_simple`], [`shell_brep_simple`], [`shell_brep_simple_reporting`], [`SimpleShell`], [`local_operation_simple`] | (not upstream) the API calls with their own notification identities |
//! | [`faceuse_offset`] | `SmOffsetGeometryCreation::FaceuseOffset` over the owned B-rep |
//!
//! Deviations: original B-reps and the kernel are explicit arguments, not retained
//! pointers. Options replace scalar flag lists; owned results replace output pointers.
//! A shell outcome returns any separately retained input even on failure; dropping it
//! is the caller's choice. The pure shell API uses existing origin-qualified
//! `FaceKey`/`BrepRef` handles, with caller-unique `BrepId`s, not local face ids alone.
//! Its private working copy is notified under caller-supplied [`ShellCopyIdentities`]
//! (upstream allocates fresh objects in the API context).
//! Static entry points take non-null references/owned values (null is undefined
//! upstream); member null is native 1006, API null/invalid selection is native 1007.
//!
//! Failures (the conversion guide, `docs/failure-codes-and-reproduction.md` §6): each keeps
//! the status upstream's site returned. A link or entity of a B-rep the kernel built, or of
//! the executive's own data, that is not there is an [`OffsetFailure::Defect`] whose `why`
//! says which (p1's reasons where the two files share the link); a missing B-rep, a link
//! of the input body that is not there (a caller can build such a body with `Brep`'s public
//! mutators), a face of the input with no surface, a shell selection naming no face of the
//! body and a shell wall below twice the tolerance are the caller's input; an inset that
//! leaves no cavity, an extended offset's face that collapses, and a trim past the
//! extension are named.
//! Offset/member inputs are mutable so existing queries can populate lazy UV trim
//! geometry in the same arena; this adds no constructive capability or topology copy.
//! Not upstream or the fork (WR-705): the two API entry points run the tolerance update on their result.
//! `sm_OrderEdgeusesByBrep` (void upstream) propagates a dangling-id error from its
//! face and edge-use queries; only a corrupt B-rep reaches it.
//! Source faces use the native owning-list order. Temporary allocation uses the real
//! empty constructor's void infinite region, tolerance, editing flag and caller-reserved
//! result key. No offset geometry is fabricated. Copied faces pass the actual region
//! and caller-owned notification stores to brep p7; mapped edges use p1's common
//! notification-aware builder exactly once, with the already-claimed traversal mark.
//! Face geometry and SSI are obtained through the owned cross-arena face adapter;
//! later topology construction and merge stages retain their explicit boundaries.
//! `DoSolidOffset` marks original edge uses in a set local to its edge loop (the
//! claimed mark is still acquired and released); the vertex caps reuse the last
//! copied shell face's loop points, as upstream's shared `sLoopPoints` array.
//! Continuations after missing calls are documented there, including ignored-status
//! calls. The executive's temporary Boolean scope and mark locks are restored on
//! every `Result` exit. The shell difference delegates native context/error state
//! to the real Boolean adapter; late deferred errors report actual operand ownership,
//! not parity with the native ownership flag.
//! Every entry point carries the source B-rep's own attributes ([`Brep::add_attribute`])
//! through the caller's stores to the returned B-rep (`attributes`).
//! There is no new recursion; all owned loops are bounded by existing arena/relation lengths.
//! Not upstream: the static offset, solid offset and extended offset refuse, before
//! anything is built, an offset distance below the input's B-rep tolerance
//! (`check_resolvable`; HANG-53), and a nonzero approximation tolerance (for the static
//! offset and the API offsets, the source's B-rep tolerance) at or below `SM_EFF_ZERO`,
//! which upstream sets as the offset B-rep's tolerance (WR-749, UB-291, #2393).
//!
//! Not upstream (#24852): a cylindrical inset separated from a planar opening has
//! an edge envelope instead of a mitre. A cylinder of the wall radius about the
//! original straight edge joins its normal rail to the trimmed opening. Perpendicular
//! planar end walls cut that tube in circles; their mitres settle before it is built.
//!
//! Cancellation: the solid, extended and shell paths poll the kernel's cancel token (#2136, #2372) per face, edge use, vertex and stitch pass; the static offset's status collapse passes `Cancelled` through, and the shell and offset APIs return `Cancelled`, not `Ok`, under a fired token.

use std::collections::{BTreeMap, BTreeSet};

use super::attributes;
use super::meeting_index::MeetingIndex;
use super::open_splits::OpenSplits;
use super::p1::{
    EliminatedBand, OffsetExecutive, OffsetOperation, EDGE_NO_VERTEX, NO_NEW_FACE, NO_OFFSET,
    OFFSET_FACE_NO_SURFACE,
};
use super::step_gaps::LoopGaps;
use crate::boolean::merge::p4::{
    BooleanKernels, KernelManifoldIntersector, ManifoldKernelAdapter, ManifoldNotificationKeys,
    ManifoldState,
};
use crate::error::boolean::BooleanFailure;
use crate::error::offset::OffsetFailure;
use crate::error::{
    EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_INVALID_INPUT, SM_ERR_NULL_POINTER,
};
use crate::geom::a_object::BooleanOperation;
use crate::geom::attribute::AttributeStore;
use crate::geom::context::{with_mark_lock, MarkType, ALL_MARKS};
use crate::geom::extent2d::Extent2d;
use crate::geom::object::{FaceKey, NotifyOperation, ObjectRef};
use crate::heal::stitch::p1::{BorrowedStitchEdits, DefaultStitchCallback, Stitch};
use crate::heal::stitch::p2 as stitch;
use crate::heal::stitch::p2::MinGapRequest;
use crate::heal::tolerance_defects::collapse_short_edge_onto_within;
use crate::kernel::{GapClosing, Kernel};
use crate::math::Vec3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::api_queries::{brep_is_closed_manifold, brep_is_manifold_solid, BrepRef};
use crate::query::trim_onto_domain::trim_onto_domain;

use crate::topology::brep::local_operation::{MovedSupport, Moves};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3 as bp3;
use crate::topology::brep::p4::{shrink_geometry, stitch_faces_with_context};
use crate::topology::brep::p7::{make_face_with_curves_with_kernel_context, FaceCurvesInput};
use crate::topology::brep::p9::CurveIdentity;
use crate::topology::brep::validation::{empty_parameters, lost_manifold, standing};
use crate::topology::proto_topology::p1::CopyBrepMap;

/// Not upstream (#26520): the UV trim curves the face `f` holds on the edge uses `keep`
/// accepts (an edge use of the face's upward face use, or the mate whose slot holds its
/// trim), each with the edge use whose slot holds it.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the face's edge uses.
fn face_trims(
    b: &Brep,
    f: FaceId,
    keep: impl Fn(EdgeuseId) -> bool,
) -> Result<Vec<(EdgeuseId, crate::curve::curve::Curve)>> {
    let Some(fu) = crate::topology::face::p2::upward_faceuse(b, f)? else {
        return Ok(Vec::new());
    };
    let mut out: Vec<(EdgeuseId, crate::curve::curve::Curve)> = Vec::new();
    for eu in crate::topology::edgeuse::p1::faceuse_edgeuses(b, fu, false, None)? {
        if let (Some(curve), Some(slot)) = crate::topology::edgeuse::p1::uv_trim_curve(b, eu)? {
            if !(keep(eu) || keep(slot)) {
                continue;
            }
            if !out.iter().any(|(held, _)| *held == slot) {
                out.push((slot, curve.clone()));
            }
        }
    }
    Ok(out)
}

/// Not upstream (#26520): attaches each of `trims` ([`face_trims`]) to its edge use again,
/// raising no tolerance: each was attached, and its edge raised for it, before.
///
/// # Errors
///
/// Those of [`crate::topology::edgeuse::p1::set_uv_trim_curve`].
fn put_trims_back(b: &mut Brep, trims: &[(EdgeuseId, crate::curve::curve::Curve)]) -> Result<()> {
    for (eu, curve) in trims {
        crate::topology::edgeuse::p1::set_uv_trim_curve(
            b,
            *eu,
            crate::topology::edgeuse::p1::UvTrimCurveArg::New(Box::new(curve.clone())),
            0.0,
            true,
            None,
        )?;
    }
    Ok(())
}

/// The already constructed trims that can follow an extended thread cylinder.
/// Keep a trim only when its whole domain lies on the replacement and its lift
/// stays within half the current edge tolerance at the same parameters.
fn thread_cylinder_extension_trims(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    extension: &crate::surface::surface::Surface,
    domain: &Extent2d,
) -> Result<Vec<(EdgeuseId, crate::curve::curve::Curve)>> {
    use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;

    let candidates = face_trims(b, face, |_| true)?;
    let mut trims = Vec::new();
    trims.try_reserve_exact(candidates.len()).map_err(|_| {
        Failure::new(OP_EXTENDED, crate::error::nurbs::NurbsFailure::Memory).into_error()
    })?;
    for (use_id, trim) in candidates {
        let Some(id) = eu::edge(b, use_id)? else {
            continue;
        };
        let edge = b.edge(id)?;
        let Some(space) = edge.curve.as_ref() else {
            continue;
        };
        let tolerance = 0.5 * edge.tolerance;
        if !(tolerance.is_finite() && tolerance > 0.0) {
            continue;
        }
        let span = edge.interval;
        let Some(bounds) = trim.certified_bounding_box(k, &span)? else {
            continue;
        };
        if !Extent2d::from_extent3d(&bounds).is_contained_by(domain, 0.0) {
            continue;
        }
        if trim_same_parameter_gap_bound_within(
            k,
            extension,
            space,
            &trim,
            [span.min(), span.max()],
            tolerance,
            [tolerance, tolerance],
            Some(1),
        )?
        .is_some_and(|bound| bound.is_finite() && bound <= tolerance)
        {
            trims.push((use_id, trim));
        }
    }
    Ok(trims)
}

/// Whether the trims of `face`, on its extended surface, pass its original domain `original` by
/// no more than its coordinates' rounding: put back on the domain they are proved to move, over
/// their whole length, by at most [`ROUNDING_ULPS`] of the largest coordinate at the domain's
/// corners, the smaller of two opposite ones ([`trim_onto_domain`]). `false` where that is not proved, and where no trim passes a side
/// across which the net of `own`, the face's surface before it was extended, is curved.
///
/// Such a trim is on the side: far from the origin the curve is stored no closer. Kept on the
/// extension it would run in the first strip past the side, 1e-5 of the domain wide, whose
/// derivatives are differences of points stored to the same rounding: at 2e5 they are off by 4e-4
/// of their size there, and the body's volume, though right, did not converge at the 1e-8 the
/// applications ask (solidcraft#32235). Across a side where the net is of degree 1 (a plane's, a
/// cylinder's ends) the extension is the same line made longer, with no such strip, and the face
/// stays on it.
///
/// # Errors
///
/// Those of the face's trims, its surface and its net.
fn passes_by_rounding(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    own: &crate::surface::surface::Surface,
    original: &Extent2d,
) -> Result<bool> {
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    let surface = present(
        b.face(face)?.surface.as_ref(),
        OP_EXTENDED,
        OFFSET_FACE_NO_SURFACE,
    )?;
    let (lo, hi) = (
        surface.evaluate_point(k, original.min())?,
        surface.evaluate_point(k, original.max())?,
    );
    let size = |p: crate::math::Point3| p.x.abs().max(p.y.abs()).max(p.z.abs());
    let allowed = ROUNDING_ULPS * f64::EPSILON * size(lo).min(size(hi));
    let mut past = [false; 2];
    for (_, trim) in face_trims(b, face, |_| true)? {
        match trim_onto_domain(k, surface, &trim, original)? {
            Some(onto) if onto.shift <= allowed => {
                past = [past[0] || onto.past[0], past[1] || onto.past[1]];
            }
            _ => return Ok(false),
        }
    }
    Ok((past[0] && own.degree_with_nurb(k, SurfParamType::U)? > 1)
        || (past[1] && own.degree_with_nurb(k, SurfParamType::V)? > 1))
}

/// The rounding [`passes_by_rounding`] allows, in units of the largest coordinate's last place:
/// a point of a rational surface is a quotient of sums of nine or more rounded products, each
/// stored to half a unit, and two such points are compared.
const ROUNDING_ULPS: f64 = 8.0;

/// Recover the trims on a certified thread-end round when the fitted UV
/// curve extends past the original net. A clamped nonrational control
/// polygon lies inside the box. Every changed trim must still meet its
/// 3-D edge within the existing tolerance on the exact round.
fn thread_round_trims_in_domain(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    surface: &crate::surface::surface::Surface,
    domain: &Extent2d,
) -> Result<Option<Vec<(EdgeuseId, crate::curve::curve::Curve)>>> {
    use crate::curve::curve::{Curve, CurveKind};
    use crate::nurbs::b_spline_curve::p2::ControlPointForm;
    use crate::query::curve_surface_gap::trim_image_gap_bound_within;

    let Some(fu) = crate::topology::face::p2::upward_faceuse(b, face)? else {
        return Ok(None);
    };
    let uses = eu::faceuse_edgeuses(b, fu, false, None)?;
    let mut trims = Vec::new();
    for edge_use in uses {
        let (Some(curve), Some(slot)) = eu::uv_trim_curve(b, edge_use)? else {
            return Ok(None);
        };
        if trims.iter().any(|(held, _)| *held == slot) {
            continue;
        }
        let CurveKind::BSpline(base) = curve.kind() else {
            return Ok(None);
        };
        let (points, weights) = base.control_polygon()?;
        if !weights.is_empty() || points.is_empty() {
            return Ok(None);
        }
        let u = domain.u_interval();
        let v = domain.v_interval();
        let mut bounded = base.clone();
        let mut changed = false;
        for (index, point) in points.into_iter().enumerate() {
            if !point.x.is_finite() || !point.y.is_finite() {
                return Ok(None);
            }
            let inside =
                crate::math::Point3::new(u.clamp_value(point.x), v.clamp_value(point.y), point.z);
            if inside != point {
                bounded.set_control_point(ControlPointForm::NonRational, index, inside, 1.0)?;
                changed = true;
            }
        }
        let trim = if changed {
            let Some(id) = eu::edge(b, edge_use)? else {
                return Ok(None);
            };
            let edge = b.edge(id)?;
            let Some(space) = edge.curve.as_ref() else {
                return Ok(None);
            };
            let span = crate::topology::edge::interval(b, id)?;
            let tolerance = 0.5 * edge.tolerance.min(b.tolerance());
            let trim = Curve::from(bounded);
            if !trim_image_gap_bound_within(
                k,
                surface,
                space,
                &trim,
                [span.min(), span.max()],
                0.0,
                [tolerance, tolerance],
                Some(1024),
            )?
            .is_some_and(|gap| gap <= tolerance)
            {
                return Ok(None);
            }
            trim
        } else {
            curve.clone()
        };
        trims.push((slot, trim));
    }
    Ok((!trims.is_empty()).then_some(trims))
}

#[cfg(test)]
use crate::geom::attribute::ObjectKey;
use crate::offset::offset_faces::SharpInside;
use crate::offset::offset_geometry_creation::{is_faces_apart, make_edges_on_analytics_exact};
use crate::offset::screw_reach;
use crate::offset::shell_seams::SeamReport;
use crate::sweep::topology_sweep::store::SweepIdentities;
use crate::topology::edge::{NotificationStores, NotifyState};
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::p2 as face;
use crate::topology::topology::Topology;
use crate::topology::{
    Brep, BrepId, EdgeId, EdgeuseId, FaceId, FaceuseId, RegionId, ShellId, VertexId,
};

const OP_OFFSET: &str = "offset::offset_executive::p2::offset_brep";
const OP_SHELL: &str = "offset::offset_executive::p2::shell_brep";
const OP_SOLID: &str = "offset::offset_executive::p2::do_solid_offset";
const OP_EXTENDED: &str = "offset::offset_executive::p2::do_extended_offset";
const OP_API_SHELL: &str = "offset::offset_executive::p2::api_shell_brep_full";
const OP_API_OFFSET: &str = "offset::offset_executive::p2::api_offset_brep_full";
const OP_TRIM_BOX: &str = "offset::offset_executive::p2::own_trim_box";

/// Caller-owned notification capability for an offset operation.
///
/// Source and result identities must be disjoint, even when their arena-local ids
/// coincide. Register existing source/result topology records under these keys;
/// constructors register newly created topology in the same stores. Reserve
/// `result_brep` before calling: it is assigned to the temporary before construction.
/// The context always comes from the supplied `Kernel`, never from a substitute.
pub struct OffsetNotifications<'a> {
    /// Actual topology metadata, shared by source and result notifications.
    pub records: &'a mut crate::topology::topology::NotifyRecords,
    /// Actual attributes associated with those object identities.
    pub attributes: &'a mut AttributeStore,
    /// Object identities in the source arena.
    pub original_key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
    /// Disjoint object identities in the result arena, including newly made entities.
    pub result_key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
    /// Identities of source edge curves (the second argument is the curve type).
    /// Shell Booleans may split edges in either operand, not only the offset.
    pub original_curve_ref: &'a dyn Fn(EdgeId, i64) -> ObjectRef,
    /// Identities of result edge curves (the second argument is the curve type).
    pub result_curve_ref: &'a dyn Fn(EdgeId, i64) -> ObjectRef,
    /// Reserved region source-list handles for Boolean propagation. The first
    /// argument selects the result arena (`true`) or original arena (`false`);
    /// the returned pair identifies primary-source and other-source lists.
    /// Handles have type code zero and distinct keys disjoint from every object
    /// and other list handle in the shared stores. See `ManifoldNotificationKeys`.
    pub boolean_source_lists: &'a dyn Fn(bool, RegionId) -> [ObjectRef; 2],
    /// Reserved, caller-owned identity of the result B-rep.
    pub result_brep: ObjectRef,
    /// Identities of the B-reps the merging `PiecewiseMerge` creates (its merge
    /// B-rep, which becomes the result, and `SmMerge`'s stand-alone face B-reps), by
    /// the handles they receive in that merge's `SweepStore`: handle 0 is the offset
    /// temporary (which keeps the result identities above and is not asked for), each
    /// new B-rep takes the next handle. They must be disjoint from every other
    /// identity in the shared stores. `None` refuses a merging `PiecewiseMerge`.
    pub merge_identities: Option<&'a dyn SweepIdentities>,
}

impl core::fmt::Debug for OffsetNotifications<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OffsetNotifications")
            .field("result_brep", &self.result_brep)
            .finish_non_exhaustive()
    }
}

/// A planar opening whose neighbouring cylinder's inset has left its plane.
/// The straight edge generates the missing envelope, a tube of the wall radius.
struct OpeningTube {
    edge: EdgeId,
    open_use: EdgeuseId,
    wall: FaceId,
    wall_direction: Vec3,
    origin: Vec3,
    axis: Vec3,
    into_open: Vec3,
}

/// Signed distance and independent convex/concave offset choices.
///
/// The all-zero default matches the executive's false flags; these arguments have
/// no defaults on the upstream static functions. Negative zero is not an inset.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OffsetOptions {
    /// `dOffsetDistance`: negative for an inset; the creator receives its absolute value.
    pub distance: f64,
    /// `bDoExtendedOffset`: extend/intersect convex offsets instead of rounding them.
    pub extend_convex_edges: bool,
    /// `bDoSelfInt`: merge and trim concave self-intersections instead of stitching.
    pub merge_results: bool,
}

/// Shell options, including whether to join sheet boundaries to their offsets.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShellOptions {
    /// Distance and convex/concave offset flags, forwarded without modification.
    pub offset: OffsetOptions,
    /// `bCreateOffsetSolid`: construct ruled side walls at lamina edges.
    pub create_offset_solid: bool,
    /// Opt-in (default `false`, SMLib's behaviour): when a sheet is thickened
    /// (`create_offset_solid` on a non-manifold input), consecutive side walls that lie
    /// on one plane come back as one face, as the SolidCraft fork does
    /// (tangency-labs/solidcore#978): the edges between two walls are removed after the
    /// stitch (every planar wall goes onto an exact plane whatever this says, WR-564).
    /// The sheet's own splits and their offsets stay.
    pub merge_sheet_side_walls: bool,
}

/// Options for the direct solid-offset member, not for the static entry points.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SolidOffsetOptions {
    /// `bSkipStitchMerge` (default false). Extended dispatch ignores this flag upstream.
    pub skip_stitch_merge: bool,
}

/// Owned shell result and the input allocation, if native code would retain it.
///
/// `retained_input` is present on failures before consumption and on the successful
/// non-manifold/no-side-walls return. It is absent if the input was consumed or
/// returned as the result: the same B-rep is never represented by two owned values.
/// In particular a positive shell Boolean can consume the input before a late
/// deferred cache/transform error; its actual operand slot controls this report.
/// The real manifold query and strict radius guard run before offset construction.
#[derive(Debug)]
pub struct ShellOutcome {
    /// Native shell status and, on success, its owned B-rep.
    pub result: Result<Brep>,
    /// Input still owned separately by the caller, including on early errors.
    pub retained_input: Option<Brep>,
    /// The outer rounds whose inside corner the result has sharp for want of a round big enough
    /// to build (not upstream, solidcraft#30027); none with an error.
    pub sharp_inside: Vec<SharpInside>,
}

impl ShellOutcome {
    /// Whether the caller no longer owns the input separately.
    ///
    /// On native-comparable exits this matches `rbInputOwnershipTransferred`.
    /// A deferred exit reports the actual retained Rust allocation, not parity
    /// with a native flag: native code would continue through the missing callee.
    pub const fn input_ownership_transferred(&self) -> bool {
        self.retained_input.is_none()
    }
}

/// Not upstream (WR-545; the fork's tangency-labs/smlib@cd85d34): the last step of
/// `ShellBrep`, `SmOffsetGeometryCreation::MakeEdgesOnAnalyticsExact(crContext,
/// rpShellBrep)`, on the shell's result under its notification identities. An edge whose
/// exact curve cannot be found or checked keeps its marched curve; any other error of the
/// pass (a missing callee, a cancellation, a failed topology read or evaluation, a failure
/// changing the body) drops the shell with its cause.
fn make_shell_edges_exact(
    kernel: &mut Kernel,
    shell: &mut Brep,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let mut stores = NotificationStores {
        records: &mut *notifications.records,
        attributes: &mut *notifications.attributes,
        key_of: notifications.result_key_of,
    };
    make_edges_on_analytics_exact(kernel, shell, &mut stores)
}

/// Not upstream (solidcraft#35926): each vertex of `b` with its tolerance.
fn vertex_balls(b: &Brep) -> Result<Vec<(crate::math::Point3, f64)>> {
    bp1::vertices(b, None)?
        .into_iter()
        .map(|v| b.vertex(v).map(|r| (r.point, r.tolerance)))
        .collect()
}

/// Not upstream (solidcraft#35926): the vertices of `result`, just merged, that the merge
/// made: no vertex of the offset before it (`before`, each with its tolerance) lies within
/// the two vertices' tolerances of one.
fn vertices_made(result: &Brep, before: &[(crate::math::Point3, f64)]) -> Result<Vec<VertexId>> {
    let mut made = Vec::new();
    for (v, (point, tolerance)) in bp1::vertices(result, None)?
        .into_iter()
        .zip(vertex_balls(result)?)
    {
        if !before
            .iter()
            .any(|&(q, t)| point.distance(q) <= tolerance + t)
        {
            made.push(v);
        }
    }
    Ok(made)
}

/// Not upstream (solidcraft#35926): joins away, in a shell's cavity `result` once its merged
/// faces are stitched, each vertex of `made` (made by the merge, [`vertices_made`]) left only
/// splitting one curve. Where the merge finds two copies of one arc (a wall's section by a
/// step wall, built once on each face) coincident only away from their common end, it splits
/// both at a vertex a few microns from that end (2.4 µm on a quarter ring rounded on its open
/// end, with a wall of 0.5); the stitch sews the copies' pieces and leaves the vertex on the
/// edge between the two faces, marking nothing. Beside a tangent edge of the input the shell's
/// difference takes it for a crossing and imprints a closed edge there, leaving the round with
/// no area. The images of the offset's own vertices (an input's rim split among them) are no
/// vertices the merge made, and all stay. A vertex goes only where the kernel finds it a join
/// of nothing between two pieces of one curve
/// ([`crate::topology::vertex::is_topological_vertex_between_curves`]: exactly two edges,
/// leaving it in one direction, on no pole or seam) and joining them grows no tolerance
/// ([`crate::topology::brep::p5::remove_topological_joins_between_curves`], which leaves the
/// body as it was otherwise), one vertex at a time.
fn join_merge_splits(kernel: &mut Kernel, result: &mut Brep, made: &[VertexId]) -> Result<()> {
    let live: BTreeSet<VertexId> = bp1::vertices(result, None)?.into_iter().collect();
    let mut splits = Vec::new();
    for &v in made {
        if live.contains(&v)
            && crate::topology::vertex::is_topological_vertex_between_curves(kernel, result, v)?
        {
            splits.push(v);
        }
    }
    if splits.is_empty() {
        return Ok(());
    }
    for v in splits {
        crate::topology::brep::p5::remove_topological_joins_between_curves(kernel, result, &[v])?;
    }
    result.refresh_cached_topology();
    Ok(())
}

/// Not upstream (solidcraft#31383): squeezes the edges of a shell that are shorter than their
/// own tolerance into one of their vertices, before [`make_shell_edges_exact`]. The offset's
/// faces are cut along marched intersections, each within the approximation tolerance of the
/// exact one. Where two of those curves meet at a small angle `a` (the corner of two block
/// sides and a ball, near the wall at which the sides first meet), their crossing is known
/// along them only to that tolerance over `a`, and the offset finds it twice, with an edge
/// between the two points that the body check refuses. The two points are one place where they
/// lie within the edge's tolerance of each other, or where the tolerances of the two vertices
/// reach each other: an edge with exact trims has a tolerance that says how well they fit, not
/// how well its ends are known, and can be tighter than it is short. Only an edge certified to
/// lie that near the vertex that stays, with the edges of the other certified ending there, goes
/// ([`collapse_short_edge_onto_within`]); any other stays as it is, for the check to judge.
///
/// `own` are the ends of the part's own edges ([`ends_of_edges`]). Where an import states its
/// points coarsely, the tolerances at a hairline step or chamfer can reach each other too, but the
/// offset made none of its corners twice: an edge of the part goes only where it is shorter than
/// its own tolerance.
fn collapse_short_shell_edges(
    kernel: &mut Kernel,
    shell: &mut Brep,
    own: &[[Vec3; 2]],
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let editing = shell.editing_enabled();
    shell.set_editing_enabled(true);
    let key_of = notifications.result_key_of;
    let (records, attributes) = (&mut *notifications.records, &mut *notifications.attributes);
    let collapsed = crate::geom::context::Context::with_notification_context(
        kernel,
        |kernel, context| -> Result<()> {
            let mut env = crate::topology::edge::NotifyEnv {
                records,
                attributes,
                context: Some(context),
                key_of,
            };
            for e in bp1::edges(shell, None)? {
                // an earlier squeeze may have taken the edge
                if shell.edge(e).is_err() {
                    continue;
                }
                let (Some(v), Some(w)) = crate::topology::edge::start_end_vertices(shell, e)?
                else {
                    continue;
                };
                let (from, to) = (shell.vertex(v)?.point, shell.vertex(w)?.point);
                let apart = from.distance(to);
                let mut reach = crate::topology::edge::tolerance(shell, e)?;
                let both = vertices_reach(shell, v, w)?;
                // (the cavity is a wall away from the part's own edges)
                let is_own = |[a, b]: &[Vec3; 2]| {
                    a.distance(from).max(b.distance(to)) <= both
                        || a.distance(to).max(b.distance(from)) <= both
                };
                if apart > reach && apart <= both && !own.iter().any(is_own) {
                    reach = both;
                }
                if v == w || apart > reach {
                    continue;
                }
                for survivor in [v, w] {
                    if collapse_short_edge_onto_within(kernel, shell, &mut env, e, survivor, reach)?
                        .is_ok()
                    {
                        break;
                    }
                }
            }
            Ok(())
        },
    );
    shell.set_editing_enabled(editing);
    collapsed?
}

/// How far apart the tolerances of two vertices let them be one place.
fn vertices_reach(b: &Brep, v: VertexId, w: VertexId) -> Result<f64> {
    Ok(crate::topology::vertex::tolerance(b, v)? + crate::topology::vertex::tolerance(b, w)?)
}

/// The points of the two vertices of each of `b`'s edges.
fn ends_of_edges(b: &Brep) -> Result<Vec<[Vec3; 2]>> {
    let mut ends = Vec::new();
    for e in bp1::edges(b, None)? {
        if let (Some(v), Some(w)) = crate::topology::edge::start_end_vertices(b, e)? {
            ends.push([b.vertex(v)?.point, b.vertex(w)?.point]);
        }
    }
    Ok(ends)
}

/// Not upstream (#2350): refuses the offset surface `offset` of `face` with
/// [`OffsetFailure::Collapses`] where it is proved to collapse
/// ([`crate::offset::construction::sheets::proved_singular`] over the face's parameter box,
/// at the original B-rep's tolerance): the distance reaches a radius of curvature of the face
/// (a round offset by its radius), so the offset is a line there, neither a face nor inside
/// out, and building on lifts the faces beside it across it and grows their tolerances into
/// an unsound body. Then (WR-718, #2350 S1) refuses it when it folds on that box
/// ([`crate::offset::construction::sheets::certify_regular`]), naming the largest wall that
/// works. Both rest on one search for the face's least radius on the displaced side
/// ([`crate::offset::construction::sheets::least_wall`]), made once. A base that is no NURB
/// has nothing to prove.
///
/// A pass is proved once per face content, base, distance and resolution (check-once): it is
/// kept in the kernel's certificates ([`crate::geom::certificates::Proof::OffsetFold`]), so the
/// certified build of a shell the body check refused reads it instead of searching the face
/// again. A refusal is not kept: it is proved again, with its report.
fn refuse_singular_or_folding_offset(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    offset: &crate::surface::offset_surface::OffsetSurface,
    operation: &'static str,
) -> Result<()> {
    use crate::geom::certificates::{proved_once, Proof, Rigor};
    use crate::query::face::key_of_face;
    let distance = offset.offset_distance();
    let resolution = original.tolerance();
    let key = key_of_face(
        kernel,
        Proof::OffsetFold,
        original,
        face,
        offset.base_surface(),
        &[distance, resolution],
    );
    // the test reads the face, its base and the two numbers, and no setting of the kernel's but
    // its tolerances and fixes (in the key), so a pass is proved whatever "Certify geometry" says
    proved_once(kernel, key, Rigor::Proved, || {
        prove_offset_neither_collapses_nor_folds(kernel, original, face, offset, operation)
            .map(|()| 1.0)
    })
    .map(|_| ())
}

/// [`refuse_singular_or_folding_offset`]'s proof, run where no pass is kept.
fn prove_offset_neither_collapses_nor_folds(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    offset: &crate::surface::offset_surface::OffsetSurface,
    operation: &'static str,
) -> Result<()> {
    use crate::offset::construction::sheets::{
        check_reach, least_wall_at, singular_at, Regularity,
    };
    let Some(nurb) = crate::topology::brep::p3::with_nurb(kernel, offset.base_surface())? else {
        return Ok(());
    };
    let Some(base) = nurb.gw_nurb() else {
        return Ok(());
    };
    let domain = crate::topology::face::p2::uv_domain(original, face)?;
    let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
    let distance = offset.offset_distance();
    let resolution = original.tolerance();
    check_reach(distance, resolution)?;
    let least = least_wall_at(kernel, base, distance, Some(uv_box))?;
    if let Some(singular) = least.and_then(|least| singular_at(least.radius, distance, resolution))
    {
        if singular.collapses {
            return Err(Failure::new(
                operation,
                OffsetFailure::Collapses {
                    face,
                    distance,
                    radius: singular.radius,
                },
            )
            .into_error());
        }
    }
    match face_regularity(kernel, original, face, base, distance, uv_box, least)? {
        Regularity::Regular => Ok(()),
        Regularity::Folds { largest, at } => Err(Failure::new(
            operation,
            OffsetFailure::Folds {
                face,
                distance,
                largest,
                at,
            },
        )
        .into_error()),
        Regularity::NotCertified => Err(Failure::new(
            operation,
            OffsetFailure::NotCertified { face, distance },
        )
        .into_error()),
    }
}

/// The fold test of [`refuse_singular_or_folding_offset`] for `face`, whose base `base` is
/// offset by `distance` over `uv_box`: over the face's own part of its parameter box
/// (#20961), sized on the face; over the whole box, knowing its least radius `least`, where
/// its trims cannot be bounded.
fn face_regularity(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    base: &crate::nurbs::srf_basic::Surface,
    distance: f64,
    uv_box: [f64; 4],
    least: Option<crate::offset::construction::sheets::LeastWall>,
) -> Result<crate::offset::construction::sheets::Regularity> {
    use crate::offset::construction::sheets::{
        certify_regular_knowing, certify_regular_on, fold_at_least_wall, FaceRegion,
    };
    let trimmed = TrimmedFace::of(kernel, original, face, uv_box)?;
    let region = trimmed.as_ref().map(|t| t as &dyn FaceRegion);
    // the box's least radius, where its point is the face's own and the offset is proved to fold
    // there, is the whole answer: neither the forms nor a second search for the radius
    if let Some(folds) = least.and_then(|least| fold_at_least_wall(base, distance, region, least)) {
        return Ok(folds);
    }
    match region {
        Some(region) => certify_regular_on(kernel, base, distance, Some(uv_box), region, None),
        None => certify_regular_knowing(kernel, base, distance, Some(uv_box), least),
    }
}

/// Not upstream (#36794): whether the offset of `face` by an executive's `distance` (negative
/// inwards) is a sheet proved to fold at the point where the face curves tightest on that side.
/// Such an offset is refused ([`refuse_singular_or_folding_offset`]), so a net fitted to it is work
/// thrown away. A face that gets no sheet (a round thinner than the wall, which closes and is mated
/// across) is `false`: its body is still built. `false` says nothing more.
///
/// # Errors
///
/// A cancel or an empty fuel tank. A face that cannot be tested here is `false`.
pub(super) fn offset_proved_to_fold(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    distance: f64,
    extended: bool,
) -> Result<bool> {
    use crate::offset::construction::sheets::{fold_at_least_wall, least_wall_at, FaceRegion};
    let test = || -> Result<bool> {
        let creator = crate::offset::offset_geometry_creation::OffsetGeometryCreation::new(
            distance.abs(),
            original.tolerance(),
        );
        let faceuse = select_offset_faceuse(original, face, extended, distance < 0.0, OP_EXTENDED)?;
        let (surface, _) = super::face::build(kernel, &creator, original, faceuse, true)?;
        let Some(crate::surface::surface::SurfaceKind::OffsetSurface(offset)) =
            surface.as_ref().map(crate::surface::surface::Surface::kind)
        else {
            return Ok(false);
        };
        let Some(nurb) = crate::topology::brep::p3::with_nurb(kernel, offset.base_surface())?
        else {
            return Ok(false);
        };
        let Some(base) = nurb.gw_nurb() else {
            return Ok(false);
        };
        let signed = offset.offset_distance();
        let domain = crate::topology::face::p2::uv_domain(original, face)?;
        let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
        let Some(least) = least_wall_at(kernel, base, signed, Some(uv_box))?
            .filter(|least| least.radius < signed.abs())
        else {
            return Ok(false);
        };
        // as [`face_regularity`] takes it: the whole box where the trims cannot be bounded
        let trimmed = TrimmedFace::of(kernel, original, face, uv_box)?;
        let region = trimmed.as_ref().map(|t| t as &dyn FaceRegion);
        Ok(fold_at_least_wall(base, signed, region, least).is_some())
    };
    match test() {
        Err(e) if e.is_cancelled() || e.is_out_of_fuel() => Err(e),
        tested => Ok(tested.unwrap_or(false)),
    }
}

/// Not upstream (solidcraft#36479): whether the inset by `wall` (> 0) of face `face` of the
/// solid `original`, refused as [`OffsetFailure::NotCertified`], folds: the fold test of
/// [`refuse_singular_or_folding_offset`] on the same offset, its search run to its whole budget
/// ([`crate::offset::construction::sheets::certify_regular_in_full`]). `false` where it still
/// names no fold.
///
/// # Errors
///
/// Those of [`inset_surface`] and of the search.
pub(crate) fn inset_face_folds(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    wall: f64,
) -> Result<bool> {
    use crate::offset::construction::sheets::{certify_regular_in_full, Regularity};
    let Some(surface) = inset_surface(kernel, original, face, wall, original.tolerance())? else {
        return Ok(false);
    };
    let crate::surface::surface::SurfaceKind::OffsetSurface(offset) = surface.kind() else {
        return Ok(false);
    };
    let Some(nurb) = crate::topology::brep::p3::with_nurb(kernel, offset.base_surface())? else {
        return Ok(false);
    };
    let Some(base) = nurb.gw_nurb() else {
        return Ok(false);
    };
    let domain = crate::topology::face::p2::uv_domain(original, face)?;
    let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
    let distance = offset.offset_distance();
    let region = TrimmedFace::of(kernel, original, face, uv_box)?;
    let region = region.as_ref().map(|r| r as _);
    let found = certify_regular_in_full(kernel, base, distance, Some(uv_box), region)?;
    Ok(matches!(found, Regularity::Folds { .. }))
}

/// Not upstream (#42739): refuses the offset of `face`, through its use `faceuse`, by the
/// unsigned `distance` within `approx_tol_3d` (the distance signed and the tolerance as
/// [`crate::offset::offset_geometry_creation::OffsetGeometryCreation`] offsets the face's
/// surface), where the face is a surface of revolution whose offset generator keeps a stretch
/// past the axis ([`SurfOfRevolution::offset_past_axis`]) inside the face's own stretch of the
/// generator: the offset face would pass through the axis, a surface of revolution with a
/// negative radius. The face's own stretch is the generator's span of the boxes holding its
/// loops' trims ([`crate::query::r#loop::trim_boxes`]), or the whole surface where they cannot
/// be bounded. A face trimmed clear of that stretch is offset as before, and so is any face
/// whose generator the offset cuts at the axis (an apex, a pole, a profile from the axis to the
/// axis). The refusal is [`OffsetFailure::Folds`], naming the least radius of curvature on the
/// displaced side over the face's own box
/// ([`crate::offset::construction::sheets::least_wall_at`], sampled) as the largest wall that
/// works; [`OffsetFailure::NotCertified`] where that search names none under the distance.
/// The test is [`offset_past_axis_fold`]'s.
///
/// [`SurfOfRevolution::offset_past_axis`]: crate::surface::surf_of_revolution::SurfOfRevolution::offset_past_axis
///
/// # Errors
///
/// The refusal; those of the offset generator, the face's trims and the parameter conversion.
pub(crate) fn refuse_offset_past_axis(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    faceuse: FaceuseId,
    distance: f64,
    approx_tol_3d: f64,
    operation: &'static str,
) -> Result<()> {
    let Some((signed, fold)) =
        offset_past_axis_fold(kernel, original, face, faceuse, distance, approx_tol_3d)?
    else {
        return Ok(());
    };
    let reason = match fold {
        Some((largest, at)) => OffsetFailure::Folds {
            face,
            distance: signed,
            largest,
            at,
        },
        None => OffsetFailure::NotCertified {
            face,
            distance: signed,
        },
    };
    Err(Failure::new(operation, reason).into_error())
}

/// Not upstream (#42739): the box, in the NURBS parameters of `face` of `brep`, of the boxes
/// holding its loops' trims ([`crate::query::r#loop::trim_boxes`], each at most a 512th of the
/// surface domain's narrower side across), and that domain; the box is the whole domain where a
/// loop's trims cannot be bounded or the box is not finite. A coordinate's extremes over the
/// trimmed region lie on its boundary, so the box holds the whole region.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] where the face's domain is not finite, or a side of it runs
/// backwards; those of the face's domain, loops and trims.
fn own_trim_box(kernel: &Kernel, brep: &Brep, face: FaceId) -> Result<([f64; 4], [f64; 4])> {
    let domain = crate::topology::face::p2::uv_domain(brep, face)?;
    let whole = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
    if !(whole.iter().all(|x| x.is_finite()) && whole[0] <= whole[1] && whole[2] <= whole[3]) {
        return Err(SolidError::invalid_input(
            OP_TRIM_BOX,
            "the face's parameter domain is not finite and ordered",
        ));
    }
    // the boxes at most a 512th of the box's narrower side across, so that each is that close
    // to the trims in either parameter
    let size = (whole[1] - whole[0]).abs().min((whole[3] - whole[2]).abs());
    let mut own = [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut bounded = size.is_finite() && size > 0.0;
    if bounded {
        for l in crate::topology::face::p2::loops(brep, face, false, None)? {
            match crate::query::r#loop::trim_boxes(kernel, brep, l, size / 512.0)? {
                Some(boxes) => {
                    for [u0, u1, v0, v1] in boxes {
                        own = [
                            own[0].min(u0),
                            own[1].max(u1),
                            own[2].min(v0),
                            own[3].max(v1),
                        ];
                    }
                }
                None => bounded = false,
            }
        }
    }
    if !bounded || !own.iter().all(|x| x.is_finite()) {
        own = whole;
    }
    Ok((own, whole))
}

/// `own` clamped to `whole` (boxes as [`own_trim_box`] gives them, which refuses a `whole` that
/// is not finite and ordered): for such a `whole` the same as `f64::clamp`, without its panic.
fn clamp_box(own: [f64; 4], whole: [f64; 4]) -> [f64; 4] {
    [
        own[0].max(whole[0]).min(whole[1]),
        own[1].max(whole[0]).min(whole[1]),
        own[2].max(whole[2]).min(whole[3]),
        own[3].max(whole[2]).min(whole[3]),
    ]
}

/// Not upstream (#42739): the stretch of `rev`'s generator, in its STEP parameters (the
/// surface's STEP V), that the box `own` in the surface's NURBS parameters spans: its corners,
/// clamped to `whole`, converted ([`SurfOfRevolution::convert_uv_from_nurbs_to_step`]).
///
/// [`SurfOfRevolution::convert_uv_from_nurbs_to_step`]: crate::surface::surf_of_revolution::SurfOfRevolution::convert_uv_from_nurbs_to_step
///
/// # Errors
///
/// Those of the conversion.
fn generator_stretch(
    kernel: &Kernel,
    rev: &crate::surface::surf_of_revolution::SurfOfRevolution,
    own: [f64; 4],
    whole: [f64; 4],
) -> Result<(f64, f64)> {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let [u0, u1, v0, v1] = clamp_box(own, whole);
    for (u, v) in [(u0, v0), (u0, v1), (u1, v0), (u1, v1)] {
        let step = rev.convert_uv_from_nurbs_to_step(kernel, crate::math::Point2::new(u, v))?;
        lo = lo.min(step.y);
        hi = hi.max(step.y);
    }
    Ok((lo, hi))
}

/// Not upstream (#42739): refuses the offset where a revolved face's offset, as the offsets of
/// the faces around it have trimmed it, keeps a stretch of its generator past the axis: the
/// offset face would pass through the axis, a surface of revolution with a negative radius.
/// `built` is the merged offset ([`OffsetExecutive::piecewise_merge`]): only the merge trims
/// each offset face by its neighbours, before it the faces' loops still run over their whole
/// offset surfaces. `offsets` holds each face of `original` with its use and the faces of
/// `built` that offset it ([`OffsetExecutive::refuse_kept_past_axis_of_result`] ties them);
/// `distance` is unsigned, signed here by each use's orientation as the face's surface was
/// offset; `approx_tol_3d` is the tolerance it was offset within.
///
/// The decision is read on each merged face: the stretches of its own surface's generator
/// behind the axis from the generator of the face it offsets
/// ([`SurfOfRevolution::generator_behind_axis`], on the generator the face carries, not on a
/// second offset of the source), against the stretch of that generator its trimmed loops span
/// ([`own_trim_box`], [`generator_stretch`]), both in the generator's STEP parameters. Before
/// merging, the merge trims each surface to its face's domain (`shrink_geometry`): the
/// generator a merged face carries is the offset generator cut to the face's own stretch, the
/// same curve over less of it, so the stretches behind the axis are read within that stretch
/// and may start at its end. A face whose whole stretch lies behind the axis has such a
/// stretch with no crossing of the axis in it, and is refused as well. A face trimmed clear of
/// every such stretch is offset; a face whose trims cannot be bounded spans its whole surface,
/// so it is refused whenever its surface has such a stretch.
///
/// A merged face whose surface is no revolution has no generator to read its kept stretch on:
/// the extension before the merge ([`OffsetExecutive::extend_result_faces_prefix`]) carries an
/// offset revolution on past the face as a B-spline, which the merge may leave so. Nor has a
/// revolution the merge recognised about another axis, or from another half plane, than the
/// source's ([`SurfOfRevolution::sweeps_as`]): its generator's sides are not the source's. Its
/// source is then refused as not certified where the source's own offset generator (as
/// [`SurfOfRevolution::create_offset_surface`] makes it of a planar generator) keeps a stretch
/// behind the axis anywhere on its domain, and passed where it keeps none; as before, the
/// extension past the generator's own domain is not examined. A source whose generator is not
/// planar is offset as an offset surface, whose fold [`refuse_singular_or_folding_offset`]
/// decides before the extension.
///
/// The refusal is [`OffsetFailure::Folds`] for the face naming the least wall: over the
/// stretches kept past the axis, mapped back onto each source face
/// ([`SurfOfRevolution::stretch_under_offset`], which only names the place), the least radius
/// of curvature on the displaced side ([`crate::offset::construction::sheets::least_wall_at`],
/// sampled) and its point. What that wall means, and no more: a wall of it or more passes the
/// axis at the point named, which the trim keeps at the wall asked for. The neighbours' trim
/// moves with the wall, so a thinner wall can still be refused at another point; it is not a
/// wall under which the offset builds. [`OffsetFailure::NotCertified`] where the search names
/// no wall under the distance, or the kept stretch is not read.
///
/// [`SurfOfRevolution::generator_behind_axis`]: crate::surface::surf_of_revolution::SurfOfRevolution::generator_behind_axis
/// [`SurfOfRevolution::create_offset_surface`]: crate::surface::surf_of_revolution::SurfOfRevolution::create_offset_surface
/// [`SurfOfRevolution::stretch_under_offset`]: crate::surface::surf_of_revolution::SurfOfRevolution::stretch_under_offset
/// [`SurfOfRevolution::sweeps_as`]: crate::surface::surf_of_revolution::SurfOfRevolution::sweeps_as
///
/// # Errors
///
/// The refusal; those of the surfaces' generators, the faces' trims, the parameter conversions
/// and the wall search.
pub(crate) fn refuse_kept_past_axis(
    kernel: &Kernel,
    original: &Brep,
    built: &Brep,
    offsets: &[(FaceId, FaceuseId, Vec<FaceId>)],
    distance: f64,
    approx_tol_3d: f64,
    operation: &'static str,
) -> Result<()> {
    // the face refused, its signed distance and fold; the least wall named wins, the first of
    // equals kept, and a named wall over none
    let mut refused: Option<(FaceId, f64, FaceFold)> = None;
    for (face, faceuse, made) in offsets {
        kernel.check_cancelled(operation)?;
        let Some((signed, fold)) = kept_past_axis_fold(
            kernel,
            original,
            built,
            *face,
            *faceuse,
            made,
            distance,
            approx_tol_3d,
        )?
        else {
            continue;
        };
        let better = match (&refused, &fold) {
            (None, _) | (Some((_, _, None)), Some(_)) => true,
            (Some((_, _, Some((least, _)))), Some((wall, _))) => wall < least,
            _ => false,
        };
        if better {
            refused = Some((*face, signed, fold));
        }
    }
    let Some((face, signed, fold)) = refused else {
        return Ok(());
    };
    let reason = match fold {
        Some((largest, at)) => OffsetFailure::Folds {
            face,
            distance: signed,
            largest,
            at,
        },
        None => OffsetFailure::NotCertified {
            face,
            distance: signed,
        },
    };
    Err(Failure::new(operation, reason).into_error())
}

/// What [`refuse_kept_past_axis`] finds of `face` of `original`, through its use `faceuse`,
/// whose offset faces in `built` are `made`: `None` where none keeps a stretch past the axis,
/// and, where the kept stretch of one is not read (its surface is no revolution, or does not
/// sweep as the source's), the source's offset generator keeps none;
/// else the signed distance and the fold, the least wall over the source's stretches under
/// the kept ones and its point, or `None` for a wall the search does not name or not read.
///
/// # Errors
///
/// Those of [`refuse_kept_past_axis`].
#[allow(clippy::too_many_arguments)]
fn kept_past_axis_fold(
    kernel: &Kernel,
    original: &Brep,
    built: &Brep,
    face: FaceId,
    faceuse: FaceuseId,
    made: &[FaceId],
    distance: f64,
    approx_tol_3d: f64,
) -> Result<Option<(f64, FaceFold)>> {
    use crate::offset::construction::sheets::least_wall_at;
    use crate::surface::surface::SurfaceKind;
    let Some(surface) = original.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::SurfOfRevolution(rev) = surface.kind() else {
        return Ok(None);
    };
    let toward = rev.generatrix_direction(kernel)?;
    let sense = if eu::faceuse_orientation(original, faceuse)? == OrientType::Opposite {
        -1.0
    } else {
        1.0
    };
    let signed = sense * distance;
    // the box, in the source face's NURBS parameters, of its stretches under the kept ones
    let mut under: Option<[f64; 4]> = None;
    let mut source: Option<([f64; 4], [f64; 4])> = None;
    // a face made whose surface is no revolution: its kept stretch is not read
    let mut unread = false;
    for &m in made {
        let Some(made_surface) = built.face(m)?.surface.as_ref() else {
            continue;
        };
        let SurfaceKind::SurfOfRevolution(off) = made_surface.kind() else {
            unread = true;
            continue;
        };
        // a revolution about another axis or from another half plane: the source's side means
        // nothing on its generator
        if !off.sweeps_as(kernel, rev, approx_tol_3d)? {
            unread = true;
            continue;
        }
        let past = off.generator_behind_axis(kernel, toward, approx_tol_3d)?;
        if past.is_empty() {
            continue;
        }
        let (own, whole) = own_trim_box(kernel, built, m)?;
        let (lo, hi) = generator_stretch(kernel, off, own, whole)?;
        for p in past {
            let (a, b) = (p.min().max(lo), p.max().min(hi));
            if a >= b {
                continue;
            }
            let src = rev.stretch_under_offset(
                kernel,
                off,
                crate::geom::extent1d::Extent1d::from_min_max(a, b),
                distance,
                approx_tol_3d,
            )?;
            let (src_own, src_whole) = if let Some(found) = source {
                found
            } else {
                let found = own_trim_box(kernel, original, face)?;
                source = Some(found);
                found
            };
            let bx = box_on_stretch(kernel, rev, src_own, src_whole, src)?;
            under = Some(match under {
                Some(u) => [
                    u[0].min(bx[0]),
                    u[1].max(bx[1]),
                    u[2].min(bx[2]),
                    u[3].max(bx[3]),
                ],
                None => bx,
            });
        }
    }
    let Some(under) = under else {
        // the source's offset generator, over its whole domain, behind the axis: not certified
        if unread
            && rev.planar_generator()
            && !rev
                .create_offset_surface(kernel, signed, approx_tol_3d)?
                .generator_behind_axis(kernel, toward, approx_tol_3d)?
                .is_empty()
        {
            return Ok(Some((signed, None)));
        }
        return Ok(None);
    };
    let least = match crate::topology::brep::p3::with_nurb(kernel, surface)? {
        Some(nurb) => match nurb.gw_nurb() {
            Some(base) => least_wall_at(kernel, base, signed, Some(under))?,
            None => None,
        },
        None => None,
    };
    let fold = least
        .filter(|l| l.radius.is_finite() && l.radius < distance)
        .map(|l| {
            let at = surface
                .evaluate_point(kernel, crate::math::Point2::new(l.at[0], l.at[1]))
                .ok()
                .map(|p| [p.x, p.y, p.z]);
            (l.radius, at)
        });
    Ok(Some((signed, fold)))
}

/// The box, in `rev`'s NURBS parameters, of the part of the box `own` (a face's trims,
/// [`own_trim_box`], within `whole`) over the stretch `stretch` of the generator (STEP
/// parameters): the STEP box of `own`'s turn by the stretch (narrowed to `own`'s where they
/// overlap), its corners converted back and clamped to `whole`.
///
/// # Errors
///
/// Those of the conversions.
fn box_on_stretch(
    kernel: &Kernel,
    rev: &crate::surface::surf_of_revolution::SurfOfRevolution,
    own: [f64; 4],
    whole: [f64; 4],
    stretch: crate::geom::extent1d::Extent1d,
) -> Result<[f64; 4]> {
    use crate::math::Point2;
    let [u0, u1, v0, v1] = clamp_box(own, whole);
    let (mut su, mut sv) = (
        [f64::INFINITY, f64::NEG_INFINITY],
        [f64::INFINITY, f64::NEG_INFINITY],
    );
    for (u, v) in [(u0, v0), (u0, v1), (u1, v0), (u1, v1)] {
        let step = rev.convert_uv_from_nurbs_to_step(kernel, Point2::new(u, v))?;
        su = [su[0].min(step.x), su[1].max(step.x)];
        sv = [sv[0].min(step.y), sv[1].max(step.y)];
    }
    let (a, b) = (stretch.min().max(sv[0]), stretch.max().min(sv[1]));
    let (a, b) = if a < b {
        (a, b)
    } else {
        (stretch.min(), stretch.max())
    };
    let mut bx = [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for (u, v) in [(su[0], a), (su[0], b), (su[1], a), (su[1], b)] {
        let nurbs = rev.convert_uv_from_step_to_nurbs(kernel, Point2::new(u, v))?;
        bx = [
            bx[0].min(nurbs.x),
            bx[1].max(nurbs.x),
            bx[2].min(nurbs.y),
            bx[3].max(nurbs.y),
        ];
    }
    Ok(clamp_box(bx, whole))
}

/// Not upstream (#42739): what [`refuse_offset_past_axis`] finds of `face`: `None` where it is
/// not refused; else the signed distance and the fold it is refused for, the largest wall that
/// works and the point where it folds, or `None` for a wall the search does not name.
///
/// # Errors
///
/// Those of the offset generator, the face's trims and the parameter conversion.
pub(crate) fn offset_past_axis_fold(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    faceuse: FaceuseId,
    distance: f64,
    approx_tol_3d: f64,
) -> Result<Option<(f64, FaceFold)>> {
    use crate::offset::construction::sheets::least_wall_at;
    use crate::surface::surface::SurfaceKind;
    let Some(surface) = original.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::SurfOfRevolution(rev) = surface.kind() else {
        return Ok(None);
    };
    let sense = if eu::faceuse_orientation(original, faceuse)? == OrientType::Opposite {
        -1.0
    } else {
        1.0
    };
    let signed = sense * distance;
    let past = rev.offset_past_axis(kernel, signed, approx_tol_3d)?;
    if past.is_empty() {
        return Ok(None);
    }
    let (own, whole) = own_trim_box(kernel, original, face)?;
    let (lo, hi) = generator_stretch(kernel, rev, own, whole)?;
    if !past.iter().any(|p| p.min().max(lo) < p.max().min(hi)) {
        return Ok(None);
    }
    let clamped = clamp_box(own, whole);
    let least = match crate::topology::brep::p3::with_nurb(kernel, surface)? {
        Some(nurb) => match nurb.gw_nurb() {
            Some(base) => least_wall_at(kernel, base, signed, Some(clamped))?,
            None => None,
        },
        None => None,
    };
    let fold = least
        .filter(|l| l.radius.is_finite() && l.radius < distance)
        .map(|l| {
            let at = surface
                .evaluate_point(kernel, crate::math::Point2::new(l.at[0], l.at[1]))
                .ok()
                .map(|p| [p.x, p.y, p.z]);
            (l.radius, at)
        });
    Ok(Some((signed, fold)))
}

/// A face's fold ([`face_fold`]): the largest wall that works on it and the point where it folds.
type FaceFold = Option<(f64, Option<[f64; 3]>)>;

/// Not upstream (T-5017): the fold of the offset surface `offset` of `face`, if it folds:
/// the largest wall that works on it and the point where it folds; `None` where it does
/// not fold, is not certified either way, or has no NURB base. The test is
/// [`refuse_singular_or_folding_offset`]'s.
fn face_fold(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    offset: &crate::surface::offset_surface::OffsetSurface,
) -> Result<FaceFold> {
    use crate::offset::construction::sheets::{least_wall_at, Regularity};
    let Some(nurb) = crate::topology::brep::p3::with_nurb(kernel, offset.base_surface())? else {
        return Ok(None);
    };
    let Some(base) = nurb.gw_nurb() else {
        return Ok(None);
    };
    let domain = crate::topology::face::p2::uv_domain(original, face)?;
    let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
    let distance = offset.offset_distance();
    let least = least_wall_at(kernel, base, distance, Some(uv_box))?;
    Ok(
        match face_regularity(kernel, original, face, base, distance, uv_box, least)? {
            Regularity::Folds { largest, at } => Some((largest, at)),
            Regularity::Regular | Regularity::NotCertified => None,
        },
    )
}

/// Not upstream (#18239): refuses an inset of `wall` of the closed solid `original` (its
/// faces `open` left open) where two of its planar faces face each other across material
/// exactly twice the wall apart, so that their offsets meet on one plane (a square boss
/// inset by exactly half its width): the material between them has no offset left, a change
/// of topology the offset does not make, while the body still has a cavity elsewhere (an
/// inset that leaves no cavity at all is the shell's empty-cavity refusal, WR-454). It is
/// [`OffsetFailure::WallsMeetAcross`], in the class of a round's collapse, naming half the
/// narrowest such distance: the largest wall that fits.
///
/// Two faces qualify when their inward normals are opposite to within the B-rep's tolerance
/// over the faces' extent, the second lies ahead of the first along its inward normal by a
/// gap `g` with `tolerance < g` and `|g - 2 wall| <= tolerance` (where the insets cross, as
/// across a rib or floor thinner than two walls, the merge intersects them and keeps the
/// cavity's regions, WR-667, and an unmerged offset is [`refuse_crossing_planar_insets`]'), and
/// an interior point of one projects strictly inside the other (`face_classify_uv`), so the
/// faces overlap across the gap, and a
/// planar face shares an edge with each and has its interior strictly between their planes:
/// the cap of the protrusion the two bound, both its edges with them convex (a floor between
/// a recess and a cut below it has no such cap, and its shell builds). The
/// cavity is a certified witness from `wall_room`, using the body resolution for a sealed
/// shell and the regular offset margin for Solid Offset. Without a witness for both a pair
/// and a cavity, the offset handles the inset.
///
/// This finds every such pair and the cavity before any offset face is built;
/// [`MeetingInsets::refuse`] decides once the extinct branches are known (#22783). Its
/// queries (interior points, classification, the wall room) build trim caches and refit UV
/// trim curves in place, so it runs after [`settle_planar_trims`] has done that work for
/// the planar faces and before the inset reads them: run after the offset faces were built
/// (as #23005 had it), it left a closed shell non-manifold (T-2004).
fn meeting_planar_insets(
    kernel: &mut Kernel,
    original: &mut Brep,
    open: &[FaceId],
    wall: f64,
    shell: bool,
    operation: &'static str,
) -> Result<MeetingInsets> {
    use crate::intersect::point_class::PointClassType;
    use crate::offset::wall_room::{shell_wall_room, shell_wall_room_of_proved, WallRoom};
    use crate::query::api_queries::face_classify_uv;
    let none = MeetingInsets {
        pairs: Vec::new(),
        cavity: false,
    };
    if !(wall.is_finite() && wall > 0.0 && brep_is_manifold_solid(original)?) {
        return Ok(none);
    }
    let tolerance = original.tolerance();
    let planar = planar_walls(kernel, original, open, operation)?;
    // the pairs the opposite-normals, gap and cap tests keep, found without testing every
    // pair (`MeetingIndex`: the same tests, on the pairs a pre-filter lets through)
    let index = MeetingIndex::new(&planar, tolerance, wall);
    // every pair of faces whose offsets meet, with its gap, in face order
    let mut pairs = Vec::new();
    for (i, wa) in planar.iter().enumerate() {
        kernel.check_cancelled(operation)?;
        if !wa.offset {
            continue;
        }
        for (j, gap) in index.pairs_with(i) {
            let Some(wb) = planar.get(j) else {
                continue;
            };
            let (a, pa, ma) = (wa.face, wa.at, wa.inward);
            let (b, pb, mb) = (wb.face, wb.at, wb.inward);
            let mut overlap = false;
            for (from, normal, onto) in [(pa, ma, b), (pb, mb, a)] {
                let Some(uv) = plane_uv(original, onto, from + normal * gap)? else {
                    continue;
                };
                match face_classify_uv(kernel, original, onto, uv) {
                    Ok(PointClassType::Face) => {
                        overlap = true;
                        break;
                    }
                    Ok(_) => {}
                    Err(e) if e.is_operation_failure() => {}
                    Err(e) => return Err(e),
                }
            }
            if overlap {
                pairs.push((a, b, gap));
            }
        }
    }
    if pairs.is_empty() || !crate::topology::brep::is_outward_solid(kernel, original)? {
        return Ok(none);
    }
    let room = if shell {
        shell_wall_room_of_proved(kernel, original, open, wall)?
    } else {
        shell_wall_room(kernel, original, open, wall)?
    };
    let cavity = matches!(room, WallRoom::Room { .. });
    Ok(MeetingInsets { pairs, cavity })
}

/// The planar faces whose insets meet on one plane, found by [`meeting_planar_insets`].
struct MeetingInsets {
    /// Each pair `(a, b, gap)`, in face order.
    pairs: Vec<(FaceId, FaceId, f64)>,
    /// Whether the body keeps a cavity elsewhere (the wall room's witness).
    cavity: bool,
}

impl MeetingInsets {
    /// Refuses as [`OffsetFailure::WallsMeetAcross`], naming the first face of the narrowest
    /// pair and half its gap, the largest wall that fits, when the body keeps a cavity. A pair
    /// whose faces are both in `extinct`, the faces of branches whose offsets the exact
    /// empty-cell certificate removed (`extinct_branches`), is not refused: their offsets
    /// meeting on one plane bound no volume, and the branch stays solid (#22783).
    fn refuse(&self, extinct: &BTreeSet<FaceId>, wall: f64, operation: &'static str) -> Result<()> {
        if !self.cavity {
            return Ok(());
        }
        let narrowest = self
            .pairs
            .iter()
            .filter(|(a, b, _)| !(extinct.contains(a) && extinct.contains(b)))
            .min_by(|x, y| x.2.total_cmp(&y.2));
        match narrowest {
            Some(&(face, _, gap)) => Err(Failure::new(
                operation,
                OffsetFailure::WallsMeetAcross {
                    face,
                    distance: wall,
                    largest: gap / 2.0,
                },
            )
            .into_error()),
            None => Ok(()),
        }
    }
}

/// Not upstream (T-2004): settles the trims of `original`'s planar faces before an inset is
/// built from them. Finding a face's interior point classifies lines across it, which builds
/// the face's trim cache and refits its edges' UV trim curves, on `original` in place; the
/// inset then copies and mates those faces. A closed fuselage tail (twelve planes and a bore)
/// whose stored UV trim curves differ from the refitted ones insets to a non-manifold body
/// without this, and to a valid one with it. Until #23005 the meeting-walls check did this
/// work before the offset as a side effect, and #23005 moved the check after the offset faces
/// were built, so the tail's shell was refused. It is now one explicit step, so the inset no
/// longer relies on what a refusal check happens to read ([`meeting_planar_insets`] runs
/// after it). A face whose interior point the query does not give (an operation failure,
/// `SolidError::is_operation_failure`) is left as it is.
fn settle_planar_trims(
    kernel: &mut Kernel,
    original: &mut Brep,
    operation: &'static str,
) -> Result<()> {
    use crate::query::api_queries::face_internal_point;
    use crate::surface::surface::{Surface, SurfaceKind};
    for f in bp1::faces(original, None)? {
        kernel.check_cancelled(operation)?;
        if !matches!(
            original.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ) {
            continue;
        }
        match face_internal_point(kernel, original, f) {
            Ok(_) => {}
            Err(e) if e.is_operation_failure() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// A bilinear net with one repeated side has three control points and lies
/// in their plane. Give these walls planar charts and remove redundant planar joins
/// from the cavity's source. The outer operand keeps its original faces.
fn chart_planar_triangles(kernel: &mut Kernel, source: &mut Brep, open: &[FaceId]) -> Result<bool> {
    use crate::surface::surface::SurfaceKind;

    let mut candidates = Vec::new();
    for face in bp1::faces(source, None)? {
        kernel.check_cancelled(OP_SHELL)?;
        if open.contains(&face) {
            continue;
        }
        let Some(surface) = source.face(face)?.surface.as_ref() else {
            continue;
        };
        if surface.net_is_fitted() || surface.procedural_definition().is_some() {
            continue;
        }
        let SurfaceKind::BSpline(spline) = surface.kind() else {
            continue;
        };
        let Some(net) = spline.gw_nurb() else {
            continue;
        };
        if crate::offset::construction::sheets::is_exact_bilinear_triangle(net)? {
            candidates.push(face);
        }
    }
    if candidates.is_empty() {
        return Ok(false);
    }

    let triangles = bp3::edit_brep(kernel, source, |k, source, scope| {
        let mut triangles = BTreeSet::new();
        for face in candidates {
            k.check_cancelled(OP_SHELL)?;
            if replace_planar_chart(k, source, face, scope.env)? {
                triangles.insert(face);
            }
        }
        Ok(triangles)
    })?;
    if triangles.is_empty() {
        return Ok(false);
    }

    let mut joins = Vec::new();
    let mut ends = BTreeSet::new();
    for edge in bp1::edges(source, None)? {
        kernel.check_cancelled(OP_SHELL)?;
        let faces = crate::topology::edge::faces(source, edge, None)?;
        let [a, b] = faces.as_slice() else {
            continue;
        };
        if open.contains(a) || open.contains(b) || !(triangles.contains(a) || triangles.contains(b))
        {
            continue;
        }
        if super::consumed::plane(source, *a)?.is_some()
            && super::consumed::plane(source, *b)?.is_some()
        {
            joins.push(edge);
            let (start, end) = crate::topology::edge::start_end_vertices(source, edge)?;
            ends.extend([start, end].into_iter().flatten());
        }
    }
    let ends: Vec<_> = ends.into_iter().collect();
    crate::topology::brep::p5::remove_topological_joins(kernel, source, &joins, &ends)?;
    source.refresh_cached_topology();
    Ok(true)
}

/// The projection of `p` onto planar face `f`'s plane, in the face's parameters; `None`
/// where `f` is not planar.
fn plane_uv(b: &Brep, f: FaceId, p: crate::math::Point3) -> Result<Option<crate::math::Point2>> {
    use crate::surface::surface::{Surface, SurfaceKind};
    Ok(match b.face(f)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Plane(plane)) => Some(plane.project_point_to_uv_domain(p)),
        _ => None,
    })
}

/// A planar face of a closed solid, as the inset refusals above and below read it.
pub(super) struct PlanarWall {
    pub(super) face: FaceId,
    /// An interior point.
    pub(super) at: crate::math::Point3,
    /// The unit normal into the material.
    pub(super) inward: Vec3,
    /// The face's box.
    pub(super) extent: crate::geom::extent3d::Extent3d,
    /// The face's edges.
    pub(super) edges: Vec<EdgeId>,
    /// Whether the face is offset (not open).
    pub(super) offset: bool,
}

/// Each planar face of `original` with an interior point and a unit normal into the material
/// (a face whose interior point or normal the queries do not give is left out), in face order.
fn planar_walls(
    kernel: &mut Kernel,
    original: &mut Brep,
    open: &[FaceId],
    operation: &'static str,
) -> Result<Vec<PlanarWall>> {
    use crate::nurbs::knots::Side;
    use crate::query::api_queries::{face_bounding_box, face_internal_point};
    use crate::surface::surface::{Surface, SurfaceKind};
    let mut planar = Vec::new();
    for f in bp1::faces(original, None)? {
        kernel.check_cancelled(operation)?;
        let is_plane = matches!(
            original.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        );
        if !is_plane {
            continue;
        }
        let Some(fu) = face::outer_faceuse(original, f)? else {
            continue;
        };
        let inward = if original.faceuse(fu)?.orientation == OrientType::Same {
            -1.0
        } else {
            1.0
        };
        let at = match face_internal_point(kernel, original, f) {
            Ok(at) => at,
            Err(e) if e.is_operation_failure() => continue,
            Err(e) => return Err(e),
        };
        let Some(uv) = plane_uv(original, f, at)? else {
            continue;
        };
        let Some(surface) = original.face(f)?.surface.as_ref() else {
            continue;
        };
        let n = surface.evaluate_normal(kernel, uv, Side::Left, Side::Left)?;
        let len = n.length();
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        let extent = face_bounding_box(kernel, original, f, false)?;
        let edges = crate::topology::face::p4::edges(original, f, None, false, None)?;
        planar.push(PlanarWall {
            face: f,
            at,
            inward: n * (inward / len),
            extent,
            edges,
            offset: !open.contains(&f),
        });
    }
    Ok(planar)
}

/// The most steps (one pair of edges' crossings found, one point classified) that
/// [`refuse_crossing_planar_insets`] takes over a body. Past them it stops scanning: it
/// refuses with a crossing it found before, and with none it leaves the inset as the build
/// made it (what it did before the check). Running out is never a refusal by itself.
pub(super) const CROSSING_WITNESS_STEPS: usize = 20_000;

/// Takes one of the steps `left`; false when none remains.
fn spend_steps(left: &mut usize) -> bool {
    let Some(rest) = left.checked_sub(1) else {
        return false;
    };
    *left = rest;
    true
}

/// The edges of face `f` of `b`, each its curve over its interval (an edge without a curve
/// is left out).
fn face_boundary(
    b: &Brep,
    f: FaceId,
) -> Result<Vec<(crate::curve::curve::Curve, crate::geom::extent1d::Extent1d)>> {
    let mut out = Vec::new();
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        let edge = b.edge(e)?;
        if let Some(curve) = edge.curve.as_ref() {
            out.push((curve.clone(), edge.interval));
        }
    }
    Ok(out)
}

/// What [`crossing_witness`] found.
enum Witness {
    /// A point of the offset face within less than the wall of the opposite face.
    Found,
    /// No such point among those tested.
    None,
    /// The steps ran out first.
    OutOfSteps,
}

/// Points on two boundaries `first` and `second` to classify against the other face, seen
/// along `along`: each edge's start (the faces' vertices) and the middle of each piece of an
/// edge between its ends and the points where, seen along `along`, it meets the other
/// boundary (`curve_crossings`). The inside of such a piece meets the other boundary nowhere,
/// so it lies wholly inside the other face or wholly outside it, and its middle decides which.
/// `None` when the steps ran out.
#[allow(clippy::type_complexity)] // two lists of points
fn boundary_samples(
    kernel: &mut Kernel,
    first: &[(crate::curve::curve::Curve, crate::geom::extent1d::Extent1d)],
    second: &[(crate::curve::curve::Curve, crate::geom::extent1d::Extent1d)],
    along: Vec3,
    tolerance: f64,
    left: &mut usize,
    operation: &'static str,
) -> Result<Option<(Vec<crate::math::Point3>, Vec<crate::math::Point3>)>> {
    use crate::intersect::api_intersectors::curve_crossings;
    let inside = |ivl: &crate::geom::extent1d::Extent1d, t: f64| ivl.min() < t && t < ivl.max();
    let mut cuts_first: Vec<Vec<f64>> = first.iter().map(|_| Vec::new()).collect();
    let mut cuts_second: Vec<Vec<f64>> = second.iter().map(|_| Vec::new()).collect();
    for ((c1, i1), cuts1) in first.iter().zip(cuts_first.iter_mut()) {
        for ((c2, i2), cuts2) in second.iter().zip(cuts_second.iter_mut()) {
            kernel.check_cancelled(operation)?;
            if !spend_steps(left) {
                return Ok(None);
            }
            let found = crate::error::ignored(curve_crossings(
                kernel,
                c1,
                i1,
                c2,
                i2,
                Some(along),
                tolerance,
            ))?;
            for (t1, t2) in found.unwrap_or_default() {
                if inside(i1, t1) {
                    cuts1.push(t1);
                }
                if inside(i2, t2) {
                    cuts2.push(t2);
                }
            }
        }
    }
    let points = |edges: &[(crate::curve::curve::Curve, crate::geom::extent1d::Extent1d)],
                  cuts: Vec<Vec<f64>>|
     -> Result<Vec<crate::math::Point3>> {
        let mut out = Vec::new();
        for ((curve, ivl), mut at) in edges.iter().zip(cuts) {
            at.push(ivl.min());
            at.push(ivl.max());
            at.sort_by(f64::total_cmp);
            let mut ts = vec![ivl.min()];
            ts.extend(at.windows(2).filter_map(|w| match w {
                [lo, hi] if lo < hi => Some(0.5 * (lo + hi)),
                _ => None,
            }));
            for t in ts {
                if let Some(p) = crate::error::ignored(curve.evaluate_point(kernel, t))? {
                    out.push(p);
                }
            }
        }
        Ok(out)
    };
    let on_first = points(first, cuts_first)?;
    let on_second = points(second, cuts_second)?;
    Ok(Some((on_first, on_second)))
}

/// Whether the offset face `offset_face` of `built` has a point within less than `wall -
/// tolerance` of the planar face `a` of `input` (opposite it, offset too), tested at the
/// points [`refuse_crossing_planar_insets`] names: a point `x` of the offset face is a witness
/// where its distance `|h|` from `a`'s plane is below that and its projection onto the plane
/// classifies strictly inside `a`; a point `p` of `a` (closed) is one where its foot `x` on the
/// offset face's plane classifies strictly inside the offset face and `|x - p|` is below it.
#[allow(clippy::too_many_arguments)] // the pair, its two bodies, the wall, the steps
fn crossing_witness(
    kernel: &mut Kernel,
    input: &mut Brep,
    a: &PlanarWall,
    built: &mut Brep,
    offset_face: FaceId,
    wall: f64,
    left: &mut usize,
    operation: &'static str,
) -> Result<Witness> {
    use crate::intersect::point_class::PointClassType;
    use crate::query::api_queries::{face_bounding_box, face_classify_uv, face_internal_point};
    let tolerance = input.tolerance();
    let limit = wall - tolerance;
    let n = a.inward;
    // the offset face's box: past the limit from a's plane all along, or apart from a's
    // box seen along a's normal (on either axis of the plane, by more than the tolerance),
    // it has no witness
    let Some(extent) = crate::error::ignored(face_bounding_box(kernel, built, offset_face, false))?
    else {
        return Ok(Witness::None);
    };
    let [low, high] = extent.span_along(a.at, n);
    if low >= limit || high <= -limit {
        return Ok(Witness::None);
    }
    let seed = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vec3::X
    } else if n.y.abs() <= n.z.abs() {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let u = seed.cross(n);
    let u = u * (1.0 / u.length());
    let v = n.cross(u);
    let apart = [u, v].into_iter().any(|d| {
        let [l1, h1] = extent.span_along(a.at, d);
        let [l2, h2] = a.extent.span_along(a.at, d);
        !(l1 < h2 - tolerance && l2 < h1 - tolerance)
    });
    if apart {
        return Ok(Witness::None);
    }
    let offset_boundary = face_boundary(built, offset_face)?;
    let a_boundary = face_boundary(input, a.face)?;
    let Some((on_offset, on_a)) = boundary_samples(
        kernel,
        &offset_boundary,
        &a_boundary,
        n,
        tolerance,
        left,
        operation,
    )?
    else {
        return Ok(Witness::OutOfSteps);
    };
    // points of the offset face (its interior point, its vertices, the middles of its
    // edges' pieces) over a's interior
    let interior = crate::error::ignored(face_internal_point(kernel, built, offset_face))?;
    for x in interior.into_iter().chain(on_offset) {
        if (x - a.at).dot(n).abs() >= limit {
            continue;
        }
        let Some(uv) = plane_uv(input, a.face, x)? else {
            continue;
        };
        kernel.check_cancelled(operation)?;
        if !spend_steps(left) {
            return Ok(Witness::OutOfSteps);
        }
        if let Some(PointClassType::Face) =
            crate::error::ignored(face_classify_uv(kernel, input, a.face, uv))?
        {
            return Ok(Witness::Found);
        }
    }
    // points of a (its interior point, its vertices, the middles of its edges' pieces)
    // under the offset face's interior
    for p in core::iter::once(a.at).chain(on_a) {
        let Some(uv) = plane_uv(built, offset_face, p)? else {
            continue;
        };
        let Some(surface) = built.face(offset_face)?.surface.as_ref() else {
            continue;
        };
        let Some(x) = crate::error::ignored(surface.evaluate_point(kernel, uv))? else {
            continue;
        };
        if (x - p).length() >= limit {
            continue;
        }
        kernel.check_cancelled(operation)?;
        if !spend_steps(left) {
            return Ok(Witness::OutOfSteps);
        }
        if let Some(PointClassType::Face) =
            crate::error::ignored(face_classify_uv(kernel, built, offset_face, uv))?
        {
            return Ok(Witness::Found);
        }
    }
    Ok(Witness::None)
}

/// Not upstream (#21674): refuses an unmerged inset of `wall` of the closed solid `original`
/// (its faces `open` left open) where the inset of a planar face has crossed the inset of a
/// planar face opposite it, across material thinner than twice the wall (a blind hole whose
/// floor is thinner than two walls: the floor's inset passes below the bottom's). An unmerged
/// offset (`merge_results` false) only stitches the offset faces and keeps the input's
/// topology, so it would return a body whose faces cross (the hole's wall passing through the
/// inset bottom) where the inset has a through-hole; the merge, which intersects the offset
/// faces and keeps the cavity regions (WR-667), is what changes the topology there. It is
/// [`OffsetFailure::WallsMeetAcross`], naming half the narrowest such gap: the largest wall at
/// which the two insets do not cross.
///
/// The pairs: two planar faces `a` and `b`, both offset, whose inward normals are opposite to
/// within the B-rep's tolerance over the faces' extent, `b` ahead of `a` along `a`'s inward
/// normal by a gap `g` at which their insets cross (`tolerance < g`, `|g - wall| < wall -
/// tolerance`). Each pair is judged as it is found (only the narrowest refusal is kept), on
/// the built faces (`built`, the offset before it is stitched, and `offsets`, each original
/// face with its offset faces there), skipping one whose offset face's box lies past the wall
/// from `a`'s plane or apart from `a`'s box seen along the normal.
///
/// The witness is exact: a point of an offset face `b'` of `b` within less than `wall -
/// tolerance` of `a`. Every point of an inset's boundary lies at least the wall from each face
/// that is offset, so a body with such a point is not the inset. The points tested
/// ([`crossing_witness`]) are, both ways round, each face's interior point, its vertices, and
/// the middle of each piece of its edges cut where, seen along the normal, they meet the other
/// face's boundary (`curve_crossings`, exact on lines, circles and splines); a point of `b'`
/// counts where its projection classifies strictly inside `a` (`face_classify_uv`, the exact
/// trims, never a mesh) and a point of `a` where its foot on `b'`'s plane classifies strictly
/// inside `b'`. Seen along the normal, two faces whose regions overlap in a positive area
/// either have a point of `a`'s boundary inside `b'` (and so a whole piece of an edge of `a`
/// with its middle there) or have `b'` inside `a` (a face's inside is connected), where `b'`'s
/// interior point is inside `a`: the test finds every such overlap except
/// - an overlap thinner than the classifier's tolerance, whose points classify on a boundary;
/// - one reached only along a piece of an edge that runs on the other face's boundary for part
///   of its length (collinear or concentric edges): the curve intersection reports an overlap
///   by its start, so the piece's middle can fall on the shared run;
/// - one at an edge without a curve, or where a query fails (a crossing, a point, a
///   classification), which counts as no witness;
/// - one on an offset face the build removed (an extinct branch, not in `offsets`).
///
/// A pair whose insets meet exactly (`|h|` the wall) is [`meeting_planar_insets`]' to
/// decide. The pairs scanned are each two planar faces (a few operations each); the queries
/// are bounded by `steps` ([`CROSSING_WITNESS_STEPS`] outside tests). When they run out the
/// scan stops there:
/// - with a crossing found, it is refused: a witness is exact, so the insets do cross, but
///   the gap reported is the narrowest among the pairs scanned so far, which may not be the
///   narrowest of the body (`largest` may be larger than the largest wall that fits);
/// - with none found, it is not refused and the inset is as it was before the check. The
///   pairs left unscanned are not known to cross, and a refusal there would turn insets that
///   built before the check (large bodies of many planar faces) into failures: an unfinished
///   check is not a reason to refuse.
#[allow(clippy::too_many_arguments)] // the inset, its two bodies, the wall, the steps
fn refuse_crossing_planar_insets(
    kernel: &mut Kernel,
    original: &mut Brep,
    open: &[FaceId],
    wall: f64,
    offsets: &[(FaceId, Vec<FaceId>)],
    built: &Brep,
    steps: usize,
    operation: &'static str,
) -> Result<()> {
    if !(wall.is_finite() && wall > 0.0 && brep_is_manifold_solid(original)?) {
        return Ok(());
    }
    let tolerance = original.tolerance();
    let planar = planar_walls(kernel, original, open, operation)?;
    // the solid's sense and the queries are found on copies, made at the first pair, leaving
    // the input and the offset's faces as they are
    let mut copies: Option<(Brep, Brep)> = None;
    let mut left = steps;
    // the narrowest gap between two faces whose insets cross, and the face whose inset
    // crossed
    let mut narrowest: Option<(FaceId, f64)> = None;
    'scan: for b in planar.iter().filter(|w| w.offset) {
        kernel.check_cancelled(operation)?;
        let Some((_, built_faces)) = offsets.iter().find(|(f, _)| *f == b.face) else {
            continue;
        };
        for a in planar.iter().filter(|w| w.offset && w.face != b.face) {
            if (a.inward + b.inward).length() * a.extent.union(&b.extent).max_dimension()
                > tolerance
            {
                continue;
            }
            // b's distance ahead of a along a's inward normal
            let gap = (b.at - a.at).dot(a.inward);
            if !(gap > tolerance && (gap - wall).abs() < wall - tolerance) {
                continue;
            }
            if narrowest.is_some_and(|(_, g)| g <= gap) {
                continue;
            }
            if copies.is_none() {
                let mut input = original.clone_standing_for_self()?;
                if !crate::topology::brep::is_outward_solid(kernel, &mut input)? {
                    return Ok(());
                }
                copies = Some((input, built.clone_standing_for_self()?));
            }
            let Some((input, built)) = copies.as_mut() else {
                continue;
            };
            for &offset_face in built_faces {
                match crossing_witness(
                    kernel,
                    input,
                    a,
                    built,
                    offset_face,
                    wall,
                    &mut left,
                    operation,
                )? {
                    Witness::Found => {
                        narrowest = Some((b.face, gap));
                        break;
                    }
                    Witness::None => {}
                    // out of steps: the scan stops; a crossing found so far is refused
                    // (its gap may not be the narrowest), and with none the inset is as
                    // before the check
                    Witness::OutOfSteps => break 'scan,
                }
            }
        }
    }
    match narrowest {
        Some((face, gap)) => Err(Failure::new(
            operation,
            OffsetFailure::WallsMeetAcross {
                face,
                distance: wall,
                largest: gap / 2.0,
            },
        )
        .into_error()),
        None => Ok(()),
    }
}

/// Whether `e` is a rounded offset's tube refusal (#13685), which the solid offset passes on
/// where upstream drops a mapped edge's status.
fn is_tube_refusal(e: &SolidError) -> bool {
    matches!(
        e.offset_failure(),
        Some(OffsetFailure::TubeFolds { .. } | OffsetFailure::TubeNotCertified { .. })
    )
}

/// Not upstream (WR-346): a radius of curvature that collapsed face `face` attains on the
/// side the offset moves it to, for [`OffsetFailure::Collapses`]: the one
/// [`crate::offset::construction::sheets::proved_singular`] finds over the face's parameter
/// box, on the face's own surface displaced by `displacement` along its NURB normal (the
/// signed distance its collapse test offset it by, recorded with the collapsed face); a
/// sphere's is its radius, read from its definition. The radius found on a NURB
/// is attained but sampled (a grid and a pattern search), not a certified minimum,
/// and it is only reported: the refusal itself rests on the collapse test. A face without a
/// recorded displacement, or that the proof finds nothing on or fails on (no surface, no
/// NURB, a radius it does not reach, an error), reports `|distance|`: its collapse test
/// (`Surface::offset_collapses`) found the radius left below the tolerance, so the face's
/// least radius is at most `|distance|` plus the tolerance; that is an upper bound, not a
/// radius the face is known to attain. Never fails, so the typed refusal is never
/// replaced by another error.
fn collapsed_face_radius(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    distance: f64,
    displacement: Option<f64>,
) -> f64 {
    use crate::offset::construction::sheets::proved_singular;
    let proved = || -> Result<Option<f64>> {
        let Some(displacement) = displacement else {
            return Ok(None);
        };
        let Some(surface) = original.face(face)?.surface.as_ref() else {
            return Ok(None);
        };
        // a sphere's radius of curvature is its radius everywhere, by its definition: the
        // search below samples its net, whose normal vanishes at the poles
        if let crate::surface::surface::SurfaceKind::Sphere(sphere) = surface.kind() {
            return Ok(Some(sphere.radius));
        }
        let Some(nurb) = crate::topology::brep::p3::with_nurb(kernel, surface)? else {
            return Ok(None);
        };
        let Some(base) = nurb.gw_nurb() else {
            return Ok(None);
        };
        let domain = crate::topology::face::p2::uv_domain(original, face)?;
        let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
        Ok(proved_singular(
            kernel,
            base,
            displacement,
            Some(uv_box),
            original.tolerance(),
        )?
        .map(|singular| singular.radius))
    };
    proved().ok().flatten().unwrap_or_else(|| distance.abs())
}

/// Not upstream (WR-346): the extended offset's refusal of collapsed face `face`, whose
/// offset by `distance` is no surface and which the offset cannot close across:
/// [`OffsetFailure::Collapses`] with the radius [`collapsed_face_radius`] reports, or
/// (solidcore#3772) for a plane, which has no radius to report,
/// [`OffsetFailure::NarrowerThanWall`].
fn collapses(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    distance: f64,
    displacement: Option<f64>,
) -> SolidError {
    let planar = original
        .face(face)
        .ok()
        .and_then(|f| f.surface.as_ref())
        .is_some_and(|s| matches!(s.kind(), crate::surface::surface::SurfaceKind::Plane(_)));
    if planar {
        return Failure::new(
            OP_EXTENDED,
            OffsetFailure::NarrowerThanWall { face, distance },
        )
        .into_error();
    }
    let radius = collapsed_face_radius(kernel, original, face, distance, displacement);
    Failure::new(
        OP_EXTENDED,
        OffsetFailure::Collapses {
            face,
            distance,
            radius,
        },
    )
    .into_error()
}

/// Not upstream (solidcraft#13704): whether `face` has an open edge, one no other face
/// shares (a lamina edge, [`eu::edge_is_lamina`]): only a sheet's face has one.
fn face_has_lamina_edge(original: &Brep, face: FaceId) -> Result<bool> {
    for edge in crate::topology::face::p4::edges(original, face, None, false, None)? {
        if eu::edge_is_lamina(original, edge)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream (#20961): a face's place in its surface's parameters, for the fold test of
/// [`refuse_folding_offset`]. A parameter box that meets none of the boxes holding the face's
/// trims holds no point of its boundary, so it lies on the face or off it whole, as its middle
/// does. The classifier ([`point_classify_prepared`]) also calls a point on the boundary,
/// and so on the face, within its tolerances of it; a box is put off the face only when no
/// point of it can be in that band (see [`TrimmedFace::far`]).
///
/// [`point_classify_prepared`]: crate::query::face::p2::point_classify_prepared
struct TrimmedFace<'a> {
    kernel: &'a Kernel,
    brep: &'a Brep,
    face: FaceId,
    /// The boxes holding the trims and the chords between them (in parameters).
    trims: Vec<[f64; 4]>,
    /// The boxes in space holding the face's edge curves, and its vertices' points.
    edges: Vec<[f64; 6]>,
    vertices: Vec<Vec3>,
    /// The largest of the face's, its edges' and its vertices' tolerances: the classifier's
    /// reach in space from the boundary.
    tolerance: f64,
    /// The surface's natural parameter domain `[u0, u1, v0, v1]`, where the surface has a pole
    /// on a side of it (`None`: none).
    natural: Option<[f64; 4]>,
}

impl<'a> TrimmedFace<'a> {
    /// `Ok(None)` where the face cannot be bounded so: a loop's trims
    /// ([`crate::query::r#loop::trim_boxes`], in boxes a 512th of the parameter box across), an
    /// edge's curve ([`crate::query::r#loop::edge_curve_boxes`]), or a tolerance or domain that
    /// is not finite. The caller then keeps the whole-box test.
    ///
    /// # Errors
    ///
    /// [`SolidError::Cancelled`] from the trims' subdivision.
    fn of(
        kernel: &'a Kernel,
        brep: &'a Brep,
        face: FaceId,
        uv_box: [f64; 4],
    ) -> Result<Option<Self>> {
        let size = (uv_box[1] - uv_box[0])
            .abs()
            .max((uv_box[3] - uv_box[2]).abs());
        // the rounding of a box's corners, far below a trim box's size
        let slack = 1e-9 * size;
        if !(slack.is_finite() && slack > 0.0) {
            return Ok(None);
        }
        let Ok(mut tolerance) = crate::topology::face::p2::tolerance(brep, face) else {
            return Ok(None);
        };
        let Ok(loops) = crate::topology::face::p2::loops(brep, face, false, None) else {
            return Ok(None);
        };
        let mut trims = Vec::new();
        let mut edges = Vec::new();
        let mut budget = crate::query::r#loop::MAX_TRIM_BOXES;
        for &l in &loops {
            let Some(boxes) = crate::query::r#loop::trim_boxes(kernel, brep, l, size / 512.0)?
            else {
                return Ok(None);
            };
            trims.extend(
                boxes
                    .into_iter()
                    .map(|[u0, u1, v0, v1]| [u0 - slack, u1 + slack, v0 - slack, v1 + slack]),
            );
            let Some(lu) = brep.loop_(l).ok().and_then(|lp| lp.loopuse) else {
                return Ok(None);
            };
            let Ok(eus) = eu::loopuse_edgeuses(brep, lu) else {
                return Ok(None);
            };
            for e in eus {
                let Some(edge) = eu::edge(brep, e)
                    .ok()
                    .flatten()
                    .and_then(|e| brep.edge(e).ok())
                else {
                    return Ok(None);
                };
                // pieces a 512th of the edge's own extent across
                let Some(whole) =
                    crate::query::r#loop::edge_curve_boxes(kernel, edge, f64::MAX, &mut budget)?
                else {
                    return Ok(None);
                };
                let extent = whole.iter().fold(0.0_f64, |m, b| {
                    m.max(b[1] - b[0]).max(b[3] - b[2]).max(b[5] - b[4])
                });
                let fine = (extent / 512.0).max(f64::MIN_POSITIVE);
                let Some(boxes) =
                    crate::query::r#loop::edge_curve_boxes(kernel, edge, fine, &mut budget)?
                else {
                    return Ok(None);
                };
                tolerance = tolerance.max(edge.tolerance);
                edges.extend(boxes);
            }
        }
        let mut vertices = Vec::new();
        let Ok(ids) = crate::query::face::p2::face_vertices(brep, face, false, None) else {
            return Ok(None);
        };
        for v in ids {
            let Ok(vertex) = brep.vertex(v) else {
                return Ok(None);
            };
            tolerance = tolerance.max(vertex.tolerance);
            vertices.push(vertex.point);
        }
        let Some(surface) = brep.face(face).ok().and_then(|f| f.surface.as_ref()) else {
            return Ok(None);
        };
        let Ok(d) = surface.natural_uv_domain_with_nurb(kernel) else {
            return Ok(None);
        };
        let natural = [d.min.x, d.max.x, d.min.y, d.max.y];
        // the walk reads a side of the natural domain only where the surface has a pole there
        let Ok(poles) = crate::query::r#loop::surface_singularities(kernel, surface) else {
            return Ok(None);
        };
        let finite = tolerance.is_finite()
            && natural.iter().all(|x| x.is_finite())
            && edges.iter().flatten().all(|x| x.is_finite())
            && vertices
                .iter()
                .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
        Ok((finite && !trims.is_empty()).then_some(Self {
            kernel,
            brep,
            face,
            trims,
            edges,
            vertices,
            tolerance,
            natural: (poles != 0).then_some(natural),
        }))
    }

    /// Whether no point of the parameter box `range`, whose surface `reach` bounds, is within
    /// the classifier's tolerances of the face's boundary, so that each is classified as the
    /// trims alone place it. The classifier calls a point on the boundary (and so on the face):
    /// - when its surface point is within its tolerance (at most [`TrimmedFace::tolerance`]) of
    ///   a vertex or of an edge's curve: `reach.hull`, the box in space of the surface over
    ///   `range`, is farther than that from every vertex and from every edge curve's box;
    /// - when a trim or a chord between two passes within its UV tolerance of the point, the
    ///   face's tolerance mapped to UV there (`map_to_2d`: the tolerance over the larger first
    ///   derivative, at least `100 SM_EFF_ZERO`; a hundredth of the domain where a derivative
    ///   is under `SM_EFF_ZERO`): with `reach.stretch` a lower bound on the surface's
    ///   smallest stretch over `range`, so on each first derivative, that is at most
    ///   `max(tolerance / stretch, 100 SM_EFF_ZERO)` once `stretch` passes `SM_EFF_ZERO`, and
    ///   `range` keeps that far from every trim box;
    /// - when it lies on a side of the surface's natural domain at that UV tolerance that is a
    ///   pole the loop shares (the walk's first test, `common_poles`): on a surface with a
    ///   pole, `range` keeps as far from every side.
    ///
    /// Each margin is widened by a millionth for rounding.
    fn far(&self, range: [f64; 4], reach: &crate::offset::construction::sheets::Reach) -> bool {
        use crate::math::EFF_ZERO;
        let Some(hull) = reach.hull else {
            return false;
        };
        if reach.stretch.partial_cmp(&EFF_ZERO) != Some(std::cmp::Ordering::Greater) {
            return false;
        }
        let band = (self.tolerance / reach.stretch).max(100.0 * EFF_ZERO) * (1.0 + 1e-6);
        let reach3 = self.tolerance * (1.0 + 1e-6);
        if !band.is_finite() {
            return false;
        }
        let [u0, u1, v0, v1] = range;
        let near_trim = |t: &[f64; 4]| {
            u0 - band <= t[1] && t[0] <= u1 + band && v0 - band <= t[3] && t[2] <= v1 + band
        };
        let near_side = self.natural.is_some_and(|[n0, n1, m0, m1]| {
            u0 - band <= n0 || u1 + band >= n1 || v0 - band <= m0 || v1 + band >= m1
        });
        let [x0, x1, y0, y1, z0, z1] = hull;
        let near_edge = |e: &[f64; 6]| {
            x0 - reach3 <= e[1]
                && e[0] <= x1 + reach3
                && y0 - reach3 <= e[3]
                && e[2] <= y1 + reach3
                && z0 - reach3 <= e[5]
                && e[4] <= z1 + reach3
        };
        let near_vertex = |p: &Vec3| {
            x0 - reach3 <= p.x
                && p.x <= x1 + reach3
                && y0 - reach3 <= p.y
                && p.y <= y1 + reach3
                && z0 - reach3 <= p.z
                && p.z <= z1 + reach3
        };
        let r = (
            self.trims.iter().any(near_trim),
            near_side,
            self.edges.iter().any(near_edge),
            self.vertices.iter().any(near_vertex),
        );
        !(r.0 || r.1 || r.2 || r.3)
    }

    /// The point class of `(u, v)` on the face: `Some(true)` inside or on its boundary,
    /// `Some(false)` outside, `None` where the classification fails.
    fn classify(&self, u: f64, v: f64) -> Option<bool> {
        use crate::intersect::point_class::{PointClassType, PointClassification};
        use crate::query::face::p2::{point_classify_prepared, PointClassifyOptions};
        let tol = crate::topology::face::p2::tolerance(self.brep, self.face).ok()?;
        let mut pc = PointClassification::new(tol);
        point_classify_prepared(
            self.kernel,
            self.brep,
            self.face,
            crate::math::Point2::new(u, v),
            &mut pc,
            PointClassifyOptions {
                src_zone_tol_3d: tol,
                use_uv_classification: true,
                ..PointClassifyOptions::default()
            },
        )
        .ok()?;
        Some(matches!(
            pc.point_class(),
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
        ))
    }
}

impl crate::offset::construction::sheets::FaceRegion for TrimmedFace<'_> {
    fn place(
        &self,
        range: [f64; 4],
        reach: &crate::offset::construction::sheets::Reach,
    ) -> crate::offset::construction::sheets::Place {
        use crate::offset::construction::sheets::Place;
        let [u0, u1, v0, v1] = range;
        let meets = |t: &[f64; 4]| u0 <= t[1] && t[0] <= u1 && v0 <= t[3] && t[2] <= v1;
        if self.trims.iter().any(meets) {
            return Place::Unknown;
        }
        // on the face whole: its points are inside the trims, or in the boundary band, which
        // the classifier also calls the face's; off it only clear of that band
        match self.classify(0.5 * (u0 + u1), 0.5 * (v0 + v1)) {
            Some(true) => Place::Inside,
            Some(false) if self.far(range, reach) => Place::Outside,
            _ => Place::Unknown,
        }
    }

    fn contains(&self, u: f64, v: f64) -> bool {
        self.classify(u, v) == Some(true)
    }
}

/// Static offset entry point, with a non-null original and an owned result.
///
/// Only ordinary inner failures collapse to native `SM_ERR` (1001).
/// [`SolidError::Unported`] propagates so missing dependencies remain deferred.
/// Mutable input permits lazy UV trim geometry updates in the caller's arena.
pub fn offset_brep(
    kernel: &mut Kernel,
    original: &mut Brep,
    options: OffsetOptions,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Brep> {
    let mut executive = configured_executive(original, options);
    // (not upstream) a runaway fit's offset is built to a coarser tolerance, which its result
    // states ([`super::p1::runaway_fit_tolerance`]); any other keeps the body's
    let runaway = super::p1::runaway_fit_tolerance(
        kernel,
        original,
        options.distance,
        options.extend_convex_edges,
        &[],
    )?;
    if let Some(coarse) = runaway {
        executive.set_approximation_tol_3d(coarse);
    }
    // before `collapse_offset_status`, which would make the refusal a generic failure
    executive.check_resolvable(OP_OFFSET, original)?;
    // (not upstream) the source's own attributes go to the caller's stores, as
    // upstream's live on the objects the offset copies
    attributes::seed_attributes(
        original,
        notifications.original_key_of,
        notifications.attributes,
    )?;
    attributes::clear_offset_roles_in_store(
        original,
        notifications.original_key_of,
        notifications.attributes,
    )?;
    let original_key = original.key();
    // (not upstream) an offset of a manifold solid is a manifold solid or a refusal (the
    // ops contract, `finish`): upstream hands back, e.g., the loop gaps of a box with three
    // chamfers meeting at a corner, volume 0. Only a merged offset is held to that: without
    // the merge the overlapping offsets stay as they are, which is what the caller asked
    // for (`OffsetBrep`'s `bDoSelfInt`).
    executive.use_creator_tangency_tol(kernel);
    let mut result = collapse_offset_status(executive.do_solid_offset(
        kernel,
        Some(&mut *original),
        SolidOffsetOptions::default(),
        notifications,
    ))?;
    // A result with no faces (the solid offset to nothing, #2092) is returned.
    if options.merge_results && !result.face_list().is_empty() {
        if let Some(what) = lost_manifold(brep_is_closed_manifold(&result)?, || {
            brep_is_manifold_solid(original)
        })? {
            let separated_face = if options.extend_convex_edges && options.distance > 0.0 {
                executive.separated_mitre_face(kernel, original, options.distance)?
            } else {
                None
            };
            if let Some(face) = separated_face {
                return Err(
                    Failure::new(OP_OFFSET, OffsetFailure::FacesApart { face }).into_error()
                );
            }
            return Err(Failure::new(OP_OFFSET, OffsetFailure::Unsound { what }).into_error());
        }
    }
    // (not upstream) a runaway fit's result states the coarser tolerance on the body and every
    // face, also where its offset faces stay exact (a sheet's implicit offsets): such a face is
    // fitted again when it is written to a record, to a quarter of its tolerance, and at the
    // body's own that fit is the runaway one, and its net too finely split to prove tangent
    // continuous at a joint
    if let Some(coarse) = runaway.filter(|&coarse| result.tolerance() < coarse) {
        result.set_tolerance(coarse);
        crate::topology::face::p3::raise_faces_to_body_tolerance(&mut result)?;
    }
    // (not upstream) the attributes the notifications left on the result's objects
    attributes::finish_attributes(&mut result, original_key, notifications)?;
    Ok(result)
}

impl OffsetExecutive {
    /// Name the planar face of an unmated plane/cylinder edge when the outward offset
    /// supports are disjoint around that edge. The merge can remove an unmated edge
    /// from a sound result, so this diagnosis runs only after the manifold check fails.
    fn separated_mitre_face(
        &self,
        kernel: &Kernel,
        original: &Brep,
        distance: f64,
    ) -> Result<Option<FaceId>> {
        use crate::surface::surface::{Surface, SurfaceKind};

        let shifted = |face| {
            let use_id = select_offset_faceuse(original, face, true, false, OP_OFFSET)?;
            super::p1::ignored_unless_defect(faceuse_offset(
                kernel,
                original,
                use_id,
                distance,
                original.tolerance(),
            ))
            .map(Option::flatten)
        };
        for &edgeuse in &self.unmated_edgeuses {
            kernel.check_cancelled(OP_OFFSET)?;
            let Some(radial) = eu::radial(original, edgeuse)? else {
                continue;
            };
            let (Some(a), Some(b), Some(edge)) = (
                eu::face(original, edgeuse)?,
                eu::face(original, radial)?,
                eu::edge(original, edgeuse)?,
            ) else {
                continue;
            };
            let (plane, cylinder, radius) = match (
                face::surface(original, a)?.map(Surface::kind),
                face::surface(original, b)?.map(Surface::kind),
            ) {
                (Some(SurfaceKind::Plane(_)), Some(SurfaceKind::Cone(c))) if c.cylinder => {
                    (a, b, c.base_radius())
                }
                (Some(SurfaceKind::Cone(c)), Some(SurfaceKind::Plane(_))) if c.cylinder => {
                    (b, a, c.base_radius())
                }
                _ => continue,
            };
            let (Some(offset_plane), Some(offset_cylinder)) = (shifted(plane)?, shifted(cylinder)?)
            else {
                continue;
            };
            if !matches!(offset_cylinder.kind(), SurfaceKind::Cone(c) if c.cylinder && c.base_radius() < radius)
            {
                continue;
            }
            // Cover the face movement and the additional reach the executive allows
            // for a meeting beyond the moved edge.
            let margin = self
                .original_extension_margin(plane)
                .max(self.original_extension_margin(cylinder));
            let apart = super::reach::plane_cylinder_apart_near_edge(
                kernel,
                original,
                edge,
                &offset_plane,
                &offset_cylinder,
                distance,
                margin,
            )?;
            kernel.check_cancelled(OP_OFFSET)?;
            if apart {
                return Ok(Some(plane));
            }
        }
        Ok(None)
    }

    /// Ownership-reporting static shell entry point (the thin overload needs no
    /// separate Rust method). `faces` are ids in the owned input, not in a copy.
    ///
    /// The manifold query deliberately precedes the strict distance guard. No
    /// caller-visible input is discarded on an early error. Unlike static offset,
    /// ordinary inner errors are returned unchanged. The owned input is borrowed
    /// mutably for lazy UV trim geometry; any retained input keeps those updates.
    pub fn shell_brep(
        kernel: &mut Kernel,
        original: Brep,
        options: ShellOptions,
        faces: &[FaceId],
        notifications: &mut OffsetNotifications<'_>,
    ) -> ShellOutcome {
        Self::shell_brep_as(
            kernel,
            original,
            options,
            faces,
            notifications,
            OpenSplits::Joined,
        )
    }

    /// [`Self::shell_brep`] with the pieces of one surface among `faces` as `splits` says.
    fn shell_brep_as(
        kernel: &mut Kernel,
        original: Brep,
        options: ShellOptions,
        faces: &[FaceId],
        notifications: &mut OffsetNotifications<'_>,
        splits: OpenSplits<'_>,
    ) -> ShellOutcome {
        let original_key = original.key();
        // the input while the shell holds it: put in place first, so no step finds it gone
        let mut input: Option<Brep> = None;
        let mut sharp_inside = Vec::new();
        // (not upstream) the Boolean difference leaves `doing_boolean` set on its error
        // exits (SmMerge.cpp:2551, 3114, 4148); a refused shell hands the kernel back as
        // it came, as `with_doing_boolean` does, so a reused kernel carries no stale flag.
        let doing_boolean = kernel.context.doing_boolean();
        let result = (|| {
            let original = input.insert(original);
            // (not upstream) the source's own attributes go to the caller's stores, as
            // upstream's live on the objects the shell copies and edits
            attributes::seed_attributes(
                original,
                notifications.original_key_of,
                notifications.attributes,
            )?;
            attributes::clear_offset_roles_in_store(
                original,
                notifications.original_key_of,
                notifications.attributes,
            )?;
            // cpp:206–215: do not move the guard before this real query.
            let radius = options.offset.distance.abs();
            let tolerance = original.tolerance();
            let input_is_manifold = brep_is_manifold_solid(original)?;
            check_shell_radius(radius, tolerance)?;
            let own_edges = ends_of_edges(original)?;

            // cpp:217–251: the helper's scope drops any separately retained
            // executive temporary before querying the result's manifold status.
            // (not upstream, solidcraft#22791) a face whose loop passes through one vertex twice
            // (a pad's corner on its face's edge) is offset from a working copy where that loop
            // is cut into two at the vertex and the vertex comes apart into one per fan of faces
            // (`split_pinched_loops`): the offsets of the two fans meet in two points, which one
            // vertex cannot stand for. The difference below takes the input as it is.
            let mut unpinched = if crate::topology::brep::vertex_fans::has_pinched_loop(original)? {
                let mut copy = original.clone_standing_for_self_keeping_definitions()?;
                crate::topology::brep::vertex_fans::split_pinched_loops(
                    kernel,
                    &mut copy,
                    options.offset.distance,
                )?;
                Some(copy)
            } else {
                None
            };
            // (not upstream, #25732) a feature standing on an opened face that overhangs a face
            // tangent to it would be held only along a curve: refused by name, before the offset
            if options.offset.distance < 0.0 && !faces.is_empty() {
                if let Some(at) = super::overhang::overhang_on_opening(kernel, original, faces)? {
                    return Err(failed(
                        OP_SHELL,
                        OffsetFailure::ShellFeatureOverhangsRound {
                            at: [at.x, at.y, at.z],
                        },
                    ));
                }
            }
            let source = match unpinched.as_mut() {
                Some(copy) => copy,
                None => &mut *original,
            };
            let (mut shell, sharp) =
                run_shell_offset(kernel, source, options, faces, notifications, splits)?;
            sharp_inside = sharp;
            // (not upstream, solidcore#3762) a sharp inward shell that is no manifold solid
            // where a neck narrower than two walls joins two heads (the neck's faces' insets
            // run back over the heads' faces): the cavity is made again from the body with
            // the neck cut out (`consumed::bridge_cut`), the wall keeping the neck solid
            if options.offset.distance < 0.0
                && options.offset.extend_convex_edges
                && input_is_manifold
                && bp1::num_faces(&shell) > 0
                && !brep_is_manifold_solid(&shell)?
            {
                if let Some(again) =
                    shell_cutting_necks(kernel, source, options, faces, notifications)?
                {
                    shell = again;
                    // that cavity is made without taking a round off
                    sharp_inside.clear();
                }
            }
            // Not upstream (WR-454, #380; tangency-labs/smlib@fbe43bb): an inset of a solid
            // whose offset leaves nothing has no cavity to take away (the difference would
            // hand the input back unhollowed). Its non-empty non-manifold case is the shell
            // guard below.
            if options.offset.distance < 0.0 && input_is_manifold && bp1::num_faces(&shell) == 0 {
                let distance = options.offset.distance;
                return Err(failed(
                    OP_SHELL,
                    OffsetFailure::ShellLeavesNoCavity { distance },
                ));
            }
            // WR-578: keep the conservative manifold-solid gate. A closed one-region
            // offset is not yet a labelled solid suitable for the shell's Boolean.
            if let Some(what) =
                lost_manifold(brep_is_manifold_solid(&shell)?, || Ok(input_is_manifold))?
            {
                return Err(Failure::new(OP_SHELL, OffsetFailure::Unsound { what }).into_error());
            }
            if !brep_is_manifold_solid(&shell)? && !options.create_offset_solid {
                return Ok(shell);
            }
            // (a runaway fit's shell states its coarser tolerance: its nets are fitted to it)
            let fit_tolerance = tolerance.max(shell.tolerance());
            OffsetExecutive::replace_implicit_offsets(
                kernel,
                &mut shell,
                fit_tolerance,
                &mut NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                },
            )?;

            if options.create_offset_solid && !input_is_manifold {
                // Continuation cpp:300–325: only after MergeBrep succeeds is the
                // original consumed. StitchFaces starts at tolerance / 10.0 and
                // runs at most four times, multiplying by 10.0 after each call;
                // stop when no lamina edges remain or the next tolerance exceeds
                // abs(distance) / 2.0. Preserve retained input on MergeBrep error,
                // but report ownership transferred on a later stitch error.
                // the sheet's faces as copied into the shell (#978, #1599: every wall goes
                // onto its plane, WR-564)
                let mut sheet_faces: Vec<FaceId> = Vec::new();
                // (solidcraft#42394) the offset alone, where `do_extended_offset` left the spaces it
                // closes for now: open, so no solid
                let left = if closes_beside_open_faces(&shell)? {
                    Some(bp3::brep_copy(kernel, &shell)?)
                } else {
                    None
                };
                {
                    let source: &Brep = original;
                    let original_key_of = notifications.original_key_of;
                    let mut stores = NotificationStores {
                        records: &mut *notifications.records,
                        attributes: &mut *notifications.attributes,
                        key_of: notifications.result_key_of,
                    };
                    // SER(pBrepShell->MergeBrep(*pBrepToShell)): default maps (NULL)
                    // and bAddAnalytics = TRUE; not upstream, the sheet-to-copy map is kept
                    // (the fork's MergeBrep(*pBrepToShell, NULL, &sSheetToCopy): original to copy)
                    let mut sheet_to_copy = CopyBrepMap::new();
                    let reverse_map = Some(&mut sheet_to_copy);
                    NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                        kernel,
                        |kernel, env| {
                            bp3::merge_brep(
                                kernel,
                                env,
                                &mut shell,
                                source,
                                original_key_of,
                                None,
                                reverse_map,
                                true,
                            )
                        },
                    )?;
                    for f in bp1::faces(source, None)? {
                        match sheet_to_copy.get_at(Some(EntityRef::Face(f)))? {
                            Some(EntityRef::Face(copy)) => sheet_faces.push(copy),
                            _ => {
                                return Err(defect(
                                    OP_SHELL,
                                    SHEET_FACE_NOT_COPIED,
                                    SM_ERR_NULL_POINTER,
                                ));
                            }
                        }
                    }
                }
                // delete pBrepToShell; rbInputOwnershipTransferred = TRUE
                input = None;

                // Stitch lamina edges, for 4 progressively larger tolerances (or up
                // to half the offset distance). SER_DELETE drops the shell.
                let distance = options.offset.distance;
                let lamina =
                    stitch_sheet_to_offset(kernel, &mut shell, tolerance, distance, notifications)?;
                if lamina > 0 {
                    // (refused as it is: nothing that closes comes here)
                    take_out_walls_inside(
                        kernel,
                        &mut shell,
                        &sheet_faces,
                        [tolerance, distance],
                        notifications,
                    )?;
                }
                // (solidcraft#42394) with the sheet on, the wall is closed. A wall round a hollow is a
                // solid here already, so the spaces that were left are looked at either way: one
                // that is no wall leaves the sheet refused
                let solid = brep_is_manifold_solid(&shell)?;
                if left.is_some() || !solid {
                    let wall = spaces_the_sheet_grows_into(&shell, &sheet_faces, distance)?;
                    if let (None, Some(open)) = (&wall, left) {
                        return Ok(open);
                    }
                    if let Some(wall) = wall.filter(|_| !solid) {
                        crate::error::ignored(crate::topology::brep::p5::make_manifold(
                            kernel,
                            &mut shell,
                            Some(&wall),
                            false,
                        ))?;
                    }
                }
                // SER_DELETE: an error drops the shell
                merge_sheet_side_walls(
                    kernel,
                    &mut shell,
                    &sheet_faces,
                    options.merge_sheet_side_walls,
                    notifications,
                )?;
                make_shell_edges_exact(kernel, &mut shell, notifications)?;
                return Ok(shell);
            }

            let mut shell = shell_difference(
                kernel,
                &mut input,
                shell,
                options.offset.distance,
                tolerance,
                notifications,
            )?;
            // (not upstream) a shell of a manifold solid is a manifold solid or a refusal (the
            // ops contract, `finish`): the guard above refuses a shell that is no closed
            // manifold solid where the shell is the result, and this final gate refuses a
            // result the difference leaves that way (a ruled square-to-circle loft shelled
            // inward: ten faces, not manifold, volume 0; a box's chamfer left open by an
            // inset of its two sides' width, which the cavity meets along a line only). The
            // ungated return above is a sheet input's offset: with `create_offset_solid`
            // false it is the sheet the caller asked for, and its thickening has its own
            // path.
            if let Some(what) =
                lost_manifold(brep_is_closed_manifold(&shell)?, || Ok(input_is_manifold))?
            {
                return Err(Failure::new(OP_SHELL, OffsetFailure::Unsound { what }).into_error());
            }
            collapse_short_shell_edges(kernel, &mut shell, &own_edges, notifications)?;
            make_shell_edges_exact(kernel, &mut shell, notifications)?;
            // (not upstream, solidcraft#35746) a shell whose difference leaves a face of no
            // area (its domain a point) or an edge with an empty interval is closed and
            // manifold, yet has no valid record: refused by name, not left to fail as an
            // export later
            if let Some(what) = empty_parameters(&shell)? {
                return Err(Failure::new(OP_SHELL, OffsetFailure::Unsound { what }).into_error());
            }
            Ok(shell)
        })();
        if result.is_err() {
            kernel.context.set_doing_boolean(doing_boolean);
        }
        // (not upstream) the attributes the notifications left on the result's objects
        let result = result.and_then(|mut shell| {
            attributes::finish_attributes(&mut shell, original_key, notifications)?;
            // (not upstream) the port's cached topology, true again for the caller, as the
            // API shell and offset wrappers ensure for theirs: the Boolean difference, the
            // stitch and the exact-edge pass maintain only the use links, so a field
            // derived from them (a loop's edges, a shell's faces, an edge's end vertices)
            // can still say what the body held before they ran. Only those derived fields
            // are rewritten: no geometry, tolerance or geometry owner changes.
            shell.refresh_cached_topology();
            Ok(shell)
        });
        if result.is_err() {
            sharp_inside.clear();
        }
        ShellOutcome {
            result,
            retained_input: input,
            sharp_inside,
        }
    }

    /// Builds a rounded solid-offset prefix, or dispatches to extended offset first.
    ///
    /// A null original returns native 1006. With extended dispatch the Boolean
    /// context flag is untouched, and `skip_stitch_merge` is not examined. Otherwise
    /// the flag is true throughout the operation and restored on every result.
    /// Even an empty input reaches `SmBrep::ShrinkGeometry`, before the skip flag.
    /// Mutable input allows copied-face queries to create lazy UV trim geometry in
    /// the original arena; the constructive prefix remains partial.
    pub fn do_solid_offset(
        &mut self,
        kernel: &mut Kernel,
        original: Option<&mut Brep>,
        options: SolidOffsetOptions,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Brep> {
        // cpp:411–418: dispatch must precede NER and the Boolean scope.
        if self.extend_convex_edges() {
            return self.do_extended_offset(kernel, original, notifications);
        }
        let original = given(original, OP_SOLID, SM_ERR_NULL_POINTER)?;
        self.check_resolvable(OP_SOLID, original)?;
        with_doing_boolean(kernel, |kernel| {
            self.allocate_offset_brep(kernel, notifications)?;
            // `sLoopPoints` keeps the last copied shell face's vertex-loop points
            // (CreateCurvesFromFace resets it); the vertex caps reuse it below.
            let mut loop_points = Vec::new();
            let faces = bp1::faces(original, None)?;
            for id in faces {
                kernel.check_cancelled(OP_SOLID)?;
                if self.shell_faces().contains(&id) {
                    loop_points =
                        self.copy_shell_face_prefix(kernel, original, id, false, notifications)?;
                } else {
                    self.offset_face_prefix(kernel, original, id, false, notifications)?;
                }
            }

            // cpp:608 is unconditional, even with zero faces and skip=true.
            let mut temporary = present(self.take_offset_brep(), OP_SOLID, NO_OFFSET)?;
            let status = shrink_geometry(kernel, &mut temporary);
            self.set_offset_brep(temporary);
            status?;

            // cpp:651–672: every edge use of every original edge, in GetEdges and
            // GetEdgeuses order, once the use relation holds any pair at all
            // (upstream tests `m_vEUToEU.GetAllSeconds`, not this use's seconds).
            let any_mapped = !self.mapped_original_edgeuses().is_empty();
            let mut offset_edgeuses = Vec::new();
            for edge in bp1::edges(original, None)? {
                for edgeuse in crate::topology::edge::edgeuses(original, edge, None, None)? {
                    if any_mapped {
                        offset_edgeuses.push(edgeuse);
                    }
                }
            }

            // cpp:684–722: the claimed mark only tags original edge uses here.
            with_mark_lock(kernel, ALL_MARKS, |kernel, mark_type| {
                let mut marked = BTreeSet::new();
                for &edgeuse in &offset_edgeuses {
                    kernel.check_cancelled(OP_SOLID)?;
                    marked.insert(edgeuse);
                    let mut radial = input_edgeuse_radial(original, edgeuse, OP_SOLID)?;
                    if marked.contains(&radial) {
                        continue;
                    }
                    // FindElement of a null mate finds nothing.
                    let mate = eu::mate(original, radial)?;
                    if let Some(mate) = mate.filter(|mate| {
                        offset_edgeuses.contains(mate) && !offset_edgeuses.contains(&radial)
                    }) {
                        radial = mate;
                        if marked.contains(&radial) {
                            continue;
                        }
                    }
                    // SE upstream: propagate Unported, ignore other errors but a defect. Not
                    // upstream (#13685): a folding tube's refusal is passed on, never dropped.
                    let status = self.mapped_edge_prefix(
                        kernel,
                        original,
                        edgeuse,
                        radial,
                        mark_type,
                        &marked,
                        notifications,
                    );
                    if let Err(e) = status {
                        if is_tube_refusal(&e) {
                            return Err(e);
                        }
                        super::p1::ignored_unless_defect(Err::<(), _>(e))?;
                    }
                }
                self.mate_pending_periodic_edges(
                    kernel,
                    original,
                    mark_type,
                    &marked,
                    notifications,
                    OP_SOLID,
                )
            })??;

            // cpp:745–753: ruled side walls for lamina edges (SE).
            if self.create_offset_solid() {
                for &edgeuse in &offset_edgeuses {
                    kernel.check_cancelled(OP_SOLID)?;
                    let edge = input_edgeuse_edge(original, edgeuse, OP_SOLID)?;
                    if eu::edge_is_lamina(original, edge)? {
                        let mut stores = NotificationStores {
                            records: &mut *notifications.records,
                            attributes: &mut *notifications.attributes,
                            key_of: notifications.result_key_of,
                        };
                        super::p1::ignored_unless_defect(self.build_side_wall_of_edgeuse_with(
                            kernel,
                            original,
                            Some(edgeuse),
                            Some(&mut NotifyState::from_kernel_stores(&mut stores)),
                        ))?;
                    }
                }
            }

            // cpp:776–846: vertex caps, in GetVertices order (SER).
            for vertex in bp1::vertices(original, None)? {
                kernel.check_cancelled(OP_SOLID)?;
                let cap = self.build_offset_of_vertex(kernel, original, Some(vertex))?;
                let Some(surface) = cap.surface else {
                    continue;
                };
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                let new_face = self.make_cap_face(
                    kernel,
                    surface,
                    cap.trim_curves,
                    cap.curve_orientations,
                    &loop_points,
                    &mut NotifyState::from_kernel_stores(&mut stores),
                )?;
                self.relate_vertex_face(vertex, new_face);
            }

            // cpp:874–882: hand over the temporary unstitched.
            if options.skip_stitch_merge {
                return present(self.take_offset_brep(), OP_SOLID, NO_OFFSET);
            }

            // cpp:887–902: a failed merge drops its partial result.
            let mut result = self.piecewise_merge(kernel, original, Some(&mut *notifications))?;
            // cpp:965: the stitch status is only asserted.
            crate::error::ignore_status(stitch::stitch_into_solid(kernel, &mut result))?;
            // (not upstream, solidcraft#33641) a rounded inset keeps the regions that are
            // cavity, as the extended one does (WR-667): where an edge's tube or a face's
            // offset crosses the planes' offsets beyond a corner of the body (a hole's offset
            // reaching past a corner's two walls), the merge closes a region between them
            // outside the cavity, and kept it as a lump of its own
            let cavities = self.inset_cavities(kernel, original, &mut result)?;
            // (not upstream, solidcraft#39494) an inset past half the body's thickness: the one
            // region closed is the body turned inside out, and nothing is left
            if cavities.as_ref().is_some_and(Vec::is_empty) {
                remove_every_face(kernel, &mut result)?;
                let _ = self.take_offset_brep();
                return Ok(result);
            }
            // cpp:1009–1027: label the regions only when MakeManifold succeeds.
            if crate::error::ignored(crate::topology::brep::p5::make_manifold(
                kernel,
                &mut result,
                cavities.as_deref(),
                false,
            ))?
            .is_some()
            {
                for region in bp1::regions(&result, None)? {
                    let is_void = Some(region) == result.infinite_region();
                    result.region_mut(region)?.is_void = i32::from(is_void);
                }
            }
            // cpp:1046: delete the temporary, if PiecewiseMerge left one.
            let _ = self.take_offset_brep();
            Ok(result)
        })
    }

    /// The refusal of an offset whose collapsed face `face` the faces beside it could not be
    /// mated across (not upstream, WR-346): built on, it would leave the offset open there.
    fn unbridged(&self, kernel: &Kernel, original: &Brep, face: FaceId) -> SolidError {
        let displacement = self
            .collapsed_displacements
            .iter()
            .find(|&&(f, _)| f == face)
            .map(|&(_, d)| d);
        collapses(kernel, original, face, self.offset_distance(), displacement)
    }

    /// Builds an extended-offset prefix with the original's face-selection order.
    ///
    /// Unlike rounded offset, this does not set `doing_boolean`. Empty inputs still
    /// claim/release a traversal mark, remove excess faces when requested and call
    /// p1's real `piecewise_merge`; they never bypass stitching with an empty result.
    /// Mutable input keeps lazy UV trim geometry from copied-face and tangency
    /// queries in the original arena, without adding constructive capability.
    pub fn do_extended_offset(
        &mut self,
        kernel: &mut Kernel,
        original: Option<&mut Brep>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Brep> {
        let original = given(original, OP_EXTENDED, SM_ERR_NULL_POINTER)?;
        self.check_resolvable(OP_EXTENDED, original)?;
        // (not upstream, solidcraft#18301) a local operation's moved face whose loops touch
        // at a vertex has that vertex split into one per fan first: the moved surface meets
        // each side's walls in its own point (`split_moved_face_pinches`). The input here is
        // the local operation's own copy, which the built faces replace
        if self.operation() == OffsetOperation::LocalOperation {
            self.split_moved_face_pinches(kernel, original)?;
        }
        // Not upstream (solidcraft#29963): the bands of revolution whose inset is empty
        // between their two neighbours (a cylinder's rim chamfer under a wall thicker than
        // it can survive) are found before any face is offset: their sides are cut at the
        // same angles first, which splits edges of the source
        if self.inset()
            && self.extend_convex_edges()
            && self.local_faces.is_empty()
            && self.operation() != OffsetOperation::LocalOperation
        {
            self.eliminate_closed_bands(kernel, original, notifications)?;
            self.pair_ring_rounds(kernel, original, notifications)?;
            // (not upstream, solidcraft#38694) the last piece of a round, within the end's wall
            let open = self.shell_faces().to_vec();
            self.round_ends = super::round_end::RoundEnds::find(
                kernel,
                original,
                self.offset_distance(),
                &open,
                self.tangency_tol_degrees(),
            )?;
            self.collapsed_faces
                .extend(self.round_ends.faces.iter().copied());
        }
        // Not upstream (#18239): an inset whose opposite planar walls meet (a square boss
        // inset by half its width) is refused, as a round's collapse is below, unless the
        // walls are a branch certified empty below, whose offsets meet only on one plane and
        // hold no cavity (#22783). The planar faces' trims are settled first (T-2004), the
        // walls are read before any offset face is built from the source, and the decision
        // waits for the extinct branches.
        let meeting = if self.inset()
            && self.extend_convex_edges()
            && self.local_faces.is_empty()
            && self.operation() != OffsetOperation::LocalOperation
            && brep_is_manifold_solid(original)?
        {
            settle_planar_trims(kernel, original, OP_EXTENDED)?;
            let wall = self.offset_distance();
            let open = self.shell_faces().to_vec();
            Some((
                meeting_planar_insets(
                    kernel,
                    original,
                    &open,
                    wall,
                    self.create_offset_solid(),
                    OP_EXTENDED,
                )?,
                wall,
            ))
        } else {
            None
        };
        self.allocate_offset_brep(kernel, notifications)?;
        // (not upstream, solidcraft#18252) the recesses the move covers, before any reach
        if self.operation() == OffsetOperation::LocalOperation {
            self.find_covered_recesses(kernel, original)?;
            self.find_left_recesses(kernel, original)?;
        }
        let faces = bp1::faces(original, None)?;
        for id in faces {
            kernel.check_cancelled(OP_EXTENDED)?;
            if self.shell_faces().contains(&id) {
                // DoExtendedOffset builds no vertex caps from these loop points.
                let _ = self.copy_shell_face_prefix(kernel, original, id, true, notifications)?;
            } else {
                self.offset_face_prefix(kernel, original, id, true, notifications)?;
            }
        }
        // Not upstream (solidcraft#13704): the tangent edges of open faces whose wall's
        // offset, run straight on, crosses the open face are mated, not bridged
        self.record_open_face_crossings(kernel, original)?;

        let extinct = self.remove_extinct_branches(kernel, original, notifications)?;
        if let Some((meeting, wall)) = &meeting {
            meeting.refuse(&extinct, *wall, OP_EXTENDED)?;
        }
        let mapped = order_edgeuses_by_brep(original, &self.mapped_original_edgeuses())?;
        // (not upstream) a local operation's edges whose surfaces all stay are kept
        self.keep_unmoved_edges(original)?;
        with_mark_lock(kernel, ALL_MARKS, |kernel, mark_type| {
            // The same claimed mark reaches both mapped-edge passes. Source and
            // result keys stay disjoint through p1's synchronization and Copy calls.
            let mut marked = BTreeSet::new();
            // Not upstream (WR-346): mate the faces beside each collapsed face across it,
            // the round's rails becoming one sharp edge (their ends are trimmed by
            // TrimExtendedEdge, which also looks across collapsed faces).
            let mut squeezed_extras: BTreeSet<EdgeuseId> = BTreeSet::new();
            if !self.eliminated_strip_extras.is_empty() {
                self.squeeze_eliminated_strip_extras(
                    kernel,
                    original,
                    &mapped,
                    &mut marked,
                    &mut squeezed_extras,
                    notifications,
                )?;
            }
            if !self.collapsed_faces.is_empty() {
                for &edgeuse in &mapped {
                    kernel.check_cancelled(OP_EXTENDED)?;
                    let Some(radial) = eu::radial(original, edgeuse)? else {
                        continue;
                    };
                    if radial == edgeuse {
                        continue;
                    }
                    let Some(collapsed) = self.radial_collapsed_face(original, radial)? else {
                        continue;
                    };
                    if !self.is_collapsed_rail(kernel, original, radial)?
                        || marked.contains(&edgeuse)
                    {
                        continue;
                    }
                    let across =
                        self.edgeuse_across_collapsed_face(kernel, original, Some(radial), None)?;
                    let offset_edgeuse = self.offset_edgeuse(edgeuse);
                    let offset_across = across.and_then(|a| self.offset_edgeuse(a));
                    let (Some(across), Some(offset_edgeuse), Some(offset_across)) =
                        (across, offset_edgeuse, offset_across)
                    else {
                        // no later step bridges it: refused before the other faces'
                        // intersections are worked out
                        return Err(self.unbridged(kernel, original, collapsed));
                    };
                    let mut stores = NotificationStores {
                        records: &mut *notifications.records,
                        attributes: &mut *notifications.attributes,
                        key_of: notifications.original_key_of,
                    };
                    let mated =
                        super::p1::ignored_unless_defect(self.mate_edges_across_with_marked(
                            kernel,
                            original,
                            edgeuse,
                            across,
                            offset_edgeuse,
                            offset_across,
                            mark_type,
                            &marked,
                            &mut stores,
                            notifications.result_key_of,
                        ))?;
                    if mated.is_none() {
                        kernel.check_cancelled(OP_EXTENDED)?;
                        return Err(self.unbridged(kernel, original, collapsed));
                    }
                    marked.insert(edgeuse);
                    marked.insert(input_edgeuse_mate(original, edgeuse, OP_EXTENDED)?);
                    marked.insert(across);
                    marked.insert(input_edgeuse_mate(original, across, OP_EXTENDED)?);
                }
            }
            // On a shell with selected open faces (`shell_faces`), a tangent
            // edge between an open shell face (offset 0) and a kept face (offset
            // by `d`) becomes a `d`-wide step rather than a tangent intersection. Skip
            // those pairs in the convex-tangent extension pass and defer them until
            // after non-shell-tangent mapped edges run so adjacent wall mitres settle
            // the shared offset vertices first (`marked.insert(edgeuse)` in the main
            // loop stays unchanged for every edge use).
            // Not upstream (solidcraft#13704): where the kept face's offset, run straight
            // on, crosses the open face (`record_open_face_crossings`), there is no step:
            // the edge is mated with the others.
            let shell_faces_list = self.shell_faces().to_vec();
            let tan_tol = self.tangency_tol_degrees();
            let crossing: BTreeSet<EdgeuseId> = mapped
                .iter()
                .copied()
                .filter(|&u| self.crosses_at_edgeuse(u))
                .collect();
            let is_shell_tangent =
                |k: &Kernel, orig: &mut Brep, eu: EdgeuseId, rad: EdgeuseId| -> Result<bool> {
                    if shell_faces_list.is_empty() {
                        return Ok(false);
                    }
                    if crossing.contains(&eu) || crossing.contains(&rad) {
                        return Ok(false);
                    }
                    let f1 = eu::face(orig, eu)?;
                    let f2 = eu::face(orig, rad)?;
                    let in1 = f1.is_some_and(|f| shell_faces_list.contains(&f));
                    let in2 = f2.is_some_and(|f| shell_faces_list.contains(&f));
                    if in1 == in2 {
                        return Ok(false);
                    }
                    let tan = eu2::is_tangent_sector(k, orig, eu, tan_tol, false, true)?;
                    Ok(tan)
                };

            if self.extend_convex_edges() {
                // (not upstream, solidcraft#39735) an inside edge whose faces' insets part ends
                // on its rails, which its neighbours are cut at as at a tangent edge's offset
                self.find_parted_edges(kernel, original, notifications)?;
                for &edgeuse in &mapped {
                    kernel.check_cancelled(OP_EXTENDED)?;
                    let radial = input_edgeuse_radial(original, edgeuse, OP_EXTENDED)?;
                    // (WR-346: mated across it above)
                    if self.radial_collapsed_face(original, radial)?.is_some() {
                        continue;
                    }
                    if marked.contains(&radial) {
                        continue;
                    }
                    let Some(radial) = select_radial(original, radial, &mapped, &marked)? else {
                        continue;
                    };
                    if is_shell_tangent(kernel, original, edgeuse, radial)? {
                        continue;
                    }
                    let edge = input_edgeuse_edge(original, edgeuse, OP_EXTENDED)?;
                    if self.parted_edges.contains(&edge)
                        || eu2::is_tangent_sector(
                            kernel,
                            original,
                            edgeuse,
                            self.tangency_tol_degrees(),
                            false,
                            true,
                        )?
                    {
                        self.mapped_edge_prefix(
                            kernel,
                            original,
                            edgeuse,
                            radial,
                            mark_type,
                            &marked,
                            notifications,
                        )?;
                        marked.insert(radial);
                        marked.insert(input_edgeuse_mate(original, radial, OP_EXTENDED)?);
                        marked.insert(edgeuse);
                        marked.insert(input_edgeuse_mate(original, edgeuse, OP_EXTENDED)?);
                    }
                }
            }

            // Not upstream: the intersections of the mates this loop is about to make worked
            // out ahead on the kept workers, each taken by its mate only where its inputs
            // read as they did here (`edgeuse::work_out_mates_ahead`). The pairs are the
            // loop's own, found by the same reads of the input with the marks it will set;
            // a pair that is not mated, or is mated otherwise, is only work done for
            // nothing. Nothing here writes to the B-reps, and a failed read only leaves
            // the mates to work their intersections out themselves.
            if let Ok(pairs) = (|| -> Result<Vec<(EdgeuseId, EdgeuseId)>> {
                let mut will_mark = marked.clone();
                let mut pairs = Vec::new();
                for &edgeuse in &mapped {
                    let radial = input_edgeuse_radial(original, edgeuse, OP_EXTENDED)?;
                    if self.radial_collapsed_face(original, radial)?.is_some() {
                        continue;
                    }
                    will_mark.insert(edgeuse);
                    if will_mark.contains(&radial) {
                        continue;
                    }
                    let edge = input_edgeuse_edge(original, edgeuse, OP_EXTENDED)?;
                    // (a lamina edge is extended, not mated)
                    if eu::edge_is_lamina(original, edge)? {
                        continue;
                    }
                    if let Some(radial) = select_radial(original, radial, &mapped, &will_mark)? {
                        pairs.push((edgeuse, radial));
                    }
                }
                Ok(pairs)
            })() {
                let _ = super::edgeuse::work_out_mates_ahead(
                    kernel,
                    self,
                    original,
                    &pairs,
                    notifications.result_key_of,
                );
            }

            let mut deferred_shell_tangents = Vec::new();
            let open_lenses = self.open_lens_candidates(original)?;
            let mut after_open_lenses = Vec::new();
            let mut opening_tubes = Vec::new();
            for &edgeuse in &mapped {
                kernel.check_cancelled(OP_EXTENDED)?;
                let mut radial = input_edgeuse_radial(original, edgeuse, OP_EXTENDED)?;
                // (WR-346: mated across it above)
                if self.radial_collapsed_face(original, radial)?.is_some() {
                    continue;
                }
                marked.insert(edgeuse);
                if marked.contains(&radial) {
                    continue;
                }
                let edge = input_edgeuse_edge(original, edgeuse, OP_EXTENDED)?;
                if !eu::edge_is_lamina(original, edge)? {
                    let Some(selected) = select_radial(original, radial, &mapped, &marked)? else {
                        continue;
                    };
                    radial = selected;
                }
                if let Some(tube) = self.opening_tube(kernel, original, edgeuse, radial)? {
                    self.refuse_closing_opening(original, &tube, &opening_tubes)?;
                    opening_tubes.push(tube);
                    continue;
                }
                if is_shell_tangent(kernel, original, edgeuse, radial)? {
                    deferred_shell_tangents.push((edgeuse, radial));
                    continue;
                }
                let mut spans = false;
                for lens in &open_lenses {
                    spans = spans || lens.spans(original, edge)?;
                }
                if spans {
                    after_open_lenses.push((edgeuse, radial));
                    continue;
                }
                self.mapped_edge_prefix(
                    kernel,
                    original,
                    edgeuse,
                    radial,
                    mark_type,
                    &marked,
                    notifications,
                )?;
            }

            // (not upstream, #24625) an edge where an open face's tangent step and another
            // neighbour part: the edges between its ends run on past it, trimmed once it is
            self.note_open_lenses(original, &open_lenses)?;
            for (edgeuse, radial) in after_open_lenses {
                kernel.check_cancelled(OP_EXTENDED)?;
                self.mapped_edge_prefix(
                    kernel,
                    original,
                    edgeuse,
                    radial,
                    mark_type,
                    &marked,
                    notifications,
                )?;
            }
            for (edgeuse, radial) in deferred_shell_tangents {
                kernel.check_cancelled(OP_EXTENDED)?;
                if self.around_open_lens(original, edgeuse, radial)? {
                    self.open_lens_steps.push((edgeuse, radial));
                    continue;
                }
                self.mapped_edge_prefix(
                    kernel,
                    original,
                    edgeuse,
                    radial,
                    mark_type,
                    &marked,
                    notifications,
                )?;
            }

            self.mate_pending_periodic_edges(
                kernel,
                original,
                mark_type,
                &marked,
                notifications,
                OP_EXTENDED,
            )?;
            // (those no mate took)
            self.mate_ssis_ahead.clear();

            for tube in opening_tubes {
                kernel.check_cancelled(OP_EXTENDED)?;
                self.build_opening_tube(kernel, &tube, notifications)?;
            }

            // Not upstream (WR-346): the offset of an edge along a collapsed face's end now
            // runs from the corner where the mated faces meet back to that corner: squeeze
            // it out. A collapsed face that could not be bridged leaves the offset open:
            // refuse it rather than build a body with holes.
            if !self.collapsed_faces.is_empty() {
                let strip_ends = self.strip_ends_to_merge(kernel, original, &mapped)?;
                for &edgeuse in &mapped {
                    kernel.check_cancelled(OP_EXTENDED)?;
                    let Some(radial) = eu::radial(original, edgeuse)? else {
                        continue;
                    };
                    if radial == edgeuse {
                        continue;
                    }
                    let Some(collapsed) = self.radial_collapsed_face(original, radial)? else {
                        continue;
                    };
                    if strip_ends.contains(&edgeuse)
                        || squeezed_extras.contains(&edgeuse)
                        || self.is_collapsed_rail(kernel, original, radial)?
                    {
                        continue;
                    }
                    if !self.squeeze_collapsed_end_edge(kernel, edgeuse, notifications)? {
                        return Err(self.unbridged(kernel, original, collapsed));
                    }
                }
            }

            // Separate surviving walls before closing gaps or extracting solids.
            self.remove_empty_attachments(kernel, original, notifications)?;
            // (not upstream) a face of two edges whose offset is empty is taken out, its
            // neighbours' offsets mated across it (the offset eliminates it)
            self.eliminate_empty_lenses(kernel, original, mark_type, &marked, notifications)?;
            // (not upstream, #24625) past an edge where an open face's tangent step and
            // another neighbour part, the offsets rebuilt with the step carried on
            self.rebuild_around_open_lenses(kernel, original, notifications)?;
            // (not upstream, #33621) a step up to an open face that a face's offset runs on
            // through: the step cut by it, and that face carried up to the opening
            self.rebuild_cut_open_steps(kernel, original, notifications)?;
            // (not upstream, solidcraft#18252) the recesses the move covers, closed
            self.rebuild_covered_recesses(kernel, original, notifications)?;
            self.rebuild_left_recesses(kernel, original, notifications)?;

            // (not upstream, the executor's own split flags are the only path since
            // #2981: fork tangency-labs/smlib 5d428ae, 7ff0a94, 2e1bb8c): close the
            // loop gaps the offset leaves (a local operation's step walls' ends, a solid
            // offset's vertex where two consecutive edges' offsets run parallel), then split
            // the edges that run past a step wall's corner or a gap segment's end (after
            // WR-531's caps below, in the fork's order)
            self.reconstruct_periodic_boundaries(kernel, original, notifications)?;
            // (not upstream, solidcraft#40879) the ends of a flat's part that closed to no width
            let mut offset = present(self.take_offset_brep(), OP_EXTENDED, NO_OFFSET)?;
            let status = self.squeeze_untrimmed_ends(kernel, original, &mut offset, notifications);
            self.set_offset_brep(offset);
            status?;
            let gap_ends = self.close_loop_gaps(kernel, original, notifications)?;

            // Not upstream (WR-531; the fork's tangency-labs/smlib@d5dadaa): a vertex where
            // one face closes on itself to a point (a cone's apex, the tip of a drilled hole:
            // the seam is its only edge) has no edges whose offsets could meet there, and its
            // face's offset ends short of the point, on the circle the point's normals sweep
            // out. The point's offset is the sphere about it through that circle, as the
            // unextended offset builds it (BuildOffsetOfVertex: a strut vertex with one arc
            // to blend), a face of its whole surface the merge joins to the offset face along
            // the circle. (A local operation moves faces onto new surfaces and builds no
            // vertex offsets: there is no offset distance about a point to cap.)
            let capped = if self.operation() == OffsetOperation::LocalOperation {
                Vec::new()
            } else {
                bp1::vertices(original, None)?
            };
            for vertex in capped {
                kernel.check_cancelled(OP_EXTENDED)?;
                let edges = crate::topology::vertex::edges(original, vertex, None)?;
                let [only] = edges.as_slice() else {
                    continue;
                };
                // Not upstream (solidcraft#13704): a point where an open face closes on
                // itself (an open dome's pole) is not offset: the face stays where it is
                // and ends on no circle about the point. Its copy's edges are not the
                // boundary of a cap (a wall mated to the dome near its pole leaves a small
                // circle there, which is the wall's end).
                let uses = crate::topology::edge::edgeuses(original, *only, None, None)?;
                let mut open = !uses.is_empty();
                for edgeuse in uses {
                    open &= eu::face(original, edgeuse)?
                        .is_some_and(|f| self.shell_faces().contains(&f));
                }
                if open {
                    continue;
                }
                let cap = self.build_offset_of_vertex(kernel, original, Some(vertex))?;
                let Some(surface) = cap.surface else {
                    continue;
                };
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                let new_face = self.make_cap_face(
                    kernel,
                    surface,
                    Vec::new(),
                    Vec::new(),
                    &[],
                    &mut NotifyState::from_kernel_stores(&mut stores),
                )?;
                self.relate_vertex_face(vertex, new_face);
            }

            if self.operation() == OffsetOperation::LocalOperation {
                self.split_edges_at_step_corners(kernel, original, &gap_ends, notifications)?;
            }

            // Not upstream (WR-341, tangency-labs/solidcore#977): the excess faces are found
            // after the merge only, where each merged face lies wholly on the offset or
            // wholly in the excess. Upstream also removes them here (cpp:1580), where an
            // offset face is not trimmed yet, so one that bounds the offset can have an edge
            // inside the excess and be taken.

            if self.create_offset_solid() {
                for &edgeuse in &mapped {
                    kernel.check_cancelled(OP_EXTENDED)?;
                    let edge = input_edgeuse_edge(original, edgeuse, OP_EXTENDED)?;
                    if eu::edge_is_lamina(original, edge)? {
                        // SE, not SER, upstream: propagate Unported, ignore other errors but
                        // a defect.
                        let mut stores = NotificationStores {
                            records: &mut *notifications.records,
                            attributes: &mut *notifications.attributes,
                            key_of: notifications.result_key_of,
                        };
                        super::p1::ignored_unless_defect(self.build_side_wall_of_edgeuse_with(
                            kernel,
                            original,
                            Some(edgeuse),
                            Some(&mut NotifyState::from_kernel_stores(&mut stores)),
                        ))?;
                    }
                }
                self.side_walls_to_apexes(kernel, original, &mapped, notifications)?;
                self.side_walls_at_cone_tips(kernel, original, notifications)?;
            }

            // cpp:1613–1703: retain owning-list order and the active face mark.
            // Temporarily replace each eligible surface before computing unrestricted
            // trim bounds; restore the original before reporting an out-of-domain error.
            self.extend_result_faces_prefix(kernel, mark_type, notifications)?;

            // Not upstream (WR-345, tangency-labs/solidcore#854): an offset face whose loops
            // cross (an inner loop's offset grown past the outer loop's) is rebuilt from the
            // stretches of its loops that bound it, before the merge sees it.
            self.resolve_crossing_loops(kernel, original, notifications)?;

            // (not upstream) each kept edge is the original edge on both its faces
            self.restore_kept_edges(kernel, original, notifications)?;

            // Opposing inset patches contribute no cavity where they coincide.
            // Preserve their non-overlapping regions before stitching the sheets.
            // Only a merged result trims: the stitch-only path takes its sheets as given.
            if self.inset()
                && self.merge_results()
                && self.operation() == OffsetOperation::SolidOffset
            {
                let mut temporary = present(self.take_offset_brep(), OP_EXTENDED, NO_OFFSET)?;
                let status = super::cancel::coincident_opposites(
                    self,
                    kernel,
                    original,
                    &mut temporary,
                    notifications,
                );
                self.set_offset_brep(temporary);
                status?;
            }

            // Not upstream (#21674): unmerged, an inset whose opposite planar walls' insets
            // crossed (a floor thinner than two walls) would keep the input's topology with
            // its faces crossing; it is refused, as walls meeting exactly are above.
            if self.inset()
                && !self.merge_results()
                && self.local_faces.is_empty()
                && self.operation() != OffsetOperation::LocalOperation
            {
                let mut offsets: Vec<(FaceId, Vec<FaceId>)> = Vec::new();
                for faceuse in self.faceuse_to_faces.all_firsts() {
                    let Some(face) = original.faceuse(faceuse)?.face else {
                        continue;
                    };
                    offsets.push((face, self.faceuse_to_faces.seconds(faceuse)));
                }
                let wall = self.offset_distance();
                let open = self.shell_faces().to_vec();
                let steps = self.crossing_witness_steps();
                if let Some(built) = self.offset_brep() {
                    refuse_crossing_planar_insets(
                        kernel,
                        original,
                        &open,
                        wall,
                        &offsets,
                        built,
                        steps,
                        OP_EXTENDED,
                    )?;
                }
            }

            // (not upstream, #32412) a local operation's moved face that breaks out through the
            // interior of a non-neighbour face without crossing any loop edge is merged so the
            // penetrated wall opens cleanly and material regions are selected by winding number.
            let breakthrough = self.operation() == OffsetOperation::LocalOperation
                && !self.merge_results()
                && notifications.merge_identities.is_some()
                && brep_is_manifold_solid(original)?
                && super::breakthrough::moved_breaks_through_non_neighbour(self, kernel, original)?;
            if breakthrough {
                super::breakthrough::mark_void_side_orientations(self, original, notifications)?;
                self.set_merge_results(true);
            }
            // (not upstream) stitched, not merged, a local operation's faces keep their ids
            let (moved_skin, void_sides) = if self.operation() == OffsetOperation::LocalOperation
                && !self.merge_results()
                && brep_is_manifold_solid(original)?
            {
                (
                    super::breakthrough::skin_of_moved(self, original)?,
                    super::breakthrough::void_sides(self, original)?,
                )
            } else {
                (BTreeMap::new(), BTreeMap::new())
            };

            // (solidcraft#39040) the walls that turn on round their axis, while the relations tell
            // which faces were made of them
            let grown = if moved_skin.is_empty() {
                Vec::new()
            } else {
                self.grown_walls(original)?
            };
            // (not upstream, solidcraft#35926) where the vertices stood before the merge
            let before_merge = match self.offset_brep() {
                Some(offset) if self.shell_cavity => Some(vertex_balls(offset)?),
                _ => None,
            };
            let mut result = self.piecewise_merge(kernel, original, Some(&mut *notifications))?;
            // Not upstream (#42739): decided on the faces as the merge trimmed them
            self.refuse_kept_past_axis_of_result(kernel, original, &result, OP_EXTENDED)?;
            let made_by_merge = match before_merge {
                Some(before) => vertices_made(&result, &before)?,
                None => Vec::new(),
            };
            // (WR-341: this also runs for a solid input whatever `m_bCreateOffsetSolid`
            // says: a sheet's side walls, built for an offset solid, run from the sheet
            // itself and would be taken for excess; a solid has none. A local operation has no
            // uniform offset distance, so excess faces are pruned by winding number below.)
            let remove_after_merge = self.operation() != OffsetOperation::LocalOperation
                && (!self.create_offset_solid() || brep_is_manifold_solid(original)?);
            if remove_after_merge {
                self.remove_excess_faces(kernel, original, &mut result)?;
            }
            // cpp:1772 is called even after stitching in PiecewiseMerge. Its
            // ordinary status is only asserted, but Unported must still defer.
            // Continuation cpp:1836–1920: MakeManifold status is ignored; on success
            // FindAndSetInfiniteRegion when >1 region (editing temporarily false),
            // refresh regions, set void flags by infinite-region identity, then
            // transfer result ownership and clear the executive temporary.
            // WR-455 (#855; tangency-labs/smlib@601d804): [`stitch_merged_offset`].
            let to_be_solid = self.create_offset_solid() || brep_is_manifold_solid(original)?;
            stitch_merged_offset(kernel, &mut result, to_be_solid)?;
            // (not upstream, solidcraft#32440) The merge can fail on a face rebuilt with its seam
            // (`resolve_crossing_loops`), as where a wall only just dips through an open face's
            // plane: it leaves two edges in one place, and the cavity is open there.
            // `make_manifold` then drops the walls of the open part without a message, so the
            // body is refused here, as it was before such a face was rebuilt.
            if self.rebuilt_with_seam
                && super::merge::leaves_doubled_edge(kernel, &result, 10.0 * original.tolerance())?
            {
                let what = crate::error::offset::Unsoundness::NotManifoldSolid;
                return Err(Failure::new(OP_EXTENDED, OffsetFailure::Unsound { what }).into_error());
            }
            join_merge_splits(kernel, &mut result, &made_by_merge)?;
            // WR-667 (tangency-labs/smlib@37af643): an inset keeps the regions that are
            // cavity, not every finite region (upstream's TODO here: "we will need to
            // select regions to keep"). Where the body is no thicker than the wall, the
            // offsets of a floor's two faces cross and the merge closes the region
            // between them, touching the cavity's pieces along edges; kept, the cavity
            // was no manifold solid and the shell failed (1001). (SER.)
            //
            // In a shell only a choice between two or more finite regions can select anything: with
            // one, `make_manifold` keeps it whether it is cavity or not (a lone cavity
            // region is every region; a lone other region leaves no cavity to keep), so
            // the body's point solves are not run for it, nor the live classification
            // whose trims, caches and tolerance growth they would leave on `result`.
            let cavities = self.inset_cavities(kernel, original, &mut result)?;
            // (not upstream, solidcraft#39494) as in the rounded offset
            if cavities.as_ref().is_some_and(Vec::is_empty) {
                remove_every_face(kernel, &mut result)?;
                let _ = self.take_offset_brep();
                return Ok(result);
            }
            let select = cavities.is_some();
            // (not upstream, #18570) a local operation (Offset Face, Draft) keeps the body's
            // cavities: `make_manifold` with no regions given keeps every finite region and
            // deletes the faces between two of them, the walls of a hollowed body's cavity
            // among them, which filled the cavity in. The regions kept are the material
            // ones, read from the faces ([`p5::alternating_void_flags`]); the cavity's
            // walls stay, between a kept region and one that is not.
            // (not upstream, #37378) where a skin moved over another whole, the material is what
            // the winding says; the caller asks for it once the body with every skin passed
            let nested = super::breakthrough::material_past_swallowed_skins(
                kernel,
                &mut result,
                &void_sides,
            )?;
            if nested.is_some() {
                self.set_skin_swallowed();
            }
            let nested = nested.filter(|_| self.drop_swallowed());
            let dropped = nested.is_some();
            let (material, has_winding) = if !select
                && self.operation() == OffsetOperation::LocalOperation
            {
                if breakthrough {
                    let winding =
                        super::breakthrough::material_regions_by_winding(&result, notifications);
                    super::breakthrough::clear_void_side_orientations(&result, notifications)?;
                    (winding?, true)
                } else if let Some(material) = nested {
                    (material, true)
                } else {
                    let alt = crate::topology::brep::p5::alternating_void_flags(&result)?
                        .filter(|flags| flags.values().filter(|&&v| v).count() > 1)
                        .map(|flags| {
                            flags
                                .into_iter()
                                .filter(|&(_, v)| !v)
                                .map(|(r, _)| r)
                                .collect()
                        })
                        .unwrap_or_default();
                    (alt, false)
                }
            } else {
                (Vec::new(), false)
            };
            let keep = if let Some(cavities) = cavities.as_deref() {
                Some(cavities)
            } else if has_winding || !material.is_empty() {
                Some(material.as_slice())
            } else {
                None
            };
            // MakeManifold exists in p5, but its remaining metadata/topology
            // adapters must still propagate Unported even though native ignores
            // ordinary errors. Do not turn that partial path into empty success.
            let left_out = self.dropped_pieces(kernel, &mut result)?;
            // (not upstream, solidcraft#42394) a sheet's offset is open until the sheet is stitched
            // to it, so what closes here is only a sliver between the caps of a corner: kept alone
            // it would cost the offset itself. `shell_brep_as` takes the wall once the sheet is there.
            let sliver_only = self.create_offset_solid()
                && self.operation() == OffsetOperation::SolidOffset
                && !brep_is_manifold_solid(original)?
                && closes_beside_open_faces(&result)?;
            let manifold_ok = if sliver_only {
                false
            } else if has_winding {
                // On the breakthrough winding path, propagate every `make_manifold` error
                // (empty material selection as `NoRegionsToKeepGiven`, or any extraction
                // failure on a nonempty selection) so region labelling runs only after
                // extraction succeeds.
                crate::topology::brep::p5::make_manifold(kernel, &mut result, keep, false)?;
                true
            } else {
                crate::error::ignored(crate::topology::brep::p5::make_manifold(
                    kernel,
                    &mut result,
                    keep,
                    false,
                ))?
                .is_some()
            };
            if manifold_ok {
                if bp1::regions(&result, None)?.len() > 1 {
                    let previous = result.editing_enabled();
                    result.set_editing_enabled(false);
                    let status = stitch::find_and_set_infinite_region(
                        kernel,
                        &mut result,
                        None,
                        bp1::SetRegionVoidType::InfiniteRegionSwap,
                        None,
                    );
                    result.set_editing_enabled(previous);
                    status?;
                }
                for region in bp1::regions(&result, None)? {
                    let is_void = Some(region) == result.infinite_region();
                    result.region_mut(region)?.is_void = i32::from(is_void);
                }
                // (not upstream, #18570) the cavities kept above are void again
                if !material.is_empty() {
                    crate::topology::brep::p5::set_alternating_void_flags(&mut result)?;
                }
                // (not upstream) the outer skin did not close and was dropped, and the hollows
                // of the body or its other pieces were kept as the body: refused as the same skin
                // alone is (not one that closed and lies inside another piece's material now)
                // (solidcraft#39040) nor is a body without a wall that closed on itself
                if !dropped
                    && (self.closed_wall_lost(kernel, &grown, &result)?
                        || super::breakthrough::moved_skin_lost(&result, &moved_skin)?)
                {
                    let what = crate::error::offset::Unsoundness::NotManifoldSolid;
                    return Err(SolidError::offset(
                        OP_EXTENDED,
                        OffsetFailure::Unsound { what },
                    ));
                }
            }
            // (not upstream, solidcraft#32440) After a face is rebuilt with its seam, the merge
            // can still lose a pocket of the cavity and close the rest into a sound body: where
            // the open face's copy comes out with a wrong outline, the pocket stays solid and
            // nothing else says so. Points that every correct shell hollows are tried against
            // the regions kept (`cavity::solid_where_hollow`); where one is solid, the body is
            // refused, as it was before such a face was rebuilt. (solidcraft#36213) So is an inset
            // of a body with a ball's zone in a round: where the round's corner stands on the
            // cavity's own end wall, that wall cuts a sliver off the zone, the merge closes only
            // the sliver, and the difference gave the body back unhollowed.
            // (solidcraft#38155) So is an inset with a face of several loops rebuilt beside its
            // seam, one of whose loops can still cross itself: the one region the merge closed
            // could then be a sliver outside the body, and the difference gave the body back
            // unhollowed. Refused, the shell is tried again with the seam turned clear of the
            // holes (`shell_trying_clearances`). `merge::leaves_doubled_edge` is not asked there:
            // it reads the merge before `make_manifold` drops the loose pieces, and could refuse a
            // sound cavity.
            //
            // A pocket the merge did not close leaves its pieces with one region on both sides,
            // and they are dropped: any shell that drops a piece looks behind it.
            let along_walls = self.rebuilt_with_seam
                || self.outer_loop_cut
                || self.inset()
                    && (self.rebuilt_beside_seam
                        || !self.round_ends.faces.is_empty()
                        || super::cavity::has_ball_zone(original)?);
            if manifold_ok
                && self.operation() == OffsetOperation::SolidOffset
                && (along_walls || !left_out.is_empty())
                && brep_is_manifold_solid(original)?
            {
                let wall = self.offset_distance().abs();
                let open = self.shell_faces();
                let behind = crate::offset::wall_room::behind_dropped_pieces(
                    kernel, original, &left_out, open, wall,
                )?;
                let fit = self.approximation_tol_3d();
                let mut lost = false;
                // a cut outer loop can also cost a pocket beside an opening, too small for the
                // walls' points to meet, of which no piece is left to look behind
                let under = if self.outer_loop_cut {
                    super::cavity::points_under_openings(kernel, original, open, wall)?
                } else {
                    Vec::new()
                };
                for tried in [Some(behind), Some(under), None] {
                    let look = tried
                        .as_ref()
                        // (the pieces dropped can all lie beside a corner, where they show
                        // nothing, so the walls' own points are tried as well)
                        .is_none_or(|points| !points.is_empty());
                    lost = lost
                        || look
                            && super::cavity::solid_where_hollow(
                                kernel, original, open, wall, fit, &result, tried,
                            )?
                            .is_some();
                }
                // the cut can also leave a bit of the hollow too many, inside the wall
                lost = lost
                    || self.outer_loop_cut
                        && !crate::offset::wall_room::wall_kept(
                            kernel, original, &result, open, wall,
                        )?;
                if lost {
                    let what = crate::error::offset::Unsoundness::NotManifoldSolid;
                    return Err(
                        Failure::new(OP_EXTENDED, OffsetFailure::Unsound { what }).into_error()
                    );
                }
            }
            // (not upstream, solidcraft#40635) The look above allows for the wall in sharp corners,
            // where a hollow can be lost too, as between bosses that all but touch. So every shell
            // is also asked where no wall reaches, however far it runs on.
            if manifold_ok
                && self.shell_cavity
                && self.inset()
                && self.operation() == OffsetOperation::SolidOffset
                && brep_is_manifold_solid(original)?
                && super::cavity::hollow_lost_beside_a_wall(
                    kernel,
                    original,
                    self.shell_faces(),
                    self.offset_distance().abs(),
                    self.approximation_tol_3d(),
                    &result,
                )?
            {
                let what = crate::error::offset::Unsoundness::NotManifoldSolid;
                return Err(Failure::new(OP_EXTENDED, OffsetFailure::Unsound { what }).into_error());
            }
            let _ = self.take_offset_brep();
            Ok(result)
        })?
    }

    /// (not upstream, solidcraft#32440) Points of the faces of an inset's merged offset `merged`
    /// that have one region on both sides, which `make_manifold` drops
    /// ([`crate::offset::wall_room::piece_points`]). None for another operation.
    ///
    /// # Errors
    ///
    /// Those of the topology and of the points.
    fn dropped_pieces(
        &self,
        kernel: &Kernel,
        merged: &mut Brep,
    ) -> Result<Vec<crate::math::Point3>> {
        let mut points = Vec::new();
        if !(self.inset() && self.operation() == OffsetOperation::SolidOffset) {
            return Ok(points);
        }
        for f in bp1::faces(merged, None)? {
            let (Some(one), Some(other)) = crate::topology::face::p2::faceuses(merged, f)? else {
                continue;
            };
            let region = |u: FaceuseId| -> Result<Option<RegionId>> {
                let shell = merged.faceuse(u)?.shell;
                Ok(shell
                    .map(|s| merged.shell(s))
                    .transpose()?
                    .and_then(|s| s.region))
            };
            if region(one)? == region(other)? {
                points.extend(crate::offset::wall_room::piece_points(kernel, merged, f)?);
            }
        }
        Ok(points)
    }

    /// WR-667 (tangency-labs/smlib@37af643): the finite regions of an inset's merged offset
    /// `result` that are cavity ([`super::cavity::RegionSides::is_cavity`]), the regions an
    /// inset keeps; `None` (every finite region kept) for an outset, an operation other than a
    /// solid offset, or when every finite region or none is cavity. Where the body is no
    /// thicker than the wall, or an offset reaches past a corner of the body, two
    /// offsets cross and the merge closes a region between them that is no
    /// cavity: its faces have no body face the wall behind them, or have one ahead.
    ///
    /// In a shell only a choice between two or more finite regions can select anything: with
    /// one, `make_manifold` keeps it whether it is cavity or not (a lone cavity region is every
    /// region; a lone other region leaves no cavity to keep), so the body's point solves are
    /// not run for it, nor the live classification whose trims, caches and tolerance growth
    /// they would leave on `result`.
    ///
    /// The merged inset of a whole solid (no open face) also leaves out every region proved
    /// turned inside out ([`super::cavity::RegionSides::turned`], solidcraft#39494), a lone one
    /// among them; the list is empty where no other region is there: nothing is left of the
    /// body. A lone region is read on a copy of `result`, which stays as the merge made it, and
    /// one that cannot be read is kept.
    ///
    /// # Errors
    ///
    /// Those of the body's point-solve cache and of the classification (SER).
    fn inset_cavities(
        &self,
        kernel: &mut Kernel,
        original: &mut Brep,
        result: &mut Brep,
    ) -> Result<Option<Vec<RegionId>>> {
        if !(self.inset() && self.operation() == OffsetOperation::SolidOffset) {
            return Ok(None);
        }
        let infinite = result.infinite_region();
        let finite: Vec<RegionId> = bp1::regions(result, None)?
            .into_iter()
            .filter(|&region| Some(region) != infinite)
            .collect();
        let whole = !self.shell_cavity
            && self.shell_faces().is_empty()
            && self.merge_results()
            && brep_is_manifold_solid(original)?;
        let wall = self.offset_distance();
        if let &[lone] = finite.as_slice() {
            if !whole {
                return Ok(None);
            }
            let sides = crate::error::ignored((|| {
                let mut copy = result.clone_for_trial()?;
                let cache = super::p1::make_original_brep_cache(kernel, original)?;
                super::cavity::region_sides(kernel, original, &cache, &mut copy, lone, wall)
            })())?;
            return Ok(sides
                .is_some_and(super::cavity::RegionSides::turned)
                .then(Vec::new));
        }
        if finite.is_empty() {
            return Ok(None);
        }
        let cache = super::p1::make_original_brep_cache(kernel, original)?;
        let mut cavities = Vec::new();
        let mut unknown = Vec::new();
        let mut turned = false;
        for region in finite {
            let sides =
                super::cavity::region_sides(kernel, original, &cache, result, region, wall)?;
            if whole && sides.turned() {
                turned = true;
            } else if sides.is_cavity() {
                cavities.push(region);
            } else {
                unknown.push(region);
            }
        }
        Ok(if cavities.is_empty() {
            turned.then_some(unknown)
        } else {
            (turned || !unknown.is_empty()).then_some(cavities)
        })
    }

    /// Not upstream (WR-346): whether the face of original edge use `radial` collapsed.
    fn radial_collapsed_face(&self, original: &Brep, radial: EdgeuseId) -> Result<Option<FaceId>> {
        Ok(eu::face(original, radial)?.filter(|&f| self.is_collapsed_face(f)))
    }

    /// Not upstream (solidcraft#13704): the side walls of the open edges of a sheet's
    /// collapsed faces ([`OffsetExecutive::open_collapsed_faces`]), each the cone over the
    /// edge to the one point its offset closes on ([`Self::apex_of_open_collapsed_edge`]),
    /// built after the other side walls, whose offset edges give that point. An edge with
    /// no such point leaves the thickened sheet open along it: refused as the collapse it
    /// is, naming the distance asked for (negative, as this is an inset, where the
    /// executive holds its size) and the face's radius.
    ///
    /// # Errors
    ///
    /// [`OffsetFailure::Collapses`] for an edge with no apex or whose wall cannot be built;
    /// cancellation.
    fn side_walls_to_apexes(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        mapped: &[EdgeuseId],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        for face in self.open_collapsed_faces.clone() {
            let refused = |kernel: &Kernel, original: &Brep, this: &Self| {
                let displacement = this
                    .collapsed_displacements
                    .iter()
                    .find(|&&(f, _)| f == face)
                    .map(|&(_, d)| d);
                collapses(
                    kernel,
                    original,
                    face,
                    -this.offset_distance(),
                    displacement,
                )
            };
            for edge in crate::topology::face::p4::edges(original, face, None, false, None)? {
                kernel.check_cancelled(OP_EXTENDED)?;
                if !eu::edge_is_lamina(original, edge)? {
                    continue;
                }
                let Some(apex) = self.apex_of_open_collapsed_edge(original, face, edge, mapped)?
                else {
                    return Err(refused(kernel, original, self));
                };
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                match self.build_side_wall_to_apex(
                    kernel,
                    original,
                    edge,
                    apex,
                    Some(&mut NotifyState::from_kernel_stores(&mut stores)),
                ) {
                    Ok(()) => {}
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => return Err(refused(kernel, original, self)),
                }
            }
        }
        Ok(())
    }

    /// Not upstream (solidcraft#36969): the side wall at a cone's tip on a sheet's rim. The
    /// tip has no edge, but its offset is one: the arc its normals sweep out, which the
    /// offset face holds as the image of the line closing its UV loop at the pole. The
    /// wall is ruled from that arc to the tip, so it shares the arc with the offset face
    /// and its two straight ends with the side walls of the rim edges beside the tip.
    ///
    /// Only where the offset moves the cone's apex away from the face; the other way the
    /// offset folds, and nothing is added. Nor at a tip with no open edge (a whole turn's,
    /// which is capped with a sphere), nor where the offset face has no such arc.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the cones' apexes and a wall that is a defect;
    /// cancellation.
    #[allow(clippy::too_many_lines)] // one walk round each cone face, then its walls
    fn side_walls_at_cone_tips(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        use crate::math::Point2;
        use crate::surface::surface::SurfaceKind;
        use crate::topology::edge;
        if self.operation() == OffsetOperation::LocalOperation {
            return Ok(());
        }
        let tol = original.tolerance();
        for faceuse in self.faceuse_to_faces.all_firsts() {
            kernel.check_cancelled(OP_EXTENDED)?;
            let Some(source) = original.faceuse(faceuse)?.face else {
                continue;
            };
            let Some((apex, far)) = cone_tip_on_rim(kernel, original, source)? else {
                continue;
            };
            let mut arcs = Vec::new();
            for made in self.faceuse_to_faces.seconds(faceuse) {
                let offset = self.required_offset_brep()?;
                let Some(SurfaceKind::Cone(moved)) =
                    face::surface(offset, made)?.map(crate::surface::surface::Surface::kind)
                else {
                    continue;
                };
                if (moved.apex(kernel)?.point - apex).dot(far - apex) >= 0.0 {
                    continue;
                }
                for e in crate::topology::face::p4::edges(offset, made, None, false, None)? {
                    if !eu::edge_is_lamina(offset, e)? {
                        continue;
                    }
                    for u in edge::edgeuses(offset, e, None, None)? {
                        if eu::face(offset, u)? != Some(made) {
                            continue;
                        }
                        let end = |t: f64| -> Result<Point2> {
                            let uv = crate::topology::edgeuse::p3::normalized_evaluate_read_only(
                                kernel, offset, u, t, true, false,
                            )?
                            .point;
                            Ok(Point2::new(uv.x, uv.y))
                        };
                        if face::uv_line_at_pole(
                            kernel,
                            original,
                            source,
                            end(0.0)?,
                            end(1.0)?,
                            tol,
                        ) {
                            if let Some(curve) = edge::curve(offset, e)? {
                                arcs.push((curve.clone(), edge::interval(offset, e)?));
                            }
                            break;
                        }
                    }
                }
            }
            for (curve, interval) in arcs {
                // As for the rim walls, only a defect is passed on: without this wall the
                // arc stays open, and a caller that needs a closed solid refuses the result.
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                super::p1::ignored_unless_defect(self.build_wall_to_point(
                    kernel,
                    &curve,
                    interval,
                    apex,
                    Some(&mut NotifyState::from_kernel_stores(&mut stores)),
                ))?;
            }
        }
        Ok(())
    }

    /// Not upstream (solidcraft#13704): the one point the offset of `edge`, an open edge of
    /// the collapsed face `face`, closes on, if there is one:
    /// - a sphere's face moved to its centre (not past it: past it, the sphere's turned
    ///   offset bounds the solid, which no wall to a point closes): the centre;
    /// - else the corner where the offsets of the open edges beside it end, at both of its
    ///   ends (the faces beside the collapsed face are mated across it, so their offsets
    ///   meet in one point at its open edge): that corner, where every such offset edge ends
    ///   within ten times the approximation tolerance (or the body's, the larger) of it.
    ///
    /// `None` otherwise: an open edge with no other open edge at an end, offset edges ending
    /// apart, or an offset edge that cannot be read.
    fn apex_of_open_collapsed_edge(
        &self,
        original: &Brep,
        face: FaceId,
        edge: EdgeId,
        mapped: &[EdgeuseId],
    ) -> Result<Option<crate::math::Point3>> {
        let tol = 10.0 * self.approximation_tol_3d().abs().max(original.tolerance());
        if let Some(crate::surface::surface::SurfaceKind::Sphere(sphere)) = original
            .face(face)?
            .surface
            .as_ref()
            .map(crate::surface::surface::Surface::kind)
        {
            return Ok((self.offset_distance().abs() <= sphere.radius + tol)
                .then(|| sphere.base.position().origin()));
        }
        let (Some(start), Some(end)) = (
            crate::topology::edge::start_vertex(original, edge)?,
            crate::topology::edge::end_vertex(original, edge)?,
        ) else {
            return Ok(None);
        };
        let Ok(offset) = self.required_offset_brep() else {
            return Ok(None);
        };
        let mut corners: Vec<crate::math::Point3> = Vec::new();
        // (whether an offset corner was found at the collapsed edge's start, and at its end)
        let mut seen = (false, false);
        for &edgeuse in mapped {
            let Some(other) = eu::edge(original, edgeuse)? else {
                continue;
            };
            if other == edge
                || !eu::edge_is_lamina(original, other)?
                || eu::face(original, edgeuse)?.is_some_and(|f| self.is_collapsed_face(f))
            {
                continue;
            }
            let (Some(os), Some(oe)) = (
                crate::topology::edge::start_vertex(original, other)?,
                crate::topology::edge::end_vertex(original, other)?,
            ) else {
                continue;
            };
            // (whether at the collapsed edge's start, whether at this edge's start)
            let mut at: Vec<(bool, bool)> = Vec::new();
            for (first, v) in [(true, start), (false, end)] {
                if v == os {
                    at.push((first, true));
                }
                if v == oe {
                    at.push((first, false));
                }
            }
            if at.is_empty() {
                continue;
            }
            let Some(offset_edgeuse) = self.offset_edgeuse(edgeuse) else {
                return Ok(None);
            };
            let Some(offset_edge) = eu::edge(offset, offset_edgeuse)? else {
                return Ok(None);
            };
            let (Some(ns), Some(ne)) = (
                crate::topology::edge::start_vertex(offset, offset_edge)?,
                crate::topology::edge::end_vertex(offset, offset_edge)?,
            ) else {
                return Ok(None);
            };
            // the offset edge runs the way its original does where their chords agree
            let (p0, p1) = (original.vertex(os)?.point, original.vertex(oe)?.point);
            let (q0, q1) = (offset.vertex(ns)?.point, offset.vertex(ne)?.point);
            let along = (p1 - p0).dot(q1 - q0);
            if along.abs() <= tol * tol {
                return Ok(None);
            }
            for (first, at_start) in at {
                let corner = if at_start == (along > 0.0) { q0 } else { q1 };
                if first {
                    seen.0 = true;
                } else {
                    seen.1 = true;
                }
                corners.push(corner);
            }
        }
        let Some(&first) = corners.first() else {
            return Ok(None);
        };
        if !(seen.0 && seen.1) || corners.iter().any(|c| c.distance(first) > tol) {
            return Ok(None);
        }
        Ok(Some(first))
    }

    /// Not upstream (WR-346): squeezes out the offset edge of original edge use
    /// `edgeuse` along a collapsed face's end, which the mating shrank to a corner; the
    /// pair leaves the edge use map. `false` (nothing done) when it has no single offset
    /// edge or its ends are not within ten edge tolerances.
    fn squeeze_collapsed_end_edge(
        &mut self,
        kernel: &mut Kernel,
        edgeuse: EdgeuseId,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<bool> {
        let Some(offset_edgeuse) = self.offset_edgeuse(edgeuse) else {
            return Ok(false);
        };
        let mut offset = present(self.take_offset_brep(), OP_EXTENDED, NO_OFFSET)?;
        let status = self.squeeze_collapsed_end_edge_in(
            kernel,
            &mut offset,
            edgeuse,
            offset_edgeuse,
            notifications,
        );
        self.set_offset_brep(offset);
        status
    }

    /// Collapses redundant seam-split rail edges on unmated offset sheets for eliminated
    /// spherical strips (`#34026`), merging each two-valent seam vertex into the adjacent
    /// corner vertex so the kept rail spans the full side before mating across the strip.
    fn squeeze_eliminated_strip_extras(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        mapped: &[EdgeuseId],
        marked: &mut BTreeSet<EdgeuseId>,
        squeezed: &mut BTreeSet<EdgeuseId>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let extras = self.eliminated_strip_extras.clone();
        let mut offset = present(self.take_offset_brep(), OP_EXTENDED, NO_OFFSET)?;
        let status: Result<()> = (|| {
            for (kept_orig, extra_orig) in extras {
                kernel.check_cancelled(OP_EXTENDED)?;
                let mut kept_eu = None;
                let mut extra_eu = None;
                for &u in mapped {
                    let Some(e) = eu::edge(original, u)? else {
                        continue;
                    };
                    if e == kept_orig {
                        kept_eu = Some(u);
                    } else if e == extra_orig {
                        extra_eu = Some(u);
                    }
                }
                let (Some(kept_eu), Some(extra_eu)) = (kept_eu, extra_eu) else {
                    continue;
                };
                let (Some(off_kept_eu), Some(off_extra_eu)) =
                    (self.offset_edgeuse(kept_eu), self.offset_edgeuse(extra_eu))
                else {
                    continue;
                };
                let (Some(off_kept_e), Some(off_extra_e)) = (
                    eu::edge(&offset, off_kept_eu)?,
                    eu::edge(&offset, off_extra_eu)?,
                ) else {
                    continue;
                };
                let k0 = crate::topology::edge::start_vertex(&offset, off_kept_e)?;
                let k1 = crate::topology::edge::end_vertex(&offset, off_kept_e)?;
                let Some(e0) = crate::topology::edge::start_vertex(&offset, off_extra_e)? else {
                    continue;
                };
                let Some(e1) = crate::topology::edge::end_vertex(&offset, off_extra_e)? else {
                    continue;
                };
                if e0 == e1 {
                    continue;
                }
                // Keep the vertex NOT shared with the kept rail edge (the outer corner vertex),
                // collapsing the intermediate 2-valent seam vertex into it.
                let keep_vertex = if k0 == Some(e0) || k1 == Some(e0) {
                    e1
                } else if k0 == Some(e1) || k1 == Some(e1) {
                    e0
                } else {
                    continue;
                };
                self.edgeuse_to_edgeuses
                    .remove_pair(extra_eu, off_extra_eu)?;
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                    kernel,
                    |kernel, env| {
                        crate::topology::brep::p3::squeeze_edge(
                            kernel,
                            &mut offset,
                            env,
                            off_extra_e,
                            keep_vertex,
                        )
                    },
                )?;
                squeezed.insert(extra_eu);
                marked.insert(extra_eu);
                marked.insert(input_edgeuse_mate(original, extra_eu, OP_EXTENDED)?);
            }
            Ok(())
        })();
        self.set_offset_brep(offset);
        status
    }

    pub(super) fn squeeze_collapsed_end_edge_in(
        &mut self,
        kernel: &mut Kernel,
        offset: &mut Brep,
        edgeuse: EdgeuseId,
        offset_edgeuse: EdgeuseId,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<bool> {
        let Some(offset_edge) = eu::edge(offset, offset_edgeuse)? else {
            return Ok(false);
        };
        let v1 = present(
            crate::topology::edge::start_vertex(offset, offset_edge)?,
            OP_EXTENDED,
            EDGE_NO_VERTEX,
        )?;
        let v2 = present(
            crate::topology::edge::end_vertex(offset, offset_edge)?,
            OP_EXTENDED,
            EDGE_NO_VERTEX,
        )?;
        if v1 == v2
            || offset.vertex(v1)?.point.distance(offset.vertex(v2)?.point)
                > 10.0 * offset.edge(offset_edge)?.tolerance
        {
            return Ok(false);
        }
        self.edgeuse_to_edgeuses
            .remove_pair(edgeuse, offset_edgeuse)?;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |kernel, env| {
            crate::topology::brep::p3::squeeze_edge(kernel, offset, env, offset_edge, v1)
        })?;
        Ok(true)
    }

    /// (not upstream) Refuses, before anything is built, an offset distance the model
    /// cannot resolve: one that is not a finite length of at least `original`'s B-rep
    /// tolerance, the distance below which the model does not tell two points apart (an
    /// offset that close lies within tolerance of the face it comes from). HANG-53:
    /// upstream spends tens of seconds subdividing its offset surfaces toward a distance
    /// of `1e-300`.
    ///
    /// Then refuses a tolerance no B-rep can hold for the offset B-rep: the approximation
    /// tolerance's magnitude (`allocate_offset_brep` sets it, as upstream's
    /// `SetTolerance(GetThisApproxTol3d())`) when nonzero but at or below `SM_EFF_ZERO`.
    /// `ValidatePointers` test 0 needs a tolerance above it, and double arithmetic leaves
    /// edges and vertices farther than that from their faces. Upstream builds on it
    /// (WR-749): an invalid body, or SIGSEGV when the face build then fails (UB-291,
    /// #2393). An exact zero still takes the automatic tolerance.
    ///
    /// # Errors
    ///
    /// [`OffsetFailure::DistanceUnresolved`] naming the distance and the tolerance, or
    /// [`OffsetFailure::ToleranceUnresolved`] naming the approximation tolerance, both of
    /// kind [`crate::error::ErrorKind::InvalidInput`].
    fn check_resolvable(&self, operation: &'static str, original: &Brep) -> Result<()> {
        let distance = self.offset_distance();
        let resolution = original.tolerance();
        if !(distance.is_finite() && distance >= resolution) {
            return Err(Failure::new(
                operation,
                OffsetFailure::DistanceUnresolved {
                    distance,
                    resolution,
                },
            )
            .into_error());
        }
        let tolerance = self.approximation_tol_3d();
        if tolerance != 0.0 && tolerance.abs() <= crate::math::EFF_ZERO {
            return Err(
                Failure::new(operation, OffsetFailure::ToleranceUnresolved { tolerance })
                    .into_error(),
            );
        }
        Ok(())
    }

    /// (not upstream, solidcraft#18301) In a local operation, the vertices where a moved
    /// face's loops touch split into one per fan of faces
    /// ([`crate::topology::brep::vertex_fans::split_moved_face_pinches`]), the move at a
    /// vertex the distance from it to the face's new surface (a point drop; a drop that
    /// finds nothing reads as no move, which keeps the vertex). (#24992) A touch whose walls
    /// on both sides (a wall the operation moves too: its new surface) pass within the
    /// vertex's tolerance of the point of the new surface nearest the vertex is kept whole,
    /// and noted (`kept_pinches`) for the edges' trims. (not upstream) Then the same on the
    /// faces that keep their surfaces, where a moved face takes one side's corner off the
    /// vertex and leaves the other's on it
    /// ([`crate::topology::brep::vertex_fans::split_kept_face_pinches`]).
    ///
    /// # Errors
    ///
    /// Those of the split and of the drops and extensions other than finding no point or
    /// an extension refused.
    fn split_moved_face_pinches(&mut self, kernel: &Kernel, original: &mut Brep) -> Result<()> {
        // the point of `surface` nearest `p` (a drop over its natural domain); `None` where
        // the drop finds none
        fn nearest_on(
            k: &Kernel,
            surface: &crate::surface::surface::Surface,
            p: crate::math::Point3,
        ) -> Result<Option<crate::math::Point3>> {
            use crate::surface::surface::p4::NoObject;
            use crate::surface::surface::p5::DropPointOptions;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            match surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default()) {
                Ok(dropped) if dropped.success => {
                    Ok(Some(surface.evaluate_point(k, dropped.result_uv)?))
                }
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Ok(_) | Err(_) => Ok(None),
            }
        }
        use crate::surface::surface::p4::NoObject;
        use crate::surface::surface::p5::DropPointOptions;
        let moved: Vec<FaceId> = self
            .local_faces
            .iter()
            .copied()
            .filter(|f| self.moved_faces.contains(f))
            .collect();
        if moved.is_empty() {
            return Ok(());
        }
        let surfaces = &self.local_surfaces;
        let faces = &self.local_faces;
        let round = &self.carries_round;
        let mut moves = |k: &Kernel, b: &Brep, f: FaceId, v: VertexId| -> Result<f64> {
            let Some(surface) = faces
                .iter()
                .position(|&g| g == f)
                .and_then(|i| surfaces.get(i))
            else {
                return Ok(0.0);
            };
            let p = crate::topology::vertex::point(b, v)?;
            let domain = surface.natural_uv_domain_if_built();
            match surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default()) {
                Ok(dropped) if dropped.success && dropped.gap.is_finite() => Ok(dropped.gap),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Ok(_) | Err(_) => Ok(0.0),
            }
        };
        // (#24992) whether the point of the new surface nearest the vertex lies on every wall
        // across the touch, each extended as the executive extends it far enough to reach
        // that point (a wall that stays: the face slides along it; a wall moved too: its new
        // surface); the vertices where it does
        let mut met: Vec<VertexId> = Vec::new();
        let mut walls_meet =
            |k: &Kernel, b: &Brep, f: FaceId, v: VertexId, walls: &[FaceId]| -> Result<bool> {
                let Some(surface) = faces
                    .iter()
                    .position(|&g| g == f)
                    .and_then(|i| surfaces.get(i))
                else {
                    return Ok(false);
                };
                let p = crate::topology::vertex::point(b, v)?;
                let Some(foot) = nearest_on(k, surface, p)? else {
                    return Ok(false);
                };
                let tolerance = b.vertex(v)?.tolerance;
                let margin = 2.0 * foot.distance(p);
                for &g in walls {
                    // (#25285 review) a wall the operation moves too is checked on its new
                    // surface, the one the result uses, not on the one it leaves
                    let given = faces
                        .iter()
                        .position(|&h| h == g)
                        .and_then(|i| surfaces.get(i));
                    let wall = match given {
                        Some(new) if moved.contains(&g) => new,
                        _ => match crate::topology::face::p2::surface(b, g)? {
                            Some(own) => own,
                            None => return Ok(false),
                        },
                    };
                    let extended =
                        match super::reach::carried_on_by_margin(k, wall, margin, round, &[]) {
                            Ok(extended) => extended,
                            Err(e) if e.is_unported_or_cancelled() => return Err(e),
                            Err(_) => return Ok(false),
                        };
                    let Some(on) = nearest_on(k, &extended, foot)? else {
                        return Ok(false);
                    };
                    if !crate::geom::tol::within_contact_tol(
                        on.distance(foot),
                        tolerance,
                        foot.max_dimension(),
                    ) {
                        return Ok(false);
                    }
                }
                met.push(v);
                Ok(true)
            };
        crate::topology::brep::vertex_fans::split_moved_face_pinches(
            kernel,
            original,
            &moved,
            &mut moves,
            &mut walls_meet,
        )?;
        self.kept_pinches.extend(met);
        // (not upstream) a face that keeps its surface, whose outline touches itself at a
        // vertex where a moved face takes one side's corner off the vertex and leaves the
        // other's on it (a boss's wall moved in, beside a notch's corner): the vertex is split
        // there too, one per fan (`split_kept_face_pinches`)
        let kept: Vec<FaceId> = faces
            .iter()
            .copied()
            .filter(|f| !moved.contains(f))
            .collect();
        let mut parts = |k: &Kernel, b: &Brep, v: VertexId, sides: [&[FaceId]; 2]| {
            let tolerance = b.vertex(v)?.tolerance;
            let mut moves_side = [false; 2];
            for (side, moves_it) in sides.iter().zip(&mut moves_side) {
                for &g in *side {
                    if moved.contains(&g) && moves(k, b, g, v)?.abs() > tolerance {
                        *moves_it = true;
                    }
                }
            }
            Ok(moves_side[0] != moves_side[1])
        };
        crate::topology::brep::vertex_fans::split_kept_face_pinches(
            kernel, original, &kept, &mut parts,
        )?;
        Ok(())
    }

    fn allocate_offset_brep(
        &mut self,
        kernel: &Kernel,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let mut temporary = Brep::new_with_infinite_region()?;
        temporary.set_key(notifications.result_brep.key);
        let region = present(temporary.infinite_region(), OP_SOLID, NEW_BREP_NO_REGION)?;
        // The empty constructor created this real topology record. Unlike source
        // records and the reserved B-rep key, it did not exist before this call.
        notifications
            .records
            .or_default((notifications.result_key_of)(EntityRef::Region(region)).key);
        // `SetTolerance(GetThisApproxTol3d())`: the `SmZoneTol3d` argument takes fabs, and
        // a zero then becomes `SM_ZONE_TOL_3D` times the empty B-rep's box size (1)
        crate::topology::brep::p2::set_tolerance(
            kernel,
            &mut temporary,
            self.approximation_tol_3d().abs(),
            true,
            true,
        )?;
        // SmOffsetExecutive.cpp:437 / 1073, after constructing the temporary.
        temporary.set_editing_enabled(true);
        self.set_offset_brep(temporary);
        Ok(())
    }

    fn copy_shell_face_prefix(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        id: FaceId,
        extended: bool,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<Vec3>> {
        let operation = if extended { OP_EXTENDED } else { OP_SOLID };
        // Both the 3D and UV outputs are requested, in this order, upstream.
        let curves =
            face::create_curves_from_face(kernel, original, id, OrientType::Same, true, true)?;
        // DoSolidOffset reuses this `sLoopPoints` array for its vertex caps.
        let loop_points = curves.loop_points.clone();
        let source_face = original.face(id)?;
        let Some(source_surface) = source_face.surface.as_ref() else {
            return Err(failed(
                operation,
                OffsetFailure::FaceHasNoSurface { face: id },
            ));
        };
        let surface = source_surface.copy_and_add_analytics(kernel)?;
        let input = FaceCurvesInput {
            loops: curves
                .curve_loops
                .into_iter()
                // each count is the length of a list in memory (`len() as u64`)
                .map(|count| count as usize)
                .collect(),
            curves_3d: curves
                .curves_3d
                .map(|curves| curves.into_iter().map(Some).collect()),
            uv_curves: curves.uv_curves,
            orientations: curves.curve_orients,
            loop_points: curves.loop_points,
        };
        let mut temporary = present(self.take_offset_brep(), operation, NO_OFFSET)?;
        let region = temporary.infinite_region();
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        let made = make_face_with_curves_with_kernel_context(
            kernel,
            &mut temporary,
            region,
            input,
            surface,
            &source_face.uv_domain,
            OrientType::Same,
            None,
            &|face| (notifications.result_key_of)(EntityRef::Face(face)),
            &mut stores,
        );
        self.set_offset_brep(temporary);
        let made = made?;
        let new_face = present(made.face, operation, NO_NEW_FACE)?;
        if extended {
            // cpp:1194: Copy notifies the original face with the new result face.
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of: notifications.original_key_of,
            };
            crate::error::ignore_status(NotifyState::from_kernel_stores(&mut stores).with_env(
                kernel,
                |env| {
                    crate::topology::face::p3::notify(
                        original,
                        id,
                        env,
                        None,
                        NotifyOperation::Copy,
                        [
                            Some((notifications.result_key_of)(EntityRef::Face(new_face))),
                            None,
                            None,
                        ],
                    )
                },
            ))?;
        }
        let mut faceuse = input_upward_faceuse(original, id, operation)?;
        let shell = input_faceuse_shell(original, faceuse, operation)?;
        let region = eu::shell_region(original, shell)?;
        let use_mate = if extended {
            region != original.infinite_region()
        } else {
            !region_is_void(original, input_shell_region(region, shell, operation)?)?
        };
        if use_mate {
            faceuse = input_faceuse_mate(original, faceuse, operation)?;
        }
        // cpp:1196–1207 applies inset only to extended copied faces.
        if extended && self.inset() {
            faceuse = input_faceuse_mate(original, faceuse, operation)?;
        }
        // cpp:498–506: copied rounded faces do not apply inset.
        self.relate_faceuse(faceuse, new_face);
        self.map_edgeuses_with_kernel_context(
            kernel,
            original,
            faceuse,
            new_face,
            &mut NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of: notifications.original_key_of,
            },
            notifications.result_key_of,
        )?;
        Ok(loop_points)
    }

    /// Not upstream (solidcraft#29963): records the bands of revolution of `original` whose
    /// inset by the offset distance is empty between their two neighbours
    /// (`eliminated_strip::band`: a cone between a plane and a cylinder about one axis, a
    /// rim's chamfer), as a local operation's closed bands are ([`Self::set_eliminated_bands`]):
    /// they get no offset face and their neighbours' offsets are mated across them, each arc
    /// of one side with the arc over the same angles on the other (`band_pairs`, which first
    /// splits each side where only the other has a vertex). A band whose sides do not come
    /// out in matching arcs, or beside another such band, is offset as any other face.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the surface evaluations and the edge splits.
    fn eliminate_closed_bands(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let unmoved = self.shell_faces().to_vec();
        let mut found: Vec<(FaceId, [FaceId; 2])> = Vec::new();
        for face in bp1::faces(original, None)? {
            if unmoved.contains(&face) {
                continue;
            }
            if let Some(beside) = super::eliminated_strip::band(
                kernel,
                original,
                face,
                self.offset_distance(),
                self.tangency_tol_degrees(),
                &unmoved,
            )? {
                found.push((face, beside));
            }
        }
        let mut bands: Vec<EliminatedBand> = Vec::new();
        for &(face, beside) in &found {
            // two bands that close beside each other are not decided here
            if beside.iter().any(|n| found.iter().any(|(f, _)| f == n)) {
                continue;
            }
            if let Some(pairs) = crate::topology::brep::local_operation::band_pairs(
                kernel,
                original,
                face,
                beside,
                notifications,
            )? {
                bands.push(EliminatedBand {
                    face,
                    beside,
                    pairs,
                });
            }
        }
        self.set_eliminated_bands(&bands);
        Ok(())
    }

    /// Not upstream (solidcraft#38034): records the opposite rails ([`Self::band_opposites`]) of
    /// each round of `original` that runs whole round an axis (`eliminated_strip::ring_round`: a
    /// cup's bottom edge) and that the inset by the offset distance collapses. Its neighbours'
    /// offsets are mated across it, arc by arc, and each neighbour's seam cuts its own rail: the
    /// rails are cut at the same angles first (`band_pairs`). With the seam of one neighbour
    /// turned (`shell_seams`), that rail has two arcs and the other one, and no arc has a single
    /// opposite: such a round was refused as one that cannot be bridged. One with a single arc
    /// on each rail needs no record and gets none.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the surface evaluations, the round's inset and the edge
    /// splits, and a cancelled kernel's.
    fn pair_ring_rounds(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let unmoved = self.shell_faces().to_vec();
        let (wall, tangency) = (self.offset_distance(), self.tangency_tol_degrees());
        for face in bp1::faces(original, None)? {
            kernel.check_cancelled(OP_EXTENDED)?;
            if unmoved.contains(&face) || self.is_collapsed_face(face) {
                continue;
            }
            let Some(beside) =
                super::eliminated_strip::ring_round(kernel, original, face, tangency, &unmoved)?
            else {
                continue;
            };
            if beside.iter().any(|&f| self.is_collapsed_face(f))
                || inset_surface(kernel, original, face, wall, self.approximation_tol_3d())?
                    .is_some()
            {
                continue;
            }
            let pairs = crate::topology::brep::local_operation::band_pairs(
                kernel,
                original,
                face,
                beside,
                notifications,
            )?;
            for (a, b) in pairs.into_iter().flatten() {
                self.band_opposites.insert(a, b);
                self.band_opposites.insert(b, a);
            }
        }
        Ok(())
    }

    /// (not upstream, #31521) The surface face `face`'s offset is built on instead of `new`,
    /// its offset surface, where `face` is part of a turn of a cone and the apex of `new` has
    /// passed the image `S + d n` of one of its arcs (the small rim of the cone at a chamfered
    /// tray's rounded corner, offset by more than `√2` times the rim's radius): the arc lifts
    /// onto no surface there, so the face would be built without it and its neighbour left
    /// unmated. The face's own cone moved along its axis is the same cone and holds every edge
    /// (`moved_cone_past_its_apex`), but each arc is carried along the axis and not along the
    /// normal: it is taken only where the offset of the face across every arc cuts it
    /// ([`Self::cuts_cone`]), so that each edge ends where the new surfaces meet. `None`
    /// elsewhere, and `new` is used: on a whole turn, whose rim is a closed edge the face does
    /// without (its neighbour's offset cuts the cone anew or misses it), and where the arcs
    /// past the apex border no face (a sheet's rim: the offset ends in its apex) or one whose
    /// offset cuts the cone by itself.
    ///
    /// # Errors
    ///
    /// [`OffsetFailure::EdgeVanishes`] for an arc past the apex whose other face's offset does
    /// not cut the cone: built without it, the solid would close without that face. Those of
    /// the topology queries, the closure test, the cones' apexes, the neighbours' offset
    /// surfaces and `moved_cone_past_its_apex`.
    #[allow(clippy::too_many_lines)] // one walk round the face, then its answer
    fn part_cone_past_its_apex(
        &self,
        kernel: &Kernel,
        original: &Brep,
        face: FaceId,
        new: &crate::surface::surface::Surface,
    ) -> Result<Option<crate::surface::surface::Surface>> {
        use crate::math::EFF_ZERO;
        use crate::nurbs::b_spline_surface::p1::SurfParamType;
        use crate::surface::surface::SurfaceKind;
        use crate::topology::brep::local_operation::moved_cone_past_its_apex;
        use crate::topology::edge;

        let Some(own) = face::surface(original, face)? else {
            return Ok(None);
        };
        let (SurfaceKind::Cone(cone), SurfaceKind::Cone(new_cone)) = (own.kind(), new.kind())
        else {
            return Ok(None);
        };
        let sweep = if cone.rev().swap_uv() {
            SurfParamType::V
        } else {
            SurfParamType::U
        };
        let domain = &original.face(face)?.uv_domain;
        let (apex, new_apex) = (cone.apex(kernel)?, new_cone.apex(kernel)?);
        if apex.is_cylinder
            || new_apex.is_cylinder
            || own.is_closed(kernel, domain, sweep, None, false)?.0
            || domain.is_contained_by(&new.natural_uv_domain_with_nurb(kernel)?, EFF_ZERO)
        {
            return Ok(None);
        }
        let Some(equation) = cone_equation(new) else {
            return Ok(None);
        };
        let tol = original.tolerance();
        // along the rulings, how far the apex ran past the arcs' images
        let passed = new_apex.point.distance(apex.point)
            / (1.0 + equation.tan_angle * equation.tan_angle).sqrt();
        let mut tangent_sides = 0;
        let mut arcs: Vec<(EdgeId, Option<FaceId>, f64)> = Vec::new();
        for e in crate::topology::face::p4::edges(original, face, None, false, None)? {
            let across = match edge::faces(original, e, None)?[..] {
                [f, g] if f == face && g != face => Some(g),
                [g, f] if f == face && g != face => Some(g),
                _ => None,
            };
            let (Some(v), Some(w)) = (
                edge::start_vertex(original, e)?,
                edge::end_vertex(original, e)?,
            ) else {
                return Ok(None);
            };
            let (v, w) = (
                original.vertex(v)?.point - apex.point,
                original.vertex(w)?.point - apex.point,
            );
            // a ruling runs along itself, free or along its neighbour
            if v.cross(w).length() <= tol * v.length().max(w.length()) {
                let side = match across {
                    Some(g) => face::surface(original, g)?.and_then(plane_equation),
                    None => None,
                };
                if side.is_some_and(|(at, n)| n.dot(apex.point - at).abs() <= tol) {
                    tangent_sides += 1;
                }
            } else {
                arcs.push((e, across, v.length().min(w.length())));
            }
        }
        let mut cut = true;
        let mut lost = None;
        for (e, across, along) in arcs {
            let cuts = match across {
                Some(g) => self.cuts_cone(kernel, original, e, g, &equation, tangent_sides == 2)?,
                None => false,
            };
            cut &= cuts;
            if along <= passed + tol && across.is_some() && !cuts {
                lost = lost.or(Some(e));
            }
        }
        if let Some(e) = lost {
            return Err(Failure::new(
                OP_EXTENDED,
                OffsetFailure::EdgeVanishes {
                    edge: Some(e),
                    face: None,
                },
            )
            .into_error());
        }
        if !cut {
            return Ok(None);
        }
        // a chamfer's cone offsets as its net does, keeping no definition
        // (`Surface::create_offset_surface`): so it moves
        let mut own = own.clone();
        own.clear_definition();
        moved_cone_past_its_apex(kernel, &own, new, domain, tol, true)
    }

    /// Not upstream (#31521): whether the offset of face `beside` (an open face itself, which
    /// stays) ends the offset `cone` of the face across its arc `arc`: a cylinder about the
    /// axis, or a plane across it that meets the cone short of its apex by more than the
    /// tolerance in radius, no vertex of the face as near the axis as the ring between that
    /// circle and the arc (the arc shrinking past one, a ring's inner rim, turns the face
    /// inside out). With `mitred`, the cone between two planes tangent to it, also a plane past
    /// the apex: the cone ends in it and the planes meet below (`step_gaps::cone_mitre`).
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of the neighbour's offset surface.
    fn cuts_cone(
        &self,
        kernel: &Kernel,
        original: &Brep,
        arc: EdgeId,
        beside: FaceId,
        cone: &ConeEquation,
        mitred: bool,
    ) -> Result<bool> {
        use crate::math::{Point3, EFF_ZERO_SQRT};
        use crate::surface::surface::SurfaceKind;
        use crate::topology::edge;

        let tol = original.tolerance();
        let surface = if self.shell_faces().contains(&beside) {
            face::surface(original, beside)?.cloned()
        } else {
            let creator = crate::offset::offset_geometry_creation::OffsetGeometryCreation::new(
                self.offset_distance(),
                self.approximation_tol_3d(),
            );
            let faceuse = select_offset_faceuse(original, beside, true, self.inset(), OP_EXTENDED)?;
            super::face::build(kernel, &creator, original, faceuse, true)?.0
        };
        let Some(surface) = surface else {
            return Ok(false);
        };
        let off_axis = |x: Point3| (x - cone.origin).cross(cone.axis).length();
        if let SurfaceKind::Cone(round) = surface.kind() {
            let apex = round.apex(kernel)?;
            let axis = round.rev().position().z_axis();
            return Ok(apex.is_cylinder
                && axis.cross(cone.axis).length() <= EFF_ZERO_SQRT
                && off_axis(apex.point) <= tol);
        }
        let Some((at, normal)) = plane_equation(&surface) else {
            return Ok(false);
        };
        if normal.cross(cone.axis).length() > EFF_ZERO_SQRT {
            return Ok(false);
        }
        let height = normal.dot(at - cone.origin) / normal.dot(cone.axis);
        let radius = cone.radius + cone.tan_angle * height;
        if radius <= tol && !mitred {
            return Ok(false);
        }
        let Some(end) = edge::start_vertex(original, arc)? else {
            return Ok(false);
        };
        let rim = off_axis(original.vertex(end)?.point);
        for e in crate::topology::face::p4::edges(original, beside, None, false, None)? {
            for v in [
                edge::start_vertex(original, e)?,
                edge::end_vertex(original, e)?,
            ]
            .into_iter()
            .flatten()
            {
                let r = off_axis(original.vertex(v)?.point);
                if radius - tol < r && r < rim - tol {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Not upstream (#42739): [`refuse_kept_past_axis`] over the faces of `result`, the merged
    /// extended offset, that offset faces of `original` on surfaces of revolution; nothing for a
    /// local operation (its faces' surfaces are given). The rounded offset
    /// ([`Self::do_solid_offset`]) does not call it: there a face is not extended, so its offset
    /// spans the face's own area, and a stretch of it past the axis is a fold that
    /// [`refuse_singular_or_folding_offset`] already refuses in [`Self::offset_face_prefix`] over
    /// that area.
    ///
    /// Each face is tied to the faces it offsets by a tag the merge carries
    /// ([`ids::OFFSET_REVOLVED_SOURCE`], read into [`OffsetExecutive::revolved_of_result`]), not
    /// by its surface: the faceuse-to-faces relation is cleared before the merge, and neither the
    /// surface's kind nor its content survives the way there. The extension before the merge
    /// carries an offset revolution on past the face as a B-spline, and the merge may recognise
    /// that as a revolution again, a new surface. Every source a face is tied to is decided, and
    /// the least wall over them all is named. A face of revolution with no tag is not decided
    /// here: it offsets no face on a surface of revolution.
    ///
    /// # Errors
    ///
    /// Those of [`refuse_kept_past_axis`].
    fn refuse_kept_past_axis_of_result(
        &self,
        kernel: &Kernel,
        original: &Brep,
        result: &Brep,
        operation: &'static str,
    ) -> Result<()> {
        if !self.local_faces.is_empty() {
            return Ok(());
        }
        let mut offsets: Vec<(FaceId, FaceuseId, Vec<FaceId>)> = Vec::new();
        for (f, sources) in &self.revolved_of_result {
            for &(face, faceuse) in sources {
                match offsets.iter_mut().find(|(_, u, _)| *u == faceuse) {
                    Some((_, _, made)) if made.contains(f) => {}
                    Some((_, _, made)) => made.push(*f),
                    None => offsets.push((face, faceuse, vec![*f])),
                }
            }
        }
        refuse_kept_past_axis(
            kernel,
            original,
            result,
            &offsets,
            self.offset_distance(),
            self.approximation_tol_3d() / 10.0,
            operation,
        )
    }

    /// Not upstream (T-5017): `refused`, the fold refusal of face `id`'s offset, naming the
    /// least largest wall over every face this offset offsets, not only over `id`'s, so that the
    /// wall it names is the one the body allows: the first face found folding is not always the
    /// one that curves tightest (two strips of apex radii 10 and 2.5, found in that order: a wall
    /// of 3 is under the first's 10 and still folds the second). The faces before `id` in the
    /// B-rep's face order passed the same test at this distance (each is offset in that order,
    /// and one that folds refuses), so none of them folds below it: only the faces after `id` are
    /// tested, with the test [`refuse_singular_or_folding_offset`] makes, each on a kernel of its
    /// own beside the others ([`solidcore_kernel::work_out_beside`]; one after another where the kernel
    /// works alone): their tests are independent, so the refusal costs about one face's test
    /// more on a body of many folding faces (T-5017's vase: 64 flutes, the first found at a
    /// radius of 0.6747 mm, another at 0.6686 mm). The least is taken in face order, the first of
    /// equals kept, as when they are tested one after another. Any other refusal is returned as
    /// it is; a face whose offset cannot be built or tested here is passed over (it would be
    /// refused for its own reason).
    fn least_fold_of_faces(
        &self,
        kernel: &Kernel,
        original: &Brep,
        id: FaceId,
        extended: bool,
        refused: SolidError,
    ) -> Result<SolidError> {
        let Some(crate::error::Reason::Offset(OffsetFailure::Folds {
            distance, largest, ..
        })) = refused.failure().map(|f| &f.reason)
        else {
            return Ok(refused);
        };
        let (distance, mut least) = (*distance, *largest);
        let operation = if extended { OP_EXTENDED } else { OP_SOLID };
        let creator = crate::offset::offset_geometry_creation::OffsetGeometryCreation::new(
            self.offset_distance(),
            self.approximation_tol_3d(),
        );
        let inset = self.inset();
        let unmoved = self.shell_faces();
        let faces = bp1::faces(original, None)?;
        let after = faces.iter().position(|&f| f == id).map_or(0, |i| i + 1);
        let rest: Vec<FaceId> = faces
            .get(after..)
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|f| !unmoved.contains(f))
            .collect();
        // the fold of face `f`'s offset, on kernel `k`; `None` where it does not fold or cannot
        // be built or tested here
        let fold = |k: &Kernel, f: FaceId| -> Result<FaceFold> {
            k.check_cancelled(operation)?;
            let Ok(faceuse) = select_offset_faceuse(original, f, extended, inset, operation) else {
                return Ok(None);
            };
            let surface = match super::face::build(k, &creator, original, faceuse, true) {
                Ok((surface, _)) => surface,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            };
            let Some(crate::surface::surface::SurfaceKind::OffsetSurface(offset)) =
                surface.as_ref().map(crate::surface::surface::Surface::kind)
            else {
                return Ok(None);
            };
            match face_fold(k, original, f, offset) {
                Ok(found) => Ok(found),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(None),
            }
        };
        let beside = if solidcore_kernel::works_alone(kernel) {
            None
        } else {
            solidcore_kernel::work_out_beside(kernel, rest.len(), |k, i| {
                rest.get(i).map_or(Ok(None), |&f| fold(k, f))
            })
        };
        let found: Vec<Result<FaceFold>> = match beside {
            Some(made) => made.into_iter().map(|answer| answer.take(kernel)).collect(),
            None => rest.iter().map(|&f| fold(kernel, f)).collect(),
        };
        let mut tightest = None;
        for (&f, answer) in rest.iter().zip(found) {
            if let Some((largest, at)) = answer? {
                if largest < least {
                    least = largest;
                    tightest = Some((f, at));
                }
            }
        }
        let Some((face, at)) = tightest else {
            return Ok(refused);
        };
        Ok(Failure::new(
            operation,
            OffsetFailure::Folds {
                face,
                distance,
                largest: least,
                at,
            },
        )
        .into_error())
    }

    fn offset_face_prefix(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        id: FaceId,
        extended: bool,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        // Not upstream (solidcraft#19904): a band the local operation's move closes
        // (`set_eliminated_bands`) gets no offset face: its neighbours are mated across it;
        // nor does (solidcraft#29963) a band of revolution an inset closes
        // (`eliminate_closed_bands`)
        if self.is_collapsed_face(id)
            && (self.operation() == OffsetOperation::LocalOperation
                || self.eliminated_bands.iter().any(|&(f, _)| f == id)
                || self.round_ends.faces.contains(&id))
        {
            return Ok(());
        }
        let operation = if extended { OP_EXTENDED } else { OP_SOLID };
        let faceuse = select_offset_faceuse(original, id, extended, self.inset(), operation)?;
        // Not upstream: the margin this face's surface is extended by, from its edges'
        // sector angles and the offset (upstream extends by five offsets).
        self.record_extension_reach(kernel, original, id, faceuse)?;
        // Not upstream (solidcraft#17130): a plane strip between two plane faces (a chamfer)
        // whose inset is empty between its rails gets no offset face either: the faces
        // beside it are mated across it, as across a collapsed round below. Nor
        // does (solidcraft#31609) the chamfer's cone round a rounded corner
        if extended
            && self.inset()
            && self.extend_convex_edges()
            && self.local_faces.is_empty()
            && self.operation() != OffsetOperation::LocalOperation
        {
            let unmoved = self.shell_faces().to_vec();
            // (not upstream, solidcraft#37821) a flat beside an opening that the wall runs
            // backwards is left out, or refused: kept, the cavity cuts into the wall beside it
            match super::eliminated_strip::beside_opening(
                kernel,
                original,
                id,
                self.offset_distance(),
                self.tangency_tol_degrees(),
                &unmoved,
                self.merge_results(),
            )? {
                Some(super::eliminated_strip::BesideOpening::Mated(rails)) => {
                    self.collapsed_faces.push(id);
                    self.eliminated_strips.insert(id, rails);
                    return Ok(());
                }
                Some(super::eliminated_strip::BesideOpening::Closes { beside, largest }) => {
                    return Err(Failure::new(
                        OP_EXTENDED,
                        OffsetFailure::FaceCloses {
                            face: id,
                            beside,
                            largest,
                        },
                    )
                    .into_error());
                }
                None => {}
            }
            // Not upstream (solidcraft#33240): nor does the corner of a boss's foot round whose
            // tube passes its axis, where the caller puts what is left of it back
            if kernel.foot_corners.mitred() {
                if let Some(mitred) = super::foot_corner::mitred(
                    kernel,
                    original,
                    id,
                    self.offset_distance(),
                    &unmoved,
                )? {
                    self.collapsed_faces.push(id);
                    self.eliminated_strips.insert(id, mitred.rails);
                    for (floor, upright) in mitred.ends {
                        self.known_ends.insert(floor, mitred.foot);
                        self.known_ends.insert(upright, mitred.top);
                    }
                    self.mitre_feet.push(mitred.foot);
                    return Ok(());
                }
            }
            if let Some(eliminated) = super::eliminated_strip::rails(
                kernel,
                original,
                id,
                self.offset_distance(),
                self.tangency_tol_degrees(),
                &unmoved,
                self.merge_results(),
            )? {
                self.collapsed_faces.push(id);
                match eliminated {
                    super::eliminated_strip::Eliminated::Mated(rails) => {
                        self.eliminated_strips.insert(id, rails);
                    }
                    super::eliminated_strip::Eliminated::MatedSplit { rails, extras } => {
                        self.eliminated_strips.insert(id, rails);
                        self.eliminated_strip_extras.extend(extras);
                    }
                    super::eliminated_strip::Eliminated::WithItsCylinder => {}
                }
                return Ok(());
            }
        }
        let (mut surface, ssi) = if self.local_faces.is_empty() {
            let creator = crate::offset::offset_geometry_creation::OffsetGeometryCreation::new(
                self.offset_distance(),
                self.approximation_tol_3d(),
            );
            super::face::build(kernel, &creator, original, faceuse, true)?
        } else {
            // SmLocalOperationGeometryCreation::FaceuseOffset: the surface given per face. The
            // creator object decides upstream (virtual call), not `m_eOffsetOperation`.
            super::face::build_local(original, &self.local_faces, &self.local_surfaces, faceuse)?
        };
        // Not upstream (#31521): part of a turn of a cone whose offset's apex passes an edge
        if let (true, true, Some(new)) = (extended, self.local_faces.is_empty(), &surface) {
            if let Some(moved) = self.part_cone_past_its_apex(kernel, original, id, new)? {
                surface = Some(moved);
            }
        }
        // Not upstream (#2350): a face whose offset provably collapses (a round offset by
        // its radius) is refused, never built into an unsound body; one whose offset folds
        // (WR-718, S1) is refused, naming the largest wall that works
        if self.local_faces.is_empty() && self.operation() != OffsetOperation::LocalOperation {
            if let Some(crate::surface::surface::SurfaceKind::OffsetSurface(offset)) =
                surface.as_ref().map(crate::surface::surface::Surface::kind)
            {
                if let Err(e) =
                    refuse_singular_or_folding_offset(kernel, original, id, offset, operation)
                {
                    return Err(self.least_fold_of_faces(kernel, original, id, extended, e)?);
                }
            }
        }
        // Not upstream (WR-346, tangency-labs/solidcore#397, solidcraft#42250): a face whose
        // offset collapses gets no offset face: a convex round shrinks on an inset, a
        // concave round on an outset. In either direction `do_extended_offset` mates the
        // neighbours across it and squeezes out its end edges, refusing if they cannot meet.
        // A sheet thickened outward keeps its refusal: its caller turns the sheet over and
        // thickens it inward instead (solidcraft#13704).
        if extended
            && surface.is_none()
            && self.extend_convex_edges()
            && (self.inset() || !self.create_offset_solid())
        {
            self.collapsed_faces.push(id);
            // the sign `OffsetGeometryCreation` offsets the surface with
            let sense = if eu::faceuse_orientation(original, faceuse)? == OrientType::Opposite {
                -1.0
            } else {
                1.0
            };
            let displacement = sense * self.offset_distance();
            // Not upstream (solidcraft#13704): a sheet's collapsed face with an open edge (a
            // bend thickened to its axis or past it, a half sphere to its centre) has no
            // offset edge to rule that edge's side wall to: the wall closes on the point the
            // edge's offset shrinks to instead (`side_walls_to_apexes`), or the thicken is
            // refused there for its cause
            if self.create_offset_solid() && face_has_lamina_edge(original, id)? {
                self.open_collapsed_faces.push(id);
            }
            self.collapsed_displacements.push((id, displacement));
            return Ok(());
        }
        if self.skip_offset_face_geometry(id, extended, surface.is_some(), ssi.curves_3d.len())? {
            return Ok(());
        }
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.original_key_of,
        };
        self.build_offset_of_faceuse_with_kernel_context(
            kernel,
            original,
            faceuse,
            &mut surface,
            &ssi,
            &mut stores,
            notifications.result_key_of,
            notifications.result_curve_ref,
        )
    }

    /// Applies native null-surface and SSI policy using this executive's flags.
    ///
    /// # Errors
    ///
    /// For an extended offset of `face`, [`OffsetFailure::ExtendedFaceCollapses`] where it has
    /// no offset surface, and a [`OffsetFailure::Defect`] where its offset surface meets
    /// itself along more curves than the offset takes (the offset skips that search).
    fn skip_offset_face_geometry(
        &self,
        face: FaceId,
        extended: bool,
        has_surface: bool,
        ssi_count: usize,
    ) -> Result<bool> {
        if !has_surface {
            return if extended {
                Err(failed(
                    OP_EXTENDED,
                    OffsetFailure::ExtendedFaceCollapses {
                        face,
                        distance: self.offset_distance(),
                    },
                ))
            } else {
                Ok(true)
            };
        }
        // `offset_face_prefix` builds every offset surface with its self-intersection
        // skipped, so `ssi_count` is 0 there; the branch is upstream's.
        if extended
            && ((self.merge_results() && ssi_count > 0)
                || (self.extend_convex_edges() && ssi_count > 5))
        {
            return Err(defect(OP_EXTENDED, SELF_INTERSECTION_NOT_SKIPPED, SM_ERR));
        }
        Ok(false)
    }

    /// Decide the edge-envelope event from the definitions, before attempting a mitre.
    /// A cylinder's inset misses a parallel plane exactly when its radius is smaller
    /// than the axis-to-plane distance. Its truncated wall then ends on the tube of
    /// the original edge. Perpendicular planar end faces cut that tube in circles.
    fn opening_tube(
        &self,
        kernel: &Kernel,
        original: &mut Brep,
        first: EdgeuseId,
        second: EdgeuseId,
    ) -> Result<Option<OpeningTube>> {
        use crate::offset::offset_geometry_creation::exact_collinear_line;
        use crate::surface::surface::SurfaceKind;
        use crate::topology::{edge, vertex};
        if !self.inset() || self.operation() == OffsetOperation::LocalOperation {
            return Ok(None);
        }
        let (Some(f), Some(g)) = (eu::face(original, first)?, eu::face(original, second)?) else {
            return Ok(None);
        };
        let (open, wall, open_use, wall_use) = match (
            self.shell_faces().contains(&f),
            self.shell_faces().contains(&g),
        ) {
            (true, false) => (f, g, first, second),
            (false, true) => (g, f, second, first),
            _ => return Ok(None),
        };
        let (Some(os), Some(ws)) = (
            original.face(open)?.surface.as_ref(),
            original.face(wall)?.surface.as_ref(),
        ) else {
            return Ok(None);
        };
        let (SurfaceKind::Plane(plane), SurfaceKind::Cone(cylinder)) = (os.kind(), ws.kind())
        else {
            return Ok(None);
        };
        if cylinder.semi_angle_deg() != 0.0 {
            return Ok(None);
        }
        let axis = cylinder.rev().position().z_axis();
        let centre = cylinder.rev().position().origin();
        let n = plane.position().z_axis();
        let tol = original.tolerance();
        let gap = (centre - plane.position().origin()).dot(n).abs();
        let Some(off_use) = self.offset_edgeuse(wall_use) else {
            return Ok(None);
        };
        let result = present(self.offset_brep(), OP_EXTENDED, NO_OFFSET)?;
        let Some(off_face) = eu::face(result, off_use)? else {
            return Ok(None);
        };
        let Some(off_surface) = result.face(off_face)?.surface.as_ref() else {
            return Ok(None);
        };
        let SurfaceKind::Cone(inset) = off_surface.kind() else {
            return Ok(None);
        };
        if inset.base_radius() >= cylinder.base_radius() || gap <= inset.base_radius() + tol {
            return Ok(None);
        }
        if eu2::is_tangent_sector(
            kernel,
            original,
            first,
            self.tangency_tol_degrees(),
            false,
            true,
        )? {
            return Ok(None);
        }
        let edge = input_edgeuse_edge(original, first, OP_EXTENDED)?;
        let Some(curve) = original.edge(edge)?.curve.as_ref() else {
            return Ok(None);
        };
        let Some((origin, direction, error)) = exact_collinear_line(curve) else {
            return Ok(None);
        };
        if error > tol
            || direction.unitize()?.cross(axis).length() > crate::math::EFF_ZERO
            || n.dot(axis).abs() > crate::math::EFF_ZERO
        {
            return Ok(None);
        }
        // The two ends have planar neighbours square to the generator. More general
        // end envelopes require their own intersection events.
        for v in [
            edge::start_vertex(original, edge)?,
            edge::end_vertex(original, edge)?,
        ]
        .into_iter()
        .flatten()
        {
            for f in vertex::faces(original, v)? {
                if f == open || f == wall {
                    continue;
                }
                let Some(s) = original.face(f)?.surface.as_ref() else {
                    return Ok(None);
                };
                let SurfaceKind::Plane(p) = s.kind() else {
                    return Ok(None);
                };
                if p.position().z_axis().cross(axis).length() > crate::math::EFF_ZERO {
                    return Ok(None);
                }
            }
        }
        let interval = edge::interval(original, edge)?;
        let eval = crate::topology::edgeuse::p3::evaluate_binormal(
            kernel,
            original,
            open_use,
            interval.evaluate(0.5),
            true,
            &crate::topology::edgeuse::p3::BinormalOptions::default(),
        )?;
        Ok(Some(OpeningTube {
            edge,
            open_use,
            wall,
            wall_direction: (centre - origin - axis * (centre - origin).dot(axis)).unitize()?,
            origin,
            axis,
            into_open: eval.binormal,
        }))
    }

    /// Opposing rails advance into their shared opening by the same wall distance.
    /// Its width is therefore w - 2t: at t = w/2 it closes, and beyond it the rails
    /// invert. Compare the original generators, before either offset rail is edited.
    fn refuse_closing_opening(
        &self,
        original: &Brep,
        tube: &OpeningTube,
        queued: &[OpeningTube],
    ) -> Result<()> {
        use crate::topology::edge;
        let open = present(eu::face(original, tube.open_use)?, OP_EXTENDED, NO_NEW_FACE)?;
        let rail = |id| -> Result<(Vec3, f64, f64)> {
            let a = present(
                edge::start_vertex(original, id)?,
                OP_EXTENDED,
                EDGE_NO_VERTEX,
            )?;
            let b = present(edge::end_vertex(original, id)?, OP_EXTENDED, EDGE_NO_VERTEX)?;
            let point = original.vertex(a)?.point;
            let a = point.dot(tube.axis);
            let b = original.vertex(b)?.point.dot(tube.axis);
            Ok((point, a.min(b), a.max(b)))
        };
        let (origin, lo, hi) = rail(tube.edge)?;
        for other in queued {
            if eu::face(original, other.open_use)? != Some(open)
                || tube.axis.cross(other.axis).length() > crate::math::EFF_ZERO
                || tube.into_open.cross(other.into_open).length() > crate::math::EFF_ZERO
                || tube.into_open.dot(other.into_open) >= 0.0
            {
                continue;
            }
            let (other_origin, other_lo, other_hi) = rail(other.edge)?;
            if lo.max(other_lo) >= hi.min(other_hi) {
                continue;
            }
            let width = (other_origin - origin).dot(tube.into_open);
            if width <= 0.0 {
                continue;
            }
            let largest = 0.5 * width;
            if self.offset_distance() >= largest {
                return Err(Failure::new(
                    OP_EXTENDED,
                    OffsetFailure::FaceCloses {
                        face: open,
                        beside: [tube.wall, other.wall],
                        largest,
                    },
                )
                .into_error());
            }
        }
        Ok(())
    }

    /// Join the wall's normal rail to the opening's edge-distance rail by an exact
    /// circular cylinder. Other mitres have settled the two end planes already.
    fn build_opening_tube(
        &mut self,
        kernel: &mut Kernel,
        tube: &OpeningTube,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        use crate::curve::curve::Curve;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::b_spline_surface::p1::SurfParamType;
        use crate::surface::cone::p1::Cone;
        use crate::surface::surface::Surface;
        use crate::topology::edge;
        let open_use = present(
            self.offset_edgeuse(tube.open_use),
            OP_EXTENDED,
            "the opening has no single offset edge use",
        )?;
        let distance = self.offset_distance();
        let mut temporary = present(self.take_offset_brep(), OP_EXTENDED, NO_OFFSET)?;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        let mut state = NotifyState::from_kernel_stores(&mut stores);
        let made = (|| -> Result<Surface> {
            let result = &mut temporary;
            let open_edge = input_edgeuse_edge(result, open_use, OP_EXTENDED)?;
            let a = present(
                edge::start_vertex(result, open_edge)?,
                OP_EXTENDED,
                EDGE_NO_VERTEX,
            )?;
            let b = present(
                edge::end_vertex(result, open_edge)?,
                OP_EXTENDED,
                EDGE_NO_VERTEX,
            )?;
            let project = |p: Vec3| tube.origin + tube.axis * (p - tube.origin).dot(tube.axis);
            let ca = project(result.vertex(a)?.point);
            let cb = project(result.vertex(b)?.point);
            let pa = ca + distance * tube.into_open;
            let pb = cb + distance * tube.into_open;
            let height = (cb - ca).dot(tube.axis);
            let base = if height >= 0.0 { ca } else { cb };
            let frame =
                Axis2Placement::from_stored(base, tube.into_open, tube.axis.cross(tube.into_open));
            let angle = crate::math::det::atan2(
                tube.axis.dot(tube.into_open.cross(tube.wall_direction)),
                tube.into_open.dot(tube.wall_direction),
            )
            .to_degrees();
            // The radius and direction come from the definitions, not from a
            // trimmed rail's endpoints (which carry their own tolerance).
            let cylinder = Cone::create_canonical_bounded_cylinder(
                kernel,
                &frame,
                distance,
                angle.min(0.0),
                angle.max(0.0),
                height.abs(),
            )?;
            let mut surface = Surface::from(cylinder);
            // A cavity lies outside the edge's tube: its outward normal is inward.
            surface.reverse(kernel, SurfParamType::U)?;
            let line = Curve::from(BSplineCurve::create_line_segment(3, pa, pb)?);
            state.with_kernel_env(kernel, |_kernel, env| {
                edge::replace_3d_curve(result, open_edge, Some(line), env)?;
                for (v, point) in [(a, pa), (b, pb)] {
                    let key_of = env.key_of;
                    crate::topology::vertex::set_point(
                        result,
                        v,
                        point,
                        env.records,
                        env.attributes,
                        env.context.as_deref_mut(),
                        key_of(EntityRef::Vertex(v)),
                        &|vu| key_of(EntityRef::Vertexuse(vu)),
                    )?;
                }
                // The opening's end edges lie on the planar end cuts. Their support
                // lines stay fixed, but their intervals now end at the tube's rail.
                let mut ends = BTreeSet::new();
                for v in [a, b] {
                    ends.extend(crate::topology::vertex::edges(result, v, None)?);
                }
                for e in ends {
                    if e == open_edge {
                        continue;
                    }
                    let v0 = present(edge::start_vertex(result, e)?, OP_EXTENDED, EDGE_NO_VERTEX)?;
                    let v1 = present(edge::end_vertex(result, e)?, OP_EXTENDED, EDGE_NO_VERTEX)?;
                    let line = BSplineCurve::create_line_segment(
                        3,
                        result.vertex(v0)?.point,
                        result.vertex(v1)?.point,
                    )?;
                    edge::replace_3d_curve(result, e, Some(Curve::from(line)), env)?;
                }
                Ok(())
            })?;
            Ok(surface)
        })();
        self.set_offset_brep(temporary);
        let surface = made?;
        let face = self.make_cap_face(kernel, surface, Vec::new(), Vec::new(), &[], &mut state)?;
        self.relate_edge_face(tube.edge, face);
        self.push_closing_face(face);
        Ok(())
    }

    /// Not upstream (#22792): mate again, once every other edge is mated, each edge left
    /// unmated only because a seam end of it waited for the boundaries at its far corner
    /// (`PeriodicEnd::Pending`). Its branch is then the one those boundaries own. A far
    /// boundary may itself be such an edge: one that waits for it is noted again while it is
    /// unmated, so the noted edges are taken again after any pass that mates one of them,
    /// until a pass mates none, whatever their order. Then an edge with one branch left by the
    /// way its faces cross takes it, its far corner established or not (#39008), and the noted
    /// edges are taken again as long as that mates one. An edge that still cannot be mated
    /// stays unmated, as before; but one whose new faces meet only elsewhere is refused, as in
    /// the first try (#39008): nothing after a local operation's mate would find it.
    fn mate_pending_periodic_edges(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        mark_type: MarkType,
        marked: &BTreeSet<EdgeuseId>,
        notifications: &mut OffsetNotifications<'_>,
        operation: &'static str,
    ) -> Result<()> {
        loop {
            let pending = std::mem::take(&mut self.pending_periodic_mates);
            if pending.is_empty() {
                self.takes_lone_branch = false;
                return Ok(());
            }
            let mut mated = false;
            for (edgeuse, other) in pending {
                kernel.check_cancelled(operation)?;
                if !self.unmated_edgeuses.contains(&edgeuse) {
                    continue;
                }
                let (Some(offset), Some(offset_other)) =
                    (self.offset_edgeuse(edgeuse), self.offset_edgeuse(other))
                else {
                    continue;
                };
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.original_key_of,
                };
                match self.mate_edges_across_with_marked(
                    kernel,
                    original,
                    edgeuse,
                    other,
                    offset,
                    offset_other,
                    mark_type,
                    marked,
                    &mut stores,
                    notifications.result_key_of,
                ) {
                    Ok(()) => {
                        mated = true;
                        let edge = input_edgeuse_edge(original, edgeuse, operation)?;
                        for u in crate::topology::edge::edgeuses(original, edge, None, None)? {
                            self.unmated_edgeuses.remove(&u);
                        }
                    }
                    Err(e) if is_faces_apart(&e) => return Err(e),
                    // (a seam end that waits again is noted again and cuts no curve)
                    Err(e) => {
                        super::p1::ignored_unless_defect(Err::<(), _>(e))?;
                    }
                }
            }
            // a pass that mates none leaves the noted edges unmated; each pass that goes on
            // mates one more of the finitely many noted edges, which is never taken again
            if !mated {
                if self.takes_lone_branch || !self.far_corner_awaited {
                    self.takes_lone_branch = false;
                    return Ok(());
                }
                self.takes_lone_branch = true;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mapped_edge_prefix(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        edgeuse: EdgeuseId,
        radial: EdgeuseId,
        mark_type: MarkType,
        marked: &BTreeSet<EdgeuseId>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.original_key_of,
        };
        self.build_offset_of_edgeuses_with_marked(
            kernel,
            original,
            edgeuse,
            radial,
            mark_type,
            marked,
            &mut stores,
            notifications.result_key_of,
            notifications.result_curve_ref,
        )
    }

    fn extend_result_faces_prefix(
        &mut self,
        kernel: &mut Kernel,
        mark_type: MarkType,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let mut temporary = present(self.take_offset_brep(), OP_EXTENDED, NO_OFFSET)?;
        let status = (|| {
            let faces = bp1::faces(&temporary, None)?;
            for id in faces {
                kernel.check_cancelled(OP_EXTENDED)?;
                let key = (notifications.result_key_of)(EntityRef::Face(id));
                let record = notifications.records.or_default(key.key);
                if record.is_marked(&kernel.context, mark_type) {
                    continue;
                }
                // (not upstream, #27064) a kept face of a local operation lies on its own
                // surface within its own trims, its edges and vertices those of the input:
                // nothing meets it past its rim, so it is not extended and keeps its trims.
                if self.closing_faces().contains(&id) || self.is_kept_offset_face(id) {
                    continue;
                }
                record.mark(Some(&kernel.context), mark_type);
                let surface = present(
                    temporary.face(id)?.surface.as_ref(),
                    OP_EXTENDED,
                    OFFSET_FACE_NO_SURFACE,
                )?;
                let original_domain = surface.natural_uv_domain_with_nurb(kernel)?;
                // Not upstream (#26520): a plane's extension is a B-spline on the plane's own
                // parameters, bit for bit over its box (`Surface::extended_sides_keeping_parameters`),
                // so the UV trims of its unmoved edges (`keeps_edgeuse`: where both faces
                // stay and the ends stay put) stay as they were on it. They are kept across
                // the swap and put back, rather than dropped and fitted again on the
                // B-spline, where a circle's fit lies within its tolerance but not within
                // half of it, and its proved distance (`trim_raise_distance`) bisects to its
                // limit. The trims of a moved face's edges are fitted again, as upstream.
                let kept_trims = if matches!(
                    surface.kind(),
                    crate::surface::surface::SurfaceKind::Plane(_)
                ) {
                    face_trims(&temporary, id, |eu| self.keeps_offset_edgeuse(eu))?
                } else {
                    Vec::new()
                };
                // Face-owned surfaces use the caller's result-arena identities.
                let margin = self.offset_extension_margin(id);
                let extension = self
                    .extended_offset_face(kernel, key.key.0, id, surface, margin)?
                    .clone();
                let extension_domain = extension.natural_uv_domain_with_nurb(kernel)?;
                let extension_trims = if self.has_thread_reach()
                    && matches!(surface.kind(), crate::surface::surface::SurfaceKind::Cone(c) if c.is_cylinder())
                    && matches!(
                        extension.kind(),
                        crate::surface::surface::SurfaceKind::BSpline(_)
                    )
                    && extension.procedural_sweep().is_none()
                    && extension.procedural_blend().is_none()
                {
                    thread_cylinder_extension_trims(
                        kernel,
                        &temporary,
                        id,
                        &extension,
                        &extension_domain,
                    )?
                } else {
                    Vec::new()
                };
                // cpp:1639: UNSURE retains the original; FALSE suppresses UV trim
                // creation. The optional modified-face list is not requested.
                let (original_surface, _) =
                    crate::geom::context::Context::with_notification_context(
                        kernel,
                        |kernel, context| {
                            crate::topology::brep::p2::replace_surface(
                                kernel,
                                &mut temporary,
                                &mut crate::topology::edge::NotifyEnv {
                                    records: &mut *notifications.records,
                                    attributes: &mut *notifications.attributes,
                                    context: Some(context),
                                    key_of: notifications.result_key_of,
                                },
                                id,
                                extension,
                                key,
                                crate::topology::brep::p2::OldSurface::Keep,
                                false,
                            )
                        },
                    )??;
                put_trims_back(&mut temporary, &kept_trims)?;
                put_trims_back(&mut temporary, &extension_trims)?;
                let trim_domain =
                    crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves(
                        kernel,
                        &mut temporary,
                        id,
                        false,
                        false,
                        false,
                    )?
                    .domain;
                let mut original_surface =
                    present(original_surface, OP_EXTENDED, OLD_SURFACE_NOT_KEPT)?;
                // (not upstream, solidcraft#38549: a plane has no end of its own, so one
                // whose box, and whose extension's, stops short of the face's trims is made
                // larger in place, and the trims are made again on it)
                let original_domain = if trim_domain
                    .is_contained_by(&original_domain, crate::math::EFF_ZERO)
                    || trim_domain.is_contained_by(&extension_domain, crate::math::EFF_ZERO)
                {
                    original_domain
                } else {
                    hold_face_on_plane(kernel, &temporary, id, &mut original_surface, &trim_domain)?
                        .unwrap_or(original_domain)
                };
                let round_trims = if self.has_thread_reach()
                    && !trim_domain.is_contained_by(&original_domain, crate::math::EFF_ZERO)
                    && trim_domain.is_contained_by(&extension_domain, crate::math::EFF_ZERO)
                    && crate::surface::procedural_blend::exact::circle_round_torus(
                        &original_surface,
                    )?
                    .is_some()
                {
                    thread_round_trims_in_domain(
                        kernel,
                        &temporary,
                        id,
                        &original_surface,
                        &original_domain,
                    )?
                } else {
                    None
                };
                // (not upstream, solidcraft#32235: trims that pass the original domain by their
                // rounding alone are on its side, and are made again on it)
                let (trim_domain, kept_trims) = match &round_trims {
                    Some(trims) => (&original_domain, trims),
                    None if trim_domain
                        .is_contained_by(&extension_domain, crate::math::EFF_ZERO)
                        && passes_by_rounding(
                            kernel,
                            &temporary,
                            id,
                            &original_surface,
                            &original_domain,
                        )? =>
                    {
                        (&original_domain, &kept_trims)
                    }
                    None => (&trim_domain, &kept_trims),
                };
                // Keep EFF_ZERO when deciding whether a trim fits the original surface (so a
                // face with a wider extension still upgrades when a trim strays past the original
                // domain), while tolerating domain-scaled floating-point ULP rounding
                // (`extension_domain.scaled_zero()`) before refusing TrimPastExtension (#34865).
                // Only in an operation run again after a refusal (`Kernel::with_exact_plane_lift`).
                let extension_tol = if kernel.lifts_exactly_onto_planes() {
                    crate::geom::tol::ScaledZero::scaled_zero(&extension_domain)
                } else {
                    crate::math::EFF_ZERO
                };
                let _ = choose_extended_domain_with_extension_tol(
                    trim_domain,
                    &original_domain,
                    &extension_domain,
                    crate::math::EFF_ZERO,
                    extension_tol,
                    || {
                        let restored = crate::geom::context::Context::with_notification_context(
                            kernel,
                            |kernel, context| {
                                crate::topology::brep::p2::replace_surface(
                                    kernel,
                                    &mut temporary,
                                    &mut crate::topology::edge::NotifyEnv {
                                        records: &mut *notifications.records,
                                        attributes: &mut *notifications.attributes,
                                        context: Some(context),
                                        key_of: notifications.result_key_of,
                                    },
                                    id,
                                    original_surface,
                                    key,
                                    crate::topology::brep::p2::OldSurface::Keep,
                                    false,
                                )
                            },
                        )?;
                        drop(restored);
                        put_trims_back(&mut temporary, kept_trims)
                    },
                )?;
            }
            Ok(())
        })();
        self.set_offset_brep(temporary);
        status
    }

    /// Not upstream (#26520): whether offset edge use `edgeuse` comes only from original edge
    /// uses whose offsets keep their face's own curves ([`OffsetExecutive::keeps_edgeuse`]).
    fn keeps_offset_edgeuse(&self, edgeuse: EdgeuseId) -> bool {
        let originals = self.edgeuse_to_edgeuses.firsts(edgeuse);
        !originals.is_empty() && originals.iter().all(|&u| self.keeps_edgeuse(u))
    }
}

pub(super) fn select_offset_faceuse(
    original: &Brep,
    face: FaceId,
    extended: bool,
    inset: bool,
    operation: &'static str,
) -> Result<FaceuseId> {
    let mut faceuse = input_upward_faceuse(original, face, operation)?;
    let shell = input_faceuse_shell(original, faceuse, operation)?;
    let region = eu::shell_region(original, shell)?;
    // Native predicates differ: rounded compares identity, extended tests void.
    let use_mate = if extended {
        !region_is_void(original, input_shell_region(region, shell, operation)?)?
    } else {
        region != original.infinite_region()
    };
    if use_mate {
        faceuse = input_faceuse_mate(original, faceuse, operation)?;
    }
    if inset {
        faceuse = input_faceuse_mate(original, faceuse, operation)?;
    }
    Ok(faceuse)
}

// The links of the operation's input below are the caller's (rule 9): a caller can build a
// body without them with `Brep`'s public mutators, so each is a named invalid input that
// keeps upstream's null-pointer status.

/// The upward face use of the input's `face` ([`OffsetFailure::FaceHasNoFaceuse`]).
fn input_upward_faceuse(
    original: &Brep,
    face: FaceId,
    operation: &'static str,
) -> Result<FaceuseId> {
    face::upward_faceuse(original, face)?
        .ok_or_else(|| failed(operation, OffsetFailure::FaceHasNoFaceuse { face }))
}

/// The shell of the input's `faceuse` ([`OffsetFailure::FaceuseHasNoShell`]).
fn input_faceuse_shell(
    original: &Brep,
    faceuse: FaceuseId,
    operation: &'static str,
) -> Result<ShellId> {
    eu::faceuse_shell(original, faceuse)?
        .ok_or_else(|| failed(operation, OffsetFailure::FaceuseHasNoShell { faceuse }))
}

/// The region of the input's `shell` ([`OffsetFailure::ShellHasNoRegion`]).
fn input_shell_region(
    region: Option<RegionId>,
    shell: ShellId,
    operation: &'static str,
) -> Result<RegionId> {
    region.ok_or_else(|| failed(operation, OffsetFailure::ShellHasNoRegion { shell }))
}

/// The mate of the input's `faceuse` ([`OffsetFailure::FaceuseHasNoMate`]).
fn input_faceuse_mate(
    original: &Brep,
    faceuse: FaceuseId,
    operation: &'static str,
) -> Result<FaceuseId> {
    eu::faceuse_mate(original, faceuse)?
        .ok_or_else(|| failed(operation, OffsetFailure::FaceuseHasNoMate { faceuse }))
}

/// The radial of the input's `edgeuse` ([`OffsetFailure::EdgeuseHasNoRadial`]).
fn input_edgeuse_radial(
    original: &Brep,
    edgeuse: EdgeuseId,
    operation: &'static str,
) -> Result<EdgeuseId> {
    eu::radial(original, edgeuse)?
        .ok_or_else(|| failed(operation, OffsetFailure::EdgeuseHasNoRadial { edgeuse }))
}

/// The edge of the input's `edgeuse` ([`OffsetFailure::EdgeuseHasNoEdge`]).
fn input_edgeuse_edge(
    original: &Brep,
    edgeuse: EdgeuseId,
    operation: &'static str,
) -> Result<EdgeId> {
    eu::edge(original, edgeuse)?
        .ok_or_else(|| failed(operation, OffsetFailure::EdgeuseHasNoEdge { edgeuse }))
}

/// The mate of the input's `edgeuse` ([`OffsetFailure::EdgeuseHasNoMate`]).
fn input_edgeuse_mate(
    original: &Brep,
    edgeuse: EdgeuseId,
    operation: &'static str,
) -> Result<EdgeuseId> {
    eu::mate(original, edgeuse)?
        .ok_or_else(|| failed(operation, OffsetFailure::EdgeuseHasNoMate { edgeuse }))
}

/// The identities of the private working copy [`api_shell_brep_full`] makes of its
/// source (`new SmBrep(*pBrep, NULL, &sOriginalToCopyMap)`), which the shell then
/// runs on as its original. They must be disjoint from the source, result and every
/// other identity in the shared stores.
pub struct ShellCopyIdentities<'a> {
    /// Object identities in the working copy's arena (its B-rep is
    /// `EntityRef::Brep(BrepId::from_index(0))`).
    pub key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
    /// Identities of the working copy's edge curves (the second argument is the
    /// curve type), as [`OffsetNotifications::original_curve_ref`].
    pub curve_ref: &'a dyn Fn(EdgeId, i64) -> ObjectRef,
    /// Region source-list handles of the working copy's arena, as the original-arena
    /// half of [`OffsetNotifications::boolean_source_lists`].
    pub boolean_source_lists: &'a dyn Fn(RegionId) -> [ObjectRef; 2],
}

impl core::fmt::Debug for ShellCopyIdentities<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ShellCopyIdentities")
            .finish_non_exhaustive()
    }
}

/// Pure shell API: NER, then validate each selected face before copying.
///
/// Each selection is `Some((origin_brep_id, face_id))`; `None` represents native
/// null. The caller must assign distinct `BrepId`s to distinct live B-reps, and
/// selections must be faces of the identified source (native 1007 otherwise, checked
/// before the copy, including when the distance is too small). Duplicates and order
/// are kept.
/// The source is copied with the real `SmBrep` copy constructor (attributes copied,
/// analytics added, as its defaults) under `copy`'s identities, each selection is
/// mapped to its copy through the original-to-copy map (`SM_ERR` for a missing or
/// non-face mapping), and [`OffsetExecutive::shell_brep`] runs on the copy with the
/// options unchanged. The working copy is dropped unless the shell consumed or
/// returned it; the source is never modified.
///
/// # Errors
///
/// Native 1007 for a null source or an invalid selection; those of the copy and of
/// the shell, unchanged (`SER`).
pub fn api_shell_brep_full(
    kernel: &mut Kernel,
    original: Option<BrepRef<'_, BrepId>>,
    options: ShellOptions,
    faces: &[Option<FaceKey>],
    copy: &ShellCopyIdentities<'_>,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Brep> {
    api_shell_brep_full_as(
        kernel,
        original,
        options,
        faces,
        copy,
        notifications,
        OpenSplits::Joined,
    )
    .map(|(shell, _)| shell)
}

/// [`api_shell_brep_full`] with the pieces of one surface among `faces` as `splits` says, and
/// the shell's [`ShellOutcome::sharp_inside`].
fn api_shell_brep_full_as(
    kernel: &mut Kernel,
    original: Option<BrepRef<'_, BrepId>>,
    options: ShellOptions,
    faces: &[Option<FaceKey>],
    copy: &ShellCopyIdentities<'_>,
    notifications: &mut OffsetNotifications<'_>,
    splits: OpenSplits<'_>,
) -> Result<(Brep, Vec<SharpInside>)> {
    crate::profile::profile_scope!(kernel, "offset::shell");
    let original = given(original, OP_API_SHELL, SM_ERR_INVALID_INPUT)?;
    validate_shell_faces(original, faces)?;

    // cpp:2389–2393: SmCopyBrepMap sOriginalToCopyMap; new SmBrep(*pBrep, NULL,
    // &sOriginalToCopyMap) with bCopyAttributes = bAddAnalytics = TRUE.
    let mut original_to_copy = CopyBrepMap::new();
    // (not upstream) the source's own attributes go to the caller's stores, so the
    // copy's Copy notifications carry them to the working copy (bCopyAttributes)
    attributes::seed_attributes(
        original.brep,
        notifications.original_key_of,
        notifications.attributes,
    )?;
    let mut working = {
        let source_key = notifications.original_key_of;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: copy.key_of,
        };
        NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |kernel, env| {
            bp3::copy_brep(
                kernel,
                env,
                original.brep,
                source_key,
                None,
                Some(&mut original_to_copy),
                true,
                true,
            )
        })?
    };

    // (not upstream) the working copy's attributes are those the copy notified into the
    // caller's stores; the shell must not seed them a second time
    working.set_attributes(AttributeStore::default());

    // cpp:2395–2404: map every selection in order.
    let mut working_faces = Vec::with_capacity(faces.len());
    for (_, face) in faces.iter().flatten() {
        match original_to_copy.get_at(Some(EntityRef::Face(*face)))? {
            Some(EntityRef::Face(mapped)) => working_faces.push(mapped),
            _ => return Err(defect(OP_API_SHELL, SELECTION_NOT_COPIED, SM_ERR)),
        }
    }

    // cpp:2406–2420: the working copy is the shell's original. A copy the shell
    // neither consumed nor returned is dropped with the outcome's retained input.
    let source_lists = |result: bool, region: RegionId| {
        if result {
            (notifications.boolean_source_lists)(true, region)
        } else {
            (copy.boolean_source_lists)(region)
        }
    };
    let mut working_notifications = OffsetNotifications {
        records: &mut *notifications.records,
        attributes: &mut *notifications.attributes,
        original_key_of: copy.key_of,
        result_key_of: notifications.result_key_of,
        original_curve_ref: copy.curve_ref,
        result_curve_ref: notifications.result_curve_ref,
        boolean_source_lists: &source_lists,
        result_brep: notifications.result_brep,
        merge_identities: notifications.merge_identities,
    };
    let outcome = OffsetExecutive::shell_brep_as(
        kernel,
        working,
        options,
        &working_faces,
        &mut working_notifications,
        splits,
    );
    let mut result = outcome.result?;
    // `shell_brep` already rewrote the port's cached topology at its hand-back, after
    // the Boolean, the stitch and the exact-edge pass; the only later step is the
    // tolerance growth below, which never changes the use links those fields derive
    // from (`offset_brep`, unlike the shell, does not refresh its own result, so its
    // wrapper keeps its refresh).
    update_result_tolerances(kernel, &mut result)?;
    // (not upstream, #2136 / #2372: a cancel a status-ignoring helper absorbed still
    // ends the shell as `Cancelled`, never `Ok`)
    kernel.check_cancelled(OP_API_SHELL)?;
    Ok((result, outcome.sharp_inside))
}

/// Full-offset API: guard native null with 1007, then call the static executive.
/// Unlike the shell API this wrapper does not make a topology copy; lazy UV trim
/// geometry updates require mutable access to the caller's original arena.
pub fn api_offset_brep_full(
    kernel: &mut Kernel,
    original: Option<&mut Brep>,
    options: OffsetOptions,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Brep> {
    crate::profile::profile_scope!(kernel, "offset::offset");
    let original = given(original, OP_API_OFFSET, SM_ERR_INVALID_INPUT)?;
    let mut result = offset_brep(kernel, original, options, notifications)?;
    // (not upstream: the port's cached topology, true again for the caller)
    result.refresh_cached_topology();
    update_result_tolerances(kernel, &mut result)?;
    // (not upstream, #2136 / #2372: a cancel a status-ignoring helper absorbed still
    // ends the offset as `Cancelled`, never `Ok`)
    kernel.check_cancelled(OP_API_OFFSET)?;
    Ok(result)
}

/// (Not upstream, WR-705.) The
/// tolerance update `SmBrep::ValidateAndUpdateTolerances(FALSE)` on an API offset's or
/// shell's result, with no report list, at level 0: each vertex and edge grows to cover
/// the gaps it bounds, as the update grows them.
///
/// # Errors
///
/// Those of [`validate_and_update_tolerances`](crate::topology::brep::validation::validate_and_update_tolerances)
/// (broken topology links of the result).
fn update_result_tolerances(kernel: &mut Kernel, result: &mut Brep) -> Result<()> {
    crate::topology::brep::validation::validate_and_update_tolerances(
        kernel, result, false, None, 0,
    )?;
    Ok(())
}

/// Not upstream (solidcraft#36969): the tip of `face`, a face on a cone, where a vertex of the
/// face stands at the cone's apex on the rim of the sheet `brep` (a part turn's tip): the apex,
/// and the other end of an edge of the face that ends there. `None` for any other face, a tip
/// with no open edge (a whole turn's) among them.
///
/// # Errors
///
/// Those of the topology queries and the cone's apex.
pub fn cone_tip_on_rim(
    kernel: &mut Kernel,
    brep: &Brep,
    face: FaceId,
) -> Result<Option<(crate::math::Point3, crate::math::Point3)>> {
    use crate::surface::surface::SurfaceKind;
    use crate::topology::{edge, vertex};
    let Some(SurfaceKind::Cone(cone)) =
        face::surface(brep, face)?.map(crate::surface::surface::Surface::kind)
    else {
        return Ok(None);
    };
    let apex = cone.apex(kernel)?;
    if apex.is_cylinder {
        return Ok(None);
    }
    let tol = brep.tolerance();
    let mut tip = None;
    for e in crate::topology::face::p4::edges(brep, face, None, false, None)? {
        let (Some(v), Some(w)) = (edge::start_vertex(brep, e)?, edge::end_vertex(brep, e)?) else {
            continue;
        };
        for (at, far) in [(v, w), (w, v)] {
            if brep.vertex(at)?.point.distance(apex.point) > tol {
                continue;
            }
            let mut rim = false;
            for beside in vertex::edges(brep, at, None)? {
                rim |= eu::edge_is_lamina(brep, beside)?;
            }
            if rim {
                tip = Some((apex.point, brep.vertex(far)?.point));
            }
        }
    }
    Ok(tip)
}

/// (not upstream) [`api_offset_brep_full`] with notification identities of its own:
/// for a caller that keeps no notification stores. The source's attributes
/// ([`Brep::add_attribute`]) reach the result as upstream's notifications carry them
/// (each offset face copies its source face's, `SmOffsetExecutive.cpp:1237`); the
/// source keeps its own, and its [`Brep::key`] is restored.
///
/// # Errors
///
/// Those of [`api_offset_brep_full`].
pub fn offset_brep_simple(
    kernel: &mut Kernel,
    original: &mut Brep,
    options: OffsetOptions,
) -> Result<Brep> {
    let mitred = if options.extend_convex_edges {
        with_foot_corners(kernel, &mut *original, options.distance, &[], |k, b| {
            offset_brep_plain(k, b, options)
        })?
    } else {
        None
    };
    match mitred {
        Some(made) => Ok(made),
        None => offset_brep_plain(kernel, original, options),
    }
}

/// (not upstream, solidcraft#33240) The inward offset or shell of `original` by `distance`, the
/// faces `open` left in place, that `make` makes, where a wall thicker than a boss's upright
/// rounds takes the corners of its foot round past their axes (`foot_corner`): made with those
/// corners mitred, then with the piece of each that is left put back. `None` where `original` has
/// no such corner, or that does not go through; the caller then makes it as any other.
///
/// # Errors
///
/// A cancellation or spent fuel, from any step.
fn with_foot_corners<B: std::borrow::Borrow<Brep>>(
    kernel: &mut Kernel,
    mut original: B,
    distance: f64,
    open: &[FaceId],
    make: impl FnOnce(&mut Kernel, &mut B) -> Result<Brep>,
) -> Result<Option<Brep>> {
    // (a part of a body whose own caller puts the corners back)
    if distance >= 0.0 || kernel.foot_corners.mitred() {
        return Ok(None);
    }
    let arcs = super::foot_corner::foot_arcs(kernel, original.borrow(), -distance, open)?;
    if arcs.is_empty() {
        return Ok(None);
    }
    kernel.foot_corners.set_mitred(true);
    let made = make(kernel, &mut original);
    kernel.foot_corners.set_mitred(false);
    let Some(made) = super::tube_pinch::or_none(made.map(Some))? else {
        return Ok(None);
    };
    let whole =
        super::foot_corner::restored(kernel, original.borrow(), &made, &arcs, -distance, open)?;
    let Some(mut whole) = whole else {
        return Ok(None);
    };
    let grown = update_result_tolerances(kernel, &mut whole);
    Ok(super::tube_pinch::or_none(grown.map(Some))?.map(|()| whole))
}

/// [`offset_brep_simple`], every corner of a foot round taken as any other face.
fn offset_brep_plain(
    kernel: &mut Kernel,
    original: &mut Brep,
    options: OffsetOptions,
) -> Result<Brep> {
    let saved_key = original.key();
    original.set_key(attributes::original_key(EntityRef::Brep(BrepId::from_index(0))).key);
    let mut records = attributes::simple_records(original);
    let mut store = AttributeStore::default();
    let mut notifications = OffsetNotifications {
        records: &mut records,
        attributes: &mut store,
        original_key_of: &attributes::original_key,
        result_key_of: &attributes::result_key,
        original_curve_ref: &attributes::original_curve,
        result_curve_ref: &attributes::result_curve,
        boolean_source_lists: &attributes::source_lists,
        result_brep: attributes::result_key(EntityRef::Brep(BrepId::from_index(0))),
        merge_identities: Some(&attributes::SimpleIdentities),
    };
    let result = api_offset_brep_full(kernel, Some(original), options, &mut notifications);
    original.set_key(saved_key);
    result
}

/// (not upstream) [`seamed_faces_onto_nets`](super::p1::seamed_faces_onto_nets) with notification
/// identities of its own, preserving `brep`'s own attributes: for a caller that keeps no
/// notification stores.
///
/// # Errors
///
/// Those of [`seamed_faces_onto_nets`](super::p1::seamed_faces_onto_nets) and of carrying the
/// attributes.
pub fn seamed_faces_onto_nets_simple(
    kernel: &mut Kernel,
    brep: &mut Brep,
    nets: Vec<(FaceId, crate::surface::surface::Surface)>,
) -> Result<()> {
    crate::offset::construction::extract::with_simple_notification_stores(brep, |brep, stores| {
        super::p1::seamed_faces_onto_nets(kernel, brep, nets, stores)
    })
}

/// Whether [`offset_brep_simple`] by `distance`, its convex edges extended, leaves out a face of
/// `original` whose surface has no offset there: a bend moved in by its radius or more. The
/// sheet it makes no longer shows where that face was, so nothing built from it can bring
/// the face back.
///
/// Reads the face use and the tolerance the offset itself reads; builds and changes nothing.
///
/// # Errors
/// Those of the face-use lookup and the surface's collapse test, and a cancellation.
pub fn offset_leaves_out_a_face(kernel: &Kernel, original: &Brep, distance: f64) -> Result<bool> {
    let options = OffsetOptions {
        distance,
        extend_convex_edges: true,
        merge_results: true,
    };
    let executive = configured_executive(original, options);
    for id in bp1::faces(original, None)? {
        kernel.check_cancelled(OP_OFFSET)?;
        let faceuse = select_offset_faceuse(
            original,
            id,
            options.extend_convex_edges,
            executive.inset(),
            OP_OFFSET,
        )?;
        let surface = face::surface(original, id)?
            .ok_or_else(|| failed(OP_OFFSET, OffsetFailure::FaceHasNoSurface { face: id }))?;
        let signed = if eu::faceuse_orientation(original, faceuse)? == OrientType::Opposite {
            -executive.offset_distance()
        } else {
            executive.offset_distance()
        };
        if surface.offset_collapses(kernel, signed, executive.approximation_tol_3d() / 10.0)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// (not upstream) [`local_operation`](crate::topology::brep::local_operation::local_operation)
/// with notification identities of its own, as [`offset_brep_simple`]: for a caller that
/// keeps no notification stores (`SmBrep::LocalOperation` on a B-rep of the caller's).
/// The B-rep's attributes stay on its faces as upstream's notifications carry them; its
/// [`Brep::key`] is restored. A complete inward cylindrical or conical draft with fixed
/// axial end planes uses its exact closed radial removal volume before the executive;
/// this also trims intervening walls against the drafted support.
///
/// # Errors
///
/// Those of [`local_operation`](crate::topology::brep::local_operation::local_operation).
pub fn local_operation_simple(
    kernel: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<crate::surface::surface::Surface>,
) -> Result<()> {
    local_operation_simple_for_thread(kernel, b, faces, surfaces, Moves::default()).map(drop)
}

/// (not upstream) [`local_operation_simple`] of one face onto its support moved
/// ([`crate::topology::brep::local_operation::transformed_face_surface`]): onto
/// [`MovedSupport::surface`], and where that is refused onto [`MovedSupport::as_asked`], the same
/// points with the poles and the seam elsewhere. Each is built by the same rules and held to the
/// same checks, and what the first builds stays as it is.
///
/// Only a cancellation ends it at the first. Any other error is that placement's alone, also one
/// no fallback may hide ([`SolidError::is_unported_or_cancelled`]: a pole just outside the top
/// leaves trims that can't be read): the second hides nothing, it is the move asked for, proved
/// from the start.
///
/// # Errors
///
/// Those of [`local_operation_simple`]: the first's, where both are refused.
pub fn local_operation_moved(
    kernel: &mut Kernel,
    b: &mut Brep,
    face: FaceId,
    onto: MovedSupport,
) -> Result<()> {
    let MovedSupport {
        surface,
        turned_over,
        as_asked,
    } = onto;
    let mut onto = |surface, turned_over| {
        let how = Moves {
            turned_over,
            rigid: true,
            ..Moves::default()
        };
        local_operation_simple_for_thread(kernel, b, &[face], vec![surface], how).map(drop)
    };
    let refused = match onto(surface, turned_over) {
        Err(e) if !e.is_cancelled() => e,
        done => return done,
    };
    let Some(asked) = as_asked else {
        return Err(refused);
    };
    match onto(asked, false) {
        Err(e) if !e.is_cancelled() => Err(refused),
        done => done,
    }
}

/// [`local_operation_simple`], and whether it moved a skin of the body over another whole
/// ([`OffsetExecutive::skin_swallowed`]): the faces moved may then be gone.
pub(crate) fn local_operation_simple_swallowing(
    kernel: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<crate::surface::surface::Surface>,
) -> Result<bool> {
    local_operation_simple_for_thread(kernel, b, faces, surfaces, Moves::default())
}

pub(crate) fn local_operation_simple_for_thread(
    kernel: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: Vec<crate::surface::surface::Surface>,
    how: Moves,
) -> Result<bool> {
    if crate::topology::brep::local_operation::contract_complete_cone(kernel, b, faces, &surfaces)?
        .is_some()
    {
        return Ok(false);
    }
    let saved_key = b.key();
    b.set_key(attributes::original_key(EntityRef::Brep(BrepId::from_index(0))).key);
    let mut records = attributes::simple_records(b);
    let mut store = AttributeStore::default();
    let mut notifications = OffsetNotifications {
        records: &mut records,
        attributes: &mut store,
        original_key_of: &attributes::original_key,
        result_key_of: &attributes::result_key,
        original_curve_ref: &attributes::original_curve,
        result_curve_ref: &attributes::result_curve,
        boolean_source_lists: &attributes::source_lists,
        result_brep: attributes::result_key(EntityRef::Brep(BrepId::from_index(0))),
        merge_identities: Some(&attributes::SimpleIdentities),
    };
    let result = crate::topology::brep::local_operation::local_operation_for_thread(
        kernel,
        b,
        faces,
        surfaces,
        &mut notifications,
        how,
    );
    b.set_key(saved_key);
    result
}

/// Carries the own attributes of each entity of `source` in `pairs` (the selected face, and
/// its rims on the ends the sweep caps) onto its partner of a static local operation's swept
/// tool (its wall, and the wall's rims on those ends), using the normal Copy handlers and
/// disjoint source/result identities. The tool's attributes become the copies, all written
/// back at once.
pub(crate) fn copy_local_sweep_attributes(
    kernel: &mut Kernel,
    source: &Brep,
    pairs: &[(EntityRef, EntityRef)],
    target: &mut Brep,
) -> Result<()> {
    let mut store = AttributeStore::default();
    attributes::seed_attributes(source, &attributes::original_key, &mut store)?;
    let mut records = attributes::simple_records(source);
    for &(entity, onto) in pairs {
        let from = attributes::original_key(entity);
        let to = attributes::result_key(onto);
        if !records.contains_key(&to.key) {
            records.insert(to.key, Topology::new());
        }
        crate::topology::topology::notify(
            &mut records,
            &mut store,
            Some(&mut kernel.context),
            NotifyOperation::Copy,
            from,
            Some(to),
            None,
            None,
        )?;
    }
    attributes::write_back_attributes(target, &attributes::result_key, &store)
}

/// (not upstream) [`shell_brep_simple_reporting`]'s body, without its report: a seam turn that
/// failed moves no point of the body (`shell_seams`), and a caller that has inside corners to
/// speak of ([`SimpleShell::sharp_inside`]) asks for the report.
///
/// # Errors
///
/// Those of [`shell_brep_simple_reporting`].
pub fn shell_brep_simple(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<Brep> {
    shell_brep_simple_reporting(kernel, original, options, faces).map(|made| made.shell)
}

/// A shell of [`shell_brep_simple_reporting`]: the body, the seam turns that failed, and the
/// inside corners left sharp.
#[derive(Debug)]
pub struct SimpleShell {
    /// The shell.
    pub shell: Brep,
    /// The faces whose seam was not turned clear of their holes before the shell, or not
    /// turned back after it, each with its cause ([`SeamReport`]).
    pub seams: SeamReport,
    /// The outer rounds whose inside corner this very body has sharp, for want of a round big
    /// enough to build (solidcraft#30027): of the attempt that made it, not of a refused one.
    pub sharp_inside: Vec<SharpInside>,
}

/// (not upstream) [`api_shell_brep_full`] with notification identities of its own,
/// on faces of `original` (`faces` removed: open faces; empty: a closed shell). The
/// source's attributes reach the result as upstream's notifications carry them; the
/// source is not changed. The working copy's cones and cylinders have their seams turned
/// clear of the holes in them first, and the faces the shell keeps are turned back after
/// it (`shell_seams`, solidcore#3353). A turn that fails leaves its face's seam where it
/// was and is reported with its cause in [`SimpleShell::seams`]; it refuses nothing.
///
/// Where that shell is refused, it is made again with the seams also turned clear of the
/// features that break their faces' rims (a notch cut into a cylinder's rim), and with the
/// faces a seam splits apart joined first (#18285): a seam whose end the notch's offset
/// moves off the rim, or a sliver beside a seam whose offset is empty, refuses the offset.
/// Where that still fails, ring-torus bands can also turn their meridians clear of a
/// notched rim (#25115), and after that a sphere whose rims do not run round its axis is
/// placed about the axis they do (#31454), that shell kept only where it passes the full
/// check. Each retry must turn a new seam. The first shell
/// that builds is kept, and if none builds the first refusal stands, unless a retry was
/// cancelled; the last retry's own refusal follows its message, so a reader sees how far the
/// retry got (#22792).
///
/// (not upstream, solidcraft#43041) A closed shell whose inset the merge left open, and that the
/// full check refuses, is made again with the seams turned clear too: where a seam's end moves off
/// the rim of an off-centre reducer, the shell closes over what the merge left there. The first
/// one stands where the second is refused or fails the check as well.
///
/// Where all of these are refused and open faces are pieces of one surface, which the shell
/// joins (`open_splits`), they are made again with the pieces kept apart: walls whose insets
/// meet each other before they reach the opening (a block open at a round along its edge) build
/// with the round in two pieces and are refused with it in one (solidcraft#33991).
///
/// (not upstream, solidcraft#37129) An inward shell that cut two insets where they cross again
/// further along their edge's line, and is refused or lost the hollow behind an open face
/// ([`crate::offset::wall_room::opening_lost`]), is made again without those cuts, as it was made before them. One that lost
/// that hollow either way is refused.
///
/// (not upstream) An inward shell refused after a short wall was taken out of its inset
/// (`short_wall`, solidcraft#37233) is made again with those walls left to the merge, as it was
/// before them: beside another wall that closes up too, the two walls next to the short one are
/// not those that meet. That shell is kept only where it lost no hollow and its wall is nowhere
/// thinner than asked
/// ([`crate::offset::wall_room::wall_kept`]), which is what taking the short wall out is for.
///
/// (not upstream, solidcraft#38534) An inward shell that kept such a wall because a wall beside
/// it goes first is held to the thin wall check and to
/// [`crate::offset::wall_room::opening_partly_lost`]. Where it is refused or fails one, the shell
/// is made again with that wall taken out all the same, as it was made before, and held to the
/// same two checks. Where that is refused too its refusal stands.
///
/// (not upstream, solidcraft#35983) An inward shell refused after a face through the end of a
/// ball's zone was taken as only touching it is made again with that face cut
/// ([`crate::kernel::ZoneCrossings`]), and kept on the same two terms.
///
/// (not upstream, solidcraft#40879) An inward shell refused with a part of a flat's inset left in
/// that has no width, between an open face and a side that moves up to it, is made again without
/// that part ([`crate::kernel::ClosedLedges`]), and kept on the same two terms.
///
/// (not upstream, solidcraft#36820) An inward shell refused with the rim of a dome taken whole where
/// seams and splits cut it in pieces ([`crate::kernel::WholeRims`]) is made again as it was made
/// before that, and what comes of it is the answer, its refusal too: which way a caller tries next
/// can hang on the reason ([`crate::offset::thin_features`]).
///
/// (not upstream, solidcraft#13704) An inward shell refused in all of these ways is made of the
/// body completed past the open faces its hollow is proved not to reach
/// ([`super::closed_short`]), which are to stay.
///
/// (not upstream) An inward shell leaves out of its inset the chamfers beside curved faces that
/// close up in it (`curved_strip`, solidcraft#38322). One refused so, or that fails the validity
/// check ([`passes_its_check`]), or whose wall is somewhere thinner than asked
/// ([`crate::offset::wall_room::wall_kept_closely`]), is made again with them left in, as it was
/// before: a hollow without the chamfer need not close where one with it does. That shell, or its
/// refusal, stands.
///
/// # Errors
///
/// Those of [`api_shell_brep_full`]; a cancellation, or an unported step, of a seam's turn.
pub fn shell_brep_simple_reporting(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    if options.offset.distance >= 0.0 {
        return shell_trying_splits(kernel, original, options, faces);
    }
    kernel.curved_strips.take_out(true);
    let made = shell_or_completed(kernel, original, options, faces);
    if !kernel.curved_strips.take_out(false) {
        return made;
    }
    match made {
        Ok(made)
            if passes_its_check(kernel, &made.shell)?
                && crate::offset::wall_room::wall_kept_closely(
                    kernel,
                    original,
                    &made.shell,
                    faces,
                    -options.offset.distance,
                )? =>
        {
            Ok(made)
        }
        Err(e) if e.is_cancelled() => Err(e),
        _ => shell_or_completed(kernel, original, options, faces),
    }
}

/// Whether `made` passes the validity check at its last level, which a caller holds a shell to. A
/// check that cannot be run counts as passed: the caller's own decides.
fn passes_its_check(kernel: &mut Kernel, made: &Brep) -> Result<bool> {
    use crate::topology::brep::validation::{check_brep, CheckLevel};
    let mut read = made.clone_standing_for_self_keeping_definitions()?;
    match check_brep(kernel, &mut read, CheckLevel::Level2) {
        Ok(check) => Ok(check.is_valid()),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(true),
    }
}

/// [`shell_brep_simple_reporting`]'s inward shell, with the closed chamfers beside curved faces
/// taken as the kernel says: of the body as it stands, then of the body completed past the open
/// faces its hollow does not reach.
fn shell_or_completed(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    match shell_as_it_stands(kernel, original, options, faces) {
        Err(e) if !e.is_cancelled() => shell_completed(kernel, original, options, faces, e),
        r => r,
    }
}

/// [`shell_brep_simple_reporting`]'s inward shell that was `refused`, of the body completed past
/// the open faces its hollow does not reach; that refusal where there are none, and where this
/// shell is refused too or lost the hollow behind another open face.
fn shell_completed(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
    refused: SolidError,
) -> Result<SimpleShell> {
    use crate::offset::wall_room;
    let wall = -options.offset.distance;
    let closed = super::closed_short::staying_closed(kernel, original, faces, wall)?;
    if closed.is_empty() {
        return Err(refused);
    }
    kernel.inset_crossings.set_cut(true);
    kernel.short_walls.take_stayed();
    let made = taking_rims_whole(kernel, |k| {
        shell_trying_clearances(k, original, options, faces, OpenSplits::Completed)
    });
    kernel.inset_crossings.set_cut(false);
    let stayed = kernel.short_walls.take_stayed();
    let kept = made.and_then(|made| {
        let shell = &made.shell;
        // (a short wall kept because a wall beside it goes first is judged as in
        // `shell_judging_short_walls`)
        let lost = wall_room::opening_lost(kernel, original, shell, faces, &closed, wall)?
            || stayed
                && (wall_room::opening_partly_lost(kernel, original, shell, faces, &closed, wall)?
                    || !wall_room::wall_kept(kernel, original, shell, faces, wall)?);
        Ok((!lost).then_some(made))
    });
    match kept {
        Ok(Some(made)) => Ok(made),
        Err(e) if e.is_cancelled() => Err(e),
        _ => Err(refused),
    }
}

/// [`shell_brep_simple_reporting`]'s inward shell of the body as it stands.
fn shell_as_it_stands(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    kernel.closed_ledges.leave_out(false);
    if options.offset.extend_convex_edges {
        let (mut seams, mut sharp_inside) = (SeamReport::default(), Vec::new());
        let mitred =
            with_foot_corners(kernel, original, options.offset.distance, faces, |k, b| {
                let made = shell_rounding_parted_edges(k, b, options, faces)?;
                (seams, sharp_inside) = (made.seams, made.sharp_inside);
                Ok(made.shell)
            })?;
        if let Some(shell) = mitred {
            // (the faces of the result are numbered afresh)
            seams.not_restored.clear();
            return Ok(SimpleShell {
                shell,
                seams,
                sharp_inside,
            });
        }
    }
    kernel.closed_ledges.leave_out(false);
    let first = shell_rounding_parted_edges(kernel, original, options, faces);
    let met = kernel.closed_ledges.leave_out(false);
    let refused = match first {
        Err(e) if met && !e.is_cancelled() => e,
        r => return r,
    };
    kernel.closed_ledges.leave_out(true);
    let again = shell_rounding_parted_edges(kernel, original, options, faces);
    kernel.closed_ledges.leave_out(false);
    whole_or_refused(kernel, original, options, faces, again, refused)
}

/// [`shell_brep_simple_reporting`]'s inward shell, with the flats that close beside an open face
/// taken as the kernel says: with sharp corners, then with the round along its parted edges.
fn shell_rounding_parted_edges(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    kernel.parted_edges.set_rounded(false);
    let first = shell_cutting_zone_ends(kernel, original, options, faces);
    let met = kernel.parted_edges.set_rounded(false);
    let refused = match first {
        Err(e) if met && !e.is_cancelled() => e,
        r => return r,
    };
    kernel.parted_edges.set_rounded(true);
    kernel.short_walls.take_stayed();
    let again = shell_trying_splits(kernel, original, options, faces);
    kernel.parted_edges.set_rounded(false);
    whole_or_refused(kernel, original, options, faces, again, refused)
}

/// [`shell_brep_simple_reporting`]'s inward shell, with a face through the end of a ball's zone
/// taken as touching it, then cut.
fn shell_cutting_zone_ends(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    kernel.zone_crossings.set_cut(false);
    let first = shell_judging_short_walls(kernel, original, options, faces);
    let met = kernel.zone_crossings.set_cut(false);
    let refused = match first {
        Err(e) if met && !e.is_cancelled() => e,
        r => return r,
    };
    kernel.zone_crossings.set_cut(true);
    let again = shell_judging_short_walls(kernel, original, options, faces);
    kernel.zone_crossings.set_cut(false);
    whole_or_refused(kernel, original, options, faces, again, refused)
}

/// The shell `again`, a second try at one that was `refused`, where it lost no hollow and its
/// wall is nowhere thinner than asked; else that refusal. One that kept a short wall because a
/// wall beside it goes first (solidcraft#38534) is to have lost no part of a hollow either.
///
/// # Errors
///
/// `refused`; a cancellation.
fn whole_or_refused(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
    again: Result<SimpleShell>,
    refused: SolidError,
) -> Result<SimpleShell> {
    use crate::offset::wall_room;
    let wall = -options.offset.distance;
    let stayed = kernel.short_walls.take_stayed();
    let kept = again.and_then(|made| {
        let shell = &made.shell;
        let lost = wall_room::opening_lost(kernel, original, shell, faces, &[], wall)?
            || (stayed
                && wall_room::opening_partly_lost(kernel, original, shell, faces, &[], wall)?);
        let whole = !lost && wall_room::wall_kept(kernel, original, shell, faces, wall)?;
        Ok(whole.then_some(made))
    });
    match kept {
        Ok(Some(made)) => Ok(made),
        Err(e) if e.is_cancelled() => Err(e),
        _ => Err(refused),
    }
}

/// [`shell_brep_simple_reporting`]'s inward shell, with the faces through the end of a ball's zone
/// taken as the kernel says: with the short walls of its inset taken out, then left alone.
fn shell_judging_short_walls(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    use crate::offset::wall_room;
    let wall = -options.offset.distance;
    kernel.short_walls.take_stayed();
    let (first, met) = shell_taking_short_walls(kernel, original, options, faces);
    if !kernel.short_walls.take_stayed() {
        return match first {
            Err(e) if met && !e.is_cancelled() => {
                shell_leaving_short_walls(kernel, original, options, faces, e)
            }
            r => r,
        };
    }
    match first {
        Ok(made) => {
            let shell = &made.shell;
            if !wall_room::opening_partly_lost(kernel, original, shell, faces, &[], wall)?
                && wall_room::wall_kept(kernel, original, shell, faces, wall)?
            {
                return Ok(made);
            }
        }
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => {}
    }
    kernel.short_walls.set_none_stay(true);
    let (before, met) = shell_taking_short_walls(kernel, original, options, faces);
    let before = match before {
        Err(e) if met && !e.is_cancelled() => {
            shell_leaving_short_walls(kernel, original, options, faces, e)
        }
        r => r,
    };
    kernel.short_walls.set_none_stay(false);
    let made = before?;
    let shell = &made.shell;
    if !wall_room::opening_partly_lost(kernel, original, shell, faces, &[], wall)?
        && wall_room::wall_kept(kernel, original, shell, faces, wall)?
    {
        return Ok(made);
    }
    // not a refusal for a thin feature: nothing is taken off the part to try again
    Err(SolidError::offset(
        OP_EXTENDED,
        OffsetFailure::ShellHollowNotKept {
            distance: options.offset.distance,
        },
    ))
}

/// [`shell_cutting_again`] with the short walls of the inset taken out, and whether one was.
fn shell_taking_short_walls(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> (Result<SimpleShell>, bool) {
    kernel.short_walls.leave_alone(false);
    let made = shell_cutting_again(kernel, original, options, faces);
    (made, kernel.short_walls.leave_alone(false))
}

/// The shell made again with the short walls left to the merge, after `refused`: kept only where
/// it lost no hollow and keeps the wall, else `refused` stands.
fn shell_leaving_short_walls(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
    refused: SolidError,
) -> Result<SimpleShell> {
    kernel.short_walls.leave_alone(true);
    let again = shell_trying_splits(kernel, original, options, faces);
    kernel.short_walls.leave_alone(false);
    whole_or_refused(kernel, original, options, faces, again, refused)
}

/// [`shell_brep_simple_reporting`]'s inward shell, with the short walls of its inset taken as the
/// kernel says: with the insets cut where they cross again, then without.
fn shell_cutting_again(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    let wall = -options.offset.distance;
    kernel.inset_crossings.set_cut(true);
    let first = shell_trying_splits(kernel, original, options, faces);
    let cut = kernel.inset_crossings.set_cut(false);
    let refused = match first {
        Ok(made)
            if !crate::offset::wall_room::opening_lost(
                kernel,
                original,
                &made.shell,
                faces,
                &[],
                wall,
            )? =>
        {
            return Ok(made)
        }
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(_) => None,
        Err(e) => Some(e),
    };
    if cut {
        let again = shell_trying_splits(kernel, original, options, faces);
        match again {
            Ok(made)
                if !crate::offset::wall_room::opening_lost(
                    kernel,
                    original,
                    &made.shell,
                    faces,
                    &[],
                    wall,
                )? =>
            {
                return Ok(made)
            }
            Err(e) if e.is_cancelled() || refused.is_none() => return Err(e),
            _ => {}
        }
    }
    Err(refused.unwrap_or_else(|| {
        let what = crate::error::offset::Unsoundness::NotManifoldSolid;
        SolidError::offset(OP_EXTENDED, OffsetFailure::Unsound { what })
    }))
}

/// [`shell_brep_simple_reporting`]'s shell, with an inset's crossings taken as the kernel says.
fn shell_trying_splits(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    kernel.work_counters.add_shell();
    if faces.is_empty() && options.create_offset_solid && options.offset.merge_results {
        if let Some(shell) = super::patch_solid::build(kernel, original, options.offset.distance)? {
            return Ok(SimpleShell {
                shell,
                seams: SeamReport::default(),
                // (one sheet thickened: it has no rounds to take off)
                sharp_inside: Vec::new(),
            });
        }
    }
    taking_rims_whole(kernel, |k| {
        shell_joined_or_apart(k, original, options, faces)
    })
}

/// The shell `make` gives with the rims of open domes taken whole ([`crate::kernel::WholeRims`]);
/// where that is refused and changed what was made, what `make` gives without.
///
/// # Errors
///
/// Those of `make`; of the second time, where it is made twice.
fn taking_rims_whole(
    kernel: &mut Kernel,
    make: impl Fn(&mut Kernel) -> Result<SimpleShell>,
) -> Result<SimpleShell> {
    kernel.whole_rims.take(true);
    let first = make(kernel);
    let met = kernel.whole_rims.take(false);
    match first {
        Err(e) if met && !e.is_cancelled() => make(kernel),
        made => made,
    }
}

/// [`shell_trying_splits`], with the rims of open domes taken as the kernel says.
///
/// (not upstream, solidcraft#46240) Where an inward shell open at pieces of one surface is refused,
/// its cavity is made of the body with those made one face first, so that its seams are turned
/// clear as on a body never split. Turned on the pieces, they come to stand elsewhere, and the
/// joined face can be refused. The cavity is taken from the body as given, which keeps its split.
/// Only then are the pieces taken apart, which can leave out the rim of a dome.
///
/// # Errors
///
/// Those of finding and joining the pieces and of the shells; a cancellation.
fn shell_joined_or_apart(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<SimpleShell> {
    let refused =
        match shell_trying_clearances(kernel, original, options, faces, OpenSplits::Joined) {
            Err(e) if !e.is_cancelled() => e,
            r => return r,
        };
    if options.offset.distance >= 0.0 {
        return Err(refused);
    }
    match super::open_splits::any(kernel, original, faces) {
        Ok(false) => return Err(refused),
        Err(e) if e.is_cancelled() => return Err(e),
        // where even finding them fails, it fails the join too
        Ok(true) | Err(_) => {}
    }
    if let Some((whole, open)) = with_open_pieces_joined(kernel, original, options, faces)? {
        let of_whole = OpenSplits::Of(original, faces);
        match shell_trying_clearances(kernel, &whole, options, &open, of_whole) {
            Err(e) if !e.is_cancelled() => {}
            r => return r,
        }
    }
    match shell_trying_clearances(kernel, original, options, faces, OpenSplits::Apart) {
        Err(e) if !e.is_cancelled() => Err(refused),
        r => r,
    }
}

/// A copy of `original` with the pieces of one surface among its open faces `faces` made one
/// ([`super::open_splits::join`]), and the faces open there; `None` for an outward offset, and
/// where there is nothing to join or it fails.
///
/// # Errors
///
/// That of copying `original`; a cancellation.
fn with_open_pieces_joined(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    let wall = -options.offset.distance;
    if wall <= 0.0 || faces.len() < 2 {
        return Ok(None);
    }
    let mut whole = original.clone_standing_for_self_keeping_definitions()?;
    let mut open = faces.to_vec();
    match super::open_splits::join(kernel, &mut whole, &mut open, wall) {
        Ok(true) => Ok(Some((whole, open))),
        Err(e) if e.is_cancelled() => Err(e),
        // the shell of the pieces says what is wrong with them
        Ok(false) | Err(_) => Ok(None),
    }
}

/// [`shell_brep_simple_reporting`] with the open faces' pieces as `splits` says: the shell,
/// and where it is refused the retries with the seams turned clear. With [`OpenSplits::Of`] the
/// seams turned are those of the cavity's body, `original`, and the cavity is taken from the body
/// and the open faces `splits` names.
fn shell_trying_clearances(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
    splits: OpenSplits<'_>,
) -> Result<SimpleShell> {
    use crate::offset::shell_seams::Clearance;
    let _ = kernel.open_insets.take();
    let (mut source, mut cleared) = cleared_source(kernel, original, faces, Clearance::Holes)?;
    let first = shell_of_cleared(kernel, &mut source, &mut cleared, options, faces, splits);
    let left_open = kernel.open_insets.take();
    let refused = match first {
        // (#24729) An offset face whose trims cannot be implanted refuses the shape this
        // shell made, not the source: the retries make theirs from the source again.
        Err(e @ SolidError::FaceTrimsUnavailable { .. }) => {
            let what = crate::error::offset::Unsoundness::NotManifoldSolid;
            Failure::new(OP_SHELL, OffsetFailure::Unsound { what })
                .caused_by(e)
                .into_error()
        }
        Err(e) if !e.is_unported_or_cancelled() => e,
        Ok(made) if left_open && fails_the_check(kernel, original, &made.shell)? => {
            return match shell_with_rim_clearance(kernel, original, options, faces, splits) {
                Ok(Ok(again)) if !fails_the_check(kernel, original, &again.shell)? => Ok(again),
                Err(e) if e.is_cancelled() => Err(e),
                _ => Ok(made),
            };
        }
        r => return r,
    };
    match shell_with_rim_clearance(kernel, original, options, faces, splits) {
        Ok(Ok(shell)) => Ok(shell),
        Err(e) if e.is_cancelled() => Err(e),
        Ok(Err(Some(retry))) => Err(refused.with_retry("with the seams turned clear", retry)),
        _ => Err(refused),
    }
}

/// Whether the full check finds faults in the shell `made` that `original` does not have. A check
/// that cannot run finds none.
///
/// # Errors
///
/// A cancellation of a check; those of copying the bodies.
fn fails_the_check(kernel: &mut Kernel, original: &Brep, made: &Brep) -> Result<bool> {
    let mut check = |b: &Brep| -> Result<_> {
        let mut copy = b.clone_standing_for_self()?;
        match standing(kernel, &mut copy) {
            Err(e) if e.is_cancelled() => Err(e),
            checked => Ok(checked.ok()),
        }
    };
    let Some(found) = check(made)?.filter(|s| s.check.failures().next().is_some()) else {
        return Ok(false);
    };
    Ok(check(original)?.is_none_or(|had| !found.check.failures_beyond(&had.check).is_empty()))
}

/// Try the cone and cylinder rim clearance first so a shell it can already build keeps
/// its parameterisation. Apply the toroidal clearance to the same working copy only after
/// that attempt, and place the spheres' poles on a fresh copy last: the rim clearance can run
/// a half ball's seam across its face, pole to pole, and then neither part of the face has the
/// rim's axis (#31454). A shell made with a seam turned so keeps poles on its rim; it is the
/// answer only where the one with the sphere placed is refused. The bands of
/// [`Clearance::SlantedRims`] come after all of these, on a fresh copy too, so that a shell one
/// of them builds keeps the seams it has (#36539); they are not tried where a shell with a
/// pole on its rim was already made. `Ok(Err(_))` means no further
/// shell was built: it holds the last retry's refusal, `None` where no clearance turned a seam
/// to try or no try was refused for a reason of its own (an unported step, work given up).
fn shell_with_rim_clearance(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
    splits: OpenSplits<'_>,
) -> Result<core::result::Result<SimpleShell, Option<SolidError>>> {
    use crate::offset::shell_seams::{seams_clear_of_loops, Clearance};
    let tori = Clearance::TorusRims(options.offset.distance);
    let (mut source, mut cleared) = cleared_source(kernel, original, faces, Clearance::Features)?;
    let mut tried = cleared.features;
    let mut refusal = None;
    let mut pole_on_rim = None;
    for clearance in [
        Clearance::Features,
        tori,
        Clearance::SpherePoles,
        Clearance::SlantedRims,
    ] {
        let fresh = matches!(clearance, Clearance::SpherePoles | Clearance::SlantedRims);
        // a shell already made, its pole on a rim, stands
        if clearance == Clearance::SlantedRims && pole_on_rim.is_some() {
            break;
        }
        if fresh {
            (source, cleared) = match cleared_source(kernel, original, faces, clearance) {
                Err(e) if !e.is_cancelled() => break,
                r => r?,
            };
            tried = cleared.features;
        }
        if clearance == tori || (fresh && tried > 0) {
            let more = match seams_clear_of_loops(kernel, &mut source, faces, tori) {
                Err(e) if !e.is_cancelled() => break,
                r => r?,
            };
            if clearance == tori {
                tried = more.features;
            }
            cleared.turned.extend(more.turned);
            cleared.not_cleared.extend(more.not_cleared);
        }
        if tried == 0 {
            continue;
        }
        match shell_of_cleared(kernel, &mut source, &mut cleared, options, faces, splits) {
            // A ball whose rim another face breaks (at a block's corner) can close about its new
            // axis with a vertex off its faces: the first refusal says more than that body's.
            Ok(made) if fresh => {
                let mut copy = made.shell.clone_standing_for_self()?;
                let checked = crate::error::ignored(standing(kernel, &mut copy))?;
                if checked.is_some_and(|s| s.check.failures().next().is_none()) {
                    return Ok(Ok(made));
                }
            }
            Ok(made) if cleared.pole_on_rim => {
                pole_on_rim.get_or_insert(made);
            }
            Ok(made) => return Ok(Ok(made)),
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e @ SolidError::FaceTrimsUnavailable { .. }) => refusal = Some(e),
            Err(e) if e.is_unported_or_cancelled() => break,
            Err(e) => refusal = Some(e),
        }
    }
    Ok(pole_on_rim.ok_or(refusal))
}

/// [`shell_brep_simple_reporting`]'s working copy of `original`, with the seams of its cones
/// and cylinders turned clear of `clearance` (`faces` open), and the turns made.
///
/// # Errors
///
/// Those of copying `original`; a cancellation, or an unported step, of a seam's turn.
fn cleared_source(
    kernel: &mut Kernel,
    original: &Brep,
    faces: &[FaceId],
    clearance: crate::offset::shell_seams::Clearance,
) -> Result<(Brep, crate::offset::shell_seams::SeamsCleared)> {
    // The working copy keeps the faces' definitions (not upstream: an exact round's
    // definition rides beside its net, #2485), so that a round offsets by its definition
    // (#2487: the round of the moved radius on the offset supports), never by its net.
    let mut source = original.clone_standing_for_self_keeping_definitions()?;
    // (not upstream, solidcore#3353) a cylinder's seam turned clear of the holes in it, so
    // that no hole's offset crosses it; turned back on the faces the shell keeps
    let cleared =
        crate::offset::shell_seams::seams_clear_of_loops(kernel, &mut source, faces, clearance)?;
    Ok((source, cleared))
}

/// The shell of the working copy `source` ([`cleared_source`]), its seams turned back by
/// `cleared` on the faces the shell keeps.
///
/// # Errors
///
/// Those of [`api_shell_brep_full`]; a cancellation, or an unported step, of a seam's turn.
fn shell_of_cleared(
    kernel: &mut Kernel,
    source: &mut Brep,
    cleared: &mut crate::offset::shell_seams::SeamsCleared,
    options: ShellOptions,
    faces: &[FaceId],
    splits: OpenSplits<'_>,
) -> Result<SimpleShell> {
    // the body the cavity is taken from, its open faces, and how the cavity is made
    let mut given = match splits {
        OpenSplits::Of(body, _) => Some(body.clone_standing_for_self_keeping_definitions()?),
        _ => None,
    };
    let of_given = given.is_some();
    let (hollowed, faces, splits) = match (given.as_mut(), splits) {
        (Some(body), OpenSplits::Of(_, open)) => (body, open, OpenSplits::Of(source, faces)),
        (_, splits) => (source, faces, splits),
    };
    let source_id = BrepId::from_index(0);
    hollowed.set_key(attributes::original_key(EntityRef::Brep(source_id)).key);
    let mut records = attributes::simple_records(hollowed);
    let mut store = AttributeStore::default();
    let mut notifications = OffsetNotifications {
        records: &mut records,
        attributes: &mut store,
        original_key_of: &attributes::original_key,
        result_key_of: &attributes::result_key,
        original_curve_ref: &attributes::original_curve,
        result_curve_ref: &attributes::result_curve,
        boolean_source_lists: &attributes::source_lists,
        result_brep: attributes::result_key(EntityRef::Brep(source_id)),
        merge_identities: Some(&attributes::SimpleIdentities),
    };
    let selections: Vec<Option<FaceKey>> = faces.iter().map(|&f| Some((source_id, f))).collect();
    let (mut shell, sharp_inside) = api_shell_brep_full_as(
        kernel,
        Some(BrepRef {
            brep: hollowed,
            handle: source_id,
        }),
        options,
        &selections,
        &ShellCopyIdentities {
            key_of: &attributes::copy_key,
            curve_ref: &attributes::copy_curve,
            boolean_source_lists: &attributes::copy_source_lists,
        },
        &mut notifications,
        splits,
    )?;
    // (the body given was never turned)
    let turned = if of_given { &[][..] } else { &cleared.turned };
    let not_restored = crate::offset::shell_seams::seams_back(kernel, &mut shell, turned)?;
    Ok(SimpleShell {
        shell,
        seams: SeamReport {
            not_cleared: core::mem::take(&mut cleared.not_cleared),
            not_restored,
        },
        sharp_inside,
    })
}

/// `SmOffsetGeometryCreation(distance, approx_tol_3d).FaceuseOffset(faceuse, TRUE)`: the
/// face's surface offset by `distance` along the normal of the source face use (against
/// it for an opposite one), made analytic when possible, its self-intersections skipped.
/// `None` when no offset surface was made.
///
/// # Errors
///
/// Those of `FaceuseOffset` (the face use's face, its surface, the offset surface).
pub fn faceuse_offset(
    kernel: &Kernel,
    original: &Brep,
    faceuse: FaceuseId,
    distance: f64,
    approx_tol_3d: f64,
) -> Result<Option<crate::surface::surface::Surface>> {
    let creator = crate::offset::offset_geometry_creation::OffsetGeometryCreation::new(
        distance,
        approx_tol_3d,
    );
    Ok(super::face::build(kernel, &creator, original, faceuse, true)?.0)
}

/// The unit `axis` of a cone, a point `origin` of it, and the cone's radius
/// `radius + tan_angle h` at the height `h` along the axis from there.
pub(super) struct ConeEquation {
    origin: crate::math::Point3,
    pub(super) axis: Vec3,
    radius: f64,
    tan_angle: f64,
}

/// The equation of `surface`, where it is a cone or a cylinder.
pub(super) fn cone_equation(surface: &crate::surface::surface::Surface) -> Option<ConeEquation> {
    use crate::surface::implicit::{AnalyticSupport, Implicit};
    match AnalyticSupport::of(surface)?.implicit() {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => Some(ConeEquation {
            origin,
            axis,
            radius,
            tan_angle,
        }),
        _ => None,
    }
}

/// A point and the unit normal of `surface`, where it is a plane.
fn plane_equation(
    surface: &crate::surface::surface::Surface,
) -> Option<(crate::math::Point3, Vec3)> {
    use crate::surface::implicit::{AnalyticSupport, Implicit};
    match AnalyticSupport::of(surface)?.implicit() {
        Implicit::Plane { origin, normal } => Some((origin, normal)),
        _ => None,
    }
}

/// (not upstream, solidcore#3353) Whether the inset by `wall` (> 0) of face `face` of the
/// solid `original` leaves no offset surface (a cylinder, cone, sphere or torus shrunk onto
/// its spine, a round offset by its radius): the face use and distance the extended inset's
/// executive offsets it with (`select_offset_faceuse`, `|distance|`), at the input's
/// tolerance, as `offset_face_prefix` makes it a collapsed face.
///
/// # Errors
///
/// Those of the face use's selection and of `FaceuseOffset`.
pub(crate) fn inset_face_collapses(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    wall: f64,
) -> Result<bool> {
    Ok(inset_surface(kernel, original, face, wall, original.tolerance())?.is_none())
}

/// (not upstream, solidcore#3454) The surface of the inset by `wall` (> 0) of face `face`
/// of the solid `original`, as the extended inset's executive makes it at its approximation
/// tolerance `tolerance` ([`inset_face_collapses`]); `None` where the inset leaves no surface.
///
/// # Errors
///
/// Those of the face use's selection and of `FaceuseOffset`.
pub(super) fn inset_surface(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    wall: f64,
    tolerance: f64,
) -> Result<Option<crate::surface::surface::Surface>> {
    let faceuse = select_offset_faceuse(original, face, true, true, OP_EXTENDED)?;
    let creator =
        crate::offset::offset_geometry_creation::OffsetGeometryCreation::new(wall, tolerance);
    Ok(super::face::build(kernel, &creator, original, faceuse, true)?.0)
}

/// Not upstream (solidcraft#39494): takes every face out of `b`, an inset that leaves nothing of
/// its body: the result without faces an inset whose every face is excess gives (#2092).
///
/// # Errors
///
/// Those of the removal.
fn remove_every_face(kernel: &mut Kernel, b: &mut Brep) -> Result<()> {
    let faces = bp1::faces(b, None)?;
    b.set_editing_enabled(true);
    crate::topology::brep::p5::remove_faces(kernel, b, true, &faces)
}

fn configured_executive(original: &Brep, options: OffsetOptions) -> OffsetExecutive {
    let mut executive = OffsetExecutive::new(
        OffsetOperation::SolidOffset,
        options.distance.abs(),
        original.tolerance(),
    );
    executive.set_inset(options.distance < 0.0);
    executive.set_extend_convex_edges(options.extend_convex_edges);
    executive.set_merge_results(options.merge_results);
    executive
}

pub(super) fn configured_shell_executive(
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
) -> OffsetExecutive {
    let mut executive = configured_executive(original, options.offset);
    executive.set_shell_faces(faces);
    executive.set_create_offset_solid(options.create_offset_solid);
    executive.shell_cavity = true;
    executive
}

/// Not upstream (solidcore#3762): the sharp inset of the solid `b` (`options` an inward
/// offset with its convex edges extended) made from `b` with every neck narrower than two
/// insets cut out ([`super::consumed::bridge_cut`]): each head's inset, the neck holding
/// none. `None` where `options` is no sharp inset or `b` has no such neck. For a caller
/// whose plain inset of `b` was refused.
///
/// # Errors
///
/// Those of the cut and of the offset of what is left.
pub fn inset_cutting_necks(
    kernel: &mut Kernel,
    b: &Brep,
    options: OffsetOptions,
) -> Result<Option<Brep>> {
    if !(options.distance < 0.0 && options.extend_convex_edges) {
        return Ok(None);
    }
    let t = -options.distance;
    // keeping the faces' definitions: every face the inset keeps is offset by its own
    // definition (a round by its radius), as the plain inset offsets `b` itself
    let mut source = b.clone_standing_for_self_keeping_definitions()?;
    let mut cut_any = false;
    for _ in 0..b.face_list().len() {
        let Some(cut) = super::consumed::bridge_cut(kernel, &source, &[], t)? else {
            break;
        };
        source = cut;
        cut_any = true;
    }
    if !cut_any {
        return Ok(None);
    }
    offset_brep_simple(kernel, &mut source, options).map(Some)
}

/// Not upstream (solidcore#3762): the cavity of the sharp inward shell of `original` made
/// from `original` with its necks narrower than two walls cut out
/// ([`super::consumed::regularize_with`]), the openings `faces` found again on their planes;
/// `None` where it has no such neck or that offset fails too (the caller keeps its own).
fn shell_cutting_necks(
    kernel: &mut Kernel,
    original: &Brep,
    options: ShellOptions,
    faces: &[FaceId],
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    let t = -options.offset.distance;
    let mut attributed = original.clone_standing_for_self_keeping_definitions()?;
    attributes::write_back_attributes(
        &mut attributed,
        notifications.original_key_of,
        notifications.attributes,
    )?;
    let Some((mut source, open)) =
        super::consumed::regularize_with(kernel, &attributed, faces, t, true)?
    else {
        return Ok(None);
    };
    match super::isolated::shell_offset(
        kernel,
        &mut source,
        options,
        &open,
        false,
        LoopGaps::default(),
        notifications,
    ) {
        Ok(made) if brep_is_manifold_solid(&made)? => Ok(Some(made)),
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(None),
    }
}

/// The offset of a shell ([`run_shell_offset_closing`]). (Not upstream, solidcraft#37182) A
/// sharp inward shell of a solid whose offset faces do not merge, a corner needing a tolerance
/// that reaches another one, is offset again with the narrow gaps in their loops closed too
/// ([`LoopGaps::PastTolerance`]). Where that does not make a solid, the first refusal stands.
/// When that is, the kernel says ([`GapClosing`]): a caller with other ways to make the shell has
/// them come first, as each run is a whole offset.
/// With it, the outer rounds whose inside corner it has sharp ([`SharpInside`]).
///
/// # Errors
///
/// Those of the first offset; a cancellation, or the work budget spent, of the second.
fn run_shell_offset(
    kernel: &mut Kernel,
    original: &mut Brep,
    options: ShellOptions,
    faces: &[FaceId],
    notifications: &mut OffsetNotifications<'_>,
    splits: OpenSplits<'_>,
) -> Result<(Brep, Vec<SharpInside>)> {
    let mut run = |kernel: &mut Kernel, original: &mut Brep, gaps| {
        run_shell_offset_closing(
            kernel,
            original,
            options,
            faces,
            notifications,
            splits,
            gaps,
        )
    };
    let sharp_inward = options.offset.distance < 0.0 && options.offset.extend_convex_edges;
    let closing = kernel.narrow_gaps.closing();
    if closing == GapClosing::First && sharp_inward && brep_is_manifold_solid(original)? {
        let made = run(kernel, original, LoopGaps::PastTolerance)?;
        if brep_is_manifold_solid(&made.0)? {
            return Ok(made);
        }
        let what = crate::error::offset::Unsoundness::NotManifoldSolid;
        return Err(Failure::new(OP_SHELL, OffsetFailure::Unsound { what }).into_error());
    }
    let refused = match run(kernel, original, LoopGaps::default()) {
        Err(e)
            if sharp_inward
                && matches!(
                    e.boolean_failure(),
                    Some(BooleanFailure::MergedVertexReaches { .. })
                )
                && brep_is_manifold_solid(original)? =>
        {
            e
        }
        made => return made,
    };
    if closing == GapClosing::Never {
        kernel.narrow_gaps.note();
        return Err(refused);
    }
    match run(kernel, original, LoopGaps::PastTolerance) {
        Ok(made) if brep_is_manifold_solid(&made.0)? => Ok(made),
        Err(e) if e.is_cancelled() => Err(e),
        _ => Err(refused),
    }
}

/// One run of [`run_shell_offset`], closing the `gaps` in the offset faces' loops.
fn run_shell_offset_closing(
    kernel: &mut Kernel,
    original: &mut Brep,
    options: ShellOptions,
    faces: &[FaceId],
    notifications: &mut OffsetNotifications<'_>,
    splits: OpenSplits<'_>,
    gaps: LoopGaps,
) -> Result<(Brep, Vec<SharpInside>)> {
    let mut corners = Vec::new();
    // Both a consumed protrusion and a chart seam crossed by an expanding bore
    // change the cavity's boundary, not the skin shell_difference subtracts from.
    let regularized = if options.offset.distance < 0.0
        && options.offset.extend_convex_edges
        && brep_is_manifold_solid(original)?
    {
        let t = -options.offset.distance;
        let (from, faces) = match splits {
            OpenSplits::Of(whole, open) => (whole, open),
            _ => (&*original, faces),
        };
        let mut attributed = from.clone_standing_for_self_keeping_definitions()?;
        let key_of = notifications.original_key_of;
        if matches!(splits, OpenSplits::Of(..)) {
            // (its attributes are its own still, not in the caller's stores as the input's are)
            let mut own = AttributeStore::default();
            attributes::seed_attributes(from, key_of, &mut own)?;
            attributes::clear_offset_roles_in_store(from, key_of, &mut own)?;
            attributes::write_back_attributes(&mut attributed, key_of, &own)?;
        } else {
            attributes::write_back_attributes(&mut attributed, key_of, notifications.attributes)?;
        }
        // (not upstream, solidcore#3454) an edge whose inset passes the opening's plane:
        // the source is cut at that plane and each side's cavity made on its own
        if let Some(cavity) =
            super::past_opening::cavity(kernel, &attributed, faces, options, notifications)?
        {
            return Ok((cavity, corners));
        }
        // (not upstream, solidcraft#40880) an open rim that the wall covers: its two outlines pass
        // each other as they move
        if let Some(cavity) =
            super::covered_opening::cavity(kernel, &attributed, faces, options, notifications)?
        {
            return Ok((cavity, corners));
        }
        // (not upstream, solidcraft#13704) a hollow that closes before it reaches an opening
        if matches!(splits, OpenSplits::Completed) {
            if let Some(cavity) =
                super::closed_short::cavity(kernel, &attributed, faces, options, notifications)?
            {
                return Ok((cavity, corners));
            }
        }
        // (not upstream, solidcraft#29672) a rod whose modelled thread the wall consumes: its
        // cavity is its core's
        let core = screw_reach::thread_core::rod_core(kernel, &attributed, faces, t)?;
        let clipped = if core.is_some() {
            core
        } else {
            // (not upstream, solidcraft#22792) nor does the wall keep a thread on a foot, or one
            // with a chamfered end: the cavity is that of the body with the thread's core in its
            // place
            let cored = screw_reach::thread_off::threads_off(kernel, &attributed, faces, t)?;
            let (from, kept) = cored
                .as_ref()
                .map_or((&attributed, faces), |(b, open)| (b, open.as_slice()));
            super::consumed::regularize(kernel, from, kept, t)?.or(cored)
        };
        let mut was_clipped = clipped.is_some();
        let (mut source, mut open) = clipped.unwrap_or_else(|| (attributed, faces.to_vec()));
        // (not upstream, solidcore#3361) a thread whose teeth the wall consumes: the source
        // with its teeth filled to the root cylinder
        if let Some(filled) = super::consumed_thread::regularize(kernel, &source, &open, t)? {
            source = filled;
            was_clipped = true;
        }
        // (not upstream, solidcraft#33991) an open face that ends before a wall's offset meets
        // its surface, at a split from the next open face on that surface
        let joined = match splits {
            OpenSplits::Of(..) => true,
            OpenSplits::Apart => false,
            OpenSplits::Joined | OpenSplits::Completed => {
                super::open_splits::join(kernel, &mut source, &mut open, t)?
            }
        };
        let trims = super::cap_trims::defer(kernel, &mut source, &mut open, t)?;
        let sharpened = super::cancel::privately(kernel, |kernel| {
            crate::offset::offset_faces::sharpen_inside_rounds(kernel, &mut source, &open, t)
        })?;
        corners = sharpened.corners;
        let seams = super::spline_seams::clear_crossed_seams(kernel, &mut source, &open, t)?;
        // A closed shell needs the planes too: offset as a net, a flat triangle drawn to a
        // point gives a wall that is too thin beside that point.
        let triangles = chart_planar_triangles(kernel, &mut source, &open)?;
        // Edges of the cavity may close on an opening's rim only; a closed shell has none,
        // so its cavity is built as that of a body drawn with planes.
        let rim_triangles = triangles && !open.is_empty();
        // (a second run is made apart from the caller's stores, which the first one wrote to)
        let again = gaps != LoopGaps::default();
        // (not upstream, solidcraft#41917) a hole that parts the opening's plane, whose wall
        // the cavity lost where it came to the wall of the body's side. Trims made for the rim
        // hold that wall themselves, and their source has the hole closed there
        if trims.is_none() {
            if let Some(cavity) =
                super::lost_bores::cavity(kernel, &source, &open, options, rim_triangles, gaps)?
            {
                return Ok((super::isolated::adopt(cavity, notifications)?, corners));
            }
        }
        (was_clipped
            || joined
            || trims.is_some()
            || sharpened.changed
            || seams
            || triangles
            || again)
            .then_some((source, open, rim_triangles, trims))
    } else {
        None
    };
    let Some((mut source, open, triangles, trims)) = regularized else {
        let mut executive = configured_shell_executive(original, options, faces);
        // (not upstream) a runaway fit's offset is built to a coarser tolerance, which its
        // result states ([`super::p1::runaway_fit_tolerance`]); any other keeps the body's
        if let Some(coarse) = super::p1::runaway_fit_tolerance(
            kernel,
            original,
            options.offset.distance,
            options.offset.extend_convex_edges,
            faces,
        )? {
            executive.set_approximation_tol_3d(coarse);
        }
        executive.use_creator_tangency_tol(kernel);
        let shell = executive.do_solid_offset(
            kernel,
            Some(original),
            SolidOffsetOptions::default(),
            notifications,
        )?;
        return Ok((shell, corners));
    };
    let cavity =
        super::isolated::private_cavity(kernel, &mut source, options, &open, triangles, gaps)?;
    let cavity = match trims {
        Some(trims) => trims.apply(kernel, cavity)?,
        None => cavity,
    };
    Ok((super::isolated::adopt(cavity, notifications)?, corners))
}

fn shell_difference(
    kernel: &mut Kernel,
    original: &mut Option<Brep>,
    shell: Brep,
    distance: f64,
    tolerance: f64,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<Brep> {
    shell_difference_with(
        kernel,
        original,
        shell,
        distance,
        tolerance,
        notifications,
        |adapter, kernels, primary, other, attributes| {
            adapter.manifold_boolean(
                kernels,
                primary,
                other,
                &mut ManifoldState::default(),
                attributes,
                true,
                BooleanOperation::Difference,
                None,
            )
        },
    )
}

// The seam isolates the otherwise latent continuation from earlier unported
// manifold/offset queries. Production always runs the adapter's real Boolean.
fn shell_difference_with(
    kernel: &mut Kernel,
    original: &mut Option<Brep>,
    shell: Brep,
    distance: f64,
    tolerance: f64,
    notifications: &mut OffsetNotifications<'_>,
    boolean: impl FnOnce(
        &mut ManifoldKernelAdapter<'_>,
        &mut BooleanKernels<'_>,
        &mut Option<Brep>,
        &mut Option<Brep>,
        &mut AttributeStore,
    ) -> Result<bool>,
) -> Result<Brep> {
    let inset = distance < 0.0;
    let source_lists = |region| (notifications.boolean_source_lists)(!inset, region);
    let keys = ManifoldNotificationKeys {
        primary: if inset {
            notifications.original_key_of
        } else {
            notifications.result_key_of
        },
        other: if inset {
            notifications.result_key_of
        } else {
            notifications.original_key_of
        },
        primary_curve: &|e, kind| {
            Ok((if inset {
                notifications.original_curve_ref
            } else {
                notifications.result_curve_ref
            })(e, kind))
        },
        other_curve: &|e, kind| {
            Ok((if inset {
                notifications.result_curve_ref
            } else {
                notifications.original_curve_ref
            })(e, kind))
        },
        source_lists: &|region| Ok(source_lists(region)),
        actual_curve_identities: false,
    };
    let mut shell = Some(shell);
    let (primary, other) = if inset {
        (&mut *original, &mut shell)
    } else {
        (&mut shell, &mut *original)
    };
    let result =
        KernelManifoldIntersector::with_notifications(keys, notifications.records, |adapter| {
            adapter.configure_operands(
                kernel,
                present(primary.as_ref(), OP_SHELL, DIFFERENCE_OPERAND_MISSING)?,
                present(other.as_ref(), OP_SHELL, DIFFERENCE_OPERAND_MISSING)?,
                tolerance,
                20.0 * crate::math::PI / 180.0,
            )?;
            boolean(
                adapter,
                &mut BooleanKernels {
                    primary: kernel,
                    other: None,
                },
                primary,
                other,
                notifications.attributes,
            )
        });
    match result {
        // Difference assigns rpResult to primary, not a clone. A still-present
        // original on error remains in its caller slot; other may already have
        // been consumed before a late cache/inverse-transform error (p4).
        Ok(true) => present(primary.take(), OP_SHELL, DIFFERENCE_RESULT_MISSING),
        Ok(false) => Err(defect(OP_SHELL, DIFFERENCE_RESULT_UNASSIGNED, SM_ERR)),
        Err(error) => Err(error),
    }
}

/// The merged offset's protective stitch (WR-455, #855; tangency-labs/smlib@601d804):
/// one pass at the body's tolerance, then upstream's `StitchIntoSolid`, which doubles its
/// tolerance up to a 200th of the body's size, only where widening completes the solid.
///
/// The lamina edges a merge leaves are mostly the rims of cut-off pieces, which
/// `MakeManifold` deletes next (it deletes every face whose two sides lie in one region);
/// widened over them, the stitch welds two rims into one edge of a far larger tolerance
/// (a vertex whose tolerance no clearance excuses). But a body's own seams can also be
/// open at its tolerance (a sheet thickened by a few times it, or a gap only widening
/// closes), and then the one pass alone loses the body. So when the offset is to be a
/// solid and the pass leaves it not closed and manifold:
/// - if the pass closes no finite region (nothing would survive `MakeManifold`), the
///   stitch widens, as upstream's. A B-rep without an infinite region counts as closing
///   none: with no outside to tell a region from, `MakeManifold` keeps nothing as a
///   region's boundary, as when no region is closed;
/// - otherwise the widening is tried on copies ([`Brep::clone_for_trial`]: face
///   surface cache slots of their own), with the kernel context's callbacks lent out
///   ([`crate::geom::context::Context::take_notify_lease`]) so that no application sees
///   the trial. It runs on the body itself (its notifications delivered) only when what
///   `MakeManifold` (every finite region kept) leaves of the widened copy is closed and
///   manifold, keeps every face it leaves of the one pass and more, and, for every class
///   of level-0 `check_brep` failure (as a stitched body: reporting type, list, test and
///   owner type), has no more failures than what `MakeManifold` leaves of the one pass,
///   except the edge/surface gaps upstream's widening leaves on its welds (so no vertex
///   tolerance its clearance does not excuse, the weld #855 made). Every edge/surface
///   gap is left out, welded or not; those gaps are not
///   bounded by anything but the widening's own tolerance, at most a 200th of the
///   body's size, as upstream's. The widening on the body is checked against the
///   trial's (its faces, edges and vertices, and whether it is closed and manifold); if
///   it differs, or fails, it is rolled back ([`Brep::with_rollback`]) and the offset
///   fails with `PortInvariant`: listeners have already seen the rolled-back edits. The
///   trial starts from the body's cache state ([`Brep::clone_for_trial`]) and the
///   stitch is deterministic, so this does not happen in the tests.
///   The trial's `MakeManifold` keeps every finite region; an inset's cavity selection
///   only drops regions after it.
///
/// An offset sheet is never widened: welding its lamina edges at up to a 200th of its
/// size could close its slots.
///
/// # Errors
///
/// Those of the one pass (SER), the copies, the snapshot and the topology queries;
/// `PortInvariant` when the widening on the body does not reproduce its trial; the
/// lease's `InvalidInput` when the offset runs inside a lend of the kernel context's
/// callbacks (no caller does). The widening stitch's and the trials' `MakeManifold`
/// statuses are ignored, as upstream's.
pub(crate) fn stitch_merged_offset(
    kernel: &mut Kernel,
    result: &mut Brep,
    to_be_solid: bool,
) -> Result<()> {
    let mut callback = DefaultStitchCallback::new();
    let mut one_pass = Stitch::new(&mut callback, result.tolerance(), true, false);
    one_pass.fast_edge_compare = true;
    one_pass.split_edges_with_vertices = false;
    one_pass.making_manifold_solid = true;
    one_pass.do_stitching(kernel, result, None, None, MinGapRequest::default())?;
    if !to_be_solid || brep_is_closed_manifold(result)? {
        return Ok(());
    }
    let infinite = result.infinite_region();
    let closes_a_region = bp1::regions(result, None)?
        .into_iter()
        .any(|region| infinite.is_some_and(|outside| region != outside));
    if !closes_a_region {
        // nothing would survive `MakeManifold`: the body's own seams are open
        return crate::error::ignore_status(stitch::stitch_into_solid(kernel, result));
    }
    let lease = kernel.context.take_notify_lease()?;
    let trial = widening_trial(kernel, result);
    kernel.context.restore_notify_lease(lease)?;
    let Some(widened) = trial? else {
        return Ok(());
    };
    // on the body itself, its notifications delivered
    let mut reproduced = false;
    result.with_rollback(
        |b| {
            crate::error::ignore_status(stitch::stitch_into_solid(kernel, b))?;
            Shape::of(b)
        },
        |shape| {
            reproduced = matches!(shape, Ok(shape) if *shape == widened);
            reproduced
        },
    )?;
    if !reproduced {
        return Err(SolidError::port_invariant(
            "offset::offset_executive::p2::stitch_merged_offset",
            "the widening stitch on the body left other topology than its trial",
        ));
    }
    Ok(())
}

/// The topology a widening stitch left: what [`stitch_merged_offset`] compares its
/// widening of the body with its trial's.
#[derive(PartialEq, Eq)]
struct Shape {
    faces: BTreeSet<FaceId>,
    edges: BTreeSet<EdgeId>,
    vertices: BTreeSet<VertexId>,
    closed_manifold: bool,
}

impl Shape {
    fn of(b: &Brep) -> Result<Self> {
        Ok(Self {
            faces: bp1::faces(b, None)?.into_iter().collect(),
            edges: bp1::edges(b, None)?.into_iter().collect(),
            vertices: bp1::vertices(b, None)?.into_iter().collect(),
            closed_manifold: brep_is_closed_manifold(b)?,
        })
    }
}

/// [`stitch_merged_offset`]'s trial, on copies of `b`: the topology widening `b`'s
/// stitch leaves when that completes the solid; `None` when it does not.
fn widening_trial(kernel: &mut Kernel, b: &Brep) -> Result<Option<Shape>> {
    let one_pass = kept_by_make_manifold(kernel, b)?;
    let mut widened = b.clone_for_trial()?;
    crate::error::ignore_status(stitch::stitch_into_solid(kernel, &mut widened))?;
    let Some(mut kept) = kept_by_make_manifold(kernel, &widened)? else {
        return Ok(None);
    };
    let before = match one_pass {
        Some(mut one_pass) => {
            let more = kept.faces.len() > one_pass.faces.len();
            if !more || !one_pass.faces.iter().all(|face| kept.faces.contains(face)) {
                return Ok(None);
            }
            stitched_failures(kernel, &mut one_pass.body)?.unwrap_or_default()
        }
        None => BTreeMap::new(),
    };
    let Some(after) = stitched_failures(kernel, &mut kept.body)? else {
        return Ok(None);
    };
    let completes = after
        .iter()
        .all(|(class, &count)| count <= before.get(class).copied().unwrap_or(0));
    if !completes {
        return Ok(None);
    }
    Ok(Some(Shape::of(&widened)?))
}

/// A class of `check_brep` failure: reporting type, label list, test and owner type.
type CheckClass = (i64, u64, u64, i64);

/// The failures of `check_brep` at level 0 of `b` as a stitched body
/// ([`ValidityScope::Stitched`]: a gap past a tolerance is excused only where its ball is
/// proven to reach no other topology), counted by class, leaving out the edge/surface
/// gaps (`SmBrep` list 2, test 4, on an edge use): upstream's widening leaves each edge
/// it welds over a gap that gap off the other face's surface without raising its
/// tolerance (main's default does so on every weld). `None` when the check fails in an
/// ordinary way or reports a failure without a report (a pointer status, a skipped or
/// silent check).
///
/// Counted by class, not by owner: a stitch merges vertices and edges, the survivor
/// keeping one of their ids, so a failure on a merged vertex could otherwise pass for
/// one the one pass already had on another vertex of that id.
///
/// [`ValidityScope::Stitched`]: crate::topology::brep::validation::ValidityScope::Stitched
fn stitched_failures(
    kernel: &mut Kernel,
    b: &mut Brep,
) -> Result<Option<BTreeMap<CheckClass, usize>>> {
    let Some(checked) =
        crate::error::ignored(crate::topology::brep::validation::check_brep_scoped(
            kernel,
            b,
            crate::topology::brep::validation::CheckLevel::Level0,
            crate::topology::brep::validation::ValidityScope::Stitched,
        ))?
    else {
        return Ok(None);
    };
    let failures: Vec<_> = checked.failures().collect();
    if failures.len() != checked.failure_count() {
        return Ok(None);
    }
    let mut counts = BTreeMap::new();
    for r in failures {
        let weld_gap = r.reporting_type == crate::geom::a_object::BREP_TYPE
            && r.list_index == 2
            && r.test_index == 4
            && r.owner_type == crate::geom::assert_array::labels::EDGEUSE_TYPE;
        if !weld_gap {
            *counts
                .entry((r.reporting_type, r.list_index, r.test_index, r.owner_type))
                .or_insert(0) += 1;
        }
    }
    Ok(Some(counts))
}

/// What `do_extended_offset` goes on with after `MakeManifold` (every finite region kept;
/// its ordinary failure leaves the body as it is, as there), worked out on a scratch copy
/// of a body.
struct Kept {
    /// The copy after `MakeManifold`.
    body: Brep,
    /// Its faces.
    faces: BTreeSet<FaceId>,
}

/// [`Kept`] of `b` when it is closed and manifold (the offset and shell gates' test);
/// `None` otherwise.
fn kept_by_make_manifold(kernel: &mut Kernel, b: &Brep) -> Result<Option<Kept>> {
    let mut body = b.clone_for_trial()?;
    crate::error::ignored(crate::topology::brep::p5::make_manifold(
        kernel, &mut body, None, false,
    ))?;
    if !brep_is_closed_manifold(&body)? {
        return Ok(None);
    }
    let faces = bp1::faces(&body, None)?.into_iter().collect();
    Ok(Some(Kept { body, faces }))
}

/// `OffsetBrep`'s `SER(SM_ERR)` after a failed `DoSolidOffset`: the status is `SM_ERR`,
/// and the offset's own error is kept as its cause (#2615, #2511).
fn collapse_offset_status<T>(result: Result<T>) -> Result<T> {
    result.map_err(|error| {
        // a cancel (#2136, #2372) is no offset failure: it is returned as it is
        if error.is_unported_or_cancelled() {
            error
        } else {
            SolidError::failed_after(OP_OFFSET, "the offset could not be built", error)
        }
    })
}

/// The stitch of a sheet and its offset, merged into `shell` (cpp:300–325): from a tenth of the
/// input's `tolerance`, ten times as wide each pass, at most four passes and never past half the
/// `distance`, while an edge is free. Gives the number of edges left free.
///
/// # Errors
///
/// Those of the stitch; cancellation.
fn stitch_sheet_to_offset(
    kernel: &mut Kernel,
    shell: &mut Brep,
    tolerance: f64,
    distance: f64,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<u32> {
    let mut lamina = 1;
    let mut stitch_tol_3d = tolerance / 10.0;
    let mut ii = 0;
    while ii < 4 && lamina > 0 {
        kernel.check_cancelled(OP_SHELL)?;
        // pBrepShell->StitchFaces(dStitchTol3d): the glues notify the shell's
        // own objects, whose attributes the MergeBrep above left in the
        // caller's stores, so the stitch runs on those (#1973)
        let key_of = notifications.result_key_of;
        let curve_ref = notifications.result_curve_ref;
        let (records, attributes) = (&mut *notifications.records, &mut *notifications.attributes);
        lamina = crate::geom::context::Context::with_notification_context(
            kernel,
            |kernel, context| {
                let mut env = crate::topology::edge::NotifyEnv {
                    records,
                    attributes,
                    context: Some(context),
                    key_of,
                };
                let mut edits = BorrowedStitchEdits {
                    env: &mut env,
                    curve_identity: CurveIdentity::Legacy(curve_ref),
                };
                stitch_faces_with_context(
                    kernel,
                    shell,
                    stitch_tol_3d,
                    None,
                    false,
                    None,
                    Some(&mut edits),
                )
            },
        )??
        .lamina_edges;
        stitch_tol_3d *= 10.0;
        if stitch_tol_3d > distance.abs() / 2.0 {
            break;
        }
        ii += 1;
    }
    Ok(lamina)
}

/// The regions of a thickened sheet's stitched `shell` that are its wall (solidcraft#42394): those
/// that lie against the sheet's own faces (`sheet_faces`) on the side it is thickened to, along
/// their normals for a `distance` above zero. With them, the spaces inside the wall at a corner
/// ([`corner_spaces_within`]).
///
/// `None` where that side of a face is open, or is another face's far side: the pieces don't close
/// a wall on the sheet then. Also where they close any other space, as a pit's walls that meet over
/// a hollow do: whether that is wall is not known here.
///
/// # Errors
///
/// Those of the topology queries.
fn spaces_the_sheet_grows_into(
    shell: &Brep,
    sheet_faces: &[FaceId],
    distance: f64,
) -> Result<Option<Vec<RegionId>>> {
    let (mut wall, mut beyond) = (BTreeSet::new(), BTreeSet::new());
    for &f in sheet_faces {
        let (Some(along), Some(against)) = crate::topology::face::p2::faceuses(shell, f)? else {
            return Ok(None);
        };
        let (into, from) = if distance > 0.0 {
            (along, against)
        } else {
            (against, along)
        };
        let (Some(into), Some(from)) = (
            region_of_faceuse(shell, into)?,
            region_of_faceuse(shell, from)?,
        ) else {
            return Ok(None);
        };
        wall.insert(into);
        beyond.insert(from);
    }
    let closed = shell
        .infinite_region()
        .is_some_and(|outside| !wall.contains(&outside));
    if !closed || !wall.is_disjoint(&beyond) {
        return Ok(None);
    }
    let within = corner_spaces_within(shell, sheet_faces, &wall)?;
    Ok(within.map(|within| wall.into_iter().chain(within).collect()))
}

/// The regions of a thickened sheet's stitched `shell` that lie inside its `wall` at a corner of
/// the sheet (solidcraft#42394). Where a face of the sheet ends lower than its neighbour, the ends
/// of the two faces' walls and their offsets enclose a small space over the shared corner.
///
/// Such a space has only the wall around it, and touches the sheet at one point, a corner where
/// faces of the sheet meet; each of its other vertices is the other end of an edge from that corner.
/// A gap between two walls stays the thickness away from the sheet, so it is none.
///
/// `None` where a closed space is neither `wall` nor such a corner's.
///
/// # Errors
///
/// Those of the topology queries.
fn corner_spaces_within(
    shell: &Brep,
    sheet_faces: &[FaceId],
    wall: &BTreeSet<RegionId>,
) -> Result<Option<Vec<RegionId>>> {
    use crate::topology::{edge, face, vertex};
    // each other region's faces; `None` once one has something else than the wall behind it
    let mut around: BTreeMap<RegionId, Option<Vec<FaceId>>> = BTreeMap::new();
    for f in bp1::faces(shell, None)? {
        let (Some(one), Some(other)) = face::p2::faceuses(shell, f)? else {
            continue;
        };
        let sides = [
            region_of_faceuse(shell, one)?,
            region_of_faceuse(shell, other)?,
        ];
        for [here, behind] in [sides, [sides[1], sides[0]]] {
            let Some(here) = here.filter(|r| !wall.contains(r)) else {
                continue;
            };
            let faces = around.entry(here).or_insert_with(|| Some(Vec::new()));
            if behind.is_some_and(|r| wall.contains(&r)) {
                if let Some(faces) = faces {
                    faces.push(f);
                }
            } else {
                *faces = None;
            }
        }
    }
    let mut within = Vec::new();
    for (region, faces) in around {
        if Some(region) == shell.infinite_region() {
            continue;
        }
        let Some(faces) = faces else {
            return Ok(None);
        };
        let mut corners = BTreeSet::new();
        for f in faces {
            corners.extend(face::p4::vertices(shell, f, None, false, None)?);
        }
        let mut on_sheet = Vec::new();
        for &v in &corners {
            let of_sheet = vertex::faces(shell, v)?
                .into_iter()
                .filter(|f| sheet_faces.contains(f))
                .collect::<BTreeSet<_>>();
            if !of_sheet.is_empty() {
                on_sheet.push((v, of_sheet.len()));
            }
        }
        let [(corner, 2..)] = on_sheet[..] else {
            return Ok(None);
        };
        let mut reached = BTreeSet::from([corner]);
        for e in vertex::edges(shell, corner, None)? {
            let (start, end) = edge::start_end_vertices(shell, e)?;
            reached.extend(start.into_iter().chain(end));
        }
        if !corners.is_subset(&reached) {
            return Ok(None);
        }
        within.push(region);
    }
    Ok(Some(within))
}

/// The region the face use `u` of `b` bounds.
fn region_of_faceuse(b: &Brep, u: FaceuseId) -> Result<Option<RegionId>> {
    let shell = b.faceuse(u)?.shell;
    Ok(shell
        .map(|s| b.shell(s))
        .transpose()?
        .and_then(|s| s.region))
}

/// Whether `b` closes a space and also has a face with one region on both its sides: that face
/// bounds no space, so `make_manifold` would drop it.
///
/// # Errors
///
/// Those of the topology queries.
fn closes_beside_open_faces(b: &Brep) -> Result<bool> {
    if bp1::regions(b, None)?.len() < 2 {
        return Ok(false);
    }
    for f in bp1::faces(b, None)? {
        let (Some(one), Some(other)) = crate::topology::face::p2::faceuses(b, f)? else {
            continue;
        };
        if region_of_faceuse(b, one)? == region_of_faceuse(b, other)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream (solidcraft#41784): takes out the walls of a thickened sheet that lie inside
/// it, for a `shell` its stitch leaves open.
///
/// Where a crease of the sheet ends partway along a straight rim (a wall on a part of a floor's
/// side), the offsets leave the triangle between the corner and the ends of the two faces'
/// offset rims there, and `cap_vertex_gaps` fills it. Outward the triangle bounds the solid.
/// Inward it lies in the floor's material, and the wall's own side runs over it too: merged
/// with that side it is left as a face with one free edge, from the corner to the crease's
/// offset. It also holds the edge up from the corner, which the sheet's wall is then not
/// stitched to.
///
/// A face with a free edge has the same region on both its sides, so it bounds nothing. All
/// such faces but the sheet's own (`sheet_faces`) go, and the stitch runs again (at
/// `[tolerance, distance]`, as [`stitch_sheet_to_offset`] has them), up to four times. A shell
/// that stays open is refused by the caller as before.
///
/// # Errors
///
/// Those of the topology queries, of the faces' removal and of the stitch; cancellation.
fn take_out_walls_inside(
    kernel: &mut Kernel,
    shell: &mut Brep,
    sheet_faces: &[FaceId],
    [tolerance, distance]: [f64; 2],
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    for _ in 0..4 {
        let mut inside = Vec::new();
        for f in bp1::faces(shell, None)? {
            if !sheet_faces.contains(&f)
                && crate::topology::topology_traverser::has_lamina_edge(shell, f)?
            {
                inside.push(f);
            }
        }
        if inside.is_empty() {
            return Ok(());
        }
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |kernel, env| {
            crate::topology::brep::p5::remove_faces_notified(kernel, shell, true, &inside, env)
        })?;
        if stitch_sheet_to_offset(kernel, shell, tolerance, distance, notifications)? == 0 {
            return Ok(());
        }
    }
    Ok(())
}

/// The SolidCraft fork's sheet-thicken wall merge (`ShellBrep`'s sheet branch after the
/// stitch, tangency-labs/solidcore#978; opt-in [`ShellOptions::merge_sheet_side_walls`]):
/// the walls are the faces other than the sheet's own (`sheet_faces`, the sheet's copies)
/// along an edge of the sheet; every topological edge between two walls goes (the others,
/// and every topological vertex, are kept), each wall it bounds first going onto its plane
/// ([`put_planar_face_on_its_plane`]). Editing is enabled meanwhile. Whether there is such
/// an edge is asked on a trial copy (WR-792): no face of the shell is prepared for a merge
/// that does not follow.
///
/// Not upstream (WR-564, #1599; the fork's tangency-labs/smlib#62): every wall goes onto
/// its plane first, in the shell's face order, and its old surface's seams are deleted;
/// the walls are then merged only with `merge` (the #978 opt-in).
///
/// # Errors
///
/// Those of the plane replacement, of `RemoveTopologicalEdgesAndVertices` and of the trial
/// copy (a trimmed surface cache in use: not asked from inside a solve).
fn merge_sheet_side_walls(
    kernel: &mut Kernel,
    shell: &mut Brep,
    sheet_faces: &[FaceId],
    merge: bool,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    // the walls: the faces along the sheet's boundary, other than the sheet's own
    let mut walls: BTreeSet<FaceId> = BTreeSet::new();
    for e in bp1::edges(shell, None)? {
        let edge_faces = crate::topology::edge::faces(shell, e, None)?;
        if !edge_faces.iter().any(|f| sheet_faces.contains(f)) {
            continue;
        }
        for f in edge_faces {
            if !sheet_faces.contains(&f) {
                walls.insert(f);
            }
        }
    }

    // With `merge`: keep every edge not between two walls, and every topological vertex.
    // Whether any edge between two walls is topological (else there is nothing to merge) is
    // asked on a trial copy of the shell, never on the shell (WR-792, #23077): the test
    // prepares a merge, expanding the covering face's surface in place and dropping that
    // face's UV trims, and only the merge sets the face's domain anew. An edge asked about
    // and then kept left its face on the expanded surface under its old domain (the seam
    // piece between two offset faces of a sphere patch cut across its seam: one face's
    // surface turned the whole way round, on another parameterisation). The removal asks
    // again, on the shell, after the walls go onto their planes, and merges what it accepts.
    // Without `merge` nothing is asked.
    let mut keep_edges = Vec::new();
    let mut any_topological = false;
    if merge {
        let mut trial = shell.clone_for_trial_keeping_definitions()?;
        for e in bp1::edges(shell, None)? {
            let edge_faces = crate::topology::edge::faces(shell, e, None)?;
            let between_walls =
                edge_faces.len() == 2 && edge_faces.iter().all(|f| walls.contains(f));
            if !between_walls {
                keep_edges.push(e);
            } else if !any_topological {
                any_topological =
                    crate::topology::edge::is_topological(kernel, &mut trial, e, 1.0)?
                        .is_topological;
            }
        }
    }
    let keep_vertices = if any_topological {
        bp1::topological_vertices(kernel, shell)?
    } else {
        Vec::new()
    };
    // SmTemporaryChangeValue<SmBoolean> sEditing(pBrepShell->m_bEditingEnabled, TRUE)
    let editing = shell.editing_enabled();
    shell.set_editing_enabled(true);
    let result = (|| {
        // every wall onto its plane, in GetFaces order (#1599)
        for f in bp1::faces(shell, None)? {
            if walls.contains(&f) {
                put_planar_face_on_its_plane(kernel, shell, f, notifications)?;
            }
        }
        if !any_topological {
            return Ok(());
        }
        crate::topology::brep::p5::remove_topological_edges_and_vertices(
            kernel,
            shell,
            Some(keep_edges.as_slice()),
            Some(keep_vertices.as_slice()),
        )
    })();
    shell.set_editing_enabled(editing);
    result
}

/// The fork's `sm_PutPlanarFaceOnItsPlane` (#978): a face whose surface is planar
/// (`IsPlanar(SM_EFF_ZERO)`) but not a plane goes onto a plane through it, normal the
/// way the surface's is at the face's UV mid point, x axis along the coordinate axis
/// least along the normal, over the face's tight box corners in the plane's parameters
/// with as much again round them; `ReplaceSurface(.., FALSE, NULL, TRUE)` remakes its
/// UV trim curves. A face on a plane, or on a surface that is not planar, is left.
///
/// Then (WR-564, #1599; the fork's tangency-labs/smlib#62) the face's
/// edges that are seams of its old surface (`SmEdge::IsSeam`, found before the
/// replacement) are deleted after it: a surface closed round on itself (the wall
/// between a circle and its offset about one axis, a flat ring) bounds the face along
/// its seam too, which on the plane is a slit through the ring; `DeleteEdge` splits the
/// loop into the ring's outer and inner circles.
///
/// # Errors
///
/// A defect (`SM_ERR_NULL_POINTER`) for a wall without surface; those of the planarity test,
/// the normal, the unitizations, the box, `MakeNurb` and `ReplaceSurface`.
fn put_planar_face_on_its_plane(
    kernel: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let mut stores = NotificationStores {
        records: &mut *notifications.records,
        attributes: &mut *notifications.attributes,
        key_of: notifications.result_key_of,
    };
    NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |k, env| {
        replace_planar_chart(k, b, f, env).map(drop)
    })
}

fn replace_planar_chart(
    kernel: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<bool> {
    use crate::nurbs::knots::Side;
    use crate::surface::plane::p1::Plane;
    use crate::surface::surface::Surface;

    let surface = present(
        b.face(f)?.surface.as_ref(),
        OP_SHELL,
        OFFSET_FACE_NO_SURFACE,
    )?;
    if surface.is_kind_of(Plane::TYPE)? {
        return Ok(false);
    }
    let planar = surface.is_planar(kernel, crate::math::EFF_ZERO)?;
    if !planar.is_planar {
        return Ok(false);
    }
    let origin = planar.point;
    let mut normal = planar.normal;

    // the normal the face's surface has
    let mid = b.face(f)?.uv_domain.mid();
    let surface_normal = surface.evaluate_normal(kernel, mid, Side::Right, Side::Right)?;
    if surface_normal.dot(normal) < 0.0 {
        normal = -normal;
    }
    let normal = normal.unitize()?;

    // axes in the plane: x along the coordinate axis least along the normal
    let mut along = Vec3::new(1.0, 0.0, 0.0);
    if normal.y.abs() < normal.x.abs() && normal.y.abs() <= normal.z.abs() {
        along = Vec3::new(0.0, 1.0, 0.0);
    } else if normal.z.abs() < normal.x.abs() {
        along = Vec3::new(0.0, 0.0, 1.0);
    }
    let x_axis = (along - normal * along.dot(normal)).unitize()?;
    // cross product: XAxis x YAxis = Normal
    let y_axis = normal.cross(x_axis).unitize()?;

    // a domain holding the face: its box's corners in the plane's parameters, and as
    // much again round them
    let face_box = crate::query::face::p1::calculate_bounding_box(kernel, &*b, f, true)?;
    let (mut u_min, mut u_max) = (crate::math::BIG_DOUBLE, -crate::math::BIG_DOUBLE);
    let (mut v_min, mut v_max) = (crate::math::BIG_DOUBLE, -crate::math::BIG_DOUBLE);
    for corner in face_box.corners() {
        let to = corner - origin;
        u_min = u_min.min(to.dot(x_axis));
        u_max = u_max.max(to.dot(x_axis));
        v_min = v_min.min(to.dot(y_axis));
        v_max = v_max.max(to.dot(y_axis));
    }
    let margin = (u_max - u_min).max(v_max - v_min);
    let domain = Extent2d::from_points(
        crate::math::Point2::new(u_min - margin, v_min - margin),
        crate::math::Point2::new(u_max + margin, v_max + margin),
    );

    // the old surface's seams (#1599)
    let mut seams: Vec<EdgeId> = Vec::new();
    for e in crate::topology::face::p4::edges(&*b, f, None, false, None)? {
        if crate::topology::edge::is_seam_of_surface(kernel, b, e, f)? {
            seams.push(e);
        }
    }

    let mut plane = Plane::new(
        origin,
        x_axis,
        y_axis,
        crate::math::Vec2::new(1.0, 1.0),
        &domain,
    );
    plane.make_nurb()?;
    let face_ref = (env.key_of)(EntityRef::Face(f));
    crate::topology::brep::p2::replace_surface(
        kernel,
        b,
        env,
        f,
        Surface::from(plane),
        face_ref,
        crate::topology::brep::p2::OldSurface::Delete,
        true,
    )?;
    for &e in &seams {
        crate::topology::brep::p4::delete_edge(
            kernel,
            b,
            &mut crate::topology::brep::p4::DeleteEnv::from_notify(env),
            e,
            None,
        )?;
    }
    Ok(true)
}

fn check_shell_radius(radius: f64, tolerance: f64) -> Result<()> {
    if radius < 2.0 * tolerance {
        Err(failed(
            OP_SHELL,
            OffsetFailure::ShellWallUnresolved {
                wall: radius,
                smallest: 2.0 * tolerance,
            },
        ))
    } else {
        Ok(())
    }
}

/// Not upstream (solidcraft#38549): the plane `surface` of face `f` given a domain that holds the
/// face's trims, `trims` their box: the box of the face's edge curves in the plane's parameters
/// with `trims`, and as much again round them, and what the plane had. The plane, its origin,
/// axes and scale stay as they are, so every point keeps its parameters. The new domain, or
/// `None` (and `surface` as it was) for a surface that is not a plane, which may end where its
/// domain does.
///
/// A trim's box is its control polygon's, which bulges past the curve where the curve bends. An
/// offset edge fitted anew has other control points than its source, so a box taken round the
/// source's trims (a STEP reader's) need not hold them, though the edge runs where it did. The
/// trims are then made again by projecting the edges' control points, exactly where the plane's
/// box holds those: hence the edge curves' boxes, and the room, since the box of a single
/// quadratic or cubic span is taken from its halves' control points. An inner point of the span
/// is as far past its leg's middle, which is one of those, as the span's end is before it: past
/// the box by at most the box's size.
///
/// # Errors
///
/// Those of the face's edges, their curves' boxes and the plane's net.
fn hold_face_on_plane(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &mut crate::surface::surface::Surface,
    trims: &Extent2d,
) -> Result<Option<Extent2d>> {
    use crate::surface::surface::SurfaceKind;

    if !matches!(surface.kind(), SurfaceKind::Plane(_)) || trims.has_negative_area() {
        return Ok(None);
    }
    let SurfaceKind::Plane(plane) = surface.kind_mut() else {
        return Ok(None);
    };
    let request = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        ..Default::default()
    };
    let mut held = *trims;
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            continue;
        };
        let interval = crate::topology::edge::interval(b, e)?;
        let Some(curve_box) = curve
            .calculate_bounding_box(k, &interval, request, true)?
            .normal
        else {
            continue;
        };
        for corner in curve_box.corners() {
            held.add_point(plane.project_point_to_uv_domain(corner));
        }
    }
    let room = held.x_length().max(held.y_length());
    held.expand_absolute(room);
    let held = held.union(&plane.step_uv_domain());
    plane.adjust_step_uv_domain(&held)?;
    Ok(Some(surface.natural_uv_domain_with_nurb(k)?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExtendedDomainChoice {
    Original,
    Extension,
}

#[cfg(test)]
fn choose_extended_domain(
    trim: &Extent2d,
    original: &Extent2d,
    extension: &Extent2d,
    tolerance: f64,
    restore_original: impl FnOnce() -> Result<()>,
) -> Result<ExtendedDomainChoice> {
    choose_extended_domain_with_extension_tol(
        trim,
        original,
        extension,
        tolerance,
        tolerance,
        restore_original,
    )
}

fn choose_extended_domain_with_extension_tol(
    trim: &Extent2d,
    original: &Extent2d,
    extension: &Extent2d,
    original_tolerance: f64,
    extension_tolerance: f64,
    restore_original: impl FnOnce() -> Result<()>,
) -> Result<ExtendedDomainChoice> {
    if trim.is_contained_by(original, original_tolerance) {
        restore_original()?;
        Ok(ExtendedDomainChoice::Original)
    } else if trim.is_contained_by(extension, extension_tolerance) {
        Ok(ExtendedDomainChoice::Extension)
    } else {
        restore_original()?;
        Err(failed(OP_EXTENDED, OffsetFailure::TrimPastExtension))
    }
}

fn with_doing_boolean<T>(
    kernel: &mut Kernel,
    run: impl FnOnce(&mut Kernel) -> Result<T>,
) -> Result<T> {
    let previous = kernel.context.doing_boolean();
    kernel.context.set_doing_boolean(true);
    let result = run(kernel);
    kernel.context.set_doing_boolean(previous);
    result
}

fn validate_shell_faces(original: BrepRef<'_, BrepId>, faces: &[Option<FaceKey>]) -> Result<()> {
    for (index, selection) in faces.iter().enumerate() {
        let not_of_body = || failed(OP_API_SHELL, OffsetFailure::ShellFaceNotOfBody { index });
        let Some((owner, face)) = selection else {
            return Err(not_of_body());
        };
        // Comparing FaceId alone would accept foreign face 0 as source face 0.
        if *owner != original.handle || original.brep.faces().get(*face).is_none() {
            return Err(not_of_body());
        }
    }
    Ok(())
}

fn select_radial(
    original: &Brep,
    radial: EdgeuseId,
    mapped: &[EdgeuseId],
    marked: &BTreeSet<EdgeuseId>,
) -> Result<Option<EdgeuseId>> {
    // cpp:1459 / 1532 evaluates GetMate before checking radial membership.
    let Some(mate) = eu::mate(original, radial)? else {
        return Ok(Some(radial));
    };
    if mapped.contains(&mate) && !mapped.contains(&radial) {
        Ok((!marked.contains(&mate)).then_some(mate))
    } else {
        Ok(Some(radial))
    }
}

fn region_is_void(brep: &Brep, region: RegionId) -> Result<bool> {
    Ok(brep.region(region)?.is_void() != 0)
}

/// A defect of p2 ([`OffsetFailure::Defect`]) at `operation`: `why` says which step failed
/// and why that is the kernel's fault, with `status`, the status of the site it replaced
/// (`SM_ERR_NULL_POINTER` for an upstream `NER`).
#[track_caller]
fn defect(operation: &'static str, why: &'static str, status: i32) -> SolidError {
    Failure::new(operation, OffsetFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// The failure of p2 at `operation` for `cause`, with the cause's status.
#[track_caller]
fn failed(operation: &'static str, cause: OffsetFailure) -> SolidError {
    Failure::new(operation, cause).into_error()
}

/// `value`, or the defect `why` with `SM_ERR_NULL_POINTER` ([`defect`]): a link or entity
/// of a B-rep, or of the executive's own data, that is not there.
#[track_caller]
fn present<T>(value: Option<T>, operation: &'static str, why: &'static str) -> Result<T> {
    match value {
        Some(v) => Ok(v),
        None => Err(defect(operation, why, SM_ERR_NULL_POINTER)),
    }
}

/// `brep`, or [`OffsetFailure::BrepNotGiven`] with `status` (upstream's `NER`, or the APIs'
/// native 1007).
#[track_caller]
fn given<T>(brep: Option<T>, operation: &'static str, status: i32) -> Result<T> {
    match brep {
        Some(b) => Ok(b),
        None => Err(Failure::new(operation, OffsetFailure::BrepNotGiven)
            .with_status(status)
            .into_error()),
    }
}

// Why each missing thing below is the kernel's fault ([`OffsetFailure::Defect`]); p1's
// reasons cover the links the two files share.

/// Why an extended offset face's offset surface meets itself.
const SELF_INTERSECTION_NOT_SKIPPED: &str = "an extended offset face's offset surface meets \
     itself, though the offset skips the self-intersection of every face it offsets and finds \
     no curve";
/// Why the surface replacement kept no old surface.
const OLD_SURFACE_NOT_KEPT: &str = "the surface replacement handed back no old surface, though \
                                    it was asked to keep it";
/// Why the empty offset B-rep has no infinite region.
const NEW_BREP_NO_REGION: &str =
    "the empty offset B-rep has no infinite region, though it is made with one";
/// Why a face of the sheet has no copy.
const SHEET_FACE_NOT_COPIED: &str = "a face of the sheet has no copy in the map of its merge \
                                     into the shell, though the merge maps every face it copies";
/// Why a selected face has no copy.
const SELECTION_NOT_COPIED: &str = "a selected face has no copy in the working copy's map, \
                                    though the selection names faces of the source and the copy \
                                    maps every face of its source";
/// Why an operand of the shell's difference is not there.
const DIFFERENCE_OPERAND_MISSING: &str = "an operand of the shell's difference is not there, \
                                          though the shell puts both in place just before";
/// Why the difference's result is not there.
const DIFFERENCE_RESULT_MISSING: &str = "the difference reported its result in its first \
                                         operand, which holds none, though it puts its result \
                                         there when it reports one";
/// Why the difference that assigns no result is the kernel's fault.
const DIFFERENCE_RESULT_UNASSIGNED: &str = "the shell's difference assigned no result, though \
                                            the kernel's own Boolean is given both operands in \
                                            place just before";

/// `sm_OrderEdgeusesByBrep`: `edgeuses` ordered by `brep` (its faces, each face's
/// two face uses, their edge uses), not by identity: the B-rep order is walked from
/// its end and each listed edge use is placed at its first sighting. Edge uses not
/// found in `brep` go last, in their input order.
fn order_edgeuses_by_brep(brep: &Brep, edgeuses: &[EdgeuseId]) -> Result<Vec<EdgeuseId>> {
    let mut unplaced: BTreeSet<EdgeuseId> = edgeuses.iter().copied().collect();

    let mut brep_order = Vec::new();
    for f in bp1::faces(brep, None)? {
        let (faceuse1, faceuse2) = face::faceuses(brep, f)?;
        for faceuse in [faceuse1, faceuse2].into_iter().flatten() {
            brep_order.extend(eu::faceuse_edgeuses(brep, faceuse, false, None)?);
        }
    }

    let mut ordered = Vec::new();
    for &edgeuse in brep_order.iter().rev() {
        if unplaced.remove(&edgeuse) {
            ordered.push(edgeuse);
        }
    }
    for &edgeuse in edgeuses {
        if unplaced.contains(&edgeuse) {
            ordered.push(edgeuse);
        }
    }
    Ok(ordered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{EntityRef, SM_ERR};
    use crate::geom::context::{MarkLock, MarkType};
    use crate::geom::extent2d::Extent2d;
    use crate::math::{Vec3, PI};
    use crate::surface::plane::Plane;
    use crate::surface::surface::Surface;
    use crate::topology::brep::validation::{check_brep, CheckLevel};
    use crate::topology::{Faceuse, FaceuseId, Region, Shell};

    /// solidcraft#33240: a boss 24 x 16 x 15 on a plate 50 x 40 x 10, its uprights rounded by 3 and
    /// its foot by 2 all round, and a post 3 x 3 x 12 beside it where `post` is its corner.
    fn boss_with_a_rounded_foot(k: &mut Kernel, post: Option<crate::math::Point3>) -> Brep {
        use crate::blend::fillet_executive::api::fillet_edges;
        use crate::boolean::api_brep::boolean_union;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::{edge, vertex};
        let plate = create_box(k, Point3::ZERO, 50.0, 40.0, 10.0).unwrap();
        let boss = create_box(k, Point3::new(13.0, 12.0, 5.0), 24.0, 16.0, 20.0).unwrap();
        let mut b = boolean_union(k, plate, boss).unwrap();
        // the edges strictly inside the plate's outline whose two ends `pick` accepts
        let edges = |b: &Brep, pick: &dyn Fn(Point3, Point3) -> bool| -> Vec<EdgeId> {
            b.edges()
                .ids()
                .filter(|&e| {
                    let (s, t) = edge::start_end_vertices(b, e).unwrap();
                    let [s, t] = [s, t].map(|v| vertex::point(b, v.unwrap()).unwrap());
                    let inside = |p: Point3| p.x > 1.0 && p.x < 49.0 && p.y > 1.0 && p.y < 39.0;
                    inside(s) && inside(t) && pick(s, t)
                })
                .collect()
        };
        let uprights = edges(&b, &|s, t| (s.z - t.z).abs() > 1.0);
        assert_eq!(uprights.len(), 4);
        fillet_edges(k, &mut b, &uprights, 3.0, 1, 1, 1.0).unwrap();
        let foot = edges(&b, &|s, t| s.z.max(t.z) < 10.1);
        assert_eq!(foot.len(), 8);
        fillet_edges(k, &mut b, &foot, 2.0, 1, 1, 1.0).unwrap();
        if let Some(p) = post {
            let post = create_box(k, p, 3.0, 3.0, 15.0).unwrap();
            b = boolean_union(k, b, post).unwrap();
        }
        b
    }

    /// solidcraft#33240: the foot corners an inset passes the axes of are found past the wall that
    /// takes the uprights' rounds away (3), each as the arc of radius 3 + 2 about its upright's
    /// axis, 2 over the plate, its tube of radius 2 + d. None is found where another face
    /// may have an inset at one of them: a post 3 beside the first corner's foot.
    #[test]
    fn a_boss_foots_corners_are_found_once_the_wall_takes_its_upright_rounds() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::Point3;
        use crate::offset::offset_executive::foot_corner::foot_arcs;
        let mut k = Kernel::default();
        let b = boss_with_a_rounded_foot(&mut k, None);
        for wall in [2.9, 3.0] {
            assert!(foot_arcs(&mut k, &b, wall, &[]).unwrap().is_empty());
        }
        for wall in [3.1, 3.5] {
            let found = foot_arcs(&mut k, &b, wall, &[]).unwrap();
            assert_eq!(found.len(), 4, "wall {wall}");
            for (x, y) in [(16.0, 15.0), (34.0, 15.0), (16.0, 25.0), (34.0, 25.0)] {
                let c = Point3::new(x, y, 12.0);
                let arc = found.iter().find(|a| a.centre.distance(c) < 1e-9);
                let arc = arc.unwrap_or_else(|| panic!("wall {wall}: no corner at {x}, {y}"));
                assert!((arc.rho - 5.0).abs() < 1e-9 && (arc.d - 2.0 - wall).abs() < 1e-9);
                assert!(arc.out.distance(Vec3::new(0.0, 0.0, -1.0)) < 1e-9);
            }
        }
        // off the axes too, where a slanted face's box is wider than the face
        let turn = Axis2Placement::new(
            Point3::new(11.0, 4.0, -6.0),
            Vec3::new(0.28, 0.96, 0.0),
            Vec3::new(-0.576, 0.168, 0.8),
        );
        let turned = |mut b: Brep, k: &mut Kernel| {
            crate::topology::brep::p5::transform(k, &mut b, &turn, None, false).unwrap();
            b
        };
        let leaning = turned(b, &mut k);
        for wall in [3.2, 3.6] {
            assert_eq!(foot_arcs(&mut k, &leaning, wall, &[]).unwrap().len(), 4);
        }
        let b = boss_with_a_rounded_foot(&mut k, Some(Point3::new(6.0, 5.0, 9.0)));
        assert!(foot_arcs(&mut k, &b, 3.5, &[]).unwrap().is_empty());
        let leaning = turned(b, &mut k);
        assert!(foot_arcs(&mut k, &leaning, 3.6, &[]).unwrap().is_empty());
    }

    /// solidcraft#33240: how the first corner of that boss (its upright's axis at 16, 15) is taken
    /// out for a wall of 3.5. Its tube has the radius 2 + 3.5 = 5.5 about an arc of radius 5, 12 up.
    /// The axes of its foot's cylinders cross 5 outside the axis both ways, at (11, 10), so the
    /// mitre ends at (11, 10, 12 - 5.5). The walls' insets stand 3.5 - 3 = 0.5 past the axis, so
    /// it starts at (16.5, 15.5, 12).
    #[test]
    fn a_boss_foots_corner_is_mitred_between_its_walls_and_its_floor() {
        use crate::math::Point3;
        use crate::offset::offset_executive::foot_corner::mitred;
        use crate::topology::vertex;
        let mut k = Kernel::default();
        let b = boss_with_a_rounded_foot(&mut k, None);
        let (foot, top) = (Point3::new(11.0, 10.0, 6.5), Point3::new(16.5, 15.5, 12.0));
        let (mut found, mut first) = (0, 0);
        for f in crate::topology::brep::p1::faces(&b, None).unwrap() {
            let Some(m) = mitred(&k, &b, f, 3.5, &[]).unwrap() else {
                continue;
            };
            found += 1;
            if m.foot.distance(foot) > 1e-9 {
                continue;
            }
            first += 1;
            assert!(m.top.distance(top) < 1e-9, "{:?}", m.top);
            for (floor, upright) in m.ends {
                let [low, high] = [floor, upright].map(|v| vertex::point(&b, v).unwrap());
                assert!((low.z - 10.0).abs() < 1e-9 && (high.z - 12.0).abs() < 1e-9);
            }
        }
        assert_eq!((found, first), (4, 1));
    }

    /// solidcraft#33240: that boss shelled by 3.5, past its uprights' radius of 3, and by 5.5,
    /// past 3 + 2, with its bottom open and with no face open. The body has 6 faces of the plate, 8
    /// walls, 8 foot faces and a top, 23. The hollow has no upright rounds, 19: 42 faces, one fewer
    /// where the bottom is open. Closed, the hollow is a region of its own: the outside, the wall
    /// and the hollow. (5.5 twice is more than the plate's 10, so that wall is asked open only.)
    #[test]
    fn a_boss_with_a_rounded_foot_shells_past_its_uprights_closed_too() {
        use crate::math::Point3;
        use crate::topology::brep::p1::{faces, regions};
        use crate::topology::brep::p2::is_manifold_solid;
        let mut k = Kernel::default();
        let b = boss_with_a_rounded_foot(&mut k, None);
        let bottom = faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let at = crate::query::api_queries::face_bounding_box(&k, &b, f, true).unwrap();
                at.max().distance(Point3::new(50.0, 40.0, 0.0)) < 0.1
            })
            .unwrap();
        for (wall, open) in [(3.5, true), (3.5, false), (5.5, true)] {
            let options = ShellOptions {
                offset: OffsetOptions {
                    distance: -wall,
                    extend_convex_edges: true,
                    merge_results: true,
                },
                create_offset_solid: true,
                merge_sheet_side_walls: true,
            };
            let opened = if open { vec![bottom] } else { Vec::new() };
            let made = shell_brep_simple(&mut k, &b, options, &opened)
                .unwrap_or_else(|e| panic!("wall {wall}, open {open}: {e:?}"));
            assert!(
                is_manifold_solid(&made).unwrap(),
                "wall {wall}, open {open}"
            );
            let counts = (
                faces(&made, None).unwrap().len(),
                regions(&made, None).unwrap().len(),
            );
            let want = if open { (41, 2) } else { (42, 3) };
            assert_eq!(counts, want, "wall {wall}, open {open}");
        }
    }

    /// check-once: the fold test of a face's offset is proved once. A cylinder's side offset by
    /// 0.5 passes; asked again for the same face, base and distance it reads the kept pass
    /// (one more hit, no new proof); another distance is proved anew. A kernel that keeps no
    /// memo proves every time and gives the same answer.
    #[test]
    fn a_faces_fold_test_is_proved_once_for_its_content() {
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::surface::p2::SurfaceKind;
        let mut k = Kernel::default();
        let brep = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            crate::math::Point3::new(0.0, 0.0, 0.0),
            2.0,
            3.0,
        )
        .unwrap();
        let side = bp1::faces(&brep, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                !matches!(
                    face::surface(&brep, f).unwrap().unwrap().kind(),
                    SurfaceKind::Plane(_)
                )
            })
            .expect("a cylinder has a curved side");
        let base = face::surface(&brep, side).unwrap().unwrap().clone();
        let offset = |d: f64| OffsetSurface::new(&k, d, base.clone(), true, 0).unwrap();
        let counts = |k: &Kernel| {
            k.certificates
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .counts()
        };
        let (hits, proofs) = counts(&k);
        refuse_singular_or_folding_offset(&k, &brep, side, &offset(0.5), "test").unwrap();
        assert_eq!(counts(&k), (hits, proofs + 1), "the first ask proves");
        refuse_singular_or_folding_offset(&k, &brep, side, &offset(0.5), "test").unwrap();
        assert_eq!(
            counts(&k),
            (hits + 1, proofs + 1),
            "the same ask reads the pass"
        );
        refuse_singular_or_folding_offset(&k, &brep, side, &offset(0.75), "test").unwrap();
        assert_eq!(
            counts(&k),
            (hits + 1, proofs + 2),
            "another distance proves anew"
        );
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        for _ in 0..2 {
            refuse_singular_or_folding_offset(&off, &brep, side, &offset(0.5), "test").unwrap();
        }
        assert_eq!(counts(&off), (0, 0), "no memo: nothing kept or read");
    }

    /// `faceuse_offset` offsets a box face's plane: a plane parallel to it, `distance` away.
    #[test]
    fn faceuse_offset_of_a_box_face_is_a_plane_at_the_distance() {
        use crate::math::Point2;
        use crate::surface::surface::p2::SurfaceKind;
        let mut k = Kernel::default();
        let brep = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::new(0.0, 0.0, 0.0),
            1.0,
            2.0,
            3.0,
        )
        .unwrap();
        let f = bp1::faces(&brep, None).unwrap()[0];
        let faceuse = face::faceuses(&brep, f).unwrap().0.unwrap();
        let SurfaceKind::Plane(source) = face::surface(&brep, f).unwrap().unwrap().kind() else {
            panic!("a box face is a plane");
        };
        let on_source = source.evaluate_point(Point2::new(0.0, 0.0));
        let made = faceuse_offset(&k, &brep, faceuse, 0.25, 1e-6)
            .unwrap()
            .unwrap();
        let SurfaceKind::Plane(made) = made.kind() else {
            panic!("an offset plane stays a plane");
        };
        let [a, b, c] = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]
            .map(|(u, v)| made.evaluate_point(Point2::new(u, v)));
        let normal = (b - a).cross(c - a);
        let normal = normal * (1.0 / normal.length());
        for q in [a, b, c] {
            assert!(((q - on_source).dot(normal).abs() - 0.25).abs() < 1e-12);
        }
    }

    /// T-2004, #22783: the trims the inset reads are settled by their own step, not by what
    /// the meeting-walls check happens to read. A 20 x 20 x 10 block with a 2 x 2 x 2 boss on
    /// top, at a wall of 1: the boss's opposite sides are exactly two walls apart, so the check
    /// finds pairs and runs every query it has (interior points, classification, the wall room),
    /// and the block keeps a cavity. Settling the planar faces' trims builds their trim caches
    /// in place; after it, the check leaves every face (its surface and trim cache) and every
    /// edge use's UV trim curve as they were. It may still fill gap caches, which only memoise
    /// a distance.
    #[test]
    fn after_the_trims_are_settled_the_meeting_walls_check_leaves_the_trims_alone() {
        use crate::boolean::api_brep::boolean_union;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        fn faces(b: &Brep) -> Vec<String> {
            bp1::faces(b, None)
                .unwrap()
                .into_iter()
                .map(|f| format!("{:?}", b.face(f).unwrap()))
                .collect()
        }
        fn trims(b: &Brep) -> Vec<String> {
            b.edgeuses()
                .ids()
                .map(|u| format!("{u:?} {:?}", b.edgeuse(u).unwrap().uv_trim_curve))
                .collect()
        }
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let boss = create_box(&mut k, Point3::new(-1.0, -1.0, 10.0), 2.0, 2.0, 2.0).unwrap();
        let mut part = boolean_union(&mut k, block, boss).unwrap();
        let fresh = faces(&part);
        settle_planar_trims(&mut k, &mut part, OP_EXTENDED).unwrap();
        let (settled, settled_trims) = (faces(&part), trims(&part));
        assert_ne!(settled, fresh, "settling built no trim cache");
        let meeting =
            meeting_planar_insets(&mut k, &mut part, &[], 1.0, true, OP_EXTENDED).unwrap();
        assert!(!meeting.pairs.is_empty() && meeting.cavity);
        assert!(faces(&part) == settled, "the check changed a settled face");
        assert!(
            trims(&part) == settled_trims,
            "the check changed an edge use's UV trim curve"
        );
    }

    #[test]
    fn meeting_walls_find_the_thin_cavity_beside_them() {
        use crate::boolean::api_brep::boolean_union;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        // The pad's two side insets meet. The block keeps a cavity 0.00002 thick.
        let height = 2.00002;
        let block = create_box(&mut k, Point3::ZERO, 20.0, 20.0, height).unwrap();
        let pad = create_box(&mut k, Point3::new(20.0, 9.0, 0.0), 2.0, 2.0, height).unwrap();
        let mut body = boolean_union(&mut k, block, pad).unwrap();
        settle_planar_trims(&mut k, &mut body, OP_EXTENDED).unwrap();
        let shell = meeting_planar_insets(&mut k, &mut body, &[], 1.0, true, OP_EXTENDED).unwrap();
        let offset =
            meeting_planar_insets(&mut k, &mut body, &[], 1.0, false, OP_EXTENDED).unwrap();
        assert_eq!(shell.pairs.len(), 1);
        assert_eq!(shell.pairs[0].2, 2.0);
        assert_eq!(shell.pairs, offset.pairs);
        assert!(shell.cavity);
        assert!(!offset.cavity);
    }

    /// `sm_OrderEdgeusesByBrep`: the B-rep's edge uses come from the end of its
    /// face/face-use/edge-use order, each once; an edge use not in the B-rep goes last.
    #[test]
    fn edgeuses_are_ordered_by_their_brep_then_input_order() {
        let mut k = Kernel::default();
        let brep = crate::primitive::api_primitives::create_box(
            &mut k,
            crate::math::Point3::new(0.0, 0.0, 0.0),
            1.0,
            2.0,
            3.0,
        )
        .unwrap();
        let mut brep_order = Vec::new();
        for f in bp1::faces(&brep, None).unwrap() {
            let (a, b) = face::faceuses(&brep, f).unwrap();
            for fu in [a, b].into_iter().flatten() {
                brep_order.extend(eu::faceuse_edgeuses(&brep, fu, false, None).unwrap());
            }
        }
        let last = *brep_order.last().unwrap();
        let first = brep_order[0];
        let foreign = [
            EdgeuseId::from_index(900_001),
            EdgeuseId::from_index(900_000),
        ];
        let input = vec![foreign[0], first, foreign[1], last];
        let ordered = order_edgeuses_by_brep(&brep, &input).unwrap();
        assert_eq!(ordered, vec![last, first, foreign[0], foreign[1]]);
    }

    fn fixture_key(entity: EntityRef, namespace: u64) -> ObjectRef {
        let (index, type_code) = match entity {
            EntityRef::Brep(id) => (id.index(), crate::geom::a_object::BREP_TYPE),
            EntityRef::Shell(id) => (id.index(), Shell::type_code()),
            EntityRef::Face(id) => (id.index(), face::TYPE),
            EntityRef::Faceuse(id) => (id.index(), 16022),
            EntityRef::Edge(id) => (id.index(), crate::topology::edge::TYPE),
            EntityRef::Edgeuse(id) => (id.index(), eu::TYPE),
            EntityRef::Vertex(id) => (id.index(), crate::topology::vertex::TYPE),
            EntityRef::Vertexuse(id) => (id.index(), crate::topology::vertexuse::TYPE),
            EntityRef::Loopuse(id) => (id.index(), crate::topology::loopuse::TYPE),
            EntityRef::Region(id) => (id.index(), Region::type_code()),
            EntityRef::Loop(id) => (id.index(), crate::topology::topology::TYPE),
        };
        ObjectRef {
            key: ObjectKey(
                namespace + u64::try_from(type_code).unwrap() * 1_000_000 + u64::from(index),
            ),
            type_code,
        }
    }

    const COPY_IDS: ShellCopyIdentities<'static> = ShellCopyIdentities {
        key_of: &copy_key,
        curve_ref: &|edge, type_code| ObjectRef {
            key: ObjectKey(
                3_000_000_000_000
                    + u64::try_from(type_code).unwrap() * 1_000_000
                    + u64::from(edge.index()),
            ),
            type_code,
        },
        boolean_source_lists: &|region| {
            [0_u64, 1].map(|list| ObjectRef {
                key: ObjectKey(4_000_000_000_000 + list * 1_000_000 + u64::from(region.index())),
                type_code: 0,
            })
        },
    };

    /// The API copied its source and ran the shell on the copy (the copy no longer
    /// defers; the shell's own status is whatever the fixture reaches).
    fn assert_copied(result: &Result<Brep>) {
        assert!(
            !matches!(result, Err(SolidError::Unported { .. })),
            "{result:?}"
        );
    }

    fn copy_key(entity: EntityRef) -> ObjectRef {
        fixture_key(entity, 2_000_000_000_000)
    }

    fn original_key(entity: EntityRef) -> ObjectRef {
        fixture_key(entity, 100_000_000_000)
    }

    fn result_key(entity: EntityRef) -> ObjectRef {
        fixture_key(entity, 200_000_000_000)
    }

    fn result_curve(edge: EdgeId, type_code: i64) -> ObjectRef {
        ObjectRef {
            key: ObjectKey(300_000_000_000 + u64::from(edge.index())),
            type_code,
        }
    }

    fn original_curve(edge: EdgeId, type_code: i64) -> ObjectRef {
        ObjectRef {
            key: ObjectKey(400_000_000_000 + u64::from(edge.index())),
            type_code,
        }
    }

    fn boolean_source_lists(result: bool, region: RegionId) -> [ObjectRef; 2] {
        [0, 1].map(|list| ObjectRef {
            key: ObjectKey(
                500_000_000_000
                    + u64::from(result) * 10_000_000_000
                    + u64::from(region.index()) * 2
                    + list,
            ),
            type_code: 0,
        })
    }

    /// Identities of the merge's new B-reps, disjoint from the fixture keys above
    /// (namespaces from 1000, curves and source lists from 700e9 / 800e9).
    struct MergeBodies;
    impl SweepIdentities for MergeBodies {
        fn topology(&self, brep: BrepId, entity: EntityRef) -> ObjectRef {
            crate::boolean::merge::p4::notification_key(1000 + brep.index(), false, entity)
        }
        fn owned_auxiliary_objects(&self, brep: BrepId, model: &Brep) -> Vec<ObjectKey> {
            model
                .edges()
                .iter()
                .filter(|(_, e)| e.curve.is_some())
                .map(|(edge, _)| merge_curve(brep, edge, 0).key)
                .collect()
        }
        fn curve(
            &self,
            brep: BrepId,
            edge: EdgeId,
            curve: &crate::curve::curve::Curve,
        ) -> ObjectRef {
            merge_curve(brep, edge, curve.type_code())
        }
        fn new_curve(&self, brep: BrepId, edge: EdgeId, type_code: i64) -> Result<ObjectRef> {
            Ok(merge_curve(brep, edge, type_code))
        }
        fn source_lists(&self, brep: BrepId, region: RegionId) -> Result<[ObjectRef; 2]> {
            Ok([0, 1].map(|list| ObjectRef {
                key: ObjectKey(
                    800_000_000_000
                        + u64::from(brep.index()) * 1_000_000_000
                        + u64::from(region.index()) * 2
                        + list,
                ),
                type_code: 0,
            }))
        }
    }

    fn merge_curve(brep: BrepId, edge: EdgeId, type_code: i64) -> ObjectRef {
        ObjectRef {
            key: ObjectKey(
                700_000_000_000 + u64::from(brep.index()) * 1_000_000_000 + u64::from(edge.index()),
            ),
            type_code,
        }
    }

    fn source_brep() -> Brep {
        let mut brep = Brep::new();
        brep.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
        brep
    }

    struct NotificationFixture {
        records: crate::topology::topology::NotifyRecords,
        attributes: AttributeStore,
    }

    impl NotificationFixture {
        fn new(original: &Brep) -> Self {
            let mut records = crate::topology::topology::NotifyRecords::new();
            records.insert(original.key(), Topology::new());
            records.insert(
                result_key(EntityRef::Brep(BrepId::from_index(0))).key,
                Topology::new(),
            );
            let entities = original
                .shells()
                .iter()
                .map(|(id, _)| EntityRef::Shell(id))
                .chain(original.faces().iter().map(|(id, _)| EntityRef::Face(id)))
                .chain(
                    original
                        .faceuses()
                        .iter()
                        .map(|(id, _)| EntityRef::Faceuse(id)),
                )
                .chain(original.edges().iter().map(|(id, _)| EntityRef::Edge(id)))
                .chain(
                    original
                        .edgeuses()
                        .iter()
                        .map(|(id, _)| EntityRef::Edgeuse(id)),
                )
                .chain(
                    original
                        .vertices()
                        .iter()
                        .map(|(id, _)| EntityRef::Vertex(id)),
                )
                .chain(
                    original
                        .vertexuses()
                        .iter()
                        .map(|(id, _)| EntityRef::Vertexuse(id)),
                )
                .chain(
                    original
                        .loopuses()
                        .iter()
                        .map(|(id, _)| EntityRef::Loopuse(id)),
                )
                .chain(
                    original
                        .regions()
                        .iter()
                        .map(|(id, _)| EntityRef::Region(id)),
                );
            for entity in entities {
                records.insert(original_key(entity).key, Topology::new());
            }
            Self {
                records,
                attributes: AttributeStore::default(),
            }
        }

        fn context(&mut self) -> OffsetNotifications<'_> {
            OffsetNotifications {
                records: &mut self.records,
                attributes: &mut self.attributes,
                original_key_of: &original_key,
                result_key_of: &result_key,
                original_curve_ref: &original_curve,
                result_curve_ref: &result_curve,
                boolean_source_lists: &boolean_source_lists,
                result_brep: result_key(EntityRef::Brep(BrepId::from_index(0))),
                merge_identities: Some(&MergeBodies),
            }
        }
    }

    fn executive() -> OffsetExecutive {
        OffsetExecutive::new(OffsetOperation::SolidOffset, 0.125, 1.0e-6)
    }

    fn run_face_prefix(
        exec: &mut OffsetExecutive,
        brep: &mut Brep,
        face: FaceId,
        extended: bool,
    ) -> Result<()> {
        let mut kernel = Kernel::default();
        let mut notifications = NotificationFixture::new(brep);
        exec.allocate_offset_brep(&kernel, &mut notifications.context())?;
        exec.offset_face_prefix(
            &mut kernel,
            brep,
            face,
            extended,
            &mut notifications.context(),
        )
    }

    fn assert_status<T: core::fmt::Debug>(result: Result<T>, code: i32) {
        assert_eq!(result.unwrap_err().sm_status(), Some(code));
    }

    /// The B-rep box (`query.brep`) these paths used to stop at is ported: on the
    /// synthetic operands they now run the merge engine, whose outcome here is not
    /// compared with upstream (success, or an ordinary failure of the engine).
    fn assert_reaches_merge<T: core::fmt::Debug>(result: Result<T>) {
        if let Err(error) = result {
            assert!(
                !error.is_unported() && error.operation().starts_with("boolean::merge"),
                "{error:?}"
            );
        }
    }

    fn assert_dependency<T: core::fmt::Debug>(result: Result<T>, symbol: &str, owner: &str) {
        let error = result.unwrap_err();
        assert!(
            matches!(&error, SolidError::Unported { upstream, unit } if *upstream == symbol && *unit == owner),
            "{error:?}"
        );
    }

    fn one_face(surface: bool) -> (Brep, FaceId) {
        let mut brep = source_brep();
        let region = brep
            .add_region_record(Region {
                in_brep: true,
                is_void: 1,
                ..Region::default()
            })
            .unwrap();
        brep.set_infinite_region(Some(region));
        let shell = brep
            .add_shell_record(Shell {
                region: Some(region),
                ..Shell::default()
            })
            .unwrap();
        brep.region_mut(region).unwrap().shells.push(shell);
        let face = brep.add_face(shell).unwrap();
        let first = brep
            .add_faceuse_record(Faceuse {
                shell: Some(shell),
                face: Some(face),
                orientation: OrientType::Same,
                ..Faceuse::default()
            })
            .unwrap();
        let second = brep
            .add_faceuse_record(Faceuse {
                shell: Some(shell),
                face: Some(face),
                mate: Some(first),
                orientation: OrientType::Opposite,
                ..Faceuse::default()
            })
            .unwrap();
        brep.faceuse_mut(first).unwrap().mate = Some(second);
        let record = brep.face_mut(face).unwrap();
        record.faceuse = Some(first);
        record.uv_domain = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        if surface {
            record.surface = Some(Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z)));
        }
        (brep, face)
    }

    fn source(brep: &Brep, id: u32) -> BrepRef<'_, BrepId> {
        BrepRef {
            brep,
            handle: BrepId::from_index(id),
        }
    }

    #[test]
    fn one_face_explicitly_sets_infinite_region_and_void_flag() {
        let (brep, face) = one_face(false);
        let shell = brep.face(face).unwrap().shell;
        let region = brep.shell(shell).unwrap().region.unwrap();
        assert_eq!(brep.infinite_region(), Some(region));
        let region = brep.region(region).unwrap();
        assert!(region.in_brep);
        assert_eq!(region.shells.as_slice(), &[shell]);
        assert_eq!(region.is_void(), 1);
    }

    #[test]
    fn extended_domain_selection_preserves_native_branch_order_and_restore_status() {
        let original = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let extension = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let tolerance = crate::math::EFF_ZERO;
        let at_tolerance = Extent2d::from_bounds(-tolerance, 0.0, 1.0, 1.0);
        assert!(at_tolerance.is_contained_by(&original, tolerance));
        let beyond_tolerance = Extent2d::from_bounds(-tolerance * 1.01, 0.0, 1.0, 1.0);
        assert!(!beyond_tolerance.is_contained_by(&original, tolerance));
        let mut restored = false;
        assert_eq!(
            choose_extended_domain(&original, &original, &extension, tolerance, || {
                restored = true;
                Ok(())
            })
            .unwrap(),
            ExtendedDomainChoice::Original
        );
        assert!(restored);

        restored = false;
        let inside = Extent2d::from_bounds(-0.5, -0.5, 1.5, 1.5);
        assert_eq!(
            choose_extended_domain(&inside, &original, &extension, tolerance, || {
                restored = true;
                Ok(())
            })
            .unwrap(),
            ExtendedDomainChoice::Extension
        );
        assert!(!restored);

        let extension_boundary = Extent2d::from_bounds(-1.0, -0.5, 1.5, 1.5);
        assert!(extension_boundary.is_contained_by(&extension, tolerance));
        let outside_extension = Extent2d::from_bounds(-1.0 - tolerance * 1.01, -0.5, 1.5, 1.5);
        assert!(!outside_extension.is_contained_by(&extension, tolerance));

        restored = false;
        let outside = Extent2d::from_bounds(-2.0, -2.0, 3.0, 3.0);
        assert_status(
            choose_extended_domain(&outside, &original, &extension, tolerance, || {
                restored = true;
                Ok(())
            }),
            SM_ERR,
        );
        assert!(restored);

        let restore_error = SolidError::invalid_input(OP_EXTENDED, "restore failed");
        assert!(matches!(
            choose_extended_domain(&outside, &original, &extension, tolerance, || {
                Err(restore_error.clone())
            }),
            Err(SolidError::InvalidInput { .. })
        ));
        let dependency = SolidError::unported("restore", "unit");
        assert!(matches!(
            choose_extended_domain(&outside, &original, &extension, tolerance, || {
                Err(dependency.clone())
            }),
            Err(SolidError::Unported { .. })
        ));

        // #34865: on a large domain [0, 20000]^2 where 1 ULP (3.64e-12) exceeds EFF_ZERO, a
        // 1-ULP overshoot past a zero-margin extension stays accepted under extension.scaled_zero(),
        // while a genuine overshoot past extension.scaled_zero() still refuses TrimPastExtension,
        // and a trim 9e-12 past a smaller original with a wider extension still upgrades.
        let large = Extent2d::from_bounds(0.0, 0.0, 20_000.0, 20_000.0);
        let large_tol = crate::geom::tol::ScaledZero::scaled_zero(&large);
        let one_ulp_past = Extent2d::from_bounds(0.0, 0.0, 20_000.0, 20_000.0_f64.next_up());
        assert_eq!(
            choose_extended_domain_with_extension_tol(
                &one_ulp_past,
                &large,
                &large,
                tolerance,
                large_tol,
                || Ok(()),
            )
            .unwrap(),
            ExtendedDomainChoice::Extension
        );
        let far_past = Extent2d::from_bounds(0.0, 0.0, 20_000.0, 20_000.0 + 10.0 * large_tol);
        assert_status(
            choose_extended_domain_with_extension_tol(
                &far_past,
                &large,
                &large,
                tolerance,
                large_tol,
                || Ok(()),
            ),
            SM_ERR,
        );
        let box_orig = Extent2d::from_bounds(0.0, 0.0, 60.0, 40.0);
        let box_ext = Extent2d::from_bounds(-10.0, -10.0, 70.0, 50.0);
        let slight_over = Extent2d::from_bounds(0.0, 0.0, 60.0 + 9e-12, 40.0);
        assert_eq!(
            choose_extended_domain_with_extension_tol(
                &slight_over,
                &box_orig,
                &box_ext,
                tolerance,
                crate::geom::tol::ScaledZero::scaled_zero(&box_ext),
                || Ok(()),
            )
            .unwrap(),
            ExtendedDomainChoice::Extension
        );
    }

    #[test]
    fn both_offset_paths_stop_at_real_missing_surface_and_restore_boolean_context() {
        for extended in [false, true] {
            let (mut original, _) = one_face(false);
            let mut kernel = Kernel::default();
            let mut exec = executive();
            exec.set_extend_convex_edges(extended);
            assert!(matches!(
                {
                    let mut notifications = NotificationFixture::new(&original);
                    exec.do_solid_offset(
                        &mut kernel,
                        Some(&mut original),
                        SolidOffsetOptions::default(),
                        &mut notifications.context(),
                    )
                },
                Err(SolidError::InvalidInput { .. })
            ));
            assert!(!kernel.context.doing_boolean());
            let temporary = exec.offset_brep().unwrap();
            assert_eq!(
                temporary.key(),
                result_key(EntityRef::Brep(BrepId::from_index(0))).key
            );
            assert_ne!(temporary.key(), original.key());
            assert_eq!(temporary.regions().len(), 1);
            let (id, region) = temporary.regions().iter().next().unwrap();
            assert_eq!(temporary.infinite_region(), Some(id));
            assert!(region.in_brep);
            assert_eq!(region.is_void(), 1);
            assert!(region.shells.is_empty());
            assert!(temporary.editing_enabled());
            assert_eq!(temporary.tolerance(), exec.approximation_tol_3d());
            assert!(temporary.shells().is_empty());
            assert!(temporary.faces().is_empty());
            assert!(temporary.edges().is_empty());
            assert!(temporary.vertices().is_empty());
        }
    }

    #[test]
    fn allocated_infinite_region_bypasses_p7_none_region_fallback() {
        let mut kernel = Kernel::default();
        let mut exec = executive();
        let mut notifications = NotificationFixture::new(&source_brep());
        exec.allocate_offset_brep(&kernel, &mut notifications.context())
            .unwrap();
        let mut temporary = exec.take_offset_brep().unwrap();
        let region = temporary.infinite_region();
        assert!(region.is_some());
        assert_eq!(
            temporary.key(),
            result_key(EntityRef::Brep(BrepId::from_index(0))).key
        );
        assert!(notifications
            .records
            .contains_key(&result_key(EntityRef::Region(region.unwrap())).key));
        // Nonempty loops pass p7's initial guards. Its curve-count check is after
        // region lookup, so reaching it proves the stale None fallback was skipped.
        let input = FaceCurvesInput {
            loops: vec![3],
            curves_3d: Some(vec![None]),
            orientations: vec![OrientType::Same],
            ..FaceCurvesInput::default()
        };
        let result = make_face_with_curves_with_kernel_context(
            &mut kernel,
            &mut temporary,
            region,
            input,
            Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z)),
            &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
            OrientType::Same,
            None,
            &|face| result_key(EntityRef::Face(face)),
            &mut NotificationStores {
                records: &mut notifications.records,
                attributes: &mut notifications.attributes,
                key_of: &result_key,
            },
        );
        assert!(matches!(
            result,
            Err(SolidError::InvalidInput {
                operation: "topology::brep::p7",
                ..
            })
        ));
        assert_eq!(temporary.infinite_region(), region);
        assert_eq!(temporary.regions().len(), 1);
        assert!(temporary.faces().is_empty());
    }

    #[test]
    fn region_void_uses_native_truthiness_and_validates_the_region_id() {
        let (mut brep, _) = one_face(false);
        let region = brep.infinite_region().unwrap();
        for (flag, expected) in [(0, false), (1, true), (2, true), (-1, true)] {
            brep.region_mut(region).unwrap().is_void = flag;
            assert_eq!(region_is_void(&brep, region), Ok(expected));
        }
        let missing = RegionId::from_index(99);
        assert!(matches!(
            region_is_void(&brep, missing),
            Err(SolidError::NotFound { entity: EntityRef::Region(id), .. }) if id == missing
        ));
    }

    #[test]
    fn faceuse_selection_returns_exact_extended_orientation_and_inset_use() {
        for flag in [0, 1, 2, -1] {
            for inset in [false, true] {
                // Break each direction separately: an inset after selecting the
                // first mate must dereference that mate, not the upward use again.
                for missing_first in [false, true] {
                    let (mut brep, face) = one_face(false);
                    let region = brep.infinite_region().unwrap();
                    brep.region_mut(region).unwrap().is_void = flag;
                    let first = brep.face(face).unwrap().faceuse.unwrap();
                    let second = brep.faceuse(first).unwrap().mate.unwrap();
                    let broken = if missing_first { first } else { second };
                    brep.faceuse_mut(broken).unwrap().mate = None;
                    let selected = select_offset_faceuse(&brep, face, true, inset, OP_EXTENDED);
                    let should_flip = flag == 0;
                    let needs_broken_mate = if missing_first {
                        should_flip || inset
                    } else {
                        should_flip && inset
                    };
                    if needs_broken_mate {
                        assert_status(selected, SM_ERR_NULL_POINTER);
                    } else {
                        assert_eq!(
                            selected,
                            Ok(if should_flip ^ inset { second } else { first })
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn faceuse_selection_returns_exact_rounded_identity_and_inset_use() {
        for flag in [0, 1, 2, -1] {
            for infinite_matches in [false, true] {
                for inset in [false, true] {
                    for missing_first in [false, true] {
                        let (mut brep, face) = one_face(false);
                        let region = brep.infinite_region().unwrap();
                        brep.region_mut(region).unwrap().is_void = flag;
                        if !infinite_matches {
                            let other = brep.add_region_record(Region::default()).unwrap();
                            brep.set_infinite_region(Some(other));
                        }
                        let first = brep.face(face).unwrap().faceuse.unwrap();
                        let second = brep.faceuse(first).unwrap().mate.unwrap();
                        let broken = if missing_first { first } else { second };
                        brep.faceuse_mut(broken).unwrap().mate = None;
                        let selected = select_offset_faceuse(&brep, face, false, inset, OP_SOLID);
                        let should_flip = !infinite_matches;
                        let needs_broken_mate = if missing_first {
                            should_flip || inset
                        } else {
                            should_flip && inset
                        };
                        if needs_broken_mate {
                            assert_status(selected, SM_ERR_NULL_POINTER);
                        } else {
                            assert_eq!(
                                selected,
                                Ok(if should_flip ^ inset { second } else { first })
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rounded_null_region_identity_is_not_an_extended_void_query() {
        let (mut brep, face) = one_face(false);
        let shell = brep.face(face).unwrap().shell;
        let first = brep.face(face).unwrap().faceuse.unwrap();
        brep.faceuse_mut(first).unwrap().mate = None;
        brep.set_infinite_region(None);
        // A non-null shell region differs from a null infinite region.
        assert_status(
            run_face_prefix(&mut executive(), &mut brep, face, false),
            SM_ERR_NULL_POINTER,
        );
        brep.shell_mut(shell).unwrap().region = None;
        assert!(matches!(
            run_face_prefix(&mut executive(), &mut brep, face, false),
            Err(SolidError::InvalidInput { .. })
        ));
        assert_status(
            run_face_prefix(&mut executive(), &mut brep, face, true),
            SM_ERR_NULL_POINTER,
        );
    }

    #[test]
    fn offset_face_post_geometry_policy_matches_null_and_ssi_boundaries() {
        // Synthetic policy evidence; normal executive calls skip SSI generation.
        for merge in [false, true] {
            for extend in [false, true] {
                let mut executive = executive();
                executive.set_merge_results(merge);
                executive.set_extend_convex_edges(extend);
                for count in [0, 1, 5, 6] {
                    let rejected =
                        matches!((merge, extend, count), (true, _, 1 | 5 | 6) | (_, true, 6));
                    let result = executive.skip_offset_face_geometry(
                        FaceId::from_index(0),
                        true,
                        true,
                        count,
                    );
                    if rejected {
                        assert_status(result, SM_ERR);
                    } else {
                        assert_eq!(result, Ok(false));
                    }
                    assert_eq!(
                        executive.skip_offset_face_geometry(
                            FaceId::from_index(0),
                            false,
                            true,
                            count
                        ),
                        Ok(false)
                    );
                    assert_eq!(
                        executive.skip_offset_face_geometry(
                            FaceId::from_index(0),
                            false,
                            false,
                            count
                        ),
                        Ok(true)
                    );
                    assert_status(
                        executive.skip_offset_face_geometry(
                            FaceId::from_index(0),
                            true,
                            false,
                            count,
                        ),
                        SM_ERR,
                    );
                }
            }
        }
    }

    #[test]
    fn empty_edge_synchronization_is_a_no_op_not_a_geometry_dependency() {
        let mut original = source_brep();
        let start = original.add_vertex(Vec3::ZERO).unwrap();
        let end = original.add_vertex(Vec3::X).unwrap();
        let edge = original.add_edge(start, end).unwrap();
        let first = original
            .add_edgeuse_record(crate::topology::Edgeuse {
                edge: Some(edge),
                ..crate::topology::Edgeuse::default()
            })
            .unwrap();
        let second = original
            .add_edgeuse_record(crate::topology::Edgeuse {
                edge: Some(edge),
                ..crate::topology::Edgeuse::default()
            })
            .unwrap();
        let mut kernel = Kernel::default();
        for extended in [false, true] {
            let mut exec = executive();
            exec.set_extend_convex_edges(extended);
            assert_eq!(
                {
                    let mut notifications = NotificationFixture::new(&original);
                    exec.mapped_edge_prefix(
                        &mut kernel,
                        &mut original,
                        first,
                        second,
                        MarkType::Mark,
                        &BTreeSet::new(),
                        &mut notifications.context(),
                    )
                },
                Ok(())
            );
            assert!(exec.offset_brep().is_none());
            assert_eq!(kernel.context.current_mark(MarkType::Mark), 1);
            let missing = EdgeuseId::from_index(99);
            assert!(matches!(
                { let mut notifications = NotificationFixture::new(&original); exec.mapped_edge_prefix(&mut kernel, &mut original, first, missing, MarkType::Mark, &BTreeSet::new(), &mut notifications.context()) },
                Err(SolidError::NotFound { entity: EntityRef::Edgeuse(id), .. }) if id == missing
            ));
        }
    }

    #[test]
    fn static_snapshot_preserves_sign_absolute_distance_tolerance_and_flags() {
        let mut brep = source_brep();
        brep.set_tolerance(3.25e-7);
        for distance in [0.125, -0.125, 0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY] {
            for extend_convex_edges in [false, true] {
                for merge_results in [false, true] {
                    let options = OffsetOptions {
                        distance,
                        extend_convex_edges,
                        merge_results,
                    };
                    let exec = configured_executive(&brep, options);
                    assert_eq!(exec.operation(), OffsetOperation::SolidOffset);
                    assert_eq!(exec.offset_distance().to_bits(), distance.abs().to_bits());
                    assert_eq!(exec.inset(), distance < 0.0);
                    assert_eq!(exec.approximation_tol_3d(), brep.tolerance());
                    assert_eq!(exec.tangency_tol_degrees(), (2.0 * PI / 180.0) * 180.0 / PI);
                    assert_eq!(exec.extend_convex_edges(), extend_convex_edges);
                    assert_eq!(exec.merge_results(), merge_results);
                    assert!(!exec.create_offset_solid());
                    assert!(exec.shell_faces().is_empty());
                }
            }
        }
        let exec = configured_executive(
            &brep,
            OffsetOptions {
                distance: f64::NAN,
                ..OffsetOptions::default()
            },
        );
        assert!(exec.offset_distance().is_nan());
        assert!(!exec.inset());
    }

    #[test]
    fn shell_snapshot_keeps_all_flags_and_the_ordered_duplicate_face_list() {
        let mut original = source_brep();
        original.set_tolerance(6.5e-7);
        let faces = [
            FaceId::from_index(9),
            FaceId::from_index(3),
            FaceId::from_index(9),
        ];
        for extend_convex_edges in [false, true] {
            for merge_results in [false, true] {
                for create_offset_solid in [false, true] {
                    let options = ShellOptions {
                        offset: OffsetOptions {
                            distance: -0.25,
                            extend_convex_edges,
                            merge_results,
                        },
                        create_offset_solid,
                        merge_sheet_side_walls: false,
                    };
                    let exec = configured_shell_executive(&original, options, &faces);
                    assert_eq!(exec.operation(), OffsetOperation::SolidOffset);
                    assert_eq!(exec.offset_distance(), 0.25);
                    assert!(exec.inset());
                    assert_eq!(exec.approximation_tol_3d(), original.tolerance());
                    assert_eq!(exec.extend_convex_edges(), extend_convex_edges);
                    assert_eq!(exec.merge_results(), merge_results);
                    assert_eq!(exec.create_offset_solid(), create_offset_solid);
                    assert_eq!(exec.shell_faces(), &faces);
                }
            }
        }
    }

    #[test]
    fn shell_inner_ordinary_status_is_not_collapsed_like_static_offset() {
        let mut original = source_brep();
        let shell = original.add_shell().unwrap();
        original.add_face(shell).unwrap();
        let mut kernel = Kernel::default();
        // Exercise exactly the post-query shell helper: the real public shell
        // entry point must still defer at IsManifoldSolid before reaching it.
        assert_status(
            {
                let mut notifications = NotificationFixture::new(&original);
                run_shell_offset(
                    &mut kernel,
                    &mut original,
                    // a thickness the input resolves, so the call reaches the shell helper
                    ShellOptions {
                        offset: OffsetOptions {
                            distance: 0.25,
                            ..OffsetOptions::default()
                        },
                        ..ShellOptions::default()
                    },
                    &[],
                    &mut notifications.context(),
                    OpenSplits::Joined,
                )
            },
            SM_ERR_NULL_POINTER,
        );
        assert_status(
            {
                let mut notifications = NotificationFixture::new(&original);
                offset_brep(
                    &mut kernel,
                    &mut original,
                    // a distance the input resolves, so the call reaches the status collapse
                    OffsetOptions {
                        distance: 0.25,
                        ..OffsetOptions::default()
                    },
                    &mut notifications.context(),
                )
            },
            SM_ERR,
        );
        assert!(!kernel.context.doing_boolean());
    }

    #[test]
    fn defaults_are_false_and_the_direct_skip_default_is_false() {
        assert_eq!(OffsetOptions::default().distance, 0.0);
        assert!(!OffsetOptions::default().extend_convex_edges);
        assert!(!OffsetOptions::default().merge_results);
        assert!(!ShellOptions::default().create_offset_solid);
        assert!(!SolidOffsetOptions::default().skip_stitch_merge);
    }

    #[derive(Debug, Default)]
    struct NotificationLog(Vec<(NotifyOperation, ObjectRef, Option<ObjectRef>)>);

    impl crate::geom::context::NotifyCallback for NotificationLog {
        fn execute(
            &mut self,
            operation: NotifyOperation,
            caller: ObjectRef,
            data1: Option<ObjectRef>,
            _data2: Option<ObjectRef>,
            _data3: Option<ObjectRef>,
        ) -> Result<()> {
            self.0.push((operation, caller, data1));
            Ok(())
        }

        fn as_any(&self) -> Option<&dyn core::any::Any> {
            Some(self)
        }
    }

    #[test]
    fn face_geometry_error_precedes_builder_mutation_and_notifications() {
        let (mut original, face) = one_face(false);
        let mut fixture = NotificationFixture::new(&original);
        let mut executive = executive();
        executive
            .allocate_offset_brep(&Kernel::default(), &mut fixture.context())
            .unwrap();
        let original_before = format!("{original:?}");
        let result_before = format!("{:?}", executive.offset_brep());
        let records_before = fixture.records.clone();
        let attributes_before = format!("{:?}", fixture.attributes);
        let mut kernel = Kernel::default();
        kernel
            .context
            .set_user_notify_callback(Some(Box::<NotificationLog>::default()));
        kernel
            .context
            .set_sys_notify_callback(Some(Box::<NotificationLog>::default()));
        assert!(matches!(
            executive.offset_face_prefix(
                &mut kernel,
                &mut original,
                face,
                false,
                &mut fixture.context()
            ),
            Err(SolidError::InvalidInput { .. })
        ));
        assert_eq!(format!("{original:?}"), original_before);
        assert_eq!(format!("{:?}", executive.offset_brep()), result_before);
        assert_eq!(fixture.records, records_before);
        assert_eq!(format!("{:?}", fixture.attributes), attributes_before);
        for callback in [
            kernel.context.user_notify_callback(),
            kernel.context.sys_notify_callback(),
        ] {
            let log = callback
                .unwrap()
                .as_any()
                .unwrap()
                .downcast_ref::<NotificationLog>()
                .unwrap();
            assert!(log.0.is_empty());
        }
    }

    #[test]
    fn face_builder_kernel_scope_restores_callbacks_on_noop_and_early_error() {
        for has_surface in [false, true] {
            let (mut original, face) = one_face(true);
            let faceuse = original.face(face).unwrap().faceuse.unwrap();
            let mut fixture = NotificationFixture::new(&original);
            let source_key = original_key(EntityRef::Face(face));
            let offset_key = result_key(EntityRef::Face(face));
            assert_ne!(source_key.key, offset_key.key);
            fixture
                .records
                .get_mut(&source_key.key)
                .unwrap()
                .set_user_index1(17);
            fixture
                .records
                .or_default(offset_key.key)
                .set_user_index1(93);
            let records_before = fixture.records.clone();
            let mut kernel = Kernel::default();
            let event = (NotifyOperation::Copy, source_key, Some(offset_key));
            kernel
                .context
                .set_user_notify_callback(Some(Box::new(NotificationLog(vec![event]))));
            kernel
                .context
                .set_sys_notify_callback(Some(Box::new(NotificationLog(vec![event]))));
            let mut executive = executive();
            let mut surface =
                has_surface.then(|| Surface::from(Plane::from_normal(Vec3::Z, Vec3::Z)));
            // No temporary exists: a non-null surface reaches the builder's actual
            // NER before construction; null preserves its legacy successful no-op.
            let status = executive.build_offset_of_faceuse_with_kernel_context(
                &mut kernel,
                &mut original,
                faceuse,
                &mut surface,
                &crate::offset::offset_geometry_creation::SsiData::default(),
                &mut NotificationStores {
                    records: &mut fixture.records,
                    attributes: &mut fixture.attributes,
                    key_of: &original_key,
                },
                &result_key,
                &result_curve,
            );
            if has_surface {
                assert_status(status, SM_ERR_NULL_POINTER);
                assert!(surface.is_some());
            } else {
                assert_eq!(status, Ok(()));
            }
            assert_eq!(fixture.records, records_before);
            for callback in [
                kernel.context.user_notify_callback(),
                kernel.context.sys_notify_callback(),
            ] {
                let log = callback
                    .unwrap()
                    .as_any()
                    .unwrap()
                    .downcast_ref::<NotificationLog>()
                    .unwrap();
                assert_eq!(log.0, [event]);
            }
        }
    }

    fn wire_use(brep: &mut Brep) -> EdgeuseId {
        use crate::topology::{Edgeuse, EdgeuseOwner, Vertexuse, VertexuseOwner};
        let start = brep.add_vertex(Vec3::ZERO).unwrap();
        let end = brep.add_vertex(Vec3::X).unwrap();
        let edge = brep.add_edge(start, end).unwrap();
        brep.edge_mut(edge).unwrap().curve = Some(crate::curve::curve::Curve::from(
            crate::curve::line::Line::from_points(Vec3::ZERO, Vec3::X, 3),
        ));
        brep.edge_mut(edge).unwrap().interval = crate::geom::extent1d::Extent1d::from_raw(0.0, 1.0);
        let mut first = None;
        for (vertex, orientation) in [(start, OrientType::Same), (end, OrientType::Opposite)] {
            let vertexuse = brep
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(vertex),
                    ..Vertexuse::default()
                })
                .unwrap();
            let edgeuse = brep
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    vertexuse: Some(vertexuse),
                    owner: EdgeuseOwner::Shell(None),
                    orientation,
                    ..Edgeuse::default()
                })
                .unwrap();
            brep.vertexuse_mut(vertexuse).unwrap().owner = VertexuseOwner::Edgeuse(Some(edgeuse));
            brep.vertex_mut(vertex).unwrap().vertexuses.push(vertexuse);
            brep.edge_mut(edge).unwrap().edgeuses.push(edgeuse);
            first.get_or_insert(edgeuse);
        }
        first.unwrap()
    }

    #[test]
    fn mapped_builder_notifies_real_kernel_and_copies_disjoint_records_and_attributes() {
        use crate::geom::attribute::{Attribute, Behavior};
        let mut original = source_brep();
        let old = wire_use(&mut original);
        let mut result = Brep::new_with_infinite_region().unwrap();
        let result_brep = result_key(EntityRef::Brep(BrepId::from_index(0)));
        result.set_key(result_brep.key);
        let new = wire_use(&mut result);
        let mut fixture = NotificationFixture::new(&original);
        let entities = [
            (EntityRef::Edge(EdgeId::from_index(0)), 37),
            (EntityRef::Vertex(VertexId::from_index(0)), 11),
            (EntityRef::Vertex(VertexId::from_index(1)), 53),
        ];
        for (entity, value) in entities {
            fixture
                .records
                .get_mut(&original_key(entity).key)
                .unwrap()
                .set_user_index1(value);
            fixture
                .records
                .insert(result_key(entity).key, Topology::new());
        }
        let attribute = fixture
            .attributes
            .insert(Attribute::new(77, Behavior::Copy))
            .unwrap();
        fixture
            .attributes
            .add_attribute(original_key(entities[0].0).key, attribute)
            .unwrap();
        let mut kernel = Kernel::default();
        kernel
            .context
            .set_user_notify_callback(Some(Box::<NotificationLog>::default()));
        let mut outer =
            MarkLock::new(std::slice::from_mut(&mut kernel.context), 0, ALL_MARKS).unwrap();
        let mut exec = executive();
        exec.set_offset_brep(result);
        exec.relate_edgeuses(old, new);
        let status = with_mark_lock(&mut kernel, ALL_MARKS, |kernel, mark| {
            assert_eq!(mark, MarkType::Mark2);
            let current = kernel.context.current_mark(mark);
            let result = exec.mapped_edge_prefix(
                kernel,
                &mut original,
                old,
                old,
                mark,
                &BTreeSet::new(),
                &mut fixture.context(),
            );
            assert_eq!(kernel.context.current_mark(mark), current);
            assert!(kernel.context.is_mark_locked(mark));
            result
        })
        .unwrap();
        // EdgeuseOffset dereferences the wire use's null face (undefined upstream)
        // only after the edge and vertex notifications below.
        assert!(
            matches!(&status, Err(SolidError::InvalidInput { reason, .. }) if *reason == "edge use without face"),
            "{status:?}"
        );
        for (entity, value) in entities {
            assert_ne!(original_key(entity).key, result_key(entity).key);
            assert_eq!(
                fixture
                    .records
                    .get(&original_key(entity).key)
                    .unwrap()
                    .user_index1(),
                value
            );
            assert_eq!(
                fixture
                    .records
                    .get(&result_key(entity).key)
                    .unwrap()
                    .user_index1(),
                value
            );
        }
        assert!(fixture
            .attributes
            .find_attribute(result_key(entities[0].0).key, 77)
            .is_some());
        let log = kernel
            .context
            .user_notify_callback()
            .unwrap()
            .as_any()
            .unwrap()
            .downcast_ref::<NotificationLog>()
            .unwrap();
        let expected: Vec<_> = entities
            .into_iter()
            .map(|(entity, _)| {
                (
                    NotifyOperation::Copy,
                    original_key(entity),
                    Some(result_key(entity)),
                )
            })
            .collect();
        assert_eq!(log.0, expected);
        assert!(kernel.context.is_mark_locked(MarkType::Mark));
        assert!(!kernel.context.is_mark_locked(MarkType::Mark2));
        assert_eq!(kernel.context.current_mark(MarkType::Mark), 3);
        assert_eq!(kernel.context.current_mark(MarkType::Mark2), 3);
        outer
            .release(std::slice::from_mut(&mut kernel.context))
            .unwrap();
    }

    #[test]
    fn kernel_context_synchronization_preserves_result_keys_on_post_split_error() {
        let mut original = source_brep();
        let old = wire_use(&mut original);
        let other = wire_use(&mut original);
        let mut kernel = Kernel::default();
        let mut result = Brep::new_with_infinite_region().unwrap();
        result.set_key(result_key(EntityRef::Brep(BrepId::from_index(0))).key);
        result.set_editing_enabled(true);
        let whole = wire_use(&mut result);
        let part = wire_use(&mut result);
        let part_edge = eu::edge(&result, part).unwrap().unwrap();
        let part_interval = crate::geom::extent1d::Extent1d::from_raw(0.25, 1.0);
        result.edge_mut(part_edge).unwrap().interval = part_interval;
        result
            .edge_mut(part_edge)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .edit_parameterization(&kernel, &part_interval)
            .unwrap();
        let mut fixture = NotificationFixture::new(&original);
        let source_records = (*fixture.records).clone();
        let entities = result
            .edges()
            .iter()
            .map(|(id, _)| EntityRef::Edge(id))
            .chain(
                result
                    .edgeuses()
                    .iter()
                    .map(|(id, _)| EntityRef::Edgeuse(id)),
            )
            .chain(
                result
                    .vertices()
                    .iter()
                    .map(|(id, _)| EntityRef::Vertex(id)),
            )
            .chain(
                result
                    .vertexuses()
                    .iter()
                    .map(|(id, _)| EntityRef::Vertexuse(id)),
            )
            .chain(result.regions().iter().map(|(id, _)| EntityRef::Region(id)));
        for entity in entities {
            fixture
                .records
                .insert(result_key(entity).key, Topology::new());
        }
        kernel
            .context
            .set_user_notify_callback(Some(Box::<NotificationLog>::default()));
        let mut exec = executive();
        exec.set_offset_brep(result);
        exec.relate_edgeuses(old, part);
        exec.relate_edgeuses(other, whole);
        // This ownerless wire fixture splits, but has no cw/ccw neighbours for
        // insert_breaks to append. Preserve the real partial edit and callbacks
        // on the ensuing null-pointer status, not a fabricated synchronized list.
        assert_status(
            exec.synchronize_offset_edgeuses_with_kernel_context(
                &mut kernel,
                Some(old),
                Some(other),
                &mut NotificationStores {
                    records: &mut fixture.records,
                    attributes: &mut fixture.attributes,
                    key_of: &result_key,
                },
                &result_curve,
            ),
            1006,
        );
        assert_eq!(exec.offset_brep().unwrap().edges().len(), 3);
        assert_eq!(exec.offset_brep().unwrap().vertices().len(), 5);
        for (key, record) in source_records {
            assert_eq!(fixture.records.get(&key), Some(&record));
        }
        let whole_edge = eu::edge(exec.offset_brep().unwrap(), whole)
            .unwrap()
            .unwrap();
        let log = kernel
            .context
            .user_notify_callback()
            .unwrap()
            .as_any()
            .unwrap()
            .downcast_ref::<NotificationLog>()
            .unwrap();
        assert!(log.0.iter().any(
            |(operation, caller, _)| *operation == NotifyOperation::PreEdit
                && *caller == result_key(EntityRef::Edge(whole_edge))
        ));
        assert!(log
            .0
            .iter()
            .all(|(_, caller, _)| caller.key.0 >= 200_000_000_000));
        assert!(!kernel.context.doing_boolean());
        assert_eq!(kernel.context.current_mark(MarkType::Mark), 1);
    }

    #[test]
    fn null_and_invalid_selection_guards_do_not_touch_notification_capability() {
        use crate::geom::attribute::{Attribute, Behavior};
        let (original, face) = one_face(true);
        let mut fixture = NotificationFixture::new(&original);
        let attribute = fixture
            .attributes
            .insert(Attribute::new(81, Behavior::Copy))
            .unwrap();
        fixture
            .attributes
            .add_attribute(original.key(), attribute)
            .unwrap();
        let before = fixture.records.clone();
        let never_key =
            |_: EntityRef| -> ObjectRef { panic!("guard called a topology key callback") };
        let never_curve =
            |_: EdgeId, _: i64| -> ObjectRef { panic!("guard called a curve key callback") };
        let mut kernel = Kernel::default();
        {
            let mut notifications = OffsetNotifications {
                records: &mut fixture.records,
                attributes: &mut fixture.attributes,
                original_key_of: &never_key,
                result_key_of: &never_key,
                original_curve_ref: &never_curve,
                result_curve_ref: &never_curve,
                boolean_source_lists: &|_, _| panic!("guard called a source-list callback"),
                result_brep: result_key(EntityRef::Brep(BrepId::from_index(0))),
                merge_identities: None,
            };
            assert_status(
                api_offset_brep_full(
                    &mut kernel,
                    None,
                    OffsetOptions::default(),
                    &mut notifications,
                ),
                1007,
            );
            assert_status(
                api_shell_brep_full(
                    &mut kernel,
                    None,
                    ShellOptions::default(),
                    &[None],
                    &COPY_IDS,
                    &mut notifications,
                ),
                1007,
            );
            for faces in [
                vec![None],
                vec![Some((BrepId::from_index(8), face))],
                vec![Some((BrepId::from_index(7), FaceId::from_index(99)))],
            ] {
                assert_status(
                    api_shell_brep_full(
                        &mut kernel,
                        Some(source(&original, 7)),
                        ShellOptions::default(),
                        &faces,
                        &COPY_IDS,
                        &mut notifications,
                    ),
                    1007,
                );
            }
            for extended in [false, true] {
                let mut exec = executive();
                exec.set_extend_convex_edges(extended);
                assert_status(
                    exec.do_solid_offset(
                        &mut kernel,
                        None,
                        SolidOffsetOptions::default(),
                        &mut notifications,
                    ),
                    SM_ERR_NULL_POINTER,
                );
                assert!(exec.offset_brep().is_none());
            }
            assert_status(
                executive().do_extended_offset(&mut kernel, None, &mut notifications),
                SM_ERR_NULL_POINTER,
            );
        }
        assert_eq!(fixture.records, before);
        assert_eq!(
            fixture.attributes.find_attribute(original.key(), 81),
            Some(attribute)
        );
        assert!(!kernel.context.doing_boolean());
        assert_eq!(kernel.context.current_mark(MarkType::Mark), 1);
    }

    #[test]
    fn native_api_null_and_member_null_statuses_are_distinct() {
        let mut kernel = Kernel::default();
        assert_status(
            {
                let mut notifications = NotificationFixture::new(&source_brep());
                api_offset_brep_full(
                    &mut kernel,
                    None,
                    OffsetOptions::default(),
                    &mut notifications.context(),
                )
            },
            1007,
        );
        assert_status(
            {
                let mut notifications = NotificationFixture::new(&source_brep());
                api_shell_brep_full(
                    &mut kernel,
                    None,
                    ShellOptions::default(),
                    &[None],
                    &COPY_IDS,
                    &mut notifications.context(),
                )
            },
            1007,
        );
        for extended in [false, true] {
            let mut exec = executive();
            exec.set_extend_convex_edges(extended);
            assert_status(
                {
                    let mut notifications = NotificationFixture::new(&source_brep());
                    exec.do_solid_offset(
                        &mut kernel,
                        None,
                        SolidOffsetOptions::default(),
                        &mut notifications.context(),
                    )
                },
                SM_ERR_NULL_POINTER,
            );
            assert!(exec.offset_brep().is_none());
            assert!(!kernel.context.doing_boolean());
        }
        assert_status(
            {
                let mut notifications = NotificationFixture::new(&source_brep());
                executive().do_extended_offset(&mut kernel, None, &mut notifications.context())
            },
            SM_ERR_NULL_POINTER,
        );
    }

    #[test]
    fn extended_dispatch_ignores_skip_and_never_enters_boolean_scope() {
        let (mut original, _) = one_face(false);
        for previous in [false, true] {
            for skip_stitch_merge in [false, true] {
                let mut kernel = Kernel::default();
                kernel.context.set_doing_boolean(previous);
                let mut exec = executive();
                exec.set_extend_convex_edges(true);
                assert!(matches!(
                    {
                        let mut notifications = NotificationFixture::new(&original);
                        exec.do_solid_offset(
                            &mut kernel,
                            Some(&mut original),
                            SolidOffsetOptions { skip_stitch_merge },
                            &mut notifications.context(),
                        )
                    },
                    Err(SolidError::InvalidInput { .. })
                ));
                assert_eq!(kernel.context.doing_boolean(), previous);
                assert_eq!(exec.offset_brep().unwrap().tolerance(), 1.0e-6);
            }
        }
    }

    #[test]
    fn boolean_scope_restores_on_success_ordinary_error_and_deferred_error() {
        for previous in [false, true] {
            let mut kernel = Kernel::default();
            kernel.context.set_doing_boolean(previous);
            assert_eq!(
                with_doing_boolean(&mut kernel, |kernel| {
                    assert!(kernel.context.doing_boolean());
                    Ok(37)
                }),
                Ok(37)
            );
            assert_eq!(kernel.context.doing_boolean(), previous);
            for error in [
                SolidError::sm_err(OP_SOLID),
                SolidError::unported("SmBrep::ShrinkGeometry", "topology.brep_p4"),
            ] {
                let result: Result<()> = with_doing_boolean(&mut kernel, |kernel| {
                    assert!(kernel.context.doing_boolean());
                    Err(error.clone())
                });
                assert_eq!(result, Err(error));
                assert_eq!(kernel.context.doing_boolean(), previous);
            }
        }
    }

    #[test]
    fn rounded_face_offset_uses_real_infinite_region_before_geometry_creation() {
        let (mut original, _) = one_face(false);
        let mut kernel = Kernel::default();
        for inset in [false, true] {
            let mut exec = executive();
            exec.set_inset(inset);
            assert!(matches!(
                {
                    let mut notifications = NotificationFixture::new(&original);
                    exec.do_solid_offset(
                        &mut kernel,
                        Some(&mut original),
                        SolidOffsetOptions::default(),
                        &mut notifications.context(),
                    )
                },
                Err(SolidError::InvalidInput { .. })
            ));
            assert!(!kernel.context.doing_boolean());
            assert!(exec.offset_brep().unwrap().faces().is_empty());
        }
    }

    #[test]
    fn faces_are_processed_in_native_order_without_grouping_selected_faces_first() {
        let (mut original, first) = one_face(false);
        let shell = original.face(first).unwrap().shell;
        let second = original.add_face(shell).unwrap();
        let mut kernel = Kernel::default();
        for extended in [false, true] {
            let mut exec = executive();
            exec.set_extend_convex_edges(extended);
            exec.set_shell_faces(&[second]);
            assert!(matches!(
                {
                    let mut notifications = NotificationFixture::new(&original);
                    exec.do_solid_offset(
                        &mut kernel,
                        Some(&mut original),
                        SolidOffsetOptions::default(),
                        &mut notifications.context(),
                    )
                },
                Err(SolidError::InvalidInput { .. })
            ));
            let mut exec = executive();
            exec.set_extend_convex_edges(extended);
            exec.set_shell_faces(&[first]);
            // The first face's copy prefix reaches its missing surface before
            // even inspecting the malformed second face's absent faceuse.
            assert_status(
                {
                    let mut notifications = NotificationFixture::new(&original);
                    exec.do_solid_offset(
                        &mut kernel,
                        Some(&mut original),
                        SolidOffsetOptions::default(),
                        &mut notifications.context(),
                    )
                },
                SM_ERR_NULL_POINTER,
            );
        }
    }

    #[test]
    fn empty_solid_always_shrinks_before_skip_or_merge() {
        let mut original = source_brep();
        for previous in [false, true] {
            for skip_stitch_merge in [false, true] {
                for merge in [false, true] {
                    let mut kernel = Kernel::default();
                    kernel.context.set_doing_boolean(previous);
                    let mut exec = executive();
                    exec.set_merge_results(merge);
                    exec.set_create_offset_solid(true);
                    let result = {
                        let mut notifications = NotificationFixture::new(&original);
                        exec.do_solid_offset(
                            &mut kernel,
                            Some(&mut original),
                            SolidOffsetOptions { skip_stitch_merge },
                            &mut notifications.context(),
                        )
                    };
                    assert_eq!(kernel.context.doing_boolean(), previous);
                    if skip_stitch_merge {
                        // The shrunk empty temporary is handed over unstitched.
                        let result = result.unwrap();
                        assert!(result.faces().is_empty());
                        assert_eq!(result.tolerance(), exec.approximation_tol_3d());
                        assert!(exec.offset_brep().is_none());
                    } else if merge {
                        // the empty offset merges into the new merge B-rep, which
                        // takes the original's tolerance; the temporary is deleted
                        let result = result.unwrap();
                        assert!(result.faces().is_empty());
                        assert_eq!(result.tolerance(), original.tolerance());
                        assert!(exec.offset_brep().is_none());
                    } else {
                        assert!(result.unwrap().faces().is_empty());
                        assert!(exec.offset_brep().is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn copied_face_requests_real_curves_and_surface_before_p7_constructor() {
        let mut kernel = Kernel::default();
        for extended in [false, true] {
            let (mut original, face) = one_face(false);
            let mut exec = executive();
            exec.set_shell_faces(&[face, face]);
            exec.set_extend_convex_edges(extended);
            assert_status(
                {
                    let mut notifications = NotificationFixture::new(&original);
                    exec.do_solid_offset(
                        &mut kernel,
                        Some(&mut original),
                        SolidOffsetOptions::default(),
                        &mut notifications.context(),
                    )
                },
                SM_ERR_NULL_POINTER,
            );
            assert_eq!(exec.shell_faces(), &[face, face]);
            assert!(!kernel.context.doing_boolean());
        }
        for extended in [false, true] {
            let (mut original, face) = one_face(true);
            let mut exec = executive();
            exec.set_shell_faces(&[face]);
            exec.set_extend_convex_edges(extended);
            // The loop-free fixture reaches p7's real input guard. The temporary
            // supplies its actual infinite region, not p7's stale None fallback.
            let mut notifications = NotificationFixture::new(&original);
            let error = exec
                .do_solid_offset(
                    &mut kernel,
                    Some(&mut original),
                    SolidOffsetOptions::default(),
                    &mut notifications.context(),
                )
                .unwrap_err();
            assert!(matches!(
                error,
                SolidError::InvalidInput {
                    operation: "topology::brep::p7",
                    ..
                }
            ));
            assert!(exec.offset_brep().unwrap().faces().is_empty());
        }
    }

    #[test]
    fn extension_reaches_real_replace_surface_with_result_identity_and_live_callback() {
        let mut kernel = Kernel::default();
        kernel
            .context
            .set_user_notify_callback(Some(Box::<NotificationLog>::default()));
        let (mut result, face) = one_face(true);
        let face_ref = result_key(EntityRef::Face(face));
        result.set_key(result_key(EntityRef::Brep(BrepId::from_index(0))).key);
        let old_domain = result.face(face).unwrap().uv_domain;
        result.face_mut(face).unwrap().rectangular_trim = 1;
        let mut fixture = NotificationFixture::new(&source_brep());
        let mut record = Topology::new();
        record.set_user_index1(912);
        fixture.records.insert(face_ref.key, record);
        let mut exec = executive();
        exec.insert_extended_surface(
            face_ref.key.0,
            Surface::from(Plane::from_normal(Vec3::Z, Vec3::Z)),
        );
        exec.set_offset_brep(result);
        assert_eq!(
            exec.extend_result_faces_prefix(&mut kernel, MarkType::Mark, &mut fixture.context()),
            Ok(())
        );
        // ReplaceSurface ran in full: PRE_EDIT, SetSurface's CHANGE_GEOMETRY (with the
        // surfaces' identities) and POST_EDIT, then the extended surface replaced the
        // face's surface and its trim domain was chosen
        let result = exec.offset_brep().unwrap();
        assert_eq!(result.faces().len(), 1);
        assert_eq!(
            result.face(face).unwrap().rectangular_trim,
            crate::topology::face::p2::UNSURE
        );
        assert_ne!(result.face(face).unwrap().uv_domain, old_domain);
        let record_after = fixture.records.get(&face_ref.key).unwrap();
        assert_eq!(record_after.user_index1(), 912);
        assert!(record_after.is_marked(&kernel.context, MarkType::Mark));
        let log = kernel
            .context
            .user_notify_callback()
            .unwrap()
            .as_any()
            .unwrap()
            .downcast_ref::<NotificationLog>()
            .unwrap();
        // two ReplaceSurface calls, each PRE_EDIT, CHANGE_GEOMETRY (the new plane's
        // identity as data 1) and POST_EDIT on the face
        let ops: Vec<_> = log.0.iter().map(|(op, caller, _)| (*op, *caller)).collect();
        let round = [
            (NotifyOperation::PreEdit, face_ref),
            (NotifyOperation::ChangeGeometry, face_ref),
            (NotifyOperation::PostEdit, face_ref),
        ];
        assert_eq!(ops, [round, round].concat());
        for (op, _, data1) in &log.0 {
            if *op == NotifyOperation::ChangeGeometry {
                assert_eq!(data1.map(|d| d.type_code), Some(15011));
            } else {
                assert_eq!(*data1, Some(face_ref));
            }
        }
    }

    #[test]
    fn extended_faces_skip_marked_before_geometry_or_notification() {
        let mut kernel = Kernel::default();
        kernel
            .context
            .set_user_notify_callback(Some(Box::<NotificationLog>::default()));
        let (result, face_id) = one_face(true);
        let original_trim = result.face(face_id).unwrap().rectangular_trim;
        let key = result_key(EntityRef::Face(face_id));
        let mut fixture = NotificationFixture::new(&source_brep());
        let mut record = Topology::new();
        record.set_user_index1(321);
        record.mark(Some(&kernel.context), MarkType::Mark);
        fixture.records.insert(key.key, record);
        let original_records = fixture.records.clone();
        let mut exec = executive();
        exec.insert_extended_surface(
            key.key.0,
            Surface::from(Plane::from_normal(Vec3::Z, Vec3::Z)),
        );
        exec.set_offset_brep(result);
        assert_eq!(
            exec.extend_result_faces_prefix(&mut kernel, MarkType::Mark, &mut fixture.context()),
            Ok(())
        );
        let result = exec.offset_brep().unwrap();
        assert_eq!(
            result.face(face_id).unwrap().rectangular_trim,
            original_trim
        );
        assert_eq!(fixture.records, original_records);
        assert_eq!(fixture.records.get(&key.key).unwrap().user_index1(), 321);
        let log = kernel
            .context
            .user_notify_callback()
            .unwrap()
            .as_any()
            .unwrap()
            .downcast_ref::<NotificationLog>()
            .unwrap();
        assert!(log.0.is_empty());
    }

    /// #27064: in a local operation, an offset face whose sources all keep their surfaces and
    /// every edge and vertex (a wall of an earlier thread beside the moved face) already lies
    /// on its own surface within its own trims. `extend_result_faces_prefix` leaves it as it
    /// is: no extended surface swapped in and back, its trims not dropped. A face that is not
    /// kept is still extended: one with no kept source, one with only one of two sources
    /// kept, and an inverted one.
    #[test]
    fn kept_faces_are_not_extended_again() {
        let source_fu = FaceuseId::from_index(0);
        let other_fu = FaceuseId::from_index(1);
        // the face's `rectangular_trim` and `uv_domain` after the step, with its record's
        // notifications, for an executive `setup` relates to it
        let run = |setup: &dyn Fn(&mut OffsetExecutive, FaceId)| {
            let mut kernel = Kernel::default();
            kernel
                .context
                .set_user_notify_callback(Some(Box::<NotificationLog>::default()));
            let (mut result, face_id) = one_face(true);
            let key = result_key(EntityRef::Face(face_id));
            result.set_key(result_key(EntityRef::Brep(BrepId::from_index(0))).key);
            result.face_mut(face_id).unwrap().rectangular_trim = 1;
            let original_domain = result.face(face_id).unwrap().uv_domain;
            let mut fixture = NotificationFixture::new(&source_brep());
            let mut exec = OffsetExecutive::new(OffsetOperation::LocalOperation, 0.0, 1.0e-6);
            setup(&mut exec, face_id);
            exec.insert_extended_surface(
                key.key.0,
                Surface::from(Plane::from_normal(Vec3::Z, Vec3::Z)),
            );
            exec.set_offset_brep(result);
            assert_eq!(
                exec.extend_result_faces_prefix(
                    &mut kernel,
                    MarkType::Mark,
                    &mut fixture.context()
                ),
                Ok(())
            );
            let face = exec.offset_brep().unwrap().face(face_id).unwrap();
            let notified = !kernel
                .context
                .user_notify_callback()
                .unwrap()
                .as_any()
                .unwrap()
                .downcast_ref::<NotificationLog>()
                .unwrap()
                .0
                .is_empty();
            (
                face.rectangular_trim,
                face.uv_domain == original_domain,
                notified,
            )
        };

        let kept = |exec: &mut OffsetExecutive, face: FaceId| {
            exec.relate_faceuse(source_fu, face);
            exec.kept_faceuses.insert(source_fu);
        };
        assert_eq!(run(&kept), (1, true, false));

        let unsure = crate::topology::face::p2::UNSURE;
        let not_kept = |exec: &mut OffsetExecutive, face: FaceId| {
            exec.relate_faceuse(source_fu, face);
        };
        assert_eq!(run(&not_kept).0, unsure);
        let half_kept = |exec: &mut OffsetExecutive, face: FaceId| {
            kept(exec, face);
            exec.relate_faceuse(other_fu, face);
        };
        assert_eq!(run(&half_kept).0, unsure);
        let inverted = |exec: &mut OffsetExecutive, face: FaceId| {
            kept(exec, face);
            exec.inverted_faces.insert(face);
        };
        assert_eq!(run(&inverted).0, unsure);
    }

    #[test]
    fn extended_face_is_marked_before_real_replace_surface() {
        let mut kernel = Kernel::default();
        let (result, face_id) = one_face(true);
        let key = result_key(EntityRef::Face(face_id));
        let mut fixture = NotificationFixture::new(&source_brep());
        let mut record = Topology::new();
        record.set_user_index1(654);
        fixture.records.insert(key.key, record);
        let mut exec = executive();
        exec.insert_extended_surface(
            key.key.0,
            Surface::from(Plane::from_normal(Vec3::Z, Vec3::Z)),
        );
        exec.set_offset_brep(result);
        assert_eq!(
            exec.extend_result_faces_prefix(&mut kernel, MarkType::Mark, &mut fixture.context()),
            Ok(())
        );
        let record = fixture.records.get(&key.key).unwrap();
        assert_eq!(record.user_index1(), 654);
        assert!(record.is_marked(&kernel.context, MarkType::Mark));
    }

    /// #38549: a plane whose box stops short of the trims is given one that holds them and the
    /// face's edges with as much again round them, and keeps its parameters. A cylinder, which
    /// ends where its domain does, stays as it is.
    #[test]
    fn a_plane_is_widened_to_hold_trims_past_its_box_and_a_cylinder_is_not() {
        use crate::math::{Point2, Point3};

        let mut k = Kernel::default();
        let brep = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let f = bp1::faces(&brep, None).unwrap()[0];
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            crate::math::Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0),
        );
        let mut surface = Surface::from(plane);
        let at = Point2::new(3.0, 4.0);
        let before = surface.evaluate_point(&k, at).unwrap();

        // the trims' box is 11 long along v and every edge lies in [0, 10] x [0, 10], so the
        // new box is at least 11 past the trims' on every side
        let trims = Extent2d::from_bounds(0.0, 0.0, 10.0, 11.0);
        let held = hold_face_on_plane(&k, &brep, f, &mut surface, &trims)
            .unwrap()
            .unwrap();
        let room = Extent2d::from_bounds(-11.0, -11.0, 21.0, 22.0);
        assert!(room.is_contained_by(&held, 1e-9), "{held:?}");
        assert_eq!(surface.natural_uv_domain_with_nurb(&k).unwrap(), held);
        assert!(surface.evaluate_point(&k, at).unwrap().distance(before) < 1e-12);
        let past = surface.evaluate_point(&k, Point2::new(3.0, 11.0)).unwrap();
        assert!(
            past.distance(Point3::new(3.0, 11.0, 0.0)) < 1e-12,
            "{past:?}"
        );

        let mut cylinder = Surface::from(crate::surface::cone::p1::Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            90.0,
            10.0,
            false,
            false,
            true,
        ));
        let own = cylinder.natural_uv_domain_with_nurb(&k).unwrap();
        let mut outside = own;
        outside.expand_absolute(1.0);
        assert_eq!(
            hold_face_on_plane(&k, &brep, f, &mut cylinder, &outside),
            Ok(None)
        );
        assert_eq!(cylinder.natural_uv_domain_with_nurb(&k).unwrap(), own);
    }

    #[test]
    fn trim_domain_failure_is_generic_sm_err() {
        let original = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let extension = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let outside = Extent2d::from_bounds(-2.0, -2.0, 3.0, 3.0);
        assert_status(
            choose_extended_domain(
                &outside,
                &original,
                &extension,
                crate::math::EFF_ZERO,
                || Ok(()),
            ),
            SM_ERR,
        );
    }

    #[test]
    fn empty_extended_uses_p1_stitch_choice_and_releases_its_mark_on_error() {
        let mut original = source_brep();
        for create_solid in [false, true] {
            for previous in [false, true] {
                let mut kernel = Kernel::default();
                kernel.context.set_doing_boolean(previous);
                let mut exec = executive();
                exec.set_create_offset_solid(create_solid);
                assert_reaches_merge({
                    let mut notifications = NotificationFixture::new(&original);
                    exec.do_extended_offset(
                        &mut kernel,
                        Some(&mut original),
                        &mut notifications.context(),
                    )
                });
                assert_eq!(kernel.context.current_mark(MarkType::Mark), 3);
                assert!(!kernel.context.is_mark_locked(MarkType::Mark));
                assert_eq!(kernel.context.doing_boolean(), previous);
            }
        }
    }

    #[test]
    fn extended_scope_preserves_an_outer_mark_lock_and_releases_its_own() {
        let mut original = source_brep();
        let mut kernel = Kernel::default();
        let mut outer =
            MarkLock::new(std::slice::from_mut(&mut kernel.context), 0, ALL_MARKS).unwrap();
        assert_eq!(outer.mark_type(), MarkType::Mark);
        assert_reaches_merge({
            let mut notifications = NotificationFixture::new(&original);
            executive().do_extended_offset(
                &mut kernel,
                Some(&mut original),
                &mut notifications.context(),
            )
        });
        assert!(kernel.context.is_mark_locked(MarkType::Mark));
        assert!(!kernel.context.is_mark_locked(MarkType::Mark2));
        assert_eq!(kernel.context.current_mark(MarkType::Mark), 3);
        assert_eq!(kernel.context.current_mark(MarkType::Mark2), 3);
        outer
            .release(std::slice::from_mut(&mut kernel.context))
            .unwrap();
    }

    #[test]
    fn stale_mapped_edgeuse_is_not_silently_skipped_on_the_empty_extended_path() {
        let mut original = source_brep();
        for extended in [false, true] {
            let mut kernel = Kernel::default();
            let mut exec = executive();
            exec.set_extend_convex_edges(extended);
            let missing = EdgeuseId::from_index(9);
            exec.relate_edgeuses(missing, EdgeuseId::from_index(4));
            let result = {
                let mut notifications = NotificationFixture::new(&original);
                exec.do_extended_offset(
                    &mut kernel,
                    Some(&mut original),
                    &mut notifications.context(),
                )
            };
            assert!(matches!(
                result,
                Err(SolidError::NotFound { entity: EntityRef::Edgeuse(id), .. })
                    if id == missing
            ));
            assert!(exec.offset_brep().is_some());
            assert_eq!(kernel.context.current_mark(MarkType::Mark), 3);
            assert!(!kernel.context.is_mark_locked(MarkType::Mark));
        }
    }

    #[test]
    fn empty_extended_merge_reaches_remove_faces_even_without_candidate_faces() {
        let mut original = source_brep();
        let mut kernel = Kernel::default();
        let mut exec = executive();
        exec.set_merge_results(true);
        let result = {
            let mut notifications = NotificationFixture::new(&original);
            exec.do_extended_offset(
                &mut kernel,
                Some(&mut original),
                &mut notifications.context(),
            )
        };
        // the empty offset merges into an empty result
        assert!(result.unwrap().faces().is_empty());
        // RemoveFaces ran in RemoveExcessFaces on the merged result (cpp:1772),
        // releasing its nested mark; the pass before the piecewise merge is gone
        // (WR-341), so the counter is two below upstream's 5.
        assert_eq!(kernel.context.current_mark(MarkType::Mark2), 3);
        assert!(!kernel.context.is_mark_locked(MarkType::Mark2));
        assert_eq!(kernel.context.current_mark(MarkType::Mark), 3);
        assert!(!kernel.context.is_mark_locked(MarkType::Mark));
    }

    #[test]
    fn nonempty_shell_list_skips_remove_faces_but_not_piecewise_merge_shrink() {
        let mut original = source_brep();
        let mut kernel = Kernel::default();
        let mut exec = executive();
        exec.set_merge_results(true);
        exec.set_shell_faces(&[FaceId::from_index(0)]);
        let result = {
            let mut notifications = NotificationFixture::new(&original);
            exec.do_extended_offset(
                &mut kernel,
                Some(&mut original),
                &mut notifications.context(),
            )
        };
        assert!(result.unwrap().faces().is_empty());
        assert!(!kernel.context.is_mark_locked(MarkType::Mark));
    }

    #[test]
    fn static_offset_collapses_only_ordinary_statuses() {
        for error in [
            SolidError::null_pointer(OP_SOLID),
            SolidError::invalid_input(OP_SOLID, "bad topology"),
            SolidError::Upstream {
                operation: OP_SOLID,
                code: 1023,
                entity: None,
            },
        ] {
            assert_status(collapse_offset_status::<()>(Err(error)), SM_ERR);
        }
        assert_eq!(collapse_offset_status(Ok(17)), Ok(17));
        assert_dependency(
            collapse_offset_status::<()>(Err(SolidError::unported(
                "SmBrep::ShrinkGeometry",
                "topology.brep_p4",
            ))),
            "SmBrep::ShrinkGeometry",
            "topology.brep_p4",
        );

        let mut original = source_brep();
        let shell = original.add_shell().unwrap();
        original.add_face(shell).unwrap(); // native invalid/dereferenced faceuse
        let mut kernel = Kernel::default();
        assert_status(
            {
                let mut notifications = NotificationFixture::new(&original);
                offset_brep(
                    &mut kernel,
                    &mut original,
                    // a distance the input resolves, so the call reaches the status collapse
                    OffsetOptions {
                        distance: 0.25,
                        ..OffsetOptions::default()
                    },
                    &mut notifications.context(),
                )
            },
            SM_ERR,
        );
        assert!(!kernel.context.doing_boolean());
    }

    #[test]
    fn static_and_api_offset_flags_select_the_real_empty_extended_path() {
        let mut original = source_brep();
        for extended in [false, true] {
            let mut kernel = Kernel::default();
            let options = OffsetOptions {
                distance: -0.25,
                extend_convex_edges: extended,
                merge_results: false,
            };
            let result = {
                let mut notifications = NotificationFixture::new(&original);
                api_offset_brep_full(
                    &mut kernel,
                    Some(&mut original),
                    options,
                    &mut notifications.context(),
                )
            };
            if extended {
                assert_reaches_merge(result);
            } else {
                // The rounded empty offset now completes.
                assert!(result.unwrap().faces().is_empty());
            }
            assert!(!kernel.context.doing_boolean());
        }
    }

    #[test]
    fn shell_boolean_continuation_uses_the_production_dependency_not_self_deferral() {
        for distance in [-0.25, 0.25, -0.0, 0.0] {
            let original = source_brep();
            let key = original.key();
            let mut fixture = NotificationFixture::new(&original);
            let mut input = Some(original);
            let mut kernel = Kernel::default();
            let mut shell = Brep::new();
            shell.set_key(result_key(EntityRef::Brep(BrepId::from_index(0))).key);
            let mut lock = MarkLock::new(std::slice::from_mut(&mut kernel.context), 0, 1).unwrap();
            let mark = lock.mark_type();
            let before = kernel.context.current_mark(mark);
            assert_reaches_merge(shell_difference(
                &mut kernel,
                &mut input,
                shell,
                distance,
                1.0e-6,
                &mut fixture.context(),
            ));
            // (an inset keeps the original as the primary operand; an outset's original is
            // the other operand, which a late engine error may already have consumed)
            if distance < 0.0 {
                assert_eq!(input.as_ref().unwrap().key(), key);
            }
            assert!(fixture.records.contains_key(&key));
            assert!(kernel.context.is_mark_locked(mark));
            assert_eq!(kernel.context.current_mark(mark), before);
            lock.release(std::slice::from_mut(&mut kernel.context))
                .unwrap();
        }
    }

    #[test]
    fn latent_shell_auto_tolerance_reaches_the_real_bounding_box_dependency() {
        for distance in [-0.25, 0.25, -0.0, 0.0] {
            let original = source_brep();
            let original_key_value = original.key();
            let mut fixture = NotificationFixture::new(&original);
            let mut input = Some(original);
            let mut kernel = Kernel::default();
            let result = shell_difference(
                &mut kernel,
                &mut input,
                Brep::new(),
                distance,
                crate::math::EFF_ZERO * 0.5,
                &mut fixture.context(),
            );
            // ManifoldBoolean resets DoingBoolean only on success: its SER exits leave it
            // set (SmMerge.cpp:2551, 3114, 4148)
            assert_eq!(kernel.context.doing_boolean(), result.is_err());
            assert_reaches_merge(result);
            if distance < 0.0 {
                assert_eq!(input.as_ref().unwrap().key(), original_key_value);
            }
            assert!(fixture.records.contains_key(&original_key_value));
        }
    }

    #[test]
    fn latent_shell_boolean_orders_operands_and_reports_real_consumption_on_every_exit() {
        use crate::boolean::merge::p4::{ManifoldIntersector, MergeEntity};
        for distance in [-0.25, 0.25, -0.0, 0.0] {
            for exit in [0, 1, 2] {
                // success, early error, post-consumption error
                let original = source_brep();
                let original_key_value = original.key();
                let mut fixture = NotificationFixture::new(&original);
                let mut input = Some(original);
                let mut shell = Brep::new();
                let shell_key = result_key(EntityRef::Brep(BrepId::from_index(0))).key;
                shell.set_key(shell_key);
                let mut kernel = Kernel::default();
                kernel.context.set_doing_boolean(true);
                let mut lock =
                    MarkLock::new(std::slice::from_mut(&mut kernel.context), 0, 1).unwrap();
                let mark = lock.mark_type();
                let before = kernel.context.current_mark(mark);
                let result = shell_difference_with(
                    &mut kernel,
                    &mut input,
                    shell,
                    distance,
                    3.125e-7,
                    &mut fixture.context(),
                    |adapter, kernels, primary, other, _| {
                        let inset = distance < 0.0;
                        assert_eq!(
                            primary.as_ref().unwrap().key(),
                            if inset { original_key_value } else { shell_key }
                        );
                        assert_eq!(
                            other.as_ref().unwrap().key(),
                            if inset { shell_key } else { original_key_value }
                        );
                        let vertex = EntityRef::Vertex(VertexId::from_index(0));
                        assert_eq!(
                            adapter.object_key(false, MergeEntity::Vertex(VertexId::from_index(0))),
                            (if inset { original_key } else { result_key })(vertex).key
                        );
                        assert_eq!(
                            adapter.intersection_tolerances(),
                            (3.125e-7, 20.0 * PI / 180.0)
                        );
                        assert_eq!(
                            adapter.merge.options,
                            crate::boolean::merge::p1::MergeOptions::default()
                        );
                        assert!(kernels.other.is_none());
                        assert!(kernels.primary.context.doing_boolean());
                        assert!(kernels.primary.context.is_mark_locked(mark));
                        assert_eq!(kernels.primary.context.current_mark(mark), before);
                        if exit == 1 {
                            return Err(SolidError::sm_err("test::early"));
                        }
                        *other = None;
                        if exit == 2 {
                            return Err(SolidError::unported(
                                "SmBrep::DeleteStaleCaches",
                                "topology.brep_p2",
                            ));
                        }
                        Ok(true)
                    },
                );
                if exit == 0 {
                    assert_eq!(
                        result.unwrap().key(),
                        if distance < 0.0 {
                            original_key_value
                        } else {
                            shell_key
                        }
                    );
                    assert!(input.is_none());
                } else {
                    assert!(result.is_err());
                    assert_eq!(input.is_some(), exit == 1 || distance < 0.0);
                }
                assert!(fixture.records.contains_key(&original_key_value));
                assert!(fixture.records.contains_key(&shell_key));
                assert!(kernel.context.doing_boolean());
                assert!(kernel.context.is_mark_locked(mark));
                lock.release(std::slice::from_mut(&mut kernel.context))
                    .unwrap();
            }
        }
    }

    #[test]
    fn latent_shell_boolean_routes_region_attributes_and_real_callbacks_after_operand_swap() {
        use crate::boolean::merge::p4::{ManifoldIntersector, MergeEntity};
        use crate::geom::attribute::{ids, Attribute, Behavior};
        for distance in [-0.25, 0.25, -0.0, 0.0] {
            let mut original = source_brep();
            let region = original
                .add_region_record(Region {
                    in_brep: true,
                    ..Region::default()
                })
                .unwrap();
            original.region_mut(region).unwrap().set_is_void(0);
            let mut shell = Brep::new();
            shell.set_key(result_key(EntityRef::Brep(BrepId::from_index(0))).key);
            assert_eq!(
                shell
                    .add_region_record(Region {
                        in_brep: true,
                        ..Region::default()
                    })
                    .unwrap(),
                region
            );
            shell.region_mut(region).unwrap().set_is_void(0);
            let mut fixture = NotificationFixture::new(&original);
            fixture
                .records
                .insert(result_key(EntityRef::Region(region)).key, Topology::new());
            let inset = distance < 0.0;
            let primary_key =
                (if inset { original_key } else { result_key })(EntityRef::Region(region)).key;
            let other_key =
                (if inset { result_key } else { original_key })(EntityRef::Region(region)).key;
            let merge = fixture
                .attributes
                .insert(Attribute::merge_region(primary_key, 0, other_key, 0))
                .unwrap();
            fixture
                .attributes
                .add_attribute(primary_key, merge)
                .unwrap();
            let color = fixture
                .attributes
                .insert(Attribute::color(81, Vec3::Y, Behavior::Copy))
                .unwrap();
            fixture
                .attributes
                .add_attribute(primary_key, color)
                .unwrap();
            let mut kernel = Kernel::default();
            kernel
                .context
                .set_user_notify_callback(Some(Box::new(NotificationLog::default())));
            let mut input = Some(original);
            assert_status(
                shell_difference_with(
                    &mut kernel,
                    &mut input,
                    shell,
                    distance,
                    1.0e-6,
                    &mut fixture.context(),
                    |adapter, kernels, primary, other, attributes| {
                        assert_eq!(
                            adapter.object_key(false, MergeEntity::Region(region)),
                            primary_key
                        );
                        adapter.propagate_regions(
                            kernels,
                            primary.as_ref().unwrap(),
                            other.as_ref().unwrap(),
                            attributes,
                            BooleanOperation::Difference,
                        )?;
                        Err(SolidError::sm_err("test::after-notify"))
                    },
                ),
                SM_ERR,
            );
            let log = kernel
                .context
                .user_notify_callback()
                .unwrap()
                .as_any()
                .unwrap()
                .downcast_ref::<NotificationLog>()
                .unwrap();
            let notice = log
                .0
                .iter()
                .find(|notice| notice.0 == NotifyOperation::RegPropagation)
                .unwrap();
            assert_eq!(notice.1.key, primary_key);
            assert_eq!(notice.2, Some(boolean_source_lists(!inset, region)[0]));
            assert!(fixture
                .attributes
                .find_attribute(primary_key, ids::OTHER_REGION_ID)
                .is_none());
            assert!(fixture.attributes.find_attribute(primary_key, 81).is_some());
            assert!(fixture.records.contains_key(&other_key));
            assert!(input.is_some());
        }
    }

    #[test]
    fn shell_manifold_query_precedes_strict_distance_guard_and_retains_input() {
        for distance in [0.0, -0.0, 1.0e-30, -1.0e-30, 0.25, -0.25] {
            let mut original = source_brep();
            original.set_tolerance(1.0e-5);
            let mut kernel = Kernel::default();
            let outcome = {
                let mut notifications = NotificationFixture::new(&original);
                OffsetExecutive::shell_brep(
                    &mut kernel,
                    original,
                    ShellOptions {
                        offset: OffsetOptions {
                            distance,
                            extend_convex_edges: true,
                            merge_results: true,
                        },
                        create_offset_solid: true,
                        merge_sheet_side_walls: false,
                    },
                    &[],
                    &mut notifications.context(),
                )
            };
            if distance.abs() < 2.0e-5 {
                assert!(!outcome.input_ownership_transferred());
                assert_status(outcome.result, 1007);
                assert_eq!(kernel.context.current_mark(MarkType::Mark), 1);
                let retained = outcome.retained_input.as_ref().unwrap();
                assert_eq!(retained.tolerance(), 1.0e-5);
                assert_eq!(retained.key(), source_brep().key());
                assert!(retained.faces().is_empty());
                assert!(retained.edges().is_empty());
                assert!(retained.vertices().is_empty());
                assert!(retained.regions().is_empty());
            } else {
                // the empty offset merges; a solid shell of a non-manifold input
                // merges the (empty) input in, consuming it, and stitches
                assert!(outcome.input_ownership_transferred());
                let shell = outcome.result.unwrap();
                assert!(shell.faces().is_empty());
                assert_eq!(kernel.context.current_mark(MarkType::Mark), 3);
            }
            assert!(!kernel.context.is_mark_locked(MarkType::Mark));
            assert!(!kernel.context.doing_boolean());
        }
    }

    #[test]
    fn shell_distance_boundary_is_strict_without_extra_finite_checks() {
        let tolerance: f64 = 0.125;
        let boundary = 2.0 * tolerance;
        assert_status(check_shell_radius(0.0, tolerance), 1007);
        assert_status(check_shell_radius(-0.0, tolerance), 1007);
        assert_status(
            check_shell_radius(f64::from_bits(boundary.to_bits() - 1), tolerance),
            1007,
        );
        assert_eq!(check_shell_radius(boundary, tolerance), Ok(()));
        assert_eq!(
            check_shell_radius(f64::from_bits(boundary.to_bits() + 1), tolerance),
            Ok(())
        );
        assert_eq!(check_shell_radius(f64::INFINITY, tolerance), Ok(()));
        assert_eq!(check_shell_radius(f64::NAN, tolerance), Ok(()));
        assert_eq!(check_shell_radius(0.0, 0.0), Ok(()));
        assert_eq!(check_shell_radius(0.0, -1.0), Ok(()));
    }

    #[test]
    fn shell_api_rejects_null_foreign_and_out_of_range_selection_before_copy() {
        let (original, face) = one_face(true);
        let mut kernel = Kernel::default();
        let good = Some((BrepId::from_index(7), face));
        for faces in [
            vec![None],
            vec![good, None],
            vec![Some((BrepId::from_index(8), face))],
            vec![good, Some((BrepId::from_index(8), face))],
            vec![Some((BrepId::from_index(7), FaceId::from_index(99)))],
        ] {
            assert_status(
                {
                    let mut notifications = NotificationFixture::new(&original);
                    api_shell_brep_full(
                        &mut kernel,
                        Some(source(&original, 7)),
                        ShellOptions::default(),
                        &faces,
                        &COPY_IDS,
                        &mut notifications.context(),
                    )
                },
                1007,
            );
        }
        assert!(original.face(face).unwrap().surface.is_some());
        assert_eq!(original.faces().len(), 1);
        assert_eq!(kernel.context.current_mark(MarkType::Mark), 1);
    }

    #[test]
    fn foreign_face_zero_cannot_alias_source_face_zero() {
        let (original, original_face) = one_face(true);
        let (foreign, foreign_face) = one_face(true);
        assert_eq!(original_face, foreign_face);
        assert_eq!(original_face.index(), 0);
        let mut kernel = Kernel::default();
        assert_status(
            {
                let mut notifications = NotificationFixture::new(&original);
                api_shell_brep_full(
                    &mut kernel,
                    Some(source(&original, 7)),
                    ShellOptions::default(),
                    &[Some((source(&foreign, 8).handle, foreign_face))],
                    &COPY_IDS,
                    &mut notifications.context(),
                )
            },
            1007,
        );
        assert_copied(&{
            let mut notifications = NotificationFixture::new(&original);
            api_shell_brep_full(
                &mut kernel,
                Some(source(&original, 7)),
                ShellOptions::default(),
                &[Some((BrepId::from_index(7), original_face))],
                &COPY_IDS,
                &mut notifications.context(),
            )
        });
    }

    #[test]
    fn api_validates_every_selection_and_keeps_duplicates_before_actual_copy() {
        let (original, face) = one_face(true);
        let good = Some((BrepId::from_index(3), face));
        assert_eq!(
            validate_shell_faces(source(&original, 3), &[good, good]),
            Ok(())
        );
        let mut kernel = Kernel::default();
        for distance in [0.0, -0.0, -0.5, 0.5] {
            assert_copied(&{
                let mut notifications = NotificationFixture::new(&original);
                api_shell_brep_full(
                    &mut kernel,
                    Some(source(&original, 3)),
                    ShellOptions {
                        offset: OffsetOptions {
                            distance,
                            extend_convex_edges: true,
                            merge_results: true,
                        },
                        create_offset_solid: true,
                        merge_sheet_side_walls: false,
                    },
                    &[good, good],
                    &COPY_IDS,
                    &mut notifications.context(),
                )
            });
        }
        // An empty list still copies; it does not jump to IsManifoldSolid or the
        // shell distance check. No source arena or geometry is changed.
        assert_copied(&{
            let mut notifications = NotificationFixture::new(&original);
            api_shell_brep_full(
                &mut kernel,
                Some(source(&original, 3)),
                ShellOptions::default(),
                &[],
                &COPY_IDS,
                &mut notifications.context(),
            )
        });
        assert_eq!(original.faces().len(), 1);
        assert_eq!(
            original.face(face).unwrap().uv_domain,
            Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0)
        );
    }

    #[test]
    fn malformed_face_error_restores_context_and_retains_allocated_temporary() {
        let mut original = source_brep();
        let shell = original.add_shell().unwrap();
        let face = original.add_face(shell).unwrap();
        original.face_mut(face).unwrap().faceuse = Some(FaceuseId::from_index(99));
        for previous in [false, true] {
            let mut kernel = Kernel::default();
            kernel.context.set_doing_boolean(previous);
            let mut exec = executive();
            let result = {
                let mut notifications = NotificationFixture::new(&original);
                exec.do_solid_offset(
                    &mut kernel,
                    Some(&mut original),
                    SolidOffsetOptions::default(),
                    &mut notifications.context(),
                )
            };
            assert!(matches!(
                result,
                Err(SolidError::NotFound {
                    entity: EntityRef::Faceuse(id),
                    ..
                }) if id == FaceuseId::from_index(99)
            ));
            assert_eq!(kernel.context.doing_boolean(), previous);
            assert_eq!(exec.offset_brep().unwrap().tolerance(), 1.0e-6);
        }
    }

    /// A sheet of two squares side by side, stitched along their shared edge (`x = 10`).
    fn two_square_sheet(k: &mut Kernel) -> Brep {
        use crate::primitive::api_primitives::create_plane;
        let mut sheet = create_plane(k, Vec3::new(0.0, 0.0, 0.0), 10.0, 10.0).unwrap();
        let other = create_plane(k, Vec3::new(10.0, 0.0, 0.0), 10.0, 10.0).unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut env = crate::topology::edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &result_key,
        };
        bp3::merge_brep(k, &mut env, &mut sheet, &other, &copy_key, None, None, true).unwrap();
        crate::topology::brep::p4::stitch_faces(k, &mut sheet, 1.0e-5, None, false).unwrap();
        sheet.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
        sheet
    }

    /// #42739: the tag naming a revolved face's sources is carried to both faces a split of the
    /// face leaves (as the merge splits a face, [`AttributeStore::split`]), read back from each
    /// with the sources it names, and removed from every face.
    #[test]
    fn issue_42739_the_revolved_source_tag_follows_a_split_face_and_is_cleared() {
        use super::super::p1::{
            clear_revolved_sources, read_revolved_sources, tag_revolved_sources,
        };
        use crate::geom::attribute::ids;
        let mut kernel = Kernel::default();
        let sheet = two_square_sheet(&mut kernel);
        let (a, b) = (sheet.face_list()[0], sheet.face_list()[1]);
        let source = (a, FaceuseId::from_index(0));
        let revolved = vec![(a, vec![source])];
        let mut fixture = NotificationFixture::new(&sheet);
        let mut n = fixture.context();
        tag_revolved_sources(&sheet, &revolved, &mut n).unwrap();
        assert_eq!(
            read_revolved_sources(&sheet, &revolved, &n),
            vec![(a, vec![source])]
        );
        let key = |f: FaceId| result_key(EntityRef::Face(f)).key;
        let tag = n
            .attributes
            .find_attribute(key(a), ids::OFFSET_REVOLVED_SOURCE)
            .unwrap();
        n.attributes.split(tag, key(a), key(a), key(b)).unwrap();
        assert_eq!(
            read_revolved_sources(&sheet, &revolved, &n),
            vec![(a, vec![source]), (b, vec![source])]
        );
        clear_revolved_sources(n.attributes).unwrap();
        assert!(read_revolved_sources(&sheet, &revolved, &n).is_empty());
        for f in [a, b] {
            assert!(n
                .attributes
                .find_attribute(key(f), ids::OFFSET_REVOLVED_SOURCE)
                .is_none());
        }
    }

    /// #42739: a merge that fails after copying the tag onto a face it made, a face of no B-rep
    /// it returns, leaves no tag for the next merge of the same store: the tag is removed from the
    /// whole store on every path out of the merge. Else the next merge's face of that id would
    /// read the stale index against the next merge's sources.
    #[test]
    fn issue_42739_a_failed_merge_leaves_no_revolved_source_tag_for_the_next() {
        use super::super::p1::{
            clear_revolved_sources, read_revolved_sources, tag_revolved_sources,
        };
        use crate::geom::attribute::ids;
        let mut kernel = Kernel::default();
        let sheet = two_square_sheet(&mut kernel);
        let (a, b) = (sheet.face_list()[0], sheet.face_list()[1]);
        let made = FaceId::from_index(99);
        assert!(!sheet.face_list().contains(&made));
        let key = |f: FaceId| result_key(EntityRef::Face(f)).key;
        let mut fixture = NotificationFixture::new(&sheet);
        let mut n = fixture.context();
        // the first merge: a's offset tagged, the tag copied onto a face the merge made, and
        // the merge fails, handing back no result
        let first = vec![(a, vec![(a, FaceuseId::from_index(0))])];
        tag_revolved_sources(&sheet, &first, &mut n).unwrap();
        let tag = n
            .attributes
            .find_attribute(key(a), ids::OFFSET_REVOLVED_SOURCE)
            .unwrap();
        n.attributes.copy(tag, key(a), key(made)).unwrap();
        clear_revolved_sources(n.attributes).unwrap();
        for k in n.attributes.attributed_objects() {
            assert!(n
                .attributes
                .find_attribute(k, ids::OFFSET_REVOLVED_SOURCE)
                .is_none());
        }
        // the next merge, of an offset without that face: index 0 now names b's source
        let next = vec![(b, vec![(b, FaceuseId::from_index(1))])];
        tag_revolved_sources(&sheet, &next, &mut n).unwrap();
        assert!(n
            .attributes
            .find_attribute(key(made), ids::OFFSET_REVOLVED_SOURCE)
            .is_none());
        assert_eq!(
            read_revolved_sources(&sheet, &next, &n),
            vec![(b, vec![(b, FaceuseId::from_index(1))])]
        );
    }

    /// tangency-labs/solidcore#978: thickening a sheet makes one side wall per lamina
    /// edge, so where two consecutive boundary edges lie on one line their walls are two
    /// faces on one plane. With the opt-in they come back as one face: two squares side
    /// by side thickened 1 give 8 faces (2 sheet, 2 offset, 4 walls) instead of 10; the
    /// sheet's own split stays.
    #[test]
    fn issue_978_thickened_sheet_coplanar_walls_are_one_face() {
        let thicken = |merge: bool| -> Brep {
            let mut kernel = Kernel::default();
            let sheet = two_square_sheet(&mut kernel);
            assert_eq!(sheet.face_list().len(), 2);
            let mut notifications = NotificationFixture::new(&sheet);
            let outcome = OffsetExecutive::shell_brep(
                &mut kernel,
                sheet,
                ShellOptions {
                    offset: OffsetOptions {
                        distance: 1.0,
                        extend_convex_edges: true,
                        merge_results: true,
                    },
                    create_offset_solid: true,
                    merge_sheet_side_walls: merge,
                },
                &[],
                &mut notifications.context(),
            );
            outcome.result.unwrap()
        };
        let plain = thicken(false);
        let merged = thicken(true);
        assert_eq!(plain.face_list().len(), 10);
        assert_eq!(merged.face_list().len(), 8);
        // no planar wall is left on a non-plane surface after the merge
        let planes = merged
            .face_list()
            .iter()
            .filter(|&&f| {
                merged
                    .face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .is_some_and(|s| s.is_kind_of(Plane::TYPE).unwrap())
            })
            .count();
        assert!(planes >= 4, "{planes}");
    }

    /// A 30 x 20 x 6 plate with an r = 1.5 through hole whose wall is 1 from the front
    /// side (y = 0): shelled 1.5 inward, the hole's offset crosses the front's.
    fn plate_with_hole_near_side(k: &mut Kernel) -> Brep {
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let plate = create_box(k, Vec3::new(0.0, 0.0, 0.0), 30.0, 20.0, 6.0).unwrap();
        let hole = create_cylinder(k, Vec3::new(15.0, 2.5, -1.0), 1.5, 8.0).unwrap();
        let mut part = crate::boolean::api_brep::boolean_difference(k, plate, hole).unwrap();
        part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
        part
    }

    /// tangency-labs/solidcore#977: for a closed shell (no open face) `RemoveExcessFaces`
    /// ran before the merge, while the offset faces were untrimmed, and took faces that
    /// bound the offset (each with an edge inside the excess); the merged offset then
    /// enclosed no region. The excess is now found after the merge only, and the closed
    /// shell of a plate whose hole offset crosses a side is a solid. (The hole's offset
    /// crosses the side's, so the run also resolves the offset faces' crossing loops,
    /// #854, as the fork did before this fix.)
    #[test]
    fn issue_977_closed_shell_excess_faces_after_merge() {
        let shell = || -> Result<Brep> {
            let mut kernel = Kernel::default();
            let part = plate_with_hole_near_side(&mut kernel);
            let mut notifications = NotificationFixture::new(&part);
            OffsetExecutive::shell_brep(
                &mut kernel,
                part,
                ShellOptions {
                    offset: OffsetOptions {
                        distance: -1.5,
                        extend_convex_edges: true,
                        merge_results: true,
                    },
                    create_offset_solid: false,
                    merge_sheet_side_walls: false,
                },
                &[],
                &mut notifications.context(),
            )
            .result
        };
        let fixed = shell().unwrap();
        assert!(brep_is_manifold_solid(&fixed).unwrap());
    }

    /// A frustum (r 20 at z = 0 to r 30 at z = 60, drafted about 9.46 degrees) built as
    /// the union of two half cones, so its side is two faces, and its top face(s).
    fn two_half_frustum(k: &mut Kernel) -> (Brep, Vec<FaceId>) {
        use crate::primitive::api_primitives::create_partial_cone;
        let origin = Vec3::new(0.0, 0.0, 0.0);
        let a = create_partial_cone(k, origin, 20.0, 30.0, 60.0, 0.0, 180.0).unwrap();
        let b = create_partial_cone(k, origin, 20.0, 30.0, 60.0, 180.0, 360.0).unwrap();
        let mut part = crate::boolean::api_brep::boolean_union(k, a, b).unwrap();
        part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
        let top = planar_faces_at_z(k, &part, 60.0);
        (part, top)
    }

    /// The plane faces of `part` lying at height `z`.
    fn planar_faces_at_z(k: &Kernel, part: &Brep, z: f64) -> Vec<FaceId> {
        part.face_list()
            .iter()
            .copied()
            .filter(|&f| {
                let face = part.face(f).unwrap();
                let s = face.surface.as_ref().unwrap();
                s.is_kind_of(Plane::TYPE).unwrap()
                    && (s.evaluate_point(k, face.uv_domain.mid()).unwrap().z - z).abs() < 1e-6
            })
            .collect()
    }

    /// tangency-labs/solidcore#469: with extended convex edges each edge's two offset
    /// faces are mated along it (`EdgeuseOffset`), but `PiecewiseMerge`'s `sNoSSI` lists
    /// only cap-face and tangent pairs, so the merge intersects them again; on a frustum
    /// built as two half faces, shelled 2 inward open at the top, the plane/offset-cone
    /// curve stops short of the inner seam and splits the rim. The mated pairs are related
    /// too: 7 faces, 12 edges and 8 vertices.
    #[test]
    fn issue_469_extended_offset_mated_edges_not_intersected_again() {
        let mut kernel = Kernel::default();
        let (part, top) = two_half_frustum(&mut kernel);
        assert!(!top.is_empty());
        let mut notifications = NotificationFixture::new(&part);
        let shell = OffsetExecutive::shell_brep(
            &mut kernel,
            part,
            ShellOptions {
                offset: OffsetOptions {
                    distance: -2.0,
                    extend_convex_edges: true,
                    merge_results: true,
                },
                create_offset_solid: false,
                merge_sheet_side_walls: false,
            },
            &top,
            &mut notifications.context(),
        )
        .result
        .unwrap();
        assert!(brep_is_manifold_solid(&shell).unwrap());
        assert_eq!(
            (
                shell.face_list().len(),
                shell.edge_list().len(),
                shell.vertex_list().len()
            ),
            (7, 12, 8)
        );
    }

    /// tangency-labs/solidcore#403 (WR-463): a sphere r10 cut by a box to a hemisphere has
    /// a rim of two arcs (270 and 90 degrees) of one circle. Shelled 2 inward open at the
    /// flat face, the offset of that circle is trimmed to the interval between two points
    /// for both arcs, so the flat face gets the long arc twice and the cavity is no solid.
    /// Each arc takes the part of the circle it runs along: a solid of volume
    /// 2/3 pi (10^3 - 8^3).
    #[test]
    fn issue_403_hemisphere_rim_arcs_keep_their_own_trim() {
        use crate::primitive::api_primitives::{create_box, create_sphere};
        let shell = || -> Result<(bool, f64)> {
            let mut kernel = Kernel::default();
            let ball = create_sphere(&mut kernel, Vec3::new(0.0, 0.0, 0.0), 10.0).unwrap();
            let upper =
                create_box(&mut kernel, Vec3::new(-20.0, -20.0, 0.0), 40.0, 40.0, 20.0).unwrap();
            let mut part =
                crate::boolean::api_brep::boolean_intersection(&mut kernel, ball, upper).unwrap();
            part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
            let flat = planar_faces_at_z(&kernel, &part, 0.0);
            assert_eq!(flat.len(), 1);
            let mut notifications = NotificationFixture::new(&part);
            OffsetExecutive::shell_brep(
                &mut kernel,
                part,
                ShellOptions {
                    offset: OffsetOptions {
                        distance: -2.0,
                        extend_convex_edges: true,
                        merge_results: true,
                    },
                    create_offset_solid: false,
                    merge_sheet_side_walls: false,
                },
                &flat,
                &mut notifications.context(),
            )
            .result
            .map(|mut shell| {
                let store = AttributeStore::default();
                let key_of = |_| ObjectKey(0);
                let attributes = crate::mass::integrator::properties::PropertyAttributes {
                    store: &store,
                    key_of: &key_of,
                };
                let volume = crate::mass::integrator::properties::brep_volume(
                    &kernel,
                    &mut shell,
                    1e-6,
                    &attributes,
                )
                .unwrap();
                (brep_is_manifold_solid(&shell).unwrap(), volume)
            })
        };
        let (solid, volume) = shell().unwrap();
        let expected = 2.0 / 3.0 * PI * (1000.0 - 512.0);
        assert!(
            solid && (volume - expected).abs() < 1e-6 * expected,
            "{volume}"
        );
    }

    /// A 40 x 40 x 10 plate with a 4 mm through hole at (4.5, 20), 0.5 from the side
    /// x = 0, and its top face.
    fn plate_with_hole_by_side(k: &mut Kernel) -> (Brep, Vec<FaceId>) {
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        let plate = create_box(k, Vec3::new(0.0, 0.0, 0.0), 40.0, 40.0, 10.0).unwrap();
        let hole = create_cylinder(k, Vec3::new(4.5, 20.0, -1.0), 2.0, 12.0).unwrap();
        let mut part = crate::boolean::api_brep::boolean_difference(k, plate, hole).unwrap();
        part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
        let top = planar_faces_at_z(k, &part, 10.0);
        (part, top)
    }

    /// tangency-labs/solidcore#854: an offset face's loops are each trimmed only where
    /// their own edges meet, so shelling this plate 1.5 inward open at the top grows
    /// the hole's offset (r 3.5) past the offset side x = 1.5, and the offset floor's
    /// loops cross; the merge cannot use it. With the opt-in the floor is rebuilt from
    /// the stretches of its loops that bound it, and the shell is a solid of the closed
    /// form's volume (the fork's C++ gives 4554.583397 against 4554.583419).
    #[test]
    fn issue_854_offset_face_crossing_loops_resolved() {
        let mut kernel = Kernel::default();
        let (part, top) = plate_with_hole_by_side(&mut kernel);
        assert_eq!(top.len(), 1);
        let mut notifications = NotificationFixture::new(&part);
        let mut shell = OffsetExecutive::shell_brep(
            &mut kernel,
            part,
            ShellOptions {
                offset: OffsetOptions {
                    distance: -1.5,
                    extend_convex_edges: true,
                    merge_results: true,
                },
                create_offset_solid: false,
                merge_sheet_side_walls: false,
            },
            &top,
            &mut notifications.context(),
        )
        .result
        .unwrap();
        assert!(brep_is_manifold_solid(&shell).unwrap());
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let attributes = crate::mass::integrator::properties::PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let volume = crate::mass::integrator::properties::brep_volume(
            &kernel,
            &mut shell,
            1e-6,
            &attributes,
        )
        .unwrap();
        assert!(
            (volume - 4554.583419).abs() < 1e-6 * 4554.583419,
            "volume {volume}"
        );
    }

    /// A 30 x 20 x 10 block whose four vertical edges are rounded `r` (the plan outline
    /// swept up 10: lines and quarter arcs).
    fn block_with_vertical_rounds(k: &mut Kernel, r: f64) -> Brep {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::{create_arc, create_line_segment};
        let line = |ax: f64, ay: f64, bx: f64, by: f64| {
            Curve::from(
                create_line_segment(Vec3::new(ax, ay, 0.0), Vec3::new(bx, by, 0.0)).unwrap(),
            )
        };
        let arc = |cx: f64, cy: f64, from: f64| {
            Curve::from(create_arc(Vec3::new(cx, cy, 0.0), r, from, from + 90.0).unwrap())
        };
        let curves = [
            line(r, 0.0, 30.0 - r, 0.0),
            arc(30.0 - r, r, 270.0),
            line(30.0, r, 30.0, 20.0 - r),
            arc(30.0 - r, 20.0 - r, 0.0),
            line(30.0 - r, 20.0, r, 20.0),
            arc(r, 20.0 - r, 90.0),
            line(0.0, 20.0 - r, 0.0, r),
            arc(r, r, 180.0),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut part = crate::sweep::api_brep::create_linear_sweep(
            k,
            &refs,
            Vec3::new(0.0, 0.0, 1.0),
            10.0,
            true,
        )
        .unwrap();
        part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
        part
    }

    /// tangency-labs/solidcore#397: the inward offset of a convex round thinner than the
    /// wall is degenerate, so the face gets no offset surface and `DoExtendedOffset`
    /// failed (1001). Now such a face collapses: the faces beside it are mated
    /// across it at a sharp edge, and the block with r1 vertical rounds shelled closed 2
    /// inward is a solid whose cavity is the block shrunk by the wall: volume
    /// 6000 - 40 (1 - pi/4) - 26 x 16 x 6.
    #[test]
    #[ignore = "the swept rounds are SurfOfExtrusion faces whose offsets reach the unported \
                SmOffsetSurface::CalculateBoundingBox (surface.surface_cache_p1); needs a \
                fixture with analytic cylinder rounds"]
    fn issue_397_inset_rounds_thinner_than_wall_collapse() {
        let mut kernel = Kernel::default();
        let part = block_with_vertical_rounds(&mut kernel, 1.0);
        let mut notifications = NotificationFixture::new(&part);
        let mut shell = OffsetExecutive::shell_brep(
            &mut kernel,
            part,
            ShellOptions {
                offset: OffsetOptions {
                    distance: -2.0,
                    extend_convex_edges: true,
                    merge_results: true,
                },
                create_offset_solid: false,
                merge_sheet_side_walls: false,
            },
            &[],
            &mut notifications.context(),
        )
        .result
        .unwrap();
        assert!(brep_is_manifold_solid(&shell).unwrap());
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let attributes = crate::mass::integrator::properties::PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let volume = crate::mass::integrator::properties::brep_volume(
            &kernel,
            &mut shell,
            1e-6,
            &attributes,
        )
        .unwrap();
        let expected = 6000.0 - 40.0 * (1.0 - PI / 4.0) - 26.0 * 16.0 * 6.0;
        assert!(
            (volume - expected).abs() < 1e-6 * expected,
            "volume {volume}"
        );
    }

    fn round_upright_edge(k: &mut Kernel, b: &mut Brep, at: Vec3, radius: f64) {
        use crate::blend::fillet_executive::api::fillet_edges;
        use crate::topology::edge;
        let edges: Vec<_> = bp1::edges(b, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let curve = edge::curve(b, e).unwrap().unwrap();
                let interval = edge::interval(b, e).unwrap();
                curve
                    .evaluate_point(k, interval.mid())
                    .unwrap()
                    .distance(at)
                    < 1e-9
            })
            .collect();
        assert_eq!(edges.len(), 1, "the upright edge at {at:?}");
        fillet_edges(k, b, &edges, radius, 1, 1, 1.0).unwrap();
    }

    fn assert_sharp_offset(
        k: &mut Kernel,
        b: &mut Brep,
        expected: f64,
        counts: (usize, usize, usize),
    ) {
        assert!(brep_is_manifold_solid(b).unwrap());
        for level in [CheckLevel::Level0, CheckLevel::Level1, CheckLevel::Level2] {
            let checked = check_brep(k, b, level).unwrap();
            assert!(checked.is_valid(), "{level:?}: {:?}", checked.lines());
        }
        assert_eq!(
            (
                bp1::faces(b, None).unwrap().len(),
                bp1::edges(b, None).unwrap().len(),
                bp1::vertices(b, None).unwrap().len(),
            ),
            counts,
            "no zero-width round or end edge remains"
        );
        let store = AttributeStore::default();
        let attributes = crate::mass::integrator::properties::PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let volume =
            crate::mass::integrator::properties::brep_volume(k, b, 1e-9, &attributes).unwrap();
        assert!(
            (volume - expected).abs() <= 1e-9 * expected,
            "volume {volume}, expected {expected}"
        );
    }

    /// #42250: outward by d, the 60 x 60 x 30 L loses its r3 inside round at d = 3.
    /// Its sharp section is (60 + 2d)^2 - 35^2: the notch's sides move with the outer
    /// sides, keeping its width 35. Before collapse the round adds (1 - pi/4)(3 - d)^2
    /// to that section. The height is 30 + 2d. At and past collapse it is an ordinary
    /// six-sided prism: 8 faces, 18 edges, 12 vertices, including exactly at d = 3.
    #[test]
    fn outset_consumes_inside_round_at_and_past_its_radius() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let block = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 60.0, 60.0, 30.0).unwrap();
        let notch = create_box(&mut k, Vec3::new(25.0, 25.0, -1.0), 40.0, 40.0, 32.0).unwrap();
        let mut part = crate::boolean::api_brep::boolean_difference(&mut k, block, notch).unwrap();
        round_upright_edge(&mut k, &mut part, Vec3::new(25.0, 25.0, 15.0), 3.0);
        for d in [2.0_f64, 2.99, 3.0, 3.0001, 4.0] {
            let mut source = part.clone_standing_for_self_keeping_definitions().unwrap();
            let mut result = offset_brep_simple(
                &mut k,
                &mut source,
                OffsetOptions {
                    distance: d,
                    extend_convex_edges: true,
                    merge_results: true,
                },
            )
            .unwrap_or_else(|e| panic!("d {d}: {e}"));
            let side = 60.0 + 2.0 * d;
            let radius = (3.0 - d).max(0.0);
            let expected =
                (side * side - 35.0 * 35.0 + (1.0 - PI / 4.0) * radius * radius) * (30.0 + 2.0 * d);
            let counts = if d < 3.0 { (9, 21, 14) } else { (8, 18, 12) };
            assert_sharp_offset(&mut k, &mut result, expected, counts);
        }
    }

    /// The existing inward case: a 30 x 20 x 20 box, one upright edge rounded r2.
    /// Until d = 2 its inset loses a square less a quadrant, (1 - pi/4)(2 - d)^2,
    /// over height 20 - 2d. At d >= 2 the round is gone: (30 - 2d)(20 - 2d)^2,
    /// hence 24 x 14 x 14 = 4704 at d = 3, with exactly a box's topology.
    #[test]
    fn inset_consumes_outside_round_without_changing_its_result() {
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut part = crate::primitive::api_primitives::create_box(
            &mut k,
            Vec3::new(0.0, 0.0, 0.0),
            30.0,
            20.0,
            20.0,
        )
        .unwrap();
        round_upright_edge(&mut k, &mut part, Vec3::new(0.0, 0.0, 10.0), 2.0);
        for d in [1.0_f64, 2.0, 3.0] {
            let mut source = part.clone_standing_for_self_keeping_definitions().unwrap();
            let mut result = offset_brep_simple(
                &mut k,
                &mut source,
                OffsetOptions {
                    distance: -d,
                    extend_convex_edges: true,
                    merge_results: true,
                },
            )
            .unwrap();
            let radius = (2.0 - d).max(0.0);
            let expected = ((30.0 - 2.0 * d) * (20.0 - 2.0 * d)
                - (1.0 - PI / 4.0) * radius * radius)
                * (20.0 - 2.0 * d);
            let counts = if d < 2.0 { (7, 15, 10) } else { (6, 12, 8) };
            assert_sharp_offset(&mut k, &mut result, expected, counts);
        }
    }

    /// The r1.5 through hole's wall collapses on an outset, but the plate's top and
    /// bottom are parallel and cannot meet across it. This must remain a refusal,
    /// rather than dropping the wall and returning a body with holes.
    #[test]
    fn outset_collapse_without_meeting_neighbours_is_refused() {
        use crate::error::Reason;
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        for d in [1.5, 2.0] {
            let mut part = plate_with_hole_near_side(&mut k);
            let error = offset_brep_simple(
                &mut k,
                &mut part,
                OffsetOptions {
                    distance: d,
                    extend_convex_edges: true,
                    merge_results: true,
                },
            )
            .unwrap_err();
            assert!(
                matches!(
                    error.root_cause().failure().map(|f| &f.reason),
                    Some(Reason::Offset(OffsetFailure::Collapses { .. }))
                ),
                "d {d}: {error}"
            );
        }
    }

    /// Adds to `b` the six faces of the box `lo..hi`, each a separate face of the infinite
    /// region over its side's rectangle, its top face raised by `top_gap` above the side
    /// faces' top edges.
    fn add_loose_box_faces(k: &mut Kernel, b: &mut Brep, lo: Vec3, hi: Vec3, top_gap: f64) {
        use crate::math::Point2;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::topology_traverser::Marks;
        // (origin, x axis, y axis, u range, v range) of each side's plane
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let top = hi.z + top_gap;
        let sides = [
            (Vec3::new(0.0, 0.0, lo.z), y, x, (lo.y, hi.y), (lo.x, hi.x)),
            (Vec3::new(0.0, 0.0, top), x, y, (lo.x, hi.x), (lo.y, hi.y)),
            (Vec3::new(0.0, lo.y, 0.0), x, z, (lo.x, hi.x), (lo.z, hi.z)),
            (Vec3::new(0.0, hi.y, 0.0), z, x, (lo.z, hi.z), (lo.x, hi.x)),
            (Vec3::new(lo.x, 0.0, 0.0), z, y, (lo.z, hi.z), (lo.y, hi.y)),
            (Vec3::new(hi.x, 0.0, 0.0), y, z, (lo.y, hi.y), (lo.z, hi.z)),
        ];
        for (origin, u_axis, v_axis, (u0, u1), (v0, v1)) in sides {
            let domain = Extent2d::from_bounds(u0, v0, u1, v1);
            let surface = Surface::from(Plane::new(
                origin,
                u_axis,
                v_axis,
                Point2::new(1.0, 1.0),
                &domain,
            ));
            let mut state = crate::topology::brep::p2::ArenaNotifyState::new(b);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let this_face = |face| {
                crate::topology::brep_cache::arena_identity(
                    crate::topology::brep_cache::CacheObject::Face(face),
                )
            };
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(k, b, Some(surface), &domain, &mut fenv).unwrap();
        }
    }

    /// WR-455: a merged offset whose one pass at the body's tolerance closes a small box
    /// while the main box stays open across a gap (its top raised 3 times the tolerance
    /// above its walls) that only widening closes. Kept with the one pass alone,
    /// `MakeManifold` would leave the small box only (volume 1); the widened stitch closes
    /// both, and `MakeManifold` keeps both: 10 x 10 x (10 + gap) + 1. As a sheet's offset
    /// (not to be a solid) nothing is widened and the main box stays open.
    #[test]
    fn merged_offset_widens_when_only_widening_closes_the_body() {
        let build = |k: &mut Kernel| {
            let mut b = crate::topology::brep::p3::new_brep(
                k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            let gap = 3.0 * b.tolerance();
            add_loose_box_faces(
                k,
                &mut b,
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 10.0, 10.0),
                gap,
            );
            add_loose_box_faces(
                k,
                &mut b,
                Vec3::new(20.0, 0.0, 0.0),
                Vec3::new(21.0, 1.0, 1.0),
                0.0,
            );
            b.use_arena_naming().unwrap();
            (b, gap)
        };
        let mut k = Kernel::default();
        let (mut b, gap) = build(&mut k);
        stitch_merged_offset(&mut k, &mut b, true).unwrap();
        crate::topology::brep::p5::make_manifold(&mut k, &mut b, None, false).unwrap();
        assert!(brep_is_manifold_solid(&b).unwrap());
        assert_eq!(bp1::faces(&b, None).unwrap().len(), 12);
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let attributes = crate::mass::integrator::properties::PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let volume =
            crate::mass::integrator::properties::brep_volume(&k, &mut b, 1e-9, &attributes)
                .unwrap();
        let expected = 100.0 * (10.0 + gap) + 1.0;
        assert!(
            (volume - expected).abs() <= 1e-9 * expected,
            "volume {volume} want {expected}"
        );

        // as a sheet's offset: the one pass only, so the main box stays open
        let mut k = Kernel::default();
        let (mut b, _) = build(&mut k);
        stitch_merged_offset(&mut k, &mut b, false).unwrap();
        assert!(!brep_is_closed_manifold(&b).unwrap());
        assert_eq!(bp1::faces(&b, None).unwrap().len(), 12);
    }

    /// WR-346: an r 1, h 4 cylinder's extended inset by 1 or 1.5 collapses its side wall
    /// (offset radius `1 - d` is 0 or negative), and with nothing beside it to mate across
    /// the offset is refused as [`OffsetFailure::Collapses`], naming the wall, the distance
    /// and the wall's radius 1, the inset that still builds being under it. (Not an empty
    /// success: the inset set is empty here, but a collapsed face left unbridged does not
    /// prove the whole offset empty in general, only that this face cannot be built.)
    #[test]
    fn wr346_unbridged_collapsed_wall_is_refused_as_collapses() {
        use crate::error::Reason;
        for d in [1.0, 1.5] {
            let mut kernel = Kernel::default();
            let mut part = crate::primitive::api_primitives::create_cylinder(
                &mut kernel,
                Vec3::new(0.0, 0.0, 0.0),
                1.0,
                4.0,
            )
            .unwrap();
            part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
            let wall: Vec<FaceId> = part
                .face_list()
                .iter()
                .copied()
                .filter(|&f| {
                    !part
                        .face(f)
                        .unwrap()
                        .surface
                        .as_ref()
                        .unwrap()
                        .is_kind_of(Plane::TYPE)
                        .unwrap()
                })
                .collect();
            assert_eq!(wall.len(), 1, "the side wall");
            let mut notifications = NotificationFixture::new(&part);
            let mut exec = OffsetExecutive::new(OffsetOperation::SolidOffset, d, 1e-6);
            exec.set_inset(true);
            exec.set_extend_convex_edges(true);
            exec.set_merge_results(false);
            let e = exec
                .do_solid_offset(
                    &mut kernel,
                    Some(&mut part),
                    SolidOffsetOptions::default(),
                    &mut notifications.context(),
                )
                .unwrap_err();
            let Some(Reason::Offset(OffsetFailure::Collapses {
                face,
                distance,
                radius,
            })) = e.failure().map(|f| &f.reason)
            else {
                panic!("d {d}: not a collapse: {e}");
            };
            assert_eq!(*face, wall[0], "d {d}");
            assert_eq!(*distance, d, "d {d}: the distance as asked");
            assert!((radius - 1.0).abs() <= 1e-9, "d {d}: radius {radius}");
            assert_eq!(e.sm_status(), Some(SM_ERR), "d {d}");
        }
    }

    /// tangency-labs/solidcore#855: a 40 x 40 x 10 plate with a 4 mm hole at (4.99, 20)
    /// shelled 1.5 inward open at the top: the hole's offset (r 3.5) crosses the offset
    /// side x = 1.5 only 0.01 mm deep. Upstream's `StitchIntoSolid` doubles its tolerance
    /// until the cut-off rims of that crossing are welded, and the shell is no solid.
    /// The kernel's stitch at the body's tolerance (WR-455) leaves a solid whose volume is
    /// the inner box less the hole's offset disk (cut by x = 1.5), over the height 8.5,
    /// valid at every `check_brep` level; the tangential contact found at a curve's end (the
    /// other fix of #855, WR-455) is always on and does not change this shell.
    /// The one pass closes the inner region here but leaves the rims open, so this is the
    /// trial's refusal: widened, the stitch makes upstream's weld and the shell is refused
    /// with 1001 (as with the widening run unconditionally).
    #[test]
    fn issue_855_offset_stitch_keeps_the_bodys_tolerance() {
        let shell = || -> Result<Option<f64>> {
            use crate::primitive::api_primitives::{create_box, create_cylinder};
            let mut kernel = Kernel::default();
            let plate =
                create_box(&mut kernel, Vec3::new(0.0, 0.0, 0.0), 40.0, 40.0, 10.0).unwrap();
            let hole =
                create_cylinder(&mut kernel, Vec3::new(4.99, 20.0, -1.0), 2.0, 12.0).unwrap();
            let mut part =
                crate::boolean::api_brep::boolean_difference(&mut kernel, plate, hole).unwrap();
            part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
            let top = planar_faces_at_z(&kernel, &part, 10.0);
            let mut notifications = NotificationFixture::new(&part);
            let mut result = OffsetExecutive::shell_brep(
                &mut kernel,
                part,
                ShellOptions {
                    offset: OffsetOptions {
                        distance: -1.5,
                        extend_convex_edges: true,
                        merge_results: true,
                    },
                    create_offset_solid: false,
                    merge_sheet_side_walls: false,
                },
                &top,
                &mut notifications.context(),
            )
            .result?;
            if !brep_is_manifold_solid(&result)? {
                return Ok(None);
            }
            for level in [CheckLevel::Level0, CheckLevel::Level1, CheckLevel::Level2] {
                let checked = check_brep(&mut kernel, &mut result, level)?;
                assert!(checked.is_valid(), "{level:?}: {:?}", checked.lines());
            }
            let store = AttributeStore::default();
            let key_of = |_| ObjectKey(0);
            let attributes = crate::mass::integrator::properties::PropertyAttributes {
                store: &store,
                key_of: &key_of,
            };
            let volume = crate::mass::integrator::properties::brep_volume(
                &kernel,
                &mut result,
                1e-6,
                &attributes,
            )?;
            Ok(Some(volume))
        };
        // the closed form 40 x 40 x 10 less the hole, less the cavity: 8.5 high over the
        // inner box (37 x 37) less the hole's offset disk (r 3.5, centre 3.49 from x = 1.5)
        // cut by x = 1.5
        let expected = 4564.924657;
        let volume = shell().unwrap().unwrap();
        assert!(
            (volume - expected).abs() < 1e-6 * expected,
            "volume {volume}"
        );
    }

    /// tangency-labs/solidcore#380: a closed inward shell of a box whose wall is as thick
    /// as (or thicker than) the inradius leaves no cavity. WR-454's typed empty-cavity
    /// refusal (1007) takes precedence over the shell's no-closed-solid guard (1001); a
    /// thinner wall still shells.
    #[test]
    fn issue_380_shell_with_no_cavity_fails_with_the_fix() {
        let shell = |wall: f64| -> Result<Brep> {
            use crate::primitive::api_primitives::create_box;
            let mut kernel = Kernel::default();
            let mut part =
                create_box(&mut kernel, Vec3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
            part.set_key(original_key(EntityRef::Brep(BrepId::from_index(0))).key);
            let mut notifications = NotificationFixture::new(&part);
            OffsetExecutive::shell_brep(
                &mut kernel,
                part,
                ShellOptions {
                    offset: OffsetOptions {
                        distance: -wall,
                        extend_convex_edges: true,
                        merge_results: true,
                    },
                    create_offset_solid: false,
                    merge_sheet_side_walls: false,
                },
                &[],
                &mut notifications.context(),
            )
            .result
        };
        for wall in [5.0, 6.0] {
            // WR-454's typed refusal (1007), named: the inset collapses the whole body
            let e = shell(wall).unwrap_err();
            assert_eq!(e.sm_status(), Some(1007));
            assert_eq!(
                e.offset_failure(),
                Some(&OffsetFailure::ShellLeavesNoCavity { distance: -wall }),
                "{e}"
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::OffsetCollapses, "{e}");
        }
        let thin = shell(1.0).unwrap();
        assert!(brep_is_manifold_solid(&thin).unwrap());
    }

    /// TE-O-18 part 5 (#19851): what the offset and the shell refuse of their input, and
    /// the extended offset's refusals, are named offset causes that keep the status upstream
    /// returned (`solidcore/docs/failure-codes-and-reproduction.md` §6, rules 1, 7 and 9).
    #[test]
    fn the_inputs_and_refusals_of_p2_are_named_causes_with_their_statuses() {
        use crate::error::{ErrorKind, SM_ERR_INVALID_INPUT};
        let named = |e: SolidError, cause: OffsetFailure, kind: ErrorKind, status: i32| {
            assert_eq!(e.offset_failure(), Some(&cause), "{e}");
            assert_eq!(e.kind(), kind, "{e}");
            assert_eq!(e.sm_status(), Some(status), "{e}");
            assert!(!e.is_defect(), "{e}");
        };
        // a shell wall below twice the body's tolerance
        named(
            check_shell_radius(0.1, 0.125).unwrap_err(),
            OffsetFailure::ShellWallUnresolved {
                wall: 0.1,
                smallest: 0.25,
            },
            ErrorKind::InvalidInput,
            SM_ERR_INVALID_INPUT,
        );
        // no B-rep given: native 1007 at the API, 1006 at the executive
        let mut kernel = Kernel::default();
        let original = source_brep();
        let mut fixture = NotificationFixture::new(&original);
        named(
            api_offset_brep_full(
                &mut kernel,
                None,
                OffsetOptions::default(),
                &mut fixture.context(),
            )
            .unwrap_err(),
            OffsetFailure::BrepNotGiven,
            ErrorKind::InvalidInput,
            SM_ERR_INVALID_INPUT,
        );
        named(
            api_shell_brep_full(
                &mut kernel,
                None,
                ShellOptions::default(),
                &[],
                &COPY_IDS,
                &mut fixture.context(),
            )
            .unwrap_err(),
            OffsetFailure::BrepNotGiven,
            ErrorKind::InvalidInput,
            SM_ERR_INVALID_INPUT,
        );
        // a face of the input with no surface, copied as a shell face
        let (mut bare, bare_face) = one_face(false);
        for extended in [false, true] {
            let mut exec = executive();
            exec.set_extend_convex_edges(extended);
            exec.set_shell_faces(&[bare_face]);
            let mut notifications = NotificationFixture::new(&bare);
            let e = exec
                .do_solid_offset(
                    &mut kernel,
                    Some(&mut bare),
                    SolidOffsetOptions::default(),
                    &mut notifications.context(),
                )
                .unwrap_err();
            named(
                e,
                OffsetFailure::FaceHasNoSurface { face: bare_face },
                ErrorKind::InvalidInput,
                SM_ERR_NULL_POINTER,
            );
        }
        named(
            executive()
                .do_solid_offset(
                    &mut kernel,
                    None,
                    SolidOffsetOptions::default(),
                    &mut fixture.context(),
                )
                .unwrap_err(),
            OffsetFailure::BrepNotGiven,
            ErrorKind::InvalidInput,
            SM_ERR_NULL_POINTER,
        );
        named(
            executive()
                .do_extended_offset(&mut kernel, None, &mut fixture.context())
                .unwrap_err(),
            OffsetFailure::BrepNotGiven,
            ErrorKind::InvalidInput,
            SM_ERR_NULL_POINTER,
        );
        // a face selection that is empty or names no face of the shell's body
        let (brep, face) = one_face(true);
        let good = Some((BrepId::from_index(3), face));
        for selection in [None, Some((BrepId::from_index(4), face))] {
            named(
                validate_shell_faces(source(&brep, 3), &[good, selection]).unwrap_err(),
                OffsetFailure::ShellFaceNotOfBody { index: 1 },
                ErrorKind::InvalidInput,
                SM_ERR_INVALID_INPUT,
            );
        }
        // an extended offset's face whose offset surface collapses; one whose offset surface
        // meets itself is a defect, as the offset skips that search
        for (merge, extend, curves) in [(true, false, 1), (false, true, 6)] {
            let mut exec = executive();
            exec.set_merge_results(merge);
            exec.set_extend_convex_edges(extend);
            named(
                exec.skip_offset_face_geometry(face, true, false, 0)
                    .unwrap_err(),
                OffsetFailure::ExtendedFaceCollapses {
                    face,
                    distance: exec.offset_distance(),
                },
                ErrorKind::OffsetCollapses,
                SM_ERR,
            );
            let e = exec
                .skip_offset_face_geometry(face, true, true, curves)
                .unwrap_err();
            assert!(e.is_defect(), "{e}");
            assert_eq!(e.sm_status(), Some(SM_ERR), "{e}");
            assert!(e.to_string().contains("skips the self-intersection"), "{e}");
        }
        // an offset face's trim past both its surface's domain and the extension's
        let inside = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let extension = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let outside = Extent2d::from_bounds(-2.0, -2.0, 3.0, 3.0);
        named(
            choose_extended_domain(&outside, &inside, &extension, crate::math::EFF_ZERO, || {
                Ok(())
            })
            .unwrap_err(),
            OffsetFailure::TrimPastExtension,
            ErrorKind::Unsupported,
            SM_ERR,
        );
    }

    /// TE-O-18 part 5 (#19851): a link of the input's B-rep, or the executive's own offset
    /// B-rep, that is not there is a defect that says which, with the status of upstream's
    /// `NER` (the conversion guide, rule 2).
    #[test]
    fn a_missing_offset_brep_is_a_defect_and_a_missing_input_link_is_named() {
        let defect = |e: SolidError, says: &str| {
            assert!(e.is_defect(), "{e}");
            assert!(
                matches!(e.offset_failure(), Some(OffsetFailure::Defect { .. })),
                "{e}"
            );
            assert_eq!(e.sm_status(), Some(SM_ERR_NULL_POINTER), "{e}");
            assert!(e.to_string().contains(says), "{e}");
        };
        // a step run before the offset B-rep is allocated
        let mut kernel = Kernel::default();
        let (brep, face) = one_face(true);
        let mut fixture = NotificationFixture::new(&brep);
        defect(
            executive()
                .extend_result_faces_prefix(&mut kernel, MarkType::Mark, &mut fixture.context())
                .unwrap_err(),
            "the offset B-rep is not there",
        );
        // an offset face without its surface, in the extension step
        let mut exec = executive();
        exec.set_offset_brep(one_face(false).0);
        defect(
            exec.extend_result_faces_prefix(&mut kernel, MarkType::Mark, &mut fixture.context())
                .unwrap_err(),
            "an offset face has no surface",
        );
        // the input face's links, each cut once with the public mutators: the caller's input
        let input = |e: SolidError, cause: OffsetFailure| {
            assert!(!e.is_defect(), "{e}");
            assert_eq!(e.offset_failure(), Some(&cause), "{e}");
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e}");
            assert_eq!(e.sm_status(), Some(SM_ERR_NULL_POINTER), "{e}");
        };
        let faceuse = brep.face(face).unwrap().faceuse.unwrap();
        let shell = brep.faceuse(faceuse).unwrap().shell.unwrap();
        let mut no_faceuse = one_face(true).0;
        no_faceuse.face_mut(face).unwrap().faceuse = None;
        input(
            select_offset_faceuse(&no_faceuse, face, false, false, OP_SOLID).unwrap_err(),
            OffsetFailure::FaceHasNoFaceuse { face },
        );
        let mut no_shell = one_face(true).0;
        no_shell.faceuse_mut(faceuse).unwrap().shell = None;
        input(
            select_offset_faceuse(&no_shell, face, false, false, OP_SOLID).unwrap_err(),
            OffsetFailure::FaceuseHasNoShell { faceuse },
        );
        let mut no_region = one_face(true).0;
        no_region.shell_mut(shell).unwrap().region = None;
        input(
            select_offset_faceuse(&no_region, face, true, false, OP_EXTENDED).unwrap_err(),
            OffsetFailure::ShellHasNoRegion { shell },
        );
        let mut no_mate = one_face(true).0;
        no_mate.faceuse_mut(faceuse).unwrap().mate = None;
        input(
            select_offset_faceuse(&no_mate, face, false, true, OP_SOLID).unwrap_err(),
            OffsetFailure::FaceuseHasNoMate { faceuse },
        );
    }

    #[test]
    fn a_missing_input_edgeuse_link_is_named() {
        // an edge use of the input with no edge, made with the public record mutator: it has
        // no edge, no mate and no radial, each the caller's input
        let (mut brep, face) = one_face(true);
        let shell = brep.face(face).unwrap().shell;
        let edgeuse = brep
            .add_edgeuse_record(crate::topology::Edgeuse {
                owner: crate::topology::EdgeuseOwner::Shell(Some(shell)),
                ..crate::topology::Edgeuse::default()
            })
            .unwrap();
        let input = |e: SolidError, cause: OffsetFailure| {
            assert!(!e.is_defect(), "{e}");
            assert_eq!(e.offset_failure(), Some(&cause), "{e}");
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e}");
            assert_eq!(e.sm_status(), Some(SM_ERR_NULL_POINTER), "{e}");
            assert_eq!(e.entity(), Some(EntityRef::Edgeuse(edgeuse)), "{e}");
        };
        input(
            input_edgeuse_edge(&brep, edgeuse, OP_SOLID).unwrap_err(),
            OffsetFailure::EdgeuseHasNoEdge { edgeuse },
        );
        input(
            input_edgeuse_mate(&brep, edgeuse, OP_EXTENDED).unwrap_err(),
            OffsetFailure::EdgeuseHasNoMate { edgeuse },
        );
        input(
            input_edgeuse_radial(&brep, edgeuse, OP_EXTENDED).unwrap_err(),
            OffsetFailure::EdgeuseHasNoRadial { edgeuse },
        );
    }

    /// TE-O-18 part 6 (#19851): the shell's difference missing an operand or its result,
    /// and a sheet's wall without a surface, are defects that say which (the conversion
    /// guide, rule 2), with the status of upstream's `NER`.
    #[test]
    fn a_missing_operand_result_or_wall_surface_is_a_defect_that_says_which() {
        let defect = |e: SolidError, says: &str| {
            assert!(e.is_defect(), "{e}");
            assert!(
                matches!(e.offset_failure(), Some(OffsetFailure::Defect { .. })),
                "{e}"
            );
            assert_eq!(e.sm_status(), Some(SM_ERR_NULL_POINTER), "{e}");
            assert!(e.to_string().contains(says), "{e}");
        };
        // the difference of an outward shell: the shell first, the input second
        let difference = |input: Option<Brep>, take: bool| {
            let original = source_brep();
            let mut fixture = NotificationFixture::new(&original);
            let mut input = input;
            let mut shell = Brep::new();
            shell.set_key(result_key(EntityRef::Brep(BrepId::from_index(0))).key);
            let mut kernel = Kernel::default();
            shell_difference_with(
                &mut kernel,
                &mut input,
                shell,
                0.25,
                1.0e-6,
                &mut fixture.context(),
                |_, _, primary, _, _| {
                    if take {
                        *primary = None;
                    }
                    Ok(true)
                },
            )
            .unwrap_err()
        };
        defect(
            difference(None, false),
            "an operand of the shell's difference is not there",
        );
        defect(difference(Some(source_brep()), true), "which holds none");
        let unassigned = {
            let original = source_brep();
            let mut fixture = NotificationFixture::new(&original);
            let mut input = Some(original);
            let shell = Brep::new();
            let mut kernel = Kernel::default();
            shell_difference_with(
                &mut kernel,
                &mut input,
                shell,
                0.25,
                1.0e-6,
                &mut fixture.context(),
                |_, _, _, _, _| Ok(false),
            )
            .unwrap_err()
        };
        assert!(unassigned.is_defect(), "{unassigned}");
        assert_eq!(unassigned.sm_status(), Some(SM_ERR));
        assert!(
            unassigned.to_string().contains("assigned no result"),
            "{unassigned}"
        );
        // squeezing a collapsed face's end edge out of an offset B-rep that is not there
        let mut kernel = Kernel::default();
        let original = source_brep();
        let mut fixture = NotificationFixture::new(&original);
        let mut exec = executive();
        let edgeuse = EdgeuseId::from_index(0);
        exec.relate_edgeuses(edgeuse, EdgeuseId::from_index(1));
        defect(
            exec.squeeze_collapsed_end_edge(&mut kernel, edgeuse, &mut fixture.context())
                .unwrap_err(),
            "the offset B-rep is not there",
        );
        // a wall of a thickened sheet without its surface
        let mut kernel = Kernel::default();
        let (mut brep, face) = one_face(false);
        let mut fixture = NotificationFixture::new(&brep);
        defect(
            put_planar_face_on_its_plane(&mut kernel, &mut brep, face, &mut fixture.context())
                .unwrap_err(),
            "has no surface",
        );
    }
}
