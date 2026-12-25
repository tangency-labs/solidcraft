//! Surface Extend, Patch, Boundary Surface and paths along edges can save a sheet side by its
//! place around the rim (`F2:side:l1#[rim:4]~3`) in `edge_names` (#40131). An older extension's
//! numbered pick takes the rim name of the same edge when opened, before a resize can change
//! the numbering. Point-only picks stay as saved. The last release warns about the newer
//! format, opens what it can read, keeps the names and falls back to the saved pick points.
