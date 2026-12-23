//! A Fillet's `fit: keep_edge`, which the last release writes for a concave round taller than the
//! wall it rises on (the round ends on the wall's top edge, tangent to the floor only), is gone:
//! the default exact fit builds that round now (the edge-contact round), so a design that has
//! `fit: keep_edge` reads as the default exact fit and builds the same body. Nothing new is saved:
//! a fillet written back has no `fit` (an exact fit never saves one), and `reduce` and `taper` are
//! as before. Older designs never have the word, so no step is needed. The last release warns
//! about the newer format number and opens what it can read (`crates/doc/src/newer_file.rs`): a
//! design saved here has no `fit` on such a fillet, so the last release builds it with its own
//! exact fit, which refuses a concave round taller than its wall, and the feature shows that error
//! there until the design is opened in this release.
