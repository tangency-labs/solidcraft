//! All around walls that close a box without joining (#24180, B32-1, B32-2, B33-2, B18-3, B7-13, B7-14,
//! B7-17): a folded cover or tray whose walls stand apart at its notched corners, a hat's flanges, a duct
//! with a seam, a box of four plates. Each wall is a foot of its own, and the bead went round that one wall,
//! through its neighbours and inside the closed box. All around keeps its side: here the gaps between the
//! walls are filled and the bead is built round the box they make, outside, or inside where the inside is
//! picked or asked for. The bead fills the gaps up to its own height, as if there were no cutout.
//!
//! The same for the walls of one part picked one by one, All around off: one bead over each corner two of them
//! run to (B32-7).

use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, extrude_planar_regions, union_all};

use super::{
    Asking, BuiltWeld, Picked, Result, WeldNotice, arr, boxes_beyond, build_as_is, cross, dot, end_shapes, fillet_joints, fillet_size, joint_faces,
    on_face, one_foot, open_foot, picked, standing_first, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletPick, FilletSize};

type P3 = [f64; 3];

/// Two points this near are one (mm).
const SAME: f64 = 1e-3;

/// A straight edge of a foot, and the wall on it.
struct Wall {
    ends: [P3; 2],
    /// Out from the wall, along the floor; zero for one that is not flat and upright (a bend).
    out: P3,
    /// How high it stands off the floor.
    high: f64,
}

/// The gap between two walls: its outline on the floor, and how high both stand beside it.
struct Gap {
    outline: Vec<P3>,
    high: f64,
}

/// The walls closed: the weld picking them so, the parts then, and the gaps filled.
struct Closed<'p> {
    asked: WeldSettings,
    name: &'p str,
    body: Body,
    /// The parts it is made of.
    of: Vec<usize>,
    gaps: Vec<Gap>,
    m: P3,
    /// The foot's edges the bead runs along, each its points: the picked wall's first.
    runs: Vec<Vec<P3>>,
}

fn apart(a: P3, b: P3) -> f64 {
    dot(vsub(a, b), vsub(a, b)).sqrt()
}

fn middle([a, b]: [P3; 2]) -> P3 {
    vscale(vadd(a, b), 0.5)
}

/// The fillet `s` all around walls that close a box without joining. `None` for any other weld, and where
/// the bead round the closed box does not build. Laid whole, its course told: its lengths are cut from it
/// with the fillings ([`super::lengths`]), or it says that they are not shown.
pub(super) fn around(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    // (`wall`: which of the joint's two faces is the wall's, the leg on it as high as the gaps are filled)
    let (closed, wall) = closed(s, parts)?;
    let now: Vec<(&str, &Body)> = std::iter::once((closed.name, &closed.body))
        .chain(parts.iter().enumerate().filter(|(i, _)| !closed.of.contains(i)).map(|(_, &part)| part))
        .collect();
    let _asking = Asking::start(&now);
    let (mut built, _) = build_as_is(&super::lengths::whole_of(&closed.asked), &now, None, curved).ok()?;
    // (picked one by one: one bead of them all, else each as it was)
    if !s.all_around && (built.bodies.len() != 1 || built.notices.iter().any(|n| matches!(n, WeldNotice::PicksSkipped { .. }))) {
        return None;
    }
    let share = built.notices.iter().filter_map(|n| if let WeldNotice::SizeReduced { share } = n { Some(*share) } else { None }).fold(1.0, f64::min);
    let leg = match fillet_size(s).ok()? {
        FilletSize::Legs(legs) => legs[wall],
        FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
    };
    // (a gap left open without a word is no weld round a closed box: then it is laid as any other)
    let fills: Vec<Body> = closed.gaps.iter().map(|gap| gap.filled(closed.m, gap.high.min(share * leg))).collect::<Option<_>>()?;
    if let Some(bead) = built.bodies.first_mut()
        && !fills.is_empty()
    {
        *bead = union_all(&std::iter::once(&*bead).chain(&fills).collect::<Vec<_>>()).ok()?;
    }
    // (both sides have a course each: their lengths are cut one side at a time)
    let told = |n: &WeldNotice| matches!(n, WeldNotice::PathCourse { .. } | WeldNotice::AroundNotBuilt { .. });
    if s.all_around && !s.both_sides && !built.notices.iter().any(told) {
        built.notices.extend(super::lengths::closed_courses(&closed.runs));
    }
    super::row_not_shown(s, &mut built.notices);
    Some(Ok((built, None)))
}

