//! What an OpenUSD file holds of the design's joints, as values in the design's own units: read
//! from the model an export writes ([`crate::Exported::joints`]) and from a file that was written
//! ([`read_usd_joints`]), by the same functions, so the two compare value by value
//! ([`match_joints`]).

use std::collections::HashMap;

use cadmpeg_ir::design::construction::{FrameAxis, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{AxisLimits, DriveAxis, JointConnector, JointKind as DesignKind, JointMotion};
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::transform::Transform;
use solidcraft_doc::joints::{Joint, JointKind};
use solidcraft_doc::{IDENTITY, Mat, mat_mul};

use crate::{ExchangeError, FileJoint, FileSide, FileValue, Format, JointSetting, WrittenJoint, decode, usd_names};

/// Which setting the attribute `name` of a joint's solver settings holds, for one that turns
/// (`turns`) or slides, and how many of the model's units (mm, kg, s, rad) one of the design's is.
fn setting_of(name: &str, turns: bool) -> Option<(JointSetting, f64)> {
    let friction = (JointSetting::Friction, if turns { 1e6 } else { 1e3 });
    let armature = (JointSetting::Armature, if turns { 1e6 } else { 1.0 });
    let speed = (JointSetting::SpeedLimit, if turns { 1.0 } else { 1e3 });
    Some(match name {
        "newton:armature" | "physxJoint:armature" => armature,
        "newton:velocityLimit" | "physxJoint:maxJointVelocity" => speed,
        "newton:friction" => friction,
        "newton:damping" => (JointSetting::Damping, if turns { 1e6 } else { 1.0 }),
        _ if name.starts_with("physxJointAxis:") && (name.ends_with(":staticFrictionEffort") || name.ends_with(":dynamicFrictionEffort")) => friction,
        _ => return None,
    })
}

/// The design's kind of a joint's motion.
fn kind_of(kind: &DesignKind) -> Option<JointKind> {
    let DesignKind::Motion { motion, .. } = kind else { return None };
    Some(match motion {
        JointMotion::Rigid => JointKind::Rigid,
        JointMotion::Revolute { .. } => JointKind::Revolute,
        JointMotion::Slider { .. } => JointKind::Slider,
        JointMotion::Cylindrical { .. } => JointKind::Cylindrical,
        JointMotion::Planar { .. } => JointKind::Planar,
        JointMotion::Ball => JointKind::Ball,
        _ => return None,
    })
}

/// The values a joint of `kind` with the solver settings `settings` holds. In OpenUSD a revolute
/// joint and a slider hold them all, and a cylindrical joint the limits of its two values.
pub(crate) fn values_of<'a>(kind: &DesignKind, settings: impl IntoIterator<Item = &'a SolverSettings>) -> Vec<FileValue> {
    let turns = match kind_of(kind) {
        Some(JointKind::Revolute) => true,
        Some(JointKind::Slider) => false,
        Some(JointKind::Cylindrical) => return two_limits(kind),
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut add = |setting, attribute: String, value: f64| out.push(FileValue { index: 0, setting, attribute, value });
    for (name, value) in settings.into_iter().flat_map(|s| &s.values) {
        if let (Some((setting, scale)), SolverValue::Real { value, .. }) = (setting_of(name, turns), value) {
            add(setting, name.clone(), value.get() / scale);
        }
    }
    let DesignKind::Motion { limits, drives, .. } = kind else { return out };
    for limit in limits {
        let Some((_, min, max)) = range(limit).filter(|(rotation, ..)| *rotation == turns) else { continue };
        for (setting, attribute, value) in
            [(JointSetting::LowerLimit, "physics:lowerLimit", min), (JointSetting::UpperLimit, "physics:upperLimit", max)]
        {
            if let Some(value) = value {
                add(setting, attribute.to_owned(), value);
            }
        }
    }
    let axis = if turns { "angular" } else { "linear" };
    // Torques and their gains carry m², forces and positions m.
    let (gain, force, position) = if turns { (1e6, 1e6, 1.0) } else { (1.0, 1e3, 1e3) };
    for d in drives.iter().filter(|d| matches!(d.axis, DriveAxis::Rotation { .. }) == turns) {
        for (setting, name, value) in [
            (JointSetting::DriveStiffness, "stiffness", d.stiffness.map(|v| v.get() / gain)),
            (JointSetting::DriveDamping, "damping", d.damping.map(|v| v.get() / gain)),
            (JointSetting::DriveTarget, "targetPosition", d.target_position.map(|v| v.get() / position)),
            (JointSetting::EffortLimit, "maxForce", d.max_force.map(|v| v.get() / force)),
        ] {
            if let Some(value) = value {
                add(setting, format!("drive:{axis}:physics:{name}"), value);
            }
        }
    }
    out
}

/// The limits of a joint that turns about its axis and slides along it: a joint of OpenUSD with
/// one limit for each direction it is free in.
fn two_limits(kind: &DesignKind) -> Vec<FileValue> {
    let DesignKind::Motion { limits, .. } = kind else { return Vec::new() };
    let mut out = Vec::new();
    for limit in limits {
        let Some((rotation, min, max)) = range(limit) else { continue };
        let axis = match limit {
            AxisLimits::Rotation { axis, .. } | AxisLimits::Translation { axis, .. } => match axis {
                FrameAxis::X => "X",
                FrameAxis::Y => "Y",
                FrameAxis::Z => "Z",
            },
        };
        let (index, free) = if rotation { (0, "rot") } else { (1, "trans") };
        for (setting, name, value) in [(JointSetting::LowerLimit, "low", min), (JointSetting::UpperLimit, "high", max)] {
            if let Some(value) = value {
                out.push(FileValue { index, setting, attribute: format!("limit:{free}{axis}:physics:{name}"), value });
            }
        }
    }
    out
}

/// Whether `limit` is of a turn, and its two ends as the design saves them: a rotation's in
/// radians, a translation's in mm. `None` for one without ends.
fn range(limit: &AxisLimits) -> Option<(bool, Option<f64>, Option<f64>)> {
    match limit {
        AxisLimits::Rotation { limits: Some(b), .. } => Some((true, literal(&b.min, |v| v.get()), literal(&b.max, |v| v.get()))),
        AxisLimits::Translation { limits: Some(b), .. } => Some((false, literal(&b.min, |v| v.get()), literal(&b.max, |v| v.get()))),
        _ => None,
    }
}

/// The number of a bound given as one.
fn literal<Q>(bound: &Option<Dimension<Q>>, value: impl Fn(&Q) -> f64) -> Option<f64> {
    match bound {
        Some(Dimension::Literal(v)) => Some(value(v)),
        _ => None,
    }
}

/// [`crate::usd_joint_values`].
pub(crate) fn usd_joint_values(j: &Joint) -> Vec<FileValue> {
    crate::export_physics::joint_record(0, j, &mut Vec::new()).ok().flatten().map(|(kind, settings)| values_of(&kind, &settings)).unwrap_or_default()
}

/// A CADIR transform as the design has it (column-major).
fn mat(t: &Transform) -> Mat {
    let [r0, r1, r2] = t.affine_rows();
    let column = |c: usize, w: f64| [r0[c], r1[c], r2[c], w];
    [column(0, 0.0), column(1, 0.0), column(2, 0.0), column(3, 1.0)]
}

/// A joint's frame with its z along the motion's `axis` (OpenUSD's `physics:axis` may be any), the
/// others following in order.
fn frame_mat(f: &FrameValue, axis: FrameAxis) -> Mat {
    let column = |v: Vector3, w: f64| [v.x, v.y, v.z, w];
    let (x, y, z) = (Vector3::from(f.x_axis), Vector3::from(f.y_axis), Vector3::from(f.z_axis));
    let (x, y, z) = match axis {
        FrameAxis::X => (y, z, x),
        FrameAxis::Y => (z, x, y),
        FrameAxis::Z => (x, y, z),
    };
    let o = f.origin.get();
    [column(x, 0.0), column(y, 0.0), column(z, 0.0), [o.x, o.y, o.z, 1.0]]
}

/// The side of a joint `connector` puts it on; `None` when it says no frame on a placement.
fn side(connector: &JointConnector, axis: FrameAxis, placed: &HashMap<&OccurrenceId, &Occurrence>) -> Option<FileSide> {
    let JointConnector::Frame(frame) = connector else { return None };
    let local = frame_mat(frame.resolved.as_ref()?, axis);
    let Some(input) = frame.inputs.first() else { return Some(FileSide { part: None, frame: local }) };
    let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) = &input.reference else { return None };
    let Picks::Named(members) = &selection.picks else { return None };
    let Some(PickContext::Occurrence(path)) = members.as_slice().first().and_then(|p| p.context.as_ref()) else { return None };
    let (mut world, mut part) = (IDENTITY, None);
    for step in &path.0 {
        let StepRef::Occurrence(id) = &step.occurrence else { return None };
        let o = placed.get(id)?;
        if let Some(t) = &o.transform {
            world = mat_mul(&world, &mat(t));
        }
        part = Some(o.name.as_deref().unwrap_or(id.as_str()).to_owned());
    }
    Some(FileSide { part, frame: mat_mul(&world, &local) })
}

