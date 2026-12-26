//! A design's model cache keeps, with each saved state, the in-place Moves made so far (`moved`),
//! and marks a cache that holds them (`move_records`), when a Mirror or Pattern of features follows
//! an in-place Move; other designs' states keep no such record. That Mirror or Pattern reads
//! them to carry its copies where the Move took the source (#32379). Nothing in the timeline
//! changes.
//!
//! An older design has no such records and needs no step. Only a design with a Mirror or Pattern
//! of features after an in-place Move reads them: its cache is not adopted without the
//! `move_records` mark, so it is evaluated again when it opens. Every other design, with a Move or
//! without, is adopted as before. A copier added later to an adopted model changes the
//! fingerprint of each in-place Move before it, so the model is evaluated again from the first
//! such Move, with its record.
//!
//! The last release warns about the newer format number and names this change among those it
//! doesn't know (`crates/doc/src/newer_file.rs`). A model cache is read back only by the build
//! that wrote it (the evaluation source is part of its key, `docs/design-container.md`), so that
//! release evaluates the design from its timeline. Nothing in the design is lost, and saving
//! writes the timeline back as it came.
