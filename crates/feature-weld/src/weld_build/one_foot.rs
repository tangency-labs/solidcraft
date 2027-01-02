//! One click on a joint that openings in the standing part cut into feet welds the foot nearest it, the
//! others told (W501, B18-U1; AlexanderMech, 22 Dec 2026): a bracket's flat front on two feet, a web with a
//! mouse hole at its foot. Several clicks weld each foot clicked, in the panel a weld each ([`of_each`], W512).
//! All around, a From/To and intermittent lengths are laid on the whole joint (W305).
//!
//! The joint is built whole and the other feet's beads are taken out of it ([`only_clicked`]). Where one of those
//! feet refuses the weld or makes it smaller, it is laid on the feet clicked alone ([`freed`], W516). Where only
//! feet nobody clicked take a bead, it is refused (W560).
//!
//! The feet of one wall may stand at unequal heights ([`one_wall`]), and over a curved floor ([`curved_floor`]): W617.
//!
//! An opening in the floor parts no feet: the wall stands on over it, and its bead stops there and goes on. Not so between
//! two parts joined into one floor since the click: the weld stays at the one it was made at ([`joined_since`], W948).
//!
//! A round foot is read by its arcs ([`round`]), a wall over bends lying on the floor by the heel nearest the
//! click ([`bends::heels_clicked`], W536).
//! shortcut: what a foot not clicked does to the size is undone ([`freed`]) on straight joints only.

use std::collections::BTreeSet;

use solidcraft_kernel::bead::JointRead;
use solidcraft_kernel::{Body, EdgeCurveKind, PointClass, affine};

use super::edge_stack::{not_picked, not_picked_long};
use super::lengths::laid_on_lines;
use super::meant::covered;
use super::{
    BuiltWeld, GAP_SLACK, NEIGHBOUR_REACH, NO_BEAD_ON, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, apart_legs, arr, bends, bends_for_face,
    beside, box_beyond, build_as_set, direct, distance_within, dot, end_shapes, face_fit, far_pick, fillet_apart_along, fillet_faces, fillet_joints,
    fillet_leg_at, fillet_passes, fillet_size, fillet_told, foot_off, holds, in_plain_words, joint_faces, kept, larger_than_parts, level, meant,
    one_face, openings, out_of_parts, picked, picked_as_saved, run_length, side_foot, stand_apart, standing_first, to_segment, unread_picks, vadd,
    vscale, vsub,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletFace, FilletNotice, FilletPick};
use crate::weld_fillet_apart::FilletNotice as Apart;
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, corners_within, find_joints, max_gap};

mod at_bearer;
mod curved_floor;
mod round;

pub(super) use at_bearer::{as_one_weld, at_own_bearers, at_this_one, tacks_placed};
pub(super) use curved_floor::{over_curved, row_over_curved, under};

/// A straight stretch of a joint, by its ends.
type Path = [[f64; 3]; 2];
/// The stretches of a joint on one foot of its standing part; an arc by its chords.
type Foot = Vec<Path>;
/// One stretch as the beads are told apart by it: places on it, and how long it is.
type Stretch = (Vec<Path>, f64);
/// The two points naming a joint, and for each the part, the face and the face's normal ([`joint_faces`]).
pub(super) type Named = ([[f64; 3]; 2], [(usize, usize, [f64; 3]); 2]);

/// Whether the weld `s` is laid on all of its joint, wherever it is clicked; so is every other type.
pub(super) fn on_whole_joint(s: &WeldSettings) -> bool {
    let lengths = s.extent.is_some() || s.spans.is_some() || s.spans_of(true).is_some();
    s.weld_type != "fillet" || s.path.is_some() || s.all_around || s.stretch.is_some() || lengths
}

/// How long the joint is that each of the picks `line` of the fillet or the tacks `s` (of a butt weld `groove`, of an edge weld `line`) is
/// clicked at, from end to end over the openings in the floor; `None` for one at no straight joint of two parts.
pub fn clicked_lengths(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Option<f64>> {
    if matches!(s.weld_type.as_str(), "butt" | "edge") {
        return at_bearer::seam_lengths(s, parts);
    }
    let picks = s.picks.get("line").map_or(&[][..], Vec::as_slice);
    let joints = picked(s, "line", parts).map(|line| fillet_joints(&line, parts).0).unwrap_or_default();
    let straight = |(_, on): &Named| on[0].0 != on[1].0;
    let named = joints.iter().filter_map(|pick| joint_faces(pick, parts)).filter(straight).filter(|named| round::feet(named, parts).is_none());
    let all: Vec<Foot> = named.flat_map(|named| feet(&named, parts)).flatten().collect();
    if all.is_empty() && s.weld_type == "tack" {
        return at_bearer::seam_lengths(s, parts);
    }
    let far = |q: [f64; 3], foot: &Foot| foot.iter().map(|&path| to_segment(q, path)).fold(f64::INFINITY, f64::min);
    let long = |p: &WeldPick| {
        let q = p.edge.or(p.face)?;
        let foot = all.iter().min_by(|x, y| far(q, x).total_cmp(&far(q, y)))?;
        Some(run_length([foot.first()?[0], foot.last()?[1]]))
    };
    picks.iter().map(long).collect()
}

/// Of the stretches `foot`, in order along it, those of the joint `long` that a click at `q` was made at, where others are
/// beside it now: the nearest, and on from it as far as that length goes, or over openings no wider than those in it (a
/// joint over several, drawn longer). `gone`: its part is joined into another. Where it is not known to be, only a joint as long as it was,
/// and further from the next than that or with nothing at all between them (`open`: neither floor nor rib), is told from one that openings
/// cut since. `None`: all of them.
/// shortcut: one over a single opening that is joined and then drawn longer keeps the piece clicked; upgrade when a click is saved
/// anew as its part changes.
pub(super) fn own_run(foot: &[Path], q: [f64; 3], long: f64, gone: bool, open: &dyn Fn(Path) -> bool) -> Option<std::ops::RangeInclusive<usize>> {
    let near = (0..foot.len()).min_by(|&x, &y| to_segment(q, foot[x]).total_cmp(&to_segment(q, foot[y])))?;
    let (mut from, mut to, mut widest) = (near, near, 0.0_f64);
    let span = |from: usize, to: usize| run_length([foot[from][0], foot[to][1]]);
    let next = loop {
        let before = (from > 0).then(|| ([foot[from - 1][1], foot[from][0]], from - 1, to));
        let after = (to + 1 < foot.len()).then(|| ([foot[to][1], foot[to + 1][0]], from, to + 1));
        let steps: Vec<(Path, usize, usize)> = [before, after].into_iter().flatten().collect();
        let gaps = steps.iter().map(|&(opening, first, last)| (run_length(opening), first, last));
        let own = gaps.filter(|&(gap, first, last)| span(first, last) <= long + 2.0 * TOUCH || gap <= widest + TOUCH);
        let Some((gap, first, last)) = own.min_by(|x, y| x.0.total_cmp(&y.0)) else {
            break steps.into_iter().map(|(opening, ..)| opening).collect::<Vec<Path>>();
        };
        (from, to, widest) = (first, last, widest.max(gap));
    };
    let as_it_was = (span(from, to) - long).abs() <= 2.0 * TOUCH;
    let past = |&opening: &Path| run_length(opening) > long || open(opening);
    (!next.is_empty() && (gone || (as_it_was && next.iter().all(past)))).then_some(from..=to)
}

/// Whether there is nothing at all in the opening `opening` of the floor of the joint `named`, in front of its wall: no floor under
/// it, as between two bearers, and nothing standing there.
fn nothing_there(named: &Named, opening: Path, parts: &[(&str, &Body)]) -> bool {
    let [stand, seat] = standing(named, parts).map(|k| named.1[k]);
    let before = vadd(openings::between(opening, 0.5), vscale(stand.2, 2.0 * TOUCH));
    let [over, under] = [2.0 * TOUCH, -2.0 * TOUCH].map(|by| vadd(before, vscale(seat.2, by)));
    parts.iter().all(|(_, body)| !holds(body, over) && !holds(body, under))
}

/// The stretches of `foot`, by their places in it, that are on what was joined to the part welded there after the clicks `at` on
/// it were made ([`own_run`]): the weld goes on to none of them. None where a click does not know how long its joint was.
/// `named`: the joint.
fn joined_since(s: &WeldSettings, named: &Named, foot: &[Path], at: &[[f64; 3]], parts: &[(&str, &Body)]) -> BTreeSet<usize> {
    let picks = s.picks.get("line").map_or(&[][..], Vec::as_slice);
    since(picks, foot, at, parts, &|opening| nothing_there(named, opening, parts))
}

/// [`joined_since`] of the clicks `picks`; `open`: whether there is nothing in an opening of the joint but the part that runs on over it.
fn since(picks: &[WeldPick], foot: &[Path], at: &[[f64; 3]], parts: &[(&str, &Body)], open: &dyn Fn(Path) -> bool) -> BTreeSet<usize> {
    let mut own: BTreeSet<usize> = BTreeSet::new();
    for &q in at.iter().filter(|_| foot.len() > 1) {
        let far = |p: &WeldPick| p.edge.or(p.face).map_or(f64::INFINITY, |at| to_segment(q, [at, at]));
        let from = picks.iter().min_by(|x, y| far(x).total_cmp(&far(y))).and_then(|p| p.from_edges.as_ref());
        let run = from.and_then(|from| {
            let gone = from.beside.as_deref().is_some_and(|beside| parts.iter().all(|(name, _)| *name != beside));
            own_run(foot, q, from.long?, gone, open)
        });
        let Some(run) = run else { return BTreeSet::new() };
        own.extend(run);
    }
    if own.is_empty() { own } else { (0..foot.len()).filter(|k| !own.contains(k)).collect() }
}

/// How long `paths` are together.
fn long(paths: &[Path]) -> f64 {
    paths.iter().map(|&path| run_length(path)).sum()
}

/// What is told of joint `joint` with a bead `length` long in `stretches` pieces on the feet welded: the weld
/// list reads its length there.
fn laid_told(joint: usize, stretches: usize, length: f64) -> WeldNotice {
    if stretches > 1 { WeldNotice::Fillet(FilletNotice::StopsAtGap { joint, stretches, length }) } else { WeldNotice::FootLaid { length } }
}

/// Whether `n` says that a bead is made smaller for what lies at its joint, or lies over a hole there.
fn cut_down(n: &WeldNotice) -> bool {
    matches!(
        n,
        WeldNotice::SizeReduced { .. }
            | WeldNotice::LegCapped { .. }
            | WeldNotice::HoleUnderToe { .. }
            | WeldNotice::Fillet(FilletNotice::HoleUnderToe { .. })
    )
}

/// Why a fillet is refused that lies on none of the feet clicked, where the gap builder does not say it ([`refusal`]).
const NOT_ON_FOOT: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "a bead of this shape is not laid on the foot clicked, only on another one in line with it: click that one, or weld this one with a flat or convex face and square ends",
);

