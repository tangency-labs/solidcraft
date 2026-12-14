//! The section lines of an `Intersect` link on a cone or cylinder face, told apart by what they run between.
//!
//! A line of a cone or cylinder cut through its axis runs from one neighbouring face to another. A link saves
//! those two neighbours and the side of the axis for each of its lines, so that once the face is in
//! several pieces the same lines can be found on the pieces, at whatever length they have now.
//! Nothing is taken for being near: every saved line has one line of today that could be it, or the
//! link is left as it is.

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{Curve, Link, LinkGeom, LinkKind, LinkSource, SectionLine, Sketch};

use crate::persistent_name::{FaceName, Suffix};
use crate::{ModelBody, ModelState};

/// Most faces of a body, and most lines of a section, read here.
const MAX_FACES: usize = 50_000;
const MAX_LINES: usize = 512;
/// Whether two directions in the sketch from the axis lead to the same side of it.
fn same_side(a: Vec2, b: Vec2) -> bool {
    solidcraft_kernel::points::same_direction([a.x, a.y, 0.0], [b.x, b.y, 0.0])
}

/// How far `p` lies from the sketch's origin along the direction `side`.
fn out_along(side: Vec2, p: Vec2) -> f64 {
    cad_geom::affine::distance_along([0.0; 3], [side.x, side.y, 0.0], [p.x, p.y, 0.0])
}

/// A line of today's section.
#[derive(Clone, Debug)]
pub(crate) struct Line {
    /// The ends in the sketch, in the kernel's order: see its axial section lines.
    pub ends: [Vec2; 2],
    /// The unit direction in the sketch from the axis out to the line.
    pub side: Vec2,
    /// The body's edges at each end.
    pub edges: [Vec<usize>; 2],
    /// The faces the line lies on.
    pub on: Vec<u32>,
    pub on_cylinder: bool,
}

/// The neighbour at one end of a line: its name without a piece part, when that name is proven.
pub(crate) type Neighbour = Option<String>;

/// Without its trailing piece and number parts: the face a piece was cut from.
fn whole(name: &str) -> Option<FaceName> {
    let mut face = FaceName::parse(name).ok()?;
    while matches!(face.suffixes.last(), Some(Suffix::Piece(_) | Suffix::Numbered(_))) {
        face.suffixes.pop();
    }
    Some(face)
}

/// The name a neighbour is saved by: its own without a piece part, from exact history only.
fn neighbour_name(name: &str, verified: bool) -> Neighbour {
    if !verified {
        return None;
    }
    let mut face = FaceName::parse(name).ok()?;
    while matches!(face.suffixes.last(), Some(Suffix::Piece(_))) {
        face.suffixes.pop();
    }
    Some(face.to_string())
}

/// Each line of the sections of the cone or cylinder faces `faces` of `body`. `None` when one of them has no
/// section of lines.
fn face_lines(body: &ModelBody, plane: &Plane, faces: &[u32]) -> Option<Vec<Line>> {
    let local = |[x, y, z]: [f64; 3]| plane.to_local(Vec3::new(x, y, z));
    let origin = local([0.0; 3]);
    let mut lines = Vec::new();
    for &face in faces {
        let section = solidcraft_kernel::axial_section_lines(&body.body, face as usize, plane).ok()??;
        if lines.len() + section.len() > MAX_LINES {
            return None;
        }
        lines.extend(section.into_iter().map(|line| {
            let [inner, outer] = line.ends;
            let side = local(line.outward) - origin;
            Line { ends: [local(inner), local(outer)], side, edges: line.edges, on: vec![face], on_cylinder: line.on_cylinder }
        }));
    }
    Some(lines)
}

