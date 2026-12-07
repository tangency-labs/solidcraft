//! Pure per-vertex mitre resolution for Stage S2: simple (`k = 3`) vertices, `k >= 4`
//! local vertex mitre graphs, and cone/sphere apex caps.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2).
//!
//! | Rust                        | Upstream                                              |
//! |-----------------------------|-------------------------------------------------------|
//! | [`VertexSolution`]          | none (pure per-vertex mitre graph)                    |
//! | [`solve_vertex_mitre`]      | replaces `TrimExtendedEdge` vertex math + 2dcc97e     |
//! | [`build_apex_cap`]          | pure-function form of `BuildOffsetOfVertex`           |
//!
//! Deviations: not upstream. Each vertex is solved as a pure function of its incident S1
//! sheets and local offset planes. For `k >= 4` faces whose offset planes do not concur at
//! a single point, the local halfspace arrangement splits the vertex into `m >= 2` vertices
//! connected by newly minted mitre edges between non-adjacent sheets. No executive state.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::curve::curve::{Curve, CurveKind};
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::error::Result;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::surface::sphere::{Sphere, SphereOptions};
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::VertexId;

use super::edges::{closest_param_on_curve, solve_three_planes};
use super::sheets::{sheet_displacement_normal_at, sheet_plane, PreparedSheet};
use super::{MitreOptions, SheetId};

/// A local offset plane `(point_on_plane, outward_unit_normal)` approximating a sheet near
/// a vertex (exact for planar sheets).
#[derive(Debug, Clone, Copy)]
struct LocalPlane {
    sheet: SheetId,
    point: Point3,
    normal: Vec3,
}

/// One resolved point in a vertex's local mitre graph.
#[derive(Debug, Clone)]
pub(crate) struct LocalCornerVertex {
    /// 3D coordinates of the offset vertex.
    pub point: Point3,
    /// Set of incident surviving sheets passing through this corner vertex.
    pub sheets: BTreeSet<SheetId>,
}

/// A newly minted edge connecting two vertices of a `k >= 4` vertex mitre graph between
/// two sheets that did not share an original edge at the vertex.
#[derive(Debug, Clone)]
pub(crate) struct LocalGraphEdge {
    /// First incident sheet (traverses `start_idx -> end_idx` forward).
    pub sheet_a: SheetId,
    /// Second incident sheet (traverses `end_idx -> start_idx` reversed).
    pub sheet_b: SheetId,
    /// Index into `VertexSolution::vertices` for the start endpoint.
    pub start_idx: usize,
    /// Index into `VertexSolution::vertices` for the end endpoint.
    pub end_idx: usize,
    /// 3D curve of the connecting edge.
    pub curve_3d: Curve,
    /// Parameter interval of `curve_3d`.
    pub interval: Extent1d,
}

/// Pure output of solving one original vertex's offset mitre.
#[derive(Debug, Clone)]
pub(crate) struct VertexSolution {
    /// One vertex for generic `k <= 3` or symmetric `k >= 4`; multiple vertices when a
    /// `k >= 4` vertex splits into a small graph.
    pub vertices: Vec<LocalCornerVertex>,
    /// Extra connecting edges minted when `vertices.len() > 1`.
    pub graph_edges: Vec<LocalGraphEdge>,
}

impl VertexSolution {
    /// Finds the index of the local corner vertex shared by `sheet_a` and `sheet_b`
    /// (falling back to index 0 when only one vertex exists).
    pub fn vertex_for_pair(&self, sheet_a: SheetId, sheet_b: SheetId) -> usize {
        if self.vertices.len() <= 1 {
            return 0;
        }
        for (idx, v) in self.vertices.iter().enumerate() {
            if v.sheets.contains(&sheet_a) && v.sheets.contains(&sheet_b) {
                return idx;
            }
        }
        0
    }
}

