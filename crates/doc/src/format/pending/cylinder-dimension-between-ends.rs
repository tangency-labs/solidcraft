//! A drawing's cylinder dimension may save `between_mm` (#24363): its line runs across the cylinder,
//! between its two silhouettes, that many paper millimetres along them from their lower end. Older
//! designs need no transformation: they have no `between_mm`, which means the usual line past an
//! end, laid out by `offset_mm` as before. The last release warns about the newer format number;
//! it can't read `between_mm`, so it keeps what it can't read and draws the line by `offset_mm`.
