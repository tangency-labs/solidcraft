//! What a fillet's picks mean beyond the faces and edges clicked (W437, AlexanderMech, 22 Dec 2026):
//! - two walls of a folded part with a bend between them: the bend's foot is welded too, one run
//!   ([`with_bends`]);
//! - one piece of a joint that a notch cuts in two: that piece only, the others told ([`past_notch`]); with a
//!   From/To or intermittent lengths the whole joint, the row stopping at the notch and going on past it
//!   ([`row_past_notch`]).

use std::collections::BTreeMap;

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::beside::SAME_WAY;
use super::edge_stack::{in_line, not_picked, notched};
use super::{
    Asking, BuiltWeld, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, as_face_picks, distance_within, dot, face_picks, far_joints,
    far_pick, fillet_joints, find_joints, joint_faces, lengths, on_face, openings, other_side, picked, run_length, side_foot, to_segment, vadd,
    vscale, vsub, with_far_corner,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletNotice, FilletPick};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind};

/// The fillet `s` with the bends between two walls picked ([`bends_between`]) picked by their foot edges;
/// `None` where it has none.
pub(super) fn with_bends(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if s.weld_type != "fillet" || s.path.is_some() || s.all_around || s.stretch.is_some() || s.contact.is_some() {
        return None;
    }
    let bends = bends_between(&picked(s, "line", parts).ok()?, parts);
    if bends.is_empty() {
        return None;
    }
    let mut run = s.clone();
    run.picks.get_mut("line")?.extend(bends.iter().map(|p| edge_pick(p, parts)));
    Some(run)
}

/// The fillet `s` with a From/To or lengths on the edge of a round foot, with the arcs past the notches in it picked too, for the
/// build only ([`lengths::past_round_notch`]): one row, as [`row_past_notch`] on a straight joint. `None` where none is left.
pub(super) fn past_round_notch(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if !in_lengths(s) || !one_row_asked(s) {
        return None;
    }
    let more = lengths::past_round_notch(&picked(s, "line", parts).ok()?, parts);
    if more.is_empty() {
        return None;
    }
    let mut run = s.clone();
    run.picks.get_mut("line")?.extend(more.iter().map(|p| edge_pick(p, parts)));
    Some(run)
}

