//! An outline line of a cylinder or a cone as a line of a drawing dimension: an `angle` line `a` or
//! `b`, and a `linear` end `a` or `b`, may be `{"outline": {"face": {...}, "toward": [x, y, z]}}`,
//! the face by name as a cylinder dimension names it, and the way that line faces on the body, a
//! unit vector in the body's own frame. An older drawing has none of these: its angle lines are
//! edges, saved bare as before, and its linear ends are corners, so nothing is rewritten and it
//! opens as it was.
