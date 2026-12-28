//! Where a weld's symbol points on its joint (W555): on the run its beads are laid along, an opening in the joint
//! (a slot, a notch) and all, and where on that run they lie.

use solidcraft_kernel::{Body, EdgeCurveKind, Result};

use super::{
    TOUCH, arr, crossing, extent_on, fillet_joints, find_joints, joint_faces, one_foot, openings, picked, run_length, tack_paths, to_segment, vadd,
};
use crate::weld::WeldSettings;
use crate::weld_joints::{FoundJoint, joint_group, joint_of};

/// The stretches of joint `one`, of the `joints` found between the parts `pair`, that weld `s` is laid on, in order
/// along it and running its way: past every opening in its two faces, but not on a foot nobody clicked
/// ([`one_foot`]). Past a notch that leaves its pieces faces of their own too, where the weld goes on there: tacks,
/// a fillet's lengths, and a fillet on an edge picked that runs on over the notch.
pub(super) fn stretches(s: &WeldSettings, parts: &[(&str, &Body)], pair: [&Body; 2], joints: &[FoundJoint], one: &FoundJoint) -> Vec<FoundJoint> {
    // (weld all found joints: each stretch has a weld of its own)
    if s.stretch.is_some() || s.contact.is_some() {
        return vec![one.clone()];
    }
    let fillet = s.weld_type == "fillet";
    let row = s.weld_type == "tack" || (fillet && (s.extent.is_some() || s.spans.is_some() || s.spans_of(true).is_some()));
    let edge_picked = || fillet && picked(s, "line", parts).is_ok_and(|line| line.iter().any(|p| p.edge));
    let on = |j: &FoundJoint| j.faces.map(|f| (f.part, f.face));
    let goes_on = |j: &FoundJoint| {
        (row || (j.edge == one.edge && edge_picked()))
            && matches!(openings::runs(&[one.clone(), j.clone()])[..], [a, b] if openings::notched(&pair, [&on(one), &on(j)], &[a, b]))
    };
    let same: Vec<FoundJoint> =
        joints.iter().filter(|j| j.faces == one.faces || goes_on(j)).map(|j| FoundJoint { faces: one.faces, ..j.clone() }).collect();
    let all = openings::mates(&same, one);
    if all.len() < 2 {
        return all;
    }
    let bare = one_foot::left_bare(s, parts);
    let on_bare = |j: &FoundJoint| bare.iter().any(|&path| to_segment(openings::between(j.path, 0.5), path) <= TOUCH);
    let own: Vec<FoundJoint> = all.iter().filter(|j| !on_bare(j)).cloned().collect();
    if own.is_empty() { all } else { own }
}

/// The stretches weld `s` is laid on ([`stretches`]) of the joint between the two faces it is picked on, one of
/// each of `pair` in pick order; where they meet on more than one line, on the one nearest the clicks. None where
/// they do not meet within `reach`.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub(crate) fn between_faces(s: &WeldSettings, parts: &[(&str, &Body)], pair: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    // (a groove's openings: the symbol's own seam search)
    if s.weld_type == "butt" || s.contact.is_some() || s.stretch.is_some() {
        return Ok(joint_of(s, pair, reach)?.into_iter().collect());
    }
    let Some((group, kinds)) = joint_group(&s.weld_type) else { return Ok(Vec::new()) };
    let picks = s.picks.get(group).map_or(&[][..], Vec::as_slice);
    let joints = find_joints(pair, reach)?;
    let named = |j: &&FoundJoint| {
        let on = |(part, face): (usize, Option<usize>)| j.faces.iter().any(|f| f.part == part && Some(f.face) == face);
        j.arc.is_none() && kinds.contains(&j.kind) && picks.iter().map(|p| p.index).enumerate().all(on)
    };
    let off = |j: &FoundJoint| picks.iter().filter_map(|p| p.face).map(|q| to_segment(q, j.path)).sum::<f64>();
    let own = one_foot::on_feet(joints.iter().filter(named).cloned().collect());
    let one = own.iter().min_by(|x, y| off(x).total_cmp(&off(y)));
    Ok(one.map_or_else(Vec::new, |one| stretches(s, parts, pair, &joints, one)))
}

/// Where the beads of `s` lie on the run over `of` ([`stretches`]), each its start and end as fractions of it: the
/// stretches, less what its From/To and lengths leave out, as laid on that run alone.
pub(crate) fn beads_along(s: &WeldSettings, parts: &[(&str, &Body)], of: &[FoundJoint]) -> Vec<[f64; 2]> {
    let (Some(first), Some(last)) = (of.first(), of.last()) else { return Vec::new() };
    let run = [first.path[0], last.path[1]];
    let long = run_length(run);
    let metal: Vec<[f64; 2]> = of.iter().map(|j| j.path.map(|p| run_length([run[0], p]) / long)).collect();
    // (a tack's length and pitch are its own: its tacks are told once they are built)
    let laid = if s.weld_type == "tack" { None } else { extent_on(s, parts, &[], run).ok().flatten() };
    crossing(&metal, &laid.map_or_else(|| vec![[0.0, 1.0]], |laid| laid.spans))
}

/// The run and the side of a fillet's or tack's symbol on the first joint its faces picked name, where no straight
/// joint of two parts is read there (a bar standing on the plate picked with it, a corner within one part): along
/// the edge the two faces share, or at its place nearest the click where it is curved. None for an edge picked, and
/// where no one edge lies in that corner.
pub(crate) fn corner_run(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<([[f64; 3]; 2], [f64; 3])> {
    let line = picked(s, "line", parts).ok()?;
    if line.iter().any(|p| p.edge) {
        return None;
    }
    let (pair, on) = joint_faces(fillet_joints(&line, parts).0.first()?, parts)?;
    let (part, edge) = tack_paths::shared_edge(pair, on, parts)?;
    let body = parts.get(part)?.1;
    let run = if matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line) {
        crate::weld_fillet::edge_ends(body, edge)?.map(arr)
    } else {
        [body.closest_to_point(&[], &[edge], pair[0]).ok().flatten()?.to; 2]
    };
    Some((run, vadd(on[0].2, on[1].2)))
}
