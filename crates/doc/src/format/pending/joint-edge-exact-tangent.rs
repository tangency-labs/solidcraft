//! A joint origin on an edge (`Snap::Edge`) may save `exact_tangent: true`: a curved edge's middle
//! and directions come from its exact curve. New and re-picked origins save it. Older designs have
//! no `exact_tangent` and keep the direction the display chords gave, so no joined part moves.
//! Nothing is rewritten. The last release warns about the newer format number, opens what it can
//! read and keeps the rest.