/// The fillet `s` on a wall and one piece of the face under it, cut by a groove or a split right across, with the other
/// pieces picked too, for the build only ([`crate::weld_joints::EVERY_PIECE`]). `None` for any other picks, and for one
/// of the welds on all found joints, which has its piece alone ([`crate::weld_joints::own_piece`]).
pub(super) fn every_piece(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    let apart = s.path.is_some() || s.stretch.is_some() || s.contact.is_some();
    if s.weld_type != "fillet" || apart || s.picks.get("line")?.len() != 2 {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let [a, b] = line[..] else { return None };
    if a.edge || b.edge {
        return None;
    }
    let (p, q) = (a.at?, b.at?);
    let mut more = super::beside::pieces_under(parts, [p, q]).or_else(|| super::beside::pieces_under(parts, [q, p]))?;
    more.retain(|piece| [a, b].iter().all(|own| (own.part, own.index) != (piece.part, piece.index)));
    let mut run = s.clone();
    run.picks.get_mut("line")?.extend(more.iter().map(|piece| WeldPick { face: piece.at, edge: None, ..edge_pick(piece, parts) }));
    Some(run)
}

/// The edge `p` as a pick to save.
fn edge_pick(p: &Picked, parts: &[(&str, &Body)]) -> WeldPick {
    WeldPick {
        point: None,
        edge: p.at,
        face: None,
        body: Some(parts[p.part].0.to_owned()),
        index: Some(p.index),
        name: None,
        from_edges: None,
        source: None,
    }
}

/// The foot edges of the bends between two flat faces picked in `line`: the bend runs on smoothly from both
/// and stands on the part they stand on, on the face picked there where one is, else at the end nearest the
/// click. None for a bend picked already, nor between two parallel walls (a hem, a round-ended bar).
///
/// shortcut: a part standing on another and touching it; upgrade when a bracket made one with its plate, or
/// a gap under its bend, asks for it.
fn bends_between(line: &[Picked], parts: &[(&str, &Body)]) -> Vec<Picked> {
    let mut found = Vec::new();
    let mut walls: BTreeMap<usize, BTreeMap<usize, usize>> = BTreeMap::new();
    for (i, p) in line.iter().enumerate().filter(|(_, p)| !p.edge && p.at.is_some()) {
        walls.entry(p.part).or_default().entry(p.index).or_insert(i);
    }
    // (most welds name one wall of a part: nothing is read of it)
    for (part, walls) in walls.into_iter().filter(|(_, walls)| walls.len() > 1) {
        let body = parts[part].1;
        if body.is_mesh() {
            continue;
        }
        let edges = body.edge_faces_and_points();
        let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (faces, _) in &edges {
            let &[f, g] = &faces[..] else { continue };
            for (wall, bend) in [(f as usize, g as usize), (g as usize, f as usize)] {
                if walls.contains_key(&wall) && !walls.contains_key(&bend) {
                    let of = beside.entry(bend).or_default();
                    if !of.contains(&wall) {
                        of.push(wall);
                    }
                }
            }
        }
        let floors: Vec<(usize, usize)> = line.iter().filter(|p| !p.edge && p.part != part).map(|p| (p.part, p.index)).collect();
        for (bend, of) in beside {
            let &[a, b] = &of[..] else { continue };
            if !matches!(face_surface(body, bend), Some(FaceSurface::Cylinder { .. })) {
                continue;
            }
            let looks = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
            if looks(a).zip(looks(b)).is_none_or(|(n, m)| dot(n, m) < -SAME_WAY) {
                continue;
            }
            let of_bend = |e: usize| edges.get(e).is_some_and(|(faces, _)| faces.contains(&(bend as u32)));
            if line.iter().any(|p| p.part == part && p.edge && of_bend(p.index)) {
                continue;
            }
            // the wall `w` runs on smoothly into the bend at `q`, with a foot of its own on face `on` there
            let carries_on = |w: usize, q: [f64; 3], (seat, on): (usize, usize)| {
                let way = |f: usize| on_face(body, f, q, TOUCH).map(|(_, n)| n);
                way(w).zip(way(bend)).is_some_and(|(n, m)| dot(n, m) > SAME_WAY)
                    && edges.iter().filter(|(faces, _)| faces.contains(&(w as u32)) && !faces.contains(&(bend as u32))).any(|(_, points)| {
                        let (Some(&s), Some(&e)) = (points.first(), points.last()) else { return false };
                        let ends = [arr(s), arr(e)];
                        let lies = |t: f64| {
                            let p = vadd(ends[0], vscale(vsub(ends[1], ends[0]), t));
                            parts[seat].1.point_lies_on_face(on, p.into(), TOUCH).ok().flatten().is_some()
                        };
                        // (at any of three places: the floor may end under it, or have an opening)
                        ends.iter().any(|&p| to_segment(q, [p, p]) <= TOUCH) && [0.25, 0.5, 0.75].into_iter().any(lies)
                    })
            };
            let feet = edges.iter().enumerate().filter(|(e, (_, points))| of_bend(*e) && points.len() > 2).filter_map(|(e, (_, points))| {
                let middle = arr(points[points.len() / 2]);
                let on = side_foot::seat(&Picked { part, index: bend, at: None, edge: false }, middle, parts)?;
                let ends = [arr(*points.first()?), arr(*points.last()?)];
                let [w, _] = [[a, b], [b, a]].into_iter().find(|&[w, v]| carries_on(w, ends[0], on) && carries_on(v, ends[1], on))?;
                // (two walls picked alone inside a fold mean the corner between them, up the bend)
                let inside = looks(w).is_some_and(|n| dot(vsub(ends[1], ends[0]), n) > 0.0);
                (if floors.is_empty() { !inside } else { floors.contains(&on) }).then_some((e, middle))
            });
            let mut feet: Vec<(usize, [f64; 3])> = feet.collect();
            let Some(&i) = walls.get(&a) else { continue };
            // (no floor picked: a wall's one click names the joint nearest it)
            if let Some(click) = line[i].at.filter(|_| floors.is_empty()) {
                feet.sort_by(|(_, p), (_, q)| to_segment(click, [*p, *p]).total_cmp(&to_segment(click, [*q, *q])));
                feet.truncate(1);
            }
            found.extend(feet.into_iter().map(|(e, at)| Picked { part, index: e, at: Some(at), edge: true }));
        }
    }
    found
}

/// The first joint of a fillet's picks `line`, its sides in the order the picks name them. An edge names its
/// own part first; with a face of that part picked too, and a face of the other part clicked before them,
/// the other part is first, as it is for the faces alone (z1 lies on the part picked first).
pub(super) fn led(first: FilletPick, line: &[Picked], parts: &[(&str, &Body)]) -> FilletPick {
    let (FilletPick::Faces([a, b]), Some(p)) = (first, line.first().filter(|p| !p.edge)) else { return first };
    if !line.iter().any(|q| q.edge) {
        return first;
    }
    let Some((_, [one, two])) = joint_faces(&first, parts) else { return first };
    let turned = (two.0, two.1) == (p.part, p.index) && one.0 != p.part && line.iter().any(|q| !q.edge && q.part == one.0);
    if turned { FilletPick::Faces([b, a]) } else { first }
}

/// What the fillet `s`, laid as `built`, leaves bare of the joints picked: their pieces in line past a notch,
/// between other faces of the two parts than the ones picked (a lap's edge is two faces beside a notch).
/// One face over an opening is one joint: its feet are told apart by [`super::one_foot`]. On both sides, where none is
/// left on the side picked, the ones behind it.
///
/// shortcut: joints between two parts; upgrade when a part's own inside corner is cut by a notch.
pub(super) fn past_notch(s: &WeldSettings, parts: &[(&str, &Body)], built: &BuiltWeld) -> Option<WeldNotice> {
    // (weld all found joints gives each piece a weld of its own; all around tells its own sides)
    if s.weld_type != "fillet" || s.path.is_some() || s.all_around || s.stretch.is_some() || s.contact.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let bare = |far: bool| -> Vec<[[f64; 3]; 2]> {
        let joints = fillet_joints(&line, parts).0.into_iter().filter_map(|pick| if far { far_pick(&pick, parts) } else { Some(pick) });
        let left = pieces_past(&faces_named(joints, parts), parts).into_iter().map(|past| past.joint.path);
        left.filter(|&path| !covered(path, &built.bodies) && !(in_lengths(s) && on_row(path, &built.notices))).collect()
    };
    let told = not_picked(&bare(s.side == "other" && !s.both_sides));
    // (an other side that is a weld of its own was told it by itself)
    if told.is_some() || !s.both_sides || s.other_side.is_some() || built.notices.iter().any(other_side::lost) {
        return told;
    }
    let behind: Vec<String> = bare(true).into_iter().map(|path| format!("{:.2} mm", run_length(path))).collect();
    (!behind.is_empty()).then(|| WeldNotice::Curved(format!("{GOES_ON_BEHIND} {}. Give it a weld of its own if it has none.", behind.join(", "))))
}

/// The words told of pieces past a notch behind the joint picked, before their lengths.
const GOES_ON_BEHIND: &str =
    "On the other side the joint goes on in line past a notch: only the piece behind the one picked is in this weld. Not in it there:";

/// Whether `path` lies on a course the lengths that `notices` tell of are laid along: none of them need reach it.
fn on_row(path: [[f64; 3]; 2], notices: &[WeldNotice]) -> bool {
    let middle = openings::between(path, 0.5);
    let on = |a: [f64; 3], b: [f64; 3]| to_segment(middle, [a, b]) <= TOUCH;
    notices.iter().any(|n| match n {
        WeldNotice::Sections { run: [a, b], .. } | WeldNotice::PathRun { ends: [a, b] } => on(*a, *b),
        WeldNotice::PathCourse { points } => points.windows(2).any(|w| matches!(w, [a, b] if on(a.1, b.1))),
        _ => false,
    })
}

/// Tells in `built`, the fillet `s` laid whole, the path its From/To and lengths would run along where a notch cuts
/// its joint, and what is laid of it, as of a web on two feet (W501). Else the path grew when lengths were asked for,
/// and one typed on the piece clicked moved to the other.
pub(super) fn whole_path(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    if in_lengths(s) || !one_row_asked(s) {
        return;
    }
    let Ok(line) = picked(s, "line", parts) else { return };
    let far = s.side == "other" && !s.both_sides;
    let joints = fillet_joints(&line, parts).0.into_iter().filter_map(|pick| if far { far_pick(&pick, parts) } else { Some(pick) });
    let Some(on) = run_on(&faces_named(joints, parts), parts) else { return };
    let bead = lengths::laid_on(&on.picked, &built.bodies);
    built.notices.retain(|n| !matches!(n, WeldNotice::PathLength { .. } | WeldNotice::JointPaths { .. }));
    built.notices.extend(on.told);
    if !built.notices.iter().any(|n| matches!(n, WeldNotice::FootLaid { .. } | WeldNotice::Fillet(FilletNotice::StopsAtGap { .. }))) {
        built.notices.push(WeldNotice::FootLaid { length: bead });
    }
}

/// Whether the weld `s` is laid in lengths: a From/To, or intermittent.
fn in_lengths(s: &WeldSettings) -> bool {
    s.extent.is_some() || s.spans.is_some()
}

/// Whether lengths of the fillet `s` are one row past a notch. A weld whose other side is a weld of its own has each side
/// asked by itself, so that a side without lengths stays on the piece clicked.
fn one_row_asked(s: &WeldSettings) -> bool {
    let fillet = s.weld_type == "fillet" && s.path.is_none() && s.sides_apart().is_none();
    fillet && !s.all_around && s.stretch.is_none() && s.contact.is_none()
}

/// The fillet `s` with a From/To or intermittent lengths, built by `build` along the whole of a joint that a
/// notch cuts in pieces with faces of their own (a lap's edge), whichever piece is clicked: one row, which stops at
/// the notch and goes on past it, as over an opening in one face (W305; AlexanderMech, 22 Dec 2026) and as a row of
/// tacks does. The other pieces are picked too for the build alone; the saved picks stay as they were. An edge weld
/// the same ([`notched`], AlexanderMech, 24 Dec 2026). `None` for any other weld (one on a mitre's seam is cut to its row,
/// a groove, a seam and tacks lay theirs over the notch themselves), and where the pieces make no one row: the piece
/// clicked, the others told ([`past_notch`]).
pub(super) fn row_past_notch(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    build: impl Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    if !in_lengths(s) {
        return None;
    }
    if s.weld_type == "edge" {
        return notched::all_picked(s, parts).map(|run| build(&run));
    }
    if !one_row_asked(s) {
        return None;
    }
    let _asking = Asking::start(parts);
    let line = picked(s, "line", parts).ok()?;
    let joints = fillet_joints(&line, parts).0;
    let past = |laid: &[[(usize, usize); 2]]| run_on(laid, parts).filter(|on| !on.more.is_empty());
    let on = past(&faces_named(joints.iter().copied(), parts))?;
    // (picked the way the user picked the first)
    let feet: Vec<Picked> = on.more.iter().map(|past| past.foot(parts)).collect();
    let picks = if line.iter().all(|p| p.edge) { feet.iter().map(|p| edge_pick(p, parts)).collect() } else { as_face_picks(&feet, parts)? };
    let mut run = s.clone();
    run.picks.get_mut("line")?.extend(picks);
    // (none left to pick, or this would be asked for ever)
    if past(&faces_named(fillet_joints(&picked(&run, "line", parts).ok()?, parts).0, parts)).is_some() {
        return None;
    }
    // (the other side alone: by the joints behind, which may run on whole there as they are)
    let behind = || past(&faces_named(joints.iter().filter_map(|pick| far_pick(pick, parts)), parts));
    let on = if s.side == "other" && !s.both_sides { behind()? } else { on };
    laid_as_one(build(&run), &on)
}

/// `built`, lengths laid along the joints of `on`: `None` where they do not make one row over the notches.
fn laid_as_one(built: Result<(BuiltWeld, Option<WeldPick>)>, on: &RunOn) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    // (laid anew on each piece its paths are that much shorter together)
    let path = |notices: &[WeldNotice]| notices.iter().find_map(|n| if let WeldNotice::PathLength { length } = n { Some(*length) } else { None });
    let one_row = |built: &BuiltWeld| {
        path(&built.notices).zip(path(&on.told)).is_some_and(|(laid, whole)| laid > whole - 0.5 * on.open)
            && !built.notices.iter().any(|n| matches!(n, WeldNotice::SpansNotShown | WeldNotice::ExtentNotShown))
    };
    match built {
        Ok((built, start)) if one_row(&built) => Some(Ok((built, start))),
        Err(WeldBuildRefusal::Fillet(why)) if openings::over_opening(&why) => Some(Err(WeldBuildRefusal::Fillet(why))),
        _ => None,
    }
}

