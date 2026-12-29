//! The derivative-aware numbers the kernel and the solver share (`cad_geom::constraint`) and
//! their record-vector conversion.

pub use cad_geom::constraint::values::of;
pub use cad_geom::constraint::{Dual, Num, V};

#[cfg(test)]
pub use cad_geom::constraint::N;
