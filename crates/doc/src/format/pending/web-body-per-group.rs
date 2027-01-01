//! A Web whose operation is New Body may save `body_per_group`, only when true: it makes a body
//! for each group of walls that share material. Its `body_names` then have a place for each of its
//! curves, a body's name in the place of its first curve, and so do those of its copies in a
//! Pattern or Mirror. Older designs have no such field and keep one body of all walls.
//! The last release warns and preserves the field on save, but builds the walls as one body.
