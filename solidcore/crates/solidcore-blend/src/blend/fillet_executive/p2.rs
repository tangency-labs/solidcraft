//! Fillet parameter setup, surface/surface filleting, smooth edge sequences, the
//! temporary radius change and the fillet-law constructors of `SmFilletExecutive`.
//!
//! Upstream: `source/SMLib/src/SmFilletExecutive.cpp`,
//! `source/SMLib/inc/SmFilletExecutive.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletExecutive::set_fillet_parameters`], [`FilletParameters`] | `SmFilletExecutive::SetFilletParameters` (edge pointers, per-edge parameters; the fork's `pOptSecondRadii`, `f653ac9`) |
//! | `reset_parameter_state` (crate-private) | `SmFilletExecutive::SetFilletParameters` reset block |
//! | `check_edges_are_in_brep` (private) | `SmFilletExecutive::CheckEdgesAreInBrep` |
//! | [`FilletParametersAccess::parameters_split_blended_vertex_fans`] | the fork's `SmFilletExecutive::SplitBlendedVertexFans` (`e418750`, WR-665) |
//! | [`FilletParametersAccess::parameters_runs_on_across_seams`], [`RunOn`] | none (#2864: a picked edge's blend runs on across a seam's vertex) |
//! | [`surface_surface_fillet`], [`SurfaceFilletOptions`] | `SmFilletExecutive::SurfaceSurfaceFillet` |
//! | [`FilletExecutive::do_surface_filleting`] | `SmFilletExecutive::DoSurfaceFilleting` |
//! | [`FilletExecutive::set_fillet_brep_edge_map`] | `SmFilletExecutive::SetFilletBrepEdgeMap` |
//! | [`FilletExecutive::process_smooth_edge_sequences`], `FilletExecutive::process_smooth_edge_sequences_with` | `SmFilletExecutive::ProcessSmoothEdgeSequences` |
//! | [`FilletExecutive::collect_tangent_edge_sequence`] | `SmFilletExecutive::CollectTangentEdgeSequence` |
//! | [`TemporaryRadiusChange::new`], [`TemporaryRadiusChange::revert`], [`with_temporary_radius_change`] | `SmTemporaryRadiusChange` (constructor, destructor) |
//! | [`TemporaryRadiusChange::set_up`] | `SmTemporaryRadiusChange::SetUp` |
//! | `revert_change` (private) | `SmTemporaryRadiusChange::Revert` |
//! | [`FilletLaw::linear`] | `SmLinearFilletLaw::SmLinearFilletLaw` |
//! | [`FilletLaw::bspline_elliptical`] | `SmBSplineFilletLaw::SmBSplineFilletLaw` (elliptical blend) |
//! | [`FilletLaw::bspline`] | `SmBSplineFilletLaw::SmBSplineFilletLaw(SmBSplineCurve*, const SmExtent1d&)` |
//!
//! Deviations:
//! - **Split rails** (WR-19502, not upstream). Before `SetFilletBrepEdgeMap` maps a
//!   geometry's rails, [`EdgeMapAccess::mapping_split_rail`] splits any rail that the
//!   stitched fillet B-rep splits and no one edge matches. The pieces join its other rails.
//! - **Solver approximation tolerance.** `SetFilletParameters` takes `TOL_FACTOR` times
//!   the edge's fit tolerance (`topology::edgeuse::p3::fit_tolerance`), not times an edge
//!   tolerance the healer raised only to cover the edge's edge/face gap; elsewhere the
//!   two are the same.
//! - **Exact arcs.** A circular round's generator takes the exact circle, as the fork's
//!   tangency-labs/smlib@523bc25 does, where upstream takes approximated arcs (WR-708);
//!   the fork builds it as its `SmGnSectionFSG` order-1 circle (3aae1c4), here the pinned
//!   `SmCircularCrossSectionFSG` with `bApproximateArcs` FALSE.
//! - **Object model.** As in `p3`, solvers, corners, fillet geometry, surface
//!   generators, laws handed in by the caller and B-reps are handles `O` resolved by an
//!   [`ExecutiveAccess`] adapter; the executive is p3's [`FilletExecutive`] state.
//!   Constructors that allocate upstream objects (`new SmFilletSolver`,
//!   `new SmFilletSurfaceGenerator`) are adapter calls taking every upstream
//!   argument: a [`SolverSpec`], or the `blend.fillet_solver_p1`
//!   `FilletSurfaceGenerator` record.
//! - **Fillet laws** build on the `FilletLaw` co-ported by `blend.fillet_standard_solver_p1`
//!   (PR #168), with the edge map, arc length and extended law curve of
//!   `blend.fillet_executive_p1` (PR #260, commit 38c5677c, a declared dependency). Upstream
//!   only logs (`SE`) a failed interpolation of the elliptical B-spline law and keeps a
//!   null law curve; the port returns the interpolation error instead. No input is known
//!   to make that interpolation fail (its parameters are the distinct `i / 100`).
//! - **RAII.** `SmTemporaryRadiusChange`'s destructor is
//!   [`TemporaryRadiusChange::revert`]; [`with_temporary_radius_change`] runs it after
//!   the body, also on errors. `SmTemporaryChangeValue` on the context's doing-Boolean
//!   flag and the fillet B-rep's editing flag is a save/restore around the body.
//! - **Error notes.** `SmFilletErrorInfo::NoteError` and
//!   `SmFilletExecutive::NoteFilletError` belong to `blend.fillet_executive_p1`; their
//!   `%p` message text cannot be reproduced and the messages carry the edge index only.
//! - **Null input.** `SetFilletParameters` dereferences a null variable-radius law list
//!   (for a variable-radius type) (UB-206); `SurfaceSurfaceFillet` dereferences a null
//!   UV curve. The port returns `SM_ERR_NULL_POINTER` there.
//! - **Bounds.** `CollectTangentEdgeSequence` follows tangent solver chains through
//!   the corners until a null tangent solver or the first solver. Upstream's corners pair
//!   their solvers symmetrically, so every chain ends there; as a defence against
//!   adapter input that breaks that pairing, each walk is bounded by the solver count
//!   plus one step, past which the port returns [`SolidError::InvalidInput`].
//! - **Law evaluation status.** `SmTemporaryRadiusChange::SetUp` ignores the status of
//!   `SmFilletLaw::Evaluate` and reads its first value, uninitialised after a failure;
//!   the port propagates the error before reading that value (UB-252). The constructors
//!   and the scope helpers report setup errors before entering the body (#458).
//! - The upstream debug drawing (`SM_GFX_CODE`) is omitted.
//! - Calls into units that are not ported return [`SolidError::Unported`] through the
//!   adapter defaults of [`ExecutiveAccess`].

