//! The control cage of a profile carried along a path, for a subdivision surface that passes
//! through the profile at every station of the path.
//!
//! The profile is one chain of sampled curves, open or closed, and the path is another.
//! [`swept`] puts stations on both as an extrusion puts them on its profile. The profile stays
//! where it is drawn: the path is the motion it makes from the path's start, which is the end
//! of an open path nearer the profile, and the point of a closed path nearest it. Each station
//! of the path has a frame of its tangent and two directions across it that turns with the
//! tangent and no further ([`minimal_frames`]), and the ring there is the profile moved as the
//! path's point and frame have moved since the start, turned about the tangent by the twist and
//! scaled across it by the end scale, each in proportion to the length travelled.
//!
//! At a sharp corner of the path the ring lies in the plane that bisects the corner, stretched
//! across the bend so that both legs run straight into it: a mitre, whose edges stay sharp. The
//! rings between two corners lean toward the mitres in proportion to the length between them,
//! so that the points of a straight leg stay equally spaced on straight lines. A point of the
//! profile drawn further along the path than its start, as a profile up the path or slanted
//! across it has, keeps that offset at an open end of the path and none of it at a mitre, so
//! that its column runs straight from where it is drawn into the mitre. Where a closed path
//! starts at a sharp corner, the profile is the section of the leg it lies across more
//! squarely, and runs into the mitre as that leg does.
//!
//! Every ring holds the controls of the profile's curve, carried by a map that keeps straight
//! lines and ratios, so the curve of a ring passes through the carried stations. The controls
//! of each column of rings are then solved along the path the way the profile is solved along
//! itself, so every vertex of the cage has its point on the surface on a carried station.
use super::{
    Chain, JOIN_TOLERANCE, MAX_SEGMENTS, Path, ProfileCage, Refused, Search, Section, Stations,
    chord, crowded, flat, joined, meets_itself, stack, turn,
};
use crate::det;
use crate::frame::{FramesRefused, minimal_frames, transport};
use crate::prelude::*;
use cad_values::Vec3;

/// The most segments along the path.
pub const MAX_ALONG: usize = 256;
/// The largest twist either way, in degrees: four turns, as a solid sweep takes.
pub const MAX_TWIST: f64 = 1440.0;
/// The smallest end scale, as a solid sweep takes.
pub const MIN_SCALE: f64 = 0.01;
/// The largest end scale, as a solid sweep takes.
pub const MAX_SCALE: f64 = 100.0;
/// The least share of its size that a profile shows across the path where the path starts, and
/// each strip of an open profile of its own.
const ACROSS: f64 = 1e-3;
/// How far the twist round a closed path may be from whole turns, in turns, and its end scale
/// from 1.
const CLOSES: f64 = 1e-9;
/// How far short of a half turn the profile's turn from one ring to the next stays at the
/// least, in degrees.
const SHORT_OF_HALF_TURN: f64 = 1e-9;

/// How a profile is carried along a path. Lengths are in the unit of the points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// Segments around the profile, 1 to [`MAX_SEGMENTS`], and at least 3 for a closed profile.
    /// Closed ends take an even number: an odd one is raised by one.
    pub segments: usize,
    /// Segments along the path, 1 to [`MAX_ALONG`], and at least 3 for a closed path.
    pub along: usize,
    /// The change of direction, in degrees from 1 to 180, above which the profile and the path
    /// have a sharp corner.
    pub corner_angle: f64,
    /// How far the profile turns about the path from its start to its end, in degrees, at most
    /// [`MAX_TWIST`] either way. A positive twist turns right-handed about the direction of
    /// travel. A closed path takes whole turns. From one ring to the next the profile turns by
    /// less than a half turn, so a larger twist takes more segments along the path. A path out
    /// of one plane turns its rings without a twist too, which counts with it.
    pub twist: f64,
    /// The size of the profile at the end of the path relative to its start, across the path,
    /// [`MIN_SCALE`] to [`MAX_SCALE`]. A closed path takes 1.
    pub scale: f64,
    /// Fill both ends of a closed profile on an open path.
    pub caps: bool,
    /// The most quads the cage may have. A sweep that takes more is refused before its controls
    /// are solved.
    pub faces: usize,
}

