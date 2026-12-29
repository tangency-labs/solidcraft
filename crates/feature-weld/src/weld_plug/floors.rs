//! The floors under a hole that lies over several parts, or over several flat pieces of one (a slot over the joint of
//! two plates, W130): the weld stands on all of them. It goes down to one that lies up to [`BELOW_REACH`] lower than
//! the one it stands on and runs on over a small gap between two; over a deeper one, over a wider gap and where no part
//! lies under the hole it is left open (AlexanderMech, 24 Dec). Where none touches the top part, the gap down to them is
//! not filled, as under a hole over one part. A hole with a part standing in it is not read here.

use solidcraft_kernel::{Body, BoolOp, PointClass, affine, boolean, datum, levels_along_direction, profiles};

use super::held::{floor_reaches, holds_room};
use super::{
    Hole, PlugRefusal, PlugStyle, Result, above, apart, block, curves, face_loops, filled, flat_hole, floor_at, hits_below, inner_point, reach_of,
    sewn, v3,
};
use crate::weld_build::{BELOW_REACH, TOUCH};

/// A hole over two floors or more, and what its weld fills of it.
pub(crate) struct Floors {
    hole: Hole,
    /// The hole over the floors, the full depth: one body where they touch.
    pieces: Vec<Body>,
    /// What lies under the hole, down to the floors lower than the one the weld stands on.
    down: Vec<Body>,
    /// The parts that reach up into the hole, no farther than [`TOUCH`].
    raised: Vec<Body>,
    /// The parts it stands on, by their places in the parts given, each once.
    pub(crate) on: Vec<usize>,
    /// How far the floors lie from the top part, those that do not touch it and are not welded down to, nearest first.
    pub(crate) gaps: Vec<f64>,
    /// How far under the hole the floors lie that the weld goes down to.
    pub(crate) lower: Vec<f64>,
    /// The width of each gap between two floors that the weld runs on over.
    pub(crate) run_over: Vec<f64>,
    /// The width and length of each stretch of the hole left open, and how far under it a part lies, if one does.
    pub(crate) open: Vec<([f64; 2], Option<f64>)>,
}

/// A flat face looking up at a hole: its part, the face, and how far under the hole it lies.
#[derive(Clone, Copy)]
struct Floor {
    part: usize,
    face: usize,
    gap: f64,
}

