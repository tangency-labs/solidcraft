//! Developing a developable surface onto the plane, with proved bounds.
//!
//! Not upstream. Two operations any sheet development needs of a kernel: the map that lays a
//! plane, cylinder or cone region flat keeping lengths and angles ([`chart`]), and the cubic
//! pieces that follow a curve carried into the flat, each proved within a tolerance of it
//! ([`hermite`]). What a sheet metal part is made of (panels, joints, bends, reliefs) is the
//! application's.

pub mod chart;
pub mod hermite;
mod plane;
mod seg;
