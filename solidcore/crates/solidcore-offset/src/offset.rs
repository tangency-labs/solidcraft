//! Offsetting and shelling of solids and surfaces.
//!
//! Upstream: `SmOffsetExecutive`, `SmOffsetGeometryCreation`, `SmOffsetSurface`,
//! `SmOffsetCurve` in `source/SMLib`, and the offset/shell entry points of
//! `SM_API/SmApiBrep`.

mod boss_over_edge;
mod broken_pocket;
pub mod construction;
pub mod curve_on_surfaces;
pub mod draft;
pub mod filled_holes;
pub mod flat_ends;
pub mod offset_executive;
pub mod offset_faces;
pub mod offset_geometry_creation;
pub mod screw_reach;
pub mod shell_seams;
pub mod thin_features;
mod thread_in_place;
pub mod wall_room;
