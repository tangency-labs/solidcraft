//! A sketch can hold a `flattened` link (`LinkSource::Flattened`, made by
//! `sketch.flatten_surface`): the face through `at` of `body` laid flat without stretch into the
//! sketch, with the direction along the face that is the sketch's x (`along`, left out when none
//! was given) and whether the face is seen from inside the body (`inside`). Older designs have no
//! such link, so nothing in them is rewritten. The last release opens a design that has one with a
//! warning about the newer format, keeps the sketch's link as raw data it cannot read, and saves it
//! back as it was (`crates/doc/src/newer_file.rs`).
