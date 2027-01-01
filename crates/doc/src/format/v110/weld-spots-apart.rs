//! Save that a spot weld may lie across a wider gap than a new one: `spots_apart` in a weld's settings. A
//! resistance spot is laid across no more than 0.2 mm between its sheets. Older designs laid it across any gap,
//! and have none of this: each such weld gets it as it is read (`keep_spots_apart` in `format.rs`; no step is
//! needed), so opening a design takes no spot away. A new weld saves none. The last release warns about the
//! newer format number and preserves the weld data it cannot read when saving.
