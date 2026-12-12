//! Contracts and result types for the commands in `cmd/embed.rs`: another Craft app live inside
//! this window, as its own process (docs/embedding-protocol.md). The engine holds no window: it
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
pub enum EmbedApp {
    /// FieldCraft: stress and airflow studies of the design.
    #[default]
    Fieldcraft,
}

/// `app.embed.open`: open another Craft app inside this window and show it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EmbedOpenParams {
    /// Which app. Default: FieldCraft.
    #[serde(default)]
    pub app: Option<EmbedApp>,
    /// The app's tool sets to show, by id. Default: the app's own choice for running inside another.
    #[serde(default)]
    pub tool_sets: Option<Vec<String>>,
}

/// The longest command name `app.embed.run` passes on.
pub const MAX_COMMAND: usize = 128;

/// `app.embed.run`: run one of the inside app's own commands, as its control channel would.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EmbedRunParams {
    /// A method of the inside app's control channel (FieldCraft: `engine.execute`, `job.status`,
    /// `ui.inspect`).
    pub command: String,
    /// Its parameters. Default: none.
    #[serde(default)]
    pub params: Option<serde_json::Value>,
}

/// `app.embed.close`: close the app open inside this window.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EmbedCloseParams {}

/// What the `app.embed.*` commands return. The engine echoes the request it checked; the window
/// fills in what it did. The design is not changed and nothing is added to undo.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct EmbedReply {
    /// The app asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<EmbedApp>,
    /// The tool sets asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_sets: Option<Vec<String>>,
    /// From the window: whether the app now runs inside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
    /// From the window: the program it started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The command asked to run (`app.embed.run`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Its parameters, as asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
    /// From the window: the inside app's reply to the command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
}
