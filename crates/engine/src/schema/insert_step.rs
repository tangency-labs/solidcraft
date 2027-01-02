//! Contract and reply type for `file.insert_step` in `cmd/file.rs` (#14918).
//!
//! The handler reads its parameters from the raw JSON, so each key here reads as the handler
//! reads it and fails with the handler's message. `up` and `names` are the shared types `doc.open`
//! describes, and `matrix` and `tolerance` those of `occurrence.move`. Whether the file is one of
//! the kinds it takes, and whether a `matrix` is a rigid move, stay the handler's to refuse:
//! `matrix::rigid` names what it rejects, in its own words.
//!
//! `path` is optional in the type and required in the schema, so a call without it gets the
//! handler's "`path` is required" rather than the check's wording. The keys the handler does not
//! read for a call are left unread, in the order it looks at them:
//!
//! - anything but `path` for a file whose extension it refuses, which it answers before reading
//!   another key;
//! - `tolerance` without `matrix`, which is where the handler passes it to `matrix::rigid`.
//!
//! `tolerance` itself is read as given, as `occurrence.move` reads it: the schema gives it its
//! shape only where the handler reads it, and `matrix::tolerance` is the one that refuses a bad
//! value, in its own words.
//!
//! A value of the wrong type that the handler reads as if the key were left out (a `name` that is
//! not text) is refused by the contract, as schemas.md has it: that difference is what warn and
//! strict report. A call with several problems may get a different one first in strict than with
//! the check off (the check goes key by key, the handler in its own order), except that a bad
//! `path` is always the first.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use solidcraft_kernel::{StatedCheck, StatedChecks, StatedQuantity, StatedReason, StatedScope, StatedStatus, StatedValue};

use super::check::{located, whole};
use super::component::{ExprMatrixParam, MatrixTolerance};
use super::diagnostics::ProfileReport;
use super::file::{HistoryParam, NamesParam, ReaderParam, UpParam};
use super::types::not_blank_pattern;

/// What `pmi` says when it is neither true nor false; the handler says the same.
pub(crate) const PMI_MESSAGE: &str = "`pmi` must be true (the file's semantic PMI comes in as model annotations) or false";
/// What `folder` says when it is neither true nor false, as `step_options` has it.
const FOLDER_MESSAGE: &str =
    "`folder` must be true (an import that brings more than one item goes into a `Group #N` history folder) or false (no folder)";

/// What `flatten` says when it is neither true nor false; the handler says the same.
pub(crate) const FLATTEN_MESSAGE: &str = "`flatten` must be true (every solid comes in as a body of the import's component, with no subcomponents or joints) or false (the file's assembly structure is kept)";

/// `path` as `path_arg` reads it: text that is not blank and under 4096 bytes, refused with the
/// handler's own message.
fn path_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(path) if crate::cmd::usable_path(&path) => Ok(Some(path)),
        _ => Err(D::Error::custom(whole("`path` is required"))),
    }
}

/// `folder`: true or false, `null` as left out, with the handler's message for anything else.
fn folder_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| D::Error::custom(whole(FOLDER_MESSAGE)))
}

/// `link`: true or false, `null` as left out, with the handler's refusal message.
fn link_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| D::Error::custom(whole("`link` must be a boolean")))
}

/// `pmi`: true or false, `null` as left out, with the handler's message for anything else.
fn pmi_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| D::Error::custom(whole(PMI_MESSAGE)))
}

/// `flatten`: true or false, `null` as left out, with the handler's message for anything else.
fn flatten_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| D::Error::custom(whole(FLATTEN_MESSAGE)))
}

/// What `split_to_files` says when it is neither true nor false.
pub(crate) const SPLIT_TO_FILES_MESSAGE: &str = "`split_to_files` must be a boolean";

/// `split_to_files`: true or false, `null` as left out.
fn split_to_files_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| D::Error::custom(whole(SPLIT_TO_FILES_MESSAGE)))
}

/// `overwrite` with split: true or false, `null` as left out.
fn overwrite_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| D::Error::custom(whole("`overwrite` must be a boolean")))
}

/// What `structure` says when it is neither true nor false.
pub(crate) const STRUCTURE_MESSAGE: &str = "`structure` must be a boolean";

/// `structure` with split: true or false, `null` as left out.
fn structure_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    value.as_bool().map(Some).ok_or_else(|| D::Error::custom(whole(STRUCTURE_MESSAGE)))
}

