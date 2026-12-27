//! Pure per-vertex mitre resolution for Stage S2: rank-1/rank-2 corners, simple (`k = 3`)
//! vertices, and `k >= 4` local vertex mitre graphs (both halfspace-arrangement splits and
//! rank-2 two-tangent-edge splits).
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2;
//! Part (c) of the S2 series following #28109 and #31247).
//!
//! | Rust                        | Upstream                                              |
//! |-----------------------------|-------------------------------------------------------|
//! | [`VertexSolution`]          | none (pure per-vertex mitre graph)                    |
//! | [`solve_vertex_mitre`]      | replaces `TrimExtendedEdge` vertex math + 2dcc97e     |
//! | [`intersect_curve_with_sheet`] | pure curve-sheet intersection with exact line-plane fast path |
//!
//! Deviations: not upstream.
//! - Reuses [`edges::plane_plane_line`], [`edges::solve_three_planes`], and
//!   [`edges::closest_param_on_curve`] (all delegating to `solidcore_kernel::geom::datum`
//!   and `Curve::global_point_solve`).
//! - Never falls back to arbitrary point projection, `orig_point`, or mean-of-triples on
//!   missing intersections or degenerate `k >= 4` arrangements; returns typed refusals
//!   ([`OffsetFailure::VertexNotGiven`], [`OffsetFailure::FacesApart`],
//!   [`OffsetFailure::NotCertified`], or [`OffsetFailure::Defect`]) cleanly.
//! - Every minted `k >= 4` [`LocalGraphEdge`] is proved on both incident sheets via
//!   [`crate::offset::curve_on_surfaces::curve_on_surfaces`] before returning.
//! - No executive state; no global state; no input-driven recursion; cancellation is polled
//!   in refinement and arrangement loops.

use solidcore_kernel::sort::CollectBTree as _;
use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::curve::curve::{Curve, CurveKind};
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{Failure, Result, SolidError, SM_ERR};
use solidcore_kernel::geom::datum;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::EFF_ZERO;
use solidcore_kernel::surface::surface::p2::SurfaceKind;
use solidcore_kernel::surface::surface::p4::NoObject;

use crate::offset::curve_on_surfaces::curve_on_surfaces;

use super::edges::{
    datum_tolerances, plane_plane_line, select_curve_for_endpoints, sharp_mitre_curves,
    solve_three_planes, trim_curve_between_points,
};
use super::sheets::{sheet_displacement_normal_at, sheet_plane, PreparedSheet};
use super::verify::surface_for_incidence_proof;
use super::{MitreOptions, SheetId};

const OP: &str = "offset::construction::mitres::vertices";
const MAX_ARRANGEMENT_TRIPLES: usize = 8_192;

fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

/// A local offset plane `(point_on_plane, outward_unit_normal, sheet_tol)` approximating a
/// sheet near a vertex (exact for planar sheets).
#[derive(Debug, Clone, Copy)]
struct LocalPlane {
    sheet: SheetId,
    point: Point3,
    normal: Vec3,
    sheet_tol: f64,
}

/// One resolved point in a vertex's local mitre graph.
#[derive(Debug, Clone)]
pub struct LocalCornerVertex {
    /// 3D coordinates of the offset vertex.
    pub point: Point3,
    /// Set of incident surviving sheets passing through this corner vertex.
    pub sheets: BTreeSet<SheetId>,
    /// Geometric tolerance `τ_v` carried by this vertex.
    pub tolerance: f64,
}

/// A newly minted edge connecting two vertices of a `k >= 4` vertex mitre graph between
/// two sheets that did not share an original edge at the vertex.
#[derive(Debug, Clone)]
pub struct LocalGraphEdge {
    /// First incident sheet (traverses `start_idx -> end_idx` forward).
    pub sheet_a: SheetId,
    /// Second incident sheet (traverses `end_idx -> start_idx` reversed).
    pub sheet_b: SheetId,
    /// Index into [`VertexSolution::vertices`] for the start endpoint.
    pub start_idx: usize,
    /// Index into [`VertexSolution::vertices`] for the end endpoint.
    pub end_idx: usize,
    /// Certified 3D curve of the connecting edge.
    pub curve_3d: Curve,
    /// Parameter interval of `curve_3d`.
    pub interval: Extent1d,
    /// Geometric tolerance `τ_e` proved for `curve_3d`.
    pub tolerance: f64,
}

/// Pure output of solving one original vertex's offset mitre.
#[derive(Debug, Clone)]
pub struct VertexSolution {
    /// One vertex for generic `k <= 3` or symmetric `k >= 4`; multiple vertices when a
    /// `k >= 4` vertex splits into a small graph.
    pub vertices: Vec<LocalCornerVertex>,
    /// Extra connecting edges minted when `vertices.len() > 1`.
    pub graph_edges: Vec<LocalGraphEdge>,
}

impl VertexSolution {
    /// Finds the index of the local corner vertex shared by `sheet_a` and `sheet_b`.
    ///
    /// Returns `None` if no vertex in `self.vertices` contains both sheets.
    #[must_use]
    pub fn vertex_for_pair(&self, sheet_a: SheetId, sheet_b: SheetId) -> Option<usize> {
        if self.vertices.len() == 1 {
            return self
                .vertices
                .first()
                .filter(|v| v.sheets.contains(&sheet_a) && v.sheets.contains(&sheet_b))
                .map(|_| 0);
        }
        self.vertices
            .iter()
            .position(|v| v.sheets.contains(&sheet_a) && v.sheets.contains(&sheet_b))
    }

    /// Finds the index of the local corner vertex containing `sheet`.
    #[must_use]
    pub fn vertex_for_sheet(&self, sheet: SheetId) -> Option<usize> {
        self.vertices.iter().position(|v| v.sheets.contains(&sheet))
    }
}

