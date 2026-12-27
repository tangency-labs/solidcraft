//! Stage S3 of the unified shell, offset, and thicken construction (`tangency-labs/solidcraft#13827`,
//! §1.3 & §6 step 3): surface arrangement of `∂B` and the closed raw offset surface `Σ`,
//! imprinting and splitting all intersecting faces without a skip list, tracking coincident
//! piece multiplicity, and self-certifying winding-number cycle consistency.
//!
//! Upstream: none (solidcore-native, built atop `boolean::api_brep::piecewise_merge` and
//! `query::face::p1::point_3d_classify_at`).
//!
//! | Rust                          | Upstream |
//! |-------------------------------|----------|
//! | [`Arrangement`]               | none (3D cell complex partitioned by `∂B ∪ Σ`) |
//! | [`ArrangementCell`]           | none (3D topological cell with unbounded marker & boundary pieces) |
//! | [`ArrangementPiece`]          | none (oriented 2-face cell boundary with signed `∂B`/`Σ` multiplicities) |
//! | [`raw_offset_surface_to_brep`] | none (lifts Stage S2 [`RawOffsetSurface`] into a `Brep` for arrangement) |
//! | [`build_arrangement`]         | none (intersects all faces of `Σ` and `∂B`, classifies coincident pieces, verifies winding consistency) |
//!
//! Deviations: not upstream. Pure data shapes and functions with no executive state, no global
//! state, deterministic `BTreeMap`/`Vec` ordering, and cancellation polled inside loops.
//!
//! The merges run in one frame (#33598): when the union box of `∂B` and `Σ` is far from the
//! origin, every operand moves once by the boolean's own rule
//! ([`temporary_shift_of_box`]) and the complex moves back once, so the merges in between do
//! not each move the whole accumulated complex to the origin and back.

use solidcore_kernel::sort::CollectBTree as _;
use std::collections::{BTreeMap, VecDeque};

use solidcore_kernel::boolean::api_brep::piecewise_merge;
use solidcore_kernel::boolean::merge::p1::temporary_shift_of_box;
use solidcore_kernel::boolean::merge::p3::copy_brep;
use solidcore_kernel::error::intersect::IntersectFailure;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{EntityRef, Failure, Reason, Result, SolidError, SM_ERR};
use solidcore_kernel::geom::axis2_placement::Axis2Placement;
use solidcore_kernel::geom::extent3d::Extent3d;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::tol::USE_DEFAULT;
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::intersect::point_class::{PointClassType, PointClassification};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{det, PI};
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::query::api_queries::face_bounding_box;
use solidcore_kernel::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use solidcore_kernel::query::face::p1 as qf1;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p2::{self as bp2, ArenaNotifyState};
use solidcore_kernel::topology::brep::p3 as bp3;
use solidcore_kernel::topology::brep::p5 as bp5;
use solidcore_kernel::topology::brep::p7::FaceCurvesInput;
use solidcore_kernel::topology::brep::p8::{
    create_face_in_region_from_surface, make_faces_with_curves, FaceBuildEnv,
};
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::edgeuse::p3::TemporaryMove;
use solidcore_kernel::topology::face::p2 as face2;
use solidcore_kernel::topology::loopuse::notify_ref;
use solidcore_kernel::topology::proto_topology::p1::CopyBrepMap;
use solidcore_kernel::topology::topology_traverser::Marks;
use solidcore_kernel::topology::{Brep, FaceId, RegionId};

use super::mitres::edges::orient_trimmed_curve;
use super::mitres::{EdgeDirection, MitreKind, MitreLoop, RawOffsetSurface, SheetId, TrimmedSheet};

const OP: &str = "offset::construction::arrangement";

fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

/// Dense index of a 3D cell inside [`Arrangement::cells`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellId(pub usize);

/// Dense index of a 2D face piece inside [`Arrangement::pieces`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PieceId(pub usize);

/// Pure options controlling Stage S3 surface arrangement and coincidence classification.
#[derive(Debug, Clone, Copy)]
pub struct ArrangementOptions {
    /// Maximum normal angle deviation (radians) between a split piece and a reference face
    /// when deciding coincidence (clamped at `cos(angle.min(0.1))`).
    pub angle_tol_rad: f64,
}

impl Default for ArrangementOptions {
    fn default() -> Self {
        Self {
            angle_tol_rad: 20.0 * PI / 180.0,
        }
    }
}

