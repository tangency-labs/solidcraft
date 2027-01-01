//! The hole stacks of bodies ([`hole_stacks`]): the places a rivet, bolt or pin can
//! pass through two or more touching bodies, read from their exact faces
//! ([`crate::hole_stacks`]). The diameter and slot filters here only compare the numbers the
//! bores came with.

use crate::Refused;
use crate::hole_stacks as k;
use crate::hole_stacks_api::HoleStacksRefused;
use solidcraft_kernel::Body;

/// What [`hole_stacks`] names in its refusals.
const OP: &str = "hole_stacks";
/// Most holes one call answers for; past them the caller narrows with fewer bodies or
/// diameter ranges.
const MAX_HOLES: usize = 100_000;

pub use crate::hole_stacks_data::{Layer, Lone, Options, Slot, Stack, Stacks};

/// The hole stacks among bodies: every set of coaxial holes through two or more
/// touching bodies, and the holes in no stack. Each body's bores (its round holes and
/// obround slots) are read from its exact faces, with the wall extents a
/// countersink or chamfer extends; a bore outside every range in `diameters`, or a slot with
/// `slots: false`, counts as not there.
///
/// # Errors
/// The refusal, in its words: the bodies hold more than [`MAX_HOLES`] holes between them, a
/// body has too many faces to read, or there are too many nearly-coaxial holes to compare.
/// Narrow the call with fewer bodies or diameter ranges.
pub fn hole_stacks(solids: &[&Body], o: &Options) -> Result<Stacks, HoleStacksRefused> {
    hole_stacks_with(solids, &[], o)
}

/// [`hole_stacks`] with the bores the caller knows whole: `whole[i]` stands in for the pieces
/// of it the faces of `solids[i]` give ([`crate::hole_stacks::with_whole`]).
///
/// # Errors
/// As [`hole_stacks`].
pub fn hole_stacks_with(solids: &[&Body], whole: &[Vec<k::Bore>], o: &Options) -> Result<Stacks, HoleStacksRefused> {
    let refused = |e: Refused| HoleStacksRefused(e.to_string());
    let mut bodies: Vec<Vec<k::Bore>> = Vec::new();
    let mut count = 0usize;
    for (i, solid) in solids.iter().enumerate() {
        let mut bores = Vec::new();
        for b in k::with_whole(k::body_bores(solid).map_err(refused)?, whole.get(i).map_or(&[][..], Vec::as_slice)) {
            if !o.slots && b.slot.is_some() {
                continue;
            }
            if !o.diameters.is_empty() && !o.diameters.iter().any(|&(lo, hi)| b.d >= lo && b.d <= hi) {
                continue;
            }
            bores.push(b);
        }
        count += bores.len();
        if count > MAX_HOLES {
            return Err(refused(Refused { operation: OP, reason: "more than 100000 holes: pass fewer bodies or diameter ranges" }));
        }
        bodies.push(bores);
    }
    let slices: Vec<&[k::Bore]> = bodies.iter().map(Vec::as_slice).collect();
    k::stacks(&slices, &k::Options { touching: o.touching, axis_tolerance: o.axis_tolerance }).map_err(refused)
}
