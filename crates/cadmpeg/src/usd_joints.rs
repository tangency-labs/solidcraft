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

use crate::{ExchangeError, Format, decode, usd_names};

/// A number a joint value saves for a run or a simulator (`joint.dynamics`, `joint.limits`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JointSetting {
    /// N·m·s/rad or N·s/m.
    Damping,
    /// N·m or N.
    Friction,
    /// kg·m² or kg.
    Armature,
    /// N·m or N.
    EffortLimit,
    /// rad/s or m/s.
    SpeedLimit,
    /// N·m/rad or N/m.
    DriveStiffness,
    /// N·m·s/rad or N·s/m.
    DriveDamping,
    /// rad or m.
    DriveTarget,
    /// rad or mm.
    LowerLimit,
    /// rad or mm.
    UpperLimit,
}

/// One value a file holds of a joint.
#[derive(Clone, Debug, PartialEq)]
pub struct FileValue {
    pub setting: JointSetting,
    /// The attribute of the joint's prim that holds it.
    pub attribute: String,
    /// In the design's unit ([`JointSetting`]), whatever unit the file has it in.
    pub value: f64,
}

/// One side of a joint in a file.
#[derive(Clone, Debug, PartialEq)]
pub struct FileSide {
    /// The placed part's name; `None` for the world.
    pub part: Option<String>,
    /// The joint's frame on it, in the world, its z the joint's axis (mm).
    pub frame: Mat,
}

/// A joint as a file holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct FileJoint {
    /// Its name: the design's in the model an export writes, the prim's in a file read.
    pub name: String,
    /// `None` for a motion the design's joints do not have.
    pub kind: Option<JointKind>,
    /// Side A (`physics:body0`) and side B (`physics:body1`). A positive value moves B against A.
    pub sides: [Option<FileSide>; 2],
    pub values: Vec<FileValue>,
}

/// A joint an export wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenJoint {
    /// The design's joint.
    pub joint: u64,
    /// The joint whose range its limits come from through a motion link, when it saves none.
    pub limits_from: Option<u64>,
    pub file: FileJoint,
}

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

/// The values a joint of `kind` with the solver settings `settings` holds. Only a revolute joint
/// and a slider hold any in OpenUSD.
pub(crate) fn values_of<'a>(kind: &DesignKind, settings: impl IntoIterator<Item = &'a SolverSettings>) -> Vec<FileValue> {
    let turns = match kind_of(kind) {
        Some(JointKind::Revolute) => true,
        Some(JointKind::Slider) => false,
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut add = |setting, attribute: String, value: f64| out.push(FileValue { setting, attribute, value });
    for (name, value) in settings.into_iter().flat_map(|s| &s.values) {
        if let (Some((setting, scale)), SolverValue::Real { value, .. }) = (setting_of(name, turns), value) {
            add(setting, name.clone(), value.get() / scale);
        }
    }
    let DesignKind::Motion { limits, drives, .. } = kind else { return out };
    for limit in limits {
        // A rotation in radians, a translation in mm: as the design saves them.
        let (min, max) = match limit {
            AxisLimits::Rotation { limits: Some(b), .. } if turns => (literal(&b.min, |v| v.get()), literal(&b.max, |v| v.get())),
            AxisLimits::Translation { limits: Some(b), .. } if !turns => (literal(&b.min, |v| v.get()), literal(&b.max, |v| v.get())),
            _ => continue,
        };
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

/// The number of a bound given as one.
fn literal<Q>(bound: &Option<Dimension<Q>>, value: impl Fn(&Q) -> f64) -> Option<f64> {
    match bound {
        Some(Dimension::Literal(v)) => Some(value(v)),
        _ => None,
    }
}

/// What an OpenUSD physics export holds of `j`'s saved settings, without writing one: worked out
/// by the functions the export builds the joint with.
pub fn usd_joint_values(j: &Joint) -> Vec<FileValue> {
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

/// The joints an OpenUSD file (`file` is its name) holds, in the file's order. Panics inside
/// cadmpeg become errors.
pub fn read_usd_joints(bytes: &[u8], file: &str, max_bytes: u64) -> Result<Vec<FileJoint>, ExchangeError> {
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

/// The joint of `read` each of `written` became, `None` for one the file does not hold: the first
/// not taken of its kind whose prim is named for it, as the writer names prims in order.
pub fn match_joints(written: &[WrittenJoint], read: Vec<FileJoint>) -> Vec<Option<FileJoint>> {
    let mut left: Vec<Option<FileJoint>> = read.into_iter().map(Some).collect();
    written
        .iter()
        .map(|w| {
            left.iter_mut()
                .find(|r| r.as_ref().is_some_and(|r| r.kind == w.file.kind && usd_names::made_for(&r.name, &w.file.name)))
                .and_then(Option::take)
        })
        .collect()
}
