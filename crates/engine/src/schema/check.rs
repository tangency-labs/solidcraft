//! Contracts, the unknown-key check and the adapter that runs a converted command.

use std::any::TypeId;
#[cfg(not(target_arch = "wasm32"))]
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(not(target_arch = "wasm32"))]
use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, Schema};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::path_de::{PathError, deserialize_value};
use super::record;
use crate::cmd::Run;
use crate::params::bad;
use crate::{Result, Session};

/// How a session treats calls that break a command's contract.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParamCheck {
    /// Nothing is checked; commands behave as they always have.
    #[default]
    Off,
    /// The call runs, and a successful object result gains `param_warnings`.
    Warn,
    /// The call is refused, and nothing runs.
    Strict,
}

impl ParamCheck {
    /// Every level, least checking first.
    pub const ALL: [ParamCheck; 3] = [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict];

    pub fn parse(s: &str) -> Option<ParamCheck> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(ParamCheck::Off),
            "warn" => Some(ParamCheck::Warn),
            "strict" => Some(ParamCheck::Strict),
            _ => None,
        }
    }

    /// The level's word, as [`ParamCheck::parse`] reads it (the control channel's `param_check`).
    pub fn name(self) -> &'static str {
        match self {
            ParamCheck::Off => "off",
            ParamCheck::Warn => "warn",
            ParamCheck::Strict => "strict",
        }
    }
}

/// Precomputed JSON Schemas keyed by `std::any::type_name::<T>()` so `wasm32` builds serve the
/// exact same schemas without compiling ~1,600 `schemars::JsonSchema` generators into the binary.
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PrecomputedSchemas {
    pub input: BTreeMap<String, Value>,
    pub output: BTreeMap<String, Value>,
}

#[doc(hidden)]
pub fn encode_precomputed_schemas(schemas: &PrecomputedSchemas) -> std::result::Result<Vec<u8>, String> {
    let raw = serde_json::to_vec(schemas).map_err(|e| e.to_string())?;
    let mut out = (raw.len() as u64).to_le_bytes().to_vec();
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut enc, &raw).map_err(|e| e.to_string())?;
    out.extend(enc.finish().map_err(|e| e.to_string())?);
    Ok(out)
}

