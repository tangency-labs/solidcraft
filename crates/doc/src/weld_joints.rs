//! Joints between two parts, for picking a weld's place (Q79: joint finding is part of picking,
//! no tool of its own). Picking two parts, or two faces, asks [`find_joints`] where a weld could
//! run between them; the app highlights what it finds and the user makes each weld (Q44), or all of them at once (T265). A found
//! joint carries no proposed weld type: the panel keeps the last used one (Q211).
//!
//! Two kinds, read from planar faces and straight edges of the parts as they are placed:
//!
//! - [`JointKind::InsideCorner`]: a straight edge of one part lies on a planar face of the other
//!   (within the reach asked), the face beside the edge facing that face and the other face beside
//!   it rising from it: the inside corner of a T, corner or lap joint, where a fillet goes.
//! - [`JointKind::Flush`]: an edge of each part side by side, a face beside each facing the other
//!   across the gap and the other faces beside them pointing the same way: a butt joint seen from
//!   one face, an edge joint, the flush outside of a corner joint.
//!
//! Each joint gives the gap across it at the two ends of its run, signed (negative where the
//! parts overlap), for the weld to apply the tolerance rule (Q135, Q190) to; finding applies none.
//!
//! Two plates set edge to edge (a box corner) have two joints along the one line, the inside and
//! the outside corner; each is found once, not once from each plate's edge.
//!
//! [`find_joints`] sees two parts. [`find_joints_among`] takes every part picked and cuts each
//! run where another of them stands on it (a plate standing in a wall's corner on a base, a
//! gusset), so no run goes through a third part, and says which stretch of the run is kept.
//!
//! [`welds_on_joints`] makes one weld of the current settings on each joint the user left ticked
//! (T265: weld all found joints), its picks the joint's two faces and its stretch the one kept.
//!
//! The search is the kernel's (`solidcore-ops`' `edge_contacts`, through [`Body::contacts_with`]
//! and [`open_stretches_among`]), and where a kept stretch lies along its run is the weld feature
//! crate's ([`run::fractions`]): this module only names what they find, as apps compute no geometry.
//!
//! # Not covered
//!
//! Curved faces and curved edges are not searched yet (tubes, pipes, bent sheet), and a mesh part
//! has no joints.

use solidcraft_feature_weld::run;
use solidcraft_kernel::{Body, Contact, ContactKind, Result, RunArc, api::record::Vec3, open_stretches_among};

use crate::weld::{WeldPick, WeldSettings};

/// How far apart parts may be for their joint to be found: AWS D1.1's largest fillet root
/// opening (D1.1:2000 5.22.1, D1.1:2020 7.21.1), the widest gap the weld tolerances build.
pub const DEFAULT_REACH_MM: f64 = 5.0;

/// What a found joint is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointKind {
    /// T, corner or lap: an edge of one part on a face of the other, in an inside corner.
    InsideCorner,
    /// Butt or edge joint: an edge of each part side by side, the faces beside them flush.
    Flush,
}

/// Face `face` (record index) of `parts[part]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartFace {
    /// Which of the two parts: 0 or 1, as passed to [`find_joints`].
    pub part: usize,
    /// The face's record index in that part.
    pub face: usize,
}

/// A place between two parts where a weld can run.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundJoint {
    /// Whether it is an inside corner or a flush joint.
    pub kind: JointKind,
    /// Inside corner: the face the edge lies against, then the face rising from the edge.
    /// Flush: the two flush faces beside the joint, part 0's first.
    pub faces: [PartFace; 2],
    /// `(part, record edge)`: the edge lying on the other part (inside corner), part 0's edge (flush).
    pub edge: (usize, usize),
    /// The run along that edge where the joint is, its two ends.
    pub path: [[f64; 3]; 2],
    /// The arc the run turns along between its two ends, where flush edges go round a bend (a
    /// flanged sheet's corner); None for a straight run.
    pub arc: Option<RunArc>,
    /// The gap across the joint at the path's two ends; negative where the parts overlap.
    pub gap: [f64; 2],
    /// The unit direction off the path into the open space where the weld lies: into the inside
    /// corner, or out of the flush faces.
    pub air: [f64; 3],
}

