//! Where a weld's clicks sit on their parts ([`WeldPick::from_edges`], W660), so that a weld stays at the joint it was
//! clicked at. A click is kept in its part's own frame, which every move and turn of the part carries, and by its
//! distances from the two ends of its edge or two edges of its face, which give the same place on a part that is drawn
//! longer, thicker or elsewhere. It is always followed from where it was made, so a change taken back brings it back.

use cad_geom::about_line::{between_along, carried_round};
use cad_geom::vec_geom::line_point_distance;
use cad_values::Vec3;
use solidcraft_feature_weld::edge_place::{self, FaceEdge};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{BodyDistance, Members, edge_circle, edge_middle, edges_closest, face_edge_indices, faces_closest, point_closest};

use super::halves::bodies_of;
use super::pieces::{CLEAR, on_piece};
use super::{TOUCH, WeldStatus, by_two_edges, face_edge, flat, from_edges_at, locate_on, nearest_on, on_face};
use crate::ModelBody;
use crate::name_lookup::{edge_pieces, locate_edge};
use crate::naming::{edge_names, face_names, vertex_names, vertex_near};
use crate::weld::{FromCircle, FromEdges, WeldPick, WeldSettings};
use crate::weld_build::{clicked_lengths, welded_to};
use crate::weld_joints::DEFAULT_REACH_MM;

