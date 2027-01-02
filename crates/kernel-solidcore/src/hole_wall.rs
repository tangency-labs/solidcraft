//! The least material a drilled hole leaves beside it and under it (#12378), measured on the exact
//! body before the hole is cut: no mesh is read and no boolean is made. The hole is built as one
//! turned solid, and each face near it is asked for its closest point. A face whose closest point
//! says nothing about the wall (a curved face the hole itself goes in through, a slot's far side)
//! is looked at with rays straight out from the hole's wall instead.

use crate::body::{Body, PointClass};
use crate::build::revolve_about_axis;
use crate::{KernelError, Result};
use cad_geom::hole_wall::{Band, Toward, bands, halfway, is_beside, is_opening, opens_floor, toward, turn_of, turned_region, wall_point};
use solidcore_record::Vec3;
use solidcraft_geom::Vec3Geom;

/// How many ways round the hole its wall is looked at where the closest points do not answer.
const TURNS: u8 = 16;
/// How far down each open stretch of the wall the rays out of it start.
const DOWN: [f64; 5] = [0.02, 0.25, 0.5, 0.75, 0.98];
/// Halvings of the step round and along the wall from the thinnest place the rays found: the last
/// is under a two-hundredth of the first.
const HALVINGS: u8 = 8;
/// How far into the open side of a face that crosses the hole's wall (mm) the line that looks at
/// the crossing runs: enough to be clear of the crossing itself.
const INTO: f64 = 1e-3;

/// What a hole leaves standing, where it is less than was asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HoleWall {
    /// The thinnest wall beside the hole, in mm; 0 where the hole breaks out through its side.
    pub side: Option<f64>,
    /// The thinnest floor past the end of a blind hole, in mm.
    pub floor: Option<f64>,
}

impl HoleWall {
    fn add_side(&mut self, wall: f64) {
        self.side = Some(self.side.map_or(wall, |w| w.min(wall)));
    }
}

/// The least material `body` has beside and under the hole of this `outline`
/// ([`cad_geom::hole_wall`]) drilled into it from `start` along the unit `dir`, where it is under
/// `least` mm. `through`: the hole comes out of the body at its end, so nothing under it counts.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body or a hole with no size, and what the kernel says when
/// it cannot measure the body.
pub fn hole_wall(body: &Body, start: Vec3, dir: Vec3, outline: &[[f64; 2]], through: bool, least: f64) -> Result<HoleWall> {
    let mut found = HoleWall::default();
    let Some(boxes) = body.face_boxes() else {
        return Err(KernelError::Invalid("the wall beside a hole is measured on an exact body, and this one is a mesh".into()));
    };
    let hole = revolve_about_axis(start, dir, &turned_region(outline)).pop().ok_or_else(|| KernelError::Invalid("the hole has no size".into()))?;
    let Some(room) = hole.face_boxes().into_iter().flatten().reduce(|a, b| a.union(&b)) else { return Ok(found) };
    let tol = body.tolerance().max(1e-7);
    let sides: Vec<usize> = (0..hole.face_count()).collect();
    // The end of the bore, where a drill point or a flat bottom starts, and whether it is still in
    // the material: only then can what lies past it be the hole's floor.
    let end = outline.iter().filter(|p| p[0] > 0.0).map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    let ends_inside = !through && end.is_finite() && body.classify_point(wall_point(start, dir, 0.0, 0.0, end).0)? == PointClass::Inside;
    let mut look_closer = false;
    // Where round the hole a face was found to cross its wall or to come nearest to it.
    let mut turns: Vec<f64> = Vec::new();
    for (face, at) in boxes.iter().enumerate() {
        if at.distance_to_box(&room) >= least {
            continue;
        }
        let Some(near) = crate::distance::faces_closest(&hole, &sides, body, &[face])? else { continue };
        if near.distance >= least {
            continue;
        }
        let inside = || -> Result<bool> { Ok(body.classify_point(halfway(near.from, near.to))? == PointClass::Inside) };
        match toward(start, dir, near.from, near.to, 2.0 * tol) {
            Toward::Side if inside()? => found.add_side(near.distance),
            Toward::End if !through && inside()? => found.floor = Some(found.floor.map_or(near.distance, |f| f.min(near.distance))),
            met => {
                let normal = body.face_normal_at(face, near.to)?;
                if met == Toward::Met && ends_inside && normal.is_some_and(|n| opens_floor(start, dir, end, near.to, n)) {
                    found.floor = Some(0.0);
                }
                // A flat face the hole goes in or out through has no other side to it. Any other
                // may still be a wall further along, or cross the hole's wall between the lines
                // looked at: one more line goes through the very place, on the open side of it.
                if !(body.planar_face(face).is_some() && normal.is_some_and(|n| is_opening(n, dir))) {
                    look_closer = true;
                    turns.extend(turn_of(start, dir, near.from, normal.unwrap_or(Vec3::ZERO), INTO.max(10.0 * tol)));
                }
            }
        }
    }
    if look_closer {
        turns.extend((0..TURNS).map(|i| f64::from(i) / f64::from(TURNS)));
        let opens = through || found.floor == Some(0.0);
        let entry = first_face(body, wall_point(start, dir, 0.0, 0.0, -10.0 * tol).0, dir)?;
        let last = outline.last().map_or(0.0, |p| p[1]);
        let exit = if opens { first_face(body, wall_point(start, dir, 0.0, 0.0, last).0, dir)? } else { None };
        for band in bands(outline) {
            let enters = outline.first().is_some_and(|p| p[1] == band.depths[0]);
            along_the_wall(body, &Wall { start, dir, band, enters, entry, exit, through: opens, tol }, &turns, least, &mut found)?;
        }
    }
    Ok(found)
}

