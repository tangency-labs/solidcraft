//! What `FeatureKind::SurfaceInsertKnot` and `FeatureKind::SurfaceRemoveKnots` keep of the net their
//! knots were read on (`made_on`, see `surface-knots.rs`) says two things more (#42447): `own`
//! (`{at, u, v}`: the point the face was picked at and the vectors of `runs`, as the body was before
//! its in-place Moves) and `turned_over` (whether an odd number of Reverse Normals had turned the
//! face over before the edit). Each is left out where it was not read.
//!
//! A design without them opens unchanged, with no step: its knots are told from the net, the sense
//! and `runs`. An edit in it is refused by name (`net_turned`) where these leave room for u and v
//! having been swapped: where u turns to v the other way round than it did, and where a net that is
//! the same both ways has its directions turned by half the angle between them or more. A build that
//! knows `surface-knots.rs` but not this file opens a design with them with a newer-format warning,
//! reads `made_on` as it did, and ignores the two.
