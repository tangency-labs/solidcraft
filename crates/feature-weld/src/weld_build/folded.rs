//! The open corners of one folded part (a tray's corner, where two walls stop a gap apart: #24180
//! B26-8, B31-6, B39-2), read on the part as it is. The walls' edges lie side by side but on no face
//! of each other, so [`find_joints`](crate::weld_joints::find_joints) sees no joint there, and in the
//! part cut in halves the cut's own faces are the nearest joint.
//!
//! Each such corner has two joints along one line: between the walls' large faces, on the side they
//! close in, and between the walls' two ends, in the notch on the other side. The click tells which.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles::ProfileCurve;
use solidcraft_kernel::{Body, EdgeCurveKind, PointClass};

use super::{
    BuiltWeld, NEIGHBOUR_REACH, NO_FAR_CORNER_PICK, Picked, Result, SQUARE_FACE, TOUCH, WeldBuildRefusal, WeldNotice, arr, bead_run, distance_within,
    dot, folded_gap, hem, other_side_added, picked, seam, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::DEFAULT_REACH_MM;
use crate::weld_mitre::touching_mitre;
use crate::weld_tack::{RADIUS, TackJoint};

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

    /// The corner over the outsides of the walls whose `ends` are mitred together: the line the two outsides meet on, and
    /// the outsides. `None` for ends that are not (W618b).
    fn ridge(&self, body: &Body, ends: [usize; 2]) -> Option<([[f64; 3]; 2], [usize; 2])> {
        if !touching_mitre(body, ends[0], body, ends[1]) {
            return None;
        }
        let over = Self { faces: ends, walls: false, ..*self };
        let edges = body.edge_faces_and_points();
        let skin = |k: usize| -> Option<([[f64; 3]; 2], usize, [f64; 3])> {
            let (faces, points) = edges.get(over.outer_edge(body, "", k)?.index?)?;
            let face = faces.iter().map(|&f| f as usize).find(|&f| f != ends[k])?;
            Some(([arr(*points.first()?), arr(*points.last()?)], face, body.face_plane_normal(face).ok()??.value))
        };
        let (([from, to], face, n), ([p, q], other, m)) = (skin(0)?, skin(1)?);
        let way = vunit(vsub(to, from))?;
        let along = |p: [f64; 3]| dot(vsub(p, from), way);
        let (lo, hi) = (along(p).min(along(q)).max(0.0), along(p).max(along(q)).min(along(to)));
        let turn = dot(n, m);
        // from midway between the two edges out to where both planes are met
        let at = |s: f64| {
            let (one, two) = (vadd(from, vscale(way, s)), vadd(p, vscale(way, s - along(p))));
            let middle = vscale(vadd(one, two), 0.5);
            let (a, b) = (dot(vsub(one, middle), n), dot(vsub(two, middle), m));
            let out = vadd(vscale(n, a - turn * b), vscale(m, b - turn * a));
            vadd(middle, vscale(out, 1.0 / (1.0 - turn * turn)))
        };
        (hi - lo > TOUCH && turn.abs() < 1.0 - 1e-6).then(|| ([at(lo), at(hi)], [face, other]))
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

    /// The outer edge of the wall's end on side `k`, as a pick on part `name` halfway up the corner. Of two ends
    /// mitred together, which have a seam on each side of the sheet, the edge on the side clicked (W610).
    fn outer_edge(&self, body: &Body, name: &str, k: usize) -> Option<WeldPick> {
        let ends = if self.walls { self.behind } else { self.faces };
        let end = u32::try_from(ends[k]).ok()?;
        let way = vunit(vsub(self.line[1], self.line[0]))?;
        let middle = vscale(vadd(self.line[0], self.line[1]), 0.5);
        let mitred = self.walls && touching_mitre(body, ends[0], body, ends[1]);
        let meant = |e: usize| if mitred { e == self.edges[k] } else { !self.edges.contains(&e) };
        let edges = body.edge_faces_and_points();
        let along = |(e, (faces, points)): (usize, &(Vec<u32>, Vec<Vec3>))| {
            let run = [arr(*points.first()?), arr(*points.last()?)];
            let parallel = vunit(vsub(run[1], run[0])).is_some_and(|u| dot(u, way).abs() > 1.0 - 1e-6);
            (parallel && faces.contains(&end) && meant(e)).then(|| (to_segment(middle, run), e, run))
        };
        let (_, index, [from, to]) = edges.iter().enumerate().filter_map(along).min_by(|x, y| x.0.total_cmp(&y.0))?;
        let (run, reach) = (vsub(to, from), vsub(middle, from));
        let at = vadd(from, vscale(run, (dot(reach, run) / dot(run, run)).clamp(0.0, 1.0)));
        Some(WeldPick {
            point: None,
            edge: Some(at),
            face: None,
            body: Some(name.to_owned()),
            index: Some(index),
            name: None,
            from_edges: None,
            source: None,
        })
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
            (false, false) => {
                f == pick.index || edges.iter().enumerate().any(|(e, (faces, _))| faces.contains(&(pick.index as u32)) && outer(e, f))
            }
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

/// [`named_corners`] for an edge or a butt weld; where they name none, those mitred corners the picks name from outside.
fn named_seams(picks: &[Picked], parts: &[(&str, &Body)]) -> Option<(usize, Vec<Corner>)> {
    named_corners(picks, parts, DEFAULT_REACH_MM).or_else(|| named_among(picks, parts, DEFAULT_REACH_MM, true))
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

/// Whether an edge or a butt weld's `picks` name a corner of one part whose walls are mitred together, from inside or from
/// outside.
pub(super) fn on_mitre(picks: &[Picked], parts: &[(&str, &Body)]) -> bool {
    named_seams(picks, parts).is_some_and(|(part, corners)| {
        let body = parts[part].1;
        corners.iter().map(|c| if c.walls { c.behind } else { c.faces }).any(|[e, g]| touching_mitre(body, e, body, g))
    })
}

/// The joints of the open corners a tack weld's picks name on one folded part, on the side clicked
/// or, asked for, the other one or both. Outside walls mitred together the tacks lie over the corner.
pub(super) fn tack_joints<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)]) -> Option<Vec<TackJoint<'a>>> {
    let mut picks = Vec::new();
    for group in ["line", "area", "groove"] {
        picks.extend(picked(s, group, parts).ok()?);
    }
    let (part, corners) = named_corners(&picks, parts, RADIUS).or_else(|| named_among(&picks, parts, RADIUS, true))?;
    let body = parts[part].1;
    let sides = |c: &Corner| match s.side.as_str() {
        _ if s.both_sides => vec![c.faces, c.behind],
        "other" => vec![c.behind],
        _ => vec![c.faces],
    };
    let joint = |c: &Corner, faces: [usize; 2]| {
        let ([start, end], faces) = c.ridge(body, faces).unwrap_or((c.line, faces));
        TackJoint { path: vec![ProfileCurve::Line { start, end }], faces: faces.map(|f| (body, f)) }
    };
    Some(corners.iter().flat_map(|c| sides(c).into_iter().map(|faces| joint(c, faces))).collect())
}

