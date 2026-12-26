//! Stage S2 of the unified shell, offset, and thicken construction: S1 sheet preparation,
//! per-edge mitres, per-vertex mitre graphs, closedness verification, and
//! [`build_raw_offset_surface`] producing the closed oriented raw offset surface `Σ`.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2).
//!
//! | Rust                         | Upstream |
//! |------------------------------|----------|
//! | [`OffsetSpec`]               | none (unified specification for shell, thicken, solid offset, per-face) |
//! | [`RawOffsetSurface`]         | none (closed, oriented raw offset surface `Σ` feeding Stage S3) |
//! | [`sheets`]                   | none (S1 sheet preparation: exact analytics, inverted swallowtails, certified nets) |
//! | [`edges`]                    | none (S2 per-edge classification, SSI mitres, certified offsets, ruled step walls)  |
//! | [`vertices`]                 | none (S2 per-vertex rank-1/rank-2/k=3/k>=4 mitre graph solver)                     |
//! | `corners`                    | none (thicken lamina corners whose rails meet the mitre apart, #32027)            |
//! | [`verify`]                   | none (certified closedness check using [`crate::offset::curve_on_surfaces`])        |
//! | [`build_raw_offset_surface`] | none (closes `Σ` and certifies `∂Σ = 0` via [`verify::verify_closed`])            |
//!
//! **Series layout (`#13827`):**
//! - Part (a) (landed in #28109): S2 core types, [`sheets`], and certified [`verify`].
//! - Part (b) (landed in #31247): pure per-edge mitre classification, SSI mitres, certified
//!   tangent offsets, and unified ruled step walls ([`edges`]).
//! - Part (c) (this PR): per-vertex mitre graphs ([`vertices`]) and [`build_raw_offset_surface`]
//!   assembling and self-certifying `Σ`.
//! - Follow-up wiring PR: Stages S3–S5 (arrangement, winding-number cavity rule, extraction)
//!   switching [`crate::offset::offset_executive::p1::OffsetExecutive`] onto this pipeline and
//!   deleting the executive's legacy mitre, step-wall, and vertex-cap code so one
//!   implementation remains.
//!
//! Deviations: not upstream. Pure data shapes and functions with no executive state, no
//! global or thread-local state, deterministic `BTreeMap`/`Vec` ordering, and cancellation
//! polled inside loops.

mod corners;
pub mod edges;
pub mod sheets;
pub mod verify;
pub mod vertices;

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::curve::curve::{Curve, CurveKind};
use solidcore_kernel::curve::ellipse::{Ellipse, EllipseOptions};
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{
    ErrorKind, Failure, Result, SolidError, SM_ERR, SM_ERR_INVALID_INPUT,
};
use solidcore_kernel::geom::axis2_placement::Axis2Placement;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::geom_utility::p2::ContinuityType;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{det, EFF_ZERO_SQRT, PI};
use solidcore_kernel::nurbs::b_spline_curve::p1::BSplineCurve;
use solidcore_kernel::nurbs::crv_adv::p1::CurveEnd;
use solidcore_kernel::nurbs::crv_fit::p1::ParamMethod;
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::offset::construction::sheets::SheetClass;
use solidcore_kernel::surface::sphere::{Sphere, SphereOptions};
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::{
    edge, edgeuse::p1 as eu1, loopuse, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId,
};

use crate::offset::curve_on_surfaces::curve_on_surfaces;

use self::edges::{
    build_step_wall_surface, classify_edge_pair, edge_pair_convexity, edgeuse_vertices,
    eval_binormal_along_eu, expected_edge_midpoint, expected_edge_point, is_lamina_edge,
    offset_edge_curve, orient_trimmed_curve, select_curve_for_endpoints, sharp_edge_tangent_line,
    sharp_mitre_curves, trim_curve_between_points, StepWallSurface,
};
use self::sheets::{build_offset_sheets, PreparedSheet, SheetPlan};
use self::verify::surface_for_incidence_proof;
use self::vertices::solve_vertex_mitre_with_convexity;

pub use self::verify::{ClosednessDefect, ClosednessReport};

/// Dense index of a trimmed sheet inside [`RawOffsetSurface::sheets`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SheetId(pub usize);

/// Dense index of a mitre edge inside [`RawOffsetSurface::edges`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MitreEdgeId(pub usize);

/// Dense index of a mitre vertex inside [`RawOffsetSurface::vertices`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MitreVertexId(pub usize);

/// Which copy of an input face a sheet represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SheetSide {
    /// Primary side (all faces of a shell or solid offset, and the `max(d1, d2)` side of thicken).
    Forward,
    /// Opposite side (`min(d1, d2)` side of a two-sided thicken, oriented outward).
    Reversed,
}

/// How each face of the input B-rep is displaced for Stage S2 (§1.1, §1.5).
#[derive(Debug, Clone)]
pub enum OffsetSpec {
    /// Shell a solid by `thickness` (negative inward, positive outward); `open_faces`
    /// stay at displacement `0`.
    Shell {
        /// Signed displacement of non-open faces along their outward normals.
        thickness: f64,
        /// Input faces kept at displacement `0` (opened by the shell).
        open_faces: BTreeSet<FaceId>,
    },
    /// Thicken a sheet body between signed displacements `d1` and `d2` along its face
    /// normals (`d1 < d2` or `d2 < d1`), closing all lamina boundaries with unified step walls.
    Thicken {
        /// First signed displacement along the sheet's face normals.
        d1: f64,
        /// Second signed displacement along the sheet's face normals.
        d2: f64,
    },
    /// Offset every face of a solid by the same signed `distance`.
    SolidOffset {
        /// Signed displacement along every face's outward normal.
        distance: f64,
    },
    /// General per-face signed displacement (unlisted faces stay at `0`).
    PerFace {
        /// Signed displacement per input face along its outward normal.
        displacements: BTreeMap<FaceId, f64>,
    },
}

/// Pure options controlling Stage S2 sheet preparation and mitre tolerances.
#[derive(Debug, Clone, Copy)]
pub struct MitreOptions {
    /// Angular threshold (radians) below which two faces meeting at an edge are classified
    /// as tangent.
    pub tangency_tol_rad: f64,
    /// SSI tracer step-angle limit (radians) passed to surface-surface intersection.
    /// This controls marching step curvature during tracing, not a tangency or mitre tolerance.
    pub ssi_angle_tol_rad: f64,
}

impl Default for MitreOptions {
    fn default() -> Self {
        Self {
            tangency_tol_rad: 1e-3,
            ssi_angle_tol_rad: 20.0 * PI / 180.0,
        }
    }
}

/// Role of a [`TrimmedSheet`] inside [`RawOffsetSurface`].
#[derive(Debug, Clone, PartialEq)]
pub enum SheetRole {
    /// Exact analytic or S1-certified offset of an input face.
    OffsetFace {
        /// Original face in the input B-rep.
        source: FaceId,
        /// Signed displacement applied along the face's outward normal.
        displacement: f64,
        /// S1 regularity class (`Regular` or `Inverted` swallowtail; `Spine` faces are dropped).
        class: SheetClass,
        /// Which side copy this sheet represents (`Forward` or `Reversed`).
        side: SheetSide,
    },
    /// Unified step wall bridging two displacements across a tangent edge (open-face step
    /// D1/D2) or a free lamina edge (thicken side wall).
    StepWall {
        /// Input edge whose offset rails bound this step wall.
        edge: EdgeId,
        /// Displacement of the `from` rail.
        from_displacement: f64,
        /// Displacement of the `to` rail.
        to_displacement: f64,
    },
    /// Step closing a thicken's lamina corner where the two faces' free-edge rails meet their
    /// shared mitre at two points (#32027): bounded by the two walls' end rulings and the
    /// free mitre segment of the face reaching further (on each side that splits).
    CornerStep {
        /// Input vertex where the free edges meet the sharp edge.
        vertex: VertexId,
    },
    /// Spherical cap closing an outward-offset cone or sphere apex.
    ApexCap {
        /// Input apex vertex.
        vertex: VertexId,
        /// Radius of the cap sphere (`|d|`).
        radius: f64,
    },
}

/// Traversal sense of a [`MitreEdge`] inside a [`MitreLoop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeDirection {
    /// Traversed from `MitreEdge::start` to `MitreEdge::end`.
    Forward,
    /// Traversed from `MitreEdge::end` to `MitreEdge::start`.
    Reversed,
}

impl EdgeDirection {
    /// Opposite traversal direction.
    #[must_use]
    pub const fn flip(self) -> Self {
        match self {
            Self::Forward => Self::Reversed,
            Self::Reversed => Self::Forward,
        }
    }
}

/// An oriented reference to a [`MitreEdge`] in a sheet boundary loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrientedEdge {
    /// Referenced mitre edge.
    pub edge: MitreEdgeId,
    /// Traversal direction around the sheet loop.
    pub direction: EdgeDirection,
}

/// A closed loop of oriented mitre edges bounding a [`TrimmedSheet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MitreLoop {
    /// Ordered oriented edges forming a closed cycle (`curr.end == next.start`).
    pub edges: Vec<OrientedEdge>,
    /// True for the outer boundary loop, false for inner hole loops.
    pub is_outer: bool,
}

/// One oriented trimmed sheet of the closed raw offset surface `Σ`.
#[derive(Debug, Clone)]
pub struct TrimmedSheet {
    /// Dense id of this sheet.
    pub id: SheetId,
    /// Provenance and role of this sheet.
    pub role: SheetRole,
    /// Surface geometry (exact analytic, certified B-spline offset, or ruled step wall).
    pub surface: Surface,
    /// Natural UV domain of `surface`.
    pub uv_domain: Extent2d,
    /// Geometric surface tolerance `τ_f` (`0.0` for exact analytics, certified bound for B-splines).
    pub tolerance: f64,
    /// Whether the sheet's outward normal in `Σ` is opposite to `surface`'s natural normal.
    pub outward_reversed: bool,
    /// Trimming boundary loops of this sheet in `Σ`.
    pub loops: Vec<MitreLoop>,
}

/// Classification of a [`MitreEdge`] in `Σ`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MitreKind {
    /// Sharp edge solved by surface-surface intersection of the two incident offset sheets.
    Sharp,
    /// Tangent edge with equal displacement: exact offset image `e + d n` on both sheets.
    TangentSame,
    /// Edge belonging to a unified step wall (rail or corner ruling).
    StepWall,
    /// Sharp SSI edge directly mating two surviving neighbours across a collapsed `Spine` face.
    AcrossSpine,
    /// Connecting edge minted by a `k >= 4` local vertex mitre graph split.
    VertexGraph,
    /// Periodic surface seam edge (both sides belong to the same sheet).
    Seam,
    /// Boundary edge of an outward cone/sphere apex cap.
    ApexCap,
    /// Free mitre segment of a split thicken lamina corner, between the face reaching further
    /// and the corner step (#32027).
    CornerStep,
}

/// One trimmed 3D curve edge of the closed raw offset surface `Σ`.
#[derive(Debug, Clone)]
pub struct MitreEdge {
    /// Dense id of this edge.
    pub id: MitreEdgeId,
    /// Geometric classification of this edge.
    pub kind: MitreKind,
    /// 3D curve geometry of the edge (oriented from `start` to `end`).
    pub curve_3d: Curve,
    /// Parameter interval of `curve_3d` matching `[start, end]`.
    pub interval: Extent1d,
    /// Start vertex (`curve_3d(interval.min())`).
    pub start: MitreVertexId,
    /// End vertex (`curve_3d(interval.max())`).
    pub end: MitreVertexId,
    /// Geometric tolerance `τ_e` carried by this edge.
    pub tolerance: f64,
}

impl MitreEdge {
    /// The edge's `(from, to)` vertices as `direction` takes it.
    #[must_use]
    pub const fn ends(&self, direction: EdgeDirection) -> (MitreVertexId, MitreVertexId) {
        match direction {
            EdgeDirection::Forward => (self.start, self.end),
            EdgeDirection::Reversed => (self.end, self.start),
        }
    }
}

/// Provenance of a [`MitreVertex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertexProvenance {
    /// Offset image of an input vertex (possibly one vertex of a `k >= 4` split graph).
    InputVertex(VertexId),
    /// Corner created at the end of a step-wall ruling.
    StepCorner(VertexId),
    /// Synthetic seam vertex on a closed curve without an input vertex.
    ClosedCurveSeam,
}

/// One vertex of the raw offset surface `Σ`.
#[derive(Debug, Clone)]
pub struct MitreVertex {
    /// Dense id of this vertex.
    pub id: MitreVertexId,
    /// 3D coordinates of this vertex.
    pub point: Point3,
    /// Geometric tolerance `τ_v` carried by this vertex.
    pub tolerance: f64,
    /// Origin of this vertex.
    pub provenance: VertexProvenance,
}

/// Stage S2 output: the closed, oriented (possibly self-intersecting) raw offset surface `Σ`
/// ready for Stage S3 (arrangement).
#[derive(Debug, Clone)]
pub struct RawOffsetSurface {
    /// Tolerance inherited from the input B-rep (invariants §8.6).
    pub tolerance: f64,
    /// Oriented trimmed sheets forming `Σ` (offset faces, step walls, and apex caps).
    pub sheets: Vec<TrimmedSheet>,
    /// Trimmed mitre edges forming the 1-skeleton of `Σ`.
    pub edges: Vec<MitreEdge>,
    /// Vertices forming the 0-skeleton of `Σ`.
    pub vertices: Vec<MitreVertex>,
    /// Input `(face, side)` pairs classified as [`SheetClass::Spine`] (`|r + d| < tol`) and
    /// omitted from `Σ`.
    pub dropped_spines: Vec<(FaceId, SheetSide)>,
    /// Lamina corners (tangency-labs/solidcraft#32027) the convention (α) could not solve,
    /// solved by the vertex graph instead (the construction's path before the convention), each
    /// with its cause. Empty where every lamina corner was solved by the convention.
    pub vertex_graph_corners: Vec<VertexGraphCorner>,
    /// A thicken's unmoved sheets whose extension failed, so they keep their face's own domain
    /// (an aid to the proof only, tangency-labs/solidcraft#32027): each with the failure's
    /// kind and the operation it came from, for a gap on such a sheet to name as its cause.
    pub unextended: Vec<(FaceId, SheetSide, ErrorKind, &'static str)>,
}

/// A lamina corner solved by the vertex graph because the convention (α) could not solve it
/// (tangency-labs/solidcraft#32027).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexGraphCorner {
    /// The input vertex at the corner.
    pub vertex: VertexId,
    /// Why the convention did not solve it: a rail that misses the other face's offset
    /// ([`OffsetFailure::FacesApart`]), crossings no one mitre branch holds or that cannot be
    /// ordered ([`OffsetFailure::NotCertified`]), or the corner's parts missing
    /// ([`OffsetFailure::Defect`]).
    pub cause: OffsetFailure,
}

impl RawOffsetSurface {
    /// Verifies that `Σ` is closed (`∂Σ = 0`: every mitre edge used once forward and once
    /// reversed, every loop chained end-to-end, no dangling references) and geometrically
    /// certified (edge endpoints within `τ_e + τ_v` and every edge proved on both incident
    /// sheets within `τ_e + τ_f` via [`crate::offset::curve_on_surfaces`]).
    ///
    /// # Errors
    ///
    /// Propagates kernel cancellation or curve/surface evaluation errors.
    pub fn verify_closed(&self, k: &Kernel) -> Result<ClosednessReport> {
        verify::verify_closed(k, self)
    }
}

/// The operation S2's own failures name (the joined sheet offset names a lamina corner's cause
/// by it too).
pub(super) const OP: &str = "offset::construction::mitres";

#[track_caller]
fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

