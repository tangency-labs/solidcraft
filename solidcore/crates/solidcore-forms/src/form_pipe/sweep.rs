//! Rotation-minimizing quad sweeps and closed-loop frame correction.

use super::bad;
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

/// Sweep a sampled path. A closed path has no ends, and `ends` is not read. An
/// open path finishes each end as `ends` says; an open one is left for a
/// junction to attach to it.
pub fn tube(
    input: &[Vec3],
    radius: f64,
    density: usize,
    closed: bool,
    ends: [End; 2],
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
    let frames = frames(points, closed)?;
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

/// [`cad_geom::frame::minimal_frames`]: the rotation-minimising frame `(up, side, tangent)` at
/// every point of the path.
fn frames(points: &[Vec3], closed: bool) -> Result<Vec<Frame>> {
    use cad_geom::frame::{FramesRefused, TransportRefused};
    let plain: Vec<[f64; 3]> = points.iter().map(|point| point.to_array()).collect();
    let frames = cad_geom::frame::minimal_frames(&plain, closed).map_err(|refused| {
        bad(match refused {
            FramesRefused::Empty => "empty pipe path",
            FramesRefused::Repeated => "pipe path has repeated samples",
            FramesRefused::Reverses => "pipe path reverses direction at a sample",
            FramesRefused::NoPerpendicular => "pipe frame has no first perpendicular",
            FramesRefused::Transport(TransportRefused::Reverses) => "pipe path reverses direction",
            FramesRefused::Transport(TransportRefused::LostPerpendicular) => {
                "pipe frame lost a perpendicular direction"
            }
            FramesRefused::Samples => "a path requires at least two bounded samples",
            FramesRefused::Length => "pipe chain has no finite length",
        })
    })?;
    Ok(frames
        .into_iter()
        .map(|[up, side, tangent]| {
            (
                Vec3::from_array(up),
                Vec3::from_array(side),
                Vec3::from_array(tangent),
            )
        })
        .collect())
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
mod frames_pin {
    use super::super::length;
    use super::*;

    /// The frames before they moved to `cad-geom`, kept verbatim as the oracle.
    fn oracle(points: &[Vec3], closed: bool) -> Result<Vec<Frame>> {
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

    #[test]
    fn frames_match_the_kernel_code_they_came_from_bit_for_bit() {
        let mut seed = 0x0f1e_2d3c_4b5a_6978_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let bits = |frames: Result<Vec<Frame>>| {
            frames
                .map(|frames| {
                    frames
                        .into_iter()
                        .flat_map(|(up, side, tangent)| [up, side, tangent])
                        .flat_map(|v| v.to_array().map(f64::to_bits))
                        .collect::<Vec<_>>()
                })
                .map_err(|e| e.to_string())
        };
        let (mut built, mut refused) = (0, 0);
        for case in 0..4000 {
            // A walk of 2 to 41 points whose steps keep some of the direction of the one
            // before: straight runs, gentle bends and sharp corners, at sizes from a
            // thousandth to a thousand, anywhere within reach.
            let count = 2 + case % 40;
            let size = [1e-3, 1.0, 37.5, 1e3][case % 4];
            let keep = [0.0, 0.5, 0.9, 0.999][(case / 4) % 4];
            let mut at = Vec3::new(next(), next(), next()) * 5e4;
            let mut step = Vec3::new(next(), next(), next());
            let mut points = vec![at];
            for _ in 1..count {
                step = step * keep + Vec3::new(next(), next(), next()) * (1.0 - keep);
                at += step * size;
                points.push(at);
            }
            // What a path may not be: a point twice, a turn straight back, a point that is
            // none, and a start along X, where the first perpendicular is taken from Y.
            match case % 53 {
                0 => points[count / 2] = points[count / 2 - 1],
                1 if count > 2 => points[count - 1] = points[count - 3],
                2 => points[count - 1].y = f64::NAN,
                3 => points[1] = points[0] + Vec3::X * size,
                _ => {}
            }
            let closed = case % 2 == 1;
            let ours = bits(frames(&points, closed));
            assert_eq!(
                ours,
                bits(oracle(&points, closed)),
                "{case} {closed} {points:?}"
            );
            match ours {
                Ok(_) => built += 1,
                Err(_) => refused += 1,
            }
        }
        // Both ways out are compared: most walks have frames, and the spoiled ones have none.
        assert!(built > 3000 && refused > 100, "{built} {refused}");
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
        tube(&path, R, density, false, ends).unwrap()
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
        let plain = tube(&square, 1.0, 1, true, [End::Open; 2]).unwrap();
        for ends in [[End::Point, End::Flat], [End::Round, End::Soft]] {
            let shaped = tube(&square, 1.0, 1, true, ends).unwrap();
            assert_eq!(shaped.cage.points, plain.cage.points);
            assert_eq!(shaped.cage.faces, plain.cage.faces);
            assert!(shaped.sharp_edges.is_empty() && shaped.sharp_points.is_empty());
        }
        assert_eq!(plain.cage.faces.len(), 4 * 8);
    }
}
