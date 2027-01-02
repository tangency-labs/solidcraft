//! A body kept as a native import record (`RecordBody`: a body kept as it was saved, a body whose
//! history was removed, a linked design's body) can save the lines its faces were split along on
//! purpose (`split_lines`, points in the record's own coordinates), so the pieces of a Split Face
//! stay apart in the body made of the record. An older design has no such field and needs no step:
//! its records save the same bytes, and their bodies come in as they did. The last release opens a
//! design with the field with a warning about the newer format number (`crates/doc/src/newer_file.rs`):
//! it does not read a feature whose records have the field, leaves it out, and saving keeps it.
