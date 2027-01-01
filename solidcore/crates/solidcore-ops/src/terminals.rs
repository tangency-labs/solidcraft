//! A body's terminals (tangency-labs/solidcraft#32651): the small flat faces where a wire, a plug
//! or a probe meets a part. A face's boundary edges, read as convex or concave
//! ([`crate::edge_convexity`]), say what it is, as in the attributed adjacency graph of feature
//! recognition (Joshi and Chang, 1988):
//!
//! - a **tip** is a plane face every boundary edge of which is convex: the end of something that
//!   stands out of the part (a pad's top, a pin's end, a plug's tip);
//! - a **floor** is a plane face every boundary edge of which is concave: the bottom of something
//!   cut into it (a socket's or a pocket's floor).
//!
//! Only faces no larger than a given area count: a block's end is bounded by convex edges too,
//! and the area keeps the part's own faces out. A face whose edges are mixed, one of whose edges
//! is tangent to its neighbour (a pocket's floor rounded into its walls, a pad's top rounded
//! into its sides: the edge alone does not say which), or one of whose edges cannot be read, is
//! neither, and only that face is left out, as is one whose area, centroid, inside point or
//! normal the kernel cannot give. A pad joined flush to its trace is one face of the record with
//! it, listed as that one face where the two together are within the area, which is the known
//! limit of the reading (features that interact, Han, Pratt and Regli, 2000). Each sloped face
//! of a square pin's chamfered end is a tip of its own.
//!
//! Ops reads the record and asks the kernel for each edge's sense, each face's area and centroid,
//! a point inside it and its outward normal there; it computes nothing.
use solidcore_record::brep::{Brep as Record, Loop, Surface};

use crate::body::Body;
use crate::edge_convexity::{edge_middle, face_sides, senses_at_middle, EdgeSense};
use crate::{Error, Result};

/// The relative accuracy a face's area and centroid are measured to.
const AREA_ACCURACY: f64 = 1e-6;

/// What a terminal face is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    /// Every boundary edge convex: the end of something that stands out.
    Tip,
    /// Every boundary edge concave: the floor of something cut in.
    Floor,
}

/// A terminal face of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    /// The face, by its index in the body's record.
    pub face: usize,
    /// Tip or floor.
    pub kind: TerminalKind,
    /// The centroid of the face's area: its centre. On an L-shaped or ring-shaped face it can lie
    /// outside the face.
    pub centroid: [f64; 3],
    /// A point inside the face, anywhere in it: often near an edge.
    pub point: [f64; 3],
    /// The face's outward unit normal at `point`.
    pub normal: [f64; 3],
    /// The face's area, mm².
    pub area: f64,
}

/// The terminal faces of `body` no larger than `max_area` (mm²), in face order. `record` is the
/// body's record and `order` maps its entities to the body's, so the faces are the record's.
///
/// # Errors
///
/// [`Error::Argument`] for a `max_area` that is not finite or is negative; those of the record's
/// reading; a cancel, or the work budget spent. A face the kernel cannot measure is left out.
pub fn terminals(
    body: &Body,
    record: &Record,
    order: &solidcore_convert::brep::Order,
    max_area: f64,
) -> Result<Vec<Terminal>> {
    if !max_area.is_finite() || max_area < 0.0 {
        return Err(Error::Argument);
    }
    let sides = face_sides(record);
    // every plane face's boundary read first, so the kernel answers all their normals at once
    let mut faces = Vec::new();
    let mut middles = Vec::new();
    for (i, face) in record.faces.iter().enumerate() {
        if !matches!(
            face.surface,
            Surface::Plane { .. } | Surface::PlaneThrough { .. }
        ) || !sides.contains_key(&i)
        {
            continue;
        }
        let start = middles.len();
        let mut unread = false;
        for edge_use in face.loops.iter().flat_map(|l| match l {
            Loop::Edges { edges } => edges.as_slice(),
            Loop::Vertex { .. } => &[],
        }) {
            let edge = record
                .edges
                .get(edge_use.edge as usize)
                .ok_or(Error::Exception)?;
            match edge_middle(record, &sides, edge)? {
                Some(m) => middles.push(m),
                None => unread = true,
            }
        }
        if unread {
            middles.truncate(start);
        } else {
            faces.push((i, start..middles.len()));
        }
    }
    let senses = senses_at_middle(body, order, &middles)?;
    let mut kinds = Vec::new();
    for (i, edges) in faces {
        let senses = senses.get(edges).ok_or(Error::Exception)?;
        // a face with an edge whose sense is unread, or tangent, is neither
        let kind = match senses.first() {
            Some(&Some(first)) if senses.iter().all(|&s| s == Some(first)) => match first {
                EdgeSense::Convex => TerminalKind::Tip,
                EdgeSense::Concave => TerminalKind::Floor,
                EdgeSense::Tangent => continue,
            },
            _ => continue,
        };
        kinds.push((i, kind));
    }
    // each question asked of all the faces in one call: a call copies the whole body, so one
    // call a face takes a time that grows with the square of the pins (#41984)
    let asked: Vec<usize> = kinds.iter().map(|&(i, _)| i).collect();
    let measured = body.face_centroids(order, &asked, AREA_ACCURACY)?;
    let mut small = Vec::new();
    for ((i, kind), measured) in kinds.into_iter().zip(measured) {
        if let Some(measured) = given(measured)?.filter(|m| m.area <= max_area) {
            small.push((i, kind, measured));
        }
    }
    if small.is_empty() {
        return Ok(Vec::new());
    }
    let asked: Vec<usize> = small.iter().map(|&(i, ..)| i).collect();
    let points = body.face_internal_points_of(order, &asked)?;
    let inside: Vec<_> = small
        .into_iter()
        .zip(points)
        .filter_map(|(face, point)| Some((face, point?)))
        .collect();
    let queries: Vec<(usize, [f64; 3])> = inside.iter().map(|&((i, ..), p)| (i, p)).collect();
    let normals = body.face_normals_at_points(order, &queries)?;
    Ok(inside
        .into_iter()
        .zip(normals)
        .filter_map(|(((face, kind, measured), point), normal)| {
            Some(Terminal {
                face,
                kind,
                centroid: measured.centroid,
                point,
                normal: normal?.value,
                area: measured.area,
            })
        })
        .collect())
}

/// What the kernel answers of one face: `None` where it refuses that face, which leaves only the
/// face out; a cancel and a spent work budget still end the call.
fn given<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(value) => Ok(Some(value)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(None),
    }
}
