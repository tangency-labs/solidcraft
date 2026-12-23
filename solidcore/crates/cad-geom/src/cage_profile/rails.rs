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
//! Where the rail passes that plane is where the ring's curve is to pass, and the way from the
//! one point to the other, which lies in the plane, is the rail's move of the ring. A rail
//! that passes the plane more than once between the two sections, or not at all, runs back
//! along the loft.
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
//! little of the stations further off: so the moves that are shared out are solved, a small
//! system with one unknown for each rail, so that the ring's curve passes exactly through
//! every rail. Where one flat map carries the whole ring, the solved moves are the rails' own.
//! The controls of the ring move by the controls of the stations' moves, which a ring's
//! controls take from its stations in straight sums.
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
/// The least pivot of the system that shares out the rails' moves: rails a segment apart or
/// more leave pivots well above it.
const PIVOT: f64 = 1e-6;
/// How far apart around a ring two rails lie at the least, in segments, less what rounding
/// takes.
const APART: f64 = 1.0 - 1e-9;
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
                        // Rounded up, and no further than the number holds.
                        thousandths: (by * 1000.0).ceil().min(f64::from(u32::MAX)) as u32,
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
    /// touches section `gap` and the next: `None` unless it passes it once, from behind.
    fn crossing(&self, gap: usize, on: Vec3, normal: Vec3) -> Option<Vec3> {
        let walk = self.walks.get(gap)?;
        let heights = walk.iter().map(|point| (*point, (*point - on).dot(normal)));
        let heights: Vec<(Vec3, f64)> = heights.collect();
        let mut found = None;
        for ((from, low), (to, high)) in heights.iter().zip(heights.iter().skip(1)) {
            match (*low <= 0.0, *high <= 0.0) {
                (true, false) if found.is_none() => {
                    found = Some(*from + (*to - *from) * (low / (low - high)));
                }
                // A second time forward, or back through the plane.
                (true, false) | (false, true) => return None,
                _ => {}
            }
        }
        found
    }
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
/// `parts` segments, of equal arc lengths.
fn nearest(outline: &Outline, parts: &[usize], at: Vec3) -> Option<(f64, f64)> {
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
                let within = (walked + long * share) / whole;
                best = Some((off, first as f64 + count as f64 * within));
            }
            walked += long;
        }
        first += count;
    }
    best
}