/// A wall at an open corner: its part, its face and a point of its plane.
type Wall = (usize, usize, [f64; 3]);

/// Whether the picks `line` name open corners of one folded part.
pub(super) fn names_corners(line: &[Picked], parts: &[(&str, &Body)]) -> bool {
    named_corners(line, parts, DEFAULT_REACH_MM).is_some_and(|(_, corners)| !corners.is_empty())
}

/// The two edges of the slit in one wall that clicks `a` and `b` lie on either side of, and how far they lie
/// from them together. `None` where each lies nearer a joint of its own, the open corner it names by itself or
/// another part (a plate butted on either end of a grooved one): it means that one.
pub(super) fn slit_between(a: &Picked, b: &Picked, parts: &[(&str, &Body)]) -> Option<(f64, [Picked; 2])> {
    let body = parts[a.part].1;
    let slit = seam::slit_in_wall(body, a, b)?;
    let edges = body.edge_faces_and_points();
    let (mut off, mut at_joints) = (0.0, true);
    for (p, side) in [a, b].into_iter().zip(&slit) {
        let (q, points) = (p.at?, &edges.get(side.index)?.1);
        let to_slit = to_segment(q, [arr(*points.first()?), arr(*points.last()?)]);
        let corner = named_seams(std::slice::from_ref(p), parts);
        let to_corner = corner.and_then(|(_, corners)| corners.first().map(|c| to_segment(q, c.line)));
        let by_part = || parts.iter().enumerate().any(|(i, (_, other))| i != a.part && distance_within(other, q, to_slit) < to_slit);
        at_joints &= to_corner.is_some_and(|to_corner| to_corner < to_slit) || by_part();
        off += to_slit;
    }
    (!at_joints).then_some((off, slit))
}

