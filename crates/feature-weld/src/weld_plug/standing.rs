//! A part standing in a hole of another, a tab in its slot (F12), and the gap round it. Both are read
//! from the room the part stands in: a block round the part, less the plate ([`open_room`]). With the
//! plate's metal all round it that room is a hole; where it runs out to a side of the block it is open and
//! no hole. What the part leaves of the room is the weld, whatever the shape of the walls or of the part.

use std::f64::consts::FRAC_PI_2;

use solidcraft_kernel::{Body, BoolOp, PointClass, affine, boolean, datum, levels_along_direction, profiles};

use super::{
    Hole, PlugRefusal, Result, apart, block, curves, edge_faces, edge_middle, face_loops, hits_below, points_along, reach_of, square_face_at, v3,
    widest_hole,
};
use crate::weld_build::TOUCH;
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
pub(super) fn ways_out(up: [f64; 3]) -> Result<Vec<[f64; 3]>> {
    let [_, first] = affine::orthonormal_axes(up, [1.0, 0.0, 0.0])?;
    let mut ways = Vec::new();
    for quarter in 0..4 {
        ways.push(affine::apply_point(&affine::rotation([0.0; 3], up, f64::from(quarter) * FRAC_PI_2)?, first));
    }
    Ok(ways)
}

/// Whether the point `p` lies in the opening of `plate` with walls `faces`: one of them is met first along each of the four
/// ways square to `up`.
pub(crate) fn walled_by(plate: &Body, faces: &[usize], up: [f64; 3], p: [f64; 3]) -> bool {
    let met = |way: [f64; 3]| plate.face_hits_by_ray(p, way).is_ok_and(|hits| hits.first().is_some_and(|hit| faces.contains(&hit.face)));
    ways_out(up).is_ok_and(|ways| ways.into_iter().all(met))
}

/// The room `plate` alone leaves in the opening its face `wall` is a wall of, whatever stands there: what is not near
/// it is in no hole with that wall. None where that opening is not closed all round between two flat sides.
pub(crate) fn opening(plate: &Body, wall: usize) -> Option<Body> {
    let tol = profiles::zone_tolerance().ok()?;
    let on = inner_point(plate, wall)?;
    let out = plate.face_normal_at(wall, v3(on)).ok()??;
    let p = affine::parallelogram_point(on, out.into(), [0.0; 3], 10.0 * tol, 0.0);
    let flats = flats_of(plate);
    for flat in &flats {
        let up = flat.out.map(|v| -v);
        let over = affine::distance_along(flat.on, up, p);
        if over <= tol {
            continue;
        }
        for (level, _) in levels_over(plate, &flats, flat.face, flat.on, up, tol) {
            if over < level - tol
                && let Some(room) = room_at(plate, up, flat.on, level, p)
            {
                return Some(room);
            }
        }
    }
    None
}

