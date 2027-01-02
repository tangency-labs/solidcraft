//! Which of a fillet's picks lie on one run (B18-U1, B18-U2, B42-U1, B34-U4): a weld and a symbol for each
//! run ([`super::fillet_runs`]). Joints connect where their edges meet, an end on the middle of another
//! included, where they go round one foot, and across a corner cut away between them.

use solidcraft_kernel::lines::line_line_closest;
use solidcraft_kernel::{Body, EdgeCurveKind, Members, PointClass, edges_closest};

use super::one_foot::OnFoot;
use super::{Picked, TOUCH, arr, boxes_beyond, distance_within, dot, faces_meet, vadd, vscale, vsub};
use crate::weld_joints::DEFAULT_REACH_MM;

/// The cosine from which two faces look the same way.
const SAME_WAY: f64 = 0.999;

/// The joint one pick names.
pub(super) struct Joint {
    /// The pick: its part, its face or edge, and whether it is an edge.
    pick: (usize, usize, bool),
    /// The part and the face of the joint's two sides.
    on: [(usize, usize); 2],
    /// The edges (part, edge) the joint runs along, on the foot meant, and the edge picked.
    edges: Vec<(usize, usize)>,
    /// The foot meant, where the joint stands on several.
    foot: Option<OnFoot>,
}

/// The joint each face of `faces` (one weld's picks, `None` for an edge) makes with another of them, where
/// `alone`, the joint it names by itself, is with a face that is not picked: a plate clicked nearer a second web
/// than the one whose side is picked with it (W473). The face it meets, else the one whose own joint it is in (across
/// a gap, over a bend). `None` for a face that keeps the joint it names.
pub(super) fn together(parts: &[(&str, &Body)], faces: &[Option<Picked>], alone: &[Option<[(usize, usize); 2]>]) -> Vec<Option<[(usize, usize); 2]>> {
    let of = |p: &Picked| (p.part, p.index);
    let with = |p: &Picked, own: Option<[(usize, usize); 2]>| {
        let others = || faces.iter().zip(alone).filter_map(|(o, joint)| Some((o.as_ref()?, joint))).filter(|(o, _)| o.part != p.part);
        if own.is_some_and(|on| others().any(|(o, _)| on.contains(&of(o)))) {
            return None;
        }
        let met = others().find(|(o, _)| p.at.zip(o.at).is_some_and(|(a, b)| faces_meet((p, a), (o, b), parts).is_some()));
        if let Some((o, _)) = met {
            let mut on = [of(p), of(o)];
            on.sort_unstable();
            return Some(on);
        }
        others().find_map(|(_, joint)| joint.filter(|on| on.contains(&of(p))))
    };
    faces.iter().zip(alone).map(|(p, own)| with(p.as_ref()?, *own)).collect()
}

/// The joint between the faces `on` that `pick` (its part, its face or edge, an edge) names, on its foot `foot`.
pub(super) fn joint(parts: &[(&str, &Body)], pick: (usize, usize, bool), on: [(usize, usize); 2], foot: Option<OnFoot>) -> Joint {
    let [a, b] = on;
    let mut edges: Vec<(usize, usize)> = if a.0 == b.0 {
        crate::weld_fillet::joint_edges(parts[a.0].1, a.1, b.1).unwrap_or_default().into_iter().map(|(e, _)| (a.0, e)).collect()
    } else {
        [(a, b), (b, a)].into_iter().flat_map(|(x, y)| edges_on(parts, x, y)).collect()
    };
    if let Some(foot) = &foot {
        edges.retain(|&(part, edge)| middle(parts[part].1, edge).is_none_or(|line| foot.holds(line)));
    }
    if pick.2 && !edges.contains(&(pick.0, pick.1)) {
        edges.push((pick.0, pick.1));
    }
    Joint { pick, on, edges, foot }
}

/// The edges of face `x` (its part, its face) that lie on face `y` of another part.
fn edges_on(parts: &[(&str, &Body)], x: (usize, usize), y: (usize, usize)) -> Vec<(usize, usize)> {
    let lies = |p: &solidcraft_kernel::api::Vec3| parts[y.0].1.point_lies_on_face(y.1, *p, TOUCH).ok().flatten().is_some();
    let edges = parts[x.0].1.edge_faces_and_points();
    let on = edges.iter().enumerate().filter(|(_, (faces, points))| faces.contains(&(x.1 as u32)) && !points.is_empty() && points.iter().all(lies));
    on.map(|(e, _)| (x.0, e)).collect()
}

