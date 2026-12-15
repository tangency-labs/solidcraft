//! Lamina corners of a thicken (#32027): where a sheet's free edge meets a sharp edge, each
//! face's step-wall rail meets the shared mitre at its own point.
//!
//! At such a corner the faces `f` and `g` share the mitre `f ∩ g`, and each has the rail of
//! its free edge (the exact offset of that edge, extended). The rail of `f` meets the mitre at
//! `P_f = rail_f ∩ g`, the rail of `g` at `P_g = rail_g ∩ f`. Where the two points are one
//! (free edges square to the sharp edge, or slanting alike), the corner's vertex is that
//! point ([`CornerMeet::Joined`]), which the input vertex's projection onto the mitre (the
//! vertex graph's case for a lamina corner) is only where they are square. Where they slant
//! differently, the points differ, and no one point lies on both rails. The convention here
//! (α):
//!
//! - the shared mitre ends at the nearer point `P_near` (the first one reached from the mitre's
//!   interior): that is where both faces still reach;
//! - the face reaching further (`far`) keeps the free mitre segment `P_near → P_far`, and its
//!   rail ends at `P_far`; the near face's rail ends at `P_near`;
//! - each wall's end ruling runs from its own rail's corner, so the two walls no longer share a
//!   ruling, and a corner step sheet ([`super::SheetRole::CornerStep`]) closes `Σ` between the
//!   two rulings and the free segment (and the other side's free segment, where that side
//!   splits too): a plane where the segments are straight, the exact cone over the segment
//!   from the other side's corner where that side does not split, a ruled surface otherwise.
//!
//! Each face's offset is thereby its exact offset bounded by its own rail and the mitre;
//! nothing is moved off a sheet or a rail.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#32027).

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::curve::curve::Curve;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::Result;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::surface::surface::p2::SurfaceKind;

use super::edges::{
    build_corner_step_surface, closest_param_on_curve, orient_trimmed_curve,
    select_curve_for_endpoints, trim_curve_between_points, CornerStepRail,
};
use super::sheets::PreparedSheet;
use super::vertices::{intersect_curve_with_sheet, LocalCornerVertex, VertexSolution};
use super::{
    add_sheet_splice, failed, surface_normal_near, CornerKey, EdgeDirection, MitreEdge,
    MitreEdgeId, MitreKind, MitreLoop, MitreVertexId, OrientedEdge, PendingSharedEdge,
    PendingStepWall, SheetId, SheetRole, SheetSpliceAdj, TrimmedSheet, OP,
};

/// One end of a step-wall rail at a corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct RailEnd {
    /// The offset sheet the rail bounds.
    pub sheet: SheetId,
    /// Index of the wall in the pending step walls.
    pub wall: usize,
    /// Whether the rail is the wall's `a` rail (else its `b` rail).
    pub a_side: bool,
    /// Whether the rail starts at the corner (else it ends there).
    pub start: bool,
}

impl RailEnd {
    /// The wall end this rail end belongs to: `(wall, start)`, the same for both sides.
    const fn wall_end(self) -> (usize, bool) {
        (self.wall, self.start)
    }
}

/// A corner of a thicken where exactly two faces meet across one sharp mitre and each ends a
/// free edge's rail.
#[derive(Debug, Clone)]
pub(super) struct LaminaCorner {
    /// The rail ends of the two faces, in sheet order.
    pub rails: [RailEnd; 2],
    /// Index of the shared mitre in the pending shared edges.
    pub shared_edge: usize,
}

/// A lamina corner whose rails meet the mitre at two points.
#[derive(Debug, Clone)]
pub(super) struct CornerSplit {
    /// The face whose rail meets the mitre first from the mitre's interior.
    pub near: SheetId,
    /// The face reaching further, which keeps the free mitre segment.
    pub far: SheetId,
    near_point: Point3,
    far_point: Point3,
    /// Tolerance of both corner points.
    tolerance: f64,
    /// The free mitre segment, from the near point to the far point.
    pub segment: Curve,
    /// The segment's interval.
    pub segment_ivl: Extent1d,
    /// The segment's tolerance (the mitre's).
    pub segment_tol: f64,
}

