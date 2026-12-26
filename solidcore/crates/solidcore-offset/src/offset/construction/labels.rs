//! Stage S4 of the unified shell, offset, and thicken construction (`tangency-labs/solidcraft#13827`,
//! §1.4 & §6 step 4): combinatorial winding-number cell labelling (`w_B`, `w_Σ`), cavity &
//! material component analysis, sealed-void vs. open-cavity detection, and exact `NO_ROOM` /
//! `WALLS_TOUCH` refusals with zero tolerance sampling.
//!
//! Upstream: none (solidcore-native combinatorial classification on [`Arrangement`]).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`CellLabel`]            | none (`Outside`, `Material`, `Cavity` per arranged cell) |
//! | [`PieceRole`]            | none (`MaterialBoundary`, `Opening`, internal, or exterior) |
//! | [`CavityComponent`]      | none (connected component of cavity cells: open vs. sealed void) |
//! | [`MaterialComponent`]    | none (connected component of retained material cells) |
//! | [`BoundaryShell`]        | none (connected 2-manifold component of `∂M`) |
//! | [`LabelledArrangement`]  | none (verified combinatorial labels ready for Stage S5 extraction) |
//! | [`label_arrangement`]    | none (replaces `sm_IsCavityRegion`, `RemoveExcessFaces`, `ResolveCrossingLoops`, `leaves_cavity`) |
//!
//! Deviations: not upstream. Pure combinatorial graph algorithms over `CellId`, `PieceId`,
//! and topological edges/vertices of [`Arrangement::complex`]; deterministic `BTreeMap` /
//! `BTreeSet` / `Vec` ordering; cancellation polled in loops.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use solidcore_kernel::error::offset::{OffsetFailure, WallContact};
use solidcore_kernel::error::{
    Failure, Result, SolidError, SM_ERR, SM_ERR_INVALID_INPUT, SM_ERR_OFFSET_WALLS_TOUCH,
};
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::offset::construction::sheets::SheetClass;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::face::p2 as face2;
use solidcore_kernel::topology::{
    edge, loopuse, Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, VertexId,
};

use super::arrangement::{Arrangement, ArrangementPiece, CellId, PieceId};
use super::mitres::{OffsetSpec, RawOffsetSurface, SheetId, SheetRole};

const OP: &str = "offset::construction::labels";

/// Combinatorial classification of one 3D cell in [`Arrangement::cells`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CellLabel {
    /// Ambient exterior or discarded region (`w_B == 0 && w_Σ < 1` for shell, etc.).
    Outside,
    /// Retained solid material cell `M`.
    Material,
    /// Subtracted cavity cell `C` (either connected to an opening or a sealed void).
    Cavity,
}

/// One cell of [`Arrangement`] annotated with its winding pair `(w_B, w_Σ)` and [`CellLabel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelledCell {
    /// Dense id matching [`Arrangement::cells`].
    pub id: CellId,
    /// Winding number with respect to the input solid boundary `∂B`.
    pub w_b: i32,
    /// Winding number with respect to the closed raw offset surface `Σ`.
    pub w_sigma: i32,
    /// Assigned region role (`Outside`, `Material`, or `Cavity`).
    pub label: CellLabel,
}

/// Role of one arranged 2D face patch in [`Arrangement::pieces`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceRole {
    /// Extracted boundary patch of `∂M`, separating a `Material` cell from `Outside` or `Cavity`.
    MaterialBoundary {
        /// `true` when the face's outward normal for `M` points along `-natural_normal`
        /// (i.e. `pos_cell` is `Material` and `neg_cell` is non-material); `false` when it
        /// points along `+natural_normal` (`neg_cell` is `Material`).
        flip_normal: bool,
        /// `true` when the adjacent non-material cell is `Cavity`, `false` when it is `Outside`.
        borders_cavity: bool,
    },
    /// Open-face hole patch separating a `Cavity` cell from `Outside` (omitted from `∂M`).
    Opening,
    /// Patch between two `Material` cells (for example, cancelled opposite offsets inside thin walls).
    InternalMaterial,
    /// Patch between two `Cavity` cells (for example, internal mitre walls dividing a cavity).
    InternalCavity,
    /// Unused patch between two `Outside` cells (for example, exterior swallowtails).
    ExteriorUnused,
}

/// One piece of [`Arrangement`] annotated with its combinatorial [`PieceRole`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelledPiece {
    /// Dense id matching [`Arrangement::pieces`].
    pub id: PieceId,
    /// Role of this piece relative to the retained material `M`.
    pub role: PieceRole,
}

/// A connected component of [`CellLabel::Cavity`] cells joined across [`PieceRole::InternalCavity`]
/// pieces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CavityComponent {
    /// Dense index of this cavity component.
    pub id: usize,
    /// Cells belonging to this cavity component.
    pub cells: Vec<CellId>,
    /// [`PieceRole::Opening`] pieces linking this cavity to `Outside`.
    pub opening_pieces: Vec<PieceId>,
    /// [`PieceRole::MaterialBoundary`] pieces bordering this cavity.
    pub boundary_pieces: Vec<PieceId>,
    /// `true` when at least one [`PieceRole::Opening`] piece vents this cavity to `Outside`;
    /// `false` when it is a sealed internal void.
    pub is_open: bool,
}

