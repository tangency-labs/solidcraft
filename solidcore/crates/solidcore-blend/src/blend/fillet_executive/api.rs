//! Public fillet entry points: fillet B-rep edges through live fillet sessions.
//!
//! Upstream: `source/SM_API/src/SmApiBrep.cpp` (`SmApiFilletEdges` 2049-2087,
//! `SmApiFilletEdgesPerEdge` 2094-2135, `SmApiVariableRadiusFillet` 2142-2178,
//! `SmApiSurfaceSurfaceFillet` 2189-2267, `SmApiSetBevelCorners` 2305-2338,
//! `SmApiFilletPreview` 2285-2309),
//! `source/SM_API/src/SmApiFillets.cpp` (`SmApiChamferFillet` 40-113,
//! `SmApiCircularFillet` 119-185).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`fillet_edges`] | `SmApiFilletEdges` |
//! | [`fillet_edges_per_edge`] | `SmApiFilletEdgesPerEdge` |
//! | [`variable_radius_fillet`] | `SmApiVariableRadiusFillet` |
//! | [`circular_fillet`] | `SmApiCircularFillet` |
//! | [`chamfer_fillet`] | `SmApiChamferFillet` |
//! | [`set_bevel_corners`] | `SmApiSetBevelCorners` |
//! | [`fillet_preview`] | `SmApiFilletPreview` |
//! | [`surface_surface_fillet`] | `SmApiSurfaceSurfaceFillet` |
//!
//! Deviations: the kernel argument replaces `SmApiGetOrCreateContext()`. Edges are
//! typed ids of `brep`. The operations that fillet a caller's body (all but
//! [`fillet_preview`] and [`create_face_from_surface`]) fail as a whole: on an error, or a
//! panic, every body they were given is put back as it was before the call, where
//! upstream keeps the edits made before the failure. [`fillet_edges`],
//! [`fillet_edges_per_edge`] and [`variable_radius_fillet`] refuse a stitched result that
//! is not closed and manifold when the body they were given was, where upstream
//! returns success with it (WR-212). Upstream destroys its executive (and the executive's
//! fillet-edge attribute) after `StitchAndOrient`; here the session, which holds the
//! only borrow of `brep`, is dropped first. Attributes carry no geometry, so the
//! stitch and orientation see the same topology and geometry. A body whose corners
//! need an unported corner kind returns `Unported` from the session. The
//! whole-operation wrappers here drop their session and return only the later fillet
//! failure, so the executive's own error info is not in their `Result`: a caller that
//! needs the retained missing-corner note (WR-513)
//! drives [`FilletSession`] directly and reads
//! [`FilletSession::error_info`].
//! [`circular_fillet`] and [`chamfer_fillet`] ignore `LoadFilletSolver`'s status
//! as upstream does, and skip an edge whose solver constructor fails (upstream's
//! constructor only signals the error and leaves a solver without surfaces, which
//! `LoadFilletSolver` then refuses); `Unported` still propagates. The stack-held
//! generator and handler become session-retained values. [`surface_surface_fillet`]
//! takes each surface as a [`FilletSurfaceArg`]: a free surface (upstream
//! `GetFace()` null, a temporary B-rep of its own), a face of a caller's B-rep, or a
//! second face of the first argument's B-rep (two `&mut` borrows of one B-rep are not
//! expressible); the same free surface reference twice is one surface, as upstream
//! the second `GetFace()` sees the first temporary face. The faces' surfaces are
//! copied into the solver (upstream the face's own surface pointer); the first base
//! B-rep is the session's target, a distinct second one its second base B-rep. The
//! fillet B-rep is returned (`None` when the offset surfaces do not intersect,
//! upstream `SM_SUCCESS` with a null result); the temporary B-reps are dropped (upstream
//! `SetOwner(NULL)` and `delete`). The port's cached topology fields (`Edge::vertices`,
//! `Face::shell`, `Face::loops`, `Loop::face`, `Loop::edges`, `Shell::faces`), which the
//! edits rewire only through the use links, are rewritten by
//! [`Brep::refresh_cached_topology`] before each public fillet operation returns: in the
//! returned and borrowed bodies, on success and on an error (upstream reads those fields
//! through the uses and has no equivalent step; nothing else changes). Callers can run
//! [`crate::topology::integrity::check`] immediately, without a manual refresh.
//! Validation-only returns leave untouched bodies alone. The `create_face_from_surface`
//! construction helper adds one face; its callers finalize the body. [`fillet_preview`]
//! returns copies of the preview surfaces (upstream hands out the executive's own, which
//! it never frees); like upstream it does not check the radius
//! ([`is_radius_supported`]). No recursion.

use super::p1::is_radius_supported;
use super::session::FilletSession;
use crate::blend::fillet_executive::p2::SurfaceFilletOptions;
use crate::blend::fillet_geom::p1::FilletSolverId;
use crate::blend::fillet_solver::p1::{
    FilletSurfaceGenerator, FilletSurfaceGeneratorType, MakeSurfaceBlendSih,
};
use crate::blend::fillet_standard_solver::p1::{BoundaryTrimmingType, FilletLaw};
use crate::error::blend::BlendFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::kernel::Kernel;
use crate::math::PI;
use crate::surface::surface::Surface;
use crate::topology::brep::p1;
use crate::topology::brep::p2::is_closed_manifold;
use crate::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::fillet_executive::api";

/// Run `fillet` (a session's set-up, the filleting and the stitch) on `brep`, which
/// fails as a whole (not upstream, which keeps the edits made before a failure): on
/// any error, and on a panic, the body is put back as it was before the call
/// ([`Brep::with_rollback`]), so a refused or failed round leaves a body the caller can
/// still use. A kept result is `fillet`'s own: the snapshot shares
/// nothing with `brep`, so `fillet` edits the caller's own objects (curve owners
/// included). The snapshot fails, before anything is changed, only where
/// [`Brep::snapshot`] does: on geometry nested deeper than `MAX_GEOMETRY_NESTING`, or
/// while a face's surface owner is cleared.
///
/// A kernel whose cancel token fired returns `Cancelled` in place of `Ok` (#2136), with
/// the body put back, as on any other failure.
fn failing_as_a_whole(
    k: &mut Kernel,
    brep: &mut Brep,
    fillet: impl FnOnce(&mut Kernel, &mut Brep) -> Result<()>,
) -> Result<()> {
    let result = crate::blend::definition_check::keeping_blend_face_log(k, |k| {
        brep.with_rollback(
            |brep| {
                fillet(k, brep)?;
                // A cancel observed before the commit discards the edit and its log.
                k.check_cancelled(OP)
            },
            Result::is_ok,
        )
    });
    // (not upstream: the port's cached topology fields, true again for the caller,
    // whichever body it gets back)
    brep.refresh_cached_topology();
    result
}

/// [`failing_as_a_whole`] for a fillet that keeps a closed manifold body one (not
/// upstream, WR-212): when `brep` is closed and manifold ([`is_closed_manifold`]: no shell
/// vertices and every edge manifold, whatever the regions say, as the offset and shell
/// gates ask) and `fillet`'s stitched result is not, the call fails and the body is put
/// back. Upstream's `DoFilleting` ignores the `bMaybeNotSolid` that
/// `OrientTrimmedSurfaces` reports and returns success with that body. The refusal names
/// no entity: the result's edges are gone with it. A body that was not closed and
/// manifold (a sheet, or solids touching along an edge) is not checked: nothing it was can
/// be lost. A cancel that fired during `fillet` ends the call as `Cancelled` before the
/// result is checked.
fn keeping_a_solid_closed(
    k: &mut Kernel,
    brep: &mut Brep,
    fillet: impl FnOnce(&mut Kernel, &mut Brep) -> Result<()>,
) -> Result<()> {
    let closed = is_closed_manifold(brep)?;
    failing_as_a_whole(k, brep, |k, brep| {
        fillet(k, brep)?;
        k.check_cancelled(OP)?;
        if closed && !is_closed_manifold(brep)? {
            return Err(SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the stitched fillet left a closed manifold body open or non-manifold: \
                          the executive built and stitched faces that do not close the body (for \
                          example rails that cross on a face) instead of refusing them",
                },
            ));
        }
        Ok(())
    })
}

/// `SM_ERR_INVALID_INPUT`: the API refuses an empty edge list, as a status.
fn no_edges() -> SolidError {
    SolidError::blend(OP, BlendFailure::NoEdgesGiven)
}

/// `SM_ERR_INVALID_INPUT` unless `size` is a size the fillet builds on `brep`
/// ([`is_radius_supported`]: at least eight times its tolerance).
fn supported_size(size: f64, brep: &Brep) -> Result<()> {
    let tolerance = brep.tolerance();
    if is_radius_supported(size, tolerance) {
        return Ok(());
    }
    Err(SolidError::blend(
        OP,
        BlendFailure::SizeBelowResolution { size, tolerance },
    ))
}

/// `SM_ERR_INVALID_INPUT` unless a list of one entry per edge holds `given` entries for
/// `edges` edges.
fn one_per_edge(edges: usize, given: usize) -> Result<()> {
    if given == edges {
        return Ok(());
    }
    Err(SolidError::blend(
        OP,
        BlendFailure::PerEdgeListLength { edges, given },
    ))
}

/// `SM_ERR_INVALID_INPUT`: a face of the first surface's body is given where the first
/// surface has none.
fn no_first_body() -> SolidError {
    SolidError::blend(OP, BlendFailure::NoFirstBody)
}

