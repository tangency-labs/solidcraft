//! Which of an edge or a butt weld's picks lie on one run: a weld and a symbol for each run, as a fillet's
//! picks get ([`super::fillet_runs`]). The seams the picks name are read first: flush joints between two
//! parts, the open corners and slits of one part, or, where none is found, the parts near the click. Seams
//! connect where they meet, where they go round one butt joint, and over a stack of sheets.

use std::collections::BTreeSet;

use solidcraft_kernel::{Body, PointClass};

use super::corner_fill::{names_a_corner, one_corner, runs_up_from};
use super::{NEIGHBOUR_REACH, Picked, arr, boxes_beyond, distance_within, dot, faces_beside, folded, runs, slit_face, to_segment, told, vsub};
use super::{TOUCH, box_beyond, distance, looked_from, looks_at, nearest_point, on_face, run_length, two_largest, vadd, vscale, vunit};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints};

type Segment = [[f64; 3]; 2];

/// What a seam lies on.
enum On {
    /// An open corner of a part, by its two walls.
    Corner(usize, [usize; 2]),
    /// A slit between two faces of a part.
    Slit(usize, [usize; 2]),
    /// The flush joints of one run between two parts, which their `part` 0 and 1 are.
    Flush([usize; 2], Vec<FoundJoint>),
    /// No joint read (a bevel, a round side): the two parts it lies between, the part of each pick that names
    /// it with the parts near that click ([`near_parts`]), and how far those clicks lie from the other part at
    /// most, [`NEIGHBOUR_REACH`] at least.
    Near([usize; 2], Vec<(usize, Vec<usize>)>, f64),
}

/// A seam some of the picks name, where it runs, and those picks.
struct Seam {
    on: On,
    lines: Vec<Segment>,
    picks: Vec<usize>,
}

/// The picks of one edge or butt weld, by their places in `picks`, split into the runs they lie on. A face
/// that serves two seams (a plate between two others, a box's wall) is in the run of each. All in one run
/// where a pick names nothing to go by. `butt`: a butt weld's picks, not an edge weld's.
pub(super) fn split(parts: &[(&str, &Body)], picks: &[Picked], butt: bool) -> Vec<Vec<usize>> {
    let all: Vec<usize> = (0..picks.len()).collect();
    if picks.len() < 2 {
        return vec![all];
    }
    // a joint with both its parts picked, else a corner of the one part, else the joint nearest the click
    let both = |s: &Seam| s.picks.iter().any(|&k| picks[k].part != picks[s.picks[0]].part);
    let (mut seams, lone): (Vec<Seam>, Vec<Seam>) = flush_seams(parts, picks, butt).into_iter().partition(both);
    let mut named: BTreeSet<usize> = seams.iter().flat_map(|s| s.picks.iter().copied()).collect();
    let slits = slits_clicked(parts, picks, &named);
    named.extend(slits.iter().flat_map(|s| s.picks.iter().copied()));
    seams.extend(slits);
    let rest: Vec<usize> = all.iter().copied().filter(|k| !named.contains(k)).collect();
    let left: Vec<Picked> = rest.iter().map(|&k| picks[k]).collect();
    for (&k, corners) in rest.iter().zip(folded::corners_of_each(&left, parts)) {
        for (part, walls, line) in corners {
            named.insert(k);
            match seams.iter_mut().find(|s| matches!(&s.on, On::Corner(p, w) if *p == part && *w == walls)) {
                Some(s) => {
                    s.lines.push(line);
                    if !s.picks.contains(&k) {
                        s.picks.push(k);
                    }
                }
                None => seams.push(Seam { on: On::Corner(part, walls), lines: vec![line], picks: vec![k] }),
            }
        }
    }
    let mut nearest: Vec<Vec<usize>> = vec![Vec::new(); lone.len()];
    for &k in &all {
        if named.contains(&k) {
            continue;
        }
        let off = |s: usize| picks[k].at.map_or(0.0, |q| lone[s].lines.iter().map(|&l| to_segment(q, l)).fold(f64::INFINITY, f64::min));
        let near = (0..lone.len()).filter(|&s| lone[s].picks.contains(&k)).min_by(|&s, &t| off(s).total_cmp(&off(t)));
        if let Some(s) = near {
            nearest[s].push(k);
            named.insert(k);
        }
    }
    seams.extend(lone.into_iter().zip(nearest).filter(|(_, picks)| !picks.is_empty()).map(|(s, picks)| Seam { picks, ..s }));
    let bare: Vec<usize> = all.iter().copied().filter(|k| !named.contains(k)).collect();
    let mut unread: Vec<usize> = Vec::new();
    // (clicks in the cutout of a corner between bends, with no other part near that is clicked too: the builder fills the
    // corner, whatever its part stands on)
    let mut bent: Vec<usize> = Vec::new();
    let by_itself = |k: usize| near_parts(parts, picks, &picks[k]).iter().all(|&o| picks.iter().all(|q| q.part != o));
    for k in bare {
        match slit_beside(parts, &picks[k]) {
            Some((on, lines)) => seams.push(Seam { on, lines, picks: vec![k] }),
            None if by_itself(k) && names_a_corner(parts, &picks[k]) => bent.push(k),
            None => unread.push(k),
        }
    }
    if !unread.is_empty() {
        let flush: Vec<[usize; 2]> = seams.iter().filter_map(|s| if let On::Flush(on, _) = &s.on { Some(*on) } else { None }).collect();
        let Some(found) = between_parts(parts, picks, &unread, &flush, butt) else { return vec![all] };
        seams.extend(found);
    }
    // a corner clicked at `k` and the seam that runs up from it are one weld, two corners of a part one each (his ruling,
    // 19 Dec: a weld for each joint that does not connect); a seam that runs up from no corner goes with those of its part
    let with_corner = |s: usize, k: usize| match seams[s].on {
        On::Corner(part, faces) | On::Slit(part, faces) if part == picks[k].part => {
            runs_up_from(parts, part, faces, Some(&picks[k])) || !runs_up_from(parts, part, faces, None)
        }
        _ => false,
    };
    // (the seams first, then the corners)
    let count = seams.len();
    let one_run = |a: usize, b: usize| match (a.checked_sub(count), b.checked_sub(count)) {
        (None, None) => !(butt && over_web(parts, &seams[a], &seams[b])) && connect(parts, &seams[a], &seams[b]),
        (None, Some(k)) => with_corner(a, bent[k]),
        (Some(k), None) => with_corner(b, bent[k]),
        (Some(j), Some(k)) => one_corner(parts, &picks[bent[j]], &picks[bent[k]]),
    };
    let own = |n: usize| if let Some(k) = n.checked_sub(count) { vec![bent[k]] } else { seams[n].picks.clone() };
    let mut out: Vec<Vec<usize>> = runs::grouped(count + bent.len(), one_run)
        .into_iter()
        .map(|run| {
            let taken: BTreeSet<usize> = run.into_iter().flat_map(own).collect();
            taken.into_iter().collect()
        })
        .collect();
    out.sort_by_key(|run| run.first().copied());
    out
}

