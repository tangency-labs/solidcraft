//! `SmFace`, part 2: the face's simple accessors (surface, UV domain, rectangular-trim
//! flag, tolerance, face uses, loops), sampled interior points, the face curve
//! collections (`CreateCurvesFromFace`, `CreateCurvesByTrimming`), the integrand
//! evaluators of `ComputePreciseProperties`, and the file-static helpers of
//! `SmFace.cpp` used by loop orientation, UV trim curve building and seam repair.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/inc/SmFace.h`.
//!
//! | Rust                                    | Upstream                                          |
//! |-----------------------------------------|---------------------------------------------------|
//! | [`TYPE`], [`TYPE_STRING`], [`CLASS_STRING`], [`class_type`], [`is_kind_of`] | `SmFace::GetType`, `GetTypeString`, `GetClassString`, `GetClassType`, `IsKindOf` |
//! | [`surface`], [`uv_domain`], [`rectangular_trim`], [`tolerance`] | `SmFace::GetSurface`, `GetUVDomain`, `GetRectangularTrim`, `GetTolerance` (`SM_USE_OLDTOL`) |
//! | [`set_uv_domain`], [`set_faceuse`]      | `SmFace::SetUVDomain`, `SetFaceuse`               |
//! | [`faceuses`], [`upward_faceuse`]        | `SmFace::GetFaceuses`, `GetUpwardFaceuse`         |
//! | [`outer_faceuse`]                       | `sm_OuterFaceuse` (static in the fork's `SmOffsetFaces.cpp`) |
//! | [`loops`], [`outer_loops`]              | `SmFace::GetLoops`, `GetOuterLoops`               |
//! | [`check_seam_crossing`]                 | `sm_CheckSeamCrossing` (static)                   |
//! | [`calculate_an_internal_point`]         | `SmFace::CalculateAnInternalPoint`                |
//! | [`are_connected`], [`Connection`]       | `sm_AreConnected` (static)                        |
//! | [`review_start_and_stop_on_seam_crv_classifies`], [`SeamCrvReview`] | `sms_ReviewStartAndStopOnSeamCrvClassifies` |
//! | [`PrecisePropertyLayout`]               | `SmPrecisePropertyLayout` (constructor, `Add`)    |
//! | [`OdeIsoCurveLength`]                   | `SmODEIsoCurveLengthIFEO` (constructor, `Evaluate`) |
//! | [`OdeArea`]                             | `SmODEAreaIFEO::Evaluate`                         |
//! | [`surface_knots_inside`]                | `sm_SurfaceKnotsInside` (static; the SolidCraft fork's tangency-labs/smlib@08d9a14) |
//! | [`trim_curve_breaks`]                   | `sm_TrimCurveBreaks` (static; the SolidCraft fork's tangency-labs/smlib@08d9a14) |
//! | [`create_curves_by_trimming`], [`TrimmedCurves`] | `SmFace::CreateCurvesByTrimming`         |
//! | [`create_curves_from_face`], [`FaceCurves`] | `SmFace::CreateCurvesFromFace`                |
//! | [`fix_uv_trim_curves`], [`fix_uv_trim_curves_notified`] | `sm_FixUVTrimCurves`              |
//! | `notified_end_point_edit` (private)     | `SmBSplineCurve::EditEndPoint`'s `SM_NO_PRE_EDIT` / `SM_NO_POST_EDIT` |
//! | [`find_best_uv_curve`]                  | `sm_FindBestUVCurve` (static)                     |
//! | [`RescueSurfaceOwner`]                  | `SmRescueSurfaceOwner` (constructor, destructor)  |
//! | [`remove_suspect_split_at_seam_uv_trim_curves`] | `sm_RemoveSuspectSplitAtSeamUVTrimCurves` |
//! | [`points_in_face`], [`PointsInFace`]    | `SmFace::GetPointsInFace`                         |
//! | `vertex_edges` (private)                | `SmVertex::GetEdges` without face filter (`topology::vertex::edges`) |
//! | `edge_edgeuses` (private)               | `SmEdge::GetEdgeuses` without filters (CO-PORTED, `topology.edge`) |
//! | `loopuse_vertexuses` (private)          | `SmLoopuse::GetVertexuses` without filter (unit `topology.loopuse`) |
//!
//! Deviations:
//! - **Object model.** A face is a record in the [`Brep`]'s arenas; the methods are
//!   free functions taking the B-rep and the face's id. Pointer arguments and results
//!   are `Option`s of ids; out-params are return values (structs where there are
//!   several). `GetSurface`'s `SM_ASSERT_BREAK` and the other `SM_ASSERT`s are
//!   compiled out of the reference build and are not checked; where upstream then
//!   dereferences a null pointer (a face without surface or face use, an edge use
//!   without edge, vertex use or UV trim curve, an empty array's `GetLast`) the port
//!   returns [`SolidError::InvalidInput`]. `SER` / `NER` returns are
//!   topology failures ([`crate::error::topology::TopologyFailure`], status `SM_ERR` or
//!   `SM_ERR_NULL_POINTER`) or the callee's error.
//! - **`sm_CheckSeamCrossing`** returns `SM_SUCCESS` (`1000`, true as an
//!   `SmBoolean`) for a surface closed in neither direction; [`check_seam_crossing`]
//!   returns `false` there: no seam was crossed (WR-87). The unused surface argument
//!   and the kernel are dropped.
//! - **`SmPrecisePropertyLayout`** indices are `usize`; `0` still means "not selected".
//!   The evaluators take the derivative array as a slice and return
//!   [`SolidError::InvalidInput`] for an index outside it (upstream writes out of
//!   bounds).
//! - **Statuses ignored upstream** (`ComputeUVPoint` in `sm_AreConnected` and
//!   `sm_FixUVTrimCurves`, the vertex/edge evaluations and drops of
//!   `sm_FixUVTrimCurves`, `GetEnds`, the surface evaluations and the
//!   `CalculateUVDomainFromUVTrimCurves` of `GetPointsInFace`). The port returns the
//!   statuses the fork passes on (`SER`) and `sm_AreConnected` shows ends whose UV
//!   points cannot be computed not connected, as the fork (WR-663, tangency-labs/smlib
//!   6997962); the others stay ignored ([`SolidError::Unported`] still propagates): a
//!   failed `DropPoint` is no drop point, a failed evaluation keeps the previous value
//!   (initially [`Vec3::UNDEF`]).
//! - **`sm_FixUVTrimCurves` moves only the trims' ends** (WR-255,
//!   tangency-labs/solidcore#959/#570, the fork's tangency-labs/smlib@5af7070). Upstream
//!   drops the vertex's UV point onto each of the two curves, `Trim`s the curve there and
//!   `EditParameterization`s it back over its old interval before moving the end point.
//!   The stretch moves every interior parameter of the trim off its edge's by the trimmed
//!   length (a 1e-6 corner gap left a thread edge's trim 5e-5 off its edge, tolerance
//!   1e-5). Here only the trims' ends move onto the vertex's UV point (spread, below);
//!   the knots do not change.
//! - **Not upstream (#18162): the edited trims stay covered.** Upstream moves the two
//!   trims' ends in UV and leaves their edges' tolerances as they were, so a trim whose
//!   image was within its edge's tolerance can leave it (a 1.4e-7 step in UV is 1.4e-5 in
//!   3D on a face whose surface moves 100 per unit of UV). Where the edge's tolerance
//!   provably covered a trim before the edit (`trim_deviation_bound` at most the
//!   tolerance), it is raised to the edited trim's proved distance from the edge curve
//!   when that is larger, however far (`keep_trim_covered`: a tolerance below the trim's
//!   real distance is invalid, one above it only loose; the bound is the whole bisection's
//!   past the tolerance, so a loose enclosure is tightened first); it is never lowered. The edited trim's bound may stop at `KEEP_COVERED_PIECES` (64)
//!   pieces only while it may still show the trim within the tolerance (then nothing is
//!   raised); a trim an end value shows past it is bounded with every piece it needs.
//! - **Not upstream (#29854): beside a pole a move that takes a trim off its edge is undone.**
//!   A corner's gap within its tolerance in 3D can be a tenth of a turn in UV there, and the
//!   move of its end turned a sphere's meridian, a line in UV, up to 69 mm off its edge. Where
//!   either trim is seen farther from its edge than the tolerance of its edge and of the corner,
//!   and was not before (`leaves_edge`), both are put back and the gap stays, as one too wide
//!   to close does. Beside a pole is where the trim moved over half as far again as its
//!   end (`turned_at_a_pole`): a surface's pole can lie far from the corner.
//! - **Not upstream (#14257): the end move is spread.** Upstream moves each trim's end
//!   control point alone onto the vertex's UV point, which turns the end control leg by
//!   any angle when the gap is not small against it (WR-794). Here the control points
//!   within `END_MOVE_REACH` (20) gaps of the end along the control polygon move part of
//!   the way first (`spread_end_move`, which states what that keeps): no point of the trim
//!   moves by more than the gap, no control leg turns by more than `asin(1/20)` unless the
//!   whole polygon is shorter than the reach, and a trim whose end leg is at least 20 gaps
//!   long is edited as upstream.
//! - **Edit notifications.** [`fix_uv_trim_curves_notified`] notifies its two
//!   `EditEndPoint`s (`SM_NO_PRE_EDIT` / `SM_NO_POST_EDIT`, caller and first data
//!   object the UV trim curve under its kernel-issued identity) through the caller's
//!   [`NotifyEnv`]; [`fix_uv_trim_curves`] has none and notifies nobody. Upstream
//!   callbacks read the curve's owner (the edge use holding it) and that edge use's
//!   edge through the pointers; here they are reported first
//!   ([`object::report_owner_link`]). `SmCurve::Notify`'s object cache drop has no
//!   counterpart (a UV trim curve keeps no object cache here).
//! - **`EditEndPoint`** (non-virtual `SmBSplineCurve`) is applied to B-spline and line
//!   UV trim curves (a line's NURB is made first and its analytic data refreshed
//!   after, as `SmLine::RefreshAnalytics`); a UV trim curve of another kind is
//!   [`SolidError::InvalidInput`].
//! - **`SmCrvOnSurf`** preserves a face surface's concrete dispatch in
//!   [`find_best_uv_curve`].
//! - **`sm_FindBestUVCurve`** edits the chosen candidate in place and then moves it out
//!   of its slot (upstream: returns the pointer and nulls the slot).
//! - **`SmRescueSurfaceOwner`** is a value holding the saved owner; its destructor is
//!   [`RescueSurfaceOwner::restore`].
//! - **`sms_ReviewStartAndStopOnSeamCrvClassifies`** drops the unused UV trim line and
//!   face-properties (debug only) arguments, and returns which end classifications
//!   remain (upstream: pointers into the classification). An empty classification is
//!   [`SolidError::InvalidInput`] (upstream reads `[0]` and `[-1]`).
//! - **`SmVertex::GetEdges`** is [`crate::topology::vertex::edges`], which walks the
//!   vertex's use list as upstream does (the co-port here scanned the B-rep's vertex uses
//!   naming the vertex, which also met stale ones whose edge use was gone).
//! - **`GetPointsInFace`** draws its V dither from a generator each call makes from the
//!   kernel's seed ([`Kernel::seeded_rng`]) instead of `srand(time(NULL))` / `rand()` (a
//!   uniform integer in `[0, RAND_MAX]`, glibc's `RAND_MAX`), so results asked for more
//!   than one point are not reproducible against upstream, and the
//!   same call on the same face gives the same points whatever the kernel ran before:
//!   point `i` of a call takes draw `i` of the seed's sequence. Point counts above
//!   [`MAX_POINTS_IN_FACE`] are [`SolidError::InvalidInput`] (upstream allocates
//!   them). The rectangular branch starts each column and row at the domain's minimum
//!   and sizes the columns by the domain's u length over the column count plus one,
//!   where upstream samples from `dUInc` / `dVInc` as fractions of the domain's lengths
//!   from zero, with a column increment left from the search count
//!   (`WR-86`
//!   and its `2026-10-31-domain-relative-grid` addendum). That corrects the origin and
//!   the column spacing, not uniform coverage for every count: counts above 30 still
//!   plan only `min(count, 30)` columns and stop once the requested count is reached, so
//!   when those rows do not divide the requested count the last sampled column is
//!   truncated and later columns are not sampled (31 points fill 16 of 30 columns), and
//!   the V dither is still drawn once per point. It takes the B-rep
//!   mutably: its UV-domain and iso-line classifications run on it (the classification's
//!   snapshot hands back the UV trim curves, the tolerance growth that fits them and the
//!   gap caches), so what upstream's `const` queries leave on the B-rep stays there.
//! - **`CreateCurvesByTrimming`** drops its unused `bForceUVClassify` argument; the
//!   output arrays are asked for with `want_3d` / `want_uv`.
//! - **`CalculateAnInternalPoint` / `CreateCurvesByTrimming`** take the B-rep mutably:
//!   their classifications run on it in place, so what upstream's `const` queries leave
//!   on the B-rep stays there. Callers that hold only `&Brep` (the topology solver's
//!   face silhouettes, `sm_CountContainedSamples`) use the crate-private `_snapshot`
//!   entries, which classify on a private copy and drop those edits (temporary; see
//!   `query::face::p2`).
//! - **Unported callees.** `SmCurveClassification::ReSet` in the constructor of a curve
//!   (`intersect.curve_class_p2`; `SmFace::CurveOnClassify` follows it), the face member
//!   `GetUpwardFaceuse` of an opaque handle in `SmCurveInterval::GetIvlBound_EdgeuseObj`,
//!   `SmFace::CalculateUVDomainFromUVTrimCurves` (`topology.face_p1`),
//!   `SmSurface::IsSingularity` of a non-plane
//!   (`surface.surface_p5`) return [`SolidError::Unported`]. A thick face's temporary
//!   `SmOffsetSurface` is built over a copy of the face surface (upstream shares it).

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::topology::TopologyFailure;
use crate::error::{
    ignored, EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER, SM_FALSE, SM_TRUE,
};
use crate::geom::a_object;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::object::{self, NotifyOperation, ObjectRef};
use crate::geom::tol::{are_same, zone_tol3d};
use crate::geom::vector2d::{Point2, Vec2};
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::curve_class::p4::ClassificationInit;
use crate::intersect::curve_class::p5::ClassGeometryMut;
use crate::intersect::point_class::{ClassGeometry, ClassObject, ClassObjectKind, PointClassType};
use crate::kernel::{Kernel, Rng};
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ};
use crate::nurbs::b_spline_curve::p3::COSINE_TOL;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::knots::Side;
use crate::nurbs::srf_nurb::IsoUSpan;
use crate::query::face::p2::{
    curve_on_classify_cached, curve_on_classify_mut, CurveOnClassifyBrep, CurveOnClassifyCache,
    CurveOnClassifyObjects, FaceBrep,
};
use crate::query::face::p3 as qf3;
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use crate::surface::surface::p1::map_to_2d;
use crate::surface::surface::p7::approx_derivative_lengths;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::volume::Volume;
use crate::topology::edge::NotifyEnv;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::topology as topo;
use crate::topology::vertexuse as vu1;
use crate::topology::{
    Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, LoopId, LoopuseId, LoopuseStart, RegionId,
    VertexId, VertexuseId,
};

const OP: &str = "topology::face::p2";

/// `SmFace_TYPE` (`TOPO_BASE_TYPE + 2`).
pub const TYPE: i64 = 16002;
/// `SmFace::GetTypeString`.
pub const TYPE_STRING: &str = "SmFace_TYPE";
/// `SmFace::GetClassString`.
pub const CLASS_STRING: &str = "SmFace";

/// `UNSURE`: the "not yet known" value of an `SmBoolean` such as
/// [`crate::topology::Face::rectangular_trim`].
pub use crate::error::SM_UNSURE as UNSURE;

/// `RAND_MAX` of the reference build's C library (glibc).
const RAND_MAX: f64 = 2_147_483_647.0;

/// The largest point count [`points_in_face`] accepts (upstream allocates any count).
pub const MAX_POINTS_IN_FACE: u64 = 1 << 20;

/// `SmFace::GetClassType`: [`TYPE`].
#[must_use]
pub const fn class_type() -> i64 {
    TYPE
}

/// `SmFace::IsKindOf`: [`TYPE`], then the `SmTopology` chain.
#[must_use]
pub const fn is_kind_of(t: i64) -> bool {
    if t == TYPE {
        true
    } else {
        topo::is_kind_of(t)
    }
}

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

// ---- simple data access ---------------------------------------------------------------------

/// `GetSurface`: the face's surface (`None` for a face without one).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn surface(b: &Brep, f: FaceId) -> Result<Option<&Surface>> {
    Ok(b.face(f)?.surface.as_ref())
}

/// The surface of `f`, which upstream dereferences.
fn surface_deref(b: &Brep, f: FaceId) -> Result<&Surface> {
    surface(b, f)?.ok_or_else(|| null("face without surface"))
}

/// `GetUVDomain`: the domain of the surface the face uses.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn uv_domain(b: &Brep, f: FaceId) -> Result<Extent2d> {
    Ok(b.face(f)?.uv_domain)
}

/// `GetRectangularTrim`: `1` when the face has one rectangular outer loop of four iso
/// UV trim curves spanning its UV domain, `0` when not, [`UNSURE`] when not known.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn rectangular_trim(b: &Brep, f: FaceId) -> Result<i32> {
    Ok(b.face(f)?.rectangular_trim)
}

/// `GetTolerance` (`SM_USE_OLDTOL`): the face's stored zone tolerance.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn tolerance(b: &Brep, f: FaceId) -> Result<f64> {
    Ok(b.face(f)?.tolerance)
}

/// `SetUVDomain`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn set_uv_domain(b: &mut Brep, f: FaceId, new_uv_domain: &Extent2d) -> Result<()> {
    b.face_mut(f)?.uv_domain = *new_uv_domain;
    Ok(())
}

/// `SetFaceuse`: sets the primary face use (`None` during deletion).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn set_faceuse(b: &mut Brep, f: FaceId, new_fu: Option<FaceuseId>) -> Result<()> {
    b.face_mut(f)?.faceuse = new_fu;
    Ok(())
}

/// `GetUpwardFaceuse`: the face use on the side of the surface normal (the primary
/// one; `None` during construction or destruction).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn upward_faceuse(b: &Brep, f: FaceId) -> Result<Option<FaceuseId>> {
    Ok(b.face(f)?.faceuse)
}

/// `sm_OuterFaceuse` (the fork's offset faces, and SolidCraft's `outer_faceuse`): the face
/// use of `f` on the outside of its body: the upward one when it bounds the infinite region,
/// or a void region with material on the other side (a face standing in a closed cavity), else
/// its mate; `None` without face use.
///
/// The cavity is not upstream: there neither use bounds the infinite region, and the fork
/// takes the mate, the material's side of a pin joined into the cavity.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn outer_faceuse(b: &Brep, f: FaceId) -> Result<Option<FaceuseId>> {
    let Some(fu) = upward_faceuse(b, f)? else {
        return Ok(None);
    };
    let outside = match b.faceuse(fu)?.shell {
        Some(shell) => b.shell(shell)?.region == b.infinite_region(),
        None => false,
    };
    Ok(if outside || in_cavity(b, f)? {
        Some(fu)
    } else {
        b.faceuse(fu)?.mate
    })
}

/// Whether the upward side of face `f` is void and the other one material. A region the kernel
/// is unsure of is neither.
fn in_cavity(b: &Brep, f: FaceId) -> Result<bool> {
    Ok(match face_side_regions(b, f)? {
        [Some(up), Some(down)] => {
            b.region(up)?.is_void() == SM_TRUE && b.region(down)?.is_void() == SM_FALSE
        }
        _ => false,
    })
}

/// `GetFaceuses`: the primary face use and its mate (both `None` without face use).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn faceuses(b: &Brep, f: FaceId) -> Result<(Option<FaceuseId>, Option<FaceuseId>)> {
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok((None, None));
    };
    Ok((Some(fu), b.faceuse(fu)?.mate))
}

/// The regions on face `f`'s two sides, in the order of [`faceuses`] (primary, mate): each
/// its use's region (`SmFaceuse::GetRegion`, [`eu1::faceuse_region`]), `None` for a side with
/// no use, no shell or no region. Not upstream (the one reading of a face's two sides for the
/// measures, the stitch and the outward normal).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn face_side_regions(b: &Brep, f: FaceId) -> Result<[Option<RegionId>; 2]> {
    let side = |u: Option<FaceuseId>| match u {
        Some(u) => eu1::faceuse_region(b, u),
        None => Ok(None),
    };
    let (x, y) = faceuses(b, f)?;
    Ok([side(x)?, side(y)?])
}

/// `GetLoops`: the loops of the primary face use's loop uses selected as
/// [`eu1::faceuse_loopuses`] selects them (all, the outer one, or the uses of
/// `target_loops` on this face use, in their order); none without face use.
///
/// # Errors
///
/// Those of [`eu1::faceuse_loopuses`]; [`SolidError::InvalidInput`] for a selected loop
/// use without loop (upstream stores the null pointer; it is reported instead).
pub fn loops(
    b: &Brep,
    f: FaceId,
    target_loops_only: bool,
    target_loops: Option<&[LoopId]>,
) -> Result<Vec<LoopId>> {
    // Loopuses for this one Faceuse
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(Vec::new());
    };
    let lus = eu1::faceuse_loopuses(b, fu, target_loops_only, target_loops)?;

    // for every Loopuse - get assoc Loop
    lus.into_iter()
        .map(|lu| {
            b.loopuse(lu)?
                .loop_
                .ok_or_else(|| null("GetLoops: loop use without loop"))
        })
        .collect()
}

/// The loops of face `f` that share an edge with the face `other`, when they are few and short
/// beside the loops `f` has; else none. Not upstream: a point near a small face just split off
/// `f` is told from these alone (`query::face::p2::is_off_face_by_loops`).
///
/// # Errors
///
/// Those of the walks along the loops of `other` and of the loops found.
pub(crate) fn short_loops_beside(b: &Brep, f: FaceId, other: FaceId) -> Result<Vec<LoopId>> {
    const SHORT: usize = 32;
    let loopuses = |f| -> Result<&[LoopuseId]> {
        let faceuse = b.face(f)?.faceuse;
        Ok(match faceuse {
            Some(fu) => &b.faceuse(fu)?.loopuses,
            None => &[],
        })
    };
    let (of_f, of_other) = (loopuses(f)?, loopuses(other)?);
    let [boundary] = of_other else {
        return Ok(Vec::new());
    };
    let boundary = eu1::loopuse_edgeuses(b, *boundary)?;
    if boundary.len() > SHORT {
        return Ok(Vec::new());
    }
    let mut found: Vec<LoopId> = Vec::new();
    for eu in boundary {
        let Some(edge) = b.edgeuse(eu)?.edge else {
            continue;
        };
        let Some(beside) = crate::topology::edge::edgeuse_of_face(b, edge, Some(f))? else {
            continue;
        };
        let Some(lu) = eu1::loopuse(b, beside)? else {
            continue;
        };
        let Some(l) = b.loopuse(lu)?.loop_ else {
            continue;
        };
        if found.contains(&l) {
            continue;
        }
        if eu1::loopuse_edgeuses(b, lu)?.len() > SHORT {
            return Ok(Vec::new());
        }
        found.push(l);
    }
    // (a face with hardly more loops than these is classified as fast by all of them)
    if found.len().saturating_mul(4) > of_f.len() {
        found.clear();
    }
    Ok(found)
}

/// `GetOuterLoops`: [`loops`] of the outer loop only.
///
/// # Errors
///
/// Those of [`loops`].
pub fn outer_loops(b: &Brep, f: FaceId) -> Result<Vec<LoopId>> {
    loops(b, f, true, None)
}

// ---- co-ported accessors of other units -----------------------------------------------------

/// `SmEdge::GetEdgeuses` without filters (CO-PORTED from unit `topology.edge`): the
/// edge's edge use list from its head.
fn edge_edgeuses(b: &Brep, e: EdgeId) -> Result<Vec<EdgeuseId>> {
    Ok(b.edge(e)?.edgeuses.clone())
}

/// `SmVertex::GetEdges` without face filter (unit `topology.vertex`): the distinct edges
/// of the vertex's edge vertex uses, walked from the vertex's own vertex use list as
/// upstream does. (The co-port here walked every vertex use in the arena naming the
/// vertex, which also met vertex uses no longer on the vertex's list, whose edge use was
/// gone.)
fn vertex_edges(b: &Brep, v: VertexId) -> Result<Vec<EdgeId>> {
    crate::topology::vertex::edges(b, v, None)
}

/// `SmLoopuse::GetVertexuses` without filter (unit `topology.loopuse`).
pub(crate) fn loopuse_vertexuses(b: &Brep, lu: LoopuseId) -> Result<Vec<Option<VertexuseId>>> {
    crate::topology::loopuse::vertexuses(b, lu, None)
}

/// The edge of `eu`, which upstream dereferences.
fn edge_deref(b: &Brep, eu: EdgeuseId) -> Result<EdgeId> {
    eu1::edge(b, eu)?.ok_or_else(|| null("edge use without edge"))
}

/// The curve of edge `e`, which upstream dereferences.
fn edge_curve(b: &Brep, e: EdgeId) -> Result<&Curve> {
    b.edge(e)?
        .curve
        .as_ref()
        .ok_or_else(|| null("edge without curve"))
}

// ---- unported callees ---------------------------------------------------------------------

/// The handles of the UV line classifications of [`calculate_an_internal_point`]: the
/// face, its surface, the UV line and the face's boundary topology and curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UvLineHandle {
    Face,
    Surface,
    Line,
    Vertex(VertexId),
    Edge(EdgeId),
    Vertexuse(VertexuseId),
    Edgeuse(EdgeuseId),
    EdgeCurve(EdgeId),
    Trim(EdgeuseId),
}

impl ClassObject for UvLineHandle {
    fn class_kind(&self) -> ClassObjectKind {
        match self {
            Self::Face => ClassObjectKind::Face,
            Self::Surface => ClassObjectKind::Surface,
            Self::Line | Self::EdgeCurve(_) | Self::Trim(_) => ClassObjectKind::Curve,
            Self::Vertex(_) => ClassObjectKind::Vertex,
            Self::Edge(_) => ClassObjectKind::Edge,
            Self::Vertexuse(_) => ClassObjectKind::Vertexuse,
            Self::Edgeuse(_) => ClassObjectKind::Edgeuse,
        }
    }
}

/// The UV line `sm_FaceClassifyUVLine` made last (`sCurveClassification.GetCurve()`),
/// and the face `f` of `b` whose objects the other handles name.
pub(crate) struct UvLineObjects<B> {
    b: B,
    f: FaceId,
    line: Option<Curve>,
    resolve_topology: bool,
}

impl<B> UvLineObjects<B> {
    /// The objects of face `f` of `b` (`&Brep`, or `&mut Brep` to classify in place),
    /// before `sm_FaceClassifyUVLine` makes its line (also used by
    /// `topology::face::p4`'s `GlobalLineIntersect`).
    pub(crate) const fn new(b: B, f: FaceId) -> Self {
        Self {
            b,
            f,
            line: None,
            resolve_topology: true,
        }
    }
}

impl<B: FaceBrep> ClassGeometry<UvLineHandle> for UvLineObjects<B> {
    fn curve(&self, o: UvLineHandle) -> Option<&Curve> {
        match o {
            UvLineHandle::Line => self.line.as_ref(),
            UvLineHandle::EdgeCurve(e) => self.b.brep().edge(e).ok()?.curve.as_ref(),
            UvLineHandle::Trim(eu) => eu1::uv_trim_curve(self.b.brep(), eu).ok()?.0,
            _ => None,
        }
    }
    fn surface(&self, o: UvLineHandle) -> Option<&Surface> {
        match o {
            UvLineHandle::Surface => self.b.brep().face(self.f).ok()?.surface.as_ref(),
            _ => None,
        }
    }
    fn volume(&self, _o: UvLineHandle) -> Option<&Volume> {
        None
    }
    fn point(&self, _o: UvLineHandle) -> Option<Point3> {
        None
    }
    fn classification_vertex_point(&self, o: UvLineHandle) -> Option<Point3> {
        match o {
            UvLineHandle::Vertex(v) => self.b.brep().vertex(v).ok().map(|v| v.point),
            _ => None,
        }
    }
    fn topology_zone_tol_3d(&self, o: UvLineHandle) -> Option<f64> {
        match o {
            UvLineHandle::Vertex(v) => self.b.brep().vertex(v).ok().map(|v| v.tolerance),
            UvLineHandle::Edge(e) => self.b.brep().edge(e).ok().map(|e| e.tolerance),
            UvLineHandle::Face => self.b.brep().face(self.f).ok().map(|f| f.tolerance),
            _ => None,
        }
    }
    fn topology_entity(&self, o: UvLineHandle) -> Option<(&Brep, EntityRef)> {
        if !self.resolve_topology {
            return None;
        }
        let e = match o {
            UvLineHandle::Face => EntityRef::Face(self.f),
            UvLineHandle::Vertex(v) => EntityRef::Vertex(v),
            UvLineHandle::Edge(e) => EntityRef::Edge(e),
            UvLineHandle::Vertexuse(vu) => EntityRef::Vertexuse(vu),
            UvLineHandle::Edgeuse(eu) => EntityRef::Edgeuse(eu),
            UvLineHandle::Surface
            | UvLineHandle::Line
            | UvLineHandle::EdgeCurve(_)
            | UvLineHandle::Trim(_) => return None,
        };
        Some((self.b.brep(), e))
    }
    fn topology_handle(&self, e: EntityRef) -> Option<UvLineHandle> {
        if !self.resolve_topology {
            return None;
        }
        match e {
            EntityRef::Face(f) if f == self.f => Some(UvLineHandle::Face),
            EntityRef::Vertex(v) => Some(UvLineHandle::Vertex(v)),
            EntityRef::Edge(e) => Some(UvLineHandle::Edge(e)),
            EntityRef::Vertexuse(vu) => Some(UvLineHandle::Vertexuse(vu)),
            EntityRef::Edgeuse(eu) => Some(UvLineHandle::Edgeuse(eu)),
            _ => None,
        }
    }
}

impl<B: FaceBrep> CurveOnClassifyObjects<UvLineHandle> for UvLineObjects<B> {
    fn face(&self, _f: FaceId) -> UvLineHandle {
        UvLineHandle::Face
    }
    fn vertex(&self, v: VertexId) -> UvLineHandle {
        UvLineHandle::Vertex(v)
    }
    fn edge(&self, e: EdgeId) -> UvLineHandle {
        UvLineHandle::Edge(e)
    }
    fn vertexuse(&self, vu: VertexuseId) -> UvLineHandle {
        UvLineHandle::Vertexuse(vu)
    }
    fn edgeuse(&self, eu: EdgeuseId) -> UvLineHandle {
        UvLineHandle::Edgeuse(eu)
    }
    fn edge_curve(&self, e: EdgeId) -> UvLineHandle {
        UvLineHandle::EdgeCurve(e)
    }
    fn trim_curve(&self, eu: EdgeuseId) -> UvLineHandle {
        UvLineHandle::Trim(eu)
    }
    fn face_surface(&self, _f: FaceId) -> Option<UvLineHandle> {
        // (calculate_an_internal_point returns before classifying without surface)
        Some(UvLineHandle::Surface)
    }
    fn loop_id(&self, _tgt_loop: UvLineHandle) -> Option<LoopId> {
        None
    }
}

impl<B: FaceBrep> qf3::ClassifyCurveObjects<UvLineHandle> for UvLineObjects<B> {
    fn set_classify_curves(
        &mut self,
        curve: Curve,
        _uv_curve: Option<Curve>,
    ) -> Result<(UvLineHandle, Option<UvLineHandle>)> {
        self.line = Some(curve);
        Ok((UvLineHandle::Line, None))
    }
}

impl ClassGeometryMut<UvLineHandle> for UvLineObjects<&mut Brep> {
    fn curve_mut(&mut self, _o: UvLineHandle) -> Option<&mut Curve> {
        // ClassifyFaceInterval does not edit the classified line
        None
    }
    fn topology_entity_mut(&mut self, o: UvLineHandle) -> Option<(&mut Brep, EntityRef)> {
        let (_, e) = self.topology_entity(o)?;
        Some((&mut *self.b, e))
    }
}

impl<B: FaceBrep> FaceBrep for UvLineObjects<B> {
    fn brep(&self) -> &Brep {
        self.b.brep()
    }
}

impl CurveOnClassifyBrep<UvLineHandle> for UvLineObjects<&mut Brep> {
    fn brep_mut(&mut self) -> &mut Brep {
        self.b
    }
}

/// The handles of a curve classification of face `f` (`SmFace::CurveOnClassify`): the
/// B-rep's topology (the face, its loops, edges, vertices and their uses), the face's
/// surface, and the classified curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassHandle {
    /// A face.
    Face(FaceId),
    /// A vertex.
    Vertex(VertexId),
    /// A loop.
    Loop(LoopId),
    /// An edge.
    Edge(EdgeId),
    /// A face use.
    Faceuse(FaceuseId),
    /// An edge use.
    Edgeuse(EdgeuseId),
    /// A vertex use.
    Vertexuse(VertexuseId),
    /// The surface of a face.
    Surface(FaceId),
    /// The 3D curve of an edge.
    EdgeCurve(EdgeId),
    /// The trim curve stored on an edge use.
    Trim(EdgeuseId),
    /// The classified curve (and its UV curve: upstream passes the same curve for both).
    Curve,
}

impl ClassObject for ClassHandle {
    fn class_kind(&self) -> ClassObjectKind {
        match self {
            Self::Face(_) => ClassObjectKind::Face,
            Self::Vertex(_) => ClassObjectKind::Vertex,
            Self::Loop(_) => ClassObjectKind::Loop,
            Self::Edge(_) => ClassObjectKind::Edge,
            Self::Faceuse(_) => ClassObjectKind::Faceuse,
            Self::Edgeuse(_) => ClassObjectKind::Edgeuse,
            Self::Vertexuse(_) => ClassObjectKind::Vertexuse,
            Self::Surface(_) => ClassObjectKind::Surface,
            Self::EdgeCurve(_) | Self::Trim(_) | Self::Curve => ClassObjectKind::Curve,
        }
    }
}

/// The objects behind the [`ClassHandle`]s of one `CurveOnClassify` call over the
/// face's B-rep `B` (`&Brep` for the snapshot entry, `&mut Brep` to classify in place).
struct FaceClassify<'c, B> {
    /// The B-rep of the face.
    brep: B,
    /// The classified curve.
    curve: &'c Curve,
}

/// [`FaceClassify`] over a shared B-rep (the `curve_on_classify_cached` snapshot entry).
type FaceClassifyObjects<'c> = FaceClassify<'c, &'c Brep>;

impl<B: FaceBrep> CurveOnClassifyObjects<ClassHandle> for FaceClassify<'_, B> {
    fn face(&self, f: FaceId) -> ClassHandle {
        ClassHandle::Face(f)
    }
    fn vertex(&self, v: VertexId) -> ClassHandle {
        ClassHandle::Vertex(v)
    }
    fn face_surface(&self, f: FaceId) -> Option<ClassHandle> {
        self.brep
            .brep()
            .face(f)
            .ok()
            .and_then(|r| r.surface.as_ref())
            .map(|_| ClassHandle::Surface(f))
    }
    fn edge(&self, e: EdgeId) -> ClassHandle {
        ClassHandle::Edge(e)
    }
    fn vertexuse(&self, vu: VertexuseId) -> ClassHandle {
        ClassHandle::Vertexuse(vu)
    }
    fn edgeuse(&self, eu: EdgeuseId) -> ClassHandle {
        ClassHandle::Edgeuse(eu)
    }
    fn edge_curve(&self, e: EdgeId) -> ClassHandle {
        ClassHandle::EdgeCurve(e)
    }
    fn trim_curve(&self, eu: EdgeuseId) -> ClassHandle {
        ClassHandle::Trim(eu)
    }
    fn loop_id(&self, tgt_loop: ClassHandle) -> Option<LoopId> {
        match tgt_loop {
            ClassHandle::Loop(l) => Some(l),
            _ => None,
        }
    }
}

impl<B: FaceBrep> ClassGeometry<ClassHandle> for FaceClassify<'_, B> {
    fn classification_vertex_point(&self, o: ClassHandle) -> Option<Point3> {
        match o {
            ClassHandle::Vertex(v) => self.brep.brep().vertex(v).ok().map(|v| v.point),
            _ => None,
        }
    }
    fn topology_zone_tol_3d(&self, o: ClassHandle) -> Option<f64> {
        match o {
            ClassHandle::Vertex(v) => self.brep.brep().vertex(v).ok().map(|v| v.tolerance),
            ClassHandle::Face(f) => self.brep.brep().face(f).ok().map(|f| f.tolerance),
            ClassHandle::Edge(e) => self.brep.brep().edge(e).ok().map(|e| e.tolerance),
            _ => None,
        }
    }
    fn curve(&self, o: ClassHandle) -> Option<&Curve> {
        match o {
            ClassHandle::Curve => Some(self.curve),
            ClassHandle::EdgeCurve(e) => self.brep.brep().edge(e).ok()?.curve.as_ref(),
            ClassHandle::Trim(eu) => eu1::uv_trim_curve(self.brep.brep(), eu).ok()?.0,
            _ => None,
        }
    }
    fn surface(&self, o: ClassHandle) -> Option<&Surface> {
        match o {
            ClassHandle::Surface(f) => self
                .brep
                .brep()
                .face(f)
                .ok()
                .and_then(|r| r.surface.as_ref()),
            _ => None,
        }
    }
    fn volume(&self, _o: ClassHandle) -> Option<&Volume> {
        None
    }
    fn point(&self, _o: ClassHandle) -> Option<Point3> {
        None
    }
    fn topology_entity(&self, o: ClassHandle) -> Option<(&Brep, EntityRef)> {
        let e = match o {
            ClassHandle::Face(f) => EntityRef::Face(f),
            ClassHandle::Vertex(v) => EntityRef::Vertex(v),
            ClassHandle::Loop(l) => EntityRef::Loop(l),
            ClassHandle::Edge(e) => EntityRef::Edge(e),
            ClassHandle::Faceuse(fu) => EntityRef::Faceuse(fu),
            ClassHandle::Edgeuse(eu) => EntityRef::Edgeuse(eu),
            ClassHandle::Vertexuse(vu) => EntityRef::Vertexuse(vu),
            ClassHandle::Surface(_)
            | ClassHandle::EdgeCurve(_)
            | ClassHandle::Trim(_)
            | ClassHandle::Curve => return None,
        };
        Some((self.brep.brep(), e))
    }
    fn topology_handle(&self, e: EntityRef) -> Option<ClassHandle> {
        match e {
            EntityRef::Face(f) => Some(ClassHandle::Face(f)),
            EntityRef::Vertex(v) => Some(ClassHandle::Vertex(v)),
            EntityRef::Loop(l) => Some(ClassHandle::Loop(l)),
            EntityRef::Edge(e) => Some(ClassHandle::Edge(e)),
            EntityRef::Faceuse(fu) => Some(ClassHandle::Faceuse(fu)),
            EntityRef::Edgeuse(eu) => Some(ClassHandle::Edgeuse(eu)),
            EntityRef::Vertexuse(vu) => Some(ClassHandle::Vertexuse(vu)),
            _ => None,
        }
    }
}

