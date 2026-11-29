//! Sketches save editable regular polygons with their side count, placement mode, rotation and
//! member ids. Older designs have no polygon associations, so their lines and relations stay as
//! drawn. The last release warns about the newer format, opens what it can read and preserves
//! fields it cannot read (see crates/doc/src/newer_file.rs).
