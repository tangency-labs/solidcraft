//! A sheet of planar faces read back as regions of its plane, and a region's loops made simple
//! for the faces a sheet is built from. The planar booleans of `solidcore-ops` are a recipe over
//! these and the kernel's 2D boolean.
//!
//! Not upstream: SolidCraft's planar regions (`prism.rs`, `sheets`), the geometric steps moved
//! into the kernel (docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::HashMap;

use super::profile::{height, simple_loops_with_data, to_local, to_world, Loop2, Region2, Seg2};
use super::read::{planar_pieces, principal, short_line, Run};
use crate::curve::curve::CurveKind;
use crate::error::{Result, SolidError};
use crate::eval::Frame;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::primitive::primitive_creation::Boolean2d;
use crate::query::api_queries::{face_get_boundary_loops, get_faces};
use crate::surface::surface::SurfaceKind;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "prism::sheet::sheet_regions";
const OP_LOOPS: &str = "prism::sheet::region_loops";
const OP_OUTLINE: &str = "prism::sheet::planar_face_outline";

/// The most edges one planar face outline read may visit.
pub const MAX_FACE_OUTLINE_EDGES: usize = 4096;

/// One analytic segment of a planar face's outline in 3D model coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutlineSegment {
    /// Straight segment from `a` to `b`.
    Line {
        /// Start point (mm).
        a: [f64; 3],
        /// End point (mm).
        b: [f64; 3],
    },
    /// Circular arc sweeping `sweep_rad` (right-handed about `axis`) from `start`.
    Arc {
        /// Circle centre (mm).
        center: [f64; 3],
        /// Circle radius (mm).
        radius: f64,
        /// Unit plane normal (axis of rotation).
        axis: [f64; 3],
        /// Start point on the circle (mm).
        start: [f64; 3],
        /// Signed sweep angle in radians, right-handed about `axis`.
        sweep_rad: f64,
    },
    /// Full circle sweeping `sweep_rad` (±2π, right-handed about `axis`) from `start`.
    Circle {
        /// Circle centre (mm).
        center: [f64; 3],
        /// Circle radius (mm).
        radius: f64,
        /// Unit plane normal (axis of rotation).
        axis: [f64; 3],
        /// Start point on the circle (mm).
        start: [f64; 3],
        /// Signed full-turn sweep angle in radians (±2π), right-handed about `axis`.
        sweep_rad: f64,
    },
}

/// One connected region of a planar face's outline: its outer loop and any inner hole loops.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineRegion {
    /// Outer boundary loop, counter-clockwise when viewed against the face's outward normal.
    pub outer: Vec<OutlineSegment>,
    /// Inner hole loops, clockwise when viewed against the face's outward normal.
    pub holes: Vec<Vec<OutlineSegment>>,
}

/// One analytic planar face's exact outline in 3D model coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarFaceOutline {
    /// A point on the face's plane (mm).
    pub origin: [f64; 3],
    /// The face's outward unit normal.
    pub normal: [f64; 3],
    /// The face's regions in canonical order.
    pub regions: Vec<OutlineRegion>,
}

/// The most work one reading of a sheet may do (curve spans times their knots, and so on).
pub const READ_WORK: usize = 2_000_000;

/// A sheet's faces as regions, and whether two of its faces touch (share a vertex).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetRegions {
    /// The regions, outer loops counter-clockwise in the frame, holes clockwise.
    pub regions: Vec<Region2>,
    /// Whether two faces share a vertex.
    pub touching: bool,
}

/// A region's loops as simple loops, each the boundary of one planar face to build: the
/// material ones (counter-clockwise) and the holes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionLoops {
    /// The loops bounding material.
    pub material: Vec<Loop2>,
    /// The loops bounding holes (counter-clockwise too: each is the face taken away).
    pub holes: Vec<Loop2>,
}

/// A loop with aligned segment data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoopWithData<T> {
    /// Geometry.
    pub boundary: Loop2,
    /// One datum per segment.
    pub data: Vec<T>,
}

/// A region with aligned boundary data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionWithData<T> {
    /// Geometry.
    pub region: Region2,
    /// Outer segment data.
    pub outer: Vec<T>,
    /// Hole segment data.
    pub holes: Vec<Vec<T>>,
}

/// Normalized simple loops with original segment data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionLoopsWithData<T> {
    /// Material loops.
    pub material: Vec<LoopWithData<T>>,
    /// Hole loops.
    pub holes: Vec<LoopWithData<T>>,
}

/// Sheet readback retaining the actual edge of every segment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetRegionsWithData<T> {
    /// Canonically ordered regions.
    pub regions: Vec<RegionWithData<T>>,
    /// Whether faces share a vertex.
    pub touching: bool,
}

fn refused(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// `region`'s loops as simple loops for faces of their own: the outer loop counter-clockwise and
/// each hole clockwise, split where a loop passes a point twice (two of its segments starting
/// within ten times `tol` of each other: pieces of material touching at a corner, an outline
/// passing a point twice), as the kernel's face builder takes no point where more than two
/// curves meet. The ends of a segment that short (a step under a micron in an edge) are not such
/// a point: the loop runs along it ([`short_runs`]). Pieces running counter-clockwise are
/// material, the others holes (turned to run counter-clockwise).
///
/// # Errors
///
/// `Unsupported` where a loop's turning is not proved by its signed area's bound; those of the
/// area.
pub fn region_loops(region: &Region2, tol: f64) -> Result<RegionLoops> {
    let outer = region.outer.segs.iter().map(|_| ()).collect::<Vec<_>>();
    let holes = region
        .holes
        .iter()
        .map(|h| h.segs.iter().map(|_| ()).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let out = region_loops_with_data(region, &outer, &holes, tol)?;
    Ok(RegionLoops {
        material: out.material.into_iter().map(|lp| lp.boundary).collect(),
        holes: out.holes.into_iter().map(|lp| lp.boundary).collect(),
    })
}

/// The box of `lp` (least x, least y, greatest x, greatest y), each side moved outward by
/// `eps`, past the tightness [`Region2::extent_along`] reads it to: a box that holds the
/// loop. `None` where the extent is not read.
fn loop_box(lp: &Loop2, eps: f64) -> Option<[f64; 4]> {
    let region = Region2 {
        outer: lp.clone(),
        holes: Vec::new(),
    };
    let (x0, x1) = region.extent_along(crate::math::Vec2::new(1.0, 0.0), eps)?;
    let (y0, y1) = region.extent_along(crate::math::Vec2::new(0.0, 1.0), eps)?;
    Some([x0 - eps, y0 - eps, x1 + eps, y1 + eps])
}

/// Whether boxes `a` and `b` are more than `by` apart along x or y.
fn boxes_apart(a: &[f64; 4], b: &[f64; 4], by: f64) -> bool {
    a[2] + by < b[0] || b[2] + by < a[0] || a[3] + by < b[1] || b[3] + by < a[1]
}

/// Which of `boxes` lie more than `by` apart from every other, swept in order of their least
/// x, each against the boxes that start before it ends.
fn apart_from_rest(boxes: &[[f64; 4]], by: f64) -> Vec<bool> {
    let mut apart = vec![true; boxes.len()];
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        let x = |i: usize| boxes.get(i).map_or(f64::NAN, |b| b[0]);
        x(a).total_cmp(&x(b))
    });
    for (n, &i) in order.iter().enumerate() {
        let Some(a) = boxes.get(i) else { continue };
        for &j in order.iter().skip(n + 1) {
            let Some(b) = boxes.get(j) else { continue };
            if b[0] > a[2] + by {
                break;
            }
            if !boxes_apart(a, b, by) {
                for k in [i, j] {
                    if let Some(slot) = apart.get_mut(k) {
                        *slot = false;
                    }
                }
            }
        }
    }
    apart
}

