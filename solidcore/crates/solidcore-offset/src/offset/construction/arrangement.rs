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

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use solidcore_kernel::boolean::api_brep::{non_manifold_boolean, piecewise_merge};
use solidcore_kernel::boolean::merge::p1::temporary_shift_of_box;
use solidcore_kernel::boolean::merge::p3::copy_brep;
use solidcore_kernel::curve::curve::p8::CurveIntersectOptions;
use solidcore_kernel::curve::curve::{Curve, CurveKind};
use solidcore_kernel::curve::ellipse::{Ellipse, EllipseOptions};
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::error::intersect::IntersectFailure;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::topology::TopologyFailure;
use solidcore_kernel::error::{EntityRef, Failure, Reason, Result, SolidError, SM_ERR};
use solidcore_kernel::geom::a_object::BooleanOperation;
use solidcore_kernel::geom::axis2_placement::Axis2Placement;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::extent3d::Extent3d;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::tol::USE_DEFAULT;
use solidcore_kernel::geom::vector2d::{Point2, Vec2};
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::intersect::point_class::{PointClassType, PointClassification};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{det, EFF_ZERO, EFF_ZERO_SQRT, PI};
use solidcore_kernel::nurbs::b_spline_curve_n_lib::TrimMode;
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::offset::construction::sheets::SheetClass;
use solidcore_kernel::query::api_queries::{brep_is_manifold_solid, face_bounding_box};
use solidcore_kernel::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use solidcore_kernel::query::face::p1 as qf1;
use solidcore_kernel::surface::cone::p1::Cone;
use solidcore_kernel::surface::plane::p1::Plane;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p2::{self as bp2, ArenaNotifyState};
use solidcore_kernel::topology::brep::p3 as bp3;
use solidcore_kernel::topology::brep::p4 as bp4;
use solidcore_kernel::topology::brep::p5 as bp5;
use solidcore_kernel::topology::brep::p7::FaceCurvesInput;
use solidcore_kernel::topology::brep::p8::{
    create_face_in_region_from_surface, make_faces_with_curves, FaceBuildEnv,
};
use solidcore_kernel::topology::edge;
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::edgeuse::p3::TemporaryMove;
use solidcore_kernel::topology::face::p2 as face2;
use solidcore_kernel::topology::loopuse::notify_ref;
use solidcore_kernel::topology::proto_topology::p1::CopyBrepMap;
use solidcore_kernel::topology::topology_traverser::{face_edges, Marks};
use solidcore_kernel::topology::{Brep, FaceId, RegionId};

use crate::heal::stitch::p2 as stitch;

use super::mitres::edges::{build_step_wall_surface, orient_trimmed_curve, translate_curve};
use super::mitres::{
    EdgeDirection, MitreEdge, MitreEdgeId, MitreKind, MitreLoop, MitreVertexId, OrientedEdge,
    RawOffsetSurface, SheetId, SheetRole, TrimmedSheet,
};

const OP: &str = "offset::construction::arrangement";

#[track_caller]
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
    /// Sheets of `Σ` that matched this piece via a planar hole loop (`!lp.is_outer`), so
    /// Stage S4 does not misclassify intentional cavity-floor hole loops as inverted swallowtails.
    pub hole_sigma_sheets: BTreeSet<SheetId>,
    /// Each sheet of `sources_sigma` with its own winding at this piece: the faces of its outer
    /// loop covering the piece less those of its holes.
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
    curves_3d: &mut Vec<Option<Curve>>,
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
fn emit_face_curves_with_build_orient(
    k: &mut Kernel,
    brep: &mut Brep,
    region: RegionId,
    sheet_id: SheetId,
    surface: &Surface,
    uv_domain: &Extent2d,
    loop_counts: Vec<usize>,
    curves_3d: Vec<Option<Curve>>,
    orientations: Vec<OrientType>,
    build_orient: OrientType,
    outward_reversed: bool,
    from_hole_loop: bool,
    empty_err: &'static str,
    fenv: &mut FaceBuildEnv<'_, '_>,
    records: &mut Vec<GroupFaceRecord>,
) -> Result<usize> {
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
        surface.clone(),
        uv_domain,
        build_orient,
        fenv,
    )?;
    if made.faces.is_empty() {
        return Err(failed(OffsetFailure::Defect { why: empty_err }));
    }
    let count = made.faces.len();
    for f in made.faces {
        records.push(GroupFaceRecord {
            sheet_id,
            face_id: f,
            outward_reversed,
            from_hole_loop,
            is_full_closed_analytic: false,
        });
    }
    Ok(count)
}

#[allow(clippy::too_many_arguments)]
fn emit_face_curves_into_brep(
    k: &mut Kernel,
    brep: &mut Brep,
    region: RegionId,
    sheet_id: SheetId,
    surface: &Surface,
    uv_domain: &Extent2d,
    loop_counts: Vec<usize>,
    curves_3d: Vec<Option<Curve>>,
    orientations: Vec<OrientType>,
    outward_reversed: bool,
    from_hole_loop: bool,
    empty_err: &'static str,
    fenv: &mut FaceBuildEnv<'_, '_>,
    records: &mut Vec<GroupFaceRecord>,
) -> Result<usize> {
    let build_orient = if outward_reversed {
        OrientType::Opposite
    } else {
        OrientType::Same
    };
    emit_face_curves_with_build_orient(
        k,
        brep,
        region,
        sheet_id,
        surface,
        uv_domain,
        loop_counts,
        curves_3d,
        orientations,
        build_orient,
        outward_reversed,
        from_hole_loop,
        empty_err,
        fenv,
        records,
    )
}

enum ConeLoopOrient {
    Unknown,
    Collapsed,
    Oriented(bool),
}

fn cone_single_loop_orientation(
    k: &Kernel,
    raw: &RawOffsetSurface,
    sheet: &TrimmedSheet,
    lp: &MitreLoop,
) -> Result<ConeLoopOrient> {
    if !matches!(sheet.surface.kind(), SurfaceKind::Cone(_)) || lp.edges.is_empty() {
        return Ok(ConeLoopOrient::Unknown);
    }
    let dom = sheet.surface.natural_uv_domain_with_nurb(k)?;
    let u_span = dom.u_interval().length();
    let v_span = dom.v_interval().length();
    if u_span <= EFF_ZERO || v_span <= EFF_ZERO {
        return Ok(ConeLoopOrient::Unknown);
    }
    let v_mid = dom.v_interval().mid();
    let p_u0 = sheet
        .surface
        .evaluate_point(k, Point2::new(dom.u_min(), v_mid))?;
    let p_u1 = sheet
        .surface
        .evaluate_point(k, Point2::new(dom.u_max(), v_mid))?;
    let u_periodic = p_u0.distance(p_u1) <= raw.tolerance * 10.0;
    let solve_tol = raw.tolerance.max(EFF_ZERO);

    let project_uv = |pt: Point3, prev: Option<Point2>| -> Result<Option<Point2>> {
        let sols = sheet.surface.global_point_solve::<NoObject>(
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
        let mut u = sol.start.param(0)?;
        let v = sol.start.param(1)?;
        if let Some(prev_uv) = prev {
            if u_periodic {
                while u - prev_uv.x > 0.5 * u_span {
                    u -= u_span;
                }
                while prev_uv.x - u > 0.5 * u_span {
                    u += u_span;
                }
            }
        }
        Ok(Some(Point2::new(u, v)))
    };

    let mut uv_pts: Vec<Point2> = Vec::new();
    for oe in &lp.edges {
        k.check_cancelled(OP)?;
        let edge = raw.edges.get(oe.edge.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "sheet loop references out-of-range mitre edge",
            })
        })?;
        let reversed = oe.direction == EdgeDirection::Reversed;
        for step in 0..6_u32 {
            let s = f64::from(step) / 6.0;
            let frac = if reversed { 1.0 - s } else { s };
            let pt = edge
                .curve_3d
                .evaluate_point(k, edge.interval.evaluate(frac))?;
            let Some(uv) = project_uv(pt, uv_pts.last().copied())? else {
                return Ok(ConeLoopOrient::Unknown);
            };
            uv_pts.push(uv);
        }
    }

    let (Some(&first_uv), Some(first_oe)) = (uv_pts.first(), lp.edges.first()) else {
        return Ok(ConeLoopOrient::Unknown);
    };
    let first_edge = raw.edges.get(first_oe.edge.0).ok_or_else(|| {
        failed(OffsetFailure::Defect {
            why: "sheet loop references out-of-range mitre edge",
        })
    })?;
    let start_frac = if first_oe.direction == EdgeDirection::Reversed {
        1.0
    } else {
        0.0
    };
    let start_pt = first_edge
        .curve_3d
        .evaluate_point(k, first_edge.interval.evaluate(start_frac))?;
    let Some(start_back) = project_uv(start_pt, uv_pts.last().copied())? else {
        return Ok(ConeLoopOrient::Unknown);
    };
    let close_tol = 0.05 * u_span.min(v_span).max(1.0);
    if start_back.distance(first_uv) > close_tol {
        return Ok(ConeLoopOrient::Unknown);
    }

    let mut v_min = f64::INFINITY;
    let mut v_max = f64::NEG_INFINITY;
    for uv in &uv_pts {
        v_min = v_min.min(uv.y);
        v_max = v_max.max(uv.y);
    }
    #[allow(clippy::manual_clamp)]
    let v_lo = v_min.max(dom.v_min()).min(dom.v_max());
    #[allow(clippy::manual_clamp)]
    let v_hi = v_max.max(dom.v_min()).min(dom.v_max());
    let u_mid = dom.u_interval().mid();
    let p_v_min = sheet.surface.evaluate_point(k, Point2::new(u_mid, v_lo))?;
    let p_v_max = sheet.surface.evaluate_point(k, Point2::new(u_mid, v_hi))?;
    let uv_area = signed_area_2d(&uv_pts);
    if p_v_max.distance(p_v_min) <= raw.tolerance * 2.0 && uv_area.abs() <= 1e-10 {
        return Ok(ConeLoopOrient::Collapsed);
    }
    if uv_area.abs() <= 1e-8 * u_span * v_span.max(1e-6) {
        return Ok(ConeLoopOrient::Unknown);
    }

    let uv_mid = dom.mid();
    let derivs = sheet
        .surface
        .evaluate(k, uv_mid, 1, 1, EvaluateFlags::default())?;
    let su = derivs
        .get(1)
        .and_then(|row| row.first())
        .copied()
        .unwrap_or(Vec3::X);
    let sv = derivs
        .first()
        .and_then(|row| row.get(1))
        .copied()
        .unwrap_or(Vec3::Y);
    let n_eval = sheet
        .surface
        .evaluate_normal(k, uv_mid, Side::Right, Side::Right)?;
    let normal_dot = su.cross(sv).dot(n_eval);
    if normal_dot.abs() <= EFF_ZERO {
        return Ok(ConeLoopOrient::Unknown);
    }
    let oriented_area = if normal_dot >= 0.0 { uv_area } else { -uv_area };
    Ok(ConeLoopOrient::Oriented(oriented_area < 0.0))
}

fn planar_loop_is_zero_area(
    k: &Kernel,
    raw: &RawOffsetSurface,
    origin: Point3,
    normal: Vec3,
    lp: &MitreLoop,
) -> Result<bool> {
    let mut pts: Vec<Point3> = Vec::new();
    let mut perim = 0.0_f64;
    for oe in &lp.edges {
        let Some(edge) = raw.edges.get(oe.edge.0) else {
            return Ok(false);
        };
        let (crv, ivl) = orient_trimmed_curve(
            k,
            edge.curve_3d.clone(),
            edge.interval,
            oe.direction == EdgeDirection::Reversed,
        )?;
        let mut prev = crv.evaluate_point(k, ivl.min())?;
        pts.push(prev);
        for step in 1..=4usize {
            let p = crv.evaluate_point(k, ivl.evaluate(step as f64 / 4.0))?;
            perim += prev.distance(p);
            if step < 4 {
                pts.push(p);
            }
            prev = p;
        }
    }
    if pts.len() < 3 || perim <= raw.tolerance {
        return Ok(true);
    }
    let Ok(n) = normal.unitize() else {
        return Ok(false);
    };
    let mut area_vec = Vec3::ZERO;
    for (i, &a) in pts.iter().enumerate() {
        let next_idx = if i + 1 == pts.len() { 0 } else { i + 1 };
        let Some(&b) = pts.get(next_idx) else {
            continue;
        };
        area_vec += (a - origin).cross(b - origin);
    }
    let area = 0.5 * area_vec.dot(n).abs();
    let area_tol = (0.05 * raw.tolerance * perim).max(raw.tolerance * raw.tolerance);
    Ok(area <= area_tol)
}