fn ordered_sheet_pair(a: SheetId, b: SheetId) -> (SheetId, SheetId) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Computes the Euclidean distance from `point` to `sheet` using its analytic plane
/// equation when planar or `global_point_solve` on `surface_for_incidence_proof` (falling
/// back to `extended_surface`) when curved.
fn point_distance_to_sheet(
    k: &Kernel,
    sheet: &PreparedSheet,
    point: Point3,
    tol: f64,
) -> Result<f64> {
    if let Some((p_pl, n_pl)) = sheet_plane(sheet) {
        return Ok((point - p_pl).dot(n_pl).abs());
    }
    let proof_surf = match surface_for_incidence_proof(k, &sheet.extended_surface)? {
        Some(s) => s,
        None => sheet.extended_surface.clone(),
    };
    let dom = proof_surf.natural_uv_domain_with_nurb(k)?;
    let sols = proof_surf.global_point_solve::<NoObject>(
        k,
        None,
        &dom,
        SolverOperation::Minimize,
        point,
        tol.max(EFF_ZERO),
        None,
        SolutionRequested::Single,
    )?;
    let Some(sol) = sols.as_slice().first() else {
        return Err(failed(OffsetFailure::Defect {
            why: "global_point_solve returned no closest point on sheet surface",
        }));
    };
    let uv = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
    let cp = proof_surf.evaluate_point(k, uv)?;
    Ok(cp.distance(point))
}

/// Maximum Euclidean distance from `point` to every sheet in `sheets`, plus the max
/// surface tolerance across `sheets`.
fn max_residual_on_sheets(
    k: &Kernel,
    sheets: &[&PreparedSheet],
    point: Point3,
    tol: f64,
) -> Result<(f64, f64)> {
    let mut max_d = 0.0_f64;
    let mut max_surf_tol = 0.0_f64;
    for s in sheets {
        k.check_cancelled(OP)?;
        let d = point_distance_to_sheet(k, s, point, tol)?;
        max_d = max_d.max(d);
        max_surf_tol = max_surf_tol.max(s.tolerance);
    }
    Ok((max_d, max_surf_tol))
}

/// Computes the local offset plane for `sheet` near original vertex `orig_point`.
/// For planar sheets, projects `orig_point` onto the exact offset plane so `point` sits near
/// the displaced corner rather than at an arbitrary plane origin.
fn local_offset_plane(
    k: &Kernel,
    sheet: &PreparedSheet,
    orig_point: Point3,
    tol: f64,
) -> Result<LocalPlane> {
    if let Some((p, n)) = sheet_plane(sheet) {
        let proj = orig_point - n * n.dot(orig_point - p);
        return Ok(LocalPlane {
            sheet: sheet.id,
            point: proj,
            normal: n,
            sheet_tol: sheet.tolerance,
        });
    }
    let n = sheet_displacement_normal_at(k, sheet, orig_point, tol)?;
    let displaced = orig_point + n * sheet.displacement;
    Ok(LocalPlane {
        sheet: sheet.id,
        point: displaced,
        normal: n,
        sheet_tol: sheet.tolerance,
    })
}

/// Computes the exact or certified intersection of `(curve, ivl)` with `sheet`'s extended
/// surface nearest `guess`.
///
/// - Fast exact line-plane solve when `curve` is a [`CurveKind::Line`] and `sheet` is planar
///   (validates the normalized hit parameter lies within `ivl` plus endpoint tolerance, and
///   returns `Ok(None)` when parallel or outside `ivl`).
/// - General surfaces propagate [`Surface::global_curve_intersect_in`] errors, select the
///   intersection point closest to `guess`, and verify that point lies on `sheet` within
///   `sheet.tolerance + tol * 10.0`. Never falls back to point projection onto the curve.
///
/// # Errors
///
/// Propagates kernel cancellation or curve/surface intersection/evaluation errors.
pub fn intersect_curve_with_sheet(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    sheet: &PreparedSheet,
    guess: Point3,
    tol: f64,
) -> Result<Option<Point3>> {
    k.check_cancelled(OP)?;

    // Fast exact curve-plane solve for straight lines on planar sheets.
    if let (CurveKind::Line(_), Some((p_pl, n_pl))) = (curve.kind(), sheet_plane(sheet)) {
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        let v = p1 - p0;
        let len = v.length();
        let denom = n_pl.dot(v);
        if len > EFF_ZERO && denom.abs() > EFF_ZERO * len.max(1.0) {
            let s = n_pl.dot(p_pl - p0) / denom;
            let s_tol = (sheet.tolerance + tol) / len;
            if s.is_finite() && s >= -s_tol && s <= 1.0 + s_tol {
                let p = p0 + v * s;
                if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
                    return Ok(Some(p));
                }
            }
        }
        return Ok(None);
    }

    let dom = sheet.extended_surface.natural_uv_domain_with_nurb(k)?;
    let sols = sheet
        .extended_surface
        .global_curve_intersect_in::<NoObject>(
            k,
            [Some(NoObject), Some(NoObject)],
            None,
            &dom,
            curve,
            &ivl,
            tol.max(EFF_ZERO),
        )?;

    let mut best: Option<(f64, Point3)> = None;
    for sol in sols.as_slice() {
        k.check_cancelled(OP)?;
        let t = sol.start.param(0)?;
        let p = curve.evaluate_point(k, t)?;
        let d = p.distance(guess);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, p));
        }
    }

    let Some((_, pt)) = best else {
        return Ok(None);
    };
    let verify_tol = sheet.tolerance + tol * 10.0;
    let dist = point_distance_to_sheet(k, sheet, pt, tol)?;
    if dist <= verify_tol {
        Ok(Some(pt))
    } else {
        Ok(None)
    }
}

