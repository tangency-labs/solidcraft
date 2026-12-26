//! Rotation-minimizing quad sweeps and closed-loop frame correction.

use super::{bad, length};
use crate::form_cage::{CageGeometry, MAX_FACES, MAX_POINTS};
use solidcore_kernel::eval::vec::VecExt;
use solidcore_kernel::math::det;
use solidcore_kernel::{Result, Vec3};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Maximum gap between source path endpoints that are meant to join.
pub const JOIN_TOLERANCE: f64 = 1e-7;

/// How an end of an open swept path is finished. Every closed end is one grid of
/// `2 density` by `2 density` quads whose rim is the end ring, so its middle point
/// has four edges at every density.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// No cap: the end ring is a boundary, for a junction to attach to or an open tube.
    Open,
    /// The grid flat in the end's plane, a rim the surface rounds off.
    Soft,
    /// The flat grid behind a sharp rim: the surface ends in a flat face.
    Flat,
    /// The grid bent onto a half sphere of the pipe's radius.
    Round,
    /// The grid drawn into a cone one radius long, to a tip.
    Point,
}

/// A swept cage and its directed, ordered terminal rings.
pub struct Sweep {
    /// Quad cage before attaching other branches.
    pub cage: CageGeometry,
    /// Initial and final rings in section order.
    pub ends: [Vec<usize>; 2],
    /// Path tangents at the two ends, both in the sweep direction.
    pub tangents: [Vec3; 2],
    /// Cage edges that stay sharp: the rims of flat ends.
    pub sharp_edges: Vec<[usize; 2]>,
    /// Cage points to crease: the tips of pointed ends. How sharp is the caller's choice.
    pub sharp_points: Vec<usize>,
}

/// The least cosine of the angle between an end's own direction and the sampled path's piece
/// there for the end to turn to it: 60 degrees. The tube leaves an end turned off its piece that
/// cosine of its diameter wide, half at the limit and nothing at 90 degrees, so past it the end
/// stays square to its piece. A quarter arc sampled as one piece has its ends at 45.
const END_TURN_COSINE: f64 = 0.5;

/// How far below [`END_TURN_COSINE`] the cosine may read for an end still to turn. An end
/// exactly at the limit turns: there the tube is left half its diameter wide, which is what the
/// limit allows, and it is a case one draws, an arc of 120 degrees sampled as one piece, whose
/// ends are both 60 degrees off it. The cosine of two unit directions is rounded by a few 1e-16
/// from coordinates near the origin and by about 1e-12 for a piece of a few mm 12 m from it, so
/// without slack the rounding of the plane a path lies in decided whether such an end turns.
/// 1e-9 is far above that rounding and is 7e-8 of a degree.
const END_TURN_SLACK: f64 = 1e-9;

/// Sweep a sampled path. A closed path has no ends, and neither `ends` nor
/// `directions` is read. An open path finishes each end as `ends` says; an open
/// one is left for a junction to attach to it. An end with one of `directions`,
/// the direction there of the curve the samples were taken from, either way
/// round and of any length, sits square to it ([`square_ends`]).
pub fn tube(
    input: &[Vec3],
    radius: f64,
    density: usize,
    closed: bool,
    ends: [End; 2],
    directions: [Option<Vec3>; 2],
) -> Result<Sweep> {
    if !(1..=12).contains(&density)
        || !(0.05..=5_000.0).contains(&radius)
        || !(2..=4096).contains(&input.len())
        || input
            .iter()
            .any(|&point| !point.is_finite() || point.len() > 100_000.0)
    {
        return Err(bad(
            "pipe sweep needs a finite bounded path, radius and section density 1..12",
        ));
    }
    let points = if closed {
        let (last, points) = input.split_last().ok_or_else(|| bad("empty pipe path"))?;
        if points
            .first()
            .is_none_or(|&first| first.dist(*last) > JOIN_TOLERANCE)
        {
            return Err(bad("a closed pipe path must return to its first point"));
        }
        if points.len() < 3 {
            return Err(bad(
                "a closed pipe needs at least three distinct path samples",
            ));
        }
        points
    } else {
        input
    };
    let sides = 8 * density;
    let caps_count = if closed {
        0
    } else {
        ends.into_iter().filter(|end| *end != End::Open).count()
    };
    let side_layers = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    if sides * points.len() + caps_count * (2 * density - 1).pow(2) > MAX_POINTS
        || sides * side_layers + caps_count * (2 * density).pow(2) > MAX_FACES
    {
        return Err(bad("pipe sweep exceeds its control-cage budget"));
    }
    let mut frames = frames(points, closed)?;
    if !closed {
        square_ends(points, radius, &mut frames, directions)?;
    }
    let mut cage = CageGeometry {
        points: Vec::new(),
        faces: Vec::new(),
    };
    for (&center, &(u, v, _)) in points.iter().zip(&frames) {
        for j in 0..sides {
            let angle = TAU * j as f64 / sides as f64;
            cage.points
                .push(center + (u * det::cos(angle) + v * det::sin(angle)) * radius);
        }
    }
    for i in 0..side_layers {
        let next = if i + 1 == points.len() { 0 } else { i + 1 };
        for j in 0..sides {
            let k = if j + 1 == sides { 0 } else { j + 1 };
            cage.faces.push(vec![
                i * sides + j,
                i * sides + k,
                next * sides + k,
                next * sides + j,
            ]);
        }
    }
    let rings: [Vec<_>; 2] =
        [0, points.len() - 1].map(|i| (0..sides).map(|j| i * sides + j).collect());
    let (&first, &first_frame) = points
        .first()
        .zip(frames.first())
        .ok_or_else(|| bad("empty pipe path"))?;
    let (&last, &last_frame) = points
        .last()
        .zip(frames.last())
        .ok_or_else(|| bad("empty pipe path"))?;
    let tangents = [first_frame.2, last_frame.2];
    let mut sharp_edges = Vec::new();
    let mut sharp_points = Vec::new();
    if !closed {
        for ((center, frame, reverse), (end, ring)) in
            [(first, first_frame, true), (last, last_frame, false)]
                .into_iter()
                .zip(ends.into_iter().zip(&rings))
        {
            if end == End::Open {
                continue;
            }
            let middle = add_cap(
                &mut cage, center, frame, radius, density, ring, reverse, end,
            )?;
            match end {
                End::Flat => sharp_edges.extend(
                    ring.iter()
                        .zip(ring.iter().cycle().skip(1))
                        .map(|(&a, &b)| [a, b]),
                ),
                End::Point => sharp_points.push(middle),
                End::Open | End::Soft | End::Round => {}
            }
        }
    }
    Ok(Sweep {
        cage,
        ends: rings,
        tangents,
        sharp_edges,
        sharp_points,
    })
}

