//! The control cage of a closed flat profile extruded along the normal of its plane, for a
//! subdivision surface that passes through the profile.
//!
//! The profile is one closed chain of sampled curves that does not meet itself. A curve is
//! smooth pieces end to end, and the profile has a sharp corner where the directions of two
//! pieces differ by more than the corner angle: never inside a piece, however coarse its
//! samples. [`extruded`] puts stations on the chain at equal arc lengths between its sharp
//! corners and solves the ring of controls whose curve passes through every station. Rings of
//! those controls, stacked along the normal, are the cage's sides; a column of edges at a sharp
//! corner stays sharp. With closed ends each end ring is filled with a grid of quads behind a
//! sharp rim, which a profile without a sharp corner that turns inward can take.
//!
//! The curve of a ring is a uniform cubic B-spline: its point at a control is a sixth of the
//! two neighbours and two thirds of the control itself, and a sharp corner is its own point.
//! That is the limit of a Catmull-Clark cage along a sharp edge and across a regular grid whose
//! rows are copies of one another, so the finished surface is the prism over that curve and its
//! ends are flat.
//!
//! The same rings turned about an axis are the cage of a revolved profile ([`revolved`]), which
//! may be open as well: [`revolve`].
//!
//! Plain maths on points, with no kernel.
use solidcraft_math::Ring;
use solidcraft_math::det;
use solidcraft_math::prelude::*;
use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

mod cap;
mod limit;
mod revolve;
#[cfg(test)]
mod revolve_tests;
mod stack;
#[cfg(test)]
mod tests;

pub use revolve::{LEAN_PER_CELL, MAX_AROUND, MIN_ANGLE, TIP_RINGS, TipCells, Turn, on_axis, reach_from_axis, revolved};

/// The most segments around a profile.
pub const MAX_SEGMENTS: usize = 256;
/// The most segments along the distance.
pub const MAX_LAYERS: usize = 64;
/// The most source points of a profile.
pub const MAX_SOURCE_POINTS: usize = 32_768;
/// The largest gap between two source curves that still join, and the least distance between
/// two neighbouring stations, in the unit of the points.
pub const JOIN_TOLERANCE: f64 = 1e-7;
/// How far from the origin a source point lies at most.
pub const REACH: f64 = 100_000.0;
/// Two samples of a curve no further apart than this are one.
const REPEAT: f64 = 1e-10;
/// The most pairs of sides whose distance is measured to see whether a chain meets itself.
const MEETING_BUDGET: usize = 10_000_000;
/// How often a span is halved at the most to bring it close to its chords.
const HALVINGS: u8 = 30;

/// One source curve of a profile.
#[derive(Clone, Copy, Debug)]
pub struct Path<'a> {
    /// Its samples from its start to its end.
    pub points: &'a [Vec3],
    /// Its smooth pieces in order. Empty for a polyline, whose every chord is a piece.
    pub pieces: &'a [Piece],
    /// How far its chords lie from the curve at the most: 0 when they are the curve.
    pub tolerance: f64,
    /// Whether the chain runs along it from its start to its end.
    pub forward: bool,
}

/// One segment of a curve in space, on plain values.
#[derive(Clone, Copy, Debug)]
pub enum Span<'a> {
    /// The line from `a` to `b`.
    Line {
        /// Its start.
        a: Vec3,
        /// Its end.
        b: Vec3,
    },
    /// An arc round `center`, turning by `angle` (radians) about `axis` (right hand) from `a`.
    Arc {
        /// Its start.
        a: Vec3,
        /// Its centre.
        center: Vec3,
        /// The axis it turns about, of any length.
        axis: Vec3,
        /// The angle it turns by.
        angle: f64,
    },
    /// The sketch segment `seg` on `plane`.
    Curve {
        /// The sketch plane.
        plane: Plane,
        /// The segment.
        seg: Seg2,
    },
    /// A rational Bezier span over homogeneous control points `[x w, y w, z w, w]`, whose
    /// weights are positive.
    Bezier(&'a [[f64; 4]]),
}

/// The point a homogeneous control point stands for (`None` where its weight is not positive).
fn projected([x, y, z, w]: [f64; 4]) -> Option<Vec3> {
    (w > 0.0).then(|| Vec3::new(x / w, y / w, z / w)).filter(|point| point.is_finite())
}

/// The two halves of a Bezier span (de Casteljau at the middle).
fn split_middle(ctrl: &[[f64; 4]]) -> [Vec<[f64; 4]>; 2] {
    let mut row = ctrl.to_vec();
    let (mut left, mut right) = (Vec::with_capacity(ctrl.len()), Vec::with_capacity(ctrl.len()));
    while let (Some(&first), Some(&last)) = (row.first(), row.last()) {
        left.push(first);
        right.push(last);
        row = row.windows(2).map(|pair| std::array::from_fn(|c| 0.5 * (pair[0][c] + pair[1][c]))).collect();
    }
    right.reverse();
    [left, right]
}

/// One smooth piece of a source curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Which of the curve's samples is its last. It starts on the last sample of the piece
    /// before it, or on the curve's first.
    pub last: usize,
    /// The directions in which the curve leaves the piece's first sample and arrives at its
    /// last, of any length.
    pub tangents: [Vec3; 2],
}

/// A source curve as it is sampled: no two neighbouring samples are one, and every piece has
/// length.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sampled {
    /// The samples, from the curve's start to its end.
    pub points: Vec<Vec3>,
    /// The smooth pieces, in order.
    pub pieces: Vec<Piece>,
    /// How far the chords between the samples lie from the curve at the most: 0 for straight
    /// pieces.
    pub tolerance: f64,
}