use crate::blend::fillet_executive::p1::{SmoothSequenceAccess, SolverLoadingAccess};
use crate::blend::fillet_executive::p3::{
    ContextMark, ErrorInfo, ExecutionOptions, ExecutiveAccess, FilletExecutive,
};
use crate::blend::fillet_geom::p1::{EdgeMiddles, FilStatus, FilletEdgeType, FilletErrorType};
use crate::blend::fillet_section::section::{GnSectionFsg, OperationScope};
use crate::blend::fillet_solver::p1::FilletSurfaceGenerator;
use crate::blend::fillet_standard_solver::p1::{
    BoundaryTrimmingType, FilletLaw, FilletLawKind, FilletSolverType, FilletSurfaceGeneratorType,
};
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{ignored, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::solution_array::SolutionObject;
use crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
use crate::geom::vector2d::Vec2;
use crate::geom::vector3d::Point3;
use crate::intersect::point_class::ClassObject;
use crate::kernel::Kernel;
use crate::math::{EFF_ZERO, PI};
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use crate::surface::surface::Surface;

/// Actual retained objects used by the native fillet-edge mapping algorithm.
pub trait EdgeMapAccess<O: ClassObject + SolutionObject + Ord> {
    /// Body edges in native order.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_edges(&self, body: O) -> Result<Vec<O>>;
    /// Geometry retained by this solver, in native order.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_solver_geoms(&self, solver: O) -> Result<Vec<O>>;
    /// Primary and additional rails in native order.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_geom_rails(&self, geom: O) -> Result<Vec<Option<O>>>;
    /// Side edge uses in native order.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_side_edgeuses(&self, geom: O) -> Result<Vec<O>>;
    /// The edge owning this edge use.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_edgeuse_edge(&self, edgeuse: O) -> Result<Option<O>>;
    /// The source face of a fillet edge.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_original_face(&self, edge: O) -> Result<Option<O>>;
    /// The source edge of a fillet edge.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_original_edge(&self, edge: O) -> Result<Option<O>>;
    /// Corner edges in native order.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_corner_edges(&self, corner: O) -> Result<Vec<Option<O>>>;
    /// The corner setback distance.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_setback(&self, corner: O) -> Result<f64>;
    /// The edge name, type and status used in error reports.
    /// # Errors
    /// Invalid or missing object.
    fn mapping_note(&self, edge: O) -> Result<(Option<&'static str>, FilletEdgeType, FilStatus)>;
    /// Map the actual pseudo edge to the actual intermediate candidate edges, whose middles found
    /// so far are `middles`.
    /// # Errors
    /// Native lookup/evaluation errors, retaining earlier mapped edges.
    fn mapping_find(
        &mut self,
        k: &mut Kernel,
        edge: O,
        candidates: &[O],
        middles: &mut EdgeMiddles,
        multiple: bool,
    ) -> Result<()>;
    /// (Not upstream; #19502) Split rail `rail` of geometry `geom` (a main rail or one of
    /// its other rails) where the candidate edges split it end to end and none matches it
    /// whole, the pieces after the first joining the geometry's other rails on that side
    /// right after it; nothing otherwise.
    /// # Errors
    /// Invalid or missing object; those of the lookup and the split.
    fn mapping_split_rail(
        &mut self,
        k: &mut Kernel,
        geom: O,
        rail: O,
        candidates: &[O],
        middles: &mut EdgeMiddles,
    ) -> Result<()>;
}
impl<O, A> EdgeMapAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn mapping_edges(&self, body: O) -> Result<Vec<O>> {
        ExecutiveAccess::edges(self, body)
    }
    fn mapping_solver_geoms(&self, solver: O) -> Result<Vec<O>> {
        ExecutiveAccess::solver_geoms(self, solver)
    }
    fn mapping_geom_rails(&self, geom: O) -> Result<Vec<Option<O>>> {
        ExecutiveAccess::geom_rails(self, geom)
    }
    fn mapping_side_edgeuses(&self, geom: O) -> Result<Vec<O>> {
        ExecutiveAccess::geom_side_edgeuses(self, geom)
    }
    fn mapping_edgeuse_edge(&self, edgeuse: O) -> Result<Option<O>> {
        ExecutiveAccess::edgeuse_edge(self, edgeuse)
    }
    fn mapping_original_face(&self, edge: O) -> Result<Option<O>> {
        ExecutiveAccess::fillet_edge_original_face(self, edge)
    }
    fn mapping_original_edge(&self, edge: O) -> Result<Option<O>> {
        ExecutiveAccess::fillet_edge_original_edge(self, edge)
    }
    fn mapping_corner_edges(&self, corner: O) -> Result<Vec<Option<O>>> {
        ExecutiveAccess::corner_edges(self, corner)
    }
    fn mapping_setback(&self, corner: O) -> Result<f64> {
        ExecutiveAccess::corner_setback_distance(self, corner)
    }
    fn mapping_note(&self, edge: O) -> Result<(Option<&'static str>, FilletEdgeType, FilStatus)> {
        ExecutiveAccess::fillet_edge_note(self, edge)
    }
    fn mapping_find(
        &mut self,
        k: &mut Kernel,
        edge: O,
        candidates: &[O],
        _: &mut EdgeMiddles,
        multiple: bool,
    ) -> Result<()> {
        ExecutiveAccess::find_fillet_brep_edge(self, k, edge, candidates, multiple)
    }
    /// The executive's access has no pseudo B-rep of its own to split: its rails map as
    /// upstream's do.
    fn mapping_split_rail(
        &mut self,
        _: &mut Kernel,
        _: O,
        _: O,
        _: &[O],
        _: &mut EdgeMiddles,
    ) -> Result<()> {
        Ok(())
    }
}

/// `SetFilletParameters`' note for a G^n section of another order or thumbweight (WR-685).
const GN_INVALID: &str =
    "SetFilletParameters: a G^n section's order must be 2 to 4 and its thumbweight below 1.";

const OP: &str = "blend::fillet_executive::p2";

/// A missing thing the executive built (upstream `NER`): a [`BlendFailure::Defect`]
/// keeping the status `SM_ERR_NULL_POINTER`, `why` saying why it is always there.
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// Why a solver's corner is always there when the law sequences are walked.
const CORNERS_BUILT: &str = "a filleted edge's solver has no corner at an end: the corners are \
     built at both ends of every solver's edge before the law sequences are walked";

/// Why a variable-radius change's rail and side edge uses always have edges.
const RAIL_EDGES: &str = "a variable-radius solver's rail or side edge use has no edge: a solver \
     rolls on an edge use of its edge, and its side edge use is one of the fillet geometry's, \
     each built on an edge";

/// Why a solver's rail and side edges are always there once its geometry is built.
const FILLET_EDGES_BUILT: &str = "a solver's fillet geometry has no rail, edge use or side \
     edge: the fillet B-rep is built with a rail and a side edge on every solver it maps";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// `SM_DEG2RAD(adeg)`: `adeg * (SM_PI / 180)`.
fn deg_to_rad(deg: f64) -> f64 {
    deg * (PI / 180.0)
}

// ---- fillet laws -------------------------------------------------------------------------

/// `SmFilletLaw::Evaluate(dParameter, crCurveInterval, bReverseOrientation, dValues)`
/// (`blend::fillet_executive::p1`).
fn law_evaluate(
    law: &mut FilletLaw,
    parameter: f64,
    interval: &Extent1d,
    reverse: bool,
) -> Result<[f64; 3]> {
    law.evaluate(parameter, interval, reverse)
}

// ---- adapter specs -----------------------------------------------------------------------

/// The fillet solver to allocate, with every constructor argument and the setters
/// `SurfaceSurfaceFillet` applies right after construction.
#[derive(Debug, Clone, Copy)]
pub enum SolverSpec<'a, O> {
    /// `SmConstantRadiusFS(ctx, dApproxTol, dAngTolRad, dTanTolRad, dRadius, pEU,
    /// pdOptSecondRadius)`.
    ConstantRadius {
        /// `dApproxTol`.
        approx_tol: f64,
        /// `dAngTolRad`.
        ang_tol_rad: f64,
        /// `dTanTolRad`.
        tan_tol_rad: f64,
        /// `dRadius`.
        radius: f64,
        /// `pEU`.
        edgeuse: O,
        /// `pdOptSecondRadius`: the offset of the second edge use's surface (`None` for
        /// null, the upstream call; the fork's `pOptSecondRadii` entry, f653ac9).
        second_radius: Option<f64>,
    },
    /// `SmConstantDistanceFS(ctx, dApproxTol, dAngTolRad, dTanTolRad, dRadius, pEU)`.
    ConstantDistance {
        /// `dApproxTol`.
        approx_tol: f64,
        /// `dAngTolRad`.
        ang_tol_rad: f64,
        /// `dTanTolRad`.
        tan_tol_rad: f64,
        /// `dRadius`.
        radius: f64,
        /// `pEU`.
        edgeuse: O,
    },
    /// `SmVariableRadiusFS(ctx, dApproxTol, dAngTolRad, dTanTolRad, dRadius, pEU,
    /// rLaw, bReverse)`.
    VariableRadius {
        /// `dApproxTol`.
        approx_tol: f64,
        /// `dAngTolRad`.
        ang_tol_rad: f64,
        /// `dTanTolRad`.
        tan_tol_rad: f64,
        /// `dRadius`.
        radius: f64,
        /// `pEU`.
        edgeuse: O,
        /// The law (`*(*pOptVarRadLaws)[ii]`).
        law: O,
        /// The law orientation argument (`FALSE` from `SetFilletParameters`).
        reverse: bool,
    },
    /// `SmSurfaceSurfaceFS(ctx, dTolerance, dAngTol, dTanTol, |r1|, |r2|, *pSur1,
    /// *pSur2, bOrient1, bOrient2, sGuess1, sGuess2)`, then `SetFilletTrimType` and
    /// `SetReverseTrim`.
    SurfaceSurface {
        /// `dTolerance`.
        tolerance: f64,
        /// `dAngTol`.
        ang_tol: f64,
        /// `dTanTol`.
        tan_tol: f64,
        /// The two absolute radii.
        radii: [f64; 2],
        /// `*pSur1`, `*pSur2`.
        surfaces: [&'a Surface; 2],
        /// `bOrient1`, `bOrient2`.
        orientations: [bool; 2],
        /// `sGuess1`, `sGuess2`.
        guesses: [Vec2; 2],
        /// `SetFilletTrimType(eFilTrimType)`.
        trim_type: BoundaryTrimmingType,
        /// `SetReverseTrim(bReverseTrim)`.
        reverse_trim: bool,
    },
}

// ---- SetFilletParameters -------------------------------------------------------------------

/// Live construction and topology operations used by `SetFilletParameters`.
/// Full executive adapters retain their behavior through exact delegation.
pub trait FilletParametersAccess<O: ClassObject + SolutionObject + Ord>:
    SolverLoadingAccess<O>
{
    /// The actual B-rep tolerance (or its approximation tolerance).
    ///
    /// # Errors
    /// Object resolution or tolerance query failures.
    fn parameters_tolerance(&self, k: &Kernel, brep: O, approx: bool) -> Result<f64>;
    /// Allocate the actual generator descriptor in its owning store.
    ///
    /// # Errors
    /// Allocation or identity exhaustion.
    fn parameters_new_generator(
        &mut self,
        k: &mut Kernel,
        generator: FilletSurfaceGenerator,
    ) -> Result<O>;
    /// The actual solid-sector edge use selected by `GetBlendEdgeuse`.
    ///
    /// # Errors
    /// The native topology or geometry query failures.
    fn parameters_blend_edgeuse(&mut self, k: &mut Kernel, edge: O) -> Result<Option<O>>;
    /// The tolerance geometry is fitted at along the actual edge (upstream: the edge
    /// tolerance). Not upstream: on a B-rep, the edge tolerance unless that only covers
    /// the edge's edge/face gap (`topology::edgeuse::p3::fit_tolerance`), so a tolerance
    /// the healer raised to cover a gap does not loosen the solver's approximation.
    ///
    /// # Errors
    /// Object resolution, tolerance query or edge/face gap failures.
    fn parameters_edge_tolerance(&mut self, k: &Kernel, edge: O) -> Result<f64>;
    /// How far the edge lies from its faces: its largest measured edge/face gap. The stored
    /// tolerance (an upper bound on that gap) where nothing can be measured.
    ///
    /// # Errors
    /// Object resolution or gap query failures.
    fn parameters_edge_gap(&mut self, k: &Kernel, edge: O) -> Result<f64>;
    /// The tolerance a blend is approximated to along `edge` of a B-rep of tolerance `brep_tol`:
    /// [`TOL_FACTOR`] times as finely as the edge is known [B332]:
    /// how far the edge actually lies from its faces, at least the B-rep's tolerance, and
    /// never more than the edge's stored tolerance (so no tolerance is widened). Upstream
    /// took the stored tolerance, an upper bound that rounds compound: each made its new
    /// edges at 4 times its edge's, and a round of those took 4 times again. An exact edge
    /// carrying 2.6e-3 on a B-rep of 1e-5 gave the round's edges and vertices about 1e-2,
    /// past the B-rep's bound on them (1000 times its tolerance), and the full check
    /// refused the result.
    ///
    /// # Errors
    /// Those of [`Self::parameters_edge_tolerance`] and [`Self::parameters_edge_gap`].
    fn parameters_approx_tolerance(&mut self, k: &Kernel, edge: O, brep_tol: f64) -> Result<f64> {
        // the tolerance geometry is fitted at along the edge (not one raised to cover its
        // edge/face gap)
        let stored = self.parameters_edge_tolerance(k, edge)?;
        // An edge stored at the B-rep's tolerance or finer keeps it whatever its gap
        // measures, so the gap (which evaluates the faces' surfaces, a reopened round's
        // definition among them) is measured only where it can change the result.
        let accuracy = if stored <= brep_tol {
            stored
        } else {
            self.parameters_edge_gap(k, edge)?.max(brep_tol).min(stored)
        };
        Ok(TOL_FACTOR * accuracy)
    }
    /// Construct and retain the concrete solver selected by its native spec.
    ///
    /// # Errors
    /// Constructor failures or an unsupported concrete constructor in this adapter.
    fn parameters_new_solver(&mut self, k: &mut Kernel, spec: &SolverSpec<'_, O>) -> Result<O>;
    /// Assign the actual generator to the actual solver.
    ///
    /// # Errors
    /// Solver or generator resolution failures.
    fn parameters_set_generator(&mut self, solver: O, generator: O) -> Result<()>;
    /// `pBrep->IsLiveTopologyMember(pEdge)`: whether `edge` is on the B-rep's edge list.
    ///
    /// # Errors
    /// Object resolution failures.
    fn parameters_edge_is_live(&self, brep: O, edge: O) -> Result<bool>;
    /// The fork's `SplitBlendedVertexFans` (tangency-labs/smlib `e418750`, WR-665): each
    /// filleted edge's start and end vertex, once each and not one made here, split into
    /// one vertex per fan of faces
    /// (`SmBrep::SplitVertexByFans`); the points of the vertices split, in order, for
    /// `JoinBlendedVertexFans`. Only an adapter over a live target can split; the default
    /// splits nothing.
    ///
    /// # Errors
    /// Those of the split.
    fn parameters_split_blended_vertex_fans(
        &mut self,
        k: &Kernel,
        brep: O,
        edges: &[O],
    ) -> Result<Vec<Point3>> {
        let _ = (k, brep, edges);
        Ok(Vec::new())
    }
    /// The edges that continue `edges` across seams' vertices: where a picked edge's end is
    /// a vertex that only a seam splits it at, the rest of its own curve between the same two
    /// faces is the same edge to the user, and a blend does not end there (#2864). Each
    /// continuation names the picked edge it continues (its index in `edges`), whether its
    /// blend edge use lies on the other face of the two than that edge's (so a size given per
    /// support swaps), and it is a new edge, not picked and not named twice. Not upstream
    /// (solidcore's). Only an adapter over a live target can walk; the default finds none.
    ///
    /// # Errors
    /// Those of the topology walks and the seam and tangency tests.
    fn parameters_runs_on_across_seams(
        &mut self,
        k: &Kernel,
        edges: &[O],
        ang_tol_deg: f64,
    ) -> Result<Vec<RunOn<O>>> {
        let _ = (k, edges, ang_tol_deg);
        Ok(Vec::new())
    }
}

/// An edge a picked edge runs on into across a seam's vertex
/// ([`FilletParametersAccess::parameters_runs_on_across_seams`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOn<O> {
    /// The index of the picked edge it continues, among the picked edges.
    pub source: usize,
    /// The edge.
    pub edge: O,
    /// Whether its blend edge use is on the other face of the two than the picked edge's.
    pub flipped: bool,
}

impl<O, A> FilletParametersAccess<O> for A
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    fn parameters_tolerance(&self, k: &Kernel, brep: O, approx: bool) -> Result<f64> {
        ExecutiveAccess::tolerance(self, k, brep, approx)
    }
    fn parameters_new_generator(
        &mut self,
        k: &mut Kernel,
        generator: FilletSurfaceGenerator,
    ) -> Result<O> {
        ExecutiveAccess::new_surface_generator(self, k, generator)
    }
    fn parameters_blend_edgeuse(&mut self, k: &mut Kernel, edge: O) -> Result<Option<O>> {
        ExecutiveAccess::blend_edgeuse(self, k, edge)
    }
    fn parameters_edge_tolerance(&mut self, _k: &Kernel, edge: O) -> Result<f64> {
        // (an adapter's edge has no edge/face gaps to tell apart: its tolerance)
        ExecutiveAccess::edge_tolerance(self, edge)
    }
    /// An executive adapter measures no gaps: its edge's tolerance, which bounds the gap.
    fn parameters_edge_gap(&mut self, _k: &Kernel, edge: O) -> Result<f64> {
        ExecutiveAccess::edge_tolerance(self, edge)
    }
    fn parameters_new_solver(&mut self, k: &mut Kernel, spec: &SolverSpec<'_, O>) -> Result<O> {
        ExecutiveAccess::new_fillet_solver(self, k, spec)
    }
    fn parameters_set_generator(&mut self, solver: O, generator: O) -> Result<()> {
        ExecutiveAccess::set_surface_generator(self, solver, generator)
    }
    fn parameters_edge_is_live(&self, brep: O, edge: O) -> Result<bool> {
        Ok(ExecutiveAccess::edges(self, brep)?.contains(&edge))
    }
}

/// The arguments of `SetFilletParameters` (edge pointers, possibly different
/// parameters on each edge). A type or value list holds one entry for all edges or
/// one per edge.
#[derive(Debug, Clone, Copy)]
pub struct FilletParameters<'a, O> {
    /// `pBrep` (kept as the target when not null).
    pub brep: Option<O>,
    /// `rEdgePtrs`.
    pub edges: &'a [O],
    /// `rXSectTypes`.
    pub xsect_types: &'a [FilletSurfaceGeneratorType],
    /// `rRadiusTypes`.
    pub radius_types: &'a [FilletSolverType],
    /// `rRadiusValues`.
    pub radius_values: &'a [f64],
    /// `pOptVarRadLaws` (`None` for the null list; `None` entries are null laws).
    pub var_rad_laws: Option<&'a [Option<O>]>,
    /// `dApproxTol` (default if `<= SM_EFF_ZERO`: 10 times the B-rep tolerance).
    pub approx_tol: f64,
    /// `dAngTolDeg` (default if `<= SM_EFF_ZERO`: 20).
    pub ang_tol_deg: f64,
    /// `dTanTolDeg` (default if `<= SM_EFF_ZERO`: 10).
    pub tan_tol_deg: f64,
    /// `dXSectTol` (default if `<= SM_EFF_ZERO`: 0.05).
    pub xsect_tol: f64,
    /// `lContinuity` (header default 1).
    pub continuity: u32,
    /// `dThumbweight` (header default 1.0).
    pub thumbweight: f64,
    /// The fork's `pOptSecondRadii` (tangency-labs/smlib `f653ac9`; header default
    /// `NULL`, here `None`): one entry per edge, the offset of each constant-radius
    /// solver's second edge use's surface (`radius_values` gives the first's), for a
    /// chamfer with unequal setbacks. Read only for `SM_FS_CONST_RADIUS` edges.
    pub second_radii: Option<&'a [f64]>,
}

/// `SetFilletParameters`' factor from how accurately an edge is known to its solver's
/// approximation tolerance (`TOL_FACTOR`, "works well in practice").
pub(crate) const TOL_FACTOR: f64 = 4.0;

/// The share of the check's limit on a tolerance ([`LARGE_SMALL_SIZE_RATIO`] times the B-rep's)
/// a blend is held to ([`with_tolerances_in_check`]): half, as attaching a trim raises its edge to
/// twice the trim's distance.
const SHARE_OF_LIMIT: f64 = 0.5;