/// Close `ring` with a grid of `2 density` by `2 density` quads shaped as `end`
/// says, and return the grid's middle point. The grid's points lie on squares
/// about its middle; a point on the square a fraction `d` of the way out lies
/// at the angle of the ring point it lines up with, `radius d` from the axis for
/// a flat or pointed end, and for a pointed one `radius (1 - d)` beyond the end
/// along the path, so the middle is the tip one radius out. A round end puts it
/// on the half sphere `d` of a quarter turn from its pole. `reverse` turns the
/// faces to the start of the path, which the grid faces away from.
fn add_cap(
    cage: &mut CageGeometry,
    center: Vec3,
    (u, v, tangent): (Vec3, Vec3, Vec3),
    radius: f64,
    density: usize,
    ring: &[usize],
    reverse: bool,
    end: End,
) -> Result<usize> {
    let outward = if reverse { -tangent } else { tangent };
    let n = 2 * density;
    let mut middle = None;
    let mut grid = Vec::with_capacity((n + 1).pow(2));
    for j in 0..=n {
        for i in 0..=n {
            let (x, y) = (
                i as f64 / density as f64 - 1.0,
                j as f64 / density as f64 - 1.0,
            );
            let distance = x.abs().max(y.abs());
            let (x, y) = if distance > 0.0 {
                (x / distance, y / distance)
            } else {
                (0.0, 0.0)
            };
            let angle = if x.abs() >= y.abs() {
                if x >= 0.0 {
                    PI / 4.0 * y
                } else {
                    PI - PI / 4.0 * y
                }
            } else if y >= 0.0 {
                PI / 2.0 - PI / 4.0 * x
            } else {
                -PI / 2.0 + PI / 4.0 * x
            };
            let id = if i == 0 || i == n || j == 0 || j == n {
                let index = (angle.rem_euclid(TAU) / TAU * ring.len() as f64).round() as usize;
                index
                    .checked_rem(ring.len())
                    .and_then(|i| ring.get(i))
                    .copied()
                    .ok_or_else(|| bad("pipe cap lost a perimeter vertex"))?
            } else {
                let id = cage.points.len();
                let across = u * det::cos(angle) + v * det::sin(angle);
                cage.points.push(match end {
                    End::Point => {
                        center
                            + across * (radius * distance)
                            + outward * (radius * (1.0 - distance))
                    }
                    End::Round => {
                        let polar = FRAC_PI_2 * distance;
                        center
                            + across * (radius * det::sin(polar))
                            + outward * (radius * det::cos(polar))
                    }
                    End::Open | End::Soft | End::Flat => center + across * (radius * distance),
                });
                if i == density && j == density {
                    middle = Some(id);
                }
                id
            };
            grid.push(id);
        }
    }
    let at = |index| {
        grid.get(index)
            .copied()
            .ok_or_else(|| bad("pipe cap lost a grid vertex"))
    };
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            let mut face = vec![at(a)?, at(a + 1)?, at(a + n + 2)?, at(a + n + 1)?];
            if reverse {
                face.reverse();
            }
            cage.faces.push(face);
        }
    }
    middle.ok_or_else(|| bad("pipe cap lost its middle point"))
}

