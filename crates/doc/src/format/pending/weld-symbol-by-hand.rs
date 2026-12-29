//! Save what is set on a weld's symbol alone: `symbol_by_hand` in a weld's settings, with
//! `arrow_side` and `other_side` (each `sign`, `size`, `length_mm`, `count`, `pitch_mm`, `contour`,
//! `gap_mm`, `angle_deg`), `all_round`, `field` and `tail`. Only the values set are there, `null` for
//! one left off the symbol; the rest of the symbol follows the weld as it is built. A weld with none
//! saves nothing, and older designs have none: their symbols show the weld, as before. The last
//! release warns about the newer format and preserves the weld data it cannot read when saving.
