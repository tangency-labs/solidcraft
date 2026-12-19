//! Contracts and result types for the commands in `cmd/motion.rs`.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use solidcraft_doc::motion::StudyEasing;
use solidcraft_geom::Vec3Geom as _;

use super::check::{located, whole};

/// Find where each value of a joint can go before the parts it moves touch another body. The
/// design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FindLimitsParams {
    pub joint: JointRef,
    /// Which value (0 for a revolute's angle). Default: every value of the joint.
    #[serde(default)]
    pub index: Option<u64>,
    /// mm: each stop is bisected until no part moves more than this between the last clear value
    /// and the touching one (above 0, at most 1000). Default: 0.01.
    #[serde(default)]
    pub refine: Option<f64>,
    /// Between samples, in the value's unit (degrees for angles, mm for distances; above 0).
    /// Default: fine enough that no part passes through another between two.
    #[serde(default)]
    pub step: Option<f64>,
    /// The parts checked against each other. Default: every occurrence.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<PartRef>")]
    pub occurrences: Option<Vec<PartRef>>,
    /// The parts that stay: each of `occurrences` is checked only against these.
    #[serde(default)]
    pub against: Option<Vec<PartRef>>,
    /// Check the pairs of the design's contact sets instead (not with `occurrences`).
    #[serde(default)]
    pub contact_sets: Option<bool>,
    /// Pairs left out: `[a, b]`, each an occurrence's id or name; a pair of bodies is left out
    /// when one is under `a` and the other under `b`. Default: none.
    #[serde(default)]
    pub exclude_pairs: Option<Vec<[PartRef; 2]>>,
}

/// A joint by its id (a number) or its name.
#[derive(Debug)]
pub struct JointRef;

impl<'de> Deserialize<'de> for JointRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(_) | Value::String(_) => Ok(JointRef),
            _ => Err(D::Error::custom("must be an id or a name")),
        }
    }
}

impl JsonSchema for JointRef {
    fn schema_name() -> Cow<'static, str> {
        "JointRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A joint's id (a number) or its name.", "type": ["number", "string"]})
    }
}

/// An occurrence by its id (a number) or its name.
#[derive(Debug)]
pub struct PartRef;

impl<'de> Deserialize<'de> for PartRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(_) | Value::String(_) => Ok(PartRef),
            _ => Err(D::Error::custom("an occurrence must be an id or a name")),
        }
    }
}

impl JsonSchema for PartRef {
    fn schema_name() -> Cow<'static, str> {
        "PartRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An occurrence's id (a number) or its name.", "type": ["number", "string"]})
    }
}

/// What stopped one side of a sweep.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Stop {
    /// Two parts touch.
    Contact {
        a: String,
        b: String,
        /// Where they touch (world, mm).
        at: [f64; 3],
        /// Where `a`'s touching body sits in the assembly.
        a_part: Box<PartPlace>,
        /// Where `b`'s touching body sits in the assembly.
        b_part: Box<PartPlace>,
    },
    /// `loop`: a closed loop can no longer close; `limit`: the limit of another of the joint's
    /// values, or of another joint through a motion link; `turn`: no contact within one turn, so the side is a turn from the other;
    /// `range`: no contact within the parts' reach (a distance), so the side has no limit;
    /// `budget`: a time or work budget ran out first, so the side is the last value checked clear.
    Other(Why),
}

/// Why a side stopped short of contact.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    Loop,
    Limit,
    Turn,
    Range,
    Budget,
}

/// Where a body of a reported pair sits in the assembly: in an assembly of copies, which copy.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct PartPlace {
    /// The component the body is in ("" at the top level).
    pub component: String,
    /// The occurrences it is placed through, from the top: their names.
    pub path: Vec<String>,
    /// The same occurrences' ids.
    pub path_ids: Vec<u64>,
}

/// One value's limits.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundLimits {
    /// Which value of the joint.
    pub index: usize,
    /// Its name (angle, distance, …).
    pub dof: String,
    /// `deg` or `mm`.
    pub unit: String,
    /// Where it is now, which the search starts from.
    pub value: f64,
    /// The lowest value clear of contact, or `null` (`min_by` is `range`).
    pub min: Option<f64>,
    /// The highest value clear of contact, or `null` (`max_by` is `range`).
    pub max: Option<f64>,
    pub min_by: Stop,
    pub max_by: Stop,
    /// How far each way the search went: a turn (360) for an angle, the parts' reach for a
    /// distance.
    pub range: f64,
}

/// Two parts already passing into each other where the search starts.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Overlap {
    pub a: String,
    pub b: String,
    /// How deep (mm): the certified lower bound, 0 for a part with no depth bound (such as an
    /// offset face) that shares volume with the other.
    pub depth_mm: f64,
}