/// [`open_room`] round `p`, looked for as far as the plate is off along the four ways out.
fn room_at(plate: &Body, up: [f64; 3], foot: [f64; 3], level: f64, p: [f64; 3]) -> Option<Body> {
    let mut near = 0.0_f64;
    for way in shut_ways(plate, up, p).ok()?? {
        near = near.max(plate.face_hits_by_ray(p, way).ok()?.first()?.distance);
    }
    open_room(plate, up, foot, level, p, near).ok()?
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

/// What `part`, standing in a hole that opens at the level of `foot` and ends `level` over it along `up`, leaves empty
/// inside it: the bore of a pipe, from the hole's bottom to the pipe's end and on up through the hole. None in a ring
/// that lies whole in the hole, lower than its top (a washer on the base): what fills the hole fills that.
pub(super) fn hollows(part: &Body, up: [f64; 3], foot: [f64; 3], level: f64, tol: f64) -> Result<Vec<Body>> {
    let mut found = Vec::new();
    // (none in a part whose own flat faces have no opening in them, told with nothing cut)
    if !(0..part.face_count()).any(|f| part.planar_face(f).is_some() && face_loops(part, f).len() > 1) {
        return Ok(found);
    }
    let [low, high] = levels_along_direction(part, v3(foot), v3(up))?;
    if high <= tol || (low >= -tol && high < level - tol) {
        return Ok(found);
    }
    let high = high.min(level);
    let half = reach_of(part)?;
    let centre = under_middle(part, up, foot)?;
    let Some(open) = boolean(&block(centre, up, half, high)?, part, BoolOp::Cut)? else { return Ok(found) };
    let ways = ways_out(up)?;
    for room in open.lumps()? {
        if reaches_side(&room, &ways, centre, half)? {
            continue;
        }
        if high < level - tol
            && let Some(end) = square_face_at(&room, up, foot, high)?
            && let Some(outline) = face_loops(&room, end).into_iter().next()
        {
            found.push(profiles::extrude_curves(&curves(&room, &outline)?, up, level, true)?);
        }
        found.push(room);
    }
    Ok(found)
}

/// The point straight under the middle of `b`, or over it, at the level of `foot` along `up`.
fn under_middle(b: &Body, up: [f64; 3], foot: [f64; 3]) -> Result<[f64; 3]> {
    let bounds = b.exact_bounds()?;
    let (lo, hi): ([f64; 3], [f64; 3]) = (bounds.min.into(), bounds.max.into());
    let middle: [f64; 3] = std::array::from_fn(|i| f64::midpoint(lo[i], hi[i]));
    Ok(affine::parallelogram_point(middle, up, [0.0; 3], affine::distance_along(middle, up, foot), 0.0))
}

/// A flat face of the plate: the way out of its metal, and a point of its plane.
struct Flat {
    face: usize,
    out: [f64; 3],
    on: [f64; 3],
}

/// A piece of the part: how far it reaches round a point in it, and that point.
type Piece = (f64, [f64; 3]);

/// A flat face of the plate looking down, and the flat faces looking up at one level over it: the two sides a
/// hole may run between.
struct Between {
    bottom: usize,
    /// A point of the bottom face's plane, and the way up from it.
    foot: [f64; 3],
    up: [f64; 3],
    level: f64,
    tops: Vec<usize>,
}

/// A way two sides of the plate face each other: the levels the part, and each piece of it, lies between along it
/// (from the origin) and, once asked, which of the pieces the plate's metal shuts in all round.
struct Way {
    up: [f64; 3],
    whole: [f64; 2],
    each: Vec<[f64; 2]>,
    shut: Option<Vec<bool>>,
}

/// The holes of `t` that `b` stands in, each once, from the side `b` reaches farther out of; with `picked`,
/// those that face is a wall of. What of the part reaches into a hole stands there, whatever of it lies under the
/// hole's rim: a post in one with its foot, a tenon with shoulders all round. The top of such a hole is the end the
/// foot is not at.
///
/// # Errors
/// The kernel's, where it kept every such hole from being read: a hole it could not read hides no other.
pub(super) fn holes(t: &Body, b: &Body, picked: Option<usize>, tol: f64) -> Result<Vec<Hole>> {
    let mut found: Vec<Hole> = Vec::new();
    // (no room shared: nothing to cut, as for almost every two parts of a model; a mesh stands in none)
    if b.is_mesh() || apart(t, b)? {
        return Ok(found);
    }
    #[cfg(test)]
    super::tests::read_of(b)?;
    let mut flats = flats_of(t);
    // (a part that reaches as far out of both sides is read with its upper end up)
    flats.sort_by(|f, g| f.out[2].total_cmp(&g.out[2]));
    let near = within(t, b, &flats, tol);
    let inside: Vec<Option<Piece>> = near.iter().map(|piece| piece_in(t, piece, tol)).collect();
    let bounds = b.exact_bounds()?;
    let mut ways: Vec<Way> = Vec::new();
    let mut failed: Option<PlugRefusal> = None;
    let mut hollow: Vec<Hole> = Vec::new();
    for Flat { face: bottom, out, on: foot } in &flats {
        let (bottom, foot, up) = (*bottom, *foot, out.map(|v| -v));
        // (by the box first: most of a plate's faces have the part behind them)
        if affine::span_along(bounds.min.into(), bounds.max.into(), foot, up)?[1] <= tol {
            continue;
        }
        let levels = levels_over(t, &flats, bottom, foot, up, tol);
        if levels.is_empty() {
            continue;
        }
        let k = way_along(&mut ways, b, &near, up)?;
        let at = affine::distance_along([0.0; 3], ways[k].up, foot);
        let along = affine::distance_along([0.0; 3], ways[k].up, up) > 0.0;
        let from = |[lo, hi]: [f64; 2]| if along { (lo - at, hi - at) } else { (at - hi, at - lo) };
        let (low, high) = from(ways[k].whole);
        let spans: Vec<(f64, f64)> = ways[k].each.iter().map(|&reach| from(reach)).collect();
        let lowest = levels.last().map_or(0.0, |(level, _)| *level);
        for (level, tops) in levels {
            // a tab proud of the top too is read from the side it reaches farther out of, so its slot is
            // listed once (TS05)
            if low >= level - tol || high <= tol || high - level > tol - low {
                continue;
            }
            let at = Between { bottom, foot, up, level, tops };
            let mut stood: Vec<Piece> = Vec::new();
            for (i, piece) in near.iter().enumerate() {
                let (low, high) = spans[i];
                if low >= level - tol || high <= tol {
                    continue;
                }
                // a piece whole between the two sides is not cut: the walls of a plate's many slots face each other
                // two by two, the tabs between them (20 slots: 815 cuts for nothing)
                if low >= -tol && high <= level + tol {
                    let shut = ways[k].shut.get_or_insert_with(|| {
                        inside.iter().map(|piece| piece.is_some_and(|(_, p)| matches!(shut_ways(t, up, p), Ok(Some(_))))).collect()
                    });
                    stood.extend(inside[i].filter(|_| shut[i]));
                    continue;
                }
                match pieces(t, piece, &at, tol) {
                    Ok(cut) => stood.extend(cut),
                    Err(why) => failed = failed.or(Some(why)),
                }
            }
            if let Some(p) = picked {
                let off = |piece: &Piece| t.closest_to_point(&[p], &[], piece.1).ok().flatten().map_or(f64::INFINITY, |c| c.distance);
                stood.sort_by(|a, b| off(a).total_cmp(&off(b)));
            }
            for (reach, p) in stood {
                if found.iter().any(|h| h.thickness >= level - tol && holds(h, p))
                    || hollow.iter().any(|h| (h.thickness - level).abs() <= tol && holds(h, p))
                {
                    continue;
                }
                let hole = match hole_round(t, b, &at, p, reach, low < -tol, tol) {
                    Ok(Some(hole)) => hole,
                    Ok(None) => continue,
                    Err(why) => {
                        failed = failed.or(Some(why));
                        continue;
                    }
                };
                // (up to the rim of a tray or a box the hole opens into: it ends at that floor, where it can be read so)
                let hollow_over = if level > lowest + tol { opens_into_hollow(t, &hole, tol) } else { Ok(false) };
                // (not known: never filled up to the rim for that, a lower level may give the hole)
                if let Err(why) = hollow_over {
                    failed = failed.or(Some(why));
                    continue;
                }
                if matches!(hollow_over, Ok(true)) {
                    hollow.push(hole);
                    continue;
                }
                let hit = picked.is_some_and(|p| hole.faces.contains(&p));
                // a step in a hole read as its bottom gives the upper part of it: the whole hole is kept
                match found.iter_mut().find(|h| h.faces.iter().any(|f| hole.faces.contains(f))) {
                    Some(kept) if kept.thickness < hole.thickness => *kept = hole,
                    Some(_) => {}
                    None => found.push(hole),
                }
                if hit {
                    break;
                }
            }
        }
    }
    for hole in hollow {
        if !found.iter().any(|h| h.faces.iter().any(|f| hole.faces.contains(f))) {
            found.push(hole);
        }
    }
    found.retain(|h| picked.is_none_or(|p| h.faces.contains(&p)));
    let found: Vec<Hole> = found
        .into_iter()
        .map(|h| match top_at_its_foot(t, b, &h, tol) {
            Ok(Some(at)) => {
                let up = h.up.map(|v| -v);
                Hole { at, ..h.facing(up) }
            }
            _ => h,
        })
        .collect();
    match failed {
        Some(why) if found.is_empty() => Err(why),
        _ => Ok(found),
    }
}

/// The flat faces of `t`. One the kernel cannot read hides none of the others.
fn flats_of(t: &Body) -> Vec<Flat> {
    let flat = |face: usize| {
        let out = t.face_plane_normal(face).ok().flatten()?.value;
        Some(Flat { face, out, on: t.planar_face(face)?.origin.into() })
    };
    (0..t.face_count()).filter_map(flat).collect()
}

/// Whether `hole` runs on into a tray or a box: over a floor in it, flat metal that reaches farther out from the opening
/// there than it is thick, between walls thinner than the hole is deep. A step no wider than the metal under it is
/// thick is a counterbore's, and the hole goes on over it however thin the part is round it, where it is no wider there
/// than a plug weld's may be ([`widest_hole`]).
fn opens_into_hollow(t: &Body, hole: &Hole, tol: f64) -> Result<bool> {
    #[cfg(test)]
    super::tests::hollow_read()?;
    // how much metal lies behind face `f`, from a point of it against its way out
    let inner = |f: usize| inner_point(t, f).ok_or(PlugRefusal::Invalid("a wall of the hole with no point the kernel can find"));
    let behind = |f: usize| -> Result<Option<f64>> {
        let on = inner(f)?;
        let Some(out) = t.face_normal_at(f, v3(on))? else { return Ok(None) };
        let out: [f64; 3] = out.into();
        let from = affine::parallelogram_point(on, out, [0.0; 3], -10.0 * tol, 0.0);
        Ok(t.face_hits_by_ray(from, out.map(|v| -v))?.first().map(|hit| hit.distance))
    };
    let level = |f: usize| -> Result<f64> { Ok(affine::distance_along(hole.at, hole.up, inner(f)?)) };
    for &f in &hole.faces {
        let up = t.face_plane_normal(f)?.is_some_and(|n| affine::distance_along([0.0; 3], hole.up, n.value) > 0.0);
        if !up || t.face_square_level(f, v3(hole.up), v3(hole.at))?.is_none() {
            continue;
        }
        // the walls that rise from it, with the edges they do so at, and those of the opening in it
        let here = level(f)?;
        let (mut walls, mut foot, mut below) = (Vec::new(), Vec::new(), Vec::new());
        for e in face_loops(t, f).concat() {
            for g in edge_faces(t, e).into_iter().filter(|&g| g != f) {
                let over = level(g)? - here;
                if over > tol {
                    walls.push(g);
                    foot.push(e);
                } else if over < -tol {
                    below.push(g);
                }
            }
        }
        let Some(thick) = behind(f)?.filter(|_| !walls.is_empty() && !below.is_empty()) else { continue };
        let round = points_along(t, &foot)?;
        let mut ledge = 0.0_f64;
        for &p in &round {
            ledge = ledge.max(t.closest_to_point(&below, &[], p)?.map_or(0.0, |c| c.distance));
        }
        let wide = cad_geom::vector::narrowest_span(&round, hole.up).map_or(0.0, |[width, _]| width);
        if ledge <= thick + tol && wide <= widest_hole(hole.thickness) + tol {
            continue;
        }
        let mut thin = true;
        for wall in walls {
            thin &= behind(wall)?.is_some_and(|metal| metal < hole.thickness);
        }
        if thin {
            return Ok(true);
        }
    }
    Ok(false)
}

fn holds(hole: &Hole, p: [f64; 3]) -> bool {
    hole.room.as_ref().is_some_and(|room| matches!(room.classify_point(v3(p)), Ok(PointClass::Inside)))
}

/// Which of `ways` runs along `up`, either way round; read for `b` and its pieces `near` where none does yet.
fn way_along(ways: &mut Vec<Way>, b: &Body, near: &[Body], up: [f64; 3]) -> Result<usize> {
    if let Some(k) = ways.iter().position(|way| affine::distance_along([0.0; 3], up, way.up).abs() > 1.0 - 1e-12) {
        return Ok(k);
    }
    let reach = |body: &Body| levels_along_direction(body, v3([0.0; 3]), v3(up));
    let mut each = Vec::new();
    for piece in near {
        each.push(reach(piece)?);
    }
    ways.push(Way { up, whole: reach(b)?, each, shut: None });
    Ok(ways.len() - 1)
}

/// The levels over `foot` of those of `flats` that look `up`, with the faces at each, the highest first.
fn levels_over(t: &Body, flats: &[Flat], bottom: usize, foot: [f64; 3], up: [f64; 3], tol: f64) -> Vec<(f64, Vec<usize>)> {
    let mut levels: Vec<(f64, Vec<usize>)> = Vec::new();
    for g in flats.iter().filter(|g| g.face != bottom) {
        // (told roughly first, without asking the kernel: most faces look another way or lie under it)
        if affine::distance_along([0.0; 3], up, g.out) <= 0.5 || affine::distance_along(foot, up, g.on) <= tol {
            continue;
        }
        let Some(level) = t.face_square_level(g.face, v3(up), v3(foot)).ok().flatten().map(|l| l.level).filter(|l| *l > tol) else { continue };
        match levels.iter_mut().find(|(l, _)| (*l - level).abs() <= tol) {
            Some((_, faces)) => faces.push(g.face),
            None => levels.push((level, vec![g.face])),
        }
    }
    levels.sort_by(|a, b| b.0.total_cmp(&a.0));
    levels
}

/// The pieces of `b` between the plate's outermost levels along the way its flat faces `flats` lie nearest each other, a
/// flat plate's own thickness: nothing past them is in a hole. The tabs of one sheet come apart there, each then read
/// as a part of its own is. All of `b` where that takes nothing off it or cannot be cut.
fn within(t: &Body, b: &Body, flats: &[Flat], tol: f64) -> Vec<Body> {
    let spread = |way: [f64; 3]| {
        let levels = flats.iter().map(|f| affine::distance_along([0.0; 3], way, f.on));
        let (lo, hi) = levels.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), level| (lo.min(level), hi.max(level)));
        hi - lo
    };
    let thin = flats.iter().map(|f| (spread(f.out), f)).min_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, Flat { out, on, .. })) = thin else { return Vec::new() };
    let cut = || -> Result<Option<Body>> {
        let [low, high] = levels_along_direction(t, v3(*on), v3(*out))?;
        let [least, most] = levels_along_direction(b, v3(*on), v3(*out))?;
        if least >= low - tol && most <= high + tol {
            return Ok(Some(b.clone()));
        }
        let foot = affine::parallelogram_point(*on, *out, [0.0; 3], low, 0.0);
        Ok(boolean(&slab(t, *out, foot, high - low)?, b, BoolOp::Intersect)?)
    };
    let body = match cut() {
        Ok(Some(body)) => body,
        Ok(None) => return Vec::new(),
        Err(_) => b.clone(),
    };
    body.lumps().unwrap_or_else(|_| vec![b.clone()])
}

