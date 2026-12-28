//! Defeaturing: separating a feature (a connected set of faces bounded by closed loops
//! of manifold edges) from a B-rep and filling the holes left in the base and in the
//! feature with patches (planar caps or trimmed extensions of the surrounding surfaces).
//!
//! Upstream: `source/SMLib/src/SmFeatureExecutive.cpp`,
//! `source/SMLib/inc/SmFeatureExecutive.h`; co-ported `SmTopologyTraverser::FixEdgeChainList`
//! (`SmTopologyTraverser.cpp`) and `SmEdge::GetEdgeNumberInBrep` (`SmEdge.cpp`).
//!
//! | Rust                                         | Upstream                                         |
//! |----------------------------------------------|--------------------------------------------------|
//! | [`RebuildBrepType`]                          | `SmRebuildBrepType`                              |
//! | [`FeatureLoop`]                              | `SmFeatureLoop`                                  |
//! | [`FeatureLoop::new`]                         | `SmFeatureLoop::SmFeatureLoop`                   |
//! | [`FeatureLoop::unique_patches`]              | `SmFeatureLoop::GetUniquePatches`                |
//! | [`FeatureLoop::index_in_feature`]            | `SmFeatureLoop::GetIndexInFeature`               |
//! | [`Feature`]                                  | `SmFeature`                                      |
//! | [`Feature::set_base_ext_dist`] (and the other setters) | `SmFeature::SetBaseExtDist`, `SetFeatureExtDist`, `SetBaseRBType`, `SetFeatureRBType` (both overloads each) |
//! | `collect_faces` (private)                    | `SmFeature::CollectFaces`                        |
//! | `collect_feature_loop_edges` (private)       | `SmFeature::CollectFeatureLoopEdges`             |
//! | `partition_feature` (private)                | `SmFeature::PartitionFeature`                    |
//! | `build_patches` (private)                    | `SmFeature::BuildPatches`                        |
//! | `build_patch` (private)                      | `SmFeature::BuildPatch`                          |
//! | `apply_patches` (private)                    | `SmFeature::ApplyPatches`                        |
//! | `restore_feature` (private)                  | `SmFeature::RestoreFeature`                      |
//! | `join_patches` (private)                     | `SmFeature::JoinPatches`                         |
//! | [`FeatureExecutive`]                         | `SmFeatureExecutive`                             |
//! | [`FeatureExecutive::new`]                    | `SmFeatureExecutive::SmFeatureExecutive`         |
//! | [`FeatureExecutive::add_feature_with_loops`] | `SmFeatureExecutive::AddFeature(SmFace*, SmTArray<SmFeatureLoop*>&)` |
//! | [`FeatureExecutive::add_feature_with_edges`] | `SmFeatureExecutive::AddFeature(SmFace*, SmTArray<SmEdge*>&, ..)` |
//! | [`FeatureExecutive::add_feature`]            | `SmFeatureExecutive::AddFeature(SmTArray<SmFace*>&, ..)` |
//! | `add_feature_internal` (private)             | `SmFeatureExecutive::AddFeatureInternal`         |
//! | [`FeatureExecutive::do_defeature`]           | `SmFeatureExecutive::DoDefeature`                |
//! | [`FeatureExecutive::restore_features`]       | `SmFeatureExecutive::RestoreFeatures`            |
//! | [`defeature_and_rebuild_with_edges`], [`defeature_and_rebuild`] | `SmFeatureExecutive::DefeatureAndRebuild` (both overloads) |
//! | [`FeatureExecutive::feature_breps`], [`FeatureExecutive::features`], [`FeatureExecutive::base_brep`] | `GetFeatureBreps`, `GetFeatures`, `GetBaseBrep` |
//! | [`FeatureExecutive::set_base_ext_dist`] (and the other setters) | `SmFeatureExecutive::SetBaseExtDist`, `SetFeatureExtDist`, `SetBaseRBType`, `SetFeatureRBType` |
//! | `validate_patch` (private)                   | `SmFeatureExecutive::ValidatePatch`              |
//! | `rebuild_brep` (private)                     | `SmFeatureExecutive::RebuildBrep`                |
//! | `planar_cap_rebuild` (private)               | `SmFeatureExecutive::PlanarCapRebuild`           |
//! | `ext_surface_rebuild` (private)              | `SmFeatureExecutive::ExtSurfaceRebuild`          |
//! | `trim_patches` (private)                     | `sm_TrimPatches`                                 |
//! | [`fix_edge_chain_list`]                      | `SmTopologyTraverser::FixEdgeChainList` (CO-PORTED) |
//! | [`edge_number_in_brep`]                      | `SmEdge::GetEdgeNumberInBrep` (CO-PORTED)        |
//!
//! Deviations:
//! - **Object model.** Upstream links loops, features and the executive by back
//!   pointers and owns the patch B-reps through raw pointers (a loop's base and feature
//!   patch may be the same object). Here the executive borrows the base B-rep
//!   (`m_pBaseBrep`, which upstream never deletes), owns its [`Feature`]s, each owning
//!   its [`FeatureLoop`]s and its feature B-rep, and keeps every patch B-rep in one
//!   list the loops index ([`PatchId`]); two loops sharing a patch hold the same id.
//!   [`FeatureExecutive::feature_breps`] lends the feature B-reps (upstream hands their
//!   pointers to the caller, who deletes them); [`FeatureExecutive::into_feature_breps`]
//!   gives them away.
//! - **Not ported.** `Draw` and `Dump` (display and debug output), the `SM_DEBUG_CODE`
//!   blocks, `NSidedPatchRebuild` (upstream "does not work"; its only call is commented
//!   out) and `RebuildBrepAll` (`#if 0`).
//! - **Statuses.** Upstream logs and ignores many statuses (`SE`, ignored calls): those
//!   stay ignored except for cancellations, unported calls and refused projections.
//!   Patch construction also stops on a failed Boolean or merge. Its operands
//!   may be partly edited and their attributes may not have been restored.
//!   A status upstream returns becomes the
//!   `Err` of the Rust call; `SM_ERR_ASSERT_FAILURE` (`AERN`) is
//!   [`SolidError::Upstream`] with that code. `AddFeature` returning `NULL` is `None`.
//! - **Marks.** The executive locks and releases a mark in its constructor, as
//!   upstream's local `SmNewMarkAndLock` (so the mark is not held afterwards); the
//!   marks set on the base B-rep's objects persist in the executive's [`Marks`] store,
//!   as upstream's live on the objects for the next `AddFeature`.
//! - **Curve equality.** `*pBaseCurve == *pFeatCurve` is [`Curve::approx_eq`] (the
//!   virtual `operator==`).
//! - **`RestoreFeatures`.** Upstream removes `m_sFeatures[ii]` while iterating a copy by
//!   the same index, so after the first restored feature it drops the wrong entry and
//!   keeps a deleted feature in its list (use after free,
//!   UB-277). The port removes each
//!   restored feature itself; for at most one restored feature (the only case without
//!   undefined behaviour upstream) the two agree.
//! - **`ValidatePatch`'s intersection test.** Upstream compares
//!   `sPtClass.GetClassType()` (the static class id) with `SM_PC_FACE`, so the test never
//!   rejects a patch (WR-640). The port keeps this except when two independently
//!   closed patches intersect. Their joint reconstruction checks the trimmed
//!   intersection intervals on both faces and rejects isolated contacts with
//!   retained faces away from the original rims.
//! - **Open base.** Upstream's `DoDefeature` returns success when a feature's base patch
//!   could not be built, with the feature's faces cut out of the base and the hole open
//!   (WR-656), for the caller to put back with `RestoreFeatures`.
//!   [`FeatureExecutive::do_defeature`] puts such a feature back itself and returns it
//!   ([`KeptFeature`]); when no feature comes off it refuses with `SM_ERR` and puts the
//!   base back. No base is handed back open.
//! - **Notifications.** B-rep edits run on arena-only notification records
//!   ([`crate::topology::brep::p2::ArenaNotifyState`]; a copy's records cover both
//!   B-reps), as upstream's objects notify their context. `PartitionFeature`'s and
//!   `RestoreFeature`'s `CopyFaces`, and the patch copies of `ExtSurfaceRebuild` and
//!   `ApplyPatches`, run on a [`crate::topology::brep::p2::CopyNotifyState`] holding both
//!   B-reps' own attributes, so each attribute reaches the copies as its behaviour says
//!   (`SM_NO_COPY`), as upstream's live on the objects.
//! - No recursion.

use std::collections::BTreeMap;

use crate::boolean::merge::p3::BooleanDriver;
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::boolean::BooleanFailure;
use crate::error::defeature::DefeatureFailure;
use crate::error::{
    ignore_status, EntityRef, Failure, Reason, Result, SolidError, SM_ERR, SM_ERR_ASSERT_FAILURE,
    SM_ERR_NULL_POINTER,
};
use crate::geom::a_object::BooleanOperation;
use crate::geom::context::{with_mark_lock, MarkType, ALL_MARKS};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::{self, SmallTopoType};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_drop_lib::boundary_moves::refused_projection;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::topology::brep::p1 as bp1;
use crate::topology::face::p3::{
    FaceBreps, FaceIntersectOptions, FaceIntersection, IntersectObjects,
};
use crate::topology::topology_traverser::{self as traverser, Entity, Marks};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, LoopId, VertexId};

mod annular;
mod trim_neighbours;

const OP: &str = "blend::feature_executive";

/// A defect ([`BlendFailure::Defect`]) of the executive, with the status `SM_ERR` of the
/// `SE(SM_ERR)` it replaces.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    SolidError::blend(OP, BlendFailure::Defect { why })
}

/// A defect ([`BlendFailure::Defect`]) of an object the kernel built that is not there, with
/// the status `SM_ERR_NULL_POINTER` of the `NER` it replaces.
#[track_caller]
fn broken_link(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// A cause about the caller's input, keeping the status `status` of the site it replaces.
#[track_caller]
fn input_error(cause: BlendFailure, status: i32) -> SolidError {
    Failure::new(OP, cause).with_status(status).into_error()
}

/// Why a chain start is past the sorted loop edges.
const CHAIN_START_PAST_EDGES: &str = "a chain start is past the sorted loop edges, though \
     the edge chaining records each start as the index where a chain begins in that list";
/// Why a loop index is past the feature's loops.
const LOOP_INDEX_PAST_LOOPS: &str = "a loop index is past the feature's loops, though every \
     index runs over that list and nothing removes a loop while its patches are built";
/// Why the feature has no first loop where its patches are joined.
const NO_FIRST_LOOP: &str = "the feature has no first loop, though its patches are joined \
     only when it has more than one loop";
/// Why the feature B-rep is gone.
const FEATURE_BREP_GONE: &str = "the feature B-rep is gone, though partitioning makes it \
     before any step that reads it, and only putting the feature back takes it";
/// Why a patch the loops recorded is not in the executive's list.
const PATCH_GONE: &str = "a patch id a loop recorded has no patch in the executive's list, \
     though a patch is added before its id is recorded and is taken out only while it is \
     validated";
/// Why a rebuilt loop has no base patch during the crossing check.
const LOOP_BASE_PATCH_GONE: &str = "a rebuilt loop has no base patch, though extending \
     each loop records its patch before the closed pair is compared";
/// Why a chain start of the chained loop curves is past them.
const CURVE_CHAIN_PAST_CURVES: &str = "a chain start of the chained loop curves is past \
     them, though the chaining records each start as the index where a chain begins in its \
     own list";
/// Why the boolean's primary B-rep is gone.
const PRIMARY_GONE: &str = "the exclusive-or boolean returned no result and its primary \
     B-rep is gone, though the boolean hands the primary back when it builds no new result";
/// Why the first loop has no joined base patch.
const JOINED_PATCH_GONE: &str = "the first loop has no base patch, though joining the \
     loops' base patches made it hold the joined patch";
/// Why a base loop edge has no copy in the feature B-rep.
const LOOP_EDGE_NOT_COPIED: &str = "a base loop edge has no edge of the same curve in the \
     feature B-rep, though that B-rep was copied from the faces along the edge, curves and all";

/// How the void a feature leaves is filled (`SmRebuildBrepType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RebuildBrepType {
    /// `SM_RB_NONE`: leave the hole (an empty patch).
    None = 0,
    /// `SM_RB_PLANAR_CAP`: a planar face on the loop edges when they are planar.
    PlanarCap = 1,
    /// `SM_RB_EXTEND_SURFACE`: G1 extensions of the surfaces along the loop edges.
    #[default]
    ExtendSurface = 2,
    /// `SM_RB_FROM_OTHER_BREP`: the extended-surface patch of the other B-rep (the
    /// feature's from the base or the base's from the feature).
    FromOtherBrep = 3,
}

/// Index of a patch B-rep in the executive's patch list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PatchId(pub usize);

/// A closed loop of edges between a feature and its base (`SmFeatureLoop`).
#[derive(Debug, Clone)]
pub struct FeatureLoop {
    /// `m_sBaseEdges`: the loop's edges in the base B-rep.
    pub base_edges: Vec<EdgeId>,
    /// `m_sFeatEdges`: the matching edges in the feature B-rep.
    pub feat_edges: Vec<EdgeId>,
    /// `m_sBSourceFaces`: faces used to construct the most recent patch (upstream
    /// never fills it: `ExtSurfaceRebuild`'s output is `NotUsed`).
    pub b_source_faces: Vec<FaceId>,
    /// `m_eBaseRBType`.
    pub base_rb_type: RebuildBrepType,
    /// `m_eFeatRBType`.
    pub feat_rb_type: RebuildBrepType,
    /// `m_pBasePatch`.
    pub base_patch: Option<PatchId>,
    /// `m_pFeatPatch`.
    pub feat_patch: Option<PatchId>,
    /// `m_bUseBPatch`.
    pub use_b_patch: bool,
    /// `m_bUseFPatch`.
    pub use_f_patch: bool,
    /// `m_bTriedExtSurf`.
    pub tried_ext_surf: bool,
    /// `m_dBaseExtDist` (negative: estimated from the loop's size).
    pub base_ext_dist: f64,
    /// `m_dFeatExtDist`.
    pub feat_ext_dist: f64,
    /// Not upstream (#3218): why the loop's base patch was not built, when its construction
    /// said ([`DefeatureFailure`]).
    pub limit: Option<DefeatureFailure>,
    /// Not upstream: the error the loop's base patch's construction failed with, kept as the
    /// cause of [`BlendFailure::KeptFeatureLeavesBaseOpen`].
    pub cause: Option<SolidError>,
}

impl FeatureLoop {
    /// `SmFeatureLoop(rBaseEdges, eBaseRBType, eFeatRBType)` (also its private copy
    /// constructor, which copies these three only).
    #[must_use]
    pub fn new(
        base_edges: Vec<EdgeId>,
        base_rb_type: RebuildBrepType,
        feat_rb_type: RebuildBrepType,
    ) -> Self {
        Self {
            base_edges,
            feat_edges: Vec::new(),
            b_source_faces: Vec::new(),
            base_rb_type,
            feat_rb_type,
            base_patch: None,
            feat_patch: None,
            use_b_patch: true,
            use_f_patch: true,
            tried_ext_surf: false,
            base_ext_dist: -1.,
            feat_ext_dist: -1.,
            limit: None,
            cause: None,
        }
    }

    /// `GetUniquePatches`: the base and feature patches, once when they are the same
    /// (upstream then adds it even when it is `NULL`).
    #[must_use]
    pub fn unique_patches(&self) -> Vec<Option<PatchId>> {
        // If the same patch was used for both, return once
        if self.base_patch == self.feat_patch {
            return vec![self.base_patch];
        }
        // Else return the individual patches
        let mut out = Vec::new();
        if self.base_patch.is_some() {
            out.push(self.base_patch);
        }
        if self.feat_patch.is_some() {
            out.push(self.feat_patch);
        }
        out
    }

    /// `GetIndexInFeature`: this loop's index in `feature`, 0 when it is not there.
    #[must_use]
    pub fn index_in_feature(&self, feature: &Feature, this: usize) -> usize {
        if this < feature.loops.len() {
            this
        } else {
            0
        }
    }
}

/// Not upstream: a face along a loop that the base patch closes with a flat cap in a plane
/// instead of extending it. A round removed from the middle of a tangent chain leaves the next
/// round running smoothly into the gap at one of its ends, where its extension only touches
/// the others; the cap across the round's end, in the plane of that end, closes the gap there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndCap {
    /// The face along the loop that is capped rather than extended.
    pub face: FaceId,
    /// The centre of the round's end section, in the cap's plane.
    pub origin: Point3,
    /// The cap plane's unit normal.
    pub normal: Vec3,
    /// The radius of the round's end section: the cap is open within that circle, so the
    /// section's arc along the loop bounds the piece of the cap the patch keeps.
    pub radius: f64,
}

/// Not upstream: a round's surface as [`round_section`] reads it, from its frame (an origin and
/// the frame's x and y axes, its axis their cross product).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RoundSurface {
    /// Radius `radius` about the axis through `origin`.
    Cylinder {
        /// A point of the axis.
        origin: Point3,
        /// The frame's x axis.
        x_axis: Vec3,
        /// The frame's y axis.
        y_axis: Vec3,
        /// The radius.
        radius: f64,
    },
    /// Circles of `minor_radius` about the spine, the circle of `major_radius` about `centre`
    /// square to the axis.
    Torus {
        /// The centre of the spine.
        centre: Point3,
        /// The frame's x axis.
        x_axis: Vec3,
        /// The frame's y axis.
        y_axis: Vec3,
        /// The spine's radius.
        major_radius: f64,
        /// The sections' radius (its sign ignored).
        minor_radius: f64,
    },
}

/// Not upstream: one of a round's sections, a circle square to its run: its centre, the unit
/// normal of its plane and its radius. A cylinder's sections are the circles of its radius about
/// its axis, square to it; a torus's the circles of its minor radius about its spine, in the
/// planes through its axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundSection {
    /// The circle's centre.
    pub centre: Point3,
    /// The unit normal of its plane.
    pub normal: Vec3,
    /// Its radius.
    pub radius: f64,
}

impl RoundSection {
    /// Whether the two sections lie in one plane within `tol`.
    #[must_use]
    pub fn same_plane(&self, other: &Self, tol: f64) -> bool {
        self.normal.cross(other.normal).length() <= tol
            && (other.centre - self.centre).dot(self.normal).abs() <= tol
    }

    /// The cap across the round's end at this section, closing face `face`.
    #[must_use]
    pub fn cap(&self, face: FaceId) -> EndCap {
        EndCap {
            face,
            origin: self.centre,
            normal: self.normal,
            radius: self.radius,
        }
    }
}

