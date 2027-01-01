//! Several joints picked in one fillet that do not build together: one was left out as naming no corner
//! (B5-6, B18-1), the whole weld was made smaller (B33-8) or refused (B33-4), though each joint builds on
//! its own. Here each is built as if it were picked alone, and the beads are put together; the caller cuts
//! them at the parts and joins those that cross.

use super::{
    BuiltWeld, MOST_JOINTS_ALONE, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, WeldTask, arr, as_face_picks, beads_added, boxes_beyond,
    build_any, corners, cross, distance_within, faces_meet, fillet_joints, gapped, in_plain_words, joint_faces, joint_picks, lengths, lying,
    openings, other_kinds, picked, planes_fillet, vunit, walls,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletPick, FilletRefusal};
use crate::weld_joints::DEFAULT_REACH_MM;
use solidcraft_kernel::Body;

/// The fillet `s` as built in one go, `whole`, with the joints it left out added, each built on its own at
/// the size asked; the joints all built so where `whole` is refused, or was made smaller though one of them
/// takes the size. Any other weld as it is.
///
/// A size that fits no bead wrapped round a corner stays the whole weld's: runs meeting there are never
/// laid apart at the size asked (F7).
pub(super) fn mended(
    whole: Result<(BuiltWeld, Option<WeldPick>)>,
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    curved: bool,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let done = |built: &BuiltWeld| !reduced(built) && skipped(built) == 0;
    if s.weld_type != "fillet" || s.all_around || s.stretch.is_some() || whole.as_ref().is_ok_and(|(built, _)| done(built)) {
        return whole;
    }
    // (one bead over the notched corners its runs turn at stays one, at the size that fits: F7)
    if whole.as_ref().is_ok_and(|(built, _)| built.bodies.len() == 1) && walls::turns_corners(s, parts) {
        return whole;
    }
    // (lengths that all lie over an opening of the joint: on a piece of it alone they would lie elsewhere)
    if matches!(&whole, Err(WeldBuildRefusal::Fillet(why)) if openings::over_opening(why)) {
        return whole;
    }
    let Some((joints, unread)) = each(s, parts) else { return whole };
    let nameless = joints.iter().filter(|joint| joint.is_none()).count();
    if let Ok((built, _)) = &whole
        // (only picks that name nothing left out, or a joint too narrow for the size: told as such)
        && ((!reduced(built) && skipped(built) <= unread + nameless)
            || built.notices.iter().any(|n| matches!(n, WeldNotice::JointsTooNarrow { fits, .. } if fits.is_none_or(|fits| fits > 0.0))))
    {
        return whole;
    }
    let _span = solidcraft_profile::span("weld", "fillet_one_by_one");
    let sized = match &whole {
        Ok((built, _)) => reduced(built),
        Err(why) => matches!(why, WeldBuildRefusal::TooLarge { .. } | WeldBuildRefusal::LegTooLarge { .. }),
    };
    let mut made: Vec<(BuiltWeld, Option<WeldPick>)> = Vec::new();
    let (mut left_out, mut bare, mut why) = (unread + nameless, 0, Vec::new());
    for (k, joint) in joints.iter().enumerate() {
        let Some(joint) = joint else { continue };
        if lying::bare(joint, parts) {
            bare += 1;
            continue;
        }
        match build_any(joint, parts, None, curved) {
            Ok((mut built, start)) => {
                built.bodies = built.bodies.into_iter().flat_map(lumps).collect();
                if sized && made.iter().any(|(other, _)| meet(&other.bodies, &built.bodies)) {
                    return whole;
                }
                built.notices.iter_mut().for_each(|n| number(n, k));
                made.push((built, start));
            }
            Err(WeldBuildRefusal::Fillet(FilletRefusal::NoCorner { .. } | FilletRefusal::NoFace { .. } | FilletRefusal::FacesApart { .. })) => {
                left_out += 1;
            }
            Err(e) => why.push(WeldNotice::Curved(format!("a joint picked is not welded: {}", in_plain_words(&e)))),
        }
    }
    let gained = match &whole {
        Ok((built, _)) => made.iter().any(|(one, _)| (!sized || !reduced(one)) && !laid(&one.bodies, &built.bodies)),
        Err(_) => !made.is_empty(),
    };
    if !gained {
        return whole;
    }
    let adding = whole.is_ok() && !sized;
    let (mut built, mut start) = match whole {
        Ok(whole) if adding => whole,
        _ => (BuiltWeld { bodies: Vec::new(), notices: Vec::new() }, None),
    };
    built.notices.retain(|n| !matches!(n, WeldNotice::PicksSkipped { .. } | WeldNotice::JointsTooNarrow { .. }));
    if bare > 0 {
        built.notices.push(WeldNotice::JointsTooNarrow { count: bare, fits: Some(0.0) });
    }
    let mut open = false;
    for (mut one, own_start) in made {
        if adding && laid(&one.bodies, &built.bodies) {
            continue;
        }
        start = start.or(own_start);
        open |= meet(&built.bodies, &one.bodies);
        if !built.bodies.is_empty() {
            gapped::one_path(&mut built, &mut one);
        }
        built.bodies.extend(one.bodies);
        built.notices.extend(one.notices);
    }
    if open {
        built.notices.push(WeldNotice::Curved(
            "The joints are built one by one here: where two runs meet end to end or round an outside corner, they are not joined.".to_owned(),
        ));
    }
    built.notices.extend(why);
    if left_out > 0 {
        built.notices.push(WeldNotice::PicksSkipped { count: left_out });
    }
    Ok((built, start))
}