/// An open corner a pick names: its part, its two walls ([`Corner::insides`]) and where it runs.
pub(super) type NamedCorner = (usize, [usize; 2], [[f64; 3]; 2]);

/// The open corners each of `picks` names by itself: every corner whose two walls it and another pick are,
/// else the one nearest its click.
pub(super) fn corners_of_each(picks: &[Picked], parts: &[(&str, &Body)]) -> Vec<Vec<NamedCorner>> {
    let mut each: Vec<Vec<NamedCorner>> = vec![Vec::new(); picks.len()];
    for (i, a) in picks.iter().enumerate() {
        for (k, b) in picks.iter().enumerate().skip(i + 1) {
            // (an edge lies at one corner: it needs no other pick to name it)
            if a.part != b.part || (a.edge && b.edge) {
                continue;
            }
            let Some((part, corners)) = named_seams(&[*a, *b], parts) else { continue };
            for c in &corners {
                let (x, y) = (named_side(parts[part].1, c, a), named_side(parts[part].1, c, b));
                if x.is_some() && y.is_some() && x != y {
                    each[i].push((part, c.insides(), c.line));
                    each[k].push((part, c.insides(), c.line));
                }
            }
        }
    }
    for (p, own) in picks.iter().zip(&mut each) {
        if own.is_empty()
            && let Some((part, corners)) = named_seams(std::slice::from_ref(p), parts)
        {
            own.extend(corners.first().map(|c| (part, c.insides(), c.line)));
        }
    }
    each
}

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

/// The weld `full` ([`ends_in_full`]), at several corners whose walls are all mitred together built one by one: a mitre's
/// seam is laid between the part's two halves, cut at one corner (W618).
fn each_mitre(
    full: &WeldSettings,
    parts: &[(&str, &Body)],
    build: impl Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let Some((group, ends)) = SEAM_GROUPS.iter().find_map(|k| Some((*k, full.picks.get(*k)?))) else { return build(full) };
    let one = |pair: &[WeldPick]| {
        let mut one = full.clone();
        one.picks.insert(group.to_owned(), pair.to_vec());
        one
    };
    let each: Vec<WeldSettings> = ends.chunks(2).map(one).collect();
    if each.len() < 2 || !each.iter().all(|s| picked(s, group, parts).is_ok_and(|picks| on_mitre(&picks, parts))) {
        return build(full);
    }
    let (mut all, mut start, mut length) = (BuiltWeld { bodies: Vec::new(), notices: Vec::new() }, None, 0.0);
    for s in &each {
        let (built, from) = build(s)?;
        start = start.or(from);
        all.bodies.extend(built.bodies);
        for n in built.notices {
            match n {
                WeldNotice::PathLength { length: l } => length += l,
                n if !all.notices.contains(&n) => all.notices.push(n),
                _ => {}
            }
        }
    }
    if length > 0.0 {
        all.notices.push(WeldNotice::PathLength { length });
    }
    Ok((all, start))
}