impl Sampled {
    /// Adds a smooth piece: its samples, of which the first is the last one added before, and
    /// the directions in which it leaves its first sample and arrives at its last. A piece
    /// without length adds nothing.
    pub fn push(&mut self, samples: impl IntoIterator<Item = Vec3>, tangents: [Vec3; 2]) {
        let before = self.points.len().max(1);
        for sample in samples {
            if self.points.last().is_none_or(|last| last.dist(sample) > REPEAT) {
                self.points.push(sample);
            }
        }
        if self.points.len() > before {
            self.pieces.push(Piece { last: self.points.len() - 1, tangents });
        }
    }

    /// The curve `segs`, which lie end to end in a sketch on `plane`: a piece for each, every
    /// chord within `tolerance` of it. `None` when that takes more than `limit` points.
    #[must_use]
    pub fn on_plane(segs: &[Seg2], plane: &Plane, tolerance: f64, limit: usize) -> Option<Self> {
        let mut out = Self::default();
        for seg in segs {
            out.sketched(seg, plane, tolerance, limit)?;
        }
        Some(out)
    }

    /// The curve `spans`, which lie end to end in space (an edge's curve, a curve of a 3D
    /// sketch): a piece for each, every chord within `tolerance` of it. `None` when that takes
    /// more than `limit` points, or a span does not evaluate.
    #[must_use]
    pub fn along<'a>(spans: impl IntoIterator<Item = Span<'a>>, tolerance: f64, limit: usize) -> Option<Self> {
        let mut out = Self::default();
        for span in spans {
            let room = limit.checked_sub(out.points.len())?;
            let (samples, tangents, bent) = match span {
                Span::Curve { plane, seg } => {
                    out.sketched(&seg, &plane, tolerance, limit)?;
                    continue;
                }
                Span::Line { a, b } => (vec![a, b], [b - a; 2], false),
                Span::Arc { a, center, axis, angle } => {
                    // A chord that spans the angle 2 acos(1 - tolerance / radius) bulges by the
                    // tolerance. An arc no larger than the tolerance is within it of the chords
                    // of its halves.
                    let (radius, axis) = (a.dist(center), axis.normalized()?);
                    let step = if radius > tolerance { 2.0 * det::acos(1.0 - tolerance / radius) } else { std::f64::consts::PI };
                    let chords = (angle.abs() / step).ceil();
                    if chords.is_nan() || chords > room as f64 {
                        return None;
                    }
                    let chords = chords.max(1.0);
                    let arm = a - center;
                    let at = |turn: f64| {
                        let (sin, cos) = det::sin_cos(turn);
                        center + arm * cos + axis.cross(arm) * sin + axis * (axis.dot(arm) * (1.0 - cos))
                    };
                    let samples: Vec<Vec3> =
                        std::iter::once(a).chain((1..=chords as usize).map(|chord| at(angle * (chord as f64 / chords)))).collect();
                    // The way it turns: right hand about the axis for a positive angle.
                    let way = |point: Vec3| axis.cross(point - center) * angle.signum();
                    (samples, [way(a), way(at(angle))], true)
                }
                Span::Bezier(ctrl) => {
                    let points: Vec<Vec3> = ctrl.iter().map(|point| projected(*point)).collect::<Option<_>>()?;
                    let mut samples = vec![*points.first()?];
                    halved(ctrl, tolerance, room, &mut samples)?;
                    // The derivative at an end runs along its first control side; where that has
                    // no length the chord's direction stands in.
                    let along = |pair: Option<(&Vec3, &Vec3)>| pair.map_or(Vec3::ZERO, |(p, q)| *q - *p);
                    let n = points.len();
                    let first = along(points.first().zip(points.get(1)));
                    let last = along(n.checked_sub(2).and_then(|k| points.get(k)).zip(points.last()));
                    (samples, [first, last], true)
                }
            };
            if samples.iter().any(|sample| !sample.is_finite()) {
                return None;
            }
            out.push(samples, tangents.map(|way| way.normalized().unwrap_or(Vec3::ZERO)));
            if bent {
                out.tolerance = out.tolerance.max(tolerance);
            }
        }
        (out.points.len() <= limit).then_some(out)
    }

    /// Whether its chords add up to less than [`JOIN_TOLERANCE`]: a curve that short is none.
    #[must_use]
    pub fn is_short(&self) -> bool {
        length(&self.points) < JOIN_TOLERANCE
    }

    /// Adds the sketch segment `seg` on `plane` as a piece, in equal steps of its parameter.
    fn sketched(&mut self, seg: &Seg2, plane: &Plane, tolerance: f64, limit: usize) -> Option<()> {
        let room = limit.checked_sub(self.points.len())?;
        let chords = seg.chords(tolerance).ceil();
        if chords.is_nan() || chords > room as f64 {
            return None;
        }
        let chords = chords.max(1.0);
        let samples = (0..=chords as usize).map(|step| plane.to_world(seg.point_at(step as f64 / chords)));
        let tangents = [seg.start_tangent(), seg.end_tangent()];
        self.push(samples, tangents.map(|tangent| plane.dir_to_world(tangent)));
        if !matches!(seg, Seg2::Line { .. }) {
            self.tolerance = self.tolerance.max(tolerance);
        }
        Some(())
    }
}

