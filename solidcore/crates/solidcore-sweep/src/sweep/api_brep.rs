//! High-level B-rep sweeps (`SM_API`): linear, rotational, draft (taper), pipe and
//! curve sweeps of profile curves, faces or edges into solids, sweeps along a planar
//! path, and non-manifold translational and rotational sweeps of a B-rep's own faces,
//! edges and vertices.
//!
//! Upstream: `source/SM_API/src/SmApiBrep.cpp`, `source/SM_API/inc/SmApiBrep.h`.
//!
//! | Rust                                         | Upstream                                       |
//! |----------------------------------------------|------------------------------------------------|
//! | `copy_curves_for_consuming_sweep` (private)  | `SmApiCopyCurvesForConsumingSweep` (static)    |
//! | [`create_linear_sweep`]                      | `SmApiCreateLinearSweep`                       |
//! | [`create_rotational_sweep`]                  | `SmApiCreateRotationalSweep`                   |
//! | [`create_draft_sweep`]                       | `SmApiCreateDraftSweep`                        |
//! | [`create_pipe_sweep`]                        | `SmApiCreatePipeSweep`                         |
//! | [`create_sweep_along_planar_path`]           | `SmApiCreateSweepAlongPlanarPath`              |
//! | [`create_curve_sweep`], [`CurveSweep`]       | `SmApiCreateCurveSweep`                        |
//! | [`create_curve_sweep_with_placements`], [`PlacedCurveSweep`] | `SmApiCreateCurveSweep` with the SolidCraft fork's `pOptPlacements` |
//! | [`create_curve_sweep_from_faces`]            | `SmApiCreateCurveSweepFromFaces`               |
//! | [`create_curve_sweep_from_edges`]            | `SmApiCreateCurveSweepFromEdges`               |
//! | [`create_taper_extrude`]                     | `SmApiCreateTaperExtrude`                      |
//! | [`create_taper_extrude_with_corner`], [`TaperExtrude`] | `SmApiCreateTaperExtrude` (fork: `eCorner`, `pOptRefusal`, `pOptRefusedCorner`) |
//! | [`create_taper_extrude_along`]               | `SmApiCreateTaperExtrude` (not upstream: the normal given, #29562) |
//! | [`create_linear_sweep_with_repetitions`]     | `SmApiCreateLinearSweepWithRepetitions`        |
//! | [`create_rotational_sweep_with_repetitions`] | `SmApiCreateRotationalSweepWithRepetitions`    |
//! | `selection_is_owned_by` (private)            | `smApiSweepSelectionIsOwnedBy` (static template) |
//! | [`non_manifold_sweep`], [`SweepSelection`], [`RegionBrep`] | `SmApiNonManifoldSweep`          |
//! | [`non_manifold_rotational_sweep`]            | `SmApiNonManifoldRotationalSweep`              |
//!
//! Deviations:
//! - **Out-params.** The created B-rep (and, for the curve sweeps, its start, side and
//!   end faces) is the return value; on failure there is none (upstream clears
//!   `rpResult`). The optional face arrays of the curve sweeps are always returned.
//! - **Context.** `SmApiGetOrCreateContext()` is the caller's [`Kernel`], used for the
//!   curve copies.
//! - **Cached topology.** Every returned B-rep has the port's own cached fields
//!   ([`crate::topology::Edge::vertices`], `Face::shell`, ..., not maintained by topology
//!   edits) rewritten from its use links by [`Brep::refresh_cached_topology`]; nothing
//!   else changes.
//! - **Pointers.** A `NULL` curve that upstream tests for is `None`: the entries of the
//!   consumed curve arrays (copied first, `SM_ERR_INVALID_INPUT` for `NULL`), the
//!   entries of a curve-sweep profile (passed on, upstream skips them), and the path,
//!   scale-reference and scale curves of the curve and pipe sweeps. The profile and
//!   path curves of [`create_sweep_along_planar_path`], which upstream dereferences
//!   unchecked, are references. Upstream's path and scale curves are
//!   `SmBSplineCurve*`, which includes lines and ellipses; they are [`Curve`]s here.
//!   The faces and edges of the curve sweeps are ids into
//!   the caller's [`Brep`]. A `NULL` `pOptions` is `None` (the default options).
//! - **Types.** `SmBoolean` flags are `bool` (`bCornerType` of
//!   [`create_draft_sweep`]: any non-zero value is a fillet corner); the cap selectors
//!   `iCapEnds` / `iEndCaps` stay `i32`; `ULONG` repetition counts are `u64`.
//! - **Statuses.** `SM_ERR_INVALID_INPUT` is [`SolidError::InvalidInput`]; errors of
//!   the curve copies pass through unchanged (`SM_ERR` for a curve kind without
//!   `Copy`, e.g. a Hermite curve).
//! - **Non-manifold sweeps.** [`non_manifold_sweep`] and
//!   [`non_manifold_rotational_sweep`] sweep the caller's B-rep in place
//!   (`pBrepToSweep`) through a [`PrimitiveModel`] over it, into its infinite region.
//!   `pRegionBrep` is `region`: `None` is `NULL`, [`RegionBrep::Swept`] is
//!   `pBrepToSweep` itself (`&mut` and `&` borrows of one B-rep cannot coexist) and
//!   [`RegionBrep::Other`] another B-rep, which is `SM_ERR_INVALID_INPUT`
//!   (`source/SM_API/src/SmApiBrep.cpp:1822`, `:1881`). The
//!   selections are ids into it ([`SweepSelection`]); a `None` entry is a `NULL`
//!   handle, and every entry must be live topology of the B-rep. On an error after
//!   validation the B-rep keeps the sweep's partial edits, as upstream.
//! - **Attributes.** A B-rep owns its attributes ([`Brep::add_attribute`]). The
//!   non-manifold sweeps carry the swept B-rep's attributes through the sweep's
//!   copies, splits, merges and deletions as upstream's notifications do, through
//!   [`PrimitiveModel`]'s attribute store. The curve sweeps from faces and edges copy
//!   only the edges' curves, as upstream, so the result carries none of the input
//!   objects' attributes (upstream's would sit on the curves, which hold no
//!   attributes here) and the inputs keep theirs.
//! - Every entry point validates and copies its inputs as upstream, then runs the
//!   `SmPrimitiveCreation` method it wraps on a new B-rep through a
//!   [`PrimitiveModel`]. Path and scale curves become their `SmBSplineCurve` part.
//!   The faces and edges of the curve sweeps are `(&Brep, id)` pairs: upstream
//!   objects reach their own B-rep.
//! - **SolidCraft fork (tangency-labs/smlib 5d3939e, WR-523, #1450).** The fork's
//!   optional `pOptPlacements` output of `SmApiCreateCurveSweep` is the sibling
//!   [`create_curve_sweep_with_placements`], so [`create_curve_sweep`] keeps its
//!   signature and does no extra work; the fork's `bProfileAtPathStart` is
//!   [`SweepOptions::profile_at_path_start`] (WR-522), off by default.
//! - Cancellation: a sweep under a fired cancel token (#2136, #2372) returns `Cancelled`, not `Ok`.
//! - **A pipe past a bend's centre (WR-774, tangency-labs/solidcraft#13766).**
//!   [`create_pipe_sweep`] refuses, as `InvalidInput`, a radius that reaches the centre of a
//!   bend in its path. Upstream checks only that the radius is above zero, and builds that
//!   pipe with its wall folded through itself.
//! - **A face swept into its own body (tangency-labs/solidcraft#21673).**
//!   [`non_manifold_sweep`] sweeps into the B-rep's infinite region, so it refuses, as
//!   [`SweepFailure::FaceSweptIntoBody`] (`brep` unchanged), a selected planar face of a
//!   solid that the translation carries against its outward normal, into the body.
//!   Upstream sweeps it anyway and returns success with a slab inside the body whose side
//!   faces lie on the body's own faces (`TestSmNonManifoldSweep` sweeps a box's face
//!   `z = 0` along `+z`).

use super::crossed_profile::{Crossed, Loops};
use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::sweep::SweepFailure;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{zone_tol_3d, SmallTopoType, ZONE_TOL_3D};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::primitive::primitive_creation::model::PrimitiveModel;
use crate::primitive::primitive_creation::p1::PrimitiveCreation;
pub use crate::primitive::primitive_creation::p2::EdgeMatching;
use crate::primitive::primitive_creation::p3::RepeatedSweepOptions;
use crate::primitive::primitive_creation::SweepOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::sweep::rotational_sweep_geometry::RotationalSweepGeometry;
use crate::sweep::topology_sweep::engine::SweepTargets;
use crate::sweep::topology_sweep::geometry::SweepGeometry;
use crate::sweep::topology_sweep::{TopologySweep, TopologySweepOptions};
use crate::sweep::trans_sweep_geometry::TranslationalSweepGeometry;
use crate::topology::brep::p1::is_live_topology_member;
use crate::topology::face::p2 as face;
use crate::topology::{Brep, EdgeId, FaceId, RegionId, VertexId};
use solidcore_kernel::mass::enclosure::{volume_sign, VolumeSign};

/// A profile whose curves cross each other clearly, or whose sweep has no positive volume.
pub const OP_PROFILE: &str = "sweep::api_brep::unless_crossed";
/// `end_caps` of a taper extrusion closed at both ends.
const BOTH_CAPS: i32 = 3;
const OP_COPY: &str = "sweep::api_brep::copy_curves_for_consuming_sweep";
const OP_SWEEP: &str = "sweep::api_brep";
const OP_PIPE: &str = "sweep::api_brep::create_pipe_sweep";
const OP_PLANAR_PATH: &str = "sweep::api_brep::create_sweep_along_planar_path";
const OP_CURVE_SWEEP: &str = "sweep::api_brep::create_curve_sweep";
const OP_FROM_FACES: &str = "sweep::api_brep::create_curve_sweep_from_faces";

const OP_FROM_EDGES: &str = "sweep::api_brep::create_curve_sweep_from_edges";
const OP_TAPER: &str = "sweep::api_brep::create_taper_extrude";
const OP_LINEAR_REPS: &str = "sweep::api_brep::create_linear_sweep_with_repetitions";
const OP_ROTATIONAL_REPS: &str = "sweep::api_brep::create_rotational_sweep_with_repetitions";
const OP_NON_MANIFOLD: &str = "sweep::api_brep::non_manifold_sweep";

// The solver carries the curve domains internally when no external handles are supplied.
#[derive(Clone, Copy, PartialEq)]
struct ProfileCurve;

impl crate::geom::solution_array::SolutionObject for ProfileCurve {
    fn kind(&self) -> crate::geom::solution_array::ObjectKind {
        crate::geom::solution_array::ObjectKind::Curve
    }
}

/// How the gaps between offset profile curves are filled by a draft sweep or taper
/// extrusion (`SmOffsetCornerType`).
pub use crate::curve::composite_curve::OffsetCornerType;

/// Why a draft corner was refused, and where (`SmTaperCornerRefusal`,
/// `pOptRefusedCorner`; SolidCraft change).
pub use crate::primitive::primitive_creation::p2::{
    ClosingPart, CornerRefusal, TaperCornerRefusal, WallClosing,
};

/// The result of [`create_taper_extrude_with_corner`]: the solid, or the corner the
/// draft could not close (the fork's `SM_ERR_INVALID_INPUT` with `pOptRefusal` set;
/// no B-rep is returned then).
#[derive(Debug)]
#[allow(clippy::large_enum_variant)] // returned once, by value, like the `Brep` of `create_taper_extrude`
pub enum TaperExtrude {
    /// `rpResult`: the drafted solid.
    Solid(Brep),
    /// `pOptRefusal` and `pOptRefusedCorner`: the refused corner.
    Refused(CornerRefusal),
}

/// A swept solid and its faces (the outputs of the curve sweeps).
#[derive(Debug, Default)]
pub struct CurveSweep {
    /// `rpResult`: the swept solid.
    pub brep: Brep,
    /// `pOptStartFaces`: the start cap faces.
    pub start_faces: Vec<FaceId>,
    /// `pOptSideFaces`: the swept side faces.
    pub side_faces: Vec<FaceId>,
    /// `pOptEndFaces`: the end cap faces.
    pub end_faces: Vec<FaceId>,
}

/// A curve sweep and where it placed the profile (the outputs of
/// [`create_curve_sweep_with_placements`]; the SolidCraft fork's `pOptPlacements`).
#[derive(Debug)]
pub struct PlacedCurveSweep {
    /// The swept solid and its faces, as [`create_curve_sweep`] returns them.
    pub sweep: CurveSweep,
    /// `pOptPlacements`: the rigid motions carrying the profile curves as given onto
    /// the sweep's first, middle and last sections.
    pub placements: [Axis2Placement; 3],
}

/// Only B-splines undergo sharp-end splitting. In a profile containing one,
/// check all pairs, including adjacent sides and curves from different loops.
/// Sweep certified boxes along the widest axis of the profile. A curve without
/// a certified box must be compared with every other curve. A search that fails finds no
/// crossing; only a cancel is passed on.
fn profile_crosses(k: &Kernel, curves: &[Curve]) -> Result<Crossed> {
    let spline = |c: &Curve| matches!(c.kind(), CurveKind::BSpline(_));
    if curves.len() < 2 || !curves.iter().any(spline) {
        return Ok(Crossed::No);
    }
    let tol = zone_tol_3d(k, SmallTopoType::NormalSize);
    // (made once, for the first crossing)
    let mut loops: Option<Loops> = None;
    let mut worst = Crossed::No;
    let mut bounds = Extent3d::new();
    let mut sides = Vec::new();
    for curve in curves.iter().enumerate() {
        k.check_cancelled(OP_PROFILE)?;
        let bbox = ignored(
            curve
                .1
                .certified_bounding_box(k, &curve.1.natural_interval()),
        )?
        .flatten();
        if let Some(b) = bbox {
            bounds = bounds.union(&b);
        }
        sides.push((curve, bbox));
    }
    let size = bounds.size();
    let axis = (0..3)
        .max_by(|&i, &j| size.component(i).total_cmp(&size.component(j)))
        .unwrap_or(0);
    let lower = |b: Option<Extent3d>| b.map_or(f64::NEG_INFINITY, |b| b.min_at(axis));
    sides.sort_by(|a, b| lower(a.1).total_cmp(&lower(b.1)));
    for (i, &(a, first)) in sides.iter().enumerate() {
        k.check_cancelled(OP_PROFILE)?;
        for &(b, second) in sides.iter().skip(i + 1) {
            if let (Some(x), Some(y)) = (first, second) {
                if y.min_at(axis) > x.max_at(axis) + tol {
                    break;
                }
                if x.are_disjoint(&y, tol) {
                    continue;
                }
            }
            let met = ignored(super::skin_flat_walls::sides_cross(k, a.1, b.1, tol))?;
            let Some(met) = met.filter(|met| !met.crossings.is_empty()) else {
                continue;
            };
            let held = match loops.take() {
                Some(held) => held,
                None => Loops::of(k, curves, tol)?,
            };
            worst = worst.max(held.crossed(k, a, b, met)?);
            loops = Some(held);
            if worst == Crossed::Clearly {
                return Ok(worst);
            }
        }
    }
    Ok(worst)
}

/// The body of a sweep that makes nothing else, for [`unless_crossed`].
fn solid(swept: &Brep) -> Option<&Brep> {
    Some(swept)
}

