//! An outline line of a cylinder or a cone as one of the two lines of an `angle` dimension: its `a`
//! or `b` may be `{"outline": {"face": {...}, "toward": [x, y, z], "axis": [x, y, z]}}`, the face by
//! name as a cylinder dimension names it, the way that line faces on the body (a vector in the
//! body's own frame) and the direction of the surface's axis in that frame when it was picked. Only
//! an angle's lines take one: a drawing that has one as a point (a linear dimension's end, a chain's
//! point, a note's or a centre line's) is refused when it is checked. An older drawing has none of
//! these: its angle lines are edges, saved bare as before, so nothing is rewritten and it opens as
//! it was.
//!
//! Which line is meant follows the occurrences the body is placed through when they are moved or
//! turned, and the view when it is turned. A move or rotate feature, or a sketch edit, that turns
//! the surface's axis inside its body is noticed by comparing the saved axis, and the dimension
//! then asks for the line to be picked again; a turn about the surface's own axis is not noticed.
