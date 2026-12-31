//! A Split Body whose piece is picked by a point (`keep_name_at`, or the `at` of the one piece it keeps)
//! saves in `name_kept_by` which piece was at the point when it was picked (#45358), then
//! `[id, "picked"]`. The piece is saved as a split without a point saves it
//! (`[[1, "piece:0"], [1, "picked"]]`). Where several planes cut at once it is the piece's side of each
//! (`[[1, "sides:+-"], [1, "picked"]]`), and a third entry has a face of the body only it has of those on
//! the same sides (`[1, "F1:+x"]`). For the one piece kept, whose sides are saved already, it is such a
//! face alone. That piece is the picked one on every later rebuild, wherever the point lies by then: in it,
//! in another piece, or in none, which fails only where the piece is not saved. An older design doesn't have
//! the `picked` entry: its point decides, as in the build that saved it, and the piece is stored before
//! the design is first edited, so no step is needed. The last release opens a design that has the
//! entry with a warning about the newer format, and there the point decides on every rebuild.
