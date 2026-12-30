//! A path pattern can save `distance_formula`: how far along the path from the original each copy
//! sits, as a formula of the copy's number `n` (`5 mm * n^2`), instead of a step or a
//! first-to-last distance. An older design has no such field, and its path patterns keep their
//! saved step or distance as before. The last release opens a design that has it with its notice
//! that a newer SolidCraft saved it, keeps the field when saving, and reads the pattern's saved
//! step, which is 0 for a pattern placed by a formula.
