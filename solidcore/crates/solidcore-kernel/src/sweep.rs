//! What of sweeping the layers below it name: the topology sweep with the rotational and
//! translational sweep geometry it builds with, the multi-section blend's surface and the skin with
//! end tangents primitive creation lofts with. The sweeps themselves are `solidcore-sweep`'s.

pub mod analytic_revolution;
pub(crate) mod ring_walls;
pub mod rotational_sweep_geometry;
pub mod section_blend;
pub mod skin_closed;
pub mod skin_ends;
pub mod skin_through_stack;
pub mod topology_sweep;
pub mod trans_sweep_geometry;