/// One stretch of the wall of the hole along `dir` from `start`.
struct Wall {
    start: Vec3,
    dir: Vec3,
    band: Band,
    /// Whether the hole starts with it.
    enters: bool,
    /// The face its axis goes in through.
    entry: Option<usize>,
    /// The face its axis comes out through.
    exit: Option<usize>,
    /// Whether the hole comes out at its end.
    through: bool,
    tol: f64,
}

/// A stretch of a line, as parts of its length from 0 to 1.
struct Stretch {
    span: [f64; 2],
    /// Whether it runs in the body's material.
    solid: bool,
    /// The face it ends at.
    ends_at: Option<usize>,
}

/// The first face of `body` on the way from `from` along the unit `dir`; `None` where there is none.
fn first_face(body: &Body, from: Vec3, dir: Vec3) -> Result<Option<usize>> {
    let hits = body.face_hits_by_ray(from.into(), dir.into())?;
    Ok(hits.into_iter().min_by(|a, b| a.distance.total_cmp(&b.distance)).map(|h| h.face))
}

/// Where the straight line from `from` to `to` runs in the material of `body`, as parts of its
/// length from 0 to 1.
///
/// # Errors
/// What the kernel says when it cannot tell.
pub fn solid_along(body: &Body, from: Vec3, to: Vec3) -> Result<Vec<[f64; 2]>> {
    let line = stretches(body, from, to, body.tolerance().max(1e-7))?;
    Ok(line.into_iter().filter(|s| s.solid).map(|s| s.span).collect())
}

/// Looks at a stretch of the hole's wall along the lines down it at `turns` and by rays straight
/// out of it: where it runs out of the material sideways, and the thinnest wall the rays go
/// through.
fn along_the_wall(body: &Body, wall: &Wall, turns: &[f64], least: f64, found: &mut HoleWall) -> Result<()> {
    let lines: Vec<(f64, Vec<Stretch>)> = turns.iter().map(|&turn| Ok((turn, down_the_wall(body, wall, turn)?))).collect::<Result<_>>()?;
    if breaks_out(body, wall, &lines)? {
        found.add_side(0.0);
        return Ok(());
    }
    let [lo, hi] = wall.band.depths;
    let mut thinnest: Option<(f64, [f64; 2])> = None;
    for (turn, line) in &lines {
        for [a, b] in line.iter().filter(|s| s.solid).map(|s| s.span) {
            for part in DOWN {
                let at = [*turn, lo + (hi - lo) * (a + (b - a) * part)];
                if let Some(w) = wall_out(body, wall, at)?.filter(|w| thinnest.is_none_or(|(t, _)| *w < t)) {
                    thinnest = Some((w, at));
                }
            }
        }
    }
    let Some((mut thin, mut at)) = thinnest else { return Ok(()) };
    let mut step = [0.5 / f64::from(TURNS), (hi - lo) * 0.125];
    for _ in 0..HALVINGS {
        for [turn, down] in [[step[0], 0.0], [-step[0], 0.0], [0.0, step[1]], [0.0, -step[1]]] {
            let next = [at[0] + turn, at[1] + down];
            if next[1] > lo
                && next[1] < hi
                && let Some(w) = wall_out(body, wall, next)?.filter(|w| *w < thin)
            {
                (thin, at) = (w, next);
            }
        }
        step = step.map(|s| s * 0.5);
    }
    if thin < least {
        found.add_side(thin);
    }
    Ok(())
}