/// Which of `loops` are proved more than `by` (mm) from every other: their boxes (which hold
/// them) are that far apart. A loop so proved meets no other, and holds none. `None` where a
/// loop's box is not read.
#[must_use]
pub fn loops_apart(loops: &[&Loop2], by: f64) -> Option<Vec<bool>> {
    let boxes = loops
        .iter()
        .map(|lp| loop_box(lp, by / 100.0))
        .collect::<Option<Vec<_>>>()?;
    Some(apart_from_rest(&boxes, by))
}

/// Which of `holes` are proved more than `by` (mm) from every other hole and from `material`'s
/// loop, and inside it: their boxes that far apart from the other holes' and from the box of
/// each segment of `material`, and the start of each held by `material` ([`Loop2::holds`]).
/// Such a hole is a hole of the material as it is, whatever the booleans would make of the
/// others. `None` where a box is not read.
#[must_use]
pub fn holes_apart(material: &Loop2, holes: &[&Loop2], by: f64) -> Option<Vec<bool>> {
    let eps = by / 100.0;
    let boxes = holes
        .iter()
        .map(|lp| loop_box(lp, eps))
        .collect::<Option<Vec<_>>>()?;
    let sides = material
        .segs
        .iter()
        .map(|s| loop_box(&Loop2 { segs: vec![*s] }, eps))
        .collect::<Option<Vec<_>>>()?;
    Some(
        apart_from_rest(&boxes, by)
            .into_iter()
            .zip(boxes.iter().zip(holes))
            .map(|(free, (b, hole))| {
                free && sides.iter().all(|s| boxes_apart(b, s, by))
                    && hole
                        .segs
                        .first()
                        .is_some_and(|s| material.holds(s.start()) == Some(true))
            })
            .collect(),
    )
}

/// The same normalization carrying aligned data through reversals and splits.
///
/// # Errors
/// The geometric normalization's errors, or unaligned boundary data.
pub fn region_loops_with_data<T: Clone>(
    region: &Region2,
    outer: &[T],
    holes: &[Vec<T>],
    tol: f64,
) -> Result<RegionLoopsWithData<T>> {
    if outer.len() != region.outer.segs.len()
        || holes.len() != region.holes.len()
        || holes
            .iter()
            .zip(&region.holes)
            .any(|(data, lp)| data.len() != lp.segs.len())
    {
        return Err(refused("unaligned planar boundary data"));
    }
    let mut out = RegionLoopsWithData {
        material: Vec::new(),
        holes: Vec::new(),
    };
    let near = tol * 10.0;
    let oriented = |lp: &Loop2, data: &[T], ccw: bool| -> Result<LoopWithData<T>> {
        let positive = lp.signed_area()?.sign().ok_or(SolidError::Unsupported {
            operation: OP_LOOPS,
            reason: "a loop whose turning its area does not decide",
        })?;
        Ok(if positive == ccw {
            LoopWithData {
                boundary: lp.clone(),
                data: data.to_vec(),
            }
        } else {
            LoopWithData {
                boundary: lp.reversed(),
                data: data.iter().rev().cloned().collect(),
            }
        })
    };
    let loops = std::iter::once(oriented(&region.outer, outer, true))
        .chain(
            region
                .holes
                .iter()
                .zip(holes)
                .map(|(h, data)| oriented(h, data, false)),
        )
        .collect::<Result<Vec<_>>>()?;
    for lp in loops {
        let n = lp.boundary.segs.len();
        let short: Vec<bool> = lp
            .boundary
            .segs
            .iter()
            .map(|s| short_seg(s, near))
            .collect();
        let runs = short_runs(&short);
        let keyed = lp
            .boundary
            .segs
            .into_iter()
            .zip(lp.data)
            .zip(runs)
            .enumerate()
            .map(|(k, ((s, data), run))| ((s.start(), run, k), s, data))
            .collect();
        let along =
            |i: usize, j: usize| short.get(i).copied().unwrap_or(false) && (i + 1) % n.max(1) == j;
        for (piece, data) in
            simple_loops_with_data(keyed, |a: &(Point2, Option<usize>, usize), b| {
                let d = a.0.distance(b.0);
                match (a.1, b.1) {
                    (Some(x), Some(y)) if x == y => !along(a.2, b.2) && !along(b.2, a.2) && d < tol,
                    _ => d < near,
                }
            })
        {
            match piece.signed_area()?.sign() {
                Some(true) => out.material.push(LoopWithData {
                    boundary: piece,
                    data,
                }),
                Some(false) => out.holes.push(LoopWithData {
                    boundary: piece.reversed(),
                    data: data.into_iter().rev().collect(),
                }),
                None => {
                    return Err(SolidError::Unsupported {
                        operation: OP_LOOPS,
                        reason: "a loop whose turning its area does not decide",
                    })
                }
            }
        }
    }
    Ok(out)
}

