//! Rails of a loft: open curves that the surface follows between the sections.
//!
//! A rail is one open chain of sampled curves that touches every section in the order of the
//! loft: where it crosses a section's plane, it lies within [`RAIL_REACH`] of the section's
//! outline. The point of the outline nearest to that crossing is the rail's place on the
//! section, counted in segments around it from its start. On a ring between two sections the
//! rail's place lies as far between its places on the two as the ring lies between them, the
//! shorter way round.
//!
//! The sections stay as they are, and so does every ring that lies on one. A ring between two
//! sections is moved ([`follow`]). For each rail, the ring's curve has a point at the rail's
//! place, and through that point lies a plane across the loft: its normal turns from the one
//! section's normal to the other's by even angles, as far as the ring lies between them.
//! Where the rail passes that plane is where the ring's curve is to pass. A rail that passes
//! the plane more than once between the two sections, or not at all, runs back along the
//! loft, and one of which a stretch lies in the plane passes it at no one point: both are
//! refused.
//!
//! A rail asks that the ring's curve pass through that point of it, and not which point of
//! the curve does. So the rail's place on the ring is first found anew: the place where the
//! rail's point lies square off the curve, looked for from the place it has, the way the
//! rail's point lies along the curve ([`Shaped::seated`]). At a sharp station, where the
//! curve turns a corner, the search goes on round the corner where the rail's point lies on
//! along the span beyond it; the corner is the rail's place only where the point lies beyond
//! it as both spans that meet there run. Square off the ring, the rail
//! asks the curve's point at its place to move across the ring as far as the rail lies off,
//! and leaves it free to move along the ring; at a sharp station it asks the corner to move
//! onto it. A rail a little beside the middle of the side of a square so asks for the side
//! through its point, as one on the middle does, and not for the point of the side that lay
//! at its place. A rail on a sharp corner of both sections, or within [`RAIL_REACH`] of one
//! ([`nearest`]), has the corner's station for its place on every ring between them and
//! keeps the corner. Two rails whose places so found on a ring, as it is lofted without
//! them, lie less than a segment apart are refused, as two that touch a section so close;
//! rails drawn a segment apart on a curved section, which reading it as chords may bring a
//! hair nearer, are not ([`APART`]).
//!
//! Around the ring every station takes a share of each rail's move ([`portions`]). Between two
//! neighbouring rails that open no more than a third of a turn at the ring's middle, the
//! stations are carried as one flat figure: the figure's point at the ring's middle stays, and
//! its points at the two rails go with the rails. A station that lies the sum of `a` times the
//! way from the middle to the one rail and `b` times the way to the other takes `a` of the one
//! rail's move and `b` of the other's. Rails a quarter turn apart that each move a circle's
//! point outward along its own spoke so carry the circle between them into the quarter of an
//! ellipse through both, and four of them a circle into an ellipse. On a line from the middle
//! through a rail the figures on both sides of the rail agree, so the ring does not break
//! there. Where two neighbouring rails open wider, or there is one rail only, a rail's move is
//! taken in full at the rail's place and eases out to nothing at the next rail's place on that
//! side, or half-way round the ring where the next rail lies further off or is the rail
//! itself: one rail leaves the far side of the loft as it was lofted, and two rails that lie
//! opposite share the ring between them.
//!
//! A station is seldom at a rail's place, and the ring's curve between two stations takes a
//! little of the stations further off: so the moves that are shared out are solved for
//! ([`least`]). Of all the moves of the rails that give every rail what it asks of the ring
//! as it is read, those with the least sum of squares are taken: a small system with one
//! unknown for each thing asked, which has one answer however the rails lie. That holds for
//! each pass below, and not for the sum of the passes. A square whose four stations are its
//! corners runs straight from corner to corner, and four rails on the middles of its sides
//! ask for a side each: rails that lie 2, 1, 0 and 3 outside the sides of a square of 20 are
//! given the rectangle from (-13, -12) to (11, 10). Where one flat map carries the whole ring
//! and the rails ask along their own moves, the solved moves are the rails' own. The controls
//! of the ring move by the controls of the stations' moves, which a ring's controls take from
//! its stations in straight sums.
//!
//! The moved curve runs other ways than the one that the rails were read against, and a
//! rail's point that lay square off the ring may lie a little along it now. So the ring is
//! read and moved again, each pass from where the last left it ([`Shaped::settle`]), until
//! its curve passes every rail within [`JOIN_TOLERANCE`]. A pass that does not find the
//! curve nearer to its rails than the pass before takes the last move back and is the last,
//! and no ring is moved more than [`MAX_PASSES`] times. The loft is refused if the curve then
//! passes a rail further off than [`RAIL_REACH`], by which a rail touches a section.
//!
//! Along the loft the rings are solved as without rails, so the surface passes through each
//! rail at every ring. Between two rings it follows the cubic curve through those points and
//! not the rail itself: more segments along the loft bring it closer.
//!
//! Plain maths on points, with no kernel.
use super::loft::{LoftRefused, Outline, middle};
use super::{JOIN_TOLERANCE, Path, controls_through, joined, length};
use crate::Aabb3;
use crate::det;
use crate::polyline::Measured;
use crate::prelude::*;
use cad_values::Vec3;
use std::cmp::Ordering;

