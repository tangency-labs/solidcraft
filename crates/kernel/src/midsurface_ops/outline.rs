//! The exact round edges of a drafted wall's mid-sheet: its outline, and the holes through it,
//! where the walls that close it meet the halfway plane.
//!
//! A drafted wall's two faces are tilted to its halfway plane, so a round edge of either is seen
//! there as an ellipse that is not the sheet's own edge. The sheet is first found as a polygon,
//! from points on both faces' edges, which is enough to say *which* wall every side of it comes
//! from ([`sides_of`]). The sheet's edge is then that wall's own section by the halfway plane
//! ([`exact_outline`]): a cylinder's is an exact circle or ellipse
//! ([`plane_meets_cylinder`]), so is a cone's the plane cuts right across (a hole or a corner
//! with a draft of its own), a plane's a straight line. Two neighbouring walls' sections meet
//! where the straight edge the walls share crosses the plane, which is exact even where the
//! sections are tangent (a rounded corner), and a round wall with no such neighbour ends where
//! its section crosses the straight side beside it. A side no exact section is known for keeps
//! its polygon's corners.
//!
//! Main's `solidcore::surface::mid_outline` (#38637), which scx has no counterpart of
//! yet (row PF11836, planned for scx-bodyq): this copy goes when it has. It
//! takes how near is near as a [`Near`] where main takes the kernel's zone tolerance, and tells
//! which way round a polygon runs by its area against [`ONE_POINT`] over its length.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcraft_math::det;
use solidcraft_math::prelude::*;
use solidcraft_math::vector::length_and_unit;
use solidcraft_values::{Loop2, Seg2, Vec2};

use super::{Error, Frame, MAX_CORNERS, Near, OutwardPlane, PlaneCylinder, Result, in_frame, p3, plane_meets_cylinder, v3};

/// The refusal of what `question` was given, with the `reason`.
fn bad(question: &str, reason: &str) -> Error {
    Error::refusal(format!("{question}: {reason}"))
}

/// What the refusals of [`sides_of`] and [`exact_outline`] call their questions.
const SIDES_OF: &str = "the walls a sheet's sides come from";
const OUTLINE: &str = "a sheet's round edges";

/// Refuses for `question` a polygon of fewer than three or more than [`MAX_CORNERS`] corners.
fn corner_count(question: &str, n: usize) -> Result<()> {
    if (3..=MAX_CORNERS).contains(&n) { Ok(()) } else { Err(bad(question, "a polygon has three or more corners, and not too many")) }
}

/// Points of an outline nearer than this (mm) are one point: a side no longer has no direction,
/// and none is made. As near as a sheet's corners are brought together where it is built.
const ONE_POINT: f64 = 1e-7;

/// The most one side of the polygon may turn about the curve it stands for (radians, three
/// eighths of the way round): past that, which way it goes round the curve is a guess.
const MOST_TURN: f64 = 0.75 * PI;

/// A cone's section ([`cone_section`]) whose `D` is no more than this is no ellipse: the plane
/// runs along a ruling. Main's `EFF_ZERO`.
const NO_ELLIPSE: f64 = 1e-12;

/// A straight piece of a face's edge as the polygon was read from it: its two ends in the
/// sheet's frame, and the wall across that edge (an index into the caller's walls).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RimPiece {
    /// Where the piece starts.
    pub from: [f64; 2],
    /// Where it ends.
    pub to: [f64; 2],
    /// The wall across the edge.
    pub wall: usize,
}

/// A wall that closes a sheet: a face that runs from one of the wall's two faces to the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClosingWall {
    /// A plane: its section is a straight line.
    Flat,
    /// A cylinder.
    Round {
        /// A point on the axis.
        axis_point: [f64; 3],
        /// The axis (any nonzero length).
        axis: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// A cone.
    Cone {
        /// The apex.
        apex: [f64; 3],
        /// The axis, pointing from the apex into the cone (any nonzero length).
        axis: [f64; 3],
        /// The angle between the axis and the cone's side, radians, between 0 and a right angle.
        half_angle: f64,
    },
}

/// A straight edge two closing walls share, which runs from one face of the wall to the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharedEdge {
    /// The two walls (indices).
    pub walls: [usize; 2],
    /// The edge's two ends.
    pub ends: [[f64; 3]; 2],
}

/// The distance from `p` to the segment from `a` to `b`.
fn off_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let at = |q: Vec2| scx_num::vector2d::Point2::new(q.x, q.y);
    let (nearest, _) = scx_num::line::nearest_on_segment_2d(at(p), at(a), at(b));
    p.dist(Vec2::new(nearest.x, nearest.y))
}

/// Which wall each side of the polygon `corners` comes from (each side by its first corner's
/// index): the wall of the piece in `rims` the whole side lies on, within `slack`, the nearest
/// when several hold it. `None` for a side on no piece (an edge whose wall does not close the
/// sheet). A side no longer than `slack`, which could lie on any piece near it, is taken with the
/// side before it.
///
/// # Errors
/// A refusal ([`Error`]) of fewer than three or too many corners, a corner or piece that is not
/// finite, or a `slack` that is negative or not finite.
pub fn sides_of(corners: &[[f64; 2]], rims: &[RimPiece], slack: f64) -> Result<Vec<Option<usize>>> {
    corner_count(SIDES_OF, corners.len())?;
    if !(slack.is_finite() && slack >= 0.0) {
        return Err(bad(SIDES_OF, "the slack is a finite length, zero or more"));
    }
    let corners: Vec<Vec2> = corners.iter().copied().map(Vec2::from).collect();
    let rims: Vec<(Vec2, Vec2, usize)> = rims.iter().map(|r| (r.from.into(), r.to.into(), r.wall)).collect();
    if !(corners.iter().all(|p| p.is_finite()) && rims.iter().all(|(from, to, _)| from.is_finite() && to.is_finite())) {
        return Err(bad(SIDES_OF, "the corners and the edges' points must be finite"));
    }
    // Only the pieces near the polygon: a face with many holes has as many edges elsewhere.
    let bounds = |points: &mut dyn Iterator<Item = f64>| points.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let (left, right) = bounds(&mut corners.iter().map(|p| p.x));
    let (low, high) = bounds(&mut corners.iter().map(|p| p.y));
    let rims: Vec<(Vec2, Vec2, usize)> = rims
        .into_iter()
        .filter(|(from, to, _)| {
            from.x.min(to.x) <= right + slack
                && from.x.max(to.x) >= left - slack
                && from.y.min(to.y) <= high + slack
                && from.y.max(to.y) >= low - slack
        })
        .collect();
    let nexts = corners.iter().cycle().skip(1);
    // Each side's wall, or `None` for a side too short to tell.
    let read = corners
        .iter()
        .zip(nexts)
        .map(|(a, b)| {
            if a.dist(*b) <= slack {
                return None;
            }
            let mut best: Option<(f64, usize)> = None;
            for (from, to, wall) in &rims {
                // Past the piece's box: no need to measure.
                let clear = |lo: f64, hi: f64, s: f64, t: f64| s.min(t) < lo.min(hi) - slack || s.max(t) > lo.max(hi) + slack;
                if clear(from.x, to.x, a.x, b.x) || clear(from.y, to.y, a.y, b.y) {
                    continue;
                }
                let off = off_segment(*a, *from, *to).max(off_segment(*b, *from, *to));
                if off <= slack && best.is_none_or(|(d, _)| off < d) {
                    best = Some((off, *wall));
                }
            }
            Some(best.map(|(_, wall)| wall))
        })
        .collect::<Vec<_>>();
    // Going round from the last side that can be told, so the first short ones have one before.
    let mut before = read.iter().rev().find_map(|s| *s).flatten();
    Ok(read
        .into_iter()
        .map(|s| {
            if let Some(told) = s {
                before = told;
            }
            before
        })
        .collect())
}

