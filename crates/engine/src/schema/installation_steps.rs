//! Contract and reply types for `inspect.installation_steps` (#44141), whose handler is in
//! `cmd/installation_steps.rs`: for a sequence of assembly or removal steps, which parts nothing
//! holds after each, and where a part or the gripper that carries it is in the way. It changes
//! nothing.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A placed part: an occurrence's id or name, or the ids of its occurrences from the outermost
/// in, which tells a repeated copy inside a subassembly from the others.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PartAt {
    Id(u64),
    Name(String),
    Path(Vec<u64>),
}

/// What a step does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepAction {
    /// Bring `parts` to where the design has them and let go (unless `keep_hold`).
    Install,
    /// Take hold of `parts`, take them out and away. A gripper that holds them from an earlier
    /// step goes with them.
    Remove,
    /// Hold `parts` that stand in place.
    Hold,
    /// Let go of `parts` that are held.
    Release,
    /// Join `parts` (two or more) to each other: from here on they are one rigid piece.
    Fasten,
    /// Undo what joins `parts` to every other part.
    Unfasten,
    /// Put the `supports` named in place.
    PlaceSupport,
    /// Take the `supports` named away.
    RemoveSupport,
}

/// One step, done to the parts at the place the design has them now.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct InstallationStep {
    pub action: StepAction,
    /// A name for the reply (at most 200 characters).
    #[serde(default)]
    pub name: Option<String>,
    /// The parts it is done to: they move together. For every action but the two on supports.
    #[serde(default)]
    pub parts: Option<Vec<PartAt>>,
    /// The temporary supports to place or take away, by name.
    #[serde(default)]
    pub supports: Option<Vec<String>>,
    /// The way in or out: straight moves [dx, dy, dz], world mm, one after the other (1 to 16).
    /// `install`: from where the parts are fetched to their place in the design. `remove`: from
    /// their place out. Default: the way is not checked.
    #[serde(default)]
    pub moves: Option<Vec<[f64; 3]>>,
    /// `install`: keep holding the parts until a `release` step (default false).
    #[serde(default)]
    pub keep_hold: Option<bool>,
    /// `install`, `remove`, `hold`: the gripper that does it (default: by hand, which is not
    /// checked).
    #[serde(default)]
    pub grip: Option<Grip>,
}

/// A gripper as simple volumes or as parts of the design, where it is when it holds the parts at
/// their place in the design.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct Grip {
    /// Its solid pieces, 1 to 16: the jaws, and whatever else of it comes near.
    pub jaws: Vec<Jaw>,
    /// The parts the jaws may touch (default: all of the step's parts).
    #[serde(default)]
    pub on: Option<Vec<PartAt>>,
    /// Straight moves that bring the open gripper to the parts before it takes hold (1 to 16,
    /// world mm). Default: not checked.
    #[serde(default)]
    pub approach: Option<Vec<[f64; 3]>>,
    /// Straight moves that take the open gripper away after it lets go (1 to 16, world mm).
    /// Default: not checked.
    #[serde(default)]
    pub withdraw: Option<Vec<[f64; 3]>>,
}

/// One piece of a gripper: `min` and `max`, or `part`.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct Jaw {
    /// Its name in the reply (default "jaw 1", "jaw 2", …).
    #[serde(default)]
    pub name: Option<String>,
    /// The lowest corner of a box along the world axes, mm.
    #[serde(default)]
    pub min: Option<[f64; 3]>,
    /// Its highest corner, mm.
    #[serde(default)]
    pub max: Option<[f64; 3]>,
    /// Or a part of the design, placed where it grips: it is a tool, not a part of the assembly.
    #[serde(default)]
    pub part: Option<PartAt>,
    /// How it moves to let go, [dx, dy, dz] in world mm. Without it, letting go is not checked,
    /// and the piece may slide along the parts it holds as it comes and goes.
    #[serde(default)]
    pub open: Option<[f64; 3]>,
}

/// A temporary support: it bears any load while it is in place.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TemporarySupport {
    /// The name the steps use.
    pub name: String,
    /// The part of the design that is this support. Without it, `contacts` says where it touches.
    #[serde(default)]
    pub part: Option<PartAt>,
}

