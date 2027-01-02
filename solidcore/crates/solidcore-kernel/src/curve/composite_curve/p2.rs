//! `SmCompositeCurve`, part 2: reading composite curves and their segments from a
//! database, joining the segments into one B-spline, and the simultaneous offsetter of
//! composite curves (raw offsets, corner fills, intersection and trimming, bow-tie
//! repair, classification and B-spline approximation).
//!
//! Upstream: `source/SMLib/src/SmCompositeCurve.cpp`, `source/SMLib/inc/SmCompositeCurve.h`.
//!
//! | Rust                                                   | Upstream                                              |
//! |--------------------------------------------------------|-------------------------------------------------------|
//! | [`CompositeCurveSegment::new`]                         | `SmCompositeCurveSegment(pParentCurve, bSameSense, dGapStart, dGapEnd)` |
//! | [`CompositeCurveSegment::read_from_db`]                | `SmCompositeCurveSegment::ReadFromDB` (static)        |
//! | [`CompositeCurveSegment::write_to_db`]                 | `SmCompositeCurveSegment::WriteToDB`                  |
//! | [`OffsetMapAttribute::make_copy`]                      | `SmOffsetMapAttribute::MakeCopy`                      |
//! | [`check_bow_ties`]                                     | `sm_CheckBowTies` (static)                            |
//! | [`fix_bow_tie`]                                        | `sm_FixBowTie`                                        |
//! | [`CompositeCurve::create_offsets_of_many_curves`], [`OffsetParams`], [`TrimmedOffsets`], [`OffsetPiece`] | `CreateOffsetsOfManyCurves` (static) |
//! | [`CompositeCurve::intersect_and_trim_offsets`]         | `IntersectAndTrimOffsets` (static)                    |
//! | [`CompositeCurve::create_trimmed_offsets`], [`OffsetDirection`] | `CreateTrimmedOffsets`, `SmOffsetDirectionType` |
//! | [`CompositeCurve::make_composite_nurb`], [`CompositeCurve::make_composite_nurb_with_breaks`] | `MakeCompositeNurb` |
//! | [`CompositeCurve::read_from_db`]                       | `SmCompositeCurve::ReadFromDB` (static)               |
//! | [`CompositeCurve::write_to_db`]                        | `SmCompositeCurve::WriteToDB`                         |
//!
//! Deviations:
//! - **Join breaks** (not upstream). [`CompositeCurve::make_composite_nurb_with_breaks`]
//!   also returns each segment's span in the joined curve (tangency-labs/solidcore#3139).
//! - **Round corners at a tip** (not upstream, #16003). Where the curves turn back by half a
//!   turn, upstream fills no corner on either side, and the offset on the side that opens
//!   there stays open. With [`OffsetCornerType::FilletCorner`] it gets its arc: the side is
//!   told by the way the two curves part ([`CompositeCurve::create_offsets_of_many_curves`]).
//!   The other corners have none there, as the two offsets' extensions are parallel.
//! - **Attributes.** A [`Curve`] carries no attribute list, so the offsetters pass each
//!   curve with its offset map attribute as an [`OffsetPiece`]. Copies and trims keep
//!   the attribute (upstream's `SM_AB_COPY` behaviour copies it with `MakeCopy`), and
//!   the B-spline approximation of a piece receives it (`RemoveAttribute` /
//!   `AddAttribute`). An attribute's originator (`m_pOriginator`, the positively
//!   oriented copy of the segment curve that was offset) is named by
//!   [`ObjectRef`] whose key is the curve's index in the array of original curves the
//!   offsets are classified against (upstream's pointer, which dangles once
//!   `CreateOffsetsOfManyCurves` returns).
//! - **Out-params.** The offsetters return their curves (and the approximation gaps,
//!   which upstream writes only when asked) as values; `SmContext` arguments are
//!   dropped. [`check_bow_ties`] and [`fix_bow_tie`] fill caller vectors because the
//!   caller ignores their statuses and uses what was found before a failure.
//!   `IntersectAndTrimOffsets` trims its input curves in place, as upstream (it takes
//!   them `&mut`). The raw offsets copy their base curve (upstream's `SmOffsetCurve`
//!   points at the base curve without owning it).
//! - **Curve caches.** Upstream keeps each curve's cache on the curve
//!   (`GetOrCreateObjectCache`) until the curve changes; `IntersectAndTrimOffsets`
//!   keeps each offset's cache across its offset pairs (dropped when the offset is
//!   trimmed, rebuilt when its handle changes) and each original curve's cache across
//!   the pieces it classifies, instead of building them per call. Performance only:
//!   the build is deterministic, so the solutions are the same.
//! - **Statuses ignored upstream.** `ReverseParameterization` of a reversed segment
//!   copy, the bow-tie check and repair, each `GlobalCurveIntersect` and
//!   `GlobalPropertyAnalysis` (a failed solve contributes no solutions: upstream would
//!   use those it found before failing), the in-place `Trim` of an overlapping
//!   offset end and the fallback corner constructions: the port ignores their errors
//!   too, except [`SolidError::Unported`], which is always propagated, and a trim's
//!   `GlobalCurveIntersect` that ran past
//!   [`MAX_SOLVE_BRANCHES`](crate::geom::global_solver::MAX_SOLVE_BRANCHES): its refusal
//!   ends [`CompositeCurve::intersect_and_trim_offsets`], since it gave no answer, which is
//!   not the same as finding none, and every later solve of such pieces runs as long
//!   (#13766). The segment
//!   statuses of `SmCompositeCurve::ReadFromDB` are ignored upstream, leaving a
//!   segment with a `NULL` curve that every later use dereferences; the port returns
//!   [`SolidError::InvalidInput`] for a segment without a curve (no curve stored, or a
//!   curve that fails to read). `SmCompositeCurve::WriteToDB` ignores its segments'
//!   statuses, leaving a short record; the port passes a segment's error on.
//! - **Undefined behaviour upstream.** These return [`SolidError::InvalidInput`]:
//!   `sm_CheckBowTies` without original curves (`crOrigCurves[0]`) or with fewer
//!   offsets than original curves (it reads `crOffsets[lNumOrig - 1]`; its caller
//!   ignores the status, so the port then goes on without bow-tie points);
//!   `CreateOffsetsOfManyCurves` with fewer directions than composites; a segment
//!   curve whose `Copy` fails (upstream offsets the `NULL` copy); an originator index
//!   outside the original curves; `MakeCompositeNurb` of a segment that is not an
//!   `SmBSplineCurve` (upstream joins a `NULL` curve); ASCII segment fields that cannot
//!   be read (upstream stores uninitialised values), a transition code outside
//!   `SmContinuityType`, and a segment count the remaining input cannot hold (upstream
//!   `calloc`s it, `SM_UNDEF_ULONG` segments when the count is unreadable).
//! - **`MakeCompositeNurb`** joins copies of the segments' B-spline data and writes
//!   the degree-raised B-spline segments back (upstream joins the segments in place,
//!   so a `const` method changes them); segments that are analytic curves derived from
//!   `SmBSplineCurve` (lines, ellipses, ...) join through a copy of their B-spline part
//!   and are left unchanged.
//! - `CreateOffsetsOfCurve`, `AddCurve`, `Dump`, `Draw` and the region
//!   constructor belong to other units or are unused.

