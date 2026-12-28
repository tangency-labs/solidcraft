//! Contract and reply types for `assembly.intended_contact.*` in `cmd/intended_contacts.rs`
//! (#32248): pairs of parts that touch or overlap by design, saved in the design.

use schemars::JsonSchema;
use serde::Deserialize;

use super::motion::PartRef;

/// The longest reason saved with a pair, in characters.
pub const MAX_REASON: usize = 500;

/// Save a pair of parts as touching or overlapping by design, with why: Interference and
/// Clearance then list the pair as intended, apart from the clashes to fix. A pair saved again
/// takes the new reason. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IntendedContactAddParams {
    /// One side: a body's name, or an occurrence's id or name, which means every body under it.
    pub a: PartRef,
    /// The other side, in the same forms.
    pub b: PartRef,
    /// Why the two are meant to meet, such as "soldered to its pad". Not blank.
    #[schemars(length(min = 1, max = 500))]
    pub reason: String,
}

/// Remove a saved pair: the two sides as they were saved, in either order. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IntendedContactRemoveParams {
    /// One side: a body's name, or an occurrence's id or name.
    pub a: PartRef,
    /// The other side.
    pub b: PartRef,
}

/// No parameters: `assembly.intended_contact.list` lists every saved pair.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IntendedContactListParams {}

/// One side of a saved pair.
#[derive(Clone, Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ContactSideInfo {
    /// The body, by its name in the design, when the side is a body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The occurrence's id, when the side is an occurrence (every body under it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<u64>,
    /// The body's or the occurrence's name as the design shows it now.
    pub name: String,
    /// Whether the design still has it. A pair with a side it no longer has matches nothing.
    pub found: bool,
}

/// A saved pair.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct IntendedContactInfo {
    pub a: ContactSideInfo,
    pub b: ContactSideInfo,
    /// Why the two are meant to meet.
    pub reason: String,
}

/// What `assembly.intended_contact.add` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct IntendedContactSaved {
    /// The pair as saved.
    pub contact: IntendedContactInfo,
    /// Whether the pair was saved already and took the new reason.
    pub replaced: bool,
    /// How many pairs the design saves now.
    pub count: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `assembly.intended_contact.remove` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct IntendedContactRemoved {
    /// The pair removed.
    pub removed: IntendedContactInfo,
    /// How many pairs the design saves now.
    pub count: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `assembly.intended_contact.list` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct IntendedContacts {
    /// Every saved pair, in the order saved.
    pub contacts: Vec<IntendedContactInfo>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