/// The most rails of a loft.
pub const MAX_RAILS: usize = 8;
/// How far from a section's outline a rail crosses the section's plane at the most, in the
/// unit of the points.
pub const RAIL_REACH: f64 = 0.01;
/// How often a rail crosses the plane of one section at the most.
pub const MAX_RAIL_CROSSINGS: usize = 8;
/// The share of their own weight by which the rows of the system that shares out the rails'
/// moves give way, a millionth of a millionth: rows that follow from one another stay
/// solvable by it, each as far as the others let it, and rows that do not are solved to
/// within that share.
const GIVE: f64 = 1e-12;
/// How far apart around a ring two rails lie at the least, in segments: one, less a
/// hundred-thousandth for rounding and for reading the curves as chords. A rail drawn exactly
/// a segment from the next on a curved section comes out a little nearer to it, as the chord
/// that it touches runs straight under the curve: on a circle of 256 chords with three, five
/// or six segments around and a rail on the middle of each, up to 1.7e-7 of a segment nearer
/// (measured).
const APART: f64 = 1.0 - 1e-5;
/// How many times a ring is read against its rails and moved at the most. A ring that comes
/// nearer to its rails pass by pass is not stopped for coming nearer slowly, as beyond the
/// tip of a narrow section, where a pass may leave more than half of what it found; this
/// only ends a ring that would come nearer for ever by less and less.
const MAX_PASSES: usize = 64;
/// The cosine of the widest angle that two neighbouring rails open at the ring's middle for
/// the ring between them to be carried as one figure: a third of a turn. Wider, a station
/// half-way between them would take more than each rail's whole move.
const WIDEST: f64 = -0.5;
/// The sine of the narrowest such angle, about one degree: below it the two ways from the
/// middle are too nearly one line to tell a station's shares of them.
const NARROWEST: f64 = 0.02;
/// The sine of the angle between two sections' normals below which a plane between them
/// takes their straight blend for its normal.
const LEVEL: f64 = 1e-6;

/// What the rails of a loft are read against.
pub(super) struct Rings<'a> {
    /// The sections as they are lofted, each from where it starts.
    pub(super) outlines: &'a [Outline],
    /// The segments each stretch of a section takes, from one sharp corner to the next.
    pub(super) parts: &'a [usize],
    /// The stations of a ring at sharp corners.
    pub(super) sharp: &'a [bool],
    /// The segments along the loft from each section to the next: two or more.
    pub(super) counts: &'a [usize],
}

/// A rail as it is read, running the way the loft does.
struct Rail {
    /// Its place on each section: in segments around the section from its start.
    places: Vec<f64>,
    /// From each section to the next, its points from where it touches the one to where it
    /// touches the other.
    walks: Vec<Vec<Vec3>>,
}

/// Why a rail does not touch a section.
enum Miss {
    /// It does not reach the section's plane, or crosses it too often.
    Short,
    /// It crosses the plane this far from the outline.
    Off(f64),
}

impl Rail {
    /// The chain of `paths` as rail `number`, touching every section of `rings` in turn.
    fn read(number: usize, paths: &[Path], rings: &Rings) -> Result<Self, LoftRefused> {
        let chain = joined(paths).map_err(|refused| LoftRefused::Rail(number, refused))?;
        if chain.closed {
            return Err(LoftRefused::RailClosed(number));
        }
        let mut points = chain.points;
        let around: usize = rings.parts.iter().sum();
        // How far along the rail it touches each section, and its place there.
        let mut touches = Vec::new();
        let measured = Measured::new(&points);
        for (section, outline) in rings.outlines.iter().enumerate() {
            let (along, place) =
                touch(&points, &measured, outline, rings.parts).map_err(|miss| match miss {
                    Miss::Short => LoftRefused::RailShort {
                        rail: number,
                        section,
                    },
                    Miss::Off(by) => LoftRefused::RailMisses {
                        rail: number,
                        section,
                        thousandths: thousandths(by),
                    },
                })?;
            touches.push((along, place.rem_euclid(around as f64)));
        }
        // A rail drawn from the last section to the first is read the other way round.
        let total = measured.length();
        let ends = touches.first().zip(touches.last());
        if ends.is_some_and(|((first, _), (last, _))| last < first) {
            points.reverse();
            for (along, _) in &mut touches {
                *along = total - *along;
            }
        }
        let behind = |((before, _), (after, _)): (&(f64, f64), &(f64, f64))| {
            (after - before).partial_cmp(&JOIN_TOLERANCE) != Some(Ordering::Greater)
        };
        if let Some(pair) = touches.iter().zip(next_of(&touches)).position(behind) {
            return Err(LoftRefused::RailOrder {
                rail: number,
                section: pair + 1,
            });
        }
        let measured = Measured::new(&points);
        let mut walks = Vec::new();
        for (section, ((start, _), (end, _))) in touches.iter().zip(next_of(&touches)).enumerate() {
            let ends = measured.along(*start).zip(measured.along(*end));
            let (from, to) = ends.ok_or(LoftRefused::RailShort {
                rail: number,
                section,
            })?;
            let between = points.iter().zip(measured.marks());
            let between = between.filter(|(_, mark)| **mark > *start && **mark < *end);
            let mut walk = vec![from];
            walk.extend(between.map(|(point, _)| *point));
            walk.push(to);
            walks.push(walk);
        }
        let places = touches.into_iter().map(|(_, place)| place).collect();
        Ok(Self { places, walks })
    }

    /// The rail's place on the ring that lies the `share` of the way from section `gap` to the
    /// next, in segments around a ring of `around`: from its place on the one to its place on
    /// the other, the shorter way round.
    fn place(&self, gap: usize, share: f64, around: f64) -> Option<f64> {
        let from = *self.places.get(gap)?;
        let to = *self.places.get(gap + 1)?;
        let half = 0.5 * around;
        let turn = (to - from + half).rem_euclid(around) - half;
        Some((from + turn * share).rem_euclid(around))
    }

