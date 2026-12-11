//! A join that keeps touching bodies apart saves the names given to the pieces it splits off in
//! the feature's own `split_names`, apart from its `body_names`. An older design has none, so its
//! pieces are named after their targets (`A (1)`), as before. The last release warns about the
//! newer format, opens the design and names those pieces after their targets.
//!
//! The model cache keeps, per join, the names of the pieces it split off (`split_off`), so a
//! rename after the design opens finds the join that names a piece. A cache without it is read
//! as before; the last release ignores it.
