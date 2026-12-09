//! An Offset Plane made from a planar face saves `centred: true` on its face reference: the plane's
//! origin is the middle of the face (its area centroid), found again on each rebuild, so it follows
//! the face as it is resized. An Offset Plane made from a sketch saves a new plane reference,
//! `{"type": "sketch", "sketch": {"type": "sketch_plane", "sketch": <id>}}`: the sketch's plane,
//! with its origin at the middle of the sketch's geometry. Older designs need no transformation:
//! without `centred` a face plane keeps the origin it was saved with, where the world origin falls
//! on the face, so every plane, and everything sketched on one, stays where it was. The last release
//! opens such a design with a notice that it comes from a newer format and asks for an update; it
//! drops `centred` (the plane takes its saved origin) and cannot read a plane from a sketch, which it
//! keeps when it saves the design.
