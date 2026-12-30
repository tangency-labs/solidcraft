//! What a run of `motion.simulate` made of the joints' saved settings, for the breakdown in its
//! reply (`joint_settings.rs`): read off the model the solver was given and what the run warned
//! about, not off the parameters.

use solidcraft_doc::joints::{Joint, JointKind};
use solidcraft_dynamics::{Coord, Force, Model};
use solidcraft_io::{JointSetting, usd_joint_values};

use super::Mapping;
use super::inputs::Inputs;
use crate::Session;
use crate::cmd::joint_settings::{Consumer, Fate, report};
use crate::schema::joint_settings::{FileState, JointSettingsReport, JointState, SettingRole, SettingSource, SettingsOf, ValueInput};

struct InRun<'a> {
    model: &'a Model,
    map: &'a Mapping,
    inputs: &'a Inputs,
}

impl InRun<'_> {
    /// Value `index` of `j` in the solver, when the joint is simulated.
    fn coord(&self, j: &Joint, index: usize) -> Option<Coord> {
        self.map.joints.iter().position(|(id, _)| *id == j.id).map(|slot| Coord::new(slot, index))
    }

    fn moving(&self, occurrence: u64) -> bool {
        self.map.group_of.get(&occurrence).is_some_and(|g| self.map.bodies.contains_key(g))
    }
}

/// A saved setting the run has no use for: whether an OpenUSD export would hold it. One of a
/// suppressed joint is in neither.
fn unused(j: &Joint, index: usize, setting: JointSetting) -> SettingRole {
    let exported = !j.suppressed && usd_joint_values(j).iter().any(|v| v.index == index && v.setting == setting);
    if exported { SettingRole::ExportOnly } else { SettingRole::NotUsed }
}

impl Consumer for InRun<'_> {
    fn of(&self) -> SettingsOf {
        SettingsOf::Run
    }

    fn file(&self) -> Option<FileState> {
        None
    }

    fn collision(&self) -> SettingRole {
        SettingRole::ExportOnly
    }

    fn state(&self, j: &Joint) -> Result<JointState, String> {
        if self.coord(j, 0).is_some() {
            return Ok(JointState::Simulated);
        }
        let group = |occurrence: u64| self.map.group_of.get(&occurrence);
        Err(if j.suppressed {
            "it is suppressed"
        } else if group(j.a.occurrence) == group(j.b.occurrence) {
            "both its sides are in one rigid group"
        } else {
            "both its sides are fixed"
        }
        .to_string())
    }

    fn fixed(&self, occurrence: u64) -> bool {
        !self.moving(occurrence)
    }

    fn merged(&self, occurrence: u64) -> Vec<u64> {
        let Some(group) = self.map.group_of.get(&occurrence) else { return Vec::new() };
        self.map.group_of.iter().filter(|(o, g)| *g == group && **o != occurrence).map(|(o, _)| *o).collect()
    }

    fn inputs(&self, j: &Joint, index: usize) -> Vec<ValueInput> {
        let Some(at) = self.coord(j, index) else { return Vec::new() };
        let mut out = Vec::new();
        let mut add = |acts: bool, what: ValueInput| {
            if acts {
                out.push(what);
            }
        };
        add(self.model.drives.iter().any(|d| d.at == at), ValueInput::ImposedMotion);
        add(self.model.forces.iter().any(|f| matches!(f, Force::Motor { at: on, .. } if *on == at)), ValueInput::Motor);
        // The damping of `joint.dynamics` is a joint spring of no stiffness to the solver.
        let springs = self.model.forces.iter().filter(|f| matches!(f, Force::JointSpring { at: on, .. } if *on == at)).count();
        add(springs > usize::from(self.inputs.damped.contains(&(j.id, index))), ValueInput::JointSpring);
        add(self.map.link_followers.contains(&(j.id, index)), ValueInput::MotionLink);
        out
    }

    fn fate(&self, j: &Joint, index: usize, setting: JointSetting, saved: Option<f64>) -> Option<Fate> {
        let saved = saved?;
        let acts = |source, note: Option<String>| Fate { role: SettingRole::Applied, effective: Some(saved), source, note, attributes: Vec::new() };
        let idle = |note: Option<&str>| Fate::idle(setting, unused(j, index, setting), note.map(str::to_string));
        let warned = |note: &str| Fate::idle(setting, SettingRole::WarningOnly, note.to_string());
        let Some(at) = self.coord(j, index) else { return Some(idle(None)) };
        let on = (j.id, index);
        Some(match setting {
            JointSetting::Damping if self.inputs.damped.contains(&on) => acts(SettingSource::JointDynamics, None),
            JointSetting::Damping if self.inputs.not_damped.contains(&on) => warned("the run cannot damp this value"),
            JointSetting::Damping if saved > 0.0 => idle(Some("`use_joint_dynamics: true` applies it")),
            JointSetting::Friction if self.inputs.friction_left_out.contains(&on) => warned("the run has no joint friction"),
            JointSetting::Friction => idle(Some("the run has no joint friction")),
            JointSetting::EffortLimit | JointSetting::SpeedLimit if self.model.drives.iter().any(|d| d.at == at) => {
                warned("the run warns when the imposed motion takes more, and does not hold it back")
            }
            JointSetting::EffortLimit | JointSetting::SpeedLimit => idle(Some("only an imposed motion is compared with it")),
            JointSetting::LowerLimit | JointSetting::UpperLimit => {
                if self.model.stops.iter().any(|s| s.at == at) {
                    acts(SettingSource::JointLimits, Some("a rigid stop".to_string()))
                } else if self.model.forces.iter().any(|f| matches!(f, Force::EndStop { at: on, .. } if *on == at)) {
                    acts(SettingSource::JointLimits, Some("a compliant end-stop".to_string()))
                } else if j.kind == JointKind::Ball {
                    warned("the limits of a ball joint are not simulated")
                } else {
                    idle(None)
                }
            }
            JointSetting::DriveStiffness | JointSetting::DriveDamping | JointSetting::DriveTarget => {
                idle(Some("the run has no position drive: `drives` and `forces` say what moves the joints"))
            }
            JointSetting::Damping | JointSetting::Armature => idle(None),
        })
    }
}

/// The breakdown for a run of `model` with `inputs`.
pub(super) fn of_run(s: &Session, model: &Model, map: &Mapping, inputs: &Inputs) -> JointSettingsReport {
    report(&super::run_document(s), &s.model.state(), &InRun { model, map, inputs })
}
