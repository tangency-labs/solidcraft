//! Recognize Sheet Metal saves `keep_radii` where each bend modelled with its radius keeps it, in
//! place of the rule's. An older design has none and its bends stay at the rule's radius, as it
//! was made. The last release warns about the newer format number, opens the design and bends every
//! corner at the rule's radius, saying so.