fn arr(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// `p` in the frame of `part` that its moves and turns carry. (Not an Align, nor a copy when its original is moved: there the
/// distances from its edges and ends place it, or its circles.)
fn local(part: &ModelBody, p: Vec3) -> Option<[f64; 3]> {
    crate::mat_inverse(&part.support_frame()).map(|back| arr(crate::apply_point(&back, p)))
}

/// `pick` with its point where its part has taken it since it was clicked.
pub(super) fn carried(mut pick: WeldPick, parts: &[&ModelBody]) -> WeldPick {
    // (a pick with no name is found by its point alone)
    let Some(from) = pick.from_edges.as_ref().filter(|_| pick.name.is_some() || pick.point.is_some()) else { return pick };
    let (Some(at), Some(name)) = (from.at, pick.body.as_deref().or(from.part.as_deref())) else { return pick };
    let Some(part) = parts.iter().find(|b| b.name == name) else { return pick };
    let now = arr(crate::apply_point(&part.support_frame(), Vec3::from(at)));
    for p in [&mut pick.point, &mut pick.edge, &mut pick.face].into_iter().flatten() {
        if !edge_place::same_place(now, *p) {
            *p = now;
        }
    }
    pick
}

/// `pick` on the part that its own was joined into since: the one that has its face or edge, by its name, at its place. As it
/// was where its part is still there, or no part has it.
// shortcut: by the place clicked, or where the joined part has taken it since; a part moved after it was welded and only then
// joined is not found, keep its frame with the pick when one asks
pub(super) fn on_joined(mut pick: WeldPick, parts: &[&ModelBody]) -> WeldPick {
    let (Some(was), Some(name), Some(at)) = (pick.body.as_deref(), pick.name.as_deref(), pick.edge.or(pick.face)) else { return pick };
    if parts.iter().any(|b| b.name == was) {
        return pick;
    }
    let on_edge = |b: &ModelBody, edge: usize, p: Vec3| {
        point_closest(p, &b.body, Members::Edges(&[edge])).ok().flatten().is_some_and(|near| near.distance <= TOUCH)
    };
    // (whole, or the piece of it there: the other part may cover some of it. An edge between its own two faces alone: the foot
    // of a stem joined to the plate it was welded to is another edge now, and its joint is gone)
    let has = |b: &ModelBody, p: Vec3| {
        if pick.edge.is_some() {
            let whole = edge_names(b).iter().position(|n| n == name);
            whole.into_iter().chain(edge_pieces(b, name)).any(|edge| on_edge(b, edge, p))
        } else {
            locate_on(b, name, p).is_some_and(|hit| on_face(b, hit.face, p))
                || crate::name_lookup::face_pieces(b, name).into_iter().any(|face| on_face(b, face, p))
        }
    };
    let clicked = pick.from_edges.as_ref().and_then(|from| from.at);
    let there = |b: &&ModelBody| {
        // (another placement of the body that is gone has all of it at the same place of its own, and nothing was joined to it)
        let source = b.definition_name();
        let copy = crate::document::renamed_placement(was, &[(source, source)].into()).is_some();
        let taken = clicked.filter(|_| !copy).map(|at| crate::apply_point(&b.support_frame(), Vec3::from(at)));
        let p = [Some(Vec3::from(at)), taken].into_iter().flatten().find(|&p| !b.body.is_mesh() && has(b, p))?;
        Some((b.name.clone(), arr(p), local(b, p)))
    };
    let Some((part, now, own)) = parts.iter().find_map(there) else { return pick };
    for p in [&mut pick.edge, &mut pick.face].into_iter().flatten() {
        *p = now;
    }
    if let Some(from) = pick.from_edges.as_mut().filter(|from| from.at.is_some()) {
        from.at = own;
    }
    pick.body = Some(part);
    pick
}

/// How long edge `edge` of `part` is, where it is straight.
pub(super) fn edge_length(part: &ModelBody, edge: usize) -> Option<f64> {
    part.body.edge_line(edge).map(|line| line.start.dist(line.end))
}

/// The name of the corner of `part` at `p`.
fn corner_name(part: &ModelBody, p: Vec3) -> Option<String> {
    let (corner, far) = vertex_near(part, p)?;
    vertex_names(part).get(corner).filter(|name| far <= TOUCH && !name.is_empty()).cloned()
}

/// Whether `p` lies on `part`.
pub(super) fn touches(part: &ModelBody, p: Vec3) -> bool {
    within(part, p, TOUCH)
}

/// Whether `p` lies on `part` or no further off it than `reach`.
fn within(part: &ModelBody, p: Vec3, reach: f64) -> bool {
    !part.body.is_mesh() && part.body.exact_bounds().is_ok_and(|c| c.inflated(reach).contains(p)) && part.body.face_and_dist_at(p, reach).is_some()
}

/// The place on edge `edge` of `part` nearest `q`, clear of the ends of a straight one.
fn put_on_edge(part: &ModelBody, edge: usize, q: Vec3) -> Option<Vec3> {
    let to = point_closest(q, &part.body, Members::Edges(&[edge])).ok()??.to;
    let Some(line) = part.body.edge_line(edge) else { return Some(to) };
    let long = line.start.dist(line.end);
    let clear = CLEAR.min(long / 2.0);
    let along = edge_place::distance_in(FaceEdge { origin: arr(line.start), inward: arr(line.direction) }, arr(to));
    Some(line.start + line.direction * along.max(clear).min(long - clear))
}

/// The circles among `edges` of `part` that keep a click at `p`: the nearest one, and the one farthest from that.
fn circles(part: &ModelBody, edges: &[usize], p: Vec3) -> Vec<FromCircle> {
    let names = edge_names(part);
    let read = |&edge: &usize| {
        // (a numbered edge's number changes as the part turns)
        let name = names.get(edge).filter(|name| !name.is_empty() && !name.contains('~'))?;
        let circle = edge_circle(&part.body, edge)?;
        let far = point_closest(p, &part.body, Members::Edges(&[edge])).ok()??.distance;
        let axis = [local(part, circle.center)?, local(part, circle.center + *circle.axis)?];
        Some((far, circle.center, FromCircle { edge: name.clone(), axis }))
    };
    let all: Vec<(f64, Vec3, FromCircle)> = edges.iter().filter_map(read).collect();
    let Some((_, center, near)) = all.iter().min_by(|a, b| a.0.total_cmp(&b.0)) else { return Vec::new() };
    let other = all.iter().map(|(_, c, circle)| (c.dist(*center), circle)).filter(|(off, _)| *off > TOUCH);
    let other = other.max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, circle)| circle);
    [Some(near), other].into_iter().flatten().cloned().collect()
}

/// What keeps a click at `p` on the round edge `edge` of `part`: its own circle, else those of the faces it bounds (the foot
/// of a post cut off at an angle).
fn circles_of_edge(part: &ModelBody, edge: usize, p: Vec3) -> Vec<FromCircle> {
    let own = circles(part, &[edge], p);
    if !own.is_empty() {
        return own;
    }
    let all = part.body.edge_faces_and_points();
    let faces = all.get(edge).map(|(faces, _)| faces.as_slice()).unwrap_or_default();
    let edges: Vec<usize> = faces.iter().flat_map(|&face| face_edge_indices(&part.body, face as usize)).collect();
    circles(part, &edges, p)
}

