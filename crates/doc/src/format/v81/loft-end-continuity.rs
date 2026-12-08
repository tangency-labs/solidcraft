//! A loft can say how smoothly it meets the straight extrusion of its first and last section
//! (#20545): a `loft` feature's `continuity`, one of `g0`, `g1`, `g2` or `g3` for each end, the
//! first section's first, saved only when an end is above `g0`. `g1` leaves the section square to
//! its plane (tangent to that extrusion, such as the walls of a body extruded from the section),
//! `g2` also with no bend across the section (curvature continuous), `g3` also with no change of
//! that bend. Older designs need no transformation: without the field both ends are `g0`, the
//! loft through its sections as it always was, so their result is unchanged. The last release
//! warns about the newer format, opens what it can read, builds the loft with both ends at `g0`,
//! and keeps the field it cannot read when saving.
