//! A connector's point of a Loft or Surface Loft can hold its place on the curve (`at`) as an
//! expression, saved as its text, where it was a number from 0 to 1 (#44657). Older designs hold
//! numbers, which read as before. The last release warns about the newer format number; it can't
//! read a loft with such a text, and keeps that feature as it was saved without building it.
