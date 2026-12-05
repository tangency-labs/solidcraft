//! The I/O schemas of the saved-route commands: `route.create`, `route.list`, `route.edit`
//! and `route.delete` (part of #3719). Their anchors are `route.check`'s form.

use schemars::{JsonSchema, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::motion::require;
use super::route_check::RouteAnchorParam;

/// `route`: an id or a name, with the handler's message for anything else, `null` included.
fn route_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        v @ (Value::Number(_) | Value::String(_)) => Ok(Some(v)),
        _ => Err(D::Error::custom("`route` must be an id or a name")),
    }
}

fn route_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    json_schema!({"description": "The route, by id (a number) or name.", "type": ["number", "string"]})
}

/// Make a saved cable route from anchors in `route.check`'s form. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteCreateParams {
    /// The route's anchors, in order along it: 2 to 64, as `route.check` takes them. Each is
    /// resolved to the part it sits on and kept as that part sees it.
    pub anchors: Vec<RouteAnchorParam>,
    /// The route's name. Default: "Route" and the first number no route's name has.
    #[serde(default)]
    pub name: Option<String>,
    /// The cable's outside diameter, in mm (above 0). Default: none.
    #[serde(default)]
    pub od: Option<f64>,
}

/// Change a saved route: its name, its outside diameter, or its whole list of anchors. One
/// undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = route_required)]
pub struct RouteEditParams {
    // Optional in the type and required in the schema (`route_required`), as Motion Trace's
    // point: left out, the handler refuses it with its own message.
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
    /// The route's new anchors, replacing them all, in `route.check`'s form. Default: keep them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchors: Option<Vec<RouteAnchorParam>>,
    /// The route's new name; blank text keeps the name.
    #[serde(default)]
    pub name: Option<String>,
    /// The route's new outside diameter, in mm (above 0). Default: keep it.
    #[serde(default)]
    pub od: Option<f64>,
}

/// Delete a saved route. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = route_required)]
pub struct RouteDeleteParams {
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
}

fn route_required(schema: &mut schemars::Schema) {
    require(schema, "route");
}

/// What `route.create` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteCreated {
    /// The new route's id.
    pub route: u64,
    /// The new route's name.
    pub name: String,
    /// How many anchors the route lists.
    pub anchors: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `route.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteEdited {
    /// The route's id, unchanged by the edit.
    pub route: u64,
    /// The route's name.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `route.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteDeleted {
    /// The deleted route's id.
    pub route: u64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One anchor of a listed route: where it sits now, or why it cannot be read.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RouteAnchorShown {
    /// The anchor resolves: the occurrence it sits on, by name, and its world point.
    At {
        /// The anchor's place in the route's list (0 first).
        anchor: usize,
        /// The occurrence the anchor sits on, by name ("root" for the root).
        occurrence: String,
        /// The anchor's world point, in mm, where the design places its part.
        at: [f64; 3],
    },
    /// The anchor is broken: its part was deleted, suppressed, reparented or replaced, or the
    /// linked source under it was re-read. The route keeps it until it is re-attached.
    Broken {
        /// The anchor's place in the route's list (0 first).
        anchor: usize,
        reason: RouteAnchorBroken,
    },
}

/// Why a saved route's anchor is broken.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteAnchorBroken {
    /// The occurrence path no longer resolves: an instance on it is gone, suppressed, or no
    /// longer under the one before it.
    Path,
    /// The path now places a different component than the anchor was made on: the part was
    /// replaced.
    Component,
    /// The linked source under the anchor changed: the part was re-sourced. Re-attach the
    /// anchor to accept the new source.
    Source,
}

/// One listed route.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteShown {
    /// The route's id.
    pub route: u64,
    /// The route's name.
    pub name: String,
    /// The route's outside diameter, in mm, or `null`: none was given.
    pub od: Option<f64>,
    /// The route's anchors, in order, each with where it sits or why it cannot be read.
    pub anchors: Vec<RouteAnchorShown>,
}

/// What `route.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteListed {
    /// The design's routes.
    pub routes: Vec<RouteShown>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "routes_tests.rs"]
mod tests;