impl CornerSplit {
    /// The corner's two vertices: the far point first (on the far face only, so the far face's
    /// rail resolves to it as the first vertex holding that face), then the near point (on
    /// both, where the shared mitre and the near face's rail end).
    pub fn solution(&self) -> VertexSolution {
        VertexSolution {
            vertices: vec![
                LocalCornerVertex {
                    point: self.far_point,
                    sheets: BTreeSet::from([self.far]),
                    tolerance: self.tolerance,
                },
                LocalCornerVertex {
                    point: self.near_point,
                    sheets: BTreeSet::from([self.near, self.far]),
                    tolerance: self.tolerance,
                },
            ],
            graph_edges: Vec::new(),
        }
    }
}

/// Where a lamina corner's two rails meet the shared mitre (convention α): at one point, the
/// corner's one vertex on both faces, or at two, a [`CornerSplit`].
#[derive(Debug, Clone)]
pub(super) enum CornerMeet {
    /// Both rails cross the mitre at one point (within the sheets' tolerances): the corner's
    /// vertex is there, not where the input vertex projects onto the mitre (which is the
    /// crossing only where the free edges are square to the sharp edge).
    Joined {
        /// The faces' sheets.
        sheets: [SheetId; 2],
        /// The point, the middle of the two crossings.
        point: Point3,
        /// Covers both crossings and the rails.
        tolerance: f64,
    },
    /// The rails cross the mitre at two points.
    Split(CornerSplit),
}

impl CornerMeet {
    /// The corner's vertices: [`CornerSplit::solution`], or the one vertex on both faces.
    pub fn solution(&self) -> VertexSolution {
        match self {
            Self::Joined {
                sheets: [f, g],
                point,
                tolerance,
            } => VertexSolution {
                vertices: vec![LocalCornerVertex {
                    point: *point,
                    sheets: BTreeSet::from([*f, *g]),
                    tolerance: *tolerance,
                }],
                graph_edges: Vec::new(),
            },
            Self::Split(split) => split.solution(),
        }
    }

    /// The split, where the rails cross the mitre at two points.
    pub const fn split(&self) -> Option<&CornerSplit> {
        match self {
            Self::Joined { .. } => None,
            Self::Split(split) => Some(split),
        }
    }
}

/// Index of the far vertex in [`CornerSplit::solution`].
pub(super) const FAR_VERTEX: usize = 0;
/// Index of the near vertex in [`CornerSplit::solution`].
pub(super) const NEAR_VERTEX: usize = 1;

/// The rail ends of every step wall at each corner key.
fn rail_ends_by_corner(step_walls: &[PendingStepWall]) -> BTreeMap<CornerKey, Vec<RailEnd>> {
    let mut out: BTreeMap<CornerKey, Vec<RailEnd>> = BTreeMap::new();
    for (wall, sw) in step_walls.iter().enumerate() {
        for (key, sheet, a_side, start) in [
            (sw.va_start_key, sw.sheet_a, true, true),
            (sw.va_end_key, sw.sheet_a, true, false),
            (sw.vb_start_key, sw.sheet_b, false, true),
            (sw.vb_end_key, sw.sheet_b, false, false),
        ] {
            out.entry(key).or_default().push(RailEnd {
                sheet,
                wall,
                a_side,
                start,
            });
        }
    }
    out
}

/// The lamina corners of a thicken: corner keys holding exactly two sheets, one sharp (or
/// across-spine) mitre between them, and exactly one rail end of each.
pub(super) fn find_lamina_corners(
    vertex_sheets: &BTreeMap<CornerKey, BTreeSet<SheetId>>,
    corner_shared_edges: &BTreeMap<CornerKey, Vec<usize>>,
    shared_edges: &[PendingSharedEdge],
    step_walls: &[PendingStepWall],
) -> BTreeMap<CornerKey, LaminaCorner> {
    let rail_ends = rail_ends_by_corner(step_walls);
    let mut out = BTreeMap::new();
    for (key, sheets) in vertex_sheets {
        let mut ids = sheets.iter().copied();
        let (Some(f), Some(g), None) = (ids.next(), ids.next(), ids.next()) else {
            continue;
        };
        let Some(&[shared_edge]) = corner_shared_edges.get(key).map(Vec::as_slice) else {
            continue;
        };
        let Some(se) = shared_edges.get(shared_edge) else {
            continue;
        };
        let joins = (se.sheet_a == f && se.sheet_b == g) || (se.sheet_a == g && se.sheet_b == f);
        // A closed mitre (both ends at this corner) has no interior side to order the rails'
        // crossings by: the vertex graph solves it as before.
        if !joins
            || !matches!(se.kind, MitreKind::Sharp | MitreKind::AcrossSpine)
            || se.v_start_key == se.v_end_key
        {
            continue;
        }
        let Some(&[r0, r1]) = rail_ends.get(key).map(Vec::as_slice) else {
            continue;
        };
        let rails = if r0.sheet == f && r1.sheet == g {
            [r0, r1]
        } else if r0.sheet == g && r1.sheet == f {
            [r1, r0]
        } else {
            continue;
        };
        let [first, second] = rails;
        if first.wall == second.wall {
            continue;
        }
        out.insert(*key, LaminaCorner { rails, shared_edge });
    }
    out
}

