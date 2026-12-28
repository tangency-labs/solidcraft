//! How the two faces of an edge of a body meet at the middle of its curve: convex (the solid
//! within the wedge of the two faces there), concave or tangent (the kernel's
//! [`kernel::edge_sense`] and [`kernel::edge_convex`]). Ops reads the record (the edge's point
//! and tangent, each face's outward normal there, which way the first face's boundary runs round
//! the edge) and the kernel decides. Shared by the swept volume's convexity certificate
//! ([`crate::swept_volume`]) and a body's terminals ([`crate::terminals`]).
use std::collections::BTreeMap;

use solidcore::sweep::swept_volume as kernel;
pub(crate) use solidcore::sweep::swept_volume::EdgeSense;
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

/// What the record says of an edge at the middle of its curve: its two faces, the point and the
/// curve's derivative there, and whether the first face's boundary, seen from outside, runs round
/// it the way the derivative points.
pub(crate) struct EdgeMiddle {
    faces: [usize; 2],
    point: [f64; 3],
    tangent: [f64; 3],
    along: bool,
}

/// What the record says of `edge` (of a record whose faces' sides are `sides`) at the middle of
/// its curve. `None` where that cannot be read: an edge that is not used by exactly two faces, a
/// curve with no point or derivative there, or a first face whose boundary does not list the
/// edge.
///
/// # Errors
///
/// [`Error::Exception`] for a face or side the record does not have; those of the curve's
/// conversion.
pub(crate) fn edge_middle(
    record: &Record,
    sides: &BTreeMap<usize, (usize, bool)>,
    edge: &Edge,
) -> Result<Option<EdgeMiddle>> {
    let [a, b] = edge.uses.as_slice() else {
        return Ok(None);
    };
    let fa = record.faces.get(a.face as usize).ok_or(Error::Exception)?;
    let along = solidcore_convert::curve(edge.nurbs.as_deref().unwrap_or(&edge.curve))
        .map_err(|e| Error::Record(e.to_string()))?;
    let Some((point, tangent)) = kernel::edge_point(&along, edge.interval) else {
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
    Ok(Some(EdgeMiddle {
        faces: [a.face as usize, b.face as usize],
        point,
        tangent,
        along: forward == face_forward,
    }))
}

/// Whether `edge` of `body` (whose record is `record`, in `order`, its faces' sides `sides`) is
/// convex at the middle of its curve, the faces tangent there counting as convex. `None` where
/// that cannot be read: as [`edge_middle`], or a face with no outward normal at that point.
///
/// # Errors
///
/// Those of [`edge_middle`] and of [`Body::face_normal_at_point`].
pub(crate) fn convex_at_middle(
    body: &Body,
    record: &Record,
    order: &solidcore_convert::brep::Order,
    sides: &BTreeMap<usize, (usize, bool)>,
    edge: &Edge,
) -> Result<Option<bool>> {
    let Some(m) = edge_middle(record, sides, edge)? else {
        return Ok(None);
    };
    let normal = |f: usize| -> Result<Option<[f64; 3]>> {
        Ok(body
            .face_normal_at_point(order, f, m.point)?
            .map(|n| n.value))
    };
    let (Some(na), Some(nb)) = (normal(m.faces[0])?, normal(m.faces[1])?) else {
        return Ok(None);
    };
    Ok(Some(kernel::edge_convex(na, nb, m.tangent, m.along)))
}

/// How the faces of each edge of `middles` (read on `body`'s record, in `order`) meet there, in
/// their order, every normal asked of the kernel under one lock and one snapshot of the body
/// ([`Body::face_normals_at_points`]). `None` for an edge with a face whose normal the kernel
/// cannot give there, or with no direction there.
///
/// # Errors
///
/// Those of [`Body::face_normals_at_points`]: a face the order does not number, a cancel, the
/// work budget spent.
pub(crate) fn senses_at_middle(
    body: &Body,
    order: &solidcore_convert::brep::Order,
    middles: &[EdgeMiddle],
) -> Result<Vec<Option<EdgeSense>>> {
    let queries: Vec<(usize, [f64; 3])> = middles
        .iter()
        .flat_map(|m| m.faces.map(|f| (f, m.point)))
        .collect();
    let normals = body.face_normals_at_points(order, &queries)?;
    if normals.len() != queries.len() {
        return Err(Error::Exception);
    }
    let (pairs, _) = normals.as_chunks::<2>();
    Ok(middles
        .iter()
        .zip(pairs)
        .map(|(m, n)| match n {
            [Some(na), Some(nb)] => {
                kernel::edge_sense(na.value, nb.value, m.tangent, m.along, [na.bound, nb.bound])
            }
            _ => None,
        })
        .collect())
}
