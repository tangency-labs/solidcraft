//! A coil may save `"section": "triangle_outward"` (#38634): the equilateral triangle of side
//! `section_size` with its point away from the axis and its flat side toward it, for a thread on a
//! rod. `"triangle"` keeps its point toward the axis, so older designs build as before and nothing
//! is rewritten. The last release warns about the newer format number, keeps such a coil as a
//! feature it can't read (it builds nothing there) and writes it back as it was when saving.
