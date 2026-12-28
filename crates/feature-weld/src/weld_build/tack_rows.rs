//! The rows of tacks a tack weld lays, one along each joint its picks name: joints between more than two
//! parts (#24180 B26-1), and tacks kept clear of the other parts standing on their joint (B26-6).

use solidcraft_kernel::{Body, EdgeCurveKind, open_stretches_among};

use super::{
    BuiltWeld, INSIDE_SHARE, NEIGHBOUR_REACH, Picked, Result, WeldBuildRefusal, WeldNotice, arr, box_beyond, boxes_beyond, boxes_cross,
    cut_to_spans, distance_within, dot, instances_told, left_out, named, names_joint, out_of_parts, picked, read_plate, shared_body, tacks,
    to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints};
use crate::weld_tack::{
    LaidTacks, RADIUS, TackJoint, TackNotice, TackPlacement, TackRefusal, clip, laid_along, path_length, place_along, point_along, point_spans,
    runs_closed, tacks_at,
};

type P3 = [f64; 3];

/// The groups a tack weld's edges and faces are picked in.
const GROUPS: [&str; 3] = ["line", "area", "groove"];

/// How often a tack is moved on along its joint for the next part in its way before that side is given up.
const MOVES: usize = 16;

/// How far a tack moved may read past the joint's end (mm): the rounding of the parts' own numbers.
const HAIR: f64 = 1e-6;

/// One joint of a tack weld.
pub(super) struct Row<'a> {
    pub joint: TackJoint<'a>,
    /// Why the other side asked for is not built.
    pub why: Option<&'static str>,
    /// Behind the joint the picks name (both sides asked).
    pub far: bool,
    /// The whole fillet beside a round bar lying on a flat face, whose lengths are its tacks, and its run.
    pub bar: Option<(Body, [P3; 2])>,
    /// Where its tacks lie, where that is not told by this joint alone (all around).
    pub laid: Option<LaidTacks>,
    /// All around: the joints from this one on, in the order walked ([`tacks::around`]), for a tack that reaches
    /// round a corner to the next.
    pub round: Vec<(TackJoint<'a>, bool)>,
    /// Whether no next side of `round` meets this joint at its start and at its end: a tack at a point is cut there.
    pub stops: [bool; 2],
}

/// Tacks laid: the bodies of each and its two ends; and what is told of them.
type Made = (Vec<(Vec<Body>, [P3; 2])>, Vec<TackNotice>);

/// [`Made`], a tack that does not build where it lies with why.
type Each = (Vec<(std::result::Result<Vec<Body>, TackRefusal>, [P3; 2])>, Vec<TackNotice>);

impl<'a> Row<'a> {
    pub(super) fn of(joint: TackJoint<'a>) -> Self {
        Self { joint, why: None, far: false, bar: None, laid: None, round: Vec::new(), stops: [false; 2] }
    }

    /// The tacks `laid` along this joint, its thinner part `sheet` thick ([`tacks::thinner`]).
    fn tacks(&self, laid: LaidTacks, sheet: f64) -> Result<Made> {
        let Some((bead, run)) = &self.bar else {
            let made = tacks_at(&self.joint, &self.round, laid, sheet)?;
            return Ok((made.bodies.into_iter().map(|body| vec![body]).zip(made.places).collect(), made.notices));
        };
        let (path, (spans, told)) = (&self.joint.path, laid);
        let long = path_length(path)?;
        let mut out = Vec::new();
        for [a, b] in spans {
            out.push((cut_to_spans(vec![bead.clone()], *run, &[[a / long, b / long]])?, [point_along(path, a)?, point_along(path, b)?]));
        }
        Ok((out, told))
    }