/// A joint between two of the parts given to [`find_joints_among`].
#[derive(Clone, Debug, PartialEq)]
pub struct PickedJoint {
    /// The two parts, as indices into the parts given; the joint's `part` 0 and 1 are these.
    pub parts: [usize; 2],
    /// The joint, its path a stretch no other given part stands on.
    pub joint: FoundJoint,
    /// Where another part cut the joint: the stretch kept, its start and end as fractions of the
    /// run [`find_joints`] gives for the two parts alone. None: the whole run.
    pub stretch: Option<[f64; 2]>,
    /// Where the joint's two faces meet in more than one run (a wall's edge crossing a hole in the
    /// face it stands on): `[place, runs]`, which of those runs this is, counted from 0 in
    /// [`find_joints`]' order, and how many there are. None where they meet once.
    pub contact: Option<[usize; 2]>,
}

/// Why [`welds_on_joints`] gave a found joint no weld.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotApplied {
    /// The weld type is not made along a joint: plug, spot, seam, stud and surfacing welds are
    /// placed on a face, a point or an area.
    NotAlongAJoint,
    /// The weld type does not go in this kind of joint: a fillet in a flush joint, a butt or edge
    /// weld in an inside corner.
    WrongJoint,
    /// The joint names a part the call was given no name for.
    NoPartName,
    /// No point beside the joint's run lies on one of its two faces as the kernel bounds it, so
    /// the face cannot be picked.
    NoPointOnFace,
    /// The joint's run goes round a bend: welds are made along straight runs only so far.
    RoundABend,
}

/// The welds the current settings make on the picked joints (T265: weld all found joints).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JointWelds {
    /// `(joint, settings)`: each joint given (its index) that the weld type goes in, and the
    /// settings of its weld.
    pub welds: Vec<(usize, WeldSettings)>,
    /// `(joint, why)`: the joints given that got no weld, in order.
    pub not_applied: Vec<(usize, NotApplied)>,
}

/// The pick group a weld of `weld_type` names its joint's two faces in, and the kinds of joint it
/// goes in; None for a type not made along a joint.
fn joint_group(weld_type: &str) -> Option<(&'static str, &'static [JointKind])> {
    match weld_type {
        "fillet" => Some(("line", &[JointKind::InsideCorner])),
        "butt" => Some(("groove", &[JointKind::Flush])),
        "edge" => Some(("line", &[JointKind::Flush])),
        "tack" => Some(("line", &[JointKind::InsideCorner, JointKind::Flush])),
        _ => None,
    }
}

/// One weld of `template` on each of `joints` that its type goes in (T265; Q212 a: the same
/// settings on other picked joints). The app passes the joints the user left ticked and gives each
/// weld the next number. Each weld's picks are its joint's two faces, the face of
/// the part given first to [`find_joints_among`] first: the part's name in `names` (indexed as the
/// parts given there), the face's record index and a point of the face across from the run's
/// middle, inside the face's bounds as the kernel decides it ([`point_beside`]); [`joint_of`] finds
/// the joint again from them. They replace the picks of `template` in the type's group (`line`, or
/// `groove` for a butt weld); the other groups are dropped. Its `stretch` and `contact` are the joint's. A fillet goes in inside
/// corners, butt and edge welds in flush joints, a tack in either; plug, spot, seam, stud and
/// surfacing welds are not made along a joint. Nothing is built: each weld builds from its settings
/// as one picked by hand.
pub fn welds_on_joints(template: &WeldSettings, joints: &[PickedJoint], parts: &[&Body], names: &[&str]) -> JointWelds {
    let mut out = JointWelds::default();
    let Some((group, kinds)) = joint_group(&template.weld_type) else {
        out.not_applied = (0..joints.len()).map(|i| (i, NotApplied::NotAlongAJoint)).collect();
        return out;
    };
    for (i, picked) in joints.iter().enumerate() {
        if !kinds.contains(&picked.joint.kind) {
            out.not_applied.push((i, NotApplied::WrongJoint));
            continue;
        }
        if picked.joint.arc.is_some() {
            out.not_applied.push((i, NotApplied::RoundABend));
            continue;
        }
        let mut faces = picked.joint.faces;
        faces.sort_by_key(|f| f.part);
        let named = picked.parts.map(|at| parts.get(at).zip(names.get(at)));
        let [Some(first), Some(second)] = named else {
            out.not_applied.push((i, NotApplied::NoPartName));
            continue;
        };
        let tol = tolerance(&[*first.0, *second.0]);
        let picks: Option<Vec<WeldPick>> = faces
            .iter()
            .map(|face| {
                let (part, name) = if face.part == 0 { first } else { second };
                let point = point_beside(part, face.face, &picked.joint, tol)?;
                Some(WeldPick { point: None, edge: None, face: Some(point), body: Some((*name).to_owned()), index: Some(face.face), name: None })
            })
            .collect();
        let Some(picks) = picks else {
            out.not_applied.push((i, NotApplied::NoPointOnFace));
            continue;
        };
        let mut settings = template.clone();
        settings.picks = [(group.to_owned(), picks)].into_iter().collect();
        settings.stretch = picked.stretch;
        settings.contact = picked.contact;
        out.welds.push((i, settings));
    }
    out
}