/// Whether one of `points` is no point, or lies further than [`REACH`] from the origin.
#[must_use]
pub fn out_of_reach(points: impl IntoIterator<Item = Vec3>) -> bool {
    points.into_iter().any(|point| !point.is_finite() || point.len() > REACH)
}

/// How many ends of `curves` meet where the most of them do: the ends within
/// [`JOIN_TOLERANCE`] of one of them, itself among them. Curves that join into loops have 2,
/// and 0 is no curve at all.
#[must_use]
pub fn ends_meeting<'a>(curves: impl IntoIterator<Item = &'a Sampled>) -> usize {
    let ends: Vec<Vec3> = curves.into_iter().flat_map(|curve| curve.points.first().into_iter().chain(curve.points.last())).copied().collect();
    let near = |end: &Vec3| {
        let close = |other: &&Vec3| other.dist(*end) <= JOIN_TOLERANCE;
        ends.iter().filter(close).count()
    };
    ends.iter().map(near).max().unwrap_or(0)
}

/// Adds to `out` the points of the Bezier span over `ctrl` after its first, every chord within
/// `tolerance` of the span. A span lies among its control points, so it is halved until those
/// lie that close to its chord. `None` when that takes more than `room` points.
fn halved(ctrl: &[[f64; 4]], tolerance: f64, room: usize, out: &mut Vec<Vec3>) -> Option<()> {
    let before = out.len();
    let mut waiting = vec![(ctrl.to_vec(), 0u8)];
    while let Some((span, halvings)) = waiting.pop() {
        let hull: Vec<Vec3> = span.iter().map(|point| projected(*point)).collect::<Option<_>>()?;
        let (first, last) = (*hull.first()?, *hull.last()?);
        // How far a point lies from the chord, whose nearest point is an end or between them.
        let (chord, length) = (last - first, (last - first).dot(last - first));
        let off = |point: &Vec3| {
            let along = (*point - first).dot(chord);
            if along >= length {
                point.dist(last)
            } else if along > 0.0 {
                point.dist(first + chord * (along / length))
            } else {
                point.dist(first)
            }
        };
        if hull.iter().map(off).fold(0.0, f64::max) <= tolerance {
            if out.len() - before >= room {
                return None;
            }
            out.push(last);
        } else if halvings < HALVINGS {
            let [left, right] = split_middle(&span);
            waiting.push((right, halvings + 1));
            waiting.push((left, halvings + 1));
        } else {
            return None;
        }
    }
    Some(())
}

/// The samples of one smooth piece, and the directions in which the curve leaves the first of
/// them and arrives at the last.
type Run<'a> = (&'a [Vec3], [Vec3; 2]);

impl<'a> Path<'a> {
    /// Its smooth pieces in its own direction.
    fn runs(&self) -> Result<Vec<Run<'a>>, Refused> {
        if self.pieces.is_empty() {
            let chords = self.points.windows(2);
            return Ok(chords.map(|pair| (pair, [chord(pair); 2])).collect());
        }
        let mut first = 0;
        let mut runs = Vec::new();
        for piece in self.pieces {
            let points = self.points.get(first..=piece.last);
            let points = points.filter(|points| points.len() > 1);
            let points = points.ok_or(Refused::Source)?;
            let [start, end] = piece.tangents;
            if !start.is_finite() || !end.is_finite() {
                return Err(Refused::Source);
            }
            // Where the curve's derivative vanishes, its first or last chord is its direction.
            let or_chord = |tangent: Vec3, pair: Option<&[Vec3]>| match pair {
                Some(pair) if tangent.len() <= 0.0 => chord(pair),
                _ => tangent,
            };
            let last = points.get(points.len().saturating_sub(2)..);
            let tangents = [or_chord(start, points.get(..2)), or_chord(end, last)];
            runs.push((points, tangents));
            first = piece.last;
        }
        if first + 1 != self.points.len() {
            return Err(Refused::Source);
        }
        Ok(runs)
    }
}

/// How a profile is extruded. Lengths are in the unit of the points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extrusion {
    /// How far the profile goes along the normal of its plane, 0.001 to 10000 either way.
    pub distance: f64,
    /// Half of the distance to each side of the profile's plane.
    pub symmetric: bool,
    /// Segments around the profile, 3 to [`MAX_SEGMENTS`]. Closed ends take an even number: an
    /// odd one is raised by one.
    pub segments: usize,
    /// Segments along the distance, 1 to [`MAX_LAYERS`].
    pub layers: usize,
    /// The change of direction, in degrees from 1 to 180, above which the profile has a sharp
    /// corner.
    pub corner_angle: f64,
    /// Fill both ends.
    pub caps: bool,
}

impl Extrusion {
    /// Whether the distance, both segment counts and the corner angle are in their ranges.
    #[must_use]
    pub fn in_range(&self) -> bool {
        (1e-3..=10_000.0).contains(&self.distance.abs())
            && (3..=MAX_SEGMENTS).contains(&self.segments)
            && (1..=MAX_LAYERS).contains(&self.layers)
            && (1.0..=180.0).contains(&self.corner_angle)
    }
}

/// The cage of a profile carried along a second direction: a distance, or a turn about an axis.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileCage {
    /// The controls: the rings from the start of the second direction to its end, each in the
    /// profile's order, then the controls inside the start cap and inside the end cap, or those
    /// of the grids where a revolved profile meets its axis.
    pub points: Vec<Vec3>,
    /// Quads of controls, facing outward: the sides ring by ring, then the two caps or the
    /// grids at the axis.
    pub faces: Vec<Vec<usize>>,
    /// The edges that stay sharp: the columns at the profile's corners and, with closed ends,
    /// both rims.
    pub creases: Vec<[usize; 2]>,
    /// The controls that stay where they are: the corners of a revolved sheet and a pointed end
    /// of a profile on its axis. An extruded profile has none.
    pub corners: Vec<usize>,
    /// The controls of one ring.
    pub around: usize,
}

