//! A sketch can hold a `draft_curve` link (`LinkSource::DraftCurve`, made by `sketch.draft_curve`):
//! the curves along which the faces through the points `faces` of `body` have the draft angle
//! `angle` (degrees) to the direction `pull`. Older designs have no such link, so nothing in them
//! is rewritten. The last release opens a design that has one with a warning about the newer
//! format, keeps the sketch's link as raw data it cannot read, and saves it back as it was
//! (`crates/doc/src/newer_file.rs`).
