//! Sketch curves may carry `cut_from`, the linked curve a trimmed, extended or broken piece
//! follows (#8979). Older designs have none and load unchanged. The last release keeps the
//! field (`newer_file.rs`), shows the source again as a construction curve and the pieces still
//! follow it through their ordinary constraints.