/// Builds and certifies a connecting [`LocalGraphEdge`] between `(sa, sb)` from `p0` (`v0`)
/// to `p1` (`v1`).
#[allow(clippy::too_many_arguments)]
fn build_certified_graph_edge(
    k: &Kernel,
    sa: &PreparedSheet,
    sb: &PreparedSheet,
    start_idx: usize,
    end_idx: usize,
    p0: Point3,
    p1: Point3,
    tol: f64,
    options: &MitreOptions,
) -> Result<LocalGraphEdge> {
    let edge_tol = sa.tolerance.max(sb.tolerance).max(tol);
    let Some(pa) = surface_for_incidence_proof(k, &sa.extended_surface)? else {
        return Err(failed(OffsetFailure::NotCertified {
            face: sa.source_face,
            distance: sa.displacement,
        }));
    };
    let Some(pb) = surface_for_incidence_proof(k, &sb.extended_surface)? else {
        return Err(failed(OffsetFailure::NotCertified {
            face: sb.source_face,
            distance: sb.displacement,
        }));
    };

    let (curve_3d, interval) = if matches!(sa.base_surface.kind(), SurfaceKind::Plane(_))
        && matches!(sb.base_surface.kind(), SurfaceKind::Plane(_))
    {
        let line = Curve::from(Line::from_points(p0, p1, 3));
        let ivl = line.natural_interval();
        (line, ivl)
    } else {
        let mid = Point3::new(
            0.5 * (p0.x + p1.x),
            0.5 * (p0.y + p1.y),
            0.5 * (p0.z + p1.z),
        );
        let span = p0.distance(p1).max(1.0);
        let cands = sharp_mitre_curves(k, sa, sb, mid, span, tol, options)?;
        let Some(chosen) = select_curve_for_endpoints(k, &cands, p0, p1, mid, tol)? else {
            return Err(failed(OffsetFailure::NotCertified {
                face: sa.source_face,
                distance: sa.displacement,
            }));
        };
        trim_curve_between_points(k, &chosen.0, chosen.1, p0, p1, Some(mid), tol)?
    };

    if !curve_on_surfaces(k, &curve_3d, interval, [&pa, &pb], edge_tol)? {
        return Err(failed(OffsetFailure::NotCertified {
            face: sa.source_face,
            distance: sa.displacement,
        }));
    }

    Ok(LocalGraphEdge {
        sheet_a: sa.id,
        sheet_b: sb.id,
        start_idx,
        end_idx,
        curve_3d,
        interval,
        tolerance: edge_tol,
    })
}

/// Refines a corner estimate onto incident sheets by intersecting an incident mitre curve
/// with the opposite sheet and choosing the point minimizing the maximum residual across all
/// `corner_sheets`.
fn refine_corner_on_sheets(
    k: &Kernel,
    corner_sheets: &[&PreparedSheet],
    incident_curves: &[(SheetId, SheetId, &Curve, Extent1d)],
    guess: Point3,
    tol: f64,
) -> Result<Option<(Point3, f64)>> {
    let sheet_ids: BTreeSet<SheetId> = corner_sheets.iter().map(|s| s.id).collect_btree_set();
    let mut best: Option<(f64, Point3)> = None;

    for &(sa, sb, curve, ivl) in incident_curves {
        k.check_cancelled(OP)?;
        if !sheet_ids.contains(&sa) || !sheet_ids.contains(&sb) {
            continue;
        }
        for third in corner_sheets {
            if third.id != sa && third.id != sb {
                if let Some(p) = intersect_curve_with_sheet(k, curve, ivl, third, guess, tol)? {
                    let (max_d, _) = max_residual_on_sheets(k, corner_sheets, p, tol)?;
                    if best.is_none_or(|(bd, _)| max_d < bd) {
                        best = Some((max_d, p));
                    }
                }
            }
        }
    }

    let (max_d, pt) = if let Some((bd, p)) = best {
        (bd, p)
    } else {
        let (gd, _) = max_residual_on_sheets(k, corner_sheets, guess, tol)?;
        (gd, guess)
    };
    let max_surf_tol = corner_sheets
        .iter()
        .map(|s| s.tolerance)
        .fold(0.0_f64, f64::max);
    let budget = max_surf_tol + tol * 20.0;
    if max_d <= budget {
        Ok(Some((pt, max_d)))
    } else {
        Ok(None)
    }
}

