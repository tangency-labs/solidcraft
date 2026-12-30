//! Rounded corners of a flat surface: the corner of an open body's outline, where two of its
//! straight edges meet on one flat face, rounded in the plane of that face.
//!
//! An edge of the outline is on one face only, so there are no two faces for a rolling ball to
//! touch. Two such edges picked together still say what to round: the corner between them. The
//! arcs are the kernel's ([`solidcore_ops::sheet_corner::plan`]); here the corners are found in
//! the body, the face is trimmed with the arcs, and the area taken away is confirmed to be the
//! corners' tips.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::vec_geom::Vec3Geom;
use solidcore_ops::sheet_corner::{Corner, Refusal, plan};
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Edge, Surface};

use crate::body::Body;
use crate::{KernelError, Result};

/// The sine of the angle under which two outline edges run on into each other at a vertex.
const SMOOTH: f64 = 1e-6;

/// How far the area taken away may be from the tips' own, as a share of the outline's size squared.
const AREA: f64 = 1e-9;

/// `body` with the corners between the outline edges at `picks` rounded, each pick at its radius
/// of `radii`. `None` where the picks ask for no such round: one of them is an edge of two faces,
/// or lies on no corner between picked edges (itself, or through picked edges it runs smoothly
/// into, which a tangent chain adds).
///
/// # Errors
/// [`KernelError::TooLarge`] where an edge is too short for the rounds on it;
/// [`KernelError::Invalid`] for a corner of an edge that is not a straight line, on a face that is
/// not flat, between edges of different radii, that another edge of the body runs into, or that
/// points into the face; [`KernelError::Failed`] where the trimmed face is not the one asked for.
pub(crate) fn round(body: &Body, picks: &[Vec3], radii: &[f64]) -> Result<Option<Body>> {
    let rec = body.record();
    if picks.is_empty() || !rec.edges.iter().any(|e| e.uses.len() == 1) {
        return Ok(None);
    }
    let (edges, _) = crate::blend_smlib::picked_edges(body, picks)?;
    let mut radius_of: BTreeMap<usize, f64> = BTreeMap::new();
    for (&edge, &radius) in edges.iter().zip(radii) {
        if rec.edges.get(edge).is_none_or(|e| e.uses.len() != 1) {
            return Ok(None);
        }
        radius_of.entry(edge).or_insert(radius);
    }
    let mut at_vertex: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (i, edge) in rec.edges.iter().enumerate() {
        for v in edge.vertices {
            at_vertex.entry(v).or_default().push(i);
        }
    }
    let mut corners = Vec::new();
    let mut faces = Vec::new();
    // the picked edges on a corner, and the pairs of picked edges that run on into each other
    let mut on_corner: BTreeSet<usize> = BTreeSet::new();
    let mut smooth: Vec<[usize; 2]> = Vec::new();
    for (&vertex, meeting) in &at_vertex {
        let picked: Vec<(usize, f64)> = meeting.iter().filter_map(|e| Some((*e, *radius_of.get(e)?))).collect();
        let &[(a, radius), (b, other)] = picked.as_slice() else { continue };
        let (Some(ea), Some(eb), Some(point)) = (rec.edges.get(a), rec.edges.get(b), rec.vertices.get(vertex as usize)) else { continue };
        if a == b {
            // a closed edge meets itself
            continue;
        }
        if runs_on(ea, eb, vertex)? {
            smooth.push([a, b]);
            continue;
        }
        let refused = |why: &str| {
            let [x, y, z] = point.point;
            KernelError::Invalid(format!("the surface's corner at ({x:.3}, {y:.3}, {z:.3}) can't be rounded: {why}"))
        };
        let (Some(face), Some(face_b)) = (ea.uses.first().map(|u| u.face), eb.uses.first().map(|u| u.face)) else { continue };
        if meeting.len() != 2 || face != face_b {
            return Err(refused("another edge of the surface meets it"));
        }
        if !rec.faces.get(face as usize).is_some_and(|f| matches!(f.surface, Surface::Plane { .. })) {
            return Err(refused("its face is not flat"));
        }
        if radius.to_bits() != other.to_bits() {
            return Err(refused("its two edges have different radii"));
        }
        let (Some(far_a), Some(far_b)) = (far_end(body, ea, vertex), far_end(body, eb, vertex)) else {
            return Err(refused("only a corner of two straight edges can be"));
        };
        on_corner.extend([a, b]);
        faces.push(face as usize);
        corners.push(Corner { at: point.point, edges: [a, b], far: [far_a, far_b], radius });
    }
    while let Some(i) = smooth.iter().position(|[a, b]| on_corner.contains(a) != on_corner.contains(b)) {
        on_corner.extend(smooth.swap_remove(i));
    }
    if corners.is_empty() || radius_of.keys().any(|e| !on_corner.contains(e)) {
        return Ok(None);
    }
    trimmed(body, &corners, &faces).map(Some)
}