/// Where the circles `from` keeps have taken a click now at `at`, its part drawn or aligned elsewhere: `None` where they
/// are where they were, or it has none.
pub(super) fn by_circles(part: &ModelBody, from: &FromEdges, at: Vec3) -> Option<Vec3> {
    let frame = part.support_frame();
    let taken = |was: &FromCircle| {
        let hit = locate_edge(part, &was.edge, at).ok().map(|hit| hit.edge);
        let now = edge_circle(&part.body, hit.or_else(|| edge_pieces(part, &was.edge).first().copied())?)?;
        let axis = was.axis.map(|q| crate::apply_point(&frame, Vec3::from(q)));
        Some((carried_round(at, axis, (now.center, *now.axis))?, *now.axis))
    };
    let (near, line) = taken(from.round.first()?)?;
    let to = match from.round.get(1).and_then(taken) {
        // (one of them where it was: a hole beside the click moved or a post drawn longer, not the part)
        Some((far, _)) if edge_place::same_place(arr(far), arr(at)) => return None,
        Some((far, _)) => between_along(at, [near, far], line),
        None => near,
    };
    (!edge_place::same_place(arr(to), arr(at))).then_some(to)
}

/// What keeps the click `pick`, on edge or face `index` of `part`, at its place.
pub(super) fn click(part: &ModelBody, pick: &WeldPick, index: usize, parts: &[&ModelBody]) -> Option<FromEdges> {
    let p = Vec3::from(pick.edge.or(pick.face)?);
    let mut from = if pick.edge.is_some() {
        let along = part.body.edge_line(index).map(|line| {
            let way = FaceEdge { origin: arr(line.start), inward: arr(line.direction) };
            let first = edge_place::distance_in(way, arr(p));
            // (a numbered corner's number changes as the part turns)
            let on = corner_name(part, line.start).filter(|name| !name.contains('~'));
            FromEdges { inward: vec![first, line.start.dist(line.end) - first], on, ..FromEdges::default() }
        });
        let touching: Vec<&&ModelBody> = parts.iter().filter(|b| b.name != part.name && touches(b, p)).collect();
        // (two parts there: the click does not say which)
        let beside = if let [one] = touching[..] { Some(one.name.clone()) } else { None };
        FromEdges { beside, ..along.unwrap_or_else(|| FromEdges { round: circles_of_edge(part, index, p), ..FromEdges::default() }) }
    } else {
        on_a_face(part, index, p)
    };
    from.at = local(part, p);
    Some(from)
}

/// What keeps a click at `p` on face `face` of `part`: two straight edges of it, else its circles.
fn on_a_face(part: &ModelBody, face: usize, p: Vec3) -> FromEdges {
    from_edges_at(part, face, p)
        .unwrap_or_else(|| FromEdges { round: circles(part, &face_edge_indices(&part.body, face), p), ..FromEdges::default() })
}

/// The place on edge `edge` of `part` that `from` keeps, its click moved to `at` with the part: `true` where that
/// place is cut off the edge, and the nearest one left is given.
pub(super) fn along(part: &ModelBody, edge: usize, from: &FromEdges, at: Vec3) -> Option<(Vec3, bool)> {
    let at = by_circles(part, from, at).unwrap_or(at);
    let near = point_closest(at, &part.body, Members::Edges(&[edge])).ok()??;
    let off = near.distance > TOUCH;
    let (Some(line), &[first, last]) = (part.body.edge_line(edge), from.inward.as_slice()) else {
        // a curve: the place of it nearest the click
        let ends = part.body.edge_curve(edge).map(|c| c.interval().map(|t| c.point(t)));
        let [a, b] = ends.unwrap_or_default();
        let open = a.zip(b).is_some_and(|(a, b)| a.dist(b) > TOUCH);
        let at_end = [a, b].into_iter().flatten().any(|end| end.dist(near.to) <= TOUCH);
        return Some((if off { near.to } else { at }, off && open && at_end));
    };
    let long = line.start.dist(line.end);
    let mut ends = [first, last];
    // (a part built again may have the edge the other way round)
    if from.on.is_some() && corner_name(part, line.start) != from.on && corner_name(part, line.end) == from.on {
        ends.reverse();
    }
    let now = edge_place::distance_in(FaceEdge { origin: arr(line.start), inward: arr(line.direction) }, arr(at));
    let to = edge_place::kept_along(ends, now, long);
    let place = |s: f64| line.start + line.direction * s;
    if to < -TOUCH || to > long + TOUCH {
        let clear = CLEAR.min(long / 2.0);
        return Some((place(to.max(clear).min(long - clear)), true));
    }
    let same = (to - now).abs() <= 1e-9 && !off;
    Some((if same { at } else { place(to.max(0.0).min(long)) }, false))
}

/// Where edge (`true`) or face `on` of `part` comes nearest to `b`; `None` where their boxes are further apart than a
/// weld bridges.
fn nearest_to(part: &ModelBody, on: (bool, usize), b: &ModelBody) -> Option<BodyDistance> {
    if !boxes_near(part, b) {
        return None;
    }
    let faces: Vec<usize> = (0..b.body.face_count()).collect();
    let near = match on {
        (true, edge) => edges_closest(&part.body, &[edge], &b.body, Members::Faces(&faces)),
        (false, face) => faces_closest(&part.body, &[face], &b.body, &faces),
    };
    near.ok().flatten()
}