/// A connected component of [`CellLabel::Material`] cells joined across [`PieceRole::InternalMaterial`]
/// pieces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialComponent {
    /// Dense index of this material component.
    pub id: usize,
    /// Cells belonging to this material component.
    pub cells: Vec<CellId>,
}

/// A connected 2-manifold boundary shell of [`PieceRole::MaterialBoundary`] pieces on `∂M`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryShell {
    /// Dense index of this shell component.
    pub id: usize,
    /// Material boundary pieces forming this closed shell.
    pub pieces: Vec<PieceId>,
    /// Index into [`LabelledArrangement::cavity_components`] when this shell encloses a
    /// single sealed cavity void (`!CavityComponent::is_open`), or `None` for exterior/open shells.
    pub sealed_void_component: Option<usize>,
}

/// Complete Stage S4 combinatorial classification of [`Arrangement`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelledArrangement {
    /// Cells indexed by [`CellId`].
    pub cells: Vec<LabelledCell>,
    /// Pieces indexed by [`PieceId`].
    pub pieces: Vec<LabelledPiece>,
    /// Connected cavity components (`is_open == false` denotes sealed voids).
    pub cavity_components: Vec<CavityComponent>,
    /// Connected retained material components.
    pub material_components: Vec<MaterialComponent>,
    /// Connected 2-manifold boundary shells on `∂M`.
    pub boundary_shells: Vec<BoundaryShell>,
}

impl LabelledArrangement {
    /// Iterates `(piece_id, flip_normal)` for every [`PieceRole::MaterialBoundary`] patch on `∂M`.
    pub fn material_boundary_pieces(&self) -> impl Iterator<Item = (PieceId, bool)> + '_ {
        self.pieces.iter().filter_map(|lp| match lp.role {
            PieceRole::MaterialBoundary { flip_normal, .. } => Some((lp.id, flip_normal)),
            PieceRole::Opening
            | PieceRole::InternalMaterial
            | PieceRole::InternalCavity
            | PieceRole::ExteriorUnused => None,
        })
    }

    /// Number of sealed internal void components (`!CavityComponent::is_open`).
    #[must_use]
    pub fn sealed_void_count(&self) -> usize {
        self.cavity_components.iter().filter(|c| !c.is_open).count()
    }

    /// Number of [`PieceRole::Opening`] patches connecting cavity cells to `Outside`.
    #[must_use]
    pub fn opening_piece_count(&self) -> usize {
        self.pieces
            .iter()
            .filter(|p| matches!(p.role, PieceRole::Opening))
            .count()
    }
}

fn no_room(distance: f64) -> SolidError {
    Failure::new(OP, OffsetFailure::ShellLeavesNoCavity { distance })
        .with_status(SM_ERR_INVALID_INPUT)
        .into_error()
}

fn walls_touch(face: Option<FaceId>) -> SolidError {
    Failure::new(
        OP,
        OffsetFailure::WallsTouch {
            face,
            contact: WallContact::Touch,
        },
    )
    .with_status(SM_ERR_OFFSET_WALLS_TOUCH)
    .into_error()
}

fn defect(why: &'static str) -> SolidError {
    Failure::new(OP, OffsetFailure::Defect { why })
        .with_status(SM_ERR)
        .into_error()
}

fn classify_cell(spec: &OffsetSpec, w_b: i32, w_sigma: i32) -> CellLabel {
    match spec {
        OffsetSpec::Shell { thickness, .. } => {
            if *thickness < 0.0 {
                if w_b == 1 && w_sigma >= 1 {
                    CellLabel::Cavity
                } else if w_b == 1 {
                    CellLabel::Material
                } else {
                    CellLabel::Outside
                }
            } else if w_b == 1 {
                CellLabel::Cavity
            } else if w_b == 0 && w_sigma >= 1 {
                CellLabel::Material
            } else {
                CellLabel::Outside
            }
        }
        OffsetSpec::Thicken { .. } => {
            if w_sigma >= 1 {
                CellLabel::Material
            } else {
                CellLabel::Outside
            }
        }
        OffsetSpec::SolidOffset { distance } => {
            if *distance < 0.0 {
                if w_b == 1 && w_sigma >= 1 {
                    CellLabel::Material
                } else {
                    CellLabel::Outside
                }
            } else if w_sigma >= 1 {
                CellLabel::Material
            } else {
                CellLabel::Outside
            }
        }
        OffsetSpec::PerFace { displacements } => {
            if displacements.values().all(|&d| d <= 0.0) {
                if w_b == 1 && w_sigma >= 1 {
                    CellLabel::Material
                } else {
                    CellLabel::Outside
                }
            } else if w_sigma >= 1 {
                CellLabel::Material
            } else {
                CellLabel::Outside
            }
        }
    }
}