/// What `joint.find_limits` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FindLimitsResult {
    pub joint: u64,
    pub name: String,
    pub values: Vec<FoundLimits>,
    pub refine_mm: f64,
    /// `mesh`: distances between the parts' tessellations.
    pub gap_method: String,
    /// How far those can be off: 0 when every face is flat.
    pub gap_tolerance_mm: f64,
    /// How many pairs of parts are checked.
    pub pairs: usize,
    /// Pairs of parts touching where the search starts: they stop it only once they pass into
    /// each other deeper than they start.
    pub touching_at_start: Vec<[String; 2]>,
    /// Pairs of those already passing into each other, deeper than a touch.
    pub overlapping_at_start: Vec<Overlap>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---- Contact (#11949) ----
//
// The contact handlers read their parameters from the raw JSON, so each key here reads as its
// handler reads it and fails with the handler's message. Whether the occurrences and the set
// exist stays the handler's to check.

/// The most occurrences a contact set's list may name, as `cmd/motion.rs`'s `MAX_ITEMS`.
const MAX_OCCURRENCES: usize = 10_000;

/// Turn contact sets on or off: while on, driving a joint or playing a motion study stops where
/// bodies in one contact set would pass through each other. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ContactEnableParams {
    /// Whether contact sets are on. Default: true.
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// No parameters: `contact.enable_all` (every occurrence takes part in contact, as one set),
/// `contact.disable_all` (contact off), `contact.list` and `contact.check` (read only).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ContactNoParams {}

/// Make a contact set: occurrences whose bodies may touch but not pass through each other while
/// joints move. Contact sets are turned on. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = occurrences_required)]
pub struct ContactCreateParams {
    // Optional in the type and required in the schema (`occurrences_required`): left out, the
    // handler refuses it with its own message, not the check's "is required".
    #[serde(default, deserialize_with = "some_occurrences", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKeys")]
    pub occurrences: Option<OccurrenceKeys>,
    /// The set's name. Default: "Contact Set" and the first number no set's name has.
    #[serde(default)]
    pub name: Option<String>,
}

/// Change a contact set: its occurrences, its name, or whether it's suppressed; or delete it. One
/// undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = set_required)]
pub struct ContactEditParams {
    // Required in the schema (`set_required`), optional in the type, as `occurrences` above.
    #[serde(default, deserialize_with = "contact_set", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "contact_set_schema")]
    pub set: Option<Value>,
    /// The set's new occurrences, replacing them all.
    #[serde(default, deserialize_with = "some_occurrences", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKeys")]
    pub occurrences: Option<OccurrenceKeys>,
    /// The set's new name; blank text keeps the name.
    #[serde(default)]
    pub name: Option<String>,
    /// Suppress the set (it stops nothing) or not.
    #[serde(default)]
    pub suppressed: Option<bool>,
    /// Delete the set instead; the other keys are then not used. Default: false.
    #[serde(default)]
    pub delete: Option<bool>,
}

/// A contact set's occurrences, as `cmd/motion.rs`'s `occurrences` reads them: a list of ids or
/// names, with its messages. An occurrence named twice counts once.
#[derive(Clone, Debug, PartialEq)]
pub struct OccurrenceKeys(pub Vec<Value>);

impl<'de> Deserialize<'de> for OccurrenceKeys {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        occurrence_list(Value::deserialize(d)?).map(OccurrenceKeys)
    }
}

impl JsonSchema for OccurrenceKeys {
    fn schema_name() -> Cow<'static, str> {
        "OccurrenceKeys".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Two or more occurrences, each by id (a number) or name; not the root.",
            "type": "array",
            "items": {"type": ["number", "string"]},
            "minItems": 2,
            "maxItems": MAX_OCCURRENCES
        })
    }
}

/// A list of occurrences as `cmd/motion.rs`'s `occurrences` reads it, with its messages: at most
/// 10000, each an id or a name. Anything else, `null` included, isn't a list. Whether each
/// occurrence exists, and that none is the root, stay the handler's to check.
fn occurrence_list<E: serde::de::Error>(v: Value) -> Result<Vec<Value>, E> {
    match v {
        Value::Array(list) if list.len() > MAX_OCCURRENCES => Err(E::custom(whole("too many occurrences"))),
        Value::Array(list) if list.iter().all(|v| v.is_number() || v.is_string()) => Ok(list),
        Value::Array(_) => Err(E::custom(whole("an occurrence must be an id or a name"))),
        _ => Err(E::custom(whole("`occurrences` must list occurrences"))),
    }
}

/// The parts a collision check takes, `occurrences` or `against`, as `checked_pairs` in
/// `cmd/motion_analysis.rs` reads each: through `cmd/motion.rs`'s `occurrences`, so `against`'s
/// messages name `occurrences` too. Unlike [`OccurrenceKeys`], one part is enough: the handler
/// counts the two lists together.
#[derive(Clone, Debug, PartialEq)]
pub struct PartList(pub Vec<Value>);

impl<'de> Deserialize<'de> for PartList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        occurrence_list(Value::deserialize(d)?).map(PartList)
    }
}

impl JsonSchema for PartList {
    fn schema_name() -> Cow<'static, str> {
        "PartList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Occurrences, each by id (a number) or name; not the root.",
            "type": "array",
            "items": {"type": ["number", "string"]},
            "maxItems": MAX_OCCURRENCES
        })
    }
}

/// `occurrences`: given, `null` included, it must be [`OccurrenceKeys`], as the handlers read it
/// whenever the key is there.
fn some_occurrences<'de, D: Deserializer<'de>>(d: D) -> Result<Option<OccurrenceKeys>, D::Error> {
    OccurrenceKeys::deserialize(d).map(Some)
}

/// `set`: an id or a name, with the handler's message for anything else, `null` included.
fn contact_set<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        v @ (Value::Number(_) | Value::String(_)) => Ok(Some(v)),
        _ => Err(D::Error::custom(whole("`set` must be an id or a name"))),
    }
}

fn contact_set_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "The contact set, by id (a number) or name.", "type": ["number", "string"]})
}

/// Adds `key` to the schema's `required` list: for a key the type has optional so that the
/// handler, not the check, refuses it when it's left out.
pub(super) fn require(schema: &mut Schema, key: &str) {
    match schema.get_mut("required") {
        Some(Value::Array(required)) => {
            if !required.iter().any(|k| k == key) {
                required.push(key.into());
            }
        }
        _ => {
            schema.insert("required".into(), Value::Array(vec![key.into()]));
        }
    }
}

fn occurrences_required(schema: &mut Schema) {
    require(schema, "occurrences");
}

fn set_required(schema: &mut Schema) {
    require(schema, "set");
}

