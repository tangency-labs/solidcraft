//! A design's file keeps each drawing's last view lines and its shaded views' last pictures (the
//! sheet cache, `cache/drawings/`, #3890 and #5624): one entry for each drawing, holding each view's
//! lines that were up to date when the design was saved and what they were drawn from, and one PNG
//! part for each picture of a shaded view, with the looks and dpi it was drawn at. Opening the
//! design with the build that saved it shows those lines and pictures at once, without drawing them
//! again, while the model shows what they showed and the bodies look as they did. Nothing in the
//! timeline or the drawings changes.
//!
//! An older design has no sheet cache and needs no step: its drawings draw their views and pictures
//! again when they open, as they did.
//!
//! The last release warns about the newer format number and names this change among those it
//! doesn't know (`crates/doc/src/newer_file.rs`). A sheet cache is read back only by the build that
//! wrote it (its entry records that build, `docs/design-container.md`), so that release draws the
//! drawings again from the model it builds from the timeline. Nothing in the design is lost: saving
//! there leaves the cache out, and the next save with a build that has this change writes it again.