fn spec_failure_distance(spec: &OffsetSpec) -> f64 {
    match spec {
        OffsetSpec::Shell { thickness, .. } => *thickness,
        OffsetSpec::Thicken { d1, d2 } => (*d2 - *d1).abs(),
        OffsetSpec::SolidOffset { distance } => *distance,
        OffsetSpec::PerFace { displacements } => displacements
            .values()
            .copied()
            .fold(0.0_f64, |acc, d| acc.max(d.abs())),
    }
}

fn classify_piece(pos_label: CellLabel, neg_label: CellLabel) -> PieceRole {
    match (pos_label, neg_label) {
        (CellLabel::Material, CellLabel::Material) => PieceRole::InternalMaterial,
        (CellLabel::Cavity, CellLabel::Cavity) => PieceRole::InternalCavity,
        (CellLabel::Outside, CellLabel::Outside) => PieceRole::ExteriorUnused,
        (CellLabel::Cavity, CellLabel::Outside) | (CellLabel::Outside, CellLabel::Cavity) => {
            PieceRole::Opening
        }
        (CellLabel::Outside, CellLabel::Material) => PieceRole::MaterialBoundary {
            flip_normal: false,
            borders_cavity: false,
        },
        (CellLabel::Cavity, CellLabel::Material) => PieceRole::MaterialBoundary {
            flip_normal: false,
            borders_cavity: true,
        },
        (CellLabel::Material, CellLabel::Outside) => PieceRole::MaterialBoundary {
            flip_normal: true,
            borders_cavity: false,
        },
        (CellLabel::Material, CellLabel::Cavity) => PieceRole::MaterialBoundary {
            flip_normal: true,
            borders_cavity: true,
        },
    }
}

fn source_face_from_piece(
    piece: &ArrangementPiece,
    raw: Option<&RawOffsetSurface>,
) -> Option<FaceId> {
    if let Some(&(f, _)) = piece.sources_b.first() {
        return Some(f);
    }
    if let Some(raw_surf) = raw {
        for &(sid, _) in &piece.sources_sigma {
            if let Some(sheet) = raw_surf.sheets.get(sid.0) {
                if let SheetRole::OffsetFace { source, .. } = sheet.role {
                    return Some(source);
                }
            }
        }
    }
    None
}

fn resolve_touching_face(
    piece_ids: &[PieceId],
    arrangement: &Arrangement,
    raw: Option<&RawOffsetSurface>,
) -> Option<FaceId> {
    for &pid in piece_ids {
        if let Some(piece) = arrangement.pieces.get(pid.0) {
            if let Some(face) = source_face_from_piece(piece, raw) {
                return Some(face);
            }
        }
    }
    None
}

fn select_faceuse_for_piece(complex: &Brep, face: FaceId, flip_normal: bool) -> Result<FaceuseId> {
    let want = if flip_normal {
        OrientType::Opposite
    } else {
        OrientType::Same
    };
    let (fu1, fu2) = face2::faceuses(complex, face)?;
    for fu in [fu1, fu2].into_iter().flatten() {
        if complex.faceuse(fu)?.orientation == want {
            return Ok(fu);
        }
    }
    fu1.or(fu2)
        .ok_or_else(|| defect("arrangement boundary piece face has no faceuse"))
}

fn edgeuse_start_vertex(complex: &Brep, eu: EdgeuseId) -> Result<Option<VertexId>> {
    let Some(vu) = eu1::vertexuse(complex, eu)? else {
        return Ok(None);
    };
    Ok(complex.vertexuse(vu)?.vertex)
}

type HalfEdgeKey = (EdgeId, bool);

#[derive(Clone, Copy)]
struct VertexCorner {
    piece: PieceId,
    in_key: HalfEdgeKey,
    out_key: HalfEdgeKey,
}