/// What `contact.enable_sets`, `contact.enable_all` and `contact.disable_all` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactSwitch {
    /// Whether contact is on.
    pub enabled: bool,
    /// From `contact.enable_all`: always true, every occurrence takes part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all: Option<bool>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `contact.create` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactSetCreated {
    /// The new set's id.
    pub set: u64,
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `contact.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactSetEdited {
    #[serde(flatten)]
    pub change: ContactSetChange,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What an edit did to the set.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ContactSetChange {
    /// The set was deleted.
    Deleted {
        /// Always true.
        deleted: bool,
    },
    /// The set was changed.
    Changed {
        /// The set's id.
        set: u64,
    },
}

/// What `contact.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactSets {
    /// Whether contact is on.
    pub enabled: bool,
    /// Whether every occurrence takes part, as one set, instead of `sets`.
    pub all: bool,
    pub sets: Vec<ContactSetInfo>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A contact set, as the design saves it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactSetInfo {
    pub id: u64,
    pub name: String,
    /// Its occurrences' ids.
    pub occurrences: Vec<u64>,
    /// Present, and true, when the set is suppressed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
}

impl From<&solidcraft_doc::motion::ContactSet> for ContactSetInfo {
    fn from(set: &solidcraft_doc::motion::ContactSet) -> Self {
        ContactSetInfo { id: set.id, name: set.name.clone(), occurrences: set.occurrences.clone(), suppressed: set.suppressed }
    }
}

/// What `contact.check` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactCheck {
    /// The pairs of occurrences in one contact set whose bodies pass through each other now;
    /// none while contact is off.
    pub collisions: Vec<ContactCollision>,
    /// Bodies of an active contact set that were not checked, or only partly, and why: a mesh
    /// body, or one whose tessellation or placement failed (pairs with them are not in
    /// `collisions` whether or not they pass through each other), one with more sample points
    /// than the check tests against another body, where none of those tested found a collision
    /// (the pair is not known to be clear), or under Enable All Contact a body in no component. Absent
    /// when every body was checked whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<ContactUnchecked>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A body `contact.check` could not check.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactUnchecked {
    /// The contact set member (occurrence) the body is in; empty for a body in no component.
    pub occurrence: String,
    /// The body's name.
    pub body: String,
    /// Why, as a stable code: `mesh` (a mesh body), `placement` (its placement could not be
    /// applied), `tessellation` (it could not be tessellated), `partly` (only part of it was
    /// checked: more sample points than the check tests against another body) or
    /// `not_in_component` (Enable All Contact checks the bodies of components; this one is in none).
    pub code: String,
    /// Why it was not checked, in English.
    pub reason: String,
}

/// Two occurrences whose bodies pass through each other.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ContactCollision {
    /// The occurrences' names.
    pub a: String,
    pub b: String,
    /// How deep (mm).
    pub depth_mm: f64,
}

// ---- Motion studies (#12155) ----
//
// `motion.study` reads its parameters from the raw JSON, so each key here reads as the handler
// reads it and fails with its message. Whether the study and each key's joint exist, whether the
// joint has that value, and whether an expression evaluates stay the handler's to check.

/// The most keys a motion study takes, and the most points one key takes.
const MAX_STUDY_KEYS: usize = 1000;
const MAX_KEY_POINTS: usize = 10_000;
const MAX_STUDY_CONFIGS: usize = 256;
const MAX_STUDY_PARAMS: usize = 1024;
/// A point's step, and a value given as a number, are read only while smaller than this in size.
const MAX_POINT_MAGNITUDE: f64 = 1e9;

/// Make a motion study, which drives joints along a timeline of steps: each key gives one value of
/// one joint at some steps, linear in between and held before the first and after the last, with
/// optional step-keyed configuration switches (`configs`) and parameter overrides (`params`). With
/// `study`, change that study instead. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MotionStudyParams {
    /// A study to change, by id (a number) or name; left out, a new one is made.
    #[serde(default, deserialize_with = "some_study", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "study_ref_schema")]
    pub study: Option<Value>,
    /// The study's name; blank text keeps it. Default for a new one: "Motion Study" and the first
    /// number no study's name has.
    #[serde(default)]
    pub name: Option<String>,
    /// How many steps the timeline has: 1 to 100 000 (a fraction rounds). Default for a new one: 100.
    #[serde(default, deserialize_with = "study_steps", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 1, max = 100_000))]
    pub steps: Option<f64>,
    #[serde(default, deserialize_with = "study_keys", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "study_keys_schema")]
    pub keys: Option<Vec<Value>>,
    /// The study's length in seconds (above 0), with `sample_rate_hz`: the timeline then has
    /// `round(duration_s * sample_rate_hz)` steps (1 to 100 000), step `k` being at `k / sample_rate_hz`
    /// seconds. Not with `steps`, unless `steps` is that number. Left out, the study keeps the
    /// length it has.
    #[serde(default, deserialize_with = "study_duration", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "above_zero_schema")]
    pub duration_s: Option<f64>,
    /// Steps per second (above 0). Needed by keys given in time (`time_s`) and by `duration_s`; a
    /// key's step is its time times this rate. Given a new rate on a study that has one, its keys
    /// (unless replaced in the same call) stay at the same seconds. With `file`, the rate the
    /// trajectory is resampled to.
    #[serde(default, deserialize_with = "study_rate", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "above_zero_schema")]
    pub sample_rate_hz: Option<f64>,
    /// A trajectory file (CSV with a header row, or JSON) to make the study's keys from, replacing
    /// them: one key per mapped column, at the times of the file's time column. Not with `keys`,
    /// `steps` or `duration_s`. The file is read inside the folders an agent may use, and asks the
    /// agent chat first.
    #[serde(default)]
    pub file: Option<String>,
    /// With `file`: `csv` or `json`. Default: from the file's extension.
    #[serde(default)]
    pub format: Option<String>,
    /// With `file`: which column drives which joint, `{"<column>": "<joint name or id>"}` (at least
    /// one; the joint's first value).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "columns_schema")]
    pub columns: Option<std::collections::BTreeMap<String, Value>>,
    /// With `file`: the column holding the time in seconds. Default: `time`.
    #[serde(default)]
    pub time_column: Option<String>,
    /// With `file`: each mapped column's unit, `deg` or `rad` for an angle, `mm` or `m` for a
    /// distance. Default: degrees and mm.
    #[serde(default)]
    pub units: Option<std::collections::BTreeMap<String, String>>,
    /// With `file`: subtract each column's first value (a calibration offset). Default: false.
    #[serde(default)]
    pub zero_offset: Option<bool>,
    /// Step-keyed configuration row switches `[{step, config}]`, replacing any the study has.
    #[serde(default, deserialize_with = "study_configs", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "study_configs_schema")]
    pub configs: Option<Vec<Value>>,
    /// Step-keyed parameter overrides `[{step, name, value}]`, replacing any the study has.
    #[serde(default, deserialize_with = "study_params", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "study_params_schema")]
    pub params: Option<Vec<Value>>,
}

