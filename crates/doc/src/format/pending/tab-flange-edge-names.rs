//! A tab's sketch lines are stored on the sheet and name its rims as `side:F<tab feature>/<curve>`.
//! Older designs named flanges on a tab by the bend role of the panel edge (`far`, `end0`, `past1`,
//! and the like) and lost the flange when the tab moved (#40861). As an older design opens, sheet
//! flanges and hems still saved with those roles are read at their pick points on the free edge the
//! sheet names now, so the part rebuilds where the pick lies. Designs saved with this change list
//! it in `format_pending` so the step does not run again. The last release opens a design saved
//! with this change with its notice that a newer SolidCraft saved it, reads all features as usual,
//! and preserves any unknown fields (`crates/doc/src/newer_file.rs`).