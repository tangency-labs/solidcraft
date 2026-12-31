//! Sheet and view sketches save a three-point angle dimension as `angle_points`, referencing an
//! outer arm point, a vertex point, a second arm point and the angle in radians. Older drawings
//! have no such constraint and open as before. The last release warns about the newer drawing
//! format and preserves sketches it cannot read on save.