/// The lengths of the fillet `s` behind its picks, laid by `build` as a weld of one side on the joints there, where a notch
/// cuts one of those in pieces: one row over it, as [`row_past_notch`] lays the side picked. `None` where none does, and
/// where the pieces make no one row: the piece behind the one clicked, the others told ([`past_notch`]).
pub(super) fn behind_notch(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    build: impl Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    if !in_lengths(s) || !one_row_asked(s) {
        return None;
    }
    let picks = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    let mut joints = far_joints(&with_far_corner(picks, parts), parts)?;
    let on = run_on(&faces_named(joints.iter().copied(), parts), parts).filter(|on| !on.more.is_empty())?;
    joints.extend(fillet_joints(&on.more.iter().map(|past| past.foot(parts)).collect::<Vec<Picked>>(), parts).0);
    let mut run = WeldSettings { both_sides: false, side: "arrow".to_owned(), ..s.clone() };
    run.picks.insert("line".to_owned(), face_picks(&joints, parts)?);
    laid_as_one(build(&run), &on)
}

/// The joints a fillet's lengths run along where a notch cuts one of them ([`run_on`]).
struct RunOn {
    /// The pieces past a notch that nobody picked.
    more: Vec<Past>,
    /// The joints picked, in their stretches.
    picked: Vec<FoundJoint>,
    /// What is told of the paths they all make, the notches in them ([`lengths::paths_told`]).
    told: Vec<WeldNotice>,
    /// How long the notches before the pieces nobody picked are together.
    open: f64,
}