/// [`cad_geom::frame::transport`]: `u` carried from tangent `a` to tangent `b`.
pub(crate) fn transport(u: Vec3, a: Vec3, b: Vec3) -> Result<Vec3> {
    cad_geom::frame::transport(u.to_array(), a.to_array(), b.to_array())
        .map(Vec3::from_array)
        .map_err(|refused| {
            bad(match refused {
                cad_geom::frame::TransportRefused::Reverses => "pipe path reverses direction",
                cad_geom::frame::TransportRefused::LostPerpendicular => {
                    "pipe frame lost a perpendicular direction"
                }
            })
        })
}

type Frame = (Vec3, Vec3, Vec3);

/// Turn the ends of an open path square to their `directions` ([`squared`]). An end keeps its
/// frame, square to the path's piece there, where turned it would not stay [`apart`] from the
/// ring beside it: on a bend tighter than the tube's radius the two would cross. The ends of a
/// path of one piece are beside each other, so they turn together or not at all.
fn square_ends(
    points: &[Vec3],
    radius: f64,
    frames: &mut [Frame],
    directions: [Option<Vec3>; 2],
) -> Result<()> {
    let turned = |frame: Frame, along: Option<Vec3>| match along {
        Some(along) => squared(frame, along),
        None => Ok(frame),
    };
    let [start, end] = directions;
    if let ([a, b], [first, last]) = (points, &mut *frames) {
        let ends = [turned(*first, start)?, turned(*last, end)?];
        if apart([*a, *b], ends, radius) {
            [*first, *last] = ends;
        }
        return Ok(());
    }
    if let ([a, b, ..], [first, next, ..]) = (points, &mut *frames) {
        let turned = turned(*first, start)?;
        if apart([*a, *b], [turned, *next], radius) {
            *first = turned;
        }
    }
    if let ([.., a, b], [.., next, last]) = (points, frames) {
        let turned = turned(*last, end)?;
        if apart([*a, *b], [*next, turned], radius) {
            *last = turned;
        }
    }
    Ok(())
}

/// Whether the rings of `radius` about two path points in a row, square to their frames'
/// tangents s and t, each lie on their own side of the other's plane: a ring square to s
/// reaches `radius` |s × t| along t, and the one square to t as far along s.
fn apart([a, b]: [Vec3; 2], [(_, _, s), (_, _, t)]: [Frame; 2], radius: f64) -> bool {
    let between = b - a;
    radius * s.cross(t).len() < between.dot(s).min(between.dot(t))
}

/// An end's `frame`, square to the path's piece there, carried the shortest way to sit square to
/// `along`, the curve's own direction there, either way round and of any length. The frame as it
/// is where `along` has no length or its line lies more than [`END_TURN_COSINE`] off the piece;
/// at that limit, within [`END_TURN_SLACK`], the end turns.
fn squared(frame: Frame, along: Vec3) -> Result<Frame> {
    let (up, _, piece) = frame;
    let Some(along) = <Vec3 as VecExt>::normalized(along) else {
        return Ok(frame);
    };
    let tangent = if along.dot(piece) < 0.0 {
        along * -1.0
    } else {
        along
    };
    if tangent.dot(piece) < END_TURN_COSINE - END_TURN_SLACK {
        return Ok(frame);
    }
    let up = transport(up, piece, tangent)?;
    Ok((up, tangent.cross(up), tangent))
}

