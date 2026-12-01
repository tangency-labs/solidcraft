//! Hole stacks ([`HoleStacks`]): the places a rivet, bolt or pin can pass through two or more
//! touching bodies, read from their records' exact faces. The options and the answer are the
//! record's (`solidcore_record::hole_stacks`).

use solidcore_record::brep::Brep;
pub use solidcore_record::print_bridges::{Finding, Kind};
pub use solidcore_record::hole_stacks::{Options, Stacks};

use crate::Backend;

/// A hole-stack query the kernel refuses, in its words: more holes than one call answers, or too
/// many nearly coaxial holes to compare.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct HoleStacksRefused(pub String);

/// The hole stacks of one kernel ([`crate::OpKind::HoleStacks`]).
pub trait HoleStacks: Backend {
    /// The hole stacks among `records`: every set of coaxial holes through two or more touching
    /// bodies, and the holes in no stack, shaped by `o`.
    fn hole_stacks(&self, records: &[&Brep], o: &Options) -> Result<Stacks, HoleStacksRefused>;

    /// The overhangs of `record` that want a one-layer floor when its layers stack along
    /// `direction`: steps with a smaller hole continuing upward, and the roofs of horizontal
    /// holes, in face order (`solidcore_record::print_bridges`).
    fn print_bridges(&self, record: &Brep, direction: [f64; 3]) -> Result<Vec<Finding>, HoleStacksRefused>;
}