/// Whether the boxes of `a` and `b` are no further apart than a weld bridges.
fn boxes_near(a: &ModelBody, b: &ModelBody) -> bool {
    a.body.exact_bounds().is_ok_and(|a| b.body.exact_bounds().is_ok_and(|b| a.inflated(DEFAULT_REACH_MM).meets(&b)))
}

/// The place on the flat face `face` of `part` clear of its straight edge `edge`, in from the place `p` on that.
pub(super) fn in_from(part: &ModelBody, edge: usize, face: usize, p: Vec3) -> Option<Vec3> {
    face_edge(part, edge, face).map(|side| p + Vec3::from(side.inward) * CLEAR)
}

/// The name of the straight edge that a fillet clicked on the flat face `pick`, one of the picks `line`, runs along: the one of
/// that face on another face picked or on the part the click is welded to, else nearest it, the nearest to the click of several.
/// `None` where the pick has it, and for the face the other part stands on.
// shortcut: asked at the edge's middle and across from the middle of the other part, of one joint a face, and not on a round
// face; ask the builder for its paths when a weld over an opening right there, or a face with two joints, is cut later
fn foot(pick: &WeldPick, line: &[WeldPick], parts: &[&ModelBody]) -> Option<String> {
    let find = |name: Option<&str>| parts.iter().copied().find(|b| Some(b.name.as_str()) == name && !b.body.is_mesh());
    let from = pick.from_edges.as_ref().filter(|from| from.at.is_some() && from.on.is_none())?;
    let (at, face, part) = (Vec3::from(pick.face?), pick.index?, find(pick.body.as_deref())?);
    let picked = line.iter().filter(|p| p.face.is_some()).filter_map(|p| Some((find(p.body.as_deref())?, vec![p.index?])));
    let whole = find(from.beside.as_deref()).map(|b| (b, (0..b.body.face_count()).collect()));
    let to: Vec<(&ModelBody, Vec<usize>)> = picked.chain(whole).filter(|(b, _)| b.name != part.name && boxes_near(part, b)).collect();
    if to.is_empty() || !flat(part, face) {
        return None;
    }
    let names = edge_names(part);
    // how far the edge is from the nearest of them (0: it lies there) and from the click
    let read = |edge: usize| -> Option<(f64, f64, &String)> {
        part.body.edge_line(edge)?;
        let name = names.get(edge).filter(|name| !name.is_empty())?;
        let middle = edge_middle(&part.body, edge).ok()??;
        let off = |(b, faces): &(&ModelBody, Vec<usize>)| -> Option<f64> {
            let across = b.body.exact_bounds().ok().and_then(|c| put_on_edge(part, edge, c.center()));
            let reached = [Some(middle), across].into_iter().flatten().filter_map(|q| {
                let near = point_closest(q, &b.body, Members::Faces(faces)).ok()??;
                let on_it = near.distance <= TOUCH;
                // (not where the other part stands on this very face, or a little off it)
                let stands = near.distance <= DEFAULT_REACH_MM
                    && if on_it { !touches(b, in_from(part, edge, face, q)?) } else { !on_face(part, face, near.to) };
                stands.then_some(if on_it { 0.0 } else { near.distance })
            });
            reached.reduce(f64::min)
        };
        let off = to.iter().filter_map(off).reduce(f64::min)?;
        let far = point_closest(at, &part.body, Members::Edges(&[edge])).ok()??.distance;
        Some((off, far, name))
    };
    let feet = face_edge_indices(&part.body, face).into_iter().filter_map(read);
    feet.min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))).map(|(.., name)| name.clone())
}

/// Keeps with a fillet's face picked alone, in one piece or several, the part it is welded to ([`FromEdges::beside`]);
/// takes it from faces that name their joint together. Each face clicked keeps the edge the weld runs along ([`foot`]).
pub(super) fn keep_partner(settings: &mut WeldSettings, parts: &[&ModelBody]) {
    let fillet = settings.weld_type == "fillet";
    let Some(line) = settings.picks.get_mut("line") else { return };
    let first = line.first().and_then(|p| p.name.clone());
    let alone = fillet && first.is_some() && line.iter().all(|p| p.face.is_some() && p.name == first);
    let bodies: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    for pick in line.iter_mut() {
        let (Some(at), Some(name), Some(index)) = (pick.face, pick.body.as_deref(), pick.index) else { continue };
        let Some(from) = pick.from_edges.as_mut().filter(|from| from.at.is_some()) else { continue };
        if !alone {
            (from.beside, from.away) = (None, None);
        } else if from.beside.is_none()
            && let Some((to, away)) = welded_to(name, (false, index), at, &bodies)
        {
            (from.beside, from.away) = (Some(to), Some(away));
        }
    }
    if !fillet {
        return;
    }
    let picks: &[WeldPick] = line;
    let feet: Vec<Option<String>> = picks.iter().map(|pick| foot(pick, picks, parts)).collect();
    for (pick, foot) in line.iter_mut().zip(feet) {
        if let (Some(from), Some(foot)) = (pick.from_edges.as_mut(), foot) {
            from.on = Some(foot);
        }
    }
}