/// List the design's motion studies, each with its keys in the units `motion.study` takes, and its
/// associative traces. Nothing is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MotionListParams {}

/// Delete a motion study. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = study_required)]
pub struct MotionStudyDeleteParams {
    // Required in the schema (`study_required`), optional in the type: left out, the handler
    // refuses it with its own message, not the check's "is required".
    #[serde(default, deserialize_with = "some_study", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "study_ref_schema")]
    pub study: Option<Value>,
}

/// `study`: an id or a name, with the handler's message for anything else, `null` included.
pub(super) fn some_study<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        v @ (Value::Number(_) | Value::String(_)) => Ok(Some(v)),
        _ => Err(D::Error::custom(whole("`study` must be an id or a name"))),
    }
}

pub(super) fn study_ref_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The motion study, by id (a number) or name. A number is looked up as an id first, text as a name first.",
        "type": ["number", "string"]
    })
}

fn study_required(schema: &mut Schema) {
    require(schema, "study");
}

/// `steps`: a number from 1 to 100 000, with the handler's message for anything else, `null`
/// included.
fn study_steps<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Value::deserialize(d)?
        .as_f64()
        .filter(|n| n.is_finite() && (1.0..=100_000.0).contains(n))
        .map(Some)
        .ok_or_else(|| D::Error::custom(whole("`steps` must be 1…100000")))
}

/// `duration_s` or `sample_rate_hz`: a number above 0 and below 1e9, with the handler's message for
/// anything else, `null` included.
fn above_zero<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<f64>, D::Error> {
    Value::deserialize(d)?
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0 && *n < 1e9 && (1.0 / *n).is_finite())
        .map(Some)
        .ok_or_else(|| D::Error::custom(whole(format!("`{key}` must be a number above 0"))))
}

fn study_duration<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    above_zero(d, "duration_s")
}

fn study_rate<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    above_zero(d, "sample_rate_hz")
}

fn above_zero_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 1e9})
}

/// `columns`: each file column to a joint, by name (text) or id (a number).
fn columns_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "object", "minProperties": 1, "additionalProperties": {"type": ["number", "string"]}})
}

/// Where a key's point is on the timeline: a step, or a time in seconds (`motion.study` turns it
/// into a step with the study's `sample_rate_hz`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PointAt {
    Step(f64),
    Time(f64),
}

/// A key's point: `[step, value]`, or `{"step": s, "value": v}`, or `{"time_s": t, "value": v}`.
/// Its place, and its value as given (read further by the caller). The messages are the handler's.
pub(crate) fn study_point(point: &Value) -> Result<(PointAt, &Value), String> {
    let number = |x: Option<&Value>| x.and_then(Value::as_f64).filter(|x| x.is_finite() && x.abs() < MAX_POINT_MAGNITUDE);
    let Value::Object(fields) = point else {
        let step = number(point.get(0));
        return match point.get(1).filter(|_| step.is_some()) {
            Some(value) => Ok((PointAt::Step(step.unwrap_or_default()), value)),
            None => Err("points are [step, value]".into()),
        };
    };
    const SHAPE: &str = "a point is [step, value], {\"step\": step, \"value\": value} or {\"time_s\": seconds, \"value\": value}";
    if fields.keys().any(|k| !matches!(k.as_str(), "step" | "time_s" | "value")) {
        return Err(SHAPE.into());
    }
    let value = fields.get("value").ok_or_else(|| String::from(SHAPE))?;
    match (fields.get("step"), fields.get("time_s")) {
        (Some(step), None) => number(Some(step)).map(|x| (PointAt::Step(x), value)).ok_or_else(|| "a point's `step` must be a number".into()),
        (None, Some(time)) => match number(Some(time)) {
            Some(t) if t >= 0.0 => Ok((PointAt::Time(t), value)),
            _ => Err("a point's `time_s` must be a number of 0 or more (seconds)".into()),
        },
        _ => Err(SHAPE.into()),
    }
}

