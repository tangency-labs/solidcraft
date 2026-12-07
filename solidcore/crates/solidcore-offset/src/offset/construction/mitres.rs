//! Stage S2 of the one shell, offset, and thicken construction: pure-function mitres,
//! unified step walls, vertex mitre graphs, apex caps, and closedness verification.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2;
//! first pull request of the S2–S5 series).
//!
//! | Rust                        | Upstream                                              |
//! |-----------------------------|-------------------------------------------------------|
//! | [`OffsetSpec`]              | none (unified shell / thicken / solid-offset inputs)  |
//! | [`RawOffsetSurface`]        | none (closed oriented `Σ` handed to S3 arrangement)   |
//! | [`build_raw_offset_surface`] | replaces executive mitre, step-wall & vertex-cap loop |
//! | [`RawOffsetSurface::verify_closed`] | none (`∂Σ = 0` + endpoint/sheet gap gate)     |
//!
//! Deviations: not upstream. Pure functions with no `OffsetExecutive` state, deterministic
//! `BTreeMap`/`Vec` ordering, exact analytic offsets + three-way [`SheetClass`] (`Regular`,
//! `Inverted`, `Spine`), certified B-spline offsets (refusing folds with
//! [`OffsetFailure::Folds`], D5), unified step walls for both open-face tangent steps
//! (D1/D2) and thicken lamina edges, `k >= 4` local vertex mitre graphs, and apex caps.
//! No global state; no input-driven recursion; cancellation is polled per face, edge, and
//! vertex.

pub mod edges;
pub mod sheets;
pub mod verify;
pub mod vertices;

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::curve::curve::Curve;
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{Failure, Result, SM_ERR};
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::vector3d::Point3;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::PI;
use solidcore_kernel::offset::construction::sheets::SheetClass;
use solidcore_kernel::surface::surface::p2::Surface;
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::{
    face, loopuse, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId,
};

use crate::offset::offset_geometry_creation::OffsetGeometryCreation;

use self::edges::{
    build_step_wall_surface, classify_edge_pair, edgeuse_vertices, expected_edge_midpoint,
    is_lamina_edge, offset_edge_curve, select_curve_for_endpoints, sharp_mitre_curves,
    trim_curve_between_points,
};
use self::sheets::{build_offset_sheets, PreparedSheet, SheetPlan};
use self::vertices::{build_apex_cap, solve_vertex_mitre};

pub use self::verify::{ClosednessDefect, ClosednessReport};

const OP: &str = "offset::construction::mitres::build_raw_offset_surface";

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
    /// stay at displacement `0.0` (D1, D2).
    Shell {
        /// Signed wall displacement along outward face normals (negative for inward shell).
        thickness: f64,
        /// Faces removed from the shell (kept at displacement `0.0` in `Σ`).
        open_faces: BTreeSet<FaceId>,
    },
    /// Thicken a sheet body in one pass between signed displacements `d1` and `d2`
    /// (e.g. `(0.0, t)` one-sided or `(-t / 2.0, t / 2.0)` symmetric).
    Thicken {
        /// First signed displacement along the sheet's outward normal.
        d1: f64,
        /// Second signed displacement along the sheet's outward normal.
        d2: f64,
    },
    /// Displace every face uniformly by `distance`.
    SolidOffset {
        /// Signed offset distance along outward face normals.
        distance: f64,
    },
    /// Explicit signed displacement per face (faces omitted default to `0.0`).
    PerFace {
        /// Map from input face id to signed displacement.
        displacements: BTreeMap<FaceId, f64>,
    },
}

/// Geometric options for Stage S2 mitring.
#[derive(Debug, Clone, Copy)]
pub struct MitreOptions {
    /// Angular threshold (radians) below which two adjacent faces are treated as tangent.
    pub tangency_tol_rad: f64,
    /// Angular tolerance (radians) passed to surface-surface intersection.
    pub angle_tol_rad: f64,
}

impl Default for MitreOptions {
    fn default() -> Self {
        Self {
            tangency_tol_rad: OffsetGeometryCreation::default_tangency_tol_radians(),
            angle_tol_rad: 20.0 * PI / 180.0,
        }
    }
}

/// Provenance and role of a sheet inside [`RawOffsetSurface`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SheetRole {
    /// Offset of an input face (`Regular` or `Inverted` swallowtail).
    OffsetFace {
        /// Original face in the input B-rep.
        source: FaceId,
        /// Signed displacement along the face's outward normal.
        displacement: f64,
        /// Three-way regularity class (`Regular` or `Inverted`).
        class: SheetClass,
        /// Side copy (`Forward` or `Reversed`).
        side: SheetSide,
    },
    /// Ruled step wall connecting two tangent faces at different displacements (D1/D2)
    /// or a thicken sheet's two sides along a lamina edge.
    StepWall {
        /// Original input edge swept into the step wall.
        edge: EdgeId,
        /// Displacement of the first rail.
        from_displacement: f64,
        /// Displacement of the second rail.
        to_displacement: f64,
    },
    /// Spherical cap closing an apex vertex whose normals sweep a cone.
    ApexCap {
        /// Original apex vertex in the input B-rep.
        vertex: VertexId,
    },
}