fn rail_of(sw: &PendingStepWall, a_side: bool) -> (&Curve, Extent1d, f64) {
    if a_side {
        (&sw.rail_a_curve, sw.rail_a_ivl, sw.rail_a_tol)
    } else {
        (&sw.rail_b_curve, sw.rail_b_ivl, sw.rail_b_tol)
    }
}

/// Where each face's rail meets the shared mitre at a lamina corner, and, when the two points
/// differ, the corner's split (module docs).
///
/// Returns [`CornerMeet::Joined`] where the two crossings agree within the sheets'
/// tolerances, and `None` where a rail does not reach the other sheet within its extension,
/// no one mitre branch holds both crossings, or a solve fails: the corner is then solved by
/// the vertex graph as before. The crossings are ordered along the branch from the input
/// vertex's projection towards the mitre's interior (its offset midpoint's side); the one
/// further in is the near point.
///
/// # Errors
///
/// Propagates kernel cancellation only: any other failure of the solves falls back (`None`).
pub(super) fn split_lamina_corner(
    k: &Kernel,
    corner: &LaminaCorner,
    sheets: &[PreparedSheet],
    step_walls: &[PendingStepWall],
    shared_edges: &[PendingSharedEdge],
    orig_pt: Point3,
    tol: f64,
) -> Result<Option<CornerMeet>> {
    match meet_lamina_corner(k, corner, sheets, step_walls, shared_edges, orig_pt, tol) {
        Err(e) if !e.is_cancelled() => Ok(None),
        other => other,
    }
}

