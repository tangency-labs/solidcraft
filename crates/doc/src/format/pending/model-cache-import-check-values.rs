//! A design's model cache keeps, in the report of a STEP import, what came of the values the file
//! states to check an import with, such as a part's volume (`import_report.stated`: a row for each,
//! with the figure the file states and the one measured). Nothing in the timeline changes.
//!
//! An older design has no such record and needs no step: its import's report reads as one of a file
//! whose values were not looked at, until the import is evaluated again.
//!
//! The last release warns about the newer format number and names this change among those it
//! doesn't know (`crates/doc/src/newer_file.rs`). A model cache is read back only by the build
//! that wrote it (the evaluation source is part of its key, `docs/design-container.md`), so that
//! release evaluates the design from its timeline. Nothing in the design is lost, and saving
//! writes the timeline back as it came.