/// A split 2D patch of the cell complex [`Arrangement::complex`], carrying signed
/// multiplicities from coincident source faces of `∂B` and sheets of `Σ`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrangementPiece {
    /// Dense id of this piece inside [`Arrangement::pieces`].
    pub id: PieceId,
    /// Face in [`Arrangement::complex`].
    pub face: FaceId,
    /// Cell on the `+natural_normal` side of `face` (`OrientType::Same` faceuse).
    pub pos_cell: CellId,
    /// Cell on the `-natural_normal` side of `face` (`OrientType::Opposite` faceuse).
    pub neg_cell: CellId,
    /// Signed multiplicity of `∂B` on `face` (positive along `+natural_normal`).
    pub mult_b: i32,
    /// Signed multiplicity of `Σ` on `face` (positive along `+natural_normal`); opposite
    /// coinciding sheets cancel to `0`.
    pub mult_sigma: i32,
    /// Original faces of `∂B` coinciding with this piece and their signs relative to
    /// `+natural_normal`.
    pub sources_b: Vec<(FaceId, i8)>,
    /// Offset/step sheets of `Σ` coinciding with this piece and their signs relative to
    /// `+natural_normal`.
    pub sources_sigma: Vec<(SheetId, i8)>,
    /// Each sheet of `sources_sigma` with its own winding at this piece: the faces of its outer
    /// loop covering the piece less those of its holes. Only a planar sheet with holes is
    /// emitted a loop at a time, each hole facing against the sheet; any other sheet is one
    /// face, its winding `1` wherever it covers a piece. `1` inside the sheet's trimmed
    /// region; `0` in a hole; `-1` in the part of a hole that lies past the outer loop (a hole
    /// beside a mitre that trims the face short of it), which is no part of the sheet
    /// (tangency-labs/solidcraft#32027).
    pub sigma_winding: Vec<(SheetId, i8)>,
}

impl ArrangementPiece {
    /// The winding of `sheet` at this piece ([`Self::sigma_winding`]); `0` for a sheet that
    /// does not cover it.
    #[must_use]
    pub fn sheet_winding(&self, sheet: SheetId) -> i8 {
        self.sigma_winding
            .iter()
            .find(|(s, _)| *s == sheet)
            .map_or(0, |&(_, w)| w)
    }

    /// Returns `(neighbor_cell, delta_w_b, delta_w_sigma)` when crossing this piece from
    /// `from` into the adjacent cell; returns `None` if `from` is neither side or both sides
    /// are the same cell.
    #[must_use]
    pub const fn winding_delta_from(&self, from: CellId) -> Option<(CellId, i32, i32)> {
        if from.0 == self.pos_cell.0 && self.neg_cell.0 != from.0 {
            Some((self.neg_cell, self.mult_b, self.mult_sigma))
        } else if from.0 == self.neg_cell.0 && self.pos_cell.0 != from.0 {
            Some((self.pos_cell, -self.mult_b, -self.mult_sigma))
        } else {
            None
        }
    }
}

/// One 3D cell of [`Arrangement::complex`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrangementCell {
    /// Dense id of this cell inside [`Arrangement::cells`].
    pub id: CellId,
    /// Backing topological region in [`Arrangement::complex`].
    pub region: RegionId,
    /// True for the single unbounded exterior cell (`complex.infinite_region()`).
    pub is_unbounded: bool,
    /// Incident pieces bounding this cell (both sides if a baffle touches only this cell).
    pub boundary_pieces: Vec<PieceId>,
}

/// Complete Stage S3 3D cell complex partitioned by `∂B ∪ Σ`.
#[derive(Debug)]
pub struct Arrangement {
    /// Merged topological cell complex.
    pub complex: Brep,
    /// Unbounded exterior cell (winding numbers `(w_B, w_Σ) = (0, 0)`).
    pub unbounded_cell: CellId,
    /// Dense cell list indexed by [`CellId`].
    pub cells: Vec<ArrangementCell>,
    /// Dense piece list indexed by [`PieceId`].
    pub pieces: Vec<ArrangementPiece>,
    /// Model tolerance used during arrangement and coincidence classification.
    pub tolerance: f64,
}