/// Whether `n` says something of the gap at the joint.
fn of_the_gap(n: &WeldNotice) -> bool {
    match n {
        WeldNotice::FilletApart(Apart::Gap { .. } | Apart::StopsAtLimit { .. }) => true,
        WeldNotice::Curved(words) => words.contains(NO_BEAD_ON),
        _ => false,
    }
}

/// What is told of a foot, `gap` off the floor and `length` long, that a weld on its whole joint leaves out.
fn short_told(gap: f64, length: f64) -> WeldNotice {
    WeldNotice::Curved(format!("Another foot of the same part stands {gap:.2} mm off and has no bead: {length:.2} mm. Weld it on its own."))
}

/// The pieces of the bead `body` that hang together.
fn pieces_of(body: &Body) -> Vec<Body> {
    body.lumps().ok().filter(|lumps| lumps.len() > 1).unwrap_or_else(|| vec![body.clone()])
}

/// `pick` found again on its part as changed for the builder, `body`: a foot's edge may lie up to `reach` from where it was.
fn picked_again(body: &Body, pick: &WeldPick, reach: f64) -> Option<WeldPick> {
    let (edge, face, index) = match (pick.edge, pick.face) {
        (Some(q), _) => {
            let (edge, _) = body.nearest_edge(q.into(), reach).ok().flatten()?;
            (Some(body.closest_to_point(&[], &[edge], q).ok().flatten()?.to), None, Some(edge))
        }
        (None, Some(q)) => (None, Some(q), Some(body.face_within(q.into(), TOUCH).ok().flatten()?)),
        (None, None) => return Some(pick.clone()),
    };
    Some(WeldPick { edge, face, index, name: None, from_edges: None, ..pick.clone() })
}

/// How many different things `notices` say of the room or the gap at the joint.
fn remarks(notices: &[WeldNotice]) -> usize {
    notices.iter().enumerate().filter(|(i, n)| (cut_down(n) || of_the_gap(n)) && !notices[..*i].contains(n)).count()
}

/// The fillet `s`, as asked, built on its whole joint as `laid`, or on the feet clicked alone where that is refused
/// or says more of the room or the gap at the joint than they do, and they take the size asked: only the foot
/// clicked is welded (W501), so what lies at another says nothing of it.
/// shortcut: where the foot clicked is short of room too, the size stays the one that fits both; upgrade when
/// each is to have its own.
pub(super) fn freed(s: &WeldSettings, parts: &[(&str, &Body)], laid: Result<(BuiltWeld, Option<WeldPick>)>) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let laid = curved_floor::beside_touching(s, parts, laid);
    let said = laid.as_ref().map_or(usize::MAX, |(built, _)| remarks(&built.notices));
    // (across a gap a foot clicked may be missing in it)
    let short = !on_whole_joint(s) && laid.is_ok() && missed(s, parts);
    if on_whole_joint(s) || (said == 0 && !short) {
        return laid;
    }
    match alone(s, parts, short).or_else(|| if short { lifted(s, parts) } else { None }) {
        Some(own) if short || laid.is_err() || (remarks(&own.notices) < said && !own.notices.iter().any(cut_down)) => Ok((own, None)),
        _ => laid,
    }
}

/// Whether a bead along the joint `named` lies on some feet of its wall and not on another, as `beaded` tells of a foot's stretch: an
/// opening leaves no room for the leg before that one, and nothing would say so.
fn leaves_a_foot(named: &Named, parts: &[(&str, &Body)], beaded: impl Fn(Path) -> bool) -> bool {
    // (most walls have one foot: told by their own edges, before contacts are looked for)
    if named.1[0].0 == named.1[1].0 || own_feet(named, parts).len() < 2 {
        return false;
    }
    let beaded = |foot: &Foot| foot.iter().any(|&path| beaded(path));
    feet(named, parts).iter().any(|line| line.iter().any(beaded) && !line.iter().all(beaded))
}

/// [`leaves_a_foot`] of `bead`, laid along the joint `pick`.
pub(super) fn bead_leaves_a_foot(pick: &FilletPick, parts: &[(&str, &Body)], bead: &Body) -> bool {
    joint_faces(pick, parts).is_some_and(|named| leaves_a_foot(&named, parts, |path| covered(path, std::slice::from_ref(bead))))
}

/// [`leaves_a_foot`] of a bead that lies at the places `middles` of the joint `named`, one on each of its stretches.
pub(super) fn places_leave_a_foot(named: &Named, parts: &[(&str, &Body)], middles: &[[f64; 3]]) -> bool {
    leaves_a_foot(named, parts, |path| middles.iter().any(|&q| to_segment(q, path) <= TOUCH))
}

/// How high the edges stand over the floor of the joint `named` that its wall's side ends in at the bottom, within a fillet's reach.
fn own_feet(named: &Named, parts: &[(&str, &Body)]) -> Vec<f64> {
    let [wall, floor] = standing(named, parts).map(|k| named.1[k]);
    let (body, side, off) = (parts[wall.0].1, wall.1, off_floor(named, parts));
    let edges = body.edge_faces_and_points();
    let looks_down =
        |f: &u32| *f as usize != side && body.face_plane_normal(*f as usize).ok().flatten().is_some_and(|n| dot(n.value, floor.2) < -0.9);
    let own = edges.iter().filter(|(faces, _)| faces.contains(&(side as u32)) && faces.iter().any(looks_down));
    own.filter_map(|(_, points)| height(&[[arr(*points.first()?), arr(*points.last()?)]], &off)).filter(|h| *h <= NEIGHBOUR_REACH).collect()
}

/// Whether the fillet `s` built whole leaves out a foot clicked: one that starts within the standard's limit and ends further
/// off than joints are looked for ([`DEFAULT_REACH_MM`]), beside another one; or of feet of unequal height one that does not
/// touch, where another does, or two (one height is laid: what touches, or the one clicked first).
fn missed(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let (Ok(line), Some(limit)) = (picked(s, "line", parts), max_gap(s, None)) else { return false };
    let left_out = |pick: &FilletPick| {
        let named = joint_faces(pick, parts)?;
        let (apart, uneven) = (stand_apart(pick, parts), uneven(&named, parts));
        if !apart && !uneven {
            return None;
        }
        let (lines, off) = (feet(&named, parts), off_floor(&named, parts));
        let near = clicked_at(s, &line, pick, &named, parts).into_iter().filter_map(|q| nearest(&lines, q, &off)).collect::<Vec<_>>();
        let out = |foot: &Foot| {
            let gaps: Vec<f64> = foot.iter().flatten().map(|&p| off(p)).collect();
            gaps.iter().any(|gap| *gap <= limit.mm) && gaps.iter().any(|gap| *gap > DEFAULT_REACH_MM)
        };
        let heights: Vec<f64> = near.iter().filter_map(|&(l, k)| height(&lines[l][k], &off)).collect();
        let other_height = |h: &f64| if apart { (h - heights[0]).abs() > TOUCH } else { *h > TOUCH };
        Some((uneven && heights.iter().any(other_height)) || near.into_iter().any(|(l, k)| lines[l].len() > 1 && out(&lines[l][k])))
    };
    fillet_joints(&line, parts).0.iter().any(|pick| left_out(pick).unwrap_or(false))
}