/// Extends exact analytic [`CurveKind::Line`] segments by `reach` at both ends and promotes
/// partial circular arcs to full `0..360°` circles so candidate curves reach shifted corner
/// vertices prior to [`select_curve_for_endpoints`] and [`trim_curve_between_points`].
#[allow(clippy::too_many_arguments)]
fn trim_or_extend_step_rail(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    p_start: Point3,
    p_end: Point3,
    expected_mid: Point3,
    sheet: Option<&PreparedSheet>,
    rail_tol: f64,
) -> Result<(Curve, Extent1d, f64)> {
    let (trimmed, trimmed_ivl) =
        trim_curve_between_points(k, curve, ivl, p_start, p_end, Some(expected_mid), rail_tol)?;
    let c0 = trimmed.evaluate_point(k, trimmed_ivl.min())?;
    let c1 = trimmed.evaluate_point(k, trimmed_ivl.max())?;
    let need_start = c0.distance(p_start) > rail_tol;
    let need_end = c1.distance(p_end) > rail_tol;
    if !need_start && !need_end {
        return Ok((trimmed, trimmed_ivl, rail_tol));
    }
    let Some(sh) = sheet else {
        return Ok((trimmed, trimmed_ivl, rail_tol));
    };
    if !matches!(trimmed.kind(), CurveKind::BSpline(_)) {
        let reach = c0.distance(p_start).max(c1.distance(p_end)) * 2.0 + 1.0;
        let (ext, ext_ivl) = extend_offset_candidate(k, &trimmed, trimmed_ivl, reach)?;
        let (re_c, re_ivl) = trim_curve_between_points(
            k,
            &ext,
            ext_ivl,
            p_start,
            p_end,
            Some(expected_mid),
            rail_tol,
        )?;
        let rc0 = re_c.evaluate_point(k, re_ivl.min())?;
        let rc1 = re_c.evaluate_point(k, re_ivl.max())?;
        if rc0.distance(p_start) <= rail_tol && rc1.distance(p_end) <= rail_tol {
            let proof = surface_for_incidence_proof(k, &sh.extended_surface)?
                .unwrap_or_else(|| sh.extended_surface.clone());
            if curve_on_surfaces(k, &re_c, re_ivl, [&proof, &proof], rail_tol)? {
                return Ok((re_c, re_ivl, rail_tol));
            }
        }
        return Ok((trimmed, trimmed_ivl, rail_tol));
    }

    let surf = &sh.extended_surface;
    let proof = surface_for_incidence_proof(k, surf)?.unwrap_or_else(|| surf.clone());
    let eval_surf = if surf.offset_definition().is_some() {
        &proof
    } else {
        surf
    };
    let dom = eval_surf.natural_uv_domain_with_nurb(k)?;
    let solve_tol = (sh.tolerance + rail_tol).max(1e-3);
    let solve_uv = |pt: Point3| -> Result<Option<Point2>> {
        let sols = eval_surf.global_point_solve::<NoObject>(
            k,
            None,
            &dom,
            SolverOperation::Minimize,
            pt,
            solve_tol,
            None,
            SolutionRequested::Single,
        )?;
        let Some(sol) = sols.as_slice().first() else {
            return Ok(None);
        };
        Ok(Some(Point2::new(sol.start.param(0)?, sol.start.param(1)?)))
    };

    let (Some(uv_0), Some(uv_1)) = (solve_uv(c0)?, solve_uv(c1)?) else {
        return Ok((trimmed, trimmed_ivl, rail_tol));
    };
    let uv_s = if need_start {
        let Some(uv) = solve_uv(p_start)? else {
            return Ok((trimmed, trimmed_ivl, rail_tol));
        };
        uv
    } else {
        uv_0
    };
    let uv_e = if need_end {
        let Some(uv) = solve_uv(p_end)? else {
            return Ok((trimmed, trimmed_ivl, rail_tol));
        };
        uv
    } else {
        uv_1
    };

    let base_tol = (sh.tolerance + rail_tol).max(2e-6);
    let mut mid_pts = Vec::new();
    for i in 0..=16usize {
        let f = i as f64 / 16.0;
        mid_pts.push(trimmed.evaluate_point(k, trimmed_ivl.evaluate(f))?);
    }
    let mid_base = BSplineCurve::interpolate_points(
        &mid_pts,
        None,
        3,
        None,
        None,
        false,
        ParamMethod::ChordLength,
    )?;
    let join_tol = solve_tol.max(1e-3);
    for ext_steps in [8usize, 16usize, 32usize] {
        let mut combined = mid_base.clone();
        if need_start {
            let mut start_pts = Vec::new();
            start_pts.push(p_start);
            for i in 1..ext_steps {
                let f = i as f64 / ext_steps as f64;
                let uv = Point2::new(
                    uv_s.x + (uv_0.x - uv_s.x) * f,
                    uv_s.y + (uv_0.y - uv_s.y) * f,
                );
                start_pts.push(eval_surf.evaluate_point(k, uv)?);
            }
            start_pts.push(c0);
            let mut start_bsp = BSplineCurve::interpolate_points(
                &start_pts,
                None,
                3,
                None,
                None,
                false,
                ParamMethod::ChordLength,
            )?;
            start_bsp.join_with(k, true, &mut combined, false, Some(join_tol))?;
            combined = start_bsp;
        }
        if need_end {
            let mut end_pts = Vec::new();
            end_pts.push(c1);
            for i in 1..ext_steps {
                let f = i as f64 / ext_steps as f64;
                let uv = Point2::new(
                    uv_1.x + (uv_e.x - uv_1.x) * f,
                    uv_1.y + (uv_e.y - uv_1.y) * f,
                );
                end_pts.push(eval_surf.evaluate_point(k, uv)?);
            }
            end_pts.push(p_end);
            let mut end_bsp = BSplineCurve::interpolate_points(
                &end_pts,
                None,
                3,
                None,
                None,
                false,
                ParamMethod::ChordLength,
            )?;
            combined.join_with(k, true, &mut end_bsp, false, Some(join_tol))?;
        }
        let ext_curve = Curve::from(combined);
        let ext_ivl = ext_curve.natural_interval();
        for mult in [1.0, 2.0, 4.0, 8.0] {
            let cand_tol = (base_tol * mult).min(1e-3);
            if curve_on_surfaces(k, &ext_curve, ext_ivl, [&proof, &proof], cand_tol)? {
                return Ok((ext_curve, ext_ivl, rail_tol.max(cand_tol)));
            }
        }
    }
    Ok((trimmed, trimmed_ivl, rail_tol))
}

fn extend_offset_candidate(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    reach: f64,
) -> Result<(Curve, Extent1d)> {
    match curve.kind() {
        CurveKind::Line(_) => {
            let p0 = curve.evaluate_point(k, ivl.min())?;
            let p1 = curve.evaluate_point(k, ivl.max())?;
            if let Ok(dir) = (p1 - p0).unitize() {
                let ext = Curve::from(Line::from_points(p0 - dir * reach, p1 + dir * reach, 3));
                let ext_ivl = ext.natural_interval();
                return Ok((ext, ext_ivl));
            }
            Ok((curve.clone(), ivl))
        }
        CurveKind::Ellipse(ell)
            if ell.is_circle_class() && ivl.length() < 360.0 - EFF_ZERO_SQRT =>
        {
            let full = Curve::from(Ellipse::new_circle(
                k,
                ell.position().origin(),
                ell.position().x_axis(),
                ell.position().y_axis(),
                Extent1d::from_min_max(0.0, 360.0),
                ell.radius_x,
                &EllipseOptions::default(),
            )?);
            let full_ivl = full.natural_interval();
            Ok((full, full_ivl))
        }
        _ => Ok((curve.clone(), ivl)),
    }
}

/// A step wall's rail, `curve` over `ivl`, reaching `reach` past each end so it reaches the
/// mitre vertices it is trimmed to (taken as S2 solved them, never solved again here):
/// [`extend_offset_candidate`]'s lines and circles, and an open B-spline rail (a curved face's
/// free edge, #32027) that runs over its whole curve, continued along its end tangents (G1).
/// The sheet the rail lies on is extended ruled, along the same tangents where the rail
/// crosses its domain's edge, so the continued rail runs on into the extension where the mitre
/// meets it. A rail over part of its curve (the curve goes on past the edge, not along the
/// sheet) or a closed one (ends within `tol`) is left as it is; so is one whose extension the
/// B-spline refuses. The closedness check reports a rail that then falls short of its vertex,
/// and the joined offset says so; a cancellation stops.
///
/// # Errors
///
/// Those of [`extend_offset_candidate`] and of evaluating the rail.
fn extend_step_rail(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    reach: f64,
    tol: f64,
) -> Result<(Curve, Extent1d)> {
    let CurveKind::BSpline(bsp) = curve.kind() else {
        return extend_offset_candidate(k, curve, ivl, reach);
    };
    let natural = curve.natural_interval();
    let slack = natural.length().abs() * 1e-9;
    let whole =
        (ivl.min() - natural.min()).abs() <= slack && (ivl.max() - natural.max()).abs() <= slack;
    let start = curve.evaluate_point(k, ivl.min())?;
    let end = curve.evaluate_point(k, ivl.max())?;
    let reaches = reach.is_finite() && reach > 0.0;
    if !(whole && reaches) || start.distance(end) <= tol {
        return Ok((curve.clone(), ivl));
    }
    let both = bsp
        .create_extended_curve_by_distance(reach, CurveEnd::Start, ContinuityType::G1)
        .and_then(|grown| match grown {
            Some(grown) => {
                grown.create_extended_curve_by_distance(reach, CurveEnd::End, ContinuityType::G1)
            }
            None => Ok(None),
        });
    match both {
        Ok(Some(grown)) => {
            let grown = Curve::from(grown);
            let grown_ivl = grown.natural_interval();
            Ok((grown, grown_ivl))
        }
        Err(e @ SolidError::Cancelled { .. }) => Err(e),
        Ok(None) | Err(_) => Ok((curve.clone(), ivl)),
    }
}

/// Union-Find over input vertices used when contracting `SheetClass::Spine` faces per side.
struct VertexUnion {
    parent: BTreeMap<VertexId, VertexId>,
}

impl VertexUnion {
    fn new() -> Self {
        Self {
            parent: BTreeMap::new(),
        }
    }

    fn find(&mut self, v: VertexId) -> VertexId {
        let mut cur = v;
        let mut steps = 0usize;
        while let Some(&p) = self.parent.get(&cur) {
            if p == cur || steps > 4096 {
                break;
            }
            cur = p;
            steps += 1;
        }
        if cur != v {
            self.parent.insert(v, cur);
        }
        cur
    }

    fn union(&mut self, a: VertexId, b: VertexId) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            if ra < rb {
                self.parent.insert(rb, ra);
            } else {
                self.parent.insert(ra, rb);
            }
        }
    }
}

fn uf_find(ufs: &mut BTreeMap<SheetSide, VertexUnion>, side: SheetSide, v: VertexId) -> VertexId {
    ufs.entry(side).or_insert_with(VertexUnion::new).find(v)
}

fn uf_union(ufs: &mut BTreeMap<SheetSide, VertexUnion>, side: SheetSide, a: VertexId, b: VertexId) {
    ufs.entry(side).or_insert_with(VertexUnion::new).union(a, b);
}

/// Registers displacement `d` in the vertex's side-specific tolerance-merged cluster list and
/// returns its cluster index.
fn register_disp_cluster(clusters: &mut Vec<f64>, d: f64, tol: f64) -> usize {
    for (idx, &rep) in clusters.iter().enumerate() {
        if (d - rep).abs() <= tol {
            return idx;
        }
    }
    let idx = clusters.len();
    clusters.push(d);
    idx
}

/// Finds the displacement cluster index matching `d` within `tol`, if any.
fn find_disp_cluster(clusters: &[f64], d: f64, tol: f64) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for (idx, &rep) in clusters.iter().enumerate() {
        let gap = (d - rep).abs();
        if gap <= tol && best.is_none_or(|(bg, _)| gap < bg) {
            best = Some((gap, idx));
        }
    }
    best.map(|(_, idx)| idx)
}

/// Key identifying a vertex corner cluster in `Σ`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CornerKey {
    vertex: VertexId,
    side: SheetSide,
    disp_cluster: Option<usize>,
}

/// Pending edgeuse binding for constructing sheet loops once vertices and curves are settled.
#[derive(Debug, Clone)]
struct PendingSharedEdge {
    mitre_id: MitreEdgeId,
    kind: MitreKind,
    sheet_a: SheetId,
    sheet_b: SheetId,
    v_start_key: CornerKey,
    v_end_key: CornerKey,
    expected_mid: Point3,
    expected_quarter: Point3,
    expected_tangent_line: Option<(Point3, Vec3)>,
    edge_tol: f64,
    candidates: Vec<(Curve, Extent1d)>,
}

/// Pending spherical apex cap replacing the sharp apex of an outward-opening pointed cone.
#[derive(Debug, Clone)]
struct PendingApexCap {
    sheet_id: SheetId,
    corner_key: CornerKey,
    v_apex: VertexId,
    apex_pt: Point3,
    u_axis: Vec3,
    alpha_deg: f64,
    radius: f64,
    r_tan: f64,
    c_tan: Point3,
    v_tan_id: Option<MitreVertexId>,
    cap_x: Option<Vec3>,
    cap_edge_on_cone: Option<(MitreEdgeId, EdgeDirection)>,
}

/// Pending step wall connecting two rails (`sheet_a` and `sheet_b`) along an original edge.
#[derive(Debug, Clone)]
struct PendingStepWall {
    edge: EdgeId,
    sheet_a: SheetId,
    sheet_b: SheetId,
    d_a: f64,
    d_b: f64,
    rail_a_id: MitreEdgeId,
    rail_b_id: MitreEdgeId,
    rail_a_curve: Curve,
    rail_a_ivl: Extent1d,
    rail_a_mid: Point3,
    rail_a_tol: f64,
    rail_b_curve: Curve,
    rail_b_ivl: Extent1d,
    rail_b_mid: Point3,
    rail_b_tol: f64,
    va_start_key: CornerKey,
    va_end_key: CornerKey,
    vb_start_key: CornerKey,
    vb_end_key: CornerKey,
}

/// Contracts `SheetClass::Spine` faces per `(FaceId, SheetSide)`, extracting surviving
/// across-spine partner edgeuses, collapsed cross-section edgeuses, and per-side vertex unions.
struct SpineContraction {
    ufs: BTreeMap<SheetSide, VertexUnion>,
    across_partner: BTreeMap<(SheetSide, EdgeuseId), EdgeuseId>,
    across_step_partner: BTreeMap<(SheetSide, EdgeuseId), EdgeuseId>,
    across_spine_face: BTreeMap<(SheetSide, EdgeuseId), FaceId>,
    collapsed_eus: BTreeSet<(SheetSide, EdgeuseId)>,
}

fn contract_spine_faces(
    k: &Kernel,
    brep: &mut Brep,
    plan: &SheetPlan,
    options: &MitreOptions,
) -> Result<SpineContraction> {
    let mut ufs: BTreeMap<SheetSide, VertexUnion> = BTreeMap::new();
    let mut across_partner: BTreeMap<(SheetSide, EdgeuseId), EdgeuseId> = BTreeMap::new();
    let mut across_step_partner: BTreeMap<(SheetSide, EdgeuseId), EdgeuseId> = BTreeMap::new();
    let mut across_spine_face: BTreeMap<(SheetSide, EdgeuseId), FaceId> = BTreeMap::new();
    let mut collapsed_eus: BTreeSet<(SheetSide, EdgeuseId)> = BTreeSet::new();

    for &(spine_face, side) in &plan.spine_faces {
        k.check_cancelled(OP)?;
        let Some(fu) = solidcore_kernel::topology::face::p2::outer_faceuse(brep, spine_face)?
            .or(brep.face(spine_face)?.faceuse)
        else {
            continue;
        };
        let spine_axis = brep.face(spine_face)?.surface.as_ref().and_then(|s| {
            if let SurfaceKind::Cone(cone) = s.kind() {
                cone.rev.position.z_axis().unitize().ok()
            } else {
                None
            }
        });

        let mut cross_section_pairs: Vec<(VertexId, VertexId)> = Vec::new();
        let mut surviving_rails: Vec<(EdgeuseId, EdgeuseId, FaceId, VertexId, VertexId)> =
            Vec::new();
        let loopuses = brep.faceuse(fu)?.loopuses.clone();
        for lu in loopuses {
            if !loopuse::is_edge_loopuse(brep, lu)? {
                continue;
            }
            for eu in eu1::loopuse_edgeuses(brep, lu)? {
                let Some(rad) = eu1::radial(brep, eu)? else {
                    continue;
                };
                let Some(other_face) = eu1::face(brep, rad)? else {
                    continue;
                };
                let (vs, ve) = edgeuse_vertices(brep, eu)?;
                let is_cross_section_arc = if plan.spine_faces.contains(&(other_face, side)) {
                    true
                } else if let Some(axis) = spine_axis {
                    let p0 = brep.vertex(vs)?.point;
                    let p1 = brep.vertex(ve)?.point;
                    let chord = p1 - p0;
                    let chord_len = chord.length();
                    chord_len > 1e-12 && chord.dot(axis).abs() < 0.1 * chord_len
                } else {
                    false
                };

                if is_cross_section_arc {
                    cross_section_pairs.push((vs, ve));
                    collapsed_eus.insert((side, eu));
                    collapsed_eus.insert((side, rad));
                    if let Some(m) = eu1::mate(brep, rad)? {
                        collapsed_eus.insert((side, m));
                    }
                } else if other_face != spine_face {
                    surviving_rails.push((eu, rad, other_face, vs, ve));
                }
            }
        }

        if surviving_rails.len() > 2 {
            let cos_thresh = det::cos(options.tangency_tol_rad.abs());
            let mut tangent_rails = Vec::new();
            let mut sharp_ends = Vec::new();
            for &(eu, rad, other_face, vs, ve) in &surviving_rails {
                let eu_other = plan
                    .by_face
                    .get(&(other_face, side))
                    .and_then(|sid| plan.sheets.get(sid.0))
                    .map_or(Ok(rad), |sh| -> Result<EdgeuseId> {
                        if eu1::faceuse(brep, rad)? == Some(sh.source_faceuse) {
                            Ok(rad)
                        } else {
                            Ok(eu1::mate(brep, rad)?.unwrap_or(rad))
                        }
                    })?;
                let n_spine = eval_binormal_along_eu(k, brep, eu, 0.5)?
                    .face_normal
                    .unitize()?;
                let n_other = eval_binormal_along_eu(k, brep, eu_other, 0.5)?
                    .face_normal
                    .unitize()?;
                if n_spine.dot(n_other) >= cos_thresh {
                    tangent_rails.push((eu, rad, other_face, vs, ve));
                } else {
                    sharp_ends.push((eu, rad, other_face, vs, ve));
                }
            }
            if tangent_rails.len() == 2 {
                for (eu, rad, _, vs, ve) in sharp_ends {
                    cross_section_pairs.push((vs, ve));
                    collapsed_eus.insert((side, eu));
                    collapsed_eus.insert((side, rad));
                    if let Some(m) = eu1::mate(brep, rad)? {
                        collapsed_eus.insert((side, m));
                    }
                }
                surviving_rails = tangent_rails;
            }
        }

        // In a 4-edge fillet strip (e.g. a toroidal or spline round in a chain of rounds) where
        // one cross-section arc is already known (shared with another spine face or perpendicular
        // to the spine axis) and the other end meets a tangent surviving face, the unique edge
        // vertex-disjoint from the known cross-section arc is the opposite cross-section arc.
        if surviving_rails.len() == 3 && cross_section_pairs.len() == 1 {
            if let Some(&(c0, c1)) = cross_section_pairs.first() {
                let mut adjacent = Vec::new();
                let mut opposite = Vec::new();
                for &rail in &surviving_rails {
                    let (_, _, _, vs, ve) = rail;
                    if vs == c0 || vs == c1 || ve == c0 || ve == c1 {
                        adjacent.push(rail);
                    } else {
                        opposite.push(rail);
                    }
                }
                if adjacent.len() == 2 && opposite.len() == 1 {
                    for (eu, rad, _, vs, ve) in opposite {
                        cross_section_pairs.push((vs, ve));
                        collapsed_eus.insert((side, eu));
                        collapsed_eus.insert((side, rad));
                        if let Some(m) = eu1::mate(brep, rad)? {
                            collapsed_eus.insert((side, m));
                        }
                    }
                    surviving_rails = adjacent;
                }
            }
        }

        let is_antiparallel_plane_spine = if surviving_rails.len() == 2 {
            if let (Some(&(_, _, face_a, _, _)), Some(&(_, _, face_b, _, _))) =
                (surviving_rails.first(), surviving_rails.get(1))
            {
                let sh_a = plan
                    .by_face
                    .get(&(face_a, side))
                    .and_then(|sid| plan.sheets.get(sid.0));
                let sh_b = plan
                    .by_face
                    .get(&(face_b, side))
                    .and_then(|sid| plan.sheets.get(sid.0));
                match (sh_a, sh_b) {
                    (Some(sa), Some(sb)) => {
                        match (sheets::sheet_plane(sa), sheets::sheet_plane(sb)) {
                            // `sheet_plane` already returns the outward-oriented normal (`source_fu_opposite` applied).
                            (Some((_, na)), Some((_, nb))) => na.dot(nb) < -0.999,
                            _ => false,
                        }
                    }
                    _ => false,
                }
            } else {
                false
            }
        } else {
            false
        };

        if is_antiparallel_plane_spine {
            if let (Some(&(_, rad_a, _, _, _)), Some(&(_, rad_b, _, _, _))) =
                (surviving_rails.first(), surviving_rails.get(1))
            {
                across_step_partner.insert((side, rad_a), rad_b);
                across_step_partner.insert((side, rad_b), rad_a);
            }
        } else {
            for &(vs, ve) in &cross_section_pairs {
                uf_union(&mut ufs, side, vs, ve);
            }
            if surviving_rails.len() == 2 {
                if let (Some(&(_, rad_a, _, _, _)), Some(&(_, rad_b, _, _, _))) =
                    (surviving_rails.first(), surviving_rails.get(1))
                {
                    let (a0, a1) = edgeuse_vertices(brep, rad_a)?;
                    let (b0, b1) = edgeuse_vertices(brep, rad_b)?;
                    let pa0 = brep.vertex(a0)?.point;
                    let pa1 = brep.vertex(a1)?.point;
                    let pb0 = brep.vertex(b0)?.point;
                    let pb1 = brep.vertex(b1)?.point;
                    if pa0.distance(pb1) + pa1.distance(pb0)
                        <= pa0.distance(pb0) + pa1.distance(pb1)
                    {
                        uf_union(&mut ufs, side, a0, b1);
                        uf_union(&mut ufs, side, a1, b0);
                    } else {
                        uf_union(&mut ufs, side, a0, b0);
                        uf_union(&mut ufs, side, a1, b1);
                    }
                    across_partner.insert((side, rad_a), rad_b);
                    across_partner.insert((side, rad_b), rad_a);
                    across_spine_face.insert((side, rad_a), spine_face);
                    across_spine_face.insert((side, rad_b), spine_face);
                }
            }
        }
    }

    Ok(SpineContraction {
        ufs,
        across_partner,
        across_step_partner,
        across_spine_face,
        collapsed_eus,
    })
}

