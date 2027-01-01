//! A Form that follows sketch curves or CAD edges can save `revolve` as the `generator` of its
//! `pipe` record, beside the source (Form Revolve, #27963): the `axis`, saved as a Revolve
//! feature saves its own (`type`: `sketch_line`, `sketch_axis`, `world`, `line`, `model` or
//! `construction`) and in the frame of the Form's component as a Revolve's is, and the
//! `settings` (the angle, whether it is split to both sides, the segments along the profile and
//! around the axis, the corner angle and whether a partial turn of a closed profile is closed
//! at its ends). An older design has no such generator and needs no step. The last release
//! opens a design that has one with a warning that a newer SolidCraft saved it: its pipe reader
//! refuses the unknown generator, so that Form feature keeps its place on the timeline as a
//! placeholder that reports an error when evaluated, and saving writes it back unchanged.