    /// Where the rail passes the plane through `on` with the normal `normal`, between where it
    /// touches section `gap` and the next: refused unless it passes it once, from behind, and
    /// at one point. One point of the rail that lies in the plane, where the rail bends, is
    /// such a point; a stretch of it that lies there, both its ends within [`JOIN_TOLERANCE`]
    /// of the plane and further than that apart along the plane, is none.
    fn crossing(&self, gap: usize, on: Vec3, normal: Vec3) -> Result<Vec3, Astray> {
        let walk = self.walks.get(gap).ok_or(Astray::Back)?;
        let heights = walk.iter().map(|point| (*point, (*point - on).dot(normal)));
        let heights: Vec<(Vec3, f64)> = heights.collect();
        let level = |height: &f64| height.abs() <= JOIN_TOLERANCE;
        let mut found = None;
        for ((from, low), (to, high)) in heights.iter().zip(heights.iter().skip(1)) {
            // How far the stretch runs along the plane: all of it but its rise.
            let flat = (*to - *from) - normal * (high - low);
            if level(low) && level(high) && flat.len() > JOIN_TOLERANCE {
                return Err(Astray::Level);
            }
            match (*low <= 0.0, *high <= 0.0) {
                (true, false) if found.is_none() => {
                    found = Some(*from + (*to - *from) * (low / (low - high)));
                }
                // A second time forward, or back through the plane.
                (true, false) | (false, true) => return Err(Astray::Back),
                _ => {}
            }
        }
        found.ok_or(Astray::Back)
    }
}

/// Why a rail passes the plane of a ring at no one point.
enum Astray {
    /// It passes the plane more than once, or not at all.
    Back,
    /// A stretch of it lies in the plane.
    Level,
}

/// `by` in thousandths, rounded up, and no further than the number holds.
fn thousandths(by: f64) -> u32 {
    (by * 1000.0).ceil().min(f64::from(u32::MAX)) as u32
}

/// Each of `touches` but the first.
fn next_of(touches: &[(f64, f64)]) -> impl Iterator<Item = &(f64, f64)> {
    touches.iter().skip(1)
}

/// How far `at` lies from the box `bounds` at the least: nothing inside it.
fn outside(bounds: &Aabb3, at: Vec3) -> f64 {
    let beyond = |low: f64, high: f64, own: f64| (low - own).max(own - high).max(0.0);
    let (low, high) = (bounds.min, bounds.max);
    let way = Vec3::new(
        beyond(low.x, high.x, at.x),
        beyond(low.y, high.y, at.y),
        beyond(low.z, high.z, at.z),
    );
    way.len()
}

/// How far along the polyline `points`, which `measured` has the lengths of, a rail touches
/// the section `outline`, and its place there in segments from the section's start, of which
/// each stretch has its share of `parts`: where the rail crosses the section's plane nearest to
/// the outline. An end of the rail that lies within [`RAIL_REACH`] of the plane counts as on it.
/// No more than [`MAX_RAIL_CROSSINGS`] crossings are looked at, and the outline is measured
/// only against a crossing that its box does not already put further off than the best.
fn touch(
    points: &[Vec3],
    measured: &Measured,
    outline: &Outline,
    parts: &[usize],
) -> Result<(f64, f64), Miss> {
    let origin = outline.spans.first().and_then(|span| span.first());
    let origin = origin.copied().ok_or(Miss::Short)?;
    let height = |point: &Vec3| (*point - origin).dot(outline.normal);
    let marks = measured.marks();
    let mut found = Vec::<(f64, Vec3)>::new();
    let chords = points.iter().zip(points.iter().skip(1));
    for ((a, b), (from, to)) in chords.zip(marks.iter().zip(marks.iter().skip(1))) {
        let (low, high) = (height(a), height(b));
        if low == 0.0 {
            found.push((*from, *a));
        } else if low * high < 0.0 {
            let share = low / (low - high);
            found.push((from + (to - from) * share, *a + (*b - *a) * share));
        }
        if found.len() > MAX_RAIL_CROSSINGS {
            return Err(Miss::Short);
        }
    }
    let near = |point: &&Vec3| height(point).abs() <= RAIL_REACH;
    if let Some(first) = points.first().filter(near)
        && height(first) != 0.0
    {
        found.push((0.0, *first));
    }
    if let Some((last, mark)) = points.last().filter(near).zip(marks.last()) {
        found.push((*mark, *last));
    }
    let bounds: Aabb3 = outline.spans.iter().flatten().copied().collect();
    // The crossing nearest to the outline, and among those as near the first.
    let mut best: Option<(f64, f64, f64)> = None;
    for (along, at) in found {
        let floor = outside(&bounds, at);
        if best.is_some_and(|(off, _, _)| floor >= off) {
            continue;
        }
        if let Some((off, place)) = nearest(outline, parts, at)
            && best.is_none_or(|(least, _, _)| off < least)
        {
            best = Some((off, along, place));
        }
    }
    match best {
        None => Err(Miss::Short),
        Some((off, along, place)) if off <= RAIL_REACH => Ok((along, place)),
        Some((off, _, _)) => Err(Miss::Off(off)),
    }
}

