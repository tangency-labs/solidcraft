//! A butt weld on a flush seam with no groove where one part stands on end: a flush outside corner
//! (a wall on a plate's edge, a lid let in flush), or two plates face to face. The groove reader
//! takes plates side by side only and refuses these (B47-7, B50-6, B30-8, B37-17), though the edge
//! weld on the same seam builds: the seam gets the flat mark of a joint with no groove (Q98), or
//! the convex or blended face asked.

use solidcraft_kernel::Body;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::extrude_planar_regions;

use super::{
    BuiltWeld, DEFAULT_REACH_MM, FoundJoint, GAP_SLACK, JointKind, MARK_HEIGHT, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, bevels, cross,
    dot, find_joints, joints_between, picked, run_length, to_segment, told, touching, vadd, vscale, vsub, vunit, wants_passes,
};
use crate::weld::{BACKING_ROOTS, FLARE_GROOVES, WeldSettings};
use crate::weld_groove::Seam;
use crate::weld_mitre::{mark_width, thickness};

/// Whether the first of a fillet's picks is an edge on touching flush seam `flush`, `off` it and off
/// the nearest inside corner: the seam clicked, not that corner under the sheet, however thin.
pub(super) fn clicked(flush: &FoundJoint, picks: &[Picked], off: [f64; 2]) -> bool {
    picks.first().is_some_and(|p| p.edge) && touching(flush) && off[0] <= TOUCH && off[1] > TOUCH
}

fn touching(j: &FoundJoint) -> bool {
    j.gap.iter().all(|g| g.abs() <= GAP_SLACK)
}

/// The butt weld `s` where all its picks lie on such seams; `None` for any other.
pub(super) fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    if s.add_fillet || FLARE_GROOVES.contains(&s.groove.as_str()) || BACKING_ROOTS.contains(&s.root.as_str()) {
        return None;
    }
    let (pair, seams, order) = joints_between(s, parts, Some(JointKind::Flush), "a butt weld needs two plates").ok()?;
    let joints = find_joints(pair, DEFAULT_REACH_MM).ok()?;
    let mut picks = picked(s, "groove", parts).ok()?;
    picks.extend(picked(s, "area", parts).ok()?);
    // (a flush face, or an edge of one no farther from the seam than a joint is looked for)
    let on = |p: &Picked, j: &FoundJoint| {
        let flush = |f: usize| j.faces.iter().any(|t| order.get(t.part) == Some(&p.part) && t.face == f);
        if !p.edge {
            return flush(p.index);
        }
        let faces = parts[p.part].1.topology().edge_face_pair(p.index);
        faces.is_some_and(|faces| faces.iter().any(|&f| flush(f as usize))) && p.at.is_some_and(|q| to_segment(q, j.path) <= DEFAULT_REACH_MM)
    };
    let here = picks.iter().all(|p| seams.iter().any(|j| on(p, j)))
        && seams.iter().all(|j| j.arc.is_none() && touching(j) && (told::edge_joint(pair, j, &joints) || told::flat_mitre(pair, j)) && !cut(pair, j));
    here.then(|| laid(s, pair, &seams))
}

/// Whether a part of `pair` is bevelled within its own thickness of seam `j`: a groove, open on
/// another side, which no mark on this one welds.
fn cut(pair: [&Body; 2], j: &FoundJoint) -> bool {
    let Some(t) = thin(pair, j) else { return false };
    let middle = vscale(vadd(j.path[0], j.path[1]), 0.5);
    pair.iter().any(|body| {
        let bevels = bevels(body);
        !bevels.is_empty()
            && body
                .edge_faces_and_points()
                .iter()
                .filter(|(fs, _)| fs.iter().any(|&f| bevels.contains(&(f as usize))))
                .any(|(_, pts)| pts.windows(2).any(|w| to_segment(middle, [[w[0].x, w[0].y, w[0].z], [w[1].x, w[1].y, w[1].z]]) <= t + TOUCH))
    })
}

