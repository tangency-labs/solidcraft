//! Where a weld's tacks lie beyond one joint (#24180 B17-9: all around, round a part's foot or a
//! splice), and how thick the sheet beside them is.

use cad_geom::det::DetMath;
use cad_geom::line_turn::{LineTurn, line_turn};
use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles::{ProfileCurve, curve_pieces, zone_tolerance};

use super::{
    Click, Picked, Result, Row, SQUARE_FACE, TOUCH, arr, behind_standing, comes_out, cross, dot, enclosed, fillet_joints, foot_sides, joint_faces,
    joints_between, on_face, picked, tack_joint, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::FilletPick;
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints};
use crate::weld_tack::{RADIUS, TackJoint, TackPlacement, TackRefusal, clip, halfway, path_length, tack_spans};

type P3 = [f64; 3];

/// The point of an arc `turn` round from its reference, and the way along it there.
fn on_arc([center, axis, reference]: [P3; 3], radius: f64, turn: f64) -> (P3, P3) {
    let out = vadd(vscale(reference, turn.det_cos()), vscale(cross(axis, reference), turn.det_sin()));
    (vadd(center, vscale(out, radius)), cross(axis, out))
}

/// The middle of the first piece of `path` and the way along it there.
fn middle(path: &[ProfileCurve]) -> Option<(P3, P3)> {
    match *path.first()? {
        ProfileCurve::Line { start, end } => Some((vscale(vadd(start, end), 0.5), vunit(vsub(end, start))?)),
        ProfileCurve::Arc { center, axis, reference, radius, start, end } => Some(on_arc([center, axis, reference], radius, 0.5 * (start + end))),
        ProfileCurve::Nurbs { .. } => halfway(path.get(..1)?).ok(),
    }
}

/// The two ends of `path`.
pub(super) fn ends(path: &[ProfileCurve]) -> Option<[P3; 2]> {
    let of = |piece: &ProfileCurve| match *piece {
        ProfileCurve::Line { start, end } => Some([start, end]),
        ProfileCurve::Arc { center, axis, reference, radius, start, end } => {
            Some([start, end].map(|turn| on_arc([center, axis, reference], radius, turn).0))
        }
        // (its knots are clamped: it runs from its first point to its last)
        ProfileCurve::Nurbs { ref points, .. } => Some([points.first()?, points.last()?].map(|&[x, y, z, _]| [x, y, z])),
    };
    Some([of(path.first()?)?[0], of(path.last()?)?[1]])
}

fn apart(a: P3, b: P3) -> f64 {
    dot(vsub(a, b), vsub(a, b)).sqrt()
}

/// Whether `a` and `b` are one joint: the same faces, along the same run.
pub(super) fn same(a: &TackJoint<'_>, b: &TackJoint<'_>) -> bool {
    let faces = (0..2).all(|k| std::ptr::eq(a.faces[k].0, b.faces[k].0) && a.faces[k].1 == b.faces[k].1);
    let along = |p: [P3; 2], q: [P3; 2]| apart(p[0], q[0]) <= TOUCH && apart(p[1], q[1]) <= TOUCH;
    faces && matches!((ends(&a.path), ends(&b.path)), (Some(p), Some([s, e])) if along(p, [s, e]) || along(p, [e, s]))
}

/// How thick the thinner of the two parts of `joint` is there, to [`RADIUS`] at most. A tack is as high on it as on any
/// other (AlexanderMech, 27 Dec), but does not go through its gap to the other side ([`crate::weld_tack::tacks_at`]).
pub(super) fn thinner(joint: &TackJoint<'_>) -> f64 {
    let thinner = [0, 1].into_iter().filter_map(|k| sheet_at(joint, k)).fold(RADIUS, f64::min);
    // (to a millionth: the rounding of the rays would make each joint's tacks a shape of their own)
    if thinner < RADIUS { (thinner * 1e6).round() / 1e6 } else { RADIUS }
}