/// How far `at` lies from the section `outline`, and the place of its nearest point: in
/// segments around the section from its start. Each stretch of the outline has its share of
/// `parts` segments, of equal arc lengths. On a section with sharp corners, a nearest point
/// within [`RAIL_REACH`] of an end of its stretch is that end: a rail that touches the section
/// within its reach of a sharp corner is on the corner and has the corner's station for its
/// place, as a rail drawn along a sharp edge and read as chords does.
fn nearest(outline: &Outline, parts: &[usize], at: Vec3) -> Option<(f64, f64)> {
    let reach = if outline.corners() > 0 {
        RAIL_REACH
    } else {
        0.0
    };
    let mut best: Option<(f64, f64)> = None;
    let mut first = 0;
    for (span, &count) in outline.spans.iter().zip(parts) {
        let whole = length(span);
        let mut walked = 0.0;
        for (a, b) in span.iter().zip(span.iter().skip(1)) {
            let way = *b - *a;
            let long = way.len();
            let share = if long > 0.0 {
                ((at - *a).dot(way) / (long * long)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let off = at.dist(*a + way * share);
            if whole > 0.0 && best.is_none_or(|(least, _)| off < least) {
                let reached = walked + long * share;
                let through = if reached <= reach {
                    0.0
                } else if whole - reached <= reach {
                    1.0
                } else {
                    reached / whole
                };
                best = Some((off, first as f64 + count as f64 * through));
            }
            walked += long;
        }
        first += count;
    }
    best
}

/// The four controls that weigh on the span of a ring's curve from station `index` to the
/// next: the curve of the ring's `controls`, a uniform cubic B-spline that has a corner at
/// each `sharp` station. Beside a corner a span takes the mirror image of its neighbour for
/// the control beyond, as the curve along a sharp edge of a subdivision surface does.
fn piece(controls: &[Vec3], sharp: &[bool], index: usize) -> Option<[Vec3; 4]> {
    let count = controls.len();
    if count == 0 {
        return None;
    }
    let at = |index: usize| controls.get(index % count).copied();
    let corner = |index: usize| sharp.get(index % count) == Some(&true);
    let (b, c) = (at(index)?, at(index + 1)?);
    let a = if corner(index) {
        b * 2.0 - c
    } else {
        at(index + count - 1)?
    };
    let d = if corner(index + 1) {
        c * 2.0 - b
    } else {
        at(index + 2)?
    };
    Some([a, b, c, d])
}

/// The point of the span of the controls `[a, b, c, d]` the share `u` of the way from its
/// first station to its second.
fn point_of([a, b, c, d]: [Vec3; 4], u: f64) -> Vec3 {
    let v = 1.0 - u;
    let weighed = a * (v * v * v)
        + b * (3.0 * u * u * u - 6.0 * u * u + 4.0)
        + c * (-3.0 * u * u * u + 3.0 * u * u + 3.0 * u + 1.0)
        + d * (u * u * u);
    weighed / 6.0
}

/// The way that span runs there, as long as it runs for one segment around: how its point
/// moves as the share does.
fn way_of([a, b, c, d]: [Vec3; 4], u: f64) -> Vec3 {
    let v = 1.0 - u;
    let weighed = a * (-v * v)
        + b * (3.0 * u * u - 4.0 * u)
        + c * (-3.0 * u * u + 2.0 * u + 1.0)
        + d * (u * u);
    weighed * 0.5
}

/// The point of a ring's curve at `place`, in segments from its first station: a place at a
/// station is at the start of the span that runs on from it ([`piece`]).
fn ring_point(controls: &[Vec3], sharp: &[bool], place: f64) -> Option<Vec3> {
    let count = controls.len();
    let place = place.rem_euclid(count as f64);
    let index = (place.floor() as usize).min(count.checked_sub(1)?);
    let u = (place - index as f64).clamp(0.0, 1.0);
    Some(point_of(piece(controls, sharp, index)?, u))
}

/// The unit normal that lies the `share` of the angle from `from` to `to`, both of length 1:
/// it turns from the one to the other by even angles. `None` where the two point against each
/// other, and no way round from the one to the other is the shorter.
pub(super) fn turned(from: Vec3, to: Vec3, share: f64) -> Option<Vec3> {
    let cos = from.dot(to).clamp(-1.0, 1.0);
    let angle = det::acos(cos);
    let sin = det::sin(angle);
    if sin.partial_cmp(&LEVEL) != Some(Ordering::Greater) {
        // As good as one direction, where even angles are a straight blend, or its opposite.
        let blend = from * (1.0 - share) + to * share;
        return blend.normalized().filter(|_| cos > 0.0);
    }
    let (near, far) = (det::sin((1.0 - share) * angle), det::sin(share * angle));
    (from * (near / sin) + to * (far / sin)).normalized()
}

/// From 1 at 0 down to 0 at 1 and beyond, level at both.
fn eased_out(share: f64) -> f64 {
    if share < 1.0 {
        1.0 - share * share * (3.0 - 2.0 * share)
    } else {
        0.0
    }
}

/// The two of the rails at `places` around a ring of `around` segments that lie less than a
/// segment apart, the first such pair.
fn close(places: &[f64], around: f64) -> Option<(usize, usize)> {
    let pairs = places.iter().enumerate().flat_map(|(first, from)| {
        let later = places.iter().enumerate().skip(first + 1);
        later.map(move |(second, to)| (first, second, (to - from).rem_euclid(around)))
    });
    pairs
        .filter(|(_, _, way)| way.min(around - way) < APART)
        .map(|(first, second, _)| (first, second))
        .next()
}

/// One thing a rail asks of a ring: that the point of the ring's curve at the rail's place
/// move by `by` along the unit way `along`. How that point moves across `along` is not asked.
pub(super) struct Asked {
    /// The rail.
    pub(super) rail: usize,
    /// The way along which it asks, of length 1.
    pub(super) along: Vec3,
    /// How far along that way.
    pub(super) by: f64,
}

/// Solves `rows`, each the weights of the unknowns and the right-hand side and as many as the
/// unknowns, by elimination with the largest pivot of each column. An unknown that no row
/// weighs at all, which only rows without any weights leave, is passed over.
fn eliminated(mut rows: Vec<(Vec<f64>, f64)>) -> Vec<f64> {
    for column in 0..rows.len() {
        let weight = |row: &(Vec<f64>, f64)| row.0.get(column).map_or(0.0, |weight| weight.abs());
        let rest = rows.iter().enumerate().skip(column);
        let largest = rest.max_by(|a, b| weight(a.1).total_cmp(&weight(b.1)));
        let largest = largest.map_or(column, |(at, _)| at);
        rows.swap(column, largest);
        let Some((row, right)) = rows.get(column).cloned() else {
            continue;
        };
        let pivot = row.get(column).copied().unwrap_or(0.0);
        if pivot == 0.0 {
            continue;
        }
        let row: Vec<f64> = row.iter().map(|weight| weight / pivot).collect();
        let right = right / pivot;
        for (at, (other, beside)) in rows.iter_mut().enumerate() {
            if at == column {
                other.clone_from(&row);
                *beside = right;
                continue;
            }
            let factor = other.get(column).copied().unwrap_or(0.0);
            for (weight, own) in other.iter_mut().zip(&row) {
                *weight -= factor * own;
            }
            *beside -= right * factor;
        }
    }
    rows.into_iter().map(|(_, right)| right).collect()
}

/// The least moves of the rails that give every one of `asked` what it asks: `taken` has, for
/// each rail's place, how much of each rail's move the ring's curve takes there. The move of
/// the curve's point at a rail's place is the sum of the rails' moves, each as much as is taken
/// of it there, and of all the moves of the rails whose sums go as far along each asked way as
/// is asked, those with the least sum of squares are found. They are sums of the asked ways,
/// each weighed by what the curve takes at its place: how much of each way is the unknown, one
/// for each of `asked`, and their rows give way by [`GIVE`].
pub(super) fn least(asked: &[Asked], taken: &[Vec<f64>]) -> Vec<Vec3> {
    let weights = |asked: &Asked| taken.get(asked.rail).map_or(&[][..], Vec::as_slice);
    // What one way, as far as it is taken, moves a place's point along another way.
    let both = |one: &Asked, other: &Asked| -> f64 {
        let shared = weights(one).iter().zip(weights(other));
        let shared: f64 = shared.map(|(a, b)| a * b).sum();
        shared * one.along.dot(other.along)
    };
    let own: f64 = asked.iter().map(|asked| both(asked, asked)).sum();
    let give = GIVE * own / asked.len().max(1) as f64;
    let rows = asked.iter().enumerate().map(|(row, one)| {
        let weigh = |(column, other): (usize, &Asked)| {
            both(one, other) + if row == column { give } else { 0.0 }
        };
        (asked.iter().enumerate().map(weigh).collect(), one.by)
    });
    let pulls = eliminated(rows.collect());
    let rails = taken.first().map_or(0, Vec::len);
    let moved = |rail: usize| {
        let parts = asked.iter().zip(&pulls).map(|(asked, pull)| {
            let weight = weights(asked).get(rail).copied().unwrap_or(0.0);
            asked.along * (pull * weight)
        });
        parts.fold(Vec3::ZERO, |sum, part| sum + part)
    };
    (0..rails).map(moved).collect()
}

/// A ring between two sections as the rails find it.
pub(super) struct Found<'a> {
    /// The rails' places, in segments from the first station.
    pub(super) places: &'a [f64],
    /// The points of the ring's curve at those places.
    pub(super) on: &'a [Vec3],
    /// The points the ring's curve passes through, one for each segment.
    pub(super) stations: &'a [Vec3],
    /// The unit normal of the plane across the loft at the ring.
    pub(super) normal: Vec3,
    /// The stations at sharp corners.
    pub(super) sharp: &'a [bool],
}

/// The flat figure between two neighbouring rails, seen from the ring's middle.
struct Carried {
    /// From the middle to the ring's point at the rail the figure starts on.
    first: Vec3,
    /// From the middle to its point at the rail the figure ends on.
    second: Vec3,
    /// The normal of the plane across the loft.
    normal: Vec3,
    /// Twice the area of the triangle of the two ways, about that normal.
    area: f64,
}

impl Carried {
    /// The figure from rail `first` round to rail `second` of `ring`, whose middle is `centre`:
    /// `None` unless the two rails open an angle at the middle, in the way the ring runs, that
    /// is neither too narrow nor wider than a third of a turn.
    fn between(ring: &Found, centre: Vec3, first: usize, second: usize) -> Option<Self> {
        let from = *ring.on.get(first)? - centre;
        let to = *ring.on.get(second)? - centre;
        let reach = from.len() * to.len();
        let area = from.cross(to).dot(ring.normal);
        let open = area >= NARROWEST * reach && from.dot(to) >= WIDEST * reach;
        (open && reach > 0.0).then_some(Self {
            first: from,
            second: to,
            normal: ring.normal,
            area,
        })
    }

    /// How much of the way to the first rail and of the way to the second make up `way` from
    /// the middle, whatever of it stands out of the plane left aside.
    fn shares(&self, way: Vec3) -> (f64, f64) {
        let of_first = way.cross(self.second).dot(self.normal) / self.area;
        let of_second = self.first.cross(way).dot(self.normal) / self.area;
        (of_first, of_second)
    }
}

/// For each rail of `ring`, how much of the rail's move each station takes. Between two
/// neighbouring rails that open no more than a third of a turn at the ring's middle, a station
/// takes of each what its way from the middle has of the way to that rail ([`Carried`]).
/// Elsewhere a rail's move is full at its place and eases out to nothing at the next rail's
/// place on that side, or half-way round the ring. The ring's middle is taken as a section's
/// is ([`middle`]).
pub(super) fn portions(ring: &Found) -> Vec<Vec<f64>> {
    let count = ring.stations.len();
    let around = count as f64;
    let half = 0.5 * around;
    let (centre, _) = middle(ring.stations);
    let mut portions = vec![vec![0.0; count]; ring.places.len()];
    // The rails in their order around the ring.
    let mut order: Vec<(usize, f64)> = ring.places.iter().copied().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| a.total_cmp(b));
    let Some(last) = order.len().checked_sub(1) else {
        return portions;
    };
    for (station, point) in ring.stations.iter().enumerate() {
        // The last rail at or before the station and the next rail on: one rail is its own
        // neighbour, once round. The rails before the station are counted, so that every
        // station lies between one pair of rails and no other, however a place a rounding
        // beside it comes out.
        let before = |(_, place): &&(usize, f64)| *place <= station as f64;
        let behind = order.iter().filter(before).count();
        let first = order.get((behind + last) % order.len());
        let second = order.get(behind % order.len());
        let Some((&(first, from), &(second, to))) = first.zip(second) else {
            continue;
        };
        let alone = first == second;
        let gap = if alone {
            around
        } else {
            (to - from).rem_euclid(around)
        };
        let carried = Carried::between(ring, centre, first, second);
        let carried = carried.filter(|_| !alone && gap < half);
        let span = gap.min(half);
        // How far on from the first rail's place the station lies: no further than the second.
        let ahead = (station as f64 - from).rem_euclid(around).min(gap);
        let (of_first, of_second) = match &carried {
            Some(carried) => carried.shares(*point - centre),
            None => (eased_out(ahead / span), eased_out((gap - ahead) / span)),
        };
        for (rail, share) in [(first, of_first), (second, of_second)] {
            if let Some(slot) = portions.get_mut(rail).and_then(|row| row.get_mut(station)) {
                *slot += share;
            }
        }
    }
    portions
}