/// [`split_lamina_corner`], every failure propagated.
fn meet_lamina_corner(
    k: &Kernel,
    corner: &LaminaCorner,
    sheets: &[PreparedSheet],
    step_walls: &[PendingStepWall],
    shared_edges: &[PendingSharedEdge],
    orig_pt: Point3,
    tol: f64,
) -> Result<Option<CornerMeet>> {
    k.check_cancelled(OP)?;
    let [rf, rg] = corner.rails;
    let (Some(sheet_f), Some(sheet_g), Some(wall_f), Some(wall_g), Some(se)) = (
        sheets.get(rf.sheet.0),
        sheets.get(rg.sheet.0),
        step_walls.get(rf.wall),
        step_walls.get(rg.wall),
        shared_edges.get(corner.shared_edge),
    ) else {
        return Ok(None);
    };

    // A seed for the rails' crossings: the original vertex's nearest point on the mitre.
    let mut seed: Option<(Point3, f64)> = None;
    for (c, ivl) in &se.candidates {
        let (_, p, d) = closest_param_on_curve(k, c, *ivl, orig_pt, tol)?;
        if seed.is_none_or(|(_, bd)| d < bd) {
            seed = Some((p, d));
        }
    }
    let Some((guess, _)) = seed else {
        return Ok(None);
    };

    let (rail_f, rail_f_ivl, rail_f_tol) = rail_of(wall_f, rf.a_side);
    let (rail_g, rail_g_ivl, rail_g_tol) = rail_of(wall_g, rg.a_side);
    let Some(p_f) = intersect_curve_with_sheet(k, rail_f, rail_f_ivl, sheet_g, guess, tol)? else {
        return Ok(None);
    };
    let Some(p_g) = intersect_curve_with_sheet(k, rail_g, rail_g_ivl, sheet_f, guess, tol)? else {
        return Ok(None);
    };

    // Crossings closer than this join at one vertex whose tolerance covers both, rather than
    // split off a sliver of a corner step a few tolerances wide.
    let sheet_tol = sheet_f.tolerance.max(sheet_g.tolerance);
    let merge_tol = sheet_tol + tol * 100.0;
    let tolerance = (sheet_tol + tol * 10.0)
        .max(rail_f_tol)
        .max(rail_g_tol)
        .max(tol);
    let gap = p_f.distance(p_g);
    if gap <= merge_tol {
        let mid = Point3::new(
            (p_f.x + p_g.x) / 2.0,
            (p_f.y + p_g.y) / 2.0,
            (p_f.z + p_g.z) / 2.0,
        );
        return Ok(Some(CornerMeet::Joined {
            sheets: [rf.sheet, rg.sheet],
            point: mid,
            tolerance: tolerance.max(gap / 2.0 + tol),
        }));
    }

    // The branch holding both crossings (nearest the offset midpoint among several).
    let on_mitre = se.edge_tol.max(sheet_tol) + tol * 20.0;
    let Some((mitre_c, mitre_ivl)) = select_curve_for_endpoints(
        k,
        &se.candidates,
        p_f,
        p_g,
        se.expected_mid,
        on_mitre / 10.0,
    )?
    else {
        return Ok(None);
    };
    let mitre_ivl = *mitre_ivl;
    // Order the crossings from the input vertex's projection towards the interior.
    let (t_f, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, p_f, tol)?;
    let (t_g, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, p_g, tol)?;
    let (t_0, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, guess, tol)?;
    let (t_mid, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, se.expected_mid, tol)?;
    let inward = t_mid - t_0;
    if inward.abs() <= f64::EPSILON {
        return Ok(None);
    }
    let (in_f, in_g) = ((t_f - t_0) * inward, (t_g - t_0) * inward);
    let (near, far, near_point, far_point) = if in_f > in_g {
        (rf.sheet, rg.sheet, p_f, p_g)
    } else {
        (rg.sheet, rf.sheet, p_g, p_f)
    };

    let (segment, segment_ivl) = trim_curve_between_points(
        k,
        mitre_c,
        mitre_ivl,
        near_point,
        far_point,
        None,
        se.edge_tol.max(tol),
    )?;
    Ok(Some(CornerMeet::Split(CornerSplit {
        near,
        far,
        near_point,
        far_point,
        tolerance,
        segment,
        segment_ivl,
        segment_tol: se.edge_tol.max(tol),
    })))
}

/// A free mitre segment allocated for a split corner.
#[derive(Debug, Clone, Copy)]
pub(super) struct SplitSegment {
    /// The segment's edge (from the near vertex to the far vertex).
    pub edge: MitreEdgeId,
    /// The far face, the segment's other sheet besides the corner step.
    pub far: SheetId,
}

/// The ruling at one end of a step wall, as the wall uses it, and the wall's corners there.
#[derive(Debug, Clone, Copy)]
pub(super) struct WallEndRuling {
    /// The ruling, in the direction the wall's loop takes it.
    pub used: OrientedEdge,
    /// The wall's corner on its `a` rail.
    pub a_vertex: MitreVertexId,
    /// The wall's corner on its `b` rail.
    pub b_vertex: MitreVertexId,
}

fn defect(why: &'static str) -> solidcore_kernel::error::SolidError {
    failed(OffsetFailure::Defect { why })
}

/// The pair `(u, v)` smaller first: a free segment's key.
pub(super) fn ordered(u: MitreVertexId, v: MitreVertexId) -> (MitreVertexId, MitreVertexId) {
    if u < v {
        (u, v)
    } else {
        (v, u)
    }
}

