//! A drawing's cylinder, silhouettes or faces dimension may save `between_mm` (#24363): its line
//! runs across what it measures, between their ends, that many paper millimetres along them from
//! their lower end. Written only on a dimension whose line was placed there. An older drawing has
//! none and is read as it was: the usual line past an end, laid out by `offset_mm`, so nothing in it
//! is rewritten. The last release can't read the key (a dimension refuses keys it doesn't know), so
//! it warns about the newer format number, sets the dimension that has it aside and keeps it
//! through a save, and opens the rest.
