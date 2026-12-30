//! Tangent Chain on a fillet picked by its faces (W385): the standing part's foot edge under the
//! faces, with the edges it runs on into, picked in their place. An edge pick brings those itself
//! (`solidcraft_doc::weld_path::chain_edge_picks`), so both ways of picking weld the same path.

use super::{DEFAULT_REACH_MM, OFF_JOINT, box_beyond, boxes_beyond, distance_within, dot, on_face, vadd, vscale, vsub};
use solidcraft_kernel::{Body, curve_chain_of_edges, edge_middle};
use solidcraft_weld_curved::Cover;

use super::{Picked, TOUCH, arr, fillet_joints, joint_faces, picked};
use crate::weld::{WeldPick, WeldSettings};

/// The face picks of the fillet `s`, Tangent Chain on, swapped for the edges their joints run along,
/// where such an edge runs on smoothly into another. Any other face pick is left as it is: a square
/// corner ends the chain at the joint itself, and faces that touch along no edge (parts a gap
/// apart) name none.
pub fn chain_face_picks(s: &mut WeldSettings, parts: &[(&str, &Body)]) {
    if !s.tangent_chain || s.weld_type != "fillet" || s.stretch.is_some() {
        return;
    }
    let Ok(line) = picked(s, "line", parts) else { return };
    let faces: Vec<Picked> = line.into_iter().filter(|p| !p.edge).collect();
    if faces.is_empty() {
        return;
    }
    let (mut foot, mut led, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    for joint in fillet_joints(&faces, parts).0 {
        // (a joint not read here: every pick stays as clicked)
        let Some((_, on)) = joint_faces(&joint, parts) else { return };
        let on = on.map(|(part, face, _)| (part, face));
        match foot_edges(on, parts).filter(|(part, edges)| runs_on(parts[*part].1, edges)) {
            Some((part, edges)) => {
                foot.extend(edges.into_iter().map(|edge| (part, edge)));
                led.extend(on);
            }
            None => kept.extend(on),
        }
    }
    foot.sort_unstable();
    foot.dedup();
    let edges: Option<Vec<WeldPick>> = foot.into_iter().map(|(part, edge)| edge_pick(parts[part], edge)).collect();
    let Some(edges) = edges.filter(|edges| !edges.is_empty()) else { return };
    let Some(group) = s.picks.get_mut("line") else { return };
    // (a face that names another joint too, one with no chain, stays for that one)
    group.retain(|p| {
        let at = parts.iter().position(|(name, _)| p.body.as_deref() == Some(*name)).zip(p.index);
        p.face.is_none() || at.is_none_or(|at| !led.contains(&at) || kept.contains(&at))
    });
    for edge in edges {
        if !group.iter().any(|p| p.edge.is_some() && p.body == edge.body && p.index == edge.index) {
            group.push(edge);
        }
    }
}

/// Of `chain`, the edge clicked on part `own` and the ones it runs on into, those a fillet can be laid along, each with a
/// place on it that no other part covers: an edge wholly under another part (its hollow counts as the part, as where a
/// bead is cut off) or beside none is left out. The clicked one always stays; with no such place on any of them (across a
/// gap, a part on its own) all do, as they are.
pub fn open_edges(chain: Vec<usize>, own: usize, parts: &[(&str, &Body)]) -> Vec<(usize, Option<[f64; 3]>)> {
    let body = parts.get(own).map(|part| part.1).filter(|_| chain.len() > 1);
    let Some(body) = body else { return chain.into_iter().map(|edge| (edge, None)).collect() };
    let beside = |(i, (_, other)): &(usize, &(&str, &Body))| *i != own && !other.is_mesh() && !boxes_beyond(body, other, DEFAULT_REACH_MM);
    let covers: Vec<Cover> = parts.iter().enumerate().filter(beside).map(|(_, (_, other))| Cover::new(other)).collect();
    let mut read: Vec<_> = chain.into_iter().map(|edge| (edge, open_place(body, edge, &covers))).collect();
    if read.iter().any(|(_, at)| at.is_some()) {
        let clicked = read.first().map(|(edge, _)| *edge);
        read.retain(|(edge, at)| at.is_some() || Some(*edge) == clicked);
    }
    read
}

/// Whether `q` lies in the metal of `body`, not on its skin.
fn in_metal(body: &Body, q: [f64; 3]) -> bool {
    !box_beyond(body, q, 0.0) && matches!(body.classify_point(q.into()), Ok(solidcraft_kernel::PointClass::Inside))
}

/// The place nearest the middle of `edge` of `body` where it is a joint with one of the other parts `covers` and none of them
/// fills the room for a bead, or its middle where it is an inside corner of `body` itself.
/// shortcut: read at 15 places, so an opening shorter than a sixteenth of the edge can be missed; ask for the open stretches
/// when long edges between many ribs are chained.
fn open_place(body: &Body, edge: usize, covers: &[Cover]) -> Option<[f64; 3]> {
    let curve = body.edge_curve(edge)?;
    let [f, g] = body.topology().edge_face_pair(edge)?.map(|face| face as usize);
    let [a, b] = curve.interval();
    let at = |k: i32| curve.point(a + (b - a) * f64::from(k) / 16.0).map(arr);
    let normals = |p: [f64; 3]| Some([on_face(body, f, p, TOUCH)?.1, on_face(body, g, p, TOUCH)?.1]);
    let middle = at(8)?;
    if body.edge_inward(edge, f).is_ok_and(|inward| normals(middle).is_some_and(|[_, n]| dot(inward, n) > 0.1)) {
        return Some(middle);
    }
    let covered = |q: [f64; 3]| covers.iter().any(|cover| in_metal(&cover.body, q) || cover.holds(q.into()));
    let open = |p: &[f64; 3]| {
        let Some([m, n]) = normals(*p) else { return false };
        // off the wall and up from the seat, whichever of the two faces is the wall: the other way lies in the seat
        let way = vscale(vsub(n, m), OFF_JOINT);
        covers.iter().any(|cover| distance_within(&cover.body, *p, DEFAULT_REACH_MM) <= DEFAULT_REACH_MM)
            // (two faces that run on into each other: a round side lying on a flat one)
            && (dot(way, way) < TOUCH * TOUCH || !covered(vadd(*p, way)) || !covered(vsub(*p, way)))
    };
    (0..8).flat_map(|k| [8 - k, 8 + k]).filter_map(at).find(open)
}

/// The edges the joint between two faces (each its part and face) runs along, with their part: of
/// one part, the edges the faces share; of two, the edges of one face lying on the other.
fn foot_edges(on: [(usize, usize); 2], parts: &[(&str, &Body)]) -> Option<(usize, Vec<usize>)> {
    let [a, b] = on;
    [(a, b), (b, a)].into_iter().find_map(|((part, face), (other, seat))| {
        let body = parts[part].1;
        let top = body.topology();
        // (at any of three points: a plate may end under the edge)
        let lies = |edge: usize| {
            body.edge_curve(edge).is_some_and(|curve| {
                let [from, to] = curve.interval();
                [0.25, 0.5, 0.75].into_iter().any(|t| {
                    curve.point(from + (to - from) * t).is_some_and(|p| parts[other].1.point_lies_on_face(seat, p, TOUCH).ok().flatten().is_some())
                })
            })
        };
        let edges: Vec<usize> = (0..top.edge_count())
            .filter(|&edge| {
                let faces = top.edge_faces(edge);
                faces.contains(&face) && if part == other { faces.contains(&seat) } else { lies(edge) }
            })
            .collect();
        (!edges.is_empty()).then_some((part, edges))
    })
}

/// Whether one of `edges` of `body` runs on smoothly into an edge that is not among them.
fn runs_on(body: &Body, edges: &[usize]) -> bool {
    curve_chain_of_edges(body, edges, solidcraft_geom::TANGENT_CHAIN).is_ok_and(|chain| chain.iter().any(|edge| !edges.contains(edge)))
}

fn edge_pick((name, body): (&str, &Body), edge: usize) -> Option<WeldPick> {
    let middle = edge_middle(body, edge).ok().flatten()?;
    Some(WeldPick {
        point: None,
        edge: Some(arr(middle)),
        face: None,
        body: Some(name.to_owned()),
        index: Some(edge),
        name: None,
        from_edges: None,
        source: None,
    })
}
