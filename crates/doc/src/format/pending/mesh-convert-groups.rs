//! Convert Mesh saves `groups` when triangles were put in face groups by hand: for each one its
//! triangles and what they become, and once the mesh their numbers are of (#37829): a digest of its
//! triangle list and a few numbers of its shape, which a move of the mesh keeps. Designs without it
//! build as before, every group as the fitter finds it. The last release warns about the newer
//! format, builds the faces it finds itself and keeps the unknown field on save.