/// Keeps with each click of a fillet, of tacks, of a butt or an edge weld how long the joint is that it was made at ([`FromEdges::long`]), once.
pub(super) fn keep_length(settings: &mut WeldSettings, parts: &[&ModelBody]) {
    let fresh = |p: &WeldPick| p.from_edges.as_ref().is_some_and(|from| from.at.is_some() && from.long.is_none());
    let clicks = match settings.weld_type.as_str() {
        "fillet" | "tack" | "edge" => "line",
        "butt" => "groove",
        _ => return,
    };
    if !settings.picks.get(clicks).is_some_and(|clicked| clicked.iter().any(fresh)) {
        return;
    }
    let bodies: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let lengths = clicked_lengths(settings, &bodies);
    for (pick, long) in settings.picks.get_mut(clicks).into_iter().flatten().zip(lengths) {
        if fresh(pick)
            && let Some(from) = pick.from_edges.as_mut()
        {
            from.long = long;
        }
    }
}

/// Keeps with `pick`, an edge clicked just now for the group `kind` of a weld of type `weld_type`, the part it is welded to
/// where none touches it at the click ([`click`]): past the end of its joint, or over a gap.
pub(super) fn keep_partner_of_edge(pick: &mut WeldPick, weld_type: &str, kind: &str, parts: &[&ModelBody]) {
    let (Some(at), Some(name), Some(index)) = (pick.edge, pick.body.as_deref(), pick.index) else { return };
    let Some(from) = pick.from_edges.as_mut().filter(|from| from.at.is_some() && from.beside.is_none()) else { return };
    let p = Vec3::from(at);
    let near: Vec<&&ModelBody> = parts.iter().filter(|b| b.name != name && within(b, p, DEFAULT_REACH_MM)).collect();
    // (two parts there: the click does not say which)
    if near.iter().any(|b| touches(b, p)) {
        return;
    }
    match (weld_type, kind) {
        ("fillet", "line") => {
            let bodies: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
            if let Some((to, away)) = welded_to(name, (true, index), at, &bodies) {
                (from.beside, from.away) = (Some(to), Some(away));
            }
        }
        // shortcut: over a gap alone; ask their builders as well when a click past the end of such a joint goes astray
        ("butt", "groove") | ("edge" | "tack", "line") => {
            if let [one] = near[..] {
                from.beside = Some(one.name.clone());
            }
        }
        _ => {}
    }
}

/// Where a click on edge (`true`) or face `on` of `part`, now at `p`, still is at the part it was made at or welded to:
/// `None` where `p` says so itself, or no such part is known.
///
/// # Errors
/// As [`own_joint`].
pub(super) fn own_place(
    part: &ModelBody,
    on: (bool, usize),
    p: Vec3,
    from: Option<&FromEdges>,
    parts: &[&ModelBody],
) -> Result<Option<Vec3>, String> {
    let Some((beside, away)) = from.and_then(|from| Some((from.beside.as_deref()?, from.away))) else { return Ok(None) };
    let Some(away) = away else { return own_joint(part, on, p, beside, parts) };
    let bodies: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let read = welded_to(&part.name, on, arr(p), &bodies);
    if read.as_ref().is_some_and(|(to, _)| to == beside) {
        return Ok(None);
    }
    let own = bodies_of(beside, parts);
    let is_own = |to: &str| own.iter().any(|b| b.name == to);
    // (that part joined into another, or made again under another name: as far from its joint, it is at that joint still)
    if read.as_ref().is_some_and(|(to, far)| is_own(to) || (own.is_empty() && (far - away).abs() <= TOUCH)) {
        return Ok(None);
    }
    let there = own_joint(part, on, p, beside, parts)?;
    // (the builder reads no joint there, or a foot on several parts: it tells what it finds)
    let (Some(there), Some(_)) = (there, read) else { return Ok(None) };
    // (across from the middle of that part, clear of the ends of the joint; across from the place of it nearest the click,
    // where it leans or is round; or where the two touch; and a little up the face, clear of its edge, as a click on it is)
    let middles = own.iter().filter_map(|b| Some(b.body.exact_bounds().ok()?.center()));
    let nearest = own.iter().filter_map(|b| {
        let faces: Vec<usize> = (0..b.body.face_count()).collect();
        Some(point_closest(p, &b.body, Members::Faces(&faces)).ok()??.to)
    });
    let put = |q: Vec3| if on.0 { put_on_edge(part, on.1, q) } else { on_piece(part, on.1, q) };
    let mut places = middles.chain(nearest).chain([there]).filter_map(put);
    let its = |at: &Vec3| welded_to(&part.name, on, arr(*at), &bodies).is_some_and(|(to, _)| is_own(&to));
    Ok(places.find(its).or(Some(there)))
}

