//! A motion study key whose point values were typed as expressions over the design's parameters
//! keeps them in `StudyKey::exprs` (`"exprs": [expr | null, ...]`, parallel to `points`, omitted
//! when no point follows an expression) (#23811). The evaluated numbers stay in
//! `StudyKey::points`, and are re-evaluated when parameters or configurations change.
//! Older designs have no `exprs` field, default to empty, and need no migration step.
//! The last release warns about the newer format, opens the design, and plays the study with the
//! numbers its points last had without following parameters; saving there drops the key
//! expressions.
