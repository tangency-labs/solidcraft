//! Joint origins on an edge of a planar face (`Snap::Edge`): the edge's middle, or a corner where
//! it meets another edge of the face. The edge, the face and the corner's other edge are found
//! again by name on every solve, so the origin follows the face as it grows, shrinks or moves:
//! hardware set 40 mm in from a panel's corner stays 40 mm in from that corner at any size.
//!
//! The frame never depends on which way an edge's curve runs: z is the face's outward normal;
//! at the middle y points to the side of the edge the face's centroid is on (the side joints have
//! always been saved with), square to the edge, and x = y × z runs along it; at a
//! corner x and y run along the two edges, away from the corner into the face, in the order that
//! makes the frame right-handed.

use crate::kernel;
use cad_values::Vec3;
use solidcraft_geom::prelude::*;

use super::{EdgeAxis, Snap, component_bodies, frame};
use crate::{DocError, Document, IDENTITY, Mat, ModelBody, ModelState, Result, apply_point, mat_inverse, mat_mul};

/// A body's placement in its component and its inverse: a body moved in from another component
/// (an imported part's) keeps its geometry where it was made, and its offset places it. Edges and
/// faces are looked up in the body's own coordinates and the frame is placed back by the offset.
fn placement(doc: &Document, b: &ModelBody) -> (Mat, Mat) {
    let m = doc.model_body_offset(b).copied().unwrap_or(IDENTITY);
    (m, mat_inverse(&m).unwrap_or(IDENTITY))
}

/// Points that close are one corner (as a share of the body's size, at least 1 µm).
fn tol(b: &ModelBody) -> f64 {
    (b.body.exact_bounds().map(|bounds| bounds.diagonal()).unwrap_or(0.0) * 2e-3).max(1e-3)
}

/// Unavailable measurements may use the saved-origin fallback; interrupted work may not.
fn available<T>(answer: kernel::Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(value) => Ok(Some(value)),
        Err(e @ kernel::KernelError::Stopped(_)) => Err(e.into()),
        Err(_) => Ok(None),
    }
}

/// Ask the owning kernel before using the existing display-edge allowance.
fn points(b: &ModelBody, i: usize) -> Option<Vec<Vec3>> {
    kernel::query::Query::of(&b.body)
        .edge_points(i, tol(b))
        .map(|ps| ps.into_iter().map(|(_, p)| p).collect())
        .filter(|ps: &Vec<Vec3>| ps.len() >= 2)
        .or_else(|| crate::name_lookup::BodyEdges::new(b).mesh.edges.get(i).cloned())
}

fn half_length(b: &ModelBody, i: usize) -> Result<Option<(Vec3, Vec3)>> {
    if let Some(value) = available(kernel::edge_half_length(&b.body, i))?.flatten() {
        return Ok(Some(value));
    }
    Ok(points(b, i).and_then(|ps| cad_geom::polyline::polyline_middle_frame(&ps)))
}

/// The centroid of planar face `f`: from its exact surface and trim, else as measured for display.
fn centroid(b: &ModelBody, f: usize) -> Result<Option<Vec3>> {
    if let Some((_, centroid)) = available(b.body.face_centroid(f))?.flatten() {
        return Ok(Some(centroid));
    }
    Ok(b.joint_faces()?.iter().find(|info| info.index == f).map(|info| info.centroid))
}

fn ends(b: &ModelBody) -> Result<Vec<[Vec3; 2]>> {
    if let Some(ends) = available(b.body.edge_ends(0.0))? {
        return Ok(ends);
    }
    (0..b.body.edge_count())
        .map(|i| {
            let ps = points(b, i).ok_or_else(|| DocError::Invalid("joint origin: edge has no points".into()))?;
            Ok([
                *ps.first().ok_or_else(|| DocError::Invalid("empty edge".into()))?,
                *ps.last().ok_or_else(|| DocError::Invalid("empty edge".into()))?,
            ])
        })
        .collect()
}

