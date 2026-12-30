//! `assembly.drag_scope`: what a left drag on a part moves, the Navigation Bar's Drag menu.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a left drag on a part does: `assembly.drag_scope`'s `scope`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DragScope {
    /// Every joint on the part's chain moves (`joint.reach`'s `chain`).
    #[default]
    Assembly,
    /// Only the joints inside the subassembly the part sits in move.
    Subassembly,
    /// Only the part's own joint moves.
    Joint,
    /// In Assemble mode, what sits directly in the active component moves, each subassembly as
    /// one group; what is outside the active component stays.
    Active,
    /// No part moves: the drag selects with a rectangle.
    #[serde(rename = "none")]
    Nothing,
}

impl DragScope {
    /// Every scope, in the order the Navigation Bar's Drag menu lists them.
    pub const ALL: [DragScope; 5] = [DragScope::Assembly, DragScope::Subassembly, DragScope::Joint, DragScope::Active, DragScope::Nothing];

    /// The scope's name, as `scope` takes it.
    pub fn name(self) -> &'static str {
        match self {
            DragScope::Assembly => "assembly",
            DragScope::Subassembly => "subassembly",
            DragScope::Joint => "joint",
            DragScope::Active => "active",
            DragScope::Nothing => "none",
        }
    }

    /// The scope called `name`.
    pub fn parse(name: &str) -> Option<DragScope> {
        DragScope::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// `assembly.drag_scope`: what a left drag on a part does, in any workspace. A setting the window
/// keeps for the session; the design doesn't change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct DragScopeParams {
    /// `assembly` (every joint on the part's chain moves), `subassembly` (only the joints inside
    /// the subassembly it sits in), `joint` (only its own joint), `active` (in Assemble mode, what
    /// sits directly in the active component, each subassembly as one group) or `none` (no part
    /// moves: the drag selects with a rectangle).
    pub scope: DragScope,
}

/// What `assembly.drag_scope` returns: the scope now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DragScopeResult {
    pub scope: DragScope,
}