/// Of `pieces`, the edges or faces (each with its part among `parts`) that a cut has left of the one `pick` names, those of
/// the joint it was clicked at: near the part it touched there, or near one that lies on against that part (a rathole
/// over a flange's own butt joint). All of them where that part is not known, or where no part is near any, so the builder
/// tells what it finds; none where that joint is gone and another one is left.
pub(super) fn at_own_joint(pieces: &[(usize, usize)], pick: &WeldPick, parts: &[&ModelBody]) -> Vec<(usize, usize)> {
    let from = pick.from_edges.as_ref();
    let (Some(beside), Some(p)) = (from.and_then(|from| from.beside.as_deref()), pick.edge.or(pick.face)) else { return pieces.to_vec() };
    let is_near = |&(part, index): &(usize, usize), b: &ModelBody| {
        let near = parts.get(part).and_then(|part| nearest_to(part, (pick.edge.is_some(), index), b));
        near.is_some_and(|near| near.distance <= DEFAULT_REACH_MM)
    };
    let mut rest = Vec::new();
    for (k, &b) in parts.iter().enumerate() {
        if !pieces.iter().any(|&(part, _)| part == k) && pieces.iter().any(|piece| is_near(piece, b)) {
            rest.push(b);
        }
    }
    if rest.is_empty() {
        return pieces.to_vec();
    }
    // (joined into another part since: the one at the click now)
    let own = bodies_of(beside, parts);
    // (for a click beside its joint, the one the builder reads it as welded to, where that joint is as far from it as its own was)
    let away = from.and_then(|from| from.away);
    let into = away.filter(|_| own.is_empty()).and_then(|away| {
        let bodies: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let edge = pick.edge.is_some();
        let lies = |part: &ModelBody, index: usize| {
            if edge {
                point_closest(Vec3::from(p), &part.body, Members::Edges(&[index])).ok().flatten().is_some_and(|near| near.distance <= TOUCH)
            } else {
                on_face(part, index, Vec3::from(p))
            }
        };
        let (part, index) = pieces.iter().find_map(|&(k, index)| Some((*parts.get(k)?, index)).filter(|&(part, index)| lies(part, index)))?;
        welded_to(&part.name, (edge, index), p, &bodies).filter(|(_, far)| (far - away).abs() <= TOUCH).map(|(to, _)| to)
    });
    let (mut joined, mut rest): (Vec<&ModelBody>, Vec<&ModelBody>) = rest.into_iter().partition(|b| match &into {
        Some(into) => *into == b.name,
        None if own.is_empty() => away.is_none() && within(b, Vec3::from(p), DEFAULT_REACH_MM),
        None => own.iter().any(|o| o.name == b.name),
    });
    let mut next = 0;
    while let Some(&from) = joined.get(next) {
        let every: Vec<usize> = (0..from.body.face_count()).collect();
        let against = |b: &&ModelBody| {
            let faces: Vec<usize> = (0..b.body.face_count()).collect();
            let near = || faces_closest(&from.body, &every, &b.body, &faces).ok().flatten();
            boxes_near(from, b) && near().is_some_and(|near| near.distance <= DEFAULT_REACH_MM)
        };
        let (more, left): (Vec<&ModelBody>, Vec<&ModelBody>) = rest.into_iter().partition(against);
        joined.extend(more);
        rest = left;
        next += 1;
    }
    pieces.iter().copied().filter(|piece| joined.iter().any(|b| is_near(piece, b))).collect()
}

/// Why the weld `pick` is of is lost, where its edge or face is in `pieces` on `part` now and its joint is at none of them
/// ([`at_own_joint`]).
pub(super) fn gone_from_pieces(part: &ModelBody, pieces: &[usize], pick: &WeldPick, parts: &[&ModelBody]) -> Option<String> {
    let beside = pick.from_edges.as_ref()?.beside.as_deref()?;
    let own = parts.iter().position(|b| b.name == part.name)?;
    let pieces: Vec<(usize, usize)> = pieces.iter().map(|&index| (own, index)).collect();
    (!pieces.is_empty() && at_own_joint(&pieces, pick, parts).is_empty()).then(|| joint_gone(part, beside, parts))
}