/// How thick the part of face `k` of `joint` is beside it: through it behind that face, or across the
/// face where its two sides are the part's own (a sheet's end). `None` where neither can be read.
fn sheet_at(joint: &TackJoint<'_>, k: usize) -> Option<f64> {
    // just under the face, and as far aside of the joint that its edge there is not in the way
    const OFF: f64 = 0.05;
    const ASIDE: f64 = 0.2;
    let (on, way) = middle(&joint.path)?;
    let foot = |k: usize| {
        let (body, face) = joint.faces[k];
        on_face(body, face, body.closest_to_point(&[face], &[], on).ok().flatten()?.to, TOUCH)
    };
    let ((p, n), (_, m)) = (foot(k)?, foot(1 - k)?);
    let (body, face) = joint.faces[k];
    // along the face, away from the joint: the way the other face looks, else square to the joint
    let out = vsub(m, vscale(n, dot(m, n)));
    let along = if dot(out, out).sqrt() > SQUARE_FACE { vunit(out)? } else { vunit(cross(n, way))? };
    let along = [along, vscale(along, -1.0)].into_iter().find(|d| on_face(body, face, vadd(p, vscale(*d, ASIDE)), TOUCH).is_some())?;
    let inside = vsub(vadd(p, vscale(along, ASIDE)), vscale(n, OFF));
    let back = vscale(n, -1.0);
    let through = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().find_map(|step| {
        let (far, _, out) = comes_out(body, vadd(inside, vscale(along, step)), back)?;
        (dot(out, back) > 0.99).then_some(far + OFF)
    });
    // (a groove's bevel lies between a side and the root, or the other bevel: not the plate's thickness)
    let across = || {
        body.face_plane_normal(face).ok().flatten()?;
        let (up, _, a) = comes_out(body, inside, along)?;
        let (down, _, b) = comes_out(body, inside, vscale(along, -1.0))?;
        (dot(a, b) < -0.99).then(|| (up + down) * dot(along, a).abs())
    };
    [through, across()].into_iter().flatten().min_by(f64::total_cmp)
}

/// The joints all around the one the picks of `s` name, in order round it, each with whether it is
/// walked from its end to its start: the sides of a part's foot, or a splice's outer sides. `None` where
/// there is no second side.
pub(super) fn around<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)]) -> Option<Vec<(TackJoint<'a>, bool)>> {
    match foot_joints(s, parts).filter(|sides| sides.len() > 1) {
        Some(sides) => in_order(sides),
        None => in_order(splice_joints(s, parts)?).map(meeting),
    }
}

/// The joints all around on the side of the walls away from [`around`]'s ([`behind_around`]).
pub(super) struct Behind<'a> {
    pub sides: Vec<(TackJoint<'a>, bool)>,
    /// Whether the picks name one of them: this is the arrow side then.
    pub clicked: bool,
    /// Whether they lie in a hollow closed at both its ends, where nobody gets in to lay a tack.
    pub shut: bool,
}

/// [`around`] behind the walls: in the bores of two hollow sections end to end, or in the hollow of one standing on its foot, and
/// round that foot where the picks lie in the hollow. `None` for solid parts.
pub(super) fn behind_around<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)]) -> Option<Behind<'a>> {
    if let Some(pick) = foot_pick(s, parts)
        && joints_round(&pick, parts).is_some_and(|sides| sides.len() > 1)
    {
        let far = [behind_standing(&pick, parts)?];
        let inward = enclosed(&far, parts);
        if !inward && !enclosed(&[pick], parts) {
            return None;
        }
        let sides = in_order(joints_round(&far[0], parts)?)?;
        let shut = inward && shut_in(&sides, parts);
        return Some(Behind { sides, clicked: false, shut });
    }
    let (joints, clicked) = bore_joints(s, parts)?;
    let sides = in_order(joints).map(meeting)?;
    let shut = !clicked && shut_in(&sides, parts);
    Some(Behind { sides, clicked, shut })
}