impl ClassGeometryMut<ClassHandle> for FaceClassify<'_, &mut Brep> {
    fn curve_mut(&mut self, _o: ClassHandle) -> Option<&mut Curve> {
        // the classified curve is the caller's (read-only); ClassifyFaceInterval does
        // not edit it
        None
    }
    fn topology_entity_mut(&mut self, o: ClassHandle) -> Option<(&mut Brep, EntityRef)> {
        let (_, e) = self.topology_entity(o)?;
        Some((&mut *self.brep, e))
    }
}

impl<B: FaceBrep> FaceBrep for FaceClassify<'_, B> {
    fn brep(&self) -> &Brep {
        self.brep.brep()
    }
}

impl CurveOnClassifyBrep<ClassHandle> for FaceClassify<'_, &mut Brep> {
    fn brep_mut(&mut self) -> &mut Brep {
        self.brep
    }
}

/// `SmCurveClassification(curve, curve->GetNaturalInterval(), uv_curve, tol, data_size,
/// data, FALSE, TRUE, surface)` (the UV curve, when given, is the curve itself; the surface
/// is the face's), followed by `SER(CurveOnClassify(TRUE, classification))` of face `f`:
/// the intervals.
#[allow(clippy::too_many_arguments)] // upstream's constructor arguments
fn classify_curve_on_face(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    curve: &Curve,
    with_uv_curve: bool,
    tol: f64,
    data_size: usize,
) -> Result<Vec<CurveInterval<ClassHandle>>> {
    let mut cache = CurveOnClassifyCache::default();
    classify_curve_on_face_cached(k, b, f, curve, with_uv_curve, tol, data_size, &mut cache)
}

/// [`classify_curve_on_face`] on the caller's B-rep in place
/// ([`curve_on_classify_mut`]): the UV trim curves (with their edge tolerance growth),
/// gap caches and trimmed surface cache the classification makes stay on `b`, as
/// upstream's `const` `CurveOnClassify` leaves them, also when it fails.
fn classify_curve_on_face_in_place(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    curve: &Curve,
    with_uv_curve: bool,
    tol: f64,
    data_size: usize,
) -> Result<Vec<CurveInterval<ClassHandle>>> {
    let mut objects = FaceClassify { brep: b, curve };
    let init = classification_init(k, &objects, f, curve, with_uv_curve, tol, data_size);
    let mut classification = CurveClassification::with_curve(k, &init)?;
    // bHasBigGaps, bDoCheck3d: FALSE; bUVSpaceOkay: TRUE (the defaults)
    curve_on_classify_mut(
        k,
        f,
        &mut objects,
        true,
        &mut classification,
        false,
        false,
        true,
    )?;
    Ok(classification.intervals().to_vec())
}

/// [`classify_curve_on_face_in_place`] of a UV curve (`with_uv_curve`, no data) told whether
/// the face has a seam ([`crate::query::face::p2::face_has_seam`]; `None`: not known, every
/// vertex and edge is asked as before), as [`crate::query::face::p2::curve_on_classify_mut_with_seams`].
fn classify_curve_on_face_in_place_with_seams(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    curve: &Curve,
    tol: f64,
    face_has_seam: Option<bool>,
) -> Result<Vec<CurveInterval<ClassHandle>>> {
    let mut objects = FaceClassify { brep: b, curve };
    let init = classification_init(k, &objects, f, curve, true, tol, 0);
    let mut classification = CurveClassification::with_curve(k, &init)?;
    // bHasBigGaps, bDoCheck3d: FALSE; bUVSpaceOkay: TRUE (the defaults)
    crate::query::face::p2::curve_on_classify_mut_with_seams(
        k,
        f,
        &mut objects,
        true,
        &mut classification,
        false,
        false,
        true,
        face_has_seam,
    )?;
    Ok(classification.intervals().to_vec())
}

/// `SmCurveClassification(curve, curve->GetNaturalInterval(), uv_curve, tol, data_size,
/// data, FALSE, TRUE, this->GetSurface())`.
fn classification_init<B: FaceBrep>(
    k: &Kernel,
    objects: &FaceClassify<'_, B>,
    f: FaceId,
    curve: &Curve,
    with_uv_curve: bool,
    tol: f64,
    data_size: usize,
) -> ClassificationInit<ClassHandle> {
    ClassificationInit {
        curve: Some(ClassHandle::Curve),
        interval: curve.natural_interval(),
        uv_curve: with_uv_curve.then_some(ClassHandle::Curve),
        src_zone_tol_3d: zone_tol3d(k, tol),
        opt_data_size: data_size,
        is_curve_owned: false,
        is_curve_current: true,
        // this->GetSurface()
        surface1: CurveOnClassifyObjects::face_surface(objects, f),
        surface2: None,
        uv_curve2: None,
        ti: None,
    }
}

#[allow(clippy::too_many_arguments)] // upstream's constructor arguments
fn classify_curve_on_face_cached(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    curve: &Curve,
    with_uv_curve: bool,
    tol: f64,
    data_size: usize,
    cache: &mut CurveOnClassifyCache,
) -> Result<Vec<CurveInterval<ClassHandle>>> {
    let objects = FaceClassifyObjects { brep: b, curve };
    let init = classification_init(k, &objects, f, curve, with_uv_curve, tol, data_size);
    let mut classification = CurveClassification::with_curve(k, &init)?;
    // bHasBigGaps, bDoCheck3d: FALSE; bUVSpaceOkay: TRUE (the defaults)
    curve_on_classify_cached(
        k,
        b,
        f,
        &objects,
        true,
        &mut classification,
        false,
        false,
        true,
        cache,
    )?;
    Ok(classification.intervals().to_vec())
}

/// Classifies an explicit edge interval for the B-rep coincidence validator, on the
/// caller's B-rep in place ([`curve_on_classify_mut`]): the classification keeps the
/// caller's interval, and the trim/gap updates it makes stay on `b`, including those
/// made before a failed status.
pub(crate) fn classify_interval_on_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    curve: &Curve,
    interval: Extent1d,
    tol: f64,
) -> Result<Vec<PointClassType>> {
    let mut objects = FaceClassify { brep: b, curve };
    let init = ClassificationInit {
        curve: Some(ClassHandle::Curve),
        interval,
        uv_curve: None,
        src_zone_tol_3d: zone_tol3d(k, tol),
        opt_data_size: 0,
        is_curve_owned: false,
        is_curve_current: true,
        surface1: None,
        surface2: None,
        uv_curve2: None,
        ti: None,
    };
    let mut classification = CurveClassification::with_curve(k, &init)?;
    let result = curve_on_classify_mut(
        k,
        f,
        &mut objects,
        true,
        &mut classification,
        false,
        false,
        true,
    );
    if let Err(error) = result {
        if error.is_unported_or_cancelled() {
            return Err(error);
        }
    }
    Ok(classification
        .intervals()
        .iter()
        .map(|i| i.mid.point_class())
        .collect())
}

/// One interval of [`classify_free_curve_on_face`]: its parameter interval, the class of
/// its interior, and the class of each end with the edge it lies on (`None` off an edge).
#[derive(Debug, Clone, Copy)]
pub struct FaceCurveRun {
    /// `m_vInterval`.
    pub interval: Extent1d,
    /// `m_vStart`'s class and edge.
    pub start: (PointClassType, Option<EdgeId>),
    /// Parameter on the classified start edge, when there is one.
    pub start_edge_param: Option<f64>,
    /// `m_vMid`'s class.
    pub mid: PointClassType,
    /// `m_vEnd`'s class and edge.
    pub end: (PointClassType, Option<EdgeId>),
    /// Parameter on the classified end edge, when there is one.
    pub end_edge_param: Option<f64>,
    /// The vertex the start is classified at, when it is.
    pub start_vertex: Option<VertexId>,
    /// The vertex the end is classified at, when it is.
    pub end_vertex: Option<VertexId>,
}

/// `SmCurveClassification sClass(&crCurve, interval, NULL, dTol)` followed by
/// `SER(face.CurveOnClassify(TRUE, sClass, bHasBigGaps))`, on the caller's B-rep in place
/// ([`curve_on_classify_mut`]: the UV trim curves, gap caches and trimmed surface cache the
/// classification makes stay on `b`, as upstream's `const` call leaves them): the
/// intervals, each end with the edge it lies on.
///
/// # Errors
///
/// Those of [`curve_on_classify_mut`].
pub fn classify_free_curve_on_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    curve: &Curve,
    interval: Extent1d,
    tol: f64,
    has_big_gaps: bool,
) -> Result<Vec<FaceCurveRun>> {
    let mut objects = FaceClassify { brep: b, curve };
    let init = ClassificationInit {
        curve: Some(ClassHandle::Curve),
        interval,
        uv_curve: None,
        src_zone_tol_3d: zone_tol3d(k, tol),
        opt_data_size: 0,
        is_curve_owned: false,
        is_curve_current: true,
        surface1: None,
        surface2: None,
        uv_curve2: None,
        ti: None,
    };
    let mut classification = CurveClassification::with_curve(k, &init)?;
    curve_on_classify_mut(
        k,
        f,
        &mut objects,
        true,
        &mut classification,
        has_big_gaps,
        false,
        true,
    )?;
    let edge_of = |o: Option<ClassHandle>| match o {
        Some(ClassHandle::Edge(e)) => Some(e),
        _ => None,
    };
    let vertex_of = |o: Option<ClassHandle>| match o {
        Some(ClassHandle::Vertex(v)) => Some(v),
        _ => None,
    };
    Ok(classification
        .intervals()
        .iter()
        .map(|i| FaceCurveRun {
            start_vertex: vertex_of(i.start.object()),
            end_vertex: vertex_of(i.end.object()),
            interval: i.interval,
            start: (i.start.point_class(), edge_of(i.start.object())),
            start_edge_param: edge_of(i.start.object()).map(|_| i.start.t_param()),
            mid: i.mid.point_class(),
            end: (i.end.point_class(), edge_of(i.end.object())),
            end_edge_param: edge_of(i.end.object()).map(|_| i.end.t_param()),
        })
        .collect())
}

/// `SmFace::CalculateUVDomainFromUVTrimCurves(rTrimUVDomain)` (unit `topology.face_p1`),
/// on the caller's B-rep: the UV trim curves the call makes (a cache upstream fills
/// through a `const` method) stay on it.
fn calculate_uv_domain_from_uv_trim_curves(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
) -> Result<Extent2d> {
    crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves(k, b, f, true, false, false)
        .map(|r| r.domain)
}

/// `pEU->NormalizedEvaluate(dT, TRUE, rUV)` (UV evaluation).
fn normalized_evaluate_uv(k: &Kernel, b: &mut Brep, eu: EdgeuseId, t: f64) -> Result<Point3> {
    Ok(eu3::normalized_evaluate(k, b, eu, t, true, false, true)?.point)
}

/// `pEU->GetOrCreateUVTrimCurve(rpUVCurve)` (its status is ignored upstream and passed
/// on by the fork; the curve is then dereferenced).
fn get_or_create_uv_trim_curve(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<Curve> {
    let fetch = eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?;
    fetch.status?;
    eu1::uv_trim_curve(b, eu)?
        .0
        .cloned()
        .ok_or_else(|| null("CreateCurvesFromFace: edge use without UV trim curve"))
}

/// `pSurf->IsSingularity(uv, eDir, dTol3d, TRUE)` (virtual: the plane override, the
/// base body otherwise).
fn is_singularity(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    tol: f64,
) -> Result<(bool, SurfParamType)> {
    match surface.kind() {
        SurfaceKind::Plane(p) => Ok(p.is_singularity()),

        SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::BSpline(_)
        | SurfaceKind::ProceduralBlend(_)
        | SurfaceKind::BallPatch(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_)
        | SurfaceKind::OffsetSurface(_) => {
            // bPtTestOnly = TRUE, as upstream passes it
            let r = surface.is_singularity(k, uv, tol, true)?;
            Ok((r.singular, r.direction))
        }
    }
}

/// `SmOffsetSurface(dOffset, rSurface).EvaluateSimple(uv, 1, 1, TRUE, TRUE, TRUE, ..)`:
/// a temporary offset (not owning, default singularities, so its constructor runs the
/// surface's `IsPeriodic` and `GetSingularities`) over an exact evaluation copy of
/// `surface` that keeps its owner (upstream shares it; [`Surface`]'s `Clone` would run
/// the copy constructor's knot fix-up).
fn offset_evaluate_simple(
    k: &Kernel,
    surface: &Surface,
    offset: f64,
    uv: Point2,
    flags: EvaluateFlags,
) -> Result<Vec<Vec<Vec3>>> {
    let off = OffsetSurface::new(
        k,
        offset,
        surface.clone_for_evaluation()?,
        false,
        SS_UNKNOWN,
    )?;
    off.evaluate_simple(k, uv, 1, 1, flags)
}

/// `EvaluateSimple(.., TRUE, TRUE, TRUE, ..)`: from the left, upper half.
const fn simple_flags() -> EvaluateFlags {
    EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: true,
    }
}

/// Copies an evaluation into the caller's first-derivative block (entries it does not
/// have keep their values).
fn copy_block(pv: &mut [[Vec3; 2]; 2], r: &[Vec<Vec3>]) {
    for (ii, row) in pv.iter_mut().enumerate() {
        for (jj, slot) in row.iter_mut().enumerate() {
            if let Some(v) = r.get(ii).and_then(|x| x.get(jj)) {
                *slot = *v;
            }
        }
    }
}

/// `SmODEIntegrator(eval).RungeKuttaODEIntegrate(dY, x1, x2, eps, h1, 0, .., pYScale)`.
fn runge_kutta_ode_integrate(
    eval: &OdeIsoCurveLength<'_>,
    y: &mut [f64],
    x1: f64,
    x2: f64,
    eps: f64,
    h1: f64,
    y_scale: &[f64],
) -> Result<()> {
    let mut scratch = vec![0.0; y.len() + 1];
    let mut eval_calls = 0u64;
    crate::mass::integrator::OdeIntegrator::default().integrate(
        y,
        x1,
        x2,
        crate::mass::integrator::OdeOptions {
            accuracy: eps,
            initial_step: h1,
            minimum_step: 0.0,
            scale: Some(y_scale),
            quadrature: true,
            rounding: None,
            rate: None,
        },
        |t, _, dy| {
            eval_calls += 1;
            if (eval_calls & 63) == 1 {
                eval.kernel.check_cancelled(OP)?;
            }
            eval.evaluate(t, &mut scratch)?;
            for (d, v) in dy.iter_mut().zip(scratch.iter().skip(1)) {
                *d = *v;
            }
            Ok(())
        },
    )?;
    Ok(())
}

// ---- static helpers of loop orientation ---------------------------------------------------

/// `sm_CheckSeamCrossing`: when the step from `uv1` to `uv2` jumps more than 90% of a
/// closed direction's period of `domain`, moves `uv1` into `uv2`'s period and adds the
/// period (with the sign of the jump's opposite) to `param_shift`. Returns whether a
/// seam was crossed: `false` for a surface closed in neither direction (upstream
/// returns `SM_SUCCESS` there, `true` as an `SmBoolean`; WR-87).
pub fn check_seam_crossing(
    uv1: &mut Point2,
    uv2: Point2,
    domain: &Extent2d,
    closed_u: bool,
    closed_v: bool,
    param_shift: &mut Vec2,
) -> bool {
    let mut ret = false;

    if !closed_u && !closed_v {
        // nothing can be crossed (upstream returns SM_SUCCESS as an SmBoolean, WR-87)
        return false;
    }

    if closed_u {
        let ivl = domain.u_interval();
        let period = ivl.length();
        let jump = uv2.x - uv1.x;

        // The caller is stepping along the curve in 0.05 increments.
        if jump.abs() > 0.90 * period {
            if uv2.x < uv1.x {
                // Jumped from high end to low.
                param_shift.x += period;
                uv1.x -= period; // Bring prev pt into same period as curr pt.
            } else {
                // Jumped from low end to high.
                param_shift.x -= period;
                uv1.x += period;
            }
            ret = true;
        }
    }

    if closed_v {
        let ivl = domain.v_interval();
        let period = ivl.length();
        let jump = uv2.y - uv1.y;

        // The caller is stepping along the curve in 0.05 increments.
        if jump.abs() > 0.90 * period {
            if uv2.y < uv1.y {
                // Jumped from high end to low.
                param_shift.y += period;
                uv1.y -= period;
            } else {
                // Jumped from low end to high.
                param_shift.y -= period;
                uv1.y += period;
            }
            ret = true;
        }
    }

    ret
}

/// The result of [`are_connected`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Connection {
    /// The end of the first edge use meets the start of the second.
    pub connected: bool,
    /// `pOptOnSingularity`: both ends lie on a singularity (with a gap above the UV
    /// tolerance).
    pub on_singularity: bool,
    /// `pOptCrossesMissingSeam`: the gap spans a missing seam.
    pub crosses_missing_seam: bool,
}

/// `sm_AreConnected`: whether the end of `eu1` (the start of its mate) meets the start
/// of `eu2` in UV space within the end vertex's tolerance mapped to UV; with
/// `singularity_ok` a gap along a singular boundary both ends lie on also connects,
/// with `crosses_missing_seam_ok` a gap of one period of a closed direction (upstream
/// defaults `TRUE` and `FALSE`).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a
/// missing mate, vertex use, vertex, face or surface (upstream dereferences them); those
/// of the surface queries.
pub fn are_connected(
    k: &Kernel,
    b: &mut Brep,
    eu1: EdgeuseId,
    eu2: EdgeuseId,
    singularity_ok: bool,
    crosses_missing_seam_ok: bool,
) -> Result<Connection> {
    // init output
    let mut out = Connection::default();

    // Get end of pEU1 and start of pEU2.
    let mate = eu1::mate(b, eu1)?.ok_or_else(|| null("AreConnected: edge use without mate"))?;
    let vu1 =
        eu1::vertexuse(b, mate)?.ok_or_else(|| null("AreConnected: mate without vertex use"))?;
    let vu2 =
        eu1::vertexuse(b, eu2)?.ok_or_else(|| null("AreConnected: edge use without vertex use"))?;

    // FALSE = don't make UVTrimCurve, if missing use GlobalSolve (statuses ignored
    // upstream; ends whose UV points cannot be computed are not shown connected, as the
    // fork, tangency-labs/smlib 6997962)
    let Some(uv1) = ignored(vu1::compute_uv_point(k, b, vu1, false))? else {
        return Ok(out);
    };
    let Some(uv2) = ignored(vu1::compute_uv_point(k, b, vu2, false))? else {
        return Ok(out);
    };
    let gap_u = (uv2.x - uv1.x).abs();
    let gap_v = (uv2.y - uv1.y).abs();

    let f = eu1::face(b, eu1)?.ok_or_else(|| null("AreConnected: edge use without face"))?;
    let v1 = vu1::vertex(b, vu1)?.ok_or_else(|| null("AreConnected: vertex use without vertex"))?;
    let tol_3d = b.vertex(v1)?.tolerance;
    let surf = surface_deref(b, f)?;
    let uv_tol = map_to_2d(k, tol_3d, uv1, surf)?;

    if uv1.distance(uv2) < uv_tol {
        out.connected = true;
        return Ok(out);
    }

    // when gaps across singularities are allowed
    if singularity_ok {
        let (on_1, dir_1) = is_singularity(k, surf, uv1, tol_3d)?;
        let (on_2, dir_2) = is_singularity(k, surf, uv2, tol_3d)?;

        // both ends are on a singularity
        if on_1 && on_2 {
            out.on_singularity = true;
            let u_like = |d: SurfParamType| d == SurfParamType::U || d == SurfParamType::Both;
            let v_like = |d: SurfParamType| d == SurfParamType::V || d == SurfParamType::Both;

            // check for a properly oriented singularity at the gap
            if dir_1 == SurfParamType::Both && dir_2 == SurfParamType::Both {
                out.connected = true;
                return Ok(out);
            } else if u_like(dir_1) && u_like(dir_2) {
                if gap_v < uv_tol {
                    out.connected = true;
                    return Ok(out);
                }
            } else if v_like(dir_1) && v_like(dir_2) && gap_u < uv_tol {
                out.connected = true;
                return Ok(out);
            }
        }
    }

    // when gaps across MissingSeams are allowed
    if crosses_missing_seam_ok {
        // check for a properly oriented seam gap
        let domain = surf.natural_uv_domain_with_nurb(k)?;
        let (closed_u, _) = surf.is_closed(k, &domain, SurfParamType::U, Some(uv_tol), false)?;
        let (closed_v, _) = surf.is_closed(k, &domain, SurfParamType::V, Some(uv_tol), false)?;

        // when surface is closed
        let crossed = if closed_u && closed_v {
            (gap_u < uv_tol || (gap_u - domain.x_length()).abs() < uv_tol)
                && (gap_v < uv_tol || (gap_v - domain.y_length()).abs() < uv_tol)
        } else if closed_u {
            (gap_u - domain.x_length()).abs() < uv_tol && gap_v < uv_tol
        } else if closed_v {
            (gap_v - domain.y_length()).abs() < uv_tol && gap_u < uv_tol
        } else {
            false
        };
        if crossed {
            out.crosses_missing_seam = true;
            out.connected = true;
            return Ok(out);
        }
    }

    // all done
    Ok(out)
}

/// The result of [`review_start_and_stop_on_seam_crv_classifies`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeamCrvReview<O> {
    /// `rpFirstPtClassify != NULL`: the first interval's start classification is kept
    /// (it was not a false edge classification).
    pub first_kept: bool,
    /// `rpLastPtClassify != NULL`: the last interval's end classification is kept.
    pub last_kept: bool,
    /// `rpEdgeFirstSide`: the edge use bounding the first end.
    pub edge_first_side: Option<O>,
    /// `rpEdgeLastSide`: the edge use bounding the last end.
    pub edge_last_side: Option<O>,
    /// `lFalseEdgeClassifyCnt`: end classifications changed from edge to unknown.
    pub false_edge_classify_cnt: u64,
}

/// `sms_ReviewStartAndStopOnSeamCrvClassifies`: finds the edge uses bounding the two
/// ends of a seam curve classification; an end classified to an edge with no bounding
/// edge use of this face becomes [`PointClassType::Unknown`] (no object).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an empty classification; those of
/// `SmCurveInterval::GetIvlBound_EdgeuseObj`.
pub fn review_start_and_stop_on_seam_crv_classifies<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    classification: &mut CurveClassification<O>,
) -> Result<SeamCrvReview<O>> {
    // locals
    let size = classification.size();
    let last = size
        .checked_sub(1)
        .ok_or_else(|| null("ReviewStartAndStopOnSeamCrvClassifies: empty classification"))?;

    // init output
    let edge_first_side = classification.ivl_bound_edgeuse_obj(k, geometry, 0, true)?;
    let edge_last_side = classification.ivl_bound_edgeuse_obj(k, geometry, last, false)?;
    let mut out = SeamCrvReview {
        first_kept: true,
        last_kept: true,
        edge_first_side,
        edge_last_side,
        false_edge_classify_cnt: 0,
    };

    // check 1st ClassifyCrv End for error - classified to an edge but not using that edge side
    let first = &mut classification.at_mut(0)?.start;
    if first.point_class() == PointClassType::Edge && edge_first_side.is_none() {
        // remove the false CrvClassification EndPt SM_PC_EDGE classification
        first.set_class_object(PointClassType::Unknown, None);
        out.first_kept = false;
        out.false_edge_classify_cnt += 1;
    }

    // check last ClassifyCrv End
    let end = &mut classification.at_mut(last)?.end;
    if end.point_class() == PointClassType::Edge && edge_last_side.is_none() {
        end.set_class_object(PointClassType::Unknown, None);
        out.last_kept = false;
        out.false_edge_classify_cnt += 1;
    }

    // all done
    Ok(out)
}

// ---- interior points ----------------------------------------------------------------------

/// `CalculateAnInternalPoint`: a point of the face inside its boundaries, found by
/// classifying 20 constant-V then 20 constant-U UV lines across the face's UV domain
/// and evaluating the first interior interval at 45% of its range.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; `SM_ERR` (upstream: output `(0, 0, 0)`)
/// without surface, for a surface without owner, and when no line meets the face
/// interior; [`SolidError::Unported`] from the line classification.
pub fn calculate_an_internal_point(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Point3> {
    internal_point(k, b, f)
}

/// [`calculate_an_internal_point`] for a caller that holds only `&Brep`
/// (`query::api_queries`' `sm_CountContainedSamples`, whose sample B-rep is borrowed
/// next to the classified target): the line classifications run on a private copy of
/// the B-rep ([`qf3::face_classify_uv_line`]), so their lazy edits are dropped.
///
/// # Errors
///
/// As [`calculate_an_internal_point`].
pub(crate) fn calculate_an_internal_point_snapshot(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
) -> Result<Point3> {
    internal_point(k, b, f)
}

/// The B-rep forms the face queries `CalculateAnInternalPoint` and
/// `CreateCurvesByTrimming` classify on: `&mut Brep` in place
/// ([`curve_on_classify_mut`]), `&Brep` on the classification's snapshot.
trait QueryBrep: FaceBrep + Sized {
    /// `sm_FaceClassifyUVLine` of face `f` with `objects`.
    #[allow(clippy::too_many_arguments)] // sm_FaceClassifyUVLine's arguments
    fn classify_uv_line(
        k: &Kernel,
        f: FaceId,
        objects: &mut UvLineObjects<Self>,
        start: Point2,
        end: Point2,
        src_zone_tol_3d: f64,
        cc: &mut CurveClassification<UvLineHandle>,
    ) -> Result<()>;

    /// The box of face `f`'s UV trim curves within its surface's domain
    /// ([`calculate_uv_domain_from_uv_trim_curves`]).
    fn trimmed_uv_domain(
        k: &Kernel,
        f: FaceId,
        objects: &mut UvLineObjects<Self>,
    ) -> Result<Extent2d>;

    /// [`classify_curve_on_face`] of face `f`.
    #[allow(clippy::too_many_arguments)] // upstream's constructor arguments
    fn classify_curve(
        &mut self,
        k: &Kernel,
        f: FaceId,
        curve: &Curve,
        with_uv_curve: bool,
        tol: f64,
        data_size: usize,
    ) -> Result<Vec<CurveInterval<ClassHandle>>>;
}

impl QueryBrep for &Brep {
    fn classify_uv_line(
        k: &Kernel,
        f: FaceId,
        objects: &mut UvLineObjects<Self>,
        start: Point2,
        end: Point2,
        src_zone_tol_3d: f64,
        cc: &mut CurveClassification<UvLineHandle>,
    ) -> Result<()> {
        let b = objects.b;
        qf3::face_classify_uv_line(k, b, f, objects, start, end, src_zone_tol_3d, cc)
    }

    fn trimmed_uv_domain(
        k: &Kernel,
        f: FaceId,
        objects: &mut UvLineObjects<Self>,
    ) -> Result<Extent2d> {
        // the UV trim curves the call makes stay on a copy, as the classification's do
        let mut copy = objects.b.clone_for_query();
        calculate_uv_domain_from_uv_trim_curves(k, &mut copy, f)
    }

    fn classify_curve(
        &mut self,
        k: &Kernel,
        f: FaceId,
        curve: &Curve,
        with_uv_curve: bool,
        tol: f64,
        data_size: usize,
    ) -> Result<Vec<CurveInterval<ClassHandle>>> {
        classify_curve_on_face(k, self, f, curve, with_uv_curve, tol, data_size)
    }
}

impl QueryBrep for &mut Brep {
    fn classify_uv_line(
        k: &Kernel,
        f: FaceId,
        objects: &mut UvLineObjects<Self>,
        start: Point2,
        end: Point2,
        src_zone_tol_3d: f64,
        cc: &mut CurveClassification<UvLineHandle>,
    ) -> Result<()> {
        qf3::face_classify_uv_line_mut(k, f, objects, start, end, src_zone_tol_3d, cc)
    }

    fn trimmed_uv_domain(
        k: &Kernel,
        f: FaceId,
        objects: &mut UvLineObjects<Self>,
    ) -> Result<Extent2d> {
        calculate_uv_domain_from_uv_trim_curves(k, objects.b, f)
    }

    fn classify_curve(
        &mut self,
        k: &Kernel,
        f: FaceId,
        curve: &Curve,
        with_uv_curve: bool,
        tol: f64,
        data_size: usize,
    ) -> Result<Vec<CurveInterval<ClassHandle>>> {
        classify_curve_on_face_in_place(k, self, f, curve, with_uv_curve, tol, data_size)
    }
}

/// `CalculateAnInternalPoint` on `b` (see [`QueryBrep`]).
fn internal_point<B: QueryBrep>(k: &Kernel, b: B, f: FaceId) -> Result<Point3> {
    interior_line_points(k, b, f, &[0.45], true)?
        .into_iter()
        .next()
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::NoInteriorPoint))
}

/// Points inside face `f`, one in every interior interval of `CalculateAnInternalPoint`'s
/// 20 constant-V then 20 constant-U UV lines, each at the fraction `at` of its interval: the
/// first only when `first_only` (that routine's point). When no line over the face's UV domain
/// meets it inside, the lines are spread over the box of its trim curves instead (not upstream).
/// A face no line meets inside then gives none.
///
/// # Errors
///
/// As [`calculate_an_internal_point`], but for a face with no interior interval.
pub fn interior_line_samples(k: &Kernel, b: &mut Brep, f: FaceId, at: f64) -> Result<Vec<Point3>> {
    interior_line_points(k, b, f, &[at], false)
}

/// [`interior_line_samples`] at each of the fractions `at`, from one pass over the lines: all the
/// points of the first fraction, then those of the next.
///
/// # Errors
///
/// As [`interior_line_samples`].
pub fn interior_line_samples_each(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    at: &[f64],
) -> Result<Vec<Point3>> {
    interior_line_points(k, b, f, at, false)
}

/// [`interior_line_samples`] on `b` (see [`QueryBrep`]).
fn interior_line_points<B: QueryBrep>(
    k: &Kernel,
    b: B,
    f: FaceId,
    at: &[f64],
    first_only: bool,
) -> Result<Vec<Point3>> {
    // locals
    let face = b.brep().face(f)?;
    let uv_dom = face.uv_domain;
    // SmTol::GetZoneTol3d(this): the face's tolerance (SM_USE_OLDTOL)
    let src_zone_tol_3d = face.tolerance;

    // no work - no surface
    let Some(surf) = face.surface.as_ref() else {
        return Err(Failure::new(OP, TopologyFailure::FaceWithoutSurface)
            .with_status(SM_ERR)
            .into_error());
    };

    // no work - Bspline surface with no owner
    if surf.owner().is_none() {
        return Err(Failure::new(
            OP,
            TopologyFailure::Defect {
                why: "the face's surface names no owner; the kernel sets a surface's \
                    owner when it attaches the surface to its face",
            },
        )
        .into_error());
    }

    let mut classification: CurveClassification<UvLineHandle> = CurveClassification::new(k);
    let mut uv_objects = UvLineObjects::new(b, f);

    let points = points_on_uv_lines(
        k,
        f,
        &mut uv_objects,
        &mut classification,
        &uv_dom,
        &uv_dom,
        (src_zone_tol_3d, at, first_only),
    )?;
    if !points.is_empty() {
        return Ok(points);
    }

    // Not upstream (solidcraft#36950): a face can keep the UV domain of the face it was cut
    // from, and a small piece of that face can lie between the lines spread over it. Spread
    // over the box of the face's own trim curves, every constant-V line strictly inside the box
    // crosses the face: the face is connected, so its V values fill the box's V range.
    let trimmed = match B::trimmed_uv_domain(k, f, &mut uv_objects) {
        Ok(trimmed) => trimmed,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(points),
    };
    if trimmed == uv_dom {
        return Ok(points);
    }
    points_on_uv_lines(
        k,
        f,
        &mut uv_objects,
        &mut classification,
        &uv_dom,
        &trimmed,
        (src_zone_tol_3d, at, first_only),
    )
}

/// The points [`interior_line_points`] asks for, from 20 constant-V then 20 constant-U lines:
/// each runs across the whole of `uv_dom`, and their constant parameters are spread over
/// `spread`. The last argument is the zone tolerance, the fractions of an interval points are
/// taken at, and whether the first point is enough.
fn points_on_uv_lines<B: QueryBrep>(
    k: &Kernel,
    f: FaceId,
    uv_objects: &mut UvLineObjects<B>,
    classification: &mut CurveClassification<UvLineHandle>,
    uv_dom: &Extent2d,
    spread: &Extent2d,
    (src_zone_tol_3d, at, first_only): (f64, &[f64], bool),
) -> Result<Vec<Point3>> {
    let mut points: Vec<(usize, Point3)> = Vec::new();

    // first for constant U then V isoparameter lines
    for ii in 0..2 {
        for jj in 0..20_u32 {
            let param = f64::from(jj) / 21.0;
            let (start, end) = if ii == 0 {
                // constant V
                let v = (1.0 - param) * spread.v_min() + (param) * spread.v_max();
                (
                    Point2::new(uv_dom.u_min(), v),
                    Point2::new(uv_dom.u_max(), v),
                )
            } else {
                // constant U
                let u = (1.0 - param) * spread.u_min() + (param) * spread.u_max();
                (
                    Point2::new(u, uv_dom.v_min()),
                    Point2::new(u, uv_dom.v_max()),
                )
            };

            // classify the target UVLine (status ignored upstream; passed on as the fork,
            // tangency-labs/smlib 6997962, except for a line whose image is one point, such
            // as a sphere's pole row: dropping the face's vertices on it fails (#19189))
            if let Err(e) = B::classify_uv_line(
                k,
                f,
                uv_objects,
                start,
                end,
                src_zone_tol_3d,
                classification,
            ) {
                if e.is_unported_or_cancelled()
                    || !uv_line_collapses(k, uv_objects.brep(), f, start, end, src_zone_tol_3d)
                {
                    return Err(e);
                }
                continue;
            }

            // when intervals were found in the face
            for ivl in classification.intervals() {
                if ivl.mid.point_class() == PointClassType::Face {
                    // Found an interior point (on the classification's UV line).
                    let Some(uv_crv) = classification
                        .curve()
                        .and_then(|h| ClassGeometry::curve(&*uv_objects, h))
                    else {
                        continue;
                    };
                    let taken: Vec<(usize, Point3)> = at
                        .iter()
                        .enumerate()
                        .filter_map(|(n, &at)| {
                            let uv = uv_crv.evaluate_point(k, ivl.interval.evaluate(at)).ok()?;
                            Some((n, uv))
                        })
                        .collect();
                    // pSurface: the face's surface, read after the classification's
                    // edits (it stays the same surface)
                    let Some(surf) = uv_objects.brep().face(f)?.surface.as_ref() else {
                        return Err(Failure::new(
                            OP,
                            TopologyFailure::Defect {
                                why: "the face has no surface after a UV line was \
                                    classified against it, though it had one \
                                    before; the classification adds UV trim \
                                    curves and does not change a face's surface",
                            },
                        )
                        .into_error());
                    };
                    for (n, uv3) in taken {
                        let Ok(p) = surf.evaluate_point(k, Point2::new(uv3.x, uv3.y)) else {
                            continue;
                        };
                        if first_only {
                            return Ok(vec![p]);
                        }
                        points.push((n, p));
                    }
                }
            }
        }
    }

    // none when no curve classifies to the face
    points.sort_by_key(|&(n, _)| n);
    Ok(points.into_iter().map(|(_, p)| p).collect())
}

/// Whether the UV line from `start` to `end` maps to one point of face `f`'s surface
/// within `tol`, at least `base_is_degenerate_point`'s rounding floor; `false` when the
/// surface or an evaluation is missing.
fn uv_line_collapses(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    start: Point2,
    end: Point2,
    tol: f64,
) -> bool {
    use crate::geom::tol::ScaledZero;
    let Some(surf) = b.face(f).ok().and_then(|face| face.surface.as_ref()) else {
        return false;
    };
    let Ok(p0) = surf.evaluate_point(k, start) else {
        return false;
    };
    let tol = tol
        .max(1000.0 * EFF_ZERO)
        .max(p0.max_dimension().scaled_zero());
    [1.0 / 3.0, 2.0 / 3.0, 1.0].into_iter().all(|t| {
        let uv = Point2::new(
            start.x + t * (end.x - start.x),
            start.y + t * (end.y - start.y),
        );
        surf.evaluate_point(k, uv)
            .is_ok_and(|p| p.distance(p0) <= tol)
    })
}