/// `SmApiFilletEdges`: fillet `edges` of `brep` with one constant `radius` and
/// cross-section (`xsect_type` 0 linear, 2 blend curve, any other value circular),
/// then `StitchAndOrient` with its defaults. `continuity` (1, 2 or 3 for G1-G3) and
/// `thumbweight` apply to blend-curve cross-sections.
///
/// The executive's own error info is not returned here: this wrapper drops its session
/// and returns only the later fillet failure. A caller that needs the retained
/// missing-corner note (WR-513) drives
/// [`FilletSession`] directly and reads [`FilletSession::error_info`].
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for an empty edge list or a radius below 8 times the
/// B-rep tolerance ([`is_radius_supported`]); the fillet executive's errors, and a
/// failure for a closed and manifold body whose result is not (WR-212),
/// with the body as it was before the call (not upstream, which keeps the edits made before the failure
/// and returns success with a result that is not closed).
pub fn fillet_edges(
    k: &mut Kernel,
    brep: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
    xsect_type: u32,
    continuity: u32,
    thumbweight: f64,
) -> Result<()> {
    fillet_edges_with(
        k,
        brep,
        edges,
        radius,
        xsect_type,
        continuity,
        thumbweight,
        true,
    )
}

/// [`fillet_edges`], with a lone round bigger than a face beside its edge rolling past that
/// face's far edge on the face continued and swallowing it, as fillets were built before
/// tangency-labs/solidcraft#30466 ([`FilletSession::set_keep_edges`] off), where
/// [`fillet_edges`] keeps the edge.
///
/// # Errors
/// As [`fillet_edges`].
pub fn fillet_edges_rolling_past(
    k: &mut Kernel,
    brep: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
    xsect_type: u32,
    continuity: u32,
    thumbweight: f64,
) -> Result<()> {
    fillet_edges_with(
        k,
        brep,
        edges,
        radius,
        xsect_type,
        continuity,
        thumbweight,
        false,
    )
}

/// [`fillet_edges`], its lone rounds keeping the far edges of faces they are bigger than as
/// `keep_edges` says.
#[allow(clippy::too_many_arguments)]
fn fillet_edges_with(
    k: &mut Kernel,
    brep: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
    xsect_type: u32,
    continuity: u32,
    thumbweight: f64,
    keep_edges: bool,
) -> Result<()> {
    if edges.is_empty() {
        return Err(no_edges());
    }
    supported_size(radius, brep)?;
    keeping_a_solid_closed(k, brep, |k, brep| {
        let status = {
            let mut session = FilletSession::new(k, brep)?;
            session.set_keep_edges(keep_edges);
            session
                .prepare_constant_radius_edges(
                    k,
                    edges,
                    radius,
                    xsect_type,
                    continuity,
                    thumbweight,
                )
                .and_then(|()| session.do_fillet(k))
        };
        check_separate_end_limit(status, brep)?;
        stitch_and_orient(k, brep, &StitchAndOrientOptions::default())
    })
}

/// `SmApiFilletEdgesPerEdge`: fillet `edges` of `brep` with a constant radius and
/// cross-section type per edge, then `StitchAndOrient` with its defaults.
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for an empty edge list, when `radii` or `xsect_types`
/// does not hold one entry per edge, or for a radius below 8 times the B-rep
/// tolerance ([`is_radius_supported`]); the fillet executive's errors, and a failure for
/// a closed and manifold body whose result is not (WR-212), with the body
/// as it was before the call (not upstream).
pub fn fillet_edges_per_edge(
    k: &mut Kernel,
    brep: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
    xsect_types: &[FilletSurfaceGeneratorType],
    continuity: u32,
    thumbweight: f64,
) -> Result<()> {
    if edges.is_empty() {
        return Err(no_edges());
    }
    one_per_edge(edges.len(), radii.len())?;
    one_per_edge(edges.len(), xsect_types.len())?;
    for &radius in radii {
        supported_size(radius, brep)?;
    }
    keeping_a_solid_closed(k, brep, |k, brep| {
        let status = {
            let mut session = FilletSession::new(k, brep)?;
            session
                .prepare_per_edge_constant_radius(
                    k,
                    edges,
                    radii,
                    xsect_types,
                    continuity,
                    thumbweight,
                )
                .and_then(|()| session.do_fillet(k))
        };
        check_separate_end_limit(status, brep)?;
        stitch_and_orient(k, brep, &StitchAndOrientOptions::default())
    })
}

/// The edge-list APIs require eight body tolerances at entry, even for a round.
/// Do not suggest a geometric limit these callers could not retry.
fn check_separate_end_limit(status: Result<()>, body: &Brep) -> Result<()> {
    if let Err(SolidError::FilletRefused { operation, fit, .. }) = &status {
        if *operation == super::session::finish::SEPARATE_ENDS_OP {
            supported_size(fit.size, body)?;
        }
    }
    status
}

/// `SmApiVariableRadiusFillet`: fillet `edges` of `brep` with a radius running
/// linearly from `start_radius` to `end_radius` along each edge
/// (`SmLinearFilletLaw`) and one cross-section (`xsect_type` 0 linear, 2 blend
/// curve, any other value circular), then `StitchAndOrient` with its defaults.
/// `continuity` (1, 2 or 3 for G1-G3) applies to blend-curve cross-sections, whose
/// thumbweight is the `SetFilletParameters` default with the G^n section, the fork's
/// `SM_GN_DEFAULT_THUMBWEIGHT` (upstream's `1.0`, which the G^n section refuses).
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for an empty edge list or a start or end radius below 8
/// times the B-rep tolerance ([`is_radius_supported`]); the fillet executive's errors,
/// and a failure for a closed and manifold body whose result is not
/// (WR-212), with the body as it was before the call (not upstream).
pub fn variable_radius_fillet(
    k: &mut Kernel,
    brep: &mut Brep,
    edges: &[EdgeId],
    start_radius: f64,
    end_radius: f64,
    xsect_type: u32,
    continuity: u32,
) -> Result<()> {
    if edges.is_empty() {
        return Err(no_edges());
    }
    supported_size(start_radius, brep)?;
    supported_size(end_radius, brep)?;
    let law = FilletLaw::linear(start_radius, end_radius, None);
    keeping_a_solid_closed(k, brep, |k, brep| {
        {
            let mut session = FilletSession::new(k, brep)?;
            session
                .prepare_variable_radius_edges(k, edges, start_radius, law, xsect_type, continuity)
                .and_then(|()| session.do_fillet(k))
        }?;
        stitch_and_orient(k, brep, &StitchAndOrientOptions::default())
    })
}

/// Keep a value of an upstream call whose status is ignored; `Unported` propagates.
fn ignored<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_unported_or_cancelled() => Err(error),
        Err(_) => Ok(None),
    }
}

/// The edge solver kind the all-edge wrappers construct.
#[derive(Clone, Copy)]
enum AllEdgeSolver {
    /// `SmConstantRadiusFS(.., dRadius, pEU)`.
    ConstantRadius,
    /// `SmConstantDistanceFS(.., dDistance, pEU)`.
    ConstantDistance,
}

/// The shared body of `SmApiCircularFillet` and `SmApiChamferFillet`: an
/// `SmMakeSurfaceBlendSIH(1.0)` handler, global merge, one solver per edge with a
/// blend edge use (in `GetEdges` order) with `generator`, then
/// `CreateFilletCorners`, every corner a bevel when `bevel_corners`, and
/// `DoFilleting`.
fn fillet_all_edges(
    k: &mut Kernel,
    session: &mut FilletSession<'_>,
    solver_kind: AllEdgeSolver,
    value: f64,
    generator: FilletSurfaceGenerator,
    bevel_corners: bool,
) -> Result<()> {
    let tol = session.target().tolerance();
    let generator = session.add_surface_generator(generator)?;

    // Define self-intersection handler for edge fillets
    let step_back_factor = 1.0;
    session.set_self_intersection_handler(Some(MakeSurfaceBlendSih::new(step_back_factor)));
    session.set_do_global_merge(true);

    for edge in p1::edges(session.target(), None)? {
        let Some(edgeuse) = session.blend_edgeuse(k, edge)? else {
            continue;
        };
        let ang_tol = 30.0 * PI / 180.0;
        let tan_tol = 2.0 * PI / 180.0;
        let solver: Option<FilletSolverId> = ignored(match solver_kind {
            AllEdgeSolver::ConstantRadius => {
                session.new_constant_radius_solver(k, edgeuse, value, tol, ang_tol, tan_tol)
            }
            AllEdgeSolver::ConstantDistance => {
                session.new_constant_distance_solver(k, edgeuse, value, tol, ang_tol, tan_tol)
            }
        })?;
        let Some(solver) = solver else {
            continue;
        };
        session.set_solver_generator(solver, generator)?;
        // fork 66b02de passes this on (SER)
        session.load_solver(k, solver)?;
    }

    session.create_corners(k, None)?;
    if bevel_corners {
        for corner in session.fillet_corners()? {
            session.set_corner_bevel(corner, true)?;
        }
    }
    session.do_filleting(k, None)
}

/// `SmApiCircularFillet`: fillet every edge of `brep` that bounds a blendable
/// sector with a circular cross-section of `radius` (exact arcs,
/// `SmCircularCrossSectionFSG(FALSE, 1.0e-3)`), then `StitchAndOrient` with its
/// defaults.
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for a radius below 8 times the B-rep tolerance
/// ([`is_radius_supported`]); the fillet executive's errors, with the body as it was
/// before the call (not upstream).
pub fn circular_fillet(k: &mut Kernel, brep: &mut Brep, radius: f64) -> Result<()> {
    supported_size(radius, brep)?;
    failing_as_a_whole(k, brep, |k, brep| {
        {
            let mut session = FilletSession::new(k, brep)?;
            fillet_all_edges(
                k,
                &mut session,
                AllEdgeSolver::ConstantRadius,
                radius,
                FilletSurfaceGenerator::circular(false, 1.0e-3, false, false),
                false,
            )
        }?;
        // This operation requires stitching for some reason
        stitch_and_orient(k, brep, &StitchAndOrientOptions::default())
    })
}

