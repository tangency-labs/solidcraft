//! Two plates edge to edge at an open corner (a hopper's walls) make two corners along the edge they share:
//! the inside one, between their faces, and the outside one, between their ends. The gap builder
//! ([`super::fillet_apart_along`]) takes the corner the pick names, as the direct build does, whatever
//! ends, lengths and size are asked (B33-11), and shapes the ends the kernel refuses to (B33-14).

use solidcraft_kernel::Body;

use super::{
    BuiltWeld, DEFAULT_REACH_MM, FilletFace, FilletPick, FilletSize, FoundJoint, JointKind, Level, LengthRow, Picked, TOUCH, WeldPick, WeldSettings,
    apart_legs, direct, fillet_apart_along, fillet_told, find_joints, joint_picks, names_joint, nearest, openings, quick_fillet, to_segment,
    with_fused_roots,
};

/// The corner of `joints` between the two faces the picked edge `line` names (`pick`), where it runs along
/// that edge as closely as `found`, the one taken for the edge alone: of two corners along one edge the last
/// digits of the parts' places chose. `None` for faces picked, and where the pick's faces make no corner there.
pub(super) fn named<'j>(
    joints: &'j [FoundJoint],
    found: Option<&FoundJoint>,
    line: &[Picked],
    pick: Option<&FilletPick>,
    order: &[usize],
    parts: &[(&str, &Body)],
) -> Option<&'j FoundJoint> {
    let q = line.first().filter(|_| line.iter().all(|p| p.edge))?.at?;
    let least = to_segment(q, found?.path) + TOUCH;
    let (group, first) = (joint_picks(pick?, parts)?, *order.first()?);
    // (a face that does not reach into the corner is named by a point on the edge itself)
    let reaches = |j: &FoundJoint| group.iter().filter_map(|p| p.at).all(|at| to_segment(at, j.path) > TOUCH);
    joints
        .iter()
        .filter(|j| j.kind == JointKind::InsideCorner && j.arc.is_none() && names_joint(j, &group, first))
        .filter(|j| to_segment(q, j.path) <= least && reaches(j))
        .min_by(|a, b| to_segment(q, a.path).total_cmp(&to_segment(q, b.path)))
}

/// The fillet with shaped ends along the straight corner `pick` names, whose ends the kernel refuses to shape
/// though the joint takes the size (its faces end with the bead there): the gap builder's, with the notices
/// of the direct build. `None` where the size does not fit or that builder does not lay it.
#[allow(clippy::too_many_arguments)]
pub(super) fn shaped(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    order: &[usize],
    pick: &FilletPick,
    (size, face): (FilletSize, FilletFace),
    level: Level,
    row: Option<&LengthRow>,
    start: Option<(&Body, usize)>,
    second: bool,
) -> Option<(BuiltWeld, Option<WeldPick>)> {
    let [a, b] = *order else { return None };
    let whole = quick_fillet(pick, parts, size, face, None)?;
    let (pair, group) = ([parts[a].1, parts[b].1], joint_picks(pick, parts)?);
    let joints = find_joints(pair, DEFAULT_REACH_MM).ok()?;
    let joint = nearest(&joints, Some(JointKind::InsideCorner), &group, a).filter(|j| names_joint(j, &group, a))?;
    let legs = apart_legs(pair, joint, size, (face, None))?;
    let stretches = openings::mates(&joints, joint);
    let (mut built, chosen) = fillet_apart_along(s, parts, order, &stretches, legs, level, row, start, second).ok()?;
    let told = direct::told(s, parts, pick, &whole, size, face, level, 1);
    fillet_told(&mut built.notices, told.into_iter().flat_map(|told| told.notices));
    if let Some(&deep) = s.size.get("s") {
        let (fused, told) = with_fused_roots(std::slice::from_ref(pick), parts, std::mem::take(&mut built.bodies), size, face, deep, true);
        built.bodies = fused;
        built.notices.extend(told);
    }
    Some((built, chosen))
}
