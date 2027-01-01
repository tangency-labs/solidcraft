//! What became of the joints' saved settings (`joint.dynamics`, `joint.limits`) in a run or in an
//! OpenUSD file, value by value. [`report`] is the one computation: it walks the joints, their
//! sides and settings, and asks a [`Consumer`] (the run, `motion_simulate_settings.rs`, or the
//! exported file, [`InFile`]) what it did with each. It only reads.

use std::collections::{BTreeMap, HashMap, HashSet};

use solidcraft_doc::joints::{self, Joint, JointKind};
use solidcraft_doc::{Document, Mat, ModelState, Occurrence, mat_mul};
use solidcraft_io::{FileJoint, FileSide, FileValue, JointSetting, WrittenJoint};

use crate::cmd::joints::filter::kind_name;
use crate::schema::joint_settings::{
    AttributeReport, FileState, JointReadBack, JointReport, JointSettingsReport, JointState, MotionSense, MovingSide, PositiveMotion, ReadState,
    SettingName, SettingReport, SettingRole, SettingSource, SettingsOf, SideReport, SidesRead, ValueInput, ValueReport,
};

/// The settings of a joint value, in the order they are reported.
const SETTINGS: [JointSetting; 10] = [
    JointSetting::Damping,
    JointSetting::Friction,
    JointSetting::Armature,
    JointSetting::EffortLimit,
    JointSetting::SpeedLimit,
    JointSetting::DriveStiffness,
    JointSetting::DriveDamping,
    JointSetting::DriveTarget,
    JointSetting::LowerLimit,
    JointSetting::UpperLimit,
];
/// Occurrences merged with a side that are named.
const MAX_MERGED: usize = 16;
/// How closely a number read from a file agrees with the one written (OpenUSD's `float` has 24
/// bits), of the larger of the two.
const READ_TOLERANCE: f64 = 1e-6;
/// How closely the frames of a joint read from a file agree with the ones written (`point3f`,
/// `quatf`): its axes, which are of length 1, wherever it is, and its origin in mm for each mm that is
/// from the world's.
const FRAME_TOLERANCE: f64 = 1e-5;

/// What a run or a file made of one setting.
pub(crate) struct Fate {
    pub role: SettingRole,
    /// In the unit the design saves it in.
    pub effective: Option<f64>,
    pub source: SettingSource,
    pub note: Option<String>,
    pub attributes: Vec<AttributeReport>,
}

impl Fate {
    /// A setting that did nothing, for what `note` says.
    pub(crate) fn idle(setting: JointSetting, role: SettingRole, note: impl Into<Option<String>>) -> Fate {
        Fate { role, effective: None, source: own_source(setting), note: note.into(), attributes: Vec::new() }
    }
}

/// What the joints' settings are read by.
pub(crate) trait Consumer {
    fn of(&self) -> SettingsOf;
    fn file(&self) -> Option<FileState>;
    fn collision(&self) -> SettingRole;
    /// Whether `j` is part of it, else why not.
    fn state(&self, j: &Joint) -> Result<JointState, String>;
    /// Whether an occurrence stays put.
    fn fixed(&self, occurrence: u64) -> bool;
    /// The other occurrences that are one body with an occurrence.
    fn merged(&self, occurrence: u64) -> Vec<u64>;
    /// What acts on a value.
    fn inputs(&self, j: &Joint, index: usize) -> Vec<ValueInput>;
    /// What became of a setting; `saved` is the number the design saves (a valid one), if any.
    /// `None` when none is saved and none was worked out for it.
    fn fate(&self, j: &Joint, index: usize, setting: JointSetting, saved: Option<f64>) -> Option<Fate>;
    /// With a file read again: `j` as it holds it.
    fn read_back(&self, _j: &Joint) -> Option<JointReadBack> {
        None
    }
}

fn own_source(setting: JointSetting) -> SettingSource {
    match setting {
        JointSetting::LowerLimit | JointSetting::UpperLimit => SettingSource::JointLimits,
        _ => SettingSource::JointDynamics,
    }
}

fn name(setting: JointSetting) -> SettingName {
    match setting {
        JointSetting::Damping => SettingName::Damping,
        JointSetting::Friction => SettingName::Friction,
        JointSetting::Armature => SettingName::Armature,
        JointSetting::EffortLimit => SettingName::EffortLimit,
        JointSetting::SpeedLimit => SettingName::SpeedLimit,
        JointSetting::DriveStiffness => SettingName::DriveStiffness,
        JointSetting::DriveDamping => SettingName::DriveDamping,
        JointSetting::DriveTarget => SettingName::DriveTarget,
        JointSetting::LowerLimit => SettingName::LowerLimit,
        JointSetting::UpperLimit => SettingName::UpperLimit,
    }
}

