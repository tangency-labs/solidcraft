//! A spot weld may save a row along an edge (#24180 W48): an edge of its top sheet in its `line`
//! picks, and the sizes `o` (how far in from the edge) and `n` (how many spots), or `o` with its
//! pitch `e`. Older designs have no such spot weld and read as before; nothing is rewritten. The
//! last release opens a design with one with a warning about the newer format number and keeps
//! what it cannot read (`crates/doc/src/newer_file.rs`).
