//! Save a plug's hole set by hand on its symbol: a `size` of kind `hole` in a weld's `symbol_by_hand`, with
//! `wide_mm` (the diameter, or a slot's width), `slot` and `depth_mm` (its depth of filling, where it is not
//! filled full); and `count` with `pitch_mm` and no length there for studs and round plugs in a row. A symbol
//! with none of them set saves nothing new: its hole is read from the parts. Older designs have none and open as
//! before. The last release warns about the newer format and preserves the weld data it cannot read when saving.
