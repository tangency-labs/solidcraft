//! A feature's `profiles` that mixes forms (an index, a point and a curve pick in one list,
//! #28720) is saved as `{"type": "mixed", "picks": [..]}`: one selection of its own form per
//! entry (`indices`, `points`, `curves`, ...), in the order the list gave them, so a point still
//! finds its region and a curve pick its curves after a parameter change. Nothing changes for
//! older designs: they hold no such selection and open unchanged, so this change has no step.
//! The last release opens a design with this change with a warning about the newer format, and
//! cannot read the selection, so a feature that holds one is kept as it was saved but not built.
