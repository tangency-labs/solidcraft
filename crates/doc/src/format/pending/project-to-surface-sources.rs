//! Project to Surface saves a named model edge or the boundary curve ids of a trimmed
//! sketch profile as a link source. New links keep their target face name when available.
//! Older designs retain their sketch-curve links and point picks. The last release warns
//! about the newer format, opens what it can read and keeps the rest on save.
