//! Sketch groups can carry sketch patterns, and closed sketch groups can be patterned (#38115).
//! Each `SketchGroup` saves `patterns` (omitted when empty): one entry per carried pattern with
//! its pattern id and captured direction, spacing, offsets, extent and spacing list in the group's
//! frame. Each `SketchPattern` saves `groups` (omitted when empty) for its seed group ids, and each
//! `PatternInstance` saves `groups` (omitted when empty) for its `(seed, copy)` group id pairs.
//! Older designs have none of these fields, so they default to empty and nothing changes for them.
//! The last release opens a design that has them with a warning about the newer format number,
//! keeps them as unknown fields when saving (`crates/doc/src/newer_file.rs`), and opens the sketch;
//! there a closed group's carried pattern relations still drive (so a turned or resized grouped
//! pattern may conflict) and a fixed patterned copy group keeps its axis-length row (which may show
//! a redundancy mark) until opened in a release that reads these fields. If an older release
//! ungroups a patterned seed or copy group and resaves the opaque pattern fields, reopening in
//! this release retires the stale pattern association with a load warning while keeping all
//! surviving geometry and groups intact.
