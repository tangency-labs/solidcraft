use super::{
    BuiltWeld, NEIGHBOUR_REACH, NO_FAR_CORNER_PICK, Picked, SQUARE_FACE, TOUCH, WeldBuildRefusal, WeldNotice, arr, bead_run, distance_within, dot,
    other_side_added, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_joints::DEFAULT_REACH_MM;
use crate::weld_mitre::touching_mitre;
use solidcraft_kernel::{Body, EdgeCurveKind, PointClass};
/// A straight edge between two flat faces: its place in the part's edges, its ends, its unit
/// direction, and its faces with their outward normals.
struct Side {
    edge: usize,
    ends: [[f64; 3]; 2],
    along: [f64; 3],
    faces: [(usize, [f64; 3]); 2],
}
/// One joint of an open corner.
struct Corner {
    /// The walls' two edges side by side, and at each the joint's face and the edge's other face.
    edges: [usize; 2],
    faces: [usize; 2],
    behind: [usize; 2],
    /// Midway between the two edges, over the stretch they share.
    line: [[f64; 3]; 2],
    /// A point of each face's plane beside its edge.
    on: [[f64; 3]; 2],
    /// Between the walls' large faces, not between their ends.
    walls: bool,
}
impl Corner {
    /// The two walls' large faces at the corner, whichever joint this is: the same for every pair of
    /// edges a relief cuts the seam into.
    fn insides(&self) -> [usize; 2] {
        let mut on = if self.walls { self.faces } else { self.behind };
        on.sort_unstable();
        on
    }

    /// Of two walls mitred together, clicked from outside: the joint between their ends, whose outer edges are the
    /// seam there (W618).
    fn outside(&self, body: &Body) -> Option<Self> {
        let mitred = self.walls && touching_mitre(body, self.behind[0], body, self.behind[1]);
        mitred.then_some(Self { faces: self.behind, behind: self.faces, walls: false, ..*self })
    }

    /// The point of flat face `face` beside the corner that lies farthest from it.
    fn farthest(&self, body: &Body, face: usize) -> Option<[f64; 3]> {
        let way = vunit(vsub(self.line[1], self.line[0]))?;
        let off = |p: &[f64; 3]| {
            let v = vsub(*p, self.line[0]);
            let w = vsub(v, vscale(way, dot(v, way)));
            dot(w, w)
        };
        let edges = body.edge_faces_and_points();
        let points = edges.iter().filter(|(faces, _)| faces.iter().any(|&f| f as usize == face)).flat_map(|(_, points)| points);
        points.map(|p| arr(*p)).max_by(|p, q| off(p).total_cmp(&off(q)))
    }
}
/// The way from convex edge `side` into its face `k`: away from the front of its other face.
fn into_face(side: &Side, k: usize) -> Option<[f64; 3]> {
    let (n, other) = (side.faces[k].1, side.faces[1 - k].1);
    vunit(vsub(vscale(n, dot(n, other)), other))
}
/// The open corners of `body` at an edge of a face in `near`: two edges side by side, farther apart
/// than touching parts and at most `widest`, and a face at each that rises in front of the other's.
fn corners(body: &Body, near: &[usize], widest: f64) -> Vec<Corner> {
    let normals: Vec<Option<[f64; 3]>> = (0..body.face_count()).map(|f| body.face_plane_normal(f).ok().flatten().map(|n| n.value)).collect();
    let normal = |f: u32| normals.get(f as usize).copied().flatten().map(|n| (f as usize, n));
    let sides: Vec<Side> = body
        .edge_faces_and_points()
        .iter()
        .enumerate()
        .filter_map(|(edge, (faces, points))| {
            let [f, g] = faces[..] else { return None };
            let faces = [normal(f)?, normal(g)?];
            let ends = [arr(*points.first()?), arr(*points.last()?)];
            let along = vunit(vsub(ends[1], ends[0]))?;
            (f != g && matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line)).then_some(Side { edge, ends, along, faces })
        })
        .collect();
    let mut out: Vec<Corner> = Vec::new();
    for a in sides.iter().filter(|s| s.faces.iter().any(|(f, _)| near.contains(f))) {
        for b in sides.iter().filter(|b| b.edge != a.edge && dot(b.along, a.along).abs() > 1.0 - 1e-6) {
            let reach = |p: [f64; 3]| dot(vsub(p, a.ends[0]), a.along);
            let (long, [s0, s1]) = (reach(a.ends[1]), b.ends.map(reach));
            let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(long));
            // from edge a square across to edge b
            let across = vsub(vsub(b.ends[0], a.ends[0]), vscale(a.along, s0));
            let gap = dot(across, across).sqrt();
            // (each pair of edges once, from the first of the two)
            if hi - lo <= TOUCH || gap <= TOUCH || gap > widest || out.iter().any(|c| c.edges == [b.edge, a.edge]) {
                continue;
            }
            for (i, j) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let ((p, np), (q, nq)) = (a.faces[i], b.faces[j]);
                let (Some(up), Some(uq)) = (into_face(a, i), into_face(b, j)) else { continue };
                let rises = dot(up, nq) > SQUARE_FACE && dot(uq, np) > SQUARE_FACE;
                if !rises || dot(across, np) < -1e-6 || dot(across, nq) > 1e-6 {
                    continue;
                }
                let mid = vadd(a.ends[0], vscale(a.along, 0.5 * (lo + hi)));
                let beside = |face: usize, at: [f64; 3], into: [f64; 3]| {
                    body.point_lies_on_face(face, vadd(at, vscale(into, TOUCH)).into(), 1e-3).ok().flatten().is_some()
                };
                let open = matches!(body.classify_point(vadd(mid, vscale(across, 0.5)).into()), Ok(PointClass::Outside));
                // (a concave edge's face lies the other way)
                if !open || !beside(p, mid, up) || !beside(q, vadd(mid, across), uq) {
                    continue;
                }
                let area = |f: usize| body.face_area(f).ok().flatten().unwrap_or(0.0);
                let behind = [a.faces[1 - i].0, b.faces[1 - j].0];
                out.push(Corner {
                    edges: [a.edge, b.edge],
                    faces: [p, q],
                    behind,
                    line: [lo, hi].map(|s| vadd(vadd(a.ends[0], vscale(a.along, s)), vscale(across, 0.5))),
                    on: [vadd(mid, up), vadd(vadd(mid, across), uq)],
                    walls: area(p) + area(q) > area(behind[0]) + area(behind[1]),
                });
            }
        }
    }
    out
}
/// Which side of corner `c` (0 or 1) `pick` names: a wall's edge at the gap or its large face, the
/// joint between the walls; an end's face, its outer edge or the face past that edge, the one
/// between the ends.
fn named_side(body: &Body, c: &Corner, pick: &Picked) -> Option<usize> {
    let edges = body.edge_faces_and_points();
    let way = vunit(vsub(c.line[1], c.line[0]))?;
    // an outer edge of the end `f`: along the corner, not at the gap
    let outer = |e: usize, f: usize| {
        edges.get(e).is_some_and(|(faces, points)| {
            let run = points.first().zip(points.last()).and_then(|(a, b)| vunit(vsub(arr(*b), arr(*a))));
            faces.contains(&(f as u32)) && !c.edges.contains(&e) && run.is_some_and(|u| dot(u, way).abs() > 1.0 - 1e-6)
        })
    };
    (0..2).find(|&k| {
        let f = c.faces[k];
        match (pick.edge, c.walls) {
            (true, true) => c.edges[k] == pick.index,
            (true, false) => outer(pick.index, f),
            (false, true) => f == pick.index,
            (false, false) => f == pick.index || edges.iter().enumerate().any(|(e, (faces, _))| faces.contains(&(pick.index as u32)) && outer(e, f)),
        }
    })
}
/// The open corners at most `widest` wide `picks` name on one part, and that part: every corner with both
/// its sides picked, and the nearest one a pick left over names. `None` where a pick names no such corner,
/// or lies nearer another part than its corner: the joint is with that part. (Both sides picked name the
/// corner themselves: only a part within a pick's reach is asked for then.)
fn named_corners(picks: &[Picked], parts: &[(&str, &Body)], widest: f64) -> Option<(usize, Vec<Corner>)> {
    named_among(picks, parts, widest, false)
}