/// The joints of `ir`, each with its feature's id, in the model's order.
pub(crate) fn joints_of(ir: &CadIr) -> Vec<(FeatureId, FileJoint)> {
    let placed: HashMap<&OccurrenceId, &Occurrence> = ir.model.occurrences.iter().map(|o| (&o.id, o)).collect();
    let mut settings: HashMap<&FeatureId, Vec<&SolverSettings>> = HashMap::new();
    for s in &ir.model.solver_settings {
        if let SolverTarget::Joint { joint } = &s.target.entity {
            settings.entry(joint).or_default().push(s);
        }
    }
    let mut out = Vec::new();
    for f in &ir.design.features {
        let FeatureOperation::Joint(joint) = &f.definition.operation else { continue };
        let axis = match &joint.kind {
            DesignKind::Motion {
                motion:
                    JointMotion::Revolute { axis } | JointMotion::Slider { axis } | JointMotion::Cylindrical { axis } | JointMotion::Planar { axis },
                ..
            } => *axis,
            _ => FrameAxis::Z,
        };
        let [a, b] = &joint.connectors;
        let joint = FileJoint {
            name: f.name.clone().unwrap_or_default(),
            kind: kind_of(&joint.kind),
            sides: [side(a, axis, &placed), side(b, axis, &placed)],
            values: values_of(&joint.kind, settings.get(&f.id).into_iter().flatten().copied()),
        };
        out.push((f.id.clone(), joint));
    }
    out
}

