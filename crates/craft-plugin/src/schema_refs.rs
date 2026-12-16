//! Shared field definitions: an entry's `input_schema` may say `{"$ref": "#/$defs/name"}` for a
//! definition in its own `$defs` or in the manifest's top-level `$defs`. They are inlined once when
//! the manifest loads, so the dialog, tool schemas, conditions and input checks only ever see the
//! expanded schema. Keys beside a `$ref` (a `default`, a `description`) override the definition's.

use crate::{Result, invalid};
use serde_json::{Map, Value};

/// How many definitions one `$ref` may pass through (refs inside definitions).
const MAX_DEPTH: usize = 16;
/// The most `$ref`s one manifest may expand, so nested shared definitions can't multiply its size.
const MAX_EXPANSIONS: usize = 10_000;
/// The most bytes of definitions (as compact JSON) one manifest may copy in, all refs together, so
/// a few refs to a large definition can't multiply its size either. 8 MiB is 64 times a manifest
/// of 128 KiB.
const MAX_EXPANDED_BYTES: usize = 8 << 20;

/// What expanding a manifest's refs has cost so far.
#[derive(Default)]
struct Spent {
    expansions: usize,
    bytes: usize,
}

/// Counts the bytes written to it.
struct ByteCount(usize);
impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Inline every `$ref` in the entries' input schemas and drop the `$defs` they came from.
/// Returns whether the manifest had any `$defs` or `$ref`.
pub(crate) fn expand(manifest: &mut Value) -> Result<bool> {
    let Some(object) = manifest.as_object_mut() else { return Ok(false) };
    let shared = definitions(object.remove("$defs"), "$defs")?;
    let mut changed = shared.is_some();
    let mut spent = Spent::default();
    let entries = object.get_mut("runtime").and_then(|r| r.get_mut("entries")).and_then(Value::as_array_mut);
    for entry in entries.into_iter().flatten() {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let Some(schema) = entry.get_mut("input_schema").and_then(Value::as_object_mut) else { continue };
        let field = format!("runtime.entries.{name}.input_schema");
        let local = definitions(schema.remove("$defs"), &format!("{field}.$defs"))?;
        changed |= local.is_some();
        let scope = Scope { local: local.as_ref(), shared: shared.as_ref(), field: &field };
        for value in schema.values_mut() {
            changed |= scope.resolve(value, &mut Vec::new(), &mut spent)?;
        }
    }
    Ok(changed)
}

fn definitions(value: Option<Value>, field: &str) -> Result<Option<Map<String, Value>>> {
    match value {
        None => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(_) => Err(invalid(field, "must be an object of named schemas")),
    }
}

struct Scope<'a> {
    local: Option<&'a Map<String, Value>>,
    shared: Option<&'a Map<String, Value>>,
    field: &'a str,
}

impl Scope<'_> {
    /// Inline the refs in `value`; `trail` names the definitions being expanded, to find cycles.
    fn resolve(&self, value: &mut Value, trail: &mut Vec<String>, spent: &mut Spent) -> Result<bool> {
        match value {
            Value::Array(items) => {
                let mut changed = false;
                for item in items {
                    changed |= self.resolve(item, trail, spent)?;
                }
                Ok(changed)
            }
            Value::Object(object) => {
                let mut changed = false;
                if let Some(Value::String(reference)) = object.get("$ref") {
                    let reference = reference.clone();
                    object.remove("$ref");
                    let mut resolved = self.definition(&reference, trail, spent)?;
                    // The keys beside `$ref` win over the shared definition's.
                    resolved.append(object);
                    *object = resolved;
                    changed = true;
                }
                for (key, child) in object.iter_mut() {
                    // Literal values are data, not schemas, even when they hold a "$ref" key.
                    if !matches!(key.as_str(), "const" | "default" | "enum" | "examples" | "x-solidcraft-defaults") {
                        changed |= self.resolve(child, trail, spent)?;
                    }
                }
                Ok(changed)
            }
            _ => Ok(false),
        }
    }

    fn definition(&self, reference: &str, trail: &mut Vec<String>, spent: &mut Spent) -> Result<Map<String, Value>> {
        let Some(name) = reference.strip_prefix("#/$defs/").filter(|n| !n.is_empty() && !n.contains('/')) else {
            return Err(invalid(self.field, format!("\"$ref\": \"{reference}\" must name a definition as \"#/$defs/<name>\"")));
        };
        if trail.iter().any(|t| t == name) {
            return Err(invalid(self.field, format!("\"$ref\": \"{reference}\" refers back to itself through {}", trail.join(" → "))));
        }
        spent.expansions += 1;
        if trail.len() >= MAX_DEPTH || spent.expansions > MAX_EXPANSIONS {
            return Err(invalid(self.field, format!("\"$ref\": \"{reference}\" nests or repeats definitions too much to expand")));
        }
        let found = self.local.and_then(|d| d.get(name)).or_else(|| self.shared.and_then(|d| d.get(name)));
        let Some(Value::Object(definition)) = found else {
            return Err(invalid(self.field, format!("\"$ref\": \"{reference}\" names no schema in the entry's or the manifest's \"$defs\"")));
        };
        let mut size = ByteCount(0);
        serde_json::to_writer(&mut size, definition).map_err(|e| invalid(self.field, e.to_string()))?;
        spent.bytes = spent.bytes.saturating_add(size.0);
        if spent.bytes > MAX_EXPANDED_BYTES {
            return Err(invalid(
                self.field,
                format!(
                    "\"$ref\": \"{reference}\" copies more than {} MiB of definitions in all; refer to large definitions fewer times",
                    MAX_EXPANDED_BYTES >> 20
                ),
            ));
        }
        let mut definition = Value::Object(definition.clone());
        trail.push(name.to_string());
        self.resolve(&mut definition, trail, spent)?;
        trail.pop();
        Ok(match definition {
            Value::Object(definition) => definition,
            _ => Map::new(),
        })
    }
}

