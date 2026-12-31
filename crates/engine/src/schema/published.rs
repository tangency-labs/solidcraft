//! Contracts and result types for the published references of components (#44937): the
//! `published.*` commands in `cmd/published.rs`, and `occurrence.replace_check` and
//! `occurrence.replace` in `cmd/occurrence_replace.rs`, which carry what uses them over to another
//! component.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::joints::published::PublishedKind;

use super::component::OccurrencePath;
use super::joints::{JointOriginArg, OccurrenceKey, WorldFrame};
use super::types::{IdOrName, present};

/// What a published reference gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    /// An origin with a z and an x direction: a joint can be on it.
    Frame,
    /// A point and a normal.
    Plane,
    /// A point and a direction.
    Axis,
    /// The diameter of a round face, in mm.
    Diameter,
}

impl From<ReferenceKind> for PublishedKind {
    fn from(k: ReferenceKind) -> Self {
        match k {
            ReferenceKind::Frame => PublishedKind::Frame,
            ReferenceKind::Plane => PublishedKind::Plane,
            ReferenceKind::Axis => PublishedKind::Axis,
            ReferenceKind::Diameter => PublishedKind::Diameter,
        }
    }
}

impl From<PublishedKind> for ReferenceKind {
    fn from(k: PublishedKind) -> Self {
        match k {
            PublishedKind::Frame => ReferenceKind::Frame,
            PublishedKind::Plane => ReferenceKind::Plane,
            PublishedKind::Axis => ReferenceKind::Axis,
            PublishedKind::Diameter => ReferenceKind::Diameter,
        }
    }
}

/// A reference that a component placed directly in the publishing one publishes.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct ForwardFrom {
    /// The placement it comes from, by id or name.
    pub occurrence: OccurrenceKey,
    /// The reference its component publishes, by id or name.
    pub published: IdOrName,
}

/// Publish a reference of a component for the assemblies it is placed in: a frame, a plane, an
/// axis or a bore's diameter of its own geometry (`origin`), or one that a component placed in it
/// publishes, forwarded (`from`). Joints can then be on it by its id. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PublishParams {
    /// The component that publishes it, by id or name (0: the design). Default: the component the
    /// origin is on, or with `from` the one that placement is in.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub component: Option<IdOrName>,
    /// Its name, 1 to 128 characters: a label, which can be changed. Default: the kind and the
    /// first free number. No other reference of the component may have it.
    #[serde(default)]
    pub name: Option<String>,
    /// What it gives. Default: `frame`, or with `from` what the forwarded reference gives.
    #[serde(default)]
    pub kind: Option<ReferenceKind>,
    /// The geometry, given as a joint's side is. A frame needs a turn about z: an `x`, a named
    /// joint origin, or geometry that has one. A diameter needs a `circle`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub origin: Option<JointOriginArg>,
    /// The reference to forward, in place of `origin`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ForwardFrom")]
    pub from: Option<ForwardFrom>,
}

/// What `published.create`, `published.rename`, `published.remap` and `published.delete` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PublishedResult {
    /// The reference's id: what joints and forwarding references keep.
    pub published: u64,
    pub name: String,
    pub kind: ReferenceKind,
    /// The component that publishes it, by id (0: the design).
    pub component: u64,
    /// The joints that can't be placed after a remap, with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// List the references that components publish: what a joint can be on without showing the
/// construction behind them. Reads only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ListPublishedParams {
    /// Only the references of this component, by id or name (0: the design).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub component: Option<IdOrName>,
    /// Only the references of the component this occurrence places, with where they are in the
    /// world there.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub occurrence: Option<OccurrenceKey>,
    /// With `occurrence`: its placement, as occurrence ids from the design down to it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// Only references of this kind.
    #[serde(default)]
    pub kind: Option<ReferenceKind>,
}

/// What `published.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListPublishedResult {
    pub published: Vec<PublishedRow>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One published reference.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct PublishedRow {
    pub id: u64,
    pub name: String,
    pub kind: ReferenceKind,
    /// The component that publishes it, by id (0: the design), and its name.
    pub component: u64,
    pub component_name: String,
    /// The reference and the component that the geometry is in. The same as the reference itself
    /// where it is not forwarded. Left out when the way there is broken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ReferenceSource>,
    /// Where it is: in the world for the `occurrence` asked for, else in its component's
    /// coordinates. Left out when it is not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<WorldFrame>,
    /// A diameter's value, in `unit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<&'static str>,
    /// Why it is not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What follows it, in words, directly or through references that forward it.
    pub used_by: Vec<String>,
}

/// Where the geometry of a published reference is.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReferenceSource {
    /// The reference on the geometry itself, by id, and its name.
    pub published: u64,
    pub name: String,
    pub component: u64,
    pub component_name: String,
    /// The placements from the publishing component down to it, by id and by name. Empty where the
    /// reference is on the component's own geometry.
    pub path: Vec<u64>,
    pub path_names: Vec<String>,
}

/// Change a published reference's name. What uses it keeps using it. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RenamePublishedParams {
    /// The reference, by id or name.
    pub published: IdOrName,
    /// The new name, 1 to 128 characters; no other reference of the component may have it.
    pub name: String,
}

/// Stop publishing a reference. Refused while something uses it. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DeletePublishedParams {
    /// The reference, by id or name.
    pub published: IdOrName,
}