/// The body `sweep` makes of copies of `curves`, refused where the profile crosses itself clearly
/// ([`Crossed`]), or slightly and the body has no positive volume. Two sides drawn from one point
/// often cross a hair after it, and such a profile sweeps to the volume its curves enclose.
///
/// `sweep` closes the ends whatever the caller asked for where its last argument is true: the
/// walls of a profile without caps (`capped` false) are judged by the solid between them. Walls
/// that close no solid, as those of an open profile, are kept.
fn unless_crossed<R>(
    k: &mut Kernel,
    curves: &[Option<&Curve>],
    capped: bool,
    sweep: impl Fn(&mut Kernel, Vec<Curve>, bool) -> Result<R>,
    body: impl Fn(&R) -> Option<&Brep>,
) -> Result<R> {
    let copies = copy_curves_for_consuming_sweep(k, curves)?;
    // The intact profile, before a sweep splits sharp ends or introduces new vertices on an axis.
    let crossed = profile_crosses(k, &copies)?;
    let refused = || SolidError::invalid_input(OP_PROFILE, "the profile crosses itself");
    if crossed == Crossed::Clearly {
        return Err(refused());
    }
    let swept = sweep(k, copies, false)?;
    if crossed == Crossed::No {
        return Ok(swept);
    }
    let closed = if capped {
        None
    } else {
        let copies = copy_curves_for_consuming_sweep(k, curves)?;
        match ignored(sweep(k, copies, true))? {
            Some(closed) => Some(closed),
            None => return Ok(swept),
        }
    };
    if let Some(solid) = body(closed.as_ref().unwrap_or(&swept)) {
        // on a copy: the decision makes trim curves
        let mut copy = solid.clone_standing_for_self_keeping_definitions()?;
        let sign = ignored(volume_sign(k, &mut copy))?;
        if matches!(
            sign,
            Some(VolumeSign::Negative(_) | VolumeSign::Undecided(_))
        ) {
            return Err(refused());
        }
    }
    Ok(swept)
}

/// Deep-copies the caller's profile curves for the consuming `SmPrimitiveCreation`
/// sweeps, which strip or delete the curves they are given
/// (`SmApiCopyCurvesForConsumingSweep`). The caller's curves are never changed.
///
/// # Errors
///
/// `InvalidInput` for a `None` curve; the error of the first failing copy (`SM_ERR`
/// for a curve kind without `Copy`). Curves after the first failure are not copied.
fn copy_curves_for_consuming_sweep(
    k: &Kernel,
    input_curves: &[Option<&Curve>],
) -> Result<Vec<Curve>> {
    let mut curve_copies = Vec::new();
    for input in input_curves {
        let Some(input) = input else {
            return Err(SolidError::invalid_input(OP_COPY, "NULL curve"));
        };
        curve_copies.push(input.copy(k)?);
    }
    Ok(curve_copies)
}

/// The solid swept by `curves_to_sweep` along `sweep_dir` over `sweep_dist`
/// (`SmApiCreateLinearSweep`): one repetition, capped at both ends with `cap_ends`.
/// The caller's curves are copied, never changed.
/// A profile containing splines whose curves cross is refused here where they cross clearly, or
/// its sweep has no positive volume ([`OP_PROFILE`]).
/// For a single curve crossing itself, user-facing callers use
/// [`CheckedLinearSweepProfile::check`] once before sweeping.
///
/// # Errors
///
/// `InvalidInput` for a `None` curve; the error of a failing curve copy;
/// [`SolidError::Unported`] otherwise (`SmPrimitiveCreation::CreateLinearSweep`).
pub fn create_linear_sweep(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    sweep_dir: Vec3,
    sweep_dist: f64,
    cap_ends: bool,
) -> Result<Brep> {
    crate::profile::profile_scope!(k, "sweep::linear");
    create_linear_sweep_prevalidated(k, curves_to_sweep, sweep_dir, sweep_dist, cap_ends)
}

/// A per-curve self-intersection check reusable for rigid copies of a linear sweep profile.
/// Construct this once per piecewise sweep, before building any segments.
pub struct CheckedLinearSweepProfile(());

impl CheckedLinearSweepProfile {
    /// Checks the profile before any construction.
    ///
    /// # Errors
    /// Returns the errors of [`validate_linear_sweep_profile`].
    pub fn check(k: &mut Kernel, curves: &[Option<&Curve>]) -> Result<Self> {
        validate_linear_sweep_profile(k, curves)?;
        Ok(Self(()))
    }

    /// Sweeps the checked profile or a rigid copy of it without repeating the check.
    /// The caller must supply only curves rigidly equivalent to the checked profile.
    ///
    /// # Errors
    /// Returns the copy and construction errors of [`create_linear_sweep_prevalidated`].
    pub fn sweep(
        &self,
        k: &mut Kernel,
        curves: &[Option<&Curve>],
        direction: Vec3,
        distance: f64,
        cap_ends: bool,
    ) -> Result<Brep> {
        create_linear_sweep_prevalidated(k, curves, direction, distance, cap_ends)
    }
}

/// Checks that no individual profile curve crosses itself (a closed seam is allowed).
///
/// Rigidly carrying these curves preserves this verdict, so a piecewise sweep can
/// validate once before constructing its translated or rotated sections.
///
/// # Errors
/// Returns the curve solver's error or `InvalidInput` for a crossing curve.
pub fn validate_linear_sweep_profile(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
) -> Result<()> {
    // A profile crossing itself remains crossed at every translated section.
    // Reuse the definition-based curve solver; a closed profile's seam is allowed.
    // A line, circle or arc cannot cross itself, so only other curves pay for the solve.
    for curve in curves_to_sweep
        .iter()
        .flatten()
        .filter(|c| !matches!(c.kind(), CurveKind::Line(_) | CurveKind::Ellipse(_)))
    {
        let interval = curve.natural_interval();
        let intersections = curve.global_curve_self_intersect::<ProfileCurve>(
            k,
            &interval,
            ZONE_TOL_3D,
            None,
            None,
        )?;
        for solution in intersections.as_slice() {
            let first = solution.start.param(0)?;
            let second = solution.start.param(1)?;
            let seam = interval
                .is_value_on_boundary(first, interval.length().abs() * 1e-8)
                .0
                && interval
                    .is_value_on_boundary(second, interval.length().abs() * 1e-8)
                    .0;
            if !seam {
                return Err(SolidError::invalid_input(
                    OP_SWEEP,
                    "the profile curve crosses itself, so its linear sweep would self-intersect",
                ));
            }
        }
    }
    Ok(())
}

/// Builds a linear sweep of a profile already checked by
/// [`validate_linear_sweep_profile`], possibly carried by a rigid motion.
/// Callers must validate the profile once before using this entry point.
///
/// # Errors
/// Returns the same copy and construction errors as [`create_linear_sweep`].
pub fn create_linear_sweep_prevalidated(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    sweep_dir: Vec3,
    sweep_dist: f64,
    cap_ends: bool,
) -> Result<Brep> {
    // Sweep copies of the inputs: CreateLinearSweep consumes the curves.
    let sweep = |k: &mut Kernel, curve_copies: Vec<Curve>, close: bool| {
        let mut curve_copies: Vec<Option<Curve>> = curve_copies.into_iter().map(Some).collect();
        build(k, |pc, model| {
            pc.create_repeated_linear_sweep(
                model,
                PrimitiveModel::MAIN,
                &mut curve_copies,
                sweep_dir,
                sweep_dist,
                repeated(1, cap_ends || close),
            )
        })
    };
    unless_crossed(k, curves_to_sweep, cap_ends, sweep, solid)
}

/// A linear sweep with its far cap placed independently of the start cap.
/// Both profiles describe the same loops, translated by `sweep_dir * sweep_dist`.
/// This retains the ordinary sweep's topology order without subtracting and adding
/// a distant start level to recover a nearby end level.
pub(crate) fn create_linear_sweep_to_cap(
    k: &mut Kernel,
    profiles: (Vec<Curve>, Vec<Curve>),
    sweep_dir: Vec3,
    sweep_dist: f64,
) -> Result<Brep> {
    build(k, |pc, model| {
        pc.create_linear_sweep_between_profiles(
            model,
            PrimitiveModel::MAIN,
            profiles,
            sweep_dir,
            sweep_dist,
        )
    })
}

/// The solid swept by revolving `curves_to_sweep` about the axis through `base_pt`
/// along `axis` by `angle_deg` degrees (`SmApiCreateRotationalSweep`): one
/// repetition, capped at both ends with `cap_ends`. The caller's curves are copied,
/// never changed.
///
/// # Errors
///
/// `InvalidInput` for a `None` curve; the error of a failing curve copy;
/// [`SolidError::Unported`] otherwise (`SmPrimitiveCreation::CreateRotationalSweep`).
pub fn create_rotational_sweep(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    base_pt: Point3,
    axis: Vec3,
    angle_deg: f64,
    cap_ends: bool,
) -> Result<Brep> {
    rotational_sweep(k, curves_to_sweep, base_pt, axis, angle_deg, cap_ends, None)
}

/// [`create_rotational_sweep`] for one arc of a closed path of lines and arcs
///. `feature_scale` is that arc's radius. A plain revolve does not call this.
///
/// # Errors
///
/// Those of [`create_rotational_sweep`].
pub(crate) fn create_rotational_sweep_at_scale(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    base_pt: Point3,
    axis: Vec3,
    angle_deg: f64,
    cap_ends: bool,
    feature_scale: f64,
) -> Result<Brep> {
    rotational_sweep(
        k,
        curves_to_sweep,
        base_pt,
        axis,
        angle_deg,
        cap_ends,
        Some(feature_scale),
    )
}

fn rotational_sweep(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    base_pt: Point3,
    axis: Vec3,
    angle_deg: f64,
    cap_ends: bool,
    feature_scale: Option<f64>,
) -> Result<Brep> {
    crate::profile::profile_scope!(k, "sweep::rotational");
    // Sweep copies of the inputs: CreateRotationalSweep consumes the curves.
    let sweep = |k: &mut Kernel, curve_copies: Vec<Curve>, close: bool| {
        // The primitive's full-turn dispatch precedes its partial-turn axis checks.
        // A crossing axial section otherwise becomes an annulus, silently losing its centre.
        if angle_deg.is_finite() && angle_deg.abs() >= 359.99999 {
            let axis = if angle_deg < 0.0 { -axis } else { axis };
            super::screw::refuse_overlapping_revolution(&curve_copies, base_pt, axis)?;
        }

        let mut curve_copies: Vec<Option<Curve>> = curve_copies.into_iter().map(Some).collect();
        build(k, |pc, model| match feature_scale {
            Some(scale) => pc.create_partial_rotational_sweep_at_scale(
                model,
                PrimitiveModel::MAIN,
                &mut curve_copies,
                base_pt,
                axis,
                angle_deg,
                repeated(1, cap_ends || close),
                scale,
            ),
            None => pc.create_partial_rotational_sweep(
                model,
                PrimitiveModel::MAIN,
                &mut curve_copies,
                base_pt,
                axis,
                angle_deg,
                repeated(1, cap_ends || close),
            ),
        })
    };
    unless_crossed(k, curves_to_sweep, cap_ends, sweep, solid)
}

/// The solid extruded from `curves_to_sweep` to `height` with a draft (taper)
/// angle of `angle_deg` degrees (`SmApiCreateDraftSweep`). `corner_type` selects
/// fillet corners (`true`) or linear extensions (`false`) between the offset curves;
/// `cap_ends` is `0` none, `1` at the curves, `2` at the offset, `3` both ends. The
/// curve normal is computed by the extrusion (a zero normal is passed). The caller's
/// curves are copied, never changed.
///
/// # Errors
///
/// `InvalidInput` for a `None` curve; the error of a failing curve copy;
/// [`SolidError::Unported`] otherwise (`SmBrep::SmBrep`, until the B-rep constructor is ported).
pub fn create_draft_sweep(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    height: f64,
    angle_deg: f64,
    corner_type: bool,
    cap_ends: i32,
) -> Result<Brep> {
    let corner = if corner_type {
        OffsetCornerType::FilletCorner
    } else {
        OffsetCornerType::LinearExtension
    };

    // Sweep copies of the inputs: CreateTaperExtrude consumes the curves.
    let sweep = |k: &mut Kernel, curve_copies: Vec<Curve>, close: bool| {
        // Let CreateTaperExtrude compute the normal
        let mut crv_normal = Vec3::new(0.0, 0.0, 0.0);
        build(k, |pc, model| {
            pc.create_taper_extrude(
                model,
                PrimitiveModel::MAIN,
                curve_copies,
                height,
                angle_deg,
                if close { BOTH_CAPS } else { cap_ends },
                &mut crv_normal,
                corner,
            )
        })
    };
    unless_crossed(k, curves_to_sweep, cap_ends == BOTH_CAPS, sweep, solid)
}

/// The pipe of radius `pipe_radius` swept along `path_curve`
/// (`SmApiCreatePipeSweep`), capped at both ends with `cap_ends`; not
/// translational.
///
/// # Errors
///
/// `InvalidInput` for no path curve, a radius `<= 0` (a NaN radius passes, as
/// upstream), or a radius found to reach the centre of a bend in the path
/// ([`bend_found_within`]; not upstream, which builds that pipe with its wall folded
/// through itself, WR-774); [`SolidError::Unported`] otherwise
/// (`SmBrep::SmBrep`, until the B-rep constructor is ported).
pub fn create_pipe_sweep(
    k: &mut Kernel,
    pipe_radius: f64,
    path_curve: Option<&Curve>,
    cap_ends: bool,
) -> Result<Brep> {
    crate::profile::profile_scope!(k, "sweep::pipe");
    let Some(path_curve) = path_curve else {
        return Err(SolidError::invalid_input(OP_PIPE, "no path curve"));
    };
    if pipe_radius <= 0.0 {
        return Err(SolidError::invalid_input(OP_PIPE, "pipe radius <= 0"));
    }

    let path = bspline_of(path_curve, OP_PIPE)?;
    // Refusal only: a bend found refuses the pipe; none found proves nothing, and the pipe
    // is built unchecked, as upstream builds it (definitions-and-certificates.md §7.6).
    if bend_found_within(&path, pipe_radius).is_some() {
        return Err(SolidError::invalid_input(
            OP_PIPE,
            "the pipe radius reaches the centre of a bend in the path, so the pipe's wall \
             would fold through itself",
        ));
    }
    let approx_tol = 0.0;
    let translational_sweep = false;
    build(k, |pc, model| {
        let (mut start, mut side, mut end) = (Vec::new(), Vec::new(), Vec::new());
        pc.create_pipe_sweep(
            model,
            PrimitiveModel::MAIN,
            pipe_radius,
            &path,
            approx_tol,
            cap_ends,
            translational_sweep,
            &mut start,
            &mut side,
            &mut end,
        )
    })
}

/// The samples per knot span, both span ends included, at which [`bend_found_within`]
/// looks for a bend tighter than a pipe. A span is one polynomial or rational piece, whose
/// curvature rises and falls only a few times, so 16 samples find a bend well inside the
/// pipe at a cost that is small beside the sweep itself. A bend tighter than the pipe that
/// lies between two samples is not found, and that pipe is built as before.
const PIPE_BEND_SAMPLES_PER_SPAN: u32 = 16;

/// A parameter at which `path` bends with a radius of at most `radius`, that is, with
/// curvature at least `1 / radius`, if one is found. A pipe of that radius folds its wall
/// through itself on the inside of such a bend: the circles of neighbouring sections cross
/// there, so the swept surface is singular (Maekawa, Patrikalakis, Sakkalis and Yu,
/// "Analysis and applications of pipe surfaces", CAGD 15(5), 1998).
///
/// **Refusal only.** The path's curvature is evaluated at [`PIPE_BEND_SAMPLES_PER_SPAN`]
/// samples per knot span. A `Some` is proved by the sample that found the bend, so it may
/// refuse a pipe. A `None` proves nothing: it is not a certificate that the path bends no
/// tighter than `radius` anywhere (definitions-and-certificates.md §7.6, "a check at sample
/// points proves nothing"), and no caller may accept a construction on it. A certified
/// check, a lower bound on the radius of curvature over each knot span enclosed on the
/// Bernstein form of the curvature's numerator and denominator, is open work (#15038).
/// A sample whose curvature cannot be computed (a zero-length tangent) proves nothing and
/// is skipped. A pipe that crosses itself between distant parts of its path is not looked
/// for here.
fn bend_found_within(path: &BSplineCurve, radius: f64) -> Option<f64> {
    let nurb = path.nurb.as_ref()?;
    // A clamped curve's spans run between knots[degree] and knots[n + 1].
    let span_knots = nurb.knots().get(nurb.degree()..=nurb.n() + 1)?;
    let reaches = |u: f64, side: Side| {
        nurb.eval_curvature(u, side, false)
            .is_ok_and(|c| c.kappa * radius >= 1.0)
    };
    span_knots.windows(2).find_map(|ends| {
        let &[start, end] = ends else {
            return None;
        };
        // A repeated knot spans nothing.
        if end <= start {
            return None;
        }
        (0..=PIPE_BEND_SAMPLES_PER_SPAN).find_map(|i| {
            let at = f64::from(i) / f64::from(PIPE_BEND_SAMPLES_PER_SPAN);
            // At its end knot a span is evaluated from its own side, not the next span's.
            let side = if i == PIPE_BEND_SAMPLES_PER_SPAN {
                Side::Right
            } else {
                Side::Left
            };
            let u = start + at * (end - start);
            reaches(u, side).then_some(u)
        })
    })
}