/// A round wall's section in the sheet's frame: `centre + u cos t + v sin t`, `v` a quarter turn
/// on from `u` counter-clockwise.
#[derive(Clone, Copy)]
struct Section {
    centre: Vec2,
    u: Vec2,
    v: Vec2,
    /// The shorter semi-axis: a cylinder's radius, and the circle's.
    radius: f64,
    /// Whether the section is the circle of that radius, within the zone tolerance.
    circle: bool,
}

impl Section {
    /// Coordinates along `u` and `v` of a vector in the plane: a point of the section is one
    /// from its centre.
    fn along(&self, d: Vec2) -> Vec2 {
        let turn = self.u.cross(self.v);
        Vec2::new(d.cross(self.v) / turn, self.u.cross(d) / turn)
    }

    fn angle(&self, p: Vec2) -> f64 {
        let at = self.along(p - self.centre);
        det::atan2(at.y, at.x)
    }

    fn at(&self, t: f64) -> Vec2 {
        self.centre + self.u * det::cos(t) + self.v * det::sin(t)
    }

    /// Whether `p` lies on the section within `tol`: its offset as a share of the section's size
    /// there, times the longer semi-axis, is no less than its distance.
    fn holds(&self, p: Vec2, tol: f64) -> bool {
        let share = self.along(p - self.centre).len() - 1.0;
        share.abs() * self.u.len().max(self.v.len()) <= tol
    }

    /// Where the section crosses the line through `a` and `b`, the crossing nearest `near`; none
    /// where the line misses it.
    fn crossing(&self, a: Vec2, b: Vec2, near: Vec2) -> Option<Vec2> {
        let (p, d) = (self.along(a - self.centre), self.along(b - a));
        // |p + s d| = 1, read from the foot of the centre on the line: no difference of squares.
        let size = d.len();
        if !(size.is_finite() && size > 0.0) {
            return None;
        }
        let unit = d / size;
        let foot = p.dot(unit);
        let off = p.cross(unit);
        let inside = (1.0 - off) * (1.0 + off);
        if inside.is_nan() || inside <= 0.0 {
            return None;
        }
        let half = det::sqrt(inside);
        let point = |s: f64| a + (b - a) * ((s - foot) / size);
        let (x, y) = (point(half), point(-half));
        let nearest = if x.dist(near) <= y.dist(near) { x } else { y };
        nearest.is_finite().then_some(nearest)
    }

    /// The whole section, counter-clockwise.
    fn whole(&self) -> Loop2 {
        let segs = if self.circle {
            // Two halves, as a round hole's edge comes to a sheet from a wall's flat face.
            let half = |start| Seg2::Arc { center: self.centre, radius: self.radius, start, sweep: PI };
            vec![half(0.0), half(PI)]
        } else {
            self.conics(self.at(0.0), self.at(0.0), 0.0, TAU)
        };
        Loop2 { segs }
    }

    /// The section from `from`, at the angle `start`, on by `sweep` to `to`.
    fn arc(&self, from: Vec2, to: Vec2, start: f64, sweep: f64) -> Vec<Seg2> {
        if self.circle {
            let r = from - self.centre;
            return vec![Seg2::Arc { center: self.centre, radius: self.radius, start: det::atan2(r.y, r.x), sweep }];
        }
        self.conics(from, to, start, sweep)
    }

    /// As exact rational quadratic arcs of at most a quarter turn each: between the angles `s`
    /// and `t` the control point stands at the middle angle, `1 / cos((t - s) / 2)` from the
    /// centre, weighted by that cosine (the affine image of a circle's arc).
    fn conics(&self, from: Vec2, to: Vec2, start: f64, sweep: f64) -> Vec<Seg2> {
        let pieces = [1.0, 2.0, 3.0].into_iter().find(|n| sweep.abs() <= n * FRAC_PI_2 * (1.0 + 1e-12)).unwrap_or(4.0);
        let step = sweep / pieces;
        let w = det::cos(step * 0.5);
        let mut segs = Vec::new();
        let mut a = from;
        for k in [0.0, 1.0, 2.0, 3.0] {
            if k >= pieces {
                break;
            }
            let b = if k + 1.0 >= pieces { to } else { self.at(start + step * (k + 1.0)) };
            let middle = self.at(start + step * (k + 0.5));
            let apex = self.centre + (middle - self.centre) / w;
            segs.push(Seg2::Conic { a, apex, b, w });
            a = b;
        }
        segs
    }
}

/// The least turn from the angle `from` to the angle `to`, signed.
fn turn(from: f64, to: f64) -> f64 {
    let t = (to - from).rem_euclid(TAU);
    if t > PI { t - TAU } else { t }
}

