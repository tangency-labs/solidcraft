//! A pattern of components keeps the copies a configuration's lower count leaves out (#46573).
//! Saved: `configs.resting_copies`, the ids of those copies, which stay in the pattern's list and
//! in the design's occurrences but place nothing, and `configs.patterns_to_place`, the ids of the
//! patterns that have not placed their copies since a row was last put on the design (one that is
//! suppressed in that row). Both are left out of the file while they are empty. An older design has
//! neither: every copy in a pattern's list is placed, as before. The last release warns about the
//! newer format number, opens the design and removes the copies past the count with the joints on
//! them, as it does when it switches to such a row itself.