/// The solid swept by the profile boundary `profile_curves` along the ordered,
/// endpoint-connected planar path `path_curves` (`SmApiCreateSweepAlongPlanarPath`).
/// `move_profile` anchors the profile center (`true`) or its first point (`false`)
/// at the path start; `cap_ends` is `0` none, `1` profile/start, `2` far end, `3`
/// both (ignored for a closed path). The inputs are not changed.
///
/// # Errors
///
/// `InvalidInput` for no profile or path curve or `cap_ends` outside `0..=3`;
/// [`SolidError::Unported`] otherwise
/// (`SmBrep::SmBrep`, until the B-rep constructor is ported).
pub fn create_sweep_along_planar_path(
    k: &mut Kernel,
    profile_curves: &[&Curve],
    path_curves: &[&Curve],
    move_profile: bool,
    cap_ends: i32,
) -> Result<Brep> {
    if profile_curves.is_empty() || path_curves.is_empty() {
        return Err(SolidError::invalid_input(
            OP_PLANAR_PATH,
            "no profile or path curves",
        ));
    }
    if !(0..=3).contains(&cap_ends) {
        return Err(SolidError::invalid_input(
            OP_PLANAR_PATH,
            "cap selector outside 0..=3",
        ));
    }

    let tol = ZONE_TOL_3D;
    let cap_start = (cap_ends & 1) != 0;
    let cap_end = (cap_ends & 2) != 0;

    let profiles: Vec<Curve> = profile_curves.iter().map(|c| (*c).clone()).collect();
    let paths: Vec<Curve> = path_curves.iter().map(|c| (*c).clone()).collect();
    // The static entry point makes its own B-rep in the context of the model's.
    let (_, mut result) = PrimitiveModel::build_new(k, |_, model| {
        let id = PrimitiveCreation::create_sweep_along_planar_path(
            model,
            PrimitiveModel::MAIN,
            &profiles,
            &paths,
            tol,
            cap_start,
            cap_end,
            move_profile,
        )?;
        model.take_brep(id)
    })?;
    // (not upstream: the port's cached topology fields, true for the caller)
    result.refresh_cached_topology();
    Ok(result)
}

/// The solid swept by `profile_curves` along `path_curve`, scaled as
/// `scale_curve` relative to `scale_reference` when given, with `options` (`None`:
/// the defaults) (`SmApiCreateCurveSweep`). The kernel sweeps copies of the
/// profile; `None` profile entries are passed on (upstream skips them).
///
/// # Errors
///
/// `InvalidInput` for an empty profile or no path curve; [`SolidError::Unported`]
/// otherwise (`SmPrimitiveCreation::CreateCurveSweep`).
pub fn create_curve_sweep(
    k: &mut Kernel,
    profile_curves: &[Option<&Curve>],
    path_curve: Option<&Curve>,
    scale_reference: Option<&Curve>,
    scale_curve: Option<&Curve>,
    options: Option<&SweepOptions>,
) -> Result<CurveSweep> {
    crate::profile::profile_scope!(k, "sweep::curve");
    let Some(path_curve) = path_curve.filter(|_| !profile_curves.is_empty()) else {
        return Err(SolidError::invalid_input(
            OP_CURVE_SWEEP,
            "no profile curves or no path curve",
        ));
    };

    let options = options.copied().unwrap_or_default();

    let approx_tol = ZONE_TOL_3D;
    let path = bspline_of(path_curve, OP_CURVE_SWEEP)?;
    let scale = scale_curve
        .map(|c| bspline_of(c, OP_CURVE_SWEEP))
        .transpose()?;
    let profiles: Vec<Option<Curve>> = profile_curves.iter().map(|c| c.cloned()).collect();
    curve_sweep(k, |pc, model, faces| {
        pc.create_curve_sweep(
            model,
            PrimitiveModel::MAIN,
            &profiles,
            &path,
            scale_reference,
            scale.as_ref(),
            approx_tol,
            options,
            true,
            &mut faces.0,
            &mut faces.1,
            &mut faces.2,
        )
    })
}

/// [`create_curve_sweep`] that also says where it placed the profile
/// (`SmApiCreateCurveSweep` with the SolidCraft fork's `pOptPlacements`,
/// tangency-labs/smlib 5d3939e, WR-523, #1450): the rigid motions carrying the profile
/// curves as given onto the first, middle and last sections the sweep placed. Each
/// placement maps the global system onto the motion's image (`transform_point` of a
/// profile point is that point on the section). The solid and faces are the same as
/// [`create_curve_sweep`]'s.
///
/// # Errors
///
/// Those of [`create_curve_sweep`]; `InvalidInput` with a scale curve (a scaled
/// sweep's sections are no rigid images of the profile).
pub fn create_curve_sweep_with_placements(
    k: &mut Kernel,
    profile_curves: &[Option<&Curve>],
    path_curve: Option<&Curve>,
    scale_reference: Option<&Curve>,
    scale_curve: Option<&Curve>,
    options: Option<&SweepOptions>,
) -> Result<PlacedCurveSweep> {
    let Some(path_curve) = path_curve.filter(|_| !profile_curves.is_empty()) else {
        return Err(SolidError::invalid_input(
            OP_CURVE_SWEEP,
            "no profile curves or no path curve",
        ));
    };

    let options = options.copied().unwrap_or_default();

    let approx_tol = ZONE_TOL_3D;
    let path = bspline_of(path_curve, OP_CURVE_SWEEP)?;
    let scale = scale_curve
        .map(|c| bspline_of(c, OP_CURVE_SWEEP))
        .transpose()?;
    let profiles: Vec<Option<Curve>> = profile_curves.iter().map(|c| c.cloned()).collect();
    let (sweep, placements) = curve_sweep_with(k, |pc, model, faces| {
        pc.create_curve_sweep_with_placements(
            model,
            PrimitiveModel::MAIN,
            &profiles,
            &path,
            scale_reference,
            scale.as_ref(),
            approx_tol,
            options,
            true,
            &mut faces.0,
            &mut faces.1,
            &mut faces.2,
        )
    })?;
    Ok(PlacedCurveSweep { sweep, placements })
}

/// The solid swept by the boundaries of `faces` (each with its B-rep) along
/// `path_curve` (`SmApiCreateCurveSweepFromFaces`), scaled and optioned as
/// [`create_curve_sweep`]. The faces and their curves are not changed.
///
/// Only the faces' edge curves are swept, so the result is closed into a solid only
/// with [`SweepOptions::cap_ends`] set (upstream `bCapEndsArg`, default false). With
/// `options` `None` or uncapped, as upstream, a box face swept along a straight path
/// gives the open tube of its 4 side faces (no start or end face, volume 0); capped,
/// the 6-face prism.
///
/// # Errors
///
/// `InvalidInput` for no faces or no path curve; those of
/// `SmPrimitiveCreation::CreateCurveSweepFromFaces`.
pub fn create_curve_sweep_from_faces(
    k: &mut Kernel,
    faces: &[(&Brep, FaceId)],
    path_curve: Option<&Curve>,
    scale_reference: Option<&Curve>,
    scale_curve: Option<&Curve>,
    options: Option<&SweepOptions>,
) -> Result<CurveSweep> {
    let Some(path_curve) = path_curve.filter(|_| !faces.is_empty()) else {
        return Err(SolidError::invalid_input(
            OP_FROM_FACES,
            "no faces or no path curve",
        ));
    };

    let options = options.copied().unwrap_or_default();

    let approx_tol = ZONE_TOL_3D;
    let (path, scale_reference, scale) =
        sweep_curves(path_curve, scale_reference, scale_curve, OP_FROM_FACES)?;
    curve_sweep(k, |pc, model, out| {
        let input = model.add_owner_breps(faces)?;
        pc.create_curve_sweep_from_faces(
            model,
            PrimitiveModel::MAIN,
            &input,
            &path,
            scale_reference.as_ref(),
            scale.as_ref(),
            approx_tol,
            options,
            &mut out.0,
            &mut out.1,
            &mut out.2,
        )
    })
}

/// The solid swept by the curves of `edges` (each with its B-rep) along
/// `path_curve` (`SmApiCreateCurveSweepFromEdges`), scaled and optioned as
/// [`create_curve_sweep`]. The edges and their curves are not changed.
///
/// # Errors
///
/// `InvalidInput` for no edges or no path curve; those of
/// `SmPrimitiveCreation::CreateCurveSweepFromEdges`.
pub fn create_curve_sweep_from_edges(
    k: &mut Kernel,
    edges: &[(&Brep, EdgeId)],
    path_curve: Option<&Curve>,
    scale_reference: Option<&Curve>,
    scale_curve: Option<&Curve>,
    options: Option<&SweepOptions>,
) -> Result<CurveSweep> {
    let Some(path_curve) = path_curve.filter(|_| !edges.is_empty()) else {
        return Err(SolidError::invalid_input(
            OP_FROM_EDGES,
            "no edges or no path curve",
        ));
    };

    let options = options.copied().unwrap_or_default();

    let approx_tol = ZONE_TOL_3D;
    let (path, scale_reference, scale) =
        sweep_curves(path_curve, scale_reference, scale_curve, OP_FROM_EDGES)?;
    curve_sweep(k, |pc, model, out| {
        let input = model.add_owner_breps(edges)?;
        pc.create_curve_sweep_from_edges(
            model,
            PrimitiveModel::MAIN,
            &input,
            &path,
            scale_reference.as_ref(),
            scale.as_ref(),
            approx_tol,
            options,
            &mut out.0,
            &mut out.1,
            &mut out.2,
        )
    })
}

/// The solid extruded from `curves` to `height` with a draft angle of
/// `draft_angle_deg` degrees (`SmApiCreateTaperExtrude`). `end_caps` is `0` none,
/// `1` at the curves, `2` at the offset, `3` both; `fillet_corner` selects fillet
/// corners over linear extensions. The curve normal is computed by the extrusion.
/// The caller's curves are copied, never changed.
///
/// As in the C++ code, only the sign of `draft_angle_deg` picks the side (positive
/// inner, negative outer) and the in-plane offset is `|height * tan(|draft_angle_deg|)|`,
/// so an angle over 90 does not give the outer draft the C++ header promises. The
/// curves must form one chain (`DOC-5`).
///
/// # Errors
///
/// `InvalidInput` for no curves or a `None` curve, or for a refused tangent corner
/// (WR-521; [`create_taper_extrude_with_corner`] reports why and where); the error of a failing curve copy; [`SolidError::Unported`]
/// otherwise (`SmBrep::SmBrep`, until the B-rep constructor is ported).
pub fn create_taper_extrude(
    k: &mut Kernel,
    curves: &[Option<&Curve>],
    height: f64,
    draft_angle_deg: f64,
    end_caps: i32,
    fillet_corner: bool,
) -> Result<Brep> {
    let corner = if fillet_corner {
        OffsetCornerType::FilletCorner
    } else {
        OffsetCornerType::LinearExtension
    };
    match create_taper_extrude_with_corner(k, curves, height, draft_angle_deg, end_caps, corner)? {
        TaperExtrude::Solid(brep) => Ok(brep),
        TaperExtrude::Refused(_) => {
            Err(SolidError::invalid_input(OP_TAPER, "draft corner refused"))
        }
    }
}

/// [`create_taper_extrude`] with the corner rule as an argument and a refused corner
/// as part of the result (SolidCraft change, tangency-labs/smlib 54148db: the fork's
/// `SmApiCreateTaperExtrude(..., eCorner, rpResult, pOptRefusal, pOptRefusedCorner)`).
///
/// - [`OffsetCornerType::LinearExtension`]: tangent lines across a corner's gap; a
///   profile of lines and circular arcs with a sharp corner continues its walls as their
///   tangent planes instead (two lines meet at a corner edge, WR-521) and may be refused.
/// - [`OffsetCornerType::FilletCorner`]: an arc about the corner.
/// - [`OffsetCornerType::CurveExtension`]: each wall continues as itself (a line's
///   plane, an arc's cone) to meet its neighbour along their exact seam; a profile with
///   a curve that is neither a line nor an arc is refused at a sharp corner
///   ([`TaperCornerRefusal::NotExact`]), and so is a corner whose walls do not meet or
///   a wall that cannot close before the far end (a section that shrinks to one point,
///   a pyramid's apex or a ridge's end, closes there). Without a sharp corner it is
///   `LinearExtension`.
/// - [`OffsetCornerType::LinearChamfer`]: as the C++ passes it on to the offsetter.
///
/// # Errors
///
/// As [`create_taper_extrude`], except a refusal, which is
/// [`TaperExtrude::Refused`].
pub fn create_taper_extrude_with_corner(
    k: &mut Kernel,
    curves: &[Option<&Curve>],
    height: f64,
    draft_angle_deg: f64,
    end_caps: i32,
    corner: OffsetCornerType,
) -> Result<TaperExtrude> {
    create_taper_extrude_along(
        k,
        curves,
        Vec3::ZERO,
        height,
        draft_angle_deg,
        end_caps,
        corner,
    )
}

/// [`create_taper_extrude_with_corner`] along a given unit `normal` of the profile's plane
/// (not upstream, #29562): the extrusion rises `height` along it. With the zero vector the
/// normal is worked out from the curves, as upstream does, and one within about 11.5° of
/// ±Z (a z over 0.98) is snapped to ±Z there, so a profile on a plane tilted less than
/// that rises straight up. A caller that knows the plane gives its normal, which is taken
/// as it is (the curves are reversed when they run the other way round it), except that one
/// within the kernel's angular zero of ±Z ([`crate::math::EFF_ZERO_RAD`]) is ±Z, as a
/// normal along it to rounding is.
///
/// # Errors
///
/// `InvalidInput` for a normal with a component that is not finite; else as
/// [`create_taper_extrude_with_corner`].
pub fn create_taper_extrude_along(
    k: &mut Kernel,
    curves: &[Option<&Curve>],
    normal: Vec3,
    height: f64,
    draft_angle_deg: f64,
    end_caps: i32,
    corner: OffsetCornerType,
) -> Result<TaperExtrude> {
    create_taper_extrude_matching(
        k,
        curves,
        normal,
        height,
        draft_angle_deg,
        end_caps,
        corner,
        EdgeMatching::Wide,
    )
}

/// [`create_taper_extrude_along`] with the way the edges of exact walls are matched as an
/// argument (not upstream, #32256; [`EdgeMatching`]).
///
/// # Errors
///
/// As [`create_taper_extrude_along`].
pub fn create_taper_extrude_matching(
    k: &mut Kernel,
    curves: &[Option<&Curve>],
    normal: Vec3,
    height: f64,
    draft_angle_deg: f64,
    end_caps: i32,
    corner: OffsetCornerType,
    matching: EdgeMatching,
) -> Result<TaperExtrude> {
    if curves.is_empty() {
        return Err(SolidError::invalid_input(OP_TAPER, "no curves"));
    }
    if ![normal.x, normal.y, normal.z].iter().all(|x| x.is_finite()) {
        return Err(SolidError::invalid_input(
            OP_TAPER,
            "a normal that is not finite",
        ));
    }

    // Sweep copies of the inputs: CreateTaperExtrude consumes the curves.
    let sweep = |k: &mut Kernel, curve_copies: Vec<Curve>, close: bool| {
        let end_caps = if close { BOTH_CAPS } else { end_caps };
        taper_extrude(
            k,
            curve_copies,
            normal,
            height,
            draft_angle_deg,
            end_caps,
            corner,
            matching,
        )
    };
    unless_crossed(k, curves, end_caps == BOTH_CAPS, sweep, |r| match r {
        TaperExtrude::Solid(brep) => Some(brep),
        TaperExtrude::Refused(_) => None,
    })
}