thread_local! {
    static PAST_CHECK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static IN_CHECK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STOP_PAST: std::cell::Cell<StopPast> = const { std::cell::Cell::new(StopPast::No) };
    static LOWERED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CHAMFERS_FINER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CHAMFERS_AS_STORED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Not upstream: how many chamfers this thread has approximated finer than upstream though the
/// check takes upstream's tolerance (a count that only grows; [`chamfer_fit_in_check`]).
#[must_use]
pub fn chamfers_made_finer() -> u64 {
    CHAMFERS_FINER.with(std::cell::Cell::get)
}

/// Not upstream: `f` with this thread's chamfers approximated to upstream's tolerance wherever the
/// check takes it ([`chamfer_fit_in_check`]).
pub fn with_chamfers_as_stored<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            CHAMFERS_AS_STORED.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(CHAMFERS_AS_STORED.with(|c| c.replace(true)));
    f()
}

/// Not upstream: which of two tolerances a chamfer is approximated to on a B-rep of tolerance
/// `brep_tol`: `finer`, a round's, or under [`with_chamfers_as_stored`] upstream's `stored` where
/// `factor` times that is one the check takes. A chamfer made finer where it need not be is counted
/// ([`chamfers_made_finer`]).
pub(crate) fn chamfer_fit_in_check(stored: f64, finer: f64, factor: f64, brep_tol: f64) -> f64 {
    if !(finer < stored && stored * factor < LARGE_SMALL_SIZE_RATIO * brep_tol) {
        return finer;
    }
    if CHAMFERS_AS_STORED.with(std::cell::Cell::get) {
        return stored;
    }
    CHAMFERS_FINER.with(|n| n.set(n.get().wrapping_add(1)));
    finer
}

/// What a tolerance the check refuses does to the session that meets it ([`stopping_past_check`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopPast {
    /// Nothing: it is counted.
    No,
    /// It stops the session.
    Asked,
    /// It did.
    Stopped,
}

/// Not upstream: `f`, the preparation of a session, stopped ([`SolidError::Cancelled`]) at the first
/// blend that would be approximated to a tolerance the check refuses and could be held inside it
/// ([`with_tolerances_in_check`]), where `stop` asks for it; and whether it was.
pub fn stopping_past_check<T>(stop: bool, f: impl FnOnce() -> T) -> (T, bool) {
    struct Restore(StopPast);
    impl Drop for Restore {
        fn drop(&mut self) {
            STOP_PAST.with(|c| c.set(self.0));
        }
    }
    let asked = if stop { StopPast::Asked } else { StopPast::No };
    let _restore = Restore(STOP_PAST.with(|c| c.replace(asked)));
    let made = f();
    let stopped = STOP_PAST.with(std::cell::Cell::get) == StopPast::Stopped;
    (made, stopped)
}

/// Whether such a tolerance stops the session under way ([`stopping_past_check`]).
pub(crate) fn stops_past_check() -> bool {
    STOP_PAST.with(std::cell::Cell::get) == StopPast::Asked
}

/// Stops the session under way at the blend [`tolerance_in_check`] is asked for with the same values,
/// where that is asked ([`stopping_past_check`]).
///
/// # Errors
/// [`SolidError::Cancelled`] where it stops.
pub(crate) fn stop_past_check(fit: f64, factor: f64, brep_tol: f64) -> Result<()> {
    if !stops_past_check() || held_in_check(fit, factor, brep_tol).is_none() {
        return Ok(());
    }
    STOP_PAST.with(|c| c.set(StopPast::Stopped));
    Err(SolidError::Cancelled { operation: OP })
}

/// Not upstream: how often on this thread a session made its blends' tolerances finer after it set
/// them (a count that only grows): such a session's faces need not carry the one it set.
#[must_use]
pub fn tolerances_lowered() -> u64 {
    LOWERED.with(std::cell::Cell::get)
}

/// Counts one more ([`tolerances_lowered`]).
pub(crate) fn note_tolerances_lowered() {
    LOWERED.with(|n| n.set(n.get().wrapping_add(1)));
}

/// Not upstream: how many blends of an edge this thread has approximated to a tolerance the check
/// refuses (a count that only grows). Their faces and edges carry it ([`tolerance_in_check`]).
#[must_use]
pub fn tolerances_past_check() -> u64 {
    PAST_CHECK.with(std::cell::Cell::get)
}

/// Not upstream: `f` with this thread's blends approximated within what the check takes
/// ([`tolerance_in_check`]).
pub fn with_tolerances_in_check<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            IN_CHECK.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(IN_CHECK.with(|c| c.replace(true)));
    f()
}

/// Not upstream: the tolerance a blend is approximated to, `factor` times `fit`
/// ([`FilletParametersAccess::parameters_approx_tolerance`]) on a B-rep of tolerance `brep_tol`.
/// The new faces and edges carry it, and the check refuses one of [`LARGE_SMALL_SIZE_RATIO`] times
/// the B-rep's: an edge known to a 250th of that is blended past it. Such a blend is counted
/// ([`tolerances_past_check`]), and under [`with_tolerances_in_check`] it is approximated to
/// [`SHARE_OF_LIMIT`] of the limit, never finer than the edge is known.
pub(crate) fn tolerance_in_check(fit: f64, factor: f64, brep_tol: f64) -> f64 {
    match held_in_check(fit, factor, brep_tol) {
        None => fit * factor,
        Some(held) if IN_CHECK.with(std::cell::Cell::get) => held,
        Some(_) => {
            PAST_CHECK.with(|n| n.set(n.get().wrapping_add(1)));
            fit * factor
        }
    }
}

/// The tolerance [`tolerance_in_check`] holds a blend to where `factor` times `fit` is one the check
/// refuses; `None` where it takes that one, or no held one is inside the limit.
fn held_in_check(fit: f64, factor: f64, brep_tol: f64) -> Option<f64> {
    let (tol, limit) = (fit * factor, LARGE_SMALL_SIZE_RATIO * brep_tol);
    let held = (SHARE_OF_LIMIT * limit).max(fit / TOL_FACTOR);
    (tol.is_finite() && tol >= limit && held < limit).then_some(held)
}

/// Whether one list entry serves all `n` edges (`TRUE`), one serves each (`FALSE`),
/// or neither (`UNSURE`, here `None`).
fn single(len: usize, n: usize) -> Option<bool> {
    if len == 1 {
        Some(true)
    } else if len == n {
        Some(false)
    } else {
        None
    }
}

