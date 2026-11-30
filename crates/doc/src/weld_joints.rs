//! Joints between two parts, for picking a weld's place (Q79: joint finding is part of picking,
//! no tool of its own). Picking two parts, or two faces, asks [`find_joints`] where a weld could
//! run between them; the app highlights what it finds and the user makes each weld (Q44). A found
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
//! gusset), so no run goes through a third part.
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
/// [`Body::open_stretches`]. A run wholly under another part is gone; the gap at a cut end is the
/// run's, taken along it. A mesh part has no joints and cuts none (its faces are not exact).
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
                        for open in other.open_stretches(path, joint.air, tol)? {
                            let at = |t: f64| gap[0] + (gap[1] - gap[0]) * t;
                            kept.push((open.run, open.t.map(at)));
                        }
                    }
                    pieces = kept;
                }
                for (path, gap) in pieces {
                    out.push(PickedJoint { parts: [i, j], joint: FoundJoint { path, gap, ..joint.clone() } });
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