/// The free segment from `from` to `to`, as the corner step takes it, registering the
/// opposite traversal as the far face's splice.
fn take_segment(
    segments: &BTreeMap<(MitreVertexId, MitreVertexId), SplitSegment>,
    edges: &BTreeMap<MitreEdgeId, MitreEdge>,
    splices: &mut SheetSpliceAdj,
    from: MitreVertexId,
    to: MitreVertexId,
) -> Result<OrientedEdge> {
    let seg = segments
        .get(&ordered(from, to))
        .ok_or_else(|| defect("a split lamina corner has no free mitre segment"))?;
    let edge = edges
        .get(&seg.edge)
        .ok_or_else(|| defect("a lamina corner's free mitre segment was not built"))?;
    let direction = if edge.start == from {
        EdgeDirection::Forward
    } else {
        EdgeDirection::Reversed
    };
    let taken = OrientedEdge {
        edge: seg.edge,
        direction,
    };
    add_sheet_splice(
        splices,
        seg.far,
        to,
        from,
        OrientedEdge {
            edge: seg.edge,
            direction: direction.flip(),
        },
    );
    Ok(taken)
}

/// One side of the corner step, from the first wall's corner to the second's.
fn step_side(
    k: &Kernel,
    edges: &BTreeMap<MitreEdgeId, MitreEdge>,
    segments: &BTreeMap<(MitreVertexId, MitreVertexId), SplitSegment>,
    points: &[Point3],
    from: MitreVertexId,
    to: MitreVertexId,
) -> Result<CornerStepRail> {
    if from == to {
        let p = points
            .get(from.0)
            .copied()
            .ok_or_else(|| defect("a lamina corner vertex is missing"))?;
        return Ok(CornerStepRail::Apex(p));
    }
    let edge = segments
        .get(&ordered(from, to))
        .and_then(|s| edges.get(&s.edge))
        .ok_or_else(|| defect("a split lamina corner has no free mitre segment"))?;
    let (curve, interval) =
        orient_trimmed_curve(k, edge.curve_3d.clone(), edge.interval, edge.start != from)?;
    Ok(CornerStepRail::Segment { curve, interval })
}