/// Whether the hollow whose walls `sides` run round is closed both ways along it from there, by a cap or by the part it stands on.
/// Not by what lies farther off its end than a joint is looked for.
fn shut_in(sides: &[(TackJoint<'_>, bool)], parts: &[(&str, &Body)]) -> bool {
    let runs: Vec<[P3; 2]> = sides.iter().filter_map(|(side, _)| ends(&side.path)).collect();
    let ways: Vec<P3> = runs.iter().filter_map(|[a, b]| vunit(vsub(*b, *a))).collect();
    // (the hollow runs square to its walls' feet: to two of them that turn a corner)
    let square = |way: &P3| Some(cross(*ways.first()?, *way)).filter(|c| dot(*c, *c) > 0.25).and_then(vunit);
    let Some(axis) = ways.iter().find_map(square) else { return false };
    let middle = vscale(runs.iter().flatten().fold([0.0; 3], |sum, p| vadd(sum, *p)), 0.5 / runs.len() as f64);
    let closed = |way: P3| {
        let bodies = sides.iter().flat_map(|(side, _)| side.faces.iter().map(|(body, _)| *body));
        let end = bodies.flat_map(|body| body.edge_faces_and_points()).flat_map(|(_, points)| points).map(|p| dot(arr(p), way));
        let end = end.fold(f64::NEG_INFINITY, f64::max) + DEFAULT_REACH_MM;
        // (a face the hollow runs along is a wall of it, no cap)
        let caps = |(_, at, out): (f64, P3, P3)| dot(at, way) <= end && dot(out, way).abs() > std::f64::consts::FRAC_1_SQRT_2;
        parts.iter().any(|(_, body)| comes_out(body, middle, way).is_some_and(caps))
    };
    closed(axis) && closed(vscale(axis, -1.0))
}

/// `sides` in order round from the first, as [`around`] gives them.
fn in_order(sides: Vec<TackJoint<'_>>) -> Option<Vec<(TackJoint<'_>, bool)>> {
    let mut left = sides.into_iter().map(|side| Some((ends(&side.path)?, side))).collect::<Option<Vec<_>>>()?;
    if left.len() < 2 {
        return None;
    }
    let (first, side) = left.remove(0);
    let (mut end, mut out) = (first[1], vec![(side, false)]);
    while !left.is_empty() {
        let off = |run: &[P3; 2]| apart(run[0], end).min(apart(run[1], end));
        let next = (0..left.len()).min_by(|&a, &b| off(&left[a].0).total_cmp(&off(&left[b].0)))?;
        let (run, side) = left.remove(next);
        let turned = apart(run[1], end) < apart(run[0], end);
        end = run[usize::from(!turned)];
        out.push((side, turned));
    }
    Some(out)
}

/// Gives each of `rows` along a side of the foot the picks of `s` name the sides round it, where a tack of `length` at
/// one of `points` may reach past that side's end: it stays where it was set and bends round the corner, as all around
/// (AlexanderMech, 24 Dec 2026), though that side alone is picked. Where no other side meets the end (flush with the plate's
/// edge, against a wall) it is cut there and told.
/// shortcut: a standing part's foot; upgrade to a splice, where a tack past the seam's end is cut, once it is asked for.
pub(super) fn round_the_foot<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)], rows: &mut [Row<'a>], length: f64, points: &[P3]) {
    // (a point lies up to a tack's length off its joint, and half of one from the end it reaches)
    let near = |p: P3| points.iter().any(|&q| apart(p, q) <= 1.5 * length);
    if !rows.iter().any(|row| ends(&row.joint.path).is_some_and(|two| two.into_iter().any(near))) {
        return;
    }
    let Some(sides) = foot_joints(s, parts).and_then(in_order) else { return };
    let walk = |(side, turned): &(TackJoint<'a>, bool)| ends(&side.path).map(|[a, b]| if *turned { [b, a] } else { [a, b] });
    let n = sides.len();
    for row in rows {
        // (its two faces in the order they were picked)
        let [one, two] = row.joint.faces;
        let swapped = TackJoint { path: row.joint.path.clone(), faces: [two, one] };
        let Some(i) = sides.iter().position(|(side, _)| same(side, &row.joint) || same(side, &swapped)) else { continue };
        let [Some([_, before]), Some([start, end]), Some([after, _])] = [(i + n - 1) % n, i, (i + 1) % n].map(|k| walk(&sides[k])) else { continue };
        let mut stops = [apart(before, start) > TOUCH, apart(end, after) > TOUCH];
        if stops == [true; 2] {
            continue;
        }
        let (joint, turned) = sides[i].clone();
        if turned {
            stops.reverse();
        }
        let (first, on) = sides.split_at(i);
        *row = Row { round: on.iter().chain(first).cloned().collect(), stops, why: row.why, far: row.far, ..Row::of(joint) };
    }
}

/// The joints round the foot the picks of `s` name ([`foot_sides`]): along each straight side the runs
/// found between the parts, round a rounded corner the foot's edge.
fn foot_joints<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)]) -> Option<Vec<TackJoint<'a>>> {
    joints_round(&foot_pick(s, parts)?, parts)
}