impl Sweep {
    /// Whether both segment counts, the corner angle, the twist and the end scale are in their
    /// ranges.
    #[must_use]
    pub fn in_range(&self) -> bool {
        (1..=MAX_SEGMENTS).contains(&self.segments)
            && (1..=MAX_ALONG).contains(&self.along)
            && (1.0..=180.0).contains(&self.corner_angle)
            && self.twist.abs() <= MAX_TWIST
            && (MIN_SCALE..=MAX_SCALE).contains(&self.scale)
    }
}

/// The mitre at a sharp corner of the path.
#[derive(Clone, Copy)]
struct Mitre {
    /// The unit direction in the bisecting plane that points into the bend. Zero where the
    /// chords beside the corner do not turn.
    inward: Vec3,
    /// Half the angle the path turns by, in radians.
    half: f64,
}

/// A station of the path, where a ring of the cage lies.
struct Station {
    point: Vec3,
    /// Two unit directions across the path and its unit tangent, the second the tangent crossed
    /// with the first.
    frame: [Vec3; 3],
    /// How far along the path the station lies, as a share of the path's length.
    share: f64,
    /// The mitre of a station at a sharp corner.
    mitre: Option<Mitre>,
    /// For a station between corners: the corner before it and the corner after it, each as
    /// its station and the share of its setback that the ring here leans by.
    lean: [Option<(usize, f64)>; 2],
}

/// The path as the profile travels it.
struct Rail {
    stations: Vec<Station>,
    closed: bool,
    /// The frame the profile is measured in from the path's start: that of the first station,
    /// or where a closed path starts at a sharp corner, that of the leg the profile lies
    /// across more squarely.
    facing: [Vec3; 3],
    /// The length of the path: once round a closed one.
    length: f64,
}