/// Parse `easings` and `curves` segment arrays on one study key, shared with `cmd/motion.rs`.
pub(crate) fn parse_study_segments(key: &Value, seg_count: usize) -> Result<(Vec<StudyEasing>, Vec<Option<String>>), String> {
    let easings = match key.get("easings") {
        None => Vec::new(),
        Some(v) => {
            let list = v.as_array().ok_or("`easings` must be a list of segment easings")?;
            if list.len() > seg_count {
                return Err(format!("`easings` has more entries ({}) than segments ({seg_count})", list.len()));
            }
            let mut out = Vec::with_capacity(list.len());
            for item in list {
                let easing = serde_json::from_value::<StudyEasing>(item.clone())
                    .map_err(|_| "each easing must be `linear`, `ease_in`, `ease_out`, `ease_in_out`, or `step`".to_string())?;
                out.push(easing);
            }
            out
        }
    };
    let curves = match key.get("curves") {
        None => Vec::new(),
        Some(v) => {
            let list = v.as_array().ok_or("`curves` must be a list of segment formula expressions")?;
            if list.len() > seg_count {
                return Err(format!("`curves` has more entries ({}) than segments ({seg_count})", list.len()));
            }
            let mut out = Vec::with_capacity(list.len());
            for item in list {
                match item {
                    Value::Null => out.push(None),
                    Value::String(s) => out.push(Some(s.clone())),
                    _ => return Err("each segment curve must be a formula string or null".into()),
                }
            }
            out
        }
    };
    if (!easings.is_empty() || !curves.is_empty())
        && let Some(points) = key.get("points").and_then(Value::as_array)
    {
        let coords: Vec<(bool, f64)> = points
            .iter()
            .filter_map(|pt| {
                study_point(pt).ok().map(|(at, _)| match at {
                    PointAt::Step(s) => (false, s),
                    PointAt::Time(t) => (true, t),
                })
            })
            .collect();
        if coords.len() == points.len() && coords.windows(2).all(|w| w[0].0 == w[1].0) && coords.windows(2).any(|w| w[1].1 <= w[0].1) {
            return Err("a key with `easings` or `curves` must list `points` in strictly increasing step order".into());
        }
    }
    Ok((easings, curves))
}

/// Why the handler refuses `key`'s shape before looking at the design: its joint, value index,
/// points and values, and optional segment easings/curves, with the handler's messages.
fn study_key_problem(key: &Value) -> Option<String> {
    if !matches!(key.get("joint"), Some(Value::Number(_) | Value::String(_))) {
        return Some("`joint` must be an id or a name".into());
    }
    // The handler reads an index that isn't a whole number as 0; the contract refuses it.
    if key.get("index").is_some_and(|i| i.as_u64().is_none()) {
        return Some("a key's `index` must be a whole number of 0 or more".into());
    }
    let Some(points) = key.get("points").and_then(Value::as_array) else {
        return Some("each key needs `points`: [[step, value], …]".into());
    };
    if points.is_empty() || points.len() > MAX_KEY_POINTS {
        return Some("a key needs 1…10000 points".into());
    }
    for point in points {
        let value = match study_point(point) {
            Ok((_, value)) => value,
            Err(problem) => return Some(problem),
        };
        let readable = match value {
            Value::Number(n) => n.as_f64().is_some_and(|x| x.is_finite() && x.abs() < MAX_POINT_MAGNITUDE),
            Value::String(_) => true,
            _ => false,
        };
        if !readable {
            return Some(format!("a joint value {}", crate::params::expr_problem(Some(value))));
        }
    }
    if let Some(exprs) = key.get("expressions") {
        let Some(arr) = exprs.as_array() else {
            return Some("a key's `expressions` must be a list".into());
        };
        if arr.len() != points.len() {
            return Some("a key's `expressions` must match `points` in length".into());
        }
        if !arr.iter().all(|e| matches!(e, Value::Null | Value::String(_))) {
            return Some("each entry in `expressions` must be a string or null".into());
        }
    }
    parse_study_segments(key, points.len().saturating_sub(1)).err()
}

/// `keys`: a list of at most 1000 keys, each checked as [`study_key_problem`] says. Given, `null`
/// included, it must be a list, as the handler reads it.
fn study_keys<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Value>>, D::Error> {
    let Value::Array(keys) = Value::deserialize(d)? else {
        return Err(D::Error::custom(whole("`keys` must be a list")));
    };
    if keys.len() > MAX_STUDY_KEYS {
        return Err(D::Error::custom(whole("too many keys")));
    }
    if let Some(problem) = keys.iter().find_map(study_key_problem) {
        return Err(D::Error::custom(whole(problem)));
    }
    Ok(Some(keys))
}

