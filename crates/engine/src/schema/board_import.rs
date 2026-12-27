//! Contract and result types for `file.insert_gerber` in `cmd/board_import.rs` (#12797).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::check::whole;
use super::types::StringList;

/// Insert a printed circuit board into a new component named after the board, in the active
/// component: either from its fabrication files, or a KiCad board, which is read as `doc.open`
/// reads it and linked to the board file (a `.kicad_pcb`, or a `.kicad_pro` standing for its
/// board).
///
/// From a board's fabrication files: the board outline layer (Gerber, RS-274X) and any drill
/// files (Excellon) become a sketch `Outline` on XY with the outline and every drilled hole and
/// routed slot, and one extrude of the board by its thickness as the body `Board`. Closed loops
/// inside the outline are cut-outs. A hole or slot that is not wholly inside the board is skipped
/// with a warning; holes may overlap. The component's properties say which file was which layer
/// (`pcb.outline`, `pcb.drills`, `pcb.<layer>`) and the thickness (`pcb.thickness`).
///
/// Copper, solder-mask and silkscreen layers (Gerber files) are optional. Each is read exactly into
/// hidden sketches in the component (`Top copper`, `Bottom mask`...: the area the layer covers,
/// top layers on the top face, bottom ones on the bottom face, as seen from above), kept for later
/// work such as machining. The board is also given each side's printed look, as an image on the
/// face (`Top print`, `Bottom print`): solder mask, copper under it, bare copper in the chosen
/// finish and the print. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InsertGerberParams {
    /// A board's files as one: a zip, a folder, or any file in the board's folder. Each file's
    /// layer is found from what it says (Gerber X2 attributes, an Excellon header), the job file
    /// (`.gbrjob`, which also gives the thickness and finish when they aren't given) and its name.
    /// With a set, `outline`, `drills` and `layers` name files in it, to use instead of those found.
    #[serde(default)]
    pub set: Option<String>,
    /// The board outline layer, a Gerber file: its path. Give this or `outline_text`.
    #[serde(default)]
    pub outline: Option<String>,
    /// The board outline layer's Gerber text, instead of a file. Give this or `outline`.
    #[serde(default)]
    pub outline_text: Option<String>,
    /// Excellon drill files, by path: one or a list of up to 16 (plated and non-plated holes
    /// often come in separate files). Default: none.
    #[serde(default)]
    pub drills: Option<StringList>,
    /// Excellon drill files' text, instead of or as well as `drills`: one or a list of up to 16.
    #[serde(default)]
    pub drills_text: Option<StringList>,
    /// The board's thickness, in mm: more than 0. A KiCad board takes what `doc.open` takes, at
    /// most 1000; a board built from its files takes at most 20. Default: 1.6, or the board's own.
    #[serde(default, deserialize_with = "thickness")]
    #[schemars(schema_with = "thickness_schema")]
    pub thickness: Option<f64>,
    /// The new component's name. Default: the outline file's name without its extension, or
    /// `Board` for `outline_text`.
    #[serde(default)]
    pub name: Option<String>,
    /// Where the board goes: `file` (the default) keeps the coordinates the files give; `corner`
    /// moves the board so the lower-left corner of the box around its outline is at the origin.
    #[serde(default, deserialize_with = "origin")]
    #[schemars(schema_with = "origin_schema")]
    pub origin: Option<String>,
    /// Copper, solder-mask and silkscreen Gerber files, by path. Default: none.
    #[serde(default)]
    pub layers: Option<Layers>,
    /// The same layers' Gerber text, instead of files; a layer is given once, here or in `layers`.
    #[serde(default)]
    pub layers_text: Option<Layers>,
    /// How copper the solder mask leaves bare looks: `hasl` (tin, silver-grey; the default) or
    /// `enig` (gold).
    #[serde(default, deserialize_with = "finish")]
    #[schemars(schema_with = "finish_schema")]
    pub finish: Option<String>,
    /// A KiCad board only (ignored for a set of fabrication files): the components' 3D models.
    /// Default: true.
    #[serde(default)]
    pub components: Option<bool>,
    /// A KiCad board only: `none`, `overlay` (the default: flat copper just above the board) or
    /// `mesh` (modelled with thickness); true means mesh, false none.
    #[serde(default)]
    pub copper: Option<Value>,
    /// A KiCad board only: `none` (default) or `mesh`, front and back solder mask with openings.
    #[serde(default)]
    pub solder_mask: Option<String>,
    /// A KiCad board only: the silkscreen shapes and text. Default: true.
    #[serde(default)]
    pub silkscreen: Option<bool>,
    /// A KiCad board only: which drilled holes come in: `mounting` (the default), `pads`, `all`
    /// or `none`.
    #[serde(default)]
    pub holes: Option<String>,
    /// A KiCad board only: the substrate's colour, `#rrggbb` or [r, g, b] with values 0-255.
    #[serde(default)]
    pub color: Option<Value>,
    /// A KiCad board only: `brep` (the default: a solid board) or `mesh`.
    #[serde(default)]
    pub representation: Option<String>,
    /// A KiCad board only: STEP component models as `mesh` (the default) or `solid`.
    #[serde(default)]
    pub component_bodies: Option<String>,
}