/// `matrix`: as given, `null` as left out, which is how the handler has it.
fn matrix_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ExprMatrixParam>, D::Error> {
    let value = Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(ExprMatrixParam(value)))
}

/// What `envelope` says when it is not `"box"`, as `insert_step` has it.
pub(crate) const ENVELOPE_MESSAGE: &str = "`envelope` must be \"box\" (a box around the import, kept in its component and hidden) or null (none)";

/// `envelope`: `"box"`, `null` as left out, with the handler's message for anything else.
fn envelope_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(kind) if kind == "box" => Ok(Some(kind)),
        _ => Err(D::Error::custom(whole(ENVELOPE_MESSAGE))),
    }
}

/// The envelopes `file.insert_step` can add.
#[derive(JsonSchema)]
#[allow(dead_code)]
enum EnvelopeParam {
    /// A box around every body of the import, where each is placed.
    #[serde(rename = "box")]
    Box,
}

/// The keys `file.insert_step` reads. See [`InsertStepParams`], which leaves out the keys the
/// handler does not read for the call.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = insert_step_schema)]
pub struct InsertStepKeys {
    // Optional in the type and required in the schema (`insert_step_schema`): left out, the
    // handler refuses the call with its own message.
    /// The file to insert: `.step`, `.stp`, `.stpz` or `.step.gz` (a packed STEP file), `.stpx`
    /// (STEP XML), `.igs`, `.iges`, `.fcstd` or `.3dm` (any case), not blank and fewer than 4096
    /// UTF-8 bytes; also accepts files an installed importer reads.
    #[serde(default, deserialize_with = "path_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub path: Option<String>,
    /// The Import feature's name, and the new component's. Default (also when blank): the root
    /// product's name in the file, else the file's.
    #[serde(default)]
    pub name: Option<String>,
    /// Importer id; applies only to files outside the built-in STEP family.
    #[serde(default)]
    pub format: Option<String>,
    /// Options passed to the importer.
    #[serde(default)]
    pub options: Option<serde_json::Map<String, Value>>,
    /// Importer placement, as component.insert_design accepts it.
    #[serde(default)]
    pub parent: Option<super::component_link::ComponentRef>,
    /// Translation in mm (`[x, y, z]` or `{"x", "y", "z"}`), applied after `up` as
    /// `component.insert_design` accepts it (also with `split_to_files`). Not with `matrix`.
    #[serde(default)]
    pub translate: Option<super::component_link::Translation>,
    /// Importer placement, as component.insert_design accepts it.
    #[serde(default)]
    pub axis: Option<super::types::Direction3>,
    /// Importer placement, as component.insert_design accepts it.
    #[serde(default)]
    pub angle: Option<super::component::MoveAngle>,
    /// Importer placement, as component.insert_design accepts it.
    #[serde(default)]
    pub origin: Option<super::types::Point3>,
    /// Which way is up in the file: `z` (its axes are kept, the default) or `y` (the file has Y
    /// up, so the import's component is turned a quarter turn about X and its Y becomes Z).
    #[serde(default)]
    pub up: Option<UpParam>,
    /// What the file's bodies are named after: `auto` (the default), `solid`, `product` or
    /// `instance`.
    #[serde(default)]
    pub names: Option<NamesParam>,
    /// true puts an assembly's import (one with subcomponents) into a new history folder named
    /// `Group #N`.
    /// Default: false.
    #[serde(default, deserialize_with = "folder_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub folder: Option<bool>,
    /// For a FreeCAD file: its sketches and features rebuilt as SolidCraft features (the
    /// default), or only its solids as one Import feature.
    #[serde(default)]
    pub history: Option<HistoryParam>,
    /// true brings every solid in as a body of the import's own component: no components below
    /// it, no occurrences and no joints, a part the file places several times one body per
    /// placement where the file places it. Each body's name is prefixed with the outermost named
    /// part holding it (`R63: Terminal`), a placeholder name (empty, a bare number, or an
    /// exporter's `… STEP translator …`) giving way to its nearest named product's. Default:
    /// false (the file's assembly structure is kept).
    #[serde(default, deserialize_with = "flatten_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub flatten: Option<bool>,
    /// For a STEP (`.step`, `.stp`), IGES (`.igs`, `.iges`), FreeCAD or Rhino file (ignored for
    /// other files): which reader reads it, `solidcraft` (the default) or `cadmpeg`.
    #[serde(default)]
    pub reader: Option<ReaderParam>,
    /// For a STEP file (`.step`, `.stp`) read by SolidCraft's own reader: import only the body
    /// occurrence with this zero-based index, in the reader's order. A body that cannot be read
    /// keeps its index, and each placement of a repeated part has an index of its own. An index
    /// past the last, or a file or reader that cannot select, is refused. Default: every body.
    #[serde(default)]
    pub body_index: Option<usize>,
    /// For a STEP file read by SolidCraft's own reader: true brings its AP242 semantic PMI in as
    /// model annotations (datums and geometric tolerances on the imported faces and edges, on a
    /// new annotation plane of each component whose bodies have some), as `file.export_step` with
    /// `pmi: true` writes it. Table records appear separately in the reply. Default: false.
    #[serde(default, deserialize_with = "pmi_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub pmi: Option<bool>,
    /// Keep a STEP source link for Update Links (default true). False keeps an independent
    /// copy; without a disk path the web app keeps a copy.
    #[serde(default, deserialize_with = "link_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub link: Option<bool>,
    /// Where the import goes in the active component, as a rigid move applied after `up`: a
    /// row-major 3×4 (12 numbers) or 4×4 (16 numbers) matrix, flat or as rows, as
    /// `occurrence.move` takes it; its translation column may be length expressions that name
    /// parameters, which the import then follows (#8192). The reply gives the placement it
    /// made as `transform`.
    #[serde(default, deserialize_with = "matrix_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<ExprMatrixParam>")]
    pub matrix: Option<ExprMatrixParam>,
    /// With `matrix` only: the largest accepted |RᵀR − I| per entry, above 0 and at most 0.001.
    /// Default: 1e-9. Read nowhere else, and `matrix::rigid` is the one that refuses both.
    #[serde(default)]
    pub tolerance: Option<MatrixTolerance>,
    /// `box` also adds the import's envelope: a Bounding Solid around every body it placed (its
    /// subcomponents' at any depth), in the import's component and axes, named `<component>
    /// Envelope` and hidden. It moves with the import; `inspect.clearance` and
    /// `inspect.interference` check it instead of the parts with `envelopes: true`. Default: none.
    #[serde(default, deserialize_with = "envelope_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<EnvelopeParam>")]
    pub envelope: Option<String>,
    /// On a STEP file (`.step` / `.stp`): true writes each leaf product once as a `.sc` and each
    /// assembly as a `.sc` that links its children, under `split_folder`, then inserts the top
    /// assembly. Mutually exclusive with `flatten`. Default: false.
    #[serde(default, deserialize_with = "split_to_files_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub split_to_files: Option<bool>,
    /// With `split_to_files`: folder for the written `.sc` files. Default: the STEP file's directory.
    #[serde(default)]
    pub split_folder: Option<String>,
    /// With `split_to_files`: replace an existing `.sc` at the same path. Default: false (refused).
    #[serde(default, deserialize_with = "overwrite_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub overwrite: Option<bool>,
    /// With `split_to_files`: true (the default when splitting) keeps each linked assembly's
    /// components, as `component.insert_design` with `structure: true`. False puts every body of
    /// a linked assembly into that one component. Refused without `split_to_files`.
    #[serde(default, deserialize_with = "structure_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub structure: Option<bool>,
}

