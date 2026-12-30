//! A direction may save the edge, sketch line or axis it was picked on, and then follows it when the
//! model changes: `dir1_ref` and `dir2_ref` of a rectangular pattern, `orientation_ref` of a sweep and
//! a surface sweep, `direction_ref` of a ruled surface and of a split of faces. Each holds a reference
//! as a circular pattern's `axis_ref` does. The vector beside it stays, as the direction when it was
//! picked, and says which way along the line. Older designs have none of them: their directions stay
//! as saved, and nothing is rewritten as they open.
//! The last release opens a design that has them with a newer-format warning, builds it with the saved
//! vectors, which are right until the line turns, and keeps the references when saving.
