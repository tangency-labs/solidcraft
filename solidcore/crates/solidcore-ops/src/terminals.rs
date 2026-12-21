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
//! neither, and only that face is left out. Faces that share an edge with a coplanar neighbour (a pad
//! joined flush to its trace) are one face of the record, larger than a pad, which is the known
//! limit of the reading (features that interact, Han, Pratt and Regli, 2000).
//!
//! Ops reads the record and asks the kernel for each edge's sense, each face's area, a point
//! inside it and its outward normal there; it computes nothing.
use solidcore_record::brep::{Brep as Record, Loop, Surface};

use crate::body::Body;
use crate::edge_convexity::{edge_middle, face_sides, senses_at_middle, EdgeSense};
use crate::{Error, Result};

/// The relative accuracy a face's area is measured to.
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
    /// A point inside the face.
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
/// reading and of the kernel's area, interior point and normal.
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
    let mut out = Vec::new();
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
        let area = body.face_area(order, i, AREA_ACCURACY)?;
        if area > max_area {
            continue;
        }
        let point = body.face_internal_point(order, i)?;
        let Some(normal) = body.face_normal_at_point(order, i, point)? else {
            continue;
        };
        out.push(Terminal {
            face: i,
            kind,
            point,
            normal: normal.value,
            area,
        });
    }
    Ok(out)
}
