//! A design file as a build from before one format change saved it, for tests of the format steps.

use serde_json::{Value, json};

/// Rewrites `file`, a design this build wrote, as a build without `change` saved it: the format the
/// change is in, listing that format's other changes and not this one. While the change is pending,
/// that is the format development builds write; after a release folds it, it is the folded number.
/// An older format would run the earlier formats' steps over this build's output too.
pub(crate) fn saved_without(file: &mut Value, change: &str) {
    let formats = &solidcraft_doc::format::DESIGN.formats;
    let (version, parts) = formats
        .folded
        .iter()
        .copied()
        .find(|(_, parts)| parts.iter().any(|part| part.name == change))
        .unwrap_or((formats.current(), formats.pending));
    let others: Vec<&str> = parts.iter().map(|part| part.name).filter(|name| *name != change).collect();
    file["format"] = json!(solidcraft_doc::format::format_string(version));
    file["format_pending"] = json!(others);
}
