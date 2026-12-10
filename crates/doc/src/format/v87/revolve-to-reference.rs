//! A revolve's To Object can be a construction plane through its axis or a construction point, an
//! origin plane or the origin (#8527): `to_ref`, a reference as the construction features save
//! one, found again on each evaluation so the revolve follows it. `to` still holds a point on it,
//! so the revolve still reads as To Object. Older designs need no transformation: without the
//! field `to` is the point it was saved with. The last release warns about the newer format number,
//! opens the design and keeps `to_ref`, but turns to the saved point: where the reference was when
//! the revolve was made, not where it moves.