/// Whether the UV line from `start` to `end` is proved one point of face `f`'s surface, within
/// `tol` (not upstream, solidcraft#31827): the line runs along one parameter of a surface whose
/// iso curves are exact, and every control point of the iso curve under it lies within `tol` of
/// the first. With positive weights the curve lies in their hull, so none of it is farther.
/// `false` for any other line, surface or failed step: not proved.
#[must_use]
pub fn uv_line_at_pole(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    start: Point2,
    end: Point2,
    tol: f64,
) -> bool {
    let Some(surf) = b.face(f).ok().and_then(|face| face.surface.as_ref()) else {
        return false;
    };
    // (the other kinds approximate their iso curves)
    if !matches!(
        surf.kind(),
        SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::BSpline(_)
    ) {
        return false;
    }
    let (param, at) = match (start.x == end.x, start.y == end.y) {
        (true, false) => (SurfParamType::U, start.x),
        (false, true) => (SurfParamType::V, start.y),
        _ => return false,
    };
    let Ok(iso) = surf.create_iso_parametric_curve(k, param, at, 0.0, None, false) else {
        return false;
    };
    let CurveKind::BSpline(curve) = iso.curve.kind() else {
        return false;
    };
    let Ok((points, weights)) = curve.control_polygon() else {
        return false;
    };
    let positive = !curve.is_rational().unwrap_or(true) || weights.iter().all(|w| *w > 0.0);
    let near = |p: &Point3| {
        points
            .first()
            .is_some_and(|first| p.distance(*first) <= tol)
    };
    positive && !points.is_empty() && points.iter().all(near)
}

/// The result of [`points_in_face`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PointsInFace {
    /// `rUV`: the sampled surface parameters.
    pub uv: Vec<Point2>,
    /// `rPV`: for each UV point its position, then the surface normal.
    pub pv: Vec<Vec3>,
}

/// A dither of upstream's `((rand() - RAND_MAX/2) / (1.2*RAND_MAX))`, drawn from the
/// calling routine's own generator.
fn rand_dither(rng: &mut Rng) -> f64 {
    // an integer in [0, RAND_MAX] as rand() returns
    let r = (rng.next_f64() * (RAND_MAX + 1.0)).floor();
    let half = (RAND_MAX / 2.0).floor(); // RAND_MAX/2 in integer arithmetic
    (r - half) / (1.2 * RAND_MAX)
}

/// `GetPointsInFace`: `point_count` points sampled inside the face with their
/// positions and normals. A rectangularly trimmed face is sampled on a grid of
/// constant-U columns; another face samples interior intervals of classified
/// constant-U UV lines. With more than one point the V values are dithered by a
/// random draw each, which keeps the samples off a face's symmetric lines. The draws come
/// from a generator the call makes from the kernel's seed ([`Kernel::seeded_rng`]): point
/// `i` takes draw `i` of that seed's sequence, so the points are a function of the face,
/// the count and the seed, and the same call gives the same points whatever the kernel
/// sampled before. (The inner-shell tests sample their faces through
/// [`points_in_face_drawing`], one generator per call for all of them.)
///
/// The rectangular branch starts at the domain's minimum and sizes its columns by the
/// domain's u length over the column count plus one (upstream samples fractions of the
/// UV domain's lengths from zero; WR-86). Counts above 30 still plan only
/// `min(count, 30)` columns and stop at the requested count, so when those rows do not
/// divide the requested count the last sampled column is truncated and later columns
/// are not sampled; this is not uniform coverage of the domain for every count.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; `SM_ERR` for a UV domain not longer than
/// `SM_EFF_ZERO` in either direction and when no interior line is found;
/// [`SolidError::InvalidInput`] for more than [`MAX_POINTS_IN_FACE`] points or a face
/// without surface; [`SolidError::Unported`] for the trimmed branch.
pub fn points_in_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    point_count: u64,
) -> Result<PointsInFace> {
    // this call's own draws, from the start of the seed's sequence
    let mut rng = k.seeded_rng();
    points_in_face_drawing(k, b, f, point_count, &mut rng)
}

/// [`points_in_face`] with its dithers drawn from `rng`, which the caller made for its own
/// call: a routine that samples several faces in one call (the inner-shell tests) draws
/// them all from one generator in its own order, so each face takes the next draws of
/// that call's sequence rather than the same first ones.
///
/// # Errors
///
/// Those of [`points_in_face`].
pub(crate) fn points_in_face_drawing(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    point_count: u64,
    rng: &mut Rng,
) -> Result<PointsInFace> {
    // init output
    let mut out = PointsInFace::default();

    // check input - return SM_ERR for degenerate surface
    let face = b.face(f)?;
    let dom = face.uv_domain;
    let mut u_interval = dom.u_interval();
    let v_interval = dom.v_interval();
    let u_len = u_interval.length();
    let mut v_inc = v_interval.length();
    if u_len <= EFF_ZERO || v_inc <= EFF_ZERO {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::DegenerateUvDomain,
        ));
    }
    if point_count == 0 {
        return Ok(out);
    }
    if point_count > MAX_POINTS_IN_FACE {
        return Err(null("GetPointsInFace: point count too large"));
    }

    // locals (the surface is cloned: the face classifications below edit `b`)
    let rectangular_trim = face.rectangular_trim;
    let surf = surface_deref(b, f)?.clone();
    let count = point_count as usize;
    let mut trim_curve_cnt = (2 * point_count).min(30);

    if rectangular_trim == 1 {
        // when faced is rectangularly trimmed
        trim_curve_cnt = point_count.min(30);
        // column i at the domain's minimum u plus i + 1 increments of the domain's u
        // length over the column count plus one, row j likewise in v (WR-86; upstream
        // starts from zero with the search count's increment). Each is one product and
        // one sum from the minimum, not a running sum: added up from a large minimum,
        // the increments' roundings carry later columns past the domain's maximum.
        let u_min = u_interval.min();
        let v_min = v_interval.min();
        let u_inc = u_len / (trim_curve_cnt + 1) as f64;
        let j_cnt = if (point_count / trim_curve_cnt) * trim_curve_cnt < point_count {
            (point_count / trim_curve_cnt) + 1
        } else {
            point_count / trim_curve_cnt
        };
        v_inc /= (j_cnt + 1) as f64;

        // generate an array of sample points
        for i in 0..trim_curve_cnt {
            let u = u_min + (i + 1) as f64 * u_inc;
            for j in 0..j_cnt {
                if out.uv.len() == count {
                    break;
                }
                let v = v_min + (j + 1) as f64 * v_inc;
                let v_dither = if point_count > 1 {
                    rand_dither(rng) * v_inc
                } else {
                    0.0
                };
                out.uv.push(Point2::new(u, v + v_dither));
            }
        }
    } else {
        // face is trimmed - classify UV isoParameterUVTrimCurves
        let u_inc = 1.0 / ((trim_curve_cnt + 1) as f64);

        // set search range to face boundary domain
        // (status ignored upstream, where a failure still outputs the face's UV domain;
        // passed on as the fork, tangency-labs/smlib 6997962)
        let trim_uv_domain = calculate_uv_domain_from_uv_trim_curves(k, b, f)?;
        let srf_dom = surf.natural_uv_domain_with_nurb(k)?;
        // (SmExtent2d::Intersect fails when disjoint; status passed on as the fork)
        let uv_dom = srf_dom.intersect(&trim_uv_domain)?;
        // SetMinMax status passed on as the fork
        u_interval.set_min_max(uv_dom.min().x, uv_dom.max().x)?;

        // create isoParameter UVTrimCurve - we'll keep reusing it until done
        let uv_start = dom.evaluate(u_inc, 0.0);
        let uv_end = dom.evaluate(u_inc, 1.0);
        let mut uv_curve = BSplineCurve::create_line_segment(
            2,
            Point3::new(uv_start.x, uv_start.y, 0.0),
            Point3::new(uv_end.x, uv_end.y, 0.0),
        )
        .map_err(|e| {
            Failure::new(OP, TopologyFailure::IsoLineNotMade)
                .caused_by(e)
                .into_error()
        })?;

        // for all u values of interest - see if any map to inside the face
        let mut classes: Vec<(f64, Vec<CurveInterval<ClassHandle>>, Curve)> = Vec::new();
        // (not upstream, #18705) whether the face has a seam, asked once for all the iso
        // lines: on a face without one, no vertex is a pole, so their classifications skip
        // asking it of each vertex and edge again (the classifications only add UV trims and
        // gap caches, which do not change which edges have the face on both sides)
        let seam_known = crate::query::face::p2::face_has_seam(k, b, f);
        let mut ii: u64 = 0;
        while ii < trim_curve_cnt && (classes.len() as u64) < point_count {
            // start in the middle work our way out
            let half = (trim_curve_cnt / 2) as f64;
            let off = if ii % 2 == 0 {
                (ii / 2) as f64
            } else {
                -(ii.div_ceil(2) as f64)
            };
            let u_param = (half + off) * u_inc;
            let u = u_interval.evaluate(u_param);

            // move pNurb to desired U param value
            {
                let cur = uv_curve.get_or_create_gw_nurb()?;
                for pw in cur.cpts_mut().iter_mut().take(2) {
                    pw.x = u;
                }
            }

            // classify the isoParameter UVTrimCurve against the face
            let tol = b.face(f)?.tolerance;
            let crv = Curve::from(uv_curve.clone());
            let intervals =
                classify_curve_on_face_in_place_with_seams(k, b, f, &crv, tol, seam_known)?;
            if intervals
                .iter()
                .any(|ivl| ivl.mid.point_class() == PointClassType::Face)
            {
                classes.push((u, intervals, crv));
            }
            ii += 1;
        }

        // if we failed to find any U Params inside the face quit
        if classes.is_empty() {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::NoIsoLineCrossesFace,
            ));
        }

        // number of points to sample from each iso curve
        let n_classes = classes.len() as u64;
        let smp_cnt = if (point_count / n_classes) * n_classes == point_count {
            point_count / n_classes
        } else {
            (point_count / n_classes) + 1
        };

        // for every Classified Curve
        for (u_param, intervals, crv) in &classes {
            // for every curve interval that's inside the face
            if let Some(ivl) = intervals
                .iter()
                .find(|ivl| ivl.mid.point_class() == PointClassType::Face)
            {
                for kk in 0..smp_cnt {
                    let v_dither = if point_count > 1 {
                        rand_dither(rng)
                    } else {
                        0.0
                    };
                    let v_norm = ((kk + 1) as f64 + v_dither) / ((smp_cnt + 1) as f64);
                    // status ignored upstream (the point keeps its default value);
                    // passed on as the fork
                    let uv_point = crv.evaluate_point(k, ivl.interval.evaluate(v_norm))?;
                    out.uv.push(Point2::new(*u_param, uv_point.y));
                }
            }
        }
    }

    // arrive here after picking a sUV Pnts to evaluate - set outputs (statuses ignored
    // upstream, passed on as the fork)
    for &uv in &out.uv {
        let pnt = surf.evaluate_point(k, uv)?;
        let nrm = surf.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        out.pv.push(pnt);
        out.pv.push(nrm);
    }

    // all done
    Ok(out)
}

// ---- precise properties integrands ----------------------------------------------------------

/// `SM_PPF_AREA`.
pub const PPF_AREA: u64 = 0x01;
/// `SM_PPF_AREA_FIRST_MOMENTS`.
pub const PPF_AREA_FIRST_MOMENTS: u64 = 0x02;
/// `SM_PPF_AREA_SECOND_MOMENTS`.
pub const PPF_AREA_SECOND_MOMENTS: u64 = 0x04;
/// `SM_PPF_VOLUME`.
pub const PPF_VOLUME: u64 = 0x08;
/// `SM_PPF_VOLUME_FIRST_MOMENTS`.
pub const PPF_VOLUME_FIRST_MOMENTS: u64 = 0x10;
/// `SM_PPF_VOLUME_SECOND_MOMENTS`.
pub const PPF_VOLUME_SECOND_MOMENTS: u64 = 0x20;
/// `SM_PPF_ALL`.
pub const PPF_ALL: u64 = 0x3f;

/// The component layout of the precise property integrals (`SmPrecisePropertyLayout`):
/// one-based indices into the integrand array, `0` for a group not selected; component
/// `1` always controls the error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrecisePropertyLayout {
    /// `m_lNumComponents`.
    pub num_components: usize,
    /// `m_lArea`.
    pub area: usize,
    /// `m_lVolume`.
    pub volume: usize,
    /// `m_aMoments`: area first, area second (three groups of three), volume first,
    /// volume second (three groups of three) moments.
    pub moments: [usize; 8],
}

impl PrecisePropertyLayout {
    /// The layout of the `SM_PPF_*` groups selected in `flags`.
    #[must_use]
    pub fn new(flags: u64) -> Self {
        let mut l = Self {
            num_components: 1,
            area: 0,
            volume: 0,
            moments: [0; 8],
        };
        l.area = l.add(flags & PPF_AREA, 1);
        l.volume = l.add(flags & PPF_VOLUME, 1);
        let moment_flags = [
            PPF_AREA_FIRST_MOMENTS,
            PPF_AREA_SECOND_MOMENTS,
            PPF_AREA_SECOND_MOMENTS,
            PPF_AREA_SECOND_MOMENTS,
            PPF_VOLUME_FIRST_MOMENTS,
            PPF_VOLUME_SECOND_MOMENTS,
            PPF_VOLUME_SECOND_MOMENTS,
            PPF_VOLUME_SECOND_MOMENTS,
        ];
        for (m, mf) in l.moments.iter_mut().zip(moment_flags) {
            *m = {
                let selected = flags & mf;
                if selected == 0 {
                    0
                } else {
                    let index = l.num_components + 1;
                    l.num_components += 3;
                    index
                }
            };
        }
        l
    }

    /// `Add`: the next free index for `count` components when `selected` is non-zero,
    /// else `0`.
    pub fn add(&mut self, selected: u64, count: usize) -> usize {
        if selected == 0 {
            return 0;
        }
        let index = self.num_components + 1;
        self.num_components += count;
        index
    }
}

/// `rDyDxValues[i] += v` (`set`: `=`), out-of-range indices rejected.
fn put(dydx: &mut [f64], i: usize, v: f64, set: bool) -> Result<()> {
    let slot = dydx
        .get_mut(i)
        .ok_or_else(|| null("precise properties: component index outside the array"))?;
    if set {
        *slot = v;
    } else {
        *slot += v;
    }
    Ok(())
}

/// The integrand along a constant-U iso curve of the precise property integrals
/// (`SmODEIsoCurveLengthIFEO`): area and its moments of the surface (or, for a thick
/// face, of its two offset surfaces) and the volume under it and its moments.
#[derive(Debug, Clone, Copy)]
pub struct OdeIsoCurveLength<'a> {
    kernel: &'a Kernel,
    surface: &'a Surface,
    u_iso_value: f64,
    origin: Point3,
    face_thickness: f64,
    layout: &'a PrecisePropertyLayout,
    /// The v evaluated from the lower knot span (`bVFromLeft = FALSE`) rather than
    /// upstream's upper one: the end of a span-wise piece (WR-670); `None` for an
    /// integrand not limited to one piece.
    v_from_below: Option<f64>,
    /// The piece of the iso curve being integrated, where it is known to be straight
    /// ([`Self::with_straight_piece`]): read instead of the surface.
    straight: Option<StraightPiece>,
    /// The knot span of the surface the piece lies in, read once for all its points
    /// ([`Self::with_knot_span`]).
    span: Option<&'a IsoUSpan>,
}

/// A piece of an iso-u curve that is linear in v, as is the surface's `S_u` along it: what
/// the surface's evaluation gives at any v of the piece, from its values at the two ends.
#[derive(Debug, Clone, Copy)]
struct StraightPiece {
    /// the v at the start, and one over the piece's length in v
    v0: f64,
    per_v: f64,
    /// the point and `S_u` at the start, `S_v` (constant), and the change of `S_u` to the end
    point: Vec3,
    du: Vec3,
    dv: Vec3,
    du_change: Vec3,
}

impl StraightPiece {
    /// The point and first partials at `v`, as `evaluate_simple_first_into` lays them out.
    fn at(&self, v: f64) -> [[Vec3; 2]; 2] {
        let along = v - self.v0;
        [
            [self.point + self.dv * along, self.dv],
            [self.du + self.du_change * (along * self.per_v), Vec3::ZERO],
        ]
    }

    /// Whether the normal `S_u x S_v`, linear in v along the piece, keeps its direction from
    /// one end to the other to within an angle of 1e-10.
    fn keeps_its_normal(&self) -> bool {
        let start = self.du.cross(self.dv);
        let end = (self.du + self.du_change).cross(self.dv);
        // (each a product of lengths, so a NaN is no answer of yes)
        start.dot(end) >= 0.0 && start.cross(end).length() <= 1e-10 * start.length() * end.length()
    }
}

impl<'a> OdeIsoCurveLength<'a> {
    /// The integrand on `surface` at `u = u_iso_value` relative to `origin` (`kernel`
    /// is the context of a thick face's temporary offset surfaces).
    #[must_use]
    pub const fn new(
        kernel: &'a Kernel,
        surface: &'a Surface,
        u_iso_value: f64,
        origin: Point3,
        face_thickness: f64,
        layout: &'a PrecisePropertyLayout,
    ) -> Self {
        Self {
            kernel,
            surface,
            u_iso_value,
            origin,
            face_thickness,
            layout,
            v_from_below: None,
            straight: None,
            span: None,
        }
    }

    /// The same integrand, evaluated at `v = end` from the knot span below `end`
    /// (`bVFromLeft = FALSE`), every other v as upstream (`TRUE`, the span above): the
    /// end of a piece that stops at a v knot of the surface lies in the piece's own
    /// span, so its value there is the one-sided limit from inside the piece (WR-670,
    /// #2091).
    #[must_use]
    pub const fn with_v_end_from_below(mut self, end: f64) -> Self {
        self.v_from_below = Some(end);
        self
    }

    /// Not upstream: the same integrand over the piece `v0 < v1` alone, for a face without
    /// thickness whose iso-u curve is linear in v over the piece, with `S_u` linear in v too
    /// (the caller's to know: a surface of degree 1 in v whose weights do not change with v,
    /// between two of its v knots). The surface is evaluated at the two ends, each from
    /// inside the piece, and not again: every v between them is read off the line.
    ///
    /// A piece so short that one over its length is not finite (under about 5.6e-309, a trim
    /// that leaves `v = 0` by next to nothing) is left to the surface's evaluation.
    ///
    /// # Errors
    ///
    /// Those of the surface evaluation.
    pub fn with_straight_piece(mut self, v0: f64, v1: f64) -> Result<Self> {
        let per_v = 1.0 / (v1 - v0);
        if !per_v.is_finite() {
            return Ok(self);
        }
        let at = |v: f64, v_side: Side| -> Result<[[Vec3; 2]; 2]> {
            let mut pv = [[Vec3::ZERO; 2]; 2];
            let mut flags = simple_flags();
            flags.v_side = v_side;
            let uv = Point2::new(self.u_iso_value, v);
            self.kernel.work_counters.add_mass_iso_surface_read();
            self.surface
                .evaluate_simple_first_into(self.kernel, uv, flags, &mut pv)?;
            Ok(pv)
        };
        // (`Left`: the span above the v, `Right`: the span below it)
        let (start, end) = (at(v0, Side::Left)?, at(v1, Side::Right)?);
        self.straight = Some(StraightPiece {
            v0,
            per_v,
            point: start[0][0],
            du: start[1][0],
            dv: start[0][1],
            du_change: end[1][0] - start[1][0],
        });
        Ok(self)
    }

    /// Not upstream: what every point of this line between the two v knots of the surface
    /// around `v` shares, for [`Self::with_knot_span`]. `None` for a straight piece (already
    /// read), a thick face (its integrand reads the offset surfaces) and a surface that has no
    /// such line ([`Surface::iso_u_span`]).
    #[must_use]
    pub fn knot_span(&self, v: f64) -> Option<IsoUSpan> {
        if self.straight.is_none() && self.face_thickness < EFF_ZERO {
            let uv = Point2::new(self.u_iso_value, v);
            let span = self.surface.iso_u_span(self.kernel, uv)?;
            self.kernel.work_counters.add_mass_iso_surface_read();
            return Some(span);
        }
        None
    }

    /// Not upstream: the same integrand, bit for bit, with `span` (this integrand's own
    /// [`Self::knot_span`]) read at every point between its two v knots: the spans the point
    /// lies in, the u basis functions and the control points are not read again at each. A
    /// point outside those knots, or on one, is evaluated on the surface as without this.
    #[must_use]
    pub const fn with_knot_span(mut self, span: Option<&'a IsoUSpan>) -> Self {
        self.span = span;
        self
    }

    /// Not upstream: whether this integrand is, to rounding, a polynomial of degree 4 at most
    /// in v: that of a straight piece ([`Self::with_straight_piece`]) whose normal keeps its
    /// direction, as up a cylinder or a cone.
    ///
    /// The point is linear in v there, and so is the normal `S_u x S_v`. Between two vectors
    /// an angle `a` apart the length of the vector running linearly from one to the other is
    /// the lengths' linear blend to a relative `a^2 / 2` (1e-20 here), so the area element is
    /// linear too. The area's moments are it times a polynomial of the point of degree 2 at
    /// most; the volume element is the point's z times the normal's z, of degree 2, and its
    /// moments that times one of degree 2 at most.
    #[must_use]
    pub fn is_polynomial(&self) -> bool {
        self.straight.is_some_and(|piece| piece.keeps_its_normal())
    }

    /// `Evaluate`: fills `dydx` (all entries zeroed first) at `v = t`.
    ///
    /// # Errors
    ///
    /// Those of the surface evaluation (for a thick face, of constructing and
    /// evaluating its offset surfaces); [`SolidError::InvalidInput`] for a layout
    /// index outside `dydx`.
    #[allow(clippy::too_many_lines)] // one upstream function
    pub fn evaluate(&self, t: f64, dydx: &mut [f64]) -> Result<()> {
        self.kernel.work_counters.add_mass_iso_evaluation();
        let lay = self.layout;
        let mut pv = [[Vec3::ZERO; 2]; 2];
        let mut pv2 = [[Vec3::ZERO; 2]; 2];

        for d in dydx.iter_mut() {
            *d = 0.0;
        }

        let mut offset_area_sum = 0.0;
        for i in 0..2 {
            if self.face_thickness < EFF_ZERO && i == 1 {
                continue;
            }

            let uv = Point2::new(self.u_iso_value, t);
            let mut flags = simple_flags();
            // (exact: the end is the piece's own break value)
            if self.v_from_below == Some(t) {
                flags.v_side = Side::Right;
            }

            if let Some(piece) = &self.straight {
                pv = piece.at(t);
            } else if let Some(block) = self.span.and_then(|s| s.first_derivs(t)) {
                pv = block;
            } else if self.face_thickness < EFF_ZERO {
                self.kernel.work_counters.add_mass_iso_surface_read();
                self.surface
                    .evaluate_simple_first_into(self.kernel, uv, flags, &mut pv)?;
            } else if i == 0 {
                self.kernel.work_counters.add_mass_iso_surface_read();
                let r = offset_evaluate_simple(
                    self.kernel,
                    self.surface,
                    self.face_thickness / 2.0,
                    uv,
                    flags,
                )?;
                copy_block(&mut pv, &r);
            } else {
                pv2[0][0] = pv[0][0];
                pv2[1][0] = pv[1][0];
                pv2[0][1] = pv[0][1];
                self.kernel.work_counters.add_mass_iso_surface_read();
                let r = offset_evaluate_simple(
                    self.kernel,
                    self.surface,
                    -self.face_thickness / 2.0,
                    uv,
                    flags,
                )?;
                copy_block(&mut pv, &r);
            }

            pv[0][0] -= self.origin;

            // Compute first fundamental form
            let norm = pv[1][0].cross(pv[0][1]);
            let area_delta = norm.length();
            let mut ipnt = pv[0][0]; // Point to integrate
            put(dydx, 1, 0.0, true)?;
            if pv[1][0].length() > 0.0 {
                put(dydx, 1, area_delta, false)?; // the integration function used
            }
            // to control tolerances
            offset_area_sum += area_delta; // Also needed for thick-face volume, even without AREA.
            if lay.area != 0 {
                put(dydx, lay.area, area_delta, false)?;
            }

            // Compute area static moments
            let idx = lay.moments[0];
            if idx != 0 {
                put(dydx, idx, ipnt.x * area_delta, false)?;
                put(dydx, idx + 1, ipnt.y * area_delta, false)?;
                put(dydx, idx + 2, ipnt.z * area_delta, false)?;
            }

            let idx = lay.moments[1];
            if idx != 0 {
                // Compute area Ixx, Iyy, Izz
                put(dydx, idx, (ipnt.x * ipnt.x) * area_delta, false)?;
                put(dydx, idx + 1, (ipnt.y * ipnt.y) * area_delta, false)?;
                put(dydx, idx + 2, (ipnt.z * ipnt.z) * area_delta, false)?;

                // Compute area Iyz, Izx, Ixy
                put(dydx, idx + 3, (ipnt.y * ipnt.z) * area_delta, false)?;
                put(dydx, idx + 4, (ipnt.z * ipnt.x) * area_delta, false)?;
                put(dydx, idx + 5, (ipnt.x * ipnt.y) * area_delta, false)?;

                // Compute area second moments Ixx, Iyy, Izz about coordinate axes
                put(
                    dydx,
                    idx + 6,
                    (ipnt.y * ipnt.y + ipnt.z * ipnt.z) * area_delta,
                    false,
                )?;
                put(
                    dydx,
                    idx + 7,
                    (ipnt.x * ipnt.x + ipnt.z * ipnt.z) * area_delta,
                    false,
                )?;
                put(
                    dydx,
                    idx + 8,
                    (ipnt.x * ipnt.x + ipnt.y * ipnt.y) * area_delta,
                    false,
                )?;
            }

            // Volume moments need the local volume contribution
            if lay.volume == 0 && lay.moments[4] == 0 && lay.moments[5] == 0 {
                continue;
            }

            // If we have a thick face then we need to wait until the second
            // time around the loop.
            if self.face_thickness > EFF_ZERO && i == 0 {
                continue;
            }

            // Now Do Mass Properties
            if self.face_thickness < EFF_ZERO {
                // Do volumetric property
                let dist_to_plane = pv[0][0].z;
                // The signed area projected onto XY is (Su × Sv).z. Keep
                // the usual arithmetic where the normal can be unitized.
                // On long knot intervals the cross product can be tiny:
                // it already includes the Jacobian, so counting it again
                // would discard this face's volume and moments.
                let volume_delta = if norm.length_squared() > EFF_ZERO_SQ {
                    area_delta * dist_to_plane * norm.unitize()?.z
                } else {
                    dist_to_plane * norm.z
                };
                if lay.volume != 0 {
                    put(dydx, lay.volume, volume_delta, true)?;
                }

                // Compute volume static moments
                let idx = lay.moments[4];
                if idx != 0 {
                    put(dydx, idx, ipnt.x * volume_delta, true)?;
                    put(dydx, idx + 1, ipnt.y * volume_delta, true)?;
                    put(dydx, idx + 2, ipnt.z * volume_delta / 2.0, true)?;
                }

                let idx = lay.moments[5];
                if idx != 0 {
                    // Compute Volume Moments Ixx, Iyy, Izz
                    put(dydx, idx, (ipnt.x * ipnt.x) * volume_delta, true)?;
                    put(dydx, idx + 1, (ipnt.y * ipnt.y) * volume_delta, true)?;
                    put(dydx, idx + 2, (ipnt.z * ipnt.z / 3.0) * volume_delta, true)?;

                    // Compute Volume Moments Iyz, Izx, Ixy
                    put(dydx, idx + 3, (ipnt.y * ipnt.z) * volume_delta / 2.0, true)?;
                    put(dydx, idx + 4, (ipnt.z * ipnt.x) * volume_delta / 2.0, true)?;
                    put(dydx, idx + 5, (ipnt.x * ipnt.y) * volume_delta, true)?;

                    // Compute Volume Second Moments Ixx, Iyy, Izz about Coordinate Axes
                    put(
                        dydx,
                        idx + 6,
                        (ipnt.y * ipnt.y + ipnt.z * ipnt.z / 3.0) * volume_delta,
                        true,
                    )?;
                    put(
                        dydx,
                        idx + 7,
                        (ipnt.x * ipnt.x + ipnt.z * ipnt.z / 3.0) * volume_delta,
                        true,
                    )?;
                    put(
                        dydx,
                        idx + 8,
                        (ipnt.x * ipnt.x + ipnt.y * ipnt.y) * volume_delta,
                        true,
                    )?;
                }
            } else {
                // Volume is average of areas times thickness of face.
                let volume_delta = offset_area_sum * self.face_thickness / 2.0;
                if lay.volume != 0 {
                    put(dydx, lay.volume, volume_delta, true)?;
                }

                // The thickness-direction centroid is only needed for moments.
                if lay.moments[4] == 0 && lay.moments[5] == 0 {
                    continue;
                }

                // Find New Center of Gravity for little volume.
                let norm_first = pv2[1][0].cross(pv2[0][1]);
                let area_delta_first = norm_first.length();

                // Perform a fake integration over the area to find the COG
                let delta = self.face_thickness / 100.0;
                let mut total_volume = delta * area_delta_first;
                let mut t_value = 0.0;
                for kkk in 0..100_u32 {
                    let tol = (f64::from(kkk) + 1.0) / 100.0;
                    let curr_area = area_delta_first + tol * (area_delta - area_delta_first);
                    let curr_volume = curr_area * delta;
                    let t2 = curr_volume / (curr_volume + total_volume);
                    t_value = t_value + t2 * (tol - t_value);
                    total_volume += curr_volume;
                }

                // Compute new center point
                let vec = pv[0][0] - pv2[0][0];
                ipnt = pv2[0][0] + vec * t_value;

                // Compute volume static moments
                let idx = lay.moments[4];
                if idx != 0 {
                    put(dydx, idx, ipnt.x * volume_delta, true)?;
                    put(dydx, idx + 1, ipnt.y * volume_delta, true)?;
                    put(dydx, idx + 2, ipnt.z * volume_delta, true)?;
                }

                let idx = lay.moments[5];
                if idx != 0 {
                    put(dydx, idx, (ipnt.x * ipnt.x) * volume_delta, true)?;
                    put(dydx, idx + 1, (ipnt.y * ipnt.y) * volume_delta, true)?;
                    put(dydx, idx + 2, (ipnt.z * ipnt.z) * volume_delta, true)?;
                    put(dydx, idx + 3, (ipnt.y * ipnt.z) * volume_delta, true)?;
                    put(dydx, idx + 4, (ipnt.z * ipnt.x) * volume_delta, true)?;
                    put(dydx, idx + 5, (ipnt.x * ipnt.y) * volume_delta, true)?;
                    put(
                        dydx,
                        idx + 6,
                        (ipnt.y * ipnt.y + ipnt.z * ipnt.z) * volume_delta,
                        true,
                    )?;
                    put(
                        dydx,
                        idx + 7,
                        (ipnt.x * ipnt.x + ipnt.z * ipnt.z) * volume_delta,
                        true,
                    )?;
                    put(
                        dydx,
                        idx + 8,
                        (ipnt.x * ipnt.x + ipnt.y * ipnt.y) * volume_delta,
                        true,
                    )?;
                }
            }
        }

        Ok(())
    }
}

/// The integrand along a UV boundary curve of the precise property integrals
/// (`SmODEAreaIFEO`): the iso-curve integral from `min_v` to the curve point, scaled
/// by the curve's negated `du/dt`.
#[derive(Debug, Clone, Copy)]
pub struct OdeArea<'a> {
    /// The context of a thick face's offset surfaces (`m_crSurface`'s).
    pub kernel: &'a Kernel,
    /// `m_crSurface`.
    pub surface: &'a Surface,
    /// `m_crUVCurve`.
    pub uv_curve: &'a Curve,
    /// `m_dMinV`.
    pub min_v: f64,
    /// `m_dIsoCurveAccuracy`.
    pub iso_curve_accuracy: f64,
    /// `m_pYScale`.
    pub y_scale: &'a [f64],
    /// `m_vOriginOfComputation`.
    pub origin: Point3,
    /// `m_dFaceThickness`.
    pub face_thickness: f64,
    /// `m_crLayout`.
    pub layout: &'a PrecisePropertyLayout,
}

impl OdeArea<'_> {
    /// `Evaluate`: replaces `dydx` by `0` followed by the iso-curve integral times
    /// `-du/dt`, the integrand's value at `t`. Where `du/dt` is exactly zero that value
    /// is zero, written without the iso-curve integral.
    ///
    /// Not upstream: upstream skips the point when `|du/dt| <= SM_EFF_ZERO` and leaves
    /// `dydx` as it was. The integrator's array then still holds the integrand of the
    /// previous step's start, so a step that starts where the trim turns in u (the
    /// middle of a symmetric arc, which a first step of half the span lands on) begins
    /// from a stale slope. Its error estimate sees a jump, the steps shrink until the
    /// stale value fits, and the accepted step keeps an error far above the requested
    /// accuracy (-5.1e-4 relative at 1e-4 on a quarter annulus).
    ///
    /// Not upstream either: the iso-curve integral runs piece by piece between the
    /// surface's v knots (WR-494, #1435), where upstream steps across them.
    ///
    /// # Errors
    ///
    /// Those of the curve evaluation and the inner integration evaluator.
    pub fn evaluate(&self, k: &Kernel, t: f64, dydx: &mut Vec<f64>) -> Result<()> {
        let pv = self.uv_curve.evaluate(k, t, 1, true, true)?;
        let p0 = pv
            .first()
            .copied()
            .ok_or_else(|| null("OdeArea: no curve point"))?;
        let p1 = pv
            .get(1)
            .copied()
            .ok_or_else(|| null("OdeArea: no curve tangent"))?;

        let num_components = self.y_scale.len();
        if p1.x == 0.0 {
            dydx.clear();
            dydx.resize(num_components + 1, 0.0);
            return Ok(());
        }
        let dy = self.iso_integral(k, p0.x, self.min_v, p0.y)?;
        dydx.clear();
        dydx.push(0.0);
        dydx.extend_from_slice(&dy);
        for v in dydx.iter_mut().skip(1) {
            // (* -1.0: an exact negation)
            *v = -(*v * p1.x);
        }

        Ok(())
    }

    /// The iso-curve integral at `u` from `v = from` to `v = to` (either way), each
    /// component of the layout: the inner integral of `Evaluate`, run piece by piece
    /// between the surface's v knots strictly between the two.
    ///
    /// Not upstream: upstream steps across the knots (WR-494, #1435), and runs only
    /// from its `m_dMinV` up to the curve point.
    ///
    /// # Errors
    ///
    /// Those of [`surface_knots_inside`] and of the inner integration.
    pub fn iso_integral(&self, k: &Kernel, u: f64, from: f64, to: f64) -> Result<Vec<f64>> {
        let num_components = self.y_scale.len();
        let eval = OdeIsoCurveLength::new(
            self.kernel,
            self.surface,
            u,
            self.origin,
            self.face_thickness,
            self.layout,
        );

        let mut dy = Vec::new();
        dy.resize(num_components, 0.0);
        // Along the iso-u line the integrand is smooth only within each knot span of
        // the surface: built from first derivatives, it is C^(p-m-1) at a v knot of
        // multiplicity m (p the degree), so discontinuous at a rational circle's double
        // knot, and a step across any knot has an error its estimate does not measure.
        // Integrated span by span, as the trim curve is (WR-494; the SolidCraft fork's
        // tangency-labs/smlib@08d9a14).
        let knots = if to >= from {
            surface_knots_inside(k, self.surface, SurfParamType::V, from, to)?
        } else {
            let mut down = surface_knots_inside(k, self.surface, SurfParamType::V, to, from)?;
            down.reverse();
            down
        };
        let mut piece_y = Vec::new();
        piece_y.resize(num_components, 0.0);
        // (the pieces `[a, b]` between `from`, the knots and `to`, in that order)
        let mut a = from;
        for b in knots.into_iter().chain(core::iter::once(to)) {
            piece_y.fill(0.0);
            // Each piece's ends (v knots, or the trim point) are evaluated in the
            // piece's own span: the integral over [a, b] is of the integrand's
            // restriction to that span, whose value at its upper end is the limit from
            // below. Upstream's `TRUE` takes the span above, so where the derivatives
            // jump at the knot (C0 at a rational circle's double knot, #1435; a G2 not
            // C2 loft, #2091) the piece's last sample was the next span's value: the
            // steps shrank toward every knot, and underflowed at tight accuracies
            // (WR-670). An ascending piece's upper end is b, a descending one's a; its
            // lower end lies in the span above it, upstream's side.
            let piece_eval = if b > a {
                eval.with_v_end_from_below(b)
            } else {
                eval.with_v_end_from_below(a)
            };
            // A failed inner integration is not a zero-area contribution.
            runge_kutta_ode_integrate(
                &piece_eval,
                &mut piece_y,
                a,
                b,
                self.iso_curve_accuracy,
                (b - a) / 2.0,
                self.y_scale,
            )?;
            for (total, part) in dy.iter_mut().zip(piece_y.iter()) {
                *total += *part;
            }
            a = b;
        }
        Ok(dy)
    }
}

/// `sm_SurfaceKnotsInside` (the SolidCraft fork's tangency-labs/smlib@08d9a14): the
/// unique knots of a B-spline-kind surface in `param`'s direction strictly inside
/// `(lo, hi)`, ascending; none for a surface not of the B-spline kind (smooth
/// everywhere). The knots are read as upstream's virtual `GetKnots` does, with the NURB
/// of a lazy analytic surface made ([`Surface::knots_with_nurb`]).
///
/// # Errors
///
/// Those of [`Surface::is_kind_of`] and [`Surface::knots_with_nurb`].
pub fn surface_knots_inside(
    k: &Kernel,
    surface: &Surface,
    param: SurfParamType,
    lo: f64,
    hi: f64,
) -> Result<Vec<f64>> {
    let mut knots = Vec::new();
    if !surface.is_kind_of(crate::surface::surface::p2::B_SPLINE_SURFACE_TYPE)? {
        return Ok(knots);
    }
    let (all, _) = surface.knots_with_nurb(k, param, None)?;
    for &knot in &all {
        if knot > lo && knot < hi {
            knots.push(knot);
        }
    }
    Ok(knots)
}