/// The joint a weld from [`welds_on_joints`] runs along, found again between its two parts as
/// they are placed now: `parts` are the bodies its two picks name, in pick order. The joint of
/// [`find_joints`] between them on the two picked faces, cut to the weld's `stretch` (the gap at
/// the cut ends read along the run's, straight between its ends on planar faces). Where the two
/// faces meet more than once (a wall's edge crossing a hole in the face it stands on), the run the
/// weld's `contact` names. A weld that names none there is refused (None) rather than given one,
/// and so is one whose faces no longer meet in as many runs as it saved: a run gone (or added)
/// would shift the places, so the weld is never moved onto another run. None also when the picks
/// are not two faces in the weld type's group or the parts no longer meet on those faces.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub fn joint_of(settings: &WeldSettings, parts: [&Body; 2], reach: f64) -> Result<Option<FoundJoint>> {
    let Some((group, kinds)) = joint_group(&settings.weld_type) else {
        return Ok(None);
    };
    let Some([Some(f), Some(g)]) = settings.picks.get(group).and_then(|p| match p.as_slice() {
        [a, b] if a.face.is_some() && b.face.is_some() => Some([a.index, b.index]),
        _ => None,
    }) else {
        return Ok(None);
    };
    let picked = [PartFace { part: 0, face: f }, PartFace { part: 1, face: g }];
    let runs: Vec<FoundJoint> = find_joints(parts, reach)?
        .into_iter()
        .filter(|j| j.arc.is_none() && kinds.contains(&j.kind) && (j.faces == picked || j.faces == [picked[1], picked[0]]))
        .collect();
    let found = match (runs.len(), settings.contact) {
        (1, None) => runs.into_iter().next(),
        (n, Some([i, of])) if n == of => runs.into_iter().nth(i),
        _ => None,
    };
    let Some(mut joint) = found else {
        return Ok(None);
    };
    if let Some(stretch) = settings.stretch {
        (joint.path, joint.gap) = run::cut(joint.path, joint.gap, stretch);
    }
    Ok(Some(joint))
}

/// A point of face `face` of `part` across from the middle of `joint`'s run, inside the face's
/// bounds: the middle dropped onto the face's surface (across the gap of an inside corner), or,
/// where the face stops short of it (the far face of a flush joint across its gap), the point the
/// gap to either side of the run across it, dropped likewise. The kernel drops each point and
/// decides it lies on the face as bounded ([`Body::point_lies_on_face`], exact); None when no such
/// point does, or the kernel fails.
fn point_beside(part: &Body, face: usize, joint: &FoundJoint, tol: f64) -> Option<[f64; 3]> {
    let (tries, off) = run::beside(joint.path, joint.gap, joint.air);
    let reach = off + tol;
    tries.into_iter().find_map(|p| {
        let dropped = part.point_lies_on_face(face, Vec3::from(p), reach).ok()??;
        part.point_lies_on_face(face, dropped, tol).ok()?.map(Into::into)
    })
}

/// The joints between `parts[0]` and `parts[1]`, as placed, no farther apart than `reach` mm.
/// Inside corners first (part 0's edges, then part 1's), then flush joints, then flush joints
/// round a bend (with their [`FoundJoint::arc`]). A corner found along an edge of each part (two
/// plates edge to edge) is given once, from part 0's edge. A mesh part, or a `reach` that is not
/// finite and at least 0, has none.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub fn find_joints(parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    if !(reach.is_finite() && reach >= 0.0) || parts.iter().any(|p| p.is_mesh()) {
        return Ok(Vec::new());
    }
    // The coarser of the two parts' own tolerances.
    let contacts = parts[0].contacts_with(parts[1], reach, tolerance(&parts))?;
    Ok(contacts.into_iter().map(found_joint).collect())
}

