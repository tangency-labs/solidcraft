//! Save a design's notes (#33142): `design_notes`, `{record, entries: [{id, at, agent, request,
//! text, added, edited, deleted, about, parameters: [{name, from, from_unit, to, to_unit}]}]}`, saved only
//! when recording is on or entries are kept. A parameter change keeps the expression and the unit
//! on each side (a text parameter's text, with the unit `text`). Reading renumbers entries whose
//! ids repeat or leave no next one. Older designs have none: recording is off and nothing changes
//! for them. The last release opens a design carrying the field with a warning about the newer
//! format and keeps the field it cannot read when saving (`crates/doc/src/newer_file.rs`).
