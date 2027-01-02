//! A Form that follows sketch curves or CAD edges can save `sweep` as the `generator` of its
//! `pipe` record, beside the source (Form Sweep, #27963): the `path`, a second source of sketch
//! curves or CAD edges saved as the source is (`kind`: `sketch` or `edges`), and the `settings`
//! (the segments around the profile and along the path, the corner angle, the twist, the end
//! scale and whether a closed profile on an open path is closed at its ends). An older design
//! has no such generator and needs no step. The last release opens a design that has one with
//! a warning that a newer SolidCraft saved it: its pipe reader refuses the unknown generator, so
//! that Form feature keeps its place on the timeline as a placeholder that reports an error when
//! evaluated, and saving writes it back unchanged.