/// The words for the joint of `part` with `beside` that is no longer there.
fn joint_gone(part: &ModelBody, beside: &str, parts: &[&ModelBody]) -> String {
    if !bodies_of(beside, parts).is_empty() {
        format!("part `{}` no longer meets part `{beside}` where it was welded", part.name)
    } else {
        format!("part `{beside}` is gone")
    }
}

/// Where edge (`true`) or face `on` of `part` still meets the part `beside` that its click, now at `p`, was made at: `None`
/// where it does at `p` itself, and where no other part meets it either, so the builder tells what it finds.
///
/// # Errors
/// The joint is gone and the edge or face has another one: the weld is lost, never laid there instead.
pub(super) fn own_joint(part: &ModelBody, on: (bool, usize), p: Vec3, beside: &str, parts: &[&ModelBody]) -> Result<Option<Vec3>, String> {
    if parts.iter().any(|b| b.name == beside && b.name != part.name && touches(b, p)) {
        return Ok(None);
    }
    let its = bodies_of(beside, parts);
    let (own, others): (Vec<&ModelBody>, Vec<&ModelBody>) =
        parts.iter().copied().filter(|b| b.name != part.name).partition(|b| its.iter().any(|o| o.name == b.name));
    if own.iter().any(|b| touches(b, p)) {
        return Ok(None);
    }
    match own.iter().filter_map(|b| nearest_to(part, on, b)).min_by(|a, b| a.distance.total_cmp(&b.distance)) {
        Some(near) if near.distance <= TOUCH => {
            // (on an edge across from the middle of that part, not at the very end of the joint)
            let mut middles = own.iter().filter(|_| on.0).filter_map(|b| put_on_edge(part, on.1, b.body.exact_bounds().ok()?.center()));
            let on_it = middles.find(|q| own.iter().any(|b| touches(b, *q)));
            return Ok(Some(on_it.unwrap_or(near.from)));
        }
        // a gap a weld may still bridge: at the click, else (the part has slid along as well) where they are nearest
        Some(near) if near.distance <= DEFAULT_REACH_MM => {
            let over = |b: &&ModelBody| {
                let faces: Vec<usize> = (0..b.body.face_count()).collect();
                point_closest(p, &b.body, Members::Faces(&faces)).ok().flatten().is_some_and(|c| c.distance <= near.distance + TOUCH)
            };
            return Ok((!own.iter().any(over)).then_some(near.from));
        }
        _ => {}
    }
    // (joined into another part, or made again under another name)
    if own.is_empty() && others.iter().any(|b| within(b, p, DEFAULT_REACH_MM)) {
        return Ok(None);
    }
    // (over a gap too: the builder bridges it there)
    if !others.iter().any(|b| nearest_to(part, on, b).is_some_and(|near| near.distance <= DEFAULT_REACH_MM)) {
        return Ok(None);
    }
    Err(joint_gone(part, beside, parts))
}

/// Whether `at` lies beside face `face` of `part`, not only above or under it: that place is cut off the face.
pub(super) fn aside(part: &ModelBody, face: usize, at: Vec3) -> bool {
    let Some(to) = nearest_on(part, face, at) else { return false };
    let normal = part.body.face_normal_at(face, to).ok().flatten();
    normal.is_some_and(|n| line_point_distance(to, n, at) > TOUCH)
}