/// The floors under the hole of `top` over `below` whose face is `wall`, of all `parts` (`below` among them) within
/// `reach` under it, a gap between two of them up to `bridge` wide run over. None where there is but one and no deeper
/// part beside it, or where one of `parts` stands in the hole.
///
/// # Errors
/// As [`super::plug_on_floor`]'s.
pub(crate) fn floors_under(top: &Body, below: &Body, parts: &[&Body], wall: usize, reach: f64, bridge: f64) -> Result<Option<Floors>> {
    let tol = profiles::zone_tolerance()?;
    let hole = flat_hole(top, below, wall, tol)?;
    if hole.room.is_some() {
        return Ok(None);
    }
    let whole = sewn(top, &hole, tol)?;
    let size = |b: &Body| b.volume_at(1e-9).unwrap_or(0.0);
    // (the film and the unread volume as [`super::empty`] takes them, which then has the hole)
    let across = reach_of(&whole)?;
    let film = tol * across * across;
    let mut raised: Vec<Body> = Vec::new();
    for part in parts {
        if apart(&whole, part)? {
            continue;
        }
        // (a mesh is no floor, but may stand in the hole)
        if part.is_mesh() {
            if holds_room(&whole, part, tol)? {
                return Ok(None);
            }
            continue;
        }
        let Some(held) = boolean(&whole, part, BoolOp::Intersect)? else { continue };
        if held.volume_at(1e-9).is_some_and(|volume| volume <= film) {
            continue;
        }
        // (a plate no higher in it than parts that touch may be is a floor like the one beside it)
        if levels_along_direction(&held, v3(hole.at), v3(hole.up))?[1] > TOUCH {
            return Ok(None);
        }
        raised.push((*part).clone());
    }
    // the hole is read from its bottom, or from just over the floors that reach up into it
    let lift = if raised.is_empty() { 0.0 } else { TOUCH };
    let read = if raised.is_empty() {
        whole.clone()
    } else {
        boolean(&whole, &above(&whole, hole.up, hole.at, lift)?, BoolOp::Intersect)?.ok_or(PlugRefusal::NotClosed)?
    };

    // the nearest floor under what is left of the hole, until nothing is left or no other lies there
    let past_top = reach_of(top)?;
    let mut tried: Vec<Floor> = Vec::new();
    let mut found: Vec<(Floor, Body)> = Vec::new();
    let mut deeper = false;
    let mut rest = Some(read);
    while let Some(left) = &rest {
        let Some(floor) = next_floor(left, &hole, lift, parts, &tried, reach, tol)? else { break };
        if found.first().is_some_and(|(nearest, _)| floor.gap - nearest.gap > BELOW_REACH + tol) {
            deeper = true;
            break;
        }
        let over = over_face(parts[floor.part], floor.face, hole.up, floor.gap + past_top, &whole)?;
        let less = boolean(left, &over, BoolOp::Cut)?;
        // (one that only touches the hole's rim lies under none of it)
        if size(left) - less.as_ref().map_or(0.0, size) > tol {
            found.push((floor, over));
            rest = less;
        }
        tried.push(floor);
    }
    // (a plate that falls away under the rest is no floor: filled to the hole's own rim over it, as over one alone, the gap told)
    if let ([(floor, _)], false, Some(left)) = (found.as_slice(), deeper, &rest)
        && let Some((gap, tilted)) = over_a_tilted(left, &hole, lift, parts, floor, reach, tol)?
    {
        let gaps = [floor.gap, gap].into_iter().filter(|gap| *gap > tol).collect();
        let on = vec![floor.part, tilted];
        return Ok(Some(Floors {
            hole,
            pieces: vec![whole],
            down: Vec::new(),
            raised,
            on,
            gaps,
            lower: Vec::new(),
            run_over: Vec::new(),
            open: Vec::new(),
        }));
    }
    if found.is_empty() || (found.len() < 2 && !deeper) {
        return Ok(None);
    }

    // what no floor lies under, and which of it the weld runs on over
    let (mut open, mut run_over, mut filled_too) = (Vec::new(), Vec::new(), Vec::new());
    if let Some(left) = &rest {
        for stretch in left.lumps()? {
            let foot = points_at_foot(&stretch, &hole, lift, tol)?;
            let [width, length] = cad_geom::vector::narrowest_span(&foot, hole.up).unwrap_or_default();
            // (floors that touch, a hair between them, are one)
            if width <= TOUCH {
                filled_too.push(stretch);
            } else if width <= bridge + tol && between(&foot, &found, &hole)? {
                run_over.push(width);
                filled_too.push(stretch);
            } else {
                open.push(([width, length], next_floor(&stretch, &hole, lift, parts, &tried, reach, tol)?.map(|floor| floor.gap)));
            }
        }
    }
    let pieces = if open.is_empty() {
        vec![whole]
    } else {
        let mut beside = block(hole.at, hole.up, reach_of(&whole)?, f64::midpoint(hole.thickness, past_top))?;
        for over in found.iter().map(|(_, over)| over).chain(&filled_too) {
            beside = boolean(&beside, over, BoolOp::Cut)?.ok_or(PlugRefusal::NotClosed)?;
        }
        boolean(&whole, &beside, BoolOp::Cut)?.ok_or(PlugRefusal::NotClosed)?.lumps()?
    };

    // down to the lower ones, from the one the weld stands on
    let stands = found.first().is_some_and(|(nearest, _)| nearest.gap <= TOUCH);
    let (mut down, mut lower, mut unfilled) = (Vec::new(), Vec::new(), Vec::new());
    for (k, (floor, over)) in found.iter().enumerate().filter(|(_, (floor, _))| stands && floor.gap > TOUCH) {
        let way = hole.up.map(|v| -v);
        let column = profiles::extrude_curves(&curves(top, &hole.bottom_loop)?, way, floor.gap, true)?;
        let mut under = boolean(&column, over, BoolOp::Intersect)?;
        // (nothing under a floor nearer the hole that this one runs on beneath)
        for (nearer, _) in found.iter().take(k) {
            let Some(body) = &under else { break };
            under = boolean(body, &over_face(parts[nearer.part], nearer.face, way, floor.gap, &column)?, BoolOp::Cut)?;
        }
        let Some(under) = under else { continue };
        // (a mesh, or a part with no flat top to stand on, in the way down: the weld ends over it, that gap told)
        if in_the_way(&under, parts, &found, hole.up, tol)? {
            unfilled.push(floor.gap);
        } else {
            down.push(under);
            lower.push(floor.gap);
        }
    }

    let mut on: Vec<usize> = found.iter().map(|(floor, _)| floor.part).collect();
    on.sort_unstable();
    on.dedup();
    let mut gaps: Vec<f64> = found.iter().map(|(floor, _)| floor.gap).filter(|gap| *gap > tol && !(stands && *gap > TOUCH)).collect();
    gaps.extend(unfilled);
    for told in [&mut gaps, &mut lower] {
        told.sort_by(f64::total_cmp);
        told.dedup_by(|a, b| (*a - *b).abs() <= tol);
    }
    Ok(Some(Floors { hole, pieces, down, raised, on, gaps, lower, run_over, open }))
}

