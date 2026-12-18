//! Save a design's notes (#33142): `design_notes`, `{record, entries: [{id, at, agent, request,
//! text, added, edited, deleted, parameters: [{name, from, to}]}]}`, saved only when recording is
//! on or entries are kept. Older designs have none: recording is off and nothing changes for them.
//! The last release opens a design carrying the field with a warning about the newer format and
//! keeps the field it cannot read when saving (`crates/doc/src/newer_file.rs`).
