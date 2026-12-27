//! A design can hold a `solid_sweep` feature: a tool body (`tool`) carried by a motion
//! (`motion`: along a sketch's curves, `path_sketch` and `path`; a slide along `axis` by
//! `distance`; a turn about the axis through `origin` along `axis` by `angle`; a screw, as a turn
//! rising `pitch` a turn), its swept volume made a new body, joined or cut (`operation`,
//! `targets`). Older designs have no such feature, so nothing in them is rewritten. The last
//! release opens a design that has one with a warning about the newer format, keeps the feature
//! as raw data it cannot read, and saves it back as it was (`crates/doc/src/newer_file.rs`).
