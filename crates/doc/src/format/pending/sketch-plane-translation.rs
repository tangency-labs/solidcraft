//! A sketch pasted away from its construction plane saves `plane_translation` in its own
//! component's coordinates. The offset survives a move into the root, where the plane's captured
//! placement is released. Older designs keep their stored placement. They have no separate
//! translation to recover from it. The last release warns about the newer format when opening
//! such a design and preserves the field it cannot read (`crates/doc/src/newer_file.rs`).