/// Why a profile was not extruded or revolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The distance or the angle, a segment count or the corner angle is outside its range.
    Settings,
    /// The source has no points, too many, or one that is not finite or lies too far out, or
    /// a curve's pieces do not match its samples.
    Source,
    /// The source curves join end to end into a chain that is not closed, or that closes over
    /// fewer than three points.
    Open,
    /// Two source curves that follow one another do not join end to end.
    Gap,
    /// The chain does not lie in one plane, or a closed one encloses no area.
    NotFlat,
    /// Two parts of the chain cross or touch.
    MeetsItself,
    /// More pairs of the chain's sides lie close together than are measured to see whether
    /// it meets itself.
    Tangled,
    /// The profile's sharp corners divide it into more parts than it has segments: the number
    /// of parts, which is that of the corners of a closed profile.
    Corners(usize),
    /// Two neighbouring stations fall on one point.
    Crowded,
    /// The stations lie in one line, so the ring of their controls encloses no area.
    Collapsed,
    /// With closed ends: a sharp corner of the profile turns inward.
    InwardCorner,
    /// With closed ends: no grid of quads fills an end without folding.
    Cap,
    /// The axis has no finite point within reach, or no direction.
    Axis,
    /// The profile lies on the axis.
    OnAxis,
    /// The profile does not lie in one half-plane beside the axis.
    OffPlane,
    /// An end of the profile, or a closed profile, lies just off the axis.
    NearAxis,
    /// The profile meets the axis elsewhere than at its ends or along one whole side of a closed
    /// profile.
    Touches,
    /// The curve through the profile's stations reaches the axis, or crosses it, elsewhere than
    /// at a pole: it swings past stations that lie close to the axis.
    CurveMeetsAxis,
    /// The profile meets the axis at both ends and has fewer than three segments.
    TwoPoles,
    /// With closed ends on a partial turn: a side of the closed profile lies on the axis.
    PoleCaps,
    /// A step of the turn around the axis is a half turn or more: its two rings lie across the
    /// axis from each other, or nearer the other way round.
    WideStep,
    /// The controls near the axis did not settle.
    Settle,
    /// The turn takes more quads than it may have: how many it takes.
    Faces(usize),
}

/// The cage of the closed chain `paths` extruded along the normal of its plane. One path ends
/// where the next starts, and the last where the first starts. The normal is the one the chain
/// runs anticlockwise about, or the one of the two that points along `toward` when that is
/// given (a sketch plane's own normal).
pub fn extruded(paths: &[Path], toward: Option<Vec3>, extrusion: &Extrusion) -> Result<ProfileCage, Refused> {
    if !extrusion.in_range() {
        return Err(Refused::Settings);
    }
    let Extrusion { distance, symmetric, segments, layers, corner_angle, caps } = *extrusion;
    // Curves that leave a gap leave the profile open.
    let gap_is_open = |refused| match refused {
        Refused::Gap => Refused::Open,
        other => other,
    };
    let Chain { points: chain, turns, closed, .. } = joined(paths).map_err(gap_is_open)?;
    if !closed {
        return Err(Refused::Open);
    }
    let (source, turns, normal) = flat(chain, turns, toward)?;
    let tolerance = paths.iter().map(|path| path.tolerance).fold(0.0, f64::max);
    if meets_itself(&source, true, normal, tolerance)? {
        return Err(Refused::MeetsItself);
    }
    let segments = segments + usize::from(caps && segments % 2 == 1);
    let section = Section::new(&source, &turns, true, corner_angle.to_radians(), segments)?;
    let start = if symmetric { -0.5 * distance } else { 0.0 };
    let offset = |ring: usize| normal * (start + distance * ring as f64 / layers as f64);
    let ring = |ring: usize| {
        let shift = offset(ring);
        let shifted = section.controls.iter().map(|&control| control + shift);
        shifted.collect::<Vec<Vec3>>()
    };
    // Seen against `normal` the ring runs anticlockwise, so a side quad faces outward when its
    // second ring lies further along `normal`. Rings the same distance apart are their own
    // columns' controls: the curve through points equally spaced on a line is that line.
    let forward = distance > 0.0;
    let mut cage = stack::stacked(stack::Stack {
        rings: (0..=layers).map(ring).collect(),
        sharp: &section.sharp,
        columns: stack::Columns::Closed,
        closed: false,
        solve: false,
        keep: forward,
    });
    if caps {
        // The grid runs anticlockwise about `normal`: it faces outward on the ring that lies
        // further along `normal`.
        stack::capped(&mut cage, &section.controls, &section.sharp, normal, [(0, !forward), (layers, forward)], |ring, point| point + offset(ring))?;
    }
    Ok(cage)
}

/// Source curves joined into one chain.
struct Chain {
    /// Its distinct points. The last point of a closed chain is its first and is not repeated.
    points: Vec<Vec3>,
    /// How far the profile turns at each point, in radians: 0 inside a smooth piece and at both
    /// ends of an open chain.
    turns: Vec<f64>,
    /// The directions in which the profile arrives at each point and leaves it, of any length:
    /// those of the smooth pieces that end and start there. Zero inside a piece, and where an
    /// open chain has nothing before its first point or after its last.
    ways: Vec<[Vec3; 2]>,
    closed: bool,
}