/// Leaves out the keys the handler does not read for this call, in the order it looks at them.
fn leave_unread(value: &mut Value) {
    let Some(keys) = value.as_object_mut() else { return };
    let Some(path) = keys.get("path").and_then(Value::as_str).filter(|path| crate::cmd::usable_path(path)) else {
        return;
    };
    if !solidcraft_io::is_step_path(path) {
        // A file of another kind is refused before any other key is read.
        for key in [
            "name",
            "up",
            "names",
            "folder",
            "history",
            "flatten",
            "reader",
            "matrix",
            "tolerance",
            "envelope",
            "link",
            "body_index",
            "pmi",
            "split_to_files",
            "split_folder",
            "overwrite",
            "structure",
        ] {
            keys.remove(key);
        }
        return;
    }
    if !keys.get("matrix").is_some_and(|matrix| !matrix.is_null()) {
        // `matrix::tolerance` is read only where `matrix` is.
        keys.remove("tolerance");
    }
}

/// Insert a STEP, IGES, FreeCAD, Rhino or Creo file into the design as an Import base feature, in a new
/// component named after the file and placed in the active component. An assembly's products
/// become nested components held as one rigid group until `component.unlock`, and a part the file
/// places more than once becomes one component with an occurrence per placement; with `flatten` every
/// solid is a body of the import's component instead.
#[derive(Debug)]
pub struct InsertStepParams(pub InsertStepKeys);

