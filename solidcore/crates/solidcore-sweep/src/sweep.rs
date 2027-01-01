//! Sweeps: extrusion, revolution, translational and rotational sweeps, skinning
//! (lofting) of profiles into surfaces and solids.
//!
//! Upstream: `SmSweepGeometryCreation`, `SmTransSweepGeometry`,
//! `SmRotationalSweepGeometry`, `SmTopologySweep` in `source/SMLib`, and the sweep
//! entry points of `SM_API/SmApiBrep` and `SM_API/SmApiSurfaces`.

pub use solidcore_kernel::sweep::analytic_revolution;
pub mod api_brep;
pub mod api_surfaces;
pub mod blended_revolve;
pub mod bounds;
pub mod canal;
pub mod cornered;
mod crossed_profile;
pub mod directed;
pub mod extrude;
pub mod loft_end_frames;
pub mod loft_rails;
pub mod loft_sections;
pub mod past_face;
pub mod point_dome;
pub use solidcore_kernel::sweep::rotational_sweep_geometry;
pub mod screw;
pub mod section_blend;
pub mod segments;
pub use solidcore_kernel::sweep::skin_ends;
pub use solidcore_kernel::sweep::skin_through_stack;
pub mod skin_flat_walls;
pub mod skin_planar_g1;
pub mod skin_round_walls;
pub mod stations;
pub mod sweep_clearance;
pub mod swept_volume;
pub use solidcore_kernel::sweep::topology_sweep;
pub use solidcore_kernel::sweep::trans_sweep_geometry;
