//! A hole can save an optional `min_wall` length: the least material it is to leave beside it,
//! under it and between its own holes, which it warns about when there is less. Older designs have
//! none: nothing is measured, and nothing in them is rewritten. The last release opens a design
//! that has this with a warning about the newer format, drills the same hole without the check, and
//! puts `min_wall` back in the file when saving.