impl<O: ClassObject + SolutionObject + Ord> FilletExecutive<O> {
    /// `CheckEdgesAreInBrep`: every edge must be a live edge of `brep`; otherwise a
    /// foreign edge's own B-rep would be modified before the fillet fails.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` (after noting the error) for a null B-rep or an edge not
    /// on its edge list; those of the adapter. Returns the B-rep.
    fn check_edges_are_in_brep<A>(&mut self, access: &A, brep: Option<O>, edges: &[O]) -> Result<O>
    where
        A: FilletParametersAccess<O> + ?Sized,
    {
        let Some(brep) = brep else {
            self.error.note_error(
                FilletErrorType::InvalidInput,
                Some("SetFilletParameters: Null target Brep.\n"),
            );
            return Err(SolidError::blend(OP, BlendFailure::TargetNotGiven));
        };
        for (ie, &edge) in edges.iter().enumerate() {
            if !access.parameters_edge_is_live(brep, edge)? {
                self.error.note_error(
                    FilletErrorType::InvalidInput,
                    Some(&format!("Edge[ {ie:2} ]: not an edge of the target Brep\n")),
                );
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::EdgeNotInTarget { index: ie },
                ));
            }
        }
        Ok(brep)
    }

    /// Reset the execution switches and per-preparation bookkeeping shared by
    /// native parameter setup and the session's two-offset convenience setup.
    pub(crate) fn reset_parameter_state(&mut self) {
        // First set some standard flags.
        self.options = ExecutionOptions {
            piecewise_merge: false,
            topology_insertion: true,
            global_merge: false,
            trimming: true,
            classification: true,
            keep_in_fills: super::session::features_kept_in_fills(),
            run_on_past_gaps: false,
        };
        // the fork's (WR-631): no cliff overflow, no open ends yet
        self.cliff_overflow = false;
        self.end_runs.clear();
        self.continued_cliffs.clear();
        self.open_ends.clear();
        // the fork's (WR-634): no overflow edges yet, no mitred edges (9ba2b12)
        self.overflow_edges.clear();
        self.mitred_edges.clear();
        self.overflow_end_pairs.clear();
        // Not the fork's (WR-665, e418750, clears them here): the fan split points are
        // kept. An earlier preparation's split is still in the body, and this one finds
        // those vertices split already and records nothing, so clearing them would leave
        // `JoinBlendedVertexFans` nothing to join. They are cleared by the join and when
        // the target changes (`set_fillet_parameters`).
    }

    /// `SetFilletParameters`: resets the five operation switches to their common
    /// values and, for each edge, creates its fillet solver (of the edge's radius type
    /// and value, on its blend edge use) and gives it the surface generator of its
    /// cross-section type; the executive is initialized when every edge succeeded. An
    /// empty edge list succeeds without initializing.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` (after noting the error) for a null B-rep or an edge that
    /// is not a live edge of it (`CheckEdgesAreInBrep`), list sizes that fit neither
    /// one nor every edge, an unknown cross-section type, an edge without blend edge
    /// use, a missing variable-radius law or an unsupported radius type;
    /// `SM_ERR_NULL_POINTER` for a null law list upstream dereferences; those of the
    /// adapter calls.
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn set_fillet_parameters<A>(
        &mut self,
        k: &mut Kernel,
        access: &mut A,
        params: &FilletParameters<'_, O>,
    ) -> Result<()>
    where
        A: FilletParametersAccess<O> + ?Sized,
    {
        self.initialized = false;

        if let Some(brep) = params.brep {
            // another body: the points split on the earlier one are not this one's
            if self.target != Some(brep) {
                self.fan_split_points.clear();
            }
            self.target = Some(brep);
        }

        self.reset_parameter_state();

        let num_filleted_edges = params.edges.len();
        if num_filleted_edges < 1 {
            return Ok(());
        }

        // the B-rep, checked here (upstream reads `pBrep` again below)
        let brep = self.check_edges_are_in_brep(access, params.brep, params.edges)?;
        let mut ang_tol_deg = params.ang_tol_deg;
        if ang_tol_deg <= EFF_ZERO {
            ang_tol_deg = 20.0;
        }
        let mut tan_tol_deg = params.tan_tol_deg;
        if tan_tol_deg <= EFF_ZERO {
            tan_tol_deg = 10.0;
        }
        // Not upstream (#2864): a seam is the surface's parameterisation, not a feature, so
        // the blend of a picked edge runs on across a seam's vertex into the rest of its own
        // curve, which takes the picked edge's parameters. A variable radius's law runs along
        // its own edge and gives no radius past it: its edge is not run on, and its End at the
        // seam's vertex is refused (`blend_corner::end`).
        let mut edges = params.edges.to_vec();
        // per edge: the index of the picked edge whose parameters it takes, and whether its
        // supports are that edge's swapped
        let mut sources: Vec<(usize, bool)> = (0..num_filleted_edges).map(|i| (i, false)).collect();
        let has_law = |i: usize| {
            let at = if params.radius_types.len() == 1 { 0 } else { i };
            params.radius_types.get(at) == Some(&FilletSolverType::VariableRadius)
        };
        for run_on in access.parameters_runs_on_across_seams(k, params.edges, tan_tol_deg)? {
            if !has_law(run_on.source) {
                edges.push(run_on.edge);
                sources.push((run_on.source, run_on.flipped));
            }
        }
        let edges = edges.as_slice();
        // the fork's SplitBlendedVertexFans (WR-665, tangency-labs/smlib@e418750)
        let points = access.parameters_split_blended_vertex_fans(k, brep, edges)?;
        self.fan_split_points.extend(points);

        let single_xsect_type = single(params.xsect_types.len(), num_filleted_edges);
        let single_radius_type = single(params.radius_types.len(), num_filleted_edges);
        let single_radius_value = single(params.radius_values.len(), num_filleted_edges);

        let (Some(single_xsect_type), Some(single_radius_type), Some(single_radius_value)) =
            (single_xsect_type, single_radius_type, single_radius_value)
        else {
            self.error.note_error(
                FilletErrorType::InvalidInput,
                Some("SetFilletParameters: Input array size mismatch."),
            );
            return Err(SolidError::blend(
                OP,
                BlendFailure::ParameterListSizes {
                    edges: num_filleted_edges,
                    cross_sections: params.xsect_types.len(),
                    radius_types: params.radius_types.len(),
                    radii: params.radius_values.len(),
                },
            ));
        };

        // pBrep->GetContext(): `brep`, checked above

        // Note, dApproxTol will be reset for each edge: the default (10 times the B-rep
        // tolerance) is computed but never read.
        if params.approx_tol <= EFF_ZERO {
            let _ = 10.0 * access.parameters_tolerance(k, brep, false)?;
        }
        let mut xsect_tol = params.xsect_tol;
        if xsect_tol <= EFF_ZERO {
            xsect_tol = 0.05;
        }
        let ang_tol_rad = deg_to_rad(ang_tol_deg);
        let tan_tol_rad = deg_to_rad(tan_tol_deg);

        // We will use these values throughout, if Single is requested.
        let first = |what| invalid(what);
        let mut radius_type = *params
            .radius_types
            .first()
            .ok_or_else(|| first("no radius type"))?;
        let mut xsect_type = *params
            .xsect_types
            .first()
            .ok_or_else(|| first("no cross-section type"))?;
        let mut radius = *params
            .radius_values
            .first()
            .ok_or_else(|| first("no radius"))?;
        // the one generator of a single cross-section type, made before the edges
        let mut single_generator: Option<O> = None;

        // the fork's SmGnSectionFSG in place of the blend curve (WR-685)
        let gn_order = params.continuity as usize;
        let gn_invalid = |kind: FilletSurfaceGeneratorType| {
            kind == FilletSurfaceGeneratorType::BlendCurve
                && !GnSectionFsg::is_valid(gn_order, params.thumbweight)
        };
        let gn_section_invalid = || {
            SolidError::blend(
                OP,
                BlendFailure::GnSectionInvalid {
                    order: gn_order,
                    thumbweight: params.thumbweight,
                },
            )
        };
        let generator_spec = |kind: FilletSurfaceGeneratorType, circular_tol: f64| match kind {
            FilletSurfaceGeneratorType::Linear => Some(FilletSurfaceGenerator::Linear),
            // the exact circle, not upstream's approximated arcs (WR-708)
            FilletSurfaceGeneratorType::Circular => Some(FilletSurfaceGenerator::circular(
                false,
                circular_tol,
                false,
                false,
            )),
            FilletSurfaceGeneratorType::BlendCurve => Some(FilletSurfaceGenerator::GnSection(
                GnSectionFsg::new(gn_order, params.thumbweight),
            )),
            FilletSurfaceGeneratorType::Conic => Some(FilletSurfaceGenerator::Conic),
            FilletSurfaceGeneratorType::Unknown => None,
        };

        if single_xsect_type {
            if gn_invalid(xsect_type) {
                self.error
                    .note_error(FilletErrorType::InvalidInput, Some(GN_INVALID));
                return Err(gn_section_invalid());
            }
            let Some(spec) = generator_spec(xsect_type, xsect_tol) else {
                self.error.note_error(
                    FilletErrorType::InvalidInput,
                    Some("SetFilletParameters: Invalid Fillet Surface Generator type."),
                );
                return Err(SolidError::blend(OP, BlendFailure::CrossSectionTypeUnknown));
            };
            let fsg = access.parameters_new_generator(k, spec)?;
            single_generator = Some(fsg);
            // Save it, so that we can delete it when filleting is finished.
            self.add_fillet_surface_generator(fsg);
        }

        // Now for each Filleted Edge (and each edge one runs on into, with its parameters).
        for (&edge, &(ii, flipped)) in edges.iter().zip(&sources) {
            // 1. Find the appropriate Edgeuse for the fillet.
            let Some(eu) = access.parameters_blend_edgeuse(k, edge)? else {
                // This edge is not filletable.
                self.error.note_edge_error(
                    Some(edge),
                    FilStatus::Failure,
                    FilletErrorType::InvalidInput,
                    Some(&format!("Edge[ {ii:2} ]: cannot be filleted\n")),
                );
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::EdgeNotFilletable { index: ii },
                ));
            };

            // 2. Fillet Solver: switch on radius type.
            if !single_radius_type {
                radius_type = *params
                    .radius_types
                    .get(ii)
                    .ok_or_else(|| first("radius type list too short"))?;
            }
            if !single_radius_value {
                radius = *params
                    .radius_values
                    .get(ii)
                    .ok_or_else(|| first("radius list too short"))?;
            }

            let brep_tol = access.parameters_tolerance(k, brep, false)?;
            let fit = access.parameters_approx_tolerance(k, edge, brep_tol)?;
            stop_past_check(fit, self.tolerance_factor, brep_tol)?;
            let approx_tol = tolerance_in_check(fit, self.tolerance_factor, brep_tol);

            let spec = match radius_type {
                FilletSolverType::ConstRadius => {
                    // the fork's pOptSecondRadii (tangency-labs/smlib f653ac9)
                    let mut second_radius = None;
                    if let Some(second_radii) = params.second_radii {
                        if second_radii.len() != num_filleted_edges {
                            self.error.note_error(
                                FilletErrorType::InvalidInput,
                                Some("SetFilletParameters: second radii size mismatch."),
                            );
                            return Err(SolidError::blend(
                                OP,
                                BlendFailure::PerEdgeListLength {
                                    edges: num_filleted_edges,
                                    given: second_radii.len(),
                                },
                            ));
                        }
                        second_radius = second_radii.get(ii).copied();
                    }
                    // a run-on edge whose blend edge use is on the other face: its supports
                    // are the picked edge's swapped
                    let (radius, second_radius) = match second_radius {
                        Some(second) if flipped => (second, Some(radius)),
                        _ => (radius, second_radius),
                    };
                    Some(SolverSpec::ConstantRadius {
                        approx_tol,
                        ang_tol_rad,
                        tan_tol_rad,
                        radius,
                        edgeuse: eu,
                        second_radius,
                    })
                }
                FilletSolverType::ConstDist => Some(SolverSpec::ConstantDistance {
                    approx_tol,
                    ang_tol_rad,
                    tan_tol_rad,
                    radius,
                    edgeuse: eu,
                }),
                FilletSolverType::VariableRadius => {
                    let laws = params.var_rad_laws.ok_or_else(|| {
                        SolidError::blend(OP, BlendFailure::VariableRadiusLawsNotGiven)
                    })?;
                    let Some(law) = laws.get(ii).copied().flatten() else {
                        self.error.note_edge_error(
                            Some(edge),
                            FilStatus::Failure,
                            FilletErrorType::InvalidInput,
                            Some(&format!(
                                "Edge[ {ii:2} ]: no variable-radius law specified\n"
                            )),
                        );
                        return Err(SolidError::blend(
                            OP,
                            BlendFailure::VariableRadiusLawMissing { index: ii },
                        ));
                    };
                    Some(SolverSpec::VariableRadius {
                        approx_tol,
                        ang_tol_rad,
                        tan_tol_rad,
                        radius,
                        edgeuse: eu,
                        law,
                        reverse: false,
                    })
                }
                // Not set up for these yet (they fall through to SM_FS_UNKNOWN).
                FilletSolverType::SurfSurf
                | FilletSolverType::CurveBased
                | FilletSolverType::ConstRadiusAssisted
                | FilletSolverType::Unknown => None,
            };
            let Some(spec) = spec else {
                self.error.note_edge_error(
                    Some(edge),
                    FilStatus::Failure,
                    FilletErrorType::InvalidInput,
                    Some(&format!(
                        "Edge[ {ii:2} ]: invalid radius type (Fillet Solver)\n"
                    )),
                );
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::RadiusTypeNotForEdges {
                        index: ii,
                        kind: radius_type,
                    },
                ));
            };
            let fs = access.parameters_new_solver(k, &spec)?;
            self.load_fillet_solver(k, access, fs)?;

            // 3. Fillet Surface Generator: switch on cross-section type (a per-edge one
            // where the cross-section type is not single).
            let fsg = if let Some(fsg) = single_generator {
                fsg
            } else {
                xsect_type = *params
                    .xsect_types
                    .get(ii)
                    .ok_or_else(|| first("cross-section type list too short"))?;
                if gn_invalid(xsect_type) {
                    self.error
                        .note_error(FilletErrorType::InvalidInput, Some(GN_INVALID));
                    return Err(gn_section_invalid());
                }
                let Some(spec) = generator_spec(xsect_type, 0.1) else {
                    self.error.note_error(
                        FilletErrorType::InvalidInput,
                        Some("SetFilletParameters: Invalid Fillet Surface Generator type."),
                    );
                    return Err(SolidError::blend(OP, BlendFailure::CrossSectionTypeUnknown));
                };
                let fsg = access.parameters_new_generator(k, spec)?;
                // Save it, so that we can delete it when filleting is finished.
                self.add_fillet_surface_generator(fsg);
                fsg
            };
            access.parameters_set_generator(fs, fsg)?;
        }

        // Give the ok to proceed with the filleting.
        self.initialized = true;
        Ok(())
    }

    // ---- DoSurfaceFilleting --------------------------------------------------------------

    /// `DoSurfaceFilleting`: builds the fillet geometry of every solver into a new
    /// fillet B-rep (one face per fillet surface, stitched), maps the fillet edges to
    /// it, inserts the intersection topology when asked and trims the original
    /// surfaces when asked, with the context's doing-Boolean flag set throughout. The
    /// error info is copied to `error_out`.
    ///
    /// # Errors
    ///
    /// Those of the geometry, topology, stitching and trimming calls upstream checks
    /// (`SER`); a solver whose geometry fails is skipped.
    pub fn do_surface_filleting<A>(
        &mut self,
        k: &mut Kernel,
        access: &mut A,
        error_out: Option<&mut ErrorInfo<O>>,
    ) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        let doing_boolean = k.context.doing_boolean();
        k.context.set_doing_boolean(true);
        let result = self.do_surface_filleting_body(k, access, error_out);
        k.context.set_doing_boolean(doing_boolean);
        result
    }

    fn do_surface_filleting_body<A>(
        &mut self,
        k: &mut Kernel,
        access: &mut A,
        error_out: Option<&mut ErrorInfo<O>>,
    ) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        // create output Fillet Brep to hold all the new Fillet Faces
        let fillet = access.new_brep(k)?;
        self.fillet = Some(fillet);

        // init FilletBrep for editing (SmTemporaryChangeValue)
        let editing = access.editing_enabled(fillet)?;
        access.set_editing_enabled(fillet, true)?;
        let result = self.surface_fillet_body(k, access, fillet, error_out);
        let restore = access.set_editing_enabled(fillet, editing);
        result.and(restore)
    }

    fn surface_fillet_body<A>(
        &mut self,
        k: &mut Kernel,
        access: &mut A,
        fillet: O,
        error_out: Option<&mut ErrorInfo<O>>,
    ) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        // for every FilletSolver create a FilletGeom
        let mut tol = 0.0_f64;
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            if ignored(access.calc_fillet_geom(k, solver, self))?.is_none() {
                continue;
            }
            tol = tol.max(access.solver_approx_tolerance(solver)?);
        }

        // SetTolerance(dTol) with its header defaults (void upstream)
        ignored(access.set_brep_tolerance(k, fillet, tol, true, true))?;

        // for every FilletSolver->FilletGeom->FilletSurface, make a Face in the fillet
        // B-rep
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            for geom in access.solver_geoms(solver)? {
                if !access.geom_has_surface(geom)? {
                    continue;
                }
                access.make_face_brep(k, geom, fillet, self)?;
            }
        }

        // For every Edge in the fillet B-rep - add attribute(m_pAttributeE)
        for edge in access.edges(fillet)? {
            ignored(access.add_attribute(edge, self.edge_attribute))?;
        }

        // stitch all topology in the fillet B-rep
        access.set_editing_enabled(fillet, true)?;
        let stitch = access.stitch_faces(k, fillet, tol, None, false)?;
        if let Some(error) = stitch.status {
            return Err(error);
        }

        // Set up a map between the fillet curves in the FilletGeoms and corresponding
        // fillet brep edges.
        self.set_fillet_brep_edge_map(k, access)?;

        if self.options.topology_insertion {
            let mut index = 0;
            while let Some(solver) = self.solvers.get(index).copied() {
                index += 1;
                for geom in access.solver_geoms(solver)? {
                    if !access.geom_has_surface(geom)? {
                        continue;
                    }
                    // Merge each rail into originating face and more. . .
                    access.insert_geom_topology(k, geom, self)?;
                }
            }
        }

        // done with fillet B-rep editing
        access.set_editing_enabled(fillet, false)?;

        if self.options.trimming {
            // Mark all common vertices and edges: the original object (in its own
            // context) first, then the fillet object (the executive's context).
            let mut mates = Vec::new();
            for vertex in access.vertices(fillet)? {
                if let Some(original) = self.intersector.brep_mate(Some(vertex)) {
                    mates.push((original, vertex));
                }
            }
            for edge in access.edges(fillet)? {
                if let Some(original) = self.intersector.brep_mate(Some(edge)) {
                    mates.push((original, edge));
                }
            }
            // There is no target B-rep: the original surfaces may come from several
            // B-reps, so the fillet B-rep stands for both and every original object's
            // context is resolved from the object.
            access.with_marks(k, fillet, fillet, &mates, |access, k, marks| {
                self.trim_surface_fillets(k, access, marks)
            })?;
        }

        if let Some(output) = error_out {
            output.assign(&self.error);
        }
        Ok(())
    }

    fn trim_surface_fillets<A>(
        &mut self,
        k: &mut Kernel,
        access: &mut A,
        marks: &[ContextMark],
    ) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        let mut kept = Vec::new();
        let mut deleted = Vec::new();
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            for geom in access.solver_geoms(solver)? {
                if !access.geom_has_surface(geom)? {
                    continue;
                }
                // find faces in the original B-reps replaced by the fillet faces
                access.trim_original_surfaces(k, geom, &mut kept, &mut deleted, marks, self)?;
            }
        }
        access.delete_faces(k, &mut self.intersector, &deleted, None)
    }

    // ---- SetFilletBrepEdgeMap -------------------------------------------------------------

    /// `SetFilletBrepEdgeMap`: for every fillet edge of every solver's fillet
    /// geometry (its rails, then its side edges with an original face) and of every
    /// corner (with an original face or edge), finds the fillet B-rep edge of the same
    /// shape (several for a set-back corner).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without fillet B-rep or for a null rail or side edge;
    /// those of `FindFilletBrepEdge` (a side edge's failure is noted first).
    pub fn set_fillet_brep_edge_map<A>(&mut self, k: &mut Kernel, access: &mut A) -> Result<()>
    where
        A: EdgeMapAccess<O> + ?Sized,
    {
        // get edges from FilletBrep (fillet edges already created)
        let fillet = self.fillet.ok_or_else(|| {
            null_defect(
                "the edge map is set without a fillet B-rep: it is set only after the surface \
                 filleting has built the fillet B-rep",
            )
        })?;
        let edges = access.mapping_edges(fillet)?;
        // the fillet B-rep does not change here, so each of its edges' middles is found once
        let mut middles = EdgeMiddles::default();

        // for every FilletEdgeSolver
        let mut index = 0;
        while let Some(solver) = self.solvers.get(index).copied() {
            index += 1;
            for geom in access.mapping_solver_geoms(solver)? {
                // (not upstream; #19502) a rail the stitch split, where another round's
                // rail meets it along part of it, is split there too, each piece mapping
                // to its own edge; every rail, the main ones and the pieces of one split
                // before (at a cliff, or where another blend's rail touches it, #23835)
                for rail in access.mapping_geom_rails(geom)?.into_iter().flatten() {
                    access.mapping_split_rail(k, geom, rail, &edges, &mut middles)?;
                }

                // set every rail's fillet B-rep edge
                for rail in access.mapping_geom_rails(geom)? {
                    let rail = rail.ok_or_else(|| null_defect(FILLET_EDGES_BUILT))?;
                    access.mapping_find(k, rail, &edges, &mut middles, false)?;
                }

                // set every non-rail fillet edge's fillet B-rep edge
                for eu in access.mapping_side_edgeuses(geom)? {
                    let fe = access
                        .mapping_edgeuse_edge(eu)?
                        .ok_or_else(|| null_defect(FILLET_EDGES_BUILT))?;
                    if access.mapping_original_face(fe)?.is_none() {
                        continue;
                    }
                    if let Err(error) = access.mapping_find(k, fe, &edges, &mut middles, false) {
                        if error.is_unported_or_cancelled() {
                            return Err(error);
                        }
                        self.note_fillet_edge(
                            FilletErrorType::EdgeProblem,
                            fe,
                            access.mapping_note(fe)?,
                            Some("Unable to map new Fillet Edge back to Edge in Target Brep"),
                        )?;
                        return Err(error);
                    }
                }
            }
        }

        // for every FilletCorner
        let mut index = 0;
        while let Some(corner) = self.corners.get(index).copied() {
            index += 1;
            // Setback corner might have split the edge
            let find_multiple_edges = access.mapping_setback(corner)? > EFF_ZERO;
            for fe in access.mapping_corner_edges(corner)?.into_iter().flatten() {
                if access.mapping_original_face(fe)?.is_some()
                    || access.mapping_original_edge(fe)?.is_some()
                {
                    access.mapping_find(k, fe, &edges, &mut middles, find_multiple_edges)?;
                }
            }
        }
        Ok(())
    }

    // ---- smooth edge sequences ------------------------------------------------------------

    /// `ProcessSmoothEdgeSequences`: collects the sequences of smoothly meeting
    /// filleted edges one at a time and combines each into a single curve, until at
    /// most one solver is left.
    ///
    /// # Errors
    ///
    /// Those of [`FilletExecutive::collect_tangent_edge_sequence_narrow`] and
    /// [`FilletExecutive::create_smooth_edge_sequence`].
    pub fn process_smooth_edge_sequences<A>(&mut self, k: &mut Kernel, access: &mut A) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        self.process_smooth_edge_sequences_narrow(k, access)
    }

    /// Narrow-trait entry point for `ProcessSmoothEdgeSequences` over
    /// [`SmoothSequenceAccess`].
    ///
    /// # Errors
    ///
    /// Those of [`FilletExecutive::collect_tangent_edge_sequence_narrow`] and
    /// [`FilletExecutive::create_smooth_edge_sequence`].
    pub fn process_smooth_edge_sequences_narrow<A>(
        &mut self,
        k: &mut Kernel,
        access: &mut A,
    ) -> Result<()>
    where
        A: SmoothSequenceAccess<O> + ?Sized,
    {
        // Copy the FilletSolver pointers into a separate array.
        let mut solvers: Vec<Option<O>> = self.solvers.iter().copied().map(Some).collect();
        let mut state = SmoothSolverIndex::new(&solvers, &self.law_sequence_edges, access)?;
        let mut sequence = Vec::new();

        // Each pass removes at least one solver from the list.
        while state.live_count > 1 {
            self.collect_tangent_edge_sequence_indexed(
                k,
                access,
                &mut solvers,
                &mut state,
                &mut sequence,
            )?;
            self.create_smooth_edge_sequence(k, access, &sequence)?;
        }
        Ok(())
    }

    /// `CollectTangentEdgeSequence`: puts one sequence of smoothly meeting fillet
    /// solvers into `sequence`, in order, and removes it (and the solvers found not to
    /// be in a sequence) from `solvers`, which is then compressed. A sequence starts
    /// at the first edge of a law sequence containing one of the solvers' edges, else
    /// it is traversed backwards from the first remaining solver; then it is traversed
    /// forwards through the corners' tangent solvers.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a null list entry, a solver without corner, or no
    /// solver for the law sequence's first edge; [`SolidError::InvalidInput`] when a
    /// tangent chain is longer than the solver list (a defensive bound: adapters
    /// pairing tangent solvers asymmetrically); those of the adapter calls.
    pub fn collect_tangent_edge_sequence<A>(
        &self,
        access: &A,
        solvers: &mut Vec<Option<O>>,
        sequence: &mut Vec<O>,
    ) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        let k = Kernel::default();
        self.collect_tangent_edge_sequence_narrow(&k, access, solvers, sequence)
    }

    /// Narrow-trait entry point for [`FilletExecutive::collect_tangent_edge_sequence`]
    /// using caller kernel `k` and [`SmoothSequenceAccess`].
    ///
    /// # Errors
    ///
    /// Those of [`FilletExecutive::collect_tangent_edge_sequence`].
    pub fn collect_tangent_edge_sequence_narrow<A>(
        &self,
        k: &Kernel,
        access: &A,
        solvers: &mut Vec<Option<O>>,
        sequence: &mut Vec<O>,
    ) -> Result<()>
    where
        A: SmoothSequenceAccess<O> + ?Sized,
    {
        if solvers.len() < 2 {
            sequence.clear();
            return Ok(());
        }
        let mut state = SmoothSolverIndex::new(solvers, &self.law_sequence_edges, access)?;
        self.collect_tangent_edge_sequence_indexed(k, access, solvers, &mut state, sequence)?;
        // CompressZeros
        solvers.retain(Option::is_some);
        Ok(())
    }

    fn collect_tangent_edge_sequence_indexed<A>(
        &self,
        k: &Kernel,
        access: &A,
        solvers: &mut [Option<O>],
        state: &mut SmoothSolverIndex<O>,
        sequence: &mut Vec<O>,
    ) -> Result<()>
    where
        A: SmoothSequenceAccess<O> + ?Sized,
    {
        sequence.clear();

        // Check whether these FilletSolvers are in a Law sequence.
        let start_edge = state.active_start_edge(&self.law_sequence_edges);

        // Each tangent walk visits each solver at most once before it closes or ends.
        let bound = state.live_count + 1;
        let mut idx = state.first_live; // `lIdx`: FindElement leaves it unchanged on a miss
        let mut ii = state.first_live;
        while ii < solvers.len() {
            let Some(mut fs) = solvers.get(ii).copied().flatten() else {
                ii += 1;
                continue;
            };
            state.clear_slot(solvers, ii);
            ii += 1;

            // Traverse backwards, unless the start edge is given.
            if start_edge.is_none() {
                let corner0 = access
                    .smooth_solver_corner(self, fs, 0)?
                    .ok_or_else(|| null_defect(CORNERS_BUILT))?;

                let mut curr_fs = fs;
                let mut prev_fs = access.smooth_corner_tangent_solver(k, self, corner0, fs)?;

                if prev_fs == Some(curr_fs) {
                    continue; // Single closed loop.
                }

                // If there is one, put the current FS into the list.
                let back_start = sequence.len();
                if prev_fs.is_some() {
                    sequence.push(fs);
                }

                let mut curr_corner = corner0;
                let mut steps = 0;
                while let Some(prev) = prev_fs.filter(|&p| p != fs) {
                    steps += 1;
                    if steps > bound {
                        return Err(invalid("tangent solver chain longer than the solver list"));
                    }
                    // Add it to the list, and remove it from the main list.
                    sequence.push(prev);
                    if let Some(found) = state.find_live(solvers, &prev) {
                        idx = found;
                    }
                    state.clear_slot(solvers, idx);

                    let prev_corner = access
                        .smooth_solver_other_corner(self, prev, curr_corner)?
                        .ok_or_else(|| null_defect(CORNERS_BUILT))?;
                    curr_fs = prev;
                    prev_fs = access.smooth_corner_tangent_solver(k, self, prev_corner, curr_fs)?;
                    curr_corner = prev_corner;
                }
                if let Some(tail) = sequence.get_mut(back_start..) {
                    tail.reverse();
                }
            }

            // Traverse forwards.
            if let Some(edge) = start_edge {
                // fork 873c7c9 (SolidCraft change): GetFilletSolverOfEdge returns NULL
                // when GetEdgeuses fails
                fs = self
                    .fillet_solver_of_edge_with(edge, |e| match access.smooth_edge_edgeuses(e) {
                        Err(err) if !err.is_unported_or_cancelled() => Ok(Vec::new()),
                        r => r,
                    })?
                    .ok_or_else(|| {
                        null_defect(
                            "a law sequence's first edge has no solver: every edge of a law \
                             sequence is a filleted edge, which has a solver",
                        )
                    })?;
            }

            let corner0 = access.smooth_solver_corner(self, fs, 0)?;
            let corner1 = access
                .smooth_solver_corner(self, fs, 1)?
                .ok_or_else(|| null_defect(CORNERS_BUILT))?;

            if Some(corner1) == corner0 {
                continue; // Single closed loop.
            }

            let curr_fs = fs;
            let mut next_fs = access.smooth_corner_tangent_solver(k, self, corner1, fs)?;
            if next_fs.is_some() && sequence.is_empty() {
                sequence.push(fs);
            }

            if next_fs == Some(curr_fs) {
                continue;
            }

            if next_fs.is_some_and(|next| sequence.contains(&next)) {
                break; // Already got this one: must be a closed loop.
            }

            let mut curr_corner = corner1;
            let mut steps = 0;
            while let Some(next) = next_fs.filter(|&n| n != fs) {
                steps += 1;
                if steps > bound {
                    return Err(invalid("tangent solver chain longer than the solver list"));
                }
                // Add it to the list, and remove it from the main list.
                sequence.push(next);
                if let Some(found) = state.find_live(solvers, &next) {
                    idx = found;
                }
                state.clear_slot(solvers, idx);

                let next_corner = access
                    .smooth_solver_other_corner(self, next, curr_corner)?
                    .ok_or_else(|| null_defect(CORNERS_BUILT))?;
                let curr_fs = next;
                next_fs = access.smooth_corner_tangent_solver(k, self, next_corner, curr_fs)?;
                curr_corner = next_corner;
            }

            // If we have a sequence, we're done.
            if sequence.len() > 1 {
                break;
            }
        }

        state.first_live = ii;
        Ok(())
    }
}