/// A board's image layers, each optional: a Gerber file's path (or text, in `layers_text`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct Layers {
    /// The top copper layer.
    #[serde(default)]
    pub top_copper: Option<String>,
    /// The bottom copper layer.
    #[serde(default)]
    pub bottom_copper: Option<String>,
    /// The top solder-mask layer (what it draws is where the mask is left open).
    #[serde(default)]
    pub top_mask: Option<String>,
    /// The bottom solder-mask layer.
    #[serde(default)]
    pub bottom_mask: Option<String>,
    /// The top silkscreen (legend) layer.
    #[serde(default)]
    pub top_silk: Option<String>,
    /// The bottom silkscreen layer.
    #[serde(default)]
    pub bottom_silk: Option<String>,
}

/// `hasl` or `enig`, with the handler's message; `null` is `hasl`.
fn finish<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(f) if f == "hasl" || f == "enig" => Ok(Some(f)),
        _ => Err(D::Error::custom(whole("`finish` must be \"hasl\" or \"enig\""))),
    }
}

fn finish_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["hasl", "enig", null]})
}

/// The thickness a KiCad board may take, as `doc.open` reads it.
pub(crate) const KICAD_THICKNESS_MAX: f64 = 1000.0;

/// What a thickness outside the command's range says, in one wording for the check and for both
/// routes of the handler: a set of board files takes at most 20 mm and a KiCad board at most 1000,
/// and the check sees no route, so it names both (#26309).
pub(crate) const THICKNESS_RANGE: &str = "`thickness` must be a number of mm, more than 0 and at most 1000, or at most 20 for a set of board files";

/// The board's thickness as the handler reads it, `null` as the default. The check keeps the range
/// a KiCad board takes, so a board is not refused by the narrower bound of a set of files: the
/// handler refuses more than 20 mm for a set, in the same words, so a value that fails the check
/// reads the same with the check on and off.
fn thickness<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Number(n) if n.as_f64().is_some_and(|t| t > 0.0 && t <= KICAD_THICKNESS_MAX) => Ok(n.as_f64()),
        _ => Err(D::Error::custom(whole(THICKNESS_RANGE))),
    }
}

fn thickness_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": KICAD_THICKNESS_MAX})
}

/// `file` or `corner`, with the handler's message; `null` is `file`.
fn origin<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(o) if o == "file" || o == "corner" => Ok(Some(o)),
        _ => Err(D::Error::custom(whole("`origin` must be \"file\" or \"corner\""))),
    }
}

fn origin_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["file", "corner", null]})
}

/// Look at a board's files before inserting them: which file is which layer, and what the job
/// file says. Nothing changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GerberFilesParams {
    /// A zip, a folder, or any file in the board's folder.
    pub path: String,
}

