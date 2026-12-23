//! Sheet sketches save regular polygons with their side count, placement mode, rotation and
//! member ids. Older drawings have no polygon associations, so their lines and relations stay as
//! drawn. The last release warns about the newer format, opens what it can read and preserves
//! fields it cannot read. It keeps a polygon record while it edits the lines the record names,
//! so reading retires a record that no longer matches its sheet sketch, and the drawing opens
//! with those lines and relations as drawn.