/// The closed chain `points`, which turns by `turns` at its points, turned round so that it
/// starts at its point nearest `near`: one of its own points when that lies within
/// [`JOIN_TOLERANCE`], and else a new one on a side of it, where the chain does not turn.
fn started_near(points: &[Vec3], turns: &[f64], near: Vec3) -> (Vec<Vec3>, Vec<f64>) {
    let count = points.len();
    let sides = points.iter().zip(points.iter().cycle().skip(1));
    let mut nearest: Option<(usize, Vec3, f64)> = None;
    for (side, (&from, &to)) in sides.enumerate() {
        let along = to - from;
        let long = along.len2();
        let share = if long > 0.0 {
            ((near - from).dot(along) / long).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let point = from + along * share;
        let distance = point.dist(near);
        if nearest.is_none_or(|(_, _, least)| distance < least) {
            nearest = Some((side, point, distance));
        }
    }
    let Some((side, point, _)) = nearest else {
        return (points.to_vec(), turns.to_vec());
    };
    let next = if side + 1 == count { 0 } else { side + 1 };
    let is_start = |index: usize| {
        let own = points.get(index);
        own.is_some_and(|own| own.dist(point) <= JOIN_TOLERANCE)
    };
    // The chain's own point that it starts at, or the point after the new one.
    let (from, new) = if is_start(side) {
        (side, None)
    } else if is_start(next) {
        (next, None)
    } else {
        (next, Some(point))
    };
    let round = points.iter().cycle().skip(from).take(count).copied();
    let turned = turns.iter().cycle().skip(from).take(count).copied();
    (
        new.into_iter().chain(round).collect(),
        new.map(|_| 0.0).into_iter().chain(turned).collect(),
    )
}

/// The path's `points` with its stations among them, as one polyline, and for each station
/// which point of it the station is. Points within [`JOIN_TOLERANCE`] of the one before them
/// are left out, so that every chord has a direction.
fn merged(points: &[Vec3], placed: &Stations, closed: bool) -> (Vec<Vec3>, Vec<usize>) {
    let mut out = Vec::<Vec3>::new();
    // Takes `point`, unless the point taken last is the same, and says which point it is.
    let take = |out: &mut Vec<Vec3>, point: Vec3| {
        if out
            .last()
            .is_none_or(|last| last.dist(point) > JOIN_TOLERANCE)
        {
            out.push(point);
        }
        out.len().saturating_sub(1)
    };
    let mut at = Vec::<usize>::new();
    let mut stations = placed.points.iter().zip(&placed.chords).peekable();
    for (leaving, &point) in points.iter().enumerate() {
        take(&mut out, point);
        while let Some((&station, _)) = stations.next_if(|(_, chord)| **chord <= leaving) {
            at.push(take(&mut out, station));
        }
    }
    for (&station, _) in stations {
        at.push(take(&mut out, station));
    }
    // Round a closed path the last point may be the first again.
    let same = |(first, last): (&Vec3, &Vec3)| first.dist(*last) <= JOIN_TOLERANCE;
    if closed && out.len() > 1 && out.first().zip(out.last()).is_some_and(same) {
        out.pop();
        for index in at.iter_mut().filter(|index| **index == out.len()) {
            *index = 0;
        }
    }
    (out, at)
}

/// The mitre at point `index` of the polyline `points`: `None` at an end of an open one.
fn mitre(points: &[Vec3], index: usize, closed: bool) -> Option<Mitre> {
    let last = points.len().checked_sub(1)?;
    let before = match index.checked_sub(1) {
        Some(before) => before,
        None if closed => last,
        None => return None,
    };
    let after = match index {
        index if index < last => index + 1,
        _ if closed => 0,
        _ => return None,
    };
    let [before, at, after] = [before, index, after].map(|index| points.get(index).copied());
    let (arrives, leaves) = ((at? - before?).normalized()?, (after? - at?).normalized()?);
    Some(Mitre {
        inward: (leaves - arrives).normalized().unwrap_or(Vec3::ZERO),
        half: 0.5 * turn(arrives, leaves),
    })
}

/// The mean of `points`.
fn centre(points: &[Vec3]) -> Vec3 {
    points.iter().fold(Vec3::ZERO, |sum, &point| sum + point) / points.len() as f64
}

/// The frame of the leg beside the sharp corner that the closed `line` starts at which
/// `profile` lies across more squarely, its points spread less along it: the corner's `frame`
/// turned with the tangent from the bisector onto that leg, the leaving one where the two
/// spread alike.
fn facing(line: &[Vec3], profile: &[Vec3], frame: [Vec3; 3]) -> Option<[Vec3; 3]> {
    let (&start, &next, &previous) = (line.first()?, line.get(1)?, line.last()?);
    let centre = centre(profile);
    let spread = |leg: Vec3| {
        let along = profile.iter().map(|&point| (point - centre).dot(leg).abs());
        along.sum::<f64>()
    };
    let (leaves, arrives) = (
        (next - start).normalized()?,
        (start - previous).normalized()?,
    );
    let leg = if spread(arrives) < spread(leaves) {
        arrives
    } else {
        leaves
    };
    let [up, _, tangent] = frame;
    let up = Vec3::from(transport(up.into(), tangent.into(), leg.into()).ok()?);
    Some([up, leg.cross(up), leg])
}

/// The stations of the chain `path` as the closed or open chain `profile` travels it, each with
/// its frame: an open path from its end nearer the profile's centre, a closed one from its
/// point nearest that centre.
fn rail(path: &[Path], profile: &[Vec3], sweep: &Sweep) -> Result<Rail, Refused> {
    let near = centre(profile);
    // A closed chain of fewer than three points goes out and back along one line.
    let of_path = |refused| match refused {
        Refused::Source => Refused::PathSource,
        Refused::Gap => Refused::PathGap,
        Refused::Open => Refused::Reverses,
        other => other,
    };
    let Chain {
        mut points,
        mut turns,
        closed,
        ..
    } = joined(path).map_err(of_path)?;
    if closed {
        if sweep.along < 3 {
            return Err(Refused::Settings);
        }
        (points, turns) = started_near(&points, &turns, near);
    } else if let (Some(first), Some(last)) = (points.first(), points.last())
        && last.dist(near) < first.dist(near)
    {
        points.reverse();
        turns.reverse();
    }
    let parts = |refused| match refused {
        Refused::Corners(parts) => Refused::PathCorners(parts),
        other => other,
    };
    let corner_angle = sweep.corner_angle.to_radians();
    let placed =
        Stations::new(&points, &turns, closed, corner_angle, sweep.along, true).map_err(parts)?;
    if placed.points.len() != sweep.along + usize::from(!closed) || crowded(&placed.points, closed)
    {
        return Err(Refused::PathCrowded);
    }
    let (line, at) = merged(&points, &placed, closed);
    let plain: Vec<[f64; 3]> = line.iter().map(|&point| point.into()).collect();
    let frames = minimal_frames(&plain, closed).map_err(|refused| match refused {
        FramesRefused::Reverses | FramesRefused::NoPerpendicular | FramesRefused::Transport(_) => {
            Refused::Reverses
        }
        _ => Refused::PathSource,
    })?;
    let mut stations = Vec::new();
    let placed_at = placed.points.iter().zip(&placed.lengths);
    for ((&point, &length), (&sharp, &index)) in placed_at.zip(placed.sharp.iter().zip(&at)) {
        let frame = frames.get(index).ok_or(Refused::PathSource)?;
        // Only the ends of an open path have no mitre, and they are never sharp.
        let mitre = sharp.then(|| mitre(&line, index, closed).ok_or(Refused::PathSource));
        stations.push(Station {
            point,
            frame: frame.map(Vec3::from),
            share: length / placed.total,
            mitre: mitre.transpose()?,
            lean: [None; 2],
        });
    }
    if stations.iter().any(|station| !station.share.is_finite()) {
        return Err(Refused::PathSource);
    }
    lean(&mut stations, closed);
    let first = stations.first().ok_or(Refused::PathSource)?;
    let facing = match first.mitre {
        Some(_) => facing(&line, profile, first.frame).ok_or(Refused::Reverses)?,
        None => first.frame,
    };
    Ok(Rail {
        stations,
        closed,
        facing,
        length: placed.total,
    })
}

/// Gives every station between two sharp corners its lean toward them: by the whole setback
/// of a corner beside it, and by none of it at the other corner, at the end of an open path or,
/// round a closed path with one corner, back at that corner.
fn lean(stations: &mut [Station], closed: bool) {
    let corners: Vec<(usize, f64)> = stations
        .iter()
        .enumerate()
        .filter(|(_, station)| station.mitre.is_some())
        .map(|(index, station)| (index, station.share))
        .collect();
    let (Some(&first), Some(&last)) = (corners.first(), corners.last()) else {
        return;
    };
    for (index, station) in stations.iter_mut().enumerate() {
        if station.mitre.is_some() {
            continue;
        }
        // The corner before and the corner after, each with where it lies: round a closed path
        // the last corner lies a whole length before its first station, and the first corner
        // a whole length after its last.
        let before = corners.iter().rev().find(|(corner, _)| *corner < index);
        let before = before
            .copied()
            .or_else(|| closed.then_some((last.0, last.1 - 1.0)));
        let after = corners.iter().find(|(corner, _)| *corner > index);
        let after = after
            .copied()
            .or_else(|| closed.then_some((first.0, first.1 + 1.0)));
        let from = before.map_or(0.0, |(_, share)| share);
        let to = after.map_or(1.0, |(_, share)| share);
        let passed = (station.share - from) / (to - from);
        station.lean = [
            before.map(|(corner, _)| (corner, 1.0 - passed)),
            after.map(|(corner, _)| (corner, passed)),
        ];
    }
}

/// The motion of the profile along the path.
struct Carry<'a> {
    stations: &'a [Station],
    /// The frame the profile is measured in from the path's start.
    facing: [Vec3; 3],
    /// The twist from the start of the path to its end, in radians.
    twist: f64,
    /// The size of the profile at the end of the path relative to its start.
    scale: f64,
}