/// The slits in one wall that two of the picks not `named` yet lie on either side of ([`folded::slit_between`]),
/// the clicks nearest a slit first. Read one by one, each of the two names the box's corner on its side.
/// shortcut: two clicks to a slit; a third beside it is read by itself. Take in more if it is ever clicked so.
fn slits_clicked(parts: &[(&str, &Body)], picks: &[Picked], named: &BTreeSet<usize>) -> Vec<Seam> {
    let free: Vec<usize> = (0..picks.len()).filter(|k| !named.contains(k)).collect();
    let mut found: Vec<(f64, [usize; 2], [Picked; 2])> = Vec::new();
    for (n, &i) in free.iter().enumerate() {
        for &k in &free[n + 1..] {
            found.extend(folded::slit_between(&picks[i], &picks[k], parts).map(|(off, edges)| (off, [i, k], edges)));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Seam> = Vec::new();
    for (_, pair, edges) in found {
        if out.iter().any(|s| s.picks.iter().any(|k| pair.contains(k))) {
            continue;
        }
        let (part, body) = (edges[0].part, parts[edges[0].part].1);
        // (of an edge's two faces, the one that looks across to the other edge)
        let end = |j: usize| -> Option<usize> {
            let across = vsub(edges[1 - j].at?, edges[j].at?);
            let looks = |f: &usize| body.face_plane_normal(*f).ok().flatten().map_or(f64::NEG_INFINITY, |n| dot(n.value, across));
            let faces = body.topology().edge_face_pair(edges[j].index)?.map(|f| f as usize);
            faces.into_iter().max_by(|f, g| looks(f).total_cmp(&looks(g)))
        };
        let Some((f, g)) = end(0).zip(end(1)) else { continue };
        let sides = edges.iter().flat_map(|e| lines(body, e.index, true)).collect();
        out.push(Seam { on: On::Slit(part, [f.min(g), f.max(g)]), lines: sides, picks: pair.to_vec() });
    }
    out
}

/// The flush joints the picks name between two parts, those of one run together.
fn flush_seams(parts: &[(&str, &Body)], picks: &[Picked], butt: bool) -> Vec<Seam> {
    let mut pairs: BTreeSet<[usize; 2]> = BTreeSet::new();
    for p in picks {
        for (o, &(_, other)) in parts.iter().enumerate() {
            let meant = || picks.iter().any(|q| q.part == o) || p.at.is_some_and(|q| distance_within(other, q, NEIGHBOUR_REACH) <= NEIGHBOUR_REACH);
            if o != p.part && !boxes_beyond(parts[p.part].1, other, DEFAULT_REACH_MM) && meant() {
                pairs.insert([p.part.min(o), p.part.max(o)]);
            }
        }
    }
    pairs.into_iter().flat_map(|on| between(parts, on, picks, butt)).collect()
}

/// Whether one and the same part comes between the parts `on` ([`parts_them`]) along their flush joint `j`: at its middle
/// and half-way to its ends, just under the flush faces, so a strip lying on the joint is none. The line starts a
/// reach back in the first, for a web sunk a little into it.
/// shortcut: not read round a bend; read its arc if two flanges bent round one web must be a weld each
pub(super) fn parted(parts: &[(&str, &Body)], on: [usize; 2], j: &FoundJoint) -> bool {
    let line = |t: f64| {
        let along = vadd(vscale(j.path[0], 1.0 - t), vscale(j.path[1], t));
        let from = vsub(along, vscale(j.air, 2.0 * TOUCH));
        let to = nearest_point(parts[on[1]].1, from)?.1;
        Some((vsub(from, vscale(vunit(vsub(to, from))?, DEFAULT_REACH_MM)), to))
    };
    let Some(lines) = [0.25, 0.5, 0.75].into_iter().map(line).collect::<Option<Vec<_>>>() else { return false };
    j.arc.is_none() && (0..parts.len()).any(|m| lines.iter().all(|&(from, to)| parts_them(parts, m, on, from, to)))
}

/// How far a weld `wide` across stands out of the plates at most, mm, at quality level D of ISO 5817:2023 Table 1: its
/// cap by No. 1.9 (excess weld metal), its root by No. 1.11 (excessive penetration). The larger: either side may be the root.
fn weld_height(wide: f64) -> f64 {
    let (cap, root) = ((0.25 * wide + 1.0).min(10.0), (wide + 1.0).min(5.0));
    cap.max(root)
}

/// Whether part `m` comes between the parts `on` on the line from `from`, in or on the first, to `to` on the other: a
/// web. Not a former weld made a body (a root run, a tack, a cap), as the next run goes over it: it lies in the joint
/// of two parts side by side and stands out of them no more than a weld does ([`stands_out`]).
pub(super) fn parts_them(parts: &[(&str, &Body)], m: usize, on: [usize; 2], from: [f64; 3], to: [f64; 3]) -> bool {
    let sides = on.map(|part| parts[part].1);
    !on.contains(&m)
        && !box_beyond(parts[m].1, from, run_length([from, to]) + DEFAULT_REACH_MM)
        && goes_through(parts[m].1, from, to)
        && (boxes_beyond(sides[0], sides[1], DEFAULT_REACH_MM) || stands_out(sides, parts[m].1, [from, to]))
}

/// The way square to the two large flat sides of `plate`, and how far along it the two lie, the lower first.
fn flat_sides(plate: &Body) -> Option<([f64; 3], [f64; 2])> {
    let side = |f: usize| Some((plate.face_plane_normal(f).ok().flatten()?.value, arr(plate.planar_face(f)?.origin)));
    let [Some((n, on)), Some((m, behind))] = two_largest(plate).into_iter().map(side).collect::<Vec<_>>()[..] else { return None };
    let levels = [dot(n, on), dot(n, behind)];
    (dot(n, m).abs() >= 0.999).then(|| (n, [levels[0].min(levels[1]), levels[0].max(levels[1])]))
}

/// The gap between `plate` and `other` by the point `from`, straight across: to the other's nearest point and back.
/// None where they touch.
fn gap_by([plate, other]: [&Body; 2], from: [f64; 3]) -> Option<Segment> {
    let (_, over) = nearest_point(other, from)?;
    let (_, back) = nearest_point(plate, over)?;
    Some([back, over]).filter(|gap| run_length(*gap) > TOUCH)
}

/// Whether `part` stands out past one of the two sides of `plate` by more than a weld as wide as it is across the
/// joint with `other` ([`weld_height`]). True too where the plate shows no two flat sides along the joint. `line`:
/// between the two parts, as askew as the clicks are.
fn stands_out([plate, other]: [&Body; 2], part: &Body, line: Segment) -> bool {
    let Some((n, [under, top])) = flat_sides(plate) else { return true };
    let across = gap_by([plate, other], line[0]).unwrap_or(line);
    let way = vunit(vsub(across[1], across[0]));
    // (a square bar's two largest sides may be those that face the gap; the way square to a bevel leans)
    let Some(way) = way.filter(|way| dot(n, *way).abs() <= 0.9) else { return true };
    let Some(way) = vunit(vsub(way, vscale(n, dot(n, way)))) else { return true };
    let points = part.edge_faces_and_points();
    let reach = |along: [f64; 3]| {
        let at = points.iter().flat_map(|(_, points)| points).map(|&q| dot(along, arr(q)));
        at.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), q| (low.min(q), high.max(q)))
    };
    let ((low, high), (left, right)) = (reach(n), reach(way));
    let height = weld_height(right - left);
    low < under - height || high > top + height
}

