//! A Pattern on Path along a body's edges saves the persistent name of the corner its path starts at,
//! after the names of its edges in `edge_names`, so the copies keep that end when the body changes
//! size (#41620). An older design has no such name and starts at the end nearest the first pick, as
//! before, until its path is picked again. The last release warns about the newer format number and
//! starts at the end nearest the first pick.