/// The number value `index` of `j` saves for `setting`: as it is, and when a joint can hold it.
fn saved(j: &Joint, index: usize, setting: JointSetting) -> (Option<f64>, Option<f64>) {
    if let JointSetting::LowerLimit | JointSetting::UpperLimit = setting {
        let limit = j.limits.get(index).copied().flatten().map(|(lo, hi)| if setting == JointSetting::LowerLimit { lo } else { hi });
        return (limit, limit.filter(|v| v.is_finite()));
    }
    let Some(d) = j.dynamics.get(index).copied().flatten() else { return (None, None) };
    let of = |d: &joints::JointDynamics| match setting {
        JointSetting::Damping => d.damping,
        JointSetting::Friction => d.friction,
        JointSetting::Armature => d.armature,
        JointSetting::EffortLimit => d.effort,
        JointSetting::SpeedLimit => d.velocity,
        JointSetting::DriveStiffness => d.drive.map(|d| d.stiffness),
        JointSetting::DriveDamping => d.drive.map(|d| d.damping),
        JointSetting::DriveTarget => d.drive.map(|d| d.target),
        JointSetting::LowerLimit | JointSetting::UpperLimit => None,
    };
    (of(&d), of(&d.sane()))
}

/// The unit a setting is reported in: as `joint.dynamics` and `joint.limits` take it.
fn unit(setting: JointSetting, angle: bool) -> &'static str {
    match (setting, angle) {
        (JointSetting::Damping | JointSetting::DriveDamping, true) => "N·m·s/rad",
        (JointSetting::Damping | JointSetting::DriveDamping, false) => "N·s/m",
        (JointSetting::Friction | JointSetting::EffortLimit, true) => "N·m",
        (JointSetting::Friction | JointSetting::EffortLimit, false) => "N",
        (JointSetting::Armature, true) => "kg·m²",
        (JointSetting::Armature, false) => "kg",
        (JointSetting::SpeedLimit, true) => "rad/s",
        (JointSetting::SpeedLimit, false) => "m/s",
        (JointSetting::DriveStiffness, true) => "N·m/rad",
        (JointSetting::DriveStiffness, false) => "N/m",
        (JointSetting::DriveTarget, true) => "rad",
        (JointSetting::DriveTarget, false) => "m",
        (JointSetting::LowerLimit | JointSetting::UpperLimit, true) => "deg",
        (JointSetting::LowerLimit | JointSetting::UpperLimit, false) => "mm",
    }
}

/// A setting in its reported unit: a limit of an angle is saved in radians.
fn shown(setting: JointSetting, angle: bool, value: f64) -> f64 {
    if angle && matches!(setting, JointSetting::LowerLimit | JointSetting::UpperLimit) { value.to_degrees() } else { value }
}

/// Where the assembly's occurrences are and what they are called.
struct Places<'a> {
    by_id: HashMap<u64, &'a Occurrence>,
    /// Component → its first occurrence, which stands in for it as a parent.
    first: HashMap<u64, &'a Occurrence>,
    /// Component → how many of its bodies have each collision shape.
    shapes: HashMap<u64, BTreeMap<String, usize>>,
}