/// [`flush_seams`] between the parts `on`.
fn between(parts: &[(&str, &Body)], on: [usize; 2], picks: &[Picked], butt: bool) -> Vec<Seam> {
    let bodies = on.map(|part| parts[part].1);
    let mut joints = find_joints(bodies, DEFAULT_REACH_MM).unwrap_or_default();
    // (an edge weld goes over the middle sheet of a stack)
    joints.retain(|j| j.kind == JointKind::Flush && !(butt && parted(parts, on, j)));
    let large = bodies.map(two_largest);
    // the face down the joint from its edge: a butt joint's end face, the same for its top and its underside
    let wall = |j: &FoundJoint| {
        let (part, edge) = j.edge;
        let pair = bodies[part].topology().edge_face_pair(edge)?.map(|f| f as usize);
        let down = pair.into_iter().find(|&f| !j.faces.iter().any(|on| on.part == part && on.face == f))?;
        Some((part, down))
    };
    // (sheets face to face: the face down the joint is the one they touch with, the same at every end, so
    // their ends are one run only where the picks go on from one to the next)
    let stacked = |j: &FoundJoint| {
        wall(j).is_some_and(|(part, down)| large[part].contains(&down)) && (told::on_end(bodies, j, 0) || told::on_end(bodies, j, 1))
    };
    joints.retain(|j| !stacked(j) || picks.iter().any(|p| names(bodies, on, j, p)));
    let walls: Vec<Option<(usize, usize)>> = joints.iter().map(|j| wall(j).filter(|_| !stacked(j))).collect();
    let one = |a: usize, b: usize| {
        joints[a].faces == joints[b].faces
            || meet(&[joints[a].path], &[joints[b].path])
            || walls[a].zip(walls[b]).is_some_and(|((p, f), (q, g))| p == q && (f == g || faces_beside(bodies[p], &[f]).contains(&g)))
    };
    let seam = |run: Vec<usize>| {
        let joints: Vec<FoundJoint> = run.iter().map(|&j| joints[j].clone()).collect();
        let picks: Vec<usize> = (0..picks.len()).filter(|&k| joints.iter().any(|j| names(bodies, on, j, &picks[k]))).collect();
        (!picks.is_empty()).then(|| Seam { lines: joints.iter().map(|j| j.path).collect(), on: On::Flush(on, joints), picks })
    };
    runs::grouped(joints.len(), one).into_iter().filter_map(seam).collect()
}

