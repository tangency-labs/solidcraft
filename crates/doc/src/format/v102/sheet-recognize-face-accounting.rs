//! New Recognize Sheet Metal features save `require_sheet_faces: true` on the feature.
//! They refuse material outside the recognised sheet. Older features have no marker and
//! rebuild as before, with a warning naming the missing material and its place. Editing
//! what an older step recognises enables the check. No design is rewritten. The last release
//! warns about the newer format number, opens what it can read and keeps the rest.