/// The point of a ring's curve at `place`, in segments from its first station: the curve of
/// the ring's `controls`, a uniform cubic B-spline that has a corner at each `sharp` station.
/// Beside a corner a span takes the mirror image of its neighbour for the control beyond, as
/// the curve along a sharp edge of a subdivision surface does.
fn ring_point(controls: &[Vec3], sharp: &[bool], place: f64) -> Option<Vec3> {
    let count = controls.len();
    let place = place.rem_euclid(count as f64);
    let index = (place.floor() as usize).min(count.checked_sub(1)?);
    let u = (place - index as f64).clamp(0.0, 1.0);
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
    let v = 1.0 - u;
    let weighed = a * (v * v * v)
        + b * (3.0 * u * u * u - 6.0 * u * u + 4.0)
        + c * (-3.0 * u * u * u + 3.0 * u * u + 3.0 * u + 1.0)
        + d * (u * u * u);
    Some(weighed / 6.0)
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

/// Solves the system whose rows are the weights of the unknowns and the right-hand side, by
/// elimination with the largest pivot of each column. Refused with the unknown whose pivot is
/// below [`PIVOT`].
fn solve(mut rows: Vec<(Vec<f64>, Vec3)>) -> Result<Vec<Vec3>, usize> {
    for column in 0..rows.len() {
        let weight = |row: &(Vec<f64>, Vec3)| row.0.get(column).map_or(0.0, |weight| weight.abs());
        let rest = rows.iter().enumerate().skip(column);
        let largest = rest.max_by(|a, b| weight(a.1).total_cmp(&weight(b.1)));
        let largest = largest.map_or(column, |(at, _)| at);
        rows.swap(column, largest);
        let (row, right) = rows.get(column).cloned().ok_or(column)?;
        let pivot = row.get(column).copied().unwrap_or(0.0);
        if pivot.abs().partial_cmp(&PIVOT) != Some(Ordering::Greater) {
            return Err(column);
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
    Ok(rows.into_iter().map(|(_, right)| right).collect())
}

/// A ring between two sections as the rails find it.
struct Found<'a> {
    /// The rails' places, in segments from the first station.
    places: &'a [f64],
    /// The points of the ring's curve at those places.
    on: &'a [Vec3],
    /// The points the ring's curve passes through, one for each segment.
    stations: &'a [Vec3],
    /// The unit normal of the plane across the loft at the ring.
    normal: Vec3,
    /// The stations at sharp corners.
    sharp: &'a [bool],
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
fn portions(ring: &Found) -> Vec<Vec<f64>> {
    let count = ring.stations.len();
    let around = count as f64;
    let half = 0.5 * around;
    let (centre, _) = middle(ring.stations);
    let mut portions = vec![vec![0.0; count]; ring.places.len()];
    // The rails in their order around the ring, each with the next: one rail is its own
    // neighbour, once round.
    let mut order: Vec<(usize, f64)> = ring.places.iter().copied().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| a.total_cmp(b));
    let after = order.iter().cycle().skip(1);
    for (&(first, from), &(second, to)) in order.iter().zip(after) {
        let alone = first == second;
        let gap = if alone {
            around
        } else {
            (to - from).rem_euclid(around)
        };
        let carried = Carried::between(ring, centre, first, second);
        let carried = carried.filter(|_| !alone && gap < half);
        let span = gap.min(half);
        for (station, point) in ring.stations.iter().enumerate() {
            // The stations from the first rail's place on, short of the second's.
            let ahead = (station as f64 - from).rem_euclid(around);
            if ahead >= gap {
                continue;
            }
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
    }
    portions
}

/// How far each station of `ring` moves for its curve to move by `moves` at the rails' places
/// ([`portions`]). Refused with the two rails whose shares the system cannot tell apart.
fn spread(ring: &Found, moves: &[Vec3]) -> Result<Vec<Vec3>, (usize, usize)> {
    let shares = portions(ring);
    // What the ring's curve takes at each rail's place of each rail's share.
    let mut rows: Vec<(Vec<f64>, Vec3)> = moves.iter().map(|by| (Vec::new(), *by)).collect();
    for share in &shares {
        let field: Vec<Vec3> = share.iter().map(|&part| Vec3::X * part).collect();
        let controls = controls_through(&field, ring.sharp, true);
        for ((weights, _), &place) in rows.iter_mut().zip(ring.places) {
            let taken = ring_point(&controls, ring.sharp, place);
            weights.push(taken.map_or(0.0, |taken| taken.x));
        }
    }
    let full = solve(rows).map_err(|rail| {
        // The rail whose share is lost, with the one that lies nearest to it around the ring.
        let around = ring.stations.len() as f64;
        let own = ring.places.get(rail).copied().unwrap_or(0.0);
        let off = |place: f64| {
            let way = (place - own).rem_euclid(around);
            way.min(around - way)
        };
        let others = ring.places.iter().copied().enumerate();
        let others = others.filter(|(other, _)| *other != rail);
        let beside = others.min_by(|a, b| off(a.1).total_cmp(&off(b.1)));
        let beside = beside.map_or(rail, |(other, _)| other);
        (rail.min(beside), rail.max(beside))
    })?;
    let mut moved = vec![Vec3::ZERO; ring.stations.len()];
    for (share, full) in shares.iter().zip(full) {
        for (station, &part) in moved.iter_mut().zip(share) {
            *station += full * part;
        }
    }
    Ok(moved)
}

/// Moves the rings between the sections so that the curve of each passes through every one of
/// `rails`: `through` are the rings' controls and `stations` the points their curves pass
/// through, ring by ring from the first section to the last. The rings on the sections stay.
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
            let (mut on, mut moves) = (Vec::new(), Vec::new());
            for (number, (rail, &place)) in read.iter().zip(&places).enumerate() {
                let turns_back = LoftRefused::RailTurnsBack {
                    rail: number,
                    section: gap,
                };
                let at = ring_point(controls, rings.sharp, place).ok_or(turns_back)?;
                let passes = rail.crossing(gap, at, normal).ok_or(turns_back)?;
                on.push(at);
                moves.push(passes - at);
            }
            let found = Found {
                places: &places,
                on: &on,
                stations: points,
                normal,
                sharp: rings.sharp,
            };
            let moved = spread(&found, &moves)
                .map_err(|(first, second)| LoftRefused::RailsClose(first, second))?;
            let controls_moved = controls_through(&moved, rings.sharp, true);
            for (point, moved) in points.iter_mut().zip(&moved) {
                *point += *moved;
            }
            for (control, moved) in controls.iter_mut().zip(controls_moved) {
                *control += moved;
            }
        }
    }
    // The last section's ring.
    if let Some(last) = rings.counts.len().checked_sub(1) {
        placed(last, 1.0)?;
    }
    Ok(())
}
