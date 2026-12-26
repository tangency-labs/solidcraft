//! KiCad component links keep the `solder_mask` import option (`none` or `mesh`).
//! Older records without the option use `none`, preserving their imported board.
//! The last release warns about the newer format, opens what it understands and keeps the rest.