/// The direction across seam `j`, in its flush faces.
fn across(j: &FoundJoint) -> Option<[f64; 3]> {
    Some(cross(j.air, vunit(vsub(j.path[1], j.path[0]))?))
}

/// How far the nearer flush face reaches from seam `j`.
fn room(pair: [&Body; 2], j: &FoundJoint) -> Option<f64> {
    let x = across(j)?;
    let reach = |k: usize| {
        let f = j.faces[k];
        let ends = pair[f.part].face_boundary_ends(&[f.face], x.into()).ok()??;
        Some(ends.map(|v| dot(vsub(v.into(), j.path[0]), x).abs()).into_iter().fold(0.0, f64::max))
    };
    Some(reach(0)?.min(reach(1)?))
}

/// The thickness of the thinner sheet at seam `j`: a part's from its flush face to its back, or, of
/// a part standing on end, how wide that face is.
fn thin(pair: [&Body; 2], j: &FoundJoint) -> Option<f64> {
    let deep = j.faces.iter().filter_map(|f| thickness(pair[f.part], &[f.face])).fold(f64::INFINITY, f64::min);
    Some(deep.min(room(pair, j)?))
}

fn laid(s: &WeldSettings, pair: [&Body; 2], seams: &[FoundJoint]) -> Result<BuiltWeld> {
    const NO_BACK: &str = "behind this flush seam the parts meet in an inside corner or face to face: weld an inside corner with a fillet";
    if s.side == "other" && !s.both_sides {
        return Err(WeldBuildRefusal::WrongJoint(NO_BACK));
    }
    if s.face == "concave" && !s.blend_toes {
        return Err(WeldBuildRefusal::WrongJoint(touching::NO_HOLLOW));
    }
    let mut built = BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::NoHollow { why: touching::NO_HOLLOW }] };
    for j in seams {
        let (Some(x), Some(t), Some(room)) = (across(j), thin(pair, j), room(pair, j)) else {
            return Err(WeldBuildRefusal::Picks("the flush seam between the two parts cannot be read"));
        };
        let frame = Plane { origin: Vec3::from(j.path[0]), x: Vec3::from(x), y: Vec3::from(j.air) };
        let region = Region2 { outer: section(s, t, room, &mut built.notices), holes: Vec::new() };
        built.bodies.push(extrude_planar_regions(&frame, &[region], 0.0, run_length(j.path))?);
    }
    if wants_passes(s) {
        built.notices.push(WeldNotice::PassesNotShown);
    }
    if s.both_sides {
        built.notices.push(WeldNotice::OtherSideNotBuilt { why: NO_BACK.to_owned() });
    }
    if s.penetration == "partial" {
        built.notices.push(WeldNotice::PenetrationNotDrawn);
    }
    if !s.both_sides && matches!(s.root.as_str(), "melt_through" | "backing_run") {
        built.notices.push(WeldNotice::Curved(format!("The root is kept with the weld but not drawn: {NO_BACK}.")));
    }
    Ok(built)
}

/// The bead's section on the flush faces (y 0), the seam at its origin, between sheets the thinner
/// `t` thick whose faces reach `room` from it: a mitre's faces, with their defaults, on a level seam.
fn section(s: &WeldSettings, t: f64, room: f64, notices: &mut Vec<WeldNotice>) -> Loop2 {
    let at = |x: f64, y: f64| Vec2::new(x, y);
    if s.blend_toes || s.face == "convex" {
        let seam = Seam { at: at(0.0, 0.0), normal: at(0.0, 1.0), thickness: t, step: 0.0 };
        if let Some(raised) = touching::face(s, &seam, [room; 2], None, notices) {
            return raised.outer;
        }
    }
    let half = mark_width(t) / 2.0;
    Loop2::polygon(&[at(-half, 0.0), at(half, 0.0), at(half, MARK_HEIGHT), at(-half, MARK_HEIGHT)])
}