/// Solves a rank-2 vertex (`distinct_planes.len() == 2`).
///
/// Handles both concurring rank-2 corners (cylinder/cone seam meeting a planar cap, or
/// concurring tangent fillets at a sharp corner) and `k >= 4` two-tangent-edge splits where
/// the two tangent pairs intersect the opposite pair's sheets at distinct points.
#[allow(clippy::too_many_arguments)]
fn solve_rank2_vertex(
    k: &Kernel,
    orig_point: Point3,
    incident_sheets: &[&PreparedSheet],
    adjacent_pairs: &BTreeSet<(SheetId, SheetId)>,
    incident_curves: &[(SheetId, SheetId, &Curve, Extent1d)],
    lp0: LocalPlane,
    group0: &BTreeSet<SheetId>,
    lp1: LocalPlane,
    group1: &BTreeSet<SheetId>,
    tol: f64,
    options: &MitreOptions,
) -> Result<VertexSolution> {
    let mut all_ids = BTreeSet::new();
    for s in incident_sheets {
        all_ids.insert(s.id);
    }

    let Some(first_sheet) = incident_sheets.first().copied() else {
        return Err(failed(OffsetFailure::VertexNotGiven));
    };

    let line = plane_plane_line(
        k, lp0.point, lp0.normal, lp1.point, lp1.normal, orig_point, 1.0, tol,
    )?
    .ok_or_else(|| {
        failed(OffsetFailure::FacesApart {
            face: first_sheet.source_face,
        })
    })?;
    let line_c = Curve::from(line);
    let (_, guess, _) = super::edges::closest_param_on_curve(
        k,
        &line_c,
        line_c.natural_interval(),
        orig_point,
        tol,
    )?;

    let find_sheet = |id: SheetId| -> Option<&PreparedSheet> {
        incident_sheets.iter().copied().find(|s| s.id == id)
    };

    // Intersect every within-group curve against every target sheet in the opposite group.
    let mut hits_from_g0: Vec<(Point3, SheetId)> = Vec::new();
    let mut hits_from_g1: Vec<(Point3, SheetId)> = Vec::new();

    for &(sa, sb, curve, ivl) in incident_curves {
        k.check_cancelled(OP)?;
        let in_g0 = group0.contains(&sa) && group0.contains(&sb);
        let in_g1 = group1.contains(&sa) && group1.contains(&sb);
        if in_g0 {
            for &opp_id in group1 {
                if let Some(target_sheet) = find_sheet(opp_id) {
                    if let Some(p) =
                        intersect_curve_with_sheet(k, curve, ivl, target_sheet, guess, tol)?
                    {
                        hits_from_g0.push((p, opp_id));
                    }
                }
            }
        } else if in_g1 {
            for &opp_id in group0 {
                if let Some(target_sheet) = find_sheet(opp_id) {
                    if let Some(p) =
                        intersect_curve_with_sheet(k, curve, ivl, target_sheet, guess, tol)?
                    {
                        hits_from_g1.push((p, opp_id));
                    }
                }
            }
        }
    }

    let plane_budget = (lp0.sheet_tol + lp1.sheet_tol + tol * 50.0).max(tol * 20.0);
    let in_plane_pair = |p: Point3| -> bool {
        (p - lp0.point).dot(lp0.normal).abs() <= plane_budget
            && (p - lp1.point).dot(lp1.normal).abs() <= plane_budget
    };

    let merge_tol = lp0.sheet_tol.max(lp1.sheet_tol) + tol * 20.0;

    // Collect all hit points from both groups that sit on both local planes.
    let mut all_hits: Vec<Point3> = Vec::new();
    for &(p, _) in hits_from_g0.iter().chain(hits_from_g1.iter()) {
        if in_plane_pair(p) {
            all_hits.push(p);
        }
    }

    // Case A: At least one hit and all valid hits agree within `merge_tol` (concurring rank-2).
    if let Some(&first_hit) = all_hits.first() {
        let all_agree = all_hits.iter().all(|p| p.distance(first_hit) <= merge_tol);
        if all_agree {
            let (max_d, max_surf_tol) = max_residual_on_sheets(k, incident_sheets, first_hit, tol)?;
            if max_d <= max_surf_tol + tol * 20.0 {
                return Ok(VertexSolution {
                    vertices: vec![LocalCornerVertex {
                        point: first_hit,
                        sheets: all_ids,
                        tolerance: max_d.max(max_surf_tol).max(tol),
                    }],
                    graph_edges: Vec::new(),
                });
            }
        }
    }

    // Case B: k >= 4 rank-2 split (two tangent pairs meeting at distinct points on opposite
    // groups). Look for a non-adjacent diagonal pair (sa in group0, sb in group1) whose sheets
    // both contain both `p0` and `p1` with `p0.distance(p1) > merge_tol`.
    if incident_sheets.len() >= 4 && !hits_from_g0.is_empty() && !hits_from_g1.is_empty() {
        for &(p0, hit_b) in &hits_from_g0 {
            for &(p1, hit_a) in &hits_from_g1 {
                k.check_cancelled(OP)?;
                if p0.distance(p1) <= merge_tol {
                    continue;
                }
                let diag_key = ordered_sheet_pair(hit_a, hit_b);
                if adjacent_pairs.contains(&diag_key) {
                    continue;
                }
                let (Some(sa), Some(sb)) = (find_sheet(hit_a), find_sheet(hit_b)) else {
                    continue;
                };
                let v0_sheets_ref: Vec<&PreparedSheet> = incident_sheets
                    .iter()
                    .copied()
                    .filter(|s| group0.contains(&s.id) || s.id == sb.id)
                    .collect();
                let v1_sheets_ref: Vec<&PreparedSheet> = incident_sheets
                    .iter()
                    .copied()
                    .filter(|s| group1.contains(&s.id) || s.id == sa.id)
                    .collect();

                let (d0, st0) = max_residual_on_sheets(k, &v0_sheets_ref, p0, tol)?;
                let (d1, st1) = max_residual_on_sheets(k, &v1_sheets_ref, p1, tol)?;
                if d0 > st0 + tol * 20.0 || d1 > st1 + tol * 20.0 {
                    continue;
                }

                let graph_edge = build_certified_graph_edge(k, sa, sb, 0, 1, p0, p1, tol, options)?;

                let mut v0_ids = group0.clone();
                v0_ids.insert(sb.id);
                let mut v1_ids = group1.clone();
                v1_ids.insert(sa.id);

                return Ok(VertexSolution {
                    vertices: vec![
                        LocalCornerVertex {
                            point: p0,
                            sheets: v0_ids,
                            tolerance: d0.max(st0).max(tol),
                        },
                        LocalCornerVertex {
                            point: p1,
                            sheets: v1_ids,
                            tolerance: d1.max(st1).max(tol),
                        },
                    ],
                    graph_edges: vec![graph_edge],
                });
            }
        }
        return Err(failed(OffsetFailure::NotCertified {
            face: incident_sheets
                .first()
                .map_or(solidcore_kernel::topology::FaceId::from_index(0), |s| {
                    s.source_face
                }),
            distance: incident_sheets.first().map_or(0.0, |s| s.displacement),
        }));
    }

    // Case C: exactly 2 distinct sheets with no within-group curve (e.g. a cross-group curve
    // intersecting both sheets at a single point along `line_c`). Project `guess` onto an
    // incident curve if present, or validate `guess` itself on both sheets; refuse if it does
    // not lie within tolerance of both sheets.
    if incident_sheets.len() == 2 {
        let candidate = if let Some((_, _, curve, ivl)) = incident_curves.first() {
            super::edges::closest_param_on_curve(k, curve, *ivl, guess, tol)?.1
        } else {
            guess
        };
        let (max_d, max_surf_tol) = max_residual_on_sheets(k, incident_sheets, candidate, tol)?;
        if max_d <= max_surf_tol + tol * 20.0 {
            return Ok(VertexSolution {
                vertices: vec![LocalCornerVertex {
                    point: candidate,
                    sheets: all_ids,
                    tolerance: max_d.max(max_surf_tol).max(tol),
                }],
                graph_edges: Vec::new(),
            });
        }
    }

    Err(failed(OffsetFailure::NotCertified {
        face: first_sheet.source_face,
        distance: first_sheet.displacement,
    }))
}

