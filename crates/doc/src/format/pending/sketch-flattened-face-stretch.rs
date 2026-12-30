//! A sketch's `flattened` link can carry `stretch: true` (`sketch.flatten_surface` with `stretch`): a
//! face that does not lie flat as it is, a ball's for one, is then laid flat with the least stretch
//! instead of refused. Older designs have no such link, so nothing in them is rewritten. The last
//! release opens a design that has one with a warning about the newer format, keeps the sketch's link as
//! raw data it cannot read, and saves it back as it was (`crates/doc/src/newer_file.rs`).