/// Joins two lines that meet at an edge between two of `faces`, the pieces of one face, into one.
/// `pair` gives an edge's two faces. `None` when more than one line could go on from an end.
pub(crate) fn join_lines(mut lines: Vec<Line>, faces: &[u32], pair: impl Fn(usize) -> Option<[u32; 2]>) -> Option<Vec<Line>> {
    let between_pieces = |edges: &[usize]| match edges {
        [edge] => pair(*edge).filter(|[a, b]| a != b && faces.contains(a) && faces.contains(b)).map(|_| *edge),
        _ => None,
    };
    loop {
        let next = lines.iter().enumerate().find_map(|(i, line)| Some((i, between_pieces(&line.edges[1])?)));
        let Some((first, edge)) = next else { return Some(lines) };
        let line = lines.get(first)?;
        let mut goes_on = lines.iter().enumerate().filter(|(i, other)| *i != first && other.edges[0] == [edge] && same_side(other.side, line.side));
        let (second, _) = goes_on.next()?;
        if goes_on.next().is_some() {
            return None;
        }
        let second_line = lines.get(second)?.clone();
        let joined = lines.get_mut(first)?;
        joined.ends[1] = second_line.ends[1];
        joined.edges[1] = second_line.edges[1].clone();
        joined.on.extend(second_line.on);
        lines.remove(second);
    }
}

/// The neighbour at each end of `line`: the one face across the edges there, leaving out a seam
/// of the line's own face. `None` for an end on a corner of two faces, on no edge, or beside a
/// face whose name proves nothing.
fn neighbours(line: &Line, pair: impl Fn(usize) -> Option<[u32; 2]>, name: impl Fn(u32) -> Neighbour) -> [Neighbour; 2] {
    let at = |edges: &[usize]| {
        let mut beyond = None;
        for &edge in edges {
            let [a, b] = pair(edge)?;
            let other = match (line.on.contains(&a), line.on.contains(&b)) {
                (true, false) => b,
                (false, true) => a,
                (true, true) => continue,
                (false, false) => return None,
            };
            if beyond.is_some_and(|found| found != other) {
                return None;
            }
            beyond = Some(other);
        }
        name(beyond?)
    };
    [at(&line.edges[0]), at(&line.edges[1])]
}

/// The line of `today` that each of `saved` is, in their order: the same neighbour at each end and
/// the same side. An end of unknown neighbour may be any face, so such a line competes and is never
/// taken. `None` unless every saved line has exactly one line that could be it, proven, and no two
/// take the same one.
pub(crate) fn match_lines(saved: &[&SectionLine], today: &[([Neighbour; 2], Vec2)]) -> Option<Vec<usize>> {
    let mut taken = Vec::with_capacity(saved.len());
    for line in saved {
        let mut could = today.iter().enumerate().filter(|(_, ([inner, outer], side))| {
            same_side(*side, line.side)
                && inner.as_ref().is_none_or(|name| *name == line.inner)
                && outer.as_ref().is_none_or(|name| *name == line.outer)
        });
        let (index, ([inner, outer], _)) = could.next()?;
        if could.next().is_some() || inner.is_none() || outer.is_none() || taken.contains(&index) {
            return None;
        }
        taken.push(index);
    }
    (!taken.is_empty()).then_some(taken)
}

/// The ids and ends of the link's curves. `None` unless all of them are lines.
fn held_lines(sk: &Sketch, link: &str) -> Option<Vec<(String, Vec2, Vec2)>> {
    let curves = sk.link_curves(link);
    if curves.is_empty() || curves.len() > MAX_LINES {
        return None;
    }
    curves
        .into_iter()
        .map(|i| match (sk.curves.get(i), sk.curve_link_geom(i)) {
            (Some(Curve { id, .. }), Some(LinkGeom::Line(a, b))) => Some((id.clone(), a, b)),
            _ => None,
        })
        .collect()
}

/// What to save for each line of the `Intersect` link `link`, just made or picked again, from the
/// face it was picked on: empty when the link is no section of one whole cone or cylinder face in lines, or one
/// of the lines does not run between two proven neighbours.
#[must_use]
pub fn section_lines(st: &ModelState, plane: &Plane, sk: &Sketch, link: &str) -> Vec<SectionLine> {
    captured(st, plane, sk, link).unwrap_or_default()
}