/// Whether the picks `line` name open corners of one folded part.
pub(super) fn names_corners(line: &[Picked], parts: &[(&str, &Body)]) -> bool {
    named_corners(line, parts, DEFAULT_REACH_MM).is_some_and(|(_, corners)| !corners.is_empty())
}
/// [`named_corners`], or with `outside` among the mitred corners from outside only ([`Corner::outside`]).
fn named_among(picks: &[Picked], parts: &[(&str, &Body)], widest: f64, outside: bool) -> Option<(usize, Vec<Corner>)> {
    let part = picks.first()?.part;
    if picks.iter().any(|p| p.part != part) {
        return None;
    }
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    // the picks' faces, and the faces beside a picked face
    let mut near: Vec<usize> = Vec::new();
    for p in picks {
        if p.edge {
            near.extend(edges.get(p.index)?.0.iter().map(|&f| f as usize));
        } else {
            let own = edges.iter().filter(|(faces, _)| faces.contains(&(p.index as u32)));
            near.extend(own.flat_map(|(faces, _)| faces).map(|&f| f as usize));
        }
    }
    let mut all = corners(body, &near, widest);
    if outside {
        all = all.iter().filter_map(|c| c.outside(body)).collect();
    }
    let sides: Vec<Vec<Option<usize>>> = all.iter().map(|c| picks.iter().map(|p| named_side(body, c, p)).collect()).collect();
    let mut chosen: Vec<usize> = (0..all.len()).filter(|&c| [0, 1].iter().all(|k| sides[c].contains(&Some(*k)))).collect();
    // (of two clicks on one wall each has the corner nearest it, W618; but for a corner with both its sides picked)
    let paired = chosen.len();
    for (n, p) in picks.iter().enumerate() {
        let q = p.at?;
        let off = |c: &usize| to_segment(q, all[*c].line);
        let again = picks[..n].iter().any(|before| (before.index, before.edge) == (p.index, p.edge));
        let own = if again { &chosen[..paired] } else { &chosen[..] };
        let c = match own.iter().copied().find(|&c| sides[c][n].is_some()) {
            Some(c) => c,
            None => (0..all.len()).filter(|&c| sides[c][n].is_some()).min_by(|x, y| off(x).total_cmp(&off(y)))?,
        };
        let both = [0, 1].iter().all(|k| sides[c].contains(&Some(*k)));
        let reach = if both { off(&c).min(NEIGHBOUR_REACH) } else { off(&c) };
        if parts.iter().enumerate().any(|(i, (_, other))| i != part && distance_within(other, q, reach) < reach) {
            return None;
        }
        if !chosen.contains(&c) {
            chosen.push(c);
        }
    }
    chosen.sort_unstable();
    Some((part, all.into_iter().enumerate().filter(|(c, _)| chosen.contains(c)).map(|(_, corner)| corner).collect()))
}
/// A wall at an open corner: its part, its face and a point of its plane.
type Wall = (usize, usize, [f64; 3]);
/// The fillet `s` in a folded part's corner, `built` on the side clicked, with the other side `far` gives
/// where that, or both, is asked for; and what a corner cannot have told.
pub(super) fn sided(s: &WeldSettings, mut built: BuiltWeld, far: impl FnOnce() -> Option<BuiltWeld>) -> BuiltWeld {
    let why = "the corner picked is one straight seam, with nothing to go round";
    let around = s.all_around.then(|| WeldNotice::AroundNotBuilt { why: why.to_owned() });
    if s.both_sides || s.side == "other" {
        match far() {
            Some(far) if !s.both_sides => built = far,
            far => other_side_added(&mut built, far.ok_or(WeldBuildRefusal::WrongJoint(NO_FAR_CORNER_PICK)), false),
        }
    }
    built.notices.extend(around);
    built
}
/// The two faces of each open corner a fillet's picks `line` name, on the side they name it from (`far`: on
/// the other one): the walls' large faces inside, their ends outside. The wall picked first (which z1 lies
/// on) first.
fn corner_walls(line: &[Picked], parts: &[(&str, &Body)], far: bool) -> Option<Vec<[Wall; 2]>> {
    let (part, corners) = named_corners(line, parts, DEFAULT_REACH_MM)?;
    let mut seen: Vec<[usize; 2]> = Vec::new();
    let mut out = Vec::new();
    for c in &corners {
        // (a seam in two pieces, either side of a relief, is one corner)
        if seen.contains(&c.insides()) {
            continue;
        }
        seen.push(c.insides());
        let mut walls = if far {
            let at = |k: usize| c.farthest(parts[part].1, c.behind[k]).map(|p| (part, c.behind[k], p));
            [at(0)?, at(1)?]
        } else {
            [0, 1].map(|k| (part, c.faces[k], c.on[k]))
        };
        if line.iter().find_map(|p| named_side(parts[part].1, c, p)) == Some(1) {
            walls.swap(0, 1);
        }
        out.push(walls);
    }
    Some(out)
}

