//! The router's hole stacks ([`solidcraft_kernel_api::HoleStacks`]).

use solidcore_record::brep::Brep;
use solidcore_record::hole_stacks::{Bore, Options, Stacks};
use solidcraft_kernel_api::hole_stacks::HoleStacksRefused;
use solidcraft_kernel_api::{HoleStacks, OpKind};

use super::{Which, which};
use crate::backend::Solidcore;

/// The hole stacks among `records`: every set of coaxial holes through two or more touching
/// bodies, and the holes in no stack, shaped by `o`.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn hole_stacks(records: &[&Brep], o: &Options) -> Result<Stacks, HoleStacksRefused> {
    match which(OpKind::HoleStacks) {
        Which::Solidcore => Solidcore.hole_stacks(records, o),
    }
}

/// The bores of one `record`: every round hole (a wall a keyway interrupts too) and every
/// obround slot, each with its diameter and extent and the record's faces and rim edges that
/// make it.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn hole_bores(record: &Brep) -> Result<Vec<Bore>, HoleStacksRefused> {
    match which(OpKind::HoleStacks) {
        Which::Solidcore => Solidcore.hole_bores(record),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::Vec3;

    #[test]
    fn routed_hole_stacks_are_solidcores() {
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 2.0), Vec3::new(10.0, 10.0, 4.0)).unwrap();
        let records = [a.record(), b.record()];
        let o = Options { touching: 0.1, axis_tolerance: 0.01, slots: true, diameters: Vec::new() };
        let routed = hole_stacks(&records, &o).unwrap();
        assert_eq!(routed, solidcore_ops::hole_stacks::hole_stacks(&records, &o).unwrap());
        assert!(routed.stacks.is_empty() && routed.lone.is_empty(), "two plain blocks have no holes: {routed:?}");
    }

    #[test]
    fn routed_hole_bores_are_solidcores() {
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let routed = hole_bores(a.record()).unwrap();
        assert_eq!(routed, solidcore_ops::hole_stacks::bores(a.record()).unwrap());
        assert!(routed.is_empty(), "a plain block has no bores: {routed:?}");
    }
}
