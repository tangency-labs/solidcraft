//! Hole stacks for the crate's callers ([`hole_stacks`]).

use crate::hole_stacks::Bore;
use crate::hole_stacks_api::HoleStacksRefused;
use crate::hole_stacks_data::{Options, Stacks};
use solidcraft_kernel::Body;

/// The hole stacks among `bodies` (B-rep bodies; a caller lists mesh bodies as unchecked): every
/// set of coaxial holes through two or more touching bodies, and the holes in no stack, shaped
/// by `o`. Body `i` of a stack's layer is `bodies[i]`.
///
/// # Errors
/// The refusal, in its words, as [`hole_bores`]: a body that cannot be read, too many
/// bores.
pub fn hole_stacks(bodies: &[&Body], o: &Options) -> Result<Stacks, HoleStacksRefused> {
    readable(bodies, || crate::ops::hole_stacks::hole_stacks(bodies, o))
}

/// [`hole_stacks`] with the bores the caller knows whole: `whole[i]` stands in for the pieces
/// of it body `i`'s faces give, as a modelled thread leaves them.
///
/// # Errors
/// As [`hole_stacks`].
pub fn hole_stacks_with(bodies: &[&Body], whole: &[Vec<Bore>], o: &Options) -> Result<Stacks, HoleStacksRefused> {
    readable(bodies, || crate::ops::hole_stacks::hole_stacks_with(bodies, whole, o))
}

/// The bores of one `body`: every round hole (a wall a keyway interrupts too) and every
/// obround slot, each with its diameter and extent and the body's faces and rim edges that
/// make it.
///
/// # Errors
/// The refusal, in its words: a body of more than 20000 faces, or one that cannot be read.
pub fn hole_bores(body: &Body) -> Result<Vec<Bore>, HoleStacksRefused> {
    readable(&[body], || crate::hole_stacks::body_bores(body).map_err(|e| HoleStacksRefused(e.to_string())))
}

/// `read`'s answer from `bodies`, refused where one of them cannot be read
/// ([`Body::brep_query`]): its kernel gives neither what is asked nor a record, which would answer
/// as a body without holes. A mesh body has no faces to read: it is one without holes.
fn readable<T>(bodies: &[&Body], read: impl FnOnce() -> Result<T, HoleStacksRefused>) -> Result<T, HoleStacksRefused> {
    let answer = read()?;
    for b in bodies.iter().filter(|b| !b.is_mesh()) {
        b.brep_query("hole stacks", || Ok(())).map_err(|e| HoleStacksRefused(e.to_string()))?;
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    #[test]
    fn routed_hole_stacks_are_solidcores() {
        let a = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let b = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 2.0), Vec3::new(10.0, 10.0, 4.0)).unwrap();
        let o = Options { touching: 0.1, axis_tolerance: 0.01, slots: true, diameters: Vec::new() };
        let routed = hole_stacks(&[&a, &b], &o).unwrap();
        assert_eq!(routed, crate::ops::hole_stacks::hole_stacks(&[&a, &b], &o).unwrap());
        assert!(routed.stacks.is_empty() && routed.lone.is_empty(), "two plain blocks have no holes: {routed:?}");
    }

    #[test]
    fn routed_hole_bores_are_the_crates() {
        let a = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let routed = hole_bores(&a).unwrap();
        assert_eq!(routed, crate::hole_stacks::bores(a.record()).unwrap());
        assert!(routed.is_empty(), "a plain block has no bores: {routed:?}");
    }
}

#[cfg(test)]
#[path = "hole_stacks_body_tests.rs"]
mod body_tests;
