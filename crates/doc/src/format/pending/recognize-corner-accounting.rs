//! New Recognize Sheet Metal features save `require_sheet_corners: true` on the feature.
//! They refuse a body with more material in a bend's inside corner than the bend takes, as a rod
//! or a chamfer along it. Older features have no marker and rebuild as before, with a warning
//! naming the material left out and its place. Editing what an older step recognises enables the
//! check. No design is rewritten. The last release warns about the newer format number, opens
//! what it can read and keeps the rest.
