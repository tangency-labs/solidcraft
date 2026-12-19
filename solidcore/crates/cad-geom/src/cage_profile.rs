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
//! Plain maths on points, with no kernel.
use crate::bezier::HPoint;
use crate::det;
use crate::path::{PathSpan, rotate_about};
use crate::prelude::*;
use crate::ring::Ring;
use cad_values::{Plane, Seg2, Vec2, Vec3};

mod cap;
#[cfg(test)]
mod tests;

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
            if self
                .points
                .last()
                .is_none_or(|last| last.dist(sample) > REPEAT)
            {
                self.points.push(sample);
            }
        }
        if self.points.len() > before {
            self.pieces.push(Piece {
                last: self.points.len() - 1,
                tangents,
            });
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
    pub fn along(spans: &[PathSpan], tolerance: f64, limit: usize) -> Option<Self> {
        let mut out = Self::default();
        for span in spans {
            let room = limit.checked_sub(out.points.len())?;
            let (mut samples, mut bent) = (vec![span.start()], true);
            match *span {
                PathSpan::Curve { plane, seg } => {
                    out.sketched(&seg, &plane, tolerance, limit)?;
                    continue;
                }
                PathSpan::Line { b, .. } => {
                    samples.push(b);
                    bent = false;
                }
                PathSpan::Arc {
                    a,
                    center,
                    axis,
                    angle,
                } => {
                    // A chord that spans the angle 2 acos(1 - tolerance / radius) bulges by the
                    // tolerance. An arc no larger than the tolerance is within it of the chords
                    // of its halves.
                    let (radius, axis) = (a.dist(center), axis.normalized()?);
                    let step = if radius > tolerance {
                        2.0 * det::acos(1.0 - tolerance / radius)
                    } else {
                        std::f64::consts::PI
                    };
                    let chords = (angle.abs() / step).ceil();
                    if chords.is_nan() || chords > room as f64 {
                        return None;
                    }
                    let chords = chords.max(1.0);
                    samples.extend((1..=chords as usize).map(|chord| {
                        rotate_about(a, center, axis, angle * (chord as f64 / chords))
                    }));
                }
                PathSpan::Bezier(span) => halved(span.ctrl(), tolerance, room, &mut samples)?,
            }
            if samples.iter().any(|sample| !sample.is_finite()) {
                return None;
            }
            // A span whose derivative vanishes at an end takes its chord's direction there. An
            // arc that turns by a negative angle runs against the directions it is given.
            let back = matches!(*span, PathSpan::Arc { angle, .. } if angle < 0.0);
            let along = |(a, b): (Vec3, Vec3)| if back { [-a, -b] } else { [a, b] };
            let tangents = span.tangents().map_or([Vec3::ZERO; 2], along);
            out.push(samples, tangents);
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
        let samples =
            (0..=chords as usize).map(|step| plane.to_world(seg.point_at(step as f64 / chords)));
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
    points
        .into_iter()
        .any(|point| !point.is_finite() || point.len() > REACH)
}

/// How many ends of `curves` meet where the most of them do: the ends within
/// [`JOIN_TOLERANCE`] of one of them, itself among them. Curves that join into loops have 2,
/// and 0 is no curve at all.
#[must_use]
pub fn ends_meeting<'a>(curves: impl IntoIterator<Item = &'a Sampled>) -> usize {
    let ends: Vec<Vec3> = curves
        .into_iter()
        .flat_map(|curve| curve.points.first().into_iter().chain(curve.points.last()))
        .copied()
        .collect();
    let near = |end: &Vec3| {
        let close = |other: &&Vec3| other.dist(*end) <= JOIN_TOLERANCE;
        ends.iter().filter(close).count()
    };
    ends.iter().map(near).max().unwrap_or(0)
}

/// Adds to `out` the points of the Bezier span over `ctrl` after its first, every chord within
/// `tolerance` of the span. A span lies among its control points, so it is halved until those
/// lie that close to its chord. `None` when that takes more than `room` points.
fn halved(ctrl: &[HPoint], tolerance: f64, room: usize, out: &mut Vec<Vec3>) -> Option<()> {
    let before = out.len();
    let mut waiting = vec![(ctrl.to_vec(), 0u8)];
    while let Some((span, halvings)) = waiting.pop() {
        let hull: Vec<Vec3> = span
            .iter()
            .map(|point| point.project())
            .collect::<Option<_>>()?;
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
            let (left, right) = crate::bezier::split(&span, 0.5);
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

/// An extruded profile's cage.
#[derive(Clone, Debug, PartialEq)]
pub struct Extruded {
    /// The controls: the rings from the start of the distance to its end, each in the
    /// profile's order, then the controls inside the start cap and inside the end cap.
    pub points: Vec<Vec3>,
    /// Quads of controls, facing outward: the sides ring by ring, then the two caps.
    pub faces: Vec<Vec<usize>>,
    /// The edges that stay sharp: the columns at the profile's corners and, with closed ends,
    /// both rims.
    pub creases: Vec<[usize; 2]>,
    /// The controls of one ring.
    pub around: usize,
}

/// Why a profile was not extruded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The distance, a segment count or the corner angle is outside its range.
    Settings,
    /// The source has no points, too many, or one that is not finite or lies too far out, or
    /// a curve's pieces do not match its samples.
    Source,
    /// The source curves do not join end to end into one closed chain.
    Open,
    /// The chain does not lie in one plane, or encloses no area.
    NotFlat,
    /// Two parts of the chain cross or touch.
    MeetsItself,
    /// More pairs of the chain's sides lie close together than are measured to see whether
    /// it meets itself.
    Tangled,
    /// The profile has more sharp corners than segments: the number of corners.
    Corners(usize),
    /// Two neighbouring stations fall on one point.
    Crowded,
    /// The stations lie in one line, so the ring of their controls encloses no area.
    Collapsed,
    /// With closed ends: a sharp corner of the profile turns inward.
    InwardCorner,
    /// With closed ends: no grid of quads fills an end without folding.
    Cap,
}

/// The cage of the closed chain `paths` extruded along the normal of its plane. One path ends
/// where the next starts, and the last where the first starts. The normal is the one the chain
/// runs anticlockwise about, or the one of the two that points along `toward` when that is
/// given (a sketch plane's own normal).
pub fn extruded(
    paths: &[Path],
    toward: Option<Vec3>,
    extrusion: &Extrusion,
) -> Result<Extruded, Refused> {
    if !extrusion.in_range() {
        return Err(Refused::Settings);
    }
    let Extrusion {
        distance,
        symmetric,
        segments,
        layers,
        corner_angle,
        caps,
    } = *extrusion;
    let (chain, turns) = joined(paths)?;
    let (source, turns, normal) = flat(chain, turns, toward)?;
    let tolerance = paths.iter().map(|path| path.tolerance).fold(0.0, f64::max);
    if meets_itself(&source, normal, tolerance)? {
        return Err(Refused::MeetsItself);
    }
    let segments = segments + usize::from(caps && segments % 2 == 1);
    let section = Section::new(&source, &turns, corner_angle.to_radians(), segments)?;
    let around = section.controls.len();
    let start = if symmetric { -0.5 * distance } else { 0.0 };
    let offset = |ring: usize| normal * (start + distance * ring as f64 / layers as f64);
    let mut points = Vec::new();
    for ring in 0..=layers {
        let shift = offset(ring);
        points.extend(section.controls.iter().map(|&control| control + shift));
    }
    // Seen against `normal` the ring runs anticlockwise, so a side quad faces outward when its
    // second ring lies further along `normal`.
    let forward = distance > 0.0;
    let next = |index: usize| if index + 1 == around { 0 } else { index + 1 };
    let mut faces = Vec::new();
    let mut creases = Vec::new();
    for layer in 0..layers {
        let (low, high) = (layer * around, (layer + 1) * around);
        for (index, sharp) in section.sharp.iter().enumerate() {
            let quad = [
                low + index,
                low + next(index),
                high + next(index),
                high + index,
            ];
            faces.push(outward(quad, forward));
            if *sharp {
                creases.push([low + index, high + index]);
            }
        }
    }
    if caps {
        if cap::sharp_corner_turns_inward(&section.controls, &section.sharp, normal) {
            return Err(Refused::InwardCorner);
        }
        let cap = cap::grid(&section.controls, normal).ok_or(Refused::Cap)?;
        // The grid runs anticlockwise about `normal`: it faces outward on the ring that lies
        // further along `normal`.
        for (ring, faces_normal) in [(0, !forward), (layers, forward)] {
            let (first, inner, shift) = (ring * around, points.len(), offset(ring));
            points.extend(cap.points.iter().map(|&point| point + shift));
            let placed = |node: usize| {
                if node < around {
                    first + node
                } else {
                    inner + node - around
                }
            };
            for quad in &cap.faces {
                faces.push(outward(quad.map(placed), faces_normal));
            }
            creases.extend((0..around).map(|index| [first + index, first + next(index)]));
        }
    }
    Ok(Extruded {
        points,
        faces,
        creases,
        around,
    })
}

/// The quad as given, or turned over.
fn outward([a, b, c, d]: [usize; 4], keep: bool) -> Vec<usize> {
    if keep {
        vec![a, b, c, d]
    } else {
        vec![d, c, b, a]
    }
}

/// The paths joined into one closed chain of distinct points, the last point not repeated, and
/// how far the profile turns at each of them, in radians: 0 inside a smooth piece.
fn joined(paths: &[Path]) -> Result<(Vec<Vec3>, Vec<f64>), Refused> {
    let count = paths.iter().map(|path| path.points.len());
    let total = count.clone().fold(0usize, usize::saturating_add);
    if paths.is_empty() || count.clone().any(|count| count < 2) || total > MAX_SOURCE_POINTS {
        return Err(Refused::Source);
    }
    // One straight line closes no loop.
    if total < 3 {
        return Err(Refused::Open);
    }
    let mut out = Vec::<Vec3>::new();
    let mut turns = Vec::<f64>::new();
    // The directions in which the chain left its first point and arrived at its last.
    let mut ends: Option<[Vec3; 2]> = None;
    for path in paths {
        let mut runs = path.runs()?;
        if !path.forward {
            runs.reverse();
        }
        for (run, (points, [start, end])) in runs.into_iter().enumerate() {
            let (oriented, leaves, arrives): (Box<dyn Iterator<Item = &Vec3>>, _, _) =
                if path.forward {
                    (Box::new(points.iter()), start, end)
                } else {
                    (Box::new(points.iter().rev()), -end, -start)
                };
            let before = out.len().max(1);
            for (index, &point) in oriented.enumerate() {
                if out_of_reach([point]) {
                    return Err(Refused::Source);
                }
                match out.last() {
                    Some(last) if run == 0 && index == 0 && last.dist(point) > JOIN_TOLERANCE => {
                        return Err(Refused::Open);
                    }
                    // A piece starts on the point the one before ended on, and a curve may
                    // repeat a sample.
                    Some(last) if index == 0 || last.dist(point) <= REPEAT => {}
                    _ => {
                        out.push(point);
                        turns.push(0.0);
                    }
                }
            }
            // A piece without length joins nothing.
            if out.len() > before {
                if let (Some([_, arrived]), Some(at)) = (ends, turns.get_mut(before - 1)) {
                    *at = turn(arrived, leaves);
                }
                ends = Some([ends.map_or(leaves, |[left, _]| left), arrives]);
            }
        }
    }
    match (out.first(), out.last()) {
        (Some(first), Some(last)) if first.dist(*last) <= JOIN_TOLERANCE => {}
        _ => return Err(Refused::Open),
    }
    out.pop();
    turns.pop();
    if out.len() < 3 {
        return Err(Refused::Open);
    }
    // The chain's last piece ends on its first point.
    if let (Some([left, arrived]), Some(at)) = (ends, turns.first_mut()) {
        *at = turn(arrived, left);
    }
    Ok((out, turns))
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
fn flat(
    mut chain: Vec<Vec3>,
    mut turns: Vec<f64>,
    toward: Option<Vec3>,
) -> Result<(Vec<Vec3>, Vec<f64>, Vec3), Refused> {
    let origin = chain.first().copied().ok_or(Refused::Source)?;
    let mut normal = enclosed(&chain)
        .and_then(Vec3::normalized)
        .ok_or(Refused::NotFlat)?;
    let reach = chain
        .iter()
        .map(|point| point.dist(origin))
        .fold(0.0, f64::max);
    if chain
        .iter()
        .any(|&point| (point - origin).dot(normal).abs() > 1e-7 * (1.0 + reach))
    {
        return Err(Refused::NotFlat);
    }
    if toward.is_some_and(|toward| toward.dot(normal) < 0.0) {
        normal = -normal;
        chain.reverse();
        turns.reverse();
    }
    Ok((chain, turns, normal))
}

/// Whether two parts of the closed chain `source`, flat about the unit `normal`, cross or touch.
/// Two of its sides that are not neighbours cross or touch when they come within
/// [`JOIN_TOLERANCE`] of each other. Where the sides are chords that lie up to `tolerance` from
/// their curves, two curves that touch have chords up to twice that apart, wherever the samples
/// fall: such sides touch too, unless the chain between them is thin ([`thin`]), where its
/// chords are up to three times as far apart. The sides
/// are swept in the order in which they start along one direction of the plane, and only two
/// whose boxes meet are measured, at most [`MEETING_BUDGET`] pairs.
fn meets_itself(source: &[Vec3], normal: Vec3, tolerance: f64) -> Result<bool, Refused> {
    let Some(&origin) = source.first() else {
        return Ok(false);
    };
    let across = normal.any_perp();
    let along = normal.cross(across);
    // A side shorter than the tolerance is left out, so that the two beside it are neighbours.
    let mut corners = Vec::<Vec2>::new();
    for &point in source {
        let corner = Vec2::new((point - origin).dot(across), (point - origin).dot(along));
        if corners
            .last()
            .is_none_or(|last| last.dist(corner) > JOIN_TOLERANCE)
        {
            corners.push(corner);
        }
    }
    while corners.len() > 1
        && corners
            .first()
            .zip(corners.last())
            .is_some_and(|(first, last)| first.dist(*last) <= JOIN_TOLERANCE)
    {
        corners.pop();
    }
    let count = corners.len();
    let ring = Ring::new(corners);
    let around: Vec<(Vec2, Vec2)> = ring.edges().map(|(a, b)| (*a, *b)).collect();
    let mut sides: Vec<(usize, Vec2, Vec2)> = (0..count)
        .zip(&around)
        .map(|(index, &(a, b))| (index, a, b))
        .collect();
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
            let beside =
                c.y.min(d.y) <= a.y.max(b.y) + reach && a.y.min(b.y) <= c.y.max(d.y) + reach;
            if neighbours || !beside {
                continue;
            }
            measured += 1;
            if measured > MEETING_BUDGET {
                return Err(Refused::Tangled);
            }
            let distance = crate::profile::segment_distance(a, b, c, d);
            if distance <= JOIN_TOLERANCE {
                return Ok(true);
            }
            if distance > reach {
                continue;
            }
            // Either way round the chain from one to the other.
            let (first, second) = (index.min(other), index.max(other));
            let tip = thin(&around, first, second, 3.0 * reach, &mut measured)
                || thin(&around, second, first + count, 3.0 * reach, &mut measured);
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

/// Whether the closed chain of the sides `around` stays within `link` of itself all the way
/// from its side `from` on to its side `to`, the sides numbered on round the chain: the two are
/// then the sides of one thin tip, such as a trailing edge, or of a thin stretch of the profile,
/// and not two parts of it that touch. One of the two gives way to the side next to it, nearer
/// to the other, when the corner between those lies within `link` of the other, until the two
/// are neighbours. `measured` counts the distances measured, which stops the search above
/// [`MEETING_BUDGET`].
fn thin(
    around: &[(Vec2, Vec2)],
    mut from: usize,
    mut to: usize,
    link: f64,
    measured: &mut usize,
) -> bool {
    let side = |index: usize| around.get(index % around.len()).copied();
    // Whether the side `starts` begins within `link` of the side `facing`.
    let close = |starts: usize, facing: usize| {
        side(starts)
            .zip(side(facing))
            .is_some_and(|((corner, _), (c, d))| {
                crate::profile::segment_distance(corner, corner, c, d) <= link
            })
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

/// The angle between two directions, 0 to pi.
fn turn(before: Vec3, after: Vec3) -> f64 {
    det::atan2(before.cross(after).len(), before.dot(after))
}

/// A profile sampled into a ring.
struct Section {
    /// The ring's controls, one for each station.
    controls: Vec<Vec3>,
    /// The stations at sharp corners.
    sharp: Vec<bool>,
}

impl Section {
    /// `segments` stations on the closed chain `source`, which turns by `turns` (radians) at
    /// its points. A point where it turns by more than `corner_angle` is a station of its own
    /// and stays sharp; the first one starts the ring. Between two corners, or once round a
    /// chain without any, the stations lie at equal arc lengths.
    fn new(
        source: &[Vec3],
        turns: &[f64],
        corner_angle: f64,
        segments: usize,
    ) -> Result<Self, Refused> {
        let corners: Vec<bool> = turns.iter().map(|turn| *turn > corner_angle).collect();
        let smooth = !corners.contains(&true);
        let first = corners.iter().position(|corner| *corner).unwrap_or(0);
        // Once round from the first corner and back onto it.
        let walk = source.iter().zip(&corners).cycle().skip(first);
        let mut spans = Vec::<Vec<Vec3>>::new();
        let mut span = Vec::new();
        for (index, (&vertex, &corner)) in walk.take(source.len() + 1).enumerate() {
            span.push(vertex);
            if index > 0 && (corner || index == source.len()) {
                spans.push(std::mem::replace(&mut span, vec![vertex]));
            }
        }
        if spans.len() > segments {
            return Err(Refused::Corners(spans.len()));
        }
        let mut stations = Vec::new();
        let mut sharp = Vec::new();
        let mut controls = Vec::new();
        for (span, count) in spans.iter().zip(shares(&spans, segments)) {
            let mut own = divided(span, count);
            sharp.extend((0..own.len()).map(|index| index == 0 && !smooth));
            if smooth {
                controls = cyclic(&own);
            } else {
                // The span's controls end on the next corner, which the next span starts with.
                own.extend(span.last());
                controls.extend(fixed_ends(&own));
                own.pop();
            }
            stations.append(&mut own);
        }
        let crowded = |points: &[Vec3]| {
            let ring = Ring::new(points.to_vec());
            ring.edges()
                .map(|(a, b)| a.dist(*b))
                .any(|gap| gap.is_nan() || gap <= JOIN_TOLERANCE)
        };
        if stations.len() != segments || crowded(&stations) || crowded(&controls) {
            return Err(Refused::Crowded);
        }
        // Stations in one line have their controls in it too.
        if enclosed(&controls).is_none() {
            return Err(Refused::Collapsed);
        }
        Ok(Self { controls, sharp })
    }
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
            let wider = widest.is_none_or(|(_, old, old_length)| {
                width > old * (1.0 + 1e-9)
                    || (width >= old * (1.0 - 1e-9) && length > old_length * (1.0 + 1e-9))
            });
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

/// `count` points on a polyline at equal arc lengths, from its first point; its last point is
/// left to whatever follows.
fn divided(points: &[Vec3], count: usize) -> Vec<Vec3> {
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
                let along = if long > 0.0 {
                    ((target - walked) / long).min(1.0)
                } else {
                    0.0
                };
                out.extend(pair.first().map(|&from| from + chord(pair) * along));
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
    let mut right: Vec<Vec3> = stations
        .iter()
        .skip(1)
        .take(inner)
        .map(|&p| p * 6.0)
        .collect();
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
    let others = without
        .iter()
        .zip(&share)
        .map(|(&own, part)| own + control * part.x);
    std::iter::once(control).chain(others).collect()
}