/// The corner step sheets closing `Σ` at every split lamina corner (module docs).
///
/// For each pair of wall ends meeting at a lamina corner whose walls no longer share their end
/// ruling, the step's loop takes each ruling the other way from its wall and the free
/// segments between the walls' corners on each side that split; each free segment's far face
/// is given the opposite traversal as its splice, and the rulings' uses are counted so they
/// are not taken for unbalanced rulings. `first_id` is the id of the first step sheet.
///
/// # Errors
///
/// [`OffsetFailure::Defect`] when a wall end's ruling or a free segment is missing, or the
/// walls' rulings do not chain into one loop; propagates surface construction, evaluation or
/// cancellation errors.
pub(super) fn build_corner_steps(
    k: &Kernel,
    corners: &BTreeMap<CornerKey, LaminaCorner>,
    wall_end_rulings: &BTreeMap<(usize, bool), WallEndRuling>,
    segments: &BTreeMap<(MitreVertexId, MitreVertexId), SplitSegment>,
    edges: &BTreeMap<MitreEdgeId, MitreEdge>,
    points: &[Point3],
    ruling_uses: &mut BTreeMap<MitreEdgeId, (usize, usize)>,
    splices: &mut SheetSpliceAdj,
    first_id: usize,
    tol: f64,
) -> Result<Vec<TrimmedSheet>> {
    // One step per pair of wall ends: the corner's two sides (top and bottom) name the same.
    let mut pairs: BTreeMap<((usize, bool), (usize, bool)), CornerKey> = BTreeMap::new();
    for (key, corner) in corners {
        let [a, b] = corner.rails;
        let (e1, e2) = if a.wall_end() < b.wall_end() {
            (a.wall_end(), b.wall_end())
        } else {
            (b.wall_end(), a.wall_end())
        };
        pairs.entry((e1, e2)).or_insert(*key);
    }

    let mut out = Vec::new();
    for ((e1, e2), key) in pairs {
        k.check_cancelled(OP)?;
        let (Some(r1), Some(r2)) = (wall_end_rulings.get(&e1), wall_end_rulings.get(&e2)) else {
            return Err(defect("a lamina corner's wall has no end ruling"));
        };
        if r1.used.edge == r2.used.edge {
            continue;
        }
        let edge1 = edges
            .get(&r1.used.edge)
            .ok_or_else(|| defect("a lamina corner's wall ruling was not built"))?;
        let edge2 = edges
            .get(&r2.used.edge)
            .ok_or_else(|| defect("a lamina corner's wall ruling was not built"))?;

        // The loop: ruling 1 the other way, the segment across its far side, ruling 2 the
        // other way, the segment back across the near side.
        let back1 = OrientedEdge {
            edge: r1.used.edge,
            direction: r1.used.direction.flip(),
        };
        let back2 = OrientedEdge {
            edge: r2.used.edge,
            direction: r2.used.direction.flip(),
        };
        let (start, at) = edge1.ends(back1.direction);
        let at_is_a = at == r1.a_vertex;
        let across = if at_is_a { r2.a_vertex } else { r2.b_vertex };
        let mut loop_edges = vec![back1];
        if at != across {
            loop_edges.push(take_segment(segments, edges, splices, at, across)?);
        }
        let (from2, to2) = edge2.ends(back2.direction);
        if from2 != across {
            return Err(defect(
                "a lamina corner's wall rulings do not chain into one step loop",
            ));
        }
        loop_edges.push(back2);
        if to2 != start {
            loop_edges.push(take_segment(segments, edges, splices, to2, start)?);
        }
        for oe in [back1, back2] {
            let entry = ruling_uses.entry(oe.edge).or_insert((0, 0));
            match oe.direction {
                EdgeDirection::Forward => entry.0 += 1,
                EdgeDirection::Reversed => entry.1 += 1,
            }
        }

        // The surface: ruled between the `a` side and the `b` side, each from wall 1's corner
        // to wall 2's, so its boundary rulings are the walls' own.
        let side_a = step_side(k, edges, segments, points, r1.a_vertex, r2.a_vertex)?;
        let side_b = step_side(k, edges, segments, points, r1.b_vertex, r2.b_vertex)?;
        let surface = build_corner_step_surface(k, &side_a, &side_b, tol)?;
        let uv_domain = surface.natural_uv_domain_with_nurb(k)?;

        // Outward: the loop runs counter-clockwise seen from outside (as a step wall's does).
        let mut samples: Vec<Point3> = Vec::new();
        for oe in &loop_edges {
            let e = edges
                .get(&oe.edge)
                .ok_or_else(|| defect("a lamina corner step edge was not built"))?;
            let (f0, f1) = match oe.direction {
                EdgeDirection::Forward => (0.0, 0.5),
                EdgeDirection::Reversed => (1.0, 0.5),
            };
            samples.push(e.curve_3d.evaluate_point(k, e.interval.evaluate(f0))?);
            samples.push(e.curve_3d.evaluate_point(k, e.interval.evaluate(f1))?);
        }
        let loop_normal = newell_normal(&samples);
        let centroid = centroid(&samples);
        let surf_n = surface_normal_near(k, &surface, &uv_domain, centroid, tol)?;
        let outward_reversed = surf_n.dot(loop_normal) < 0.0;
        let tolerance = if matches!(surface.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)) {
            0.0
        } else {
            tol
        };

        out.push(TrimmedSheet {
            id: SheetId(first_id + out.len()),
            role: SheetRole::CornerStep { vertex: key.vertex },
            surface,
            uv_domain,
            tolerance,
            outward_reversed,
            loops: vec![MitreLoop {
                edges: loop_edges,
                is_outer: true,
            }],
        });
    }
    Ok(out)
}

/// The Newell normal of the polygon `points`, summed about its centroid so a polygon far
/// from the origin loses no digits to cancellation.
fn newell_normal(points: &[Point3]) -> Vec3 {
    let c = centroid(points);
    let mut n = Vec3::new(0.0, 0.0, 0.0);
    for (i, p) in points.iter().enumerate() {
        let Some(q) = points.get(i + 1).or_else(|| points.first()) else {
            continue;
        };
        let (px, py, pz) = (p.x - c.x, p.y - c.y, p.z - c.z);
        let (qx, qy, qz) = (q.x - c.x, q.y - c.y, q.z - c.z);
        n.x += (py - qy) * (pz + qz);
        n.y += (pz - qz) * (px + qx);
        n.z += (px - qx) * (py + qy);
    }
    n
}

fn centroid(points: &[Point3]) -> Point3 {
    let count = points.len().max(1) as f64;
    let (x, y, z) = points
        .iter()
        .fold((0.0, 0.0, 0.0), |(x, y, z), p| (x + p.x, y + p.y, z + p.z));
    Point3::new(x / count, y / count, z / count)
}
