//! A design's model cache keeps, for each body a pattern or mirror of features made, the name of the
//! body it is a copy of and the number of the copy (`copied_from`, #41598): the copy has that body's
//! material. A cache saved before this has none: opened with it, the copies of features that made one
//! body between them have that body's material, and the others the default one until the design is
//! evaluated again; the next save writes it. The last release opens a design saved with these records
//! with its notice of a newer format and ignores them. The cache is no part of the design itself: a
//! save there writes its own, without them, and that file opens here as one saved before this does.