impl Arrangement {
    /// Computes `(w_B, w_Σ)` for every cell by BFS propagation from [`Self::unbounded_cell`]
    /// and verifies that every cycle in the cell adjacency graph agrees on `(w_B, w_Σ)` and
    /// every cell is reachable.
    ///
    /// # Errors
    ///
    /// Returns [`OffsetFailure::Defect`] if any cell is disconnected from the unbounded cell
    /// or two paths into a cell disagree on `(w_B, w_Σ)`.
    pub fn verify_winding_consistency(&self) -> Result<Vec<(i32, i32)>> {
        let mut windings: Vec<Option<(i32, i32)>> = vec![None; self.cells.len()];
        let Some(slot) = windings.get_mut(self.unbounded_cell.0) else {
            return Err(failed(OffsetFailure::Defect {
                why: "arrangement unbounded cell id out of bounds",
            }));
        };
        *slot = Some((0, 0));

        let mut queue: VecDeque<CellId> = VecDeque::new();
        queue.push_back(self.unbounded_cell);

        while let Some(cell_id) = queue.pop_front() {
            let Some((wb, ws)) = windings.get(cell_id.0).copied().flatten() else {
                continue;
            };
            let Some(cell) = self.cells.get(cell_id.0) else {
                continue;
            };
            for &pid in &cell.boundary_pieces {
                let Some(piece) = self.pieces.get(pid.0) else {
                    continue;
                };
                let Some((nbr, db, ds)) = piece.winding_delta_from(cell_id) else {
                    continue;
                };
                let next_w = (wb + db, ws + ds);
                match windings.get_mut(nbr.0) {
                    Some(Some(existing)) => {
                        if *existing != next_w {
                            return Err(failed(OffsetFailure::Defect {
                                why: "inconsistent winding numbers around arrangement cycle",
                            }));
                        }
                    }
                    Some(slot) => {
                        *slot = Some(next_w);
                        queue.push_back(nbr);
                    }
                    None => {
                        return Err(failed(OffsetFailure::Defect {
                            why: "arrangement piece references out-of-range cell",
                        }));
                    }
                }
            }
        }

        let mut out: Vec<(i32, i32)> = Vec::new();
        for w in windings {
            let Some(pair) = w else {
                return Err(failed(OffsetFailure::Defect {
                    why: "arrangement contains a cell unreachable from the unbounded region",
                }));
            };
            out.push(pair);
        }
        Ok(out)
    }
}

fn is_seam_only_analytic(raw: &RawOffsetSurface, sheet: &TrimmedSheet) -> bool {
    matches!(
        sheet.surface.kind(),
        SurfaceKind::Sphere(_) | SurfaceKind::Torus(_)
    ) && sheet.loops.iter().all(|lp| {
        lp.edges.iter().all(|oe| {
            raw.edges
                .get(oe.edge.0)
                .is_some_and(|e| e.kind == MitreKind::Seam)
        })
    })
}

fn collect_loop_curves(
    k: &Kernel,
    raw: &RawOffsetSurface,
    lp: &MitreLoop,
    curves_3d: &mut Vec<Option<solidcore_kernel::curve::curve::Curve>>,
    orientations: &mut Vec<OrientType>,
) -> Result<()> {
    for oe in &lp.edges {
        let edge = raw.edges.get(oe.edge.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "sheet loop references out-of-range mitre edge",
            })
        })?;
        let (crv, _) = orient_trimmed_curve(
            k,
            edge.curve_3d.clone(),
            edge.interval,
            oe.direction == EdgeDirection::Reversed,
        )?;
        curves_3d.push(Some(crv));
        orientations.push(OrientType::Same);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_face_curves_into_brep(
    k: &mut Kernel,
    brep: &mut Brep,
    region: RegionId,
    sheet: &TrimmedSheet,
    loop_counts: Vec<usize>,
    curves_3d: Vec<Option<solidcore_kernel::curve::curve::Curve>>,
    orientations: Vec<OrientType>,
    outward_reversed: bool,
    empty_err: &'static str,
    fenv: &mut FaceBuildEnv<'_, '_>,
    records: &mut Vec<(SheetId, FaceId, bool)>,
) -> Result<usize> {
    let build_orient = if outward_reversed {
        OrientType::Opposite
    } else {
        OrientType::Same
    };
    let input = FaceCurvesInput {
        loops: loop_counts,
        curves_3d: Some(curves_3d),
        uv_curves: None,
        orientations,
        loop_points: Vec::new(),
    };
    let made = make_faces_with_curves(
        k,
        brep,
        Some(region),
        input,
        sheet.surface.clone(),
        &sheet.uv_domain,
        build_orient,
        fenv,
    )?;
    if made.faces.is_empty() {
        return Err(failed(OffsetFailure::Defect { why: empty_err }));
    }
    let count = made.faces.len();
    for f in made.faces {
        records.push((sheet.id, f, outward_reversed));
    }
    Ok(count)
}

