//! Save the length unit a weld's size expressions were typed in: `expression_units` in a weld's
//! settings, by the same fields as `expressions` (`{"size.a": "in"}`). A bare number beside a
//! parameter is in that unit, whatever the design is in later. An expression without one is read in
//! mm, as every one of an older design was, so its weld keeps its size. A design in mm saves
//! nothing. The last release warns about the newer format and preserves the weld data it cannot
//! read when saving.