/// A block from the level of `foot` to `height` over it along `up`, past `t` on every side.
fn slab(t: &Body, up: [f64; 3], foot: [f64; 3], height: f64) -> Result<Body> {
    block(under_middle(t, up, foot)?, up, reach_of(t)?, height)
}

/// What of `b` lies between the two sides of `at`, piece by piece.
fn pieces(t: &Body, b: &Body, at: &Between, tol: f64) -> Result<Vec<Piece>> {
    let Some(between) = boolean(&slab(t, at.up, at.foot, at.level)?, b, BoolOp::Intersect)? else { return Ok(Vec::new()) };
    Ok(between.lumps()?.iter().filter_map(|piece| piece_in(t, piece, tol)).collect())
}

/// `piece` of the part with a point in it that is clear of the plate `t`. None where it has no such point.
fn piece_in(t: &Body, piece: &Body, tol: f64) -> Option<Piece> {
    Some((reach_of(piece).ok()?, point_in(t, piece, tol)?))
}

/// A point inside `body`, just under one of its faces, and in none of the plate's metal: a tab pressed a hair
/// into one wall has its side there in it.
fn point_in(t: &Body, body: &Body, tol: f64) -> Option<[f64; 3]> {
    (0..body.face_count()).find_map(|f| {
        // (a face with no such point or no normal there, an apex: another face gives one)
        let on = inner_point(body, f)?;
        let out = body.face_normal_at(f, v3(on)).ok()??;
        let p = affine::parallelogram_point(on, out.into(), [0.0; 3], -10.0 * tol, 0.0);
        let is = |of: &Body, class: PointClass| of.classify_point(v3(p)).is_ok_and(|c| c == class);
        (is(body, PointClass::Inside) && is(t, PointClass::Outside)).then_some(p)
    })
}