/// Whether the weld `s`, all around, goes round walls that close a box.
pub(super) fn goes_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    closed(s, parts).is_some()
}

/// Whether the fillet `s` goes all around walls that close a box without joining ([`around`]): it can
/// then be laid outside that box, inside it or both.
pub(super) fn make_a_box(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.all_around && closed(s, parts).is_some()
}

/// Whether the fillet `s`, its runs picked one by one, turns at a corner where the walls stand apart ([`around`]).
pub(super) fn turns_corners(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    !s.all_around && closed(s, parts).is_some()
}

/// The walls weld `s` goes round, closed: the picked part's, with the parts that stand beside it where
/// they make a box only together, and which of the joint's two faces is the wall's. `None` where they make none.
fn closed<'p>(s: &WeldSettings, parts: &[(&'p str, &Body)]) -> Option<(Closed<'p>, usize)> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    if !s.all_around && (one_foot::on_whole_joint(s) || end_shapes(s) != [End::Square; 2]) {
        return None;
    }
    let line: Vec<Picked> = picked(s, "line", parts).ok()?;
    let joints = fillet_joints(&line, parts).0;
    if !s.all_around && joints.len() < 2 {
        return None;
    }
    let (pair, on) = joint_faces(joints.first()?, parts)?;
    let [wall, under] = standing_first(pair, on, parts);
    let (part, floor, m) = (on[wall].0, pair[under], on[under].2);
    if on[under].0 == part {
        return None;
    }
    let reach = match fillet_size(s).ok()? {
        FilletSize::Legs([z1, z2]) => z1.max(z2),
        FilletSize::Throat(a) => a * std::f64::consts::SQRT_2,
    };
    let _span = solidcraft_profile::span("weld", "fillet_walls_closed");
    let alone = close(s, parts, &joints, vec![part], (floor, m), reach);
    let closed = alone.or_else(|| {
        let beside = if s.all_around { beside(parts, part, on[under].0, (floor, m), reach) } else { Vec::new() };
        (beside.len() > 1).then(|| close(s, parts, &joints, beside, (floor, m), reach)).flatten()
    })?;
    Some((closed, wall))
}

/// Part `part` and the parts whose feet stand on the same floor within `reach` of it, or of one of those.
fn beside(parts: &[(&str, &Body)], part: usize, under: usize, (floor, m): (P3, P3), reach: f64) -> Vec<usize> {
    let lines = |i: usize| -> Vec<[P3; 2]> { open_foot::level_edges(parts[i].1, m, floor).iter().map(|e| e.2).collect() };
    let mut of = vec![part];
    let mut feet = lines(part);
    let mut left: Vec<usize> = (0..parts.len()).filter(|&i| i != part && i != under && !parts[i].1.is_mesh()).collect();
    let mut k = 0;
    while let Some(&from) = of.get(k) {
        let near: Vec<usize> = left.iter().copied().filter(|&i| !boxes_beyond(parts[from].1, parts[i].1, reach)).collect();
        for i in near {
            let own = lines(i);
            let touches = |a: &[[P3; 2]], b: &[[P3; 2]]| a.iter().flatten().any(|&p| b.iter().any(|&line| to_segment(p, line) <= reach));
            if touches(&own, &feet) || touches(&feet, &own) {
                feet.extend(own);
                of.push(i);
                left.retain(|&l| l != i);
            }
        }
        k += 1;
    }
    of
}

