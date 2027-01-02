//! A Tangent Plane placed without a point saves `centred: true`: on a cylinder or a cone its
//! origin is on the line where it touches, level with the middle of the face, found again on each
//! rebuild. Older designs need no transformation: without `centred` the origin stays at the picked
//! point, so the plane and everything sketched on it stay where they were, also after the plane is
//! edited. The last release opens a design that has it with a notice that it comes from a newer
//! format, drops `centred` (the origin goes back to the picked point) and keeps the rest.