/// The fillet `s` on the clicked feet of its one joint alone, by the gap builder, which takes a joint's stretches
/// each by itself, and the other feet told. `None` where no foot is left bare, for a joint within one part, and
/// for what that builder does not lay or tell as the others do. `every`: also where every foot is clicked.
fn alone(s: &WeldSettings, parts: &[(&str, &Body)], every: bool) -> Option<BuiltWeld> {
    let level = level(s);
    let (face, None) = fillet_faces(s) else { return None };
    let [start, end] = end_shapes(s);
    let otherwise = s.blend_toes || s.size.contains_key("s") || s.contact.is_some() || s.sides_apart().is_some() || start != end;
    if on_whole_joint(s) || otherwise || matches!(face, FilletFace::Concave { .. }) || unread_picks(s, parts) > 0 {
        return None;
    }
    let size = fillet_size(s).ok()?;
    let line = picked(s, "line", parts).ok()?;
    let picks = fillet_joints(&line, parts).0;
    let [pick] = picks[..] else { return None };
    // (a wall over a bend that lies on the floor is welded in the bend)
    if bends_for_face(s, parts).is_some() {
        return None;
    }
    let at = clicked_at(s, &line, &pick, &joint_faces(&pick, parts)?, parts);
    let far = s.both_sides || s.side == "other";
    // (the side behind on the same feet, by the same clicks)
    let behind = if far { Some(far_pick(&pick, parts)?) } else { None };
    let front = (s.both_sides || !far).then_some(pick);
    let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let mut bare: Vec<Path> = Vec::new();
    for (side, pick) in front.into_iter().chain(behind).enumerate() {
        let named = joint_faces(&pick, parts)?;
        let order = named.1.map(|(part, ..)| part);
        let lines = feet(&named, parts);
        let [line] = &lines[..] else { return None };
        let off = off_floor(&named, parts);
        let near: BTreeSet<usize> = at.iter().filter_map(|&q| nearest(&lines, q, &off)).map(|(_, foot)| foot).collect();
        let (own, left): (Vec<(usize, &Foot)>, Vec<(usize, &Foot)>) = line.iter().enumerate().partition(|(foot, _)| near.contains(foot));
        if order[0] == order[1] || (side == 0 && left.is_empty() && !every) {
            return None;
        }
        let found = stretches(&named, parts);
        // (feet of unequal height lie on no one line)
        let joints = if uneven(&named, parts) { found } else { openings::mates(&found, found.first()?) };
        // (a face too high for the joint's angle lowered first, as on the whole joint)
        let lowered = face_fit::lowered_alone(s, &pick, parts, size, face);
        let (s, face) = lowered.as_ref().map_or((s, face), |(lower, _)| (lower, fillet_faces(lower).0));
        let mut told: Vec<WeldNotice> = lowered.iter().map(|(_, told)| told.clone()).collect();
        let mut laid: Vec<Path> = Vec::new();
        for (_, foot) in own {
            let on_foot = |j: &&FoundJoint| foot.iter().any(|&path| to_segment(openings::between(j.path, 0.5), path) <= TOUCH);
            let on: Vec<FoundJoint> = joints.iter().filter(on_foot).cloned().collect();
            let legs = on.iter().map(|j| apart_legs(order.map(|part| parts[part].1), j, size, (face, None))).collect::<Option<Vec<f64>>>()?;
            let legs = legs.into_iter().reduce(f64::min)?;
            let (built, _) = fillet_apart_along(s, parts, &order, &on, legs, level, None, None, side == 1).ok()?;
            // (the path's length and what is laid of it told below, of the joint)
            let path = |n: &WeldNotice| matches!(n, WeldNotice::PathLength { .. } | WeldNotice::Fillet(FilletNotice::StopsAtGap { .. }));
            told.extend(built.notices.into_iter().filter(|n| !path(n)));
            let known = direct::told(s, parts, &pick, built.bodies.first()?, size, face, level, 1)?;
            fillet_told(&mut told, known.notices);
            all.bodies.extend(built.bodies);
            laid.extend(foot.iter().copied());
        }
        for notice in told {
            if !all.notices.contains(&notice) {
                all.notices.push(notice);
            }
        }
        all.notices.push(WeldNotice::PathLength { length: run_length([line.first()?.first()?[0], line.last()?.last()?[1]]) });
        all.notices.push(laid_told(1, laid.len(), long(&laid)));
        if side == 0 {
            bare.extend(left.into_iter().flat_map(|(_, foot)| foot.iter().copied()));
        }
    }
    // (and what every fillet gets after its builder)
    larger_than_parts(s, parts, &mut all);
    let in_passes = fillet_passes(s, parts, &mut all, Vec::new()).ok()?;
    if !in_passes && !all.notices.contains(&WeldNotice::PassesNotShown) {
        all.notices.push(WeldNotice::PassesNotShown);
    }
    beside::told(s, parts, &mut all);
    all.bodies = out_of_parts(std::mem::take(&mut all.bodies), parts).0;
    let past = meant::past_notch(s, parts, &all);
    for notice in past.into_iter().chain(not_picked(&bare)) {
        if !all.notices.contains(&notice) {
            all.notices.push(notice);
        }
    }
    (!all.bodies.is_empty()).then_some(all)
}

/// The fillet `s` on each foot clicked of a wall on feet of unequal height, by the builder it would have there by itself, where
/// [`alone`] does not lay it (a concave face, blended toes, a penetration): the other feet are moved up out of a gap's reach, for that
/// builder only. `None` for any other joint, and where the kernel does not move them or one foot clicked has no bead.
fn lifted(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    let line = picked(s, "line", parts).ok()?;
    let [pick] = fillet_joints(&line, parts).0[..] else { return None };
    let named = joint_faces(&pick, parts)?;
    if on_whole_joint(s) || !uneven(&named, parts) {
        return None;
    }
    let (lines, low) = (feet(&named, parts), off_floor(&named, parts));
    let [feet] = &lines[..] else { return None };
    let (part, side, _) = named.1[standing(&named, parts)[0]];
    let (name, body) = parts[part];
    let edges = body.edge_faces_and_points();
    // a point of the foot's flat underside
    let under = |foot: &Foot| {
        let middle = openings::between(*foot.first()?, 0.5);
        let (faces, _) = edges.iter().find(|(faces, points)| {
            let ends = points.first().zip(points.last());
            faces.contains(&(side as u32)) && ends.is_some_and(|(p, q)| to_segment(middle, [arr(*p), arr(*q)]) <= TOUCH)
        })?;
        crate::weld_plug::inner_point(body, *faces.iter().find(|&&f| f as usize != side)? as usize).map(solidcraft_kernel::api::Vec3::from)
    };
    let near: BTreeSet<usize> =
        clicked_at(s, &line, &pick, &named, parts).into_iter().filter_map(|q| nearest(&lines, q, &low)).map(|(_, foot)| foot).collect();
    let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for &k in &near {
        let others = feet.iter().enumerate().filter(|(foot, _)| *foot != k).map(|(_, foot)| under(foot)).collect::<Option<Vec<_>>>()?;
        let up = solidcraft_kernel::offset_faces(body, &others, -(DEFAULT_REACH_MM + 1.0)).ok()?;
        let mut asked = s.clone();
        let means = |p: &WeldPick| p.edge.or(p.face).is_none_or(|q| nearest(&lines, q, &low) == Some((0, k)));
        for picks in asked.picks.values_mut() {
            let own = |p: &WeldPick| p.body.as_deref() == Some(name);
            picks.retain(|p| !own(p) || means(p));
            for p in picks.iter_mut().filter(|p| own(p)) {
                *p = picked_again(&up, p, TOUCH)?;
            }
        }
        let now: Vec<(&str, &Body)> = parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == part { &up } else { body })).collect();
        let (built, _) = build_as_set(&asked, &now, None, false).ok()?;
        all.bodies.extend(built.bodies);
        for notice in built.notices {
            if !curved_floor::of_the_path(&notice) && !all.notices.contains(&notice) {
                all.notices.push(notice);
            }
        }
    }
    let laid: Vec<Path> = near.iter().flat_map(|&k| feet[k].iter().copied()).collect();
    let sides = if s.both_sides { 2 } else { 1 };
    for _ in 0..sides {
        all.notices.push(WeldNotice::PathLength { length: run_length([feet.first()?.first()?[0], feet.last()?.last()?[1]]) });
        all.notices.push(laid_told(1, laid.len(), long(&laid)));
    }
    // (a penetration's fused root lies inside the parts on purpose, as in [`build_as_set`])
    if !s.size.contains_key("s") {
        all.bodies = out_of_parts(std::mem::take(&mut all.bodies), parts).0;
    }
    (!all.bodies.is_empty()).then_some(all)
}

/// Tells in `built`, the fillet `s` laid on the whole of its joints (all around, a From/To, lengths), the feet of their walls that are
/// cut shorter than the one welded and have no bead: the row and the ring run on past an opening on one height only (W617).
fn left_short(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    if s.weld_type != "fillet" || s.path.is_some() || s.stretch.is_some() || s.contact.is_some() {
        return;
    }
    let Ok(line) = picked(s, "line", parts) else { return };
    let leg = fillet_leg_at(s, parts).unwrap_or(0.0) + TOUCH;
    let behind = s.side == "other" && !s.both_sides && !s.all_around;
    let mut told: Vec<WeldNotice> = Vec::new();
    for pick in fillet_joints(&line, parts).0 {
        let pick = if behind { far_pick(&pick, parts) } else { Some(pick) };
        let Some(named) = pick.and_then(|pick| joint_faces(&pick, parts)).filter(|named| uneven(named, parts)) else { continue };
        let low = off_floor(&named, parts);
        // (a length may lie on any bit of a foot)
        let beaded = |path: Path| {
            let steps = (run_length(path) / leg).ceil().max(1.0) as u32;
            let places = (0..=steps).map(|k| openings::between(path, f64::from(k) / f64::from(steps)));
            places.into_iter().any(|q| built.bodies.iter().any(|bead| bead.contains(q.into()) || distance_within(bead, q, leg) <= leg))
        };
        for line in feet_off(&named, parts) {
            let read: Vec<(f64, f64, bool)> =
                line.iter().filter_map(|foot| Some((height(foot, &low)?, long(foot), foot.iter().any(|&path| beaded(path))))).collect();
            let welded: Vec<f64> = read.iter().filter(|(.., bead)| *bead).map(|(high, ..)| *high).collect();
            // (one as high as a foot welded only lies beside the lengths asked for)
            let short = |high: f64| !welded.is_empty() && welded.iter().all(|one| (one - high).abs() > TOUCH);
            told.extend(read.iter().filter(|(high, _, bead)| !bead && short(*high)).map(|&(high, length, _)| short_told(high, length)));
        }
    }
    for notice in told {
        if !built.notices.contains(&notice) {
            built.notices.push(notice);
        }
    }
}