fn emit_sheet_into_brep(
    k: &mut Kernel,
    brep: &mut Brep,
    region: RegionId,
    raw: &RawOffsetSurface,
    sheet: &TrimmedSheet,
    fenv: &mut FaceBuildEnv<'_, '_>,
    records: &mut Vec<(SheetId, FaceId, bool)>,
) -> Result<()> {
    k.check_cancelled(OP)?;
    if is_seam_only_analytic(raw, sheet) {
        let fir = create_face_in_region_from_surface(
            k,
            brep,
            Some(region),
            Some(sheet.surface.clone()),
            &sheet.uv_domain,
            fenv,
        )?;
        records.push((sheet.id, fir.face, sheet.outward_reversed));
        return Ok(());
    }

    // Decompose multi-loop planar sheets into one signed single-loop face per non-empty
    // loop so crossing outer/hole boundaries never produce a self-crossing B-rep face
    // while preserving the exact planar 2-chain (`disk(outer) - sum disk(hole)`).
    let is_planar_multi_loop = sheet.loops.len() > 1
        && sheet
            .surface
            .is_planar(k, raw.tolerance.max(1e-7))?
            .is_planar;
    if is_planar_multi_loop {
        let mut emitted = 0usize;
        for lp in &sheet.loops {
            if lp.edges.is_empty() {
                continue;
            }
            let mut curves_3d = Vec::new();
            let mut orientations = Vec::new();
            collect_loop_curves(k, raw, lp, &mut curves_3d, &mut orientations)?;
            let face_outward_reversed = if lp.is_outer {
                sheet.outward_reversed
            } else {
                !sheet.outward_reversed
            };
            emitted += emit_face_curves_into_brep(
                k,
                brep,
                region,
                sheet,
                vec![lp.edges.len()],
                curves_3d,
                orientations,
                face_outward_reversed,
                "make_faces_with_curves produced no face for decomposed planar loop",
                fenv,
                records,
            )?;
        }
        if emitted == 0 {
            return Err(failed(OffsetFailure::Defect {
                why: "trimmed planar sheet has no non-empty boundary loop",
            }));
        }
        return Ok(());
    }

    // Order outer loops first, then inner hole loops.
    let mut loop_counts: Vec<usize> = Vec::new();
    let mut curves_3d = Vec::new();
    let mut orientations = Vec::new();
    for want_outer in [true, false] {
        for lp in sheet.loops.iter().filter(|l| l.is_outer == want_outer) {
            if lp.edges.is_empty() {
                continue;
            }
            loop_counts.push(lp.edges.len());
            collect_loop_curves(k, raw, lp, &mut curves_3d, &mut orientations)?;
        }
    }
    if loop_counts.is_empty() {
        return Err(failed(OffsetFailure::Defect {
            why: "trimmed sheet has no non-empty boundary loop",
        }));
    }
    emit_face_curves_into_brep(
        k,
        brep,
        region,
        sheet,
        loop_counts,
        curves_3d,
        orientations,
        sheet.outward_reversed,
        "make_faces_with_curves produced no face for trimmed sheet",
        fenv,
        records,
    )?;
    Ok(())
}

/// Record identifying each built face in a `Σ` B-rep: `(sheet_id, face_id, outward_reversed)`.
pub type SigmaFaceRecord = (SheetId, FaceId, bool);

type SigmaBrepGroup = (Brep, Vec<SigmaFaceRecord>);

fn build_sigma_group_brep(
    k: &mut Kernel,
    tolerance: f64,
    build: impl FnOnce(
        &mut Kernel,
        &mut Brep,
        RegionId,
        &mut FaceBuildEnv<'_, '_>,
        &mut Vec<SigmaFaceRecord>,
    ) -> Result<()>,
) -> Result<SigmaBrepGroup> {
    let mut brep = bp3::new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    bp2::set_tolerance(k, &mut brep, tolerance, true, true)?;
    brep.set_editing_enabled(true);

    let region = brep.infinite_region().ok_or_else(|| {
        failed(OffsetFailure::Defect {
            why: "new arrangement B-rep missing infinite region",
        })
    })?;
    let mut records: Vec<SigmaFaceRecord> = Vec::new();
    {
        let mut state = ArenaNotifyState::new(&brep);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let this_face = |f: FaceId| notify_ref(EntityRef::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        build(k, &mut brep, region, &mut fenv, &mut records)?;
    }
    brep.refresh_cached_topology();
    Ok((brep, records))
}

/// Converts a Stage S2 [`RawOffsetSurface`] into a `Brep` containing one face (or `C0`-split
/// faces) per [`TrimmedSheet`](super::mitres::TrimmedSheet), returning the built `Brep` and
/// `(SheetId, FaceId, outward_reversed)` records for every created face.
///
/// # Errors
///
/// Propagates kernel cancellation or B-rep face construction errors.
pub fn raw_offset_surface_to_brep(
    k: &mut Kernel,
    raw: &RawOffsetSurface,
) -> Result<(Brep, Vec<SigmaFaceRecord>)> {
    k.check_cancelled(OP)?;
    build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
        for sheet in &raw.sheets {
            emit_sheet_into_brep(k, brep, region, raw, sheet, fenv, records)?;
        }
        Ok(())
    })
}

