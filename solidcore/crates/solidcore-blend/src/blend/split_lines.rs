//! The split lines a round keeps (not upstream, solidcraft#37950).
//!
//! Where two blended edges run on into each other, the edges beside them at that vertex can be
//! splits of a face on its own surface. The blend's caller takes those out first, so that the
//! blend meets no corner there (solidcraft#16654). A split between two flat faces can also be a
//! line the user drew (Split Face) or one a file came with, and the corner step joins two blends
//! across it as it does across any edge the faces run on over smoothly. The lines that
//! stay are [`flat_splits`], less those [`clear_of_bands`] leaves out.
//!
//! A line stays where the corner step joins the two blends with it there:
//! - it lies between two different flat faces, each beside a blended edge at the vertex: at most
//!   one line on either side of the edge. With two lines on one side the face between them meets
//!   the blended edges in a point only, and the rail has no edge to cross it on;
//! - exactly two blended edges meet at the vertex. The corner of three is one patch, which a
//!   line would run into (solidcraft#23831);
//! - the same holds at its other end, where two blended edges meet there too;
//! - some of it lies clear of the blends' bands. A line wholly under them is gone from the result
//!   whatever is done, and left in it splits a face the blend takes whole (a rib's narrow top, a
//!   disc under a full dome) in two, of which neither blend can take its half.
//!
//! A line also comes out where the round of the whole edge reaches past the far rim of a face
//! beside it and is to end on it: only a round built on its own does, and a line that stays leaves
//! the edge in pieces (`round_passes_a_rim`, `fillet_outline`).
//!
//! A blend refused with a line kept is built once more with every split out, and a caller to whom
//! the faces are one with a seam in it asks for that at once (`split_lines_out`, solidcore-ops).
//!
//! | Rust               | Upstream |
//! |--------------------|----------|
//! | [`flat_splits`]    | none     |
//! | [`clear_of_bands`] | none     |

use std::collections::BTreeSet;

use super::band_islands::{band_width, radius_of_chord};
use super::chamfer_side::wedge_at_middle;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::edge_closest_point;
use crate::query::edge_turn::distance_to_line;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The pieces a line is read in at first.
const PIECES: u32 = 8;

/// The most points of a line [`under_the_bands`] reads before it takes the line as not covered.
const MOST_POINTS: usize = 512;

/// The edges at `vertices` of `b` that the corner step joins a blend of the edges `picked`
/// across, each between two different flat faces (module docs, all but the last condition).
/// `vertices`: those where two or more of `picked` meet and every other edge is a split of a
/// face on its own surface.
///
/// # Errors
/// Those of the topology lookups.
pub fn flat_splits(b: &Brep, picked: &[EdgeId], vertices: &[VertexId]) -> Result<BTreeSet<EdgeId>> {
    let mut found: BTreeSet<EdgeId> = BTreeSet::new();
    let mut refused: BTreeSet<EdgeId> = BTreeSet::new();
    for &v in vertices {
        let at = vertex::edges(b, v, None)?;
        let blended: BTreeSet<EdgeId> = at.iter().copied().filter(|e| picked.contains(e)).collect();
        let mut beside: BTreeSet<FaceId> = BTreeSet::new();
        for &e in &blended {
            beside.extend(edge::faces(b, e, None)?);
        }
        for e in at.into_iter().filter(|e| !blended.contains(e)) {
            if blended.len() == 2 && between_flat_faces(b, e, &beside)? {
                found.insert(e);
            } else {
                refused.insert(e);
            }
        }
    }
    found.retain(|e| !refused.contains(e));
    Ok(found)
}