/// `sm_TrimCurveBreaks` (the SolidCraft fork's tangency-labs/smlib@08d9a14): where the
/// precise-property integrand is not smooth along the UV trim curve `uv_curve` on
/// `surface`: the curve's own knots over its natural interval, and the parameters where
/// it crosses a knot line `u = k` of a B-spline surface (found per knot span by a sign
/// change of `u(t) - k` between `4 (degree + 1)` evenly spaced points, then at most 64
/// bisections). Ascending, the curve's ends included; breaks the integrator cannot step
/// between are merged into one, a curve knot kept over a crossing.
///
/// Not the fork's: the crossings of the lines `v = l` of `v_lines` (ascending), found the
/// same way, are breaks too: banded integration changes its iso-curve base there. The
/// span's points are evaluated once for all the lines.
///
/// # Errors
///
/// `SM_ERR` for fewer than two curve knots; those of the curve's knots, bounding box,
/// degree and evaluation and of [`surface_knots_inside`].
pub fn trim_curve_breaks(
    k: &Kernel,
    uv_curve: &Curve,
    surface: &Surface,
    v_lines: &[f64],
) -> Result<Vec<f64>> {
    let mut breaks = Vec::new();
    let ivl = uv_curve.natural_interval();
    let (knots, _) = uv_curve.knots(k, Some(&ivl))?;
    if knots.len() < 2 {
        return Err(Failure::new(
            "topology::face::trim_curve_breaks",
            TopologyFailure::Defect {
                why: "the UV trim curve has fewer than two knots in its natural \
                    interval; a B-spline curve has at least the knots at its two \
                    ends",
            },
        )
        .into_error());
    }
    let req = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let bbox = uv_curve
        .calculate_bounding_box(k, &uv_curve.natural_interval(), req, true)?
        .normal
        .ok_or_else(|| null("trim_curve_breaks: bounding box not computed"))?;
    let u_lines = surface_knots_inside(k, surface, SurfParamType::U, bbox.min().x, bbox.max().x)?;
    let (v_lo, v_hi) = (bbox.min().y, bbox.max().y);
    // (the lines in either direction: `(true, l)` for `u = l`, `(false, l)` for `v = l`)
    let lines: Vec<(bool, f64)> = u_lines
        .iter()
        .map(|&l| (true, l))
        .chain(
            v_lines
                .iter()
                .filter(|&&l| l > v_lo && l < v_hi)
                .map(|&l| (false, l)),
        )
        .collect();

    let samples = 4 * (uv_curve.degree()? + 1);
    let coordinate = |t: f64, along_u: bool| -> Result<f64> {
        let p = uv_curve.evaluate_point(k, t)?;
        Ok(if along_u { p.x } else { p.y })
    };
    let mut points: Vec<(f64, Point2)> = Vec::new();
    for pair in knots.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        breaks.push(a);
        if lines.is_empty() {
            continue;
        }
        points.clear();
        for i in 0..=samples {
            // (`(dB - dA) * iS / lSamples`: an unsigned count converted to double)
            let t = if i == 0 {
                a
            } else {
                a + (b - a) * (i as f64) / (samples as f64)
            };
            let p = uv_curve.evaluate_point(k, t)?;
            points.push((t, Point2::new(p.x, p.y)));
        }
        for &(along_u, line) in &lines {
            let at = |p: &Point2| if along_u { p.x } else { p.y };
            for (i, pair) in points.windows(2).enumerate() {
                let &[(t0, p0), (t1, p1)] = pair else {
                    continue;
                };
                let (u0, u1) = (at(&p0), at(&p1));
                if (u0 - line) * (u1 - line) < 0.0 {
                    let mut lo = t0;
                    let mut hi = t1;
                    let mut u_lo = u0;
                    let mut bisections = 0;
                    while bisections < 64 && hi - lo > EFF_ZERO * (1.0 + hi.abs()) {
                        let mid = 0.5 * (lo + hi);
                        let u_mid = coordinate(mid, along_u)?;
                        if (u_lo - line) * (u_mid - line) <= 0.0 {
                            hi = mid;
                        } else {
                            lo = mid;
                            u_lo = u_mid;
                        }
                        bisections += 1;
                    }
                    breaks.push(0.5 * (lo + hi));
                } else if u1 == line && i + 1 < samples && (along_u || u0 != line) {
                    // (a trim lying along a v line breaks where it reaches it, not at
                    // every point it has on it)
                    breaks.push(t1);
                }
            }
        }
    }
    if let Some(&last) = knots.last() {
        breaks.push(last);
    }
    breaks.sort_by(f64::total_cmp);

    // A crossing found next to a knot (a corner of the trim curve on a knot line) is the
    // knot: breaks the integrator cannot step between are one, the curve's own knots and
    // ends kept. The integrator takes no step when its ends are `SM_ARE_SAME` or its
    // first step is `SM_ARE_SAME` as `SM_EFF_ZERO`, and the first step is half the span.
    let unsteppable = |a: f64, b: f64| {
        are_same(a, b) || are_same(0.5 * (b - a), EFF_ZERO) || 0.5 * (b - a) < EFF_ZERO
    };
    let mut distinct: Vec<f64> = Vec::new();
    for &brk in &breaks {
        if let Some(prev) = distinct.last_mut() {
            if unsteppable(*prev, brk) {
                if knots.contains(&brk) {
                    *prev = brk;
                }
                continue;
            }
        }
        distinct.push(brk);
    }
    Ok(distinct)
}

// ---- face curves ----------------------------------------------------------------------------

/// `new SmBSplineCurve(*SM_CAST_PTR(SmBSplineCurve, pCurve))`: the copy constructor of
/// the `SmBSplineCurve` part of a curve of a B-spline-derived kind (a slicing copy),
/// `None` for other kinds (the cast is null).
fn bspline_slice(curve: &Curve) -> Option<Curve> {
    let base = match curve.kind() {
        CurveKind::BSpline(c) => c.clone(),
        CurveKind::Line(c) => c.base.clone(),
        CurveKind::Ellipse(c) => c.base().clone(),
        CurveKind::Hyperbola(c) => c.base().clone(),
        CurveKind::Parabola(c) => c.base().clone(),
        _ => return None,
    };
    Some(Curve::from(base))
}

/// A trimmed slicing copy ([`bspline_slice`]) of `curve`; the trim's error after the
/// copy was made is returned with it.
fn trimmed_slice(k: &Kernel, curve: &Curve, interval: &Extent1d) -> Option<(Curve, Result<()>)> {
    let mut copy = bspline_slice(curve)?;
    let mut trim = *interval; // may snap sIvl by tol to existing knots
    let r = copy.trim(k, &mut trim, TrimMode::Notify);
    Some((copy, r))
}

/// The result of [`create_curves_by_trimming`].
#[derive(Debug, Clone, Default)]
pub struct TrimmedCurves {
    /// `cpOptNew3DCurves`: the 3D curves trimmed to the face (when asked for; B-spline
    /// copies, as the UV curves).
    pub curves_3d: Option<Vec<Curve>>,
    /// `cpOptNewUVCurves`: the UV curves trimmed to the face (when asked for; `None`
    /// entries for intervals of a non-B-spline UV curve). Upstream copies the
    /// `SmBSplineCurve` part of a derived curve (a line, conic, ...), so these are
    /// B-spline curves.
    pub uv_curves: Option<Vec<Option<Curve>>>,
}

/// `CreateCurvesByTrimming`: the parts of the given curves on the face (inside or on
/// its boundary). With UV curves the trimming classifies them in UV space (3D curves,
/// when also given, are trimmed in sync), else the 3D curves are classified in 3D.
/// `curve_tolerance` is the tolerance the curves were built to (the face tolerance is
/// used when larger or not given). `want_3d` / `want_uv` ask for the outputs.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a face
/// without surface (UV trimming) or a missing 3D curve (3D trimming) or no curves
/// (upstream dereferences them); [`SolidError::Unported`] from the classification.
#[allow(clippy::too_many_arguments)]
pub fn create_curves_by_trimming(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    curve_tolerance: Option<f64>,
    curves_3d: Option<&[Option<Curve>]>,
    uv_curves: Option<&[Option<Curve>]>,
    want_3d: bool,
    want_uv: bool,
) -> Result<TrimmedCurves> {
    curves_by_trimming(
        k,
        b,
        f,
        curve_tolerance,
        curves_3d,
        uv_curves,
        want_3d,
        want_uv,
    )
}

/// [`create_curves_by_trimming`] for a caller that holds only `&Brep`
/// (`intersect::topology_solver`'s face silhouettes, whose objects lend the face's
/// B-rep read-only): the classifications run on a private copy of the B-rep
/// ([`classify_curve_on_face`]), so their lazy edits are dropped.
///
/// # Errors
///
/// As [`create_curves_by_trimming`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn create_curves_by_trimming_snapshot(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    curve_tolerance: Option<f64>,
    curves_3d: Option<&[Option<Curve>]>,
    uv_curves: Option<&[Option<Curve>]>,
    want_3d: bool,
    want_uv: bool,
) -> Result<TrimmedCurves> {
    curves_by_trimming(
        k,
        b,
        f,
        curve_tolerance,
        curves_3d,
        uv_curves,
        want_3d,
        want_uv,
    )
}

/// `CreateCurvesByTrimming` on `b` (see [`QueryBrep`]).
#[allow(clippy::too_many_arguments)]
fn curves_by_trimming<B: QueryBrep>(
    k: &Kernel,
    mut b: B,
    f: FaceId,
    curve_tolerance: Option<f64>,
    curves_3d: Option<&[Option<Curve>]>,
    uv_curves: Option<&[Option<Curve>]>,
    want_3d: bool,
    want_uv: bool,
) -> Result<TrimmedCurves> {
    // locals
    let mut new_3d: Vec<Curve> = Vec::new();
    let mut new_uv: Vec<Option<Curve>> = Vec::new();

    // get max allowed distance from output 3DCurves to face
    let face_tol = tolerance(b.brep(), f)?;
    let tol_3d = match curve_tolerance {
        Some(t) => face_tol.max(t),
        None => face_tol,
    };

    if let Some(uv_list) = uv_curves {
        // a reasonable 2d tolerance based on the 3d tol
        let surf = surface_deref(b.brep(), f)?;
        let uv_scale = approx_derivative_lengths(k, surf, &uv_domain(b.brep(), f)?)?;
        let mut uv_scale_avg = 0.5 * (uv_scale.x + uv_scale.y);
        if uv_scale_avg < tol_3d / 1000.0 {
            uv_scale_avg = tol_3d / 1000.0;
        }
        let tol_uv = tol_3d / uv_scale_avg;

        // for every UVCurve
        for (i, uv) in uv_list.iter().enumerate() {
            // skip missing or degenerate UVTrimCurves
            let Some(curve) = uv else { continue };
            if curve.is_degenerate(k, EFF_ZERO, None)? {
                continue;
            }

            // classify the UVCurve against the face
            let intervals = b.classify_curve(k, f, curve, true, tol_uv, 20)?;

            // for every curve classification
            for ivl in &intervals {
                let scaled_zero = EFF_ZERO * (1.0 + ivl.interval.max().abs());

                // skip degenerate parametric length intervals
                if ivl.interval.max() - ivl.interval.min() < scaled_zero {
                    continue;
                }

                // when interval classifies to face or edge
                if ivl.mid.point_class() == PointClassType::Face
                    || ivl.mid.point_class() == PointClassType::Edge
                {
                    // When saving 3DCurves - place trimmed 3DCurve copy into s3DCurves array
                    if want_3d {
                        if let Some(list) = curves_3d {
                            let c3 = list
                                .get(i)
                                .and_then(Option::as_ref)
                                .ok_or_else(|| null("CreateCurvesByTrimming: missing 3D curve"))?;
                            let (copy, r) =
                                trimmed_slice(k, c3, &ivl.interval).ok_or_else(|| {
                                    null("CreateCurvesByTrimming: 3D curve is not a B-spline")
                                })?;
                            r?;
                            new_3d.push(copy);
                        }
                    }

                    // place trimmed UVcurve copy into sUVCurves array (added before
                    // trimming)
                    match trimmed_slice(k, curve, &ivl.interval) {
                        Some((copy, r)) => {
                            new_uv.push(Some(copy));
                            r?;
                        }
                        None => new_uv.push(None),
                    }
                }
            }
        }
    } else {
        // Must be 3D trimming only
        let list = curves_3d.ok_or_else(|| null("CreateCurvesByTrimming: no curves to trim"))?;

        // for every 3DCurve
        for c in list {
            let curve = c
                .as_ref()
                .ok_or_else(|| null("CreateCurvesByTrimming: missing 3D curve"))?;

            // skip degenerate curves
            if curve.is_degenerate(k, EFF_ZERO, None)? {
                continue;
            }

            // Classify the curve against the face
            let intervals = b.classify_curve(k, f, curve, false, tol_3d, 20)?;

            for ivl in &intervals {
                if ivl.mid.point_class() == PointClassType::Face
                    || ivl.mid.point_class() == PointClassType::Edge
                {
                    // place a trimmed curve copy into output
                    let (copy, r) = trimmed_slice(k, curve, &ivl.interval).ok_or_else(|| {
                        null("CreateCurvesByTrimming: 3D curve is not a B-spline")
                    })?;
                    r?;
                    new_3d.push(copy);
                }
            }
        }
    }

    // Now set output
    Ok(TrimmedCurves {
        curves_3d: want_3d.then_some(new_3d),
        uv_curves: want_uv.then_some(new_uv),
    })
}

/// The result of [`create_curves_from_face`].
#[derive(Debug, Clone, Default)]
pub struct FaceCurves {
    /// `rCurveLoops`: the number of curves of each edge loop.
    pub curve_loops: Vec<u64>,
    /// `pOpt3DCurves`: copies of the edge curves trimmed to their edges (when asked).
    pub curves_3d: Option<Vec<Curve>>,
    /// `pOptUVCurves`: copies of the UV trim curves, with gap-filling UV lines when
    /// only UV curves are asked for (when asked).
    pub uv_curves: Option<Vec<Curve>>,
    /// `rCurveOrients`: each curve's orientation in its loop.
    pub curve_orients: Vec<OrientType>,
    /// `rLoopPoints`: the point of each vertex loop.
    pub loop_points: Vec<Point3>,
    /// (not upstream) The indices into `uv_curves` of the gap-filling UV lines: where two
    /// consecutive edge uses of a loop end at one vertex at two parameters (a pole), so
    /// they stand for no edge of the face.
    pub filled_gaps: Vec<usize>,
    /// (not upstream) The edge of each curve of `curves_3d`, in the same order (filled
    /// only when 3D curves are asked for).
    pub edges: Vec<EdgeId>,
    /// (not upstream) The edge use each curve of the loops stands for, in their order (the
    /// order of `uv_curves`, and of `curves_3d` where that is asked for alone); `None` for a
    /// gap-filling UV line.
    pub uses: Vec<Option<EdgeuseId>>,
}

/// `CreateCurvesFromFace`: copies of the face's loop curves (3D and/or UV) of the face
/// use with orientation `orientation`, ready for building a face from curves.
///
/// # Errors
///
/// `SM_ERR` when neither curve kind is asked for; [`SolidError::NotFound`] for a
/// dangling id; [`SolidError::InvalidInput`] for missing topology upstream dereferences;
/// those of the evaluations and copies; [`SolidError::Unported`] for edge loops
/// (`SmSurface::DropCurve`, `SmSurface::DropPoint` and the others of
/// [`crate::topology::edgeuse::p3`] when a UV trim curve must be made).
pub fn create_curves_from_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    orientation: OrientType,
    want_3d: bool,
    want_uv: bool,
) -> Result<FaceCurves> {
    // check state
    if !want_3d && !want_uv {
        // Need one or the other
        return Err(SolidError::topology(OP, TopologyFailure::NoCurvesAskedFor));
    }

    // init outputs
    let mut out = FaceCurves {
        curves_3d: want_3d.then(Vec::new),
        uv_curves: want_uv.then(Vec::new),
        ..FaceCurves::default()
    };

    // select faceuse by orientation - get its loopuses
    let up =
        upward_faceuse(b, f)?.ok_or_else(|| null("CreateCurvesFromFace: face without face use"))?;
    let fu = if eu1::faceuse_orientation(b, up)? == orientation {
        up
    } else {
        eu1::faceuse_mate(b, up)?
            .ok_or_else(|| null("CreateCurvesFromFace: face use without mate"))?
    };
    let loopuses = eu1::faceuse_loopuses(b, fu, false, None)?;

    let uv_size = uv_domain(b, f)?.size();
    let hundredth_size = uv_size.length() / 100.0;

    // for every loop
    for lu in loopuses {
        // branch on Loop Type (vertex or edge loop)
        if let LoopuseStart::Vertexuse(_) = b.loopuse(lu)?.start {
            // add point locations of face's vertex loops
            let vus = loopuse_vertexuses(b, lu)?;
            let vu = vus
                .first()
                .copied()
                .flatten()
                .ok_or_else(|| null("CreateCurvesFromFace: vertex loop without vertex use"))?;
            let v = vu1::vertex(b, vu)?
                .ok_or_else(|| null("CreateCurvesFromFace: vertex use without vertex"))?;
            out.loop_points.push(b.vertex(v)?.point);
            continue;
        }

        // edge loop branch: get loop->edgeuses
        let edgeuses = eu1::loopuse_edgeuses(b, lu)?;
        out.curve_loops.push(edgeuses.len() as u64);

        let last_eu = *edgeuses
            .last()
            .ok_or_else(|| null("CreateCurvesFromFace: edge loop without edge uses"))?;
        let mut last_uv = normalized_evaluate_uv(k, b, last_eu, 1.0)?;

        // iter every edgeuse in this loop
        for &eu in &edgeuses {
            // evaluate edgeuse start point
            let curr_uv = normalized_evaluate_uv(k, b, eu, 0.0)?;

            // when saving just UVCurves
            // (not upstream, solidcraft#31827) The domain's diagonal mixes the units of its two
            // directions: on a pointed cone u runs over 1 whatever its size and v over its
            // height, so from a height of sqrt(9999) the gap at the apex, all of u, is below a
            // hundredth of it. A gap above a hundredth of the domain in its own direction is
            // filled too where its line is proved one point of the surface (a pole).
            let gap = curr_uv - last_uv;
            let wide = gap.x.abs() > uv_size.x / 100.0 || gap.y.abs() > uv_size.y / 100.0;
            let at_pole = |b: &Brep| {
                let at = |p: Point3| Point2::new(p.x, p.y);
                uv_line_at_pole(k, b, f, at(last_uv), at(curr_uv), b.tolerance())
            };
            if want_uv
                && !want_3d
                && (last_uv.distance(curr_uv) > hundredth_size || (wide && at_pole(b)))
            {
                // fill the gap with a line segment - add segment to output
                let line = BSplineCurve::create_line_segment(2, last_uv, curr_uv)?;
                if let Some(list) = out.uv_curves.as_mut() {
                    out.filled_gaps.push(list.len());
                    list.push(Curve::from(line));
                }
                out.uses.push(None);
                out.curve_orients.push(OrientType::Same);
                if let Some(n) = out.curve_loops.last_mut() {
                    *n += 1;
                }
            }

            // move the lastUV point to end of this Edgeuse
            last_uv = normalized_evaluate_uv(k, b, eu, 1.0)?;

            // put this curve's orientation into output
            out.curve_orients.push(eu1::orientation(b, eu)?);
            out.uses.push(Some(eu));

            // when saving UVCurves
            if want_uv {
                let uv_curve = get_or_create_uv_trim_curve(k, b, eu)?;
                let copy = uv_curve.copy(k)?;
                // NER(SM_CAST_PTR(SmBSplineCurve, pNewUV))
                if bspline_slice(&copy).is_none() {
                    return Err(Failure::new(
                        OP,
                        TopologyFailure::Defect {
                            why: "the copy of the edge use's UV trim curve is not a B-spline \
                                curve; the kernel makes UV trim curves only as B-spline curves \
                                and a copy keeps its curve's kind",
                        },
                    )
                    .with_status(SM_ERR_NULL_POINTER)
                    .into_error());
                }
                if let Some(list) = out.uv_curves.as_mut() {
                    list.push(copy);
                }
            }

            // when saving 3DCurves - place copy of 3DCurve in output
            if want_3d {
                let e = edge_deref(b, eu)?;
                let mut ivl = b.edge(e)?.interval;
                let mut copy = edge_curve(b, e)?.copy(k)?;
                copy.trim(k, &mut ivl, TrimMode::Notify)?;
                if let Some(list) = out.curves_3d.as_mut() {
                    list.push(copy);
                    out.edges.push(e);
                }
            }
        }
    }

    // all done
    Ok(out)
}

// ---- UV trim curve helpers ------------------------------------------------------------------

/// The holder of `eu`'s UV trim curve (the curve `GetUVTrimCurve` returns), which
/// upstream dereferences.
fn uv_trim_curve_holder(b: &Brep, eu: EdgeuseId) -> Result<EdgeuseId> {
    match eu1::uv_trim_curve(b, eu)? {
        (Some(_), Some(owner)) => Ok(owner),
        _ => Err(null("edge use without UV trim curve")),
    }
}

/// The UV trim curve held by `holder`.
fn held_curve(b: &Brep, holder: EdgeuseId) -> Result<&Curve> {
    b.edgeuse(holder)?
        .uv_trim_curve
        .as_ref()
        .ok_or_else(|| null("edge use without UV trim curve"))
}

/// Mutable access to the UV trim curve held by `holder`.
fn held_curve_mut(b: &mut Brep, holder: EdgeuseId) -> Result<&mut Curve> {
    b.edgeuse_mut(holder)?
        .uv_trim_curve
        .as_mut()
        .ok_or_else(|| null("edge use without UV trim curve"))
}

/// [`edit_end_point`] of the UV trim curve `holder` holds, between the
/// `Notify(SM_NO_PRE_EDIT / SM_NO_POST_EDIT, this, SM_NO_GET_OWNER(this), NULL)` calls
/// `SmBSplineCurve::EditEndPoint` makes (`SM_NO_GET_OWNER` is null): the curve is
/// notified under its kernel-issued identity in `env`'s context. A callback walking
/// the curve's owner reads the edge use `holder` and its edge
/// ([`object::report_owner_link`], identities from `env`'s `key_of`). An edit that
/// fails sends no `SM_NO_POST_EDIT`, as upstream's `SER` returns. The curve's object
/// cache, which `SmCurve::Notify` drops before an edit, has no counterpart on a UV trim
/// curve here. Without a context the edit notifies nobody.
///
/// # Errors
///
/// Those of [`edit_end_point`], of the attribute handlers ([`a_object::notify`]);
/// `InvalidInput` for an exhausted identity domain.
#[allow(clippy::too_many_arguments)]
fn notified_end_point_edit(
    b: &mut Brep,
    env: Option<&mut NotifyEnv<'_>>,
    holder: EdgeuseId,
    point: Point3,
    edit_start: bool,
    weight: Option<f64>,
    on: Option<(&Kernel, &Surface)>,
) -> Result<()> {
    let edit = |c: &mut Curve| edit_end_point(c, point, edit_start, weight, on);
    match env.filter(|e| e.context.is_some()) {
        Some(env) => notify_around_edit(b, env, holder, edit),
        None => edit(held_curve_mut(b, holder)?),
    }
}

/// `edit` of the UV trim curve `holder` holds, between `SM_NO_PRE_EDIT` and
/// `SM_NO_POST_EDIT` with the curve as caller and first data object, after reporting
/// the curve's and the edge use's owner links.
fn notify_around_edit(
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    holder: EdgeuseId,
    edit: impl Fn(&mut Curve) -> Result<()>,
) -> Result<()> {
    let holder_ref = (env.key_of)(EntityRef::Edgeuse(holder));
    let edge_ref = eu1::edge(b, holder)?.map(|e| (env.key_of)(EntityRef::Edge(e)));
    let this = {
        let curve = held_curve_mut(b, holder)?;
        let Some(ctx) = env.context.as_deref_mut() else {
            return Err(null("FixUVTrimCurves: no context"));
        };
        ObjectRef {
            type_code: curve.type_code(),
            key: ctx.geometry_key(curve.notify_identity_slot())?,
        }
    };
    // (the links a callback reads through GetOwner() / GetEdge())
    object::report_owner_link(env.context.as_deref_mut(), this.key, Some(holder_ref));
    object::report_owner_link(env.context.as_deref_mut(), holder_ref.key, edge_ref);
    let notify = |env: &mut NotifyEnv<'_>, operation| {
        a_object::notify(
            env.attributes,
            env.context.as_deref_mut(),
            operation,
            this,
            Some(this),
            None,
            None,
        )
    };
    notify(env, NotifyOperation::PreEdit)?;
    edit(held_curve_mut(b, holder)?)?;
    notify(env, NotifyOperation::PostEdit)
}

/// Not upstream (#14257): how far along a UV trim's control polygon an end move reaches,
/// in gaps ([`spread_end_move`]). It is the ratio `sm_FixUVTrimCurves` already calls
/// small: a gap above a twentieth of the face's UV domain is left alone.
const END_MOVE_REACH: f64 = 20.0;

/// Not upstream (#14257): moves the control points next to the start (`edit_start`) or
/// end of a UV trim part of the way to the UV point `target`, before `EditEndPoint`
/// puts the end control point on it.
///
/// Upstream moves the end control point alone ("no protection from introducing kinks").
/// Where the gap is not small against the end control leg, that turns the leg by any
/// angle: a gap of 1.04e-4 at an end leg of 3.9e-5 hooked an imported trim back on
/// itself (radius of curvature 7.2e-5 on a trim 0.73 long).
///
/// With `g` the gap from the end control point to `target` and `d_i` the length of the
/// control polygon from the end to control point `i`, the move stops at control point
/// `j`: the second one when the end leg is at least `END_MOVE_REACH * g` long, else the
/// first with `d_j >= END_MOVE_REACH * g` at which the knots keep the curve
/// tangent-continuous, else the far end. Control point `i < j` moves by `1 - d_i / d_j`
/// of the gap; `j` and the control points past it stay. Then, on the Euclidean control
/// polygon:
/// - No point of the trim moves by more than `g`: a point of the curve is a convex
///   combination of control points (positive weights), each moved along the gap by a
///   share in `[0, 1]`. The far end does not move.
/// - A control leg `l` before `j` changes by `|l| g / d_j` along the gap, so it turns by
///   at most `asin(g / d_j)`, which is at most `asin(1 / END_MOVE_REACH)` (2.9 degrees)
///   unless the whole control polygon is shorter than the reach.
/// - Legs before `j` that were parallel stay parallel, so no tangent break is added at a
///   knot of full multiplicity before `j`. None is added at `j` either, where the knots
///   allow none, but for a trim of degree 1 stopped at its second control point: its end
///   leg turns at that corner, by the bound above.
/// - With an end leg of at least `END_MOVE_REACH * g` the end control point moves alone,
///   as upstream.
///
/// A control polygon of length zero has nothing to spread the move over: its end control
/// point moves alone.
///
/// Not upstream (#21226): with the trim's surface `on`, the same test is also made on the
/// surface, and the move reaches as far as the farther of the two asks. There `g` is the
/// distance between the surface's points at the end control point and at `target`, and
/// `d_i` the length of the polygon of the surface's points at the control points. A trim
/// is read on its surface, whose parameters may stretch the gap more than the legs: on a
/// cone, a gap of 4.4e-8 against an end leg of 8.5e-6 in (u, v) was 3.5e-6 against about
/// 1.7e-5 on the surface, and the end control point moved alone bent the trim's image to a
/// radius of 1.3e-4. Only where the move stops changes; the shares stay `1 - d_i / d_j` of
/// the gap in (u, v), so every bound above holds as stated, the legs before the stop
/// turning by less. The farther stop is taken only where no control point it moves ends
/// farther past the surface's domain than it was (one on the domain stays on it): past it the
/// trim could leave its face, so the stop in (u, v) stands. Where the surface does not ask
/// for a farther stop and spreading to the `(u, v)` stop moves no interior control point
/// farther on the surface than the 3D endpoint gap, the edit is the one without the surface,
/// bit for bit. Near a singular pole, where the surface speed grows away from the moved end,
/// a small 3D gap can be a large `(u, v)` step whose spread would move interior control
/// points farther in 3D than the endpoint gap itself; when `surface_stop` asks for a closer
/// stop `q < stop` and spreading to `stop` would amplify any interior control point past the
/// 3D endpoint gap, `q` is taken instead.
///
/// # Errors
///
/// `SM_ERR` without a NURB.
fn spread_end_move(
    c: &mut BSplineCurve,
    target: Point3,
    edit_start: bool,
    on: Option<(&Kernel, &Surface)>,
) -> Result<()> {
    use crate::nurbs::math::{NOW, NOZ};
    let cur = c.get_or_create_gw_nurb()?;
    let degree = cur.degree();
    let knots = cur.knots();
    // each control point from the moved end: its Euclidean point, its weight and whether
    // the knots keep the curve tangent-continuous there (fewer than `degree` equal knots)
    let mut poles: Vec<(Point3, f64, bool)> = cur
        .cpts()
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let w = if p.w == NOW { 1.0 } else { p.w };
            let z = if p.z == NOZ { 0.0 } else { p.z };
            let smooth =
                matches!((knots.get(i + 1), knots.get(i + degree)), (Some(a), Some(b)) if a < b);
            (Point3::new(p.x / w, p.y / w, z / w), w, smooth)
        })
        .collect();
    if !edit_start {
        poles.reverse();
    }
    let Some(&(end, ..)) = poles.first() else {
        return Ok(());
    };
    let delta = target - end;
    let gap = delta.length();

    // d_i, and the control point j the move stops at with d_j
    let mut reach = Vec::new();
    let (mut at, mut d) = (end, 0.0);
    for (p, ..) in &poles {
        d += at.distance(*p);
        reach.push(d);
        at = *p;
    }
    let last = poles.len().saturating_sub(1);
    let stop = poles
        .iter()
        .zip(&reach)
        .enumerate()
        .find(|&(q, (&(_, _, smooth), &d))| {
            q == last || ((q == 1 || (q > 1 && smooth)) && d >= END_MOVE_REACH * gap)
        })
        .map(|(q, (_, &d))| (q, d));
    let Some((stop, length)) = stop else {
        return Ok(());
    };
    // the farther stop the same test asks for on the surface, its length still in (u, v),
    // taken where no control point it moves ends farther past the surface's domain than it
    // was: one on the domain stays on it, and one already off it (a trim's control points
    // need not lie on its surface's domain, only its curve) is not moved farther off. Each
    // direction is compared alone, so a coordinate the move leaves as it is compares equal.
    let (stop, length) = match on {
        Some((k, s)) => match surface_stop(k, s, &poles, target, last)? {
            Some(q) if q > stop => {
                let length_q = reach.get(q).copied().unwrap_or(length);
                let domain = s.natural_uv_domain_with_nurb(k)?;
                let (lo, hi) = (domain.min(), domain.max());
                let past = |x: f64, a: f64, b: f64| (a - x).max(x - b).max(0.0);
                let stays = poles
                    .iter()
                    .zip(&reach)
                    .take(q)
                    .skip(1)
                    .all(|(&(p, ..), &d)| {
                        let moved = p + delta * (1.0 - d / length_q);
                        past(moved.x, lo.x, hi.x) <= past(p.x, lo.x, hi.x)
                            && past(moved.y, lo.y, hi.y) <= past(p.y, lo.y, hi.y)
                    });
                if stays {
                    (q, length_q)
                } else {
                    (stop, length)
                }
            }
            Some(q) if q < stop && length > 0.0 => {
                // Near a singular pole, a small 3D gap can be a large UV step that
                // spreading along the control polygon amplifies on faster interior
                // speed. Keep the 3D stop when spreading to `stop` moves an interior
                // control point farther on the surface than the 3D endpoint gap.
                let domain = s.natural_uv_domain_with_nurb(k)?;
                let at = |p: Point3| s.evaluate_point(k, domain.clamp_point(Point2::new(p.x, p.y)));
                let end_gap_3d = at(target)?.distance(at(end)?);
                let mut amplifies = false;
                if end_gap_3d.is_finite() {
                    for (&(p, ..), &d) in poles.iter().zip(&reach).take(stop).skip(1) {
                        let moved = p + delta * (1.0 - d / length);
                        let move_3d = at(moved)?.distance(at(p)?);
                        if move_3d.is_finite() && move_3d > end_gap_3d {
                            amplifies = true;
                            break;
                        }
                    }
                }
                if amplifies {
                    (q, reach.get(q).copied().unwrap_or(length))
                } else {
                    (stop, length)
                }
            }
            _ => (stop, length),
        },
        None => (stop, length),
    };
    if gap <= 0.0 || length <= 0.0 {
        return Ok(());
    }
    // how far each control point past the end moves
    let held = match on {
        Some((k, s)) => held_corner_moves(k, s, &poles, &reach, target, stop)?,
        None => None,
    };
    let moves = held.unwrap_or_else(|| {
        let shares = reach.iter().take(stop).map(|d| delta * (1.0 - d / length));
        shares.collect()
    });

    let cpts = cur.cpts_mut();
    let from_end: Box<dyn Iterator<Item = &mut crate::nurbs::math::CPoint>> = if edit_start {
        Box::new(cpts.iter_mut())
    } else {
        Box::new(cpts.iter_mut().rev())
    };
    for (p, (&(_, w, _), &by)) in from_end.zip(poles.iter().zip(&moves)).skip(1) {
        // (homogeneous coordinates: the Euclidean move times the weight)
        p.x += w * by.x;
        p.y += w * by.y;
        if p.z != NOZ {
            p.z += w * by.z;
        }
    }
    Ok(())
}

/// Not upstream: how many times farther than [`spread_end_move`] asks the move of a corner that
/// stays on its line is spread ([`held_corner_moves`]). A leg of the trim, or of its image, then
/// turns by at most `asin(1 / (4 END_MOVE_REACH))`, 0.72 degrees, within the degree the check of
/// a B-spline curve allows at a knot ([`COSINE_TOL`]).
const HELD_CORNER_REACH: f64 = 4.0;

/// Not upstream: the moves of a UV trim's control points `poles`, from the moved end, when the
/// trim has a corner before the control point `stop` that its surface's parameters make: a point
/// on a line `u = c` or `v = c` across which the surface's speed jumps, the trim bent there so
/// that its image is not ([`turns_with_parameters`]). Such a corner belongs on that line. Moved
/// off it, both its sides are read with one side's speed, and the image has a kink that the edge
/// has not.
///
/// The end's move is then made of two parts:
/// - The piece from the end to the corner is scaled about the corner, until its end is as far
///   from the line as `target`. With `e`, `t` and `c` the end, `target` and the corner measured
///   across the line, the scale is `(t - c) / (e - c)`. Its directions stay.
/// - The rest of the move is along the line. That piece and the corner take all of it, so the
///   directions still stay, and past the corner it is spread as [`spread_end_move`] spreads the
///   move of an end, [`HELD_CORNER_REACH`] times as far.
///
/// `None` keeps the move as it is: no such corner, a target on the line or past it, an end piece
/// that would be no longer than the zone tolerance on the surface, a control point that would move
/// farther on the surface than the end does or go farther past the surface's domain than it was,
/// or a corner whose image would turn once moved, its own turn before and the move's together.
///
/// # Errors
///
/// Those of the surface's domain and evaluation.
fn held_corner_moves(
    k: &Kernel,
    s: &Surface,
    poles: &[(Point3, f64, bool)],
    reach: &[f64],
    target: Point3,
    stop: usize,
) -> Result<Option<Vec<Vec3>>> {
    let mut found = None;
    for (index, around) in (1..stop).zip(poles.windows(3)) {
        if let &[(before, ..), (corner, _, false), (after, ..)] = around {
            if let Some(across_u) = turns_with_parameters(k, s, [before, corner, after])? {
                found = Some((index, corner, across_u));
                break;
            }
        }
    }
    let (Some((index, corner, across_u)), Some(&(end, ..))) = (found, poles.first()) else {
        return Ok(None);
    };
    let split = |p: Point3| if across_u { (p.x, p.y) } else { (p.y, p.x) };
    let ((e, e_on), (t, t_on), (c, c_on)) = (split(end), split(target), split(corner));
    let scale = (t - c) / (e - c);
    let rest = t_on - c_on - scale * (e_on - c_on);
    if !(scale > 0.0 && scale.is_finite() && rest.is_finite()) {
        return Ok(None);
    }
    let along = if across_u {
        Vec3::new(0.0, rest, 0.0)
    } else {
        Vec3::new(rest, 0.0, 0.0)
    };

    let domain = s.natural_uv_domain_with_nurb(k)?;
    let (lo, hi) = (domain.min(), domain.max());
    let at = |p: Point3| s.evaluate_point(k, domain.clamp_point(Point2::new(p.x, p.y)));
    let on_target = at(target)?;
    if on_target.distance(at(corner + along)?) <= k.tolerances.zone_tol_3d {
        return Ok(None);
    }
    let gap = on_target.distance(at(end)?);

    // where the move along the line stops: asked in (u, v) and on the surface
    let last = poles.len().saturating_sub(1);
    let d_c = reach.get(index).copied().unwrap_or(0.0);
    let asked = HELD_CORNER_REACH * rest.abs();
    let in_uv = poles
        .iter()
        .zip(reach)
        .enumerate()
        .skip(index + 1)
        .find(|&(q, (&(_, _, smooth), &d))| {
            q == last || (smooth && d - d_c >= END_MOVE_REACH * asked)
        })
        .map_or(last, |(q, _)| q);
    let past_corner = poles.get(index..).unwrap_or_default();
    let on_surface = surface_stop(
        k,
        s,
        past_corner,
        corner + along * HELD_CORNER_REACH,
        last - index,
    )?;
    let to = on_surface.map_or(in_uv, |q| in_uv.max(q + index));
    let length = reach.get(to).copied().unwrap_or(d_c) - d_c;
    if length <= 0.0 {
        return Ok(None);
    }

    let past = |x: f64, a: f64, b: f64| (a - x).max(x - b).max(0.0);
    let mut moves = Vec::new();
    for (i, (&(p, ..), &d)) in poles.iter().zip(reach).take(to).enumerate() {
        let by = if i < index {
            (corner - p) * (1.0 - scale) + along
        } else {
            along * (1.0 - (d - d_c) / length)
        };
        let q = p + by;
        if past(q.x, lo.x, hi.x) > past(p.x, lo.x, hi.x)
            || past(q.y, lo.y, hi.y) > past(p.y, lo.y, hi.y)
            || (i > 0 && at(q)?.distance(at(p)?) > gap * (1.0 + 1e-9))
        {
            return Ok(None);
        }
        moves.push(by);
    }
    let moved = |i: usize| {
        let by = moves.get(i).copied().unwrap_or_default();
        poles.get(i).map(|&(p, ..)| p + by)
    };
    let (Some(before), Some(on_line), Some(after)) =
        (moved(index - 1), moved(index), moved(index + 1))
    else {
        return Ok(None);
    };
    let straight = turns_with_parameters(k, s, [before, on_line, after])? == Some(across_u);
    Ok(straight.then_some(moves))
}

