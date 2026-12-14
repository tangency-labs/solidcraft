//! The tools of the apps docked in an app (docs/control-protocol.md, `mcp.docked.call`): how a call
//! to one ended, as the app's reply carries it to the MCP server.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a docked app's tool call ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// The app's MCP `CallToolResult`.
    Result(Value),
    /// The app refused the arguments (the docking protocol's `core.bad_params`).
    BadParams(String),
    /// It stopped on a cancel.
    Cancelled(String),
    /// It failed otherwise: the app's message.
    Failed(String),
}

/// The event a subscribed connection is sent when the tools of the apps docked in the app changed
/// (`mcp.docked.tools` lists them): an app docked, left, or changed its tools.
pub const TOOLS_CHANGED: &str = "mcp.docked_tools.changed";
