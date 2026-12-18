//! A drawing's views can look along a reference (`kind: {"looking": {"parent", "toward", "look"}}`):
//! an auxiliary view of its parent seen along `look`, a unit in the design's frame (an edge's
//! direction or the reverse of a face's normal, read exactly from the model when the view was made),
//! so the edge shows end-on or the face at its true shape; placed at a point on the side `toward`
//! of its parent (a unit on the parent's paper), at its parent's scale and settings. An older
//! drawing has none and reads as it is, with no upgrade step. The last release warns about the newer
//! drawing format and keeps the view it can't read.