use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::{Curve, CurveKind, CurvePropertyType};
use crate::curve::curve::p7::PropertyAnalysisOptions;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve_cache::CurveCache;
use crate::curve::offset_curve::OffsetCurve;
use crate::error::curve::CurveFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::attribute::{self, ObjectKey};
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::geom_utility::p1::line_line_closest_point;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{ran_past_branch_limit, SolutionRequested, SolverOperation};
use crate::geom::object::ObjectRef;
use crate::geom::solution_array::{ObjectKind, SolutionArray, SolutionObject, SolutionType};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{min2, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::topology::database_io::{DatabaseReader, DatabaseWriter, FileType, InputStream};
use crate::topology::geometry_write::write_curve_at;

use super::p1::{
    convert_to_bspline_curves_indexed, create_corner, curve_classify_cached, insert_sorted_breaks,
    trim_first_break, trim_last_break, CompositeCurve, CompositeCurveSegment, OffsetCornerType,
    OffsetMapAttribute, OrigCurveCaches,
};

const OP_SEG_READ: &str = "curve::composite_curve::p2::CompositeCurveSegment::read_from_db";
const OP_READ: &str = "curve::composite_curve::p2::CompositeCurve::read_from_db";
const OP_BOW: &str = "curve::composite_curve::p2::check_bow_ties";
const OP_OFFSETS: &str =
    "curve::composite_curve::p2::CompositeCurve::create_offsets_of_many_curves";
const OP_TRIM: &str = "curve::composite_curve::p2::CompositeCurve::intersect_and_trim_offsets";
const OP_NURB: &str = "curve::composite_curve::p2::CompositeCurve::make_composite_nurb";

/// `SM_UNDEF_ULONG`: the segment count of a composite made for reading.
const UNDEF_ULONG: u64 = 123_456_789;

// ---- SmCompositeCurveSegment ----------------------------------------------------------

/// `SmContinuityType` of a stored transition code.
fn continuity_from_code(code: u64) -> Option<ContinuityType> {
    use ContinuityType as C;
    Some(match code {
        0 => C::Undefined,
        1 => C::Discontinuous,
        2 => C::C0,
        3 => C::G1,
        4 => C::G1R,
        5 => C::G1G2,
        6 => C::G1G2G3,
        7 => C::C1,
        8 => C::C1G2,
        9 => C::C1G2G3,
        10 => C::C1C2,
        11 => C::C1C2G3,
        12 => C::C1C2C3,
        13 => C::CInfinity,
        _ => return None,
    })
}

impl CompositeCurveSegment {
    /// `SmCompositeCurveSegment(pParentCurve, bSameSense, dGapStart, dGapEnd)`: a
    /// segment of `curve` with transition `SM_CT_C0`, not owning its curve.
    #[must_use]
    pub const fn new(curve: Curve, same_sense: bool, gap_start: f64, gap_end: f64) -> Self {
        Self {
            transition: ContinuityType::C0,
            same_sense,
            curve,
            gap_start,
            gap_end,
            owns_curve: false,
        }
    }

    /// `SmCompositeCurveSegment::ReadFromDB`: a segment (transition, sense, gaps and
    /// its curve, read through [`Curve::read_from_db`]) owning its curve.
    ///
    /// # Errors
    ///
    /// Those of the binary reads and of the curve's reader;
    /// [`SolidError::InvalidInput`] for an ASCII field that cannot be read, a
    /// transition code outside `SmContinuityType` and a segment without a curve
    /// (upstream stores `NULL`).
    pub fn read_from_db(k: &Kernel, db: &mut DatabaseReader, version: u64) -> Result<Self> {
        let unreadable = || {
            SolidError::invalid_input(
                OP_SEG_READ,
                "unreadable segment field (upstream reads an uninitialised value)",
            )
        };

        // locals
        let transition_code: u64;
        let same_sense: i32;
        let mut gap_start = 0.0;
        let mut gap_end = 0.0;
        let has_curve: i32;

        let ascii = db.file_type() == FileType::Ascii;
        if ascii {
            let t = db.in_stream_mut().and_then(InputStream::extract_ulong);
            db.go_to_next_line();
            let s = db.in_stream_mut().and_then(InputStream::extract_int);
            db.go_to_next_line();
            if let Some(x) = db.in_stream_mut().and_then(InputStream::extract_double) {
                gap_start = x;
            }
            db.go_to_next_line();
            if let Some(x) = db.in_stream_mut().and_then(InputStream::extract_double) {
                gap_end = x;
            }
            db.go_to_next_line();
            let h = db.in_stream_mut().and_then(InputStream::extract_int);
            db.go_to_next_line();
            transition_code = t.ok_or_else(unreadable)?;
            same_sense = s.ok_or_else(unreadable)?;
            has_curve = h.ok_or_else(unreadable)?;
        } else {
            transition_code = db.read_ulong()?;
            same_sense = db.read_boolean()?;
            gap_start = db.read_double()?;
            gap_end = db.read_double()?;
            has_curve = db.read_boolean()?;
        }

        // contained curve
        if ascii {
            db.go_to_next_line();
        }
        if has_curve == 0 {
            return Err(SolidError::invalid_input(
                OP_SEG_READ,
                "segment without a curve (upstream stores NULL)",
            ));
        }
        let header = db.read_type(true)?;
        let parent_type = header.type_code.unwrap_or(0);
        let parent_dim = header.dim.unwrap_or(0);
        let curve = Curve::read_from_db(k, parent_type, db, parent_dim, version)?;

        // load object
        let transition = continuity_from_code(transition_code).ok_or_else(|| {
            SolidError::invalid_input(OP_SEG_READ, "transition code outside SmContinuityType")
        })?;
        Ok(Self {
            transition,
            same_sense: same_sense != 0,
            curve,
            gap_start,
            gap_end,
            owns_curve: true,
        })
    }

    /// `SmCompositeCurveSegment::WriteToDB`, the record
    /// [`CompositeCurveSegment::read_from_db`] reads: transition, sense, gaps, the
    /// has-curve flag (always set: a segment holds its curve), then the curve's type
    /// header and record, as a curve nested `depth` levels deep.
    ///
    /// # Errors
    ///
    /// Those of [`write_curve_at`] for the curve.
    pub fn write_to_db(&self, db: &mut DatabaseWriter, version: u64, depth: usize) -> Result<()> {
        let ascii = db.file_type() == FileType::Ascii;
        let transition = self.transition as u64;
        let same_sense = i32::from(self.same_sense);
        let has_curve: i32 = 1;
        if ascii {
            db.out_u64(transition);
            db.out_str(" SmCompositeCurveSegment Continuity Transition Type \n");
            db.out_i64(same_sense.into());
            db.out_str(" SmCompositeCurveSegment Same Sense \n");
            db.out_f64(self.gap_start);
            db.out_str(" SmCompositeCurveSegment Gap Start \n");
            db.out_f64(self.gap_end);
            db.out_str(" SmCompositeCurveSegment Gap End \n");
            db.out_i64(has_curve.into());
            db.out_str(" SmCompositeCurveSegment bHasCurve \n");
        } else {
            db.write_long(transition as i64);
            db.write_boolean(same_sense);
            db.write_double(self.gap_start);
            db.write_double(self.gap_end);
            db.write_boolean(has_curve);
        }

        // has curve
        if ascii {
            db.out_str(" SmCompositeCurve->CurveBeingConverted \n");
        }
        db.write_type(self.curve.type_code(), Some(self.curve.dim()));
        write_curve_at(&self.curve, db, version, depth + 1)
    }
}

impl OffsetMapAttribute {
    /// `MakeCopy`: an equal attribute (the copy constructor).
    #[must_use]
    pub const fn make_copy(&self) -> Self {
        *self
    }
}

// ---- solution handles -----------------------------------------------------------------

/// The handle of a curve named by the offsetters' solutions: its index among the
/// curves of the call, whether it is the cache's analytic replacement, and its
/// natural interval at the time of the call.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PieceHandle(usize, bool, Extent1d);

impl SolutionObject for PieceHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.2)
    }
}

/// The cache of offset `index` from `caches` when it was built for `handle` (a
/// cache names its handle in its solutions), else `None` (a stale one is dropped).
fn take_cache(
    caches: &mut [Option<(PieceHandle, CurveCache<PieceHandle>)>],
    index: usize,
    handle: Option<PieceHandle>,
) -> Option<CurveCache<PieceHandle>> {
    let slot = 2 * index + handle.map_or(0, |h| usize::from(h.1));
    let (built_for, cache) = caches.get_mut(slot)?.take()?;
    (Some(built_for) == handle).then_some(cache)
}

/// Puts the cache of offset `index`, built for `handle`, back into `caches`.
fn put_cache(
    caches: &mut [Option<(PieceHandle, CurveCache<PieceHandle>)>],
    index: usize,
    handle: Option<PieceHandle>,
    cache: Option<CurveCache<PieceHandle>>,
) {
    if let (Some(h), Some(c)) = (handle, cache) {
        let slot = 2 * index + usize::from(h.1);
        if let Some(s) = caches.get_mut(slot) {
            *s = Some((h, c));
        }
    }
}

// ---- bow ties -------------------------------------------------------------------------

/// The distance of the closest point of `orig` to `point` (`GlobalPointSolve`
/// minimising over the natural interval within `tol`, best solution), if any.
fn closest_distance(
    k: &Kernel,
    orig: &Curve,
    index: usize,
    point: Point3,
    tol: f64,
) -> Result<Option<f64>> {
    let oi = orig.natural_interval();
    let opts = GlobalPointSolveOptions {
        handle: Some(PieceHandle(index, false, oi)),
        analytic_handle: Some(PieceHandle(index, true, oi)),
        ..GlobalPointSolveOptions::default()
    };
    let sols = orig.global_point_solve(
        k,
        &oi,
        SolverOperation::Minimize,
        point,
        tol,
        SolutionRequested::Single,
        &opts,
    )?;
    Ok(sols.get(0).map(|s| s.start.solution_value))
}

/// `sm_CheckBowTies`: when the original curves (taken as one chain) do not close
/// within `xsect_tol_3d`, adds to `points` the chain's start point if the start of
/// the first offset lies closer than `offset_distance * (1 - SM_EFF_ZERO)` to any
/// original curve, and likewise its end point for the end of offset
/// `orig_curves.len() - 1`. Such an offset end lies in the "forbidden zone", where an
/// intersection of the offsets is missed; [`fix_bow_tie`] adds the breaks for it.
/// `points` is cleared first; what was found before an error is kept.
///
/// # Errors
///
/// Those of the point solves; [`SolidError::InvalidInput`] without original curves
/// or with fewer offsets than original curves (upstream reads past the arrays);
/// [`SolidError::Unported`] from the end point evaluations (their other failures are
/// ignored, as upstream).
pub fn check_bow_ties(
    k: &Kernel,
    offsets: &[&Curve],
    offset_distance: f64,
    xsect_tol_3d: f64,
    orig_curves: &[&Curve],
    points: &mut Vec<Point3>,
) -> Result<()> {
    points.clear();

    let num_orig = orig_curves.len();

    // composite curve start and end points
    let (Some(start_curve), Some(end_curve)) = (orig_curves.first(), orig_curves.last()) else {
        return Err(SolidError::invalid_input(
            OP_BOW,
            "no original curves (upstream reads crOrigCurves[0])",
        ));
    };
    let start_ivl = start_curve.natural_interval();
    let end_ivl = end_curve.natural_interval();
    let start_pt = ignored(start_curve.evaluate_point(k, start_ivl.min()))?.unwrap_or(Vec3::UNDEF);
    let end_pt = ignored(end_curve.evaluate_point(k, end_ivl.max()))?.unwrap_or(Vec3::UNDEF);

    // no work - composite curve is closed
    if start_pt.distance(end_pt) < xsect_tol_3d {
        return Ok(());
    }

    // Tolerance for checking too close: see discussion in sm_CurveClassify().
    let cutoff = offset_distance * (1.0 - EFF_ZERO);

    // Check start point.
    let first = offsets.first().ok_or_else(|| {
        SolidError::invalid_input(OP_BOW, "no offsets (upstream reads crOffsets[0])")
    })?;
    let start_offset_pt =
        ignored(first.evaluate_point(k, first.natural_interval().min()))?.unwrap_or(Vec3::UNDEF);

    // for every original curve - check for curves closer than the cutoff to the point
    for (ii, orig) in orig_curves.iter().enumerate() {
        if let Some(d) = closest_distance(k, orig, ii, start_offset_pt, xsect_tol_3d)? {
            if d < cutoff {
                points.push(start_pt);
                break;
            }
        }
    }

    // Now check end point.
    let last = num_orig
        .checked_sub(1)
        .and_then(|i| offsets.get(i))
        .ok_or_else(|| {
            SolidError::invalid_input(
                OP_BOW,
                "fewer offsets than original curves (upstream reads past crOffsets)",
            )
        })?;
    let end_offset_pt =
        ignored(last.evaluate_point(k, last.natural_interval().max()))?.unwrap_or(Vec3::UNDEF);

    for (ii, orig) in orig_curves.iter().enumerate() {
        if let Some(d) = closest_distance(k, orig, ii, end_offset_pt, xsect_tol_3d)? {
            if d < cutoff {
                points.push(end_pt);
                break;
            }
        }
    }
    Ok(())
}

