//! Surface Extend, Patch, Boundary Surface and paths along edges can save a sheet side by its
//! place around the rim from an input curve (`F2:face:0#[rim:4:l1]~3`) or a wall's base
//! (`F2:side:l1#[rim:4:base]~3`) in `edge_names` (#40131). Older extensions settle numbered
//! picks on opening, before edits can change the numbering. Sheets without such a rim keep
//! their numbers and record `numbered_edges` so opening needs no further settlement.
//! Point-only picks stay as saved. The last release warns, opens what it can read, keeps the
//! names and unknown fields and falls back to the saved pick points.
