//! Planar prisms: profiles of lines, arcs, conics and Béziers in a frame's coordinates, the
//! exact reading of a curve in a plane, a planar sheet read back as regions, a region extruded
//! between two levels, a channel between two walls filled to a region ([`fill`]) and two walls
//! cut back to the line touching both ([`bridge`]), the
//! certified section of a body that is a uniform prism, and straight members: a section run
//! along a line, its ends where trims and butt joints put them.
//!
//! Not upstream: SolidCraft's planar regions and prism measures (`prism_curve.rs`,
//! `prism_measure.rs` and the geometry of `prism.rs`), moved into the kernel so the layers above
//! compute no geometry (docs/layers.md §1). Their recipes (the planar boolean and extrusion) are
//! `solidcore-ops`'.
//!
//! Every query here returns its value with a proved bound, exactly, or not at all (`None` or a
//! typed refusal): it decides nothing at a tolerance it cannot prove (owner rule 13564). The
//! exception is [`fill`], a construction that keeps the margins its docs give, with the two
//! queries it is built from, [`profile::loop_crosses`] and [`fill::arc_clearance`]: they decide
//! at the near-miss tolerance ([`profile::near_miss`]), not at a proved bound.
//! [`bridge`] is a construction too: it finds its line and its walls' ends in closed form and
//! takes two points within the kernel's zone tolerance as one.

pub mod arc_conversion;
pub mod bounds;
pub mod bridge;
pub mod circles;
pub mod end_move;
pub mod extrude;
pub mod fill;
pub mod fit;
pub use solidcore_kernel::prism::band;
pub use solidcore_kernel::prism::inset;
pub use solidcore_kernel::prism::measure;
pub use solidcore_kernel::prism::placement;
pub use solidcore_kernel::prism::profile;
pub use solidcore_kernel::prism::reach;
pub use solidcore_kernel::prism::read;
pub use solidcore_kernel::prism::section;
pub use solidcore_kernel::prism::section_measure;
pub mod recognition;
pub use solidcore_kernel::prism::sheet;
pub mod shell;
pub mod transform;

#[cfg(test)]
mod tests;