/// What the areas of some regions, as simple loops, say of the area of their union.
#[derive(Clone, Copy, Debug, Default)]
pub struct AreaSpan {
    /// It is no less: the largest of the regions' pieces of material less that region's holes.
    least: f64,
    /// It is no more: all the material, overlaps counted twice.
    most: f64,
    /// How far either may be off: a thousandth of a millimetre along the outlines.
    slack: f64,
}

/// How far (mm) an outline may move in a planar boolean for [`AreaSpan`]: a hundred times the
/// kernel's zone tolerance, so that only a face lost or kept whole tells.
const OUTLINE_SLACK: f64 = 1e-3;

impl AreaSpan {
    /// Counts one region's loops in.
    ///
    /// # Errors
    ///
    /// Those of [`Loop2::signed_area`].
    pub fn add<T>(&mut self, loops: &RegionLoopsWithData<T>) -> Result<()> {
        let size = |lp: &LoopWithData<T>| Ok(lp.boundary.signed_area()?.value.abs());
        let mut largest = 0.0_f64;
        for lp in &loops.material {
            let area = size(lp)?;
            largest = largest.max(area);
            self.most += area;
        }
        for lp in &loops.holes {
            largest -= size(lp)?;
        }
        self.least = self.least.max(largest);
        self.slack += loops
            .material
            .iter()
            .chain(&loops.holes)
            .flat_map(|lp| &lp.boundary.segs)
            .map(|s| match *s {
                Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs(),
                _ => s.start().distance(s.end()),
            })
            .sum::<f64>()
            * OUTLINE_SLACK;
        Ok(())
    }

    /// Whether `area` can be that of `op` on regions of the spans `a` and `b`. The boolean can
    /// lose a face, or keep it whole, without an error, where an outline crosses another at a run
    /// of very short segments (SolidCraft #31849: a bend of 565 mm² less a hole of 18 mm² was
    /// nothing, and the bend went with the hole).
    #[must_use]
    pub fn allows(a: &Self, b: &Self, op: Boolean2d, area: f64) -> bool {
        let (least, most) = match op {
            Boolean2d::Union => (a.least.max(b.least), a.most + b.most),
            Boolean2d::Difference => (a.least - b.most, a.most),
            Boolean2d::Intersection => (0.0, a.most.min(b.most)),
            Boolean2d::ExclusiveOr | Boolean2d::Merge => (0.0, a.most + b.most),
        };
        let slack = a.slack + b.slack;
        area >= least - slack && area <= most + slack
    }
}

/// Closes a simple loop over each step no longer than `tol`, the tolerance of the body its face is
/// built in. Such a body takes the two ends of the step for one point but holds no edge between
/// them, so an outline cut into another face comes apart there: it runs back on itself, bounds
/// nothing, and the face is kept or lost whole (SolidCraft #31849). The two neighbours are made to
/// meet instead: a free-form neighbour is carried onto a line or a conic, which stays as it is, and
/// two of a kind meet halfway, so the loop run the other way is closed at the same point. No end
/// moves by more than the step. A step between two arcs stays, their ends being fixed by their
/// centres, and so do two or more short segments in a row: each is short, the run may not be.
pub fn close_short_steps<T>(lp: &mut LoopWithData<T>, tol: f64) {
    let n = lp.boundary.segs.len();
    if n < 4 || lp.data.len() != n {
        return;
    }
    let short: Vec<bool> = lp.boundary.segs.iter().map(|s| short_seg(s, tol)).collect();
    let is_short = |i: usize| short.get(i).copied().unwrap_or(true);
    let mut closed = vec![false; n];
    for (k, done) in closed.iter_mut().enumerate() {
        let before = if k == 0 { n - 1 } else { k - 1 };
        let after = if k + 1 == n { 0 } else { k + 1 };
        if !is_short(k) || is_short(before) || is_short(after) {
            continue;
        }
        let (Some(&prev), Some(&next)) =
            (lp.boundary.segs.get(before), lp.boundary.segs.get(after))
        else {
            continue;
        };
        let (from, to) = (prev.end(), next.start());
        let at = match (looseness(&prev), looseness(&next)) {
            (0, 0) => continue,
            (p, q) if p > q => to,
            (p, q) if p < q => from,
            _ => Point2::new(0.5 * (from.x + to.x), 0.5 * (from.y + to.y)),
        };
        if let Some(s) = lp.boundary.segs.get_mut(before) {
            *s = carried(&prev.reversed(), at).reversed();
        }
        if let Some(s) = lp.boundary.segs.get_mut(after) {
            *s = carried(&next, at);
        }
        *done = true;
    }
    let mut kept = closed.iter().map(|c| !c);
    lp.boundary.segs.retain(|_| kept.next().unwrap_or(true));
    let mut kept = closed.iter().map(|c| !c);
    lp.data.retain(|_| kept.next().unwrap_or(true));
}

/// How freely an end of `s` moves by a hair: an arc's not at all, a line's or a conic's with the
/// whole segment, a free-form segment's with its own end of the curve only.
fn looseness(s: &Seg2) -> u8 {
    match s {
        Seg2::Arc { .. } => 0,
        Seg2::Line { .. } | Seg2::Conic { .. } => 1,
        Seg2::Cubic { .. } | Seg2::Bezier { .. } => 2,
    }
}

/// `s` with its start carried to `at`, a free-form segment keeping its tangent there. An arc stays
/// as it is.
fn carried(s: &Seg2, at: Point2) -> Seg2 {
    let by = at - s.start();
    let mut s = *s;
    match &mut s {
        Seg2::Line { a, .. } | Seg2::Conic { a, .. } => *a = at,
        Seg2::Cubic { p0, p1, .. } => {
            *p0 = at;
            *p1 += by;
        }
        Seg2::Bezier { n, p } => {
            let inner = *n > 2;
            if let Some(q) = p.first_mut() {
                *q = at;
            }
            if let Some(q) = p.get_mut(1).filter(|_| inner) {
                *q += by;
            }
        }
        Seg2::Arc { .. } => {}
    }
    s
}