/// The hole between the two sides of `at` that the piece of `b` round `inside` stands in, `near` its reach.
/// `past`: `b` reaches out past the bottom face.
fn hole_round(t: &Body, b: &Body, at: &Between, inside: [f64; 3], near: f64, past: bool, tol: f64) -> Result<Option<Hole>> {
    let Some(room) = open_room(t, at.up, at.foot, at.level, inside, near)? else { return Ok(None) };
    // the plate's faces the room lies against, its two open ends aside
    let mut faces: Vec<usize> = Vec::new();
    for f in 0..room.face_count() {
        let end = room.face_square_level(f, v3(at.up), v3(at.foot))?.is_some_and(|l| l.level.abs() <= tol || (l.level - at.level).abs() <= tol);
        if end {
            continue;
        }
        let on = inner_point(&room, f).ok_or(PlugRefusal::Invalid("a wall of the hole with no point the kernel can find"))?;
        if let Some((off, g)) = t.nearest_face(v3(on))
            && off <= 10.0 * tol
            && !faces.contains(&g)
        {
            faces.push(g);
        }
    }
    // (in one order, so that two parts in one hole name it by the same face)
    faces.sort_unstable();
    let foot_rim = rim(t, at.bottom, &faces)?;
    let mut top = None;
    for &g in &at.tops {
        if !rim(t, g, &faces)?.is_empty() {
            top = Some(g);
            break;
        }
    }
    let (Some(top), Some(&first)) = (top, foot_rim.first()) else { return Ok(None) };
    if !in_opening(&room, b, at, inside, tol)? {
        return Ok(None);
    }
    if pressed_in(t, b, &foot_rim)? {
        return Ok(None);
    }
    // (a part no deeper than the plate that leaves nothing of the hole, a plug weld made a body, is no
    // tab: W140)
    if !past && boolean(&room, b, BoolOp::Cut)?.is_none() {
        return Ok(None);
    }
    Ok(Some(Hole {
        bottom: at.bottom,
        bottom_loop: Vec::new(),
        faces,
        top,
        top_loop: Vec::new(),
        thickness: at.level,
        up: at.up,
        at: edge_middle(t, first)?,
        room: Some(room),
    }))
}