/// Takes the beads on feet nobody clicked out of the fillet `s`, laid as `built` on its whole joints, and
/// tells how long those feet are.
///
/// # Errors
/// Where no bead lies on a foot clicked: why it takes none.
pub(super) fn only_clicked(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) -> Result<()> {
    if on_whole_joint(s) || built.bodies.is_empty() {
        left_short(s, parts, built);
        return Ok(());
    }
    let pieces: Vec<Vec<Body>> = built.bodies.iter().map(pieces_of).collect();
    let Ok(line) = picked(s, "line", parts) else { return Ok(()) };
    let picks = fillet_joints(&line, parts).0;
    // (a bead in one piece lies on one foot, or runs on over the openings; across a gap maybe not on the foot clicked)
    // (nor on a round foot that openings part: its tube clicked alone is that one foot's edge, whose bead is one piece, W673)
    let in_feet = |named: &Named| uneven(named, parts) || round::feet(named, parts).is_some();
    let off_the_floor = |pick: &FilletPick| stand_apart(pick, parts) || joint_faces(pick, parts).is_some_and(|named| in_feet(&named));
    let gapped = || built.notices.iter().any(of_the_gap) || picks.iter().any(off_the_floor);
    if pieces.iter().map(Vec::len).sum::<usize>() < 2 && !gapped() {
        return Ok(());
    }
    let far = s.both_sides || s.side == "other";
    let (mut clicked, mut bare, mut told): (Vec<Path>, Vec<Path>, Vec<Stretch>) = (Vec::new(), Vec::new(), Vec::new());
    // of each joint left bare in part: its stretches on the feet clicked, and the other feet
    let mut cut: Vec<(Vec<Stretch>, Vec<Vec<Stretch>>)> = Vec::new();
    // the heels under a wall clicked, each a joint of its own: the ones meant and the others
    let [heels, others] = bends::heels_clicked(&picked_as_saved(s, "line", parts).unwrap_or_default(), parts);
    clicked.extend(heels.iter().map(|&(_, heel)| heel));
    let mut behind_others: Vec<Path> = Vec::new();
    // a foot clicked of each joint left bare in part, and across a gap every foot clicked, as far as the limit
    let (mut asked, mut across): (Vec<(Named, Path)>, Vec<(Named, Foot)>) = (Vec::new(), Vec::new());
    let limit = max_gap(s, None).map_or(f64::INFINITY, |limit| limit.mm + GAP_SLACK);
    for pick in picks {
        let Some(named) = joint_faces(&pick, parts) else { continue };
        let at = clicked_at(s, &line, &pick, &named, parts);
        // (the side behind on the same feet, by the same clicks)
        let behind = if far { far_pick(&pick, parts).and_then(|far| joint_faces(&far, parts)) } else { None };
        if named.1.iter().any(|&(part, face, _)| others.iter().any(|(bend, _)| *bend == (part, face))) {
            behind_others.extend(behind.iter().flat_map(|named| feet(named, parts)).flatten().flatten());
            continue;
        }
        let front = (s.both_sides || !far).then_some(named);
        let apart = stand_apart(&pick, parts);
        for (side, named) in front.into_iter().chain(behind).enumerate() {
            let off = off_floor(&named, parts);
            let mut gone: Vec<Path> = Vec::new();
            let within = |path: Path| if apart { reached(path, limit, &off) } else { path };
            if (apart || uneven(&named, parts))
                && let Some((dead, others)) = past_limit(&named, parts, &at, limit)
            {
                asked.extend(dead.first().map(|&foot| (named, foot)));
                gone.clone_from(&dead);
                if side == 0 {
                    across.extend(dead.into_iter().map(|foot| (named, vec![foot])));
                }
                // (`None`: another foot clicked is within the limit)
                if let Some(others) = others {
                    for path in others {
                        let stretch = (vec![path], run_length(path));
                        if side == 0 && !told.contains(&stretch) {
                            told.push(stretch);
                        }
                        bare.push(within(path));
                    }
                    continue;
                }
            }
            let lines = feet(&named, parts);
            if lines.is_empty() {
                // (a bead on no straight joint: known by the places that name it)
                clicked.extend(named.0.map(|p| [p, p]));
            }
            // (one too far off to be among `lines` is told as refused, and no foot beside it was clicked in its place)
            let away = |q: [f64; 3], paths: &[Path]| paths.iter().map(|&path| to_segment(q, path)).fold(f64::INFINITY, f64::min);
            let laid = lines.concat().concat();
            let meant = at.iter().filter(|&&q| away(q, &gone) + TOUCH >= away(q, &laid));
            let near: BTreeSet<(usize, usize)> = meant.filter_map(|&q| nearest(&lines, q, &off)).collect();
            if apart && side == 0 {
                across.extend(near.iter().map(|&(l, k)| (named, lines[l][k].iter().map(|&path| within(path)).collect())));
            }
            if !apart && side == 0 && uneven(&named, parts) {
                across.extend(near.iter().map(|&(l, k)| (named, lines[l][k].clone())));
            }
            for (l, line) in lines.iter().enumerate() {
                let kept = |foot: usize| near.contains(&(l, foot)) || near.iter().all(|&(k, _)| k != l);
                let (own, left): (Vec<(usize, Vec<Stretch>)>, Vec<(usize, Vec<Stretch>)>) =
                    by_stretch(&named, line, parts).into_iter().enumerate().partition(|(foot, _)| kept(*foot));
                // (on what was joined to the part clicked since: taken out as another foot is, and not told)
                let (mut on_own, mut joined): (Vec<Stretch>, Vec<Stretch>) = (Vec::new(), Vec::new());
                for (k, foot) in own {
                    let clicks: Vec<[f64; 3]> = at.iter().copied().filter(|&q| nearest(&lines, q, &off) == Some((l, k))).collect();
                    let others = line.get(k).map(|paths| joined_since(s, &named, paths, &clicks, parts)).unwrap_or_default();
                    for (i, stretch) in foot.into_iter().enumerate() {
                        if others.contains(&i) { joined.push(stretch) } else { on_own.push(stretch) }
                    }
                }
                let own = on_own;
                let mut left: Vec<Vec<Stretch>> = left.into_iter().map(|(_, foot)| foot).collect();
                if side == 0 {
                    told.extend(left.iter().flatten().filter(|stretch| !told.contains(stretch)).cloned().collect::<Vec<Stretch>>());
                }
                if !joined.is_empty() {
                    left.push(joined);
                }
                clicked.extend(own.iter().flat_map(|(places, _)| places).map(|&path| within(path)));
                bare.extend(left.iter().flatten().flat_map(|(places, _)| places).map(|&path| within(path)));
                if !left.is_empty() {
                    asked.extend(own.first().and_then(|(places, _)| places.first()).map(|&path| (named, path)));
                    cut.push((own, left));
                }
            }
        }
    }
    // (the other side's, where it is no joint of the foot clicked as well)
    behind_others.retain(|path| !clicked.contains(path));
    let front = s.both_sides || !far;
    if !front {
        told.extend(behind_others.iter().map(|&path| (vec![path], run_length(path))));
    }
    bare.extend(behind_others);
    bare.extend(others.iter().filter(|_| front).map(|&(_, heel)| heel));
    if bare.is_empty() && across.len() < 2 {
        return Ok(());
    }
    // (a later pass lies up to a leg off the joint's line)
    let leg = fillet_leg_at(s, parts).unwrap_or(0.0) + TOUCH;
    let on_bare = |piece: &Body| {
        let off = off(piece, &bare, leg);
        off <= leg && off + TOUCH < self::off(piece, &clicked, off + TOUCH)
    };
    let mut left = Vec::new();
    for (body, pieces) in built.bodies.iter().zip(pieces) {
        let count = pieces.len();
        let own: Vec<Body> = pieces.into_iter().filter(|piece| !on_bare(piece)).collect();
        if own.len() == count { left.push(body.clone()) } else { left.extend(own) }
    }
    // (what lies on the other feet was not asked for)
    if left.is_empty() {
        return Err(asked.iter().find_map(|(named, foot)| refusal(s, parts, named, *foot)).unwrap_or(NOT_ON_FOOT));
    }
    let whole_bead = std::mem::replace(&mut built.bodies, left);
    // (one of several feet clicked that has none; up to 5 mm off the gap builder says so)
    // (it names one foot of the joint, which with some left bare need not be the one clicked)
    let told_one = || built.notices.iter().any(|n| matches!(n, WeldNotice::Curved(words) if words.contains(NO_BEAD_ON)));
    if across.len() > 1 && (!bare.is_empty() || !told_one()) {
        let welded = |foot: &Foot| built.bodies.iter().any(|bead| off(bead, foot, leg) <= leg);
        let without = across.iter().filter(|(_, foot)| !welded(foot));
        let why = without.filter_map(|(named, foot)| Some(refusal(s, parts, named, *foot.first()?).unwrap_or(NOT_ON_FOOT)));
        let mut told: Vec<String> = why.map(|why| format!("A foot clicked carries no bead: {}", in_plain_words(&why))).collect();
        told.dedup();
        built.notices.extend(told.into_iter().map(WeldNotice::Curved));
    }
    let lies_on = |(places, _): &Stretch| places.iter().any(|&path| covered(path, &built.bodies));
    let all = |stretches: &[Stretch]| stretches.iter().map(|(_, length)| length).sum::<f64>();
    let along = |stretches: &[Stretch], bodies: &[Body]| {
        laid_on_lines(&stretches.iter().flat_map(|(places, _)| places).copied().collect::<Vec<Path>>(), bodies)
    };
    // the joint's stretches as told, now the ones laid; told is the joint up to its openings, or the bead where that stops
    // before one that is wider further up (W248)
    for (mut laid, others) in cut {
        let count = laid.len() + others.iter().map(Vec::len).sum::<usize>();
        let whole = all(&laid) + others.iter().map(|foot| all(foot)).sum::<f64>();
        let short = along(&laid, &whole_bead) + others.iter().map(|foot| along(foot, &whole_bead)).sum::<f64>();
        let is = |length: f64, one: f64| (length - one).abs() <= TOUCH * count as f64;
        // (a foot not clicked whose bead is one with the foot clicked, round a bend, keeps it)
        laid.extend(others.into_iter().filter(|foot| foot.iter().any(lies_on)).flatten());
        if laid.len() == count {
            continue;
        }
        let stops = |n: &mut WeldNotice| match n {
            WeldNotice::Fillet(FilletNotice::StopsAtGap { joint, stretches, length })
                if *stretches == count && (is(*length, whole) || is(*length, short)) =>
            {
                let long = if is(*length, whole) { all(&laid) } else { along(&laid, &built.bodies) };
                let now = laid_told(*joint, laid.len(), long);
                *n = now;
                true
            }
            _ => false,
        };
        built.notices.iter_mut().any(stops);
    }
    // (weld all found joints gives each stretch a weld of its own)
    told.retain(|stretch| !lies_on(stretch));
    // (a bead in a bend's curve starts a little off the heel itself)
    let welded = |heel: Path| built.bodies.iter().any(|bead| off(bead, &[heel], leg) <= leg);
    let left: Vec<Path> = others.iter().map(|&(_, heel)| heel).filter(|&heel| front && !welded(heel)).collect();
    if !left.is_empty() {
        built.notices.push(WeldNotice::FootLaid { length: heels.iter().map(|&(_, heel)| run_length(heel)).sum() });
        told.extend(left.into_iter().map(|heel| (vec![heel], run_length(heel))));
    }
    if s.contact.is_none()
        && let Some(notice) = not_picked_long(&told.iter().map(|(_, length)| *length).collect::<Vec<f64>>())
        && !built.notices.contains(&notice)
    {
        built.notices.push(notice);
    }
    Ok(())
}

