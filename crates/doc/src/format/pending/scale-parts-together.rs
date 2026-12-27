//! A Scale saves `placed: true` for its bodies (#40872), as its pick does for the point: bodies of
//! several parts are scaled as one where their parts are placed, about the origin, a point given by
//! its place or the centre of them all. A Scale saved without it, so every one the last release saved,
//! scales each body by the same numbers in its own part, as before: a design saved before keeps its
//! shape, and an edit that keeps the point and the bodies keeps that too. Older designs need no step:
//! the field missing says it. Bodies of one part come out the same with it and without. The last
//! release opens a design with this change with a warning about the newer format and keeps the field
//! it cannot read when saving. It builds such a Scale as before; where that is another place, it says
//! so and keeps the bodies as they were saved.