/// Builds one standalone single-face (or `C0`-split) `Brep` per logical sheet/decomposed-loop
/// face so `build_arrangement` can merge each face of `Σ` sequentially without overlapping
/// coplanar `Other` faces triggering `TopologyIntersector::relate` `RelateConflict`.
fn raw_offset_surface_to_face_breps(
    k: &mut Kernel,
    raw: &RawOffsetSurface,
) -> Result<Vec<SigmaBrepGroup>> {
    k.check_cancelled(OP)?;
    let mut groups: Vec<SigmaBrepGroup> = Vec::new();
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        let is_planar_multi_loop = !is_seam_only_analytic(raw, sheet)
            && sheet.loops.len() > 1
            && sheet
                .surface
                .is_planar(k, raw.tolerance.max(1e-7))?
                .is_planar;
        if is_planar_multi_loop {
            let mut emitted = 0usize;
            for lp in &sheet.loops {
                if lp.edges.is_empty() {
                    continue;
                }
                let group =
                    build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                        let mut curves_3d = Vec::new();
                        let mut orientations = Vec::new();
                        collect_loop_curves(k, raw, lp, &mut curves_3d, &mut orientations)?;
                        let face_outward_reversed = if lp.is_outer {
                            sheet.outward_reversed
                        } else {
                            !sheet.outward_reversed
                        };
                        emit_face_curves_into_brep(
                            k,
                            brep,
                            region,
                            sheet,
                            vec![lp.edges.len()],
                            curves_3d,
                            orientations,
                            face_outward_reversed,
                            "make_faces_with_curves produced no face for decomposed planar loop",
                            fenv,
                            records,
                        )?;
                        Ok(())
                    })?;
                emitted += group.1.len();
                groups.push(group);
            }
            if emitted == 0 {
                return Err(failed(OffsetFailure::Defect {
                    why: "trimmed planar sheet has no non-empty boundary loop",
                }));
            }
        } else {
            let group =
                build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                    emit_sheet_into_brep(k, brep, region, raw, sheet, fenv, records)
                })?;
            groups.push(group);
        }
    }
    Ok(groups)
}

struct RefFaceMeta {
    orig_face: Option<FaceId>,
    sheet_id: Option<SheetId>,
    ref_face: FaceId,
    bbox: Extent3d,
    surface: Surface,
    outward_reversed: bool,
}

fn solid_face_outward_reversed(b: &Brep, face: FaceId) -> Result<bool> {
    let (fu1, fu2) = face2::faceuses(b, face)?;
    for fu in [fu1, fu2].into_iter().flatten() {
        if let Some(r) = eu1::faceuse_region(b, fu)? {
            if b.region(r)?.is_void() == 1 {
                return Ok(b.faceuse(fu)?.orientation == OrientType::Opposite);
            }
        }
    }
    let fu = face2::outer_faceuse(b, face)?
        .or(b.face(face)?.faceuse)
        .ok_or_else(|| failed(OffsetFailure::FaceHasNoFaceuse { face }))?;
    Ok(b.faceuse(fu)?.orientation == OrientType::Opposite)
}

fn surface_natural_normal_at(
    k: &Kernel,
    surf: &Surface,
    pt: Point3,
    uv_hint: Option<Point2>,
    tol: f64,
) -> Result<Vec3> {
    if let SurfaceKind::Plane(pl) = surf.kind() {
        let (_, n, _) = pl.is_planar();
        return n.unitize();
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
        let sol = sols.as_slice().first().ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "interior face point did not project onto its own surface",
            })
        })?;
        Point2::new(sol.start.param(0)?, sol.start.param(1)?)
    };
    surf.evaluate_normal(k, uv, Side::Right, Side::Right)?
        .unitize()
}

fn piece_side_cells(
    complex: &Brep,
    face: FaceId,
    region_to_cell: &BTreeMap<RegionId, CellId>,
) -> Result<(CellId, CellId)> {
    let (fu1, fu2) = face2::faceuses(complex, face)?;
    let mut pos_cell: Option<CellId> = None;
    let mut neg_cell: Option<CellId> = None;
    for fu in [fu1, fu2].into_iter().flatten() {
        let orient = complex.faceuse(fu)?.orientation;
        let reg = eu1::faceuse_region(complex, fu)?.ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "arrangement faceuse has no region",
            })
        })?;
        let cid = region_to_cell.get(&reg).copied().ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "arrangement faceuse references unindexed region",
            })
        })?;
        match orient {
            OrientType::Same => pos_cell = Some(cid),
            OrientType::Opposite => neg_cell = Some(cid),
            OrientType::Unknown => {
                return Err(failed(OffsetFailure::Defect {
                    why: "arrangement faceuse has Unknown orientation",
                }));
            }
        }
    }
    match (pos_cell, neg_cell) {
        (Some(p), Some(n)) => Ok((p, n)),
        _ => Err(failed(OffsetFailure::Defect {
            why: "arrangement face missing Same or Opposite faceuse",
        })),
    }
}