impl<'a> Places<'a> {
    fn new(doc: &'a Document, state: &ModelState) -> Places<'a> {
        let (mut by_id, mut first) = (HashMap::new(), HashMap::new());
        for o in &doc.occurrences {
            by_id.insert(o.id, o);
            first.entry(o.component).or_insert(o);
        }
        let mut shapes: HashMap<u64, BTreeMap<String, usize>> = HashMap::new();
        for (body, component) in state.bodies.iter().zip(doc.model_body_components(state)) {
            let shape = format!("{:?}", doc.collision_shape(&body.name)).to_lowercase();
            *shapes.entry(component).or_default().entry(shape).or_default() += 1;
        }
        Places { by_id, first, shapes }
    }

    /// The occurrence names from the top of the assembly down.
    fn path(&self, occurrence: u64) -> String {
        let mut names = Vec::new();
        let mut at = self.by_id.get(&occurrence);
        while let Some(o) = at.filter(|_| names.len() < solidcraft_doc::MAX_PLACEMENT_DEPTH) {
            names.push(o.name.as_str());
            at = (o.parent != 0).then(|| self.first.get(&o.parent)).flatten();
        }
        names.reverse();
        names.join("/")
    }

    fn side(&self, occurrence: u64, by: &dyn Consumer) -> SideReport {
        let merged = if occurrence == 0 { Vec::new() } else { by.merged(occurrence) };
        let component = self.by_id.get(&occurrence).map_or(0, |o| o.component);
        SideReport {
            occurrence,
            path: self.path(occurrence),
            fixed: by.fixed(occurrence),
            merged_with: merged.iter().take(MAX_MERGED).map(|o| self.path(*o)).collect(),
            merged_count: merged.len(),
            collision_shapes: self.shapes.get(&component).cloned().unwrap_or_default(),
        }
    }
}

/// What a growing value `index` of a joint of `kind` moves, its frame on the parent being
/// `parent` in the world.
fn positive(kind: JointKind, index: usize, parent: &Mat, fixed: [bool; 2]) -> Option<PositiveMotion> {
    let moves = match fixed {
        [true, true] => return None,
        [true, false] => MovingSide::Child,
        [false, true] => MovingSide::Parent,
        [false, false] => MovingSide::ChildAgainstParent,
    };
    // `joints::motion`: turns are about the parent frame's z, slides along the axis named.
    let column = match (kind, index) {
        (JointKind::Revolute | JointKind::Slider, 0) | (JointKind::Cylindrical, 0 | 1) | (JointKind::Planar, 2) => 2,
        (JointKind::Planar, 0) => 0,
        (JointKind::Planar, 1) => 1,
        _ => return None,
    };
    let sign = if moves == MovingSide::Parent { -1.0 } else { 1.0 };
    let [x, y, z, _] = parent.get(column).copied()?;
    let [ox, oy, oz, _] = parent[3];
    // Without negative zeros, which JSON would show.
    let axis = [x, y, z].map(|c| c * sign + 0.0);
    let sense = if kind.is_angle(index) { MotionSense::TurnsRightHanded } else { MotionSense::SlidesAlong };
    axis.iter().chain(&[ox, oy, oz]).all(|c| c.is_finite()).then_some(PositiveMotion { moves, sense, axis, origin: [ox, oy, oz] })
}

/// The breakdown of the joints of `doc` (`state` is its model before placing) for `by`.
pub(crate) fn report(doc: &Document, state: &ModelState, by: &dyn Consumer) -> JointSettingsReport {
    let places = Places::new(doc, state);
    let now = joints::joint_values(&doc.assembly);
    let joints = doc
        .assembly
        .joints
        .iter()
        .map(|j| {
            let (parent, child) = (places.side(j.a.occurrence, by), places.side(j.b.occurrence, by));
            let frame = (!j.kind.dofs().is_empty())
                .then(|| joints::resolve_origin(doc, state, &j.a).ok())
                .flatten()
                .map(|a| mat_mul(&joints::occurrence_world(doc, j.a.occurrence), &j.offset_frame_a(a)));
            let fixed = [parent.fixed, child.fixed];
            let values = j
                .kind
                .dofs()
                .iter()
                .enumerate()
                .map(|(index, dof)| {
                    let angle = j.kind.is_angle(index);
                    let at = now.get(&j.id).unwrap_or(&j.values).get(index).copied().unwrap_or(0.0);
                    let (settings, not_saved) = settings(j, index, by);
                    ValueReport {
                        index,
                        name: (*dof).to_string(),
                        value: if angle { at.to_degrees() } else { at },
                        unit: if angle { "deg" } else { "mm" }.to_string(),
                        positive: frame.as_ref().and_then(|f| positive(j.kind, index, f, fixed)),
                        inputs: by.inputs(j, index),
                        settings,
                        not_saved,
                    }
                })
                .collect();
            let (state, reason) = match by.state(j) {
                Ok(state) => (state, None),
                Err(why) => (JointState::LeftOut, Some(why)),
            };
            JointReport {
                joint: j.id,
                name: j.name.clone(),
                kind: kind_name(j.kind),
                state,
                reason,
                parent,
                child,
                values,
                read_back: by.read_back(j),
            }
        })
        .collect();
    JointSettingsReport { of: by.of(), file: by.file(), collision: by.collision(), joints }
}

/// The settings of value `index` of `j`, and the ones it saves nothing for.
fn settings(j: &Joint, index: usize, by: &dyn Consumer) -> (Vec<SettingReport>, Vec<SettingName>) {
    let angle = j.kind.is_angle(index);
    let (mut out, mut not_saved) = (Vec::new(), Vec::new());
    for setting in SETTINGS {
        let (held, valid) = saved(j, index, setting);
        if held.is_none() {
            not_saved.push(name(setting));
        }
        let fate = if held.is_some() && valid.is_none() {
            Some(Fate::idle(setting, SettingRole::Unsupported, "out of the range a joint can hold: ignored".to_string()))
        } else {
            by.fate(j, index, setting, valid)
        };
        let Some(fate) = fate else { continue };
        let show = |v: f64| shown(setting, angle, v);
        out.push(SettingReport {
            setting: name(setting),
            // JSON has no number for a non-finite value a hand-edited file could hold.
            saved: held.map(show).filter(|v| v.is_finite()),
            unit: unit(setting, angle).to_string(),
            effective: fate.effective.map(show),
            source: fate.source,
            role: fate.role,
            note: fate.note,
            attributes: fate.attributes.into_iter().map(|a| AttributeReport { found: a.found.map(show), ..a }).collect(),
        });
    }
    (out, not_saved)
}

/// The joints of an OpenUSD file: what the exporter says it holds and, when it was read again,
/// what was found there.
pub(crate) struct InFile<'a> {
    doc: &'a Document,
    written: HashMap<u64, (&'a WrittenJoint, Option<&'a FileJoint>)>,
    read: bool,
    /// The occurrences that stay put in the file, the world (0) among them.
    fixed: HashSet<u64>,
}