/// Whether pick `p` names flush joint `j` between `bodies`, the parts `on`: one of its two flush faces, or an
/// edge of one along the joint (a sheet's outer edge too).
fn names(bodies: [&Body; 2], on: [usize; 2], j: &FoundJoint, p: &Picked) -> bool {
    let Some(side) = on.iter().position(|&part| part == p.part) else { return false };
    let flush = |f: usize| j.faces.iter().any(|on| on.part == side && on.face == f);
    if !p.edge {
        return flush(p.index);
    }
    let edges = bodies[side].edge_faces_and_points();
    let Some((faces, points)) = edges.get(p.index) else { return false };
    let edge: Vec<Segment> = points.windows(2).map(|w| [arr(w[0]), arr(w[1])]).collect();
    let along = |ends: Segment, lines: &[Segment]| ends.iter().all(|&q| lines.iter().any(|&l| to_segment(q, l) <= DEFAULT_REACH_MM));
    let ends = points.first().zip(points.last()).map(|(s, e)| [arr(*s), arr(*e)]);
    j.edge == (side, p.index)
        || (faces.iter().any(|&f| flush(f as usize)) && (along(j.path, &edge) || ends.is_some_and(|ends| along(ends, &[j.path]))))
}

/// The slit of its part that pick `p` names where no flush joint and no open corner is read.
fn slit_beside(parts: &[(&str, &Body)], p: &Picked) -> Option<(On, Vec<Segment>)> {
    let (body, at) = (parts[p.part].1, p.at?);
    let slit = if p.edge { told::slit_ends(parts, p) } else { slit_face(parts, p.part, p.index, at).map(|across| [p.index, across]) };
    let mut ends = slit?;
    ends.sort_unstable();
    // (along the smaller of the two: a wall whose side closes the slit runs on far past it)
    let area = |f: usize| body.face_area(f).ok().flatten().unwrap_or(f64::INFINITY);
    let end = if area(ends[1]) < area(ends[0]) { ends[1] } else { ends[0] };
    Some((On::Slit(p.part, ends), lines(body, end, false)))
}