/// The joints `laid` (each its two faces) and the pieces in line past a notch as lengths run along them. `None` where
/// no notch cuts one, and beside a joint not read here (round a foot).
///
/// No piece is added where another joint picked goes off at the notch: the bead runs on inside it, and the piece
/// beyond was left out on purpose.
fn run_on(laid: &[[(usize, usize); 2]], parts: &[(&str, &Body)]) -> Option<RunOn> {
    let bodies: Vec<&Body> = parts.iter().map(|&(_, body)| body).collect();
    let mut more = pieces_past(laid, parts);
    // (most welds end here: no piece past a notch, no two joints picked that are pieces of one)
    let level = |a: (usize, usize), b: (usize, usize)| {
        a.0 == b.0 && (a.1 == b.1 || parts[a.0].1.faces_flush_with(a.1, &[b.1]).is_ok_and(|on| !on.is_empty()))
    };
    let pieces = |[a, b]: [(usize, usize); 2], [c, d]: [(usize, usize); 2]| (level(a, c) && level(b, d)) || (level(a, d) && level(b, c));
    if more.is_empty() && !laid.iter().enumerate().any(|(i, &a)| laid.iter().skip(i + 1).any(|&b| pieces(a, b))) {
        return None;
    }
    type Group = ([(usize, usize); 2], Vec<FoundJoint>);
    let mut groups: Vec<Group> = Vec::new();
    let mut edges: Vec<(&Body, usize)> = Vec::new();
    for &[x, y] in laid {
        if groups.iter().any(|(on, _)| on.contains(&x) && on.contains(&y)) {
            continue;
        }
        if x.0 == y.0 {
            let own = crate::weld_fillet::joint_edges(parts[x.0].1, x.1, y.1).ok().filter(|own| !own.is_empty())?;
            edges.extend(own.into_iter().map(|(edge, _)| (parts[x.0].1, edge)));
            continue;
        }
        let on = |j: &FoundJoint| j.faces.iter().all(|f| [x, y].contains(&(if f.part == 0 { x.0 } else { y.0 }, f.face)));
        let mut own = find_joints([parts[x.0].1, parts[y.0].1], DEFAULT_REACH_MM).ok()?;
        own.retain(|j| j.kind == JointKind::InsideCorner && on(j));
        if own.is_empty() {
            return None;
        }
        groups.push(([x, y], own));
    }
    let clicked: Vec<FoundJoint> = groups.iter().flat_map(|(_, own)| own.iter().cloned()).collect();
    // whether another joint picked meets `p` or `q` at the notch between them
    let goes_off = |p: &FoundJoint, q: &FoundJoint| {
        let at = |end: [f64; 3]| {
            let others = clicked.iter().filter(|j| !in_line(p, j));
            others.flat_map(|j| j.path).any(|point| to_segment(point, [end; 2]) <= TOUCH)
        };
        let lines = openings::lines(&openings::runs(&[p.clone(), q.clone()]));
        matches!(lines.first().map(Vec::as_slice), Some([a, b]) if at(a[1]) || at(b[0]))
    };
    // whether `a` and `b` are pieces of one joint
    let one = |a: &Group, b: &Group| {
        let first = |(_, line): &Group| line.iter().find(|j| j.arc.is_none()).cloned();
        let (Some(p), Some(q)) = (first(a), first(b)) else { return false };
        let notched = matches!(openings::runs(&[p.clone(), q.clone()])[..], [c, d] if openings::notched(&bodies, [&a.0, &b.0], &[c, d]));
        notched && !goes_off(&p, &q)
    };
    more.retain(|past| one(&(past.on(&past.own), vec![past.own.clone()]), &(past.on(&past.joint), vec![past.joint.clone()])));
    let count = groups.len();
    groups.extend(more.iter().map(|past| (past.on(&past.joint), vec![past.joint.clone()])));
    // each joint once, its pieces put together, and whether one of them nobody picked
    let mut joints: Vec<(Group, bool)> = Vec::new();
    let all = groups.len();
    for (k, group) in groups.into_iter().enumerate() {
        match joints.iter_mut().find(|(joint, _)| one(joint, &group)) {
            Some(((_, line), added)) => {
                line.extend(group.1);
                *added |= k >= count;
            }
            None => joints.push((group, k >= count)),
        }
    }
    if joints.len() == all {
        return None;
    }
    let (mut whole, mut open) = (Vec::new(), 0.0);
    for ((_, line), added) in joints {
        let (bends, straight): (Vec<FoundJoint>, Vec<FoundJoint>) = line.into_iter().partition(|j| j.arc.is_some());
        whole.extend(bends);
        for run in openings::lines(&openings::runs(&straight)) {
            let (Some(like), Some(from), Some(to)) = (straight.first(), run.first(), run.last()) else { continue };
            let path = [from[0], to[1]];
            if added {
                open += run_length(path) - run.iter().map(|&piece| run_length(piece)).sum::<f64>();
            }
            whole.push(FoundJoint { path, ..like.clone() });
        }
    }
    Some(RunOn { more, picked: clicked, told: lengths::paths_told(&whole, &edges), open })
}

