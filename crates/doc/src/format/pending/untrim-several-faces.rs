//! An Untrim (`SurfaceUntrim`) can save `additional_faces` beside its `face` (the command's
//! `faces`, #34052): more faces, each a `body` and `point`, untrimmed alike in the one feature.
//! A one-face Untrim saves as before, and older designs have no such field, so nothing in them is
//! rewritten. The last release opens a design that has it with a warning about the newer format,
//! untrims the first face only, keeps the field it cannot read and saves it back as it was
//! (`crates/doc/src/newer_file.rs`).
