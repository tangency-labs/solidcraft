//! A design's model cache keeps, with each face, the other names it answers to (its synonyms).
//! The face a push leaves (Press Pull of a flat face, an Extrude from a face into or out of its
//! own body) now answers to the name of the face that was pushed, so the cache of such a design
//! holds that name there. A cache saved before this has none: opened with it, a reference to a
//! pushed face reads lost, as it did, until the design is evaluated again; the next save writes
//! it. The last release reads the name as one more synonym.
