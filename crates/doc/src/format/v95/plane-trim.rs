//! Split Body can save an ordered set of trimming planes and the retained piece's sides. When
//! those sides enclose disconnected pieces, it also saves a point identifying the retained piece.
//! Existing splits keep their original tools and behavior. The previous release warns about the
//! newer format, opens what it can read, and preserves the new data.