/// The fillet `s` in every open corner its picks `line` name (one edge or face is enough for one), on the
/// side they name it from or the `far` one, each laid by `lay`. `None` where one of them is not.
pub(super) fn fillets(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    line: &[Picked],
    far: bool,
    lay: impl Fn([Wall; 2]) -> Option<BuiltWeld>,
) -> Option<BuiltWeld> {
    let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let mut length = 0.0;
    for walls in corner_walls(line, parts, far)? {
        let one = lay(walls)?;
        // (each bead a path of its own, for the lengths to be cut on: read from the picks, a corner's two
        // edges were two paths side by side. Not told beside lengths asked, which it does not lay)
        if s.extent.is_none()
            && s.spans.is_none()
            && let Some([from, to]) = bead_run(&one.bodies)
        {
            let run = vsub(to, from);
            all.notices.push(WeldNotice::PathCourse { points: vec![(0.0, from), (dot(run, run).sqrt(), to)] });
        }
        all.bodies.extend(one.bodies);
        for n in one.notices {
            match n {
                WeldNotice::PathLength { length: l } => length += l,
                n if !all.notices.contains(&n) => all.notices.push(n),
                _ => {}
            }
        }
    }
    all.notices.push(WeldNotice::PathLength { length });
    (!all.bodies.is_empty()).then_some(all)
}
