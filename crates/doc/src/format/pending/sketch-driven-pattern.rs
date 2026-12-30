//! Sketch-driven patterns store the layout sketch and the identities of the reference,
//! omitted points and evaluated placements. The Point tool records a serial on each site.
//! Existing points have no serial, so opening a design never promotes incidental geometry.
//! The last release warns about the newer format and preserves what it cannot read.
//! Sketch-level owners guard against older saves restoring serials by point index.
//! Uncertain sites require pattern repair. Chained site patterns keep their immediate
//! source occurrences in seeds, one per block. Older chains adopt their order on rebuild.
