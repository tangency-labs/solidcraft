//! Component links save `source_names`: the raw source body names in slot order as last
//! read from the linked file, before local assembly disambiguation or renames. Older designs
//! omit this field and default to empty, falling back to stored import metadata or STEP text
//! when present or keeping legacy same-count local names untouched when old source order is
//! unknown. The last release opens a design saved with this change with a warning about the
//! newer format and preserves `source_names` as an unknown field (`crates/doc/src/newer_file.rs`).