/// The straight corners between the faces of the joint `named`, of two parts, also where they stand further apart
/// than a fillet bridges (a leaning wall's far foot, however far off it is).
fn far_off(named: &Named, parts: &[(&str, &Body)]) -> Vec<FoundJoint> {
    let [a, b] = named.1.map(|(part, ..)| part);
    if a == b {
        return Vec::new();
    }
    // (no foot: a side of the wall, which rises from the floor)
    let rises = |j: &FoundJoint| (j.gap[1] - j.gap[0]).abs() > 0.5 * run_length(j.path);
    let within = |reach: f64| {
        let mut found = corners_within([parts[a].1, parts[b].1], reach).unwrap_or_default();
        found.retain(|j| of_joint(named, j) && !rises(j));
        found
    };
    let found = within(NEIGHBOUR_REACH);
    match furthest(named, &found, parts) {
        Some(off) if off > NEIGHBOUR_REACH => within(off + TOUCH),
        _ => found,
    }
}

/// How far off the floor of the joint `named` the last foot of its leaning wall ends: the wall's edges in line with the
/// lowest foot of `found` (W631). `None` where all of them stand level: the others in line are as near.
fn furthest(named: &Named, found: &[FoundJoint], parts: &[(&str, &Body)]) -> Option<f64> {
    let foot = found.iter().filter(|j| (j.gap[1] - j.gap[0]).abs() > TOUCH).min_by(|x, y| least(x).total_cmp(&least(y)))?;
    let wall = foot.edge.0;
    let ((part, side, _), floor) = (named.1[wall], 1 - wall);
    // (its line, on past both ends of any wall)
    let line = [-1e3, 1e3].map(|t| openings::between(foot.path, t));
    let edges = parts[part].1.edge_faces_and_points();
    let own = edges.iter().filter(|(faces, _)| faces.contains(&(side as u32))).flat_map(|(_, points)| points).map(|p| arr(*p));
    own.filter(|q| to_segment(*q, line) <= TOUCH).map(|q| affine::distance_along(named.0[floor], named.1[floor].2, q)).reduce(f64::max)
}

/// How far the nearer end of `j` stands off.
fn least(j: &FoundJoint) -> f64 {
    j.gap[0].min(j.gap[1])
}

/// How far off the floor of the joint `named` a place lies: the gap there, on an edge of the standing part.
fn off_floor(named: &Named, parts: &[(&str, &Body)]) -> impl Fn([f64; 3]) -> f64 + use<> {
    let floor = standing(named, parts)[1];
    let (at, up) = (named.0[floor], named.1[floor].2);
    move |q| affine::distance_along(at, up, q)
}

/// `path` as far as the gap under it (`off`, [`off_floor`]) is within `limit`; all of one that is past it at both ends.
fn reached(path: Path, limit: f64, off: &dyn Fn([f64; 3]) -> f64) -> Path {
    let [from, to] = path.map(off);
    if from.max(to) <= limit || from.min(to) > limit {
        return path;
    }
    let stop = openings::between(path, (limit - from) / (to - from));
    if from < to { [path[0], stop] } else { [stop, path[1]] }
}

/// The feet of the joint `named` clicked at `at` that stand past `limit` all along, beside one in line that does not; and
/// where no click is on such a one, those others. `None` where no foot clicked stands so far off.
fn past_limit(named: &Named, parts: &[(&str, &Body)], at: &[[f64; 3]], limit: f64) -> Option<(Vec<Path>, Option<Vec<Path>>)> {
    let found = on_feet(far_off(named, parts));
    if found.iter().all(|j| least(j) <= limit) {
        return None;
    }
    let on = |foot: &Foot| {
        let lies = |j: &&FoundJoint| foot.iter().any(|&path| to_segment(openings::between(j.path, 0.5), path) <= TOUCH);
        found.iter().filter(lies).collect::<Vec<&FoundJoint>>()
    };
    let holds = |foot: &Foot| on(foot).into_iter().any(|j| least(j) <= limit);
    // (another line is no foot of it: the top of an opening, a step)
    let mut lines = one_wall(named, in_feet(named, &openings::runs(&found), parts), parts);
    lines.retain(|line| line.iter().any(holds));
    let off = off_floor(named, parts);
    let near: BTreeSet<(usize, usize)> = at.iter().filter_map(|&q| nearest(&lines, q, &off)).collect();
    let (held, dead): (Vec<&Foot>, Vec<&Foot>) = near.iter().map(|&(l, k)| &lines[l][k]).partition(|foot| holds(foot));
    let dead: Vec<Path> = dead.into_iter().filter_map(|foot| foot.first().copied()).collect();
    if dead.is_empty() {
        return None;
    }
    let others = || lines.iter().flatten().flat_map(on).filter(|j| least(j) <= limit).map(|j| j.path).collect();
    Some((dead, held.is_empty().then(others)))
}

/// Why the foot `foot` of the joint `named` takes no bead of the fillet `s`, as the gap builder says it of that foot alone.
fn refusal(s: &WeldSettings, parts: &[(&str, &Body)], named: &Named, foot: Path) -> Option<WeldBuildRefusal> {
    // (the foot may be told as far as the limit only)
    let middle = |path: Path| openings::between(path, 0.5);
    let on = |j: &FoundJoint| to_segment(middle(j.path), foot) <= TOUCH || to_segment(middle(foot), j.path) <= TOUCH;
    let joint = far_off(named, parts).into_iter().find(on)?;
    let order = named.1.map(|(part, ..)| part);
    let legs = apart_legs(order.map(|part| parts[part].1), &joint, fillet_size(s).ok()?, fillet_faces(s))?;
    fillet_apart_along(s, parts, &order, std::slice::from_ref(&joint), legs, level(s), None, None, false).err()
}