fn emit_sheet_into_brep(
    k: &mut Kernel,
    brep: &mut Brep,
    region: RegionId,
    raw: &RawOffsetSurface,
    sheet: &TrimmedSheet,
    dropped_loops: &BTreeSet<(SheetId, usize)>,
    fenv: &mut FaceBuildEnv<'_, '_>,
    records: &mut Vec<GroupFaceRecord>,
) -> Result<()> {
    k.check_cancelled(OP)?;
    if is_seam_only_analytic(raw, sheet) || matches!(sheet.role, SheetRole::ApexCap { .. }) {
        let fir = create_face_in_region_from_surface(
            k,
            brep,
            Some(region),
            Some(sheet.surface.clone()),
            &sheet.uv_domain,
            fenv,
        )?;
        records.push(GroupFaceRecord {
            sheet_id: sheet.id,
            face_id: fir.face,
            outward_reversed: sheet.outward_reversed,
            from_hole_loop: false,
            is_full_closed_analytic: is_seam_only_analytic(raw, sheet),
        });
        return Ok(());
    }

    let mut kept_loops: Vec<&MitreLoop> = sheet
        .loops
        .iter()
        .enumerate()
        .filter(|&(lp_idx, lp)| {
            !dropped_loops.contains(&(sheet.id, lp_idx)) && !lp.edges.is_empty()
        })
        .map(|(_, lp)| lp)
        .collect();

    let planar = sheet.surface.is_planar(k, raw.tolerance.max(1e-7))?;
    if planar.is_planar
        && !kept_loops.is_empty()
        && !matches!(sheet.role, SheetRole::StepWall { .. })
    {
        let had_loops = true;
        let mut non_zero = Vec::new();
        for lp in kept_loops {
            if !planar_loop_is_zero_area(k, raw, planar.point, planar.normal, lp)? {
                non_zero.push(lp);
            }
        }
        kept_loops = non_zero;
        if had_loops && kept_loops.is_empty() {
            return Ok(());
        }
    }

    // Decompose multi-loop planar sheets into one signed single-loop face per non-empty
    // loop so crossing outer/hole boundaries never produce a self-crossing B-rep face
    // while preserving the exact planar 2-chain (`disk(outer) - sum disk(hole)`).
    let is_planar_multi_loop = kept_loops.len() > 1 && planar.is_planar;
    if is_planar_multi_loop {
        let mut emitted = 0usize;
        for lp in kept_loops {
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
                sheet.id,
                &sheet.surface,
                &sheet.uv_domain,
                vec![lp.edges.len()],
                curves_3d,
                orientations,
                face_outward_reversed,
                !lp.is_outer,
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
        for lp in kept_loops
            .iter()
            .copied()
            .filter(|l| l.is_outer == want_outer)
        {
            loop_counts.push(lp.edges.len());
            collect_loop_curves(k, raw, lp, &mut curves_3d, &mut orientations)?;
        }
    }
    if loop_counts.is_empty() {
        return Err(failed(OffsetFailure::Defect {
            why: "trimmed sheet has no non-empty boundary loop",
        }));
    }
    let face_outward_reversed = if kept_loops.len() == 1
        && matches!(sheet.surface.kind(), SurfaceKind::Cone(_))
        && !matches!(sheet.role, SheetRole::StepWall { .. })
    {
        if let Some(first_lp) = kept_loops.first() {
            match cone_single_loop_orientation(k, raw, sheet, first_lp)? {
                ConeLoopOrient::Collapsed => return Ok(()),
                ConeLoopOrient::Oriented(rev) => rev,
                ConeLoopOrient::Unknown => sheet.outward_reversed,
            }
        } else {
            sheet.outward_reversed
        }
    } else {
        sheet.outward_reversed
    };
    emit_face_curves_into_brep(
        k,
        brep,
        region,
        sheet.id,
        &sheet.surface,
        &sheet.uv_domain,
        loop_counts,
        curves_3d,
        orientations,
        face_outward_reversed,
        false,
        "make_faces_with_curves produced no face for trimmed sheet",
        fenv,
        records,
    )?;
    Ok(())
}

/// Record identifying each built face in a `Σ` B-rep: `(sheet_id, face_id, outward_reversed)`.
pub type SigmaFaceRecord = (SheetId, FaceId, bool);

#[derive(Debug, Clone, Copy)]
struct GroupFaceRecord {
    sheet_id: SheetId,
    face_id: FaceId,
    outward_reversed: bool,
    from_hole_loop: bool,
    is_full_closed_analytic: bool,
}

type SigmaBrepGroup = (Brep, Vec<GroupFaceRecord>);

pub(super) fn repair_periodic_seam_uv_trims(k: &Kernel, brep: &mut Brep) -> Result<()> {
    use solidcore_kernel::geom::axis2_placement::Axis2Placement;
    use solidcore_kernel::nurbs::b_spline_surface::p1::SurfParamType;
    use solidcore_kernel::topology::edgeuse::p1::UvTrimCurveArg;

    for f in bp1::faces(brep, None)? {
        let Some(surf) = brep.face(f)?.surface.clone() else {
            continue;
        };
        let dom = surf.natural_uv_domain_with_nurb(k)?;
        let u_per = surf.is_periodic(k, &dom, SurfParamType::U)?;
        let v_per = surf.is_periodic(k, &dom, SurfParamType::V)?;
        if !u_per && !v_per {
            continue;
        }
        let u_span = dom.u_interval().length();
        let v_span = dom.v_interval().length();
        let mut cur_fu = brep.face(f)?.faceuse;
        while let Some(fu) = cur_fu {
            let lus = brep.faceuse(fu)?.loopuses.clone();
            for lu in lus {
                let eus = solidcore_kernel::topology::loopuse::edgeuses(brep, lu, None, None)?;
                if eus.len() < 3 {
                    continue;
                }
                let mut ends: Vec<Option<(Point3, Point3)>> = Vec::new();
                for &eu in &eus {
                    if let (Some(uvc), _) = eu1::uv_trim_curve(brep, eu)? {
                        let iv = uvc.natural_interval();
                        let p0 = uvc.evaluate_point(k, iv.min())?;
                        let p1 = uvc.evaluate_point(k, iv.max())?;
                        let ordered = match eu1::orientation(brep, eu)? {
                            OrientType::Same | OrientType::Unknown => (p0, p1),
                            OrientType::Opposite => (p1, p0),
                        };
                        ends.push(Some(ordered));
                    } else {
                        ends.push(None);
                    }
                }
                for (i, &eu) in eus.iter().enumerate() {
                    let Some((p0, p1)) = ends.get(i).copied().flatten() else {
                        continue;
                    };
                    let prev_idx = i
                        .checked_sub(1)
                        .unwrap_or_else(|| eus.len().saturating_sub(1));
                    let next_idx = if i + 1 < eus.len() { i + 1 } else { 0 };
                    let (Some((_, prev_end)), Some((next_start, _))) = (
                        ends.get(prev_idx).copied().flatten(),
                        ends.get(next_idx).copied().flatten(),
                    ) else {
                        continue;
                    };
                    let mut shift = Vec3::ZERO;
                    if v_per && v_span > EFF_ZERO {
                        let tol_v = 0.05 * v_span;
                        if (prev_end.y - (p0.y + v_span)).abs() <= tol_v
                            && (next_start.y - (p1.y + v_span)).abs() <= tol_v
                        {
                            shift.y = v_span;
                        } else if (prev_end.y - (p0.y - v_span)).abs() <= tol_v
                            && (next_start.y - (p1.y - v_span)).abs() <= tol_v
                        {
                            shift.y = -v_span;
                        }
                    }
                    if u_per && u_span > EFF_ZERO && shift == Vec3::ZERO {
                        let tol_u = 0.05 * u_span;
                        if (prev_end.x - (p0.x + u_span)).abs() <= tol_u
                            && (next_start.x - (p1.x + u_span)).abs() <= tol_u
                        {
                            shift.x = u_span;
                        } else if (prev_end.x - (p0.x - u_span)).abs() <= tol_u
                            && (next_start.x - (p1.x - u_span)).abs() <= tol_u
                        {
                            shift.x = -u_span;
                        }
                    }
                    if shift != Vec3::ZERO {
                        if let (Some(uvc), _) = eu1::uv_trim_curve(brep, eu)? {
                            let mut moved = uvc.clone();
                            let mut xf = Axis2Placement::IDENTITY;
                            xf.translate(shift);
                            moved.transform(k, &xf, None)?;
                            eu1::set_uv_trim_curve(
                                brep,
                                eu,
                                UvTrimCurveArg::New(Box::new(moved)),
                                brep.tolerance(),
                                true,
                                None,
                            )?;
                        }
                    }
                }
            }
            cur_fu = brep.faceuse(fu)?.mate;
            if cur_fu == brep.face(f)?.faceuse {
                break;
            }
        }
    }
    Ok(())
}

fn build_sigma_group_brep(
    k: &mut Kernel,
    tolerance: f64,
    build: impl FnOnce(
        &mut Kernel,
        &mut Brep,
        RegionId,
        &mut FaceBuildEnv<'_, '_>,
        &mut Vec<GroupFaceRecord>,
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
    let mut records: Vec<GroupFaceRecord> = Vec::new();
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
    bp2::create_missing_uv_trim_curves(k, &mut brep)?;
    repair_periodic_seam_uv_trims(k, &mut brep)?;
    brep.set_editing_enabled(false);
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
    let empty_drops = BTreeSet::new();
    let (brep, recs) =
        build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
            for sheet in &raw.sheets {
                emit_sheet_into_brep(k, brep, region, raw, sheet, &empty_drops, fenv, records)?;
            }
            Ok(())
        })?;
    let flat = recs
        .into_iter()
        .map(|r| (r.sheet_id, r.face_id, r.outward_reversed))
        .collect();
    Ok((brep, flat))
}

#[allow(clippy::cast_possible_truncation)]
fn loop_axis_winding(
    k: &Kernel,
    raw: &RawOffsetSurface,
    edges: &[OrientedEdge],
    origin: Point3,
    z_axis: Vec3,
    x_axis: Vec3,
    y_axis: Vec3,
) -> Result<i32> {
    let mut pts: Vec<Point3> = Vec::new();
    for oe in edges {
        k.check_cancelled(OP)?;
        let edge = raw.edges.get(oe.edge.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "sheet loop references out-of-range mitre edge",
            })
        })?;
        for step in 0..16_u32 {
            let s = f64::from(step) / 16.0;
            let frac = match oe.direction {
                EdgeDirection::Forward => s,
                EdgeDirection::Reversed => 1.0 - s,
            };
            pts.push(
                edge.curve_3d
                    .evaluate_point(k, edge.interval.evaluate(frac))?,
            );
        }
    }
    let Some(first_pt) = pts.first().copied() else {
        return Ok(0);
    };
    pts.push(first_pt);
    let mut total = 0.0_f64;
    for pair in pts.windows(2) {
        let (Some(&p0), Some(&p1)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        let r0 = p0 - origin;
        let w0 = r0 - z_axis * r0.dot(z_axis);
        let r1 = p1 - origin;
        let w1 = r1 - z_axis * r1.dot(z_axis);
        let x0 = w0.dot(x_axis);
        let y0 = w0.dot(y_axis);
        let x1 = w1.dot(x_axis);
        let y1 = w1.dot(y_axis);
        total += det::atan2(x0 * y1 - y0 * x1, x0 * x1 + y0 * y1);
    }
    Ok((total / (2.0 * PI)).round() as i32)
}

fn cycle_axial_stats(
    k: &Kernel,
    raw: &RawOffsetSurface,
    edges: &[OrientedEdge],
    origin: Point3,
    z_axis: Vec3,
) -> Result<(f64, f64, f64)> {
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    let mut z_sum = 0.0_f64;
    let mut count = 0_u32;
    for oe in edges {
        k.check_cancelled(OP)?;
        let edge = raw.edges.get(oe.edge.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "sheet loop references out-of-range mitre edge",
            })
        })?;
        for step in 0..8_u32 {
            let s = f64::from(step) / 8.0;
            let pt = edge.curve_3d.evaluate_point(k, edge.interval.evaluate(s))?;
            let z = (pt - origin).dot(z_axis);
            z_min = z_min.min(z);
            z_max = z_max.max(z);
            z_sum += z;
            count += 1;
        }
    }
    let avg = if count > 0 {
        z_sum / f64::from(count)
    } else {
        0.0
    };
    Ok((z_min, z_max, avg))
}

struct BreakoutDetection {
    dropped_loops: BTreeSet<(SheetId, usize)>,
    breakout_cyls: BTreeMap<SheetId, (f64, f64)>,
}

/// Detects full-360° breakout cylinders whose single loop splits at a `MitreKind::Seam` edge
/// into an axial end-cap cycle (`|w| == 1`) and a contractible breakout intersection cycle
/// (`w == 0`) shared with a multi-loop partner sheet (`∂Σ = 0` preserved when decomposed).
fn detect_breakout_cylinders(k: &Kernel, raw: &RawOffsetSurface) -> Result<BreakoutDetection> {
    let mut dropped_loops: BTreeSet<(SheetId, usize)> = BTreeSet::new();
    let mut breakout_cyls: BTreeMap<SheetId, (f64, f64)> = BTreeMap::new();
    let plane_tol = raw.tolerance * 10.0;

    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        if sheet.loops.len() != 1 {
            continue;
        }
        let SurfaceKind::Cone(cone) = sheet.surface.kind() else {
            continue;
        };
        if !cone.is_cylinder() || cone.rev().anal_uv_domain.u_interval().length() < 360.0 - 1e-6 {
            continue;
        }
        let Some(lp) = sheet.loops.first() else {
            continue;
        };
        let mut seam_positions: Vec<usize> = Vec::new();
        for (idx, oe) in lp.edges.iter().enumerate() {
            if raw
                .edges
                .get(oe.edge.0)
                .is_some_and(|e| e.kind == MitreKind::Seam)
            {
                seam_positions.push(idx);
            }
        }
        if seam_positions.len() != 2 {
            continue;
        }
        let (Some(&i0), Some(&i1)) = (seam_positions.first(), seam_positions.get(1)) else {
            continue;
        };
        let (Some(oe0), Some(oe1)) = (lp.edges.get(i0), lp.edges.get(i1)) else {
            continue;
        };
        if oe0.edge != oe1.edge || oe0.direction == oe1.direction {
            continue;
        }
        let cycle_a: Vec<OrientedEdge> = lp.edges.get(i0 + 1..i1).unwrap_or(&[]).to_vec();
        let mut cycle_b: Vec<OrientedEdge> = lp.edges.get(i1 + 1..).unwrap_or(&[]).to_vec();
        cycle_b.extend_from_slice(lp.edges.get(..i0).unwrap_or(&[]));
        if cycle_a.is_empty() || cycle_b.is_empty() {
            continue;
        }

        let pos = &cone.rev().position;
        let origin = pos.origin();
        let Ok(z_axis) = pos.z_axis().unitize() else {
            continue;
        };
        let Ok(x_axis) = pos.x_axis().unitize() else {
            continue;
        };
        let Ok(y_axis) = pos.y_axis().unitize() else {
            continue;
        };

        let w_a = loop_axis_winding(k, raw, &cycle_a, origin, z_axis, x_axis, y_axis)?;
        let w_b = loop_axis_winding(k, raw, &cycle_b, origin, z_axis, x_axis, y_axis)?;
        let (full_cycle, break_cycle) = if w_a.abs() == 1 && w_b == 0 {
            (&cycle_a, &cycle_b)
        } else if w_b.abs() == 1 && w_a == 0 {
            (&cycle_b, &cycle_a)
        } else {
            continue;
        };

        let (z_min_full, z_max_full, _) = cycle_axial_stats(k, raw, full_cycle, origin, z_axis)?;
        if z_max_full - z_min_full > plane_tol {
            continue;
        }
        let z_full = 0.5 * (z_min_full + z_max_full);
        let (_, _, z_break_avg) = cycle_axial_stats(k, raw, break_cycle, origin, z_axis)?;
        if (z_break_avg - z_full).abs() <= plane_tol {
            continue;
        }

        let break_ids: BTreeSet<MitreEdgeId> = break_cycle.iter().map(|oe| oe.edge).collect();
        if break_ids.is_empty() {
            continue;
        }
        let mut matched_partner: Option<(SheetId, usize)> = None;
        for partner in &raw.sheets {
            if partner.id == sheet.id || partner.loops.len() <= 1 {
                continue;
            }
            for (lp_idx, p_lp) in partner.loops.iter().enumerate() {
                if p_lp.edges.len() == break_ids.len() {
                    let p_ids: BTreeSet<MitreEdgeId> =
                        p_lp.edges.iter().map(|oe| oe.edge).collect();
                    if p_ids == break_ids {
                        matched_partner = Some((partner.id, lp_idx));
                        break;
                    }
                }
            }
            if matched_partner.is_some() {
                break;
            }
        }
        if let Some(partner_hit) = matched_partner {
            dropped_loops.insert(partner_hit);
            breakout_cyls.insert(sheet.id, (z_full, z_break_avg));
        }
    }

    Ok(BreakoutDetection {
        dropped_loops,
        breakout_cyls,
    })
}

fn emit_breakout_cylinder_groups(
    k: &mut Kernel,
    raw: &RawOffsetSurface,
    sheet: &TrimmedSheet,
    z_full: f64,
    z_break_avg: f64,
    sbox: &Extent3d,
    groups: &mut Vec<SigmaBrepGroup>,
) -> Result<()> {
    let SurfaceKind::Cone(cone) = sheet.surface.kind() else {
        return Err(failed(OffsetFailure::Defect {
            why: "breakout cylinder sheet is not a Cone",
        }));
    };
    let mut pos = cone.rev().position;
    let origin = pos.origin();
    let z_axis = pos.z_axis().unitize()?;
    let r = cone.bot_radius();
    let dir = if z_break_avg < z_full { -1.0 } else { 1.0 };
    let pad = sbox.max_length().max(r * 4.0) + 10.0;

    let mut z_ext = z_break_avg;
    for corner in sbox.corners() {
        let zc = (corner - origin).dot(z_axis);
        if dir < 0.0 {
            z_ext = z_ext.min(zc);
        } else {
            z_ext = z_ext.max(zc);
        }
    }
    let z_far = z_ext + dir * pad;
    let z_lo = z_full.min(z_far);
    let z_hi = z_full.max(z_far);

    pos.set_origin(origin + z_axis * z_lo);
    let cyl_surf = Surface::from(Cone::create_canonical(
        k,
        &pos,
        r,
        r,
        z_hi - z_lo,
        cone.rev().swap_uv(),
        cone.inside_out(),
    )?);
    let cyl_dom = cyl_surf.natural_uv_domain_with_nurb(k)?;

    let uv_mid = cyl_dom.evaluate(0.5, 0.5);
    let pt_mid = cyl_surf.evaluate_point(k, uv_mid)?;
    let n_nat = cyl_surf
        .evaluate_normal(k, uv_mid, Side::Right, Side::Right)?
        .unitize()?;
    let n_cyl_out = if sheet.outward_reversed {
        -n_nat
    } else {
        n_nat
    };
    let rel_mid = pt_mid - origin;
    let radial_out = (rel_mid - z_axis * rel_mid.dot(z_axis)).unitize()?;
    let cap_outward_n = if n_cyl_out.dot(radial_out) >= 0.0 {
        z_axis * dir
    } else {
        -(z_axis * dir)
    };

    let cyl_group = build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
        let fir = create_face_in_region_from_surface(
            k,
            brep,
            Some(region),
            Some(cyl_surf),
            &cyl_dom,
            fenv,
        )?;
        records.push(GroupFaceRecord {
            sheet_id: sheet.id,
            face_id: fir.face,
            outward_reversed: sheet.outward_reversed,
            from_hole_loop: false,
            is_full_closed_analytic: false,
        });
        Ok(())
    })?;
    groups.push(cyl_group);

    let ref_vec = if cap_outward_n.dot(Vec3::X).abs() < 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let px = ref_vec.cross(cap_outward_n).unitize()?;
    let py = cap_outward_n.cross(px).unitize()?;
    let p_far = origin + z_axis * z_far;
    let cap_dom = Extent2d::from_bounds(-r - 1.0, -r - 1.0, r + 1.0, r + 1.0);
    let cap_plane = Surface::from(Plane::new(p_far, px, py, Vec2::new(1.0, 1.0), &cap_dom));
    let cap_circle = Curve::from(Ellipse::new_circle(
        k,
        p_far,
        px,
        py,
        Extent1d::from_min_max(0.0, 360.0),
        r,
        &EllipseOptions::default(),
    )?);

    let cap_group = build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
        let input = FaceCurvesInput {
            loops: vec![1],
            curves_3d: Some(vec![Some(cap_circle)]),
            uv_curves: None,
            orientations: vec![OrientType::Same],
            loop_points: Vec::new(),
        };
        let made = make_faces_with_curves(
            k,
            brep,
            Some(region),
            input,
            cap_plane,
            &cap_dom,
            OrientType::Same,
            fenv,
        )?;
        if made.faces.is_empty() {
            return Err(failed(OffsetFailure::Defect {
                why: "make_faces_with_curves produced no face for breakout cylinder far cap",
            }));
        }
        for f in made.faces {
            records.push(GroupFaceRecord {
                sheet_id: sheet.id,
                face_id: f,
                outward_reversed: false,
                from_hole_loop: false,
                is_full_closed_analytic: false,
            });
        }
        Ok(())
    })?;
    groups.push(cap_group);

    Ok(())
}