/// Computes the local offset plane for `sheet` near original vertex `orig_point`.
/// For planar sheets, projects `orig_point` onto the exact offset plane so `point` is
/// always near the displaced corner rather than at an arbitrary plane origin.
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
        });
    }
    let n = sheet_displacement_normal_at(k, sheet, orig_point, tol)?;
    let displaced = orig_point + n * sheet.displacement;
    Ok(LocalPlane {
        sheet: sheet.id,
        point: displaced,
        normal: n,
    })
}

/// Refines an initial point `guess` onto the intersection of a mitre curve `(curve, ivl)`
/// with a third sheet's extended surface using `Surface::global_curve_intersect`.
pub(crate) fn intersect_curve_with_sheet(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    sheet: &PreparedSheet,
    guess: Point3,
    tol: f64,
) -> Result<Option<Point3>> {
    // Fast exact curve-plane check for straight lines on planes.
    if let (CurveKind::Line(_), Some((p_pl, n_pl))) = (curve.kind(), sheet_plane(sheet)) {
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        let v = p1 - p0;
        let denom = n_pl.dot(v);
        if denom.abs() > 1e-18 {
            let s = n_pl.dot(p_pl - p0) / denom;
            let p = p0 + v * s;
            if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
                return Ok(Some(p));
            }
        }
    }

    let dom = sheet.extended_surface.natural_uv_domain_with_nurb(k)?;
    let sols = sheet
        .extended_surface
        .global_curve_intersect_in::<NoObject>(
            k,
            [None, None],
            None,
            &dom,
            curve,
            &ivl,
            tol.max(1e-6),
        );
    if let Ok(sols) = sols {
        let mut best: Option<(f64, Point3)> = None;
        for sol in sols.as_slice() {
            if let Ok(t) = sol.start.param(0) {
                if let Ok(p) = curve.evaluate_point(k, t) {
                    let d = p.distance(guess);
                    if best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, p));
                    }
                }
            }
        }
        if let Some((_, p)) = best {
            return Ok(Some(p));
        }
    }

    // Fallback projection onto the curve nearest `guess`.
    let (_, p, _) = closest_param_on_curve(k, curve, ivl, guess)?;
    Ok(Some(p))
}