/// For each segment of a closed loop, the run of short segments its start belongs to, if any
/// (`short`, each segment's [`short_seg`]): a short segment's start and its end share the run, as
/// do a chain of short segments. The starts of one run are as close as the loop's points that
/// [`region_loops_with_data`] takes for one, but the loop runs along a short segment between its
/// two ends rather than passing a point twice, so they are not split; two starts of a run further
/// apart along the loop are split where they are one point, as any two points the loop passes
/// twice are.
fn short_runs(short: &[bool]) -> Vec<Option<usize>> {
    let n = short.len();
    let mut runs: Vec<Option<usize>> = vec![None; n];
    for (k, is_short) in short.iter().enumerate() {
        if n < 2 || !is_short {
            continue;
        }
        let next = (k + 1) % n.max(1);
        let run = runs.get(k).copied().flatten().unwrap_or(k);
        let old = runs.get(next).copied().flatten();
        for r in &mut runs {
            if r.is_some() && *r == old {
                *r = Some(run);
            }
        }
        for i in [k, next] {
            if let Some(r) = runs.get_mut(i) {
                *r = Some(run);
            }
        }
    }
    runs
}

/// Whether every point of `s` lies within `near` of its start, by a bound that holds for the
/// whole segment: a line's end; an arc's end where it turns at most half a turn (its farthest
/// point from the start), its diameter where it turns more; a Bézier's or a conic's control
/// points, whose hull holds it (a conic's only with a positive weight).
fn short_seg(s: &Seg2, near: f64) -> bool {
    let start = s.start();
    let within = |q: Point2| q.distance(start) < near;
    match *s {
        Seg2::Line { b, .. } => within(b),
        Seg2::Arc { radius, sweep, .. } => {
            if sweep.abs() <= std::f64::consts::PI {
                within(s.end())
            } else {
                2.0 * radius.abs() < near
            }
        }
        Seg2::Cubic { p1, p2, p3, .. } => [p1, p2, p3].into_iter().all(within),
        Seg2::Conic { apex, b, w, .. } => w > 0.0 && within(apex) && within(b),
        Seg2::Bezier { n, p } => p.iter().take(usize::from(n) + 1).all(|q| within(*q)),
    }
}

/// A loop's straight pieces, read from their curves, made to meet their neighbours: at each
/// vertex where an edge starts (`corners`, the vertex for the first piece of each edge) a line
/// ending a hair from the next piece is carried onto it, onto the next piece's start where that
/// is a curve (whose ends its curve fixes) and onto the vertex where both are lines. A boolean
/// that merges a vertex with a corner a hair away keeps each edge's curve and moves the vertex,
/// so the curves of two edges that share it end up to the edges' tolerance apart; read as they
/// are, the loop is no longer closed at a finer tolerance (SolidCraft #23209). `tols` holds the
/// tolerance each piece was read at (its edge's): a line end moves by no more than its own
/// tolerance, so a line stays within it of its curve. A join that would move a line further (a
/// line welded to a curve read at a looser tolerance) stays as read, and so do lines that would
/// shrink to a point.
pub fn weld_lines<T>(
    segs: &mut [(Option<VertexId>, Seg2, T)],
    corners: &[Option<Point2>],
    tols: &[f64],
) {
    let n = segs.len();
    for j in 0..n {
        let i = j.checked_sub(1).unwrap_or_else(|| n.saturating_sub(1));
        if i == j {
            continue;
        }
        let (
            Some(Some(vertex)),
            Some((_, prev, _)),
            Some((_, next, _)),
            Some(&tol_i),
            Some(&tol_j),
        ) = (
            corners.get(j),
            segs.get(i),
            segs.get(j),
            tols.get(i),
            tols.get(j),
        )
        else {
            continue;
        };
        let (prev, next) = (*prev, *next);
        if prev.end() == next.start() {
            continue;
        }
        let at = match (&prev, &next) {
            (Seg2::Line { .. }, Seg2::Line { .. }) => *vertex,
            (Seg2::Line { .. }, _) => next.start(),
            (_, Seg2::Line { .. }) => prev.end(),
            _ => continue,
        };
        let keeps = |s: &Seg2, a: Point2, b: Point2| !matches!(s, Seg2::Line { .. }) || a != b;
        if !keeps(&prev, prev.start(), at) || !keeps(&next, at, next.end()) {
            continue;
        }
        // a line end moves by at most the line's own tolerance
        let within = |s: &Seg2, from: Point2, tol: f64| {
            !matches!(s, Seg2::Line { .. }) || from.distance(at) <= tol
        };
        if !within(&prev, prev.end(), tol_i) || !within(&next, next.start(), tol_j) {
            continue;
        }
        if let Some((_, Seg2::Line { b, .. }, _)) = segs.get_mut(i) {
            *b = at;
        }
        if let Some((_, Seg2::Line { a, .. }, _)) = segs.get_mut(j) {
            *a = at;
        }
    }
}

/// The faces of the planar sheet `b` as regions of `frame`: each face's loops read exactly
/// ([`planar_pieces`], each span of a free-form curve a segment), split where a loop passes one
/// vertex twice (a cut-out touching the outline, material meeting at a corner), seen from the
/// face's normal turned to run counter-clockwise in the frame; counter-clockwise pieces are
/// material, the others holes of the smallest material piece of the face holding them
/// ([`Loop2::holds`]). The regions come in a canonical order: each loop starts at its smallest
/// start point (x, then y, each rounded to the grid of `tol` so rounding noise does not decide),
/// and holes and regions are sorted by that point, the larger first where two share it. `tol` (mm, at least the sheet's edges') is how far an edge's curve may end
/// from its vertices.
///
/// # Errors
///
/// `Unsupported` for a face not on a plane parallel to the frame, an edge not read exactly in
/// it, a hole held by no piece or not decided; those of the topology walk.
pub fn sheet_regions(k: &Kernel, b: &Brep, frame: &Frame, tol: f64) -> Result<SheetRegions> {
    planar_face_regions(k, b, frame, tol, |_, _| Ok(true))
}

/// As [`sheet_regions`], over the faces of `b` that `keep` keeps: it is asked each face with its
/// surface's natural unit normal (`None` for a face not on a plane) and keeps it, skips it or
/// refuses the read. A kept face must be on a plane parallel to the frame, else the read is
/// refused as in [`sheet_regions`].
///
/// # Errors
///
/// Those of [`sheet_regions`], and `keep`'s.
pub fn planar_face_regions(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    tol: f64,
    keep: impl Fn(FaceId, Option<Vec3>) -> Result<bool>,
) -> Result<SheetRegions> {
    let out = planar_face_regions_with_data(k, b, frame, tol, keep, |_, _| ())?;
    Ok(SheetRegions {
        regions: out.regions.into_iter().map(|r| r.region).collect(),
        touching: out.touching,
    })
}