fn certify_single_corner_vertex(
    k: &Kernel,
    incident_sheets: &[&PreparedSheet],
    incident_curves: &[(SheetId, SheetId, &Curve, Extent1d)],
    first_sheet: &PreparedSheet,
    all_ids: BTreeSet<SheetId>,
    guess: Point3,
    tol: f64,
) -> Result<VertexSolution> {
    let all_planar = incident_sheets
        .iter()
        .all(|s| matches!(s.base_surface.kind(), SurfaceKind::Plane(_)));
    let (point, pt_tol) = if all_planar {
        let (max_d, max_surf_tol) = max_residual_on_sheets(k, incident_sheets, guess, tol)?;
        if max_d > max_surf_tol + tol * 20.0 {
            return Err(failed(OffsetFailure::NotCertified {
                face: first_sheet.source_face,
                distance: first_sheet.displacement,
            }));
        }
        (guess, max_d.max(max_surf_tol).max(tol))
    } else {
        let Some((refined, max_d)) =
            refine_corner_on_sheets(k, incident_sheets, incident_curves, guess, tol)?
        else {
            return Err(failed(OffsetFailure::NotCertified {
                face: first_sheet.source_face,
                distance: first_sheet.displacement,
            }));
        };
        let max_surf_tol = incident_sheets
            .iter()
            .map(|s| s.tolerance)
            .fold(0.0_f64, f64::max);
        (refined, max_d.max(max_surf_tol).max(tol))
    };
    Ok(VertexSolution {
        vertices: vec![LocalCornerVertex {
            point,
            sheets: all_ids,
            tolerance: pt_tol,
        }],
        graph_edges: Vec::new(),
    })
}

fn merge_arrangement_candidate(
    candidates: &mut Vec<LocalCornerVertex>,
    x: Point3,
    on_sheets: &BTreeSet<SheetId>,
    merge_tol: f64,
    cand_tol: f64,
) {
    for existing in candidates.iter_mut() {
        if existing.point.distance(x) <= merge_tol {
            existing.sheets.extend(on_sheets.iter().copied());
            existing.tolerance = existing.tolerance.max(cand_tol);
            return;
        }
    }
    candidates.push(LocalCornerVertex {
        point: x,
        sheets: on_sheets.clone(),
        tolerance: cand_tol,
    });
}

/// A plane of a corner with the sheets that share it.
type PlaneGroup = (LocalPlane, BTreeSet<SheetId>);

/// The offset planes of `incident_sheets` at `orig_point`, one a sheet, and the distinct ones
/// among them, each with its sheets.
fn corner_planes(
    k: &Kernel,
    orig_point: Point3,
    incident_sheets: &[&PreparedSheet],
    tol: f64,
) -> Result<(Vec<LocalPlane>, Vec<PlaneGroup>)> {
    let mut planes = Vec::new();
    for s in incident_sheets {
        k.check_cancelled(OP)?;
        planes.push(local_offset_plane(k, s, orig_point, tol)?);
    }

    // Group tangent-coincident local offset planes using the kernel's datum parallelism check
    // over their local extent so rank-1 and rank-2 corners are solved cleanly without
    // collapsing distinct slightly tilted halfspace constraints.
    let dtol = datum_tolerances(k, tol);
    let mut distinct_planes: Vec<PlaneGroup> = Vec::new();
    for &lp in &planes {
        k.check_cancelled(OP)?;
        let mut matched = false;
        for (rep, group) in &mut distinct_planes {
            let ext = datum::extent(&[lp.point, rep.point], &dtol);
            let aligned = lp.normal.dot(rep.normal) > 0.0
                && datum::tilt_within(lp.normal.cross(rep.normal).length(), ext, &dtol);
            let same_offset = (lp.point - rep.point).dot(rep.normal).abs()
                <= lp.sheet_tol + rep.sheet_tol + tol * 2.0;
            if aligned && same_offset {
                group.insert(lp.sheet);
                matched = true;
                break;
            }
        }
        if !matched {
            let mut group = BTreeSet::new();
            group.insert(lp.sheet);
            distinct_planes.push((lp, group));
        }
    }
    Ok((planes, distinct_planes))
}