/// The schema of `motion.study`'s `keys`. A point's two elements are typed apart
/// (`prefixItems`): the step must be a number, while the value may be a number or an
/// expression. Elements after those two are ignored by the handler, so they are left free.
fn study_keys_schema(_: &mut SchemaGenerator) -> Schema {
    let number = json!({"type": "number", "exclusiveMinimum": -MAX_POINT_MAGNITUDE, "exclusiveMaximum": MAX_POINT_MAGNITUDE});
    json_schema!({
        "description": "The study's keys, replacing any it has (at most 1000). Each drives one value of one joint: `joint` by id or name, `index` the value (0 for a revolute's angle; default 0), `points` as [step, value] pairs (1 to 10 000), a value being degrees for an angle and mm for a distance, or an expression (parameter expressions are stored and re-evaluated on parameter and configuration changes), and optional parallel `expressions` (`null` for plain numbers) so `motion.list` keys round-trip unchanged.",
        "type": "array",
        "maxItems": MAX_STUDY_KEYS,
        "items": {
            "type": "object",
            "required": ["joint", "points"],
            "properties": {
                "joint": {"type": ["number", "string"]},
                "index": {"type": "integer", "minimum": 0},
                "points": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_KEY_POINTS,
                    "items": {
                        "anyOf": [
                            {
                                "type": "array",
                                "minItems": 2,
                                "prefixItems": [
                                    number.clone(),
                                    {"anyOf": [number.clone(), {"type": "string"}]}
                                ]
                            },
                            {
                                "description": "A point in time: `time_s` (seconds, 0 or more; needs the study's `sample_rate_hz`) or `step`, and `value`. A study's points are all by step or all by time.",
                                "type": "object",
                                "required": ["value"],
                                "oneOf": [{"required": ["step"]}, {"required": ["time_s"]}],
                                "properties": {
                                    "step": number,
                                    "time_s": {"type": "number", "minimum": 0, "exclusiveMaximum": MAX_POINT_MAGNITUDE},
                                    "value": {"anyOf": [number, {"type": "string"}]}
                                },
                                "additionalProperties": false
                            }
                        ]
                    }
                },
                "expressions": {
                    "description": "Optional expressions parallel to `points` (`null` for a plain number), matching `motion.list` so listed keys round-trip unchanged.",
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_KEY_POINTS,
                    "items": {"type": ["string", "null"]}
                },
                "easings": {
                    "description": "Per-segment easing curves parallel to consecutive point intervals: `linear` (default), `ease_in`, `ease_out`, `ease_in_out`, or `step`. Requires `points` in strictly increasing step order when non-empty.",
                    "type": "array",
                    "maxItems": MAX_KEY_POINTS,
                    "items": {"enum": ["linear", "ease_in", "ease_out", "ease_in_out", "step"]}
                },
                "curves": {
                    "description": "Per-segment formula expressions evaluated with local `step` and normalized `t` (`0..=1`) plus design parameters, or null to use the segment's easing. Requires `points` in strictly increasing step order when non-empty.",
                    "type": "array",
                    "maxItems": MAX_KEY_POINTS,
                    "items": {"anyOf": [{"type": "null"}, {"type": "string"}]}
                }
            }
        }
    })
}

fn study_easings_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": "array",
        "items": {"enum": ["linear", "ease_in", "ease_out", "ease_in_out", "step"]}
    })
}

fn parse_timeline_step(v: Option<&Value>, label: &str) -> Result<u32, String> {
    let Some(s) = v.and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0 && *x <= 100_000.0 && (*x - x.round()).abs() < 1e-6) else {
        return Err(format!("{label} `step` must be a whole number from 0 to 100000"));
    };
    Ok(s.round() as u32)
}

/// Parses raw JSON entries of `motion.study`'s `configs`, checking shape, bounds, and types.
pub(crate) fn parse_study_configs(items: &[Value]) -> Result<Vec<solidcraft_doc::motion::StudyConfigKey>, String> {
    if items.len() > MAX_STUDY_CONFIGS {
        return Err("too many configuration keys".into());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_object() else {
            return Err("each entry in `configs` must be `{step, config}`".into());
        };
        let step = parse_timeline_step(obj.get("step"), "`configs`")?;
        let Some(config) = obj.get("config").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && s.len() <= 128) else {
            return Err("`configs` entry `config` must be a non-empty string up to 128 bytes".into());
        };
        out.push(solidcraft_doc::motion::StudyConfigKey { step, config: config.to_string() });
    }
    out.sort_by_key(|k| k.step);
    Ok(out)
}

/// Parses raw JSON entries of `motion.study`'s `params`, checking shape, bounds, and types.
pub(crate) fn parse_study_params(items: &[Value]) -> Result<Vec<solidcraft_doc::motion::StudyParamKey>, String> {
    if items.len() > MAX_STUDY_PARAMS {
        return Err("too many parameter keys".into());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_object() else {
            return Err("each entry in `params` must be `{step, name, value}`".into());
        };
        let step = parse_timeline_step(obj.get("step"), "`params`")?;
        let Some(name) = obj.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && s.len() <= 128) else {
            return Err("`params` entry `name` must be a non-empty string up to 128 bytes".into());
        };
        let value = match obj.get("value") {
            Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= 4096 => s.trim().to_string(),
            Some(Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite) => n.to_string(),
            _ => return Err("`params` entry `value` must be a finite number or expression string".into()),
        };
        out.push(solidcraft_doc::motion::StudyParamKey { step, name: name.to_string(), value });
    }
    out.sort_by_key(|k| k.step);
    Ok(out)
}

fn study_configs<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Value>>, D::Error> {
    let Value::Array(items) = Value::deserialize(d)? else {
        return Err(D::Error::custom(whole("`configs` must be a list")));
    };
    if let Err(problem) = parse_study_configs(&items) {
        return Err(D::Error::custom(whole(problem)));
    }
    Ok(Some(items))
}

fn study_params<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Value>>, D::Error> {
    let Value::Array(items) = Value::deserialize(d)? else {
        return Err(D::Error::custom(whole("`params` must be a list")));
    };
    if let Err(problem) = parse_study_params(&items) {
        return Err(D::Error::custom(whole(problem)));
    }
    Ok(Some(items))
}

fn study_configs_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Step-keyed configuration row switches along the study timeline (at most 256).",
        "type": "array",
        "maxItems": MAX_STUDY_CONFIGS,
        "items": {
            "type": "object",
            "required": ["step", "config"],
            "properties": {
                "step": {"type": "integer", "minimum": 0, "maximum": 100_000},
                "config": {"type": "string", "minLength": 1, "maxLength": 128}
            }
        }
    })
}

fn study_params_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Step-keyed parameter overrides along the study timeline (at most 1024).",
        "type": "array",
        "maxItems": MAX_STUDY_PARAMS,
        "items": {
            "type": "object",
            "required": ["step", "name", "value"],
            "properties": {
                "step": {"type": "integer", "minimum": 0, "maximum": 100_000},
                "name": {"type": "string", "minLength": 1, "maxLength": 128},
                "value": {"anyOf": [{"type": "string"}, {"type": "number"}]}
            }
        }
    })
}

