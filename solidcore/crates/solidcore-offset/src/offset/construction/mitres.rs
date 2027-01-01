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
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::geom_utility::p2::ContinuityType;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{EFF_ZERO_SQRT, PI};
use solidcore_kernel::nurbs::crv_adv::p1::CurveEnd;
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::offset::construction::sheets::SheetClass;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::{
    edge, edgeuse::p1 as eu1, loopuse, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId,
};

use self::edges::{
    build_step_wall_surface, classify_edge_pair, edgeuse_vertices, expected_edge_midpoint,
    expected_edge_point, is_lamina_edge, offset_edge_curve, orient_trimmed_curve,
    select_curve_for_endpoints, sharp_edge_tangent_line, sharp_mitre_curves,
    trim_curve_between_points, StepWallSurface,
};
use self::sheets::{build_offset_sheets, PreparedSheet, SheetPlan};
use self::vertices::{corner_has_a_point, solve_vertex_mitre};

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

fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

/// Extends exact analytic [`CurveKind::Line`] segments by `reach` at both ends and promotes
/// partial circular arcs to full `0..360°` circles so candidate curves reach shifted corner
/// vertices prior to [`select_curve_for_endpoints`] and [`trim_curve_between_points`].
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
        // The NURBS interval can be scaled to arc length. Only the STEP interval
        // measures the sweep in degrees, even for a partial arc longer than 360 mm.
        CurveKind::Ellipse(ell)
            if ell.is_circle_class() && ell.step_interval().length() < 360.0 - EFF_ZERO_SQRT =>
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

/// Keep a free circular rail's own knots when its arc already spans the cuts at
/// both ends. Trimming a replacement circle builds a new parameterisation, which
/// changes how a subsequent thicken pairs the two rims of a ruled wall.
///
/// A plane may cut a long arc twice. Only the crossing nearest this end counts.
/// Where a neighbour is curved or has collapsed, leave the full support available
/// to the corner solver.
fn arc_reaches_neighbours(
    k: &Kernel,
    brep: &Brep,
    plan: &SheetPlan,
    sheet: &PreparedSheet,
    ends: (VertexId, VertexId),
    rail: &edges::OffsetEdgeCurve,
    tol: f64,
) -> Result<bool> {
    use solidcore_kernel::geom::geom_utility::p2::{circle_plane_intersect, CurveIntersection};

    let CurveKind::Ellipse(arc) = rail.curve.kind() else {
        return Ok(false);
    };
    // Only arcs whose parameter length already kept them on the untouched path
    // before the sweep-angle fix need to preserve their original knots here;
    // shorter arcs keep their existing rebuild so ruled thicken walls stay
    // paired identically to before.
    if !arc.is_circle_class()
        || arc.step_interval().length() >= 360.0 - EFF_ZERO_SQRT
        || rail.interval.length() < 360.0 - EFF_ZERO_SQRT
    {
        return Ok(false);
    }
    let frame = arc.position();
    for (v, t) in [(ends.0, rail.interval.min()), (ends.1, rail.interval.max())] {
        let end = rail.curve.evaluate_point(k, t)?;
        for face in vertex::faces(brep, v)? {
            if face == sheet.source_face {
                continue;
            }
            let Some((p, n)) = plan
                .by_face
                .get(&(face, sheet.side))
                .and_then(|id| plan.sheets.get(id.0))
                .and_then(sheets::sheet_plane)
            else {
                return Ok(false);
            };
            if (end - p).dot(n).abs() <= tol {
                continue;
            }
            let cuts =
                circle_plane_intersect(tol, arc.radius_x, frame.origin(), frame.z_axis(), p, n)?;
            let CurveIntersection::Points(points) = cuts else {
                continue;
            };
            let Some(cut) = points
                .into_iter()
                .min_by(|a, b| a.distance(end).total_cmp(&b.distance(end)))
            else {
                return Ok(false);
            };
            let (_, _, gap) =
                edges::closest_param_on_curve(k, &rail.curve, rail.interval, cut, tol)?;
            if gap > tol {
                return Ok(false);
            }
        }
    }
    Ok(true)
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
    /// Empty for a sharp mitre until every corner is known to have a point (step 6).
    candidates: Vec<(Curve, Extent1d)>,
    /// How long the original edge is between its ends, at least 1.
    span: f64,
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
    collapsed_eus: BTreeSet<(SheetSide, EdgeuseId)>,
}