/// Whether the boundary of the planar face `face` of `b` lies in `frame`'s plane: every vertex
/// within `tol` of it, and every edge at its quarter points too (within the edge's own tolerance
/// where that is wider). The vertices alone do not tell: a cone's or a cylinder's end disc has
/// one, on the seam, and a half disc two, so a plane through them that crosses the disc holds
/// every vertex of it.
///
/// # Errors
///
/// Those of the topology walk and of evaluating an edge's curve.
pub fn boundary_in_plane(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    frame: &Frame,
    tol: f64,
) -> Result<bool> {
    let off = |p: Point3, tol: f64| {
        let level = height(frame, p);
        level.is_nan() || level.abs() > tol
    };
    let loops = face_get_boundary_loops(b, face)?;
    for &e in &loops.edges {
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            if off(b.vertex(v)?.point, tol) {
                return Ok(false);
            }
        }
    }
    for &e in &loops.edges {
        let ed = b.edge(e)?;
        let Some(curve) = ed.curve.as_ref() else {
            continue;
        };
        let wide = tol.max(edge::tolerance(b, e)?);
        let (from, to) = (ed.interval.min(), ed.interval.max());
        for part in [0.25, 0.5, 0.75] {
            if off(curve.evaluate_point(k, from + (to - from) * part)?, wide) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Reads the same sheet, carrying data from each actual live edge through loop
/// splitting, reversal and canonical ordering. The callback receives the live edge ID
/// and whether its readback produced exactly one segment covering that edge;
/// false marks emitted subpieces.
///
/// # Errors
/// Those of the geometric sheet readback.
pub fn sheet_regions_with_data<T: Clone>(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    tol: f64,
    data: impl Fn(EdgeId, bool) -> T,
) -> Result<SheetRegionsWithData<T>> {
    planar_face_regions_with_data(k, b, frame, tol, |_, _| Ok(true), data)
}

/// [`sheet_regions_with_data`] over the faces `keep` keeps, as in [`planar_face_regions`].
///
/// # Errors
///
/// Those of [`sheet_regions_with_data`], and `keep`'s.
fn planar_face_regions_with_data<T: Clone>(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    tol: f64,
    keep: impl Fn(FaceId, Option<Vec3>) -> Result<bool>,
    data: impl Fn(EdgeId, bool) -> T,
) -> Result<SheetRegionsWithData<T>> {
    let (_, _, _, n) = super::profile::axes(frame);
    let mut work = READ_WORK;
    let mut owner: HashMap<VertexId, usize> = HashMap::new();
    let mut out = SheetRegionsWithData {
        regions: Vec::new(),
        touching: false,
    };
    for (f, face) in get_faces(b)?.into_iter().enumerate() {
        let surface = b
            .face(face)?
            .surface
            .as_ref()
            .ok_or_else(|| refused("a face without a surface"))?;
        let normal = match surface.kind() {
            SurfaceKind::Plane(plane) => Some(plane.evaluate_normal()),
            _ => None,
        };
        if !keep(face, normal)? {
            continue;
        }
        let Some(normal) = normal else {
            return Err(refused("a face not on a plane"));
        };
        let up = normal.dot(n);
        if up.abs() < 1.0 - 1e-9 {
            return Err(refused("a face not in the plane of the regions"));
        }
        let loops = face_get_boundary_loops(b, face)?;
        let mut pieces = Vec::new();
        let mut uses = loops.edges.iter().zip(&loops.orientations);
        for &count in &loops.edge_counts {
            let mut segs: Vec<(Option<VertexId>, Seg2, T)> = Vec::new();
            let mut tols: Vec<f64> = Vec::new();
            for (&e, o) in uses.by_ref().take(count) {
                let forward = matches!(o, OrientType::Same);
                let ed = b.edge(e)?;
                let curve = ed
                    .curve
                    .as_ref()
                    .ok_or_else(|| refused("an edge without a curve"))?;
                let (v0, v1) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
                let (Some(v0), Some(v1)) = (v0, v1) else {
                    return Err(refused("an edge without its vertices"));
                };
                let (p0, p1) = (b.vertex(v0)?.point, b.vertex(v1)?.point);
                let run = Run {
                    curve,
                    interval: ed.interval,
                    forward,
                    ends: if forward { [p0, p1] } else { [p1, p0] },
                };
                // no closer than the kernel holds the edge
                let tol = tol.max(edge::tolerance(b, e)?);
                let read = planar_pieces(k, &run, frame, tol, &mut work, true)
                    .or_else(|| short_line(k, &run, frame, tol).map(|s| vec![s]))
                    .ok_or_else(|| refused("an edge not read exactly in the plane"))?;
                // The callback's flag distinguishes one whole-edge segment from
                // emitted subpieces; merged source sets cannot name each subpiece.
                let whole = read.len() == 1;
                // the first piece of the edge starts on the use's first vertex
                let start = if forward { v0 } else { v1 };
                tols.extend(std::iter::repeat_n(tol, read.len()));
                segs.extend(
                    read.into_iter()
                        .enumerate()
                        .map(|(i, s)| ((i == 0).then_some(start), s, data(e, whole))),
                );
                for v in [v0, v1] {
                    out.touching |= *owner.entry(v).or_insert(f) != f;
                }
            }
            let corners = segs
                .iter()
                .map(|(v, _, _)| match v {
                    Some(v) => Ok(Some(to_local(frame, b.vertex(*v)?.point))),
                    None => Ok(None),
                })
                .collect::<Result<Vec<_>>>()?;
            weld_lines(&mut segs, &corners, &tols);
            for (piece, data) in simple_loops_with_data(segs, |a, b| a.is_some() && a == b) {
                pieces.push(if up > 0.0 {
                    LoopWithData {
                        boundary: piece,
                        data,
                    }
                } else {
                    LoopWithData {
                        boundary: piece.reversed(),
                        data: data.into_iter().rev().collect(),
                    }
                });
            }
        }
        let first = out.regions.len();
        let mut holes = Vec::new();
        for piece in pieces {
            match piece.boundary.signed_area()?.sign() {
                Some(true) => out.regions.push(RegionWithData {
                    region: Region2 {
                        outer: piece.boundary,
                        holes: Vec::new(),
                    },
                    outer: piece.data,
                    holes: Vec::new(),
                }),
                Some(false) => holes.push(piece),
                None => return Err(refused("a loop whose turning its area does not decide")),
            }
        }
        for hole in holes {
            let mid = hole
                .boundary
                .segs
                .first()
                .map(|s| s.point_at(0.5))
                .ok_or_else(|| refused("an empty loop"))?;
            let mut best: Option<(f64, usize)> = None;
            for (i, r) in out.regions.iter().enumerate().skip(first) {
                if r.region
                    .outer
                    .holds(mid)
                    .ok_or_else(|| refused("a hole whose place is not decided"))?
                {
                    let area = r.region.outer.signed_area()?.value;
                    if best.is_none_or(|(a, _)| area < a) {
                        best = Some((area, i));
                    }
                }
            }
            let (_, i) = best.ok_or_else(|| refused("a hole outside its face's material"))?;
            let region = out
                .regions
                .get_mut(i)
                .ok_or_else(|| refused("a hole outside its face's material"))?;
            region.region.holes.push(hole.boundary);
            region.holes.push(hole.data);
        }
    }
    canonical_with_data(&mut out.regions, tol)?;
    Ok(out)
}

/// One planar face of a body parallel to a frame, read as regions of the frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ParallelFace {
    /// The face's regions, outer loops counter-clockwise in the frame, holes clockwise, in
    /// canonical order.
    pub regions: Vec<Region2>,
    /// The face's level along the frame's normal (0 in the frame's plane).
    pub level: f64,
    /// Whether the face's outward normal is the frame's normal (`+n`).
    pub up: bool,
}

/// A body's faces seen along a frame's normal: the planar faces parallel to the frame, read as
/// regions, and the count of faces that are neither those nor walls along the normal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParallelFaces {
    /// The planar faces parallel to the frame, in the body's face order.
    pub faces: Vec<ParallelFace>,
    /// Faces along the normal: planes square to the frame and sweeps along `n` (a cylinder
    /// whose axis is along `n`).
    pub walls: usize,
    /// The other faces (a chamfer, a rounded edge, a slanted side): counted, not read.
    pub other: usize,
}

