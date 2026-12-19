//! Whether an edge between two faces of a body is convex at the middle of its curve: the solid
//! within the wedge of the two faces there, or the faces tangent (the kernel's
//! [`kernel::edge_convex`]). Ops reads the record (the edge's point and tangent, each face's
//! outward normal there, which way the first face's boundary runs round the edge) and the kernel
//! decides. Shared by the swept volume's convexity certificate ([`crate::swept_volume`]) and a
//! body's terminals ([`crate::terminals`]).
use std::collections::BTreeMap;

use solidcore::sweep::swept_volume as kernel;
use solidcore_record::brep::{Brep as Record, Edge, Loop, Shell};

use crate::body::Body;
use crate::{Error, Result};

/// Each face of `record`'s shells: the shell it is in, and whether that shell uses it forward.
pub(crate) fn face_sides(record: &Record) -> BTreeMap<usize, (usize, bool)> {
    let mut out = BTreeMap::new();
    for (si, shell) in record.shells.iter().enumerate() {
        if let Shell::Faces { faces, .. } = shell {
            for of in faces {
                out.entry(of.face as usize).or_insert((si, of.forward));
            }
        }
    }
    out
}

/// Whether `edge` of `body` (whose record is `record`, in `order`, its faces' sides `sides`) is
/// convex at the middle of its curve. `None` where that cannot be read: an edge that is not used
/// by exactly two faces, a curve with no point or tangent there, a face with no outward normal at
/// that point, or a first face whose boundary does not list the edge.
///
/// # Errors
///
/// [`Error::Exception`] for a face or side the record does not have; those of the curve's
/// conversion and of [`Body::face_normal_at_point`].
pub(crate) fn convex_at_middle(
    body: &Body,
    record: &Record,
    order: &solidcore_convert::brep::Order,
    sides: &BTreeMap<usize, (usize, bool)>,
    edge: &Edge,
) -> Result<Option<bool>> {
    let [a, b] = edge.uses.as_slice() else {
        return Ok(None);
    };
    let fa = record.faces.get(a.face as usize).ok_or(Error::Exception)?;
    let along = solidcore_convert::curve(edge.nurbs.as_ref().unwrap_or(&edge.curve))
        .map_err(|e| Error::Record(e.to_string()))?;
    let Some((p, t)) = kernel::edge_point(&along, edge.interval) else {
        return Ok(None);
    };
    let normal = |f: u32| -> Result<Option<[f64; 3]>> {
        Ok(body
            .face_normal_at_point(order, f as usize, p)?
            .map(|n| n.value))
    };
    let (Some(na), Some(nb)) = (normal(a.face)?, normal(b.face)?) else {
        return Ok(None);
    };
    let forward = match fa.loops.get(a.r#loop as usize) {
        Some(Loop::Edges { edges }) => {
            edges
                .get(a.position as usize)
                .ok_or(Error::Exception)?
                .forward
        }
        _ => return Ok(None),
    };
    let &(_, face_forward) = sides.get(&(a.face as usize)).ok_or(Error::Exception)?;
    Ok(Some(kernel::edge_convex(
        na,
        nb,
        t,
        forward == face_forward,
    )))
}