    /// [`Row::tacks`], but a tack refused at its place is told apart and the others are laid.
    fn each(&self, laid: LaidTacks, sheet: f64) -> Result<Each> {
        let lone = |e: &WeldBuildRefusal| matches!(e, WeldBuildRefusal::Tack(why) if why.of_one_tack());
        match self.tacks(laid.clone(), sheet) {
            Ok((made, told)) => return Ok((made.into_iter().map(|(bodies, place)| (Ok(bodies), place)).collect(), told)),
            Err(e) if !lone(&e) => return Err(e),
            Err(_) => {}
        }
        let (spans, mut told) = laid;
        let mut out = Vec::new();
        for (tack, [a, b]) in spans.into_iter().enumerate() {
            match self.tacks((vec![[a, b]], Vec::new()), sheet) {
                Ok((made, own)) => {
                    told.extend(own.into_iter().map(|notice| notice.counted_on(tack)));
                    out.extend(made.into_iter().map(|(bodies, place)| (Ok(bodies), place)));
                }
                Err(WeldBuildRefusal::Tack(why)) if why.of_one_tack() => {
                    let path = &self.joint.path;
                    out.push((Err(why.counted_on(tack)), [point_along(path, a)?, point_along(path, b)?]));
                }
                Err(e) => return Err(e),
            }
        }
        Ok((out, told))
    }

    /// The stretch of the joint that `others` take of the tack `half` to each side of `mid`; `None` where
    /// it is clear of them.
    fn met(&self, mid: f64, half: f64, sheet: f64, others: &[(&str, &Body)]) -> Result<Option<[f64; 2]>> {
        let path = &self.joint.path;
        let at = point_along(path, mid)?;
        // (beside a bar the tack lies as far off the joint as the bar is round)
        let beside = |part: &Body| self.bar.is_some() || !box_beyond(part, at, half.max(RADIUS));
        let near: Vec<&Body> = others.iter().map(|(_, part)| *part).filter(|part| beside(part)).collect();
        if near.is_empty() {
            return Ok(None);
        }
        let round = runs_closed(path)?.then_some(path_length(path)?);
        let (made, _) = self.tacks((vec![[mid - half, mid + half]], Vec::new()), sheet)?;
        let mut met: Option<[f64; 2]> = None;
        for body in made.iter().flat_map(|(bodies, _)| bodies) {
            let least = INSIDE_SHARE * body.volume_at(1e-9).unwrap_or(0.0);
            let shared = near.iter().filter_map(|part| shared_body(body, part));
            for common in shared.filter(|common| common.volume_at(1e-9).is_some_and(|v| v > least)) {
                for p in common.edge_faces_and_points().iter().flat_map(|(_, points)| points) {
                    let off = place_along(path, arr(*p))? - mid;
                    // (round a ring the shorter way)
                    let place = mid + round.map_or(off, |long| (off + long / 2.0).rem_euclid(long) - long / 2.0);
                    met = Some(met.map_or([place; 2], |[lo, hi]| [lo.min(place), hi.max(place)]));
                }
            }
        }
        Ok(met)
    }

    /// `laid` with each tack that one of `others` stands in moved along the joint to the nearest place
    /// beside that part, told so. One that fits nowhere stays, and is cut.
    fn beside(&self, laid: LaidTacks, sheet: f64, others: &[(&str, &Body)]) -> Result<LaidTacks> {
        let (mut spans, mut told) = laid;
        let path = &self.joint.path;
        let (long, round) = (path_length(path)?, runs_closed(path)?);
        let mut moved = false;
        for tack in 0..spans.len() {
            let [a, b] = spans[tack];
            let (from, half) = ((a + b) / 2.0, (b - a) / 2.0);
            // (a tack that does not build here is told when it is laid)
            let Some(first) = self.met(from, half, sheet, others).ok().flatten() else { continue };
            let free = |back: bool| {
                let mut met = first;
                for _ in 0..MOVES {
                    let mid = if back { met[0] - half } else { met[1] + half };
                    if !round && (mid < half - HAIR || mid > long - half + HAIR) {
                        return None;
                    }
                    match self.met(mid, half, sheet, others).ok()? {
                        Some(next) => met = next,
                        None => return Some(mid),
                    }
                }
                None
            };
            let on_another = |mid: f64| {
                spans.iter().enumerate().any(|(i, [a, b])| i != tack && (mid - (a + b) / 2.0).abs() < half + (b - a) / 2.0 - HAIR)
            };
            let off = |mid: f64| (mid - from).abs();
            let to = [true, false]
                .into_iter()
                .filter_map(free)
                .min_by(|x, y| on_another(*x).cmp(&on_another(*y)).then(off(*x).total_cmp(&off(*y))));
            if let Some(mid) = to {
                told.push(TackNotice::Beside { tack, by: off(mid) });
                let mid = if round { mid.rem_euclid(long) } else { mid };
                spans[tack] = [mid - half, mid + half];
                moved = true;
            }
        }
        if moved {
            told.retain(|notice| !matches!(notice, TackNotice::Overlap { .. }));
            told.extend(clip([f64::NEG_INFINITY, f64::INFINITY], spans.clone()).1);
        }
        Ok((spans, told))
    }
}