/// The faces of `b` seen along `frame`'s normal `n`: every planar face parallel to the frame read
/// exactly as regions of the frame (as [`sheet_regions`] reads a face, then in canonical order),
/// with its level along `n` and whether its outward normal (not its surface's) is `+n`; the faces along `n` (a plane
/// square to the frame, a surface swept along `n`) counted as walls and the rest as `other`.
/// `tol` (mm, at least the body's edges') is how far an edge's curve may end from its vertices.
///
/// # Errors
///
/// `Unsupported` for an edge of a parallel face not read exactly in the frame, a hole held by no
/// piece or not decided; those of the topology walk and the surface queries.
pub fn parallel_faces(k: &Kernel, b: &Brep, frame: &Frame, tol: f64) -> Result<ParallelFaces> {
    let (o, _, _, n) = super::profile::axes(frame);
    let mut out = ParallelFaces::default();
    for face in get_faces(b)? {
        let surface = b
            .face(face)?
            .surface
            .as_ref()
            .ok_or_else(|| refused("a face without a surface"))?;
        if let SurfaceKind::Plane(plane) = surface.kind() {
            let up = plane.evaluate_normal().dot(n);
            if up.abs() >= 1.0 - 1e-9 {
                // this face alone, read as `sheet_regions` reads each face, in canonical order
                let regions = planar_face_regions(k, b, frame, tol, |g, _| Ok(g == face))?.regions;
                let (point, _, _) = plane.is_planar();
                // the face's outward side, not its surface's normal: a boolean keeps a face on a
                // surface facing the other way (a recess floor on the pocket tool's bottom)
                let natural = super::measure::outward_is_natural(b, face)
                    .ok_or_else(|| refused("a face whose outward side is not known"))?;
                out.faces.push(ParallelFace {
                    regions,
                    level: (point - o).dot(n),
                    up: (up > 0.0) == natural,
                });
                continue;
            }
            if up.abs() <= 1e-9 {
                out.walls += 1;
                continue;
            }
        } else if surface.is_parallel_to_vector(k, n)? {
            out.walls += 1;
            continue;
        }
        out.other += 1;
    }
    Ok(out)
}

/// `regions` in their canonical order, whatever order the sheet's faces, loops and edges came in:
/// every arc starts at an angle in (-π, π] (a loop reversed for a face seen from below starts
/// each arc at its old end, `start + sweep`, which can lie past either end), each loop starts at
/// its smallest start point and the holes of a region and the regions are sorted by that point,
/// the larger loop first where two share it. Points compare by
/// [`point_key`] on the grid of `tol`, so coordinates that differ by rounding only (a vertical
/// edge whose ends' x differ in the last bits) compare equal and the next coordinate decides.
fn canonical_with_data<T>(regions: &mut Vec<RegionWithData<T>>, tol: f64) -> Result<()> {
    let mut keyed = Vec::new();
    for mut r in std::mem::take(regions) {
        let key = start_at_smallest_with_data(&mut r.region.outer, &mut r.outer, tol)?;
        if r.holes.len() != r.region.holes.len() {
            return Err(refused("unaligned planar boundary data"));
        }
        let mut holes = Vec::new();
        for (mut h, mut data) in std::mem::take(&mut r.region.holes)
            .into_iter()
            .zip(std::mem::take(&mut r.holes))
        {
            let k = start_at_smallest_with_data(&mut h, &mut data, tol)?;
            holes.push((k, h, data));
        }
        holes.sort_by(|a, b| by_key(&a.0, &b.0));
        let (loops, data) = holes.into_iter().map(|(_, h, data)| (h, data)).unzip();
        r.region.holes = loops;
        r.holes = data;
        keyed.push((key, r));
    }
    keyed.sort_by(|a, b| by_key(&a.0, &b.0));
    regions.extend(keyed.into_iter().map(|(_, r)| r));
    Ok(())
}

/// [`canonical_with_data`] for regions that carry no segment data.
pub fn canonical(regions: &mut Vec<Region2>, tol: f64) -> Result<()> {
    let mut with: Vec<RegionWithData<()>> = std::mem::take(regions)
        .into_iter()
        .map(|region| RegionWithData {
            outer: vec![(); region.outer.segs.len()],
            holes: region
                .holes
                .iter()
                .map(|h| vec![(); h.segs.len()])
                .collect(),
            region,
        })
        .collect();
    canonical_with_data(&mut with, tol)?;
    regions.extend(with.into_iter().map(|r| r.region));
    Ok(())
}