/// Not upstream: shorter distances to extend a feature's neighbours by where the automatic one
/// leaves its patch open (a long round's loop extends a curved neighbour round past where it
/// meets the others): a quarter, a sixteenth and a sixty-fourth of the diagonal of `b`'s exact
/// box, longest first.
///
/// # Errors
/// The box's error.
pub fn shorter_ext_dists(k: &Kernel, b: &Brep) -> Result<[f64; 3]> {
    let size = crate::query::brep::calculate_tight_bounding_box(k, b)?
        .size()
        .length()
        .max(1e-9);
    Ok([size / 4.0, size / 16.0, size / 64.0])
}

/// Not upstream: the tolerance an edge's points are tested on a round's section with, ten times
/// the larger of the body's and the edge's.
#[must_use]
pub fn round_section_tolerance(body: f64, edge: f64) -> f64 {
    10.0 * body.max(edge)
}

/// Not upstream: the section of `surface` that every one of `points` lies on within `tol`;
/// `None` when they are not on one of its sections (or the frame has no axis).
#[must_use]
pub fn round_section(surface: &RoundSurface, points: &[Point3], tol: f64) -> Option<RoundSection> {
    let first = *points.first()?;
    match *surface {
        RoundSurface::Cylinder {
            origin,
            x_axis,
            y_axis,
            radius,
        } => {
            let z = x_axis.cross(y_axis).unitize().ok()?;
            let station = (first - origin).dot(z);
            points
                .iter()
                .all(|&q| {
                    let along = (q - origin).dot(z);
                    let off = (q - origin) - z * along;
                    (along - station).abs() <= tol && (off.length() - radius).abs() <= tol
                })
                .then_some(RoundSection {
                    centre: origin + z * station,
                    normal: z,
                    radius,
                })
        }
        RoundSurface::Torus {
            centre,
            x_axis,
            y_axis,
            major_radius,
            minor_radius,
        } => {
            let z = x_axis.cross(y_axis).unitize().ok()?;
            let flat = (first - centre) - z * (first - centre).dot(z);
            let out = flat.unitize().ok()?;
            let normal = z.cross(out).unitize().ok()?;
            let spine = centre + out * major_radius;
            let minor = minor_radius.abs();
            points
                .iter()
                .all(|&q| {
                    (q - centre).dot(normal).abs() <= tol
                        && (q - centre).dot(out) > 0.0
                        && ((q - spine).length() - minor).abs() <= tol
                })
                .then_some(RoundSection {
                    centre: spine,
                    normal,
                    radius: minor,
                })
        }
    }
}

/// A feature: connected faces of a B-rep bounded by feature loops (`SmFeature`).
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // upstream's SmFeature flags
pub struct Feature {
    /// `m_sFeatureLoops`.
    pub loops: Vec<FeatureLoop>,
    /// `m_sFaces`: the feature's faces in the base B-rep, and after partitioning the
    /// faces of the feature B-rep.
    pub faces: Vec<FaceId>,
    /// `m_pFBrep`: the feature B-rep made by partitioning.
    pub fbrep: Option<Brep>,
    /// `m_bIsPartitioned`.
    pub is_partitioned: bool,
    /// `m_bDefeatureReady`.
    pub defeature_ready: bool,
    /// `m_bBaseRebuilt`.
    pub base_rebuilt: bool,
    /// `m_bFeatRebuilt`.
    pub feat_rebuilt: bool,
    /// `m_bBaseWasApplied`.
    pub base_was_applied: bool,
    /// `m_bFeatWasApplied`.
    pub feat_was_applied: bool,
    /// `m_bCanRestore`.
    pub can_restore: bool,
    /// `m_bJoinedPatches`.
    pub joined_patches: bool,
    /// Two independently closed base patches crossed and were trimmed to their shared edge.
    pub trimmed_crossing_base_patches: bool,
    /// `m_bUseBPatchForF`.
    pub use_b_patch_for_f: bool,
    /// Not upstream: the faces of the base along the loops capped, not extended, by the base
    /// patch ([`EndCap`]).
    pub end_caps: Vec<EndCap>,
}

impl Feature {
    fn refuse_projection(&mut self, error: SolidError) {
        self.feat_rebuilt = false;
        if self.use_b_patch_for_f {
            self.base_rebuilt = false;
        }
        if !self.base_rebuilt {
            self.trimmed_crossing_base_patches = false;
            // A join is a retry. The first failure can be on any loop.
            if self.loops.iter().all(|l| l.cause.is_none()) {
                if let Some(first) = self.loops.first_mut() {
                    first.cause = Some(error);
                }
            }
        }
    }

    /// `SetBaseExtDist(double)`: every loop's base extension distance.
    pub fn set_base_ext_dist(&mut self, ext_distance: f64) {
        for l in &mut self.loops {
            l.base_ext_dist = ext_distance;
        }
    }

    /// `SetBaseExtDist(SmTArray<double>)`: one distance per loop.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` without one distance per loop.
    pub fn set_base_ext_dists(&mut self, ext_distances: &[f64]) -> Result<()> {
        if ext_distances.len() != self.loops.len() {
            return Err(SolidError::invalid_input(
                OP,
                "Need a 1-1 correspondance for FeatureLoops and dExtDistances",
            ));
        }
        for (l, &d) in self.loops.iter_mut().zip(ext_distances) {
            l.base_ext_dist = d;
        }
        Ok(())
    }

    /// `SetFeatureExtDist(double)`: every loop's feature extension distance.
    pub fn set_feature_ext_dist(&mut self, ext_distance: f64) {
        for l in &mut self.loops {
            l.feat_ext_dist = ext_distance;
        }
    }

    /// `SetFeatureExtDist(SmTArray<double>)`: one distance per loop.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` without one distance per loop.
    pub fn set_feature_ext_dists(&mut self, ext_distances: &[f64]) -> Result<()> {
        if ext_distances.len() != self.loops.len() {
            return Err(SolidError::invalid_input(
                OP,
                "Need a 1-1 correspondance for FeatureLoops and dExtDistances",
            ));
        }
        for (l, &d) in self.loops.iter_mut().zip(ext_distances) {
            l.feat_ext_dist = d;
        }
        Ok(())
    }

    /// `SetBaseRBType(SmRebuildBrepType)`: every loop's base rebuild type.
    pub fn set_base_rb_type(&mut self, rb_type: RebuildBrepType) {
        for l in &mut self.loops {
            l.base_rb_type = rb_type;
        }
    }

    /// `SetBaseRBType(SmTArray<SmRebuildBrepType>)`: one type per loop.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` without one type per loop.
    pub fn set_base_rb_types(&mut self, rb_types: &[RebuildBrepType]) -> Result<()> {
        if rb_types.len() != self.loops.len() {
            return Err(SolidError::invalid_input(
                OP,
                "Need a 1-1 correspondance for FeatureLoops and sRBTypes",
            ));
        }
        for (l, &t) in self.loops.iter_mut().zip(rb_types) {
            l.base_rb_type = t;
        }
        Ok(())
    }

    /// `SetFeatureRBType(SmRebuildBrepType)`: every loop's feature rebuild type.
    pub fn set_feature_rb_type(&mut self, rb_type: RebuildBrepType) {
        for l in &mut self.loops {
            l.feat_rb_type = rb_type;
        }
    }

    /// `SetFeatureRBType(SmTArray<SmRebuildBrepType>)`: one type per loop.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` without one type per loop.
    pub fn set_feature_rb_types(&mut self, rb_types: &[RebuildBrepType]) -> Result<()> {
        if rb_types.len() != self.loops.len() {
            return Err(SolidError::invalid_input(
                OP,
                "Need a 1-1 correspondance for FeatureLoops and sRBTypes",
            ));
        }
        for (l, &t) in self.loops.iter_mut().zip(rb_types) {
            l.feat_rb_type = t;
        }
        Ok(())
    }
}

/// The defeaturing executive over a base B-rep (`SmFeatureExecutive`).
#[derive(Debug)]
pub struct FeatureExecutive<'a> {
    /// `m_pBaseBrep`: the original B-rep, which becomes the base.
    base: &'a mut Brep,
    /// `m_sFeatures`.
    features: Vec<Feature>,
    /// `m_eMarkType`.
    mark: MarkType,
    /// The marks upstream keeps on the base B-rep's objects.
    marks: Marks,
    /// The patch B-reps the loops index (upstream's `new SmBrep` patches).
    patches: Vec<Option<Brep>>,
}

impl<'a> FeatureExecutive<'a> {
    /// `SmFeatureExecutive(crContext, rOriginalBrep)`: takes an unlocked mark (advanced,
    /// locked and released again by the constructor's local lock).
    ///
    /// # Errors
    ///
    /// Those of the mark lock.
    pub fn new(k: &mut Kernel, original: &'a mut Brep) -> Result<Self> {
        // increment and lock an unlocked mark
        let mark = with_mark_lock(k, ALL_MARKS, |_, m| m)?;
        Ok(Self {
            base: original,
            features: Vec::new(),
            mark,
            marks: Marks::default(),
            patches: Vec::new(),
        })
    }

    /// `GetBaseBrep`.
    #[must_use]
    pub fn base_brep(&self) -> &Brep {
        self.base
    }

    /// `GetFeatures`.
    #[must_use]
    pub fn features(&self) -> &[Feature] {
        &self.features
    }

    /// The two retained supports whose surfaces can span a feature's circular
    /// boundary loops. Call after adding the feature, before partitioning the base.
    /// [`Self::do_defeature`] checks the extension lengths and the other retained faces.
    ///
    /// # Errors
    ///
    /// An invalid feature index, or failure to read its boundary geometry.
    pub fn annular_supports(&self, k: &Kernel, feature: usize) -> Result<Option<[FaceId; 2]>> {
        let feature = self
            .features
            .get(feature)
            .ok_or_else(|| SolidError::invalid_input(OP, "the feature index is out of range"))?;
        Ok(annular::Closure::of(k, self.base, feature)?.map(|c| c.supports()))
    }

    /// `GetFeatures`, mutably (for the per-feature setters).
    pub fn features_mut(&mut self) -> &mut [Feature] {
        &mut self.features
    }

    /// `GetFeatureBreps`: each feature's B-rep (`None` before partitioning).
    #[must_use]
    pub fn feature_breps(&self) -> Vec<Option<&Brep>> {
        self.features.iter().map(|f| f.fbrep.as_ref()).collect()
    }

    /// The feature B-reps, given to the caller (upstream's caller deletes them).
    #[must_use]
    pub fn into_feature_breps(self) -> Vec<Option<Brep>> {
        self.features.into_iter().map(|f| f.fbrep).collect()
    }

    /// A patch B-rep of the executive.
    #[must_use]
    pub fn patch(&self, id: PatchId) -> Option<&Brep> {
        self.patches.get(id.0).and_then(Option::as_ref)
    }

    /// `SetBaseExtDist`: every feature's loops.
    pub fn set_base_ext_dist(&mut self, ext_distance: f64) {
        for f in &mut self.features {
            f.set_base_ext_dist(ext_distance);
        }
    }

    /// Not upstream: every feature's base patch caps `caps`' faces instead of extending them
    /// ([`EndCap`]).
    pub fn set_end_caps(&mut self, caps: &[EndCap]) {
        for f in &mut self.features {
            f.end_caps = caps.to_vec();
        }
    }

    /// `SetFeatureExtDist`: every feature's loops.
    pub fn set_feature_ext_dist(&mut self, ext_distance: f64) {
        for f in &mut self.features {
            f.set_feature_ext_dist(ext_distance);
        }
    }

    /// `SetBaseRBType`: every feature's loops.
    pub fn set_base_rb_type(&mut self, rb_type: RebuildBrepType) {
        for f in &mut self.features {
            f.set_base_rb_type(rb_type);
        }
    }

    /// `SetFeatureRBType`: every feature's loops.
    pub fn set_feature_rb_type(&mut self, rb_type: RebuildBrepType) {
        for f in &mut self.features {
            f.set_feature_rb_type(rb_type);
        }
    }

    /// `AddFeatureInternal`: a feature of `loops` collected from `face`; `None` when the
    /// loops do not partition the B-rep.
    fn add_feature_internal(
        &mut self,
        k: &mut Kernel,
        face: FaceId,
        loops: Vec<FeatureLoop>,
    ) -> Result<Option<usize>> {
        // Create the feature and add the loops
        let mut feature = Feature {
            loops,
            ..Feature::default()
        };
        let stat = collect_faces(k, self.base, &mut self.marks, self.mark, &mut feature, face);
        match stat {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // SE_MSG(SM_ERR, "Feature edges do not partition the brep")
            Err(_) => return Ok(None),
        }
        self.features.push(feature);
        Ok(Some(self.features.len() - 1))
    }

    /// `AddFeature(pFace, rFLoops)`: a feature bounded by caller-made loops (copied, as
    /// upstream's copy constructor: only their edges and rebuild types); the feature's
    /// index, `None` when the loops do not partition the B-rep.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] and dangling ids.
    pub fn add_feature_with_loops(
        &mut self,
        k: &mut Kernel,
        face: FaceId,
        loops: &[FeatureLoop],
    ) -> Result<Option<usize>> {
        let copies = loops
            .iter()
            .map(|l| FeatureLoop::new(l.base_edges.clone(), l.base_rb_type, l.feat_rb_type))
            .collect();
        self.add_feature_internal(k, face, copies)
    }