/// A fixed point found again on the part it goes with ([`tie_points`]), already moved with it: the corner it is,
/// else its place on its face; `true` where that is gone, and the nearest place of the part is taken. Any other fixed
/// point stays.
pub(super) fn follow_point(pick: &mut WeldPick, parts: &[&ModelBody]) -> Result<bool, WeldStatus> {
    let (Some(saved), Some(from)) = (pick.point, &pick.from_edges) else { return Ok(false) };
    let Some(name) = from.part.as_deref() else { return Ok(false) };
    let part = parts.iter().find(|b| b.name == name).ok_or_else(|| WeldStatus::Lost(format!("part `{name}` is gone")))?;
    // (a place beside its part has nothing there to be found by)
    let Some(on) = from.on.as_deref() else { return Ok(false) };
    let mut at = Vec3::from(saved);
    // (a corner's name is its faces', with a bar between)
    let corner = on.contains('|');
    let named = vertex_names(part).iter().position(|n| n == on).filter(|_| corner).and_then(|i| part.body.vertex_point(i));
    // (a number in a name changes as the part turns: the corner at the place clicked goes before it. A name without one
    // goes first: the part drawn on by its own length has its other corner there)
    let sure = named.is_some() && !on.contains(['~', '#']);
    if corner && !sure && vertex_near(part, at).is_some_and(|(_, far)| far <= TOUCH) {
        return Ok(false);
    }
    let face = if corner { None } else { locate_on(part, on, at).map(|hit| hit.face) };
    // (kept by two edges of its face, or by its circles, as a click on that face is)
    let kept = face.and_then(|face| by_two_edges(part, &[face], from, at, false).or_else(|| by_circles(part, from, at)));
    if let Some(p) = kept.filter(|p| !edge_place::same_place(arr(*p), saved)) {
        at = p;
    }
    let (to, cut) = match (named, face) {
        (Some(corner), _) => (if edge_place::same_place(arr(corner), saved) { at } else { corner }, false),
        (None, Some(face)) if on_face(part, face, at) => (at, false),
        (None, Some(face)) => (nearest_on(part, face, at).unwrap_or(at), aside(part, face, at)),
        (None, None) => {
            let faces: Vec<usize> = (0..part.body.face_count()).collect();
            match point_closest(at, &part.body, Members::Faces(&faces)) {
                Ok(Some(near)) if near.distance > TOUCH => (near.to, true),
                _ => (at, false),
            }
        }
    };
    pick.point = Some(arr(to));
    Ok(cut)
}

/// The corners of `settings` turned one by one where their parts have them now; how many were cut off. One whose part is
/// gone stays: its weld tells that part.
pub(super) fn follow_corners(settings: &mut WeldSettings, parts: &[&ModelBody]) -> usize {
    let mut cut = 0;
    for (corner, from) in settings.corners_at.iter_mut().zip(&settings.corners_from) {
        let (point, from_edges) = (Some(corner.at), Some(from.clone()));
        let pick = WeldPick { point, edge: None, face: None, body: None, index: None, name: None, from_edges, source: None };
        let mut pick = carried(pick, parts);
        if let (Ok(off), Some(at)) = (follow_point(&mut pick, parts), pick.point) {
            corner.at = at;
            cut += usize::from(off);
        }
    }
    cut
}

/// What ties the point `at` to the first of `parts` it is a corner of, else the first it lies on.
pub(super) fn tied(at: [f64; 3], parts: &[&ModelBody]) -> Option<FromEdges> {
    let at = Vec3::from(at);
    let lies_on = |b: &ModelBody| {
        let (_, face) = b.body.face_and_dist_at(at, TOUCH)?;
        let on = face_names(b).get(face).filter(|name| !name.is_empty()).cloned()?;
        Some((on, on_a_face(b, face, at)))
    };
    let corner = parts.iter().find_map(|b| Some((*b, (corner_name(b, at)?, FromEdges::default()))));
    let (part, (on, by)) = corner.or_else(|| parts.iter().find_map(|b| Some((*b, lies_on(b)?))))?;
    Some(FromEdges { part: Some(part.name.clone()), on: Some(on), at: local(part, at), ..by })
}

/// Ties each fixed point of `settings` clicked just now, and each corner turned on its own, to the part it is a corner
/// of, else the one it lies on, so it goes with that part: a part the weld is picked on first. Not a point its weld
/// has as saved (`had`), nor one that was imported, which is a place in the world. (A tack's or a spot's at a point of a sketch
/// goes with that first: [`super::tie_sketch_points`].)
pub fn tie_points(settings: &mut WeldSettings, had: &[[f64; 3]], parts: &[&ModelBody]) {
    let picked: Vec<String> = settings.picks.values().flatten().filter_map(|p| p.body.clone()).collect();
    let mut order: Vec<&ModelBody> = parts.iter().copied().filter(|b| !b.body.is_mesh()).collect();
    order.sort_by_key(|b| !picked.contains(&b.name));
    for pick in settings.picks.values_mut().flatten().filter(|p| p.from_edges.is_none() && p.source.is_none()) {
        if let Some(p) = pick.point.filter(|p| !had.iter().any(|q| edge_place::same_place(*q, *p))) {
            pick.from_edges = tied(p, &order);
        }
    }
    // (a corner of the path that is on no part, as over a gap: beside the first part picked)
    let beside = |at: [f64; 3]| {
        let part = order.first()?;
        Some(FromEdges { part: Some(part.name.clone()), at: local(part, Vec3::from(at)), ..FromEdges::default() })
    };
    let corners: Option<Vec<FromEdges>> = settings.corners_at.iter().map(|c| tied(c.at, &order).or_else(|| beside(c.at))).collect();
    settings.corners_from = corners.unwrap_or_default();
}