/// [`create_taper_extrude_matching`] of curves it consumes.
#[allow(clippy::too_many_arguments)]
fn taper_extrude(
    k: &mut Kernel,
    curve_copies: Vec<Curve>,
    normal: Vec3,
    height: f64,
    draft_angle_deg: f64,
    end_caps: i32,
    corner: OffsetCornerType,
    matching: EdgeMatching,
) -> Result<TaperExtrude> {
    // Not upstream (#30493): the taper extrusion makes a line's wall a plane and an arc's a
    // cone only for a profile square to ±Z. Off it, even 1e-6 rad (within the snap below), it
    // fits B-splines to the walls, whose seams can fail the check (a 2° draft of a rounded
    // rectangle 1e-4 rad off XY: vertex gaps of 8.4e-5 against 2e-5) or stall a shell of the
    // result. A drafted profile with any other given normal is moved rigidly to stand square to +Z on
    // z = 0, extruded there, and the solid moved back: its walls stay the planes and cones
    // they are on XY.
    // Only a draft: without one the walls are those of a straight sweep on any plane, and
    // main's results (a plain extrude on XZ, a blend's sliver and slab extrudes) stay as
    // they were, to the bit.
    let given = normal;
    let off_z = draft_angle_deg != 0.0 && (normal.x != 0.0 || normal.y != 0.0);
    let mut normal = if normal != Vec3::ZERO
        && crate::math::det::hypot(normal.x, normal.y) <= crate::math::EFF_ZERO_RAD
    {
        Vec3::new(0.0, 0.0, normal.z.signum())
    } else {
        normal
    };
    let curve_copies = if off_z {
        match square_to_z(k, curve_copies, given)? {
            Squared::Moved(curves, frame) => {
                let mut z = Vec3::new(0.0, 0.0, 1.0);
                let (brep, refusal) = PrimitiveModel::build_new(k, |pc, model| {
                    pc.create_taper_extrude_matching(
                        model,
                        PrimitiveModel::MAIN,
                        curves,
                        height,
                        draft_angle_deg,
                        end_caps,
                        &mut z,
                        corner,
                        matching,
                    )
                })?;
                if let Some(mut refusal) = refusal {
                    refusal.corner = frame.transform_point(refusal.corner);
                    return Ok(TaperExtrude::Refused(refusal));
                }
                let mut brep = brep;
                crate::topology::brep::p5::transform(k, &mut brep, &frame, None, false)?;
                brep.refresh_cached_topology();
                return Ok(TaperExtrude::Solid(brep));
            }
            Squared::AsGiven(curves) => curves,
        }
    } else {
        curve_copies
    };
    let (mut brep, refusal) = PrimitiveModel::build_new(k, |pc, model| {
        pc.create_taper_extrude_matching(
            model,
            PrimitiveModel::MAIN,
            curve_copies,
            height,
            draft_angle_deg,
            end_caps,
            &mut normal,
            corner,
            matching,
        )
    })?;
    if let Some(refusal) = refusal {
        return Ok(TaperExtrude::Refused(refusal));
    }
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(TaperExtrude::Solid(brep))
}

/// A profile for [`create_taper_extrude_along`], moved square to +Z or as it was given.
enum Squared {
    /// The curves moved rigidly so the normal is +Z and the first curve starts at the
    /// origin, and the placement that moves them (and what is built from them) back.
    Moved(Vec<Curve>, Axis2Placement),
    /// Curves one of which has no rigid move of its own
    /// ([`Curve::transforms_by_itself`]), as they were.
    AsGiven(Vec<Curve>),
}

/// `curves` (a profile with the non-zero `normal`) moved rigidly onto z = 0 with `normal`
/// along +Z, about the first curve's start (#30493). The frame is orthonormal and
/// right-handed, made from the normal alone (Duff et al., "Building an Orthonormal Basis,
/// Revisited", 2017: no branch but the sign of z, no transcendental), so the same normal
/// gives the same frame on every platform.
///
/// # Errors
///
/// `InvalidInput` for a normal without a usable length; those of [`Curve::ends`] and
/// [`Curve::transform`].
fn square_to_z(k: &Kernel, mut curves: Vec<Curve>, normal: Vec3) -> Result<Squared> {
    if !curves.iter().all(Curve::transforms_by_itself) {
        return Ok(Squared::AsGiven(curves));
    }
    let length = normal.length();
    if !(length.is_finite() && length > 0.0) {
        return Err(SolidError::invalid_input(
            OP_TAPER,
            "a normal without a usable length",
        ));
    }
    let n = normal / length;
    let sign = 1f64.copysign(n.z);
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    let x = Vec3::new(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x);
    let y = Vec3::new(b, sign + n.y * n.y * a, -n.y);
    let Some(first) = curves.first() else {
        return Err(SolidError::invalid_input(OP_TAPER, "no curves"));
    };
    let o = first.ends(k)?.start;
    // Back: q ↦ o + x q.x + y q.y + (x × y) q.z, x × y being n; there: its inverse.
    let back = Axis2Placement::from_stored(o, x, y);
    let there = back.invert();
    for c in &mut curves {
        c.transform(k, &there, None)?;
    }
    Ok(Squared::Moved(curves, back))
}

/// The solid swept by `curves_to_sweep` along `sweep_dir` over `sweep_dist`,
/// repeated end to end `repetitions` times (`SmApiCreateLinearSweepWithRepetitions`).
/// The caller's curves are copied, never changed.
///
/// # Errors
///
/// `InvalidInput` for no curves or a `None` curve; the error of a failing curve
/// copy; [`SolidError::Unported`] otherwise
/// (`SmPrimitiveCreation::CreateLinearSweep`).
pub fn create_linear_sweep_with_repetitions(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    sweep_dir: Vec3,
    sweep_dist: f64,
    repetitions: u64,
    cap_ends: bool,
) -> Result<Brep> {
    if curves_to_sweep.is_empty() {
        return Err(SolidError::invalid_input(OP_LINEAR_REPS, "no curves"));
    }

    // Sweep copies of the inputs: CreateLinearSweep consumes the curves.
    let sweep = |k: &mut Kernel, curve_copies: Vec<Curve>, close: bool| {
        let mut curve_copies: Vec<Option<Curve>> = curve_copies.into_iter().map(Some).collect();
        build(k, |pc, model| {
            pc.create_repeated_linear_sweep(
                model,
                PrimitiveModel::MAIN,
                &mut curve_copies,
                sweep_dir,
                sweep_dist,
                repeated(repetitions, cap_ends || close),
            )
        })
    };
    unless_crossed(k, curves_to_sweep, cap_ends, sweep, solid)
}

/// The solid swept by revolving `curves_to_sweep` about the axis through `base_pt`
/// along `axis` by `angle_deg` degrees, repeated end to end `repetitions` times
/// (`SmApiCreateRotationalSweepWithRepetitions`). The caller's curves are copied,
/// never changed.
///
/// # Errors
///
/// `InvalidInput` for no curves or a `None` curve; the error of a failing curve
/// copy; [`SolidError::Unported`] otherwise
/// (`SmPrimitiveCreation::CreateRotationalSweep`).
pub fn create_rotational_sweep_with_repetitions(
    k: &mut Kernel,
    curves_to_sweep: &[Option<&Curve>],
    base_pt: Point3,
    axis: Vec3,
    angle_deg: f64,
    repetitions: u64,
    cap_ends: bool,
) -> Result<Brep> {
    if curves_to_sweep.is_empty() {
        return Err(SolidError::invalid_input(OP_ROTATIONAL_REPS, "no curves"));
    }

    // Sweep copies of the inputs: CreateRotationalSweep consumes the curves.
    let sweep = |k: &mut Kernel, curve_copies: Vec<Curve>, close: bool| {
        if angle_deg.is_finite() && angle_deg.abs() >= 359.99999 {
            let axis = if angle_deg < 0.0 { -axis } else { axis };
            super::screw::refuse_overlapping_revolution(&curve_copies, base_pt, axis)?;
        }

        let mut curve_copies: Vec<Option<Curve>> = curve_copies.into_iter().map(Some).collect();
        build(k, |pc, model| {
            pc.create_partial_rotational_sweep(
                model,
                PrimitiveModel::MAIN,
                &mut curve_copies,
                base_pt,
                axis,
                angle_deg,
                repeated(repetitions, cap_ends || close),
            )
        })
    };
    unless_crossed(k, curves_to_sweep, cap_ends, sweep, solid)
}

/// `nRepetitions` and `bCapEnds` with `bTestContinuity` at its default, `TRUE`.
fn repeated(repetitions: u64, cap_ends: bool) -> RepeatedSweepOptions {
    RepeatedSweepOptions {
        repetitions,
        cap_ends,
        test_continuity: true,
    }
}

/// The topology a non-manifold sweep sweeps one dimension higher (`pOptFaces`,
/// `pOptEdges`, `pOptVertices`): ids into the swept B-rep. `None` is a `NULL` array and a
/// `None` entry a `NULL` handle; with all three arrays `None` the whole B-rep is swept.
#[derive(Debug, Clone, Copy, Default)]
pub struct SweepSelection<'a> {
    /// Faces to sweep into solids.
    pub faces: Option<&'a [Option<FaceId>]>,
    /// Edges to sweep into faces.
    pub edges: Option<&'a [Option<EdgeId>]>,
    /// Vertices to sweep into edges.
    pub vertices: Option<&'a [Option<VertexId>]>,
}

/// The `pRegionBrep` argument of the non-manifold sweeps, when not `NULL`.
#[derive(Debug, Clone, Copy)]
pub enum RegionBrep<'a> {
    /// `pRegionBrep == pBrepToSweep`.
    Swept,
    /// A B-rep other than the swept one (rejected).
    Other(&'a Brep),
}

/// `if( pRegionBrep && pRegionBrep != pBrepToSweep ) return SM_ERR_INVALID_INPUT;`
fn check_region_brep(region: Option<RegionBrep<'_>>) -> Result<()> {
    match region {
        None | Some(RegionBrep::Swept) => Ok(()),
        Some(RegionBrep::Other(_)) => Err(SolidError::invalid_input(
            OP_NON_MANIFOLD,
            "region B-rep other than the swept B-rep",
        )),
    }
}

/// Whether every entry of `selection` is live topology of `brep`
/// (`smApiSweepSelectionIsOwnedBy` of each array; a `NULL` array passes, a `NULL`
/// entry does not: `IsLiveTopologyMember(NULL)` is false).
fn selection_is_owned_by(brep: &Brep, selection: &SweepSelection<'_>) -> bool {
    fn owned<T: Copy>(brep: &Brep, list: Option<&[Option<T>]>, e: fn(T) -> EntityRef) -> bool {
        list.is_none_or(|l| l.iter().all(|x| is_live_topology_member(brep, x.map(e))))
    }
    owned(brep, selection.faces, EntityRef::Face)
        && owned(brep, selection.edges, EntityRef::Edge)
        && owned(brep, selection.vertices, EntityRef::Vertex)
}

/// The outward unit normal of face `f` of `brep` (`infinite` its infinite region), when `f`
/// is a planar face of a solid: its surface is a plane and exactly one of its face uses
/// bounds the infinite region (a sheet's face, bounded by the infinite region on both
/// sides, has no outward side). That face use's normal, the plane's normal signed by its
/// orientation, points out of the body.
fn outward_plane_normal(brep: &Brep, f: FaceId, infinite: RegionId) -> Result<Option<Vec3>> {
    let Some(SurfaceKind::Plane(plane)) = brep.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    let (Some(up), Some(mate)) = face::faceuses(brep, f)? else {
        return Ok(None);
    };
    let outside = |fu| -> Result<bool> {
        Ok(match brep.faceuse(fu)?.shell {
            Some(shell) => brep.shell(shell)?.region == Some(infinite),
            None => false,
        })
    };
    let outer = match (outside(up)?, outside(mate)?) {
        (true, false) => up,
        (false, true) => mate,
        _ => return Ok(None),
    };
    let sign = match brep.faceuse(outer)?.orientation {
        OrientType::Same => 1.0,
        OrientType::Opposite => -1.0,
        OrientType::Unknown => return Ok(None),
    };
    Ok(Some(plane.evaluate_normal() * sign))
}

/// The first of `faces` that a translation by `sweep_vec` carries into its own body (not
/// upstream, #21673), with how far, and the tolerance it was measured against.
///
/// A face is checked when it is a planar face of a solid ([`outward_plane_normal`]: a
/// sheet's face sweeps into the infinite region either way). The translation's component
/// along its outward normal is exact up to one rounding of a dot product: a component
/// below `-tolerance` moves the whole face into the body. One within the tolerance slides
/// the face in its own plane, which this check leaves to the sweep.
fn face_swept_into_body(
    brep: &Brep,
    faces: Option<&[Option<FaceId>]>,
    sweep_vec: Vec3,
) -> Result<Option<(FaceId, f64, f64)>> {
    let Some(infinite) = brep.infinite_region() else {
        // the sweep refuses a B-rep without infinite region itself
        return Ok(None);
    };
    let tolerance = brep.tolerance();
    for f in faces.unwrap_or_default().iter().flatten().copied() {
        let Some(normal) = outward_plane_normal(brep, f, infinite)? else {
            continue;
        };
        let along = sweep_vec.dot(normal);
        if along < -tolerance {
            return Ok(Some((f, -along, tolerance)));
        }
    }
    Ok(None)
}

/// The first of `edges` that a translation by `sweep_vec` carries into its own body or
/// along one of its faces (not upstream, #22068), with the larger of the translation's
/// components along its faces' outward normals, and the tolerance it was measured against.
///
/// An edge is checked when it bounds exactly two faces and both are planar faces of a
/// solid ([`outward_plane_normal`]). Near the edge the body lies on the inner side of both
/// planes where the edge is convex, and of at least one where it is concave: a translation
/// whose components along both outward normals are at most `tolerance` stays on the inner
/// side of both, so it moves the edge into the body, or (a component within the tolerance)
/// along a face, building the swept face on it. A component above the tolerance along
/// either normal leaves the body at a convex edge; at a concave edge it may still enter
/// the body, which this check leaves to the sweep.
fn edge_swept_onto_body(
    brep: &Brep,
    edges: Option<&[Option<EdgeId>]>,
    sweep_vec: Vec3,
) -> Result<Option<(EdgeId, f64, f64)>> {
    let Some(infinite) = brep.infinite_region() else {
        // the sweep refuses a B-rep without infinite region itself
        return Ok(None);
    };
    let tolerance = brep.tolerance();
    for e in edges.unwrap_or_default().iter().flatten().copied() {
        let faces = crate::query::edge::edge_faces(brep, e)?;
        let [first, second] = faces.as_slice() else {
            continue;
        };
        let (Some(n1), Some(n2)) = (
            outward_plane_normal(brep, *first, infinite)?,
            outward_plane_normal(brep, *second, infinite)?,
        ) else {
            continue;
        };
        let outward = sweep_vec.dot(n1).max(sweep_vec.dot(n2));
        if outward <= tolerance {
            return Ok(Some((e, outward, tolerance)));
        }
    }
    Ok(None)
}