/// `sm_FixBowTie`: inserts into the sorted `breaks` (with
/// [`insert_sorted_breaks`]) every parameter of `offset_curve` at distance
/// `offset_distance` from one of `points` (`GlobalPropertyAnalysis` of
/// `SM_CP_DISTANCE_TO_POINT` within `SM_EFF_ZERO`, status ignored).
///
/// # Errors
///
/// [`SolidError::Unported`] from the property analyses.
pub fn fix_bow_tie(
    k: &Kernel,
    offset_curve: &Curve,
    points: &[Point3],
    offset_distance: f64,
    breaks: &mut Vec<f64>,
) -> Result<()> {
    // no work - no test points
    if points.is_empty() {
        return Ok(());
    }

    let ivl = offset_curve.natural_interval();

    // for every test point - find curve locations a fixed distance to the point
    for p in points {
        let vectors = [*p];
        let opts = PropertyAnalysisOptions {
            property_value: Some(offset_distance),
            opt_vectors: &vectors,
            want_comb: false,
            handle: Some(PieceHandle(0, false, ivl)),
        };
        let sols = ignored(offset_curve.global_property_analysis(
            k,
            &ivl,
            CurvePropertyType::DistanceToPoint,
            EFF_ZERO,
            &opts,
        ))?
        .map_or_else(SolutionArray::new, |a| a.solutions);

        // for every solution
        for jj in 0..sols.len() {
            if let Some(s) = sols.get(jj) {
                insert_sorted_breaks(breaks, s.start.parameters[0]);
            }
        }
    }
    Ok(())
}

// ---- offsetting -----------------------------------------------------------------------

/// A curve of the offsetters with its offset map attribute (`SM_AI_OFFSETMAP`), if
/// any.
#[derive(Debug, Clone)]
pub struct OffsetPiece {
    /// The curve.
    pub curve: Curve,
    /// Its `SmOffsetMapAttribute`.
    pub attribute: Option<OffsetMapAttribute>,
}

impl OffsetPiece {
    /// The piece copied ([`Curve::copy`], the attribute through
    /// [`OffsetMapAttribute::make_copy`]).
    fn copy(&self, k: &Kernel) -> Result<Self> {
        Ok(Self {
            curve: self.curve.copy(k)?,
            attribute: self.attribute.as_ref().map(OffsetMapAttribute::make_copy),
        })
    }
}

/// The side to offset to, seen from the positive side of the offset plane
/// (`SmOffsetDirectionType`); the discriminant is the upstream value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OffsetDirection {
    /// `SM_OD_RIGHT_HAND_SIDE`.
    RightHandSide = 0,
    /// `SM_OD_LEFT_HAND_SIDE`.
    LeftHandSide = 1,
    /// `SM_OD_BOTH_SIDES`.
    BothSides = 2,
    /// `SM_OD_UNKNOWN`.
    Unknown = 3,
}

/// The settings of [`CompositeCurve::create_offsets_of_many_curves`] and
/// [`CompositeCurve::create_trimmed_offsets`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffsetParams {
    /// `dXSectTol3d`: offset end gaps at least this wide are filled with corner
    /// curves; the intersection, classification and short-piece tolerance.
    pub xsect_tol_3d: f64,
    /// `dApproxTol3d`: tolerance of the B-spline approximations of the offsets.
    pub approx_tol_3d: f64,
    /// `crOffsetPlaneNormal`: with the curve direction, defines right and left.
    pub plane_normal: Vec3,
    /// `eOffsetCornerType`: how corner gaps are filled.
    pub corner: OffsetCornerType,
    /// `bTrimResults`: intersect the raw offsets and trim them back (and drop
    /// degenerate raw offsets).
    pub trim_results: bool,
    /// `dOffsetDistance`: a negative distance swaps right and left.
    pub offset_distance: f64,
    /// `bOptMatchParameterization` of the approximations (upstream default `FALSE`).
    pub match_parameterization: bool,
}

/// Result of [`CompositeCurve::create_offsets_of_many_curves`].
#[derive(Debug, Clone)]
pub struct TrimmedOffsets {
    /// `rTrimmedOffsets`: the B-spline approximations (`SmBSplineCurve` or an analytic
    /// curve derived from it) with the attributes of the curves they approximate.
    pub offsets: Vec<OffsetPiece>,
    /// `pOptMaxGaps3d`: the approximation error of each.
    pub max_gaps: Vec<f64>,
}

/// The offset map attribute of a corner of composite `comp` between its original
/// curves `curve` and `other`.
fn corner_attribute(comp: usize, curve: usize, other: usize) -> OffsetMapAttribute {
    OffsetMapAttribute::new(
        attribute::ids::OFFSETMAP,
        true,
        false,
        comp as u64,
        curve as u64,
        other as u64,
        None,
        0.0,
    )
}

/// The ends of the original curves meeting at a corner of composite `comp`.
struct CornerSite<'a> {
    prev: &'a Curve,
    prev_ivl: Extent1d,
    this: &'a Curve,
    this_ivl: Extent1d,
    /// The previous curve's end (the centre of fillet corners).
    corner: Point3,
    /// The previous curve's tangent there.
    ahead: Vec3,
    comp: usize,
    this_idx: usize,
    prev_idx: usize,
}

/// The corner fill of one side (`signed_distance`) of a corner: when the offsets'
/// ends are at least `xsect_tol_3d` apart, the corner curves of `sm_CreateCorner`
/// that are not degenerate (shorter than the tolerance), or when all are, a polyline
/// through the extensions' meeting point (a line between the ends when the
/// extensions do not meet), appended to `offsets`.
fn add_corner(
    k: &Kernel,
    site: &CornerSite<'_>,
    p: &OffsetParams,
    distance: f64,
    signed_distance: f64,
    offsets: &mut Vec<OffsetPiece>,
) -> Result<()> {
    let tol = p.xsect_tol_3d;

    // build offset curves again, just in case, because degenerate offset curves were not saved
    let prev_off = Curve::from(OffsetCurve::new(
        3,
        site.prev.clone(),
        site.prev_ivl,
        p.plane_normal,
        signed_distance,
        false,
    )?);
    let curr_off = Curve::from(OffsetCurve::new(
        3,
        site.this.clone(),
        site.this_ivl,
        p.plane_normal,
        signed_distance,
        false,
    )?);

    // get offset curveEnd positions and tangents
    let pv1 = prev_off.evaluate(k, site.prev_ivl.max(), 1, true, true)?;
    let pv2 = curr_off.evaluate(k, site.this_ivl.min(), 1, true, true)?;
    let p1 = pv1.first().copied().unwrap_or(Vec3::UNDEF);
    let v1 = pv1.get(1).copied().unwrap_or(Vec3::UNDEF);
    let p2 = pv2.first().copied().unwrap_or(Vec3::UNDEF);
    let v2 = pv2.get(1).copied().unwrap_or(Vec3::UNDEF);

    // when the distance between end points is less than tolerance
    if p1.distance(p2) < tol {
        return Ok(());
    }

    // SolidCraft change (#16003): an arc offset past its centre runs the other way, or nowhere;
    // a round corner goes on the way the curve itself runs
    let v1 = if p.corner == OffsetCornerType::FilletCorner && v1.dot(site.ahead) <= 0.0 {
        site.ahead
    } else {
        v1
    };

    // build a corner curve(s) to fill in the corner gap
    let cc = create_corner(k, site.corner, p1, v1, p2, v2, p.corner, distance, tol)?;
    let degenerate = |c: &Option<Curve>| -> Result<bool> {
        match c {
            None => Ok(true),
            Some(c) => Ok(c.approximate_length(k, &c.natural_interval(), 3, false)?.0 < tol),
        }
    };
    let c1_degenerate = degenerate(&cc.curve1)?;
    let c2_degenerate = degenerate(&cc.curve2)?;
    let c3_degenerate = degenerate(&cc.curve3)?;

    // If no usable results, try to connect points with a simple curve [B632]
    if c1_degenerate && c2_degenerate && c3_degenerate {
        // find linear extension xsect point - handle zero length tangents
        let mut params = None;
        if v1.length_squared() > EFF_ZERO_SQ && v2.length_squared() > EFF_ZERO_SQ {
            params = ignored(line_line_closest_point(p1, v1, p2, v2))?;
        }

        let bsc = if let Some((t1, t2)) = params {
            let end1 = p1 + t1 * v1;
            let end2 = p2 + t2 * v2;
            let x_pnt = (end1 + end2) / 2.0;
            let cps = [p1, x_pnt, p2];
            let kms = [2, 1, 2];
            let kns = [0.0, 0.5, 1.0];
            ignored(BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &cps,
                form: BSplineCurveForm::PolylineForm,
                knot_multiplicities: &kms,
                knots: &kns,
                knot_type: KnotType::UniformKnots,
                weights: None,
                trim: None,
            }))?
        } else {
            ignored(BSplineCurve::create_line_segment(3, p1, p2))?
        };

        if let Some(b) = bsc {
            // remember the parent curve in an attribute and add the curve to the offsets
            offsets.push(OffsetPiece {
                curve: Curve::from(b),
                attribute: Some(corner_attribute(site.comp, site.this_idx, site.prev_idx)),
            });
        }
    }

    // If pCorner1 is good, use it
    if let (false, Some(c)) = (c1_degenerate, cc.curve1) {
        offsets.push(OffsetPiece {
            curve: c,
            attribute: Some(corner_attribute(site.comp, site.prev_idx, site.this_idx)),
        });
    }

    // when given pCorner2
    if let (false, Some(c)) = (c2_degenerate, cc.curve2) {
        offsets.push(OffsetPiece {
            curve: c,
            attribute: Some(corner_attribute(site.comp, site.this_idx, site.prev_idx)),
        });
    }

    // when given pCorner3
    if let (false, Some(c)) = (c3_degenerate, cc.curve3) {
        offsets.push(OffsetPiece {
            curve: c,
            attribute: Some(corner_attribute(site.comp, site.this_idx, site.prev_idx)),
        });
    }
    Ok(())
}

