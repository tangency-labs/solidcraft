//! Save a drawing dimension's `role`: `auxiliary` (a reference dimension, its number shown in
//! parentheses) or `exact` (a basic dimension, its number shown in a box), the same role a sketch
//! dimension saves. A normal dimension saves no role, so older designs have none: their dimensions
//! are normal, and nothing is rewritten. The last release warns about the newer format number and
//! opens the design; a drawing it cannot read for a dimension's role is left out and put back as
//! it was when the design is saved.