fn verify_boundary_manifold(
    k: &Kernel,
    arrangement: &Arrangement,
    labelled_pieces: &[LabelledPiece],
    raw: Option<&RawOffsetSurface>,
) -> Result<BTreeMap<EdgeId, Vec<PieceId>>> {
    let complex = &arrangement.complex;
    let mut edge_uses: BTreeMap<EdgeId, Vec<PieceId>> = BTreeMap::new();
    let mut vertex_corners: BTreeMap<VertexId, Vec<VertexCorner>> = BTreeMap::new();

    for lp in labelled_pieces {
        k.check_cancelled(OP)?;
        let PieceRole::MaterialBoundary { flip_normal, .. } = lp.role else {
            continue;
        };
        let Some(piece) = arrangement.pieces.get(lp.id.0) else {
            return Err(defect("labelled piece id out of arrangement bounds"));
        };
        let fu = select_faceuse_for_piece(complex, piece.face, flip_normal)?;
        let loopuses = complex.faceuse(fu)?.loopuses.clone();

        for lu in loopuses {
            k.check_cancelled(OP)?;
            if !loopuse::is_edge_loopuse(complex, lu)? {
                continue;
            }
            // Skip degenerate curve-less pole/apex trim edges so valid closed analytic shells
            // (spheres/cones) never trigger false open-lamina or link errors.
            let mut active_eus: Vec<(EdgeuseId, EdgeId)> = Vec::new();
            for eu in eu1::loopuse_edgeuses(complex, lu)? {
                let Some(e) = eu1::edge(complex, eu)? else {
                    continue;
                };
                if edge::curve(complex, e)?.is_none() {
                    continue;
                }
                edge_uses.entry(e).or_default().push(lp.id);
                active_eus.push((eu, e));
            }
            let len = active_eus.len();
            for i in 0..len {
                let Some(&(eu_in, e_in)) = active_eus.get(i) else {
                    continue;
                };
                let next_idx = if i + 1 < len { i + 1 } else { 0 };
                let Some(&(eu_out, e_out)) = active_eus.get(next_idx) else {
                    continue;
                };
                let Some(v) = edgeuse_start_vertex(complex, eu_out)? else {
                    continue;
                };
                let in_away_same = eu1::orientation(complex, eu_in)? == OrientType::Opposite;
                let out_away_same = eu1::orientation(complex, eu_out)? == OrientType::Same;
                vertex_corners.entry(v).or_default().push(VertexCorner {
                    piece: lp.id,
                    in_key: (e_in, in_away_same),
                    out_key: (e_out, out_away_same),
                });
            }
        }
    }

    for pieces_on_edge in edge_uses.values() {
        k.check_cancelled(OP)?;
        if pieces_on_edge.len() > 2 {
            let face = resolve_touching_face(pieces_on_edge, arrangement, raw);
            return Err(walls_touch(face));
        }
        if pieces_on_edge.len() < 2 {
            return Err(defect(
                "extracted material boundary has an open lamina edge",
            ));
        }
    }

    for corners in vertex_corners.values() {
        k.check_cancelled(OP)?;
        let n = corners.len();
        if n <= 1 {
            continue;
        }
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for i in 0..n {
            let Some(ci) = corners.get(i) else {
                continue;
            };
            for j in (i + 1)..n {
                let Some(cj) = corners.get(j) else {
                    continue;
                };
                if ci.in_key == cj.in_key
                    || ci.in_key == cj.out_key
                    || ci.out_key == cj.in_key
                    || ci.out_key == cj.out_key
                {
                    if let Some(list_i) = adj.get_mut(i) {
                        list_i.push(j);
                    }
                    if let Some(list_j) = adj.get_mut(j) {
                        list_j.push(i);
                    }
                }
            }
        }

        let mut visited: Vec<bool> = vec![false; n];
        let mut queue: VecDeque<usize> = VecDeque::new();
        if let Some(first) = visited.first_mut() {
            *first = true;
            queue.push_back(0);
        }
        let mut count = 0usize;
        while let Some(cur) = queue.pop_front() {
            count += 1;
            let Some(neighbors) = adj.get(cur) else {
                continue;
            };
            for &nbr in neighbors {
                if let Some(slot) = visited.get_mut(nbr) {
                    if !*slot {
                        *slot = true;
                        queue.push_back(nbr);
                    }
                }
            }
        }
        if count < n {
            let corner_pieces: Vec<PieceId> = corners.iter().map(|c| c.piece).collect();
            let face = resolve_touching_face(&corner_pieces, arrangement, raw);
            return Err(walls_touch(face));
        }
    }

    Ok(edge_uses)
}

fn build_cell_components<F>(
    k: &Kernel,
    arrangement: &Arrangement,
    labelled_cells: &[LabelledCell],
    labelled_pieces: &[LabelledPiece],
    target_label: CellLabel,
    mut on_finish_component: F,
) -> Result<()>
where
    F: FnMut(Vec<CellId>, BTreeSet<PieceId>) -> Result<()>,
{
    let n_cells = labelled_cells.len();
    let mut visited: Vec<bool> = vec![false; n_cells];

    for start_idx in 0..n_cells {
        k.check_cancelled(OP)?;
        let Some(start_cell) = labelled_cells.get(start_idx) else {
            continue;
        };
        if start_cell.label != target_label || visited.get(start_idx).copied().unwrap_or(true) {
            continue;
        }
        if let Some(slot) = visited.get_mut(start_idx) {
            *slot = true;
        }
        let mut queue: VecDeque<CellId> = VecDeque::new();
        queue.push_back(start_cell.id);

        let mut comp_cells: Vec<CellId> = Vec::new();
        let mut incident_pieces: BTreeSet<PieceId> = BTreeSet::new();

        while let Some(cid) = queue.pop_front() {
            k.check_cancelled(OP)?;
            comp_cells.push(cid);
            let Some(cell) = arrangement.cells.get(cid.0) else {
                continue;
            };
            for &pid in &cell.boundary_pieces {
                incident_pieces.insert(pid);
                let Some(piece) = arrangement.pieces.get(pid.0) else {
                    continue;
                };
                let Some((nbr, _, _)) = piece.winding_delta_from(cid) else {
                    continue;
                };
                let Some(lp) = labelled_pieces.get(pid.0) else {
                    continue;
                };
                let same_region_bridge = match target_label {
                    CellLabel::Cavity => matches!(lp.role, PieceRole::InternalCavity),
                    CellLabel::Material => matches!(lp.role, PieceRole::InternalMaterial),
                    CellLabel::Outside => false,
                };
                if !same_region_bridge {
                    continue;
                }
                let is_target_nbr = labelled_cells
                    .get(nbr.0)
                    .is_some_and(|c| c.label == target_label);
                if is_target_nbr {
                    if let Some(slot) = visited.get_mut(nbr.0) {
                        if !*slot {
                            *slot = true;
                            queue.push_back(nbr);
                        }
                    }
                }
            }
        }
        comp_cells.sort();
        on_finish_component(comp_cells, incident_pieces)?;
    }

    Ok(())
}