/// The parts `of` as one, the gaps between their walls filled, and the joints picked on it. `None` where
/// that closes no box: the foot all this makes has no hollow in it. Not all around, only the gaps at the corners
/// two of the `joints` run to are filled, and none is `None`: an opening in line with both stops the bead.
fn close<'p>(
    s: &WeldSettings,
    parts: &[(&'p str, &Body)],
    joints: &[FilletPick],
    of: Vec<usize>,
    (floor, m): (P3, P3),
    reach: f64,
) -> Option<Closed<'p>> {
    let one = match of[..] {
        [i] => parts[i].1.clone(),
        _ => union_all(&of.iter().map(|&i| parts[i].1).collect::<Vec<_>>()).ok()?,
    };
    let mut gaps = gaps(&walls(&one, floor, m), m, reach);
    if !s.all_around {
        let level = open_foot::level_edges(&one, m, floor);
        let mut runs: Vec<[P3; 2]> = Vec::new();
        for joint in joints {
            let (pair, on) = joint_faces(joint, parts)?;
            let [wall, under] = standing_first(pair, on, parts);
            if !of.contains(&on[wall].0) || dot(vsub(pair[under], floor), m).abs() > SAME {
                return None;
            }
            runs.extend(level.iter().filter(|e| e.1 == on[wall].1).map(|e| e.2));
        }
        gaps.retain(|gap| gap.turns(&runs));
    }
    if of.len() == 1 && gaps.is_empty() {
        return None;
    }
    let fills = gaps.iter().map(|gap| gap.filled(m, gap.high)).collect::<Option<Vec<Body>>>()?;
    let body = if fills.is_empty() { one } else { union_all(&std::iter::once(&one).chain(&fills).collect::<Vec<_>>()).ok()? };
    let edges = open_foot::level_edges(&body, m, floor);
    let mut line = Vec::new();
    let mut runs: Vec<usize> = Vec::new();
    for joint in joints {
        let (pair, on) = joint_faces(joint, parts)?;
        let [wall, under] = standing_first(pair, on, parts);
        if !of.contains(&on[wall].0) || of.contains(&on[under].0) {
            return None;
        }
        let face = body.face_within(pair[wall].into(), SAME).ok().flatten()?;
        let start = edges.iter().position(|e| e.1 == face)?;
        let round = ring(&edges, start);
        // a hollow: another loop in the same foot; of several parts, picked on the outside of the box they make
        let foot: Vec<usize> = (0..edges.len()).filter(|&k| edges[k].0 == edges[start].0).collect();
        if s.all_around && (foot.len() == round.len() || (of.len() > 1 && !outermost(&edges, &round, &foot))) {
            return None;
        }
        let pick = |i: usize| {
            let (name, index) = if i == wall { (parts[of[0]].0, face) } else { (parts[on[i].0].0, on[i].1) };
            WeldPick {
                point: None,
                edge: None,
                face: Some(pair[i]),
                body: Some(name.to_owned()),
                index: Some(index),
                name: None,
                from_edges: None,
                source: None,
            }
        };
        line.extend([pick(0), pick(1)]);
        // (the other side's bead runs along the foot's other loops)
        let along: Vec<usize> = if s.side == "other" { foot.into_iter().filter(|k| !round.contains(k)).collect() } else { round };
        for k in along {
            if !runs.contains(&k) {
                runs.push(k);
            }
        }
    }
    let mut asked = s.clone();
    asked.picks.insert("line".to_owned(), line);
    // (a bead all around has no start)
    asked.picks.remove("start");
    let runs = runs.iter().map(|&k| edges[k].4.clone()).collect();
    Some(Closed { asked, name: parts[of[0]].0, body, of, gaps, m, runs })
}

