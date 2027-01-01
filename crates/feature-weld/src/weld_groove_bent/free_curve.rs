//! A butt joint between two flat plates cut along a free curve (a wave, the outline of a template), their square or
//! bevelled ends side by side (W25, Q200). The toe is followed along lines and arcs proved to lie within
//! [`crate::weld_float::FREE_CURVE_TOL`] of it, as a sketched weld's curve is, and the one section is swept along
//! them.
//! shortcut: walls of lines and arcs (square, bevel, V, Y, U, J), the same section all along. The bead ends square to the
//! curve, not along the plates' sides: cut it there if a wide gap that meets a side at a slant comes up.

use cad_geom::beside_arc::nearest_along;
use cad_geom::circle_points::{arc_round, off_chord};
use cad_geom::profile::Seg2Geom;
use cad_values::{Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, PathSeg, affine, edge_circle, edge_path};

use super::{
    BentPick, BentRefusal, GrooveRefusal, JointPart, MARK_HEIGHT, Result, Toe, ToeSection, WeldNote, arr, ends as ends_of, near3, outer_normal,
    reversed, settled, toe_edges, v3,
};
use crate::weld_float::{FREE_CURVE_TOL, lines_and_arcs, moved, sub_path};

/// How many places along the toe the plates are read at, besides its ends.
const STATIONS: usize = 16;

