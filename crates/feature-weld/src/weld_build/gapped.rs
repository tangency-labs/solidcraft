//! Joints across a gap picked together with joints that touch (B14-10: a web welded to its base, 1 mm
//! short of the end plate it is welded to as well). The kernel's bead takes only joints that touch, the
//! gap builder only joints across a gap: each joint across a gap is built on its own, and its bead added
//! to the others', cut back where they fill.

use super::{
    BuiltWeld, GAP_SLACK, Picked, TOUCH, WeldBuildRefusal, WeldNotice, as_face_picks, beads_added, beside, boxes_beyond, distance_within,
    fillet_joined, fillet_joints, find_joints, in_order_of, joint_faces, joint_picks, joint_reach, names_joint, nearest, one_by_one, picked,
    plate_thickness, vadd, vscale, vsub,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletPick, no_edge_between};
use crate::weld_joints::{FoundJoint, GapLimit, JointKind, max_gap};
use crate::weld_tolerance::Level;
use solidcraft_kernel::Body;

/// The joints of the fillet `s` that touch, and the ones across a gap it may bridge, each by its two
/// faces and as found. `None` unless it has both.
pub(super) fn found(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<FilletPick>, Vec<([Picked; 2], FoundJoint)>)> {
    if s.weld_type != "fillet" || s.all_around || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let (picks, _) = fillet_joints(&line, parts);
    // (a part a step lower along the foot edge picked, B14-5)
    let lower: Vec<[Picked; 2]> = line.iter().flat_map(|p| beside::over_gaps(parts, p)).collect();
    if picks.len() < 2 && line.len() < 3 && lower.is_empty() {
        return None;
    }
    let across = |pair: &[Picked; 2]| across(s, pair, parts);
    let key = |[a, b]: &[Picked; 2]| {
        let mut key = [(a.part, a.index), (b.part, b.index)];
        key.sort_unstable();
        key
    };
    let (mut touching, mut gapped, mut seen) = (Vec::new(), Vec::new(), Vec::new());
    for pick in &picks {
        let pair = joint_picks(pick, parts);
        seen.extend(pair.as_ref().map(key));
        match pair.and_then(|pair| Some((pair, across(&pair)?))) {
            Some(one) => gapped.push(one),
            None => touching.push(*pick),
        }
    }
    // (unequal legs: z1 on the same part as along the first joint, not on the face clicked first, B15-1)
    let in_order = |pair: [Picked; 2]| {
        let (Some(first), [Some(p), Some(q)]) = (picks.first(), pair.map(|face| face.at)) else { return pair };
        let mut pick = FilletPick::Faces([p, q]);
        in_order_of(first, &mut pick, parts);
        if pick == FilletPick::Faces([p, q]) { pair } else { [pair[1], pair[0]] }
    };
    // two faces picked that meet across a gap, each at another joint too: any two faces picked that make
    // a corner are a joint, as where they touch
    let faces: Vec<&Picked> = line.iter().filter(|p| !p.edge && p.at.is_some()).collect();
    // (nor the floor and the wall behind a gusset picked with them, as where those touch, W437)
    let named = seen.clone();
    let read: Vec<(&Picked, [f64; 3])> = faces.iter().filter_map(|&p| Some((p, p.at?))).collect();
    let meets = |i: usize, j: usize| {
        let pair = [*faces[i], *faces[j]];
        named.contains(&key(&pair)) || across(&pair).is_some()
    };
    for (i, &a) in faces.iter().enumerate() {
        for (j, &b) in faces.iter().enumerate().skip(i + 1) {
            let pair = in_order([*a, *b]);
            if !seen.contains(&key(&pair)) {
                seen.push(key(&pair));
                let joint = across(&pair).filter(|_| !one_by_one::past_a_gusset(&read, [i, j], meets, parts));
                gapped.extend(joint.map(|joint| (pair, joint)));
            }
        }
    }
    for pair in lower.into_iter().map(in_order) {
        if !seen.contains(&key(&pair)) {
            seen.push(key(&pair));
            gapped.extend(across(&pair).map(|joint| (pair, joint)));
        }
    }
    (!touching.is_empty() && !gapped.is_empty()).then_some((touching, gapped))
}

