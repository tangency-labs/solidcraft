//! A sheet metal or plastic rule typed in a design that isn't in millimetres saves `units`: the
//! design's unit then, which a bare number beside a parameter or `Thickness` in its expressions
//! is read in (`w - 0.15` in an inch design is 0.15 in less than `w`, #9015). So switching the
//! design's units or pasting the rule into another design keeps what it makes. A rule saved
//! before has none, and reads such a number in millimetres, as it was built. The last release
//! opens a design saved by this build with a warning about its newer format number, ignores
//! `units`, and reads such a number in millimetres.
