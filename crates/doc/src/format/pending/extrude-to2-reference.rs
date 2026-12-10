//! An extrude's second side's To Object can be a construction plane or point, an origin plane or
//! the origin (#8527): `extent.to2_ref`, a reference as the construction features save one, found
//! again on each evaluation so the second side follows it. `to2` still holds a point on it, so the
//! second side still reads as To Object, and names no face. Older designs need no transformation:
//! without the field `to2` is the point it was saved with. The last release asks for an update
//! (the version stamp) instead of ending the second side at the saved point, where the reference
//! no longer is once it moves.