type SheetSpliceAdj = BTreeMap<(SheetId, MitreVertexId), Vec<(MitreVertexId, OrientedEdge)>>;

fn add_sheet_splice(
    adj: &mut SheetSpliceAdj,
    sid: SheetId,
    from: MitreVertexId,
    to: MitreVertexId,
    oe: OrientedEdge,
) {
    let entries = adj.entry((sid, from)).or_default();
    if !entries.contains(&(to, oe)) {
        entries.push((to, oe));
    }
}

fn find_unique_splice_path(
    k: &Kernel,
    adj: &SheetSpliceAdj,
    sid: SheetId,
    start: MitreVertexId,
    goal: MitreVertexId,
) -> Result<Vec<OrientedEdge>> {
    const MAX_SPLICE_PATH_LEN: usize = 64;
    const MAX_SPLICE_SEARCH_STEPS: usize = 1024;

    if start == goal {
        return Ok(Vec::new());
    }

    let mut visited: BTreeSet<MitreVertexId> = BTreeSet::new();
    visited.insert(start);
    let mut stack: Vec<(MitreVertexId, usize)> = vec![(start, 0)];
    let mut current: Vec<OrientedEdge> = Vec::new();
    let mut found: Option<Vec<OrientedEdge>> = None;
    let mut steps: usize = 0;

    while let Some(&(u, ni)) = stack.last() {
        k.check_cancelled(OP)?;
        let neighbors = adj.get(&(sid, u)).map_or(&[][..], Vec::as_slice);
        if let Some(&(w, oe)) = neighbors.get(ni) {
            if let Some(top) = stack.last_mut() {
                top.1 += 1;
            }
            steps = steps.saturating_add(1);
            if steps > MAX_SPLICE_SEARCH_STEPS {
                return Err(failed(OffsetFailure::Defect {
                    why: "vertex-graph splice path search exceeded step budget",
                }));
            }
            if w == goal {
                if found.is_some() {
                    return Err(failed(OffsetFailure::Defect {
                        why: "ambiguous vertex-graph splice path in offset sheet loop",
                    }));
                }
                let mut path = current.clone();
                path.push(oe);
                found = Some(path);
            } else if !visited.contains(&w) && current.len() + 1 < MAX_SPLICE_PATH_LEN {
                visited.insert(w);
                current.push(oe);
                stack.push((w, 0));
            }
        } else {
            stack.pop();
            visited.remove(&u);
            current.pop();
        }
    }

    if found.is_none() && std::env::var_os("DIAG_OPS").is_some() {
        let sid_adj: Vec<_> = adj
            .iter()
            .filter(|((s, _), _)| *s == sid)
            .map(|((_, v), list)| (v, list))
            .collect();
        eprintln!(
            "DIAG_OPS missing splice path: sid={sid:?} start={start:?} goal={goal:?} adj={sid_adj:?}"
        );
    }
    found.ok_or_else(|| {
        failed(OffsetFailure::Defect {
            why: "missing vertex-graph splice path in offset sheet loop",
        })
    })
}

fn step_wall_outward_reversed(
    k: &Kernel,
    wall_surf: &Surface,
    wall_dom: &Extent2d,
    ra_c: &Curve,
    ra_ivl: Extent1d,
    rb_c: &Curve,
    rb_ivl: Extent1d,
    tol: f64,
) -> Result<bool> {
    let ra_lo = ra_c.evaluate_point(k, ra_ivl.evaluate(0.45))?;
    let ra_hi = ra_c.evaluate_point(k, ra_ivl.evaluate(0.55))?;
    let ra_mid = ra_c.evaluate_point(k, ra_ivl.evaluate(0.5))?;
    let rb_mid = rb_c.evaluate_point(k, rb_ivl.evaluate(0.5))?;
    // The step wall's loop traverses `rail_a(Reversed)` then `r_start` toward `rail_b`,
    // so `e_along x e_into` gives the loop's coherent outward normal.
    let e_along = ra_lo - ra_hi;
    let e_into = rb_mid - ra_mid;
    let loop_outward_n = e_along.cross(e_into);
    let wall_mid = Point3::new(
        0.5 * (ra_mid.x + rb_mid.x),
        0.5 * (ra_mid.y + rb_mid.y),
        0.5 * (ra_mid.z + rb_mid.z),
    );
    let surf_nat_n = surface_normal_near(k, wall_surf, wall_dom, wall_mid, tol)?;
    Ok(surf_nat_n.dot(loop_outward_n) < 0.0)
}