/// Classification of a mitre edge in [`RawOffsetSurface`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MitreKind {
    /// Sharp dihedral edge: intersection of two extended offset sheets.
    Sharp,
    /// Tangent edge with equal displacements: exact offset curve `e + d n` (no SSI).
    TangentSame,
    /// Rail or side ruling belonging to a unified step wall (open-face step or thicken lamina).
    StepWall,
    /// Mitre across a collapsed `SheetClass::Spine` face (`r + d = 0`).
    AcrossSpine,
    /// Periodic surface seam mapped onto the offset sheet.
    Seam,
    /// Connecting edge minted by a `k >= 4` local vertex mitre graph between non-adjacent sheets.
    VertexGraph,
    /// Boundary edge of an apex cap.
    ApexCap,
}

/// Traversal direction of a [`MitreEdgeId`] inside a [`MitreLoop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeDirection {
    /// Traverse the edge from `start` to `end`.
    Forward,
    /// Traverse the edge from `end` to `start`.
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

/// One oriented edge reference inside a [`MitreLoop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrientedEdge {
    /// Referenced mitre edge.
    pub edge: MitreEdgeId,
    /// Traversal sense along the loop.
    pub direction: EdgeDirection,
}

/// An ordered, closed loop of oriented mitre edges bounding a [`TrimmedSheet`].
#[derive(Debug, Clone)]
pub struct MitreLoop {
    /// Ordered edges forming a closed chain.
    pub edges: Vec<OrientedEdge>,
    /// Whether this loop corresponds to the face's outer boundary.
    pub is_outer: bool,
}

/// One oriented trimmed sheet of the raw offset surface `Σ`.
#[derive(Debug, Clone)]
pub struct TrimmedSheet {
    /// Dense id of this sheet.
    pub id: SheetId,
    /// Provenance and role of this sheet.
    pub role: SheetRole,
    /// Exact analytic or certified B-spline surface.
    pub surface: Surface,
    /// Natural UV domain of `surface`.
    pub uv_domain: Extent2d,
    /// Whether the sheet's outward normal in `Σ` is opposite to `surface`'s natural normal.
    pub outward_reversed: bool,
    /// Closed boundary loops bounding this sheet.
    pub loops: Vec<MitreLoop>,
}

/// One trimmed 3D mitre curve shared by two oriented sheet uses in `Σ`.
#[derive(Debug, Clone)]
pub struct MitreEdge {
    /// Dense id of this edge.
    pub id: MitreEdgeId,
    /// Geometric classification of this edge.
    pub kind: MitreKind,
    /// Trimmed 3D curve running from `start` to `end`.
    pub curve_3d: Curve,
    /// Parameter interval of `curve_3d`.
    pub interval: Extent1d,
    /// Start vertex of `curve_3d`.
    pub start: MitreVertexId,
    /// End vertex of `curve_3d`.
    pub end: MitreVertexId,
    /// Geometric tolerance carried by this edge.
    pub tolerance: f64,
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
    /// Geometric tolerance carried by this vertex.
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
    /// Input faces classified as [`SheetClass::Spine`] (`|r + d| < tol`) and omitted from `Σ`.
    pub dropped_spines: Vec<FaceId>,
}

impl RawOffsetSurface {
    /// Verifies that `Σ` is closed (`∂Σ = 0`: every mitre edge used once forward and once
    /// reversed, every loop chained end-to-end) and geometrically consistent.
    pub fn verify_closed(&self, k: &Kernel) -> Result<ClosednessReport> {
        verify::verify_closed(k, self)
    }
}

/// Union-Find over input vertices used when contracting `SheetClass::Spine` faces.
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

/// Canonical displacement bucket key (quantized to tolerance) for grouping step-wall corners.
fn disp_bucket(d: f64, tol: f64) -> i64 {
    let scale = (1.0 / tol.max(1e-9)).min(1e7);
    (d * scale).round() as i64
}

/// Key identifying a vertex corner cluster in `Σ`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CornerKey {
    vertex: VertexId,
    side: SheetSide,
    disp_key: Option<i64>,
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
    candidates: Vec<(Curve, Extent1d)>,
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
    rail_b_curve: Curve,
    rail_b_ivl: Extent1d,
    va_start_key: CornerKey,
    va_end_key: CornerKey,
    vb_start_key: CornerKey,
    vb_end_key: CornerKey,
}

