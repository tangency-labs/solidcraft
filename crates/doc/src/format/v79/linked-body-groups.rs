//! Component links save `group_path` on each entry of `inherited`: the last inherited browser
//! body-group path (top-down group names) for that linked body slot, omitted when empty. Older
//! designs omit this field and default to empty, so ungrouped linked bodies can inherit source
//! body groups on Update Links while existing local groups stay untouched. The last release
//! opens a design saved with this change with a warning about the newer format and preserves
//! `group_path` as an unknown field (`crates/doc/src/newer_file.rs`).
