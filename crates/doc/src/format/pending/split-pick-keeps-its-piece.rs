//! A Split Body whose piece is picked by a point (`keep_name_at`, or the `at` of the one piece it keeps)
//! saves in `name_kept_by` which piece was at the point when it was picked (#45358): the piece as a split
//! without a point saves it, then `[id, "picked"]`, so `[[1, "piece:0"], [1, "picked"]]`. That piece is
//! the picked one on every later rebuild, wherever the point lies by then. An older design doesn't have
//! the second entry: its point decides, as in the build that saved it, and the piece is stored before
//! the design is first edited, so no step is needed. The last release opens a design that has the
//! entry with a warning about the newer format, and there the point decides on every rebuild.
