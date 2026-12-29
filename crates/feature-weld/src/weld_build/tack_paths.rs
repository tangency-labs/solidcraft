//! Tacks on a joint that is not one straight run or one round foot (B35-8, B46-13, hunt 13's rim): in
//! several stretches with openings between them (a round foot's too), along any edge two faces share, and round a bar loose in
//! its hole.

use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::curves::reversed_metadata;
use solidcraft_kernel::profiles::{ProfileCurve, curve_pieces, zone_tolerance};

use super::tacks::{ends, same};
use super::{Result, Ring, Row, TOUCH, arr, direct, dot, ring_at, ring_feet, ring_foot, run_length, to_segment, vadd, vscale, vsub, vunit};
use crate::weld_joints::{FoundJoint, JointKind};
use crate::weld_surfacing::whole_face;
use crate::weld_tack::{
    LaidTacks, RADIUS, TackJoint, TackNotice, TackPlacement, TackRefusal, clip, laid_along, path_length, point_along, tack_spans,
};

type P3 = [f64; 3];

/// `rows` with every joint an opening cuts (a mouse hole, a slot, a notch, the room between two feet) in all
/// its stretches, the tacks of `placement` laid along them as one row. `all`: the joints found between the
/// parts `pair`.
pub(super) fn over_openings<'a>(pair: [&'a Body; 2], all: &[FoundJoint], rows: Vec<Row<'a>>, placement: &TackPlacement) -> Result<Vec<Row<'a>>> {
    let mut out: Vec<Row<'a>> = Vec::new();
    for row in rows {
        // (a stretch picked too is in the row of the first one)
        if let Some(one) = out.iter_mut().find(|one| same(&one.joint, &row.joint)) {
            one.why = one.why.or(row.why);
            continue;
        }
        let (joints, places): (Vec<TackJoint<'a>>, Vec<[f64; 2]>) = stretches(pair, all, &row.joint).into_iter().unzip();
        if joints.len() < 2 {
            out.push(row);
            continue;
        }
        for (k, (joint, laid)) in joints.into_iter().zip(laid(&places, placement)?).enumerate() {
            out.push(Row { laid, why: row.why.filter(|_| k == 0), far: row.far, ..Row::of(joint) });
        }
    }
    Ok(out)
}

/// The stretches of joint `at` among `all`: those on its line that open the same way, in order along it and
/// running its way, each with where it starts and ends along the line from `at`'s start. In a groove (a V, a
/// bevel) `at` lies midway between the sides, on none of `all`: its stretches are those of the joint at its
/// root. None where neither is found.
fn stretches<'a>(pair: [&'a Body; 2], all: &[FoundJoint], at: &TackJoint<'a>) -> Vec<(TackJoint<'a>, [f64; 2])> {
    let as_tacked = |j: &FoundJoint| TackJoint::found(pair, j).ok();
    let straight = || all.iter().filter(|j| j.arc.is_none());
    let Some(mut line) = ends(&at.path) else { return Vec::new() };
    let found = straight().find(|j| as_tacked(j).is_some_and(|j| same(&j, at)));
    let root = if found.is_none() { root_of(all, line) } else { None };
    let Some(own) = found.or(root) else { return Vec::new() };
    if root.is_some() {
        let [p, q] = own.path;
        line = if dot(vsub(q, p), vsub(line[1], line[0])) < 0.0 { [q, p] } else { [p, q] };
    }
    let [start, end] = line;
    let Some(way) = vunit(vsub(end, start)) else { return Vec::new() };
    let place = |p: P3| dot(vsub(p, start), way);
    let on_line = |p: &P3| to_segment(*p, [vadd(start, vscale(way, place(*p))); 2]) <= TOUCH;
    let long = place(end);
    let mut found: Vec<(TackJoint<'a>, [f64; 2])> = Vec::new();
    for j in straight().filter(|j| j.kind == own.kind && dot(j.air, own.air) > 1.0 - 1e-6 && j.path.iter().all(on_line)) {
        let [p, q] = j.path;
        let path = if place(q) < place(p) { [q, p] } else { [p, q] };
        let run = path.map(place);
        // (the same run found by the other part's edge)
        if !std::ptr::eq(j, own) && run[1] > TOUCH && run[0] < long - TOUCH {
            continue;
        }
        found.extend(as_tacked(&FoundJoint { path, ..j.clone() }).map(|joint| (joint, run)));
    }
    found.sort_by(|x, y| x.1[0].total_cmp(&y.1[0]));
    let mut last = f64::NEG_INFINITY;
    found.retain(|(_, run)| {
        let clear = run[0] > last - TOUCH;
        if clear {
            last = run[1];
        }
        clear
    });
    if root.is_some() {
        return found.into_iter().filter_map(|(joint, run)| Some((in_groove(at, &joint)?, run))).collect();
    }
    found
}

/// `p` on the line through `line`.
fn onto([start, end]: [P3; 2], p: P3) -> Option<P3> {
    let way = vunit(vsub(end, start))?;
    Some(vadd(start, vscale(way, dot(vsub(p, start), way))))
}

/// The flush joint of `all` at the root of the groove whose middle line is `line`: the nearest that runs
/// beside it from end to end.
fn root_of(all: &[FoundJoint], line: [P3; 2]) -> Option<&FoundJoint> {
    let off = |p: P3, q: P3| to_segment(p, [q; 2]);
    let beside = |j: &&FoundJoint| {
        let [Some(p), Some(q)] = j.path.map(|p| onto(line, p)) else { return false };
        let ends = |a: P3, b: P3| off(a, line[0]) <= TOUCH && off(b, line[1]) <= TOUCH;
        ends(p, q) || ends(q, p)
    };
    let away = |j: &FoundJoint| off(j.path[0], line[0]).min(off(j.path[0], line[1]));
    all.iter().filter(|j| j.arc.is_none() && j.kind == JointKind::Flush).filter(beside).min_by(|x, y| away(x).total_cmp(&away(y)))
}

/// The groove joint `at` carried on to the stretch `root` of the joint at its root: its line there, between
/// the parts of its two sides that lie there.
fn in_groove<'a>(at: &TackJoint<'a>, root: &TackJoint<'a>) -> Option<TackJoint<'a>> {
    let line = ends(&at.path)?;
    let [p, q] = ends(&root.path)?;
    let (start, end) = (onto(line, p)?, onto(line, q)?);
    let middle = vscale(vadd(start, end), 0.5);
    let faces = at.faces.map(|(body, side)| (body, in_plane_at(body, side, middle)));
    Some(TackJoint { path: vec![ProfileCurve::Line { start, end }], faces })
}

/// The face of `body` nearest `p` among those in the plane of its flat face `side`: an opening across a
/// groove's side leaves it in several.
pub(super) fn in_plane_at(body: &Body, side: usize, p: P3) -> usize {
    let nearest = |f: usize| body.closest_to_point(&[f], &[], p).ok().flatten();
    // (a disc an import keeps as a revolution is flat to the kernel, and has no plane of its own: any point of it tells its
    // plane, and one inside it the kernel may not give)
    let on_plane = |f: usize| body.planar_face(f).map(|plane| arr(plane.origin)).or_else(|| nearest(f).map(|near| near.to));
    let plane = |f: usize| Some((body.face_plane_normal(f).ok().flatten()?.value, on_plane(f)?));
    let Some((n, on)) = plane(side) else { return side };
    let off = |f: usize| nearest(f).map_or(f64::INFINITY, |near| near.distance);
    let level = |f: &usize| *f != side && plane(*f).is_some_and(|(m, q)| dot(n, m) > 1.0 - 1e-6 && dot(vsub(q, on), n).abs() <= TOUCH);
    let others = (0..body.face_count()).filter(level).map(|f| (off(f), f));
    others.fold((off(side), side), |best, one| if one.0 < best.0 { one } else { best }).1
}

/// The arcs of the round foot the joint named by `pair` on the faces `on` runs along, as angles, where
/// openings leave it in more than one (one arc, or a slit: [`super::rolled::foot`]). `gap`: how far the foot stands
/// off the flat face.
pub(super) fn arcs(pair: [P3; 2], on: [(usize, usize, P3); 2], parts: &[(&str, &Body)], gap: f64) -> Option<(Ring, Vec<[f64; 2]>)> {
    let ring = ring_at(pair, on, parts)?;
    let (runs, slits) = direct::ring_runs_off([on[ring.flat], on[1 - ring.flat]].map(|(part, ..)| parts[part].1), &ring, gap)?;
    (runs.len() > 1 && slits.is_empty()).then_some((ring, runs))
}

/// The rows of tacks along [`arcs`], as [`over_openings`] lays them. `None` where there are none, or the
/// wall picked is not beside them all (a skin in pieces).
pub(super) fn round_rows<'a>(
    pair: [P3; 2],
    on: [(usize, usize, P3); 2],
    parts: &[(&str, &'a Body)],
    placement: &TackPlacement,
) -> Option<std::result::Result<Vec<Row<'a>>, TackRefusal>> {
    let (Ring { n, centre, radius, y, z, flat, .. }, runs) = arcs(pair, on, parts, 0.0)?;
    let faces = on.map(|(part, face, _)| (parts[part].1, face));
    let (body, wall) = faces[1 - flat];
    let beside = |&[a, b]: &[f64; 2]| {
        let up = vadd(ring_foot(centre, radius, y, z, 0.5 * (a + b)).0, vscale(n, 2.0 * TOUCH));
        body.closest_to_point(&[wall], &[], up).ok().flatten().is_some_and(|near| near.distance <= TOUCH)
    };
    if !runs.iter().all(beside) {
        return None;
    }
    let first = runs.first()?[0];
    let places: Vec<[f64; 2]> = runs.iter().map(|run| run.map(|turn| (turn - first) * radius)).collect();
    let row = |([start, end], laid): ([f64; 2], Option<LaidTacks>)| {
        let path = vec![ProfileCurve::Arc { center: centre, axis: n, reference: y, radius, start, end }];
        Row { laid, ..Row::of(TackJoint { path, faces }) }
    };
    Some(laid(&places, placement).map(|laid| runs.into_iter().zip(laid).map(row).collect()))
}

/// [`along`], or none for tacks at points: each goes on the stretch nearest it, as on several joints.
fn laid(places: &[[f64; 2]], placement: &TackPlacement) -> std::result::Result<Vec<Option<LaidTacks>>, TackRefusal> {
    Ok(match placement {
        TackPlacement::Points { .. } => vec![None; places.len()],
        _ => along(places, placement)?.into_iter().map(Some).collect(),
    })
}

/// Where the tacks of `placement` (by pitch or by count) lie on each of the stretches `places` of one path.
/// By pitch the row runs on over the openings, as an intermittent fillet's does; a tack whose middle lies
/// over one is left out and told, but for the first, which goes on the nearest stretch. By count every tack
/// is laid, spread along the stretches as if no opening lay between them, on the nearest one it fits. A
/// tack that would run over an opening's edge is moved off it, and told.
fn along(places: &[[f64; 2]], placement: &TackPlacement) -> std::result::Result<Vec<LaidTacks>, TackRefusal> {
    let by_count = matches!(placement, TackPlacement::Count { .. });
    // each stretch: where it starts along the row, and its length
    let first = places.first().map_or(0.0, |run| run[0]);
    let mut sum = 0.0;
    let mut runs: Vec<(f64, f64)> = Vec::new();
    for [a, b] in places {
        runs.push((if by_count { sum } else { a - first }, b - a));
        sum += b - a;
    }
    let (spans, _) = tack_spans(runs.last().map_or(0.0, |(from, long)| from + long), placement)?;
    let half = placement.length() / 2.0;
    let fits = |&(_, long): &(f64, f64)| long + TOUCH >= 2.0 * half;
    let any = runs.iter().any(fits);
    let mut out: Vec<Vec<[f64; 2]>> = vec![Vec::new(); runs.len()];
    let mut moved: Vec<Vec<TackNotice>> = vec![Vec::new(); runs.len()];
    let mut left = 0;
    for (k, [a, b]) in spans.into_iter().enumerate() {
        let middle = (a + b) / 2.0;
        // on each stretch: how far the tack moves to lie on it, and its middle there
        let laid = |&(from, long): &(f64, f64)| {
            let room = half.min(long / 2.0);
            let at = (middle - from).max(room).min(long - room);
            ((middle - from - at).abs(), at)
        };
        let under = |&(from, long): &(f64, f64)| middle > from - TOUCH && middle < from + long + TOUCH;
        let takes = |run: &(f64, f64)| if by_count { !any || fits(run) } else { under(run) };
        let nearest = |on: &dyn Fn(&(f64, f64)) -> bool| {
            let runs = runs.iter().enumerate().filter(|(_, run)| on(run)).map(|(i, run)| (i, laid(run)));
            runs.min_by(|x, y| x.1.0.total_cmp(&y.1.0))
        };
        match nearest(&takes).or_else(|| if k == 0 { nearest(&|_| true) } else { None }) {
            Some((i, (by, at))) => {
                if by > TOUCH {
                    moved[i].push(TackNotice::OffOpening { tack: out[i].len(), by });
                }
                out[i].push([at - half, at + half]);
            }
            None => left += 1,
        }
    }
    let on_stretch = |((spans, (_, long)), moved): ((Vec<[f64; 2]>, &(f64, f64)), Vec<TackNotice>)| {
        let (spans, mut told) = clip([0.0, *long], spans);
        told.extend(moved);
        (spans, told)
    };
    let mut laid: Vec<LaidTacks> = out.into_iter().zip(&runs).zip(moved).map(on_stretch).collect();
    if left > 0
        && let Some((_, told)) = laid.first_mut()
    {
        told.push(TackNotice::Opening { tack: 0, left });
    }
    Ok(laid)
}

/// Whether all of `points` lie on the faces `faces` of `body`.
fn lies(body: &Body, faces: &[usize], points: &[Vec3]) -> bool {
    points.iter().all(|p| faces.iter().any(|&f| body.point_lies_on_face(f, *p, TOUCH).ok().flatten().is_some()))
}

/// `piece` from its end to its start.
fn turned(piece: ProfileCurve) -> ProfileCurve {
    match piece {
        ProfileCurve::Line { start, end } => ProfileCurve::Line { start: end, end: start },
        ProfileCurve::Arc { center, axis, reference, radius, start, end } => {
            ProfileCurve::Arc { center, axis: vscale(axis, -1.0), reference, radius, start: -end, end: -start }
        }
        ProfileCurve::Nurbs { degree, mut points, knots } => {
            points.reverse();
            // (the weights lie in the points)
            ProfileCurve::Nurbs { degree, points, knots: reversed_metadata(&knots, &[]).0 }
        }
    }
}

/// The edges of the faces `walls` of `body` on the faces `seats` of `other` that run on into each other, `edge`
/// among them: each as its pieces, all of them end to end. Read from the first of them, so that any one of them
/// clicked gives the same run. And whether another such edge starts within [`TOUCH`] of an end of the run, but not on
/// it: no tack path goes over that.
fn whole_run(body: &Body, edge: usize, walls: &[usize], other: &Body, seats: &[usize]) -> Option<(Vec<Vec<ProfileCurve>>, bool)> {
    let tol = zone_tolerance().ok()?;
    let mut left: Vec<(usize, Vec<ProfileCurve>)> = Vec::new();
    for (e, (faces, points)) in body.edge_faces_and_points().iter().enumerate() {
        if points.len() > 1 && faces.iter().any(|&f| walls.contains(&(f as usize))) && lies(other, seats, points) {
            let exact = body.edge_exact(e)?;
            left.push((e, curve_pieces(exact.parameters(), exact.interval).ok()?));
        }
    }
    while !left.is_empty() {
        let (first, pieces) = left.remove(0);
        let (mut named, mut run) = (first == edge, vec![pieces]);
        let apart = loop {
            let (from, to) = (ends(run.first()?)?[0], ends(run.last()?)?[1]);
            // the next edge: its place in `left`, whether it goes on after the last, and whether it is turned
            let next = left.iter().enumerate().find_map(|(k, (_, pieces))| {
                let [a, b] = ends(pieces)?;
                let ways = [(to, a, true, false), (to, b, true, true), (from, b, false, false), (from, a, false, true)];
                ways.into_iter().find(|&(p, q, ..)| run_length([p, q]) <= tol).map(|(_, _, after, back)| (k, after, back))
            });
            let Some((k, after, back)) = next else {
                let mut starts = left.iter().filter_map(|(_, pieces)| ends(pieces)).flatten();
                break starts.any(|p| run_length([p, from]) <= TOUCH || run_length([p, to]) <= TOUCH);
            };
            let (e, pieces) = left.remove(k);
            named |= e == edge;
            let pieces = if back { pieces.into_iter().rev().map(turned).collect() } else { pieces };
            let place = if after { run.len() } else { 0 };
            run.insert(place, pieces);
        };
        if named {
            return Some((run, apart));
        }
    }
    None
}

/// The rows of tacks along the whole run that edge `edge` of part `part`, between the faces `on`, is a piece of:
/// on past the line where the side of half a cone closes, or the side of a round part the joint lies on
/// ([`whole_face`], W567). One row, but a row a tack where one of the two faces is in pieces, so that each has the
/// piece at its own place. `None` for an edge that is all of its run, between faces in one piece.
/// shortcut: at points, a tack that reaches over such a line is cut there and told; upgrade when a user asks.
pub(super) fn run_rows<'a>(
    (part, edge): (usize, usize),
    on: [(usize, usize, P3); 2],
    parts: &[(&str, &'a Body)],
    placement: &TackPlacement,
) -> Option<std::result::Result<LaidRows<'a>, TackRefusal>> {
    let faces = on.map(|(k, face, _)| (parts[k].1, whole_face(parts[k].1, face)));
    let own = usize::from(on[0].0 != part);
    let ((body, walls), (other, seats)) = (&faces[own], &faces[1 - own]);
    let (run, apart) = whole_run(body, edge, walls, other, seats)?;
    let whole = walls.len() == 1 && seats.len() == 1;
    if whole && run.len() == 1 && !apart {
        return None;
    }
    let row = |path: Vec<ProfileCurve>, at: f64, laid: Option<LaidTacks>| -> std::result::Result<Row<'a>, TackRefusal> {
        let p = point_along(&path, at)?;
        let nearest = |(body, pieces): &(&'a Body, Vec<usize>)| {
            let off = |f: usize| body.closest_to_point(&[f], &[], p).ok().flatten().map_or(f64::INFINITY, |near| near.distance);
            (*body, pieces.iter().copied().min_by(|&a, &b| off(a).total_cmp(&off(b))).unwrap_or(pieces[0]))
        };
        Ok(Row { laid, ..Row::of(TackJoint { path, faces: [nearest(&faces[0]), nearest(&faces[1])] }) })
    };
    let path = run.concat();
    let laid = || -> std::result::Result<LaidRows<'a>, TackRefusal> {
        if whole {
            return Ok((vec![row(path, 0.0, None)?], Vec::new(), apart));
        }
        let mut rows = Vec::new();
        if let TackPlacement::Points { .. } = placement {
            for edge in run {
                let middle = path_length(&edge)? / 2.0;
                rows.push(row(edge, middle, None)?);
            }
            return Ok((rows, Vec::new(), apart));
        }
        let (spans, told) = laid_along(&path, placement)?;
        for [a, b] in spans {
            rows.push(row(path.clone(), 0.5 * (a + b), Some((vec![[a, b]], Vec::new())))?);
        }
        Ok((rows, told, apart))
    };
    Some(laid())
}

