//! A Boss that stands at several places saves them (#25078): `positions` holds the picked places
//! beside `position`, `place_ids` the numbers their faces are named with once an edit removed or
//! reordered some, and `points` the sketch and the ids of its points when the bosses stand at
//! sketch points (`position` is then a pick on the face they stand on). A Boss saved before has
//! neither and stands at its `position` alone, as before. The last release opens a design saved
//! by this build with a warning about its newer format number, ignores them and makes the one boss
//! at `position`.