/// The joint the picks of `s` name, as a fillet reads them.
fn foot_pick(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<FilletPick> {
    fillet_joints(&picked(s, "line", parts).ok()?, parts).0.into_iter().next()
}

/// [`foot_joints`] from the joint `pick` on.
fn joints_round<'a>(pick: &FilletPick, parts: &[(&str, &'a Body)]) -> Option<Vec<TackJoint<'a>>> {
    let mut found: Vec<(usize, Vec<FoundJoint>)> = Vec::new();
    let mut out = Vec::new();
    for side in foot_sides(pick, parts, RADIUS)?.into_iter().flatten() {
        let (at, [(part, face, _), (floor, under, up)]) = joint_faces(&side, parts)?;
        let pair = [parts[part].1, parts[floor].1];
        if !found.iter().any(|(f, _)| *f == floor) {
            found.push((floor, find_joints(pair, DEFAULT_REACH_MM).ok()?));
        }
        let between = |j: &FoundJoint| {
            j.kind == JointKind::InsideCorner && j.arc.is_none() && j.faces.iter().all(|f| f.face == if f.part == 0 { face } else { under })
        };
        let before = out.len();
        let runs = found.iter().filter(|(f, _)| *f == floor).flat_map(|(_, all)| all).filter(|j| between(j));
        out.extend(runs.filter_map(|j| TackJoint::found(pair, j).ok()));
        if out.len() == before {
            let foot = vsub(at[0], vscale(up, dot(vsub(at[0], at[1]), up)));
            out.push(TackJoint { path: edge_at(pair[0], face, foot)?, faces: [(pair[0], face), (pair[1], under)] });
        }
    }
    Some(out)
}