struct SmoothSolverIndex<O: Ord> {
    solver_pos: std::collections::BTreeMap<O, Vec<usize>>,
    live_count: usize,
    first_live: usize,
    law_lists_by_slot: Vec<Vec<usize>>,
    law_live_count: Vec<usize>,
    active_laws: std::collections::BTreeSet<usize>,
}

impl<O: ClassObject + SolutionObject + Ord> SmoothSolverIndex<O> {
    fn new<A>(solvers: &[Option<O>], law_sequence_edges: &[Vec<O>], access: &A) -> Result<Self>
    where
        A: SmoothSequenceAccess<O> + ?Sized,
    {
        let mut solver_pos: std::collections::BTreeMap<O, Vec<usize>> =
            std::collections::BTreeMap::new();
        let mut live_count = 0usize;
        for (pos, slot) in solvers.iter().enumerate().rev() {
            if let Some(fs) = *slot {
                solver_pos.entry(fs).or_default().push(pos);
                live_count += 1;
            }
        }

        let mut law_lists_by_slot = Vec::new();
        let mut law_live_count = Vec::new();
        let mut active_laws = std::collections::BTreeSet::new();
        if !law_sequence_edges.is_empty() {
            let mut edge_to_laws: std::collections::BTreeMap<O, Vec<usize>> =
                std::collections::BTreeMap::new();
            for (li, list) in law_sequence_edges.iter().enumerate() {
                for &edge in list {
                    let entry = edge_to_laws.entry(edge).or_default();
                    if entry.last().copied() != Some(li) {
                        entry.push(li);
                    }
                }
            }
            law_lists_by_slot = vec![Vec::new(); solvers.len()];
            law_live_count = vec![0usize; law_sequence_edges.len()];
            for (pos, slot) in solvers.iter().enumerate() {
                let fs = (*slot).ok_or_else(|| {
                    null_defect(
                        "a solver slot to walk is empty: the pass starts from the executive's \
                         live solvers and compresses the list after each walk",
                    )
                })?;
                let this_edge = access.smooth_solver_edge(fs)?;
                if let Some(laws) = edge_to_laws.get(&this_edge) {
                    if let Some(dst) = law_lists_by_slot.get_mut(pos) {
                        dst.clone_from(laws);
                    }
                    for &li in laws {
                        if let Some(c) = law_live_count.get_mut(li) {
                            *c += 1;
                            if *c == 1 {
                                active_laws.insert(li);
                            }
                        }
                    }
                }
            }
        }

        Ok(Self {
            solver_pos,
            live_count,
            first_live: 0,
            law_lists_by_slot,
            law_live_count,
            active_laws,
        })
    }

    fn find_live(&mut self, solvers: &[Option<O>], target: &O) -> Option<usize> {
        let positions = self.solver_pos.get_mut(target)?;
        while let Some(pos) = positions.pop() {
            if solvers.get(pos).copied().flatten().is_some() {
                return Some(pos);
            }
        }
        None
    }