/// What `motion.study` returns: the study made or changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionStudySaved {
    /// The study's id.
    pub study: u64,
    pub name: String,
    pub steps: u32,
    /// How many keys it has.
    pub keys: usize,
    /// The study's length in seconds, when it was given in time. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    /// Steps per second, when the study was given in time. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<f64>,
    /// One for each key that asks a joint value for more than its limits allow (how many of its
    /// points do, and the furthest): playing the study holds the value at the limit. Left out
    /// when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `motion.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionStudies {
    pub studies: Vec<MotionStudyInfo>,
    /// The design's associative traces, each `{sketch, motion, samples, error}`: the sketch
    /// (by id) the trace draws into, the motion it follows (a joint's range or a study), how many
    /// samples it takes (`null`: automatic), and why it last failed (`null` when it didn't).
    #[schemars(with = "Vec<serde_json::Map<String, Value>>")]
    pub traces: Vec<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A motion study, in the form `motion.study` takes its keys back unchanged.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionStudyInfo {
    pub id: u64,
    pub name: String,
    pub steps: u32,
    pub keys: Vec<MotionStudyKeyInfo>,
    /// The study's length in seconds, when it was given in time. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    /// Steps per second, when the study was given in time. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<f64>,
    /// Step-keyed configuration row switches. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configs: Vec<StudyConfigKeyInfo>,
    /// Step-keyed parameter overrides. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<StudyParamKeyInfo>,
    /// Expressions in this study that could not currently be evaluated. Left out when every
    /// expression evaluates cleanly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

/// One step-keyed configuration switch of a motion study.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyConfigKeyInfo {
    pub step: u32,
    pub config: String,
}

/// One step-keyed parameter override of a motion study.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyParamKeyInfo {
    pub step: u32,
    pub name: String,
    pub value: String,
}

/// One key of a study.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionStudyKeyInfo {
    /// The joint's id.
    pub joint: u64,
    /// Its name; its id, as text, when the joint is gone.
    pub joint_name: String,
    /// Which of its values.
    pub index: usize,
    /// `deg` for an angle, `mm` for a distance: the unit of the points' values.
    pub unit: String,
    /// [step, value] pairs, evaluated against the current parameters.
    pub points: Vec<[f64; 2]>,
    /// Expressions each point's value follows, parallel to `points` (`null` for a plain number).
    /// Left out when no point of this key follows an expression.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expressions: Vec<Option<String>>,
    /// Per-segment easing (`linear`, `ease_in`, `ease_out`, `ease_in_out`, `step`). Left out when
    /// every segment is `linear`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "study_easings_schema")]
    pub easings: Vec<StudyEasing>,
    /// Per-segment `step`/`t` formula expressions (`null` where easing is used). Left out when no
    /// segment uses a curve formula.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<Option<String>>,
}

/// What `motion.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionStudyDeleted {
    /// The deleted study's name.
    pub deleted: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---- Exploded views (#12501) ----
//
// The exploded view handlers read their parameters from the raw JSON, so each key here reads as
// its handler reads it and fails with its message. Whether an occurrence or a view exists stays
// the handler's to check.

/// Make an exploded view: occurrences moved apart, shown with `explode.show`. The design keeps
/// its placements. One undo step. With `moves`, each occurrence moves as given; otherwise,
/// occupied groups immediately below the common enclosing occurrence move away from their
/// mean centre by `scale` times their offset.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExplodeCreateKeys {
    /// The view's name. Default: "Exploded View" and the first number no view's name has.
    #[serde(default)]
    pub name: Option<String>,
    /// For the automatic view: how far each occupied sibling group moves away from their
    /// mean centre, as a multiple of its offset (a number from -100 to 100). Default: 1.
    /// Not read, and so not checked, when `moves` is given.
    #[serde(default, deserialize_with = "explode_scale", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "explode_scale_schema")]
    pub scale: Option<f64>,
    /// The moves, instead of the automatic view (at most 10 000): each an `occurrence` (by id or
    /// name, or a component's name for its first occurrence) and its `translate`, in mm, as
    /// [x, y, z] or {x, y, z}, less than 1e7 in length. An occurrence named twice is moved by
    /// the last.
    #[serde(default, deserialize_with = "explode_moves", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "explode_moves_schema")]
    pub moves: Option<Vec<Value>>,
}

/// `explode.create`'s parameters: [`ExplodeCreateKeys`], where `scale` is read only without
/// `moves`, as the handler does.
#[derive(Debug)]
pub struct ExplodeCreateParams(pub ExplodeCreateKeys);

impl<'de> Deserialize<'de> for ExplodeCreateParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        // `moves`, even `null`, is what the handler goes by: it never reads `scale` then.
        if let Some(keys) = value.as_object_mut()
            && keys.contains_key("moves")
        {
            keys.remove("scale");
        }
        serde_path_to_error::deserialize(&value).map(ExplodeCreateParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for ExplodeCreateParams {
    fn schema_name() -> Cow<'static, str> {
        "ExplodeCreateParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        ExplodeCreateKeys::json_schema(generator)
    }
}

/// `scale`: a number of at most 100 in size, with the handler's message for anything else,
/// `null` included.
fn explode_scale<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Value::deserialize(d)?
        .as_f64()
        .filter(|x| x.is_finite() && x.abs() <= 100.0)
        .map(Some)
        .ok_or_else(|| D::Error::custom(whole("`scale` must be a number up to 100")))
}

fn explode_scale_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "For the automatic view: how far each occupied sibling group moves away from their mean centre, as a multiple of its offset (a number from -100 to 100). Default: 1. Not read, and so not checked, when `moves` is given.",
        "type": "number",
        "minimum": -100,
        "maximum": 100
    })
}