/// The edges of a foot that meet end to end from edge `start`.
pub(super) fn ring(edges: &[open_foot::LevelEdge], start: usize) -> Vec<usize> {
    let mut round = vec![start];
    let mut i = 0;
    while let Some(&k) = round.get(i) {
        for j in 0..edges.len() {
            let meets = edges[j].2.iter().any(|&a| edges[k].2.iter().any(|&b| apart(a, b) < SAME));
            if edges[j].0 == edges[k].0 && meets && !round.contains(&j) {
                round.push(j);
            }
        }
        i += 1;
    }
    round
}

/// Whether the loop `round` is the outside of its `foot`: it reaches as far one way as any edge does.
fn outermost(edges: &[open_foot::LevelEdge], round: &[usize], foot: &[usize]) -> bool {
    let Some([a, b]) = round.first().map(|&k| edges[k].2) else { return false };
    let far = |of: &[usize]| of.iter().flat_map(|&k| &edges[k].4).map(|&p| dot(vsub(p, a), vsub(b, a))).fold(f64::NEG_INFINITY, f64::max);
    far(round) >= far(foot) - SAME * apart(a, b)
}

/// The straight edges of the feet of `body` on the floor.
fn walls(body: &Body, floor: P3, m: P3) -> Vec<Wall> {
    let outline = body.edge_faces_and_points();
    open_foot::level_edges(body, m, floor)
        .iter()
        .filter(|e| e.4.len() == 2)
        .filter_map(|&(_, face, ends, mid, _)| {
            let (_, n) = on_face(body, face, mid, SAME)?;
            let upright = body.planar_face(face).is_some() && dot(n, m).abs() < 1e-6;
            let points = outline.iter().filter(|(fs, _)| fs.contains(&(face as u32))).flat_map(|(_, points)| points);
            let high = points.map(|p| dot(vsub(arr(*p), ends[0]), m)).fold(0.0, f64::max);
            Some(Wall { ends, out: if upright { n } else { [0.0; 3] }, high })
        })
        .collect()
}

/// The gaps no wider than `reach` that the ends of `walls` face: another wall's end (a notched corner, a
/// seam, a mitre), else the side of one.
fn gaps(walls: &[Wall], m: P3, reach: f64) -> Vec<Gap> {
    // the way the wall beside wall `i` runs on past its end `e`, over the gap, and how long it is; `None`
    // where it turns another way
    let on_past = |i: usize, e: usize| -> Option<(P3, f64)> {
        let p = walls[i].ends[e];
        walls.iter().enumerate().filter(|(k, _)| *k != i).find_map(|(_, w)| {
            let from = match (apart(w.ends[0], p) < SAME, apart(w.ends[1], p) < SAME) {
                (true, false) => w.ends[1],
                (false, true) => w.ends[0],
                _ => return None,
            };
            let way = vunit(vsub(p, from))?;
            (dot(way, walls[i].out) > SAME).then_some((way, apart(p, from)))
        })
    };
    // a wall's end: both its sides run back from it, one at least as long as it is wide (a flange's end has
    // the relief of its bend on the other)
    let end_of = |i: usize| {
        let ((a, on_a), (b, on_b)) = (on_past(i, 0)?, on_past(i, 1)?);
        (on_a.max(on_b) >= apart(walls[i].ends[0], walls[i].ends[1])).then_some([a, b])
    };
    let ends: Vec<Option<[P3; 2]>> = (0..walls.len()).map(end_of).collect();
    let shares = |i: usize, j: usize| walls[i].ends.iter().any(|&p| walls[j].ends.iter().any(|&q| apart(p, q) < SAME));
    let faces = |i: usize, j: usize| dot(walls[i].out, vsub(middle(walls[j].ends), middle(walls[i].ends))) > 0.0;
    let wide = |i: usize, j: usize| {
        let least = |a: &Wall, b: &Wall| a.ends.iter().map(|&p| to_segment(p, b.ends)).fold(f64::INFINITY, f64::min);
        least(&walls[i], &walls[j]).min(least(&walls[j], &walls[i]))
    };
    let mut out = Vec::new();
    let mut done = vec![false; walls.len()];
    for i in 0..walls.len() {
        let Some(on) = ends[i] else { continue };
        if done[i] {
            continue;
        }
        let other = (0..walls.len())
            .filter(|&j| j != i && !done[j] && ends[j].is_some() && !shares(i, j) && faces(i, j) && faces(j, i) && wide(i, j) <= reach)
            .min_by(|&a, &b| wide(i, a).total_cmp(&wide(i, b)));
        let [p, q] = walls[i].ends;
        if let Some((j, there)) = other.and_then(|j| Some((j, ends[j]?))) {
            let [a, b] = walls[j].ends;
            let straight = apart(p, a) + apart(q, b) <= apart(p, b) + apart(q, a);
            let ([a, b], [to_a, to_b]) = if straight { ([a, b], there) } else { ([b, a], [there[1], there[0]]) };
            // where the two walls' sides meet when they run on, the corner as if there were no notch
            let mut outline = vec![p, q];
            outline.extend(corner((q, on[1]), (b, to_b), m));
            outline.extend([b, a]);
            outline.extend(corner((p, on[0]), (a, to_a), m));
            (done[i], done[j]) = (true, true);
            out.push(Gap { outline, high: walls[i].high.min(walls[j].high) });
            continue;
        }
        let side = (0..walls.len()).filter(|&j| j != i && !shares(i, j) && dot(walls[i].out, walls[j].out) < -0.999).find_map(|j| {
            let far = dot(vsub(walls[j].ends[0], p), walls[i].out);
            let across = [q, p].map(|end| vadd(end, vscale(walls[i].out, far)));
            let there = far > SAME && far <= reach && across.iter().all(|&end| to_segment(end, walls[j].ends) < SAME);
            there.then_some((j, across))
        });
        if let Some((j, [over_q, over_p])) = side {
            done[i] = true;
            out.push(Gap { outline: vec![p, q, over_q, over_p], high: walls[i].high.min(walls[j].high) });
        }
    }
    out
}

