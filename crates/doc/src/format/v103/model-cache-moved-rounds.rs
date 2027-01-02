//! A design's model cache keeps the rounds a move or a mirror carried to a copy of a rounded body
//! (#34473): a `rounds` record with the body it was moved from as `before` and the move's
//! `matrix` (no `edges`), and reading moves that body's rounds again, so a later round at a
//! corner where they meet is made on the reopened copy as on the copy before saving. Nothing in
//! the timeline changes.
//!
//! An older design has no such records and needs no step: its model cache, another build's, is
//! not read back, and evaluating it again carries the rounds to its copies. The last release warns
//! about the newer format number and names this change among those it doesn't know
//! (`crates/doc/src/newer_file.rs`). A model cache is read back only by the build that wrote it
//! (the evaluation source is part of its key, `docs/design-container.md`), so that release
//! evaluates the design from its timeline; nothing in the design is lost, and saving writes the
//! timeline back as it came.
