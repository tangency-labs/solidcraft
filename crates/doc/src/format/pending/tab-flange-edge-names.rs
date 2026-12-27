//! Tab sketch lines are stored on the sheet and name rims as `side:F<tab feature>/<curve>`.
//! Older designs named flanges on a tab by the bend role of the panel edge (`far`, `end0`, `past1`,
//! and the like) and lost the flange when the tab moved (#40861). While the sheet rebuilds, a saved
//! bend-role name is matched to the edge whose name would have been that role without the tab's
//! sketch curves, so the part keeps its shape. Designs saved with this change list it in
//! `format_pending` so readers know older edge names are handled at rebuild time. The last release
//! opens a design saved with this change with its notice that a newer SolidCraft saved it, reads all
//! features as usual, and preserves any unknown fields (`crates/doc/src/newer_file.rs`).