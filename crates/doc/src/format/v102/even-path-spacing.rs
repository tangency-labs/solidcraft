//! A path pattern can save `even_spacing: true`: instead of a step or a first-to-last distance,
//! each rebuild spreads its copies evenly over the path left after the start point, or over one
//! lap of a closed path. An older design has no such field, and its path patterns keep their
//! saved step or distance as before. The last release opens a design that has it with its notice
//! that a newer SolidCraft saved it, ignores the field and reads the pattern's saved step, which
//! is 0 for an evenly spaced pattern.