/// Not upstream: whether the polygon `[before, corner, after]` of a UV trim turns at `corner`
/// and its image on `s` does not, because the surface's speed jumps across the line `u = c`
/// (`Some(true)`) or `v = c` (`Some(false)`) through it: read with one side's speed for both
/// pieces, the image turns too. `None` for any other corner, and where the surface cannot be
/// evaluated.
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation.
fn turns_with_parameters(
    k: &Kernel,
    s: &Surface,
    [before, corner, after]: [Point3; 3],
) -> Result<Option<bool>> {
    let straight = |a: Vec3, b: Vec3| match (a.unitize(), b.unitize()) {
        (Ok(a), Ok(b)) => a.dot(b) > COSINE_TOL,
        _ => false,
    };
    let (arriving, leaving) = (corner - before, after - corner);
    if straight(arriving, leaving) {
        return Ok(None);
    }
    let point = Point2::new(corner.x, corner.y);
    // the image of `tangent`, the surface read on the side of the span above (`true`) or below
    // the corner in each parameter
    let image = |tangent: Vec3, above: [bool; 2]| match s
        .evaluate_1st_derivatives(k, point, above[0], above[1])
    {
        Ok((_, du, dv)) => Ok(Some(du * tangent.x + dv * tangent.y)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    };
    let behind = [arriving.x < 0.0, arriving.y < 0.0];
    let ahead = [leaving.x >= 0.0, leaving.y >= 0.0];
    for across_u in [true, false] {
        // only the side across this line differs between the two pieces
        let from = if across_u {
            [behind[0], ahead[1]]
        } else {
            [ahead[0], behind[1]]
        };
        if from == ahead {
            continue;
        }
        let images = (
            image(arriving, from)?,
            image(arriving, ahead)?,
            image(leaving, ahead)?,
        );
        // straight with each piece on its own side of the line, and not with both on one side
        if let (Some(own), Some(other), Some(next)) = images {
            if straight(own, next) && !straight(other, next) {
                return Ok(Some(across_u));
            }
        }
    }
    Ok(None)
}

/// Not upstream (#21226): where [`spread_end_move`]'s test stops the move when it is made on
/// the surface `s`: the gap between the surface's points at the end control point and at
/// `target`, the reach along the polygon of the surface's points at the control points
/// `poles` (from the moved end, each with whether the knots keep the curve
/// tangent-continuous there; `last` the far end's index). A control point off the surface's
/// domain (a curve's control points need not lie on it) is measured at the nearest point of
/// the domain. `None` without control points or where a distance is not finite: the test in
/// (u, v) then decides alone.
///
/// # Errors
///
/// Those of the surface's domain and evaluation.
fn surface_stop(
    k: &Kernel,
    s: &Surface,
    poles: &[(Point3, f64, bool)],
    target: Point3,
    last: usize,
) -> Result<Option<usize>> {
    let domain = s.natural_uv_domain_with_nurb(k)?;
    let at = |p: Point3| s.evaluate_point(k, domain.clamp_point(Point2::new(p.x, p.y)));
    let Some(&(first, ..)) = poles.first() else {
        return Ok(None);
    };
    let mut previous = at(first)?;
    let gap = at(target)?.distance(previous);
    if !gap.is_finite() {
        return Ok(None);
    }
    let mut d = 0.0;
    for (q, &(p, _, smooth)) in poles.iter().enumerate() {
        let here = at(p)?;
        d += here.distance(previous);
        previous = here;
        if !d.is_finite() {
            return Ok(None);
        }
        if q == last || ((q == 1 || (q > 1 && smooth)) && d >= END_MOVE_REACH * gap) {
            return Ok(Some(q));
        }
    }
    Ok(None)
}

/// Not upstream (#21226): a copy for evaluation of the surface of `eu`'s face, the surface
/// [`edit_uv_end_point`] measures an end move on; `None` without a face or surface.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the copy.
pub fn edgeuse_surface_copy(b: &Brep, eu: EdgeuseId) -> Result<Option<Surface>> {
    let Some(f) = eu1::face(b, eu)? else {
        return Ok(None);
    };
    b.face(f)?
        .surface
        .as_ref()
        .map(Surface::clone_for_evaluation)
        .transpose()
}

/// The end (`edit_start`: the first) of the UV trim curve `curve` moved onto the UV point
/// `uv` as [`fix_uv_trim_curves`] moves it: with the end's own weight for a rational
/// curve, the control points next to the end moving part of the way, as far as the
/// move asks for on `surface` too ([`spread_end_move`]).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a curve that is not a B-spline or line; those of the
/// edit.
pub fn edit_uv_end_point(
    k: &Kernel,
    curve: &mut Curve,
    uv: Point2,
    edit_start: bool,
    surface: Option<&Surface>,
) -> Result<()> {
    let weight = if curve.is_rational()? {
        // (status ignored, as in `fix_uv_trim_curves`)
        Some(curve.ends(k).map_or(crate::math::UNDEF_DOUBLE, |e| {
            if edit_start {
                e.start_weight
            } else {
                e.end_weight
            }
        }))
    } else {
        None
    };
    edit_end_point(
        curve,
        Point3::new(uv.x, uv.y, 0.0),
        edit_start,
        weight,
        surface.map(|s| (k, s)),
    )
}

/// `SmBSplineCurve::EditEndPoint(point, bEditStart, pdWeight)` of a UV trim curve onto
/// the UV point `uv`: `weight` is the end's weight for a rational curve, whose end
/// control point upstream passes multiplied by it. Not upstream: a B-spline's control
/// points next to the end move first ([`spread_end_move`]).
fn edit_end_point(
    curve: &mut Curve,
    uv: Point3,
    edit_start: bool,
    weight: Option<f64>,
    on: Option<(&Kernel, &Surface)>,
) -> Result<()> {
    let point = weight.map_or(uv, |w| uv * w);
    match curve.kind_mut() {
        CurveKind::BSpline(c) => {
            spread_end_move(c, uv, edit_start, on)?;
            c.edit_end_point(point, edit_start, weight)
        }
        CurveKind::Line(l) => {
            // MakeNurb (the SmLine override) when missing, then RefreshAnalytics
            if l.base.gw_nurb().is_none() {
                let _ = l.make_nurb();
            }
            l.base.edit_end_point(point, edit_start, weight)?;
            l.refresh_analytics()
        }
        _ => Err(null(
            "EditEndPoint: UV trim curve is not a B-spline or line",
        )),
    }
}

/// `sm_FixUVTrimCurves`: closes the UV gap between the start of `eu_current`'s UV trim
/// curve and the end of `eu_previous`'s (its clockwise neighbour in the loop) by
/// moving their end control points onto the vertex's UV point, without upstream's trim
/// at their drop points and stretch back over their intervals (WR-255, module docs,
/// #570). The control points next to each end move part of the
/// way with it (`spread_end_move`, not upstream). Gaps below `SM_EFF_ZERO / 10` or above a twentieth of the
/// smaller side of `uv_domain` are left alone. `vertex` is the vertex between the two
/// edge uses; `tol_3d` and `uv_dist_between` (the current UV gap) as upstream.
/// Returns whether the curves were modified.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for missing
/// topology, curves or surface upstream dereferences; those of the curve evaluations
/// and edits.
#[allow(clippy::too_many_arguments)]
pub fn fix_uv_trim_curves(
    k: &Kernel,
    b: &mut Brep,
    eu_current: EdgeuseId,
    eu_previous: EdgeuseId,
    vertex: VertexId,
    tol_3d: f64,
    uv_dist_between: f64,
    uv_domain: &Extent2d,
) -> Result<bool> {
    fix_uv_trim_curves_notified(
        k,
        b,
        eu_current,
        eu_previous,
        vertex,
        tol_3d,
        uv_dist_between,
        uv_domain,
        None,
    )
}

/// [`fix_uv_trim_curves`] whose curve edits notify through `env`: each
/// `EditEndPoint` sends `SM_NO_PRE_EDIT` and `SM_NO_POST_EDIT` with the edited UV trim
/// curve as caller and first data object (`notified_end_point_edit`). Without `env`
/// (or without its context) the edits notify nobody.
///
/// # Errors
///
/// Those of [`fix_uv_trim_curves`]; those of the notifications.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn fix_uv_trim_curves_notified(
    k: &Kernel,
    b: &mut Brep,
    eu_current: EdgeuseId,
    eu_previous: EdgeuseId,
    vertex: VertexId,
    tol_3d: f64,
    uv_dist_between: f64,
    uv_domain: &Extent2d,
    mut env: Option<&mut NotifyEnv<'_>>,
) -> Result<bool> {
    // no work - current gap is zero
    if uv_dist_between < EFF_ZERO / 10.0 {
        return Ok(false);
    }

    // skip relatively large edgeuse/CCWedgeuse gaps
    let uv_size = uv_domain.max() - uv_domain.min();
    let min_domain_size = uv_size.x.min(uv_size.y);
    if uv_dist_between > min_domain_size / 20.0 {
        return Ok(false);
    }

    // locals
    let vertex_point = b.vertex(vertex)?.point;
    let curr_face =
        eu1::face(b, eu_current)?.ok_or_else(|| null("FixUVTrimCurves: edge use without face"))?;
    let nat_domain = surface_deref(b, curr_face)?.natural_uv_domain_with_nurb(k)?;

    let curr_edge = edge_deref(b, eu_current)?;
    let prev_edge = edge_deref(b, eu_previous)?;

    let curr_holder = uv_trim_curve_holder(b, eu_current)?;
    let prev_holder = uv_trim_curve_holder(b, eu_previous)?;
    let curr_ivl = held_curve(b, curr_holder)?.natural_interval();
    let prev_ivl = held_curve(b, prev_holder)?.natural_interval();

    // Get UVTrimCurve End parameters
    let (t_curr, edit_curr_start) = if eu1::orientation(b, eu_current)? == OrientType::Same {
        (curr_ivl.min(), true)
    } else {
        (curr_ivl.max(), false)
    };
    let (t_prev, edit_prev_start) = if eu1::orientation(b, eu_previous)? == OrientType::Same {
        (prev_ivl.max(), false)
    } else {
        (prev_ivl.min(), true)
    };

    // Get Vertexuse UV point. ComputeUVPoint smarter than LocalPointSolve alone.
    let vu = eu1::vertexuse(b, eu_current)?
        .ok_or_else(|| null("FixUVTrimCurves: edge use without vertex use"))?;
    let uv_vertex = match vu1::vertex_face_gap(k, b, vu, false)? {
        Some(gap) => gap.face_uv,
        // (status ignored upstream, passed on as the fork, tangency-labs/smlib 6997962)
        None => vu1::compute_uv_point(k, b, vu, true)?,
    };
    // Keep moved trim endpoints inside the face's UV domain: a seam-wrapped vertex drop
    // (`vertexuse::compute_uv_point`) can land slightly past a periodic bound, which would
    // otherwise pull trim endpoints outside `uv_domain` and fail pointer check #70/#71.
    let mut uv_vertex = uv_domain.clamp_point(uv_vertex);
    // Not upstream (solidcraft#38397): whether one of the trims lies on a periodic seam
    let mut on_seam = false;

    // If either incident trim is an iso-curve lying strictly on a periodic seam boundary,
    // keep the target UV point on that seam boundary when the periodic direction collapses
    // at the vertex (so pinning shifts the vertex by <= 1e-2 * tol_3d) while pulling the
    // seam trim off its boundary would amplify that parameter noise across the face's fast
    // interior (e.g. a sphere's equator) by more than 10x and > 1e-2 * tol_3d. Non-singular
    // seams (cylinders, cones away from the apex) have uniform speed along the seam and are
    // left untouched.
    {
        let surf = surface_deref(b, curr_face)?;
        let closed_u = surf
            .is_closed(k, &nat_domain, SurfParamType::U, None, false)?
            .0;
        let closed_v = surf
            .is_closed(k, &nat_domain, SurfParamType::V, None, false)?
            .0;
        if closed_u || closed_v {
            let curr_c = held_curve(b, curr_holder)?;
            let prev_c = held_curve(b, prev_holder)?;
            let mut candidate = uv_vertex;
            let mut seam_trim: Option<&Curve> = None;
            if closed_u {
                for bound in [nat_domain.min().x, nat_domain.max().x] {
                    if (uv_vertex.x - bound).abs() <= min_domain_size / 20.0 {
                        if trim_lies_on_iso(k, curr_c, true, bound)? {
                            candidate.x = bound;
                            seam_trim = Some(curr_c);
                            break;
                        }
                        if trim_lies_on_iso(k, prev_c, true, bound)? {
                            candidate.x = bound;
                            seam_trim = Some(prev_c);
                            break;
                        }
                    }
                }
            }
            if closed_v {
                for bound in [nat_domain.min().y, nat_domain.max().y] {
                    if (uv_vertex.y - bound).abs() <= min_domain_size / 20.0 {
                        if trim_lies_on_iso(k, curr_c, false, bound)? {
                            candidate.y = bound;
                            seam_trim = Some(curr_c);
                            break;
                        }
                        if trim_lies_on_iso(k, prev_c, false, bound)? {
                            candidate.y = bound;
                            seam_trim = Some(prev_c);
                            break;
                        }
                    }
                }
            }
            on_seam = seam_trim.is_some();
            if candidate != uv_vertex {
                if let Some(trim) = seam_trim {
                    let before_3d = surf.evaluate_point(k, uv_vertex)?;
                    let snapped_3d = surf.evaluate_point(k, candidate)?;
                    let shift_at_vtx = snapped_3d.distance(before_3d);
                    if shift_at_vtx <= 1e-2 * tol_3d {
                        let ivl = trim.natural_interval();
                        let mid = trim.evaluate_point(k, 0.5 * (ivl.min() + ivl.max()))?;
                        let mid_uv = Point2::new(mid.x, mid.y);
                        let tilted_uv = uv_domain.clamp_point(Point2::new(
                            mid_uv.x + 0.5 * (uv_vertex.x - candidate.x),
                            mid_uv.y + 0.5 * (uv_vertex.y - candidate.y),
                        ));
                        let mid_3d = surf.evaluate_point(k, mid_uv)?;
                        let tilted_3d = surf.evaluate_point(k, tilted_uv)?;
                        let tilt_at_mid = tilted_3d.distance(mid_3d);
                        if tilt_at_mid > 10.0 * shift_at_vtx && tilt_at_mid > 1e-2 * tol_3d {
                            uv_vertex = candidate;
                        }
                    }
                }
            }
        }
    }
    let uv_vertex_3d = Point3::new(uv_vertex.x, uv_vertex.y, 0.0);

    // project Vertex drop point to 3d through surface (statuses ignored upstream, passed
    // on as the fork)
    let surf = surface_deref(b, curr_face)?;
    let surf_vertex = surf.evaluate_point(k, uv_vertex)?;
    surf.evaluate_normal(k, uv_vertex, Side::Left, Side::Left)?;

    // edge end points (statuses ignored upstream, passed on as the fork)
    let curr_edge_point = edge_curve(b, curr_edge)?.evaluate_point(k, t_curr)?;
    let prev_edge_point = edge_curve(b, prev_edge)?.evaluate_point(k, t_prev)?;

    // Vertex/SurfVertex and EdgeEnd/SurfVertex gaps (the out-of-tolerance branch only
    // warns upstream)
    let _vertex_gap = surf_vertex.distance(vertex_point);
    let _curr_edge_gap = surf_vertex.distance(curr_edge_point);
    let _prev_edge_gap = surf_vertex.distance(prev_edge_point);
    let _ = tol_3d;

    // Not upstream (#18162): the two trims and their edges' tolerances before they are
    // edited, to ask after the edits whether the tolerance provably covered the trim
    // ([`keep_trim_covered`]).
    let curr_before = trim_before(k, b, eu_current, curr_holder)?;
    let prev_before = trim_before(k, b, eu_previous, prev_holder)?;

    // get current edgeuse->EndWeights (statuses ignored)
    let end_weight = |c: &Curve, start: bool| -> f64 {
        match c.ends(k) {
            Ok(e) => {
                if start {
                    e.start_weight
                } else {
                    e.end_weight
                }
            }
            Err(_) => crate::math::UNDEF_DOUBLE,
        }
    };
    let w_curr = end_weight(held_curve(b, curr_holder)?, edit_curr_start);
    let w_prev = end_weight(held_curve(b, prev_holder)?, edit_prev_start);

    // move Currcurve endPoint to target point (upstream: "no protection from introducing
    // kinks"; here the move is spread, `spread_end_move`)
    let w_curr = held_curve(b, curr_holder)?.is_rational()?.then_some(w_curr);
    // Not upstream (#21226): the moves are also judged on the face's surface, where the
    // trims are read (`spread_end_move`); both edge uses are in a loop of this face.
    let on_surface = surface_deref(b, curr_face)?.clone_for_evaluation()?;
    let on = Some((k, &on_surface));
    notified_end_point_edit(
        b,
        env.as_deref_mut(),
        curr_holder,
        uv_vertex_3d,
        edit_curr_start,
        w_curr,
        on,
    )?;

    // move PrevCurve endPoint to target point
    let w_prev = held_curve(b, prev_holder)?.is_rational()?.then_some(w_prev);
    notified_end_point_edit(
        b,
        env.as_deref_mut(),
        prev_holder,
        uv_vertex_3d,
        edit_prev_start,
        w_prev,
        on,
    )?;

    // Not upstream (#29854): beside a pole a step in UV as wide as the corner's tolerance can be
    // a tenth of a turn, and it turns a trim of one span by that angle all along. A trim it took
    // off its edge is worse than the gap: both are put back, as a wide gap is left above.
    let edited = [
        (eu_current, curr_holder, &curr_before),
        (eu_previous, prev_holder, &prev_before),
    ];
    let poles = ignored(on_surface.get_singularities(k, false, false))?;
    let mut left = false;
    if poles.is_some_and(|found| found.singular | found.approx_singular != 0) {
        for (eu, holder, before) in edited {
            left = left || leaves_edge(k, b, eu, holder, before.as_ref(), tol_3d, &on_surface)?;
        }
    }
    if left {
        for (_, holder, before) in edited {
            let Some(before) = before else { continue };
            let put_back = |c: &mut Curve| {
                *c.kind_mut() = before.trim.kind().clone();
                Ok(())
            };
            match env.as_deref_mut().filter(|env| env.context.is_some()) {
                Some(env) => notify_around_edit(b, env, holder, put_back)?,
                None => put_back(held_curve_mut(b, holder)?)?,
            }
        }
        return Ok(false);
    }

    // Not upstream (#18162): the edits moved the trims' ends in UV, where a step is
    // scaled by the surface's speed in 3D, and upstream leaves the edge tolerances as
    // they were.
    if curr_edge == prev_edge {
        // (two trims of one edge: the second is asked at the tolerance the first left)
        keep_trim_covered(k, b, eu_current, curr_holder, curr_before.as_ref())?;
        keep_trim_covered(k, b, eu_previous, prev_holder, prev_before.as_ref())?;
        return Ok(true);
    }
    let curr_raise = held_raise_to_cover(k, b, eu_current, curr_holder, curr_before.as_ref())?;
    let prev_raise = held_raise_to_cover(k, b, eu_previous, prev_holder, prev_before.as_ref())?;
    if curr_raise.is_none() && prev_raise.is_none() {
        return Ok(true);
    }

    // Not upstream (solidcraft#38397): meeting at the vertex's UV point takes an edge past its
    // tolerance. The trims may meet at the end of one of them instead ([`meet_at_an_end`]).
    let at_vertex = on_seam || k.trims_meet_at_vertex();
    if let (false, Some(curr), Some(prev)) = (at_vertex, &curr_before, &prev_before) {
        let ends = [
            EndToMeet {
                eu: eu_current,
                before: curr,
                t: t_curr,
                edit_start: edit_curr_start,
            },
            EndToMeet {
                eu: eu_previous,
                before: prev,
                t: t_prev,
                edit_start: edit_prev_start,
            },
        ];
        if let Some([curr_trim, prev_trim]) =
            meet_at_an_end(k, b, &ends, &on_surface, uv_domain, vertex_point, tol_3d)?
        {
            for (holder, trim) in [(curr_holder, curr_trim), (prev_holder, prev_trim)] {
                let put = |c: &mut Curve| {
                    *c.kind_mut() = trim.kind().clone();
                    Ok(())
                };
                match env.as_deref_mut().filter(|e| e.context.is_some()) {
                    Some(env) => notify_around_edit(b, env, holder, put)?,
                    None => put(held_curve_mut(b, holder)?)?,
                }
            }
            return Ok(true);
        }
    }
    for (edge, raise) in [(curr_edge, curr_raise), (prev_edge, prev_raise)] {
        if let Some(raise) = raise {
            crate::topology::edge::set_tolerance(b, edge, raise, true, true)?;
        }
    }

    // all done
    Ok(true)
}

/// Not upstream (solidcraft#38397): a UV trim whose end is to meet its neighbour's at a vertex
/// ([`meet_at_an_end`]).
struct EndToMeet<'a> {
    /// The trim's edge use.
    eu: EdgeuseId,
    /// The trim before the repair, with its edge's tolerances.
    before: &'a TrimBefore,
    /// The trim's parameter at the vertex.
    t: f64,
    /// Whether that is the trim's start.
    edit_start: bool,
}

/// Not upstream (solidcraft#38397): the trims of `ends` meeting at the end of one of them, which
/// stays as it was, the other's end moved onto it; `None` where neither end will do.
///
/// Asked where both ends moved onto the vertex's UV point take a trim past its edge's tolerance.
/// Where a surface nearly closes up on itself at the vertex, a gap within rounding is a large step
/// in its parameters: round the foot of a pocket's corner a floor round 0.00007 smaller than the
/// upright one runs on a torus whose inner circle has that radius, and there 1e-8 is a turn of
/// 1e-4. The section across the torus is an iso curve, straight in UV, so its end moved by that
/// turn tilts all of it, 1.2e-3 off its edge where the torus is 11 wide. The trim along the small
/// circle takes the same step without leaving its edge, as the step is small there. So the end of
/// the trim that would be tilted is as good a place to meet: it lies within a hundredth of
/// `tol_3d` of the vertex (asked here, on `surface`), in the face's `uv_domain`, and neither edge
/// needs a wider tolerance (asked of the trim that moves; the other is as it was).
///
/// # Errors
///
/// Those of the evaluations, the edit and the bounds.
fn meet_at_an_end(
    k: &Kernel,
    b: &mut Brep,
    ends: &[EndToMeet<'_>; 2],
    surface: &Surface,
    uv_domain: &Extent2d,
    vertex_point: Point3,
    tol_3d: f64,
) -> Result<Option<[Curve; 2]>> {
    let [curr, prev] = ends;
    for (stays, moves, curr_stays) in [(curr, prev, true), (prev, curr, false)] {
        let end = stays.before.trim.evaluate_point(k, stays.t)?;
        let at = Point2::new(end.x, end.y);
        if uv_domain.clamp_point(at) != at {
            continue;
        }
        let off = surface.evaluate_point(k, at)?.distance(vertex_point);
        if !(off.is_finite() && off <= 1e-2 * tol_3d) {
            continue;
        }
        let mut moved = moves.before.trim.clone();
        edit_uv_end_point(k, &mut moved, at, moves.edit_start, Some(surface))?;
        if raise_to_cover(k, b, moves.eu, &moved, moves.before)?.is_none() {
            let kept = stays.before.trim.clone();
            return Ok(Some(if curr_stays {
                [kept, moved]
            } else {
                [moved, kept]
            }));
        }
    }
    Ok(None)
}

/// Whether every control point (or both ends of a line) of UV trim `curve` lies on the
/// iso-parameter line `u == bound` (`iso_u`) or `v == bound` (`!iso_u`) within scaled
/// `EFF_ZERO`.
fn trim_lies_on_iso(k: &Kernel, curve: &Curve, iso_u: bool, bound: f64) -> Result<bool> {
    use crate::nurbs::math::NOW;
    let zero = EFF_ZERO * (1.0 + bound.abs());
    let coord = |x: f64, y: f64| if iso_u { x } else { y };
    match curve.kind() {
        CurveKind::BSpline(c) => {
            let Some(nurb) = c.gw_nurb() else {
                return Ok(false);
            };
            let cpts = nurb.cpts();
            Ok(!cpts.is_empty()
                && cpts.iter().all(|p| {
                    let w = if p.w == NOW { 1.0 } else { p.w };
                    w != 0.0 && (coord(p.x / w, p.y / w) - bound).abs() <= zero
                }))
        }
        CurveKind::Line(_) => {
            let ivl = curve.natural_interval();
            let a = curve.evaluate_point(k, ivl.min())?;
            let b = curve.evaluate_point(k, ivl.max())?;
            Ok((coord(a.x, a.y) - bound).abs() <= zero && (coord(b.x, b.y) - bound).abs() <= zero)
        }
        _ => Ok(false),
    }
}

/// Not upstream (#18162): the UV trim held at `holder` for `eu`, copied for evaluation, the
/// tolerance of `eu`'s edge and the tolerance its trims are fitted at
/// (`edgeuse::p3::fit_tolerance`), before [`fix_uv_trim_curves_notified`] edits it; `None`
/// without an edge.
fn trim_before(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    holder: EdgeuseId,
) -> Result<Option<TrimBefore>> {
    let Some(e) = eu1::edge(b, eu)? else {
        return Ok(None);
    };
    let tolerance = b.edge(e)?.tolerance;
    let fit = crate::topology::edgeuse::p3::fit_tolerance(k, b, e)?;
    Ok(Some(TrimBefore {
        trim: held_curve(b, holder)?.clone_for_evaluation()?,
        tolerance,
        fit,
    }))
}

/// Not upstream (#18162): a UV trim and its edge's tolerances before an edit ([`trim_before`]).
struct TrimBefore {
    /// The trim, copied for evaluation.
    trim: Curve,
    /// The edge's tolerance.
    tolerance: f64,
    /// The tolerance the edge's trims are fitted at.
    fit: f64,
}

/// The most pieces [`keep_trim_covered`]'s bounds bisect a trim into: the bisection's 32 first
/// pieces cut once more (about 70 µs a piece on a dense loft net).
const KEEP_COVERED_PIECES: usize = 64;

/// Not upstream (#29854): whether the UV trim held at `holder` for `eu` is seen farther from its
/// edge than its edge's tolerance and `reach`, the tolerance its corner is joined within, and was
/// not so `before` its edit, by a step beside a pole ([`turned_at_a_pole`], on `surface`).
fn leaves_edge(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    holder: EdgeuseId,
    before: Option<&TrimBefore>,
    reach: f64,
    surface: &Surface,
) -> Result<bool> {
    let Some(before) = before else {
        return Ok(false);
    };
    let reach = before.tolerance.max(reach);
    let past = |trim| crate::topology::edgeuse::p3::trim_seen_past(k, b, eu, trim, reach);
    let trim = held_curve(b, holder)?;
    Ok(past(trim)? && !past(&before.trim)? && turned_at_a_pole(k, surface, &before.trim, trim)?)
}

/// Not upstream (#29854): whether the edit of a trim's end that made `after` of `before` moved the
/// trim on `surface` farther than it moved the end, by over half as much again. A step that closes a
/// gap moves a trim about as far as its end, but not beside a pole, where the end hardly moves: a
/// ball's meridian that ends a fifth of its radius from the pole moves twice as far.
///
/// A surface can have a pole far from the corner, as a torus wider than its ring has where it
/// crosses its axis (#40001). There a rim's trim is no farther off its edge than the gap was wide:
/// the step runs along the rim, and moves no point of it farther than the end but by the uneven
/// pace of its parameter, up to 1.18 times on a rational quarter arc. Where a point can't be
/// evaluated the step counts as one beside a pole.
fn turned_at_a_pole(k: &Kernel, surface: &Surface, before: &Curve, after: &Curve) -> Result<bool> {
    const PIECES: u32 = 8;
    let ivl = before.natural_interval();
    let (mut ends, mut inside) = (0.0_f64, 0.0_f64);
    for i in 0..=PIECES {
        let t = ivl.evaluate(f64::from(i) / f64::from(PIECES));
        let point = |trim: &Curve| -> Result<Option<Point3>> {
            let Some(uv) = ignored(trim.evaluate_point(k, t))? else {
                return Ok(None);
            };
            ignored(surface.evaluate_point(k, Point2::new(uv.x, uv.y)))
        };
        let (Some(p), Some(q)) = (point(before)?, point(after)?) else {
            return Ok(true);
        };
        let moved = p.distance(q);
        if i == 0 || i == PIECES {
            ends = ends.max(moved);
        } else {
            inside = inside.max(moved);
        }
    }
    Ok(inside > 1.5 * ends)
}

/// Not upstream (#18162): after [`fix_uv_trim_curves_notified`] edited the UV trim held at
/// `holder` for `eu`, raises the edge's tolerance to the trim's enclosed distance from the
/// edge curve (`trim_deviation_bound`) where it no longer covers the trim but covered it
/// before the edit (`before`, [`trim_before`]: the bound of the trim before the edit at most
/// the tolerance then; a bound that does not certify the tolerance before an edit is not
/// one to raise the tolerance to after it). Never lowers it.
///
/// The raise is to the whole bound, however far past the tolerance: a tolerance below the
/// trim's real distance is invalid, one above it only loose. Past the tolerance the bound is
/// the whole bisection's (to its piece and depth limits), so a loose enclosure is tightened
/// as far as it goes before the edge is raised to it. The tolerance is set to the bound
/// itself, the tightest the proof gives, as `trim_raise_distance` raises a refit trim past
/// upstream's (where upstream's own `SetUVTrimCurve` allowance, twice a reported distance,
/// stays only while it covers the proved one).
///
/// A bound past the B-rep check's edge tolerance limit
/// ([`within_edge_tolerance_limit`](crate::topology::edgeuse::p3::within_edge_tolerance_limit))
/// raises nothing: the edit would be refused with the body.
///
/// A trim the edit left as it was (its geometry the same, bit for bit) at a tolerance not
/// lowered is not bounded at all: it is covered after the edit exactly where it was before.
///
/// The trim before the edit is bounded only where the edited one may raise: on a dense
/// net a trim just within its tolerance costs a deep bisection each time (the
/// `crashes/2992` rig case bounds over a thousand such trims, all still covered). But where
/// the trim before the edit is seen past its tolerance
/// ([`trim_seen_past`](crate::topology::edgeuse::p3::trim_seen_past)), it is asked about first:
/// it was most likely not covered, and then nothing is raised, whatever the edited trim's bound.
/// That bound is past the tolerance as well, so it is cut as far as the bisection goes (an
/// imported part whose trims lie 2.5e-4 from their edges, which cover them by less, bisected
/// each of a few hundred trims into some two thousand pieces for nothing).
///
/// Where it is not seen past it, it is asked about as soon as the edited trim's bisection finds
/// a point past the tolerance, and the edited trim is bounded no further where the trim before
/// was not covered (on an imported part two such bounds, of trims out of their tolerance only
/// between the samples, took most of the time its file took to open, and raised nothing).
///
/// The edited trim's bound has a budget of [`KEEP_COVERED_PIECES`] pieces, which holds only
/// while the bound may still show the trim within its tolerance: a trim lying within 2% of
/// its tolerance along its whole length is closed below it only by fine pieces (in the same
/// rig case 260 such trims took about 1150 pieces and 80 ms each, 20 s of the union's 26 s,
/// and none of them raised), and one the budget stops there raises nothing. Once an end value
/// of a piece is past the tolerance, the trim is not within it whatever the cuts, and the
/// pieces still open are cut as far as the bisection goes, only those not yet within the
/// largest end value (`bisect` in `query::curve_surface_gap`): the raise then covers the trim
/// (#18166, `crashes/stitched_corner`: three edges left uncovered by a budget for all
/// pieces). The trim before the edit is bounded without a budget: it is bounded only where
/// the edited trim is past the tolerance.
fn keep_trim_covered(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    holder: EdgeuseId,
    before: Option<&TrimBefore>,
) -> Result<()> {
    if let Some(raise) = held_raise_to_cover(k, b, eu, holder, before)? {
        if let Some(e) = eu1::edge(b, eu)? {
            crate::topology::edge::set_tolerance(b, e, raise, true, true)?;
        }
    }
    Ok(())
}

/// Not upstream: [`raise_to_cover`] of the UV trim held at `holder`; `None` without `before`.
fn held_raise_to_cover(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    holder: EdgeuseId,
    before: Option<&TrimBefore>,
) -> Result<Option<f64>> {
    let Some(before) = before else {
        return Ok(None);
    };
    let trim = held_curve(b, holder)?.clone_for_evaluation()?;
    raise_to_cover(k, b, eu, &trim, before)
}

/// Not upstream (#18162): the tolerance [`keep_trim_covered`] raises `eu`'s edge to for `trim`, its
/// UV trim after an edit, as described there; `None` where it raises nothing.
fn raise_to_cover(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    trim: &Curve,
    before: &TrimBefore,
) -> Result<Option<f64>> {
    let Some(e) = eu1::edge(b, eu)? else {
        return Ok(None);
    };
    let tolerance = b.edge(e)?.tolerance;
    // (an edit that left the trim as it was, its tolerance not lowered, uncovers nothing: the
    // trim covered before is the trim now; the corners of a body whose trims already meet
    // there are most of them, each a deep bisection of a trim just within its tolerance)
    if tolerance >= before.tolerance
        && format!("{:?}", trim.kind()) == format!("{:?}", before.trim.kind())
    {
        return Ok(None);
    }
    // "Certify geometry" off (`Kernel::uncertified`): an edited trim whose sampled distance from
    // the edge curve is within half the tolerance raises nothing, and is not proved. Twice what
    // is seen is the distance taken, as the setting takes a blend's sampled error (#25181). A
    // trim not sampled is proved as with the setting on; a raise never lowers a tolerance.
    if k.uncertified() {
        let seen = crate::topology::edgeuse::p3::sampled_trim_gap(k, b, eu, trim)?;
        if seen.is_some_and(|seen| 2.0 * seen <= tolerance) {
            return Ok(None);
        }
        // Seen past half the tolerance: the tolerance is raised to twice what is seen, where the
        // trim before the edit is seen covered by its own tolerance the same way (as the proof
        // raises only a tolerance that covered the trim before), and the raise is one the B-rep
        // check takes. A trim not sampled, before or after, is proved as with the setting on.
        if let Some(seen) = seen {
            let need = 2.0 * seen;
            let before_seen =
                crate::topology::edgeuse::p3::sampled_trim_gap(k, b, eu, &before.trim)?;
            if before_seen.is_some_and(|s| 2.0 * s <= before.tolerance)
                && crate::topology::edgeuse::p3::within_edge_tolerance_limit(b, need)
            {
                return Ok(Some(need));
            }
        }
    }
    let fit = crate::topology::edgeuse::p3::fit_tolerance(k, b, e)?;
    let b = &*b;
    // (whether the tolerance before the edit provably covered the trim before it, worked out
    // once)
    let answer = std::cell::Cell::new(None);
    let was_covered = || -> Result<bool> {
        if let Some(covered) = answer.get() {
            return Ok(covered);
        }
        let covered = crate::topology::edgeuse::p3::trim_deviation_within(
            k,
            b,
            eu,
            &before.trim,
            before.fit,
            before.tolerance,
        )?;
        answer.set(Some(covered));
        Ok(covered)
    };
    let seen_past =
        crate::topology::edgeuse::p3::trim_seen_past(k, b, eu, &before.trim, before.tolerance)?;
    if seen_past && !was_covered()? {
        return Ok(None);
    }
    // (a bound within the tolerance raises nothing, nor does any where the trim before was not
    // covered)
    let bound = crate::topology::edgeuse::p3::trim_deviation_bound_if_needed(
        k,
        b,
        eu,
        trim,
        fit,
        tolerance,
        KEEP_COVERED_PIECES,
        &was_covered,
    )?;
    let Some(bound) = bound else {
        return Ok(None);
    };
    if !(bound.is_finite() && bound > tolerance) {
        return Ok(None);
    }
    // UNPROVED fallback (#18166): a bound the B-rep check refuses as an edge tolerance is the
    // enclosure's limit; the tolerance stays, as `trim_raise_distance` keeps upstream's raise
    // there, and the edge is not proved to cover the edited trim.
    if was_covered()? && crate::topology::edgeuse::p3::within_edge_tolerance_limit(b, bound) {
        return Ok(Some(bound));
    }
    Ok(None)
}

/// `sm_FindBestUVCurve`: of the candidate UV curves (`None` entries skipped) with their
/// orientations relative to the primary edge use, the one whose 3D midpoint on
/// `surface` is closest to `eu`'s edge midpoint with a tangent pointing the same way;
/// `None` when none is within 100 times the edge tolerance. The chosen curve is
/// reversed to `eu`'s orientation, reparameterised to the edge interval and moved out
/// of its slot.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for missing
/// topology or curves upstream dereferences, or an orientation missing for a
/// candidate; those of the evaluations and edits.
pub fn find_best_uv_curve(
    k: &Kernel,
    b: &Brep,
    surface: &Surface,
    eu: EdgeuseId,
    uv_curves: &mut [Option<Curve>],
    orientations: &[OrientType],
) -> Result<Option<Curve>> {
    // locals
    let e = edge_deref(b, eu)?;
    let prim_eu = eu1::primary_edgeuse(b, e)?
        .ok_or_else(|| null("FindBestUVCurve: edge without edge use"))?;
    let prim_orient = eu1::orientation(b, prim_eu)?;
    let eu_orient = eu1::orientation(b, eu)?;

    // get edgeuse->3DMidpoint and orientation adjusted tangent
    let ivl = b.edge(e)?.interval;
    let edge_pv = edge_curve(b, e)?.evaluate(k, ivl.evaluate(0.5), 1, true, true)?;
    let edge_p0 = edge_pv
        .first()
        .copied()
        .ok_or_else(|| null("FindBestUVCurve: no edge point"))?;
    let mut edge_p1 = edge_pv
        .get(1)
        .copied()
        .ok_or_else(|| null("FindBestUVCurve: no edge tangent"))?;
    if prim_orient != eu_orient {
        edge_p1 = -edge_p1;
    }

    // Find the closest UV curve which has the same orientation of tangent when lifted into 3d.
    let mut closest = 0usize;
    let mut closest_dist = BIG_DOUBLE;
    for (i, slot) in uv_curves.iter().enumerate() {
        let Some(uv_curve) = slot else { continue };

        // project UVTrimCurve into 3D space
        let crv_on_surf = CrvOnSurf::new(
            k,
            uv_curve.clone_for_evaluation()?,
            surface.clone_for_evaluation()?,
            None,
            0,
        )?;

        // get UVTrimCurve->3DMidPoint and orientation adjusted Tangent
        let interval = crv_on_surf.natural_interval();
        let pv = crv_on_surf.evaluate(k, interval.evaluate(0.5), 1, true, true)?;
        let p0 = pv
            .first()
            .copied()
            .ok_or_else(|| null("FindBestUVCurve: no curve point"))?;
        let mut p1 = pv
            .get(1)
            .copied()
            .ok_or_else(|| null("FindBestUVCurve: no curve tangent"))?;
        let orient = *orientations
            .get(i)
            .ok_or_else(|| null("FindBestUVCurve: orientation missing"))?;
        if orient != prim_orient {
            p1 = -p1;
        }

        // skip UVCurve with opposite pointing tangents
        if p1.dot(edge_p1) < 0.0 {
            continue;
        }

        // use UVCurves that are more than SM_EFF_ZERO from edge
        let dist = p0.distance(edge_p0);
        if dist < closest_dist {
            // save best hit
            closest_dist = dist;
            closest = i;

            // use exact hits
            if closest_dist < EFF_ZERO {
                break; // Should be close enough
            }
        }
    }

    // when best hit exceeds tolerance
    if closest_dist == BIG_DOUBLE || closest_dist > b.edge(e)?.tolerance * 100.0 {
        return Ok(None);
    }

    // use the found UVTrimCurve for this Edgeuse
    let slot = uv_curves
        .get_mut(closest)
        .ok_or_else(|| null("FindBestUVCurve: candidate index"))?;
    let curve = slot
        .as_mut()
        .ok_or_else(|| null("FindBestUVCurve: candidate missing"))?;
    let orient = *orientations
        .get(closest)
        .ok_or_else(|| null("FindBestUVCurve: orientation missing"))?;

    // reverse UVTrimCurve orientation as needed
    if orient != prim_orient {
        let interval = curve.natural_interval();
        curve.reverse_parameterization(k, &interval)?;
    }

    // revertex Edgeuse orientation as needed
    if eu_orient != prim_orient {
        let interval = curve.natural_interval();
        curve.reverse_parameterization(k, &interval)?;
    }

    // set UVTrimCurve parameterRange equal to Edge parameter range
    curve.edit_parameterization(k, &ivl)?;

    // all done - Set to null to prevent reuse
    Ok(slot.take())
}

/// Saves a surface's owner and puts it back (`SmRescueSurfaceOwner`: the constructor
/// saves, the destructor restores).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RescueSurfaceOwner {
    owner: Option<ObjectRef>,
    /// The face tolerance cached on the surface ([`Surface::owner_zone_tol_3d`]), put
    /// back with the owner (a caller that may change the face's tolerance meanwhile
    /// re-syncs it from the B-rep).
    zone_tol_3d: Option<f64>,
}