/// How far each station of `ring` moves for its curve to give every one of `asked` what it
/// asks at the rails' places: each station takes its share ([`portions`]) of the least moves
/// of the rails that do ([`least`]).
fn spread(ring: &Found, asked: &[Asked]) -> Vec<Vec3> {
    let shares = portions(ring);
    // What the ring's curve takes at each rail's place of each rail's share.
    let mut taken = vec![Vec::new(); ring.places.len()];
    for share in &shares {
        let field: Vec<Vec3> = share.iter().map(|&part| Vec3::X * part).collect();
        let controls = controls_through(&field, ring.sharp, true);
        for (weights, &place) in taken.iter_mut().zip(ring.places) {
            let at = ring_point(&controls, ring.sharp, place);
            weights.push(at.map_or(0.0, |at| at.x));
        }
    }
    let mut moved = vec![Vec3::ZERO; ring.stations.len()];
    for (share, full) in shares.iter().zip(least(asked, &taken)) {
        for (station, &part) in moved.iter_mut().zip(share) {
            *station += full * part;
        }
    }
    moved
}

/// Where a rail meets a ring.
struct Met {
    /// The point of the ring's curve at the rail's place.
    at: Vec3,
    /// From there to where the rail passes the plane across the loft through it.
    by: Vec3,
    /// The way the ring's curve runs there within the plane across the loft, as long as it
    /// runs for one segment around. `None` at a sharp station that the rail has for its place,
    /// where the curve runs one way up to the corner and another on from it, and where the
    /// curve does not run within that plane at all.
    run: Option<Vec3>,
}

