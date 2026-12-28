//! A design's model cache keeps, for each body a pattern or mirror of features made, the name of the
//! body it is a copy of (`copied_from`, #41598): the copy has that body's material. A cache saved
//! before this has none: opened with it, the copies of features that made one body between them have
//! that body's material, and the others the default one until the design is evaluated again; the next
//! save writes it. The last release ignores the records it does not know.