#[doc(hidden)]
pub fn decode_precomputed_schemas(packed: &[u8]) -> std::result::Result<PrecomputedSchemas, String> {
    let raw = crate::packed_text::unpack(packed)?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn precomputed_lookup(is_input: bool, type_name: &str) -> Schema {
    static BUNDLE: OnceLock<PrecomputedSchemas> = OnceLock::new();
    let bundle = BUNDLE.get_or_init(|| {
        const PACKED: &[u8] = include_bytes!("precomputed_schemas.json.z");
        match decode_precomputed_schemas(PACKED) {
            Ok(schemas) => schemas,
            Err(error) => {
                log::error!("invalid embedded precomputed command schemas: {error}");
                PrecomputedSchemas::default()
            }
        }
    });
    let map = if is_input { &bundle.input } else { &bundle.output };
    match map.get(type_name) {
        Some(value) => Schema::try_from(value.clone()).unwrap_or_default(),
        None => {
            log::error!("missing precomputed {} schema for `{type_name}`", if is_input { "input" } else { "output" });
            Schema::default()
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static CAPTURED_SCHEMAS: RefCell<Option<PrecomputedSchemas>> = const { RefCell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
fn record_captured_schema(is_input: bool, type_name: &str, schema: &Schema) {
    CAPTURED_SCHEMAS.with(|slot| {
        if let Some(bundle) = slot.borrow_mut().as_mut() {
            let map = if is_input { &mut bundle.input } else { &mut bundle.output };
            map.entry(type_name.to_string()).or_insert_with(|| schema.clone().to_value());
        }
    });
}

/// Runs `f` while recording every `input_schema_for::<T>()` and `output_schema_for::<T>()` call
/// on this thread so tests and regeneration stay in lockstep with live `schemars`.
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn capture_precomputed_schemas(f: impl FnOnce()) -> PrecomputedSchemas {
    struct Restore(Option<PrecomputedSchemas>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CAPTURED_SCHEMAS.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let previous = CAPTURED_SCHEMAS.with(|slot| slot.borrow_mut().replace(PrecomputedSchemas::default()));
    let _restore = Restore(previous);
    f();
    CAPTURED_SCHEMAS.with(|slot| slot.borrow_mut().take()).unwrap_or_default()
}

/// The JSON Schema (2020-12) of what deserializes into `T`: a command's parameters.
pub fn input_schema_for<T: JsonSchema>() -> Schema {
    #[cfg(target_arch = "wasm32")]
    {
        precomputed_lookup(true, std::any::type_name::<T>())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let schema = SchemaSettings::draft2020_12().for_deserialize().into_generator().into_root_schema_for::<T>();
        record_captured_schema(true, std::any::type_name::<T>(), &schema);
        schema
    }
}

/// The JSON Schema (2020-12) of what `T` serializes to: a command's result.
pub fn output_schema_for<T: JsonSchema>() -> Schema {
    #[cfg(target_arch = "wasm32")]
    {
        precomputed_lookup(false, std::any::type_name::<T>())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let schema = add_common_output_fields(SchemaSettings::draft2020_12().for_serialize().into_generator().into_root_schema_for::<T>());
        record_captured_schema(false, std::any::type_name::<T>(), &schema);
        schema
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn add_common_output_fields(schema: Schema) -> Schema {
    let mut value = schema.clone().to_value();
    // All object replies share optional command-dispatch metadata. Describe it here rather
    // than duplicating a transport field in every operation's domain result type.
    fn common(node: &mut Value) {
        if let Some(object) = node.as_object_mut() {
            if (object.get("type").and_then(Value::as_str) == Some("object") || object.contains_key("properties"))
                && let Some(properties) = object.entry("properties").or_insert_with(|| json!({})).as_object_mut()
            {
                properties
                    .insert("finished_sketch".into(), json!({"type":"string","description":"Name of the sketch finished before this edit started."}));
            }
            for key in ["anyOf", "oneOf", "allOf"] {
                if let Some(branches) = object.get_mut(key).and_then(Value::as_array_mut) {
                    for branch in branches {
                        common(branch);
                    }
                }
            }
        }
    }
    common(&mut value);
    if let Some(definitions) = value.get_mut("$defs").and_then(Value::as_object_mut) {
        for definition in definitions.values_mut() {
            common(definition);
        }
    }
    Schema::try_from(value).unwrap_or(schema)
}

/// The output schema the command `id` publishes: its reply type's (`output`), and for a
/// `sketch.*` command also `created`, the ids it added, which `Session::with_created` puts in
/// every such reply that is an object, whether or not the reply type describes it. A reply type
/// that describes `created` itself keeps its own description.
pub fn published_output_schema(id: &str, output: crate::cmd::SchemaFn) -> Value {
    let mut value = output().to_value();
    if !id.starts_with("sketch.") {
        return value;
    }
    let mut created = output_schema_for::<super::sketch_shapes::Created>().to_value();
    if let Some(o) = created.as_object_mut() {
        o.retain(|key, _| !matches!(key.as_str(), "$schema" | "title"));
        if let Some(properties) = o.get_mut("properties").and_then(Value::as_object_mut) {
            properties.remove("finished_sketch");
        }
        o.insert("description".into(), json!("What the command added to its sketch: the ids the sketch has now and did not before."));
    }
    // A reply object: the root, a branch of it, or a type a branch names by `$ref`.
    fn add(node: &mut Value, created: &Value, refs: &mut Vec<String>) {
        let Some(object) = node.as_object_mut() else { return };
        if let Some(name) = object.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/")) {
            refs.push(name.to_string());
        }
        if (object.get("type").and_then(Value::as_str) == Some("object") || object.contains_key("properties"))
            && let Some(properties) = object.entry("properties").or_insert_with(|| json!({})).as_object_mut()
        {
            properties.entry("created").or_insert_with(|| created.clone());
        }
        for key in ["anyOf", "oneOf", "allOf"] {
            if let Some(branches) = object.get_mut(key).and_then(Value::as_array_mut) {
                for branch in branches {
                    add(branch, created, refs);
                }
            }
        }
    }
    let mut refs = Vec::new();
    add(&mut value, &created, &mut refs);
    for name in refs {
        if let Some(definition) = value.get_mut("$defs").and_then(|d| d.get_mut(&name)) {
            add(definition, &created, &mut Vec::new());
        }
    }
    value
}

/// One way a call breaks a contract.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Issue {
    /// Where: a top-level key (each field type reads its whole value); empty for the whole call.
    pub path: String,
    /// The message, in the engine's style (without the `invalid parameters for …` prefix).
    pub message: String,
    /// For an unknown key, the closest key the command takes.
    pub suggestion: Option<String>,
}

/// A command's typed parameter contract.
pub trait Contract: Sync {
    /// The parameters' JSON Schema.
    fn input_schema(&self) -> Schema;
    /// The top-level keys the command takes.
    fn allowed_keys(&self) -> Arc<BTreeSet<String>>;
    /// Unknown keys and badly shaped parameters in `params`, without running anything.
    fn check(&self, params: &Value) -> Vec<Issue>;
}

/// The contract "the parameters deserialize into `P`". Stateless; `fn() -> P` keeps it
/// `Send + Sync` whatever `P` is.
pub struct TypedContract<P>(PhantomData<fn() -> P>);

impl<P> TypedContract<P> {
    pub const fn new() -> Self {
        TypedContract(PhantomData)
    }
}

impl<P> Default for TypedContract<P> {
    fn default() -> Self {
        Self::new()
    }
}

/// Allowed keys per contract type, worked out once from its schema.
static KEYS: OnceLock<Mutex<HashMap<TypeId, Arc<BTreeSet<String>>>>> = OnceLock::new();

fn allowed_keys_cached(id: TypeId, schema: fn() -> Schema) -> Arc<BTreeSet<String>> {
    let keys = KEYS.get_or_init(Default::default);
    let mut keys = keys.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    keys.entry(id).or_insert_with(|| Arc::new(schema_keys(schema().as_value()))).clone()
}

fn check_with(params: &Value, id: TypeId, schema: fn() -> Schema, validate: fn(&Value) -> std::result::Result<(), PathError>) -> Vec<Issue> {
    let object = match params {
        // `Session::execute` reads `null` as `{}`.
        Value::Null => return Vec::new(),
        Value::Object(o) => o,
        _ => return vec![Issue { path: String::new(), message: "parameters must be an object".into(), suggestion: None }],
    };
    let mut issues = unknown_keys(object, &allowed_keys_cached(id, schema));
    if let Err(e) = validate(params) {
        issues.push(parse_issue(&e));
    }
    issues
}

impl<P: DeserializeOwned + JsonSchema + 'static> Contract for TypedContract<P> {
    fn input_schema(&self) -> Schema {
        input_schema_for::<P>()
    }

    fn allowed_keys(&self) -> Arc<BTreeSet<String>> {
        allowed_keys_cached(TypeId::of::<P>(), input_schema_for::<P>)
    }

    fn check(&self, params: &Value) -> Vec<Issue> {
        check_with(params, TypeId::of::<P>(), input_schema_for::<P>, |v| deserialize_value::<P>(v).map(|_| ()))
    }
}

/// The most keys of one call that are looked at, and the longest key given a suggestion.
#[doc(hidden)]
pub const MAX_KEYS: usize = 64;
const MAX_KEY_LEN: usize = 64;
const MAX_MESSAGE_LEN: usize = 300;
const MAX_WHOLE_LEN: usize = 4096;

/// Marks a deserializer's message as complete as it is (a handler's own wording, such as
/// ``unknown operation `bogus` (…)``), so [`parse_issue`] doesn't put the key in front.
const WHOLE: char = '\u{1}';

/// `message`, marked as complete (see [`WHOLE`]).
pub(crate) fn whole(message: impl std::fmt::Display) -> String {
    format!("{WHOLE}{message}")
}

/// Marks a deserializer's message that the handler gives after the key and a colon, as it is
/// (serde's own wording for a saved reference, such as "missing field `at`", which
/// [`parse_issue`] would otherwise reword).
const KEYED: char = '\u{3}';

/// `message`, to follow the key and a colon as it is (see [`KEYED`]).
pub(crate) fn keyed(message: impl std::fmt::Display) -> String {
    format!("{KEYED}{message}")
}

/// Marks a deserializer's message that carries its own path: an error from a flattened
/// `FeatureCommon`, which serde can't locate. The path (one of its field names) and the error
/// follow as JSON.
const LOCATED: char = '\u{2}';

/// `e`, an error deserializing a flattened `FeatureCommon`, as a deserializer's message that
/// keeps its path, for [`parse_issue`].
pub(crate) fn located(e: &PathError) -> String {
    let located = serde_json::to_string(&(e.path(), e.inner().to_string())).unwrap_or_default();
    format!("{LOCATED}{located}")
}

/// The top-level property names of a schema, following `allOf`/`anyOf`/`oneOf` and `$ref`s
/// into the root's `$defs`.
pub fn schema_keys(root: &Value) -> BTreeSet<String> {
    fn walk(root: &Value, node: &Value, out: &mut BTreeSet<String>, depth: usize) {
        if depth > 16 {
            return;
        }
        if let Some(props) = node.get("properties").and_then(Value::as_object) {
            out.extend(props.keys().cloned());
        }
        for k in ["allOf", "anyOf", "oneOf"] {
            for branch in node.get(k).and_then(Value::as_array).into_iter().flatten() {
                walk(root, branch, out, depth + 1);
            }
        }
        if let Some(name) = node.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/"))
            && let Some(target) = root.get("$defs").and_then(|d| d.get(name))
        {
            walk(root, target, out, depth + 1);
        }
    }
    let mut out = BTreeSet::new();
    walk(root, root, &mut out, 0);
    out
}

/// The keys of `params` that `allowed` doesn't list, each with the closest allowed key.
fn unknown_keys(params: &Map<String, Value>, allowed: &BTreeSet<String>) -> Vec<Issue> {
    let mut issues: Vec<Issue> = params
        .keys()
        .take(MAX_KEYS)
        .filter(|k| !allowed.contains(*k))
        .map(|k| {
            let suggestion = nearest(k, allowed);
            // A hostile key is cut, so errors and warnings stay small.
            let k = truncate(k, MAX_KEY_LEN);
            let message = match &suggestion {
                Some(s) => format!("unknown key `{k}`; did you mean `{s}`?"),
                None => format!("unknown key `{k}`"),
            };
            Issue { path: k, message, suggestion }
        })
        .collect();
    if params.len() > MAX_KEYS {
        issues.push(Issue { path: String::new(), message: format!("too many parameters ({}; at most {MAX_KEYS})", params.len()), suggestion: None });
    }
    issues
}

/// `s` cut to at most `max` bytes, on a character boundary, with `…` when cut.
pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", s.get(..end).unwrap_or_default())
}

/// A refusal, cut where it quotes the caller, whose value or key may be long. When it refuses a
/// name (`unknown`), the names the parser expected after that are the command's own and are what
/// the caller needs, so they stay whole (the paper sizes, the settings a drawing view takes).
/// Any other message is cut as one: the caller's own text may hold the same words.
fn truncate_refusal(message: &str, unknown: bool) -> String {
    let split = unknown.then(|| message.rsplit_once(", expected ")).flatten();
    let Some((quoted, expected)) = split else { return truncate(message, MAX_MESSAGE_LEN) };
    truncate(&format!("{}, expected {expected}", truncate(quoted, MAX_MESSAGE_LEN)), MAX_WHOLE_LEN)
}

/// The allowed key closest to `key`, when it is close enough to be a likely typo. Keys are
/// short, so short keys may be one edit away at most (`x` is not a typo of `to`).
fn nearest(key: &str, allowed: &BTreeSet<String>) -> Option<String> {
    if key.len() > MAX_KEY_LEN {
        return None;
    }
    let key = key.to_ascii_lowercase();
    let near = (key.chars().count() / 3).max(1);
    allowed
        .iter()
        .map(|a| (typo_distance(&key, &a.to_ascii_lowercase()), a))
        .filter(|(d, _)| *d <= near)
        .min_by_key(|(d, _)| *d)
        .map(|(_, a)| a.clone())
}

/// The edits between `a` and `b`, counting a swap of two neighbouring characters as one (as a typo
/// makes it: `dpeth` is one edit from `depth`, where a plain edit distance counts two), else an
/// insertion, a deletion or a change as one each (the optimal string alignment distance).
fn typo_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let mut best = (d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1])).min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

#[cold]
#[inline(never)]
fn read_err(cmd: &str, e: PathError) -> crate::EngineError {
    bad(cmd, parse_issue(&e).message)
}

/// The command `cmd`'s parameters `p` as its contract type `P`, refused in the words the contract
/// check uses, so the handler and the check say the same thing about the same mistake.
pub fn read<P: DeserializeOwned>(cmd: &str, p: &Value) -> Result<P> {
    deserialize_value(p).map_err(|e| read_err(cmd, e))
}

/// A deserialization failure as an issue, in the engine's style.
pub(crate) fn parse_issue(e: &PathError) -> Issue {
    let path = e.path().to_owned();
    let inner = e.inner().to_string();
    // An error from a flattened `FeatureCommon`: its field continues the path.
    let (path, inner) = match inner.strip_prefix(LOCATED).and_then(|r| serde_json::from_str::<(String, String)>(r).ok()) {
        Some((field, inner)) if path.is_empty() => (field, inner),
        Some((field, inner)) => (format!("{path}.{field}"), inner),
        None => (path, inner),
    };
    if let Some(after) = inner.strip_prefix(KEYED) {
        return Issue { path: path.clone(), message: truncate(&format!("`{path}`: {after}"), MAX_WHOLE_LEN), suggestion: None };
    }
    if let Some(complete) = inner.strip_prefix(WHOLE) {
        // The handler's own message, which names the caller's value: in full up to a generous
        // cap, since the contract also checks keys the handler ignores (`side` without `thin`).
        return Issue { path, message: truncate(complete, MAX_WHOLE_LEN), suggestion: None };
    }
    // serde's two refusals of a name, which end in the names it knows.
    let unknown = inner.starts_with("unknown field `") || inner.starts_with("unknown variant `");
    let message = if let Some(field) = inner.strip_prefix("missing field `").and_then(|r| r.split('`').next()) {
        let at = if path.is_empty() { field.to_string() } else { format!("{path}.{field}") };
        return Issue { path: at.clone(), message: truncate(&format!("`{at}` is required"), MAX_MESSAGE_LEN), suggestion: None };
    } else if path.is_empty() {
        inner
    } else if inner.starts_with(&format!("`{path}` ")) {
        // A message that already names the key (a handler's `` `route` must be an id or a name ``).
        inner
    } else if inner.starts_with("must ") {
        format!("`{path}` {inner}")
    } else if let Some((_, expected)) =
        inner.strip_prefix("invalid type: ").or_else(|| inner.strip_prefix("invalid value: ")).and_then(|r| r.rsplit_once(", expected "))
    {
        // serde's wording for the plain types, in the engine's (`thin` must be true or false).
        format!("`{path}` must be {}", type_words(expected))
    } else if let Some(words) = raw_in_words(&path, &inner).filter(|_| inner.starts_with("invalid length ")) {
        words
    } else {
        format!("`{path}`: {inner}")
    };
    Issue { path, message: truncate_refusal(&message, unknown), suggestion: None }
}

/// serde's name for what it expected, in the words a user of the command reads (`f64` is "a number").
fn type_words(expected: &str) -> String {
    match expected {
        "a boolean" => "true or false".into(),
        "a string" => "text".into(),
        "f64" | "f32" => "a number".into(),
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" => "a whole number, 0 or more".into(),
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" => "a whole number".into(),
        "a sequence" => "a list".into(),
        "a map" => "an object".into(),
        "string or map" => "text or an object".into(),
        other => match other.strip_prefix("an array of length ") {
            Some(n) => format!("a list of {n} values"),
            None => other.to_string(),
        },
    }
}

/// The prefix some handlers put before serde's own text.
const HANDLER_PREFIX: &str = "invalid parameters: ";

/// Whether a handler's refusal is serde's own text, which names no parameter
/// ("missing field `x`", "invalid type: string \"a\", expected f64").
pub(crate) fn is_raw_serde(msg: &str) -> bool {
    let msg = msg.strip_prefix(HANDLER_PREFIX).unwrap_or(msg);
    // A handler's own "invalid value: `a.ttf` is a file" is not serde's, which always says what it expected.
    msg.starts_with("invalid type: ")
        || (msg.starts_with("invalid value: ") && msg.contains(", expected "))
        || msg.starts_with("missing field `")
        || msg.starts_with("invalid length ")
}

/// serde's text `raw` about the parameter at `path`, in the engine's words; `None` when it names
/// no parameter to put them to.
fn raw_in_words(path: &str, raw: &str) -> Option<String> {
    if let Some(field) = raw.strip_prefix("missing field `").and_then(|r| r.split('`').next()) {
        let at = if path.is_empty() { field.to_string() } else { format!("{path}.{field}") };
        return Some(format!("`{at}` is required"));
    }
    if path.is_empty() {
        return None;
    }
    if raw.starts_with("invalid length ") {
        return Some(format!("`{path}` has the wrong number of values"));
    }
    let (_, expected) = raw.strip_prefix("invalid type: ").or_else(|| raw.strip_prefix("invalid value: "))?.rsplit_once(", expected ")?;
    Some(format!("`{path}` must be {}", type_words(expected)))
}

/// A handler's raw serde refusal `msg` in the words of the command's contract check (`angle`
/// must be a number (got "x")): the parameter and the value the caller gave. `msg` itself when
/// the contract finds nothing wrong and the text names no key, since then the handler reads the
/// parameters in some way the contract does not describe.
pub(crate) fn reword_raw_serde(contract: Option<&dyn Contract>, p: &Value, msg: String) -> String {
    if !is_raw_serde(&msg) {
        return msg;
    }
    let mut issues = contract.map(|c| c.check(p)).unwrap_or_default();
    // A required key the handler names is the issue to put in words, not an unknown key that the
    // contract lists before it: the caller would fix the typo and meet the missing key next.
    let missing = msg.strip_prefix(HANDLER_PREFIX).unwrap_or(&msg).strip_prefix("missing field `").and_then(|r| r.split('`').next());
    let at = missing.and_then(|f| issues.iter().position(|i| i.path == f || i.message.contains(&format!("missing field `{f}`")))).unwrap_or(0);
    let Some(issue) = (at < issues.len()).then(|| issues.swap_remove(at)) else {
        // The contract has no quarrel (it leaves a required key to the handler): at least say which key.
        return raw_in_words("", msg.strip_prefix(HANDLER_PREFIX).unwrap_or(&msg)).unwrap_or(msg);
    };
    let message = if is_raw_serde(&issue.message) { raw_in_words(&issue.path, &issue.message).unwrap_or(issue.message) } else { issue.message };
    // A contract's own sentence ("expected look, light or frame") keeps no path: the parameter is named first.
    // A path cut at 64 bytes ends in `…` and is not a key of `p`, so no value is read from it.
    let truncated = issue.path.ends_with('…');
    let message = if !issue.path.is_empty() && !truncated && !message.contains(issue.path.as_str()) && !message.ends_with("is required") {
        format!("`{}`: {message}", issue.path)
    } else {
        message
    };
    let given = (!issue.path.is_empty() && !truncated && !issue.path.contains(['.', '[']))
        .then(|| p.get(&issue.path))
        .flatten()
        .filter(|_| !message.ends_with("is required"));
    match given {
        Some(v) => format!("{message} (got {})", truncate(&v.to_string(), 40)),
        None => message,
    }
}

/// What is wrong with `params` for the command `id` by its typed contract: the issues a call gets
/// at [`ParamCheck::Warn`] (the first is the refusal at [`ParamCheck::Strict`]). None for a
/// command without a contract, or an id the registry lacks (a runner in another process may be
/// another version).
pub fn issues(id: &str, params: &Value) -> Vec<Issue> {
    crate::cmd::find_command(id).and_then(|c| c.contract).map(|c| c.check(params)).unwrap_or_default()
}

/// Run `handler` as the command `id`, checking the call against the contract `id` publishes
/// (its [`CommandSpec::contract`](crate::cmd::CommandSpec::contract)), so the contract enforced is
/// always the one described. With the level off and no audit recorder, this is exactly
/// `handler(s, p)`, without looking anything up; a command without a contract just runs.
pub fn run_checked_as(s: &mut Session, p: &Value, id: &str, handler: Run) -> Result<Value> {
    if s.param_check == ParamCheck::Off && !record::enabled() {
        return handler(s, p);
    }
    match crate::cmd::find_command(id).and_then(|c| c.contract) {
        Some(contract) => run_checked(s, p, id, contract, handler),
        None => handler(s, p),
    }
}

/// Run `handler` as the command `id`, checking the call against `contract` as the session's
/// [`ParamCheck`] level asks (see the module docs). With the level off and no audit recorder,
/// this is exactly `handler(s, p)`.
pub fn run_checked(s: &mut Session, p: &Value, id: &str, contract: &dyn Contract, handler: Run) -> Result<Value> {
    let level = s.param_check;
    checked_value(level, p, id, contract, || handler(s, p))
}

/// Check a read-only query against its registered command contract without
/// constructing or cloning an editing session on the caller's thread.
pub fn run_read_query_checked(level: ParamCheck, p: &Value, id: &str, handler: impl FnOnce() -> Result<Value>) -> Result<Value> {
    run_detached_checked(level, p, id, handler)
}

pub(crate) fn run_detached_checked(level: ParamCheck, p: &Value, id: &str, handler: impl FnOnce() -> Result<Value>) -> Result<Value> {
    let Some(contract) = crate::cmd::find_command(id).and_then(|command| command.contract) else { return handler() };
    checked_value(level, p, id, contract, handler)
}

fn checked_value(level: ParamCheck, p: &Value, id: &str, contract: &dyn Contract, handler: impl FnOnce() -> Result<Value>) -> Result<Value> {
    let recording = record::enabled();
    if level == ParamCheck::Off && !recording {
        return handler();
    }
    let issues = contract.check(p);
    if level == ParamCheck::Strict
        && let Some(first) = issues.first()
    {
        if recording {
            record::note(id, &issues, None, p);
        }
        return Err(bad(id, first.message.clone()));
    }
    let result = handler();
    if recording && !issues.is_empty() {
        record::note(id, &issues, Some(&result), p);
    }
    match result {
        Ok(Value::Object(mut o)) if level == ParamCheck::Warn && !issues.is_empty() => {
            // A command that runs another checked command keeps that one's warnings too.
            let mut warnings = match o.remove("param_warnings") {
                Some(Value::Array(inner)) => inner,
                _ => Vec::new(),
            };
            warnings.extend(issues.iter().map(|i| json!(i.message)));
            o.insert("param_warnings".into(), Value::Array(warnings));
            Ok(Value::Object(o))
        }
        other => other,
    }
}