#[allow(clippy::too_many_arguments)]
fn check_ref_face_coincidence(
    k: &Kernel,
    p_surf: &Surface,
    x_p: Point3,
    n_p: Vec3,
    p_box: &Extent3d,
    ref_brep: &mut Brep,
    meta: &RefFaceMeta,
    coin_tol: f64,
    cos_angle_tol: f64,
) -> Result<Option<i8>> {
    if p_box.are_disjoint(&meta.bbox, coin_tol * 2.0)
        || Extent3d::from_point(x_p).are_disjoint(&meta.bbox, coin_tol * 2.0)
    {
        return Ok(None);
    }
    let union_box = p_box.union(&meta.bbox);
    if p_surf.same_analytic_surface(&meta.surface, coin_tol, &union_box) == Some(false) {
        return Ok(None);
    }
    let planar = meta.surface.is_planar(k, coin_tol)?;
    if planar.is_planar {
        if let Ok(pl_n) = planar.normal.unitize() {
            let plane_dist = pl_n.dot(x_p - planar.point).abs();
            if plane_dist > coin_tol + planar.deviation || pl_n.dot(n_p).abs() < cos_angle_tol {
                return Ok(None);
            }
        }
    }
    let mut pc = PointClassification::<EntityRef>::new(coin_tol);
    let classify = qf1::point_3d_classify_at(
        k,
        ref_brep,
        meta.ref_face,
        x_p,
        coin_tol,
        false,
        &mut pc,
        qf1::Point3dClassifyOptions::default(),
    );
    let Some(uv_ref) = (match classify {
        Ok(uv) => uv,
        Err(ref e)
            if matches!(
                e.failure().map(|f| &f.reason),
                Some(Reason::Intersect(IntersectFailure::NotOneFoot { found: 0 }))
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    }) else {
        return Ok(None);
    };
    if pc.point_class() != PointClassType::Face {
        return Ok(None);
    }
    if meta.surface.evaluate_point(k, uv_ref)?.distance(x_p) > coin_tol {
        return Ok(None);
    }
    let n_ref_nat = surface_natural_normal_at(k, &meta.surface, x_p, Some(uv_ref), coin_tol)?;
    if n_ref_nat.dot(n_p).abs() < cos_angle_tol {
        return Ok(None);
    }
    let n_ref_out = if meta.outward_reversed {
        -n_ref_nat
    } else {
        n_ref_nat
    };
    Ok(Some(if n_ref_out.dot(n_p) >= 0.0 { 1 } else { -1 }))
}

/// The frame the merges of [`build_arrangement`] run in (#33598): the translation the
/// boolean's temporary shift ([`temporary_shift_of_box`]) picks for the union box of the source
/// `source` and every group of `Σ`, or `None` when that box's center is near the origin.
///
/// Each merge's two operands lie inside that union box (within the tolerance growth of the
/// merges in between), so once everything has moved by it the center of any merge's operand
/// boxes is at most about the box's half-diagonal from the origin: a complex well under twice the
/// boolean's threshold across needs no temporary shift in any merge, and a merge past it shifts
/// as before.
/// Without the frame, each merge of a far complex moved the whole accumulated complex to the
/// origin and back (with its content digests and trim proofs), so the arrangement's work grew
/// with the square of the number of faces.
///
/// # Errors
///
/// Those of the box queries.
pub fn arrangement_frame<'a>(
    k: &Kernel,
    source: Option<&Brep>,
    sigma: impl IntoIterator<Item = &'a Brep>,
) -> Result<Option<Vec3>> {
    let opts = BoundingBoxOptions::default();
    let mut bbox = match source {
        Some(b) => calculate_bounding_box(k, b, opts)?,
        None => Extent3d::new(),
    };
    for b in sigma {
        k.check_cancelled(OP)?;
        bbox = bbox.union(&calculate_bounding_box(k, b, opts)?);
    }
    Ok(temporary_shift_of_box(&bbox))
}

/// Translates `b` by `shift` (no scale; tolerances kept, as the boolean's temporary shift).
/// With `kept`, one of the two moves of a temporary move ([`bp5::transform_temporarily`]): the
/// move back sets what the merges in between did not change back bit for bit, and proves the
/// trims only where they changed an edge, as the boolean's own temporary shift does.
fn translate_brep(
    k: &mut Kernel,
    b: &mut Brep,
    shift: Vec3,
    kept: Option<&mut TemporaryMove>,
) -> Result<()> {
    let mut xfm = Axis2Placement::IDENTITY;
    xfm.translate(shift);
    match kept {
        Some(kept) => bp5::transform_temporarily(k, b, &xfm, None, true, None, kept),
        None => bp5::transform(k, b, &xfm, None, true),
    }
}