impl<'de> Deserialize<'de> for InsertStepParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        // A missing or unusable `path` is the handler's first refusal, whatever else is wrong.
        if let Some(path) = value.as_object().map(|keys| keys.get("path"))
            && !path.and_then(Value::as_str).is_some_and(crate::cmd::usable_path)
        {
            let only = json!({"path": path.cloned().unwrap_or(Value::Null)});
            return super::path_de::deserialize_value::<InsertStepKeys>(&only).map(InsertStepParams).map_err(|e| D::Error::custom(located(&e)));
        }
        leave_unread(&mut value);
        if value.get("matrix").is_some_and(|v| !v.is_null()) && value.get("translate").is_some_and(|v| !v.is_null()) {
            return Err(D::Error::custom(whole("give either matrix or translate, not both")));
        }
        super::path_de::deserialize_value(&value).map(InsertStepParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for InsertStepParams {
    fn schema_name() -> Cow<'static, str> {
        "InsertStepParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = InsertStepKeys::json_schema(generator);
        schema.insert("description".into(), INSERT_STEP.into());
        schema
    }
}

const INSERT_STEP: &str = "Insert a STEP, IGES, FreeCAD, Rhino or Creo file into the design as an Import base feature, in a new component named after the file and placed in the active component. An assembly's products become nested components held as one rigid group until `component.unlock`, and a part the file places more than once becomes one component with an occurrence per placement. With `flatten`, every solid is a body of the import's own component instead, with no subcomponents or joints.";

/// `path` is required, as the handler has it (not blank, fewer than 4096 bytes; `maxLength`
/// counts characters, so 4095 is as close as the schema gets). `tolerance` has its shape only
/// where the handler reads it: with `matrix`, which is the handler's to refuse.
fn insert_step_schema(schema: &mut Schema) {
    super::motion::require(schema, "path");
    let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) else { return };
    props.insert(
        "path".into(),
        json!({
            "description": props.get("path").and_then(|path| path.get("description")).cloned().unwrap_or_default(),
            "type": "string",
            "maxLength": 4095,
            "pattern": not_blank_pattern(),
        }),
    );
    let shape = props.get_mut("tolerance").map(Value::take).unwrap_or_default();
    props.insert("tolerance".into(), json!({"description": shape.get("description").cloned().unwrap_or_default()}));
    schema.insert("anyOf".into(), json!([{"properties": {"matrix": {"type": "null"}}}, {"properties": {"tolerance": shape}}]));
}

/// Built-in files return the STEP reply; importer files return Insert Design's reply.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum InsertPartResult {
    Step(Box<StepInserted>),
    Importer(Box<super::component_link::InsertDesignResult>),
}

