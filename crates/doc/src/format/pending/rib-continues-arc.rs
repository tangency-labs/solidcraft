//! Rib and Web save whether a wall that runs on past an end of its curves goes straight along the
//! tangent or keeps the end's own curve. Older designs have no such field and go on straight, as
//! they did. The last release warns and preserves the field on save, but builds the straight
//! extension.