/// Builds the Stage S3 surface arrangement of `∂B` (`source_brep`, `Some` for shell/solid
/// offset or `None` for thicken) and the closed Stage S2 raw offset surface `raw` (`Σ`).
///
/// Intersects every pair of faces whose bounding boxes meet with no skip list, preserves
/// coincident-piece signed multiplicities for both `∂B` and `Σ`, and runs
/// [`Arrangement::verify_winding_consistency`] before returning.
///
/// # Errors
///
/// Returns [`OffsetFailure::Defect`] when `raw` has no sheets or the resulting cell complex
/// fails winding-number consistency; propagates cancellation and `piecewise_merge` errors.
pub fn build_arrangement(
    k: &mut Kernel,
    source_brep: Option<&Brep>,
    raw: &RawOffsetSurface,
    options: &ArrangementOptions,
) -> Result<Arrangement> {
    k.check_cancelled(OP)?;
    if raw.sheets.is_empty() {
        return Err(failed(OffsetFailure::Defect {
            why: "cannot build arrangement from empty raw offset surface",
        }));
    }

    let (mut dest, mut b_ref, b_metas) = if let Some(src) = source_brep {
        let mut dest = copy_brep(k, src, None, None, false, true)?;
        let tol_max = dest.tolerance().max(raw.tolerance);
        if dest.tolerance() < tol_max {
            bp2::set_tolerance(k, &mut dest, tol_max, true, true)?;
        }

        let mut copy_map: CopyBrepMap<EntityRef> = CopyBrepMap::new();
        let ref_brep = copy_brep(k, src, Some(&mut copy_map), None, false, true)?;
        let mut metas: Vec<RefFaceMeta> = Vec::new();
        for ref_face in bp1::faces(&ref_brep, None)? {
            k.check_cancelled(OP)?;
            let Some(EntityRef::Face(orig_face)) =
                copy_map.get_at(Some(EntityRef::Face(ref_face)))?
            else {
                continue;
            };
            let surface = ref_brep
                .face(ref_face)?
                .surface
                .clone()
                .ok_or_else(|| failed(OffsetFailure::FaceHasNoSurface { face: orig_face }))?;
            let bbox = face_bounding_box(k, &ref_brep, ref_face, true)?;
            let outward_reversed = solid_face_outward_reversed(src, orig_face)?;
            metas.push(RefFaceMeta {
                orig_face: Some(orig_face),
                sheet_id: None,
                ref_face,
                bbox,
                surface,
                outward_reversed,
            });
        }
        (dest, Some(ref_brep), metas)
    } else {
        let mut dest = bp3::new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        bp2::set_tolerance(k, &mut dest, raw.tolerance, true, true)?;
        dest.set_editing_enabled(true);
        (dest, None, Vec::new())
    };

    // All-pairs SSI with no skip list (design §1.3): build each sheet/face group of `Σ`
    // as its own B-rep, keep an untouched reference copy for multiplicity classification,
    // and sequentially `piecewise_merge` into `dest`.
    let sigma_face_breps = raw_offset_surface_to_face_breps(k, raw)?;
    // One frame for every merge (#33598); the reference copies stay where they are. `dest`
    // moves there and back as one temporary move (its untouched geometry comes back bit for
    // bit); each group of `Σ` moves there once and comes back as part of the complex.
    let frame = arrangement_frame(k, source_brep, sigma_face_breps.iter().map(|(b, _)| b))?;
    let mut dest_move = TemporaryMove::default();
    if let Some(shift) = frame {
        translate_brep(k, &mut dest, shift, Some(&mut dest_move))?;
    }
    let mut sigma_ref_groups: Vec<(Brep, Vec<RefFaceMeta>)> = Vec::new();
    for (mut face_brep, face_records) in sigma_face_breps {
        k.check_cancelled(OP)?;
        let mut sigma_copy_map: CopyBrepMap<EntityRef> = CopyBrepMap::new();
        let ref_brep = copy_brep(k, &face_brep, Some(&mut sigma_copy_map), None, false, true)?;
        let by_orig_face: BTreeMap<FaceId, (SheetId, bool)> = face_records
            .iter()
            .map(|&(sid, fid, out_rev)| (fid, (sid, out_rev)))
            .collect_btree_map();
        let mut metas: Vec<RefFaceMeta> = Vec::new();
        for ref_face in bp1::faces(&ref_brep, None)? {
            k.check_cancelled(OP)?;
            let Some(EntityRef::Face(orig_sigma_face)) =
                sigma_copy_map.get_at(Some(EntityRef::Face(ref_face)))?
            else {
                continue;
            };
            let Some(&(sheet_id, outward_reversed)) = by_orig_face.get(&orig_sigma_face) else {
                continue;
            };
            let surface = ref_brep.face(ref_face)?.surface.clone().ok_or_else(|| {
                failed(OffsetFailure::Defect {
                    why: "sigma reference face missing surface",
                })
            })?;
            let bbox = face_bounding_box(k, &ref_brep, ref_face, true)?;
            metas.push(RefFaceMeta {
                orig_face: None,
                sheet_id: Some(sheet_id),
                ref_face,
                bbox,
                surface,
                outward_reversed,
            });
        }
        sigma_ref_groups.push((ref_brep, metas));

        if let Some(shift) = frame {
            translate_brep(k, &mut face_brep, shift, None)?;
        }
        dest.set_editing_enabled(true);
        let outcome = piecewise_merge(k, dest, face_brep, true)?;
        dest = outcome.result;
    }
    let mut complex = dest;
    if let Some(shift) = frame {
        translate_brep(k, &mut complex, -shift, Some(&mut dest_move))?;
    }
    complex.refresh_cached_topology();

    let complex_regions = bp1::regions(&complex, None)?;
    let inf_region = complex.infinite_region();
    let mut cells: Vec<ArrangementCell> = Vec::new();
    let mut region_to_cell: BTreeMap<RegionId, CellId> = BTreeMap::new();
    let mut unbounded_cell: Option<CellId> = None;

    for reg in complex_regions {
        k.check_cancelled(OP)?;
        let cid = CellId(cells.len());
        let is_unbounded = inf_region == Some(reg);
        if is_unbounded {
            unbounded_cell = Some(cid);
        }
        region_to_cell.insert(reg, cid);
        cells.push(ArrangementCell {
            id: cid,
            region: reg,
            is_unbounded,
            boundary_pieces: Vec::new(),
        });
    }

    let unbounded_cell = unbounded_cell.ok_or_else(|| {
        failed(OffsetFailure::Defect {
            why: "arrangement complex has no infinite region",
        })
    })?;

    let tol = complex.tolerance().max(raw.tolerance);
    let coin_tol = (tol * 2.0).max(1e-6);
    #[allow(clippy::manual_clamp)] // `f64::clamp` is banned as a panic site
    let cos_angle_tol = det::cos(options.angle_tol_rad.min(0.1).max(1e-4));

    let complex_faces = bp1::faces(&complex, None)?;
    let mut pieces: Vec<ArrangementPiece> = Vec::new();

    for pf in complex_faces {
        k.check_cancelled(OP)?;
        let (pos_cell, neg_cell) = piece_side_cells(&complex, pf, &region_to_cell)?;
        let p_surf = complex
            .face(pf)?
            .surface
            .clone()
            .ok_or_else(|| failed(OffsetFailure::FaceHasNoSurface { face: pf }))?;
        let x_p = face2::calculate_an_internal_point(k, &mut complex, pf)?;
        let n_p = surface_natural_normal_at(k, &p_surf, x_p, None, coin_tol)?;
        let mut p_box = face_bounding_box(k, &complex, pf, true)?;
        p_box.expand_absolute(coin_tol * 4.0);

        let mut sources_b: Vec<(FaceId, i8)> = Vec::new();
        let mut mult_b: i32 = 0;
        if let Some(ref mut br) = b_ref {
            for meta in &b_metas {
                k.check_cancelled(OP)?;
                let Some(orig_f) = meta.orig_face else {
                    continue;
                };
                if let Some(sign) = check_ref_face_coincidence(
                    k,
                    &p_surf,
                    x_p,
                    n_p,
                    &p_box,
                    br,
                    meta,
                    coin_tol,
                    cos_angle_tol,
                )? {
                    sources_b.push((orig_f, sign));
                    mult_b += i32::from(sign);
                }
            }
        }

        let mut sources_sigma: Vec<(SheetId, i8)> = Vec::new();
        let mut sigma_winding: Vec<(SheetId, i8)> = Vec::new();
        let mut mult_sigma: i32 = 0;
        for (ref_brep, metas) in &mut sigma_ref_groups {
            for meta in metas {
                k.check_cancelled(OP)?;
                let Some(sid) = meta.sheet_id else {
                    continue;
                };
                if let Some(sign) = check_ref_face_coincidence(
                    k,
                    &p_surf,
                    x_p,
                    n_p,
                    &p_box,
                    ref_brep,
                    meta,
                    coin_tol,
                    cos_angle_tol,
                )? {
                    sources_sigma.push((sid, sign));
                    mult_sigma += i32::from(sign);
                    // a face facing as its sheet is its outer loop's, one facing against it a
                    // hole's (`raw_offset_surface_to_face_breps`)
                    let own = raw
                        .sheets
                        .get(sid.0)
                        .is_none_or(|sheet| sheet.outward_reversed == meta.outward_reversed);
                    let step: i8 = if own { 1 } else { -1 };
                    match sigma_winding.iter_mut().find(|(s, _)| *s == sid) {
                        Some((_, w)) => *w = w.saturating_add(step),
                        None => sigma_winding.push((sid, step)),
                    }
                }
            }
        }

        let pid = PieceId(pieces.len());
        pieces.push(ArrangementPiece {
            id: pid,
            face: pf,
            pos_cell,
            neg_cell,
            mult_b,
            mult_sigma,
            sources_b,
            sources_sigma,
            sigma_winding,
        });
        if let Some(cell) = cells.get_mut(pos_cell.0) {
            cell.boundary_pieces.push(pid);
        }
        if neg_cell.0 != pos_cell.0 {
            if let Some(cell) = cells.get_mut(neg_cell.0) {
                cell.boundary_pieces.push(pid);
            }
        }
    }

    let arr = Arrangement {
        complex,
        unbounded_cell,
        cells,
        pieces,
        tolerance: tol,
    };
    arr.verify_winding_consistency()?;
    Ok(arr)
}