impl Carry<'_> {
    /// Where `drawn` lies from the path's start: across the path, and along it.
    fn local(&self, drawn: Vec3) -> Option<([f64; 2], f64)> {
        let start = self.stations.first()?;
        let offset = drawn - start.point;
        let [up, side, tangent] = self.facing.map(|axis| offset.dot(axis));
        Some(([up, side], tangent))
    }

    /// From `station` to the point that lies `across` the path from the start: turned with the
    /// station's frame, and about its tangent by the twist, and scaled across the tangent.
    fn offset(&self, station: &Station, [first, second]: [f64; 2]) -> Vec3 {
        let (sin, cos) = det::sin_cos(self.twist * station.share);
        let size = 1.0 + (self.scale - 1.0) * station.share;
        let [up, side, _] = station.frame;
        up * (size * (first * cos - second * sin)) + side * (size * (first * sin + second * cos))
    }

    /// How far the point `across` the path from the start lies back from the station `corner`
    /// along either leg, where its line along the leg meets the bisecting plane: positive on
    /// the inside of the bend.
    fn setback(&self, corner: &Station, across: [f64; 2]) -> f64 {
        corner.mitre.map_or(0.0, |mitre| {
            det::tan(mitre.half) * self.offset(corner, across).dot(mitre.inward)
        })
    }

    /// Where the point `drawn` of the profile lies in ring `ring`.
    fn carried(&self, ring: usize, drawn: Vec3) -> Option<Vec3> {
        let station = self.stations.get(ring)?;
        let (across, along) = self.local(drawn)?;
        let offset = self.offset(station, across);
        if let Some(mitre) = station.mitre {
            // In the bisecting plane the ring is as much longer across the bend as that plane
            // leans against the plane square to a leg. How far along the path the point was
            // drawn does not move it out of that plane.
            let stretch = 1.0 / det::cos(mitre.half) - 1.0;
            let across = mitre.inward * (stretch * offset.dot(mitre.inward));
            return Some(station.point + offset + across);
        }
        // Toward a corner the ring leans by the share of the corner's setback, and gives up the
        // same share of the offset along the path, which the mitre has none of: from the corner
        // before it a column runs on from the mitre, to the corner after it into the mitre.
        let toward = |(corner, share): (usize, f64), drawn: f64| {
            let corner = self.stations.get(corner);
            corner.map_or(0.0, |corner| share * (self.setback(corner, across) + drawn))
        };
        let [before, after] = station.lean;
        let [_, _, tangent] = station.frame;
        let forward = along + before.map_or(0.0, |before| toward(before, -along))
            - after.map_or(0.0, |after| toward(after, along));
        Some(station.point + offset + tangent * forward)
    }
}