/// Witness an out-of-range point of a non-rational clamped B-spline before
/// the composite offset algorithm uses its distances. A large control point
/// alone is not sufficient: a spline can stay inside its control hull. The
/// existing point-error certificate bounds a sampled point, and the clamped
/// endpoints are exact. An inconclusive check leaves the old path alone.
fn offset_curve_has_outside_point(curve: &Curve) -> bool {
    use crate::limits::MAX_COORDINATE_MAGNITUDE as LIMIT;
    use crate::nurbs::math::{CPoint, NOW, NOZ};
    use crate::nurbs::nurbs_crv::crv_point_error;

    let CurveKind::BSpline(spline) = curve.kind() else {
        return false;
    };
    let Some(nurb) = spline.gw_nurb() else {
        return false;
    };
    let coords = |p: &CPoint| [p.x, p.y, if p.z == NOZ { 0.0 } else { p.z }];
    let outside = |p: &CPoint| {
        coords(p)
            .into_iter()
            .any(|x| x.is_finite() && x.abs() > LIMIT)
    };
    if !nurb.cpts().iter().any(outside)
        || !nurb
            .cpts()
            .iter()
            .all(|p| p.w == NOW && coords(p).into_iter().all(f64::is_finite))
        || nurb.counts_are_valid().is_err()
    {
        return false;
    }
    // This certificate also checks that the knot vector is continuous,
    // finite, non-decreasing and clamped at both ends.
    let Some(error) = crv_point_error(nurb) else {
        return false;
    };
    if nurb.cpts().first().is_some_and(outside) || nurb.cpts().last().is_some_and(outside) {
        return true;
    }
    let (lo, hi) = nurb.param_bounds();
    let mid = 0.5 * lo + 0.5 * hi;
    if !(lo < mid && mid < hi) {
        return false;
    }
    let Ok(point) = spline.evaluate_point(mid) else {
        return false;
    };
    [point.x, point.y, point.z]
        .into_iter()
        .any(|x| x.is_finite() && crate::geom::certified::next_down(x.abs() - error) > LIMIT)
}

/// The unit tangent and the signed curvature about `normal` (counterclockwise over 0) of `curve`
/// where it ends, or starts, run along `sense`.
fn run_at_end(
    k: &Kernel,
    normal: Vec3,
    curve: &Curve,
    sense: bool,
    ends: bool,
) -> Result<(Vec3, f64)> {
    let ivl = curve.natural_interval();
    let t = if sense == ends { ivl.max() } else { ivl.min() };
    let v = curve.evaluate(k, t, 2, true, true)?;
    let (d, dd) = (
        v.get(1).copied().unwrap_or(Vec3::UNDEF),
        v.get(2).copied().unwrap_or(Vec3::UNDEF),
    );
    // run against its parameter its tangent turns round, its second derivative stays
    let d = if sense { d } else { -d };
    let speed = d.length();
    let bend = normal.dot(d.cross(dd)) / (speed * speed * speed);
    Ok((d.unitize()?, bend))
}

/// The point where `segment` ends, or starts, as its composite runs it.
fn segment_end(k: &Kernel, segment: &CompositeCurveSegment, ends: bool) -> Result<Point3> {
    let ivl = segment.curve.natural_interval();
    let t = if segment.same_sense == ends {
        ivl.max()
    } else {
        ivl.min()
    };
    segment.curve.evaluate_point(k, t)
}

/// About how long `curve` is.
fn rough_length(k: &Kernel, curve: &Curve) -> Result<f64> {
    Ok(curve
        .approximate_length(k, &curve.natural_interval(), 3, false)?
        .0)
}

/// How far a curve that bends by `bend` leaves its tangent over `length`.
fn leaves_tangent(bend: f64, length: f64) -> f64 {
    0.5 * bend.abs() * length * length
}

/// (not upstream, #16003) The turn at a tip, where a curve `after` runs back beside the curve
/// `before` it within the angle a corner counts from: pi or -pi, which the tangents' angle tells
/// by rounding only. Seen from the tip, `after` lies to the left of `before` by
/// `lean u + parting u^2 / 2` at the distance `u`, with `lean` the angle between the two and
/// `parting` the sum of their bends. Where that is over 0 on average the gap between them lies to
/// the right of the way they are run, the tip turns to the right, and an offset to the left opens
/// there. `None` where the two part by no more than `tol` on average over the length `shorter` of
/// the shorter one (a line run back over itself, or curves that bend alike and part later):
/// neither side is told.
pub(crate) fn tip_turn(lean: f64, parting: f64, shorter: f64, tol: f64) -> Option<f64> {
    let left = shorter * (0.5 * lean + parting * shorter / 6.0);
    if left.is_nan() || left.abs() <= tol {
        return None;
    }
    Some(if left > 0.0 { -PI } else { PI })
}

/// (not upstream, #16003) The turn about `normal` from curve `before` to `after`, each with the
/// sense it is run along, at the corner where one runs into the other: in (-pi, pi), and at a tip
/// as [`tip_turn`] tells it.
fn corner_turn(
    k: &Kernel,
    normal: Vec3,
    (before, before_sense): (&Curve, bool),
    (after, after_sense): (&Curve, bool),
    tol: f64,
) -> Result<Option<f64>> {
    let normal = normal.unitize()?;
    let (d1, bend1) = run_at_end(k, normal, before, before_sense, true)?;
    let (d2, bend2) = run_at_end(k, normal, after, after_sense, false)?;
    let angle = normal.ccw_angle_between(d1, d2)?;
    if angle.abs() < PI - EFF_ZERO_SQRT {
        return Ok(Some(angle));
    }
    let shorter = min2(rough_length(k, before)?, rough_length(k, after)?);
    // (the angle's distance from half a turn, from its sine)
    let lean = -normal.dot(d1.cross(d2));
    Ok(tip_turn(lean, bend1 + bend2, shorter, tol))
}

/// The raw offset of `base` over `ivl` at `signed_distance` with its attribute, or
/// `None` when it is degenerate and degenerate offsets are discarded.
#[allow(clippy::too_many_arguments)]
fn raw_offset(
    k: &Kernel,
    base: &Curve,
    ivl: Extent1d,
    p: &OffsetParams,
    signed_distance: f64,
    left: bool,
    comp: usize,
    seg: usize,
    originator: ObjectRef,
) -> Result<Option<OffsetPiece>> {
    let off = Curve::from(OffsetCurve::new(
        3,
        base.clone(),
        ivl,
        p.plane_normal,
        signed_distance,
        false,
    )?);

    // discard degenerate offsets
    if off.is_degenerate(k, EFF_ZERO, None)? && p.trim_results {
        return Ok(None);
    }

    // tag the offset curve with a OffsetMapAttribute so that the offset remembers its parent curve.
    Ok(Some(OffsetPiece {
        curve: off,
        attribute: Some(OffsetMapAttribute::new(
            attribute::ids::OFFSETMAP,
            false,
            left,
            comp as u64,
            seg as u64,
            0,
            Some(originator),
            0.0,
        )),
    }))
}

impl CompositeCurve {
    /// `SmCompositeCurve::ReadFromDB`: a composite of dimension `dim` with the stored
    /// segment count, closed flag and segments ([`CompositeCurveSegment::read_from_db`]).
    ///
    /// # Errors
    ///
    /// Those of the binary reads; [`SolidError::InvalidInput`] for a segment count the
    /// remaining input cannot hold (`SM_UNDEF_ULONG` when unreadable) and a segment
    /// that fails to read (upstream leaves a `NULL` segment curve);
    /// [`SolidError::Unported`] from the segment curves' readers.
    pub fn read_from_db(
        k: &Kernel,
        db: &mut DatabaseReader,
        dim: u64,
        version: u64,
    ) -> Result<Self> {
        // init output object
        let mut num_segments = UNDEF_ULONG;
        let mut closed = 0;

        let ascii = db.file_type() == FileType::Ascii;
        if ascii {
            if let Some(n) = db.in_stream_mut().and_then(InputStream::extract_ulong) {
                num_segments = n;
            }
            db.go_to_next_line();
            if let Some(c) = db.in_stream_mut().and_then(InputStream::extract_int) {
                closed = c;
            }
            db.go_to_next_line();
        } else {
            num_segments = db.read_ulong()?;
            closed = db.read_boolean()?;
        }

        // Bound the segment count (a segment takes at least 32 binary bytes, or one
        // ASCII character per field). Upstream preallocates the array; we grow it as
        // segments are read, since a segment is far larger in memory than on disk.
        let n = usize::try_from(num_segments).map_err(|_| {
            SolidError::invalid_input(OP_READ, "segment count exceeds the remaining input")
        })?;
        db.ensure_available(n, if ascii { 3 } else { 32 }, OP_READ)?;
        let mut segments = Vec::new();

        // for every CompositeCurveSegment
        for _ in 0..n {
            match CompositeCurveSegment::read_from_db(k, db, version) {
                Ok(s) => segments.push(s),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => {
                    return Err(SolidError::invalid_input(
                        OP_READ,
                        "segment failed to read (upstream leaves a NULL segment curve)",
                    ))
                }
            }
        }

        Ok(Self {
            dim,
            segments,
            closed: closed != 0,
        })
    }

    /// `SmCompositeCurve::WriteToDB`, the record [`CompositeCurve::read_from_db`]
    /// reads: the segment count and the closed flag, then every segment
    /// ([`CompositeCurveSegment::write_to_db`]), as a curve nested `depth` levels deep.
    ///
    /// # Errors
    ///
    /// Those of the segments' writers (upstream ignores them; see the module docs).
    pub fn write_to_db(&self, db: &mut DatabaseWriter, version: u64, depth: usize) -> Result<()> {
        let num_segments = self.segments.len() as u64;
        let closed = i32::from(self.closed);
        if db.file_type() == FileType::Ascii {
            db.out_u64(num_segments);
            db.out_str(" SmCompositeCurve Segment Count \n");
            db.out_i64(closed.into());
            db.out_str(" SmCompositeCurve Closed Flag \n");
        } else {
            db.write_long(num_segments as i64);
            db.write_boolean(closed);
        }

        // for every CompositeCurveSegment
        for s in &self.segments {
            s.write_to_db(db, version, depth)?;
        }

        // all done
        Ok(())
    }

