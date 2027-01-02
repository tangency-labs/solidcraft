//! A matched tangent saves the cylindrical wall as a named axis and stores a surface gap
//! expression. The solver recomputes the signed axis-to-plane offset from the current wall
//! radius and gap on every rebuild. Older designs retain their existing circle-centre tangents.
//! The previous release warns that a design uses a newer format; it can read the wall-axis
//! reference and saved placement, but cannot maintain its tangent gap through later radius edits.