/// How far the frame of the station `to` is turned about its tangent, in degrees and
/// right-handed, from the frame of `from` carried there by the shortest turn between the two
/// tangents: nothing along a path in one plane. Out of a plane it is what the path's frames turn
/// by between the two, with the share of the turn that closes them round a closed path
/// ([`minimal_frames`]). Nothing where the tangents are opposite, and no turn between them is
/// the shortest.
fn own_turn(from: &Station, to: &Station) -> f64 {
    let ([up, _, tangent], [onward, _, ahead]) = (from.frame, to.frame);
    let carried = transport(up.into(), tangent.into(), ahead.into()).map(Vec3::from);
    carried.map_or(0.0, |carried| {
        det::atan2(ahead.dot(carried.cross(onward)), carried.dot(onward)).to_degrees()
    })
}

/// Whether the profile turns about the path by a half turn or more from one of `stations` to
/// the next, and round a `closed` path from the last on to the first: by its share of the
/// `twist`, in degrees over the path's length, and by what the path's frames turn of themselves
/// ([`own_turn`]). Between two rings a column of the cage has no point of its own: at a half
/// turn the columns would cross on the path, and beyond it the rings would lie where a smaller
/// twist, or none, puts them.
fn overtwisted(stations: &[Station], closed: bool, twist: f64) -> bool {
    let wrap = stations.first().filter(|_| closed);
    let after = stations.iter().skip(1);
    let after = after.map(|station| (station, station.share));
    let after = after.chain(wrap.map(|first| (first, first.share + 1.0)));
    stations.iter().zip(after).any(|(from, (to, share))| {
        let turned = (share - from.share) * twist + own_turn(from, to);
        turned.abs() >= 180.0 - SHORT_OF_HALF_TURN
    })
}

/// Whether a strip of an open profile's surface lies along the path where the path starts,
/// which it does along `heading`: two neighbouring stations of `section`, which the surface
/// passes through, show no more than [`ACROSS`] of the distance between them across the path.
/// Along a straight path their columns would be one line, and the strip between them would
/// have no width.
fn strip_along(section: &Section, heading: Vec3) -> bool {
    section.stations.windows(2).any(|pair| {
        let side = chord(pair);
        let seen = side - heading * side.dot(heading);
        seen.len() <= ACROSS * side.len()
    })
}