fn frames(points: &[Vec3], closed: bool) -> Result<Vec<Frame>> {
    let segments = points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1));
    let directions = segments
        .take(if closed {
            points.len()
        } else {
            points.len() - 1
        })
        .map(|(a, b)| {
            (b - a)
                .normalized()
                .ok_or_else(|| bad("pipe path has repeated samples"))
        })
        .collect::<Result<Vec<_>>>()?;
    let first = *directions.first().ok_or_else(|| bad("empty pipe path"))?;
    let last = *directions.last().ok_or_else(|| bad("empty pipe path"))?;
    let mut tangents = Vec::with_capacity(points.len());
    let bisect = |a, b| {
        <Vec3 as VecExt>::normalized(a + b)
            .ok_or_else(|| bad("pipe path reverses direction at a sample"))
    };
    tangents.push(if closed { bisect(last, first)? } else { first });
    for (&a, &b) in directions.iter().zip(directions.iter().skip(1)) {
        tangents.push(bisect(a, b)?);
    }
    if !closed {
        tangents.push(last);
    }
    let start = *tangents.first().ok_or_else(|| bad("empty pipe path"))?;
    let axis = if start.x.abs() < 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let mut up = start
        .cross(axis)
        .normalized()
        .unwrap_or(Vec3::Z)
        .normalized()
        .ok_or_else(|| bad("pipe frame has no first perpendicular"))?;
    let mut out = Vec::with_capacity(points.len());
    let mut previous = start;
    for (i, tangent) in tangents.into_iter().enumerate() {
        if i > 0 {
            up = transport(up, previous, tangent)?;
        }
        out.push((up, tangent.cross(up), tangent));
        previous = tangent;
    }
    if closed {
        let arrived = transport(up, previous, start)?;
        let first_up = out.first().ok_or_else(|| bad("empty pipe frame"))?.0;
        let correction = det::atan2(start.dot(arrived.cross(first_up)), arrived.dot(first_up));
        let (first, last) = points
            .first()
            .zip(points.last())
            .ok_or_else(|| bad("empty pipe path"))?;
        let total = length(points)? + first.dist(*last);
        let mut walked = 0.0;
        let distances = std::iter::once(0.0).chain(
            points
                .iter()
                .zip(points.iter().skip(1))
                .map(|(&a, &b)| a.dist(b)),
        );
        for (frame, distance) in out.iter_mut().zip(distances) {
            walked += distance;
            let angle = correction * walked / total;
            let (u, v, tangent) = *frame;
            let up = u * det::cos(angle) + v * det::sin(angle);
            *frame = (up, tangent.cross(up), tangent);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod transport_pin {
    use super::*;

    /// The transport before it moved to `cad-geom`, kept verbatim as the oracle.
    fn oracle(u: Vec3, a: Vec3, b: Vec3) -> Result<Vec3> {
        let dot = a.dot(b).clamp(-1.0, 1.0);
        if dot < -1.0 + 1e-10 {
            return Err(bad("pipe path reverses direction"));
        }
        let axis = a.cross(b);
        let rotated = u + axis.cross(u) + axis.cross(axis.cross(u)) / (1.0 + dot);
        (rotated - b * rotated.dot(b))
            .normalized()
            .ok_or_else(|| bad("pipe frame lost a perpendicular direction"))
    }

    #[test]
    fn transport_matches_the_kernel_code_it_came_from_bit_for_bit() {
        let mut seed = 0x1234_5678_9abc_def1_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let unit = |v: Vec3| v.normalized().unwrap_or(Vec3::Z);
        let bits = |r: Result<Vec3>| {
            r.map(|v| v.to_array().map(f64::to_bits))
                .map_err(|e| e.to_string())
        };
        for case in 0..20_000 {
            let a = unit(Vec3::new(next(), next(), next()));
            let mut b =
                unit(a + Vec3::new(next(), next(), next()) * [1e-9, 1e-3, 0.3, 2.0][case % 4]);
            if case % 97 == 0 {
                b = -a;
            }
            let mut u = a.cross(Vec3::new(next(), next(), next()));
            if case % 89 == 0 {
                u = b;
            }
            let dot = a.dot(b).clamp(-1.0, 1.0);
            if dot >= 0.0 || dot < -1.0 + 1e-10 {
                assert_eq!(
                    bits(transport(u, a, b)),
                    bits(oracle(u, a, b)),
                    "{u:?} {a:?} {b:?}"
                );
            } else if case % 89 != 0 {
                // Past a quarter turn the kernel writes 1 + a · b as |a × b|² / (1 - a · b),
                // so the two agree only to the oracle's own rounding: its 1 + a · b is off by
                // up to ~2 ulp of 1, a relative 2 EPS / (1 + a · b), on a term of size up to
                // (1 - a · b) |u| <= 2 |u| in a turned u of length |u| across b.
                let carried = transport(u, a, b).unwrap();
                let old = oracle(u, a, b).unwrap();
                let bound = 16.0 * f64::EPSILON / (1.0 + dot) + 1e-14;
                assert!(
                    (carried - old).length() <= bound,
                    "{u:?} {a:?} {b:?}: {carried:?} vs {old:?}"
                );
            } else {
                // A carried direction along the next tangent (u = b, not across a): the two
                // still agree on whether a perpendicular is left.
                assert_eq!(
                    transport(u, a, b).is_ok(),
                    oracle(u, a, b).is_ok(),
                    "{u:?} {a:?} {b:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod end_shapes {
    use super::*;
    use std::collections::BTreeMap;

    const R: f64 = 5.0;

    /// Four stations 10 mm apart along +X, radius 5. The first frame's `u` is X × Y = +Z
    /// and its `v` the tangent × `u` = -Y (`frames`), and a straight path carries them
    /// unchanged: ring point `j` of station `s` lies at (10 s, -5 sin a, 5 cos a), a = j 45°
    /// at density 1. The rings are points 0..32, the first end's 0..8, the last end's 24..32.
    fn straight(ends: [End; 2], density: usize) -> Sweep {
        let path: Vec<_> = (0..4)
            .map(|i| Vec3::new(10.0 * f64::from(i), 0.0, 0.0))
            .collect();
        tube(&path, R, density, false, ends, [None; 2]).unwrap()
    }

    fn near(a: Vec3, b: [f64; 3]) -> bool {
        a.distance(Vec3::new(b[0], b[1], b[2])) < 1e-12
    }

    /// Each edge of the cage with the faces that run along it either way: a closed, consistently
    /// oriented cage runs every edge once each way.
    fn uses(cage: &CageGeometry) -> BTreeMap<(usize, usize), [usize; 2]> {
        let mut uses = BTreeMap::<_, [usize; 2]>::new();
        for face in &cage.faces {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
                uses.entry((a.min(b), a.max(b))).or_default()[usize::from(a > b)] += 1;
            }
        }
        uses
    }

    const SHAPES: [End; 5] = [End::Open, End::Soft, End::Flat, End::Round, End::Point];

    #[test]
    fn every_closed_end_adds_one_grid_of_quads_and_an_open_one_adds_nothing() {
        // Eight around: 4 rings of 8 points and 3 layers of 8 side faces. A closed end at density 1
        // is 2 by 2 quads whose rim is the 8 ring points: 1 point and 4 faces.
        for first in SHAPES {
            for last in SHAPES {
                let sweep = straight([first, last], 1);
                let cage = &sweep.cage;
                let closed = [first, last]
                    .iter()
                    .filter(|end| **end != End::Open)
                    .count();
                assert_eq!(cage.points.len(), 32 + closed, "{first:?} {last:?}");
                assert_eq!(cage.faces.len(), 24 + 4 * closed, "{first:?} {last:?}");
                assert!(cage.faces.iter().all(|face| face.len() == 4));
                // Every edge runs once each way, but an open end ring's edges, which one face runs.
                let uses = uses(cage);
                for (key, used) in &uses {
                    let open_rim = [(first, 0), (last, 24)].iter().any(|&(end, ring)| {
                        end == End::Open
                            && (ring..ring + 8).contains(&key.0)
                            && (ring..ring + 8).contains(&key.1)
                    });
                    let runs = used[0] + used[1];
                    assert_eq!(
                        runs,
                        if open_rim { 1 } else { 2 },
                        "{first:?} {last:?} {key:?}"
                    );
                    if !open_rim {
                        assert_eq!(*used, [1, 1], "{first:?} {last:?} {key:?}");
                    }
                }
                // 4 rings of 8 edges around, 3 layers of 8 along, and 4 spokes to each grid's middle.
                assert_eq!(uses.len(), 24 + 32 + 4 * closed, "{first:?} {last:?}");
                // The rim of a flat end and the tip of a pointed one are creased, and nothing else is.
                let count = |shape| [first, last].iter().filter(|end| **end == shape).count();
                assert_eq!(
                    sweep.sharp_edges.len(),
                    8 * count(End::Flat),
                    "{first:?} {last:?}"
                );
                assert_eq!(
                    sweep.sharp_points.len(),
                    count(End::Point),
                    "{first:?} {last:?}"
                );
            }
        }
    }

    #[test]
    fn a_soft_end_is_the_flat_grid_it_always_was() {
        let sweep = straight([End::Soft, End::Soft], 1);
        let cage = &sweep.cage;
        // Ring points at (10 s, -5 sin a, 5 cos a): j = 0 up, j = 2 toward -Y, j = 4 down.
        assert!(near(cage.points[0], [0.0, 0.0, 5.0]));
        assert!(near(cage.points[2], [0.0, -5.0, 0.0]));
        assert!(near(cage.points[28], [30.0, 0.0, -5.0]));
        // The middles of the two grids are the centres of the end rings.
        assert!(near(cage.points[32], [0.0, 0.0, 0.0]));
        assert!(near(cage.points[33], [30.0, 0.0, 0.0]));
        // The 3 by 3 grid's rim, by the angle of each of its points from `u`, is ring points
        // 5 6 7 / 4 - 0 / 3 2 1 row by row, its middle the new point. The last end's faces run
        // that way round, the first end's the other way.
        assert_eq!(
            cage.faces[24..28],
            [
                vec![4, 32, 6, 5],
                vec![32, 0, 7, 6],
                vec![3, 2, 32, 4],
                vec![2, 1, 0, 32]
            ]
        );
        assert_eq!(
            cage.faces[28..32],
            [
                vec![29, 30, 33, 28],
                vec![30, 31, 24, 33],
                vec![28, 33, 26, 27],
                vec![33, 24, 25, 26]
            ]
        );
        assert!(sweep.sharp_edges.is_empty() && sweep.sharp_points.is_empty());
    }

    #[test]
    fn a_flat_end_is_the_soft_grid_behind_its_sharp_rim() {
        for density in [1, 2, 3] {
            let soft = straight([End::Soft, End::Soft], density);
            let flat = straight([End::Flat, End::Soft], density);
            assert_eq!(flat.cage.points, soft.cage.points);
            assert_eq!(flat.cage.faces, soft.cage.faces);
            let sides = 8 * density;
            let rim: Vec<_> = (0..sides).map(|j| [j, (j + 1) % sides]).collect();
            assert_eq!(flat.sharp_edges, rim);
            assert!(flat.sharp_points.is_empty());
        }
    }

    #[test]
    fn a_point_ends_in_a_tip_one_radius_out_with_four_edges() {
        for density in [1, 2, 3] {
            let sweep = straight([End::Point, End::Point], density);
            let cage = &sweep.cage;
            let rings = 4 * 8 * density;
            let inside = (2 * density - 1).pow(2);
            // The middles of the grids, the first end's then the last's.
            let tips = [rings + inside / 2, rings + inside + inside / 2];
            assert_eq!(sweep.sharp_points, tips, "density {density}");
            // One radius beyond each end along the path: back from the first, on from the last.
            assert!(
                near(cage.points[tips[0]], [-R, 0.0, 0.0]),
                "{:?}",
                cage.points[tips[0]]
            );
            assert!(
                near(cage.points[tips[1]], [30.0 + R, 0.0, 0.0]),
                "{:?}",
                cage.points[tips[1]]
            );
            for tip in tips {
                let spokes = uses(cage)
                    .keys()
                    .filter(|(a, b)| *a == tip || *b == tip)
                    .count();
                assert_eq!(spokes, 4, "density {density}");
            }
        }
        // At density 2 the 8 points around the tip lie half way out: 2.5 from the axis, 2.5 past
        // the end. The one in line with ring point 0 is above the axis (`u` = +Z).
        let sweep = straight([End::Open, End::Point], 2);
        let around: Vec<_> = sweep.cage.points[64..73]
            .iter()
            .copied()
            .filter(|p| p.distance(Vec3::new(35.0, 0.0, 0.0)) > 1e-9)
            .collect();
        assert_eq!(around.len(), 8);
        for p in &around {
            assert!(
                (p.x - 32.5).abs() < 1e-12 && (det::hypot(p.y, p.z) - 2.5).abs() < 1e-12,
                "{p:?}"
            );
        }
        assert!(around.iter().any(|p| near(*p, [32.5, 0.0, 2.5])));
    }

    #[test]
    fn a_round_end_puts_its_grid_on_a_half_sphere() {
        for density in [1, 2] {
            let sweep = straight([End::Round, End::Round], density);
            let rings = 4 * 8 * density;
            let inside = (2 * density - 1).pow(2);
            // The poles one radius out, and nothing sharp.
            assert!(near(sweep.cage.points[rings + inside / 2], [-R, 0.0, 0.0]));
            assert!(near(
                sweep.cage.points[rings + inside + inside / 2],
                [30.0 + R, 0.0, 0.0]
            ));
            assert!(sweep.sharp_points.is_empty() && sweep.sharp_edges.is_empty());
            // Every grid point lies on the sphere of radius 5 about its end's centre.
            for (index, centre) in [(rings, 0.0), (rings + inside, 30.0)] {
                for p in &sweep.cage.points[index..index + inside] {
                    assert!(
                        (p.distance(Vec3::new(centre, 0.0, 0.0)) - R).abs() < 1e-12,
                        "{p:?}"
                    );
                }
            }
        }
        // At density 2 the 8 points around the pole lie half way out: an eighth turn from the
        // pole, 5 sin 45° = 3.5355 from the axis and as far past the end.
        let sweep = straight([End::Open, End::Round], 2);
        let h = R * std::f64::consts::FRAC_1_SQRT_2;
        assert!(sweep.cage.points[64..73]
            .iter()
            .any(|p| near(*p, [30.0 + h, 0.0, h])));
        assert_eq!(
            sweep.cage.points[64..73]
                .iter()
                .filter(|p| (p.x - 30.0 - h).abs() < 1e-12)
                .count(),
            8
        );
    }

    /// A quarter arc of radius 100 about (100, 0, 0), from the origin, where it runs along +Y, to
    /// (100, 100, 0), where it runs along +X, as three pieces of 30°: samples at 180°, 150°, 120°
    /// and 90° about the centre. The first piece runs 15° off +Y towards +X, (sin 15°, cos 15°, 0),
    /// and the last 15° short of +X.
    ///
    /// The first frame's `u` is the first piece × X = -Z (`frames`), and every turn of this path
    /// is about Z, so `u` stays -Z at every station and after an end is turned to its direction.
    /// `v` is the tangent × `u`: (-cos 15°, sin 15°, 0) at the start as sampled, Y × -Z = -X once
    /// the start is square to +Y, and X × -Z = +Y once the end is square to +X.
    fn quarter_arc() -> [Vec3; 4] {
        let h = 50.0 * 3.0_f64.sqrt();
        [[0.0, 0.0], [100.0 - h, 50.0], [50.0, h], [100.0, 100.0]]
            .map(|[x, y]| Vec3::new(x, y, 0.0))
    }

    const OWN: [Option<Vec3>; 2] = [Some(Vec3::Y), Some(Vec3::X)];

    #[test]
    fn an_end_with_a_direction_sits_square_to_it_and_one_without_to_its_piece() {
        let arc = quarter_arc();
        let plain = tube(&arc, R, 1, false, [End::Flat; 2], [None; 2]).unwrap();
        // As sampled: ring point 2 of the start lies along `v`, 5 (-cos 15°, sin 15°, 0), so the
        // end's plane is tilted by the 15° of its piece.
        assert!(near(
            plain.cage.points[2],
            [-4.829_629_131_445_341, 1.294_095_225_512_603_8, 0.0]
        ));
        // Neither its length matters nor whether it points along the path's travel or against it.
        for directions in [OWN, OWN.map(|d| d.map(|d| d * -2.0))] {
            let square = tube(&arc, R, 1, false, [End::Flat; 2], directions).unwrap();
            let points = &square.cage.points;
            // The start's ring and grid in the plane y = 0, the end's in x = 100, each 5 from
            // its end of the path (the grid's middle on it).
            for (ring, middle, centre, normal) in [
                (0..8, 32, [0.0, 0.0, 0.0], Vec3::Y),
                (24..32, 33, [100.0, 100.0, 0.0], Vec3::X),
            ] {
                let centre = Vec3::new(centre[0], centre[1], centre[2]);
                assert!(near(points[middle], centre.to_array()));
                for p in &points[ring] {
                    assert!((*p - centre).dot(normal).abs() < 1e-12, "{p:?}");
                    assert!((p.distance(centre) - R).abs() < 1e-12, "{p:?}");
                }
            }
            // Ring point 0 lies along `u` = -Z and ring point 2 along `v`: -X at the start, +Y
            // at the end.
            assert!(near(points[0], [0.0, 0.0, -5.0]));
            assert!(near(points[2], [-5.0, 0.0, 0.0]));
            assert!(near(points[24], [100.0, 100.0, -5.0]));
            assert!(near(points[26], [100.0, 105.0, 0.0]));
            // Nothing else moves: the rings between the ends, the faces and the sharp rims.
            assert_eq!(points[8..24], plain.cage.points[8..24]);
            assert_eq!(square.cage.faces, plain.cage.faces);
            assert_eq!(square.sharp_edges, plain.sharp_edges);
            assert_eq!(square.tangents, [Vec3::Y, Vec3::X]);
        }
        // One end with a direction: the other stays as sampled.
        let start = tube(&arc, R, 1, false, [End::Flat; 2], [OWN[0], None]).unwrap();
        assert!(near(start.cage.points[2], [-5.0, 0.0, 0.0]));
        assert_eq!(start.cage.points[8..32], plain.cage.points[8..32]);
        // A point's tip and a round end's pole lie one radius out along the direction: back
        // along -Y from the origin, on along +X from (100, 100, 0).
        for end in [End::Point, End::Round] {
            let shaped = tube(&arc, R, 1, false, [end; 2], OWN).unwrap();
            assert!(near(shaped.cage.points[32], [0.0, -5.0, 0.0]), "{end:?}");
            assert!(near(shaped.cage.points[33], [105.0, 100.0, 0.0]), "{end:?}");
        }
        // As sampled the tip lies back along the first piece: -5 (sin 15°, cos 15°, 0).
        let tilted = tube(&arc, R, 1, false, [End::Point; 2], [None; 2]).unwrap();
        assert!(near(
            tilted.cage.points[32],
            [-1.294_095_225_512_603_8, -4.829_629_131_445_341, 0.0]
        ));
    }

    #[test]
    fn an_end_direction_far_off_its_piece_or_without_length_leaves_the_end_on_its_piece() {
        let arc = quarter_arc();
        let shaped = |start: Option<Vec3>| {
            tube(&arc, R, 1, false, [End::Flat, End::Soft], [start, None])
                .unwrap()
                .cage
        };
        let plain = shaped(None);
        // The first piece runs 15° from +Y towards +X. A direction `off` degrees from +Y the
        // other way is 15° + `off` from the piece: 59° is taken, 61° is not.
        let turned =
            |off: f64| Vec3::new(-det::sin(off.to_radians()), det::cos(off.to_radians()), 0.0);
        // Taken: ring point 2 lies along `v` = t × -Z = (-cos 44°, -sin 44°, 0) for the
        // direction t = (-sin 44°, cos 44°, 0).
        let taken = shaped(Some(turned(44.0)));
        assert!(near(
            taken.points[2],
            [-3.596_699_001_693_256, -3.473_291_852_294_986, 0.0]
        ));
        // Not taken, the end built as without a direction: 61° off, the arc's direction at
        // its other end (+X, 75° off the first piece), no length, not a number.
        for start in [
            turned(46.0),
            Vec3::X,
            Vec3::ZERO,
            Vec3::new(f64::NAN, 1.0, 0.0),
        ] {
            let cage = shaped(Some(start));
            assert_eq!(cage.points, plain.points, "{start:?}");
            assert_eq!(cage.faces, plain.faces, "{start:?}");
        }
    }

    /// A straight path along +X and a start direction (c, √(1 - c²), 0), whose cosine to the
    /// path is c. An end at the limit of 60°, c = 0.5, turns, and so does one whose cosine
    /// reads a rounding short of it, 0.5 - 1e-12: its ring lies in the plane through the
    /// start square to the direction. 0.5 - 1e-8, ten times the slack and 6.6e-7° past the
    /// limit, does not, and the end is built as without a direction.
    #[test]
    fn an_end_direction_at_the_limit_of_60_degrees_turns_the_end_whatever_its_rounding() {
        let path: Vec<_> = (0..4)
            .map(|i| Vec3::new(10.0 * f64::from(i), 0.0, 0.0))
            .collect();
        let shaped = |start: Option<Vec3>| {
            tube(&path, R, 1, false, [End::Flat, End::Soft], [start, None])
                .unwrap()
                .cage
        };
        let plain = shaped(None);
        let towards = |c: f64| Vec3::new(c, (1.0 - c * c).sqrt(), 0.0);
        for c in [0.5, 0.5 - 1e-12] {
            let cage = shaped(Some(towards(c)));
            for p in &cage.points[..8] {
                assert!(p.dot(towards(c)).abs() < 1e-9, "{c}: {p:?}");
                assert!((p.len() - R).abs() < 1e-12, "{c}: {p:?}");
            }
            assert_ne!(cage.points[..8], plain.points[..8], "{c}");
        }
        assert_eq!(shaped(Some(towards(0.5 - 1e-8))).points, plain.points);
    }

    /// An arc about (4, 0, 0) from the origin, where it runs along Y, to (4, 4, 0), where it runs
    /// along X, as one piece: its ends' own planes y = 0 and x = 4 meet at its centre, 4 from
    /// both ends, so end rings of a larger radius square to the arc cross there.
    #[test]
    fn both_ends_of_a_piece_stay_on_it_where_turned_they_would_cross() {
        let path = [Vec3::ZERO, Vec3::new(4.0, 4.0, 0.0)];
        let points = |radius, directions| {
            let sweep = tube(&path, radius, 1, false, [End::Flat; 2], directions).unwrap();
            sweep.cage.points
        };
        let turned = points(3.9, OWN);
        assert!(turned[..8].iter().all(|p| p.y.abs() < 1e-12), "{turned:?}");
        assert!(turned[8..16].iter().all(|p| (p.x - 4.0).abs() < 1e-12));
        for radius in [4.1, 5.0] {
            assert_eq!(points(radius, OWN), points(radius, [None; 2]), "{radius}");
        }
        // The start alone turned: the end's plane, square to the piece, is x + y = 8 and meets
        // y = 0 at (8, 0, 0), 8 from the start and 4 √2 = 5.657 from (4, 4, 0).
        let start = [OWN[0], None];
        assert!(points(5.6, start)[..8].iter().all(|p| p.y.abs() < 1e-12));
        assert_eq!(points(5.7, start), points(5.7, [None; 2]));
    }

    /// A straight run along X to the origin, then a quarter arc about (0, 3, 0) to (3, 3, 0) as
    /// one piece, its end 45° off the arc's direction Y there. The ring at the origin sits
    /// halfway between the two pieces, 67.5° off Y, so its plane meets the end's own plane y = 3
    /// at 3 / cos 22.5° = 3.247 from the origin: a larger ring reaches past the flat end. The end
    /// ring reaches the plane at the origin only at a radius of 3 (1 + tan 22.5°) = 4.243.
    #[test]
    fn an_end_stays_on_its_piece_where_the_ring_beside_it_would_reach_past_it() {
        let mut path = [
            Vec3::new(-20.0, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::new(3.0, 3.0, 0.0),
        ];
        let points = |path: &[Vec3], radius, directions| {
            let sweep = tube(path, radius, 1, false, [End::Flat; 2], directions).unwrap();
            sweep.cage.points
        };
        let flat = |ring: &[Vec3]| ring.iter().all(|p| (p.y - 3.0).abs() < 1e-12);
        let end = [None, Some(Vec3::Y)];
        assert!(flat(&points(&path, 3.2, end)[16..24]));
        for radius in [3.3, 5.0] {
            let plain = points(&path, radius, [None; 2]);
            assert_eq!(points(&path, radius, end), plain, "{radius}");
        }
        // The same path run the other way.
        path.reverse();
        let start = [Some(Vec3::Y), None];
        assert!(flat(&points(&path, 3.2, start)[..8]));
        for radius in [3.3, 5.0] {
            let plain = points(&path, radius, [None; 2]);
            assert_eq!(points(&path, radius, start), plain, "{radius}");
        }
    }

    #[test]
    fn a_closed_path_has_no_ends_to_shape() {
        let square = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
        ]
        .map(|[x, y]| Vec3::new(x, y, 0.0));
        let plain = tube(&square, 1.0, 1, true, [End::Open; 2], [None; 2]).unwrap();
        for ends in [[End::Point, End::Flat], [End::Round, End::Soft]] {
            // A direction is not read either: a loop has no end to turn. These lie 18° off the
            // loop's direction at its first and last samples, the corners' mid-directions
            // (1, -1, 0) / √2 and (-1, -1, 0) / √2, so an open path's ends would take them.
            let turned = [
                Some(Vec3::new(1.0, -0.5, 0.0)),
                Some(Vec3::new(-0.5, -1.0, 0.0)),
            ];
            let shaped = tube(&square, 1.0, 1, true, ends, turned).unwrap();
            assert_eq!(shaped.cage.points, plain.cage.points);
            assert_eq!(shaped.cage.faces, plain.cage.faces);
            assert!(shaped.sharp_edges.is_empty() && shaped.sharp_points.is_empty());
        }
        assert_eq!(plain.cage.faces.len(), 4 * 8);
    }
}
