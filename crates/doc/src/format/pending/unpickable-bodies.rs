//! Unpickable bodies: the design's `visibility.unpickable_bodies` lists the names of the bodies
//! made unselectable in the browser. Such a body is drawn as always, but clicks and selection
//! boxes in the 3D view go through it to what is behind. Older designs have no such list, so
//! every body is picked, as before. The last release opens a design with the list with a warning
//! about the newer format, picks every body and keeps the list when it saves
//! (`crates/doc/src/newer_file.rs`), unless everything else the design had hidden was shown there:
//! it then saves no `visibility` at all, and the bodies can be picked again.