/// A point's sort key on the grid of step `tol`: its x and y rounded to the nearest multiple of
/// `tol` (as `x / tol` rounded half away from zero), then its exact x and y. Comparing keys
/// lexicographically with `total_cmp` is a total order. Two points whose coordinates differ by
/// much less than `tol` get the same rounded coordinates, unless one lies within that difference
/// of a cell boundary, a half-odd multiple of `tol` (round coordinates sit at cell centres, not
/// on boundaries); the exact coordinates then break the tie between points of one cell, which
/// are within `tol` of each other in both coordinates. A `tol` that is not positive and finite
/// leaves the exact coordinates alone to decide. A coordinate a hair under zero rounds to -0, which
/// `total_cmp` orders before 0: adding 0 makes every zero cell +0, so the cell at zero is one
/// cell and points straddling an axis are ordered by the next coordinate.
fn point_key(p: Point2, tol: f64) -> [f64; 4] {
    let cell = |c: f64| {
        if tol > 0.0 && tol.is_finite() {
            (c / tol).round() + 0.0
        } else {
            0.0
        }
    };
    [cell(p.x), cell(p.y), p.x, p.y]
}

fn by_point(a: &[f64; 4], b: &[f64; 4]) -> std::cmp::Ordering {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.total_cmp(y))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// A loop's sort key: the [`point_key`] of its first start point and the size of its area.
type Key = ([f64; 4], f64);

fn by_key(a: &Key, b: &Key) -> std::cmp::Ordering {
    by_point(&a.0, &b.0).then(b.1.total_cmp(&a.1))
}

/// Starts each arc of `lp` at its angle in (-π, π] ([`principal`]: one already in range keeps
/// its bits), then turns `lp` to start at the segment whose start point has the smallest
/// [`point_key`] on the grid of `tol` (the first such), and returns that key with the size of
/// the loop's area.
fn start_at_smallest_with_data<T>(lp: &mut Loop2, data: &mut Vec<T>, tol: f64) -> Result<Key> {
    if lp.segs.len() != data.len() {
        return Err(refused("unaligned planar boundary data"));
    }
    for s in &mut lp.segs {
        if let Seg2::Arc { start, .. } = s {
            *start = principal(*start);
        }
    }
    let mut best: Option<(usize, [f64; 4])> = None;
    for (i, s) in lp.segs.iter().enumerate() {
        let k = point_key(s.start(), tol);
        if best.is_none_or(|(_, q)| by_point(&k, &q).is_lt()) {
            best = Some((i, k));
        }
    }
    let (i, k) = best.ok_or_else(|| refused("an empty loop"))?;
    let segs = std::mem::take(&mut lp.segs);
    let (before, after): (Vec<_>, Vec<_>) = segs.into_iter().enumerate().partition(|(j, _)| *j < i);
    lp.segs = after.into_iter().chain(before).map(|(_, s)| s).collect();
    let values = std::mem::take(data);
    let (before, after): (Vec<_>, Vec<_>) =
        values.into_iter().enumerate().partition(|(j, _)| *j < i);
    *data = after
        .into_iter()
        .chain(before)
        .map(|(_, value)| value)
        .collect();
    Ok((k, lp.signed_area()?.value.abs()))
}

fn outline_refused(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP_OUTLINE,
        reason,
    }
}

fn clean_point(p: Point3) -> Result<[f64; 3]> {
    let out = [p.x + 0.0, p.y + 0.0, p.z + 0.0];
    if !out.iter().all(|c| c.is_finite()) {
        return Err(outline_refused("non-finite outline coordinate"));
    }
    Ok(out)
}

fn clean_vec(v: Vec3) -> Result<[f64; 3]> {
    let out = [v.x + 0.0, v.y + 0.0, v.z + 0.0];
    if !out.iter().all(|c| c.is_finite()) {
        return Err(outline_refused("non-finite outline direction"));
    }
    Ok(out)
}

fn full_circle_loop(
    frame: &Frame,
    axis: [f64; 3],
    segs: &[Seg2],
) -> Result<Option<OutlineSegment>> {
    let Some(
        first @ Seg2::Arc {
            center: c0,
            radius: r0,
            sweep: s0,
            ..
        },
    ) = segs.first()
    else {
        return Ok(None);
    };
    if !(*r0 > 0.0 && r0.is_finite() && s0.is_finite() && *s0 != 0.0) {
        return Ok(None);
    }
    let same_circle_tol = 1e-12 * (1.0 + *r0 + c0.x.abs().max(c0.y.abs()));
    let sign = s0.signum();
    let mut total_sweep = 0.0;
    for seg in segs {
        let Seg2::Arc {
            center,
            radius,
            sweep,
            ..
        } = *seg
        else {
            return Ok(None);
        };
        if !(radius.is_finite()
            && sweep.is_finite()
            && sweep != 0.0
            && sweep.signum() == sign
            && center.distance(*c0) <= same_circle_tol
            && (radius - *r0).abs() <= same_circle_tol)
        {
            return Ok(None);
        }
        total_sweep += sweep;
    }
    let angular_tol = 1e-9;
    if (total_sweep.abs() - std::f64::consts::TAU).abs() > angular_tol {
        return Ok(None);
    }
    let center = clean_point(to_world(frame, *c0, 0.0))?;
    let start = clean_point(to_world(frame, first.start(), 0.0))?;
    Ok(Some(OutlineSegment::Circle {
        center,
        radius: *r0 + 0.0,
        axis,
        start,
        sweep_rad: sign * std::f64::consts::TAU,
    }))
}

fn check_analytic_source(b: &Brep, edge_id: EdgeId, seg: &Seg2) -> Result<()> {
    let curve = b
        .edge(edge_id)?
        .curve
        .as_ref()
        .ok_or_else(|| outline_refused("an edge without a curve"))?;
    match (seg, curve.kind()) {
        (Seg2::Line { .. }, CurveKind::Line(_)) => Ok(()),
        (Seg2::Arc { .. }, CurveKind::Ellipse(e)) if e.circle && e.radius_x == e.radius_y => Ok(()),
        (Seg2::Arc { .. }, CurveKind::BSpline(bs)) if bs.is_rational()? => Ok(()),
        _ => Err(outline_refused(
            "free-form curve; only lines, arcs and circles are supported",
        )),
    }
}

