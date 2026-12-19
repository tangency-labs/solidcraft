//! Sketches save editable regular polygons with their side count, placement mode, rotation and
//! member ids. Older designs have no polygon associations, so their lines and relations stay as
//! drawn. The last release warns about the newer format, opens what it can read and preserves
//! fields it cannot read (see crates/doc/src/newer_file.rs). It keeps a polygon record while it
//! edits the lines the record names, so reading retires a record that no longer matches its
//! sketch: the design opens, its lines and relations stay as drawn, and `doc.open` says which
//! polygon is plain lines now.
