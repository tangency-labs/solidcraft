//! Plane at Angle stores `auto_base` when no reference plane was picked. The saved base
//! is then the XY frame used to choose XY or XZ as the axis moves. Older designs lack
//! the flag and keep their chosen reference. The last release warns about the newer
//! format, opens what it can read and preserves what it cannot.