fn face_has_lamina_edge(brep: &Brep, face: FaceId) -> Result<bool> {
    let Some(fu) = solidcore_kernel::topology::face::p2::outer_faceuse(brep, face)?
        .or(brep.face(face)?.faceuse)
    else {
        return Ok(false);
    };
    for lu in brep.faceuse(fu)?.loopuses.clone() {
        if !loopuse::is_edge_loopuse(brep, lu)? {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(brep, lu)? {
            if is_lamina_edge(brep, eu)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn analytic_collapse_radius(brep: &Brep, face: FaceId) -> Option<f64> {
    let surf = brep.face(face).ok()?.surface.as_ref()?;
    match surf.kind() {
        SurfaceKind::Cone(cone) if cone.is_cylinder() => Some(cone.bot_radius().abs()),
        SurfaceKind::Sphere(s) => Some(s.radius.abs()),
        SurfaceKind::BallPatch(b) => Some(b.radius().abs()),
        SurfaceKind::Torus(t) => Some(t.minor_radius().abs()),
        _ => None,
    }
}

/// The natural unit normal of `surf` at the point of `dom` nearest `p` (a plane's own normal).
fn surface_normal_near(
    k: &Kernel,
    surf: &Surface,
    dom: &Extent2d,
    p: Point3,
    tol: f64,
) -> Result<Vec3> {
    if let SurfaceKind::Plane(plane) = surf.kind() {
        let (_, n, _) = plane.is_planar();
        return n.unitize();
    }
    let sols = surf.global_point_solve::<NoObject>(
        k,
        None,
        dom,
        SolverOperation::Minimize,
        p,
        tol.max(1e-6),
        None,
        SolutionRequested::Single,
    )?;
    let sol = sols.as_slice().first().ok_or_else(|| {
        failed(OffsetFailure::Defect {
            why: "step-wall midpoint did not solve onto step-wall surface",
        })
    })?;
    let uv = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
    surf.evaluate_normal(k, uv, Side::Right, Side::Right)?
        .unitize()
}

/// Whether two faces of the sheet `brep` meet across an edge Stage S2 classifies sharp for the
/// thicken from `0` to `distance` (tangency-labs/solidcraft#32027): the edges' fast sampled
/// test ([`edges::brep_turns_sharply`]) is a witness when it finds one, and an edge it passes
/// is classified as S2 classifies it ([`classify_edge_pair`], whose whole-edge tangency proof
/// catches a face that tilts between the samples) on the `distance` side's sheets. A sheet with
/// such an edge is one the joined sheet offset joins; one without offsets face by face.
///
/// # Errors
///
/// S1's refusals for the faces at `distance` (`Folds`, `NotCertified`, ...), kernel
/// cancellation and topology errors.
pub fn sheet_meets_sharply(
    k: &Kernel,
    brep: &mut Brep,
    distance: f64,
    options: &MitreOptions,
) -> Result<bool> {
    if edges::brep_turns_sharply(k, brep, options.tangency_tol_rad)? {
        return Ok(true);
    }
    // No edge two faces share (a single face): nothing to prove, and no sheets to build.
    let mut shared = false;
    for e in bp1::edges(brep, None)? {
        if edge::faces(brep, e, None)?.len() >= 2 {
            shared = true;
            break;
        }
    }
    if !shared {
        return Ok(false);
    }
    let tol = brep.tolerance();
    let spec = OffsetSpec::Thicken {
        d1: 0.0,
        d2: distance,
    };
    let plan = build_offset_sheets(k, brep, &spec, options)?;
    let side = if distance > 0.0 {
        SheetSide::Forward
    } else {
        SheetSide::Reversed
    };
    let mut seen = BTreeSet::new();
    for sheet_a in plan.sheets.iter().filter(|s| s.side == side) {
        k.check_cancelled(OP)?;
        for lu in brep.faceuse(sheet_a.source_faceuse)?.loopuses.clone() {
            if !loopuse::is_edge_loopuse(brep, lu)? {
                continue;
            }
            for eu_a in eu1::loopuse_edgeuses(brep, lu)? {
                let (Some(e), Some(eu_b)) = (eu1::edge(brep, eu_a)?, eu1::radial(brep, eu_a)?)
                else {
                    continue;
                };
                let Some(fb) = eu1::face(brep, eu_b)? else {
                    continue;
                };
                if fb == sheet_a.source_face || !seen.insert(e) {
                    continue;
                }
                let Some(sheet_b) = plan
                    .by_face
                    .get(&(fb, side))
                    .and_then(|id| plan.sheets.get(id.0))
                else {
                    continue;
                };
                let eu_b = if eu1::faceuse(brep, eu_b)? == Some(sheet_b.source_faceuse) {
                    eu_b
                } else {
                    eu1::mate(brep, eu_b)?.unwrap_or(eu_b)
                };
                let kind = classify_edge_pair(k, brep, eu_a, eu_b, sheet_a, sheet_b, tol, options)?;
                if matches!(kind, MitreKind::Sharp | MitreKind::AcrossSpine) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Builds the closed, oriented Stage S2 raw offset surface `Σ` for `brep` under `spec`, and
/// certifies closedness (`∂Σ = 0` and geometric curve-on-surface incidence) via
/// [`RawOffsetSurface::verify_closed`] before returning.
///
/// # Errors
///
/// Propagates S1 fold/collapse/certification refusals, kernel cancellation, solver failures,
/// missing `ApexCap` support on outward pointed cones, or [`OffsetFailure::NotCertified`] /
/// [`OffsetFailure::Defect`] when any corner or loop cannot be certified closed.
pub fn build_raw_offset_surface(
    k: &Kernel,
    brep: &mut Brep,
    spec: &OffsetSpec,
    options: &MitreOptions,
) -> Result<RawOffsetSurface> {
    let raw = assemble_raw_offset_surface(k, brep, spec, options)?;

    // 10. Self-certify before returning: never return an unclosed or uncertified `Σ`.
    let report = raw.verify_closed(k)?;
    if !report.is_closed() {
        return Err(failed(OffsetFailure::Defect {
            why: "built raw offset surface failed certified closedness verification",
        }));
    }

    Ok(raw)
}

/// Steps 1 to 9 of [`build_raw_offset_surface`]: `Σ` as built, not yet certified closed. A
/// caller that reads the [`RawOffsetSurface::verify_closed`] report itself (the joined sheet
/// offset, #32027, which says where `Σ` is open) takes it from here; every other caller takes
/// [`build_raw_offset_surface`].
///
/// # Errors
///
/// Those of [`build_raw_offset_surface`] but the closedness check's.
pub(crate) fn assemble_raw_offset_surface(
    k: &Kernel,
    brep: &mut Brep,
    spec: &OffsetSpec,
    options: &MitreOptions,
) -> Result<RawOffsetSurface> {
    let tol = brep.tolerance();

    // 1. Stage S1: exact analytic & certified B-spline offset sheets.
    let plan = build_offset_sheets(k, brep, spec, options)?;

    if let OffsetSpec::Thicken { d1, d2 } = *spec {
        for &(spine_face, side) in &plan.spine_faces {
            if plan.sheets.iter().all(|s| s.side != side) || face_has_lamina_edge(brep, spine_face)?
            {
                let side_d = match side {
                    SheetSide::Forward => d1.max(d2),
                    SheetSide::Reversed => d1.min(d2),
                };
                let radius =
                    analytic_collapse_radius(brep, spine_face).unwrap_or_else(|| side_d.abs());
                return Err(Failure::new(
                    OP,
                    OffsetFailure::Collapses {
                        face: spine_face,
                        distance: side_d,
                        radius,
                    },
                )
                .into_error());
            }
        }
        for sheet in &plan.sheets {
            if sheet.class == SheetClass::Inverted && face_has_lamina_edge(brep, sheet.source_face)?
            {
                if let Some(radius) = analytic_collapse_radius(brep, sheet.source_face) {
                    return Err(Failure::new(
                        OP,
                        OffsetFailure::Collapses {
                            face: sheet.source_face,
                            distance: sheet.displacement,
                            radius,
                        },
                    )
                    .into_error());
                }
            }
        }
    }

    // 2. Contract Spine faces (r + d = 0) per side so surviving neighbours mitre directly.
    let mut spine = contract_spine_faces(k, brep, &plan, options)?;

    // 3. Collect all loops of every surviving input faceuse before building edges.
    let mut sheet_input_loops: Vec<(SheetId, bool, Vec<EdgeuseId>)> = Vec::new();
    for sheet in &plan.sheets {
        k.check_cancelled(OP)?;
        let fu = sheet.source_faceuse;
        let loopuses = brep.faceuse(fu)?.loopuses.clone();
        for lu in loopuses {
            if loopuse::is_edge_loopuse(brep, lu)? {
                let is_outer = brep
                    .loopuse(lu)?
                    .loop_
                    .map_or(Ok(true), |l| loopuse::is_outer_loop(brep, l))?;
                let raw_eus = eu1::loopuse_edgeuses(brep, lu)?;
                let mut kept = Vec::new();
                for eu in raw_eus {
                    if !spine.collapsed_eus.contains(&(sheet.side, eu)) {
                        kept.push(eu);
                    }
                }
                if !kept.is_empty() {
                    sheet_input_loops.push((sheet.id, is_outer, kept));
                }
            }
        }
    }

    // 3b. Detect outward-opening pointed cones requiring an `ApexCap` spherical cap.
    let mut apex_caps: Vec<PendingApexCap> = Vec::new();
    for sheet in &plan.sheets {
        k.check_cancelled(OP)?;
        if sheet.class != SheetClass::Regular || sheet.displacement.abs() <= tol {
            continue;
        }
        let SurfaceKind::Cone(cone) = sheet.source_surface.kind() else {
            continue;
        };
        if cone.is_cylinder() {
            continue;
        }
        let (z_min, z_max) = sheets::cone_axial_span(k, cone, tol)?;
        let r_min = cone.radius(z_min);
        let r_max = cone.radius(z_max);
        if (r_min <= tol) == (r_max <= tol) {
            continue;
        }
        let apex_at_min = r_min <= tol;
        let z_apex = if apex_at_min { z_min } else { z_max };
        let signed_surf_d = if sheet.source_fu_opposite {
            -sheet.displacement
        } else {
            sheet.displacement
        };
        let alpha_deg = cone.semi_angle_deg.abs();
        let alpha_rad = alpha_deg * PI / 180.0;
        let cos_a = det::cos(alpha_rad);
        let sin_a = det::sin(alpha_rad);
        let dr = cos_a * sheets::cone_offset_sign(cone) * signed_surf_d;
        if dr <= tol {
            continue;
        }

        let z_axis = cone.rev.position.z_axis().unitize()?;
        let u_axis = if apex_at_min { z_axis } else { -z_axis };
        let apex_pt = cone.rev.position.origin() + z_axis * z_apex;

        let mut found_v_apex: Option<(f64, VertexId)> = None;
        for &(sid, _, ref eus) in &sheet_input_loops {
            if sid != sheet.id {
                continue;
            }
            for &eu in eus {
                let (vs, ve) = edgeuse_vertices(brep, eu)?;
                for v in [vs, ve] {
                    let v_pt = brep.vertex(v)?.point;
                    let v_tol = tol.max(vertex::tolerance(brep, v)?);
                    let dist = v_pt.distance(apex_pt);
                    if dist <= v_tol && found_v_apex.is_none_or(|(best_d, _)| dist < best_d) {
                        found_v_apex = Some((dist, v));
                    }
                }
            }
        }
        let Some((_, v_apex)) = found_v_apex else {
            return Err(failed(OffsetFailure::Defect {
                why: "outward cone apex cap is not yet supported in Stage S2",
            }));
        };
        if vertex::edges(brep, v_apex, None)?.len() != 1 {
            return Err(failed(OffsetFailure::Defect {
                why: "outward cone apex cap is not yet supported in Stage S2",
            }));
        }

        let radius = sheet.displacement.abs();
        let c_tan = apex_pt - u_axis * (radius * sin_a);
        let ckey = CornerKey {
            vertex: uf_find(&mut spine.ufs, sheet.side, v_apex),
            side: sheet.side,
            disp_cluster: None,
        };
        apex_caps.push(PendingApexCap {
            sheet_id: sheet.id,
            corner_key: ckey,
            v_apex,
            apex_pt,
            u_axis,
            alpha_deg,
            radius,
            r_tan: dr,
            c_tan,
            v_tan_id: None,
            cap_x: None,
            cap_edge_on_cone: None,
        });
    }

    // 4. First pass: detect step-wall corners in non-thicken mode so we build tolerance-merged
    //    displacement clusters for each `(canonical_vertex, SheetSide)`.
    let mut step_corner_clusters: BTreeMap<(VertexId, SheetSide), Vec<f64>> = BTreeMap::new();
    let mut seen_pass1: BTreeSet<(SheetSide, EdgeuseId, EdgeuseId)> = BTreeSet::new();
    if !plan.is_thicken {
        for &(sid, _, ref eus) in &sheet_input_loops {
            let Some(sheet_a) = plan.sheets.get(sid.0) else {
                continue;
            };
            for &eu_a in eus {
                if spine.across_partner.contains_key(&(sheet_a.side, eu_a)) {
                    continue;
                }
                let Some(eu_b) = eu1::radial(brep, eu_a)? else {
                    continue;
                };
                let pair_key = if eu_a < eu_b {
                    (sheet_a.side, eu_a, eu_b)
                } else {
                    (sheet_a.side, eu_b, eu_a)
                };
                if !seen_pass1.insert(pair_key) {
                    continue;
                }
                let Some(fb) = eu1::face(brep, eu_b)? else {
                    continue;
                };
                let Some(&sid_b) = plan.by_face.get(&(fb, sheet_a.side)) else {
                    continue;
                };
                let Some(sheet_b) = plan.sheets.get(sid_b.0) else {
                    continue;
                };
                let eu_b_canon = if eu1::faceuse(brep, eu_b)? == Some(sheet_b.source_faceuse) {
                    eu_b
                } else {
                    eu1::mate(brep, eu_b)?.unwrap_or(eu_b)
                };
                let kind =
                    classify_edge_pair(k, brep, eu_a, eu_b_canon, sheet_a, sheet_b, tol, options)?;
                if kind == MitreKind::StepWall {
                    let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
                    let cvs = uf_find(&mut spine.ufs, sheet_a.side, vs);
                    let cve = uf_find(&mut spine.ufs, sheet_a.side, ve);
                    register_disp_cluster(
                        step_corner_clusters.entry((cvs, sheet_a.side)).or_default(),
                        sheet_a.displacement,
                        tol,
                    );
                    register_disp_cluster(
                        step_corner_clusters.entry((cvs, sheet_a.side)).or_default(),
                        sheet_b.displacement,
                        tol,
                    );
                    register_disp_cluster(
                        step_corner_clusters.entry((cve, sheet_a.side)).or_default(),
                        sheet_a.displacement,
                        tol,
                    );
                    register_disp_cluster(
                        step_corner_clusters.entry((cve, sheet_a.side)).or_default(),
                        sheet_b.displacement,
                        tol,
                    );
                }
            }
        }
    }

    let mut next_edge_idx: usize = 0;
    let mut shared_edges: Vec<PendingSharedEdge> = Vec::new();
    let mut step_walls: Vec<PendingStepWall> = Vec::new();
    let mut eu_binding: BTreeMap<(SheetId, EdgeuseId), OrientedEdge> = BTreeMap::new();
    let mut seen_pairs: BTreeSet<(SheetSide, EdgeuseId, EdgeuseId)> = BTreeSet::new();
    let mut vertex_adj_pairs: BTreeMap<CornerKey, BTreeSet<(SheetId, SheetId)>> = BTreeMap::new();
    let mut vertex_pair_convexity: BTreeMap<CornerKey, BTreeMap<(SheetId, SheetId), i8>> =
        BTreeMap::new();
    let mut vertex_sheets: BTreeMap<CornerKey, BTreeSet<SheetId>> = BTreeMap::new();

    // 5. Second pass: build every edge curve and step wall.
    for &(sid_a, _, ref eus) in &sheet_input_loops {
        k.check_cancelled(OP)?;
        let Some(sheet_a) = plan.sheets.get(sid_a.0).cloned() else {
            continue;
        };

        for &eu_a in eus {
            let e_id = eu1::edge(brep, eu_a)?
                .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_a }))?;

            // Thicken lamina (free) edge: unified step wall between Forward and Reversed.
            if plan.is_thicken && is_lamina_edge(brep, eu_a)? {
                if sheet_a.side != SheetSide::Forward {
                    continue;
                }
                let Some(&sid_bot) = plan
                    .by_face
                    .get(&(sheet_a.source_face, SheetSide::Reversed))
                else {
                    continue;
                };
                let Some(sheet_bot) = plan.sheets.get(sid_bot.0).cloned() else {
                    continue;
                };

                let off_top = offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?;
                let off_bot = offset_edge_curve(k, brep, eu_a, &sheet_bot, tol)?;
                let rail_a_mid = off_top
                    .curve
                    .evaluate_point(k, off_top.interval.evaluate(0.5))?;
                let rail_b_mid = off_bot
                    .curve
                    .evaluate_point(k, off_bot.interval.evaluate(0.5))?;
                let step_reach = sheet_a
                    .extension_margin
                    .max(sheet_bot.extension_margin)
                    .max(tol * 100.0)
                    * 4.0;
                let (rail_a_curve, rail_a_ivl) =
                    extend_step_rail(k, &off_top.curve, off_top.interval, step_reach, tol)?;
                let (rail_b_curve, rail_b_ivl) =
                    extend_step_rail(k, &off_bot.curve, off_bot.interval, step_reach, tol)?;

                let rail_top_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;
                let rail_bot_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;

                let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
                let cvs = uf_find(&mut spine.ufs, SheetSide::Forward, vs);
                let cve = uf_find(&mut spine.ufs, SheetSide::Forward, ve);
                let bot_cvs = uf_find(&mut spine.ufs, SheetSide::Reversed, vs);
                let bot_cve = uf_find(&mut spine.ufs, SheetSide::Reversed, ve);

                let top_s_key = CornerKey {
                    vertex: cvs,
                    side: SheetSide::Forward,
                    disp_cluster: None,
                };
                let top_e_key = CornerKey {
                    vertex: cve,
                    side: SheetSide::Forward,
                    disp_cluster: None,
                };
                let bot_s_key = CornerKey {
                    vertex: bot_cvs,
                    side: SheetSide::Reversed,
                    disp_cluster: None,
                };
                let bot_e_key = CornerKey {
                    vertex: bot_cve,
                    side: SheetSide::Reversed,
                    disp_cluster: None,
                };

                vertex_sheets.entry(top_s_key).or_default().insert(sid_a);
                vertex_sheets.entry(top_e_key).or_default().insert(sid_a);
                vertex_sheets.entry(bot_s_key).or_default().insert(sid_bot);
                vertex_sheets.entry(bot_e_key).or_default().insert(sid_bot);

                eu_binding.insert(
                    (sid_a, eu_a),
                    OrientedEdge {
                        edge: rail_top_id,
                        direction: EdgeDirection::Forward,
                    },
                );
                eu_binding.insert(
                    (sid_bot, eu_a),
                    OrientedEdge {
                        edge: rail_bot_id,
                        direction: EdgeDirection::Forward,
                    },
                );

                step_walls.push(PendingStepWall {
                    edge: e_id,
                    sheet_a: sid_a,
                    sheet_b: sid_bot,
                    d_a: sheet_a.displacement,
                    d_b: sheet_bot.displacement,
                    rail_a_id: rail_top_id,
                    rail_b_id: rail_bot_id,
                    rail_a_curve,
                    rail_a_ivl,
                    rail_a_mid,
                    rail_a_tol: off_top.tolerance,
                    rail_b_curve,
                    rail_b_ivl,
                    rail_b_mid,
                    rail_b_tol: off_bot.tolerance,
                    va_start_key: top_s_key,
                    va_end_key: top_e_key,
                    vb_start_key: bot_s_key,
                    vb_end_key: bot_e_key,
                });
                continue;
            }

            // Manifold (or across-spine) edge between two sheets on the same `SheetSide`.
            let is_across_spine = spine.across_partner.contains_key(&(sheet_a.side, eu_a));
            let is_across_spine_step = spine
                .across_step_partner
                .contains_key(&(sheet_a.side, eu_a));
            let partner_eu = if let Some(&p) = spine.across_partner.get(&(sheet_a.side, eu_a)) {
                Some(p)
            } else if let Some(&p) = spine.across_step_partner.get(&(sheet_a.side, eu_a)) {
                Some(p)
            } else {
                eu1::radial(brep, eu_a)?
            };
            let Some(eu_b_raw) = partner_eu else {
                continue;
            };
            let pair_key = if eu_a < eu_b_raw {
                (sheet_a.side, eu_a, eu_b_raw)
            } else {
                (sheet_a.side, eu_b_raw, eu_a)
            };
            if !seen_pairs.insert(pair_key) {
                continue;
            }

            let Some(fb) = eu1::face(brep, eu_b_raw)? else {
                continue;
            };
            let Some(&sid_b) = plan.by_face.get(&(fb, sheet_a.side)) else {
                continue;
            };
            let Some(sheet_b) = plan.sheets.get(sid_b.0).cloned() else {
                continue;
            };
            let eu_b = if eu1::faceuse(brep, eu_b_raw)? == Some(sheet_b.source_faceuse) {
                eu_b_raw
            } else {
                eu1::mate(brep, eu_b_raw)?.unwrap_or(eu_b_raw)
            };

            let kind = if is_across_spine {
                MitreKind::AcrossSpine
            } else if is_across_spine_step {
                MitreKind::StepWall
            } else {
                classify_edge_pair(k, brep, eu_a, eu_b, &sheet_a, &sheet_b, tol, options)?
            };

            let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
            let cvs = uf_find(&mut spine.ufs, sheet_a.side, vs);
            let cve = uf_find(&mut spine.ufs, sheet_a.side, ve);

            if kind == MitreKind::StepWall {
                let off_a = offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?;
                let off_b_opp = offset_edge_curve(k, brep, eu_b, &sheet_b, tol)?;
                let (vs_b, ve_b) = edgeuse_vertices(brep, eu_b)?;
                let flip_b = if is_across_spine_step {
                    let pa0 = brep.vertex(vs)?.point;
                    let pa1 = brep.vertex(ve)?.point;
                    let pb0 = brep.vertex(vs_b)?.point;
                    let pb1 = brep.vertex(ve_b)?.point;
                    pa0.distance(pb1) + pa1.distance(pb0) <= pa0.distance(pb0) + pa1.distance(pb1)
                } else {
                    true
                };
                let (rail_b_raw, rail_b_raw_ivl) =
                    orient_trimmed_curve(k, off_b_opp.curve, off_b_opp.interval, flip_b)?;
                let rail_a_mid = off_a
                    .curve
                    .evaluate_point(k, off_a.interval.evaluate(0.5))?;
                let rail_b_mid = rail_b_raw.evaluate_point(k, rail_b_raw_ivl.evaluate(0.5))?;
                let step_reach = sheet_a
                    .extension_margin
                    .max(sheet_b.extension_margin)
                    .max(tol * 100.0)
                    * 4.0;
                let (rail_a_curve, rail_a_ivl) =
                    extend_step_rail(k, &off_a.curve, off_a.interval, step_reach, tol)?;
                let (rail_b_curve, rail_b_ivl) =
                    extend_step_rail(k, &rail_b_raw, rail_b_raw_ivl, step_reach, tol)?;

                let rail_a_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;
                let rail_b_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;

                let step_key = |v_canon: VertexId, d: f64| -> CornerKey {
                    let disp_cluster = step_corner_clusters
                        .get(&(v_canon, sheet_a.side))
                        .and_then(|clusters| find_disp_cluster(clusters, d, tol));
                    CornerKey {
                        vertex: v_canon,
                        side: sheet_a.side,
                        disp_cluster,
                    }
                };
                let va_s = step_key(cvs, sheet_a.displacement);
                let va_e = step_key(cve, sheet_a.displacement);
                let (vb_s, vb_e) = if is_across_spine_step {
                    let (vb_s_v, vb_e_v) = if flip_b { (ve_b, vs_b) } else { (vs_b, ve_b) };
                    let cvb_s = uf_find(&mut spine.ufs, sheet_a.side, vb_s_v);
                    let cvb_e = uf_find(&mut spine.ufs, sheet_a.side, vb_e_v);
                    (
                        step_key(cvb_s, sheet_b.displacement),
                        step_key(cvb_e, sheet_b.displacement),
                    )
                } else {
                    (
                        step_key(cvs, sheet_b.displacement),
                        step_key(cve, sheet_b.displacement),
                    )
                };

                vertex_sheets.entry(va_s).or_default().insert(sid_a);
                vertex_sheets.entry(va_e).or_default().insert(sid_a);
                vertex_sheets.entry(vb_s).or_default().insert(sid_b);
                vertex_sheets.entry(vb_e).or_default().insert(sid_b);

                eu_binding.insert(
                    (sid_a, eu_a),
                    OrientedEdge {
                        edge: rail_a_id,
                        direction: EdgeDirection::Forward,
                    },
                );
                eu_binding.insert(
                    (sid_b, eu_b),
                    OrientedEdge {
                        edge: rail_b_id,
                        direction: if flip_b {
                            EdgeDirection::Reversed
                        } else {
                            EdgeDirection::Forward
                        },
                    },
                );

                step_walls.push(PendingStepWall {
                    edge: e_id,
                    sheet_a: sid_a,
                    sheet_b: sid_b,
                    d_a: sheet_a.displacement,
                    d_b: sheet_b.displacement,
                    rail_a_id,
                    rail_b_id,
                    rail_a_curve,
                    rail_a_ivl,
                    rail_a_mid,
                    rail_a_tol: off_a.tolerance,
                    rail_b_curve,
                    rail_b_ivl,
                    rail_b_mid,
                    rail_b_tol: off_b_opp.tolerance,
                    va_start_key: va_s,
                    va_end_key: va_e,
                    vb_start_key: vb_s,
                    vb_end_key: vb_e,
                });
                continue;
            }

            // Shared mitre edge (`Sharp`, `AcrossSpine`, `TangentSame`, or `Seam`).
            let mut expected_mid = expected_edge_midpoint(
                k,
                brep,
                eu_a,
                sheet_a.displacement,
                eu_b,
                sheet_b.displacement,
            )?;
            let prefer_a_only =
                sheet_a.class == SheetClass::Inverted && sheet_b.class != SheetClass::Inverted;
            let prefer_b_only =
                sheet_b.class == SheetClass::Inverted && sheet_a.class != SheetClass::Inverted;
            let expected_quarter = expected_edge_point(
                k,
                brep,
                eu_a,
                sheet_a.displacement,
                eu_b,
                sheet_b.displacement,
                0.25,
                prefer_a_only,
                prefer_b_only,
            )?;
            let expected_tangent_line = match kind {
                MitreKind::Sharp | MitreKind::AcrossSpine => sharp_edge_tangent_line(
                    k,
                    brep,
                    eu_a,
                    sheet_a.displacement,
                    eu_b,
                    sheet_b.displacement,
                    tol,
                )?,
                MitreKind::TangentSame
                | MitreKind::Seam
                | MitreKind::StepWall
                | MitreKind::VertexGraph
                | MitreKind::CornerStep
                | MitreKind::ApexCap => None,
            };
            let (candidates, edge_tol) = match kind {
                MitreKind::Sharp | MitreKind::AcrossSpine => {
                    if kind == MitreKind::Sharp
                        && sheet_a.displacement == 0.0
                        && sheet_b.displacement == 0.0
                    {
                        let off = offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?;
                        (vec![(off.curve, off.interval)], off.tolerance.max(tol))
                    } else {
                        let p0 = brep.vertex(vs)?.point;
                        let p1 = brep.vertex(ve)?.point;
                        let span = p0.distance(p1).max(1.0);
                        let cands = if kind == MitreKind::Sharp {
                            if let Some((open_cands, open_mid)) =
                                edges::tangent_curved_open_mitre_curves(
                                    k, brep, eu_a, eu_b, &sheet_a, &sheet_b, tol, options,
                                )?
                            {
                                expected_mid = open_mid;
                                open_cands
                            } else {
                                sharp_mitre_curves(
                                    k,
                                    &sheet_a,
                                    &sheet_b,
                                    expected_mid,
                                    span,
                                    tol,
                                    options,
                                )?
                            }
                        } else {
                            match sharp_mitre_curves(
                                k,
                                &sheet_a,
                                &sheet_b,
                                expected_mid,
                                span,
                                tol,
                                options,
                            ) {
                                Ok(cands) => cands,
                                Err(err)
                                    if matches!(
                                        err.failure().map(|f| &f.reason),
                                        Some(solidcore_kernel::error::Reason::Offset(
                                            OffsetFailure::FacesApart { .. }
                                        ))
                                    ) =>
                                {
                                    if let Some(spine_face) = spine
                                        .across_spine_face
                                        .get(&(sheet_a.side, eu_a))
                                        .or_else(|| {
                                            spine.across_spine_face.get(&(sheet_a.side, eu_b_raw))
                                        })
                                        .copied()
                                    {
                                        let d = if sheet_a.displacement == 0.0 {
                                            sheet_b.displacement
                                        } else {
                                            sheet_a.displacement
                                        };
                                        return Err(Failure::new(
                                            OP,
                                            OffsetFailure::Collapses {
                                                face: spine_face,
                                                distance: d,
                                                radius: d.abs(),
                                            },
                                        )
                                        .into_error());
                                    }
                                    return Err(err);
                                }
                                Err(err) => return Err(err),
                            }
                        };
                        let etol = sheet_a.tolerance.max(sheet_b.tolerance).max(tol);
                        (cands, etol)
                    }
                }
                MitreKind::TangentSame
                | MitreKind::Seam
                | MitreKind::StepWall
                | MitreKind::VertexGraph
                | MitreKind::ApexCap
                | MitreKind::CornerStep => {
                    let ball_uses_b = kind == MitreKind::TangentSame
                        && matches!(sheet_a.base_surface.kind(), SurfaceKind::BallPatch(_))
                        && matches!(
                            sheet_b.base_surface.kind(),
                            SurfaceKind::Plane(_) | SurfaceKind::Cone(_)
                        );
                    let mut off = if ball_uses_b {
                        let off_b = offset_edge_curve(k, brep, eu_b, &sheet_b, tol)?;
                        let rev = eu1::orientation(brep, eu_a)? != eu1::orientation(brep, eu_b)?;
                        let (curve, interval) =
                            orient_trimmed_curve(k, off_b.curve, off_b.interval, rev)?;
                        edges::OffsetEdgeCurve {
                            curve,
                            interval,
                            tolerance: off_b.tolerance,
                        }
                    } else {
                        offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?
                    };
                    if kind == MitreKind::TangentSame {
                        let ps_a = match surface_for_incidence_proof(k, &sheet_a.extended_surface)?
                        {
                            Some(s) => Some(s),
                            None => surface_for_incidence_proof(k, &sheet_a.base_surface)?,
                        };
                        let ps_b = match surface_for_incidence_proof(k, &sheet_b.extended_surface)?
                        {
                            Some(s) => Some(s),
                            None => surface_for_incidence_proof(k, &sheet_b.base_surface)?,
                        };
                        if let (Some(ref pa), Some(ref pb)) = (ps_a, ps_b) {
                            let max_sheet_tol = sheet_a.tolerance.max(sheet_b.tolerance);
                            let base_tol = (off.tolerance + max_sheet_tol).max(tol);
                            if !curve_on_surfaces(k, &off.curve, off.interval, [pa, pb], base_tol)?
                            {
                                let alt_res = if ball_uses_b {
                                    offset_edge_curve(k, brep, eu_a, &sheet_a, tol)
                                } else {
                                    match offset_edge_curve(k, brep, eu_b, &sheet_b, tol) {
                                        Ok(off_b) => {
                                            let rev = eu1::orientation(brep, eu_a)?
                                                != eu1::orientation(brep, eu_b)?;
                                            let (curve, interval) = orient_trimmed_curve(
                                                k,
                                                off_b.curve,
                                                off_b.interval,
                                                rev,
                                            )?;
                                            Ok(edges::OffsetEdgeCurve {
                                                curve,
                                                interval,
                                                tolerance: off_b.tolerance,
                                            })
                                        }
                                        Err(e) => Err(e),
                                    }
                                };
                                let mut replaced = false;
                                match alt_res {
                                    Ok(alt) => {
                                        let alt_tol = (alt.tolerance + max_sheet_tol).max(tol);
                                        if curve_on_surfaces(
                                            k,
                                            &alt.curve,
                                            alt.interval,
                                            [pa, pb],
                                            alt_tol,
                                        )? {
                                            off = alt;
                                            replaced = true;
                                        }
                                    }
                                    Err(e) if e.is_cancelled() => return Err(e),
                                    Err(_) => {}
                                }
                                if !replaced {
                                    for mult in [2.0, 4.0, 8.0] {
                                        let cand_tol = (base_tol * mult).min(1e-3);
                                        if cand_tol > off.tolerance
                                            && curve_on_surfaces(
                                                k,
                                                &off.curve,
                                                off.interval,
                                                [pa, pb],
                                                cand_tol,
                                            )?
                                        {
                                            off.tolerance = cand_tol;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let reach = if kind == MitreKind::TangentSame
                        && matches!(off.curve.kind(), CurveKind::Line(_))
                    {
                        sheet_a.extension_margin.max(sheet_b.extension_margin)
                            + sheet_a.displacement.abs().max(sheet_b.displacement.abs()) * 2.0
                            + 1.0
                    } else {
                        sheet_a
                            .extension_margin
                            .max(sheet_b.extension_margin)
                            .max(tol * 100.0)
                            * 4.0
                    };
                    let ext = extend_offset_candidate(k, &off.curve, off.interval, reach)?;
                    (vec![ext], off.tolerance)
                }
            };

            let mitre_id = MitreEdgeId(next_edge_idx);
            next_edge_idx += 1;

            let key_for = |v_c: VertexId| -> CornerKey {
                let disp_cluster = step_corner_clusters
                    .get(&(v_c, sheet_a.side))
                    .map(|clusters| {
                        let ca = find_disp_cluster(clusters, sheet_a.displacement, tol);
                        let cb = find_disp_cluster(clusters, sheet_b.displacement, tol);
                        match (ca, cb) {
                            (Some(ia), Some(ib)) => {
                                if (sheet_a.displacement - sheet_b.displacement).abs() > tol
                                    && sheet_b.displacement.abs() < sheet_a.displacement.abs()
                                {
                                    ib
                                } else {
                                    ia
                                }
                            }
                            (Some(ia), None) => ia,
                            (None, Some(ib)) => ib,
                            (None, None) => 0,
                        }
                    });
                CornerKey {
                    vertex: v_c,
                    side: sheet_a.side,
                    disp_cluster,
                }
            };

            let ks = key_for(cvs);
            let ke = key_for(cve);

            vertex_sheets.entry(ks).or_default().insert(sid_a);
            vertex_sheets.entry(ks).or_default().insert(sid_b);
            vertex_sheets.entry(ke).or_default().insert(sid_a);
            vertex_sheets.entry(ke).or_default().insert(sid_b);

            if sid_a != sid_b {
                let adj = if sid_a < sid_b {
                    (sid_a, sid_b)
                } else {
                    (sid_b, sid_a)
                };
                vertex_adj_pairs.entry(ks).or_default().insert(adj);
                vertex_adj_pairs.entry(ke).or_default().insert(adj);
                let conv = if kind == MitreKind::Sharp {
                    edge_pair_convexity(k, brep, eu_a, eu_b, options.tangency_tol_rad)?
                } else {
                    0
                };
                if conv != 0 {
                    vertex_pair_convexity
                        .entry(ks)
                        .or_default()
                        .insert(adj, conv);
                    vertex_pair_convexity
                        .entry(ke)
                        .or_default()
                        .insert(adj, conv);
                }
            }

            eu_binding.insert(
                (sid_a, eu_a),
                OrientedEdge {
                    edge: mitre_id,
                    direction: EdgeDirection::Forward,
                },
            );
            eu_binding.insert(
                (sid_b, eu_b),
                OrientedEdge {
                    edge: mitre_id,
                    direction: EdgeDirection::Reversed,
                },
            );

            shared_edges.push(PendingSharedEdge {
                mitre_id,
                kind,
                sheet_a: sid_a,
                sheet_b: sid_b,
                v_start_key: ks,
                v_end_key: ke,
                expected_mid,
                expected_quarter,
                expected_tangent_line,
                edge_tol,
                candidates,
            });
        }
    }

    // 6. Solve every vertex corner (rank-1/rank-2, k = 3, and k >= 4 vertex mitre graphs).
    let mut corner_shared_edges: BTreeMap<CornerKey, Vec<usize>> = BTreeMap::new();
    for (idx, se) in shared_edges.iter().enumerate() {
        corner_shared_edges
            .entry(se.v_start_key)
            .or_default()
            .push(idx);
        if se.v_end_key != se.v_start_key {
            corner_shared_edges
                .entry(se.v_end_key)
                .or_default()
                .push(idx);
        }
    }

    let mut corner_step_rails: BTreeMap<CornerKey, Vec<(SheetId, usize, bool)>> = BTreeMap::new();
    for (idx, sw) in step_walls.iter().enumerate() {
        corner_step_rails
            .entry(sw.va_start_key)
            .or_default()
            .push((sw.sheet_a, idx, true));
        if sw.va_end_key != sw.va_start_key {
            corner_step_rails
                .entry(sw.va_end_key)
                .or_default()
                .push((sw.sheet_a, idx, true));
        }
        corner_step_rails
            .entry(sw.vb_start_key)
            .or_default()
            .push((sw.sheet_b, idx, false));
        if sw.vb_end_key != sw.vb_start_key {
            corner_step_rails
                .entry(sw.vb_end_key)
                .or_default()
                .push((sw.sheet_b, idx, false));
        }
    }

    let mut out_vertices: Vec<MitreVertex> = Vec::new();
    let mut corner_vertex_ids: BTreeMap<CornerKey, Vec<MitreVertexId>> = BTreeMap::new();
    let mut corner_solutions: BTreeMap<CornerKey, vertices::VertexSolution> = BTreeMap::new();
    let mut extra_edges: Vec<MitreEdge> = Vec::new();
    let mut sheet_splice_adj: SheetSpliceAdj = BTreeMap::new();

    // Thicken lamina corners whose rails may meet the shared mitre at two points (#32027).
    let lamina_corners = if plan.is_thicken {
        corners::find_lamina_corners(
            &vertex_sheets,
            &corner_shared_edges,
            &shared_edges,
            &step_walls,
        )
    } else {
        BTreeMap::new()
    };
    let mut split_segments: BTreeMap<(MitreVertexId, MitreVertexId), corners::SplitSegment> =
        BTreeMap::new();
    let mut vertex_graph_corners = Vec::new();

    for (ckey, sids) in &vertex_sheets {
        k.check_cancelled(OP)?;
        let orig_pt = brep.vertex(ckey.vertex)?.point;
        let orig_v_tol = vertex::tolerance(brep, ckey.vertex)?.max(tol);

        let mut inc_sheets: Vec<&PreparedSheet> = Vec::new();
        for &sid in sids {
            if let Some(s) = plan.sheets.get(sid.0) {
                inc_sheets.push(s);
            }
        }
        let adj = vertex_adj_pairs.get(ckey).cloned().unwrap_or_default();

        let mut inc_curves: Vec<(SheetId, SheetId, &Curve, Extent1d)> = Vec::new();
        if let Some(edge_indices) = corner_shared_edges.get(ckey) {
            for &idx in edge_indices {
                if let Some(se) = shared_edges.get(idx) {
                    for (c, ivl) in &se.candidates {
                        inc_curves.push((se.sheet_a, se.sheet_b, c, *ivl));
                    }
                }
            }
        }
        if let Some(rails) = corner_step_rails.get(ckey) {
            for &(sid, sw_idx, is_a) in rails {
                if let Some(sw) = step_walls.get(sw_idx) {
                    if is_a {
                        inc_curves.push((sid, sid, &sw.rail_a_curve, sw.rail_a_ivl));
                    } else {
                        inc_curves.push((sid, sid, &sw.rail_b_curve, sw.rail_b_ivl));
                    }
                }
            }
        }

        if let Some(cap) = apex_caps.iter_mut().find(|c| c.corner_key == *ckey) {
            let mut v_rad_cand: Option<Vec3> = None;
            if let Some(edge_indices) = corner_shared_edges.get(ckey) {
                'seam_probe: for &idx in edge_indices {
                    if let Some(se) = shared_edges.get(idx) {
                        for (c, ivl) in &se.candidates {
                            let p_mid = c.evaluate_point(k, ivl.evaluate(0.5))?;
                            let diff = p_mid - cap.apex_pt;
                            let radial = diff - cap.u_axis * diff.dot(cap.u_axis);
                            if let Ok(unit) = radial.unitize() {
                                v_rad_cand = Some(unit);
                                break 'seam_probe;
                            }
                        }
                        let diff = se.expected_mid - cap.apex_pt;
                        let radial = diff - cap.u_axis * diff.dot(cap.u_axis);
                        if let Ok(unit) = radial.unitize() {
                            v_rad_cand = Some(unit);
                            break 'seam_probe;
                        }
                    }
                }
            }
            let cone_x_fallback = plan
                .sheets
                .get(cap.sheet_id.0)
                .and_then(|s| match s.source_surface.kind() {
                    SurfaceKind::Cone(cone) => cone.rev.position.x_axis().unitize().ok(),
                    _ => None,
                })
                .unwrap_or_else(|| Vec3::new(1.0, 0.0, 0.0));
            let cap_x = v_rad_cand.unwrap_or(cone_x_fallback);
            let v_tan_pt = cap.c_tan + cap_x * cap.r_tan;

            let vid = MitreVertexId(out_vertices.len());
            out_vertices.push(MitreVertex {
                id: vid,
                point: v_tan_pt,
                tolerance: orig_v_tol,
                provenance: VertexProvenance::InputVertex(cap.v_apex),
            });
            cap.v_tan_id = Some(vid);
            cap.cap_x = Some(cap_x);

            corner_vertex_ids.insert(*ckey, vec![vid]);
            corner_solutions.insert(
                *ckey,
                vertices::VertexSolution {
                    vertices: vec![vertices::LocalCornerVertex {
                        point: v_tan_pt,
                        sheets: sids.iter().copied().collect(),
                        tolerance: 0.0,
                    }],
                    graph_edges: Vec::new(),
                },
            );
            continue;
        }

        let meet = match lamina_corners.get(ckey) {
            Some(corner) => match corners::split_lamina_corner(
                k,
                corner,
                &plan.sheets,
                &step_walls,
                &shared_edges,
                orig_pt,
                tol,
            )? {
                Ok(meet) => Some(meet),
                // Deliberate: the vertex graph is the construction's path for this corner
                // before the convention (main's result), so a corner the convention cannot
                // solve still builds as it did; the cause is recorded, not dropped.
                Err(cause) => {
                    vertex_graph_corners.push(VertexGraphCorner {
                        vertex: ckey.vertex,
                        cause,
                    });
                    None
                }
            },
            None => None,
        };
        let empty_pair_conv = BTreeMap::new();
        let pair_conv = vertex_pair_convexity.get(ckey).unwrap_or(&empty_pair_conv);
        let sol = match &meet {
            Some(meet) => meet.solution(),
            None => solve_vertex_mitre_with_convexity(
                k,
                orig_pt,
                &inc_sheets,
                &adj,
                pair_conv,
                &inc_curves,
                tol,
                options,
            )?,
        };

        let mut allocated = Vec::new();
        let prov = if ckey.disp_cluster.is_some() {
            VertexProvenance::StepCorner(ckey.vertex)
        } else {
            VertexProvenance::InputVertex(ckey.vertex)
        };
        for lcv in &sol.vertices {
            let vid = MitreVertexId(out_vertices.len());
            out_vertices.push(MitreVertex {
                id: vid,
                point: lcv.point,
                tolerance: orig_v_tol.max(lcv.tolerance),
                provenance: prov,
            });
            allocated.push(vid);
        }

        for ge in &sol.graph_edges {
            if let (Some(&v0), Some(&v1)) = (allocated.get(ge.start_idx), allocated.get(ge.end_idx))
            {
                let eid = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;
                extra_edges.push(MitreEdge {
                    id: eid,
                    kind: MitreKind::VertexGraph,
                    curve_3d: ge.curve_3d.clone(),
                    interval: ge.interval,
                    start: v0,
                    end: v1,
                    tolerance: ge.tolerance,
                });
                let fwd = OrientedEdge {
                    edge: eid,
                    direction: EdgeDirection::Forward,
                };
                let rev = OrientedEdge {
                    edge: eid,
                    direction: EdgeDirection::Reversed,
                };
                add_sheet_splice(&mut sheet_splice_adj, ge.sheet_a, v0, v1, fwd);
                add_sheet_splice(&mut sheet_splice_adj, ge.sheet_a, v1, v0, rev);
                if ge.sheet_b != ge.sheet_a {
                    add_sheet_splice(&mut sheet_splice_adj, ge.sheet_b, v0, v1, fwd);
                    add_sheet_splice(&mut sheet_splice_adj, ge.sheet_b, v1, v0, rev);
                }
            }
        }

        if let Some(split) = meet.as_ref().and_then(corners::CornerMeet::split) {
            let (Some(&far_v), Some(&near_v)) = (
                allocated.get(corners::FAR_VERTEX),
                allocated.get(corners::NEAR_VERTEX),
            ) else {
                return Err(failed(OffsetFailure::VertexNotGiven));
            };
            let eid = MitreEdgeId(next_edge_idx);
            next_edge_idx += 1;
            extra_edges.push(MitreEdge {
                id: eid,
                kind: MitreKind::CornerStep,
                curve_3d: split.segment.clone(),
                interval: split.segment_ivl,
                start: near_v,
                end: far_v,
                tolerance: split.segment_tol,
            });
            split_segments.insert(
                corners::ordered(near_v, far_v),
                corners::SplitSegment {
                    edge: eid,
                    far: split.far,
                },
            );
        }

        corner_vertex_ids.insert(*ckey, allocated);
        corner_solutions.insert(*ckey, sol);
    }

    let resolve_pair_vertex =
        |ckey: CornerKey, sa: SheetId, sb: SheetId| -> Option<MitreVertexId> {
            let sol = corner_solutions.get(&ckey)?;
            let idx = sol.vertex_for_pair(sa, sb)?;
            corner_vertex_ids.get(&ckey)?.get(idx).copied()
        };

    let resolve_sheet_vertex = |ckey: CornerKey, s: SheetId| -> Option<MitreVertexId> {
        let sol = corner_solutions.get(&ckey)?;
        let idx = sol.vertex_for_sheet(s)?;
        corner_vertex_ids.get(&ckey)?.get(idx).copied()
    };

    // 7. Finalize trimmed MitreEdges for shared edges and step walls.
    let mut final_edges: BTreeMap<MitreEdgeId, MitreEdge> = BTreeMap::new();
    for ee in extra_edges {
        final_edges.insert(ee.id, ee);
    }

    // Detect exact point collapse (e.g. a cube shelled at its exact half-width where all
    // open edges shrink to a single center vertex) before trimming individual curves.
    if !shared_edges.is_empty() && step_walls.is_empty() && final_edges.is_empty() {
        let mut all_zero_span = true;
        for se in &shared_edges {
            k.check_cancelled(OP)?;
            if se.v_start_key == se.v_end_key {
                all_zero_span = false;
                break;
            }
            let Some(vs_id) = resolve_pair_vertex(se.v_start_key, se.sheet_a, se.sheet_b) else {
                all_zero_span = false;
                break;
            };
            let Some(ve_id) = resolve_pair_vertex(se.v_end_key, se.sheet_a, se.sheet_b) else {
                all_zero_span = false;
                break;
            };
            let Some(vs_pt) = out_vertices.get(vs_id.0).map(|v| v.point) else {
                all_zero_span = false;
                break;
            };
            let Some(ve_pt) = out_vertices.get(ve_id.0).map(|v| v.point) else {
                all_zero_span = false;
                break;
            };
            if vs_pt.distance(ve_pt) > tol.max(se.edge_tol) {
                all_zero_span = false;
                break;
            }
        }
        if all_zero_span {
            let distance = match spec {
                OffsetSpec::Shell { thickness, .. } => *thickness,
                OffsetSpec::SolidOffset { distance } => *distance,
                OffsetSpec::Thicken { d1, d2 } => (*d2 - *d1).abs(),
                OffsetSpec::PerFace { displacements } => displacements
                    .values()
                    .copied()
                    .fold(0.0_f64, |acc, d| acc.max(d.abs())),
            };
            return Err(
                Failure::new(OP, OffsetFailure::ShellLeavesNoCavity { distance })
                    .with_status(SM_ERR_INVALID_INPUT)
                    .into_error(),
            );
        }
    }

    let mut collapsed_edges: BTreeSet<MitreEdgeId> = BTreeSet::new();

    // Coalesce `MitreVertexId`s across edges whose offset endpoints already coincide within
    // edge tolerance so Step 9 sees matching consecutive vertices across collapsed edges instead
    // of failing with `missing vertex-graph splice path in offset sheet loop`.
    let v_count = out_vertices.len();
    let mut coalesced_shift: Vec<f64> = vec![0.0; v_count];
    if !plan.is_thicken && v_count > 1 {
        let mut parent: Vec<usize> = (0..v_count).collect();
        let uf_find_v = |parent: &[usize], mut x: usize| -> usize {
            let mut steps = 0usize;
            while let Some(&p) = parent.get(x) {
                if p == x || steps > v_count {
                    break;
                }
                x = p;
                steps += 1;
            }
            x
        };

        let mut did_union = false;
        let max_iters = v_count.saturating_add(1);
        for _ in 0..max_iters {
            k.check_cancelled(OP)?;
            let mut changed_round = false;

            for se in &shared_edges {
                if se.v_start_key == se.v_end_key {
                    continue;
                }
                let Some(vs) = resolve_pair_vertex(se.v_start_key, se.sheet_a, se.sheet_b) else {
                    continue;
                };
                let Some(ve) = resolve_pair_vertex(se.v_end_key, se.sheet_a, se.sheet_b) else {
                    continue;
                };
                let rs = uf_find_v(&parent, vs.0);
                let re = uf_find_v(&parent, ve.0);
                let collapse_tol = tol.max(se.edge_tol);
                let is_collapsed = rs == re
                    || matches!(
                        (out_vertices.get(rs), out_vertices.get(re)),
                        (Some(ps), Some(pe)) if ps.point.distance(pe.point) <= collapse_tol
                    );
                if is_collapsed {
                    collapsed_edges.insert(se.mitre_id);
                    if rs != re {
                        let (keep, drop) = if rs < re { (rs, re) } else { (re, rs) };
                        if let Some(slot) = parent.get_mut(drop) {
                            *slot = keep;
                            changed_round = true;
                            did_union = true;
                        }
                    }
                }
            }

            let extra_ids: Vec<MitreEdgeId> = final_edges.keys().copied().collect();
            for eid in extra_ids {
                let Some(ee) = final_edges.get(&eid) else {
                    continue;
                };
                let rs = uf_find_v(&parent, ee.start.0);
                let re = uf_find_v(&parent, ee.end.0);
                let collapse_tol = tol.max(ee.tolerance);
                let is_collapsed = rs == re
                    || matches!(
                        (out_vertices.get(rs), out_vertices.get(re)),
                        (Some(ps), Some(pe)) if ps.point.distance(pe.point) <= collapse_tol
                    );
                if is_collapsed && rs != re {
                    let (keep, drop) = if rs < re { (rs, re) } else { (re, rs) };
                    if let Some(slot) = parent.get_mut(drop) {
                        *slot = keep;
                        changed_round = true;
                        did_union = true;
                    }
                }
            }

            for sw in &step_walls {
                if sw.va_start_key == sw.va_end_key {
                    continue;
                }
                let (Some(va_s), Some(va_e), Some(vb_s), Some(vb_e)) = (
                    resolve_sheet_vertex(sw.va_start_key, sw.sheet_a),
                    resolve_sheet_vertex(sw.va_end_key, sw.sheet_a),
                    resolve_sheet_vertex(sw.vb_start_key, sw.sheet_b),
                    resolve_sheet_vertex(sw.vb_end_key, sw.sheet_b),
                ) else {
                    continue;
                };
                let ras = uf_find_v(&parent, va_s.0);
                let rae = uf_find_v(&parent, va_e.0);
                let rbs = uf_find_v(&parent, vb_s.0);
                let rbe = uf_find_v(&parent, vb_e.0);
                let a_collapsed = ras == rae
                    || matches!(
                        (out_vertices.get(ras), out_vertices.get(rae)),
                        (Some(ps), Some(pe)) if ps.point.distance(pe.point) <= tol.max(sw.rail_a_tol)
                    );
                let b_collapsed = rbs == rbe
                    || matches!(
                        (out_vertices.get(rbs), out_vertices.get(rbe)),
                        (Some(ps), Some(pe)) if ps.point.distance(pe.point) <= tol.max(sw.rail_b_tol)
                    );
                if a_collapsed && b_collapsed {
                    collapsed_edges.insert(sw.rail_a_id);
                    collapsed_edges.insert(sw.rail_b_id);
                    if ras != rae {
                        let (keep, drop) = if ras < rae { (ras, rae) } else { (rae, ras) };
                        if let Some(slot) = parent.get_mut(drop) {
                            *slot = keep;
                            changed_round = true;
                            did_union = true;
                        }
                    }
                    if rbs != rbe {
                        let (keep, drop) = if rbs < rbe { (rbs, rbe) } else { (rbe, rbs) };
                        if let Some(slot) = parent.get_mut(drop) {
                            *slot = keep;
                            changed_round = true;
                            did_union = true;
                        }
                    }
                }
            }

            if !changed_round {
                break;
            }
        }

        if did_union {
            let mut new_vertices: Vec<MitreVertex> = Vec::new();
            let mut root_to_new: Vec<Option<MitreVertexId>> = vec![None; v_count];
            let mut old_to_new: Vec<MitreVertexId> = vec![MitreVertexId(0); v_count];

            for idx in 0..v_count {
                let r = uf_find_v(&parent, idx);
                let new_id = if let Some(Some(existing)) = root_to_new.get(r).copied() {
                    existing
                } else {
                    let nid = MitreVertexId(new_vertices.len());
                    if let Some(rep) = out_vertices.get(r).cloned() {
                        new_vertices.push(MitreVertex { id: nid, ..rep });
                    }
                    if let Some(slot) = root_to_new.get_mut(r) {
                        *slot = Some(nid);
                    }
                    nid
                };
                if let Some(slot) = old_to_new.get_mut(idx) {
                    *slot = new_id;
                }
            }

            coalesced_shift = vec![0.0; new_vertices.len()];
            for (old_idx, member) in out_vertices.iter().enumerate() {
                if let Some(&nid) = old_to_new.get(old_idx) {
                    let move_dist = new_vertices
                        .get(nid.0)
                        .map_or(0.0, |rep| rep.point.distance(member.point));
                    if let Some(slot) = coalesced_shift.get_mut(nid.0) {
                        *slot = (*slot).max(move_dist);
                    }
                    if let Some(rep) = new_vertices.get_mut(nid.0) {
                        rep.tolerance = rep.tolerance.max(member.tolerance).max(move_dist);
                    }
                }
            }
            out_vertices = new_vertices;

            for vlist in corner_vertex_ids.values_mut() {
                for vid in vlist {
                    if let Some(&nid) = old_to_new.get(vid.0) {
                        *vid = nid;
                    }
                }
            }

            let mut remapped_final: BTreeMap<MitreEdgeId, MitreEdge> = BTreeMap::new();
            for (eid, mut ee) in final_edges {
                if let Some(&ns) = old_to_new.get(ee.start.0) {
                    ee.start = ns;
                }
                if let Some(&ne) = old_to_new.get(ee.end.0) {
                    ee.end = ne;
                }
                let shift_s = coalesced_shift.get(ee.start.0).copied().unwrap_or(0.0);
                let shift_e = coalesced_shift.get(ee.end.0).copied().unwrap_or(0.0);
                ee.tolerance = ee.tolerance.max(shift_s).max(shift_e);
                if ee.start == ee.end {
                    collapsed_edges.insert(eid);
                } else {
                    remapped_final.insert(eid, ee);
                }
            }
            final_edges = remapped_final;

            let old_adj = std::mem::take(&mut sheet_splice_adj);
            for ((sid, v_from), entries) in old_adj {
                let nv_from = old_to_new.get(v_from.0).copied().unwrap_or(v_from);
                for (v_to, oe) in entries {
                    let nv_to = old_to_new.get(v_to.0).copied().unwrap_or(v_to);
                    if nv_from != nv_to && final_edges.contains_key(&oe.edge) {
                        add_sheet_splice(&mut sheet_splice_adj, sid, nv_from, nv_to, oe);
                    }
                }
            }
        }
    }

    let resolve_pair_vertex =
        |ckey: CornerKey, sa: SheetId, sb: SheetId| -> Option<MitreVertexId> {
            let sol = corner_solutions.get(&ckey)?;
            let idx = sol.vertex_for_pair(sa, sb)?;
            corner_vertex_ids.get(&ckey)?.get(idx).copied()
        };

    let resolve_sheet_vertex = |ckey: CornerKey, s: SheetId| -> Option<MitreVertexId> {
        let sol = corner_solutions.get(&ckey)?;
        let idx = sol.vertex_for_sheet(s)?;
        corner_vertex_ids.get(&ckey)?.get(idx).copied()
    };

    for se in &shared_edges {
        k.check_cancelled(OP)?;
        if collapsed_edges.contains(&se.mitre_id) {
            continue;
        }
        let v_start = resolve_pair_vertex(se.v_start_key, se.sheet_a, se.sheet_b)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let v_end = resolve_pair_vertex(se.v_end_key, se.sheet_a, se.sheet_b)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;

        let p_start = out_vertices
            .get(v_start.0)
            .map(|v| v.point)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let p_end = out_vertices
            .get(v_end.0)
            .map(|v| v.point)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;

        let shift_s = coalesced_shift.get(v_start.0).copied().unwrap_or(0.0);
        let shift_e = coalesced_shift.get(v_end.0).copied().unwrap_or(0.0);
        let v_tol_s = out_vertices.get(v_start.0).map_or(0.0, |v| v.tolerance);
        let v_tol_e = out_vertices.get(v_end.0).map_or(0.0, |v| v.tolerance);
        let v_excess = if v_tol_s > tol || v_tol_e > tol {
            v_tol_s.max(v_tol_e) * (1.0 + 1e-6)
        } else {
            0.0
        };
        let mut edge_tol = se.edge_tol.max(shift_s).max(shift_e).max(v_excess);
        let sel_tol = tol.max(edge_tol);
        if !plan.is_thicken
            && se.v_start_key != se.v_end_key
            && (v_start == v_end || p_start.distance(p_end) <= sel_tol)
        {
            collapsed_edges.insert(se.mitre_id);
            continue;
        }

        let anchor_mid = if v_start == v_end {
            se.expected_mid
        } else if let Some((lp, ld)) = se.expected_tangent_line {
            let chord_mid = Point3::new(
                0.5 * (p_start.x + p_end.x),
                0.5 * (p_start.y + p_end.y),
                0.5 * (p_start.z + p_end.z),
            );
            lp + ld * (chord_mid - lp).dot(ld)
        } else {
            se.expected_mid
        };

        let mut trim_tol = sel_tol;
        let selected_cand = match select_curve_for_endpoints(
            k,
            &se.candidates,
            p_start,
            p_end,
            anchor_mid,
            sel_tol,
        )? {
            Some(c) => Some((c.0.clone(), c.1)),
            None if matches!(se.kind, MitreKind::Sharp | MitreKind::TangentSame) => {
                let mut found: Option<(Curve, Extent1d)> = None;
                for &cand_tol in &[sel_tol * 2.0, sel_tol * 5.0, sel_tol * 25.0, 1e-3] {
                    if cand_tol <= sel_tol || cand_tol > 1e-3 + 1e-12 {
                        continue;
                    }
                    if let Some(c) = select_curve_for_endpoints(
                        k,
                        &se.candidates,
                        p_start,
                        p_end,
                        anchor_mid,
                        cand_tol,
                    )? {
                        edge_tol = edge_tol.max(cand_tol);
                        trim_tol = trim_tol.max(cand_tol);
                        found = Some((c.0.clone(), c.1));
                        break;
                    }
                }
                if found.is_none()
                    && (se.kind == MitreKind::TangentSame
                        || (se.kind == MitreKind::Sharp && se.candidates.len() == 1))
                {
                    if let Some((cand_curve, cand_ivl)) = se.candidates.first() {
                        for sheet_opt in
                            [plan.sheets.get(se.sheet_a.0), plan.sheets.get(se.sheet_b.0)]
                        {
                            let (ext_c, ext_ivl, ext_tol) = trim_or_extend_step_rail(
                                k, cand_curve, *cand_ivl, p_start, p_end, anchor_mid, sheet_opt,
                                sel_tol,
                            )?;
                            let check_tol = sel_tol.max(ext_tol);
                            if select_curve_for_endpoints(
                                k,
                                &[(ext_c.clone(), ext_ivl)],
                                p_start,
                                p_end,
                                anchor_mid,
                                check_tol,
                            )?
                            .is_some()
                            {
                                edge_tol = edge_tol.max(ext_tol);
                                trim_tol = trim_tol.max(ext_tol);
                                found = Some((ext_c, ext_ivl));
                                break;
                            } else if std::env::var_os("DIAG_OPS").is_some() {
                                let c0 = ext_c.evaluate_point(k, ext_ivl.min())?;
                                let c1 = ext_c.evaluate_point(k, ext_ivl.max())?;
                                eprintln!(
                                    "DIAG_OPS trim_or_extend_step_rail miss: edge={:?} kind={:?} d0={} d1={} ext_tol={} check_tol={}",
                                    se.mitre_id,
                                    cand_curve.kind(),
                                    c0.distance(p_start).min(c0.distance(p_end)),
                                    c1.distance(p_start).min(c1.distance(p_end)),
                                    ext_tol,
                                    check_tol
                                );
                            }
                        }
                    }
                }
                if found.is_none() && se.kind == MitreKind::Sharp {
                    if let (Some(sa), Some(sb)) =
                        (plan.sheets.get(se.sheet_a.0), plan.sheets.get(se.sheet_b.0))
                    {
                        if let Some(circle) =
                            edges::cone_plane_perpendicular_circle(k, sa, sb, tol)?
                        {
                            let ivl = circle.natural_interval();
                            let fallback = vec![(circle, ivl)];
                            found = select_curve_for_endpoints(
                                k, &fallback, p_start, p_end, anchor_mid, sel_tol,
                            )?
                            .map(|c| (c.0.clone(), c.1));
                        }
                        if found.is_none() && v_start != v_end && p_start.distance(p_end) > sel_tol
                        {
                            let line = Curve::from(Line::from_points(p_start, p_end, 3));
                            let line_ivl = line.natural_interval();
                            let pa = surface_for_incidence_proof(k, &sa.extended_surface)?
                                .unwrap_or_else(|| sa.extended_surface.clone());
                            let pb = surface_for_incidence_proof(k, &sb.extended_surface)?
                                .unwrap_or_else(|| sb.extended_surface.clone());
                            let line_tol = sa.tolerance.max(sb.tolerance).max(tol).max(1e-3);
                            if curve_on_surfaces(k, &line, line_ivl, [&pa, &pb], line_tol)? {
                                edge_tol = edge_tol.max(line_tol);
                                trim_tol = trim_tol.max(line_tol);
                                found = Some((line, line_ivl));
                            }
                        }
                    }
                }
                found
            }
            None if se.kind == MitreKind::Seam => {
                if let Some((cand_curve, cand_ivl)) = se.candidates.first() {
                    let (ext_c, ext_ivl, ext_tol) = trim_or_extend_step_rail(
                        k,
                        cand_curve,
                        *cand_ivl,
                        p_start,
                        p_end,
                        anchor_mid,
                        plan.sheets.get(se.sheet_a.0),
                        sel_tol,
                    )?;
                    let check_tol = sel_tol.max(ext_tol);
                    if select_curve_for_endpoints(
                        k,
                        &[(ext_c.clone(), ext_ivl)],
                        p_start,
                        p_end,
                        anchor_mid,
                        check_tol,
                    )?
                    .is_some()
                    {
                        edge_tol = edge_tol.max(ext_tol);
                        Some((ext_c, ext_ivl))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            None => None,
        };
        let (curve_3d, ivl) = selected_cand.ok_or_else(|| {
            if std::env::var_os("DIAG_OPS").is_some() {
                eprintln!(
                    "DIAG_OPS selected_cand None: edge={:?} kind={:?} cands={} p_start={:?} p_end={:?} sel_tol={:e}",
                    se.mitre_id,
                    se.kind,
                    se.candidates.len(),
                    p_start,
                    p_end,
                    sel_tol
                );
            }
            let src_face = plan
                .sheets
                .get(se.sheet_a.0)
                .map_or(FaceId::from_index(0), |s| s.source_face);
            let disp = plan
                .sheets
                .get(se.sheet_a.0)
                .map_or(0.0, |s| s.displacement);
            failed(OffsetFailure::NotCertified {
                face: src_face,
                distance: disp,
            })
        })?;

        let (trimmed_curve, trimmed_ivl) = trim_curve_between_points(
            k,
            &curve_3d,
            ivl,
            p_start,
            p_end,
            Some(anchor_mid),
            trim_tol,
        )?;
        let (trimmed_curve, trimmed_ivl) = if v_start == v_end {
            let q_fwd = trimmed_curve.evaluate_point(k, trimmed_ivl.evaluate(0.25))?;
            let q_rev = trimmed_curve.evaluate_point(k, trimmed_ivl.evaluate(0.75))?;
            if q_rev.distance(se.expected_quarter) < q_fwd.distance(se.expected_quarter) {
                orient_trimmed_curve(k, trimmed_curve, trimmed_ivl, true)?
            } else {
                (trimmed_curve, trimmed_ivl)
            }
        } else {
            (trimmed_curve, trimmed_ivl)
        };

        if matches!(se.kind, MitreKind::TangentSame | MitreKind::Sharp) {
            let ps_a = plan
                .sheets
                .get(se.sheet_a.0)
                .map(|sh| surface_for_incidence_proof(k, &sh.extended_surface))
                .transpose()?
                .flatten();
            let ps_b = plan
                .sheets
                .get(se.sheet_b.0)
                .map(|sh| surface_for_incidence_proof(k, &sh.extended_surface))
                .transpose()?
                .flatten();
            if let (Some(ref pa), Some(ref pb)) = (ps_a, ps_b) {
                let sheet_tol_a = plan.sheets.get(se.sheet_a.0).map_or(0.0, |s| s.tolerance);
                let sheet_tol_b = plan.sheets.get(se.sheet_b.0).map_or(0.0, |s| s.tolerance);
                let cur_limit = (edge_tol + sheet_tol_a.min(sheet_tol_b)).max(tol);
                if !curve_on_surfaces(k, &trimmed_curve, trimmed_ivl, [pa, pb], cur_limit)? {
                    for mult in [2.0, 4.0, 8.0, 16.0] {
                        let cand_tol = (cur_limit * mult).min(1e-3);
                        if cand_tol > edge_tol
                            && curve_on_surfaces(
                                k,
                                &trimmed_curve,
                                trimmed_ivl,
                                [pa, pb],
                                cand_tol,
                            )?
                        {
                            edge_tol = cand_tol;
                            break;
                        }
                    }
                }
            }
        }

        let q_start = trimmed_curve.evaluate_point(k, trimmed_ivl.min())?;
        let q_end = trimmed_curve.evaluate_point(k, trimmed_ivl.max())?;
        let end_gap = q_start.distance(p_start).max(q_end.distance(p_end));
        if end_gap > edge_tol && end_gap <= sel_tol * 10.0 {
            edge_tol = edge_tol.max(end_gap * (1.0 + 1e-6));
        }

        final_edges.insert(
            se.mitre_id,
            MitreEdge {
                id: se.mitre_id,
                kind: se.kind,
                curve_3d: trimmed_curve,
                interval: trimmed_ivl,
                start: v_start,
                end: v_end,
                tolerance: edge_tol,
            },
        );
    }

    // Lamina corners whose two walls' end rulings cross (#32027): one vertex at the crossing,
    // where both rulings are split.
    let mut ruling_crossings: BTreeMap<(usize, bool), MitreVertexId> = BTreeMap::new();
    for ((e1, e2), key) in corners::step_pairs(&lamina_corners) {
        let ends = |(w, start): (usize, bool)| -> Option<(Point3, Point3)> {
            let sw = step_walls.get(w)?;
            let (ka, kb) = if start {
                (sw.va_start_key, sw.vb_start_key)
            } else {
                (sw.va_end_key, sw.vb_end_key)
            };
            let va = resolve_sheet_vertex(ka, sw.sheet_a)?;
            let vb = resolve_sheet_vertex(kb, sw.sheet_b)?;
            Some((out_vertices.get(va.0)?.point, out_vertices.get(vb.0)?.point))
        };
        let (Some((a1, b1)), Some((a2, b2))) = (ends(e1), ends(e2)) else {
            continue;
        };
        if let Some((point, gap)) = corners::ruling_crossing(a1, b1, a2, b2, tol) {
            let vid = MitreVertexId(out_vertices.len());
            out_vertices.push(MitreVertex {
                id: vid,
                point,
                tolerance: tol.max(gap / 2.0 + tol),
                provenance: VertexProvenance::InputVertex(key.vertex),
            });
            ruling_crossings.insert(e1, vid);
            ruling_crossings.insert(e2, vid);
        }
    }

    // Build unified step-wall sheets and their shared corner ruling edges.
    let mut step_ruling_edges: BTreeMap<(MitreVertexId, MitreVertexId), MitreEdgeId> =
        BTreeMap::new();
    let mut step_ruling_uses: BTreeMap<MitreEdgeId, (usize, usize)> = BTreeMap::new();
    let mut candidate_ruling_splices: Vec<(
        SheetId,
        SheetId,
        MitreVertexId,
        MitreVertexId,
        OrientedEdge,
    )> = Vec::new();
    let mut built_step_sheets: Vec<TrimmedSheet> = Vec::new();
    let mut wall_end_rulings: BTreeMap<(usize, bool), corners::WallEndRuling> = BTreeMap::new();

    for (wall_idx, (next_sheet_idx, sw)) in (plan.sheets.len()..).zip(step_walls.iter()).enumerate()
    {
        k.check_cancelled(OP)?;
        let va_s = resolve_sheet_vertex(sw.va_start_key, sw.sheet_a)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let va_e = resolve_sheet_vertex(sw.va_end_key, sw.sheet_a)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let vb_s = resolve_sheet_vertex(sw.vb_start_key, sw.sheet_b)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let vb_e = resolve_sheet_vertex(sw.vb_end_key, sw.sheet_b)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;

        let pa_s = out_vertices
            .get(va_s.0)
            .map(|v| v.point)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let pa_e = out_vertices
            .get(va_e.0)
            .map(|v| v.point)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let pb_s = out_vertices
            .get(vb_s.0)
            .map(|v| v.point)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let pb_e = out_vertices
            .get(vb_e.0)
            .map(|v| v.point)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;

        if sw.va_start_key != sw.va_end_key
            && (va_s == va_e || pa_s.distance(pa_e) <= tol.max(sw.rail_a_tol))
            && (vb_s == vb_e || pb_s.distance(pb_e) <= tol.max(sw.rail_b_tol))
        {
            collapsed_edges.insert(sw.rail_a_id);
            collapsed_edges.insert(sw.rail_b_id);
            continue;
        }

        let (ra_c, ra_ivl, ra_tol) = trim_or_extend_step_rail(
            k,
            &sw.rail_a_curve,
            sw.rail_a_ivl,
            pa_s,
            pa_e,
            sw.rail_a_mid,
            plan.sheets.get(sw.sheet_a.0),
            tol.max(sw.rail_a_tol),
        )?;
        let (rb_c, rb_ivl, rb_tol) = trim_or_extend_step_rail(
            k,
            &sw.rail_b_curve,
            sw.rail_b_ivl,
            pb_s,
            pb_e,
            sw.rail_b_mid,
            plan.sheets.get(sw.sheet_b.0),
            tol.max(sw.rail_b_tol),
        )?;

        final_edges.insert(
            sw.rail_a_id,
            MitreEdge {
                id: sw.rail_a_id,
                kind: MitreKind::StepWall,
                curve_3d: ra_c.clone(),
                interval: ra_ivl,
                start: va_s,
                end: va_e,
                tolerance: ra_tol,
            },
        );
        final_edges.insert(
            sw.rail_b_id,
            MitreEdge {
                id: sw.rail_b_id,
                kind: MitreKind::StepWall,
                curve_3d: rb_c.clone(),
                interval: rb_ivl,
                start: vb_s,
                end: vb_e,
                tolerance: rb_tol,
            },
        );

        let mut get_or_make_ruling =
            |u: MitreVertexId, v: MitreVertexId, pu: Point3, pv: Point3| -> OrientedEdge {
                let (lo, hi, forward) = if u < v { (u, v, true) } else { (v, u, false) };
                if let Some(&eid) = step_ruling_edges.get(&(lo, hi)) {
                    let dir = if forward {
                        EdgeDirection::Forward
                    } else {
                        EdgeDirection::Reversed
                    };
                    let entry = step_ruling_uses.entry(eid).or_insert((0, 0));
                    if forward {
                        entry.0 += 1;
                    } else {
                        entry.1 += 1;
                    }
                    return OrientedEdge {
                        edge: eid,
                        direction: dir,
                    };
                }
                let eid = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;
                let (p_lo, p_hi) = if forward { (pu, pv) } else { (pv, pu) };
                let line = Curve::from(Line::from_points(p_lo, p_hi, 3));
                let ivl = line.natural_interval();
                final_edges.insert(
                    eid,
                    MitreEdge {
                        id: eid,
                        kind: MitreKind::StepWall,
                        curve_3d: line,
                        interval: ivl,
                        start: lo,
                        end: hi,
                        tolerance: tol,
                    },
                );
                step_ruling_edges.insert((lo, hi), eid);
                let dir = if forward {
                    EdgeDirection::Forward
                } else {
                    EdgeDirection::Reversed
                };
                let entry = step_ruling_uses.entry(eid).or_insert((0, 0));
                if forward {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
                OrientedEdge {
                    edge: eid,
                    direction: dir,
                }
            };

        // Each end's ruling, `a` corner to `b` corner at the start and back at the end, split
        // where it crosses the other wall's at a lamina corner: (pieces, as the loop takes them).
        let crossing = |start: bool| -> Result<Option<(MitreVertexId, Point3)>> {
            ruling_crossings
                .get(&(wall_idx, start))
                .map(|&x| {
                    out_vertices
                        .get(x.0)
                        .map(|v| (x, v.point))
                        .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))
                })
                .transpose()
        };
        let (cross_start, cross_end) = (crossing(true)?, crossing(false)?);
        let (r_start, start_pieces) = if let Some((x, px)) = cross_start {
            let a_part = get_or_make_ruling(va_s, x, pa_s, px);
            let b_part = get_or_make_ruling(x, vb_s, px, pb_s);
            candidate_ruling_splices.push((sw.sheet_a, sw.sheet_b, x, va_s, a_part));
            candidate_ruling_splices.push((sw.sheet_a, sw.sheet_b, vb_s, x, b_part));
            (
                corners::RulingPieces::Crossed {
                    vertex: x,
                    a_part,
                    b_part,
                },
                vec![a_part, b_part],
            )
        } else {
            let r = get_or_make_ruling(va_s, vb_s, pa_s, pb_s);
            if va_s != va_e || vb_s != vb_e {
                candidate_ruling_splices.push((sw.sheet_a, sw.sheet_b, vb_s, va_s, r));
            }
            (corners::RulingPieces::Whole(r), vec![r])
        };
        let (r_end, end_pieces) = if let Some((x, px)) = cross_end {
            let b_part = get_or_make_ruling(vb_e, x, pb_e, px);
            let a_part = get_or_make_ruling(x, va_e, px, pa_e);
            candidate_ruling_splices.push((sw.sheet_a, sw.sheet_b, x, vb_e, b_part));
            candidate_ruling_splices.push((sw.sheet_a, sw.sheet_b, va_e, x, a_part));
            (
                corners::RulingPieces::Crossed {
                    vertex: x,
                    a_part,
                    b_part,
                },
                vec![b_part, a_part],
            )
        } else {
            let r = get_or_make_ruling(vb_e, va_e, pb_e, pa_e);
            if va_s != va_e || vb_s != vb_e {
                candidate_ruling_splices.push((sw.sheet_a, sw.sheet_b, va_e, vb_e, r));
            }
            (corners::RulingPieces::Whole(r), vec![r])
        };
        wall_end_rulings.insert(
            (wall_idx, true),
            corners::WallEndRuling {
                used: r_start,
                a_vertex: va_s,
                b_vertex: vb_s,
            },
        );
        wall_end_rulings.insert(
            (wall_idx, false),
            corners::WallEndRuling {
                used: r_end,
                a_vertex: va_e,
                b_vertex: vb_e,
            },
        );

        // A thicken's plane or cone wall runs past its rails by the boundary margin, so each
        // rail and end ruling lies inside its domain for the incidence proof (#32027), on the
        // same exact surface, so it keeps the wall's recorded tolerance; a ruled B-spline wall
        // is left as it is built.
        let StepWallSurface {
            surface: wall_surf,
            tolerance: step_wall_tol,
        } = build_step_wall_surface(k, &ra_c, ra_ivl, &rb_c, rb_ivl, tol)?;
        let wall_surf = if plan.is_thicken
            && matches!(
                wall_surf.kind(),
                SurfaceKind::Plane(_) | SurfaceKind::Cone(_)
            ) {
            sheets::extend_analytic_surface(k, &wall_surf, sheets::boundary_margin(tol))?
        } else {
            wall_surf
        };
        let wall_dom = wall_surf.natural_uv_domain_with_nurb(k)?;
        let outward_reversed = step_wall_outward_reversed(
            k, &wall_surf, &wall_dom, &ra_c, ra_ivl, &rb_c, rb_ivl, tol,
        )?;
        let mut wall_tol = if matches!(
            wall_surf.kind(),
            SurfaceKind::Plane(_) | SurfaceKind::Cone(_)
        ) {
            0.0
        } else {
            step_wall_tol.max(tol)
        };
        if let Some(proof_wall) = surface_for_incidence_proof(k, &wall_surf)? {
            for &cand_tol in &[tol, tol * 5.0, tol * 20.0, 1e-4, 5e-4, 1e-3] {
                if curve_on_surfaces(k, &ra_c, ra_ivl, [&proof_wall, &proof_wall], cand_tol)?
                    && curve_on_surfaces(k, &rb_c, rb_ivl, [&proof_wall, &proof_wall], cand_tol)?
                {
                    if cand_tol > tol {
                        wall_tol = wall_tol.max(cand_tol);
                    }
                    break;
                }
            }
        }
        let wall_id = SheetId(next_sheet_idx);

        built_step_sheets.push(TrimmedSheet {
            id: wall_id,
            role: SheetRole::StepWall {
                edge: sw.edge,
                from_displacement: sw.d_a,
                to_displacement: sw.d_b,
            },
            surface: wall_surf,
            uv_domain: wall_dom,
            tolerance: wall_tol,
            outward_reversed,
            loops: vec![MitreLoop {
                edges: std::iter::once(OrientedEdge {
                    edge: sw.rail_a_id,
                    direction: EdgeDirection::Reversed,
                })
                .chain(start_pieces)
                .chain(std::iter::once(OrientedEdge {
                    edge: sw.rail_b_id,
                    direction: EdgeDirection::Forward,
                }))
                .chain(end_pieces)
                .collect(),
                is_outer: true,
            }],
        });
    }

    // Close every split lamina corner with its corner step (#32027) before the rulings' uses
    // are read: each step takes its walls' end rulings the other way.
    if !lamina_corners.is_empty() {
        let points: Vec<Point3> = out_vertices.iter().map(|v| v.point).collect();
        let steps = corners::build_corner_steps(
            k,
            &lamina_corners,
            &wall_end_rulings,
            &split_segments,
            &final_edges,
            &points,
            &mut step_ruling_uses,
            &mut sheet_splice_adj,
            plan.sheets.len() + built_step_sheets.len(),
            tol,
        )?;
        built_step_sheets.extend(steps);
    }

    // Only register unbalanced `(1, 0)` or `(0, 1)` step-wall rulings as sharp-neighbour splices.
    for (sheet_a, sheet_b, v_from, v_to, oe) in candidate_ruling_splices {
        let Some(&(fwd, rev)) = step_ruling_uses.get(&oe.edge) else {
            continue;
        };
        if fwd + rev != 1 {
            continue;
        }
        let bridge = OrientedEdge {
            edge: oe.edge,
            direction: oe.direction.flip(),
        };
        for s in &plan.sheets {
            if s.id != sheet_a && s.id != sheet_b {
                add_sheet_splice(&mut sheet_splice_adj, s.id, v_from, v_to, bridge);
            }
        }
    }

    // Build tangency circles and spherical `ApexCap` sheets for outward-opening pointed cones.
    let mut built_apex_cap_sheets: Vec<TrimmedSheet> = Vec::new();
    for cap in &mut apex_caps {
        k.check_cancelled(OP)?;
        let (Some(v_tan_id), Some(cap_x)) = (cap.v_tan_id, cap.cap_x) else {
            return Err(failed(OffsetFailure::VertexNotGiven));
        };
        let v_tan_pt = out_vertices
            .get(v_tan_id.0)
            .map(|v| v.point)
            .ok_or_else(|| failed(OffsetFailure::VertexNotGiven))?;
        let cone_sheet = plan
            .sheets
            .get(cap.sheet_id.0)
            .ok_or_else(|| failed(OffsetFailure::FaceuseNotGiven))?;

        let mut p_rim: Option<Point3> = None;
        for edge in final_edges.values() {
            let other = if edge.start == v_tan_id && edge.end != v_tan_id {
                Some(edge.end)
            } else if edge.end == v_tan_id && edge.start != v_tan_id {
                Some(edge.start)
            } else {
                None
            };
            if let Some(vid) = other {
                p_rim = out_vertices.get(vid.0).map(|v| v.point);
                if p_rim.is_some() {
                    break;
                }
            }
        }
        let p_rim = p_rim.ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "apex cap cone has no incident seam edge to rim",
            })
        })?;
        let t_into = (p_rim - v_tan_pt).unitize()?;

        let cone_dom = cone_sheet.extended_surface.natural_uv_domain_with_nurb(k)?;
        let sols = cone_sheet.extended_surface.global_point_solve::<NoObject>(
            k,
            None,
            &cone_dom,
            SolverOperation::Minimize,
            v_tan_pt,
            tol.max(1e-6),
            None,
            SolutionRequested::Single,
        )?;
        let sol = sols.as_slice().first().ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "apex cap tangency vertex did not solve onto cone sheet",
            })
        })?;
        let uv_tan = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
        let mut n_cone = cone_sheet
            .extended_surface
            .evaluate_normal(k, uv_tan, Side::Right, Side::Right)?
            .unitize()?;
        if cone_sheet.outward_reversed {
            n_cone = -n_cone;
        }
        let t_desired_cone = t_into.cross(n_cone).unitize()?;

        let circle_pos = Axis2Placement::new(cap.c_tan, cap_x, t_desired_cone);
        let circle_curve = Curve::from(Ellipse::create_canonical_circle(
            k,
            &circle_pos,
            cap.r_tan,
            None,
            None,
        )?);
        let circle_ivl = circle_curve.natural_interval();
        let e_cap = MitreEdgeId(next_edge_idx);
        next_edge_idx += 1;
        final_edges.insert(
            e_cap,
            MitreEdge {
                id: e_cap,
                kind: MitreKind::ApexCap,
                curve_3d: circle_curve,
                interval: circle_ivl,
                start: v_tan_id,
                end: v_tan_id,
                tolerance: 0.0,
            },
        );
        cap.cap_edge_on_cone = Some((e_cap, EdgeDirection::Forward));

        let cap_z = -cap.u_axis;
        let cap_y = cap_z.cross(cap_x).unitize()?;
        let anal_dom = Extent2d::from_bounds(0.0, cap.alpha_deg, 360.0, 90.0);
        let mut cap_sph = Sphere::new(
            k,
            cap.apex_pt,
            cap_x,
            cap_y,
            anal_dom,
            cap.radius,
            SphereOptions {
                swap_uv: false,
                inside_out: false,
                circle_nurb: None,
            },
        )?;
        cap_sph.make_nurb(k)?;
        let cap_surf = Surface::from(cap_sph);
        let cap_dom = cap_surf.natural_uv_domain_with_nurb(k)?;
        let sph_mid_pt = cap_surf.evaluate_point(k, cap_dom.mid())?;
        let sph_nat_n = cap_surf
            .evaluate_normal(k, cap_dom.mid(), Side::Right, Side::Right)?
            .unitize()?;
        let r_out = (v_tan_pt - cap.apex_pt).unitize()?;
        let desired_cap_n = if n_cone.dot(r_out) >= 0.0 {
            (sph_mid_pt - cap.apex_pt).unitize()?
        } else {
            (cap.apex_pt - sph_mid_pt).unitize()?
        };
        let cap_outward_reversed = sph_nat_n.dot(desired_cap_n) < 0.0;

        built_apex_cap_sheets.push(TrimmedSheet {
            id: SheetId(0),
            role: SheetRole::ApexCap {
                vertex: cap.v_apex,
                radius: cap.radius,
            },
            surface: cap_surf,
            uv_domain: cap_dom,
            tolerance: 0.0,
            outward_reversed: cap_outward_reversed,
            loops: vec![MitreLoop {
                edges: vec![OrientedEdge {
                    edge: e_cap,
                    direction: EdgeDirection::Reversed,
                }],
                is_outer: true,
            }],
        });
    }

    // 8. Assemble dense edge vector (strictly indexed 0..N by MitreEdgeId), remapping IDs if any
    //    collapsed edge was omitted.
    let mut out_edges: Vec<MitreEdge> = Vec::new();
    let mut edge_remap: BTreeMap<MitreEdgeId, MitreEdgeId> = BTreeMap::new();
    for idx in 0..next_edge_idx {
        let old_id = MitreEdgeId(idx);
        if let Some(mut e) = final_edges.remove(&old_id) {
            let new_id = MitreEdgeId(out_edges.len());
            e.id = new_id;
            edge_remap.insert(old_id, new_id);
            out_edges.push(e);
        }
    }

    let remap_oe = |oe: OrientedEdge| -> Option<OrientedEdge> {
        edge_remap.get(&oe.edge).copied().map(|edge| OrientedEdge {
            edge,
            direction: oe.direction,
        })
    };

    // 9. Assemble trimmed loops for every surviving offset sheet, splicing in any `VertexGraph`
    //    or unbalanced `StepWall` ruling edges wherever consecutive loop edges differ at vertices.
    let mut out_sheets: Vec<TrimmedSheet> = Vec::new();
    for sheet in &plan.sheets {
        let ext_dom = sheet.extended_surface.natural_uv_domain_with_nurb(k)?;
        out_sheets.push(TrimmedSheet {
            id: sheet.id,
            role: sheet.role(),
            surface: sheet.extended_surface.clone(),
            uv_domain: ext_dom,
            tolerance: sheet.tolerance,
            outward_reversed: sheet.outward_reversed,
            loops: Vec::new(),
        });
    }

    for &(sid, is_outer, ref eus) in &sheet_input_loops {
        let Some(sheet) = plan.sheets.get(sid.0) else {
            continue;
        };
        let mut raw_loop_edges: Vec<OrientedEdge> = Vec::new();
        for &eu in eus {
            if let Some(&oe) = eu_binding.get(&(sid, eu)) {
                if collapsed_edges.contains(&oe.edge) {
                    continue;
                }
                if let Some(mapped) = remap_oe(oe) {
                    raw_loop_edges.push(mapped);
                }
            }
        }
        if raw_loop_edges.is_empty() {
            continue;
        }
        if sheet.side == SheetSide::Reversed {
            raw_loop_edges.reverse();
            for oe in &mut raw_loop_edges {
                oe.direction = oe.direction.flip();
            }
        }

        let mut chained: Vec<OrientedEdge> = Vec::new();
        let sheet_caps: Vec<(MitreVertexId, OrientedEdge)> = apex_caps
            .iter()
            .filter(|c| c.sheet_id == sid)
            .filter_map(|c| {
                let v_tan = c.v_tan_id?;
                let (e_cap, dir) = c.cap_edge_on_cone?;
                let mapped = remap_oe(OrientedEdge {
                    edge: e_cap,
                    direction: dir,
                })?;
                Some((v_tan, mapped))
            })
            .collect();
        let mut inserted_caps = vec![false; sheet_caps.len()];
        let len = raw_loop_edges.len();
        for pos in 0..len {
            let Some(&curr) = raw_loop_edges.get(pos) else {
                continue;
            };
            chained.push(curr);
            let next_pos = if pos + 1 == len { 0 } else { pos + 1 };
            let Some(&next) = raw_loop_edges.get(next_pos) else {
                continue;
            };
            if let (Some(ce), Some(ne)) = (out_edges.get(curr.edge.0), out_edges.get(next.edge.0)) {
                let curr_end = match curr.direction {
                    EdgeDirection::Forward => ce.end,
                    EdgeDirection::Reversed => ce.start,
                };
                let next_start = match next.direction {
                    EdgeDirection::Forward => ne.start,
                    EdgeDirection::Reversed => ne.end,
                };
                if curr_end == next_start {
                    for (cap_idx, &(v_tan, cap_oe)) in sheet_caps.iter().enumerate() {
                        if curr_end == v_tan && inserted_caps.get(cap_idx).copied() == Some(false) {
                            if let Some(slot) = inserted_caps.get_mut(cap_idx) {
                                *slot = true;
                            }
                            chained.push(cap_oe);
                        }
                    }
                } else {
                    let bridge_path =
                        find_unique_splice_path(k, &sheet_splice_adj, sid, curr_end, next_start)?;
                    for boe in bridge_path {
                        if let Some(mapped) = remap_oe(boe) {
                            chained.push(mapped);
                        }
                    }
                }
            }
        }

        if let Some(ts) = out_sheets.get_mut(sid.0) {
            ts.loops.push(MitreLoop {
                edges: chained,
                is_outer,
            });
        }
    }

    for mut sw_sheet in built_step_sheets {
        for lp in &mut sw_sheet.loops {
            let mut remapped = Vec::new();
            for &oe in &lp.edges {
                if let Some(mapped) = remap_oe(oe) {
                    remapped.push(mapped);
                }
            }
            lp.edges = remapped;
        }
        out_sheets.push(sw_sheet);
    }

    for mut cap_sheet in built_apex_cap_sheets {
        for lp in &mut cap_sheet.loops {
            let mut remapped = Vec::new();
            for &oe in &lp.edges {
                if let Some(mapped) = remap_oe(oe) {
                    remapped.push(mapped);
                }
            }
            lp.edges = remapped;
        }
        out_sheets.push(cap_sheet);
    }

    out_sheets.retain(|ts| !ts.loops.is_empty());
    for (idx, ts) in out_sheets.iter_mut().enumerate() {
        ts.id = SheetId(idx);
    }

    // Prune any unused `MitreKind::VertexGraph` bridge edges (e.g. when a pinch vertex
    // stays split into separate loops rather than spliced in a single loop) and compact
    // `out_edges` before closedness verification.
    let mut edge_use_counts = vec![0usize; out_edges.len()];
    for ts in &out_sheets {
        for lp in &ts.loops {
            for oe in &lp.edges {
                if let Some(slot) = edge_use_counts.get_mut(oe.edge.0) {
                    *slot += 1;
                }
            }
        }
    }
    let has_unused_vg = out_edges.iter().enumerate().any(|(i, e)| {
        e.kind == MitreKind::VertexGraph && edge_use_counts.get(i).copied() == Some(0)
    });
    if has_unused_vg {
        let mut compacted_edges: Vec<MitreEdge> = Vec::new();
        let mut remap: Vec<Option<MitreEdgeId>> = vec![None; out_edges.len()];
        for (old_idx, mut e) in out_edges.into_iter().enumerate() {
            let unused_vg = e.kind == MitreKind::VertexGraph
                && edge_use_counts.get(old_idx).copied() == Some(0);
            if unused_vg {
                continue;
            }
            let new_id = MitreEdgeId(compacted_edges.len());
            e.id = new_id;
            if let Some(slot) = remap.get_mut(old_idx) {
                *slot = Some(new_id);
            }
            compacted_edges.push(e);
        }
        for ts in &mut out_sheets {
            for lp in &mut ts.loops {
                for oe in &mut lp.edges {
                    if let Some(Some(nid)) = remap.get(oe.edge.0).copied() {
                        oe.edge = nid;
                    }
                }
            }
        }
        out_edges = compacted_edges;
    }

    // For trimmed `Inverted` `Cone` or `Torus` sheets (`J < 0`, one negative principal
    // curvature), `offset_cone` / `offset_torus` preserve `(swap_uv, inside_out)` so the
    // natural normal on the antipodal branch is `-N_orig`, which already equals the Stokes
    // pushforward normal `O_u × O_v` matching `∂Σ = 0` on its non-seam boundary loops.
    // Undo the `PreparedSheet` inversion flip so both B-rep face trimming and `Σ` winding
    // match `O_u × O_v`. Closed seam-only inverted tori (and spheres) keep their flip so an
    // over-shelled closed torus/sphere carries `w_Σ = -1` and produces no spurious cavity.
    for ts in &mut out_sheets {
        let is_inverted_cone_or_torus = matches!(
            ts.role,
            SheetRole::OffsetFace {
                class: SheetClass::Inverted,
                ..
            }
        ) && matches!(
            ts.surface.kind(),
            SurfaceKind::Cone(_) | SurfaceKind::Torus(_)
        );
        if is_inverted_cone_or_torus {
            let has_non_seam_edge = ts.loops.iter().flat_map(|lp| &lp.edges).any(|oe| {
                out_edges
                    .get(oe.edge.0)
                    .is_some_and(|e| e.kind != MitreKind::Seam)
            });
            if has_non_seam_edge {
                ts.outward_reversed = !ts.outward_reversed;
            }
        }
    }

    let raw = RawOffsetSurface {
        tolerance: tol,
        sheets: out_sheets,
        edges: out_edges,
        vertices: out_vertices,
        dropped_spines: plan.spine_faces.into_iter().collect(),
        vertex_graph_corners,
        unextended: plan
            .unextended
            .into_iter()
            .map(|((face, side), (kind, operation))| (face, side, kind, operation))
            .collect(),
    };

    // 10. Self-certify before returning: never return an unclosed or uncertified `Σ`.
    let report = raw.verify_closed(k)?;
    if !report.is_closed() {
        if std::env::var_os("DIAG_OPS").is_some() {
            eprintln!(
                "DIAG_OPS verify_closed defects ({}): {:#?}",
                report.defects.len(),
                report.defects
            );
        }
        return Err(failed(OffsetFailure::Defect {
            why: "built raw offset surface failed certified closedness verification",
        }));
    }

    Ok(raw)
}