/// Those of `lines` not proved to lie under the bands of the rounds of the edges `picked` (sizes
/// `sizes`, one an edge: a radius, or a chord's width). Whether a size is a radius or a chord is
/// not asked: the band is the wider of the two. That is the radius's where the faces' normals are
/// 60 degrees apart or more, and under that at most `size / sqrt(3)` wide, so a line is only
/// taken as covered too soon where it is as short as that. A curvature round's rails lie where
/// its ball's do.
///
/// # Errors
/// Those of the topology lookups, the wedges and the closest points.
pub fn clear_of_bands(
    k: &Kernel,
    b: &mut Brep,
    lines: &[EdgeId],
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<Vec<EdgeId>> {
    let mut clear = Vec::new();
    if lines.is_empty() {
        return Ok(clear);
    }
    let mut bands = Vec::new();
    for (&e, &size) in picked.iter().zip(sizes) {
        let wedge = wedge_at_middle(k, b, e)?;
        let of_chord = band_width(radius_of_chord(size, wedge), wedge);
        bands.push((e, band_width(size, wedge).max(of_chord)));
    }
    for &e in lines {
        if !under_the_bands(k, b, e, &bands)? {
            clear.push(e);
        }
    }
    Ok(clear)
}

/// Whether `e` lies between two different flat faces, both among `beside`.
fn between_flat_faces(b: &Brep, e: EdgeId, beside: &BTreeSet<FaceId>) -> Result<bool> {
    let faces = edge::faces(b, e, None)?;
    let &[f, g] = faces.as_slice() else {
        return Ok(false);
    };
    for face in [f, g] {
        let flat = matches!(
            b.face(face)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        );
        if !flat || !beside.contains(&face) {
            return Ok(false);
        }
    }
    Ok(f != g)
}

/// Whether every point of `line` is proved to lie within a band of `bands` (each an edge and the
/// width of its blend's band beside it), to `b`'s tolerance.
///
/// The line is read in pieces, and a piece is covered where one of these holds:
/// - the line and a blended edge are straight and both ends lie in that edge's band: the distance
///   to a line or a segment is convex, so along a straight piece it is greatest at an end;
/// - the mean of how far its ends lie outside the bands and half its length are within the
///   tolerance: how far a point lies outside changes by no more than the point moves. The length
///   is the certified one ([`Curve::proved_length_at_most`]).
///
/// Any other piece is halved, until a point lies outside. A line not settled within
/// [`MOST_POINTS`] points is not proved to be covered.
fn under_the_bands(k: &Kernel, b: &Brep, line: EdgeId, bands: &[(EdgeId, f64)]) -> Result<bool> {
    let Some(curve) = edge::curve(b, line)? else {
        return Ok(true);
    };
    let span = edge::interval(b, line)?;
    let tolerance = b.tolerance();
    let (start, end) = edge::start_end_vertices(b, line)?;
    let ends = [start, end];
    let straight = is_straight(b, line)?;
    let mut convex = Vec::new();
    for &(e, _) in bands {
        convex.push(straight && is_straight(b, e)?);
    }
    // the share of the line, and how far its point lies outside each band
    let read = |share: f64| -> Result<(f64, Vec<f64>)> {
        let p = curve.evaluate_point(k, span.evaluate(share))?;
        let mut outside = Vec::new();
        for &(e, width) in bands {
            outside.push(distance_to_band_edge(k, b, e, ends, p)? - width);
        }
        Ok((share, outside))
    };
    let least = |outside: &[f64]| outside.iter().copied().fold(f64::INFINITY, f64::min);
    let mut last = read(0.0)?;
    if least(&last.1) > tolerance {
        return Ok(false);
    }
    let mut open = Vec::new();
    for i in 1..=PIECES {
        let next = read(f64::from(i) / f64::from(PIECES))?;
        if least(&next.1) > tolerance {
            return Ok(false);
        }
        open.push((last, next.clone()));
        last = next;
    }
    let mut points = open.len();
    while let Some((from, to)) = open.pop() {
        let in_one_band = from
            .1
            .iter()
            .zip(&to.1)
            .zip(&convex)
            .any(|((a, z), convex)| *convex && a.max(*z) <= tolerance);
        if in_one_band {
            continue;
        }
        let room = 2.0 * tolerance - least(&from.1) - least(&to.1);
        let piece = Extent1d::from_min_max(span.evaluate(from.0), span.evaluate(to.0));
        if curve.proved_length_at_most(k, &piece, room, MOST_POINTS)? == Some(true) {
            continue;
        }
        points += 1;
        if points > MOST_POINTS {
            return Ok(false);
        }
        let middle = read((from.0 + to.0) / 2.0)?;
        if least(&middle.1) > tolerance {
            return Ok(false);
        }
        open.push((from, middle.clone()));
        open.push((middle, to));
    }
    Ok(true)
}

/// Whether the curve of the edge `e` is a line.
fn is_straight(b: &Brep, e: EdgeId) -> Result<bool> {
    Ok(matches!(
        edge::curve(b, e)?.map(Curve::kind),
        Some(CurveKind::Line(_))
    ))
}

/// How far `p` lies from the blended edge `e`; from the whole line of a straight one that ends
/// at a vertex of `ends` (the split line's own), as its band runs on past the edge's other end
/// where the face beside it does.
fn distance_to_band_edge(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    ends: [Option<VertexId>; 2],
    p: Point3,
) -> Result<f64> {
    if let (Some(a), Some(z)) = edge::start_end_vertices(b, e)? {
        let shares = ends.contains(&Some(a)) || ends.contains(&Some(z));
        if shares && a != z && is_straight(b, e)? {
            let origin = vertex::point(b, a)?;
            let along: Vec3 = vertex::point(b, z)? - origin;
            return Ok(distance_to_line(origin, along, p));
        }
    }
    Ok(edge_closest_point(k, b, e, p)?.closest.distance)
}
