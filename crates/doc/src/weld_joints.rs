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
//! The search is the kernel's (`solidcore::query::edge_contacts`, through
//! [`Body::side_edges`], [`Body::edges_on_faces`] and [`flush_edges`]): this module only names
//! what it finds, as apps compute no geometry.
//!
//! # Not covered
//!
//! Curved faces and curved edges are not searched yet (tubes, pipes, bent sheet), and a mesh part
//! has no joints.

use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, Result, api::record::Vec3, flush_edges};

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
    /// The straight run along that edge where the joint is, its two ends.
    pub path: [[f64; 3]; 2],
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
    /// face it stands on): which of those runs this is, counted from 0 in [`find_joints`]' order.
    /// None where they meet once.
    pub contact: Option<usize>,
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
                Some(WeldPick { point: None, edge: None, face: Some(point), body: Some((*name).to_owned()), index: Some(face.face) })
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
/// weld's `contact` names; a weld that names none there is refused (None) rather than given one,
/// and so is a `contact` past the runs there are now. None also when the picks are not two faces
/// in the weld type's group or the parts no longer meet on those faces.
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
        .filter(|j| kinds.contains(&j.kind) && (j.faces == picked || j.faces == [picked[1], picked[0]]))
        .collect();
    let found = match (runs.len(), settings.contact) {
        (1, None) => runs.into_iter().next(),
        (_, Some(i)) => runs.into_iter().nth(i),
        _ => None,
    };
    let Some(mut joint) = found else {
        return Ok(None);
    };
    if let Some([s, e]) = settings.stretch {
        let [a, b]: [Vec3; 2] = joint.path.map(Vec3::from);
        let gap = |t: f64| joint.gap[0] + t * (joint.gap[1] - joint.gap[0]);
        joint.path = [a.lerp(b, s).into(), a.lerp(b, e).into()];
        joint.gap = [gap(s), gap(e)];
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
    let [a, b]: [Vec3; 2] = joint.path.map(Vec3::from);
    let middle = a.lerp(b, 0.5);
    let gap = 0.5 * (joint.gap[0] + joint.gap[1]).abs();
    let reach = gap + tol;
    let mut tries = vec![middle];
    if let Some(side) = solidcraft_feature_weld::run::across(joint.path, joint.air).map(Vec3::from) {
        tries.extend([middle + side * gap, middle - side * gap]);
    }
    tries.into_iter().find_map(|p| {
        let dropped = part.point_lies_on_face(face, p, reach).ok()??;
        part.point_lies_on_face(face, dropped, tol).ok()?.map(Into::into)
    })
}

/// The joints between `parts[0]` and `parts[1]`, as placed, no farther apart than `reach` mm.
/// Inside corners first (part 0's edges, then part 1's), then flush joints. A corner found along
/// an edge of each part (two plates edge to edge) is given once, from part 0's edge. A mesh part,
/// or a `reach` that is not finite and at least 0, has none.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub fn find_joints(parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    let mut found = Vec::new();
    if !(reach.is_finite() && reach >= 0.0) || parts.iter().any(|p| p.is_mesh()) {
        return Ok(found);
    }
    // The coarser of the two parts' own tolerances.
    let tol = tolerance(&parts);
    let sides = [parts[0].side_edges(tol)?, parts[1].side_edges(tol)?];
    for x in 0..2 {
        for j in parts[1 - x].edges_on_faces(&sides[x], reach, tol)? {
            // The same two faces already found from the other part's edge: one corner.
            let (on, rising) = (PartFace { part: 1 - x, face: j.face }, PartFace { part: x, face: j.rising });
            if found.iter().any(|f: &FoundJoint| f.faces == [rising, on]) {
                continue;
            }
            found.push(FoundJoint { kind: JointKind::InsideCorner, faces: [on, rising], edge: (x, j.edge), path: j.run, gap: j.gap, air: j.air });
        }
    }
    for j in flush_edges(&sides[0], &sides[1], reach, tol) {
        found.push(FoundJoint {
            kind: JointKind::Flush,
            faces: [PartFace { part: 0, face: j.flush[0] }, PartFace { part: 1, face: j.flush[1] }],
            edge: (0, j.edges[0]),
            path: j.run,
            gap: j.gap,
            air: j.air,
        });
    }
    Ok(found)
}

/// The joints between every two of `parts`, as placed, no farther apart than `reach` mm
/// ([`find_joints`] on each pair, `parts[i]` before `parts[j]` for `i < j`), each run cut where
/// another of `parts` stands on it: where that part takes the space beside the run, the kernel's
/// [`Body::open_stretches`], which also gives the gap at each cut end. A run wholly under another
/// part is gone. A mesh part has no joints and cuts none (its faces are not exact).
///
/// # Errors
/// The kernel's failure reading a face or an edge, or classifying a run against a part.
pub fn find_joints_among(parts: &[&Body], reach: f64) -> Result<Vec<PickedJoint>> {
    let mut out = Vec::new();
    for (i, &a) in parts.iter().enumerate() {
        for (j, &b) in parts.iter().enumerate().skip(i + 1) {
            let tol = tolerance(&[a, b]);
            let pair = find_joints([a, b], reach)?;
            for (n, joint) in pair.iter().enumerate() {
                let same = |k: &FoundJoint| k.faces == joint.faces;
                let contact = (pair.iter().filter(|k| same(k)).count() > 1).then(|| pair.iter().take(n).filter(|k| same(k)).count());
                let mut pieces = vec![(joint.path, joint.gap)];
                for (k, other) in parts.iter().enumerate() {
                    if k == i || k == j || other.is_mesh() {
                        continue;
                    }
                    let mut kept = Vec::new();
                    for (path, gap) in pieces {
                        for open in other.open_stretches(path, gap, joint.air, tol)? {
                            kept.push((open.run, open.gap));
                        }
                    }
                    pieces = kept;
                }
                for (path, gap) in pieces {
                    let stretch = solidcraft_feature_weld::run::fractions(joint.path, path, tol);
                    out.push(PickedJoint { parts: [i, j], joint: FoundJoint { path, gap, ..joint.clone() }, stretch, contact });
                }
            }
        }
    }
    Ok(out)
}

/// The tolerance points are tested at: the coarsest of the parts' own.
fn tolerance(parts: &[&Body]) -> f64 {
    parts.iter().map(|p| p.planar_edges_tolerance()).fold(0.0, f64::max)
}

#[cfg(test)]
#[path = "weld_joints_tests.rs"]
mod tests;