/// Whether a column of `rings` steps back, or does not step on, from one station of the path
/// to the next along the direction between their tangents, so that the surface would fold:
/// [`Refused::TooWide`] with how far that point of the profile reaches into the path there,
/// and the room the path leaves it. On a stretch of the `length` long path between two
/// corners, or a corner and an end, the point sets back by as much as its column falls short
/// of the stretch, and the room is the stretch; in a bend it reaches toward the bend's centre,
/// and the room is the bend's radius.
fn folds(rings: &[Vec<Vec3>], stations: &[Station], closed: bool, length: f64) -> Option<Refused> {
    let count = stations.len();
    let next = |at: usize| match at + 1 {
        after if after < count => Some(after),
        _ => closed.then_some(0),
    };
    let previous = |at: usize| at.checked_sub(1).or_else(|| closed.then(|| count - 1));
    let station = |at: usize| stations.get(at);
    let point = |at: usize, column: usize| rings.get(at)?.get(column).copied();
    // How far column `column` steps on from station `at` to station `after`.
    let step = |at: usize, after: usize, column: usize| {
        let ([_, _, from], [_, _, to]) = (station(at)?.frame, station(after)?.frame);
        let heading = (from + to).normalized()?;
        Some((point(after, column)? - point(at, column)?).dot(heading))
    };
    let folded = |at: usize, after: usize, column: usize| {
        step(at, after, column).is_none_or(|step| step.is_nan() || step <= JOIN_TOLERANCE)
    };
    let columns = rings.first().map_or(0, Vec::len);
    let (at, after, column) = (0..count).find_map(|at| {
        let after = next(at)?;
        let column = (0..columns).find(|&column| folded(at, after, column))?;
        Some((at, after, column))
    })?;
    let bend = || -> Option<(f64, f64)> {
        let (here, there) = (station(at)?, station(after)?);
        let ([_, _, from], [_, _, to]) = (here.frame, there.frame);
        let angle = turn(from, to);
        let smooth = here.mitre.is_none() && there.mitre.is_none();
        if !smooth || angle <= JOIN_TOLERANCE {
            return None;
        }
        let radius = here.point.dist(there.point) / (2.0 * det::sin(0.5 * angle));
        // Square to the path at the first station, toward the way it turns.
        let inward = (to - from * from.dot(to)).normalized()?;
        Some(((point(at, column)? - here.point).dot(inward), radius))
    };
    let stretch = || -> Option<(f64, f64)> {
        // Back to the corner or end before the step, and on to the one after it.
        let sharp = |at: usize| station(at).is_some_and(|station| station.mitre.is_some());
        let (mut start, mut end, mut steps) = (at, after, 1);
        while steps < count && !sharp(start) {
            let Some(before) = previous(start) else { break };
            (start, steps) = (before, steps + 1);
        }
        while steps < count && !sharp(end) {
            let Some(onward) = next(end) else { break };
            (end, steps) = (onward, steps + 1);
        }
        // The column's run along each chord between stations, which a mitre's tangent does not
        // lie along.
        let (mut room, mut run, mut walk) = (0.0, 0.0, start);
        for _ in 0..steps {
            let onward = next(walk)?;
            let (here, there) = (station(walk)?, station(onward)?);
            room += (there.share - here.share).rem_euclid(1.0) * length;
            let chord = (there.point - here.point).normalized()?;
            run += (point(onward, column)? - point(walk, column)?).dot(chord);
            walk = onward;
        }
        Some((room - run, room))
    };
    let (reach, room) = bend().or_else(stretch).unwrap_or((f64::NAN, f64::NAN));
    Some(Refused::TooWide { reach, room })
}