/// The `sides` round a splice made to meet end to end (W679): the roots of a groove, found as long as its outer edges,
/// each cut where it crosses the next, and a rounded corner between two sides laid as a side of its own.
fn meeting(mut sides: Vec<(TackJoint<'_>, bool)>) -> Vec<(TackJoint<'_>, bool)> {
    let Ok(tol) = zone_tolerance() else { return sides };
    let count = sides.len();
    let mut corners: Vec<(usize, TackJoint<'_>)> = Vec::new();
    for k in 0..count {
        let next = (k + 1) % count;
        let (Some([start, end, way]), Some([q, far, on])) = (walked(&sides[k]), walked(&sides[next])) else { continue };
        match line_turn([end, way], [q, on], tol) {
            Some(LineTurn::Meet(at)) if apart(at, end) < apart(start, end) && apart(at, q) < apart(q, far) => {
                end_at(&mut sides[k], true, at);
                end_at(&mut sides[next], false, at);
            }
            Some(LineTurn::Arc { center, axis, radius, angle }) => {
                let faces = [0, 1].map(|i| {
                    let ((body, one), (_, other)) = (sides[k].0.faces[i], sides[next].0.faces[i]);
                    face_between(body, one, other).map(|face| (body, face))
                });
                if let [Some(a), Some(b)] = faces {
                    let reference = vscale(vsub(end, center), 1.0 / radius);
                    let path = vec![ProfileCurve::Arc { center, axis, reference, radius, start: 0.0, end: angle }];
                    corners.push((k, TackJoint { path, faces: [a, b] }));
                }
            }
            _ => {}
        }
    }
    // (from the last on: the places before stay)
    for (k, corner) in corners.into_iter().rev() {
        sides.insert(k + 1, (corner, false));
    }
    sides
}

/// Where `side`, a straight one, starts and ends as it is walked, and its way.
fn walked((side, turned): &(TackJoint<'_>, bool)) -> Option<[P3; 3]> {
    let [ProfileCurve::Line { start, end }] = side.path[..] else { return None };
    let [start, end] = if *turned { [end, start] } else { [start, end] };
    Some([start, end, vunit(vsub(end, start))?])
}

/// Moves the end where straight `side` is walked to (`last`), or from, to `at`.
fn end_at((side, turned): &mut (TackJoint<'_>, bool), last: bool, at: P3) {
    if let [ProfileCurve::Line { start, end }] = &mut side.path[..] {
        *(if last == *turned { start } else { end }) = at;
    }
}

/// The round face of `body` between its faces `one` and `other`, beside both; the face itself where both are one.
fn face_between(body: &Body, one: usize, other: usize) -> Option<usize> {
    if one == other {
        return Some(one);
    }
    let edges: Vec<[u32; 2]> = (0..body.edge_count()).filter_map(|edge| body.topology().edge_face_pair(edge)).collect();
    let beside = |f: usize, g: usize| edges.iter().any(|on| on.contains(&(f as u32)) && on.contains(&(g as u32)));
    (0..body.face_count()).find(|&f| beside(f, one) && beside(f, other) && matches!(body.face_plane_normal(f), Ok(None)))
}

/// The edge of `face` nearest `p`, as lines and arcs.
fn edge_at(body: &Body, face: usize, p: P3) -> Option<Vec<ProfileCurve>> {
    let edges = body.edge_faces_and_points();
    let off = |k: usize| {
        let points: &[Vec3] = &edges[k].1;
        points.windows(2).map(|w| to_segment(p, [arr(w[0]), arr(w[1])])).fold(f64::INFINITY, f64::min)
    };
    let nearest = (0..edges.len()).filter(|&k| edges[k].0.contains(&(face as u32))).min_by(|&a, &b| off(a).total_cmp(&off(b)))?;
    let edge = body.edge_exact(nearest)?;
    curve_pieces(edge.parameters(), edge.interval).ok()
}

/// The joints on every outer side of the splice the picks of `s` name (two plates, bars or box sections
/// end to end): the flush joints no other one lies farther out than.
fn splice_joints<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)]) -> Option<Vec<TackJoint<'a>>> {
    let (pair, joints, _) = joints_between(s, parts, None, "a splice's tacks need its two parts").ok()?;
    if joints.first()?.kind != JointKind::Flush {
        return None;
    }
    let mut all = find_joints(pair, DEFAULT_REACH_MM).ok()?;
    all.retain(|j| j.kind == JointKind::Flush && j.arc.is_none());
    let mid = |j: &FoundJoint| vscale(vadd(j.path[0], j.path[1]), 0.5);
    let outer = |j: &&FoundJoint| all.iter().all(|i| dot(vsub(mid(i), mid(j)), j.air) <= TOUCH);
    let mut read = None;
    all.iter().filter(outer).map(|j| tack_joint(false, pair, j, Click::Alone, &mut read).ok().map(|(joint, _)| joint)).collect()
}

