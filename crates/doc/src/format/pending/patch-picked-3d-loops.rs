//! A surface patch's `spatial_loops` may name a loop that `sketch.inspect` does not list, because
//! another curve joins two of its corners (#45598): the curves of one loop of a wire network.
//! Nothing new is saved and older designs need no transformation: a patch whose loop another curve
//! has since joined, refused before, now fills it. The last release opens a design with this
//! change with a warning about the newer format and refuses such a patch ("another curve joins
//! them"), keeping what it saved.
