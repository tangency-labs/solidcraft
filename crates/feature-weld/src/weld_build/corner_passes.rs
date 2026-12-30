//! A fillet's passes where its straight runs meet in an inside corner (three plates, W432): the bead is
//! one body there, with no one section along it. Each run is laid in its own passes and stops against
//! the runs laid before it, as it is welded.

use cad_values::{Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, affine, extrude_planar_regions, plane_section_regions};

use super::{
    End, INSIDE_SHARE, OFF_JOINT, PassJoint, Result, TOUCH, WeldNotice, boxes_beyond, boxes_cross, crossings_joined, end_shapes, fillet_faces,
    fillet_joints, fillet_size, joint_faces, keep_of_bead, out_of_parts, passes_at, picked, quick_fillet, row_of,
};
use crate::weld::WeldSettings;
use crate::weld_passes::Section;

/// The passes of `bead`, one body whose straight runs along `joints` turn round outside corners, with no one section all along
/// (W964: two heels of a bent sheet past one pass, and its two ends within one): each run's own stretch is cut out along its
/// joint and laid in its passes; a run of one pass, and what turns the corners, stays whole. `leg`: the fillet's larger one.
/// `None` where no run is laid in passes, or the pieces are not the bead.
pub(super) fn round_corners(
    s: &WeldSettings,
    joints: &[PassJoint],
    bead: &Body,
    leg: f64,
    notices: &mut Vec<WeldNotice>,
) -> Result<Option<Vec<Body>>> {
    let straight: Vec<&PassJoint> = joints.iter().filter(|joint| joint.ring.is_none()).collect();
    if straight.len() < 2 {
        return Ok(None);
    }
    let mut told = notices.clone();
    let (mut pieces, mut rest) = (Vec::new(), Some(bead.clone()));
    for joint in straight {
        let Some((run, left)) = rest.as_ref().and_then(|rest| stretch(joint, rest)) else { continue };
        let made = passes_at(s, &joint.frame, &|frame| Section::straight(&run, frame), Some(leg), Some(joint.root), &mut told)?;
        if let Some(passes) = made.filter(|passes| !passes.is_empty()) {
            pieces.extend(passes);
            rest = left;
        }
    }
    if pieces.is_empty() {
        return Ok(None);
    }
    if let Some(rest) = rest {
        match rest.lumps() {
            Ok(lumps) if !lumps.is_empty() => pieces.extend(lumps),
            _ => pieces.push(rest),
        }
    }
    let volume = |bodies: &[Body]| bodies.iter().map(|b| b.volume_at(1e-9)).sum::<Option<f64>>();
    let (Some(want), Some(got)) = (volume(std::slice::from_ref(bead)), volume(&pieces)) else { return Ok(None) };
    if (got - want).abs() > INSIDE_SHARE * want {
        return Ok(None);
    }
    *notices = told;
    Ok(Some(pieces))
}

/// What of `bead` lies along `joint` in the section it has at the joint's root, and what is left of the bead without it.
/// `None` where the bead has no section there, or the kernel refuses a cut.
fn stretch(joint: &PassJoint, bead: &Body) -> Option<(Body, Option<Body>)> {
    let plane = Plane { origin: Vec3::from(joint.root), ..joint.frame };
    let margin = OFF_JOINT + 0.1;
    let at_root = |region: &Region2| {
        [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]
            .into_iter()
            .all(|way| affine::region_extent_along(region, way, 1e-9).is_some_and(|(lo, hi)| lo <= margin && hi >= -margin))
    };
    let region = plane_section_regions(bead, &plane, 1e-6).ok()?.into_iter().find(at_root)?;
    // (the root's level is one of the bead's: no part of it is farther off than its box is long)
    let b = bead.exact_bounds().ok()?;
    let far = cad_geom::space_points::sides(b.min, b.max) + 1.0;
    let along = extrude_planar_regions(&plane, &[region], -far, far).ok()?;
    let run = solidcraft_kernel::boolean(bead, &along, BoolOp::Intersect).ok()??;
    Some((run, solidcraft_kernel::boolean(bead, &along, BoolOp::Cut).ok()?))
}

/// The passes of `made`, the whole of the fillet `s`, whose larger leg is `leg`: one bead, or one for each run.
/// `None` where its joints
/// are not all straight runs that cross each other in inside corners or stand apart, and where the runs
/// together are not the bead.
pub(super) fn laid(s: &WeldSettings, parts: &[(&str, &Body)], made: &[Body], leg: f64, notices: &mut Vec<WeldNotice>) -> Result<Option<Vec<Body>>> {
    let one_side = !s.both_sides && !s.all_around && s.side != "other";
    if !one_side || s.blend_toes || s.size.contains_key("s") || end_shapes(s) != [End::Square; 2] || row_of(s, 0.0, false).is_some() {
        return Ok(None);
    }
    let (face, None) = fillet_faces(s) else { return Ok(None) };
    let size = fillet_size(s)?;
    let picks = fillet_joints(&picked(s, "line", parts)?, parts).0;
    if picks.len() < 2 {
        return Ok(None);
    }
    let mut runs: Vec<(PassJoint, Vec<Body>)> = Vec::with_capacity(picks.len());
    for pick in &picks {
        let joint = joint_faces(pick, parts).and_then(|(pair, on)| PassJoint::of(pair, on, parts)).filter(|joint| joint.ring.is_none());
        let (Some(joint), Some(run)) = (joint, quick_fillet(pick, parts, size, face, None)) else { return Ok(None) };
        runs.push((joint, out_of_parts(vec![run], parts).0));
    }
    let beads: Vec<&Body> = runs.iter().flat_map(|(_, beads)| beads).collect();
    let mut crossed = false;
    for (i, a) in beads.iter().enumerate() {
        for b in beads.iter().skip(i + 1) {
            if boxes_cross(a, b) {
                crossed = true;
            } else if !boxes_beyond(a, b, TOUCH) {
                // (an outside corner, which the runs alone leave open)
                return Ok(None);
            }
        }
    }
    if !crossed {
        return Ok(None);
    }

    let mut told = notices.clone();
    let mut passes: Vec<Body> = Vec::new();
    let mut before: Vec<&Body> = Vec::new();
    for (joint, beads) in &runs {
        for run in beads {
            let Some(own) = passes_at(s, &joint.frame, &|frame| joint.section(run, frame), Some(leg), Some(joint.root), &mut told)? else {
                if told.contains(&WeldNotice::MoreSideBySide) && !notices.contains(&WeldNotice::MoreSideBySide) {
                    notices.push(WeldNotice::MoreSideBySide);
                }
                return Ok(None);
            };
            for pass in own {
                let mut left = Some(pass.clone());
                for earlier in &before {
                    let Some(whole) = left.take() else { break };
                    left = if boxes_cross(&whole, earlier) {
                        let Ok(cut) = solidcraft_kernel::boolean(&whole, earlier, BoolOp::Cut) else { return Ok(None) };
                        cut
                    } else {
                        Some(whole)
                    };
                }
                keep_of_bead(&pass, left.as_slice());
                passes.extend(left);
            }
        }
        before.extend(beads);
    }
    let volume = |bodies: &[Body]| bodies.iter().map(|b| b.volume_at(1e-9)).sum::<Option<f64>>();
    let whole = crossings_joined(out_of_parts(made.to_vec(), parts).0);
    let (Some(want), Some(got)) = (volume(&whole), volume(&passes)) else { return Ok(None) };
    if (got - want).abs() > INSIDE_SHARE * want {
        return Ok(None);
    }
    *notices = told;
    Ok(Some(passes))
}