/// `bodies` of one tack less what `others` take of them, and whether they took any.
fn cut_by(bodies: Vec<Body>, others: &[(&str, &Body)]) -> (Vec<Body>, bool) {
    if !others.iter().any(|(_, part)| bodies.iter().any(|body| boxes_cross(body, part))) {
        return (bodies, false);
    }
    let volume = |bodies: &[Body]| bodies.iter().filter_map(|body| body.volume_at(1e-9)).sum::<f64>();
    let whole = volume(&bodies);
    let left = out_of_parts(bodies, others);
    let cut = whole - volume(&left) > INSIDE_SHARE * whole;
    (left, cut)
}

/// The stretch of straight `run` that `bead` lies along: a bar's tacks go where it has a plate under it.
pub(super) fn under_bead(bead: &Body, run: [P3; 2]) -> [P3; 2] {
    let way = vsub(run[1], run[0]);
    let shares = bead.edge_faces_and_points();
    let shares = shares.iter().flat_map(|(_, points)| points).map(|p| dot(vsub(arr(*p), run[0]), way) / dot(way, way));
    let (lo, hi) = shares.fold((1.0_f64, 0.0_f64), |(lo, hi), t| (lo.min(t), hi.max(t)));
    let (lo, hi) = (lo.max(0.0), hi.min(1.0));
    if hi > lo { [lo, hi].map(|t| vadd(run[0], vscale(way, t))) } else { run }
}

/// Where the tacks of `placement` lie on each of `rows`: at points, each on the joint nearest it.
fn spans(rows: &[Row<'_>], placement: &TackPlacement) -> Result<Vec<LaidTacks>> {
    let TackPlacement::Points { length, points } = placement else {
        let along = |row: &Row<'_>| match &row.laid {
            Some(laid) => Ok(laid.clone()),
            None => laid_along(&row.joint.path, placement),
        };
        let mut out = rows.iter().map(along).collect::<std::result::Result<Vec<_>, TackRefusal>>()?;
        overlaps_told(rows, &mut out)?;
        return Ok(out);
    };
    let mut out = vec![LaidTacks::default(); rows.len()];
    // (on both sides, each side has its own tack at every point)
    for far in [false, true] {
        let side: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].far == far).collect();
        if side.is_empty() {
            continue;
        }
        let paths: Vec<_> = side.iter().map(|&i| rows[i].joint.path.clone()).collect();
        let round: Vec<[bool; 2]> = side.iter().map(|&i| rows[i].stops.map(|stops| !stops && !rows[i].round.is_empty())).collect();
        for (i, laid) in side.into_iter().zip(point_spans(&paths, &round, *length, points)?) {
            out[i] = laid;
        }
    }
    overlaps_told(rows, &mut out)?;
    Ok(out)
}

