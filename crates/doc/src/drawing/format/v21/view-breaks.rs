//! Saves optional parallel presentation breaks on an individual drawing view. Older drawings
//! read with no breaks. Band positions stay in unbroken view-plane model millimetres, while the
//! gap stays in paper millimetres. Breaks are never inherited by projected views. The previous
//! release warns about the newer drawing format, opens what it can read and preserves fields
//! it cannot interpret when saving. No rewrite of older drawings is needed.
