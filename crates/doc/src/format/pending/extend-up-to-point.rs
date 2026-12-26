//! Surface Extend can extend up to a point or a vertex (#34040): a `SurfaceExtend` feature's
//! `up_to` may be `{"point": [x, y, z]}` (a point, kept in the sheet's frame as a plane given by
//! its place is) or `{"vertex": {"body": ..., "point": [x, y, z], "name": ...}}` (the vertex of that
//! body named `name`, after the faces that meet at it, as a Sketch Project link's `vertex_name` is;
//! `point`, where it was picked, is kept in that body's frame as a face's point is; `name` is left
//! out where the body's faces have none). Either stops the extension on the plane through the
//! point square to the direction it leaves the picked edge in. Older designs need no
//! transformation: none of them holds either form, and every `up_to` they hold means what it did.
//! The last release warns about the newer format number; it can't read the new `up_to`, so it
//! keeps what it can't read and the feature fails there instead of extending.