impl<'a> InFile<'a> {
    /// `read`: for each of `written`, the joint the file read again holds.
    pub(crate) fn new(doc: &'a Document, written: &'a [WrittenJoint], read: Option<&'a [Option<FileJoint>]>, floating_base: bool) -> InFile<'a> {
        let written_by_id = written.iter().enumerate().map(|(k, w)| (w.joint, (w, read.and_then(|r| r.get(k)).and_then(Option::as_ref)))).collect();
        let mut file = InFile { doc, written: written_by_id, read: read.is_some(), fixed: HashSet::from([0]) };
        if !floating_base {
            file.fixed.extend(doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id));
        }
        // What a rigid joint that is written, a rigid group's too, holds to a part that stays put stays
        // put too.
        let mut held: HashMap<u64, Vec<u64>> = HashMap::new();
        for j in doc.joints_with_rigid_groups().iter().filter(|j| j.kind == JointKind::Rigid && file.written.contains_key(&j.id)) {
            held.entry(j.a.occurrence).or_default().push(j.b.occurrence);
            held.entry(j.b.occurrence).or_default().push(j.a.occurrence);
        }
        let mut next: Vec<u64> = file.fixed.iter().copied().collect();
        while let Some(at) = next.pop() {
            next.extend(held.remove(&at).into_iter().flatten().filter(|o| file.fixed.insert(*o)));
        }
        file
    }

    /// An attribute as written and, with the file read again, as found.
    fn attribute(&self, value: &FileValue, found: Option<&FileJoint>) -> AttributeReport {
        let found = found.and_then(|f| f.values.iter().find(|v| v.setting == value.setting && v.attribute == value.attribute)).map(|v| v.value);
        let read_back = self.read.then(|| match found {
            None => ReadState::Missing,
            Some(v) if (v - value.value).abs() <= READ_TOLERANCE * v.abs().max(value.value.abs()) => ReadState::Same,
            Some(_) => ReadState::Different,
        });
        AttributeReport { name: value.attribute.clone(), read_back, found }
    }
}

/// Whether two sides are one part (by name, as the file holds no other identity) with its frame
/// in one place.
fn same_side(a: Option<&FileSide>, b: Option<&FileSide>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    let near = |a: &[[f64; 4]], b: &[[f64; 4]], tolerance: f64| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= tolerance);
    let ((axes, origin), (other_axes, other_origin)) = (a.frame.split_at(3), b.frame.split_at(3));
    let reach = origin.iter().flatten().fold(1.0_f64, |m, c| m.max(c.abs()));
    a.part == b.part && near(axes, other_axes, FRAME_TOLERANCE) && near(origin, other_origin, FRAME_TOLERANCE * reach)
}