/// The joint the kernel's contact `c` is, its bodies 0 and 1 the parts 0 and 1.
fn found_joint(c: Contact) -> FoundJoint {
    let kind = match c.kind {
        ContactKind::InsideCorner => JointKind::InsideCorner,
        ContactKind::Flush => JointKind::Flush,
    };
    FoundJoint { kind, faces: c.faces.map(|(part, face)| PartFace { part, face }), edge: c.edge, path: c.run, arc: c.arc, gap: c.gap, air: c.air }
}

/// The joints between every two of `parts`, as placed, no farther apart than `reach` mm
/// ([`find_joints`] on each pair, `parts[i]` before `parts[j]` for `i < j`), each run cut where
/// another of `parts` stands on it: where that part takes the space beside the run, the kernel's
/// [`open_stretches_among`], which also gives the gap at each cut end. A run wholly under another
/// part is gone. A mesh part has no joints and cuts none (its faces are not exact).
///
/// # Errors
/// The kernel's failure reading a face or an edge, or classifying a run against a part.
pub fn find_joints_among(parts: &[&Body], reach: f64) -> Result<Vec<PickedJoint>> {
    let mut out = Vec::new();
    for (i, &a) in parts.iter().enumerate() {
        for (j, &b) in parts.iter().enumerate().skip(i + 1) {
            let pair = find_joints([a, b], reach)?;
            if pair.is_empty() {
                continue;
            }
            let tol = tolerance(&[a, b]);
            let others: Vec<&Body> = parts.iter().enumerate().filter(|&(k, _)| k != i && k != j).map(|(_, &p)| p).collect();
            for (n, joint) in pair.iter().enumerate() {
                // A run round a bend is kept whole: not cut by other parts, not counted among the
                // straight runs its faces meet in.
                if joint.arc.is_some() {
                    out.push(PickedJoint { parts: [i, j], joint: joint.clone(), stretch: None, contact: None });
                    continue;
                }
                let same = |k: &FoundJoint| k.arc.is_none() && k.faces == joint.faces;
                let runs = pair.iter().filter(|k| same(k)).count();
                let contact = (runs > 1).then(|| [pair.iter().take(n).filter(|k| same(k)).count(), runs]);
                for open in open_stretches_among(&others, joint.path, joint.gap, joint.air, tol)? {
                    let stretch = run::fractions(joint.path, open.run, tol);
                    out.push(PickedJoint { parts: [i, j], joint: FoundJoint { path: open.run, gap: open.gap, ..joint.clone() }, stretch, contact });
                }
            }
        }
    }
    Ok(out)
}

/// `joints` (from [`find_joints_among`]) joined into connected runs (T347): the flush joints
/// between the same two parts whose runs meet end to end within `tol`, straight and round a
/// bend, as [`run::joined`] gives them: each run as `(joint, reversed)` in order along it. A
/// flange's top edge going round a corner is one run (straight, the bend, straight); an inside
/// corner, and a flush joint that meets no other, is a run of its own.
#[must_use]
pub fn joined_runs(joints: &[PickedJoint], tol: f64) -> Vec<Vec<(usize, bool)>> {
    let mut groups: Vec<([usize; 2], Vec<usize>)> = Vec::new();
    let mut out = Vec::new();
    for (i, j) in joints.iter().enumerate() {
        if j.joint.kind != JointKind::Flush {
            out.push((i, vec![(i, false)]));
            continue;
        }
        match groups.iter_mut().find(|(parts, _)| *parts == j.parts) {
            Some((_, members)) => members.push(i),
            None => groups.push((j.parts, vec![i])),
        }
    }
    for (_, members) in groups {
        let paths: Vec<[[f64; 3]; 2]> = members.iter().filter_map(|&i| joints.get(i)).map(|j| j.joint.path).collect();
        for chain in run::joined(&paths, tol) {
            let chain: Vec<(usize, bool)> = chain.into_iter().filter_map(|(k, rev)| members.get(k).map(|&i| (i, rev))).collect();
            if let Some(first) = chain.iter().map(|&(i, _)| i).min() {
                out.push((first, chain));
            }
        }
    }
    // In the order of each run's lowest joint.
    out.sort_by_key(|(first, _)| *first);
    out.into_iter().map(|(_, chain)| chain).collect()
}

/// The tolerance points are tested at: the coarsest of the parts' own.
fn tolerance(parts: &[&Body]) -> f64 {
    parts.iter().map(|p| p.planar_edges_tolerance()).fold(0.0, f64::max)
}

#[cfg(test)]
#[path = "weld_joints_tests.rs"]
mod tests;
