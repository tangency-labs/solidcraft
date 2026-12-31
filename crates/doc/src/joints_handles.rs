//! The instantaneous motion a joint value gives a selected occurrence. Probe the same
//! placement graph and loop solver as a drive, including reversed joints and motion links.
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;

use super::{Analysis, Held, MAX_LOOP_VALUES, Solution, apply_links, build, joint_values, link_chains, solve_as_given};
use crate::{Document, Mat, ModelState, apply_point, apply_vector, mat_inverse, mat_mul};
use cad_values::Vec3;

/// A driveable value, expressed as an axis of the selected occurrence in world coordinates.
#[derive(Clone, Debug)]
pub struct MotionAxis {
    pub joint: u64,
    pub index: usize,
    pub origin: Vec3,
    /// A planar Move ring can turn about the moving joint frame, including when that
    /// frame is on side A. This requires a point-and-axis reach, allowing the planar
    /// translations to follow; a scalar drive still turns about `origin`.
    pub planar_pivot: Option<Vec3>,
    /// Increasing the value moves/turns the selected occurrence along/about this unit axis.
    pub axis: Vec3,
    pub angular: bool,
    /// Selected motion (mm or radians) per native joint-value unit (mm or radians).
    pub scale: f64,
}

/// Independent values on this occurrence's anchored chain, excluding fixed, suppressed,
/// invalid and zero-range motion. Closed loops must admit the probe before an axis is shown.
/// This is a bounded query for an explicit Move operation, not a per-hover rank analysis.
///
/// `path` is the occurrences from the root down to `occurrence`, when it is one of several
/// places its component shows in (an occurrence inside a linked subassembly is the same in
/// every occurrence of that subassembly); empty, the first occurrence of each component above.
pub fn motion_axes(doc: &Document, st: &ModelState, occurrence: u64, path: &[u64]) -> Vec<MotionAxis> {
    let active = doc.active_assembly();
    let doc = active.as_ref();
    // In a design with linked subassemblies the joints as the solver takes them, and what it
    // moves for an occurrence inside a subassembly: the copy a flexible occurrence's joints
    // move, or the subassembly's occurrence. Either moves as the occurrence asked for does.
    let expanded = super::placed::expand(doc, st);
    let (occurrence, _) = super::placed::stand_in(doc, expanded.as_ref(), occurrence, path);
    let carried_sides = if expanded.is_none() { super::carried::assembly(doc, st) } else { None };
    let asm = expanded.as_ref().map(|x| &x.assembly).or(carried_sides.as_ref()).unwrap_or(&doc.assembly);
    let start = expanded.as_ref().map(|x| x.start()).unwrap_or_default();
    let values = joint_values(asm);
    let mut report = Solution::default();
    let held_contents = doc.held_joints(st);
    let built = build(doc, asm, st, &held_contents, &values, &mut report, start);
    let tree = &built.tree;
    if tree.fixed.contains_key(&occurrence) || !tree.parent.contains_key(&occurrence) {
        return Vec::new();
    }
    // A joint left out for an error may be what holds a part of this chain, so the chain moves
    // nothing then. One between other parts says nothing about it (#36275).
    let mut chain = BTreeSet::from([occurrence]);
    for (id, _) in &tree.path(occurrence).1 {
        if let Some(j) = tree.joints.get(id) {
            chain.extend([j.a.occurrence, j.b.occurrence].into_iter().filter(|o| !tree.fixed.contains_key(o)));
        }
    }
    let left_out: BTreeSet<u64> = report.errors.iter().map(|(id, ..)| *id).collect();
    if asm
        .joints
        .iter()
        .chain(&held_contents)
        .any(|j| left_out.contains(&j.id) && (chain.contains(&j.a.occurrence) || chain.contains(&j.b.occurrence)))
    {
        return Vec::new();
    }
    let Some(base) = tree.world(occurrence, &values) else { return Vec::new() };
    let Some(inverse) = mat_inverse(&base) else { return Vec::new() };
    let path: BTreeSet<u64> = tree.path(occurrence).1.iter().map(|(id, _)| *id).collect();
    let linked: BTreeSet<_> = asm.links.iter().map(|l| (l.b, l.ib)).collect();
    let mut variables: Vec<_> = tree
        .path(occurrence)
        .1
        .iter()
        .filter_map(|(id, _)| tree.joints.get(id))
        .flat_map(|j| (0..j.kind.dofs().len()).map(move |i| (j.id, i)))
        .filter(|v| !linked.contains(v))
        .collect();
    variables.extend(link_chains(asm, tree, &path, &linked).1);
    let mut seen = BTreeSet::new();
    variables.retain(|v| seen.insert(*v));
    let reference = tree
        .path(occurrence)
        .1
        .first()
        .and_then(|(id, from_a)| {
            let (j, frames) = (tree.joints.get(id)?, tree.frames.get(id)?);
            let (owner, frame) = if *from_a { (j.b.occurrence, &frames.b) } else { (j.a.occurrence, &frames.a) };
            Some(apply_point(&mat_mul(&tree.world(owner, &values)?, frame), Vec3::ZERO))
        })
        .unwrap_or_else(|| apply_point(&base, Vec3::ZERO));
    let mut out: Vec<MotionAxis> = Vec::new();
    for (id, index) in variables.into_iter().take(MAX_LOOP_VALUES) {
        let Some(joint) = tree.joints.get(&id) else { continue };
        // A parameter expression constrains this value; moving it must not silently erase it.
        if joint.exprs.value(index).is_some() {
            continue;
        }
        let Some(current) = values.get(&id) else { continue };
        let Some(q) = current.get(index).copied() else { continue };
        for requested in [1e-3, -1e-3] {
            let mut probe = values.clone();
            let Some(slot) = probe.get_mut(&id).and_then(|v| v.get_mut(index)) else { break };
            *slot = q + requested;
            if let Some((lo, hi)) = joint.limits_at(current, index) {
                *slot = (*slot).clamp(lo.min(hi), lo.max(hi));
            }
            let step = *slot - q;
            if step.abs() < 1e-10 {
                continue;
            }
            apply_links(asm, &mut probe);
            let next = if built.closing.is_empty() {
                tree.world(occurrence, &probe)
            } else {
                let mut changed = asm.clone();
                for j in &mut changed.joints {
                    if let Some(q) = probe.get(&j.id) {
                        j.values.clone_from(q);
                    }
                }
                let held = Held::from([((id, index), q)]);
                // `changed` is the solver's joints already: they are solved as they are.
                let solved = solve_as_given(doc, &changed, st, &held, Analysis::Placement, start);
                if solved.conflicts.is_empty() && solved.errors.iter().all(|(id, ..)| left_out.contains(id)) {
                    solved.world.get(&occurrence).copied()
                } else {
                    None
                }
            };
            let Some(next) = next else { continue };
            let delta = mat_mul(&next, &inverse);
            if let Some(mut axis) = axis_of(delta, step, reference, id, index) {
                if axis.angular
                    && joint.kind == super::JointKind::Planar
                    && (0..2).all(|i| {
                        !linked.contains(&(id, i))
                            && joint.exprs.value(i).is_none()
                            && joint.limits.get(i).copied().flatten().is_none_or(|(lo, hi)| (hi - lo).abs() > 1e-10)
                    })
                    && let Some((_, from_a)) = tree.path(occurrence).1.iter().find(|(j, _)| *j == id)
                    && let Some(frames) = tree.frames.get(&id)
                {
                    let (owner, frame) = if *from_a { (joint.b.occurrence, &frames.b) } else { (joint.a.occurrence, &frames.a) };
                    axis.planar_pivot = tree.world(owner, &values).map(|world| apply_point(&mat_mul(&world, frame), Vec3::ZERO));
                }
                // Coincident values describe the same visible motion; retain the nearest joint.
                if !out.iter().any(|a| {
                    a.angular == axis.angular
                        && a.axis.dot(axis.axis).abs() > 1.0 - 1e-6
                        && (!a.angular || (a.origin - axis.origin).cross(a.axis).len() < 1e-4)
                }) {
                    out.push(axis);
                }
                break;
            }
        }
    }
    out
}

fn axis_of(delta: Mat, step: f64, reference: Vec3, joint: u64, index: usize) -> Option<MotionAxis> {
    let (x, y, z) = (apply_vector(&delta, Vec3::X), apply_vector(&delta, Vec3::Y), apply_vector(&delta, Vec3::Z));
    let sine = Vec3::new(y.z - z.y, z.x - x.z, x.y - y.x);
    let angle = sine.len().det_atan2(x.x + y.y + z.z - 1.0);
    let translation = apply_point(&delta, Vec3::ZERO);
    let (origin, axis, angular, scale) = if angle > 1e-8 {
        let axis = sine.normalized()? * step.signum();
        let transverse = translation - axis * translation.dot(axis);
        let centre = (transverse + axis.cross(transverse) / (angle * step.signum() * 0.5).det_tan()) * 0.5;
        (centre + axis * reference.dot(axis), axis, true, angle / step.abs())
    } else {
        (reference, (translation / step).normalized()?, false, translation.len() / step.abs())
    };
    (origin.is_finite() && axis.is_finite() && scale.is_finite() && scale > 1e-8).then_some(MotionAxis {
        joint,
        index,
        origin,
        axis,
        angular,
        scale,
        planar_pivot: None,
    })
}
