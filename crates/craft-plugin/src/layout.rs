//! Dialog layout annotations on an entry's input schema. They change how the dialog draws its
//! fields, never what the entry accepts: validation, tool schemas and parameters ignore them.

use crate::{Result, invalid};
use serde_json::Value;

/// On a property: a heading drawn above it (an empty string draws a divider line).
pub const SECTION: &str = "x-solidcraft-section";
/// On the root schema: `"collapsible"` lets each section's heading fold its fields away.
pub const SECTIONS: &str = "x-solidcraft-sections";
/// On a number property: the sibling choice whose current value is the field's unit suffix.
pub const UNIT_FROM: &str = "x-solidcraft-unit-from";
/// On a property: an `https` page the field's help button opens.
pub const HELP: &str = "x-solidcraft-help";
/// On a list (an array of objects): each item's box title, with `{key}` standing for that item
/// field's shown value, as in `"{kind} {length} mm"`.
pub const ITEM_TITLE: &str = "x-solidcraft-item-title";
/// On a list: the item's string choice that says what kind of item it is. Add then offers one
/// item of each kind.
pub const ITEM_KIND: &str = "x-solidcraft-item-kind";

const MAX_TITLE: usize = 80;
const MAX_URL: usize = 2048;
const MAX_ITEM_TITLE: usize = 200;

/// Refuse malformed layout annotations on `schema` (an entry's root input schema) at load.
pub(crate) fn validate(schema: &Value, field: &str) -> Result<()> {
    if let Some(style) = schema.get(SECTIONS)
        && style.as_str() != Some("collapsible")
    {
        return Err(invalid(format!("{field}.{SECTIONS}"), "must be \"collapsible\" when present"));
    }
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else { return Ok(()) };
    for (key, property) in properties {
        let at = |name: &str| format!("{field}.properties.{key}.{name}");
        if let Some(title) = property.get(SECTION)
            && !title.as_str().is_some_and(|t| t.chars().count() <= MAX_TITLE && !t.chars().any(char::is_control))
        {
            return Err(invalid(at(SECTION), format!("must be a heading of at most {MAX_TITLE} characters, or \"\" for a divider")));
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
        let item = property.get("items").filter(|_| property.get("type").and_then(Value::as_str) == Some("array"));
        if let Some(title) = property.get(ITEM_TITLE)
            && !(item.is_some() && title.as_str().is_some_and(|t| t.chars().count() <= MAX_ITEM_TITLE && !t.chars().any(char::is_control)))
        {
            return Err(invalid(at(ITEM_TITLE), format!("must be on a list and at most {MAX_ITEM_TITLE} characters")));
        }
        if let Some(kind) = property.get(ITEM_KIND) {
            let choice = kind
                .as_str()
                .and_then(|name| item?.get("properties")?.get(name))
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("string") && (p.get("enum").is_some() || p.get("oneOf").is_some()));
            if choice.is_none() {
                return Err(invalid(at(ITEM_KIND), "must be on a list and name a string choice of its items"));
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