/// What `file.insert_step` returns for built-in files.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StepInserted {
    /// The file, as given.
    pub path: String,
    /// The Import feature's id.
    pub feature: u64,
    /// The feature's name.
    pub name: String,
    /// The bodies the import made, by name.
    pub bodies: Vec<String>,
    /// The same names as `bodies`.
    pub created_bodies: Vec<String>,
    /// What the file reader noticed and put right, then each part SMLib's check of the parts
    /// finds needs repair (when the session waits for that check).
    pub warnings: Vec<String>,
    /// A FreeCAD file only: `"features"` when its sketches and features were rebuilt;
    /// `"sketches"` when its solids came in as one Import feature with its sketches beside them;
    /// absent when its solids came in alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<String>,
    /// FreeCAD, with `history: features` or `sketches`: the ids of the features the rebuild added
    /// (with `sketches`, the sketches). STEP XML with more than one part file: every Import feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features_added: Option<Vec<u64>>,
    /// The program the file's header names as writing it.
    pub system: String,
    /// The SHA-256 of the file's exact bytes, as lower-case hex.
    pub content_sha256: String,
    /// The exporter the file names, and which way up its files are known to be (`y` or `z`). Only
    /// for a program whose files are known to need standing up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exporter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exporter_up: Option<String>,
    /// The new component's id.
    pub component: u64,
    /// The new component's name.
    pub component_name: String,
    /// The component's occurrence in the active component; null when it has none.
    pub occurrence: Option<u64>,
    /// How many components were made below it (an assembly's parts and sub-assemblies). Only when
    /// there are some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subcomponents: Option<usize>,
    /// How many occurrences its rigid group holds together. Only when `subcomponents` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rigid_members: Option<usize>,
    /// With `up: y`: the occurrence that was turned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stand_up: Option<u64>,
    /// With `folder: true`: the history folder the import's feature went into. Only for an
    /// assembly's import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<u64>")]
    pub group: Option<solidcraft_doc::ids::ObjectId>,
    /// With `matrix` or `translate` (without `split_to_files`): the import's placement in the
    /// active component after the move, as the design stores a placement: 4 rows of 4 numbers, its
    /// translation in the last row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<[[f64; 4]; 4]>,
    /// With `envelope`: the envelope body's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<String>,
    /// While the profiler records: the import's share of what it recorded, as `diagnostics.profile`
    /// reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// With `split_to_files`: the top assembly (or part) `.sc` that was written and inserted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_root: Option<String>,
    /// With `split_to_files`: every `.sc` written, including `split_root`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_files: Option<Vec<String>>,
    /// The bodies that came in as open surfaces of their faces because no closed solid could be made
    /// of them (they have no volume, so clearance and interference checks cannot see them), each with
    /// why. Only when there are some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surface_bodies: Vec<SurfaceBody>,
    /// For each part the file gives several shapes of, naming all but one as alternatives (a mesh
    /// `LOD_1` beside the exact solid): every shape, and which one the part's bodies come from.
    /// Only for a STEP file that names alternatives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub representations: Vec<StepRepresentation>,
    /// AP242 Edition 4 work instructions, as file-local records for inspection only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_tasks: Vec<StepTask>,
    /// The STEP header the file gives, for `split_to_files` to write into the top-level `.sc` as
    /// `step.import`. Only for a STEP file read by SolidCraft's own reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_import: Option<StepImportHeader>,
    /// With `pmi: true`: what of the file's semantic PMI came in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmi: Option<PmiRead>,
    /// The values the file states to check an import with (a part's volume, surface area, centre, …),
    /// compared with the bodies that came in. Only for a STEP file read whole by SolidCraft's own
    /// reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<FileChecks>,
}

/// What came of the values a STEP file states to check an import with (the CAx-IF validation
/// properties). Each ends as `matches`, `differs` or `not_checked`. A match says that the figures are
/// the same, not that the shape is: different shapes can have the same volume, area and centre.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FileChecks {
    /// Values the bodies that came in match.
    pub matches: usize,
    /// Values they do not match; `warnings` names each.
    pub differs: usize,
    /// Values that were not compared, each with its reason in `rows`.
    pub not_checked: usize,
    /// Parts and assemblies the file states no such value for: nothing about them was checked.
    pub not_stated: usize,
    /// The values: those that differ, then those not checked, then those that match. A list of
    /// more than 200 leaves out those that match, and none is longer than 1000.
    pub rows: Vec<FileCheck>,
    /// How many rows were left out. Only when some were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows_left_out: Option<usize>,
}