    fn clear_slot(&mut self, solvers: &mut [Option<O>], idx: usize) {
        if solvers.get_mut(idx).and_then(Option::take).is_none() {
            return;
        }
        self.live_count = self.live_count.saturating_sub(1);
        if let Some(laws) = self.law_lists_by_slot.get(idx) {
            for &li in laws {
                if let Some(c) = self.law_live_count.get_mut(li) {
                    *c = c.saturating_sub(1);
                    if *c == 0 {
                        self.active_laws.remove(&li);
                    }
                }
            }
        }
    }

    fn active_start_edge(&self, law_sequence_edges: &[Vec<O>]) -> Option<O> {
        let &li = self.active_laws.first()?;
        law_sequence_edges.get(li)?.first().copied()
    }
}

// ---- SurfaceSurfaceFillet -----------------------------------------------------------------

/// The options of `SurfaceSurfaceFillet` after the two surfaces, radii and tolerance.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceFilletOptions {
    /// `lXSectType`: 0 linear, 1 approximated circular, 2 exact circular (default 2).
    pub xsect_type: u32,
    /// `dXSectAccuracy`: relative accuracy of the approximated circle (default 0.1).
    pub xsect_accuracy: f64,
    /// `eFilTrimType` (default `SM_BT_MAXIMAL`).
    pub trim_type: BoundaryTrimmingType,
    /// `lBaseTrimType`: 0 none, 1 normal, 2 reverse trim (default 0).
    pub base_trim_type: u32,
    /// `bMirror` (default `FALSE`).
    pub mirror: bool,
    /// `bComplement` (default `FALSE`).
    pub complement: bool,
}

impl Default for SurfaceFilletOptions {
    /// The header defaults.
    fn default() -> Self {
        Self {
            xsect_type: 2,
            xsect_accuracy: 0.1,
            trim_type: BoundaryTrimmingType::Maximal,
            base_trim_type: 0,
            mirror: false,
            complement: false,
        }
    }
}

/// Entry `i` of an intersection's UV curve list (`SM_ERR_NULL_POINTER` for a null
/// curve, which upstream dereferences).
fn uv(list: &[Option<Curve>], i: usize) -> Result<&Curve> {
    list.get(i).and_then(Option::as_ref).ok_or_else(|| {
        null_defect(
            "the offset surfaces' intersection has no UV curve at an index it lists: the \
                 intersection fills every curve slot it returns",
        )
    })
}

/// `SmFilletExecutive::SurfaceSurfaceFillet`: fillets two surfaces with signed radii
/// (the fillet centre lies on the intersection of the two offset surfaces). Each
/// intersection curve of the offsets seeds one surface/surface fillet solver, rolled
/// from near its middle; the fillet surfaces are built into a new B-rep by a new
/// executive. `None` when the offsets do not intersect.
///
/// # Errors
///
/// `SM_ERR` when the intersection curves intersect each other (self-intersecting
/// fillets are not handled); `SM_ERR_NULL_POINTER` for a null UV curve; those of the
/// offset construction, the intersections, the evaluations, the solver set-up and
/// [`FilletExecutive::do_surface_filleting`].
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
pub fn surface_surface_fillet<O, A>(
    k: &mut Kernel,
    access: &mut A,
    sur1: &Surface,
    sur2: &Surface,
    fillet_radius1: f64,
    fillet_radius2: f64,
    tolerance: f64,
    options: &SurfaceFilletOptions,
) -> Result<Option<O>>
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    // Create temporary offset surfaces
    let off1 = Surface::from(OffsetSurface::new(
        k,
        fillet_radius1,
        sur1.clone(),
        false,
        SS_UNKNOWN,
    )?);
    let off2 = Surface::from(OffsetSurface::new(
        k,
        fillet_radius2,
        sur2.clone(),
        false,
        SS_UNKNOWN,
    )?);

    // Intersect the offset surfaces. We will use only the two uv curves.
    let use_surface_edges = [true, true];
    let tol = (fillet_radius1.abs() + fillet_radius2.abs()) / 1000.0;
    let sect = off1.global_surface_intersect(
        k,
        &off1.natural_uv_domain_with_nurb(k)?,
        &off2,
        &off2.natural_uv_domain_with_nurb(k)?,
        use_surface_edges,
        Some(tol),
        None,
    )?;
    let uv_curves1 = sect.surface1_uv_curves;
    let uv_curves2 = sect.surface2_uv_curves;

    // no work - no intersection
    if uv_curves1.is_empty() {
        return Ok(None);
    }

    // When more than one intersection curve was found, check for self-intersections:
    // we don't do those.
    if uv_curves1.len() > 1 {
        for ii in 0..uv_curves1.len() {
            let uv_curve1 = uv(&uv_curves1, ii)?;
            let ivl1 = uv_curve1.natural_interval();
            for jjj in ii + 1..uv_curves1.len() {
                let uv_curve2 = uv(&uv_curves1, jjj)?;
                let ivl2 = uv_curve2.natural_interval();
                let solutions = uv_curve1.global_curve_intersect(
                    k,
                    &ivl1,
                    uv_curve2,
                    &ivl2,
                    tol,
                    &CurveIntersectOptions::<O>::default(),
                )?;
                // Self-intersecting fillets are not yet handled
                if !solutions.is_empty() {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::FilletCrossesItself {
                            first: ii,
                            second: jjj,
                        },
                    ));
                }
            }
        }
    }

    // Got the offset intersection. Create the fillet executive object (and its scope for
    // the memo of equal area thumbweights, its m_sGnScope: b8ec238, smlib#109).
    let _gn_scope = OperationScope::new(k);
    let mut exec = FilletExecutive::new(None, access.new_executive_objects(k)?);

    // The fillet surface generator for the cross section (on the stack upstream):
    // 0: linear, 1: approximated circular, 2: exact (rational) circular. All of the
    // user options apply only to the circular one.
    let generator = if options.xsect_type == 0 {
        access.new_surface_generator(k, FilletSurfaceGenerator::Linear)?
    } else {
        access.new_surface_generator(
            k,
            FilletSurfaceGenerator::circular(
                options.xsect_type == 1,
                options.xsect_accuracy,
                options.mirror,
                options.complement,
            ),
        )?
    };

    // Info for trimming the base surfaces:
    let reverse_trim = options.base_trim_type == 2;

    // Each curve produced during intersection may produce a separate fillet surface.
    for kk in 0..uv_curves1.len() {
        // The UV parameters near the mid points of the intersection curves seed the
        // surface/surface fillet solver.
        let uv_curve1 = uv(&uv_curves1, kk)?;
        let ivl1 = uv_curve1.natural_interval();
        let uv_curve2 = uv(&uv_curves2, kk)?;
        let ivl2 = uv_curve2.natural_interval();

        let pnt1 = uv_curve1.evaluate_point(k, ivl1.evaluate(0.4567))?;
        let pnt2 = uv_curve2.evaluate_point(k, ivl2.evaluate(0.4567))?;
        let guess1 = Vec2::new(pnt1.x, pnt1.y);
        let guess2 = Vec2::new(pnt2.x, pnt2.y);

        // Create the fillet solver for filleting two surfaces.
        let orient1 = fillet_radius1 >= 0.0;
        let orient2 = fillet_radius2 >= 0.0;

        // A couple of default tolerances.
        let ang_tol = deg_to_rad(30.0);
        let tan_tol = deg_to_rad(1.0);

        let fs = access.new_fillet_solver(
            k,
            &SolverSpec::SurfaceSurface {
                tolerance,
                ang_tol,
                tan_tol,
                radii: [fillet_radius1.abs(), fillet_radius2.abs()],
                surfaces: [sur1, sur2],
                orientations: [orient1, orient2],
                guesses: [guess1, guess2],
                trim_type: options.trim_type,
                reverse_trim,
            },
        )?;

        // Attach the fillet surface generator to the fillet solver
        access.set_surface_generator(fs, generator)?;

        // Load the fillet solver into the fillet executive
        exec.load_fillet_solver(k, access, fs)?;
    }

    // The following allows us to turn off trimming of the original fillet geometry.
    if options.base_trim_type == 0 {
        exec.options.trimming = false; // SetDoTrimming(FALSE)
    }

    exec.do_surface_filleting(k, access, None)?;

    // Get the resulting Brep that contains the fillet surfaces.
    Ok(exec.fillet)
}

// ---- SmTemporaryRadiusChange --------------------------------------------------------------

/// `SmTemporaryRadiusChange`: while it lives, a variable-radius solver's linear or
/// B-spline law is constant at its value at the end where the side edge meets the
/// filleted edge, so that intersecting the rail with the side edge sees the end
/// radius. [`TemporaryRadiusChange::revert`] puts the law back.
#[derive(Debug, Clone)]
pub struct TemporaryRadiusChange<O> {
    /// `m_pSavedBSp`: the B-spline law's curve, while a constant one is swapped in.
    saved_bsp: Option<BSplineCurve>,
    /// `m_dStartRad`: the linear law's start radius, while it is constant.
    start_rad: f64,
    /// `m_dEndRad`: the linear law's end radius, while it is constant.
    end_rad: f64,
    /// `m_pSideEU`: the edge use of the other filleted edge.
    side_eu: O,
    /// `m_pFS`: this fillet solver.
    fs: O,
    /// `m_lRailIdx`.
    rail_idx: usize,
}

impl<O: ClassObject + SolutionObject + Ord> TemporaryRadiusChange<O> {
    /// The constructor: records the solver, rail and side edge use and runs
    /// [`TemporaryRadiusChange::set_up`], reporting its failure (upstream ignores it).
    ///
    /// # Errors
    ///
    /// Unported dependencies or preparation requests from the setup.
    pub fn new<A>(access: &mut A, fs: O, rail_index: usize, side_eu: O) -> Result<Self>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        let mut change = Self {
            saved_bsp: None,
            start_rad: 0.0,
            end_rad: 0.0,
            side_eu,
            fs,
            rail_idx: rail_index,
        };
        // fork 873c7c9 SERs inside SetUp (its constructor still cannot report; here the
        // status reaches the caller, WR-661)
        change.set_up(access)?;
        Ok(change)
    }

    /// `SetUp`: for a variable-radius solver whose offset radii can change and whose
    /// law is linear or B-spline, finds the end of the edge the side edge meets (the
    /// start for a closed edge; flipped for a reversed law) and, when the law's edge
    /// map ends there, makes the law constant at its radius there.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a missing edge use or owning edge; those of the law
    /// evaluation (`SmFilletLaw::Evaluate`) and the constant law curve.
    pub fn set_up<A>(&mut self, access: &mut A) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        // Indicate no change, to start.
        self.saved_bsp = None;
        self.start_rad = -1.0;
        self.end_rad = -1.0;

        let Some(vrfs) = access.variable_radius_solver(self.fs)? else {
            return Ok(());
        };
        if !vrfs.offset_radii_can_change()? {
            return Ok(());
        }
        let law = vrfs.fillet_law();

        // Do SmBSplineFilletLaw and SmLinearFilletLaw.
        let is_bspline = matches!(law.kind, FilletLawKind::BSpline { .. });
        if !is_bspline && !matches!(law.kind, FilletLawKind::Linear { .. }) {
            return Ok(());
        }
        let law_orientation = vrfs.fillet_law_orientation();
        let edge_map = law.edge_map;
        let edge_ivl = vrfs.fillet_law_interval();

        // Find which end (an SmBoolean that may stay UNSURE).
        let mut at_start = crate::topology::brep_data::UNSURE;
        let eu = access
            .solver_edgeuse(self.fs, self.rail_idx)?
            .ok_or_else(|| null_defect(RAIL_EDGES))?;
        let e = access
            .edgeuse_edge(eu)?
            .ok_or_else(|| null_defect(RAIL_EDGES))?;
        let (edge_v1, edge_v2) = access.edge_vertices(e)?;

        let side_edge = access
            .edgeuse_edge(self.side_eu)?
            .ok_or_else(|| null_defect(RAIL_EDGES))?;
        let (side_v1, side_v2) = access.edge_vertices(side_edge)?;

        if edge_v1 == edge_v2 {
            // Shouldn't matter: the fillet is closed.
            at_start = 1;
        } else {
            // non-closed edge
            if edge_v1 == side_v1 || edge_v1 == side_v2 {
                at_start = 1;
            }
            if edge_v2 == side_v1 || edge_v2 == side_v2 {
                at_start = 0;
            }
        }

        if law_orientation {
            at_start = i32::from(at_start == 0);
        }

        // Don't do anything if this is an interior location.  [B570]
        let law_t = if at_start != 0 {
            edge_map.min()
        } else {
            edge_map.max()
        };
        let unit_ivl = Extent1d::from_min_max(0.0, 1.0);
        if !unit_ivl.is_value_on_boundary(law_t, EFF_ZERO).0 {
            return Ok(());
        }

        // Don't do anything if this has no range
        if edge_ivl.length() <= 0.0 {
            return Ok(());
        }

        let edge_t = if at_start != 0 {
            edge_ivl.min()
        } else {
            edge_ivl.max()
        };

        // Evaluate the radius at the proper end (no reversal: already checked).
        let vrfs = access.variable_radius_solver_mut(self.fs)?.ok_or_else(|| {
            null_defect(
                "a variable-radius solver has no variable-radius form: the solver \
                     answered as one at the start of the set-up and nothing changes it",
            )
        })?;
        let values = law_evaluate(&mut vrfs.law, edge_t, &edge_ivl, false)?;
        let [end_rad, _, _] = values;

        if is_bspline {
            // Create a law curve that's constant at that value, on [0, 1].
            let mut const_bsp = BSplineCurve::create_line_segment(
                3,
                Point3::new(end_rad, 1.0, 0.0),
                Point3::new(end_rad, 2.0, 0.0),
            )?;
            // (status ignored upstream; fork 873c7c9 passes it on, SER, as does this)
            const_bsp.edit_parameterization(&unit_ivl)?;

            if let FilletLawKind::BSpline {
                law_curve,
                extended_law,
            } = &mut vrfs.law.kind
            {
                // Swap the new radius function info in; drop the old extension.
                self.saved_bsp = Some(core::mem::replace(law_curve, const_bsp));
                *extended_law = None;
            }
        } else if let FilletLawKind::Linear {
            start_radius,
            end_radius,
        } = &mut vrfs.law.kind
        {
            self.start_rad = *start_radius;
            self.end_rad = *end_radius;
            *start_radius = end_rad;
            *end_radius = end_rad;
        }
        Ok(())
    }

    /// The destructor (`Revert`): swaps the saved B-spline law curve back in (and
    /// drops the constant one and any extended law), or restores the linear law's
    /// radii when both were recorded (`> -SM_EFF_ZERO`); otherwise nothing changed.
    ///
    /// # Errors
    ///
    /// Those of the adapter's solver lookup.
    pub fn revert<A>(mut self, access: &mut A) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        self.revert_change(access)
    }

    fn revert_change<A>(&mut self, access: &mut A) -> Result<()>
    where
        A: ExecutiveAccess<O> + ?Sized,
    {
        let Some(vrfs) = access.variable_radius_solver_mut(self.fs)? else {
            return Ok(());
        };
        if let Some(saved) = self.saved_bsp.take() {
            let FilletLawKind::BSpline {
                law_curve,
                extended_law,
            } = &mut vrfs.law.kind
            else {
                return Ok(());
            };
            *law_curve = saved;
            *extended_law = None;
        } else if self.start_rad > -EFF_ZERO && self.end_rad > -EFF_ZERO {
            // 0.0 is ok...
            let FilletLawKind::Linear {
                start_radius,
                end_radius,
            } = &mut vrfs.law.kind
            else {
                return Ok(());
            };
            *start_radius = self.start_rad;
            *end_radius = self.end_rad;
        }
        Ok(())
    }
}