/// Choice lists have a budget independent of the manifest and panel layouts.
pub const MAX_CHOICE_FILE_BYTES: usize = 256 * 1024;
pub const MAX_CHOICE_FILES_BYTES: usize = 1024 * 1024;

/// Resolve only schema positions: constants and annotation payloads are data, not schemas.
pub(crate) fn resolve_choice_files(manifest: &mut Value, read: &mut impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Vec<String>> {
    fn visit(value: &mut Value, read: &mut impl FnMut(&str) -> Result<Vec<u8>>, total: &mut usize, files: &mut Vec<String>) -> Result<()> {
        if let Some(choice) = value.get_mut("oneOf")
            && choice.is_object()
        {
            let file = choice.get("file").and_then(Value::as_str).ok_or_else(|| invalid("oneOf.file", "must name a package JSON file"))?.to_owned();
            let refuse = |reason: String| invalid(format!("choices {file}"), reason);
            if choice.as_object().is_none_or(|object| object.len() != 1) {
                return Err(refuse("file cannot be combined with inline choice fields".into()));
            }
            let safe = file.strip_suffix(".json").is_some_and(|stem| crate::images::valid_path(&format!("{stem}.svg")));
            if file.len() > 128 || !safe {
                return Err(refuse("must be a relative .json path inside the package, with no . or .. components".into()));
            }
            let bytes = read(&file).map_err(|e| refuse(e.to_string()))?;
            if bytes.len() > MAX_CHOICE_FILE_BYTES {
                return Err(refuse("choice file exceeds 256 KiB".into()));
            }
            *total = total.saturating_add(bytes.len());
            if *total > MAX_CHOICE_FILES_BYTES {
                return Err(refuse("plugin choice files exceed 1 MiB in total (including repeated uses)".into()));
            }
            let options: Value = serde_json::from_slice(&bytes).map_err(|e| refuse(e.to_string()))?;
            if !options.is_array() {
                return Err(refuse("expected an array of choice options".into()));
            }
            *choice = options;
            files.push(file);
        }
        for key in ["properties", "$defs"] {
            if let Some(children) = value.get_mut(key).and_then(Value::as_object_mut) {
                for child in children.values_mut() {
                    visit(child, read, total, files)?;
                }
            }
        }
        if let Some(items) = value.get_mut("items") {
            visit(items, read, total, files)?;
        }
        // Branches are schemas too: a choice file nested in one is read like any other.
        for key in ["anyOf", "oneOf", "allOf"] {
            if let Some(branches) = value.get_mut(key).and_then(Value::as_array_mut) {
                for branch in branches {
                    visit(branch, read, total, files)?;
                }
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    let mut total = 0usize;
    if let Some(entries) = manifest.pointer_mut("/runtime/entries").and_then(Value::as_array_mut) {
        for entry in entries {
            if let Some(schema) = entry.get_mut("input_schema") {
                visit(schema, read, &mut total, &mut files)?;
            }
        }
    }
    Ok(files)
}
