//! An Untrim (`SurfaceUntrim`) can save `full: true` beside `outer: true` (the command's
//! `outer: "full"`, #34053): a cylinder, cone, sphere or torus face's outer boundary grown past
//! the face's span to its full turn, and a sphere's to its poles. Older designs have no such
//! field, so nothing in them is rewritten, and they restore the span as before. The last release
//! opens a design that has it with a warning about the newer format, restores the span, keeps
//! the field it cannot read and saves it back as it was (`crates/doc/src/newer_file.rs`).
