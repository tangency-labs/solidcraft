//! Contracts and result types for the commands in `cmd/dock.rs`: another Craft app live inside
//! this window, as its own process (docs/docking-protocol.md). The engine holds no window: it
//! checks the request and echoes it, and the window starts or closes the other app and fills in
//! what it did.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Most tool sets a request names, and the longest id of one.
pub const MAX_TOOL_SETS: usize = 32;
pub const MAX_TOOL_SET_ID: usize = 64;

/// A Craft app SolidCraft can open inside its window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DockApp {
    /// FieldCraft: stress and airflow studies of the design.
    #[default]
    Fieldcraft,
}

/// `app.dock.open`: open another Craft app inside this window and show it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DockOpenParams {
    /// Which app. Default: FieldCraft.
    #[serde(default)]
    pub app: Option<DockApp>,
    /// The app's tool sets to show, by id. Default: the app's own choice for running inside another.
    #[serde(default)]
    pub tool_sets: Option<Vec<String>>,
}

/// The longest command name `app.dock.run` passes on.
pub const MAX_COMMAND: usize = 128;

/// `app.dock.run`: run one of the inside app's own commands, from its catalogue
/// (`app.dock.commands`), as its own buttons and scripts run it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DockRunParams {
    /// The command's name in the inside app's catalogue (FieldCraft: `mesh.tet.generate`,
    /// `solve.run`).
    pub command: String,
    /// Its parameters. Default: none.
    #[serde(default)]
    pub params: Option<serde_json::Value>,
    /// How long the inside app has to answer, in ms; past it the run fails as timed out and the
    /// app is told to stop. Default, and most: the control channel's ceiling for a long request.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// `app.dock.commands`: the inside app's catalogue of commands.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DockCommandsParams {}

/// `app.dock.close`: close the app open inside this window.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DockCloseParams {}

/// `app.dock.undock` and `app.dock.dock`: move the app open inside this window into a window of
/// its own, or back.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DockMoveParams {}

/// What the `app.dock.*` commands return. The engine echoes the request it checked; the window
/// fills in what it did. The design is not changed and nothing is added to undo.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct DockReply {
    /// The app asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<DockApp>,
    /// The tool sets asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_sets: Option<Vec<String>>,
    /// From the window: whether the app now runs inside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
    /// Whether the app is in a window of its own (`app.dock.undock`, `app.dock.dock`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undocked: Option<bool>,
    /// From the window: the program it started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The command asked to run (`app.dock.run`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Its parameters, as asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
    /// From the window: the inside app's reply to the command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// From the window: the inside app's catalogue (`app.dock.commands`): each command's name,
    /// title, description, parameter and result schemas, effect, whether it is long, and whether it
    /// can run now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<serde_json::Value>,
}