impl Met {
    /// How far on around the ring the rail's point lies, in segments, were the curve to run on
    /// as it runs here: more than nothing ahead of the place, less behind it, and nothing
    /// where the rail's point lies square off the curve.
    fn ahead(&self) -> Option<f64> {
        self.run.map(|run| run.dot(self.by) / run.dot(run))
    }
}

/// What reading a ring against its rails comes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reading {
    /// The ring passes every rail within [`JOIN_TOLERANCE`].
    Through,
    /// The ring is moved and read again.
    Again,
    /// The ring is read no more and passes every rail within [`RAIL_REACH`]: as it is, or as
    /// it was before its last move where `back`.
    Near {
        /// Whether the last move is taken back.
        back: bool,
    },
    /// The ring is read no more and lies further than [`RAIL_REACH`] from a rail.
    Unmet {
        /// The first of the rails that the ring lies furthest from.
        rail: usize,
        /// By how much, in thousandths, rounded up.
        thousandths: u32,
    },
}

/// What the reading number `count` of a ring comes to, counted from 1: it found the ring
/// `found.1` from rail `found.0`, the first of the rails it lies furthest from, and the reading
/// before it found `before` so. A ring within [`JOIN_TOLERANCE`] of every rail is through. One
/// that the last move did not bring nearer is read no more and has that move taken back: it is
/// judged as it lay before. One that came nearer is moved again, but for the reading after
/// [`MAX_PASSES`], which judges it as it lies.
pub(super) fn reading(count: usize, found: (usize, f64), before: Option<(usize, f64)>) -> Reading {
    if found.1 <= JOIN_TOLERANCE {
        return Reading::Through;
    }
    let nearer = before.is_none_or(|(_, least)| found.1 < least);
    if nearer && count <= MAX_PASSES {
        return Reading::Again;
    }
    let (rail, off) = before.filter(|_| !nearer).unwrap_or(found);
    if off <= RAIL_REACH {
        Reading::Near { back: !nearer }
    } else {
        Reading::Unmet {
            rail,
            thousandths: thousandths(off),
        }
    }
}

/// A ring between two sections as its rails shape it.
struct Shaped<'a> {
    /// The rails as they are read.
    rails: &'a [Rail],
    /// The section before the ring.
    gap: usize,
    /// The unit normal of the plane across the loft at the ring.
    normal: Vec3,
    /// The stations at sharp corners.
    sharp: &'a [bool],
}