/// Consecutive sides of the polygon from one wall: the corners from the first side's start to the
/// last one's end.
struct Run {
    wall: Option<usize>,
    points: Vec<Vec2>,
}

/// The polygon's sides in runs, going round, each from another wall than the one before it; one
/// run when they are all from one.
fn runs(corners: &[Vec2], sides: &[Option<usize>]) -> Vec<Run> {
    let n = corners.len();
    let first = sides.iter().zip(sides.iter().cycle().skip(n.saturating_sub(1))).position(|(s, before)| s != before).unwrap_or(0);
    let mut out: Vec<Run> = Vec::new();
    let ends = corners.iter().cycle().skip(first + 1);
    let from = corners.iter().cycle().skip(first);
    let walls = sides.iter().cycle().skip(first);
    for (((a, b), wall), _) in from.zip(ends).zip(walls).zip(0..n) {
        match out.last_mut() {
            Some(run) if run.wall == *wall => run.points.push(*b),
            _ => out.push(Run { wall: *wall, points: vec![*a, *b] }),
        }
    }
    out
}

/// Whether the loop runs counter-clockwise; `None` where it encloses no more than [`ONE_POINT`]
/// over its length.
fn way_round(lp: &Loop2) -> Option<bool> {
    let (area, length) = (lp.signed_area(), lp.segs.iter().map(|s| s.start().dist(s.end())).sum::<f64>());
    (area.abs() > ONE_POINT * length).then_some(area > 0.0)
}

/// Appends the straight sides through `points`, leaving out those with no length.
fn push_lines(segs: &mut Vec<Seg2>, points: impl IntoIterator<Item = Vec2>) {
    let mut points = points.into_iter();
    let Some(mut a) = points.next() else { return };
    for b in points {
        if a.dist(b) > ONE_POINT {
            segs.push(Seg2::Line { a, b });
            a = b;
        }
    }
}

/// Where a sheet's outline is taken from ([`exact_outline`]).
#[derive(Debug, Clone, Copy)]
pub struct SheetOutline<'a> {
    /// The polygon's corners in order, in the sheet's frame.
    pub corners: &'a [[f64; 2]],
    /// The wall each side comes from ([`sides_of`]).
    pub sides: &'a [Option<usize>],
    /// Whether the straight sides stand where they are: joints with other sheets, or the faces
    /// closing the wall, have placed them. Otherwise an outline all of whose sides come from
    /// walls that meet their neighbours in shared edges takes its straight sides from those too.
    pub placed: bool,
}

