//! Inventory of command inputs advertised by schemars (JSON Schema 2020-12).
//! Nested paths use profile.id, repeated rows use rows[].height, and tuples
//! use point[0]. A field appearing in multiple alternatives is one slot. A
//! mode where that slot is absent must still say why it is inactive. An input
//! whose members no schema lists (a map whose keys the caller makes up, any
//! JSON, one that holds its own kind) is one slot where the modes name it.
use crate::NodeId;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Contract {
    pub parameters: BTreeSet<String>,
    pub modes: BTreeSet<NodeId>,
}

/// Why the members of an input are not known.
enum Unknown {
    /// The schema does not say them all.
    Open(String),
    /// The schema is wrong.
    Invalid(String),
}

impl From<String> for Unknown {
    fn from(why: String) -> Self {
        Self::Invalid(why)
    }
}

impl From<&str> for Unknown {
    fn from(why: &str) -> Self {
        Self::Invalid(why.into())
    }
}

/// The schema being read, and the inputs the modes `name`.
struct Reading<'a> {
    root: &'a Value,
    named: &'a BTreeSet<&'a str>,
    remaining: usize,
}

impl Contract {
    pub fn from_schema(root: &Value, named: &BTreeSet<&str>) -> Result<Self, String> {
        let mut result = Self::default();
        let mut reading = Reading { root, named, remaining: 8192 };
        match result.visit(&mut reading, root, "", 0) {
            Ok(modes) => result.modes = modes,
            Err(Unknown::Open(why) | Unknown::Invalid(why)) => return Err(why),
        }
        Ok(result)
    }

    /// One member of an input: an open one that is named is one slot.
    fn member(&mut self, reading: &mut Reading<'_>, schema: &Value, path: &str, depth: usize) -> Result<BTreeSet<NodeId>, Unknown> {
        let (mut own, remaining) = (Self::default(), reading.remaining);
        match own.visit(reading, schema, path, depth) {
            Ok(modes) => {
                self.parameters.append(&mut own.parameters);
                Ok(modes)
            }
            Err(Unknown::Open(_)) if path != "mode" && reading.named.contains(path) => {
                reading.remaining = remaining;
                self.parameters.insert(path.to_owned());
                Ok(BTreeSet::new())
            }
            Err(why) => Err(why),
        }
    }

    fn visit(&mut self, reading: &mut Reading<'_>, schema: &Value, path: &str, depth: usize) -> Result<BTreeSet<NodeId>, Unknown> {
        if depth > 32 || reading.remaining == 0 || path.len() > 1024 {
            return Err(Unknown::Open(format!("recursive or oversized input schema at {path}")));
        }
        reading.remaining -= 1;
        if !schema.is_object()
            || schema.get("additionalProperties").is_some_and(|v| v != false)
            || ["patternProperties", "dependentSchemas", "$dynamicRef", "if", "then", "else", "contains", "unevaluatedProperties"]
                .iter()
                .any(|key| schema.get(*key).is_some())
        {
            return Err(Unknown::Open(format!("cannot enumerate inputs at {path}")));
        }

        // Only a finite, top-level mode discriminator is authoritative.
        // Never derive modes from captions or the current selection.
        let mut modes = BTreeSet::new();
        if path == "mode" {
            for variants in [schema["enum"].as_array().map(Vec::as_slice), schema.get("const").map(std::slice::from_ref)].into_iter().flatten() {
                let mut constraint = BTreeSet::new();
                for value in variants.iter().filter(|v| !v.is_null()) {
                    let mode = value.as_str().ok_or("mode keys must be strings")?;
                    constraint.insert(NodeId::new(mode).map_err(|e| format!("invalid mode {mode}: {e}"))?);
                }
                intersect(&mut modes, constraint)?;
            }
        }

        let mut nested = false;
        if let Some(reference) = schema.get("$ref") {
            let target = reference
                .as_str()
                .and_then(|r| r.strip_prefix('#'))
                .and_then(|pointer| reading.root.pointer(pointer))
                .ok_or_else(|| format!("unresolved input reference {reference} at {path}"))?;
            intersect(&mut modes, self.visit(reading, target, path, depth + 1)?)?;
            nested = true;
        }
        for kind in ["allOf", "anyOf", "oneOf"] {
            if let Some(branches) = schema.get(kind) {
                let mut alternatives = BTreeSet::new();
                for branch in branches.as_array().filter(|v| !v.is_empty()).ok_or_else(|| format!("invalid {kind} at {path}"))? {
                    let branch_modes = self.visit(reading, branch, path, depth + 1)?;
                    if kind == "allOf" {
                        intersect(&mut modes, branch_modes)?;
                    } else {
                        alternatives.extend(branch_modes);
                    }
                }
                intersect(&mut modes, alternatives)?;
                nested = true;
            }
        }
        if let Some(properties) = schema.get("properties") {
            for (name, child) in properties.as_object().ok_or_else(|| format!("invalid properties at {path}"))? {
                if name.is_empty() || name.trim() != name || name.contains(['.', '[', ']']) {
                    return Err(format!("ambiguous input name {name:?} at {path}").into());
                }
                let key = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                intersect(&mut modes, self.member(reading, child, &key, depth + 1)?)?;
            }
            nested = true;
        }
        if let Some(tuple) = schema.get("prefixItems") {
            for (index, item) in tuple.as_array().ok_or_else(|| format!("invalid tuple at {path}"))?.iter().enumerate() {
                self.visit(reading, item, &format!("{path}[{index}]"), depth + 1)?;
            }
            nested = true;
        }
        if let Some(item) = schema.get("items").filter(|item| **item != false) {
            self.visit(reading, item, &format!("{path}[]"), depth + 1)?;
            nested = true;
        }
        if !nested && schema["type"] != "null" && !schema.get("const").is_some_and(Value::is_null) {
            let scalar = |kind: &Value| matches!(kind.as_str(), Some("string" | "boolean" | "number" | "integer" | "null"));
            if path.is_empty()
                || !(scalar(&schema["type"])
                    || schema["type"].as_array().is_some_and(|a| a.iter().all(scalar))
                    || schema.get("const").is_some()
                    || schema.get("enum").is_some())
            {
                return Err(Unknown::Open(format!("untyped or open-ended input at {path}")));
            }
            self.parameters.insert(path.to_owned());
        }
        Ok(modes)
    }
}

// An empty set carries no finite string discriminator, for example a
// sibling that only declares other fields. Never erase a finite constraint
// by treating disjoint enums as an unconstrained command.
fn intersect(modes: &mut BTreeSet<NodeId>, constraint: BTreeSet<NodeId>) -> Result<(), String> {
    if modes.is_empty() {
        *modes = constraint;
    } else if !constraint.is_empty() {
        modes.retain(|mode| constraint.contains(mode));
        if modes.is_empty() {
            return Err("disjoint mode constraints".into());
        }
    }
    Ok(())
}