/// The first of `faces` that a rotation about the axis through `base_pt` along `axis` turns
/// in its own plane (not upstream, #22068), with a bound on how far it moves a point of the
/// face out of that plane, and the tolerance it was measured against.
///
/// A face is checked when its surface is a plane (of a solid or a sheet: either sweeps no
/// volume turned in its plane). A rotation moves a point `p` by a vector `d` perpendicular
/// to the axis `a`, of length at most twice `p`'s distance `r` from the axis, so `d`'s
/// component along the plane's unit normal `n` is at most `2 r |n x a|` in size. `r` is
/// bounded by the farthest corner of the B-rep's box from `base_pt`. Where that bound is
/// within the tolerance, the whole face stays in its plane.
fn face_turned_in_its_plane(
    k: &Kernel,
    brep: &Brep,
    faces: Option<&[Option<FaceId>]>,
    base_pt: Point3,
    axis: Vec3,
) -> Result<Option<(FaceId, f64, f64)>> {
    let faces = faces.unwrap_or_default();
    if faces.iter().flatten().next().is_none() {
        return Ok(None);
    }
    let Ok(axis) = axis.unitize() else {
        // the sweep refuses a zero axis itself
        return Ok(None);
    };
    let tolerance = brep.tolerance();
    let bbox = crate::query::brep::calculate_bounding_box(
        k,
        brep,
        crate::query::brep::BoundingBoxOptions::default(),
    )?;
    let mut reach = 0.0_f64;
    for corner in 0..8_u8 {
        let at = |bit: u8| if corner & bit == 0 { 0.0 } else { 1.0 };
        reach = reach.max(bbox.evaluate(at(1), at(2), at(4)).distance(base_pt));
    }
    if !reach.is_finite() {
        return Ok(None);
    }
    for f in faces.iter().flatten().copied() {
        let Some(SurfaceKind::Plane(plane)) = brep.face(f)?.surface.as_ref().map(Surface::kind)
        else {
            continue;
        };
        let drift = 2.0 * reach * plane.evaluate_normal().cross(axis).length();
        if drift <= tolerance {
            return Ok(Some((f, drift, tolerance)));
        }
    }
    Ok(None)
}

/// `SmTopologySweep sSweep(sSweepGeom, bDoStitching, FALSE, FALSE, bDoMerge)` and
/// `DoSweep(pBrepToSweep, pBrepToSweep->GetInfiniteRegion(), pOptFaces, pOptEdges,
/// pOptVertices, NULL, NULL, NULL)` on `brep` in place.
fn non_manifold_sweep_with(
    k: &mut Kernel,
    brep: &mut Brep,
    geometry: &SweepGeometry,
    do_stitching: bool,
    do_merge: bool,
    selection: SweepSelection<'_>,
) -> Result<()> {
    const MAIN: crate::topology::BrepId = PrimitiveModel::MAIN;
    let mut sweep = TopologySweep::new(TopologySweepOptions {
        stitching: do_stitching,
        merge: do_merge,
        ..TopologySweepOptions::default()
    });
    let region = brep.infinite_region().map(|r| (MAIN, r));
    let mut targets = SweepTargets {
        faces_higher: selection
            .faces
            .map(|l| l.iter().map(|f| f.map(|f| (MAIN, f))).collect()),
        edges_higher: selection
            .edges
            .map(|l| l.iter().map(|e| e.map(|e| (MAIN, e))).collect()),
        vertices_higher: selection
            .vertices
            .map(|l| l.iter().map(|v| v.map(|v| (MAIN, v))).collect()),
        ..SweepTargets::default()
    };
    let mut model = PrimitiveModel::new(k, core::mem::take(brep));
    let result = sweep.do_sweep(&mut model, geometry, Some(MAIN), region, &mut targets);
    // The caller gets its (swept or partly edited) B-rep back, as upstream's
    // pBrepToSweep: `PrimitiveModel::delete_brep` refuses MAIN, and the sweep merges
    // MAIN only as the destination, whose B-rep a merge keeps.
    *brep = model.into_brep()?;
    // (not upstream: the port's cached topology fields, true again for the caller)
    brep.refresh_cached_topology();
    result
}

/// Sweeps the selected faces, edges and vertices of `brep` (the whole B-rep when
/// nothing is selected) along `sweep_dir` over `sweep_dist`, in place, into its
/// infinite region (`SmApiNonManifoldSweep`; `region` is `pRegionBrep`): only
/// `sweep_dir`'s direction is used. `do_stitching` stitches after the sweep; `do_merge`
/// merges the swept topology (catching self-intersections).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] (`brep` unchanged) for a [`RegionBrep::Other`] region,
/// a selection entry that is `None` or not live topology of `brep`, and for a
/// zero-length `sweep_dir`; [`SweepFailure::FaceSweptIntoBody`] (`brep` unchanged) for a
/// selected planar face of a solid the sweep carries into the body rather than into its
/// infinite region (not upstream, #21673); those of the sweep.
#[allow(clippy::too_many_arguments)] // upstream's arguments
pub fn non_manifold_sweep(
    k: &mut Kernel,
    brep: &mut Brep,
    region: Option<RegionBrep<'_>>,
    sweep_dir: Vec3,
    sweep_dist: f64,
    do_stitching: bool,
    do_merge: bool,
    selection: SweepSelection<'_>,
) -> Result<()> {
    // Only pBrepToSweep is stitched, validated and returned: another region B-rep
    // is rejected.
    check_region_brep(region)?;
    // A null, foreign or stale handle crashes or silently corrupts the B-rep below.
    if !selection_is_owned_by(brep, &selection) {
        return Err(SolidError::invalid_input(
            OP_NON_MANIFOLD,
            "selection entry not live topology of the B-rep",
        ));
    }
    let sweep_vec = sweep_dir
        .unitize()
        .map_err(|_| SolidError::invalid_input(OP_NON_MANIFOLD, "zero sweep direction"))?
        * sweep_dist;
    // (not upstream, #21673) the destination is the infinite region: a face of a solid
    // swept into the body would build a slab inside it on the body's own faces
    if let Some((face, depth, tolerance)) = face_swept_into_body(brep, selection.faces, sweep_vec)?
    {
        return Err(SolidError::sweep(
            OP_NON_MANIFOLD,
            SweepFailure::FaceSweptIntoBody {
                face,
                depth,
                tolerance,
            },
        ));
    }
    // (not upstream, #22068) an edge swept into the body or along its face builds its
    // face there, not in the infinite region
    if let Some((edge, outward, tolerance)) =
        edge_swept_onto_body(brep, selection.edges, sweep_vec)?
    {
        return Err(SolidError::sweep(
            OP_NON_MANIFOLD,
            SweepFailure::EdgeSweptOntoBody {
                edge,
                outward,
                tolerance,
            },
        ));
    }
    let translation = TranslationalSweepGeometry::new(sweep_vec);
    let geometry = SweepGeometry::Translation(translation);
    non_manifold_sweep_with(k, brep, &geometry, do_stitching, do_merge, selection)
}

/// Sweeps the selected faces, edges and vertices of `brep` (the whole B-rep when
/// nothing is selected) by `angle_deg` degrees about the axis through `base_pt` along
/// `axis`, in place (`SmApiNonManifoldRotationalSweep`, tolerance `SM_ZONE_TOL_3D`).
/// `region`, `do_stitching` and `do_merge` are those of [`non_manifold_sweep`].
///
/// # Errors
///
/// [`SolidError::InvalidInput`] (`brep` unchanged) for a [`RegionBrep::Other`] region
/// or a selection entry that is `None` or not live topology of `brep`; those of the
/// sweep.
#[allow(clippy::too_many_arguments)] // upstream's arguments
pub fn non_manifold_rotational_sweep(
    k: &mut Kernel,
    brep: &mut Brep,
    region: Option<RegionBrep<'_>>,
    base_pt: Point3,
    axis: Vec3,
    angle_deg: f64,
    do_stitching: bool,
    do_merge: bool,
    selection: SweepSelection<'_>,
) -> Result<()> {
    check_region_brep(region)?;
    if !selection_is_owned_by(brep, &selection) {
        return Err(SolidError::invalid_input(
            OP_NON_MANIFOLD,
            "selection entry not live topology of the B-rep",
        ));
    }
    // (not upstream, #22068) a face turned in its own plane sweeps no volume
    if let Some((face, drift, tolerance)) =
        face_turned_in_its_plane(k, brep, selection.faces, base_pt, axis)?
    {
        return Err(SolidError::sweep(
            OP_NON_MANIFOLD,
            SweepFailure::FaceTurnedInItsPlane {
                face,
                drift,
                tolerance,
            },
        ));
    }
    // The geometry builder requires a positive angle. Reversing the axis preserves
    // the requested motion while keeping its arc and surface orientation consistent.
    // A zero axis falls back to +Z first, so the fallback turn is the requested one.
    let axis = axis.unitize_or_z();
    let (axis, angle_deg) = if angle_deg < 0.0 {
        (-axis, -angle_deg)
    } else {
        (axis, angle_deg)
    };
    let rotation = RotationalSweepGeometry::new(base_pt, axis, angle_deg, ZONE_TOL_3D);
    let geometry = SweepGeometry::Rotation(rotation);
    non_manifold_sweep_with(k, brep, &geometry, do_stitching, do_merge, selection)
}