/// The line down `wall` at `turn`, cut where it crosses a face of `body`.
fn down_the_wall(body: &Body, wall: &Wall, turn: f64) -> Result<Vec<Stretch>> {
    let [lo, hi] = wall.band.depths;
    let point = |depth: f64| wall.band.point(wall.start, wall.dir, turn, depth).0;
    stretches(body, point(lo), point(hi), wall.tol)
}

/// The line from `from` to `to`, cut where it crosses a face of `body`; empty for one no longer
/// than `tol`.
fn stretches(body: &Body, from: Vec3, to: Vec3, tol: f64) -> Result<Vec<Stretch>> {
    let along = to - from;
    let length = along.len();
    if length.is_nan() || length <= tol {
        return Ok(Vec::new());
    }
    let hits = body.face_hits_by_ray(from.into(), along.into())?;
    let mut cuts: Vec<(f64, Option<usize>)> = hits.into_iter().map(|h| (h.distance / length, Some(h.face))).filter(|(d, _)| *d < 1.0).collect();
    cuts.extend([(0.0, None), (1.0, None)]);
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    cuts.dedup_by(|a, b| (a.0 - b.0).abs() * length <= tol);
    let mut out: Vec<Stretch> = Vec::new();
    for pair in cuts.windows(2) {
        let [(a, _), (b, ends_at)] = pair else { continue };
        let solid = body.classify_point(from + along * ((a + b) * 0.5))? != PointClass::Outside;
        match out.last_mut() {
            Some(last) if last.solid == solid => (last.span[1], last.ends_at) = (*b, *ends_at),
            _ => out.push(Stretch { span: [*a, *b], solid, ends_at: *ends_at }),
        }
    }
    Ok(out)
}

/// Whether the hole comes out through its own side: a line down its wall runs in the open, with
/// material on another at the same depth. The open part at the top is the face it goes in
/// through, and at the end of a through hole the one it comes out of; a line open all the way is
/// neither. A hollow the whole hole passes through has no material round it at that depth.
fn breaks_out(body: &Body, wall: &Wall, lines: &[(f64, Vec<Stretch>)]) -> Result<bool> {
    for (turn, line) in lines {
        // The face each part starts at is the one the part before it ends at.
        let starts_at = std::iter::once(None).chain(line.iter().map(|s| s.ends_at));
        for (open, starts_at) in line.iter().zip(starts_at).filter(|(s, _)| !s.solid) {
            let [a, b] = open.span;
            // A recess wider at its end than the body is there comes out through the body's side
            // before it, not through the face the hole ends on.
            if wall.through && b >= 1.0 && a > 0.0 && !runs_beside(body, wall, *turn, a, starts_at.filter(|f| Some(*f) != wall.exit), -wall.dir)? {
                continue;
            }
            let middle = (a + b) * 0.5;
            if !lines.iter().any(|(_, l)| l.iter().any(|s| s.solid && s.span[0] < middle && middle < s.span[1])) {
                continue;
            }
            // A recess wider at its top than the body is there goes back in through the body's
            // side, not through the face it starts on.
            if !(wall.enters && a <= 0.0 && b < 1.0) || runs_beside(body, wall, *turn, b, open.ends_at.filter(|f| Some(*f) != wall.entry), wall.dir)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `face`, which the line down `wall` at `turn` crosses at the part `at` of its length, is a
/// side of the body rather than one a hole along `dir` starts on.
fn runs_beside(body: &Body, wall: &Wall, turn: f64, at: f64, face: Option<usize>, dir: Vec3) -> Result<bool> {
    let Some(face) = face else { return Ok(false) };
    let [lo, hi] = wall.band.depths;
    let at = wall.band.point(wall.start, wall.dir, turn, lo + (hi - lo) * at).0;
    Ok(body.face_normal_at(face, at)?.is_some_and(|n| is_beside(n, dir)))
}

/// The wall straight out from the hole at `[turn, depth]`: how far to the first face, `None` when
/// the point is not in the material or that face is one the hole goes in or out through.
fn wall_out(body: &Body, wall: &Wall, [turn, depth]: [f64; 2]) -> Result<Option<f64>> {
    let (from, out) = wall.band.point(wall.start, wall.dir, turn, depth);
    if body.classify_point(from)? != PointClass::Inside {
        return Ok(None);
    }
    let hits = body.face_hits_by_ray(from.into(), out.into())?;
    let Some(first) = hits.into_iter().filter(|h| h.distance > wall.tol).min_by(|a, b| a.distance.total_cmp(&b.distance)) else { return Ok(None) };
    let normal = body.face_normal_at(first.face, first.point.into())?;
    Ok((!normal.is_some_and(|n| is_opening(n, wall.dir))).then_some(first.distance))
}