/// Tells in `laid`, where the tacks of `rows` lie, each two that overlap across a corner between two sides of a foot or
/// a splice: along one side [`clip`] has told them.
fn overlaps_told(rows: &[Row<'_>], laid: &mut [LaidTacks]) -> Result<()> {
    let mut over: Vec<(usize, usize)> = Vec::new();
    for (i, row) in rows.iter().enumerate().filter(|(_, row)| !row.round.is_empty()) {
        let long = row.round.iter().map(|(side, _)| path_length(&side.path)).collect::<std::result::Result<Vec<f64>, TackRefusal>>()?;
        let round: f64 = long.iter().sum();
        // (a tack of the `k`th side on from this one, which starts `from` on)
        let walked =
            |k: usize, from: f64, [a, b]: [f64; 2]| if row.round[k].1 { [from + long[k] - b, from + long[k] - a] } else { [from + a, from + b] };
        let reaches_past = |&(_, [a, b]): &(usize, [f64; 2])| a < -HAIR || b > long[0] + HAIR;
        let past: Vec<(usize, [f64; 2])> =
            laid[i].0.iter().copied().enumerate().filter(reaches_past).map(|(m, tack)| (m, walked(0, 0.0, tack))).collect();
        let mut from = long[0];
        for (k, (side, _)) in row.round.iter().enumerate().skip(1) {
            for j in (0..rows.len()).filter(|&j| j != i && rows[j].far == row.far && tacks::same(&rows[j].joint, side)) {
                for (n, &tack) in laid[j].0.iter().enumerate() {
                    let [c, d] = walked(k, from, tack);
                    // (round them either way)
                    let meets = |&&(_, [a, b]): &&(usize, [f64; 2])| [-round, 0.0, round].iter().any(|by| b.min(d + by) - a.max(c + by) > HAIR);
                    over.extend(past.iter().filter(meets).flat_map(|&(m, _)| [(i, m), (j, n)]));
                }
            }
            from += long[k];
        }
    }
    for (i, tack) in over {
        let notice = TackNotice::Overlap { tack };
        if !laid[i].1.contains(&notice) {
            laid[i].1.push(notice);
        }
    }
    Ok(())
}

/// The tacks of weld `s` laid along `rows`, numbered in that order over all of them, for its Instances to
/// skip and in what is told. One that does not fit where it lies is left out and told with why; all of them,
/// and the weld is refused. One that another part cuts is told too.
pub(super) fn laid(s: &WeldSettings, rows: &[Row<'_>], placement: &TackPlacement, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
    let _repeats = crate::weld_repeat::Repeats::start();
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let skipped = left_out(s);
    let mut places = Vec::new();
    let mut refused: Vec<TackRefusal> = Vec::new();
    // on the arrow side and on the other
    let (mut asked, mut there) = ([0_usize; 2], [0_usize; 2]);
    for (row, laid) in rows.iter().zip(spans(rows, placement)?) {
        built.notices.extend(row.why.map(|why| WeldNotice::OtherSideNotBuilt { why: why.to_owned() }));
        let own = |part: &Body| row.joint.faces.iter().any(|(body, _)| std::ptr::eq(*body, part));
        let others: Vec<(&str, &Body)> = parts.iter().copied().filter(|(_, part)| !own(part)).collect();
        let sheet = tacks::thinner(&row.joint);
        let before = places.len();
        let numbered = |refused: WeldBuildRefusal| match refused {
            WeldBuildRefusal::Tack(refused) => WeldBuildRefusal::Tack(refused.counted_on(before)),
            refused => refused,
        };
        let (made, mut told) = row.each(row.beside(laid, sheet, &others)?, sheet).map_err(numbered)?;
        for (bodies, place) in made {
            places.push(place);
            asked[usize::from(row.far)] += 1;
            if skipped.contains(&u32::try_from(places.len()).unwrap_or(u32::MAX)) {
                continue;
            }
            match bodies.map(|bodies| cut_by(bodies, &others)) {
                Ok((bodies, _)) if bodies.is_empty() => refused.push(TackRefusal::Buried { tack: places.len() - 1 }),
                Ok((bodies, cut)) => {
                    told.extend(cut.then(|| TackNotice::PartCut { tack: places.len() - 1 - before }));
                    built.bodies.extend(bodies);
                    there[usize::from(row.far)] += 1;
                }
                Err(why) => refused.push(why.counted_on(before)),
            }
        }
        built.notices.extend(told.into_iter().map(|notice| WeldNotice::Tack(notice.counted_on(before))));
    }
    built.notices.extend(refused.iter().map(|why| WeldNotice::Curved(format!("A tack is left out: {why}."))));
    if built.bodies.is_empty()
        && let Some(why) = refused.into_iter().next()
    {
        return Err(why.into());
    }
    if built.bodies.is_empty() && !places.is_empty() {
        return Err(WeldBuildRefusal::Picks("every tack is left out: untick one in Instances to skip"));
    }
    built.notices.extend((there != asked).then_some(WeldNotice::TacksLaid { asked, there }));
    built.notices.extend(instances_told(&places, &skipped));
    Ok(built)
}

/// Tack weld `s` as a weld for each two parts its picks join: a gusset's edges on the floor and on the wall,
/// the feet of two posts on one base. An edge joins the part beside it where it was clicked; faces pair up
/// as they meet. `None` where all are of the same two parts, or a pick lies beside no part.
pub(super) fn by_joint(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<WeldSettings>> {
    if s.weld_type != "tack" || s.stretch.is_some() || parts.len() < 3 {
        return None;
    }
    let mut all: Vec<Picked> = Vec::new();
    for group in GROUPS {
        all.extend(picked(s, group, parts).ok()?);
    }
    let clicked = named(&[&all]);
    if all.len() < 2 || (clicked.len() == 2 && all.iter().all(|p| !p.edge)) {
        return None;
    }
    let two = |a: usize, b: usize| [a.min(b), a.max(b)];
    // each pick with the two parts of a joint it names
    let mut links: Vec<(usize, [usize; 2])> = Vec::new();
    for (k, p) in all.iter().enumerate().filter(|(_, p)| p.edge) {
        links.push((k, two(p.part, partner(p, &clicked, parts)?)));
    }
    for (i, j) in face_pairs(&all, parts) {
        let pair = two(all[i].part, all[j].part);
        links.extend([(i, pair), (j, pair)]);
    }
    for (k, p) in all.iter().enumerate().filter(|(_, p)| !p.edge) {
        if links.iter().any(|(i, _)| *i == k) {
            continue;
        }
        // (a face that meets no other one picked: it names again the joints its part is in)
        let own: Vec<[usize; 2]> = links.iter().map(|(_, pair)| *pair).filter(|pair| pair.contains(&p.part)).collect();
        if own.is_empty() {
            links.push((k, two(p.part, partner(p, &clicked, parts)?)));
        }
        links.extend(own.into_iter().map(|pair| (k, pair)));
    }
    let mut pairs: Vec<[usize; 2]> = Vec::new();
    for (_, pair) in &links {
        if !pairs.contains(pair) {
            pairs.push(*pair);
        }
    }
    if pairs.len() < 2 {
        return None;
    }
    let one = |pair: &[usize; 2]| {
        let mut one = s.clone();
        let mut k = 0;
        for group in GROUPS {
            if let Some(picks) = one.picks.get_mut(group) {
                // (`picked` passes over the fixed points)
                picks.retain(|p| {
                    if p.point.is_some() {
                        return true;
                    }
                    k += 1;
                    links.contains(&(k - 1, *pair))
                });
            }
        }
        one
    };
    Some(pairs.iter().map(one).collect())
}

/// The part that pick `p` joins its own to: the nearest where it was clicked, but one picked too (of `clicked`)
/// whose joint runs along the edge picked before one that only lies nearer (a table under two plates).
fn partner(p: &Picked, clicked: &[usize], parts: &[(&str, &Body)]) -> Option<usize> {
    let q = p.at?;
    let nearest = |of: &dyn Fn(usize) -> bool| {
        (0..parts.len())
            .filter(|&i| i != p.part && of(i))
            .map(|i| (distance_within(parts[i].1, q, NEIGHBOUR_REACH), i))
            .filter(|(off, _)| *off <= NEIGHBOUR_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, i)| i)
    };
    let beside = nearest(&|_| true)?;
    if clicked.contains(&beside) {
        return Some(beside);
    }
    nearest(&|i| clicked.contains(&i) && along_joint(p, q, i, parts)).or(Some(beside))
}

/// Whether a joint with part `other` runs along the straight edge `p`, clicked at `q`.
fn along_joint(p: &Picked, q: P3, other: usize, parts: &[(&str, &Body)]) -> bool {
    let (body, beside) = (parts[p.part].1, parts[other].1);
    if !p.edge || boxes_beyond(body, beside, DEFAULT_REACH_MM) {
        return false;
    }
    let Some((faces, way)) = straight(body, p.index) else { return false };
    // (a tray's two walls: their undersides end side by side at the corner, not beside a click along one)
    let abreast = |j: &FoundJoint| {
        let along = vsub(j.path[1], j.path[0]);
        let (t, reach) = (dot(vsub(q, j.path[0]), along), DEFAULT_REACH_MM * dot(along, along).sqrt());
        t >= -reach && t <= dot(along, along) + reach
    };
    let names = |j: &FoundJoint| {
        runs_along(j, way)
            && abreast(j)
            && (to_segment(q, j.path) <= DEFAULT_REACH_MM
                || j.faces.iter().any(|f| f.part == 0 && faces.contains(&(f.face as u32)))
                || on_groove(p, other, j, parts))
    };
    find_joints([body, beside], DEFAULT_REACH_MM).is_ok_and(|joints| joints.iter().any(names))
}

/// The faces beside straight edge `edge` of `body` and its way; `None` for a curved one.
fn straight(body: &Body, edge: usize) -> Option<(Vec<u32>, P3)> {
    if !matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line) {
        return None;
    }
    let edges = body.edge_faces_and_points();
    let (faces, points) = edges.get(edge)?;
    Some((faces.clone(), vunit(vsub(arr(*points.last()?), arr(*points.first()?)))?))
}

/// Whether `joint` is straight and runs along `way`.
fn runs_along(joint: &FoundJoint, way: P3) -> bool {
    joint.arc.is_none() && vunit(vsub(joint.path[1], joint.path[0])).is_some_and(|d| dot(d, way).abs() > 1.0 - 1e-6)
}

/// Whether edge `p` is one of a groove's: along flush joint `joint` with part `other`, on a side of the
/// groove over it. A V's top edge lies farther from the root than a joint is looked for (B26-9).
pub(super) fn on_groove(p: &Picked, other: usize, joint: &FoundJoint, parts: &[(&str, &Body)]) -> bool {
    if !p.edge || joint.kind != JointKind::Flush {
        return false;
    }
    let body = parts[p.part].1;
    let Some((faces, _)) = straight(body, p.index).filter(|(_, way)| runs_along(joint, *way)) else { return false };
    let root = vscale(vadd(joint.path[0], joint.path[1]), 0.5);
    // (a U's flank ends above its round root)
    let near = p.at.is_some_and(|q| to_segment(q, joint.path) <= NEIGHBOUR_REACH);
    let over = |f: usize| near || body.closest_to_point(&[f], &[], root).ok().flatten().is_some_and(|c| c.distance <= DEFAULT_REACH_MM);
    read_plate(body, parts[other].1).is_some_and(|read| read.flat.iter().any(|&(f, ..)| faces.contains(&(f as u32)) && over(f)))
}

/// The faces picked in `all` that meet at a joint of two parts. Not the two a third part picked stands
/// between (a gusset on the floor and the wall: its own two joints are meant, AlexanderMech, 22 Dec).
fn face_pairs(all: &[Picked], parts: &[(&str, &Body)]) -> Vec<(usize, usize)> {
    let faces: Vec<usize> = (0..all.len()).filter(|&k| !all[k].edge).collect();
    let mut met: Vec<(usize, usize, FoundJoint)> = Vec::new();
    for (n, &i) in faces.iter().enumerate() {
        for &j in &faces[n + 1..] {
            let (p, o) = (all[i], all[j]);
            let pair = [parts[p.part].1, parts[o.part].1];
            if p.part == o.part || boxes_beyond(pair[0], pair[1], DEFAULT_REACH_MM) {
                continue;
            }
            let joints = find_joints(pair, DEFAULT_REACH_MM).unwrap_or_default();
            if let Some(joint) = joints.into_iter().find(|joint| joint.arc.is_none() && names_joint(joint, &[p, o], p.part)) {
                met.push((i, j, joint));
            }
        }
    }
    let meet = |a: usize, b: usize| met.iter().any(|&(i, j, _)| (i, j) == (a.min(b), a.max(b)));
    let stands_on = |k: usize, joint: &FoundJoint| {
        let part = parts[all[k].part].1;
        // (in two: it stands somewhere along the joint, not at its end as a tray's third wall does)
        open_stretches_among(&[part], joint.path, joint.gap, joint.air, part.planar_edges_tolerance()).is_ok_and(|open| open.len() > 1)
    };
    met.iter()
        .filter(|(i, j, joint)| !faces.iter().any(|&k| k != *i && k != *j && meet(*i, k) && meet(*j, k) && stands_on(k, joint)))
        .map(|&(i, j, _)| (i, j))
        .collect()
}