/// A new B-rep filled by `body` (`new SmBrep()`, `SmPrimitiveCreation`, the call).
fn build(
    k: &mut Kernel,
    body: impl FnOnce(&mut PrimitiveCreation, &mut PrimitiveModel<'_>) -> Result<()>,
) -> Result<Brep> {
    let brep = PrimitiveModel::build_new(k, body).map(|(mut brep, ())| {
        // (not upstream: the port's cached topology fields, true for the caller)
        brep.refresh_cached_topology();
        brep
    })?;
    // (not upstream, #2136 / #2372: a cancel a status-ignoring helper absorbed still
    // ends the sweep as `Cancelled`, never `Ok`)
    k.check_cancelled(OP_SWEEP)?;
    Ok(brep)
}

/// The start, side and end faces of a curve sweep.
type SweepFaces = (Vec<FaceId>, Vec<FaceId>, Vec<FaceId>);

/// A curve sweep into a new B-rep with its face lists.
fn curve_sweep(
    k: &mut Kernel,
    body: impl FnOnce(&mut PrimitiveCreation, &mut PrimitiveModel<'_>, &mut SweepFaces) -> Result<()>,
) -> Result<CurveSweep> {
    curve_sweep_with(k, body).map(|(sweep, ())| sweep)
}

/// [`curve_sweep`] whose `body` also returns a value.
fn curve_sweep_with<R>(
    k: &mut Kernel,
    body: impl FnOnce(&mut PrimitiveCreation, &mut PrimitiveModel<'_>, &mut SweepFaces) -> Result<R>,
) -> Result<(CurveSweep, R)> {
    let (mut brep, ((start_faces, side_faces, end_faces), extra)) =
        PrimitiveModel::build_new(k, |pc, model| {
            let mut faces = SweepFaces::default();
            let extra = body(pc, model, &mut faces)?;
            Ok((faces, extra))
        })?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    // (not upstream, #2136 / #2372: as in `build`)
    k.check_cancelled(OP_SWEEP)?;
    Ok((
        CurveSweep {
            brep,
            start_faces,
            side_faces,
            end_faces,
        },
        extra,
    ))
}

/// The `SmBSplineCurve` a path or scale curve is (upstream's parameter type): a
/// B-spline, or the B-spline part of a line or conic derived from it.
fn bspline_of(curve: &Curve, op: &'static str) -> Result<BSplineCurve> {
    match curve.clone().into_kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Line(l) => Ok(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Ok(e.base().clone()),
        CurveKind::Hyperbola(h) => Ok(h.base().clone()),
        CurveKind::Parabola(p) => Ok(p.base().clone()),
        _ => Err(SolidError::invalid_input(
            op,
            "curve is not an SmBSplineCurve",
        )),
    }
}

/// The path, scale-reference and scale curves of a face or edge curve sweep as
/// `SmBSplineCurve`s.
fn sweep_curves(
    path: &Curve,
    scale_reference: Option<&Curve>,
    scale: Option<&Curve>,
    op: &'static str,
) -> Result<(BSplineCurve, Option<BSplineCurve>, Option<BSplineCurve>)> {
    Ok((
        bspline_of(path, op)?,
        scale_reference.map(|c| bspline_of(c, op)).transpose()?,
        scale.map(|c| bspline_of(c, op)).transpose()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::hermite_curve::HermiteCurve;
    use crate::error::curve::{BaseCurveMethod, CurveFailure};
    use crate::error::topology::TopologyFailure;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::geom_utility::p2::ContinuityType;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::p1::BSplineCurveForm;
    use crate::primitive::api_curves;

    #[test]
    fn issue_33727_crossing_profile_is_refused() {
        let mut k = Kernel::default();
        // x(t)=14t³-21t²+9t, y(t)=9t(1-t). The distinct roots
        // t=(1 ± sqrt(3/7))/2 both map to (1, 9/7).
        let profile = Curve::from(
            api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
                points: &[
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(3.0, 3.0, 0.0),
                    Point3::new(-1.0, 3.0, 0.0),
                    Point3::new(2.0, 0.0, 0.0),
                ],
                knots: &[0.0, 1.0],
                knot_multiplicities: &[4, 4],
                weights: None,
                degree: 3,
                form: BSplineCurveForm::Unspecified,
            })
            .unwrap(),
        );
        let refs = [Some(&profile)];
        let result = CheckedLinearSweepProfile::check(&mut k, &refs).and_then(|checked| {
            checked.sweep(
                &mut k,
                &[Some(&profile)],
                Vec3::new(0.0, 0.0, 1.0),
                3.0,
                false,
            )
        });
        let error = result.expect_err("a crossing profile sweeps a crossing sheet");
        assert!(
            error.to_string().contains("profile curve crosses itself"),
            "{error}"
        );
    }

    /// A closed periodic cubic (unclamped, its seam at knots 3 and 7 inside the knot vector)
    /// meets itself only at that seam, so its linear sweep still builds.
    #[test]
    fn issue_33727_closed_periodic_profile_still_sweeps() {
        let mut k = Kernel::default();
        let square = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(4.0, 4.0, 0.0),
            Point3::new(0.0, 4.0, 0.0),
        ];
        let points: Vec<Point3> = square.iter().chain(&square[..3]).copied().collect();
        let knots: Vec<f64> = (0..11).map(f64::from).collect();
        let profile = Curve::from(
            api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
                points: &points,
                knots: &knots,
                knot_multiplicities: &[1; 11],
                weights: None,
                degree: 3,
                form: BSplineCurveForm::Unspecified,
            })
            .unwrap(),
        );
        let refs = [Some(&profile)];
        CheckedLinearSweepProfile::check(&mut k, &refs)
            .and_then(|checked| {
                checked.sweep(
                    &mut k,
                    &[Some(&profile)],
                    Vec3::new(0.0, 0.0, 1.0),
                    3.0,
                    false,
                )
            })
            .expect("a closed periodic profile sweeps");
    }

    #[test]
    fn issue_33727_rotated_side_adds_volume() {
        use crate::primitive::api_primitives::create_box;
        for radians in [1.0_f64, 2.0] {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
            let f = b
                .face_list()
                .iter()
                .copied()
                .find(|&f| {
                    let Some(SurfaceKind::Plane(p)) =
                        b.face(f).unwrap().surface.as_ref().map(Surface::kind)
                    else {
                        return false;
                    };
                    p.evaluate_normal().y.abs() > 0.9 && {
                        let edges =
                            crate::topology::face::p4::edges(&b, f, None, false, None).unwrap();
                        edges.iter().all(|&e| {
                            crate::query::edge::edge_vertices(&b, e)
                                .unwrap()
                                .iter()
                                .all(|&v| (b.vertex(v).unwrap().point.y - 10.0).abs() < 1e-9)
                        })
                    }
                })
                .unwrap();
            let faces = [Some(f)];
            non_manifold_rotational_sweep(
                &mut k,
                &mut b,
                None,
                Point3::new(0.0, 5.0, -3.0),
                Vec3::new(1.0, 0.0, 0.0),
                -radians.to_degrees(),
                true,
                false,
                SweepSelection {
                    faces: Some(&faces),
                    ..SweepSelection::default()
                },
            )
            .unwrap();
            let volume =
                crate::mass::integrator::properties::brep_volume_default(&k, &mut b, 1e-9).unwrap();
            // The radial segment (5,3)..(5,13) sweeps area
            // (194-34)/2 * angle = 80 * angle, across a width of 10.
            let want = 1000.0 + 800.0 * radians;
            assert!((volume - want).abs() < 1e-5, "{volume} vs {want}");
        }
    }

    /// A zero axis falls back to +Z, and a negative angle then turns the other way about
    /// it: the vertex (10, 0, 0) of the box `[0,10]^3` turned -90 degrees about the origin
    /// ends at (0, -10, 0), not at the box's own corner (0, 10, 0).
    #[test]
    fn issue_33727_negative_turn_about_a_zero_axis_keeps_its_direction() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let at = |b: &Brep, p: Point3| {
            b.vertex_list()
                .iter()
                .copied()
                .find(|&v| b.vertex(v).unwrap().point.distance(p) < 1e-6)
        };
        let v = at(&b, Point3::new(10.0, 0.0, 0.0)).unwrap();
        assert!(at(&b, Point3::new(0.0, -10.0, 0.0)).is_none());
        let vertices = [Some(v)];
        non_manifold_rotational_sweep(
            &mut k,
            &mut b,
            None,
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            -90.0,
            true,
            false,
            SweepSelection {
                vertices: Some(&vertices),
                ..SweepSelection::default()
            },
        )
        .unwrap();
        assert!(at(&b, Point3::new(0.0, -10.0, 0.0)).is_some());
    }

    fn circle() -> Curve {
        Curve::from(api_curves::create_circle(Point3::new(0.0, 0.0, 0.0), 2.0).expect("circle"))
    }

    #[test]
    fn mixed_profile_distinguishes_rounded_tangency_from_a_crossing() {
        let k = Kernel::default();
        // The spline is away from both other sides. The line and the circle
        // of radius two still need to be checked against each other.
        let profile = |y| {
            let a = Point3::new(-3.0, y, 0.0);
            let b = Point3::new(3.0, y, 0.0);
            [
                hermite_arc(&[0.0, 0.5]),
                Curve::from(api_curves::create_analytic_circle(&k, Vec3::ZERO, 2.0).unwrap()),
                Curve::from(api_curves::create_line_segment(a, b).unwrap()),
            ]
        };
        assert_eq!(
            profile_crosses(&k, &profile(2.0 - 1e-9)).unwrap(),
            Crossed::No
        );
        // (the line closes no loop, so nothing tells how much the crossing turns over)
        assert_eq!(
            profile_crosses(&k, &profile(1.0)).unwrap(),
            Crossed::Slightly
        );
    }

    fn line() -> Curve {
        Curve::from(
            api_curves::create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0))
                .expect("line"),
        )
    }

    fn hermite() -> Curve {
        let o = Point3::new(0.0, 0.0, 0.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        Curve::from(HermiteCurve::new(o, x, Point3::new(1.0, 1.0, 0.0), x, 3))
    }

    fn path() -> Curve {
        let pts = [0.0, 3.0, 7.0, 10.0].map(|z| Point3::new(0.0, 0.0, z));
        Curve::from(api_curves::create_curve(&pts).expect("path"))
    }

    fn invalid<T>(r: &Result<T>) -> bool {
        matches!(r, Err(SolidError::InvalidInput { .. }))
    }

    /// #30493: a taper extrusion without a draft takes main's path on any plane, the frame
    /// change only being for drafted ones: a 2 × 2 square tilted 1e-6 rad (within the snap
    /// to ±Z), 0.3 rad about x and 0.7 rad about (1, 2, 3), extruded 5 along its normal with
    /// a 0° draft, has the vertices, to the bit, of the same square built as main builds it
    /// (the normal snapped to ±Z within `EFF_ZERO_RAD`, no move).
    #[test]
    fn an_undrafted_taper_off_xy_is_built_as_on_main_to_the_bit() {
        let turned = |axis: Vec3, angle: f64| {
            let n = axis / axis.length();
            let (s, c) = (det::sin(angle), det::cos(angle));
            let turn = |p: Vec3| p * c + n.cross(p) * s + n * (n.dot(p) * (1.0 - c));
            (turn(Vec3::X), turn(Vec3::Y))
        };
        let points = |b: &Brep| -> Vec<[u64; 3]> {
            let mut p: Vec<[u64; 3]> = crate::topology::brep::p1::vertices(b, None)
                .unwrap()
                .into_iter()
                .map(|v| {
                    let q = crate::topology::vertex::point(b, v).unwrap();
                    [q.x.to_bits(), q.y.to_bits(), q.z.to_bits()]
                })
                .collect();
            p.sort_unstable();
            p
        };
        for (axis, angle) in [
            (Vec3::X, 1e-6),
            (Vec3::X, 0.3),
            (Vec3::new(1.0, 2.0, 3.0), 0.7),
        ] {
            let (u, v) = turned(axis, angle);
            let o = Point3::new(5.0, -3.0, 2.0);
            let at = |x: f64, y: f64| o + u * x + v * y;
            let corners = [at(0.0, 0.0), at(2.0, 0.0), at(2.0, 2.0), at(0.0, 2.0)];
            let curves: Vec<Curve> = (0..4)
                .map(|i| {
                    Curve::from(
                        api_curves::create_line_segment(corners[i], corners[(i + 1) % 4]).unwrap(),
                    )
                })
                .collect();
            let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
            let normal = u.cross(v);
            let mut k = Kernel::default();
            let TaperExtrude::Solid(got) = create_taper_extrude_along(
                &mut k,
                &refs,
                normal,
                5.0,
                0.0,
                3,
                OffsetCornerType::LinearExtension,
            )
            .unwrap() else {
                panic!("{angle}: refused")
            };
            // Main's path: copies, the snap, the build where the curves are.
            let mut k_main = Kernel::default();
            let copies = copy_curves_for_consuming_sweep(&k_main, &refs).unwrap();
            let mut n = if det::hypot(normal.x, normal.y) <= crate::math::EFF_ZERO_RAD {
                Vec3::new(0.0, 0.0, normal.z.signum())
            } else {
                normal
            };
            let (main, refusal) = PrimitiveModel::build_new(&mut k_main, |pc, model| {
                pc.create_taper_extrude_with_refusal(
                    model,
                    PrimitiveModel::MAIN,
                    copies,
                    5.0,
                    0.0,
                    3,
                    &mut n,
                    OffsetCornerType::LinearExtension,
                )
            })
            .unwrap();
            assert!(refusal.is_none(), "{angle}");
            assert_eq!(points(&got), points(&main), "{angle}");
            assert_eq!(
                (got.face_list().len(), got.edge_list().len()),
                (main.face_list().len(), main.edge_list().len()),
                "{angle}"
            );
        }
    }

    #[test]
    fn consuming_sweeps_copy_then_run_or_defer() {
        let mut k = Kernel::default();
        let (c, l, h) = (circle(), line(), hermite());
        let ok = [Some(&c), Some(&l)];
        let z = Vec3::new(0.0, 0.0, 1.0);
        let o = Point3::new(0.0, 0.0, 0.0);
        // the copies are made and the sweep runs (topology.brep_p4 is ported). The circle and
        // the line bound no planar region, so the start cap cannot be made: upstream went on
        // to the two open walls, the fork returns the cap's failure (c8f6a31, the curve
        // `CreateLinearSweep`'s `SER( pBrep->CreatePlanarFacesWith3DCurves(m_pRegion,
        // cr3DCurves, dTol, sStartFaces) )`). The capped body asked for does not exist: the
        // line is open (its ends differ) and lies inside the circle, so its swept wall is a
        // fin with a free edge inside the cylinder that no cap closes off. Main returned the
        // two uncapped walls (2, 7, 6) as a success.
        // (both centred on the origin: the circle's radius is its start's distance from it)
        let tolerance = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .expect("brep")
        .tolerance();
        let radius = c
            .evaluate_point(&k, c.natural_interval().min())
            .expect("circle start")
            .length();
        let ends = l.natural_interval();
        let start = l.evaluate_point(&k, ends.min()).expect("start");
        let end = l.evaluate_point(&k, ends.max()).expect("end");
        assert!((end - start).length() > tolerance, "an open line");
        for p in [start, end] {
            assert!(p.length() < radius - tolerance, "{p:?} inside the circle");
        }
        let e = create_linear_sweep(&mut k, &ok, z, 10.0, true).expect_err("no cap");
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::NoPlaneThroughCurves {
                class: crate::error::ErrorKind::InvalidInput
            })
        );
        assert_eq!(
            e.root_cause().topology_failure(),
            Some(&TopologyFailure::LoopWithoutNormal)
        );
        // no profile curves and caps: no cap can be made either; upstream returned a
        // successful empty sweep, the fork returns the cap's failure (the same `SER`)
        let e = create_linear_sweep(&mut k, &[], z, 10.0, true).expect_err("empty sweep");
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::NoPlaneThroughCurves {
                class: crate::error::ErrorKind::InvalidInput
            })
        );
        assert_eq!(
            e.root_cause().topology_failure(),
            Some(&TopologyFailure::NoCurveGiven)
        );
        assert!(invalid(&create_linear_sweep(
            &mut k,
            &[Some(&c), None],
            z,
            1.0,
            false
        )));
        // the circle around the axis sweeps a surface degenerate to a curve
        assert!(invalid(&create_rotational_sweep(
            &mut k, &ok, o, z, 90.0, false
        )));
        // the draft runs through the taper's merges (boolean.merge_p2 is ported)
        let b = create_draft_sweep(&mut k, &ok, 10.0, -5.0, true, 3).expect("draft sweep");
        assert_eq!(
            (
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len()
            ),
            (2, 3, 2)
        );
        // no curves: CreateTaperExtrude's SM_ERR
        assert!(
            create_draft_sweep(&mut k, &[], 10.0, -5.0, false, 3).is_err_and(|e| !e.is_unported())
        );
        assert!(invalid(&create_draft_sweep(
            &mut k,
            &[None],
            10.0,
            5.0,
            false,
            0
        )));
        // SM_ERR of the Hermite curve's base Copy, before the later NULL is seen
        let err =
            create_rotational_sweep(&mut k, &[Some(&h), None], o, z, 90.0, false).unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::BaseCurveMethod {
                method: BaseCurveMethod::Copy
            })
        );
        assert!(invalid(&create_taper_extrude(
            &mut k,
            &[],
            10.0,
            5.0,
            3,
            false
        )));
        assert!(invalid(&create_taper_extrude(
            &mut k,
            &[Some(&l), None],
            10.0,
            5.0,
            3,
            false
        )));
        let b = create_taper_extrude(&mut k, &ok, 10.0, 5.0, 3, true).expect("taper extrude");
        assert_eq!(
            (
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len()
            ),
            (2, 3, 2)
        );
        assert!(invalid(&create_linear_sweep_with_repetitions(
            &mut k,
            &[],
            z,
            5.0,
            2,
            false
        )));
        // capped repeated sweeps need at least one repetition: SM_ERR, the caller's input
        assert!(
            create_linear_sweep_with_repetitions(&mut k, &ok, z, 5.0, 0, true).is_err_and(|e| {
                e.primitive_failure()
                    == Some(&crate::error::primitive::PrimitiveFailure::CappedSweepNoRepetition)
                    && e.kind() == crate::error::ErrorKind::InvalidInput
            })
        );
        assert!(invalid(&create_rotational_sweep_with_repetitions(
            &mut k,
            &[],
            o,
            z,
            5.0,
            2,
            false
        )));
        assert!(invalid(&create_rotational_sweep_with_repetitions(
            &mut k, &ok, o, z, 5.0, 2, false
        )));
    }

    /// A pipe whose radius reaches the centre of a bend in its path would fold its wall
    /// through itself on the inside of that bend, so it is refused (#13766). The ellipse
    /// with semi-axes 2 and 4 bends tightest at the ends of its long axis, with radius
    /// 2² / 4 = 1; the circle bends with radius 2 everywhere. Each refused radius is
    /// beyond the bend's, and each built one within it, by at least 1%.
    #[test]
    fn a_pipe_reaching_past_a_bend_centre_is_refused() {
        let mut k = Kernel::default();
        let ellipse = Curve::from(
            api_curves::create_ellipse(&k, Point3::new(0.0, 0.0, 0.0), 2.0, 4.0).expect("ellipse"),
        );
        for radius in [1.01, 1.5, 3.0, 5.0] {
            assert!(
                invalid(&create_pipe_sweep(&mut k, radius, Some(&ellipse), true)),
                "radius {radius}"
            );
        }
        let inside = create_pipe_sweep(&mut k, 0.99, Some(&ellipse), true).expect("pipe");
        assert!(crate::topology::brep::p2::is_manifold_solid(&inside).unwrap());

        let c = circle();
        assert!(invalid(&create_pipe_sweep(&mut k, 2.02, Some(&c), true)));
        let inside = create_pipe_sweep(&mut k, 1.98, Some(&c), true).expect("pipe");
        assert!(crate::topology::brep::p2::is_manifold_solid(&inside).unwrap());
    }

    #[test]
    fn pipe_and_planar_path_validate_then_run_or_defer() {
        let mut k = Kernel::default();
        let p = path();
        assert!(invalid(&create_pipe_sweep(&mut k, 1.0, None, true)));
        assert!(invalid(&create_pipe_sweep(&mut k, 0.0, Some(&p), true)));
        assert!(invalid(&create_pipe_sweep(&mut k, -1.0, Some(&p), false)));
        // a NaN radius passes the API's validation, and the profile circle refuses it:
        // upstream swept the missing circle to an empty B-rep, the fork returns the
        // circle's failure (c8f6a31, `CreatePipeSweep`'s `SER( SmCircle::CreateCanonical(
        // *pContext, sPlace, dPipeRadius, pCircle, &sDomain ) )`)
        let e = create_pipe_sweep(&mut k, f64::NAN, Some(&p), false).expect_err("nan pipe");
        assert!(
            matches!(
                e.curve_failure(),
                Some(CurveFailure::RadiusNotPositive { radius }) if radius.is_nan()
            ),
            "{e:?}"
        );
        let b = create_pipe_sweep(&mut k, 1.0, Some(&p), false).expect("pipe");
        assert_eq!(b.face_list().len(), 1);
        let capped = create_pipe_sweep(&mut k, 1.0, Some(&p), true).expect("capped pipe");
        assert!(crate::topology::brep::p2::is_manifold_solid(&capped).unwrap());

        let (c, l) = (circle(), line());
        assert!(invalid(&create_sweep_along_planar_path(
            &mut k,
            &[],
            &[&l],
            true,
            3
        )));
        assert!(invalid(&create_sweep_along_planar_path(
            &mut k,
            &[&c],
            &[],
            true,
            3
        )));
        assert!(invalid(&create_sweep_along_planar_path(
            &mut k,
            &[&c],
            &[&l],
            true,
            -1
        )));
        assert!(invalid(&create_sweep_along_planar_path(
            &mut k,
            &[&c],
            &[&l],
            true,
            4
        )));
        for caps in 0..=3 {
            let result = create_sweep_along_planar_path(&mut k, &[&c], &[&l], false, caps)
                .expect("planar path");
            let cap_count = (caps & 1) + ((caps >> 1) & 1);
            assert_eq!(
                (
                    result.face_list().len(),
                    result.edge_list().len(),
                    result.vertex_list().len()
                ),
                (1 + cap_count as usize, 3, 2)
            );
            assert_eq!(
                crate::topology::brep::p2::is_manifold_solid(&result).unwrap(),
                caps == 3
            );
        }
    }

    #[test]
    fn curve_sweeps_validate_then_run_or_defer() {
        let mut k = Kernel::default();
        let p = path();
        let c = circle();
        let opts = SweepOptions {
            cap_ends: true,
            ..SweepOptions::default()
        };
        assert!(invalid(&create_curve_sweep(
            &mut k,
            &[],
            Some(&p),
            None,
            None,
            None
        )));
        assert!(invalid(&create_curve_sweep(
            &mut k,
            &[Some(&c)],
            None,
            None,
            None,
            None
        )));
        let swept = create_curve_sweep(&mut k, &[Some(&c)], Some(&p), Some(&p), None, Some(&opts))
            .expect("capped curve sweep");
        assert!(crate::topology::brep::p2::is_manifold_solid(&swept.brep).unwrap());
        // no B-spline profile left once the NULL entry is skipped
        assert!(invalid(&create_curve_sweep(
            &mut k,
            &[None],
            Some(&p),
            None,
            None,
            None
        )));
        assert!(invalid(&create_curve_sweep_from_faces(
            &mut k,
            &[],
            Some(&p),
            None,
            None,
            None
        )));
        assert!(invalid(&create_curve_sweep_from_edges(
            &mut k,
            &[],
            Some(&p),
            None,
            None,
            None
        )));
    }

    /// The surface kinds of a B-rep's faces, in face order.
    fn face_kinds(b: &Brep) -> Vec<&'static str> {
        use crate::surface::surface::SurfaceKind;
        b.face_list()
            .iter()
            .map(
                |&f| match b.face(f).unwrap().surface.as_ref().unwrap().kind() {
                    SurfaceKind::Cone(c) if c.is_cylinder_class() => "cylinder",
                    SurfaceKind::Cone(_) => "cone",
                    SurfaceKind::Sphere(_) => "sphere",
                    SurfaceKind::Torus(_) => "torus",
                    SurfaceKind::Plane(_) => "plane",
                    SurfaceKind::SurfOfRevolution(_) => "revolution",
                    _ => "other",
                },
            )
            .collect()
    }

    #[test]
    fn a_whole_turn_of_a_profile_gives_each_curve_its_analytic_face() {
        // Not upstream (WR-448, #545): upstream makes an SmSurfOfRevolution of every
        // curve of a profile longer than one curve
        let mut k = Kernel::default();
        let seg =
            |a: Vec3, b: Vec3| Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap());
        let arc = |c: Vec3, x: Vec3, y: Vec3, r: f64, s: f64, e: f64| {
            Curve::from(
                BSplineCurve::create_circle_segment(
                    3,
                    &Axis2Placement::new(c, x, y),
                    r,
                    s,
                    e,
                    crate::nurbs::b_spline_curve::NurbCircleParam::Quadratic,
                )
                .unwrap(),
            )
        };
        // a drilled hole: its wall and the drill point
        let wall = seg(Vec3::new(2.0, 0.0, 5.0), Vec3::new(2.0, 0.0, 1.0));
        let point = seg(Vec3::new(2.0, 0.0, 1.0), Vec3::ZERO);
        // a dome on its disc
        let dome = arc(Vec3::ZERO, Vec3::X, Vec3::Z, 3.0, 0.0, 90.0);
        let rim = seg(Vec3::ZERO, Vec3::new(3.0, 0.0, 0.0));
        // a torus from two half circles
        let outer = arc(Vec3::new(5.0, 0.0, 0.0), -Vec3::Z, Vec3::X, 1.0, 0.0, 180.0);
        let inner = arc(Vec3::new(5.0, 0.0, 0.0), Vec3::Z, -Vec3::X, 1.0, 0.0, 180.0);
        let b = create_rotational_sweep(
            &mut k,
            &[Some(&wall), Some(&point)],
            Vec3::ZERO,
            Vec3::Z,
            360.0,
            false,
        )
        .unwrap();
        assert_eq!(face_kinds(&b), ["cylinder", "cone"]);
        for (curves, expected) in [
            ([Some(&dome), Some(&rim)], ["sphere", "plane"]),
            ([Some(&outer), Some(&inner)], ["torus", "torus"]),
        ] {
            let b = create_rotational_sweep(&mut k, &curves, Vec3::ZERO, Vec3::Z, 360.0, false)
                .unwrap();
            assert_eq!(face_kinds(&b), expected);
            assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        }
    }

    /// A quarter disc of radius 20 turned a whole turn about z: a dome. Its arc is a
    /// sketch's arc through (20, 0), a rounded (14.142136, 14.142136) and (0, 20), whose
    /// centre (c, 0, c), c = 1.28e-6, is off the axis by far less than the B-rep
    /// tolerance (SolidCraft rig shell/4847, #1123).
    fn rounded_quarter_disc(k: &mut Kernel) -> Brep {
        let (c, r, a0) = (
            1.2846627950203038e-06,
            19.99999871533725,
            -6.42331438769116e-08,
        );
        let to_deg = 180.0 / std::f64::consts::PI;
        let arc = Curve::from(
            BSplineCurve::create_circle_segment(
                3,
                &Axis2Placement::new(Vec3::new(c, 0.0, c), Vec3::X, Vec3::Z),
                r,
                a0 * to_deg,
                (a0 + 1.5707964552611844) * to_deg,
                crate::nurbs::b_spline_curve::NurbCircleParam::Quadratic,
            )
            .unwrap(),
        );
        let seg =
            |a: Vec3, b: Vec3| Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap());
        let rim = seg(Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0));
        let axis = seg(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO);
        create_rotational_sweep(
            k,
            &[Some(&rim), Some(&arc), Some(&axis)],
            Vec3::ZERO,
            Vec3::Z,
            360.0,
            false,
        )
        .unwrap()
    }

    #[test]
    fn issue_1123_arc_centred_within_tolerance_of_the_axis_is_a_sphere_with_its_pole_on_it() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let attributes = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        {
            let mut k = Kernel::default();
            let mut b = rounded_quarter_disc(&mut k);
            let dome = *b.face_list().last().unwrap();
            let surface = b.face(dome).unwrap().surface.as_ref().unwrap();
            let d = surface.natural_uv_domain_if_built();
            // the farthest the dome's surface strays from the sphere of radius 20 about the origin
            let mut stray = 0.0_f64;
            for i in 0..=8 {
                for j in 0..=8 {
                    let p = surface
                        .evaluate_point(&k, d.evaluate(f64::from(i) / 8.0, f64::from(j) / 8.0))
                        .unwrap();
                    stray = stray.max((p.length() - 20.0).abs());
                }
            }
            let pole_off = crate::topology::brep::p1::vertices(&b, None)
                .unwrap()
                .iter()
                .map(|&v| crate::topology::vertex::point(&b, v).unwrap())
                .filter(|p| p.z > 10.0)
                .map(|p| det::hypot(p.x, p.y))
                .fold(0.0, f64::max);
            // the rim vertex's distance from the axis
            let rim = crate::topology::brep::p1::vertices(&b, None)
                .unwrap()
                .iter()
                .map(|&v| crate::topology::vertex::point(&b, v).unwrap())
                .filter(|p| p.z <= 10.0)
                .map(|p| det::hypot(p.x, p.y))
                .fold(0.0, f64::max);
            // the fork's c4209ab test: of the NURB's rows at the ends of v, the one at the
            // top (z 20), its points' farthest from its first
            let surface = b.face(dome).unwrap().surface.as_ref().unwrap();
            let spread = match surface.kind() {
                SurfaceKind::Sphere(s) => {
                    let nurb = s.base().base().gw_nurb().unwrap();
                    let point = |i, j| {
                        let c = nurb.cpt(i, j).unwrap();
                        if c.w == crate::nurbs::math::NOW {
                            Vec3::new(c.x, c.y, c.z)
                        } else {
                            Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w)
                        }
                    };
                    let j = if point(0, 0).z > 10.0 { 0 } else { nurb.m() };
                    (1..=nurb.n())
                        .map(|i| (point(i, j) - point(0, j)).length())
                        .fold(0.0, f64::max)
                }
                _ => f64::INFINITY,
            };
            let volume = brep_volume(&k, &mut b, 1e-8, &attributes).unwrap();
            // 2/3 pi 20^3
            let want = 2.0 / 3.0 * std::f64::consts::PI * 8000.0;
            // (upstream: the arc's own circle, a torus 1.28e-6 about the axis, off the sphere)
            assert_eq!(face_kinds(&b), ["plane", "sphere"]);
            assert!(stray <= 1e-9, "dome strays {stray} from its sphere");
            assert!(spread <= 1e-12, "pole row spread {spread}");
            assert!(pole_off <= 1e-12, "pole {pole_off} off the axis");
            assert!((rim - 20.0).abs() <= 1e-12, "rim radius {rim}");
            assert!((volume - want).abs() <= 1e-6 * want, "{volume} vs {want}");
            assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        }
    }

    /// WR-471 (the fork's c4209ab): a half circle of radius 5 whose centre, and so both
    /// ends, are 3e-7 off the axis (more than the fit tolerance, less than the B-rep
    /// tolerance 1e-6, so the sweep takes both ends to be on the axis), turned a whole
    /// turn.
    fn wr471_whole_sphere() -> (Kernel, Brep) {
        let mut k = Kernel::default();
        let off = 3e-7;
        let half = Curve::from(
            BSplineCurve::create_circle_segment(
                3,
                &Axis2Placement::new(Vec3::new(off, 0.0, 0.0), -Vec3::Z, Vec3::X),
                5.0,
                0.0,
                180.0,
                crate::nurbs::b_spline_curve::NurbCircleParam::Quadratic,
            )
            .unwrap(),
        );
        let b = create_rotational_sweep(&mut k, &[Some(&half)], Vec3::ZERO, Vec3::Z, 360.0, false)
            .unwrap();
        (k, b)
    }

    /// The half circle of `wr471_whole_sphere`: as the fork does, the face is the sphere
    /// through the ends with its poles on the axis, not the B-spline surface of revolution
    /// with a 3e-7 parallel at each end. Its volume is checked apart, in
    /// `wr471_whole_sphere_volume`.
    #[test]
    fn wr471_half_circle_ending_within_tolerance_of_the_axis_is_a_whole_sphere() {
        use crate::mass::integrator::properties::brep_area;
        use crate::surface::surface::SurfaceKind;
        let (k, mut b) = wr471_whole_sphere();
        assert_eq!(face_kinds(&b), ["sphere"]);
        let counts = (
            b.face_list().len(),
            b.edge_list().len(),
            crate::topology::brep::p1::vertices(&b, None).unwrap().len(),
        );
        assert_eq!(counts, (1, 1, 2));
        let face = *b.face_list().first().unwrap();
        let surface = b.face(face).unwrap().surface.as_ref().unwrap();
        let SurfaceKind::Sphere(sphere) = surface.kind() else {
            panic!("a sphere")
        };
        let d = sphere.step_uv_domain();
        assert_eq!((d.min().y, d.max().y), (-90.0, 90.0));
        // the surface's poles (its natural corners) on the axis
        let n = surface.natural_uv_domain_if_built();
        for (u, v) in [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
            let p = surface.evaluate_point(&k, n.evaluate(u, v)).unwrap();
            assert!(det::hypot(p.x, p.y) <= 1e-12, "pole {p:?} off the axis");
        }
        // the two vertices are the poles
        for v in crate::topology::brep::p1::vertices(&b, None).unwrap() {
            let p = crate::topology::vertex::point(&b, v).unwrap();
            assert!(det::hypot(p.x, p.y) <= 1e-12, "vertex {p:?} off the axis");
            assert!(
                (p.z.abs() - 5.0).abs() <= 1e-12,
                "vertex {p:?} not at a pole"
            );
        }
        assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        let area = brep_area(&k, &mut b, 1e-8).unwrap();
        // 4 pi 5^2
        let want = 4.0 * std::f64::consts::PI * 25.0;
        assert!((area - want).abs() <= 1e-6 * want, "{area} vs {want}");
    }

    /// The volume of `wr471_whole_sphere`, 4/3 pi 5^3. WR-472's body-length error scale
    /// converges on the face at 1e-8 and 1e-10. This is separate from WR-471's placement of
    /// the sphere's poles.
    #[test]
    fn wr471_whole_sphere_volume() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let attributes = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        for accuracy in [1e-8, 1e-10] {
            let (k, mut b) = wr471_whole_sphere();
            let volume = brep_volume(&k, &mut b, accuracy, &attributes).unwrap();
            let want = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
            assert!(
                (volume - want).abs() <= accuracy * want,
                "accuracy={accuracy}: {volume} vs {want}"
            );
        }
    }

    /// #21673: the box `[0,10]³`'s face 0 is the plane `z = 0`, whose outward side is
    /// `-z`. A non-manifold sweep of it along `+z` (upstream's `TestSmNonManifoldSweep`,
    /// with direction `(0,0,1)` and `(0,0,3)`) would run 5 into the box, not into its
    /// infinite region, and build the slab `[0,10]² × [0,5]` whose four sides lie on the
    /// box's own side faces: it is refused, the box unchanged, with or without merging
    /// (merging builds the same 11-face body), and so is an oblique sweep into the box. Swept the other way, along
    /// its outward normal, the face builds the slab `[0,10]² × [-5,0]` on the box: 11
    /// faces, bounding box `[0,10]² × [-5,10]`, and the two solids' volumes add to
    /// 1000 + 500.
    #[test]
    fn issue_21673_a_face_swept_into_its_box_is_refused() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let sweep = |k: &mut Kernel, b: &mut Brep, dir: Vec3, dist: f64, merge: bool| {
            let face = Some(b.face_list()[0]);
            let faces = [face];
            let selection = SweepSelection {
                faces: Some(&faces),
                ..SweepSelection::default()
            };
            non_manifold_sweep(k, b, None, dir, dist, true, merge, selection)
        };
        for (dir, dist, merge) in [
            (Vec3::new(0.0, 0.0, 1.0), 5.0, false),
            (Vec3::new(0.0, 0.0, 3.0), 5.0, false),
            (Vec3::new(0.0, 0.0, -1.0), -5.0, false),
            (Vec3::new(0.0, 0.0, 1.0), 5.0, true),
            (Vec3::new(1.0, 0.0, 1.0), 5.0, false),
        ] {
            let mut b = create_box(&mut k, origin, 10.0, 10.0, 10.0).unwrap();
            let face = b.face_list()[0];
            let r = sweep(&mut k, &mut b, dir, dist, merge);
            let Err(e) = &r else {
                panic!("{dir:?} {dist} {merge}: {r:?}")
            };
            let Some(&SweepFailure::FaceSweptIntoBody {
                face: refused,
                depth,
                tolerance,
            }) = e.sweep_failure()
            else {
                panic!("{dir:?} {dist} {merge}: {e}")
            };
            assert_eq!(refused, face);
            let want = 5.0 * dir.z.abs() / dir.length();
            assert!((depth - want).abs() <= 1e-12, "{depth} vs {want}");
            assert!(tolerance > 0.0 && tolerance < 1e-3);
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert_eq!(b.face_list().len(), 6, "the box is unchanged");
        }
        // the outward control
        let mut b = create_box(&mut k, origin, 10.0, 10.0, 10.0).unwrap();
        sweep(&mut k, &mut b, Vec3::new(0.0, 0.0, 1.0), -5.0, false).unwrap();
        assert_eq!(b.face_list().len(), 11);
        let bbox = crate::query::brep::calculate_bounding_box(
            &k,
            &mut b,
            crate::query::brep::BoundingBoxOptions::default(),
        )
        .unwrap();
        for (got, want) in [
            (bbox.min(), Point3::new(0.0, 0.0, -5.0)),
            (bbox.max(), Point3::new(10.0, 10.0, 10.0)),
        ] {
            // (the box is padded by the B-rep's tolerance)
            assert!((got - want).length() <= 1e-4, "{got:?} vs {want:?}");
        }
        let volume =
            crate::mass::integrator::properties::brep_volume_default(&k, &mut b, 1e-9).unwrap();
        assert!((volume - 1500.0).abs() <= 1e-6, "{volume}");
    }

    /// #22068: each edge of the box `[0,10]³` swept 5 along `+z` (`boolean.api_brep`'s
    /// `sweep_edge` sweeps edge 3, a top edge, which builds). A bottom edge (z 0) would build its face on the
    /// side face beside it, and a vertical edge would slide along itself: both are refused,
    /// the box unchanged. A top edge (z 10) leaves the box and builds a fin of area 50, a
    /// seventh face. Swept along `(0,-1,1)`, out through the side `y = 0`, the bottom edge
    /// on that side builds too.
    #[test]
    fn issue_22068_an_edge_swept_along_its_box_face_is_refused() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let sweep = |k: &mut Kernel, b: &mut Brep, edge: EdgeId, dir: Vec3| {
            let edges = [Some(edge)];
            let selection = SweepSelection {
                edges: Some(&edges),
                ..SweepSelection::default()
            };
            non_manifold_sweep(k, b, None, dir, 5.0, true, false, selection)
        };
        let midpoint = |b: &Brep, e: EdgeId| {
            let ends = crate::query::edge::edge_vertices(b, e).unwrap();
            assert_eq!(ends.len(), 2);
            (b.vertex(ends[0]).unwrap().point + b.vertex(ends[1]).unwrap().point) * 0.5
        };
        let count = create_box(&mut k, origin, 10.0, 10.0, 10.0)
            .unwrap()
            .edge_list()
            .len();
        assert_eq!(count, 12);
        // `sweep_edge`'s edge 3 is a top edge: its fin leaves the box, and it builds
        {
            let b = create_box(&mut k, origin, 10.0, 10.0, 10.0).unwrap();
            let mid = midpoint(&b, b.edge_list()[3]);
            assert!((mid.z - 10.0).abs() < 1e-9, "{mid:?}");
        }
        let (mut refused, mut built) = (0, 0);
        for i in 0..count {
            let mut b = create_box(&mut k, origin, 10.0, 10.0, 10.0).unwrap();
            let edge = b.edge_list()[i];
            let mid = midpoint(&b, edge);
            let r = sweep(&mut k, &mut b, edge, Vec3::new(0.0, 0.0, 1.0));
            if mid.z > 9.0 {
                r.unwrap_or_else(|e| panic!("top edge {i} at {mid:?}: {e}"));
                assert_eq!(b.face_list().len(), 7, "top edge {i}");
                built += 1;
                continue;
            }
            let Err(e) = &r else {
                panic!("edge {i} at {mid:?}: {r:?}")
            };
            let Some(&SweepFailure::EdgeSweptOntoBody {
                edge: named,
                outward,
                tolerance,
            }) = e.sweep_failure()
            else {
                panic!("edge {i} at {mid:?}: {e}")
            };
            assert_eq!(named, edge);
            assert!(outward.abs() <= 1e-12, "{outward}");
            assert!(tolerance > 0.0 && tolerance < 1e-3);
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert_eq!(b.face_list().len(), 6, "the box is unchanged");
            refused += 1;
            // the bottom edge on the side y = 0, swept out through that side
            if mid.z < 1.0 && mid.y < 1.0 {
                let mut b = create_box(&mut k, origin, 10.0, 10.0, 10.0).unwrap();
                let edge = b.edge_list()[i];
                sweep(&mut k, &mut b, edge, Vec3::new(0.0, -1.0, 1.0))
                    .unwrap_or_else(|e| panic!("edge {i} swept out: {e}"));
                assert_eq!(b.face_list().len(), 7, "edge {i} swept out");
            }
        }
        assert_eq!((refused, built), (8, 4));
    }

    /// #22068: `boolean.api_brep`'s `rotational_sweep_face0` turns the box `[0,5]³`'s face
    /// 0, the plane `z = 0`, 90 degrees about the z axis: in its own plane, so it sweeps no
    /// volume and its edges' faces lie in that plane. It is refused, the box unchanged, as
    /// is an axis tilted by 1e-9 (the drift stays within the tolerance). Turned about the x
    /// axis instead, which lies in its plane, the face sweeps a quarter cylinder.
    #[test]
    fn issue_22068_a_face_turned_in_its_own_plane_is_refused() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let turn = |k: &mut Kernel, b: &mut Brep, axis: Vec3, angle: f64| {
            let faces = [Some(b.face_list()[0])];
            let selection = SweepSelection {
                faces: Some(&faces),
                ..SweepSelection::default()
            };
            non_manifold_rotational_sweep(k, b, None, origin, axis, angle, true, false, selection)
        };
        for axis in [
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(1e-9, 0.0, 1.0),
        ] {
            let mut b = create_box(&mut k, origin, 5.0, 5.0, 5.0).unwrap();
            let face = b.face_list()[0];
            let r = turn(&mut k, &mut b, axis, 90.0);
            let Err(e) = &r else {
                panic!("{axis:?}: {r:?}")
            };
            let Some(&SweepFailure::FaceTurnedInItsPlane {
                face: refused,
                drift,
                tolerance,
            }) = e.sweep_failure()
            else {
                panic!("{axis:?}: {e}")
            };
            assert_eq!(refused, face);
            assert!(drift <= tolerance, "{drift} {tolerance}");
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert_eq!(b.face_list().len(), 6, "the box is unchanged");
        }
        // the control: about the x axis, out of the box (z below 0)
        let mut b = create_box(&mut k, origin, 5.0, 5.0, 5.0).unwrap();
        turn(&mut k, &mut b, Vec3::new(1.0, 0.0, 0.0), -90.0).unwrap();
        assert!(b.face_list().len() > 6);
    }

    #[test]
    fn a_profile_smooth_across_its_joints_sweeps_one_wall() {
        let mut k = Kernel::default();
        // Two quadratic spans bending opposite ways: they meet with one tangent and one speed
        // (C1) and curvature of opposite sides, where upstream cut the profile and made a wall
        // face per span.
        let s_curve = api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
            points: &[
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 2.0, 0.0),
                Point3::new(2.0, 1.0, 0.0),
                Point3::new(3.0, 2.0, 0.0),
            ],
            knots: &[0.0, 1.0, 2.0],
            knot_multiplicities: &[3, 1, 3],
            weights: None,
            degree: 2,
            form: BSplineCurveForm::Unspecified,
        })
        .unwrap();
        let (_, joints) = s_curve.calculate_continuities(&k, 0.5).unwrap();
        assert_eq!(joints.get(1), Some(&ContinuityType::C1), "{joints:?}");
        let profile = Curve::from(s_curve);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let body = create_linear_sweep(&mut k, &[Some(&profile)], z, 10.0, false).unwrap();
        assert_eq!(body.face_list().len(), 1, "one wall");
    }

    /// Hermite pieces of the circle of radius 1 about (70, 20) between the angles `at`, as
    /// Béziers joined at triple knots spaced by arc length (C1, as a sketch reads a fillet's
    /// rail): one cubic B-spline.
    fn hermite_arc(at: &[f64]) -> Curve {
        let c = Point3::new(70.0, 20.0, 0.0);
        let on = |t: f64| c + Vec3::new(det::cos(t), det::sin(t), 0.0);
        let tangent = |t: f64| Vec3::new(-det::sin(t), det::cos(t), 0.0);
        let mut points = vec![on(at[0])];
        let mut knots = vec![0.0];
        let mut multiplicities = vec![4];
        let mut s = 0.0;
        for w in at.windows(2) {
            let h = w[1] - w[0];
            points.push(on(w[0]) + tangent(w[0]) * (h / 3.0));
            points.push(on(w[1]) - tangent(w[1]) * (h / 3.0));
            points.push(on(w[1]));
            s += h;
            knots.push(s);
            multiplicities.push(3);
        }
        *multiplicities.last_mut().unwrap() = 4;
        Curve::from(
            api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
                points: &points,
                knots: &knots,
                knot_multiplicities: &multiplicities,
                weights: None,
                degree: 3,
                form: BSplineCurveForm::Unspecified,
            })
            .unwrap(),
        )
    }

    #[test]
    fn a_profile_with_a_piece_shorter_than_its_bend_shows_sweeps_one_wall() {
        // T-4536 (tangency-labs/solidcore#3539): a sketch over a round's edge held a Hermite
        // piece 1.5e-4 long between pieces of 0.5. Any piece that short lies within a
        // thousandth of the tolerance of its chord (c^2 / 8r = 2.8e-9 here), so it was taken
        // for a line, cut off at both ends, and swept into a sliver wall 1.5e-4 wide with an
        // edge that short at each end. It bends as its neighbours do: one wall.
        let mut k = Kernel::default();
        let profile = hermite_arc(&[0.0, 0.5, 0.5 + 1.5e-4, 1.0 + 1.5e-4]);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let body = create_linear_sweep(&mut k, &[Some(&profile)], z, 10.0, false).unwrap();
        assert_eq!(body.face_list().len(), 1, "one wall");
    }

    #[test]
    fn a_straight_piece_between_curved_ones_still_sweeps_its_own_plane() {
        // A straight cubic span (its control points evenly along a line) between two curved
        // ones, tangent to both: the joints next to the line are cut, so it sweeps into a plane.
        let mut k = Kernel::default();
        let curve = api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
            points: &[
                Point3::new(-3.0, -3.0, 0.0),
                Point3::new(-2.0, -1.0, 0.0),
                Point3::new(-1.0, 0.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 0.0),
                Point3::new(4.0, 0.0, 0.0),
                Point3::new(5.0, 1.0, 0.0),
                Point3::new(5.0, 3.0, 0.0),
            ],
            knots: &[0.0, 1.0, 2.0, 3.0],
            knot_multiplicities: &[4, 3, 3, 4],
            weights: None,
            degree: 3,
            form: BSplineCurveForm::Unspecified,
        })
        .unwrap();
        let profile = Curve::from(curve);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let body = create_linear_sweep(&mut k, &[Some(&profile)], z, 10.0, false).unwrap();
        assert_eq!(body.face_list().len(), 3, "a wall, a plane and a wall");
    }

    #[test]
    fn a_profile_whose_speed_jumps_at_a_tangent_joint_sweeps_one_wall() {
        let mut k = Kernel::default();
        // Two cubic pieces along one tangent at their joint, the second three times as fast
        // there (G1, not C1): the curve is smooth, so the wall is one face.
        let curve = api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
            points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(2.0, 1.0, 0.0),
                Point3::new(3.0, 1.0, 0.0),
                Point3::new(6.0, 1.0, 0.0),
                Point3::new(7.0, 0.0, 0.0),
                Point3::new(8.0, -1.0, 0.0),
            ],
            knots: &[0.0, 1.0, 2.0],
            knot_multiplicities: &[4, 3, 4],
            weights: None,
            degree: 3,
            form: BSplineCurveForm::Unspecified,
        })
        .unwrap();
        let (_, joints) = curve.calculate_continuities(&k, 0.5).unwrap();
        assert!(
            matches!(joints.get(1), Some(c) if (*c as i32) >= (ContinuityType::G1 as i32) && (*c as i32) < (ContinuityType::C1 as i32)),
            "{joints:?}"
        );
        let profile = Curve::from(curve);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let body = create_linear_sweep(&mut k, &[Some(&profile)], z, 10.0, false).unwrap();
        assert_eq!(body.face_list().len(), 1, "one wall");
    }

    #[test]
    fn a_line_and_a_tangent_arc_in_one_spline_still_sweep_a_plane_and_a_cylinder() {
        let mut k = Kernel::default();
        // A straight span then a quarter circle of radius 5 leaving along it (G1 at the
        // joint), in one rational quadratic B-spline: the joint is next to a line and an arc,
        // so it is cut as before and each sweeps into its own analytic wall.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let curve = api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
            points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(2.5, 0.0, 0.0),
                Point3::new(5.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                Point3::new(10.0, 5.0, 0.0),
            ],
            knots: &[0.0, 1.0, 2.0],
            knot_multiplicities: &[3, 2, 3],
            weights: Some(&[1.0, 1.0, 1.0, w, 1.0]),
            degree: 2,
            form: BSplineCurveForm::Unspecified,
        })
        .unwrap();
        let profile = Curve::from(curve);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let body = create_linear_sweep(&mut k, &[Some(&profile)], z, 10.0, false).unwrap();
        assert_eq!(body.face_list().len(), 2, "a plane and a cylinder");
    }

    #[test]
    fn a_profile_with_corners_still_sweeps_a_wall_per_side() {
        let mut k = Kernel::default();
        // A triangle of three straight cubic pieces: it turns at each joint (C0).
        let corners = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(9.0, 0.0, 0.0),
            Point3::new(0.0, 9.0, 0.0),
        ];
        let mut points = vec![corners[0]];
        for i in 0..3 {
            let (a, b) = (corners[i], corners[(i + 1) % 3]);
            points.push(a + (b - a) * (1.0 / 3.0));
            points.push(a + (b - a) * (2.0 / 3.0));
            points.push(b);
        }
        let triangle = Curve::from(
            api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
                points: &points,
                knots: &[0.0, 1.0, 2.0, 3.0],
                knot_multiplicities: &[4, 3, 3, 4],
                weights: None,
                degree: 3,
                form: BSplineCurveForm::Unspecified,
            })
            .unwrap(),
        );
        let z = Vec3::new(0.0, 0.0, 1.0);
        let body = create_linear_sweep(&mut k, &[Some(&triangle)], z, 10.0, true).unwrap();
        assert_eq!(body.face_list().len(), 5, "three walls and two caps");
    }

    /// solidcore#3659: a square with a sliver hole (a triangle 20 long and 3e-6 wide,
    /// whose last line ends 5e-6 from where its first starts) extrudes 10 mm. Its end
    /// cap's plane, 10 mm above the sketch, is the sketch's, so the sweep is a solid
    /// with a wall per line and two caps.
    #[test]
    fn issue_3659_a_square_with_a_sliver_hole_extrudes() {
        let mut k = Kernel::default();
        let segment = |a: [f64; 2], b: [f64; 2]| {
            Curve::from(
                api_curves::create_line_segment(
                    Point3::new(a[0], a[1], 0.0),
                    Point3::new(b[0], b[1], 0.0),
                )
                .expect("line"),
            )
        };
        let profile = [
            segment([-100.0, -100.0], [100.0, -100.0]),
            segment([100.0, -100.0], [100.0, 100.0]),
            segment([100.0, 100.0], [-100.0, 100.0]),
            segment([-100.0, 100.0], [-100.0, -100.0]),
            segment([60.0, 20.0], [80.0, 20.0]),
            segment([80.0, 20.0], [70.0, 20.0 + 3e-6]),
            segment([70.0, 20.0 + 3e-6], [60.0, 20.0 + 5e-6]),
        ];
        let curves: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
        let z = Vec3::new(0.0, 0.0, 1.0);
        let mut body = create_linear_sweep(&mut k, &curves, z, 10.0, true).unwrap();
        // A wall per line and two caps; a bottom, a top and a side edge per line; a
        // bottom and a top vertex per line end.
        assert_eq!(body.face_list().len(), 9, "seven walls and two caps");
        assert_eq!(body.edge_list().len(), 21);
        assert_eq!(body.vertex_list().len(), 14);
        assert!(crate::topology::brep::p2::is_manifold_solid(&body).unwrap());
        let check = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut body,
            crate::topology::brep::validation::CheckLevel::Level0,
        )
        .unwrap();
        assert!(check.is_valid(), "{:?}", check.lines());
    }
    #[test]
    fn crossing_bspline_profile_is_refused_before_prevalidated_sweep() {
        let mut k = Kernel::default();
        // x(t)=14t³-21t²+9t, y(t)=9t(1-t): the distinct parameters
        // (1 ± sqrt(3/7))/2 both give (1, 9/7).
        let profile = Curve::from(
            api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
                points: &[
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(3.0, 3.0, 0.0),
                    Point3::new(-1.0, 3.0, 0.0),
                    Point3::new(2.0, 0.0, 0.0),
                ],
                knots: &[0.0, 1.0],
                knot_multiplicities: &[4, 4],
                weights: None,
                degree: 3,
                form: BSplineCurveForm::Unspecified,
            })
            .unwrap(),
        );
        let refs = [Some(&profile)];
        let err = validate_linear_sweep_profile(&mut k, &refs).unwrap_err();
        assert!(err.to_string().contains("profile curve crosses itself"));
        assert!(CheckedLinearSweepProfile::check(&mut k, &refs).is_err());
    }

    #[test]
    fn checked_profile_sweeps_multiple_segments() {
        let mut k = Kernel::default();
        let profile = Curve::from(
            api_curves::create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0))
                .unwrap(),
        );
        let refs = [Some(&profile)];
        let checked = CheckedLinearSweepProfile::check(&mut k, &refs).unwrap();
        for distance in [2.0, 3.0] {
            let body = checked
                .sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), distance, false)
                .unwrap();
            assert_eq!(body.face_list().len(), 1);
        }
    }
}
