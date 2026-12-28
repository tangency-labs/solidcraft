//! A fillet picked by the round side of a standing part (W372): a rod's or a tube's, straight or leaning, a
//! cone's, a ball's. One click there means the bead round its foot, wherever on the side it is, so the pick
//! is read as every edge of that foot, and everything asked of the weld reads it as it reads those edges
//! picked. Read from the point clicked, a side leaning over its foot named no joint, nor did a click far up,
//! and two bosses' sides read as the two faces of one joint across the space between them.

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{
    BuiltWeld, NEIGHBOUR_REACH, OFF_JOINT, Picked, TOUCH, WeldNotice, arr, box_beyond, boxes_beyond, distance_within, dot, faces_meet, on_face,
    picked, picked_as_saved, to_segment, vadd, vscale, vsub,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::DEFAULT_REACH_MM;

/// The cosine from which two faces lie flat against each other and make no corner, as
/// [`super::joint_face`] has it.
const FLAT_AGAINST: f64 = 0.9;

/// One edge of a round side's foot.
struct FootEdge {
    index: usize,
    /// a point of it in the corner, the nearest to the click that is
    at: [f64; 3],
    /// how far that is from the click
    far: f64,
    ends: [[f64; 3]; 2],
    /// the part it stands on
    seat: usize,
}

/// The fillet `s` with each round side picked for its foot ([`feet`]) picked by the edges of that foot.
/// `None` where it has none.
pub(crate) fn as_edges(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if s.weld_type != "fillet" {
        return None;
    }
    let read = with_feet(&picked_as_saved(s, "line", parts).ok()?, parts)?;
    let group = s.picks.get("line")?;
    let saved: Vec<&WeldPick> = group.iter().filter(|p| p.point.is_none()).collect();
    let mut picks: Vec<WeldPick> = group.iter().filter(|p| p.point.is_some()).cloned().collect();
    for (from, p) in read {
        let mut pick = WeldPick::clone(saved.get(from)?);
        if p.edge && pick.edge.is_none() {
            (pick.edge, pick.face, pick.index, pick.name, pick.from_edges) = (p.at, None, Some(p.index), None, None);
        }
        picks.push(pick);
    }
    let mut by_edges = s.clone();
    by_edges.picks.insert("line".to_owned(), picks);
    Some(by_edges)
}

/// The picks `line` of a fillet, each round side picked for its foot as the edges of that foot.
pub(super) fn by_feet(line: Vec<Picked>, parts: &[(&str, &Body)]) -> Vec<Picked> {
    match with_feet(&line, parts) {
        Some(read) => read.into_iter().map(|(_, p)| p).collect(),
        None => line,
    }
}

/// [`by_feet`], each pick with the place in `line` of the one it comes from; `None` where no pick changes.
fn with_feet(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<(usize, Picked)>> {
    let mut out: Vec<(usize, Picked)> = Vec::with_capacity(line.len());
    let mut changed = false;
    for (i, p) in line.iter().enumerate() {
        let foot = if !p.edge && alone(i, p, line, parts) { feet(p, parts) } else { Vec::new() };
        if foot.is_empty() {
            out.push((i, *p));
            continue;
        }
        changed = true;
        for edge in foot {
            // (an edge of the foot picked as well, or the same side clicked twice)
            let same = |o: &Picked| o.edge && (o.part, o.index) == (edge.part, edge.index);
            if !line.iter().any(same) && !out.iter().any(|(_, o)| same(o)) {
                out.push((i, edge));
            }
        }
    }
    changed.then_some(out)
}

/// Whether the round face `p`, pick `i` of `line`, makes no joint with another face picked: none on a part
/// that comes near its own (the plate it stands on, a bar it crosses), none it meets in a corner of its own
/// part. False for a flat face.
fn alone(i: usize, p: &Picked, line: &[Picked], parts: &[(&str, &Body)]) -> bool {
    parts[p.part].1.planar_face(p.index).is_none()
        && line.iter().enumerate().filter(|&(j, q)| j != i && !q.edge).all(|(_, q)| {
            if q.part != p.part {
                return boxes_beyond(parts[p.part].1, parts[q.part].1, DEFAULT_REACH_MM);
            }
            p.at.zip(q.at).is_none_or(|(a, b)| faces_meet((p, a), (q, b), parts).is_none())
        })
}

/// The edges a round side clicked at `p` stands on another part with, the one nearest the click first and
/// those that run on from it (a coped tube's foot is several edges; a spacer's far end is another joint).
/// None for a flat face, a side with no foot, or a click nearer another part that touches this one (a bar
/// crossing it, a gusset beside it), which is then the joint meant.
pub(super) fn feet(p: &Picked, parts: &[(&str, &Body)]) -> Vec<Picked> {
    let body = parts[p.part].1;
    let Some(at) = p.at.filter(|_| !p.edge && !body.is_mesh() && body.planar_face(p.index).is_none()) else { return Vec::new() };
    let far = |q: [f64; 3]| to_segment(at, [q, q]);
    let mut left: Vec<FootEdge> = Vec::new();
    for (index, (faces, points)) in body.edge_faces_and_points().iter().enumerate() {
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else { continue };
        // (nor the seam up a solid's round side, the one edge with that face on both sides: a rod's crosses the
        // top of a plate it goes on through)
        if !faces.contains(&(p.index as u32)) || (faces.len() < 2 && !body.is_surface()) {
            continue;
        }
        let ends = [arr(first), arr(last)];
        // (not its ends: a seam up the side ends on the foot too)
        let inner: Vec<[f64; 3]> = if points.len() > 2 {
            points[1..points.len() - 1].iter().map(|&v| arr(v)).collect()
        } else {
            vec![vscale(vadd(ends[0], ends[1]), 0.5)]
        };
        // the nearest point, else others along the edge: at one place a cope may lie flat on its run
        let near = inner.iter().copied().min_by(|&a, &b| far(a).total_cmp(&far(b)));
        let along = [1, 2, 3].map(|k| inner.get(k * inner.len() / 4).copied());
        let corner = std::iter::once(near).chain(along).flatten().find_map(|q| Some((q, seat(p, q, parts)?.0)));
        if let Some((q, seat)) = corner {
            left.push(FootEdge { index, at: q, far: far(q), ends, seat });
        }
    }
    let Some(nearest) = (0..left.len()).min_by(|&a, &b| left[a].far.total_cmp(&left[b].far)) else { return Vec::new() };
    let mut foot = vec![left.swap_remove(nearest)];
    let touch = |a: &FootEdge, b: &FootEdge| a.ends.iter().any(|&u| b.ends.iter().any(|&v| to_segment(u, [v, v]) <= TOUCH));
    while let Some(next) = left.iter().position(|edge| foot.iter().any(|f| touch(edge, f))) {
        foot.push(left.swap_remove(next));
    }
    let reach = foot[0].far.min(NEIGHBOUR_REACH);
    let another = parts.iter().enumerate().any(|(o, (_, other))| {
        o != p.part && !foot.iter().any(|f| f.seat == o) && !boxes_beyond(body, other, TOUCH) && distance_within(other, at, NEIGHBOUR_REACH) < reach
    });
    if another {
        return Vec::new();
    }
    foot.into_iter().map(|f| Picked { part: p.part, index: f.index, at: Some(f.at), edge: true }).collect()
}

/// Whether `built`, laid where the curved builder refused the fillet `s`, leaves out edges of a foot that all
/// stand in a corner, on a ball, a cone or another face that builder does not take: a piece of the bead
/// asked for, told as if the rest were no joint (B44-8, B44-U5).
pub(super) fn left_out_on_a_curved_seat(s: &WeldSettings, parts: &[(&str, &Body)], built: &BuiltWeld) -> bool {
    if !built.notices.iter().any(|n| matches!(n, WeldNotice::PicksSkipped { .. })) {
        return false;
    }
    let under = |p: &Picked| -> Option<(usize, usize)> {
        let edges = parts[p.part].1.edge_faces_and_points();
        let (faces, _) = edges.get(p.index).filter(|_| p.edge)?;
        let at = p.at?;
        faces.iter().find_map(|&f| seat(&Picked { index: f as usize, edge: false, ..*p }, at, parts))
    };
    let Ok(line) = picked(s, "line", parts) else { return false };
    let Some(seats) = line.iter().map(under).collect::<Option<Vec<_>>>() else { return false };
    let read = |&(part, face): &(usize, usize)| {
        matches!(face_surface(parts[part].1, face), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }))
    };
    !seats.iter().all(read)
}

