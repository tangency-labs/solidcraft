//! Dialog layout annotations on an entry's input schema. They change how the dialog draws its
//! fields, never what the entry accepts: validation, tool schemas and parameters ignore them.

use crate::{Result, invalid};
use serde_json::Value;
use std::collections::BTreeSet;

/// On a property: a heading drawn above it (an empty string draws a divider line).
pub const SECTION: &str = "x-solidcraft-section";
/// On the root schema: `"collapsible"` lets each section's heading fold its fields away.
pub const SECTIONS: &str = "x-solidcraft-sections";
/// On a property with a non-empty [`SECTION`] when [`SECTIONS`] is `"collapsible"`:
/// `false` starts that section folded when the dialog opens (`true` by default).
pub const SECTION_OPEN: &str = "x-solidcraft-section-open";
/// On a number property: the sibling choice whose current value is the field's unit suffix.
pub const UNIT_FROM: &str = "x-solidcraft-unit-from";
/// On a property: an `https` page the field's help button opens.
pub const HELP: &str = "x-solidcraft-help";
/// On a number or integer property: quick-pick buttons for its usual values.
pub const PRESETS: &str = "x-solidcraft-presets";

/// Maximum quick-pick presets allowed on one numeric property.
pub const MAX_PRESETS: usize = 16;

const MAX_TITLE: usize = 80;
const MAX_URL: usize = 2048;

/// Quick-pick values declared on a `number` or `integer` property via [`PRESETS`].
#[derive(Clone, Debug, PartialEq)]
pub enum Presets {
    Number(Vec<f64>),
    Integer(Vec<i64>),
}

/// Format a numeric preset value cleanly for a quick-pick chip label (`10.0` → `"10"`, `2.5` → `"2.5"`).
pub fn format_preset_number(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if value.fract() == 0.0 && value.abs() < 1e15 { format!("{value:.0}") } else { value.to_string() }
}

/// Read [`PRESETS`] from a property schema, refusing malformed values when present.
pub fn presets(property: &Value, field: &str) -> Result<Option<Presets>> {
    let Some(raw) = property.get(PRESETS) else { return Ok(None) };
    let kind = property.get("type").and_then(Value::as_str);
    let choice = property.get("enum").is_some() || property.get("oneOf").is_some();
    if !matches!(kind, Some("number" | "integer")) || choice {
        return Err(invalid(field, "must be on a number or integer field"));
    }
    let Some(items) = raw.as_array() else {
        return Err(invalid(field, format!("must be a non-empty list of at most {MAX_PRESETS} values")));
    };
    if items.is_empty() || items.len() > MAX_PRESETS {
        return Err(invalid(field, format!("must be a non-empty list of at most {MAX_PRESETS} values")));
    }
    if kind == Some("integer") {
        let mut out = Vec::with_capacity(items.len());
        let mut seen = BTreeSet::new();
        for item in items {
            let Some(n) = item.as_i64() else {
                return Err(invalid(field, "must contain whole numbers on an integer field"));
            };
            if !seen.insert(n) {
                return Err(invalid(field, "must not repeat values"));
            }
            out.push(n);
        }
        return Ok(Some(Presets::Integer(out)));
    }
    let mut out = Vec::with_capacity(items.len());
    let mut seen = BTreeSet::new();
    for item in items {
        let Some(n) = item.as_f64().filter(|n| n.is_finite()) else {
            return Err(invalid(field, "must contain finite numbers"));
        };
        let normalized = if n == 0.0 { 0.0 } else { n };
        if !seen.insert(normalized.to_bits()) {
            return Err(invalid(field, "must not repeat values"));
        }
        out.push(normalized);
    }
    Ok(Some(Presets::Number(out)))
}

/// Refuse malformed layout annotations on `schema` (an entry's root input schema) at load.
pub(crate) fn validate(schema: &Value, field: &str) -> Result<()> {
    let collapsible = match schema.get(SECTIONS) {
        None => false,
        Some(style) if style.as_str() == Some("collapsible") => true,
        Some(_) => return Err(invalid(format!("{field}.{SECTIONS}"), "must be \"collapsible\" when present")),
    };
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else { return Ok(()) };
    for (key, property) in properties {
        let at = |name: &str| format!("{field}.properties.{key}.{name}");
        if let Some(title) = property.get(SECTION)
            && !title.as_str().is_some_and(|t| t.chars().count() <= MAX_TITLE && !t.chars().any(char::is_control))
        {
            return Err(invalid(at(SECTION), format!("must be a heading of at most {MAX_TITLE} characters, or \"\" for a divider")));
        }
        if let Some(open) = property.get(SECTION_OPEN) {
            let heading = property.get(SECTION).and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty());
            if !open.is_boolean() || !collapsible || !heading {
                return Err(invalid(
                    at(SECTION_OPEN),
                    "must be a boolean on a field with a non-empty x-solidcraft-section when x-solidcraft-sections is \"collapsible\"",
                ));
            }
        }
        if let Some(source) = property.get(UNIT_FROM) {
            let choice = source
                .as_str()
                .and_then(|name| properties.get(name))
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("string") && (p.get("enum").is_some() || p.get("oneOf").is_some()));
            let number = matches!(property.get("type").and_then(Value::as_str), Some("number" | "integer"));
            if choice.is_none() || !number || source.as_str() == Some(key) {
                return Err(invalid(at(UNIT_FROM), "must be on a number field and name another field of this schema that is a string choice"));
            }
        }
        if let Some(url) = property.get(HELP)
            && !url.as_str().is_some_and(help_url)
        {
            return Err(invalid(at(HELP), format!("must be an https:// link of at most {MAX_URL} characters")));
        }
        presets(property, &at(PRESETS))?;
    }
    Ok(())
}

/// A help link the dialog may open: an `https` URL whose host is a domain name (never an IP
/// address), with no spaces or control characters.
pub fn help_url(text: &str) -> bool {
    text.len() <= MAX_URL
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
        && url::Url::parse(text)
            .is_ok_and(|url| url.scheme() == "https" && matches!(url.host(), Some(url::Host::Domain(domain)) if !domain.is_empty()))
}