/// One Gerber or Excellon file of a board's set.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SetFileInfo {
    /// Its name in the set (a path inside a zip), as `file.insert_gerber` takes it.
    pub name: String,
    /// `outline`, `drill`, `top_copper`, `bottom_copper`, `top_mask`, `bottom_mask`, `top_silk`,
    /// `bottom_silk`, or `other` (not used: paste, inner copper, drawings...).
    pub role: String,
}

/// What `file.gerber_files` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct GerberFilesResult {
    /// The zip or folder read.
    pub source: String,
    /// The Gerber and Excellon files found; other files are left out.
    pub files: Vec<SetFileInfo>,
    /// The board's thickness the job file gives, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// The finish the job file gives, when it is one the import draws (`hasl` or `enig`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<String>,
    /// The board's default name: the zip's or the folder's.
    pub name: String,
    /// What was noticed, such as two files for one layer.
    pub warnings: Vec<String>,
}

/// What `file.insert_gerber` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct BoardImportResult {
    /// The new component's id: the board's sketch, extrude and body are in it.
    pub component: u64,
    /// The new component's name: the board's name.
    pub component_name: String,
    /// The new sketch's id (`Outline`): the outline, holes and slots.
    pub sketch: u64,
    /// The extrude's id.
    pub feature: u64,
    /// The board body's name.
    pub body: String,
    /// Every body the extrude made: one per separate board in the outline, usually just one.
    pub bodies: Vec<String>,
    /// How many drilled holes the board has (vias not counted).
    pub holes: usize,
    /// How many vias (holes the drill file marks as vias, or unmarked plated ones of 0.5 mm or
    /// less). They are still holes to drill, each at its size, in the hidden sketch `Vias`; the body
    /// only shows them on its look, not cut, so it stays quick to build.
    #[serde(default)]
    pub vias: usize,
    /// How many routed slots the board has.
    pub slots: usize,
    /// How many holes and slots were left out (outside the board, across its edge, or repeated).
    pub skipped: usize,
    /// The board's thickness, in mm.
    pub thickness: f64,
    /// What was added to the files' coordinates to place the board, [x, y] in mm: [0, 0] with
    /// `origin: file`.
    pub offset: [f64; 2],
    /// The layers' hidden sketches, by id, in the order the layers were given (a large layer
    /// fills more than one).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_sketches: Vec<u64>,
    /// The images laid on the board for its look (`Top print`, `Bottom print`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prints: Vec<String>,
    /// What the readers and the import noticed, worded for a person (things skipped or guessed).
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `file.insert_gerber` returns for a KiCad board: the component the board was read into, and
/// its link to the board file (as `doc.open` makes it when the board is opened as a design of its
/// own).
#[derive(Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct KicadInserted {
    /// The board file read: the path the import was given.
    pub path: String,
    /// The `.kicad_pcb` the board was read from: the file itself, or the board a `.kicad_pro`
    /// stands for.
    pub board_path: String,
    /// The new component's id: the board's feature and its bodies are in it.
    pub component: u64,
    /// The new component's name: the board's, or `name`.
    pub component_name: String,
    /// The board import feature's id: its copper, silkscreen and models.
    pub feature: u64,
    /// The feature's name.
    pub name: String,
    /// The bodies the import made, by name.
    pub bodies: Vec<String>,
    /// The same names as `bodies`.
    pub created_bodies: Vec<String>,
    /// What the board reader and the import noticed, worded for a person (a model that could not
    /// be read, a folder an agent may not use...).
    pub warnings: Vec<String>,
    /// The component's occurrence in the active component; null when it has none.
    pub occurrence: Option<u64>,
    /// How many components were made below it. Only when there are some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subcomponents: Option<usize>,
    /// How many occurrences its rigid group holds together. Only when `subcomponents` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rigid_members: Option<usize>,
    /// Whether the board's substrate is a solid of its own (a second feature), as it is by
    /// default. Only when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_solid: Option<bool>,
}

/// What `file.insert_gerber` returns: a board built from its fabrication files, or a KiCad board.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(untagged)]
pub enum PcbInserted {
    /// A board built from its fabrication files: its sketch, the extrude and the layers' images.
    Files(BoardImportResult),
    /// A KiCad board, read and linked to its file.
    Kicad(KicadInserted),
}