/// Whether some of `b` stands straight over where `room` opens at the bottom: a post on a tray's floor beside a
/// drain hole is in the tray, not in the hole. `inside`: the point of `b` the room was found from.
fn in_opening(room: &Body, b: &Body, at: &Between, inside: [f64; 3], tol: f64) -> Result<bool> {
    for f in 0..room.face_count() {
        if room.face_square_level(f, v3(at.up), v3(at.foot))?.is_none_or(|l| l.level.abs() > tol) {
            continue;
        }
        let Some(outline) = face_loops(room, f).into_iter().next() else { continue };
        let over = profiles::extrude_curves(&curves(room, &outline)?, at.up, at.level, true)?;
        // (as a rule the point tells, with nothing cut)
        if over.classify_point(v3(inside))? == PointClass::Inside
            || boolean(&over, b, BoolOp::Intersect)?.is_some_and(|c| c.volume_at(1e-9).unwrap_or(0.0) > tol)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The edges of face `end` of `t` that the hole with walls `faces` opens at.
fn rim(t: &Body, end: usize, faces: &[usize]) -> Result<Vec<usize>> {
    Ok(t.rim_edges(&[end])?.into_iter().filter(|&e| edge_faces(t, e).iter().any(|g| faces.contains(g))).collect())
}

/// Whether every edge of `rim`, where a hole opens, lies in `b`: the two parts overlap there, and no room is left.
fn pressed_in(t: &Body, b: &Body, rim: &[usize]) -> Result<bool> {
    for &e in rim {
        if b.classify_point(v3(edge_middle(t, e)?))? != PointClass::Inside {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where the top of `hole` is the end the foot of `b` lies at, and its bottom is not: a point of the rim there, for the
/// hole read the other way up.
fn top_at_its_foot(t: &Body, b: &Body, hole: &Hole, tol: f64) -> Result<Option<[f64; 3]>> {
    let (low, high) = (rim(t, hole.bottom, &hole.faces)?, rim(t, hole.top, &hole.faces)?);
    let Some(&first) = high.first() else { return Ok(None) };
    let turned = footed(t, b, &high, hole.up.map(|v| -v), tol)? && !footed(t, b, &low, hole.up, tol)?;
    Ok(if turned { Some(edge_middle(t, first)?) } else { None })
}

/// `hole` of `t` that `b` stands in, its top away from the one of `others` that `b` ends on: a loose tab on a base is read
/// as one that is one body with it. Not where another of them lies under the other end.
pub(super) fn off_its_base(t: &Body, b: &Body, hole: Hole, others: &[&Body], tol: f64) -> Hole {
    let down = hole.up.map(|v| -v);
    let ends_on = |base: &Body| -> Result<Option<[f64; 3]>> {
        let out = levels_along_direction(b, v3(hole.at), v3(hole.up))?[1] - hole.thickness;
        let Some(&first) = rim(t, hole.top, &hole.faces)?.first() else { return Ok(None) };
        let off = hits_below(base, edge_middle(t, first)?, down, tol)?.first().map(|hit| hit.distance);
        if off.is_none_or(|off: f64| (off - out).abs() > TOUCH) {
            return Ok(None);
        }
        top_at_its_foot(t, base, &hole, tol)
    };
    // (a part that cannot be read, a mesh say, is no base)
    let shut = |low: Vec<usize>| others.iter().any(|other| footed(t, other, &low, hole.up, tol).unwrap_or(false));
    if rim(t, hole.bottom, &hole.faces).is_ok_and(shut) {
        return hole;
    }
    match others.iter().find_map(|base| ends_on(base).ok().flatten()) {
        Some(at) => Hole { at, ..hole.facing(down) },
        None => hole,
    }
}

/// Whether `b` lies under every edge of `rim`, all at one level: its foot is there. The shoulders of a tab are under
/// the slot's ends only (W419).
fn footed(t: &Body, b: &Body, rim: &[usize], up: [f64; 3], tol: f64) -> Result<bool> {
    let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
    for &e in rim {
        let Some(down) = hits_below(b, edge_middle(t, e)?, up, tol)?.first().map(|h| h.distance) else { return Ok(false) };
        least = least.min(down);
        most = most.max(down);
    }
    Ok(most <= least + tol)
}
