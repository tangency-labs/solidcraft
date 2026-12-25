//! Disabled placements: the design's `visibility.disabled_occurrences` lists the occurrence paths
//! of placements turned off with Enable/Disable (each with everything inside it). A disabled
//! placement is drawn see-through, and a click on its faces goes through to an enabled part
//! behind it, while its edges and vertices stay pickable. It still counts in mass, the bill of
//! materials and joints. Older designs have no such list, so every placement is enabled, as
//! before. The last release opens a design with the list with a warning about the newer format,
//! draws every placement as enabled and keeps the list when it saves (`crates/doc/src/newer_file.rs`).
