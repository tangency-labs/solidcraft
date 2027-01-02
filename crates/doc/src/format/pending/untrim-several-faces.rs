//! An Untrim (`SurfaceUntrim`) can save `additional_faces` beside its `face` (the command's
//! `faces`, #34052): more faces, each a `body` and `point`, untrimmed alike in the one feature.
//! Each one picked where its body is shown from the feature's component says so with a
//! `shown_pick` of its own; the feature's `shown_pick` is for `face`, as in a one-face Untrim. So
//! does each one whose point is kept in its body's own frame, with a `picks_on_bodies` of its own
//! (#41126).
//! A one-face Untrim saves as before, and older designs have no such field, so nothing in them is
//! rewritten. The last release opens a design that has it with a warning about the newer format,
//! untrims the first face only, keeps the field it cannot read and saves it back as it was
//! (`crates/doc/src/newer_file.rs`).
