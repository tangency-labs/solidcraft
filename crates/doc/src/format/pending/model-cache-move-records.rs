//! A design's model cache keeps, with each saved state, the in-place Moves made so far (`moved`),
//! and marks a cache that holds them (`move_records`). A Mirror or Pattern of features copied
//! after a Move reads them to carry its copies where the Move took the source (#32379). Nothing
//! in the timeline changes.
//!
//! An older design has no such records and needs no step: its cache is not adopted without the
//! `move_records` mark, so a design with a Move is evaluated again when it opens, and a design
//! without one has nothing to keep.
//!
//! The last release warns about the newer format number and names this change among those it
//! doesn't know (`crates/doc/src/newer_file.rs`). A model cache is read back only by the build
//! that wrote it (the evaluation source is part of its key, `docs/design-container.md`), so that
//! release evaluates the design from its timeline. Nothing in the design is lost, and saving
//! writes the timeline back as it came.
