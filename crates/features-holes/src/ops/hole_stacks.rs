//! The hole stacks of bodies' records ([`hole_stacks`]): the places a rivet, bolt or pin can
//! pass through two or more touching bodies. The bores are read from the records' exact faces
//! ([`crate::hole_stacks`]), each edge's ends and middle evaluated by the kernel on its own curve
//! (`Curves::curve_points`) and each face's side read with its NURBS form's turn
//! (`Queries::face_form_turns`); the diameter and slot filters here only compare the numbers
//! that come back.

use crate::hole_stacks as k;
use solidcraft_kernel_api::record::brep::{Brep, Loop as RecordLoop, Shell, Surface};
use solidcraft_kernel_api::{Curves, Queries, Vec3 as RecordVec3};

pub use crate::hole_stacks::Refused;

/// Most holes one call answers for; past them the caller narrows with fewer bodies or
/// diameter ranges.
const MAX_HOLES: usize = 100_000;

pub use solidcraft_kernel_api::record::hole_stacks::{Layer, Lone, Options, Slot, Stack, Stacks};

fn record_vec3(v: crate::vec::Vec3) -> RecordVec3 {
    RecordVec3::new(v.x, v.y, v.z)
}

/// The record as the bores read it: each edge's ends and middle on its own curve, each face's
/// cylinder or cone, parameter box, loops, and the side its shell uses, turned to its label's
/// where the face's NURBS form runs against it (a mirrored body's), as `machinability`
/// reads it. A face whose form does not evaluate has no known side.
pub fn read<K: Curves + Queries>(kernel: &K, r: &Brep) -> k::Record {
    let mut forward = vec![None; r.faces.len()];
    for shell in &r.shells {
        if let Shell::Faces { faces, .. } = shell {
            for of in faces {
                if let Some(slot) = forward.get_mut(of.face as usize) {
                    *slot = Some(of.forward);
                }
            }
        }
    }
    let edges =
        r.edges.iter().map(|e| kernel.curve_points(e.parameters(), &k::edge_parameters(e.interval)).and_then(|p| k::edge_points(&p))).collect();
    let faces = r
        .faces
        .iter()
        .zip(forward)
        .map(|(f, forward)| k::Face {
            surface: matches!(f.surface, Surface::Cylinder { .. } | Surface::Cone { .. }).then(|| f.surface.clone()),
            domain: f.domain,
            forward: match (forward, kernel.face_form_turns(f)) {
                (Some(forward), Some(turns)) => Some(forward != turns),
                _ => None,
            },
            loops: f
                .loops
                .iter()
                .map(|l| match l {
                    RecordLoop::Edges { edges } => {
                        k::Loop::Edges(edges.iter().map(|u| k::Use { edge: u.edge as usize, pcurve: u.pcurve.clone() }).collect())
                    }
                    RecordLoop::Vertex { .. } => k::Loop::Vertex,
                })
                .collect(),
        })
        .collect();
    k::Record { edges, faces }
}

/// The hole stacks among bodies' records: every set of coaxial holes through two or more
/// touching bodies, and the holes in no stack. Each record's bores — its round holes and
/// obround slots — are read from the exact faces of the record, with the wall extents a
/// countersink or chamfer extends; a bore outside every range in `diameters`, or a slot with
/// `slots: false`, counts as not there.
///
/// # Errors
/// [`Refused`] when the records hold more than [`MAX_HOLES`] holes between them, or a body more
/// faces than one scan reads, and when the pass meets too many nearly-coaxial holes to compare:
/// narrow the call with fewer bodies or diameter ranges.
pub fn hole_stacks<K: Curves + Queries>(kernel: &K, records: &[&Brep], o: &Options) -> Result<Stacks, Refused> {
    let mut bodies: Vec<Vec<k::Bore>> = Vec::new();
    let mut count = 0usize;
    for r in records {
        let mut bores = Vec::new();
        for b in k::bores(&read(kernel, r))? {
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
            return Err(Refused { operation: "hole_stacks", reason: "more than 100000 holes: pass fewer bodies or diameter ranges" });
        }
        bodies.push(bores);
    }
    let slices: Vec<&[k::Bore]> = bodies.iter().map(Vec::as_slice).collect();
    let out = k::stacks(&slices, &k::Options { touching: o.touching, axis_tolerance: o.axis_tolerance })?;
    let lone = out
        .lone
        .iter()
        .map(|h| Lone { body: h.body, at: record_vec3(h.at), axis: record_vec3(h.axis), d: h.d, depth: h.depth, slot: h.slot.map(slot) })
        .collect();
    Ok(Stacks { stacks: out.stacks.iter().map(|s| one_stack(s, &bodies)).collect(), lone })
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
            .map(|l| Layer { body: l.body, d: l.d, t: l.t, slot: bodies.get(l.body).and_then(|bs| bs.get(l.bore)).and_then(|b| b.slot).map(slot) })
            .collect(),
    }
}

/// A kernel slot's shape as this module's.
fn slot(s: k::Slot) -> Slot {
    Slot { length: s.length, along: record_vec3(s.along) }
}
