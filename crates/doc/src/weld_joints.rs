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

use solidcraft_kernel::{Body, Result, flush_edges};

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
    /// A fillet's joint shorter than the fillet's leg: a sliver of a run (a tube's rounded corner
    /// beside a mitre, a 0.4 mm end of a cut run), where the bead would be a lump no longer than
    /// it is wide, and whose faces are too narrow for the leg.
    ShorterThanALeg,
    /// An inside corner whose weld space is already inside one of the parts: an edge buried in
    /// the other part, like a mitred tube wall's end lying against the next tube's wall in its
    /// own plane (Test_Frame), where no bead can be laid.
    InsideAPart,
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
/// parts given there), the face's record index and a point on the face across from the run's
/// middle; [`joint_of`] finds the joint again from them. They replace the picks of `template` in the type's group (`line`, or `groove` for a butt
/// weld); the other groups are dropped. Its `stretch` is the joint's. A fillet goes in inside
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
        let [a, b] = picked.joint.path;
        let run = [0, 1, 2].map(|k| b[k] - a[k]);
        // shortcut: the leg at a right angle (a·√2 from a throat); an acute corner's leg is
        // shorter, so a run a little longer than its own leg there is skipped too. Upgrade with the
        // corner's angle if such joints are wanted
        let leg = template.size.get("z").copied().or_else(|| template.size.get("a").map(|a| a * std::f64::consts::SQRT_2));
        if template.weld_type == "fillet" && leg.is_some_and(|leg| dot(run, run).sqrt() < leg) {
            out.not_applied.push((i, NotApplied::ShorterThanALeg));
            continue;
        }
        let middle = [0, 1, 2].map(|k| 0.5 * (a[k] + b[k]));
        if picked.joint.kind == JointKind::InsideCorner && in_a_part(picked, parts, middle, leg) {
            out.not_applied.push((i, NotApplied::InsideAPart));
            continue;
        }
        let mut faces = picked.joint.faces;
        faces.sort_by_key(|f| f.part);
        let mut picks = Vec::with_capacity(2);
        for face in faces {
            let at = picked.parts[face.part];
            let (Some(part), Some(name)) = (parts.get(at), names.get(at)) else {
                break;
            };
            picks.push(WeldPick {
                point: None,
                edge: None,
                face: Some(into_face(part, face.face, on_face(part, face.face, middle), &picked.joint)),
                body: Some((*name).to_owned()),
                index: Some(face.face),
            });
        }
        if picks.len() < 2 {
            out.not_applied.push((i, NotApplied::NoPartName));
            continue;
        }
        let mut settings = template.clone();
        settings.picks = [(group.to_owned(), picks)].into_iter().collect();
        settings.stretch = picked.stretch;
        out.welds.push((i, settings));
    }
    out
}

/// The joint a weld from [`welds_on_joints`] runs along, found again between its two parts as
/// they are placed now: `parts` are the bodies its two picks name, in pick order. The joint of
/// [`find_joints`] between them on the two picked faces, cut to the weld's `stretch` (the gap at
/// the cut ends read along the run's, straight between its ends on planar faces). None when the
/// picks are not two faces in the weld type's group or the parts no longer meet on those faces.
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
    let Some(mut joint) =
        find_joints(parts, reach)?.into_iter().find(|j| kinds.contains(&j.kind) && (j.faces == picked || j.faces == [picked[1], picked[0]]))
    else {
        return Ok(None);
    };
    if let Some([s, e]) = settings.stretch {
        let [a, b] = joint.path;
        let at = |t: f64| [0, 1, 2].map(|k| a[k] + t * (b[k] - a[k]));
        let gap = |t: f64| joint.gap[0] + t * (joint.gap[1] - joint.gap[0]);
        joint.path = [at(s), at(e)];
        joint.gap = [gap(s), gap(e)];
    }
    Ok(Some(joint))
}

/// `p` moved onto planar face `face` of `part` along its normal (across a joint's gap); `p` itself
/// when the face is not planar.
fn on_face(part: &Body, face: usize, p: [f64; 3]) -> [f64; 3] {
    let Some(plane) = part.planar_face(face) else {
        return p;
    };
    let (o, x, y): ([f64; 3], [f64; 3], [f64; 3]) = (plane.origin.into(), plane.x.into(), plane.y.into());
    let n = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
    let nn = dot(n, n);
    if !(nn.is_finite() && nn > 0.0) {
        return p;
    }
    let off = dot([0, 1, 2].map(|k| p[k] - o[k]), n) / nn;
    [0, 1, 2].map(|k| p[k] - off * n[k])
}

