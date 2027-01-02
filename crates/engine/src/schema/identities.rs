//! The contract and reply of `model.identities` (#36632): the lasting ids of a design's parts,
//! faces and requirements.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::inspect::{page_limit, page_offset};

/// List the lasting ids of the design's parts, placements, faces, edges and requirements, and what
/// has none with the reason. A lasting id is a UUID that stays the same from one export to the
/// next, so another system can keep it. Read-only: the design saves neither the key nor the ids.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IdentitiesParams {
    /// The design key the ids are made with: 26 characters of lowercase Crockford base32 (digits
    /// and letters without i, l, o and u), the first 0 to 7. The same key gives the same ids, so
    /// keep it with the design, and use another one for another design.
    #[schemars(length(equal = 26), regex(pattern = "^[0-7][0-9a-hjkmnp-tv-z]{25}$"))]
    pub key: String,
    /// Only this component's items, by its id (0: the design's root). Default: every component's.
    #[serde(default)]
    pub component: Option<u64>,
    /// Only items of these kinds. Default: every kind.
    #[serde(default)]
    pub kinds: Option<Vec<IdentityKind>>,
    /// At most this many entries in `items` and in `without`. Default: all.
    #[serde(default, deserialize_with = "page_limit")]
    #[schemars(range(min = 1))]
    pub limit: Option<usize>,
    /// Skip this many entries first in `items` and in `without`. Default: 0.
    #[serde(default, deserialize_with = "page_offset")]
    pub offset: Option<usize>,
}

/// What an id is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IdentityKind {
    /// A component, whatever its revision.
    Product,
    /// One revision of a component.
    Version,
    /// A placement (occurrence) of a component.
    Placement,
    Face,
    Edge,
    /// A feature control frame on an annotation plane.
    Frame,
    /// A datum feature on an annotation plane.
    Datum,
    /// A dimension on an annotation plane.
    Dimension,
}

/// Where an id comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IdentityOrigin {
    /// Worked out from the design and its key.
    Own,
}

/// Which thing of the design an entry is about.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct IdentityItem {
    pub kind: IdentityKind,
    /// The component it belongs to (0: the design's root); for a placement, the component it
    /// places. A face has one id, however often its component is placed.
    pub component: u64,
    /// The placement, frame or datum by its id, or the annotation plane a dimension is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<u64>,
    /// The body a face or edge is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The name of a component or placement, a version's revision (empty: none given), the name of
    /// a face or edge as `model.faces` and `model.edges` give it, or a dimension's constraint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// For a piece of a split face, or an edge of one: the id the whole face or edge had, which all
    /// its pieces share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<String>,
}

/// Something that has a lasting id.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Identity {
    /// Its lasting id, a UUID.
    pub id: String,
    pub origin: IdentityOrigin,
    #[serde(flatten)]
    pub item: IdentityItem,
}

/// Something without a lasting id: a wrong one would send another system to the wrong face.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct WithoutIdentity {
    /// Why it has none.
    pub reason: String,
    #[serde(flatten)]
    pub item: IdentityItem,
}

/// What `model.identities` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Identities {
    /// What has an id.
    pub items: Vec<Identity>,
    /// What has none.
    pub without: Vec<WithoutIdentity>,
    /// How many entries `items` has without `limit` and `offset`.
    pub items_total: usize,
    /// How many entries `without` has without `limit` and `offset`.
    pub without_total: usize,
    /// Whether more entries of either list follow this page.
    pub truncated: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
