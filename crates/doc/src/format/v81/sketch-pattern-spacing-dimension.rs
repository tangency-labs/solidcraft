//! A rectangular sketch pattern made or edited now keeps a spacing dimension for each direction
//! set by count and spacing with a copy along it: a `pattern_spacing` constraint with the
//! pattern's id, `second` for the second direction (left out when false), the spacing as its
//! `value` and a model parameter carrying the spacing's expression, which leaves the pattern's
//! own `expressions`. Driving, it sets the pattern's spacing; `"driven": true`, other
//! constraints set it and it measures it. Older designs have no such constraint, so their
//! patterns keep their own spacing and nothing is rewritten. The last release warns about the
//! newer format and can't read the constraint type, so a sketch holding one keeps its place on
//! the timeline as a feature it can't build, which saving keeps (`crates/doc/src/newer_file.rs`).
