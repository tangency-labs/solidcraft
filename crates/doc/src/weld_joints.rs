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
//! # Not covered
//!
//! shortcut: curved faces and curved edges are not searched (tubes, pipes, bent sheet); upgrade
//! with the curved-joint work on axial sections (T49).

use solidcore_record::Vec3;
use solidcore_record::brep::Curve;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, Result};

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
    pub part: usize,
    pub face: usize,
}

/// A place between two parts where a weld can run.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundJoint {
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
}

/// The joints between `parts[0]` and `parts[1]`, as placed, no farther apart than `reach` mm.
/// Inside corners first (part 0's edges, then part 1's), then flush joints, each in edge order.
///
/// # Errors
/// The kernel's failure reading a face or an edge.
pub fn find_joints(parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    let mut found = Vec::new();
    if !(reach.is_finite() && reach >= 0.0) {
        return Ok(found);
    }
    for x in 0..2 {
        inside_corners(parts, x, reach, &mut found)?;
    }
    flush(parts, reach, &mut found)?;
    Ok(found)
}

/// Inside corners where an edge of `parts[x]` lies on a face of the other part.
fn inside_corners(parts: [&Body; 2], x: usize, reach: f64, found: &mut Vec<FoundJoint>) -> Result<()> {
    let (xb, yb) = (parts[x], parts[1 - x]);
    let tol = tolerance(parts);
    let faces: Vec<_> = (0..yb.record().faces.len()).filter_map(|f| plane(yb, f).map(|p| (f, p))).collect();
    for e in 0..xb.record().edges.len() {
        let Some((p0, p1)) = segment(xb, e) else { continue };
        let [fa, fb] = edge_faces(xb, e)[..] else { continue };
        let (Some(pa), Some(pb)) = (plane(xb, fa), plane(xb, fb)) else { continue };
        for &(f, (o, n)) in &faces {
            let gap = [(p0 - o).dot(n), (p1 - o).dot(n)];
            if gap.iter().any(|g| g.abs() > reach) {
                continue;
            }
            // The face beside the edge that faces `f` most lies against it; the other rises.
            let ((fc, nc), (fr, nr)) = if pa.1.dot(n) <= pb.1.dot(n) { ((fa, pa.1), (fb, pb.1)) } else { ((fb, pb.1), (fa, pa.1)) };
            if nc.dot(n) >= 0.0 || nr.dot(n) <= nc.dot(n) {
                continue;
            }
            // An edge the kernel gives no inward direction for (a seam) is no joint's edge.
            let (Ok(rise), Ok(into_c)) = (xb.edge_inward(e, fr), xb.edge_inward(e, fc)) else { continue };
            let rise = Vec3::from(rise);
            // Convex at the edge (the rising face turns away from the other part's material side)
            // and rising off `f`, so the corner between `fr` and `f` is open air.
            if rise.dot(nc) >= 0.0 || rise.dot(n) <= 0.0 {
                continue;
            }
            // Off the edge on the air side `f` must go on, or there is no corner to fill.
            let away = -Vec3::from(into_c);
            for [t0, t1] in runs_on_face(yb, f, (o, n), (p0, p1), tol)? {
                let (q0, q1) = (p0.lerp(p1, t0), p0.lerp(p1, t1));
                let mid = q0.lerp(q1, 0.5);
                let probe = mid - n * (mid - o).dot(n) + away * (10.0 * tol);
                if yb.point_lies_on_face(f, probe, tol)?.is_none() {
                    continue;
                }
                found.push(FoundJoint {
                    kind: JointKind::InsideCorner,
                    faces: [PartFace { part: 1 - x, face: f }, PartFace { part: x, face: fr }],
                    edge: (x, e),
                    path: [q0.into(), q1.into()],
                    gap: [(q0 - o).dot(n), (q1 - o).dot(n)],
                });
            }
        }
    }
    Ok(())
}