/// Where two walls' sides meet when each runs on its way past its end. `None` where they are in line, and
/// where that is further off than the ends are from each other.
fn corner((p, way): (P3, P3), (q, back): (P3, P3), m: P3) -> Option<P3> {
    let turn = dot(cross(way, back), m);
    if turn.abs() < SAME {
        return None;
    }
    let off = vsub(q, p);
    let (s, t) = (dot(cross(off, back), m) / turn, dot(cross(off, way), m) / turn);
    let most = apart(p, q);
    (s > SAME && t > SAME && s <= most && t <= most).then(|| vadd(p, vscale(way, s)))
}

impl Gap {
    /// Whether two of the foot's edges `runs` end at the gap, one on each side of the corner it is in.
    fn turns(&self, runs: &[[P3; 2]]) -> bool {
        let here = |run: &&[P3; 2]| run.iter().any(|&p| self.outline.iter().any(|&q| apart(p, q) < SAME));
        let ways: Vec<P3> = runs.iter().filter(here).filter_map(|&[a, b]| vunit(vsub(b, a))).collect();
        ways.iter().enumerate().any(|(i, u)| ways[i + 1..].iter().any(|v| dot(*u, *v).abs() < 0.999))
    }

    /// The gap filled `high` up from the floor of normal `m`.
    fn filled(&self, m: P3, high: f64) -> Option<Body> {
        prism(&self.outline, m, high)
    }
}

/// The room over the flat `outline`, `high` along its normal `m`.
pub(super) fn prism(outline: &[P3], m: P3, high: f64) -> Option<Body> {
    let from = *outline.first()?;
    let plane = Plane::from_normal(from.into(), m)?;
    let mut points: Vec<Vec2> = Vec::new();
    for &p in outline {
        let off = vsub(p, from);
        points.push(Vec2::new(dot(off, arr(plane.x)), dot(off, arr(plane.y))));
    }
    let points = cad_geom::section_points::counter_clockwise(points);
    extrude_planar_regions(&plane, &[Region2 { outer: Loop2::polygon(&points), holes: Vec::new() }], 0.0, high).ok()
}