/// The two faces (part, face) of each joint `picks` name.
fn faces_named(picks: impl IntoIterator<Item = FilletPick>, parts: &[(&str, &Body)]) -> Vec<[(usize, usize); 2]> {
    let named = picks.into_iter().filter_map(|pick| joint_faces(&pick, parts));
    named.map(|(_, on)| on.map(|(part, face, _)| (part, face))).collect()
}

/// A piece of a joint past a notch.
struct Past {
    /// The parts the joint is between, its part 0 and its part 1.
    parts: [usize; 2],
    /// The piece picked that it is in line with.
    own: FoundJoint,
    joint: FoundJoint,
}

impl Past {
    /// The two faces (part, face) of one of its joints.
    fn on(&self, joint: &FoundJoint) -> [(usize, usize); 2] {
        joint.faces.map(|f| (self.parts[usize::from(f.part != 0)], f.face))
    }

    /// Its edge, picked in the middle of the piece.
    /// (Beside the middle where a third part stands there, a rib against the lap: its own joint would be named, W647.)
    fn foot(&self, parts: &[(&str, &Body)]) -> Picked {
        let (part, index) = self.joint.edge;
        let at = |t: f64| Picked { part: self.parts[usize::from(part != 0)], index, at: Some(openings::between(self.joint.path, t)), edge: true };
        let own = self.on(&self.joint);
        let named = |p: &Picked| {
            let pick = fillet_joints(std::slice::from_ref(p), parts).0.into_iter().next();
            pick.and_then(|pick| joint_faces(&pick, parts)).is_some_and(|(_, on)| on.iter().all(|&(part, face, _)| own.contains(&(part, face))))
        };
        [0.5, 0.25, 0.75, 0.125, 0.375, 0.625, 0.875].into_iter().map(at).find(named).unwrap_or_else(|| at(0.5))
    }
}

