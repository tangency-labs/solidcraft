//! Inventory of command inputs advertised by schemars (JSON Schema 2020-12).
//! Nested paths use profile.id, repeated rows use rows[].height, and tuples
//! use point[0]. A field appearing in multiple alternatives is one slot. A
//! mode where that slot is absent must still say why it is inactive.
use crate::NodeId;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Contract {
    pub parameters: BTreeSet<String>,
    pub modes: BTreeSet<NodeId>,
}

impl Contract {
    pub fn from_schema(root: &Value) -> Result<Self, String> {
        let mut result = Self::default();
        let mut remaining = 8192;
        if let Modes::Finite(modes) = result.visit(root, root, "", 0, &mut remaining)? {
            if modes.is_empty() {
                return Err("disjoint mode constraints".into());
            }
            result.modes = modes;
        }
        Ok(result)
    }

    fn visit(&mut self, root: &Value, schema: &Value, path: &str, depth: usize, remaining: &mut usize) -> Result<Modes, String> {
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
        let mut modes = Modes::Absent;
        if path == "mode" {
            for variants in [schema["enum"].as_array().map(Vec::as_slice), schema.get("const").map(std::slice::from_ref)].into_iter().flatten() {
                let mut constraint = BTreeSet::new();
                for value in variants.iter().filter(|v| !v.is_null()) {
                    let mode = value.as_str().ok_or("mode keys must be strings")?;
                    constraint.insert(NodeId::new(mode).map_err(|e| format!("invalid mode {mode}: {e}"))?);
                }
                if !constraint.is_empty() {
                    modes.intersect(Modes::Finite(constraint));
                }
            }
        }

        let mut nested = false;
        if let Some(reference) = schema.get("$ref") {
            let target = reference
                .as_str()
                .and_then(|r| r.strip_prefix('#'))
                .and_then(|pointer| root.pointer(pointer))
                .ok_or_else(|| format!("unresolved input reference {reference} at {path}"))?;
            modes.intersect(self.visit(root, target, path, depth + 1, remaining)?);
            nested = true;
        }
        for kind in ["allOf", "anyOf", "oneOf"] {
            if let Some(branches) = schema.get(kind) {
                let mut alternatives = Vec::new();
                for branch in branches.as_array().filter(|v| !v.is_empty()).ok_or_else(|| format!("invalid {kind} at {path}"))? {
                    let branch_modes = self.visit(root, branch, path, depth + 1, remaining)?;
                    if kind == "allOf" {
                        modes.intersect(branch_modes);
                    } else {
                        alternatives.push(branch_modes);
                    }
                }
                // Object branches may also be distinguished by other fields.
                // Count exclusive matches only on the discriminator itself.
                modes.intersect(Modes::alternatives(alternatives, kind == "oneOf" && path == "mode"));
                nested = true;
            }
        }
        if let Some(properties) = schema.get("properties") {
            for (name, child) in properties.as_object().ok_or_else(|| format!("invalid properties at {path}"))? {
                if name.is_empty() || name.trim() != name || name.contains(['.', '[', ']']) {
                    return Err(format!("ambiguous input name {name:?} at {path}"));
                }
                let key = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                modes.intersect(self.visit(root, child, &key, depth + 1, remaining)?);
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
            if path == "mode"
                && schema.get("enum").is_none()
                && schema.get("const").is_none()
                && (schema["type"] == "string" || schema["type"].as_array().is_some_and(|types| types.iter().any(|ty| ty == "string")))
            {
                modes = Modes::Open(BTreeSet::new());
            }
            self.parameters.insert(path.to_owned());
        }
        Ok(modes)
    }
}

// A nullable or absent alternative adds no string names. Open carries
// exclusions, so a later allOf can narrow an open oneOf correctly.
enum Modes {
    Absent,
    Open(BTreeSet<NodeId>),
    Finite(BTreeSet<NodeId>),
}

impl Modes {
    fn alternatives(branches: Vec<Self>, exclusive: bool) -> Self {
        // Unnamed strings match every open branch. For named strings,
        // count extra matches and exclusions once per branch. Counting
        // avoids both quadratic scans and reintroducing a third match.
        let mut open = 0;
        let mut counts = BTreeMap::<NodeId, (usize, usize)>::new();
        let mut present = false;
        for branch in branches {
            match branch {
                Self::Absent => continue,
                Self::Open(exclusions) => {
                    open += 1;
                    for name in exclusions {
                        counts.entry(name).or_default().1 += 1;
                    }
                }
                Self::Finite(names) => {
                    for name in names {
                        counts.entry(name).or_default().0 += 1;
                    }
                }
            }
            present = true;
        }
        if !present {
            return Self::Absent;
        }
        let accepts = |hits| if exclusive { hits == 1 } else { hits > 0 };
        let default = accepts(open);
        let exceptions =
            counts.into_iter().filter_map(|(name, (extra, excluded))| (accepts(open + extra - excluded) != default).then_some(name)).collect();
        if default { Self::Open(exceptions) } else { Self::Finite(exceptions) }
    }

    fn intersect(&mut self, constraint: Self) {
        match (&mut *self, constraint) {
            (Self::Finite(names), Self::Finite(other)) => names.retain(|name| other.contains(name)),
            (Self::Finite(names), Self::Open(exclusions)) => names.retain(|name| !exclusions.contains(name)),
            (Self::Open(exclusions), Self::Finite(mut names)) => {
                names.retain(|name| !exclusions.contains(name));
                *self = Self::Finite(names);
            }
            (Self::Open(exclusions), Self::Open(other)) => exclusions.extend(other),
            (Self::Absent, other) => *self = other,
            (_, Self::Absent) => {}
        }
    }
}