/// The edge of `b` nearest `p`, and how far it is.
pub(super) fn nearest_edge(b: &ModelBody, p: Vec3) -> Option<(usize, f64)> {
    (0..b.body.edge_count())
        .filter_map(|i| kernel::edge_closest_point(&b.body, i, p).ok().flatten().map(|q| (i, p.dist(q))))
        .filter(|(_, d)| d.is_finite())
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Edge `i` of `b`: by its name (`None` when the body has no such edge), else the edge at `pick`.
fn edge_index(b: &ModelBody, name: Option<&str>, pick: Vec3) -> Option<usize> {
    match name {
        Some(n) => crate::name_lookup::locate_edge(b, n, pick).ok().map(|h| h.edge),
        None => nearest_edge(b, pick).filter(|(_, d)| *d <= tol(b)).map(|(i, _)| i),
    }
}

/// The planar face beside edge `i` the origin sits on: the named one, else the larger planar face
/// the edge bounds. Its index and outward normal.
fn face_of(b: &ModelBody, i: usize, name: Option<&str>, pick: Vec3) -> Result<(usize, Vec3)> {
    let beside: Vec<usize> = if b.body.is_mesh() {
        Vec::new()
    } else {
        b.body.topology().edge_uses(i).map(|uses| uses.map(|u| u.face as usize).collect()).unwrap_or_default()
    };
    let planar: Vec<_> = beside.iter().copied().filter(|&f| b.body.planar_face(f).is_some()).collect();
    let candidates = match name {
        Some(n) => {
            let (f, _) = crate::naming::face_on_body(b, n, pick)
                .ok_or_else(|| DocError::Invalid(format!("joint origin: the face `{n}` no longer exists (edit the joint to pick again)")))?;
            if !beside.contains(&f) {
                return Err(DocError::Invalid(format!("joint origin: the face `{n}` no longer meets its edge (edit the joint to pick again)")));
            }
            planar.into_iter().filter(|&p| p == f).collect::<Vec<_>>()
        }
        None => planar,
    };
    let need_area = name.is_none() && candidates.len() > 1;
    let mut infos = Vec::new();
    for f in candidates {
        let measured = available(b.planar_joint_face(f, need_area))?;
        let (normal, area) = match measured {
            Some((Some(n), a)) if !need_area || a.is_some() => (Some(n), a),
            _ => {
                let faces = b.joint_faces()?;
                let info = faces.iter().find(|info| info.index == f);
                (info.and_then(|info| info.plane_normal), info.map(|info| info.area))
            }
        };
        if let Some(n) = normal
            && (!need_area || area.is_some())
        {
            infos.push((f, n, area.unwrap_or(0.0)));
        }
    }
    infos
        .into_iter()
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(f, n, _)| (f, n))
        .ok_or_else(|| DocError::Invalid("joint origin: no planar face beside that edge".into()))
}

/// An edge's end at `p` (within `tol`) and the direction it leaves the end in.
fn exact_leaving(b: &ModelBody, i: usize, p: Vec3, tol: f64) -> Option<Vec3> {
    let curve = b.body.edge_curve(i)?;
    let [a, z] = curve.interval();
    if curve.point(a)?.dist(p) <= tol {
        curve.tangent(cad_geom::frame::inside_end([a, z], false)?).map(|v| if z < a { -v } else { v })
    } else if curve.point(z)?.dist(p) <= tol {
        curve.tangent(cad_geom::frame::inside_end([a, z], true)?).map(|v| if z < a { v } else { -v })
    } else {
        None
    }
}

fn leaving(b: &ModelBody, i: usize, p: Vec3, tolerance: f64) -> Option<Vec3> {
    exact_leaving(b, i, p, tolerance).or_else(|| cad_geom::polyline::polyline_leaving(&points(b, i)?, p, tolerance))
}

