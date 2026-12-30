//! The contract and the result type of `engine.formats` (`cmd/formats.rs`): the files this build
//! reads and writes (#36653).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `engine.formats` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FormatsParams {}

/// What `engine.formats` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FormatsResult {
    /// SolidCraft's version.
    pub version: &'static str,
    /// Whether this is the web app, which leaves out what needs files beside the one picked.
    pub browser: bool,
    /// The formats this build reads or writes itself, in the order the app lists them.
    pub formats: Vec<FormatInfo>,
    /// What the installed importer plugins open besides.
    pub plugins: Vec<PluginFormats>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One format.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FormatInfo {
    pub id: &'static str,
    pub label: &'static str,
    /// The endings of its files, without the dot, the usual one first.
    pub extensions: Vec<&'static str>,
    /// How this build opens such a file; null when it doesn't.
    pub read: Option<FormatRead>,
    /// How this build writes one; null when it doesn't.
    pub write: Option<FormatWrite>,
    /// What this build leaves out of the format though the desktop app doesn't, and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out: Option<&'static str>,
}

/// How a file is opened.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FormatRead {
    /// The command that opens it.
    pub command: &'static str,
    /// What it becomes: the usual first, then what a command can ask for instead.
    pub becomes: Vec<Becomes>,
    /// The parameters of the command that this format has.
    pub options: Vec<&'static str>,
}

/// What an opened file becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Becomes {
    /// A design, as it was saved.
    Design,
    /// A drawing, as it was saved.
    Drawing,
    /// Bodies with exact faces and edges.
    ExactBodies,
    /// A circuit board: a design of its own.
    Board,
    /// Bodies made of triangles, which only approximate curved faces.
    MeshBodies,
    /// Measured points, no body.
    PointCloud,
    /// Curves in a sketch.
    Sketch,
}

/// How a file is written.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FormatWrite {
    /// The command that writes it.
    pub command: &'static str,
    /// The command's `format`, when the ending of the path isn't enough.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<&'static str>,
    pub of: WriteOf,
    /// The parameters of the command that this format has.
    pub options: Vec<&'static str>,
}

/// What a written file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WriteOf {
    /// The whole design with its history: it opens again as it was.
    Everything,
    /// The chosen bodies, or all of them.
    Bodies,
    /// The whole design or assembly.
    Design,
    /// What the camera shows.
    View,
}

/// The files one importer plugin opens.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PluginFormats {
    pub name: String,
    pub extensions: Vec<String>,
}