/// What the user is told of two of the faces picked that make a corner across a gap wider than the fillet `s` may
/// bridge, where each is at another joint as well: no pick is left over to say so (a second gusset 3 mm off the wall
/// the first one stands on, W614). Not of the floor and the wall behind a gusset, nor of a gap another part fills
/// (three sheets in steps).
pub(super) fn too_wide(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<WeldNotice> {
    if s.weld_type != "fillet" || s.all_around || s.stretch.is_some() || s.path.is_some() || s.contact.is_some() {
        return Vec::new();
    }
    let Ok(line) = picked(s, "line", parts) else { return Vec::new() };
    let faces: Vec<(&Picked, [f64; 3])> = line.iter().filter(|p| !p.edge).filter_map(|p| Some((p, p.at?))).collect();
    // (two faces alone are refused by that gap)
    if faces.len() < 3 {
        return Vec::new();
    }
    let key = |a: &Picked, b: &Picked| {
        let mut key = [(a.part, a.index), (b.part, b.index)];
        key.sort_unstable();
        key
    };
    // (those the builders were given: built, or told by them)
    let named: Vec<_> = fillet_joints(&line, parts).0.iter().filter_map(|pick| joint_picks(pick, parts)).map(|[a, b]| key(&a, &b)).collect();
    let mut seen = named.clone();
    let meets = |i: usize, j: usize| named.contains(&key(faces[i].0, faces[j].0)) || corner(s, &[*faces[i].0, *faces[j].0], parts).is_some();
    let name = |p: &Picked| parts.get(p.part).map_or("", |(name, _)| *name);
    let mut told = Vec::new();
    for (i, &(a, _)) in faces.iter().enumerate() {
        for (j, &(b, _)) in faces.iter().enumerate().skip(i + 1) {
            if seen.contains(&key(a, b)) {
                continue;
            }
            seen.push(key(a, b));
            let pair = [*a, *b];
            let (Some(joint), Some(limit)) = (corner(s, &pair, parts), widest(s, &pair, parts)) else { continue };
            let gap = joint.gap[0].min(joint.gap[1]);
            if gap <= limit.mm + GAP_SLACK || filled(&joint, [a.part, b.part], parts) || one_by_one::past_a_gusset(&faces, [i, j], meets, parts) {
                continue;
            }
            let why = WeldBuildRefusal::TooFarApart { gap, max: limit.mm, what: "a fillet weld", standard: limit.source };
            told.push(WeldNotice::Curved(format!("{} to {} is not welded: {why}", name(a), name(b))));
        }
    }
    told
}

/// Why the fillet `s` is refused whose every pick is a foot edge clicked over a part further under it than the weld bridges,
/// where the edge lies on another part beside that one: the other was welded in its place (W673). `None` for any other weld;
/// an edge over one part alone is refused by its builder.
pub(super) fn clicked_too_low(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldBuildRefusal> {
    if super::one_foot::on_whole_joint(s) {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let too_low = |p: &Picked| -> Option<(f64, GapLimit)> {
        // (the joint at the click is the first)
        let joints = if p.edge { fillet_joints(std::slice::from_ref(p), parts).0 } else { Vec::new() };
        let first = joints.first().filter(|_| joints.len() > 1)?;
        let pair = joint_picks(first, parts)?;
        let (joint, limit) = (corner(s, &pair, parts)?, widest(s, &pair, parts)?);
        Some((joint.gap[0].min(joint.gap[1]), limit)).filter(|(gap, limit)| *gap > limit.mm + GAP_SLACK)
    };
    let gaps: Vec<(f64, GapLimit)> = line.iter().map(too_low).collect::<Option<_>>()?;
    let (gap, limit) = gaps.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
    Some(crate::weld_fillet_apart::FilletRefusal::GapPastStandard { gap, limit: limit.mm, standard: limit.source }.into())
}

/// Whether another part lies in the gap of `joint`, between the parts `pair`, halfway along it.
fn filled(joint: &FoundJoint, pair: [usize; 2], parts: &[(&str, &Body)]) -> bool {
    let on = joint.faces[0];
    let Some(up) = pair.get(on.part).and_then(|&part| parts.get(part)).and_then(|(_, body)| body.face_plane_normal(on.face).ok().flatten()) else {
        return false;
    };
    // (the path is the edge over that face, `gap` off it)
    let middle = vscale(vadd(joint.path[0], joint.path[1]), 0.5);
    let at = vsub(middle, vscale(up.value, (joint.gap[0] + joint.gap[1]) / 4.0));
    let holds = |body: &Body| distance_within(body, at, TOUCH) <= TOUCH || body.contains(at.into());
    parts.iter().enumerate().any(|(k, (_, body))| !pair.contains(&k) && holds(body))
}

/// The joint across a gap between the two faces `pair`, where the fillet `s` may bridge it.
pub(super) fn across(s: &WeldSettings, pair: &[Picked; 2], parts: &[(&str, &Body)]) -> Option<FoundJoint> {
    let joint = corner(s, pair, parts)?;
    let gap = joint.gap.into_iter().fold(0.0, f64::max);
    // (one that grows past the limit along the joint is the gap builder's, whose bead stops there)
    let least = joint.gap.into_iter().fold(gap, f64::min);
    (gap > TOUCH && widest(s, pair, parts).is_none_or(|limit| least <= limit.mm + GAP_SLACK)).then_some(joint)
}

/// The widest gap the weld `s` may bridge between the parts of the faces `pair`: that of any parts, or the wider one of parts as
/// heavy as these (AWS).
fn widest(s: &WeldSettings, pair: &[Picked; 2], parts: &[(&str, &Body)]) -> Option<GapLimit> {
    let usual = max_gap(s, None)?;
    let thickness = pair.iter().filter_map(|p| plate_thickness(parts.get(p.part)?.1)).reduce(f64::min);
    max_gap(s, thickness).filter(|own| own.mm > usual.mm).or(Some(usual))
}

/// The corner the two faces `pair` make where they do not touch, whatever the gap up to [`joint_reach`].
fn corner(s: &WeldSettings, pair: &[Picked; 2], parts: &[(&str, &Body)]) -> Option<FoundJoint> {
    let [a, b] = pair;
    let bodies = [parts.get(a.part)?.1, parts.get(b.part)?.1];
    // (faces that touch along an edge of one are no gap: known without the kernel's joints)
    if a.part == b.part || !no_edge_between(bodies, [a.index, b.index]) {
        return None;
    }
    let reach = joint_reach(s, bodies);
    if boxes_beyond(bodies[0], bodies[1], reach) {
        return None;
    }
    let joints = find_joints(bodies, reach).ok()?;
    nearest(&joints, Some(JointKind::InsideCorner), pair, a.part).filter(|j| names_joint(j, pair, a.part)).cloned()
}

/// The fillet `s` as the weld of its joints that touch, and one of each joint across a gap; `None`
/// unless it has both.
pub(super) fn split(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(WeldSettings, Vec<WeldSettings>)> {
    let (touching, gapped) = found(s, parts)?;
    let line = picked(s, "line", parts).ok()?;
    let group = s.picks.get("line").filter(|group| group.len() == line.len())?;
    // the picks that name nothing but a joint across a gap left out of the others' weld
    let kept: Vec<(usize, usize)> =
        touching.iter().filter_map(|pick| joint_faces(pick, parts)).flat_map(|(_, on)| on.map(|(part, face, _)| (part, face))).collect();
    let apart = |p: &Picked| gapped.iter().flat_map(|(pair, _)| pair).any(|q| (q.part, q.index) == (p.part, p.index));
    let left_out = |p: &Picked| {
        if !p.edge {
            return apart(p) && !kept.contains(&(p.part, p.index));
        }
        let own = fillet_joints(std::slice::from_ref(p), parts).0;
        !own.iter().any(|pick| touching.contains(pick)) && own.iter().filter_map(|pick| joint_picks(pick, parts)).any(|pair| pair.iter().all(apart))
    };
    // an edge that names joints of both kinds (B14-5): by the faces of the ones that touch
    let by_faces = |p: &Picked| -> Option<Vec<WeldPick>> {
        let own = fillet_joints(std::slice::from_ref(p), parts).0;
        let on = |pick: &FilletPick| touching.contains(pick);
        if !p.edge || own.iter().all(on) || !own.iter().any(on) {
            return None;
        }
        let faces = as_face_picks(std::slice::from_ref(p), parts)?;
        Some(faces.chunks(2).zip(&own).filter(|(_, pick)| on(pick)).flat_map(|(pair, _)| pair.to_vec()).collect())
    };
    let mut rest = s.clone();
    let others = group.iter().zip(&line).filter(|(_, p)| !left_out(p));
    rest.picks.insert("line".to_owned(), others.flat_map(|(pick, p)| by_faces(p).unwrap_or_else(|| vec![pick.clone()])).collect());
    let one = |(pair, _): &([Picked; 2], FoundJoint)| {
        let face = |p: &Picked| WeldPick {
            point: None,
            edge: None,
            face: p.at,
            body: parts.get(p.part).map(|(name, _)| (*name).to_owned()),
            index: Some(p.index),
            name: None,
            from_edges: None,
            source: None,
        };
        let mut one = s.clone();
        one.picks.retain(|kind, _| kind == "start");
        one.picks.insert("line".to_owned(), pair.iter().map(face).collect());
        one
    };
    Some((rest, gapped.iter().map(one).collect()))
}

/// The weld `built` of the joints that touch, and the start it chose, with the beads of the joints across
/// a gap `apart` ([`split`]). One that does not build is told with its reason.
pub(super) fn added(
    (mut built, start): (BuiltWeld, Option<WeldPick>),
    apart: &[WeldSettings],
    parts: &[(&str, &Body)],
    level: Level,
) -> (BuiltWeld, Option<WeldPick>) {
    for one in apart {
        let (mut more, _) = match fillet_joined(one, parts, level) {
            Ok(more) => more,
            Err(why) => {
                built.notices.push(WeldNotice::Curved(format!("a joint across a gap is not welded: {why}")));
                continue;
            }
        };
        one_path(&mut built, &mut more);
        // (another joint, not another side: each has told its own sides' sizes)
        beads_added(&mut built, Ok(more), true);
    }
    (built, start)
}

/// Readies the notices of `more`, more joints of the weld `built`, to stand beside its own: one path length
/// a side, all its joints' together, the From/To arrows on the first path, and nothing told twice.
pub(super) fn one_path(built: &mut BuiltWeld, more: &mut BuiltWeld) {
    let mut lengths = more.notices.iter().filter_map(|n| if let WeldNotice::PathLength { length } = n { Some(*length) } else { None });
    for n in &mut built.notices {
        if let WeldNotice::PathLength { length } = n {
            *length += lengths.next().unwrap_or(0.0);
        }
    }
    let of_path = |n: &WeldNotice| matches!(n, WeldNotice::PathLength { .. } | WeldNotice::PathRun { .. } | WeldNotice::PathCourse { .. });
    more.notices.retain(|n| !of_path(n) && !built.notices.contains(n));
}