/// The frame of an edge snap in its component's coordinates.
pub(super) fn edge_frame(doc: &Document, st: &ModelState, comp: u64, snap: &Snap) -> Result<Mat> {
    let Snap::Edge { pick, edge, face, corner, axis } = snap else { return Err(DocError::Invalid("not an edge origin".into())) };
    let bad = || DocError::Invalid("joint origin: degenerate frame".into());
    let gone = |what: &str| DocError::Invalid(format!("joint origin: {what} no longer exists (edit the joint to pick again)"));
    let found = component_bodies(doc, st, comp).into_iter().find_map(|b| {
        let (m, inv) = placement(doc, b);
        let local = apply_point(&inv, *pick);
        edge_index(b, edge.as_deref(), local).map(|i| (b, i, local, m))
    });
    let (b, i, pick, placed) = found.ok_or_else(|| match edge {
        Some(n) => gone(&format!("the edge `{n}`")),
        None => DocError::Invalid("joint origin: no edge there".into()),
    })?;
    let ends = ends(b)?;
    let e = ends.get(i).ok_or_else(bad)?;
    let (face_index, z) = face_of(b, i, face.as_deref(), pick)?;
    let local = match corner {
        None => {
            let (mid, along) = half_length(b, i)?.ok_or_else(bad)?;
            // The centroid's side, not the material's: they differ on a cutout's edge, where the
            // material's side would turn the parts of saved joints round (#33070).
            let side = centroid(b, face_index)?.ok_or_else(bad)?;
            let x = cad_geom::frame::planar_edge_x(along, z, mid, side).ok_or_else(bad)?;
            frame(mid, z, Some(x)).ok_or_else(bad)
        }
        Some(other) => {
            // The pick lies on edge `i`, not on this one: a name the pick would decide finds `i`.
            let j = crate::name_lookup::locate_edge(b, other, pick)
                .ok()
                .map(|hit| hit.edge)
                .filter(|j| *j != i)
                .ok_or_else(|| gone(&format!("the edge `{other}`")))?;
            let f = ends.get(j).ok_or_else(bad)?;
            let t = tol(b);
            let at = cad_geom::frame::meeting_ends(e, f, t)
                .ok_or_else(|| DocError::Invalid(format!("joint origin: its edges no longer meet at a corner (`{other}`)")))?;
            let (de, df) = (leaving(b, i, at, t).ok_or_else(bad)?, leaving(b, j, at, t).ok_or_else(bad)?);
            let x = cad_geom::frame::planar_corner_x(z, de, df).ok_or_else(bad)?;
            frame(at, z, Some(x)).ok_or_else(bad)
        }
    }?;
    // A z of its own: x from z alone, at the point the edge gives.
    let local = match axis {
        None => local,
        Some(a) => {
            let at = Vec3::new(local[3][0], local[3][1], local[3][2]);
            let (_, inv) = placement(doc, b);
            let want = crate::apply_vector(&inv, a.dir());
            let z = match a {
                EdgeAxis::Fixed(_) => want,
                // The edge's run, the way `want` points.
                EdgeAxis::Along(_) => {
                    let run = match corner {
                        None => half_length(b, i)?.map(|(_, tangent)| tangent),
                        Some(_) => leaving(b, i, at, tol(b)),
                    }
                    .ok_or_else(bad)?;
                    cad_geom::frame::oriented_direction(run, want).ok_or_else(bad)?
                }
            };
            frame(at, z, None).ok_or_else(bad)?
        }
    };
    Ok(mat_mul(&placed, &local))
}

