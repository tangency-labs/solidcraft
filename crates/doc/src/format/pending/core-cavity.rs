//! A `core_cavity` feature (#34016) makes the two halves of a mold round a part. It saves `body`
//! (the part), `plane` (the parting plane, a plane reference) and `margin` (a length expression,
//! 0 when absent), and, each absent when it has its default, `pull` (a direction; the plane's
//! normal), `flip` (false), `margins` (six length expressions, one for each side of the stock),
//! `corners` (four points, one corner of the stock box and its three neighbours, instead of
//! margins) and `shrinkage` (percent). The feature's `body_names` name the core, then the cavity. Older designs have no such feature, so
//! nothing in them is rewritten. The last release does not know the feature: it opens a design
//! that has it with a warning about the newer format, keeps the feature's place on the timeline
//! with an error saying a newer SolidCraft is needed to build it, builds the rest and keeps the
//! feature as it came when saving.