/// The exact loop of the sheet's outline `outline` (or of a hole through it), running the same
/// way round: every stretch of sides that comes from a cylinder or a cone of `walls` becomes that
/// wall's section by the plane of `frame`, a circular arc where the plane is square to its axis
/// (the circle within the zone tolerance of the section) and an ellipse's exact arcs elsewhere.
/// An outline of flat walls alone, all meeting their neighbours in shared edges and not placed,
/// is the polygon through the points those edges cross the plane at: a window whose sides lean
/// is as wide there as it is halfway through the wall, not as at its narrower opening.
///
/// A stretch ends where the straight edge its wall shares with the next (of `edges`) crosses the
/// plane, when a straight side beside it holds that point (within the zone tolerance); otherwise
/// where the section crosses that side, no farther from the polygon's corner than the chord
/// there is long. A stretch with an end neither gives keeps the polygon's corners, as every side
/// from no wall does. `None` when nothing is replaced: the polygon is all that is known, or is
/// already the exact one.
///
/// # Errors
/// A refusal ([`Error`]) of fewer than three or too many corners, another number of sides
/// than corners, a side or edge naming a wall not given, a cone's angle not between 0 and a right
/// angle, or input that is not finite; those of [`plane_meets_cylinder`].
pub fn exact_outline(frame: &Frame, walls: &[ClosingWall], edges: &[SharedEdge], outline: &SheetOutline<'_>, near: &Near) -> Result<Option<Loop2>> {
    corner_count(OUTLINE, outline.corners.len())?;
    if outline.sides.len() != outline.corners.len() {
        return Err(bad(OUTLINE, "an outline has as many sides as corners"));
    }
    if !(outline.sides.iter().flatten().all(|w| *w < walls.len()) && edges.iter().flat_map(|e| e.walls).all(|w| w < walls.len())) {
        return Err(bad(OUTLINE, "a side or an edge names a wall that is not given"));
    }
    let given: Vec<Vec2> = outline.corners.iter().copied().map(Vec2::from).collect();
    if !given.iter().all(|p| p.is_finite()) {
        return Err(bad(OUTLINE, "the corners must be finite"));
    }
    let zone = near.coincidence().mm();
    let outward = v3(frame.x).cross(v3(frame.y));
    let plane = OutwardPlane { point: frame.origin, outward: [outward.x, outward.y, outward.z] };
    // The walls' sections, those the outline has a side of.
    let mut sections: Vec<Option<Section>> = Vec::new();
    for (i, wall) in walls.iter().enumerate() {
        sections.push(match *wall {
            ClosingWall::Round { axis_point, axis, radius } if outline.sides.contains(&Some(i)) => {
                section(frame, &plane, (axis_point, axis, radius), near)?
            }
            ClosingWall::Cone { apex, axis, half_angle } if outline.sides.contains(&Some(i)) => {
                cone_section(frame, &plane, (apex, axis, half_angle), zone)?
            }
            _ => None,
        });
    }
    // Flat walls alone, their straight sides standing where they are: nothing to put in.
    let round = sections.iter().any(Option::is_some);
    if !round && outline.placed {
        return Ok(None);
    }
    let section_of = |run: &Run| run.wall.and_then(|w| sections.get(w).copied().flatten());
    // Corners brought together are one corner: the side between them goes.
    let nexts = given.iter().cycle().skip(1);
    let (corners, sides): (Vec<Vec2>, Vec<Option<usize>>) =
        given.iter().zip(nexts).zip(outline.sides).filter(|((a, b), _)| a.dist(**b) > ONE_POINT).map(|((a, _), side)| (*a, *side)).unzip();
    if corners.len() < 3 {
        return Ok(None);
    }
    let positive = way_round(&Loop2::polygon(&corners));
    let runs = runs(&corners, &sides);
    if let [run] = runs.as_slice() {
        // All round one wall: its whole section.
        return Ok(section_of(run).zip(positive).map(|(s, positive)| if positive { s.whole() } else { s.whole().reversed() }));
    }
    // Where each shared edge crosses the plane.
    let mut crossings: Vec<([usize; 2], Vec2)> = Vec::new();
    for e in edges {
        if let Some(at) = crossing(frame, &plane, e)? {
            crossings.push((e.walls, at));
        }
    }
    // The shared edge's crossing nearest the corner between two runs.
    let shared = |run: &Run, next: &Run| -> Option<Vec2> {
        let (corner, i, j) = (*run.points.last()?, run.wall?, next.wall?);
        crossings.iter().filter(|(w, _)| *w == [i, j] || *w == [j, i]).map(|(_, at)| *at).min_by(|x, y| x.dist(corner).total_cmp(&y.dist(corner)))
    };
    let nexts = || runs.iter().cycle().skip(1);
    let met: Vec<Option<Vec2>> = runs.iter().zip(nexts()).map(|(r, n)| shared(r, n)).collect();
    // Every side from a wall that meets its neighbours in known points: the outline is its walls'
    // sections all round, and the polygon says only their order.
    // Not where a cone's section is no ellipse: between its ends it is no straight line either.
    let unread = |run: &Run| {
        let cone = run.wall.and_then(|w| walls.get(w));
        matches!(cone, Some(ClosingWall::Cone { .. })) && section_of(run).is_none()
    };
    let all_round = !outline.placed && met.iter().all(Option::is_some) && !runs.iter().any(unread);
    // Flat walls alone: nothing is known better than the polygon, or it is the walls' own
    // already (kept to the last bit).
    let as_it_is = || {
        let ends = runs.iter().filter_map(|r| r.points.last());
        ends.zip(&met).all(|(corner, at)| at.is_some_and(|at| at.dist(*corner) <= ONE_POINT))
    };
    if !round && (!all_round || as_it_is()) {
        return Ok(None);
    }
    // Where each run ends and the next begins; `None` keeps the polygon's corner.
    let joins: Vec<Option<Vec2>> = runs
        .iter()
        .zip(nexts())
        .zip(&met)
        .map(|((run, next), met)| {
            if all_round {
                return *met;
            }
            join((run, section_of(run)), (next, section_of(next)), *met, zone)
        })
        .collect();
    let mut segs: Vec<Seg2> = Vec::new();
    let mut replaced = false;
    let befores = joins.iter().cycle().skip(joins.len().saturating_sub(1));
    for ((run, before), after) in runs.iter().zip(befores).zip(&joins) {
        let (Some(first), Some(last)) = (run.points.first(), run.points.last()) else {
            continue;
        };
        let (from, to) = (before.unwrap_or(*first), after.unwrap_or(*last));
        match section_of(run) {
            Some(s) if before.is_some() && after.is_some() => {
                // The way round and how far, from the polygon; the ends from the walls.
                let angles: Vec<f64> = run.points.iter().map(|p| s.angle(*p)).collect();
                let turns: Vec<f64> = angles.iter().zip(angles.iter().skip(1)).map(|(a, b)| turn(*a, *b)).collect();
                // A side that spans near half the curve could go either way round it.
                if turns.iter().any(|t| t.abs() > MOST_TURN) {
                    return Ok(None);
                }
                let about: f64 = turns.iter().sum();
                let start = s.angle(from);
                let least = turn(start, s.angle(to));
                let sweep = least + TAU * ((about - least) / TAU).round();
                if sweep.abs() * s.radius <= ONE_POINT && from.dist(to) <= ONE_POINT {
                    continue;
                }
                // The walls' own points do not follow the polygon round: it is all that is known.
                if sweep * about <= 0.0 || (sweep - about).abs() > FRAC_PI_2 || sweep.abs() > TAU {
                    return Ok(None);
                }
                segs.extend(s.arc(from, to, start, sweep));
                replaced = true;
            }
            _ if all_round => push_lines(&mut segs, [from, to]),
            _ => {
                let inner = run.points.len().saturating_sub(2);
                let between = run.points.iter().skip(1).take(inner).copied();
                push_lines(&mut segs, std::iter::once(from).chain(between).chain(std::iter::once(to)));
            }
        }
    }
    let exact = Loop2 { segs };
    if !(replaced || all_round) || positive.is_none() || way_round(&exact) != positive {
        return Ok(None);
    }
    Ok(Some(exact))
}

/// The section of a cylinder by the frame's plane, or none for one that is no ellipse (a plane
/// along the axis).
fn section(frame: &Frame, plane: &OutwardPlane, (axis_point, axis, radius): ([f64; 3], [f64; 3], f64), near: &Near) -> Result<Option<Section>> {
    let Some(PlaneCylinder::Ellipse { ellipse, square, .. }) = plane_meets_cylinder(plane, axis_point, axis, radius, near)? else {
        return Ok(None);
    };
    let read = |v: [f64; 3]| Vec2::new(v3(v).dot(v3(frame.x)), v3(v).dot(v3(frame.y)));
    let (u, v) = (read(ellipse.major), read(ellipse.minor));
    Ok(Some(Section { centre: in_frame(frame, ellipse.centre)?.into(), u, v: if u.cross(v) < 0.0 { v * -1.0 } else { v }, radius, circle: square }))
}