/// The joints behind those of [`splice_joints`], each through its own wall, and whether the picks name one of them. `None` where a
/// side has none, or has another outer side behind it (solid parts).
fn bore_joints<'a>(s: &WeldSettings, parts: &[(&str, &'a Body)]) -> Option<(Vec<TackJoint<'a>>, bool)> {
    let outside = splice_joints(s, parts)?;
    let (pair, joints, order) = joints_between(s, parts, None, "a splice's tacks need its two parts").ok()?;
    let mut read = None;
    let all = find_joints(pair, DEFAULT_REACH_MM).ok()?;
    let mut inside: Vec<TackJoint<'a>> = Vec::new();
    let on = |joint: &TackJoint<'_>, j: &FoundJoint| {
        j.faces.iter().all(|f| joint.faces.iter().any(|(body, face)| std::ptr::eq(*body, pair[f.part]) && *face == f.face))
    };
    // (the outer sides as the splice's: no joint lies farther out)
    let flush: Vec<&FoundJoint> = all.iter().filter(|j| j.kind == JointKind::Flush && j.arc.is_none()).collect();
    let mid = |j: &FoundJoint| vscale(vadd(j.path[0], j.path[1]), 0.5);
    let is_outer = |j: &FoundJoint| flush.iter().all(|i| dot(vsub(mid(i), mid(j)), j.air) <= TOUCH);
    for j in flush.iter().filter(|j| is_outer(j)) {
        let (joint, why) = tack_joint(true, pair, j, Click::Alone, &mut read).ok()?;
        if why.is_some() || outside.iter().any(|side| same(side, &joint)) || flush.iter().any(|o| is_outer(o) && on(&joint, o)) {
            return None;
        }
        inside.push(joint);
    }
    let first = joints.first()?;
    let beside = |p: &Picked| p.edge || first.faces.iter().any(|f| order[f.part] == p.part && f.face == p.index);
    let by_pick = ["line", "area"].into_iter().filter_map(|group| picked(s, group, parts).ok()).flatten().any(|p| beside(&p));
    let clicked = by_pick && inside.iter().any(|joint| on(joint, first));
    Some((inside, clicked))
}

/// The rows of tacks along `sides` ([`around`]), laid as along one path round them; at points each tack lies
/// on the side nearest it. Each row knows the sides from its own on: a tack that reaches past a corner stays where
/// it was set and bends round it (AlexanderMech, 24 Dec 2026; [`crate::weld_tack::tacks_at`]).
pub(super) fn laid_around<'a>(sides: Vec<(TackJoint<'a>, bool)>, placement: &TackPlacement) -> Result<Vec<Row<'a>>> {
    let long = sides.iter().map(|(side, _)| path_length(&side.path)).collect::<std::result::Result<Vec<f64>, TackRefusal>>()?;
    let turned: Vec<bool> = sides.iter().map(|(_, turned)| *turned).collect();
    let mut laid = match placement {
        TackPlacement::Points { .. } => None,
        _ => Some(spread(&long, &turned, placement)?),
    };
    let row = |(i, (joint, _)): (usize, &(TackJoint<'a>, bool))| {
        // (clipped at no end: only what overlaps is told)
        let laid = laid.as_mut().map(|laid| clip([f64::NEG_INFINITY, f64::INFINITY], std::mem::take(&mut laid[i])));
        let (before, on) = sides.split_at(i);
        Row { laid, round: on.iter().chain(before).cloned().collect(), ..Row::of(joint.clone()) }
    };
    Ok(sides.iter().enumerate().map(row).collect())
}

/// Where the tacks of `placement` lie on each of the sides `long`, walked one after the other: by count
/// spread evenly round them, half a step in from the first side's corner, else every pitch. Each is laid on the
/// side its middle lies on, running on past that side's end where it reaches round a corner.
fn spread(long: &[f64], turned: &[bool], placement: &TackPlacement) -> std::result::Result<Vec<Vec<[f64; 2]>>, TackRefusal> {
    let round: f64 = long.iter().sum();
    let half = placement.length() / 2.0;
    let (spans, _) = tack_spans(round, placement)?;
    let step = round / spans.len().max(1) as f64;
    let mut out = vec![Vec::new(); long.len()];
    for (k, [a, b]) in spans.iter().enumerate() {
        let middle = if matches!(placement, TackPlacement::Count { .. }) { (k as f64 + 0.5) * step } else { (a + b) / 2.0 };
        let mut from = 0.0;
        for (i, &side) in long.iter().enumerate() {
            if middle <= from + side || i + 1 == long.len() {
                let at = (middle - from).min(side);
                let at = if turned[i] { side - at } else { at };
                out[i].push([at - half, at + half]);
                break;
            }
            from += side;
        }
    }
    Ok(out)
}