impl RescueSurfaceOwner {
    /// Saves `surface`'s owner.
    #[must_use]
    pub fn new(surface: &Surface) -> Self {
        Self {
            owner: surface.owner(),
            zone_tol_3d: surface.owner_zone_tol_3d(),
        }
    }

    /// The saved owner.
    #[must_use]
    pub const fn owner(&self) -> Option<ObjectRef> {
        self.owner
    }

    /// Restores the saved owner on `surface` (the destructor).
    pub fn restore(self, surface: &mut Surface) {
        surface.set_owner(self.owner);
        if self.zone_tol_3d.is_some() {
            surface.set_owner_zone_tol_3d(self.zone_tol_3d);
        }
    }
}

/// `sm_RemoveSuspectSplitAtSeamUVTrimCurves`: deletes the UV trim curves of every other
/// edge use (from the first) of each edge at a vertex the classification's interval
/// ends classify to: the first interval's start and every interval's end. `vertex_of`
/// resolves a classification's vertex object.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a
/// vertex object `vertex_of` cannot resolve or missing topology upstream dereferences;
/// those of [`eu1::delete_uv_trim_curve`].
pub fn remove_suspect_split_at_seam_uv_trim_curves<O: ClassObject>(
    b: &mut Brep,
    classification: &CurveClassification<O>,
    vertex_of: impl Fn(O) -> Option<VertexId>,
) -> Result<()> {
    let resolve = |o: Option<O>| -> Result<Option<VertexId>> {
        match o {
            None => Ok(None),
            Some(o) => vertex_of(o)
                .map(Some)
                .ok_or_else(|| null("RemoveSuspectSplitAtSeamUVTrimCurves: unresolved vertex")),
        }
    };
    let mut ends: Vec<Option<VertexId>> = Vec::new();

    // do the 1st interval start point once
    if let Some(first) = classification.intervals().first() {
        ends.push(resolve(first.start.vertex_object())?);
    }

    // for every interval end point
    for ivl in classification.intervals() {
        ends.push(resolve(ivl.end.vertex_object())?);
    }

    // when EndPoint classifies to a Vertex - remove all vertex->Edge->UVTrimCurves
    for v in ends.into_iter().flatten() {
        for e in vertex_edges(b, v)? {
            // for everyOther Edgeuse
            for eu in edge_edgeuses(b, e)?.into_iter().step_by(2) {
                eu1::delete_uv_trim_curve(b, eu)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::attribute::ObjectKey;
    use crate::geom::object::ObjectRef;
    use crate::kernel::KernelOptions;
    use crate::math::det;
    use crate::surface::plane::Plane;
    use crate::topology::{Face, Faceuse, Loopuse, ShellId};

    fn plane() -> Surface {
        Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z))
    }

    #[test]
    fn type_strings_and_kind() {
        assert_eq!(TYPE, 16002);
        assert_eq!(class_type(), TYPE);
        assert_eq!(TYPE_STRING, "SmFace_TYPE");
        assert_eq!(CLASS_STRING, "SmFace");
        assert!(is_kind_of(TYPE));
        assert!(is_kind_of(topo::TYPE));
        assert!(!is_kind_of(16005));
    }

    #[test]
    fn accessors_on_a_bare_face() {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        assert!(surface(&b, f).unwrap().is_none());
        assert_eq!(rectangular_trim(&b, f).unwrap(), UNSURE);
        assert_eq!(tolerance(&b, f).unwrap(), 0.0);
        assert_eq!(faceuses(&b, f).unwrap(), (None, None));
        assert!(loops(&b, f, false, None).unwrap().is_empty());
        let d = Extent2d::from_bounds(0.0, 1.0, 2.0, 3.0);
        set_uv_domain(&mut b, f, &d).unwrap();
        assert_eq!(uv_domain(&b, f).unwrap(), d);
        assert!(uv_domain(&b, FaceId::from_index(9)).is_err());
    }

    #[test]
    fn faceuses_and_loops() {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        let l0 = b
            .add_loop_record(crate::topology::Loop {
                face: f,
                edges: Vec::new(),
                loopuse: Some(LoopuseId::from_index(0)),
            })
            .unwrap();
        let l1 = b
            .add_loop_record(crate::topology::Loop {
                face: f,
                edges: Vec::new(),
                loopuse: Some(LoopuseId::from_index(1)),
            })
            .unwrap();
        let fu0 = b
            .add_faceuse_record(Faceuse {
                face: Some(f),
                mate: Some(FaceuseId::from_index(1)),
                orientation: OrientType::Same,
                loopuses: vec![LoopuseId::from_index(0), LoopuseId::from_index(1)],
                ..Faceuse::default()
            })
            .unwrap();
        let fu1 = b
            .add_faceuse_record(Faceuse {
                face: Some(f),
                mate: Some(fu0),
                orientation: OrientType::Opposite,
                ..Faceuse::default()
            })
            .unwrap();
        for l in [l0, l1] {
            b.add_loopuse_record(Loopuse {
                faceuse: Some(fu0),
                loop_: Some(l),
                ..Loopuse::default()
            })
            .unwrap();
        }
        set_faceuse(&mut b, f, Some(fu0)).unwrap();
        assert_eq!(faceuses(&b, f).unwrap(), (Some(fu0), Some(fu1)));
        assert_eq!(upward_faceuse(&b, f).unwrap(), Some(fu0));
        assert_eq!(loops(&b, f, false, None).unwrap(), vec![l0, l1]);
        assert_eq!(outer_loops(&b, f).unwrap(), vec![l0]);
        assert_eq!(
            loops(&b, f, true, Some(&[l1, l0, l1])).unwrap(),
            vec![l1, l0, l1]
        );
    }

    /// The outer use of every face of a block with a closed cavity and a smaller block joined
    /// to the cavity's floor is the one on empty space (#32517): the block's own sides, the
    /// cavity's walls (their mate) and the joined block's faces (their upward use, though it
    /// bounds no infinite region; the mate, the material's side, used to be taken). An open
    /// sheet keeps its upward use. Where the cavity is not known empty with material round it,
    /// its faces keep the mate.
    #[test]
    fn outer_faceuse_is_on_empty_space_in_a_closed_cavity() {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::primitive::api_primitives::{create_box, create_plane};
        let mut k = Kernel::default();
        let at = |c: f64| Point3::new(c, c, c);
        let outside = create_box(&mut k, at(0.0), 40.0, 40.0, 20.0).unwrap();
        let inside = create_box(&mut k, at(5.0), 30.0, 30.0, 10.0).unwrap();
        let hollow = boolean_difference(&mut k, outside, inside).unwrap();
        let island = create_box(&mut k, Point3::new(16.0, 16.0, 4.0), 8.0, 8.0, 6.0).unwrap();
        let mut b = boolean_union(&mut k, hollow, island).unwrap();

        let infinite = b.infinite_region().unwrap();
        let void = |b: &Brep, r: RegionId| b.region(r).unwrap().is_void();
        // (on the outside, in the cavity with its upward use, in the cavity with its mate)
        let (mut sides, mut islands, mut walls) = (0, Vec::new(), Vec::new());
        for f in b.face_list().to_vec() {
            let outer = outer_faceuse(&b, f).unwrap().unwrap();
            let (up, mate) = faceuses(&b, f).unwrap();
            let [above, below] = face_side_regions(&b, f).unwrap().map(Option::unwrap);
            let (on, behind) = if Some(outer) == up {
                (above, below)
            } else {
                assert_eq!(Some(outer), mate);
                (below, above)
            };
            assert_eq!((void(&b, on), void(&b, behind)), (1, 0), "{f:?}");
            match on == infinite {
                true => sides += 1,
                false if Some(outer) == up => islands.push(f),
                false => walls.push(f),
            }
        }
        // the cavity's six walls and the island's top and four sides
        assert_eq!((sides, islands.len(), walls.len()), (6, 5, 6));

        let f = islands[0];
        let (up, mate) = faceuses(&b, f).unwrap();
        let [cavity, solid] = face_side_regions(&b, f).unwrap().map(Option::unwrap);
        // material on both sides, a cavity the kernel is unsure of, empty on both sides
        for flags in [(0, 0), (2, 0), (1, 1), (1, 2), (0, 1)] {
            b.region_mut(cavity).unwrap().set_is_void(flags.0);
            b.region_mut(solid).unwrap().set_is_void(flags.1);
            assert_eq!(outer_faceuse(&b, f).unwrap(), mate, "{flags:?}");
        }
        b.region_mut(cavity).unwrap().set_is_void(1);
        b.region_mut(solid).unwrap().set_is_void(0);
        assert_eq!(outer_faceuse(&b, f).unwrap(), up);

        let sheet = create_plane(&mut k, at(0.0), 1.0, 1.0).unwrap();
        let f = sheet.face_list()[0];
        let up = upward_faceuse(&sheet, f).unwrap();
        assert!(up.is_some());
        assert_eq!(outer_faceuse(&sheet, f).unwrap(), up);
    }

    #[test]
    fn seam_crossing() {
        let dom = Extent2d::from_bounds(0.0, 0.0, 2.0, 4.0);
        let mut uv1 = Point2::new(1.95, 1.0);
        let mut shift = Vec2::new(0.0, 0.0);
        assert!(check_seam_crossing(
            &mut uv1,
            Point2::new(0.05, 1.0),
            &dom,
            true,
            false,
            &mut shift
        ));
        assert_eq!(shift, Vec2::new(2.0, 0.0));
        assert!((uv1.x - -0.05).abs() < 1e-15);
        let mut uv1 = Point2::new(1.0, 0.1);
        assert!(check_seam_crossing(
            &mut uv1,
            Point2::new(1.0, 3.9),
            &dom,
            true,
            true,
            &mut shift
        ));
        assert_eq!(shift, Vec2::new(2.0, -4.0));
        assert!(!check_seam_crossing(
            &mut uv1,
            Point2::new(1.0, 4.0),
            &dom,
            true,
            true,
            &mut shift
        ));
        // closed in neither direction: no seam is crossed (upstream's SM_SUCCESS reads
        // as true, WR-87)
        assert!(!check_seam_crossing(
            &mut uv1,
            Point2::new(9.0, 9.0),
            &dom,
            false,
            false,
            &mut shift
        ));
    }

    #[test]
    fn seam_crossing_unclosed_returns_false() {
        let dom = Extent2d::from_bounds(0.0, 0.0, 2.0, 4.0);
        let mut uv1 = Point2::new(1.0, 1.0);
        let mut shift = Vec2::new(0.0, 0.0);

        // When closed in neither direction, returns false and applies no shift
        assert!(!check_seam_crossing(
            &mut uv1,
            Point2::new(9.0, 9.0),
            &dom,
            false,
            false,
            &mut shift
        ));
        assert_eq!(shift, Vec2::new(0.0, 0.0));
        assert_eq!(uv1, Point2::new(1.0, 1.0));

        // When closed in U, a seam crossing is still found
        let mut uv1_u = Point2::new(1.95, 1.0);
        let mut shift_u = Vec2::new(0.0, 0.0);
        assert!(check_seam_crossing(
            &mut uv1_u,
            Point2::new(0.05, 1.0),
            &dom,
            true,
            false,
            &mut shift_u
        ));
        assert_eq!(shift_u, Vec2::new(2.0, 0.0));
        assert!((uv1_u.x - -0.05).abs() < 1e-15);
    }

    #[test]
    fn precise_property_layout() {
        let l = PrecisePropertyLayout::new(PPF_ALL);
        assert_eq!(l.area, 2);
        assert_eq!(l.volume, 3);
        assert_eq!(l.moments, [4, 7, 10, 13, 16, 19, 22, 25]);
        assert_eq!(l.num_components, 27);
        let l = PrecisePropertyLayout::new(PPF_VOLUME | PPF_AREA_FIRST_MOMENTS);
        assert_eq!((l.area, l.volume, l.num_components), (0, 2, 5));
        assert_eq!(l.moments, [3, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn iso_curve_integrand_on_a_plane() {
        let p = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let lay = PrecisePropertyLayout::new(PPF_ALL);
        let k = Kernel::default();
        let e = OdeIsoCurveLength::new(&k, &p, 0.5, Vec3::ZERO, 0.0, &lay);
        let mut d = vec![9.0; lay.num_components + 1];
        e.evaluate(0.25, &mut d).unwrap();
        assert_eq!(d[0], 0.0);
        assert_eq!(d[1], 1.0);
        assert_eq!(d[lay.area], 1.0);
        assert_eq!(d[lay.volume], 2.0);
        // too short an array
        let mut short = vec![0.0; 3];
        assert!(e.evaluate(0.25, &mut short).is_err());
        // a thick face integrates its two offsets at +-thickness/2: twice the area
        let thick = OdeIsoCurveLength::new(&k, &p, 0.5, Vec3::ZERO, 0.1, &lay);
        thick.evaluate(0.25, &mut d).unwrap();
        assert_eq!(d[lay.area], 2.0);
    }

    #[test]
    fn volume_integrand_counts_the_area_factor_once_on_long_intervals() {
        // A 4 by 7 rectangle at z = 2 contributes 56 to the flux of z Z.
        let span = 67_108_864.0;
        let p = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(4.0 / span, 7.0 / span),
            &Extent2d::from_bounds(0.0, 0.0, span, span),
        ));
        let lay = PrecisePropertyLayout::new(PPF_ALL);
        let k = Kernel::default();
        let e = OdeIsoCurveLength::new(&k, &p, span / 2.0, Vec3::ZERO, 0.0, &lay);
        let mut d = vec![0.0; lay.num_components + 1];
        e.evaluate(span / 2.0, &mut d).unwrap();
        assert_eq!(d[lay.area] * span * span, 28.0);
        assert_eq!(d[lay.volume] * span * span, 56.0);
    }

    #[test]
    fn straight_piece_handles_subnormal_and_degenerate_v_spans() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };

        let p = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        // A linear-in-v ruled surface whose width changes linearly with `v`.
        let ruled = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 1,
                control_points: &[
                    Point3::new(0.0, 0.0, 2.0),
                    Point3::new(0.0, 1.0, 2.0),
                    Point3::new(1.0, 0.0, 2.0),
                    Point3::new(3.0, 1.0, 2.0),
                ],
                form: BSplineSurfaceForm::default(),
                u_multiplicities: &[2, 2],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::default(),
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let lay = PrecisePropertyLayout::new(PPF_ALL);
        let k = Kernel::default();
        for (name, surface) in [("plane", &p), ("ruled", &ruled)] {
            for v1 in [7.863_850_628_6e-314, f64::from_bits(1)] {
                let v0 = 0.0;
                let plain = OdeIsoCurveLength::new(&k, surface, 0.5, Vec3::ZERO, 0.0, &lay);
                let straight = OdeIsoCurveLength::new(&k, surface, 0.5, Vec3::ZERO, 0.0, &lay)
                    .with_straight_piece(v0, v1)
                    .unwrap();
                for v in [v0, 0.5 * (v0 + v1), v1] {
                    let mut want = vec![0.0; lay.num_components + 1];
                    let mut got = vec![0.0; lay.num_components + 1];
                    plain.evaluate(v, &mut want).unwrap();
                    straight.evaluate(v, &mut got).unwrap();
                    assert!(
                        got.iter().all(|x| x.is_finite()),
                        "{name} v1={v1:e} v={v:e}: non-finite {got:?}"
                    );
                    for (g, w) in got.iter().zip(&want) {
                        let scale = w.abs().max(1.0);
                        assert!(
                            (g - w).abs() <= 1e-12 * scale,
                            "{name} v1={v1:e} v={v:e}: {g} vs {w}"
                        );
                    }
                }
            }
            let deg = OdeIsoCurveLength::new(&k, surface, 0.5, Vec3::ZERO, 0.0, &lay)
                .with_straight_piece(1.0, 1.0)
                .unwrap();
            assert!(!deg.is_polynomial(), "{name} (1.0, 1.0)");
            let mut got = vec![0.0; lay.num_components + 1];
            deg.evaluate(1.0, &mut got).unwrap();
            assert!(
                got.iter().all(|x| x.is_finite()),
                "{name} (1.0, 1.0): {got:?}"
            );
        }
    }

    #[test]
    fn rescue_surface_owner_restores() {
        let mut s = plane();
        let owner = ObjectRef {
            type_code: TYPE,
            key: ObjectKey(7),
        };
        s.set_owner(Some(owner));
        let rescue = RescueSurfaceOwner::new(&s);
        s.set_owner(None);
        rescue.restore(&mut s);
        assert_eq!(s.owner(), Some(owner));
    }

    #[test]
    fn points_in_a_rectangular_face() {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b
            .add_face_record(Face {
                surface: Some(plane()),
                uv_domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 2.0),
                rectangular_trim: 1,
                ..Face::new(ShellId::from_index(0))
            })
            .unwrap();
        let _ = s;
        let mut k = Kernel::default();
        let r = points_in_face(&mut k, &mut b, f, 1).unwrap();
        // one point: the centre of [0, 1] x [0, 2] (WR-86; upstream's 1/3 in u comes from
        // the search count's column increment)
        assert_eq!(r.uv, vec![Point2::new(0.5, 1.0)]);
        assert_eq!(r.pv.len(), 2);
        assert_eq!(r.pv[1], Vec3::Z);
        let r = points_in_face(&mut k, &mut b, f, 7).unwrap();
        assert_eq!(r.uv.len(), 7);
        assert!(points_in_face(&mut k, &mut b, f, MAX_POINTS_IN_FACE + 1).is_err());
        assert!(points_in_face(&mut k, &mut b, f, 0).unwrap().uv.is_empty());
        set_uv_domain(&mut b, f, &Extent2d::from_bounds(0.0, 0.0, 0.0, 1.0)).unwrap();
        assert!(points_in_face(&mut k, &mut b, f, 1).is_err());
    }

    fn rectangular_face(bounds: (f64, f64, f64, f64)) -> (Brep, FaceId) {
        let mut b = Brep::new();
        let _ = b.add_shell().unwrap();
        let f = b
            .add_face_record(Face {
                surface: Some(plane()),
                uv_domain: Extent2d::from_bounds(bounds.0, bounds.1, bounds.2, bounds.3),
                rectangular_trim: 1,
                ..Face::new(ShellId::from_index(0))
            })
            .unwrap();
        (b, f)
    }

    fn assert_inside(bounds: (f64, f64, f64, f64), uv: Point2) {
        assert!(
            uv.x >= bounds.0 && uv.x <= bounds.2 && uv.y >= bounds.1 && uv.y <= bounds.3,
            "{uv:?} outside {bounds:?}"
        );
    }

    #[test]
    fn points_in_face_samples_from_the_domain() {
        let bounds = (3.0, -7.0, 4.0, -6.5);
        let (mut b, f) = rectangular_face(bounds);

        // count 1 is the centre of the domain, in u and v (upstream's fractions from
        // zero gave (1/3, 0.25), outside it; WR-86)
        let mut k = Kernel::default();
        let r = points_in_face(&mut k, &mut b, f, 1).unwrap();
        assert_eq!(r.uv, vec![Point2::new(3.5, -6.75)]);
        // The plane's frame gives the world point (-v, u, 0).
        assert_eq!(r.pv, vec![Point3::new(6.75, 3.5, 0.0), Vec3::Z]);

        // a negative-u, positive-v domain samples its centre too
        let (mut b, f) = rectangular_face((-4.0, 3.0, -3.0, 4.0));
        let mut k = Kernel::default();
        let r = points_in_face(&mut k, &mut b, f, 1).unwrap();
        assert_eq!(r.uv, vec![Point2::new(-3.5, 3.5)]);
        assert_eq!(r.pv, vec![Point3::new(-3.5, -3.5, 0.0), Vec3::Z]);

        // zero origin: the centre of [0, 1] x [0, 2]
        let (mut b, f) = rectangular_face((0.0, 0.0, 1.0, 2.0));
        let mut k = Kernel::default();
        let r = points_in_face(&mut k, &mut b, f, 1).unwrap();
        assert_eq!(r.uv, vec![Point2::new(0.5, 1.0)]);
        assert_eq!(r.pv, vec![Point3::new(-1.0, 0.5, 0.0), Vec3::Z]);

        // seven points: seven columns at min u + (i + 1) * u length / 8, each
        // row at min v + v length / 2 plus its dither
        let (mut b, f) = rectangular_face(bounds);
        let mut k = Kernel::default();
        let r = points_in_face(&mut k, &mut b, f, 7).unwrap();
        assert_eq!(r.uv.len(), 7);
        for (i, uv) in r.uv.iter().enumerate() {
            assert_eq!(uv.x, 3.0 + (i + 1) as f64 / 8.0);
            assert_inside(bounds, *uv);
            assert_eq!(r.pv[2 * i], Point3::new(-uv.y, uv.x, 0.0));
            assert_eq!(r.pv[2 * i + 1], Vec3::Z);
        }

        // one draw per point, as upstream's rand() per point, from the start of the seed's
        // sequence: point i is its grid point moved by dither i of that sequence, one row
        // of height v length / 2
        let opts = KernelOptions {
            seed: 12_345,
            ..KernelOptions::default()
        };
        let mut sampled = Kernel::new(&opts);
        let r = points_in_face(&mut sampled, &mut b, f, 7).unwrap();
        let dithers = dithers_of(12_345, 7);
        assert_eq!(r.uv.len(), 7);
        for (uv, d) in r.uv.iter().zip(&dithers) {
            assert_eq!(uv.y, (-7.0 + 0.25) + d * 0.25);
        }
        // each dither lies within 1/2.4 of a row either way, and they are not all one value
        // (the samples leave the row's centre line by different amounts)
        assert!(dithers.iter().all(|d| d.abs() <= 1.0 / 2.4));
        assert!(dithers.windows(2).all(|w| w[0] != w[1]));
        assert_eq!(
            sampled.seed, 12_345,
            "sampling leaves the seed as configured"
        );
    }

    /// The first `n` dithers of `seed`'s sequence, by `GetPointsInFace`'s formula:
    /// `(rand() - RAND_MAX/2) / (1.2*RAND_MAX)` with `rand()` a uniform integer in
    /// `[0, RAND_MAX]` made from one draw.
    fn dithers_of(seed: u64, n: usize) -> Vec<f64> {
        let mut rng = Rng::new(seed);
        (0..n)
            .map(|_| {
                let r = (rng.next_f64() * 2_147_483_648.0).floor();
                (r - 1_073_741_823.0) / (1.2 * 2_147_483_647.0)
            })
            .collect()
    }

    /// The points are a function of the face, the count and the seed: a second identical
    /// call gives the same points bit for bit, on the same kernel and on a kernel that
    /// sampled another face first; another seed gives other dithers. (Seven points on a
    /// rectangular face of a plane, one per column, each dithered in v.)
    #[test]
    fn points_in_face_repeats_its_points_whatever_was_sampled_before() {
        let bounds = (3.0, -7.0, 4.0, -6.5);
        let (mut b, f) = rectangular_face(bounds);
        let mut k = Kernel::default();
        let first = points_in_face(&mut k, &mut b, f, 7).unwrap();
        let second = points_in_face(&mut k, &mut b, f, 7).unwrap();
        assert_eq!(first.uv, second.uv);
        assert_eq!(first.pv, second.pv);

        // a kernel with a history: other counts on another face first
        let mut used = Kernel::default();
        let (mut other, of) = rectangular_face((0.0, 0.0, 1.0, 2.0));
        for count in [3, 7, 31] {
            points_in_face(&mut used, &mut other, of, count).unwrap();
        }
        let later = points_in_face(&mut used, &mut b, f, 7).unwrap();
        assert_eq!(first.uv, later.uv);
        assert_eq!(first.pv, later.pv);

        // the default seed's dithers, by the definition
        let dithers = dithers_of(Rng::DEFAULT_SEED, 7);
        for (uv, d) in first.uv.iter().zip(&dithers) {
            assert_eq!(uv.y, (-7.0 + 0.25) + d * 0.25);
        }

        // the seed still decides the dithers
        let mut seeded = Kernel::new(&KernelOptions {
            seed: 7,
            ..KernelOptions::default()
        });
        let other_seed = points_in_face(&mut seeded, &mut b, f, 7).unwrap();
        assert!(first
            .uv
            .iter()
            .zip(&other_seed.uv)
            .all(|(a, b)| a.x == b.x && a.y != b.y));
    }

    /// Face uses that share one call's generator, as the inner-shell tests' do, take
    /// successive draws: a second face of the same shape and domain is not sampled at the
    /// first one's relative places, but at the next draws of the seed's sequence, and the
    /// whole sequence of samples repeats bit for bit from a fresh generator.
    #[test]
    fn face_uses_sharing_a_generator_take_successive_draws() {
        let bounds = (3.0, -7.0, 4.0, -6.5);
        let (mut b, f) = rectangular_face(bounds);
        let (mut b2, f2) = rectangular_face(bounds);
        let mut k = Kernel::default();

        let mut rng = k.seeded_rng();
        let first = points_in_face_drawing(&mut k, &mut b, f, 3, &mut rng).unwrap();
        let second = points_in_face_drawing(&mut k, &mut b2, f2, 3, &mut rng).unwrap();

        // three columns at min u + (i + 1) / 4, one row at min v + v length / 2, the first
        // face dithered by draws 0..3 and the second by draws 3..6
        let dithers = dithers_of(Rng::DEFAULT_SEED, 6);
        for (i, (uv, d)) in first.uv.iter().zip(&dithers[..3]).enumerate() {
            assert_eq!(uv.x, 3.0 + (i + 1) as f64 / 4.0);
            assert_eq!(uv.y, (-7.0 + 0.25) + d * 0.25);
        }
        for (i, (uv, d)) in second.uv.iter().zip(&dithers[3..]).enumerate() {
            assert_eq!(uv.x, 3.0 + (i + 1) as f64 / 4.0);
            assert_eq!(uv.y, (-7.0 + 0.25) + d * 0.25);
        }
        // the same face sampled at other relative places in each column
        assert!(first
            .uv
            .iter()
            .zip(&second.uv)
            .all(|(a, c)| a.x == c.x && a.y != c.y));
        // the first face's points are those of a call of its own
        assert_eq!(first.uv, points_in_face(&mut k, &mut b, f, 3).unwrap().uv);

        // the whole sequence again, from a fresh generator, after other sampling
        points_in_face(&mut k, &mut b2, f2, 31).unwrap();
        let mut again = k.seeded_rng();
        let first_again = points_in_face_drawing(&mut k, &mut b, f, 3, &mut again).unwrap();
        let second_again = points_in_face_drawing(&mut k, &mut b2, f2, 3, &mut again).unwrap();
        assert_eq!(first.pv, first_again.pv);
        assert_eq!(second.pv, second_again.pv);
    }

    #[test]
    fn points_in_face_boundary_counts() {
        let bounds = (3.0, -7.0, 4.0, -6.5);
        let (mut b, f) = rectangular_face(bounds);
        let opts = KernelOptions {
            seed: 7,
            ..KernelOptions::default()
        };
        // (count, rows per column): 30 points are one row of 30 columns, 31 points two
        // rows of which the last column is cut short
        for (count, rows) in [(30u64, 1usize), (31, 2)] {
            let mut sampled = Kernel::new(&opts);
            let r = points_in_face(&mut sampled, &mut b, f, count).unwrap();
            assert_eq!(r.uv.len(), count as usize);
            for uv in &r.uv {
                assert_inside(bounds, *uv);
            }
            // one draw per point, in order, from the start of the seed's sequence: point n
            // (row n % rows of its column) is its grid point moved by dither n
            let v_inc = 0.5 / (rows + 1) as f64;
            let dithers = dithers_of(7, count as usize);
            for (n, (uv, d)) in r.uv.iter().zip(&dithers).enumerate() {
                let v = -7.0 + (n % rows + 1) as f64 * v_inc;
                assert_eq!(uv.y, v + d * v_inc, "point {n} of {count}");
            }
        }

        // a domain far from the origin: each column is one product and one sum from the
        // minimum, so none is carried past the maximum (a running sum from 2^53 in steps
        // of 32/31 rounds to multiples of 2 and leaves the domain from column 15)
        let far = (9_007_199_254_740_992.0, 0.0, 9_007_199_254_741_024.0, 1.0);
        let (mut b_far, f_far) = rectangular_face(far);
        let mut k = Kernel::new(&opts);
        let r = points_in_face(&mut k, &mut b_far, f_far, 30).unwrap();
        assert_eq!(r.uv.len(), 30);
        for uv in &r.uv {
            assert_inside(far, *uv);
            assert!(uv.x < far.2, "{uv:?} on the domain's maximum");
        }

        // 31 points still fill only 16 of the 30 columns: the row planner is unchanged
        let mut k = Kernel::default();
        let r = points_in_face(&mut k, &mut b, f, 31).unwrap();
        let xs: Vec<f64> = r.uv.iter().map(|p| p.x).collect();
        let columns = 1 + xs.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(columns, 16);
    }

    /// The row v = 0 of the patch, z = u (u - 1/3) (u - 2/3) (u - 1), is within 1e-6 of its start
    /// at the four points [`uv_line_collapses`] samples and 1/144 off it at u = 1/2; the row v = 1
    /// is one point (solidcraft#31827). Only the second is proved one.
    #[test]
    fn a_uv_line_is_at_a_pole_by_its_control_points_not_by_samples() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        let at = |x: f64, y: f64, z: f64| CPoint { x, y, z, w: NOW };
        let wave = [0.0, -1.0 / 18.0, 5.0 / 54.0, -1.0 / 18.0, 0.0];
        let net: Vec<Vec<CPoint>> = (0..5_u8)
            .zip(wave)
            .map(|(i, z)| vec![at(2.5e-7 * f64::from(i), 0.0, z), at(0.0, 1.0, 0.0)])
            .collect();
        let u = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let v = [0.0, 0.0, 1.0, 1.0];
        let patch = BSplineSurface::from_data(4, 1, 4, 1, 9, 3, &net, &u, &v).unwrap();
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        b.face_mut(f).unwrap().surface = Some(Surface::from(patch));
        let k = Kernel::default();
        let row = |v: f64| (Point2::new(0.0, v), Point2::new(1.0, v));
        let (from, to) = row(0.0);
        assert!(uv_line_collapses(&k, &b, f, from, to, 1e-5));
        assert!(!uv_line_at_pole(&k, &b, f, from, to, 1e-5));
        let (from, to) = row(1.0);
        assert!(uv_line_at_pole(&k, &b, f, from, to, 1e-5));
        // a line across the rows is not read
        assert!(!uv_line_at_pole(&k, &b, f, Point2::new(0.0, 0.0), to, 1e-5));
    }

    #[test]
    fn internal_point_needs_surface_and_owner() {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        let k = Kernel::default();
        assert_eq!(
            calculate_an_internal_point(&k, &mut b, f)
                .err()
                .and_then(|e| e.upstream_status()),
            Some(SM_ERR)
        );
        b.face_mut(f).unwrap().surface = Some(plane());
        assert_eq!(
            calculate_an_internal_point(&k, &mut b, f)
                .err()
                .and_then(|e| e.upstream_status()),
            Some(SM_ERR)
        );
        b.face_mut(f)
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .set_owner(Some(ObjectRef {
                type_code: TYPE,
                key: ObjectKey(1),
            }));
        // the surface carries the face tolerance, as every owner rebind of a B-rep
        // face gives it
        b.sync_face_surface_tolerance(f).unwrap();
        // no loops: no line interval classifies into the face (the line statuses are
        // ignored; the trimmed cache of a face domain no edge use grew cannot be built,
        // and the classification falls back to the plain cache, as upstream's
        // smsurf_GetSurfaceCache does), so the final SM_ERR
        assert_eq!(
            calculate_an_internal_point(&k, &mut b, f)
                .err()
                .and_then(|e| e.upstream_status()),
            Some(SM_ERR)
        );
    }

    #[test]
    fn curves_from_face_need_a_kind() {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        let k = Kernel::default();
        assert!(create_curves_from_face(&k, &mut b, f, OrientType::Same, false, false).is_err());
        assert!(matches!(
            create_curves_from_face(&k, &mut b, f, OrientType::Same, true, false),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn trimming_skips_missing_and_degenerate_curves() {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        b.face_mut(f).unwrap().surface = Some(plane());
        b.face_mut(f).unwrap().uv_domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let k = Kernel::default();
        let uv = [None];
        let r =
            create_curves_by_trimming(&k, &mut b, f, None, None, Some(&uv), true, true).unwrap();
        assert_eq!(r.curves_3d.map(|v| v.len()), Some(0));
        assert_eq!(r.uv_curves.map(|v| v.len()), Some(0));
        let line = Curve::from(
            BSplineCurve::create_line_segment(2, Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0)).unwrap(),
        );
        let uv = [Some(line)];
        // a face without loops: CurveOnClassify's status
        let r = create_curves_by_trimming(&k, &mut b, f, Some(1.0), None, Some(&uv), false, true);
        assert!(
            matches!(&r, Err(e) if e.upstream_status().is_some()),
            "{r:?}"
        );
        assert!(create_curves_by_trimming(&k, &mut b, f, None, None, None, true, false).is_err());
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct H(u32);

    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Vertex
        }
    }

    struct NoGeometry;

    impl ClassGeometry<H> for NoGeometry {
        fn curve(&self, _o: H) -> Option<&Curve> {
            None
        }
        fn surface(&self, _o: H) -> Option<&Surface> {
            None
        }
        fn volume(&self, _o: H) -> Option<&Volume> {
            None
        }
        fn point(&self, _o: H) -> Option<Point3> {
            None
        }
    }

    /// A box whose first self-holding UV trim is replaced by a three-span line that
    /// overshoots its vertex by 1e-3, after `fix_uv_trim_curves`: the trim before and
    /// after, whether its edge use runs `Same`, and the vertex's UV point.
    fn fix_overshooting_trim() -> (Curve, Curve, bool, Point3) {
        use crate::nurbs::math::CPoint;
        let k = &mut Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
            .unwrap();
        // the first edge use holding its own UV trim curve, with its loop neighbour
        let eu = b
            .edgeuses()
            .ids()
            .find(|&e| matches!(eu1::uv_trim_curve(&b, e), Ok((Some(_), Some(h))) if h == e))
            .unwrap();
        let prev = eu1::cw_edgeuse(&b, eu).unwrap().unwrap();
        let vu = eu1::vertexuse(&b, eu).unwrap().unwrap();
        let v = b.vertexuse(vu).unwrap().vertex.unwrap();
        let f = eu1::face(&b, eu).unwrap().unwrap();
        let dom = uv_domain(&b, f).unwrap();

        // replace the trim by a three-span line that overshoots the vertex by `gap`
        let ivl = held_curve(&b, eu).unwrap().natural_interval();
        let (t0, t1) = (ivl.min(), ivl.max());
        let same = eu1::orientation(&b, eu).unwrap() == OrientType::Same;
        let (tv, tf) = if same { (t0, t1) } else { (t1, t0) };
        let at_vertex = held_curve(&b, eu).unwrap().evaluate_point(k, tv).unwrap();
        let far = held_curve(&b, eu).unwrap().evaluate_point(k, tf).unwrap();
        let gap = 1e-3;
        let dir = (at_vertex - far) * (1.0 / at_vertex.distance(far));
        let overshoot = at_vertex + dir * gap;
        let (start, end) = if same {
            (overshoot, far)
        } else {
            (far, overshoot)
        };
        let lerp = |s: f64| start + (end - start) * s;
        let pw: Vec<CPoint> = [0.0, 0.25, 0.75, 1.0]
            .iter()
            .map(|&s| {
                let p = lerp(s);
                CPoint::new(p.x, p.y, 0.0, 1.0)
            })
            .collect();
        let dt = t1 - t0;
        let u = [t0, t0, t0 + dt / 3.0, t0 + 2.0 * dt / 3.0, t1, t1];
        *held_curve_mut(&mut b, eu).unwrap() =
            Curve::from(BSplineCurve::from_data(2, 3, 5, 1, &pw, &u).unwrap());

        let before = held_curve(&b, eu).unwrap().clone();
        let fixed = fix_uv_trim_curves(k, &mut b, eu, prev, v, 1e-5, gap, &dom).unwrap();
        assert!(fixed);
        let after = held_curve(&b, eu).unwrap().clone();
        (before, after, same, at_vertex)
    }

    /// What [`keep_trim_covered`] did to a box's first self-holding UV trim ([`kept_covered`]).
    struct Kept {
        /// The edge's tolerance before and after.
        tolerance: [f64; 2],
        /// The pieces its bounds bisected.
        pieces: u64,
        /// How many trims it bounded.
        bounds: u64,
        /// `trim_deviation_bound` of the edited trim on its own, as the check bounds it (budget
        /// and all), and the pieces it bisected.
        edited: (Option<f64>, u64),
        /// `trim_deviation_bound` of the trim before the edit on its own, at its tolerance then,
        /// and the pieces it bisected.
        was: (Option<f64>, u64),
    }

    /// A box and its first self-holding edge use, with a maker of UV trims for it: its own trim
    /// as a quadratic bowed off the edge by `bow` at its middle, its start then moved by `miss`
    /// along it.
    fn box_trims(k: &mut Kernel) -> (Brep, EdgeuseId, impl Fn(f64, f64) -> Curve) {
        use crate::nurbs::math::CPoint;
        let b = crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
            .unwrap();
        let eu = b
            .edgeuses()
            .ids()
            .find(|&e| matches!(eu1::uv_trim_curve(&b, e), Ok((Some(_), Some(h))) if h == e))
            .unwrap();
        let ivl = held_curve(&b, eu).unwrap().natural_interval();
        let (t0, t1) = (ivl.min(), ivl.max());
        let start = held_curve(&b, eu).unwrap().evaluate_point(k, t0).unwrap();
        let end = held_curve(&b, eu).unwrap().evaluate_point(k, t1).unwrap();
        let along = (end - start) * (1.0 / end.distance(start));
        let aside = Point3::new(-along.y, along.x, 0.0);
        let trim = move |bow: f64, miss: f64| {
            let ends = [start + along * miss, end];
            let middle = (start + end) * 0.5 + aside * (2.0 * bow);
            let pw: Vec<CPoint> = [ends[0], middle, ends[1]]
                .iter()
                .map(|p| CPoint::new(p.x, p.y, 0.0, 1.0))
                .collect();
            let u = [t0, t0, t0, t1, t1, t1];
            Curve::from(BSplineCurve::from_data(2, 2, 5, 2, &pw, &u).unwrap())
        };
        (b, eu, trim)
    }

    /// A box's first self-holding UV trim, bowed off its edge by `bow` at its middle, its end at
    /// its vertex then moved by `miss`: what [`keep_trim_covered`] does, and the two bounds it
    /// may take, each taken on its own on a kernel of its own.
    fn kept_covered(bow: f64, miss: f64) -> Kept {
        let k = &mut Kernel::default();
        let (mut b, eu, trim) = box_trims(k);
        *held_curve_mut(&mut b, eu).unwrap() = trim(bow, 0.0);
        let before = trim_before(k, &mut b, eu, eu).unwrap();
        *held_curve_mut(&mut b, eu).unwrap() = trim(bow, miss);
        let e = eu1::edge(&b, eu).unwrap().unwrap();
        let tolerance = b.edge(e).unwrap().tolerance;
        let fit = crate::topology::edgeuse::p3::fit_tolerance(k, &mut b, e).unwrap();
        let alone = |trim: &Curve, fit: f64, tols: [f64; 2], budget: Option<usize>| {
            let k = Kernel::default();
            let bound = crate::topology::edgeuse::p3::trim_deviation_bound(
                &k, &b, eu, trim, fit, tols, budget,
            )
            .unwrap();
            (bound, k.work_counters.trim_bisection_pieces())
        };
        let edited = alone(
            held_curve(&b, eu).unwrap(),
            fit,
            [tolerance, f64::INFINITY],
            Some(KEEP_COVERED_PIECES),
        );
        let was = before
            .as_ref()
            .map(|w| alone(&w.trim, w.fit, [w.tolerance; 2], None))
            .unwrap();
        let (pieces, bounds) = (
            k.work_counters.trim_bisection_pieces(),
            k.work_counters.trim_deviation_bounds(),
        );
        keep_trim_covered(k, &mut b, eu, eu, before.as_ref()).unwrap();
        Kept {
            tolerance: [tolerance, b.edge(e).unwrap().tolerance],
            pieces: k.work_counters.trim_bisection_pieces() - pieces,
            bounds: k.work_counters.trim_deviation_bounds() - bounds,
            edited,
            was,
        }
    }

    /// With "Certify geometry" off, a trim edited to bow `1e-3` off its edge (far past the box's
    /// tolerance) from one on it is seen past half the tolerance: the edge is raised to twice the
    /// gap seen, with no interval bound taken. The raise covers the trim (at least the bow, the
    /// quadratic's largest distance, which the samples see at its middle) and is at most twice
    /// it; certified, the edge is raised to the proved bound, about the bow itself.
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn an_uncertified_raise_covers_a_bowed_trim_from_its_samples() {
        let bow = 1e-3;
        for certify in [true, false] {
            let k = &mut Kernel::default();
            k.certify_geometry = certify;
            let (mut b, eu, trim) = box_trims(k);
            *held_curve_mut(&mut b, eu).unwrap() = trim(0.0, 0.0);
            let before = trim_before(k, &mut b, eu, eu).unwrap();
            *held_curve_mut(&mut b, eu).unwrap() = trim(bow, 0.0);
            let e = eu1::edge(&b, eu).unwrap().unwrap();
            let tolerance = b.edge(e).unwrap().tolerance;
            assert!(2.0 * tolerance < bow, "{tolerance:e}");
            let bounds = k.work_counters.trim_deviation_bounds();
            keep_trim_covered(k, &mut b, eu, eu, before.as_ref()).unwrap();
            let raised = b.edge(e).unwrap().tolerance;
            let proofs = k.work_counters.trim_deviation_bounds() - bounds;
            assert!(
                raised >= bow * (1.0 - 1e-9),
                "certify {certify}: {raised:e} covers {bow:e}"
            );
            assert!(
                raised <= 2.0 * bow * (1.0 + 1e-9),
                "certify {certify}: {raised:e}"
            );
            if !certify {
                assert_eq!(proofs, 0, "the raise from the samples alone");
            }
        }
    }

    /// A trim seen past its edge's tolerance before its end is moved is asked about first, and
    /// as it was not covered the moved trim is not bounded at all: the tolerance stays, as it
    /// does when both bounds are taken (the edited trim's past the tolerance, the one before not
    /// within it), in fewer pieces than those two. A trim covered before is bounded as ever,
    /// the edge raised to the edited trim's own bound or left.
    #[test]
    fn a_trim_not_covered_before_its_end_moves_is_not_bounded_after() {
        let within = |b: Option<f64>, tol: f64| b.is_some_and(|b| b <= tol);
        let past = |b: Option<f64>, tol: f64| b.is_some_and(|b| b > tol);
        for (bow, miss) in [(2e-3, 1e-3), (1e-3, 1e-7), (2e-3, 0.5)] {
            let kept = kept_covered(bow, miss);
            let [tol, after] = kept.tolerance;
            let at = format!("{bow:e} {miss:e}");
            assert!(!within(kept.was.0, tol), "{at}: {:?} {tol:e}", kept.was);
            assert!(past(kept.edited.0, tol), "{at}: {:?} {tol:e}", kept.edited);
            assert_eq!(after.to_bits(), tol.to_bits(), "{at}");
            assert_eq!(kept.bounds, 1, "{at}");
            assert!(
                kept.pieces < kept.edited.1 + kept.was.1,
                "{at}: {} {:?} {:?}",
                kept.pieces,
                kept.edited,
                kept.was
            );
        }
        for (bow, miss, raised) in [(0.0, 1e-3, true), (1e-7, 1e-3, true), (1e-7, 1e-7, false)] {
            let kept = kept_covered(bow, miss);
            let [tol, after] = kept.tolerance;
            let at = format!("{bow:e} {miss:e}");
            assert!(within(kept.was.0, tol), "{at}: {:?} {tol:e}", kept.was);
            assert_eq!(past(kept.edited.0, tol), raised, "{at}: {:?}", kept.edited);
            let raised_to = kept.edited.0.filter(|_| raised).unwrap_or(tol);
            assert_eq!(after.to_bits(), raised_to.to_bits(), "{at}");
            assert_eq!(kept.bounds, if raised { 2 } else { 1 }, "{at}");
        }
    }

    /// A trim off its edge only between the 33 even samples is not seen past the edge's
    /// tolerance before its end moves, though it is past it. The moved trim is then not bounded
    /// past the tolerance, whether its end moved past it or within it: the trim before was not
    /// covered, so nothing is raised, in fewer pieces than the moved trim's bound alone takes.
    /// (Two such bounds took most of the time an imported part took to open.) Where the bound is
    /// needed, it is the same number, in as many pieces.
    #[test]
    fn a_trim_past_its_tolerance_between_the_samples_is_not_bounded_after() {
        use crate::nurbs::math::CPoint;
        let k = &mut Kernel::default();
        let (mut b, eu, _) = box_trims(k);
        let ivl = held_curve(&b, eu).unwrap().natural_interval();
        let (t0, t1) = (ivl.min(), ivl.max());
        let start = held_curve(&b, eu).unwrap().evaluate_point(k, t0).unwrap();
        let end = held_curve(&b, eu).unwrap().evaluate_point(k, t1).unwrap();
        let along = (end - start) * (1.0 / end.distance(start));
        let aside = Point3::new(-along.y, along.x, 0.0);
        // (a bump between the 10th and the 11th of the 32 even pieces, a quadratic span each)
        let trim = |miss: f64| {
            let at = [0.0, 5.0, 10.0, 10.5, 11.0, 21.5, 32.0].map(|i| i / 32.0);
            let off = [miss, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            let bump = [0.0, 0.0, 0.0, 4e-3, 0.0, 0.0, 0.0];
            let pw: Vec<CPoint> = at
                .iter()
                .zip(off.iter().zip(bump))
                .map(|(&s, (&o, h))| start + (end - start) * s + along * o + aside * h)
                .map(|p| CPoint::new(p.x, p.y, 0.0, 1.0))
                .collect();
            let u = [0.0, 0.0, 0.0, 10.0, 10.0, 11.0, 11.0, 32.0, 32.0, 32.0]
                .map(|i| t0 + (t1 - t0) * i / 32.0);
            Curve::from(BSplineCurve::from_data(2, 6, 9, 2, &pw, &u).unwrap())
        };
        let e = eu1::edge(&b, eu).unwrap().unwrap();
        let tol = b.edge(e).unwrap().tolerance;
        *held_curve_mut(&mut b, eu).unwrap() = trim(0.0);
        let before = trim_before(k, &mut b, eu, eu).unwrap();
        let seen = crate::topology::edgeuse::p3::trim_seen_past;
        assert!(!seen(k, &b, eu, &trim(0.0), tol).unwrap());
        for miss in [1e-3, 0.25 * tol] {
            let moved = trim(miss);
            *held_curve_mut(&mut b, eu).unwrap() = moved.clone_for_evaluation().unwrap();
            let fit = crate::topology::edgeuse::p3::fit_tolerance(k, &mut b, e).unwrap();
            let (alone, asked) = (Kernel::default(), Kernel::default());
            let limits = [tol, f64::INFINITY];
            let most = KEEP_COVERED_PIECES;
            let bound = crate::topology::edgeuse::p3::trim_deviation_bound(
                &alone,
                &b,
                eu,
                &moved,
                fit,
                limits,
                Some(most),
            )
            .unwrap()
            .unwrap();
            assert!(bound > tol && bound < 0.01, "{bound:e}");
            let whole = alone.work_counters.trim_bisection_pieces();
            let needed = crate::topology::edgeuse::p3::trim_deviation_bound_if_needed(
                &asked,
                &b,
                eu,
                &moved,
                fit,
                tol,
                most,
                &|| Ok(true),
            )
            .unwrap()
            .unwrap();
            assert_eq!(needed.to_bits(), bound.to_bits());
            assert_eq!(asked.work_counters.trim_bisection_pieces(), whole);
            let pieces = k.work_counters.trim_bisection_pieces();
            keep_trim_covered(k, &mut b, eu, eu, before.as_ref()).unwrap();
            let pieces = k.work_counters.trim_bisection_pieces() - pieces;
            assert_eq!(b.edge(e).unwrap().tolerance.to_bits(), tol.to_bits());
            assert!(pieces < whole, "{pieces} of {whole}");
        }
    }

    /// The sampling that picks which proof [`keep_trim_covered`] runs first polls the kernel's
    /// cancel token before each sample, and a cancellation there is the kernel's cancelled
    /// status, not a trim seen within its tolerance: on a box's trim lying on its edge, sampled
    /// end to end at its 33 even samples, a token cancelled from any of the polls cancels it. A
    /// trim bowed off its edge is seen past its tolerance at a sample before the last.
    #[test]
    fn a_cancel_during_the_trim_sampling_cancels_it() {
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        let (b, eu, trim) = box_trims(&mut k);
        let e = eu1::edge(&b, eu).unwrap().unwrap();
        let tol = b.edge(e).unwrap().tolerance;
        let seen = |k: &mut Kernel, token: CancelToken, trim: &Curve| {
            k.set_cancel_token(token);
            let r = crate::topology::edgeuse::p3::trim_seen_past(k, &b, eu, trim, tol);
            k.clear_cancel_token();
            r
        };
        let (on, bowed) = (trim(0.0, 0.0), trim(1e-3, 0.0));
        let counting = CancelToken::after_polls(u64::MAX);
        assert!(!seen(&mut k, counting.clone(), &on).unwrap());
        let polls = counting.polls().unwrap();
        assert_eq!(polls, 33);
        for n in 1..=polls {
            let r = seen(&mut k, CancelToken::after_polls(n), &on);
            assert!(
                matches!(&r, Err(e) if e.is_cancelled()),
                "cancelled from poll {n} of {polls}: {r:?}"
            );
        }
        let counting = CancelToken::after_polls(u64::MAX);
        assert!(seen(&mut k, counting.clone(), &bowed).unwrap());
        let bowed_polls = counting.polls().unwrap();
        assert!(bowed_polls < polls, "{bowed_polls} of {polls} polls");
    }

    /// The sampling that picks which proof [`keep_trim_covered`] runs first takes only the even
    /// samples, not the per-span ones the sampled trim gap adds: a box's trim lying on its edge
    /// as 13 linear spans is still looked at in 33 polls, where the sampled gap polls more.
    #[test]
    fn the_trim_sampling_skips_the_per_span_samples() {
        use crate::kernel::CancelToken;
        use crate::nurbs::math::CPoint;
        let mut k = Kernel::default();
        let (b, eu, _) = box_trims(&mut k);
        let e = eu1::edge(&b, eu).unwrap().unwrap();
        let tol = b.edge(e).unwrap().tolerance;
        let held = held_curve(&b, eu).unwrap();
        let ivl = held.natural_interval();
        let (t0, t1) = (ivl.min(), ivl.max());
        let start = held.evaluate_point(&k, t0).unwrap();
        let end = held.evaluate_point(&k, t1).unwrap();
        let spans = 13_u32;
        let at = |i: u32| f64::from(i) / f64::from(spans);
        let pw: Vec<CPoint> = (0..=spans)
            .map(|i| start + (end - start) * at(i))
            .map(|p| CPoint::new(p.x, p.y, 0.0, 1.0))
            .collect();
        let mut u = vec![t0];
        u.extend((0..=spans).map(|i| t0 + (t1 - t0) * at(i)));
        u.push(t1);
        let n = pw.len() - 1;
        let trim = Curve::from(BSplineCurve::from_data(2, n, n + 2, 1, &pw, &u).unwrap());
        let counting = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(counting.clone());
        let seen = crate::topology::edgeuse::p3::trim_seen_past(&k, &b, eu, &trim, tol).unwrap();
        assert!(!seen);
        assert_eq!(counting.polls(), Some(33));
        let counting = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(counting.clone());
        let gap = crate::topology::edgeuse::p3::sampled_trim_gap(&k, &b, eu, &trim).unwrap();
        assert!(gap.is_some_and(|g| g <= tol), "{gap:?} {tol:e}");
        let polls = counting.polls().unwrap();
        assert!(polls > 33, "{polls} polls");
    }

    /// With "Certify geometry" off, a trim's sampled distance from its edge is what the trim
    /// shows: none for a box's own trims, which lie on their edges.
    #[test]
    fn a_sampled_trim_gap_sees_what_the_trim_shows() {
        let k = &Kernel::default();
        let b = crate::primitive::api_primitives::create_box(
            &mut Kernel::default(),
            Point3::ZERO,
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let mut seen_any = false;
        for eu in b.edgeuses().ids() {
            let Ok((Some(trim), _)) = eu1::uv_trim_curve(&b, eu) else {
                continue;
            };
            let seen = crate::topology::edgeuse::p3::sampled_trim_gap(k, &b, eu, trim)
                .unwrap()
                .unwrap();
            assert!(seen < 1e-9, "a box's own trim is on its edge: {seen:e}");
            seen_any = true;
        }
        assert!(seen_any);
    }

    /// With "Certify geometry" off, `fix_uv_trim_curves` closing a trim's overshoot past its
    /// vertex (1e-3, far past the 1e-5 tolerance, and 1e-6, within it) leaves the edge tolerance
    /// the certified fix leaves, bit for bit.
    #[test]
    fn an_uncertified_trim_fix_keeps_the_tolerance_the_proof_keeps() {
        use crate::nurbs::math::CPoint;
        let fix = |certify: bool, gap: f64| {
            let k = &mut Kernel::default();
            k.certify_geometry = certify;
            let mut b =
                crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
                    .unwrap();
            let eu = b
                .edgeuses()
                .ids()
                .find(|&e| matches!(eu1::uv_trim_curve(&b, e), Ok((Some(_), Some(h))) if h == e))
                .unwrap();
            let prev = eu1::cw_edgeuse(&b, eu).unwrap().unwrap();
            let vu = eu1::vertexuse(&b, eu).unwrap().unwrap();
            let v = b.vertexuse(vu).unwrap().vertex.unwrap();
            let f = eu1::face(&b, eu).unwrap().unwrap();
            let dom = uv_domain(&b, f).unwrap();
            let ivl = held_curve(&b, eu).unwrap().natural_interval();
            let (t0, t1) = (ivl.min(), ivl.max());
            let same = eu1::orientation(&b, eu).unwrap() == OrientType::Same;
            let (tv, tf) = if same { (t0, t1) } else { (t1, t0) };
            let at_vertex = held_curve(&b, eu).unwrap().evaluate_point(k, tv).unwrap();
            let far = held_curve(&b, eu).unwrap().evaluate_point(k, tf).unwrap();
            let dir = (at_vertex - far) * (1.0 / at_vertex.distance(far));
            let overshoot = at_vertex + dir * gap;
            let (start, end) = if same {
                (overshoot, far)
            } else {
                (far, overshoot)
            };
            let pw: Vec<CPoint> = [0.0, 0.25, 0.75, 1.0]
                .iter()
                .map(|&s| {
                    let p = start + (end - start) * s;
                    CPoint::new(p.x, p.y, 0.0, 1.0)
                })
                .collect();
            let dt = t1 - t0;
            let u = [t0, t0, t0 + dt / 3.0, t0 + 2.0 * dt / 3.0, t1, t1];
            *held_curve_mut(&mut b, eu).unwrap() =
                Curve::from(BSplineCurve::from_data(2, 3, 5, 1, &pw, &u).unwrap());
            assert!(fix_uv_trim_curves(k, &mut b, eu, prev, v, 1e-5, gap, &dom).unwrap());
            let e = eu1::edge(&b, eu).unwrap().unwrap();
            b.edge(e).unwrap().tolerance.to_bits()
        };
        for gap in [1e-3, 1e-6] {
            assert_eq!(fix(false, gap), fix(true, gap), "gap {gap:e}");
        }
    }

    /// #959/#570 (WR-255): closing a corner's UV gap moves only the trim's end control
    /// point: same knots, interior control points untouched. Upstream cut the trim at the
    /// vertex's drop point and stretched it back over its interval, so its interior knots
    /// slid; on default flags since the flag's retirement (#18924).
    #[test]
    fn issue_959_fix_uv_trim_curves_keeps_interior_parameters() {
        let (before, after, same, at_vertex) = fix_overshooting_trim();
        let (CurveKind::BSpline(c0), CurveKind::BSpline(c1)) = (before.kind(), after.kind()) else {
            panic!("UV trim curve is no longer a B-spline");
        };
        // same knots: no parameter moved
        assert_eq!(c0.knots(None).unwrap(), c1.knots(None).unwrap());
        // interior control points untouched, the vertex end moved onto the vertex
        let (p0, p1) = (c0.control_points().unwrap(), c1.control_points().unwrap());
        assert_eq!(p0.get(1..3), p1.get(1..3));
        let moved = if same { p1.first() } else { p1.last() }.unwrap();
        let moved = Point3::new(moved.x, moved.y, 0.0);
        assert!(
            moved.distance(at_vertex) < 1e-12,
            "{moved:?} vs {at_vertex:?}"
        );
    }

    /// A straight cubic UV trim along u from the origin in two Bezier pieces (knot
    /// multiplicities 4, 3, 4), the layout of the imported trim of #14257: three control
    /// legs `short`, then three legs `long`. With `weights` it is rational; `reversed`
    /// lists the control points from the far end, so the short piece is at the end.
    fn two_piece_trim(short: f64, long: f64, weights: Option<[f64; 7]>, reversed: bool) -> Curve {
        use crate::nurbs::math::{CPoint, NOW};
        let mut x = vec![0.0];
        for leg in [short, short, short, long, long, long] {
            x.push(x.last().unwrap() + leg);
        }
        let mut pw: Vec<CPoint> = x
            .iter()
            .enumerate()
            .map(|(i, &x)| match weights {
                Some(w) => CPoint::new(x * w[i], 0.0, 0.0, w[i]),
                None => CPoint::new(x, 0.0, 0.0, NOW),
            })
            .collect();
        let mut u = [0.0, 0.0, 0.0, 0.0, 0.01, 0.01, 0.01, 1.0, 1.0, 1.0, 1.0];
        if reversed {
            pw.reverse();
            u = [0.0, 0.0, 0.0, 0.0, 0.99, 0.99, 0.99, 1.0, 1.0, 1.0, 1.0];
        }
        Curve::from(BSplineCurve::from_data(2, 6, 10, 3, &pw, &u).unwrap())
    }

    /// The Euclidean control points of a B-spline UV trim.
    fn polygon(c: &Curve) -> Vec<Point3> {
        let CurveKind::BSpline(c) = c.kind() else {
            panic!("UV trim curve is not a B-spline");
        };
        c.control_polygon().unwrap().0
    }

    /// The curvature of a B-spline UV trim at `t`.
    fn curvature(c: &Curve, t: f64, from_left: bool) -> f64 {
        let CurveKind::BSpline(c) = c.kind() else {
            panic!("UV trim curve is not a B-spline");
        };
        let d = c.evaluate(t, 2, from_left, false).unwrap();
        (d[1].x * d[2].y - d[1].y * d[2].x).abs() / det::powi(d[1].length(), 3)
    }

    /// The angle from `a` to `b`, both in the UV plane.
    fn turn(a: Vec3, b: Vec3) -> f64 {
        det::atan2(a.x * b.y - a.y * b.x, a.dot(b)).abs()
    }

    /// #14257: an end 1e-4 beside its vertex, at end control legs of 4e-5. Upstream's move
    /// of the end control point alone turns the end leg by 68 degrees. Spread, the move
    /// stops at the first control point past the short piece (0.01572 along the polygon,
    /// over 20 gaps): the four control points before it take the closed-form shares, every
    /// leg before it turns by `atan(g / d_j)`, the trim stays tangent-continuous at its
    /// triple knot and within the gap of the old trim, and its radius of curvature is
    /// nowhere below `1.5 L d_j / g` (the second piece is `y = a (1 - s)^3` over
    /// `x' = 3 L` with `a = g L / d_j`).
    #[test]
    fn issue_14257_an_end_move_longer_than_the_end_leg_is_spread() {
        let (s, l, g) = (4e-5, 0.0156, 1e-4);
        let before = two_piece_trim(s, l, None, false);
        let mut after = before.clone();
        edit_end_point(&mut after, Point3::new(0.0, g, 0.0), true, None, None).unwrap();
        let (p0, p1) = (polygon(&before), polygon(&after));

        // the shares, and the control points from the stop on untouched
        let d = [0.0, s, 2.0 * s, 3.0 * s];
        let d_j = 3.0 * s + l;
        assert_eq!(p1[0], Point3::new(0.0, g, 0.0));
        for i in 0..4 {
            let want = Point3::new(p0[i].x, g * (1.0 - d[i] / d_j), 0.0);
            assert!(p1[i].distance(want) < 1e-15, "{i}: {:?} vs {want:?}", p1[i]);
        }
        assert_eq!(p0[4..], p1[4..]);

        // every leg before the stop turns by atan(g / d_j): 0.36 degrees
        for i in 0..4 {
            let angle = turn(p0[i + 1] - p0[i], p1[i + 1] - p1[i]);
            assert!(
                (angle - det::atan(g / d_j)).abs() < 1e-9,
                "leg {i}: {angle}"
            );
        }
        // tangent-continuous at the triple knot
        let (into, out) = (p1[3] - p1[2], p1[4] - p1[3]);
        assert!(turn(into, out) < 1e-12, "{}", turn(into, out));

        // within the gap of the old trim, and no small radius of curvature
        let radius_bound = 1.5 * l * d_j / g;
        let mut largest = curvature(&after, 0.01, false).max(curvature(&after, 0.01, true));
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.0;
            let (CurveKind::BSpline(c0), CurveKind::BSpline(c1)) = (before.kind(), after.kind())
            else {
                panic!("UV trim curve is not a B-spline");
            };
            let moved = c0
                .evaluate_point(t)
                .unwrap()
                .distance(c1.evaluate_point(t).unwrap());
            assert!(moved <= g, "t {t}: moved {moved}");
            largest = largest.max(curvature(&after, t, i == 1000));
        }
        assert!(
            1.0 / largest >= radius_bound * (1.0 - 1e-9) && 1.0 / largest <= radius_bound * 1.001,
            "radius {} vs {radius_bound}",
            1.0 / largest
        );
    }

    /// #14257: an end move of a 20th of the end leg or less, or of nothing, is upstream's:
    /// the end control point alone, the others bit for bit as they were.
    #[test]
    fn issue_14257_an_end_move_small_against_the_end_leg_is_upstream_s() {
        let s = 4e-5;
        for g in [s / 32.0, 0.0] {
            let before = two_piece_trim(s, 0.0156, None, false);
            let mut after = before.clone();
            edit_end_point(&mut after, Point3::new(0.0, g, 0.0), true, None, None).unwrap();
            let (p0, p1) = (polygon(&before), polygon(&after));
            assert_eq!(p1[0], Point3::new(0.0, g, 0.0));
            assert_eq!(p0[1..], p1[1..], "gap {g}");
        }
    }

    /// #14257: a move whose reach (20 gaps: 2.5 short legs) ends at the triple knot's
    /// control point does not stop there, where the knots allow a tangent break, but at
    /// the next control point: the legs either side of the knot stay parallel.
    #[test]
    fn issue_14257_an_end_move_does_not_stop_at_a_knot_of_full_multiplicity() {
        let (s, l) = (4e-5, 0.0156);
        let g = s / 8.0;
        let before = two_piece_trim(s, l, None, false);
        let mut after = before.clone();
        edit_end_point(&mut after, Point3::new(0.0, g, 0.0), true, None, None).unwrap();
        let (p0, p1) = (polygon(&before), polygon(&after));
        let want = g * (1.0 - 3.0 * s / (3.0 * s + l));
        assert!((p1[3].y - want).abs() < 1e-15, "{} vs {want}", p1[3].y);
        assert!(turn(p1[3] - p1[2], p1[4] - p1[3]) < 1e-12);
        assert_eq!(p0[4..], p1[4..]);
    }

    /// #14257: the end of a trim (not its start) takes the same shares, a rational trim
    /// the same Euclidean control points with its weights kept, and closing the gap at
    /// one end leaves the other end where an earlier move put it.
    #[test]
    fn issue_14257_an_end_move_is_the_same_at_either_end_and_for_a_rational_trim() {
        use crate::nurbs::math::CPoint;
        let (s, l, g) = (4e-5, 0.0156, 1e-4);
        let mut plain = two_piece_trim(s, l, None, false);
        edit_end_point(&mut plain, Point3::new(0.0, g, 0.0), true, None, None).unwrap();
        let plain = polygon(&plain);

        // the end: the control points of the mirrored trim, in the opposite order
        let mut at_end = two_piece_trim(s, l, None, true);
        let end = *polygon(&at_end).last().unwrap();
        edit_end_point(&mut at_end, end + Vec3::new(0.0, g, 0.0), false, None, None).unwrap();
        let mirrored: Vec<Point3> = polygon(&at_end).into_iter().rev().collect();
        for (a, b) in plain.iter().zip(&mirrored) {
            assert!(a.distance(*b) < 1e-15, "{a:?} vs {b:?}");
        }
        // then the start, 1e-3 off at a leg of 0.0156: the second control point takes half
        // (0.0312 along the polygon is the first 20 gaps away), the end stays
        let first = polygon(&at_end);
        edit_end_point(
            &mut at_end,
            first[0] + Vec3::new(0.0, 1e-3, 0.0),
            true,
            None,
            None,
        )
        .unwrap();
        let both = polygon(&at_end);
        assert!((both[1].y - 5e-4).abs() < 1e-15, "{}", both[1].y);
        assert_eq!(both[2..], first[2..]);

        // rational: the same Euclidean control points, the weights as they were
        let w = [2.0, 0.5, 1.5, 1.0, 3.0, 0.25, 1.0];
        let mut rational = two_piece_trim(s, l, Some(w), false);
        edit_end_point(
            &mut rational,
            Point3::new(0.0, g, 0.0),
            true,
            Some(w[0]),
            None,
        )
        .unwrap();
        for (a, b) in plain.iter().zip(&polygon(&rational)) {
            assert!(a.distance(*b) < 1e-15, "{a:?} vs {b:?}");
        }
        let CurveKind::BSpline(c) = rational.kind() else {
            panic!("UV trim curve is not a B-spline");
        };
        let weights: Vec<f64> = c
            .control_points()
            .unwrap()
            .iter()
            .map(|p: &CPoint| p.w)
            .collect();
        assert_eq!(weights, w);
    }

    /// #14257 through `fix_uv_trim_curves`: a box face's trim replaced by a straight
    /// two-piece cubic (as `two_piece_trim`: legs 0.1, then about 3.23) that ends 0.3
    /// beside its vertex. Upstream's move turns the end leg by 72 degrees. Spread, it stops
    /// at the sixth control point (`d_j` about 6.77, the first over 20 gaps where the knots
    /// keep the trim tangent-continuous): the end is on the vertex, no point of the trim
    /// moves by more than the gap, and the radius of curvature is `1.5 L d_j / g` at its
    /// smallest (within 1%: the gap is square to the trim within 0.03 rad).
    #[test]
    fn issue_14257_closing_a_gap_longer_than_the_end_leg_leaves_no_hook() {
        use crate::nurbs::math::{CPoint, NOW};
        let k = &mut Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
            .unwrap();
        let eu = b
            .edgeuses()
            .ids()
            .find(|&e| matches!(eu1::uv_trim_curve(&b, e), Ok((Some(_), Some(h))) if h == e))
            .unwrap();
        let prev = eu1::cw_edgeuse(&b, eu).unwrap().unwrap();
        let vu = eu1::vertexuse(&b, eu).unwrap().unwrap();
        let v = b.vertexuse(vu).unwrap().vertex.unwrap();
        let f = eu1::face(&b, eu).unwrap().unwrap();
        let dom = uv_domain(&b, f).unwrap();

        let ivl = held_curve(&b, eu).unwrap().natural_interval();
        let (t0, t1) = (ivl.min(), ivl.max());
        let same = eu1::orientation(&b, eu).unwrap() == OrientType::Same;
        let (tv, tf) = if same { (t0, t1) } else { (t1, t0) };
        let at_vertex = held_curve(&b, eu).unwrap().evaluate_point(k, tv).unwrap();
        let far = held_curve(&b, eu).unwrap().evaluate_point(k, tf).unwrap();
        let (g, s) = (0.3, 0.1);
        let dir = (far - at_vertex) * (1.0 / at_vertex.distance(far));
        let beside = at_vertex + Vec3::new(-dir.y, dir.x, 0.0) * g;
        let len = beside.distance(far);
        let l = (len - 3.0 * s) / 3.0;
        let along = (far - beside) * (1.0 / len);
        let mut pw: Vec<CPoint> = [
            0.0,
            s,
            2.0 * s,
            3.0 * s,
            3.0 * s + l,
            3.0 * s + 2.0 * l,
            len,
        ]
        .iter()
        .map(|&d| {
            let p = beside + along * d;
            CPoint::new(p.x, p.y, 0.0, NOW)
        })
        .collect();
        let dt = t1 - t0;
        let mut tk = t0 + 0.01 * dt;
        if !same {
            pw.reverse();
            tk = t1 - 0.01 * dt;
        }
        let u = [t0, t0, t0, t0, tk, tk, tk, t1, t1, t1, t1];
        *held_curve_mut(&mut b, eu).unwrap() =
            Curve::from(BSplineCurve::from_data(2, 6, 10, 3, &pw, &u).unwrap());

        let before = held_curve(&b, eu).unwrap().clone();
        assert!(fix_uv_trim_curves(k, &mut b, eu, prev, v, 1e-5, g, &dom).unwrap());
        let after = held_curve(&b, eu).unwrap().clone();

        let end = after.evaluate_point(k, tv).unwrap();
        assert!(end.distance(at_vertex) < 1e-12, "{end:?} vs {at_vertex:?}");
        let radius_bound = 1.5 * l * (3.0 * s + 2.0 * l) / g;
        let mut largest: f64 = 0.0;
        for i in 0..=1000 {
            let t = t0 + dt * f64::from(i) / 1000.0;
            largest = largest
                .max(curvature(&after, t, false))
                .max(curvature(&after, t, true));
            let moved = before
                .evaluate_point(k, t)
                .unwrap()
                .distance(after.evaluate_point(k, t).unwrap());
            assert!(moved <= g, "t {t}: moved {moved}");
        }
        assert!(
            (1.0 / largest - radius_bound).abs() < 0.01 * radius_bound,
            "radius {} vs {radius_bound}",
            1.0 / largest
        );
    }

    /// A plane whose points are `(su u, sv v, 0)`, over a domain that holds the trims below.
    fn stretched_plane(su: f64, sv: f64) -> Surface {
        Surface::from(Plane::new(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(su, sv),
            &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
        ))
    }

    /// The curvature at `t` of the image of the UV trim `c` on [`stretched_plane`] `(1, a)`:
    /// the plane curve `(x, a y)`.
    fn image_curvature(c: &Curve, t: f64, from_left: bool, a: f64) -> f64 {
        let CurveKind::BSpline(c) = c.kind() else {
            panic!("UV trim curve is not a B-spline");
        };
        let d = c.evaluate(t, 2, from_left, false).unwrap();
        let (dx, dy, ddx, ddy) = (d[1].x, a * d[1].y, d[2].x, a * d[2].y);
        (dx * ddy - dy * ddx).abs() / det::powi(det::hypot(dx, dy), 3)
    }

    /// #21226: a gap small in (u, v) against the end leg (a 32nd of the leg, under the
    /// twentieth `spread_end_move` moves an end alone for) on a plane whose v is stretched
    /// 100 times: on the surface the gap is 100 g = 3.125 legs. Judged in (u, v) alone the end
    /// control point moves alone, and the image's end leg turns by atan(100 g / s) = 72.26
    /// degrees, its end radius (s² + (100 g)²)^1.5 / ((2/3) 100 g s) = 6.78e-4 (a cubic's
    /// end curvature, (2/3) |leg × next leg| / |leg|³). Judged on the surface too, the move
    /// reaches 20 surface gaps (2.5e-3) and stops where it does for a gap that large in
    /// (u, v): at the first control point past the short piece, the shares those of
    /// [`issue_14257_an_end_move_longer_than_the_end_leg_is_spread`] for this gap. The
    /// image's legs before the stop turn by `atan(100 g / d_j)` = 0.456 degrees, and its
    /// radius is nowhere below `1.5 L d_j / (100 g)` = 2.94, the UV bound's image.
    #[test]
    fn issue_21226_an_end_move_small_in_uv_and_not_on_the_surface_is_spread() {
        let k = &Kernel::default();
        let (s, l, a) = (4e-5, 0.0156, 100.0);
        let g = s / 32.0;
        let surface = stretched_plane(1.0, a);
        let before = two_piece_trim(s, l, None, false);
        let p0 = polygon(&before);
        let image_leg =
            |p: &[Point3], i: usize| Vec3::new(p[i + 1].x - p[i].x, a * (p[i + 1].y - p[i].y), 0.0);

        // judged in (u, v) alone: the end control point moves alone
        let mut alone = before.clone();
        edit_end_point(&mut alone, Point3::new(0.0, g, 0.0), true, None, None).unwrap();
        let pa = polygon(&alone);
        assert_eq!(pa[1..], p0[1..]);
        let hook = turn(image_leg(&p0, 0), image_leg(&pa, 0));
        assert!(
            (hook - det::atan(a * g / s)).abs() < 1e-12,
            "{} degrees",
            hook.to_degrees()
        );
        assert!(
            (hook.to_degrees() - 72.26).abs() < 0.01,
            "{}",
            hook.to_degrees()
        );
        let end_radius = 1.0 / image_curvature(&alone, 0.0, false, a);
        let want = det::powi(det::hypot(s, a * g), 3) / (2.0 / 3.0 * a * g * s);
        assert!(
            (end_radius - want).abs() < 1e-9 * want,
            "{end_radius} vs {want}"
        );
        assert!((end_radius - 6.78e-4).abs() < 1e-6, "{end_radius}");

        // judged on the surface too: spread to the first control point past the short piece
        let mut spread = before.clone();
        edit_end_point(
            &mut spread,
            Point3::new(0.0, g, 0.0),
            true,
            None,
            Some((k, &surface)),
        )
        .unwrap();
        let p1 = polygon(&spread);
        let d = [0.0, s, 2.0 * s, 3.0 * s];
        let d_j = 3.0 * s + l;
        for i in 0..4 {
            let want = Point3::new(p0[i].x, g * (1.0 - d[i] / d_j), 0.0);
            assert!(p1[i].distance(want) < 1e-18, "{i}: {:?} vs {want:?}", p1[i]);
        }
        assert_eq!(p0[4..], p1[4..]);
        for i in 0..4 {
            let angle = turn(image_leg(&p0, i), image_leg(&p1, i));
            assert!(
                (angle - det::atan(a * g / d_j)).abs() < 1e-9,
                "leg {i}: {}",
                angle.to_degrees()
            );
        }
        let bound = 1.5 * l * d_j / (a * g);
        let mut largest: f64 = 0.0;
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.0;
            largest = largest
                .max(image_curvature(&spread, t, false, a))
                .max(image_curvature(&spread, t, true, a));
        }
        assert!(
            1.0 / largest >= 0.99 * bound,
            "radius {} vs {bound}",
            1.0 / largest
        );
    }

    /// #21226: where the surface asks for no farther reach than (u, v) does, the edit is the
    /// one without the surface, bit for bit: an unstretched plane, a plane stretched along
    /// the legs (the surface asks for less), and a gap (u, v) already spreads.
    #[test]
    fn issue_21226_an_end_move_the_surface_does_not_stretch_is_as_in_uv() {
        let k = &Kernel::default();
        let s = 4e-5;
        for (su, sv, g) in [
            (1.0, 1.0, s / 32.0),
            (100.0, 1.0, s / 32.0),
            (1.0, 1.0, 1e-4),
            (100.0, 1.0, 1e-4),
        ] {
            let surface = stretched_plane(su, sv);
            let before = two_piece_trim(s, 0.0156, None, false);
            let mut plain = before.clone();
            edit_end_point(&mut plain, Point3::new(0.0, g, 0.0), true, None, None).unwrap();
            let mut on = before.clone();
            edit_end_point(
                &mut on,
                Point3::new(0.0, g, 0.0),
                true,
                None,
                Some((k, &surface)),
            )
            .unwrap();
            assert_eq!(polygon(&plain), polygon(&on), "({su}, {sv}) gap {g}");
        }
    }

    /// #21226 review: the surface's farther stop is not taken where it would move a control
    /// point off the surface's domain. Two cubic pieces at the domain's right edge, u = 0.01
    /// of `[0, 0.01] x [0, 6]` on `(10000 u, v, 0)`, the start moved 0.001 to the right: in
    /// (u, v) the gap is a thousandth of the end leg and the end moves alone; on the surface
    /// it is 10 against a polygon about 106 long, so the reach of 200 would spread the move to
    /// the far end and push control points 2 to 5 past u = 0.01. The stop in (u, v) stands:
    /// the edit is the one without the surface, and every control point stays on the domain.
    #[test]
    fn issue_21226_a_farther_stop_that_leaves_the_surface_domain_is_not_taken() {
        use crate::nurbs::math::{CPoint, NOW};
        let k = &Kernel::default();
        let surface = Surface::from(Plane::new(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(10000.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 0.01, 6.0),
        ));
        let pw: Vec<CPoint> = [
            (0.0, 0.0),
            (0.0, 1.0),
            (0.01, 2.0),
            (0.01, 3.0),
            (0.01, 4.0),
            (0.01, 5.0),
            (0.01, 6.0),
        ]
        .iter()
        .map(|&(u, v)| CPoint::new(u, v, 0.0, NOW))
        .collect();
        let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        let before = Curve::from(BSplineCurve::from_data(2, 6, 10, 3, &pw, &knots).unwrap());
        let target = Point3::new(0.001, 0.0, 0.0);
        let mut plain = before.clone();
        edit_end_point(&mut plain, target, true, None, None).unwrap();
        let mut on = before.clone();
        edit_end_point(&mut on, target, true, None, Some((k, &surface))).unwrap();
        let p = polygon(&on);
        assert!(
            p.iter()
                .all(|q| (0.0..=0.01).contains(&q.x) && (0.0..=6.0).contains(&q.y)),
            "{p:?}"
        );
        assert_eq!(p, polygon(&plain));
        assert_eq!(p[1..], polygon(&before)[1..]);
    }

    /// #21226 review: a control point already off the surface's domain does not stop the
    /// farther reach when the move takes it no farther off. On
    /// `issue_21226_an_end_move_small_in_uv_and_not_on_the_surface_is_spread`'s plane
    /// `(u, 100 v, 0)` and trim, with the domain ending at u = 1e-4: control point 3 (u =
    /// 1.2e-4) and those past it are off it, and the move across the trim, along v, leaves
    /// their u as it is. The move is still spread (judged in (u, v) alone the start control
    /// point would move alone), and no control point's u changes.
    #[test]
    fn issue_21226_a_control_point_already_off_the_domain_moved_no_farther_off_keeps_the_reach() {
        let k = &Kernel::default();
        let (s, l, a) = (4e-5, 0.0156, 100.0);
        let g = s / 32.0;
        let narrow = Surface::from(Plane::new(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, a),
            &Extent2d::from_bounds(-1.0, -1.0, 1e-4, 1.0),
        ));
        let before = two_piece_trim(s, l, None, false);
        let p0 = polygon(&before);
        assert!(p0[3].x > 1e-4);
        let mut on_narrow = before.clone();
        edit_end_point(
            &mut on_narrow,
            Point3::new(0.0, g, 0.0),
            true,
            None,
            Some((k, &narrow)),
        )
        .unwrap();
        let pn = polygon(&on_narrow);
        assert!(
            pn[1].y > 0.0 && pn[2].y > 0.0 && pn[3].y > 0.0,
            "spread past control point 3: {pn:?}"
        );
        for (a, b) in p0.iter().zip(&pn) {
            assert_eq!(a.x, b.x);
        }
    }

    /// #21226 review: a failure to evaluate the surface the move is judged on is passed on,
    /// not read as a surface that asks for no farther reach; a control point off a bounded
    /// spline surface's domain is measured at the domain's nearest point and is no failure.
    #[test]
    fn issue_21226_a_surface_that_does_not_evaluate_fails_the_end_move() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let k = &Kernel::default();
        let before = two_piece_trim(4e-5, 0.0156, None, false);
        let broken = Surface::from(BSplineSurface::new());
        let mut on = before.clone();
        assert!(edit_end_point(
            &mut on,
            Point3::new(0.0, 1e-6, 0.0),
            true,
            None,
            Some((k, &broken))
        )
        .is_err());
        // a trim whose control points run from u = 0 to 1.5, past the patch's [0, 1] in u
        let before = two_piece_trim(4e-5, 0.5, None, false);
        let patch = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.01, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(0.01, 1.0, 0.0),
            )
            .unwrap(),
        );
        let mut on = before.clone();
        edit_end_point(
            &mut on,
            Point3::new(0.0, 1e-6, 0.0),
            true,
            None,
            Some((k, &patch)),
        )
        .unwrap();
    }

    /// #27976: near a sphere pole, a small 3D endpoint gap along `u` is a much larger UV
    /// step because `|∂S/∂u|` shrinks toward the pole. Spreading that UV step onto interior
    /// control points at larger `|∂S/∂u|` amplifies the 3D move well past the endpoint gap;
    /// `spread_end_move` takes the closer 3D stop when spreading would amplify in 3D.
    #[test]
    fn end_move_near_sphere_pole_does_not_amplify_interior_in_3d() {
        use crate::nurbs::math::{CPoint, NOW};
        use crate::primitive::api_primitives::create_sphere;
        let mut k = Kernel::default();
        let sphere_brep = create_sphere(&mut k, Point3::ZERO, 6.0).unwrap();
        let f = sphere_brep.face_list()[0];
        let sphere = sphere_brep.face(f).unwrap().surface.as_ref().unwrap();
        let domain = sphere.natural_uv_domain_with_nurb(&k).unwrap();
        let at = |p: Point3| {
            sphere
                .evaluate_point(&k, domain.clamp_point(Point2::new(p.x, p.y)))
                .unwrap()
        };
        // A cubic UV trim starting just off the south pole (v = 6e-5, u = 1.77e-4) and
        // running up to v = 5.8e-3 along u = 0, matching the near-pole seam geometry.
        let pts = [
            Point3::new(1.77e-4, 6e-5, 0.0),
            Point3::new(1.2e-4, 1.9e-3, 0.0),
            Point3::new(6e-5, 3.8e-3, 0.0),
            Point3::new(0.0, 5.8e-3, 0.0),
        ];
        let pw: Vec<CPoint> = pts
            .iter()
            .map(|p| CPoint::new(p.x, p.y, 0.0, NOW))
            .collect();
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let before = Curve::from(BSplineCurve::from_data(2, 3, 7, 3, &pw, &u).unwrap());
        let target = Point3::new(0.0, 6e-5, 0.0);
        let end_gap_3d = at(target).distance(at(pts[0]));

        // Without the surface, UV spreading moves interior control points so far in 3D that
        // their 3D displacement exceeds the 3D endpoint gap by more than an order of magnitude.
        let mut uv_only = before.clone();
        edit_end_point(&mut uv_only, target, true, None, None).unwrap();
        let uv_max_interior_3d = polygon(&uv_only)
            .iter()
            .zip(&pts)
            .skip(1)
            .map(|(&after, &before)| at(after).distance(at(before)))
            .fold(0.0_f64, f64::max);
        assert!(
            uv_max_interior_3d > 5.0 * end_gap_3d,
            "UV spread should amplify near pole: {uv_max_interior_3d:e} vs {end_gap_3d:e}"
        );

        // With the surface, the closer 3D stop prevents interior amplification.
        let mut on_sphere = before.clone();
        edit_end_point(&mut on_sphere, target, true, None, Some((&k, sphere))).unwrap();
        let moved = polygon(&on_sphere);
        assert_eq!(moved[1..], pts[1..]);
        assert!(at(moved[0]).distance(at(target)) < 1e-12);
    }

    /// A trim whose end is moved a little way, beside a line where its surface's parameters change
    /// speed: the surface is `(2 u, v)` below `u = 0` and `(u, v)` above it (and the same with
    /// `u` and `v` swapped). The trim's image is the straight line of slope 1/2, so in (u, v) it
    /// turns on the line, from slope 1 to slope 1/2. Its end piece has three legs of `(h, h)`,
    /// ending at the corner in the origin, and the next three are `(l, l / 2)`.
    ///
    /// The end goes from `(-3 h, -3 h)` to `(-3 m h, w - 3 m h)`: `m` times as far from the line,
    /// so the end piece becomes `m` times as long, and `w` along the line. The end piece and the
    /// corner take all of `w`. The next leg is longer than 20 times 4 w, so `w` stops at the
    /// corner. The corner stays on the line, the end piece still maps to slope 1/2, and the next
    /// leg's image turns by less than `w / l`.
    #[test]
    fn a_corner_on_a_line_where_the_surface_changes_speed_stays_on_it() {
        use crate::nurbs::math::{CPoint, NOW};
        let k = &Kernel::default();
        let (h, l, w) = (1e-4, 1e-2, 1e-5);
        for (swapped, at_start) in [(false, true), (true, true), (false, false), (true, false)] {
            let turned = |x: f64, y: f64| {
                if swapped {
                    Point3::new(y, x, 0.0)
                } else {
                    Point3::new(x, y, 0.0)
                }
            };
            let surface = two_speed_plane(swapped);
            let before: Vec<Point3> = (0..7)
                .map(|i| match f64::from(i) - 3.0 {
                    n if n < 0.0 => turned(n * h, n * h),
                    n => turned(n * l, n * l / 2.0),
                })
                .collect();
            let mut pw: Vec<CPoint> = before
                .iter()
                .map(|p| CPoint::new(p.x, p.y, 0.0, NOW))
                .collect();
            let mut knot = 0.01;
            if !at_start {
                pw.reverse();
                knot = 0.99;
            }
            let u = [0.0, 0.0, 0.0, 0.0, knot, knot, knot, 1.0, 1.0, 1.0, 1.0];
            let trim = Curve::from(BSplineCurve::from_data(2, 6, 10, 3, &pw, &u).unwrap());
            let moved_to = |target: Point3| {
                let mut c = trim.clone();
                edit_end_point(&mut c, target, at_start, None, Some((k, &surface))).unwrap();
                let mut p = polygon(&c);
                if !at_start {
                    p.reverse();
                }
                p
            };
            let case = format!("swapped {swapped}, at the start {at_start}");
            for m in [1.0 / 3.0, 0.05, 1.5] {
                let after = moved_to(turned(-3.0 * m * h, w - 3.0 * m * h));
                for i in 0..4 {
                    let from_corner = (f64::from(i) - 3.0) * m * h;
                    let want = turned(from_corner, from_corner + w);
                    let got = after[i as usize];
                    assert!(
                        got.distance(want) < 1e-17,
                        "{case}, {m}, {i}: {got:?} vs {want:?}"
                    );
                }
                assert_eq!(after[4..], before[4..], "{case}, {m}");
            }

            // A target past the line leaves no piece before the corner to scale, and one that is
            // hardly before the line leaves one too short to be a piece. The whole move is spread
            // then, as on a surface of one speed. On the surface it is `sqrt(65) h` long, from
            // `(-6 h, -3 h)` to `(h, h)`, or `sqrt(45) h` to the corner. 20 of those reach past
            // the first leg after the corner, to the control point `d_j = 3 sqrt(2) h + sqrt(5) l`
            // along the polygon.
            let corner_leg = 3.0 * std::f64::consts::SQRT_2 * h;
            let share = 1.0 - corner_leg / (corner_leg + 5f64.sqrt() * l);
            for to in [h, -1e-14] {
                let spread = moved_to(turned(to, to));
                let want = turned((3.0 * h + to) * share, (3.0 * h + to) * share);
                assert!(spread[3].distance(want) < 1e-17, "{case}: {:?}", spread[3]);
            }
        }

        // An end piece that is bent takes its bend along when it is scaled. Here five times as
        // long, its second control point would move from (-2, -100) h' to (-10, -500) h', with
        // h' = 1e-3, on the surface 400.3 h' far, where the end moves from (-3, -3) h' to
        // (-15, -15) h', 26.8 h' far. The move is spread as on a surface of one speed.
        // (2 u, v) halves the slope: the pieces meet at the corner in one direction, (1, 1) h'
        // before it and (200, 100) h' after it.
        let bent = [(-3.0, -3.0), (-2.0, -100.0), (-1.0, -1.0), (0.0, 0.0)];
        let on = [(200.0, 100.0), (400.0, 200.0), (600.0, 300.0)];
        let at = |(x, y): (f64, f64)| Point3::new(x * 1e-3, y * 1e-3, 0.0);
        let points: Vec<Point3> = bent.into_iter().chain(on).map(at).collect();
        let plane = two_speed_plane(false);
        let moves = |points: &[Point3], corner_smooth: bool, target: Point3| {
            let mut reach = vec![0.0];
            for w in points.windows(2) {
                reach.push(reach[reach.len() - 1] + w[0].distance(w[1]));
            }
            let poles: Vec<_> = points
                .iter()
                .enumerate()
                .map(|(i, &p)| (p, 1.0, i != 3 || corner_smooth))
                .collect();
            held_corner_moves(k, &plane, &poles, &reach, target, 6).unwrap()
        };
        assert_eq!(moves(&points, false, at((-15.0, -15.0))), None);

        // The image may turn by a degree at the corner before the move. The leg after it is
        // 1e-2 (1, tan a) long, with a slope that turns the image from 45 to 45.5 or 45.9
        // degrees (`tan` is the tangent of the half degree or the 0.9). Along the line the
        // corner goes w = 5e-5, less than the leg's 80th part, and the leg turns by another
        // w cos(a) / |leg| = 0.2 degrees. 0.5 degrees and that are held, 0.9 degrees and that
        // are not.
        let (h, l, w) = (1e-4, 1e-2, 5e-5);
        for (tan, held) in [
            (0.008_726_867_790_8_f64, true),
            (0.015_709_255_323_7, false),
        ] {
            let slope = (0.5 + tan) / (1.0 - 0.5 * tan);
            let points: Vec<Point3> = (0..7)
                .map(|i| match f64::from(i) - 3.0 {
                    n if n < 0.0 => Point3::new(n * h, n * h, 0.0),
                    n => Point3::new(n * l, n * l * slope, 0.0),
                })
                .collect();
            let made = moves(&points, false, Point3::new(-3.0 * h, -w - 3.0 * h, 0.0));
            assert_eq!(made.is_some(), held, "{tan}");
        }

        // a surface of one speed in each parameter has no such line: the trim turns 5.7 degrees
        // in (u, v), and its image on `(1000 u, v)` 0.006 degrees wherever the corner is
        let corner = [(-1e-3, 0.0), (0.0, 0.0), (1e-3, 1e-4)].map(|(x, y)| Point3::new(x, y, 0.0));
        let plane = stretched_plane(1000.0, 1.0);
        assert_eq!(turns_with_parameters(k, &plane, corner).unwrap(), None);
    }

    /// The bilinear surface `(2 u, v)` for `u` from -1 to 0 and `(u, v)` from 0 to 1, or with `u`
    /// and `v` swapped.
    fn two_speed_plane(swapped: bool) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        let (across, along) = ([-2.0, 0.0, 1.0], [-1.0, 1.0]);
        let (broken, plain) = ([-1.0, -1.0, 0.0, 1.0, 1.0], [-1.0, -1.0, 1.0, 1.0]);
        let point = |x: f64, y: f64| CPoint::new(x, y, 0.0, NOW);
        let made = if swapped {
            let net = along.map(|x| across.map(|y| point(x, y)).to_vec());
            BSplineSurface::from_data(1, 2, 1, 1, 3, 4, &net, &plain, &broken)
        } else {
            let net = across.map(|x| along.map(|y| point(x, y)).to_vec());
            BSplineSurface::from_data(2, 1, 1, 1, 4, 3, &net, &broken, &plain)
        };
        Surface::from(made.unwrap())
    }

    /// #14257: a trim of degree 1 has a corner at every control point. An end move within
    /// a 20th of its end leg moves the end alone, as upstream (the end leg turns at its
    /// corner); a larger one is spread to
    /// the far end, the only control point where stopping adds no corner.
    #[test]
    fn issue_14257_an_end_move_of_a_polyline_trim() {
        use crate::nurbs::math::{CPoint, NOW};
        let pw: Vec<CPoint> = [0.0, 1.0, 2.0, 4.0]
            .iter()
            .map(|&x| CPoint::new(x, 0.0, 0.0, NOW))
            .collect();
        let u = [0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
        let before = Curve::from(BSplineCurve::from_data(2, 3, 5, 1, &pw, &u).unwrap());

        let mut small = before.clone();
        edit_end_point(&mut small, Point3::new(0.0, 0.04, 0.0), true, None, None).unwrap();
        assert_eq!(polygon(&before)[1..], polygon(&small)[1..]);

        let mut large = before.clone();
        edit_end_point(&mut large, Point3::new(0.0, 0.1, 0.0), true, None, None).unwrap();
        let p = polygon(&large);
        for (i, want) in [0.1, 0.075, 0.05, 0.0].into_iter().enumerate() {
            assert!((p[i].y - want).abs() < 1e-15, "{i}: {}", p[i].y);
        }
    }

    #[test]
    fn review_of_an_empty_classification_is_rejected() {
        let k = Kernel::default();
        let mut cc: CurveClassification<H> = CurveClassification::new(&k);
        assert!(review_start_and_stop_on_seam_crv_classifies(&k, &NoGeometry, &mut cc).is_err());
    }

    /// The ball face of a block joined to a ball (#19189): its internal point and samples
    /// lie on the ball outside the block, in place and on the snapshot.
    #[test]
    fn an_internal_point_of_a_ball_face_with_a_vertex_lies_on_the_ball() {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::{create_box, create_sphere};
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 50.0, 50.0, 50.0).unwrap();
        let centre = Point3::new(64.0, 25.0, 25.0);
        let ball = create_sphere(&mut k, centre, 15.0).unwrap();
        let mut b = boolean_union(&mut k, block, ball).unwrap();
        let f = *b
            .face_list()
            .iter()
            .find(|&&f| {
                b.face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .is_some_and(|s| matches!(s.kind(), SurfaceKind::Sphere(_)))
            })
            .unwrap();
        let on_ball = |p: Point3| (p.distance(centre) - 15.0).abs() < 1e-6 && p.x > 50.0;
        let snap = calculate_an_internal_point_snapshot(&k, &b, f).unwrap();
        assert!(on_ball(snap), "{snap:?}");
        let p = calculate_an_internal_point(&k, &mut b, f).unwrap();
        assert!(on_ball(p), "{p:?}");
        let samples = interior_line_samples(&k, &mut b, f, 0.5).unwrap();
        assert!(
            !samples.is_empty() && samples.iter().all(|&q| on_ball(q)),
            "{samples:?}"
        );
    }

    /// A face whose edges carry a larger tolerance than their vertices, as a shell's
    /// working body leaves a face it offset (solidcore#3505): the internal point's first
    /// constant-V line runs along the face's `v_min` edge and meets the two edges across it
    /// at their ends, where `sm_InsertSolutions` raises each end vertex to its edge's
    /// tolerance (`SmVertex::SetTolerance`). The raise is made on the face's B-rep, through
    /// the boundary pass of the line's classification, rather than refused there as an
    /// edit the pass could not make. Here the face's trimmed cache is up to date, so the
    /// pass takes its cached branch.
    #[test]
    fn an_internal_point_raises_a_vertex_below_its_edges_tolerance() {
        internal_point_raises_the_vertices_below_their_edges_tolerance(false);
    }

    /// As [`an_internal_point_raises_a_vertex_below_its_edges_tolerance`], with the face's
    /// kept trimmed cache marked modified while its B-rep is edited: the cache is reused
    /// as it is, and the boundary pass takes its branch over every vertex use and edge use.
    #[test]
    fn an_internal_point_raises_a_vertex_below_its_edges_tolerance_without_the_cache() {
        internal_point_raises_the_vertices_below_their_edges_tolerance(true);
    }

    fn internal_point_raises_the_vertices_below_their_edges_tolerance(face_modified: bool) {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 50.0, 50.0, 50.0).unwrap();
        // the top face, z = 50
        let f = *b
            .face_list()
            .iter()
            .find(|&&f| {
                crate::topology::face::p4::vertices(&b, f, None, false, None)
                    .unwrap()
                    .iter()
                    .all(|&v| (b.vertex(v).unwrap().point.z - 50.0).abs() < 1e-9)
            })
            .unwrap();
        let face_vertices = crate::topology::face::p4::vertices(&b, f, None, false, None).unwrap();
        let vertex_tol = b.vertex(face_vertices[0]).unwrap().tolerance;
        assert!(face_vertices
            .iter()
            .all(|&v| b.vertex(v).unwrap().tolerance == vertex_tol));
        // four times the vertices' tolerance on every edge of the face, its vertices
        // left as they are
        let edge_tol = 4.0 * vertex_tol;
        let edges = crate::topology::face::p4::edges(&b, f, None, false, None).unwrap();
        assert_eq!(edges.len(), 4);
        for &e in &edges {
            b.edge_mut(e).unwrap().tolerance = edge_tol;
        }
        if face_modified {
            // keep the face's trimmed cache, mark it modified, and edit the B-rep, so
            // the lookup reuses it as it is
            crate::query::face::p2::face_surface_cache(&k, &mut b, f)
                .unwrap()
                .release();
            b.face(f)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .mark_trim_cache_face_modified();
            b.set_editing_enabled(true);
        }
        let p = calculate_an_internal_point(&k, &mut b, f).unwrap();
        b.set_editing_enabled(false);
        assert!(
            (p.z - 50.0).abs() < 1e-9 && p.x > 0.0 && p.x < 50.0 && p.y > 0.0 && p.y < 50.0,
            "{p:?}"
        );
        // the two vertices on the first line are raised to their edges' tolerance, the
        // other two are not met at an edge's end
        let mut tols: Vec<f64> = face_vertices
            .iter()
            .map(|&v| b.vertex(v).unwrap().tolerance)
            .collect();
        tols.sort_by(f64::total_cmp);
        assert_eq!(tols, [vertex_tol, vertex_tol, edge_tol, edge_tol]);
        // the raised two are the ends of one edge, the one the line runs along
        let raised: Vec<_> = face_vertices
            .iter()
            .copied()
            .filter(|&v| b.vertex(v).unwrap().tolerance == edge_tol)
            .collect();
        assert!(edges.iter().any(|&e| {
            let ends = crate::topology::edge::vertices(&b, e, None).unwrap();
            ends.len() == 2 && raised.iter().all(|&v| ends.contains(&Some(v)))
        }));
    }

    /// A whole ball's first constant-V line is its pole row, one point, on which the
    /// classification cannot drop the ball's vertex (#19189). Its internal point and samples
    /// come from the later lines, in place and on the snapshot.
    #[test]
    fn an_internal_point_of_a_whole_ball_passes_over_the_pole_row() {
        use crate::primitive::api_primitives::create_sphere;
        let mut k = Kernel::default();
        let centre = Point3::new(64.0, 25.0, 25.0);
        let mut b = create_sphere(&mut k, centre, 15.0).unwrap();
        let f = b.face_list()[0];
        let on_ball = |p: Point3| (p.distance(centre) - 15.0).abs() < 1e-6;
        let snap = calculate_an_internal_point_snapshot(&k, &b, f).unwrap();
        assert!(on_ball(snap), "{snap:?}");
        let p = calculate_an_internal_point(&k, &mut b, f).unwrap();
        assert!(on_ball(p), "{p:?}");
        let samples = interior_line_samples(&k, &mut b, f, 0.5).unwrap();
        assert!(
            !samples.is_empty() && samples.iter().all(|&q| on_ball(q)),
            "{samples:?}"
        );
    }

    /// A face that keeps the UV domain of a larger one it was cut from (solidcraft#36950): the
    /// 50 square top of a block, its domain 42 times as wide and as high, so that the lines
    /// spread over the domain are 100 apart and the square lies between two of them each way.
    /// The point and samples come from lines spread over its own trim curves, in place and on
    /// the snapshot.
    #[test]
    fn an_internal_point_of_a_face_between_the_lines_over_its_domain() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 50.0, 50.0, 50.0).unwrap();
        let f = *b
            .face_list()
            .iter()
            .find(|&&f| {
                crate::topology::face::p4::vertices(&b, f, None, false, None)
                    .unwrap()
                    .iter()
                    .all(|&v| (b.vertex(v).unwrap().point.z - 50.0).abs() < 1e-9)
            })
            .unwrap();
        let own = calculate_uv_domain_from_uv_trim_curves(&k, &mut b, f).unwrap();
        let wide = |lo: f64, hi: f64| {
            let w = hi - lo;
            (lo - 20.5 * w, lo + 21.5 * w)
        };
        let (u0, u1) = wide(own.u_min(), own.u_max());
        let (v0, v1) = wide(own.v_min(), own.v_max());
        b.face_mut(f).unwrap().uv_domain = Extent2d::from_bounds(u0, v0, u1, v1);

        let inside = |p: Point3| {
            (p.z - 50.0).abs() < 1e-9 && p.x > 0.0 && p.x < 50.0 && p.y > 0.0 && p.y < 50.0
        };
        let snap = calculate_an_internal_point_snapshot(&k, &b, f).unwrap();
        assert!(inside(snap), "{snap:?}");
        let p = calculate_an_internal_point(&k, &mut b, f).unwrap();
        assert!(inside(p), "{p:?}");
        let samples = interior_line_samples(&k, &mut b, f, 0.5).unwrap();
        assert!(
            !samples.is_empty() && samples.iter().all(|&q| inside(q)),
            "{samples:?}"
        );
    }

    #[test]
    fn fix_uv_trim_curves_clamps_out_of_domain_vertex_drop_to_uv_domain() {
        use crate::nurbs::math::CPoint;
        let k = &mut Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
            .unwrap();
        let (eu, f, dom, tv) = b
            .edgeuses()
            .ids()
            .find_map(|eu| {
                let (Some(_), Some(h)) = eu1::uv_trim_curve(&b, eu).ok()? else {
                    return None;
                };
                if h != eu {
                    return None;
                }
                let f = eu1::face(&b, eu).ok()??;
                let dom = uv_domain(&b, f).ok()?;
                let ivl = held_curve(&b, eu).ok()?.natural_interval();
                let tv = if eu1::orientation(&b, eu).ok()? == OrientType::Same {
                    ivl.min()
                } else {
                    ivl.max()
                };
                let p = held_curve(&b, eu).ok()?.evaluate_point(k, tv).ok()?;
                ((p.x - dom.max().x).abs() < 1e-6).then_some((eu, f, dom, tv))
            })
            .expect("box trim starting or ending on u_max");

        let prev = eu1::cw_edgeuse(&b, eu).unwrap().unwrap();
        let vu = eu1::vertexuse(&b, eu).unwrap().unwrap();
        let v = b.vertexuse(vu).unwrap().vertex.unwrap();

        // Replace `eu`'s trim with a straight span that leaves a small corner gap, so
        // `fix_uv_trim_curves` moves both ends to the vertex drop point.
        let ivl = held_curve(&b, eu).unwrap().natural_interval();
        let (t0, t1) = (ivl.min(), ivl.max());
        let same = tv == t0;
        let tf = if same { t1 } else { t0 };
        let at_vertex = held_curve(&b, eu).unwrap().evaluate_point(k, tv).unwrap();
        let far = held_curve(&b, eu).unwrap().evaluate_point(k, tf).unwrap();
        let dir = (far - at_vertex) * (1.0 / far.distance(at_vertex));
        let pulled_back = at_vertex + dir * 1e-3;
        let (start, end) = if same {
            (pulled_back, far)
        } else {
            (far, pulled_back)
        };
        let pw: Vec<CPoint> = [0.0, 0.25, 0.75, 1.0]
            .iter()
            .map(|&s| {
                let p = start + (end - start) * s;
                CPoint::new(p.x, p.y, 0.0, 1.0)
            })
            .collect();
        let dt = t1 - t0;
        let u = [t0, t0, t0 + dt / 3.0, t0 + 2.0 * dt / 3.0, t1, t1];
        *held_curve_mut(&mut b, eu).unwrap() =
            Curve::from(BSplineCurve::from_data(2, 3, 5, 1, &pw, &u).unwrap());

        // Populate `vertex_face_gap` and perturb `face_uv` past `dom.max().x` (simulating
        // a seam-wrapped global drop landing slightly outside a periodic surface bound).
        vu1::vertex_face_gap(k, &mut b, vu, true).unwrap();
        b.vertexuse_mut(vu).unwrap().vertex_face_gap.face_uv =
            Point2::new(dom.max().x + 5e-4, at_vertex.y);
        assert_eq!(eu1::face(&b, prev).unwrap(), Some(f));

        assert!(fix_uv_trim_curves(k, &mut b, eu, prev, v, 1e-5, 1e-3, &dom).unwrap());
        let after_eu = held_curve(&b, eu).unwrap().evaluate_point(k, tv).unwrap();
        assert!(
            dom.contains_point(Point2::new(after_eu.x, after_eu.y), 1e-12),
            "edited trim endpoint escaped domain: {after_eu:?} vs {dom:?}"
        );
    }

    /// The iso lines `points_in_face_drawing` classifies, told whether the face has a seam
    /// (and so, on a face without one, passing over the vertices and trim curves whose UV
    /// hulls the line's does not reach), classify exactly as without the hint: the same
    /// intervals (to the bit, in their `Debug` form) and the same B-rep after (the UV trims
    /// and gaps the classification makes). On a holed plate and on a cylinder's side (a face
    /// with a seam, where the hint is `Some(true)` and nothing is passed over); and
    /// `points_in_face` gives the same points on fresh copies of each.
    #[test]
    fn seam_hinted_iso_line_classification_matches_the_unhinted_one() {
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;
        let line = |a: (f64, f64), b: (f64, f64)| {
            Curve::from(
                create_line_segment(Point3::new(a.0, a.1, 0.0), Point3::new(b.0, b.1, 0.0))
                    .unwrap(),
            )
        };
        let square = |x: f64, y: f64, w: f64| {
            let c = [(x, y), (x + w, y), (x + w, y + w), (x, y + w), (x, y)];
            c.windows(2).map(|s| line(s[0], s[1])).collect::<Vec<_>>()
        };
        let mut curves = square(0.0, 0.0, 100.0);
        for i in 0..6 {
            for j in 0..6 {
                curves.extend(square(
                    8.0 + 15.0 * f64::from(i),
                    8.0 + 15.0 * f64::from(j),
                    6.0,
                ));
            }
        }
        let mut k = Kernel::default();
        let plate = create_planar_faces(&mut k, &curves).unwrap();
        let plate_face = plate.faces().ids().next().unwrap();
        let cylinder =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let side = cylinder
            .faces()
            .ids()
            .find(|&f| {
                matches!(
                    cylinder
                        .face(f)
                        .unwrap()
                        .surface
                        .as_ref()
                        .map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let cone =
            crate::primitive::api_primitives::create_cone(&mut k, Point3::ZERO, 5.0, 0.0, 15.0)
                .unwrap();
        let cone_side = cone
            .faces()
            .ids()
            .find(|&f| {
                matches!(
                    cone.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        // cylinder & cone sides have seams (cone also has an apex pole); the plate has none
        assert_eq!(
            crate::query::face::p2::face_has_seam(&k, &plate, plate_face),
            Some(false)
        );
        assert_eq!(
            crate::query::face::p2::face_has_seam(&k, &cylinder, side),
            Some(true)
        );
        assert_eq!(
            crate::query::face::p2::face_has_seam(&k, &cone, cone_side),
            Some(true)
        );

        for (brep, f) in [(&plate, plate_face), (&cylinder, side), (&cone, cone_side)] {
            let dom = brep.face(f).unwrap().uv_domain;
            let hint = crate::query::face::p2::face_has_seam(&k, brep, f);
            let (mut plain, mut hinted) = (
                brep.clone_standing_for_self().unwrap(),
                brep.clone_standing_for_self().unwrap(),
            );
            let tol = brep.face(f).unwrap().tolerance;
            for i in 0..13 {
                let u = dom.u_interval().evaluate((f64::from(i) + 0.5) / 13.0);
                let uv_line = Curve::from(
                    BSplineCurve::create_line_segment(
                        2,
                        Point3::new(u, dom.min().y, 0.0),
                        Point3::new(u, dom.max().y, 0.0),
                    )
                    .unwrap(),
                );
                let want =
                    classify_curve_on_face_in_place(&k, &mut plain, f, &uv_line, true, tol, 0)
                        .unwrap();
                let got = classify_curve_on_face_in_place_with_seams(
                    &k,
                    &mut hinted,
                    f,
                    &uv_line,
                    tol,
                    hint,
                )
                .unwrap();
                assert_eq!(format!("{got:?}"), format!("{want:?}"), "u = {u}");
            }
            // the trims, gaps and tolerances the classifications made
            assert_eq!(
                format!("{:?}", hinted.edgeuses()),
                format!("{:?}", plain.edgeuses())
            );
            assert_eq!(
                format!("{:?}", hinted.vertexuses()),
                format!("{:?}", plain.vertexuses())
            );
            assert_eq!(
                format!("{:?}", hinted.edges()),
                format!("{:?}", plain.edges())
            );
            assert_eq!(
                format!("{:?}", hinted.vertices()),
                format!("{:?}", plain.vertices())
            );

            // `points_in_face` is deterministic and succeeds across planar/seam/pole faces.
            let (mut a, mut c) = (
                brep.clone_standing_for_self().unwrap(),
                brep.clone_standing_for_self().unwrap(),
            );
            let mut ka = Kernel::default();
            let mut kc = Kernel::default();
            let pa = points_in_face(&mut ka, &mut a, f, 3).unwrap();
            let pc = points_in_face(&mut kc, &mut c, f, 3).unwrap();
            assert_eq!(pa, pc);
            assert_eq!(pa.uv.len(), 3);
        }
    }
}