    /// `MakeCompositeNurb`: one B-spline joining the segments in order with their
    /// senses ([`BSplineCurve::create_by_joining`]); B-spline segments are brought to
    /// the common degree and dimension in place, as upstream (see the module docs).
    ///
    /// # Errors
    ///
    /// Those of the join; [`SolidError::InvalidInput`] for a segment that is not an
    /// `SmBSplineCurve` (upstream joins a `NULL` curve).
    pub fn make_composite_nurb(&mut self) -> Result<BSplineCurve> {
        self.composite_nurb(false).map(|(joined, _)| joined)
    }

    /// [`CompositeCurve::make_composite_nurb`], also returning where each segment lies
    /// in the joined curve ([`BSplineCurve::create_by_joining_with_breaks`]: segment `i`
    /// spans `[breaks[i], breaks[i + 1]]`, each value one of the curve's knots).
    ///
    /// # Errors
    ///
    /// Those of [`CompositeCurve::make_composite_nurb`].
    pub fn make_composite_nurb_with_breaks(&mut self) -> Result<(BSplineCurve, Vec<f64>)> {
        self.composite_nurb(true)
    }

    /// `MakeCompositeNurb`, with the join's breaks when asked (empty otherwise).
    fn composite_nurb(&mut self, with_breaks: bool) -> Result<(BSplineCurve, Vec<f64>)> {
        // get arrays of composite curve segments and their senses
        let mut bsplines = Vec::with_capacity(self.segments.len());
        let mut senses = Vec::with_capacity(self.segments.len());
        for s in &self.segments {
            let b = match s.curve.kind() {
                CurveKind::BSpline(b) => b.copy(),
                CurveKind::Line(l) => l.base_with_nurb()?.into_owned(),
                CurveKind::Ellipse(e) => e.base().copy(),
                CurveKind::Hyperbola(h) => h.base().copy(),
                CurveKind::Parabola(p) => p.base().copy(),
                _ => {
                    return Err(SolidError::invalid_input(
                        OP_NURB,
                        "segment is not an SmBSplineCurve (upstream joins NULL)",
                    ))
                }
            };
            bsplines.push(b);
            senses.push(s.same_sense);
        }

        // create the joined curve
        let (joined, breaks) = if with_breaks {
            BSplineCurve::create_by_joining_with_breaks(&mut bsplines, Some(&senses))?
        } else {
            (
                BSplineCurve::create_by_joining(&mut bsplines, Some(&senses))?,
                Vec::new(),
            )
        };

        // the join raised the B-spline segments in place
        for (s, b) in self.segments.iter_mut().zip(bsplines) {
            if let CurveKind::BSpline(x) = s.curve.kind_mut() {
                *x = b;
            }
        }
        Ok((joined, breaks))
    }

    /// `CreateTrimmedOffsets`: [`Self::create_offsets_of_many_curves`] of this curve
    /// alone, to `direction` (a negative distance is made positive with right and
    /// left swapped; [`OffsetDirection::Unknown`] offsets to both sides).
    ///
    /// # Errors
    ///
    /// Those of [`Self::create_offsets_of_many_curves`].
    pub fn create_trimmed_offsets(
        &self,
        k: &Kernel,
        direction: OffsetDirection,
        params: &OffsetParams,
    ) -> Result<Vec<OffsetPiece>> {
        let mut p = *params;
        let mut direction = direction;

        // Offset distance must be positive.
        if p.offset_distance < 0.0 {
            p.offset_distance = -p.offset_distance;
            if direction == OffsetDirection::LeftHandSide {
                direction = OffsetDirection::RightHandSide;
            } else if direction == OffsetDirection::RightHandSide {
                direction = OffsetDirection::LeftHandSide;
            }
        }

        let side = match direction {
            OffsetDirection::LeftHandSide => 1,
            OffsetDirection::RightHandSide => 2,
            OffsetDirection::BothSides | OffsetDirection::Unknown => 3,
        };

        // pass the call along
        Ok(Self::create_offsets_of_many_curves(k, &[self], &[side], &p)?.offsets)
    }

    /// (not upstream, #16003) Whether this profile is closed and its offset to `side` opens no corner,
    /// so that no corner rule has a gap to fill, and closes one where a curve ends that is not
    /// straight: that corner moves along a curve as the offset grows. A curve is straight that
    /// leaves its tangent by no more than `tol` over its length, and a tip is told as
    /// [`corner_turn`] tells it.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and angles at the corners.
    pub(crate) fn closes_curved_corners_only(
        &self,
        k: &Kernel,
        normal: Vec3,
        side: OffsetDirection,
        tol: f64,
    ) -> Result<bool> {
        let toward = match side {
            OffsetDirection::LeftHandSide => 1.0,
            OffsetDirection::RightHandSide => -1.0,
            OffsetDirection::BothSides | OffsetDirection::Unknown => return Ok(false),
        };
        let (Some(first), Some(end)) = (self.segments.first(), self.segments.last()) else {
            return Ok(false);
        };
        let start = segment_end(k, first, false)?;
        if !self.closed && start.distance(segment_end(k, end, true)?) > tol {
            return Ok(false);
        }
        let mut curved = false;
        let mut last = Some(end);
        for segment in &self.segments {
            let Some(before) = last.replace(segment) else {
                return Ok(false);
            };
            let before = (&before.curve, before.same_sense);
            let after = (&segment.curve, segment.same_sense);
            k.check_cancelled(OP_OFFSETS)?;
            // (a corner that cannot be read is not known to close)
            let turn = match corner_turn(k, normal, before, after, tol) {
                Ok(Some(turn)) => turn,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(None) | Err(_) => return Ok(false),
            };
            if toward * turn < -EFF_ZERO_SQRT {
                return Ok(false);
            }
            if toward * turn > EFF_ZERO_SQRT {
                for ((curve, sense), ends) in [(before, true), (after, false)] {
                    let (_, bend) = run_at_end(k, normal, curve, sense, ends)?;
                    curved |= leaves_tangent(bend, rough_length(k, curve)?) > tol;
                }
            }
        }
        Ok(curved)
    }

