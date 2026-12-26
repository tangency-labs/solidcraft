//! A Form that follows sketch curves or CAD edges can save `loft` as the `generator` of its
//! `pipe` record, beside the source (Form Loft, #27963): the further `sections` in loft order,
//! each saved as the source is (`kind`: `sketch` with its curves or `edges` with the named edges
//! of a body), the Form's own source being the first section, and the `settings` (the segments
//! around every section and along the loft, the corner angle and whether the first and the last
//! section are closed). The sections are references like the source: they are tracked, followed
//! and renamed on paste the same way. An older design has no such generator and needs no step.
//! The last release opens a design that has one with a warning that a newer SolidCraft saved it:
//! its pipe reader refuses the unknown generator, so that Form feature keeps its place on the
//! timeline as a placeholder that reports an error when evaluated, and saving writes it back
//! unchanged.