/// Whether the ends of the flat plates `picks` stand side by side along a free curve in the plates' plane, or along arcs
/// that join, about several centres (what is left of such a curve where a bevel is cut along it; not a straight end's two
/// rounded corners).
pub(crate) fn along_free_curve(picks: [&BentPick<'_>; 2]) -> bool {
    let flat = |pick: &BentPick<'_>, f: usize| pick.part.planar_face(f).is_some();
    let free = |part: &Body, e: usize| {
        let curves = |path: &[PathSeg]| path.iter().any(|s| matches!(s, PathSeg::Curve { .. } | PathSeg::Bezier(_)));
        edge_circle(part, e).is_none() && edge_path(part, e).is_ok_and(|path| curves(&path))
    };
    let arcs = |part: &Body, toe: &[(usize, usize)]| {
        let round = toe.iter().filter_map(|&(e, _)| Some((edge_circle(part, e)?.center, part.topology().edge_vertices(e)?)));
        let round: Vec<_> = round.collect();
        round.iter().any(|(c, ends)| round.iter().any(|(d, on)| ends.iter().any(|v| on.contains(v)) && !near3(*c, *d, FREE_CURVE_TOL)))
    };
    picks.iter().all(|pick| matches!(pick.outer, [outer] if flat(pick, *outer)) && pick.faces.iter().any(|&f| !flat(pick, f)))
        && picks
            .into_iter()
            .zip([JointPart::Left, JointPart::Right])
            .any(|(pick, part)| toe_edges(pick, part).is_ok_and(|toe| toe.iter().any(|&(e, _)| free(pick.part, e)) || arcs(pick.part, &toe)))
}

/// The section across the toe of the joint of `picks`, the same all along it, where [`along_free_curve`]; `None`
/// for any other joint. Where one plate ends before the other the weld runs over what both share and says so, as
/// between flat plates (T208), whichever is picked first.
///
/// # Errors
/// [`BentRefusal::ToeNotLineOrArc`] for an edge no lines and arcs were proved to follow;
/// [`BentRefusal::ToeNotOneRun`]; [`BentRefusal::NoSection`] where an end is not straight from side to side, or
/// the plates share no part of the curve; [`BentRefusal::SectionChanges`] where the gap changes; the kernel's errors.
pub(super) fn read(picks: [&BentPick<'_>; 2], zone: f64, tol: f64) -> Result<Option<ToeSection>> {
    let ([left, right], true) = (picks, along_free_curve(picks)) else { return Ok(None) };
    let (Some(&outer), Some(&other_outer)) = (left.outer.first(), right.outer.first()) else { return Ok(None) };
    let up = outer_normal(left, outer)?;
    let reach = [tol + FREE_CURVE_TOL, zone + 2.0 * FREE_CURVE_TOL];
    let (left_walls, right_walls) = (walls_down(left, right.part, up, reach), walls_down(right, left.part, up, reach));
    let (edge, mut run) = toe_run(left, outer, &left_walls, tol)?;
    // (the plates lie on the curve, the run up to this far off it)
    let slack = tol + FREE_CURVE_TOL;
    let no = |part| BentRefusal::NoSection { part, edge };
    let bad = || GrooveRefusal::Invalid("a toe edge that does not evaluate");
    // a place on the toe and the way across the joint there, `across` × `up` along the run
    let frame = |seg: &PathSeg, f: f64| -> Result<([f64; 3], [f64; 3])> {
        let (p, d) = seg.along(f).ok_or_else(bad)?;
        let [across, _] = affine::frame_axes(arr(d), up)?;
        Ok((arr(p), across))
    };
    let point = |(p, across): ([f64; 3], [f64; 3]), x: f64, y: f64| affine::parallelogram_point(p, across, up, x, y);
    let Some(first) = run.first().copied() else { return Err(bad().into()) };
    let at = arr(first.start());
    let ([top, low], [other_top, other_low]) = (levels(left.part, &left_walls, at, up), levels(right.part, &right_walls, at, up));
    let middle = (top.min(other_top) + low.max(other_low)) / 2.0;
    if top.min(other_top) - low.max(other_low) <= tol {
        return Err(no(JointPart::Right));
    }
    // how far each of `points` lies off `walls`
    let off = |part: &Body, walls: &[usize], points: &[[f64; 3]]| -> Result<Vec<f64>> {
        Ok(part.closest_to_points(walls, points)?.into_iter().map(|c| c.map_or(f64::INFINITY, |c| c.distance)).collect())
    };
    let (_, other) = toe_run(right, other_outer, &right_walls, tol)?;
    let mut told = None;
    if let Some((own, theirs)) = beside(&run, &other, tol).zip(beside(&other, &run, tol)) {
        let held = |from: f64, to: f64| sub_path(&run, [from, to]).map_err(|_| no(JointPart::Right));
        let shared = held(own.from, own.to)?;
        let Some(in_it) = shared.get(shared.len() / 2) else { return Err(bad().into()) };
        let gap = off(right.part, &right_walls, &[point(frame(in_it, 0.5)?, 0.0, middle)])?.into_iter().fold(0.0, f64::max);
        // (across a gap from a curve that ends at a slant the other's end lies up to the gap farther on)
        let ([before, after], [their_before, their_after]) = (own.past(gap + slack), theirs.past(gap + slack));
        let (built, more) = (own.long - before - after, their_before + their_after);
        if before + after + more > 0.0 {
            let joint = own.long + more;
            let text = format!("a part ends before the other along the joint: the weld stops there, {built:.2} mm of the joint's {joint:.2} mm");
            told = Some(WeldNote { text, warning: false });
        }
        if before + after > 0.0 {
            run = held(before, own.long - after)?;
        }
    }
    let Some(first) = run.first().copied() else { return Err(bad().into()) };
    // from the first plate to the second
    let start = frame(&first, 0.5)?;
    // (just under the plate's face, where a bevel has not come out that far)
    if left.part.contains(v3(point(start, MARK_HEIGHT, -MARK_HEIGHT / 4.0))) {
        run = turned(run);
    }
    let every = run.len().div_ceil(STATIONS).max(1);
    let places = run.iter().step_by(every).map(|seg| frame(seg, 0.5)).collect::<Result<Vec<_>>>()?;
    let (Some(from), Some(to)) = (run.first(), run.last()) else { return Err(bad().into()) };
    let ends = [frame(from, 0.0)?, frame(to, 1.0)?];
    let gaps = off(right.part, &right_walls, &places.iter().map(|&at| point(at, 0.0, middle)).collect::<Vec<_>>())?;
    let gap = gaps.first().copied().filter(|g| g.is_finite()).ok_or(no(JointPart::Right))?;
    // (ends that touch: none, not the hair the lines and arcs stray from the curve)
    let gap = if gap <= zone + FREE_CURVE_TOL { 0.0 } else { gap };
    if gaps.iter().any(|g| (g - gap).abs() > tol + 2.0 * FREE_CURVE_TOL) {
        return Err(BentRefusal::SectionChanges { edge });
    }
    // both ends stand square, from side to side, all along
    let on = |places: &[([f64; 3], [f64; 3])], x: f64, reach: [f64; 2]| -> Vec<[f64; 3]> {
        places.iter().flat_map(|&at| reach.map(|y| point(at, x, y))).collect()
    };
    let within = |off: Vec<f64>, slack: f64| off.into_iter().all(|d| d <= slack);
    let all: Vec<_> = places.iter().chain(&ends).copied().collect();
    let first_place = places.get(..1).unwrap_or_default();
    let square = within(off(left.part, &left_walls, &on(first_place, 0.0, [0.0, low]))?, slack)
        && within(off(right.part, &right_walls, &on(first_place, gap, [other_top, other_low]))?, slack + FREE_CURVE_TOL);
    if !square {
        // bevelled ends: read at the first place, and the same at every other one
        let Some(&here) = places.first() else { return Err(bad().into()) };
        let own = profile(left.part, &left_walls, here, up, slack)?.ok_or(no(JointPart::Left))?;
        let theirs = profile(right.part, &right_walls, here, up, slack)?.ok_or(no(JointPart::Right))?;
        let over = |places: &[([f64; 3], [f64; 3])], wall: &[Vec2]| -> Vec<[f64; 3]> {
            places.iter().flat_map(|&at| wall.iter().map(move |v| point(at, v.x, v.y))).collect()
        };
        let read = |wall: &[Seg2]| -> Vec<Vec2> { wall.iter().flat_map(|seg| [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| seg.point_at(t))).collect() };
        let (on_own, on_theirs) = (read(&own), read(&theirs));
        for (part, faces, wall) in [(left.part, &left_walls, &on_own), (right.part, &right_walls, &on_theirs)] {
            if !within(off(part, faces, &over(&places, wall))?, slack + FREE_CURVE_TOL) {
                return Err(BentRefusal::SectionChanges { edge });
            }
            // (where the curve meets a plate's side at a slant, short of it or past it by no more than it lies off the toe)
            let across = wall.iter().map(|v| v.x.abs()).fold(0.0, f64::max);
            if !within(off(part, faces, &over(&ends, wall))?, across + slack) {
                return Err(BentRefusal::SectionChanges { edge });
            }
        }
        // the root: nearer than the curve is followed, the two touch
        let theirs_from = on_theirs.iter().map(|v| v.x).fold(f64::INFINITY, f64::min);
        let own_to = on_own.iter().map(|v| v.x).fold(f64::NEG_INFINITY, f64::max);
        let nearest = theirs_from - own_to;
        let hair = if nearest.abs() <= zone + 2.0 * FREE_CURVE_TOL { nearest } else { 0.0 };
        let whole = [own, moved(&theirs, Vec2::new(-hair, 0.0))];
        let walls = settled(whole.clone(), [false; 2], tol).ok_or(no(JointPart::Right))?;
        let toe = run.into_iter().map(|seg| Toe { edge, seg, outer }).collect();
        return Ok(Some(ToeSection { whole, walls, toe, across: ends[0].1, zone, tol, told, smooth: true }));
    }
    if !within(off(left.part, &left_walls, &on(&all, 0.0, [0.0, low]))?, slack) {
        return Err(no(JointPart::Left));
    }
    // (at its ends the curve may meet the plates' sides at a slant: across the gap from there the second plate
    // stops short, or runs on, by no more than the gap. The gap itself was read at a place this far off the curve, and the
    // next place may lie off to the other side)
    if !within(off(right.part, &right_walls, &on(&places, gap, [other_top, other_low]))?, slack + FREE_CURVE_TOL)
        || !within(off(right.part, &right_walls, &on(&ends, gap, [other_top, other_low]))?, gap + slack)
    {
        return Err(no(JointPart::Right));
    }
    let wall = |x: f64, from: f64, to: f64| vec![Seg2::Line { a: Vec2::new(x, from), b: Vec2::new(x, to) }];
    let walls = [wall(0.0, 0.0, low), wall(gap, other_top, other_low)];
    let toe = run.into_iter().map(|seg| Toe { edge, seg, outer }).collect();
    Ok(Some(ToeSection { whole: walls.clone(), walls, toe, across: ends[0].1, zone, tol, told, smooth: true }))
}

/// A groove along a free curve shut at its root (a bevel over a root face that touches): the wall that runs on past the other
/// one's end lies against that plate from there on and is no side of the groove, so it ends there too, at that very point.
/// Square ends, whose toes touch, stay as they are.
pub(super) fn shut_at_root(read: &mut ToeSection) {
    let slack = read.tol + FREE_CURVE_TOL;
    let toe = |wall: &[Seg2]| wall.first().map(|s| ends_of(s).0.x);
    let [left, right] = &read.walls;
    if !read.smooth || toe(left).zip(toe(right)).is_none_or(|(l, r)| (l - r).abs() <= slack) {
        return;
    }
    for [short, long] in [[0, 1], [1, 0]] {
        let Some(root) = read.walls[short].last().map(|s| ends_of(s).1) else { return };
        if let Some(Seg2::Line { a, b }) = read.walls[long].last_mut()
            && cad_geom::section_points::runs_down_past(*a, *b, root, slack)
        {
            *b = root;
        }
    }
}

/// Which stretch of a run lies beside another one, mm along it, and how long the whole is.
struct Beside {
    from: f64,
    to: f64,
    long: f64,
}

impl Beside {
    /// How far the run reaches past the other one at its start and at its end, where that is more than `least`.
    fn past(&self, least: f64) -> [f64; 2] {
        [self.from, self.long - self.to].map(|past| if past > least { past } else { 0.0 })
    }
}

/// The stretch of `run` between the places nearest the ends of `other`; `None` where either closes on itself.
fn beside(run: &[PathSeg], other: &[PathSeg], tol: f64) -> Option<Beside> {
    let ends = |path: &[PathSeg]| Some([path.first()?.start(), path.last()?.end()]).filter(|[a, b]| !near3(*a, *b, tol));
    ends(run)?;
    let [a, b] = ends(other)?.map(|p| nearest_along(run, p));
    let (a, b) = (a?, b?);
    let long = run.iter().map(PathSeg::length).sum::<Option<f64>>()?;
    Some(Beside { from: a.min(b), to: a.max(b), long })
}

/// The groove faces of `pick` with the faces that run on from them smoothly along the plate's end: a curve of
/// several pieces has a wall each.
fn walls(pick: &BentPick<'_>) -> Vec<usize> {
    let on = solidcraft_kernel::tangent_face_chain_of_faces(pick.part, pick.faces, solidcraft_geom::TANGENT_CHAIN);
    let mut walls = pick.faces.to_vec();
    walls.extend(on.unwrap_or_default().into_iter().filter(|f| !pick.faces.contains(f) && !pick.outer.contains(f)));
    walls
}

/// [`walls`] and the walls below them that a click on the plate may not name, as a Y's root face, creased against its bevel:
/// each begins at the level where those above it end and goes on down, no farther from the other plate `other` than there.
/// Not the bevel of the other side, which goes away from it, and no root face that lies against `other`: there is nothing
/// to fill there. `slack`: how far off a level a place may lie, `shut`: how near the plates touch.
fn walls_down(pick: &BentPick<'_>, other: &Body, up: [f64; 3], [slack, shut]: [f64; 2]) -> Vec<usize> {
    let mut walls = walls(pick);
    let edges = pick.part.edge_faces_and_points();
    let from = [0.0; 3];
    loop {
        let [_, low] = levels(pick.part, &walls, from, up);
        let mut below: Vec<usize> = Vec::new();
        for (faces, _) in edges.iter().filter(|(fs, _)| fs.iter().any(|&f| walls.contains(&(f as usize)))) {
            for f in faces.iter().map(|&f| f as usize) {
                if walls.contains(&f) || below.contains(&f) || pick.outer.contains(&f) {
                    continue;
                }
                let [high, deep] = levels(pick.part, &[f], from, up);
                if (high - low).abs() > slack || low - deep <= slack {
                    continue;
                }
                // how near the other plate its edge at that level comes
                let near = |level: f64| {
                    let own = edges.iter().filter(|(fs, _)| fs.iter().any(|&g| g as usize == f)).flat_map(|(_, points)| points.iter().copied());
                    let there: Vec<Vec3> = own.filter(|p| (affine::distance_along(from, up, arr(*p)) - level).abs() <= slack).collect();
                    other.nearest_distances(&there).into_iter().fold(f64::INFINITY, f64::min)
                };
                let (above, under) = (near(high), near(deep));
                if above > shut && under <= above + slack {
                    below.push(f);
                }
            }
        }
        if below.is_empty() {
            return walls;
        }
        walls.extend(below);
    }
}

/// The end `walls` of `part` in the section at the place `at` of the toe, from the plate's face down, as lines and arcs that
/// join: `x` across the joint, `y` along `up`, both from the toe. A wall that keeps its shape along the curve has its
/// nearest place to any point of the section in the section too, so such places give its line or its arc. `None` where a
/// wall is neither, or the walls do not follow one another down.
fn profile(part: &Body, walls: &[usize], at: ([f64; 3], [f64; 3]), up: [f64; 3], slack: f64) -> Result<Option<Vec<Seg2>>> {
    let (toe, across) = at;
    let point = |v: Vec2| affine::parallelogram_point(toe, across, up, v.x, v.y);
    // the walls by their levels: a curve of several pieces has several beside each other
    let mut bands: Vec<([f64; 2], Vec<usize>)> = Vec::new();
    for &face in walls {
        let own @ [high, low] = levels(part, &[face], toe, up);
        match bands.iter_mut().find(|([h, l], _)| (h - high).abs() <= slack && (l - low).abs() <= slack) {
            Some((_, faces)) => faces.push(face),
            None => bands.push((own, vec![face])),
        }
    }
    bands.sort_by(|(a, _), (b, _)| b[0].total_cmp(&a[0]));
    let in_section = |p: [f64; 3]| Vec2::new(affine::distance_along(toe, across, p), affine::distance_along(toe, up, p));
    let lie_on = |faces: &[usize], places: &[Vec2]| -> Result<bool> {
        let places: Vec<[f64; 3]> = places.iter().map(|&v| point(v)).collect();
        Ok(part.closest_to_points(faces, &places)?.iter().all(|c| c.as_ref().is_some_and(|c| c.distance <= 2.0 * slack)))
    };
    let straight = |faces: &[usize], [high, low]: [f64; 2]| -> Result<Option<Seg2>> {
        let from = [high, low].map(|y| point(Vec2::new(0.0, y)));
        let near = part.closest_to_points(faces, &from)?;
        let on = |i: usize| near.get(i).and_then(|c| c.as_ref()).map(|c| in_section(c.to));
        let (Some(p), Some(q)) = (on(0), on(1)) else { return Ok(None) };
        // (too near each other to tell the line by)
        if (p - q).y.abs() < 0.1 * (high - low) {
            return Ok(None);
        }
        let line = |y: f64| cad_geom::section_points::line_at(p, q, y);
        let on_it = [high, (high + low) / 2.0, low].map(line);
        Ok(lie_on(faces, &on_it)?.then_some(Seg2::Line { a: on_it[0], b: on_it[2] }))
    };
    // a round wall (a U's, a J's): the arc from its upper edge to its lower one through the place nearest their middle
    let edges = part.edge_faces_and_points();
    let round = |faces: &[usize], [high, low]: [f64; 2]| -> Result<Option<Seg2>> {
        let end = |y: f64| -> Result<Option<Vec2>> {
            let of_wall = |fs: &[u32]| fs.iter().any(|&f| faces.contains(&(f as usize)));
            let level = |points: &[Vec3]| points.iter().all(|p| (in_section(arr(*p)).y - y).abs() <= slack);
            let rim: Vec<usize> = edges.iter().enumerate().filter(|(_, (fs, points))| of_wall(fs) && level(points)).map(|(e, _)| e).collect();
            if rim.is_empty() {
                return Ok(None);
            }
            Ok(part.closest_to_point(&[], &rim, point(Vec2::new(0.0, y)))?.map(|c| in_section(c.to)))
        };
        let (Some(p), Some(q)) = (end(high)?, end(low)?) else { return Ok(None) };
        let half = Seg2::Line { a: p, b: q }.point_at(0.5);
        let Some(m) = part.closest_to_point(faces, &[], point(half))?.map(|c| in_section(c.to)) else { return Ok(None) };
        let arc = match off_chord(p, q, m) {
            Some(off) if off > 0.0 => arc_round(p, q, m, off),
            Some(off) => arc_round(q, p, m, -off).map(|arc| reversed(&arc)),
            None => None,
        };
        let Some(arc) = arc else { return Ok(None) };
        Ok(lie_on(faces, &[0.1, 0.25, 0.75, 0.9].map(|t| arc.point_at(t)))?.then_some(arc))
    };
    let mut wall: Vec<Seg2> = Vec::with_capacity(bands.len());
    // (a ledge between two walls has no height: it is drawn from the one above to the one below)
    for (levels, faces) in bands.iter().filter(|([high, low], _)| high - low > slack) {
        let seg = match straight(faces, *levels)? {
            Some(line) => line,
            None => match round(faces, *levels)? {
                Some(arc) => arc,
                None => return Ok(None),
            },
        };
        let (from, to) = ends_of(&seg);
        let Some(last) = wall.last().map(|before| ends_of(before).1) else {
            wall.push(seg);
            continue;
        };
        if (last - from).y.abs() > slack {
            return Ok(None);
        }
        if (last - from).x.abs() > 4.0 * slack {
            wall.extend([Seg2::Line { a: last, b: from }, seg]);
        } else if matches!(seg, Seg2::Line { .. }) {
            wall.push(Seg2::Line { a: last, b: to });
        } else if let Some(Seg2::Line { b, .. }) = wall.last_mut() {
            *b = from;
            wall.push(seg);
        } else {
            return Ok(None);
        }
    }
    // (the toe itself, not the hair the lines and arcs stray from the curve)
    if let Some(Seg2::Line { a, .. }) = wall.first_mut()
        && a.x.abs() <= 2.0 * slack
        && a.y.abs() <= slack
    {
        *a = Vec2::new(0.0, 0.0);
    }
    Ok((!wall.is_empty()).then_some(wall))
}

/// The highest and the lowest level of the edges of `faces` along `up`, counted from `at`.
fn levels(part: &Body, faces: &[usize], at: [f64; 3], up: [f64; 3]) -> [f64; 2] {
    let edges = part.edge_faces_and_points();
    let of_faces = edges.iter().filter(|(fs, _)| fs.iter().any(|&f| faces.contains(&(f as usize)))).flat_map(|(_, points)| points);
    let levels = of_faces.map(|p| affine::distance_along(at, up, arr(*p)));
    levels.fold([f64::NEG_INFINITY, f64::INFINITY], |[hi, lo], l| [hi.max(l), lo.min(l)])
}

/// The edges `walls` share with `outer` as lines and arcs from one end to the other, and the first of those edges.
fn toe_run(pick: &BentPick<'_>, outer: usize, walls: &[usize], tol: f64) -> Result<(usize, Vec<PathSeg>)> {
    let rims = pick.part.rim_edges(walls)?;
    let edges: Vec<usize> = pick.part.rim_edges(&[outer])?.into_iter().filter(|e| rims.contains(e)).collect();
    let mut pieces = Vec::with_capacity(edges.len());
    for &edge in &edges {
        let (path, _) = lines_and_arcs(&edge_path(pick.part, edge)?).map_err(|_| BentRefusal::ToeNotLineOrArc { edge })?;
        pieces.push(path);
    }
    let (Some(&edge), Some(mut run)) = (edges.first(), pieces.pop()) else {
        return Err(GrooveRefusal::Invalid("a toe with no edge").into());
    };
    let span = |path: &[PathSeg]| -> Option<[Vec3; 2]> { Some([path.first()?.start(), path.last()?.end()]) };
    while let Some([start, end]) = span(&run) {
        let meets = |path: &Vec<PathSeg>| span(path).is_some_and(|ends| ends.iter().any(|&p| near3(p, start, tol) || near3(p, end, tol)));
        let Some(next) = pieces.iter().position(meets) else { break };
        let next = pieces.swap_remove(next);
        let Some([a, b]) = span(&next) else { continue };
        if near3(a, end, tol) || near3(b, end, tol) {
            run.extend(if near3(a, end, tol) { next } else { turned(next) });
        } else {
            let mut before = if near3(b, start, tol) { next } else { turned(next) };
            before.extend(run);
            run = before;
        }
    }
    if pieces.is_empty() { Ok((edge, run)) } else { Err(BentRefusal::ToeNotOneRun) }
}

/// `path` the other way.
fn turned(path: Vec<PathSeg>) -> Vec<PathSeg> {
    path.into_iter().rev().map(|s| s.reversed()).collect()
}