impl Shaped<'_> {
    /// Where rail `number` meets the ring of `controls` the share `u` of the way along the
    /// span of its curve from station `index` to the next ([`piece`]): refused where the rail
    /// passes the plane across the loft through the ring's point there at no one point.
    fn met(
        &self,
        controls: &[Vec3],
        number: usize,
        index: f64,
        u: f64,
    ) -> Result<Met, LoftRefused> {
        let turns_back = LoftRefused::RailTurnsBack {
            rail: number,
            section: self.gap,
        };
        let rail = self.rails.get(number).ok_or(turns_back)?;
        let index = index.rem_euclid(self.sharp.len() as f64) as usize;
        let span = piece(controls, self.sharp, index).ok_or(turns_back)?;
        let at = point_of(span, u);
        let passes = rail.crossing(self.gap, at, self.normal);
        let passes = passes.map_err(|astray| match astray {
            Astray::Back => turns_back,
            Astray::Level => LoftRefused::RailAlongRing {
                rail: number,
                section: self.gap,
            },
        })?;
        let way = way_of(span, u);
        let flat = way - self.normal * way.dot(self.normal);
        Ok(Met {
            at,
            by: passes - at,
            run: (flat.dot(flat) > 0.0).then_some(flat),
        })
    }

    /// Finds the place of rail `number` on the ring of `controls` where the rail's point lies
    /// square off the ring's curve, from `place`, and tells where the rail meets the ring
    /// there.
    ///
    /// The search goes the way the rail's point lies along the curve ([`Met::ahead`]), first
    /// as far as the curve would have to run on as it does and then twice as far each time,
    /// span by span, until the rail's point lies the other way. Between the last two places
    /// lies one where it lies neither way, and halving the stretch between them until no
    /// number lies between finds it: so a curve that bends away under the rail does not carry
    /// the place past it. Once round the ring without such a place, the place stays where it
    /// was.
    ///
    /// At a sharp station the curve turns a corner, and runs one way up to it and another on
    /// from it. The corner is the rail's place where the rail's point lies beyond it both as
    /// the span before it runs up to it and as the span after it runs back to it: there no
    /// point of either span is one that the rail lies square off. Where the point lies beyond
    /// the corner as the one span runs and on along the other, the search goes on round the
    /// corner along the other. A place that starts on a sharp station is looked at so from
    /// both spans, the one after it first, but for a rail that is `held` there, which stays:
    /// one that has that station for its place on both sections of the gap, a rail drawn on
    /// the corner, or that the pass before found the corner for.
    fn seated(
        &self,
        controls: &[Vec3],
        number: usize,
        place: &mut f64,
        held: bool,
    ) -> Result<Met, LoftRefused> {
        let around = self.sharp.len() as f64;
        let corner =
            |station: f64| self.sharp.get(station.rem_euclid(around) as usize) == Some(&true);
        let start = place.rem_euclid(around);
        let (mut index, mut near) = (start.floor(), start - start.floor());
        let mut here = self.met(controls, number, index, near)?;
        if near == 0.0 && corner(index) {
            if held {
                return Ok(Met { run: None, ..here });
            }
            if !here.ahead().is_some_and(|ahead| ahead > 0.0) {
                // Not on along the span after the corner: back along the one before it, or
                // beyond the corner as both run.
                let before = self.met(controls, number, index - 1.0, 1.0)?;
                if !before.ahead().is_some_and(|ahead| ahead < 0.0) {
                    return Ok(Met { run: None, ..here });
                }
                (index, near, here) = (index - 1.0, 1.0, before);
            }
        }
        let Some(ahead) = here.ahead().filter(|ahead| *ahead != 0.0) else {
            return Ok(here);
        };
        let forward = ahead > 0.0;
        let (end, step) = if forward { (1.0, 1.0) } else { (0.0, -1.0) };
        // Whether the rail's point lies on the way the search goes.
        let on = |met: &Met| {
            let ahead = met.ahead().filter(|ahead| *ahead != 0.0);
            ahead.is_some_and(|ahead| (ahead > 0.0) == forward)
        };
        if !forward && near == 0.0 {
            // Back from a station: along the span that ends on it.
            (index, near) = (index - 1.0, 1.0);
        }
        let (mut reach, mut left) = (ahead.abs(), around);
        loop {
            let to = (near + step * reach).clamp(0.0, 1.0);
            if to == near {
                // No number lies between the place and where the rail's point is square off.
                return Ok(here);
            }
            let probe = self.met(controls, number, index, to)?;
            if !on(&probe) {
                let (mut low, mut high, mut found) = (near, to, probe);
                loop {
                    let half = 0.5 * (low + high);
                    if half == low || half == high {
                        break;
                    }
                    let probe = self.met(controls, number, index, half)?;
                    if on(&probe) {
                        low = half;
                    } else {
                        (high, found) = (half, probe);
                    }
                }
                *place = (index + high).rem_euclid(around);
                return Ok(found);
            }
            left -= (to - near).abs();
            if to == end {
                // The span that the ring's curve goes on with, from its end at this station.
                let (next, from) = (index + step, 1.0 - end);
                if corner(index + end) && !on(&self.met(controls, number, next, from)?) {
                    *place = (index + end).rem_euclid(around);
                    return Ok(Met { run: None, ..probe });
                }
                if left <= 0.0 {
                    return Ok(here);
                }
                (index, near) = (next, from);
            } else {
                near = to;
            }
            reach *= 2.0;
        }
    }

    /// Moves the ring of `controls`, whose curve passes through `points`, until its curve
    /// passes through every rail; `places` are the rails' places to start from. In each pass
    /// every rail's place is found anew where the rail lies square off the ring
    /// ([`Self::seated`]). There the rail asks the curve's point to move the way across the
    /// ring as far as the rail lies off, and leaves it free along the ring; at a sharp station
    /// it asks the corner to move onto it. The stations take their shares of the least moves
    /// that give every rail that ([`spread`]). The moved curve runs other ways than the one the
    /// rails were read against, so it is read again, pass after pass, until it passes every
    /// rail within [`JOIN_TOLERANCE`].
    ///
    /// Two rails whose places on the ring as it is lofted, found so in the first pass, lie
    /// less than a segment apart are refused: one stretch of the curve cannot be told to pass
    /// both. A pass that does not find the curve nearer to the rail it lies furthest from than
    /// the pass before takes the last move back and is the last, and so is the pass after
    /// [`MAX_PASSES`] ([`reading`]). The ring is refused if it then lies further than
    /// [`RAIL_REACH`] from a rail: with the first of the rails it is furthest from, and how
    /// far.
    fn settle(
        &self,
        mut places: Vec<f64>,
        controls: &mut [Vec3],
        points: &mut [Vec3],
    ) -> Result<(), LoftRefused> {
        let around = self.sharp.len() as f64;
        // The ring before its last move, and the rail it lay furthest from then and how far.
        let mut kept: Option<(Vec<Vec3>, Vec<Vec3>)> = None;
        let mut lay: Option<(usize, f64)> = None;
        let mut passes = 0;
        // The rails that stay where their place is a sharp station: those drawn on a corner
        // of both sections, and then those that the last pass found a corner for.
        let drawn = |rail: &Rail| rail.places.get(self.gap) == rail.places.get(self.gap + 1);
        let mut held: Vec<bool> = self.rails.iter().map(drawn).collect();
        loop {
            passes += 1;
            let mut met = Vec::new();
            for ((number, place), held) in places.iter_mut().enumerate().zip(&mut held) {
                let found = self.seated(controls, number, place, *held)?;
                *held = found.run.is_none();
                met.push(found);
            }
            if passes == 1
                && let Some((first, second)) = close(&places, around)
            {
                return Err(LoftRefused::RailsClose(first, second));
            }
            let off = met.iter().map(|met| met.by.len()).enumerate().rev();
            let Some(found) = off.max_by(|a, b| a.1.total_cmp(&b.1)) else {
                return Ok(());
            };
            match reading(passes, found, lay) {
                Reading::Again => {}
                Reading::Through | Reading::Near { back: false } => return Ok(()),
                Reading::Near { back: true } => {
                    if let Some((before, through)) = kept {
                        controls.copy_from_slice(&before);
                        points.copy_from_slice(&through);
                    }
                    return Ok(());
                }
                Reading::Unmet { rail, thousandths } => {
                    return Err(LoftRefused::RailsUnmet {
                        rail,
                        section: self.gap,
                        thousandths,
                    });
                }
            }
            kept = Some((controls.to_vec(), points.to_vec()));
            lay = Some(found);
            let mut asked = Vec::new();
            for (rail, met) in met.iter().enumerate() {
                // Square to the unit normal, the cross product is as long as the run.
                let ways = match met.run {
                    Some(run) => vec![self.normal.cross(run) / run.len()],
                    None => vec![Vec3::X, Vec3::Y, Vec3::Z],
                };
                for along in ways {
                    let by = along.dot(met.by);
                    asked.push(Asked { rail, along, by });
                }
            }
            let on: Vec<Vec3> = met.iter().map(|met| met.at).collect();
            let ring = Found {
                places: &places,
                on: &on,
                stations: points,
                normal: self.normal,
                sharp: self.sharp,
            };
            let moved = spread(&ring, &asked);
            let controls_moved = controls_through(&moved, self.sharp, true);
            for (point, moved) in points.iter_mut().zip(&moved) {
                *point += *moved;
            }
            for (control, moved) in controls.iter_mut().zip(controls_moved) {
                *control += moved;
            }
        }
    }
}

