//! Closed-profile detection.
//!
//! Non-construction lines and arcs form a planar graph (end points within a small tolerance are
//! merged). Dangling edges are pruned, then faces are traced with the "first clockwise turn"
//! rule, which yields every bounded region counter-clockwise. Circles are loops of their own.
//! A construction/centerline line joining two loose ends is tried as a closing side when
//! no profile was found at all (see `search`): a revolve half-section closes on its
//! centreline, and without that side the loop looks open. Linked curves never close.
//! A loop that lies inside another loop of a different connected component becomes a hole of
//! the innermost loop containing it, so a circle inside a rectangle gives two profiles: the
//! rectangle with a hole, and the disc.

use crate::drawn_twice::{Drawings, LeaveOut};
use cad_geom::det::DetMath;
use cad_geom::profile::{
    CubicCrossings, circle_crossings_on_cubic, clockwise_turn, close_cubic_part, cubic_crossing_candidate, cubic_crossings, cubic_on_chord,
    cubic_on_line, has_span,
};
use solidcraft_geom::prelude::*;
use std::collections::HashSet;
use std::f64::consts::{PI, TAU};
use std::sync::{Arc, OnceLock};

use cad_values::{Loop2, MAX_BEZIER_DEGREE, Region2, Seg2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::{Aabb2, Aabb3, Bvh, Ring};

use crate::model::{Curve, CurveKind, Sketch};
use crate::shape::{Shape, intersections, intersections_within};
use crate::union_find::{find, union};

const MERGE_TOL: f64 = 1e-6;
/// How near a curve an end must lie for the search to cut the curve there, and how near each
/// other the corners of its graph are one.
pub(crate) const NODE_TOL: f64 = MERGE_TOL * 10.0;
/// How far apart two drawings of one outline may be, mm: as thin as a region
/// [`with_slivers_between`] calls a hairline.
pub(crate) const APART: f64 = 0.005;
/// How far apart (mm) curve ends may be and still join into one corner of a profile. Two ends
/// within it join only when each is the other's unique nearest end, so a third end as near
/// leaves the gap open.
pub const ENDPOINT_JOIN_TOL: f64 = MERGE_TOL * 100.0;
/// How far apart (mm) the ends of a line and an arc, or of two arcs, may be and still join when
/// each end lies on the other curve. Where a curve meets an arc tangentially, a point held on
/// both by "point on curve" constraints is only fixed to about `sqrt(2 * radius * residual)`
/// along the tangent: the solver's 1e-9 mm residual leaves the two ends up to 2.2e-4 mm apart
/// on a 25 mm arc (#14256). Half of [`ISLAND_MARGIN`], so joined curves share an island.
const TANGENT_JOIN_TOL: f64 = ISLAND_MARGIN * 0.5;
/// How near (mm) an end must lie to another curve's line or circle to count as on it for
/// [`TANGENT_JOIN_TOL`]: well above the solver's residual, well below any visible gap.
const ON_CARRIER_TOL: f64 = MERGE_TOL * 0.1;
/// Maximum residual (mm) when refining the intersection of two exact segments.
const CROSSING_RESIDUAL: f64 = 1e-11;
/// How far apart (radians) the tangents of two curves leaving a corner may be and still count as
/// one direction, so that their curvature says which turns first. Curves the solver holds
/// tangent differ by about 1e-7 there.
pub const TANGENT_ANGLE_TOL: f64 = 1e-6;

/// Whether two pieces leaving one corner `angle` radians apart, with curvatures `dk` apart and
/// the shorter `reach` mm long, leave it the same way, so that curvature orders them: their
/// tangents are within [`TANGENT_ANGLE_TOL`], or the bend crosses them back within
/// [`TANGENT_JOIN_TOL`] of the corner and within both pieces. An end joined that far along a
/// tangent tilts an arc's tangent by about that over its radius (7e-6 rad for 1e-4 mm on a
/// radius of 15).
fn leave_same_way(angle: f64, dk: f64, reach: f64) -> bool {
    angle.abs() <= TANGENT_ANGLE_TOL.max(dk.abs() * reach.clamp(0.0, TANGENT_JOIN_TOL) * 0.5)
}

/// A piece's chord, the length [`leave_same_way`] gives the bend to cross back within.
fn chord(s: &Seg2) -> f64 {
    s.start().dist(s.end())
}

const MAX_EDGES: usize = 50_000;

/// One trimmed boundary piece of a profile loop, in the loop's direction of travel.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfilePiece {
    /// The sketch curve this piece lies on.
    pub curve: String,
    /// Start point in the sketch's plane (mm).
    pub start: Vec2,
    /// End point in the sketch's plane (mm).
    pub end: Vec2,
    /// Normalized parameter range `[t_start, t_end]` on the curve.
    ///
    /// Lines, arcs and conics run in `[0.0, 1.0]` along the curve's stored direction.
    /// Circles start at angle `0` (`center + [radius, 0]`) and run counter-clockwise to `1.0`.
    /// Ellipses and multi-span splines use `(segment + u) / segment_count`.
    /// Free-form curves without exact spans use arc-length fraction in `[0.0, 1.0]`.
    /// A piece crossing the seam of a closed curve continues past `1.0`; `t_start > t_end` means
    /// the loop traverses the curve backwards.
    pub params: [f64; 2],
}

/// Parameter interval on a source curve for one segment of a [`Loop2`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum LoopParamSpan {
    /// Normalized parameter interval `[t0, t1]` already in the loop's direction.
    Range([f64; 2]),
    /// Exact free-form span `(seg_index, seg_count, u0, u1)` in the loop's direction.
    Exact { seg_index: usize, seg_count: usize, u0: f64, u1: f64 },
}

/// Source curve span and parameter range for one segment in a [`Loop2`].
#[derive(Clone, Debug, PartialEq)]
struct LoopSegSource {
    curve: usize,
    id: String,
    /// Precomputed parameter interval in the loop's direction.
    /// `None` for analytic curves (line, arc, circle), derived directly from their shape.
    span: Option<LoopParamSpan>,
    /// Whether the source curve closes back onto its start point (periodic or geometrically closed).
    closed: bool,
}

impl LoopSegSource {
    fn reversed(&self) -> LoopSegSource {
        LoopSegSource {
            curve: self.curve,
            id: self.id.clone(),
            span: self.span.map(|span| match span {
                LoopParamSpan::Range([t0, t1]) => LoopParamSpan::Range([t1, t0]),
                LoopParamSpan::Exact { seg_index, seg_count, u0, u1 } => LoopParamSpan::Exact { seg_index, seg_count, u0: u1, u1: u0 },
            }),
            closed: self.closed,
        }
    }
}

/// A closed region usable by features, with the ids of the curves bounding it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub region: Region2,
    /// Curve ids of the outer loop.
    pub outer_curves: Vec<String>,
    /// For each piece of `outer_curves`, the other curves lying on it: a side drawn on a projected
    /// edge is named after the earlier curve, and a pick by the drawn curves still finds the
    /// profile ([`profile_by_curves`], #20503).
    #[serde(skip)]
    outer_alternates: Vec<Vec<String>>,
    /// The walk this profile was part of before joining a line and arc at a touch.
    #[serde(skip)]
    split_from: Option<Arc<SplitBoundary>>,
    /// Curve ids of each hole loop.
    pub hole_curves: Vec<Vec<String>>,
    /// One source per segment of `region.outer.segs`, in outer-loop order (CCW).
    #[serde(skip)]
    outer_seg_sources: Vec<LoopSegSource>,
    /// One source list per hole in `region.holes`, aligned with `region.holes[i].segs` (CW).
    #[serde(skip)]
    hole_seg_sources: Vec<Vec<LoopSegSource>>,
    pub area: f64,
    pub centroid: Vec2,
    // Computed before exact-segment restoration; never trusted from serialized input.
    #[serde(skip)]
    complete_outer: Option<Vec<String>>,
    #[serde(skip)]
    complete_holes: Option<Vec<Vec<String>>>,
    // [`Profile::contains`]'s outer box and sampled loops, made on first use from `region` (a
    // profile is made once and not edited): hovering asks every profile on each mouse move.
    #[serde(skip)]
    hull: OnceLock<Option<Aabb2>>,
    #[serde(skip)]
    outline: OnceLock<RegionOutline>,
    // Loop indices in Region2 order. The same test applies to a face
    // and to the hole it makes in the surrounding profile.
    #[serde(skip)]
    exact_loops: Vec<usize>,
    // The half-edge for each outer ID of a spline face, before restore_exact
    // joins adjacent spans. Only paired components need source edge counts.
    #[serde(skip)]
    outer_edges: Vec<(usize, usize)>,
    /// A bridge of a self-crossing spline joins this loop to the component
    /// that surrounds it. It is a separate pick but belongs to the same drawing.
    #[serde(skip)]
    pub joined_to_parent: bool,
    /// The search could not resolve the outer loop or a hole. A missing
    /// spline loop can leave a surrounding profile with no hole at all.
    #[serde(skip)]
    pub unresolved_boundary: bool,
}

impl Profile {
    /// Trimmed boundary pieces of the outer loop in counter-clockwise loop order.
    ///
    /// Returns `None` when source provenance is unavailable (for example after deserializing a
    /// saved `Profile` without rebuilding it from `sk`).
    pub fn outer_pieces(&self, sk: &Sketch) -> Option<Vec<ProfilePiece>> {
        loop_pieces(sk, &self.region.outer, &self.outer_seg_sources)
    }

    /// Trimmed boundary pieces of each hole loop in clockwise loop order (aligned with `hole_curves`).
    ///
    /// Returns `None` when source provenance is unavailable (for example after deserializing a
    /// saved `Profile` without rebuilding it from `sk`).
    pub fn hole_pieces(&self, sk: &Sketch) -> Option<Vec<Vec<ProfilePiece>>> {
        if self.hole_seg_sources.len() != self.region.holes.len() {
            return None;
        }
        self.region.holes.iter().zip(&self.hole_seg_sources).map(|(lp, srcs)| loop_pieces(sk, lp, srcs)).collect()
    }
    /// Whole source boundaries, certified by complete graph-piece coverage. Crossings that
    /// subdivide the boundary, missing spans and unknown sampled geometry cannot acquire it.
    /// Return `None` if an unresolved spline can change the boundary.
    pub fn whole_curve_boundaries(&self) -> Option<(Vec<String>, Vec<Vec<String>>)> {
        if self.unresolved_boundary {
            return None;
        }
        Some((self.complete_outer.clone()?, self.complete_holes.clone()?))
    }

    /// The hole identities of a saved boundary. A spline can consist
    /// entirely of chords in the original graph.
    pub fn source_holes(&self) -> Option<&[Vec<String>]> {
        if self.unresolved_boundary || !self.outer_alternates.iter().all(Vec::is_empty) {
            return None;
        }
        self.complete_holes.as_deref()
    }

    /// A crossing near an end can split one spline hole in two. Both
    /// loops must use the same two curves and have exact boundaries.
    pub fn split_spline_hole(&self, hole: &[String]) -> bool {
        hole.len() == 2
            && self.hole_curves.len() == 2
            && !self.unresolved_boundary
            && self.hole_curves.iter().enumerate().all(|(i, ids)| {
                self.exact_loops.contains(&(i + 1)) && ids.iter().all(|id| hole.contains(id)) && hole.iter().all(|id| ids.contains(id))
            })
    }

    /// Is the outer loop in a component with paired splines? A projection
    /// can leave a piece bounded entirely by lines in that component.
    pub fn has_exact_outer(&self) -> bool {
        self.exact_loops.first() == Some(&0)
    }

    /// Directions along the drawn curves of a counterclockwise face.
    /// A restored cubic can stand for several of these graph edges.
    pub fn outer_directions(&self) -> Option<impl Iterator<Item = (&str, bool)>> {
        if self.outer_edges.is_empty() || self.unresolved_boundary || !self.outer_alternates.iter().all(Vec::is_empty) {
            return None;
        }
        Some(self.outer_curves.iter().zip(&self.outer_edges).map(|(id, (h, _))| (id.as_str(), h.is_multiple_of(2))))
    }

    /// Do these faces together use each edge of the two splines once,
    /// in one direction? Each edge of a divider must occur on both faces,
    /// in opposite directions. A shared point or curve ID is not enough.
    pub fn covers_split_lens(pieces: &[&Self], boundary: &[String]) -> bool {
        if boundary.len() != 2 || pieces.is_empty() {
            return false;
        }
        let mut sides = [None, None];
        let mut dividers = HashSet::new();
        for piece in pieces {
            if piece.outer_edges.len() != piece.outer_curves.len() || piece.source_holes().is_none() {
                return false;
            }
            for (id, &(half, total)) in piece.outer_curves.iter().zip(&piece.outer_edges) {
                let Some(slot) = boundary.iter().position(|curve| curve == id).and_then(|i| sides.get_mut(i)) else {
                    if !dividers.remove(&(id, half ^ 1)) {
                        dividers.insert((id, half));
                    }
                    continue;
                };
                let forward = half.is_multiple_of(2);
                let (direction, left) = slot.get_or_insert((forward, total));
                if *direction != forward || *left == 0 {
                    return false;
                }
                *left -= 1;
            }
        }
        dividers.is_empty() && sides.iter().all(|side| matches!(side, Some((_, 0))))
    }

    /// The current region must have a resolved spline on the outer loop.
    /// The cut outer loop need not be a whole source.
    pub fn spline_boundary_holes(&self) -> Option<&[Vec<String>]> {
        if !self.has_exact_outer() || !self.region.outer.segs.iter().any(|s| matches!(s, Seg2::Cubic { .. })) {
            return None;
        }
        self.source_holes()
    }

    /// The whole source curves of the outer loop alone, certified as in
    /// [`Self::whole_curve_boundaries`], whether or not the holes are whole.
    pub fn whole_outer_curves(&self) -> Option<&[String]> {
        self.complete_outer.as_deref()
    }

    /// Complete hole boundaries, certified independently of the outer boundary's coverage.
    pub fn whole_hole_boundaries(&self) -> Option<&[Vec<String>]> {
        self.complete_holes.as_deref()
    }

    /// If the search cannot resolve the outer loop or a hole, the result is false for every point.
    /// With the geometry kernel, test the curves of all loops in a connected
    /// component with paired cubic splines. Use cached outlines for other loops.
    /// After deserialization, `unresolved_boundary` is false and `exact_loops` is empty. The test then uses
    /// cached outlines for all loops until the sketch is evaluated again.
    /// A point clearly outside the outer loop's box ([`hull_box`]) is answered without
    /// sampling anything, so the profiles away from the cursor cost a box test.
    pub fn contains(&self, p: Vec2) -> bool {
        !self.unresolved_boundary && self.encloses(p, false)
    }

    fn encloses(&self, p: Vec2, all_curves: bool) -> bool {
        if self.hull.get_or_init(|| hull_box(&self.region.outer)).is_some_and(|b| clearly_excludes(&b, p)) {
            return false;
        }
        if !all_curves && self.exact_loops.is_empty() {
            return self.outline.get_or_init(|| RegionOutline::new(&self.region)).contains(p);
        }
        self.region.loops().enumerate().all(|(i, lp)| self.loop_holds(i, lp, p, all_curves) == Some(i == 0))
    }

    fn loop_holds(&self, i: usize, lp: &Loop2, p: Vec2, all_curves: bool) -> Option<bool> {
        if all_curves || self.exact_loops.binary_search(&i).is_ok() {
            solidcraft_kernel::affine::loop_holds(lp, p)
        } else {
            self.outline.get_or_init(|| RegionOutline::new(&self.region)).loops.get(i).map(|lp| RegionOutline::holds(lp, p))
        }
    }

    /// Does a hole contain the point? Use the same boundaries as [`Self::contains`].
    pub fn hole_contains(&self, p: Vec2) -> bool {
        self.region.holes.iter().enumerate().any(|(i, hole)| self.loop_holds(i + 1, hole, p, false) == Some(true))
    }

    /// Test which drawn region owns this piece after a projection split it.
    /// When one spline of a pair is projected, the drawn region alone would
    /// test the other spline by its chords. Test both regions on their curves.
    /// Include unresolved pieces so selection can reject an incomplete group.
    pub fn drawn_region_test(&self) -> Option<impl Fn(&Profile) -> bool> {
        let exact = !self.exact_loops.is_empty();
        let probe =
            if exact { cad_geom::profile::interior_point_with(&self.region, |p| self.encloses(p, true))? } else { self.region.interior_point() };
        Some(move |owner: &Profile| owner.encloses(probe, exact))
    }

    /// Find a point for nesting and matching regions. For paired splines
    /// the point must also pass the test on the original curves.
    pub fn interior_probe(&self) -> Option<Vec2> {
        if self.exact_loops.is_empty() {
            return Some(self.region.interior_point());
        }
        cad_geom::profile::interior_point_with(&self.region, |p| self.contains(p))
    }

    /// Compare a face before and after a spline edit on the actual curves,
    /// even if the move has separated the tangents in one of the sketches.
    pub fn contains_probe_of(&self, other: &Self) -> bool {
        !self.unresolved_boundary
            && !other.unresolved_boundary
            && cad_geom::profile::interior_point_with(&other.region, |p| other.encloses(p, true)).is_some_and(|p| self.encloses(p, true))
    }

    /// A projected edge can divide the drawn profile. An edge that also
    /// lies on a drawn curve stays in the graph when the projection is removed.
    /// Hole loops store only their primary ids, so keep them as candidates.
    pub fn has_projected_edge(&self, projected: &std::collections::BTreeSet<&str>) -> bool {
        self.outer_curves.iter().enumerate().any(|(i, id)| {
            projected.contains(id.as_str()) && self.outer_alternates.get(i).into_iter().flatten().all(|other| projected.contains(other.as_str()))
        }) || self.hole_curves.iter().flatten().any(|id| projected.contains(id.as_str()))
    }

    /// All curve ids bounding the profile.
    pub fn curve_ids(&self) -> Vec<String> {
        let mut v = self.outer_curves.clone();
        for h in &self.hole_curves {
            v.extend(h.iter().cloned());
        }
        v
    }
}

struct Edge {
    seg: Seg2,
    u: usize,
    v: usize,
    id: String,
    /// A piece of an exact free-form segment: (curve, segment, piece, pieces).
    tag: Option<Piece>,
    coverage: Option<Piece>,
    /// A piece of a line, arc or circle (not one sampled from a free-form curve).
    analytic: bool,
    /// Other curves cut the shape it is a piece of: it does not reach from end to end of it.
    cut: bool,
    /// Index of the sketch curve the piece is part of.
    curve: usize,
    /// Precomputed normalized parameter interval `[t0, t1]` along the source curve for sampled
    /// free-form pieces (avoids rescanning and seam ambiguity). `None` for analytic curves.
    param_range: Option<[f64; 2]>,
}

/// A loop bounded in part by a chorded curve's chords, under this area (mm2) and thinner on
/// average (2 x area / perimeter, mm) than the chords' tolerance, is a sliver of the
/// chord fit, not a region of the drawing (see the loop tracing in `island_loops`).
const SLIVER_AREA: f64 = 1e-3;
const SLIVER_WIDTH: f64 = 1.5e-3;
/// A lobe of a traced loop (a stretch back to the node it left) thinner on average than this
/// (2 x area / perimeter, mm) has no width the solid can hold: its two sides lie within the
/// kernel's intersection tolerance (2e-5 mm), so a face bounded by the loop has two coincident
/// edges there and the kernel's check refuses it. An imported outline that folds back on itself
/// for a few micrometres leaves such a lobe (#22630).
const LOBE_WIDTH: f64 = 2e-5;

/// Do two circles lie within `tol` of each other all the way round?
fn same_circle(c: Vec2, r: f64, c2: Vec2, r2: f64, tol: f64) -> bool {
    c.dist(c2) + (r - r2).abs() <= tol
}

/// Whether a line piece and an arc piece between the same two nodes are one path: they stay within
/// twice `tol` of each other, and the turns at their two ends disagree on which side of the line
/// the arc runs.
///
/// A circle a few millionths above a line crosses it twice, some hundredths apart. The end of a
/// curve drawn to the touch between the two crossings lies on both and cuts both there. At that
/// node the arc runs along the line or down towards it, and at the crossing it lies above it, so
/// the turns at the two nodes disagree and the walk around the circle's region finds no way
/// through. Where both ends agree the arc bounds a region with the line, however thin: it leaves
/// the line at both, or is so flat that it runs along it at both.
fn touches_along(line: &Edge, arc: &Edge, tol: f64) -> bool {
    let Seg2::Line { a, b } = line.seg else { return false };
    let along = if line.u == arc.u { arc.seg } else { arc.seg.reversed() };
    let beside = |p: Vec2| side_of(&Shape::Line { a, b }, p).abs() <= 2.0 * tol;
    if line.u == line.v || ![along.start(), along.mid(), along.end()].into_iter().all(beside) {
        return false;
    }
    // How far the arc turns off the line at either end, towards the side it bows to.
    let bend = curvature(&along);
    let off = |from: Vec2, to: Vec2| ((to.angle() - from.angle() + PI).rem_euclid(TAU) - PI) * -bend.signum();
    let reach = chord(&along).min(chord(&line.seg));
    let bows = |angle: f64| angle > 0.0 && !leave_same_way(angle, bend, reach);
    bows(off(line.seg.start_tangent(), along.start_tangent())) != bows(off(along.end_tangent(), line.seg.end_tangent()))
}

/// Which edges stay in the graph: of pieces lying on top of each other between the same two
/// nodes (a side drawn onto a projected edge, which the solver puts there only up to round-off),
/// the first, so the earliest curve in sketch order names the shared edge, as when the pieces
/// lie exactly on each other. Kept both, they would bound a sliver of no area, and the
/// round-off in their directions would make the turns at their ends disagree, so the regions on
/// both sides would be lost (#635). Each piece left out is given as the kept piece it lies on, so
/// the curve it belongs to still bounds the regions beside it (#20503). A line and an arc that
/// touch along a piece are one only between the nodes `joins` allows ([`settled_overlaps`]), and
/// pieces of two free-form curves where `one_course` says so.
fn without_overlaps(
    edges: &[Edge],
    tol: f64,
    one_course: &impl Fn(&Edge, &Edge) -> bool,
    joins: impl Fn(usize, usize) -> bool,
) -> Vec<Option<usize>> {
    // Between the same nodes, two pieces of lines run along one path, and so do two pieces of
    // arcs or circles on one circle through the same middle (not the two halves of a circle). A
    // line and an arc do only where they touch ([`touches_along`]). A sampled chord can stand
    // for a line only when the original curve is straight.
    let same_path = |a: &Edge, b: &Edge| match (a.seg, b.seg) {
        (Seg2::Line { .. }, Seg2::Line { .. }) => (a.analytic && b.analytic) || one_course(a, b),
        (Seg2::Arc { center, radius, .. }, Seg2::Arc { center: c2, radius: r2, .. }) => {
            same_circle(center, radius, c2, r2, tol) && a.seg.mid().dist(b.seg.mid()) <= 2.0 * tol
        }
        (Seg2::Line { .. }, Seg2::Arc { .. }) => a.analytic && b.analytic && joins(a.u, a.v) && touches_along(a, b, tol),
        (Seg2::Arc { .. }, Seg2::Line { .. }) => a.analytic && b.analytic && joins(a.u, a.v) && touches_along(b, a, tol),
        _ => false,
    };
    let mut kept: std::collections::HashMap<(usize, usize), Vec<usize>> = std::collections::HashMap::new();
    edges
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let between = kept.entry((e.u.min(e.v), e.u.max(e.v))).or_default();
            let twin = between.iter().copied().find(|k| edges.get(*k).is_some_and(|f| same_path(f, e)));
            if twin.is_none() {
                between.push(i);
            }
            twin
        })
        .collect()
}

/// How many groups of touches [`settled_overlaps`] tries to join: with one bad touch among many,
/// about two for each halving. The touches left when it is reached stay apart.
const MAX_JOIN_TRIES: usize = 100;

/// [`without_overlaps`], where joining a line and an arc that touch along a piece takes no region
/// away: each region found with the two pieces apart is still there, whole or in parts.
///
/// The piece that stays stands for both, and that can lead the walk astray at its ends:
/// - A side that a second line starts on a hair before the touch is not cut there, so it runs past
///   that start. The second line's piece then leaves the touch along the side with nothing to tell
///   which is first, where the arc's bend had told.
/// - Next to a piece on one side of the touch, the rest of the circle leaves over the side, by
///   less than the join tolerance, before it bends under it. With the arc's piece gone it is
///   taken to lie over the side at that end and under it at the other.
///
/// So the touches are joined together where that loses nothing. Where it does, they are halved
/// until those that lose a region are found, and only these stay apart.
fn settled_overlaps(
    n: usize,
    edges: &[Edge],
    tol: f64,
    corners: Option<&[Vec2]>,
    one_course: &impl Fn(&Edge, &Edge) -> bool,
    next_edge: &impl Fn(usize, Seg2, &[usize]) -> Option<usize>,
) -> (Vec<Option<usize>>, Vec<Vec<usize>>) {
    let joined = without_overlaps(edges, tol, one_course, |_, _| true);
    let is_line = |e: &Edge| matches!(e.seg, Seg2::Line { .. });
    let touching: Vec<&Edge> = edges
        .iter()
        .zip(&joined)
        .filter(|(e, twin)| twin.and_then(|k| edges.get(k)).is_some_and(|k| is_line(k) != is_line(e)))
        .map(|(e, _)| e)
        .collect();
    if touching.is_empty() {
        return (joined, Vec::new());
    }
    // Pieces that meet at a node belong to one touch.
    let mut touch: Vec<usize> = (0..n).collect();
    for e in &touching {
        union(&mut touch, e.u, e.v);
    }
    let touch: Vec<usize> = (0..n).map(|node| find(&mut touch, node)).collect();
    let touch_at = |node: usize| touch.get(node).copied().unwrap_or(node);
    let mut touches: Vec<usize> = touching.iter().map(|e| touch_at(e.u)).collect();
    touches.sort_unstable();
    touches.dedup();

    // The regions as half-edges, each with its area and perimeter.
    let regions = |twins: &[Option<usize>]| -> Vec<(Vec<usize>, f64, f64)> {
        let mut alive: Vec<bool> = twins.iter().map(Option::is_none).collect();
        prune_dangling_edges(n, edges, &mut alive);
        closed_walks(n, edges, &alive, corners, next_edge, |_| {})
            .into_iter()
            .filter_map(|walk| {
                let segs: Vec<Seg2> = walk.iter().filter_map(|&h| half_edge(edges, h)).map(|(seg, _, _)| seg).collect();
                let area = area_about_start(&segs);
                let perimeter: f64 = segs.iter().map(Seg2::length).sum();
                bounds_a_region(area, perimeter).then_some((walk, area, perimeter))
            })
            .collect()
    };
    let mut twins = without_overlaps(edges, tol, one_course, |_, _| false);
    let apart = regions(&twins);
    // Whether a region is lost with `twins` left out: it is there where the regions on the same
    // side of its pieces make up its area. What is missing thinner than [`LOBE_WIDTH`], as where
    // an arc's piece gave way to the line's beside it, is no part of the drawing.
    let loses = |twins: &[Option<usize>]| -> bool {
        let found = regions(twins);
        let region_at: std::collections::HashMap<usize, usize> =
            found.iter().enumerate().flat_map(|(i, (walk, _, _))| walk.iter().map(move |&h| (h, i))).collect();
        // The half-edge that stands for `h`: of the piece it lies on, run the same way.
        let kept = |h: usize| -> usize {
            let Some(k) = twins.get(h / 2).copied().flatten() else { return h };
            let turned = edges.get(h / 2).map(|e| e.u) != edges.get(k).map(|e| e.u);
            2 * k + ((h % 2) ^ usize::from(turned))
        };
        apart.iter().any(|(walk, area, perimeter)| {
            let beside: std::collections::BTreeSet<usize> = walk.iter().filter_map(|&h| region_at.get(&kept(h)).copied()).collect();
            let there: f64 = beside.iter().filter_map(|&i| found.get(i)).map(|(_, area, _)| *area).sum();
            2.0 * (*area - there) >= LOBE_WIDTH * *perimeter
        })
    };
    let mut settled: HashSet<usize> = HashSet::new();
    let mut groups = vec![touches];
    for _ in 0..MAX_JOIN_TRIES {
        let Some(group) = groups.pop() else { break };
        let with_group = without_overlaps(edges, tol, one_course, |u, _| settled.contains(&touch_at(u)) || group.contains(&touch_at(u)));
        if !loses(&with_group) {
            settled.extend(group);
            twins = with_group;
        } else if group.len() > 1 {
            let (first, rest) = group.split_at(group.len() / 2);
            groups.extend([rest.to_vec(), first.to_vec()]);
        }
    }
    // Before a touch was joined, one walk could run around several of today's regions.
    // Keep just the walks that lost a piece at such a join.
    let changed =
        apart.into_iter().map(|(walk, ..)| walk).filter(|walk| walk.iter().any(|h| twins.get(h / 2).is_some_and(Option::is_some))).collect();
    (twins, changed)
}

#[derive(Debug)]
struct SplitBoundary {
    curves: Vec<String>,
    kept: Vec<bool>,
    pieces: usize,
}

impl SplitBoundary {
    fn matches(&self, ids: &[String]) -> bool {
        // Older designs kept the entire walk. Later ones (including 0.72.0) left
        // out its zero-area lobes, just as the profile search does today.
        self.curves == ids || self.curves.iter().zip(&self.kept).filter_map(|(id, &keep)| keep.then_some(id)).eq(ids)
    }
}

/// Record a split only when the new walks partition the old walk's surviving half-edges
/// exactly. The direction matters: the region across an edge does not belong to the pick.
fn record_splits(
    before: &[Vec<usize>],
    edges: &[Edge],
    twins: &[Option<usize>],
    ends: &CurveEndIndex<'_>,
    traced: &[(usize, Vec<usize>, bool)],
    loops: &mut [IslandLoop],
) {
    if before.is_empty() {
        return;
    }
    let owner: std::collections::HashMap<usize, usize> = before.iter().enumerate().flat_map(|(i, walk)| walk.iter().map(move |&h| (h, i))).collect();
    let mut pieces = vec![Vec::new(); before.len()];
    for (index, hs, _) in traced {
        if let Some(first) = hs.first().and_then(|h| owner.get(h))
            && hs.iter().all(|h| owner.get(h) == Some(first))
            && let Some(group) = pieces.get_mut(*first)
        {
            group.push((*index, hs.len()));
        }
    }
    for (walk, group) in before.iter().zip(pieces) {
        let surviving = walk.iter().filter(|&&h| twins.get(h / 2).is_some_and(Option::is_none)).count();
        if group.len() < 2 || group.iter().map(|(_, n)| n).sum::<usize>() != surviving {
            continue;
        }
        let (segs, nodes): (Vec<_>, Vec<_>) = walk.iter().filter_map(|&h| half_edge(edges, h)).map(|(seg, from, to)| (seg, (from, to))).unzip();
        let kept = without_lobes_of_no_area(&segs, &nodes, |q| ends.contains(q));
        let curves = walk.iter().filter_map(|h| edges.get(h / 2).map(|e| e.id.clone())).collect();
        let boundary = Arc::new(SplitBoundary { curves, kept, pieces: group.len() });
        for (index, _) in group {
            if let Some(piece) = loops.get_mut(index) {
                piece.split_from = Some(Arc::clone(&boundary));
            }
        }
    }
}

/// Half-edge `h`: `2e` runs edge `e` forward (u→v), `2e + 1` backward. Its piece run that way, and
/// the nodes it leaves and reaches.
fn half_edge(edges: &[Edge], h: usize) -> Option<(Seg2, usize, usize)> {
    let e = edges.get(h / 2)?;
    Some(if h.is_multiple_of(2) { (e.seg, e.u, e.v) } else { (e.seg.reversed(), e.v, e.u) })
}

/// Whether a loop of this area and perimeter bounds a region. A loop smaller than 1e-9 mm squared
/// is still a region where it is wider than the merge tolerance: a circle crossing a polygon's
/// sides a hair from a corner leaves a sliver of 5e-11 mm squared that is 3e-6 mm wide (#20992).
/// Only a loop thinner than that (round-off) is no region.
fn bounds_a_region(area: f64, perimeter: f64) -> bool {
    area > 1e-9 || (area > 0.0 && 2.0 * area / perimeter.max(1e-12) > MERGE_TOL)
}

/// The closed walks along the `alive` edges, as half-edges from the one each starts at: at each
/// node the first clockwise turn ([`first_turn_by`]), by how the half-edges run there.
/// A walk that does not come back to its start bounds nothing and is left out.
///
/// Given the `corners` (the place of each node), the turns where pieces of several free-form
/// curves meet and every piece there is straight go by the pieces as they are, not by the curves
/// they stand for ([`Turns::ByPieces`]). A piece cut at a crossing of two chords stands for no
/// exact part of its curve, so of two curves close together one would be turned to by its chord
/// and the other by its tangent, further apart than the curves are, and the walk would leave the
/// region it goes round (#38165). A piece runs from node to node there: it starts up to the
/// tolerance from its node, which between two curves that far apart is enough to turn the wrong
/// way.
fn closed_walks(
    n: usize,
    edges: &[Edge],
    alive: &[bool],
    corners: Option<&[Vec2]>,
    next_edge: &impl Fn(usize, Seg2, &[usize]) -> Option<usize>,
    mut on_failed: impl FnMut(usize),
) -> Vec<Vec<usize>> {
    let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ei, a) in alive.iter().enumerate() {
        if !*a {
            continue;
        }
        for h in [2 * ei, 2 * ei + 1] {
            if let Some((_, from, _)) = half_edge(edges, h)
                && let Some(o) = outgoing.get_mut(from)
            {
                o.push(h);
            }
        }
    }
    let from_node = |h: usize| -> Option<Seg2> {
        let (seg, from, to) = half_edge(edges, h)?;
        let ends = corners.and_then(|at| at.get(from).copied().zip(at.get(to).copied())).filter(|(a, b)| a.dist(*b) > MERGE_TOL);
        Some(match (seg, ends) {
            (Seg2::Line { .. }, Some((a, b))) => Seg2::Line { a, b },
            _ => seg,
        })
    };
    let by_chord: Vec<bool> = outgoing
        .iter()
        .take_while(|_| corners.is_some())
        .map(|hs| {
            let mut curves = hs.iter().filter_map(|h| edges.get(h / 2).and_then(|e| e.tag)).map(|t| t.0);
            let several = curves.next().is_some_and(|first| curves.any(|c| c != first));
            several && turns_are_clear(hs.iter().filter_map(|h| from_node(*h)))
        })
        .collect();
    let mut walks = Vec::new();
    let mut visited = vec![false; edges.len() * 2];
    for start in 0..edges.len() * 2 {
        if !alive.get(start / 2).copied().unwrap_or(false) || visited.get(start).copied().unwrap_or(true) {
            continue;
        }
        let mut walk: Vec<usize> = Vec::new();
        let mut h = start;
        let mut ok = true;
        for _ in 0..=edges.len() * 2 {
            if let Some(v) = visited.get_mut(h) {
                *v = true;
            }
            let Some((seg, _, to)) = half_edge(edges, h) else {
                ok = false;
                break;
            };
            walk.push(h);
            let hs = outgoing.get(to).map(Vec::as_slice).unwrap_or(&[]);
            let next = if by_chord.get(to).copied().unwrap_or(false) {
                let back = (-from_node(h).unwrap_or(seg).end_tangent()).angle();
                let twin = h ^ 1;
                let kt = from_node(twin).map(|ts| curvature(&ts)).unwrap_or(0.0);
                let leaving = hs.iter().filter(|&&o| o != twin).filter_map(|&o| from_node(o).map(|os| (os, o)));
                first_turn(back, kt, chord(&seg), leaving)
            } else {
                next_edge(h, seg, hs)
            };
            let Some(next) = next else {
                ok = false;
                break;
            };
            h = next;
            if h == start {
                break;
            }
            if visited.get(h).copied().unwrap_or(true) {
                ok = false;
                break;
            }
        }
        if ok && h == start {
            walks.push(walk);
        } else {
            on_failed(start);
        }
    }
    walks
}

/// Whether `walks` go round every region of the `alive` edges: along both sides of each edge, and
/// as many of them as a drawing in the plane has (Euler). A wrong turn joins two regions into one
/// walk or leaves a walk open, so there are fewer.
fn walks_every_region(n: usize, edges: &[Edge], alive: &[bool], walks: &[Vec<usize>]) -> bool {
    let mut group: Vec<usize> = (0..n).collect();
    let mut met = vec![false; n];
    let (mut count, mut corners, mut groups) = (0, 0, 0);
    for (e, _) in edges.iter().zip(alive).filter(|(_, a)| **a) {
        count += 1;
        for node in [e.u, e.v] {
            if let Some(m) = met.get_mut(node).filter(|m| !**m) {
                *m = true;
                corners += 1;
                groups += 1;
            }
        }
        if find(&mut group, e.u) != find(&mut group, e.v) {
            groups -= 1;
            union(&mut group, e.u, e.v);
        }
    }
    walks.iter().map(Vec::len).sum::<usize>() == 2 * count && walks.len() + corners == count + 2 * groups
}

type Piece = (usize, usize, usize, usize);

/// Prove each represented source uses all its original spans exactly once and consistently
/// in one direction. Work and storage are bounded by the existing graph-edge budget.
fn complete_loop(tags: &[Option<(Piece, bool)>], expected: &std::collections::HashMap<usize, Vec<usize>>, sk: &Sketch) -> Option<Vec<String>> {
    use std::collections::{BTreeMap, BTreeSet};
    if tags.is_empty() || tags.len() > MAX_EDGES {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut directions = BTreeMap::new();
    let mut counts = BTreeMap::<usize, Vec<(usize, usize)>>::new();
    let mut previous_curve = tags.last().copied().flatten()?.0.0;
    let mut runs = BTreeSet::new();
    for tag in tags {
        let ((ci, segment, piece, pieces), forward) = (*tag)?;
        let expected_pieces = *expected.get(&ci)?.get(segment)?;
        if pieces == 0 || pieces != expected_pieces || piece >= pieces || !seen.insert((ci, segment, piece)) {
            return None;
        }
        if directions.insert(ci, forward).is_some_and(|old| old != forward) {
            return None;
        }
        if previous_curve != ci && !runs.insert(ci) {
            return None;
        }
        previous_curve = ci;
        counts.entry(ci).or_default().push((segment, piece));
    }
    let mut ids = Vec::with_capacity(counts.len());
    for (ci, order) in counts {
        let spans = expected.get(&ci)?;
        let total = spans.iter().try_fold(0usize, |sum, n| sum.checked_add(*n))?;
        if spans.is_empty() || spans.contains(&0) || total > MAX_EDGES || total != order.len() {
            return None;
        }
        let mut offsets = Vec::with_capacity(spans.len());
        let mut offset = 0;
        for count in spans {
            offsets.push(offset);
            offset += count;
        }
        let forward = *directions.get(&ci)?;
        let indices = order.iter().map(|(segment, piece)| offsets[*segment] + piece).collect::<Vec<_>>();
        if indices.windows(2).any(|w| w[1] != if forward { (w[0] + 1) % total } else { (w[0] + total - 1) % total }) {
            return None;
        }
        ids.push(sk.curves.get(ci)?.id.clone());
    }
    ids.sort();
    if ids.windows(2).any(|w| w[0] == w[1]) {
        return None;
    }
    Some(ids)
}

/// Do two shapes of lines, arcs or circles lie on one line or circle (within `tol` all along)?
/// Where they overlap they don't cross: the points where one ends on the other cut them (each
/// end lies within `tol` of the other). Their crossing, computed from round-off alone, would
/// land anywhere along them and cut both apart there. Two whole circles have no ends to cut
/// them, so they keep their crossings.
fn overlapping(x: &Shape, y: &Shape, tol: f64) -> bool {
    let near_line = |a: Vec2, b: Vec2, ps: [Vec2; 2]| (b - a).normalized().is_some_and(|d| ps.iter().all(|p| (*p - a).cross(d).abs() <= tol));
    match (*x, *y) {
        (Shape::Line { a, b }, Shape::Line { a: c, b: d }) => near_line(a, b, [c, d]) && near_line(c, d, [a, b]),
        (Shape::Round { c, r, .. }, Shape::Round { c: c2, r: r2, .. }) => !(x.is_full() && y.is_full()) && same_circle(c, r, c2, r2, tol),
        _ => false,
    }
}

/// Parameter of `p` at an end of the shape (lines: 0 or 1), for intersections at end points.
fn end_param(sh: &Shape, p: Vec2, tol: f64) -> Option<f64> {
    match *sh {
        Shape::Line { a, b } => {
            if p.dist(a) <= tol {
                Some(0.0)
            } else if p.dist(b) <= tol {
                Some(1.0)
            } else {
                None
            }
        }
        Shape::Round { c, r, start, sweep } => {
            let s0 = c + Vec2::from_angle(start) * r;
            let s1 = c + Vec2::from_angle(start + sweep) * r;
            (p.dist(s0) <= tol || p.dist(s1) <= tol).then_some(0.0)
        }
    }
}

/// A closed walk along the pieces of an island, one entry of each list per piece.
struct Walk {
    /// The half-edge it started at.
    start: usize,
    segs: Vec<Seg2>,
    hs: Vec<usize>,
    nodes: Vec<(usize, usize)>,
    ids: Vec<String>,
    /// The sketch curve of each segment, and its [`Edge::param_range`] the way the walk goes.
    curves: Vec<usize>,
    param_ranges: Vec<Option<[f64; 2]>>,
    alts: Vec<Vec<String>>,
    ptags: Vec<Option<(Piece, bool)>>,
    coverage_tags: Vec<Option<(Piece, bool)>>,
}

/// Put exact free-form segments back. A loop that runs over all the pieces of one, in order,
/// gets the whole segment; one that runs over part of it (cut by a crossing) gets the exact
/// sub-segment, its ends moved to the true crossing with the neighbouring segment. Where that
/// crossing cannot be found the loop keeps the polyline pieces.
///
/// Given `corners`, so do all the loops that meet there ([`Turns::ByPieces`]): a piece two regions
/// share has to be the same in both. The corners in the set stay where the pieces meet (nodes,
/// each at its place in the list; the walk's `nodes` has the two of each segment). Returned with
/// the loop are one [`LoopSegSource`] for each of its segments, and the corners it finds no
/// crossing at that are not in the set.
fn restore_exact(
    walk: &Walk,
    exact: &std::collections::HashMap<usize, Vec<Seg2>>,
    cubic_nodes: &CurveEndIndex<'_>,
    straight_conics: &std::collections::HashMap<usize, Seg2>,
    split_ranges: &std::collections::HashMap<usize, [[f64; 2]; 4]>,
    corners: Option<(&HashSet<usize>, &[Vec2])>,
) -> (Vec<Seg2>, Vec<LoopSegSource>, Vec<usize>) {
    let Walk { segs, ids, curves, param_ranges, ptags: tags, nodes, .. } = walk;
    let source = |x: usize| {
        let span = param_ranges.get(x).copied().flatten().map(LoopParamSpan::Range);
        Some(LoopSegSource { curve: curves.get(x).copied()?, id: ids.get(x).cloned()?, span, closed: false })
    };
    let n = segs.len();
    if n == 0 || tags.len() != n || tags.iter().all(Option::is_none) {
        return (segs.clone(), (0..n).filter_map(source).collect(), Vec::new());
    }
    let key = |i: usize| tags.get(i % n).copied().flatten().map(|((ci, k, _, _), fwd)| (ci, k, fwd));
    // Start where a run begins so no run wraps around.
    let r = (0..n).find(|i| key(*i) != key(*i + n - 1)).unwrap_or(0);
    let mut runs: Vec<Run> = Vec::new();
    // The node each run ends at.
    let mut ends_at: Vec<Option<usize>> = Vec::new();
    let mut i = 0;
    while i < n {
        let k0 = key(r + i);
        let mut j = i + 1;
        while j < n && key(r + j) == k0 && k0.is_some() {
            j += 1;
        }
        let run: Vec<usize> = (i..j).map(|x| (r + x) % n).collect();
        let plain: Vec<(Seg2, LoopSegSource)> = run.iter().filter_map(|&x| Some((segs.get(x).copied()?, source(x)?))).collect();
        ends_at.push(run.last().and_then(|x| nodes.get(*x)).map(|e| e.1));
        let full = k0.and_then(|(ci, k, fwd)| exact.get(&ci).and_then(|e| e.get(k)).map(|s| if fwd { *s } else { s.reversed() }));
        let meta = k0.and_then(|(ci, k, fwd)| {
            let id = plain.first().map(|(_, s)| s.id.clone())?;
            let seg_count = exact.get(&ci)?.len();
            let split_range = split_ranges.get(&ci).and_then(|ranges| ranges.get(k)).copied();
            (seg_count > 0).then_some(ExactSpanMeta { curve: ci, id, seg_index: k, seg_count, forward: fwd, split_range })
        });
        // A run over every piece in order is the whole segment only from end to end: one that
        // starts or stops at a crossing inside its first or last piece (a split piece keeps its
        // tag) has as many pieces but is a part of it (#17462).
        let whole = match (full, tags.get(run[0]).copied().flatten()) {
            (Some(seg), Some(((_, _, _, cnt), fwd))) if run.len() == cnt => {
                let order: Vec<usize> = run.iter().filter_map(|x| tags.get(*x).copied().flatten().map(|((_, _, p, _), _)| p)).collect();
                let want: Vec<usize> = if fwd { (0..cnt).collect() } else { (0..cnt).rev().collect() };
                let ends = match (plain.first(), plain.last()) {
                    (Some((a, _)), Some((b, _))) => a.start().dist(seg.start()) < MERGE_TOL && b.end().dist(seg.end()) < MERGE_TOL,
                    _ => false,
                };
                order == want && ends
            }
            _ => false,
        };
        runs.push(match (full, meta) {
            (Some(seg), Some(meta)) if whole => {
                Run::Exact { seg: Box::new(seg), t0: 0.0, t1: 1.0, fixed: (true, true), plain, chords: (false, false), meta }
            }
            (Some(seg), Some(meta)) => {
                let a = plain.first().map(|(s, _)| s.start()).unwrap_or_default();
                let b = plain.last().map(|(s, _)| s.end()).unwrap_or_default();
                let (t0, t1) = (seg.closest_param(a), seg.closest_param(b));
                // Ends that are the segment's own ends need no search.
                let snap = |t: f64, p: Vec2, at: f64| {
                    if (t - at).abs() >= 1e-6 {
                        return false;
                    }
                    // Both regions must reach a proven crossing, even near an end.
                    let tol = if cubic_nodes.contains(p) { ON_CARRIER_TOL } else { MERGE_TOL };
                    seg.point_at(at).dist(p) < tol
                };
                let fixed = (snap(t0, a, 0.0), snap(t1, b, 1.0));
                let (t0, t1) = (if fixed.0 { 0.0 } else { t0 }, if fixed.1 { 1.0 } else { t1 });
                if has_span(&seg, t0, t1, ON_CARRIER_TOL) {
                    Run::Exact { seg: Box::new(seg), t0, t1, fixed, plain, chords: (false, false), meta }
                } else {
                    Run::Plain(plain)
                }
            }
            _ => Run::Plain(plain),
        });
        i = j;
    }
    // Junctions next to a cut exact run: find the true crossing.
    let was_exact: Vec<bool> = runs.iter().map(|r| matches!(r, Run::Exact { .. })).collect();
    let (mut joined, mut without) = (Vec::new(), Vec::new());
    let m = runs.len();
    for a in 0..m {
        let b = (a + 1) % m;
        let need = match (runs.get(a), runs.get(b)) {
            (Some(Run::Exact { fixed, .. }), _) if !fixed.1 => true,
            (_, Some(Run::Exact { fixed, .. })) if !fixed.0 => true,
            _ => false,
        };
        if !need {
            continue;
        }
        let (Some(ra), Some(rb)) = (runs.get(a), runs.get(b)) else { continue };
        let p0 = ra.end();
        // A crossing at a shallow angle moves far for a small error in either curve (a line
        // ending on a curve within the join tolerance, or a chord of the polyline): where the
        // search finds none near the junction, the junction itself is the crossing, moved onto
        // the exact curve.
        let crossing = refine_crossing(ra, rb, p0).filter(|(p, ..)| p.dist(p0) < 1e-2).or_else(|| project_junction(ra, rb, p0));
        let crossing = crossing.filter(|(p, ..)| p.dist(p0) < 1e-2);
        let crossing = match corners {
            None => crossing,
            Some((by_chords, _)) => crossing
                .filter(|_| !ends_at.get(a).copied().flatten().is_some_and(|n| by_chords.contains(&n)))
                .and_then(|found| on_the_curves(ra, rb, found))
                .filter(|(p, ta, tb)| p.dist(p0) < 1e-2 && ra.may_end_at(*ta) && rb.may_start_at(*tb)),
        };
        match crossing {
            Some((p, ta, tb)) => {
                joined.push(a);
                if let Some(x) = runs.get_mut(a) {
                    x.set_end(p, ta, straight_conics);
                }
                if let Some(x) = runs.get_mut(b) {
                    x.set_start(p, tb, straight_conics);
                }
            }
            // The chords' crossing isn't the curves': only the piece holding it stays a chord.
            _ => {
                without.push(a);
                if let Some(x) = runs.get_mut(a) {
                    x.give_up_end();
                }
                if let Some(x) = runs.get_mut(b) {
                    x.give_up_start();
                }
            }
        }
    }
    let mut segs = Vec::new();
    let mut sources = Vec::new();
    let Some((by_chords, at)) = corners else {
        runs.into_iter().for_each(|r| r.push_into(false, cubic_nodes, &mut segs, &mut sources));
        return (segs, sources, Vec::new());
    };
    // Pieces that end within the tolerance of a corner share it: in every loop its chords end at
    // one point.
    for a in 0..m {
        let b = (a + 1) % m;
        let Some(p) = ends_at.get(a).copied().flatten().filter(|n| by_chords.contains(n)).and_then(|n| at.get(n).copied()) else { continue };
        if runs.get(a).is_some_and(Run::ends_round) || runs.get(b).is_some_and(Run::starts_round) {
            continue;
        }
        if let Some(x) = runs.get_mut(a) {
            x.chord_end_at(p, straight_conics);
        }
        if let Some(x) = runs.get_mut(b) {
            x.chord_start_at(p, straight_conics);
        }
    }
    // A run that is chords all along after that keeps both its corners.
    let fell = |i: usize| was_exact.get(i) == Some(&true) && matches!(runs.get(i), Some(Run::Plain(_)));
    without.extend(joined.into_iter().filter(|&a| fell(a) || fell((a + 1) % m)));
    let corners = without.iter().filter_map(|a| ends_at.get(*a).copied().flatten()).filter(|n| !by_chords.contains(n)).collect();
    runs.into_iter().for_each(|r| r.push_into(true, cubic_nodes, &mut segs, &mut sources));
    (segs, sources, corners)
}

/// Splitting a single cubic at a crossing creates unequal parts, not new spline spans.
/// Keep the original curve parameters for both sampled chords and restored segments.
fn curve_parameter(index: usize, count: usize, split_range: Option<[f64; 2]>, u: f64) -> f64 {
    match split_range {
        Some([lo, hi]) => lo + (hi - lo) * u,
        None => (index as f64 + u) / count as f64,
    }
}

/// Source identity of an exact free-form span carried through [`restore_exact`].
struct ExactSpanMeta {
    curve: usize,
    id: String,
    seg_index: usize,
    seg_count: usize,
    forward: bool,
    split_range: Option<[f64; 2]>,
}

/// The crossing `(p, ta, tb)` found for the end of `a` and the start of `b`; where the search
/// went on past the end of a curve, that end, if the other one passes through it.
fn on_the_curves(a: &Run, b: &Run, (p, ta, tb): (Vec2, f64, f64)) -> Option<(Vec2, f64, f64)> {
    let exact = |r: &Run| match r {
        Run::Exact { seg, .. } => Some(**seg),
        Run::Plain(_) => None,
    };
    // Where `p` is on the other run; the end of a plain one is moved there.
    let on = |r: &Run, t: f64, p: Vec2| match exact(r) {
        Some(seg) => Some(seg.closest_param(p)).filter(|t| seg.point_at(*t).dist(p) <= MERGE_TOL),
        None => Some(t),
    };
    if let Some(end) = exact(a).filter(|_| ta > 1.0).map(|s| s.end()) {
        return on(b, tb, end).map(|tb| (end, 1.0, tb));
    }
    if let Some(start) = exact(b).filter(|_| tb < 0.0).map(|s| s.start()) {
        return on(a, ta, start).map(|ta| (start, ta, 0.0));
    }
    Some((p, ta, tb))
}

/// How a cut of a curve merges with the cuts next to it, in order of precedence.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Cut {
    /// A crossing next to an end of one of the two curves that misses the other: it gives way to
    /// any other cut it is merged with.
    Weak,
    /// An end lying on the curve, or a crossing: one cut with any other a few tolerances away.
    Firm,
    /// A crossing next to another curve's end that lies on only one of the two, or an exact chord's
    /// crossing on a full circle: one cut only with a cut within the tolerance of it.
    Apart,
    /// An intersection computed on a paired cubic and the original boundary.
    Spline,
}

/// A stretch of a profile loop: plain segments, or (part of) an exact free-form segment.
enum Run {
    Plain(Vec<(Seg2, LoopSegSource)>),
    /// `seg` (in loop direction) between parameters `t0` and `t1`; `fixed` ends are exact;
    /// `plain` is the polyline fallback; `chords` keep its first or last piece at an end given up.
    Exact {
        seg: Box<Seg2>,
        t0: f64,
        t1: f64,
        fixed: (bool, bool),
        plain: Vec<(Seg2, LoopSegSource)>,
        chords: (bool, bool),
        meta: ExactSpanMeta,
    },
}

impl Run {
    fn end(&self) -> Vec2 {
        match self {
            Run::Plain(v) => v.last().map(|(s, _)| s.end()).unwrap_or_default(),
            Run::Exact { seg, t1, .. } => seg.point_at(*t1),
        }
    }
    /// The segment at the run's end and the parameter of the end on it.
    fn end_geom(&self) -> Option<(Seg2, f64)> {
        match self {
            Run::Plain(v) => v.last().map(|(s, _)| (*s, 1.0)),
            Run::Exact { seg, t1, .. } => Some((**seg, *t1)),
        }
    }
    /// The segment at the run's start and the parameter of the start on it.
    fn start_geom(&self) -> Option<(Seg2, f64)> {
        match self {
            Run::Plain(v) => v.first().map(|(s, _)| (*s, 0.0)),
            Run::Exact { seg, t0, .. } => Some((**seg, *t0)),
        }
    }
    /// Whether a crossing at parameter `t` can be the run's end: after its start.
    fn may_end_at(&self, t: f64) -> bool {
        !matches!(self, Run::Exact { seg, t0, .. } if !has_span(seg, *t0, t, ON_CARRIER_TOL))
    }
    fn may_start_at(&self, t: f64) -> bool {
        !matches!(self, Run::Exact { seg, t1, .. } if !has_span(seg, t, *t1, ON_CARRIER_TOL))
    }
    fn set_end(&mut self, p: Vec2, t: f64, straight_conics: &std::collections::HashMap<usize, Seg2>) {
        match self {
            Run::Plain(v) => {
                if let Some(piece) = v.last_mut() {
                    move_end(piece, p, straight_conics);
                }
            }
            Run::Exact { t1, fixed, .. } => (*t1, fixed.1) = (t, true),
        }
    }
    fn set_start(&mut self, p: Vec2, t: f64, straight_conics: &std::collections::HashMap<usize, Seg2>) {
        match self {
            Run::Plain(v) => {
                if let Some(piece) = v.first_mut() {
                    move_start(piece, p, straight_conics);
                }
            }
            Run::Exact { t0, fixed, .. } => (*t0, fixed.0) = (t, true),
        }
    }
    fn ends_round(&self) -> bool {
        matches!(self, Run::Plain(v) if matches!(v.last(), Some((Seg2::Arc { .. }, _))))
    }
    fn starts_round(&self) -> bool {
        matches!(self, Run::Plain(v) if matches!(v.first(), Some((Seg2::Arc { .. }, _))))
    }
    /// The chord at the run's end, if it has one there, ends at `p`.
    fn chord_end_at(&mut self, p: Vec2, straight_conics: &std::collections::HashMap<usize, Seg2>) {
        if let Run::Plain(v) | Run::Exact { plain: v, chords: (_, true), .. } = self
            && let Some(piece) = v.last_mut()
        {
            move_end(piece, p, straight_conics);
        }
    }
    fn chord_start_at(&mut self, p: Vec2, straight_conics: &std::collections::HashMap<usize, Seg2>) {
        if let Run::Plain(v) | Run::Exact { plain: v, chords: (true, _), .. } = self
            && let Some(piece) = v.first_mut()
        {
            move_start(piece, p, straight_conics);
        }
    }
    /// No exact crossing at the end: the exact curve stops at the last piece's start, a chord after.
    fn give_up_end(&mut self) {
        if let Run::Exact { seg, t0, t1, fixed, plain, chords, .. } = self
            && !fixed.1
        {
            let t = match plain.as_slice() {
                [_, .., (last, _)] => seg.closest_param(last.start()),
                _ => *t0,
            };
            if t - *t0 > 1e-9 {
                (*t1, fixed.1, chords.1) = (t, true, true);
            } else {
                *self = Run::Plain(std::mem::take(plain));
            }
        }
    }
    /// No exact crossing at the start: a chord, then the exact curve from the first piece's end.
    fn give_up_start(&mut self) {
        if let Run::Exact { seg, t0, t1, fixed, plain, chords, .. } = self
            && !fixed.0
        {
            let t = match plain.as_slice() {
                [(first, _), .., _] => seg.closest_param(first.end()),
                _ => *t1,
            };
            if *t1 - t > 1e-9 {
                (*t0, fixed.0, chords.0) = (t, true, true);
            } else {
                *self = Run::Plain(std::mem::take(plain));
            }
        }
    }
    /// The run's segments, each with its source. Where all the loops at a corner go by its pieces
    /// (`together`), a piece kept beside the curve meets it on the curve: where a crossing cut the
    /// piece's neighbour, their joint lies on the chord, off the curve. And a part of no length
    /// between two crossings at one point is no segment.
    fn push_into(self, together: bool, cubic_nodes: &CurveEndIndex<'_>, out_segs: &mut Vec<Seg2>, out_sources: &mut Vec<LoopSegSource>) {
        let mut push = |seg: Seg2, src: LoopSegSource| {
            out_segs.push(seg);
            out_sources.push(src);
        };
        match self {
            Run::Plain(v) => v.into_iter().for_each(|(seg, src)| push(seg, src)),
            Run::Exact { seg, t0, t1, plain, chords, meta, .. } => {
                let (u0, u1) = if meta.forward { (t0, t1) } else { (1.0 - t0, 1.0 - t1) };
                let on_curve = |u| curve_parameter(meta.seg_index, meta.seg_count, meta.split_range, u);
                if let Some((mut head, mut src)) = plain.first().filter(|_| chords.0).cloned() {
                    if together {
                        head = with_end(head, seg.point_at(t0));
                        if let Some(LoopParamSpan::Range([_, end])) = src.span.as_mut() {
                            *end = on_curve(u0);
                        }
                    }
                    push(head, src);
                }
                // Use the same graph vertex on both sides of a crossing.
                let node = |p: &Vec2| cubic_nodes.contains(*p);
                let part = (!together || has_span(&seg, t0, t1, ON_CARRIER_TOL))
                    .then(|| {
                        cad_geom::profile::snap_cubic_ends(
                            exact_part(*seg, t0, t1),
                            plain.first().map(|(s, _)| s.start()).filter(node),
                            plain.last().map(|(s, _)| s.end()).filter(node),
                            CROSSING_RESIDUAL,
                        )
                    })
                    .filter(|s| !together || s.length() > MERGE_TOL);
                if let Some(part) = part {
                    let span = Some(if meta.split_range.is_some() {
                        LoopParamSpan::Range([on_curve(u0), on_curve(u1)])
                    } else {
                        LoopParamSpan::Exact { seg_index: meta.seg_index, seg_count: meta.seg_count, u0, u1 }
                    });
                    push(part, LoopSegSource { curve: meta.curve, id: meta.id, span, closed: false });
                }
                if let Some((mut tail, mut src)) = plain.last().filter(|_| chords.1).cloned() {
                    if together {
                        tail = set_start(tail, seg.point_at(t1));
                        if let Some(LoopParamSpan::Range([start, _])) = src.span.as_mut() {
                            *start = on_curve(u1);
                        }
                    }
                    push(tail, src);
                }
            }
        }
    }
}

/// The plain piece with its end moved to `p`, and a chord's parameter there with it.
fn move_end((s, src): &mut (Seg2, LoopSegSource), p: Vec2, straight_conics: &std::collections::HashMap<usize, Seg2>) {
    if let (Seg2::Line { a, b }, Some(LoopParamSpan::Range([t0, t1]))) = (*s, src.span.as_mut()) {
        *t1 = match straight_conics.get(&src.curve) {
            Some(conic) => conic.closest_param(p),
            None => moved_range_param(a, b, p, *t0, *t1),
        };
    }
    *s = with_end(*s, p);
}

fn move_start((s, src): &mut (Seg2, LoopSegSource), p: Vec2, straight_conics: &std::collections::HashMap<usize, Seg2>) {
    if let (Seg2::Line { a, b }, Some(LoopParamSpan::Range([t0, t1]))) = (*s, src.span.as_mut()) {
        *t0 = match straight_conics.get(&src.curve) {
            Some(conic) => conic.closest_param(p),
            None => moved_range_param(b, a, p, *t1, *t0),
        };
    }
    *s = set_start(*s, p);
}

/// Update the moving end of a `LoopParamSpan::Range` when a `Run::Plain` line segment moves
/// its endpoint from `old_moving` to `p`, keeping `old_anchor` fixed.
fn moved_range_param(old_anchor: Vec2, old_moving: Vec2, p: Vec2, t_anchor: f64, t_moving: f64) -> f64 {
    let full = old_anchor.dist(old_moving);
    if !full.is_finite() || full <= 1e-12 || !p.is_finite() {
        return t_moving;
    }
    let seg = Seg2::Line { a: old_anchor, b: old_moving };
    let u = seg.closest_param(p);
    let ratio = if u <= 0.0 {
        0.0
    } else if u < 1.0 {
        old_anchor.dist(p) / full
    } else {
        1.0 + old_moving.dist(p) / full
    };
    (t_anchor + (t_moving - t_anchor) * ratio).clamp(0.0, 1.0)
}

/// The part of `seg` between parameters `t0` and `t1`.
fn exact_part(seg: Seg2, t0: f64, t1: f64) -> Seg2 {
    if let Some(part) = close_cubic_part(&seg, t0, t1) {
        return part;
    }
    if t0 <= 1e-12 && t1 >= 1.0 - 1e-12 {
        return seg;
    }
    let s = if t1 < 1.0 - 1e-12 { seg.split_at(t1).0 } else { seg };
    if t0 <= 1e-12 {
        return s;
    }
    // Conic halves are reparametrised: find t0's point again on the left part.
    let u = local_param(&s, seg.point_at(t0), if t1 > 1e-12 { t0 / t1 } else { 0.0 });
    s.split_at(u.clamp(1e-9, 1.0 - 1e-9)).1
}

/// The segment with its end moved to `p` (lines; arcs keep their circle).
fn with_end(s: Seg2, p: Vec2) -> Seg2 {
    match s {
        Seg2::Line { a, .. } => Seg2::Line { a, b: p },
        Seg2::Arc { center, radius, start, sweep } => {
            let target = (p - center).angle();
            let end = start + sweep;
            // The same end angle, wound the same way.
            let delta = (target - end + std::f64::consts::PI).rem_euclid(TAU) - std::f64::consts::PI;
            Seg2::Arc { center, radius, start, sweep: sweep + delta }
        }
        other => other,
    }
}

fn set_start(s: Seg2, p: Vec2) -> Seg2 {
    with_end(s.reversed(), p).reversed()
}

fn join_point(a: Seg2, b: Seg2, tol: f64) -> Option<Vec2> {
    match (a, b) {
        (Seg2::Line { .. }, Seg2::Line { .. }) => Some((a.end() + b.start()) * 0.5),
        (Seg2::Line { .. }, Seg2::Arc { center, radius, .. }) | (Seg2::Arc { center, radius, .. }, Seg2::Line { .. }) => {
            let near = if matches!(a, Seg2::Arc { .. }) { a.end() } else { b.start() };
            Some(center + Vec2::from_angle((near - center).angle()) * radius)
        }
        (Seg2::Arc { center, radius, .. }, Seg2::Arc { center: c2, radius: r2, .. }) if same_circle(center, radius, c2, r2, MERGE_TOL) => {
            let near = (a.end() + b.start()) * 0.5;
            Some(center + Vec2::from_angle((near - center).angle()) * radius)
        }
        (Seg2::Arc { center, radius, .. }, Seg2::Arc { center: c2, radius: r2, .. }) => {
            let mid = (a.end() + b.start()) * 0.5;
            // Two arcs whose ends both lie on both circles meet there: keep that point. Where the
            // circles touch tangentially (an arc leaving another's end along its tangent, as two
            // corner arcs of one outline do) their intersection moves along the tangent by about
            // sqrt(2 * radius * gap) for a gap between them, 3e-5 mm for a 1e-9 mm round-off, and
            // trimming both arcs there moved the outline's corner off the sketch's point.
            let on_a = center + Vec2::from_angle((mid - center).angle()) * radius;
            if (on_a.dist(c2) - r2).abs() <= ON_CARRIER_TOL && on_a.dist(mid) <= ON_CARRIER_TOL {
                return Some(on_a);
            }
            intersections_within(
                &Shape::Round { c: center, r: radius, start: 0.0, sweep: TAU },
                &Shape::Round { c: c2, r: r2, start: 0.0, sweep: TAU },
                tol,
            )
            .into_iter()
            .filter(|p| p.dist(mid) <= tol * 2.0)
            .min_by(|p, q| p.dist(mid).total_cmp(&q.dist(mid)))
        }
        _ => None,
    }
}

/// Where the loops through each node close their corner there: one point for the node, so every
/// loop through it carries each piece with the same ends and two regions beside one piece share
/// it exactly (#31100). A polygon whose corners lie a few nanometres off a circle meets it at
/// nodes of two sides and two arc pieces: the polygon's loop closed its corner where the sides
/// meet and each circle segment's loop where its side meets the arc, so a side lay 3e-6 mm apart
/// in the two loops and the holes they bound did not merge. The point is where the arc pieces
/// end, on their circle (the middle of their ends when those differ, as two arcs of one circle
/// join), or the middle of the lines' ends at a node of lines only. `None` where a node has a
/// free-form piece or arcs of more than one circle: its corners are closed loop by loop.
fn node_joints(n: usize, edges: &[Edge], alive: &[bool]) -> Vec<Option<Vec2>> {
    let mut line_ends: Vec<Vec<Vec2>> = vec![Vec::new(); n];
    let mut arc_ends: Vec<Vec<(Vec2, Vec2, f64)>> = vec![Vec::new(); n];
    let mut open = vec![false; n];
    for (e, _) in edges.iter().zip(alive).filter(|(_, a)| **a) {
        for (node, end) in [(e.u, e.seg.start()), (e.v, e.seg.end())] {
            match e.seg {
                Seg2::Line { .. } if e.analytic => {
                    if let Some(v) = line_ends.get_mut(node) {
                        v.push(end);
                    }
                }
                Seg2::Arc { center, radius, .. } if e.analytic => {
                    if let Some(v) = arc_ends.get_mut(node) {
                        v.push((end, center, radius));
                    }
                }
                _ => {
                    if let Some(o) = open.get_mut(node) {
                        *o = true;
                    }
                }
            }
        }
    }
    (0..n)
        .map(|k| {
            if open.get(k).copied().unwrap_or(true) {
                return None;
            }
            let arcs = arc_ends.get(k)?;
            let Some(&(first, center, radius)) = arcs.first() else {
                return line_ends.get(k).filter(|ends| ends.len() > 1).and_then(|ends| middle_of(ends.iter().copied()));
            };
            if !arcs.iter().all(|&(_, c, r)| same_circle(center, radius, c, r, MERGE_TOL)) {
                return None;
            }
            if arcs.iter().all(|&(p, ..)| p.dist(first) <= 1e-12) {
                return Some(first);
            }
            let mid = middle_of(arcs.iter().map(|&(p, ..)| p))?;
            Some(center + Vec2::from_angle((mid - center).angle()) * radius)
        })
        .collect()
}

/// The middle of `points` (their sum over their count; for two, `(a + b) * 0.5`), `None` for none.
fn middle_of(points: impl Iterator<Item = Vec2>) -> Option<Vec2> {
    let (sum, count) = points.fold((Vec2::ZERO, 0u32), |(s, k), p| (s + p, k + 1));
    (count > 0).then(|| sum * (1.0 / f64::from(count)))
}

fn close_graph_joints(mut segs: Vec<Seg2>, edge_nodes: &[(usize, usize)], edge_analytic: &[bool], joints: &[Option<Vec2>], tol: f64) -> Vec<Seg2> {
    let n = segs.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let (Some((_, end_node)), Some((start_node, _))) = (edge_nodes.get(i), edge_nodes.get(j)) else { continue };
        if end_node != start_node || !edge_analytic.get(i).copied().unwrap_or(false) || !edge_analytic.get(j).copied().unwrap_or(false) {
            continue;
        }
        let (Some(a), Some(b)) = (segs.get(i).copied(), segs.get(j).copied()) else { continue };
        if let Some(point) = joints.get(*end_node).copied().flatten() {
            // An arc's end within round-off of the node's point stays as it is, so a corner
            // already closed keeps its bits.
            let at = |s: Seg2, p: Vec2| -> Vec2 { if matches!(s, Seg2::Arc { .. }) && p.dist(point) <= 1e-12 { p } else { point } };
            let (end, start) = (at(a, a.end()), at(b, b.start()));
            let (moved_end, moved_start) = (a.end().dist(end), b.start().dist(start));
            if moved_end <= 1e-12 && moved_start <= 1e-12 {
                continue;
            }
            // A pair the node's point is not within `tol` of both ends of is closed on its own,
            // below, as before.
            if moved_end <= tol && moved_start <= tol {
                let moved = |s: Seg2, p: Vec2, end: Vec2| if p == end { s } else { with_end(s, end) };
                let started = |s: Seg2, p: Vec2, start: Vec2| if p == start { s } else { set_start(s, start) };
                // A line meeting an arc ends where the arc's moved end lands on its circle.
                let (a, b) = match (a, b) {
                    (Seg2::Line { .. }, Seg2::Arc { .. }) => {
                        let b = started(b, b.start(), start);
                        (moved(a, a.end(), b.start()), b)
                    }
                    (Seg2::Arc { .. }, Seg2::Line { .. }) => {
                        let a = moved(a, a.end(), end);
                        (a, started(b, b.start(), a.end()))
                    }
                    _ => (moved(a, a.end(), end), started(b, b.start(), start)),
                };
                if let Some(slot) = segs.get_mut(i) {
                    *slot = a;
                }
                if let Some(slot) = segs.get_mut(j) {
                    *slot = b;
                }
                continue;
            }
        }
        if a.end().dist(b.start()) <= 1e-12 || a.end().dist(b.start()) > tol {
            continue;
        }
        let Some(point) = join_point(a, b, tol) else { continue };
        let (a, b) = match (a, b) {
            (Seg2::Line { .. }, Seg2::Line { .. }) => (with_end(a, point), set_start(b, point)),
            (Seg2::Line { .. }, Seg2::Arc { .. }) => (with_end(a, b.start()), b),
            (Seg2::Arc { .. }, Seg2::Line { .. }) => (a, with_end(b.reversed(), a.end()).reversed()),
            (Seg2::Arc { .. }, Seg2::Arc { .. }) => (with_end(a, point), set_start(b, point)),
            _ => (a, b),
        };
        if let Some(slot) = segs.get_mut(i) {
            *slot = a;
        }
        if let Some(slot) = segs.get_mut(j) {
            *slot = b;
        }
    }
    segs
}

/// Close the joints a line leaves open: the graph joins ends within `tol` into one node, but a
/// free-form curve's polyline pieces keep their own ends, so two near-coincident curves can leave
/// a loop open by more than the closing tolerance. A line meeting a line moves both ends to their
/// middle; a line meeting another segment moves its end onto that segment's.
fn close_line_joints(mut segs: Vec<Seg2>, tol: f64) -> Vec<Seg2> {
    let n = segs.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let (Some(a), Some(b)) = (segs.get(i).copied(), segs.get(j).copied()) else { continue };
        let gap = a.end().dist(b.start());
        if gap <= 1e-12 || gap > tol {
            continue;
        }
        let (a, b) = match (a, b) {
            (Seg2::Line { .. }, Seg2::Line { .. }) => {
                let p = (a.end() + b.start()) * 0.5;
                (with_end(a, p), set_start(b, p))
            }
            (Seg2::Line { .. }, _) => (with_end(a, b.start()), b),
            (_, Seg2::Line { .. }) => (a, set_start(b, a.end())),
            _ => continue,
        };
        if let Some(slot) = segs.get_mut(i) {
            *slot = a;
        }
        if let Some(slot) = segs.get_mut(j) {
            *slot = b;
        }
    }
    segs
}

/// The line or circle a profile line or arc lies on, from its exact geometry.
#[derive(Clone, Copy)]
enum Carrier {
    Line { a: Vec2, b: Vec2 },
    Circle { c: Vec2, r: f64 },
}

impl Carrier {
    fn of(sk: &Sketch, ci: usize) -> Option<Carrier> {
        match sk.curves.get(ci)?.kind {
            CurveKind::Line { a, b } => {
                let (a, b) = (sk.point(a)?, sk.point(b)?);
                (a.dist(b) > MERGE_TOL).then_some(Carrier::Line { a, b })
            }
            CurveKind::Arc { .. } => match sk.segs(ci).into_iter().next()? {
                Seg2::Arc { center, radius, .. } if center.is_finite() && radius.is_finite() => Some(Carrier::Circle { c: center, r: radius }),
                _ => None,
            },
            _ => None,
        }
    }

    fn distance(&self, p: Vec2) -> f64 {
        match *self {
            Carrier::Line { a, b } => {
                let d = b - a;
                (d.cross(p - a) / d.len().max(1e-12)).abs()
            }
            Carrier::Circle { c, r } => (p.dist(c) - r).abs(),
        }
    }
}

/// Whether the end `p` of a curve lying on `pc` and the end `q` of another curve lying on `qc`
/// meet where the two curves touch: each end lies on the other's line or circle. Two lines never
/// meet this way (an end slides freely along a line it lies on, so ends on a common line can be
/// genuinely apart), nor do two arcs of one circle.
fn ends_on_each_other(p: Vec2, pc: Carrier, q: Vec2, qc: Carrier) -> bool {
    let distinct = match (pc, qc) {
        (Carrier::Line { .. }, Carrier::Line { .. }) => false,
        (Carrier::Circle { c, r }, Carrier::Circle { c: c2, r: r2 }) => !same_circle(c, r, c2, r2, MERGE_TOL),
        _ => true,
    };
    distinct && qc.distance(p) <= ON_CARRIER_TOL && pc.distance(q) <= ON_CARRIER_TOL
}

/// A map keyed by indices and grid cells, hashed by [`IndexHasher`].
type IndexMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<IndexHasher>>;

/// A set hashed by [`IndexHasher`].
type IndexSet<K> = std::collections::HashSet<K, std::hash::BuildHasherDefault<IndexHasher>>;

/// A quick, fixed hasher for the end joins' maps, keyed by point and curve indices and grid cells,
/// in place of std's `SipHash` (as `solidcore-tess`'s `BitsHasher`). Every map that takes it is
/// only looked up or walked to an order-free result, so no result depends on the hash. Each word
/// is folded in by a rotate, an xor and one multiply; `finish` mixes the high bits down
/// (`SplitMix64`'s finaliser) to the low bits a table takes its bucket from.
#[derive(Default)]
struct IndexHasher(u64);

impl std::hash::Hasher for IndexHasher {
    fn finish(&self) -> u64 {
        let mut x = self.0;
        x ^= x >> 30;
        x = x.wrapping_mul(0xbf_58_47_6d_1c_e4_e5_b9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94_d0_49_bb_13_31_11_eb);
        x ^ (x >> 31)
    }
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            for (w, b) in word.iter_mut().zip(chunk) {
                *w = *b;
            }
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_i64(&mut self, x: i64) {
        self.write_u64(x as u64);
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64);
    }
}

/// The corners profile finding makes of line and arc ends a little apart, in the islands that
/// hold one of the curves `near`: for each point, the root of its corner, shared by ends profile
/// finding joins. Each island is merged as [`island_loops`] merges it (the same ends and the same
/// budget, [`MAX_EDGES`]), so an island with too many ends close together to look at joins none
/// here either, and other islands are not affected. Loose ends read this so that they agree with
/// profiles; islands with none of the curves `near` are skipped, so the cost follows them.
pub(crate) fn joined_end_corners(sk: &Sketch, near: &[usize]) -> Vec<usize> {
    let mut groups: Vec<usize> = (0..sk.points.len()).collect();
    let near: IndexSet<usize> = near.iter().copied().collect();
    for island in islands(sk, &searched_curves(sk)) {
        if island.iter().any(|ci| near.contains(ci)) {
            // A merge that runs out of its budget joins nothing, as in profile finding.
            merge_nearby_endpoints(sk, &island_endpoints(sk, &island), &mut groups, MAX_EDGES);
        }
    }
    (0..groups.len()).map(|p| find(&mut groups, p)).collect()
}

/// Joins line and arc ends that lie close together: within [`ENDPOINT_JOIN_TOL`], or within
/// [`TANGENT_JOIN_TOL`] where each end lies on the other curve ([`ends_on_each_other`]). Returns
/// false when there were too many ends close together to look at them all (nothing is joined
/// then).
fn merge_nearby_endpoints(sk: &Sketch, endpoints: &[(usize, usize)], groups: &mut [usize], max_edges: usize) -> bool {
    let tol = TANGENT_JOIN_TOL;
    let mut carriers = IndexMap::<usize, Option<Carrier>>::default();
    for &(_, curve_index) in endpoints {
        carriers.entry(curve_index).or_insert_with(|| Carrier::of(sk, curve_index));
    }
    let carrier = |ci: usize| carriers.get(&ci).copied().flatten();
    let cell = |p: Vec2| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    // Per curve: its first two ends and how many it has; a curve with exactly two connects them.
    let mut curve_endpoints = IndexMap::<usize, (usize, usize, usize)>::default();
    for &(point_index, curve_index) in endpoints {
        let entry = curve_endpoints.entry(curve_index).or_insert((point_index, point_index, 0));
        if entry.2 == 1 {
            entry.1 = point_index;
        }
        entry.2 += 1;
    }
    let connected_endpoints: IndexSet<(usize, usize)> =
        curve_endpoints.values().filter(|e| e.2 == 2).map(|&(a, b, _)| (a.min(b), a.max(b))).collect();
    // Each cell's ends seen so far: every point once, with the curves that end at it, so that a
    // point many curves share skips its own ends in one step instead of one per pair of them.
    let mut grid = IndexMap::<(i64, i64), Vec<(usize, Vec<usize>)>>::default();
    let mut slot = IndexMap::<usize, usize>::default();
    let mut joins = IndexMap::<(usize, usize), f64>::default();
    let mut checks = 0usize;
    let check_limit = max_edges.saturating_mul(16).max(16);
    let mut exceeded_limit = false;
    'points: for &(point_index, curve_index) in endpoints {
        let Some(point) = sk.point(point_index).filter(|point| point.is_finite()) else { continue };
        let (cx, cy) = cell(point);
        for dx in -1..=1 {
            for dy in -1..=1 {
                let (Some(x), Some(y)) = (cx.checked_add(dx), cy.checked_add(dy)) else { continue };
                if let Some(candidates) = grid.get(&(x, y)) {
                    for (other_index, other_curves) in candidates {
                        let other_index = *other_index;
                        if other_index == point_index {
                            continue;
                        }
                        // One check per other curve end, as when each was its own entry.
                        checks += other_curves.len();
                        if checks > check_limit {
                            exceeded_limit = true;
                            break 'points;
                        }
                        let Some(other) = sk.point(other_index) else { continue };
                        let distance = point.dist(other);
                        let touching = || {
                            other_curves.iter().any(|&other_curve| match (carrier(curve_index), carrier(other_curve)) {
                                (Some(pc), Some(qc)) => curve_index != other_curve && ends_on_each_other(point, pc, other, qc),
                                _ => false,
                            })
                        };
                        if distance <= ENDPOINT_JOIN_TOL || (distance <= tol && touching()) {
                            let pair = (point_index.min(other_index), point_index.max(other_index));
                            joins.entry(pair).and_modify(|best| *best = best.min(distance)).or_insert(distance);
                        }
                    }
                }
            }
        }
        let cell_ends = grid.entry((cx, cy)).or_default();
        match slot.get(&point_index).and_then(|&i| cell_ends.get_mut(i)) {
            Some((_, curves)) => curves.push(curve_index),
            None => {
                slot.insert(point_index, cell_ends.len());
                cell_ends.push((point_index, vec![curve_index]));
            }
        }
    }
    if !exceeded_limit {
        let mut nearest = IndexMap::<usize, (f64, Option<usize>)>::default();
        let tie_tolerance = MERGE_TOL * 1e-6;
        for (&(a, b), &distance) in &joins {
            for (point, other) in [(a, b), (b, a)] {
                match nearest.entry(point).or_insert((f64::INFINITY, None)) {
                    (best, closest) if distance < *best - tie_tolerance => {
                        *best = distance;
                        *closest = Some(other);
                    }
                    (best, closest) if (distance - *best).abs() <= tie_tolerance => *closest = None,
                    _ => {}
                }
            }
        }
        for &(a, b) in joins.keys() {
            if connected_endpoints.contains(&(a, b)) {
                continue;
            }
            let a_is_unique_nearest = nearest.get(&a).is_some_and(|(_, closest)| *closest == Some(b));
            let b_is_unique_nearest = nearest.get(&b).is_some_and(|(_, closest)| *closest == Some(a));
            if a_is_unique_nearest && b_is_unique_nearest {
                union(groups, a, b);
            }
        }
        // A third end at a corner (a line's end and two caps' arcs leaving it along the line) is
        // nobody's unique nearest end, and left out it cuts the other two curves a hair from the
        // corner. When every end it could join is already one corner, it joins that corner; an
        // end near two separate corners still stays open.
        let mut candidates = std::collections::BTreeMap::<usize, Vec<usize>>::new();
        for &(a, b) in joins.keys() {
            if !connected_endpoints.contains(&(a, b)) {
                candidates.entry(a).or_default().push(b);
                candidates.entry(b).or_default().push(a);
            }
        }
        for _ in 0..4 {
            let mut joined = false;
            for (&point, others) in &candidates {
                if others.len() < 2 {
                    continue;
                }
                let root = find(groups, point);
                let mut roots = others.iter().map(|&o| find(groups, o));
                let Some(first) = roots.next() else { continue };
                if first != root && roots.all(|r| r == first) {
                    union(groups, point, first);
                    joined = true;
                }
            }
            if !joined {
                break;
            }
        }
    }
    !exceeded_limit
}

/// Where the end of run `a` meets the start of run `b`, near `p`: the point and the parameters
/// on the two runs' segments (Newton on A(ta) = B(tb); lines and arcs extend past their ends).
fn refine_crossing(a: &Run, b: &Run, p: Vec2) -> Option<(Vec2, f64, f64)> {
    let (sa, mut ta) = a.end_geom()?;
    let (sb, mut tb) = b.start_geom()?;
    // Start from the parameters nearest the polyline crossing.
    ta = local_param(&sa, p, ta);
    tb = local_param(&sb, p, tb);
    for _ in 0..50 {
        let f = sa.point_at(ta) - sb.point_at(tb);
        if f.len() < CROSSING_RESIDUAL {
            let pt = match (a, b) {
                (Run::Exact { .. }, _) | (Run::Plain(_), Run::Plain(_)) => sa.point_at(ta),
                (_, Run::Exact { .. }) => sb.point_at(tb),
            };
            return (ta.is_finite() && tb.is_finite()).then_some((pt, ta, tb));
        }
        let (da, db) = (sa.derivative(ta), -sb.derivative(tb));
        let det = da.cross(db);
        if det.abs() < 1e-14 * da.len().max(1e-300) * db.len().max(1e-300) {
            return None;
        }
        // Solve [da db] (dta, dtb)ᵀ = −f.
        ta -= f.cross(db) / det;
        tb -= da.cross(f) / det;
    }
    None
}

/// How far from the polyline's junction the exact curve may be moved to meet it: the chords
/// stray from the curve by up to [`SAMPLE_TOL`].
const JUNCTION_TOL: f64 = 2.0 * SAMPLE_TOL;

/// The junction of an exact run with a plain one taken as the crossing, when it lies within
/// [`JUNCTION_TOL`] of the exact curve: the point on the curve nearest `p` and its parameter
/// (the plain run's end moves there). Only a line end moves: an arc's end can only turn along its
/// own circle, which would leave the joint open. Two exact runs have no plain end to move.
fn project_junction(a: &Run, b: &Run, p: Vec2) -> Option<(Vec2, f64, f64)> {
    let (seg, t, within) = match (a, b) {
        (Run::Exact { seg, t0, t1, .. }, Run::Plain(plain)) if plain.first().is_some_and(|(s, _)| matches!(s, Seg2::Line { .. })) => {
            let t = local_param(seg, p, *t1);
            (seg, t, t > *t0 && t <= 1.0)
        }
        (Run::Plain(plain), Run::Exact { seg, t0, t1, .. }) if plain.last().is_some_and(|(s, _)| matches!(s, Seg2::Line { .. })) => {
            let t = local_param(seg, p, *t0);
            (seg, t, t >= 0.0 && t < *t1)
        }
        _ => return None,
    };
    let q = seg.point_at(t);
    (within && q.is_finite() && q.dist(p) <= JUNCTION_TOL).then_some((q, t, t))
}

/// Parameter of the point of `s` nearest `p`, by Newton from `t`.
fn local_param(s: &Seg2, p: Vec2, mut t: f64) -> f64 {
    for _ in 0..30 {
        let (q, d) = (s.point_at(t), s.derivative(t));
        let dd = d.dot(d);
        if dd < 1e-300 {
            break;
        }
        let step = (p - q).dot(d) / dd;
        t += step;
        if step.abs() < 1e-15 {
            break;
        }
    }
    t
}

/// A uniform grid over a set of boxes (about one box per cell), for neighbour queries.
struct Grid {
    lo: Vec2,
    size: f64,
}

impl Grid {
    fn new(boxes: &[solidcraft_geom::Aabb2]) -> Grid {
        let all = boxes.iter().fold(solidcraft_geom::Aabb2::EMPTY, |a, b| a.union(b));
        let (lo, hi) = (all.min, all.max);
        if !(lo.is_finite() && hi.is_finite()) {
            return Grid { lo: Vec2::ZERO, size: 1.0 };
        }
        let ext = (hi.x - lo.x).max(hi.y - lo.y).max(1e-9);
        let per_side = (boxes.len() as f64).sqrt().ceil().clamp(1.0, 512.0);
        Grid { lo, size: ext / per_side }
    }
    fn cell(&self, p: Vec2) -> (i64, i64) {
        (((p.x - self.lo.x) / self.size).floor() as i64, ((p.y - self.lo.y) / self.size).floor() as i64)
    }
    /// Cells a box covers; None for boxes spanning too many (they are checked against all),
    /// including infinite or huge boxes whose cell span does not fit in an `i64`.
    fn cells(&self, b: &solidcraft_geom::Aabb2) -> Option<Vec<(i64, i64)>> {
        if !(b.min.is_finite() && b.max.is_finite()) {
            return None;
        }
        let (c0, c1) = (self.cell(b.min), self.cell(b.max));
        let span = |lo: i64, hi: i64| hi.checked_sub(lo)?.checked_add(1);
        let count = span(c0.0, c1.0)?.checked_mul(span(c0.1, c1.1)?)?;
        if count > 2048 {
            return None;
        }
        let mut out = Vec::new();
        for x in c0.0..=c1.0 {
            for y in c0.1..=c1.1 {
                out.push((x, y));
            }
        }
        Some(out)
    }
}

/// Signed curvature at the start of a segment (left turns positive).
fn curvature(s: &Seg2) -> f64 {
    match *s {
        Seg2::Line { .. } => 0.0,
        Seg2::Arc { radius, sweep, .. } => sweep.signum() / radius.max(1e-12),
        Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => {
            let (d1, h) = (s.derivative(0.0), 1e-5);
            let d2 = (s.derivative(h) - d1) / h;
            d1.cross(d2) / d1.len().det_powi(3).max(1e-300)
        }
    }
}

/// The piece a loop takes at a corner: of the pieces `leaving` it (each with its tag), the first
/// clockwise turn from the way back, `back` (the angle of the arriving piece's end tangent run
/// back), the arriving piece bending `kt` run back and `reach` long. Directions are compared a
/// short way along each piece (curvature decides between equal tangents, e.g. a line tangent to
/// an arc, or an arc leaving back along the arriving line). Tangents that [`leave_same_way`] are
/// equal: a solved tangency leaves them that far apart either way, and the turn the round-off
/// picked lost every region at a corner where two arcs leave along one line. Of equal turns the
/// first in `leaving` is taken.
fn first_turn<T: Copy>(back: f64, kt: f64, reach: f64, leaving: impl IntoIterator<Item = (Seg2, T)>) -> Option<T> {
    first_turn_by(back, kt, reach, leaving, |_, _| None)
}

// Use the order of the exact branches for tangents at a common end.
// A missing first tag refers to the reverse of the incoming edge.
fn first_turn_by<T: Copy>(
    back: f64,
    kt: f64,
    reach: f64,
    leaving: impl IntoIterator<Item = (Seg2, T)>,
    order: impl Fn(Option<T>, T) -> Option<std::cmp::Ordering>,
) -> Option<T> {
    // (clockwise turn from the way back, curvature, chord, tag)
    let mut turns: Vec<(f64, f64, f64, T)> = Vec::new();
    for (os, o) in leaving {
        let (k, length) = (curvature(&os), chord(&os));
        let mut raw = clockwise_turn(back, &os);
        // Leaving along the way back: just clockwise of it when it bends away to the right of
        // it, a whole turn round otherwise.
        if leave_same_way(raw.min(TAU - raw), kt - k, reach.min(length)) {
            raw = if order(None, o).map_or(kt - k > 1e-12, |cmp| cmp.is_gt()) { 0.0 } else { TAU };
        }
        turns.push((raw, k, length, o));
    }
    // Of the first turns, the one bending most to the left comes first; between equal bends (two
    // lines) the tangents decide.
    let first = turns.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0));
    turns
        .into_iter()
        .filter(|t| first.is_some_and(|f| leave_same_way(t.0 - f.0, t.1 - f.1, t.2.min(f.2))))
        .min_by(|a, b| order(Some(b.3), a.3).unwrap_or_else(|| b.1.total_cmp(&a.1).then(a.0.total_cmp(&b.0))))
        .map(|t| t.3)
}

/// Whether the pieces leaving one corner are all straight, no two of them the same way.
fn turns_are_clear(leaving: impl Iterator<Item = Seg2>) -> bool {
    let angles: Option<Vec<f64>> = leaving.map(|s| matches!(s, Seg2::Line { .. }).then(|| s.start_tangent().angle())).collect();
    let Some(mut angles) = angles else { return false };
    angles.sort_by(f64::total_cmp);
    let around = angles.first().zip(angles.last()).map(|(a, b)| a + TAU - b);
    angles.windows(2).map(|w| w[1] - w[0]).chain(around).all(|gap| gap > TANGENT_ANGLE_TOL)
}

/// Profiles of the drawn geometry only: linked reference curves (projections, intersections)
/// are left out; text outlines count as drawn.
pub fn find_drawn_profiles(sk: &Sketch) -> Vec<Profile> {
    match drawn_sketch(sk) {
        None => find_profiles(sk),
        Some(d) => find_profiles(&d),
    }
}

/// The sketch with its linked reference curves (projections; not intersections or text) made
/// construction, as [`find_drawn_profiles`] searches it; `None` when it has none to leave out.
pub fn drawn_sketch(sk: &Sketch) -> Option<Sketch> {
    if sk.links.iter().all(|l| l.kind == crate::LinkKind::Text) {
        return None;
    }
    let intersect_links: std::collections::HashSet<&str> =
        sk.links.iter().filter(|link| link.kind == crate::LinkKind::Intersect).map(|link| link.id.as_str()).collect();
    let mut d = sk.clone();
    for (ci, c) in d.curves.iter_mut().enumerate() {
        if c.link.as_ref().is_some_and(|link| !intersect_links.contains(link.as_str())) && !sk.is_text_curve(ci) {
            c.construction = true;
        }
    }
    Some(d)
}

/// A closed loop of drawn curves that crosses itself, and where (see [`crossing_loops`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossingLoop {
    /// The ids of the loop's curves, in sketch order.
    pub curves: Vec<String>,
    /// The pairs of its curves that cross, by id, each pair and the list in sketch order.
    pub crossings: Vec<(String, String)>,
}

/// Loops of more curves than this aren't checked (every pair of their curves is tried).
const MAX_CROSSING_LOOP_CURVES: usize = 1000;

/// The closed loops of drawn lines and arcs that cross themselves (#29849): loops in which each
/// end of a curve is the end of exactly one other curve (the same point, or one held on it by a
/// coincident constraint), and two of whose curves cross away from their ends. Such a loop bounds
/// several regions where one was drawn, and "every profile" takes each of them. A loop that only
/// touches itself is not one: a corner on another of its curves, two corners at one point (that
/// end then meets more than one other end), or a curve tangent to another. Construction,
/// centerline, infinite and linked curves, circles and free-form curves are left out. Computes no
/// geometry of its own: two curves whose boxes ([`solidcraft_geom::Seg2Geom::bounds`], widened by
/// [`ENDPOINT_JOIN_TOL`]) are apart can't cross, the crossings are [`intersections`] inside both
/// curves ([`Shape::param_on`]), and tangent curves are told by [`crate::curves_tangent_within`].
pub fn crossing_loops(sk: &Sketch) -> Vec<CrossingLoop> {
    let mut pieces: Vec<(usize, Shape, usize, usize)> = Vec::new();
    for (ci, c) in sk.curves.iter().enumerate() {
        if c.construction || c.centerline || c.infinite || c.link.is_some() {
            continue;
        }
        let (a, b) = match &c.kind {
            CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => (*a, *b),
            _ => continue,
        };
        if let Some(shape) = sk.shape(ci) {
            pieces.push((ci, shape, a, b));
        }
    }
    // The corners: the sketch's points, those a coincident constraint holds together as one.
    let points = pieces.iter().flat_map(|&(_, _, a, b)| [a, b]).chain(sk.constraints.iter().flat_map(|c| match c.kind {
        crate::ConstraintKind::Coincident { p, q } => vec![p, q],
        _ => Vec::new(),
    }));
    let size = points.max().map_or(0, |m| m + 1);
    let mut corner: Vec<usize> = (0..size).collect();
    for c in &sk.constraints {
        if let crate::ConstraintKind::Coincident { p, q } = c.kind {
            union(&mut corner, p, q);
        }
    }
    let ends: Vec<(usize, usize)> = pieces.iter().map(|&(_, _, a, b)| (find(&mut corner, a), find(&mut corner, b))).collect();
    let mut degree = vec![0usize; size];
    let mut loop_of: Vec<usize> = (0..pieces.len()).collect();
    let mut first_at: Vec<Option<usize>> = vec![None; size];
    for (k, &(a, b)) in ends.iter().enumerate() {
        for c in [a, b] {
            if let Some(d) = degree.get_mut(c) {
                *d += 1;
            }
            match first_at.get(c).copied().flatten() {
                Some(other) => union(&mut loop_of, other, k),
                None => {
                    if let Some(slot) = first_at.get_mut(c) {
                        *slot = Some(k);
                    }
                }
            }
        }
    }
    let mut loops: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for k in 0..pieces.len() {
        let root = find(&mut loop_of, k);
        loops.entry(root).or_default().push(k);
    }
    let two = |c: usize| degree.get(c) == Some(&2);
    let id = |k: usize| pieces.get(k).and_then(|p| sk.curves.get(p.0)).map(|c| c.id.clone()).unwrap_or_default();
    // Each piece's box, widened so that an axis-parallel line's box has an inside.
    let boxes: Vec<Option<Aabb2>> = pieces.iter().map(|p| sk.line_or_arc_seg(p.0).map(|s| s.bounds().inflated(ENDPOINT_JOIN_TOL))).collect();
    let apart = |x: usize, y: usize| matches!((boxes.get(x), boxes.get(y)), (Some(Some(bx)), Some(Some(by))) if !bx.overlaps(by));
    let cross = |x: usize, y: usize| {
        let (Some(px), Some(py)) = (pieces.get(x), pieces.get(y)) else { return false };
        !apart(x, y)
            && !crate::shape::curves_tangent_at(sk, px.0, py.0, ENDPOINT_JOIN_TOL)
            && intersections(&px.1, &py.1)
                .into_iter()
                .any(|p| px.1.param_on(p, ENDPOINT_JOIN_TOL).is_some() && py.1.param_on(p, ENDPOINT_JOIN_TOL).is_some())
    };
    let mut out = Vec::new();
    for members in loops.into_values() {
        let closed = members.iter().filter_map(|&k| ends.get(k)).all(|&(a, b)| a != b && two(a) && two(b));
        if !closed || !(2..=MAX_CROSSING_LOOP_CURVES).contains(&members.len()) {
            continue;
        }
        let mut crossings = Vec::new();
        for (i, &x) in members.iter().enumerate() {
            for &y in members.iter().skip(i + 1) {
                if cross(x, y) {
                    crossings.push((id(x), id(y)));
                }
            }
        }
        if !crossings.is_empty() {
            out.push(CrossingLoop { curves: members.iter().map(|&k| id(k)).collect(), crossings });
        }
    }
    out
}

/// The profiles without text counters: a profile bounded by text outlines alone that lies inside
/// an odd number of other such profiles is the counter of a letter (the hole of A, B, 8...),
/// which the letter's own profile already has as a hole. What "all profiles" means for text:
/// the letters, not the letters with their counters filled in.
pub fn without_text_counters(sk: &Sketch, profiles: Vec<Profile>) -> Vec<Profile> {
    let counters = text_counters(sk, &profiles);
    profiles.into_iter().zip(counters).filter(|(_, counter)| !*counter).map(|(p, _)| p).collect()
}

/// For each of `profiles`, whether it is the counter of a letter (see [`without_text_counters`]).
pub fn text_counters(sk: &Sketch, profiles: &[Profile]) -> Vec<bool> {
    let index: std::collections::HashMap<&str, usize> = sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let text_indices: Vec<usize> = profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            (!p.outer_curves.is_empty() && p.outer_curves.iter().all(|id| index.get(id.as_str()).is_some_and(|ci| sk.is_text_curve(*ci))))
                .then_some(i)
        })
        .collect();
    let mut counters = vec![false; profiles.len()];
    if text_indices.len() < 2 {
        return counters;
    }
    // Outer polylines, boxes, areas, and probes for text-only profiles, once.
    let polys: Vec<Ring<Vec2>> = text_indices.iter().filter_map(|&i| profiles.get(i).map(|p| p.region.outer.polyline(1e-3))).collect();
    let boxes: Vec<solidcraft_geom::Aabb2> = polys.iter().map(|pl| pl.bounds()).collect();
    let areas: Vec<f64> = text_indices.iter().filter_map(|&i| profiles.get(i).map(|p| p.region.outer.signed_area().abs())).collect();
    let probes: Vec<Option<Vec2>> = text_indices.iter().map(|&i| profiles.get(i).and_then(|p| p.region.outer.segs.first()).map(Seg2::mid)).collect();
    if areas.iter().any(|a| !a.is_finite()) {
        for (i, &orig_i) in text_indices.iter().enumerate() {
            let Some(probe) = probes.get(i).copied().flatten() else { continue };
            let ai = areas.get(i).copied().unwrap_or(0.0);
            let depth = (0..text_indices.len())
                .filter(|&j| {
                    j != i
                        && areas.get(j).copied().unwrap_or(0.0) > ai
                        && boxes.get(j).is_some_and(|b| b.contains(probe))
                        && polys.get(j).is_some_and(|pl| pl.contains(probe))
                })
                .count();
            if let Some(slot) = counters.get_mut(orig_i) {
                *slot = depth % 2 == 1;
            }
        }
    } else {
        // Sweep along x keeping active text loops sorted by (area, index), matching `assemble`.
        let mut box_order: Vec<usize> = (0..text_indices.len()).filter(|&j| boxes.get(j).is_some_and(|b| !b.is_empty())).collect();
        box_order.sort_by(|&a, &b| {
            let ax = boxes.get(a).map_or(f64::INFINITY, |box_a| box_a.min.x);
            let bx = boxes.get(b).map_or(f64::INFINITY, |box_b| box_b.min.x);
            ax.total_cmp(&bx)
        });
        let mut probe_order: Vec<usize> =
            (0..text_indices.len()).filter(|&i| probes.get(i).copied().flatten().is_some_and(|p| p.is_finite())).collect();
        probe_order.sort_by(|&a, &b| {
            let ax = probes.get(a).copied().flatten().map_or(f64::INFINITY, |pa| pa.x);
            let bx = probes.get(b).copied().flatten().map_or(f64::INFINITY, |pb| pb.x);
            ax.total_cmp(&bx)
        });
        let mut active: Vec<usize> = Vec::new();
        let mut next_box = 0usize;
        for i in probe_order {
            let Some(probe) = probes.get(i).copied().flatten() else { continue };
            let Some(&ai) = areas.get(i) else { continue };
            active.retain(|&j| boxes.get(j).is_some_and(|b| b.max.x >= probe.x));
            while let Some(&j) = box_order.get(next_box) {
                if boxes.get(j).is_some_and(|b| b.min.x <= probe.x) {
                    next_box += 1;
                    if boxes.get(j).is_some_and(|b| b.max.x >= probe.x) {
                        let aj = areas.get(j).copied().unwrap_or(0.0);
                        let pos = active.partition_point(|&k| {
                            let ak = areas.get(k).copied().unwrap_or(0.0);
                            ak.total_cmp(&aj).then_with(|| k.cmp(&j)).is_lt()
                        });
                        active.insert(pos, j);
                    }
                } else {
                    break;
                }
            }
            let start = active.partition_point(|&j| areas.get(j).copied().unwrap_or(0.0) <= ai);
            let depth = active
                .get(start..)
                .unwrap_or(&[])
                .iter()
                .filter(|&&j| {
                    j != i
                        && boxes.get(j).is_some_and(|b| (b.min.y..=b.max.y).contains(&probe.y))
                        && polys.get(j).is_some_and(|pl| pl.contains(probe))
                })
                .count();
            if let Some(&orig_i) = text_indices.get(i)
                && let Some(slot) = counters.get_mut(orig_i)
            {
                *slot = depth % 2 == 1;
            }
        }
    }
    counters
}

/// Curves above which [`enclosed_gaps`] does not look for drawn loops (it then finds no gap).
const MAX_GAP_CURVES: usize = 20_000;

/// Which of `profiles` are gaps between drawn loops: regions that closed loops crossing each
/// other shut off, but that lie inside none of those loops. The middle of four closed strips
/// laid out as a # is one (#19963). A drawn loop is a circle or another closed curve, or a run of
/// curves end to end that closes with exactly two curve ends at each corner. A profile is a gap
/// when every curve of its outer loop belongs to such a loop and no loop of their group holds it.
/// The group is the loops that bound a profile together, joined through every such profile, so
/// loops that cross each other (two loops that meet only at a point are not joined by that). An
/// outline that crosses none of them is not in the group: it counts only through nesting. The
/// centre cell of a 3 x 3 grid of overlapping squares is bounded by
/// four squares that do not hold it, but the middle square holds it, so it is no gap (#24857).
/// A profile bounded in part by any other curve (a line that crosses the drawing, a branch) is
/// never a gap, so regions that open curves close off stay as they are.
pub fn enclosed_gaps(sk: &Sketch, profiles: &[Profile]) -> Vec<bool> {
    if sk.curves.len() > MAX_GAP_CURVES {
        return vec![false; profiles.len()];
    }
    every_enclosed_gap(sk, profiles, true)
}

/// [`enclosed_gaps`] for a sketch of any size: what a feature that saved a default pick needs on
/// every rebuild, so that a sketch growing past the limit never fills a gap it kept (#33362).
/// With `fill_twice_covered` a loop holds what it winds round a nonzero number of times (#31336);
/// without it, what it goes round an odd number of times, as designs saved before that did.
pub fn every_enclosed_gap(sk: &Sketch, profiles: &[Profile], fill_twice_covered: bool) -> Vec<bool> {
    let none = vec![false; profiles.len()];
    let loops = drawn_loops(sk, profiles);
    if loops.is_empty() {
        return none;
    }
    let mut loop_of: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (l, (curves, _)) in loops.iter().enumerate() {
        for ci in curves {
            if let Some(c) = sk.curves.get(*ci) {
                loop_of.insert(c.id.as_str(), l);
            }
        }
    }
    // The drawn loops around each profile's outer loop; `None` when another curve bounds it too.
    let arounds: Vec<Option<HashSet<usize>>> = profiles
        .iter()
        .map(|p| {
            if p.outer_curves.is_empty() {
                return None;
            }
            p.outer_curves.iter().map(|id| loop_of.get(id.as_str()).copied()).collect()
        })
        .collect();
    // Loops that bound one profile together cross each other: one group, joined through every
    // such profile.
    let mut group: Vec<usize> = (0..loops.len()).collect();
    for around in arounds.iter().flatten() {
        let mut ls = around.iter();
        if let Some(&first) = ls.next() {
            for &l in ls {
                union(&mut group, first, l);
            }
        }
    }
    let mut members: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for l in 0..loops.len() {
        members.entry(find(&mut group, l)).or_default().push(l);
    }
    // Each loop's polyline (as `Loop2::contains` builds it) and box, once.
    let polys: Vec<Ring<Vec2>> = loops.iter().map(|(_, lp)| lp.polyline(1e-3)).collect();
    let boxes: Vec<Aabb2> = polys.iter().map(|pl| pl.bounds()).collect();
    let inside = |pl: &Ring<Vec2>, probe: Vec2| if fill_twice_covered { pl.contains_nonzero(probe) } else { pl.contains(probe) };
    profiles
        .iter()
        .zip(&arounds)
        .map(|(p, around)| {
            let Some(around) = around else { return false };
            let Some(probe) = p.interior_probe() else { return false };
            let holds = |l: usize| {
                // Chords can miss a thin spline region or cover a gap.
                // Count turns on the curves for both fill rules.
                if p.has_exact_outer()
                    && let Some((_, lp)) = loops.get(l)
                    && let Some(turns) = solidcraft_kernel::affine::loop_winding(lp, probe)
                {
                    return if fill_twice_covered { turns != 0 } else { turns % 2 != 0 };
                }
                boxes.get(l).is_none_or(|b| b.contains(probe)) && polys.get(l).is_none_or(|pl| inside(pl, probe))
            };
            if around.iter().any(|l| holds(*l)) {
                return false;
            }
            // A loop of the group that does not bound the profile may still hold it: the middle
            // square of a 3 x 3 grid of overlapping squares holds the centre cell (#24857).
            let Some(&first) = around.iter().next() else { return false };
            let Some(others) = members.get(&find(&mut group, first)) else { return false };
            !others.iter().any(|l| !around.contains(l) && holds(*l))
        })
        .collect()
}

/// The sketch's closed drawn loops, each as its curves and the loop they make: closed curves on
/// their own, and runs of open curves end to end through corners where exactly two curve ends
/// meet (ends within [`ENDPOINT_JOIN_TOL`] are one corner).
fn drawn_loops(sk: &Sketch, profiles: &[Profile]) -> Vec<(Vec<usize>, Loop2)> {
    let exact: HashSet<_> = profiles.iter().filter(|p| p.has_exact_outer()).flat_map(|p| &p.outer_curves).collect();
    let segments = |ci: usize| {
        if sk.curves.get(ci).is_some_and(|c| exact.contains(&c.id))
            && let Some(segs) = sk.exact_segs(ci)
        {
            return segs;
        }
        sk.segs(ci)
    };
    let mut out = Vec::new();
    // Corners: positions of curve ends, found through a grid of cells ENDPOINT_JOIN_TOL wide.
    let mut corners: Vec<Vec2> = Vec::new();
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    let cell = |p: Vec2| ((p.x / ENDPOINT_JOIN_TOL).floor() as i64, (p.y / ENDPOINT_JOIN_TOL).floor() as i64);
    let mut corner = |p: Vec2| -> usize {
        let (cx, cy) = cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(found) =
                    grid.get(&(cx + dx, cy + dy)).and_then(|v| v.iter().find(|i| corners.get(**i).is_some_and(|q| q.dist(p) <= ENDPOINT_JOIN_TOL)))
                {
                    return *found;
                }
            }
        }
        corners.push(p);
        let i = corners.len() - 1;
        grid.entry((cx, cy)).or_default().push(i);
        i
    };
    // Open curves by their end corners.
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    for (ci, c) in sk.curves.iter().enumerate() {
        if c.construction || c.centerline || c.infinite {
            continue;
        }
        match c.kind.ends() {
            None => {
                let segs = segments(ci);
                if !segs.is_empty() {
                    out.push((vec![ci], Loop2 { segs }));
                }
            }
            Some((a, b)) => {
                let (Some(pa), Some(pb)) = (sk.point(a), sk.point(b)) else { continue };
                if !pa.is_finite() || !pb.is_finite() {
                    continue;
                }
                let (u, v) = (corner(pa), corner(pb));
                open.push((ci, u, v));
            }
        }
    }
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); corners.len()];
    for (k, (_, u, v)) in open.iter().enumerate() {
        if let Some(list) = at.get_mut(*u) {
            list.push(k);
        }
        if let Some(list) = at.get_mut(*v) {
            list.push(k);
        }
    }
    let mut used = vec![false; open.len()];
    for first in 0..open.len() {
        if used.get(first).copied().unwrap_or(true) {
            continue;
        }
        let Some(&(_, start, _)) = open.get(first) else { continue };
        // Walk from `first`'s start corner along curves through corners of exactly two ends.
        let mut run: Vec<(usize, bool)> = Vec::new();
        let (mut k, mut from) = (first, start);
        let mut closed = false;
        for _ in 0..open.len() {
            let Some(&(_, u, v)) = open.get(k) else { break };
            if used.get(k).copied().unwrap_or(true) {
                break;
            }
            if let Some(flag) = used.get_mut(k) {
                *flag = true;
            }
            let reversed = from != u;
            run.push((k, reversed));
            let far = if reversed { u } else { v };
            if far == start {
                closed = true;
                break;
            }
            let Some(ends) = at.get(far).filter(|e| e.len() == 2) else { break };
            let Some(&next) = ends.iter().find(|e| **e != k) else { break };
            (k, from) = (next, far);
        }
        // A closed run needs its start corner to hold exactly two ends too.
        if !closed || at.get(start).is_none_or(|e| e.len() != 2) {
            continue;
        }
        let mut curves = Vec::with_capacity(run.len());
        let mut segs = Vec::new();
        for (k, reversed) in run {
            let Some(&(ci, _, _)) = open.get(k) else { continue };
            curves.push(ci);
            let piece = segments(ci);
            if reversed {
                segs.extend(piece.iter().rev().map(Seg2::reversed));
            } else {
                segs.extend(piece);
            }
        }
        if !segs.is_empty() {
            out.push((curves, Loop2 { segs }));
        }
    }
    out
}

/// Find all closed profiles of a sketch. Curves are split where other curves end on them or
/// cross them, like a drawing would be read.
pub fn find_profiles(sk: &Sketch) -> Vec<Profile> {
    find_profiles_checked(sk).profiles
}

/// [`find_profiles`] with the drawn curves alone: no construction line or centerline is tried as a
/// missing side.
pub fn find_profiles_without_closing_lines(sk: &Sketch) -> Vec<Profile> {
    search_without_closing_lines(sk, MAX_EDGES, true, true).profiles
}

/// The profiles of a sketch, and whether some were possibly left out.
#[derive(Clone, Debug, Default)]
pub struct ProfileSearch {
    pub profiles: Vec<Profile>,
    /// A group of touching curves was too large to search completely (more than
    /// [`MAX_PROFILE_EDGES`] pieces), so some of its profiles may be missing or not split where
    /// curves cross. The caller should say so rather than drop profiles silently.
    pub incomplete: bool,
    /// IDs of curves that the search could not resolve. If the search for
    /// spline crossings fails, the set can include all curve IDs in an island.
    /// A missing loop can leave no profile to mark.
    pub unresolved_curves: HashSet<String>,
}

/// Pieces one group of touching curves may be cut into before its profile search stops.
pub const MAX_PROFILE_EDGES: usize = MAX_EDGES;

/// [`find_profiles`], also telling whether the search was cut short.
///
/// The search runs island by island: curves whose (slightly enlarged) bounds do not touch any
/// curve of another group cannot cut, join or overlap it, so each group's loops are found on
/// their own, and remembered by a fingerprint of the group's geometry. Dragging one letter of a
/// large imported logo then traces only that letter again (#6896). The loops are nested into
/// profiles over the whole sketch afterwards, so a contour inside another one without touching
/// it still becomes its hole, and the profiles, their order and their curve ids are the ones a
/// single search over the whole sketch finds.
pub fn find_profiles_checked(sk: &Sketch) -> ProfileSearch {
    search(sk, MAX_EDGES, true, true)
}

#[cfg(test)]
fn find_profiles_bounded(sk: &Sketch, max_edges: usize) -> Vec<Profile> {
    search(sk, max_edges, true, true).profiles
}

type BezierDefinition = (u8, Vec<(u64, u64)>);

/// Exact single-span control-spline data, independent of direction and point IDs. Other spline
/// modes can depend on knots, weights or handles; multi-span conversion can round differently
/// on reversal. Keep those unchanged, and never infer duplicates from sampled chords.
fn bezier_definition(sk: &Sketch, kind: &CurveKind) -> Option<BezierDefinition> {
    let CurveKind::Spline { pts, control: true, degree, periodic: false, nurbs: None, handles } = kind else { return None };
    if !handles.is_empty() || !(1..=MAX_BEZIER_DEGREE).contains(&usize::from(*degree)) || pts.len() != usize::from(*degree) + 1 {
        return None;
    }
    let bits = |v: f64| if v == 0.0 { 0 } else { v.to_bits() };
    let mut points: Vec<(u64, u64)> = pts
        .iter()
        .map(|i| {
            let p = sk.point(*i)?;
            p.is_finite().then(|| (bits(p.x), bits(p.y)))
        })
        .collect::<Option<_>>()?;
    if points.iter().rev().cmp(points.iter()).is_lt() {
        points.reverse();
    }
    Some((*degree, points))
}

/// The curves profile finding searches, in sketch order.
/// Construction/centerline curves are left out here; one that closes an otherwise open
/// loop is tried by `search` only when no profile was found at all.
fn searched_curves(sk: &Sketch) -> Vec<usize> {
    // Repeated SVG outlines contribute one graph boundary. Keep the first curve's identity,
    // and retain all source curves in the sketch so editing a duplicate can separate it again.
    let mut definitions = HashSet::new();
    sk.curves
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.construction && !c.centerline && !c.infinite)
        .filter(|(_, c)| bezier_definition(sk, &c.kind).is_none_or(|key| definitions.insert(key)))
        .map(|(i, _)| i)
        .collect()
}

/// Construction/centerline lines and arcs that could close an otherwise open profile:
/// both ends meet a loose end (a real curve end no other real curve touches), so a
/// helper line between two corners, or a projected (linked) edge, never counts.
fn closing_line_candidates(sk: &Sketch) -> Vec<usize> {
    let ends = |c: &Curve| {
        let (a, b) = c.kind.ends()?;
        let (pa, pb) = (sk.point(a)?, sk.point(b)?);
        (pa.is_finite() && pb.is_finite()).then_some((pa, pb))
    };
    let candidates: Vec<(usize, (Vec2, Vec2))> = sk
        .curves
        .iter()
        .enumerate()
        .filter(|(_, c)| (c.construction || c.centerline) && !c.infinite && c.link.is_none())
        .filter(|(_, c)| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. }))
        .filter_map(|(i, c)| Some((i, ends(c)?)))
        .filter(|(_, (a, b))| a.dist(*b) > MERGE_TOL)
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let real_ends: Vec<Vec2> =
        sk.curves.iter().filter(|c| !(c.construction || c.centerline || c.infinite)).filter_map(ends).flat_map(|(a, b)| [a, b]).collect();
    // A loose end is touched by exactly one real curve end: its own. A corner where
    // two real curves meet is not loose, so a helper line drawn corner to corner (to
    // measure from, say) cannot become a side and reshape a saved profile. Asked only of
    // the ends a candidate meets: comparing every end with every other took a second on an
    // open run of 9,000 lines.
    let near = |p: Vec2| real_ends.iter().filter(move |q| p.dist(**q) <= ENDPOINT_JOIN_TOL);
    let meets_loose_end = |p: Vec2| near(p).any(|q| near(*q).count() == 1);
    candidates.into_iter().filter(|(_, (a, b))| meets_loose_end(*a) && meets_loose_end(*b)).map(|(i, _)| i).collect()
}

fn search(sk: &Sketch, max_edges: usize, split: bool, cached: bool) -> ProfileSearch {
    let first = search_without_closing_lines(sk, max_edges, split, cached);
    if !first.profiles.is_empty() {
        return first;
    }
    // No closed profile at all: retry once with the lines that could close one treated as
    // real curves. Sketches that already have a profile never reach this, so their profiles,
    // holes and text counters are exactly the ones the plain search found.
    let candidates = closing_line_candidates(sk);
    if candidates.is_empty() {
        return first;
    }
    let mut with_closing = sk.clone();
    for &ci in &candidates {
        if let Some(c) = with_closing.curves.get_mut(ci) {
            c.construction = false;
            c.centerline = false;
        }
    }
    let retry = search_without_closing_lines(&with_closing, max_edges, split, cached);
    let candidate_ids: std::collections::HashSet<&str> = candidates.iter().filter_map(|&ci| sk.curves.get(ci).map(|c| c.id.as_str())).collect();
    let profiles: Vec<Profile> = retry
        .profiles
        .into_iter()
        .filter(|p| p.outer_curves.iter().chain(p.hole_curves.iter().flatten()).any(|id| candidate_ids.contains(id.as_str())))
        .collect();
    let mut unresolved_curves = first.unresolved_curves;
    unresolved_curves.extend(retry.unresolved_curves);
    ProfileSearch { incomplete: first.incomplete || retry.incomplete, profiles, unresolved_curves }
}

fn search_without_closing_lines(sk: &Sketch, max_edges: usize, split: bool, cached: bool) -> ProfileSearch {
    let curves = searched_curves(sk);
    let groups = if split { islands(sk, &curves) } else { vec![curves] };
    // The islands this search finds or puts are not dropped for its later ones.
    let since = if cached { island_cache::now() } else { 0 };
    let found: Vec<Arc<Island>> = groups
        .iter()
        .map(|group| {
            if !cached {
                return Arc::new(island_drawn_once(sk, group, max_edges));
            }
            let key = fingerprint(sk, group, max_edges);
            if let Some(hit) = island_cache::get(key) {
                return hit;
            }
            let island = Arc::new(island_drawn_once(sk, group, max_edges));
            island_cache::put(key, &island, since);
            island
        })
        .collect();
    let mut profiles = assemble(sk, &found);
    // Keep the profile order. Reject point picks in a face whose boundary
    // or hole the graph could not trace, including the surrounding square.
    let mut unresolved_curves = HashSet::new();
    if found.iter().any(|i| !i.unresolved.is_empty()) {
        let crossed: std::collections::HashMap<_, _> =
            found.iter().flat_map(|i| &i.crossed).filter_map(|(&ci, points)| Some((&sk.curves.get(ci)?.id, points))).collect();
        let mut ends = Vec::new();
        for &ci in found.iter().flat_map(|i| &i.unresolved) {
            let Some(c) = sk.curves.get(ci) else { continue };
            unresolved_curves.insert(c.id.clone());
            if let Some((a, b)) = c.kind.ends() {
                let cubic = sk.exact_segs(ci).and_then(|segs| {
                    let &[Seg2::Cubic { p0, p1, p2, p3 }] = segs.as_slice() else { return None };
                    Some([p0, p1, p2, p3])
                });
                ends.extend([sk.point(a), sk.point(b)].into_iter().flatten().map(|q| (q, cubic)));
            }
        }
        let resolved = |p: &Profile| {
            // A line can cross an unresolved spline in one place and
            // bound another face far away. Exclude only the affected piece.
            let ids = std::iter::once(&p.outer_curves).chain(&p.hole_curves);
            if p.region.loops().zip(ids).any(|(lp, ids)| {
                ids.iter().any(|id| {
                    unresolved_curves.contains(id)
                        || crossed.get(id).is_some_and(|points| points.iter().any(|&q| lp.segs.iter().any(|s| s.distance_to(q) <= MERGE_TOL)))
                })
            }) {
                return false;
            }
            let bounds = p.hull.get_or_init(|| hull_box(&p.region.outer));
            ends.iter().all(|&(q, cubic)| {
                bounds.is_some_and(|b| clearly_excludes(&b, q))
                    || solidcraft_kernel::affine::loop_holds(&p.region.outer, q) == Some(false)
                    || p.region.holes.iter().any(|h| solidcraft_kernel::affine::loop_holds(h, q) == Some(true))
                    || bounds.zip(cubic).is_some_and(|(b, c)| cad_geom::profile::cubic_outside_at_corner(&p.region.outer, b, q, c))
            })
        };
        for profile in &mut profiles {
            profile.unresolved_boundary = !resolved(profile);
        }
    }
    ProfileSearch { incomplete: found.iter().any(|i| i.incomplete), unresolved_curves, profiles }
}

/// How the walk round the regions turns where pieces of several free-form curves meet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turns {
    /// By the curves the pieces stand for.
    ByCurves,
    /// By the pieces as they are, where all of them are straight: two curves a hair apart cross at
    /// angles too shallow to tell a chord of one from the other (#38165).
    ByPieces,
}

/// [`island_loops`], found again with [`Turns::ByPieces`] where that brings an area back (#38165),
/// and without the curves drawn a second time a hair off the first ([`Drawings`], #38512) where
/// that does, or leaves the same area without the crumbs between the two drawings. Regions found
/// whole at first stay as they are.
fn island_drawn_once(sk: &Sketch, curves: &[usize], max_edges: usize) -> Island {
    let all = island_loops(sk, curves, max_edges, Turns::ByCurves);
    let free_form = |ci: &&usize| {
        sk.curves.get(**ci).is_some_and(|c| !matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. } | CurveKind::Circle { .. }))
    };
    let area = |i: &Island| i.loops.iter().map(|l| l.area).sum::<f64>();
    // The most that a strip between two drawings of the same outline can hold.
    let strip = |i: &Island| i.loops.iter().flat_map(|l| &l.lp.segs).map(Seg2::length).sum::<f64>() * APART;
    let crumb = |l: &IslandLoop| l.area <= l.lp.segs.iter().map(Seg2::length).sum::<f64>() * APART;
    // Lines and arcs drawn twice next to nothing apart can lose their whole area, or keep crumbs
    // beside it: their corners are then too near each other to be told apart.
    let straight = curves.iter().filter(free_form).nth(1).is_none();
    let settled = all.whole && !all.loose;
    if straight && settled && !all.loops.iter().any(crumb) {
        return all;
    }
    let only_crumbs = straight && !settled && area(&all) <= strip(&all);
    let by_pieces = if all.whole || straight { None } else { Some(island_loops(sk, curves, max_edges, Turns::ByPieces)) };
    let better = by_pieces.filter(|b| !b.incomplete && area(b) > area(&all) + strip(b) && all.same_spline_regions(b));
    let all = better.unwrap_or(all);
    let Some(mut drawings) = Drawings::new(sk, curves, only_crumbs) else { return all };
    let found = [LeaveOut::Crossing, LeaveOut::Any].into_iter().find_map(|leave_out| {
        let one = island_loops(sk, &drawings.once(leave_out)?, max_edges, Turns::ByPieces);
        let strip = strip(&one);
        let found_again = area(&one) > area(&all) + strip;
        let without_crumbs = leave_out == LeaveOut::Crossing && one.loops.len() < all.loops.len() && area(&one) >= area(&all) - strip;
        // A loop that goes from one drawing over to the other crosses itself: its body is a crumb.
        let whole_again =
            leave_out == LeaveOut::Crossing && one.whole && !all.whole && one.loops.len() <= all.loops.len() && area(&one) >= area(&all) - strip;
        (!one.incomplete && (found_again || without_crumbs || whole_again) && all.same_spline_regions(&one)).then_some(one)
    });
    let Some(mut one) = found else { return all };
    // A pick saved with the names of the second drawing's curves still finds its area.
    let id = |ci: usize| sk.curves.get(ci).map(|c| c.id.as_str());
    let used: std::collections::HashSet<&str> = one.loops.iter().flat_map(|l| &l.ids).map(String::as_str).collect();
    let beside: std::collections::HashMap<&str, Vec<String>> = drawings
        .beside(|k| id(k).is_some_and(|name| used.contains(name)))
        .iter()
        .filter_map(|(k, others)| Some((id(*k)?, others.iter().filter_map(|o| id(*o)).map(str::to_string).collect())))
        .collect();
    for l in &mut one.loops {
        l.alternates.resize(l.ids.len(), Vec::new());
        for (name, others) in l.ids.iter().zip(&mut l.alternates) {
            others.extend(beside.get(name.as_str()).into_iter().flatten().cloned());
        }
    }
    one
}

/// One island's closed loops, and whether its search was cut short.
#[derive(Default)]
struct Island {
    loops: Vec<IslandLoop>,
    incomplete: bool,
    unresolved: HashSet<usize>,
    crossed: std::collections::HashMap<usize, Vec<Vec2>>,
    /// Whether the walk went round every region its curves enclose ([`walks_every_region`]), with
    /// no sliver dropped.
    whole: bool,
    /// Whether an edge was left out because it leads nowhere.
    loose: bool,
}

impl Island {
    /// A retry by chords or without a second drawing can recover other
    /// outlines. It cannot resolve a failed intersection or replace the
    /// regions along cubics with common ends by a similar total area.
    fn same_spline_regions(&self, retry: &Self) -> bool {
        fn boundaries(island: &Island) -> impl Iterator<Item = (&[String], &Loop2)> {
            island.loops.iter().filter(|l| l.shared_cubic).map(|l| (l.ids.as_slice(), &l.lp))
        }
        self.unresolved.is_empty() && retry.unresolved.is_empty() && boundaries(self).eq(boundaries(retry))
    }
}

struct IslandLoop {
    lp: Loop2,
    /// A side is a single cubic with both ends in common with another spline.
    shared_cubic: bool,
    // None for a loop in a component with paired cubics. Test the original
    // boundary both when nesting holes and when picking a region.
    poly: Option<Ring<Vec2>>,
    ids: Vec<String>,
    outer_edges: Vec<(usize, usize)>,
    /// One source per segment of `lp.segs`, in the loop's direction of travel.
    seg_sources: Vec<LoopSegSource>,
    /// For each piece of `ids`, the other curves lying on it ([`without_overlaps`]).
    alternates: Vec<Vec<String>>,
    split_from: Option<Arc<SplitBoundary>>,
    /// Connected component within the island (loops of one component never nest).
    comp: usize,
    /// Component before removing bridges of self-crossing splines.
    drawing_comp: usize,
    complete: Option<Vec<String>>,
    /// Place in the order a search over the whole sketch finds loops: (0, circle curve, 0) for a
    /// whole circle, (1, curve of the first edge, first half-edge) for a traced face.
    key: (u8, usize, usize),
    bounds: solidcraft_geom::Aabb2,
    area: f64,
}

impl IslandLoop {
    fn new(lp: Loop2, ids: Vec<String>, comp: usize, complete: Option<Vec<String>>, key: (u8, usize, usize), paired: bool) -> IslandLoop {
        let poly = (!paired || !solidcraft_kernel::HAS_KERNEL).then(|| lp.polyline(CONTAINS_TOL));
        let bounds = match &poly {
            Some(ring) => ring.bounds(),
            None => hull_box(&lp).unwrap_or(Aabb2 { min: Aabb2::EMPTY.max, max: Aabb2::EMPTY.min }),
        };
        let area = lp.signed_area().abs();
        IslandLoop {
            lp,
            shared_cubic: false,
            poly,
            ids,
            outer_edges: Vec::new(),
            seg_sources: Vec::new(),
            alternates: Vec::new(),
            split_from: None,
            comp,
            drawing_comp: comp,
            complete,
            key,
            bounds,
            area,
        }
    }

    fn encloses(&self, child: &Loop2, probe: Vec2) -> bool {
        match &self.poly {
            Some(ring) => ring.contains(probe),
            // Separate loops can touch at both ends of a diameter. Use
            // another boundary point only if the first is a contact.
            None => {
                std::iter::once(probe)
                    .chain(child.segs.iter().flat_map(|s| [s.start(), s.point_at(0.25), s.point_at(0.75)]))
                    .find_map(|p| solidcraft_kernel::affine::loop_holds(&self.lp, p))
                    == Some(true)
            }
        }
    }

    fn with_seg_sources(mut self, seg_sources: Vec<LoopSegSource>) -> IslandLoop {
        self.seg_sources = seg_sources;
        self
    }

    fn with_alternates(mut self, alternates: Vec<Vec<String>>) -> IslandLoop {
        self.alternates = alternates;
        self
    }

    /// Rough size, for bounding the cache.
    fn weight(&self) -> usize {
        let shared = self.split_from.as_ref().map_or(0, |split| split.curves.len().div_ceil(split.pieces));
        self.lp.segs.len()
            + self.poly.as_ref().map_or(0, |p| p.len())
            + self.ids.len()
            + self.outer_edges.len()
            + self.seg_sources.len()
            + self.alternates.iter().map(Vec::len).sum::<usize>()
            + shared
            + 1
    }
}

/// Signed distance of `q` from `shape`: to the left of a line, outside a circle.
fn side_of(shape: &Shape, q: Vec2) -> f64 {
    match *shape {
        Shape::Line { a, b } => {
            let d = b - a;
            let len = d.len();
            if len > 0.0 { d.cross(q - a) / len } else { q.dist(a) }
        }
        Shape::Round { c, r, .. } => q.dist(c) - r,
    }
}

/// The part of the free-form segment `seg` from `from` to `to` (two points on it), in that
/// direction; `None` when either point lies further than `tol` from the segment or the two are
/// one point of it.
fn exact_between(seg: &Seg2, from: Vec2, to: Vec2, tol: f64) -> Option<Seg2> {
    let (t0, t1) = (seg.closest_param(from), seg.closest_param(to));
    if seg.point_at(t0).dist(from) > tol || seg.point_at(t1).dist(to) > tol {
        return None;
    }
    // `part` carries `hi` into the tail, whose parameter a conic's split re-normalises.
    let (lo, hi) = (t0.min(t1), t0.max(t1));
    let part = close_cubic_part(seg, lo, hi).or_else(|| (hi - lo >= 1e-12).then(|| seg.part(lo, hi)))?;
    Some(if t0 <= t1 { part } else { part.reversed() })
}

/// Samples of the free-form curve between a chord's ends that a crossing check looks at.
const CHORD_SIDE_SAMPLES: usize = 16;

/// Whether `chord`, a straight piece sampled from the free-form segment `seg`, crosses `other`
/// only because it is straight: one end of the chord lies on `other` (within `tol`), the other
/// end lies off it, and the segment itself, between the two ends, never gets more than `tol`
/// to the far side of `other`. The chord then cuts across a bulge of `other` the curve only
/// touches (a spline tangent to an arc where both end). Gives the chord's end on `other`: a
/// crossing there is the touch itself, one further along the chord is sampling.
fn chord_crossing_from_sampling(chord: &Shape, seg: &Seg2, other: &Shape, tol: f64) -> Option<Vec2> {
    let Shape::Line { a, b } = *chord else { return None };
    let (sa, sb) = (side_of(other, a), side_of(other, b));
    let (on, off, s_off) = match (sa.abs() <= tol, sb.abs() <= tol) {
        (true, false) => (a, b, sb),
        (false, true) => (b, a, sa),
        _ => return None,
    };
    if !s_off.is_finite() {
        return None;
    }
    let (t0, t1) = (seg.closest_param(on), seg.closest_param(off));
    (1..CHORD_SIDE_SAMPLES)
        .all(|n| {
            let t = t0 + (t1 - t0) * n as f64 / CHORD_SIDE_SAMPLES as f64;
            let s = side_of(other, seg.point_at(t));
            s.is_finite() && s * s_off.signum() >= -tol
        })
        .then_some(on)
}

/// How far apart two curves' pieces must be to search them separately: well past every
/// tolerance the search uses (end joins at `ENDPOINT_JOIN_TOL`, crossings next to an end within
/// `100 * tol` = 1e-3, node merging at `tol`).
const ISLAND_MARGIN: f64 = 2e-3;
/// Box pairs looked at when splitting into islands before giving up and searching the sketch
/// as one island (many long curves lying across each other).
const ISLAND_PAIR_BUDGET: usize = 4_000_000;

/// Groups of profile curves (each in sketch order, groups by their first curve) that can be
/// searched separately: the boxes of their pieces, enlarged by [`ISLAND_MARGIN`], touch no box
/// of another group. Every box holds everything the search derives from its curve (the end
/// points, and the sampled points of free-form segments, which lie in their control polygon).
fn islands(sk: &Sketch, curves: &[usize]) -> Vec<Vec<usize>> {
    // A long piece is cut into a few boxes so that it does not cover every curve it spans; a
    // drawing of thousands of short segments (an imported outline) is one box each, not sixteen.
    // The pieces are a 64th of the drawing's extent, which is all the sweep needs to tell apart
    // pieces that do not touch. That extent is the union of one box per piece, and a piece no
    // longer than a 64th of it keeps that box: the curves whose pieces need cutting are the few
    // long ones, so no piece is sampled twice for nothing.
    let mut extent = solidcraft_geom::Aabb2::EMPTY;
    let mut one: Vec<Vec<solidcraft_geom::Aabb2>> = Vec::with_capacity(curves.len());
    for &ci in curves {
        let boxes = piece_boxes(sk, ci, f64::INFINITY);
        for b in &boxes {
            if !(b.min.is_finite() && b.max.is_finite()) {
                return vec![curves.to_vec()];
            }
            extent = extent.union(b);
        }
        one.push(boxes);
    }
    let cell = (extent.max.x - extent.min.x).max(extent.max.y - extent.min.y).max(1e-9) / 64.0;
    let mut boxes: Vec<(usize, solidcraft_geom::Aabb2)> = Vec::new();
    for (k, &ci) in curves.iter().enumerate() {
        let short = one.get(k).is_some_and(|box_list| box_list.iter().all(|b| (b.max.x - b.min.x).max(b.max.y - b.min.y) <= cell));
        let pieces = match one.get_mut(k) {
            Some(cached) if short => std::mem::take(cached),
            _ => piece_boxes(sk, ci, cell),
        };
        for b in pieces {
            if !(b.min.is_finite() && b.max.is_finite()) {
                return vec![curves.to_vec()];
            }
            boxes.push((k, b.inflated(ISLAND_MARGIN)));
        }
    }
    // Sweep along x: a box meets only boxes still open when it starts.
    boxes.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
    let mut parent: Vec<usize> = (0..curves.len()).collect();
    let mut open: Vec<usize> = Vec::new();
    let mut pairs = 0usize;
    for (i, (k, b)) in boxes.iter().enumerate() {
        open.retain(|&j| boxes.get(j).is_some_and(|(_, o)| o.max.x >= b.min.x));
        pairs += open.len();
        if pairs > ISLAND_PAIR_BUDGET {
            return vec![curves.to_vec()];
        }
        for &j in &open {
            if let Some((kj, o)) = boxes.get(j)
                && o.meets(b)
            {
                union(&mut parent, *k, *kj);
            }
        }
        open.push(i);
    }
    let mut group_of: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (k, &ci) in curves.iter().enumerate() {
        let root = find(&mut parent, k);
        let g = *group_of.entry(root).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        if let Some(group) = groups.get_mut(g) {
            group.push(ci);
        }
    }
    groups
}

/// Boxes covering a profile curve: its end points, and each of its pieces (lines and arcs in a
/// few parts, so a long diagonal line or a large circle around other curves does not cover them).
fn piece_boxes(sk: &Sketch, ci: usize, cell: f64) -> Vec<solidcraft_geom::Aabb2> {
    let Some(c) = sk.curves.get(ci) else { return Vec::new() };
    let mut out = Vec::new();
    let point_box = |p: Vec2| solidcraft_geom::Aabb2 { min: p, max: p };
    if let Some((a, b)) = c.kind.ends() {
        out.extend([a, b].into_iter().filter_map(|i| sk.point(i)).map(point_box));
    }
    match c.kind {
        CurveKind::Line { a, b } => {
            if let (Some(a), Some(b)) = (sk.point(a), sk.point(b)) {
                seg_boxes(&Seg2::Line { a, b }, cell, &mut out);
            }
        }
        CurveKind::Circle { c, r } => {
            if let Some(c) = sk.point(c) {
                seg_boxes(&Seg2::Arc { center: c, radius: r, start: 0.0, sweep: TAU }, cell, &mut out);
            }
        }
        CurveKind::Arc { .. } => {
            for s in sk.segs(ci).iter().take(1) {
                seg_boxes(s, cell, &mut out);
            }
        }
        _ => match sk.exact_segs(ci) {
            Some(ex) => ex.iter().for_each(|s| seg_boxes(s, cell, &mut out)),
            None => sk.segs(ci).iter().for_each(|s| seg_boxes(s, cell, &mut out)),
        },
    }
    out
}

/// How many boxes a piece of the given length takes, at most [`MAX_PARTS`]: one when it is no
/// longer than `cell` (a [`f64::INFINITY`] cell: one for every piece).
fn parts_for(len: f64, cell: f64) -> usize {
    if !(len.is_finite() && cell.is_finite() && cell > 0.0) || len <= cell {
        return 1;
    }
    ((len / cell).ceil() as usize).clamp(1, MAX_PARTS)
}

/// The most boxes one piece of a curve takes, for [`parts_for`].
const MAX_PARTS: usize = 16;

/// Boxes covering a segment and everything the search samples from it.
fn seg_boxes(s: &Seg2, cell: f64, out: &mut Vec<solidcraft_geom::Aabb2>) {
    let hull = |pts: &[Vec2]| {
        pts.iter().fold(solidcraft_geom::Aabb2::EMPTY, |mut b, p| {
            b.add(*p);
            b
        })
    };
    match *s {
        Seg2::Line { a, b } => {
            // Only a line is cut: a curve's length is a numerical integral, and its box is one
            // hull (below) or an arc's own count, so asking for it here would be wasted.
            let parts = parts_for(s.length(), cell);
            for k in 0..parts {
                let (t0, t1) = (k as f64 / parts as f64, (k + 1) as f64 / parts as f64);
                out.push(hull(&[a + (b - a) * t0, a + (b - a) * t1]));
            }
        }
        Seg2::Arc { center, radius, start, sweep } => {
            // Each part lies within its chord's box grown by its sagitta.
            let r = radius.abs();
            let n = parts_for(r * sweep.abs(), cell);
            let step = sweep / n as f64;
            let sag = r * (1.0 - (step.abs() * 0.5).det_cos()) + r * 1e-12;
            let at = |t: f64| center + Vec2::new(t.det_cos(), t.det_sin()) * r;
            for k in 0..n {
                let (t0, t1) = (start + step * k as f64, start + step * (k + 1) as f64);
                out.push(hull(&[at(t0), at(t1)]).inflated(sag));
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => out.push(hull(&[p0, p1, p2, p3])),
        Seg2::Conic { a, apex, b, w } if w.is_finite() && w > 0.0 => out.push(hull(&[a, apex, b])),
        Seg2::Bezier { n, ref p } if (1..=cad_values::MAX_BEZIER_DEGREE).contains(&(n as usize)) => {
            out.push(hull(p.get(..=n as usize).unwrap_or(p)));
        }
        // Anything else: the very points the search samples.
        _ => out.push(hull(&s.polyline(1e-3))),
    }
}

/// A fingerprint of everything [`island_loops`] reads for a group of curves: their places in
/// the sketch, ids, kinds, whether they are linked, end points and geometry.
fn fingerprint(sk: &Sketch, curves: &[usize], max_edges: usize) -> u128 {
    use std::hash::{Hash, Hasher};
    let mut h = [std::collections::hash_map::DefaultHasher::new(), std::collections::hash_map::DefaultHasher::new()];
    1u8.hash(&mut h[1]);
    let mut put = |f: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| h.iter_mut().for_each(f);
    put(&|x| (max_edges, curves.len()).hash(x));
    let pt = |x: &mut std::collections::hash_map::DefaultHasher, p: Option<Vec2>| match p {
        Some(p) => (1u8, p.x.to_bits(), p.y.to_bits()).hash(x),
        None => 0u8.hash(x),
    };
    for &ci in curves {
        let Some(c) = sk.curves.get(ci) else {
            put(&|x| (ci, u8::MAX).hash(x));
            continue;
        };
        put(&|x| (ci, &c.id, c.construction, c.centerline, c.infinite, c.link.is_some(), std::mem::discriminant(&c.kind)).hash(x));
        if let Some((a, b)) = c.kind.ends() {
            put(&|x| {
                (a, b).hash(x);
                pt(x, sk.point(a));
                pt(x, sk.point(b));
            });
        }
        let segs: Vec<Seg2> = match c.kind {
            CurveKind::Line { .. } => Vec::new(),
            CurveKind::Circle { c, r } => {
                put(&|x| {
                    pt(x, sk.point(c));
                    r.to_bits().hash(x);
                });
                Vec::new()
            }
            CurveKind::Arc { .. } => sk.segs(ci).into_iter().take(1).collect(),
            _ => match sk.exact_segs(ci) {
                Some(ex) => {
                    put(&|x| 1u8.hash(x));
                    ex
                }
                None => {
                    put(&|x| 0u8.hash(x));
                    sk.segs(ci)
                }
            },
        };
        for s in &segs {
            put(&|x| hash_seg(s, x));
        }
    }
    let [a, b] = h;
    (u128::from(a.finish()) << 64) | u128::from(b.finish())
}

pub(crate) fn hash_seg(s: &Seg2, x: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    let v = |x: &mut dyn std::hash::Hasher, p: Vec2| {
        x.write_u64(p.x.to_bits());
        x.write_u64(p.y.to_bits());
    };
    match *s {
        Seg2::Line { a, b } => {
            0u8.hash(x);
            v(x, a);
            v(x, b);
        }
        Seg2::Arc { center, radius, start, sweep } => {
            1u8.hash(x);
            v(x, center);
            (radius.to_bits(), start.to_bits(), sweep.to_bits()).hash(x);
        }
        Seg2::Cubic { p0, p1, p2, p3 } => {
            2u8.hash(x);
            [p0, p1, p2, p3].into_iter().for_each(|p| v(x, p));
        }
        Seg2::Conic { a, apex, b, w } => {
            3u8.hash(x);
            [a, apex, b].into_iter().for_each(|p| v(x, p));
            w.to_bits().hash(x);
        }
        Seg2::Bezier { n, ref p } => {
            4u8.hash(x);
            n.hash(x);
            p.iter().for_each(|q| v(x, *q));
        }
    }
}

/// Island results by fingerprint, shared by every search (live drag frames, evaluation, the
/// profile pickers). Bounded: past its limits, the islands used least recently are dropped one
/// by one, so the ones every search still asks for (all but the dragged one) stay (#28649).
/// A search never drops an island it has found or put itself for a later one: each search asks
/// for the islands in the same order, so on a sketch with more islands than the cache holds,
/// dropping the least recent would drop the very island the next frame asks for first, and no
/// frame would find any. The first islands stay instead, and every frame finds them.
mod island_cache {
    use std::collections::{BTreeMap, HashMap};
    use std::sync::{Arc, Mutex, OnceLock};

    use super::Island;

    pub(super) const MAX_ENTRIES: usize = 4096;
    pub(super) const MAX_WEIGHT: usize = 250_000;

    struct Entry {
        island: Arc<Island>,
        weight: usize,
        /// When it was last put or found: its key in [`Cache::order`].
        used: u64,
    }

    #[derive(Default)]
    pub(super) struct Cache {
        map: HashMap<u128, Entry>,
        /// The keys by their last use, oldest first.
        order: BTreeMap<u64, u128>,
        clock: u64,
        weight: usize,
    }

    impl Cache {
        pub(super) fn get(&mut self, key: u128) -> Option<Arc<Island>> {
            let entry = self.map.get_mut(&key)?;
            self.order.remove(&entry.used);
            self.clock += 1;
            entry.used = self.clock;
            self.order.insert(self.clock, key);
            Some(Arc::clone(&entry.island))
        }

        /// The clock: what is found or put after this reading is used by the search that read it.
        pub(super) fn now(&self) -> u64 {
            self.clock
        }

        /// Keeps `island` under `key`, dropping the islands used least recently to make room,
        /// but none used since `since` (by the search that read [`Cache::now`] then): when only
        /// those are left, `island` is not kept.
        pub(super) fn put(&mut self, key: u128, island: &Arc<Island>, since: u64) {
            let weight = island_weight(island);
            if weight > MAX_WEIGHT {
                return;
            }
            if let Some(old) = self.map.remove(&key) {
                self.order.remove(&old.used);
                self.weight = self.weight.saturating_sub(old.weight);
            }
            while self.map.len() >= MAX_ENTRIES || self.weight.saturating_add(weight) > MAX_WEIGHT {
                if self.order.first_key_value().is_some_and(|(&used, _)| used > since) {
                    return;
                }
                let Some((_, oldest)) = self.order.pop_first() else { break };
                if let Some(old) = self.map.remove(&oldest) {
                    self.weight = self.weight.saturating_sub(old.weight);
                }
            }
            self.clock += 1;
            self.order.insert(self.clock, key);
            self.map.insert(key, Entry { island: Arc::clone(island), weight, used: self.clock });
            self.weight += weight;
        }

        /// The number of islands held and their weight, after checking that the order and the
        /// weight agree with the entries.
        #[cfg(test)]
        pub(super) fn len_and_weight(&self) -> (usize, usize) {
            assert_eq!(self.order.len(), self.map.len());
            assert!(self.map.iter().all(|(key, e)| self.order.get(&e.used) == Some(key)));
            assert_eq!(self.map.values().map(|e| e.weight).sum::<usize>(), self.weight);
            (self.map.len(), self.weight)
        }
    }

    /// Rough size of an island, for bounding the cache.
    pub(super) fn island_weight(island: &Island) -> usize {
        island.loops.iter().map(super::IslandLoop::weight).sum::<usize>()
            + island.unresolved.len()
            + island.crossed.values().map(Vec::len).sum::<usize>()
            + 1
    }

    fn cache() -> &'static Mutex<Cache> {
        static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
        CACHE.get_or_init(Mutex::default)
    }

    pub(super) fn get(key: u128) -> Option<Arc<Island>> {
        cache().lock().ok()?.get(key)
    }

    pub(super) fn now() -> u64 {
        cache().lock().map_or(0, |c| c.now())
    }

    pub(super) fn put(key: u128, island: &Arc<Island>, since: u64) {
        if let Ok(mut c) = cache().lock() {
            c.put(key, island, since);
        }
    }
}

/// The closed loops of one island of profile curves (`curves`, in sketch order), before they
/// are nested into profiles. Everything here only looks at curves of the island: curves of other
/// islands are too far away to cut, join or overlap any of them (see [`islands`]).
/// The line and arc ends of an island's `curves` that [`merge_nearby_endpoints`] joins, as
/// (point, curve) pairs in the curves' order.
fn island_endpoints(sk: &Sketch, curves: &[usize]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for &curve_index in curves {
        if let Some(curve) = sk.curves.get(curve_index)
            && !curve.construction
            && !curve.centerline
            && !curve.infinite
            && matches!(curve.kind, CurveKind::Line { .. } | CurveKind::Arc { .. })
            && let Some((a, b)) = curve.kind.ends()
        {
            out.extend([(a, curve_index), (b, curve_index)]);
        }
    }
    out
}

/// A conic whose apex is within `tol` of the chord through its ends. A positive weight keeps
/// the curve inside the triangle of those three points, so the whole curve is within `tol` of
/// the chord: it is that line, not a bow. A bow of a few millionths (the flat cubic beside its
/// chord) stays a region of its own.
fn conic_lies_on_its_chord(sk: &Sketch, ci: usize, tol: f64) -> bool {
    let Some(curve) = sk.curves.get(ci) else { return false };
    let CurveKind::Conic { a, b, apex, rho } = curve.kind else { return false };
    if !(rho > 0.0 && rho < 1.0) {
        return false;
    }
    let (Some(a), Some(apex), Some(b)) = (sk.point(a), sk.point(apex), sk.point(b)) else { return false };
    // The same sideways distance a line already uses. The chord is long enough to be a line,
    // and the apex sits within `tol` of it.
    a.dist(b) > MERGE_TOL && side_of(&Shape::Line { a, b }, apex).abs() <= tol
}

fn pair_key(i: usize, j: usize) -> (usize, usize) {
    (i.min(j), i.max(j))
}

/// The same key for splines with the same two endpoints in either direction.
/// Profile search and edits compare the positions, including coincident points with different IDs.
pub fn spline_end_key(ends: [Vec2; 2]) -> impl Ord {
    let bits = |v: f64| if v == 0. { 0 } else { v.to_bits() };
    let [a, b] = ends.map(|p| (bits(p.x), bits(p.y)));
    (a.min(b), a.max(b))
}

// Group single cubic splines by their two ends. An intersection of the
// original curves is a shared vertex. Their chords need no further cuts
// against each other, even if they cross near a common tangent (#31524).
fn paired_cubics(
    sk: &Sketch,
    curves: &[usize],
    unresolved: &mut HashSet<usize>,
    straight: &mut [bool],
    cubics: &mut std::collections::HashMap<usize, Seg2>,
    neighbours: &mut Vec<(usize, usize)>,
) -> std::collections::HashMap<(usize, usize), CubicCrossings> {
    let mut groups = std::collections::BTreeMap::new();
    for &ci in curves {
        let Some(c) = sk.curves.get(ci) else { continue };
        if !matches!(c.kind, CurveKind::Spline { .. }) {
            continue;
        }
        let Some((u, v)) = c.kind.ends() else { continue };
        let (Some(p), Some(q)) = (sk.point(u), sk.point(v)) else { continue };
        groups.entry(spline_end_key([p, q])).or_insert_with(Vec::new).push(ci);
    }
    let mut pairs = std::collections::HashMap::new();
    let mut remaining = MAX_EDGES;
    let mut candidates = ISLAND_PAIR_BUDGET;
    for group in groups.values().filter(|g| g.len() > 1) {
        // Compare tangents pointing away from each endpoint. Index only
        // curved spans so that copies of one line never form pairs.
        let mut spans = Vec::new();
        let mut lines = Vec::new();
        for &ci in group {
            // An explicit knot vector can give the same cubic. Compare
            // the actual spans, only for splines with both ends in common.
            let Some(segs) = sk.exact_segs(ci) else { continue };
            let &[seg @ Seg2::Cubic { .. }] = segs.as_slice() else { continue };
            cubics.insert(ci, seg);
            if cubic_on_chord(&seg) {
                lines.push((ci, seg));
            } else {
                spans.push((ci, seg));
            }
        }
        if lines.len() > 1 {
            for &(i, _) in &lines {
                if let Some(flag) = straight.get_mut(i) {
                    *flag = true;
                }
            }
        }
        if spans.is_empty() {
            continue;
        }
        let members = || spans.iter().chain(&lines).map(|&(i, _)| i);
        let tangents = |seg: &Seg2| {
            [seg.start_tangent(), -seg.end_tangent()].map(|t| {
                let p = Vec3::new(t.x, t.y, 0.);
                Aabb3 { min: p, max: p }
            })
        };
        let boxes: Vec<_> = spans.iter().flat_map(|(_, s)| tangents(s)).collect();
        let Ok(tree) = Bvh::try_new(&boxes) else {
            unresolved.extend(members());
            continue;
        };
        let mut near = Vec::new();
        'group: for (i, &(ci, a)) in spans.iter().chain(&lines).enumerate() {
            near.clear();
            for tangent in tangents(&a) {
                let reach = tangent.inflated(TANGENT_ANGLE_TOL);
                tree.visit(
                    |b| b.meets(&reach),
                    |j| {
                        let j = j as usize;
                        if j / 2 < i && boxes.get(j).is_some_and(|b| b.meets(&reach)) {
                            near.push(j / 2);
                        }
                    },
                );
            }
            near.sort_unstable();
            near.dedup();
            for &j in &near {
                let Some(&(cj, b)) = spans.get(j) else { continue };
                if remaining == 0 || candidates == 0 {
                    unresolved.extend(members());
                    break 'group;
                }
                candidates -= 1;
                let (first, second) = if ci < cj { (&a, &b) } else { (&b, &a) };
                if *first == *second || *first == second.reversed() {
                    continue;
                }
                match cubic_crossings(first, second, MERGE_TOL, Some(TANGENT_ANGLE_TOL), &mut remaining) {
                    Ok(Some(pair)) => {
                        pairs.insert(pair_key(ci, cj), pair);
                    }
                    Ok(None) => {}
                    Err(_) => unresolved.extend([cj, ci]),
                }
            }
        }
        // A crossing can fall before the first chord, or two crossings
        // between chords can leave the end orders unchanged. Test neighbours
        // in tangent order before walking the graph. Each crossing starts
        // a search against the other boundaries. Straight copies coincide.
        if solidcraft_kernel::HAS_KERNEL
            && let Some((_, first)) = spans.first()
        {
            let mut order: Vec<_> = spans
                .iter()
                .chain(lines.first())
                .map(|(i, s)| {
                    let (a, b) = cad_geom::profile::end_tangent_angles(s, first.start());
                    (a, b, *i, s)
                })
                .collect();
            order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
            for ((_, left, i, a), (_, right, j, b)) in order.iter().copied().zip(order.iter().copied().skip(1)) {
                if pairs.contains_key(&pair_key(i, j)) || a == b || *a == b.reversed() || !cubic_crossing_candidate(a, b, MERGE_TOL) {
                    continue;
                }
                if left <= right {
                    match cubic_crossings(a, b, MERGE_TOL, None, &mut remaining) {
                        Ok(None) => continue,
                        Ok(Some(pair)) if pair.points.is_empty() => continue,
                        Err(_) => {
                            unresolved.extend([i, j]);
                            continue;
                        }
                        Ok(Some(_)) => {}
                    }
                }
                neighbours.push((i, j));
            }
        }
    }
    pairs
}

// A chord can miss a crossing with another boundary. Supply the
// same vertices to both curves before the graph is traced. A spline
// can also cross a closed boundary with both its ends outside it.
fn paired_boundary_cuts(
    sk: &Sketch,
    curves: &[usize],
    neighbours: &[(usize, usize)],
    paired: &mut HashSet<usize>,
    pairs: &mut std::collections::HashMap<(usize, usize), CubicCrossings>,
    cubics: &std::collections::HashMap<usize, Seg2>,
    failed: &mut HashSet<usize>,
    crossed: &mut std::collections::HashMap<usize, Vec<Vec2>>,
) -> Option<std::collections::HashMap<usize, Vec<Vec2>>> {
    use solidcraft_kernel::curves::{crossings, seg_curve};
    let mut cuts = std::collections::HashMap::<usize, Vec<Vec2>>::new();
    if !solidcraft_kernel::HAS_KERNEL || (paired.is_empty() && failed.is_empty() && neighbours.is_empty()) {
        return Some(cuts);
    }
    let mut boundaries = Vec::new();
    for &i in curves.iter().filter(|i| !failed.contains(i)) {
        let segs = match sk.curves.get(i)?.kind {
            CurveKind::Circle { c, r } => vec![Seg2::Arc { center: sk.point(c)?, radius: r, start: 0., sweep: TAU }],
            _ => match sk.line_or_arc_seg(i) {
                // The profile graph ignores lines whose endpoints merge.
                Some(Seg2::Line { a, b }) if a.dist(b) <= MERGE_TOL => continue,
                Some(seg) => vec![seg],
                None => cubics.get(&i).map(|s| vec![*s]).or_else(|| sk.exact_segs(i)).unwrap_or_default(),
            },
        };
        if !segs.is_empty() {
            // An empty entry means that the exact boundary was checked
            // and its chords must not introduce additional crossings.
            cuts.insert(i, Vec::new());
            boundaries.extend(segs.into_iter().map(|s| (i, s)));
        }
    }
    if boundaries.is_empty() {
        return Some(cuts);
    }
    let hull = |s: &Seg2| {
        let (min, max) = cad_geom::sketch::seg_hull(s)?;
        Some(Aabb3 { min: Vec3::new(min.x, min.y, 0.), max: Vec3::new(max.x, max.y, 0.) })
    };
    let boxes = boundaries.iter().map(|(_, seg)| hull(seg)).collect::<Option<Vec<_>>>()?;
    let tree = Bvh::try_new(&boxes).ok()?;
    let mut near = Vec::new();
    let mut candidates = ISLAND_PAIR_BUDGET;
    let mut remaining = MAX_EDGES;
    let mut subdivisions = MAX_EDGES;
    // End order only describes the shared cubics. If another free-form
    // boundary can divide the same face, keep the original trace and its
    // check for a missing face. A disjoint curve must not affect the pair.
    let foreign = |i: usize| {
        !cubics.contains_key(&i)
            && sk.curves.get(i).is_some_and(|c| !matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. } | CurveKind::Circle { .. }))
    };
    let mut no_split = HashSet::new();
    if !neighbours.is_empty() && curves.iter().copied().any(foreign) {
        // Do not charge a large group of shared cubics a second time
        // just because another spline lies in the same island.
        let (indices, others): (Vec<_>, Vec<_>) =
            boundaries.iter().zip(&boxes).enumerate().filter_map(|(k, ((i, _), bounds))| foreign(*i).then_some((k, *bounds))).unzip();
        let other_tree = Bvh::try_new(&others).ok()?;
        let planar = |s: &Seg2| cad_geom::sketch::seg_hull(s).map(|(min, max)| Aabb2 { min, max });
        'pair: for &(i, j) in neighbours {
            for ci in [i, j] {
                let seg = cubics.get(&ci)?;
                let reach = hull(seg)?;
                near.clear();
                other_tree.visit(|b| b.meets(&reach), |k| near.push(k as usize));
                candidates = candidates.checked_sub(near.len())?;
                for &index in &near {
                    let k = *indices.get(index)?;
                    if !boxes.get(k)?.meets(&reach) || no_split.contains(&(ci, k)) {
                        continue;
                    }
                    let (_, span) = boundaries.get(k)?;
                    // Inside a cubic all four controls have positive weights.
                    // Two non-flat boxes that only touch can share endpoints
                    // but no interior point. One reported hit alone is not
                    // enough: an overlap is reported by its start.
                    if matches!(span, Seg2::Cubic { .. }) {
                        let (a, b) = (planar(seg)?, planar(span)?);
                        if a.overlaps(&a) && b.overlaps(&b) && !a.overlaps(&b) {
                            no_split.insert((ci, k));
                            continue;
                        }
                    }
                    remaining = remaining.checked_sub(1)?;
                    let on_plane = |s| seg_curve(s, &cad_values::Plane::XY).ok().flatten();
                    let (Some(a), Some(b)) = (on_plane(seg), on_plane(span)) else { continue 'pair };
                    if !crossings(&a, &b, None, ON_CARRIER_TOL).is_ok_and(|hits| hits.is_empty()) {
                        continue 'pair;
                    }
                    no_split.insert((ci, k));
                }
            }
            paired.extend([i, j]);
        }
    } else {
        paired.extend(neighbours.iter().flat_map(|&(i, j)| [i, j]));
    }
    if paired.is_empty() && failed.is_empty() {
        return Some(Default::default());
    }
    // A third cubic can acquire a partner during this pass. Its own
    // crossings with other boundaries then need the same exact search.
    let mut pending: std::collections::VecDeque<_> = curves.iter().copied().filter(|i| paired.contains(i) || failed.contains(i)).collect();
    let mut checked = HashSet::new();
    let mut unresolved = HashSet::new();
    while let Some(ci) = pending.pop_front() {
        checked.insert(ci);
        let seg = *cubics.get(&ci)?;
        let reach = hull(&seg)?;
        near.clear();
        tree.visit(|b| b.meets(&reach), |i| near.push(i as usize));
        candidates = candidates.checked_sub(near.len())?;
        if near.is_empty() {
            continue;
        }
        let a = seg_curve(&seg, &cad_values::Plane::XY).ok()??;
        for &index in &near {
            if !boxes.get(index)?.meets(&reach) || no_split.contains(&(ci, index)) {
                continue;
            }
            let &(i, other) = boundaries.get(index)?;
            // A second pair can cross this one between samples. Test
            // each combination once. An unresolved curve is never
            // in the boundary tree, so only this order can find it.
            if paired.contains(&i) && (pairs.contains_key(&pair_key(ci, i)) || (checked.contains(&i) && !failed.contains(&ci))) {
                continue;
            }
            if (cubics.contains_key(&i) || matches!(other, Seg2::Line { .. })) && !cubic_crossing_candidate(&seg, &other, MERGE_TOL) {
                continue;
            }
            remaining = remaining.checked_sub(1)?;
            let b = seg_curve(&other, &cad_values::Plane::XY).ok()??;
            let mut hits = crossings(&a, &b, None, ON_CARRIER_TOL).ok()?;
            // The kernel returns the full circle. Classify all contacts,
            // including the cubic's ends, before restricting them to the arc.
            let mut points = match other {
                Seg2::Arc { center, radius, .. } => circle_crossings_on_cubic(&seg, center, radius, &mut hits),
                _ => hits.iter().map(|hit| Vec2::new(hit.on_a[0], hit.on_a[1])).collect(),
            };
            points.retain(|&p| other.distance_to(p) <= MERGE_TOL);
            // A third cubic can share both ends without sharing a tangent. Compare its
            // order at the ends too. Each change of order gives a crossing the general
            // curve query can miss. Keep its other contacts, including tangencies.
            // A straight span can be an analytic line. It needs its cuts in `points`.
            if !failed.contains(&ci) && cubics.contains_key(&i) && !cubic_on_chord(&seg) && !cubic_on_chord(&other) {
                let (first, second) = if ci < i { (&seg, &other) } else { (&other, &seg) };
                if *first != *second && *first != second.reversed() {
                    match cubic_crossings(first, second, MERGE_TOL, None, &mut subdivisions) {
                        Ok(Some(pair)) => {
                            points.retain(|p| !pair.points.iter().any(|q| q.dist(*p) <= ON_CARRIER_TOL));
                            pairs.insert(pair_key(ci, i), pair);
                            if paired.insert(i) {
                                pending.push_back(i);
                            }
                        }
                        Ok(None) => {}
                        Err(_) => unresolved.extend([ci, i]),
                    }
                }
            }
            if failed.contains(&ci) {
                points.retain(|p| p.dist(seg.start()) > MERGE_TOL && p.dist(seg.end()) > MERGE_TOL);
                if !points.is_empty() {
                    crossed.entry(i).or_default().extend(points);
                }
            } else {
                cuts.get_mut(&ci)?.extend(&points);
                cuts.get_mut(&i)?.extend(points);
            }
        }
    }
    failed.extend(unresolved);
    Some(cuts)
}

/// Check the identity of a saved boundary before the extra cuts at paired
/// splines. Use all the drawn curves, including possible dividers and holes.
/// This graph is only for matching source curves. Never cache or build it.
pub fn source_profiles(sk: &Sketch) -> Option<Vec<Profile>> {
    let groups = islands(sk, &searched_curves(sk));
    let mut found = Vec::new();
    for group in groups {
        let island = trace_island(sk, &group, MAX_EDGES, Turns::ByCurves, &[], &mut HashSet::new());
        if island.incomplete {
            return None;
        }
        found.push(Arc::new(island));
    }
    let mut profiles = assemble(sk, &found);
    // Compare points on the curves themselves, even for the old graph.
    for profile in &mut profiles {
        profile.exact_loops = (0..=profile.region.holes.len()).collect();
    }
    Some(profiles)
}

fn island_loops(sk: &Sketch, curves: &[usize], max_edges: usize, turns: Turns) -> Island {
    let mut retraced = HashSet::new();
    let island = trace_island(sk, curves, max_edges, turns, curves, &mut retraced);
    if retraced.is_empty() {
        return island;
    }
    // The tangents separated, but a crossing still fell between the chords.
    // Check the affected cubics against their boundaries once before caching.
    trace_island(sk, curves, max_edges, turns, curves, &mut retraced)
}

fn trace_island(sk: &Sketch, curves: &[usize], max_edges: usize, turns: Turns, spline_candidates: &[usize], retraced: &mut HashSet<usize>) -> Island {
    let tol = NODE_TOL;
    let mut incomplete = false;
    let mut endpoint_groups: Vec<usize> = (0..sk.points.len()).collect();
    let curve_endpoints = island_endpoints(sk, curves);
    incomplete |= !merge_nearby_endpoints(sk, &curve_endpoints, &mut endpoint_groups, max_edges);
    let endpoint_groups: Vec<usize> = (0..endpoint_groups.len()).map(|p| find(&mut endpoint_groups, p)).collect();
    // A straight conic is the line through its ends. Its sampled chords then share a carrier
    // with a line drawn on them, as two lines do (#635). Left as free-form chords, the line and
    // the chords both stay, and the turns at their ends disagree, so the outline beside them
    // is lost (#28810).
    let mut straight = vec![false; sk.curves.len()];
    // Many pairs can fail on the same curve. Store each curve only once.
    let mut unresolved = HashSet::new();
    let mut cubics = std::collections::HashMap::new();
    let mut paired_curves = retraced.clone();
    let mut neighbours = Vec::new();
    let mut pairs = paired_cubics(sk, spline_candidates, &mut unresolved, &mut straight, &mut cubics, &mut neighbours);
    paired_curves.extend(pairs.keys().flat_map(|&(i, j)| [i, j]));
    let mut crossed = std::collections::HashMap::new();
    let boundary_cuts = paired_boundary_cuts(sk, curves, &neighbours, &mut paired_curves, &mut pairs, &cubics, &mut unresolved, &mut crossed)
        .unwrap_or_else(|| {
            // Keep the ordinary graph and its profile order. Partial cuts
            // cannot establish which boundaries the splines crossed.
            pairs.clear();
            crossed.clear();
            paired_curves.clear();
            straight.fill(false);
            unresolved.extend(curves.iter().copied());
            std::collections::HashMap::new()
        });
    let paired = |i: usize, j: usize| !pairs.is_empty() && pairs.contains_key(&pair_key(i, j));
    for &ci in curves {
        if conic_lies_on_its_chord(sk, ci, MERGE_TOL)
            && let Some(flag) = straight.get_mut(ci)
        {
            *flag = true;
        }
    }
    // Lines, arcs and circles (free-form curves take part as sampled pieces, unless the curve
    // is a straight conic).
    let analytic = |ci: usize| {
        straight.get(ci).copied().unwrap_or(false)
            || sk.curves.get(ci).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. } | CurveKind::Circle { .. }))
    };
    // Analytic shapes of the profile curves.
    let mut shapes: Vec<(usize, Shape)> = Vec::new();
    let mut tags: Vec<Option<Piece>> = Vec::new();
    let mut shape_ranges: Vec<Option<[f64; 2]>> = Vec::new();
    let mut straight_conic_segs: std::collections::HashMap<usize, Seg2> = std::collections::HashMap::new();
    let mut closed_curves: HashSet<usize> = HashSet::new();
    let mut exact: std::collections::HashMap<usize, Vec<Seg2>> = std::collections::HashMap::new();
    let mut whole_graph_complete = true;
    let mut expected = std::collections::HashMap::<usize, Vec<usize>>::new();
    // End points of the profile curves, by x: free-form polylines pass through those lying on
    // them ([`polyline_through`]).
    let mut curve_ends: Vec<Vec2> = curves
        .iter()
        .filter_map(|ci| sk.curves.get(*ci))
        .filter(|c| !c.construction && !c.centerline && !c.infinite)
        .filter_map(|c| c.kind.ends())
        .flat_map(|(a, b)| [sk.point(a), sk.point(b)])
        .flatten()
        .filter(|p| p.is_finite())
        .collect();
    let mut double_points = Vec::new();
    let mut split_ranges = std::collections::HashMap::new();
    let mut looped_boundaries = HashSet::new();
    let mut crossings: Vec<_> = pairs.values().flat_map(|pair| pair.points.iter().copied()).collect();
    // A hit at the end of a divider still splits the spline. Only the
    // splines' own shared ends need their original tangent order.
    if !boundary_cuts.is_empty() {
        let shared: Vec<_> = paired_curves.iter().filter_map(|i| cubics.get(i)).flat_map(|s| [s.start(), s.end()]).collect();
        let endpoints = CurveEndIndex::new(&shared, ON_CARRIER_TOL);
        crossings.extend(boundary_cuts.values().flatten().copied().filter(|&p| !endpoints.contains(p)));
    }
    crossings.sort_by(|a, b| a.y.total_cmp(&b.y));
    // Two branches can cross the same boundary closer than the ordinary node
    // tolerance. Keep the two hits separate down to the intersection tolerance.
    let cubic_nodes = CurveEndIndex::new(&crossings, ON_CARRIER_TOL);
    let has_crossings = |ci: usize| paired_curves.contains(&ci) || boundary_cuts.get(&ci).is_some_and(|cuts| !cuts.is_empty());
    let unmatched_cubic = |ci: &usize| cubics.contains_key(ci) && !paired_curves.contains(ci);
    // Two short chords can connect a shared end to the first real
    // crossing. Preserve that interval without treating the end as a crossing.
    let mut tips = std::collections::BTreeSet::new();
    for (&(i, _), pair) in &pairs {
        let Some(seg) = cubics.get(&i) else { continue };
        for &p in &pair.points {
            for end in [seg.start(), seg.end()] {
                if p.dist(end) <= ENDPOINT_JOIN_TOL {
                    tips.insert(spline_end_key([end, p]));
                }
            }
        }
    }
    let distinct_cuts =
        |a: Vec2, b: Vec2| (cubic_nodes.contains(a) && cubic_nodes.contains(b)) || (!tips.is_empty() && tips.contains(&spline_end_key([a, b])));
    let keep_piece =
        |a: Vec2, b: Vec2, length: f64| length.is_finite() && !cad_geom::profile::same_cut(length, MERGE_TOL, ON_CARRIER_TOL, || distinct_cuts(a, b));
    curve_ends.extend(&crossings);
    let paired_boundary = |i: usize, j: usize| i != j && paired_curves.contains(&i) && boundary_cuts.contains_key(&j);
    curve_ends.sort_by(|a, b| a.x.total_cmp(&b.x));
    for &ci in curves {
        let Some(c) = sk.curves.get(ci) else { continue };
        if c.construction || c.centerline || c.infinite {
            continue;
        }
        if analytic(ci) {
            expected.insert(ci, vec![1]);
        }
        match c.kind {
            CurveKind::Line { a, b } => {
                if let (Some(a), Some(b)) = (sk.point(a), sk.point(b))
                    && a.dist(b) > MERGE_TOL
                {
                    shapes.push((ci, Shape::Line { a, b }));
                }
            }
            CurveKind::Circle { c, r } => {
                if let Some(c) = sk.point(c) {
                    closed_curves.insert(ci);
                    shapes.push((ci, Shape::Round { c, r, start: 0.0, sweep: TAU }));
                }
            }
            CurveKind::Arc { .. } => {
                if let Some(Seg2::Arc { center, radius, start, sweep }) = sk.segs(ci).into_iter().next() {
                    shapes.push((ci, Shape::Round { c: center, r: radius, start, sweep }));
                }
            }
            // Use one line so that coincident paths share their nodes (#28810).
            _ if straight.get(ci).copied().unwrap_or(false) => {
                if let Some((a, b)) = c.kind.ends()
                    && let (Some(a), Some(b)) = (sk.point(a), sk.point(b))
                    && a.dist(b) > MERGE_TOL
                {
                    if let Some(conic) = sk.exact_segs(ci).and_then(|v| v.into_iter().next()) {
                        straight_conic_segs.insert(ci, conic);
                    }
                    shapes.push((ci, Shape::Line { a, b }));
                    shape_ranges.resize(shapes.len() - 1, None);
                    shape_ranges.push(Some([0.0, 1.0]));
                }
            }
            // Free-form curves take part as polylines of their exact segments; loops that use
            // a whole segment get the exact one back.
            _ => match cubics.get(&ci).map(|s| vec![*s]).or_else(|| sk.exact_segs(ci)) {
                Some(mut ex) => {
                    // A boundary can cross itself on its way through a paired
                    // component. One nearest parameter cannot name both visits.
                    if !pairs.is_empty()
                        && let [seg] = ex.as_slice()
                        && let Some((parts, ranges)) = cad_geom::profile::split_cubic_loop(seg, CROSSING_RESIDUAL)
                    {
                        double_points.push(parts[0].end());
                        split_ranges.insert(ci, ranges);
                        // Keep unmatched cubics intact for the retry below.
                        if has_crossings(ci) && !unmatched_cubic(&ci) {
                            looped_boundaries.insert(ci);
                        }
                        ex = parts.to_vec();
                    }
                    if matches!(c.kind, CurveKind::Ellipse { .. } | CurveKind::Spline { periodic: true, .. })
                        || ex.first().zip(ex.last()).is_some_and(|(first, last)| first.start().dist(last.end()) <= ENDPOINT_JOIN_TOL)
                    {
                        closed_curves.insert(ci);
                    }
                    let mut spans = Vec::with_capacity(ex.len());
                    // Insert the hits into the existing chords on both curves.
                    // Resampling between two close hits can split the edge into
                    // pieces too short to survive on the crossing spline.
                    let keep_spans = has_crossings(ci);
                    for (k, seg) in ex.iter().enumerate() {
                        let split_range = split_ranges.get(&ci).and_then(|ranges| ranges.get(k)).copied();
                        let on_curve = |u| curve_parameter(k, ex.len(), split_range, u);
                        let poly = polyline_through(seg, &curve_ends, tol, keep_spans);
                        let n = poly.len().saturating_sub(1);
                        spans.push(n);
                        let mut prev_u = 0.0;
                        for (j, w) in poly.windows(2).enumerate() {
                            let remaining = (n - j).max(1) as f64;
                            let next_u = if j + 1 == n {
                                1.0
                            } else {
                                let guess = prev_u + (1.0 - prev_u) / remaining;
                                let cand = local_param(seg, w[1], guess);
                                if cand.is_finite() && cand >= prev_u && cand <= 1.0 && seg.point_at(cand).dist(w[1]) <= SAMPLE_TOL * 2.0 {
                                    cand
                                } else {
                                    seg.closest_param(w[1]).clamp(prev_u, 1.0)
                                }
                            };
                            if keep_piece(w[0], w[1], w[0].dist(w[1])) {
                                shapes.push((ci, Shape::Line { a: w[0], b: w[1] }));
                                tags.resize(shapes.len() - 1, None);
                                tags.push(Some((ci, k, j, n)));
                                shape_ranges.resize(shapes.len() - 1, None);
                                shape_ranges.push(Some([on_curve(prev_u), on_curve(next_u)]));
                            }
                            prev_u = next_u;
                        }
                    }
                    expected.insert(ci, spans);
                    exact.insert(ci, ex);
                }
                None => {
                    let segs = sk.segs(ci);
                    if matches!(c.kind, CurveKind::Ellipse { .. } | CurveKind::Spline { periodic: true, .. })
                        || segs.first().zip(segs.last()).is_some_and(|(first, last)| first.start().dist(last.end()) <= ENDPOINT_JOIN_TOL)
                    {
                        closed_curves.insert(ci);
                    }
                    let total: f64 = segs.iter().map(Seg2::length).sum();
                    let mut acc = 0.0;
                    for s in segs {
                        if let Seg2::Line { a, b } = s {
                            let len = s.length();
                            let valid = total.is_finite() && total > 1e-12 && len.is_finite();
                            let r0 = if valid { (acc / total).clamp(0.0, 1.0) } else { 0.0 };
                            if len.is_finite() {
                                acc += len;
                            }
                            let r1 = if valid { (acc / total).clamp(0.0, 1.0) } else { 1.0 };
                            shapes.push((ci, Shape::Line { a, b }));
                            shape_ranges.resize(shapes.len() - 1, None);
                            shape_ranges.push(Some([r0, r1]));
                        }
                    }
                }
            },
        }
        tags.resize(shapes.len(), None);
        shape_ranges.resize(shapes.len(), None);
        if shapes.len() > max_edges {
            whole_graph_complete = false;
            incomplete = true;
            break;
        }
    }
    // Past this many shapes the crossings below are not looked for.
    let crossings = shapes.len() <= MAX_EDGES;
    incomplete |= !crossings;
    // Split parameters per shape: end points of other curves on it, and crossings.
    let mut ends: Vec<Vec2> = Vec::new();
    // For the ends of lines and arcs: the corner each was joined into ([`merge_nearby_endpoints`])
    // and the point it is, with its curve; and the same for each shape's own curve's two ends.
    type Corner = Option<(usize, usize, usize)>;
    let corner_of = |ci: usize| -> [Corner; 2] {
        sk.curves
            .get(ci)
            .filter(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. }))
            .and_then(|c| c.kind.ends())
            .map(|(a, b)| [a, b].map(|q| endpoint_groups.get(q).map(|g| (*g, q, ci))))
            .unwrap_or([None, None])
    };
    let mut end_corners: Vec<(usize, Corner)> = Vec::new();
    let mut own_corners: Vec<[Corner; 2]> = Vec::new();
    for (ci, sh) in &shapes {
        let corners = corner_of(*ci);
        own_corners.push(corners);
        match *sh {
            Shape::Line { a, b } => ends.extend([a, b]),
            Shape::Round { sweep, .. } if sweep < TAU - 1e-12 => ends.extend([sh.point(0.0), sh.point(sweep)]),
            Shape::Round { .. } => continue,
        }
        end_corners.extend(corners.map(|end| (*ci, end)));
    }
    let mut carriers = std::collections::HashMap::<usize, Option<Carrier>>::new();
    // Whether the end (corner, point, curve) `e` was joined with an end of the shape's own curve
    // where the two curves touch ([`ends_on_each_other`]).
    let mut touches_own_end = |e: Corner, own: [Corner; 2]| -> bool {
        let Some((corner, q, cq)) = e else { return false };
        own.into_iter().flatten().any(|(oc, o, co)| {
            if oc != corner || co == cq {
                return false;
            }
            let qc = *carriers.entry(cq).or_insert_with(|| Carrier::of(sk, cq));
            let occ = *carriers.entry(co).or_insert_with(|| Carrier::of(sk, co));
            match (qc, occ, sk.point(q), sk.point(o)) {
                (Some(qc), Some(occ), Some(qp), Some(op)) => ends_on_each_other(qp, qc, op, occ),
                _ => false,
            }
        })
    };
    // The curves' own ends: a piece end no other piece of the same curve shares (a free-form
    // curve's chord joints are shared; a closed curve has none).
    let mut by_curve: std::collections::HashMap<usize, Vec<Vec2>> = std::collections::HashMap::new();
    for (ci, sh) in &shapes {
        match *sh {
            Shape::Line { a, b } => by_curve.entry(*ci).or_default().extend([a, b]),
            Shape::Round { sweep, .. } if sweep < TAU - 1e-12 => by_curve.entry(*ci).or_default().extend([sh.point(0.0), sh.point(sweep)]),
            Shape::Round { .. } => {}
        }
    }
    // A genuine self-crossing also bounds a region, even if a short
    // loop there is thinner than a sampling sliver.
    let mut curve_ends = double_points;
    for pts in by_curve.values() {
        for (i, p) in pts.iter().enumerate() {
            // A chord joint's match is the neighbouring endpoint, so test those first: the scan
            // stays linear for a curve of many chords, and only true curve ends search the rest.
            let adjacent = [i.checked_sub(1), i.checked_add(1)].into_iter().flatten().filter_map(|j| pts.get(j)).any(|q| q.dist(*p) <= tol);
            if !adjacent && !pts.iter().enumerate().any(|(j, q)| j != i && q.dist(*p) <= tol) {
                curve_ends.push(*p);
            }
        }
    }
    // Bounding boxes, and a uniform grid over them: only shapes sharing a cell can meet.
    let boxes: Vec<solidcraft_geom::Aabb2> = shapes
        .iter()
        .map(|(_, sh)| match *sh {
            Shape::Line { a, b } => {
                solidcraft_geom::Aabb2 { min: Vec2::new(a.x.min(b.x), a.y.min(b.y)), max: Vec2::new(a.x.max(b.x), a.y.max(b.y)) }.inflated(tol)
            }
            Shape::Round { c, r, .. } => {
                solidcraft_geom::Aabb2 { min: Vec2::new(c.x - r - tol, c.y - r - tol), max: Vec2::new(c.x + r + tol, c.y + r + tol) }
            }
        })
        .collect();
    let overlap = |i: usize, j: usize| match (boxes.get(i), boxes.get(j)) {
        (Some(a), Some(b)) => a.meets(b),
        _ => false,
    };
    let grid = Grid::new(&boxes);
    // Each cut's parameter, and how it merges with the cuts next to it ([`Cut`]).
    let mut cuts: Vec<Vec<(f64, Cut)>> = vec![Vec::new(); shapes.len()];
    // End points of other curves lying on each shape.
    let mut end_cells: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    for (k, p) in ends.iter().enumerate() {
        end_cells.entry(grid.cell(*p)).or_default().push(k);
    }
    let all_ends: Vec<usize> = (0..ends.len()).collect();
    for (i, (ci, sh)) in shapes.iter().enumerate() {
        let Some(b) = boxes.get(i) else { continue };
        if analytic(*ci)
            && let Some(points) = boundary_cuts.get(ci)
            && let Some(cu) = cuts.get_mut(i)
        {
            cu.extend(points.iter().filter_map(|&p| sh.param_on(p, ON_CARRIER_TOL).map(|t| (t, Cut::Spline))));
        }
        let cand: Vec<usize> = match grid.cells(b) {
            Some(cs) => cs.iter().flat_map(|c| end_cells.get(c).map(Vec::as_slice).unwrap_or(&[])).copied().collect(),
            None => all_ends.clone(),
        };
        let own = own_corners.get(i).copied().unwrap_or([None, None]);
        for k in cand {
            // An end joined with an end of this curve where the two touch (an arc ending
            // tangentially a hair short of a line's end) meets it at that end: cut there too, the
            // curve would keep a piece from the cut to its end that starts and ends at one
            // corner, and no loop gets past it. An end that merely lies near stays a cut, so a
            // line overshooting a corner keeps the short piece open.
            let Some(&(cj, end)) = end_corners.get(k) else { continue };
            if paired(*ci, cj) || paired_boundary(cj, *ci) || touches_own_end(end, own) {
                continue;
            }
            if let Some(p) = ends.get(k)
                && let Some(t) = sh.param_on(*p, tol)
                && let Some(cu) = cuts.get_mut(i)
            {
                cu.push((t, Cut::Firm));
            }
        }
    }
    let mut shape_cells: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    let mut global: Vec<usize> = Vec::new();
    for (i, b) in boxes.iter().enumerate() {
        match grid.cells(b) {
            Some(cs) => {
                for c in cs {
                    shape_cells.entry(c).or_default().push(i);
                }
            }
            None => global.push(i),
        }
    }
    let mut partners: Vec<Vec<usize>> = vec![Vec::new(); shapes.len()];
    for v in shape_cells.values() {
        for (k, &i) in v.iter().enumerate() {
            for &j in v.iter().skip(k + 1) {
                let (lo, hi) = if i < j { (i, j) } else { (j, i) };
                if let Some(p) = partners.get_mut(lo) {
                    p.push(hi);
                }
            }
        }
    }
    for &g in &global {
        for j in 0..shapes.len() {
            if j != g {
                let (lo, hi) = if g < j { (g, j) } else { (j, g) };
                if let Some(p) = partners.get_mut(lo) {
                    p.push(hi);
                }
            }
        }
    }
    for p in &mut partners {
        p.sort_unstable();
        p.dedup();
    }
    // Lines (and arcs) lying on a line (or an arc) are one path with it, carried by it: another
    // curve meets them all where it meets the carrier, so they are cut at the same points. Met
    // one by one, a curve touching them, or crossing them at a shallow angle, would meet each a
    // little apart, and pieces cut at different points would not be one edge. Their crossings
    // with each other, computed from round-off alone, are no cuts. The carrier is the first of
    // them, and each lies on it itself (not just on one that lies on it); a carrier takes one
    // whole circle at most, as two whole circles keep their crossings.
    let mut carrier: Vec<usize> = (0..shapes.len()).collect();
    let mut anchors: Vec<Vec2> = Vec::new();
    if crossings {
        let mut whole: Vec<bool> = shapes.iter().map(|(_, s)| s.is_full()).collect();
        for (i, (ci, x)) in shapes.iter().enumerate() {
            if carrier.get(i) != Some(&i) || !analytic(*ci) {
                continue;
            }
            for &j in partners.get(i).map(Vec::as_slice).unwrap_or(&[]) {
                let Some((cj, y)) = shapes.get(j) else { continue };
                let taken = y.is_full() && whole.get(i).copied().unwrap_or(true);
                if carrier.get(j) == Some(&j) && !taken && overlap(i, j) && analytic(*cj) && overlapping(x, y, tol) {
                    if let Some(c) = carrier.get_mut(j) {
                        *c = i;
                    }
                    if let Some(w) = whole.get_mut(i) {
                        *w |= y.is_full();
                    }
                }
            }
        }
    }
    if crossings {
        for i in 0..shapes.len() {
            for &j in partners.get(i).map(Vec::as_slice).unwrap_or(&[]) {
                if !overlap(i, j) {
                    continue;
                }
                let (gi, gj) = (carrier.get(i).copied().unwrap_or(i), carrier.get(j).copied().unwrap_or(j));
                let (Some((_, x)), Some((_, y)), Some((ci, gx)), Some((cj, gy))) = (shapes.get(i), shapes.get(j), shapes.get(gi), shapes.get(gj))
                else {
                    continue;
                };
                if gi == gj || paired(*ci, *cj) || paired_boundary(*ci, *cj) || paired_boundary(*cj, *ci) {
                    continue;
                }
                // A chord of a free-form curve that ends on a line or arc and crosses it again
                // further on, where the curve itself only touches it (a spline tangent to an arc at
                // their shared end), crosses it from sampling alone: no cut.
                let sampled = |c: usize, other: &Shape| {
                    let chord = shapes.get(c).map(|s| s.1);
                    let tag = tags.get(c).copied().flatten();
                    match (chord, tag) {
                        (Some(chord), Some((ci, k, _, _))) => {
                            exact.get(&ci).and_then(|ex| ex.get(k)).and_then(|seg| chord_crossing_from_sampling(&chord, seg, other, tol))
                        }
                        _ => None,
                    }
                };
                let unsampled = |c: usize| tags.get(c).copied().flatten().is_none();
                let touch = if unsampled(gj) { sampled(i, gy) } else { None }.or_else(|| if unsampled(gi) { sampled(j, gx) } else { None });
                let mut pts = intersections_within(gx, gy, tol);
                if let Some(on) = touch {
                    pts.retain(|p| p.dist(on) <= tol * 100.0);
                }
                // A tangent touch gives two nearly equal roots: one point.
                if let [p, q] = pts[..]
                    && p.dist(q) < tol * 100.0
                {
                    pts = vec![(p + q) * 0.5];
                }
                // A drawn chord cuts the circle at two points. A second chord can cross it
                // close to either point and still close a strip with the first chord.
                // Coincident copies use the same cut kind as their carrier.
                let circle_chord = pts.len() == 2
                    && analytic(*ci)
                    && analytic(*cj)
                    && ((gx.is_full() && matches!(gy, Shape::Line { .. })) || (gy.is_full() && matches!(gx, Shape::Line { .. })))
                    && pts.iter().all(|p| {
                        (gx.param_on(*p, tol).is_some() || end_param(gx, *p, tol).is_some())
                            && (gy.param_on(*p, tol).is_some() || end_param(gy, *p, tol).is_some())
                    });
                for p in pts {
                    let on_x = x.param_on(p, tol).or_else(|| end_param(x, p, tol));
                    let on_y = y.param_on(p, tol).or_else(|| end_param(y, p, tol));
                    // Crossings at (or next to) curve ends lying on both curves are already cuts.
                    // Not next to an end of one of the two curves that misses the other: nothing
                    // cut the other curve there, and it would cross without meeting it (a line
                    // 3e-5 from the junction of two curves of a loop, #755). Such a crossing is a
                    // weak cut. An end of another curve cuts only the curves it lies on: next to
                    // one lying on one of the two, the crossing is a point of its own on that one,
                    // apart from the end's (a line crossing a circle 3e-5 from where a spline
                    // ends on it meets the circle there, and the spline still does, #18208; a
                    // line crossing a square's side next to its corner leaves the corner); next
                    // to one lying on neither, the crossing is a plain cut.
                    let on = |sh: &Shape, e: Vec2| sh.param_on(e, tol).is_some() || end_param(sh, e, tol).is_some();
                    let own = |e: Vec2| end_param(x, e, tol).is_some() || end_param(y, e, tol).is_some();
                    // Every end within reach, whatever the grid's cell size (so an island's
                    // smaller grid finds the same ends as the whole sketch's).
                    let near_ends = || {
                        let reach = solidcraft_geom::Aabb2 { min: p, max: p }.inflated(tol * 100.0);
                        let cand: Vec<usize> = match grid.cells(&reach) {
                            Some(cs) => cs.iter().flat_map(|c| end_cells.get(c).map(Vec::as_slice).unwrap_or(&[])).copied().collect(),
                            None => all_ends.clone(),
                        };
                        cand.into_iter().filter_map(|k| ends.get(k).copied()).filter(|e| e.dist(p) < tol * 100.0).fold(
                            (false, Cut::Firm),
                            |(cut, kind), e| match (on(x, e), on(y, e)) {
                                (true, true) => (true, kind),
                                (false, false) => (cut, kind),
                                _ if own(e) => (cut, Cut::Weak),
                                _ if kind == Cut::Weak => (cut, kind),
                                _ => (cut, Cut::Apart),
                            },
                        )
                    };
                    let (already, kind) = near_ends();
                    if let (Some(tx), Some(ty)) = (on_x, on_y) {
                        let cut = |sh: &Shape, other: &Shape| {
                            // Both curves must keep the crossing. If the line merges it with
                            // another cut, it can leave the circle's distinct cut disconnected.
                            // A line endpoint already there still marks the crossing on the circle.
                            let line_end_on_circle = already && sh.is_full() && end_param(other, p, tol).is_some();
                            if circle_chord && (line_end_on_circle || (!already && kind == Cut::Firm)) {
                                return Some(Cut::Apart);
                            }
                            (!already).then_some(kind)
                        };
                        if let Some(kind) = cut(x, y)
                            && x.param_on(p, tol).is_some()
                            && let Some(c) = cuts.get_mut(i)
                        {
                            c.push((tx, kind));
                        }
                        if let Some(kind) = cut(y, x)
                            && y.param_on(p, tol).is_some()
                            && let Some(c) = cuts.get_mut(j)
                        {
                            c.push((ty, kind));
                        }
                        if !already && (gi, gj) != (i, j) {
                            anchors.push(p);
                        }
                    }
                }
            }
        }
    }
    // Pieces → edges between merged nodes.
    let mut nodes: Vec<Vec2> = Vec::new();
    // Grid buckets of `tol`-sized cells: merging looks only at neighbouring cells.
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    let mut endpoint_nodes: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let cell = |p: Vec2| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    // Both curves use the same point at a real crossing. Do not join
    // nearby samples from different branches inside a thin lens.
    let mut sources = Vec::new();
    let mut node = |ci: usize, p: Vec2, endpoint: Option<usize>| -> usize {
        let group = endpoint.and_then(|i| endpoint_groups.get(i).copied());
        if let Some(i) = group.and_then(|group| endpoint_nodes.get(&group).copied()) {
            return i;
        }
        let (cx, cy) = cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(v) = grid.get(&(cx + dx, cy + dy))
                    && let Some(i) = v.iter().copied().find(|i| {
                        nodes.get(*i).is_some_and(|q| {
                            cad_geom::profile::same_cut(q.dist(p), tol, ON_CARRIER_TOL, || distinct_cuts(p, *q))
                                && (*q == p || sources.get(*i).is_none_or(|&other| !paired(ci, other)))
                        })
                    })
                {
                    if let Some(group) = group {
                        endpoint_nodes.insert(group, i);
                    }
                    return i;
                }
            }
        }
        if !pairs.is_empty() {
            sources.push(ci);
        }
        nodes.push(p);
        let i = nodes.len() - 1;
        grid.entry((cx, cy)).or_default().push(i);
        if let Some(group) = group {
            endpoint_nodes.insert(group, i);
        }
        i
    };
    // Where curves meet at their carriers' crossing, the cuts on each lie within the tolerance of
    // that point, though not always of each other: they meet at a node there.
    for a in &anchors {
        node(usize::MAX, *a, None);
    }
    let mut loops: Vec<IslandLoop> = Vec::new();
    // The whole circles that made loops of their own: centre, radius and whether the curve is
    // linked (a projected edge, an included curve).
    let mut whole_loops: Vec<(Vec2, f64, bool)> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    for (k, (ci, sh)) in shapes.iter().enumerate() {
        let mut ts = cuts.get(k).cloned().unwrap_or_default();
        ts.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Cuts closer than a few tolerances are one cut (tangent touches give near-double roots);
        // a cut apart is one cut only with a cut within the tolerance of it.
        // A weak cut gives way to the other: it only adds a cut where there was none.
        let scale = match *sh {
            Shape::Line { a, b } => a.dist(b),
            Shape::Round { r, .. } => r,
        };
        let close = (tol * 100.0 / scale.max(1e-12)).max(1e-9);
        let at_point = tol / scale.max(1e-12);
        // Two weak cuts are two crossings next to the same end, not a tangent's double root: a
        // circle just inside a polygon's corner crosses both sides within a fraction of a
        // millimetre of the corner, and each crossing is a corner of its own sliver region
        // (#20661). Only cuts at one point are one cut.
        let same = |a: (f64, Cut), b: (f64, Cut), gap: f64| {
            let both_weak = a.1 == Cut::Weak && b.1 == Cut::Weak;
            if a.1 == Cut::Spline && b.1 == Cut::Spline {
                cad_geom::profile::cut_distance(gap, scale) <= ON_CARRIER_TOL
            } else if a.1 >= Cut::Apart || b.1 >= Cut::Apart || both_weak {
                gap <= at_point
            } else {
                gap < close
            }
        };
        ts.dedup_by(|a, b| {
            let same = same(*a, *b, (a.0 - b.0).abs());
            if same && a.1 > b.1 {
                *b = *a;
            }
            same
        });
        if let (Shape::Round { sweep, .. }, Some(&first), Some(&last)) = (*sh, ts.first(), ts.last())
            && sweep >= TAU - 1e-12
            && ts.len() > 1
            && same(first, last, (first.0 + TAU - last.0).abs())
        {
            if last.1 > first.1 {
                ts.remove(0);
            } else {
                ts.pop();
            }
        }
        let ts: Vec<f64> = ts.into_iter().map(|(t, _)| t).collect();
        let id = sk.curves.get(*ci).map(|c| c.id.clone()).unwrap_or_default();
        let endpoints = sk.curves.get(*ci).filter(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. })).and_then(|c| c.kind.ends());
        let analytic = analytic(*ci);
        let coverage = tags.get(k).copied().flatten().or_else(|| {
            sk.curves
                .get(*ci)
                .filter(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. } | CurveKind::Circle { .. }))
                .map(|_| (*ci, 0, 0, 1))
        });
        let coverage = if ts.is_empty() { coverage } else { None };
        let mut split_coverage = |pieces| {
            let split = analytic && !ts.is_empty();
            if split {
                expected.insert(*ci, vec![pieces]);
            }
            move |piece| if split { Some((*ci, 0, piece, pieces)) } else { coverage }
        };
        match *sh {
            Shape::Line { a, b } => {
                let mut ps = vec![a];
                ps.extend(ts.iter().map(|t| sh.point(*t)));
                ps.push(b);
                let mut fs = vec![0.0];
                fs.extend(ts.iter().map(|t| t.clamp(0.0, 1.0)));
                fs.push(1.0);
                // Pieces split by other curves keep their free-form segment's tag, so a loop that
                // turns at the crossing gets the exact sub-segment up to the true crossing
                // ([`restore_exact`]) rather than the polyline chord to it (#17462). A run that
                // starts or stops at such a crossing is never the whole segment there: it does not
                // run from the segment's start to its end.
                let tag = tags.get(k).copied().flatten();
                let base_range = shape_ranges.get(k).copied().flatten();
                let coverage = split_coverage(ps.len() - 1);
                for (piece, (w, fw)) in ps.windows(2).zip(fs.windows(2)).enumerate() {
                    let (p, q) = (w[0], w[1]);
                    if keep_piece(p, q, p.dist(q)) {
                        let first = piece == 0;
                        let last = piece + 2 == ps.len();
                        let u = node(*ci, p, first.then(|| endpoints.map(|(a, _)| a)).flatten());
                        let v = node(*ci, q, last.then(|| endpoints.map(|(_, b)| b)).flatten());
                        let param_range = match straight_conic_segs.get(ci) {
                            Some(conic) => Some([conic.closest_param(p), conic.closest_param(q)]),
                            None => base_range.map(|[r0, r1]| [r0 + (r1 - r0) * fw[0], r0 + (r1 - r0) * fw[1]]),
                        };
                        edges.push(Edge {
                            seg: Seg2::Line { a: p, b: q },
                            u,
                            v,
                            id: id.clone(),
                            tag,
                            coverage: coverage(piece),
                            analytic,
                            cut: !ts.is_empty(),
                            curve: *ci,
                            param_range,
                        });
                    }
                }
            }
            Shape::Round { c, r, start, sweep } => {
                let full = sweep >= TAU - 1e-12;
                if full && ts.is_empty() {
                    // A circle drawn onto a linked circle (a hole's projected rim) bounds the same
                    // region: the first of the two in sketch order makes the loop, as where the
                    // pieces of curves lie on each other ([`without_overlaps`]). Two circles of the
                    // sketch's own drawn on each other stay a profile each (#10521).
                    let linked = sk.curves.get(*ci).is_some_and(|c| c.link.is_some());
                    if whole_loops.iter().any(|&(c2, r2, l2)| (linked || l2) && same_circle(c, r, c2, r2, tol)) {
                        continue;
                    }
                    whole_loops.push((c, r, linked));
                    loops.push(
                        IslandLoop::new(
                            Loop2::circle(c, r),
                            vec![id.clone()],
                            usize::MAX - *ci,
                            whole_graph_complete.then(|| vec![id.clone()]),
                            (0, *ci, 0),
                            false,
                        )
                        .with_seg_sources(vec![LoopSegSource { curve: *ci, id: id.clone(), span: None, closed: true }]),
                    );
                    continue;
                }
                let mut bounds: Vec<f64> =
                    if full { ts.clone() } else { std::iter::once(0.0).chain(ts.iter().copied()).chain(std::iter::once(sweep)).collect() };
                if full {
                    let first = bounds.first().copied().unwrap_or(0.0);
                    bounds.push(first + TAU);
                }
                let coverage = split_coverage(bounds.len() - 1);
                for (piece, w) in bounds.windows(2).enumerate() {
                    let (t0, t1) = (w[0], w[1]);
                    let seg = Seg2::Arc { center: c, radius: r, start: start + t0, sweep: t1 - t0 };
                    if !keep_piece(seg.start(), seg.end(), seg.length()) {
                        continue;
                    }
                    let first = !full && piece == 0;
                    let last = !full && piece + 2 == bounds.len();
                    let u = node(*ci, seg.start(), first.then(|| endpoints.map(|(a, _)| a)).flatten());
                    let v = node(*ci, seg.end(), last.then(|| endpoints.map(|(_, b)| b)).flatten());
                    edges.push(Edge {
                        seg,
                        u,
                        v,
                        id: id.clone(),
                        tag: None,
                        coverage: coverage(piece),
                        analytic,
                        cut: !ts.is_empty(),
                        curve: *ci,
                        param_range: None,
                    });
                }
            }
        }
    }
    // A piece no longer than the end join tolerance that runs beside another piece between the
    // same two nodes is a point: its ends become one node. A split next to where a line touches
    // an arc leaves such pairs, and the hairline face they close hides the profile around them
    // (#14512). A short piece with no such partner is a gap the sketch keeps open, so it stays.
    let mut between = std::collections::HashMap::<(usize, usize), usize>::new();
    for e in &edges {
        *between.entry((e.u.min(e.v), e.u.max(e.v))).or_default() += 1;
    }
    let mut short: Vec<usize> = (0..nodes.len()).collect();
    let edge_count = edges.len();
    // Count before discarding short, overlapping or dangling edges. If a
    // piece is missing we cannot certify a complete saved lens.
    let mut edge_counts = std::collections::HashMap::<usize, usize>::new();
    if !paired_curves.is_empty() {
        for edge in &edges {
            *edge_counts.entry(edge.curve).or_default() += 1;
        }
    }
    edges.retain(|e| {
        let length = match e.seg {
            Seg2::Line { a, b } => a.dist(b),
            Seg2::Arc { radius, sweep, .. } => radius * sweep.abs(),
            _ => f64::INFINITY,
        };
        // Two distinct crossings on a cubic can bound a short arc.
        if length > ENDPOINT_JOIN_TOL || e.u == e.v || between[&(e.u.min(e.v), e.u.max(e.v))] < 2 || distinct_cuts(e.seg.start(), e.seg.end()) {
            return true;
        }
        union(&mut short, e.u, e.v);
        false
    });
    for e in &mut edges {
        e.u = find(&mut short, e.u);
        e.v = find(&mut short, e.v);
    }
    // A line or short arc whose ends merged into one node within `tol` is a zero-length
    // self-loop (such as a micro-step between MERGE_TOL and tol): left in the graph, its two
    // half-edges break the face walk around the enclosing loop. Longer self-loops (a full
    // circle cut at one point, or a lone piece > tol bridged only by ENDPOINT_JOIN_TOL) stay.
    edges.retain(|e| {
        if e.u != e.v {
            return true;
        }
        match e.seg {
            Seg2::Line { a, b } => a.dist(b) > tol,
            Seg2::Arc { radius, sweep, .. } => (sweep.abs() >= TAU - 1e-6 && radius > MERGE_TOL) || radius * sweep.abs() > tol,
            _ => true,
        }
    });
    let n = nodes.len();
    // How a half-edge leaves its start and reaches its end: a chord sampled from a free-form
    // curve by the part of the exact curve it stands for, so that the turn at a corner sees the
    // curve's own tangent and bend (a chord of a spline that leaves a corner along an arc, on
    // the arc's outside, starts off on its inside).
    let course_of = |h: usize| -> Option<Seg2> {
        let (seg, _, _) = half_edge(&edges, h)?;
        let Some((ci, k, _, _)) = edges.get(h / 2).and_then(|e| e.tag) else { return Some(seg) };
        #[cfg(test)]
        tests::island_course::SPLITS.with(|n| n.set(n.get() + 1));
        Some(exact.get(&ci).and_then(|ex| ex.get(k)).and_then(|ex| exact_between(ex, seg.start(), seg.end(), tol)).unwrap_or(seg))
    };
    // The walk asks for a half-edge's course when it takes it, at its twin, and at each corner
    // it turns past it. It depends only on the edge, which no pass changes: worked out once.
    let courses: Vec<std::cell::OnceCell<Option<Seg2>>> = vec![std::cell::OnceCell::new(); edges.len() * 2];
    let course = |h: usize| -> Option<Seg2> {
        #[cfg(test)]
        {
            if !tests::island_course::MEMO.with(std::cell::Cell::get) {
                return course_of(h);
            }
        }
        courses.get(h).and_then(|c| *c.get_or_init(|| course_of(h)))
    };
    // A fit spline can retrace a straight span. Test the span that supplied
    // each piece before pruning, even when the spline has several spans.
    let straight_cubic = |e: &Edge, other: usize| {
        if pairs.is_empty() {
            return false;
        }
        if e.curve == other {
            return e.tag.and_then(|(ci, k, ..)| exact.get(&ci)?.get(k)).is_some_and(cubic_on_line);
        }
        exact.get(&e.curve).is_some_and(|s| matches!(s.as_slice(), [seg] if cubic_on_chord(seg)))
    };
    // Use the same order at spline crossings when trying joins and tracing the final regions.
    let next_edge = |h: usize, seg: Seg2, outgoing: &[usize]| {
        let back = (-course(h).unwrap_or(seg).end_tangent()).angle();
        let twin = h ^ 1;
        let kt = course(twin).map(|ts| curvature(&ts)).unwrap_or(0.0);
        let leaving = outgoing.iter().filter(|&&o| o != twin).filter_map(|&o| course(o).map(|os| (os, o)));
        let pair_of = |a: usize, b: usize| {
            if pairs.is_empty() {
                return None;
            }
            let i = edges.get(a / 2)?.curve;
            let j = edges.get(b / 2)?.curve;
            Some((i, j, pairs.get(&pair_key(i, j))?))
        };
        let order = |a: Option<usize>, b: usize| {
            let (i, j, pair) = pair_of(a.unwrap_or(twin), b)?;
            let first = exact.get(&i.min(j))?.first()?;
            let p = seg.end();
            let cmp = if p == first.start() {
                pair.start
            } else if p == first.end() {
                pair.end
            } else {
                return None;
            };
            Some(if i < j { cmp } else { cmp.reverse() })
        };
        // A contact can be a touch. Order tangent branches by curvature unless
        // the projection proves that the two cubics change sides here.
        let touches = |(s, o): (Seg2, usize)| {
            let turn = clockwise_turn(back, &s);
            turn.min(TAU - turn) <= TANGENT_ANGLE_TOL
                && !pair_of(twin, o).is_some_and(|(_, _, pair)| pair.points.iter().any(|p| p.dist(seg.end()) <= ON_CARRIER_TOL))
        };
        if !pairs.is_empty() && cubic_nodes.contains(seg.end()) && !leaving.clone().any(touches) {
            let turn = |s: &Seg2| clockwise_turn(back, s);
            leaving.min_by(|(a, _), (b, _)| turn(a).total_cmp(&turn(b))).map(|(_, i)| i)
        } else {
            first_turn_by(back, kt, chord(&seg), leaving, order)
        }
    };
    let corners = (turns == Turns::ByPieces).then_some(nodes.as_slice());
    // One edge where pieces overlap, then prune dangling edges.
    let (twins, before) = {
        // Two sampled pieces of two curves between the same nodes are one where a crossing cut
        // one: the curves cross next to a sample point, with nothing between them. Kept both,
        // they turn one way at one end and the other way at the other (#38165). So are two whose
        // curves stay within the tolerance of each other all the way, as near the ends of a side
        // drawn twice.
        let part = |e: &Edge| {
            let (ci, k, _, _) = e.tag?;
            exact_between(exact.get(&ci)?.get(k)?, e.seg.start(), e.seg.end(), tol)
        };
        let one_course = |a: &Edge, b: &Edge| {
            if (a.analytic || straight_cubic(a, b.curve)) && (b.analytic || straight_cubic(b, a.curve)) {
                return true;
            }
            turns == Turns::ByPieces
                && a.tag.is_some()
                && b.tag.is_some()
                && a.curve != b.curve
                && !paired(a.curve, b.curve)
                && (a.cut
                    || b.cut
                    || part(a).zip(part(b)).is_some_and(|(a, b)| {
                        [0.25, 0.5, 0.75].iter().all(|t| {
                            let p = a.point_at(*t);
                            b.point_at(b.closest_param(p)).dist(p) <= tol
                        })
                    }))
        };
        settled_overlaps(n, &edges, tol, corners, &one_course, &next_edge)
    };
    let mut alive: Vec<bool> = twins.iter().map(Option::is_none).collect();
    // The curves of the pieces left out on each kept piece (a side drawn on a projected edge).
    let mut also: Vec<Vec<String>> = vec![Vec::new(); edges.len()];
    for (e, twin) in edges.iter().zip(&twins) {
        if let Some(list) = twin.and_then(|k| also.get_mut(k))
            && !list.contains(&e.id)
        {
            list.push(e.id.clone());
        }
    }
    let unambiguous_splits = edges.len() == edge_count && alive.iter().all(|&kept| kept);
    // A spline can run from a lens to its own loop. Edges on no cycle
    // would join the two components and prevent the loop from nesting
    // inside the surrounding face. Keep the span that divides the lens.
    let mut removed_bridges = Vec::new();
    if !looped_boundaries.is_empty() {
        let bridge = bridges(n, edges.iter().zip(&alive).map(|(e, &live)| live.then_some((e.u, e.v))));
        for ((e, live), is_bridge) in edges.iter().zip(&mut alive).zip(bridge) {
            if is_bridge && looped_boundaries.contains(&e.curve) {
                removed_bridges.push((e.u, e.v));
                *live = false;
            }
        }
    }
    let drawn = alive.iter().filter(|a| **a).count();
    let degree = prune_dangling_edges(n, &edges, &mut alive);
    let loose = alive.iter().filter(|a| **a).count() < drawn;
    // A split within an analytic curve is transparent to boundary identity only when its
    // other incident edges were dangling. Collapsed or overlapping edges cannot supply
    // that proof. Complete loop coverage still checks every piece in order.
    let mut coverage: Vec<Option<Piece>> = edges.iter().map(|e| e.coverage).collect();
    for ((e, &kept), covered) in edges.iter().zip(&alive).zip(&mut coverage) {
        if !kept || !e.analytic {
            continue;
        }
        let Some((ci, _, piece, pieces)) = *covered else { continue };
        let closed = matches!(sk.curves[ci].kind, CurveKind::Circle { .. });
        if (closed || pieces > 1)
            && (!unambiguous_splits || ((closed || piece > 0) && degree[e.u] != 2) || ((closed || piece + 1 < pieces) && degree[e.v] != 2))
        {
            *covered = None;
        }
    }

    // Components over nodes for nesting.
    let mut comp: Vec<usize> = (0..n).collect();
    for (e, a) in edges.iter().zip(&alive) {
        if *a {
            union(&mut comp, e.v, e.u);
        }
    }

    // Two faces can share a third spline. They must test their common
    // boundary the same way, even if only one face uses a paired cubic.
    // Keep that test for the separate loop as well.
    let exact_boundary = |curve: &usize| paired_curves.contains(curve) || looped_boundaries.contains(curve);
    let mut paired_components = HashSet::new();
    if !paired_curves.is_empty() {
        for (e, &live) in edges.iter().zip(&alive) {
            if live && exact_boundary(&e.curve) {
                paired_components.insert(find(&mut comp, e.u));
            }
        }
    }

    let curve_end_index = if alive.iter().any(|&a| a) { CurveEndIndex::new(&curve_ends, tol) } else { CurveEndIndex::new(&[], tol) };
    let mut pass = 0;
    let kept = loops.len();
    let mut failed = HashSet::new();
    let whole = loop {
        failed.clear();
        loops.truncate(kept);
        let mut slivers: Vec<usize> = Vec::new();
        // Half-edges whose twins lobes left out, and each loop kept with its half-edges and
        // whether it is thinner than [`LOBE_WIDTH`].
        let mut lobe_twins: HashSet<usize> = HashSet::new();
        let mut traced: Vec<(usize, Vec<usize>, bool)> = Vec::new();
        let joints = node_joints(n, &edges, &alive);
        let walks = closed_walks(n, &edges, &alive, corners, &next_edge, |start| {
            if !pairs.is_empty()
                && let Some(e) = edges.get(start / 2)
            {
                failed.insert(find(&mut comp, e.u));
            }
        });
        let whole = pass == 0 && walks_every_region(n, &edges, &alive, &walks);
        let mut traces: Vec<Walk> = Vec::new();
        for mut hs in walks {
            let Some(&start) = hs.first() else { continue };
            let mut segs = Vec::new();
            let mut edge_nodes = Vec::new();
            let mut edge_analytic = Vec::new();
            let mut ids = Vec::new();
            let mut edge_curves = Vec::new();
            let mut param_ranges = Vec::new();
            let mut alts: Vec<Vec<String>> = Vec::new();
            let mut ptags: Vec<Option<(Piece, bool)>> = Vec::new();
            let mut coverage_tags = Vec::new();
            for &h in &hs {
                let (Some((seg, from, to)), Some(e)) = (half_edge(&edges, h), edges.get(h / 2)) else { continue };
                segs.push(seg);
                edge_nodes.push((from, to));
                ids.push(e.id.clone());
                edge_curves.push(e.curve);
                param_ranges.push(e.param_range.map(|[t0, t1]| if h.is_multiple_of(2) { [t0, t1] } else { [t1, t0] }));
                alts.push(also.get(h / 2).cloned().unwrap_or_default());
                ptags.push(e.tag.map(|t| (t, h.is_multiple_of(2))));
                coverage_tags.push(coverage.get(h / 2).copied().flatten().map(|t| (t, h.is_multiple_of(2))));
                edge_analytic.push(e.analytic);
            }
            // The first chords of two splines can coincide up to their
            // crossing. Measure the lobe on the arcs before discarding it
            // and its twin. A proven crossing can close even a thin lens.
            let arcs = (!pairs.is_empty()).then(|| {
                hs.iter()
                    .zip(&segs)
                    .map(|(&h, &s)| if edges.get(h / 2).is_some_and(|e| paired_curves.contains(&e.curve)) { course(h).unwrap_or(s) } else { s })
                    .collect::<Vec<_>>()
            });
            let keep =
                without_lobes_of_no_area(arcs.as_deref().unwrap_or(&segs), &edge_nodes, |q| curve_end_index.contains(q) || cubic_nodes.contains(q));
            // The lobe traced from its other side is a loop of its own: no region either (below).
            lobe_twins.extend(hs.iter().zip(&keep).filter(|(_, k)| !**k).map(|(h, _)| h ^ 1));
            if keep.iter().any(|k| !k) {
                fn kept<T>(v: &mut Vec<T>, keep: &[bool]) {
                    let mut k = keep.iter();
                    v.retain(|_| k.next().copied().unwrap_or(true));
                }
                kept(&mut segs, &keep);
                kept(&mut hs, &keep);
                kept(&mut edge_nodes, &keep);
                kept(&mut edge_analytic, &keep);
                kept(&mut ids, &keep);
                kept(&mut edge_curves, &keep);
                kept(&mut param_ranges, &keep);
                kept(&mut alts, &keep);
                kept(&mut ptags, &keep);
                kept(&mut coverage_tags, &keep);
            }
            let segs = close_graph_joints(segs, &edge_nodes, &edge_analytic, &joints, TANGENT_JOIN_TOL);
            traces.push(Walk { start, segs, hs, nodes: edge_nodes, ids, curves: edge_curves, param_ranges, alts, ptags, coverage_tags });
        }
        // By pieces, the curves come back in all loops together: a corner where one keeps the
        // chords is one of chords in each that has it, or two regions' copies of a shared edge
        // would differ.
        let mut by_chords: HashSet<usize> = HashSet::new();
        let mut restored: Vec<(Vec<Seg2>, Vec<LoopSegSource>)> = vec![Default::default(); traces.len()];
        let mut again: Vec<usize> = (0..traces.len()).collect();
        while !again.is_empty() {
            let mut more: HashSet<usize> = HashSet::new();
            for &i in &again {
                let (Some(w), Some(to)) = (traces.get(i), restored.get_mut(i)) else { continue };
                let (segs, sources, without) =
                    restore_exact(w, &exact, &cubic_nodes, &straight_conic_segs, &split_ranges, corners.map(|at| (&by_chords, at)));
                *to = (segs, sources);
                more.extend(without);
            }
            again = if more.is_empty() {
                Vec::new()
            } else {
                traces.iter().enumerate().filter(|(_, w)| w.nodes.iter().any(|e| more.contains(&e.1))).map(|(i, _)| i).collect()
            };
            by_chords.extend(more);
        }
        for (trace, (segs, mut seg_sources)) in traces.into_iter().zip(restored) {
            let Walk { start, hs, ids, alts, coverage_tags, .. } = trace;
            for src in &mut seg_sources {
                src.closed = closed_curves.contains(&src.curve);
            }
            let lp = Loop2 { segs: close_line_joints(segs, ENDPOINT_JOIN_TOL) };
            let area = lp.signed_area();
            let perimeter: f64 = lp.segs.iter().map(Seg2::length).sum();
            // A sliver a chorded curve's chords leave against an analytic curve where the two
            // only touch: the tangent contact is found as two crossings a few hundredths apart. The
            // drawing has no region there, so its longest chord goes and the sliver joins the region
            // across it (one more pass) -- but only where its corners are crossings, not a curve's own
            // ends: a thin region a curve closes against its chord, at its ends, is a region.
            if pass == 0
                && area > 1e-9
                && area < SLIVER_AREA
                && 2.0 * area / perimeter.max(1e-12) < SLIVER_WIDTH
                && !lp.segs.iter().any(|s| curve_end_index.contains(s.start()) || cubic_nodes.contains(s.start()))
            {
                let chord = hs
                    .iter()
                    .filter_map(|&h| edges.get(h / 2).filter(|e| !e.analytic).map(|e| (e.seg.length(), h / 2)))
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((_, ei)) = chord {
                    slivers.push(ei);
                }
            }
            // A lens can end in a short edge between two proven crossings.
            // Dropping it gives its area to the outer loop.
            let lens = || {
                lp.segs.len() == 2
                    && hs
                        .first()
                        .and_then(|h| edges.get(h / 2))
                        .is_some_and(|e| hs.iter().any(|h| edges.get(h / 2).is_some_and(|f| paired(e.curve, f.curve))))
            };
            let between_hits = || lp.segs.iter().any(|s| cubic_nodes.contains(s.start()) && cubic_nodes.contains(s.end()));
            if bounds_a_region(area, perimeter) || (!pairs.is_empty() && area > 0. && (lens() || between_hits())) {
                let c = edges.get(start / 2).map(|e| find(&mut comp, e.u)).unwrap_or(0);
                let curve = edges.get(start / 2).map(|e| e.curve).unwrap_or(usize::MAX);
                let complete = whole_graph_complete.then(|| complete_loop(&coverage_tags, &expected, sk)).flatten();
                let paired = paired_components.contains(&c);
                let mut face = IslandLoop::new(lp, ids, c, complete, (1, curve, start), paired).with_alternates(alts);
                face.shared_cubic = !cubics.is_empty() && hs.iter().any(|h| edges.get(h / 2).is_some_and(|e| cubics.contains_key(&e.curve)));
                // A saved side still matters if a change to the tangents
                // has taken the two splines out of the paired search.
                if paired
                    || hs
                        .iter()
                        .any(|h| edges.get(h / 2).and_then(|e| sk.curves.get(e.curve)).is_some_and(|c| matches!(c.kind, CurveKind::Spline { .. })))
                {
                    face.outer_edges = hs
                        .iter()
                        .map(|&h| {
                            let count = edges.get(h / 2).and_then(|e| edge_counts.get(&e.curve)).copied().unwrap_or_default();
                            (h, count)
                        })
                        .collect();
                }
                traced.push((loops.len(), hs, 2.0 * area.abs() < LOBE_WIDTH * perimeter));
                loops.push(face.with_seg_sources(seg_sources));
            }
        }
        record_splits(&before, &edges, &twins, &curve_end_index, &traced, &mut loops);
        // A thin loop made only of the other sides of lobes another loop left out is that lobe
        // seen from outside: no region of its own, so "all" doesn't build it alone (#22630).
        let gone: HashSet<usize> =
            traced.iter().filter(|(_, hs, thin)| *thin && !hs.is_empty() && hs.iter().all(|h| lobe_twins.contains(h))).map(|(i, _, _)| *i).collect();
        if !gone.is_empty() {
            let mut i = 0;
            loops.retain(|_| {
                i += 1;
                !gone.contains(&(i - 1))
            });
        }
        if pass == 0 && !slivers.is_empty() {
            for ei in slivers {
                if let Some(a) = alive.get_mut(ei) {
                    *a = false;
                }
            }
            // A side of a sliver can be several chords, where the two curves are sampled at other
            // points. With one gone the others lead nowhere, and the walk round the region
            // beside them would end there and lose it (#38165): they go too.
            if turns == Turns::ByPieces {
                prune_dangling_edges(n, &edges, &mut alive);
            }
            pass = 1;
            continue;
        }
        break whole;
    };
    if incomplete {
        // The limit also stops the ordinary search for pairs that do
        // not have a monotone projection on their common chord.
        unresolved.extend(cubics.keys().copied());
    } else if !pairs.is_empty() {
        // A connected component has E - V + 1 bounded faces. A zero-area
        // walk in a separate component cannot invalidate this pair.
        let mut vertices = HashSet::new();
        let mut missing: std::collections::HashMap<_, _> = paired_components.into_iter().map(|c| (c, 1isize)).collect();
        for (edge, &live) in edges.iter().zip(&alive) {
            if live && let Some(faces) = missing.get_mut(&find(&mut comp, edge.u)) {
                *faces += 1;
                *faces -= isize::from(vertices.insert(edge.u)) + isize::from(vertices.insert(edge.v));
            }
        }
        for lp in loops.iter().skip(kept) {
            if let Some(faces) = missing.get_mut(&lp.comp) {
                *faces -= 1;
            }
        }
        failed.extend(missing.into_iter().filter_map(|(c, n)| (n > 0).then_some(c)));
        for e in &edges {
            if exact_boundary(&e.curve) && failed.contains(&find(&mut comp, e.u)) {
                unresolved.insert(e.curve);
            }
        }
    }
    if solidcraft_kernel::HAS_KERNEL && !incomplete && !cubics.is_empty() && retraced.is_empty() {
        // A path of unused lines between the ends of a cubic closes a
        // face. If the remaining faces reach only one common end, a
        // crossing between the chords can have lost the opposite face.
        if cubics.keys().any(|i| !paired_curves.contains(i)) && edges.iter().any(|e| e.analytic) {
            let used: HashSet<_> = loops.iter().flat_map(|lp| lp.ids.iter().chain(lp.alternates.iter().flatten())).collect();
            let mut paths: Vec<_> = (0..n).collect();
            let mut ends = std::collections::HashMap::<_, [Option<usize>; 2]>::new();
            for (e, &live) in edges.iter().zip(&alive) {
                if !live {
                    continue;
                }
                if let Some(seg) = cubics.get(&e.curve) {
                    if paired_curves.contains(&e.curve) {
                        continue;
                    }
                    let nodes = ends.entry(e.curve).or_default();
                    if e.seg.start() == seg.start() {
                        nodes[0] = Some(e.u);
                    }
                    if e.seg.end() == seg.end() {
                        nodes[1] = Some(e.v);
                    }
                } else if e.analytic && matches!(sk.curves.get(e.curve).map(|c| &c.kind), Some(CurveKind::Line { .. })) && !used.contains(&e.id) {
                    union(&mut paths, e.u, e.v);
                }
            }
            let mut covered = HashSet::new();
            for &(h, _) in loops.iter().flat_map(|lp| &lp.outer_edges) {
                if let Some(e) = edges.get(h / 2) {
                    covered.extend([e.u, e.v]);
                }
            }
            for (ci, nodes) in ends {
                if let [Some(a), Some(b)] = nodes
                    && a != b
                    && covered.contains(&a) != covered.contains(&b)
                    && find(&mut paths, a) == find(&mut paths, b)
                {
                    retraced.insert(ci);
                }
            }
        }
        // A cubic with a second route between its ends is not a bridge.
        // Its two half-edges cannot belong to the same face. Different
        // stretches of the same curve can, so compare edges, not IDs.
        let mut seen = HashSet::new();
        for face in &loops {
            seen.clear();
            for &(h, _) in &face.outer_edges {
                if !seen.insert(h / 2)
                    && let Some(edge) = edges.get(h / 2)
                    && unmatched_cubic(&edge.curve)
                {
                    retraced.insert(edge.curve);
                }
            }
        }
    }
    // Only the default material pick needs the original connections.
    // Keep the separate components for nesting and explicit picks.
    if !removed_bridges.is_empty() {
        for (u, v) in removed_bridges {
            union(&mut comp, u, v);
        }
        for face in loops.iter_mut().skip(kept) {
            face.drawing_comp = find(&mut comp, face.comp);
        }
    }
    Island { loops, incomplete, unresolved, crossed, whole, loose }
}

/// Which edges are bridges (on no cycle): an iterative depth-first search with low-links, so a
/// long chain cannot overflow the stack. Parallel edges are told apart by their index.
/// A missing edge keeps its index but does not participate in the search.
pub(super) fn bridges(n: usize, edges: impl ExactSizeIterator<Item = Option<(usize, usize)>>) -> Vec<bool> {
    let mut bridge = vec![false; edges.len()];
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (i, pair) in edges.enumerate() {
        let Some((a, b)) = pair else { continue };
        if a == b {
            continue;
        }
        if let Some(l) = adj.get_mut(a) {
            l.push((b, i));
        }
        if let Some(l) = adj.get_mut(b) {
            l.push((a, i));
        }
    }
    let mut disc = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut clock = 0usize;
    for root in 0..n {
        if disc.get(root).copied() != Some(usize::MAX) {
            continue;
        }
        // (node, edge it was reached by, next neighbour to look at)
        let mut stack: Vec<(usize, usize, usize)> = vec![(root, usize::MAX, 0)];
        if let Some(d) = disc.get_mut(root) {
            *d = clock;
        }
        if let Some(l) = low.get_mut(root) {
            *l = clock;
        }
        clock += 1;
        while let Some(&(v, via, k)) = stack.last() {
            if let Some(&(w, ei)) = adj.get(v).and_then(|l| l.get(k)) {
                if let Some(top) = stack.last_mut() {
                    top.2 += 1;
                }
                if ei == via {
                    continue;
                }
                match disc.get(w).copied() {
                    Some(usize::MAX) => {
                        if let Some(d) = disc.get_mut(w) {
                            *d = clock;
                        }
                        if let Some(l) = low.get_mut(w) {
                            *l = clock;
                        }
                        clock += 1;
                        stack.push((w, ei, 0));
                    }
                    Some(dw) => {
                        if let Some(l) = low.get_mut(v) {
                            *l = (*l).min(dw);
                        }
                    }
                    None => {}
                }
            } else {
                stack.pop();
                if let Some(&(p, _, _)) = stack.last() {
                    let lv = low.get(v).copied().unwrap_or(0);
                    if let Some(l) = low.get_mut(p) {
                        *l = (*l).min(lv);
                    }
                    if lv > disc.get(p).copied().unwrap_or(0)
                        && let Some(b) = bridge.get_mut(via)
                    {
                        *b = true;
                    }
                }
            }
        }
    }
    bridge
}

/// Prune dangling edges (any alive edge with an endpoint of degree < 2) in O(N + E) via
/// Kahn-style peeling, returning the final degree of every node over the surviving alive edges.
fn prune_dangling_edges(n: usize, edges: &[Edge], alive: &mut [bool]) -> Vec<usize> {
    let mut degree = vec![0usize; n];
    let mut incident: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ei, (e, &kept)) in edges.iter().zip(alive.iter()).enumerate() {
        if !kept {
            continue;
        }
        if let Some(d) = degree.get_mut(e.u) {
            *d += 1;
        }
        if let Some(d) = degree.get_mut(e.v) {
            *d += 1;
        }
        if let Some(adj) = incident.get_mut(e.u) {
            adj.push(ei);
        }
        if e.v != e.u
            && let Some(adj) = incident.get_mut(e.v)
        {
            adj.push(ei);
        }
    }
    let mut queue: std::collections::VecDeque<usize> = degree.iter().enumerate().filter_map(|(v, &d)| (d == 1).then_some(v)).collect();
    while let Some(v) = queue.pop_front() {
        let Some(adj) = incident.get(v) else { continue };
        for &ei in adj {
            let Some(a) = alive.get_mut(ei) else { continue };
            if !*a {
                continue;
            }
            *a = false;
            let Some(e) = edges.get(ei) else { continue };
            if let Some(d) = degree.get_mut(e.u) {
                *d = d.saturating_sub(1);
                if *d == 1 {
                    queue.push_back(e.u);
                }
            }
            if let Some(d) = degree.get_mut(e.v) {
                *d = d.saturating_sub(1);
                if *d == 1 {
                    queue.push_back(e.v);
                }
            }
        }
    }
    degree
}

/// Spatial lookup for curve endpoints within `tol`, switching to a uniform `tol`-sized grid
/// once there are more than 16 endpoints so each query only checks its 3x3 cell neighbourhood.
struct CurveEndIndex<'a> {
    ends: &'a [Vec2],
    tol: f64,
    cell_size: f64,
    grid: Option<std::collections::HashMap<(i64, i64), Vec<Vec2>>>,
}

impl<'a> CurveEndIndex<'a> {
    fn new(ends: &'a [Vec2], tol: f64) -> Self {
        let cell_size = tol.max(1e-12);
        let grid = (ends.len() > 16).then(|| {
            let mut map: std::collections::HashMap<(i64, i64), Vec<Vec2>> = std::collections::HashMap::with_capacity(ends.len());
            for &p in ends {
                if p.is_finite() {
                    let cell = ((p.x / cell_size).floor() as i64, (p.y / cell_size).floor() as i64);
                    map.entry(cell).or_default().push(p);
                }
            }
            map
        });
        Self { ends, tol, cell_size, grid }
    }

    fn contains(&self, q: Vec2) -> bool {
        if !q.is_finite() {
            return false;
        }
        let Some(grid) = &self.grid else {
            return self.ends.iter().any(|e| e.dist(q) <= self.tol);
        };
        let cx = (q.x / self.cell_size).floor() as i64;
        let cy = (q.y / self.cell_size).floor() as i64;
        for dx in -1..=1 {
            let Some(nx) = cx.checked_add(dx) else { continue };
            for dy in -1..=1 {
                let Some(ny) = cy.checked_add(dy) else { continue };
                if grid.get(&(nx, ny)).is_some_and(|pts| pts.iter().any(|e| e.dist(q) <= self.tol)) {
                    return true;
                }
            }
        }
        false
    }
}

/// Which half-edges of a traced loop stay: a lobe (a stretch back to the node it left) of no area
/// is left out, as the lens two near-tangent crossings leave (#14182), and so is one thinner than
/// [`LOBE_WIDTH`] in a loop that is not, as an outline folding back on itself leaves (#22630):
/// where two curves cross, never at a curve's end (`at_end`), where a thin region drawn on its
/// own touches another outline at a corner.
fn without_lobes_of_no_area(segs: &[Seg2], edge_nodes: &[(usize, usize)], at_end: impl Fn(Vec2) -> bool) -> Vec<bool> {
    let n = segs.len();
    let mut keep = vec![true; n];
    // The edges leaving each node, in loop order: a lobe closes only at a node two edges leave.
    // A loop through its nodes once each (an imported outline does) has none, so the search below
    // would look the whole loop round for every edge of it: time in the square of its length.
    // Where two edges do leave a node, the next of them after an edge is found without scanning.
    let mut starts: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for (i, e) in edge_nodes.iter().enumerate().take(n) {
        starts.entry(e.0).or_default().push(i);
    }
    if starts.values().all(|s| s.len() < 2) {
        return keep;
    }
    // Thin lobes go only from a loop that is not thin itself: a thin region (a flat curve over
    // its chord, sampled into pieces that meet the chord) is made of such lobes and stays whole.
    let loop_perimeter: f64 = segs.iter().map(Seg2::length).sum();
    let wide_loop = 2.0 * area_about_start(segs).abs() >= LOBE_WIDTH * loop_perimeter;
    // The edges taken out so far: the search stops at the first of them, as the loop it walks does.
    let mut removed: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut i = 0;
    while i < n {
        if !keep.get(i).copied().unwrap_or(false) {
            i += 1;
            continue;
        }
        let from = edge_nodes.get(i).map(|e| e.0);
        let leaves = from.and_then(|from| starts.get(&from)).filter(|leaves| leaves.len() > 1);
        // The next edge leaving `from` after `i`, around the loop.
        let back = leaves.and_then(|leaves| {
            let next = leaves.partition_point(|&j| j <= i);
            let j = leaves.get(next).copied().or_else(|| leaves.first().copied())?;
            (j != i).then_some(j)
        });
        // A lobe is a stretch back to the node it left: anything taken out before that node is
        // reached ends the walk, and with it the search for one.
        let back = back.filter(|&j| {
            if j > i {
                removed.range(i + 1..=j).next().is_none()
            } else {
                removed.range(i + 1..n).next().is_none() && removed.range(..=j).next().is_none()
            }
        });
        let lobe = back.and_then(|j| {
            let idx: Vec<usize> = (0..n).map(|d| (i + d) % n).take_while(|&k| k != j).collect();
            let lobe: Vec<Seg2> = idx.iter().filter_map(|&k| segs.get(k).copied()).collect();
            let area = area_about_start(&lobe);
            let perimeter: f64 = lobe.iter().map(Seg2::length).sum();
            let at_corner = segs.get(i).is_some_and(|s| at_end(s.start()));
            // Only paired splines supply cubic arcs to this walk. As for
            // the opposite face, keep a nonzero lens even below 1e-9 mm².
            if at_corner && area != 0. && lobe.iter().all(|s| matches!(s, Seg2::Cubic { .. })) {
                return None;
            }
            let thin = wide_loop && 2.0 * area.abs() < LOBE_WIDTH * perimeter && !at_corner;
            (idx.len() < n && (area.abs() <= 1e-9 || thin)).then_some(idx)
        });
        match lobe {
            Some(idx) => idx.into_iter().for_each(|k| {
                if let Some(x) = keep.get_mut(k) {
                    *x = false;
                }
                removed.insert(k);
            }),
            None => i += 1,
        }
    }
    keep
}

/// Signed area about the loop's first point: far from the origin a loop closed only to round-off
/// is off by the gap times the distance.
fn area_about_start(segs: &[Seg2]) -> f64 {
    let Some(o) = segs.first().map(Seg2::start) else { return 0.0 };
    segs.iter().map(|s| s.area_term() - 0.5 * o.cross(s.end() - s.start())).sum()
}

/// Chord tolerance of the polylines free-form curves take part in the profile graph as.
const SAMPLE_TOL: f64 = 1e-3;

/// The polyline of a free-form segment, through every point of `ends` (sorted by x) lying on
/// the segment within `tol`, away from its own ends. The chords stray from the curve by up to
/// [`SAMPLE_TOL`], far more than `tol`: a curve ending on the segment between two samples, on
/// the side away from the chord, ended short of the polyline and never met it, so the regions
/// it closes were not found (#12324). Each such end is a sample of the polyline instead.
fn polyline_through(seg: &Seg2, ends: &[Vec2], tol: f64, keep_spans: bool) -> Vec<Vec2> {
    let hit_tol = if keep_spans { ON_CARRIER_TOL } else { tol };
    let poly = seg.polyline(SAMPLE_TOL);
    let bounds = poly
        .iter()
        .fold(Aabb2::EMPTY, |mut b, p| {
            b.add(*p);
            b
        })
        .inflated(SAMPLE_TOL + tol);
    if !(bounds.min.is_finite() && bounds.max.is_finite()) {
        return poly;
    }
    let from = ends.partition_point(|p| p.x < bounds.min.x);
    let mut on: Vec<(f64, Vec2)> = Vec::new();
    for &e in ends.get(from..).unwrap_or(&[]) {
        if e.x > bounds.max.x {
            break;
        }
        if e.y < bounds.min.y || e.y > bounds.max.y {
            continue;
        }
        let s = seg.closest_param(e);
        let q = seg.point_at(s);
        let interior = if keep_spans && matches!(seg, Seg2::Cubic { .. }) { s > 0.0 && s < 1.0 } else { (1e-9..1.0 - 1e-9).contains(&s) };
        if interior && q.dist(e) <= hit_tol && q.dist(seg.start()) > hit_tol && q.dist(seg.end()) > hit_tol {
            on.push((s, e));
        }
    }
    if on.is_empty() {
        return poly;
    }
    on.sort_by(|a, b| a.0.total_cmp(&b.0));
    on.dedup_by(|a, b| a.1.dist(b.1) <= hit_tol);
    if keep_spans {
        // Saved picks can count the pieces of each spline to distinguish
        // two faces with the same curves. Split only the chords with a cut.
        return cad_geom::profile::insert_crossings(poly, on, tol);
    }
    // Split the segment at each end in turn and sample the pieces; the end itself joins them,
    // so the curve ending there meets the polyline at exactly its end point.
    let mut out: Vec<Vec2> = Vec::new();
    let mut rest = *seg;
    for (s, e) in on {
        let u = rest.closest_param(seg.point_at(s));
        if !(1e-9..1.0 - 1e-9).contains(&u) {
            continue;
        }
        let (left, right) = rest.split_at(u);
        let piece = left.polyline(SAMPLE_TOL);
        if let Some((_, init)) = piece.split_last() {
            out.extend(init.iter().skip(usize::from(!out.is_empty())));
        }
        out.push(e);
        rest = right;
    }
    let piece = rest.polyline(SAMPLE_TOL);
    out.extend(piece.iter().skip(usize::from(!out.is_empty())));
    out
}

/// Nest the loops of every island into profiles: a loop inside a loop of another connected
/// component (from any island) becomes a hole of the innermost one containing it.
fn assemble(sk: &Sketch, islands: &[Arc<Island>]) -> Vec<Profile> {
    // The loops in the order one search over the whole sketch finds them, so ties in nesting and
    // ordering go the same way: whole circles in sketch order, then the traced faces in the order
    // of their first edge (edges follow the curves in sketch order).
    let mut all: Vec<((usize, usize), &IslandLoop)> =
        islands.iter().enumerate().flat_map(|(k, island)| island.loops.iter().map(move |l| ((k, l.comp), l))).collect();
    all.sort_by_key(|(_, l)| l.key);
    let loops: Vec<(&Loop2, &Vec<String>, (usize, usize), &Option<Vec<String>>)> =
        all.iter().map(|(c, l)| (&l.lp, &l.ids, *c, &l.complete)).collect();

    // Nesting: parent = smallest containing loop from another component. Sweep along x while
    // keeping active loops sorted by (area, index) so the first containing match with area > ai
    // is the exact innermost parent (ties broken by smallest index). Cached loop polylines avoid
    // re-tessellating during containment tests.
    let areas: Vec<f64> = all.iter().map(|(_, l)| l.area).collect();
    let boxes: Vec<solidcraft_geom::Aabb2> = all.iter().map(|(_, l)| l.bounds).collect();
    let probes: Vec<Vec2> = loops.iter().map(|(li, ..)| li.segs.first().map(Seg2::mid).unwrap_or_default()).collect();
    let mut parent_of: Vec<Option<usize>> = vec![None; loops.len()];
    if areas.iter().any(|a| !a.is_finite()) {
        for (i, (child, _, ci, _)) in loops.iter().enumerate() {
            let probe = probes.get(i).copied().unwrap_or_default();
            let ai = areas.get(i).copied().unwrap_or(0.0);
            let mut best: Option<(f64, usize)> = None;
            for (j, (_, _, cj, _)) in loops.iter().enumerate() {
                let aj = areas.get(j).copied().unwrap_or(0.0);
                if i == j || ci == cj || aj <= ai || !boxes.get(j).is_some_and(|b| b.contains(probe)) || best.is_some_and(|(ba, _)| aj >= ba) {
                    continue;
                }
                if all.get(j).is_some_and(|(_, l)| l.encloses(child, probe)) {
                    best = Some((aj, j));
                }
            }
            if let Some(p) = parent_of.get_mut(i) {
                *p = best.map(|(_, j)| j);
            }
        }
    } else {
        let mut box_order: Vec<usize> = (0..loops.len()).filter(|&j| boxes.get(j).is_some_and(|b| !b.is_empty())).collect();
        box_order.sort_by(|&a, &b| {
            let ax = boxes.get(a).map_or(f64::INFINITY, |box_a| box_a.min.x);
            let bx = boxes.get(b).map_or(f64::INFINITY, |box_b| box_b.min.x);
            ax.total_cmp(&bx)
        });
        let mut probe_order: Vec<usize> = (0..loops.len()).filter(|&i| probes.get(i).is_some_and(|p| p.is_finite())).collect();
        probe_order.sort_by(|&a, &b| {
            let ax = probes.get(a).map_or(f64::INFINITY, |pa| pa.x);
            let bx = probes.get(b).map_or(f64::INFINITY, |pb| pb.x);
            ax.total_cmp(&bx)
        });
        let mut active: Vec<usize> = Vec::new();
        let mut next_box = 0usize;
        for i in probe_order {
            let Some(&probe) = probes.get(i) else { continue };
            let Some(&ai) = areas.get(i) else { continue };
            let Some(&(child, _, ci, _)) = loops.get(i) else { continue };
            active.retain(|&j| boxes.get(j).is_some_and(|b| b.max.x >= probe.x));
            while let Some(&j) = box_order.get(next_box) {
                if boxes.get(j).is_some_and(|b| b.min.x <= probe.x) {
                    next_box += 1;
                    if boxes.get(j).is_some_and(|b| b.max.x >= probe.x) {
                        let aj = areas.get(j).copied().unwrap_or(0.0);
                        let pos = active.partition_point(|&k| {
                            let ak = areas.get(k).copied().unwrap_or(0.0);
                            ak.total_cmp(&aj).then_with(|| k.cmp(&j)).is_lt()
                        });
                        active.insert(pos, j);
                    }
                } else {
                    break;
                }
            }
            let start = active.partition_point(|&j| areas.get(j).copied().unwrap_or(0.0) <= ai);
            for &j in active.get(start..).unwrap_or(&[]) {
                if i == j {
                    continue;
                }
                if loops.get(j).is_none_or(|(_, _, cj, _)| ci == *cj) {
                    continue;
                }
                if boxes.get(j).is_none_or(|b| !(b.min.y..=b.max.y).contains(&probe.y)) {
                    continue;
                }
                if all.get(j).is_some_and(|(_, l)| l.encloses(child, probe)) {
                    if let Some(p) = parent_of.get_mut(i) {
                        *p = Some(j);
                    }
                    break;
                }
            }
        }
    }
    let mut kids_of: Vec<Vec<usize>> = vec![Vec::new(); loops.len()];
    for (k, p) in parent_of.iter().enumerate() {
        if let Some(p) = p
            && let Some(v) = kids_of.get_mut(*p)
        {
            v.push(k);
        }
    }
    // A loop drawn twice on top of itself is one hole of the loop around it, not two (#10521):
    // of kids with the same boundary only the first stays.
    for kids in &mut kids_of {
        if kids.len() > 1 {
            *kids = without_repeated_loops(kids, |k| loops.get(k).map(|(l, ..)| *l), |k| areas.get(k).copied().unwrap_or(0.0));
        }
    }
    let oriented_sources = |srcs: &[LoopSegSource], reverse: bool| -> Vec<LoopSegSource> {
        if reverse { srcs.iter().rev().map(LoopSegSource::reversed).collect() } else { srcs.to_vec() }
    };
    let out: Vec<Profile> = loops
        .iter()
        .enumerate()
        .map(|(i, (l, ids, _, complete_outer))| {
            let kids: Vec<usize> = kids_of.get(i).cloned().unwrap_or_default();
            let holes: Vec<Loop2> = kids.iter().filter_map(|k| loops.get(*k).map(|(h, _, _, _)| h.ccw().reversed())).collect();
            let hole_curves: Vec<Vec<String>> = kids.iter().filter_map(|k| loops.get(*k).map(|(_, ids, _, _)| (*ids).clone())).collect();
            let outer_seg_sources = all.get(i).map(|(_, il)| oriented_sources(&il.seg_sources, !l.is_ccw())).unwrap_or_default();
            let hole_seg_sources = kids
                .iter()
                .filter_map(|k| {
                    let h = loops.get(*k)?.0;
                    let il = all.get(*k)?.1;
                    Some(oriented_sources(&il.seg_sources, h.is_ccw()))
                })
                .collect();
            let region = Region2 { outer: l.ccw(), holes };
            let area = region.area();
            let centroid = region.centroid();
            let mut complete_holes = kids.iter().map(|k| loops.get(*k)?.3.clone()).collect::<Option<Vec<_>>>();
            if let Some(holes) = &mut complete_holes {
                holes.sort();
            }
            Profile {
                region,
                outer_curves: (*ids).clone(),
                outer_alternates: all.get(i).map(|(_, l)| l.alternates.clone()).unwrap_or_default(),
                outer_edges: all.get(i).map(|(_, l)| l.outer_edges.clone()).unwrap_or_default(),
                split_from: all.get(i).and_then(|(_, l)| l.split_from.clone()),
                hole_curves,
                outer_seg_sources,
                hole_seg_sources,
                area,
                centroid,
                complete_outer: (*complete_outer).clone(),
                complete_holes,
                hull: OnceLock::new(),
                outline: OnceLock::new(),
                joined_to_parent: parent_of
                    .get(i)
                    .copied()
                    .flatten()
                    .and_then(|j| all.get(j))
                    .zip(all.get(i))
                    .is_some_and(|(((a, _), parent), ((b, _), child))| a == b && parent.drawing_comp == child.drawing_comp),
                unresolved_boundary: false,
                exact_loops: std::iter::once(i)
                    .chain(kids.iter().copied())
                    .enumerate()
                    .filter_map(|(index, k)| all.get(k)?.1.poly.is_none().then_some(index))
                    .collect(),
            }
        })
        .collect();
    let index: std::collections::HashMap<&str, usize> = sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let first_curve = |p: &Profile| p.outer_curves.iter().filter_map(|id| index.get(id.as_str()).copied()).min().unwrap_or(usize::MAX);
    let mut keyed: Vec<(usize, Profile)> = out.into_iter().map(|p| (first_curve(&p), p)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.area.total_cmp(&a.1.area)));
    let out: Vec<Profile> = keyed.into_iter().map(|x| x.1).collect();
    out
}

#[cfg(test)]
thread_local! {
    /// `same_region` calls made by `without_repeated_loops` on this thread.
    static REPEATED_LOOP_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `kids` (indices, in order) with each whose loop repeats an earlier one's boundary left out.
/// Only loops of nearly equal area whose boxes meet are compared, so a long list stays cheap.
fn without_repeated_loops<'a>(kids: &[usize], loop_of: impl Fn(usize) -> Option<&'a Loop2>, area_of: impl Fn(usize) -> f64) -> Vec<usize> {
    let mut by_area: Vec<usize> = kids.to_vec();
    by_area.sort_by(|&a, &b| area_of(a).total_cmp(&area_of(b)));
    let areas: Vec<f64> = by_area.iter().map(|&k| area_of(k)).collect();
    // Each loop once, in area order: as compared (counter-clockwise), its size and its box.
    let loops: Vec<Option<(Region2, f64, Option<Aabb2>)>> = by_area
        .iter()
        .map(|&k| {
            let l = loop_of(k)?;
            let size: f64 = l.segs.iter().map(Seg2::length).sum();
            let outer = l.ccw();
            // Every point `same_region` measures on it, grown by twice its tolerance.
            let reach = cad_geom::sketch::segs_reach(&outer.segs, 2.0 * (1e-7 * (1.0 + size))).map(|(min, max)| Aabb2 { min, max });
            Some((Region2 { outer, holes: Vec::new() }, size, reach))
        })
        .collect();
    let reach_of = |n: usize| loops.get(n).and_then(|e| e.as_ref()).and_then(|e| e.2.as_ref());
    let flat = |b: &Aabb2| Aabb3 { min: Vec3::new(b.min.x, b.min.y, 0.0), max: Vec3::new(b.max.x, b.max.y, 0.0) };
    let tree = Bvh::new(&(0..loops.len()).map(|n| reach_of(n).map_or(Aabb3::EMPTY, flat)).collect::<Vec<_>>());
    // Loops without a box are compared with every other.
    let unboxed: Vec<usize> = (0..loops.len()).filter(|&n| loops.get(n).is_some_and(Option::is_some) && reach_of(n).is_none()).collect();
    let all_finite = areas.iter().all(|a| a.is_finite());
    let mut dropped = std::collections::HashSet::new();
    let mut near: Vec<usize> = Vec::new();
    for (n, &k) in by_area.iter().enumerate() {
        let Some(Some((rk, size, reach))) = loops.get(n) else { continue };
        let tol = 1e-7 * (1.0 + size);
        let ak = areas.get(n).copied().unwrap_or(0.0);
        let close = |aj: f64| (ak - aj).abs() <= tol * (1.0 + size);
        // The loops just before this one in area order that are as large within the tolerance:
        // positions `lo..n`. With finite areas the ones that are not form a prefix.
        let before = areas.get(..n).unwrap_or(&[]);
        let lo = if all_finite { before.partition_point(|&aj| !close(aj)) } else { n - before.iter().rev().take_while(|&&aj| close(aj)).count() };
        if lo == n {
            continue;
        }
        // Of those, the ones that can match: a loop within `tol` of this one has its box meet
        // this one's (each grown by twice its own tolerance), so the others are left out.
        near.clear();
        match reach {
            Some(b) => {
                let meets = |c: &Aabb3| c.min.x <= b.max.x && b.min.x <= c.max.x && c.min.y <= b.max.y && b.min.y <= c.max.y;
                tree.visit(meets, |i| {
                    let j = i as usize;
                    if (lo..n).contains(&j) && reach_of(j).is_some_and(|c| c.meets(b)) {
                        near.push(j);
                    }
                });
                near.extend(unboxed.iter().copied().filter(|j| (lo..n).contains(j)));
            }
            None => near.extend(lo..n),
        }
        // Nearest in area order first, as a scan back from this one meets them.
        near.sort_unstable();
        for &m in near.iter().rev() {
            let Some(&j) = by_area.get(m) else { continue };
            if dropped.contains(&j) {
                continue;
            }
            let Some(Some((rj, ..))) = loops.get(m) else { continue };
            #[cfg(test)]
            REPEATED_LOOP_CHECKS.with(|c| c.set(c.get() + 1));
            if same_region(rk, rj, tol) {
                // The one listed first stays.
                dropped.insert(k.max(j));
                break;
            }
        }
    }
    kids.iter().copied().filter(|k| !dropped.contains(k)).collect()
}

/// The pieces of a saved profile split at a touch (#40159). Only the complete original
/// walk, including order and repeats, identifies a split. A current walk takes precedence.
pub fn split_profile_by_curves(profiles: &[Profile], ids: &[String]) -> Option<Vec<usize>> {
    let mut pieces = Vec::new();
    let mut found = None;
    for (index, profile) in profiles.iter().enumerate() {
        if profile.outer_curves == ids {
            return None;
        }
        let Some(boundary) = &profile.split_from else { continue };
        if boundary.matches(ids) {
            if found.is_some_and(|other| !Arc::ptr_eq(other, boundary)) {
                return None;
            }
            found = Some(boundary);
            pieces.push(index);
        }
    }
    (pieces.len() == found?.pieces).then_some(pieces)
}

/// Why no single profile is bounded by a list of curves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurvePick {
    /// No profile's outer loop is made of exactly those curves.
    Missing,
    /// This many profiles are (e.g. both halves of a circle cut by a line).
    Ambiguous(usize),
}

/// The profile picked by the curves around it, by index into `profiles`. A profile matches when
/// its outer loop is made of the listed curves and no others: every listed curve, or a piece of
/// it where other curves cut it, lies on the loop, and every piece of the loop belongs to a
/// listed curve. Order and repeats don't matter. Holes don't take part (islands inside a profile
/// are its holes, as for a profile picked by a point). When several profiles match, one whose
/// loop has exactly the listed pieces (a curve listed twice for two pieces) wins; otherwise the
/// pick is ambiguous, never a guess. When no loop is made of exactly the listed curves, a piece
/// another curve lies on (a side drawn on a projected edge, #20503) may stand for that curve.
pub fn profile_by_curves(profiles: &[Profile], ids: &[String]) -> Result<usize, CurvePick> {
    use std::collections::BTreeSet;
    let want: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    if want.is_empty() {
        return Err(CurvePick::Missing);
    }
    let mut hits: Vec<usize> = profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| p.outer_curves.iter().map(String::as_str).collect::<BTreeSet<_>>() == want)
        .map(|(i, _)| i)
        .collect();
    if hits.is_empty() {
        // Every piece is a listed curve or lies on one, and every listed curve names a piece.
        let covers = |p: &Profile| {
            let mut named = BTreeSet::new();
            p.outer_curves.iter().enumerate().all(|(k, id)| {
                let on: Vec<&str> = std::iter::once(id.as_str())
                    .chain(p.outer_alternates.get(k).into_iter().flatten().map(String::as_str))
                    .filter(|c| want.contains(c))
                    .collect();
                named.extend(on.iter().copied());
                !on.is_empty()
            }) && named == want
        };
        hits = profiles.iter().enumerate().filter(|(_, p)| covers(p)).map(|(i, _)| i).collect();
    }
    match hits.as_slice() {
        [] => Err(CurvePick::Missing),
        [i] => Ok(*i),
        _ => {
            fn sorted(v: &[String]) -> Vec<&str> {
                let mut v: Vec<&str> = v.iter().map(String::as_str).collect();
                v.sort_unstable();
                v
            }
            let exact = sorted(ids);
            let same: Vec<usize> = hits.iter().copied().filter(|i| profiles.get(*i).is_some_and(|p| sorted(&p.outer_curves) == exact)).collect();
            match same.as_slice() {
                [i] => Ok(*i),
                _ => Err(CurvePick::Ambiguous(hits.len())),
            }
        }
    }
}

/// What a saved list of curves stands for where an outline is drawn twice, a hair apart, and
/// the search now takes one of the two drawings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawnTwicePick {
    /// The profile, by index, that all the curves lie along, together all the way round it.
    Profile(usize),
    /// The profiles, by index, that a side drawn twice divides the saved area into: the search did
    /// not see that it does, and took the outline round them.
    Divided(Vec<usize>),
    /// A crumb between the two drawings, which is part of the profile beside it now.
    Crumb,
}

/// What the curves `ids` of a saved pick stand for where they name curves of the second drawing;
/// `None` where they don't, or where several profiles fit.
pub fn pick_drawn_twice(profiles: &[Profile], ids: &[String]) -> Option<DrawnTwicePick> {
    let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let second = |p: &Profile| p.outer_alternates.iter().flatten().any(|c| want.contains(c.as_str()));
    let named = |p: &Profile| want.iter().all(|w| p.outer_curves.iter().chain(p.outer_alternates.iter().flatten()).any(|c| c == w));
    let around = |p: &Profile| {
        p.outer_curves
            .iter()
            .enumerate()
            .all(|(k, id)| want.contains(id.as_str()) || p.outer_alternates.get(k).into_iter().flatten().any(|c| want.contains(c.as_str())))
    };
    let beside: Vec<(usize, &Profile)> = profiles.iter().enumerate().filter(|(_, p)| second(p) && named(p)).collect();
    let mut whole = beside.iter().filter(|(_, p)| around(p));
    match (whole.next(), whole.next()) {
        (Some((i, _)), None) => Some(DrawnTwicePick::Profile(*i)),
        (None, _) if !beside.is_empty() => Some(DrawnTwicePick::Crumb),
        (None, _) => {
            let parts: Vec<(usize, &Profile)> = profiles.iter().enumerate().filter(|(_, p)| second(p) && around(p)).collect();
            let curves = |p: &Profile| p.outer_curves.iter().chain(p.outer_alternates.iter().flatten()).cloned().collect::<Vec<String>>();
            let all: HashSet<String> = parts.iter().flat_map(|(_, p)| curves(p)).collect();
            (parts.len() > 1 && want.iter().all(|w| all.contains(*w))).then(|| DrawnTwicePick::Divided(parts.iter().map(|(i, _)| *i).collect()))
        }
        _ => None,
    }
}

/// The chord error of the polylines `Region2Geom::contains` (in geom) tests a point against:
/// [`RegionOutline`] samples at the same, so it answers as the region does.
const CONTAINS_TOL: f64 = 1e-3;

/// Whether `p` lies clearly outside `b`: past every side by a margin that covers rounding, so no
/// closed polyline with its corners in the box contains `p` by the even-odd rule
/// ([`Ring::contains`]). False when unsure (an empty box, values too large for the margin); true
/// for a point that is not a number, which no polyline contains either.
fn clearly_excludes(b: &Aabb2, p: Vec2) -> bool {
    let big = b.min.x.abs().max(b.min.y.abs()).max(b.max.x.abs()).max(b.max.y.abs());
    if b.is_empty() || !(big < 1e150) {
        return false;
    }
    let m = 1e-9 * (1.0 + big);
    !(p.x >= b.min.x - m && p.x <= b.max.x + m && p.y >= b.min.y - m && p.y <= b.max.y + m)
}

/// A box holding the whole loop and every polyline of it (`Loop2Geom::polyline`), from its end
/// and control points (an arc's whole circle), without sampling: each curve kind stays inside its
/// control points. `None` when that is not sure: a conic with a negative weight leaves its
/// control triangle, or a value is not finite.
fn hull_box(l: &Loop2) -> Option<Aabb2> {
    let mut out = Aabb2::EMPTY;
    let mut put = |p: Vec2| {
        out.add(p);
        p.is_finite().then_some(())
    };
    for s in &l.segs {
        match s {
            Seg2::Line { a, b } => {
                put(*a)?;
                put(*b)?;
            }
            Seg2::Arc { center, radius, .. } => {
                let r = Vec2::new(radius.abs(), radius.abs());
                put(*center - r)?;
                put(*center + r)?;
            }
            Seg2::Cubic { p0, p1, p2, p3 } => {
                for q in [p0, p1, p2, p3] {
                    put(*q)?;
                }
            }
            Seg2::Conic { a, apex, b, w } => {
                if !(w.is_finite() && *w >= 0.0) {
                    return None;
                }
                for q in [a, apex, b] {
                    put(*q)?;
                }
            }
            Seg2::Bezier { n, p } => {
                for q in &p[..usize::from(*n).clamp(1, MAX_BEZIER_DEGREE) + 1] {
                    put(*q)?;
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A region's loops as the polylines `Region2Geom::contains` tests a point against, each with its
/// box. Hovering a sketch asks every profile under the cursor on each mouse move; sampled once,
/// the curves are not sampled again, and a loop whose box is clearly away from the point is
/// passed over by the box alone. The answers are those of `contains` on the region it was made
/// from.
#[derive(Clone, Debug, Default)]
struct RegionOutline {
    /// The outer loop, then the holes; a box only when every corner is finite.
    loops: Vec<(Ring<Vec2>, Option<Aabb2>)>,
}

impl RegionOutline {
    fn new(r: &Region2) -> Self {
        let loops = r
            .loops()
            .map(|l| {
                let ring = l.polyline(CONTAINS_TOL);
                let finite = ring.iter().all(|p| p.is_finite());
                let bounds = if finite { Some(ring.bounds()) } else { None };
                (ring, bounds)
            })
            .collect();
        RegionOutline { loops }
    }

    fn holds((ring, bounds): &(Ring<Vec2>, Option<Aabb2>), p: Vec2) -> bool {
        !bounds.is_some_and(|b| clearly_excludes(&b, p)) && ring.contains(p)
    }

    fn contains(&self, p: Vec2) -> bool {
        let mut inside = self.loops.iter().map(|lp| Self::holds(lp, p));
        inside.next().unwrap_or(false) && !inside.any(|hole| hole)
    }
}

/// The innermost profile containing a sketch point, by index into `profiles`.
pub fn profile_at_point(profiles: &[Profile], p: Vec2) -> Option<usize> {
    profiles.iter().enumerate().filter(|(_, q)| q.contains(p)).min_by(|a, b| a.1.area.total_cmp(&b.1.area)).map(|(i, _)| i)
}

/// The distinct curve ids of a loop, in loop order (a curve cut into pieces is listed once).
pub fn distinct_curves(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

fn wrap_arc_offset(angle: f64, base: f64, total_sweep: f64) -> f64 {
    let off = (angle - base).rem_euclid(TAU);
    if off > total_sweep && TAU - off <= (TAU - total_sweep) * 0.5 { 0.0 } else { off.clamp(0.0, total_sweep) }
}

fn arc_piece_params(seg: &Seg2, base: f64, total_sweep: f64, full_circle: bool) -> Option<[f64; 2]> {
    let Seg2::Arc { start: arc_start, sweep, .. } = *seg else { return None };
    if !arc_start.is_finite() || !sweep.is_finite() || !base.is_finite() || !total_sweep.is_finite() || total_sweep <= 1e-12 {
        return None;
    }
    if full_circle {
        let span = sweep.abs() / TAU;
        return Some(if sweep >= 0.0 {
            let t0 = (arc_start - base).rem_euclid(TAU) / TAU;
            [t0, t0 + span]
        } else {
            let t1 = (arc_start + sweep - base).rem_euclid(TAU) / TAU;
            [t1 + span, t1]
        });
    }
    Some(if sweep >= 0.0 {
        let off0 = wrap_arc_offset(arc_start, base, total_sweep);
        let t0 = (off0 / total_sweep).clamp(0.0, 1.0);
        let t1 = ((off0 + sweep) / total_sweep).clamp(0.0, 1.0);
        [t0, t1]
    } else {
        let off1 = wrap_arc_offset(arc_start + sweep, base, total_sweep);
        let t1 = (off1 / total_sweep).clamp(0.0, 1.0);
        let t0 = ((off1 - sweep) / total_sweep).clamp(0.0, 1.0);
        [t0, t1]
    })
}

fn seg_params(sk: &Sketch, seg: &Seg2, src: &LoopSegSource) -> Option<[f64; 2]> {
    if let Some(span) = src.span {
        return match span {
            LoopParamSpan::Range([t0, t1]) => (t0.is_finite() && t1.is_finite()).then_some([t0, t1]),
            LoopParamSpan::Exact { seg_index, seg_count, u0, u1 } => {
                if seg_count == 0 {
                    return None;
                }
                let denom = seg_count as f64;
                let t0 = ((seg_index as f64) + u0) / denom;
                let t1 = ((seg_index as f64) + u1) / denom;
                (t0.is_finite() && t1.is_finite()).then_some([t0, t1])
            }
        };
    }
    let curve = sk.curves.get(src.curve)?;
    match curve.kind {
        CurveKind::Line { a, b } => {
            let (pa, pb) = (sk.point(a)?, sk.point(b)?);
            let line = Seg2::Line { a: pa, b: pb };
            if !line.length().is_finite() || line.length() < 1e-12 {
                return Some([0.0, 0.0]);
            }
            Some([line.closest_param(seg.start()), line.closest_param(seg.end())])
        }
        CurveKind::Circle { .. } => arc_piece_params(seg, 0.0, TAU, true),
        CurveKind::Arc { .. } => match sk.shape(src.curve)? {
            Shape::Round { start, sweep, .. } => arc_piece_params(seg, start, sweep, false),
            _ => None,
        },
        _ => None,
    }
}

fn normalize_closed_params(params: [f64; 2]) -> [f64; 2] {
    let min = params[0].min(params[1]);
    let shift = -min.floor();
    if shift.is_finite() && shift != 0.0 { [params[0] + shift, params[1] + shift] } else { params }
}

fn try_merge_piece(prev: &ProfilePiece, next: &ProfilePiece, closed: bool) -> Option<ProfilePiece> {
    if prev.curve != next.curve || prev.end.dist(next.start) > ENDPOINT_JOIN_TOL {
        return None;
    }
    let dp = prev.params[1] - prev.params[0];
    let dn = next.params[1] - next.params[0];
    if dp * dn <= 0.0 {
        return None;
    }
    let gap = prev.params[1] - next.params[0];
    let shift = if closed { gap.round() } else { 0.0 };
    if (gap - shift).abs() > 1e-4 {
        return None;
    }
    let new_end = next.params[1] + shift;
    if closed && (new_end - prev.params[0]).abs() > 1.0 + 1e-4 {
        return None;
    }
    let params = if closed { normalize_closed_params([prev.params[0], new_end]) } else { [prev.params[0], new_end] };
    Some(ProfilePiece { curve: prev.curve.clone(), start: prev.start, end: next.end, params })
}

fn loop_pieces(sk: &Sketch, lp: &Loop2, srcs: &[LoopSegSource]) -> Option<Vec<ProfilePiece>> {
    if lp.segs.is_empty() {
        return Some(Vec::new());
    }
    if lp.segs.len() != srcs.len() {
        return None;
    }
    let mut raw: Vec<(ProfilePiece, bool)> = Vec::with_capacity(lp.segs.len());
    for (seg, src) in lp.segs.iter().zip(srcs) {
        let params = seg_params(sk, seg, src)?;
        let (start, end) = (seg.start(), seg.end());
        if !start.is_finite() || !end.is_finite() || !params[0].is_finite() || !params[1].is_finite() {
            return None;
        }
        let closed = src.closed;
        let params = if closed { normalize_closed_params(params) } else { params };
        raw.push((ProfilePiece { curve: src.id.clone(), start, end, params }, closed));
    }
    let len = raw.len();
    let start_at = if len > 1 {
        (0..len)
            .find(|&i| {
                let prev = &raw[(i + len - 1) % len];
                let curr = &raw[i];
                !(prev.1 == curr.1 && try_merge_piece(&prev.0, &curr.0, curr.1).is_some())
            })
            .unwrap_or(0)
    } else {
        0
    };
    let mut out: Vec<(ProfilePiece, bool)> = Vec::with_capacity(len);
    for offset in 0..len {
        let (piece, closed) = raw[(start_at + offset) % len].clone();
        if let Some((last, last_closed)) = out.last_mut()
            && *last_closed == closed
            && let Some(merged) = try_merge_piece(last, &piece, closed)
        {
            *last = merged;
        } else {
            out.push((piece, closed));
        }
    }
    Some(out.into_iter().map(|(p, _)| p).collect())
}

/// Whether `a` and `b` represent the same shared boundary segment: their endpoints meet within
/// `end_tol`, while their carriers (line or circle) stay within `carrier_tol` so parallel walls
/// of a narrow gap or sliver (> `carrier_tol` apart) are never falsely cancelled against each
/// other.
fn same_seg(a: &Seg2, b: &Seg2, end_tol: f64, carrier_tol: f64) -> bool {
    let on_line = |p: Vec2, q: Vec2, pt: Vec2| -> bool {
        let u = q - p;
        let len = u.len();
        len <= 1e-12 || (pt - p).cross(u).abs() <= carrier_tol * len
    };
    match (*a, *b) {
        (Seg2::Line { a: p, b: q }, Seg2::Line { a: r, b: s }) => {
            p.dist(r) <= end_tol
                && q.dist(s) <= end_tol
                && (end_tol <= carrier_tol || (on_line(p, q, r) && on_line(p, q, s) && on_line(r, s, p) && on_line(r, s, q)))
        }
        (Seg2::Arc { center: c1, radius: r1, .. }, Seg2::Arc { center: c2, radius: r2, .. }) => {
            c1.dist(c2) <= carrier_tol
                && (r1 - r2).abs() <= carrier_tol
                && a.start().dist(b.start()) <= end_tol
                && a.end().dist(b.end()) <= end_tol
                && a.mid().dist(b.mid()) <= end_tol
        }
        // Free-form segments (text outlines, ellipses, splines): the same curve when they run
        // through the same points.
        (Seg2::Line { .. } | Seg2::Arc { .. }, _) | (_, Seg2::Line { .. } | Seg2::Arc { .. }) => false,
        _ => [0.0, 0.25, 0.5, 0.75, 1.0].iter().all(|t| a.point_at(*t).dist(b.point_at(*t)) <= end_tol),
    }
}

/// A closed loop's segments with each run that `joins` says continue one another made one line.
fn rejoined(segs: Vec<Seg2>, joins: &impl Fn(&Seg2, &Seg2) -> bool) -> Vec<Seg2> {
    let n = segs.len();
    let join = |i: usize| segs.get((i + n - 1) % n).zip(segs.get(i)).is_some_and(|(s, t)| joins(s, t));
    // Start where a run starts; a loop that is all one run (it can't close) stays as it is.
    let Some(k) = (0..n).find(|&i| !join(i)) else { return segs };
    let mut out: Vec<Seg2> = Vec::with_capacity(n);
    for j in 0..n {
        let i = (k + j) % n;
        let Some(s) = segs.get(i).copied() else { continue };
        if j > 0
            && join(i)
            && let Some(Seg2::Line { b, .. }) = out.last_mut()
        {
            *b = s.end();
            continue;
        }
        out.push(s);
    }
    out
}

/// Total-ordered `f64` key (`f64::total_cmp`) for indexing areas in a `BTreeSet`.
#[derive(Clone, Copy)]
struct OrderedF64(f64);

impl PartialEq for OrderedF64 {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for OrderedF64 {}

impl PartialOrd for OrderedF64 {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrderedF64 {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// Spatial hash grid over 2D points for radius-`tol` neighborhood queries.
/// Uses cell step `2 * tol` so any two points within `tol` fall in adjacent cells (within ±1 in
/// each axis) without IEEE-754 floor-boundary misses. Non-finite or huge coordinates stay in
/// `fallback` and are always checked; huge query coordinates fall back to scanning all entries.
struct PointGrid {
    cell_size: f64,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
    fallback: Vec<usize>,
}

impl PointGrid {
    fn new(tol: f64, capacity: usize) -> Self {
        Self { cell_size: tol * 2.0, cells: std::collections::HashMap::with_capacity(capacity), fallback: Vec::new() }
    }

    fn cell(&self, p: Vec2) -> Option<(i64, i64)> {
        if !(p.is_finite() && self.cell_size.is_finite() && self.cell_size > 0.0) {
            return None;
        }
        let gx = (p.x / self.cell_size).floor();
        let gy = (p.y / self.cell_size).floor();
        const LIMIT: f64 = 1e15;
        if !(gx.is_finite() && gy.is_finite() && gx.abs() < LIMIT && gy.abs() < LIMIT) {
            return None;
        }
        Some((gx as i64, gy as i64))
    }

    fn insert(&mut self, p: Vec2, idx: usize) {
        match self.cell(p) {
            Some(c) => self.cells.entry(c).or_default().push(idx),
            None => self.fallback.push(idx),
        }
    }

    fn for_each_near(&self, p: Vec2, mut f: impl FnMut(usize)) {
        if !p.is_finite() {
            return;
        }
        let Some((cx, cy)) = self.cell(p) else {
            for bucket in self.cells.values() {
                for &idx in bucket {
                    f(idx);
                }
            }
            for &idx in &self.fallback {
                f(idx);
            }
            return;
        };
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = self.cells.get(&(cx + dx, cy + dy)) {
                    for &idx in bucket {
                        f(idx);
                    }
                }
            }
        }
        for &idx in &self.fallback {
            f(idx);
        }
    }

    fn any_near(&self, p: Vec2, mut pred: impl FnMut(usize) -> bool) -> bool {
        if !p.is_finite() {
            return false;
        }
        let Some((cx, cy)) = self.cell(p) else {
            return self.cells.values().any(|b| b.iter().copied().any(&mut pred)) || self.fallback.iter().copied().any(pred);
        };
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = self.cells.get(&(cx + dx, cy + dy))
                    && bucket.iter().copied().any(&mut pred)
                {
                    return true;
                }
            }
        }
        self.fallback.iter().copied().any(pred)
    }
}

/// `regions` with each region that repeats an earlier one (the same boundary within a small
/// tolerance) left out.
fn without_repeats(regions: &[Region2]) -> Vec<Region2> {
    // Beyond this many regions, keep them as they are.
    const MAX_COMPARED: usize = 5000;
    if regions.len() < 2 || regions.len() > MAX_COMPARED {
        return regions.to_vec();
    }
    let keys: Vec<(f64, Vec2, f64)> =
        regions.iter().map(|r| (r.outer.signed_area().abs(), r.outer.centroid(), r.outer.segs.iter().map(Seg2::length).sum::<f64>())).collect();
    let mut kept: Vec<usize> = Vec::new();
    let mut by_area: std::collections::BTreeSet<(OrderedF64, usize)> = std::collections::BTreeSet::new();
    let mut non_finite: Vec<usize> = Vec::new();
    for (i, r) in regions.iter().enumerate() {
        let Some(&(area, centroid, size)) = keys.get(i) else { continue };
        let tol = 1e-7 * (1.0 + size);
        let area_tol = tol * (1.0 + size);
        let matches = |k: usize| {
            keys.get(k).is_some_and(|&(a, c, _)| (a - area).abs() <= area_tol && c.dist(centroid) <= tol)
                && regions.get(k).is_some_and(|other| same_region(r, other, tol))
        };
        let pad = area_tol + 4.0 * f64::EPSILON * (area + area_tol);
        let lo = area - pad;
        let hi = area + pad;
        let repeat = if area.is_finite() && tol.is_finite() && area_tol.is_finite() && lo.is_finite() && hi.is_finite() && lo <= hi {
            by_area.range((OrderedF64(lo), 0)..=(OrderedF64(hi), usize::MAX)).any(|&(_, k)| matches(k)) || non_finite.iter().copied().any(matches)
        } else {
            kept.iter().copied().any(matches)
        };
        if !repeat {
            kept.push(i);
            if area.is_finite() {
                by_area.insert((OrderedF64(area), i));
            } else {
                non_finite.push(i);
            }
        }
    }
    kept.iter().filter_map(|&i| regions.get(i).cloned()).collect()
}

/// Whether two regions have the same boundary within `tol`: the same outer loop and the same
/// holes, whichever segment each loop starts with.
fn same_region(a: &Region2, b: &Region2, tol: f64) -> bool {
    let on = |p: Vec2, l: &Loop2| l.segs.iter().any(|s| s.point_at(s.closest_param(p)).dist(p) <= tol);
    // Each loop's corners and segment middles lie on the other loop.
    let covers = |x: &Loop2, y: &Loop2| x.segs.iter().all(|s| on(s.start(), y) && on(s.mid(), y));
    let same_loop = |x: &Loop2, y: &Loop2| {
        (x.signed_area().abs() - y.signed_area().abs()).abs() <= tol * (1.0 + x.segs.iter().map(Seg2::length).sum::<f64>())
            && covers(x, y)
            && covers(y, x)
    };
    a.holes.len() == b.holes.len() && same_loop(&a.outer, &b.outer) && a.holes.iter().all(|h| b.holes.iter().any(|g| same_loop(h, g)))
}

/// `s` starting at `p`, a point within a corner's tolerance of its start, its end kept: a line
/// from `p`, an arc from `p`'s angle about its centre, a free-form segment from `p` as its first
/// control point.
fn started_at(s: Seg2, p: Vec2) -> Seg2 {
    match s {
        Seg2::Line { b, .. } => Seg2::Line { a: p, b },
        Seg2::Arc { center, radius, start, sweep } => {
            let turn = ((p - center).angle() - start + std::f64::consts::PI).rem_euclid(TAU) - std::f64::consts::PI;
            Seg2::Arc { center, radius, start: start + turn, sweep: sweep - turn }
        }
        Seg2::Cubic { p1, p2, p3, .. } => Seg2::Cubic { p0: p, p1, p2, p3 },
        Seg2::Conic { apex, b, w, .. } => Seg2::Conic { a: p, apex, b, w },
        Seg2::Bezier { n, p: mut ctrl } => {
            if let Some(c) = ctrl.first_mut() {
                *c = p;
            }
            Seg2::Bezier { n, p: ctrl }
        }
    }
}

/// Cancel exact opposite segment pairs in place, returning whether any pair was cancelled.
/// Pass 1 matches exact opposite segments within `MERGE_TOL` first (including zero-width slits
/// within a single loop, e.g. a ring cut by a radial seam, while leaving slivers wider than
/// `MERGE_TOL` intact); Pass 2 catches tangent-touch splits between distinct loops up to `tol`
/// on the same carrier (#12612).
fn cancel_opposite_pairs(segs: &[Seg2], loop_ids: &[usize], alive: &mut [bool], tol: f64) -> bool {
    let mut shared = false;
    for (end_tol, distinct_loops_only) in [(MERGE_TOL, false), (tol, true)] {
        let mut end_grid = PointGrid::new(end_tol, segs.len());
        for (j, seg) in segs.iter().enumerate() {
            if alive.get(j).copied().unwrap_or(false) {
                end_grid.insert(seg.end(), j);
            }
        }
        for (i, a) in segs.iter().enumerate() {
            if !alive.get(i).copied().unwrap_or(false) {
                continue;
            }
            let mut best_j: Option<usize> = None;
            end_grid.for_each_near(a.start(), |j| {
                if j <= i || best_j.is_some_and(|best| j >= best) {
                    return;
                }
                if alive.get(j).copied().unwrap_or(false)
                    && (!distinct_loops_only || loop_ids.get(i) != loop_ids.get(j))
                    && let Some(b) = segs.get(j)
                    && same_seg(a, &b.reversed(), end_tol, MERGE_TOL)
                {
                    best_j = Some(j);
                }
            });
            if let Some(j) = best_j {
                if let Some(ai) = alive.get_mut(i) {
                    *ai = false;
                }
                if let Some(aj) = alive.get_mut(j) {
                    *aj = false;
                }
                shared = true;
            }
        }
    }
    shared
}

/// Whether two free-form overlap sub-segments stay within `carrier_tol` across their interior.
/// Identical-control-point cubics pass directly via the Bézier convex-hull bound; general pairs
/// (including higher-degree Béziers or reparametrised conics) are checked along both chord-bounded
/// polylines so a gap between fixed sample parameters cannot slip through.
fn freeform_on_carrier(sub_a: Seg2, sub_b: Seg2, end_tol: f64, carrier_tol: f64) -> bool {
    if let (Seg2::Cubic { p0: a0, p1: a1, p2: a2, p3: a3 }, Seg2::Cubic { p0: b0, p1: b1, p2: b2, p3: b3 }) = (sub_a, sub_b)
        && a0.dist(b0) <= carrier_tol
        && a1.dist(b1) <= carrier_tol
        && a2.dist(b2) <= carrier_tol
        && a3.dist(b3) <= carrier_tol
    {
        return true;
    }
    let covers = |src: Seg2, dst: Seg2| -> bool {
        let mut pts = src.polyline(carrier_tol * 0.25);
        if pts.len() < 17 {
            pts = (0..=16).map(|i| src.point_at(f64::from(i) / 16.0)).collect();
        }
        let (s0, s1) = (src.start(), src.end());
        pts.into_iter().all(|p| {
            let d = dst.point_at(dst.closest_param(p)).dist(p);
            if p.dist(s0) <= end_tol || p.dist(s1) <= end_tol { d <= end_tol } else { d <= carrier_tol }
        })
    };
    covers(sub_a, sub_b) && covers(sub_b, sub_a)
}

/// Interior split parameters on `a` and `b` where `a` and `b.reversed()` partially overlap along
/// the same carrier (#25609: e.g. one region spans an unbroken spline segment while an adjacent
/// region stops at a crossing inside that segment).
fn partial_overlap(a: Seg2, b: Seg2, end_tol: f64, carrier_tol: f64) -> Option<(Vec<f64>, Vec<f64>)> {
    let same_family = matches!(
        (a, b),
        (Seg2::Line { .. }, Seg2::Line { .. })
            | (Seg2::Arc { .. }, Seg2::Arc { .. })
            | (Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. }, Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. })
    );
    if !same_family {
        return None;
    }
    let br = b.reversed();
    let ta0 = a.closest_param(br.start());
    let tb0 = br.closest_param(a.start());
    let (a_lo, b_lo, split_a_lo, split_b_lo) = if br.start().dist(a.start()) <= end_tol {
        (0.0, 0.0, false, false)
    } else if ta0 > 1e-9 && ta0 < 1.0 - 1e-9 && a.point_at(ta0).dist(br.start()) <= end_tol {
        (ta0, 0.0, true, false)
    } else if tb0 > 1e-9 && tb0 < 1.0 - 1e-9 && br.point_at(tb0).dist(a.start()) <= end_tol {
        (0.0, tb0, false, true)
    } else {
        return None;
    };
    let ta1 = a.closest_param(br.end());
    let tb1 = br.closest_param(a.end());
    let (a_hi, b_hi, split_a_hi, split_b_hi) = if br.end().dist(a.end()) <= end_tol {
        (1.0, 1.0, false, false)
    } else if ta1 > 1e-9 && ta1 < 1.0 - 1e-9 && a.point_at(ta1).dist(br.end()) <= end_tol {
        (ta1, 1.0, true, false)
    } else if tb1 > 1e-9 && tb1 < 1.0 - 1e-9 && br.point_at(tb1).dist(a.end()) <= end_tol {
        (1.0, tb1, false, true)
    } else {
        return None;
    };
    if !(split_a_lo || split_a_hi || split_b_lo || split_b_hi) || a_hi <= a_lo + 1e-9 || b_hi <= b_lo + 1e-9 {
        return None;
    }
    let sub_a = exact_part(a, a_lo, a_hi);
    let sub_b = exact_part(br, b_lo, b_hi);
    if sub_a.length() <= end_tol || sub_b.length() <= end_tol {
        return None;
    }
    if !same_seg(&sub_a, &sub_b, end_tol, carrier_tol) {
        return None;
    }
    // For free-form curves, verify the full interior stays within `carrier_tol` so parallel walls
    // or a gap between fixed sample parameters (> MERGE_TOL apart) never falsely split and cancel.
    if !matches!(a, Seg2::Line { .. } | Seg2::Arc { .. }) && !freeform_on_carrier(sub_a, sub_b, end_tol, carrier_tol) {
        return None;
    }
    let mut sa = Vec::new();
    if split_a_lo {
        sa.push(a_lo);
    }
    if split_a_hi {
        sa.push(a_hi);
    }
    let mut sb = Vec::new();
    if split_b_lo {
        let t = b.closest_param(a.start());
        if t > 1e-9 && t < 1.0 - 1e-9 {
            sb.push(t);
        }
    }
    if split_b_hi {
        let t = b.closest_param(a.end());
        if t > 1e-9 && t < 1.0 - 1e-9 {
            sb.push(t);
        }
    }
    (!sa.is_empty() || !sb.is_empty()).then_some((sa, sb))
}

/// Split alive segments from distinct loops wherever one partially overlaps the reverse of
/// another along the same curve, so a follow-up [`cancel_opposite_pairs`] cancels the shared
/// stretch and leaves the non-overlapping remainder intact (#25609).
fn split_partial_overlaps(segs: &mut Vec<Seg2>, loop_ids: &mut Vec<usize>, alive: &mut Vec<bool>, tol: f64) -> bool {
    let mut first_loop: Option<usize> = None;
    let mut multi_loop = false;
    for (&is_alive, &lid) in alive.iter().zip(loop_ids.iter()) {
        if !is_alive {
            continue;
        }
        match first_loop {
            None => first_loop = Some(lid),
            Some(first) if first != lid => {
                multi_loop = true;
                break;
            }
            Some(_) => {}
        }
    }
    if !multi_loop {
        return false;
    }
    // Every partially overlapping pair has at least one endpoint of one segment inside the
    // bounding box of the other. Sweep sorted endpoints by x to avoid O(S^2) scans.
    let mut endpoints: Vec<(f64, f64, usize, usize)> = Vec::new();
    for (i, (&seg, (&lid, &is_alive))) in segs.iter().zip(loop_ids.iter().zip(alive.iter())).enumerate() {
        if !is_alive {
            continue;
        }
        for p in [seg.start(), seg.end()] {
            if p.x.is_finite() && p.y.is_finite() {
                endpoints.push((p.x, p.y, i, lid));
            }
        }
    }
    endpoints.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut checked: std::collections::BTreeSet<(usize, usize)> = std::collections::BTreeSet::new();
    let mut splits: std::collections::BTreeMap<usize, Vec<f64>> = std::collections::BTreeMap::new();
    for (i, (&a, (&lid, &is_alive))) in segs.iter().zip(loop_ids.iter().zip(alive.iter())).enumerate() {
        if !is_alive {
            continue;
        }
        let bbox = a.bounds().inflated(tol);
        if !bbox.min.x.is_finite() || !bbox.max.x.is_finite() {
            continue;
        }
        let start = endpoints.partition_point(|e| e.0 < bbox.min.x);
        for &(ex, ey, j, other_lid) in endpoints.get(start..).unwrap_or(&[]) {
            if ex > bbox.max.x {
                break;
            }
            if ey < bbox.min.y || ey > bbox.max.y || other_lid == lid {
                continue;
            }
            let pair = if i < j { (i, j) } else { (j, i) };
            if !checked.insert(pair) {
                continue;
            }
            let Some(&b) = segs.get(j) else { continue };
            if let Some((sa, sb)) = partial_overlap(a, b, tol, MERGE_TOL) {
                if !sa.is_empty() {
                    splits.entry(i).or_default().extend(sa);
                }
                if !sb.is_empty() {
                    splits.entry(j).or_default().extend(sb);
                }
            }
        }
    }
    if splits.is_empty() {
        return false;
    }

    let mut did_split = false;
    let mut projected = segs.len();
    let mut new_segs: Vec<Seg2> = Vec::with_capacity(segs.len() + splits.len());
    let mut new_loops: Vec<usize> = Vec::with_capacity(loop_ids.len() + splits.len());
    let mut new_alive: Vec<bool> = Vec::with_capacity(alive.len() + splits.len());
    for (i, (&seg, (&lid, &is_alive))) in segs.iter().zip(loop_ids.iter().zip(alive.iter())).enumerate() {
        if !is_alive {
            new_segs.push(seg);
            new_loops.push(lid);
            new_alive.push(false);
            continue;
        }
        let Some(mut ts) = splits.remove(&i) else {
            new_segs.push(seg);
            new_loops.push(lid);
            new_alive.push(true);
            continue;
        };
        ts.sort_by(f64::total_cmp);
        let mut cuts: Vec<f64> = Vec::with_capacity(ts.len() + 2);
        cuts.push(0.0);
        for t in ts {
            let prev = cuts.last().copied().unwrap_or(0.0);
            if t > prev + 1e-9 && t < 1.0 - 1e-9 && seg.point_at(t).dist(seg.point_at(prev)) > MERGE_TOL {
                cuts.push(t);
            }
        }
        if cuts.last().copied().unwrap_or(0.0) < 1.0 - 1e-9 && seg.point_at(1.0).dist(seg.point_at(cuts.last().copied().unwrap_or(0.0))) > MERGE_TOL {
            cuts.push(1.0);
        } else if let Some(last) = cuts.last_mut() {
            *last = 1.0;
        }
        if cuts.len() <= 2 {
            new_segs.push(seg);
            new_loops.push(lid);
            new_alive.push(true);
            continue;
        }
        if projected + cuts.len() - 2 > MAX_EDGES {
            return false;
        }
        projected += cuts.len() - 2;
        did_split = true;
        for w in cuts.windows(2) {
            if let [t0, t1] = *w {
                new_segs.push(exact_part(seg, t0, t1));
                new_loops.push(lid);
                new_alive.push(true);
            }
        }
    }
    if did_split {
        *segs = new_segs;
        *loop_ids = new_loops;
        *alive = new_alive;
    }
    did_split
}

/// Union of regions that touch along shared boundary segments (one extrude of several adjacent
/// profiles makes one body). Disjoint regions stay separate.
pub fn merge_regions(regions: &[Region2]) -> Vec<Region2> {
    // A region drawn again on top of another is one region (#5543): a circle drawn twice at one
    // place is two profiles, and extruded as two coincident tools a cut through a grid of holes
    // with four such circles retried with the tool nudged and took fifty times as long.
    let distinct = without_repeats(regions);
    let regions = distinct.as_slice();
    // Curve ends this close are one corner of a profile, so two regions' copies of a boundary
    // whose corners are that close are one shared boundary: a tangent touch splits into two
    // corners a few hundredths of a micron apart, each region taking its own (#12612).
    let tol = ENDPOINT_JOIN_TOL;
    // Every boundary segment oriented with the region on its left, tagged with its source loop so
    // opposite sides of a single narrow loop (e.g. a sliver <= ENDPOINT_JOIN_TOL wide) never
    // cancel against each other.
    let mut segs: Vec<Seg2> = Vec::new();
    let mut loop_ids: Vec<usize> = Vec::new();
    let mut next_loop_id = 0usize;
    for r in regions {
        let outer = r.outer.ccw().segs;
        loop_ids.extend(std::iter::repeat_n(next_loop_id, outer.len()));
        segs.extend(outer);
        next_loop_id += 1;
        for h in &r.holes {
            let hole = h.ccw().reversed().segs;
            loop_ids.extend(std::iter::repeat_n(next_loop_id, hole.len()));
            segs.extend(hole);
            next_loop_id += 1;
        }
    }
    if segs.len() > MAX_EDGES {
        return regions.to_vec();
    }
    // Drop pairs that run against each other (shared boundaries and exact slits), splitting any
    // partially overlapping opposite segments between distinct loops first when needed (#25609).
    let mut alive = vec![true; segs.len()];
    let mut shared = cancel_opposite_pairs(&segs, &loop_ids, &mut alive, tol);
    if split_partial_overlaps(&mut segs, &mut loop_ids, &mut alive, tol) {
        shared |= cancel_opposite_pairs(&segs, &loop_ids, &mut alive, tol);
    }
    if !shared {
        return regions.to_vec();
    }
    // Where the shared boundaries ended, the outline is left split in two: the lines on either
    // side are one edge again (else they make split faces and vertices that booleans trip on).
    let ends: Vec<Vec2> = segs.iter().zip(&alive).filter(|(_, a)| !**a).flat_map(|(s, _)| [s.start(), s.end()]).collect();
    let mut ends_grid = PointGrid::new(tol, ends.len());
    for (idx, &e) in ends.iter().enumerate() {
        ends_grid.insert(e, idx);
    }
    let rejoin = |s: &Seg2, t: &Seg2| match (*s, *t) {
        (Seg2::Line { a, b }, Seg2::Line { a: b2, b: c }) => {
            b.dist(b2) <= MERGE_TOL
                && ends_grid.any_near(b, |idx| ends.get(idx).is_some_and(|e| e.dist(b) <= tol))
                && (b - a).normalized().zip((c - b).normalized()).is_some_and(|(u, v)| u.dot(v) > 1.0 - 1e-12)
        }
        _ => false,
    };
    let rest: Vec<Seg2> = segs.iter().zip(&alive).filter(|(_, a)| **a).map(|(s, _)| *s).collect();
    let mut start_grid = PointGrid::new(tol, rest.len());
    for (k, s) in rest.iter().enumerate() {
        start_grid.insert(s.start(), k);
    }
    // Chain into loops, preferring exact-corner continuations before bridging up to `tol` and
    // taking the sharpest left turn where several continue at the same corner.
    let mut used = vec![false; rest.len()];
    let mut nearby: Vec<(usize, f64)> = Vec::new();
    let mut loops: Vec<Loop2> = Vec::new();
    let mut open = false;
    for start in 0..rest.len() {
        if used.get(start).copied().unwrap_or(true) {
            continue;
        }
        let mut lp: Vec<Seg2> = Vec::new();
        let mut cur = start;
        // Where the segment taken last ends: the next starts there, so each corner closes
        // exactly where two regions' corners were apart.
        let mut corner: Option<Vec2> = None;
        for _ in 0..=rest.len() {
            if let Some(u) = used.get_mut(cur) {
                *u = true;
            }
            let Some(seg) = rest.get(cur).copied() else { break };
            let seg = corner.map_or(seg, |p| started_at(seg, p));
            lp.push(seg);
            let end = seg.end();
            let close_dist = rest.get(start).map_or(f64::INFINITY, |first| end.dist(first.start()));
            nearby.clear();
            let mut best_next_dist = f64::INFINITY;
            start_grid.for_each_near(end, |k| {
                if !used.get(k).copied().unwrap_or(true)
                    && let Some(s) = rest.get(k)
                {
                    let dist = s.start().dist(end);
                    if dist <= tol {
                        best_next_dist = best_next_dist.min(dist);
                        nearby.push((k, dist));
                    }
                }
            });
            if close_dist <= tol && lp.len() > 1 && (close_dist <= MERGE_TOL || close_dist <= best_next_dist + MERGE_TOL) {
                if let Some(first) = lp.first_mut() {
                    *first = started_at(*first, end);
                }
                break;
            }
            corner = Some(end);
            // The turn the profiles take ([`first_turn`]): where a piece leaves tangent to the
            // way back (a side touching a circle, tangency-labs/solidcore#3448), its bend decides, not
            // the round-off of the tangents, which went round two regions touching there as one.
            let next_tol = (best_next_dist + MERGE_TOL).min(tol);
            nearby.retain(|&(_, dist)| dist <= next_tol);
            nearby.sort_by_key(|&(k, _)| k);
            let leaving = nearby.iter().filter_map(|&(k, _)| rest.get(k).map(|s| (*s, k)));
            match first_turn((-seg.end_tangent()).angle(), curvature(&seg.reversed()), chord(&seg), leaving) {
                Some(k) => cur = k,
                None => break,
            }
        }
        // A loop that encloses nothing (pieces running back over themselves, or a lone straight
        // line shorter than `tol`) is no boundary.
        let is_single_line = lp.len() == 1 && matches!(lp.first(), Some(Seg2::Line { .. }));
        if !lp.is_empty() && !is_single_line && lp.first().zip(lp.last()).is_some_and(|(f, l)| l.end().dist(f.start()) <= tol) {
            let lp = Loop2 { segs: rejoined(lp, &rejoin) };
            if area_about_start(&lp.segs).abs() > 1e-9 {
                loops.push(lp);
            }
        } else {
            open = true;
        }
    }
    let mut out: Vec<Region2> = Vec::new();
    let mut outer_areas: Vec<f64> = Vec::new();
    let mut holes: Vec<&Loop2> = Vec::new();
    for l in &loops {
        let area = l.signed_area();
        if area > 0.0 {
            out.push(Region2 { outer: l.clone(), holes: Vec::new() });
            outer_areas.push(area);
        } else if area < 0.0 {
            holes.push(l);
        }
    }
    if !holes.is_empty() {
        let outer_polys: Vec<(Ring<Vec2>, Aabb2)> = out
            .iter()
            .map(|r| {
                let poly = r.outer.polyline(CONTAINS_TOL);
                let bounds = poly.bounds();
                (poly, bounds)
            })
            .collect();
        for h in holes {
            let probe = h.segs.first().map(Seg2::mid).unwrap_or_default();
            // Innermost containing outer loop.
            let mut best: Option<(f64, usize)> = None;
            for (idx, ((poly, bounds), &area)) in outer_polys.iter().zip(&outer_areas).enumerate() {
                if !bounds.contains(probe) || best.is_some_and(|(ba, _)| !area.total_cmp(&ba).is_lt()) {
                    continue;
                }
                if poly.contains(probe) {
                    best = Some((area, idx));
                }
            }
            if let Some((_, idx)) = best
                && let Some(r) = out.get_mut(idx)
            {
                r.holes.push(h.clone());
            }
        }
    }
    // A boundary that did not close leaves its region out. The regions as they were say so where a
    // body is made of them; one piece fewer would not. A crumb may go.
    let width = |r: &Region2| 2.0 * r.area() / r.loops().flat_map(|l| &l.segs).map(Seg2::length).sum::<f64>().max(1e-12);
    let lost = |r: &Region2| {
        let inside = r.interior_point();
        width(r) > APART && !out.iter().any(|o| o.contains(inside))
    };
    if out.is_empty() || (open && regions.iter().any(lost)) { regions.to_vec() } else { out }
}

/// How thin a region is a hairline sliver to [`with_slivers_between`] and
/// [`without_slivers_beside`]: 5 µm (sketch units are mm), far below what a part can hold as a
/// wall, far above the gaps profiles close by themselves.
const HAIRLINE_WIDTH: f64 = 0.005;

/// `picked` with each region of `all` that is a hairline sliver lying along them added: one
/// thinner than [`HAIRLINE_WIDTH`] (twice its area over its boundary's length) that runs along the
/// picked regions for at least 40 % of its boundary. A circle and an arc drawn almost on it cut
/// the profiles beside them into halves with slivers a micron wide between; picked without the
/// slivers, an extrude leaves walls that thin, which the kernel cannot build (#11924). Regions
/// already picked are not added again.
pub fn with_slivers_between(all: &[Region2], picked: &[Region2]) -> Vec<Region2> {
    let same = |a: &Region2, b: &Region2| {
        let size = 1.0 + a.area().abs();
        (a.area() - b.area()).abs() <= 1e-9 * size && a.centroid().dist(b.centroid()) <= 1e-9 * size
    };
    let base = boundary_length(&merge_regions(picked));
    let mut out = picked.to_vec();
    for r in all {
        if !is_hairline(r) || picked.iter().any(|q| same(q, r)) {
            continue;
        }
        let mut with = picked.to_vec();
        with.push(r.clone());
        // Merged in, the boundary loses twice what the sliver shares with the picked regions and
        // gains the rest of its own: shared >= 40 % of its own is a loss of at least -20 %.
        if base - boundary_length(&merge_regions(&with)) >= -0.2 * boundary_length(std::slice::from_ref(r)) {
            out.push(r.clone());
        }
    }
    out
}

/// How many hairline slivers [`without_slivers_beside`] looks at; with more, none is left out.
const MAX_SLIVERS: usize = 1000;

/// `picked` without its hairline slivers (thinner than [`HAIRLINE_WIDTH`]) that lie along the
/// outside of the others or touch them at points. An outline drawn twice a few thousandths of a
/// millimetre apart is one large region with such slivers around it. Merged with them its
/// outline goes from one drawing over to the other and back through slits microns wide, and a
/// cut with walls like that is refused (#40959).
///
/// Slivers that share a stretch of boundary count as one, however they are ordered in `picked`.
/// One that others lie on both sides of, along any stretch, stays: left out, it would be a gap
/// that thin. So does one that touches none of the others, nor a sliver left out that does. All
/// of `picked` when it is slivers alone.
pub fn without_slivers_beside(picked: &[Region2]) -> Vec<Region2> {
    let (slivers, wide): (Vec<usize>, Vec<usize>) = (0..picked.len()).partition(|&i| picked.get(i).is_some_and(is_hairline));
    if slivers.is_empty() || wide.is_empty() || slivers.len() > MAX_SLIVERS {
        return picked.to_vec();
    }
    let wide: Vec<Vec<Seg2>> = wide.iter().filter_map(|&i| picked.get(i)).map(material_on_the_left).collect();
    let groups = slivers_side_by_side(picked, &slivers);
    let mut left_out = vec![false; picked.len()];
    // the groups between two others are kept, whatever they touch
    let mut waiting: Vec<(&Vec<usize>, Vec<Seg2>)> = Vec::new();
    for group in &groups {
        let own: Vec<Region2> = group.iter().filter_map(|&i| picked.get(i)).cloned().collect();
        let own: Vec<Seg2> = merge_regions(&own).iter().flat_map(material_on_the_left).collect();
        if shared_stretches(&own, &wide).is_some_and(|shared| !lies_between(&shared)) {
            waiting.push((group, own));
        }
    }
    // from the wide regions outwards, one touching group after the other
    let mut reached = wide;
    while !reached.is_empty() {
        let (touching, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(_, own)| reached.iter().any(|other| boundaries_touch(own, other)));
        waiting = rest;
        for &i in touching.iter().flat_map(|(group, _)| group.iter()) {
            if let Some(out) = left_out.get_mut(i) {
                *out = true;
            }
        }
        reached = touching.into_iter().map(|(_, own)| own).collect();
    }
    picked.iter().zip(left_out).filter(|(_, out)| !*out).map(|(r, _)| r.clone()).collect()
}

/// `slivers` (indices into `picked`) in groups that share stretches of boundary, not only points.
fn slivers_side_by_side(picked: &[Region2], slivers: &[usize]) -> Vec<Vec<usize>> {
    let sides: Vec<(usize, Vec<Seg2>, Aabb2)> =
        slivers.iter().filter_map(|&i| picked.get(i).map(|r| (i, material_on_the_left(r), r.bounds().inflated(ENDPOINT_JOIN_TOL)))).collect();
    let mut waiting: Vec<&(usize, Vec<Seg2>, Aabb2)> = sides.iter().collect();
    let mut groups = Vec::new();
    while let Some(first) = waiting.pop() {
        let mut group = vec![first.0];
        let mut open = vec![first];
        while let Some((_, own, bounds)) = open.pop() {
            let (beside, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(_, other, b)| {
                b.overlaps(bounds) && shared_stretches(own, std::slice::from_ref(other)).is_some_and(|shared| !shared.is_empty())
            });
            waiting = rest;
            group.extend(beside.iter().map(|(i, _, _)| *i));
            open.extend(beside);
        }
        groups.push(group);
    }
    groups
}

/// The boundary of `r`, every loop run with the material on its left.
fn material_on_the_left(r: &Region2) -> Vec<Seg2> {
    r.outer.ccw().segs.into_iter().chain(r.holes.iter().flat_map(|h| h.ccw().reversed().segs)).collect()
}

/// The stretches of the boundary `own` that one of `others` has too, run the other way, as
/// [`merge_regions`] finds them; `None` with more curves than it takes.
fn shared_stretches(own: &[Seg2], others: &[Vec<Seg2>]) -> Option<Vec<Seg2>> {
    let bounds = own.iter().fold(Aabb2::EMPTY, |b, s| b.union(&s.bounds())).inflated(ENDPOINT_JOIN_TOL);
    let mut segs = own.to_vec();
    let mut of = vec![0; own.len()];
    for (k, other) in others.iter().enumerate() {
        for s in other.iter().filter(|s| s.bounds().overlaps(&bounds)) {
            segs.push(*s);
            of.push(k + 1);
        }
    }
    if segs.len() > MAX_EDGES {
        return None;
    }
    let mut alive = vec![true; segs.len()];
    cancel_opposite_pairs(&segs, &of, &mut alive, ENDPOINT_JOIN_TOL);
    if split_partial_overlaps(&mut segs, &mut of, &mut alive, ENDPOINT_JOIN_TOL) {
        cancel_opposite_pairs(&segs, &of, &mut alive, ENDPOINT_JOIN_TOL);
    }
    Some(segs.iter().zip(of.iter().zip(&alive)).filter(|(_, (of, alive))| **of == 0 && !**alive).map(|(s, _)| *s).collect())
}

/// Whether two of the stretches `shared` of a hairline sliver's boundary lie across it from each
/// other, over more than its width: other regions then lie on both its sides there. As one
/// thinner than [`HAIRLINE_WIDTH`] on the whole may be twice as wide at one end, that is how far
/// apart they may be.
fn lies_between(shared: &[Seg2]) -> bool {
    const WIDEST: f64 = 2.0 * HAIRLINE_WIDTH;
    shared.iter().enumerate().any(|(i, a)| {
        let near = a.bounds().inflated(WIDEST);
        shared.iter().skip(i + 1).filter(|b| b.bounds().overlaps(&near)).any(|b| {
            // where `b` ends beside `a`, or `a` beside `b`
            let ends = [a.closest_param(b.start()), a.closest_param(b.end())];
            let (from, to) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
            let (from, to) = (a.point_at(from), a.point_at(to));
            let over = |p: Vec2| b.point_at(b.closest_param(p)).dist(p) <= WIDEST;
            from.dist(to) > WIDEST && over(from) && over(to)
        })
    })
}

/// Whether the boundaries `a` and `b` meet, at a point or along a stretch: an end of a curve of
/// one lies on the other, as profiles end where their curves touch, as near as the profile search
/// samples curves ([`SAMPLE_TOL`]).
fn boundaries_touch(a: &[Seg2], b: &[Seg2]) -> bool {
    let on = |s: &Seg2, p: Vec2| s.point_at(s.closest_param(p)).dist(p) <= SAMPLE_TOL;
    let bounds = a.iter().fold(Aabb2::EMPTY, |u, s| u.union(&s.bounds())).inflated(SAMPLE_TOL);
    b.iter().filter(|t| t.bounds().overlaps(&bounds)).any(|t| {
        let near = t.bounds().inflated(SAMPLE_TOL);
        a.iter().filter(|s| s.bounds().overlaps(&near)).any(|s| on(s, t.start()) || on(s, t.end()) || on(t, s.start()) || on(t, s.end()))
    })
}

/// The length of all loops of `regions`, holes too.
fn boundary_length(regions: &[Region2]) -> f64 {
    regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).map(Seg2::length).sum()
}

/// Whether `r` is thinner than [`HAIRLINE_WIDTH`]: twice its area over its boundary's length.
fn is_hairline(r: &Region2) -> bool {
    let own = boundary_length(std::slice::from_ref(r));
    own > 0.0 && 2.0 * r.area() / own < HAIRLINE_WIDTH
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod whole_boundary_tests {
    use super::*;

    #[test]
    fn whole_boundary_coverage_requires_every_piece_once_in_one_direction() {
        let mut sk = Sketch::new();
        sk.add_circle(Vec2::ZERO, 5.0, None, Some("c1")).unwrap();
        let expected = std::collections::HashMap::from([(0, vec![2, 3])]);
        let full = vec![
            Some(((0, 0, 0, 2), true)),
            Some(((0, 0, 1, 2), true)),
            Some(((0, 1, 0, 3), true)),
            Some(((0, 1, 1, 3), true)),
            Some(((0, 1, 2, 3), true)),
        ];
        assert_eq!(complete_loop(&full, &expected, &sk), Some(vec!["c1".into()]));
        assert!(complete_loop(&full[..4], &expected, &sk).is_none());
        let mut duplicate = full.clone();
        duplicate[4] = duplicate[3];
        assert!(complete_loop(&duplicate, &expected, &sk).is_none());
        let mut cut = full.clone();
        cut[2] = None;
        assert!(complete_loop(&cut, &expected, &sk).is_none());
        let mut permuted = full.clone();
        permuted.swap(2, 3);
        assert!(complete_loop(&permuted, &expected, &sk).is_none());
        assert!(complete_loop(&full, &std::collections::HashMap::new(), &sk).is_none());
        // A skipped tiny graph span still belongs to the original curve and cannot be ignored.
        let omitted = std::collections::HashMap::from([(0, vec![2, 4])]);
        assert!(complete_loop(&full, &omitted, &sk).is_none());
        let mut reverse = full;
        reverse[2] = Some(((0, 1, 0, 3), false));
        assert!(complete_loop(&reverse, &expected, &sk).is_none());
    }

    #[test]
    fn whole_boundary_refuses_globally_truncated_graph_context() {
        let mut sk = Sketch::new();
        sk.add_circle(Vec2::ZERO, 10.0, None, Some("outline")).unwrap();
        sk.add_circle(Vec2::ZERO, 5.0, None, Some("hole")).unwrap();
        sk.add_line(Vec2::new(-12.0, 0.0), Vec2::new(12.0, 0.0), None, None, Some("later-crossing")).unwrap();
        // Exercise the production truncation branch with a small deterministic budget;
        // the old display still has outlines, but the omitted crossing forbids persistence.
        let displayed = find_profiles_bounded(&sk, 1);
        assert_eq!(displayed.len(), 2);
        assert!(displayed.iter().all(|p| p.whole_curve_boundaries().is_none()));
    }

    #[test]
    fn whole_boundary_records_holes_but_refuses_intersection_fragments() {
        let mut sk = Sketch::new();
        sk.add_circle(Vec2::ZERO, 10.0, None, Some("outer")).unwrap();
        sk.add_circle(Vec2::ZERO, 5.0, None, Some("hole")).unwrap();
        let profiles = find_profiles(&sk);
        let annulus = profiles.iter().find(|p| !p.region.holes.is_empty()).unwrap();
        assert_eq!(annulus.whole_curve_boundaries(), Some((vec!["outer".into()], vec![vec!["hole".into()]])));
        // A line through the ring creates bounded fragments of both original circles.
        sk.add_line(Vec2::new(-12.0, 0.0), Vec2::new(12.0, 0.0), None, None, Some("cut")).unwrap();
        let profiles = find_profiles(&sk);
        assert!(!profiles.is_empty());
        assert!(profiles.iter().all(|p| p.whole_curve_boundaries().is_none()));
        // Serialized profiles cannot forge this runtime certificate.
        let copy: Profile = serde_json::from_str(&serde_json::to_string(annulus).unwrap()).unwrap();
        assert!(copy.whole_curve_boundaries().is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcraft_geom::Aabb2;

    /// The end joins' hasher is fixed (the same key hashes the same in every process), keys
    /// differing in order differ, and neighbouring cells and indices spread over the low bits a
    /// table takes its bucket from.
    #[test]
    fn the_end_joins_hasher_is_fixed_and_spread() {
        use std::hash::BuildHasher;
        let hash = |key: &(i64, i64)| std::hash::BuildHasherDefault::<IndexHasher>::default().hash_one(key);
        assert_eq!(hash(&(3, 4)), hash(&(3, 4)));
        assert_ne!(hash(&(3, 4)), hash(&(4, 3)));
        let low: std::collections::BTreeSet<u64> = (0..64).map(|i| hash(&(i, -1)) & 0x3f).collect();
        assert!(low.len() > 32, "{} of 64 low-bit patterns", low.len());
        let index = |i: usize| std::hash::BuildHasherDefault::<IndexHasher>::default().hash_one(i) & 0x3f;
        assert!((0..64).map(index).collect::<std::collections::BTreeSet<_>>().len() > 32);
    }

    /// An infinite or huge box spans more cells than an `i64` holds; it is checked against all
    /// shapes instead of wrapping the count and filling memory (solidcraft#5020).
    /// The island cache bounds itself by each loop's weight: the curves a loop keeps as
    /// alternates of its pieces (#20503) are held too, so they count.
    #[test]
    fn a_loops_weight_counts_the_alternates_of_its_pieces() {
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)]);
        let ids: Vec<String> = ["l1", "l2", "l3", "l4"].map(String::from).to_vec();
        let plain = IslandLoop::new(square.clone(), ids.clone(), 0, None, (1, 0, 0), false);
        let alternates = vec![vec!["p1".to_string(), "p2".to_string()], Vec::new(), Vec::new(), Vec::new()];
        let with = IslandLoop::new(square, ids, 0, None, (1, 0, 0), false).with_alternates(alternates);
        assert_eq!(with.weight(), plain.weight() + 2);
    }

    /// A lobe is a stretch back to the node it left: it is left out of the loop, and a loop
    /// through its nodes once each has no lobe to look for (the search would be the square of
    /// the loop's length there — an imported outline of thousands of segments).
    #[test]
    fn a_lobe_of_no_area_is_left_out_and_a_loop_with_no_revisited_node_keeps_all() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        // A loop that runs out and back along one line: edges 1 and 2 are a lobe of no area.
        let segs = [
            line((0.0, 0.0), (1.0, 0.0)),
            line((1.0, 0.0), (2.0, 0.0)),
            line((2.0, 0.0), (1.0, 0.0)),
            line((1.0, 0.0), (1.0, 1.0)),
            line((1.0, 1.0), (0.0, 0.0)),
        ];
        let nodes = [(0, 1), (1, 2), (2, 1), (1, 3), (3, 0)];
        assert_eq!(without_lobes_of_no_area(&segs, &nodes, |_| false), [true, false, false, true, true]);
        // Each node is left once: nothing to take out, however long the loop.
        let mut unique = Vec::new();
        let n = 5000;
        for k in 0..n {
            let at = |k: usize| {
                let a = std::f64::consts::TAU * k as f64 / n as f64;
                (100.0 * a.det_cos(), 100.0 * a.det_sin())
            };
            unique.push(line(at(k), at(k + 1)));
        }
        let unique_nodes: Vec<(usize, usize)> = (0..n).map(|k| (k, (k + 1) % n)).collect();
        assert!(without_lobes_of_no_area(&unique, &unique_nodes, |_| false).iter().all(|k| *k));
    }

    /// An outline imported as thousands of short segments is one closed profile, found as one:
    /// the search splits it into islands by piece boxes, and the parts are a share of the
    /// drawing's extent, not sixteen per segment.
    #[test]
    fn an_imported_outline_of_short_segments_is_one_profile() {
        let mut sk = Sketch::new();
        let n = 3000;
        let at = |k: usize| {
            let a = std::f64::consts::TAU * k as f64 / n as f64;
            Vec2::new(100.0 * a.det_cos(), 100.0 * a.det_sin())
        };
        for k in 0..n {
            sk.add_line(at(k), at(k + 1), None, None, None).unwrap();
        }
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 1, "one closed outline");
        let outline = &profiles[0];
        assert!(outline.hole_curves.is_empty(), "no hole");
        assert_eq!(outline.outer_curves.len(), n, "every segment is on the outline");
    }

    #[test]
    fn grid_cells_refuse_infinite_and_huge_boxes() {
        let small = Aabb2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(10.0, 10.0) };
        let grid = Grid::new(&[small]);
        // A box spanning the whole grid touches the 2 x 2 cells at its corners.
        assert_eq!(grid.cells(&small).map(|c| c.len()), Some(4));
        let inf = Aabb2 { min: Vec2::new(-f64::INFINITY, -f64::INFINITY), max: Vec2::new(f64::INFINITY, f64::INFINITY) };
        assert!(grid.cells(&inf).is_none());
        let nan = Aabb2 { min: Vec2::new(f64::NAN, 0.0), max: Vec2::new(1.0, 1.0) };
        assert!(grid.cells(&nan).is_none());
        let huge = Aabb2 { min: Vec2::new(-1e300, -1e300), max: Vec2::new(1e300, 1e300) };
        assert!(grid.cells(&huge).is_none());
        // A grid built over an infinite box falls back to unit cells and still answers.
        let grid = Grid::new(&[small, inf]);
        assert!(grid.cells(&inf).is_none());
        assert!(grid.cells(&huge).is_none());
    }

    /// The part of a conic between two of its points ends at the second one: a conic's tail
    /// after a split has its parameter re-normalised, so the end is not at the old fraction.
    #[test]
    fn exact_between_ends_a_conic_part_at_its_given_point() {
        let conic = Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(1.0, 1.0), b: Vec2::new(2.0, 0.0), w: 0.5 };
        let (from, to) = (conic.point_at(0.5), conic.point_at(0.75));
        let part = exact_between(&conic, from, to, 1e-9).expect("both points lie on the conic");
        assert!(part.start().dist(from) < 1e-9 && part.end().dist(to) < 1e-9, "{part:?}");
        let back = exact_between(&conic, to, from, 1e-9).expect("both points lie on the conic");
        assert!(back.start().dist(to) < 1e-9 && back.end().dist(from) < 1e-9, "{back:?}");
    }

    fn text_into(sk: &mut Sketch, text: &str, at: Vec2, height: f64) {
        let source = crate::LinkSource::Text {
            text: text.into(),
            at,
            height,
            angle: 0.0,
            font: None,
            color: None,
            style: Default::default(),
            exprs: Default::default(),
        };
        sk.add_link(crate::LinkKind::Text, source, &crate::text_geometry(text, at, height, 0.0).unwrap()).unwrap();
    }

    fn rectangle(sk: &mut Sketch, x0: f64, y0: f64, x1: f64, y1: f64) {
        for (p, q) in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))] {
            sk.add_line(Vec2::new(p.0, p.1), Vec2::new(q.0, q.1), None, None, None).unwrap();
        }
    }

    /// The same profiles, in the same order, with the same curves, holes, geometry and ids.
    fn assert_same(got: &[Profile], want: &[Profile]) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(serde_json::to_string(g).unwrap(), serde_json::to_string(w).unwrap());
            assert_eq!(g.whole_curve_boundaries(), w.whole_curve_boundaries());
            assert_eq!(g.exact_loops, w.exact_loops);
            assert_eq!(g.unresolved_boundary, w.unresolved_boundary);
        }
    }

    /// Searching island by island (and from the cache) finds exactly what one search over the
    /// whole sketch finds. Returns the number of islands.
    fn islands_match_whole(sk: &Sketch) -> usize {
        let whole = search(sk, MAX_EDGES, false, false);
        let split = search(sk, MAX_EDGES, true, false);
        assert!(!whole.incomplete && !split.incomplete);
        assert_same(&split.profiles, &whole.profiles);
        for _ in 0..2 {
            assert_same(&find_profiles(sk), &whole.profiles);
        }
        let curves: Vec<usize> = (0..sk.curves.len()).collect();
        islands(sk, &curves).len()
    }

    fn cubic_lens(sk: &mut Sketch, reversed: bool) {
        // SVG's default pixel scale. The two cubic integrals give area 1353/20 before scaling.
        let scale = 25.4 / 96.0;
        for mut controls in [[(0.0, 0.0), (0.0, 5.0), (12.0, 4.0), (11.0, -1.0)], [(11.0, -1.0), (10.0, -6.0), (-1.0, -5.0), (0.0, 0.0)]] {
            if reversed {
                controls.reverse();
            }
            // Equal coordinates deliberately use separate point IDs, as imported curves can.
            let pts = controls.into_iter().map(|(x, y)| sk.add_point(Vec2::new(x * scale, -y * scale), None).unwrap()).collect();
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        }
    }

    /// #15408: repeated SVG outlines must not erase the region when their direction reverses.
    #[test]
    fn duplicate_cubic_outlines_keep_the_profile_and_source_curves() {
        for reversed in [true, false] {
            let mut sk = Sketch::new();
            cubic_lens(&mut sk, false);
            let original = find_profiles(&sk);
            assert_eq!(original.len(), 1);
            let expected = 1353.0 / 20.0 * (25.4_f64 / 96.0).det_powi(2);
            assert!((original[0].area - expected).abs() < 1e-12);
            let first_copy = sk.points.len();
            cubic_lens(&mut sk, reversed);
            for point in &mut sk.points[first_copy..] {
                if point.pos.x == 0.0 {
                    point.pos.x = -point.pos.x;
                }
                if point.pos.y == 0.0 {
                    point.pos.y = -point.pos.y;
                }
            }
            let source = serde_json::to_string(&sk).unwrap();
            islands_match_whole(&sk);
            assert_same(&find_profiles(&sk), &original);
            assert_eq!(sk.curves.len(), 4);
            assert_eq!(serde_json::to_string(&sk).unwrap(), source, "finding profiles preserves every imported curve and point");
        }
    }

    /// Three straight sides from (5, 11) round to (35, 16), closed by tops of cubic splines.
    fn box_under(tops: &[Vec<[(f64, f64); 4]>]) -> Sketch {
        let mut sk = Sketch::new();
        let mut made: Vec<((f64, f64), usize)> = Vec::new();
        let mut point = |sk: &mut Sketch, p: (f64, f64)| match made.iter().find(|(q, _)| *q == p) {
            Some((_, i)) => *i,
            None => {
                let i = sk.add_point(Vec2::new(p.0, p.1), None).unwrap();
                made.push((p, i));
                i
            }
        };
        for w in [(5.0, 11.0), (5.0, 4.0), (35.0, 4.0), (35.0, 16.0)].windows(2) {
            let (a, b) = (point(&mut sk, w[0]), point(&mut sk, w[1]));
            sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
        }
        for controls in tops.iter().flatten() {
            let pts = controls.iter().map(|p| point(&mut sk, *p)).collect();
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        }
        sk
    }

    /// The areas under the lower and under the upper of two tops, above y = 4.
    fn areas_under(tops: &[Vec<[(f64, f64); 4]>; 2]) -> (f64, f64) {
        const N: usize = 3000;
        let heights = |top: &Vec<[(f64, f64); 4]>| -> Vec<f64> {
            let line: Vec<(f64, f64)> = top
                .iter()
                .flat_map(|c| {
                    (0..=N).map(|i| {
                        let t = i as f64 / N as f64;
                        let u = 1.0 - t;
                        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                        (0..4).fold((0.0, 0.0), |p, k| (p.0 + w[k] * c[k].0, p.1 + w[k] * c[k].1))
                    })
                })
                .collect();
            (0..N)
                .map(|i| {
                    let x = 5.0 + 30.0 * (i as f64 + 0.5) / N as f64;
                    let k = line.partition_point(|p| p.0 < x).clamp(1, line.len() - 1);
                    let (a, b) = (line[k - 1], line[k]);
                    a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0).max(1e-300) - 4.0
                })
                .collect()
        };
        let (a, b) = (heights(&tops[0]), heights(&tops[1]));
        let dx = 30.0 / N as f64;
        (a.iter().zip(&b).map(|(x, y)| x.min(*y) * dx).sum(), a.iter().zip(&b).map(|(x, y)| x.max(*y) * dx).sum())
    }

    /// #38346: a block cut across by two splines a hair apart, through the same corners, was found
    /// whole before areas beside a side drawn twice were, and still is: the block's area is all
    /// there, 6.1 × 11.4 = 69.54 mm².
    #[test]
    fn a_block_cut_across_by_two_nearly_equal_splines_keeps_its_whole_area() {
        block_cut_by_splines_is_whole(
            (6.1, 11.4),
            0.0,
            |mid| vec![(0.0, 2.4278404855498823), mid, (6.1, 7.559524041385483)],
            [(5.713849575639537, 8.000973872429345), (5.713604877947306, 8.001531955696132)],
        );
    }

    /// Two splines a millionth of a millimetre apart that bulge past a side of the block: the area
    /// between the side and the bulge (the natural spline through the points, integrated) is there
    /// beside the block's own.
    #[test]
    fn a_block_cut_by_two_splines_on_each_other_keeps_the_bulge_past_its_side() {
        block_cut_by_splines_is_whole(
            (73.0, 115.387),
            19.6071,
            |mid| vec![(0.0, 18.468261547693896), mid, (73.0, 65.33709742711237)],
            [(68.44795499792092, 20.229609503643328), (68.44795424288034, 20.229608581300834)],
        );
        block_cut_by_splines_is_whole(
            (2.057, 11.841),
            1.0987,
            |mid| vec![(0.0, 4.272685130181992), mid, (2.057, 8.287086265432842)],
            [(0.3817019714084605, 9.569262598292115), (0.38170267054068285, 9.569262536827695)],
        );
    }

    fn block_cut_by_splines_is_whole((w, h): (f64, f64), bulge: f64, through: impl Fn((f64, f64)) -> Vec<(f64, f64)>, mids: [(f64, f64); 2]) {
        let mut sk = Sketch::new();
        let at = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(Vec2::new(x, y), None).unwrap();
        let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| at(&mut sk, x, y));
        for k in 0..4 {
            sk.add_line_pts(corners[k], corners[(k + 1) % 4], None).unwrap();
        }
        for mid in mids {
            let pts = through(mid).into_iter().map(|(x, y)| at(&mut sk, x, y)).collect();
            sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        }
        let found = find_profiles(&sk);
        let area: f64 = found.iter().map(|p| p.area).sum();
        assert!((area - w * h - bulge).abs() < 1e-3, "{area} for {} in {} areas", w * h + bulge, found.len());
    }

    /// #38165: a side drawn twice, a few hundredths of a millimetre apart and split at other
    /// points (an SVG's fill and line), leaves the area it closes: the first case is the
    /// report's, the others are one top split at two places with its points moved a little.
    #[test]
    fn a_side_drawn_twice_keeps_the_area_it_closes() {
        let reported = [
            vec![
                [(5.0, 11.0), (8.364, 18.153), (12.428, 23.16), (16.752, 25.329)],
                [(16.752, 25.329), (22.74, 28.306), (29.21, 25.854), (35.0, 16.0)],
            ],
            vec![
                [(5.0, 11.0), (9.87, 21.359), (16.243, 27.284), (22.743, 26.445)],
                [(22.743, 26.445), (26.887, 25.916), (31.104, 22.626), (35.0, 16.0)],
            ],
        ];
        let mut cases = vec![reported];
        let mut seed = 38165_u64;
        let mut random = |lo: f64, hi: f64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            lo + (hi - lo) * ((seed >> 33) as f64 / (1_u64 << 31) as f64)
        };
        for _ in 0..300 {
            let whole = [(5.0, 11.0), (random(9.0, 15.0), random(20.0, 34.0)), (random(22.0, 28.0), random(20.0, 34.0)), (35.0, 16.0)];
            let apart = random(0.0, 0.03);
            let mut top = || {
                let t = random(0.25, 0.75);
                let mid = |a: (f64, f64), b: (f64, f64)| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                let (a, b, c) = (mid(whole[0], whole[1]), mid(whole[1], whole[2]), mid(whole[2], whole[3]));
                let (d, e) = (mid(a, b), mid(b, c));
                let mut off = |p: (f64, f64)| (p.0 + random(-apart, apart), p.1 + random(-apart, apart));
                let m = off(mid(d, e));
                vec![[whole[0], off(a), off(d), m], [m, off(e), off(c), whole[3]]]
            };
            cases.push([top(), top()]);
        }
        let mut lost = Vec::new();
        for (i, tops) in cases.iter().enumerate() {
            let (inner, outer) = areas_under(tops);
            let profiles = find_profiles(&box_under(tops));
            let largest = profiles.iter().map(|p| p.area).fold(0.0, f64::max);
            let all: f64 = profiles.iter().map(|p| p.area).sum();
            // The chords and the slivers thinner than their tolerance make up to 0.07 mm² along a
            // top of about 45 mm. The strips between the two tops are not asked for: one that ends
            // at a very shallow crossing can close there only to a few micrometres.
            if largest < inner - 0.07 || all > outer + 0.07 || (i == 0 && all < outer - 0.07) {
                lost.push(format!("{i}: largest {largest:.4}, all {all:.4} of {}, drawn {inner:.4} to {outer:.4}", profiles.len()));
            }
        }
        assert!(lost.is_empty(), "{} of {} lost area:\n{}", lost.len(), cases.len(), lost.join("\n"));
        islands_match_whole(&box_under(&cases[0]));
    }

    #[test]
    fn moving_a_duplicate_cubic_outline_updates_cached_profiles() {
        let mut sk = Sketch::new();
        cubic_lens(&mut sk, false);
        let first_copy = sk.points.len();
        cubic_lens(&mut sk, true);
        assert_eq!(find_profiles(&sk).len(), 1);
        for point in &mut sk.points[first_copy..] {
            point.pos.x += 10.0;
        }
        islands_match_whole(&sk);
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 2, "moving the duplicate restores its independent region");
        for curve in &sk.curves {
            assert!(profiles.iter().any(|profile| profile.outer_curves.contains(&curve.id)));
        }
    }

    #[test]
    fn cubic_boundaries_with_the_same_ends_keep_their_distinct_regions() {
        let mut sk = Sketch::new();
        for controls in [
            [(0.0, 0.0), (0.0, 3.0), (3.0, 3.0), (3.0, 0.0)],
            [(3.0, 0.0), (3.0, -3.0), (0.0, -3.0), (0.0, 0.0)],
            [(0.0, 0.0), (0.0, 2.0), (3.0, 2.0), (3.0, 0.0)],
        ] {
            let pts = controls.into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        }
        islands_match_whole(&sk);
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 2);
        for curve in &sk.curves {
            assert!(profiles.iter().any(|profile| profile.outer_curves.contains(&curve.id)));
        }
    }

    /// #6896: letters with counters (holes), a frame round them that touches none (its holes
    /// come from other islands), a disc in a counter, a circle crossing two letters, and curves
    /// whose ends join or cross next to another curve's end from just apart.
    #[test]
    fn profiles_found_island_by_island_match_one_whole_search() {
        let mut sk = Sketch::new();
        text_into(&mut sk, "B8O", Vec2::new(5.0, 0.0), 10.0);
        text_into(&mut sk, "AR", Vec2::new(5.0, -20.0), 10.0);
        rectangle(&mut sk, 0.0, -30.0, 60.0, 15.0);
        // A disc inside the O's counter, touching nothing: the counter's hole... and a profile.
        let disc = sk.add_circle(Vec2::new(28.5, 5.0), 1.0, None, None).unwrap();
        let disc = sk.curves[disc].id.clone();
        // A circle across the A and the R: one island with both.
        sk.add_circle(Vec2::new(14.0, -15.0), 4.0, None, None).unwrap();
        // A triangle whose corners miss by 5e-5 (joined), beside a line crossing next to a stray
        // end 5e-4 away (the stray end decides whether the crossing cuts).
        sk.add_line(Vec2::new(70.0, 0.0), Vec2::new(80.0, 0.0), None, None, None).unwrap();
        sk.add_line(Vec2::new(80.0 + 5e-5, 0.0), Vec2::new(75.0, 8.0), None, None, None).unwrap();
        sk.add_line(Vec2::new(75.0, 8.0 + 5e-5), Vec2::new(70.0, 0.0), None, None, None).unwrap();
        rectangle(&mut sk, 90.0, 0.0, 100.0, 10.0);
        sk.add_line(Vec2::new(95.0, -5.0), Vec2::new(95.0, 15.0), None, None, None).unwrap();
        sk.add_line(Vec2::new(95.0 + 5e-4, 10.0 + 5e-4), Vec2::new(105.0, 20.0), None, None, None).unwrap();
        // An arc and a ring far off on their own.
        sk.add_arc(Vec2::new(130.0, 0.0), Vec2::new(135.0, 0.0), Vec2::new(125.0, 0.0), [None; 3], None).unwrap();
        sk.add_line(Vec2::new(125.0, 0.0), Vec2::new(135.0, 0.0), None, None, None).unwrap();
        sk.add_circle(Vec2::new(150.0, 0.0), 5.0, None, None).unwrap();
        sk.add_circle(Vec2::new(150.0, 0.0), 3.0, None, None).unwrap();
        let islands = islands_match_whole(&sk);
        assert!(islands >= 8, "{islands} islands");
        let profiles = find_profiles(&sk);
        // The frame has the letters (and their crossing circle) as holes, across island borders.
        let frame = profiles.iter().find(|p| p.outer_curves.len() == 4 && p.region.outer.signed_area() > 2000.0).unwrap();
        assert!(frame.hole_curves.len() >= 4, "{:?}", frame.hole_curves.len());
        // The disc in the O's counter is a hole of the counter, which is its own profile.
        assert!(profiles.iter().any(|p| p.hole_curves.iter().any(|h| *h == [disc.clone()])));
    }

    #[test]
    fn crossing_splines_with_a_common_tangent_keep_both_lenses_and_the_region_above() {
        // A similarity with determinant scale²(1 + tilt²). Moving the shared end
        // away from the origin must not change the order of the branches.
        for (scale, tilt, shift) in [
            (1.0, 0.0, (0.0, 0.0)),
            (0.1, 0.0, (0.0, 0.0)),
            (0.5, 0.0, (0.0, 0.0)),
            (10.0, 0.0, (0.0, 0.0)),
            (1.0, 0.0, (300.0, 300.0)),
            (1.0, 0.0, (35_532.0, 0.0)),
            (1.0, 5.0 / 64.0, (0.0, 0.0)),
            (1.0, 0.1, (0.0, 0.0)),
            (0.8, 0.75, (0., 1000.)),
        ] {
            for order in [[8., 7.], [7., 8.]] {
                for reverse in [[false, false], [true, true], [true, false], [false, true]] {
                    let mut sk = Sketch::new();
                    let point = |x, y| Vec2::new((x - y * tilt) * scale + shift.0, (y + x * tilt) * scale + shift.1);
                    for (x, flip) in order.into_iter().zip(reverse) {
                        let mut controls = [point(0., 0.), point(x, 5.), point(14., 0.), point(20., 0.)];
                        if flip {
                            controls.reverse();
                        }
                        let pts = controls.map(|p| sk.add_point(p, None).unwrap()).to_vec();
                        sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
                            .unwrap();
                    }
                    sk.add_line(point(20., 0.), point(10., 30.), None, None, None).unwrap();
                    sk.add_line(point(10., 30.), point(0., 0.), None, None, None).unwrap();
                    let profiles = find_profiles(&sk);
                    let areas: Vec<_> = profiles.iter().map(|p| p.area / (scale * scale * (1.0 + tilt * tilt))).collect();
                    let case = format!("scale {scale}, tilt {tilt}, shift {shift:?}, order {order:?}, reverse {reverse:?}, areas {areas:?}");
                    let Some(pick) = profile_at_point(&profiles, point(10., 15.)) else { panic!("{case}") };
                    assert_eq!(profiles.len(), 3, "{case}");
                    // x(t) = 24t - 6t² + 2t³ or 21t - t³, y(t) = 15t(1-t)². Integrating
                    // y dx on either cubic gives 25.5. Up to their crossing (parameters
                    // 0.322646629210194 and 0.344135490240577), the integrals differ by
                    // one lens. The other lens has the same area since the totals agree.
                    let lens = 0.493_570_545_558_63;
                    #[cfg(feature = "solidcore")]
                    {
                        // This point is in the left lens. A chord at the crossing also puts it in the upper region.
                        let probe = point(7.100696, 2.22135);
                        assert!(!profiles[pick].contains(probe), "{case}");
                        assert_eq!(profiles.iter().filter(|p| p.contains(probe)).count(), 1, "{case}");
                    }
                    for (i, area) in areas.iter().enumerate() {
                        let segs = &profiles[i].region.outer.segs;
                        assert_eq!(segs.len(), if i == pick { 4 } else { 2 }, "{case}");
                        assert_eq!(segs.iter().filter(|s| matches!(s, Seg2::Cubic { .. })).count(), 2, "{case}");
                        let expected = if i == pick { 300.0 - 25.5 - lens } else { lens };
                        assert!((area - expected).abs() < 1e-7, "{case}");
                    }
                }
            }
        }
    }

    fn cubic(sk: &mut Sketch, controls: [(f64, f64); 4]) {
        let pts = controls.map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).to_vec();
        sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    }

    #[cfg(feature = "solidcore")]
    fn thin_spline_lens() -> Sketch {
        let mut sk = Sketch::new();
        for y in [0.0025, -0.0025] {
            cubic(&mut sk, [(0., 0.), (1., y), (2., 0.), (3., 0.)]);
        }
        sk
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_second_cubic_that_crosses_the_first_is_not_a_second_drawing_of_it() {
        for (base, reverse) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut sk = Sketch::new();
            if base {
                sk.add_line(Vec2::ZERO, Vec2::new(3., 0.), None, None, None).unwrap();
            }
            cubic(&mut sk, [(0., 0.), (1., 0.001), (2., 0.), (3., 0.)]);
            let mut other = [(0., 0.), (0.8, 0.001), (2.8, 0.), (3., 0.)];
            if reverse {
                other.reverse();
            }
            cubic(&mut sk, other);
            for x in [0., 3.] {
                sk.add_line(Vec2::new(x, 0.), Vec2::new(1.5, 2.), None, None, None).unwrap();
            }
            // Both curves have y = 0.003 t (1-t)². They meet at t = 0.2 and
            // again on opposite sides of the maximum at 1/3. Three lenses
            // and the region above them, plus the region below if the base is drawn.
            for result in [search(&sk, MAX_EDGES, true, false), find_profiles_checked(&sk), find_profiles_checked(&sk)] {
                assert!(!result.incomplete && result.unresolved_curves.is_empty());
                assert_eq!(result.profiles.len(), 4 + usize::from(base), "base {base}, reverse {reverse}");
                let at = |x, y| profile_at_point(&result.profiles, Vec2::new(x, y)).unwrap();
                assert_ne!(at(0.2865, 0.000243), at(1.5, 1.));
            }
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_straight_spline_chord_does_not_hide_an_arc_between_the_same_nodes() {
        let mut sk = Sketch::new();
        for h in [0., 1.] {
            cubic(&mut sk, [(0., 0.), (1., h), (2., 0.), (3., 0.)]);
        }
        sk.add_arc(Vec2::new(0.75, 0.), Vec2::ZERO, Vec2::new(1.5, 0.), [None; 3], None).unwrap();
        let profiles = find_profiles(&sk);
        // The lower semicircle and the integral of x (3 - x)² / 9 above the chord.
        assert_eq!(profiles.len(), 2);
        for area in [0.5 * 0.75 * 0.75 * PI, 0.75] {
            assert!(profiles.iter().any(|p| (p.area - area).abs() < 1e-12));
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn both_lenses_end_at_the_crossing_even_within_the_endpoint_tolerance() {
        for reverse in [false, true] {
            let mut sk = Sketch::new();
            for (a, b) in [(0.02, 0.02), (0.0200003, -0.38)] {
                let mut controls = [(0., 0.), (0.32, a), (0.64, b), (0.96, 0.)];
                if reverse {
                    controls.reverse();
                }
                cubic(&mut sk, controls);
            }
            // x = 0.96 t. The height difference is 3t(1-t)(0.0000003 - 0.4000003 t).
            let t = 0.0000003 / 0.4000003;
            let hit = Vec2::new(0.96 * t, 0.06 * t * (1. - t));
            let profiles = find_profiles(&sk);
            assert_eq!(profiles.len(), 2);
            for p in &profiles {
                assert!(p.region.outer.segs.iter().any(|s| s.start().dist(hit) < 1e-11), "{:?}", p.region.outer.segs);
            }
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_gap_below_a_spline_lens_stays_open_under_both_fill_rules() {
        let mut sk = Sketch::new();
        for h in [0.002, 0.0025] {
            cubic(&mut sk, [(0., 0.), (1., h), (2., 0.), (3., 0.)]);
        }
        // The notch opens into the gap below the lower cubic. At x = 0.75
        // its height is 0.00084375, but its chord is at 0.000375.
        let path = [(0.5, -1.), (1., -1.), (1., 1.), (0.8, 1.), (0.8, 0.), (0.7, 0.), (0.7, 1.), (0.5, 1.)];
        for (&(x, y), &(u, v)) in path.iter().zip(path.iter().cycle().skip(1)) {
            sk.add_line(Vec2::new(x, y), Vec2::new(u, v), None, None, None).unwrap();
        }
        let ps = find_profiles(&sk);
        let gap = profile_at_point(&ps, Vec2::new(0.75, 0.00042)).unwrap();
        for filled in [false, true] {
            assert!(every_enclosed_gap(&sk, &ps, filled)[gap]);
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_spline_loop_that_covers_a_region_twice_keeps_the_saved_fill_rule() {
        // The small rectangle lies below the cubic and above its chords.
        // A ray to the right crosses the side at x = 1.05 and the cubic
        // in the same direction. The pair on the left cuts the same component.
        for reverse in [false, true] {
            let mut sk = Sketch::new();
            let mut top = [(0., 0.), (1., 0.0025), (2., 0.), (3., 0.)];
            let mut path = [
                (3., 0.),
                (3., -2.),
                (0.95, -2.),
                (0.95, 0.00098),
                (1.05, 0.00098),
                (1.05, 0.00076),
                (0.85, 0.00076),
                (0.85, -3.),
                (0., -3.),
                (0., 0.),
            ];
            if reverse {
                top.reverse();
                path.reverse();
            }
            cubic(&mut sk, top);
            for x in [0.89, 0.91] {
                cubic(&mut sk, [(0.9, -0.1), (x, 0.), (0.9, 0.1), (0.9, 0.2)]);
            }
            for (&(x, y), &(u, v)) in path.iter().zip(path.iter().skip(1)) {
                sk.add_line(Vec2::new(x, y), Vec2::new(u, v), None, None, None).unwrap();
            }
            let ps = find_profiles(&sk);
            let index = profile_at_point(&ps, Vec2::new(1., 0.00087)).unwrap();
            assert!(every_enclosed_gap(&sk, &ps, false)[index]);
            assert!(!every_enclosed_gap(&sk, &ps, true)[index]);
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_lens_from_a_shared_end_to_a_nearby_crossing_keeps_both_sides() {
        for reverse in [false, true] {
            let mut sk = Sketch::new();
            for (x, y) in [(0.00013, 0.00026), (0.000104, 0.000364)] {
                let mut controls = [(0., 0.), (x, 0.00013), (y, 0.), (0.00039, 0.)];
                if reverse {
                    controls.reverse();
                }
                cubic(&mut sk, controls);
            }
            let found = find_profiles_checked(&sk);
            assert!(!found.incomplete && found.unresolved_curves.is_empty());
            assert_eq!(found.profiles.len(), 3);
            // With d = 0.00039, y = d t (1-t)² and x2 - x1 = d t (1-t)(t - 0.2).
            // Integrate (x1 - x2) dy up to the first crossing. Pick halfway across at t = 0.1.
            let i = profile_at_point(&found.profiles, Vec2::new(0.000037245, 0.00003159)).unwrap();
            assert!((found.profiles[i].area - 1.174_617_6e-10).abs() < 1e-18);
            for filled in [false, true] {
                assert!(!every_enclosed_gap(&sk, &found.profiles, filled)[i]);
            }
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_divider_near_the_end_of_a_long_spline_keeps_both_cubic_boundaries() {
        let d = 100_000.;
        let x = 3. * d * 5e-10;
        for reverse in [false, true] {
            for cuts in [1, 2] {
                let mut sk = Sketch::new();
                for h in [d, -d] {
                    let mut controls = [(0., 0.), (d, h), (2. * d, 0.), (3. * d, 0.)];
                    if reverse {
                        controls.reverse();
                    }
                    cubic(&mut sk, controls);
                }
                for &at in &[x, 2. * x][..cuts] {
                    sk.add_line(Vec2::new(at, -1.), Vec2::new(at, 1.), None, None, None).unwrap();
                }
                let found = find_profiles_checked(&sk);
                assert!(!found.incomplete && found.unresolved_curves.is_empty());
                assert_eq!(found.profiles.len(), cuts + 1, "reverse={reverse}, cuts={cuts}");
                for p in &found.profiles {
                    let boundary = &p.region.outer;
                    assert_eq!(boundary.segs.iter().filter(|s| matches!(s, Seg2::Cubic { .. })).count(), 2);
                    assert!(boundary.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-9), "{boundary:?}");
                }
                // Integrate the gap 2 x (1 - x / (3 d))² up to the first divider.
                let tip = x * x * (1. - 4. * x / (9. * d) + x * x / (18. * d * d));
                assert!(found.profiles.iter().any(|p| (p.area - tip).abs() < 1e-6 * tip));
            }
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn both_cuts_of_a_thin_lens_survive_at_the_end_of_a_divider() {
        for y in [0.000937, 0.0009375] {
            let mut sk = Sketch::new();
            for h in [0.0025, 0.002502] {
                cubic(&mut sk, [(0., 0.), (1., h), (2., 0.), (3., 0.)]);
            }
            sk.add_line(Vec2::new(1.5, y), Vec2::new(1.5, 1.), None, None, None).unwrap();
            let found = find_profiles_checked(&sk);
            assert!(!found.incomplete && found.unresolved_curves.is_empty());
            assert_eq!(found.profiles.len(), 2);
            // Integrate the gap 0.000002 x (3 - x)² / 9 on either side of x = 1.5.
            for area in [1.03125e-6, 4.6875e-7] {
                assert!(found.profiles.iter().any(|p| (p.area - area).abs() < 1e-14));
            }
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_crossing_keeps_both_parts_of_a_lens_even_when_the_tip_spans_several_chords() {
        for (height, gap, x, fit) in [
            (0.023, 0.0001, 2.7, true),
            (0.023, 0.0001, 2.85, true),
            // The fit spline has a sample at y = 0, between the two hits.
            (-0.00005, 0.0001, 2.8, true),
            (200., 0.02, 2.994, false),
        ] {
            let mut sk = Sketch::new();
            for h in [height, height + gap] {
                cubic(&mut sk, [(0., 0.), (1., h), (2., 0.), (3., 0.)]);
            }
            if fit {
                let pts = [-1., 1., 2.].map(|y| sk.add_point(Vec2::new(x, y), None).unwrap()).to_vec();
                sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
            } else {
                sk.add_line(Vec2::new(x, -1.), Vec2::new(x, 1.), None, None, None).unwrap();
            }
            let result = find_profiles_checked(&sk);
            assert!(result.unresolved_curves.is_empty());
            assert_eq!(result.profiles.len(), 2);
            // Integrate the difference in y = h x (3 - x)² / 9 from x to the shared end.
            let d = 3. - x;
            let tip = gap * d * d * d * (4. - d) / 36.;
            assert!(result.profiles.iter().any(|p| (p.area - tip).abs() < 1e-14));
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_circle_crossing_a_paired_cubic_between_samples_splits_the_disc() {
        for (y, r) in [(0.00108, 0.0001), (0.00109, 0.00005)] {
            let mut sk = thin_spline_lens();
            rectangle(&mut sk, -4., -4., 4., 4.);
            sk.add_circle(Vec2::new(1., y), r, None, None).unwrap();
            let result = find_profiles_checked(&sk);
            assert!(!result.incomplete);
            let profiles = &result.profiles;
            assert_eq!(profiles.len(), 4);
            // The upper spline reaches 0.0025 * 4/9, between the two picks.
            let [inside, outside] = [y, y + 0.8 * r].map(|h| {
                let q = Vec2::new(1., h);
                assert_eq!(profiles.iter().filter(|p| p.contains(q)).count(), 1);
                profile_at_point(profiles, q).unwrap()
            });
            assert_ne!(inside, outside);
            let disc = [inside, outside].map(|i| &profiles[i]);
            assert!(disc.iter().all(|p| p.region.outer.segs.iter().any(|s| matches!(s, Seg2::Cubic { .. }))));
            assert!((disc[0].area + disc[1].area - std::f64::consts::PI * r * r).abs() < 1e-12);
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn two_copies_of_a_straight_spline_keep_the_cuts_from_a_tangent_pair() {
        let mut sk = Sketch::new();
        for y in [-1., -2.] {
            cubic(&mut sk, [(0., 0.), (1., 1.), (2., y), (3., 0.)]);
        }
        for x in [1., 0.5] {
            cubic(&mut sk, [(0., 0.), (x, 0.), (3. - x, 0.), (3., 0.)]);
        }
        let result = find_profiles_checked(&sk);
        assert!(result.unresolved_curves.is_empty());
        let mut areas: Vec<_> = result.profiles.iter().map(|p| p.area).collect();
        areas.sort_by(f64::total_cmp);
        // x = 3t. Integrate 3t(1-t)(1-kt) dx for k = 2 and 3, splitting at t = 1/k.
        assert_eq!(areas.len(), 4);
        for (area, expected) in areas.into_iter().zip([5. / 36., 41. / 288., 9. / 32., 175. / 288.]) {
            assert!((area - expected).abs() < 1e-12, "{area}");
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn an_unresolved_third_cubic_does_not_hide_an_independent_disc() {
        let mut sk = Sketch::new();
        // The first two share the end tangent. The third is closer than
        // MERGE_TOL to the first, but neither end tangent matches.
        for (a, b) in [(0.125, 0.125), (-0.125, 0.125), (0.1250008, 0.1250008)] {
            cubic(&mut sk, [(0., 0.), (0.25, a), (0.5, b), (0.75, 0.)]);
        }
        sk.add_circle(Vec2::new(4., 0.), 1., None, None).unwrap();
        let result = find_profiles_checked(&sk);
        assert!(result.unresolved_curves.contains(&sk.curves[2].id));
        assert!(profile_at_point(&result.profiles, Vec2::new(0.375, 0.05)).is_none());
        assert!(profile_at_point(&result.profiles, Vec2::new(4., 0.)).is_some());
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_third_cubic_touching_the_middle_of_a_spline_keeps_both_pockets() {
        let mut sk = Sketch::new();
        for y in [2., -2.] {
            cubic(&mut sk, [(0., 0.), (2., y), (4., 2.), (6., 0.)]);
        }
        cubic(&mut sk, [(0., 0.), (1., 2.), (5., 2.), (6., 0.)]);
        let result = find_profiles_checked(&sk);
        assert!(result.unresolved_curves.is_empty());
        let profiles = &result.profiles;
        assert_eq!(profiles.len(), 3);
        // The integrals of y dx are 6, 0 and 6.6. The touch at (3, 1.5)
        // divides the difference between the first and third into equal halves.
        let [left, right, middle] = [(1.5, 1.2), (4.5, 1.2), (3., 1.)].map(|(x, y)| profile_at_point(profiles, Vec2::new(x, y)).unwrap());
        assert_ne!(left, right);
        assert!((profiles[middle].area - 6.).abs() < 1e-12);
        for i in [left, right] {
            assert!((profiles[i].area - 0.3).abs() < 1e-12);
        }
    }

    #[test]
    fn straight_cubics_on_the_same_chord_do_not_use_the_crossing_budget() {
        let mut sk = Sketch::new();
        rectangle(&mut sk, -4., -4., 4., 4.);
        // 317 different parameterizations of one segment make 50,086 pairs.
        for i in 0..317 {
            let d = f64::from(i) / 1_048_576.;
            cubic(&mut sk, [(0., 0.), (1. + d, 0.), (2. - d, 0.), (3., 0.)]);
        }
        let result = find_profiles_checked(&sk);
        assert!(!result.incomplete);
        assert_eq!(result.profiles.len(), 1);
        assert_eq!(result.profiles[0].area, 64.);

        let mut tangent = sk.clone();
        cubic(&mut tangent, [(0., 0.), (1., 1.), (2., 0.), (3., 0.)]);
        let paired = find_profiles_checked(&tangent);
        assert!(!paired.incomplete);
        assert_eq!(paired.profiles.len(), 2);
        assert!(paired.profiles.iter().any(|p| (p.area - 0.75).abs() < 1e-9));

        cubic(&mut sk, [(0., 0.), (1., 1.), (2., 1.), (3., 0.)]);
        let mixed = find_profiles_checked(&sk);
        assert!(!mixed.incomplete);
        assert_eq!(mixed.profiles.len(), 2);
        assert!(mixed.profiles.iter().any(|p| (p.area - 1.5).abs() < 1e-9));
    }

    #[test]
    fn unresolved_spline_pairs_record_each_curve_only_once() {
        let mut sk = Sketch::new();
        for i in 0..16 {
            cubic(&mut sk, [(0., 0.), (7. + f64::from(i) * 1e-9, 5.), (14., 0.), (20., 0.)]);
        }
        let curves: Vec<_> = (0..sk.curves.len()).collect();
        let mut unresolved = Default::default();
        let pairs = paired_cubics(&sk, &curves, &mut unresolved, &mut vec![false; curves.len()], &mut Default::default(), &mut Vec::new());
        assert!(pairs.is_empty());
        assert_eq!(unresolved.len(), curves.len());
        assert!(curves.iter().all(|i| unresolved.contains(i)));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn opposite_end_orders_find_a_crossing_between_the_chords() {
        let a = 0.001;
        for b in [a, 0.] {
            let mut sk = Sketch::new();
            cubic(&mut sk, [(0., 0.), (1., a), (2., -2. * a), (3., 0.)]);
            cubic(&mut sk, [(3., 0.), (2., 2. * b), (1., -b), (0., 0.)]);
            // Only the control boxes overlap. On this interval both
            // splines stay below 0.00045.
            cubic(&mut sk, [(1., 0.0008), (1.2, 0.0009), (1.4, 0.0009), (1.6, 0.0008)]);
            let result = find_profiles_checked(&sk);
            assert!(result.unresolved_curves.is_empty());
            assert_eq!(result.profiles.len(), 2);
            // Integrate 3(a+b) t(1-t)(1-3t) dx on either side of t = 1/3, x = 3t.
            for (x, y, area) in [(0.5, 0.0001, 5. * (a + b) / 36.), (2., -0.0003, 8. * (a + b) / 9.)] {
                let i = profile_at_point(&result.profiles, Vec2::new(x, y)).unwrap();
                assert!((result.profiles[i].area - area).abs() < 1e-10);
            }
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn two_crossings_between_chords_preserve_the_order_at_both_ends() {
        let mut sk = Sketch::new();
        cubic(&mut sk, [(0., 0.), (0.005, 0.0025), (0.010, 0.), (0.015, 0.)]);
        cubic(&mut sk, [(0., 0.), (0.009, 0.0015), (0.014, -0.00025), (0.015, 0.)]);
        cubic(&mut sk, [(0.004, 0.002), (0.005, 0.0021), (0.006, 0.0021), (0.007, 0.002)]);
        // A dangling spline touches both curves only at their common end.
        cubic(&mut sk, [(0., 0.), (-0.001, 0.001), (-0.002, 0.001), (-0.003, 0.)]);
        let result = find_profiles_checked(&sk);
        assert!(result.unresolved_curves.is_empty());
        // At t = 0.25, 0.7 and 0.9 on the second cubic the sign of
        // y2(t) - y1(x2(t) / 0.015) alternates. Each lens is selectable.
        let picked =
            [(0.006, 0.00084), (0.01302, 0.000143), (0.01458, -0.000007)].map(|(x, y)| profile_at_point(&result.profiles, Vec2::new(x, y)).unwrap());
        assert_eq!(picked.into_iter().collect::<HashSet<_>>().len(), 3);
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn one_crossing_in_a_fan_does_not_exhaust_the_search() {
        let mut sk = Sketch::new();
        rectangle(&mut sk, -4., -4., 4., 4.);
        for i in 1..=317 {
            let h = f64::from(i) * 0.000016;
            let k = if i == 317 { 315.5 * 0.000016 } else { h };
            cubic(&mut sk, [(0., 0.), (1., h), (2., k), (3., 0.)]);
        }
        let result = find_profiles_checked(&sk);
        assert!(result.unresolved_curves.is_empty() && !result.incomplete);
        assert!(profile_at_point(&result.profiles, Vec2::new(-2., 1.)).is_some());
    }

    #[test]
    fn different_end_tangents_do_not_use_the_spline_crossing_budget() {
        let mut sk = Sketch::new();
        rectangle(&mut sk, -4., -4., 4., 4.);
        for i in 1..=317 {
            let h = f64::from(i) * 0.000016;
            cubic(&mut sk, [(0., 0.), (1., h), (2., h), (3., 0.)]);
        }
        let result = find_profiles_checked(&sk);
        assert!(!result.incomplete);
        assert_eq!(result.profiles.len(), 317);
        assert!(profile_at_point(&result.profiles, Vec2::new(-2., 1.)).is_some());
    }

    #[test]
    fn a_saved_pick_between_the_splines_keeps_its_span_counts() {
        let mut sk = Sketch::new();
        cubic(&mut sk, [(0., 0.), (1., 1.), (2., 0.), (3., 0.)]);
        cubic(&mut sk, [(0., 0.), (1., 0.861328125), (2.5, 0.), (3., 0.)]);
        // The intersection is at 9/16 and 1/2 of the two parameters.
        // Of the original 39 and 37 chords, the right lens uses 18 and 19.
        let saved: Vec<_> = sk.curves.iter().zip([18, 19]).flat_map(|(c, n)| std::iter::repeat_n(c.id.clone(), n)).collect();
        let profiles = find_profiles(&sk);
        let pick = profile_by_curves(&profiles, &saved).unwrap();
        assert_eq!(Some(pick), profile_at_point(&profiles, Vec2::new(2.25, 0.16)));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_circle_inside_a_thin_lens_is_a_hole_of_that_lens() {
        let mut sk = thin_spline_lens();
        // At x = 1 the upper curve reaches 0.0025 * 4/9. Even the maximum
        // of the sampled outline at x = 1.5 is only 0.0025 * 3/8.
        let center = Vec2::new(1., 0.00102);
        let radius = 0.00005;
        sk.add_circle(center, radius, None, None).unwrap();
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 2);
        let lens = profiles.iter().find(|p| !p.hole_curves.is_empty()).unwrap();
        // Each side encloses a quarter of its control box.
        let area = 2. * 3. * 0.0025 / 4. - std::f64::consts::PI * radius * radius;
        assert!((lens.area - area).abs() < 1e-12);
        assert_eq!(profiles.iter().filter(|p| p.contains(center)).count(), 1);
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn neighbouring_regions_use_the_same_spline_boundary() {
        let mut sk = Sketch::new();
        rectangle(&mut sk, -4., -4., 4., 4.);
        for (u, v) in [(0.02, 0.02), (0.03, 0.02), (0.01, 0.01)] {
            cubic(&mut sk, [(0., 0.), (1., u), (2., v), (3., 0.)]);
        }
        sk.add_line(Vec2::ZERO, Vec2::new(3., 0.), None, None, None).unwrap();
        // At x = 0.5 the third spline reaches 1/240, its chord only 1/300.
        // The region below it has half the area of its control box.
        let profiles = find_profiles(&sk);
        let mut hits = profiles.iter().filter(|p| p.contains(Vec2::new(0.5, 0.00375)));
        let lower = hits.next().unwrap();
        assert!(lower.outer_curves.contains(&sk.curves.last().unwrap().id));
        assert!((lower.area - 3. * 0.01 / 2.).abs() < 1e-12);
        assert!(hits.next().is_none());
    }

    fn crossing_splines(height: f64) -> Sketch {
        let mut sk = Sketch::new();
        rectangle(&mut sk, -40., -40., 40., 40.);
        for (x, y) in [(8., height), (7., 5.)] {
            cubic(&mut sk, [(0., 0.), (x, y), (14., 0.), (20., 0.)]);
        }
        let top = Vec2::new(10., 30.);
        for p in [Vec2::ZERO, Vec2::new(20., 0.)] {
            sk.add_line(p, top, None, None, None).unwrap();
        }
        sk
    }

    #[test]
    fn a_shear_that_turns_both_middle_edges_back_keeps_the_same_cut() {
        let mut sk = crossing_splines(5.);
        // (x, y) -> (x + 5y, y) preserves area. Enlarge the enclosing square
        // so that the transformed triangle is still strictly inside it.
        for p in &mut sk.points {
            if p.pos.x.abs() == 40. {
                p.pos.x *= 5.;
            } else {
                p.pos.x += 5. * p.pos.y;
            }
        }
        let profiles = find_profiles(&sk);
        let pick = profile_at_point(&profiles, Vec2::new(85., 15.)).unwrap();
        assert!((profiles[pick].area - 274.006_429_454_441_4).abs() < 1e-8);
    }

    #[test]
    fn crossing_splines_do_not_give_a_missing_face_to_the_square() {
        let mut sk = crossing_splines(5.);
        sk.add_circle(Vec2::new(50., 15.), 1., None, None).unwrap();
        for cached in [false, true, true] {
            // The square fits the limit but its hole does not. The separate
            // circle is still safe to use.
            let limited = search(&sk, 4, true, cached);
            assert!(limited.incomplete);
            assert!(limited.profiles.iter().any(|p| p.area > 6000.));
            let inside = Vec2::new(10., 15.);
            let outside = Vec2::new(-20., 15.);
            assert!(profile_at_point(&limited.profiles, Vec2::new(50., 15.)).is_some());
            assert_eq!(profile_at_point(&limited.profiles, outside), None);
            assert!(limited.profiles.iter().all(|p| !p.contains(inside)));
            assert_eq!(profile_at_point(&limited.profiles, inside), None);
        }
        // Shear the inner curves so that one control polygon starts
        // backwards. The edge limit must still protect the square.
        for point in &mut sk.points {
            if point.pos.x.abs() < 40. {
                point.pos.x -= 1.5 * point.pos.y;
            }
        }
        let limited = search(&sk, 4, true, false);
        assert!(limited.incomplete && !limited.unresolved_curves.is_empty());
        assert_eq!(profile_at_point(&limited.profiles, Vec2::new(-12.5, 15.)), None);
        let full = find_profiles(&sk);
        // The shear preserves area. Four regions plus the separate circle.
        assert_eq!(full.len(), 5);
        let pick = profile_at_point(&full, Vec2::new(-12.5, 15.)).unwrap();
        assert!((full[pick].area - 274.006_429_454_441_4).abs() < 1e-8);
        if solidcraft_kernel::HAS_KERNEL {
            // The point on the first cubic at t = 7/8 is on the boundary.
            assert_eq!(profile_at_point(&full, Vec2::new(17.4384765625, 0.205078125)), None);
        }

        for y in [4.999, 5., 5.001] {
            let profiles = find_profiles(&crossing_splines(y));
            let i = profile_at_point(&profiles, Vec2::new(10., 15.)).unwrap();
            // The curve moves at most 0.001 mm vertically across 20 mm.
            assert!((profiles[i].area - 274.006_429_454_441_4).abs() <= 0.02);
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_single_cubic_with_explicit_knots_keeps_the_same_crossing() {
        let sk = crossing_splines(5.);
        let mut explicit = sk.clone();
        let CurveKind::Spline { nurbs, .. } = &mut explicit.curves[4].kind else { panic!("expected the first spline") };
        *nurbs = Some(crate::Nurbs { knots: vec![0., 0., 0., 0., 1., 1., 1., 1.], weights: vec![] });
        assert_eq!(sk.exact_segs(4), explicit.exact_segs(4));
        for sketch in [&explicit, &sk] {
            let cold = search(sketch, MAX_EDGES, true, false);
            let profiles = find_profiles(sketch);
            assert_same(&profiles, &cold.profiles);
            assert_eq!(profiles.len(), 4);
            let i = profile_at_point(&profiles, Vec2::new(10., 15.)).unwrap();
            assert!((profiles[i].area - 274.006_429_454_441_4).abs() < 1e-8);
        }
    }

    #[test]
    fn an_unresolved_pair_blocks_the_surrounding_pick_but_keeps_an_independent_disc() {
        let mut sk = crossing_splines(5.);
        let CurveKind::Spline { pts, .. } = &sk.curves[4].kind else { panic!("expected the first spline") };
        sk.points[pts[1]].pos.x = 7.0000001;
        let center = Vec2::new(1., 4.5);
        sk.add_circle(center, 0.1, None, None).unwrap();
        let profiles = find_profiles(&sk);
        assert!(profiles.iter().any(|p| p.area > 6000.));
        assert!(profile_at_point(&profiles, center).is_some());
        for x in [-20., 10.] {
            assert_eq!(profile_at_point(&profiles, Vec2::new(x, 15.)), None);
        }
    }

    #[test]
    fn a_lens_between_two_spline_crossings_is_not_a_chord_sliver() {
        let mut sk = Sketch::new();
        for (x, y) in [(1., 0.03), (2., 0.0285)] {
            let pts = [(0., 0.), (x, 0.), (2., y), (3., 0.)].map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).to_vec();
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        }
        let result = find_profiles_checked(&sk);
        // At equal x, t = s(1 + (1-s)²). The height difference changes
        // sign between s = 0.6 and 0.8, and again between 0.8 and 0.99.
        assert!(!result.incomplete);
        assert_eq!(result.profiles.len(), 3);
        if solidcraft_kernel::HAS_KERNEL {
            let q = Vec2::new(2.496, 0.0107);
            assert_eq!(result.profiles.iter().filter(|p| p.contains(q)).count(), 1);
        }
    }

    #[test]
    fn crossing_splines_keep_a_thin_lens_separate_from_the_cut() {
        let mut sk = crossing_splines(4.99);
        sk.add_circle(Vec2::new(-20., 0.), 1., None, None).unwrap();
        let result = find_profiles_checked(&sk);
        assert!(!result.incomplete);
        let profiles = &result.profiles;
        let i = profile_at_point(profiles, Vec2::new(10., 15.)).unwrap();
        // Integrate y dx on the upper branch. It changes at (t, s) =
        // (0.329590059925, 0.351108278755) and (0.993929637692, 0.993935729677).
        // Subtract the integral on the second cubic and the excess between the crossings.
        let expected = 300. - 25.5 - (0.515_132_164_700_24 - 0.050_999_990_040_99);
        assert!((profiles[i].area - expected).abs() < 1e-8);
        if solidcraft_kernel::HAS_KERNEL {
            // At t = 0.996 on the first cubic, its height is 0.00023856192.
            // At the same x the other cubic is above 0.00023872.
            let q = Vec2::new(19.927999872, 0.00023864);
            let mut hits = profiles.iter().filter(|p| p.contains(q));
            assert!(hits.next().unwrap().area < 1e-7);
            assert!(hits.next().is_none());
            for x in [-20.9995, -21.0005] {
                assert_eq!(profiles.iter().filter(|p| p.contains(Vec2::new(x, 0.))).count(), 1);
            }
        }
    }

    /// #12324: a fit spline ending on a closed fit spline between two of the samples its polyline
    /// takes, and bulging out of it, closes a region with it. The chords run up to the sampling
    /// tolerance inside the curve, so the bulge's ends, on the curve itself, ended short of them
    /// and the region was not found.
    #[test]
    fn a_spline_ending_on_a_spline_between_its_samples_closes_a_region() {
        let mut sk = Sketch::new();
        let ring = [(20.0, 0.0), (10.0, 17.0), (-10.0, 17.0), (-20.0, 0.0), (-10.0, -17.0), (10.0, -17.0)];
        let mut pts: Vec<usize> = ring.iter().map(|(x, y)| sk.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
        pts.push(pts[0]);
        let outline =
            sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, None).unwrap();
        let pieces = sk.exact_pieces(outline);
        assert!(pieces.len() >= 2, "{pieces:?}");
        // The point of a piece furthest out from the middle chord of its polyline.
        let off_chord = |seg: &Seg2| {
            let poly = seg.polyline(SAMPLE_TOL);
            let k = (poly.len() / 2).saturating_sub(1);
            let (p, q) = (poly[k], poly[k + 1]);
            let e = seg.point_at(seg.closest_param((p + q) * 0.5));
            let gap = (e - p).cross(q - p).abs() / p.dist(q);
            assert!(gap > 1e-4, "the end lies {gap} off the polyline, as in the report");
            e
        };
        let (start, end) = (off_chord(&pieces[0]), off_chord(&pieces[1]));
        // Bulging out past the fit point the two pieces share.
        let corner = pieces[0].end() * 1.15;
        let bulge: Vec<usize> = [start, corner, end].iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        let bulge = sk
            .add_curve(CurveKind::Spline { pts: bulge, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        islands_match_whole(&sk);
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 2, "the inside and the bulge: {profiles:?}");
        let (outline, bulge) = (sk.curves[outline].id.clone(), sk.curves[bulge].id.clone());
        let lens = profiles.iter().find(|p| p.outer_curves.contains(&bulge)).expect("the bulge closes a region");
        assert!(lens.outer_curves.contains(&outline), "{:?}", lens.outer_curves);
        let inside = profiles.iter().find(|p| !p.outer_curves.contains(&bulge)).unwrap();
        assert!(lens.area > 0.1 && lens.area < inside.area * 0.2, "{} of {}", lens.area, inside.area);
        assert!(lens.region.outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-6), "{:?}", lens.region.outer.segs);
    }

    /// #20555: a region whose end runs along a spline split in two and a copy of it 0.0004 mm
    /// away. The copies never cross, but their polylines do, so the loop changes curve many times
    /// along its end. A junction whose crossing was found (a chord of one copy against the exact
    /// other) moved its plain neighbour's end there; the exact run then gave up at its other end,
    /// which put its polyline back and left the loop open by 0.0077 mm: the extrusion failed with
    /// status 1001. The loop is closed, and its area is the drawing's: the end lies within the
    /// copies' 0.00044 mm apart plus the 0.001 mm chord tolerance of the copy that bounds it,
    /// over the region's 4 mm height, so within 0.006 mm2 of the area to the right of the copy.
    #[test]
    fn a_region_ending_on_two_near_copies_of_a_spline_is_a_closed_loop() {
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(10.0, -2.0006), Vec2::new(35.0, -2.0006), None, None, None).unwrap();
        sk.add_line(Vec2::new(10.0, 1.9994), Vec2::new(35.0, 1.9994), None, None, None).unwrap();
        sk.add_line(Vec2::new(35.0, -2.0006), Vec2::new(35.0, 1.9994), None, None, None).unwrap();
        // A cubic quarter of the arc r = 20 about the origin from y = -2 to 0, the half from 0 to
        // 2, and one cubic over the same arc about (0.0004, 0.0004), past both lines.
        let splines: [[(f64, f64); 4]; 3] = [
            [(19.89975, -2.0), (19.96654, -1.33543), (20.0, -0.66792), (20.0, 0.0)],
            [(20.0, 0.0), (20.0, 0.66792), (19.96654, 1.33543), (19.89975, 2.0)],
            [(19.8991, -2.01), (20.03515, -0.66338), (20.03416, 0.69358), (19.89613, 2.04)],
        ];
        for controls in splines {
            let pts = controls.into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        }
        let profiles = find_profiles(&sk);
        let region = profiles.iter().find(|p| p.contains(Vec2::new(30.0, 0.0))).expect("the region at (30, 0)");
        let segs = &region.region.outer.segs;
        for (a, b) in region.region.outer.joints() {
            assert!(a.end().dist(b.start()) < 1e-9, "the loop is open at {:?} by {:e}: {segs:?}", a.end(), a.end().dist(b.start()));
        }
        // The area between the lines right of the copy, x = 35 - X(t) integrated against Y'(t)
        // over the copy's cubic between the lines (Simpson's rule, 200 000 steps).
        let right_of_copy = 60.131_932_8;
        assert!((region.area - right_of_copy).abs() < 6e-3, "{} against {right_of_copy}", region.area);
    }

    /// #17462: a spline crossing a circle bounds both regions with its exact sub-curve up to the
    /// true crossings. The polyline pieces the circle splits lost their spline's tag, so each
    /// loop bridged from the last whole piece to the crossing with a straight chord, a sliver
    /// face on the extruded wall that a fillet along the spline then ran into.
    #[test]
    fn a_spline_crossing_a_circle_keeps_its_exact_curve_to_the_crossings() {
        let mut sk = Sketch::new();
        let circle = sk.add_circle(Vec2::new(0.0, 0.0), 5.0, None, None).unwrap();
        let controls = [(0.5, -8.0), (6.0, -3.0), (6.5, 3.5), (1.0, 8.0)];
        let pts = controls.into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let spline =
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        let (circle, spline) = (sk.curves[circle].id.clone(), sk.curves[spline].id.clone());
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 2, "the lens outside the spline and the rest of the disc: {profiles:?}");
        // Together they are the disc: neither loop takes more or less of the spline.
        let area: f64 = profiles.iter().map(|p| p.area).sum();
        assert!((area - 25.0 * std::f64::consts::PI).abs() < 1e-6, "{area}");
        for p in &profiles {
            assert!(p.outer_curves.contains(&circle) && p.outer_curves.contains(&spline), "{:?}", p.outer_curves);
            let segs = &p.region.outer.segs;
            assert!(!segs.iter().any(|s| matches!(s, Seg2::Line { .. })), "no chord stands in for the spline: {segs:?}");
            assert!(p.region.outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-9), "{segs:?}");
            for s in segs.iter().filter(|s| matches!(s, Seg2::Cubic { .. })) {
                for end in [s.start(), s.end()] {
                    assert!((end.len() - 5.0).abs() < 1e-9, "the spline's ends in the loop are its crossings: {end:?}");
                }
            }
        }
    }

    /// #20781: a line crossing a closed spline at a shallow angle (close to its flat top) found no
    /// true crossing within a hundredth of the chords' one, so both loops kept the spline's chords
    /// instead of the exact curve, and a cut along it came out as a run of planar slivers.
    #[test]
    fn a_line_crossing_a_spline_at_a_shallow_angle_keeps_the_exact_curve() {
        let mut sk = Sketch::new();
        let controls = (0..12)
            .map(|k| {
                let a = std::f64::consts::TAU * f64::from(k) / 12.0;
                sk.add_point(Vec2::new(30.0 * a.det_cos(), 10.0 * a.det_sin()), None).unwrap()
            })
            .collect();
        let spline = sk
            .add_curve(CurveKind::Spline { pts: controls, control: true, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        let top = sk.polyline(spline).iter().map(|p| p.y).fold(f64::MIN, f64::max);
        sk.add_line(Vec2::new(-40.0, top - 0.004), Vec2::new(40.0, top - 0.004), None, None, None).unwrap();
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 2, "the cap above the line and the rest of the hull: {profiles:?}");
        for p in &profiles {
            let segs = &p.region.outer.segs;
            let lines = segs.iter().filter(|s| matches!(s, Seg2::Line { .. })).count();
            assert_eq!(lines, 1, "only the cutting line is straight, no chord stands in for the spline: {segs:?}");
            assert!(p.region.outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-6), "{segs:?}");
        }
    }

    /// #17462: a split piece keeps its free-form tag, so a loop that enters a spline at a
    /// crossing inside its first piece and leaves it at one inside its last has as many
    /// pieces, in order, as the whole spline. It is still only the part between the crossings:
    /// the regions either side of a line cut close to the spline's ends add up to the uncut
    /// region.
    #[test]
    fn a_loop_between_crossings_in_a_splines_end_pieces_takes_only_the_part_between_them() {
        let lens = |cut: bool| {
            let mut sk = Sketch::new();
            let (a, b) = (sk.add_point(Vec2::new(0.0, 0.0), None).unwrap(), sk.add_point(Vec2::new(10.0, 0.0), None).unwrap());
            let (c, d) = (sk.add_point(Vec2::new(0.0, 6.0), None).unwrap(), sk.add_point(Vec2::new(10.0, 6.0), None).unwrap());
            sk.add_curve(
                CurveKind::Spline { pts: vec![a, c, d, b], control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() },
                None,
            )
            .unwrap();
            sk.add_line_pts(a, b, None).unwrap();
            if cut {
                // y = 0.1 meets the spline at t ~ 0.0056 and 0.9944, inside its first and last
                // polyline pieces (about 0.011 of t each): the arch above it is the spline from
                // the one crossing to the other, as many pieces in order as the whole spline.
                sk.add_line(Vec2::new(-1.0, 0.1), Vec2::new(11.0, 0.1), None, None, None).unwrap();
            }
            find_profiles(&sk)
        };
        let whole = lens(false);
        assert_eq!(whole.len(), 1, "{whole:?}");
        let cut = lens(true);
        assert_eq!(cut.len(), 2, "{cut:?}");
        let sum: f64 = cut.iter().map(|p| p.area).sum();
        assert!((sum - whole[0].area).abs() < 1e-9 * whole[0].area, "{sum} vs {}", whole[0].area);
    }

    /// #6896: past the edge limit, the old single search dropped profiles silently. The limit
    /// now holds per island, so many small islands are all found, and an island too large says
    /// so.
    #[test]
    fn profile_limit_holds_per_island_and_says_when_it_cuts_the_search_short() {
        let mut sk = Sketch::new();
        for k in 0..30 {
            let x = k as f64 * 20.0;
            rectangle(&mut sk, x, 0.0, x + 10.0, 10.0);
        }
        let whole = search(&sk, 50, false, false);
        assert!(whole.incomplete);
        assert!(whole.profiles.len() < 30);
        let split = search(&sk, 50, true, true);
        assert!(!split.incomplete);
        assert_eq!(split.profiles.len(), 30);
        assert_same(&split.profiles, &search(&sk, MAX_EDGES, false, false).profiles);
        // One island past the limit: reported.
        let mut big = Sketch::new();
        for k in 0..30 {
            let x = k as f64 * 10.0;
            rectangle(&mut big, x, 0.0, x + 10.0, 10.0);
        }
        assert!(search(&big, 50, true, true).incomplete);
        assert!(!find_profiles_checked(&big).incomplete);
    }

    /// #6896: moving one island's point changes only that island's fingerprint; the result from
    /// the cache is the one a fresh whole search finds.
    #[test]
    fn profiles_from_the_island_cache_follow_a_moved_point() {
        let mut sk = Sketch::new();
        text_into(&mut sk, "OB", Vec2::ZERO, 10.0);
        rectangle(&mut sk, 30.0, 0.0, 40.0, 10.0);
        let curves: Vec<usize> = (0..sk.curves.len()).collect();
        let before: Vec<u128> = islands(&sk, &curves).iter().map(|g| fingerprint(&sk, g, MAX_EDGES)).collect();
        assert_same(&find_profiles(&sk), &search(&sk, MAX_EDGES, false, false).profiles);
        let corner = sk.points.len() - 1;
        sk.points[corner].pos = Vec2::new(29.0, 11.0);
        let after: Vec<u128> = islands(&sk, &curves).iter().map(|g| fingerprint(&sk, g, MAX_EDGES)).collect();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.iter().zip(&after).filter(|(a, b)| a != b).count(), 1);
        assert_same(&find_profiles(&sk), &search(&sk, MAX_EDGES, false, false).profiles);
    }

    /// The profile under a point, from each profile's box and loops sampled once, is the one
    /// testing every region afresh found (the code before), over a sketch of text, circles in a
    /// plate, lines through them and arcs; asked twice, so the second answers from the samples.
    #[test]
    fn profile_at_point_from_the_sampled_loops_matches_the_regions() {
        let mut sk = Sketch::new();
        rectangle(&mut sk, -5.0, -5.0, 105.0, 85.0);
        text_into(&mut sk, "B8", Vec2::new(10.0, 62.0), 12.0);
        for i in 0..8 {
            for j in 0..5 {
                sk.add_circle(Vec2::new(8.0 + 12.0 * f64::from(i), 6.0 + 11.0 * f64::from(j)), 4.0, None, None).unwrap();
            }
        }
        for j in 0..3 {
            let y = 6.0 + 22.0 * f64::from(j);
            sk.add_line(Vec2::new(-5.0, y), Vec2::new(105.0, y), None, None, None).unwrap();
        }
        sk.add_arc(Vec2::new(80.0, 70.0), Vec2::new(90.0, 70.0), Vec2::new(70.0, 70.0), [None; 3], None).unwrap();
        sk.add_line(Vec2::new(70.0, 70.0), Vec2::new(90.0, 70.0), None, None, None).unwrap();
        let profiles = find_profiles(&sk);
        assert!(profiles.len() > 60, "{}", profiles.len());
        let old =
            |p: Vec2| profiles.iter().enumerate().filter(|(_, q)| q.region.contains(p)).min_by(|a, b| a.1.area.total_cmp(&b.1.area)).map(|(i, _)| i);
        let mut found = 0;
        for round in 0..2 {
            for j in 0..=91 {
                for i in 0..=127 {
                    let p = Vec2::new(-10.0 + 120.0 * f64::from(i) / 127.0, -10.0 + 100.0 * f64::from(j) / 91.0);
                    let want = old(p);
                    assert_eq!(profile_at_point(&profiles, p), want, "round {round} at {p:?}");
                    for q in &profiles {
                        assert_eq!(q.contains(p), q.region.contains(p));
                    }
                    found += usize::from(want.is_some());
                }
            }
        }
        assert!(found > 15_000, "{found}");
    }

    /// The box test before sampling, and the outline sampled once, answer exactly what testing
    /// every loop's polyline answers (`Region2Geom::contains`), on regions of every segment kind:
    /// a grid over and around each, points a hair outside its box and its own polyline corners.
    #[test]
    fn outline_and_hull_box_answer_as_the_polylines() {
        let square = |x: f64, y: f64, size: f64| {
            Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + size, y), Vec2::new(x + size, y + size), Vec2::new(x, y + size)])
        };
        let solid = |l: Loop2| Region2 { outer: l, holes: Vec::new() };
        let old = |r: &Region2, p: Vec2| r.outer.polyline(CONTAINS_TOL).contains(p) && !r.holes.iter().any(|h| h.polyline(CONTAINS_TOL).contains(p));
        let (a, b, c, d) = (Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0));
        let curvy = Loop2 {
            segs: vec![
                Seg2::Cubic { p0: a, p1: Vec2::new(10.0, -8.0), p2: Vec2::new(20.0, 8.0), p3: b },
                Seg2::Conic { a: b, apex: Vec2::new(40.0, 10.0), b: c, w: 0.7 },
                Seg2::Bezier {
                    n: 4,
                    p: [
                        c,
                        Vec2::new(22.0, 30.0),
                        Vec2::new(15.0, 12.0),
                        Vec2::new(8.0, 30.0),
                        d,
                        Vec2::ZERO,
                        Vec2::ZERO,
                        Vec2::ZERO,
                        Vec2::ZERO,
                        Vec2::ZERO,
                    ],
                },
                Seg2::Arc { center: Vec2::new(0.0, 10.0), radius: 10.0, start: std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
            ],
        };
        let mut holes: Vec<Loop2> = (0..5).map(|k| Loop2::circle(Vec2::new(4.0 + 5.0 * f64::from(k), 8.0), 1.5).reversed()).collect();
        holes.push(square(10.0, 13.0, 4.0).reversed());
        let regions = [
            Region2 { outer: curvy.clone(), holes },
            Region2 { outer: Loop2::circle(Vec2::new(-3.0, 2.0), 7.5), holes: vec![Loop2::circle(Vec2::new(-3.0, 2.0), 3.0).reversed()] },
            solid(Loop2 { segs: vec![Seg2::Conic { a, apex: Vec2::new(5.0, 9.0), b, w: -0.4 }, Seg2::Line { a: b, b: a }] }),
            solid(square(1e6, -1e6, 1e-3)),
            Region2::default(),
        ];
        assert!(hull_box(&regions[2].outer).is_none(), "a negative weight leaves the control triangle");
        let mut inside = 0;
        for r in &regions {
            let outline = RegionOutline::new(r);
            let hull = hull_box(&r.outer);
            let around = hull.unwrap_or_default();
            let (lo, hi) = (around.min - Vec2::new(5.0, 5.0), around.max + Vec2::new(5.0, 5.0));
            let mut points: Vec<Vec2> = Vec::new();
            for j in 0..=97 {
                for i in 0..=113 {
                    points.push(Vec2::new(lo.x + (hi.x - lo.x) * f64::from(i) / 113.0, lo.y + (hi.y - lo.y) * f64::from(j) / 97.0));
                }
            }
            for l in r.loops() {
                let ring = l.polyline(CONTAINS_TOL);
                let bounds = ring.bounds();
                for e in [0.0, 1e-12, 1e-6] {
                    points.extend([Vec2::new(bounds.min.x - e, bounds.center().y), Vec2::new(bounds.max.x + e, bounds.center().y)]);
                    points.extend([Vec2::new(bounds.center().x, bounds.min.y - e), Vec2::new(bounds.center().x, bounds.max.y + e)]);
                }
                points.extend(ring.iter().copied());
            }
            points.extend([Vec2::new(f64::NAN, 1.0), Vec2::new(1.0, f64::NAN), Vec2::new(f64::INFINITY, 1.0), Vec2::new(f64::NEG_INFINITY, 1.0)]);
            for p in points {
                let want = old(r, p);
                assert_eq!(r.contains(p), want, "Region2::contains at {p:?}");
                assert_eq!(outline.contains(p), want, "RegionOutline::contains at {p:?}");
                if hull.is_some_and(|h| clearly_excludes(&h, p)) {
                    assert!(!want, "clearly outside the box but inside at {p:?}");
                }
                inside += usize::from(want);
            }
        }
        assert!(inside > 3000, "{inside}");
    }

    /// A circle and an ellipse that touch at two points (the ellipse as wide as the circle and
    /// taller). The ellipse takes part as chords, which run within their tolerance of the circle on
    /// both sides of each touch and so crossed it twice a few hundredths apart, leaving four slivers
    /// of a few 1e-6 that the drawing does not have. The drawing has three regions: the circle and
    /// the two crescents between it and the ellipse.
    #[test]
    fn tangent_touches_of_a_chorded_curve_leave_no_slivers() {
        let mut sk = Sketch::new();
        let (r, a) = (3.1, 6.2);
        let o = Vec2::new(1.0, 2.0);
        sk.add_circle(o, r, None, Some("circle")).unwrap();
        let c = sk.add_point(o, None).unwrap();
        let m = sk.add_point(Vec2::new(o.x, o.y + a), None).unwrap();
        sk.add_curve(CurveKind::Ellipse { c, m, r }, Some("ellipse")).unwrap();
        let mut areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.region.area()).collect();
        areas.sort_by(f64::total_cmp);
        let pi = std::f64::consts::PI;
        assert_eq!(areas.len(), 3, "{areas:?}");
        // the circle is exact; the ellipse takes part as its fitted curve, so the two crescents
        // are equal and the three regions together hold to the ellipse's area within that fit
        assert!((areas[2] - pi * r * r).abs() < 1e-6, "{areas:?}");
        assert!((areas[0] - areas[1]).abs() < 1e-9, "{areas:?}");
        let ellipse = pi * r * a;
        assert!((areas.iter().sum::<f64>() - ellipse).abs() < 1e-3 * ellipse, "{areas:?}");
    }

    /// Loops along an ellipse hugged by its top's curvature circle keep the ellipse's exact curve.
    #[test]
    fn an_ellipse_hugged_by_its_top_curvature_circle_keeps_its_exact_curve() {
        let mut sk = Sketch::new();
        let c = sk.add_point(Vec2::new(0.0, 19.0), None).unwrap();
        let m = sk.add_point(Vec2::new(0.0, 33.0), None).unwrap();
        let e = sk.add_curve(CurveKind::Ellipse { c, m, r: 7.0 }, None).unwrap();
        sk.add_circle(Vec2::new(0.0, 29.5), 3.5, None, None).unwrap();
        sk.add_circle(Vec2::new(0.0, 19.0), 7.0, None, None).unwrap();
        sk.add_arc(
            Vec2::new(13.498971154260287, 29.333333333333037),
            Vec2::new(3.4997332622520654, 29.45679012345668),
            Vec2::new(5.5583998870771705, 23.25490196078415),
            [None; 3],
            None,
        )
        .unwrap();
        let e = sk.curves[e].id.clone();
        let along: Vec<Profile> = find_profiles(&sk).into_iter().filter(|p| p.outer_curves.contains(&e)).collect();
        assert!(along.len() >= 3, "{along:?}");
        for p in &along {
            let segs = &p.region.outer.segs;
            assert!(segs.iter().filter(|s| matches!(s, Seg2::Line { .. })).count() <= 2, "{segs:?}");
            assert!(p.region.outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-9), "{segs:?}");
        }
    }

    /// A closed contour with a micro-step between MERGE_TOL (1e-6) and the node-merge tolerance
    /// (1e-5) used to keep the collapsed step as a zero-length self-loop (`u == v`), which broke
    /// the half-edge face walk and dropped the entire profile.
    #[test]
    fn micro_step_between_merge_tol_and_node_tol_keeps_enclosing_profile() {
        for step in [2e-6, 5e-6, 8e-6] {
            let mut sk = Sketch::new();
            let pts = [
                Vec2::new(0.0, 0.0),
                Vec2::new(30.0, 0.0),
                Vec2::new(30.0, 30.0),
                Vec2::new(0.0, 30.0),
                Vec2::new(0.0, 16.0),
                Vec2::new(-step, 16.0),
                Vec2::new(-step, 14.0),
                Vec2::new(0.0, 14.0),
            ];
            let ids: Vec<usize> = pts.iter().map(|&p| sk.add_point(p, None).unwrap()).collect();
            for i in 0..ids.len() {
                sk.add_curve(CurveKind::Line { a: ids[i], b: ids[(i + 1) % ids.len()] }, None).unwrap();
            }
            let profiles = find_profiles(&sk);
            assert_eq!(profiles.len(), 1, "step {step}: expected 1 profile, got {}", profiles.len());
            assert!((profiles[0].area - 900.0).abs() < 1e-3, "step {step}: area={}", profiles[0].area);
            assert!(profiles[0].region.outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-9), "step {step}: open joint");
        }
    }

    /// Reference O(L^2) `assemble` matching the original nested-loop nesting logic verbatim.
    fn assemble_naive(sk: &Sketch, islands: &[Arc<Island>]) -> Vec<Profile> {
        let mut all: Vec<((usize, usize), &IslandLoop)> =
            islands.iter().enumerate().flat_map(|(k, island)| island.loops.iter().map(move |l| ((k, l.comp), l))).collect();
        all.sort_by_key(|(_, l)| l.key);
        let loops: Vec<(&Loop2, &Vec<String>, (usize, usize), &Option<Vec<String>>)> =
            all.iter().map(|(c, l)| (&l.lp, &l.ids, *c, &l.complete)).collect();
        let areas: Vec<f64> = all.iter().map(|(_, l)| l.area).collect();
        let boxes: Vec<solidcraft_geom::Aabb2> = all.iter().map(|(_, l)| l.bounds).collect();
        let inside_box = |j: usize, p: Vec2| boxes.get(j).is_some_and(|b| b.contains(p));
        let mut parent_of: Vec<Option<usize>> = vec![None; loops.len()];
        for (i, (li, _, ci, _)) in loops.iter().enumerate() {
            let probe = li.segs.first().map(Seg2::mid).unwrap_or_default();
            let ai = areas[i];
            let mut best: Option<(f64, usize)> = None;
            for (j, (lj, _, cj, _)) in loops.iter().enumerate() {
                let aj = areas[j];
                if i == j || ci == cj || aj <= ai || !inside_box(j, probe) || best.is_some_and(|(ba, _)| aj >= ba) {
                    continue;
                }
                if lj.contains(probe) {
                    best = Some((aj, j));
                }
            }
            parent_of[i] = best.map(|(_, j)| j);
        }
        let mut kids_of: Vec<Vec<usize>> = vec![Vec::new(); loops.len()];
        for (k, p) in parent_of.iter().enumerate() {
            if let Some(p) = p {
                kids_of[*p].push(k);
            }
        }
        for kids in &mut kids_of {
            if kids.len() > 1 {
                *kids = without_repeated_loops(kids, |k| loops.get(k).map(|(l, ..)| *l), |k| areas[k]);
            }
        }
        let out: Vec<Profile> = loops
            .iter()
            .enumerate()
            .map(|(i, (l, ids, _, complete_outer))| {
                let kids = &kids_of[i];
                let holes: Vec<Loop2> = kids.iter().map(|&k| loops[k].0.ccw().reversed()).collect();
                let hole_curves: Vec<Vec<String>> = kids.iter().map(|&k| loops[k].1.clone()).collect();
                let region = Region2 { outer: l.ccw(), holes };
                let area = region.area();
                let centroid = region.centroid();
                let mut complete_holes = kids.iter().map(|&k| loops[k].3.clone()).collect::<Option<Vec<_>>>();
                if let Some(holes) = &mut complete_holes {
                    holes.sort();
                }
                Profile {
                    region,
                    outer_curves: (*ids).clone(),
                    outer_alternates: all[i].1.alternates.clone(),
                    split_from: all[i].1.split_from.clone(),
                    hole_curves,
                    outer_seg_sources: Vec::new(),
                    hole_seg_sources: Vec::new(),
                    area,
                    centroid,
                    complete_outer: (*complete_outer).clone(),
                    complete_holes,
                    hull: OnceLock::new(),
                    outline: OnceLock::new(),
                    exact_loops: Vec::new(),
                    outer_edges: Vec::new(),
                    joined_to_parent: false,
                    unresolved_boundary: false,
                }
            })
            .collect();
        let index: std::collections::HashMap<&str, usize> = sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        let first_curve = |p: &Profile| p.outer_curves.iter().filter_map(|id| index.get(id.as_str()).copied()).min().unwrap_or(usize::MAX);
        let mut keyed: Vec<(usize, Profile)> = out.into_iter().map(|p| (first_curve(&p), p)).collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.area.total_cmp(&a.1.area)));
        keyed.into_iter().map(|x| x.1).collect()
    }

    /// Reference O(N^2) `without_repeats` matching the original linear scan verbatim.
    fn without_repeats_naive(regions: &[Region2]) -> Vec<Region2> {
        const MAX_COMPARED: usize = 5000;
        if regions.len() < 2 || regions.len() > MAX_COMPARED {
            return regions.to_vec();
        }
        let keys: Vec<(f64, Vec2, f64)> =
            regions.iter().map(|r| (r.outer.signed_area().abs(), r.outer.centroid(), r.outer.segs.iter().map(Seg2::length).sum::<f64>())).collect();
        let mut kept: Vec<usize> = Vec::new();
        for (i, r) in regions.iter().enumerate() {
            let (area, centroid, size) = keys[i];
            let tol = 1e-7 * (1.0 + size);
            let repeat = kept.iter().any(|&k| {
                let (a, c, _) = keys[k];
                (a - area).abs() <= tol * (1.0 + size) && c.dist(centroid) <= tol && same_region(r, &regions[k], tol)
            });
            if !repeat {
                kept.push(i);
            }
        }
        kept.iter().map(|&i| regions[i].clone()).collect()
    }

    /// Reference O(S^2) `merge_regions` matching the original linear scans verbatim.
    fn merge_regions_naive(regions: &[Region2]) -> Vec<Region2> {
        let distinct = without_repeats_naive(regions);
        let regions = distinct.as_slice();
        let tol = ENDPOINT_JOIN_TOL;
        let mut segs: Vec<Seg2> = Vec::new();
        let mut loop_ids: Vec<usize> = Vec::new();
        let mut next_loop_id = 0usize;
        for r in regions {
            let outer = r.outer.ccw().segs;
            loop_ids.extend(std::iter::repeat_n(next_loop_id, outer.len()));
            segs.extend(outer);
            next_loop_id += 1;
            for h in &r.holes {
                let hole = h.ccw().reversed().segs;
                loop_ids.extend(std::iter::repeat_n(next_loop_id, hole.len()));
                segs.extend(hole);
                next_loop_id += 1;
            }
        }
        if segs.len() > MAX_EDGES {
            return regions.to_vec();
        }
        let mut alive = vec![true; segs.len()];
        let mut shared = false;
        for (end_tol, distinct_loops_only) in [(MERGE_TOL, false), (tol, true)] {
            for (i, a) in segs.iter().enumerate() {
                if !alive[i] {
                    continue;
                }
                for (j, b) in segs.iter().enumerate().skip(i + 1) {
                    if alive[j] && (!distinct_loops_only || loop_ids[i] != loop_ids[j]) && same_seg(a, &b.reversed(), end_tol, MERGE_TOL) {
                        alive[i] = false;
                        alive[j] = false;
                        shared = true;
                        break;
                    }
                }
            }
        }
        if !shared {
            return regions.to_vec();
        }
        let ends: Vec<Vec2> = segs.iter().zip(&alive).filter(|(_, a)| !**a).flat_map(|(s, _)| [s.start(), s.end()]).collect();
        let rejoin = |s: &Seg2, t: &Seg2| match (*s, *t) {
            (Seg2::Line { a, b }, Seg2::Line { a: b2, b: c }) => {
                b.dist(b2) <= MERGE_TOL
                    && ends.iter().any(|e| e.dist(b) <= tol)
                    && (b - a).normalized().zip((c - b).normalized()).is_some_and(|(u, v)| u.dot(v) > 1.0 - 1e-12)
            }
            _ => false,
        };
        let rest: Vec<Seg2> = segs.iter().zip(&alive).filter(|(_, a)| **a).map(|(s, _)| *s).collect();
        let mut used = vec![false; rest.len()];
        let mut loops: Vec<Loop2> = Vec::new();
        for start in 0..rest.len() {
            if used[start] {
                continue;
            }
            let mut lp: Vec<Seg2> = Vec::new();
            let mut cur = start;
            let mut corner: Option<Vec2> = None;
            for _ in 0..=rest.len() {
                used[cur] = true;
                let seg = corner.map_or(rest[cur], |p| started_at(rest[cur], p));
                lp.push(seg);
                let end = seg.end();
                let close_dist = end.dist(rest[start].start());
                let best_next_dist = (0..rest.len()).filter(|&k| !used[k]).map(|k| rest[k].start().dist(end)).fold(f64::INFINITY, f64::min);
                if close_dist <= tol && lp.len() > 1 && (close_dist <= MERGE_TOL || close_dist <= best_next_dist + MERGE_TOL) {
                    if let Some(first) = lp.first_mut() {
                        *first = started_at(*first, end);
                    }
                    break;
                }
                corner = Some(end);
                let next_tol = (best_next_dist + MERGE_TOL).min(tol);
                let leaving = (0..rest.len()).filter(|&k| !used[k] && rest[k].start().dist(end) <= next_tol).map(|k| (rest[k], k));
                match first_turn((-seg.end_tangent()).angle(), curvature(&seg.reversed()), chord(&seg), leaving) {
                    Some(k) => cur = k,
                    None => break,
                }
            }
            let is_single_line = lp.len() == 1 && matches!(lp.first(), Some(Seg2::Line { .. }));
            if !lp.is_empty() && !is_single_line && lp.first().zip(lp.last()).is_some_and(|(f, l)| l.end().dist(f.start()) <= tol) {
                let lp = Loop2 { segs: rejoined(lp, &rejoin) };
                if area_about_start(&lp.segs).abs() > 1e-9 {
                    loops.push(lp);
                }
            }
        }
        let outers: Vec<&Loop2> = loops.iter().filter(|l| l.signed_area() > 0.0).collect();
        let holes: Vec<&Loop2> = loops.iter().filter(|l| l.signed_area() < 0.0).collect();
        let mut out: Vec<Region2> = outers.iter().map(|o| Region2 { outer: (*o).clone(), holes: Vec::new() }).collect();
        for h in holes {
            let probe = h.segs.first().map(Seg2::mid).unwrap_or_default();
            let best = out.iter_mut().filter(|r| r.outer.contains(probe)).min_by(|a, b| a.outer.signed_area().total_cmp(&b.outer.signed_area()));
            if let Some(r) = best {
                r.holes.push(h.clone());
            }
        }
        if out.is_empty() { regions.to_vec() } else { out }
    }

    fn assert_same_regions(got: &[Region2], want: &[Region2]) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(serde_json::to_string(g).unwrap(), serde_json::to_string(w).unwrap());
        }
    }

    fn rect_loop(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
        Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)])
    }

    /// `assemble()`'s x-interval sweep and cached loop polylines match the naive nested loop
    /// bit-for-bit on a 40x40 (1,600-hole) nested plate, multi-level nesting, equal-area ties,
    /// and non-finite area fallback.
    #[test]
    fn assemble_sweep_matches_naive_on_40x40_nested_plate_and_equal_area_ties() {
        let mut sk = Sketch::new();
        let mut islands: Vec<Arc<Island>> = Vec::new();
        let mut curve_seq = 0usize;
        let mut push_loop = |sk: &mut Sketch, lp: Loop2, kind: u8, comp: usize| -> String {
            let id = format!("c{curve_seq}");
            let idx = sk.add_circle(Vec2::new(curve_seq as f64, 0.0), 1.0, None, Some(&id)).unwrap();
            let cid = sk.curves[idx].id.clone();
            let key = (kind, idx, 0);
            islands.push(Arc::new(Island {
                loops: vec![IslandLoop::new(lp, vec![cid.clone()], comp, Some(vec![cid.clone()]), key, false)],
                incomplete: false,
                whole: true,
                ..Island::default()
            }));
            curve_seq += 1;
            cid
        };

        // Outer plate enclosing a 40x40 grid of 1,600 holes (alternating squares and circles).
        let plate_id = push_loop(&mut sk, rect_loop(0.0, 0.0, 400.0, 400.0), 1, 0);
        let mut inner_parent_id = String::new();
        for row in 0..40_u32 {
            for col in 0..40_u32 {
                let cx = 5.0 + 10.0 * f64::from(col);
                let cy = 5.0 + 10.0 * f64::from(row);
                let lp = if (row + col) % 2 == 0 {
                    // Slight size jitter on some cells, exact repeats on others.
                    let half = 3.0 + if col % 4 == 0 { 0.0 } else { 0.01 * f64::from(col % 4) };
                    rect_loop(cx - half, cy - half, cx + half, cy + half)
                } else {
                    Loop2::circle(Vec2::new(cx, cy), 3.0)
                };
                let id = push_loop(&mut sk, lp, if (row + col) % 2 == 0 { 1 } else { 0 }, 0);
                if row == 10 && col == 10 {
                    inner_parent_id = id;
                }
            }
        }
        // Multi-level nested island inside hole (10, 10) at (105, 105).
        let nested_id = push_loop(&mut sk, rect_loop(104.0, 104.0, 106.0, 106.0), 1, 0);

        // Equal-area tie case: two distinct-component 30x20 rectangles (exact area 600) both
        // containing a 4x4 square inside their overlap. The smaller loop index must win.
        let tie_first_id = push_loop(&mut sk, rect_loop(420.0, 0.0, 450.0, 20.0), 1, 0);
        let tie_second_id = push_loop(&mut sk, rect_loop(430.0, 0.0, 460.0, 20.0), 1, 0);
        let tie_child_id = push_loop(&mut sk, rect_loop(438.0, 8.0, 442.0, 12.0), 1, 0);

        let got = assemble(&sk, &islands);
        let want = assemble_naive(&sk, &islands);
        assert_same(&got, &want);

        let plate = got.iter().find(|p| p.outer_curves == [plate_id.clone()]).expect("outer plate");
        assert_eq!(plate.hole_curves.len(), 1600);
        let inner_parent = got.iter().find(|p| p.outer_curves == [inner_parent_id.clone()]).expect("nested hole parent");
        assert_eq!(inner_parent.hole_curves, vec![vec![nested_id]]);
        let tie_first = got.iter().find(|p| p.outer_curves == [tie_first_id.clone()]).expect("first tie container");
        let tie_second = got.iter().find(|p| p.outer_curves == [tie_second_id.clone()]).expect("second tie container");
        assert_eq!(tie_first.hole_curves, vec![vec![tie_child_id]]);
        assert!(tie_second.hole_curves.is_empty());

        // Non-finite area fallback path matches naive too.
        let mut with_nan = islands.clone();
        let mut nan_loop = IslandLoop::new(rect_loop(500.0, 0.0, 510.0, 10.0), vec!["nan".into()], 0, None, (1, curve_seq, 0), false);
        nan_loop.area = f64::NAN;
        with_nan.push(Arc::new(Island { loops: vec![nan_loop], incomplete: false, whole: true, ..Island::default() }));
        assert_same(&assemble(&sk, &with_nan), &assemble_naive(&sk, &with_nan));
    }

    /// `merge_regions()` and `without_repeats()` match their naive O(N^2)/O(S^2) references
    /// bit-for-bit on a 30x30 adjacent grid union, 1,000 disjoint regions with duplicates, and
    /// hole-nesting with tangent-split shared edges.
    #[test]
    fn merge_regions_and_without_repeats_match_naive_on_grid_disjoint_holes_and_duplicates() {
        let solid = |l: Loop2| Region2 { outer: l, holes: Vec::new() };

        // 1. 30x30 adjacent grid union (900 unit squares -> 1 rejoined 30x30 square).
        let mut grid_regions: Vec<Region2> = Vec::with_capacity(900);
        for row in 0..30_u32 {
            for col in 0..30_u32 {
                let (x, y) = (f64::from(col), f64::from(row));
                grid_regions.push(solid(rect_loop(x, y, x + 1.0, y + 1.0)));
            }
        }
        let merged_grid = merge_regions(&grid_regions);
        let naive_grid = merge_regions_naive(&grid_regions);
        assert_same_regions(&merged_grid, &naive_grid);
        assert_eq!(merged_grid.len(), 1);
        assert_eq!(merged_grid[0].outer.segs.len(), 4);
        assert!((merged_grid[0].area() - 900.0).abs() < 1e-9);

        // 2. 1,000 disjoint regions + 50 exact and segment-rotated duplicates.
        let mut disjoint_with_dups: Vec<Region2> = Vec::with_capacity(1050);
        for k in 0..1000_u32 {
            let x = f64::from(k) * 5.0;
            // Mix varying areas and repeated areas at different positions.
            let size = 1.0 + 0.01 * f64::from(k % 250);
            let r = solid(rect_loop(x, 0.0, x + size, size));
            disjoint_with_dups.push(r.clone());
            if k % 20 == 0 {
                let mut rotated = r.outer.segs.clone();
                rotated.rotate_left(2);
                disjoint_with_dups.push(Region2 { outer: Loop2 { segs: rotated }, holes: Vec::new() });
            }
        }
        let got_unique = without_repeats(&disjoint_with_dups);
        let want_unique = without_repeats_naive(&disjoint_with_dups);
        assert_same_regions(&got_unique, &want_unique);
        assert_eq!(got_unique.len(), 1000);
        assert_same_regions(&merge_regions(&disjoint_with_dups), &merge_regions_naive(&disjoint_with_dups));

        // 3. Hole-nesting + duplicates + tangent-split shared edges within ENDPOINT_JOIN_TOL.
        let mut mixed: Vec<Region2> = Vec::new();
        // 4x4 ring of unit squares around a 2x2 central cavity [1, 3] x [1, 3].
        for row in 0..4_u32 {
            for col in 0..4_u32 {
                if (1..=2).contains(&row) && (1..=2).contains(&col) {
                    continue;
                }
                let (x, y) = (f64::from(col), f64::from(row));
                mixed.push(solid(rect_loop(x, y, x + 1.0, y + 1.0)));
            }
        }
        // Duplicate of a ring cell with rotated segments.
        let mut dup_segs = rect_loop(0.0, 0.0, 1.0, 1.0).segs;
        dup_segs.rotate_left(1);
        mixed.push(solid(Loop2 { segs: dup_segs }));
        // Inner island inside the 2x2 cavity, itself having a circular hole.
        mixed.push(Region2 { outer: rect_loop(1.2, 1.2, 2.8, 2.8), holes: vec![Loop2::circle(Vec2::new(2.0, 2.0), 0.4).reversed()] });
        // Outer enclosing frame with a hole that contains the entire 4x4 ring.
        mixed.push(Region2 { outer: rect_loop(-2.0, -2.0, 6.0, 6.0), holes: vec![rect_loop(-1.0, -1.0, 5.0, 5.0).reversed()] });
        // Two adjacent squares with a 5e-5 mm corner split along the shared carrier (Pass 2).
        let eps = 5e-5;
        mixed.push(solid(rect_loop(10.0, 0.0, 15.0, 5.0)));
        mixed.push(solid(Loop2::polygon(&[Vec2::new(15.0, eps), Vec2::new(20.0, 0.0), Vec2::new(20.0, 5.0), Vec2::new(15.0, 5.0 - eps)])));

        let got_mixed = merge_regions(&mixed);
        let want_mixed = merge_regions_naive(&mixed);
        assert_same_regions(&got_mixed, &want_mixed);
        // Expected: outer frame (with 1 hole), merged 4x4 ring (with 2x2 hole), inner island (with
        // circular hole), and merged 10x5 rectangle.
        assert_eq!(got_mixed.len(), 4);
        assert_eq!(got_mixed.iter().filter(|r| r.holes.len() == 1).count(), 3);
    }

    /// A circle drawn twice at one place is one region far from the origin too (#5543): the two
    /// copies start at different angles, and their centres, summed about the origin, lost their
    /// digits there and came out further apart than a repeat may be, so both were kept.
    #[test]
    fn a_circle_drawn_twice_far_from_the_origin_is_one_region() {
        for far in [0.0, 1e3, 1e6, 1e7] {
            let centre = Vec2::new(far, 0.7 * far);
            let solid = |l: Loop2| Region2 { outer: l, holes: Vec::new() };
            let twice = [solid(Loop2::circle(centre, 5.0)), solid(Loop2::circle_from(centre, 5.0, 1.0))];
            let merged = merge_regions(&twice);
            assert_eq!(merged.len(), 1, "{far}: {} regions", merged.len());
            assert!((merged[0].area() - 25.0 * std::f64::consts::PI).abs() < 1e-6, "{far}: area {}", merged[0].area());
        }
    }

    /// The stand-in of tangency-labs/solidcore#3448 drawn directly: a ring (circles of radius 124
    /// and 120) and 40 teeth, each a 6 x 30 rectangle from radius 90 to 120 turned by j/40 of a
    /// turn, whose outer side touches the inner circle at its middle. Merged with the ring, every
    /// tooth stays a region of its own beside it (the two touch only at points), the naive
    /// reference turns the same way at the touching corner, and the areas are the closed forms: a
    /// sliver between the side and the circle over a half side of 3 is
    /// s = 3 * 120 - (1.5 * sqrt(120² - 9) + 120²/2 * asin(3/120)), the ring the annulus less 80
    /// of them, a tooth its rectangle less two. Before, the round-off of the side's and the arc's
    /// equal tangents chose the turn at that corner, and a tooth could merge with the ring into
    /// one loop through the touching points.
    #[test]
    fn a_ring_and_each_tooth_touching_it_at_points_merge_into_two_regions() {
        let mut sk = Sketch::new();
        sk.add_circle(Vec2::ZERO, 124.0, None, None).unwrap();
        sk.add_circle(Vec2::ZERO, 120.0, None, None).unwrap();
        for j in 0..40_u32 {
            let (sin, cos) = (TAU * f64::from(j) / 40.0).det_sin_cos();
            let p = |x: f64, y: f64| Vec2::new(x * cos - y * sin, x * sin + y * cos);
            let c = [p(-3.0, 90.0), p(3.0, 90.0), p(3.0, 120.0), p(-3.0, 120.0)];
            for i in 0..4 {
                sk.add_line(c[i], c[(i + 1) % 4], None, None, None).unwrap();
            }
        }
        let sliver = 3.0 * 120.0 - (1.5 * (120.0f64 * 120.0 - 9.0).sqrt() + 7200.0 * (3.0f64 / 120.0).det_asin());
        let ring_area = std::f64::consts::PI * (124.0 * 124.0 - 120.0 * 120.0) - 80.0 * sliver;
        let tooth_area = 180.0 - 2.0 * sliver;
        // The areas are sums of exact segment terms, a few hundred roundings of numbers below
        // 50,000 mm²; one sliver more or less is 2e-4 of a tooth and 1.2e-5 of the ring.
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b;
        let ps = find_profiles(&sk);
        let with_area = |a: f64| ps.iter().filter(|p| near(p.area, a)).collect::<Vec<_>>();
        let (ring, teeth) = (with_area(ring_area), with_area(tooth_area));
        assert_eq!((ring.len(), teeth.len(), with_area(sliver).len()), (1, 40, 80), "{:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        for (j, tooth) in teeth.iter().enumerate() {
            let pair = [ring[0].region.clone(), tooth.region.clone()];
            let merged = merge_regions(&pair);
            assert_same_regions(&merged, &merge_regions_naive(&pair));
            let mut got: Vec<(usize, f64)> = merged.iter().map(|r| (r.holes.len(), r.area())).collect();
            got.sort_by(|a, b| a.1.total_cmp(&b.1));
            assert_eq!(got.len(), 2, "tooth {j}: {got:?}");
            assert_eq!((got[0].0, got[1].0), (0, 1), "tooth {j}: {got:?}");
            assert!(near(got[0].1, tooth_area) && near(got[1].1, ring_area), "tooth {j}: {got:?}");
        }
    }

    /// #25609: a line crossing a fit-point spline between two fit points splits the spline's
    /// cubic for the lens region while the outer region spans the unbroken cubic. Merging both
    /// regions splits the partially overlapping cubic so the shared stretch cancels cleanly and
    /// leaves one closed loop with no partially coincident edges.
    #[test]
    fn merging_regions_split_across_a_fit_spline_between_fit_points_cancels_the_shared_stretch() {
        let mut sk = Sketch::new();
        let fit_pts = [(-6.0, 1.0), (0.0, 0.0), (10.0, 3.0), (20.0, 4.5), (30.0, 3.0), (39.0, 0.5), (41.0, -0.5), (44.0, -2.0)];
        let pts: Vec<usize> = fit_pts.into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        let outline = [(44.0, -2.0), (49.0, -2.0), (49.0, 20.0), (-11.0, 20.0), (-6.0, 1.0)];
        for w in outline.windows(2) {
            sk.add_line(Vec2::new(w[0].0, w[0].1), Vec2::new(w[1].0, w[1].1), None, None, None).unwrap();
        }
        sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(41.0, 0.0), None, None, None).unwrap();

        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 2, "expected lens + upper region: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        let expected_area = ps[0].area + ps[1].area;
        let merged = merge_regions(&[ps[0].region.clone(), ps[1].region.clone()]);
        assert_eq!(merged.len(), 1, "merged into one region: {merged:?}");
        assert!(merged[0].holes.is_empty(), "{merged:?}");
        assert!((merged[0].area() - expected_area).abs() < 1e-6, "got {}, expected {expected_area}", merged[0].area());
        let segs = &merged[0].outer.segs;
        assert!(merged[0].outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-6), "{segs:?}");
        // No pair of segments in the merged loop may partially overlap along the same curve.
        for (i, a) in segs.iter().enumerate() {
            for b in segs.iter().skip(i + 1) {
                assert!(
                    !same_seg(a, b, ENDPOINT_JOIN_TOL, MERGE_TOL)
                        && !same_seg(a, &b.reversed(), ENDPOINT_JOIN_TOL, MERGE_TOL)
                        && partial_overlap(*a, *b, ENDPOINT_JOIN_TOL, MERGE_TOL).is_none()
                        && partial_overlap(*a, b.reversed(), ENDPOINT_JOIN_TOL, MERGE_TOL).is_none(),
                    "overlapping edges left in merged loop: {a:?} vs {b:?}"
                );
            }
        }
    }

    /// Merging two regions whose shared boundary is an interior sub-stretch of one cubic
    /// (double crossing inside one cubic) or a staggered overlap cancels only the shared stretch.
    #[test]
    fn merging_regions_cancels_interior_and_staggered_partial_cubic_overlaps() {
        // Case A: a line crosses a single cubic twice (interior sub-cubic shared between lens and lower region).
        let mut sk = Sketch::new();
        let ctrl = [(0.0, 0.0), (10.0, 12.0), (30.0, 12.0), (40.0, 0.0)];
        let pts: Vec<usize> = ctrl.into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), None, None, None).unwrap();
        sk.add_line(Vec2::new(0.0, 5.0), Vec2::new(40.0, 5.0), None, None, None).unwrap();
        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 2, "{:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        let merged = merge_regions(&[ps[0].region.clone(), ps[1].region.clone()]);
        assert_eq!(merged.len(), 1);
        assert!((merged[0].area() - (ps[0].area + ps[1].area)).abs() < 1e-6);
        assert!(merged[0].outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-6));

        // Case B: staggered overlap along one cubic: top region runs [0..0.7], bottom region runs [1..0.3].
        let c = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(10.0, 4.0), p2: Vec2::new(20.0, 4.0), p3: Vec2::new(30.0, 0.0) };
        let top_seg = exact_part(c, 0.0, 0.7);
        let bot_seg = exact_part(c, 0.3, 1.0).reversed();
        let top = Region2 {
            outer: Loop2 {
                segs: vec![
                    top_seg,
                    Seg2::Line { a: top_seg.end(), b: Vec2::new(top_seg.end().x, 10.0) },
                    Seg2::Line { a: Vec2::new(top_seg.end().x, 10.0), b: Vec2::new(0.0, 10.0) },
                    Seg2::Line { a: Vec2::new(0.0, 10.0), b: top_seg.start() },
                ],
            },
            holes: Vec::new(),
        };
        let bot = Region2 {
            outer: Loop2 {
                segs: vec![
                    bot_seg,
                    Seg2::Line { a: bot_seg.end(), b: Vec2::new(bot_seg.end().x, -10.0) },
                    Seg2::Line { a: Vec2::new(bot_seg.end().x, -10.0), b: Vec2::new(30.0, -10.0) },
                    Seg2::Line { a: Vec2::new(30.0, -10.0), b: bot_seg.start() },
                ],
            },
            holes: Vec::new(),
        };
        let want_area = top.area() + bot.area();
        let merged = merge_regions(&[top, bot]);
        assert_eq!(merged.len(), 1, "{merged:?}");
        assert!((merged[0].area() - want_area).abs() < 1e-6, "got {}, want {want_area}", merged[0].area());
        assert!(merged[0].outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-6));

        // Case C: a degree-8 Bézier that meets a straight cubic at t = 0, 0.25, 0.5, 0.75, 1 but
        // bulges past MERGE_TOL between those parameters must NOT be treated as a partial overlap.
        let straight = Seg2::Cubic { p0: Vec2::new(-100.0, 0.0), p1: Vec2::new(0.0, 0.0), p2: Vec2::new(100.0, 0.0), p3: Vec2::new(200.0, 0.0) };
        let mono = [0.0, 9.0 / 10240.0, -33.0 / 2560.0, 149.0 / 2560.0, -35.0 / 256.0, 23.0 / 128.0, -11.0 / 80.0, 3.0 / 50.0, -1.0 / 100.0];
        let binom = |n: usize, k: usize| -> f64 {
            let mut r = 1.0;
            for i in 0..k {
                r = r * (n - i) as f64 / (i + 1) as f64;
            }
            r
        };
        let mut pts = Vec::with_capacity(9);
        for i in 0..=8 {
            let mut y = 0.0;
            for (j, &a_j) in mono.iter().enumerate().take(i + 1) {
                y += a_j * binom(i, j) / binom(8, j);
            }
            pts.push(Vec2::new(100.0 * (i as f64 / 8.0), y));
        }
        let wavy = solidcraft_geom::bezier(&pts).unwrap();
        assert!(wavy.point_at(0.125).y.abs() > 5.0 * MERGE_TOL, "bulge at 0.125: {:?}", wavy.point_at(0.125));
        assert!(partial_overlap(straight, wavy.reversed(), ENDPOINT_JOIN_TOL, MERGE_TOL).is_none());
    }

    /// #11924: the reporter's sketch: a circle and an arc drawn almost on it (its centre 1.4 micron
    /// off) split the profiles beside them into halves, with slivers a micron wide between the
    /// circle and the arc. The two halves picked take those slivers along; together they cover
    /// what the circle's half and the slivers do. A region of ordinary width is never taken.
    #[test]
    fn hairline_slivers_between_picked_regions_are_taken_along() {
        let sk: Sketch = serde_json::from_str(r#"{"constraints":[{"c":0,"id":"k6","param":"d43","type":"diameter","value":1.5},{"c":1,"id":"k10","param":"d41","text":[0.7198819140348505,0.8702222874704866],"type":"diameter","value":1.5},{"id":"k11","l":2,"type":"horizontal"},{"id":"k12","l":4,"type":"horizontal"},{"id":"k13","l":3,"type":"vertical"},{"id":"k14","l":5,"type":"vertical"},{"id":"k15","l":6,"p":7,"type":"midpoint"},{"id":"k16","l":2,"param":"d42","type":"length","value":5.0},{"id":"k19","l":8,"type":"vertical"},{"id":"k20","l":8,"param":"d44","type":"length","value":1.0},{"c":0,"id":"k21","p":10,"type":"point_on_curve"},{"c":9,"id":"k22","p":10,"type":"point_on_curve"},{"c":1,"id":"k23","p":12,"type":"point_on_curve"},{"c":10,"id":"k24","p":12,"type":"point_on_curve"}],"counters":{"a":2,"c":2,"k":24,"l":11,"p":7},"curves":[{"c":1,"construction":false,"id":"c1","r":0.75,"type":"circle"},{"c":2,"construction":false,"id":"c2","r":0.75,"type":"circle"},{"a":3,"b":4,"construction":false,"id":"l4","type":"line"},{"a":4,"b":5,"construction":false,"id":"l5","type":"line"},{"a":5,"b":6,"construction":false,"id":"l6","type":"line"},{"a":6,"b":3,"construction":false,"id":"l7","type":"line"},{"a":3,"b":5,"construction":true,"id":"l8","type":"line"},{"a":4,"b":6,"construction":true,"id":"l9","type":"line"},{"a":8,"b":9,"construction":false,"id":"l11","type":"line"},{"a":3,"b":6,"c":11,"construction":false,"id":"a1","reversed":true,"type":"arc"},{"a":5,"b":4,"c":13,"construction":false,"id":"a2","type":"arc"}],"points":[{"fixed":true,"id":"origin","pos":[0.0,0.0]},{"fixed":false,"id":"c1.center","pos":[32.45,7.698628719231746]},{"fixed":false,"id":"c2.center","pos":[37.45,7.698628719231746]},{"fixed":false,"id":"p1","pos":[32.45,6.95]},{"fixed":false,"id":"p2","pos":[37.45,6.95]},{"fixed":false,"id":"p3","pos":[37.45,8.447257438463492]},{"fixed":false,"id":"p4","pos":[32.45,8.447257438463492]},{"fixed":false,"id":"p5","pos":[34.95,7.698628719231746]},{"fixed":false,"id":"l11.start","pos":[34.95,5.95]},{"fixed":false,"id":"l11.end","pos":[34.95,6.95]},{"fixed":false,"id":"p6","pos":[33.19982864156647,7.682597241240228]},{"fixed":false,"id":"a1.center","pos":[32.451370340253256,7.6986287192317295]},{"fixed":false,"id":"p7","pos":[36.7006805684385,7.6666851833544944]},{"fixed":false,"id":"a2.center","pos":[37.44862872851365,7.69862871923171]}]}"#).unwrap();
        let all: Vec<Region2> = find_profiles(&sk).into_iter().map(|p| p.region).collect();
        assert_eq!(all.len(), 15);
        let near = |r: &Region2, x: f64| (r.centroid().x - x).abs() < 1e-3 && (r.area() - 0.883).abs() < 1e-3;
        let halves: Vec<Region2> = [37.768, 37.132].iter().map(|&x| all.iter().find(|r| near(r, x)).unwrap().clone()).collect();
        let with = with_slivers_between(&all, &halves);
        let slivers = &with[2..];
        assert!(!slivers.is_empty() && slivers.iter().all(|r| r.area() < 1e-3), "{:?}", slivers.iter().map(Region2::area).collect::<Vec<_>>());
        let merged = merge_regions(&with);
        assert_eq!(merged.len(), 1);
        let picked: f64 = with.iter().map(Region2::area).sum();
        assert!((merged[0].area() - picked).abs() < 1e-9, "{} {picked}", merged[0].area());
        // Picked again, a sliver is not added twice, and a pick of everything adds nothing.
        assert_eq!(with_slivers_between(&all, &with).len(), with.len());
        assert_eq!(with_slivers_between(&all, &all).len(), all.len());
        // The 0.88 mm² halves are no slivers: picking one sliver takes neither along.
        let one = [slivers[0].clone()];
        assert!(with_slivers_between(&all, &one).iter().all(|r| r.area() < 1e-3));
    }

    /// #40959: an outline of splines drawn twice, up to 0.008 mm apart, is one large area with
    /// hairline slivers around it. Those are left out and the large area stays, whatever else is
    /// picked; slivers picked alone stay too.
    #[test]
    fn hairline_slivers_around_an_outline_drawn_twice_are_left_out() {
        let first = [
            [(82.141, 1.852), (81.338, 6.917), (62.487, 19.376), (55.079, 19.641)],
            [(55.079, 19.641), (47.672, 19.906), (32.094, 10.338), (33.161, 3.607)],
            [(33.161, 3.607), (34.228, -3.124), (54.494, -17.897), (61.068, -18.132)],
            [(61.068, -18.132), (67.643, -18.367), (82.944, -3.212), (82.141, 1.852)],
        ];
        let second = [
            [(82.14, 1.861), (81.34, 6.919), (62.484, 19.373), (55.085, 19.643)],
            [(55.085, 19.643), (52.419, 19.738), (48.71, 18.572), (45.103, 16.717)],
            [(45.103, 16.717), (38.635, 13.404), (32.478, 7.917), (33.158, 3.606)],
            [(33.158, 3.606), (33.574, 1.001), (36.852, -2.808), (41.109, -6.508)],
            [(41.109, -6.508), (47.85, -12.376), (57.031, -17.991), (61.063, -18.138)],
            [(61.063, -18.138), (67.649, -18.37), (82.937, -3.207), (82.14, 1.861)],
        ];
        let mut sk = Sketch::new();
        for controls in first.iter().chain(&second) {
            let pts = controls.iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        }
        let mut picked: Vec<Region2> = find_profiles(&sk).into_iter().map(|p| p.region).collect();
        let areas = |rs: &[Region2]| rs.iter().map(Region2::area).collect::<Vec<f64>>();
        assert!(picked.len() > 1, "{:?}", areas(&picked));
        let large = picked.iter().map(Region2::area).fold(0.0, f64::max);
        assert!(large > 1200.0, "{:?}", areas(&picked));
        assert_eq!(areas(&without_slivers_beside(&picked)), [large]);
        // A strip 0.02 mm wide is no hairline.
        let strip = [(0.0, 0.0), (10.0, 0.0), (10.0, 0.02), (0.0, 0.02)].map(|(x, y)| Vec2::new(x, y));
        picked.push(Region2 { outer: Loop2::polygon(&strip), holes: Vec::new() });
        assert_eq!(without_slivers_beside(&picked).len(), 2);
        let slivers: Vec<Region2> = picked.iter().filter(|r| is_hairline(r)).cloned().collect();
        assert_eq!(without_slivers_beside(&slivers).len(), slivers.len());
    }

    /// A hairline strip between two squares stays, as they would be that far apart without it. One
    /// along the outside of a square goes.
    #[test]
    fn a_hairline_strip_between_two_picked_squares_is_not_left_out() {
        let strip = |x0: f64, x1: f64| {
            let corners = [(x0, 0.0), (x1, 0.0), (x1, 10.0), (x0, 10.0)].map(|(x, y)| Vec2::new(x, y));
            Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }
        };
        let picked = [strip(0.0, 10.0), strip(10.0, 10.002), strip(10.002, 20.0), strip(20.0, 20.003)];
        let left = without_slivers_beside(&picked);
        assert_eq!(left.len(), 3);
        assert_eq!(merge_regions(&left).len(), 1);
        let area: f64 = left.iter().map(Region2::area).sum();
        assert!((area - 200.0).abs() < 1e-9, "{area}");
    }

    /// Which hairline strips are left out hangs on what they touch, not on the order they were
    /// picked in: two side by side along a square both go, between two squares both stay. A strip
    /// stays, too, that joins two squares only along a part of its length, or that touches nothing.
    #[test]
    fn hairline_strips_are_left_out_by_what_they_touch_in_any_order() {
        let rect = |[x0, x1]: [f64; 2], [y0, y1]: [f64; 2]| {
            let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Vec2::new(x, y));
            Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }
        };
        let square = rect([0.0, 10.0], [0.0, 10.0]);
        let strips = [rect([10.0, 10.002], [0.0, 10.0]), rect([10.002, 10.004], [0.0, 10.0])];
        let beyond = rect([10.004, 20.0], [0.0, 10.0]);
        let sorted = |rs: &[Region2]| {
            let mut out: Vec<f64> = rs.iter().map(Region2::area).collect();
            out.sort_by(f64::total_cmp);
            out
        };
        let check = |picked: &[Region2], kept: &[Region2]| {
            for turn in 0..picked.len() {
                let mut order = picked.to_vec();
                order.rotate_left(turn);
                assert_eq!(sorted(&without_slivers_beside(&order)), sorted(kept), "turned by {turn}");
                order.reverse();
                assert_eq!(sorted(&without_slivers_beside(&order)), sorted(kept), "reversed after {turn}");
            }
        };
        let [near, far] = strips;
        check(&[square.clone(), near.clone(), far.clone()], std::slice::from_ref(&square));
        let all = [square.clone(), near.clone(), far.clone(), beyond];
        check(&all, &all);
        // two squares that overlap over nine of the strip's nineteen millimetres
        let all = [square.clone(), rect([10.002, 20.002], [9.0, 19.0]), rect([10.0, 10.002], [0.0, 19.0])];
        check(&all, &all);
        let all = [square.clone(), rect([10.002, 20.002], [1.0, 9.0]), near.clone()];
        check(&all, &all);
        // apart, however near its box comes
        let all = [square.clone(), rect([100.0, 110.0], [0.0, 0.002])];
        check(&all, &all);
        let all = [square.clone(), rect([10.003, 10.005], [0.0, 10.0])];
        check(&all, &all);
        // touching at a corner, and only through another strip
        let corner = rect([10.0, 20.0], [10.0, 10.002]);
        check(&[square.clone(), corner.clone(), rect([20.0, 30.0], [10.002, 10.004])], std::slice::from_ref(&square));
        // round a corner of the square, on one side of it only
        check(&[square.clone(), near, rect([0.0, 10.002], [10.0, 10.002])], std::slice::from_ref(&square));
    }

    fn text_counters_naive(sk: &Sketch, profiles: &[Profile]) -> Vec<bool> {
        let index: std::collections::HashMap<&str, usize> = sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        let text_only: Vec<bool> = profiles
            .iter()
            .map(|p| !p.outer_curves.is_empty() && p.outer_curves.iter().all(|id| index.get(id.as_str()).is_some_and(|ci| sk.is_text_curve(*ci))))
            .collect();
        if !text_only.iter().any(|t| *t) {
            return vec![false; profiles.len()];
        }
        let polys: Vec<Ring<Vec2>> = profiles.iter().map(|p| p.region.outer.polyline(1e-3)).collect();
        let boxes: Vec<solidcraft_geom::Aabb2> = polys.iter().map(|pl| pl.bounds()).collect();
        let areas: Vec<f64> = profiles.iter().map(|p| p.region.outer.signed_area().abs()).collect();
        (0..profiles.len())
            .map(|i| {
                if !text_only[i] {
                    return false;
                }
                let Some(probe) = profiles[i].region.outer.segs.first().map(Seg2::mid) else { return false };
                let ai = areas[i];
                let depth = (0..profiles.len())
                    .filter(|&j| j != i && text_only[j] && areas[j] > ai && boxes[j].contains(probe) && polys[j].contains(probe))
                    .count();
                depth % 2 == 1
            })
            .collect()
    }

    fn add_text_geom(sk: &mut Sketch, geom: &[crate::LinkGeom]) {
        let source = crate::LinkSource::Text {
            text: "O".into(),
            at: Vec2::ZERO,
            height: 10.0,
            angle: 0.0,
            font: None,
            color: None,
            style: Default::default(),
            exprs: Default::default(),
        };
        sk.add_link(crate::LinkKind::Text, source, geom).unwrap();
    }

    fn prune_dangling_edges_naive(n: usize, edges: &[Edge], alive: &mut [bool]) -> Vec<usize> {
        loop {
            let mut deg = vec![0usize; n];
            for (e, a) in edges.iter().zip(alive.iter()) {
                if *a {
                    deg[e.u] += 1;
                    deg[e.v] += 1;
                }
            }
            let mut changed = false;
            for (e, a) in edges.iter().zip(alive.iter_mut()) {
                if *a && (deg[e.u] < 2 || deg[e.v] < 2) {
                    *a = false;
                    changed = true;
                }
            }
            if !changed {
                return deg;
            }
        }
    }

    #[test]
    fn text_counters_sweep_matches_naive_on_nested_rings_islands_and_mixed_profiles() {
        // 0 and 1 text profiles (early-return path).
        let mut sk_small = Sketch::new();
        assert_eq!(text_counters(&sk_small, &[]), Vec::<bool>::new());
        add_text_geom(&mut sk_small, &[crate::LinkGeom::Circle(Vec2::ZERO, 5.0)]);
        let small_profiles = find_profiles(&sk_small);
        assert_eq!(small_profiles.len(), 1);
        assert_eq!(text_counters(&sk_small, &small_profiles), text_counters_naive(&sk_small, &small_profiles));
        assert_eq!(text_counters(&sk_small, &small_profiles), [false]);

        // Nested rings + islands + sibling counters + same-X disjoint-Y rings + mixed normal profiles.
        let mut sk = Sketch::new();
        // Group 1: concentric rings at (0, 0) — text r=20 (d0), normal r=17, text r=14 (d1), text r=8 (d2), text r=3 (d3).
        add_text_geom(
            &mut sk,
            &[
                crate::LinkGeom::Circle(Vec2::ZERO, 20.0),
                crate::LinkGeom::Circle(Vec2::ZERO, 14.0),
                crate::LinkGeom::Circle(Vec2::ZERO, 8.0),
                crate::LinkGeom::Circle(Vec2::ZERO, 3.0),
            ],
        );
        sk.add_circle(Vec2::ZERO, 17.0, None, None).unwrap();

        // Group 2: outer text box [30, 50] x [-12, 12] with two sibling circular counters.
        add_text_geom(
            &mut sk,
            &[
                crate::LinkGeom::Line(Vec2::new(30.0, -12.0), Vec2::new(50.0, -12.0)),
                crate::LinkGeom::Line(Vec2::new(50.0, -12.0), Vec2::new(50.0, 12.0)),
                crate::LinkGeom::Line(Vec2::new(50.0, 12.0), Vec2::new(30.0, 12.0)),
                crate::LinkGeom::Line(Vec2::new(30.0, 12.0), Vec2::new(30.0, -12.0)),
                crate::LinkGeom::Circle(Vec2::new(40.0, 5.0), 3.0),
                crate::LinkGeom::Circle(Vec2::new(40.0, -5.0), 3.0),
            ],
        );

        // Group 3: text ring overlapping Group 2 in X but disjoint in Y.
        add_text_geom(&mut sk, &[crate::LinkGeom::Circle(Vec2::new(40.0, 30.0), 6.0), crate::LinkGeom::Circle(Vec2::new(40.0, 30.0), 3.0)]);

        // Group 4: large normal rectangle enclosing Groups 1..3 (must not change text parity).
        rectangle(&mut sk, -30.0, -30.0, 100.0, 50.0);

        // Group 5: mixed-boundary square (2 text lines + 2 normal lines) enclosing a text circle.
        add_text_geom(
            &mut sk,
            &[
                crate::LinkGeom::Line(Vec2::new(-50.0, 0.0), Vec2::new(-40.0, 0.0)),
                crate::LinkGeom::Line(Vec2::new(-40.0, 0.0), Vec2::new(-40.0, 10.0)),
                crate::LinkGeom::Circle(Vec2::new(-45.0, 5.0), 2.0),
            ],
        );
        sk.add_line(Vec2::new(-40.0, 10.0), Vec2::new(-50.0, 10.0), None, None, None).unwrap();
        sk.add_line(Vec2::new(-50.0, 10.0), Vec2::new(-50.0, 0.0), None, None, None).unwrap();

        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 13);
        let got = text_counters(&sk, &profiles);
        let want = text_counters_naive(&sk, &profiles);
        assert_eq!(got, want);
        assert_eq!(got.iter().filter(|&&c| c).count(), 5);
        assert_eq!(without_text_counters(&sk, profiles.clone()).len(), 8);

        // Equal-area tie: duplicating a depth-1 counter must not count itself or its clone.
        let counter_idx = got.iter().position(|&c| c).unwrap();
        let mut with_tie = profiles.clone();
        with_tie.push(profiles[counter_idx].clone());
        let got_tie = text_counters(&sk, &with_tie);
        assert_eq!(got_tie, text_counters_naive(&sk, &with_tie));
        assert!(got_tie[counter_idx]);
        assert!(*got_tie.last().unwrap());
    }

    #[test]
    fn kahn_peel_and_curve_end_index_match_naive_on_chains_self_loops_and_multi_edges() {
        let mk_edge = |u: usize, v: usize| Edge {
            seg: Seg2::Line { a: Vec2::ZERO, b: Vec2::new(1.0, 0.0) },
            u,
            v,
            id: String::new(),
            tag: None,
            coverage: None,
            analytic: true,
            cut: false,
            curve: 0,
            param_range: None,
        };
        let check_peel = |n: usize, edges: &[Edge], init_alive: &[bool]| {
            let mut got_alive = init_alive.to_vec();
            let mut want_alive = init_alive.to_vec();
            let got_deg = prune_dangling_edges(n, edges, &mut got_alive);
            let want_deg = prune_dangling_edges_naive(n, edges, &mut want_alive);
            assert_eq!(got_alive, want_alive);
            assert_eq!(got_deg, want_deg);
            (got_alive, got_deg)
        };

        // 1. Pure 50-segment open chain: everything peels away.
        let chain: Vec<Edge> = (0..50).map(|i| mk_edge(i, i + 1)).collect();
        let (alive, deg) = check_peel(51, &chain, &[true; 50]);
        assert!(alive.iter().all(|&a| !a));
        assert!(deg.iter().all(|&d| d == 0));

        // 2. Triangle + 20-edge dangling tail + branching tree.
        let mut tree_edges = vec![mk_edge(0, 1), mk_edge(1, 2), mk_edge(2, 0)];
        let mut prev = 0;
        for next in 3..23 {
            tree_edges.push(mk_edge(prev, next));
            prev = next;
        }
        tree_edges.extend([mk_edge(10, 23), mk_edge(23, 24), mk_edge(10, 25)]);
        let tree_init = vec![true; tree_edges.len()];
        let (alive, deg) = check_peel(26, &tree_edges, &tree_init);
        assert_eq!(alive.iter().filter(|&&a| a).count(), 3);
        assert_eq!(&deg[..3], &[2, 2, 2]);
        assert!(deg[3..].iter().all(|&d| d == 0));

        // 3. Self-loops (alone, with dangling tail, double self-loop, and dead self-loop + tail).
        let self_edges = [
            mk_edge(0, 0), // survives (deg 2)
            mk_edge(1, 1), // survives (deg 2 after tail peels)
            mk_edge(1, 2), // peels
            mk_edge(2, 3), // peels
            mk_edge(4, 4), // survives (deg 4)
            mk_edge(4, 4), // survives
            mk_edge(4, 5), // peels
            mk_edge(6, 6), // starts dead
            mk_edge(6, 7), // peels because (6, 6) is dead
        ];
        let self_init = [true, true, true, true, true, true, true, false, true];
        let (alive, deg) = check_peel(8, &self_edges, &self_init);
        assert_eq!(alive, [true, true, false, false, true, true, false, false, false]);
        assert_eq!(deg, [2, 2, 0, 0, 4, 0, 0, 0]);

        // 4. Multi-edges (alone, with tails on both ends, and with one dead copy).
        let multi_edges = [
            mk_edge(0, 1), // survives
            mk_edge(0, 1), // survives
            mk_edge(0, 2), // peels
            mk_edge(1, 3), // peels
            mk_edge(4, 5), // survives initially, peels because twin starts dead
            mk_edge(4, 5), // starts dead
        ];
        let multi_init = [true, true, true, true, true, false];
        let (alive, deg) = check_peel(6, &multi_edges, &multi_init);
        assert_eq!(alive, [true, true, false, false, false, false]);
        assert_eq!(deg, [2, 2, 0, 0, 0, 0]);

        // 5. CurveEndIndex linear (<= 16) and gridded (> 16) paths vs exact scan.
        let tol = MERGE_TOL * 10.0;
        let small_ends: Vec<Vec2> = (0..10_i32).map(|i| Vec2::new(f64::from(i) * 0.5, -f64::from(i) * 0.25)).collect();
        let small_idx = CurveEndIndex::new(&small_ends, tol);
        let large_ends: Vec<Vec2> = (0..64_i32)
            .map(|i| {
                let x = (f64::from(i) - 32.0) * 1.5;
                let y = f64::from(i % 8) * tol * 10.0 - 0.001;
                Vec2::new(x, y)
            })
            .collect();
        let large_idx = CurveEndIndex::new(&large_ends, tol);
        for (ends, idx) in [(&small_ends, &small_idx), (&large_ends, &large_idx)] {
            for &e in ends {
                for offset in [
                    Vec2::ZERO,
                    Vec2::new(tol * 0.9, 0.0),
                    Vec2::new(0.0, -tol * 0.9),
                    Vec2::new(tol * 0.6, tol * 0.6),
                    Vec2::new(tol * 1.1, 0.0),
                    Vec2::new(0.0, tol * 1.1),
                    Vec2::new(tol * 3.0, -tol * 3.0),
                ] {
                    let q = e + offset;
                    assert_eq!(idx.contains(q), ends.iter().any(|p| p.dist(q) <= tol), "mismatch at {q:?}");
                }
            }
            assert!(!idx.contains(Vec2::new(f64::NAN, 0.0)));
            assert!(!idx.contains(Vec2::new(f64::INFINITY, 0.0)));
        }

        // 6. End-to-end sketches: rectangle + dangling chains (> 16 curve ends), self-loop circle, and multi-edge lens.
        let mut sk_rect = Sketch::new();
        rectangle(&mut sk_rect, 0.0, 0.0, 10.0, 10.0);
        for k in 0..30_u32 {
            let p0 = Vec2::new(10.0 + f64::from(k), if k.is_multiple_of(2) { 0.0 } else { 1.0 });
            let p1 = Vec2::new(10.0 + f64::from(k + 1), if (k + 1).is_multiple_of(2) { 0.0 } else { 1.0 });
            sk_rect.add_line(p0, p1, None, None, None).unwrap();
        }
        for k in 0..20_u32 {
            let p0 = Vec2::new(f64::from(k), 25.0);
            let p1 = Vec2::new(f64::from(k + 1), 26.0);
            sk_rect.add_line(p0, p1, None, None, None).unwrap();
        }
        let rect_ps = find_profiles(&sk_rect);
        assert_eq!(rect_ps.len(), 1);
        assert!((rect_ps[0].area - 100.0).abs() < 1e-9);

        // Self-loop: circle cut at one point by a dangling chain.
        let mut sk_loop = Sketch::new();
        sk_loop.add_circle(Vec2::ZERO, 5.0, None, Some("c1")).unwrap();
        sk_loop.add_line(Vec2::new(5.0, 0.0), Vec2::new(10.0, 0.0), None, None, None).unwrap();
        sk_loop.add_line(Vec2::new(10.0, 0.0), Vec2::new(15.0, 2.0), None, None, None).unwrap();
        let loop_ps = find_profiles(&sk_loop);
        assert_eq!(loop_ps.len(), 1);
        assert!((loop_ps[0].area - 25.0 * std::f64::consts::PI).abs() < 1e-6);
        assert!(loop_ps[0].whole_curve_boundaries().is_some());

        // Multi-edge: two semicircle arcs sharing endpoints + dangling tail.
        let mut sk_multi = Sketch::new();
        sk_multi.add_arc(Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0), [None, None, None], None).unwrap();
        sk_multi.add_arc(Vec2::ZERO, Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), [None, None, None], None).unwrap();
        sk_multi.add_line(Vec2::new(1.0, 0.0), Vec2::new(3.0, 0.0), None, None, None).unwrap();
        sk_multi.add_line(Vec2::new(3.0, 0.0), Vec2::new(5.0, 1.0), None, None, None).unwrap();
        let multi_ps = find_profiles(&sk_multi);
        assert_eq!(multi_ps.len(), 1);
        assert!((multi_ps[0].area - std::f64::consts::PI).abs() < 1e-6);
    }

    #[test]
    #[ignore]
    fn perf_stress_text_counters_and_open_chain() {
        // (A) 1,500 text-tagged rings/counters (750 outer circles + 750 inner counters in a 30x25 grid).
        let mut sk_text = Sketch::new();
        for row in 0..25_u32 {
            let mut row_geom = Vec::with_capacity(60);
            for col in 0..30_u32 {
                let c = Vec2::new(f64::from(col) * 10.0, f64::from(row) * 10.0);
                row_geom.push(crate::LinkGeom::Circle(c, 4.0));
                row_geom.push(crate::LinkGeom::Circle(c, 2.0));
            }
            add_text_geom(&mut sk_text, &row_geom);
        }
        let text_profiles = find_profiles(&sk_text);
        assert_eq!(text_profiles.len(), 1500);
        let t_a = std::time::Instant::now();
        let counters = text_counters(&sk_text, &text_profiles);
        let elapsed_a_ms = t_a.elapsed().as_secs_f64() * 1e3;
        assert_eq!(counters.iter().filter(|&&c| c).count(), 750);

        // (B) Closed rectangle + 2,000-segment open chain attached to a corner.
        let mut sk_chain = Sketch::new();
        rectangle(&mut sk_chain, 0.0, 0.0, 10.0, 10.0);
        for k in 0..2000_u32 {
            let p0 = Vec2::new(10.0 + f64::from(k), if k.is_multiple_of(2) { 0.0 } else { 1.0 });
            let p1 = Vec2::new(10.0 + f64::from(k + 1), if (k + 1).is_multiple_of(2) { 0.0 } else { 1.0 });
            sk_chain.add_line(p0, p1, None, None, None).unwrap();
        }
        let t_b = std::time::Instant::now();
        let chain_profiles = find_profiles(&sk_chain);
        let elapsed_b_ms = t_b.elapsed().as_secs_f64() * 1e3;
        assert_eq!(chain_profiles.len(), 1);
        assert!((chain_profiles[0].area - 100.0).abs() < 1e-6);

        println!(
            "perf_stress_text_counters_and_open_chain: A(1500 text rings/counters)={elapsed_a_ms:.2} ms, B(rect + 2000-seg open chain)={elapsed_b_ms:.2} ms"
        );
    }

    /// #28648: `without_repeated_loops` compares only loops whose boxes meet, with the same result.
    mod repeated_loops_sweep {
        use super::*;

        /// The scan before #28648: every earlier loop of nearly equal area, nearest first. A kid
        /// past `loops` has no loop.
        fn old(kids: &[usize], loops: &[Loop2], areas: &[f64], calls: &mut usize) -> Vec<usize> {
            let mut by_area = kids.to_vec();
            by_area.sort_by(|&a, &b| areas[a].total_cmp(&areas[b]));
            let mut dropped = HashSet::new();
            for (n, &k) in by_area.iter().enumerate() {
                let Some(lk) = loops.get(k) else { continue };
                let size: f64 = lk.segs.iter().map(Seg2::length).sum();
                let tol = 1e-7 * (1.0 + size);
                for &j in by_area[..n].iter().rev().take_while(|&&j| (areas[k] - areas[j]).abs() <= tol * (1.0 + size)) {
                    if dropped.contains(&j) {
                        continue;
                    }
                    let Some(lj) = loops.get(j) else { continue };
                    let one = |l: &Loop2| Region2 { outer: l.ccw(), holes: Vec::new() };
                    *calls += 1;
                    if same_region(&one(lk), &one(lj), tol) {
                        dropped.insert(k.max(j));
                        break;
                    }
                }
            }
            kids.iter().copied().filter(|k| !dropped.contains(k)).collect()
        }

        /// The kids kept now and the old scan's, with the `same_region` calls of each.
        fn both(kids: &[usize], loops: &[Loop2], areas: &[f64]) -> ((Vec<usize>, usize), (Vec<usize>, usize)) {
            REPEATED_LOOP_CHECKS.with(|c| c.set(0));
            let got = without_repeated_loops(kids, |k| loops.get(k), |k| areas[k]);
            let mut calls = 0;
            let want = old(kids, loops, areas, &mut calls);
            ((got, REPEATED_LOOP_CHECKS.with(std::cell::Cell::get)), (want, calls))
        }

        fn areas_of(loops: &[Loop2]) -> Vec<f64> {
            loops.iter().map(|l| l.signed_area().abs()).collect()
        }

        /// A loop of each kind of segment, about 4 wide, its corner at `at`. The Bézier's unused
        /// control points stay at the origin.
        fn shape(kind: u64, at: Vec2) -> Loop2 {
            let p = |x: f64, y: f64| at + Vec2::new(x, y);
            let base = Seg2::Line { a: p(0.0, 0.0), b: p(4.0, 0.0) };
            match kind {
                0 => rect_loop(at.x, at.y, at.x + 4.0, at.y + 4.0),
                1 => Loop2::circle(p(2.0, 2.0), 2.0),
                2 => Loop2 { segs: vec![base, Seg2::Cubic { p0: p(4.0, 0.0), p1: p(5.0, 3.0), p2: p(-1.0, 3.0), p3: p(0.0, 0.0) }] },
                3 => Loop2 { segs: vec![base, Seg2::Conic { a: p(4.0, 0.0), apex: p(2.0, 3.0), b: p(0.0, 0.0), w: 0.7 }] },
                _ => {
                    let mut c = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
                    c[..5].copy_from_slice(&[p(4.0, 0.0), p(5.0, 2.0), p(2.0, 4.0), p(-1.0, 2.0), p(0.0, 0.0)]);
                    Loop2 { segs: vec![base, Seg2::Bezier { n: 4, p: c }] }
                }
            }
        }

        /// Random copies (fixed seed) of the five shapes on a 3 x 3 grid: the same, reversed or
        /// started at another segment, moved by 0, 1/2, 1, just over 1 or 2 tolerances, in a
        /// shuffled order with a kid that has no loop.
        #[test]
        fn random_copies_keep_the_same_kids_as_the_old_scan() {
            let mut s = 28648u64;
            let mut next = |m: u64| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (s >> 33) % m
            };
            let (mut kept, mut dropped) = (0, 0);
            for _ in 0..200 {
                let mut loops = Vec::new();
                for _ in 0..2 + next(30) {
                    let kind = next(5);
                    let at = Vec2::new(10.0 * next(3) as f64, 10.0 * next(3) as f64);
                    let tol = 1e-7 * (1.0 + shape(kind, at).segs.iter().map(Seg2::length).sum::<f64>());
                    let by = [0.0, 0.5, 1.0, 1.0 + 1e-9, 2.0][next(5) as usize] * tol;
                    let mut l = shape(kind, at + Vec2::new(by, 0.0));
                    match next(3) {
                        1 => l = l.reversed(),
                        2 => l.segs.rotate_left(1),
                        _ => {}
                    }
                    loops.push(l);
                }
                let mut areas = areas_of(&loops);
                areas.push(areas[0]);
                let mut kids: Vec<usize> = (0..areas.len()).collect();
                for i in (1..kids.len()).rev() {
                    kids.swap(i, next(i as u64 + 1) as usize);
                }
                let (got, want) = both(&kids, &loops, &areas);
                assert_eq!(got.0, want.0, "{loops:?}");
                assert!(got.1 <= want.1);
                kept += got.0.len();
                dropped += kids.len() - got.0.len();
            }
            assert!(kept > 0 && dropped > 0, "{kept} kept, {dropped} dropped");
        }

        /// Copies at exactly the tolerance, three copies, empty and zero-size loops, points not
        /// finite or huge, a conic of negative weight, an arc of negative radius, areas not finite.
        #[test]
        fn edge_cases_keep_the_same_kids_as_the_old_scan() {
            let sq = |x: f64| rect_loop(x, 0.0, x + 4.0, 4.0);
            let tol = 1e-7 * 17.0;
            let tri = |a: Vec2| Loop2::polygon(&[a, Vec2::X, Vec2::Y]);
            let line = Seg2::Line { a: Vec2::ZERO, b: Vec2::X };
            let conic = |w: f64| Loop2 { segs: vec![line, Seg2::Conic { a: Vec2::X, apex: Vec2::Y, b: Vec2::ZERO, w }] };
            let arc = |r: f64| Loop2 { segs: vec![Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: r, start: 0.0, sweep: TAU }] };
            let cases: Vec<(Vec<Loop2>, Option<Vec<f64>>)> = vec![
                (vec![sq(0.0), sq(tol), sq(tol * (1.0 + 1e-9)), sq(2.0 * tol), sq(0.0), sq(0.0)], None),
                (vec![Loop2::default(), Loop2::default(), sq(0.0), Loop2::default()], Some(vec![0.0; 4])),
                (vec![Loop2::polygon(&[Vec2::ZERO; 3]), Loop2::polygon(&[Vec2::ZERO; 3]), sq(0.0)], None),
                (vec![tri(Vec2::new(f64::NAN, 0.0)), tri(Vec2::new(f64::NAN, 0.0)), tri(Vec2::ZERO), tri(Vec2::ZERO)], Some(vec![0.5; 4])),
                (vec![tri(Vec2::new(f64::INFINITY, 0.0)), tri(Vec2::ZERO), tri(Vec2::new(f64::INFINITY, 0.0))], Some(vec![0.5; 3])),
                (vec![rect_loop(1e300, 0.0, 1.0000001e300, 1.0), rect_loop(1e300, 0.0, 1.0000001e300, 1.0), sq(0.0)], None),
                (vec![rect_loop(1e300, 0.0, 1.0000001e300, 1.0), rect_loop(1e300, 0.0, 1.0000001e300, 1.0), sq(0.0)], Some(vec![16.0; 3])),
                (vec![conic(-0.5), conic(-0.5), conic(0.5), conic(0.5)], Some(vec![0.25; 4])),
                (vec![arc(-2.0), arc(2.0), arc(-2.0), arc(f64::NAN), arc(f64::NAN)], Some(vec![12.0; 5])),
                (vec![sq(0.0), sq(0.0), sq(10.0), sq(0.0), sq(0.0)], Some(vec![f64::NAN, 16.0, f64::INFINITY, 16.0, -f64::NAN])),
                (vec![sq(0.0), sq(0.0), sq(0.0)], Some(vec![f64::INFINITY, f64::INFINITY, 16.0])),
            ];
            for (loops, areas) in cases {
                let mut areas = areas.unwrap_or_else(|| areas_of(&loops));
                areas.push(areas[0]);
                let kids: Vec<usize> = (0..areas.len()).collect();
                let (got, want) = both(&kids, &loops, &areas);
                assert_eq!(got.0, want.0, "{loops:?} {areas:?}");
                let mut back = kids.clone();
                back.reverse();
                let (got, want) = both(&back, &loops, &areas);
                assert_eq!(got.0, want.0, "{loops:?} {areas:?} reversed");
            }
        }

        /// 900 equal circles on a 30 x 30 grid and three drawn again reversed: the old scan
        /// compared every pair, now only each copy with its own circle is compared.
        #[test]
        fn a_grid_of_equal_holes_compares_only_the_copies() {
            let at = |i: u32| Vec2::new(10.0 * f64::from(i % 30), 10.0 * f64::from(i / 30));
            let mut loops: Vec<Loop2> = (0..900_u32).map(|i| Loop2::circle(at(i), 2.0)).collect();
            for i in [0, 450, 899] {
                loops.push(loops[i].reversed());
            }
            let areas = areas_of(&loops);
            let kids: Vec<usize> = (0..loops.len()).collect();
            let (got, want) = both(&kids, &loops, &areas);
            assert_eq!(got.0, want.0);
            assert_eq!(got.0, (0..900).collect::<Vec<_>>());
            println!("without_repeated_loops, 903 equal circles: same_region calls {} before, {} after", want.1, got.1);
            assert!(got.1 * 10_000 <= want.1, "{} calls, {} before", got.1, want.1);
        }
    }

    /// #28650: the walk's courses, worked out once per half-edge.
    pub(super) mod island_course {
        use super::*;
        use std::cell::Cell;

        thread_local! {
            /// Exact parts `island_loops` worked out for the courses of chords on this thread.
            pub(crate) static SPLITS: Cell<usize> = const { Cell::new(0) };
            /// Off: each course is worked out again wherever the walk asks for it, as before.
            pub(crate) static MEMO: Cell<bool> = const { Cell::new(true) };
        }

        /// The uncached search of `sk` (its `Debug` text: every float to the bit) and the exact parts
        /// it worked out, with the courses kept, or worked out at every ask as the old code did.
        fn searched(sk: &Sketch, max_edges: usize, memo: bool) -> (String, usize) {
            MEMO.with(|m| m.set(memo));
            SPLITS.with(|n| n.set(0));
            let found = search(sk, max_edges, true, false);
            MEMO.with(|m| m.set(true));
            (format!("{found:?}"), SPLITS.with(Cell::get))
        }

        fn fit(sk: &mut Sketch, at: &[Vec2], periodic: bool) {
            let mut pts: Vec<usize> = at.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
            if periodic {
                pts.push(pts[0]);
            }
            sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic, nurbs: None, handles: Vec::new() }, None).unwrap();
        }

        fn ring(n: usize, r: f64, wave: f64) -> Vec<Vec2> {
            let at = |k: usize| k as f64 * TAU / n as f64;
            (0..n).map(|k| Vec2::new(r * at(k).det_cos(), r * (1.0 + wave * (3.0 * at(k)).det_cos()) * at(k).det_sin())).collect()
        }

        /// The same profiles to the bit, with no more exact parts, on random sketches of fit splines,
        /// a line and a circle crossing (fixed seed), a spline drawn twice, a spline through points of
        /// a circle (slivers between the two), each also cut short by a small edge budget.
        #[test]
        fn island_courses_worked_out_once_give_the_same_profiles() {
            let mut seed = 28_650_u64;
            let mut rnd = move || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (seed >> 11) as f64 / (1_u64 << 53) as f64 * 20.0
            };
            let mut sketches = Vec::new();
            for i in 0..12_usize {
                let mut sk = Sketch::new();
                for s in 0..3_usize {
                    let at: Vec<Vec2> = (0..5).map(|_| Vec2::new(rnd(), rnd())).collect();
                    fit(&mut sk, &at, (i + s).is_multiple_of(3));
                }
                sk.add_line(Vec2::new(rnd(), rnd()), Vec2::new(rnd(), rnd()), None, None, None).unwrap();
                sk.add_circle(Vec2::new(rnd(), rnd()), 2.0 + rnd() / 4.0, None, None).unwrap();
                sketches.push(sk);
            }
            let mut twice = Sketch::new();
            fit(&mut twice, &ring(8, 10.0, 0.0), true);
            fit(&mut twice, &ring(8, 10.0, 0.0), true);
            twice.add_line(Vec2::new(-12.0, 0.5), Vec2::new(12.0, 0.5), None, None, None).unwrap();
            sketches.push(twice);
            let mut on_circle = Sketch::new();
            fit(&mut on_circle, &ring(8, 10.0, 0.0), true);
            on_circle.add_circle(Vec2::ZERO, 10.0, None, None).unwrap();
            sketches.push(on_circle);
            let mut with_profiles = 0;
            for sk in &sketches {
                for max_edges in [MAX_EDGES, 40] {
                    let (new, new_splits) = searched(sk, max_edges, true);
                    let (old, old_splits) = searched(sk, max_edges, false);
                    assert_eq!(new, old);
                    assert!(new_splits <= old_splits, "new {new_splits}, old {old_splits}");
                    with_profiles += usize::from(!new.contains("profiles: []"));
                }
            }
            assert!(with_profiles > 10, "{with_profiles} searches found profiles");
        }

        /// A wavy ring of fit points sampled into chords, cut by a line: the walk asked for each
        /// chord's course three times (taken, at its twin, turned past), now it is worked out once.
        #[test]
        fn island_courses_are_worked_out_once_per_half_edge() {
            let mut sk = Sketch::new();
            fit(&mut sk, &ring(12, 50.0, 0.2), true);
            sk.add_line(Vec2::new(-60.0, 1.0), Vec2::new(60.0, 1.0), None, None, None).unwrap();
            let (new, new_splits) = searched(&sk, MAX_EDGES, true);
            let (old, old_splits) = searched(&sk, MAX_EDGES, false);
            assert_eq!(new, old);
            println!("island course splits: old {old_splits}, new {new_splits}");
            assert!(new_splits > 100 && old_splits >= 3 * new_splits, "old {old_splits}, new {new_splits}");
        }
    }

    /// #28649: a full island cache drops the islands used least recently, one by one, instead of
    /// emptying itself. What it answers does not change, only how often it has the answer.
    mod island_cache_eviction {
        use super::*;
        use crate::profiles::island_cache::{Cache, MAX_ENTRIES, MAX_WEIGHT, island_weight};
        use std::collections::HashMap;

        /// The cache before #28649, kept as the reference: emptied whole when an island does not fit.
        #[derive(Default)]
        struct Emptied {
            map: HashMap<u128, Arc<Island>>,
            weight: usize,
        }

        trait IslandCache {
            fn now(&self) -> u64;
            fn get(&mut self, key: u128) -> Option<Arc<Island>>;
            fn put(&mut self, key: u128, island: &Arc<Island>, since: u64);
        }

        impl IslandCache for Emptied {
            fn now(&self) -> u64 {
                0
            }
            fn get(&mut self, key: u128) -> Option<Arc<Island>> {
                self.map.get(&key).cloned()
            }
            fn put(&mut self, key: u128, island: &Arc<Island>, _since: u64) {
                let weight = island_weight(island);
                if weight > MAX_WEIGHT {
                    return;
                }
                if self.map.len() >= MAX_ENTRIES || self.weight.saturating_add(weight) > MAX_WEIGHT {
                    self.map.clear();
                    self.weight = 0;
                }
                if self.map.insert(key, Arc::clone(island)).is_none() {
                    self.weight += weight;
                }
            }
        }

        impl IslandCache for Cache {
            fn now(&self) -> u64 {
                Cache::now(self)
            }
            fn get(&mut self, key: u128) -> Option<Arc<Island>> {
                Cache::get(self, key)
            }
            fn put(&mut self, key: u128, island: &Arc<Island>, since: u64) {
                Cache::put(self, key, island, since);
            }
        }

        /// [`search`] through `cache`, counting the islands it computes.
        fn search_through(sk: &Sketch, cache: &mut impl IslandCache, computed: &mut usize) -> Vec<Profile> {
            let since = cache.now();
            let found: Vec<Arc<Island>> = islands(sk, &searched_curves(sk))
                .iter()
                .map(|group| {
                    let key = fingerprint(sk, group, MAX_EDGES);
                    if let Some(hit) = cache.get(key) {
                        return hit;
                    }
                    *computed += 1;
                    let island = Arc::new(island_loops(sk, group, MAX_EDGES, Turns::ByCurves));
                    cache.put(key, &island, since);
                    island
                })
                .collect();
            assemble(sk, &found)
        }

        /// Whether `cache` has `key`, checking that it answers `island`; puts it when not.
        fn ask(cache: &mut impl IslandCache, key: u128, island: &Arc<Island>) -> bool {
            let since = cache.now();
            let hit = cache.get(key);
            if let Some(hit) = &hit {
                assert!(Arc::ptr_eq(hit, island), "key {key}");
            } else {
                cache.put(key, island, since);
            }
            hit.is_some()
        }

        /// An island of `weight` (even, 8 or more): one polygon of `weight / 2 - 1` corners.
        fn island_of(weight: usize) -> Arc<Island> {
            let corners: Vec<Vec2> = (0..weight / 2 - 1).map(|i| Vec2::new(i as f64, (i % 2) as f64)).collect();
            let lp = IslandLoop::new(Loop2::polygon(&corners), Vec::new(), 0, None, (1, 0, 0), false);
            Arc::new(Island { loops: vec![lp], incomplete: false, whole: true, ..Island::default() })
        }

        /// A drag over circles of one weight: `held` stay put, `moved` follow the drag. They fit in
        /// the cache with one frame's moved circles but not with two, so the old cache emptied
        /// itself on most frames and computed every island again; now a frame computes the moved
        /// ones only. Both give, on every frame, what a search without the cache finds. The
        /// circles are far enough apart for each to be an island of its own: [`islands`] boxes a
        /// circle small against the sketch by its point at angle 0 grown by twice its radius.
        #[test]
        fn a_full_island_cache_keeps_the_islands_a_drag_does_not_move() {
            let mut sk = Sketch::new();
            let add = |sk: &mut Sketch, k: usize| sk.add_circle(Vec2::new(5000.0 * k as f64, 0.0), 1000.0, None, None).unwrap();
            add(&mut sk, 0);
            let w = island_weight(&island_loops(&sk, &[0], MAX_EDGES, Turns::ByCurves));
            let moved = 10;
            let held = MAX_WEIGHT / w - moved - 1;
            for k in 1..held + moved {
                add(&mut sk, k);
            }
            assert_eq!(islands(&sk, &searched_curves(&sk)).len(), held + moved);
            let centres: Vec<usize> = sk.curves[held..]
                .iter()
                .map(|curve| match curve.kind {
                    CurveKind::Circle { c, .. } => c,
                    _ => panic!("a circle"),
                })
                .collect();
            let (mut old, mut new, mut old_count, mut new_count) = (Emptied::default(), Cache::default(), 0, 0);
            for frame in 0..20 {
                for &p in &centres {
                    sk.points[p].pos.y = 5.0 * f64::from(frame);
                }
                let fresh = search(&sk, MAX_EDGES, true, false).profiles;
                assert_same(&search_through(&sk, &mut old, &mut old_count), &fresh);
                assert_same(&search_through(&sk, &mut new, &mut new_count), &fresh);
            }
            assert_eq!(new_count, held + moved + 19 * moved);
            assert!(old_count >= 5 * new_count, "{old_count} islands computed before, {new_count} now");
        }

        /// Random gets and puts (fixed seed): a hit is the island put under that key, and the
        /// cache stays within both limits, its weight that of what it holds. There are more keys
        /// than `MAX_ENTRIES`, and one in two hundred is heavy: each limit is reached in turn.
        #[test]
        fn the_island_cache_stays_within_its_limits_and_answers_what_was_put() {
            let (light, heavy) = (island_of(8), island_of(10_000));
            let (mut old, mut new, mut old_hits, mut new_hits) = (Emptied::default(), Cache::default(), 0, 0);
            let (mut full_of_islands, mut full_of_weight) = (false, false);
            let mut state = 28_649_u64;
            for step in 0..20_000 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let key = u128::from(state % 6_000);
                let island = if key % 200 == 0 { &heavy } else { &light };
                old_hits += usize::from(ask(&mut old, key, island));
                new_hits += usize::from(ask(&mut new, key, island));
                if step % 64 == 63 {
                    let (len, weight) = new.len_and_weight();
                    assert!(len <= MAX_ENTRIES && weight <= MAX_WEIGHT, "{len} islands of weight {weight}");
                    full_of_islands |= len == MAX_ENTRIES;
                    full_of_weight |= weight > MAX_WEIGHT - 10_000;
                }
            }
            assert!(full_of_islands && full_of_weight);
            assert!(old_hits > 0 && new_hits > 0, "{old_hits} {new_hits}");
        }

        /// At the limits: an island heavier than the whole cache is not kept, one exactly as heavy
        /// is and drops all others; putting a key again does not count it twice; past
        /// `MAX_ENTRIES` the island used least recently goes, not the one found last.
        #[test]
        fn the_island_cache_at_its_limits() {
            let light = island_of(8);
            let mut cache = Cache::default();
            cache.put(1, &light, cache.now());
            cache.put(2, &island_of(MAX_WEIGHT + 2), cache.now());
            assert!(cache.get(2).is_none());
            cache.put(1, &light, cache.now());
            assert_eq!(cache.len_and_weight(), (1, 8));
            cache.put(3, &island_of(MAX_WEIGHT), cache.now());
            assert_eq!(cache.len_and_weight(), (1, MAX_WEIGHT));
            assert!(cache.get(1).is_none() && cache.get(3).is_some());

            let mut cache = Cache::default();
            for key in 0..MAX_ENTRIES as u128 {
                cache.put(key, &light, cache.now());
            }
            assert!(cache.get(0).is_some());
            cache.put(u128::MAX, &light, cache.now());
            assert_eq!(cache.len_and_weight(), (MAX_ENTRIES, 8 * MAX_ENTRIES));
            assert!(cache.get(0).is_some() && cache.get(1).is_none() && cache.get(2).is_some());
        }

        /// What a search has found or put stays: an island that does not fit beside them, by
        /// count or by weight, is not kept. The next search drops the least recent as before.
        #[test]
        fn the_island_cache_keeps_what_the_search_used() {
            let light = island_of(8);
            let mut cache = Cache::default();
            let since = cache.now();
            for key in 0..MAX_ENTRIES as u128 {
                cache.put(key, &light, since);
            }
            cache.put(u128::MAX, &light, since);
            assert_eq!(cache.len_and_weight(), (MAX_ENTRIES, 8 * MAX_ENTRIES));
            assert!(cache.get(u128::MAX).is_none() && cache.get(0).is_some());
            let since = cache.now();
            assert!(cache.get(2).is_some());
            cache.put(u128::MAX, &light, since);
            assert_eq!(cache.len_and_weight(), (MAX_ENTRIES, 8 * MAX_ENTRIES));
            assert!(cache.get(u128::MAX).is_some() && cache.get(1).is_none() && cache.get(2).is_some());

            let mut cache = Cache::default();
            cache.put(1, &light, cache.now());
            let since = cache.now();
            assert!(cache.get(1).is_some());
            cache.put(3, &island_of(MAX_WEIGHT), since);
            assert!(cache.get(3).is_none() && cache.get(1).is_some());
            cache.put(3, &island_of(MAX_WEIGHT), cache.now());
            assert!(cache.get(3).is_some() && cache.get(1).is_none());
        }

        /// A drag on a sketch with more islands than the cache holds. Every search asks for the
        /// islands in the same order, so dropping the one used least recently dropped, island
        /// after island, the very one the next frame would ask for first: no frame found any.
        /// Now the islands a search has used stay, and a frame computes only the moved circle
        /// and the circles that never fitted, with the profiles of a search without the cache.
        #[test]
        fn a_drag_over_more_islands_than_the_cache_holds_finds_the_first_ones() {
            let mut sk = Sketch::new();
            let add = |sk: &mut Sketch, k: usize| sk.add_circle(Vec2::new(5000.0 * k as f64, 0.0), 1000.0, None, None).unwrap();
            add(&mut sk, 0);
            let w = island_weight(&island_loops(&sk, &[0], MAX_EDGES, Turns::ByCurves));
            let fit = (MAX_WEIGHT / w).min(MAX_ENTRIES);
            let extra = 40;
            for k in 1..fit + extra {
                add(&mut sk, k);
            }
            assert_eq!(islands(&sk, &searched_curves(&sk)).len(), fit + extra);
            let CurveKind::Circle { c: centre, .. } = sk.curves[0].kind else { panic!("a circle") };
            let mut cache = Cache::default();
            let mut computed = Vec::new();
            for frame in 0..4_u32 {
                sk.points[centre].pos.y = 5.0 * f64::from(frame);
                let fresh = search(&sk, MAX_EDGES, true, false).profiles;
                let mut count = 0;
                assert_same(&search_through(&sk, &mut cache, &mut count), &fresh);
                computed.push(count);
            }
            assert_eq!(computed, [fit + extra, extra + 1, extra + 1, extra + 1]);
        }
    }

    fn assert_piece_loop_closed(pieces: &[ProfilePiece]) {
        assert!(!pieces.is_empty());
        for i in 0..pieces.len() {
            let a = &pieces[i];
            let b = &pieces[(i + 1) % pieces.len()];
            assert!(a.end.dist(b.start) < 1e-4, "gap between {} ({:?}) and {} ({:?})", a.curve, a.end, b.curve, b.start);
        }
    }

    /// A side drawn twice, a hair apart, is walked by its pieces and its corners are settled in
    /// all loops together ([`Turns::ByPieces`], #38165): each segment still has its source, and
    /// the parameters of each piece give its ends back on its curve.
    #[test]
    fn profile_pieces_keep_their_curves_where_regions_go_by_pieces() {
        let sk = box_under(&[
            vec![
                [(5.0, 11.0), (8.364, 18.153), (12.428, 23.16), (16.752, 25.329)],
                [(16.752, 25.329), (22.74, 28.306), (29.21, 25.854), (35.0, 16.0)],
            ],
            vec![
                [(5.0, 11.0), (9.87, 21.359), (16.243, 27.284), (22.743, 26.445)],
                [(22.743, 26.445), (26.887, 25.916), (31.104, 22.626), (35.0, 16.0)],
            ],
        ]);
        let profiles = find_profiles(&sk);
        assert!(profiles.len() > 1, "the area and the strips between the two sides: {}", profiles.len());
        let mut splines = 0;
        for p in &profiles {
            assert_eq!(p.outer_seg_sources.len(), p.region.outer.segs.len());
            let pieces = p.outer_pieces(&sk).unwrap();
            assert_piece_loop_closed(&pieces);
            for piece in &pieces {
                let ci = sk.curves.iter().position(|c| c.id == piece.curve).unwrap();
                let Some(exact) = sk.exact_segs(ci) else { continue };
                assert_eq!(exact.len(), 1, "one cubic");
                splines += 1;
                for (end, t) in [(piece.start, piece.params[0]), (piece.end, piece.params[1])] {
                    let on = exact[0].point_at(t);
                    assert!(on.dist(end) < 2e-3, "{piece:?}: {on:?} at {t}");
                }
            }
        }
        assert!(splines >= 4, "{splines}");
    }

    #[test]
    fn profile_pieces_cover_overlapping_rectangles_and_reversed_edges() {
        let mut sk = Sketch::new();
        let rect = |sk: &mut Sketch, x0: f64, y0: f64, x1: f64, y1: f64, pfx: &str| {
            let a = sk.add_point(Vec2::new(x0, y0), None).unwrap();
            let b = sk.add_point(Vec2::new(x1, y0), None).unwrap();
            let c = sk.add_point(Vec2::new(x1, y1), None).unwrap();
            let d = sk.add_point(Vec2::new(x0, y1), None).unwrap();
            [
                sk.add_curve(CurveKind::Line { a, b }, Some(&format!("{pfx}1"))).unwrap(),
                sk.add_curve(CurveKind::Line { a: b, b: c }, Some(&format!("{pfx}2"))).unwrap(),
                sk.add_curve(CurveKind::Line { a: c, b: d }, Some(&format!("{pfx}3"))).unwrap(),
                sk.add_curve(CurveKind::Line { a: d, b: a }, Some(&format!("{pfx}4"))).unwrap(),
            ]
        };
        rect(&mut sk, 0.0, 0.0, 40.0, 20.0, "a");
        rect(&mut sk, 20.0, 10.0, 60.0, 30.0, "b");
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 3);
        let p0 = profiles.iter().find(|p| (p.area - 600.0).abs() < 1e-6 && p.centroid.x < 30.0).unwrap();
        let p2 = profiles.iter().find(|p| (p.area - 200.0).abs() < 1e-6).unwrap();
        let outer0 = p0.outer_pieces(&sk).unwrap();
        let outer2 = p2.outer_pieces(&sk).unwrap();
        assert_eq!(outer0.len(), 6);
        assert_eq!(outer2.len(), 4);
        assert_piece_loop_closed(&outer0);
        assert_piece_loop_closed(&outer2);
        let a2_in_0 = outer0.iter().find(|pc| pc.curve == "a2").unwrap();
        assert!(a2_in_0.start.dist(Vec2::new(40.0, 0.0)) < 1e-6);
        assert!(a2_in_0.end.dist(Vec2::new(40.0, 10.0)) < 1e-6);
        assert!((a2_in_0.params[0] - 0.0).abs() < 1e-6 && (a2_in_0.params[1] - 0.5).abs() < 1e-6);
        let b1_in_0 = outer0.iter().find(|pc| pc.curve == "b1").unwrap();
        assert!(b1_in_0.start.dist(Vec2::new(40.0, 10.0)) < 1e-6);
        assert!(b1_in_0.end.dist(Vec2::new(20.0, 10.0)) < 1e-6);
        assert!((b1_in_0.params[0] - 0.5).abs() < 1e-6 && (b1_in_0.params[1] - 0.0).abs() < 1e-6);
        let a2_in_2 = outer2.iter().find(|pc| pc.curve == "a2").unwrap();
        assert!(a2_in_2.start.dist(Vec2::new(40.0, 10.0)) < 1e-6);
        assert!(a2_in_2.end.dist(Vec2::new(40.0, 20.0)) < 1e-6);
        assert!((a2_in_2.params[0] - 0.5).abs() < 1e-6 && (a2_in_2.params[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn profile_pieces_cover_circle_ellipse_holes_and_cut_seam() {
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(-50.0, -50.0), None).unwrap();
        let b = sk.add_point(Vec2::new(50.0, -50.0), None).unwrap();
        let c = sk.add_point(Vec2::new(50.0, 50.0), None).unwrap();
        let d = sk.add_point(Vec2::new(-50.0, 50.0), None).unwrap();
        sk.add_curve(CurveKind::Line { a, b }, Some("r1")).unwrap();
        sk.add_curve(CurveKind::Line { a: b, b: c }, Some("r2")).unwrap();
        sk.add_curve(CurveKind::Line { a: c, b: d }, Some("r3")).unwrap();
        sk.add_curve(CurveKind::Line { a: d, b: a }, Some("r4")).unwrap();
        sk.add_circle(Vec2::new(-20.0, 0.0), 10.0, None, Some("circ")).unwrap();
        let ec = sk.add_point(Vec2::new(20.0, 0.0), None).unwrap();
        let em = sk.add_point(Vec2::new(32.0, 0.0), None).unwrap();
        sk.add_curve(CurveKind::Ellipse { c: ec, m: em, r: 6.0 }, Some("ell")).unwrap();
        let profiles = find_profiles(&sk);
        let plate = profiles.iter().find(|p| p.hole_curves.len() == 2).unwrap();
        let holes = plate.hole_pieces(&sk).unwrap();
        assert_eq!(holes.len(), 2);
        for hole in &holes {
            assert_eq!(hole.len(), 1, "whole circle/ellipse hole merges into one piece: {hole:?}");
            assert_piece_loop_closed(hole);
            assert!((hole[0].params[0] - 1.0).abs() < 1e-6 && hole[0].params[1].abs() < 1e-6, "CW hole: {:?}", hole[0]);
        }

        // Circle cut across angle 0 (seam) by vertical line x = 0.
        let mut sk2 = Sketch::new();
        sk2.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("c0")).unwrap();
        let top = sk2.add_point(Vec2::new(0.0, 15.0), None).unwrap();
        let bot = sk2.add_point(Vec2::new(0.0, -15.0), None).unwrap();
        sk2.add_curve(CurveKind::Line { a: bot, b: top }, Some("cut")).unwrap();
        let ps = find_profiles(&sk2);
        assert_eq!(ps.len(), 2);
        let right = ps.iter().find(|p| p.centroid.x > 0.0).unwrap();
        let right_pieces = right.outer_pieces(&sk2).unwrap();
        assert_piece_loop_closed(&right_pieces);
        let arc_piece = right_pieces.iter().find(|pc| pc.curve == "c0").unwrap();
        assert!((arc_piece.params[0] - 0.75).abs() < 1e-6 && (arc_piece.params[1] - 1.25).abs() < 1e-6, "{arc_piece:?}");

        // Deserialized profile (skipped seg sources) distinguishes unavailable provenance from empty.
        let copy: Profile = serde_json::from_str(&serde_json::to_string(plate).unwrap()).unwrap();
        assert!(copy.outer_pieces(&sk).is_none());
        assert!(copy.hole_pieces(&sk).is_none());
    }

    #[test]
    fn profile_pieces_cover_cut_spline_and_cut_arc() {
        let mut sk = Sketch::new();
        let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let p1 = sk.add_point(Vec2::new(10.0, 12.0), None).unwrap();
        let p2 = sk.add_point(Vec2::new(20.0, 12.0), None).unwrap();
        let p3 = sk.add_point(Vec2::new(30.0, 0.0), None).unwrap();
        sk.add_curve(
            CurveKind::Spline { pts: vec![p0, p1, p2, p3], control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() },
            Some("sp"),
        )
        .unwrap();
        let la = sk.add_point(Vec2::new(0.0, 4.0), None).unwrap();
        let lb = sk.add_point(Vec2::new(30.0, 4.0), None).unwrap();
        sk.add_curve(CurveKind::Line { a: la, b: lb }, Some("h")).unwrap();
        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 1);
        let pieces = ps[0].outer_pieces(&sk).unwrap();
        assert_eq!(pieces.len(), 2);
        assert_piece_loop_closed(&pieces);
        let sp = pieces.iter().find(|pc| pc.curve == "sp").unwrap();
        // The profile above y = 4 walks the spline right-to-left (CCW), so parameters decrease.
        assert!(sp.params[0] > sp.params[1] && sp.params[0] < 0.95 && sp.params[1] > 0.05, "{sp:?}");
        assert!((sp.start.y - 4.0).abs() < 1e-4 && (sp.end.y - 4.0).abs() < 1e-4, "{sp:?}");

        let mut sk_arc = Sketch::new();
        let ac = sk_arc.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let aa = sk_arc.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        let ab = sk_arc.add_point(Vec2::new(-10.0, 0.0), None).unwrap();
        sk_arc.add_curve(CurveKind::Arc { c: ac, a: aa, b: ab }, Some("arc")).unwrap();
        let xa = sk_arc.add_point(Vec2::new(-12.0, 5.0), None).unwrap();
        let xb = sk_arc.add_point(Vec2::new(12.0, 5.0), None).unwrap();
        sk_arc.add_curve(CurveKind::Line { a: xa, b: xb }, Some("chord")).unwrap();
        let aps = find_profiles(&sk_arc);
        assert_eq!(aps.len(), 1);
        let apieces = aps[0].outer_pieces(&sk_arc).unwrap();
        assert_eq!(apieces.len(), 2);
        assert_piece_loop_closed(&apieces);
        let arc_pc = apieces.iter().find(|pc| pc.curve == "arc").unwrap();
        // asin(5/10) = 30° = 1/6 of a 180° arc.
        assert!((arc_pc.params[0] - 1.0 / 6.0).abs() < 1e-6, "{arc_pc:?}");
        assert!((arc_pc.params[1] - 5.0 / 6.0).abs() < 1e-6, "{arc_pc:?}");

        // Closed, non-periodic rational cubic (polyline fallback) preserves [0, 1] across the seam.
        let mut sk_rat = Sketch::new();
        let rp0 = sk_rat.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let rp1 = sk_rat.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        let rp2 = sk_rat.add_point(Vec2::new(0.0, 10.0), None).unwrap();
        let rp3 = sk_rat.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let nurbs = crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 3.0, 1.0] };
        sk_rat
            .add_curve(
                CurveKind::Spline {
                    pts: vec![rp0, rp1, rp2, rp3],
                    control: true,
                    degree: 3,
                    periodic: false,
                    nurbs: Some(nurbs),
                    handles: Vec::new(),
                },
                Some("rat"),
            )
            .unwrap();
        let rps = find_profiles(&sk_rat);
        assert_eq!(rps.len(), 1);
        let rpieces = rps[0].outer_pieces(&sk_rat).unwrap();
        assert_eq!(rpieces.len(), 1, "closed rational cubic merges cleanly without seam reversal: {rpieces:?}");
        assert_piece_loop_closed(&rpieces);
        assert!((rpieces[0].params[0] - 0.0).abs() < 1e-6 && (rpieces[0].params[1] - 1.0).abs() < 1e-6, "{rpieces:?}");

        // Cutting that closed non-periodic rational cubic across its seam merges into one piece.
        let ca = sk_rat.add_point(Vec2::new(0.0, 1.0), None).unwrap();
        let cb = sk_rat.add_point(Vec2::new(1.0, 0.0), None).unwrap();
        sk_rat.add_curve(CurveKind::Line { a: ca, b: cb }, Some("seam_cut")).unwrap();
        let cut_rps = find_profiles(&sk_rat);
        let corner = cut_rps.iter().find(|p| p.centroid.x < 1.0 && p.centroid.y < 1.0).unwrap();
        let corner_pcs = corner.outer_pieces(&sk_rat).unwrap();
        assert_eq!(corner_pcs.len(), 2, "seam-crossing spline stays merged: {corner_pcs:?}");
        assert_piece_loop_closed(&corner_pcs);
        let seam_pc = corner_pcs.iter().find(|pc| pc.curve == "rat").unwrap();
        assert!(seam_pc.params[0] < 1.0 && seam_pc.params[1] > 1.0, "{seam_pc:?}");

        // Straight conic cut uses the conic's parameter, not linear chord fraction.
        let mut sk_con = Sketch::new();
        let pa = sk_con.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let pb = sk_con.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        let apex = sk_con.add_point(Vec2::new(2.0, 0.0), None).unwrap();
        let pc = sk_con.add_point(Vec2::new(10.0, 5.0), None).unwrap();
        let pd = sk_con.add_point(Vec2::new(0.0, 5.0), None).unwrap();
        sk_con.add_curve(CurveKind::Conic { a: pa, b: pb, apex, rho: 0.5 }, Some("con")).unwrap();
        sk_con.add_curve(CurveKind::Line { a: pb, b: pc }, Some("r")).unwrap();
        sk_con.add_curve(CurveKind::Line { a: pc, b: pd }, Some("t")).unwrap();
        sk_con.add_curve(CurveKind::Line { a: pd, b: pa }, Some("l")).unwrap();
        let xa = sk_con.add_point(Vec2::new(3.5, -1.0), None).unwrap();
        let xb = sk_con.add_point(Vec2::new(3.5, 6.0), None).unwrap();
        sk_con.add_curve(CurveKind::Line { a: xa, b: xb }, Some("div")).unwrap();
        let cps = find_profiles(&sk_con);
        assert_eq!(cps.len(), 2);
        let left_con = cps.iter().find(|p| p.centroid.x < 3.5).unwrap();
        let con_pc = left_con.outer_pieces(&sk_con).unwrap().into_iter().find(|pc| pc.curve == "con").unwrap();
        assert!((con_pc.params[0] - 0.0).abs() < 1e-6 && (con_pc.params[1] - 0.5).abs() < 1e-4, "{con_pc:?}");

        // Moving a straight conic's endpoint in Run::set_end / Run::set_start recomputes from the conic.
        let conic = Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(2.0, 0.0), b: Vec2::new(10.0, 0.0), w: 1.0 };
        let mut conics = std::collections::HashMap::new();
        conics.insert(0, conic);
        let mk_run = |a: Vec2, b: Vec2, range: [f64; 2]| {
            Run::Plain(vec![(
                Seg2::Line { a, b },
                LoopSegSource { curve: 0, id: "con".into(), span: Some(LoopParamSpan::Range(range)), closed: false },
            )])
        };
        let mut end_run = mk_run(Vec2::new(0.0, 0.0), Vec2::new(3.495, 0.0), [0.0, conic.closest_param(Vec2::new(3.495, 0.0))]);
        end_run.set_end(Vec2::new(3.5, 0.0), 0.0, &conics);
        let mut out_s = Vec::new();
        let mut out_src = Vec::new();
        end_run.push_into(false, &CurveEndIndex::new(&[], ON_CARRIER_TOL), &mut out_s, &mut out_src);
        assert_eq!(
            out_src[0]
                .span
                .map(|s| match s {
                    LoopParamSpan::Range(r) => r,
                    _ => [f64::NAN; 2],
                })
                .map(|r| (r[1] - 0.5).abs() < 1e-6),
            Some(true)
        );
        let mut start_run = mk_run(Vec2::new(3.495, 0.0), Vec2::new(10.0, 0.0), [conic.closest_param(Vec2::new(3.495, 0.0)), 1.0]);
        start_run.set_start(Vec2::new(3.5, 0.0), 0.0, &conics);
        out_s.clear();
        out_src.clear();
        start_run.push_into(false, &CurveEndIndex::new(&[], ON_CARRIER_TOL), &mut out_s, &mut out_src);
        assert_eq!(
            out_src[0]
                .span
                .map(|s| match s {
                    LoopParamSpan::Range(r) => r,
                    _ => [f64::NAN; 2],
                })
                .map(|r| (r[0] - 0.5).abs() < 1e-6),
            Some(true)
        );
    }

    /// A profile closed by a centerline counts: the centerline is the missing side of the
    /// loop, as the axis of a revolve half-section (a sapata drawn from the origin, up the
    /// axis, over, down and back along the bottom, closes on the axis).
    #[test]
    fn a_profile_closed_by_a_centerline_counts() {
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(22.5, 0.0), None, None, Some("l1")).unwrap();
        sk.add_line(Vec2::new(22.5, 0.0), Vec2::new(22.5, 8.0), None, None, Some("l2")).unwrap();
        sk.add_line(Vec2::new(22.5, 8.0), Vec2::new(0.0, 8.0), None, None, Some("l3")).unwrap();
        let axis = sk.add_line(Vec2::new(0.0, 8.0), Vec2::new(0.0, 0.0), None, None, Some("l9")).unwrap();
        sk.curves[axis].centerline = true;
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 1, "the centerline closes the loop");
        assert!(profiles[0].outer_curves.contains(&"l9".to_string()), "the centerline bounds the profile");
        assert!((profiles[0].area - 180.0).abs() < 1e-6, "area {}", profiles[0].area);
    }

    /// The same loop closed by a construction line counts too.
    #[test]
    fn a_profile_closed_by_a_construction_line_counts() {
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), None, None, Some("l1")).unwrap();
        sk.add_line(Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), None, None, Some("l2")).unwrap();
        sk.add_line(Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0), None, None, Some("l3")).unwrap();
        let closing = sk.add_line(Vec2::new(0.0, 10.0), Vec2::new(0.0, 0.0), None, None, Some("l4")).unwrap();
        sk.curves[closing].construction = true;
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 1, "the construction line closes the loop");
        assert!(profiles[0].outer_curves.contains(&"l4".to_string()), "the construction line bounds the profile");
        assert!((profiles[0].area - 100.0).abs() < 1e-6, "area {}", profiles[0].area);
    }

    /// A centerline crossing an open sketch creates no profile by itself: only a
    /// centerline whose two ends both touch real curve ends can close a loop.
    #[test]
    fn a_centerline_crossing_an_open_sketch_creates_no_profile() {
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), None, None, Some("l1")).unwrap();
        let axis = sk.add_line(Vec2::new(5.0, -10.0), Vec2::new(5.0, 10.0), None, None, Some("l9")).unwrap();
        sk.curves[axis].centerline = true;
        assert!(find_profiles(&sk).is_empty(), "a crossing centerline closes nothing");
    }

    /// A helper construction line between two corners must not become a side: in this
    /// stepped shaft (the review's saved-revolve case) only the centerline joins the
    /// two loose ends, so the profile is the shaft section, area 200, and the helper
    /// triangle outside the step is not a profile.
    #[test]
    fn a_helper_line_between_corners_does_not_reshape_the_profile() {
        let mut sk = Sketch::new();
        let pts = [(0.0, 0.0), (20.0, 0.0), (20.0, 5.0), (10.0, 5.0), (10.0, 15.0), (0.0, 15.0)];
        for w in pts.windows(2) {
            sk.add_line(Vec2::new(w[0].0, w[0].1), Vec2::new(w[1].0, w[1].1), None, None, None).unwrap();
        }
        let axis = sk.add_line(Vec2::new(0.0, 15.0), Vec2::new(0.0, 0.0), None, None, Some("axis")).unwrap();
        sk.curves[axis].centerline = true;
        let helper = sk.add_line(Vec2::new(20.0, 5.0), Vec2::new(10.0, 15.0), None, None, Some("helper")).unwrap();
        sk.curves[helper].construction = true;
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 1, "only the shaft section");
        assert!(profiles[0].outer_curves.contains(&"axis".to_string()), "the centerline closes it");
        assert!(!profiles[0].outer_curves.contains(&"helper".to_string()), "the helper is no side");
        assert!((profiles[0].area - 200.0).abs() < 1e-6, "area {}", profiles[0].area);
    }

    /// A long open run of lines (a staircase of 1 mm steps) has no profile, also with helper
    /// lines between its corners, and one centerline joining its two ends closes it.
    #[test]
    fn a_long_open_run_closes_on_its_centerline_only() {
        const STEPS: u32 = 1000;
        let mut sk = Sketch::new();
        let (mut at, mut area) = (Vec2::ZERO, 0.0);
        for k in 0..STEPS {
            for d in [Vec2::X, Vec2::Y] {
                sk.add_line(at, at + d, None, None, None).unwrap();
                at += d;
            }
            // Between heights k and k + 1 the run stands at x = k + 1.
            area += f64::from(k) + 1.0;
        }
        sk.add_line(at, Vec2::new(0.0, at.y), None, None, None).unwrap();
        assert!(find_profiles(&sk).is_empty(), "an open run");
        for k in (0..STEPS - 2).step_by(100).map(f64::from) {
            let helper = sk.add_line(Vec2::new(k + 1.0, k + 1.0), Vec2::new(k + 2.0, k + 2.0), None, None, None).unwrap();
            sk.curves[helper].construction = true;
        }
        assert!(find_profiles(&sk).is_empty(), "helper lines between corners close nothing");
        let axis = sk.add_line(Vec2::new(0.0, at.y), Vec2::ZERO, None, None, Some("axis")).unwrap();
        sk.curves[axis].centerline = true;
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 1, "the centerline closes the run");
        assert_eq!(profiles[0].outer_curves.len(), 2 * STEPS as usize + 2, "every step and the centerline, no helper");
        assert!((profiles[0].area - area).abs() < 1e-6, "area {} vs {area}", profiles[0].area);
    }

    /// A construction diagonal across a rectangle closed by a centerline does not cut
    /// it in two: its far end is a corner, not a loose end.
    #[test]
    fn a_construction_diagonal_does_not_cut_a_rectangle() {
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), None, None, Some("l1")).unwrap();
        sk.add_line(Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0), None, None, Some("l2")).unwrap();
        sk.add_line(Vec2::new(20.0, 10.0), Vec2::new(0.0, 10.0), None, None, Some("l3")).unwrap();
        let axis = sk.add_line(Vec2::new(0.0, 10.0), Vec2::new(0.0, 0.0), None, None, Some("axis")).unwrap();
        sk.curves[axis].centerline = true;
        let diagonal = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(20.0, 10.0), None, None, Some("diag")).unwrap();
        sk.curves[diagonal].construction = true;
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 1, "the whole rectangle, not half of it");
        assert!((profiles[0].area - 200.0).abs() < 1e-6, "area {}", profiles[0].area);
    }

    /// A projected (linked) edge does not close a drawn outline: `find_drawn_profiles`
    /// marks linked curves as construction to leave them out, and the closing-line
    /// retry must not take them back in.
    #[test]
    fn a_projected_edge_does_not_close_a_drawn_outline() {
        let mut sk = Sketch::new();
        sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), None, None, Some("l1")).unwrap();
        sk.add_line(Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), None, None, Some("l2")).unwrap();
        sk.add_line(Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0), None, None, Some("l3")).unwrap();
        let projected = sk.add_line(Vec2::new(0.0, 10.0), Vec2::new(0.0, 0.0), None, None, Some("proj")).unwrap();
        sk.curves[projected].construction = true;
        sk.curves[projected].link = Some("projected".to_string());
        assert!(find_drawn_profiles(&sk).is_empty(), "a projected edge closes nothing");
    }
}