/// One value a STEP file states, in mm, mm² or mm³.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FileCheck {
    /// What it is stated for: `part`, `assembly`, `placement` (one placement of a part), `geometry`
    /// (some of a part's geometry, such as one solid) or `unknown` (the file does not say, or it is
    /// for none of these, such as a drawn annotation).
    #[schemars(with = "String")]
    pub scope: StatedScope,
    /// The product names from the file's root to it, at the first place the file puts it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<String>,
    /// `volume`, `surface_area`, `outer_surface_area` (without the walls of inner voids),
    /// `sheet_area` (the surface bodies'), `centre`, `sheet_centre`, `child_count`,
    /// `notional_centre` or `other`.
    #[schemars(with = "String")]
    pub quantity: StatedQuantity,
    /// With `quantity: other`: the file's own name for the value.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The file's value: a number, or [x, y, z] of a centre in the part's own coordinates. Absent
    /// when it was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<FileCheckValue>")]
    pub stated: Option<StatedValue>,
    /// The same, measured on the bodies that came in. Absent when nothing was compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<FileCheckValue>")]
    pub measured: Option<StatedValue>,
    /// How far the two are apart (for a centre, the distance in mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deviation: Option<f64>,
    /// The largest `deviation` that still matches: 0.1 % of the file's value, or of the part's size
    /// for a centre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// `matches`, `differs` or `not_checked`.
    #[schemars(with = "String")]
    pub status: StatedStatus,
    /// Why it was not checked: `unit_not_read`, `value_not_read`, `no_part` (the file does not say
    /// which part it is for), `kind_not_supported`, `scope_not_supported`, `part_not_imported`,
    /// `no_body` (no body it could be a value of came in for the part, or the file hides them all),
    /// `body_open`, `mesh_body`, `inner_shells`, `not_measured` or `too_many`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub reason: Option<StatedReason>,
    /// How many of the file's values the row stands for, when more than one: values that were not
    /// read share one for each part, kind and reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
}

/// A number, or a point as [x, y, z]: what a `FileCheck` compares.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code, reason = "names the schema of the kernel's StatedValue")]
enum FileCheckValue {
    Number(f64),
    Point([f64; 3]),
}

impl FileChecks {
    /// The most rows listed with those that match, and the most listed at all.
    const LISTED: usize = 200;
    const MOST: usize = 1000;

    /// The reply's list of what an import's report says of the values the file states.
    pub fn new(checks: &StatedChecks) -> Self {
        let of = |status| checks.rows.iter().filter(move |r| r.status == status);
        let bad = of(StatedStatus::Differs).chain(of(StatedStatus::NotChecked));
        let matching = if checks.rows.len() > Self::LISTED { 0 } else { usize::MAX };
        let rows: Vec<FileCheck> = bad.chain(of(StatedStatus::Matches).take(matching)).take(Self::MOST).map(FileCheck::new).collect();
        let left_out = checks.rows.len() - rows.len();
        Self {
            matches: checks.count(StatedStatus::Matches),
            differs: checks.count(StatedStatus::Differs),
            not_checked: checks.count(StatedStatus::NotChecked),
            not_stated: checks.not_stated,
            rows,
            rows_left_out: (left_out > 0).then_some(left_out),
        }
    }
}

impl FileCheck {
    fn new(row: &StatedCheck) -> Self {
        Self {
            scope: row.scope,
            path: row.path.clone(),
            quantity: row.quantity,
            name: row.name.clone(),
            stated: row.stated,
            measured: row.measured,
            deviation: row.deviation,
            limit: row.limit,
            status: row.status,
            reason: row.reason,
            count: (row.count != 1).then_some(row.count),
        }
    }
}

/// A supplied task, relationship, condition or target. References never denote design objects.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StepTask {
    /// For STEP XML, the selected part file relative to the assembly. All references stay in that file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
    /// Part 21 entity number within this file.
    pub id: u64,
    /// STEP entity type, including the distinction between concurrent and simultaneous groups.
    pub kind: String,
    /// Literal attributes, including relationship names and condition descriptions.
    pub text: std::collections::BTreeMap<String, String>,
    /// Named references, each with one entity number or the members of a SET in id order.
    pub references: std::collections::BTreeMap<String, Vec<u64>>,
    /// For links in cycles: `loop_return` leaving a loop element, or `unmarked` for a cycle without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle: Option<String>,
    /// Missing and unsupported references or invalid records. Conditions are never evaluated.
    pub issues: Vec<String>,
}

impl StepTask {
    pub(crate) fn from_record(record: &solidcraft_kernel::api::import::StepTaskRecord, source_file: Option<&str>) -> Self {
        Self {
            source_file: source_file.map(str::to_owned),
            id: record.id,
            kind: record.kind.clone(),
            text: record.text.clone(),
            references: record.references.clone(),
            cycle: record.cycle.clone(),
            issues: record.issues.clone(),
        }
    }
}

/// What `file.insert_step` with `pmi: true` brought in of the file's semantic PMI.
#[derive(Debug, Default, Serialize, serde::Deserialize, JsonSchema)]
pub struct PmiRead {
    /// The annotation plane they were put on, on the component of the bodies they are on (the first
    /// of `planes` when several components have some); none when nothing came in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// Every annotation plane made, one on each component that has some. Only when there are several.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planes: Vec<u64>,
    /// Datums added, each on its datum feature's faces or edges.
    pub datums: usize,
    /// Feature control frames added.
    pub tolerances: usize,
    /// Source records of STEP tables, without applying defaults or adding annotations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub table_sources: Vec<PmiTableSource>,
    /// Each datum, tolerance or dimension of the file not brought in, with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_read: Vec<String>,
}