/// Runs `body` while a [`TemporaryRadiusChange`] of `fs` is in place, reverting it
/// afterwards, also when `body` fails (the C++ scope's destructor).
///
/// # Errors
///
/// Those of the change's construction and of `body`; a failed revert is reported only
/// when `body` succeeded.
pub fn with_temporary_radius_change<O, A, T>(
    access: &mut A,
    fs: O,
    rail_index: usize,
    side_eu: O,
    body: impl FnOnce(&mut A) -> Result<T>,
) -> Result<T>
where
    O: ClassObject + SolutionObject + Ord,
    A: ExecutiveAccess<O> + ?Sized,
{
    let change = TemporaryRadiusChange::new(access, fs, rail_index, side_eu)?;
    let result = body(access);
    let reverted = change.revert(access);
    match result {
        Ok(value) => reverted.map(|()| value),
        Err(error) => Err(error),
    }
}

/// Borrow-free `SmTemporaryRadiusChange` state for concrete target [`Brep`](crate::topology::Brep)
/// callers (`blend::fillet_geom::p2::calc_rail_int_edgeuse_impl`).
#[derive(Debug, Clone)]
pub struct DirectTemporaryRadiusChange {
    saved_bsp: Option<BSplineCurve>,
    start_rad: f64,
    end_rad: f64,
}

impl Default for DirectTemporaryRadiusChange {
    fn default() -> Self {
        Self {
            saved_bsp: None,
            start_rad: -1.0,
            end_rad: -1.0,
        }
    }
}

impl DirectTemporaryRadiusChange {
    /// Construct and run `SmTemporaryRadiusChange::SetUp` (ignoring ordinary statuses
    /// just like the C++ constructor).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from `set_up`.
    pub fn new(
        vrfs: Option<&mut crate::blend::fillet_standard_solver::p1::VariableRadiusFs>,
        target: &crate::topology::Brep,
        rail_index: usize,
        side_eu: crate::topology::EdgeuseId,
    ) -> Result<Self> {
        let mut change = Self::default();
        if let Some(vrfs) = vrfs {
            ignored(change.set_up(vrfs, target, rail_index, side_eu))?;
        }
        Ok(change)
    }

    fn set_up(
        &mut self,
        vrfs: &mut crate::blend::fillet_standard_solver::p1::VariableRadiusFs,
        target: &crate::topology::Brep,
        rail_index: usize,
        side_eu: crate::topology::EdgeuseId,
    ) -> Result<()> {
        use crate::topology::{edge, edgeuse};

        self.saved_bsp = None;
        self.start_rad = -1.0;
        self.end_rad = -1.0;

        if !vrfs.offset_radii_can_change()? {
            return Ok(());
        }
        let law = vrfs.fillet_law();
        let is_bspline = matches!(law.kind, FilletLawKind::BSpline { .. });
        if !is_bspline && !matches!(law.kind, FilletLawKind::Linear { .. }) {
            return Ok(());
        }
        let law_orientation = vrfs.fillet_law_orientation();
        let edge_map = law.edge_map;
        let edge_ivl = vrfs.fillet_law_interval();

        let mut at_start = crate::topology::brep_data::UNSURE;
        let eu = vrfs
            .curve_based
            .solver
            .edgeuse(rail_index)?
            .ok_or_else(|| null_defect(RAIL_EDGES))?;
        let e = edgeuse::p1::edge(target, eu)?.ok_or_else(|| null_defect(RAIL_EDGES))?;
        let edge_v1 = edge::start_vertex(target, e)?;
        let edge_v2 = match edge_v1 {
            Some(v1) => edge::other_vertex(target, e, Some(v1))?,
            None => None,
        };

        let side_edge =
            edgeuse::p1::edge(target, side_eu)?.ok_or_else(|| null_defect(RAIL_EDGES))?;
        let side_v1 = edge::start_vertex(target, side_edge)?;
        let side_v2 = match side_v1 {
            Some(v1) => edge::other_vertex(target, side_edge, Some(v1))?,
            None => None,
        };

        if edge_v1 == edge_v2 {
            at_start = 1;
        } else {
            if edge_v1 == side_v1 || edge_v1 == side_v2 {
                at_start = 1;
            }
            if edge_v2 == side_v1 || edge_v2 == side_v2 {
                at_start = 0;
            }
        }

        if law_orientation {
            at_start = i32::from(at_start == 0);
        }

        let law_t = if at_start != 0 {
            edge_map.min()
        } else {
            edge_map.max()
        };
        let unit_ivl = Extent1d::from_min_max(0.0, 1.0);
        if !unit_ivl.is_value_on_boundary(law_t, EFF_ZERO).0 {
            return Ok(());
        }

        if edge_ivl.length() <= 0.0 {
            return Ok(());
        }

        let edge_t = if at_start != 0 {
            edge_ivl.min()
        } else {
            edge_ivl.max()
        };

        let values = law_evaluate(&mut vrfs.law, edge_t, &edge_ivl, false)?;
        let [end_rad, _, _] = values;

        if is_bspline {
            let mut const_bsp = BSplineCurve::create_line_segment(
                3,
                Point3::new(end_rad, 1.0, 0.0),
                Point3::new(end_rad, 2.0, 0.0),
            )?;
            ignored(const_bsp.edit_parameterization(&unit_ivl))?;

            if let FilletLawKind::BSpline {
                law_curve,
                extended_law,
            } = &mut vrfs.law.kind
            {
                self.saved_bsp = Some(core::mem::replace(law_curve, const_bsp));
                *extended_law = None;
            }
        } else if let FilletLawKind::Linear {
            start_radius,
            end_radius,
        } = &mut vrfs.law.kind
        {
            self.start_rad = *start_radius;
            self.end_rad = *end_radius;
            *start_radius = end_rad;
            *end_radius = end_rad;
        }
        Ok(())
    }

