//! The least material a drilled hole leaves beside it and under it (#12378), measured on the exact
//! body before the hole is cut: no mesh is read and no boolean is made. The hole is built as one
//! turned solid, and each face near it is asked for its closest point. A face whose closest point
//! says nothing about the wall (a curved face the hole itself goes in through, a slot's far side)
//! is looked at with rays straight out from the hole's wall instead.

use crate::body::{Body, PointClass};
use crate::build::revolve_about_axis;
use crate::{KernelError, Result};
use cad_geom::hole_wall::{Band, Toward, bands, halfway, is_opening, opens_floor, toward, turn_of, turned_region, wall_point};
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
        for band in bands(outline) {
            let enters = outline.first().is_some_and(|p| p[1] == band.depths[0]);
            along_the_wall(body, &Wall { start, dir, band, enters, through: opens, tol }, &turns, least, &mut found)?;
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
    /// Whether the hole comes out at its end.
    through: bool,
    tol: f64,
}

/// A stretch of a line down the hole's wall, and whether it runs in the body's material.
type Stretch = ([f64; 2], bool);

/// Looks at a stretch of the hole's wall along the lines down it at `turns` and by rays straight
/// out of it: where it runs out of the material sideways, and the thinnest wall the rays go
/// through.
fn along_the_wall(body: &Body, wall: &Wall, turns: &[f64], least: f64, found: &mut HoleWall) -> Result<()> {
    let lines: Vec<(f64, Vec<Stretch>)> = turns.iter().map(|&turn| Ok((turn, stretches(body, wall, turn)?))).collect::<Result<_>>()?;
    if breaks_out(wall, &lines) {
        found.add_side(0.0);
        return Ok(());
    }
    let mut thinnest: Option<(f64, [f64; 2])> = None;
    for (turn, line) in &lines {
        for ([lo, hi], _) in line.iter().filter(|(_, solid)| *solid) {
            for part in DOWN {
                let at = [*turn, lo + (hi - lo) * part];
                if let Some(w) = wall_out(body, wall, at)?.filter(|w| thinnest.is_none_or(|(t, _)| *w < t)) {
                    thinnest = Some((w, at));
                }
            }
        }
    }
    let Some((mut thin, mut at)) = thinnest else { return Ok(()) };
    let [lo, hi] = wall.band.depths;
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
fn stretches(body: &Body, wall: &Wall, turn: f64) -> Result<Vec<Stretch>> {
    let [lo, hi] = wall.band.depths;
    let point = |depth: f64| wall.band.point(wall.start, wall.dir, turn, depth).0;
    let from = point(lo);
    let down = point(hi) - from;
    let deeper = (hi - lo) / down.len();
    let mut cuts: Vec<f64> =
        body.face_hits_by_ray(from.into(), down.into())?.into_iter().map(|h| lo + h.distance * deeper).filter(|d| *d < hi).collect();
    cuts.extend([lo, hi]);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() <= wall.tol);
    let mut out: Vec<Stretch> = Vec::new();
    for pair in cuts.windows(2) {
        let [a, b] = pair else { continue };
        let solid = body.classify_point(point((a + b) * 0.5))? != PointClass::Outside;
        match out.last_mut() {
            Some((span, was)) if *was == solid => span[1] = *b,
            _ => out.push(([*a, *b], solid)),
        }
    }
    Ok(out)
}

/// Whether the hole comes out through its own side: a line down its wall runs in the open, with
/// material on another at the same depth. The open part at the top is the face it goes in
/// through, and at the end of a through hole the one it comes out of; a line open all the way is
/// neither. A hollow the whole hole passes through has no material round it at that depth.
fn breaks_out(wall: &Wall, lines: &[(f64, Vec<Stretch>)]) -> bool {
    let [lo, hi] = wall.band.depths;
    lines.iter().any(|(_, line)| {
        line.iter().filter(|(_, solid)| !solid).any(|([a, b], _)| {
            let goes_in = wall.enters && *a <= lo && *b < hi;
            let comes_out = wall.through && *b >= hi && *a > lo;
            let middle = (a + b) * 0.5;
            !goes_in && !comes_out && lines.iter().any(|(_, l)| l.iter().any(|([c, d], solid)| *solid && *c < middle && middle < *d))
        })
    })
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
