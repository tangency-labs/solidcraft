//! A saved clash check keeps the gap between two cables away from the split they join at as a
//! finding of its own, beside the one of the split (#44956): `elsewhere: true` on the finding
//! (omitted when false). Older designs have no such finding and nothing is rewritten: a gap like
//! that is new to the first check after. The last release warns about the newer format number,
//! opens what it can read and keeps the rest: it ignores `elsewhere` and compares one of the two
//! findings with the pair.
