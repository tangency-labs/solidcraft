//! An edge flange's bends can unfold by a K-factor of their own (#32315): a `SheetFlange` feature
//! may carry `k_factor` (an expression, 0 to 1) or `bend_allowance` (a length, the flat length of
//! each of its bends at the bend's own angle), in place of its sheet's rule's K-factor. Older
//! designs carry neither, so their bends unfold by the rule as before and need no
//! transformation. The last release warns about the newer format number; it can't read the new
//! inputs, so it keeps them and unfolds those bends by the rule's K-factor: the folded part is
//! the same, the flat differs.
