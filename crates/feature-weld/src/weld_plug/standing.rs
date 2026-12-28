//! The room a plate leaves round a point: a block round the point, less the plate ([`open_room`]).

use std::f64::consts::FRAC_PI_2;

use solidcraft_kernel::{Body, BoolOp, PointClass, affine, boolean, datum};

use super::{Result, block, face_loops, reach_of, v3};
use crate::weld_joints::DEFAULT_REACH_MM;

/// The room `plate` leaves round the point `inside`, from the level of the point `foot` along `up` to `height`
/// over it, with the plate's metal all round. None where it is open at a side, or `inside` lies in the metal.
/// Looked for `near` round the point and as far past that as two parts of a joint may be apart, then as
/// far as the plate reaches.
///
/// # Errors
/// The errors of the kernel calls.
pub(crate) fn open_room(plate: &Body, up: [f64; 3], foot: [f64; 3], height: f64, inside: [f64; 3], near: f64) -> Result<Option<Body>> {
    let Some(ways) = shut_ways(plate, up, inside)? else { return Ok(None) };
    let centre = affine::parallelogram_point(inside, up, [0.0; 3], affine::distance_along(inside, up, foot), 0.0);
    let far = reach_of(plate)?;
    let near = near + DEFAULT_REACH_MM;
    for half in [near, far].into_iter().filter(|half| *half <= far) {
        let Some(open) = boolean(&block(centre, up, half, height)?, plate, BoolOp::Cut)? else { return Ok(None) };
        for room in open.lumps()? {
            if room.classify_point(v3(inside))? == PointClass::Inside {
                if !reaches_side(&room, &ways, centre, half)? {
                    return Ok(Some(room));
                }
                break;
            }
        }
    }
    Ok(None)
}

/// A point of face `face` of `b`, off its boundary. The kernel looks for one along lines spread over the whole face that
/// one was cut from, and gives none for any face of a body where one of them is small in that: then a little in from
/// one of its edges.
pub(crate) fn inner_point(b: &Body, face: usize) -> Option<[f64; 3]> {
    if let Ok(p) = b.point_inside_face(face) {
        return Some(p.into());
    }
    let edges = face_loops(b, face).concat();
    let reach = reach_of(b).ok()?;
    for &e in &edges {
        for at in [0.5, 0.25, 0.75] {
            let along = |t: f64| -> Option<[f64; 3]> { Some(datum::point_along_edge(b, e, t).ok()?.0.into()) };
            let (Some(on), Some(next)) = (along(at), along(at + 1.0 / 64.0)) else { continue };
            let Some(way) = affine::directed_unit(affine::parallelogram_point(next, on, [0.0; 3], -1.0, 0.0)) else { continue };
            let Some(out) = b.face_normal_at(face, v3(on)).ok().flatten() else { continue };
            let Ok(quarter) = affine::rotation([0.0; 3], out.into(), FRAC_PI_2) else { continue };
            let across = affine::apply_point(&quarter, way);
            for step in [0.125, 0.015_625, 0.001_953_125, 0.000_244_140_625, 0.000_030_517_578_125].map(|part: f64| part * reach) {
                for side in [step, -step] {
                    let p = affine::parallelogram_point(on, across, [0.0; 3], side, 0.0);
                    let Some(near) = b.closest_to_point(&[face], &[], p).ok().flatten() else { continue };
                    let rim = b.closest_to_point(&[], &edges, near.to).ok().flatten().map_or(0.0, |rim| rim.distance);
                    if near.distance < 0.25 * step && rim > 0.25 * step {
                        return Some(near.to);
                    }
                }
            }
        }
    }
    None
}

/// The four ways out from `inside` square to `up`, a quarter turn apart, where the plate's metal is met along
/// each. None where it is not: open there, told without cutting anything.
fn shut_ways(plate: &Body, up: [f64; 3], inside: [f64; 3]) -> Result<Option<Vec<[f64; 3]>>> {
    let ways = ways_out(up)?;
    for &way in &ways {
        if plate.face_hits_by_ray(inside, way)?.is_empty() {
            return Ok(None);
        }
    }
    Ok(Some(ways))
}

/// The four ways square to `up`, a quarter turn apart, that the sides of a [`block`] look.
fn ways_out(up: [f64; 3]) -> Result<Vec<[f64; 3]>> {
    let [_, first] = affine::orthonormal_axes(up, [1.0, 0.0, 0.0])?;
    let mut ways = Vec::new();
    for quarter in 0..4 {
        ways.push(affine::apply_point(&affine::rotation([0.0; 3], up, f64::from(quarter) * FRAC_PI_2)?, first));
    }
    Ok(ways)
}

/// Whether `room` has a flat face `half` out from `centre` along one of `ways`: a side of the block it was cut from.
fn reaches_side(room: &Body, ways: &[[f64; 3]], centre: [f64; 3], half: f64) -> Result<bool> {
    for &way in ways {
        for f in 0..room.face_count() {
            if room.face_square_level(f, v3(way), v3(centre))?.is_some_and(|l| (l.level - half).abs() <= l.tolerance) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