/// The cage of the single chain `profile` carried along the single chain `path`. In each, one
/// curve ends where the next starts, and the chain is open, or closed when the last curve ends
/// where the first starts. A closed profile lies in one plane.
///
/// The profile stays where it is drawn, and the path moves it from the path's start: the end
/// of an open path nearer the profile, the point of a closed path nearest it. The path need
/// not touch the profile. Where a closed path starts at a sharp corner, the profile is the
/// section of the leg beside it that it lies across more squarely.
///
/// A closed profile on a closed path makes a ring, and on an open path a tube, closed at both
/// ends with `sweep.caps`, each end with the grid an extrusion's end takes. An open profile
/// makes a sheet, whose corners stay where they are on an open path. Faces point out of a
/// closed surface.
///
/// The profile is refused when it crosses or touches itself as the path sees it where it
/// starts: a closed profile in its plane, an open one seen along the path. An open one is
/// refused too when a strip of it lies along the path there ([`Refused::AlongPath`]), and
/// a twist when the profile turns by a half turn or more from one ring to the next
/// ([`Refused::WideStep`]): by the twist, and out of a plane by what the path's frames turn of
/// themselves.
pub fn swept(profile: &[Path], path: &[Path], sweep: &Sweep) -> Result<ProfileCage, Refused> {
    if !sweep.in_range() {
        return Err(Refused::Settings);
    }
    // A closed chain of fewer than three points goes out and back along one line.
    let no_area = |refused| match refused {
        Refused::Open => Refused::NotFlat,
        other => other,
    };
    let Chain {
        points: chain,
        turns,
        closed,
        ..
    } = joined(profile).map_err(no_area)?;
    if closed && sweep.segments < 3 {
        return Err(Refused::Settings);
    }
    let Rail {
        stations,
        closed: looped,
        facing,
        length,
    } = rail(path, &chain, sweep)?;
    let turns_round = sweep.twist / 360.0;
    let closes =
        (turns_round - turns_round.round()).abs() <= CLOSES && (sweep.scale - 1.0).abs() <= CLOSES;
    if looped && !closes {
        return Err(Refused::ClosedTwist);
    }
    if overtwisted(&stations, looped, sweep.twist) {
        return Err(Refused::WideStep);
    }
    let [_, _, heading] = facing;
    // A closed profile runs anticlockwise about the normal of its plane that points along the
    // path. An open one is seen along the path.
    let (chain, turns, normal) = if closed {
        let (chain, turns, normal) = flat(chain, turns, Some(heading))?;
        if normal.dot(heading) <= ACROSS {
            return Err(Refused::AlongPath);
        }
        (chain, turns, normal)
    } else {
        let sides = chain.windows(2).map(chord);
        let (across, long) = sides.fold((0.0, 0.0), |(across, long), side| {
            let seen = side - heading * side.dot(heading);
            (across + seen.len(), long + side.len())
        });
        if across <= ACROSS * long {
            return Err(Refused::AlongPath);
        }
        (chain, turns, heading)
    };
    let tolerance = profile
        .iter()
        .map(|path| path.tolerance)
        .fold(0.0, f64::max);
    if meets_itself(&chain, closed, normal, tolerance, &mut Search::default())? {
        return Err(Refused::MeetsItself);
    }
    let capped = closed && !looped && sweep.caps;
    let segments = sweep.segments + usize::from(capped && sweep.segments % 2 == 1);
    let sides = segments.saturating_mul(sweep.along);
    if sides > sweep.faces {
        return Err(Refused::Faces(sides));
    }
    let corner_angle = sweep.corner_angle.to_radians();
    let section = Section::new(&chain, &turns, closed, corner_angle, segments)?;
    // A closed profile shows every side across the path, since its plane does.
    if !closed && strip_along(&section, heading) {
        return Err(Refused::AlongPath);
    }
    let carry = Carry {
        stations: &stations,
        facing,
        twist: sweep.twist.to_radians(),
        scale: sweep.scale,
    };
    let ring = |ring: usize| {
        let carried = section.controls.iter();
        carried
            .map(|&control| carry.carried(ring, control))
            .collect::<Option<Vec<Vec3>>>()
    };
    let rings = (0..stations.len()).map(ring).collect::<Option<Vec<_>>>();
    let rings = rings.ok_or(Refused::PathSource)?;
    // Rings beyond every finite point come from a path that reaches too far.
    if rings.iter().flatten().any(|point| !point.is_finite()) {
        return Err(Refused::PathSource);
    }
    if let Some(refused) = folds(&rings, &stations, looped, length) {
        return Err(refused);
    }
    let creased: Vec<bool> = stations
        .iter()
        .map(|station| station.mitre.is_some())
        .collect();
    // With the profile anticlockwise about a normal along the path, the quad from one station
    // of the profile and ring to the next station, then to the next ring, faces outward.
    let mut cage = stack::stacked(stack::Stack {
        rings,
        sharp: &section.sharp,
        creased: &creased,
        columns: if closed {
            stack::Columns::Closed
        } else {
            stack::Columns::Open([true; 2])
        },
        closed: looped,
        solve: true,
        keep: true,
    });
    if capped {
        // The grid runs anticlockwise about `normal`, which points into the tube at its start
        // and out of it at its end.
        let last = stations.len().saturating_sub(1);
        stack::capped(
            &mut cage,
            &section.controls,
            &section.sharp,
            normal,
            [(0, false), (last, true)],
            |ring, point| carry.carried(ring, point).unwrap_or(point),
        )?;
    }
    if cage.faces.len() > sweep.faces {
        return Err(Refused::Faces(cage.faces.len()));
    }
    if cage.points.iter().any(|point| !point.is_finite()) {
        return Err(Refused::PathSource);
    }
    Ok(cage)
}
