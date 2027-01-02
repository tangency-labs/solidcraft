//! Save where each click of a weld sits on its part: a pick's `from_edges` gains `at`, the place in the part's own
//! frame, for a click on any face or edge; `lengths` of the two edges beside `inward`; for an edge `inward` from its two
//! ends without `edges`, `on`, the name of its start, and `beside`, the part it touches there, which an edge clicked beside its joint and a face picked
//! alone for a fillet have too, the part it is welded to, with `away`, how far the click was from that joint; for a face clicked
//! for a fillet `on`, the name of its edge that the weld runs along; for a corner or
//! sketch point `part` and `on`, the part it goes with and its corner or face (with that face's two `edges`). `corners_from` holds the same for each of
//! `corners_at`. So a weld stays at the joint it was clicked at when its parts are moved, turned or drawn in another
//! size. On a round edge or face `round` holds one or two of its circles, each `edge`, its name, and `axis`, its centre and a
//! point on its axis in the part's own frame. Older designs have none: their welds are followed as before, and a click made anew has it. The last release
//! warns about the newer format and preserves the weld data it cannot read when saving.
