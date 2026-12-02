//! What laying a sheet out flat gives: where each panel's chart lies, each panel and bend zone
//! in the flat frame, what each joint trims, and the cuts. Plain data, beside the record's own
//! (`solidcore-record`'s `develop`, which `solidcore-convert` copies field by field).
//!
//! Not upstream (SolidCraft's sheet development, moved into the kernel, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::data::{Development, EdgeFrom, FlatPanel, Mismatch, Trim, Zone};
use super::Rigid2;
use cad_values::Vec2;
use cad_values::Region2;