/// Extracts all surviving across-spine edgeuse pairs and merges cross-section vertices in `uf`.
fn contract_spine_faces(
    brep: &Brep,
    plan: &SheetPlan,
    uf: &mut VertexUnion,
) -> Result<(BTreeMap<EdgeuseId, EdgeuseId>, BTreeSet<EdgeuseId>)> {
    let mut across_partner: BTreeMap<EdgeuseId, EdgeuseId> = BTreeMap::new();
    let mut collapsed_eus: BTreeSet<EdgeuseId> = BTreeSet::new();

    for &spine_face in &plan.spine_faces {
        let Some(fu) =
            face::p2::outer_faceuse(brep, spine_face)?.or(brep.face(spine_face)?.faceuse)
        else {
            continue;
        };
        let spine_axis = brep.face(spine_face)?.surface.as_ref().and_then(|s| {
            if let solidcore_kernel::surface::surface::p2::SurfaceKind::Cone(cone) = s.kind() {
                cone.rev.position.z_axis().unitize().ok()
            } else {
                None
            }
        });

        let mut surviving_rails: Vec<(EdgeuseId, EdgeuseId, FaceId)> = Vec::new();
        let loopuses = brep.faceuse(fu)?.loopuses.clone();
        for lu in loopuses {
            if loopuse::is_edge_loopuse(brep, lu)? {
                let eus = eu1::loopuse_edgeuses(brep, lu)?;
                for eu in eus {
                    let Some(rad) = eu1::radial(brep, eu)? else {
                        continue;
                    };
                    let Some(other_face) = eu1::face(brep, rad)? else {
                        continue;
                    };
                    let (vs, ve) = edgeuse_vertices(brep, eu)?;
                    let is_cross_section_arc = if plan.spine_faces.contains(&other_face) {
                        true
                    } else if let Some(axis) = spine_axis {
                        // A circular/cross-section end-cap arc of a collapsed cylinder lies in a
                        // plane nearly perpendicular to the cylinder axis (endpoints have the same
                        // axial projection), so it collapses to a single point on the spine axis.
                        let p0 = brep.vertex(vs)?.point;
                        let p1 = brep.vertex(ve)?.point;
                        let chord = p1 - p0;
                        let chord_len = chord.length();
                        chord_len > 1e-12 && chord.dot(axis).abs() < 0.1 * chord_len
                    } else {
                        false
                    };

                    if is_cross_section_arc {
                        uf.union(vs, ve);
                        collapsed_eus.insert(eu);
                        collapsed_eus.insert(rad);
                        if let Some(m) = eu1::mate(brep, rad)? {
                            collapsed_eus.insert(m);
                        }
                    } else if other_face != spine_face {
                        surviving_rails.push((eu, rad, other_face));
                    }
                }
            }
        }

        // Standard round strip: two opposite surviving rail neighbours A and B.
        if surviving_rails.len() == 2 {
            if let (Some(&(eu_s0, rad_a, _)), Some(&(eu_s1, rad_b, _))) =
                (surviving_rails.first(), surviving_rails.get(1))
            {
                let (a0, a1) = edgeuse_vertices(brep, rad_a)?;
                let (b0, b1) = edgeuse_vertices(brep, rad_b)?;
                // Pair endpoints across the collapsed round by nearest 3D distance.
                let pa0 = brep.vertex(a0)?.point;
                let pa1 = brep.vertex(a1)?.point;
                let pb0 = brep.vertex(b0)?.point;
                let pb1 = brep.vertex(b1)?.point;
                if pa0.distance(pb1) + pa1.distance(pb0) <= pa0.distance(pb0) + pa1.distance(pb1) {
                    uf.union(a0, b1);
                    uf.union(a1, b0);
                } else {
                    uf.union(a0, b0);
                    uf.union(a1, b1);
                }
                across_partner.insert(rad_a, rad_b);
                across_partner.insert(rad_b, rad_a);
                let _ = (eu_s0, eu_s1);
            }
        }
    }

    Ok((across_partner, collapsed_eus))
}