thread_local! {
    static IN_PIECES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While open, the welds [`beside_rounds`] made of one are laid with their From/To and lengths, on this thread. None of them is
/// taken apart again: the others may have every pick of the whole weld (a rod in the corner of two walls, all on one plate).
struct InPieces;

impl InPieces {
    fn start() -> Self {
        IN_PIECES.set(true);
        InPieces
    }
}

impl Drop for InPieces {
    fn drop(&mut self) {
        IN_PIECES.set(false);
    }
}

/// Whether a weld is laid that [`beside_rounds`] took out of another: what is left out is told of that one.
pub(super) fn in_pieces() -> bool {
    IN_PIECES.get()
}

/// The fillet `s` on joints along round parts picked with others whose builder drops them ([`lying::split`]): the others as one
/// weld, each round part's joints as another, each with the From/To and lengths of `s` along its own joints. `None` for every
/// other weld. What does not build is told with its reason, and refused where nothing does.
pub(super) fn beside_rounds(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: Option<&WeldTask>,
    curved: bool,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    if in_pieces() {
        return None;
    }
    let (rest, rounds) = lying::split(s, parts)?;
    let count = picked(&rest, "line", parts).map_or(1, |line| fillet_joints(&line, parts).0.len());
    let in_lengths = s.extent.is_some() || s.spans.is_some();
    // (nor is it kept by the open panel as the whole weld's, whose picks it may have)
    let task = task.filter(|_| !in_lengths);
    let _pieces = in_lengths.then(InPieces::start);
    let lay = |one: &WeldSettings, task: Option<&WeldTask>| {
        if in_lengths { lengths::build(one, parts, task, curved) } else { mended(build_any(one, parts, task, curved), one, parts, curved) }
    };
    let (mut built, mut start, refused) = match lay(&rest, task) {
        Ok((built, start)) => (built, start, None),
        Err(why) => (BuiltWeld { bodies: Vec::new(), notices: Vec::new() }, None, Some(why)),
    };
    let (mut paths, mut closed) = paths_told(&built);
    let mut bare = 0;
    for (k, one) in rounds.iter().enumerate() {
        if lying::bare(one, parts) {
            bare += 1;
            continue;
        }
        match lay(one, None) {
            Ok((mut more, own_start)) => {
                more.notices.iter_mut().for_each(|n| number(n, count + k));
                // (the start saved is the others': a round part's own is found afresh from its joint's end)
                if !in_lengths {
                    start = start.or(own_start);
                }
                let own = paths_told(&more).0;
                closed &= own.iter().all(|length| paths.iter().any(|longest| longest >= length));
                paths.extend(own);
                if !built.bodies.is_empty() {
                    gapped::one_path(&mut built, &mut more);
                }
                beads_added(&mut built, Ok(more), true);
            }
            Err(why) => built.notices.push(WeldNotice::Curved(format!("a joint along a round part is not welded: {}", in_plain_words(&why)))),
        }
    }
    if let Some(why) = refused {
        if built.bodies.is_empty() {
            return Some(Err(why));
        }
        built.notices.push(WeldNotice::Curved(format!("a joint picked is not welded: {}", in_plain_words(&why))));
    }
    if bare > 0 {
        built.notices.push(WeldNotice::JointsTooNarrow { count: bare, fits: Some(0.0) });
    }
    // (lengths are counted anew on each path, which the Weld panel goes by)
    if in_lengths && paths.len() > 1 {
        built.notices.retain(|n| !matches!(n, WeldNotice::JointPaths { .. }));
        if let Some(at) = built.notices.iter().position(|n| matches!(n, WeldNotice::PathLength { .. })) {
            built.notices.insert(at + 1, WeldNotice::JointPaths { lengths: paths, closed });
        }
    }
    Some(Ok((built, start)))
}

/// The fillet `s` on `runs` straight joints apart, which its From and To limits cut each at a number of its own: each laid as if it
/// were picked alone by `lay`, which measures the limits on it, and the start of the first. The panel's arrows, the From/To saved
/// and the symbol are the first one's: told where another is not as long. `None` for another weld, where two of its
/// joints make one run, and where one of the runs is not laid between them.
// shortcut: fillets only; a groove or edge weld on several joints is one weld a joint when it is made (w495)
pub(super) fn between_limits(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    runs: usize,
    lay: &dyn Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Option<(BuiltWeld, Option<WeldPick>)> {
    if s.weld_type != "fillet" || s.all_around || s.stretch.is_some() {
        return None;
    }
    let (joints, unread) = each(s, parts)?;
    if unread > 0 || joints.len() != runs {
        return None;
    }
    let mut made = Vec::new();
    for (k, joint) in joints.into_iter().enumerate() {
        let mut one = joint?;
        // (the start saved is on the first one's end)
        if k > 0 {
            one.picks.remove("start");
        }
        let (mut built, start) = lay(&one).ok()?;
        let measured = super::measured(&built.notices)?;
        built.notices.iter_mut().for_each(|n| number(n, k));
        made.push((built, start, measured[1]));
    }
    let long: Vec<f64> = made.iter().map(|(.., long)| *long).collect();
    let mut made = made.into_iter();
    let (mut built, start, first) = made.next()?;
    let mut paths = paths_told(&built).0;
    for (mut more, ..) in made {
        paths.extend(paths_told(&more).0);
        gapped::one_path(&mut built, &mut more);
        more.notices.retain(|n| !matches!(n, WeldNotice::Limited { .. } | WeldNotice::JointPaths { .. }));
        built.bodies.extend(more.bodies);
        built.notices.extend(more.notices);
    }
    if let Some(at) = built.notices.iter().position(|n| matches!(n, WeldNotice::PathLength { .. })) {
        built.notices.insert(at + 1, WeldNotice::JointPaths { lengths: paths, closed: false });
    }
    if long.iter().any(|other| (other - first).abs() > TOUCH) {
        let long: Vec<String> = long.iter().map(|long| format!("{long:.1}")).collect();
        built.notices.push(WeldNotice::Curved(format!(
            "Between the From and To picks the runs of this weld are {} mm long. The symbol gives the first one's length: make a weld of each run \
             for a symbol of its own.",
            long.join(", ")
        )));
    }
    Some((built, start))
}

/// The length of each path that `built` tells its From/To and lengths run along, and whether the longest is told as closed.
pub(super) fn paths_told(built: &BuiltWeld) -> (Vec<f64>, bool) {
    let several =
        built.notices.iter().find_map(|n| if let WeldNotice::JointPaths { lengths, closed } = n { Some((lengths.clone(), *closed)) } else { None });
    several.unwrap_or_else(|| {
        let one = built.notices.iter().find_map(|n| if let WeldNotice::PathLength { length } = n { Some(*length) } else { None });
        let ring = |points: &[(f64, [f64; 3])]| matches!(points, [(_, first), .., (_, last)] if (0..3).all(|k| (first[k] - last[k]).abs() <= TOUCH));
        let closed = |n: &WeldNotice| match n {
            WeldNotice::PathCloses => true,
            WeldNotice::PathCourse { points } => ring(points),
            _ => false,
        };
        (one.into_iter().collect(), built.notices.iter().any(closed))
    })
}

/// The fillet `s` on flat faces picked two and two, each two of a pair of parts that touch, their corner lying off
/// one of the parts (a hopper's plate standing out past its spout's side, B33-4): every two the weld they are
/// alone ([`planes_fillet`]). One by one the spout's side named its joint with the narrow underside of the plate
/// that nobody picked, and the bead was as small as that. `None` where two of the faces meet, or one of them
/// makes no such corner.
pub(super) fn by_planes(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Option<BuiltWeld> {
    if s.weld_type != "fillet" || s.all_around || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let group = s.picks.get("line").filter(|group| group.len() == line.len())?;
    let faces: Vec<(&Picked, [f64; 3])> = line.iter().map(|p| if p.edge { None } else { Some((p, p.at?)) }).collect::<Option<_>>()?;
    let count = faces.len();
    if !(4..=2 * MOST_JOINTS_ALONE).contains(&count) {
        return None;
    }
    let pairs: Vec<[usize; 2]> = (0..count).flat_map(|i| (i + 1..count).map(move |j| [i, j])).collect();
    if pairs.iter().any(|&[i, j]| faces_meet(faces[i], faces[j], parts).is_some()) {
        return None;
    }
    let mut used = vec![false; count];
    let mut welds: Vec<BuiltWeld> = Vec::new();
    let mut joints: Vec<[(usize, usize); 2]> = Vec::new();
    for [i, j] in pairs {
        if faces[i].0.part == faces[j].0.part {
            continue;
        }
        // (a face clicked twice, a base beside each of its two flanks, names a joint once)
        let mut joint = [i, j].map(|k| (faces[k].0.part, faces[k].0.index));
        joint.sort_unstable();
        if joints.contains(&joint) {
            (used[i], used[j]) = (true, true);
            continue;
        }
        let mut one = s.clone();
        one.picks.insert("line".to_owned(), vec![group[i].clone(), group[j].clone()]);
        if planes_fillet(&one, parts).is_none() {
            continue;
        }
        let (mut built, _) = build_any(&one, parts, None, curved).ok()?;
        built.notices.iter_mut().for_each(|n| number(n, welds.len()));
        welds.push(built);
        joints.push(joint);
        (used[i], used[j]) = (true, true);
    }
    if used.contains(&false) {
        return None;
    }
    let mut welds = welds.into_iter();
    let mut built = welds.next()?;
    for mut more in welds {
        gapped::one_path(&mut built, &mut more);
        built.bodies.extend(more.bodies);
        built.notices.extend(more.notices);
    }
    Some(built)
}

/// Whether a weld was made smaller than asked.
fn reduced(built: &BuiltWeld) -> bool {
    built.notices.iter().any(|n| matches!(n, WeldNotice::SizeReduced { .. }))
}

/// How many picks a weld was built without.
fn skipped(built: &BuiltWeld) -> usize {
    built.notices.iter().map(|n| if let WeldNotice::PicksSkipped { count } = n { *count } else { 0 }).sum()
}

/// The fillet `s` as a weld of each of its joints, picked as the user would pick it alone (its own edge,
/// else its two faces), `None` for a pick that names nothing; and how many picks name no joint. `None`
/// where it has one joint, or more than [`MOST_JOINTS_ALONE`].
fn each(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<Option<WeldSettings>>, usize)> {
    let line = picked(s, "line", parts).ok()?;
    let group = s.picks.get("line").filter(|group| group.len() == line.len())?;
    let (joints, unread) = fillet_joints(&line, parts);
    if !(2..=MOST_JOINTS_ALONE).contains(&joints.len()) {
        return None;
    }
    let own_edge = |joint: &FilletPick| {
        let names = |p: &Picked| p.edge && fillet_joints(std::slice::from_ref(p), parts).0 == [*joint];
        line.iter().position(names).and_then(|k| group.get(k)).map(|pick| vec![pick.clone()])
    };
    let alone = |joint: &FilletPick| -> Option<WeldSettings> {
        joint_faces(joint, parts)?;
        let picks = own_edge(joint).or_else(|| as_face_picks(&joint_picks(joint, parts)?, parts))?;
        let mut one = s.clone();
        one.picks.retain(|kind, _| kind == "start");
        one.picks.insert("line".to_owned(), picks);
        Some(one)
    };
    Some((joints.iter().map(alone).collect(), unread + other_kinds(s)))
}

/// The pieces of `body`, each a body: a joint's stretches either side of a part crossing it.
fn lumps(body: Body) -> Vec<Body> {
    match body.lumps() {
        Ok(lumps) if lumps.len() > 1 => lumps,
        _ => vec![body],
    }
}

/// Whether a bead of `a` and one of `b` meet at an outside corner or end to end ([`corners::meeting`]).
fn meet(a: &[Body], b: &[Body]) -> bool {
    a.iter().any(|x| b.iter().any(|y| !boxes_beyond(x, y, TOUCH) && !corners::meeting(&[x, y]).corners.is_empty()))
}

/// Whether the beads `one` lie in `built` already: every end of their edges on or in one of its bodies.
fn laid(one: &[Body], built: &[Body]) -> bool {
    one.iter().all(|bead| {
        bead.edge_faces_and_points()
            .iter()
            .flat_map(|(_, points)| points.first().into_iter().chain(points.last()))
            .all(|v| built.iter().any(|b| distance_within(b, arr(*v), TOUCH) <= TOUCH || b.contains(*v)))
    })
}

/// Names joint `at`, counted from 0, in a notice of a joint built alone, which calls it joint 1.
fn number(notice: &mut WeldNotice, at: usize) {
    match notice {
        WeldNotice::HoleUnderToe { joint, .. } => *joint = at + 1,
        WeldNotice::Fillet(notice) => corners::number(notice, &[at]),
        _ => {}
    }
}

/// Whether the corner of the flat faces `pair` of two parts, both among the picked `faces`, is only where a
/// third part picked stands, on the two of them: a gusset between floor and wall, picked by its side, the
/// floor and the wall. The corner runs on past it on both sides, and its own two run past neither; or it stands
/// level with the corner's end, and the floor and the wall both go on past it ([`outgrow`]). The picks
/// then mean the gusset's two joints, not the floor's with the wall (AlexanderMech, 22 Dec 2026). Not the third
/// plate at the end of a box corner, as wide as the floor or as high as the wall or standing against a fourth part picked, nor two ribs crossing on a floor: there all three joints are meant.
pub(super) fn past_a_gusset(faces: &[(&Picked, [f64; 3])], pair: [usize; 2], meets: impl Fn(usize, usize) -> bool, parts: &[(&str, &Body)]) -> bool {
    let [Some(&(a, _)), Some(&(b, _))] = pair.map(|i| faces.get(i)) else { return false };
    beside(a, b, parts) && (0..faces.len()).any(|k| behind(faces, pair, k, &meets, parts).is_some())
}

/// Whether the corner of the faces `pair` is left out for the part of face `k`, a gusset in it ([`past_a_gusset`]), and
/// whether the user is told so: not of a plain gusset in the middle, which is what he picked.
fn behind(faces: &[(&Picked, [f64; 3])], pair: [usize; 2], k: usize, meets: &impl Fn(usize, usize) -> bool, parts: &[(&str, &Body)]) -> Option<bool> {
    let [&(a, _), &(b, _), &(p, _)] = [faces.get(pair[0])?, faces.get(pair[1])?, faces.get(k)?];
    let level = gusset([a, b], p, parts)?;
    if !(meets(pair[0], k) && meets(pair[1], k)) {
        return None;
    }
    // (from its wall up to a fourth part picked: level with the end the end wall of a box, lower than its sides; in the
    // middle a box's divider, or a stiffener between two flanges)
    let walled = faces.iter().enumerate().any(|(m, &(q, _))| {
        ![a.part, b.part].contains(&q.part) && ends_at(p, q, parts) && [a, b].iter().all(|of| before(q, of, parts)) && meets(k, m)
    });
    if level && walled { None } else { Some(level || walled) }
}

/// Whether the part of `p` ends at the part of the flat face `q`, on its face or lapping over its end: a rib on `p` has
/// `p` going on behind it.
fn ends_at(p: &Picked, q: &Picked, parts: &[(&str, &Body)]) -> bool {
    let reach = |of: &Picked| outward(q, parts).and_then(|way| reach(of, None, way, parts));
    p.part != q.part && reach(p).zip(reach(q)).is_some_and(|(p, q)| p[0] >= q[0] - TOUCH)
}

/// Whether any of the flat face `q` lies before the flat face `of`: not the base under a pad picked as the floor.
fn before(q: &Picked, of: &Picked, parts: &[(&str, &Body)]) -> bool {
    let reach = |p: &Picked| outward(of, parts).and_then(|way| reach(p, Some(p.index), way, parts));
    reach(q).zip(reach(of)).is_some_and(|(q, of)| q[1] > of[1] + TOUCH)
}

/// Whether two faces are of two parts near enough for a corner: ones whose boxes stand further apart than a gap a
/// fillet bridges make none (a frame's many faces are not read for each two of them).
fn beside(p: &Picked, q: &Picked, parts: &[(&str, &Body)]) -> bool {
    p.part != q.part && parts.get(p.part).zip(parts.get(q.part)).is_some_and(|(p, q)| !boxes_beyond(p.1, q.1, DEFAULT_REACH_MM))
}

/// Whether the part of `p` stands as a gusset in the corner of the faces `a` and `b` ([`past_a_gusset`]): `Some(true)`
/// where it is level with the corner's end.
fn gusset([a, b]: [&Picked; 2], p: &Picked, parts: &[(&str, &Body)]) -> Option<bool> {
    if !beside(p, a, parts) || !beside(p, b, parts) {
        return None;
    }
    let on = runs_on([a, b], p, parts);
    let level = on != [true; 2];
    if !on.contains(&true) || (level && !outgrow([a, b], p, parts)) || runs_past([a, p], b, parts) || runs_past([b, p], a, parts) {
        return None;
    }
    Some(level)
}

/// What the user is told of the weld `s` where a part picked with two others is read as a gusset and the joint of those
/// two is left out, though he may have meant it ([`behind`]): the third plate of a box corner, set in from the ends of
/// both, looks the same, and so does a box's divider. `None` for every other weld.
pub(super) fn level_told(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldNotice> {
    if !matches!(s.weld_type.as_str(), "fillet" | "tack") || s.path.is_some() || s.contact.is_some() || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let mut faces: Vec<(&Picked, [f64; 3])> = Vec::new();
    for p in line.iter().filter(|p| !p.edge) {
        if let Some(at) = p.at.filter(|_| !faces.iter().any(|(q, _)| (q.part, q.index) == (p.part, p.index))) {
            faces.push((p, at));
        }
    }
    let meets = |i: usize, j: usize| {
        let (one, other) = (faces[i], faces[j]);
        faces_meet(one, other, parts).is_some() || !super::faces_across(one.0, one.1, &[other], parts).is_empty()
    };
    let mut level = Vec::new();
    for (i, &a) in faces.iter().enumerate() {
        for (j, &b) in faces.iter().enumerate().skip(i + 1).filter(|(_, b)| beside(a.0, b.0, parts)) {
            let third = (0..faces.len()).find(|&k| behind(&faces, [i, j], k, &meets, parts) == Some(true));
            level.extend(third.map(|k| (a, b, faces[k].0)));
        }
    }
    if level.is_empty() {
        return None;
    }
    // (told only where the joint is left out: not where an edge picked names it as well)
    let across = gapped::found(s, parts).map(|(_, across)| across);
    let mut laid: Vec<[Picked; 2]> = fillet_joints(&line, parts).0.iter().filter_map(|joint| joint_picks(joint, parts)).collect();
    laid.extend(across.iter().flatten().map(|(pair, _)| *pair));
    let on = |pair: &[Picked; 2], q: &Picked| pair.iter().any(|p| (p.part, p.index) == (q.part, q.index));
    level.retain(|&(a, b, _)| {
        !laid.iter().any(|pair| on(pair, a.0) && on(pair, b.0))
            && (faces_meet(a, b, parts).is_some()
                || super::pieces::lap(a.0, b.0, parts).is_some()
                || (across.is_some() && gapped::across(s, &[*a.0, *b.0], parts).is_some()))
    });
    let name = |p: &Picked| parts.get(p.part).map_or("", |(name, _)| *name);
    let pairs: Vec<String> = level.iter().map(|(a, b, _)| format!("{} to {}", name(a.0), name(b.0))).collect();
    let mut thirds: Vec<&str> = level.iter().map(|(_, _, p)| name(p)).collect();
    thirds.sort_unstable();
    thirds.dedup();
    match &level[..] {
        [] => None,
        [(a, b, p)] => {
            let [a, b, p] = [a.0, b.0, *p].map(name);
            Some(WeldNotice::Curved(format!(
                "1 of the joints, {a} to {b}, was left out: {p} is read as a gusset between them. To weld it too, pick the faces of {a} and {b} alone."
            )))
        }
        _ => Some(WeldNotice::Curved(format!(
            "{} of the joints, {}, were left out: {} is read as a gusset between the two parts of each. To weld them too, pick the two faces of each alone.",
            level.len(),
            pairs.join(" and "),
            thirds.join(" or ")
        ))),
    }
}

/// Whether the corner of the flat faces `pair` runs on past the part of `other` at both of its ends.
fn runs_past(pair: [&Picked; 2], other: &Picked, parts: &[(&str, &Body)]) -> bool {
    runs_on(pair, other, parts) == [true; 2]
}

/// At which of its two ends the corner of the flat faces `pair` runs on past the part of `other`.
fn runs_on([a, b]: [&Picked; 2], other: &Picked, parts: &[(&str, &Body)]) -> [bool; 2] {
    let Some(way) = outward(a, parts).zip(outward(b, parts)).and_then(|(n, m)| vunit(cross(n, m))) else { return [false; 2] };
    let reach = |p: &Picked, of: Option<usize>| reach(p, of, way, parts);
    let (Some(one), Some(two), Some(past)) = (reach(a, Some(a.index)), reach(b, Some(b.index)), reach(other, None)) else {
        return [false; 2];
    };
    [past[0] > one[0].max(two[0]) + TOUCH, past[1] < one[1].min(two[1]) - TOUCH]
}

/// Whether each of the flat faces `pair` goes on past the part of `other`, away from the corner of the two.
fn outgrow([a, b]: [&Picked; 2], other: &Picked, parts: &[(&str, &Body)]) -> bool {
    [(a, b), (b, a)].into_iter().all(|(on, from)| {
        let ends = outward(from, parts).and_then(|way| Some((reach(on, Some(on.index), way, parts)?, reach(other, None, way, parts)?)));
        ends.is_some_and(|(on, other)| on[1] > other[1] + TOUCH)
    })
}

/// The outward normal of the flat face `p`.
fn outward(p: &Picked, parts: &[(&str, &Body)]) -> Option<[f64; 3]> {
    parts.get(p.part)?.1.face_plane_normal(p.index).ok().flatten().map(|n| n.value)
}

/// How far the face `of` of the part of `p`, or all of that part, reaches along the unit vector `way`.
fn reach(p: &Picked, of: Option<usize>, way: [f64; 3], parts: &[(&str, &Body)]) -> Option<[f64; 2]> {
    let mut ends: Option<[f64; 2]> = None;
    for (faces, points) in parts.get(p.part)?.1.edge_faces_and_points().iter() {
        if of.is_none_or(|f| faces.contains(&(f as u32))) {
            for v in points {
                let t = solidcraft_kernel::affine::distance_along([0.0; 3], way, arr(*v));
                ends = Some(ends.map_or([t, t], |[lo, hi]| [lo.min(t), hi.max(t)]));
            }
        }
    }
    ends
}
