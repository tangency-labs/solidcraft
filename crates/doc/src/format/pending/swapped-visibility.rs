//! Swap Shown and Hidden: the design's `visibility.swapped` is `true` while what shows is what was
//! hidden, so the opened design says so and the next swap goes back to the normal view. Older
//! designs have no such mark: one saved while swapped opens as a normal view, as before. The last
//! release opens a design with the mark with a warning about the newer format, shows and hides the
//! same items, and keeps the mark when it saves (`crates/doc/src/newer_file.rs`).