impl Consumer for InFile<'_> {
    fn of(&self) -> SettingsOf {
        SettingsOf::OpenusdExport
    }

    fn file(&self) -> Option<FileState> {
        Some(if self.read { FileState::ReadBack } else { FileState::Written })
    }

    fn collision(&self) -> SettingRole {
        SettingRole::Written
    }

    fn state(&self, j: &Joint) -> Result<JointState, String> {
        if self.written.contains_key(&j.id) {
            return Ok(JointState::Written);
        }
        Err(if j.suppressed { "it is suppressed" } else { "the export leaves it out: the warnings say why" }.to_string())
    }

    fn fixed(&self, occurrence: u64) -> bool {
        self.fixed.contains(&occurrence)
    }

    fn merged(&self, _occurrence: u64) -> Vec<u64> {
        Vec::new()
    }

    fn inputs(&self, j: &Joint, index: usize) -> Vec<ValueInput> {
        let mut out = Vec::new();
        let drives = |w: &WrittenJoint| w.file.values.iter().any(|v| v.setting == JointSetting::DriveStiffness);
        if index == 0 && self.written.get(&j.id).is_some_and(|(w, _)| drives(w)) {
            out.push(ValueInput::PositionDrive);
        }
        if index == 0 && self.written.get(&j.id).is_some_and(|(w, _)| w.linked) {
            out.push(ValueInput::MotionLink);
        }
        out
    }

    fn fate(&self, j: &Joint, index: usize, setting: JointSetting, saved: Option<f64>) -> Option<Fate> {
        let (written, found) = self.written.get(&j.id).map_or((None, None), |(w, f)| (Some(*w), *f));
        let held: Vec<&FileValue> = written.into_iter().flat_map(|w| &w.file.values).filter(|v| v.index == index && v.setting == setting).collect();
        let Some(first) = held.first() else {
            saved?;
            let note = match (written, setting) {
                (Some(w), JointSetting::EffortLimit) if matches!(w.file.kind, Some(JointKind::Revolute | JointKind::Slider)) => {
                    Some("OpenUSD holds an effort limit on a position drive only, and the joint saves none".to_string())
                }
                (Some(_), _) => Some(format!("an OpenUSD {} joint holds no such value", kind_name(j.kind))),
                (None, _) => None,
            };
            return Some(Fate::idle(setting, SettingRole::LeftOut, note));
        };
        // The design's own number, where the file's is that one through the units of the model.
        let effective = saved.filter(|s| (s - first.value).abs() <= 1e-12 * s.abs()).unwrap_or(first.value);
        let leader = written.and_then(|w| w.limits_from).filter(|_| saved.is_none());
        let note = leader.map(|id| {
            let name = self.doc.assembly.joints.iter().find(|j| j.id == id).map_or_else(|| id.to_string(), |j| j.name.clone());
            format!("the range of joint `{name}`, through the motion link")
        });
        Some(Fate {
            role: SettingRole::Written,
            effective: Some(effective),
            source: if leader.is_some() { SettingSource::MotionLink } else { own_source(setting) },
            note,
            attributes: held.into_iter().map(|v| self.attribute(v, found)).collect(),
        })
    }

    fn read_back(&self, j: &Joint) -> Option<JointReadBack> {
        let (written, found) = self.written.get(&j.id).filter(|_| self.read)?;
        let Some(found) = found else {
            return Some(JointReadBack { prim: None, parts: Vec::new(), sides: SidesRead::Missing, positive: None });
        };
        let ([a, b], [fa, fb]) = (&written.file.sides, &found.sides);
        let sides = if same_side(a.as_ref(), fa.as_ref()) && same_side(b.as_ref(), fb.as_ref()) {
            SidesRead::Same
        } else if same_side(a.as_ref(), fb.as_ref()) && same_side(b.as_ref(), fa.as_ref()) {
            SidesRead::Swapped
        } else {
            SidesRead::Different
        };
        // Whether each side as the file has it stays put, by the part it is on, wherever its frame is;
        // unknown for another part, or where two parts of one name differ in it.
        let ours = [(a, self.fixed(j.a.occurrence)), (b, self.fixed(j.b.occurrence))];
        let stays = |side: &Option<FileSide>| {
            let part = &side.as_ref()?.part;
            let mut of = ours.iter().filter(|(ours, _)| ours.as_ref().is_some_and(|s| s.part == *part)).map(|(_, fixed)| *fixed);
            let first = of.next()?;
            of.all(|fixed| fixed == first).then_some(first)
        };
        let fixed = stays(fa).zip(stays(fb)).map(|(a, b)| [a, b]);
        let one_value = matches!(found.kind, Some(JointKind::Revolute | JointKind::Slider));
        Some(JointReadBack {
            prim: Some(found.name.clone()),
            parts: found.sides.iter().map(|s| s.as_ref().and_then(|s| s.part.clone()).unwrap_or_default()).collect(),
            sides,
            positive: found.kind.filter(|_| one_value).zip(fa.as_ref()).zip(fixed).and_then(|((kind, a), fixed)| positive(kind, 0, &a.frame, fixed)),
        })
    }
}
