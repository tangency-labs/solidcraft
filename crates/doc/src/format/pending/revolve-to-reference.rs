//! A revolve's To Object can be a construction plane through its axis or a construction point, an
//! origin plane or the origin (#8527): `to_ref`, a reference as the construction features save
//! one, found again on each evaluation so the revolve follows it. `to` still holds a point on it,
//! so the revolve still reads as To Object. Older designs need no transformation: without the
//! field `to` is the point it was saved with. The last release asks for an update (the version
//! stamp) instead of turning to the saved point, where the reference no longer is once it moves.