/// Contact points given by hand, in place of the ones found between the two.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct GivenContact {
    /// The part that is held up.
    pub part: PartAt,
    /// What holds it up: another part, or a temporary support's name. Default: the ground, which
    /// is always there.
    #[serde(default)]
    pub on: Option<PartAt>,
    /// Where it is pushed straight up (world mm, 1 to 64).
    pub points: Vec<[f64; 3]>,
}

/// What `inspect.installation_steps` takes.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct InstallationStepsParams {
    /// The steps in order, 1 to 64. A part whose first step is `install` is not there before it;
    /// every other part stands where the design has it from the start. A grounded part no step
    /// moves or holds, and the design's own bodies, are fixtures.
    pub steps: Vec<InstallationStep>,
    /// Temporary supports the steps place and take away (at most 16). None is there at the start.
    #[serde(default)]
    pub supports: Option<Vec<TemporarySupport>>,
    /// More fixtures: parts that bear any load and never move.
    #[serde(default)]
    pub fixed: Option<Vec<PartAt>>,
    /// Contact points given by hand (at most 64). Default: the contacts are read off the exact
    /// flat faces that lie on each other.
    #[serde(default)]
    pub contacts: Option<Vec<GivenContact>>,
    /// How far apart two faces may be and still touch, mm (above 0, at most 1). Default: 0.01.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// The `basis` of each step of an earlier reply: the reply then says which of those checks
    /// still hold and which don't.
    #[serde(default)]
    pub previous: Option<Vec<Option<String>>>,
}

/// How a step comes out, the worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// Something is in the way of a part or the gripper.
    Blocked,
    /// A part is left with nothing that holds it.
    Unsupported,
    /// Something in it could not be decided: `reasons` says what.
    Unresolved,
    /// Nothing found in what was checked.
    Ok,
}

/// What a part is before the first step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PartRole {
    /// It bears any load and never moves.
    Fixture,
    /// It is in place.
    Installed,
    /// A step installs it.
    Waiting,
    /// A temporary support.
    Support,
    /// A piece of a gripper.
    Gripper,
}

/// A part of the design in this check.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct InstallationPart {
    /// The name the reply uses for it: its occurrence's, with the path when two share it.
    pub part: String,
    /// Its occurrence ids, the outermost first (empty for the design's own bodies).
    pub path: Vec<u64>,
    pub at_start: PartRole,
}

/// How parts that move as one are held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupState {
    /// Its contacts balance its weight without friction.
    Stands,
    /// Its contacts can't keep it where it is.
    Falls,
    /// It touches nothing that is held up: it is not connected to the rest.
    Free,
    /// It can't be told from the flat contacts: `why` says what is missing.
    Unresolved,
}

/// Parts that move as one after a step.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct GroupStanding {
    pub parts: Vec<String>,
    pub state: GroupState,
    /// How far the centre of mass of these parts and what they carry is inside the outline of the
    /// contacts below them, seen from above, mm: negative outside, as `margin_mm` of
    /// `assembly.stability`. `null` when that distance doesn't decide it (a contact that slopes
    /// or pushes from above, parts that carry each other, contacts from the side that hold it, no
    /// contact, or a group that is undecided).
    pub margin_mm: Option<f64>,
    /// The mass of these parts alone, kg; `null` when it is not known.
    pub mass_kg: Option<f64>,
    /// The centre of mass of these parts and what they carry, world mm.
    pub center_of_mass_mm: Option<[f64; 3]>,
    /// What holds them up through a flat contact: parts, supports or "the ground".
    pub rests_on: Vec<String>,
    /// The parts they carry.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub carries: Vec<String>,
    /// What stopped holding them in this step.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lost: Vec<String>,
    /// Parts the design joins them to that no `fasten` step has joined yet.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_fastened_to: Vec<String>,
    /// How they would be held with each temporary support that is not in place.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub with_support: Vec<WithSupport>,
    /// Why the state is `unresolved`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub why: Vec<String>,
}

/// A group with one more temporary support in place.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct WithSupport {
    pub support: String,
    pub state: GroupState,
    pub margin_mm: Option<f64>,
}

