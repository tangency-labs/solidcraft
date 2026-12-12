//! Save `lie_along: true` on Plane Along Path when the plane lies along its path, holding the
//! path's tangent and standing square to the path's own plane, instead of standing across it
//! (#26900). A plane across its path saves no `lie_along`, and older designs have none: their
//! planes stand across the path, as before. The last release warns about the newer format and
//! preserves the data it cannot read when saving.