fn surface_natural_normal(
    k: &Kernel,
    surf: &Surface,
    pt: Point3,
    uv_hint: Option<Point2>,
    tol: f64,
) -> Result<Option<Vec3>> {
    if let SurfaceKind::Plane(pl) = surf.kind() {
        let (_, n, _) = pl.is_planar();
        return Ok(n.unitize().ok());
    }
    let uv = if let Some(uv) = uv_hint {
        uv
    } else {
        let dom = surf.natural_uv_domain_with_nurb(k)?;
        let sols = surf.global_point_solve::<NoObject>(
            k,
            None,
            &dom,
            SolverOperation::Minimize,
            pt,
            tol.max(1e-6),
            None,
            SolutionRequested::Single,
        )?;
        let Some(sol) = sols.as_slice().first() else {
            return Ok(None);
        };
        Point2::new(sol.start.param(0)?, sol.start.param(1)?)
    };
    let n = surf.evaluate_normal(k, uv, Side::Right, Side::Right)?;
    Ok(n.unitize().ok())
}

/// Unit vector from `pt` pointing toward the axis/center/major-circle spine of an analytic
/// surface (`Cone`, `Sphere`, `BallPatch`, `Torus`). Under an inward offset (`d < 0`), only
/// convex analytics become `SheetClass::Inverted`: a spurious full-wrap swallowtail cell lies
/// on the spine side (`n_into_cell · v_to_spine > 0.5`) and wraps `> ~148°` around the spine
/// (`min_dot < -0.85` over its sampled outward radial directions), whereas a genuine concave
/// corner fillet (e.g. a `90°` inverted fillet on Rig 316) spans only a narrow angular sector
/// (`min_dot >= 0.0`).
fn inward_to_analytic_spine(surf: &Surface, pt: Point3) -> Option<Vec3> {
    match surf.kind() {
        SurfaceKind::Cone(cone) => {
            let origin = cone.rev.position.origin();
            let axis = cone.rev.position.z_axis().unitize().ok()?;
            let rel = pt - origin;
            let radial = rel - axis * rel.dot(axis);
            (-radial).unitize().ok()
        }
        SurfaceKind::Sphere(sphere) => (sphere.base().position.origin() - pt).unitize().ok(),
        SurfaceKind::BallPatch(ball) => (ball.centre() - pt).unitize().ok(),
        SurfaceKind::Torus(torus) => {
            let origin = torus.base.position.origin();
            let axis = torus.base.position.z_axis().unitize().ok()?;
            let rel = pt - origin;
            let in_plane = rel - axis * rel.dot(axis);
            let radial_dir = in_plane.unitize().ok()?;
            let spine_pt = origin + radial_dir * torus.major_radius();
            (spine_pt - pt).unitize().ok()
        }
        _ => None,
    }
}

fn collect_piece_sample_points(
    k: &Kernel,
    complex: &Brep,
    face: FaceId,
    face_rec: &solidcore_kernel::topology::Face,
    p_surf: &Surface,
) -> Result<Vec<Point3>> {
    let mut pts = Vec::new();
    let mut edge_pts_count = 0usize;
    let (fu1, fu2) = face2::faceuses(complex, face)?;
    if let Some(fu) = fu1.or(fu2) {
        let loopuses = complex.faceuse(fu)?.loopuses.clone();
        for lu in loopuses {
            if !loopuse::is_edge_loopuse(complex, lu)? {
                continue;
            }
            for eu in eu1::loopuse_edgeuses(complex, lu)? {
                k.check_cancelled(OP)?;
                if let Some(v) = edgeuse_start_vertex(complex, eu)? {
                    pts.push(complex.vertex(v)?.point);
                    edge_pts_count += 1;
                }
                let Some(e) = eu1::edge(complex, eu)? else {
                    continue;
                };
                let Some(curve) = edge::curve(complex, e)? else {
                    continue;
                };
                let ivl = edge::interval(complex, e)?;
                for step in 0..=8usize {
                    let frac = (step as f64) * 0.125;
                    let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
                    pts.push(pt);
                    edge_pts_count += 1;
                }
            }
        }
    }
    if edge_pts_count == 0 {
        let u_ivl = face_rec.uv_domain.u_interval();
        let v_ivl = face_rec.uv_domain.v_interval();
        for iu in 0..=4usize {
            let fu = (iu as f64) * 0.25;
            let u = u_ivl.evaluate(fu);
            for iv in 0..=4usize {
                k.check_cancelled(OP)?;
                let fv = (iv as f64) * 0.25;
                let v = v_ivl.evaluate(fv);
                let pt = p_surf.evaluate_point(k, Point2::new(u, v))?;
                pts.push(pt);
            }
        }
    }
    Ok(pts)
}