/// Whether `a` and `b`, which meet at `vertex`, run on into each other there.
fn runs_on(a: &Edge, b: &Edge, vertex: u32) -> Result<bool> {
    let away = |edge: &Edge| {
        let start = edge.vertices.first() == Some(&vertex);
        let along = solidcore_ops::datum::point_along_curve(edge.parameters(), edge.interval, if start { 0.0 } else { 1.0 })
            .map_err(|e| crate::body::ops_failure("the direction of an outline edge", e))?;
        let t = Vec3::from(along.tangent);
        Ok::<_, KernelError>(if start { t } else { -t })
    };
    Ok((away(a)? + away(b)?).length() <= SMOOTH)
}

/// The other end of the straight `edge`, `None` for any other edge.
fn far_end(body: &Body, edge: &Edge, vertex: u32) -> Option<[f64; 3]> {
    let [a, b] = edge.vertices;
    match edge.curve {
        Curve::Line { .. } if a != b => body.record().vertices.get(if a == vertex { b } else { a } as usize).map(|v| v.point),
        _ => None,
    }
}

/// `body` with each of `corners` rounded, on its face of `faces`.
fn trimmed(body: &Body, corners: &[Corner], faces: &[usize]) -> Result<Body> {
    let refused_at =
        |[x, y, z]: [f64; 3], why: &str| KernelError::Invalid(format!("the surface's corner at ({x:.3}, {y:.3}, {z:.3}) can't be rounded: {why}"));
    let rounds = plan(corners).map_err(|e| match e {
        Refusal::NoCorner { at } => refused_at(at, "its two edges make no corner there"),
        Refusal::TooLarge { edge, fits } => {
            let least = corners.iter().filter(|c| c.edges.contains(&edge)).map(|c| c.radius).fold(f64::INFINITY, f64::min);
            KernelError::TooLarge(format!(
                "the rounds at the corners of the surface are larger than an edge between them allows; {}",
                crate::blend::largest_fit_note("radius", least * fits)
            ))
        }
    })?;
    // a corner that points into its face has the face round it, not in its tip
    let tips: Vec<(usize, [f64; 3])> = faces.iter().copied().zip(rounds.iter().map(|r| r.tip)).collect();
    let touch = body.record().tolerance.max(1e-7);
    for (corner, tip) in corners.iter().zip(body.closest_on_faces(&tips)?) {
        if tip.is_none_or(|t| t.distance > touch) {
            return Err(refused_at(corner.at, "it points into the surface, so a round there would have to add to it"));
        }
    }
    let mut keep: Vec<Vec3> = rounds.iter().map(|r| Vec3::from(r.kept)).collect();
    // a point of every other face, for the parts of the body no corner is on
    let rec = body.record();
    let mut seen: BTreeSet<usize> = faces.iter().copied().collect();
    for (i, edge) in rec.edges.iter().enumerate() {
        if edge.uses.iter().any(|u| !seen.contains(&(u.face as usize))) {
            seen.extend(edge.uses.iter().map(|u| u.face as usize));
            keep.extend(crate::blend::edge_point(body, i));
        }
    }
    let chains: Vec<_> = faces.iter().copied().zip(rounds.iter().map(|r| vec![r.arc.clone()])).collect();
    let out = crate::surface_trim::trim_faces_by_curves("fillet", body, &chains, &keep, |e| crate::smlib_error("rounding a surface's corner", e))?;
    let area = |b: &Body| crate::measure_mass(b).map(|m| m.area);
    let (before, after) = (area(body)?, area(&out)?);
    let tips: f64 = rounds.iter().map(|r| r.area).sum();
    let size = body.size();
    if (before - after - tips).abs() > AREA * size * size {
        return Err(KernelError::Failed("the round at a corner of the surface meets another edge of its face".into()));
    }
    Ok(out)
}
