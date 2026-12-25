//! Designs save frame_end_plate features: the type's mark, the variant it fits (profile, cut tilt
//! and axis), its ends as persistent face anchors with their members and stable numbers, the
//! plate's and face plate's outline, thickness, chamfers, hole diameter, Hole Edge Limit
//! (`edge_limit`, saved only when set) and slot, and the shared holes. Older designs have none and
//! need no migration. The last release warns about the newer format and keeps the rest of the
//! design.