/// One instance of the source file. IDs are local to this file, not model IDs.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PmiTableSource {
    /// STEP instance number.
    pub id: u64,
    /// Long STEP entity name.
    pub kind: String,
    /// Name of the item, representation or relationship.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Description of a text item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// True for a list, false for a set. Absent when unknown or inapplicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ordered: Option<bool>,
    /// A value in its source unit, never an effective tolerance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<PmiTableMeasure>,
    /// Outgoing references, preserving the slots of missing members.
    pub links: Vec<PmiTableLink>,
    /// Source records here that explicitly refer to this one. Empty without a known association.
    pub referenced_by: Vec<u64>,
    /// Why the instance itself is incomplete or ambiguous.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// One link. A target outside the table records may name a dimension, unit, view or shape.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PmiTableLink {
    /// Role within its owner, such as row, cell, dimension or range.
    pub role: String,
    /// File instance number when the slot contains a reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<u64>,
    /// Why this reference is unresolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A measure in the original file, with its own unit.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PmiTableMeasure {
    /// Type of the measure.
    pub quantity: String,
    /// Number before unit conversion.
    pub value: f64,
    /// Source record of the unit.
    pub unit_id: u64,
    /// Stated unit name or SI prefix and base.
    pub unit: String,
}

impl From<solidcraft_kernel::TableSource> for PmiTableSource {
    fn from(record: solidcraft_kernel::TableSource) -> Self {
        Self {
            id: record.id,
            kind: record.kind.to_owned(),
            name: record.name,
            text: record.text,
            ordered: record.ordered,
            measure: record.measure.map(|m| PmiTableMeasure { quantity: m.quantity, value: m.value, unit_id: m.unit_id, unit: m.unit }),
            links: record
                .links
                .into_iter()
                .map(|link| PmiTableLink { role: link.role.to_owned(), target: link.target, problem: link.problem.map(str::to_owned) })
                .collect(),
            referenced_by: record.referenced_by,
            problem: record.problem.map(str::to_owned),
        }
    }
}

/// The STEP header fields a split writes into the top-level `.sc` as `step.import`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StepImportHeader {
    pub file_name: String,
    pub time_stamp: String,
    pub authors: Vec<String>,
    pub organizations: Vec<String>,
    pub authorization: String,
    pub schema: String,
    pub originating_system: String,
    pub preprocessor_version: String,
    pub description: String,
}

/// A body of a STEP file that came in as open surfaces instead of a closed solid.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SurfaceBody {
    /// The body's name, as the import names it (one of `bodies`, before the design numbers repeats).
    pub name: String,
    /// Why no solid could be made of it, as the import's warning says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One shape of a part a STEP file gives several shapes of.
#[derive(Debug, Serialize, serde::Deserialize, JsonSchema)]
pub struct StepRepresentation {
    /// The part's name in the file.
    pub part: String,
    /// The shape's own name in the file (`LOD_1`); left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What the shape is made of.
    pub kind: RepresentationKind,
    /// Whether it came in.
    pub status: RepresentationStatus,
}

/// What a shape of a STEP file is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RepresentationKind {
    /// Exact solids or surfaces.
    Exact,
    /// Triangles only.
    Tessellated,
}

/// Whether a shape of a STEP file came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RepresentationStatus {
    /// The part's bodies were made of it.
    Used,
    /// It shows the same part once more, and is not in the design.
    LeftOut,
}

impl From<&solidcraft_kernel::PartShape> for StepRepresentation {
    fn from(shape: &solidcraft_kernel::PartShape) -> Self {
        Self {
            part: shape.part.clone(),
            name: Some(shape.name.clone()).filter(|name| !name.is_empty()),
            kind: if shape.tessellated { RepresentationKind::Tessellated } else { RepresentationKind::Exact },
            status: if shape.used { RepresentationStatus::Used } else { RepresentationStatus::LeftOut },
        }
    }
}

#[cfg(test)]
#[path = "insert_step_tests.rs"]
mod tests;
