//! A design can hold a `sheet_secondary` feature (Secondary Operations): the sheet metal of its
//! body (`body`) ends there, the features after it are done to the formed part, and the flat
//! pattern stays as it was before it. Older designs have no such feature, so nothing in them is
//! rewritten. The last release opens a design that has one with a warning about the newer format,
//! keeps the feature as raw data it cannot read, and saves it back as it was
//! (`crates/doc/src/newer_file.rs`).