/// The groups an edge or a butt weld is picked in.
const SEAM_GROUPS: [&str; 3] = ["line", "area", "groove"];

/// The edge or butt weld `s` built by `build`; picked by one click at an open corner of a folded part,
/// by wall faces that each stand at two of them or by clicks at several, with both walls' ends at every
/// corner named.
pub(super) fn built_in_full(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    build: impl Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    if !matches!(s.weld_type.as_str(), "edge" | "butt") || s.path.is_some() {
        return build(s);
    }
    // (a box's four inside faces were paired two by two, and two of its corners left out silently; one click
    // at each end of a wall cut the box between them and laid the bead up the middle of that wall)
    let clicks: usize = SEAM_GROUPS.iter().filter_map(|k| s.picks.get(*k)).map(Vec::len).sum();
    if clicks > 1
        && let Some(full) = ends_in_full(s, parts, true)
    {
        return each_mitre(&full, parts, build);
    }
    let built = build(s);
    // only what is refused as clicked: a click that names another joint keeps it
    if built.is_err()
        && let Some(full) = ends_in_full(s, parts, false)
    {
        return match each_mitre(&full, parts, build) {
            Err(WeldBuildRefusal::Picks(_)) => built,
            full => full,
        };
    }
    built
}

/// Whether the picks of `s`, `picks` on one part, name a seam of it that is no open corner: a hem, or the
/// sides or ends of a slit. (The slit's wall runs on to a corner too: [`ends_in_full`] asks for that one.)
fn at_other_seam(s: &WeldSettings, parts: &[(&str, &Body)], picks: &[Picked]) -> bool {
    let Some(body) = picks.first().map(|p| parts[p.part].1) else { return false };
    let reach = crate::weld_joints::max_gap(s, None).map_or(DEFAULT_REACH_MM, |g| g.mm.max(DEFAULT_REACH_MM));
    let mut saved = SEAM_GROUPS.iter().filter_map(|k| s.picks.get(*k)).flatten();
    hem::leg_picks(s, parts).is_some() || saved.any(|p| folded_gap(body, p, reach).is_some())
}

/// `s` with the outer edges of both walls' ends picked at each open corner its picks name. `None` where
/// they name none, or both walls of each already; with `first`, before the weld is tried as clicked, only
/// where every corner has both its walls picked, by faces that serve two, or where they name several
/// corners and no other seam of the part.
pub(super) fn ends_in_full(s: &WeldSettings, parts: &[(&str, &Body)], first: bool) -> Option<WeldSettings> {
    let mut picks = Vec::new();
    for group in SEAM_GROUPS {
        picks.extend(picked(s, group, parts).ok()?);
    }
    let (part, corners) = named_seams(&picks, parts)?;
    let (name, body) = parts[part];
    let both = corners.iter().all(|c| [0, 1].iter().all(|k| picks.iter().any(|p| named_side(body, c, p) == Some(*k))));
    let mut seen: Vec<[usize; 2]> = Vec::new();
    let mut ends = Vec::new();
    for c in &corners {
        if !seen.contains(&c.insides()) {
            seen.push(c.insides());
            ends.extend([c.outer_edge(body, name, 0)?, c.outer_edge(body, name, 1)?]);
        }
    }
    // (a wall clicked on both sides of a slit in it: the slit, also where the weld is refused there)
    let slit = || picks.iter().enumerate().any(|(i, a)| picks[i + 1..].iter().any(|b| seam::slit_in_wall(body, a, b).is_some()));
    if (both && picks.len() >= ends.len()) || (!both && (slit() || (first && (seen.len() < 2 || at_other_seam(s, parts, &picks))))) {
        return None;
    }
    let mut full = s.clone();
    for group in SEAM_GROUPS {
        full.picks.remove(group);
    }
    full.picks.insert(if s.weld_type == "butt" { "groove" } else { "line" }.to_owned(), ends);
    Some(full)
}
