//! A sketch can hold a `wrapped_on_face` link (`LinkSource::WrappedOnFace`, made by
//! `sketch.wrap_to_face`): the flat curves of `sketch` (`curves`, or all when it lists none)
//! wrapped at their true size round the cylindrical or conical face through `at` of `body`, laid as
//! `place` says (`anchor`, `from`, `angle` in degrees, `flip`), and which curves each 3D curve came
//! from (`made`). Older designs have no such link, so nothing in them is rewritten. The last release
//! opens a design that has one with a warning about the newer format, keeps the sketch's link as raw
//! data it cannot read, and saves it back as it was (`crates/doc/src/newer_file.rs`).