/// The width and length of each stretch of the hole of `top` whose face is `wall` that stays open where the weld stands on `parts[on]`
/// alone ([`super::plug_on_floor`]): with none of `parts` under it within `reach`. None where a part stands in the hole.
///
/// # Errors
/// As [`super::plug_on_floor`]'s.
pub(crate) fn open_beside(top: &Body, parts: &[&Body], on: usize, wall: usize, reach: f64) -> Result<Vec<[f64; 2]>> {
    let tol = profiles::zone_tolerance()?;
    let hole = flat_hole(top, parts[on], wall, tol)?;
    let mut open = Vec::new();
    if hole.room.is_some() {
        return Ok(open);
    }
    let (face, gap, _) = floor_at(top, parts[on], &hole, tol)?;
    let whole = sewn(top, &hole, tol)?;
    let over = over_face(parts[on], face, hole.up, gap + reach_of(top)?, &whole)?;
    let Some(left) = boolean(&whole, &over, BoolOp::Cut)? else { return Ok(open) };
    for stretch in left.lumps()? {
        let foot = points_at_foot(&stretch, &hole, 0.0, tol)?;
        let [width, length] = cad_geom::vector::narrowest_span(&foot, hole.up).unwrap_or_default();
        if width > TOUCH && next_floor(&stretch, &hole, 0.0, parts, &[Floor { part: on, face, gap }], reach, tol)?.is_none() {
            open.push([width, length]);
        }
    }
    Ok(open)
}

/// The widest gap under `left`, what is left of `hole` beside `floor`, and the part there: where under all of it, within `reach`, lies a
/// flat face of another part that looks up at it aslant.
fn over_a_tilted(left: &Body, hole: &Hole, lift: f64, parts: &[&Body], floor: &Floor, reach: f64, tol: f64) -> Result<Option<(f64, usize)>> {
    let mut widest: Option<(f64, usize)> = None;
    for p in points_at_foot(left, hole, lift, tol)? {
        let mut nearest: Option<(f64, usize, usize)> = None;
        for (part, b) in parts.iter().enumerate().filter(|(_, b)| !b.is_mesh()) {
            if let Some(hit) = hits_below(b, p, hole.up, tol)?.first()
                && nearest.is_none_or(|(least, ..)| hit.distance < least)
            {
                nearest = Some((hit.distance, part, hit.face));
            }
        }
        let Some((off, part, face)) = nearest else { return Ok(None) };
        let gap = (off - lift).max(0.0);
        if part == floor.part && gap <= floor.gap + tol {
            continue;
        }
        let up = parts[part].face_plane_normal(face)?.is_some_and(|n| affine::distance_along([0.0; 3], hole.up, n.value) > 0.0);
        if part == floor.part || gap > reach || !up || looks_up(parts[part], face, hole)? {
            return Ok(None);
        }
        if widest.is_none_or(|(most, _)| gap > most) {
            widest = Some((gap, part));
        }
    }
    Ok(widest)
}

