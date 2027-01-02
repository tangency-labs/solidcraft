//! A Vertex Chamfer saves, beside the point of each corner it cuts, the corner's name in the
//! feature's `edge_names` (#46527): the names of the faces that meet there
//! (`F2:+z|F2:-x|F2:-y`), as a sketch link to a vertex saves it. The cut then stays on its corner
//! when an earlier change moves it. An older design has no names, needs no rewrite and finds each
//! corner by its point, as it did, until its corners are picked again. The last release opens a
//! design that has them with a warning about the newer format, cuts the corner nearest each saved
//! point, and keeps the names when saving. Its Vertex Chamfer window drops them; an edit of
//! `vertices` by command there leaves them, and this version then follows the corners they name.