/// The section of a cone (its apex, its axis into it, and its half-angle) by the frame's plane:
/// none where the plane does not cut right across the cone's own half (it passes through the apex
/// within `zone`, behind it, or so steeply that the section is no ellipse).
///
/// With `n` the plane's normal on the side away from the apex, `h` the apex's distance from the
/// plane, `c` and `s` the cosine and sine of the angle between `n` and the axis, and `k` the sine
/// of the half-angle: the rulings in the plane of `n` and the axis lean the half-angle either side
/// of it, so they cross the plane `h tan(axis angle ± half-angle)` from the apex's foot. Their
/// middle is `h s c / D` along the axis's lean, half their distance `h k cos(half-angle) / D`,
/// `D = c² - k² = (c - k)(c + k)`, and across it the section reaches `h k / √D` either way. The
/// plane cuts every ruling when `c > k`.
///
/// # Errors
/// A refusal ([`Error`]) of a cone that is not finite, an axis of zero length, or a half-angle not
/// between 0 and a right angle.
fn cone_section(frame: &Frame, plane: &OutwardPlane, (apex, axis, half_angle): ([f64; 3], [f64; 3], f64), zone: f64) -> Result<Option<Section>> {
    let Some((_, axis)) = length_and_unit(axis) else {
        return Err(bad(OUTLINE, "a cone's axis must be finite and not zero"));
    };
    let axis = v3(axis);
    let outward = v3(plane.outward);
    let depth = (p3(plane.point) - p3(apex)).dot(outward);
    if !depth.is_finite() {
        return Err(bad(OUTLINE, "a cone's apex must be finite"));
    }
    if !(half_angle > 0.0 && half_angle < FRAC_PI_2) {
        return Err(bad(OUTLINE, "a cone's angle lies between 0 and a right angle"));
    }
    let (n, h) = if depth < 0.0 { (outward * -1.0, -depth) } else { (outward, depth) };
    let (c, k) = (axis.dot(n), det::sin(half_angle));
    let d = (c - k) * (c + k);
    if h <= zone || c <= k || d <= NO_ELLIPSE {
        return Ok(None);
    }
    // The way the axis leans in the plane, and how much: none when it is square to the plane. It
    // is read along the frame's own directions, so that rounding never turns it out of the plane.
    let (x, y) = (v3(frame.x), v3(frame.y));
    let lean = x * axis.dot(x) + y * axis.dot(y);
    let (s, e) = length_and_unit([lean.x, lean.y, lean.z]).map_or((0.0, x), |(s, e)| (s, v3(e)));
    let root = det::sqrt(d);
    let radius = h * k / root;
    let major = h * k * det::cos(half_angle) / d;
    let centre = p3(apex) + n * h + e * (h * s * c / d);
    if !(major.is_finite() && radius.is_finite()) {
        return Ok(None);
    }
    let (across, along) = (n.cross(e) * radius, e * major);
    let (u, v) = (Vec2::new(along.dot(x), along.dot(y)), Vec2::new(across.dot(x), across.dot(y)));
    Ok(Some(Section {
        centre: in_frame(frame, [centre.x, centre.y, centre.z])?.into(),
        u,
        v: if u.cross(v) < 0.0 { v * -1.0 } else { v },
        radius,
        // As a cylinder's: the circle of the shorter semi-axis lies within the zone tolerance of
        // the section, the longer one no more than `radius · s / √D` past it.
        circle: radius * s / root <= zone,
    }))
}

/// Where a shared edge crosses the plane, in the frame's coordinates; none when both its ends lie
/// on one side.
fn crossing(frame: &Frame, plane: &OutwardPlane, edge: &SharedEdge) -> Result<Option<Vec2>> {
    let [a, b] = edge.ends.map(p3);
    let off = |q: scx_num::vector3d::Point3| (q - p3(plane.point)).dot(v3(plane.outward));
    let (from, to) = (off(a), off(b));
    if !(from.is_finite() && to.is_finite()) {
        return Err(bad(OUTLINE, "an edge's ends must be finite"));
    }
    if from == to || (from > 0.0 && to > 0.0) || (from < 0.0 && to < 0.0) {
        return Ok(None);
    }
    let at = a + (b - a) * (from / (from - to));
    Ok(Some(in_frame(frame, [at.x, at.y, at.z])?.into()))
}

