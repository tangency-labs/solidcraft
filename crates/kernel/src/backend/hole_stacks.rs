//! solidcore's hole stacks ([`HoleStacks`]): the solidcore-ops call this crate's callers made
//! before the interface existed, its refusal's words kept whole.

use solidcore_record::Vec3;
use solidcore_record::brep::Brep;
use solidcore_record::hole_stacks::{Options, Stacks};
use solidcraft_kernel_api::hole_stacks::{Finding, HoleStacks, HoleStacksRefused};

use super::Solidcore;

impl HoleStacks for Solidcore {
    fn hole_stacks(&self, records: &[&Brep], o: &Options) -> Result<Stacks, HoleStacksRefused> {
        solidcore_ops::hole_stacks::hole_stacks(records, o).map_err(|e| HoleStacksRefused(e.to_string()))
    }

    fn print_bridges(&self, record: &Brep, direction: [f64; 3]) -> Result<Vec<Finding>, HoleStacksRefused> {
        solidcore_ops::print_bridges::print_bridges(record, Vec3::new(direction[0], direction[1], direction[2]))
            .map_err(|e| HoleStacksRefused(e.to_string()))
    }
}
