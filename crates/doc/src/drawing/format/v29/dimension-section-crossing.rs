//! A drawing's named point (`ModelPoint`) can now be where a named edge crosses the cutting plane
//! of the section view it is read on (`{"crossing": {"edge": ModelEdge, "near": [x, y, z]}}`): a
//! corner the section draws, as where its cut crosses a hole's rim, which is no vertex of the model
//! (#24290). Of the edge's crossings, the one nearest `near` is taken.
//!
//! An older drawing has none and is read as it was: nothing is rewritten, so there is no step.
//! The last release does not know the `crossing` shape on `ModelPoint`: it warns about the newer
//! format number, opens the rest of the drawing and keeps any record with a crossing untouched.
