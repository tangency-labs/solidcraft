//! A `SurfaceMatch` can save `also`, more sides of its face matched together with the one its
//! `target`, `edges` and `order` are for (#46636): a list of `target` (a body), `edges` (points on a
//! chain of its edges) and `order` (`g0` to `g3`). It is saved only when there are more sides than
//! one, and `order` beside it may then be `g0` too.
//!
//! An older design is not rewritten: without `also` every match builds as before. The last release
//! opens a design that has it with a warning about the newer format, matches the first side alone,
//! and keeps the rest as data it cannot read.
