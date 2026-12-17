//! A Pattern of components can save `seeds`: the placements it copies its components from, for
//! the components it does not copy from their first placement (a later root-level placement
//! picked by its path, #29369). Its copies are placed from those placements, and follow them when
//! a joint moves them. Patterns saved before have none and copy every component from its first
//! placement, as they did; a pattern that copies only first placements still saves none. The last
//! release opens a design saved by this build with a warning about its newer format number, and
//! places such a pattern's copies from each component's first placement.