fn contract_spine_faces(brep: &Brep, plan: &SheetPlan) -> Result<SpineContraction> {
    let mut ufs: BTreeMap<SheetSide, VertexUnion> = BTreeMap::new();
    let mut across_partner: BTreeMap<(SheetSide, EdgeuseId), EdgeuseId> = BTreeMap::new();
    let mut collapsed_eus: BTreeSet<(SheetSide, EdgeuseId)> = BTreeSet::new();

    for &(spine_face, side) in &plan.spine_faces {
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

        let mut surviving_rails: Vec<(EdgeuseId, FaceId)> = Vec::new();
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
                    uf_union(&mut ufs, side, vs, ve);
                    collapsed_eus.insert((side, eu));
                    collapsed_eus.insert((side, rad));
                    if let Some(m) = eu1::mate(brep, rad)? {
                        collapsed_eus.insert((side, m));
                    }
                } else if other_face != spine_face {
                    surviving_rails.push((rad, other_face));
                }
            }
        }

        if surviving_rails.len() == 2 {
            if let (Some(&(rad_a, _)), Some(&(rad_b, _))) =
                (surviving_rails.first(), surviving_rails.get(1))
            {
                let (a0, a1) = edgeuse_vertices(brep, rad_a)?;
                let (b0, b1) = edgeuse_vertices(brep, rad_b)?;
                let pa0 = brep.vertex(a0)?.point;
                let pa1 = brep.vertex(a1)?.point;
                let pb0 = brep.vertex(b0)?.point;
                let pb1 = brep.vertex(b1)?.point;
                if pa0.distance(pb1) + pa1.distance(pb0) <= pa0.distance(pb0) + pa1.distance(pb1) {
                    uf_union(&mut ufs, side, a0, b1);
                    uf_union(&mut ufs, side, a1, b0);
                } else {
                    uf_union(&mut ufs, side, a0, b0);
                    uf_union(&mut ufs, side, a1, b1);
                }
                across_partner.insert((side, rad_a), rad_b);
                across_partner.insert((side, rad_b), rad_a);
            }
        }
    }

    Ok(SpineContraction {
        ufs,
        across_partner,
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

    // 11. Self-certify before returning: never return an unclosed or uncertified `Σ`.
    let report = raw.verify_closed(k)?;
    if !report.is_closed() {
        return Err(failed(OffsetFailure::Defect {
            why: "built raw offset surface failed certified closedness verification",
        }));
    }

    Ok(raw)
}

/// Steps 1 to 10 of [`build_raw_offset_surface`]: `Σ` as built, not yet certified closed. A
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

    // Refuse outward pointed cones whose zero-radius pole opens into a rim requiring ApexCap.
    for sheet in &plan.sheets {
        if let SurfaceKind::Cone(cone) = sheet.source_surface.kind() {
            if (cone.bot_radius().abs() <= tol || cone.top_radius().abs() <= tol)
                && sheet.displacement > tol
            {
                return Err(failed(OffsetFailure::Defect {
                    why: "outward cone apex cap is not yet supported in Stage S2",
                }));
            }
        }
    }

    // 2. Contract Spine faces (r + d = 0) per side so surviving neighbours mitre directly.
    let mut spine = contract_spine_faces(brep, &plan)?;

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
                let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
                let free_rail = |off: edges::OffsetEdgeCurve, sheet: &PreparedSheet| {
                    if arc_reaches_neighbours(k, brep, &plan, sheet, (vs, ve), &off, tol)? {
                        Ok((off.curve, off.interval))
                    } else {
                        extend_step_rail(k, &off.curve, off.interval, step_reach, tol)
                    }
                };
                let rail_a_tol = off_top.tolerance;
                let rail_b_tol = off_bot.tolerance;
                let (rail_a_curve, rail_a_ivl) = free_rail(off_top, &sheet_a)?;
                let (rail_b_curve, rail_b_ivl) = free_rail(off_bot, &sheet_bot)?;

                let rail_top_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;
                let rail_bot_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;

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
                    rail_a_tol,
                    rail_b_curve,
                    rail_b_ivl,
                    rail_b_mid,
                    rail_b_tol,
                    va_start_key: top_s_key,
                    va_end_key: top_e_key,
                    vb_start_key: bot_s_key,
                    vb_end_key: bot_e_key,
                });
                continue;
            }

            // Manifold (or across-spine) edge between two sheets on the same `SheetSide`.
            let is_across_spine = spine.across_partner.contains_key(&(sheet_a.side, eu_a));
            let partner_eu = if let Some(&p) = spine.across_partner.get(&(sheet_a.side, eu_a)) {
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
            } else {
                classify_edge_pair(k, brep, eu_a, eu_b, &sheet_a, &sheet_b, tol, options)?
            };

            let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
            let cvs = uf_find(&mut spine.ufs, sheet_a.side, vs);
            let cve = uf_find(&mut spine.ufs, sheet_a.side, ve);

            if kind == MitreKind::StepWall {
                let off_a = offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?;
                let off_b_opp = offset_edge_curve(k, brep, eu_b, &sheet_b, tol)?;
                let (rail_b_raw, rail_b_raw_ivl) =
                    orient_trimmed_curve(k, off_b_opp.curve, off_b_opp.interval, true)?;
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
                let vb_s = step_key(cvs, sheet_b.displacement);
                let vb_e = step_key(cve, sheet_b.displacement);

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
                        direction: EdgeDirection::Reversed,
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
            let expected_mid = expected_edge_midpoint(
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
            let span = brep
                .vertex(vs)?
                .point
                .distance(brep.vertex(ve)?.point)
                .max(1.0);
            let (candidates, edge_tol) = match kind {
                MitreKind::Sharp | MitreKind::AcrossSpine => {
                    let etol = sheet_a.tolerance.max(sheet_b.tolerance).max(tol);
                    (Vec::new(), etol)
                }
                MitreKind::TangentSame
                | MitreKind::Seam
                | MitreKind::StepWall
                | MitreKind::VertexGraph
                | MitreKind::ApexCap
                | MitreKind::CornerStep => {
                    let off = offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?;
                    let reach = sheet_a
                        .extension_margin
                        .max(sheet_b.extension_margin)
                        .max(tol * 100.0)
                        * 4.0;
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
                span,
            });
        }
    }

    // 6. The sharp mitres' curves, the slow part on curved faces: traced only once no corner is
    //    refused by its faces' planes alone, which would throw them all away.
    for (ckey, sids) in &vertex_sheets {
        // (a corner of two sheets may still be a lamina corner, which has its own solve)
        if sids.len() < 3 {
            continue;
        }
        let sheets: Vec<&PreparedSheet> = sids
            .iter()
            .filter_map(|sid| plan.sheets.get(sid.0))
            .collect();
        corner_has_a_point(k, brep.vertex(ckey.vertex)?.point, &sheets, tol)?;
    }
    for se in &mut shared_edges {
        if !matches!(se.kind, MitreKind::Sharp | MitreKind::AcrossSpine) {
            continue;
        }
        k.check_cancelled(OP)?;
        let (Some(sheet_a), Some(sheet_b)) =
            (plan.sheets.get(se.sheet_a.0), plan.sheets.get(se.sheet_b.0))
        else {
            continue;
        };
        se.candidates =
            sharp_mitre_curves(k, sheet_a, sheet_b, se.expected_mid, se.span, tol, options)?;
    }

    // 7. Solve every vertex corner (rank-1/rank-2, k = 3, and k >= 4 vertex mitre graphs).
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
        let sol = match &meet {
            Some(meet) => meet.solution(),
            None => solve_vertex_mitre(k, orig_pt, &inc_sheets, &adj, &inc_curves, tol, options)?,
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
                add_sheet_splice(&mut sheet_splice_adj, ge.sheet_b, v0, v1, fwd);
                add_sheet_splice(&mut sheet_splice_adj, ge.sheet_b, v1, v0, rev);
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

    // 8. Finalize trimmed MitreEdges for shared edges and step walls.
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

    for se in &shared_edges {
        k.check_cancelled(OP)?;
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

        let sel_tol = tol.max(se.edge_tol);
        let chosen =
            select_curve_for_endpoints(k, &se.candidates, p_start, p_end, anchor_mid, sel_tol)?
                .ok_or_else(|| {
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
            &chosen.0,
            chosen.1,
            p_start,
            p_end,
            Some(anchor_mid),
            sel_tol,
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

        final_edges.insert(
            se.mitre_id,
            MitreEdge {
                id: se.mitre_id,
                kind: se.kind,
                curve_3d: trimmed_curve,
                interval: trimmed_ivl,
                start: v_start,
                end: v_end,
                tolerance: se.edge_tol,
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

        let (ra_c, ra_ivl) = trim_curve_between_points(
            k,
            &sw.rail_a_curve,
            sw.rail_a_ivl,
            pa_s,
            pa_e,
            Some(sw.rail_a_mid),
            tol.max(sw.rail_a_tol),
        )?;
        let (rb_c, rb_ivl) = trim_curve_between_points(
            k,
            &sw.rail_b_curve,
            sw.rail_b_ivl,
            pb_s,
            pb_e,
            Some(sw.rail_b_mid),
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
                tolerance: sw.rail_a_tol,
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
                tolerance: sw.rail_b_tol,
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
            tolerance: wall_tol,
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

    // 9. Assemble dense edge vector (strictly indexed 0..N by MitreEdgeId).
    let mut out_edges: Vec<MitreEdge> = Vec::new();
    for idx in 0..next_edge_idx {
        if let Some(e) = final_edges.remove(&MitreEdgeId(idx)) {
            out_edges.push(e);
        }
    }

    // 10. Assemble trimmed loops for every surviving offset sheet, splicing in any `VertexGraph`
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
                raw_loop_edges.push(oe);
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
                if curr_end != next_start {
                    let bridge_path =
                        find_unique_splice_path(k, &sheet_splice_adj, sid, curr_end, next_start)?;
                    chained.extend(bridge_path);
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

    for sw_sheet in built_step_sheets {
        out_sheets.push(sw_sheet);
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

    Ok(RawOffsetSurface {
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circular_rails_extend_by_sweep_independent_of_parameter_scale() {
        let k = Kernel::default();
        let rail = |sweep, span| {
            let circle = Ellipse::new_circle(
                &k,
                Point3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, sweep),
                80.0,
                &EllipseOptions::default(),
            )
            .unwrap();
            let mut arc = Curve::from(circle);
            let ivl = Extent1d::from_min_max(0.0, span);
            arc.edit_parameterization(&k, &ivl).unwrap();
            extend_step_rail(&k, &arc, ivl, 4.0, 1e-6).unwrap()
        };

        // The crossing with the end plane y = -0.5 is just before the arc's start.
        let crossing = Point3::new((80.0_f64 * 80.0 - 0.25).sqrt(), -0.5, 0.0);
        for span in [1.0, 360.0, 120.0 * PI] {
            let (curve, ivl) = rail(270.0, span);
            let (_, _, gap) =
                edges::closest_param_on_curve(&k, &curve, ivl, crossing, 1e-6).unwrap();
            assert!(gap < 1e-6, "span {span}: gap {gap}");
        }

        // A full circle already reaches every crossing and keeps its parametrisation.
        let (_, ivl) = rail(360.0, 42.0);
        assert_eq!(ivl.length(), 42.0);
    }
}
