//! The section lines of an `Intersect` link on a cone or cylinder face, told apart by what they run between.
//!
//! A line of a cone or cylinder cut through its axis runs from one neighbouring face to another. A link saves
//! those two neighbours and the side of the axis for each of its lines, so that once the face is in
//! several pieces the same lines can be found on the pieces, at whatever length they have now.
//! Nothing is taken for being near: every saved line has one line of today that could be it, or the
//! link is left as it is.

use std::collections::BTreeSet;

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

fn unit(v: Vec2) -> Option<Vec2> {
    let [x, y, _] = solidcraft_kernel::points::unit_direction([v.x, v.y, 0.0])?;
    Some(Vec2::new(x, y))
}

/// Whether the directions `a` and `b` are less than a right angle apart: `a` keeps its sense
/// beside `b`, and not beside `b` turned back as well, which a square one would.
fn under_a_quarter_turn(a: Vec2, b: Vec2) -> bool {
    let keeps = |like: Vec2| solidcraft_kernel::affine::same_sense([a.x, a.y, 0.0], [like.x, like.y, 0.0]) == Some([a.x, a.y, 0.0]);
    keeps(b) && !keeps(-b)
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

/// Whether the neighbours `now` and `was` can be one face: cut from the same face, and not two
/// different ones where both carry a number. One without a number may be any of them made whole.
fn same_neighbour(now: &str, was: &str) -> bool {
    let number = |name: &str| {
        FaceName::parse(name).ok()?.suffixes.iter().rev().find_map(|s| match s {
            Suffix::Numbered(k) => Some(*k),
            _ => None,
        })
    };
    whole(now).is_some_and(|now| Some(now) == whole(was)) && number(now).zip(number(was)).is_none_or(|(now, was)| now == was)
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

/// Whether two points of the sketch are one point of the section, for lines `size` long. Where in
/// the sketch they lie does not widen it.
fn same_point(p: Vec2, q: Vec2, size: f64) -> bool {
    p.dist(q) <= 1e-6 * size
}

/// Joins the lines that meet at a point of an edge between two of `faces`, the pieces of one face:
/// one line on each face of the edge. `pair` gives an edge's two faces. Each line comes in on one
/// face. Every junction is read from the lines as they came, so their order says nothing. `None`
/// when no line goes on from such an end, more than one could, two end where one goes on, or the
/// lines close into a ring.
pub(crate) fn join_lines(lines: Vec<Line>, faces: &[u32], pair: impl Fn(usize) -> Option<[u32; 2]>) -> Option<Vec<Line>> {
    // The two pieces an end lies between: every edge there is between the same two of `faces`. One
    // seam may be held as several edges, and an end on the vertex they share lies on all of them.
    let between_pieces = |edges: &[usize]| {
        let mut found: Option<[u32; 2]> = None;
        for &edge in edges {
            let [a, b] = pair(edge).filter(|[a, b]| a != b && faces.contains(a) && faces.contains(b))?;
            if found.is_some_and(|[x, y]| [x, y] != [a, b] && [x, y] != [b, a]) {
                return None;
            }
            found = found.or(Some([a, b]));
        }
        found
    };
    let mut next: Vec<Option<usize>> = vec![None; lines.len()];
    let mut goes_on_from: Vec<bool> = vec![false; lines.len()];
    for (first, line) in lines.iter().enumerate() {
        let Some([a, b]) = between_pieces(&line.edges[1]) else { continue };
        // One closed edge can be crossed more than once, so the point is compared too; the line that goes
        // on starts on an edge the first ends on, and edges between the same two faces are not one.
        let mut could = lines.iter().enumerate().filter(|(i, other)| {
            let size = line.ends[0].dist(line.ends[1]).min(other.ends[0].dist(other.ends[1]));
            let across = matches!((line.on.as_slice(), other.on.as_slice()), (&[p], &[q]) if [p, q] == [a, b] || [p, q] == [b, a]);
            *i != first
                && across
                && other.edges[0].iter().any(|e| line.edges[1].contains(e))
                && between_pieces(&other.edges[0]).is_some_and(|faces| faces == [a, b] || faces == [b, a])
                && same_point(other.ends[0], line.ends[1], size)
                && same_side(other.side, line.side)
        });
        let (second, _) = could.next()?;
        if could.next().is_some() || std::mem::replace(goes_on_from.get_mut(second)?, true) {
            return None;
        }
        *next.get_mut(first)? = Some(second);
    }
    let mut joined = Vec::with_capacity(lines.len());
    let mut used = 0;
    for (start, line) in lines.iter().enumerate().filter(|(i, _)| goes_on_from.get(*i) == Some(&false)) {
        let mut line = line.clone();
        let mut at = start;
        used += 1;
        while let Some(&Some(i)) = next.get(at) {
            let part = lines.get(i)?;
            line.ends[1] = part.ends[1];
            line.edges[1] = part.edges[1].clone();
            line.on.extend(part.on.iter().copied());
            used += 1;
            at = i;
        }
        joined.push(line);
    }
    // A line not reached from a start is on a ring.
    (used == lines.len()).then_some(joined)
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
    let wanted = whole(name)?;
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
    let beside: BTreeSet<String> = (0..topology.edge_count())
        .filter_map(|e| topology.edge_face_pair(e))
        .filter_map(|[a, b]| match (a == face, b == face) {
            (true, false) => Some(b as usize),
            (false, true) => Some(a as usize),
            _ => None,
        })
        .filter_map(|f| neighbour_name(names.faces.get(f)?, names.verified(f)))
        .collect();
    // The lines of all the pieces of the face, for whether a line was alone on its side.
    let pieces: Vec<u32> = (0u32..).zip(names.faces.iter()).filter(|(_, found)| whole(found).as_ref() == Some(&wanted)).map(|(i, _)| i).collect();
    let of_pieces = pieces
        .iter()
        .all(|&piece| names.verified(piece as usize))
        .then(|| join_lines(face_lines(target, plane, &pieces)?, &pieces, |e| topology.edge_face_pair(e)))
        .flatten();
    let mut taken = Vec::new();
    held.into_iter()
        .map(|(curve, a, b)| {
            let mut found = lines.iter().enumerate().filter(|(_, line)| {
                let [p, q] = line.ends;
                let same = |p, q| same_point(p, q, a.dist(b));
                (same(p, a) && same(q, b)) || (same(p, b) && same(q, a))
            });
            let (index, line) = found.next()?;
            if found.next().is_some() || taken.contains(&index) {
                return None;
            }
            taken.push(index);
            let [inner, outer] = between(line);
            let alone = of_pieces.as_ref().is_some_and(|all| all.iter().filter(|other| same_side(other.side, line.side)).count() == 1);
            let [from, to] = line.ends;
            let toward = unit(to - from)?;
            let saved = SectionLine { curve, inner: inner?, outer: outer?, side: line.side, beside: beside.iter().cloned().collect(), alone, toward };
            // Two lines of the section between the same faces on the same side cannot be told
            // apart later, whether or not the link holds them both.
            match_lines(&[&saved], &today)?;
            Some(saved)
        })
        .collect()
}

/// Whether every line the link saved still has its curve. One that lost it to an update of the
/// model was part of the pick all the same; one the user deleted has no record left.
fn holds_every_saved_line(l: &Link, held: &[(String, Vec2, Vec2)]) -> bool {
    l.section_lines.iter().all(|line| held.iter().any(|(curve, _, _)| *curve == line.curve))
}

/// Whether the face `name` of `body`, saved whole, is in several pieces now.
pub(crate) fn in_pieces(st: &ModelState, name: &str, body: &str) -> bool {
    let Some(target) = st.body(body).filter(|b| !b.body.is_mesh() && b.body.face_count() <= MAX_FACES) else { return false };
    let Some(wanted) = whole(name).filter(|wanted| wanted.to_string() == name) else { return false };
    let names = crate::naming::names(target);
    names.faces.iter().filter(|found| whole(found).as_ref() == Some(&wanted)).count() >= 2
}

/// How a link may follow one piece of a face that is in pieces now.
#[derive(Debug, PartialEq)]
pub(crate) enum Kept {
    /// Every saved line is proven one line of the piece: for each, in the order saved, which.
    Proven(Vec<usize>),
    /// Nothing of the saved lines is on another piece: the link is read from this one as from any
    /// face.
    AsBefore,
    /// Following the piece would leave out a saved line.
    Short,
}

/// Which lines of one piece of a face, `today`, are the lines a link saved, `held` being the curves
/// the link still has. A saved line is proven by the neighbour at each end and its side, or by being
/// the only one saved and the only one here on its side. A line stopped by another face of the
/// section, as a groove does, is still the line: it is followed to where it stops, as it was.
pub(crate) fn kept_lines(saved: &[&SectionLine], held: &[&str], today: &[([Neighbour; 2], Vec2)]) -> Kept {
    // Each curve the link holds is a saved line, and the other way round: only then does a proven
    // piece say which line goes to which curve.
    // Saved ids that repeat are not one line for each curve.
    let distinct = saved.iter().enumerate().all(|(i, line)| saved.iter().take(i).all(|other| other.curve != line.curve));
    let one_each = distinct && saved.len() == held.len() && saved.iter().all(|line| held.contains(&line.curve.as_str()));
    if one_each && let Some(taken) = match_lines(saved, today) {
        return Kept::Proven(taken);
    }
    // A curve the link holds that no line was saved for is read as before; each saved line is
    // proven, so the others are no reason to refuse.
    if !one_each && match_lines(saved, today).is_some() {
        return Kept::AsBefore;
    }
    let saved_on = |side: Vec2| saved.iter().filter(|line| same_side(line.side, side)).count();
    let today_on = |side: Vec2| today.iter().filter(|(_, found)| same_side(*found, side)).count();
    if saved.iter().any(|line| today_on(line.side) < saved_on(line.side)) {
        return Kept::Short;
    }
    if one_each && today.len() == saved.len() && saved.iter().all(|line| saved_on(line.side) == 1 && today_on(line.side) == 1) {
        let taken = saved.iter().filter_map(|line| today.iter().position(|(_, side)| same_side(*side, line.side))).collect();
        return Kept::Proven(taken);
    }
    Kept::AsBefore
}

/// What a link does with the piece its face's name led to.
pub(crate) enum OnePiece {
    /// Read the link from the piece as from any face.
    AsBefore,
    /// Move the link's lines to these, in the order of its curves and each drawn the way its curve
    /// is.
    Proven(Vec<LinkGeom>),
    /// Refuse: a saved line would be left out.
    Short,
}

/// Whether the face `name` of `body` is in pieces now and its piece `face` has every line the link
/// saved, and which of the piece's lines each one is.
pub(crate) fn on_one_piece(st: &ModelState, plane: &Plane, sk: &Sketch, l: &Link, name: &str, body: &str, face: usize) -> OnePiece {
    if l.kind != LinkKind::Intersect || l.placement.is_some() || l.section_lines.is_empty() || !in_pieces(st, name, body) {
        return OnePiece::AsBefore;
    }
    piece_lines(st, plane, sk, l, body, face).unwrap_or(OnePiece::Short)
}

/// [`on_one_piece`] of a face in pieces; `None` when the piece or its siblings cannot be read.
fn piece_lines(st: &ModelState, plane: &Plane, sk: &Sketch, l: &Link, body: &str, face: usize) -> Option<OnePiece> {
    let target = st.body(body)?;
    let face = u32::try_from(face).ok()?;
    let lines = face_lines(target, plane, &[face])?;
    // Curves that are not lines say nothing of which line is which; the sides still do.
    let held = held_lines(sk, &l.id).unwrap_or_default();
    let names = crate::naming::names(target);
    let topology = target.body.topology();
    let today: Vec<([Neighbour; 2], Vec2)> = lines
        .iter()
        .map(|line| {
            let between =
                neighbours(line, |e| topology.edge_face_pair(e), |f| neighbour_name(names.faces.get(f as usize)?, names.verified(f as usize)));
            (between, line.side)
        })
        .collect();
    let saved: Vec<&SectionLine> = l.section_lines.iter().collect();
    let curves: Vec<&str> = held.iter().map(|(curve, _, _)| curve.as_str()).collect();
    Some(match kept_lines(&saved, &curves, &today) {
        Kept::Short => OnePiece::Short,
        Kept::AsBefore => OnePiece::AsBefore,
        Kept::Proven(taken) => OnePiece::Proven(onto_held(&saved, &taken, &held, &lines)?),
    })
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
    // Neighbours saved for a piece do not say which lines of its siblings are its own.
    if wanted.to_string() != name {
        return None;
    }
    let names = crate::naming::names(target);
    let pieces: Vec<u32> = (0u32..).zip(names.faces.iter()).filter(|(_, found)| whole(found).as_ref() == Some(&wanted)).map(|(i, _)| i).collect();
    // One unproven face of the same stem may be a piece or not: nothing is read from any.
    if pieces.len() < 2 || !pieces.iter().all(|&piece| names.verified(piece as usize)) {
        return None;
    }
    let held = held_lines(sk, &l.id)?;
    if !holds_every_saved_line(l, &held) {
        return None;
    }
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
    onto_held(&saved, &match_lines(&saved, &today)?, &held, &lines)
}

/// The geometry of the held curves `held`, in their order: the saved line `saved[k]` is today's
/// `lines[taken[k]]`, and goes to the curve it was saved for, drawn the way that curve is.
pub(crate) fn onto_held(saved: &[&SectionLine], taken: &[usize], held: &[(String, Vec2, Vec2)], lines: &[Line]) -> Option<Vec<LinkGeom>> {
    held.iter()
        .map(|(curve, a, b)| {
            let (line, &index) = saved.iter().zip(taken).find(|(line, _)| line.curve == *curve)?;
            Some(drawn_as(lines.get(index)?, line.side, *a, *b))
        })
        .collect()
}

/// The new line `line`, drawn the way the held curve from `a` to `b` is.
fn drawn_as(line: &Line, side: Vec2, a: Vec2, b: Vec2) -> LinkGeom {
    let [p, q] = line.ends;
    if in_kernel_order(side, line.on_cylinder, a, b) { LinkGeom::Line(p, q) } else { LinkGeom::Line(q, p) }
}

/// Whether `a` then `b` are the ends of a line on the side `side` in the kernel's order: from the
/// axis outwards, or on a cylinder, whose ends are as far from the axis, a quarter turn from
/// `side`.
fn in_kernel_order(side: Vec2, on_cylinder: bool, a: Vec2, b: Vec2) -> bool {
    let along = if on_cylinder { side.perp() } else { side };
    out_along(along, a) <= out_along(along, b)
}

/// The one face the piece `name` of `body` is part of now, when the link saved what its lines run
/// between and the face is whole again.
pub(crate) fn whole_again(st: &ModelState, l: &Link, name: &str, body: &str) -> Option<u32> {
    if l.kind != LinkKind::Intersect || l.placement.is_some() || l.section_lines.is_empty() {
        return None;
    }
    let target = st.body(body).filter(|b| !b.body.is_mesh() && b.body.face_count() <= MAX_FACES)?;
    let wanted = whole(name)?;
    let whole_name = wanted.to_string();
    if whole_name == name {
        return None;
    }
    let names = crate::naming::names(target);
    let mut of_it = (0u32..).zip(names.faces.iter()).filter(|(_, found)| whole(found).as_ref() == Some(&wanted));
    let (face, found) = of_it.next()?;
    (of_it.next().is_none() && *found == whole_name && names.verified(face as usize)).then_some(face)
}

/// A line of today's section as [`merged_line`] reads it: the neighbour at each end, the side and
/// the direction from its first end to its second.
pub(crate) type Merged = ([Neighbour; 2], Vec2, Vec2);

/// The line of `today`, the lines of the face the piece is part of now, that `saved` is. It must
/// have been alone on its side when linked and be the one line there now; keep a neighbour at one
/// end or both, and leave each such end the way it did; and at an end that changed, meet a face
/// that was beside the piece already.
pub(crate) fn merged_line(saved: &SectionLine, today: &[Merged]) -> Option<usize> {
    let mut on_side = today.iter().enumerate().filter(|(_, (_, side, _))| same_side(*side, saved.side));
    let (index, (between, _, toward)) = on_side.next()?;
    if !saved.alone || on_side.next().is_some() {
        return None;
    }
    let same = |now: &Neighbour, was: &str| now.as_deref().is_some_and(|now| same_neighbour(now, was));
    let [first, second] = between;
    let mut kept = [false; 2];
    for (end, was) in [(0, &saved.inner), (1, &saved.outer)] {
        let at = [same(first, was), same(second, was)];
        // At its own end of the line if it is there, else at the other.
        let now = if at.get(end) == Some(&true) {
            end
        } else if at.get(1 - end) == Some(&true) {
            1 - end
        } else {
            continue;
        };
        // The direction along the line from an end turns over between the two ends.
        let way = if now == end { saved.toward } else { -saved.toward };
        if !under_a_quarter_turn(*toward, way) || std::mem::replace(kept.get_mut(now)?, true) {
            return None;
        }
    }
    let changed_beside = between.iter().zip(kept).all(|(now, kept)| kept || saved.beside.iter().any(|was| same(now, was)));
    (kept.contains(&true) && changed_beside).then_some(index)
}

/// The lines of the link `l` on `face`, the whole face its piece is part of now, in the order of
/// the link's curves. `None`, and the link is refused, unless every line is proven
/// ([`merged_line`]) and no two are one line now.
pub(crate) fn merged_lines(st: &ModelState, plane: &Plane, sk: &Sketch, l: &Link, body: &str, face: u32) -> Option<Vec<LinkGeom>> {
    let target = st.body(body)?;
    let held = held_lines(sk, &l.id)?;
    if !holds_every_saved_line(l, &held) {
        return None;
    }
    let lines = face_lines(target, plane, &[face])?;
    let names = crate::naming::names(target);
    let topology = target.body.topology();
    let today: Vec<Merged> = lines
        .iter()
        .map(|line| {
            let between =
                neighbours(line, |e| topology.edge_face_pair(e), |f| neighbour_name(names.faces.get(f as usize)?, names.verified(f as usize)));
            let [from, to] = line.ends;
            (between, line.side, to - from)
        })
        .collect();
    let mut taken = Vec::with_capacity(held.len());
    held.into_iter()
        .map(|(curve, a, b)| {
            let saved = l.section_lines.iter().find(|line| line.curve == curve)?;
            let index = merged_line(saved, &today)?;
            if taken.contains(&index) {
                return None;
            }
            taken.push(index);
            Some(drawn_as(lines.get(index)?, saved.side, a, b))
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
        let [p, q] = if in_kernel_order(saved.side, on_cylinder, a, b) { [a, b] } else { [b, a] };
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