/// The part and its face that the face picked as `p` stands on at `q`, a point of one of its edges: a face of it there
/// makes a corner with that face, both running on past `q` on the open side (not a rod's end flush with the
/// plate it goes through, nor two rods end to end).
pub(super) fn seat(p: &Picked, q: [f64; 3], parts: &[(&str, &Body)]) -> Option<(usize, usize)> {
    let body = parts[p.part].1;
    let (_, n) = on_face(body, p.index, q, TOUCH)?;
    let runs_on = |body: &Body, face: usize, way: [f64; 3]| {
        on_face(body, face, vadd(q, vscale(way, OFF_JOINT)), 2.0 * OFF_JOINT).is_some_and(|(v, _)| dot(vsub(v, q), way) > TOUCH)
    };
    parts.iter().enumerate().filter(|(o, (_, other))| *o != p.part && !box_beyond(other, q, TOUCH)).find_map(|(o, (_, other))| {
        let under = other.faces_within(q.into(), TOUCH).ok()?;
        let corner = |f: usize| {
            on_face(other, f, q, TOUCH).is_some_and(|(_, m)| dot(n, m).abs() <= FLAT_AGAINST && runs_on(body, p.index, m) && runs_on(other, f, n))
        };
        under.into_iter().map(|(f, _)| f).find(|&f| corner(f)).map(|f| (o, f))
    })
}