fn captured(st: &ModelState, plane: &Plane, sk: &Sketch, link: &str) -> Option<Vec<SectionLine>> {
    let l = sk.link(link).filter(|l| l.kind == LinkKind::Intersect && l.placement.is_none())?;
    let LinkSource::Face { body, at } = &l.source else { return None };
    let name = l.face_name.as_deref()?;
    // A face that is a piece already has siblings its own name would not count.
    if whole(name)?.to_string() != name {
        return None;
    }
    let target = st.body(body).filter(|b| !b.body.is_mesh() && b.body.face_count() <= MAX_FACES)?;
    let (face, _) = crate::naming::face_on_body(target, name, *at)?;
    let names = crate::naming::names(target);
    // A name worked out from where the faces lie can pass to another face.
    if !names.verified(face) {
        return None;
    }
    let face = u32::try_from(face).ok()?;
    let held = held_lines(sk, link)?;
    let lines = face_lines(target, plane, &[face])?;
    let topology = target.body.topology();
    let between =
        |line: &Line| neighbours(line, |e| topology.edge_face_pair(e), |f| neighbour_name(names.faces.get(f as usize)?, names.verified(f as usize)));
    let today: Vec<([Neighbour; 2], Vec2)> = lines.iter().map(|line| (between(line), line.side)).collect();
    let mut taken = Vec::new();
    held.into_iter()
        .map(|(curve, a, b)| {
            let same = |p: Vec2, q: Vec2| p.dist(q) <= 1e-6 * (1.0 + p.dist(Vec2::new(0.0, 0.0)));
            let mut found = lines.iter().enumerate().filter(|(_, line)| {
                let [p, q] = line.ends;
                (same(p, a) && same(q, b)) || (same(p, b) && same(q, a))
            });
            let (index, line) = found.next()?;
            if found.next().is_some() || taken.contains(&index) {
                return None;
            }
            taken.push(index);
            let [inner, outer] = between(line);
            let saved = SectionLine { curve, inner: inner?, outer: outer?, side: line.side };
            // Two lines of the section between the same faces on the same side cannot be told
            // apart later, whether or not the link holds them both.
            match_lines(&[&saved], &today)?;
            Some(saved)
        })
        .collect()
}

/// The lines of the link `l` on the pieces its face `name` of `body` is in now, in the order of the
/// link's curves and each drawn the way its curve is. `None`, and the link is refused, unless the
/// face is in several pieces and every line is proven one line of them.
pub(crate) fn lines_on_pieces(st: &ModelState, plane: &Plane, sk: &Sketch, l: &Link, name: &str, body: &str) -> Option<Vec<LinkGeom>> {
    if l.kind != LinkKind::Intersect || l.placement.is_some() || l.section_lines.is_empty() {
        return None;
    }
    let target = st.body(body).filter(|b| !b.body.is_mesh() && b.body.face_count() <= MAX_FACES)?;
    let wanted = whole(name)?;
    let names = crate::naming::names(target);
    let pieces: Vec<u32> = (0u32..).zip(names.faces.iter()).filter(|(_, found)| whole(found).as_ref() == Some(&wanted)).map(|(i, _)| i).collect();
    // One unproven face of the same stem may be a piece or not: nothing is read from any.
    if pieces.len() < 2 || !pieces.iter().all(|&piece| names.verified(piece as usize)) {
        return None;
    }
    let held = held_lines(sk, &l.id)?;
    let saved: Vec<&SectionLine> =
        held.iter().map(|(curve, _, _)| l.section_lines.iter().find(|line| line.curve == *curve)).collect::<Option<_>>()?;
    let topology = target.body.topology();
    let pair = |edge| topology.edge_face_pair(edge);
    let found = face_lines(target, plane, &pieces)?;
    // Only a cone's lines are followed onto pieces of their face.
    if found.iter().any(|line| line.on_cylinder) {
        return None;
    }
    let lines = join_lines(found, &pieces, pair)?;
    let today: Vec<([Neighbour; 2], Vec2)> = lines
        .iter()
        .map(|line| (neighbours(line, pair, |f| neighbour_name(names.faces.get(f as usize)?, names.verified(f as usize))), line.side))
        .collect();
    match_lines(&saved, &today)?
        .into_iter()
        .zip(held)
        .zip(saved)
        .map(|((index, (_, a, b)), line)| {
            let [p, q] = lines.get(index)?.ends;
            // Drawn the way the held curve is: from the axis outwards, or back towards it.
            let outwards = out_along(line.side, a) <= out_along(line.side, b);
            Some(if outwards { LinkGeom::Line(p, q) } else { LinkGeom::Line(q, p) })
        })
        .collect()
}

