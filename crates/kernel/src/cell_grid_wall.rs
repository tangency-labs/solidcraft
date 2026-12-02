//! Cell Grid on a cylinder wall (#23010): the solidcore types the app's wall cell grid names,
//! re-exported so app crates reach them through this crate. Computes nothing itself.

pub use solidcore_record::cell_grid::{CellGridSpec, CellShape, Clip};
pub use solidcore_record::cell_grid_wall::{SectorMaster, WallDepth};
pub use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