/// How far into its own face an inside corner's pick is set off the corner's line (mm): clear of
/// the other part's faces at the weld builder's reach (0.05 mm), within the narrowest face a leg
/// lands on.
const PICK_INSET: f64 = 0.5;

/// `p`, a point on the line of inside corner `joint` lying on planar face `face` of `part`, moved
/// [`PICK_INSET`] into that face, across the line toward the corner's air. On the line a point lies
/// on both parts, and the weld builder finds each pick's part from its point alone: both picks on
/// one part named that part's own outside edge (Test_Frame's tube ends sitting flat on a tube).
/// `p` itself for a flush joint or a face that is not planar.
fn into_face(part: &Body, face: usize, p: [f64; 3], joint: &FoundJoint) -> [f64; 3] {
    let Some(plane) = part.planar_face(face).filter(|_| joint.kind == JointKind::InsideCorner) else {
        return p;
    };
    let unit = |v: [f64; 3]| {
        let l = dot(v, v).sqrt();
        (l.is_finite() && l > 1e-9).then(|| v.map(|c| c / l))
    };
    let (x, y): ([f64; 3], [f64; 3]) = (plane.x.into(), plane.y.into());
    let [a, b] = joint.path;
    let (Some(n), Some(e)) = (unit([x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]]), unit([0, 1, 2].map(|k| b[k] - a[k])))
    else {
        return p;
    };
    // the air in the face's plane, square to the line: from the line into the face
    let (along_n, along_e) = (dot(joint.air, n), dot(joint.air, e));
    let Some(d) = unit([0, 1, 2].map(|k| joint.air[k] - along_n * n[k] - along_e * e[k])) else {
        return p;
    };
    [0, 1, 2].map(|k| p[k] + PICK_INSET * d[k])
}

/// Whether the middle of the bead `picked`'s corner would hold lies inside either part: a
/// right-angled fillet's centroid, `leg`·√2/3 from the corner's line along its air. A small
/// overlap (a plate modelled 0.3 mm into its base) leaves that point in the open; an edge buried
/// a wall deep does not. A point the kernel cannot classify counts as open: the build decides.
fn in_a_part(picked: &PickedJoint, parts: &[&Body], middle: [f64; 3], leg: Option<f64>) -> bool {
    // shortcut: a weld with no leg (a tack) looks 1 mm in; use the tack's own size if tacks on
    // buried edges between 1 mm and a wall deep turn up
    let depth = leg.map_or(1.0, |leg| leg * std::f64::consts::SQRT_2 / 3.0);
    let at = [0, 1, 2].map(|k| middle[k] + depth * picked.joint.air[k]);
    picked
        .parts
        .iter()
        .filter_map(|&p| parts.get(p))
        .any(|part| matches!(part.classify_point(at.into()), Ok(solidcraft_kernel::PointClass::Inside)))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Where `piece`'s ends lie along `run`, as fractions of its length from its start; None when it
/// is the whole run (within `tol`), or the run has no length.
fn fractions(run: [[f64; 3]; 2], piece: [[f64; 3]; 2], tol: f64) -> Option<[f64; 2]> {
    let d = [0, 1, 2].map(|k| run[1][k] - run[0][k]);
    let len2 = dot(d, d);
    if !(len2.is_finite() && len2 > 0.0) {
        return None;
    }
    let t = |p: [f64; 3]| (dot([0, 1, 2].map(|k| p[k] - run[0][k]), d) / len2).clamp(0.0, 1.0);
    let (s, e) = (t(piece[0]), t(piece[1]));
    let [s, e] = if s <= e { [s, e] } else { [e, s] };
    let slack = tol / len2.sqrt();
    (s > slack || e < 1.0 - slack).then_some([s, e]).filter(|[s, e]| s < e)
}

/// The joints between `parts[0]` and `parts[1]`, as placed, no farther apart than `reach` mm.
/// Inside corners first (part 0's edges, then part 1's), then flush joints. A corner found along
/// an edge of each part (two plates edge to edge) is given once, from part 0's edge. A mesh part,
/// or a `reach` that is not finite and at least 0, has none.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub fn find_joints(parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    let _span = solidcraft_profile::span("weld", "find_joints");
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
            for joint in find_joints([a, b], reach)? {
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
                    let stretch = fractions(joint.path, path, tol);
                    out.push(PickedJoint { parts: [i, j], joint: FoundJoint { path, gap, ..joint.clone() }, stretch });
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