/// The point of three of a corner's `distinct_planes` (three or more), a well-conditioned
/// independent triple selected in O(d).
///
/// # Errors
///
/// [`OffsetFailure::FacesApart`] where no three of them meet in a point.
fn point_of_three_planes(
    k: &Kernel,
    first_sheet: &PreparedSheet,
    distinct_planes: &[PlaneGroup],
    tol: f64,
) -> Result<Point3> {
    let Some((p0, _)) = distinct_planes.first() else {
        return Err(failed(OffsetFailure::VertexNotGiven));
    };
    let mut best_p1: Option<(f64, LocalPlane)> = None;
    for (lp, _) in distinct_planes.iter().skip(1) {
        k.check_cancelled(OP)?;
        let cross_len = p0.normal.cross(lp.normal).length();
        if best_p1.is_none_or(|(bl, _)| cross_len > bl) {
            best_p1 = Some((cross_len, *lp));
        }
    }
    let Some((_, p1)) = best_p1 else {
        return Err(failed(OffsetFailure::FacesApart {
            face: first_sheet.source_face,
        }));
    };
    let Some((_, axis)) = p0.normal.cross(p1.normal).length_and_unit() else {
        return Err(failed(OffsetFailure::FacesApart {
            face: first_sheet.source_face,
        }));
    };
    let mut best_p2: Option<(f64, LocalPlane)> = None;
    for (lp, _) in distinct_planes {
        k.check_cancelled(OP)?;
        let d = lp.normal.dot(axis).abs();
        if best_p2.is_none_or(|(bd, _)| d > bd) {
            best_p2 = Some((d, *lp));
        }
    }
    let Some((_, p2)) = best_p2 else {
        return Err(failed(OffsetFailure::FacesApart {
            face: first_sheet.source_face,
        }));
    };
    solve_three_planes(
        k, p0.point, p0.normal, p1.point, p1.normal, p2.point, p2.normal, tol,
    )?
    .ok_or_else(|| {
        failed(OffsetFailure::FacesApart {
            face: first_sheet.source_face,
        })
    })
}

/// Refuses a corner that [`solve_vertex_mitre`] refuses by its planes alone, whatever the mitre
/// curves at it are: three or more distinct planes of which no three meet in a point. A caller
/// asks before it traces those curves, which take seconds each on curved faces
/// (tangency-labs/solidcraft#40247).
///
/// # Errors
///
/// [`OffsetFailure::FacesApart`] for such a corner; kernel cancellation and the errors of the
/// planes, as [`solve_vertex_mitre`].
pub(super) fn corner_has_a_point(
    k: &Kernel,
    orig_point: Point3,
    incident_sheets: &[&PreparedSheet],
    tol: f64,
) -> Result<()> {
    let Some(first_sheet) = incident_sheets.first().copied() else {
        return Ok(());
    };
    let (_, distinct_planes) = corner_planes(k, orig_point, incident_sheets, tol)?;
    if distinct_planes.len() >= 3 {
        point_of_three_planes(k, first_sheet, &distinct_planes, tol)?;
    }
    Ok(())
}