/// Put a published reference on other geometry of the same kind, or forward it from another
/// placement. It keeps its id, so everything that uses it follows. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RemapPublishedParams {
    /// The reference, by id or name.
    pub published: IdOrName,
    /// The geometry it is on now, as `published.create` takes it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub origin: Option<JointOriginArg>,
    /// The reference it forwards now, in place of `origin`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ForwardFrom")]
    pub from: Option<ForwardFrom>,
    /// Take a frame whose z or x points the other way than the one it had. Default false: that is
    /// refused, as it would turn what is joined to it over.
    #[serde(default)]
    pub accept_reversed: Option<bool>,
}

/// Select the geometry behind a published reference, and say through which placements it comes.
/// Not an undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ShowPublishedParams {
    /// The reference, by id or name.
    pub published: IdOrName,
    /// The occurrence of its component to show it on, by id or name. Default: the only one.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub occurrence: Option<OccurrenceKey>,
    /// Its placement, as occurrence ids from the design down to it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
}

/// What `published.show` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShownPublished {
    pub published: u64,
    pub name: String,
    pub kind: ReferenceKind,
    /// The placements from the design down to the part the geometry is on, by id and by name.
    pub path: Vec<u64>,
    pub path_names: Vec<String>,
    /// Where it is in the world.
    pub frame: WorldFrame,
    /// How many items were selected.
    pub selected: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The published reference that a joint's origin follows.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FollowedReference {
    pub id: u64,
    pub name: String,
    pub kind: ReferenceKind,
    /// The names of the placements it was forwarded from, down to the part its geometry is on.
    /// Empty where it is on the component's own geometry.
    pub path_names: Vec<String>,
}

/// Which reference of the new component takes the place of one of the old component.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct ReferenceMapping {
    /// A reference the component placed now publishes, by id or name.
    pub from: IdOrName,
    /// The reference of the new component, by id or name.
    pub to: IdOrName,
    /// Take it even though its z or x points the other way. Default false.
    #[serde(default)]
    pub accept_reversed: Option<bool>,
}

/// Place another component where an occurrence is. The occurrence keeps its id, its place and its
/// joints, with their values, limits and expressions; each joint that is on a published reference
/// goes on the reference `map` gives for it. `occurrence.replace_check` only reports what that
/// would do; `occurrence.replace` does it, or changes nothing and says which reference stops it.
/// One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReplaceOccurrenceParams {
    /// The occurrence, by id or name.
    pub occurrence: OccurrenceKey,
    /// The component to place instead, by id or name.
    pub with: IdOrName,
    /// For each reference that something uses, the one that replaces it. References with the same
    /// name are not matched by themselves.
    #[serde(default)]
    pub map: Option<Vec<ReferenceMapping>>,
}

/// What `occurrence.replace_check` and `occurrence.replace` return.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReplaceReport {
    pub occurrence: u64,
    /// The occurrence's name after the change.
    pub name: String,
    /// The component placed before and the one placed instead, by id and name.
    pub from_component: u64,
    pub from_name: String,
    pub to_component: u64,
    pub to_name: String,
    /// Each reference the old component publishes, with what becomes of it.
    pub references: Vec<ReplacedReference>,
    /// What uses the old component's references through this occurrence.
    pub consumers: Vec<ReplacedConsumer>,
    /// What stops the change. Empty when it can be made.
    pub problems: Vec<ReplaceProblem>,
    /// The old component goes when this was its only placement.
    pub removes_component: bool,
    /// The linked parts that go with it, by name: those placed only inside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removes_parts: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A reference of the replaced component.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReplacedReference {
    pub from: u64,
    pub name: String,
    pub kind: ReferenceKind,
    /// Whether something uses it, so that it needs a replacement.
    pub used: bool,
    /// The reference that takes its place. Left out when `map` gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_name: Option<String>,
    /// Where it is now, and where the new one is, both in the occurrence's coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_frame: Option<WorldFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_frame: Option<WorldFrame>,
    /// How far the frame moves (mm), and how far its z and its x turn (degrees).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_turn_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_turn_deg: Option<f64>,
    /// A diameter's old and new value, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_value_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_value_mm: Option<f64>,
    /// The new component's references of the same kind, to choose from.
    pub candidates: Vec<ReferenceCandidate>,
}

/// A reference of the new component that could take an old one's place.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReferenceCandidate {
    pub id: u64,
    pub name: String,
    /// It has the old reference's name. Only a hint: it is not taken unless `map` says so.
    pub same_name: bool,
}

/// Something that uses a reference of the replaced component.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReplacedConsumer {
    /// What it is: `joint Spindle`.
    pub label: String,
    /// The reference it uses, by id: one of `references`.
    pub reference: u64,
}

/// Why an occurrence can't be replaced.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReplaceProblem {
    pub kind: ReplaceProblemKind,
    /// The reference it is about, by id: one of `references`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<u64>,
    pub message: String,
}

/// What kind of problem it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReplaceProblemKind {
    /// A used reference has no replacement in `map`.
    Unmapped,
    /// The replacement can't be found, or is not published by the new component.
    Gone,
    /// The replacement is of another kind, such as an axis for a frame.
    Kind,
    /// The replacement's z or x points the other way.
    Reversed,
    /// Something is on the part's own geometry, not on a reference it publishes.
    NotPublished,
    /// Something else in the design can't follow, such as a joint that can't be placed.
    Broken,
}
