//! A butt weld's `root` can be `backing_permanent` or `backing_removable` (a backing strip left in
//! place or taken off after welding, ISO 2553:2019 `M` and `MR`), and its picks can have a
//! `backing` group: the face of the strip the root lies on (T50). Older designs have neither and
//! read as before. The last release opens such a design with a warning about the newer format and
//! keeps what it can't read: it refuses either value when it reads a weld, so it leaves the design's
//! welds out while it is open and writes them back as they came when it saves
//! (`crates/doc/src/newer_file.rs`).