    /// `CreateOffsetsOfManyCurves`: the simultaneous offset of `curves` at
    /// `params.offset_distance`, curve `i` to side `directions[i]` (`1` left, `2`
    /// right, `3` both; a negative distance swaps left and right).
    ///
    /// Each segment curve is copied with a positive orientation and offset
    /// ([`OffsetCurve`] in the plane with normal `params.plane_normal`); with
    /// `trim_results`, degenerate raw offsets are dropped. A composite is closed when
    /// it says so or its ends meet within `SM_EFF_ZERO` (scaled). At every corner
    /// (and between the last and first curves of a closed composite) turning by more
    /// than `SM_EFF_ZERO_SQRT` and less than `pi - SM_EFF_ZERO_SQRT` towards the offset
    /// side, the gap between the offsets' ends is filled with corner curves
    /// (`sm_CreateCorner`); with round corners also at a tip that opens on the offset side
    /// (not upstream, #16003). With `trim_results` the offsets are intersected, split and
    /// classified ([`Self::intersect_and_trim_offsets`]). Every curve is finally
    /// approximated by a B-spline within `approx_tol_3d` (failed approximations are
    /// dropped). Each output carries the offset map attribute of what it came from.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a direction other than `1`, `2`, `3` and when no offset is made;
    /// [`SolidError::InvalidInput`] for fewer directions than curves; those of the
    /// segment copies, the end evaluations and angles, the corner construction and
    /// [`Self::intersect_and_trim_offsets`]; [`SolidError::Unported`] from unported
    /// callees.
    #[allow(clippy::too_many_lines)]
    pub fn create_offsets_of_many_curves(
        k: &Kernel,
        curves: &[&Self],
        directions: &[u64],
        params: &OffsetParams,
    ) -> Result<TrimmedOffsets> {
        let mut p = *params;

        // SolidCraft change (tangency-labs/smlib 54148db): corners that keep the curves'
        // curvature are made by CreateTaperExtrude only so far; here they would get no
        // corner curves at all.
        if p.corner == OffsetCornerType::CurveExtension {
            return Err(SolidError::invalid_input(
                OP_OFFSETS,
                "SM_OC_CURVE_EXTENSION is for CreateTaperExtrude only",
            ));
        }

        // Offset distance must be positive.
        let mut flip = false;
        if p.offset_distance < 0.0 {
            p.offset_distance = -p.offset_distance;
            flip = true;
        }
        let distance = p.offset_distance;

        // locals
        let mut total_orig: Vec<Curve> = Vec::new();
        let mut offsets: Vec<OffsetPiece> = Vec::new();
        let mut closed_curves: Vec<bool> = Vec::with_capacity(curves.len());

        for (ii, comp) in curves.iter().enumerate() {
            let mut orig: Vec<Curve> = Vec::with_capacity(comp.segments.len());
            let mut closed = false;
            let base_index = total_orig.len();

            // eOffsetDirection: Don't forget negative offset distances remembered in bFlip value.
            let dir = *directions.get(ii).ok_or_else(|| {
                SolidError::invalid_input(OP_OFFSETS, "fewer directions than curves")
            })?;
            let side = match dir {
                1 if flip => OffsetDirection::RightHandSide,
                1 => OffsetDirection::LeftHandSide,
                2 if flip => OffsetDirection::LeftHandSide,
                2 => OffsetDirection::RightHandSide,
                3 => OffsetDirection::BothSides,
                _ => {
                    return Err(SolidError::curve(
                        OP_OFFSETS,
                        CurveFailure::OffsetDirectionUnknown { direction: dir },
                    ))
                }
            };
            let right = matches!(
                side,
                OffsetDirection::RightHandSide | OffsetDirection::BothSides
            );
            let left = matches!(
                side,
                OffsetDirection::LeftHandSide | OffsetDirection::BothSides
            );

            // for every segment of this Comp Curve.
            let n = comp.segments.len();
            let mut start_pt = Vec3::UNDEF;
            for (jj, seg) in comp.segments.iter().enumerate() {
                // Refuse a demonstrably out-of-range input point before offsetting.
                // Do not impose a coordinate limit on internal NURB storage.
                if offset_curve_has_outside_point(&seg.curve) {
                    return Err(SolidError::curve(
                        OP_OFFSETS,
                        CurveFailure::OffsetCurveOutsideModel,
                    ));
                }
                // copy of segment base curve with a positive parameter direction
                // (upstream ignores the copy's status and uses the NULL copy)
                let mut parent_copy = seg.curve.copy(k)?;
                let mut ivl = parent_copy.natural_interval();
                if !seg.same_sense {
                    if let Some(new_ivl) = ignored(parent_copy.reverse_parameterization(k, &ivl))? {
                        ivl = new_ivl;
                    }
                }

                // Check for closed loop: start point of 1st curve, end point of last.
                if jj == 0 {
                    start_pt = parent_copy.evaluate_point(k, ivl.min())?;
                }
                if jj + 1 == n {
                    let end_pt = parent_copy.evaluate_point(k, ivl.max())?;

                    // when distance between start/end points is less than scaled tolerance
                    let scale = 1.0 + start_pt.max_dimension();
                    if start_pt.distance(end_pt) < EFF_ZERO * scale {
                        closed = true;
                    }

                    // when composite curve knows it's a closed curve
                    if comp.closed {
                        closed = true;
                    }
                }

                let originator = ObjectRef {
                    type_code: parent_copy.type_code(),
                    key: ObjectKey((base_index + jj) as u64),
                };

                // Offset to the Right if appropriate.
                if right {
                    if let Some(o) = raw_offset(
                        k,
                        &parent_copy,
                        ivl,
                        &p,
                        distance,
                        false,
                        ii,
                        jj,
                        originator,
                    )? {
                        offsets.push(o);
                    }
                }

                // Offset to the Left if appropriate.
                if left {
                    if let Some(o) = raw_offset(
                        k,
                        &parent_copy,
                        ivl,
                        &p,
                        -distance,
                        true,
                        ii,
                        jj,
                        originator,
                    )? {
                        offsets.push(o);
                    }
                }

                orig.push(parent_copy);
            }
            closed_curves.push(closed);

            // Now Generate Corners for concave cases
            let m = orig.len();
            for jj in 0..m {
                // Previous curve index
                let prev_idx = if jj > 0 {
                    jj - 1
                } else if closed {
                    m - 1
                } else {
                    // skip beginning of un-closed composite curve corner.
                    continue;
                };

                // orig curves and CurveEndTangents making up this corner
                let (Some(prev), Some(this)) = (orig.get(prev_idx), orig.get(jj)) else {
                    continue;
                };
                let prev_ivl = prev.natural_interval();
                let this_ivl = this.natural_interval();
                let pv1 = prev.evaluate(k, prev_ivl.max(), 1, true, true)?;
                let pv2 = this.evaluate(k, this_ivl.min(), 1, true, true)?;
                let d1 = pv1.get(1).copied().unwrap_or(Vec3::UNDEF);
                let d2 = pv2.get(1).copied().unwrap_or(Vec3::UNDEF);

                // cornerPoint = PrevCrv endPoint (the center of a circular arc fillet corner)
                let site = CornerSite {
                    prev,
                    prev_ivl,
                    this,
                    this_ivl,
                    corner: pv1.first().copied().unwrap_or(Vec3::UNDEF),
                    ahead: d1,
                    comp: ii,
                    this_idx: jj,
                    prev_idx,
                };

                // Check the angle between the two orig curves where they meet.
                let mut angle = p.plane_normal.ccw_angle_between(d1, d2)?;

                // SolidCraft change (#16003): at 180 degrees upstream generates no corner. A round
                // one closes the side that opens there; the other corners' extensions are parallel
                if angle.abs() >= PI - EFF_ZERO_SQRT {
                    let tip = if p.corner == OffsetCornerType::FilletCorner {
                        let (before, after) = ((prev, true), (this, true));
                        corner_turn(k, p.plane_normal, before, after, p.xsect_tol_3d)?
                    } else {
                        None
                    };
                    angle = tip.unwrap_or(0.0);
                }

                // Generate a right corner when the angle is non zero up to 180 degrees
                if angle > EFF_ZERO_SQRT && right {
                    add_corner(k, &site, &p, distance, distance, &mut offsets)?;
                }

                // Generate a left corner when the angle is non zero down to -180 degrees
                if angle < -EFF_ZERO_SQRT && left {
                    add_corner(k, &site, &p, distance, -distance, &mut offsets)?;
                }
            }

            // append sOrigCurve array to sTotalOrigCurves array
            total_orig.extend(orig);
        }

        if offsets.is_empty() {
            return Err(SolidError::curve(OP_OFFSETS, CurveFailure::NoOffsetCurve));
        }

        // If we are not trimming then we are done here.
        if p.trim_results {
            let mut untrimmed = offsets;
            let orig_refs: Vec<&Curve> = total_orig.iter().collect();
            offsets = Self::intersect_and_trim_offsets(
                k,
                &mut untrimmed,
                distance,
                p.xsect_tol_3d,
                &orig_refs,
            )?;
        }

        // Convert the offset curves to SmBSplineCurves for output.
        let refs: Vec<&Curve> = offsets.iter().map(|o| &o.curve).collect();
        let (approx, max_gaps, sources) = convert_to_bspline_curves_indexed(
            k,
            &refs,
            p.approx_tol_3d,
            p.match_parameterization,
            false,
        )?;

        // Transfer the OffsetMap attributes
        let out = approx
            .into_iter()
            .zip(sources)
            .map(|(curve, src)| OffsetPiece {
                curve,
                attribute: offsets.get(src).and_then(|o| o.attribute),
            })
            .collect();
        Ok(TrimmedOffsets {
            offsets: out,
            max_gaps,
        })
    }

