//! A design's model cache keeps a failing feature's outcome: its error, the code of the kernel
//! call it failed in, its warning, a sketch's lost projections and the state it left (the state
//! before it), where it kept only that the feature had failed. Opening the design with the build
//! that saved it shows the same failure without running the feature again (fast, then
//! certified). A kernel panic and a failed Repair Part are still left out, and opening evaluates
//! those features again, as before. Nothing in the timeline changes.
//!
//! An older design has no such records and needs no step: its failing features are evaluated
//! again when it opens, as they were.
//!
//! The last release warns about the newer format number and names this change among those it
//! doesn't know (`crates/doc/src/newer_file.rs`). A model cache is read back only by the build
//! that wrote it (the evaluation source is part of its key, `docs/design-container.md`), so that
//! release evaluates the design from its timeline, failures included. Nothing in the design is
//! lost, and saving writes the timeline back as it came.