/// Moves the rings between the sections so that the curve of each passes through every one of
/// `rails` ([`Shaped::settle`]): `through` are the rings' controls and `stations` the points
/// their curves pass through, ring by ring from the first section to the last. The rings on
/// the sections stay.
pub(super) fn follow(
    rails: &[Vec<Path>],
    rings: &Rings,
    through: &mut [Vec<Vec3>],
    stations: &mut [Vec<Vec3>],
) -> Result<(), LoftRefused> {
    if rails.len() > MAX_RAILS {
        return Err(LoftRefused::Rails(rails.len()));
    }
    let read = rails.iter().enumerate();
    let read = read.map(|(number, paths)| Rail::read(number, paths, rings));
    let read: Vec<Rail> = read.collect::<Result<_, _>>()?;
    let around = rings.sharp.len() as f64;
    // Every rail's place on the ring the `share` of the way from section `gap` to the next:
    // no two of them less than a segment apart.
    let placed = |gap: usize, share: f64| -> Result<Vec<f64>, LoftRefused> {
        let mut places = Vec::new();
        for (rail, own) in read.iter().enumerate() {
            let place = own.place(gap, share, around);
            places.push(place.ok_or(LoftRefused::RailShort { rail, section: gap })?);
        }
        match close(&places, around) {
            Some((first, second)) => Err(LoftRefused::RailsClose(first, second)),
            None => Ok(places),
        }
    };
    let mut ring = 0;
    for (gap, &count) in rings.counts.iter().enumerate() {
        let normals = rings.outlines.get(gap).zip(rings.outlines.get(gap + 1));
        let (from, to) = normals.ok_or(LoftRefused::RailsTurn(gap))?;
        for step in 0..count {
            let share = step as f64 / count as f64;
            let places = placed(gap, share)?;
            let slots = through.get_mut(ring).zip(stations.get_mut(ring));
            ring += 1;
            // The ring on a section stays.
            let (Some((controls, points)), true) = (slots, step > 0) else {
                continue;
            };
            let normal = turned(from.normal, to.normal, share);
            let normal = normal.ok_or(LoftRefused::RailsTurn(gap))?;
            let shaped = Shaped {
                rails: &read,
                gap,
                normal,
                sharp: rings.sharp,
            };
            shaped.settle(places, controls, points)?;
        }
    }
    // The last section's ring.
    if let Some(last) = rings.counts.len().checked_sub(1) {
        placed(last, 1.0)?;
    }
    Ok(())
}