/// Flush joints: an edge of each part side by side, a face beside each facing the other and the
/// other faces beside them pointing the same way.
fn flush(parts: [&Body; 2], reach: f64, found: &mut Vec<FoundJoint>) -> Result<()> {
    let [a, b] = parts;
    let tol = tolerance(parts);
    let sides = |body: &Body, e: usize| -> Option<((Vec3, Vec3), [(usize, (Vec3, Vec3)); 2])> {
        let seg = segment(body, e)?;
        let [f0, f1] = edge_faces(body, e)[..] else { return None };
        Some((seg, [(f0, plane(body, f0)?), (f1, plane(body, f1)?)]))
    };
    let b_edges: Vec<_> = (0..b.record().edges.len()).filter_map(|e| sides(b, e)).collect();
    for ea in 0..a.record().edges.len() {
        let Some(((p0, p1), fa)) = sides(a, ea) else { continue };
        let along = p1 - p0;
        let length = along.len();
        if length <= tol {
            continue;
        }
        let dir = along / length;
        for &((q0, q1), fb) in &b_edges {
            if off_line(q0, p0, dir) > reach || off_line(q1, p0, dir) > reach {
                continue;
            }
            let (s0, s1) = ((q0 - p0).dot(dir), (q1 - p0).dot(dir));
            let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(length));
            if hi - lo <= tol {
                continue;
            }
            for (sa, ta) in [(fa[0], fa[1]), (fa[1], fa[0])] {
                for (sb, tb) in [(fb[0], fb[1]), (fb[1], fb[0])] {
                    let (so, sn) = sa.1;
                    if sn.dot(sb.1.1) >= 0.0 || ta.1.1.dot(tb.1.1) <= 0.0 {
                        continue;
                    }
                    let gap_at = |s: f64| {
                        let t = if (s1 - s0).abs() > tol { (s - s0) / (s1 - s0) } else { 0.0 };
                        (q0.lerp(q1, t) - so).dot(sn)
                    };
                    let gap = [gap_at(lo), gap_at(hi)];
                    if gap.iter().any(|g| g.abs() > reach) {
                        continue;
                    }
                    found.push(FoundJoint {
                        kind: JointKind::Flush,
                        faces: [PartFace { part: 0, face: ta.0 }, PartFace { part: 1, face: tb.0 }],
                        edge: (0, ea),
                        path: [(p0 + dir * lo).into(), (p0 + dir * hi).into()],
                        gap,
                    });
                }
            }
        }
    }
    Ok(())
}

/// The intervals of `t` in [0, 1] where `p0 + t (p1 - p0)`, moved onto face `f`'s plane, lies on
/// face `f`: cut where the segment crosses the face's edges, each piece tested at its middle.
// shortcut: the face's curved edges are crossed as the kernel's polylines (chord 1e-3 of the part); exact for straight-edged faces.
fn runs_on_face(body: &Body, f: usize, (o, n): (Vec3, Vec3), (p0, p1): (Vec3, Vec3), tol: f64) -> Result<Vec<[f64; 2]>> {
    let flat = |p: Vec3| p - n * (p - o).dot(n);
    let (a, b) = (flat(p0), flat(p1));
    let d = b - a;
    let mut cuts = vec![0.0, 1.0];
    for line in body.face_edge_polylines(f) {
        for w in line.windows(2) {
            let (c, e) = (flat(w[0]), flat(w[1]) - flat(w[0]));
            // a + t d = c + s e within the plane: solve with the plane's normal.
            let den = d.cross(e).dot(n);
            if den.abs() <= f64::EPSILON * d.len() * e.len() {
                continue;
            }
            let (t, s) = ((c - a).cross(e).dot(n) / den, (c - a).cross(d).dot(n) / den);
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s) {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let mut runs: Vec<[f64; 2]> = Vec::new();
    for w in cuts.windows(2) {
        let [t0, t1] = [w[0], w[1]];
        if (t1 - t0) * d.len() <= tol || body.point_lies_on_face(f, a.lerp(b, 0.5 * (t0 + t1)), tol)?.is_none() {
            continue;
        }
        match runs.last_mut() {
            Some(last) if (last[1] - t0).abs() * d.len() <= tol => last[1] = t1,
            _ => runs.push([t0, t1]),
        }
    }
    Ok(runs)
}

/// The tolerance points are tested at: the coarser of the two parts' own.
fn tolerance(parts: [&Body; 2]) -> f64 {
    parts[0].planar_edges_tolerance().max(parts[1].planar_edges_tolerance())
}

/// Record face `f`'s plane as a point and its outward unit normal; `None` when not planar.
fn plane(body: &Body, f: usize) -> Option<(Vec3, Vec3)> {
    let p = body.planar_face(f)?;
    Some((p.origin, p.x.cross(p.y).normalized()?))
}

/// Record edge `e`'s ends when it is a straight line between two vertices.
fn segment(body: &Body, e: usize) -> Option<(Vec3, Vec3)> {
    let rec = body.record();
    let edge = rec.edges.get(e)?;
    if !matches!(edge.curve, Curve::Line { .. }) || edge.vertices[0] == edge.vertices[1] {
        return None;
    }
    let point = |v: u32| rec.vertices.get(v as usize).map(|v| Vec3::from(v.point));
    Some((point(edge.vertices[0])?, point(edge.vertices[1])?))
}

/// The faces that use record edge `e`.
fn edge_faces(body: &Body, e: usize) -> Vec<usize> {
    body.record().edges.get(e).map_or(Vec::new(), |e| e.uses.iter().map(|u| u.face as usize).collect())
}

/// The distance from `p` to the line through `origin` along the unit `dir`.
fn off_line(p: Vec3, origin: Vec3, dir: Vec3) -> f64 {
    let v = p - origin;
    (v - dir * v.dot(dir)).len()
}

#[cfg(test)]
#[path = "weld_joints_tests.rs"]
mod tests;