/// [`crate::read_usd_joints`].
pub(crate) fn read_usd_joints(bytes: &[u8], file: &str, max_bytes: u64) -> Result<Vec<FileJoint>, ExchangeError> {
    if bytes.len() as u64 > max_bytes {
        return Err(ExchangeError::TooLarge(format!("{file}: the file is {} bytes, more than the limit of {max_bytes} bytes", bytes.len())));
    }
    let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| e != "usd").unwrap_or_else(|| "usdc".to_owned());
    solidcraft_kernel::guard("cadmpeg USD joints", || {
        Ok(decode::decode(file, &ext, bytes, &[Format::Usd.codec()], max_bytes)
            .map(|(_, decoded)| joints_of(&decoded.into_parts().0).into_iter().map(|(_, j)| j).collect()))
    })
    .unwrap_or_else(|e| Err(ExchangeError::Internal(e.to_string())))
}

/// [`crate::match_joints`].
pub(crate) fn match_joints(written: &[WrittenJoint], read: Vec<FileJoint>) -> Vec<Option<FileJoint>> {
    let mut left: Vec<Option<FileJoint>> = read.into_iter().map(Some).collect();
    let mut found: Vec<Option<FileJoint>> = written.iter().map(|_| None).collect();
    let parts = |j: &FileJoint| {
        let mut parts = j.sides.each_ref().map(|s| s.as_ref().map(|s| s.part.clone()));
        parts.sort();
        parts
    };
    for (same_parts, exact) in [(true, true), (true, false), (false, true), (false, false)] {
        for (w, slot) in written.iter().zip(&mut found).filter(|(_, slot)| slot.is_none()) {
            let named = |r: &FileJoint| if exact { r.name == usd_names::prim_name(&w.file.name) } else { usd_names::made_for(&r.name, &w.file.name) };
            let is = |r: &FileJoint| r.kind == w.file.kind && named(r) && (!same_parts || parts(r) == parts(&w.file));
            *slot = left.iter_mut().find(|r| r.as_ref().is_some_and(is)).and_then(Option::take);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn joint(name: &str, parts: [&str; 2]) -> FileJoint {
        let side = |part: &str| Some(FileSide { part: Some(part.to_owned()), frame: IDENTITY });
        FileJoint { name: name.to_owned(), kind: Some(JointKind::Revolute), sides: parts.map(side), values: Vec::new() }
    }

    fn written(joints: &[(&str, [&str; 2])]) -> Vec<WrittenJoint> {
        let one = |(k, (name, parts)): (usize, &(&str, [&str; 2]))| WrittenJoint {
            joint: k as u64 + 1,
            limits_from: None,
            linked: false,
            file: joint(name, *parts),
        };
        joints.iter().enumerate().map(one).collect()
    }

    fn matched(written: &[WrittenJoint], read: &[(&str, [&str; 2])]) -> Vec<Option<String>> {
        let read = read.iter().map(|(name, parts)| joint(name, *parts)).collect();
        match_joints(written, read).into_iter().map(|j| j.map(|j| j.name)).collect()
    }

    /// A prim belongs to the joint of its own name: with `Arm` gone from the file, `Arm_2` is still
    /// joint `Arm_2`, whether both join the same parts or not. Two joints of one name are told
    /// apart by their number in the writer's order, and by their parts when one of them is gone.
    #[test]
    fn a_prim_is_the_joint_of_its_own_name_before_a_numbered_one() {
        let some = |names: &[Option<&str>]| names.iter().map(|n| n.map(str::to_owned)).collect::<Vec<_>>();
        for second in [["A", "B"], ["B", "C"]] {
            let two = written(&[("Arm", ["A", "B"]), ("Arm_2", second)]);
            assert_eq!(matched(&two, &[("Arm_2", second)]), some(&[None, Some("Arm_2")]));
            assert_eq!(matched(&two, &[("Arm_2", second), ("Arm", ["A", "B"])]), some(&[Some("Arm"), Some("Arm_2")]));
        }
        let twins = written(&[("Arm", ["A", "B"]), ("Arm", ["B", "C"])]);
        assert_eq!(matched(&twins, &[("Arm", ["A", "B"]), ("Arm_1", ["B", "C"])]), some(&[Some("Arm"), Some("Arm_1")]));
        assert_eq!(matched(&twins, &[("Arm_1", ["C", "B"])]), some(&[None, Some("Arm_1")]));
        // Its parts are others now: it is still found by its name.
        assert_eq!(matched(&written(&[("Arm", ["A", "B"])]), &[("Arm", ["A", "D"])]), some(&[Some("Arm")]));
    }
}