/// An edge snap for an edge picked at `pick` on component `comp` (its own coordinates): on the
/// planar face holding `on` (default: the larger planar face beside the edge), at the edge's
/// middle or, with `corner`, at the end nearest it. The edge, the face and the corner's other
/// edge are kept by name.
pub fn edge_snap(doc: &Document, st: &ModelState, comp: u64, pick: Vec3, on: Option<Vec3>, corner: Option<Vec3>) -> Result<Snap> {
    let (b, i, inv) = component_bodies(doc, st, comp)
        .into_iter()
        .filter_map(|b| {
            let (_, inv) = placement(doc, b);
            nearest_edge(b, apply_point(&inv, pick)).filter(|(_, d)| *d <= tol(b)).map(|(i, _)| (b, i, inv))
        })
        .next()
        .ok_or_else(|| DocError::Invalid("joint origin: no edge there".into()))?;
    // The picks in the body's own coordinates; the snap keeps the pick as given.
    let (local, on, corner) = (apply_point(&inv, pick), on.map(|p| apply_point(&inv, p)), corner.map(|c| apply_point(&inv, c)));
    let edges = crate::naming::edge_name_index(b);
    let names = &edges.names;
    let face_names = crate::naming::face_names(b);
    let topology = b.body.topology();
    let beside: Vec<usize> = topology.edge_uses(i).map(|uses| uses.map(|u| u.face as usize).collect()).unwrap_or_default();
    let face_index = match on {
        Some(p) => {
            let f = b.body.face_at_point(p)?.ok_or_else(|| DocError::Invalid("joint origin: `on` is not on a face of that body".into()))?;
            if !beside.contains(&f) {
                return Err(DocError::Invalid("joint origin: `on` picks a face the edge doesn't bound".into()));
            }
            f
        }
        None => face_of(b, i, None, local)?.0,
    };
    let face = face_names.get(face_index).cloned().filter(|n| !n.is_empty());
    let corner = match corner {
        None => None,
        Some(c) => {
            let ends = ends(b)?;
            let e = ends.get(i).ok_or_else(|| DocError::Invalid("joint origin: that edge has no ends".into()))?;
            let t = tol(b);
            let end = [e.first().copied(), e.last().copied()]
                .into_iter()
                .flatten()
                .min_by(|a, b| a.dist(c).total_cmp(&b.dist(c)))
                .ok_or_else(|| DocError::Invalid("joint origin: that edge has no ends".into()))?;
            // The other edge of the face that ends there.
            let other = ends
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i && topology.edge_uses(*j).is_some_and(|mut uses| uses.any(|u| u.face as usize == face_index)))
                .find(|(_, f)| cad_geom::frame::meeting_ends(&[end], f.as_slice(), t).is_some())
                .map(|(j, _)| j)
                .ok_or_else(|| DocError::Invalid("joint origin: no other edge of the face meets that end (a round edge has no corner)".into()))?;
            Some(
                names
                    .get(other)
                    .cloned()
                    .filter(|n| !n.is_empty())
                    .ok_or_else(|| DocError::Invalid("joint origin: the corner's other edge has no name".into()))?,
            )
        }
    };
    Ok(Snap::Edge { pick, edge: names.get(i).cloned().filter(|n| !n.is_empty()), face, corner, axis: None })
}

/// Edge snap `snap` of component `comp` given z `z` (component coordinates) of its own: along the
/// edge when the edge runs that way (so a hinge on it keeps turning about it), else fixed.
pub fn edge_axis(doc: &Document, st: &ModelState, comp: u64, snap: Snap, z: Vec3) -> Snap {
    let Snap::Edge { pick, edge, face, corner, .. } = snap else { return snap };
    let with = |axis| Snap::Edge { pick, edge: edge.clone(), face: face.clone(), corner: corner.clone(), axis: Some(axis) };
    let along = with(EdgeAxis::Along(z));
    let runs =
        edge_frame(doc, st, comp, &along).is_ok_and(|m| z.normalized().is_some_and(|z| Vec3::new(m[2][0], m[2][1], m[2][2]).dot(z) > 1.0 - 1e-9));
    if runs { along } else { with(EdgeAxis::Fixed(z)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_frame_fallback_keeps_stopped_work_as_an_error() {
        for reason in ["cancelled", "out of fuel"] {
            assert!(available::<()>(Err(kernel::KernelError::Stopped(reason.into()))).is_err());
        }
        assert!(available::<()>(Err(kernel::KernelError::Failed("unavailable".into()))).unwrap().is_none());
        assert!(available(Ok(None::<()>)).unwrap().is_some());
    }
}
