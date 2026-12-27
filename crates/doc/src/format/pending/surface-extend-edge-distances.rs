//! A Surface Extend feature may save `edge_distances` (#34041): the distances of its picked edges
//! after the first, one per point of `edges` past the first, in their order (`distance` stays the
//! first edge's); and `varying`: picked edges whose distance changes along them, each `{edge,
//! places}`, `edge` its number among `edges` and `places` a size that varies (`SizePlaces`): `at`,
//! the point where the edge's own distance is, and `then`, the other places, each `{at, size}`.
//! This build writes one place in `then` and refuses more by name; a later one that builds a
//! distance between more places saves them in the same list. A feature given one distance saves
//! neither field, as before, so older designs need no transformation. The last release warns about
//! the newer format number; it can't read the two fields, so it keeps what it can't read and moves
//! every edge by `distance`, the first edge's, all along it. Where that first distance is a varying
//! one that is 0 at its first place, it refuses the feature as it refuses any distance that isn't
//! positive.
//! With either, the feature also saves `distances_saved_with`: the `distance` and the `edges` they
//! go with, in `settings` its `mode` and `neighbours` where they aren't the default ones, and as
//! `sheet` its `body`: the id of the feature that made it and its place among that feature's bodies, then
//! that feature's component where it isn't the root, or its name where no feature made it. An older build writes all three back as they came, whatever it did to the feature; where its
//! distance, edges, sheet or those settings are not the same any more, or it goes up to a target, this
//! build drops them with a warning, and every edge moves by `distance`, as that build showed.
//! `inputs` beside them has the design's `units` and the parameter `names` of `edge_distances` and of
//! the sizes in `varying`, in that order. A release that changes the units leaves a distance it can't read
//! as it was written: a feature with one that is another length in the new units (`1/4`, in inches and then in
//! millimetres) loses them in the same way. It saves no names for them either: they get the ones in
//! `names` back where nothing else has them. They are the feature's last inputs, after the angle, so
//! that the names that release does save stay right.
//! Where they are the same, the model that build saved with the design (every edge moved by
//! `distance`) is not taken for the feature's, nor kept as the saved body: the design is evaluated.