/// The parts near the click of `p`, the nearest first; with none near it, those beside its part. Not one that
/// lies behind another of them (the plate on the far side of a web).
fn near_parts(parts: &[(&str, &Body)], picks: &[Picked], p: &Picked) -> Vec<usize> {
    let Some(at) = p.at else { return Vec::new() };
    let others = || (0..parts.len()).filter(|&o| o != p.part);
    let mut near: Vec<(f64, usize)> =
        others().map(|o| (distance_within(parts[o].1, at, NEIGHBOUR_REACH), o)).filter(|(d, _)| *d <= NEIGHBOUR_REACH).collect();
    if near.is_empty() {
        let beside = others().filter(|&o| !boxes_beyond(parts[p.part].1, parts[o].1, DEFAULT_REACH_MM));
        near = beside.map(|o| (distance(parts[o].1, at), o)).collect();
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let open = |n: usize| {
        let o = near[n].1;
        let clear = |[from, to]: Segment| near[..n].iter().all(|&(_, m)| !parts_them(parts, m, [p.part, o], from, to));
        across_to(parts, picks, p, o).is_none_or(clear)
    };
    (0..near.len()).filter(|&n| open(n)).map(|n| near[n].1).collect()
}

/// The line from the click `p` to part `o`: to the click on it nearest `p`, else to its nearest point.
fn across_to(parts: &[(&str, &Body)], picks: &[Picked], p: &Picked, o: usize) -> Option<Segment> {
    let at = p.at?;
    let clicked = picks.iter().filter(|q| q.part == o).filter_map(|q| Some((run_length([at, q.at?]), q)));
    let nearest = clicked.min_by(|a, b| a.0.total_cmp(&b.0)).and_then(|(_, q)| under_face(parts, q));
    Some([under_face(parts, p)?, nearest.or_else(|| nearest_point(parts[o].1, at).map(|(_, to)| to))?])
}

/// The click `p` moved a hair into its part from the face or edge it is on: a line in the plane of that face would
/// meet the foot of a part standing on it (a strongback, a cover bar).
fn under_face(parts: &[(&str, &Body)], p: &Picked) -> Option<[f64; 3]> {
    let (body, at) = (parts[p.part].1, p.at?);
    let of_edge = || body.topology().edge_face_pair(p.index).into_iter().flatten().map(|f| f as usize).collect();
    let faces: Vec<usize> = if p.edge { of_edge() } else { vec![p.index] };
    let normals = faces.into_iter().filter_map(|f| on_face(body, f, at, 2.0 * TOUCH));
    Some(normals.fold(at, |q, (_, n)| vsub(q, vscale(n, 2.0 * TOUCH))))
}

/// Whether part `m` is a former weld made a body (a root run, a tack) in the joint of part `one` with a third: it goes
/// across the gap between the two and does not part them ([`parts_them`]).
pub(super) fn former_weld(parts: &[(&str, &Body)], one: usize, m: usize) -> bool {
    let Some((n, [under, top])) = flat_sides(parts[one].1) else { return false };
    let Ok(bounds) = parts[m].1.exact_bounds() else { return false };
    let [low, high]: [[f64; 3]; 2] = [bounds.min, bounds.max].map(Into::into);
    let middle = vscale(vadd(low, high), 0.5);
    // (a hair inside the plate's sides, as [`under_face`]: a cover bar on both plates goes across no gap)
    let inside = |q: [f64; 3]| {
        let level = dot(n, q);
        vadd(q, vscale(n, level.max(under + 2.0 * TOUCH).min(top - 2.0 * TOUCH) - level))
    };
    let beside = |o: usize| !boxes_beyond(parts[one].1, parts[o].1, DEFAULT_REACH_MM) && !boxes_beyond(parts[m].1, parts[o].1, TOUCH);
    let mut thirds = (0..parts.len()).filter(|&o| o != one && o != m && beside(o));
    thirds.any(|o| {
        let gap = nearest_point(parts[one].1, middle).and_then(|(_, by)| gap_by([parts[one].1, parts[o].1], by));
        let Some([back, to]) = gap.map(|gap| gap.map(inside)) else { return false };
        let Some(way) = vunit(vsub(to, back)) else { return false };
        let from = vsub(back, vscale(way, DEFAULT_REACH_MM));
        goes_through(parts[m].1, from, to) && !parts_them(parts, m, [one, o], from, to)
    })
}

/// Whether the line between `from` and `to` goes in and out of `body`.
fn goes_through(body: &Body, from: [f64; 3], to: [f64; 3]) -> bool {
    let hits = vunit(vsub(to, from)).and_then(|way| body.face_hits_by_ray(from, way).ok()).unwrap_or_default();
    // (its far side may lie a little past `to`: a web sunk into the part there)
    let long = run_length([from, to]);
    let depths = || hits.iter().map(|hit| hit.distance).filter(|d| *d <= long + DEFAULT_REACH_MM);
    depths().reduce(f64::max).zip(depths().reduce(f64::min)).is_some_and(|(out, into)| out.min(long) - into > TOUCH)
}

/// The seams the picks `unread` name, of which no joint is read, one for each two parts they mean: a pick's
/// own part and, of those near its click, the nearest with a pick near this part in turn; else the nearest
/// with a pick that means no other part, or with a flush joint picked between the two (`flush`); else the part
/// of such a pick near this one; else the nearest. So two clicks on one joint are one seam, though one of them
/// lies nearer another part. Two parts clicked once each that lie beside each other are a seam too where both
/// clicks serve it, though each is taken by the part on its other side; not, for a `butt` weld, through a third
/// part. `None` where a click has no part near it.
fn between_parts(parts: &[(&str, &Body)], picks: &[Picked], unread: &[usize], flush: &[[usize; 2]], butt: bool) -> Option<Vec<Seam>> {
    let near: Vec<Vec<usize>> = picks.iter().map(|p| near_parts(parts, picks, p)).collect();
    if unread.iter().any(|&k| near[k].is_empty()) {
        return None;
    }
    let pair = |a: usize, b: usize| [a.min(b), a.max(b)];
    let part = |k: usize| picks[k].part;
    let mutual = |k: usize| near[k].iter().copied().find(|&o| unread.iter().any(|&j| part(j) == o && near[j].contains(&part(k))));
    let free = |j: usize| mutual(j).is_none();
    let meant = |k: usize| {
        let picked = |&o: &usize| flush.contains(&pair(part(k), o)) || unread.iter().any(|&j| part(j) == o && free(j));
        mutual(k)
            .or_else(|| near[k].iter().copied().find(picked))
            .or_else(|| unread.iter().copied().find(|&j| part(j) != part(k) && near[j].contains(&part(k)) && free(j)).map(part))
            .or_else(|| near[k].first().copied())
    };
    let mut out: Vec<([usize; 2], Vec<Segment>, Vec<usize>)> = Vec::new();
    for &k in unread {
        let other = meant(k)?;
        let along = joint_side(parts, &picks[k], other);
        match out.iter_mut().find(|(on, ..)| *on == pair(part(k), other)) {
            Some((_, lines, own)) => {
                lines.extend(along);
                own.push(k);
            }
            None => out.push((pair(part(k), other), along, vec![k])),
        }
    }
    // whether pick `k` serves its part's joint with part `o`: one near the click or at a side of the face picked;
    // a face that looks across at a part (a web's side, a bevel) serves no joint it does not look at
    let looks = |k: usize, o: usize| looked_from(&picks[k..=k], parts).is_some_and(|(v, n)| looks_at(parts[o].1, v, n));
    // (the plates either side of a web, however thin, make no joint; an edge weld goes over a stack's middle sheet)
    let through = |k: usize, o: usize| {
        let line = across_to(parts, picks, &picks[k], o);
        line.is_some_and(|[from, to]| (0..parts.len()).any(|m| parts_them(parts, m, [part(k), o], from, to)))
    };
    let serves = |k: usize, o: usize| {
        let p = &picks[k];
        let beside = || {
            let to = nearest_point(parts[o].1, p.at?)?.1;
            parts[p.part].1.closest_to_point(&[p.index], &[], to).ok().flatten().filter(|c| c.distance <= NEIGHBOUR_REACH)
        };
        let meets = near[k].contains(&o) || (!p.edge && beside().is_some());
        meets && (looks(k, o) || !near[k].iter().any(|&m| looks(k, m))) && !(butt && through(k, o))
    };
    // (a second click on a middle plate's top would take it out again: its one click stands for both its sides)
    let once: Vec<usize> = unread.iter().copied().filter(|&k| unread.iter().all(|&j| j == k || part(j) != part(k))).collect();
    for (n, &j) in once.iter().enumerate() {
        for &k in &once[n + 1..] {
            let on = pair(part(j), part(k));
            let taken = flush.contains(&on) || out.iter().any(|(of, ..)| *of == on);
            if !taken && !boxes_beyond(parts[on[0]].1, parts[on[1]].1, DEFAULT_REACH_MM) && serves(j, part(k)) && serves(k, part(j)) {
                let mut along = joint_side(parts, &picks[j], part(k));
                along.extend(joint_side(parts, &picks[k], part(j)));
                out.push((on, along, vec![j, k]));
            }
        }
    }
    let seams = out.into_iter().map(|(on, lines, mut own)| {
        // (a part between two others, clicked once: in the weld with each)
        for (one, other) in [(on[0], on[1]), (on[1], on[0])] {
            if own.iter().all(|&k| part(k) != one) {
                own.extend((0..picks.len()).filter(|&k| part(k) == one && serves(k, other)));
            }
        }
        let clicks = own.iter().map(|&k| (part(k), near[k].clone())).collect();
        let off = |k: usize| picks[k].at.map_or(0.0, |at| distance(parts[if part(k) == on[0] { on[1] } else { on[0] }].1, at));
        let wide = own.iter().map(|&k| off(k)).fold(NEIGHBOUR_REACH, f64::max);
        Seam { on: On::Near(on, clicks, wide), lines, picks: own }
    });
    Some(seams.collect())
}

/// Where pick `p` lies at its joint with part `other`: the edge picked, or of a face the edge nearest that part.
fn joint_side(parts: &[(&str, &Body)], p: &Picked, other: usize) -> Vec<Segment> {
    let body = parts[p.part].1;
    let across = p.at.and_then(|at| nearest_point(parts[other].1, at)).map(|(_, to)| to);
    let Some(q) = across.filter(|_| !p.edge) else { return lines(body, p.index, p.edge) };
    let edges = body.edge_faces_and_points();
    let beside = (0..edges.len()).filter(|&e| edges[e].0.contains(&(p.index as u32))).map(|e| lines(body, e, true));
    let off = |line: &[Segment]| line.iter().map(|&l| to_segment(q, l)).fold(f64::INFINITY, f64::min);
    beside.min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or_default()
}

/// The line of edge `index` of `body`, or with `edge` false of every edge round face `index`.
fn lines(body: &Body, index: usize, edge: bool) -> Vec<Segment> {
    let edges = body.edge_faces_and_points();
    let own = edges.iter().enumerate().filter(|(e, (faces, _))| if edge { *e == index } else { faces.contains(&(index as u32)) });
    own.flat_map(|(_, (_, points))| points.windows(2).map(|w| [arr(w[0]), arr(w[1])])).collect()
}

/// Whether one of `a` and `b` ends at the other, no farther off than an opening a weld fills.
fn meet(a: &[Segment], b: &[Segment]) -> bool {
    !ends_on(a, b).is_empty() || !ends_on(b, a).is_empty()
}

/// The ends of `a` that lie at `b`, no farther off than an opening a weld fills.
fn ends_on(a: &[Segment], b: &[Segment]) -> Vec<[f64; 3]> {
    a.iter().flatten().copied().filter(|&q| b.iter().any(|&l| to_segment(q, l) <= DEFAULT_REACH_MM)).collect()
}

/// Whether `q`, on a line of `seam`, is at its joint: an edge can run on far past it (a web's side edge, taken
/// for the plate standing on that web).
fn at_joint(parts: &[(&str, &Body)], seam: &Seam, q: [f64; 3]) -> bool {
    let On::Near(on, _, wide) = &seam.on else { return true };
    on.iter().all(|&part| distance_within(parts[part].1, q, *wide) <= *wide)
}

/// Whether seams `a` and `b` lie on either side of the part they share (a web's two faces), its metal between them.
fn either_side(parts: &[(&str, &Body)], a: &Seam, b: &Seam) -> bool {
    let (On::Near(on, ..), On::Near(of, ..)) = (&a.on, &b.on) else { return false };
    let outer = |on: &[usize; 2], of: &[usize; 2]| on.iter().copied().find(|p| !of.contains(p));
    let shared = on.iter().copied().find(|p| of.contains(p));
    let Some((shared, (one, other))) = shared.zip(outer(on, of).zip(outer(of, on))) else { return false };
    let middle = |l: &Segment| vscale(vadd(l[0], l[1]), 0.5);
    // (the line on the outer part: one read off the shared part may lie anywhere round its face)
    let own = a.lines.iter().filter(|l| distance_within(parts[one].1, middle(l), TOUCH) <= TOUCH);
    let Some(from) = own.max_by(|x, y| run_length(**x).total_cmp(&run_length(**y))).map(middle) else { return false };
    let Some((_, to)) = nearest_point(parts[other].1, from) else { return false };
    matches!(parts[shared].1.classify_point(vscale(vadd(from, to), 0.5).into()), Ok(PointClass::Inside))
}

/// Whether flush seams `a` and `b` are the two sides of a web they share, its top level with the plates' ([`parted`]): two
/// welds, however close. A strip between the plates that stands out no more than a weld ([`stands_out`]) is welded over. Two
/// plates on neighbouring sides of a post are not on its two sides: their seams run across each other, and the weld turns the corner.
fn over_web(parts: &[(&str, &Body)], a: &Seam, b: &Seam) -> bool {
    let (On::Flush(on, joints), On::Flush(of, along)) = (&a.on, &b.on) else { return false };
    let outer = |on: &[usize; 2], of: &[usize; 2]| on.iter().copied().find(|p| !of.contains(p));
    let shared = on.iter().copied().find(|p| of.contains(p));
    let Some((web, (one, other))) = shared.zip(outer(on, of).zip(outer(of, on))) else { return false };
    let sides = [parts[one].1, parts[other].1];
    let way = |j: &FoundJoint| vunit(vsub(j.path[1], j.path[0]));
    let beside = |j: &FoundJoint| way(j).is_some_and(|run| along.iter().filter_map(way).any(|other| dot(run, other).abs() > 0.9));
    joints.iter().any(|j| beside(j) && parted(parts, [one, other], j) && stands_out(sides, parts[web].1, j.path))
}

/// Whether seams `a` and `b` are on one run.
fn connect(parts: &[(&str, &Body)], a: &Seam, b: &Seam) -> bool {
    let spots = [ends_on(&a.lines, &b.lines), ends_on(&b.lines, &a.lines)].concat();
    if spots.into_iter().any(|q| at_joint(parts, a, q) && at_joint(parts, b, q)) && !either_side(parts, a, b) {
        return true;
    }
    match (&a.on, &b.on) {
        (On::Slit(p, f), On::Slit(q, g)) => p == q && f == g,
        (On::Flush(on, j), On::Flush(of, k)) => one_stack(parts, (*on, j.as_slice()), (*of, k.as_slice())),
        // shortcut: two seams between the same two parts whose joints are not read (two half shells, two
        // channels with bevelled toes) stay one weld; read those grooves if they must split
        // (two plates and the strip under both: one joint where each plate is clicked beside the other)
        (On::Near(on, clicks, _), On::Near(of, by, _)) => {
            let sees = |clicks: &[(usize, Vec<usize>)], part: usize, other: usize| clicks.iter().any(|(p, near)| *p == part && near.contains(&other));
            let outer = |on: &[usize; 2], of: &[usize; 2]| on.iter().copied().find(|p| !of.contains(p));
            let shared = on.iter().any(|p| of.contains(p));
            shared && outer(on, of).zip(outer(of, on)).is_none_or(|(x, y)| sees(clicks, x, y) && sees(by, y, x))
        }
        (On::Near(of, ..), On::Flush(on, _)) | (On::Flush(on, _), On::Near(of, ..)) => on == of,
        _ => false,
    }
}

/// Whether two runs of flush joints lie on either side of a sheet standing on end between them: the ends of
/// a stack, which one edge weld goes over.
fn one_stack(parts: &[(&str, &Body)], (on, a): ([usize; 2], &[FoundJoint]), (of, b): ([usize; 2], &[FoundJoint])) -> bool {
    let (one, two) = (on.map(|p| parts[p].1), of.map(|p| parts[p].1));
    a.iter().any(|j| {
        b.iter().any(|k| {
            j.faces.iter().any(|f| {
                k.faces.iter().any(|g| {
                    (on[f.part], f.face) == (of[g.part], g.face) && told::on_end(one, j, f.part) && told::on_end(two, k, g.part)
                })
            })
        })
    })
}