/// Where the ends of the lines of the link `l` went, on its face `face` of `body` now in more
/// lines than the link holds: for each end with a saved neighbour, where it was and the one end
/// of today's lines on the same side, at the same end of its line, beside the same neighbour.
/// `None` in its place when there is no such end or more than one: nothing is taken for being
/// near. Empty when no line was cut, or the link saved no neighbours.
pub(crate) fn cut_ends(st: &ModelState, plane: &Plane, sk: &Sketch, l: &Link, body: &str, face: usize) -> Vec<(Vec2, Option<Vec2>)> {
    found_cut_ends(st, plane, sk, l, body, face).unwrap_or_default()
}

fn found_cut_ends(st: &ModelState, plane: &Plane, sk: &Sketch, l: &Link, body: &str, face: usize) -> Option<Vec<(Vec2, Option<Vec2>)>> {
    if l.kind != LinkKind::Intersect || l.placement.is_some() || l.section_lines.is_empty() {
        return None;
    }
    let target = st.body(body).filter(|b| !b.body.is_mesh() && b.body.face_count() <= MAX_FACES)?;
    let face = u32::try_from(face).ok()?;
    let held = held_lines(sk, &l.id)?;
    let lines = face_lines(target, plane, &[face])?;
    if lines.len() <= held.len() {
        return None;
    }
    let on_cylinder = lines.first()?.on_cylinder;
    let names = crate::naming::names(target);
    let topology = target.body.topology();
    let today: Vec<[Neighbour; 2]> = lines
        .iter()
        .map(|line| neighbours(line, |e| topology.edge_face_pair(e), |f| neighbour_name(names.faces.get(f as usize)?, names.verified(f as usize))))
        .collect();
    let mut ends = Vec::new();
    for (curve, a, b) in held {
        let Some(saved) = l.section_lines.iter().find(|line| line.curve == curve) else { continue };
        // The held curve may be drawn either way round: its inner end first.
        // On a cylinder both are as far from the axis, and the order runs a quarter turn from
        // `side`.
        let along = if on_cylinder { saved.side.perp() } else { saved.side };
        let [p, q] = if out_along(along, a) <= out_along(along, b) { [a, b] } else { [b, a] };
        for (end, was, neighbour) in [(0, p, &saved.inner), (1, q, &saved.outer)] {
            // An end of unknown neighbour may be the same face, so it competes and is never taken.
            let mut could = lines
                .iter()
                .zip(&today)
                .filter(|(line, _)| same_side(line.side, saved.side))
                .filter_map(|(line, between)| Some((line.ends.get(end)?, between.get(end)?)))
                .filter(|(_, name)| name.as_ref().is_none_or(|name| name == neighbour));
            let now = match (could.next(), could.next()) {
                (Some((at, Some(_))), None) => Some(*at),
                _ => None,
            };
            ends.push((was, now));
        }
    }
    Some(ends)
}
