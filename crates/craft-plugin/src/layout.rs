//! Dialog layout annotations on an entry's input schema. They change how the dialog draws its
//! fields, never what the entry accepts: validation, tool schemas and parameters ignore them.

use crate::{Result, invalid};
use serde_json::Value;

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
/// On a number or integer property: fixed increment snapped to when dragging the field with the
/// mouse. Manual text entry remains unrestricted by this step.
pub const DRAG_STEP: &str = "x-solidcraft-drag-step";
/// Largest integer drag step represented exactly by `f64` (`2^53`), so integer steps never round.
pub const MAX_INTEGER_DRAG_STEP: i64 = 1_i64 << 53;

/// Whether an integer drag step is positive and represented exactly without rounding.
pub fn valid_integer_drag_step(step: i64) -> bool {
    (1..=MAX_INTEGER_DRAG_STEP).contains(&step)
}

const MAX_TITLE: usize = 80;
const MAX_URL: usize = 2048;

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
        if let Some(step) = property.get(DRAG_STEP) {
            let valid = match property.get("type").and_then(Value::as_str) {
                Some("number") => step.as_f64().is_some_and(|n| n.is_finite() && n > 0.0),
                Some("integer") => step.as_i64().is_some_and(valid_integer_drag_step),
                _ => false,
            };
            if !valid {
                return Err(invalid(at(DRAG_STEP), "must be a positive number on a number field, or a positive whole number on an integer field"));
            }
        }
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