/// Solves a vertex mitre as a pure function of its original point, incident sheets (in
/// cyclic order around the vertex), already-adjacent sheet pairs, and any available sharp
/// mitre curves incident to the vertex.
pub(crate) fn solve_vertex_mitre(
    k: &Kernel,
    orig_point: Point3,
    incident_sheets: &[&PreparedSheet],
    adjacent_pairs: &BTreeSet<(SheetId, SheetId)>,
    incident_curves: &[(SheetId, SheetId, &Curve, Extent1d)],
    tol: f64,
    _options: &MitreOptions,
) -> Result<VertexSolution> {
    let mut all_ids = BTreeSet::new();
    for s in incident_sheets {
        all_ids.insert(s.id);
    }

    // Degenerate or 1-sheet case (e.g. seam vertex on a single face).
    if incident_sheets.is_empty() {
        return Ok(VertexSolution {
            vertices: vec![LocalCornerVertex {
                point: orig_point,
                sheets: all_ids,
            }],
            graph_edges: Vec::new(),
        });
    }
    if incident_sheets.len() == 1 {
        if let Some(only) = incident_sheets.first() {
            let n = sheet_displacement_normal_at(k, only, orig_point, tol)?;
            return Ok(VertexSolution {
                vertices: vec![LocalCornerVertex {
                    point: orig_point + n * only.displacement,
                    sheets: all_ids,
                }],
                graph_edges: Vec::new(),
            });
        }
    }

    let mut planes = Vec::new();
    for s in incident_sheets {
        planes.push(local_offset_plane(k, s, orig_point, tol)?);
    }

    // Group tangent-coincident local offset planes so rank-1 (smooth) and rank-2 (e.g., two
    // sharp walls each carrying a tangent fillet at the same corner, or a cylinder seam
    // meeting a planar cap) vertices are solved directly instead of falling through an empty
    // 3-plane triple solve.
    let mut distinct_planes: Vec<(LocalPlane, BTreeSet<SheetId>)> = Vec::new();
    for &lp in &planes {
        let mut matched = false;
        for (rep, group) in &mut distinct_planes {
            let aligned = lp.normal.dot(rep.normal).abs() > 1.0 - 1e-6;
            let same_offset = (lp.point - rep.point).dot(rep.normal).abs() <= tol * 20.0;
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

    // Rank-1 (smooth/coplanar) vertex: all incident offset planes coincide.
    if distinct_planes.len() == 1 {
        if let Some((rep, _)) = distinct_planes.first() {
            return Ok(VertexSolution {
                vertices: vec![LocalCornerVertex {
                    point: rep.point,
                    sheets: all_ids,
                }],
                graph_edges: Vec::new(),
            });
        }
    }

    // Rank-2 vertex (e.g., cylinder/cone seam meeting a planar cap, or two sharp walls +
    // tangent fillets sharing only two distinct offset planes): intersect the two distinct
    // offset planes into a line `L`, then pin the point along `L` using any seam or
    // within-plane tangent curve intersected against a sheet on the opposite plane.
    if distinct_planes.len() == 2 {
        if let (Some((lp0, group0)), Some((lp1, group1))) =
            (distinct_planes.first(), distinct_planes.get(1))
        {
            let guess = if let Some(line) = super::edges::plane_plane_line(
                lp0.point, lp0.normal, lp1.point, lp1.normal, orig_point, 1.0,
            ) {
                let c = Curve::from(line);
                closest_param_on_curve(k, &c, c.natural_interval(), orig_point)?.1
            } else {
                (lp0.point + lp1.point) * 0.5
            };

            let mut refined = None;
            for &(sa, sb, curve, ivl) in incident_curves {
                let in_g0 = group0.contains(&sa) && group0.contains(&sb);
                let in_g1 = group1.contains(&sa) && group1.contains(&sb);
                let target_group = if in_g0 {
                    Some(group1)
                } else if in_g1 {
                    Some(group0)
                } else {
                    None
                };
                if let Some(other_group) = target_group {
                    // Prefer a planar sheet from the opposite group for exact line/curve-plane solve.
                    let mut chosen: Option<&PreparedSheet> = None;
                    for s in incident_sheets {
                        if other_group.contains(&s.id) {
                            if matches!(s.base_surface.kind(), SurfaceKind::Plane(_)) {
                                chosen = Some(s);
                                break;
                            }
                            if chosen.is_none() {
                                chosen = Some(s);
                            }
                        }
                    }
                    if let Some(target_sheet) = chosen {
                        if let Some(p) =
                            intersect_curve_with_sheet(k, curve, ivl, target_sheet, guess, tol)?
                        {
                            let d0 = (p - lp0.point).dot(lp0.normal).abs();
                            let d1 = (p - lp1.point).dot(lp1.normal).abs();
                            if d0 <= tol * 50.0 && d1 <= tol * 50.0 {
                                refined = Some(p);
                                break;
                            }
                        }
                    }
                }
            }
            let pt = match refined {
                Some(p) => p,
                None => {
                    if planes.len() == 2 {
                        if let Some((_, _, curve, ivl)) = incident_curves.first() {
                            closest_param_on_curve(k, curve, *ivl, guess)?.1
                        } else {
                            guess
                        }
                    } else {
                        guess
                    }
                }
            };
            return Ok(VertexSolution {
                vertices: vec![LocalCornerVertex {
                    point: pt,
                    sheets: all_ids,
                }],
                graph_edges: Vec::new(),
            });
        }
    }

    // Solve all independent plane triples among the incident sheets.
    let mut triple_pts: Vec<(Point3, [SheetId; 3])> = Vec::new();
    let count = planes.len();
    for i in 0..count {
        for j in (i + 1)..count {
            for m in (j + 1)..count {
                let (Some(pi), Some(pj), Some(pm)) = (planes.get(i), planes.get(j), planes.get(m))
                else {
                    continue;
                };
                if let Some(x) = solve_three_planes(
                    pi.normal,
                    pi.normal.dot(pi.point),
                    pj.normal,
                    pj.normal.dot(pj.point),
                    pm.normal,
                    pm.normal.dot(pm.point),
                ) {
                    triple_pts.push((x, [pi.sheet, pj.sheet, pm.sheet]));
                }
            }
        }
    }

    // k == 3 (generic corner): single vertex, refined on curved sheets via curve/surface intersection.
    if count == 3 {
        let guess = triple_pts.first().map_or(orig_point, |(p, _)| *p);
        let all_planar = incident_sheets
            .iter()
            .all(|s| matches!(s.base_surface.kind(), SurfaceKind::Plane(_)));
        let point = if all_planar {
            guess
        } else {
            refine_three_sheet_corner(k, incident_sheets, incident_curves, guess, tol)?
        };
        return Ok(VertexSolution {
            vertices: vec![LocalCornerVertex {
                point,
                sheets: all_ids,
            }],
            graph_edges: Vec::new(),
        });
    }

    // k >= 4: check if all triples concur at a single common point within tolerance.
    let mut single_point: Option<Point3> = None;
    if let Some((first_x, _)) = triple_pts.first() {
        let mut all_agree = true;
        for lp in &planes {
            if (lp.normal.dot(*first_x - lp.point)).abs() > tol * 20.0 {
                all_agree = false;
                break;
            }
        }
        if all_agree {
            single_point = Some(*first_x);
        }
    }

    if let Some(pt) = single_point {
        let all_planar = incident_sheets
            .iter()
            .all(|s| matches!(s.base_surface.kind(), SurfaceKind::Plane(_)));
        let final_pt = if all_planar {
            pt
        } else {
            refine_three_sheet_corner(k, incident_sheets, incident_curves, pt, tol)?
        };
        return Ok(VertexSolution {
            vertices: vec![LocalCornerVertex {
                point: final_pt,
                sheets: all_ids,
            }],
            graph_edges: Vec::new(),
        });
    }

    // k >= 4 non-concurring vertex: compute the local halfspace arrangement graph (§1.2).
    // Determine the sign of the local feasible halfspace: for an inward offset (d < 0)
    // at a convex corner, every offset plane bounds `n . (x - p) <= 0`; for an outward
    // offset (d > 0) or concave corner, flip sign and test which orientation yields a
    // non-empty valid polyhedral vertex set.
    let mut kept_vertices: Vec<LocalCornerVertex> = Vec::new();
    for sign in [-1.0_f64, 1.0_f64] {
        let mut candidates: Vec<LocalCornerVertex> = Vec::new();
        for &(x, trio) in &triple_pts {
            let mut feasible = true;
            for lp in &planes {
                // sign == -1 checks n.(x - p) <= tol (inward convex); sign == +1 checks n.(x - p) >= -tol.
                let signed_dist = lp.normal.dot(x - lp.point);
                if sign * signed_dist < -tol * 20.0 {
                    feasible = false;
                    break;
                }
            }
            if !feasible {
                continue;
            }
            // Collect all sheets passing through `x` within tolerance.
            let mut on_sheets = BTreeSet::new();
            for s in trio {
                on_sheets.insert(s);
            }
            for lp in &planes {
                if lp.normal.dot(x - lp.point).abs() <= tol * 20.0 {
                    on_sheets.insert(lp.sheet);
                }
            }
            // Merge with an already discovered vertex within tolerance.
            let mut merged = false;
            for existing in &mut candidates {
                if existing.point.distance(x) <= tol * 20.0 {
                    existing.sheets.extend(on_sheets.iter().copied());
                    merged = true;
                    break;
                }
            }
            if !merged {
                candidates.push(LocalCornerVertex {
                    point: x,
                    sheets: on_sheets,
                });
            }
        }
        if candidates.len() >= 2 {
            kept_vertices = candidates;
            break;
        }
    }

    if kept_vertices.len() < 2 {
        // Fallback to mean of triples when planes are nearly degenerate.
        let mut sum = Vec3::ZERO;
        let mut n_pts = 0usize;
        for &(x, _) in &triple_pts {
            sum += x;
            n_pts += 1;
        }
        let fallback = if n_pts > 0 {
            sum * (1.0 / (n_pts as f64))
        } else {
            orig_point
        };
        return Ok(VertexSolution {
            vertices: vec![LocalCornerVertex {
                point: fallback,
                sheets: all_ids,
            }],
            graph_edges: Vec::new(),
        });
    }

    // Mint connecting edges for every non-adjacent pair of sheets sharing two distinct
    // vertices of the local vertex graph.
    let mut pair_to_verts: BTreeMap<(SheetId, SheetId), Vec<usize>> = BTreeMap::new();
    for (v_idx, v) in kept_vertices.iter().enumerate() {
        let list: Vec<SheetId> = v.sheets.iter().copied().collect();
        for a in 0..list.len() {
            for b in (a + 1)..list.len() {
                if let (Some(&sa), Some(&sb)) = (list.get(a), list.get(b)) {
                    let key = if sa < sb { (sa, sb) } else { (sb, sa) };
                    pair_to_verts.entry(key).or_default().push(v_idx);
                }
            }
        }
    }

    let mut graph_edges = Vec::new();
    for ((sa, sb), verts) in pair_to_verts {
        let key = if sa < sb { (sa, sb) } else { (sb, sa) };
        if adjacent_pairs.contains(&key) {
            continue;
        }
        if let (Some(&v0), Some(&v1)) = (verts.first(), verts.get(1)) {
            if v0 != v1 {
                if let (Some(p0), Some(p1)) = (
                    kept_vertices.get(v0).map(|v| v.point),
                    kept_vertices.get(v1).map(|v| v.point),
                ) {
                    let line = Curve::from(Line::from_points(p0, p1, 3));
                    let ivl = line.natural_interval();
                    graph_edges.push(LocalGraphEdge {
                        sheet_a: sa,
                        sheet_b: sb,
                        start_idx: v0,
                        end_idx: v1,
                        curve_3d: line,
                        interval: ivl,
                    });
                }
            }
        }
    }

    Ok(VertexSolution {
        vertices: kept_vertices,
        graph_edges,
    })
}

/// Refines a 3-sheet corner estimate when at least one sheet is curved by intersecting an
/// incident sharp mitre curve with the opposite (third) sheet.
fn refine_three_sheet_corner(
    k: &Kernel,
    incident_sheets: &[&PreparedSheet],
    incident_curves: &[(SheetId, SheetId, &Curve, Extent1d)],
    guess: Point3,
    tol: f64,
) -> Result<Point3> {
    for &(sa, sb, curve, ivl) in incident_curves {
        for third in incident_sheets {
            if third.id != sa && third.id != sb {
                if let Some(p) = intersect_curve_with_sheet(k, curve, ivl, third, guess, tol)? {
                    return Ok(p);
                }
            }
        }
    }
    Ok(guess)
}

/// Builds a spherical apex cap centered at `apex_point` with radius `|distance|` for an
/// outward offset of a cone or sphere pole (`BuildOffsetOfVertex`, §1.2).
pub(crate) fn build_apex_cap(
    k: &Kernel,
    apex_vertex: VertexId,
    apex_point: Point3,
    distance: f64,
) -> Result<Option<(VertexId, Surface)>> {
    let radius = distance.abs();
    if radius <= 1e-12 {
        return Ok(None);
    }
    let domain = Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0);
    let sphere = Sphere::new(
        k,
        apex_point,
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        domain,
        radius,
        SphereOptions::default(),
    )?;
    Ok(Some((apex_vertex, Surface::from(sphere))))
}