    /// Restore the law curve or linear radii (`SmTemporaryRadiusChange::Revert`).
    pub fn revert(
        mut self,
        vrfs: Option<&mut crate::blend::fillet_standard_solver::p1::VariableRadiusFs>,
    ) {
        let Some(vrfs) = vrfs else {
            return;
        };
        if let Some(saved) = self.saved_bsp.take() {
            if let FilletLawKind::BSpline {
                law_curve,
                extended_law,
            } = &mut vrfs.law.kind
            {
                *law_curve = saved;
                *extended_law = None;
            }
        } else if self.start_rad > -EFF_ZERO && self.end_rad > -EFF_ZERO {
            if let FilletLawKind::Linear {
                start_radius,
                end_radius,
            } = &mut vrfs.law.kind
            {
                *start_radius = self.start_rad;
                *end_radius = self.end_rad;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chamfer made finer than upstream's is counted, and made as upstream only where asked and
    /// where the check (limit 5e-4 on a B-rep of 5e-7) takes that tolerance.
    #[test]
    fn a_chamfer_goes_back_to_the_stored_fit_only_inside_the_check() {
        let brep = 5e-7;
        let counted = chamfers_made_finer();
        assert_eq!(chamfer_fit_in_check(4e-4, 4e-6, 1.0, brep), 4e-6);
        assert_eq!(chamfers_made_finer(), counted + 1);
        // past the limit, by itself or in the looser try, or no finer: never the stored one
        assert_eq!(chamfer_fit_in_check(6e-4, 4e-6, 1.0, brep), 4e-6);
        assert_eq!(chamfer_fit_in_check(4e-4, 4e-6, 4.0, brep), 4e-6);
        assert_eq!(chamfer_fit_in_check(4e-4, 4e-4, 1.0, brep), 4e-4);
        assert_eq!(chamfers_made_finer(), counted + 1);
        with_chamfers_as_stored(|| {
            assert_eq!(chamfer_fit_in_check(4e-4, 4e-6, 1.0, brep), 4e-4);
            assert_eq!(chamfer_fit_in_check(6e-4, 4e-6, 1.0, brep), 4e-6);
            assert_eq!(chamfer_fit_in_check(4e-4, 4e-6, 4.0, brep), 4e-6);
        });
        assert_eq!(chamfer_fit_in_check(4e-4, 4e-6, 1.0, brep), 4e-6);
    }

    /// A blend's tolerance is held inside the check's limit (5e-5 on a B-rep of 5e-8) only where
    /// asked and only where it would pass it; else it is what it was, and one past it is counted.
    #[test]
    fn a_tolerance_the_check_refuses_is_counted_and_held_only_where_asked() {
        let brep = 5e-8;
        let counted = tolerances_past_check();
        // an edge known to 1e-5: 4e-5 passes, the looser try's 1.6e-4 does not
        assert_eq!(tolerance_in_check(4e-5, 1.0, brep), 4e-5);
        assert_eq!(tolerances_past_check(), counted);
        assert_eq!(tolerance_in_check(4e-5, 4.0, brep), 4e-5 * 4.0);
        assert_eq!(tolerances_past_check(), counted + 1);
        with_tolerances_in_check(|| {
            assert_eq!(tolerance_in_check(4e-5, 1.0, brep), 4e-5);
            assert_eq!(
                tolerance_in_check(4.0 * 2.2e-5, 1.0, brep),
                0.5 * (1000.0 * brep)
            );
            // never finer than the edge is known, and not where that is past the limit itself
            assert_eq!(tolerance_in_check(4.0 * 3e-5, 1.0, brep), 4.0 * 3e-5 / 4.0);
            assert_eq!(tolerance_in_check(4.0 * 6e-5, 1.0, brep), 4.0 * 6e-5);
        });
        assert_eq!(tolerances_past_check(), counted + 1);
        // outside it as before
        assert_eq!(tolerance_in_check(4.0 * 2.2e-5, 1.0, brep), 4.0 * 2.2e-5);
        // it stops a session only where that is asked, and only where it could be held
        let stops = |ask: bool, fit: f64| {
            let (made, stopped) = stopping_past_check(ask, || stop_past_check(fit, 1.0, brep));
            assert_eq!(made.is_err(), stopped);
            stopped
        };
        assert!(stops(true, 4.0 * 2.2e-5));
        assert!(!stops(false, 4.0 * 2.2e-5));
        assert!(!stops(true, 4e-5) && !stops(true, 1.0));
        assert!(stop_past_check(4.0 * 2.2e-5, 1.0, brep).is_ok());
    }

    /// #13790: `SetFilletParameters` refuses a G^n section of an order outside 2 to 4 with
    /// a typed blend failure that keeps the `SM_ERR_INVALID_INPUT` status of the bare
    /// `Upstream` it replaced.
    #[test]
    fn an_invalid_gn_order_is_a_named_invalid_input() {
        let mut k = Kernel::default();
        let mut body =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0)
                .unwrap();
        let edge = crate::topology::brep::p1::edges(&body, None).unwrap()[0];
        let mut session =
            crate::blend::fillet_executive::session::FilletSession::new(&mut k, &mut body).unwrap();
        let error = session
            .prepare_constant_radius_edges(&mut k, &[edge], 1.0, 2, 9, 0.5)
            .unwrap_err();
        assert!(
            matches!(
                error.blend_failure(),
                Some(&BlendFailure::GnSectionInvalid { order: 9, .. })
            ),
            "{error:?}"
        );
        assert_eq!(error.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(error.sm_status(), Some(crate::error::SM_ERR_INVALID_INPUT));
        assert_eq!(
            error.upstream_status(),
            Some(crate::error::SM_ERR_INVALID_INPUT)
        );
        assert_eq!(error.operation(), OP);
    }

    #[test]
    fn linear_law_edge_map_defaults() {
        let law = FilletLaw::linear(1.0, 2.0, None);
        assert_eq!((law.edge_map.min(), law.edge_map.max()), (0.0, 1.0));
        let map = Extent1d::from_min_max(0.25, 0.75);
        let law = FilletLaw::linear(1.0, 2.0, Some(&map));
        assert_eq!((law.edge_map.min(), law.edge_map.max()), (0.25, 0.75));
        let short = Extent1d::from_min_max(0.5, 0.5);
        let law = FilletLaw::linear(1.0, 2.0, Some(&short));
        assert_eq!((law.edge_map.min(), law.edge_map.max()), (0.0, 1.0));
    }

    #[test]
    fn bspline_law_keeps_curve_and_edge_map() {
        let curve = || {
            BSplineCurve::create_line_segment(
                3,
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(4.0, 0.0, 0.0),
            )
            .unwrap()
        };
        let map = Extent1d::from_min_max(0.25, 0.75);
        let law = FilletLaw::bspline(curve(), &map);
        assert!(matches!(
            law.kind,
            FilletLawKind::BSpline {
                extended_law: None,
                ..
            }
        ));
        assert_eq!((law.edge_map.min(), law.edge_map.max()), (0.25, 0.75));
        let short = Extent1d::from_min_max(0.5, 0.5);
        let law = FilletLaw::bspline(curve(), &short);
        assert_eq!((law.edge_map.min(), law.edge_map.max()), (0.0, 1.0));
    }

    #[test]
    fn elliptical_law_is_quadratic() {
        let law = FilletLaw::bspline_elliptical(1.0, 2.0, 3.0, PI / 2.0, 0.0, 0.0, None).unwrap();
        let FilletLawKind::BSpline { law_curve, .. } = &law.kind else {
            panic!("not a B-spline law");
        };
        assert_eq!(law_curve.degree().unwrap(), 2);
    }

    #[test]
    fn single_list_classification() {
        assert_eq!(single(1, 3), Some(true));
        assert_eq!(single(3, 3), Some(false));
        assert_eq!(single(2, 3), None);
        assert_eq!(single(1, 1), Some(true));
    }

    use crate::blend::fillet_executive::p1::ExecutiveObjects;
    use crate::geom::solution_array::ObjectKind;
    use crate::intersect::point_class::ClassObjectKind;
    use crate::topology::{Brep, EdgeId};

    #[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
    struct TestId(usize);

    impl ClassObject for TestId {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Other
        }
    }

    impl SolutionObject for TestId {
        fn kind(&self) -> ObjectKind {
            ObjectKind::Other
        }
    }

    type MockSolver = (
        TestId,
        Option<TestId>,
        Option<TestId>,
        Option<TestId>,
        Option<TestId>,
    );

    struct MockSmoothAccess {
        // Each solver i maps to (edge, corner0, corner1, tangent_at_c0, tangent_at_c1).
        solvers: Vec<MockSolver>,
        edge_uses: std::collections::BTreeMap<TestId, Vec<TestId>>,
    }

    impl SmoothSequenceAccess<TestId> for MockSmoothAccess {
        fn smooth_edge_edgeuses(&self, edge: TestId) -> Result<Vec<TestId>> {
            Ok(self.edge_uses.get(&edge).cloned().unwrap_or_default())
        }
        fn smooth_solver_edge(&self, solver: TestId) -> Result<TestId> {
            Ok(self.solvers[solver.0].0)
        }
        fn smooth_solver_corner(
            &self,
            _executive: &FilletExecutive<TestId>,
            solver: TestId,
            index: usize,
        ) -> Result<Option<TestId>> {
            Ok(if index == 0 {
                self.solvers[solver.0].1
            } else {
                self.solvers[solver.0].2
            })
        }
        fn smooth_corner_tangent_solver(
            &self,
            _k: &Kernel,
            _executive: &FilletExecutive<TestId>,
            corner: TestId,
            solver: TestId,
        ) -> Result<Option<TestId>> {
            let s = self.solvers[solver.0];
            if s.1 == Some(corner) {
                Ok(s.3)
            } else if s.2 == Some(corner) {
                Ok(s.4)
            } else {
                Ok(None)
            }
        }
        fn smooth_solver_edge0_id(&self, _solver: TestId) -> Result<EdgeId> {
            unreachable!()
        }
        fn smooth_target_brep(&self) -> Result<&Brep> {
            unreachable!()
        }
        fn smooth_with_target_mut<T>(
            &mut self,
            _edges: &[EdgeId],
            _f: impl FnOnce(&mut Brep) -> Result<T>,
        ) -> Result<T> {
            unreachable!()
        }
        fn smooth_set_edge_curve(
            &mut self,
            _k: &mut Kernel,
            _edge: EdgeId,
            _curve: Curve,
        ) -> Result<()> {
            unreachable!()
        }
        fn smooth_solver_original_curve(&self, _solver: TestId) -> Result<Option<&Curve>> {
            unreachable!()
        }
        fn smooth_set_solver_original_curve(
            &mut self,
            _solver: TestId,
            _curve: Curve,
        ) -> Result<()> {
            unreachable!()
        }
        fn smooth_set_solver_law_interval(
            &mut self,
            _solver: TestId,
            _interval: Extent1d,
        ) -> Result<()> {
            unreachable!()
        }
    }

    fn reference_collect(
        ex: &FilletExecutive<TestId>,
        k: &Kernel,
        access: &MockSmoothAccess,
        solvers: &mut Vec<Option<TestId>>,
        sequence: &mut Vec<TestId>,
    ) -> Result<()> {
        sequence.clear();
        if solvers.len() < 2 {
            return Ok(());
        }
        let mut start_edge: Option<TestId> = None;
        for list in &ex.law_sequence_edges {
            for fs in solvers.iter() {
                let fs = fs.ok_or_else(|| null_defect("empty"))?;
                let this_edge = access.smooth_solver_edge(fs)?;
                if list.contains(&this_edge) {
                    start_edge = list.first().copied();
                    break;
                }
            }
            if start_edge.is_some() {
                break;
            }
        }
        let bound = solvers.len() + 1;
        let mut idx = 0usize;
        let mut ii = 0;
        while ii < solvers.len() {
            let Some(mut fs) = solvers.get(ii).copied().flatten() else {
                ii += 1;
                continue;
            };
            if let Some(slot) = solvers.get_mut(ii) {
                *slot = None;
            }
            ii += 1;
            if start_edge.is_none() {
                let corner0 = access
                    .smooth_solver_corner(ex, fs, 0)?
                    .ok_or_else(|| null_defect(CORNERS_BUILT))?;
                let mut curr_fs = fs;
                let mut prev_fs = access.smooth_corner_tangent_solver(k, ex, corner0, fs)?;
                if prev_fs == Some(curr_fs) {
                    continue;
                }
                if prev_fs.is_some() {
                    sequence.push(fs);
                }
                let mut curr_corner = corner0;
                let mut steps = 0;
                while let Some(prev) = prev_fs.filter(|&p| p != fs) {
                    steps += 1;
                    if steps > bound {
                        return Err(invalid("tangent solver chain longer than the solver list"));
                    }
                    sequence.insert(0, prev);
                    if let Some(found) = solvers.iter().position(|s| *s == Some(prev)) {
                        idx = found;
                    }
                    if let Some(slot) = solvers.get_mut(idx) {
                        *slot = None;
                    }
                    let prev_corner = access
                        .smooth_solver_other_corner(ex, prev, curr_corner)?
                        .ok_or_else(|| null_defect(CORNERS_BUILT))?;
                    curr_fs = prev;
                    prev_fs = access.smooth_corner_tangent_solver(k, ex, prev_corner, curr_fs)?;
                    curr_corner = prev_corner;
                }
            }
            if let Some(edge) = start_edge {
                fs = ex
                    .fillet_solver_of_edge_with(edge, |e| access.smooth_edge_edgeuses(e))?
                    .ok_or_else(|| null_defect("missing law solver"))?;
            }
            let corner0 = access.smooth_solver_corner(ex, fs, 0)?;
            let corner1 = access
                .smooth_solver_corner(ex, fs, 1)?
                .ok_or_else(|| null_defect(CORNERS_BUILT))?;
            if Some(corner1) == corner0 {
                continue;
            }
            let curr_fs = fs;
            let mut next_fs = access.smooth_corner_tangent_solver(k, ex, corner1, fs)?;
            if next_fs.is_some() && sequence.is_empty() {
                sequence.push(fs);
            }
            if next_fs == Some(curr_fs) {
                continue;
            }
            if next_fs.is_some_and(|next| sequence.contains(&next)) {
                break;
            }
            let mut curr_corner = corner1;
            let mut steps = 0;
            while let Some(next) = next_fs.filter(|&n| n != fs) {
                steps += 1;
                if steps > bound {
                    return Err(invalid("tangent solver chain longer than the solver list"));
                }
                sequence.push(next);
                if let Some(found) = solvers.iter().position(|s| *s == Some(next)) {
                    idx = found;
                }
                if let Some(slot) = solvers.get_mut(idx) {
                    *slot = None;
                }
                let next_corner = access
                    .smooth_solver_other_corner(ex, next, curr_corner)?
                    .ok_or_else(|| null_defect(CORNERS_BUILT))?;
                let curr_fs = next;
                next_fs = access.smooth_corner_tangent_solver(k, ex, next_corner, curr_fs)?;
                curr_corner = next_corner;
            }
            if sequence.len() > 1 {
                break;
            }
        }
        solvers.retain(Option::is_some);
        Ok(())
    }

    fn build_chain_fixture(
        n: usize,
        chain_len: usize,
        with_laws: bool,
    ) -> (FilletExecutive<TestId>, MockSmoothAccess) {
        let mut solvers = Vec::with_capacity(n);
        let mut edge_uses = std::collections::BTreeMap::new();
        let mut edgeuse_solver_map = std::collections::BTreeMap::new();
        let mut law_sequence_edges = Vec::new();
        let mut next_corner = 0usize;

        let mut i = 0;
        while i < n {
            let len = chain_len.min(n - i);
            let base = next_corner;
            next_corner += len + 1;
            let mut law_edges = Vec::with_capacity(len);
            for j in 0..len {
                let id = i + j;
                let edge = TestId(100_000 + id);
                let eu = TestId(200_000 + id);
                let prev = if j > 0 { Some(TestId(id - 1)) } else { None };
                let next = if j + 1 < len {
                    Some(TestId(id + 1))
                } else {
                    None
                };
                solvers.push((
                    edge,
                    Some(TestId(base + j)),
                    Some(TestId(base + j + 1)),
                    prev,
                    next,
                ));
                edge_uses.insert(edge, vec![eu]);
                edgeuse_solver_map.insert(eu, TestId(id));
                law_edges.push(edge);
            }
            if with_laws {
                law_sequence_edges.push(law_edges);
            }
            i += len;
        }
        let mut ex = FilletExecutive::new(
            None,
            ExecutiveObjects {
                executive: TestId(900_000),
                pseudo_brep: TestId(900_001),
                edge_attribute: TestId(900_002),
            },
        );
        ex.solvers = (0..n).map(TestId).collect();
        ex.edgeuse_solver_map = edgeuse_solver_map;
        ex.law_sequence_edges = law_sequence_edges;
        (ex, MockSmoothAccess { solvers, edge_uses })
    }

    #[test]
    fn indexed_smooth_sequence_matches_reference_bit_for_bit() {
        let k = Kernel::default();
        // 1. Standalone collect starting from the end (exercises long backwards walk).
        let (ex, access) = build_chain_fixture(120, 120, false);
        let mut ref_solvers: Vec<Option<TestId>> =
            (0..120).rev().map(|i| Some(TestId(i))).collect();
        let mut opt_solvers = ref_solvers.clone();
        let mut ref_seq = Vec::new();
        let mut opt_seq = Vec::new();
        reference_collect(&ex, &k, &access, &mut ref_solvers, &mut ref_seq).unwrap();
        ex.collect_tangent_edge_sequence_narrow(&k, &access, &mut opt_solvers, &mut opt_seq)
            .unwrap();
        assert_eq!(opt_seq, ref_seq);
        assert_eq!(opt_solvers, ref_solvers);

        // 2. Multi-pass disjoint chains of length 8 with per-chain law lists.
        for n in [200_usize, 800] {
            let (ex, access) = build_chain_fixture(n, 8, true);
            let mut ref_solvers: Vec<Option<TestId>> = (0..n).map(|i| Some(TestId(i))).collect();
            let mut ref_seqs = Vec::new();
            let mut tmp = Vec::new();
            while ref_solvers.len() > 1 {
                reference_collect(&ex, &k, &access, &mut ref_solvers, &mut tmp).unwrap();
                ref_seqs.push(tmp.clone());
            }

            let mut opt_solvers: Vec<Option<TestId>> = (0..n).map(|i| Some(TestId(i))).collect();
            let mut opt_seqs = Vec::new();
            let mut state =
                SmoothSolverIndex::new(&opt_solvers, &ex.law_sequence_edges, &access).unwrap();
            while state.live_count > 1 {
                ex.collect_tangent_edge_sequence_indexed(
                    &k,
                    &access,
                    &mut opt_solvers,
                    &mut state,
                    &mut tmp,
                )
                .unwrap();
                opt_seqs.push(tmp.clone());
            }

            assert_eq!(opt_seqs, ref_seqs, "parity mismatch at n={n}");
        }

        // 3. Standalone collect with a lone live solver or all-empty slots must clear residuals.
        let (lone_ex, lone_access) = build_chain_fixture(1, 1, false);
        for input in [vec![Some(TestId(0)), None], vec![None, None]] {
            let mut ref_solvers = input.clone();
            let mut opt_solvers = input;
            let mut ref_seq = Vec::new();
            let mut opt_seq = Vec::new();
            reference_collect(&lone_ex, &k, &lone_access, &mut ref_solvers, &mut ref_seq).unwrap();
            lone_ex
                .collect_tangent_edge_sequence_narrow(
                    &k,
                    &lone_access,
                    &mut opt_solvers,
                    &mut opt_seq,
                )
                .unwrap();
            assert_eq!(opt_seq, ref_seq);
            assert_eq!(opt_solvers, ref_solvers);
            assert!(opt_solvers.is_empty());
        }
    }
}