/// What a contact is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContactKind {
    /// Two flat faces on each other.
    Flat,
    /// Points given in `contacts`.
    Given,
    /// They touch along a line, at a point or on curved faces: what it bears is not worked out.
    Other,
    /// A hand or a gripper on the part.
    Hold,
}

/// A contact a step makes or ends.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct StepContact {
    pub part: String,
    /// A part, a support, "the ground", "hand", or a piece of the gripper.
    pub on: String,
    pub kind: ContactKind,
    /// The box round the contact, world mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<[f64; 3]>,
}

/// What the gripper does in one stretch of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// The open gripper comes to the parts.
    Approach,
    /// It takes hold.
    Grip,
    /// The parts move, with the gripper on them if there is one.
    Carry,
    /// It opens.
    Release,
    /// It goes away, open.
    Withdraw,
}

/// Something in the way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Blocker {
    /// The body of the part, or the piece of the gripper, that is stopped.
    pub moving: String,
    /// Whether `moving` is a piece of the gripper.
    pub gripper: bool,
    /// The body in its way.
    pub body: String,
    /// `overlaps`: it would run into it. `touches`: a piece of the gripper would touch something
    /// it may not touch then.
    pub how: BlockedHow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlockedHow {
    Overlaps,
    Touches,
}

/// One straight stretch of a step.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PhaseCheck {
    pub phase: Phase,
    /// The move, world mm ([0, 0, 0] for taking hold without an `open`). Pieces that open have
    /// their own.
    pub translate: [f64; 3],
    pub requested_mm: f64,
    /// Everything in the way of it; empty: it is clear.
    pub stopped_by: Vec<Blocker>,
}

/// Two things that could not be checked against each other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UncheckedStep {
    pub a: String,
    pub b: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<Phase>,
    pub why: String,
}

/// A part that is held.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct HeldPart {
    pub part: String,
    /// `hand` or `gripper`.
    pub by: HeldBy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeldBy {
    Hand,
    Gripper,
}

/// One step's check.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct StepCheck {
    /// Its index in `steps`.
    pub step: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub action: StepAction,
    pub status: StepStatus,
    /// Why it is not `ok`, in words.
    pub reasons: Vec<String>,
    /// The parts that move, or that the step is done to.
    pub parts: Vec<String>,
    /// The parts in place after it that are not fixtures, supports or held.
    pub installed: Vec<String>,
    /// The parts still held after it.
    pub held: Vec<HeldPart>,
    /// The temporary supports in place after it.
    pub supports: Vec<String>,
    pub contacts_gained: Vec<StepContact>,
    pub contacts_lost: Vec<StepContact>,
    /// The groups that don't stand after it, and those whose state, margin or support changed.
    pub groups: Vec<GroupStanding>,
    /// The way in or out, with the gripper's part in it; empty when no way was given.
    pub path: Vec<PhaseCheck>,
    /// What could not be checked.
    pub unchecked: Vec<UncheckedStep>,
    /// What this step's input leaves out, so that it is not checked.
    pub not_checked: Vec<String>,
    /// Stands for everything this check used: the parts there and their shapes, places and
    /// masses, what holds them, the step and its grip. Another grip, order or shape gives
    /// another one where it matters. `null` when a shape has no identity to compare.
    pub basis: Option<String>,
}

/// What `inspect.installation_steps` returns.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct InstallationCheck {
    /// The worst of the steps.
    pub status: StepStatus,
    /// The first step that leaves a part with nothing that holds it, whatever comes later.
    pub first_unsupported: Option<usize>,
    /// The first step where a part or the gripper is in the way.
    pub first_blocked: Option<usize>,
    /// The first step with something undecided.
    pub first_unresolved: Option<usize>,
    pub parts: Vec<InstallationPart>,
    /// What does not stand before the first step.
    pub start: Vec<GroupStanding>,
    pub steps: Vec<StepCheck>,
    /// With `previous`: the steps of the earlier reply whose check still holds, and those whose
    /// check does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<PreviousChecks>,
    /// What an answer here does not say.
    pub scope: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The checks of an earlier reply, by their index there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PreviousChecks {
    pub still_valid: Vec<usize>,
    pub invalidated: Vec<usize>,
}
