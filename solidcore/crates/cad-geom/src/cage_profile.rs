//! The control cage of a closed flat profile extruded along the normal of its plane, for a
//! subdivision surface that passes through the profile.
//!
//! The profile is one closed chain of sampled curves. [`extruded`] puts stations on it at equal
//! arc lengths between its sharp corners and solves the ring of controls whose curve passes
//! through every station. Rings of those controls, stacked along the normal, are the cage's
//! sides; a column of edges at a sharp corner stays sharp. With closed ends each end ring is
//! filled with a grid of quads behind a sharp rim, which a profile without a sharp corner that
//! turns inward can take.
//!
//! The curve of a ring is a uniform cubic B-spline: its point at a control is a sixth of the
//! two neighbours and two thirds of the control itself, and a sharp corner is its own point.
//! That is the limit of a Catmull-Clark cage along a sharp edge and across a regular grid whose
//! rows are copies of one another, so the finished surface is the prism over that curve and its
//! ends are flat.
//!
//! Plain maths on points, with no kernel.
use crate::det;
use crate::ring::Ring;
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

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
/// The largest coordinate of a source point.
const REACH: f64 = 100_000.0;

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
    /// The source has no points, too many, or one that is not finite or lies too far out.
    Source,
    /// The source curves do not join end to end into one closed chain.
    Open,
    /// The chain does not lie in one plane, or encloses no area.
    NotFlat,
    /// The profile has more sharp corners than segments: the number of corners.
    Corners(usize),
    /// Two neighbouring stations fall on one point.
    Crowded,
    /// With closed ends: a sharp corner of the profile turns inward.
    InwardCorner,
    /// With closed ends: no grid of quads fills an end without folding.
    Cap,
}

/// The cage of the closed chain `paths` extruded along the normal of its plane. Each path is a
/// sampled curve and whether the chain runs along it forward; one path ends where the next
/// starts, and the last where the first starts. The normal is the one the chain runs
/// anticlockwise about, or the one of the two that points along `toward` when that is given
/// (a sketch plane's own normal).
pub fn extruded(
    paths: &[(&[Vec3], bool)],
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
    let (source, normal) = flat(joined(paths)?, toward)?;
    let segments = segments + usize::from(caps && segments % 2 == 1);
    let section = Section::new(&source, corner_angle.to_radians(), segments)?;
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

/// The paths joined into one closed chain of distinct points; the last point is not repeated.
fn joined(paths: &[(&[Vec3], bool)]) -> Result<Vec<Vec3>, Refused> {
    let count = paths.iter().map(|(points, _)| points.len());
    if count.clone().any(|count| count < 2)
        || !(3..=MAX_SOURCE_POINTS).contains(&count.fold(0usize, usize::saturating_add))
    {
        return Err(Refused::Source);
    }
    let mut out = Vec::<Vec3>::new();
    for &(points, forward) in paths {
        let oriented: Box<dyn Iterator<Item = &Vec3>> = if forward {
            Box::new(points.iter())
        } else {
            Box::new(points.iter().rev())
        };
        for (index, &point) in oriented.enumerate() {
            if !point.is_finite() || point.len() > REACH {
                return Err(Refused::Source);
            }
            match out.last() {
                Some(last) if index == 0 && last.dist(point) > JOIN_TOLERANCE => {
                    return Err(Refused::Open);
                }
                // A path starts on the point the one before ended on, and a curve may repeat
                // a sample.
                Some(last) if index == 0 || last.dist(point) <= 1e-10 => {}
                _ => out.push(point),
            }
        }
    }
    match (out.first(), out.last()) {
        (Some(first), Some(last)) if first.dist(*last) <= JOIN_TOLERANCE => {}
        _ => return Err(Refused::Open),
    }
    out.pop();
    if out.len() < 3 {
        return Err(Refused::Open);
    }
    Ok(out)
}

/// The chain running anticlockwise about the unit normal of its plane, and that normal: the one
/// along `toward`, when given.
fn flat(mut chain: Vec<Vec3>, toward: Option<Vec3>) -> Result<(Vec<Vec3>, Vec3), Refused> {
    let ring = Ring::new(chain.clone());
    let area = ring.area_vector();
    let length = ring.edges().map(|(a, b)| a.dist(*b)).sum::<f64>();
    let origin = chain.first().copied().ok_or(Refused::Source)?;
    // A chain that only goes out and back encloses an area far below the square of its length.
    let mut normal = area
        .normalized()
        .filter(|_| area.len() > 1e-9 * length * length)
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
    }
    Ok((chain, normal))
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
    /// `segments` stations on the closed chain `source`. A corner that turns by more than
    /// `corner_angle` (radians) is a station of its own and stays sharp; the first one starts
    /// the ring. Between two corners, or once round a chain without any, the stations lie at
    /// equal arc lengths.
    fn new(source: &[Vec3], corner_angle: f64, segments: usize) -> Result<Self, Refused> {
        let ring = Ring::new(source.to_vec());
        let corners: Vec<bool> = ring
            .corners()
            .map(|(before, at, after)| turn(*at - *before, *after - *at) > corner_angle)
            .collect();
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
