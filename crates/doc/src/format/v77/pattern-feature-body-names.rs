//! Patterns may save optional `body_name_start` (a nonnegative integer, default 1) beside
//! `body_name_template`. Feature patterns now apply the template to newly added bodies per copy:
//! `{i}` is the copy index and `{j}` is the body index within that copy, starting at 1.
//! Multiple new bodies require `{j}`; modified bodies retain their names. Joined and component
//! patterns still refuse templates. Older designs omit these options and retain legacy names.
//! No migration is needed. The last release opens newer designs with a warning and preserves
//! fields it cannot read (see `crates/doc/src/newer_file.rs`).
