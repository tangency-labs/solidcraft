//! A Surface Offset feature may save `varying` (#34045): distances that change across the faces they
//! move, each `{face, places}`, `face` the number among `faces` of the pick it is for (left out:
//! every pick) and `places` a size that varies (`SizePlaces`): `at`, the point where the pick's own
//! distance is (its entry of `face_distances`, or `distance`), and `then`, the other places, each
//! `{at, size}`, all in the frame `faces` are in. This build writes one place in `then` and refuses
//! more by name; a later one that builds a distance between more places saves them in the same
//! list. With `picks_on_bodies` (`surface-picks-on-their-source.rs`) that is the sheet's own frame, so
//! the places go with it when its part moves, as the picks do. A feature whose distances don't vary
//! saves none, as before, so older designs need no transformation. The last release warns about the newer format number; it can't read the field, so
//! it keeps what it can't read and moves every face by `distance`, the first pick's at its first
//! place.
//! With it, the feature also saves `varying_saved_with`: the `distances` (each entry of
//! `face_distances`, which is saved wherever an entry of `varying` has a `face`, or the one
//! `distance`), the `picks` and the `settings` they go with, the sheet among them as `body`: the id
//! of the feature that made it and its place among that feature's bodies, then that feature's
//! component where it isn't the root. Where an older build changed any of them, or that field is gone, this build drops `varying` with a warning, and the feature builds as
//! that build showed it.
//! `inputs` beside them has the design's `units` and the parameter `names` of the sizes in `then`, as
//! `distances_saved_with` has them for `face_distances`: a feature with a size that is another length in
//! the units a release changed the design to loses `varying` in the same way, and the names come back
//! where nothing else has them. They are the feature's last inputs, after `face_distances`.
//! It is not in `distances_saved_with` (`surface-offset-face-distances.rs`):
//! a build that reads `face_distances` and not `varying` writes that anew after its own edit.
