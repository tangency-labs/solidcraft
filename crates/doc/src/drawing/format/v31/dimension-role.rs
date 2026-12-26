//! Save a dimension's `role`: `auxiliary` (a reference dimension, its number shown in parentheses)
//! or `exact` (a basic dimension, its number shown in a box), the same role a sketch dimension
//! saves. A normal dimension saves no role, so older drawings have none: their dimensions are
//! normal, and nothing is rewritten. The last release can't read the key, so it warns about the
//! newer format number, sets aside only the dimensions that have a role, keeps them through a save,
//! and opens the rest.
