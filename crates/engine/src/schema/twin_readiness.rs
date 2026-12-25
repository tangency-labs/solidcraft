//! Contract and reply types for `inspect.twin_readiness` in `cmd/twin_readiness.rs` (#24250).
//!
//! The reply is a report with a stable shape: `schema_version` is raised when a field is removed
//! or changes meaning, and a field is only ever added. Lengths are mm, masses kg.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::IdOrName;

/// The report's version: raised when a field is removed or changes meaning.
pub const SCHEMA_VERSION: u32 = 1;

/// Most assembly levels one report can span, counting the starting one.
pub const MAX_LEVEL_DEPTH: u64 = 64;

/// `inspect.twin_readiness`: whether the assembly holds what a simulator or a digital twin
/// needs of it, per assembly level and overall. It reads the design and the linked designs'
/// files (within the design's folder scope, a few of them) and changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TwinReadinessParams {
    /// The assembly level to start from, a component by id or name (`0` or `root`: the design
    /// itself). Its own level and the sub-assemblies placed in it are reported. Default: the
    /// design itself, so every level.
    #[serde(default)]
    pub component: Option<IdOrName>,
    /// How many levels to report, counting the starting one: 1 is only that level, 2 adds the
    /// sub-assemblies placed in it, and so on. Default: every level, to at most 64.
    #[serde(default)]
    #[schemars(range(min = 1, max = 64))]
    pub levels: Option<u64>,
}

/// What an issue is about, in the order the list is sorted by (the most to the least impact on
/// a simulation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Masses a simulation would take on trust: guessed densities, bodies that weigh nothing.
    Mass,
    /// How the parts move: occurrences nothing holds, joints without limits or dynamics.
    Motion,
    /// Linked designs: files that changed, copies that differ, joints the link hides.
    Links,
}

/// How much an issue matters. `ready` is false while any `error` or `warning` is left, and a cap
/// that left parts unjudged (occurrences, linked files, joints) adds a warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// A simulation of this assembly would be wrong or could not run.
    Error,
    /// A simulation would rest on a guess or on something that may have changed.
    Warning,
    /// Worth a look; it does not stop `ready`.
    Hint,
}

/// The kind of an issue, for a script to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// A body that is not a closed solid, was not measured, or weighs 0 kg (error), or has the
    /// Default material's guessed density (warning), and no physical override covers it.
    DoubtfulMass,
    /// A component's saved inertia is one no body can have (warning): it gives a negative moment
    /// about some axis. Its mass and centre count.
    ImpossibleInertia,
    /// A part that is not grounded, has no joint and sits at the top of an assembly: nothing
    /// holds it.
    UnconstrainedOccurrence,
    /// Parts joined to each other but through no joint to anything grounded.
    FloatingGroup,
    /// A part held only by relation joints or assembly constraints (parallel, on a plane, a
    /// mate…), which leave it free to move in some directions.
    UnderconstrainedOccurrence,
    /// A moving joint value with no limits.
    MissingLimits,
    /// A moving joint value without the effort and velocity a simulator reads (`joint.dynamics`).
    MissingDynamics,
    /// A hint: a revolute and a slider joint move one part and no motion link joins them.
    MissingMotionLink,
    /// A linked design file defines joints; they are not part of this design.
    HiddenChildJoints,
    /// The linked file is no longer what this design last read, or this design holds no bodies
    /// of it yet.
    StaleLink,
    /// A linked component's bodies differ from the linked file's in the material they have.
    DivergedLink,
    /// The linked file cannot be reached or read.
    LinkUnreadable,
    /// An analysis the report reuses failed, or a cap left part of the design unjudged (a
    /// warning, so that `ready` is not claimed for what was not looked at).
    AnalysisFailed,
}

/// Where an issue is. `level` is always given: the assembly level (a component, `0` for the
/// design itself) whose occurrences or joints it concerns. A body is placed at the level of the
/// occurrence that places it, a joint at the level of its first non-design occurrence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IssueLocation {
    /// The assembly level, by component id (`0`: the design itself).
    pub level: u64,
    /// The level's name (the design's own name for `0`).
    pub level_name: String,
    /// The component concerned, by id: a linked component, the owner of a body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// The occurrence concerned, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<u64>,
    /// The joint concerned, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<u64>,
    /// The body concerned, as `assembly.mass_properties` names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The linked file concerned, as it resolves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// One thing to fix or to look at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TwinIssue {
    /// Its place in the list, from 1: the list is sorted by category (mass, motion, links), then
    /// severity (error, warning, hint), then the shallower level first.
    pub priority: usize,
    /// What it is about: mass, motion or links.
    pub category: Category,
    /// Its kind, for a script to act on.
    pub kind: IssueKind,
    /// How much it matters.
    pub severity: Severity,
    /// What is wrong, in words.
    pub what: String,
    /// Where it is.
    #[serde(rename = "where")]
    pub location: IssueLocation,
}

