//! Inventory of command inputs advertised by schemars (JSON Schema 2020-12).
//! Nested paths use profile.id, repeated rows use rows[].height, and tuples
//! use point[0]. A field appearing in multiple alternatives is one slot. A
//! mode where that slot is absent must still say why it is inactive.
use crate::NodeId;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Contract {
    pub parameters: BTreeSet<String>,
    pub modes: BTreeSet<NodeId>,
}

impl Contract {
    pub fn from_schema(root: &Value) -> Result<Self, String> {
        let mut result = Self::default();
        let mut remaining = 8192;
        result.modes = result.visit(root, root, "", 0, &mut remaining)?;
        Ok(result)
    }

    fn visit(&mut self, root: &Value, schema: &Value, path: &str, depth: usize, remaining: &mut usize) -> Result<BTreeSet<NodeId>, String> {
        if depth > 32 || *remaining == 0 || path.len() > 1024 {
            return Err(format!("recursive or oversized input schema at {path}"));
        }
        *remaining -= 1;
        if !schema.is_object()
            || schema.get("additionalProperties").is_some_and(|v| v != false)
            || ["patternProperties", "dependentSchemas", "$dynamicRef", "if", "then", "else", "contains", "unevaluatedProperties"]
                .iter()
                .any(|key| schema.get(*key).is_some())
        {
            return Err(format!("cannot enumerate inputs at {path}"));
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
                .and_then(|pointer| root.pointer(pointer))
                .ok_or_else(|| format!("unresolved input reference {reference} at {path}"))?;
            intersect(&mut modes, self.visit(root, target, path, depth + 1, remaining)?)?;
            nested = true;
        }
        for kind in ["allOf", "anyOf", "oneOf"] {
            if let Some(branches) = schema.get(kind) {
                let mut alternatives = BTreeSet::new();
                for branch in branches.as_array().filter(|v| !v.is_empty()).ok_or_else(|| format!("invalid {kind} at {path}"))? {
                    // "One of these must be given" names inputs, it declares none.
                    let known = |name: &Value| name.as_str().is_some_and(|name| schema["properties"].get(name).is_some());
                    let only_required = branch.as_object().filter(|b| b.len() == 1).and_then(|b| b.get("required")?.as_array());
                    if only_required.is_some_and(|names| names.iter().all(known)) {
                        continue;
                    }
                    let branch_modes = self.visit(root, branch, path, depth + 1, remaining)?;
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
                    return Err(format!("ambiguous input name {name:?} at {path}"));
                }
                let key = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                intersect(&mut modes, self.visit(root, child, &key, depth + 1, remaining)?)?;
            }
            nested = true;
        }
        if let Some(tuple) = schema.get("prefixItems") {
            for (index, item) in tuple.as_array().ok_or_else(|| format!("invalid tuple at {path}"))?.iter().enumerate() {
                self.visit(root, item, &format!("{path}[{index}]"), depth + 1, remaining)?;
            }
            nested = true;
        }
        if let Some(item) = schema.get("items").filter(|item| **item != false) {
            self.visit(root, item, &format!("{path}[]"), depth + 1, remaining)?;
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
                return Err(format!("untyped or open-ended input at {path}"));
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Contract;

    /// "One of these two must be given" adds no input and hides none. A branch that takes anything is still refused.
    #[test]
    fn a_branch_that_only_requires_inputs_declares_none() {
        let mut schema = json!({"type": "object", "properties": {"a": {"type": "string"}, "b": {"type": "number"}},
            "anyOf": [{"required": ["a"]}, {"required": ["b"]}]});
        let inputs = Contract::from_schema(&schema).unwrap().parameters;
        assert_eq!(inputs.into_iter().collect::<Vec<_>>(), ["a", "b"]);
        schema["anyOf"][1] = json!({});
        assert!(Contract::from_schema(&schema).is_err());
        schema["anyOf"][1] = json!({"required": ["b"], "type": "object"});
        assert!(Contract::from_schema(&schema).is_err());
        schema["anyOf"][1] = json!({"required": ["c"]});
        assert!(Contract::from_schema(&schema).is_err(), "an input no property declares");
    }
}