fn dedup_cycle_2d(pts: Vec<(Point2, Point3)>, tol: f64) -> Vec<(Point2, Point3)> {
    let mut out: Vec<(Point2, Point3)> = Vec::new();
    for item in pts {
        if let Some(last) = out.last() {
            if last.1.distance(item.1) <= tol {
                continue;
            }
        }
        out.push(item);
    }
    while out.len() > 1 {
        let same_ends = match (out.first(), out.last()) {
            (Some(a), Some(b)) => a.1.distance(b.1) <= tol,
            _ => false,
        };
        if same_ends {
            out.pop();
        } else {
            break;
        }
    }
    out
}

fn split_self_intersecting_polygon_2d(
    k: &Kernel,
    initial: Vec<(Point2, Point3)>,
    p_ref: Point3,
    px: Vec3,
    py: Vec3,
    tol: f64,
) -> Result<Vec<Vec<(Point2, Point3)>>> {
    const MAX_SPLITS: usize = 64;
    let cleaned = dedup_cycle_2d(initial, tol);
    if cleaned.len() < 3 {
        return Ok(Vec::new());
    }

    let mut queue: VecDeque<Vec<(Point2, Point3)>> = VecDeque::new();
    queue.push_back(cleaned);
    let mut out: Vec<Vec<(Point2, Point3)>> = Vec::new();
    let mut splits: usize = 0;

    while let Some(cyc) = queue.pop_front() {
        k.check_cancelled(OP)?;
        let cyc = dedup_cycle_2d(cyc, tol);
        let n = cyc.len();
        if n < 3 {
            continue;
        }
        if splits >= MAX_SPLITS {
            out.push(cyc);
            continue;
        }

        // First split any pinch where two non-adjacent vertices coincide.
        let mut pinch_split: Option<(usize, usize)> = None;
        for i in 0..n {
            let Some((_, pi)) = cyc.get(i) else {
                continue;
            };
            for j in (i + 2)..n {
                if i == 0 && j + 1 == n {
                    continue;
                }
                let Some((_, pj)) = cyc.get(j) else {
                    continue;
                };
                if pi.distance(*pj) <= tol {
                    pinch_split = Some((i, j));
                    break;
                }
            }
            if pinch_split.is_some() {
                break;
            }
        }
        if let Some((i, j)) = pinch_split {
            let mut cyc_a: Vec<(Point2, Point3)> = Vec::new();
            cyc_a.extend(cyc.get(..=i).into_iter().flatten().copied());
            cyc_a.extend(cyc.get((j + 1)..).into_iter().flatten().copied());
            let mut cyc_b: Vec<(Point2, Point3)> = Vec::new();
            cyc_b.extend(cyc.get(i..j).into_iter().flatten().copied());
            splits += 1;
            queue.push_back(cyc_a);
            queue.push_back(cyc_b);
            continue;
        }

        // Next split any edge whose interior contains another vertex of the cycle (handles
        // 180° collinear hairpin spikes and collinear T-junctions; the inserted vertex then
        // triggers `pinch_split` on the next iteration and drops any 2-vertex zero-area spike).
        let mut t_split: Option<(usize, (Point2, Point3))> = None;
        for i in 0..n {
            let next_i = if i + 1 == n { 0 } else { i + 1 };
            let (Some(&(a0, _)), Some(&(a1, _))) = (cyc.get(i), cyc.get(next_i)) else {
                continue;
            };
            let seg = Vec2::new(a1.x - a0.x, a1.y - a0.y);
            let seg_len = (seg.x * seg.x + seg.y * seg.y).sqrt();
            if seg_len <= tol * 2.0 {
                continue;
            }
            let dir = Vec2::new(seg.x / seg_len, seg.y / seg_len);
            for (vk_idx, &(pk2, pk3)) in cyc.iter().enumerate() {
                if vk_idx == i || vk_idx == next_i {
                    continue;
                }
                let rel = Vec2::new(pk2.x - a0.x, pk2.y - a0.y);
                let proj = rel.x * dir.x + rel.y * dir.y;
                let perp = (rel.x * dir.y - rel.y * dir.x).abs();
                if perp <= tol && proj > tol && proj < seg_len - tol {
                    t_split = Some((i, (pk2, pk3)));
                    break;
                }
            }
            if t_split.is_some() {
                break;
            }
        }
        if let Some((i, v_pt)) = t_split {
            let mut next_cyc: Vec<(Point2, Point3)> = Vec::new();
            next_cyc.extend(cyc.get(..=i).into_iter().flatten().copied());
            next_cyc.push(v_pt);
            next_cyc.extend(cyc.get((i + 1)..).into_iter().flatten().copied());
            splits += 1;
            queue.push_back(next_cyc);
            continue;
        }

        // Next split proper interior edge-edge crossings.
        let mut cross_split: Option<(usize, usize, (Point2, Point3))> = None;
        for i in 0..n {
            let next_i = if i + 1 == n { 0 } else { i + 1 };
            let (Some(&(a0, _)), Some(&(a1, _))) = (cyc.get(i), cyc.get(next_i)) else {
                continue;
            };
            let d1 = Vec2::new(a1.x - a0.x, a1.y - a0.y);
            for j in (i + 2)..n {
                if i == 0 && j + 1 == n {
                    continue;
                }
                let next_j = if j + 1 == n { 0 } else { j + 1 };
                let (Some(&(b0, _)), Some(&(b1, _))) = (cyc.get(j), cyc.get(next_j)) else {
                    continue;
                };
                let d2 = Vec2::new(b1.x - b0.x, b1.y - b0.y);
                let denom = d1.x * d2.y - d1.y * d2.x;
                if denom.abs() <= 1e-12 {
                    continue;
                }
                let diff = Vec2::new(b0.x - a0.x, b0.y - a0.y);
                let s = (diff.x * d2.y - diff.y * d2.x) / denom;
                let t = (diff.x * d1.y - diff.y * d1.x) / denom;
                if s > 1e-9 && s < 1.0 - 1e-9 && t > 1e-9 && t < 1.0 - 1e-9 {
                    let x2 = Point2::new(a0.x + s * d1.x, a0.y + s * d1.y);
                    let x3 = p_ref + px * x2.x + py * x2.y;
                    cross_split = Some((i, j, (x2, x3)));
                    break;
                }
            }
            if cross_split.is_some() {
                break;
            }
        }
        if let Some((i, j, x_pt)) = cross_split {
            let mut cyc_a: Vec<(Point2, Point3)> = Vec::new();
            cyc_a.extend(cyc.get(..=i).into_iter().flatten().copied());
            cyc_a.push(x_pt);
            cyc_a.extend(cyc.get((j + 1)..).into_iter().flatten().copied());

            let mut cyc_b: Vec<(Point2, Point3)> = Vec::new();
            cyc_b.push(x_pt);
            cyc_b.extend(cyc.get((i + 1)..=j).into_iter().flatten().copied());

            splits += 1;
            queue.push_back(cyc_a);
            queue.push_back(cyc_b);
        } else {
            out.push(cyc);
        }
    }
    Ok(out)
}

fn signed_area_2d(pts: &[Point2]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for i in 0..n {
        let next = if i + 1 == n { 0 } else { i + 1 };
        if let (Some(a), Some(b)) = (pts.get(i), pts.get(next)) {
            sum += a.x * b.y - b.x * a.y;
        }
    }
    0.5 * sum
}

fn is_straight_mitre_edge(k: &Kernel, edge: &MitreEdge, tol: f64) -> Result<bool> {
    match edge.curve_3d.kind() {
        CurveKind::Line(_) => Ok(true),
        CurveKind::BSpline(bsp) => {
            let (pts, weights) = bsp.control_polygon()?;
            if pts.len() < 2 || weights.iter().any(|&w| w <= 0.0) {
                return Ok(false);
            }
            let p0 = edge.curve_3d.evaluate_point(k, edge.interval.min())?;
            let p1 = edge.curve_3d.evaluate_point(k, edge.interval.max())?;
            let Ok(dir) = (p1 - p0).unitize() else {
                return Ok(false);
            };
            let line_tol = tol * 10.0;
            Ok(pts
                .iter()
                .all(|&q| (q - p0).cross(dir).length() <= line_tol))
        }
        _ => Ok(false),
    }
}

fn segment_bounds_3d(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    margin: f64,
) -> Result<([f64; 3], [f64; 3], Point3, Point3)> {
    let p_start = curve.evaluate_point(k, ivl.min())?;
    let p_end = curve.evaluate_point(k, ivl.max())?;
    let mut bmin = [
        p_start.x.min(p_end.x),
        p_start.y.min(p_end.y),
        p_start.z.min(p_end.z),
    ];
    let mut bmax = [
        p_start.x.max(p_end.x),
        p_start.y.max(p_end.y),
        p_start.z.max(p_end.z),
    ];
    for step in 1..8_u32 {
        let p = curve.evaluate_point(k, ivl.evaluate(f64::from(step) / 8.0))?;
        bmin[0] = bmin[0].min(p.x);
        bmin[1] = bmin[1].min(p.y);
        bmin[2] = bmin[2].min(p.z);
        bmax[0] = bmax[0].max(p.x);
        bmax[1] = bmax[1].max(p.y);
        bmax[2] = bmax[2].max(p.z);
    }
    bmin[0] -= margin;
    bmin[1] -= margin;
    bmin[2] -= margin;
    bmax[0] += margin;
    bmax[1] += margin;
    bmax[2] += margin;
    Ok((bmin, bmax, p_start, p_end))
}

fn bounds_overlap_3d(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> bool {
    a.0[0] <= b.1[0]
        && a.1[0] >= b.0[0]
        && a.0[1] <= b.1[1]
        && a.1[1] >= b.0[1]
        && a.0[2] <= b.1[2]
        && a.1[2] >= b.0[2]
}

fn trim_subinterval(k: &Kernel, curve: &Curve, t0: f64, t1: f64) -> Result<(Curve, Extent1d)> {
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let p0 = curve.evaluate_point(k, t0)?;
        let p1 = curve.evaluate_point(k, t1)?;
        let line = Curve::from(Line::from_points(p0, p1, 3));
        let ivl = line.natural_interval();
        return Ok((line, ivl));
    }
    let mut trimmed = curve.clone();
    let mut span = Extent1d::from_min_max(t0, t1);
    trimmed.trim(k, &mut span, TrimMode::Silent)?;
    let out_ivl = trimmed.natural_interval();
    Ok((trimmed, out_ivl))
}