fn is_doubly_inverted_swallowtail_cell(
    k: &Kernel,
    arrangement: &Arrangement,
    raw: &RawOffsetSurface,
    cell_id: CellId,
) -> Result<bool> {
    let Some(arr_cell) = arrangement.cells.get(cell_id.0) else {
        return Ok(false);
    };
    let tol = arrangement.tolerance.max(raw.tolerance);
    let mut inverted_sheet_radials: BTreeMap<SheetId, Vec<Vec3>> = BTreeMap::new();

    for &pid in &arr_cell.boundary_pieces {
        k.check_cancelled(OP)?;
        let Some(piece) = arrangement.pieces.get(pid.0) else {
            continue;
        };
        if piece.pos_cell == piece.neg_cell
            || piece.mult_sigma == 0
            || !piece.sources_b.is_empty()
            || piece.sources_sigma.is_empty()
        {
            continue;
        }

        let mut inverted_inward_sheets = Vec::new();
        let mut has_non_inverted = false;
        for &(sid, _) in &piece.sources_sigma {
            if piece.hole_sigma_sheets.contains(&sid) {
                continue;
            }
            let Some(sh) = raw.sheets.get(sid.0) else {
                has_non_inverted = true;
                break;
            };
            match sh.role {
                SheetRole::OffsetFace {
                    displacement,
                    class: SheetClass::Inverted,
                    ..
                } if displacement < 0.0 => {
                    inverted_inward_sheets.push((sid, sh));
                }
                _ => {
                    has_non_inverted = true;
                    break;
                }
            }
        }
        if !has_non_inverted && !inverted_inward_sheets.is_empty() {
            let face_rec = arrangement.complex.face(piece.face)?;
            if let Some(ref p_surf) = face_rec.surface {
                let uv_mid = face_rec.uv_domain.mid();
                let x_p = p_surf.evaluate_point(k, uv_mid)?;
                if let Some(n_face) = surface_natural_normal(k, p_surf, x_p, Some(uv_mid), tol)? {
                    let n_into_cell = if cell_id == piece.pos_cell {
                        n_face
                    } else {
                        -n_face
                    };
                    let mut checked = 0usize;
                    let mut all_toward_spine = true;
                    for &(_, sh) in &inverted_inward_sheets {
                        if let Some(to_spine) = inward_to_analytic_spine(&sh.surface, x_p) {
                            checked += 1;
                            if n_into_cell.dot(to_spine) <= 0.5 {
                                all_toward_spine = false;
                                break;
                            }
                        }
                    }
                    if checked > 0 && all_toward_spine {
                        let sample_pts = collect_piece_sample_points(
                            k,
                            &arrangement.complex,
                            piece.face,
                            face_rec,
                            p_surf,
                        )?;
                        for &(sid, sh) in &inverted_inward_sheets {
                            let radials = inverted_sheet_radials.entry(sid).or_default();
                            for &pt in &sample_pts {
                                if let Some(to_spine) = inward_to_analytic_spine(&sh.surface, pt) {
                                    radials.push(-to_spine);
                                }
                            }
                        }
                    }
                }
            }
            continue;
        }

        let mut regular_inward_sheets = Vec::new();
        let mut has_non_regular = false;
        for &(sid, _) in &piece.sources_sigma {
            if piece.hole_sigma_sheets.contains(&sid) {
                continue;
            }
            let Some(sheet) = raw.sheets.get(sid.0) else {
                has_non_regular = true;
                break;
            };
            match sheet.role {
                SheetRole::OffsetFace {
                    displacement,
                    class: SheetClass::Regular,
                    ..
                } if displacement < 0.0 => {
                    regular_inward_sheets.push(sheet);
                }
                SheetRole::OffsetFace { .. }
                | SheetRole::StepWall { .. }
                | SheetRole::ApexCap { .. }
                | SheetRole::CornerStep { .. } => {
                    has_non_regular = true;
                    break;
                }
            }
        }
        if has_non_regular || regular_inward_sheets.is_empty() {
            continue;
        }

        let face_rec = arrangement.complex.face(piece.face)?;
        let Some(ref p_surf) = face_rec.surface else {
            continue;
        };
        let uv_mid = face_rec.uv_domain.mid();
        let x_p = p_surf.evaluate_point(k, uv_mid)?;
        let Some(n_face) = surface_natural_normal(k, p_surf, x_p, Some(uv_mid), tol)? else {
            continue;
        };

        let mut evaluated = 0usize;
        let mut all_point_into_cell = true;
        for sheet in regular_inward_sheets {
            let Some(n_sheet) = surface_natural_normal(k, &sheet.surface, x_p, None, tol)? else {
                all_point_into_cell = false;
                break;
            };
            let n_sheet_out = if sheet.outward_reversed {
                -n_sheet
            } else {
                n_sheet
            };
            let dot = n_sheet_out.dot(n_face);
            if dot.abs() <= 0.5 {
                continue;
            }
            evaluated += 1;
            let into_cell = (cell_id == piece.pos_cell && dot > 0.0)
                || (cell_id == piece.neg_cell && dot < 0.0);
            if !into_cell {
                all_point_into_cell = false;
                break;
            }
        }
        if evaluated > 0 && all_point_into_cell {
            return Ok(true);
        }
    }

    for radials in inverted_sheet_radials.values() {
        for (i, a) in radials.iter().enumerate() {
            if let Some(rest) = radials.get(i + 1..) {
                for b in rest {
                    if a.dot(*b) < -0.85 {
                        return Ok(true);
                    }
                }
            }
        }
    }

    Ok(false)
}