/// How many issues of each severity were found, also those the `issues` list is cut short of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IssueCounts {
    /// Issues of severity `error`.
    pub errors: usize,
    /// Issues of severity `warning`.
    pub warnings: usize,
    /// Issues of severity `hint`.
    pub hints: usize,
}

/// Mass reliability of one level. A body counts once however often its component is placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MassSummary {
    /// Bodies with an explicit material, or in a component with a physical override, that are
    /// closed solids.
    pub reliable_bodies: usize,
    /// Bodies with the Default material, or that add 0 kg (open, not measured), and no override.
    pub doubtful_bodies: usize,
}

/// How well the level's parts are held and their joints described.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MotionSummary {
    /// Occurrences placed at this level.
    pub occurrences: usize,
    /// Of them: not held (unconstrained, floating, or held by relations only).
    pub unconstrained_occurrences: usize,
    /// Unsuppressed joints that move (revolute, slider, cylindrical, pin-slot, ball, or a planar
    /// joint made as a joint) at this level.
    pub moving_joints: usize,
    /// Of them: with a value that has no limits.
    pub joints_missing_limits: usize,
    /// Of them: with a value that lacks effort or velocity.
    pub joints_missing_dynamics: usize,
    /// Revolute and slider pairs that may need a motion link (hints).
    pub motion_link_hints: usize,
}

/// The links of the components placed at one level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinkSummary {
    /// Linked components placed at this level.
    pub linked_components: usize,
    /// Of them: with a changed file, or no bodies read yet.
    pub stale: usize,
    /// Of them: whose bodies differ in material from the file's.
    pub diverged: usize,
    /// Of them: whose file defines joints this design does not show.
    pub hidden_child_joints: usize,
    /// Of them: whose file could not be reached or read, or was not read for the cap on files.
    pub unchecked: usize,
}

/// One assembly level: the design itself, or a component that has parts placed in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LevelReport {
    /// The level, by component id (`0`: the design itself).
    pub component: u64,
    /// The level's name (the design's own name for `0`).
    pub name: String,
    /// The component names from the top down, joined by `/` (empty for the design itself).
    pub path: String,
    /// How many levels below the design it is (0 for the design).
    pub depth: usize,
    /// No error or warning is left at this level (a cap that left parts unjudged is a warning at
    /// the level the report started from).
    pub ready: bool,
    /// Mass reliability of the bodies placed at this level.
    pub mass: MassSummary,
    /// How the parts and joints at this level are held and described.
    pub motion: MotionSummary,
    /// The links of the components placed at this level.
    pub links: LinkSummary,
    /// Issues at this level, of every severity.
    pub issues: usize,
}

/// What a cap cut short.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CapKind {
    /// More occurrences than the report analyses: the first by id were taken, and the mass
    /// analysis (which measures every body) was left out.
    Occurrences,
    /// More distinct linked files than the report reads: the later links were not read.
    ChildFiles,
    /// More levels than the report lists.
    Levels,
    /// More issues than the list holds (`counts` has them all).
    Issues,
    /// More motion link hints than the report looks for.
    MotionLinkHints,
    /// More joints than the report reads: the first by order in the design were judged.
    Joints,
}

/// A limit the report reached. A cap that is reached is always reported here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CapReached {
    /// What the cap limits.
    pub kind: CapKind,
    /// The limit.
    pub limit: usize,
    /// How many there were (at least).
    pub found: usize,
    /// What was left out.
    pub detail: String,
}

/// What `inspect.twin_readiness` returns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TwinReadiness {
    /// The report's version (`1`): see the module's note on stability.
    pub schema_version: u32,
    /// No error or warning is left in the levels covered (hints do not count), and no cap left
    /// parts of the design unjudged (`caps` of kind `occurrences`, `child_files` or `joints`).
    pub ready: bool,
    /// The assembly level the report started from (`0`: the design itself).
    pub component: u64,
    /// Every level covered, the design first, then by depth and id.
    pub levels: Vec<LevelReport>,
    /// What to fix, most impactful first.
    pub issues: Vec<TwinIssue>,
    /// How many issues there are of each severity, those cut from `issues` included.
    pub counts: IssueCounts,
    /// The caps this report reached. Empty when none.
    pub caps: Vec<CapReached>,
    /// What the report did not judge, and why.
    pub notes: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "twin_readiness_tests.rs"]
mod tests;