/// Where one run ends and the next begins, the straight sides standing where they are. Two
/// straight runs keep the polygon's corner.
fn join((run, ends): (&Run, Option<Section>), (next, begins): (&Run, Option<Section>), met: Option<Vec2>, zone: f64) -> Option<Vec2> {
    let corner = *run.points.last()?;
    // The sides either side of the corner.
    let mut back = run.points.iter().rev().copied();
    let last = (back.next()?, back.next()?);
    let mut on = next.points.iter().copied();
    let first = (on.next()?, on.next()?);
    let on_line = |p: Vec2, (a, b): (Vec2, Vec2)| (b - a).normalized().is_some_and(|d| (p - a).cross(d).abs() <= zone);
    match (ends, begins) {
        (None, None) => None,
        (Some(s), Some(t)) => met.filter(|p| s.holds(*p, zone) && t.holds(*p, zone)),
        (Some(s), None) | (None, Some(s)) => {
            let (chord, side) = if ends.is_some() { (last, first) } else { (first, last) };
            met.filter(|p| s.holds(*p, zone) && on_line(*p, side))
                .or_else(|| s.crossing(side.0, side.1, corner).filter(|p| p.dist(corner) <= chord.0.dist(chord.1)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plane z = 0 as a sheet's frame, and one tilted by `angle` about the y axis.
    fn tilted(angle: f64) -> Frame {
        Frame { origin: [0.0, 0.0, 0.0], x: [det::cos(angle), 0.0, det::sin(angle)], y: [0.0, 1.0, 0.0] }
    }

    fn round(x: f64, y: f64, radius: f64) -> ClosingWall {
        ClosingWall::Round { axis_point: [x, y, 5.0], axis: [0.0, 0.0, 1.0], radius }
    }

    /// The upright edge at (x, y), from z = -3 to 3.
    fn upright(walls: [usize; 2], x: f64, y: f64) -> SharedEdge {
        SharedEdge { walls, ends: [[x, y, -3.0], [x, y, 3.0]] }
    }

    fn near() -> Near {
        crate::midsurface_ops::near(1e-5, 1e2).unwrap()
    }

    fn arrays(points: &[Vec2]) -> Vec<[f64; 2]> {
        points.iter().map(|q| [q.x, q.y]).collect()
    }

    fn p(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// `n` chords of the arc about (x, y), its last point left out.
    fn chords(x: f64, y: f64, r: f64, start: f64, sweep: f64, n: u8) -> Vec<Vec2> {
        (0..n)
            .map(|k| {
                let t = start + sweep * f64::from(k) / f64::from(n);
                p(x + r * det::cos(t), y + r * det::sin(t))
            })
            .collect()
    }

    fn area(l: &Loop2) -> f64 {
        l.signed_area()
    }

    fn exact(frame: &Frame, walls: &[ClosingWall], edges: &[SharedEdge], corners: &[Vec2], sides: &[Option<usize>], placed: bool) -> Option<Loop2> {
        let corners = arrays(corners);
        let outline = SheetOutline { corners: &corners, sides, placed };
        let made = exact_outline(frame, walls, edges, &outline, &near()).unwrap();
        if let Some(l) = &made {
            assert!(l.is_closed(1e-6), "{l:?}");
        }
        made
    }

    #[test]
    fn a_hole_square_to_the_sheet_is_its_circle_whatever_its_chords() {
        for (r, n) in [(1.0, 32), (10.0, 88), (20.0, 128)] {
            let corners = chords(4.0, -40.0, r, 0.1, TAU, n);
            let sides = vec![Some(0); corners.len()];
            let made = exact(&tilted(0.0), &[round(4.0, -40.0, r)], &[], &corners, &sides, false);
            let made = made.unwrap();
            assert_eq!(made.segs.len(), 2, "{made:?}");
            assert!(
                made.segs.iter().all(|s| matches!(s, Seg2::Arc { center, radius, sweep, .. }
                    if center.dist(p(4.0, -40.0)) < 1e-12 && *radius == r && *sweep == PI)),
                "{made:?}"
            );
            // Run the other way, as a region's hole is, it stays that way round.
            let back: Vec<Vec2> = corners.iter().rev().copied().collect();
            let made = exact(&tilted(0.0), &[round(4.0, -40.0, r)], &[], &back, &sides, false);
            assert!((area(&made.unwrap()) + PI * r * r).abs() < 1e-9 * r * r);
        }
    }

    #[test]
    fn a_hole_leaning_to_the_sheet_is_its_exact_ellipse() {
        // An upright hole of radius 4 cut by a plane leaning 9 degrees: semi-axes 4 and
        // 4 / cos 9, along y and x; area 16 pi / cos 9.
        let lean = 9.0_f64.to_radians();
        let corners = chords(0.0, 0.0, 3.9, 0.0, TAU, 40);
        let sides = vec![Some(0); 40];
        let made = exact(&tilted(lean), &[round(0.0, 0.0, 4.0)], &[], &corners, &sides, false);
        let made = made.unwrap();
        assert_eq!(made.segs.len(), 4, "{made:?}");
        assert!((area(&made) - 16.0 * PI / det::cos(lean)).abs() < 1e-9);
        for s in &made.segs {
            let q = s.point_at(0.3);
            let (a, b) = (q.x * det::cos(lean) / 4.0, q.y / 4.0);
            assert!((a * a + b * b - 1.0).abs() < 1e-12, "{q:?}");
        }
    }

    /// The plate 40 x 20 with its corner at (40, 20) rounded 5: walls 0 to 3 its bottom, right,
    /// top, and left, 4 the round one, which meets the right at (40, 15) and the top at (35, 20).
    fn rounded_plate() -> (Vec<ClosingWall>, Vec<SharedEdge>, Vec<Vec2>, Vec<Option<usize>>) {
        let flat = ClosingWall::Flat;
        let walls = vec![flat, flat, flat, flat, round(35.0, 15.0, 5.0)];
        let edges = vec![
            upright([0, 1], 40.0, 0.0),
            upright([1, 4], 40.0, 15.0),
            upright([2, 4], 35.0, 20.0),
            upright([2, 3], 0.0, 20.0),
            upright([3, 0], 0.0, 0.0),
        ];
        let mut corners = vec![p(0.0, 0.0), p(40.0, 0.0)];
        let mut sides = vec![Some(0), Some(1)];
        corners.extend(chords(35.0, 15.0, 5.0, 0.0, FRAC_PI_2, 8));
        sides.extend([Some(4); 8]);
        corners.extend([p(35.0, 20.0), p(0.0, 20.0)]);
        sides.extend([Some(2), Some(3)]);
        (walls, edges, corners, sides)
    }

    #[test]
    fn a_rounded_corner_is_one_arc_tangent_to_its_sides() {
        let (walls, edges, corners, sides) = rounded_plate();
        for placed in [false, true] {
            let made = exact(&tilted(0.0), &walls, &edges, &corners, &sides, placed).unwrap();
            assert_eq!(made.segs.len(), 5, "{made:?}");
            // The square corner of 25 less a quarter disc is left out of 800.
            assert!((area(&made) - (800.0 - 25.0 + 25.0 * PI / 4.0)).abs() < 1e-9);
            let arcs = made.segs.iter().filter(|s| matches!(s, Seg2::Arc { sweep, .. } if (sweep - FRAC_PI_2).abs() < 1e-12));
            assert_eq!(arcs.count(), 1, "{made:?}");
        }
    }

    #[test]
    fn a_side_a_joint_moved_keeps_its_line_and_the_arc_ends_on_it() {
        // The top moved down to y = 19 by a joint: it no longer holds the walls' edge at
        // (35, 20), so the arc ends where its circle crosses y = 19, at x = 35 + 3.
        let (walls, edges, mut corners, sides) = rounded_plate();
        let last = corners.len();
        for (c, q) in corners.iter_mut().skip(last - 2).zip([38.0, 0.0]) {
            *c = p(q, 19.0);
        }
        // The chords past the line are gone from the polygon, as a joint's move leaves it.
        let kept: Vec<usize> = (0..last).filter(|k| corners[*k].y <= 19.0).collect();
        let corners: Vec<Vec2> = kept.iter().map(|k| corners[*k]).collect();
        let sides: Vec<Option<usize>> = kept.iter().map(|k| sides[*k]).collect();
        let made = exact(&tilted(0.0), &walls, &edges, &corners, &sides, true).unwrap();
        let arc = made.segs.iter().find(|s| matches!(s, Seg2::Arc { .. })).unwrap();
        assert!(arc.start().dist(p(40.0, 15.0)) < 1e-12, "{arc:?}");
        assert!(arc.end().dist(p(38.0, 19.0)) < 1e-12, "{arc:?}");
        // Moved up to y = 21, past the circle: no exact end, and the chords stay.
        let (_, _, mut corners, sides) = rounded_plate();
        for (c, q) in corners.iter_mut().skip(last - 2).zip([33.0, 0.0]) {
            *c = p(q, 21.0);
        }
        assert_eq!(exact(&tilted(0.0), &walls, &edges, &corners, &sides, true), None);
    }

    #[test]
    fn a_slot_seen_off_square_is_taken_from_its_walls() {
        // An upright slot 20 between centres, 5 in radius, cut by a plane leaning 9 degrees
        // about y: 20 / cos 9 long between its ends' centres there, the straight sides at y = 5
        // and -5, each end half the ellipse 5 / cos 9 by 5. The polygon read from the two faces
        // is short by 0.4 at both ends; it says only the order.
        let lean = 9.0_f64.to_radians();
        let c = det::cos(lean);
        let flat = ClosingWall::Flat;
        let walls = [flat, round(10.0, 0.0, 5.0), flat, round(-10.0, 0.0, 5.0)];
        let edges = [upright([0, 1], 10.0, -5.0), upright([1, 2], 10.0, 5.0), upright([2, 3], -10.0, 5.0), upright([3, 0], -10.0, -5.0)];
        let mut corners = vec![p(-9.6, -5.0)];
        let mut sides = vec![Some(0)];
        corners.extend(chords(9.6, 0.0, 5.0, -FRAC_PI_2, PI, 12));
        sides.extend([Some(1); 12]);
        corners.push(p(9.6, 5.0));
        sides.push(Some(2));
        corners.extend(chords(-9.6, 0.0, 5.0, FRAC_PI_2, PI, 12));
        sides.extend([Some(3); 12]);
        let made = exact(&tilted(lean), &walls, &edges, &corners, &sides, false).unwrap();
        assert_eq!(made.segs.len(), 6, "two sides and two half ellipses: {made:?}");
        assert!((area(&made) - (200.0 + 25.0 * PI) / c).abs() < 1e-9, "{made:?}");
    }

    #[test]
    fn a_hole_whose_wall_is_split_in_two_is_two_half_circles() {
        let walls = [round(0.0, 0.0, 10.0), round(0.0, 0.0, 10.0)];
        let edges = [upright([0, 1], 10.0, 0.0), upright([1, 0], -10.0, 0.0)];
        let corners = chords(0.0, 0.0, 10.0, 0.0, TAU, 40);
        let sides: Vec<Option<usize>> = (0..40).map(|k| Some(usize::from(k >= 20))).collect();
        let made = exact(&tilted(0.0), &walls, &edges, &corners, &sides, false).unwrap();
        assert_eq!(made.segs.len(), 2, "{made:?}");
        assert!((area(&made) - 100.0 * PI).abs() < 1e-9);
    }

    #[test]
    fn a_half_round_with_no_shared_edge_ends_on_the_straight_side() {
        // A half disc of radius 10 standing on y = 0, whose foot is no closing wall's.
        let mut corners = chords(0.0, 0.0, 10.0, 0.0, PI, 20);
        corners.push(p(-10.0, 0.0));
        let mut sides = vec![Some(0); 20];
        sides.push(None);
        let walls = [round(0.0, 0.0, 10.0)];
        let made = exact(&tilted(0.0), &walls, &[], &corners, &sides, true).unwrap();
        assert_eq!(made.segs.len(), 2, "{made:?}");
        assert!((area(&made) - 50.0 * PI).abs() < 1e-9);
    }

    /// The four leaning sides of a square window, 10 across at z = -3 and 12 at z = 3, and the
    /// edges between them: walls 0 to 3 its bottom, right, top, and left.
    fn window() -> ([ClosingWall; 4], [SharedEdge; 4]) {
        let corner = |walls, x: f64, y: f64| SharedEdge { walls, ends: [[5.0 * x, 5.0 * y, -3.0], [6.0 * x, 6.0 * y, 3.0]] };
        ([ClosingWall::Flat; 4], [corner([0, 1], 1.0, -1.0), corner([1, 2], 1.0, 1.0), corner([3, 2], -1.0, 1.0), corner([0, 3], -1.0, -1.0)])
    }

    #[test]
    fn a_window_whose_sides_lean_is_as_wide_as_halfway_through_the_wall() {
        // Halfway between z = -3 and 3 the window is 11 across. Its polygon is the narrower
        // opening, 10 across, which is what both faces show open.
        let (walls, edges) = window();
        let square = |r: f64| [p(-r, -r), p(r, -r), p(r, r), p(-r, r)];
        let sides = [Some(0), Some(1), Some(2), Some(3)];
        let made = exact(&tilted(0.0), &walls, &edges, &square(5.0), &sides, false).unwrap();
        assert_eq!(made.segs.len(), 4, "{made:?}");
        assert!((area(&made) - 121.0).abs() < 1e-9, "{made:?}");
        // Already the walls' own section, or its sides placed by joints: left as it is.
        for (r, placed) in [(5.5, false), (5.0, true)] {
            assert_eq!(exact(&tilted(0.0), &walls, &edges, &square(r), &sides, placed), None);
        }
        // An edge between two of them is not known: so is the polygon.
        assert_eq!(exact(&tilted(0.0), &walls, &edges[..3], &square(5.0), &sides, false), None);
    }

    #[test]
    fn a_conical_hole_is_its_exact_section_circle_or_ellipse() {
        // A cone from its apex 20 below the origin, widening 1 in 10: radius 2 at z = 0. Square to
        // it the section is that circle; on a plane leaning 9 degrees it is an ellipse, all of
        // whose points lie on the cone (more than five shared points: the same conic).
        let half_angle = det::atan2(1.0, 10.0);
        let cone = |along: f64| [ClosingWall::Cone { apex: [0.0, 0.0, -20.0], axis: [0.0, 0.0, along], half_angle }];
        let corners = chords(0.0, 0.0, 1.8, 0.0, TAU, 40);
        let sides = vec![Some(0); 40];
        let made = exact(&tilted(0.0), &cone(1.0), &[], &corners, &sides, false).unwrap();
        assert_eq!(made.segs.len(), 2, "{made:?}");
        assert!((area(&made) - 4.0 * PI).abs() < 1e-9, "{made:?}");
        let lean = tilted(9.0_f64.to_radians());
        let made = exact(&lean, &cone(3.0), &[], &corners, &sides, false).unwrap();
        assert_eq!(made.segs.len(), 4, "{made:?}");
        for t in [0.0, 0.3, 0.7] {
            for s in &made.segs {
                let q = s.point_at(t);
                let [x, y, z] = [0, 1, 2].map(|k| lean.x[k] * q.x + lean.y[k] * q.y);
                assert!((det::sqrt(x * x + y * y) - (z + 20.0) * 0.1).abs() < 1e-12, "{q:?}");
            }
        }
        // The cone's other half reaches the plane, not the cone: the polygon is kept.
        assert_eq!(exact(&tilted(0.0), &cone(-1.0), &[], &corners, &sides, false), None);
    }

    #[test]
    fn a_cone_is_cut_the_same_however_short_its_axis_and_however_little_it_leans() {
        let frame = tilted(0.0);
        let plane = OutwardPlane { point: frame.origin, outward: [0.0, 0.0, 1.0] };
        let cut = |apex, axis, half_angle| cone_section(&frame, &plane, (apex, axis, half_angle), 1e-5).unwrap().unwrap();
        // Radius 2 where the plane cuts it, by an axis of any length.
        let apex = [0.0, 0.0, -20.0];
        for length in [1.0, 1e-13, 1e-200, 1e200] {
            let made = cut(apex, [0.0, 0.0, length], det::atan2(1.0, 10.0));
            assert!((made.radius - 2.0).abs() < 1e-12, "{length}: {}", made.radius);
            assert!(made.circle && made.centre.dist(p(0.0, 0.0)) < 1e-12);
        }
        // A nearly straight hole from an apex 1e9 away: leaning 1e-13, its axis meets the plane
        // 1e9 · 1e-13 = 1e-4 off the foot of the apex.
        let made = cut([0.0, 0.0, -1e9], [1e-13, 0.0, 1.0], 1e-9);
        assert!((made.radius - 1.0).abs() < 1e-9, "{}", made.radius);
        let off = made.centre.dist(p(1e-4, 0.0));
        assert!(off < 1e-9, "{off}");
        // No axis at all is refused.
        assert!(cone_section(&frame, &plane, (apex, [0.0; 3], 0.1), 1e-5).is_err());
    }

    #[test]
    fn a_cone_cut_in_no_ellipse_keeps_its_points() {
        // The window's right side a cone about the x axis, its apex at x = -20 and 45 degrees
        // wide: the plane z = 0 runs along its axis, so its section there is no ellipse. The
        // polygon is kept, never a straight side in its place.
        let ([a, _, c, d], edges) = window();
        let cone = ClosingWall::Cone { apex: [-20.0, 0.0, -1.0], axis: [1.0, 0.0, 0.0], half_angle: FRAC_PI_2 * 0.5 };
        let corners = [p(-5.0, -5.0), p(5.0, -5.0), p(5.0, 5.0), p(-5.0, 5.0)];
        let sides = [Some(0), Some(1), Some(2), Some(3)];
        assert_eq!(exact(&tilted(0.0), &[a, cone, c, d], &edges, &corners, &sides, false), None);
    }

    #[test]
    fn a_side_that_could_go_either_way_round_its_curve_is_not_guessed() {
        // A slot's round end read as one straight side across it: half a turn, either way.
        let flat = ClosingWall::Flat;
        let walls = [flat, round(10.0, 0.0, 5.0), flat, flat];
        let edges = [upright([0, 1], 10.0, -5.0), upright([1, 2], 10.0, 5.0), upright([2, 3], -10.0, 5.0), upright([3, 0], -10.0, -5.0)];
        let corners = [p(-10.0, -5.0), p(10.0, -5.0), p(10.0, 5.0), p(-10.0, 5.0)];
        let sides = [Some(0), Some(1), Some(2), Some(3)];
        assert_eq!(exact(&tilted(0.0), &walls, &edges, &corners, &sides, false), None);
    }

    #[test]
    fn an_outline_with_no_round_wall_is_left_as_it_is() {
        let corners = [p(0.0, 0.0), p(4.0, 0.0), p(4.0, 2.0), p(0.0, 2.0)];
        let walls = [ClosingWall::Flat, round(50.0, 0.0, 1.0)];
        for sides in [[Some(0); 4], [None; 4]] {
            assert_eq!(exact(&tilted(0.0), &walls, &[], &corners, &sides, false), None);
        }
    }

    #[test]
    fn sides_are_told_by_the_edge_they_lie_on() {
        let corners = [p(0.0, 0.0), p(4.0, 0.0), p(4.0, 1e-6), p(4.0, 2.0), p(0.0, 2.0)];
        let piece = |from: Vec2, to: Vec2, wall| RimPiece { from: arrays(&[from])[0], to: arrays(&[to])[0], wall };
        let rims = [piece(p(-1.0, 1e-6), p(5.0, 1e-6), 7), piece(p(5.0, 0.0), p(-1.0, 0.0), 2), piece(p(4.0, -1.0), p(4.0, 3.0), 3)];
        // The nearer of the two along the bottom; the short side goes with the one before it; the
        // top and the left lie on no piece.
        let told = sides_of(&arrays(&corners), &rims, 1e-5).unwrap();
        assert_eq!(told, [Some(2), Some(2), Some(3), None, None]);
        assert!(sides_of(&arrays(&corners), &rims, f64::NAN).is_err());
        assert!(sides_of(&arrays(&corners[..2]), &rims, 1e-5).is_err());
    }

    #[test]
    fn malformed_outlines_are_refused() {
        let corners = [p(0.0, 0.0), p(4.0, 0.0), p(4.0, 2.0)];
        let walls = [round(0.0, 0.0, 1.0)];
        let refused = |corners: &[Vec2], sides: &[Option<usize>]| {
            let corners = arrays(corners);
            let outline = SheetOutline { corners: &corners, sides, placed: false };
            exact_outline(&tilted(0.0), &walls, &[], &outline, &near()).is_err()
        };
        assert!(refused(&corners, &[Some(0); 2]), "a side short");
        assert!(refused(&corners, &[Some(1); 3]), "no such wall");
        assert!(refused(&[p(f64::NAN, 0.0); 3], &[Some(0); 3]), "not finite");
        let corners = arrays(&corners);
        for half_angle in [0.0, FRAC_PI_2, f64::NAN] {
            let walls = [ClosingWall::Cone { apex: [0.0, 0.0, -9.0], axis: [0.0, 0.0, 1.0], half_angle }];
            let outline = SheetOutline { corners: &corners, sides: &[Some(0); 3], placed: false };
            let made = exact_outline(&tilted(0.0), &walls, &[], &outline, &near());
            assert!(made.is_err(), "no cone of half-angle {half_angle}");
        }
    }
}