/// The pieces in line past a notch of the joints `laid` (each its two faces) that are none of them: between
/// other faces of the two parts, flush with theirs.
fn pieces_past(laid: &[[(usize, usize); 2]], parts: &[(&str, &Body)]) -> Vec<Past> {
    let mut level: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for &(part, face) in laid.iter().flatten() {
        level.entry((part, face)).or_insert_with(|| {
            let body = parts[part].1;
            let others: Vec<usize> = (0..body.face_count()).filter(|&f| f != face).collect();
            if body.planar_face(face).is_some() { body.faces_flush_with(face, &others).unwrap_or_default() } else { Vec::new() }
        });
    }
    let mut found: Vec<Past> = Vec::new();
    for &[x, y] in laid {
        // (most joints end here: neither face goes on past a notch)
        let pieces = |f: (usize, usize)| level.get(&f).map_or(&[][..], Vec::as_slice);
        if x.0 == y.0 || (pieces(x).is_empty() && pieces(y).is_empty()) {
            continue;
        }
        let Ok(joints) = find_joints([parts[x.0].1, parts[y.0].1], DEFAULT_REACH_MM) else { continue };
        let straight = |j: &&FoundJoint| j.kind == JointKind::InsideCorner && j.arc.is_none();
        let on = |j: &FoundJoint| j.faces.map(|f| (if f.part == 0 { x.0 } else { y.0 }, f.face));
        let same = |j: &FoundJoint, pair: [(usize, usize); 2]| pair.iter().all(|f| on(j).contains(f));
        let own: Vec<&FoundJoint> = joints.iter().filter(straight).filter(|j| same(j, [x, y])).collect();
        let is_piece = |(part, face): (usize, usize)| [x, y].into_iter().any(|f| f.0 == part && (f.1 == face || pieces(f).contains(&face)));
        for k in joints.iter().filter(straight) {
            if on(k).into_iter().all(is_piece)
                && !laid.iter().any(|&pair| same(k, pair))
                && !found.iter().any(|past| past.joint.path == k.path)
                && let Some(&j) = own.iter().find(|j| in_line(j, k))
            {
                found.push(Past { parts: [x.0, y.0], own: j.clone(), joint: k.clone() });
            }
        }
    }
    found
}

/// Whether a bead of `beads` lies along some of `path`.
pub(super) fn covered([a, b]: [[f64; 3]; 2], beads: &[Body]) -> bool {
    (1..8).any(|k| {
        let q = vadd(a, vscale(vsub(b, a), f64::from(k) / 8.0));
        beads.iter().any(|bead| distance_within(bead, q, TOUCH) <= TOUCH || bead.contains(q.into()))
    })
}