/// Whether joints `a` and `b` are on one run.
pub(super) fn connect(parts: &[(&str, &Body)], a: &Joint, b: &Joint) -> bool {
    // (two feet of one joint, each clicked, are a weld each: his ruling of 19 Dec)
    if a.on == b.on {
        return a.foot.as_ref().zip(b.foot.as_ref()).is_none_or(|(a, b)| a.is(b));
    }
    let one_part = a.pick.0 == b.pick.0;
    // two faces of one part at an angle may name the corner between them, where each alone names another
    // joint (a folded box's walls, SM09 and SM10)
    // shortcut: such faces on two separate feet stay one weld; read the corner's builder if they must split
    if one_part && !a.pick.2 && !b.pick.2 {
        let looks = |j: &Joint| normal(parts[j.pick.0].1, j.pick.1);
        let level = looks(a).zip(looks(b)).is_some_and(|(n, m)| dot(n, m).abs() > SAME_WAY);
        if !level {
            return true;
        }
    }
    // two faces across a gap, no edge of one on the other: by their parts alone
    if a.edges.is_empty() || b.edges.is_empty() {
        // (a plate clicked at two posts over it: two joints)
        let other = |j: &Joint| j.on.iter().map(|f| f.0).find(|&p| p != j.pick.0).unwrap_or(j.pick.0);
        let beside = || !boxes_beyond(parts[other(a)].1, parts[other(b)].1, DEFAULT_REACH_MM);
        return (one_part && beside()) || sides(a, b).any(|(f, x, y)| x.0 == y.0 && x.0 != f.0);
    }
    // (edges of one part across a slit no wider than a weld fills: a folded corner's two walls)
    let reach = if one_part { DEFAULT_REACH_MM } else { TOUCH };
    let met = a.edges.iter().any(|&x| b.edges.iter().any(|&y| meet(parts, x, y, reach)));
    met || one_foot(parts, a, b) || two_sides(parts, a, b) || cut_corner(parts, a, b)
}

/// A corner two faces of one part make with each other, the picks that name it, and its line in pieces.
struct Own {
    joint: Joint,
    picks: Vec<usize>,
    line: Vec<[[f64; 3]; 2]>,
}

/// The picks of one fillet, three or more faces of one part, split into the runs of the corners they make with each
/// other: a box's four inside walls are its four corners, a weld each (his ruling of 19 Dec), each wall in the welds of
/// both its corners (W643). `None` where a pick makes no corner there, or where all the corners are one run.
/// shortcut: with a pick on another part too they stay one weld; read the corners beside the other joints if one asks.
pub(super) fn own_corners(parts: &[(&str, &Body)], picks: &[Picked]) -> Option<Vec<Vec<usize>>> {
    let part = picks.first()?.part;
    if picks.len() < 3 || picks.iter().any(|p| p.edge || p.part != part) {
        return None;
    }
    let drawn = parts[part].1.edge_faces_and_points();
    let mut corners: Vec<Own> = Vec::new();
    let mut named = vec![false; picks.len()];
    for (i, a) in picks.iter().enumerate() {
        for (k, b) in picks.iter().enumerate().skip(i + 1) {
            if a.at.zip(b.at).is_none_or(|(p, q)| faces_meet((a, p), (b, q), parts).is_none()) {
                continue;
            }
            (named[i], named[k]) = (true, true);
            let on = [(part, a.index.min(b.index)), (part, a.index.max(b.index))];
            if let Some(own) = corners.iter_mut().find(|c| c.joint.on == on) {
                own.picks.extend([i, k]);
                continue;
            }
            let joint = joint(parts, (part, a.index, false), on, None);
            let edges = joint.edges.iter().filter_map(|&(_, e)| drawn.get(e));
            let line = edges.flat_map(|(_, points)| points.windows(2)).map(|w| [arr(w[0]), arr(w[1])]).collect();
            corners.push(Own { joint, picks: vec![i, k], line });
        }
    }
    // a folded box's walls stop a gap apart: their corners where the fillet's builder reads them so, never from outside
    // a mitre, as an edge or a butt weld does (the outside walls of such a box stand on a plate)
    let open = if super::folded::names_corners(picks, parts) { super::folded::corners_of_each(picks, parts) } else { Vec::new() };
    for (k, open) in open.into_iter().enumerate() {
        for (_, walls, line) in open {
            let on = walls.map(|wall| (part, wall));
            match corners.iter_mut().find(|c| c.joint.on == on && c.joint.edges.is_empty()) {
                Some(own) => own.picks.push(k),
                None => {
                    let joint = Joint { pick: (part, walls[0], false), on, edges: Vec::new(), foot: None };
                    corners.push(Own { joint, picks: vec![k], line: vec![line] });
                }
            }
        }
    }
    // (the corner nearest one click alone only where that face makes none with another)
    let two = |c: &Own| c.picks.iter().any(|&k| picks[k].index != picks[c.picks[0]].index);
    corners.retain(|c| two(c) || c.picks.iter().any(|&k| !named[k]));
    if (0..picks.len()).any(|k| !corners.iter().any(|c| c.picks.contains(&k))) {
        return None;
    }
    let ends_on = |a: &Own, b: &Own| {
        let near = |q: &[f64; 3]| b.line.iter().any(|&l| super::to_segment(*q, l) <= DEFAULT_REACH_MM);
        a.line.iter().flatten().any(near)
    };
    // (a corner between bends and the seam that runs up from it are one weld, as for an edge or a butt weld: W822)
    let runs_on = |corner: &Own, seam: &Own| {
        let walls = seam.joint.on.map(|(_, face)| face);
        corner.picks.iter().any(|&k| super::corner_fill::runs_up_from(parts, part, walls, Some(&picks[k])))
    };
    // (a bend's end lies on one corner alone: where the sheet is torn it meets its own wall's end too, W219)
    let one_end = |a: &Own, b: &Own| a.picks.iter().any(|k| b.picks.contains(k) && super::corner_fill::names_a_corner(parts, &picks[*k]));
    let one_run = |a: usize, b: usize| {
        let (a, b) = (&corners[a], &corners[b]);
        ends_on(a, b)
            || ends_on(b, a)
            || two_sides(parts, &a.joint, &b.joint)
            || cut_corner(parts, &a.joint, &b.joint)
            || runs_on(a, b)
            || runs_on(b, a)
            || one_end(a, b)
    };
    let runs = grouped(corners.len(), one_run);
    if runs.len() < 2 {
        return None;
    }
    let of_run = |run: Vec<usize>| {
        let taken: std::collections::BTreeSet<usize> = run.into_iter().flat_map(|c| corners[c].picks.iter().copied()).collect();
        taken.into_iter().collect::<Vec<usize>>()
    };
    let mut out: Vec<Vec<usize>> = runs.into_iter().map(of_run).collect();
    out.sort();
    Some(out)
}