/// `SmApiChamferFillet`: chamfer every edge of `brep` that bounds a blendable
/// sector with a linear cross-section of chord length `distance`
/// (`SmConstantDistanceFS`), every corner a bevel. Unlike the other entry points
/// there is no `StitchAndOrient`.
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for a distance below 8 times the B-rep tolerance
/// ([`is_radius_supported`]); the fillet executive's errors, with the body as it was
/// before the call (not upstream).
pub fn chamfer_fillet(k: &mut Kernel, brep: &mut Brep, distance: f64) -> Result<()> {
    supported_size(distance, brep)?;
    failing_as_a_whole(k, brep, |k, brep| {
        let mut session = FilletSession::new(k, brep)?;
        fillet_all_edges(
            k,
            &mut session,
            AllEdgeSolver::ConstantDistance,
            distance,
            FilletSurfaceGenerator::Linear,
            true,
        )
    })
}

/// `SmApiSetBevelCorners`: fillet `edges` of `brep` with a constant circular
/// `radius` (`SetFilletParameters` with its default continuity 1 and thumbweight
/// 1.0), make the corners at `bevel_vertices` bevels, then `DoFilleting` and
/// `StitchAndOrient` with its defaults.
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for an empty edge list or a radius below 8 times the B-rep
/// tolerance ([`is_radius_supported`]); `SM_ERR_NULL_POINTER` for a bevel vertex
/// without a corner entry; the fillet executive's errors. On an error the body is as it
/// was before the call (not upstream).
pub fn set_bevel_corners(
    k: &mut Kernel,
    brep: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
    bevel_vertices: &[VertexId],
) -> Result<()> {
    if edges.is_empty() {
        return Err(no_edges());
    }
    supported_size(radius, brep)?;
    failing_as_a_whole(k, brep, |k, brep| {
        {
            let mut session = FilletSession::new(k, brep)?;
            // SetFilletParameters(.., SM_FSG_CIRCULAR, SM_FS_CONST_RADIUS, dRadius, NULL,
            // -1, -1, -1, -1) with lContinuity = 1, dThumbweight = 1.0 defaulted
            session
                .prepare_constant_radius_edges(k, edges, radius, 1, 1, 1.0)
                .and_then(|()| session.create_corners(k, None))
                .and_then(|()| {
                    for vertex in bevel_vertices {
                        session.set_bevel_corner(*vertex)?;
                    }
                    Ok(())
                })
                .and_then(|()| session.do_filleting(k, None))
        }?;
        stitch_and_orient(k, brep, &StitchAndOrientOptions::default())
    })
}

/// `SmApiFilletPreview`: the untrimmed fillet surfaces a constant circular `radius`
/// fillet of `edges` of `brep` would use (`SetFilletParameters` with its default
/// continuity 1 and thumbweight 1.0, then `GetPreviewFilletSurfaces`), without filleting:
/// each solver's surfaces in order, `None` for a fillet geometry without one. The corners
/// are built in the session's pseudo-B-rep; `brep` keeps its faces.
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for an empty edge list; the fillet executive's errors (`SM_ERR`
/// when no edge gets a solver).
pub fn fillet_preview(
    k: &mut Kernel,
    brep: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
) -> Result<Vec<Option<Surface>>> {
    if edges.is_empty() {
        return Err(no_edges());
    }
    let preview = {
        let mut session = FilletSession::new(k, brep)?;
        // SetFilletParameters(.., SM_FSG_CIRCULAR, SM_FS_CONST_RADIUS, dRadius, NULL,
        // -1, -1, -1, -1) with lContinuity = 1, dThumbweight = 1.0 defaulted
        session
            .prepare_constant_radius_edges(k, edges, radius, 1, 1, 1.0)
            .and_then(|()| session.preview_fillet_surfaces(k))
    };
    // (not upstream: the port's cached topology fields, true again for the caller)
    brep.refresh_cached_topology();
    preview
}

/// `SmBrep::CreateFaceFromSurface(pSurface, pSurface->GetNaturalUVDomain(), pFace)`:
/// a face of `brep` on a copy of `surface` over its natural domain (the temporary
/// B-reps of [`surface_surface_fillet`]).
///
/// # Errors
/// Those of the face construction.
pub fn create_face_from_surface(
    k: &mut Kernel,
    brep: &mut Brep,
    surface: &Surface,
) -> Result<FaceId> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    crate::topology::brep::sheet::face_on(k, brep, surface.clone(), &domain)
}

/// One surface argument of [`surface_surface_fillet`] (upstream an `SmSurface*` that
/// may or may not belong to a face).
#[derive(Debug)]
pub enum FilletSurfaceArg<'a> {
    /// A surface without a face (`GetFace()` null): it gets a face over its natural
    /// domain in a temporary B-rep of its own. The same reference passed for both
    /// surfaces is one surface (one temporary face).
    Free(&'a Surface),
    /// The surface of `face` of `body`; the fillet's rail on it is merged into `body`.
    Face {
        /// The face's B-rep.
        body: &'a mut Brep,
        /// The face.
        face: FaceId,
    },
    /// Second argument only, with a [`FilletSurfaceArg::Face`] first: the surface of
    /// `face` of the first argument's body (the first face itself for the same
    /// surface twice).
    FirstBodyFace(FaceId),
}

/// A base surface's B-rep: the caller's, or a temporary one.
enum BaseBrep<'a> {
    Caller(&'a mut Brep),
    Temporary(Box<Brep>),
}
impl BaseBrep<'_> {
    fn brep(&mut self) -> &mut Brep {
        match self {
            Self::Caller(body) => body,
            Self::Temporary(body) => body,
        }
    }

    /// Rewrite a caller's cached topology fields from its use links; a temporary B-rep
    /// is dropped with them, so it is skipped.
    fn refresh_cached_topology(&mut self) {
        if let Self::Caller(body) = self {
            body.refresh_cached_topology();
        }
    }
}

/// `new(*pContext) SmBrep()` and `CreateFaceFromSurface(pSurface,
/// pSurface->GetNaturalUVDomain(), pFace)`: a temporary B-rep for a free surface.
fn temporary_face(k: &mut Kernel, surface: &Surface) -> Result<(Brep, FaceId)> {
    let mut temp = crate::topology::brep::p3::new_brep(
        k,
        crate::geom::tol::USE_DEFAULT,
        crate::geom::tol::USE_DEFAULT,
    )?;
    let face = create_face_from_surface(k, &mut temp, surface)?;
    Ok((temp, face))
}

/// A face argument's face, which must carry a surface (upstream a surface pointer).
fn owned_face(body: &Brep, face: FaceId) -> Result<FaceId> {
    if body.face(face)?.surface.is_none() {
        return Err(SolidError::blend_at(
            OP,
            BlendFailure::FaceHasNoSurface,
            EntityRef::Face(face),
        ));
    }
    Ok(face)
}

