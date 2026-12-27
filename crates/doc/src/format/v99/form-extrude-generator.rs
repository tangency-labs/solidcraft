//! A Form that follows sketch curves or CAD edges can save a `generator` in its `pipe` record,
//! beside the source: `extrude` with its distance, whether that is split to both sides, the
//! segments around the profile and along the distance, the corner angle and whether the ends
//! are closed (Form Extrude, #27963). Such a Form saves no pipe `settings`, which it does not
//! read. An older design has no generator, which means a Form Pipe along the source as before,
//! and needs no step. The last release opens a design that has one with a warning that a newer
//! SolidCraft saved it: its pipe reader refuses the unknown key, so that Form feature keeps its
//! place on the timeline as a placeholder that reports an error when evaluated, and saving
//! writes it back unchanged.
