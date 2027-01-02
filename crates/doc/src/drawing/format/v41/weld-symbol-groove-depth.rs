//! A drawing's weld symbols can save `groove_depth_mm` on a side, how deep its groove is cut into the
//! plates, in mm (the depth of bevel), which AWS writes left of the groove weld size: 10(16). An older
//! drawing has none and needs no step: its symbols are drawn as before and save the same bytes. The
//! last release does not know the field: the app warns about newer drawing data, leaves out the symbols
//! that have it, draws the others, and writes them all back when it saves.