/// `SmApiSurfaceSurfaceFillet`: a fillet between two arbitrary surfaces with signed
/// radii from each (`SmFilletExecutive::SurfaceSurfaceFillet` with cross-section
/// accuracy 0.1, `SM_BT_MAXIMAL` fillet trimming and no base-surface trimming).
/// A surface that already belongs to a face is filleted on that face, whose B-rep the
/// rail is merged into (the two faces may belong to one B-rep or to two); a free
/// surface gets a face over its natural domain in a temporary B-rep, discarded
/// afterwards. `tolerance` is the largest distance of the rails from the base
/// surfaces; `xsect_type` is 0 linear, 1 approximated circular, 2 exact circular;
/// `mirror` makes an inside-out fillet and `complement` the complementary circular
/// cross section. The B-rep of the fillet surfaces, `None` when the offset surfaces do
/// not intersect.
///
/// # Errors
/// `SM_ERR_INVALID_INPUT` for a [`FilletSurfaceArg::FirstBodyFace`] first argument or
/// after a free first one, or a face without surface; those of the temporary faces
/// and of `SurfaceSurfaceFillet`, with the caller's bodies as they were before the call
/// (not upstream).
#[allow(clippy::too_many_arguments)] // the upstream entry point's parameters
pub fn surface_surface_fillet(
    k: &mut Kernel,
    surface1: FilletSurfaceArg<'_>,
    surface2: FilletSurfaceArg<'_>,
    radius1: f64,
    radius2: f64,
    tolerance: f64,
    xsect_type: u32,
    mirror: bool,
    complement: bool,
) -> Result<Option<Brep>> {
    // if( !pSurface1->GetFace() ): a temporary B-rep with a face on the surface
    let free1 = match &surface1 {
        FilletSurfaceArg::Free(surface) => Some(*surface),
        _ => None,
    };
    let (mut base1, face1) = match surface1 {
        FilletSurfaceArg::Free(surface) => {
            let (temp, face) = temporary_face(k, surface)?;
            (BaseBrep::Temporary(Box::new(temp)), face)
        }
        FilletSurfaceArg::Face { body, face } => {
            let face = owned_face(body, face)?;
            (BaseBrep::Caller(body), face)
        }
        FilletSurfaceArg::FirstBodyFace(_) => return Err(no_first_body()),
    };
    // if( !pSurface2->GetFace() ): the same surface as the first now has a face
    let (mut base2, face2) = match surface2 {
        FilletSurfaceArg::Free(surface) if free1.is_some_and(|s| std::ptr::eq(s, surface)) => {
            (None, face1)
        }
        FilletSurfaceArg::Free(surface) => {
            let (temp, face) = temporary_face(k, surface)?;
            (Some(BaseBrep::Temporary(Box::new(temp))), face)
        }
        FilletSurfaceArg::Face { body, face } => {
            let face = owned_face(body, face)?;
            (Some(BaseBrep::Caller(body)), face)
        }
        FilletSurfaceArg::FirstBodyFace(face) => {
            if free1.is_some() {
                return Err(no_first_body());
            }
            (None, owned_face(base1.brep(), face)?)
        }
    };
    let options = SurfaceFilletOptions {
        xsect_type,
        xsect_accuracy: 0.1,
        trim_type: BoundaryTrimmingType::Maximal,
        base_trim_type: 0,
        mirror,
        complement,
    };
    let fillet_on = |k: &mut Kernel, body1: &mut Brep, body2: Option<&mut Brep>| {
        let mut session = FilletSession::with_second_base(k, body1, body2)?;
        let made = session.surface_surface_fillet(
            k,
            [face1, face2],
            radius1,
            radius2,
            tolerance,
            &options,
        )?;
        Ok(if made {
            session.take_fillet_brep()
        } else {
            None
        })
    };
    // (not upstream, which keeps the edits a rail merge made before a failure: the
    // operation fails as a whole, as `failing_as_a_whole`, every base B-rep put back as
    // it was before the call)
    let result = base1.brep().with_rollback(
        |body1| match base2.as_mut() {
            Some(base2) => base2
                .brep()
                .with_rollback(|body2| fillet_on(k, body1, Some(body2)), Result::is_ok),
            None => fillet_on(k, body1, None),
        },
        Result::is_ok,
    );
    // (not upstream: the port's cached topology fields, true again for the caller in the
    // bodies whose faces a rail merged into, whichever body the caller gets back, and in
    // the returned fillet B-rep. A rail merge rewires only the use links. The temporary
    // B-reps are dropped with their faces; the surfaces stay the caller's.)
    base1.refresh_cached_topology();
    if let Some(base2) = base2.as_mut() {
        base2.refresh_cached_topology();
    }
    let mut fillet = result?;
    if let Some(fillet) = fillet.as_mut() {
        fillet.refresh_cached_topology();
    }
    Ok(fillet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SM_ERR_INVALID_INPUT;
    use crate::math::Vec3;
    use crate::topology::brep::p1;
    use crate::topology::brep::p2::is_manifold_solid;

    fn boxed(k: &mut Kernel) -> Brep {
        crate::primitive::api_primitives::create_box(k, Vec3::ZERO, 10.0, 20.0, 30.0).unwrap()
    }

    /// A chamfer and a round of a plate with two holes, made with each split's face domains
    /// kept for all its classifications and with each one worked out per point as before
    /// (#6478; the kernel's `memoize_curve_caches` off runs every such shortcut in full): the
    /// same body and volume bits, with fewer domains worked out
    /// ([`WorkCounters::face_trim_domains`](crate::kernel::WorkCounters::face_trim_domains)).
    /// The splits of the top face classify several rails and corners each, so a split that
    /// keeps its domains works out each face's once.
    #[test]
    fn keeping_a_splits_face_domains_gives_the_body_of_working_them_out_per_point() {
        let made = |off: bool, round: bool| {
            let mut k = Kernel {
                memoize_curve_caches: !off,
                ..Default::default()
            };
            let mut body =
                crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 60.0, 30.0, 5.0)
                    .unwrap();
            for x in [15.0, 45.0] {
                let drill = crate::primitive::api_primitives::create_cylinder(
                    &mut k,
                    Vec3::new(x, 15.0, -1.0),
                    5.0,
                    7.0,
                )
                .unwrap();
                body = crate::boolean::api_brep::boolean_difference(&mut k, body, drill).unwrap();
            }
            if round {
                circular_fillet(&mut k, &mut body, 1.0).unwrap();
            } else {
                chamfer_fillet(&mut k, &mut body, 1.0).unwrap();
            }
            let worked_out = k.work_counters.face_trim_domains();
            crate::topology::integrity::check(&body).unwrap();
            (shape(&body), volume(&k, &mut body).to_bits(), worked_out)
        };
        for round in [false, true] {
            let (shape_each, volume_each, each) = made(true, round);
            let (shape_kept, volume_kept, kept) = made(false, round);
            assert!(
                kept > 0 && kept < each,
                "round {round}: kept domains work out fewer ({kept} against {each})"
            );
            assert_eq!(shape_kept, shape_each, "round {round}: the same body");
            assert_eq!(volume_kept, volume_each, "round {round}: the same volume");
        }
    }

    /// The face count, every vertex's point and tolerance and every edge's tolerance, as bits.
    fn shape(b: &Brep) -> Vec<u64> {
        let mut bits = vec![u64::try_from(b.face_list().len()).unwrap()];
        for (_, v) in b.vertices().iter() {
            bits.extend([v.point.x, v.point.y, v.point.z, v.tolerance].map(f64::to_bits));
        }
        bits.extend(b.edges().iter().map(|(_, e)| e.tolerance.to_bits()));
        bits
    }

    /// A fillet that fails after it has edited the body leaves the body as it came in,
    /// whatever its error; a fillet that succeeds keeps its edit.
    #[test]
    fn a_fillet_fails_as_a_whole() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edge = p1::edges(&body, None).unwrap()[0];
        let vertex = body.vertices().ids().next().unwrap();
        let edit = |b: &mut Brep| -> Result<()> {
            b.vertex_mut(vertex)?.point.x += 1.0;
            b.edge_mut(edge)?.tolerance *= 2.0;
            Ok(())
        };
        let before = shape(&body);

        let failed = failing_as_a_whole(&mut k, &mut body, |_, b| {
            edit(b)?;
            Err(no_edges())
        });
        // #13790: the API's refusal of its arguments is a typed blend failure with the
        // status of the bare `Upstream` it replaced
        let failed = failed.unwrap_err();
        assert_eq!(failed.blend_failure(), Some(&BlendFailure::NoEdgesGiven));
        assert_eq!(failed.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(failed.sm_status(), Some(SM_ERR_INVALID_INPUT));
        assert_eq!(failed.upstream_status(), Some(SM_ERR_INVALID_INPUT));
        assert_eq!(failed.operation(), OP);
        assert_eq!(shape(&body), before);

        // a cancel that fires during the fillet ends it as `Cancelled`, the body put back
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        let cancelled = failing_as_a_whole(&mut k, &mut body, |_, b| {
            edit(b)?;
            token.cancel();
            Ok(())
        });
        assert!(matches!(cancelled, Err(SolidError::Cancelled { .. })));
        assert_eq!(shape(&body), before);
        k.clear_cancel_token();

        failing_as_a_whole(&mut k, &mut body, |_, b| edit(b)).unwrap();
        assert_ne!(shape(&body), before);
    }

    /// WR-212: a fillet of a closed and manifold body whose result is not
    /// (an edge left with two edge uses) fails with the executive's failure status, naming
    /// no entity, and the solid is put back; a cancel during the fillet stays `Cancelled`;
    /// a result that stays one is kept, and a body that was none to begin with is not
    /// checked.
    #[test]
    fn a_solid_is_kept_closed() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edge = p1::edges(&body, None).unwrap()[0];
        let open = |b: &mut Brep| -> Result<()> {
            b.edge_mut(edge)?.edgeuses.truncate(2);
            Ok(())
        };
        let widen = |b: &mut Brep| -> Result<()> {
            b.edge_mut(edge)?.tolerance *= 2.0;
            Ok(())
        };
        assert!(is_manifold_solid(&body).unwrap());
        let before = shape(&body);

        let refused = keeping_a_solid_closed(&mut k, &mut body, |_, b| {
            widen(b)?;
            open(b)
        })
        .unwrap_err();
        assert!(
            matches!(refused.blend_failure(), Some(BlendFailure::Defect { .. })),
            "{refused:?}"
        );
        assert!(refused.is_defect(), "{refused:?}");
        assert_eq!(refused.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(refused.operation(), OP);
        assert_eq!(refused.entity(), None);
        assert!(is_manifold_solid(&body).unwrap());
        assert_eq!(shape(&body), before);

        // a cancel that fires during the fillet wins over the check of its result
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        let cancelled = keeping_a_solid_closed(&mut k, &mut body, |_, b| {
            open(b)?;
            token.cancel();
            Ok(())
        });
        assert!(matches!(cancelled, Err(SolidError::Cancelled { .. })));
        assert_eq!(shape(&body), before);
        k.clear_cancel_token();

        keeping_a_solid_closed(&mut k, &mut body, |_, b| widen(b)).unwrap();
        assert!(is_manifold_solid(&body).unwrap());
        assert_ne!(shape(&body), before);

        open(&mut body).unwrap();
        assert!(!is_manifold_solid(&body).unwrap());
        let open_before = shape(&body);
        keeping_a_solid_closed(&mut k, &mut body, |_, b| widen(b)).unwrap();
        assert_ne!(shape(&body), open_before);
    }

    #[test]
    fn second_radius_offsets_the_second_surface_by_its_own_radius() {
        let offsets = |second: Option<f64>| {
            let mut k = Kernel::default();
            let mut body = boxed(&mut k);
            let mut session = FilletSession::new(&mut k, &mut body).unwrap();
            let edge = p1::edges(session.target(), None).unwrap()[0];
            let edgeuse = session.blend_edgeuse(&k, edge).unwrap().unwrap();
            let solver = match second {
                Some(r) => session
                    .new_constant_radius_solver_with_second(&k, edgeuse, 0.5, r, 1e-6, 0.5, 0.03)
                    .unwrap(),
                None => session
                    .new_constant_radius_solver(&k, edgeuse, 0.5, 1e-6, 0.5, 0.03)
                    .unwrap(),
            };
            session
                .solver(solver)
                .unwrap()
                .base()
                .offsets_data()
                .unwrap()
                .surfaces
                .map(|s| s.unwrap().surface.offset_distance().abs())
        };
        assert_eq!(offsets(None), [0.5, 0.5]);
        assert_eq!(offsets(Some(1.0)), [0.5, 1.0]);
    }

    #[test]
    fn per_edge_constant_distance_prepares_constant_distance_solvers() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edges = p1::edges(&body, None).unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_per_edge_constant_distance(
                &mut k,
                &edges[..2],
                &[0.5, 0.75],
                &[FilletSurfaceGeneratorType::Circular; 2],
                1,
                1.0,
            )
            .unwrap();
        for i in 0..2 {
            let solver = session.solver(FilletSolverId(i)).unwrap();
            assert!(matches!(
                solver,
                crate::blend::fillet_executive::session::SolverObject::ConstantDistance(_)
            ));
        }
    }

    #[test]
    fn all_edge_setup_loads_one_solver_per_edge_with_the_blending_handler() {
        for solver_kind in [
            AllEdgeSolver::ConstantRadius,
            AllEdgeSolver::ConstantDistance,
        ] {
            let mut k = Kernel::default();
            let mut body = boxed(&mut k);
            let mut session = FilletSession::new(&mut k, &mut body).unwrap();
            let generator = session
                .add_surface_generator(FilletSurfaceGenerator::Linear)
                .unwrap();
            session.set_self_intersection_handler(Some(MakeSurfaceBlendSih::new(1.0)));
            let edges = p1::edges(session.target(), None).unwrap();
            for (i, edge) in edges.iter().enumerate() {
                let edgeuse = session.blend_edgeuse(&k, *edge).unwrap().unwrap();
                let solver = match solver_kind {
                    AllEdgeSolver::ConstantRadius => session
                        .new_constant_radius_solver(&k, edgeuse, 0.5, 1e-6, 0.5, 0.03)
                        .unwrap(),
                    AllEdgeSolver::ConstantDistance => session
                        .new_constant_distance_solver(&k, edgeuse, 0.5, 1e-6, 0.5, 0.03)
                        .unwrap(),
                };
                assert_eq!(solver.0 as usize, i);
                session.set_solver_generator(solver, generator).unwrap();
                session.load_solver(&k, solver).unwrap();
                let base = session.solver(solver).unwrap().base();
                assert_eq!(
                    base.self_intersection_handler().unwrap(),
                    Some(crate::blend::fillet_intersector::HandlingAlgorithmType::Blending)
                );
            }
            // clearing the executive's handler is seen by every loaded solver
            session.set_self_intersection_handler(None);
            for i in 0..edges.len() {
                let id = FilletSolverId(u32::try_from(i).unwrap());
                let base = session.solver(id).unwrap().base();
                assert_eq!(base.self_intersection_handler().unwrap(), None);
            }
            session.create_corners(&k, None).unwrap();
            let corners = session.fillet_corners().unwrap();
            assert_eq!(corners.len(), 8);
            for corner in &corners {
                session.set_corner_bevel(*corner, true).unwrap();
                assert!(session.corner(*corner).unwrap().is_bevel_corner());
            }
        }
    }

    fn sized_box(k: &mut Kernel, length: f64, width: f64, height: f64) -> Brep {
        crate::primitive::api_primitives::create_box(k, Vec3::ZERO, length, width, height).unwrap()
    }

    #[test]
    fn bevel_corner_of_a_vertex_and_of_a_vertex_without_entry() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edges = p1::edges(&body, None).unwrap();
        let vertices = p1::vertices(&body, None).unwrap();
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges[..1], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        let mut beveled = 0;
        for vertex in &vertices {
            match session.set_bevel_corner(*vertex) {
                Ok(()) => beveled += 1,
                Err(error) => assert_eq!(
                    error.upstream_status(),
                    Some(crate::error::SM_ERR_NULL_POINTER)
                ),
            }
        }
        // one edge: corners at its two end vertices only
        assert_eq!(beveled, 2);
        for corner in session.fillet_corners().unwrap() {
            assert!(session.corner(corner).unwrap().is_bevel_corner());
        }
    }

    #[test]
    fn bevel_corners_without_edges_is_invalid_input() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let r = set_bevel_corners(&mut k, &mut body, &[], 1.0, &[]);
        assert!(matches!(r, Err(ref e) if e.upstream_status() == Some(SM_ERR_INVALID_INPUT)));
        assert_eq!(p1::faces(&body, None).unwrap().len(), 6);
    }

    /// #19823: each of the API's checks of its arguments is its own named cause, of class
    /// `InvalidInput`, keeping the status `SM_ERR_INVALID_INPUT` it replaced and its numbers.
    #[test]
    fn each_argument_check_names_its_cause() {
        use crate::error::ErrorKind;
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edges = p1::edges(&body, None).unwrap();
        let tolerance = body.tolerance();
        let check = |r: Result<()>, cause: BlendFailure| {
            let e = r.unwrap_err();
            assert_eq!(e.blend_failure(), Some(&cause), "{e:?}");
            assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e:?}");
            assert_eq!(e.upstream_status(), Some(SM_ERR_INVALID_INPUT), "{e:?}");
            assert_eq!(e.operation(), OP, "{e:?}");
            assert!(!e.is_defect() && !e.is_refusal(), "{e:?}");
        };
        check(
            fillet_edges(&mut k, &mut body, &[], 1.0, 1, 1, 1.0),
            BlendFailure::NoEdgesGiven,
        );
        let tiny = tolerance;
        check(
            fillet_edges(&mut k, &mut body, &edges[..1], tiny, 1, 1, 1.0),
            BlendFailure::SizeBelowResolution {
                size: tiny,
                tolerance,
            },
        );
        check(
            fillet_edges_per_edge(
                &mut k,
                &mut body,
                &edges[..2],
                &[1.0],
                &[FilletSurfaceGeneratorType::Circular; 2],
                1,
                1.0,
            ),
            BlendFailure::PerEdgeListLength { edges: 2, given: 1 },
        );
        check(
            chamfer_fillet(&mut k, &mut body, tiny),
            BlendFailure::SizeBelowResolution {
                size: tiny,
                tolerance,
            },
        );
        assert_eq!(p1::faces(&body, None).unwrap().len(), 6);
    }

    #[test]
    fn single_box_edge_fillet_is_a_closed_manifold_solid() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edge = p1::edges(&body, None).unwrap()[0];
        fillet_edges(&mut k, &mut body, &[edge], 0.5, 1, 1, 1.0).unwrap();
        assert_eq!(p1::faces(&body, None).unwrap().len(), 7);
        for edge in p1::edges(&body, None).unwrap() {
            assert!(crate::topology::edge::is_manifold(&body, edge).unwrap());
        }
        assert!(!k.context.doing_boolean());
    }

    #[test]
    fn per_edge_fillet_matches_the_shared_parameter_fillet() {
        let mut k = Kernel::default();
        let mut shared = boxed(&mut k);
        let edge = p1::edges(&shared, None).unwrap()[0];
        fillet_edges(&mut k, &mut shared, &[edge], 0.5, 1, 1, 1.0).unwrap();
        let mut k = Kernel::default();
        let mut per_edge = boxed(&mut k);
        fillet_edges_per_edge(
            &mut k,
            &mut per_edge,
            &[edge],
            &[0.5],
            &[FilletSurfaceGeneratorType::Circular],
            1,
            1.0,
        )
        .unwrap();
        assert_eq!(
            p1::edges(&per_edge, None).unwrap().len(),
            p1::edges(&shared, None).unwrap().len()
        );
        assert_eq!(
            p1::vertices(&per_edge, None).unwrap().len(),
            p1::vertices(&shared, None).unwrap().len()
        );
    }

    #[test]
    fn empty_or_mismatched_lists_are_invalid_input_without_edits() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edges = p1::edges(&body, None).unwrap();
        let invalid = |r: Result<()>| matches!(r, Err(ref e) if e.upstream_status() == Some(SM_ERR_INVALID_INPUT));
        assert!(invalid(fillet_edges(
            &mut k,
            &mut body,
            &[],
            0.5,
            1,
            1,
            1.0
        )));
        assert!(invalid(fillet_edges_per_edge(
            &mut k,
            &mut body,
            &edges[..2],
            &[0.5],
            &[FilletSurfaceGeneratorType::Circular; 2],
            1,
            1.0,
        )));
        assert_eq!(p1::faces(&body, None).unwrap().len(), 6);
    }

    /// The reported line/arc prism: the cap round trims the radius 8 wall;
    /// it must not replace that wall by a tangent extension of its spline net.
    #[test]
    fn fillet_cap_end_keeps_neighbouring_arc_wall_cylindrical() {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::{create_arc, create_line_segment};
        use crate::query::api_queries::edge_closest_point;
        use crate::surface::implicit::{off_surface_bound, Implicit};
        use crate::surface::surface::SurfaceKind;
        use crate::sweep::api_brep::create_taper_extrude;

        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let y = -6.928203230275509;
        let points = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(30.0, 0.0, 0.0),
            Vec3::new(34.0, y, 0.0),
            Vec3::new(50.0, y, 0.0),
            Vec3::new(50.0, 20.0, 0.0),
            Vec3::new(0.0, 20.0, 0.0),
        ];
        let curves: Vec<Curve> = (0..6)
            .map(|i| {
                if i == 1 {
                    Curve::from(create_arc(Vec3::new(38.0, 0.0, 0.0), 8.0, 180.0, 240.0).unwrap())
                } else {
                    Curve::from(create_line_segment(points[i], points[(i + 1) % 6]).unwrap())
                }
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut body = create_taper_extrude(&mut k, &refs, 12.0, 0.0, 3, false).unwrap();
        let edge = body
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                edge_closest_point(&k, &body, e, Vec3::new(15.0, 0.0, 12.0))
                    .unwrap()
                    .closest
                    .distance
                    < 1e-9
            })
            .unwrap();
        fillet_edges(&mut k, &mut body, &[edge], 1.0, 1, 1, 1.0).unwrap();
        let mut radii = Vec::new();
        let mut planes = 0;
        for face in p1::faces(&body, None).unwrap() {
            match body.face(face).unwrap().surface.as_ref().unwrap().kind() {
                SurfaceKind::Plane(_) => planes += 1,
                SurfaceKind::Cone(c) if c.is_cylinder() => {
                    radii.push(c.radius(0.0));
                    if (c.radius(0.0) - 8.0).abs() < 1e-9 {
                        let frame = c.rev().position();
                        assert!((frame.origin().x - 38.0).abs() < 1e-9);
                        assert!(frame.origin().y.abs() < 1e-9);
                        assert!((frame.z_axis().z.abs() - 1.0).abs() < 1e-9);
                    }
                }
                SurfaceKind::BSpline(net) => {
                    // A rational net need not carry an analytic label. Prove the
                    // whole surface, not sampled points, lies on one of the two
                    // cylinders derived from the profile and the round's supports. The wall's
                    // net is continued past its ends, which adds rounding (about 4e-12), so
                    // the proved distance is held to 1e-9, as the radii below are.
                    let wall = Implicit::Cone {
                        origin: Vec3::new(38.0, 0.0, 0.0),
                        axis: Vec3::new(0.0, 0.0, 1.0),
                        radius: 8.0,
                        tan_angle: 0.0,
                    };
                    let round = Implicit::Cone {
                        origin: Vec3::new(0.0, 1.0, 11.0),
                        axis: Vec3::new(1.0, 0.0, 0.0),
                        radius: 1.0,
                        tan_angle: 0.0,
                    };
                    let on = |form: &Implicit| {
                        off_surface_bound(net, form, net)
                            .unwrap()
                            .is_some_and(|off| off < 1e-9)
                    };
                    if on(&wall) {
                        radii.push(8.0);
                    } else {
                        assert!(on(&round), "unexpected fillet surface");
                        radii.push(1.0);
                    }
                }
                other => panic!("unexpected fillet face: {other:?}"),
            }
        }
        radii.sort_by(f64::total_cmp);
        assert_eq!(planes, 7);
        assert_eq!(radii.len(), 2);
        assert!((radii[0] - 1.0).abs() < 1e-9);
        assert!((radii[1] - 8.0).abs() < 1e-9);
        crate::topology::integrity::check(&body).unwrap();
        assert!(is_manifold_solid(&body).unwrap());
        // The volume in closed form: the profile's area (its polygon, by the shoelace
        // formula, plus the radius 8 arc's 60 degree segment, which bulges outwards)
        // times the height 12, less the round. The round takes the corner
        // 0 < y < 1, 11 < z < 12 outside the unit circle about (y, z) = (1, 11), whose
        // area is 1 - pi/4, from x = 0 to the radius 8 wall continued as the same
        // cylinder, x = 38 - sqrt(64 - y^2): 30 (1 - pi/4) up to x = 30, plus the sliver
        // between x = 30 and that wall, integrated below over y (midpoint rule).
        let h = 48.0_f64.sqrt();
        // Vertices (0, 0), (30, 0), (34, -h), (50, -h), (50, 20), (0, 20): the shoelace
        // sum is -30 h + 16 h + 50 (20 + h) + 1000 = 2000 + 36 h.
        let polygon = 1000.0 + 18.0 * h;
        let segment = 32.0 * (std::f64::consts::FRAC_PI_3 - 3.0_f64.sqrt() / 2.0);
        let n = 20_000_i32;
        let sliver: f64 = (0..n)
            .map(|i| {
                let y = (f64::from(i) + 0.5) / f64::from(n);
                let depth = 1.0 - (1.0 - (y - 1.0) * (y - 1.0)).sqrt();
                depth * (8.0 - (64.0 - y * y).sqrt()) / f64::from(n)
            })
            .sum();
        let expected =
            (polygon + segment) * 12.0 - 30.0 * (1.0 - std::f64::consts::FRAC_PI_4) - sliver;
        let after = volume(&k, &mut body);
        assert!(
            (after - expected).abs() <= 1e-6 * expected,
            "{after} vs {expected}"
        );
    }

    fn volume(k: &Kernel, body: &mut Brep) -> f64 {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
        let store = AttributeStore::default();
        let key_of = |_: EntityRef| ObjectKey(0);
        brep_volume(
            k,
            body,
            1e-9,
            &PropertyAttributes {
                store: &store,
                key_of: &key_of,
            },
        )
        .unwrap()
    }

    fn post_foot(k: &mut Kernel) -> (Brep, [EdgeId; 2]) {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::{edge, vertex};

        let plate = create_box(k, Vec3::ZERO, 50.0, 50.0, 4.0).unwrap();
        let post = create_box(k, Vec3::new(0.0, 0.0, 4.0), 10.0, 10.0, 30.0).unwrap();
        let cut = create_box(k, Vec3::new(10.0, 10.0, -1.0), 5.0, 5.0, 6.0).unwrap();
        let joined = boolean_union(k, plate, post).unwrap();
        let body = boolean_difference(k, joined, cut).unwrap();
        let edges = [Vec3::new(10.0, 5.0, 4.0), Vec3::new(5.0, 10.0, 4.0)].map(|at| {
            body.edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    let (Some(a), Some(z)) = edge::start_end_vertices(&body, e).unwrap() else {
                        return false;
                    };
                    let a = vertex::point(&body, a).unwrap();
                    let z = vertex::point(&body, z).unwrap();
                    let midpoint = a + (z - a) * 0.5;
                    (midpoint - at).length() < 1e-9
                })
                .unwrap()
        });
        (body, edges)
    }

    #[test]
    fn joint_post_foot_blends_at_the_limit_in_the_kernel_api() {
        for (section, code, area) in [
            (FilletSurfaceGeneratorType::Linear, 0, 0.5),
            (FilletSurfaceGeneratorType::Circular, 1, 1.0 - PI / 4.0),
        ] {
            for per_edge in [false, true] {
                let mut k = Kernel {
                    fixes: crate::kernel::UpstreamFixes::all(),
                    ..Kernel::default()
                };
                let (mut body, edges) = post_foot(&mut k);
                let blend = |k: &mut Kernel, b: &mut Brep, picks: &[EdgeId], size| {
                    if per_edge {
                        fillet_edges_per_edge(k, b, picks, &[size; 2], &[section; 2], 1, 1.0)
                    } else {
                        fillet_edges(k, b, picks, size, code, 1, 1.0)
                    }
                };
                let limit = 5.0_f64;
                let before = shape(&body);
                let got = blend(&mut k, &mut body, &edges, limit.next_up());
                assert!(
                    matches!(got, Err(SolidError::FilletRefused { fit, .. }) if fit.size == limit),
                    "{section:?}, per_edge={per_edge}: {got:?}",
                );
                assert_eq!(shape(&body), before);

                for size in [limit.next_down(), limit] {
                    let (mut attempt, picks) = post_foot(&mut k);
                    blend(&mut k, &mut attempt, &picks, size).unwrap();
                    assert!(is_manifold_solid(&attempt).unwrap());
                    crate::topology::integrity::check(&attempt).unwrap();
                    let want = 12_900.0 + 20.0 * size * size * area;
                    let got = volume(&k, &mut attempt);
                    assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
                }
            }
        }
    }

    #[test]
    fn joint_post_foot_blends_through_a_direct_session() {
        use crate::blend::blend_corner::TurnChoice;
        use crate::geom::attribute::{ids, Attribute, Behavior};

        let mut failed = Vec::new();
        for (code, area, turn) in [
            (0, 0.5, TurnChoice::Mitre),
            (1, 1.0 - PI / 4.0, TurnChoice::Mitre),
            (0, 0.5, TurnChoice::Auto),
            (1, 1.0 - PI / 4.0, TurnChoice::Auto),
        ] {
            let mut k = Kernel {
                fixes: crate::kernel::UpstreamFixes::all(),
                ..Kernel::default()
            };
            let (mut body, edges) = post_foot(&mut k);
            let mark = ids::USER_1;
            let bottom = body
                .face_list()
                .iter()
                .copied()
                .find(|&face| {
                    let surface = crate::topology::face::p2::surface(&body, face)
                        .unwrap()
                        .unwrap();
                    let crate::surface::surface::SurfaceKind::Plane(plane) = surface.kind() else {
                        return false;
                    };
                    let (origin, normal, _) = plane.is_planar();
                    origin.z == 0.0 && normal.z.abs() == 1.0
                })
                .unwrap();
            body.add_attribute(
                EntityRef::Face(bottom),
                Attribute::new(mark, Behavior::Copy),
            )
            .unwrap();
            let result = {
                let mut session = FilletSession::new(&mut k, &mut body).unwrap();
                session.set_turns(turn);
                session
                    .prepare_constant_radius_edges(&mut k, &edges, 5.0, code, 1, 1.0)
                    .unwrap();
                session.do_fillet(&mut k)
            };
            if let Err(error) = result {
                failed.push((code, turn, error));
                continue;
            }
            stitch_and_orient(&mut k, &mut body, &StitchAndOrientOptions::default()).unwrap();
            body.refresh_cached_topology();
            assert!(is_manifold_solid(&body).unwrap());
            crate::topology::integrity::check(&body).unwrap();
            let retained: usize = body
                .face_list()
                .iter()
                .map(|&face| {
                    body.entity_attributes(EntityRef::Face(face))
                        .into_iter()
                        .filter(|(_, a)| a.attribute_id() == mark)
                        .count()
                })
                .sum();
            assert_eq!(
                retained, 1,
                "the application attribute survives the session hand-back"
            );
            let want = 12_900.0 + 500.0 * area;
            let got = volume(&k, &mut body);
            assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn post_foot_log_rolls_back_when_cancelled_after_both_groups_finish() {
        use crate::blend::definition_check::BlendFaceLog;
        use crate::kernel::CancelToken;

        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (mut body, edges) = post_foot(&mut k);
        let shape_before = shape(&body);
        let log_before = BlendFaceLog {
            sessions: vec![Vec::new()],
        };
        k.blend_face_log = Some(log_before.clone());
        let stop = CancelToken::new();
        k.set_cancel_token(stop.clone());

        let result = keeping_a_solid_closed(&mut k, &mut body, |k, body| {
            {
                let mut session = FilletSession::new(k, body)?;
                session.prepare_constant_radius_edges(k, &edges, 5.0, 1, 1, 1.0)?;
                session.do_fillet(k)?;
            }
            assert_eq!(k.blend_face_log.as_ref().unwrap().sessions.len(), 3);
            assert_ne!(shape(body), shape_before);
            stop.cancel();
            Ok(())
        });
        assert!(
            matches!(result, Err(SolidError::Cancelled { .. })),
            "{result:?}"
        );
        assert_eq!(shape(&body), shape_before);
        assert_eq!(k.blend_face_log, Some(log_before));
    }

    #[test]
    fn a_shorter_lifted_rail_trim_does_not_certify_the_nominal_size() {
        use crate::blend::blend_corner::separate_ends::{plan, SectionKind, SeparateEndPlan};
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::math::Point3;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::surface::surface::{Surface, SurfaceKind};
        use crate::topology::edgeuse::p1 as eu1;
        use crate::topology::face::p2 as face2;
        use crate::topology::{edge, vertex};

        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (mut b, edges) = post_foot(&mut k);
        let corner = Vec3::new(10.0, 10.0, 4.0);
        let end = Vec3::new(15.0, 10.0, 4.0);
        let rail = b
            .edge_list()
            .iter()
            .copied()
            .find(|&edge_id| {
                let (Some(a), Some(z)) = edge::start_end_vertices(&b, edge_id).unwrap() else {
                    return false;
                };
                let [a, z] = [a, z].map(|v| vertex::point(&b, v).unwrap());
                (a == corner && z == end) || (z == corner && a == end)
            })
            .unwrap();
        let (Some(a), Some(z)) = edge::start_end_vertices(&b, rail).unwrap() else {
            panic!("two rail vertices");
        };
        let points = [a, z].map(|v| vertex::point(&b, v).unwrap());
        let delta = edge::tolerance(&b, rail)
            .unwrap()
            .min(vertex::tolerance(&b, a).unwrap())
            .min(vertex::tolerance(&b, z).unwrap())
            / 4.0;
        assert!(delta > 0.0 && end.x - delta < end.x);
        let eu = edge::edgeuses(&b, rail, None, None)
            .unwrap()
            .into_iter()
            .find(|&eu| {
                eu1::face(&b, eu).unwrap().is_some_and(|face| {
                    matches!(face2::surface(&b, face).unwrap().map(Surface::kind),
                    Some(SurfaceKind::Plane(plane)) if plane.position().z_axis().z.abs() == 1.0)
                })
            })
            .unwrap();
        let face = eu1::face(&b, eu).unwrap().unwrap();
        let Some(SurfaceKind::Plane(plane)) = face2::surface(&b, face).unwrap().map(Surface::kind)
        else {
            panic!("planar floor");
        };
        let interval = edge::interval(&b, rail).unwrap();
        let trims = [end.x - delta, end.x.next_down()].map(|end_x| {
            let [a, z] = points.map(|point| {
                let moved = if point == end {
                    Vec3::new(end_x, point.y, point.z)
                } else {
                    point
                };
                let uv = plane.project_point_to_uv_domain(moved);
                Point3::new(uv.x, uv.y, 0.0)
            });
            let span = z - a;
            let direction = span / span.length();
            let scale = span.length() / interval.length();
            Curve::from(Line::from_parts(
                BSplineCurve::new(2),
                a - interval.min() * scale * direction,
                direction,
                interval,
                scale,
                false,
            ))
        });
        let owner = eu1::uv_trim_curve(&b, eu).unwrap().1.unwrap();
        for kind in [SectionKind::Chamfer, SectionKind::Round] {
            assert!(matches!(
                plan(&k, &mut b, &edges, &[5.0], kind).unwrap(),
                SeparateEndPlan::Ends(_)
            ));
        }
        for trim in trims {
            b.edgeuse_mut(owner).unwrap().uv_trim_curve = Some(trim);
            for kind in [SectionKind::Chamfer, SectionKind::Round] {
                assert!(!matches!(
                    plan(&k, &mut b, &edges, &[5.0], kind).unwrap(),
                    SeparateEndPlan::Ends(_)
                ));
                assert!(!matches!(
                    plan(&k, &mut b, &edges, &[6.0], kind).unwrap(),
                    SeparateEndPlan::Limited { size: 5.0, .. }
                ));
            }
        }
    }

    #[test]
    fn missing_uv_can_be_proved_without_committing_it_and_displaced_uv_cannot() {
        use crate::blend::blend_corner::separate_ends::{plan, SectionKind, SeparateEndPlan};
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::math::Point3;
        use crate::surface::surface::{Surface, SurfaceKind};
        use crate::topology::edgeuse::p1 as edgeuse;
        use crate::topology::face::{p2 as face, p4 as face_uses};
        use crate::topology::{edge, vertex};

        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (mut body, edges) = post_foot(&mut k);
        assert!(matches!(
            plan(&k, &mut body, &edges, &[6.0], SectionKind::Chamfer).unwrap(),
            SeparateEndPlan::Limited { size: 5.0, .. },
        ));
        let b = &mut body;
        let [edge_id, _] = edges;
        let displacement = Vec3::new(1e-6, 0.0, 0.0);
        let (Some(start), Some(end)) = edge::start_end_vertices(b, edge_id).unwrap() else {
            panic!("the selected line has two vertices");
        };
        let vertices = [start, end];
        let points = vertices.map(|v| vertex::point(b, v).unwrap());
        assert!(vertices
            .into_iter()
            .all(|v| vertex::tolerance(b, v).unwrap() > displacement.x));

        let floor = edge::faces(b, edge_id, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    face::surface(b, f).unwrap().map(Surface::kind),
                    Some(SurfaceKind::Plane(p))
                        if p.position().origin().z == 4.0 && p.position().z_axis().z.abs() == 1.0
                )
            })
            .expect("the floor beside the selected foot edge");
        let occurrence = face_uses::upward_edgeuses(b, floor, false, None)
            .unwrap()
            .into_iter()
            .find(|&eu| edgeuse::edge(b, eu).unwrap() == Some(edge_id))
            .expect("the selected edge on the floor");
        let (Some(_), Some(owner)) = edgeuse::uv_trim_curve(b, occurrence).unwrap() else {
            panic!("the selected occurrence has a pcurve");
        };
        // Uncached trims are generated by the usual planar drop on the proof
        // copy. The 6 mm refusal must not populate the caller's missing curve.
        b.edgeuse_mut(owner).unwrap().uv_trim_curve = None;
        assert!(edgeuse::uv_trim_curve(b, occurrence).unwrap().0.is_none());
        let before = shape(b);
        let zones = [
            edge::tolerance(b, edge_id).unwrap(),
            vertex::tolerance(b, start).unwrap(),
            vertex::tolerance(b, end).unwrap(),
        ];
        assert!(matches!(
            plan(&k, b, &edges, &[6.0], SectionKind::Chamfer).unwrap(),
            SeparateEndPlan::Limited { size: 5.0, .. },
        ));
        assert!(edgeuse::uv_trim_curve(b, occurrence).unwrap().0.is_none());
        assert_eq!(shape(b), before);
        assert_eq!(
            zones,
            [
                edge::tolerance(b, edge_id).unwrap(),
                vertex::tolerance(b, start).unwrap(),
                vertex::tolerance(b, end).unwrap()
            ]
        );

        let Some(SurfaceKind::Plane(plane)) = face::surface(b, floor).unwrap().map(Surface::kind)
        else {
            panic!("the floor's plane");
        };
        let [a, z] = points.map(|p| plane.project_point_to_uv_domain(p + displacement));
        let shifted = Line::from_points(Point3::new(a.x, a.y, 0.0), Point3::new(z.x, z.y, 0.0), 2);
        // Keep the existing topology, vertices, 3D edge and tolerances.
        b.edgeuse_mut(owner).unwrap().uv_trim_curve = Some(Curve::from(shifted));
        for size in [4.2, 5.0, 6.0] {
            assert!(matches!(
                plan(&k, b, &edges, &[size], SectionKind::Chamfer).unwrap(),
                SeparateEndPlan::NotApplicable,
            ));
        }
    }

    #[test]
    fn issue_1421_all_edge_fillet_leaves_the_cached_topology_current() {
        const RADIUS: f64 = 3.0;
        let mut k = Kernel::default();
        let mut body = sized_box(&mut k, 600.0, 400.0, 18.0);
        let edges = p1::edges(&body, None).unwrap();
        fillet_edges(&mut k, &mut body, &edges, RADIUS, 1, 1, 1.0).unwrap();
        // Immediately, with no caller refresh: the port's cached face, loop and shell
        // fields have to agree with the use links the fillet rewired.
        crate::topology::integrity::check(&body).unwrap();
        assert_eq!(p1::faces(&body, None).unwrap().len(), 26);
        assert_eq!(p1::edges(&body, None).unwrap().len(), 48);
        assert_eq!(p1::vertices(&body, None).unwrap().len(), 24);
        assert!(is_manifold_solid(&body).unwrap());
        // The rounded box is its inner box grown by the radius ball: the inner box, six
        // face slabs, twelve quarter cylinders and eight sphere octants.
        let [a, b, c] = [
            600.0 - 2.0 * RADIUS,
            400.0 - 2.0 * RADIUS,
            18.0 - 2.0 * RADIUS,
        ];
        let want = a * b * c
            + 2.0 * (a * b + b * c + c * a) * RADIUS
            + PI * (a + b + c) * RADIUS * RADIUS
            + 4.0 / 3.0 * PI * RADIUS * RADIUS * RADIUS;
        let got = volume(&k, &mut body);
        assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
    }

    #[test]
    fn every_fillet_entry_point_leaves_the_cached_topology_current() {
        fn check_entry(name: &str, fillet: impl FnOnce(&mut Kernel, &mut Brep)) {
            let mut k = Kernel::default();
            let mut body = boxed(&mut k);
            fillet(&mut k, &mut body);
            if let Err(error) = crate::topology::integrity::check(&body) {
                panic!("{name}: {error:?}");
            }
        }
        check_entry("fillet_edges", |k, body| {
            let edges = p1::edges(body, None).unwrap();
            fillet_edges(k, body, &edges[..1], 0.5, 1, 1, 1.0).unwrap();
        });
        check_entry("fillet_edges_per_edge", |k, body| {
            let edges = p1::edges(body, None).unwrap();
            fillet_edges_per_edge(
                k,
                body,
                &edges[..1],
                &[0.5],
                &[FilletSurfaceGeneratorType::Circular],
                1,
                1.0,
            )
            .unwrap();
        });
        check_entry("variable_radius_fillet", |k, body| {
            let edges = p1::edges(body, None).unwrap();
            variable_radius_fillet(k, body, &edges[..1], 0.5, 2.0, 1, 1).unwrap();
        });
        check_entry("circular_fillet", |k, body| {
            circular_fillet(k, body, 0.5).unwrap();
        });
        check_entry("chamfer_fillet", |k, body| {
            chamfer_fillet(k, body, 0.5).unwrap();
        });
        check_entry("set_bevel_corners", |k, body| {
            let edges = p1::edges(body, None).unwrap();
            let vertices = p1::vertices(body, None).unwrap();
            set_bevel_corners(k, body, &edges, 0.5, &vertices).unwrap();
        });
    }

    fn bilinear_surface(corners: &[[f64; 3]; 4]) -> Surface {
        Surface::from(
            crate::nurbs::b_spline_surface::BSplineSurface::create_bilinear_surface(
                Vec3::from(corners[0]),
                Vec3::from(corners[1]),
                Vec3::from(corners[2]),
                Vec3::from(corners[3]),
            )
            .unwrap(),
        )
    }

    fn sheet(k: &mut Kernel, surfaces: &[&Surface]) -> (Brep, Vec<FaceId>) {
        let mut body = crate::topology::brep::p3::new_brep(
            k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let mut faces = Vec::new();
        for surface in surfaces {
            faces.push(create_face_from_surface(k, &mut body, surface).unwrap());
        }
        (body, faces)
    }

    const FIRST_SURFACE: [[f64; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [10.0, 10.0, 0.0],
    ];
    const SECOND_SURFACE: [[f64; 3]; 4] = [
        [5.0, 0.0, -5.0],
        [5.0, 0.0, 5.0],
        [5.0, 10.0, -5.0],
        [5.0, 10.0, 5.0],
    ];
    const ADJACENT_SURFACE: [[f64; 3]; 4] = [
        [10.0, 0.0, 0.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 0.0],
        [10.0, 10.0, 10.0],
    ];

    #[test]
    fn surface_surface_fillet_leaves_the_caller_and_result_cached_topology_current() {
        let mut k = Kernel::default();
        let first = bilinear_surface(&FIRST_SURFACE);
        let second = bilinear_surface(&SECOND_SURFACE);
        let (mut body, faces) = sheet(&mut k, &[&first, &second]);
        let fillet = surface_surface_fillet(
            &mut k,
            FilletSurfaceArg::Face {
                body: &mut body,
                face: faces[0],
            },
            FilletSurfaceArg::FirstBodyFace(faces[1]),
            2.0,
            2.0,
            0.01,
            0,
            false,
            false,
        )
        .unwrap()
        .unwrap();
        // Both the borrowed body the rails merged into and the returned B-rep.
        crate::topology::integrity::check(&fillet).unwrap();
        crate::topology::integrity::check(&body).unwrap();
        assert_eq!(p1::faces(&body, None).unwrap().len(), 4);

        // Free surfaces have only the returned B-rep to finalize.
        let mut k = Kernel::default();
        let first = bilinear_surface(&FIRST_SURFACE);
        let second = bilinear_surface(&SECOND_SURFACE);
        let fillet = surface_surface_fillet(
            &mut k,
            FilletSurfaceArg::Free(&first),
            FilletSurfaceArg::Free(&second),
            2.0,
            2.0,
            0.01,
            0,
            false,
            false,
        )
        .unwrap()
        .unwrap();
        crate::topology::integrity::check(&fillet).unwrap();
    }

    #[test]
    fn surface_surface_fillet_error_propagates_and_finalizes_the_caller_topology() {
        let mut k = Kernel::default();
        let first = bilinear_surface(&FIRST_SURFACE);
        let second = bilinear_surface(&ADJACENT_SURFACE);
        let (mut body, faces) = sheet(&mut k, &[&first, &second]);
        let before = shape(&body);
        let result = surface_surface_fillet(
            &mut k,
            FilletSurfaceArg::Face {
                body: &mut body,
                face: faces[0],
            },
            FilletSurfaceArg::FirstBodyFace(faces[1]),
            0.001,
            0.001,
            0.01,
            2,
            false,
            false,
        );
        // The executive's own error, not a finalization error.
        assert!(matches!(
            result,
            Err(ref e) if e.upstream_status() == Some(crate::error::SM_ERR)
        ));
        crate::topology::integrity::check(&body).unwrap();
        assert_eq!(p1::faces(&body, None).unwrap().len(), 2);
        assert_eq!(shape(&body), before);
    }

    /// A rail merged into a surface/surface fillet's second base B-rep is given no grid
    /// contact query: the query is taken against the target before the second base takes
    /// its place, and names the solver's grid end, which only the tangent-grid step of the
    /// edge rounds' corners sets. A surface/surface solver has no edge, and its session
    /// runs no such step, so none has a grid end. Each base, split by its own rail, stays
    /// valid.
    #[test]
    fn a_surface_surface_fillet_into_a_second_base_names_no_grid_vertex() {
        let mut k = Kernel::default();
        let first = bilinear_surface(&FIRST_SURFACE);
        let second = bilinear_surface(&SECOND_SURFACE);
        let (mut body1, faces1) = sheet(&mut k, &[&first]);
        let (mut body2, faces2) = sheet(&mut k, &[&second]);
        let options = SurfaceFilletOptions {
            xsect_type: 0,
            xsect_accuracy: 0.1,
            trim_type: BoundaryTrimmingType::Maximal,
            base_trim_type: 0,
            mirror: false,
            complement: false,
        };
        let grid_ends = {
            let mut session =
                FilletSession::with_second_base(&mut k, &mut body1, Some(&mut body2)).unwrap();
            let made = session
                .surface_surface_fillet(&mut k, [faces1[0], faces2[0]], 2.0, 2.0, 0.01, &options)
                .unwrap();
            assert!(made, "fixture: the offsets of the two planes meet");
            (0..)
                .map_while(|i| session.solver(FilletSolverId(i)).ok())
                .map(|solver| solver.base().grid_end)
                .collect::<Vec<_>>()
        };
        assert!(!grid_ends.is_empty(), "fixture: a surface/surface solver");
        assert!(grid_ends.iter().all(Option::is_none), "{grid_ends:?}");
        for body in [&mut body1, &mut body2] {
            body.refresh_cached_topology();
            crate::topology::integrity::check(body).unwrap();
            assert_eq!(p1::faces(body, None).unwrap().len(), 2);
        }
    }

    #[test]
    fn a_failed_variable_radius_fillet_keeps_its_error_and_a_current_body() {
        let mut k = Kernel::default();
        let mut body = boxed(&mut k);
        let edge = p1::edges(&body, None).unwrap()[0];
        let result = variable_radius_fillet(&mut k, &mut body, &[edge], 0.5, 30.0, 1, 1);
        assert!(matches!(
            result,
            Err(ref e) if e.upstream_status() == Some(crate::error::SM_ERR)
        ));
        crate::topology::integrity::check(&body).unwrap();
        assert_eq!(p1::faces(&body, None).unwrap().len(), 6);
    }
}