/// Rows of tacks, what is told of them, counted over the rows, and whether the joint goes on past their run along an
/// edge that does not start right on its end.
type LaidRows<'a> = (Vec<Row<'a>>, Vec<TackNotice>, bool);

/// The edge the two faces of the joint named by `pair` (each point's part and face in `on`) share: one of
/// either face that lies on the other all along ([`whole_face`]), the nearest to the points. Its part and index.
pub(super) fn shared_edge(pair: [P3; 2], on: [(usize, usize, P3); 2], parts: &[(&str, &Body)]) -> Option<(usize, usize)> {
    let mut best: Option<(f64, (usize, usize))> = None;
    for (k, (part, face, _)) in on.into_iter().enumerate() {
        let (other, beside, _) = on[1 - k];
        let other = parts[other].1;
        let (walls, seats) = (whole_face(parts[part].1, face), whole_face(other, beside));
        for (i, (faces, points)) in parts[part].1.edge_faces_and_points().iter().enumerate() {
            if !faces.iter().any(|&f| walls.contains(&(f as usize))) || points.len() < 2 {
                continue;
            }
            let off = |p: P3| points.windows(2).map(|w| to_segment(p, [arr(w[0]), arr(w[1])])).fold(f64::INFINITY, f64::min);
            let off = off(pair[0]) + off(pair[1]);
            if best.is_some_and(|(least, _)| least <= off) || !lies(other, &seats, points) {
                continue;
            }
            best = Some((off, (part, i)));
        }
    }
    best.map(|(_, edge)| edge)
}

/// The ring round a bar or tube loose in its hole, a cap loose in a tube, or a tube standing off its plate:
/// where all the way round both faces lie within a tack's radius of the circle the wall draws on the flat
/// face's plane. Each tack bridges the gap it finds there, or is refused by it.
pub(super) fn open_ring(pair: [P3; 2], on: [(usize, usize, P3); 2], parts: &[(&str, &Body)]) -> Option<Ring> {
    let ring = ring_at(pair, on, parts)?;
    let off = |k: usize, p: P3| {
        let (part, face, _) = on[k];
        let near = parts[part].1.closest_to_point(&[face], &[], p).ok().flatten()?;
        (near.distance <= RADIUS).then_some(vsub(near.to, p))
    };
    // (the wall straight over or under the place: a post's rounded corner is no ring)
    let over = |by: P3| {
        let aside = vsub(by, vscale(ring.n, dot(by, ring.n)));
        dot(aside, aside).sqrt() <= TOUCH
    };
    let near = |&(p, _): &(P3, P3)| off(ring.flat, p).is_some() && off(1 - ring.flat, p).is_some_and(over);
    ring_feet(ring.centre, ring.radius, ring.y, ring.z).iter().all(near).then_some(ring)
}
