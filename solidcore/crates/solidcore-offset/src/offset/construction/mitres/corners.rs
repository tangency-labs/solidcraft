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
//!   splits too): a plane where it is proved one, else the exact ruled surface (a cone over
//!   the segment from the other side's corner where that side does not split);
//! - where the far face differs between the two sides (a thicken across `0`), the two walls'
//!   end rulings cross ([`ruling_crossing`]): each is split there, and each side has its own
//!   triangular step between its free segment and the crossing, so no step is a bow tie.
//!
//! Each face's offset is thereby its exact offset bounded by its own rail and the mitre;
//! nothing is moved off a sheet or a rail.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#32027).

use solidcore_kernel::sort::btree_set_from;
use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::curve::curve::Curve;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::Result;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::surface::surface::p2::Surface;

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
    const fn wall_end(self) -> WallEnd {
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
                    sheets: btree_set_from([self.far]),
                    tolerance: self.tolerance,
                },
                LocalCornerVertex {
                    point: self.near_point,
                    sheets: btree_set_from([self.near, self.far]),
                    tolerance: self.tolerance,
                },
            ],
            graph_edges: Vec::new(),
        }
    }
}

/// A step wall's end: the wall's index and whether it is the wall's start.
pub(super) type WallEnd = (usize, bool);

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
    Split(Box<CornerSplit>),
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
                    sheets: btree_set_from([*f, *g]),
                    tolerance: *tolerance,
                }],
                graph_edges: Vec::new(),
            },
            Self::Split(split) => split.solution(),
        }
    }

    /// The split, where the rails cross the mitre at two points.
    pub fn split(&self) -> Option<&CornerSplit> {
        match self {
            Self::Joined { .. } => None,
            Self::Split(split) => Some(split.as_ref()),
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
/// Returns [`CornerMeet::Joined`] where the two crossings are within `2 tol` of each other,
/// else [`CornerMeet::Split`]. The crossings are ordered along the branch from the input
/// vertex's projection towards the mitre's interior (its offset midpoint's side); the one
/// further in is the near point.
///
/// Where the corner cannot be solved so, the inner `Err` names why, and the caller solves the
/// corner by the vertex graph, the construction's path before the convention (main's result),
/// recording the cause ([`super::VertexGraphCorner`]):
///
/// - [`OffsetFailure::FacesApart`] naming the other face where a face's rail does not meet
///   that face's offset within its extension (no crossing, or the one found is not on the
///   offset within tolerance);
/// - [`OffsetFailure::NotCertified`] naming the first face where no one mitre branch holds both
///   crossings, or the crossings cannot be ordered along it (the mitre's midpoint projects onto
///   the vertex's own projection);
/// - [`OffsetFailure::Defect`] where the corner's sheets, walls or mitre curves are missing.
///
/// # Errors
///
/// Kernel cancellation and the solves' errors.
pub(super) fn split_lamina_corner(
    k: &Kernel,
    corner: &LaminaCorner,
    sheets: &[PreparedSheet],
    step_walls: &[PendingStepWall],
    shared_edges: &[PendingSharedEdge],
    orig_pt: Point3,
    tol: f64,
) -> Result<std::result::Result<CornerMeet, OffsetFailure>> {
    k.check_cancelled(OP)?;
    let [rf, rg] = corner.rails;
    let (Some(sheet_f), Some(sheet_g), Some(wall_f), Some(wall_g), Some(se)) = (
        sheets.get(rf.sheet.0),
        sheets.get(rg.sheet.0),
        step_walls.get(rf.wall),
        step_walls.get(rg.wall),
        shared_edges.get(corner.shared_edge),
    ) else {
        return Ok(Err(OffsetFailure::Defect {
            why: "a lamina corner's sheet, wall or mitre is missing",
        }));
    };
    let not_certified = OffsetFailure::NotCertified {
        face: sheet_f.source_face,
        distance: sheet_f.displacement,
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
        return Ok(Err(OffsetFailure::Defect {
            why: "a lamina corner's mitre has no curve",
        }));
    };

    let (rail_f, rail_f_ivl, rail_f_tol) = rail_of(wall_f, rf.a_side);
    let (rail_g, rail_g_ivl, rail_g_tol) = rail_of(wall_g, rg.a_side);
    let Some(p_f) = intersect_curve_with_sheet(k, rail_f, rail_f_ivl, sheet_g, guess, tol)? else {
        return Ok(Err(OffsetFailure::FacesApart {
            face: sheet_g.source_face,
        }));
    };
    let Some(p_g) = intersect_curve_with_sheet(k, rail_g, rail_g_ivl, sheet_f, guess, tol)? else {
        return Ok(Err(OffsetFailure::FacesApart {
            face: sheet_f.source_face,
        }));
    };

    // Crossings within `2 tol` join at their middle: it is then within `tol` of each, so each
    // wall's end ruling from it stays within its own tolerance `tol` of its wall, as the
    // closedness check asks. Further apart, the corner splits.
    let sheet_tol = sheet_f.tolerance.max(sheet_g.tolerance);
    let merge_tol = 2.0 * tol;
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
        return Ok(Ok(CornerMeet::Joined {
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
        return Ok(Err(not_certified));
    };
    let mitre_ivl = *mitre_ivl;
    // Order the crossings from the input vertex's projection towards the interior.
    let (t_f, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, p_f, tol)?;
    let (t_g, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, p_g, tol)?;
    let (t_0, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, guess, tol)?;
    let (t_mid, _, _) = closest_param_on_curve(k, mitre_c, mitre_ivl, se.expected_mid, tol)?;
    let inward = t_mid - t_0;
    if inward.abs() <= f64::EPSILON {
        return Ok(Err(not_certified));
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
    Ok(Ok(CornerMeet::Split(Box::new(CornerSplit {
        near,
        far,
        near_point,
        far_point,
        tolerance,
        segment,
        segment_ivl,
        segment_tol: se.edge_tol.max(tol),
    }))))
}

/// A free mitre segment allocated for a split corner.
#[derive(Debug, Clone, Copy)]
pub(super) struct SplitSegment {
    /// The segment's edge (from the near vertex to the far vertex).
    pub edge: MitreEdgeId,
    /// The far face, the segment's other sheet besides the corner step.
    pub far: SheetId,
}

/// A step wall's end ruling at a lamina corner, as the wall's loop takes it: one edge, or two
/// meeting where it crosses the other wall's end ruling ([`ruling_crossing`]).
#[derive(Debug, Clone, Copy)]
pub(super) enum RulingPieces {
    /// The whole ruling.
    Whole(OrientedEdge),
    /// The ruling split at `vertex`: `a_part` between it and the wall's `a` corner, `b_part`
    /// between it and the `b` corner.
    Crossed {
        /// The crossing.
        vertex: MitreVertexId,
        /// The piece ending at the wall's `a` corner.
        a_part: OrientedEdge,
        /// The piece ending at the wall's `b` corner.
        b_part: OrientedEdge,
    },
}

/// The ruling at one end of a step wall, as the wall uses it, and the wall's corners there.
#[derive(Debug, Clone, Copy)]
pub(super) struct WallEndRuling {
    /// The ruling, in the direction the wall's loop takes it.
    pub used: RulingPieces,
    /// The wall's corner on its `a` rail.
    pub a_vertex: MitreVertexId,
    /// The wall's corner on its `b` rail.
    pub b_vertex: MitreVertexId,
}

/// The pairs of wall ends that meet at a lamina corner, each with one of its corner keys (the
/// corner's two sides name the same pair): one corner step, or two, per pair.
pub(super) fn step_pairs(
    corners: &BTreeMap<CornerKey, LaminaCorner>,
) -> BTreeMap<(WallEnd, WallEnd), CornerKey> {
    let mut pairs = BTreeMap::new();
    for (key, corner) in corners {
        let [a, b] = corner.rails;
        let (e1, e2) = if a.wall_end() < b.wall_end() {
            (a.wall_end(), b.wall_end())
        } else {
            (b.wall_end(), a.wall_end())
        };
        pairs.entry((e1, e2)).or_insert(*key);
    }
    pairs
}

/// Where two walls' end rulings at a lamina corner, the segments `a1 → b1` and `a2 → b2`, cross
/// inside both (within `2 tol`, each ruling's tolerance), with the distance between them
/// there; `None` where they meet only at an end or not at all.
///
/// They cross where the far face differs between the corner's two sides: a thicken from
/// `d1 < 0` to `d2 > 0` of an L whose free edges slant, where on one side one face reaches
/// further along the mitre and on the other side the other face does. Each wall's ruling then
/// runs from the near point on one side to the far point on the other, and the two pass
/// through each other (at the input vertex's own corner for planar faces). One corner step
/// over both would be a bow tie; split at the crossing, each side's step is a triangle.
pub(super) fn ruling_crossing(
    a1: Point3,
    b1: Point3,
    a2: Point3,
    b2: Point3,
    tol: f64,
) -> Option<(Point3, f64)> {
    let (d1, d2, r) = (b1 - a1, b2 - a2, a1 - a2);
    let (l1, l2) = (d1.dot(d1), d2.dot(d2));
    let (b, c, f) = (d1.dot(d2), d1.dot(r), d2.dot(r));
    let denom = l1 * l2 - b * b;
    if l1 <= tol * tol || l2 <= tol * tol || denom <= f64::EPSILON * l1 * l2 {
        return None;
    }
    let s = (b * f - c * l2) / denom;
    let t = (l1 * f - b * c) / denom;
    // Inside both: further than `tol` from every end.
    let (m1, m2) = (tol / l1.sqrt(), tol / l2.sqrt());
    if s <= m1 || s >= 1.0 - m1 || t <= m2 || t >= 1.0 - m2 {
        return None;
    }
    let p1 = a1 + d1 * s;
    let p2 = a2 + d2 * t;
    let gap = p1.distance(p2);
    if gap > 2.0 * tol {
        return None;
    }
    let mid = Point3::new(
        (p1.x + p2.x) / 2.0,
        (p1.y + p2.y) / 2.0,
        (p1.z + p2.z) / 2.0,
    );
    Some((mid, gap))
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
    Ok(CornerStepRail::Segment {
        curve: Box::new(curve),
        interval,
    })
}

/// The corner step sheets closing `Σ` at every split lamina corner (module docs).
///
/// For each pair of wall ends meeting at a lamina corner whose walls no longer share their end
/// ruling, the step's loop takes each ruling the other way from its wall and the free
/// segments between the walls' corners on each side that split. Where the rulings cross
/// (both split at one vertex, [`RulingPieces::Crossed`]), each side has its own triangle: the
/// two rulings' pieces on that side and its free segment. Each free segment's far face is
/// given the opposite traversal as its splice, and the rulings' uses are counted so they are
/// not taken for unbalanced rulings. `first_id` is the id of the first step sheet.
///
/// # Errors
///
/// [`OffsetFailure::Defect`] when a wall end's ruling or a free segment is missing, the
/// walls' rulings do not chain into a loop, or only one of them is split at a crossing;
/// propagates surface construction, evaluation or cancellation errors.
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
    let mut out = Vec::new();
    for ((e1, e2), key) in step_pairs(corners) {
        k.check_cancelled(OP)?;
        let (Some(r1), Some(r2)) = (wall_end_rulings.get(&e1), wall_end_rulings.get(&e2)) else {
            return Err(defect("a lamina corner's wall has no end ruling"));
        };
        let mut loops = Vec::new();
        match (r1.used, r2.used) {
            (RulingPieces::Whole(u1), RulingPieces::Whole(u2)) => {
                if u1.edge == u2.edge {
                    continue;
                }
                let loop_edges = whole_step_loop(edges, segments, splices, r1, u1, r2, u2)?;
                let side_a = step_side(k, edges, segments, points, r1.a_vertex, r2.a_vertex)?;
                let side_b = step_side(k, edges, segments, points, r1.b_vertex, r2.b_vertex)?;
                loops.push((loop_edges, side_a, side_b));
            }
            (
                RulingPieces::Crossed {
                    vertex: x1,
                    a_part: a1,
                    b_part: b1,
                },
                RulingPieces::Crossed {
                    vertex: x2,
                    a_part: a2,
                    b_part: b2,
                },
            ) if x1 == x2 => {
                let apex = points
                    .get(x1.0)
                    .copied()
                    .ok_or_else(|| defect("a lamina corner's ruling crossing is missing"))?;
                for (p1, c1, p2, c2) in [
                    (a1, r1.a_vertex, a2, r2.a_vertex),
                    (b1, r1.b_vertex, b2, r2.b_vertex),
                ] {
                    let loop_edges = crossed_step_loop(edges, segments, splices, x1, p1, p2)?;
                    let side = step_side(k, edges, segments, points, c1, c2)?;
                    loops.push((loop_edges, side, CornerStepRail::Apex(apex)));
                }
            }
            _ => {
                return Err(defect(
                    "a lamina corner's wall rulings do not cross at one point",
                ));
            }
        }

        for (loop_edges, side_one, side_two) in loops {
            for oe in &loop_edges {
                if let Some(entry) = ruling_uses.get_mut(&oe.edge) {
                    match oe.direction {
                        EdgeDirection::Forward => entry.0 += 1,
                        EdgeDirection::Reversed => entry.1 += 1,
                    }
                }
            }
            // The surface: ruled between the two sides, each from wall 1's corner to wall 2's
            // (or the crossing), so its boundary rulings are the walls' own.
            let surface = build_corner_step_surface(k, &side_one, &side_two, tol)?;
            let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
            let outward_reversed = step_outward_reversed(k, edges, &loop_edges, &surface, tol)?;
            out.push(TrimmedSheet {
                id: SheetId(first_id + out.len()),
                role: SheetRole::CornerStep { vertex: key.vertex },
                surface,
                uv_domain,
                // A plane is proved on the step's boundary rulings within `tol`, and the distance
                // from it is affine along each ruling between them; a ruled step is its own.
                tolerance: tol,
                outward_reversed,
                loops: vec![MitreLoop {
                    edges: loop_edges,
                    is_outer: true,
                }],
            });
        }
    }
    Ok(out)
}

/// A step's loop between two whole rulings: ruling 1 the other way, the segment across its
/// far side, ruling 2 the other way, the segment back across the near side.
fn whole_step_loop(
    edges: &BTreeMap<MitreEdgeId, MitreEdge>,
    segments: &BTreeMap<(MitreVertexId, MitreVertexId), SplitSegment>,
    splices: &mut SheetSpliceAdj,
    r1: &WallEndRuling,
    u1: OrientedEdge,
    r2: &WallEndRuling,
    u2: OrientedEdge,
) -> Result<Vec<OrientedEdge>> {
    let edge1 = edges
        .get(&u1.edge)
        .ok_or_else(|| defect("a lamina corner's wall ruling was not built"))?;
    let edge2 = edges
        .get(&u2.edge)
        .ok_or_else(|| defect("a lamina corner's wall ruling was not built"))?;
    let back1 = OrientedEdge {
        edge: u1.edge,
        direction: u1.direction.flip(),
    };
    let back2 = OrientedEdge {
        edge: u2.edge,
        direction: u2.direction.flip(),
    };
    let (start, at) = edge1.ends(back1.direction);
    let across = if at == r1.a_vertex {
        r2.a_vertex
    } else {
        r2.b_vertex
    };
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
    Ok(loop_edges)
}

/// One side's step where the two walls' end rulings cross at `x`: the triangle of the two
/// rulings' pieces on that side, each the other way from its wall, and the side's free
/// segment between them.
fn crossed_step_loop(
    edges: &BTreeMap<MitreEdgeId, MitreEdge>,
    segments: &BTreeMap<(MitreVertexId, MitreVertexId), SplitSegment>,
    splices: &mut SheetSpliceAdj,
    x: MitreVertexId,
    p1: OrientedEdge,
    p2: OrientedEdge,
) -> Result<Vec<OrientedEdge>> {
    let back = |p: OrientedEdge| -> Result<(OrientedEdge, MitreVertexId, MitreVertexId)> {
        let e = edges
            .get(&p.edge)
            .ok_or_else(|| defect("a lamina corner's wall ruling was not built"))?;
        let b = OrientedEdge {
            edge: p.edge,
            direction: p.direction.flip(),
        };
        let (from, to) = e.ends(b.direction);
        Ok((b, from, to))
    };
    let (b1, f1, t1) = back(p1)?;
    let (b2, f2, t2) = back(p2)?;
    // The piece leaving the crossing first, the one returning to it last.
    let ((first, leaves, corner_out), (last, corner_in, end)) = if f1 == x {
        ((b1, f1, t1), (b2, f2, t2))
    } else {
        ((b2, f2, t2), (b1, f1, t1))
    };
    if first.edge == last.edge || leaves != x || end != x {
        return Err(defect(
            "a lamina corner's crossed rulings do not chain into a step loop",
        ));
    }
    let mut loop_edges = vec![first];
    if corner_out != corner_in {
        loop_edges.push(take_segment(
            segments, edges, splices, corner_out, corner_in,
        )?);
    }
    loop_edges.push(last);
    Ok(loop_edges)
}

/// Whether a corner step's outward side (its loop counter-clockwise seen from outside, as a
/// step wall's) is against `surface`'s natural normal.
fn step_outward_reversed(
    k: &Kernel,
    edges: &BTreeMap<MitreEdgeId, MitreEdge>,
    loop_edges: &[OrientedEdge],
    surface: &Surface,
    tol: f64,
) -> Result<bool> {
    let mut samples: Vec<Point3> = Vec::new();
    for oe in loop_edges {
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
    let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    let surf_n = surface_normal_near(k, surface, &uv_domain, centroid(&samples), tol)?;
    Ok(surf_n.dot(loop_normal) < 0.0)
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