/// Why the handler refuses `item`, one of `moves`, before looking at the design.
/// The handler also looks each occurrence up as it goes, so a call with an unknown occurrence in
/// an earlier move and a malformed later one gets the handler's "no occurrence" message with the
/// check off and this shape message in strict; both refuse the call.
fn explode_move_problem(item: &Value) -> Option<&'static str> {
    if !matches!(item.get("occurrence"), Some(Value::Number(_) | Value::String(_))) {
        return Some("an occurrence must be an id or a name");
    }
    let translate = item.get("translate").and_then(crate::params::vec3).filter(|v| v.len() < 1e7);
    translate.is_none().then_some("each move needs `translate`: [x, y, z]")
}

/// `moves`: a list of at most 10 000 moves, each checked as [`explode_move_problem`] says. Given,
/// `null` included, it must be a list, as the handler reads it.
fn explode_moves<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Value>>, D::Error> {
    let Value::Array(moves) = Value::deserialize(d)? else {
        return Err(D::Error::custom(whole("`moves` must be a list")));
    };
    if moves.len() > MAX_EXPLODE_ITEMS {
        return Err(D::Error::custom(whole("too many moves")));
    }
    if let Some(problem) = moves.iter().find_map(explode_move_problem) {
        return Err(D::Error::custom(whole(problem)));
    }
    Ok(Some(moves))
}

/// The most moves a view takes, and the most views a design has, as `cmd/motion.rs`'s `MAX_ITEMS`.
const MAX_EXPLODE_ITEMS: usize = 10_000;

fn explode_moves_schema(_: &mut SchemaGenerator) -> Schema {
    let c = json!({"type": "number", "exclusiveMinimum": -1e7, "exclusiveMaximum": 1e7});
    json_schema!({
        "description": "The moves, instead of the automatic view (at most 10 000): each an `occurrence` (by id or name, or a component's name for its first occurrence) and its `translate`, in mm, as [x, y, z] or {x, y, z}, less than 1e7 in length. An occurrence named twice is moved by the last.",
        "type": "array",
        "maxItems": MAX_EXPLODE_ITEMS,
        "items": {
            "type": "object",
            "required": ["occurrence", "translate"],
            "properties": {
                "occurrence": {"type": ["number", "string"]},
                "translate": {
                    "anyOf": [
                        {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                        {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
                    ]
                }
            }
        }
    })
}

/// An exploded view by its id (a number) or its name.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewRef(pub Value);

impl<'de> Deserialize<'de> for ViewRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ (Value::Number(_) | Value::String(_)) => Ok(ViewRef(v)),
            _ => Err(D::Error::custom(whole("`view` must be an id or a name"))),
        }
    }
}

impl JsonSchema for ViewRef {
    fn schema_name() -> Cow<'static, str> {
        "ViewRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An exploded view's id (a number) or its name.", "type": ["number", "string"]})
    }
}

/// Show an exploded view in the model: the occurrences are drawn moved apart, and the design
/// keeps its placements. Without a view (or `none`), show the assembled placement again.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExplodeShowParams {
    /// The view to show, by id (a number) or name. Default: none, which shows the assembled
    /// placement; `null` and the text `none` (in any case) mean the same.
    #[serde(default)]
    pub view: Option<ViewRef>,
}

/// List the design's exploded views. Nothing is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExplodeListParams {}

/// Delete an exploded view. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = view_required)]
pub struct ExplodeDeleteParams {
    // Required in the schema (`view_required`), optional in the type: left out, the handler
    // refuses it with its own message, not the check's "is required". `null` is refused too.
    /// The view to delete, by id (a number) or name.
    #[serde(default, deserialize_with = "some_view", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewRef")]
    pub view: Option<ViewRef>,
}

/// `view`: an id or a name, with the handler's message for anything else, `null` included.
fn some_view<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ViewRef>, D::Error> {
    ViewRef::deserialize(d).map(Some)
}

fn view_required(schema: &mut Schema) {
    require(schema, "view");
}

/// One move of an exploded view.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExplodeMoveInfo {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// How far it moves, in mm (world).
    pub translate: [f64; 3],
}

impl From<&(u64, cad_values::Vec3)> for ExplodeMoveInfo {
    fn from((occurrence, t): &(u64, cad_values::Vec3)) -> Self {
        ExplodeMoveInfo { occurrence: *occurrence, translate: [t.x, t.y, t.z] }
    }
}

/// What `explode.create` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExplodeCreated {
    /// The new view's id.
    pub view: u64,
    pub name: String,
    pub moves: Vec<ExplodeMoveInfo>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `explode.show` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExplodeShown {
    /// The view shown, by id; `null` when the assembled placement is shown.
    pub view: Option<u64>,
    /// The view's name; not there when the assembled placement is shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `explode.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExplodeViews {
    pub views: Vec<ExplodedViewInfo>,
    /// The view shown now (`explode.show`), by id; `null` when the assembled placement is shown.
    pub shown: Option<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// An exploded view, as the design saves it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExplodedViewInfo {
    pub id: u64,
    pub name: String,
    /// [occurrence id, translation in mm] pairs.
    pub moves: Vec<(u64, [f64; 3])>,
}

impl From<&solidcraft_doc::motion::ExplodedView> for ExplodedViewInfo {
    fn from(view: &solidcraft_doc::motion::ExplodedView) -> Self {
        let moves = view.moves.iter().map(|(o, t)| (*o, [t.x, t.y, t.z])).collect();
        ExplodedViewInfo { id: view.id, name: view.name.clone(), moves }
    }
}

/// What `explode.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExplodeDeleted {
    /// The deleted view's name.
    pub deleted: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "motion_tests.rs"]
mod tests;