/// Solves a vertex mitre as a pure function of its original point, incident sheets, already-adjacent
/// sheet pairs, and any sharp/tangent mitre curves incident to the vertex.
///
/// Handles:
/// - `1` sheet (seam vertex on a single face);
/// - Rank 1 (all incident offset planes coincide);
/// - Rank 2 (concurring seam/tangent corners AND `k >= 4` two-tangent-edge splits);
/// - `k = 3` generic corners (exact three-plane solve + curved-sheet refinement);
/// - `k >= 4` concurring or halfspace-arrangement vertex mitre graphs with certified
///   [`LocalGraphEdge`]s.
///
/// # Errors
///
/// Returns [`OffsetFailure::VertexNotGiven`] (when `incident_sheets` is empty),
/// [`OffsetFailure::FacesApart`], [`OffsetFailure::NotCertified`], or
/// [`OffsetFailure::Defect`] when incident sheets cannot form a valid certified vertex/graph,
/// or propagates kernel cancellation and solver errors.
pub fn solve_vertex_mitre(
    k: &Kernel,
    orig_point: Point3,
    incident_sheets: &[&PreparedSheet],
    adjacent_pairs: &BTreeSet<(SheetId, SheetId)>,
    incident_curves: &[(SheetId, SheetId, &Curve, Extent1d)],
    tol: f64,
    options: &MitreOptions,
) -> Result<VertexSolution> {
    k.check_cancelled(OP)?;

    let Some(first_sheet) = incident_sheets.first().copied() else {
        return Err(failed(OffsetFailure::VertexNotGiven));
    };

    let mut all_ids = BTreeSet::new();
    for s in incident_sheets {
        all_ids.insert(s.id);
    }

    // 1-sheet case (e.g. meridian seam pole on a single closed face).
    if incident_sheets.len() == 1 {
        let n = sheet_displacement_normal_at(k, first_sheet, orig_point, tol)?;
        let pt = orig_point + n * first_sheet.displacement;
        return Ok(VertexSolution {
            vertices: vec![LocalCornerVertex {
                point: pt,
                sheets: all_ids,
                tolerance: first_sheet.tolerance.max(tol),
            }],
            graph_edges: Vec::new(),
        });
    }

    let (planes, distinct_planes) = corner_planes(k, orig_point, incident_sheets, tol)?;

    // Rank-1 (smooth/coplanar) vertex: all incident offset planes coincide.
    if distinct_planes.len() == 1 {
        if let Some((rep, _)) = distinct_planes.first() {
            let (max_d, max_surf_tol) = max_residual_on_sheets(k, incident_sheets, rep.point, tol)?;
            if max_d <= max_surf_tol + tol * 20.0 {
                return Ok(VertexSolution {
                    vertices: vec![LocalCornerVertex {
                        point: rep.point,
                        sheets: all_ids,
                        tolerance: max_d.max(max_surf_tol).max(tol),
                    }],
                    graph_edges: Vec::new(),
                });
            }
            if let Some((refined_pt, ref_d)) =
                refine_corner_on_sheets(k, incident_sheets, incident_curves, rep.point, tol)?
            {
                return Ok(VertexSolution {
                    vertices: vec![LocalCornerVertex {
                        point: refined_pt,
                        sheets: all_ids,
                        tolerance: ref_d.max(max_surf_tol).max(tol),
                    }],
                    graph_edges: Vec::new(),
                });
            }
            return Err(failed(OffsetFailure::NotCertified {
                face: first_sheet.source_face,
                distance: first_sheet.displacement,
            }));
        }
    }

    // Rank-2 vertex.
    if distinct_planes.len() == 2 {
        if let (Some((lp0, group0)), Some((lp1, group1))) =
            (distinct_planes.first(), distinct_planes.get(1))
        {
            return solve_rank2_vertex(
                k,
                orig_point,
                incident_sheets,
                adjacent_pairs,
                incident_curves,
                *lp0,
                group0,
                *lp1,
                group1,
                tol,
                options,
            );
        }
    }

    // Rank >= 3: one point of three of the planes, to handle k = 3 and test k >= 4 concurrence
    // without enumerating O(k^3) triples.
    let first_x = point_of_three_planes(k, first_sheet, &distinct_planes, tol)?;

    // k == 3 (generic corner).
    if planes.len() == 3 {
        return certify_single_corner_vertex(
            k,
            incident_sheets,
            incident_curves,
            first_sheet,
            all_ids,
            first_x,
            tol,
        );
    }

    // k >= 4: check whether all incident planes concur at `first_x` before enumerating triples.
    let all_agree = planes.iter().all(|lp| {
        let budget = lp.sheet_tol + tol * 20.0;
        (lp.normal.dot(first_x - lp.point)).abs() <= budget
    });
    if all_agree {
        return certify_single_corner_vertex(
            k,
            incident_sheets,
            incident_curves,
            first_sheet,
            all_ids,
            first_x,
            tol,
        );
    }

    // k >= 4 non-concurring vertex: stream halfspace arrangement triples under a bounded budget
    // and check cancellation on every candidate triple without retaining `triple_pts`.
    let find_sheet = |id: SheetId| -> Option<&PreparedSheet> {
        incident_sheets.iter().copied().find(|s| s.id == id)
    };
    let mut candidates_neg: Vec<LocalCornerVertex> = Vec::new();
    let mut candidates_pos: Vec<LocalCornerVertex> = Vec::new();
    let p_count = planes.len();
    let mut triple_attempts: usize = 0;

    for i in 0..p_count {
        let Some(pi) = planes.get(i) else {
            continue;
        };
        for j in (i + 1)..p_count {
            let Some(pj) = planes.get(j) else {
                continue;
            };
            for m in (j + 1)..p_count {
                k.check_cancelled(OP)?;
                triple_attempts = triple_attempts.saturating_add(1);
                if triple_attempts > MAX_ARRANGEMENT_TRIPLES {
                    return Err(failed(OffsetFailure::NotCertified {
                        face: first_sheet.source_face,
                        distance: first_sheet.displacement,
                    }));
                }
                let Some(pm) = planes.get(m) else {
                    continue;
                };
                let Some(x) = solve_three_planes(
                    k, pi.point, pi.normal, pj.point, pj.normal, pm.point, pm.normal, tol,
                )?
                else {
                    continue;
                };

                let mut feasible_neg = true;
                let mut feasible_pos = true;
                for lp in &planes {
                    let signed_dist = lp.normal.dot(x - lp.point);
                    let budget = lp.sheet_tol + tol * 20.0;
                    if signed_dist > budget {
                        feasible_neg = false;
                    }
                    if signed_dist < -budget {
                        feasible_pos = false;
                    }
                    if !feasible_neg && !feasible_pos {
                        break;
                    }
                }
                if !feasible_neg && !feasible_pos {
                    continue;
                }

                let mut on_sheets = BTreeSet::new();
                let mut max_surf_tol = 0.0_f64;
                for lp in &planes {
                    let budget = lp.sheet_tol + tol * 20.0;
                    if lp.normal.dot(x - lp.point).abs() <= budget {
                        on_sheets.insert(lp.sheet);
                        max_surf_tol = max_surf_tol.max(lp.sheet_tol);
                    }
                }
                if on_sheets.len() < 3 {
                    continue;
                }
                let merge_tol = max_surf_tol + tol * 20.0;
                let cand_tol = max_surf_tol.max(tol);
                if feasible_neg {
                    merge_arrangement_candidate(
                        &mut candidates_neg,
                        x,
                        &on_sheets,
                        merge_tol,
                        cand_tol,
                    );
                }
                if feasible_pos {
                    merge_arrangement_candidate(
                        &mut candidates_pos,
                        x,
                        &on_sheets,
                        merge_tol,
                        cand_tol,
                    );
                }
            }
        }
    }

    let mut kept_vertices = if candidates_neg.len() >= 2 {
        candidates_neg
    } else if candidates_pos.len() >= 2 {
        candidates_pos
    } else {
        return Err(failed(OffsetFailure::Defect {
            why: "k >= 4 offset sheets neither concur nor form a valid local vertex graph",
        }));
    };

    // Refine any split vertex touching curved sheets onto those sheets.
    for v in &mut kept_vertices {
        k.check_cancelled(OP)?;
        let v_sheets: Vec<&PreparedSheet> = incident_sheets
            .iter()
            .copied()
            .filter(|s| v.sheets.contains(&s.id))
            .collect();
        let all_planar = v_sheets
            .iter()
            .all(|s| matches!(s.base_surface.kind(), SurfaceKind::Plane(_)));
        if all_planar {
            let (max_d, max_surf_tol) = max_residual_on_sheets(k, &v_sheets, v.point, tol)?;
            v.tolerance = max_d.max(max_surf_tol).max(tol);
        } else {
            let Some((refined, max_d)) =
                refine_corner_on_sheets(k, &v_sheets, incident_curves, v.point, tol)?
            else {
                return Err(failed(OffsetFailure::NotCertified {
                    face: first_sheet.source_face,
                    distance: first_sheet.displacement,
                }));
            };
            let max_surf_tol = v_sheets.iter().map(|s| s.tolerance).fold(0.0_f64, f64::max);
            v.point = refined;
            v.tolerance = max_d.max(max_surf_tol).max(tol);
        }
    }

    // Mint certified connecting edges for every non-adjacent pair of sheets sharing two distinct
    // vertices of the local vertex graph.
    let mut pair_to_verts: BTreeMap<(SheetId, SheetId), Vec<usize>> = BTreeMap::new();
    for (v_idx, v) in kept_vertices.iter().enumerate() {
        let list: Vec<SheetId> = v.sheets.iter().copied().collect();
        for a in 0..list.len() {
            for b in (a + 1)..list.len() {
                if let (Some(&sa), Some(&sb)) = (list.get(a), list.get(b)) {
                    pair_to_verts
                        .entry(ordered_sheet_pair(sa, sb))
                        .or_default()
                        .push(v_idx);
                }
            }
        }
    }

    let mut graph_edges = Vec::new();
    for ((sa_id, sb_id), verts) in pair_to_verts {
        k.check_cancelled(OP)?;
        if adjacent_pairs.contains(&ordered_sheet_pair(sa_id, sb_id)) {
            continue;
        }
        let (Some(&v0), Some(&v1)) = (verts.first(), verts.get(1)) else {
            continue;
        };
        if v0 == v1 {
            continue;
        }
        let (Some(p0), Some(p1)) = (
            kept_vertices.get(v0).map(|v| v.point),
            kept_vertices.get(v1).map(|v| v.point),
        ) else {
            continue;
        };
        if p0.distance(p1) <= tol {
            continue;
        }
        let (Some(sa), Some(sb)) = (find_sheet(sa_id), find_sheet(sb_id)) else {
            return Err(failed(OffsetFailure::Defect {
                why: "missing incident sheet when building local vertex graph edge",
            }));
        };
        graph_edges.push(build_certified_graph_edge(
            k, sa, sb, v0, v1, p0, p1, tol, options,
        )?);
    }

    Ok(VertexSolution {
        vertices: kept_vertices,
        graph_edges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offset::construction::mitres::SheetSide;
    use crate::offset::construction::sheets::SheetClass;
    use solidcore_kernel::error::Reason;
    use solidcore_kernel::geom::extent2d::Extent2d;
    use solidcore_kernel::geom::vector2d::Vec2;
    use solidcore_kernel::surface::plane::Plane;
    use solidcore_kernel::surface::surface::Surface;
    use solidcore_kernel::topology::{FaceId, FaceuseId};

    fn plane_sheet(id: u32, normal: Vec3) -> PreparedSheet {
        let n = normal.unitize().unwrap();
        let seed = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        let u = seed.cross(n).unitize().unwrap();
        let domain = Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0);
        let origin = Point3::new(0.0, 0.0, 0.0);
        let mut plane = Plane::new(origin, u, n.cross(u), Vec2::new(1.0, 1.0), &domain);
        plane.make_nurb().unwrap();
        let s = Surface::from(plane);
        PreparedSheet {
            id: SheetId(id as usize),
            source_face: FaceId::from_index(id),
            source_faceuse: FaceuseId::from_index(id),
            side: SheetSide::Forward,
            displacement: 0.0,
            class: SheetClass::Regular,
            base_surface: s.clone(),
            extended_surface: s.clone(),
            tolerance: 0.0,
            source_surface: s,
            source_fu_opposite: false,
            outward_reversed: false,
            extension_margin: 0.0,
        }
    }

    /// tangency-labs/solidcraft#40247: a corner is refused before its mitre curves are traced
    /// exactly where solving it, which needs them, refuses it for its planes. The planes of the
    /// first corner lean by hairs about one line, as where five faces of a pipe tee pass
    /// smoothly into each other; in the second one plane leans the other way too.
    #[test]
    fn a_corner_without_a_point_is_refused_by_its_planes_alone() {
        let k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let refused = |r: Result<()>| match r {
            Ok(()) => None,
            Err(e) => match e.failure().map(|f| &f.reason) {
                Some(Reason::Offset(OffsetFailure::FacesApart { face })) => Some(*face),
                other => panic!("{other:?}"),
            },
        };
        for (lean, point) in [(0.0, false), (0.1, true)] {
            let sheets = [
                plane_sheet(1, Vec3::new(0.0, 0.0, 1.0)),
                plane_sheet(2, Vec3::new(-1.5e-4, 0.0, 1.0)),
                plane_sheet(3, Vec3::new(2e-3, lean, 1.0)),
            ];
            let sheets: Vec<&PreparedSheet> = sheets.iter().collect();
            let (_, distinct) = corner_planes(&k, origin, &sheets, 1e-9).unwrap();
            assert_eq!(distinct.len(), 3);
            let asked = refused(corner_has_a_point(&k, origin, &sheets, 1e-9));
            let options = MitreOptions::default();
            let solved =
                solve_vertex_mitre(&k, origin, &sheets, &BTreeSet::new(), &[], 1e-9, &options);
            assert_eq!(asked, refused(solved.map(|_| ())));
            assert_eq!(asked.is_none(), point);
        }
    }
}
