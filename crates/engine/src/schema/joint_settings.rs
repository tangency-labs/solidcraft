//! The breakdown of the joints' saved settings that `motion.simulate` and an OpenUSD physics
//! export reply with (`cmd/joint_settings.rs`): what each saved number did in the run, or where
//! the file holds it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Every joint of the assembly with its saved settings, value by value. Read-only: it changes
/// neither the run nor the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JointSettingsReport {
    pub of: SettingsOf,
    /// An export: whether the file was read again. `written` says only that the file holds the
    /// values, not what a simulator does with them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileState>,
    /// What the bodies' collision shapes (`body.collision`) do.
    pub collision: SettingRole,
    pub joints: Vec<JointReport>,
}

/// What the settings were worked out for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingsOf {
    /// A `motion.simulate` run.
    Run,
    /// An OpenUSD file with physics.
    OpenusdExport,
}

/// How far an exported file was checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    /// Written, not read again.
    Written,
    /// Written and read again (`read_back: true`): each attribute says what was found.
    ReadBack,
}

/// What became of a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingRole {
    /// The run used it: `effective` acted on the motion.
    Applied,
    /// The run did not use it, and only warns about it.
    WarningOnly,
    /// The run did not use it; an OpenUSD physics export of the joint writes it.
    ExportOnly,
    /// The file holds it. This does not say that a simulator uses it.
    Written,
    /// Neither the run nor an OpenUSD physics export takes it.
    NotUsed,
    /// The file does not hold it.
    LeftOut,
    /// The saved number is out of the range a joint can hold, so it is ignored.
    Unsupported,
}

/// A saved number of a joint value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingName {
    Damping,
    Friction,
    Armature,
    EffortLimit,
    SpeedLimit,
    DriveStiffness,
    DriveDamping,
    DriveTarget,
    LowerLimit,
    UpperLimit,
}

/// Where the effective value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    /// Saved with `joint.dynamics`.
    JointDynamics,
    /// Saved with `joint.limits`.
    JointLimits,
    /// The range of the joint that drives it, through a motion link: the joint saves none.
    MotionLink,
}

/// Whether a joint is part of the run or the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JointState {
    Simulated,
    Written,
    LeftOut,
}

/// What acts on a joint value beside gravity and contact with its limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueInput {
    /// A drive of the run: the value follows a profile whatever effort that takes.
    ImposedMotion,
    /// A motor of the run: a given effort, and the motion that follows from it.
    Motor,
    /// A joint spring of the run.
    JointSpring,
    /// A motion link that this value follows.
    MotionLink,
    /// The saved position drive, written in the file.
    PositionDrive,
}

/// The side of a joint that moves as its value grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MovingSide {
    /// The child: the parent is fixed.
    Child,
    /// The parent: the child is fixed.
    Parent,
    /// The child against the parent: neither is fixed.
    ChildAgainstParent,
}

/// How a joint value moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MotionSense {
    /// Turns right-handed about the axis.
    TurnsRightHanded,
    /// Slides along the axis.
    SlidesAlong,
}

/// A read-only breakdown of one joint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JointReport {
    pub joint: u64,
    pub name: String,
    /// revolute, slider, cylindrical, …
    #[serde(rename = "type")]
    pub kind: String,
    pub state: JointState,
    /// Why it is left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Side A.
    pub parent: SideReport,
    /// Side B: a positive value moves it against the parent.
    pub child: SideReport,
    /// Its values, one for each degree of freedom; none for a rigid joint.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<ValueReport>,
    /// With `read_back`: the joint as the file holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_back: Option<JointReadBack>,
}

/// One side of a joint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SideReport {
    /// 0 for the design itself.
    pub occurrence: u64,
    /// The occurrence names from the top of the assembly down (`/` between); empty for the design
    /// itself.
    pub path: String,
    /// Whether it stays put: grounded, or tied to something that is.
    pub fixed: bool,
    /// Other occurrences that are one body with it (at most 16; `merged_count` counts them all).
    /// An export writes each placement as a body of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged_with: Vec<String>,
    pub merged_count: usize,
    /// How many bodies of its component have each collision shape (auto, mesh, box, …).
    pub collision_shapes: std::collections::BTreeMap<String, usize>,
}

/// One value (degree of freedom) of a joint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ValueReport {
    pub index: usize,
    /// angle, distance, …
    pub name: String,
    /// Where it stands (deg or mm).
    pub value: f64,
    /// deg or mm.
    pub unit: String,
    /// What a growing value moves; none where neither side can move or the value has no axis of
    /// its own (a ball joint's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub positive: Option<PositiveMotion>,
    /// What drives it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<ValueInput>,
    /// The settings it saves, and those worked out for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<SettingReport>,
    /// The settings it saves nothing for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_saved: Vec<SettingName>,
}

/// What moves in the world as a joint value grows. Two joints that differ only in which side is
/// the parent have opposite axes and opposite values for one motion.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PositiveMotion {
    pub moves: MovingSide,
    pub sense: MotionSense,
    /// The axis, a world unit vector.
    pub axis: [f64; 3],
    /// The joint's origin on its parent, world mm.
    pub origin: [f64; 3],
}

/// One setting of a joint value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingReport {
    pub setting: SettingName,
    /// The number the design saves; none when it was worked out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<f64>,
    /// Of `saved`, `effective` and the values read back.
    pub unit: String,
    /// The number that acted in the run or that the file holds; none when the setting did
    /// nothing there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective: Option<f64>,
    pub source: SettingSource,
    pub role: SettingRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The OpenUSD attributes that hold it. OpenUSD states angles in degrees, so the numbers in
    /// the file differ from `effective`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<AttributeReport>,
}

/// An OpenUSD attribute that holds a setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttributeReport {
    pub name: String,
    /// With `read_back`: whether the file read again holds the value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_back: Option<ReadState>,
    /// With `read_back`: the value found, in the setting's `unit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<f64>,
}

/// What reading a file again found of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadState {
    /// The same number, to the file's single precision.
    Same,
    /// Another number.
    Different,
    /// None.
    Missing,
}

/// A joint found in a file read again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JointReadBack {
    /// Its prim; none when the file does not hold the joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prim: Option<String>,
    /// The parts it joins (`physics:body0`, then `physics:body1`; empty for the world).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    pub sides: SidesRead,
    /// What a growing value moves in the file, where the design says the same of its one value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub positive: Option<PositiveMotion>,
}

/// How the two sides of a joint read from a file compare with the design's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SidesRead {
    /// The same parent and child, their frames in the same places.
    Same,
    /// Parent and child changed places: the values count the other way.
    Swapped,
    /// Other parts, or frames in other places.
    Different,
    Missing,
}