/// The paths joined into one chain.
fn joined(paths: &[Path]) -> Result<Chain, Refused> {
    let count = paths.iter().map(|path| path.points.len());
    let total = count.clone().fold(0usize, usize::saturating_add);
    if paths.is_empty() || count.clone().any(|count| count < 2) || total > MAX_SOURCE_POINTS {
        return Err(Refused::Source);
    }
    let mut out = Vec::<Vec3>::new();
    let mut turns = Vec::<f64>::new();
    let mut ways = Vec::<[Vec3; 2]>::new();
    // The directions in which the chain left its first point and arrived at its last.
    let mut ends: Option<[Vec3; 2]> = None;
    for path in paths {
        let mut runs = path.runs()?;
        if !path.forward {
            runs.reverse();
        }
        for (run, (points, [start, end])) in runs.into_iter().enumerate() {
            let (oriented, leaves, arrives): (Box<dyn Iterator<Item = &Vec3>>, _, _) =
                if path.forward { (Box::new(points.iter()), start, end) } else { (Box::new(points.iter().rev()), -end, -start) };
            let before = out.len().max(1);
            for (index, &point) in oriented.enumerate() {
                if out_of_reach([point]) {
                    return Err(Refused::Source);
                }
                match out.last() {
                    Some(last) if run == 0 && index == 0 && last.dist(point) > JOIN_TOLERANCE => {
                        return Err(Refused::Gap);
                    }
                    // A piece starts on the point the one before ended on, and a curve may
                    // repeat a sample.
                    Some(last) if index == 0 || last.dist(point) <= REPEAT => {}
                    _ => {
                        out.push(point);
                        turns.push(0.0);
                        ways.push([Vec3::ZERO; 2]);
                    }
                }
            }
            // A piece without length joins nothing.
            if out.len() > before {
                if let (Some([_, arrived]), Some(at)) = (ends, turns.get_mut(before - 1)) {
                    *at = turn(arrived, leaves);
                }
                if let Some([_, leaving]) = ways.get_mut(before - 1) {
                    *leaving = leaves;
                }
                if let Some([arriving, _]) = ways.last_mut() {
                    *arriving = arrives;
                }
                ends = Some([ends.map_or(leaves, |[left, _]| left), arrives]);
            }
        }
    }
    let closed = match (out.first(), out.last()) {
        (Some(first), Some(last)) => first.dist(*last) <= JOIN_TOLERANCE,
        _ => false,
    };
    if closed {
        out.pop();
        turns.pop();
        ways.pop();
        // One straight line closes no loop, and neither does one that goes out and back.
        if out.len() < 3 {
            return Err(Refused::Open);
        }
        // The chain's last piece ends on its first point.
        if let (Some([left, arrived]), Some(at)) = (ends, turns.first_mut()) {
            *at = turn(arrived, left);
        }
        if let (Some([_, arrived]), Some([arriving, _])) = (ends, ways.first_mut()) {
            *arriving = arrived;
        }
    }
    Ok(Chain { points: out, turns, ways, closed })
}

/// The vector area of the closed chain `points`; `None` when it is far below the square of the
/// chain's length, as that of a chain that only goes out and back.
fn enclosed(points: &[Vec3]) -> Option<Vec3> {
    let ring = Ring::new(points.to_vec());
    let length = ring.edges().map(|(a, b)| a.dist(*b)).sum::<f64>();
    let area = ring.area_vector();
    (area.len() > 1e-9 * length * length).then_some(area)
}

/// The chain running anticlockwise about the unit normal of its plane, with its turns, and that
/// normal: the one along `toward`, when given.
fn flat(mut chain: Vec<Vec3>, mut turns: Vec<f64>, toward: Option<Vec3>) -> Result<(Vec<Vec3>, Vec<f64>, Vec3), Refused> {
    let origin = chain.first().copied().ok_or(Refused::Source)?;
    let mut normal = enclosed(&chain).and_then(Vec3::normalized).ok_or(Refused::NotFlat)?;
    let reach = chain.iter().map(|point| point.dist(origin)).fold(0.0, f64::max);
    if chain.iter().any(|&point| (point - origin).dot(normal).abs() > 1e-7 * (1.0 + reach)) {
        return Err(Refused::NotFlat);
    }
    if toward.is_some_and(|toward| toward.dot(normal) < 0.0) {
        normal = -normal;
        chain.reverse();
        turns.reverse();
    }
    Ok((chain, turns, normal))
}