    /// `IntersectAndTrimOffsets`: the pieces of the raw `offsets` that lie no closer
    /// than `offset_distance` to `orig_curves`.
    ///
    /// Every offset is intersected with itself and every later offset
    /// (`GlobalCurveIntersect` within `xsect_tol_3d / 1000`, parameters clamped to the
    /// intervals). A coincident range covering an end of both curves trims the
    /// current offset in place (and its break list); other solutions add their
    /// parameters to both curves' sorted break lists. Bow-tie breaks
    /// ([`check_bow_ties`], [`fix_bow_tie`]) are added, then every offset is split at
    /// its breaks (spans under `SM_EFF_ZERO_SQRT` and pieces shorter than
    /// `xsect_tol_3d / 100` dropped) and each piece is kept when
    /// [`curve_classify`](super::p1::curve_classify) says so (with its attribute's originator: the attribute's
    /// [`ObjectRef`] key indexes `orig_curves`).
    ///
    /// # Errors
    ///
    /// Those of the copies, trims, length estimates and classification;
    /// [`SolidError::InvalidInput`] for an originator index outside `orig_curves`, and the
    /// refusal of a pair's solve that ran past
    /// [`MAX_SOLVE_BRANCHES`](crate::geom::global_solver::MAX_SOLVE_BRANCHES) (#13766);
    /// [`SolidError::Unported`] from unported callees.
    pub fn intersect_and_trim_offsets(
        k: &Kernel,
        offsets: &mut [OffsetPiece],
        offset_distance: f64,
        xsect_tol_3d: f64,
        orig_curves: &[&Curve],
    ) -> Result<Vec<OffsetPiece>> {
        // First, check for 'incomplete bow-ties' that can exist at the end of a curve.
        let mut points: Vec<Point3> = Vec::new();
        {
            let refs: Vec<&Curve> = offsets.iter().map(|o| &o.curve).collect();
            // (status ignored upstream)
            let _ = ignored(check_bow_ties(
                k,
                &refs,
                offset_distance,
                xsect_tol_3d,
                orig_curves,
                &mut points,
            ))?;
        }

        // locals
        let num_offs = offsets.len();
        let mut trimmed: Vec<OffsetPiece> = Vec::new();
        let mut breaks: Vec<Vec<f64>> = vec![Vec::new(); num_offs];
        // every offset's curve cache with the handle it was built for (performance
        // only: upstream keeps the cache on the curve until the curve changes; see
        // `Curve::global_curve_intersect_cached`)
        // Two slots per offset: one for the analytic handle and one for the
        // non-analytic handle (upstream keeps both on the curve).
        let mut caches: Vec<Option<(PieceHandle, CurveCache<PieceHandle>)>> =
            (0..2 * num_offs).map(|_| None).collect();

        // Intersect every offset curve with every offset curve, including itself.
        for ii in 0..num_offs {
            let mut curr_ivl = offsets
                .get(ii)
                .map(|o| o.curve.natural_interval())
                .unwrap_or_default();

            // build list of all intersections of pCurr with all other offset curves
            if let Some(b) = breaks.get_mut(ii) {
                insert_sorted_breaks(b, curr_ivl.min());
                insert_sorted_breaks(b, curr_ivl.max());
            }

            for jj in ii..num_offs {
                // Find all intersections between this pair of curves (possibly the same curve).
                let (Some(curr), Some(other)) = (offsets.get(ii), offsets.get(jj)) else {
                    continue;
                };
                let other_ivl = other.curve.natural_interval();
                let opts = CurveIntersectOptions {
                    handles: [
                        Some(PieceHandle(ii, false, curr_ivl)),
                        Some(PieceHandle(jj, false, other_ivl)),
                    ],
                    analytic_handles: [
                        Some(PieceHandle(ii, true, curr_ivl)),
                        Some(PieceHandle(jj, true, other_ivl)),
                    ],
                    ..CurveIntersectOptions::default()
                };
                // the slots of the two caches (built for these handles, or empty)
                let mut slot1 = take_cache(&mut caches, ii, opts.handles[0]);
                let mut slot2 = if jj == ii {
                    None
                } else {
                    take_cache(&mut caches, jj, opts.handles[1])
                };
                // (status ignored upstream)
                let result = curr.curve.global_curve_intersect_cached(
                    k,
                    &curr_ivl,
                    &other.curve,
                    &other_ivl,
                    xsect_tol_3d / 1000.0,
                    &opts,
                    &mut slot1,
                    &mut slot2,
                );
                put_cache(&mut caches, ii, opts.handles[0], slot1);
                if jj != ii {
                    put_cache(&mut caches, jj, opts.handles[1], slot2);
                }
                // A solve that ran past its branch bound gave no answer, which is not the same
                // as finding none: skipped, the trim went on without the pair, and each later
                // solve of such pieces ran as long, a minute or more (#13766). The trim ends
                // with that refusal. Pinned by
                // `an_offset_trim_whose_solve_runs_past_the_branch_bound_is_refused`.
                let result = match result {
                    Err(e) if ran_past_branch_limit(&e) => return Err(e),
                    r => r,
                };
                let sols = ignored(result)?.unwrap_or_else(SolutionArray::new);

                // Record each intersection parameter value in the breaks in an ascending order
                for kk in 0..sols.len() {
                    let Some(mut sol) = sols.get(kk).copied() else {
                        continue;
                    };

                    // clamp parameters slightly outside the domains [B386]
                    sol.start.parameters[0] = curr_ivl.clamp_value(sol.start.parameters[0]);
                    sol.start.parameters[1] = other_ivl.clamp_value(sol.start.parameters[1]);

                    // If range of values at interval ends - remove one segment from the
                    // intervals: with overlapping end curves we only need to keep one [B127]
                    let mut done_with_sol = false;
                    if sol.solution_type == SolutionType::RangeOfValues {
                        sol.end.parameters[0] = curr_ivl.clamp_value(sol.end.parameters[0]);
                        sol.end.parameters[1] = other_ivl.clamp_value(sol.end.parameters[1]);

                        // classify the ends
                        let curr_start = curr_ivl.classify_point(sol.start.parameters[0], EFF_ZERO);
                        let curr_end = curr_ivl.classify_point(sol.end.parameters[0], EFF_ZERO);
                        let other_start =
                            other_ivl.classify_point(sol.start.parameters[1], EFF_ZERO);
                        let other_end = other_ivl.classify_point(sol.end.parameters[1], EFF_ZERO);

                        // if intervals are overlapping end
                        let inside = ExtentPointType::Inside;
                        if (curr_start != inside || curr_end != inside)
                            && (other_start != inside || other_end != inside)
                        {
                            // trim the overlap off the break point array
                            let mut trim_ivl = Extent1d::new();
                            if let Some(b) = breaks.get_mut(ii) {
                                if curr_start == ExtentPointType::Start {
                                    trim_first_break(b, sol.end.parameters[0]);
                                    let _ =
                                        trim_ivl.set_min_max(sol.end.parameters[0], curr_ivl.max());
                                } else {
                                    trim_last_break(b, sol.start.parameters[0]);
                                    let _ = trim_ivl
                                        .set_min_max(curr_ivl.min(), sol.start.parameters[0]);
                                }
                            }
                            // may snap the interval by tol to existing knots (status ignored)
                            if let Some(c) = offsets.get_mut(ii) {
                                // the curve changes: its cache is rebuilt
                                if let Some(slot) = caches.get_mut(ii) {
                                    *slot = None;
                                }
                                let _ = ignored(c.curve.trim(k, &mut trim_ivl, TrimMode::Notify))?;
                            }
                            curr_ivl = trim_ivl;
                            done_with_sol = true;
                        }
                    }

                    // point solutions and nonOverlappingEnd range solutions
                    if !done_with_sol {
                        if let Some(b) = breaks.get_mut(ii) {
                            insert_sorted_breaks(b, sol.start.parameters[0]);
                        }
                        if let Some(b) = breaks.get_mut(jj) {
                            insert_sorted_breaks(b, sol.start.parameters[1]);
                        }

                        // If range of values not at interval ends - add those points as well
                        if sol.solution_type == SolutionType::RangeOfValues {
                            if let Some(b) = breaks.get_mut(ii) {
                                insert_sorted_breaks(b, sol.end.parameters[0]);
                            }
                            if let Some(b) = breaks.get_mut(jj) {
                                insert_sorted_breaks(b, sol.end.parameters[1]);
                            }
                        }
                    }
                }
            }

            let (Some(curr), Some(this_breaks)) = (offsets.get(ii), breaks.get_mut(ii)) else {
                continue;
            };

            // Before we classify, check for 'incomplete bow-ties' (status ignored upstream).
            let _ = ignored(fix_bow_tie(
                k,
                &curr.curve,
                &points,
                offset_distance,
                this_breaks,
            ))?;

            // copy and trim pCurr into intervals for every pair of break points
            for w in this_breaks.windows(2) {
                let (Some(&b0), Some(&b1)) = (w.first(), w.last()) else {
                    continue;
                };

                // Filter out really small spans.
                if b1 - b0 < EFF_ZERO_SQRT {
                    continue;
                }

                // Copy and trim the curve.
                let mut piece = curr.copy(k)?;
                let mut trim_ivl = Extent1d::from_min_max(b0, b1);
                piece.curve.trim(k, &mut trim_ivl, TrimMode::Notify)?;

                // Filter out really small curves.
                let length = piece.curve.approximate_length(k, &trim_ivl, 5, false)?.0;
                if length < xsect_tol_3d / 100.0 {
                    drop(piece);
                } else {
                    trimmed.push(piece);
                }
            }
        }

        // classify each trimmed offset to see which are kept
        let mut classified: Vec<OffsetPiece> = Vec::new();
        // the original curves' caches, kept across the pieces (performance only)
        let mut orig_caches = OrigCurveCaches::default();
        for piece in &trimmed {
            let originator = match piece.attribute.and_then(|a| a.originator) {
                Some(r) => Some(
                    usize::try_from(r.key.0)
                        .ok()
                        .and_then(|i| orig_curves.get(i))
                        .copied()
                        .ok_or_else(|| {
                            SolidError::invalid_input(
                                OP_TRIM,
                                "originator outside the original curves",
                            )
                        })?,
                ),
                None => None,
            };

            // see if it's closer than dOffsetDistance to any of the OriginalCurves
            let keep = curve_classify_cached(
                k,
                &piece.curve,
                offset_distance,
                xsect_tol_3d,
                orig_curves,
                originator,
                &mut orig_caches,
            )?;

            // place a copy of the keep intervals into the output
            if keep {
                classified.push(piece.copy(k)?);
            }
        }
        Ok(classified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::Ellipse;
    use crate::topology::database_io::DatabaseReader;

    fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
        Curve::from(
            BSplineCurve::create_line_segment(3, Vec3::from_array(a), Vec3::from_array(b)).unwrap(),
        )
    }

    fn square() -> CompositeCurve {
        let pts = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let curves = (0..4)
            .map(|i| line(pts[i], pts[(i + 1) % 4]))
            .collect::<Vec<_>>();
        CompositeCurve::with_curves(3, curves, true, None, None).unwrap()
    }

    fn ascii(text: &str) -> DatabaseReader {
        let mut db = DatabaseReader::new();
        db.open_for_read(text.as_bytes().to_vec(), FileType::Ascii);
        db
    }

    #[test]
    fn segment_new_defaults() {
        let s = CompositeCurveSegment::new(line([0.0; 3], [1.0, 0.0, 0.0]), false, 1.0, 2.0);
        assert_eq!(s.transition, ContinuityType::C0);
        assert!(!s.same_sense);
        assert!(!s.owns_curve);
        assert_eq!((s.gap_start, s.gap_end), (1.0, 2.0));
    }

    #[test]
    fn make_copy_is_equal() {
        let a = corner_attribute(1, 2, 3);
        assert_eq!(a.make_copy(), a);
        assert!(a.corner_offset);
    }

    #[test]
    fn continuity_codes_round_trip() {
        for c in 0..=13u64 {
            assert_eq!(continuity_from_code(c).map(|t| t as u64), Some(c));
        }
        assert!(continuity_from_code(14).is_none());
    }

    #[test]
    fn make_composite_nurb_joins_square() {
        let mut sq = square();
        let j = sq.make_composite_nurb().unwrap();
        let ivl = j.natural_interval();
        let p0 = j.evaluate_point(ivl.min()).unwrap();
        let p1 = j.evaluate_point(ivl.max()).unwrap();
        assert!(p0.distance(p1) < 1e-12);
    }

    #[test]
    fn make_composite_nurb_rejects_hermite() {
        let h = Curve::from(crate::curve::hermite_curve::HermiteCurve::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            3,
        ));
        let mut c = CompositeCurve::with_curves(3, vec![h], false, None, None).unwrap();
        assert!(matches!(
            c.make_composite_nurb(),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn read_rejects_segment_without_curve() {
        let k = Kernel::default();
        let mut db = ascii("1 count\n0 closed\n2\n1\n0\n0\n0\n\n");
        assert!(matches!(
            CompositeCurve::read_from_db(&k, &mut db, 3, 30),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn read_empty_composite() {
        let k = Kernel::default();
        let mut db = ascii("0 count\n1 closed\n");
        let c = CompositeCurve::read_from_db(&k, &mut db, 2, 30).unwrap();
        assert_eq!(c.num_segments(), 0);
        assert!(c.is_closed());
        assert_eq!(c.dim(), 2);
    }

    #[test]
    fn read_rejects_unreadable_count() {
        let k = Kernel::default();
        let mut db = ascii("");
        assert!(CompositeCurve::read_from_db(&k, &mut db, 3, 30).is_err());
    }

    #[test]
    fn bow_ties_need_original_curves() {
        let k = Kernel::default();
        let mut pts = Vec::new();
        assert!(check_bow_ties(&k, &[], 1.0, 1e-3, &[], &mut pts).is_err());
    }

    #[test]
    fn bow_ties_closed_chain_has_none() {
        let k = Kernel::default();
        let sq = square();
        let refs: Vec<&Curve> = sq.segments().iter().map(|s| &s.curve).collect();
        let mut pts = vec![Vec3::new(9.0, 9.0, 9.0)];
        check_bow_ties(&k, &refs, 0.1, 1e-3, &refs, &mut pts).unwrap();
        assert!(pts.is_empty());
    }

    #[test]
    fn fix_bow_tie_without_points_is_noop() {
        let k = Kernel::default();
        let c = line([0.0; 3], [1.0, 0.0, 0.0]);
        let mut b = vec![0.0, 1.0];
        fix_bow_tie(&k, &c, &[], 0.5, &mut b).unwrap();
        assert_eq!(b, vec![0.0, 1.0]);
    }

    #[test]
    fn bad_direction_is_sm_err() {
        let k = Kernel::default();
        let sq = square();
        let p = OffsetParams {
            xsect_tol_3d: 1e-3,
            approx_tol_3d: 1e-3,
            plane_normal: Vec3::new(0.0, 0.0, 1.0),
            corner: OffsetCornerType::FilletCorner,
            trim_results: false,
            offset_distance: 0.1,
            match_parameterization: false,
        };
        let Err(err) = CompositeCurve::create_offsets_of_many_curves(&k, &[&sq], &[4], &p) else {
            panic!("direction 4: an offset was made");
        };
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::OffsetDirectionUnknown { direction: 4 })
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        // no curves: no offset is made
        let Err(err) = CompositeCurve::create_offsets_of_many_curves(&k, &[], &[], &p) else {
            panic!("no curves: an offset was made");
        };
        assert_eq!(err.curve_failure(), Some(&CurveFailure::NoOffsetCurve));
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        assert!(matches!(
            CompositeCurve::create_offsets_of_many_curves(&k, &[&sq], &[], &p),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn composite_offset_refuses_certified_outside_points_not_large_control_storage() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let p = OffsetParams {
            xsect_tol_3d: 1e-3,
            approx_tol_3d: 1e-3,
            plane_normal: Vec3::new(0.0, 0.0, 1.0),
            corner: OffsetCornerType::LinearExtension,
            trim_results: false,
            offset_distance: 0.1,
            match_parameterization: false,
        };
        let spline = |y: f64, end: f64| {
            let points = vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, y, 0.0, NOW),
                CPoint::new(2.0, end, 0.0, NOW),
            ];
            let nurb = NurbCurve::new(points, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
        };
        // The quadratic has y(1/2) = y_control / 2 + end / 4.
        // A control value of 1.5e150 is outside the ceiling, but its
        // entire curve stays within it (maximum 7.5e149).
        let within = spline(1.5e150, 0.0);
        assert!(!offset_curve_has_outside_point(&within));
        assert_eq!(within.evaluate_point(&k, 0.5).unwrap().y, 7.5e149);
        for curve in [
            spline(1e300, 0.0),
            spline(0.0, 1e300),
            line([0.0, 0.0, -1e300], [1.0, 0.0, 0.0]),
        ] {
            assert!(offset_curve_has_outside_point(&curve));
            let comp = CompositeCurve::with_curves(3, vec![curve], false, None, None).unwrap();
            let error = comp
                .create_trimmed_offsets(&k, OffsetDirection::RightHandSide, &p)
                .unwrap_err();
            assert_eq!(error.kind(), crate::error::ErrorKind::InvalidInput);
            assert_eq!(
                error.curve_failure(),
                Some(&CurveFailure::OffsetCurveOutsideModel)
            );
        }
    }

    /// #16003: at a tip, where the next curve runs back beside the last one, the turn's sign is
    /// the side the next one lies on, whichever way either curve's parameter runs. A line back
    /// over the same line lies on neither.
    #[test]
    fn a_tip_turns_to_the_side_the_next_curve_runs_back_on() {
        let k = Kernel::default();
        let (foot, tip) = ([5.0, 0.0, 0.0], [5.0, 7.5, 0.0]);
        let arc = |ends: [[f64; 2]; 2], mid: [f64; 2]| {
            let [a, m, b] = [ends[0], mid, ends[1]].map(|q| Vec3::new(q[0], q[1], 0.0));
            Curve::from(Ellipse::circle_from_3_points(&k, a, m, b, 3, false).unwrap())
        };
        // quarters of radius 2.5 from the tip down to either side
        let bend = 2.5 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let quarter = |side: f64, back: bool| {
            let mut ends = [[5.0, 7.5], [5.0 + 2.5 * side, 5.0]];
            if back {
                ends.reverse();
            }
            arc(ends, [5.0 + side * bend, 5.0 + bend])
        };
        let turn = |normal, before: (&Curve, bool), after: (&Curve, bool)| {
            corner_turn(&k, normal, before, after, 1e-6).unwrap()
        };
        let (up, down) = (line(foot, tip), line(tip, foot));
        for before in [(&up, true), (&down, false)] {
            for back in [false, true] {
                let (left, right) = (quarter(-1.0, back), quarter(1.0, back));
                assert_eq!(turn(Vec3::Z, before, (&left, !back)), Some(PI));
                assert_eq!(turn(Vec3::Z, before, (&right, !back)), Some(-PI));
                assert_eq!(turn(-Vec3::Z, before, (&left, !back)), Some(-PI));
            }
            assert_eq!(
                turn(Vec3::Z, before, (&line(tip, [5.0, 1.0, 0.0]), true)),
                None
            );
        }
        let square = turn(Vec3::Z, (&up, true), (&line(tip, [0.0, 7.5, 0.0]), true));
        assert!((square.unwrap() - 0.5 * PI).abs() < 1e-12);
    }

    /// #16003: a lens of two parabolas over a chord of 1000 whose tips are 5e-7 wide in angle, under the
    /// angle a corner counts from: 1.2e-4 across its middle. Its tips turn the way it is run round;
    /// the bends alone say the opposite.
    #[test]
    fn a_slender_lens_turns_its_own_way_at_its_tips() {
        let k = Kernel::default();
        let bulge = 1000.0 * 5e-7 / 8.0;
        for side in [1.0, -1.0] {
            // (a parabola's middle control point stands twice as high as its middle)
            let arc = |from: f64, to: f64, y: f64| {
                let points = [(from, 0.0), (500.0, 2.0 * side * y), (to, 0.0)]
                    .map(|(x, y)| Vec3::new(x, y, 0.0));
                let made = BSplineCurve::create_canonical(&CanonicalData {
                    dim: 3,
                    degree: 2,
                    control_points: &points,
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &[3, 3],
                    knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    trim: None,
                });
                Curve::from(made.unwrap())
            };
            let (low, high) = (arc(0.0, 1000.0, -bulge), arc(1000.0, 0.0, bulge));
            for (before, after) in [(&low, &high), (&high, &low)] {
                let turn = corner_turn(&k, Vec3::Z, (before, true), (after, true), 1e-6).unwrap();
                assert_eq!(turn, Some(side * PI));
            }
        }
    }

    /// #16003: the round at a tip an arc of radius 2.5 runs into, offset by 1 and past the arc's
    /// centre by 3: it passes over the tip either way, though the arc's offset has turned round.
    #[test]
    fn a_round_corner_passes_over_a_tip_whose_arc_is_offset_past_its_centre() {
        let k = Kernel::default();
        let bend = 2.5 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let [a, m, tip] =
            [(2.5, 5.0), (5.0 - bend, 5.0 + bend), (5.0, 7.5)].map(|(x, y)| Vec3::new(x, y, 0.0));
        let arc = Ellipse::circle_from_3_points(&k, a, m, tip, 3, false).unwrap();
        let curves = vec![
            Curve::from(arc),
            line([5.0, 7.5, 0.0], [5.0, 0.0, 0.0]),
            line([5.0, 0.0, 0.0], [2.5, 5.0, 0.0]),
        ];
        let profile = CompositeCurve::with_curves(3, curves, true, None, None).unwrap();
        for distance in [1.0, 3.0] {
            let params = OffsetParams {
                xsect_tol_3d: 2e-6,
                approx_tol_3d: 1e-9,
                plane_normal: Vec3::Z,
                corner: OffsetCornerType::FilletCorner,
                trim_results: false,
                offset_distance: distance,
                match_parameterization: false,
            };
            let made = profile
                .create_trimmed_offsets(&k, OffsetDirection::LeftHandSide, &params)
                .unwrap();
            let over = tip + distance * Vec3::Y;
            let rounds = made.iter().filter(|piece| {
                let curve = &piece.curve;
                let mid = curve.natural_interval().evaluate(0.5);
                curve.evaluate_point(&k, mid).unwrap().distance(over) < 1e-6
            });
            assert_eq!(rounds.count(), 1, "{distance}");
        }
    }

    /// #16003: only a closed profile has a corner where its last curve ends.
    #[test]
    fn an_open_chain_closes_no_corner_between_its_ends() {
        let k = Kernel::default();
        let arc = |to: [f64; 2], mid: [f64; 2]| {
            let [a, m, b] = [[10.0, 0.0], mid, to].map(|q| Vec3::new(q[0], q[1], 0.0));
            Curve::from(Ellipse::circle_from_3_points(&k, a, m, b, 3, false).unwrap())
        };
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let closes = |curves: Vec<Curve>, closed: bool| {
            CompositeCurve::with_curves(3, curves, closed, None, None)
                .unwrap()
                .closes_curved_corners_only(&k, Vec3::Z, OffsetDirection::LeftHandSide, 1e-6)
                .unwrap()
        };
        let base = line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
        let quarter = arc([0.0, 10.0], [10.0 * half, 10.0 * half]);
        assert!(!closes(
            vec![base.copy(&k).unwrap(), quarter.copy(&k).unwrap()],
            false
        ));
        let side = line([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]);
        assert!(closes(vec![base, quarter, side], true));
    }

    #[test]
    fn untrimmed_square_offsets() {
        let k = Kernel::default();
        let sq = square();
        let p = OffsetParams {
            xsect_tol_3d: 1e-3,
            approx_tol_3d: 1e-3,
            plane_normal: Vec3::new(0.0, 0.0, 1.0),
            corner: OffsetCornerType::LinearExtension,
            trim_results: false,
            offset_distance: 0.1,
            match_parameterization: false,
        };
        match CompositeCurve::create_offsets_of_many_curves(&k, &[&sq], &[2], &p) {
            Ok(r) => {
                assert_eq!(r.offsets.len(), r.max_gaps.len());
                assert!(r.offsets.iter().all(|o| o.attribute.is_some()));
            }
            Err(e) => assert!(e.is_unported()),
        }
    }
}
