//! Save a weld's suppressed state (`suppressed`: no bead built or drawn, no symbol shown) and a
//! symbol deleted from the model (`symbol_deleted`: the bead stays). Both are left out when false,
//! and older designs have neither: every weld is built and shows its symbol, as before. The last
//! release warns about the newer format and preserves the weld data it cannot read when saving.