    /// `AddFeature(pFace, rLoopEdges, eOptBaseRBType, eOptFeatureRBType)`: the loop
    /// edges are sorted into chains, one loop each (all of them one loop when they
    /// cannot be sorted).
    ///
    /// # Errors
    ///
    /// As [`FeatureExecutive::add_feature_with_loops`].
    pub fn add_feature_with_edges(
        &mut self,
        k: &mut Kernel,
        face: FaceId,
        loop_edges: &[EdgeId],
        base_rb_type: RebuildBrepType,
        feature_rb_type: RebuildBrepType,
    ) -> Result<Option<usize>> {
        let mut floops = Vec::new();
        // Use topology traverser to sort edges into loops
        let mut sorted = loop_edges.to_vec();
        let mut chain_start = Vec::new();
        let stat = fix_edge_chain_list(self.base, &mut sorted, &mut chain_start);
        match stat {
            Ok(()) => {
                let n_chains = chain_start.len();
                for ii in 0..n_chains {
                    let end = if ii + 1 == n_chains {
                        sorted.len()
                    } else {
                        *chain_start
                            .get(ii + 1)
                            .ok_or_else(|| defect(CHAIN_START_PAST_EDGES))?
                    };
                    let start = *chain_start
                        .get(ii)
                        .ok_or_else(|| defect(CHAIN_START_PAST_EDGES))?;
                    let edges = sorted
                        .get(start..end)
                        .ok_or_else(|| defect(CHAIN_START_PAST_EDGES))?
                        .to_vec();
                    floops.push(FeatureLoop::new(edges, base_rb_type, feature_rb_type));
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {
                // Treat edge loops as a single SmFeatureLoop
                floops.push(FeatureLoop::new(
                    loop_edges.to_vec(),
                    base_rb_type,
                    feature_rb_type,
                ));
            }
        }
        // Pass the call along and return
        self.add_feature_with_loops(k, face, &floops)
    }

    /// `AddFeature(sFaces, eOptBaseRBType, eOptFeatureRBType)`: a feature of contiguous
    /// faces, bounded by their manifold edges with one face in the feature; `None` for
    /// no faces or when the boundary does not partition the B-rep.
    ///
    /// # Errors
    ///
    /// As [`FeatureExecutive::add_feature_with_loops`].
    pub fn add_feature(
        &mut self,
        k: &mut Kernel,
        faces: &[FaceId],
        base_rb_type: RebuildBrepType,
        feature_rb_type: RebuildBrepType,
    ) -> Result<Option<usize>> {
        let Some(&face) = faces.first() else {
            // SE_MSG(SM_ERR, "Adding a feature requires at least one face")
            return Ok(None);
        };
        // Get all the edges from sFaces
        let mut feature_edges: Vec<EdgeId> = Vec::new();
        for &f in faces {
            for e in face_edges(self.base, f, false)? {
                if !feature_edges.contains(&e) {
                    feature_edges.push(e);
                }
            }
        }
        // Determine which feature edges are on the boundary (will make SmFeatureLoops)
        let mut boundary = Vec::new();
        for &e in &feature_edges {
            let edge_faces = edge::faces(self.base, e, None)?;
            let common = edge_faces.iter().filter(|f| faces.contains(f)).count();
            // Each boundary edge must be manifold, with one face in and one face out
            if common == 1 && edge_faces.len() == 2 {
                boundary.push(e);
            }
        }
        // Use first face, since known to exist
        self.add_feature_with_edges(k, face, &boundary, base_rb_type, feature_rb_type)
    }

    /// `DoDefeature`: partitions each feature, builds its patches and applies them
    /// (their statuses ignored); the base B-rep is edited in place.
    ///
    /// Not upstream (WR-656): a feature that was not partitioned, or whose base patch could
    /// not be built, is not taken off. Upstream leaves its hole open, with success, for the
    /// caller to put back with `RestoreFeatures`. A batch containing an annular closure
    /// puts a refused partition back immediately so subsequent closures see a closed
    /// body. Other batches restore their kept features at the end. The kept features are returned,
    /// each naming the base loop edge of its open hole and, when its patch's construction
    /// said, why it was not built ([`KeptFeature::limit`], #3218), and the executive drops
    /// them, as `RestoreFeatures` does. When no feature comes off, the call is refused at the
    /// first kept feature's loop edge, with its limit ([`Reason::Defeature`]) or `SM_ERR`; a feature that cannot be put back (one whose
    /// partition failed part way has nothing to restore) refuses the call too. Every exit
    /// that is not a success, these refusals, an unported callee and a cancellation, puts the
    /// base B-rep back as it was (a [`Brep::snapshot`] taken first, on every call: a copy of
    /// the base is the price of that guarantee) and drops the executive's features, so a
    /// failed call leaves the base untouched.
    ///
    /// After a partial success the kept features are gone from [`Self::features`], so the
    /// indices [`KeptFeature::feature`] names (those when the call began) no longer index it.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from a callee and [`SolidError::Cancelled`]; dangling ids;
    /// [`SolidError::Failed`] with [`Reason::Defeature`] (the first kept feature's limit),
    /// or `SM_ERR` where its construction named none, at a loop edge of the base when no
    /// feature comes off and one was kept; `SM_ERR` when a kept feature cannot be put back.
    /// The base is put back as it was in each case.
    pub fn do_defeature(&mut self, k: &mut Kernel) -> Result<Vec<KeptFeature>> {
        let saved = self.base.snapshot()?;
        match self.take_off(k) {
            Ok(kept) => Ok(kept),
            Err(e) => {
                self.put_back(saved);
                Err(e)
            }
        }
    }

    /// The base put back as `saved` and the executive's features, patches and marks dropped
    /// ([`Self::do_defeature`]'s failed exits).
    fn put_back(&mut self, saved: crate::topology::Snapshot) {
        self.base.restore(saved);
        self.features.clear();
        self.patches.clear();
        self.marks = Marks::default();
    }

    /// Whether the one feature is a ring, between two loops, whose removal must shrink a face
    /// along it ([`trim_neighbours::ring_has_shrinking_neighbour`]): [`Self::do_defeature`] only
    /// extends them, and [`Self::take_off_shrinking_ring`] is for these.
    ///
    /// # Errors
    ///
    /// Those of the topology reads.
    pub fn ring_shrinks_a_neighbour(&self, k: &Kernel) -> Result<bool> {
        match self.features.as_slice() {
            [ring] => trim_neighbours::ring_has_shrinking_neighbour(k, self.base, ring),
            _ => Ok(false),
        }
    }

    /// Removes the one feature, a ring between two loops, by rebuilding the faces along it whole
    /// ([`trim_neighbours::remove`]). `Ok(false)` where they do not close; the base is then as it
    /// was.
    ///
    /// # Errors
    ///
    /// Those of the kernel calls it makes, unported and cancelled ones among them.
    pub fn take_off_shrinking_ring(&mut self, k: &mut Kernel) -> Result<bool> {
        match self.features.as_mut_slice() {
            [ring] => trim_neighbours::remove(k, self.base, ring, &mut []),
            _ => Ok(false),
        }
    }

    /// [`Self::do_defeature`]'s work on the base, which the caller puts back on any error.
    fn take_off(&mut self, k: &mut Kernel) -> Result<Vec<KeptFeature>> {
        let mut kept: Vec<KeptFeature> = Vec::new();
        let mut untouched = Vec::new();
        let mut off = 0;
        // A joint patch needs a closed base. Find out before any partition can open
        // it, but compute each closure on the current body when its turn comes.
        let mut batch_has_annular_closure = false;
        if self.features.len() > 1 {
            for feature in &self.features {
                if annular::Closure::of(k, self.base, feature)?.is_some() {
                    batch_has_annular_closure = true;
                    break;
                }
            }
        }
        for i in 0..self.features.len() {
            let Some((feature, pending)) =
                self.features.get_mut(i..).and_then(<[_]>::split_first_mut)
            else {
                continue;
            };
            // The base already carries its cut and no extracted patch is
            // pending. Its old rims were coalesced on the first execution.
            if feature.trimmed_crossing_base_patches
                && feature.base_was_applied
                && (feature.feat_was_applied || !feature.feat_rebuilt)
            {
                off += 1;
                continue;
            }
            if let Some(closure) = annular::Closure::of(k, self.base, feature)? {
                if let Some(limit) = closure.remove(k, self.base, feature, &mut self.patches)? {
                    untouched.push(i);
                    kept.push(KeptFeature {
                        feature: i,
                        open_loop: open_loop_edge(feature),
                        limit: Some(limit),
                    });
                } else {
                    off += 1;
                }
                continue;
            }
            // Select whole-neighbour reconstruction directly from the pre-partition geometry
            // when a planar neighbour must shrink (e.g. an oblique face flared out by a concave
            // root round): `ext_surface_rebuild`'s `manifold_xor` punches a hole out of shrinking
            // neighbours, so this branch handles that geometric class directly without attempting
            // and catching the growing-neighbour patch builder.
            let shrinks = trim_neighbours::has_shrinking_neighbour(k, self.base, feature)?;
            if shrinks != trim_neighbours::Shrinks::No {
                if trim_neighbours::remove(k, self.base, feature, pending)? {
                    off += 1;
                    continue;
                }
                if shrinks == trim_neighbours::Shrinks::InsideEdge {
                    untouched.push(i);
                    kept.push(KeptFeature {
                        feature: i,
                        open_loop: open_loop_edge(feature),
                        limit: None,
                    });
                    continue;
                }
            }
            // Partition cuts the selected faces out even when no patch can be built.
            // Only a batch with a joint patch needs the original arena ids put back here.
            let before = if batch_has_annular_closure {
                Some(self.base.snapshot()?)
            } else {
                None
            };
            let first_patch = self.patches.len();
            let material_faces = retained_material_faces(self.base, feature);
            keep_unported(partition_feature(k, self.base, feature))?;
            build_patches(k, self.base, feature, &mut self.patches)?;
            // `build_patches` marks the feature rebuilt before it refuses an unpartitioned
            // one, so both are read
            if feature.is_partitioned && feature.base_rebuilt {
                // Only a proved joint reconstruction needs the original material
                // boundary. Independent caps use their established rebuild path.
                let material_faces = if feature.trimmed_crossing_base_patches {
                    material_faces?
                } else {
                    Vec::new()
                };
                let applied =
                    apply_patches(k, self.base, feature, &mut self.patches, &material_faces);
                if feature.trimmed_crossing_base_patches {
                    applied?;
                } else {
                    keep_unported(applied)?;
                }
                if feature.base_rebuilt {
                    off += 1;
                    continue;
                }
            }
            // Its unfilled hole stays open until RestoreFeature puts it back below.
            kept.push(KeptFeature {
                feature: i,
                open_loop: open_loop_edge(feature),
                limit: open_loop(feature)
                    .and_then(|l| l.limit)
                    .or_else(|| feature.loops.iter().find_map(|l| l.limit)),
            });
            // Only a completed partition with the separated body could have been
            // restored. A failure during partition still refuses the batch below.
            if let Some(before) = before.filter(|_| {
                feature.is_partitioned && feature.can_restore && feature.fbrep.is_some()
            }) {
                self.base.restore(before);
                self.patches.truncate(first_patch);
                untouched.push(i);
            }
        }
        if kept.is_empty() {
            return Ok(kept);
        }
        let first = kept.first();
        let at = first.and_then(|f| f.open_loop).map(EntityRef::Edge);
        let refusal = if let (Some(limit), Some(at)) = (first.and_then(|f| f.limit), at) {
            // the kept feature's limit (#3218), at its open loop edge, keeping the error the
            // construction that named it failed with (the loop the limit was read from)
            let cause = first
                .and_then(|f| self.features.get(f.feature))
                .and_then(|feature| {
                    open_loop(feature)
                        .filter(|l| l.limit.is_some())
                        .or_else(|| feature.loops.iter().find(|l| l.limit.is_some()))
                })
                .and_then(|l| l.cause.clone());
            let f = Failure::new(OP, Reason::Defeature(limit)).at(at);
            match cause {
                Some(c) => f.caused_by(c).into_error(),
                None => f.into_error(),
            }
        } else {
            let cause = first
                .and_then(|f| self.features.get(f.feature))
                .and_then(|feature| {
                    open_loop(feature)
                        .and_then(|l| l.cause.clone())
                        .or_else(|| feature.loops.iter().find_map(|l| l.cause.clone()))
                });
            kept_feature_refusal(at, cause)
        };
        if off == 0 {
            return Err(refusal);
        }
        // in descending order, so each kept index is still its feature's when it is removed
        for f in kept.iter().rev() {
            let Some(feature) = self.features.get_mut(f.feature) else {
                return Err(refusal);
            };
            // A refused joint patch or a rolled-back partition left the feature intact.
            if !untouched.contains(&f.feature) {
                match restore_feature(k, self.base, feature) {
                    Ok(true) => {}
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Ok(false) | Err(_) => return Err(refusal),
                }
            }
            self.features.remove(f.feature);
        }
        Ok(kept)
    }

    /// `RestoreFeatures`: puts back the features that were partitioned but not
    /// rebuilt, and drops them (see the module docs for upstream's index slip).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from a callee.
    pub fn restore_features(&mut self, k: &mut Kernel) -> Result<()> {
        let mut ii = 0;
        while ii < self.features.len() {
            let Some(feature) = self.features.get_mut(ii) else {
                break;
            };
            match restore_feature(k, self.base, feature) {
                Ok(true) => {
                    self.features.remove(ii);
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(false) | Err(_) => ii += 1,
            }
        }
        Ok(())
    }
}

/// `DefeatureAndRebuild(crContext, prOriginalBrep, rFeatureFace, rLoopEdges,
/// prFeatureBrep, eRBBaseType, eRBFeatureType)`: one feature of `face` bounded by
/// `loop_edges` is defeatured from `original`; its feature B-rep.
///
/// # Errors
///
/// `SM_ERR_ASSERT_FAILURE` when no feature is made; those of
/// [`FeatureExecutive::do_defeature`].
pub fn defeature_and_rebuild_with_edges(
    k: &mut Kernel,
    original: &mut Brep,
    face: FaceId,
    loop_edges: &[EdgeId],
    base_rb_type: RebuildBrepType,
    feature_rb_type: RebuildBrepType,
) -> Result<Option<Brep>> {
    let mut ex = FeatureExecutive::new(k, original)?;
    let made = ex.add_feature_with_edges(k, face, loop_edges, base_rb_type, feature_rb_type)?;
    if made.is_none() {
        return Err(input_error(
            BlendFailure::NoFeatureMade,
            SM_ERR_ASSERT_FAILURE,
        ));
    }
    ex.do_defeature(k)?;
    Ok(ex.into_feature_breps().into_iter().next().flatten())
}

/// `DefeatureAndRebuild(crContext, prOriginalBrep, rFeatureFaces, prFeatureBrep,
/// eRBBaseType, eRBFeatureType)`: one feature of the contiguous `faces` is defeatured
/// from `original`; its feature B-rep.
///
/// # Errors
///
/// As [`defeature_and_rebuild_with_edges`].
pub fn defeature_and_rebuild(
    k: &mut Kernel,
    original: &mut Brep,
    faces: &[FaceId],
    base_rb_type: RebuildBrepType,
    feature_rb_type: RebuildBrepType,
) -> Result<Option<Brep>> {
    let mut ex = FeatureExecutive::new(k, original)?;
    let made = ex.add_feature(k, faces, base_rb_type, feature_rb_type)?;
    if made.is_none() {
        return Err(input_error(
            BlendFailure::NoFeatureMade,
            SM_ERR_ASSERT_FAILURE,
        ));
    }
    ex.do_defeature(k)?;
    Ok(ex.into_feature_breps().into_iter().next().flatten())
}

/// A status upstream ignores, but an unported callee still surfaces.
fn keep_unported(r: Result<()>) -> Result<()> {
    match r {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        _ => Ok(()),
    }
}

/// A projection refusal can leave the Boolean operands partly edited.
/// Propagate it so the caller can discard the affected reconstruction.
fn check_patch_status(status: Result<()>) -> Result<()> {
    match status {
        Err(e) if refused_projection(&e) => Err(e),
        other => keep_unported(other),
    }
}

/// Not upstream (WR-656): a feature [`FeatureExecutive::do_defeature`] kept on the base
/// because its base patch could not be built.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeptFeature {
    /// Its index in the executive's features when the call began.
    pub feature: usize,
    /// The base loop edge of the hole it would have left open.
    pub open_loop: Option<EdgeId>,
    /// Not upstream (#3218): why that loop's base patch was not built, when its
    /// construction said ([`DefeatureFailure`]).
    pub limit: Option<DefeatureFailure>,
}

/// Not upstream (WR-656): the first loop whose base patch is not used (else the first
/// loop), the place of the hole a refused feature would leave open.
fn open_loop(feature: &Feature) -> Option<&FeatureLoop> {
    feature
        .loops
        .iter()
        .find(|l| !l.use_b_patch)
        .or_else(|| feature.loops.first())
}

/// Not upstream (WR-656): [`open_loop`]'s first base edge.
fn open_loop_edge(feature: &Feature) -> Option<EdgeId> {
    open_loop(feature)?.base_edges.first().copied()
}

/// Whether `error` is the open-base refusal (not upstream, WR-656) of
/// [`FeatureExecutive::do_defeature`]: the kept feature's limit when its construction said
/// (#3218), else `SM_ERR`, at its open loop edge.
pub fn is_open_base_refusal(error: &SolidError) -> bool {
    match error {
        // the status, not the variant: a typed failure that replaced the `Upstream` (#13790)
        e if e.upstream_status() == Some(SM_ERR)
            && e.operation() == OP
            && matches!(e.entity(), Some(EntityRef::Edge(_))) =>
        {
            true
        }
        SolidError::Failed(f) => {
            f.operation == OP
                && matches!(f.reason, Reason::Defeature(_))
                && matches!(f.entity, Some(EntityRef::Edge(_)))
        }
        _ => false,
    }
}

/// Not upstream (WR-656): the open-base refusal when no construction named a limit, at `at`,
/// keeping `cause`, the error a base patch's construction failed with.
fn kept_feature_refusal(at: Option<EntityRef>, cause: Option<SolidError>) -> SolidError {
    let mut f = Failure::new(OP, BlendFailure::KeptFeatureLeavesBaseOpen);
    if let Some(at) = at {
        f = f.at(at);
    }
    match cause {
        Some(c) => f.caused_by(c).into_error(),
        None => f.into_error(),
    }
}

/// Not upstream (#3218): the limit a patch's construction refused with, when `error` is one
/// ([`DefeatureFailure`]).
fn limit_of(error: &SolidError) -> Option<DefeatureFailure> {
    match error {
        SolidError::Failed(f) => match f.reason {
            Reason::Defeature(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

/// Not upstream (#3218): a patch construction's refusal for `limit`, keeping `cause`.
fn limit_error(limit: DefeatureFailure, cause: Option<SolidError>) -> SolidError {
    let f = Failure::new(OP, Reason::Defeature(limit));
    match cause {
        Some(c) => f.caused_by(c).into_error(),
        None => f.into_error(),
    }
}

// ---- SmFeature -----------------------------------------------------------------------

/// `SmFeature::CollectFaces`: marks the loop edges, collects the faces connected to
/// `face` across unmarked edges, and checks that every loop edge has exactly two faces,
/// one of them in the feature.
fn collect_faces(
    k: &Kernel,
    base: &Brep,
    marks: &mut Marks,
    mark: MarkType,
    feature: &mut Feature,
    face: FaceId,
) -> Result<()> {
    // Mark the loop edges
    for l in &feature.loops {
        for &e in &l.base_edges {
            marks.mark(k, Entity::Edge(e), mark);
        }
    }
    // Collect all of the faces that make up the feature
    let mut faces = Vec::new();
    traverser::collect_faces(k, base, marks, Some(face), mark, &mut faces, None, None)?;
    feature.faces = faces;

    // Check that the loops provided bisect the BRep.
    for l in &feature.loops {
        for &e in &l.base_edges {
            let edge_faces = edge::faces(base, e, None)?;
            let [f0, f1] = edge_faces.as_slice() else {
                return Err(input_error(
                    BlendFailure::LoopDoesNotSplitBody { edge: e },
                    SM_ERR_ASSERT_FAILURE,
                ));
            };
            let m0 = marks.is_marked(k, Entity::Face(*f0), mark);
            let m1 = marks.is_marked(k, Entity::Face(*f1), mark);
            let is_bisection = (m0 && !m1) || (!m0 && m1);
            if !is_bisection {
                return Err(input_error(
                    BlendFailure::LoopDoesNotSplitBody { edge: e },
                    SM_ERR_ASSERT_FAILURE,
                ));
            }
        }
    }
    feature.defeature_ready = true;
    Ok(())
}

/// `SmFeature::CollectFeatureLoopEdges`: for each base loop edge, the first unused
/// feature B-rep edge whose curve equals its curve.
fn collect_feature_loop_edges(k: &Kernel, base: &Brep, feature: &mut Feature) -> Result<()> {
    let fbrep = feature
        .fbrep
        .as_ref()
        .ok_or_else(|| defect(FEATURE_BREP_GONE))?;
    let mut feature_edges = bp1::edges(fbrep, None)?;
    for l in &mut feature.loops {
        for &be in &l.base_edges {
            let base_curve = base.edge(be)?.curve.as_ref();
            let mut found = None;
            for (kk, &fe) in feature_edges.iter().enumerate() {
                let feat_curve = fbrep.edge(fe)?.curve.as_ref();
                // *pBaseCurve == *pFeatCurve (upstream dereferences both)
                let (Some(bc), Some(fc)) = (base_curve, feat_curve) else {
                    let edge = if base_curve.is_none() { be } else { fe };
                    return Err(input_error(
                        BlendFailure::BodyEdgeWithoutCurve { edge },
                        SM_ERR_NULL_POINTER,
                    ));
                };
                if bc.approx_eq(k, fc)? {
                    found = Some(kk);
                    break;
                }
            }
            if let Some(kk) = found {
                l.feat_edges.push(feature_edges.remove(kk));
            }
        }
        if l.feat_edges.len() != l.base_edges.len() {
            return Err(Failure::new(
                OP,
                BlendFailure::Defect {
                    why: LOOP_EDGE_NOT_COPIED,
                },
            )
            .with_status(SM_ERR_ASSERT_FAILURE)
            .into_error());
        }
    }
    Ok(())
}

/// `SmFeature::PartitionFeature`: copies the feature's faces into a new feature B-rep,
/// finds its loop edges there and removes the faces from the base.
fn partition_feature(k: &mut Kernel, base: &mut Brep, feature: &mut Feature) -> Result<()> {
    // No work, already partitioned
    if feature.is_partitioned {
        return Ok(());
    }
    // "Cannot partition Feature from Base": a caller may clear `defeature_ready` through
    // `features_mut`; the feature stays unpartitioned, and the caller reads `is_partitioned`
    // and passes on only unported or cancelled errors, so this is control flow
    if !feature.defeature_ready {
        return Ok(());
    }
    let fbrep = feature.fbrep.insert(new_brep(k)?);
    let save_base = base.editing_enabled();
    let save_feat = fbrep.editing_enabled();
    base.set_editing_enabled(true);
    fbrep.set_editing_enabled(true);
    let r = (|| -> Result<()> {
        // Copy faces from BaseBrep to FeatureBrep
        let fbrep = feature
            .fbrep
            .as_mut()
            .ok_or_else(|| defect(FEATURE_BREP_GONE))?;
        let (_, copied) = copy_faces_carrying(k, base, &feature.faces, fbrep, true)?;
        if !copied {
            return Err(defect(
                "copying the feature's faces into the new feature B-rep left some out, though \
                 they are faces of the base the copy reads and the merge keeps them together",
            ));
        }
        // Collect the loop edges on the Feature Brep
        keep_unported(collect_feature_loop_edges(k, base, feature))?;
        // Remove the faces from BaseBrep
        remove_faces(k, base, &feature.faces)?;
        Ok(())
    })();
    base.set_editing_enabled(save_base);
    if let Some(fb) = feature.fbrep.as_mut() {
        fb.set_editing_enabled(save_feat);
    }
    r?;
    // Update rFeature Faces
    let fbrep = feature
        .fbrep
        .as_ref()
        .ok_or_else(|| defect(FEATURE_BREP_GONE))?;
    feature.faces = bp1::faces(fbrep, None)?;
    feature.is_partitioned = true;
    feature.can_restore = true;
    Ok(())
}

/// `SmFeature::BuildPatches`: a base patch for every loop that has none (joined when
/// some fail and there are several loops), then the feature patches: the joined base
/// patch when every loop rebuilds the feature from the base, else one per loop.
fn build_patches(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &mut Feature,
    patches: &mut Vec<Option<Brep>>,
) -> Result<()> {
    if let Err(e) = build_base_patches(k, base, feature, patches) {
        return keep_unported(Err(e));
    }
    if !feature.is_partitioned {
        return Ok(());
    }
    // A successful empty face/face intersection leaves the individual caps in
    // place. A failure to classify the sheets is a solver error, not an empty
    // intersection. Only old patch-building statuses are handled as upstream.
    let crossing = feature.base_rebuilt && closed_patches_cross(k, &feature.loops, patches)?;
    match finish_patches(k, base, feature, patches, crossing) {
        Err(e) if refused_projection(&e) => {
            feature.refuse_projection(e);
            Ok(())
        }
        Err(e) if crossing => {
            let Some(limit) = limit_of(&e) else {
                return Err(e);
            };
            feature.base_rebuilt = false;
            feature.trimmed_crossing_base_patches = false;
            for l in &mut feature.loops {
                l.limit.get_or_insert(limit);
            }
            Ok(())
        }
        status => keep_unported(status),
    }
}

fn build_base_patches(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &mut Feature,
    patches: &mut Vec<Option<Brep>>,
) -> Result<()> {
    feature.base_rebuilt = true;
    feature.feat_rebuilt = true;

    // Feature must have been partitioned (the caller reads `is_partitioned`, and passes on
    // only an unported or cancelled error from here)
    if !feature.is_partitioned {
        return Ok(());
    }
    // Rebuild for the base
    for ii in 0..feature.loops.len() {
        let has_patch = feature
            .loops
            .get(ii)
            .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?
            .base_patch
            .is_some();
        // Skip loops that already have patches
        let stat = if has_patch {
            Ok(true)
        } else {
            build_patch(k, base, feature, patches, true, ii)
        };
        keep_unported(stat.clone().map(drop))?;
        let ok = matches!(stat, Ok(true));
        let l = feature
            .loops
            .get_mut(ii)
            .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?;
        l.cause = stat.err();
        if ok {
            l.use_b_patch = true;
        } else {
            feature.base_rebuilt = false;
            l.use_b_patch = false;
        }
    }

    Ok(())
}

fn finish_patches(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &mut Feature,
    patches: &mut Vec<Option<Brep>>,
    crossing: bool,
) -> Result<()> {
    let n_loops = feature.loops.len();
    if crossing {
        feature.base_rebuilt = false;
        join_patches(k, base, feature, patches, Side::Base, true)?;
        feature.trimmed_crossing_base_patches = true;
    } else if !feature.base_rebuilt {
        // Joining surviving patches cannot close a missing end of a bore.
        if n_loops < 2 || feature.loops.iter().any(|l| l.base_patch.is_none()) {
            return Ok(());
        }
        join_patches(k, base, feature, patches, Side::Base, false)?;
    }

    // Check if we are using the base patch for the feature
    feature.use_b_patch_for_f = true;
    for l in &feature.loops {
        if !feature.use_b_patch_for_f {
            break;
        }
        if l.feat_rb_type != RebuildBrepType::FromOtherBrep {
            feature.use_b_patch_for_f = false;
        }
    }

    if feature.joined_patches && feature.use_b_patch_for_f {
        // Get all edges from feature
        let mut edges = Vec::new();
        for l in &feature.loops {
            edges.extend_from_slice(&l.feat_edges);
        }
        let first = feature.loops.first().ok_or_else(|| defect(NO_FIRST_LOOP))?;
        let base_patch = first.base_patch;
        // Use merged patch if it will work for feature
        let fbrep = feature
            .fbrep
            .as_mut()
            .ok_or_else(|| defect(FEATURE_BREP_GONE))?;
        let curves = edge_curves(fbrep, &edges)?;
        let pid = base_patch.ok_or_else(|| broken_link(JOINED_PATCH_GONE))?;
        let mut patch = take_patch(patches, pid)?;
        let r = validate_patch(
            k,
            fbrep,
            &mut patch,
            &curves,
            None,
            feature.trimmed_crossing_base_patches,
        );
        put_patch(patches, pid, patch)?;
        feature.feat_rebuilt = r.is_ok();
        match r {
            Ok(()) => {
                if let Some(first) = feature.loops.first_mut() {
                    first.feat_patch = first.base_patch;
                }
            }
            Err(e) if crossing => return Err(e),
            Err(e) => check_patch_status(Err(e))?,
        }
    } else {
        // Rebuild for the feature
        for ii in 0..n_loops {
            let has_patch = feature
                .loops
                .get(ii)
                .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?
                .feat_patch
                .is_some();
            let stat = if has_patch {
                Ok(true)
            } else {
                build_patch(k, base, feature, patches, false, ii)
            };
            check_patch_status(stat.clone().map(drop))?;
            let ok = matches!(stat, Ok(true));
            let l = feature
                .loops
                .get_mut(ii)
                .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?;
            if ok {
                l.use_f_patch = true;
            } else {
                feature.feat_rebuilt = false;
                l.use_f_patch = false;
            }
        }
        if !feature.feat_rebuilt
            && n_loops > 1
            && feature.loops.iter().all(|l| l.feat_patch.is_some())
        {
            check_patch_status(join_patches(
                k,
                base,
                feature,
                patches,
                Side::Feature,
                false,
            ))?;
        }
    }
    Ok(())
}

/// Which of the base and feature B-reps a call works on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Base,
    Feature,
}

/// The B-rep of `side`.
fn side_brep<'b>(base: &'b Brep, feature: &'b Feature, side: Side) -> Result<&'b Brep> {
    match side {
        Side::Base => Ok(base),
        Side::Feature => feature
            .fbrep
            .as_ref()
            .ok_or_else(|| broken_link(FEATURE_BREP_GONE)),
    }
}

/// The B-rep of `side`, mutably.
fn side_brep_mut<'b>(
    base: &'b mut Brep,
    feature: &'b mut Feature,
    side: Side,
) -> Result<&'b mut Brep> {
    match side {
        Side::Base => Ok(base),
        Side::Feature => feature
            .fbrep
            .as_mut()
            .ok_or_else(|| broken_link(FEATURE_BREP_GONE)),
    }
}

/// `SmFeature::BuildPatch`: a patch for loop `li` of the base (`base_brep`) or of the
/// feature B-rep: an empty one for [`RebuildBrepType::None`], else the cached patch of
/// the source B-rep (itself, or a copy when the base patch is not reused for the
/// feature), else a new one ([`rebuild_brep`]); it is saved, then validated against the
/// target (the validation's status is returned). False, with nothing built, where a
/// rebuild with extended surfaces already failed for the loop (upstream `SM_ERR`, which
/// every caller turns into "not rebuilt").
fn build_patch(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &mut Feature,
    patches: &mut Vec<Option<Brep>>,
    base_brep: bool,
    li: usize,
) -> Result<bool> {
    let l = feature
        .loops
        .get(li)
        .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?;
    let base_edges = l.base_edges.clone();
    let feature_edges = l.feat_edges.clone();
    let base_ext_dist = l.base_ext_dist;
    let feature_ext_dist = l.feat_ext_dist;

    // set the rebuild method
    let rebuild_type = if base_brep {
        l.base_rb_type
    } else {
        l.feat_rb_type
    };

    // Get the pointer to the brep we are operating on
    let target = if base_brep { Side::Base } else { Side::Feature };
    let base_is_source = base_brep ^ (rebuild_type == RebuildBrepType::FromOtherBrep);
    let source = if base_is_source {
        Side::Base
    } else {
        Side::Feature
    };
    let ext_dist = if base_is_source {
        base_ext_dist
    } else {
        feature_ext_dist
    };
    let op_edges = if base_is_source {
        base_edges
    } else {
        feature_edges
    };

    // No work
    if rebuild_type == RebuildBrepType::None {
        // Save empty patch
        let patch = new_brep(k)?;
        let pid = add_patch(patches, patch);
        let l = feature
            .loops
            .get_mut(li)
            .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?;
        if base_brep {
            l.base_patch = Some(pid);
        } else {
            l.feat_patch = Some(pid);
        }
        return Ok(true);
    }

    // Translate from the LoopEdges to the edges in the SourceBrep
    let edges = {
        let src = side_brep(base, feature, source)?;
        let mut ids = Vec::new();
        for &e in &op_edges {
            ids.push(edge_number_in_brep(src, e)?);
        }
        let all = bp1::edges(src, None)?;
        let mut edges = Vec::new();
        for i in ids {
            edges.push(*all.get(i).ok_or_else(|| {
                broken_link(
                    "an edge's index in its B-rep is past that B-rep's edges, though the \
                     index was read from the same list",
                )
            })?);
        }
        edges
    };

    // Have we already built and cached this patch?
    let l = feature
        .loops
        .get(li)
        .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?;
    let ext_rebuild = rebuild_type == RebuildBrepType::FromOtherBrep
        || rebuild_type == RebuildBrepType::ExtendSurface;
    let use_b_patch = base_is_source && l.base_patch.is_some() && ext_rebuild;
    let use_f_patch = !base_is_source && l.feat_patch.is_some() && ext_rebuild;
    // (some exactly when one of the two is used)
    let cached = if use_b_patch {
        l.base_patch
    } else if use_f_patch {
        l.feat_patch
    } else {
        None
    };

    let mut extended_by = None;
    let pid = if let (Some(pid), true) = (cached, feature.use_b_patch_for_f) {
        // If the patch we want has already been built.
        pid
    } else if let Some(to_copy) = cached {
        let copy = copy_patch(k, patches, to_copy)?;
        add_patch(patches, copy)
    } else if ext_rebuild && l.tried_ext_surf {
        // We already tried this and it didn't work.
        // SER_MSG(SM_ERR, "Trying to rebuild with extended surfaces, known to fail. Skipping")
        return Ok(false);
    } else {
        // (the distance the faces were extended by, when they were: `extended_by`)
        // Attempt to build the patch
        if let Some(l) = feature.loops.get_mut(li) {
            l.tried_ext_surf |= ext_rebuild;
        }
        let tol = tol::brep_zone_tol_3d(
            k,
            side_brep(base, feature, target)?,
            SmallTopoType::default(),
        );
        let mut patch = new_brep(k)?;
        crate::topology::brep::p2::set_tolerance(k, &mut patch, tol, true, true)?;
        let save_patch = patch.editing_enabled();
        patch.set_editing_enabled(true);
        // the caps name faces of the base: only a patch built from the base takes them
        let caps = if base_is_source {
            feature.end_caps.clone()
        } else {
            Vec::new()
        };
        let src = side_brep_mut(base, feature, source)?;
        let r = rebuild_brep(k, &mut patch, &edges, rebuild_type, ext_dist, &caps, src);
        patch.set_editing_enabled(save_patch);
        // SER_MSG(.., "Could not build patch for void"): the patch is deleted
        match r {
            Ok(by) => extended_by = by,
            Err(e) => {
                // (the base patch's limit: the one a kept feature names)
                if let (true, Some(l)) = (base_brep, feature.loops.get_mut(li)) {
                    l.limit = limit_of(&e);
                }
                return Err(e);
            }
        }
        add_patch(patches, patch)
    };

    // Check that the patch successfully fills the void
    let stat = {
        let curves = edge_curves(side_brep(base, feature, source)?, &edges)?;
        let mut patch = take_patch(patches, pid)?;
        let tgt = side_brep_mut(base, feature, target)?;
        let r = validate_patch(k, tgt, &mut patch, &curves, extended_by, false);
        put_patch(patches, pid, patch)?;
        match r {
            Err(e) => Err(extension_within_tolerance(
                k,
                side_brep(base, feature, source)?,
                &edges,
                tol::brep_zone_tol_3d(
                    k,
                    side_brep(base, feature, target)?,
                    SmallTopoType::default(),
                ),
                None,
                e,
            )?),
            ok => ok,
        }
    };
    check_patch_status(stat.clone())?;

    // Save patch
    let l = feature
        .loops
        .get_mut(li)
        .ok_or_else(|| defect(LOOP_INDEX_PAST_LOOPS))?;
    if base_brep {
        l.base_patch = Some(pid);
    } else {
        l.feat_patch = Some(pid);
    }
    if let (true, Err(e)) = (base_brep, &stat) {
        l.limit = limit_of(e);
    }
    stat.map(|()| true)
}

/// Not upstream (#15718): a patch that does not enclose its loop after the faces along it
/// were extended by `d`, no farther than the identity radius at the loop's vertices (the
/// largest, over the vertices of the loop `edges` in `src`, of the vertex's zone tolerance
/// summed with the patch's, `patch_zone`), is refused as
/// [`DefeatureFailure::ExtensionWithinTolerance`] naming that radius, keeping `error` as the
/// cause. Within it, a vertex of the extended boundary and the loop's vertex are one point,
/// so the extension cannot be resolved. The vertex check when merging
/// the extended faces can detect it before the patch reaches validation.
/// Any other error is returned as it is.
///
/// # Errors
///
/// Those of the topology reads.
fn extension_within_tolerance(
    k: &Kernel,
    src: &Brep,
    edges: &[EdgeId],
    patch_zone: f64,
    merging_extension: Option<f64>,
    error: SolidError,
) -> Result<SolidError> {
    let d = if let Some(distance) = merging_extension {
        // An unknown gap uses a nonfinite required tolerance. It
        // does not show that the short extension caused the refusal.
        let Some(BooleanFailure::MergedVertexReaches { needed, .. }) = error.boolean_failure()
        else {
            return Ok(error);
        };
        if !needed.is_finite() {
            return Ok(error);
        }
        distance
    } else if let Some(DefeatureFailure::NotEnclosed {
        extended_by: Some(d),
    }) = limit_of(&error)
    {
        d
    } else {
        return Ok(error);
    };
    let mut widest: Option<f64> = None;
    for &e in edges {
        for v in edge::vertices(src, e, None)?.into_iter().flatten() {
            let zone = tol::zone_tol3d(k, src.vertex(v)?.tolerance);
            widest = Some(widest.map_or(zone, |w| w.max(zone)));
        }
    }
    let Some(widest) = widest else {
        return Ok(error);
    };
    let identity_radius = tol::xsect_tol_3d_from_zones(k, widest, patch_zone);
    // (a NaN radius or distance passes no test: the error is kept as it is)
    let within = d <= identity_radius;
    if !within {
        return Ok(error);
    }
    Ok(limit_error(
        DefeatureFailure::ExtensionWithinTolerance {
            extended_by: d,
            identity_radius,
        },
        Some(error),
    ))
}

/// Not upstream (#3218): why a patch with a lamina edge off the loop does not close it. A
/// face carrying such an edge reaches the end of its extension; where one of its edges to
/// another patch face is proved smooth ([`tangent_all_along`] within the kernel's parallel
/// angle, `ang_tol_deg`), the neighbours meet only tangentially there and that is the
/// limit ([`DefeatureFailure::TangentNeighbours`]); otherwise they do not enclose the loop
/// ([`DefeatureFailure::NotEnclosed`]). An edge the test cannot decide is not proved
/// smooth.
fn open_piece_limit(
    k: &mut Kernel,
    patch: &mut Brep,
    loop_curves: &[LoopCurve],
    tol: f64,
    extended_by: Option<f64>,
) -> Result<DefeatureFailure> {
    use crate::query::tangent_edge::{tangent_all_along, Tangency};
    let within_deg = k.tolerances.ang_tol_deg;
    let within = within_deg * crate::math::PI / 180.0;
    for pf in bp1::faces(patch, None)? {
        let edges = face_edges(patch, pf, false)?;
        let mut open = false;
        for &e in &edges {
            if crate::topology::edgeuse::p1::edge_is_lamina(patch, e)?
                && !on_loop_curve(k, patch, e, loop_curves, tol)?
            {
                open = true;
                break;
            }
        }
        if !open {
            continue;
        }
        for &e in &edges {
            if crate::topology::edgeuse::p1::edge_is_lamina(patch, e)?
                || on_loop_curve(k, patch, e, loop_curves, tol)?
            {
                continue;
            }
            match tangent_all_along(k, patch, e, within) {
                Ok(Some(Tangency::Tangent)) => {
                    return Ok(DefeatureFailure::TangentNeighbours { within_deg });
                }
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                _ => {}
            }
        }
    }
    Ok(DefeatureFailure::NotEnclosed { extended_by })
}

/// `SmFeature::ApplyPatches`: copies the faces of every usable patch into the base
/// (when rebuilt and not yet applied) and stitches it, then likewise for the feature
/// B-rep.
fn apply_patches(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &mut Feature,
    patches: &mut [Option<Brep>],
    material_faces: &[FaceId],
) -> Result<()> {
    if feature.base_rebuilt && !feature.base_was_applied {
        let before = if feature.trimmed_crossing_base_patches && !material_faces.is_empty() {
            Some(base.snapshot()?)
        } else {
            None
        };
        let mut rim_supports = Vec::new();
        if feature.trimmed_crossing_base_patches {
            for l in &feature.loops {
                for &e in &l.base_edges {
                    rim_supports.extend(edge::faces(base, e, None)?);
                }
            }
        }
        let mut patch_faces = Vec::new();
        for l in &feature.loops {
            let Some(pid) = l.base_patch else {
                continue;
            };
            if !l.use_b_patch {
                continue;
            }
            let patch = patches
                .get_mut(pid.0)
                .and_then(Option::as_mut)
                .ok_or_else(|| defect(PATCH_GONE))?;
            patch_faces.extend(apply_patch_faces(
                k,
                patch,
                base,
                feature.trimmed_crossing_base_patches,
            )?);
        }
        let stitched = stitch_and_orient(k, base);
        if feature.trimmed_crossing_base_patches {
            stitched?;
            remove_patch_rims(k, base, &rim_supports, &patch_faces)?;
            if let Some(before) = before {
                for &face in material_faces {
                    if !bounds_material(base, face)? {
                        base.restore(before);
                        feature.base_rebuilt = false;
                        feature.trimmed_crossing_base_patches = false;
                        let first = feature
                            .loops
                            .first_mut()
                            .ok_or_else(|| defect(NO_FIRST_LOOP))?;
                        first.limit = Some(DefeatureFailure::PatchEnclosesFace { face });
                        return Ok(());
                    }
                }
            }
        } else {
            ignore_status(stitched)?;
        }
        feature.can_restore = false;
        feature.base_was_applied = true;
    }

    if feature.feat_rebuilt && !feature.feat_was_applied {
        let fbrep = feature
            .fbrep
            .as_mut()
            .ok_or_else(|| broken_link(FEATURE_BREP_GONE))?;
        for l in &feature.loops {
            let Some(pid) = l.feat_patch else {
                continue;
            };
            if !l.use_f_patch {
                continue;
            }
            let patch = patches
                .get_mut(pid.0)
                .and_then(Option::as_mut)
                .ok_or_else(|| defect(PATCH_GONE))?;
            apply_patch_faces(k, patch, fbrep, feature.trimmed_crossing_base_patches)?;
        }
        let stitched = stitch_and_orient(k, fbrep);
        if feature.trimmed_crossing_base_patches {
            stitched?;
        } else {
            ignore_status(stitched)?;
        }
        feature.can_restore = false;
        feature.feat_was_applied = true;
    }
    Ok(())
}

fn apply_patch_faces(
    k: &mut Kernel,
    patch: &mut Brep,
    target: &mut Brep,
    crossing: bool,
) -> Result<Vec<FaceId>> {
    let faces = bp1::faces(patch, None)?;
    if faces.is_empty() {
        return Ok(Vec::new());
    }
    if !crossing {
        keep_unported(copy_faces_carrying(k, patch, &faces, target, true).map(drop))?;
        return Ok(Vec::new());
    }
    let copies = crate::topology::brep::p7::copy_faces_carrying_checked(
        k,
        patch,
        &faces,
        target,
        |face, cause| limit_error(DefeatureFailure::PatchFaceNotCopied { face }, Some(cause)),
    )?;
    copied_patch_faces(target, &faces, copies)
}

/// The merge may skip a face or split another. Each patch face must be
/// represented and all its pieces must survive.
fn copied_patch_faces(
    target: &Brep,
    faces: &[FaceId],
    copies: Vec<(FaceId, FaceId)>,
) -> Result<Vec<FaceId>> {
    let represented: std::collections::HashSet<_> = copies.iter().map(|&(from, _)| from).collect();
    let skipped = faces.iter().copied().find(|f| !represented.contains(f));
    if let Some(face) = skipped.or_else(|| {
        copies
            .iter()
            .find_map(|&(from, made)| target.face(made).is_err().then_some(from))
    }) {
        return Err(limit_error(
            DefeatureFailure::PatchFaceNotCopied { face },
            None,
        ));
    }
    Ok(copies.into_iter().map(|(_, made)| made).collect())
}

/// Stitching can keep either edge of a rim, or split it. Each rim now bounds
/// one of the copied patch faces and its original support. A seam or the shared
/// cut between the two patches has no such pair of incident faces.
///
/// # Errors
/// Propagates errors from inspecting the patch boundary, removing its redundant
/// joins or rebinding the resulting geometry.
pub fn remove_patch_rims(
    k: &mut Kernel,
    base: &mut Brep,
    supports: &[FaceId],
    patch_faces: &[FaceId],
) -> Result<()> {
    let mut rims = Vec::new();
    for &face in patch_faces {
        if base.face(face).is_ok() {
            for e in face_edges(base, face, false)? {
                if edge::faces(base, e, None)?
                    .iter()
                    .any(|f| supports.contains(f))
                {
                    rims.push(e);
                }
            }
        }
    }
    rims.sort_unstable();
    rims.dedup();
    let mut vertices = Vec::new();
    for &e in &rims {
        let (a, z) = edge_vertices(base, e)?;
        vertices.extend([a, z]);
    }
    vertices.sort_unstable();
    vertices.dedup();
    crate::topology::brep::p5::remove_topological_joins(k, base, &rims, &vertices)?;
    base.refresh_cached_topology();
    let naming = base.naming();
    crate::topology::brep::p3::rebind_geometry_owners(
        base,
        crate::topology::loopuse::notify_ref,
        |e| crate::topology::scheme_owner_identity(naming, e),
    )
}

/// `SmFeature::RestoreFeature`: copies the feature B-rep's faces back into the base,
/// stitches it and deletes the feature B-rep; false (upstream `SM_ERR`, which every caller
/// turns into another path) unless restorable.
fn restore_feature(k: &mut Kernel, base: &mut Brep, feature: &mut Feature) -> Result<bool> {
    if feature.can_restore {
        let mut fbrep = feature
            .fbrep
            .take()
            .ok_or_else(|| broken_link(FEATURE_BREP_GONE))?;
        let faces = bp1::faces(&fbrep, None)?;
        keep_unported(copy_faces_carrying(k, &mut fbrep, &faces, base, true).map(drop))?;
        ignore_status(stitch_and_orient(k, base))?;
        feature.is_partitioned = false;
        feature.defeature_ready = false;
        feature.can_restore = false;
        feature.base_was_applied = true;
        feature.feat_was_applied = true;
        return Ok(true);
    }
    Ok(false)
}

fn extension_pair(loops: &[FeatureLoop]) -> Option<(&FeatureLoop, &FeatureLoop)> {
    let [a, b] = loops else { return None };
    (a.base_rb_type == RebuildBrepType::ExtendSurface
        && b.base_rb_type == RebuildBrepType::ExtendSurface)
        .then_some((a, b))
}

fn bounds_material(b: &Brep, f: FaceId) -> Result<bool> {
    use crate::mass::integrator::properties::{partition_face, sheet_face};
    Ok(!partition_face(b, f)? && !sheet_face(b, f)?)
}

/// A separate cavity or component can fall wholly on the wrong side of a joint
/// patch without intersecting it. Remember its material boundary before the
/// partition opens the base. The support faces themselves will be extended.
fn retained_material_faces(base: &Brep, feature: &Feature) -> Result<Vec<FaceId>> {
    if extension_pair(&feature.loops).is_none() || base.regions().len() <= 2 {
        return Ok(Vec::new());
    }
    let mut feature_and_supports = feature.faces.clone();
    for l in &feature.loops {
        for &e in &l.base_edges {
            feature_and_supports.extend(edge::faces(base, e, None)?);
        }
    }
    let mut retained = Vec::new();
    for face in bp1::faces(base, None)? {
        if !feature_and_supports.contains(&face) && bounds_material(base, face)? {
            retained.push(face);
        }
    }
    Ok(retained)
}

/// Whether distinct loop patches intersect along a curve inside both sheets. The
/// intersector classifies each homogeneous interval on the two trimmed faces. A
/// shared boundary or an isolated touch cannot enclose a piece to be trimmed off.
fn closed_patches_cross(
    k: &Kernel,
    loops: &[FeatureLoop],
    patches: &[Option<Brep>],
) -> Result<bool> {
    let Some((left, right)) = extension_pair(loops) else {
        return Ok(false);
    };
    let trial = |l: &FeatureLoop| {
        // The intersector constructs trims and updates tolerances on its operands.
        // An independent patch must keep the original trims it will apply.
        let id = l.base_patch.ok_or_else(|| defect(LOOP_BASE_PATCH_GONE))?;
        patches
            .get(id.0)
            .and_then(Option::as_ref)
            .ok_or_else(|| defect(PATCH_GONE))?
            .clone_for_trial()
    };
    let mut a = trial(left)?;
    let mut b = trial(right)?;
    let zone = tol::brep_zone_tol_3d(k, &a, SmallTopoType::default()).max(tol::brep_zone_tol_3d(
        k,
        &b,
        SmallTopoType::default(),
    ));
    // Bounds are only an early rejection: an unavailable or empty box says
    // nothing about the two sheets. Classify them in that case as well.
    let bounds = |body: &Brep, face| {
        crate::query::face::p1::calculate_bounding_box(k, body, face, false)
            .ok()
            .filter(|extent| !extent.has_negative_volume())
    };
    let other_faces: Vec<_> = bp1::faces(&b, None)?
        .into_iter()
        .map(|g| (g, bounds(&b, g)))
        .collect();
    for f in bp1::faces(&a, None)? {
        let extent = bounds(&a, f);
        for &(g, other) in &other_faces {
            if extent
                .zip(other)
                .is_some_and(|(x, y)| x.are_disjoint(&y, zone))
            {
                continue;
            }
            let intersection = crate::topology::face::p3::face_intersect_breps(
                k,
                FaceBreps::Two(&mut a, &mut b),
                f,
                g,
                tol::approx_tol3d(k, zone),
                20.0,
                &FaceIntersectOptions {
                    want_this_classes: true,
                    want_other_classes: true,
                    ..Default::default()
                },
            )?;
            if intersects_both_interiors(&intersection) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether one SSI curve contains an interval in the relative interior of both faces.
fn intersects_both_interiors(intersection: &FaceIntersection) -> bool {
    let first = intersection.this_classes.iter().flatten();
    let second = intersection.other_classes.iter().flatten();
    first.zip(second).any(|(x, y)| {
        x.intervals().iter().any(|u| {
            u.mid.point_class() == PointClassType::Face
                && y.intervals().iter().any(|v| {
                    v.mid.point_class() == PointClassType::Face
                        && u.interval.min().max(v.interval.min())
                            < u.interval.max().min(v.interval.max())
                })
        })
    })
}

/// `SmFeature::JoinPatches`: piecewise-merges the loops' patches (of the base or of the
/// feature) into one, trims it, and when it validates makes it the first loop's patch.
fn join_patches(
    k: &mut Kernel,
    base: &mut Brep,
    feature: &mut Feature,
    patches: &mut Vec<Option<Brep>>,
    target: Side,
    crossing: bool,
) -> Result<()> {
    let base_loops = target == Side::Base;
    let mut loop_edges: Vec<EdgeId> = Vec::new();
    let mut faces: Vec<FaceId> = Vec::new();
    let mut patch = new_brep(k)?;

    // A feature join can imprint both operands before it fails. Try it on
    // copies when the base still needs the individual sheets.
    let shared = !base_loops && feature.use_b_patch_for_f;
    for l in &feature.loops {
        let tid = if base_loops {
            l.base_patch
        } else {
            l.feat_patch
        }
        .ok_or_else(|| defect(PATCH_GONE))?;
        let this = if shared {
            copy_patch(k, patches, tid)?
        } else {
            take_patch(patches, tid)?
        };
        let tol = tol::brep_zone_tol_3d(k, &this, SmallTopoType::default());

        // Merge the invalid patches together
        let (merged, this, stat) = piecewise_merge(k, patch, this, tol)?;
        if !shared {
            put_patch(patches, tid, this)?;
        } else if stat.as_ref().is_err_and(refused_projection) {
            // A refused projection calls the shared geometry itself into
            // question, even when the join has not modified the base.
            feature.base_rebuilt = false;
        }
        stat?;
        patch = merged;
        // Save edges
        let edges = if base_loops {
            &l.base_edges
        } else {
            &l.feat_edges
        };
        loop_edges.extend_from_slice(edges);
        for &f in &l.b_source_faces {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }

    let curves = edge_curves(side_brep(base, feature, target)?, &loop_edges)?;
    {
        let tgt = side_brep_mut(base, feature, target)?;
        let trimmed = trim_patches(k, &mut patch, &curves, tgt, &faces);
        if crossing {
            trimmed?;
        } else {
            keep_unported(trimmed)?;
        }
    }

    // Check that the patch successfully fills the void, save if good result
    let stat = {
        let tgt = side_brep_mut(base, feature, target)?;
        validate_patch(k, tgt, &mut patch, &curves, None, crossing)
    };
    keep_unported(stat.clone())?;
    // not upstream (#3218): the joined patch's limit, for the base loops that have none
    if let (true, Err(e)) = (base_loops, &stat) {
        let limit = limit_of(e);
        for l in &mut feature.loops {
            if l.limit.is_none() {
                l.limit = limit;
            }
        }
    }
    if stat.is_ok() {
        // Keep the original open loop until its replacement validates.
        for l in &mut feature.loops {
            if base_loops {
                l.use_b_patch = false;
            } else {
                l.use_f_patch = false;
            }
        }
        let pid = add_patch(patches, patch);
        let first = feature
            .loops
            .first_mut()
            .ok_or_else(|| defect(NO_FIRST_LOOP))?;
        // the replaced patch is deleted (a shared one stays with its other user here)
        if base_loops {
            first.base_patch = Some(pid);
            feature.base_rebuilt = true;
            first.use_b_patch = true;
        } else {
            first.feat_patch = Some(pid);
            feature.feat_rebuilt = true;
            first.use_f_patch = true;
        }
        feature.joined_patches = true;
    }
    stat
}

// ---- SmFeatureExecutive helpers -------------------------------------------------------

/// A loop edge's curve and interval (what `ValidatePatch` and `sm_TrimPatches` read).
type LoopCurve = (Curve, Extent1d);

fn edge_curves(b: &Brep, edges: &[EdgeId]) -> Result<Vec<LoopCurve>> {
    let mut out = Vec::new();
    for &e in edges {
        let r = b.edge(e)?;
        let c = r.curve.clone().ok_or_else(|| {
            input_error(
                BlendFailure::BodyEdgeWithoutCurve { edge: e },
                SM_ERR_NULL_POINTER,
            )
        })?;
        out.push((c, r.interval));
    }
    Ok(out)
}

/// Whether the mid point of `e`'s curve lies on one of the loop curves
/// (`DropPoint(.., SM_SO_INTERSECT)` within `tol`).
fn on_loop_curve(k: &Kernel, b: &Brep, e: EdgeId, curves: &[LoopCurve], tol: f64) -> Result<bool> {
    let r = b.edge(e)?;
    let curve = r.curve.as_ref().ok_or_else(|| {
        broken_link(
            "a lamina edge of the patch has no curve, though the patch's edges are cut \
                 along surfaces and copied from edges that have curves",
        )
    })?;
    on_loop_point(k, curve.evaluate_point(k, r.interval.mid())?, curves, tol)
}

/// Whether `point` lies on one of the original rim's trimmed edge curves.
fn on_loop_point(k: &Kernel, point: Point3, curves: &[LoopCurve], tol: f64) -> Result<bool> {
    for (orig, ivl) in curves {
        let drop = orig.drop_point(k, ivl, point, None, tol, None, SolverOperation::Intersect)?;
        if drop.success {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `SmFeatureExecutive::ValidatePatch`: the patch has faces, its only lamina edges lie
/// on the loop curves, and no face intersection with the target lies inside a target
/// face.
fn validate_patch(
    k: &mut Kernel,
    target: &mut Brep,
    patch: &mut Brep,
    loop_curves: &[LoopCurve],
    extended_by: Option<f64>,
    crossing: bool,
) -> Result<()> {
    let patch_faces = bp1::faces(patch, None)?;
    let tol = tol::brep_zone_tol_3d(k, target, SmallTopoType::default());

    // Quality test 0: Existence check
    let mut good_patch = !patch_faces.is_empty();
    if !good_patch {
        // not upstream (#3218): nothing of the faces along the loop, extended, is left on it
        return Err(limit_error(
            DefeatureFailure::NotEnclosed { extended_by },
            None,
        ));
    }

    // Quality test 1: Check that each face is only lamina along rLoopEdges
    for &pf in &patch_faces {
        if !good_patch {
            break;
        }
        for e in face_edges(patch, pf, false)? {
            if crate::topology::edgeuse::p1::edge_is_lamina(patch, e)?
                && !on_loop_curve(k, patch, e, loop_curves, tol)?
            {
                good_patch = false;
                break;
            }
        }
    }
    if !good_patch {
        // not upstream (#3218): a piece on the loop runs on to the end of its extension;
        // what bounds it, or does not, is the limit
        let limit = open_piece_limit(k, patch, loop_curves, tol, extended_by)?;
        return Err(limit_error(limit, None));
    }

    // Get bounding boxes of Faces in sFaces
    let faces = bp1::faces(target, None)?;
    let mut boxes = Vec::new();
    for &f in &faces {
        boxes.push(face_box(k, target, f));
    }

    // Quality test 2: Check that the patch isn't intersecting pBrep internally
    for &pf in &patch_faces {
        let patch_box = face_box(k, patch, pf);
        for (jj, &f) in faces.iter().enumerate() {
            // Quick check via bounding boxes
            let face_bbox = boxes.get(jj).copied().unwrap_or_else(Extent3d::new);
            let usable = !patch_box.has_negative_volume() && !face_bbox.has_negative_volume();
            if (!crossing || usable)
                && patch_box.are_disjoint(&face_bbox, if crossing { tol } else { 0.0 })
            {
                continue;
            }
            // intersect the faces (Method shouldn't force ApproxTol3d)
            let options = FaceIntersectOptions {
                want_points: crossing,
                want_this_classes: true,
                want_other_classes: crossing,
                want_cc_curves: true,
                ..FaceIntersectOptions::default()
            };
            let approx = tol::approx_tol3d(k, tol);
            let out = crate::topology::face::p3::face_intersect_breps(
                k,
                FaceBreps::Two(patch, target),
                pf,
                f,
                approx,
                20.0,
                &options,
            )?;
            if crossing && patch_meets_face(k, &out, loop_curves, tol)? {
                return Err(limit_error(
                    DefeatureFailure::PatchIntersectsFace { face: f },
                    None,
                ));
            }
            let cc_curves = out.cc_curves_3d.unwrap_or_default();
            let uv1 = out.cc_this_uv_curves.unwrap_or_default();
            let geometry = IntersectObjects {
                b: patch,
                other: target,
                side: false,
                curves_3d: &cc_curves,
                uv1: &uv1,
                uv2: &[],
            };
            // Check the midpoint of each curve classification
            for cc in out.this_classes.unwrap_or_default() {
                let curve = cc_curve(&geometry, &cc)?;
                let param = curve.natural_interval().mid();
                // FindPointClass (status ignored)
                match cc.find_point_class(k, &geometry, param, tol) {
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    _ => {}
                }
                // If the curve is internal to the face, then the new face is a bad result:
                // AERN_MSG(sPtClass.GetClassType() != SM_PC_FACE, ..). GetClassType() is the
                // static SM_COMMON class id (SmPointClassification_TYPE), not the point
                // class, so the test never fails upstream (WR record in the module docs).
            }
        }
    }
    Ok(())
}

/// Whether the new patch meets a retained face away from its original rim.
fn patch_meets_face(
    k: &Kernel,
    intersection: &FaceIntersection,
    rim: &[LoopCurve],
    tol: f64,
) -> Result<bool> {
    if intersects_both_interiors(intersection) {
        return Ok(true);
    }
    // FaceIntersect classified these points on both trimmed faces, including
    // poles and seam vertices. A new point contact would pinch the solid.
    for &point in intersection.points_3d.as_deref().unwrap_or_default() {
        if !on_loop_point(k, point, rim, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `SmFeatureExecutive::RebuildBrep`: dispatches on the rebuild type
/// ([`RebuildBrepType::FromOtherBrep`] rebuilds by extended surfaces).
fn rebuild_brep(
    k: &mut Kernel,
    patch: &mut Brep,
    loop_edges: &[EdgeId],
    rebuild_type: RebuildBrepType,
    ext_dist: f64,
    caps: &[EndCap],
    source: &mut Brep,
) -> Result<Option<f64>> {
    // If rebuilding from surface, use the InnerLoop method if possible
    let rebuild_type = if rebuild_type == RebuildBrepType::FromOtherBrep {
        RebuildBrepType::ExtendSurface
    } else {
        rebuild_type
    };
    match rebuild_type {
        RebuildBrepType::PlanarCap => {
            let curves = edge_curves(source, loop_edges)?;
            // not upstream (#3218): a cap no plane takes is the loop's limit
            planar_cap_rebuild(k, patch, &curves).map_err(|e| {
                if e.is_unported_or_cancelled() {
                    e
                } else {
                    limit_error(DefeatureFailure::LoopNotPlanar, Some(e))
                }
            })?;
            Ok(None)
        }
        RebuildBrepType::ExtendSurface => {
            ext_surface_rebuild(k, patch, source, loop_edges, ext_dist, caps).map(Some)
        }
        RebuildBrepType::None | RebuildBrepType::FromOtherBrep => Ok(None),
    }
}

/// `SmFeatureExecutive::PlanarCapRebuild`: a planar face for each chain of the loop
/// curves.
fn planar_cap_rebuild(k: &mut Kernel, patch: &mut Brep, loop_curves: &[LoopCurve]) -> Result<()> {
    let tol = patch.tolerance();
    crate::topology::brep::p2::set_tolerance(k, patch, tol, true, true)?;

    // Get copy of curves for new planar face from loop edges
    let curves: Vec<Option<Curve>> = loop_curves.iter().map(|(c, _)| Some(c.clone())).collect();
    let chained = crate::curve::curve::p4::fix_chain_curves_list(k, curves, tol, false)?;
    let n_chains = chained.chain_starts.len();
    for ii in 0..n_chains {
        let start = *chained
            .chain_starts
            .get(ii)
            .ok_or_else(|| defect(CURVE_CHAIN_PAST_CURVES))?;
        let end = if ii + 1 < n_chains {
            *chained
                .chain_starts
                .get(ii + 1)
                .ok_or_else(|| defect(CURVE_CHAIN_PAST_CURVES))?
        } else {
            chained.curves.len()
        };
        // do { .. } while (sIndexStart < sIndexEnd): at least one curve
        let end = end.max(start + 1);
        let lp = chained
            .curves
            .get(start..end)
            .ok_or_else(|| defect(CURVE_CHAIN_PAST_CURVES))?;
        // Create planar face (SER_MSG(.., "Couldn't make a planar cap. Loop edges
        // non-planar?"): the caller keeps its error as the cause of the loop's limit)
        planar_face(k, patch, lp, tol)?;
    }
    Ok(())
}

/// Two unit directions square to each other in `cap`'s plane.
fn cap_axes(cap: &EndCap) -> Result<(Vec3, Vec3)> {
    let n = cap.normal.unitize()?;
    // across from the axis the normal is least along
    let least = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vec3::X
    } else if n.y.abs() <= n.z.abs() {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let u = n.cross(least).unitize()?;
    Ok((u, n.cross(u)))
}

/// The whole circle of `cap`'s round section.
fn cap_section(k: &Kernel, cap: &EndCap) -> Result<Curve> {
    let (u, v) = cap_axes(cap)?;
    let circle = crate::curve::ellipse::Ellipse::new_circle(
        k,
        cap.origin,
        u,
        v,
        // the ellipse's domain is in degrees
        Extent1d::from_min_max(0.0, 360.0),
        cap.radius,
        &crate::curve::ellipse::EllipseOptions::default(),
    )?;
    Ok(Curve::from(circle))
}

/// The four sides of the square `reach` either way of `cap`'s origin in its plane.
fn cap_square(cap: &EndCap, reach: f64) -> Result<Vec<Curve>> {
    let (u, v) = cap_axes(cap)?;
    let corner = |a: f64, b: f64| cap.origin + u * (a * reach) + v * (b * reach);
    let corners = [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ];
    Ok(corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| Curve::from(crate::curve::line::Line::from_points(a, b, 3)))
        .collect())
}

/// The requested extension, or twice the loop's box size for the automatic distance.
fn extension_distance(k: &Kernel, source: &Brep, loop_edges: &[EdgeId], requested: f64) -> f64 {
    if requested < 0.0 {
        let mut bounds = Extent3d::new();
        for &e in loop_edges {
            bounds = edge_box(k, source, e).union(&bounds);
        }
        2.0 * bounds.max_length()
    } else {
        requested
    }
}

/// `SmFeatureExecutive::ExtSurfaceRebuild`: for each source face along the loop edges
/// a patch face: the face itself with its loop-edge inner loop as outer loop when the
/// loop edges are not on its outer loop, else its surface extended by `ext_dist` (or
/// twice the loop's box size) less the face; the faces are merged into `patch`,
/// trimmed ([`trim_patches`]), stitched and shrunk.
fn ext_surface_rebuild(
    k: &mut Kernel,
    patch: &mut Brep,
    source: &mut Brep,
    loop_edges: &[EdgeId],
    ext_dist: f64,
    caps: &[EndCap],
) -> Result<f64> {
    let tol = source.tolerance();
    let mut faces: Vec<FaceId> = Vec::new();
    // the first loop edge each face uses, in `loop_edges`' order
    let mut face_loop_edge: Vec<EdgeId> = Vec::new();
    let mut test_merge_at_end = false;
    let mut extended = false;
    let mut temp_patch = new_brep(k)?;

    // Get all faces that use rLoopEdges
    for &e in loop_edges {
        for f in edge::faces(source, e, None)? {
            if !faces.contains(&f) {
                faces.push(f);
                face_loop_edge.push(e);
            }
        }
    }

    // Set the distance to extend surfaces
    let ext = extension_distance(k, source, loop_edges, ext_dist);
    // not upstream: a cap reaches as far round its centre as the extensions reach past the loop
    let cap_reach = {
        let mut bounds = Extent3d::new();
        for &e in loop_edges {
            bounds = edge_box(k, source, e).union(&bounds);
        }
        ext + bounds.max_length()
    };

    for (&face, &pe) in faces.iter().zip(&face_loop_edge) {
        // make a brep for the new face
        let mut face_brep = new_brep(k)?;
        crate::topology::brep::p2::set_tolerance(k, &mut face_brep, tol, true, true)?;
        face_brep.set_editing_enabled(true);

        // Check if this is part of inner loop
        let outer_edges = face_edges(source, face, true)?;
        let common: Vec<EdgeId> = loop_edges
            .iter()
            .copied()
            .filter(|e| outer_edges.contains(e))
            .collect();

        if let Some(cap) = caps.iter().find(|c| c.face == face) {
            // not upstream: a flat cap in the plane across the face's end, square round its
            // centre, in place of the face's extension; the trim cuts it to the loop
            planar_face(k, &mut face_brep, &cap_square(cap, cap_reach)?, tol)?;
            let mut section = new_brep(k)?;
            crate::topology::brep::p2::set_tolerance(k, &mut section, tol, true, true)?;
            section.set_editing_enabled(true);
            planar_face(k, &mut section, &[cap_section(k, cap)?], tol)?;
            face_brep = manifold_xor(k, face_brep, section)?;
        } else if common.is_empty() {
            // Get an edge on this face that is part of crLoopEdges: `pe`, the first loop
            // edge the face was collected from

            keep_unported(copy_filled_loop(k, source, face, pe, &mut face_brep)?.map(drop))?;
        } else {
            // Extend the surface (status ignored; upstream dereferences the NULL result)
            let surface = source.face(face)?.surface.clone().ok_or_else(|| {
                input_error(
                    BlendFailure::FaceWithoutSurface { face },
                    SM_ERR_NULL_POINTER,
                )
            })?;
            let new_surf = surface
                .extended_sides(
                    k,
                    &crate::surface::side::BoxSide::ALL,
                    crate::surface::extend::Continuity::Tangent,
                    ext,
                )
                .map(|e| e.surface)
                .map_err(|e| {
                    if e.is_unported_or_cancelled() {
                        e
                    } else {
                        // not upstream (#3218): the extension's refusal is the loop's limit
                        limit_error(
                            DefeatureFailure::ExtensionRefused { distance: ext },
                            Some(e),
                        )
                    }
                })?;

            extended = true;
            // Make a face from pSurface
            keep_unported(
                crate::blend::fillet_executive::api::create_face_from_surface(
                    k,
                    &mut face_brep,
                    &new_surf,
                )
                .map(drop),
            )?;

            // Make the outer loop of pFace into an inner loop of pNewFace
            let mut remove_brep = new_brep(k)?;
            keep_unported(
                copy_faces_carrying(k, source, &[face], &mut remove_brep, true).map(drop),
            )?;
            face_brep = manifold_xor(k, face_brep, remove_brep)?;
        }

        // Copy faces from pFaceBrep to pTempPatch
        let these = bp1::faces(&face_brep, None)?;
        keep_unported(
            copy_faces_carrying(k, &mut face_brep, &these, &mut temp_patch, true).map(drop),
        )?;
        test_merge_at_end = true;
    }

    if test_merge_at_end {
        let patch_zone = patch.tolerance();
        let taken = std::mem::replace(patch, Brep::new());
        let (merged, _temp, stat) = piecewise_merge(k, taken, temp_patch, tol)?;
        if let Err(e) = stat {
            // Caps and copies of faces with inner loops may be the
            // only operands. Only name a distance we actually extended.
            if !extended {
                return Err(e);
            }
            // Neither operand is usable after an interrupted merge.
            return Err(extension_within_tolerance(
                k,
                source,
                loop_edges,
                patch_zone,
                Some(ext),
                e,
            )?);
        }
        *patch = merged;
    }

    // Delete the faces we don't want in the patch
    let curves = edge_curves(source, loop_edges)?;
    keep_unported(trim_patches(k, patch, &curves, source, &faces))?;

    // Stitch and orient locals
    ignore_status(stitch_and_orient(k, patch))?;

    // Extended surfaces are likely much larger than the faces, so fix this.
    ignore_status(crate::topology::brep::p4::shrink_geometry(k, patch))?;
    Ok(ext)
}

/// Copies into `into` the part of `face`'s surface inside the inner loop that uses `loop_edge`: the
/// face with that loop, flipped, as its outer one and no other. `source` is put back as it was.
/// The inner result is the copy's own, whether it is whole as [`copy_faces_carrying`] says.
fn copy_filled_loop(
    k: &mut Kernel,
    source: &mut Brep,
    face: FaceId,
    loop_edge: EdgeId,
    into: &mut Brep,
) -> Result<Result<bool>> {
    // Get the loops of the face to copy
    let loops = crate::topology::face::p2::loops(source, face, false, None)?;

    // For the face to copy, remove all loops except the inner loop that shares an
    // edge w/ crLoopEdges. Make that one loop the outer loop by flipping it.
    let mut this_loop: Option<LoopId> = None;
    for &lp in &loops {
        let l_edges = crate::topology::loopuse::loop_edges(source, lp)?;
        if l_edges.contains(&Some(loop_edge)) {
            crate::topology::loopuse::flip_loop_orientation(source, lp)?;
            this_loop = Some(lp);
        } else {
            crate::topology::face::p1::remove_loop(source, face, lp)?;
        }
    }

    // Place a copy of this face into pFaceBrep
    let copied = copy_faces_carrying(k, source, &[face], into, true).map(|(_, whole)| whole);

    // Put the face back together for subsequent testing
    let this_loop = this_loop.ok_or_else(|| {
        broken_link(
            "no loop of the face holds the loop edge it was collected from, though \
             that edge is one of the face's edges",
        )
    })?;
    crate::topology::loopuse::flip_loop_orientation(source, this_loop)?;
    crate::topology::face::p1::remove_loop(source, face, this_loop)?;
    for &lp in &loops {
        crate::topology::face::p1::insert_loop(source, face, lp)?;
    }
    Ok(copied)
}

/// `sm_TrimPatches`: removes the patch faces that use no loop curve and those whose
/// interior point lies in one of `faces` of `source` (or that contain one of theirs).
fn trim_patches(
    k: &mut Kernel,
    patch: &mut Brep,
    loop_curves: &[LoopCurve],
    source: &mut Brep,
    faces: &[FaceId],
) -> Result<()> {
    let tol = tol::brep_zone_tol_3d(k, patch, SmallTopoType::default());
    let patch_faces = bp1::faces(patch, None)?;
    let mut to_delete = Vec::new();
    let save = patch.editing_enabled();
    patch.set_editing_enabled(true);
    let r = (|| -> Result<()> {
        for &pf in &patch_faces {
            let mut delete_face = true;
            // Delete faces unless they share an edge with rLoopEdges
            for e in face_edges(patch, pf, false)? {
                if !delete_face {
                    break;
                }
                if on_loop_curve(k, patch, e, loop_curves, tol)? {
                    delete_face = false;
                }
            }
            if delete_face {
                to_delete.push(pf);
                continue;
            }

            // Get one point in this patch face
            let found = match crate::topology::face::p2::points_in_face(k, patch, pf, 1) {
                Ok(p) => p.uv.first().copied().zip(p.pv.first().copied()),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => None,
            };
            let (puv, ppt) = match found {
                Some((uv, pt)) => (Some(uv), pt),
                // not upstream (#42125): one line across the box of the face's trims can miss a
                // face bounded by an arc, whose control points reach far past it
                None => match crate::query::api_queries::face_internal_point(k, patch, pf) {
                    Ok(pt) => (None, pt),
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => {
                        to_delete.push(pf);
                        continue;
                    }
                },
            };

            // Compare with every face that should be done already
            for &this_face in faces {
                // Classify point from patch against face in pBrep
                if point_in_face(k, source, this_face, ppt, tol, puv)? {
                    delete_face = true;
                    break;
                }
                // Get a point in the face in pBrep
                let (tuv, tpt) =
                    match crate::topology::face::p2::points_in_face(k, source, this_face, 1) {
                        Ok(p) => match (p.uv.first(), p.pv.first()) {
                            (Some(&uv), Some(&pt)) => (uv, pt),
                            _ => continue,
                        },
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => continue,
                    };
                if point_in_face(k, patch, pf, tpt, tol, Some(tuv))? {
                    delete_face = true;
                    break;
                }
            }
            if delete_face {
                to_delete.push(pf);
            }
        }
        // Remove the faces
        ignore_status(remove_faces(k, patch, &to_delete))?;
        Ok(())
    })();
    patch.set_editing_enabled(save);
    r
}

/// `Point3DClassify(pt, tol, FALSE, pc, &uv)` gives `SM_PC_FACE` (its status ignored).
fn point_in_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    pt: Point3,
    tol: f64,
    uv: Option<crate::geom::vector2d::Point2>,
) -> Result<bool> {
    let mut pc = PointClassification::new(tol);
    let opts = crate::query::face::p1::Point3dClassifyOptions {
        guess_uv: uv,
        ..Default::default()
    };
    ignore_status(crate::query::face::p1::point_3d_classify(
        k, b, f, pt, tol, false, &mut pc, opts,
    ))?;
    Ok(pc.point_class() == PointClassType::Face)
}

// ---- co-ported helpers -----------------------------------------------------------------

/// `SmTopologyTraverser::FixEdgeChainList` (CO-PORTED): orders `edges` into chains of
/// edges sharing vertices; `chain_start` gets the index of each chain's first edge.
///
/// # Errors
///
/// `SM_ERR` when edges of the list cross at a vertex (a figure 8); dangling ids.
pub fn fix_edge_chain_list(
    b: &Brep,
    edges: &mut Vec<EdgeId>,
    chain_start: &mut Vec<usize>,
) -> Result<()> {
    // No work
    let Some(&first) = edges.first() else {
        chain_start.clear();
        return Ok(());
    };
    // SER_MSG(SM_ERR, "Edge chains cannot intersect (e.g., no figure-8 allowed)")
    let figure8 = |vertex| SolidError::blend(OP, BlendFailure::LoopEdgesBranch { vertex });
    let common = |unused: &UnusedEdges, local: &[EdgeId]| -> Vec<EdgeId> {
        local
            .iter()
            .copied()
            .filter(|&e| unused.contains(e))
            .collect()
    };

    let mut chain_start_count = 0usize;
    let mut unused = UnusedEdges::new(edges.clone());
    let mut e = first; // Arbitrary starting edge
    let (start_vertex, mut v) = edge_vertices(b, e)?;

    // Reset input
    edges.clear();
    chain_start.clear();
    chain_start.push(0);

    // Check the StartVertex for too many chain Edges
    let local = vertex::edges(b, start_vertex, None)?;
    if common(&unused, &local).len() > 2 {
        return Err(figure8(start_vertex));
    }

    // Work through edges until none are left
    while !unused.is_empty() {
        chain_start_count += 1;

        // Get edges connected to this vertex
        let mut local = vertex::edges(b, v, None)?;
        // FindElement leaves the index 0 when the edge is not there
        let id = local.iter().position(|&x| x == e).unwrap_or(0);
        if id < local.len() {
            local.remove(id);
        }

        // Find Edges to be chained that connect to pVertex
        let connected = common(&unused, &local);
        if connected.len() > 1 {
            return Err(figure8(v));
        }

        // Remove Edge from list sUnusedEdges
        unused.take(e);

        // Add to output
        edges.push(e);

        // Update edge and vertex for the next iteration
        if let [next] = connected.as_slice() {
            e = *next;
            v = edge::other_vertex(b, e, Some(v))?.ok_or_else(|| {
                input_error(
                    BlendFailure::EdgeWithoutVertices { edge: e },
                    SM_ERR_NULL_POINTER,
                )
            })?;
            continue;
        }

        // Start a new chain if needed
        if let Some(first) = unused.first() {
            e = first;
            let (sv, nv) = edge_vertices(b, e)?;
            v = nv;
            chain_start.push(chain_start_count);

            // Check the StartVertex for too many chain Edges
            let local = vertex::edges(b, sv, None)?;
            if common(&unused, &local).len() > 2 {
                return Err(figure8(sv));
            }
        }
    }
    Ok(())
}

/// The edges `fix_edge_chain_list` has not chained yet, in their input order. Asking for
/// an edge, taking one and finding the first one left cost a map lookup each, not a walk
/// of the list, so ordering E edges is no longer quadratic in E (#35835). An id given
/// more than once counts once per copy, and taking an id takes its earliest copy left,
/// as removing it from the list did.
struct UnusedEdges {
    /// The input edges, in order.
    order: Vec<EdgeId>,
    /// For each input position, how many copies of its edge come before it.
    copy: Vec<usize>,
    /// For each edge, how many of its copies have been taken.
    taken: BTreeMap<EdgeId, usize>,
    /// For each edge, how many of its copies are left.
    left: BTreeMap<EdgeId, usize>,
    /// How many copies are left in all.
    count: usize,
    /// No position before this one is left.
    next: usize,
}

impl UnusedEdges {
    fn new(order: Vec<EdgeId>) -> Self {
        let mut left = BTreeMap::new();
        let copy = order
            .iter()
            .map(|&e| {
                let seen = left.entry(e).or_insert(0usize);
                *seen += 1;
                *seen - 1
            })
            .collect();
        Self {
            count: order.len(),
            order,
            copy,
            taken: BTreeMap::new(),
            left,
            next: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn contains(&self, e: EdgeId) -> bool {
        self.left.get(&e).is_some_and(|&n| n > 0)
    }

    /// The first edge left in input order.
    fn first(&mut self) -> Option<EdgeId> {
        while let (Some(&e), Some(&copy)) = (self.order.get(self.next), self.copy.get(self.next)) {
            if copy >= self.taken.get(&e).copied().unwrap_or(0) {
                return Some(e);
            }
            self.next += 1;
        }
        None
    }

    /// Takes the earliest copy of `e` left. When none is left this takes the first edge
    /// left instead, as `FindElement`'s index 0 did.
    fn take(&mut self, e: EdgeId) {
        let e = if self.contains(e) {
            e
        } else {
            match self.first() {
                Some(first) => first,
                None => return,
            }
        };
        if let Some(n) = self.left.get_mut(&e) {
            *n -= 1;
        }
        *self.taken.entry(e).or_insert(0) += 1;
        self.count -= 1;
    }
}

/// `SmEdge::GetEdgeNumberInBrep` (CO-PORTED): the index of `e` in its B-rep's
/// `GetEdges`, 0 when it is not there.
///
/// # Errors
///
/// Those of the edge list.
pub fn edge_number_in_brep(b: &Brep, e: EdgeId) -> Result<usize> {
    Ok(bp1::edges(b, None)?
        .iter()
        .position(|&x| x == e)
        .unwrap_or(0))
}

/// `SmEdge::GetVertices(pV1, pV2)`.
fn edge_vertices(b: &Brep, e: EdgeId) -> Result<(VertexId, VertexId)> {
    match edge::start_end_vertices(b, e)? {
        (Some(a), Some(z)) => Ok((a, z)),
        _ => Err(input_error(
            BlendFailure::EdgeWithoutVertices { edge: e },
            SM_ERR_NULL_POINTER,
        )),
    }
}

// ---- callee wrappers ---------------------------------------------------------------------

/// `new (crContext) SmBrep()`.
fn new_brep(k: &mut Kernel) -> Result<Brep> {
    crate::topology::brep::p3::new_brep(k, tol::USE_DEFAULT, tol::USE_DEFAULT)
}

fn add_patch(patches: &mut Vec<Option<Brep>>, patch: Brep) -> PatchId {
    patches.push(Some(patch));
    PatchId(patches.len() - 1)
}

fn take_patch(patches: &mut [Option<Brep>], id: PatchId) -> Result<Brep> {
    patches
        .get_mut(id.0)
        .and_then(Option::take)
        .ok_or_else(|| broken_link(PATCH_GONE))
}

fn put_patch(patches: &mut [Option<Brep>], id: PatchId, patch: Brep) -> Result<()> {
    let slot = patches.get_mut(id.0).ok_or_else(|| defect(PATCH_GONE))?;
    *slot = Some(patch);
    Ok(())
}

/// `new SmBrep(*pPatchToCopy)`: the copy constructor.
fn copy_patch(k: &mut Kernel, patches: &mut [Option<Brep>], id: PatchId) -> Result<Brep> {
    let src = take_patch(patches, id)?;
    // SmBrep(crBrepToCopy, NULL, NULL, bCopyAttributes = TRUE, bAddAnalytics = TRUE)
    let mut state = crate::topology::brep::p2::ArenaNotifyState::new(&src);
    let mut env = state.env(None);
    let r = crate::topology::brep::p3::copy_brep(
        k,
        &mut env,
        &src,
        &crate::topology::loopuse::notify_ref,
        None,
        None,
        true,
        true,
    );
    put_patch(patches, id, src)?;
    r
}

/// `SmFace::GetEdges(rEdges, NULL, bTgtLoopsOnly)`.
fn face_edges(b: &Brep, f: FaceId, outer_only: bool) -> Result<Vec<EdgeId>> {
    crate::topology::face::p4::edges(b, f, None, outer_only, None)
}

/// `SmFace::CalculateBoundingBox` (status ignored: the initialised box).
fn face_box(k: &Kernel, b: &Brep, f: FaceId) -> Extent3d {
    crate::query::face::p1::calculate_bounding_box(k, b, f, false)
        .unwrap_or_else(|_| Extent3d::new())
}

/// `SmEdge::CalculateBoundingBox(&box)` (status ignored: the initialised box).
fn edge_box(k: &Kernel, b: &Brep, e: EdgeId) -> Extent3d {
    let req = crate::nurbs::b_spline_curve::BoundingBoxRequest {
        normal: true,
        ..Default::default()
    };
    crate::query::edge::calculate_bounding_box(k, b, e, req, false)
        .ok()
        .and_then(|bb| bb.normal)
        .unwrap_or_default()
}

/// The curve a face-intersection classification classifies (`GetCurve`).
fn cc_curve<'c>(
    geometry: &'c IntersectObjects<'_>,
    cc: &crate::intersect::curve_class::p1::CurveClassification<
        crate::topology::face::p3::IntersectObject,
    >,
) -> Result<&'c Curve> {
    use crate::intersect::point_class::ClassGeometry;
    let handle = cc.curve().ok_or_else(|| {
        broken_link(
            "a curve classification of the face intersection names no curve, though the \
             intersection classifies each of its curves",
        )
    })?;
    geometry.curve(handle).ok_or_else(|| {
        broken_link(
            "the face intersection's geometry does not hold a curve its classification names, \
             though the classification was made of that geometry's curves",
        )
    })
}

/// `CopyFaces` from one B-rep into another with both B-reps' own attributes
/// ([`crate::topology::brep::p2::CopyNotifyState`]): each attribute goes to the new
/// objects as its behaviour says (`SM_NO_COPY`), as upstream's live on the objects.
pub fn copy_faces_carrying(
    k: &mut Kernel,
    src: &mut Brep,
    faces: &[FaceId],
    dest: &mut Brep,
    use_merge: bool,
) -> Result<(Vec<FaceId>, bool)> {
    use crate::topology::brep::p2::{copy_source_ref, CopyNotifyState};
    // (arena-only notification records for both B-reps' objects, holding both B-reps'
    // attributes: SM_NO_COPY gives each new object its source's, as upstream)
    let mut state = CopyNotifyState::with_attributes_of(src, dest)?;
    let face_ref = |f: FaceId| crate::topology::loopuse::notify_ref(EntityRef::Face(f));
    let r = crate::topology::brep::p7::copy_faces_between_stores(
        k,
        src,
        faces,
        dest,
        use_merge,
        &copy_source_ref,
        &face_ref,
        &mut state.env(None),
    );
    let restored = state.restore_attributes(src, dest);
    let r = r?;
    restored?;
    Ok(r)
}

/// `SmBrep::RemoveFaces`.
fn remove_faces(k: &mut Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<()> {
    let editing = b.editing_enabled();
    crate::topology::brep::p5::remove_faces(k, b, editing, faces)
}

/// `SmBrep::StitchAndOrient()` (defaults).
fn stitch_and_orient(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    crate::topology::brep::p5::stitch_and_orient(
        k,
        b,
        &crate::topology::brep::p5::StitchAndOrientOptions::default(),
    )
}

/// `CreatePlanarFaceWith3DCurves(NULL, curves, tol, pNewFace)`.
fn planar_face(k: &mut Kernel, b: &mut Brep, curves: &[Curve], tol: f64) -> Result<()> {
    let mut state = crate::topology::brep::p2::ArenaNotifyState::new(b);
    let mut env = state.env(None);
    let mut marks = Marks::default();
    let this_face = |f: FaceId| crate::topology::loopuse::notify_ref(EntityRef::Face(f));
    let mut fenv = crate::topology::brep::p8::FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &this_face,
    };
    crate::topology::brep::p8::create_planar_face_with_3d_curves(k, b, None, curves, tol, &mut fenv)
        .map(drop)
}

/// `SmMerge(ctx, a, b, tol).PiecewiseMerge(NULL, FALSE, TRUE, ..)`: `a` with `b`'s
/// faces merged in, `b` (imprinted, not deleted) and the merge's status.
fn piecewise_merge(k: &mut Kernel, a: Brep, b: Brep, tol: f64) -> Result<(Brep, Brep, Result<()>)> {
    use crate::primitive::primitive_creation::model::PrimitiveModel;
    use crate::sweep::topology_sweep::access::SweepAccess;
    let mut model = PrimitiveModel::new(k, a);
    let other_id = model.add_brep(b)?;
    let merge = model.new_merge(
        PrimitiveModel::MAIN,
        PrimitiveModel::MAIN,
        other_id,
        tol,
        0.0,
    )?;
    let merged = model.piecewise_merge(merge, false, true);
    #[cfg(test)]
    let merged = tests::patch_refusal().map_or(merged, Err);
    model.delete_merge(merge);
    let stat = match merged {
        Ok(id) if id == PrimitiveModel::MAIN => Ok(()),
        Ok(_) => Err(defect(
            "the piecewise merge kept its result in a B-rep other than the one it merges \
             into, though a merge without a result B-rep of its own keeps it there",
        )),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) => Err(e),
    };
    let mut other = model.take_brep(other_id)?;
    let mut result = model.into_brep()?;
    result.refresh_cached_topology();
    other.refresh_cached_topology();
    Ok((result, other, stat))
}

/// `SmMerge(ctx, a, b).ManifoldBoolean(SM_BO_EXCLUSIVE_OR, a)`: recover
/// the primary operand only when the status permits it.
fn manifold_xor(k: &mut Kernel, a: Brep, b: Brep) -> Result<Brep> {
    let mut driver = crate::boolean::merge::p3::DependencyMerge::carrying_attributes();
    let mut primary = Some(a);
    let mut other = Some(b);
    driver.construct(k, &mut primary, &mut other, 0.0, 0.0, None)?;
    let mut manifold = true;
    let mut lamina_edges = 0;
    let r = driver.manifold_boolean(
        k,
        &mut primary,
        &mut other,
        &mut manifold,
        &mut lamina_edges,
        BooleanOperation::ExclusiveOr,
        None,
    );
    let mut result = xor_body(r, primary)?;
    result.refresh_cached_topology();
    Ok(result)
}

fn xor_body(status: Result<Option<Brep>>, primary: Option<Brep>) -> Result<Brep> {
    // Ok(None) stores the result in place. Err leaves no valid result.
    status?.or(primary).ok_or_else(|| broken_link(PRIMARY_GONE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    thread_local! {
        static REFUSE_PATCH: std::cell::Cell<Option<(usize, SolidError)>> = const { std::cell::Cell::new(None) };
    }

    pub(super) fn patch_refusal() -> Option<SolidError> {
        let (skip, error) = REFUSE_PATCH.take()?;
        if skip == 0 {
            return Some(error);
        }
        REFUSE_PATCH.set(Some((skip - 1, error)));
        None
    }

    #[test]
    fn a_failed_join_returns_the_sheet_and_keeps_the_original_loop_error() {
        use crate::error::intersect::IntersectFailure::{NotSetUp, UvPolygonNotInDomain};
        for (target, skip) in [(Side::Base, 0), (Side::Base, 1), (Side::Feature, 1)] {
            let mut k = Kernel::default();
            let mut base = Brep::new();
            let mut patches = Vec::new();
            let mut feature = Feature {
                base_rebuilt: target == Side::Feature,
                use_b_patch_for_f: target == Side::Feature,
                ..Feature::default()
            };
            for x in [0., 2.] {
                let sheet = create_box(&mut k, Point3::new(x, 0., 0.), 1., 1., 1.).unwrap();
                let id = add_patch(&mut patches, sheet);
                let mut l = FeatureLoop::new(
                    Vec::new(),
                    RebuildBrepType::ExtendSurface,
                    RebuildBrepType::FromOtherBrep,
                );
                l.base_patch = Some(id);
                l.feat_patch = Some(id);
                feature.loops.push(l);
            }
            if target == Side::Base {
                feature.loops[1].use_b_patch = false;
                feature.loops[1].cause = Some(SolidError::intersect(OP, NotSetUp));
            }
            REFUSE_PATCH.set(Some((
                skip,
                SolidError::intersect(OP, UvPolygonNotInDomain),
            )));
            let error = join_patches(&mut k, &mut base, &mut feature, &mut patches, target, false)
                .unwrap_err();
            assert!(refused_projection(&error));
            assert!(patches.iter().all(Option::is_some));
            assert!(REFUSE_PATCH.take().is_none());
            if target == Side::Feature {
                assert!(!feature.base_rebuilt);
            }
            feature.refuse_projection(error);
            if target == Side::Base {
                assert!(feature.loops[0].cause.is_none());
            }
            let expected = if target == Side::Base {
                NotSetUp
            } else {
                UvPolygonNotInDomain
            };
            let cause = open_loop(&feature).unwrap().cause.as_ref().unwrap();
            assert_eq!(cause.intersect_failure(), Some(&expected));
        }
    }

    #[test]
    fn an_ordinary_feature_merge_failure_leaves_shared_sheets_intact() {
        use crate::error::intersect::IntersectFailure::NotSetUp;
        let mut k = Kernel::default();
        let mut patches = Vec::new();
        let mut feature = Feature {
            base_rebuilt: true,
            use_b_patch_for_f: true,
            ..Feature::default()
        };
        // Merging the overlapping boxes imprints both before the fault.
        for d in [0., 0.5] {
            let sheet = create_box(&mut k, Point3::new(d, d, d), 1., 1., 1.).unwrap();
            let id = add_patch(&mut patches, sheet);
            let mut rim = FeatureLoop::new(
                Vec::new(),
                RebuildBrepType::ExtendSurface,
                RebuildBrepType::FromOtherBrep,
            );
            rim.base_patch = Some(id);
            rim.feat_patch = Some(id);
            feature.loops.push(rim);
        }
        REFUSE_PATCH.set(Some((1, SolidError::intersect(OP, NotSetUp))));
        let error = join_patches(
            &mut k,
            &mut Brep::new(),
            &mut feature,
            &mut patches,
            Side::Feature,
            false,
        )
        .unwrap_err();
        assert_eq!(error.intersect_failure(), Some(&NotSetUp));
        for sheet in &patches {
            let b = sheet.as_ref().unwrap();
            assert_eq!(bp1::faces(b, None).unwrap().len(), 6);
            assert_eq!(bp1::edges(b, None).unwrap().len(), 12);
            assert_eq!(bp1::vertices(b, None).unwrap().len(), 8);
        }
        assert!(feature.base_rebuilt);
    }

    #[test]
    fn a_feature_join_failure_cannot_consume_the_requested_base_patches() {
        use crate::error::intersect::IntersectFailure::NotSetUp;
        use crate::surface::surface::SurfaceKind;
        // An explicitly uncapped base has empty patches. They cannot close
        // the extracted cylinder, so it tries a second, joined feature patch.
        for fail_after in [None, Some(0), Some(1)] {
            let mut k = Kernel::default();
            let plate = create_box(&mut k, Point3::ZERO, 40., 30., 5.).unwrap();
            let drill = create_cylinder(&mut k, Point3::new(20., 15., -1.), 5., 7.).unwrap();
            let mut b = crate::boolean::api_brep::boolean_difference(&mut k, plate, drill).unwrap();
            let wall = bp1::faces(&b, None)
                .unwrap()
                .into_iter()
                .find(|&f| {
                    matches!(
                        b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                        SurfaceKind::Cone(_)
                    )
                })
                .unwrap();
            let mut ex = FeatureExecutive::new(&mut k, &mut b).unwrap();
            ex.add_feature(
                &mut k,
                &[wall],
                RebuildBrepType::None,
                RebuildBrepType::FromOtherBrep,
            )
            .unwrap()
            .unwrap();
            let miss = SolidError::intersect(OP, NotSetUp);
            assert!(!refused_projection(&miss));
            REFUSE_PATCH.set(fail_after.map(|skip| (skip, miss)));
            let got = ex.do_defeature(&mut k);
            assert!(REFUSE_PATCH.take().is_none(), "feature merge not reached");
            assert!(got.unwrap().is_empty());
            let feature = &ex.features()[0];
            assert!(feature.base_rebuilt && feature.base_was_applied);
            assert!(!feature.feat_rebuilt && !feature.feat_was_applied);
            assert_eq!(bp1::faces(&b, None).unwrap().len(), 6);
        }
    }

    #[test]
    fn a_joined_cap_the_feature_rejects_is_not_reported_rebuilt() {
        let mut k = Kernel::default();
        let mut patches = Vec::new();
        let mut rim = FeatureLoop::new(
            Vec::new(),
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        );
        rim.base_patch = Some(add_patch(&mut patches, Brep::new()));
        let mut feature = Feature {
            loops: vec![rim],
            fbrep: Some(Brep::new()),
            base_rebuilt: true,
            feat_rebuilt: true,
            joined_patches: true,
            ..Feature::default()
        };
        finish_patches(&mut k, &mut Brep::new(), &mut feature, &mut patches, false).unwrap();
        assert!(feature.loops[0].feat_patch.is_none());
        assert!(!feature.feat_rebuilt);
        assert!(feature.base_rebuilt);
    }

    #[test]
    fn refusing_one_cap_keeps_its_whole_hole_and_closes_the_other() {
        use crate::error::intersect::IntersectFailure::UvPolygonNotInDomain;
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let mut plate = create_box(&mut k, Point3::ZERO, 60., 30., 5.).unwrap();
        for (x, radius) in [(15., 4.), (45., 6.)] {
            let drill = create_cylinder(&mut k, Point3::new(x, 15., -1.), radius, 7.).unwrap();
            plate = crate::boolean::api_brep::boolean_difference(&mut k, plate, drill).unwrap();
        }
        let walls = |b: &Brep| {
            bp1::faces(b, None)
                .unwrap()
                .into_iter()
                .filter_map(
                    |f| match b.face(f).unwrap().surface.as_ref().unwrap().kind() {
                        SurfaceKind::Cone(c) => Some((f, c.radius(0.).to_bits())),
                        _ => None,
                    },
                )
                .collect::<Vec<_>>()
        };
        let holes = walls(&plate);
        assert_eq!(holes.len(), 2);
        let mut ex = FeatureExecutive::new(&mut k, &mut plate).unwrap();
        for &(wall, _) in &holes {
            ex.add_feature(
                &mut k,
                &[wall],
                RebuildBrepType::ExtendSurface,
                RebuildBrepType::FromOtherBrep,
            )
            .unwrap()
            .unwrap();
        }
        // Fail one loop after the merge has edited its operands.
        REFUSE_PATCH.set(Some((0, SolidError::intersect(OP, UvPolygonNotInDomain))));
        let kept = ex.do_defeature(&mut k).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].feature, 0);
        drop(ex);
        plate.refresh_cached_topology();
        crate::topology::integrity::check(&plate).unwrap();
        assert!(crate::topology::brep::p2::is_closed_manifold(&plate).unwrap());
        let left = walls(&plate);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].1, holes[0].1);
    }

    #[test]
    fn a_refused_projection_never_supplies_an_unfinished_xor_patch() {
        use crate::error::intersect::IntersectFailure::{
            MoveNotProved, NotSetUp, UvPolygonNotInDomain,
        };
        for reason in [UvPolygonNotInDomain, MoveNotProved { budget: 0. }] {
            let error = SolidError::intersect(OP, reason);
            let result = xor_body(Err(error), Some(Brep::new()));
            let error = result.expect_err("surviving operand reused after a refused projection");
            assert_eq!(error.intersect_failure(), Some(&reason));
        }
        let miss = SolidError::intersect(OP, NotSetUp);
        assert!(xor_body(Err(miss), Some(Brep::new())).is_err());
        assert!(xor_body(Ok(None), Some(Brep::new())).is_ok());
    }

    #[test]
    fn a_failed_crossing_patch_copy_names_its_face_and_preserves_the_merge_error() {
        let mut k = Kernel::default();
        let mut patch = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let face = bp1::faces(&patch, None).unwrap()[0];
        patch.face_mut(face).unwrap().surface = None;
        let mut target = new_brep(&mut k).unwrap();
        let error = apply_patch_faces(&mut k, &mut patch, &mut target, true).unwrap_err();
        assert_eq!(
            limit_of(&error),
            Some(DefeatureFailure::PatchFaceNotCopied { face })
        );
        assert!(matches!(
            error.cause(),
            Some(SolidError::InvalidInput {
                operation: "boolean::merge::p2::make_faceuse",
                reason: "face without surface",
            })
        ));
        assert!(error.is_defect());
        assert_eq!(error.sm_status(), Some(SM_ERR));
    }

    #[test]
    fn a_split_patch_face_does_not_hide_a_missing_neighbour() {
        let mut k = Kernel::default();
        let target = create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0).unwrap();
        let faces = bp1::faces(&target, None).unwrap();
        let sources = [faces[4], faces[5]];
        let split = vec![(sources[0], faces[0]), (sources[0], faces[1])];
        let error = copied_patch_faces(&target, &sources, split.clone()).unwrap_err();
        assert_eq!(
            limit_of(&error),
            Some(DefeatureFailure::PatchFaceNotCopied { face: sources[1] })
        );
        let mut complete = split;
        complete.push((sources[1], faces[2]));
        assert_eq!(
            copied_patch_faces(&target, &sources, complete.clone()).unwrap(),
            faces[..3]
        );
        complete[1].1 = FaceId::from_index(99);
        let error = copied_patch_faces(&target, &sources, complete).unwrap_err();
        assert_eq!(
            limit_of(&error),
            Some(DefeatureFailure::PatchFaceNotCopied { face: sources[0] })
        );
    }

    fn shares_vertex(b: &Brep, a: EdgeId, z: EdgeId) -> bool {
        let (a0, a1) = edge_vertices(b, a).unwrap();
        let (z0, z1) = edge_vertices(b, z).unwrap();
        a0 == z0 || a0 == z1 || a1 == z0 || a1 == z1
    }

    #[test]
    fn fix_edge_chain_list_orders_a_shuffled_face_loop() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0).unwrap();
        let face = *bp1::faces(&b, None).unwrap().first().unwrap();
        let mut edges = face_edges(&b, face, false).unwrap();
        assert_eq!(edges.len(), 4);
        edges.swap(1, 2);
        let mut starts = Vec::new();
        fix_edge_chain_list(&b, &mut edges, &mut starts).unwrap();
        assert_eq!(edges.len(), 4);
        assert_eq!(starts, vec![0]);
        for w in edges.windows(2) {
            assert!(shares_vertex(&b, w[0], w[1]));
        }
    }

    /// A closed edge (one vertex at both ends) is a chain of its own; `GetVertices` must
    /// give both end vertices, not the unique list (which made one chain of every edge).
    #[test]
    fn fix_edge_chain_list_closed_edges_are_separate_chains() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 1.0, 2.0).unwrap();
        let closed: Vec<EdgeId> = bp1::edges(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let (s, t) = edge_vertices(&b, e).unwrap();
                s == t
            })
            .collect();
        assert_eq!(closed.len(), 2);
        let mut edges = closed.clone();
        let mut starts = Vec::new();
        fix_edge_chain_list(&b, &mut edges, &mut starts).unwrap();
        assert_eq!(edges, closed);
        assert_eq!(starts, vec![0, 1]);
    }

    /// `fix_edge_chain_list` as it was before #35835, walking a list of the unused edges.
    fn fix_edge_chain_list_by_list(
        b: &Brep,
        edges: &mut Vec<EdgeId>,
        chain_start: &mut Vec<usize>,
    ) -> Result<()> {
        let Some(&first) = edges.first() else {
            chain_start.clear();
            return Ok(());
        };
        let figure8 = |vertex| SolidError::blend(OP, BlendFailure::LoopEdgesBranch { vertex });
        let common = |unused: &[EdgeId], local: &[EdgeId]| -> Vec<EdgeId> {
            local
                .iter()
                .copied()
                .filter(|e| unused.contains(e))
                .collect()
        };
        let mut chain_start_count = 0usize;
        let mut unused = edges.clone();
        let mut e = first;
        let (start_vertex, mut v) = edge_vertices(b, e)?;
        edges.clear();
        chain_start.clear();
        chain_start.push(0);
        let local = vertex::edges(b, start_vertex, None)?;
        if common(&unused, &local).len() > 2 {
            return Err(figure8(start_vertex));
        }
        while !unused.is_empty() {
            chain_start_count += 1;
            let mut local = vertex::edges(b, v, None)?;
            let id = local.iter().position(|&x| x == e).unwrap_or(0);
            if id < local.len() {
                local.remove(id);
            }
            let connected = common(&unused, &local);
            if connected.len() > 1 {
                return Err(figure8(v));
            }
            let id = unused.iter().position(|&x| x == e).unwrap_or(0);
            if id < unused.len() {
                unused.remove(id);
            }
            edges.push(e);
            if let [next] = connected.as_slice() {
                e = *next;
                v = edge::other_vertex(b, e, Some(v))?.unwrap();
                continue;
            }
            if let Some(&first) = unused.first() {
                e = first;
                let (sv, nv) = edge_vertices(b, e)?;
                v = nv;
                chain_start.push(chain_start_count);
                let local = vertex::edges(b, sv, None)?;
                if common(&unused, &local).len() > 2 {
                    return Err(figure8(sv));
                }
            }
        }
        Ok(())
    }

    /// The edge sets tracked by id give the same chains, chain starts and refusals as the
    /// list they replace (#35835): two face loops of a box, shuffled, with repeated ids,
    /// and every edge of the box (three meet at each corner, a figure 8).
    #[test]
    fn fix_edge_chain_list_matches_the_list_it_replaces() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0).unwrap();
        let faces = bp1::faces(&b, None).unwrap();
        let loops: Vec<Vec<EdgeId>> = faces
            .iter()
            .map(|&f| face_edges(&b, f, false).unwrap())
            .collect();
        // Two faces that share no edge.
        let other = loops[1..]
            .iter()
            .find(|l| l.iter().all(|e| !loops[0].contains(e)))
            .unwrap();
        let two: Vec<EdgeId> = loops[0].iter().chain(other).copied().collect();
        let mut cases = vec![
            loops[0].clone(),
            two.clone(),
            bp1::edges(&b, None).unwrap(),
            vec![two[0], two[0]],
            vec![two[0], two[1], two[0], two[5], two[1]],
            vec![two[2], two[6], two[2], two[4], two[0], two[6]],
        ];
        // Deterministic shuffles of the two loops.
        for step in [3usize, 5, 7] {
            let n = two.len();
            cases.push((0..n).map(|i| two[(i * step) % n]).collect());
        }
        // The refusals differ only in the line that made them.
        let shown = |result: Result<()>| {
            let text = format!("{result:?}");
            text.split(", origin:")
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        for case in cases {
            let (mut new, mut new_starts) = (case.clone(), vec![9]);
            let (mut old, mut old_starts) = (case.clone(), vec![9]);
            let new_result = fix_edge_chain_list(&b, &mut new, &mut new_starts);
            let old_result = fix_edge_chain_list_by_list(&b, &mut old, &mut old_starts);
            assert_eq!(shown(new_result), shown(old_result), "{case:?}");
            assert_eq!(new, old, "{case:?}");
            assert_eq!(new_starts, old_starts, "{case:?}");
        }
    }

    #[test]
    fn fix_edge_chain_list_empty() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let mut edges = Vec::new();
        let mut starts = vec![3];
        fix_edge_chain_list(&b, &mut edges, &mut starts).unwrap();
        assert!(starts.is_empty());
    }