fn emit_curved_sheet_groups(
    k: &mut Kernel,
    raw: &RawOffsetSurface,
    sheet: &TrimmedSheet,
    lp: &MitreLoop,
    combine_into_single_group: bool,
    groups: &mut Vec<SigmaBrepGroup>,
) -> Result<bool> {
    const MAX_CURVED_SPLITS: usize = 16;

    struct BuiltCyclePayload {
        edge_count: usize,
        curves_3d: Vec<Option<Curve>>,
        orientations: Vec<OrientType>,
        face_outward_reversed: bool,
        uv_box: [f64; 4],
    }

    let mut initial: Vec<(Curve, Extent1d, MitreEdgeId)> = Vec::new();
    for oe in &lp.edges {
        k.check_cancelled(OP)?;
        let edge = raw.edges.get(oe.edge.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "sheet loop references out-of-range mitre edge",
            })
        })?;
        let (crv, ivl) = orient_trimmed_curve(
            k,
            edge.curve_3d.clone(),
            edge.interval,
            oe.direction == EdgeDirection::Reversed,
        )?;
        initial.push((crv, ivl, oe.edge));
    }

    let mut queue: VecDeque<Vec<(Curve, Extent1d, MitreEdgeId)>> = VecDeque::new();
    queue.push_back(initial);
    let mut out_cycles: Vec<Vec<(Curve, Extent1d, MitreEdgeId)>> = Vec::new();
    let mut splits: usize = 0;

    let margin = raw.tolerance * 20.0;
    let end_guard = raw.tolerance * 10.0;
    let intersect_opts = CurveIntersectOptions::default();

    while let Some(cyc) = queue.pop_front() {
        k.check_cancelled(OP)?;
        let n = cyc.len();
        if n < 2 || splits >= MAX_CURVED_SPLITS {
            out_cycles.push(cyc);
            continue;
        }

        let mut seg_meta = Vec::new();
        for &(ref c, ivl, _) in &cyc {
            k.check_cancelled(OP)?;
            seg_meta.push(segment_bounds_3d(k, c, ivl, margin)?);
        }

        let mut crossing: Option<(usize, usize, f64, f64)> = None;
        for i in 0..n {
            let (Some(&(ref c_i, ivl_i, eid_i)), Some(&(min_i, max_i, p_i0, p_i1))) =
                (cyc.get(i), seg_meta.get(i))
            else {
                continue;
            };
            let param_tol_i = EFF_ZERO_SQRT * (1.0 + ivl_i.length());
            for j in (i + 1)..n {
                k.check_cancelled(OP)?;
                let (Some(&(ref c_j, ivl_j, eid_j)), Some(&(min_j, max_j, p_j0, p_j1))) =
                    (cyc.get(j), seg_meta.get(j))
                else {
                    continue;
                };
                if eid_i == eid_j {
                    continue;
                }
                if !bounds_overlap_3d((min_i, max_i), (min_j, max_j)) {
                    continue;
                }
                let sols = c_i.global_curve_intersect::<NoObject>(
                    k,
                    &ivl_i,
                    c_j,
                    &ivl_j,
                    raw.tolerance,
                    &intersect_opts,
                )?;
                let param_tol_j = EFF_ZERO_SQRT * (1.0 + ivl_j.length());
                for sol in sols.as_slice() {
                    let t_i = sol.start.param(0)?;
                    let t_j = sol.start.param(1)?;
                    if t_i <= ivl_i.min() + param_tol_i
                        || t_i >= ivl_i.max() - param_tol_i
                        || t_j <= ivl_j.min() + param_tol_j
                        || t_j >= ivl_j.max() - param_tol_j
                    {
                        continue;
                    }
                    let pt_i = c_i.evaluate_point(k, t_i)?;
                    let pt_j = c_j.evaluate_point(k, t_j)?;
                    if pt_i.distance(pt_j) > margin {
                        continue;
                    }
                    if pt_i.distance(p_i0) <= end_guard
                        || pt_i.distance(p_i1) <= end_guard
                        || pt_i.distance(p_j0) <= end_guard
                        || pt_i.distance(p_j1) <= end_guard
                    {
                        continue;
                    }
                    crossing = Some((i, j, t_i, t_j));
                    break;
                }
                if crossing.is_some() {
                    break;
                }
            }
            if crossing.is_some() {
                break;
            }
        }

        if let Some((i, j, t_i, t_j)) = crossing {
            let (Some(&(ref c_i, ivl_i, eid_i)), Some(&(ref c_j, ivl_j, eid_j))) =
                (cyc.get(i), cyc.get(j))
            else {
                out_cycles.push(cyc);
                continue;
            };
            let (i_pre_c, i_pre_ivl) = trim_subinterval(k, c_i, ivl_i.min(), t_i)?;
            let (i_post_c, i_post_ivl) = trim_subinterval(k, c_i, t_i, ivl_i.max())?;
            let (j_pre_c, j_pre_ivl) = trim_subinterval(k, c_j, ivl_j.min(), t_j)?;
            let (j_post_c, j_post_ivl) = trim_subinterval(k, c_j, t_j, ivl_j.max())?;

            let mut cyc_a: Vec<(Curve, Extent1d, MitreEdgeId)> = Vec::new();
            cyc_a.extend(cyc.get(..i).into_iter().flatten().cloned());
            cyc_a.push((i_pre_c, i_pre_ivl, eid_i));
            cyc_a.push((j_post_c, j_post_ivl, eid_j));
            cyc_a.extend(cyc.get((j + 1)..).into_iter().flatten().cloned());

            let mut cyc_b: Vec<(Curve, Extent1d, MitreEdgeId)> = Vec::new();
            cyc_b.push((i_post_c, i_post_ivl, eid_i));
            cyc_b.extend(cyc.get((i + 1)..j).into_iter().flatten().cloned());
            cyc_b.push((j_pre_c, j_pre_ivl, eid_j));

            splits += 1;
            queue.push_back(cyc_a);
            queue.push_back(cyc_b);
        } else {
            out_cycles.push(cyc);
        }
    }

    if splits == 0 {
        return Ok(false);
    }

    let u_span = sheet.uv_domain.u_interval().length();
    let v_span = sheet.uv_domain.v_interval().length();
    let u_periodic = u_span >= 2.0 * PI - 1e-2;
    let v_periodic = v_span >= 2.0 * PI - 1e-2;
    let solve_tol = raw.tolerance.max(EFF_ZERO);

    let mut built_cycles: Vec<BuiltCyclePayload> = Vec::new();
    for cyc in out_cycles {
        k.check_cancelled(OP)?;
        if cyc.len() < 2 {
            continue;
        }
        let mut uv_pts: Vec<Point2> = Vec::new();
        for &(ref c, ivl, _) in &cyc {
            k.check_cancelled(OP)?;
            for step in 0..6_u32 {
                let pt = c.evaluate_point(k, ivl.evaluate(f64::from(step) / 6.0))?;
                let sols = sheet.surface.global_point_solve::<NoObject>(
                    k,
                    None,
                    &sheet.uv_domain,
                    SolverOperation::Minimize,
                    pt,
                    solve_tol,
                    None,
                    SolutionRequested::Single,
                )?;
                let Some(sol) = sols.as_slice().first() else {
                    continue;
                };
                let mut u = sol.start.param(0)?;
                let mut v = sol.start.param(1)?;
                if let Some(prev) = uv_pts.last().copied() {
                    if u_periodic && u_span > EFF_ZERO {
                        while u - prev.x > 0.5 * u_span {
                            u -= u_span;
                        }
                        while prev.x - u > 0.5 * u_span {
                            u += u_span;
                        }
                    }
                    if v_periodic && v_span > EFF_ZERO {
                        while v - prev.y > 0.5 * v_span {
                            v -= v_span;
                        }
                        while prev.y - v > 0.5 * v_span {
                            v += v_span;
                        }
                    }
                }
                uv_pts.push(Point2::new(u, v));
            }
        }
        let uv_area = signed_area_2d(&uv_pts);
        if uv_area.abs() <= 1e-10 {
            continue;
        }
        let mut u_min = f64::INFINITY;
        let mut v_min = f64::INFINITY;
        let mut u_max = f64::NEG_INFINITY;
        let mut v_max = f64::NEG_INFINITY;
        for p in &uv_pts {
            u_min = u_min.min(p.x);
            v_min = v_min.min(p.y);
            u_max = u_max.max(p.x);
            v_max = v_max.max(p.y);
        }
        let face_outward_reversed = uv_area < 0.0;
        let edge_count = cyc.len();
        let mut curves_3d: Vec<Option<Curve>> = Vec::new();
        let mut orientations: Vec<OrientType> = Vec::new();
        if face_outward_reversed {
            for (c, _, _) in cyc.into_iter().rev() {
                curves_3d.push(Some(c));
                orientations.push(OrientType::Opposite);
            }
        } else {
            for (c, _, _) in cyc {
                curves_3d.push(Some(c));
                orientations.push(OrientType::Same);
            }
        }
        built_cycles.push(BuiltCyclePayload {
            edge_count,
            curves_3d,
            orientations,
            face_outward_reversed,
            uv_box: [u_min, v_min, u_max, v_max],
        });
    }

    let can_combine = combine_into_single_group && built_cycles.len() > 1 && {
        let mut non_overlapping = true;
        'pair_chk: for a_idx in 0..built_cycles.len() {
            for b_idx in (a_idx + 1)..built_cycles.len() {
                let (Some(ca), Some(cb)) = (built_cycles.get(a_idx), built_cycles.get(b_idx))
                else {
                    continue;
                };
                let [au0, av0, au1, av1] = ca.uv_box;
                let [bu0, bv0, bu1, bv1] = cb.uv_box;
                let disjoint = au1 <= bu0 + 1e-6
                    || bu1 <= au0 + 1e-6
                    || av1 <= bv0 + 1e-6
                    || bv1 <= av0 + 1e-6;
                if !disjoint {
                    non_overlapping = false;
                    break 'pair_chk;
                }
            }
        }
        non_overlapping
    };

    if can_combine {
        let group = build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
            for payload in built_cycles {
                emit_face_curves_with_build_orient(
                    k,
                    brep,
                    region,
                    sheet.id,
                    &sheet.surface,
                    &sheet.uv_domain,
                    vec![payload.edge_count],
                    payload.curves_3d,
                    payload.orientations,
                    OrientType::Same,
                    payload.face_outward_reversed,
                    !lp.is_outer,
                    "make_faces_with_curves produced no face for split curved sheet loop",
                    fenv,
                    records,
                )?;
            }
            Ok(())
        })?;
        groups.push(group);
    } else {
        for payload in built_cycles {
            k.check_cancelled(OP)?;
            let group =
                build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                    emit_face_curves_with_build_orient(
                        k,
                        brep,
                        region,
                        sheet.id,
                        &sheet.surface,
                        &sheet.uv_domain,
                        vec![payload.edge_count],
                        payload.curves_3d,
                        payload.orientations,
                        OrientType::Same,
                        payload.face_outward_reversed,
                        !lp.is_outer,
                        "make_faces_with_curves produced no face for split curved sheet loop",
                        fenv,
                        records,
                    )?;
                    Ok(())
                })?;
            groups.push(group);
        }
    }

    Ok(true)
}

fn find_edge_partner(
    raw: &RawOffsetSurface,
    sheet_id: SheetId,
    eid: MitreEdgeId,
) -> Option<&TrimmedSheet> {
    raw.sheets.iter().find(|other| {
        other.id != sheet_id
            && other
                .loops
                .iter()
                .any(|lp| lp.edges.iter().any(|oe| oe.edge == eid))
    })
}