/// Whether one of `parts` holds room of `under`, what the weld would go down through. The `found` floors share faces with it,
/// so they are asked by their edges.
fn in_the_way(under: &Body, parts: &[&Body], found: &[(Floor, Body)], up: [f64; 3], tol: f64) -> Result<bool> {
    for (i, part) in parts.iter().enumerate() {
        if apart(under, part)? {
            continue;
        }
        let of_floor = found.iter().any(|(floor, _)| floor.part == i);
        let held = if of_floor { floor_reaches(under, part, up)? } else { holds_room(under, part, tol)? };
        if held {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a stretch of `hole` with the points `foot` along its bottom lies between two of the floors `found`, not beside
/// one alone. (Told half way up the hole, clear of the floors themselves.)
fn between(foot: &[[f64; 3]], found: &[(Floor, Body)], hole: &Hole) -> Result<bool> {
    let mut sides = 0;
    for (_, over) in found {
        for p in foot {
            let up = affine::parallelogram_point(*p, hole.up, [0.0; 3], f64::midpoint(0.0, hole.thickness), 0.0);
            if over.classify_point(v3(up))? != PointClass::Outside {
                sides += 1;
                break;
            }
        }
    }
    Ok(sides > 1)
}

impl Floors {
    /// The weld in the hole of `top` these floors were read for, in `style`: its depth and its face on each piece, and
    /// what goes down to the lower floors.
    ///
    /// # Errors
    /// As [`super::plug_weld`]'s, but for the floor's.
    pub(crate) fn fill(&self, top: &Body, style: &PlugStyle) -> Result<Vec<Body>> {
        let tol = profiles::zone_tolerance()?;
        let mut bodies = Vec::new();
        for piece in &self.pieces {
            let mut body = filled(top, &self.hole, style, tol, |_| Ok(piece.clone()))?;
            for part in &self.raised {
                if !apart(&body, part)? {
                    body = boolean(&body, part, BoolOp::Cut)?.ok_or(PlugRefusal::NotClosed)?;
                }
            }
            bodies.push(body);
        }
        for down in &self.down {
            for lump in down.lumps()? {
                let mut joined = None;
                for (k, body) in bodies.iter().enumerate() {
                    if let Some(one) = boolean(body, &lump, BoolOp::Union)?.filter(|one| one.material_region_count() == 1) {
                        joined = Some((k, one));
                        break;
                    }
                }
                let (k, one) = joined.ok_or(PlugRefusal::NotClosed)?;
                bodies[k] = one;
            }
        }
        Ok(bodies)
    }
}

/// The nearest floor under `left`, what is left of `hole`, but for those `tried`: what a line down from it meets
/// first of all `parts`, from `lift` over the hole's bottom. A part's floor is its highest: a step down in it is none,
/// as for a part alone (W130).
fn next_floor(left: &Body, hole: &Hole, lift: f64, parts: &[&Body], tried: &[Floor], reach: f64, tol: f64) -> Result<Option<Floor>> {
    let mut best: Option<Floor> = None;
    let mut seen = vec![false; parts.len()];
    // (then over the parts none of those points saw)
    for narrow in [false, true] {
        let points = if narrow { points_over(left, hole, lift, parts, &seen, reach, tol)? } else { points_at_foot(left, hole, lift, tol)? };
        for p in points {
            let mut met: Vec<Floor> = Vec::new();
            for (part, b) in parts.iter().enumerate().filter(|(_, b)| !b.is_mesh()) {
                let mut hits = hits_below(b, p, hole.up, tol)?;
                for hit in &mut hits {
                    hit.distance = (hit.distance - lift).max(0.0);
                }
                let Some(first) = hits.first().map(|h| h.distance) else { continue };
                seen[part] = true;
                // (at an edge its two faces are met at one point)
                met.extend(hits.iter().take_while(|h| h.distance <= first + tol).map(|h| Floor { part, face: h.face, gap: h.distance }));
            }
            let least = met.iter().map(|f| f.gap).fold(reach, f64::min);
            for floor in met {
                let known = |t: &Floor| t.part == floor.part && (t.face == floor.face || (t.gap - floor.gap).abs() > tol);
                if floor.gap <= least + tol
                    && best.as_ref().is_none_or(|b| floor.gap < b.gap)
                    && !tried.iter().any(known)
                    && looks_up(parts[floor.part], floor.face, hole)?
                {
                    best = Some(floor);
                }
            }
        }
    }
    Ok(best)
}

/// Points as [`points_at_foot`]'s of `left`, over those of `parts` not `seen` from there that lie within `reach` under it: a part
/// narrower than those points lie apart, a bar across a slot beside another part (W130). One inside each face, square to the
/// hole, of what the room under `left` holds of the part. A part the kernel cannot cut with that room gives none.
fn points_over(left: &Body, hole: &Hole, lift: f64, parts: &[&Body], seen: &[bool], reach: f64, tol: f64) -> Result<Vec<[f64; 3]>> {
    let mut points: Vec<[f64; 3]> = Vec::new();
    if seen.iter().zip(parts).all(|(seen, b)| *seen || b.is_mesh()) {
        return Ok(points);
    }
    for f in 0..left.face_count() {
        if left.face_square_level(f, v3(hole.up), v3(hole.at))?.is_none_or(|l| (l.level - lift).abs() > tol.max(l.tolerance)) {
            continue;
        }
        let Some(rim) = face_loops(left, f).into_iter().next() else { continue };
        let room = profiles::extrude_curves(&curves(left, &rim)?, hole.up.map(|v| -v), reach + lift, true)?;
        for (b, _) in parts.iter().zip(seen).filter(|(b, seen)| !**seen && !b.is_mesh()) {
            if apart(&room, b)? {
                continue;
            }
            let Ok(Some(held)) = boolean(&room, b, BoolOp::Intersect) else { continue };
            for g in 0..held.face_count() {
                if held.face_square_level(g, v3(hole.up), v3(hole.at))?.is_none() {
                    continue;
                }
                let Some(q) = inner_point(&held, g) else { continue };
                let up_by = |to: f64| affine::parallelogram_point(q, hole.up, [0.0; 3], to - affine::distance_along(hole.at, hole.up, q), 0.0);
                // (asked half way up the hole, as in [`between`]: `left` may have holes of its own)
                if left.classify_point(v3(up_by(f64::midpoint(0.0, hole.thickness))))? != PointClass::Outside {
                    points.push(up_by(lift));
                }
            }
        }
    }
    Ok(points)
}

/// Whether face `face` of `b` is flat, square to `hole` and looks up at it.
fn looks_up(b: &Body, face: usize, hole: &Hole) -> Result<bool> {
    let up = b.face_plane_normal(face)?.is_some_and(|n| affine::distance_along([0.0; 3], hole.up, n.value) > 0.0);
    Ok(up && b.face_square_level(face, v3(hole.up), v3(hole.at))?.is_some())
}

/// Points of `body`, a piece of `hole`, `lift` over the hole's bottom: along the edges there, and one inside each face.
fn points_at_foot(body: &Body, hole: &Hole, lift: f64, tol: f64) -> Result<Vec<[f64; 3]>> {
    let mut points: Vec<[f64; 3]> = Vec::new();
    for f in 0..body.face_count() {
        if body.face_square_level(f, v3(hole.up), v3(hole.at))?.is_none_or(|l| (l.level - lift).abs() > tol.max(l.tolerance)) {
            continue;
        }
        points.extend(inner_point(body, f));
        for e in face_loops(body, f).concat() {
            for k in 0..8 {
                points.push(datum::point_along_edge(body, e, f64::from(k) / 8.0)?.0.into());
            }
        }
    }
    Ok(points)
}

/// All that stands straight over record face `face` of `b`, `height` up from it, but over the holes in it that lie
/// under `whole`.
fn over_face(b: &Body, face: usize, up: [f64; 3], height: f64, whole: &Body) -> Result<Body> {
    let mut over: Option<Body> = None;
    for edges in face_loops(b, face) {
        let prism = profiles::extrude_curves(&curves(b, &edges)?, up, height, true)?;
        over = Some(match over {
            None => prism,
            Some(kept) if apart(whole, &prism)? => kept,
            Some(kept) => boolean(&kept, &prism, BoolOp::Cut)?.ok_or(PlugRefusal::FloorShort { face })?,
        });
    }
    over.ok_or(PlugRefusal::FloorNotFlat { face })
}
