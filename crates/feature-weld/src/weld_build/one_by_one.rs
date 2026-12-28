//! Several joints picked in one fillet that do not build together: one was left out as naming no corner
//! (B5-6, B18-1), the whole weld was made smaller (B33-8) or refused (B33-4), though each joint builds on
//! its own. Here each is built as if it were picked alone, and the beads are put together; the caller cuts
//! them at the parts and joins those that cross.

use super::{
    BuiltWeld, MOST_JOINTS_ALONE, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, as_face_picks, boxes_beyond, build_any, corners, cross,
    distance_within, dot, fillet_joints, gapped, in_plain_words, joint_faces, joint_picks, other_kinds, picked, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletPick, FilletRefusal};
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
    let Some((joints, unread)) = each(s, parts) else { return whole };
    let nameless = joints.iter().filter(|joint| joint.is_none()).count();
    if let Ok((built, _)) = &whole
        // (only picks that name nothing left out, or a joint too narrow for the size: told as such)
        && ((!reduced(built) && skipped(built) <= unread + nameless)
            || built.notices.iter().any(|n| matches!(n, WeldNotice::JointsTooNarrow { .. })))
    {
        return whole;
    }
    let _span = solidcraft_profile::span("weld", "fillet_one_by_one");
    let sized = match &whole {
        Ok((built, _)) => reduced(built),
        Err(why) => matches!(why, WeldBuildRefusal::TooLarge { .. } | WeldBuildRefusal::LegTooLarge { .. }),
    };
    let mut made: Vec<(BuiltWeld, Option<WeldPick>)> = Vec::new();
    let (mut left_out, mut why) = (unread + nameless, Vec::new());
    for (k, joint) in joints.iter().enumerate() {
        let Some(joint) = joint else { continue };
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
    built.notices.retain(|n| !matches!(n, WeldNotice::PicksSkipped { .. }));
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
/// floor and the wall. The corner runs on past it on both sides, and its own two run past neither. The picks
/// then mean the gusset's two joints, not the floor's with the wall (AlexanderMech, 22 Dec 2026). Not the third
/// plate at the end of a box corner, nor two ribs crossing on a floor: there all three joints are meant.
pub(super) fn past_a_gusset(faces: &[(&Picked, [f64; 3])], pair: [usize; 2], meets: impl Fn(usize, usize) -> bool, parts: &[(&str, &Body)]) -> bool {
    let [Some(&(a, _)), Some(&(b, _))] = pair.map(|i| faces.get(i)) else { return false };
    // (parts whose boxes stand apart touch nowhere: a frame's many faces are not read for each two of them)
    let beside = |p: &Picked, q: &Picked| parts.get(p.part).zip(parts.get(q.part)).is_some_and(|(p, q)| !boxes_beyond(p.1, q.1, TOUCH));
    a.part != b.part
        && beside(a, b)
        && faces.iter().enumerate().any(|(k, &(p, _))| {
            p.part != a.part
                && p.part != b.part
                && beside(p, a)
                && beside(p, b)
                && runs_past([a, b], p, parts)
                && meets(pair[0], k)
                && meets(pair[1], k)
                && !runs_past([a, p], b, parts)
                && !runs_past([b, p], a, parts)
        })
}

/// Whether the corner of the flat faces `pair` runs on past the part of `other` at both of its ends.
fn runs_past([a, b]: [&Picked; 2], other: &Picked, parts: &[(&str, &Body)]) -> bool {
    let normal = |p: &Picked| parts.get(p.part)?.1.face_plane_normal(p.index).ok().flatten().map(|n| n.value);
    let Some(way) = normal(a).zip(normal(b)).and_then(|(n, m)| vunit(cross(n, m))) else { return false };
    // how far the face `of` of a part, or all of it, reaches along the corner
    let reach = |part: usize, of: Option<usize>| -> Option<[f64; 2]> {
        let mut ends: Option<[f64; 2]> = None;
        for (faces, points) in parts.get(part)?.1.edge_faces_and_points().iter() {
            if of.is_none_or(|f| faces.contains(&(f as u32))) {
                for v in points {
                    let t = dot(arr(*v), way);
                    ends = Some(ends.map_or([t, t], |[lo, hi]| [lo.min(t), hi.max(t)]));
                }
            }
        }
        ends
    };
    let (Some(one), Some(two), Some(past)) = (reach(a.part, Some(a.index)), reach(b.part, Some(b.index)), reach(other.part, None)) else {
        return false;
    };
    past[0] > one[0].max(two[0]) + TOUCH && past[1] < one[1].min(two[1]) - TOUCH
}