fn point_strictly_outside_face(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
    pt: Point3,
    tol: f64,
) -> Result<bool> {
    let mut pc = PointClassification::<EntityRef>::new(tol);
    match qf1::point_3d_classify_at(
        k,
        brep,
        face,
        pt,
        tol,
        false,
        &mut pc,
        qf1::Point3dClassifyOptions::default(),
    ) {
        Ok(Some(_)) => Ok(!matches!(
            pc.point_class(),
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
        )),
        Ok(None) => Ok(true),
        Err(ref e)
            if matches!(
                e.failure().map(|f| &f.reason),
                Some(Reason::Intersect(IntersectFailure::NotOneFoot { found: 0 }))
            ) =>
        {
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

fn surface_is_perpendicular_wall(surf: &Surface, n_out: Vec3) -> bool {
    match surf.kind() {
        SurfaceKind::Plane(pl) => pl
            .is_planar()
            .1
            .unitize()
            .is_ok_and(|pn| pn.dot(n_out).abs() <= 1e-4),
        SurfaceKind::Cone(cone) if cone.is_cylinder() => cone
            .rev()
            .position
            .z_axis()
            .unitize()
            .is_ok_and(|ax| ax.dot(n_out).abs() >= 1.0 - 1e-4),
        _ => false,
    }
}

struct OuterWallSegment<'a> {
    partner: &'a TrimmedSheet,
    is_straight: bool,
    c_bot: Curve,
    ivl_bot: Extent1d,
    p0: Point3,
    p1: Point3,
}

#[allow(clippy::too_many_arguments)]
fn maybe_emit_overshoot_extension_prism(
    k: &mut Kernel,
    raw: &RawOffsetSurface,
    sheet: &TrimmedSheet,
    kept_loops: &[&MitreLoop],
    outer_lp: &MitreLoop,
    outer_group_idx: usize,
    p_ref: Point3,
    n_nat: Vec3,
    sbox: &Extent3d,
    groups: &mut Vec<SigmaBrepGroup>,
) -> Result<()> {
    let SheetRole::OffsetFace { displacement, .. } = sheet.role else {
        return Ok(());
    };
    if displacement >= -raw.tolerance || outer_lp.edges.is_empty() {
        return Ok(());
    }

    let Some(outer_group) = groups.get_mut(outer_group_idx) else {
        return Ok(());
    };
    let Some(outer_face_id) = outer_group.1.first().map(|r| r.face_id) else {
        return Ok(());
    };

    let mut any_hole_overshoot = false;
    let mut overshoot_under_opening = false;
    let cls_tol = raw.tolerance * 2.0;

    'hole_scan: for lp in kept_loops {
        if lp.is_outer {
            continue;
        }
        for oe in &lp.edges {
            let Some(edge) = raw.edges.get(oe.edge.0) else {
                continue;
            };
            let partner = find_edge_partner(raw, sheet.id, oe.edge);
            if partner.is_some_and(|p| {
                matches!(
                    p.role,
                    SheetRole::OffsetFace {
                        class: SheetClass::Inverted,
                        ..
                    }
                )
            }) {
                continue;
            }
            let partner_is_open = partner.is_some_and(|p| {
                matches!(
                    p.role,
                    SheetRole::OffsetFace { displacement, .. } if displacement.abs() <= raw.tolerance
                )
            });
            for step in 0..=8_u32 {
                k.check_cancelled(OP)?;
                let pt = edge
                    .curve_3d
                    .evaluate_point(k, edge.interval.evaluate(f64::from(step) / 8.0))?;
                if point_strictly_outside_face(k, &mut outer_group.0, outer_face_id, pt, cls_tol)? {
                    any_hole_overshoot = true;
                    if partner_is_open {
                        overshoot_under_opening = true;
                        break 'hole_scan;
                    }
                }
            }
        }
    }

    if !any_hole_overshoot || overshoot_under_opening {
        return Ok(());
    }

    let n_out = if sheet.outward_reversed {
        -n_nat
    } else {
        n_nat
    };
    let ref_vec = if n_out.dot(Vec3::X).abs() < 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let oy = n_out.cross(ref_vec).unitize()?;
    let ox = oy.cross(n_out).unitize()?;

    let mut u_min = f64::INFINITY;
    let mut u_max = f64::NEG_INFINITY;
    let mut v_min = f64::INFINITY;
    let mut v_max = f64::NEG_INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    for corner in sbox.corners() {
        let d = corner - p_ref;
        let u = d.dot(ox);
        let v = d.dot(oy);
        let z = d.dot(n_out);
        u_min = u_min.min(u);
        u_max = u_max.max(u);
        v_min = v_min.min(v);
        v_max = v_max.max(v);
        z_max = z_max.max(z);
    }

    let mut outer_pts_2d: Vec<Point2> = Vec::new();
    for oe in &outer_lp.edges {
        let Some(edge) = raw.edges.get(oe.edge.0) else {
            return Ok(());
        };
        let rev = oe.direction == EdgeDirection::Reversed;
        for step in 0..8_u32 {
            k.check_cancelled(OP)?;
            let s = f64::from(step) / 8.0;
            let frac = if rev { 1.0 - s } else { s };
            let pt = edge
                .curve_3d
                .evaluate_point(k, edge.interval.evaluate(frac))?;
            let d = pt - p_ref;
            let u = d.dot(ox);
            let v = d.dot(oy);
            u_min = u_min.min(u);
            u_max = u_max.max(u);
            v_min = v_min.min(v);
            v_max = v_max.max(v);
            outer_pts_2d.push(Point2::new(u, v));
        }
    }
    let outer_area = signed_area_2d(&outer_pts_2d);
    if outer_area.abs() <= raw.tolerance * raw.tolerance {
        return Ok(());
    }

    let ccw_oe: Vec<OrientedEdge> = if outer_area >= 0.0 {
        outer_lp.edges.clone()
    } else {
        outer_lp
            .edges
            .iter()
            .rev()
            .map(|oe| OrientedEdge {
                edge: oe.edge,
                direction: match oe.direction {
                    EdgeDirection::Forward => EdgeDirection::Reversed,
                    EdgeDirection::Reversed => EdgeDirection::Forward,
                },
            })
            .collect()
    };

    let mut segments: Vec<OuterWallSegment<'_>> = Vec::new();
    let is_single_edge = ccw_oe.len() == 1;
    for oe in ccw_oe {
        k.check_cancelled(OP)?;
        let Some(partner) = find_edge_partner(raw, sheet.id, oe.edge) else {
            return Ok(());
        };
        let is_moved_wall = matches!(
            partner.role,
            SheetRole::OffsetFace { displacement, .. } if displacement < -raw.tolerance
        );
        if !is_moved_wall || !surface_is_perpendicular_wall(&partner.surface, n_out) {
            return Ok(());
        }
        let Some(edge) = raw.edges.get(oe.edge.0) else {
            return Ok(());
        };
        let (c_bot, ivl_bot) = orient_trimmed_curve(
            k,
            edge.curve_3d.clone(),
            edge.interval,
            oe.direction == EdgeDirection::Reversed,
        )?;
        let p0 = c_bot.evaluate_point(k, ivl_bot.min())?;
        let p1 = c_bot.evaluate_point(k, ivl_bot.max())?;
        if is_single_edge {
            let is_closed_cyl = p0.distance(p1) <= raw.tolerance * 10.0
                && matches!(partner.surface.kind(), SurfaceKind::Cone(c) if c.is_cylinder());
            if !is_closed_cyl {
                return Ok(());
            }
        } else if p0.distance(p1) <= raw.tolerance && matches!(c_bot.kind(), CurveKind::Line(_)) {
            continue;
        }
        let is_straight = is_straight_mitre_edge(k, edge, raw.tolerance)?;
        segments.push(OuterWallSegment {
            partner,
            is_straight,
            c_bot,
            ivl_bot,
            p0,
            p1,
        });
    }
    if segments.is_empty() {
        return Ok(());
    }

    let pad = sbox.max_length().max(10.0) + 10.0;
    let u_lo = u_min - pad;
    let u_hi = u_max + pad;
    let v_lo = v_min - pad;
    let v_hi = v_max + pad;
    let h = z_max.max(0.0) + pad;

    let c0 = p_ref + ox * u_lo + oy * v_lo;
    let c1 = p_ref + ox * u_hi + oy * v_lo;
    let c2 = p_ref + ox * u_hi + oy * v_hi;
    let c3 = p_ref + ox * u_lo + oy * v_hi;
    let t0 = c0 + n_out * h;
    let t1 = c1 + n_out * h;
    let t2 = c2 + n_out * h;
    let t3 = c3 + n_out * h;

    let mut cw_hole_curves: Vec<Option<Curve>> = Vec::new();
    for seg in segments.iter().rev() {
        k.check_cancelled(OP)?;
        let (rev_c, _) = orient_trimmed_curve(k, seg.c_bot.clone(), seg.ivl_bot, true)?;
        cw_hole_curves.push(Some(rev_c));
    }

    let mut top_ccw_curves: Vec<(Curve, Extent1d)> = Vec::new();
    for seg in &segments {
        k.check_cancelled(OP)?;
        top_ccw_curves.push(translate_curve(
            k,
            &seg.c_bot,
            seg.ivl_bot,
            n_out * h,
            false,
        )?);
    }

    // 1. Bottom annular face (`z = 0`, normal `+n_out` into `P_ext`).
    let bot_dom = Extent2d::from_bounds(u_lo - 1.0, v_lo - 1.0, u_hi + 1.0, v_hi + 1.0);
    let bot_plane = Surface::from(Plane::new(p_ref, ox, oy, Vec2::new(1.0, 1.0), &bot_dom));
    let mut bot_curves = vec![
        Some(Curve::from(Line::from_points(c0, c1, 3))),
        Some(Curve::from(Line::from_points(c1, c2, 3))),
        Some(Curve::from(Line::from_points(c2, c3, 3))),
        Some(Curve::from(Line::from_points(c3, c0, 3))),
    ];
    bot_curves.extend(cw_hole_curves);
    let bot_orients = vec![OrientType::Same; bot_curves.len()];
    let bot_group = build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
        emit_face_curves_with_build_orient(
            k,
            brep,
            region,
            sheet.id,
            &bot_plane,
            &bot_dom,
            vec![4, segments.len()],
            bot_curves,
            bot_orients,
            OrientType::Same,
            false,
            true,
            "make_faces_with_curves produced no bottom annular face for overshoot extension prism",
            fenv,
            records,
        )?;
        Ok(())
    })?;
    groups.push(bot_group);

    // 2. Top annular face (`z = h`, normal `-n_out` into `P_ext`).
    let top_dom = Extent2d::from_bounds(u_lo - 1.0, -v_hi - 1.0, u_hi + 1.0, -v_lo + 1.0);
    let top_plane = Surface::from(Plane::new(
        p_ref + n_out * h,
        ox,
        -oy,
        Vec2::new(1.0, 1.0),
        &top_dom,
    ));
    let mut top_curves = vec![
        Some(Curve::from(Line::from_points(t0, t3, 3))),
        Some(Curve::from(Line::from_points(t3, t2, 3))),
        Some(Curve::from(Line::from_points(t2, t1, 3))),
        Some(Curve::from(Line::from_points(t1, t0, 3))),
    ];
    for (c, _) in &top_ccw_curves {
        top_curves.push(Some(c.clone()));
    }
    let top_orients = vec![OrientType::Same; top_curves.len()];
    let top_group = build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
        emit_face_curves_with_build_orient(
            k,
            brep,
            region,
            sheet.id,
            &top_plane,
            &top_dom,
            vec![4, top_ccw_curves.len()],
            top_curves,
            top_orients,
            OrientType::Same,
            false,
            true,
            "make_faces_with_curves produced no top annular face for overshoot extension prism",
            fenv,
            records,
        )?;
        Ok(())
    })?;
    groups.push(top_group);

    // 3. Outer vertical box walls (normals pointing inward into `P_ext`).
    for (ci, cj, ti, tj) in [
        (c0, c1, t0, t1),
        (c1, c2, t1, t2),
        (c2, c3, t2, t3),
        (c3, c0, t3, t0),
    ] {
        k.check_cancelled(OP)?;
        let edge_len = ci.distance(cj);
        let x_ax = (ci - cj).unitize()?;
        let w_dom = Extent2d::from_bounds(-1.0, -1.0, edge_len + 1.0, h + 1.0);
        let w_plane = Surface::from(Plane::new(cj, x_ax, n_out, Vec2::new(1.0, 1.0), &w_dom));
        let w_curves = vec![
            Some(Curve::from(Line::from_points(cj, ci, 3))),
            Some(Curve::from(Line::from_points(ci, ti, 3))),
            Some(Curve::from(Line::from_points(ti, tj, 3))),
            Some(Curve::from(Line::from_points(tj, cj, 3))),
        ];
        let w_group =
            build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                emit_face_curves_with_build_orient(
                    k,
                    brep,
                    region,
                    sheet.id,
                    &w_plane,
                    &w_dom,
                    vec![4],
                    w_curves,
                    vec![OrientType::Same; 4],
                    OrientType::Same,
                    false,
                    true,
                    "make_faces_with_curves produced no outer wall for overshoot extension prism",
                    fenv,
                    records,
                )?;
                Ok(())
            })?;
        groups.push(w_group);
    }

    // 4. Inner vertical walls along `O` (normals pointing outward from `O` into `P_ext`).
    if segments.len() == 1 {
        if let Some(seg) = segments.first() {
            if let SurfaceKind::Cone(cone) = seg.partner.surface.kind() {
                let mut pos = cone.rev().position;
                let origin = pos.origin();
                let z_axis = pos.z_axis().unitize()?;
                let r = cone.bot_radius();
                let p_axis = origin + z_axis * (p_ref - origin).dot(z_axis);
                if z_axis.dot(n_out) >= 0.0 {
                    pos.set_origin(p_axis);
                } else {
                    pos.set_origin(p_axis - z_axis * h);
                }
                let cyl_surf = Surface::from(Cone::create_canonical(
                    k,
                    &pos,
                    r,
                    r,
                    h,
                    cone.rev().swap_uv(),
                    cone.inside_out(),
                )?);
                let cyl_dom = cyl_surf.natural_uv_domain_with_nurb(k)?;
                let uv_mid = cyl_dom.evaluate(0.5, 0.5);
                let pt_mid = cyl_surf.evaluate_point(k, uv_mid)?;
                let cyl_n = cyl_surf
                    .evaluate_normal(k, uv_mid, Side::Right, Side::Right)?
                    .unitize()?;
                let rel_mid = pt_mid - origin;
                let radial_out = (rel_mid - z_axis * rel_mid.dot(z_axis)).unitize()?;
                let wall_out_rev = cyl_n.dot(radial_out) < 0.0;
                let cyl_group =
                    build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                        let fir = create_face_in_region_from_surface(
                            k,
                            brep,
                            Some(region),
                            Some(cyl_surf),
                            &cyl_dom,
                            fenv,
                        )?;
                        records.push(GroupFaceRecord {
                            sheet_id: seg.partner.id,
                            face_id: fir.face,
                            outward_reversed: wall_out_rev,
                            from_hole_loop: false,
                            is_full_closed_analytic: false,
                        });
                        Ok(())
                    })?;
                groups.push(cyl_group);
                return Ok(());
            }
        }
    }

    for (seg, (c_top, ivl_top)) in segments.into_iter().zip(top_ccw_curves) {
        k.check_cancelled(OP)?;
        let q0 = seg.p0 + n_out * h;
        let q1 = seg.p1 + n_out * h;
        let (c_top_rev, _) = orient_trimmed_curve(k, c_top.clone(), ivl_top, true)?;
        if seg.is_straight {
            let edge_len = seg.p0.distance(seg.p1);
            let x_ax = (seg.p1 - seg.p0).unitize()?;
            let w_dom = Extent2d::from_bounds(-1.0, -1.0, edge_len + 1.0, h + 1.0);
            let w_plane =
                Surface::from(Plane::new(seg.p0, x_ax, n_out, Vec2::new(1.0, 1.0), &w_dom));
            let w_curves = vec![
                Some(Curve::from(Line::from_points(seg.p0, seg.p1, 3))),
                Some(Curve::from(Line::from_points(seg.p1, q1, 3))),
                Some(Curve::from(Line::from_points(q1, q0, 3))),
                Some(Curve::from(Line::from_points(q0, seg.p0, 3))),
            ];
            let w_group = build_sigma_group_brep(
                k,
                raw.tolerance,
                |k, brep, region, fenv, records| {
                    emit_face_curves_with_build_orient(
                        k,
                        brep,
                        region,
                        seg.partner.id,
                        &w_plane,
                        &w_dom,
                        vec![4],
                        w_curves,
                        vec![OrientType::Same; 4],
                        OrientType::Same,
                        false,
                        false,
                        "make_faces_with_curves produced no inner planar wall for overshoot extension prism",
                        fenv,
                        records,
                    )?;
                    Ok(())
                },
            )?;
            groups.push(w_group);
        } else {
            let ruled = build_step_wall_surface(
                k,
                &seg.c_bot,
                seg.ivl_bot,
                &c_top,
                ivl_top,
                raw.tolerance,
            )?
            .surface;
            let r_dom = ruled.natural_uv_domain_with_nurb(k)?;
            let r_mid = r_dom.mid();
            let pt_mid = ruled.evaluate_point(k, r_mid)?;
            let r_nat =
                surface_natural_normal_at(k, &ruled, pt_mid, Some(r_mid), raw.tolerance.max(1e-7))?;
            let t_mid = seg.c_bot.evaluate_point(k, seg.ivl_bot.evaluate(0.55))?
                - seg.c_bot.evaluate_point(k, seg.ivl_bot.evaluate(0.45))?;
            let desired_n = t_mid.cross(n_out);
            let wall_out_rev = r_nat.dot(desired_n) < 0.0;
            let build_orient = if wall_out_rev {
                OrientType::Opposite
            } else {
                OrientType::Same
            };
            let w_curves = vec![
                Some(seg.c_bot),
                Some(Curve::from(Line::from_points(seg.p1, q1, 3))),
                Some(c_top_rev),
                Some(Curve::from(Line::from_points(q0, seg.p0, 3))),
            ];
            let w_group = build_sigma_group_brep(
                k,
                raw.tolerance,
                |k, brep, region, fenv, records| {
                    emit_face_curves_with_build_orient(
                        k,
                        brep,
                        region,
                        seg.partner.id,
                        &ruled,
                        &r_dom,
                        vec![4],
                        w_curves,
                        vec![OrientType::Same; 4],
                        build_orient,
                        wall_out_rev,
                        false,
                        "make_faces_with_curves produced no inner curved wall for overshoot extension prism",
                        fenv,
                        records,
                    )?;
                    Ok(())
                },
            )?;
            groups.push(w_group);
        }
    }

    Ok(())
}

fn emit_planar_sheet_groups(
    k: &mut Kernel,
    raw: &RawOffsetSurface,
    sheet: &TrimmedSheet,
    kept_loops: &[&MitreLoop],
    source_bbox: Option<&Extent3d>,
    groups: &mut Vec<SigmaBrepGroup>,
) -> Result<()> {
    let Some(first_lp) = kept_loops.first() else {
        return Ok(());
    };
    let Some(first_oe) = first_lp.edges.first() else {
        return Ok(());
    };
    let Some(first_edge) = raw.edges.get(first_oe.edge.0) else {
        return Err(failed(OffsetFailure::Defect {
            why: "sheet loop references out-of-range mitre edge",
        }));
    };
    let p_ref = first_edge.curve_3d.evaluate_point(
        k,
        match first_oe.direction {
            EdgeDirection::Forward => first_edge.interval.min(),
            EdgeDirection::Reversed => first_edge.interval.max(),
        },
    )?;
    let n_nat = surface_natural_normal_at(k, &sheet.surface, p_ref, None, raw.tolerance.max(1e-7))?;
    let ref_vec = if n_nat.dot(Vec3::X).abs() < 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let py = n_nat.cross(ref_vec).unitize()?;
    let px = py.cross(n_nat).unitize()?;
    let project_to_plane = |p: Point3| -> (Point2, Point3) {
        let d = p - p_ref;
        let u = d.dot(px);
        let v = d.dot(py);
        (Point2::new(u, v), p_ref + px * u + py * v)
    };
    let area_tol = raw.tolerance * raw.tolerance;
    let mut outer_count = 0usize;
    let mut outer_lp_group: Option<(&MitreLoop, usize)> = None;
    let mut has_hole_loop = false;

    for lp in kept_loops {
        k.check_cancelled(OP)?;
        let before_groups = groups.len();
        if lp.is_outer {
            outer_count += 1;
        } else {
            has_hole_loop = true;
        }
        let mut all_lines = true;
        for oe in &lp.edges {
            k.check_cancelled(OP)?;
            let is_straight = match raw.edges.get(oe.edge.0) {
                Some(e) => is_straight_mitre_edge(k, e, raw.tolerance)?,
                None => false,
            };
            if !is_straight {
                all_lines = false;
                break;
            }
        }
        if all_lines {
            let mut poly: Vec<(Point2, Point3)> = Vec::new();
            for oe in &lp.edges {
                let edge = raw.edges.get(oe.edge.0).ok_or_else(|| {
                    failed(OffsetFailure::Defect {
                        why: "sheet loop references out-of-range mitre edge",
                    })
                })?;
                let vid = match oe.direction {
                    EdgeDirection::Forward => edge.start,
                    EdgeDirection::Reversed => edge.end,
                };
                let p3 = if let Some(v) = raw.vertices.get(vid.0) {
                    v.point
                } else {
                    edge.curve_3d.evaluate_point(
                        k,
                        match oe.direction {
                            EdgeDirection::Forward => edge.interval.min(),
                            EdgeDirection::Reversed => edge.interval.max(),
                        },
                    )?
                };
                poly.push(project_to_plane(p3));
            }
            let cycles = split_self_intersecting_polygon_2d(k, poly, p_ref, px, py, raw.tolerance)?;
            for cyc in cycles {
                k.check_cancelled(OP)?;
                let pts_2d: Vec<Point2> = cyc.iter().map(|&(uv, _)| uv).collect();
                let area = signed_area_2d(&pts_2d);
                if area.abs() <= area_tol {
                    continue;
                }
                let face_outward_reversed = area < 0.0;
                let n = cyc.len();
                let mut curves_3d = Vec::new();
                let mut orientations = Vec::new();
                for i in 0..n {
                    let next = if i + 1 == n { 0 } else { i + 1 };
                    let (Some(&(_, p0)), Some(&(_, p1))) = (cyc.get(i), cyc.get(next)) else {
                        continue;
                    };
                    if p0.distance(p1) <= raw.tolerance {
                        continue;
                    }
                    curves_3d.push(Some(Curve::from(Line::from_points(p0, p1, 3))));
                    orientations.push(OrientType::Same);
                }
                if curves_3d.len() < 3 {
                    continue;
                }
                let edge_count = curves_3d.len();
                let group =
                    build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                        emit_face_curves_into_brep(
                            k,
                            brep,
                            region,
                            sheet.id,
                            &sheet.surface,
                            &sheet.uv_domain,
                            vec![edge_count],
                            curves_3d,
                            orientations,
                            face_outward_reversed,
                            !lp.is_outer,
                            "make_faces_with_curves produced no face for planar sheet loop",
                            fenv,
                            records,
                        )?;
                        Ok(())
                    })?;
                groups.push(group);
            }
        } else {
            if lp.edges.len() >= 2 && emit_curved_sheet_groups(k, raw, sheet, lp, false, groups)? {
                if lp.is_outer {
                    outer_lp_group = None;
                }
                continue;
            }
            let mut sample_pts: Vec<Point2> = Vec::new();
            for oe in &lp.edges {
                let edge = raw.edges.get(oe.edge.0).ok_or_else(|| {
                    failed(OffsetFailure::Defect {
                        why: "sheet loop references out-of-range mitre edge",
                    })
                })?;
                let reversed = oe.direction == EdgeDirection::Reversed;
                for s in 0..8 {
                    let frac = f64::from(s) / 8.0;
                    let u = if reversed {
                        edge.interval.evaluate(1.0 - frac)
                    } else {
                        edge.interval.evaluate(frac)
                    };
                    let p3 = edge.curve_3d.evaluate_point(k, u)?;
                    sample_pts.push(project_to_plane(p3).0);
                }
            }
            let area = signed_area_2d(&sample_pts);
            if area.abs() <= area_tol {
                continue;
            }
            let face_outward_reversed = if area.abs() > raw.tolerance * 10.0 {
                area < 0.0
            } else if lp.is_outer {
                sheet.outward_reversed
            } else {
                !sheet.outward_reversed
            };
            let group =
                build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                    let mut curves_3d = Vec::new();
                    let mut orientations = Vec::new();
                    collect_loop_curves(k, raw, lp, &mut curves_3d, &mut orientations)?;
                    emit_face_curves_into_brep(
                        k,
                        brep,
                        region,
                        sheet.id,
                        &sheet.surface,
                        &sheet.uv_domain,
                        vec![lp.edges.len()],
                        curves_3d,
                        orientations,
                        face_outward_reversed,
                        !lp.is_outer,
                        "make_faces_with_curves produced no face for curved planar sheet loop",
                        fenv,
                        records,
                    )?;
                    Ok(())
                })?;
            groups.push(group);
        }
        if lp.is_outer {
            if outer_count == 1
                && groups.len() == before_groups + 1
                && groups.get(before_groups).is_some_and(|g| g.1.len() == 1)
            {
                outer_lp_group = Some((lp, before_groups));
            } else {
                outer_lp_group = None;
            }
        }
    }

    if has_hole_loop {
        if let (Some((outer_lp, outer_group_idx)), Some(sbox)) = (outer_lp_group, source_bbox) {
            maybe_emit_overshoot_extension_prism(
                k,
                raw,
                sheet,
                kept_loops,
                outer_lp,
                outer_group_idx,
                p_ref,
                n_nat,
                sbox,
                groups,
            )?;
        }
    }
    Ok(())
}

