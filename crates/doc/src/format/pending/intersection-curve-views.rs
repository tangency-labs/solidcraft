//! A side of an intersection curve can be several curves of a sketch that meet end to end: a link
//! source `sketch_curves` with the `sketch` and its `curves`. One curve is still saved as
//! `sketch_curve`, and older designs need no transformation.
//! The last release opens a design that has one with a warning about the newer format, keeps the
//! sketch it can't read in its place on the timeline, reporting an error there, and saves it back as
//! it came (`crates/doc/src/newer_file.rs`).