/// The stretches of the fillet `s`'s joints on the feet nobody clicked, which stay bare ([`only_clicked`]); of a weld laid on the
/// whole of its joint those on bearers joined to its own since ([`at_own_bearers`]).
pub(super) fn left_bare(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<[[f64; 3]; 2]> {
    if on_whole_joint(s) {
        return at_bearer::on_others(s, parts);
    }
    let Ok(clicked) = picked(s, "line", parts) else { return Vec::new() };
    let mut bare: Vec<Path> = Vec::new();
    for named in fillet_joints(&clicked, parts).0.iter().filter_map(|pick| joint_faces(pick, parts)) {
        let lines = feet(&named, parts);
        let off = off_floor(&named, parts);
        let at = clicks(&clicked, &named, parts);
        let near: BTreeSet<(usize, usize)> = at.iter().filter_map(|&q| nearest(&lines, q, &off)).collect();
        for &(l, k) in &near {
            let on_it: Vec<[f64; 3]> = at.iter().copied().filter(|&q| nearest(&lines, q, &off) == Some((l, k))).collect();
            let others = joined_since(s, &named, &lines[l][k], &on_it, parts);
            bare.extend(lines[l][k].iter().enumerate().filter(|(i, _)| others.contains(i)).map(|(_, &path)| path));
        }
        for (l, line) in lines.iter().enumerate().filter(|(l, _)| near.iter().any(|(k, _)| k == l)) {
            let left = line.iter().enumerate().filter(|(foot, _)| !near.contains(&(l, *foot)));
            bare.extend(left.flat_map(|(_, foot)| foot.iter().copied()));
        }
    }
    bare
}

/// Whether the clicks `at` on face `face` of part `name` mean the same foot of a fillet's joint; true where
/// they name no joint, or two joints: a second click there is the face clicked again. So it is, unless the face
/// is picked `alone`, on the part the other stands on: its clicks choose no foot beside other picks ([`clicks`]).
pub fn one_foot_clicked(parts: &[(&str, &Body)], name: &str, face: usize, at: [[f64; 3]; 2], alone: bool) -> bool {
    let Some(part) = parts.iter().position(|(n, _)| *n == name) else { return true };
    // (a wall over a bend that a cutout parts: the heel nearest each click)
    let [[one, _], [two, _]] = at.map(|q| bends::heels_clicked(&[Picked { part, index: face, at: Some(q), edge: false }], parts));
    if !one.is_empty() && !two.is_empty() {
        return one.iter().any(|heel| two.contains(heel));
    }
    let named = |q: [f64; 3]| {
        let line = vec![Picked { part, index: face, at: Some(q), edge: false }];
        let line = one_face::near_the_joint(side_foot::by_feet(line, parts), parts);
        joint_faces(fillet_joints(&line, parts).0.first()?, parts)
    };
    let [Some(one), Some(two)] = at.map(named) else { return curved_floor::one_foot(parts, part, face, at) };
    let (stands, side, _) = one.1[standing(&one, parts)[0]];
    if key(&one) != key(&two) || (!alone && (stands, side) != (part, face)) {
        return true;
    }
    let lines = feet_off(&one, parts);
    if lines.is_empty() {
        return curved_floor::one_foot(parts, part, face, at);
    }
    let off = off_floor(&one, parts);
    nearest(&lines, at[0], &off) == nearest(&lines, at[1], &off)
}

/// The foot a pick means of a joint that stands on several.
#[derive(Clone)]
pub(super) struct OnFoot {
    /// Its line and its place on it, in `lines`.
    at: (usize, usize),
    lines: Vec<Vec<Foot>>,
}

impl OnFoot {
    /// Whether this foot and `other` of one joint are welded as one. (Feet on two lines are: one click on
    /// either welds what lies on the other line too, [`only_clicked`].)
    pub(super) fn is(&self, other: &Self) -> bool {
        self.at.0 != other.at.0 || self.at.1 == other.at.1
    }

    /// Whether an edge of the joint, by its ends, is not on another foot of this one's line.
    pub(super) fn holds(&self, edge: Path) -> bool {
        nearest(&self.lines, openings::between(edge, 0.5), &|_| 0.0).is_none_or(|at| at.0 != self.at.0 || at.1 == self.at.1)
    }
}

/// The foot each of a fillet's picks `clicked` means, `on` the two faces of the joint it names, `named` the
/// joints read; `None` where the joint has one. The clicks that choose the foot are those of [`clicks`]: another
/// (the floor's, the front's beside a foot edge) goes with the foot chosen that is nearest it.
pub(super) fn of_each(
    parts: &[(&str, &Body)],
    clicked: &[Option<Picked>],
    on: &[Option<[(usize, usize); 2]>],
    named: &[Named],
) -> Vec<Option<OnFoot>> {
    let mut out: Vec<Option<OnFoot>> = vec![None; clicked.len()];
    let mut done: Vec<[(usize, usize); 2]> = Vec::new();
    for joint in on.iter().flatten() {
        if done.contains(joint) {
            continue;
        }
        done.push(*joint);
        let Some(named) = named.iter().find(|named| key(named) == *joint) else { continue };
        let faces = named.1;
        let order = standing(named, parts);
        let mut lines = apart(feet(named, parts), order.map(|k| faces[k]), parts);
        // (one that ends further off than a fillet bridges is no weld of its own: refused, it kept the others from being made)
        let low = off_floor(named, parts);
        let bridged = |foot: &Foot| foot.iter().flatten().all(|&p| low(p) <= DEFAULT_REACH_MM);
        lines.iter_mut().for_each(|line| line.retain(bridged));
        if lines.iter().all(|line| line.len() < 2) {
            continue;
        }
        let own: Vec<(usize, Picked, [f64; 3])> = clicked
            .iter()
            .zip(on)
            .enumerate()
            .filter(|(_, (_, of))| **of == Some(*joint))
            .filter_map(|(k, (p, _))| p.as_ref().and_then(|p| Some((k, *p, p.at?))))
            .collect();
        let of = |takes: &dyn Fn(&Picked) -> bool| -> Vec<usize> { own.iter().filter(|(_, p, _)| takes(p)).map(|(k, ..)| *k).collect() };
        let on_face = |k: usize| of(&|p| !p.edge && (p.part, p.index) == (faces[k].0, faces[k].1));
        let mut choose = [of(&|p| p.edge), on_face(order[0]), on_face(order[1]), of(&|_| true)].into_iter();
        let choose = choose.find(|picks| !picks.is_empty()).unwrap_or_default();
        // (a click on such a foot chooses none: it goes with the foot clicked nearest it, whose weld tells of the other)
        let every = apart(feet_off(named, parts), order.map(|k| faces[k]), parts);
        let on = |q: [f64; 3]| nearest(&every, q, &low).filter(|&(l, k)| bridged(&every[l][k])).and_then(|_| nearest(&lines, q, &low));
        let chosen: BTreeSet<(usize, usize)> = own.iter().filter(|(k, ..)| choose.contains(k)).filter_map(|&(.., q)| on(q)).collect();
        for &(k, _, q) in &own {
            let off = |at: &(usize, usize)| lines[at.0][at.1].iter().map(|&path| to_segment(q, path)).fold(f64::INFINITY, f64::min);
            let own = if choose.contains(&k) { on(q) } else { None };
            let at = own.or_else(|| chosen.iter().copied().min_by(|x, y| off(x).total_cmp(&off(y))));
            out[k] = at.map(|at| OnFoot { at, lines: lines.clone() });
        }
    }
    out
}

/// `lines` ([`feet`]) of the joint between the standing face `stand` and the `seat`, two feet made one where the
/// opening between them is no longer or no higher than a gap a weld fills: a bead may run on over it, and a weld
/// a foot would lay it twice.
/// shortcut: so a notch up to 5 mm high or long with both sides clicked is one weld; ask the bead if it must be two.
fn apart(lines: Vec<Vec<Foot>>, [stand, seat]: [(usize, usize, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    let wall = parts[stand.0].1;
    let slight = |opening: Path| {
        // (just over the floor and inside the wall's face)
        let from = vsub(vadd(openings::between(opening, 0.5), vscale(seat.2, TOUCH)), vscale(stand.2, TOUCH));
        let over = || wall.face_hits_by_ray(from, seat.2).is_ok_and(|hits| hits.first().is_some_and(|hit| hit.distance <= DEFAULT_REACH_MM));
        run_length(opening) <= DEFAULT_REACH_MM || over()
    };
    let joined = |line: Vec<Foot>| {
        let mut out: Vec<Foot> = Vec::new();
        for foot in line {
            let opening = out.last().and_then(|last| Some([last.last()?[1], foot.first()?[0]]));
            match out.last_mut() {
                Some(last) if opening.is_some_and(slight) => last.extend(foot),
                _ => out.push(foot),
            }
        }
        out
    };
    lines.into_iter().map(joined).collect()
}

/// The two faces (part, face) of a joint, whichever was named first.
fn key((_, on): &Named) -> [(usize, usize); 2] {
    let mut key = on.map(|(part, face, _)| (part, face));
    key.sort_unstable();
    key
}

/// Where the picks `line` of the fillet `s` click its joint `pick`, read as `named` ([`clicks`]). Across a gap as they were
/// saved: one face clicked alone was put at the nearest foot found, which need not be the one clicked (W560). So are those on
/// a wall with one foot cut short: it was put at the one that touches (W617).
fn clicked_at(s: &WeldSettings, line: &[Picked], pick: &FilletPick, named: &Named, parts: &[(&str, &Body)]) -> Vec<[f64; 3]> {
    let saved = if stand_apart(pick, parts) || uneven(named, parts) { picked_as_saved(s, "line", parts).ok() } else { None };
    clicks(saved.as_deref().unwrap_or(line), named, parts)
}

/// Where the picks `line` click the joint `named`: its edges picked, else the standing part's face, else the
/// other face. A face picked with an edge of the joint, or the floor picked with the wall, only names the
/// joint, wherever it is clicked (W348).
fn clicks(line: &[Picked], named: &Named, parts: &[(&str, &Body)]) -> Vec<[f64; 3]> {
    let names = |p: &Picked| {
        let joints = fillet_joints(&one_face::near_the_joint(vec![*p], parts), parts).0;
        joints.iter().filter_map(|pick| joint_faces(pick, parts)).any(|other| key(&other) == key(named))
    };
    let of = |takes: &dyn Fn(&Picked) -> bool| -> Vec<[f64; 3]> { line.iter().filter(|p| takes(p)).filter_map(|p| p.at).collect() };
    let edges = of(&|p| p.edge && names(p));
    if !edges.is_empty() {
        return edges;
    }
    let (pair, on) = *named;
    let faces = standing(named, parts).map(|k| of(&|p| !p.edge && (p.part, p.index) == (on[k].0, on[k].1)));
    if let Some(on_face) = faces.into_iter().find(|at| !at.is_empty()) {
        return on_face;
    }
    // (a face beside the joint, a flange over its wall)
    let beside = of(&|p| !p.edge && names(p));
    if beside.is_empty() { vec![pair[0]] } else { beside }
}

/// The stretches `joints` of the joint between two faces, less the tops of openings: the edge over an opening no higher than
/// a gap a weld fills is found as a stretch across that gap, on a line of its own (W559). A top reaches the sides of its
/// opening, over a corner no rounder than the opening is high; a shorter foot stands clear of them.
pub(super) fn on_feet(joints: Vec<FoundJoint>) -> Vec<FoundJoint> {
    let off = |j: &FoundJoint| j.gap[0].max(j.gap[1]);
    let mut tops: BTreeSet<usize> = BTreeSet::new();
    for before in &joints {
        let line = openings::mates(&joints, before);
        let Some([one, two]) = line.windows(2).find(|two| two[0].path == before.path).map(|two| [&two[0], &two[1]]) else { continue };
        let (sides, low) = ([one.path[1], two.path[0]], off(one).min(off(two)));
        let in_line = |j: &FoundJoint| line.iter().any(|on| to_segment(openings::between(j.path, 0.5), on.path) <= TOUCH);
        let top = |j: &FoundJoint| {
            let (rise, ends) = (off(j) - low, j.path);
            let reaches = |side: [f64; 3]| ends.iter().any(|&p| run_length([side, p]) <= std::f64::consts::SQRT_2 * rise + TOUCH);
            rise > TOUCH && sides.into_iter().all(reaches) && !in_line(j)
        };
        tops.extend(joints.iter().enumerate().filter(|(_, j)| top(j)).map(|(k, _)| k));
    }
    // (over an opening between feet of unequal height, on a line with neither: each of its ends reaches another lower one)
    let over_two = |j: &FoundJoint| {
        let reached = |end: [f64; 3]| {
            joints.iter().position(|low| {
                let rise = off(j) - off(low);
                rise > TOUCH && low.path.iter().any(|&p| run_length([end, p]) <= std::f64::consts::SQRT_2 * rise + TOUCH)
            })
        };
        matches!(j.path.map(reached), [Some(one), Some(two)] if one != two)
    };
    tops.extend(joints.iter().enumerate().filter(|(_, j)| over_two(j)).map(|(k, _)| k));
    joints.into_iter().enumerate().filter(|(k, _)| !tops.contains(k)).map(|(_, j)| j).collect()
}

/// The two faces of the joint `named`, the standing one first ([`standing_first`]). A wall in one part with its floor has
/// no foot to tell it by, and the top of a notch in it lay further off than the wall is thick: the floor was taken for the
/// wall (W560). There the wall is the face that the other one runs on behind. Between two parts, where no foot lies flat (a
/// wall that leans more than 2.5 degrees), it is the one whose edge lies in the joint.
fn standing(named: &Named, parts: &[(&str, &Body)]) -> [usize; 2] {
    let key = named.1.map(|(part, face, _)| (part, face));
    kept(
        parts,
        |a| a.standing.get(&key).copied(),
        |a, found| {
            a.standing.insert(key, found);
        },
        || standing_made(named, parts),
    )
}

/// [`standing`] worked out.
fn standing_made(named: &Named, parts: &[(&str, &Body)]) -> [usize; 2] {
    let (pair, on) = *named;
    let body = parts[on[0].0].1;
    if on[0].0 == on[1].0 && on.iter().all(|&(_, face, _)| body.planar_face(face).is_some()) {
        let edges = body.edge_faces_and_points();
        let shared = crate::weld_fillet::joint_edges(body, on[0].1, on[1].1).unwrap_or_default();
        let ends: Vec<Path> = shared
            .iter()
            .filter_map(|(edge, _)| edges.get(*edge))
            .filter_map(|(_, points)| Some([arr(*points.first()?), arr(*points.last()?)]))
            .collect();
        let runs_on = |wall: usize| {
            let ((_, _, out), (_, floor, up)) = (on[wall], on[1 - wall]);
            ends.iter().any(|&path| {
                // (from just inside the wall, over the floor, to its back, and a little past that)
                let middle = openings::between(path, 0.5);
                let from = vsub(vadd(middle, vscale(up, TOUCH)), vscale(out, TOUCH));
                let back = body.face_hits_by_ray(from, vscale(out, -1.0)).ok().and_then(|hits| hits.first().map(|hit| hit.distance));
                let behind = back.map(|thick| vsub(middle, vscale(out, thick + 3.0 * TOUCH)));
                let there = behind.and_then(|q| body.face_within(q.into(), TOUCH).ok().flatten());
                there.is_some_and(|f| f == floor || body.faces_flush_with(floor, &[f]).is_ok_and(|flush| !flush.is_empty()))
            })
        };
        match [runs_on(0), runs_on(1)] {
            [true, false] => return [0, 1],
            [false, true] => return [1, 0],
            _ => {}
        }
    }
    let flat = on.iter().all(|&(part, face, _)| parts[part].1.planar_face(face).is_some());
    if flat && on[0].0 != on[1].0 && (0..2).all(|wall| foot_off(pair, on, wall, parts) > TOUCH) {
        let joints = far_off(named, parts);
        if let Some(joint) = joints.iter().min_by(|x, y| least(x).total_cmp(&least(y))) {
            return if joint.edge.0 == 0 { [0, 1] } else { [1, 0] };
        }
    }
    standing_first(pair, on, parts)
}

/// Whether `j`, found between the two parts of the joint `named` in its order, is a straight inside corner of its faces.
fn of_joint((_, [a, b]): &Named, j: &FoundJoint) -> bool {
    j.kind == JointKind::InsideCorner && j.arc.is_none() && j.faces.iter().all(|f| f.face == if f.part == 0 { a.1 } else { b.1 })
}

/// The straight inside corners found between the faces of the joint `named`, of two parts; of a leaning wall also those that
/// start within a fillet's reach and end past it.
fn stretches(named: &Named, parts: &[(&str, &Body)]) -> Vec<FoundJoint> {
    let [a, b] = named.1.map(|(part, ..)| part);
    let mut found = find_joints([parts[a].1, parts[b].1], DEFAULT_REACH_MM).unwrap_or_default();
    found.retain(|j| of_joint(named, j));
    let flat = named.1.iter().all(|&(part, face, _)| parts[part].1.planar_face(face).is_some());
    if flat && (found.is_empty() || found.iter().any(|j| (j.gap[1] - j.gap[0]).abs() > TOUCH)) {
        let mut more = far_off(named, parts);
        more.retain(|j| least(j) <= DEFAULT_REACH_MM && j.gap[0].max(j.gap[1]) > DEFAULT_REACH_MM);
        found.extend(more);
    }
    on_feet(found)
}

/// The stretches of each foot of `line`, one of the lines [`feet`] reads the joint `named` in.
fn by_stretch(named: &Named, line: &[Foot], parts: &[(&str, &Body)]) -> Vec<Vec<Stretch>> {
    // (places on the ring itself: a chord leaves it)
    let arc = |arc: round::Arc| -> Stretch { (arc.chords.iter().map(|&[p, _]| [p, p]).collect(), arc.length) };
    match round::feet(named, parts) {
        Some(feet) => feet.into_iter().map(|foot| foot.into_iter().map(arc).collect()).collect(),
        None => line.iter().map(|foot| foot.iter().map(|&path| (vec![path], run_length(path))).collect()).collect(),
    }
}

/// The straight stretches of the joint `named`, by the line they lie on and the foot of the standing part they
/// are on; a round foot that openings part as one line of its arcs ([`round::feet`]). An opening parts two feet
/// where nothing stands in it: no wall over a hole in the floor, no rib crossing the joint.
fn feet(named: &Named, parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    if let Some(feet) = round::feet(named, parts) {
        return vec![feet.into_iter().map(|foot| foot.into_iter().flat_map(|arc| arc.chords).collect()).collect()];
    }
    let [a, b] = named.1.map(|(part, face, _)| (part, face));
    let pieces: Vec<JointRead> = if a.0 == b.0 {
        let body = parts[a.0].1;
        let edges = body.edge_faces_and_points();
        let read = |(edge, _): (usize, [usize; 2])| {
            let (_, points) = edges.get(edge).filter(|_| matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line))?;
            let ends = [arr(*points.first()?), arr(*points.last()?)];
            Some(JointRead { ends, length: run_length(ends) })
        };
        crate::weld_fillet::joint_edges(body, a.1, b.1).unwrap_or_default().into_iter().filter_map(read).collect()
    } else {
        openings::runs(&stretches(named, parts))
    };
    let lines = in_feet(named, &pieces, parts);
    if a.0 == b.0 { lines } else { one_wall(named, lines, parts) }
}

/// How far off the floor (`off`, [`off_floor`]) a foot stands that is level over it; `None` for one that leans or is sunk in it.
fn height(foot: &[Path], off: &dyn Fn([f64; 3]) -> f64) -> Option<f64> {
    let first = off(foot.first()?[0]);
    (first >= -TOUCH && foot.iter().flatten().all(|&p| (off(p) - first).abs() <= TOUCH)).then_some(first)
}

/// `lines` ([`in_feet`]) with the level feet of one wall that stand at unequal heights in one line, in order along it: one
/// touches the floor, the next was cut 1 mm short (W617). As lines of their own each was taken for clicked. A step beside a lower
/// foot, and the top of an opening, are none: the wall goes on down past their end.
/// Nor is a foot on a pad of its own ([`on_a_pad`]).
fn one_wall(named: &Named, lines: Vec<Vec<Foot>>, parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    if lines.len() < 2 {
        return lines;
    }
    let off = off_floor(named, parts);
    let [stand, seat] = standing(named, parts).map(|k| named.1[k]);
    let step = |foot: &Foot| {
        let Some((&[from, _], &[_, to])) = foot.first().zip(foot.last()) else { return false };
        // (just under the foot and inside the wall's face)
        let past = |run: Path, by: f64| vsub(openings::between(run, 1.0 + by / run_length(run)), vscale(vadd(seat.2, stand.2), 2.0 * TOUCH));
        [[from, to], [to, from]].into_iter().any(|run| curved_floor::PAST_RIM.into_iter().any(|by| holds(parts[stand.0].1, past(run, by))))
    };
    let own = |foot: &Foot| height(foot, &off).is_some_and(|high| high <= TOUCH || !(step(foot) || on_a_pad(named, foot, high, parts)));
    if lines.iter().filter(|line| line.iter().any(own)).count() < 2 {
        return lines;
    }
    let (mut wall, mut out): (Vec<Foot>, Vec<Vec<Foot>>) = (Vec::new(), Vec::new());
    for line in lines {
        let (feet, rest): (Vec<Foot>, Vec<Foot>) = line.into_iter().partition(own);
        wall.extend(feet);
        if !rest.is_empty() {
            out.push(rest);
        }
    }
    let Some(&[from, to]) = wall.first().and_then(|foot| foot.first()) else { return out };
    let way = affine::translated_point(to, from.map(|v| -v));
    let along = |p: [f64; 3]| affine::distance_along(from, way, p);
    for foot in &mut wall {
        if foot.first().is_some_and(|&[a, b]| along(b) < along(a)) {
            foot.reverse();
            foot.iter_mut().for_each(|path| path.reverse());
        }
    }
    let start = |foot: &Foot| foot.first().map_or(0.0, |path| along(path[0]));
    wall.sort_by(|x, y| start(x).total_cmp(&start(y)));
    out.insert(0, wall);
    out
}

/// Whether the foot `foot`, `high` over the floor of the joint `named`, stands on something else there: a pad laid on the floor, or a
/// step of the floor's own part. It is not cut short, its joint is with that.
fn on_a_pad(named: &Named, foot: &Foot, high: f64, parts: &[(&str, &Body)]) -> bool {
    let [stand, seat] = standing(named, parts).map(|k| named.1[k]);
    let down = vscale(seat.2, -1.0);
    // (just inside the wall's face)
    let under = |path: Path| vsub(openings::between(path, 0.5), vscale(stand.2, 2.0 * TOUCH));
    foot.iter().all(|&path| over_another(parts, [stand.0, seat.0], under(path), down, high))
}

/// Whether the place `under` of a part's underside that looks `down` has something else under it than the floor it is measured from, no
/// further off than a fillet bridges: a part that is neither of `pair` (that part and the floor's) and comes before the floor, or a face
/// of the floor's own part nearer than `high`.
fn over_another(parts: &[(&str, &Body)], pair: [usize; 2], under: [f64; 3], down: [f64; 3], high: f64) -> bool {
    // (from just inside the foot: what it stands on lies in its very face)
    let from = vsub(under, vscale(down, TOUCH));
    let reach = DEFAULT_REACH_MM + TOUCH;
    let first = |body: &Body| body.face_hits_by_ray(from, down).ok().and_then(|hits| hits.first().map(|hit| hit.distance));
    let floor = first(parts[pair[1]].1).unwrap_or(f64::INFINITY);
    let before = |body: &Body| !box_beyond(body, from, reach) && first(body).is_some_and(|off| off <= reach && off + TOUCH < floor);
    (floor <= reach && floor < high) || parts.iter().enumerate().any(|(i, (_, body))| !pair.contains(&i) && before(body))
}

/// Whether the wall of the joint `named` stands on feet of unequal height ([`one_wall`]).
fn uneven(named: &Named, parts: &[(&str, &Body)]) -> bool {
    let [(part, ..), (floor, ..)] = standing(named, parts).map(|k| named.1[k]);
    if part == floor {
        return false;
    }
    let off = off_floor(named, parts);
    let differ = |heights: Vec<f64>| heights.iter().any(|h| (h - heights[0]).abs() > TOUCH);
    // (most walls have one foot: told by their own edges, before contacts are looked for)
    differ(own_feet(named, parts)) && feet_off(named, parts).iter().any(|line| differ(line.iter().filter_map(|foot| height(foot, &off)).collect()))
}

/// [`feet`], of a leaning wall with those further off than a fillet bridges, in line with one that is not: a click there
/// means that foot, though no bead reaches it (W584). So are those of a wall on feet of unequal height (W617).
fn feet_off(named: &Named, parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    let found = far_off(named, parts);
    let leans = found.iter().any(|j| (j.gap[1] - j.gap[0]).abs() > TOUCH);
    if !leans && found.iter().all(|j| least(j) <= DEFAULT_REACH_MM) {
        return feet(named, parts);
    }
    let off = off_floor(named, parts);
    let mut lines = one_wall(named, in_feet(named, &openings::runs(&on_feet(found)), parts), parts);
    lines.retain(|line| line.iter().flatten().flatten().any(|&p| off(p) <= DEFAULT_REACH_MM));
    // (none of them further off: the top of an opening is no foot)
    let far = |foot: &Foot| height(foot, &off).is_some_and(|high| high > DEFAULT_REACH_MM);
    if leans || lines.iter().flatten().any(far) { lines } else { feet(named, parts) }
}

/// The straight `pieces` of the joint `named` by their line and foot ([`feet`]).
fn in_feet(named: &Named, pieces: &[JointRead], parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    let [stand, seat] = standing(named, parts).map(|k| named.1[k]);
    let one_part = stand.0 == seat.0;
    let wall = parts[stand.0].1;
    let stands_on = |[p, q]: Path| {
        let middle = openings::between([p, q], 0.5);
        // (one part's own floor is there in any opening: its wall, or metal over both)
        if one_part
            && (wall.point_lies_on_face(stand.1, middle.into(), TOUCH).ok().flatten().is_some()
                || matches!(wall.classify_point(middle.into()), Ok(PointClass::Inside)))
        {
            return true;
        }
        // (as far off the joint's line as the wall is beside the opening, across a gap)
        let reach = [p, q].map(|end| distance_within(wall, end, DEFAULT_REACH_MM)).into_iter().fold(0.0, f64::max) + TOUCH;
        parts.iter().enumerate().any(|(i, (_, body))| i != seat.0 && distance_within(body, middle, reach) <= reach)
    };
    let by_foot = |line: Vec<Path>| {
        let mut feet: Vec<Foot> = Vec::new();
        for path in line {
            match feet.last_mut() {
                Some(foot) if foot.last().is_some_and(|last| stands_on([last[1], path[0]])) => foot.push(path),
                _ => feet.push(vec![path]),
            }
        }
        feet
    };
    openings::lines(pieces).into_iter().map(by_foot).collect()
}

/// The foot of `lines` nearest `q`: its line and its place on it. Of two as near, the one that stands less far off the
/// floor (`off`, [`off_floor`]), and of two level ones the first: the last digit chose (W560).
fn nearest(lines: &[Vec<Foot>], q: [f64; 3], off: &dyn Fn([f64; 3]) -> f64) -> Option<(usize, usize)> {
    let least = |values: Vec<f64>| values.into_iter().fold(f64::INFINITY, f64::min);
    let mut feet: Vec<((usize, usize), f64, f64)> = Vec::new();
    for (l, line) in lines.iter().enumerate() {
        for (k, foot) in line.iter().enumerate() {
            let far = least(foot.iter().map(|&path| to_segment(q, path)).collect());
            feet.push(((l, k), far, least(foot.iter().flatten().map(|&p| off(p)).collect())));
        }
    }
    let far = least(feet.iter().map(|foot| foot.1).collect());
    feet.retain(|foot| foot.1 <= far + TOUCH);
    let low = least(feet.iter().map(|foot| foot.2).collect());
    feet.iter().find(|foot| foot.2 <= low + TOUCH).map(|foot| foot.0)
}

/// How near the bead `piece` comes to the middle parts of `paths`, looked for within `reach`; 0 where one runs
/// in it.
fn off(piece: &Body, paths: &[Path], reach: f64) -> f64 {
    let places = paths.iter().flat_map(|&path| (2..=6).map(move |k| openings::between(path, f64::from(k) / 8.0)));
    places.map(|q| if piece.contains(q.into()) { 0.0 } else { distance_within(piece, q, reach) }).fold(f64::INFINITY, f64::min)
}
