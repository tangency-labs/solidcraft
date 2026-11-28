//! A sketch link to a body of another component saves `body_placements`: for a body that cannot
//! move as a picked copy (a root body, or a body of a part placed once), the frame of that body's
//! component relative to the sketch's part when the link was made. The body's own geometry stays
//! live, but moving either part no longer reshapes the sketch (#22837). A link to one copy of a
//! part placed more than once still follows that copy. Older designs have none: their links read
//! the live placements as before until a part is first moved (`occurrence.move`,
//! `occurrence.drag`), which stores the frame shown just before the move. The last release opens
//! a design that has these with a newer-format warning, reads its links live, and keeps the
//! frames when saving what it cannot read.