/// Whether two parts of the chain `source`, flat about the unit `normal`, cross or touch: a
/// `closed` chain has a side from its last point to its first, an open one ends there.
/// Two neighbouring sides meet beyond their corner when the far end of one lies within
/// [`JOIN_TOLERANCE`] of the other: the chain runs back along itself there, while a corner
/// short of that, however tight, joins two sides that meet nowhere else.
/// Two of its sides that are not neighbours cross or touch when they come within
/// [`JOIN_TOLERANCE`] of each other. Where the sides are chords that lie up to `tolerance` from
/// their curves, two curves that touch have chords up to twice that apart, wherever the samples
/// fall: such sides touch too, unless the chain between them is thin ([`thin`]), where its
/// chords are up to three times as far apart. The sides
/// are swept in the order in which they start along one direction of the plane, and only two
/// whose boxes meet are measured, at most [`MEETING_BUDGET`] pairs.
fn meets_itself(source: &[Vec3], closed: bool, normal: Vec3, tolerance: f64) -> Result<bool, Refused> {
    let Some(&origin) = source.first() else {
        return Ok(false);
    };
    let across = normal.any_perp();
    let along = normal.cross(across);
    // A side shorter than the tolerance is left out, so that the two beside it are neighbours.
    let mut corners = Vec::<Vec2>::new();
    for &point in source {
        let corner = Vec2::new((point - origin).dot(across), (point - origin).dot(along));
        if corners.last().is_none_or(|last| last.dist(corner) > JOIN_TOLERANCE) {
            corners.push(corner);
        }
    }
    while closed && corners.len() > 1 && corners.first().zip(corners.last()).is_some_and(|(first, last)| first.dist(*last) <= JOIN_TOLERANCE) {
        corners.pop();
    }
    let count = corners.len();
    let ring = Ring::new(corners);
    let mut around: Vec<(Vec2, Vec2)> = ring.edges().map(|(a, b)| (*a, *b)).collect();
    if !closed {
        // The side from the last corner back to the first is none of an open chain's.
        around.pop();
    }
    // Two neighbours meet at their corner; they meet beyond it only where one runs back along
    // the other, so that the far end of one lies on the other. A closed chain of two corners
    // is no profile at all and is left to what it lacks.
    let corners_between = match (closed, around.len()) {
        (true, 0..=2) => 0,
        (true, sides) => sides,
        (false, sides) => sides.saturating_sub(1),
    };
    let next = around.iter().cycle().skip(1);
    if around.iter().zip(next).take(corners_between).any(|(&(a, b), &(_, c))| {
        solidcraft_math::profile::segment_distance(c, c, a, b) <= JOIN_TOLERANCE
            || solidcraft_math::profile::segment_distance(a, a, b, c) <= JOIN_TOLERANCE
    }) {
        return Ok(true);
    }
    let mut sides: Vec<(usize, Vec2, Vec2)> = (0..count).zip(&around).map(|(index, &(a, b))| (index, a, b)).collect();
    let reach = JOIN_TOLERANCE + 2.0 * tolerance;
    sides.sort_by(|(_, a, b), (_, c, d)| a.x.min(b.x).total_cmp(&c.x.min(d.x)));
    let mut measured = 0usize;
    for (position, &(index, a, b)) in sides.iter().enumerate() {
        let right = a.x.max(b.x) + reach;
        for &(other, c, d) in sides.iter().skip(position + 1) {
            if c.x.min(d.x) > right {
                break;
            }
            let apart = index.abs_diff(other);
            let neighbours = apart == 1 || apart + 1 == count;
            let beside = c.y.min(d.y) <= a.y.max(b.y) + reach && a.y.min(b.y) <= c.y.max(d.y) + reach;
            if neighbours || !beside {
                continue;
            }
            measured += 1;
            if measured > MEETING_BUDGET {
                return Err(Refused::Tangled);
            }
            let distance = segment_distance(a, b, c, d);
            if distance <= JOIN_TOLERANCE {
                return Ok(true);
            }
            if distance > reach {
                continue;
            }
            // Either way round a closed chain from one to the other.
            let (first, second) = (index.min(other), index.max(other));
            let tip = thin(&around, first, second, 3.0 * reach, &mut measured)
                || (closed && thin(&around, second, first + count, 3.0 * reach, &mut measured));
            if measured > MEETING_BUDGET {
                return Err(Refused::Tangled);
            }
            if !tip {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the chain of the sides `around` stays within `link` of itself all the way from its
/// side `from` on to its side `to`, the sides numbered on round a closed chain: the two are
/// then the sides of one thin tip, such as a trailing edge, or of a thin stretch of the profile,
/// and not two parts of it that touch. One of the two gives way to the side next to it, nearer
/// to the other, when the corner between those lies within `link` of the other, until the two
/// are neighbours. `measured` counts the distances measured, which stops the search above
/// [`MEETING_BUDGET`].
fn thin(around: &[(Vec2, Vec2)], mut from: usize, mut to: usize, link: f64, measured: &mut usize) -> bool {
    let side = |index: usize| around.get(index % around.len()).copied();
    // Whether the side `starts` begins within `link` of the side `facing`.
    let close = |starts: usize, facing: usize| {
        side(starts).zip(side(facing)).is_some_and(|((corner, _), (c, d))| segment_distance(corner, corner, c, d) <= link)
    };
    while to > from + 1 && *measured <= MEETING_BUDGET {
        *measured += 2;
        if close(from + 1, to) {
            from += 1;
        } else if close(to, from) {
            to -= 1;
        } else {
            return false;
        }
    }
    to <= from + 1
}

/// The distance between segments `ab` and `cd` (0 where they cross), by scx's distance of a point
/// from a segment.
fn segment_distance(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        return 0.0;
    }
    let p = |v: Vec2| scx_num::vector2d::Point2::new(v.x, v.y);
    let to = |q: Vec2, s: Vec2, e: Vec2| scx_num::line::segment_point_distance_2d(p(s), p(e), p(q)).0;
    to(a, c, d).min(to(b, c, d)).min(to(c, a, b)).min(to(d, a, b))
}

/// The angle between two directions, 0 to pi.
fn turn(before: Vec3, after: Vec3) -> f64 {
    det::atan2(before.cross(after).len(), before.dot(after))
}

/// A profile sampled into stations and the controls whose curve passes through them: a ring of
/// a closed profile, a row from end to end of an open one.
struct Section {
    /// The points of the profile the curve passes through.
    stations: Vec<Vec3>,
    /// How far along the profile each station lies from the first.
    lengths: Vec<f64>,
    /// The stations at sharp corners.
    sharp: Vec<bool>,
    /// The profile closes on itself: the last station is followed by the first.
    closed: bool,
    /// The controls, one for each station.
    controls: Vec<Vec3>,
}

impl Section {
    /// Stations on the chain `source`, which turns by `turns` (radians) at its points: one to
    /// each of `segments` segments of a closed chain, and one more on an open chain, whose ends
    /// are stations. A point where the chain turns by more than `corner_angle` is a station of
    /// its own and stays sharp; the first one starts a ring. From one corner or end to the next,
    /// or once round a chain without any, the stations lie at equal arc lengths.
    fn new(source: &[Vec3], turns: &[f64], closed: bool, corner_angle: f64, segments: usize) -> Result<Self, Refused> {
        let last = source.len().saturating_sub(1);
        // The ends of an open chain are no corners.
        let inner = |index: usize| closed || (index > 0 && index < last);
        let turns = turns.iter().enumerate();
        let corners: Vec<bool> = turns.map(|(index, turn)| *turn > corner_angle && inner(index)).collect();
        let smooth = closed && !corners.contains(&true);
        // Once round a closed chain from its first corner and back onto it; an open chain from
        // end to end.
        let (first, steps) = if closed {
            let first = corners.iter().position(|corner| *corner).unwrap_or(0);
            (first, source.len() + 1)
        } else {
            (0, source.len())
        };
        let walk = source.iter().zip(&corners).cycle().skip(first);
        let mut spans = Vec::<Vec<Vec3>>::new();
        let mut span = Vec::new();
        for (index, (&vertex, &corner)) in walk.take(steps).enumerate() {
            span.push(vertex);
            if index > 0 && (corner || index + 1 == steps) {
                spans.push(std::mem::replace(&mut span, vec![vertex]));
            }
        }
        if spans.len() > segments {
            return Err(Refused::Corners(spans.len()));
        }
        let mut stations = Vec::new();
        let mut lengths = Vec::new();
        let mut sharp = Vec::new();
        let mut walked = 0.0;
        for (span, count) in spans.iter().zip(shares(&spans, segments)) {
            for (index, (station, along)) in divided(span, count).into_iter().enumerate() {
                // A span starts on a corner, but for the one an open chain starts with.
                sharp.push(index == 0 && !smooth && (closed || !stations.is_empty()));
                stations.push(station);
                lengths.push(walked + along);
            }
            walked += length(span);
        }
        if !closed {
            stations.extend(source.last());
            lengths.push(walked);
            sharp.push(false);
        }
        let controls = controls_through(&stations, &sharp, closed);
        let section = Self { stations, lengths, sharp, closed, controls };
        if section.stations.len() != segments + usize::from(!closed) || section.crowded() {
            return Err(Refused::Crowded);
        }
        // Stations in one line have their controls in it too: no ring of a closed profile.
        if closed && enclosed(&section.controls).is_none() {
            return Err(Refused::Collapsed);
        }
        Ok(section)
    }

    /// Whether two neighbouring stations, or two neighbouring controls, fall together.
    fn crowded(&self) -> bool {
        let close = |(a, b): (&Vec3, &Vec3)| {
            let gap = a.dist(*b);
            gap.is_nan() || gap <= JOIN_TOLERANCE
        };
        let crowded = |points: &[Vec3]| {
            let wrap = points.first().filter(|_| self.closed);
            let after = points.iter().skip(1).chain(wrap);
            points.iter().zip(after).any(close)
        };
        crowded(&self.stations) || crowded(&self.controls)
    }

    /// Puts the stations `new`, each with how far along the profile it lies, before station
    /// `at` of an open profile, none of them sharp, and solves the controls again.
    fn insert(&mut self, at: usize, new: &[(Vec3, f64)]) -> Result<(), Refused> {
        /// `old` with `new` before its item `at`.
        fn grown<T: Copy>(old: &[T], at: usize, new: impl Iterator<Item = T>) -> Vec<T> {
            let before = old.iter().take(at).copied();
            before.chain(new).chain(old.iter().skip(at).copied()).collect()
        }
        self.stations = grown(&self.stations, at, new.iter().map(|(station, _)| *station));
        self.lengths = grown(&self.lengths, at, new.iter().map(|(_, length)| *length));
        self.sharp = grown(&self.sharp, at, new.iter().map(|_| false));
        self.controls = controls_through(&self.stations, &self.sharp, self.closed);
        if self.crowded() {
            return Err(Refused::Crowded);
        }
        Ok(())
    }
}

/// The controls of the curve that passes through `points`, a ring when `closed`. A point that
/// is `fixed`, and each end of an open row, is its own control, and the curve has a corner
/// there; the controls between two such points are solved with those two given
/// ([`fixed_ends`]), and those of a ring without any all at once ([`cyclic`]).
fn controls_through(points: &[Vec3], fixed: &[bool], closed: bool) -> Vec<Vec3> {
    let count = points.len();
    let last = count.saturating_sub(1);
    let held = |index: &usize| fixed.get(*index) == Some(&true) || (!closed && (*index == 0 || *index == last));
    let marks: Vec<usize> = (0..count).filter(held).collect();
    let Some(&first) = marks.first() else {
        return cyclic(points);
    };
    // From each held point to the next, and round a ring from the last back onto the first.
    let ends = marks.iter().skip(1).copied();
    let ends = ends.chain(closed.then_some(first + count));
    let mut out = points.to_vec();
    for (&from, to) in marks.iter().zip(ends) {
        let wrapped = |index: usize| if index < count { index } else { index - count };
        let span: Vec<Vec3> = (from..=to).filter_map(|index| points.get(wrapped(index)).copied()).collect();
        for (index, control) in (from..to).zip(fixed_ends(&span)) {
            if let Some(slot) = out.get_mut(wrapped(index)) {
                *slot = control;
            }
        }
    }
    out
}

/// The length of a polyline.
fn length(points: &[Vec3]) -> f64 {
    points.windows(2).map(|pair| chord(pair).len()).sum()
}

/// From the first of two points to the second.
fn chord(pair: &[Vec3]) -> Vec3 {
    match pair {
        [a, b] => *b - *a,
        _ => Vec3::ZERO,
    }
}

/// How many of `segments` each span takes: one each, then the span whose segments are longest
/// takes the next. Among equals the longer span goes first, then the earlier one, so the equal
/// sides of a symmetric profile take equal numbers.
fn shares(spans: &[Vec<Vec3>], segments: usize) -> Vec<usize> {
    let lengths: Vec<f64> = spans.iter().map(|span| length(span)).collect();
    let mut counts = vec![1usize; spans.len()];
    for _ in spans.len()..segments {
        let mut widest: Option<(usize, f64, f64)> = None;
        for (span, (&length, &count)) in lengths.iter().zip(&counts).enumerate() {
            let width = length / count as f64;
            let wider = widest
                .is_none_or(|(_, old, old_length)| width > old * (1.0 + 1e-9) || (width >= old * (1.0 - 1e-9) && length > old_length * (1.0 + 1e-9)));
            if wider {
                widest = Some((span, width, length));
            }
        }
        if let Some(count) = widest.and_then(|(span, _, _)| counts.get_mut(span)) {
            *count += 1;
        }
    }
    counts
}

/// `count` points on a polyline at equal arc lengths, from its first point, each with its arc
/// length from there; its last point is left to whatever follows.
fn divided(points: &[Vec3], count: usize) -> Vec<(Vec3, f64)> {
    let total = length(points);
    let mut out = Vec::new();
    let mut walked = 0.0;
    let mut pairs = points.windows(2).peekable();
    for step in 0..count {
        let target = total * step as f64 / count as f64;
        while let Some(&pair) = pairs.peek() {
            let long = chord(pair).len();
            // The last chord takes whatever rounding left over.
            if walked + long >= target || pairs.len() == 1 {
                let along = if long > 0.0 { ((target - walked) / long).min(1.0) } else { 0.0 };
                out.extend(pair.first().map(|&from| (from + chord(pair) * along, target)));
                break;
            }
            walked += long;
            pairs.next();
        }
    }
    out
}

/// Solves `c[i-1] + 4 c[i] + c[i+1] = right[i]` with nothing before the first unknown and
/// nothing after the last, by elimination along the diagonal. The pivots stay above 3.7.
fn solved(mut right: Vec<Vec3>) -> Vec<Vec3> {
    let mut uppers = Vec::new();
    let (mut upper, mut before) = (0.0, Vec3::ZERO);
    for value in &mut right {
        let pivot = 4.0 - upper;
        *value = (*value - before) / pivot;
        upper = 1.0 / pivot;
        uppers.push(upper);
        before = *value;
    }
    let mut after = Vec3::ZERO;
    for (value, upper) in right.iter_mut().zip(uppers).rev() {
        *value -= after * upper;
        after = *value;
    }
    right
}

/// The controls of a span from one sharp corner to the next, without the last: the curve
/// passes through `stations`, whose first and last are the corners and their own controls.
fn fixed_ends(stations: &[Vec3]) -> Vec<Vec3> {
    let (Some(&first), Some(&last)) = (stations.first(), stations.last()) else {
        return Vec::new();
    };
    let inner = stations.len().saturating_sub(2);
    let mut right: Vec<Vec3> = stations.iter().skip(1).take(inner).map(|&p| p * 6.0).collect();
    if let Some(value) = right.first_mut() {
        *value -= first;
    }
    if let Some(value) = right.last_mut() {
        *value -= last;
    }
    let mut out = vec![first];
    out.extend(solved(right));
    out
}

/// The controls of a ring without corners whose curve passes through `stations`. The first
/// control is found last: the others are solved once without it and once for its share.
fn cyclic(stations: &[Vec3]) -> Vec<Vec3> {
    let Some((&first, rest)) = stations.split_first() else {
        return Vec::new();
    };
    let ends = |values: &[Vec3]| match (values.first(), values.last()) {
        (Some(&a), Some(&b)) => a + b,
        _ => Vec3::ZERO,
    };
    let without = solved(rest.iter().map(|&p| p * 6.0).collect());
    // Each of the two neighbours of the first control has one of it on its right-hand side.
    let mut right = vec![Vec3::ZERO; rest.len()];
    if let Some(value) = right.first_mut() {
        value.x -= 1.0;
    }
    if let Some(value) = right.last_mut() {
        value.x -= 1.0;
    }
    let share = solved(right);
    let control = (first * 6.0 - ends(&without)) / (4.0 + ends(&share).x);
    let others = without.iter().zip(&share).map(|(&own, part)| own + control * part.x);
    std::iter::once(control).chain(others).collect()
}