/// Applies Stage S4's exact combinatorial winding-number cavity rule to `arrangement`,
/// returning cell labels, piece roles, cavity/material components, and connected boundary shells.
///
/// Refuses empty material / empty cavity configurations with [`OffsetFailure::ShellLeavesNoCavity`]
/// (`NO_ROOM`) and non-manifold boundary contacts (`> 2` boundary faces on an edge or a
/// pinched vertex link) with [`OffsetFailure::WallsTouch`] (`SM_ERR_OFFSET_WALLS_TOUCH`).
///
/// # Errors
///
/// Returns [`OffsetFailure::ShellLeavesNoCavity`], [`OffsetFailure::WallsTouch`],
/// [`OffsetFailure::Defect`], or kernel cancellation.
pub fn label_arrangement(
    k: &Kernel,
    arrangement: &Arrangement,
    raw: Option<&RawOffsetSurface>,
    spec: &OffsetSpec,
) -> Result<LabelledArrangement> {
    k.check_cancelled(OP)?;

    if let OffsetSpec::Shell { thickness, .. } = spec {
        if *thickness == 0.0 {
            return Err(no_room(0.0));
        }
    }

    let windings = arrangement.verify_winding_consistency()?;
    let mut cells: Vec<LabelledCell> = Vec::new();

    for (idx, &(w_b, w_sigma)) in windings.iter().enumerate() {
        k.check_cancelled(OP)?;
        let label = classify_cell(spec, w_b, w_sigma);
        cells.push(LabelledCell {
            id: CellId(idx),
            w_b,
            w_sigma,
            label,
        });
    }

    if let Some(raw_surf) = raw {
        let reclassify = match spec {
            OffsetSpec::Shell { thickness, .. } if *thickness < 0.0 => {
                Some((CellLabel::Cavity, CellLabel::Material))
            }
            OffsetSpec::SolidOffset { distance } if *distance < 0.0 => {
                Some((CellLabel::Material, CellLabel::Outside))
            }
            _ => None,
        };
        if let Some((target_label, fallback_label)) = reclassify {
            for lc in &mut cells {
                k.check_cancelled(OP)?;
                if lc.label == target_label
                    && is_doubly_inverted_swallowtail_cell(k, arrangement, raw_surf, lc.id)?
                {
                    lc.label = fallback_label;
                }
            }
        }
    }

    let mut has_material = false;
    let mut has_cavity = false;
    for lc in &cells {
        match lc.label {
            CellLabel::Material => has_material = true,
            CellLabel::Cavity => has_cavity = true,
            CellLabel::Outside => {}
        }
    }

    let is_empty_failure = match spec {
        OffsetSpec::Shell { .. } => !has_cavity || !has_material,
        OffsetSpec::Thicken { .. }
        | OffsetSpec::SolidOffset { .. }
        | OffsetSpec::PerFace { .. } => !has_material,
    };
    if is_empty_failure {
        return Err(no_room(spec_failure_distance(spec)));
    }

    let mut pieces: Vec<LabelledPiece> = Vec::new();
    for piece in &arrangement.pieces {
        k.check_cancelled(OP)?;
        let pos_label = cells
            .get(piece.pos_cell.0)
            .ok_or_else(|| defect("arrangement piece pos_cell out of bounds"))?
            .label;
        let neg_label = cells
            .get(piece.neg_cell.0)
            .ok_or_else(|| defect("arrangement piece neg_cell out of bounds"))?
            .label;
        pieces.push(LabelledPiece {
            id: piece.id,
            role: classify_piece(pos_label, neg_label),
        });
    }

    let edge_uses = verify_boundary_manifold(k, arrangement, &pieces, raw)?;

    let mut cavity_components: Vec<CavityComponent> = Vec::new();
    build_cell_components(
        k,
        arrangement,
        &cells,
        &pieces,
        CellLabel::Cavity,
        |comp_cells, incident| {
            let mut opening_pieces: Vec<PieceId> = Vec::new();
            let mut boundary_pieces: Vec<PieceId> = Vec::new();
            for pid in incident {
                if let Some(lp) = pieces.get(pid.0) {
                    match lp.role {
                        PieceRole::Opening => opening_pieces.push(pid),
                        PieceRole::MaterialBoundary {
                            borders_cavity: true,
                            ..
                        } => boundary_pieces.push(pid),
                        PieceRole::MaterialBoundary { .. }
                        | PieceRole::InternalMaterial
                        | PieceRole::InternalCavity
                        | PieceRole::ExteriorUnused => {}
                    }
                }
            }
            let is_open = !opening_pieces.is_empty();
            let id = cavity_components.len();
            cavity_components.push(CavityComponent {
                id,
                cells: comp_cells,
                opening_pieces,
                boundary_pieces,
                is_open,
            });
            Ok(())
        },
    )?;

    let mut material_components: Vec<MaterialComponent> = Vec::new();
    build_cell_components(
        k,
        arrangement,
        &cells,
        &pieces,
        CellLabel::Material,
        |comp_cells, _| {
            let id = material_components.len();
            material_components.push(MaterialComponent {
                id,
                cells: comp_cells,
            });
            Ok(())
        },
    )?;

    // Map each Cavity CellId to its CavityComponent index for sealed-void attribution.
    let mut cell_to_cavity: BTreeMap<CellId, usize> = BTreeMap::new();
    for comp in &cavity_components {
        for &cid in &comp.cells {
            cell_to_cavity.insert(cid, comp.id);
        }
    }

    // Group MaterialBoundary pieces into connected 2-manifold BoundaryShells across shared edges.
    let mut boundary_adj: BTreeMap<PieceId, Vec<PieceId>> = BTreeMap::new();
    for edge_pieces in edge_uses.values() {
        if let (Some(&a), Some(&b)) = (edge_pieces.first(), edge_pieces.get(1)) {
            if a != b {
                boundary_adj.entry(a).or_default().push(b);
                boundary_adj.entry(b).or_default().push(a);
            }
        }
    }

    let mut shell_visited: BTreeSet<PieceId> = BTreeSet::new();
    let mut boundary_shells: Vec<BoundaryShell> = Vec::new();

    for lp in &pieces {
        k.check_cancelled(OP)?;
        if !matches!(lp.role, PieceRole::MaterialBoundary { .. }) || shell_visited.contains(&lp.id)
        {
            continue;
        }
        shell_visited.insert(lp.id);
        let mut queue: VecDeque<PieceId> = VecDeque::new();
        queue.push_back(lp.id);
        let mut shell_pieces: Vec<PieceId> = Vec::new();

        while let Some(cur) = queue.pop_front() {
            shell_pieces.push(cur);
            if let Some(nbrs) = boundary_adj.get(&cur) {
                for &nbr in nbrs {
                    if shell_visited.insert(nbr) {
                        queue.push_back(nbr);
                    }
                }
            }
        }
        shell_pieces.sort();

        let mut all_border_cavity = true;
        let mut touched_cavities: BTreeSet<usize> = BTreeSet::new();
        for &pid in &shell_pieces {
            let Some(lp_piece) = pieces.get(pid.0) else {
                continue;
            };
            let PieceRole::MaterialBoundary {
                flip_normal,
                borders_cavity,
            } = lp_piece.role
            else {
                all_border_cavity = false;
                break;
            };
            if !borders_cavity {
                all_border_cavity = false;
                break;
            }
            if let Some(arr_p) = arrangement.pieces.get(pid.0) {
                let cav_cell = if flip_normal {
                    arr_p.neg_cell
                } else {
                    arr_p.pos_cell
                };
                if let Some(&cav_id) = cell_to_cavity.get(&cav_cell) {
                    touched_cavities.insert(cav_id);
                }
            }
        }

        let sealed_void_component = if all_border_cavity && touched_cavities.len() == 1 {
            touched_cavities
                .into_iter()
                .next()
                .filter(|&cid| cavity_components.get(cid).is_some_and(|comp| !comp.is_open))
        } else {
            None
        };

        let id = boundary_shells.len();
        boundary_shells.push(BoundaryShell {
            id,
            pieces: shell_pieces,
            sealed_void_component,
        });
    }

    Ok(LabelledArrangement {
        cells,
        pieces,
        cavity_components,
        material_components,
        boundary_shells,
    })
}