    #[test]
    fn edge_number_in_brep_is_the_get_edges_index() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        for (i, e) in bp1::edges(&b, None).unwrap().into_iter().enumerate() {
            assert_eq!(edge_number_in_brep(&b, e).unwrap(), i);
        }
    }

    /// `PartitionFeature`'s `CopyFaces` notifies `SM_NO_COPY` on each copied face and edge
    /// (`SmMerge::MakeFaceuse`), so copy-behaviour attributes reach the feature B-rep and
    /// temporary ones do not; the base keeps its other objects' attributes.
    /// `ApplyPatches`' `CopyFaces` into a B-rep that already has faces: the new face gets
    /// its source face's attributes only (here none), not those of a destination face
    /// (upstream: `MakeFaceuse`'s surface copy carries the source surface's own
    /// attributes; in the B-reps' stores a surface goes by its owner face's name).
    #[test]
    fn patch_copy_into_a_populated_brep_takes_no_destination_attributes() {
        use crate::geom::attribute::{Attribute, Behavior};
        let mut k = Kernel::default();
        let mut dest = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let dest_faces = bp1::faces(&dest, None).unwrap();
        for &f in &dest_faces {
            dest.add_attribute(EntityRef::Face(f), Attribute::new(30001, Behavior::Copy))
                .unwrap();
        }
        let mut src = create_box(&mut k, Point3::new(10.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let src_face = bp1::faces(&src, None).unwrap()[0];
        let (made, _) =
            copy_faces_carrying(&mut k, &mut src, &[src_face], &mut dest, true).unwrap();
        assert!(!made.is_empty(), "the face is copied");
        for &f in &made {
            assert!(
                dest.find_attribute(EntityRef::Face(f), 30001).is_none(),
                "a new face took a destination face's attribute"
            );
        }
        for &f in &dest_faces {
            assert!(dest.find_attribute(EntityRef::Face(f), 30001).is_some());
        }
    }

    #[test]
    fn defeature_carries_attributes_as_their_behaviours_say() {
        use crate::geom::attribute::{Attribute, Behavior};
        // a plate's through hole, whose wall comes off with its patch built (a box face
        // has none: WR-656 refuses it)
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 5.0).unwrap();
        let drill = create_cylinder(&mut k, Point3::new(20.0, 15.0, -1.0), 5.0, 7.0).unwrap();
        let mut b = crate::boolean::api_brep::boolean_difference(&mut k, plate, drill).unwrap();
        let faces = bp1::faces(&b, None).unwrap();
        let f0 = faces[6];
        let wall = face_edges(&b, f0, false).unwrap();
        let e0 = wall[0];
        // a face away from the hole (a patch extends the faces round it, and copies them)
        let other = *faces
            .iter()
            .find(|&&f| {
                f != f0
                    && face_edges(&b, f, false)
                        .unwrap()
                        .iter()
                        .all(|e| !wall.contains(e))
            })
            .unwrap();
        b.add_attribute(EntityRef::Face(f0), Attribute::new(20001, Behavior::Copy))
            .unwrap();
        b.add_attribute(EntityRef::Edge(e0), Attribute::new(20002, Behavior::Copy))
            .unwrap();
        b.add_attribute(
            EntityRef::Face(other),
            Attribute::new(20003, Behavior::Copy),
        )
        .unwrap();
        b.add_attribute(EntityRef::Face(f0), Attribute::new(20004, Behavior::Temp))
            .unwrap();
        let fbrep = {
            let mut ex = FeatureExecutive::new(&mut k, &mut b).unwrap();
            ex.add_feature(
                &mut k,
                &[f0],
                RebuildBrepType::ExtendSurface,
                RebuildBrepType::FromOtherBrep,
            )
            .unwrap()
            .unwrap();
            ex.do_defeature(&mut k).unwrap();
            ex.into_feature_breps()
                .into_iter()
                .next()
                .flatten()
                .unwrap()
        };
        let has = |br: &Brep, id: u64, face: bool| {
            if face {
                bp1::faces(br, None)
                    .unwrap()
                    .into_iter()
                    .any(|f| br.find_attribute(EntityRef::Face(f), id).is_some())
            } else {
                bp1::edges(br, None)
                    .unwrap()
                    .into_iter()
                    .any(|e| br.find_attribute(EntityRef::Edge(e), id).is_some())
            }
        };
        assert!(
            has(&fbrep, 20001, true),
            "copy face attribute on the feature"
        );
        assert!(
            has(&fbrep, 20002, false),
            "copy edge attribute on the feature"
        );
        assert!(!has(&fbrep, 20004, true), "temporary attribute not copied");
        assert!(!has(&fbrep, 20003, true), "other faces stay in the base");
        assert!(b.find_attribute(EntityRef::Face(other), 20003).is_some());
    }

    /// #13790: defeaturing no faces builds no feature, a check of the caller's input that
    /// keeps the `SM_ERR_ASSERT_FAILURE` status of the bare `Upstream` it replaced.
    #[test]
    fn no_feature_built_is_an_input_check_with_its_status() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let e = defeature_and_rebuild(
            &mut k,
            &mut b,
            &[],
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        )
        .unwrap_err();
        assert_eq!(e.blend_failure(), Some(&BlendFailure::NoFeatureMade));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(e.sm_status(), Some(SM_ERR_ASSERT_FAILURE));
        assert_eq!(e.upstream_status(), e.sm_status());
        assert_eq!(e.operation(), OP);
        assert_eq!(e.entity(), None);
    }

    #[test]
    fn add_feature_without_faces_makes_none() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let mut ex = FeatureExecutive::new(&mut k, &mut b).unwrap();
        let made = ex
            .add_feature(
                &mut k,
                &[],
                RebuildBrepType::ExtendSurface,
                RebuildBrepType::FromOtherBrep,
            )
            .unwrap();
        assert!(made.is_none());
        assert!(ex.features().is_empty());
    }

    /// #13790: a typed `SM_ERR` at an edge that replaced the open-base refusal's `Upstream`
    /// is the same refusal.
    #[test]
    fn open_base_refusal_reads_the_status_of_a_typed_failure() {
        use crate::error::replaced_upstream_samples::{native_failures, replaced_upstream};
        use crate::topology::EdgeId;
        let edge = Some(EntityRef::Edge(EdgeId::from_index(5)));
        let upstream = SolidError::Upstream {
            operation: OP,
            code: SM_ERR,
            entity: edge,
        };
        assert!(is_open_base_refusal(&upstream));
        for typed in replaced_upstream(OP, SM_ERR, edge) {
            assert!(is_open_base_refusal(&typed), "{typed:?}");
        }
        for other in replaced_upstream(OP, SM_ERR, None)
            .into_iter()
            .chain(replaced_upstream(OP, 1006, edge))
            .chain(native_failures(OP, SM_ERR))
        {
            assert!(!is_open_base_refusal(&other), "{other:?}");
        }
    }

    #[test]
    fn a_short_extension_does_not_explain_an_uncertified_gap() {
        let mut k = Kernel::default();
        let body = create_box(&mut k, Point3::ZERO, 1., 1., 1.).unwrap();
        let edges = bp1::edges(&body, None).unwrap();
        let why = |needed, fits_below| {
            let error = SolidError::boolean(
                OP,
                BooleanFailure::MergedVertexReaches { needed, fits_below },
            );
            extension_within_tolerance(&k, &body, &edges, 0.01, Some(0.001), error).unwrap()
        };
        // certified_vertex_gaps uses NaN when no bound could be computed.
        assert!(matches!(why(f64::NAN, None).boolean_failure(),
            Some(BooleanFailure::MergedVertexReaches { needed, .. }) if needed.is_nan()));
        assert!(matches!(
            limit_of(&why(0.00125, Some(0.00099))),
            Some(DefeatureFailure::ExtensionWithinTolerance {
                extended_by: 0.001,
                ..
            })
        ));
    }

    /// The refusal of a kept feature whose base patch failed without a limit keeps that
    /// failure as its cause, and is still the open-base refusal.
    #[test]
    fn a_kept_feature_refusal_keeps_its_patch_failure() {
        use crate::topology::{EdgeId, FaceId};
        let at = Some(EntityRef::Edge(EdgeId::from_index(5)));
        let patch = SolidError::blend(
            OP,
            BlendFailure::FaceWithoutSurface {
                face: FaceId::from_index(3),
            },
        );
        let refusal = kept_feature_refusal(at, Some(patch.clone()));
        assert!(is_open_base_refusal(&refusal), "{refusal:?}");
        assert_eq!(
            refusal.blend_failure(),
            Some(&BlendFailure::KeptFeatureLeavesBaseOpen)
        );
        assert_eq!(refusal.cause(), Some(&patch));
        assert_eq!(kept_feature_refusal(at, None).cause(), None);
    }
}