/// `0..count` in groups, two together where `joined` says so or others join them; each in the order of its
/// first.
pub(super) fn grouped(count: usize, joined: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    let mut run: Vec<usize> = (0..count).collect();
    for a in 0..count {
        for b in 0..a {
            if run[a] != run[b] && joined(a, b) {
                let (from, to) = (run[a], run[b]);
                run.iter_mut().filter(|r| **r == from).for_each(|r| *r = to);
            }
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for (k, &r) in run.iter().enumerate() {
        match out.iter_mut().find(|(of, _)| *of == r) {
            Some((_, members)) => members.push(k),
            None => out.push((r, vec![k])),
        }
    }
    out.into_iter().map(|(_, members)| members).collect()
}

/// The faces joints `a` and `b` share, each with the other side of `a` and of `b`.
fn sides(a: &Joint, b: &Joint) -> impl Iterator<Item = ((usize, usize), (usize, usize), (usize, usize))> {
    let (a, b) = (a.on, b.on);
    [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().filter(move |&(i, j)| a[i] == b[j]).map(move |(i, j)| (a[i], a[1 - i], b[1 - j]))
}

fn normal(body: &Body, face: usize) -> Option<[f64; 3]> {
    body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

/// The two ends of edge `edge` of `body`.
fn ends(body: &Body, edge: usize) -> Option<[[f64; 3]; 2]> {
    let edges = body.edge_faces_and_points();
    let (_, points) = edges.get(edge)?;
    Some([arr(*points.first()?), arr(*points.last()?)])
}

/// The piece at the middle of edge `edge` of `body` as it is drawn: an arc's lies on it, where its ends' does not.
fn middle(body: &Body, edge: usize) -> Option<[[f64; 3]; 2]> {
    let edges = body.edge_faces_and_points();
    let (_, points) = edges.get(edge)?;
    Some([arr(*points.get(points.len().checked_sub(1)? / 2)?), arr(*points.get(points.len() / 2)?)])
}

/// Whether edges `a` and `b` (each its part, its edge) come within `reach` of each other.
fn meet(parts: &[(&str, &Body)], a: (usize, usize), b: (usize, usize), reach: f64) -> bool {
    if a == b {
        return true;
    }
    let (x, y) = (parts[a.0].1, parts[b.0].1);
    if a.0 != b.0 && boxes_beyond(x, y, reach) {
        return false;
    }
    // (the ends first: two edges along one line have no one closest pair)
    let end_on = |of: &Body, e: usize, to: &Body, f: usize| {
        ends(of, e).is_some_and(|q| q.iter().any(|&q| to.closest_to_point(&[], &[f], q).ok().flatten().is_some_and(|c| c.distance <= reach)))
    };
    end_on(x, a.1, y, b.1)
        || end_on(y, b.1, x, a.1)
        || edges_closest(x, &[a.1], y, Members::Edges(&[b.1])).ok().flatten().is_some_and(|c| c.distance <= reach)
}

/// The faces a joint between two parts stands on: beside each of its edges, the face that is not the
/// joint's own, with that edge's part and the part it stands on.
fn feet(parts: &[(&str, &Body)], j: &Joint) -> Vec<(usize, usize, usize)> {
    let [a, b] = j.on;
    if a.0 == b.0 {
        return Vec::new();
    }
    let foot = |&(part, edge): &(usize, usize)| {
        let (own, other) = if part == a.0 { (a.1, b.0) } else { (b.1, a.0) };
        let pair = parts[part].1.topology().edge_face_pair(edge)?.map(|f| f as usize);
        pair.contains(&own).then_some(())?;
        Some((part, other, pair.into_iter().find(|&f| f != own)?))
    };
    j.edges.iter().filter_map(foot).collect()
}

/// Whether joints `a` and `b` go round one foot: a rib's two sides, a post's walls. A foot of several
/// faces in one plane (a bent sheet's end) is one.
fn one_foot(parts: &[(&str, &Body)], a: &Joint, b: &Joint) -> bool {
    let of_b = feet(parts, b);
    feet(parts, a).iter().any(|x| of_b.iter().any(|y| x.0 == y.0 && x.1 == y.1 && one_face(parts[x.0].1, x.2, y.2)))
}

/// Whether faces `f` and `g` of `body` are one, or flat and joined edge to edge in one plane.
fn one_face(body: &Body, f: usize, g: usize) -> bool {
    if f == g {
        return true;
    }
    let Some(n) = normal(body, f) else { return false };
    let edges = body.edge_faces_and_points();
    let mut found = vec![f];
    let mut next = 0;
    while let Some(&at) = found.get(next) {
        next += 1;
        for (faces, _) in edges.iter().filter(|(faces, _)| faces.contains(&(at as u32))) {
            for h in faces.iter().map(|&h| h as usize) {
                if !found.contains(&h) && normal(body, h).is_some_and(|m| dot(n, m) > SAME_WAY) {
                    found.push(h);
                }
            }
        }
    }
    found.contains(&g)
}

/// Whether joints `a` and `b` of one body are the two sides of one web in it: their webs look opposite
/// ways, what they stand on is level, and there is only metal between them.
fn two_sides(parts: &[(&str, &Body)], a: &Joint, b: &Joint) -> bool {
    let part = a.on[0].0;
    if [a.on[1].0, b.on[0].0, b.on[1].0].iter().any(|&p| p != part) {
        return false;
    }
    let body = parts[part].1;
    let of_b: Vec<usize> = b.edges.iter().map(|e| e.1).collect();
    let across = || {
        let [s, e] = ends(body, a.edges.first()?.1)?;
        let p = vscale(vadd(s, e), 0.5);
        Some((p, body.closest_to_point(&[], &of_b, p).ok().flatten()?.to))
    };
    let Some((p, q)) = across() else { return false };
    [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().any(|(i, j)| {
        let looks = |f: (usize, usize)| normal(body, f.1);
        let (Some(floor), Some(under), Some(web), Some(back)) = (looks(a.on[i]), looks(b.on[j]), looks(a.on[1 - i]), looks(b.on[1 - j])) else {
            return false;
        };
        dot(floor, under) > SAME_WAY && dot(web, back) < -SAME_WAY && dot(floor, vsub(q, p)).abs() <= TOUCH
    }) && matches!(body.classify_point(vscale(vadd(p, q), 0.5).into()), Ok(PointClass::Inside))
}

/// Whether joints `a` and `b` run along one face to a corner cut away between them (a gusset's cope, a
/// slit): their lines cross in that face, at both parts they join it to.
fn cut_corner(parts: &[(&str, &Body)], a: &Joint, b: &Joint) -> bool {
    let line = |j: &Joint| {
        j.edges.iter().find_map(|&(part, edge)| {
            let body = parts[part].1;
            let [s, e] = ends(body, edge).filter(|_| matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line))?;
            Some((s, vsub(e, s)))
        })
    };
    let Some(((p, u), (q, v))) = line(a).zip(line(b)) else { return false };
    let Some((t, s)) = line_line_closest(p, u, q, v) else { return false };
    let (x, y) = (vadd(p, vscale(u, t)), vadd(q, vscale(v, s)));
    let off = vsub(x, y);
    // (at a root radius or a gap, the corner lies a little off them)
    let at = |f: (usize, usize)| distance_within(parts[f.0].1, x, DEFAULT_REACH_MM) <= DEFAULT_REACH_MM;
    dot(off, off).sqrt() <= TOUCH && sides(a, b).any(|(_, f, g)| at(f) && at(g))
}
