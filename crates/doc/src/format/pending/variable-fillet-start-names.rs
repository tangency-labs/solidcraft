//! A variable or spline fillet saves `fillet_start_names`: the persistent vertex name of the
//! start end of each picked edge (or of the start corner for a face-picked variable fillet,
//! #40866). On rebuild each end keeps its assigned radius even when an upstream edit stretches,
//! shrinks, moves or rotates the edge past its old midpoint. An older design has none and needs
//! no step: it evaluates with the stored `start` point as before. The last release warns about
//! the newer format number, ignores the unknown field and evaluates using `start`, as it always
//! did.
