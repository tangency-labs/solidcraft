//! What a fillet's picks mean beyond the faces and edges clicked (W437, AlexanderMech, 22 Dec 2026):
//! - two walls of a folded part with a bend between them: the bend's foot is welded too, one run
//!   ([`with_bends`]);
//! - one piece of a joint that a notch cuts in two: that piece only, the others told ([`past_notch`]); with a
//!   From/To or intermittent lengths the whole joint, the row stopping at the notch and going on past it
//!   ([`row_past_notch`]).

use std::collections::BTreeMap;

use solidcraft_kernel::Body;

use super::heels::face_picks;
use super::{
    BuiltWeld, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, dot, far_joints, fillet_joints, find_joints, joint_faces, lengths, openings,
    picked, run_length, to_segment, vscale, vsub, vunit, with_far_corner,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::FilletPick;
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind};

/// Whether the straight joint `k` runs on the line of `j`, open to the same side.
pub(super) fn in_line(j: &FoundJoint, k: &FoundJoint) -> bool {
    let Some(along) = vunit(vsub(j.path[1], j.path[0])) else { return false };
    let off = |q: [f64; 3]| {
        let w = vsub(q, j.path[0]);
        run_length([w, vscale(along, dot(w, along))])
    };
    dot(vsub(j.air, k.air), vsub(j.air, k.air)).sqrt() <= TOUCH && k.path.iter().all(|&q| off(q) <= TOUCH)
}

/// The words of [`not_picked`] before the lengths.
const GOES_ON: &str = "The joint goes on in line past a notch: only the piece picked is welded. Not welded:";

/// [`not_picked`] of pieces so long.
pub(super) fn not_picked_long(bare: &[f64]) -> Option<WeldNotice> {
    let lengths: Vec<String> = bare.iter().map(|length| format!("{length:.2} mm")).collect();
    (!bare.is_empty()).then(|| WeldNotice::Curved(format!("{GOES_ON} {}. Pick it too to weld it.", lengths.join(", "))))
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

/// The joints a fillet's lengths run along where a notch cuts one of them ([`run_on`]).
struct RunOn {
    /// The pieces past a notch that nobody picked.
    more: Vec<Past>,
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
    Some(RunOn { more, told: lengths::paths_told(&whole, &edges), open })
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