/// Builds the closed, oriented Stage S2 raw offset surface `Σ` for `brep` under `spec`.
///
/// Pure function with no executive state: computes S1 offset sheets, classifies every edge
/// geometrically, builds sharp SSI mitres, exact tangent offsets, unified step walls
/// (for both open-face tangent steps D1/D2 and thicken lamina edges), `k >= 4` vertex mitre
/// graphs, and apex caps, and returns the closed oriented [`RawOffsetSurface`].
pub fn build_raw_offset_surface(
    k: &Kernel,
    brep: &mut Brep,
    spec: &OffsetSpec,
    options: &MitreOptions,
) -> Result<RawOffsetSurface> {
    let tol = brep.tolerance();

    // 1. Stage S1: exact analytic & certified B-spline offset sheets.
    let plan = build_offset_sheets(k, brep, spec, options)?;

    // 2. Contract Spine faces (r + d = 0) so surviving neighbours mitre directly across them.
    let mut uf = VertexUnion::new();
    let (across_partner, collapsed_eus) = contract_spine_faces(brep, &plan, &mut uf)?;

    // 3. Collect all loops of every surviving input faceuse before building edges.
    //    Each entry: (SheetId, is_outer, Vec<EdgeuseId>).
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
                    if !collapsed_eus.contains(&eu) {
                        kept.push(eu);
                    }
                }
                if !kept.is_empty() {
                    sheet_input_loops.push((sheet.id, is_outer, kept));
                }
            }
        }
    }

    // 4. Classify and construct edge curves (shared mitres and step walls).
    let mut next_edge_idx: usize = 0;
    let mut shared_edges: Vec<PendingSharedEdge> = Vec::new();
    let mut step_walls: Vec<PendingStepWall> = Vec::new();
    // Map `(SheetId, EdgeuseId)` -> `OrientedEdge` on the primary edge/rail.
    let mut eu_binding: BTreeMap<(SheetId, EdgeuseId), OrientedEdge> = BTreeMap::new();
    // Deduplicate manifold pairs by `(SheetSide, min(eu_a, eu_b), max(eu_a, eu_b))`.
    let mut seen_pairs: BTreeSet<(SheetSide, EdgeuseId, EdgeuseId)> = BTreeSet::new();
    // Track adjacent sheet pairs at each canonical vertex for k >= 4 vertex graphs.
    let mut vertex_adj_pairs: BTreeMap<CornerKey, BTreeSet<(SheetId, SheetId)>> = BTreeMap::new();
    // Track incident sheets per CornerKey.
    let mut vertex_sheets: BTreeMap<CornerKey, BTreeSet<SheetId>> = BTreeMap::new();
    // Track which canonical vertices touch a StepWall (and at which displacement pair).
    let mut step_corner_disps: BTreeMap<VertexId, BTreeSet<i64>> = BTreeMap::new();

    // First pass: detect step-wall vertices so we know which CornerKeys split by displacement.
    // For thicken, every lamina vertex splits cleanly by `SheetSide` (`Forward` vs `Reversed`).
    // For shell/per-face, a tangent edge with `d_a != d_b` splits its end vertices by displacement
    // bucket when adjacent to another step-wall edge or a sharp neighbour face.
    let mut step_edge_pairs: BTreeSet<(EdgeuseId, EdgeuseId)> = BTreeSet::new();
    if !plan.is_thicken {
        for &(sid, _, ref eus) in &sheet_input_loops {
            let Some(sheet_a) = plan.sheets.get(sid.0) else {
                continue;
            };
            for &eu_a in eus {
                let partner = if let Some(&p) = across_partner.get(&eu_a) {
                    Some(p)
                } else {
                    eu1::radial(brep, eu_a)?
                };
                let Some(eu_b) = partner else {
                    continue;
                };
                if across_partner.contains_key(&eu_a) {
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
                let kind = classify_edge_pair(k, brep, eu_a, eu_b, sheet_a, sheet_b, tol, options)?;
                if kind == MitreKind::StepWall {
                    let pair = if eu_a < eu_b {
                        (eu_a, eu_b)
                    } else {
                        (eu_b, eu_a)
                    };
                    if step_edge_pairs.insert(pair) {
                        let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
                        let cvs = uf.find(vs);
                        let cve = uf.find(ve);
                        let ba = disp_bucket(sheet_a.displacement, tol);
                        let bb = disp_bucket(sheet_b.displacement, tol);
                        step_corner_disps.entry(cvs).or_default().insert(ba);
                        step_corner_disps.entry(cvs).or_default().insert(bb);
                        step_corner_disps.entry(cve).or_default().insert(ba);
                        step_corner_disps.entry(cve).or_default().insert(bb);
                    }
                }
            }
        }
    }

    let make_corner_key = |v_canon: VertexId, side: SheetSide, d: f64| -> CornerKey {
        if step_corner_disps.contains_key(&v_canon) {
            CornerKey {
                vertex: v_canon,
                side,
                disp_key: Some(disp_bucket(d, tol)),
            }
        } else {
            CornerKey {
                vertex: v_canon,
                side,
                disp_key: None,
            }
        }
    };

    // Second pass: build every edge curve and step wall.
    for &(sid_a, _, ref eus) in &sheet_input_loops {
        k.check_cancelled(OP)?;
        let Some(sheet_a) = plan.sheets.get(sid_a.0).cloned() else {
            continue;
        };

        for &eu_a in eus {
            let e_id = eu1::edge(brep, eu_a)?.ok_or_else(|| {
                Failure::new(OP, OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_a }).into_error()
            })?;

            // Thicken lamina (free) edge: unified step wall between Forward (d_max) and Reversed (d_min).
            if plan.is_thicken && is_lamina_edge(brep, e_id)? {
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

                let (rail_top_c, rail_top_ivl) = offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?;
                let (rail_bot_c, rail_bot_ivl) = offset_edge_curve(k, brep, eu_a, &sheet_bot, tol)?;

                let rail_top_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;
                let rail_bot_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;

                let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
                let cvs = uf.find(vs);
                let cve = uf.find(ve);

                let top_s_key = CornerKey {
                    vertex: cvs,
                    side: SheetSide::Forward,
                    disp_key: None,
                };
                let top_e_key = CornerKey {
                    vertex: cve,
                    side: SheetSide::Forward,
                    disp_key: None,
                };
                let bot_s_key = CornerKey {
                    vertex: cvs,
                    side: SheetSide::Reversed,
                    disp_key: None,
                };
                let bot_e_key = CornerKey {
                    vertex: cve,
                    side: SheetSide::Reversed,
                    disp_key: None,
                };

                vertex_sheets.entry(top_s_key).or_default().insert(sid_a);
                vertex_sheets.entry(top_e_key).or_default().insert(sid_a);
                vertex_sheets.entry(bot_s_key).or_default().insert(sid_bot);
                vertex_sheets.entry(bot_e_key).or_default().insert(sid_bot);

                // Top sheet traverses rail_top Forward; bottom sheet (reversed loop) traverses
                // rail_bot Reversed (opposite to step wall's Forward use of rail_bot).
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
                    rail_a_curve: rail_top_c,
                    rail_a_ivl: rail_top_ivl,
                    rail_b_curve: rail_bot_c,
                    rail_b_ivl: rail_bot_ivl,
                    va_start_key: top_s_key,
                    va_end_key: top_e_key,
                    vb_start_key: bot_s_key,
                    vb_end_key: bot_e_key,
                });
                continue;
            }

            // Manifold (or across-spine) edge between two sheets on the same `SheetSide`.
            let is_across_spine = across_partner.contains_key(&eu_a);
            let partner_eu = if let Some(&p) = across_partner.get(&eu_a) {
                Some(p)
            } else {
                eu1::radial(brep, eu_a)?
            };
            let Some(eu_b) = partner_eu else {
                continue;
            };
            let pair_key = if eu_a < eu_b {
                (sheet_a.side, eu_a, eu_b)
            } else {
                (sheet_a.side, eu_b, eu_a)
            };
            if !seen_pairs.insert(pair_key) {
                continue;
            }

            let Some(fb) = eu1::face(brep, eu_b)? else {
                continue;
            };
            let Some(&sid_b) = plan.by_face.get(&(fb, sheet_a.side)) else {
                continue;
            };
            let Some(sheet_b) = plan.sheets.get(sid_b.0).cloned() else {
                continue;
            };
            // Canonicalize `eu_b` onto `sheet_b.source_faceuse` so it always matches the
            // edgeuses collected in `sheet_input_loops`.
            let eu_b = if eu1::faceuse(brep, eu_b)? == Some(sheet_b.source_faceuse) {
                eu_b
            } else {
                eu1::mate(brep, eu_b)?.unwrap_or(eu_b)
            };

            let kind = if is_across_spine {
                MitreKind::AcrossSpine
            } else {
                classify_edge_pair(k, brep, eu_a, eu_b, &sheet_a, &sheet_b, tol, options)?
            };

            let (vs, ve) = edgeuse_vertices(brep, eu_a)?;
            let cvs = uf.find(vs);
            let cve = uf.find(ve);

            if kind == MitreKind::StepWall {
                let (rail_a_c, rail_a_ivl) = offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?;
                // `eu_b` runs opposite to `eu_a`; build rail_b in `eu_a`'s direction by reversing.
                let (rail_b_opp_c, rail_b_opp_ivl) =
                    offset_edge_curve(k, brep, eu_b, &sheet_b, tol)?;
                let (rail_b_c, rail_b_ivl) =
                    edges::orient_trimmed_curve(k, rail_b_opp_c, rail_b_opp_ivl, true)?;

                let rail_a_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;
                let rail_b_id = MitreEdgeId(next_edge_idx);
                next_edge_idx += 1;

                let va_s = make_corner_key(cvs, sheet_a.side, sheet_a.displacement);
                let va_e = make_corner_key(cve, sheet_a.side, sheet_a.displacement);
                let vb_s = make_corner_key(cvs, sheet_b.side, sheet_b.displacement);
                let vb_e = make_corner_key(cve, sheet_b.side, sheet_b.displacement);

                vertex_sheets.entry(va_s).or_default().insert(sid_a);
                vertex_sheets.entry(va_e).or_default().insert(sid_a);
                vertex_sheets.entry(vb_s).or_default().insert(sid_b);
                vertex_sheets.entry(vb_e).or_default().insert(sid_b);

                // `sheet_a` traverses rail_a Forward (`va_s -> va_e`);
                // `sheet_b` traverses rail_b Reversed (`vb_e -> vb_s`), so the step wall takes
                // `-rail_a` and `+rail_b`.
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
                    rail_a_curve: rail_a_c,
                    rail_a_ivl,
                    rail_b_curve: rail_b_c,
                    rail_b_ivl,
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
            let candidates = match kind {
                MitreKind::Sharp | MitreKind::AcrossSpine => {
                    let p0 = brep.vertex(vs)?.point;
                    let p1 = brep.vertex(ve)?.point;
                    let span = p0.distance(p1).max(1.0);
                    sharp_mitre_curves(k, &sheet_a, &sheet_b, expected_mid, span, tol, options)?
                }
                MitreKind::TangentSame
                | MitreKind::Seam
                | MitreKind::StepWall
                | MitreKind::VertexGraph
                | MitreKind::ApexCap => {
                    vec![offset_edge_curve(k, brep, eu_a, &sheet_a, tol)?]
                }
            };

            let mitre_id = MitreEdgeId(next_edge_idx);
            next_edge_idx += 1;

            // Choose CornerKey: if a sharp neighbour H meets an open face G (d=0) at a step
            // corner, the edge (H, G) attaches to G's displacement bucket (0), whereas (H, F)
            // attaches to F's displacement bucket (-t).
            let key_for = |v_c: VertexId| -> CornerKey {
                if step_corner_disps.contains_key(&v_c) {
                    let ba = disp_bucket(sheet_a.displacement, tol);
                    let bb = disp_bucket(sheet_b.displacement, tol);
                    let chosen = if step_corner_disps
                        .get(&v_c)
                        .is_some_and(|set| set.contains(&ba) && !set.contains(&bb))
                    {
                        ba
                    } else if step_corner_disps
                        .get(&v_c)
                        .is_some_and(|set| set.contains(&bb) && !set.contains(&ba))
                    {
                        bb
                    } else {
                        // Both buckets appear at this vertex (e.g. sharp edge between open face G
                        // at 0 and kept face H at -t): attach to the face whose displacement is
                        // unique (here G at 0, unless both match).
                        if (sheet_a.displacement - sheet_b.displacement).abs() > tol {
                            if sheet_a.displacement.abs() < sheet_b.displacement.abs() {
                                ba
                            } else {
                                bb
                            }
                        } else {
                            ba
                        }
                    };
                    CornerKey {
                        vertex: v_c,
                        side: sheet_a.side,
                        disp_key: Some(chosen),
                    }
                } else {
                    CornerKey {
                        vertex: v_c,
                        side: sheet_a.side,
                        disp_key: None,
                    }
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
                candidates,
            });
        }
    }

    // 5. Solve every vertex corner (k = 3, k >= 4 vertex mitre graph, and apex caps).
    let mut out_vertices: Vec<MitreVertex> = Vec::new();
    let mut corner_vertex_ids: BTreeMap<CornerKey, Vec<MitreVertexId>> = BTreeMap::new();
    let mut corner_solutions: BTreeMap<CornerKey, vertices::VertexSolution> = BTreeMap::new();
    // Newly minted connecting edges from k >= 4 vertex graphs:
    // keyed by `(SheetId, CornerKey)` -> list of `(OrientedEdge, other_sheet)`.
    let mut extra_edges: Vec<MitreEdge> = Vec::new();
    let mut sheet_vertex_splices: BTreeMap<(SheetId, MitreVertexId, MitreVertexId), OrientedEdge> =
        BTreeMap::new();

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
        for se in &shared_edges {
            if se.v_start_key == *ckey || se.v_end_key == *ckey {
                for (c, ivl) in &se.candidates {
                    inc_curves.push((se.sheet_a, se.sheet_b, c, *ivl));
                }
            }
        }

        let sol = solve_vertex_mitre(k, orig_pt, &inc_sheets, &adj, &inc_curves, tol, options)?;

        let mut allocated = Vec::new();
        let prov = if ckey.disp_key.is_some() {
            VertexProvenance::StepCorner(ckey.vertex)
        } else {
            VertexProvenance::InputVertex(ckey.vertex)
        };
        for lcv in &sol.vertices {
            let vid = MitreVertexId(out_vertices.len());
            out_vertices.push(MitreVertex {
                id: vid,
                point: lcv.point,
                tolerance: orig_v_tol,
                provenance: prov,
            });
            allocated.push(vid);
        }

        // Allocate any connecting edges minted by a k >= 4 vertex split.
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
                    tolerance: orig_v_tol,
                });
                // Splice forward (`v0 -> v1`) on sheet_a and reversed (`v1 -> v0`) on sheet_b
                // (or whichever order bridges the gap in each sheet's loop).
                sheet_vertex_splices.insert(
                    (ge.sheet_a, v0, v1),
                    OrientedEdge {
                        edge: eid,
                        direction: EdgeDirection::Forward,
                    },
                );
                sheet_vertex_splices.insert(
                    (ge.sheet_a, v1, v0),
                    OrientedEdge {
                        edge: eid,
                        direction: EdgeDirection::Reversed,
                    },
                );
                sheet_vertex_splices.insert(
                    (ge.sheet_b, v0, v1),
                    OrientedEdge {
                        edge: eid,
                        direction: EdgeDirection::Forward,
                    },
                );
                sheet_vertex_splices.insert(
                    (ge.sheet_b, v1, v0),
                    OrientedEdge {
                        edge: eid,
                        direction: EdgeDirection::Reversed,
                    },
                );
            }
        }

        corner_vertex_ids.insert(*ckey, allocated);
        corner_solutions.insert(*ckey, sol);
    }

    // Helper: pick the resolved MitreVertexId at `ckey` for the sheet pair `(sa, sb)`.
    let resolve_pair_vertex =
        |ckey: CornerKey, sa: SheetId, sb: SheetId| -> Option<MitreVertexId> {
            let sol = corner_solutions.get(&ckey)?;
            let idx = sol.vertex_for_pair(sa, sb);
            corner_vertex_ids.get(&ckey)?.get(idx).copied()
        };

    // 6. Finalize trimmed MitreEdges for shared edges and step walls.
    let mut final_edges: BTreeMap<MitreEdgeId, MitreEdge> = BTreeMap::new();
    for ee in extra_edges {
        final_edges.insert(ee.id, ee);
    }

    for se in &shared_edges {
        k.check_cancelled(OP)?;
        let v_start = resolve_pair_vertex(se.v_start_key, se.sheet_a, se.sheet_b)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let v_end = resolve_pair_vertex(se.v_end_key, se.sheet_a, se.sheet_b)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;

        let p_start = out_vertices
            .get(v_start.0)
            .map(|v| v.point)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let p_end = out_vertices
            .get(v_end.0)
            .map(|v| v.point)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;

        let chosen =
            select_curve_for_endpoints(k, &se.candidates, p_start, p_end, se.expected_mid, tol)?
                .or_else(|| se.candidates.first())
                .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;

        let (trimmed_curve, trimmed_ivl) =
            trim_curve_between_points(k, &chosen.0, chosen.1, p_start, p_end, tol)?;

        final_edges.insert(
            se.mitre_id,
            MitreEdge {
                id: se.mitre_id,
                kind: se.kind,
                curve_3d: trimmed_curve,
                interval: trimmed_ivl,
                start: v_start,
                end: v_end,
                tolerance: tol,
            },
        );
    }

    // Build unified step-wall sheets and their shared corner ruling / sharp-face splice edges.
    // Key shared step-wall side edges by unordered vertex pair `(min(va, vb), max(va, vb))`
    // so adjacent step walls at a corner share ONE edge with opposite orientations.
    let mut step_ruling_edges: BTreeMap<(MitreVertexId, MitreVertexId), MitreEdgeId> =
        BTreeMap::new();
    let mut step_ruling_uses: BTreeMap<MitreEdgeId, (usize, usize)> = BTreeMap::new();
    let mut built_step_sheets: Vec<TrimmedSheet> = Vec::new();

    for (next_sheet_idx, sw) in (plan.sheets.len()..).zip(step_walls.iter()) {
        k.check_cancelled(OP)?;
        let va_s = resolve_pair_vertex(sw.va_start_key, sw.sheet_a, sw.sheet_a)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let va_e = resolve_pair_vertex(sw.va_end_key, sw.sheet_a, sw.sheet_a)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let vb_s = resolve_pair_vertex(sw.vb_start_key, sw.sheet_b, sw.sheet_b)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let vb_e = resolve_pair_vertex(sw.vb_end_key, sw.sheet_b, sw.sheet_b)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;

        let pa_s = out_vertices
            .get(va_s.0)
            .map(|v| v.point)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let pa_e = out_vertices
            .get(va_e.0)
            .map(|v| v.point)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let pb_s = out_vertices
            .get(vb_s.0)
            .map(|v| v.point)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
        let pb_e = out_vertices
            .get(vb_e.0)
            .map(|v| v.point)
            .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;

        let (ra_c, ra_ivl) =
            trim_curve_between_points(k, &sw.rail_a_curve, sw.rail_a_ivl, pa_s, pa_e, tol)?;
        let (rb_c, rb_ivl) =
            trim_curve_between_points(k, &sw.rail_b_curve, sw.rail_b_ivl, pb_s, pb_e, tol)?;

        final_edges.insert(
            sw.rail_a_id,
            MitreEdge {
                id: sw.rail_a_id,
                kind: MitreKind::StepWall,
                curve_3d: ra_c.clone(),
                interval: ra_ivl,
                start: va_s,
                end: va_e,
                tolerance: tol,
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
                tolerance: tol,
            },
        );

        // Helper: get or create the straight ruling edge between `u` and `v`.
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

        // Step-wall loop:
        //   -rail_a (`va_e -> va_s`), ruling_start (`va_s -> vb_s`),
        //   +rail_b (`vb_s -> vb_e`), ruling_end (`vb_e -> va_e`).
        let r_start = get_or_make_ruling(va_s, vb_s, pa_s, pb_s);
        let r_end = get_or_make_ruling(vb_e, va_e, pb_e, pa_e);

        // Register both directions of each ruling as candidate loop splices for sharp neighbour
        // faces meeting this step wall (Case 2: cov-shell-again).
        for &(u, v, oe) in &[(va_s, vb_s, r_start), (vb_e, va_e, r_end)] {
            for s in &plan.sheets {
                if s.id != sw.sheet_a && s.id != sw.sheet_b {
                    sheet_vertex_splices
                        .entry((s.id, v, u))
                        .or_insert_with(|| OrientedEdge {
                            edge: oe.edge,
                            direction: oe.direction.flip(),
                        });
                }
            }
        }

        let wall_surf = build_step_wall_surface(k, &ra_c, ra_ivl, &rb_c, rb_ivl)?;
        let wall_dom = wall_surf.natural_uv_domain_with_nurb(k)?;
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
            outward_reversed: false,
            loops: vec![MitreLoop {
                edges: vec![
                    OrientedEdge {
                        edge: sw.rail_a_id,
                        direction: EdgeDirection::Reversed,
                    },
                    r_start,
                    OrientedEdge {
                        edge: sw.rail_b_id,
                        direction: EdgeDirection::Forward,
                    },
                    r_end,
                ],
                is_outer: true,
            }],
        });
    }

    // 7. Assemble dense edge vector (strictly indexed 0..N by MitreEdgeId).
    let mut out_edges: Vec<MitreEdge> = Vec::new();
    for idx in 0..next_edge_idx {
        if let Some(e) = final_edges.remove(&MitreEdgeId(idx)) {
            out_edges.push(e);
        }
    }

    // 8. Assemble trimmed loops for every surviving offset sheet, splicing in any
    //    k >= 4 vertex-graph edges or Case-2 step-wall end edges wherever consecutive
    //    edges end and start at distinct vertices.
    let mut out_sheets: Vec<TrimmedSheet> = Vec::new();
    for sheet in &plan.sheets {
        let ext_dom = sheet.extended_surface.natural_uv_domain_with_nurb(k)?;
        out_sheets.push(TrimmedSheet {
            id: sheet.id,
            role: sheet.role(),
            surface: sheet.extended_surface.clone(),
            uv_domain: ext_dom,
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
        // Reversed thicken bottom sheet traverses its loop in the opposite sense.
        if sheet.side == SheetSide::Reversed {
            raw_loop_edges.reverse();
            for oe in &mut raw_loop_edges {
                oe.direction = oe.direction.flip();
            }
        }

        // Splice any bridging edge (`VertexGraph` or Case-2 `StepWall` end) between
        // consecutive loop edges whose endpoints differ.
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
                    if let Some(&bridge) = sheet_vertex_splices.get(&(sid, curr_end, next_start)) {
                        chained.push(bridge);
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

    // Append step-wall sheets.
    for sw_sheet in built_step_sheets {
        out_sheets.push(sw_sheet);
    }

    // 9. Optional apex caps for cone/sphere tip vertices whose outward offset opens a pole
    //    (kept as pure helper ready for outward cone-tip cases).
    let _ = (build_apex_cap, SM_ERR);

    Ok(RawOffsetSurface {
        tolerance: tol,
        sheets: out_sheets,
        edges: out_edges,
        vertices: out_vertices,
        dropped_spines: plan.spine_faces.into_iter().collect(),
    })
}
