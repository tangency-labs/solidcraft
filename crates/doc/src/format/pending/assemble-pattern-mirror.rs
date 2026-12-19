//! The Assemble tab's Pattern and Mirror of components (#21316) save two things.
//!
//! A Pattern made there saves `assembly: true`: the Browser lists its copies under it rather than
//! with the other placements. Older designs need no transformation: their Patterns have no
//! `assembly` and keep their copies listed with the other placements, as before.
//!
//! A Mirror of components that follow their source saves a Mirror feature with `components` (the
//! occurrences it mirrors) and `occurrences` (the copies it placed, one for each, in order). The
//! feature builds nothing: the copies are placed by the design's mirror relations, as before, and
//! the feature owns them, as a Pattern of components owns its copies: they are inactive while it is
//! suppressed or rolled back, deleted with it, and listed under it in the Browser. Older designs
//! need no transformation: their mirrored occurrences have no feature and stay where they are.
//!
//! The last release warns about the newer format and opens the design: it lists a marked Pattern's
//! copies with the other placements, and reads the Mirror feature as a Mirror of nothing, its
//! copies kept as placements of their own.
