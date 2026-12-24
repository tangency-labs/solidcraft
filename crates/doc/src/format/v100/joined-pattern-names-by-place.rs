//! A Pattern with Join is saved with `pattern_names_by_place` once the names of its pieces are
//! stored by the places of the copies they are, so a skipped copy keeps its name for when it is
//! brought back (#36370). An older design opens without the mark and its names are read as they
//! were stored, by place or one after another; the session then marks it. The last release warns
//! about the newer format number and opens the design without the mark: an edit there can rename
//! the pieces, as it does with its own designs.