/// Builds one standalone single-face (or `C0`-split) `Brep` per logical sheet/decomposed-loop
/// face so `build_arrangement` can merge each face of `Σ` sequentially without overlapping
/// coplanar `Other` faces triggering `TopologyIntersector::relate` `RelateConflict`.
fn raw_offset_surface_to_face_breps(
    k: &mut Kernel,
    raw: &RawOffsetSurface,
    source_bbox: Option<&Extent3d>,
) -> Result<Vec<SigmaBrepGroup>> {
    k.check_cancelled(OP)?;
    let detection = if source_bbox.is_some() {
        detect_breakout_cylinders(k, raw)?
    } else {
        BreakoutDetection {
            dropped_loops: BTreeSet::new(),
            breakout_cyls: BTreeMap::new(),
        }
    };

    let mut groups: Vec<SigmaBrepGroup> = Vec::new();
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        if let (Some(&(z_full, z_break_avg)), Some(sbox)) =
            (detection.breakout_cyls.get(&sheet.id), source_bbox)
        {
            emit_breakout_cylinder_groups(k, raw, sheet, z_full, z_break_avg, sbox, &mut groups)?;
            continue;
        }

        let kept_loops: Vec<&MitreLoop> = sheet
            .loops
            .iter()
            .enumerate()
            .filter(|&(lp_idx, lp)| {
                !detection.dropped_loops.contains(&(sheet.id, lp_idx)) && !lp.edges.is_empty()
            })
            .map(|(_, lp)| lp)
            .collect();

        let is_planar_sheet = !is_seam_only_analytic(raw, sheet)
            && sheet
                .surface
                .is_planar(k, raw.tolerance.max(1e-7))?
                .is_planar;
        if is_planar_sheet {
            emit_planar_sheet_groups(k, raw, sheet, &kept_loops, source_bbox, &mut groups)?;
        } else {
            let split_emitted = if !is_seam_only_analytic(raw, sheet) && kept_loops.len() == 1 {
                if let Some(lp) = kept_loops.first().filter(|lp| lp.edges.len() >= 2) {
                    emit_curved_sheet_groups(k, raw, sheet, lp, true, &mut groups)?
                } else {
                    false
                }
            } else {
                false
            };
            if !split_emitted {
                let group =
                    build_sigma_group_brep(k, raw.tolerance, |k, brep, region, fenv, records| {
                        emit_sheet_into_brep(
                            k,
                            brep,
                            region,
                            raw,
                            sheet,
                            &detection.dropped_loops,
                            fenv,
                            records,
                        )
                    })?;
                groups.push(group);
            }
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
    from_hole_loop: bool,
    is_full_closed_analytic: bool,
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
    if uv_hint.is_none() {
        if let SurfaceKind::Sphere(sph) = surf.kind() {
            let sign = (if sph.base().swap_uv() { -1.0 } else { 1.0 })
                * (if sph.inside_out() { -1.0 } else { 1.0 });
            if let Ok(radial) = (pt - sph.base().position.origin()).unitize() {
                return Ok(radial * sign);
            }
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoincidenceHit {
    Match(i8),
    BoundaryHit,
    NoMatch,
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
) -> Result<CoincidenceHit> {
    if p_box.are_disjoint(&meta.bbox, coin_tol * 2.0)
        || Extent3d::from_point(x_p).are_disjoint(&meta.bbox, coin_tol * 2.0)
    {
        return Ok(CoincidenceHit::NoMatch);
    }
    let union_box = p_box.union(&meta.bbox);
    let same_analytic = p_surf.same_analytic_surface(&meta.surface, coin_tol, &union_box);
    if same_analytic == Some(false) {
        return Ok(CoincidenceHit::NoMatch);
    }
    if meta.is_full_closed_analytic && same_analytic == Some(true) {
        let n_ref_nat = if let SurfaceKind::Sphere(sph) = meta.surface.kind() {
            let sign = (if sph.base().swap_uv() { -1.0 } else { 1.0 })
                * (if sph.inside_out() { -1.0 } else { 1.0 });
            match (x_p - sph.base().position.origin()).unitize() {
                Ok(radial) => radial * sign,
                Err(_) => surface_natural_normal_at(k, &meta.surface, x_p, None, coin_tol)?,
            }
        } else {
            surface_natural_normal_at(k, &meta.surface, x_p, None, coin_tol)?
        };
        if n_ref_nat.dot(n_p).abs() < cos_angle_tol {
            return Ok(CoincidenceHit::NoMatch);
        }
        let n_ref_out = if meta.outward_reversed {
            -n_ref_nat
        } else {
            n_ref_nat
        };
        let sign: i8 = if n_ref_out.dot(n_p) >= 0.0 { 1 } else { -1 };
        return Ok(CoincidenceHit::Match(sign));
    }
    if !matches!(
        meta.surface.kind(),
        SurfaceKind::Sphere(_) | SurfaceKind::Cone(_) | SurfaceKind::Torus(_)
    ) {
        let planar = meta.surface.is_planar(k, coin_tol)?;
        if planar.is_planar {
            if let Ok(pl_n) = planar.normal.unitize() {
                let plane_dist = pl_n.dot(x_p - planar.point).abs();
                if plane_dist > coin_tol + planar.deviation || pl_n.dot(n_p).abs() < cos_angle_tol {
                    return Ok(CoincidenceHit::NoMatch);
                }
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
            return Ok(CoincidenceHit::NoMatch);
        }
        Err(e) => return Err(e),
    }) else {
        return Ok(CoincidenceHit::NoMatch);
    };
    match pc.point_class() {
        PointClassType::Face => {}
        PointClassType::Edge => {
            let is_seam = if let Some(EntityRef::Edge(hit_edge)) = pc.edge_object() {
                let eus = edge::edgeuses(ref_brep, hit_edge, None, None)?;
                let mut face_uses = 0usize;
                for eu in eus {
                    if eu1::face(ref_brep, eu)? == Some(meta.ref_face) {
                        face_uses += 1;
                    }
                }
                face_uses >= 2
            } else {
                false
            };
            if !is_seam {
                return Ok(CoincidenceHit::BoundaryHit);
            }
        }
        PointClassType::Vertex => return Ok(CoincidenceHit::BoundaryHit),
        _ => return Ok(CoincidenceHit::NoMatch),
    }
    if meta.surface.evaluate_point(k, uv_ref)?.distance(x_p) > coin_tol {
        return Ok(CoincidenceHit::NoMatch);
    }
    let n_ref_nat = surface_natural_normal_at(k, &meta.surface, x_p, Some(uv_ref), coin_tol)?;
    if n_ref_nat.dot(n_p).abs() < cos_angle_tol {
        return Ok(CoincidenceHit::NoMatch);
    }
    let n_ref_out = if meta.outward_reversed {
        -n_ref_nat
    } else {
        n_ref_nat
    };
    Ok(CoincidenceHit::Match(if n_ref_out.dot(n_p) >= 0.0 {
        1
    } else {
        -1
    }))
}

/// The frame the merges of [`build_arrangement`] run in (#33598).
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

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn classify_piece_at_point(
    k: &Kernel,
    raw: &RawOffsetSurface,
    p_surf: &Surface,
    x_p: Point3,
    n_p: Vec3,
    p_box: &Extent3d,
    b_ref: &mut Option<Brep>,
    b_metas: &[RefFaceMeta],
    sigma_ref_groups: &mut [(Brep, Vec<RefFaceMeta>)],
    coin_tol: f64,
    cos_angle_tol: f64,
) -> Result<(
    Vec<(FaceId, i8)>,
    i32,
    Vec<(SheetId, i8)>,
    i32,
    BTreeSet<SheetId>,
    Vec<(SheetId, i8)>,
    usize,
)> {
    let mut sources_b: Vec<(FaceId, i8)> = Vec::new();
    let mut mult_b: i32 = 0;
    let mut boundary_hits: usize = 0;

    if let Some(ref mut br) = b_ref {
        for meta in b_metas {
            k.check_cancelled(OP)?;
            let Some(orig_f) = meta.orig_face else {
                continue;
            };
            match check_ref_face_coincidence(
                k,
                p_surf,
                x_p,
                n_p,
                p_box,
                br,
                meta,
                coin_tol,
                cos_angle_tol,
            )? {
                CoincidenceHit::Match(sign) => {
                    sources_b.push((orig_f, sign));
                    mult_b += i32::from(sign);
                }
                CoincidenceHit::BoundaryHit => {
                    boundary_hits += 1;
                }
                CoincidenceHit::NoMatch => {}
            }
        }
    }

    let mut sources_sigma: Vec<(SheetId, i8)> = Vec::new();
    let mut mult_sigma: i32 = 0;
    let mut hole_sigma_sheets: BTreeSet<SheetId> = BTreeSet::new();
    let mut sigma_winding: Vec<(SheetId, i8)> = Vec::new();
    for (ref_brep, metas) in sigma_ref_groups.iter_mut() {
        for meta in metas {
            k.check_cancelled(OP)?;
            let Some(sid) = meta.sheet_id else {
                continue;
            };
            match check_ref_face_coincidence(
                k,
                p_surf,
                x_p,
                n_p,
                p_box,
                ref_brep,
                meta,
                coin_tol,
                cos_angle_tol,
            )? {
                CoincidenceHit::Match(sign) => {
                    sources_sigma.push((sid, sign));
                    mult_sigma += i32::from(sign);
                    if meta.from_hole_loop {
                        hole_sigma_sheets.insert(sid);
                    }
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
                CoincidenceHit::BoundaryHit => {
                    boundary_hits += 1;
                }
                CoincidenceHit::NoMatch => {}
            }
        }
    }

    Ok((
        sources_b,
        mult_b,
        sources_sigma,
        mult_sigma,
        hole_sigma_sheets,
        sigma_winding,
        boundary_hits,
    ))
}

fn perturbed_interior_points(
    k: &Kernel,
    complex: &mut Brep,
    pf: FaceId,
    p_surf: &Surface,
    x_p: Point3,
    p_box: &Extent3d,
    coin_tol: f64,
) -> Result<Vec<(Point3, Point2)>> {
    let dom = p_surf.natural_uv_domain_with_nurb(k)?;
    let sols = p_surf.global_point_solve::<NoObject>(
        k,
        None,
        &dom,
        SolverOperation::Minimize,
        x_p,
        coin_tol.max(1e-6),
        None,
        SolutionRequested::Single,
    )?;
    let Some(sol) = sols.as_slice().first() else {
        return Ok(Vec::new());
    };
    let uv0 = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
    let derivs = p_surf.evaluate(k, uv0, 1, 1, EvaluateFlags::default())?;
    let su = derivs
        .get(1)
        .and_then(|row| row.first())
        .copied()
        .unwrap_or(Vec3::X);
    let sv = derivs
        .first()
        .and_then(|row| row.get(1))
        .copied()
        .unwrap_or(Vec3::Y);
    let diag = p_box.size().length().max(coin_tol * 100.0);
    #[allow(clippy::manual_clamp)] // `f64::clamp` is banned as a panic site
    let step_3d = (diag * 0.02).max(coin_tol * 20.0).min(diag * 0.15);
    let u_len = dom.u_interval().length().abs().max(1.0);
    let v_len = dom.v_interval().length().abs().max(1.0);
    let du = (step_3d / su.length().max(1e-9)).min(u_len * 0.05);
    let dv = (step_3d / sv.length().max(1e-9)).min(v_len * 0.05);

    let offsets = [
        (du, 0.0),
        (-du, 0.0),
        (0.0, dv),
        (0.0, -dv),
        (du, dv),
        (-du, dv),
    ];
    let mut out = Vec::new();
    let mut pc = PointClassification::<EntityRef>::new(coin_tol);
    for (ou, ov) in offsets {
        k.check_cancelled(OP)?;
        #[allow(clippy::manual_clamp)]
        let u = (uv0.x + ou).max(dom.u_min()).min(dom.u_max());
        #[allow(clippy::manual_clamp)]
        let v = (uv0.y + ov).max(dom.v_min()).min(dom.v_max());
        let uv_cand = Point2::new(u, v);
        let x_cand = p_surf.evaluate_point(k, uv_cand)?;
        if x_cand.distance(x_p) <= coin_tol * 2.0 {
            continue;
        }
        if let Ok(Some(uv_check)) = qf1::point_3d_classify_at(
            k,
            complex,
            pf,
            x_cand,
            coin_tol,
            false,
            &mut pc,
            qf1::Point3dClassifyOptions::default(),
        ) {
            if pc.point_class() == PointClassType::Face
                && p_surf.evaluate_point(k, uv_check)?.distance(x_cand) <= coin_tol
            {
                out.push((x_cand, uv_cand));
            }
        }
    }
    Ok(out)
}

fn collect_sigma_ref_metas(
    k: &Kernel,
    ref_brep: &Brep,
    sigma_copy_map: &CopyBrepMap<EntityRef>,
    face_records: &[GroupFaceRecord],
) -> Result<Vec<RefFaceMeta>> {
    let by_orig_face: BTreeMap<FaceId, (SheetId, bool, bool, bool)> = face_records
        .iter()
        .map(|r| {
            (
                r.face_id,
                (
                    r.sheet_id,
                    r.outward_reversed,
                    r.from_hole_loop,
                    r.is_full_closed_analytic,
                ),
            )
        })
        .collect();
    let mut metas: Vec<RefFaceMeta> = Vec::new();
    for ref_face in bp1::faces(ref_brep, None)? {
        k.check_cancelled(OP)?;
        let Some(EntityRef::Face(orig_sigma_face)) =
            sigma_copy_map.get_at(Some(EntityRef::Face(ref_face)))?
        else {
            continue;
        };
        let Some(&(sheet_id, outward_reversed, from_hole_loop, is_full_closed_analytic)) =
            by_orig_face.get(&orig_sigma_face)
        else {
            continue;
        };
        let surface = ref_brep.face(ref_face)?.surface.clone().ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "sigma reference face missing surface",
            })
        })?;
        let bbox = face_bounding_box(k, ref_brep, ref_face, true)?;
        metas.push(RefFaceMeta {
            orig_face: None,
            sheet_id: Some(sheet_id),
            ref_face,
            bbox,
            surface,
            outward_reversed,
            from_hole_loop,
            is_full_closed_analytic,
        });
    }
    Ok(metas)
}

fn face_internal_point(
    k: &Kernel,
    complex: &mut Brep,
    pf: FaceId,
    p_surf: &Surface,
    p_box: &Extent3d,
    coin_tol: f64,
) -> Result<Point3> {
    let mut pc_init = PointClassification::<EntityRef>::new(coin_tol * 10.0);
    let mut fallback_pt: Option<Point3> = None;
    let err = match face2::calculate_an_internal_point(k, complex, pf) {
        Ok(pt) => {
            if let Ok(Some(_)) = qf1::point_3d_classify_at(
                k,
                complex,
                pf,
                pt,
                coin_tol * 10.0,
                false,
                &mut pc_init,
                qf1::Point3dClassifyOptions::default(),
            ) {
                if pc_init.point_class() == PointClassType::Face {
                    return Ok(pt);
                }
            }
            fallback_pt = Some(pt);
            failed(OffsetFailure::FaceHasNoSurface { face: pf })
        }
        Err(e) => {
            if !matches!(
                e.failure().map(|f| &f.reason),
                Some(Reason::Topology(TopologyFailure::NoInteriorPoint))
            ) {
                return Err(e);
            }
            e
        }
    };

    let mut candidates: Vec<Point3> = Vec::new();
    if let SurfaceKind::Plane(pl) = p_surf.kind() {
        let (pl_pt, pl_n_raw, _) = pl.is_planar();
        let Ok(pl_n) = pl_n_raw.unitize() else {
            return Err(err);
        };
        let project_to_plane = |q: Point3| q - pl_n * pl_n.dot(q - pl_pt);

        let box_mid = project_to_plane(p_box.mid());
        candidates.push(box_mid);
        let mut sum = Vec3::ZERO;
        let mut count = 0u32;
        let mut edge_mids: Vec<Point3> = Vec::new();

        for e in face_edges(complex, pf)? {
            k.check_cancelled(OP)?;
            let Some(crv) = edge::curve(complex, e)? else {
                continue;
            };
            let ivl = edge::interval(complex, e)?;
            for frac in [0.0, 0.5, 1.0] {
                let p = project_to_plane(crv.evaluate_point(k, ivl.evaluate(frac))?);
                sum += Vec3::new(p.x, p.y, p.z);
                count += 1;
                if (frac - 0.5).abs() <= 1e-6 {
                    edge_mids.push(p);
                }
            }
        }
        if count > 0 {
            let inv = 1.0 / f64::from(count);
            let centroid = Point3::new(sum.x * inv, sum.y * inv, sum.z * inv);
            candidates.push(project_to_plane(centroid));
        }
        let pair_limit = edge_mids.len().min(12);
        for i in 0..pair_limit {
            for j in (i + 1)..pair_limit {
                if let (Some(&ma), Some(&mb)) = (edge_mids.get(i), edge_mids.get(j)) {
                    candidates.push(Point3::new(
                        0.5 * (ma.x + mb.x),
                        0.5 * (ma.y + mb.y),
                        0.5 * (ma.z + mb.z),
                    ));
                }
            }
        }
        for mid in edge_mids {
            candidates.push(Point3::new(
                0.5 * (box_mid.x + mid.x),
                0.5 * (box_mid.y + mid.y),
                0.5 * (box_mid.z + mid.z),
            ));
        }
        let bmin = p_box.min();
        let bmax = p_box.max();
        let grid_fracs = [0.2, 0.35, 0.5, 0.65, 0.8];
        for fx in grid_fracs {
            for fy in grid_fracs {
                let g = Point3::new(
                    bmin.x + fx * (bmax.x - bmin.x),
                    bmin.y + fy * (bmax.y - bmin.y),
                    0.5 * (bmin.z + bmax.z),
                );
                candidates.push(project_to_plane(g));
            }
        }
    } else {
        let dom = p_surf.natural_uv_domain_with_nurb(k)?;
        let u_ivl = dom.u_interval();
        let v_ivl = dom.v_interval();
        let u_span = u_ivl.length();
        let v_span = v_ivl.length();
        let u_periodic = u_span >= 2.0 * PI - 1e-2;
        let v_periodic = v_span >= 2.0 * PI - 1e-2;
        let solve_tol = coin_tol.max(EFF_ZERO);

        let mut uv_samples: Vec<Point2> = Vec::new();
        let mut edge_mid_uvs: Vec<Point2> = Vec::new();
        for e in face_edges(complex, pf)? {
            k.check_cancelled(OP)?;
            let Some(crv) = edge::curve(complex, e)? else {
                continue;
            };
            let ivl = edge::interval(complex, e)?;
            for frac in [0.0, 0.25, 0.5, 0.75, 1.0] {
                k.check_cancelled(OP)?;
                let pt = crv.evaluate_point(k, ivl.evaluate(frac))?;
                let sols = p_surf.global_point_solve::<NoObject>(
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
                    continue;
                };
                let mut u = sol.start.param(0)?;
                let mut v = sol.start.param(1)?;
                if let Some(ref_uv) = uv_samples.first().copied() {
                    if u_periodic && u_span > EFF_ZERO {
                        while u - ref_uv.x > 0.5 * u_span {
                            u -= u_span;
                        }
                        while ref_uv.x - u > 0.5 * u_span {
                            u += u_span;
                        }
                    }
                    if v_periodic && v_span > EFF_ZERO {
                        while v - ref_uv.y > 0.5 * v_span {
                            v -= v_span;
                        }
                        while ref_uv.y - v > 0.5 * v_span {
                            v += v_span;
                        }
                    }
                }
                let uv = Point2::new(u, v);
                uv_samples.push(uv);
                if (frac - 0.5).abs() <= 1e-6 {
                    edge_mid_uvs.push(uv);
                }
            }
        }

        if !uv_samples.is_empty() {
            let mut sum_u = 0.0;
            let mut sum_v = 0.0;
            let mut u_min = f64::INFINITY;
            let mut u_max = f64::NEG_INFINITY;
            let mut v_min = f64::INFINITY;
            let mut v_max = f64::NEG_INFINITY;
            let mut count = 0u32;
            for &uv in &uv_samples {
                sum_u += uv.x;
                sum_v += uv.y;
                u_min = u_min.min(uv.x);
                u_max = u_max.max(uv.x);
                v_min = v_min.min(uv.y);
                v_max = v_max.max(uv.y);
                count += 1;
            }
            let inv = 1.0 / f64::from(count);
            let centroid_uv = Point2::new(sum_u * inv, sum_v * inv);
            let uv_box_mid = Point2::new(0.5 * (u_min + u_max), 0.5 * (v_min + v_max));

            let mut uv_candidates: Vec<Point2> = vec![centroid_uv, uv_box_mid];
            let pair_limit = edge_mid_uvs.len().min(12);
            for i in 0..pair_limit {
                for j in (i + 1)..pair_limit {
                    if let (Some(&ua), Some(&ub)) = (edge_mid_uvs.get(i), edge_mid_uvs.get(j)) {
                        uv_candidates.push(Point2::new(0.5 * (ua.x + ub.x), 0.5 * (ua.y + ub.y)));
                    }
                }
            }
            for &m in &edge_mid_uvs {
                uv_candidates.push(Point2::new(
                    0.5 * (centroid_uv.x + m.x),
                    0.5 * (centroid_uv.y + m.y),
                ));
                uv_candidates.push(Point2::new(
                    0.5 * (uv_box_mid.x + m.x),
                    0.5 * (uv_box_mid.y + m.y),
                ));
            }
            if u_max > u_min && v_max > v_min {
                let grid_fracs = [0.2, 0.35, 0.5, 0.65, 0.8];
                for fu in grid_fracs {
                    for fv in grid_fracs {
                        uv_candidates.push(Point2::new(
                            u_min + fu * (u_max - u_min),
                            v_min + fv * (v_max - v_min),
                        ));
                    }
                }
            }

            for raw_uv in uv_candidates {
                k.check_cancelled(OP)?;
                let mut u = raw_uv.x;
                let mut v = raw_uv.y;
                if u_periodic && u_span > EFF_ZERO {
                    while u < u_ivl.min() {
                        u += u_span;
                    }
                    while u > u_ivl.max() {
                        u -= u_span;
                    }
                }
                if v_periodic && v_span > EFF_ZERO {
                    while v < v_ivl.min() {
                        v += v_span;
                    }
                    while v > v_ivl.max() {
                        v -= v_span;
                    }
                }
                #[allow(clippy::manual_clamp)]
                let u_clamped = u.min(u_ivl.max()).max(u_ivl.min());
                #[allow(clippy::manual_clamp)]
                let v_clamped = v.min(v_ivl.max()).max(v_ivl.min());
                candidates.push(p_surf.evaluate_point(k, Point2::new(u_clamped, v_clamped))?);
            }
        }

        let box_sols = p_surf.global_point_solve::<NoObject>(
            k,
            None,
            &dom,
            SolverOperation::Minimize,
            p_box.mid(),
            solve_tol,
            None,
            SolutionRequested::Single,
        )?;
        if let Some(sol) = box_sols.as_slice().first() {
            let u = sol.start.param(0)?;
            let v = sol.start.param(1)?;
            candidates.push(p_surf.evaluate_point(k, Point2::new(u, v))?);
        }
    }

    #[allow(clippy::manual_clamp)]
    let tight_tol = (coin_tol * 0.05).min(1e-7).max(1e-9);
    for tol in [coin_tol, tight_tol] {
        let mut pc = PointClassification::<EntityRef>::new(tol);
        for &cand in &candidates {
            k.check_cancelled(OP)?;
            if let Ok(Some(_)) = qf1::point_3d_classify_at(
                k,
                complex,
                pf,
                cand,
                tol,
                false,
                &mut pc,
                qf1::Point3dClassifyOptions::default(),
            ) {
                if pc.point_class() == PointClassType::Face {
                    return Ok(cand);
                }
            }
        }
    }
    if let Some(pt) = fallback_pt {
        return Ok(pt);
    }
    Err(err)
}

fn sigma_sheets_non_self_intersecting(
    k: &Kernel,
    raw: &RawOffsetSurface,
    sigma_brep: &mut Brep,
    records: &[SigmaFaceRecord],
) -> Result<bool> {
    if raw.sheets.len() == 1
        && raw
            .sheets
            .first()
            .is_some_and(|s| is_seam_only_analytic(raw, s))
    {
        return Ok(true);
    }
    if raw.sheets.len() < 4 {
        return Ok(false);
    }
    let mut edge_sheets: BTreeMap<MitreEdgeId, Vec<SheetId>> = BTreeMap::new();
    let mut vert_sheets: BTreeMap<MitreVertexId, Vec<SheetId>> = BTreeMap::new();
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        if sheet.loops.len() != 1
            || matches!(
                sheet.role,
                SheetRole::OffsetFace {
                    class: SheetClass::Inverted,
                    ..
                }
            )
        {
            return Ok(false);
        }
        for lp in &sheet.loops {
            for oe in &lp.edges {
                edge_sheets.entry(oe.edge).or_default().push(sheet.id);
                if let Some(e) = raw.edges.get(oe.edge.0) {
                    vert_sheets.entry(e.start).or_default().push(sheet.id);
                    vert_sheets.entry(e.end).or_default().push(sheet.id);
                }
            }
        }
    }

    let mut adjacent_pairs: BTreeSet<(SheetId, SheetId)> = BTreeSet::new();
    let record_adj = |list: Vec<SheetId>, adj: &mut BTreeSet<(SheetId, SheetId)>| {
        for (i, &sa) in list.iter().enumerate() {
            for &sb in list.iter().skip(i + 1) {
                if sa != sb {
                    adj.insert(if sa < sb { (sa, sb) } else { (sb, sa) });
                }
            }
        }
    };
    for sids in edge_sheets.into_values() {
        record_adj(sids, &mut adjacent_pairs);
    }
    for sids in vert_sheets.into_values() {
        record_adj(sids, &mut adjacent_pairs);
    }

    let mut bboxes: BTreeMap<SheetId, Extent3d> = BTreeMap::new();
    let mut sheet_faces: BTreeMap<SheetId, Vec<FaceId>> = BTreeMap::new();
    for &(sid, fid, _) in records {
        k.check_cancelled(OP)?;
        let fbox = face_bounding_box(k, sigma_brep, fid, true)?;
        match bboxes.get_mut(&sid) {
            Some(existing) => *existing = existing.union(&fbox),
            None => {
                bboxes.insert(sid, fbox);
            }
        }
        sheet_faces.entry(sid).or_default().push(fid);
    }

    let tol_pad = raw.tolerance * 2.0;
    let sheet_boxes: Vec<(SheetId, Extent3d)> = bboxes.into_iter().collect();
    for (i, (sa, ba)) in sheet_boxes.iter().enumerate() {
        for (sb, bb) in sheet_boxes.iter().skip(i + 1) {
            let pair = if *sa < *sb { (*sa, *sb) } else { (*sb, *sa) };
            let is_adjacent = adjacent_pairs.contains(&pair);
            if !ba.are_disjoint(bb, tol_pad) {
                let faces_a = sheet_faces.get(sa).map_or(&[][..], Vec::as_slice);
                let faces_b = sheet_faces.get(sb).map_or(&[][..], Vec::as_slice);
                let mut actually_intersects = false;
                'pair_check: for &fa in faces_a {
                    let Some(surf_a) = sigma_brep.face(fa)?.surface.clone() else {
                        continue;
                    };
                    let dom_a = solidcore_kernel::topology::face::p2::uv_domain(sigma_brep, fa)?;
                    for &fb in faces_b {
                        k.check_cancelled(OP)?;
                        let Some(surf_b) = sigma_brep.face(fb)?.surface.clone() else {
                            continue;
                        };
                        let dom_b =
                            solidcore_kernel::topology::face::p2::uv_domain(sigma_brep, fb)?;
                        if is_adjacent {
                            if std::mem::discriminant(surf_a.kind())
                                != std::mem::discriminant(surf_b.kind())
                            {
                                continue;
                            }
                            for fu in [0.25, 0.5, 0.75] {
                                for fv in [0.25, 0.5, 0.75] {
                                    let uv = Point2::new(
                                        dom_a.u_interval().evaluate(fu),
                                        dom_a.v_interval().evaluate(fv),
                                    );
                                    let pt = surf_a.evaluate_point(k, uv)?;
                                    let mut pc_a =
                                        PointClassification::<EntityRef>::new(raw.tolerance);
                                    let in_a = matches!(
                                        qf1::point_3d_classify_at(
                                            k,
                                            sigma_brep,
                                            fa,
                                            pt,
                                            raw.tolerance,
                                            false,
                                            &mut pc_a,
                                            qf1::Point3dClassifyOptions::default(),
                                        ),
                                        Ok(Some(_))
                                            if matches!(pc_a.point_class(), PointClassType::Face)
                                    );
                                    if !in_a {
                                        continue;
                                    }
                                    let mut pc_b =
                                        PointClassification::<EntityRef>::new(raw.tolerance);
                                    if let Ok(Some(_)) = qf1::point_3d_classify_at(
                                        k,
                                        sigma_brep,
                                        fb,
                                        pt,
                                        raw.tolerance,
                                        false,
                                        &mut pc_b,
                                        qf1::Point3dClassifyOptions::default(),
                                    ) {
                                        if matches!(pc_b.point_class(), PointClassType::Face) {
                                            actually_intersects = true;
                                            break 'pair_check;
                                        }
                                    }
                                }
                            }
                            continue;
                        }
                        let ssi = surf_a.global_surface_intersect(
                            k,
                            &dom_a,
                            &surf_b,
                            &dom_b,
                            [true, true],
                            None,
                            None,
                        );
                        let Ok(ssi) = ssi else {
                            actually_intersects = true;
                            break 'pair_check;
                        };
                        if ssi.curves_3d.is_empty() {
                            continue;
                        }
                        for crv in &ssi.curves_3d {
                            let ivl = crv.natural_interval();
                            for frac in [0.1, 0.5, 0.9] {
                                let pt = crv.evaluate_point(k, ivl.evaluate(frac))?;
                                let mut pc_a = PointClassification::<EntityRef>::new(raw.tolerance);
                                let in_a = matches!(
                                    qf1::point_3d_classify_at(
                                        k,
                                        sigma_brep,
                                        fa,
                                        pt,
                                        raw.tolerance,
                                        false,
                                        &mut pc_a,
                                        qf1::Point3dClassifyOptions::default(),
                                    ),
                                    Ok(Some(_)) if matches!(pc_a.point_class(), PointClassType::Face)
                                );
                                if !in_a {
                                    continue;
                                }
                                let mut pc_b = PointClassification::<EntityRef>::new(raw.tolerance);
                                if let Ok(Some(_)) = qf1::point_3d_classify_at(
                                    k,
                                    sigma_brep,
                                    fb,
                                    pt,
                                    raw.tolerance,
                                    false,
                                    &mut pc_b,
                                    qf1::Point3dClassifyOptions::default(),
                                ) {
                                    if matches!(pc_b.point_class(), PointClassType::Face) {
                                        actually_intersects = true;
                                        break 'pair_check;
                                    }
                                }
                            }
                        }
                    }
                }
                if actually_intersects {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn finalize_arrangement_from_complex(
    k: &mut Kernel,
    mut complex: Brep,
    raw: &RawOffsetSurface,
    b_ref: &mut Option<Brep>,
    b_metas: &[RefFaceMeta],
    sigma_ref_groups: &mut [(Brep, Vec<RefFaceMeta>)],
    options: ArrangementOptions,
) -> Result<Arrangement> {
    complex.refresh_cached_topology();

    if bp1::regions(&complex, None)?.len() > 1 {
        let prev_edit = complex.editing_enabled();
        complex.set_editing_enabled(false);
        let inf_status = stitch::find_and_set_infinite_region(
            k,
            &mut complex,
            None,
            bp1::SetRegionVoidType::InfiniteRegionSwap,
            None,
        );
        complex.set_editing_enabled(prev_edit);
        match inf_status {
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(()) | Err(_) => {}
        }
    }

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
    let min_nonzero_disp = raw
        .sheets
        .iter()
        .filter_map(|s| match s.role {
            SheetRole::OffsetFace { displacement, .. } if displacement.abs() > 0.0 => {
                Some(displacement.abs())
            }
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    let coin_tol = if min_nonzero_disp.is_finite() {
        (tol * 2.0).min(min_nonzero_disp * 0.4).max(1e-7)
    } else {
        (tol * 2.0).max(1e-6)
    };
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
        let mut p_box = face_bounding_box(k, &complex, pf, true)?;
        let x_p = face_internal_point(k, &mut complex, pf, &p_surf, &p_box, coin_tol)?;
        let n_p = surface_natural_normal_at(k, &p_surf, x_p, None, coin_tol)?;
        p_box.expand_absolute(coin_tol * 4.0);

        let (
            mut sources_b,
            mut mult_b,
            mut sources_sigma,
            mut mult_sigma,
            mut hole_sigma_sheets,
            mut sigma_winding,
            mut boundary_hits,
        ) = classify_piece_at_point(
            k,
            raw,
            &p_surf,
            x_p,
            n_p,
            &p_box,
            b_ref,
            b_metas,
            sigma_ref_groups,
            coin_tol,
            cos_angle_tol,
        )?;

        if (sources_b.is_empty() && sources_sigma.is_empty()) || boundary_hits > 0 {
            for (x_alt, uv_alt) in
                perturbed_interior_points(k, &mut complex, pf, &p_surf, x_p, &p_box, coin_tol)?
            {
                let n_alt = surface_natural_normal_at(k, &p_surf, x_alt, Some(uv_alt), coin_tol)?;
                let (alt_sb, alt_mb, alt_ss, alt_ms, alt_holes, alt_sw, alt_bh) =
                    classify_piece_at_point(
                        k,
                        raw,
                        &p_surf,
                        x_alt,
                        n_alt,
                        &p_box,
                        b_ref,
                        b_metas,
                        sigma_ref_groups,
                        coin_tol,
                        cos_angle_tol,
                    )?;
                let alt_non_empty = !alt_sb.is_empty() || !alt_ss.is_empty();
                let cur_empty = sources_b.is_empty() && sources_sigma.is_empty();
                if alt_non_empty && (alt_bh == 0 || cur_empty || alt_bh < boundary_hits) {
                    sources_b = alt_sb;
                    mult_b = alt_mb;
                    sources_sigma = alt_ss;
                    mult_sigma = alt_ms;
                    hole_sigma_sheets = alt_holes;
                    sigma_winding = alt_sw;
                    boundary_hits = alt_bh;
                    if boundary_hits == 0 {
                        break;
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
            hole_sigma_sheets,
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

    let mut arr = Arrangement {
        complex,
        unbounded_cell,
        cells,
        pieces,
        tolerance: tol,
    };
    if b_ref.is_none() && arr.cells.len() <= 1 {
        return Err(failed(OffsetFailure::Defect {
            why: "arrangement of closed offset surface produced no bounded cell",
        }));
    }
    if arr.verify_winding_consistency().is_err() {
        // Every face of `complex` is a subset of at least one face of `∂B ∪ Σ`. When winding
        // consistency fails and a cell-separating periodic analytic piece matched neither `∂B`
        // nor `Σ` (e.g. a periodic seam UV wrap on a turned-seam cylinder/sphere), attribute it
        // to the unique reference face sharing the exact same analytic surface at its interior
        // point, then re-verify winding consistency.
        let mut repaired = false;
        for piece in &mut arr.pieces {
            if !piece.sources_b.is_empty()
                || !piece.sources_sigma.is_empty()
                || piece.pos_cell == piece.neg_cell
            {
                continue;
            }
            let Some(p_surf) = arr.complex.face(piece.face)?.surface.clone() else {
                continue;
            };
            if !matches!(
                p_surf.kind(),
                SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_)
            ) {
                continue;
            }
            let mut p_box = face_bounding_box(k, &arr.complex, piece.face, true)?;
            let x_p =
                face_internal_point(k, &mut arr.complex, piece.face, &p_surf, &p_box, coin_tol)?;
            let n_p = surface_natural_normal_at(k, &p_surf, x_p, None, coin_tol)?;
            p_box.expand_absolute(coin_tol * 4.0);

            let mut b_hits: Vec<(FaceId, i8)> = Vec::new();
            for meta in b_metas {
                let Some(orig_f) = meta.orig_face else {
                    continue;
                };
                if p_box.are_disjoint(&meta.bbox, coin_tol * 2.0)
                    || Extent3d::from_point(x_p).are_disjoint(&meta.bbox, coin_tol * 2.0)
                {
                    continue;
                }
                let union_box = p_box.union(&meta.bbox);
                if p_surf.same_analytic_surface(&meta.surface, coin_tol, &union_box) == Some(true) {
                    if let Ok(n_ref_nat) =
                        surface_natural_normal_at(k, &meta.surface, x_p, None, coin_tol)
                    {
                        if n_ref_nat.dot(n_p).abs() >= cos_angle_tol {
                            let n_ref_out = if meta.outward_reversed {
                                -n_ref_nat
                            } else {
                                n_ref_nat
                            };
                            let sign: i8 = if n_ref_out.dot(n_p) >= 0.0 { 1 } else { -1 };
                            b_hits.push((orig_f, sign));
                        }
                    }
                }
            }
            let mut s_hits: Vec<(SheetId, i8, bool, bool)> = Vec::new();
            for (_, metas) in sigma_ref_groups.iter() {
                for meta in metas {
                    let Some(sid) = meta.sheet_id else {
                        continue;
                    };
                    if p_box.are_disjoint(&meta.bbox, coin_tol * 2.0)
                        || Extent3d::from_point(x_p).are_disjoint(&meta.bbox, coin_tol * 2.0)
                    {
                        continue;
                    }
                    let union_box = p_box.union(&meta.bbox);
                    if p_surf.same_analytic_surface(&meta.surface, coin_tol, &union_box)
                        == Some(true)
                    {
                        if let Ok(n_ref_nat) =
                            surface_natural_normal_at(k, &meta.surface, x_p, None, coin_tol)
                        {
                            if n_ref_nat.dot(n_p).abs() >= cos_angle_tol {
                                let n_ref_out = if meta.outward_reversed {
                                    -n_ref_nat
                                } else {
                                    n_ref_nat
                                };
                                let sign: i8 = if n_ref_out.dot(n_p) >= 0.0 { 1 } else { -1 };
                                s_hits.push((
                                    sid,
                                    sign,
                                    meta.from_hole_loop,
                                    meta.outward_reversed,
                                ));
                            }
                        }
                    }
                }
            }
            if b_hits.len() + s_hits.len() == 1 {
                if let Some(&(orig_f, sign)) = b_hits.first() {
                    piece.sources_b.push((orig_f, sign));
                    piece.mult_b += i32::from(sign);
                    repaired = true;
                } else if let Some(&(sid, sign, from_hole, meta_out_rev)) = s_hits.first() {
                    piece.sources_sigma.push((sid, sign));
                    piece.mult_sigma += i32::from(sign);
                    if from_hole {
                        piece.hole_sigma_sheets.insert(sid);
                    }
                    let own = raw
                        .sheets
                        .get(sid.0)
                        .is_none_or(|sheet| sheet.outward_reversed == meta_out_rev);
                    let step: i8 = if own { 1 } else { -1 };
                    piece.sigma_winding.push((sid, step));
                    repaired = true;
                }
            }
        }
        if !repaired {
            arr.verify_winding_consistency()?;
        }
    }
    arr.verify_winding_consistency()?;
    Ok(arr)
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

    let (mut dest, mut b_ref, b_metas, source_bbox) = if let Some(src) = source_brep {
        let mut dest = copy_brep(k, src, None, None, false, true)?;
        let tol_max = dest.tolerance().max(raw.tolerance);
        if dest.tolerance() < tol_max {
            bp2::set_tolerance(k, &mut dest, tol_max, true, true)?;
        }

        let mut copy_map: CopyBrepMap<EntityRef> = CopyBrepMap::new();
        let ref_brep = copy_brep(k, src, Some(&mut copy_map), None, false, true)?;
        let mut metas: Vec<RefFaceMeta> = Vec::new();
        let mut sbox: Option<Extent3d> = None;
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
            sbox = Some(match sbox {
                Some(prev) => prev.union(&bbox),
                None => bbox,
            });
            let outward_reversed = solid_face_outward_reversed(src, orig_face)?;
            metas.push(RefFaceMeta {
                orig_face: Some(orig_face),
                sheet_id: None,
                ref_face,
                bbox,
                surface,
                outward_reversed,
                from_hole_loop: false,
                is_full_closed_analytic: false,
            });
        }
        (dest, Some(ref_brep), metas, sbox)
    } else {
        let mut dest = bp3::new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        bp2::set_tolerance(k, &mut dest, raw.tolerance, true, true)?;
        dest.set_editing_enabled(true);
        (dest, None, Vec::new(), None)
    };

    // Stitched-Σ fast path when all non-adjacent offset sheets are bbox-disjoint and Σ stitches
    // cleanly into a manifold solid, preserving all ∂B × Σ intersections and verifying winding
    // consistency (falling back to sequential per-face merge on any non-cancellation failure).
    let single_seam_analytic = raw.sheets.len() == 1
        && raw
            .sheets
            .first()
            .is_some_and(|s| is_seam_only_analytic(raw, s));
    if (single_seam_analytic || raw.sheets.len() >= 4)
        && raw.sheets.iter().all(|s| {
            s.loops.len() == 1
                && !matches!(
                    s.role,
                    SheetRole::OffsetFace {
                        class: SheetClass::Inverted,
                        ..
                    }
                )
        })
    {
        match raw_offset_surface_to_brep(k, raw) {
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => {}
            Ok((mut sigma_brep, sigma_records)) => {
                if sigma_sheets_non_self_intersecting(k, raw, &mut sigma_brep, &sigma_records)? {
                    let mut sigma_copy_map: CopyBrepMap<EntityRef> = CopyBrepMap::new();
                    let ref_brep =
                        copy_brep(k, &sigma_brep, Some(&mut sigma_copy_map), None, false, true)?;
                    let sigma_group_records: Vec<GroupFaceRecord> = sigma_records
                        .iter()
                        .map(|&(sheet_id, face_id, outward_reversed)| GroupFaceRecord {
                            sheet_id,
                            face_id,
                            outward_reversed,
                            from_hole_loop: false,
                            is_full_closed_analytic: raw
                                .sheets
                                .get(sheet_id.0)
                                .is_some_and(|s| is_seam_only_analytic(raw, s)),
                        })
                        .collect();
                    let metas = collect_sigma_ref_metas(
                        k,
                        &ref_brep,
                        &sigma_copy_map,
                        &sigma_group_records,
                    )?;

                    sigma_brep.set_editing_enabled(false);
                    let stitch_ok =
                        match bp4::stitch_faces(k, &mut sigma_brep, raw.tolerance, None, false) {
                            Err(e) if e.is_cancelled() => return Err(e),
                            Ok(_) => true,
                            Err(_) => false,
                        };
                    if stitch_ok {
                        sigma_brep.refresh_cached_topology();
                        if brep_is_manifold_solid(&sigma_brep)? {
                            if source_brep.is_none() {
                                let mut fast_groups = vec![(ref_brep, metas)];
                                match finalize_arrangement_from_complex(
                                    k,
                                    sigma_brep,
                                    raw,
                                    &mut b_ref,
                                    &b_metas,
                                    &mut fast_groups,
                                    *options,
                                ) {
                                    Err(e) if e.is_cancelled() => return Err(e),
                                    Ok(arr) => return Ok(arr),
                                    Err(_) => {}
                                }
                            } else {
                                let dest_backup = copy_brep(k, &dest, None, None, false, true)?;
                                dest.set_editing_enabled(false);
                                match non_manifold_boolean(
                                    k,
                                    dest,
                                    sigma_brep,
                                    BooleanOperation::Merge,
                                ) {
                                    Err(e) if e.is_cancelled() => return Err(e),
                                    Ok(outcome) => {
                                        let mut fast_groups = vec![(ref_brep, metas)];
                                        match finalize_arrangement_from_complex(
                                            k,
                                            outcome.result,
                                            raw,
                                            &mut b_ref,
                                            &b_metas,
                                            &mut fast_groups,
                                            *options,
                                        ) {
                                            Err(e) if e.is_cancelled() => return Err(e),
                                            Ok(arr) => return Ok(arr),
                                            Err(_) => {
                                                dest = dest_backup;
                                            }
                                        }
                                    }
                                    Err(_) => {
                                        dest = dest_backup;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // All-pairs SSI with no skip list (design §1.3): merge each logical sheet/decomposed-loop
    // face sequentially while keeping untouched reference copies for multiplicity classification.
    let sigma_face_breps = raw_offset_surface_to_face_breps(k, raw, source_bbox.as_ref())?;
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
        let metas = collect_sigma_ref_metas(k, &ref_brep, &sigma_copy_map, &face_records)?;
        sigma_ref_groups.push((ref_brep, metas));

        if let Some(shift) = frame {
            translate_brep(k, &mut face_brep, shift, None)?;
        }
        dest.set_editing_enabled(true);
        let outcome = piecewise_merge(k, dest, face_brep, true)?;
        dest = outcome.result;
    }
    dest.set_editing_enabled(false);
    if let Some(shift) = frame {
        translate_brep(k, &mut dest, -shift, Some(&mut dest_move))?;
    }

    finalize_arrangement_from_complex(
        k,
        dest,
        raw,
        &mut b_ref,
        &b_metas,
        &mut sigma_ref_groups,
        *options,
    )
}
