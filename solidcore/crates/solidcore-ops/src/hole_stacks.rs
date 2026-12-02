//! The hole stacks of bodies' records ([`hole_stacks`]): the places a rivet, bolt or pin can
//! pass through two or more touching bodies. The kernel does the work on the records' exact
//! faces ([`solidcore::eval::hole_stacks`]); the records reach it through
//! `solidcore-convert` once, the diameter and slot filters here only compare the numbers the
//! kernel returned, and nothing here computes.

use solidcore::eval::hole_stacks as k;
use solidcore_convert::record_vec3;
use solidcore_record::brep::Brep;

use super::query::kernel_record;
use crate::error::Error;

/// Most holes one call answers for; past them the caller narrows with fewer bodies or
/// diameter ranges.
const MAX_HOLES: usize = 100_000;

pub use solidcore_record::hole_stacks::{Bore, Layer, Lone, Options, Slot, Stack, Stacks};

/// The hole stacks among bodies' records: every set of coaxial holes through two or more
/// touching bodies, and the holes in no stack. Each record's bores — its round holes and
/// obround slots — come from the kernel, read from the exact faces of the record, with the
/// wall extents a countersink or chamfer extends; a bore outside every range in `diameters`,
/// or a slot with `slots: false`, counts as not there.
///
/// # Errors
/// [`Error::Argument`] when the records hold more than [`MAX_HOLES`] holes between them, and
/// the kernel's refusal when it meets too many nearly-coaxial holes to compare: narrow the
/// call with fewer bodies or diameter ranges.
pub fn hole_stacks(records: &[&Brep], o: &Options) -> crate::Result<Stacks> {
    let mut bodies: Vec<Vec<k::Bore>> = Vec::new();
    let mut count = 0usize;
    for r in records {
        let mut bores = Vec::new();
        for b in kernel_bores(r)? {
            if !o.slots && b.slot.is_some() {
                continue;
            }
            if !o.diameters.is_empty()
                && !o.diameters.iter().any(|&(lo, hi)| b.d >= lo && b.d <= hi)
            {
                continue;
            }
            bores.push(b);
        }
        count += bores.len();
        if count > MAX_HOLES {
            return Err(Error::Refused {
                operation: "hole_stacks",
                reason: "more than 100000 holes: pass fewer bodies or diameter ranges",
            });
        }
        bodies.push(bores);
    }
    let slices: Vec<&[k::Bore]> = bodies.iter().map(Vec::as_slice).collect();
    let out = k::stacks(
        &slices,
        &k::Options {
            touching: o.touching,
            axis_tolerance: o.axis_tolerance,
        },
    )
    .map_err(crate::error::status)?;
    let lone = out
        .lone
        .iter()
        .map(|h| Lone {
            body: h.body,
            at: record_vec3(h.at),
            axis: record_vec3(h.axis),
            d: h.d,
            depth: h.depth,
            slot: h.slot.map(slot),
        })
        .collect();
    Ok(Stacks {
        stacks: out.stacks.iter().map(|s| one_stack(s, &bodies)).collect(),
        lone,
    })
}

/// The kernel's bores of one record.
fn kernel_bores(r: &Brep) -> crate::Result<Vec<k::Bore>> {
    // A shell's `forward` is about each face's NURBS form, and a mirrored body's form runs
    // against its label: turn it to the label's, as `machinability::analyse` does. A face
    // whose form does not evaluate has no known side and gives no bore.
    let mut record = kernel_record(r);
    for (face, source) in record.faces.iter_mut().zip(&r.faces) {
        face.forward = match (face.forward, crate::label::form_turns(source)) {
            (Some(forward), Some(turns)) => Some(forward != turns),
            _ => None,
        };
    }
    k::bores(&record).map_err(crate::error::status)
}

/// The bores of one record: every round hole (a wall a keyway or notch interrupts too) and
/// every obround slot, each with its diameter, extent, the faces that make it and its rim
/// edges, as indices into the record's faces and edges. Nothing here filters: the diameter and
/// slot choices of [`hole_stacks`] belong to its callers.
///
/// # Errors
/// The kernel's refusal for a record of more than 20000 faces.
pub fn bores(record: &Brep) -> crate::Result<Vec<Bore>> {
    Ok(kernel_bores(record)?
        .into_iter()
        .map(|b| Bore {
            point: record_vec3(b.point),
            axis: record_vec3(b.axis),
            d: b.d,
            t: b.t,
            slot: b.slot.map(slot),
            faces: b.faces,
            rims: b.rims,
        })
        .collect())
}

/// One kernel stack as this module's, with its layers' slot shapes mapped.
fn one_stack(s: &k::Stack, bodies: &[Vec<k::Bore>]) -> Stack {
    Stack {
        axis: record_vec3(s.axis),
        start: record_vec3(s.start),
        grip: s.grip,
        end: record_vec3(s.end),
        layers: s
            .layers
            .iter()
            .map(|l| Layer {
                body: l.body,
                d: l.d,
                t: l.t,
                slot: bodies
                    .get(l.body)
                    .and_then(|bs| bs.get(l.bore))
                    .and_then(|b| b.slot)
                    .map(slot),
            })
            .collect(),
    }
}

/// A kernel slot's shape as this module's.
fn slot(s: k::Slot) -> Slot {
    Slot {
        length: s.length,
        along: record_vec3(s.along),
    }
}