fn loop_to_outline(
    b: &Brep,
    frame: &Frame,
    axis: [f64; 3],
    lp: &Loop2,
    sources: &[EdgeId],
) -> Result<Vec<OutlineSegment>> {
    if lp.segs.is_empty() {
        return Err(outline_refused("an empty boundary loop"));
    }
    if lp.segs.len() != sources.len() {
        return Err(outline_refused("unaligned planar boundary data"));
    }
    for (seg, &edge_id) in lp.segs.iter().zip(sources) {
        check_analytic_source(b, edge_id, seg)?;
    }
    if let Some(circle) = full_circle_loop(frame, axis, &lp.segs)? {
        return Ok(vec![circle]);
    }
    let mut out = Vec::new();
    for seg in &lp.segs {
        match *seg {
            Seg2::Line { a, b } => {
                out.push(OutlineSegment::Line {
                    a: clean_point(to_world(frame, a, 0.0))?,
                    b: clean_point(to_world(frame, b, 0.0))?,
                });
            }
            Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            } => {
                if !(radius.is_finite() && radius > 0.0 && sweep.is_finite() && sweep != 0.0) {
                    return Err(outline_refused("degenerate arc segment"));
                }
                let center_3d = clean_point(to_world(frame, center, 0.0))?;
                let start_3d = clean_point(to_world(frame, seg.start(), 0.0))?;
                let angular_tol = 1e-9;
                if (sweep.abs() - std::f64::consts::TAU).abs() <= angular_tol {
                    out.push(OutlineSegment::Circle {
                        center: center_3d,
                        radius: radius + 0.0,
                        axis,
                        start: start_3d,
                        sweep_rad: sweep.signum() * std::f64::consts::TAU,
                    });
                } else {
                    out.push(OutlineSegment::Arc {
                        center: center_3d,
                        radius: radius + 0.0,
                        axis,
                        start: start_3d,
                        sweep_rad: sweep + 0.0,
                    });
                }
            }
            Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => {
                return Err(outline_refused(
                    "free-form curve; only lines, arcs and circles are supported",
                ));
            }
        }
    }
    Ok(out)
}

/// One analytic planar face of `b` read as exact 3D outline regions (outer loops counter-clockwise
/// about the face's outward unit normal, hole loops clockwise) in model millimetres. Only analytic
/// lines, arcs and full circles are emitted; free-form edges and non-planar faces are refused.
///
/// # Errors
/// `Unsupported` for a non-analytic face, a face whose outward side is not known, a face with more
/// than [`MAX_FACE_OUTLINE_EDGES`] edges, a free-form boundary curve, or a boundary not read
/// exactly; those of the topology walk.
pub fn planar_face_outline(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    tol: f64,
) -> Result<PlanarFaceOutline> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(outline_refused("tolerance must be positive and finite"));
    }
    let surface = b
        .face(face)?
        .surface
        .as_ref()
        .ok_or_else(|| outline_refused("a face without a surface"))?;
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Err(outline_refused("face is not an analytic plane"));
    };
    let loops = face_get_boundary_loops(b, face)?;
    if loops.edges.len() > MAX_FACE_OUTLINE_EDGES {
        return Err(outline_refused("face exceeds the 4096-edge budget"));
    }
    if loops.edge_counts.is_empty() || loops.edge_counts.contains(&0) {
        return Err(outline_refused("face has an empty or vertex boundary loop"));
    }
    let (origin, _, _) = plane.is_planar();
    let natural_normal = plane.evaluate_normal();
    let natural = super::measure::outward_is_natural(b, face)
        .ok_or_else(|| outline_refused("a face whose outward side is not known"))?;
    let outward = (if natural {
        natural_normal
    } else {
        -natural_normal
    })
    .unitize()
    .map_err(|_| outline_refused("face has no usable plane normal"))?;
    let frame = super::measure::frame_from_normal(origin, outward)
        .ok_or_else(|| outline_refused("face has no usable plane frame"))?;
    let axis = clean_vec(outward)?;
    let origin_arr = clean_point(origin)?;
    let read = planar_face_regions_with_data(k, b, &frame, tol, |f, _| Ok(f == face), |e, _| e)?;
    if read.regions.is_empty() {
        return Err(outline_refused("face has no outer loop"));
    }
    let mut regions = Vec::new();
    for r in &read.regions {
        let outer = loop_to_outline(b, &frame, axis, &r.region.outer, &r.outer)?;
        if r.region.holes.len() != r.holes.len() {
            return Err(outline_refused("unaligned planar boundary data"));
        }
        let mut holes = Vec::new();
        for (h, h_sources) in r.region.holes.iter().zip(&r.holes) {
            holes.push(loop_to_outline(b, &frame, axis, h, h_sources)?);
        }
        regions.push(OutlineRegion { outer, holes });
    }
    Ok(PlanarFaceOutline {
        origin: origin_arr,
        normal: axis,
        regions,
    })
}

#[cfg(test)]
mod outline_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::f64::consts::PI;

    use super::*;

    #[test]
    fn full_circle_loop_does_not_coalesce_offset_centres() {
        let frame = Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let axis = [0.0, 0.0, 1.0];
        let segs = [
            Seg2::Arc {
                center: Point2::new(0.0, 0.0),
                radius: 1000.0,
                start: 0.0,
                sweep: PI,
            },
            Seg2::Arc {
                center: Point2::new(0.001, 0.0),
                radius: 1000.0,
                start: PI,
                sweep: PI,
            },
        ];
        assert_eq!(full_circle_loop(&frame, axis, &segs).unwrap(), None);
    }

    #[test]
    fn planar_face_outline_refuses_face_with_unknown_outward_side() {
        let mut k = Kernel::new(&crate::kernel::KernelOptions::default());
        let mut brep = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            10.0,
            5.0,
        )
        .unwrap();
        let face = get_faces(&brep).unwrap()[0];
        let fu = crate::topology::face::p2::upward_faceuse(&brep, face)
            .unwrap()
            .unwrap();
        let fu_rec = brep.faceuse_mut(fu).unwrap();
        fu_rec.shell = None;
        fu_rec.mate = None;
        assert_eq!(crate::prism::measure::outward_is_natural(&brep, face), None);
        let err = planar_face_outline(&k, &brep, face, 1e-6).unwrap_err();
        assert!(
            matches!(
                err,
                SolidError::Unsupported {
                    operation: OP_OUTLINE,
                    reason: "a face whose outward side is not known",
                }
            ),
            "expected outward-side refusal, got {err:?}"
        );
    }
}
