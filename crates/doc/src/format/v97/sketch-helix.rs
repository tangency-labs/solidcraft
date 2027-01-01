//! A sketch can hold a `helix` link (`LinkSource::Helix`, made by `sketch.helix`): a helix wound
//! on the cylindrical or conical face through `at` of `body`, with what it is given (`input`:
//! `turns`, `pitch` or `turns_and_pitch`), its `turns` and `pitch`, where it starts and ends
//! (`start`, `end`: `{angle}` in degrees or `{point}`) and which way it winds (`direction`). Older
//! designs have no such link, so nothing in them is rewritten. The last release opens a design
//! that has one with a warning about the newer format, keeps the sketch's link as raw data it
//! cannot read, and saves it back as it was (`crates/doc/src/newer_file.rs`).
