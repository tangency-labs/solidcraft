//! A midplane between two planes that meet may save `other_bisector: true`: it halves the larger
//! angle between them instead of the smaller (#36621). Older designs have no `other_bisector` and
//! keep the midplane they had. Nothing is rewritten. The last release warns about the newer format
//! number, opens what it can read and keeps the rest; it shows the usual midplane.
