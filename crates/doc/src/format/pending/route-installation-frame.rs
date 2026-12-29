//! An accepted cable installation can save `first_axes`: the world x and y axes of its
//! first anchor's part at acceptance. The first saved anchor is the origin. The solve
//! carries the seed with this frame, even when the part turns about the cable's chord.
//! The saved centreline stays in world coordinates for displacement checks. Older
//! installations have no axes and keep their world-space seed. The last release opens
//! the design with a newer-format warning and keeps the field it cannot read on save.
