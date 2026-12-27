//! A Form Pipe's `settings` can carry `start` and `end`: how the free ends where its path
//! segments start and end are finished, `flat`, `round`, `point` or `open`. Each is saved only
//! when it is not `soft`, the grid of quads every free end had before. An older design has
//! neither, its pipes keep soft ends, and it needs no step. The last release opens a design that
//! has one with a warning that a newer SolidCraft saved it: its pipe settings reader refuses the
//! unknown key, so that Form feature keeps its place on the timeline as a placeholder that
//! reports an error when evaluated, and saving writes it back unchanged.
