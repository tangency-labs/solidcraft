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
//!
//! An origin saved without `exact_tangent` whose edge, or whose corner's other edge, is curved is
//! read from the display chords, as it was when it was saved ([`chord_frame`]): the exact tangent
//! would turn its part by about half a chord. New and re-picked origins use the exact curves.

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

/// An exact answer about an edge, else `older`'s from the points main read. Interrupted work is
/// an error, never a reason to read the points.
fn exact_or<T>(answer: kernel::Result<Option<T>>, older: impl FnOnce() -> Option<T>) -> Result<Option<T>> {
    Ok(match available(answer)?.flatten() {
        Some(value) => Some(value),
        None => older(),
    })
}

/// [`tol`] as origins read from the display chords have always taken it.
fn chord_tol(b: &ModelBody) -> f64 {
    (b.body.size() * 2e-3).max(1e-3)
}

/// The display-chord polyline nearest `p`, and how far it is.
fn nearest_chords(edges: &[Vec<Vec3>], p: Vec3) -> Option<(usize, f64)> {
    edges
        .iter()
        .enumerate()
        .map(|(i, e)| (i, e.windows(2).filter_map(|w| Some(p.dist_to_segment(*w.first()?, *w.last()?))).fold(f64::INFINITY, f64::min)))
        .filter(|(_, d)| d.is_finite())
        .min_by(|a, b| a.1.total_cmp(&b.1))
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
    exact_or(kernel::edge_half_length(&b.body, i), || points(b, i).and_then(|ps| cad_geom::polyline::polyline_middle_frame(&ps)))
}

/// The centroid of planar face `f`: from its exact surface and trim, else as measured for display.
fn centroid(b: &ModelBody, f: usize) -> Result<Option<Vec3>> {
    if let Some((_, centroid)) = available(b.body.face_centroid(f))?.flatten() {
        return Ok(Some(centroid));
    }
    Ok(b.joint_faces()?.iter().find(|info| info.index == f).map(|info| info.centroid))
}

/// Each edge's two ends; `None` for one without points, which fails only a joint on that edge.
fn ends(b: &ModelBody) -> Result<Vec<Option<[Vec3; 2]>>> {
    if let Some(ends) = available(b.body.edge_ends(0.0))? {
        return Ok(ends.into_iter().map(Some).collect());
    }
    Ok((0..b.body.edge_count()).map(|i| points(b, i).and_then(|ps| Some([*ps.first()?, *ps.last()?]))).collect())
}

/// How far `p` is from the chords of `line`.
fn chords_away(line: &[Vec3], p: Vec3) -> Option<f64> {
    line.windows(2).filter_map(|w| Some(p.dist_to_segment(*w.first()?, *w.last()?))).min_by(f64::total_cmp)
}

/// How far `p` is from edge `i` of `b`: exactly, else from the points main read.
fn edge_away(b: &ModelBody, i: usize, p: Vec3) -> Result<Option<f64>> {
    let exact = kernel::edge_closest_point(&b.body, i, p).map(|q| q.map(|q| p.dist(q)));
    exact_or(exact, || chords_away(&points(b, i)?, p))
}

/// The edge of `b` nearest `p`, and how far it is.
pub(super) fn nearest_edge(b: &ModelBody, p: Vec3) -> Result<Option<(usize, f64)>> {
    let mut nearest: Option<(usize, f64)> = None;
    for i in 0..b.body.edge_count() {
        if let Some(d) = edge_away(b, i, p)?
            && d.is_finite()
            && nearest.is_none_or(|(_, least)| d < least)
        {
            nearest = Some((i, d));
        }
    }
    Ok(nearest)
}

/// Edge `i` of `b`: by its name (`None` when the body has no such edge), else the edge at `pick`.
fn edge_index(b: &ModelBody, name: Option<&str>, pick: Vec3) -> Result<Option<usize>> {
    Ok(match name {
        Some(n) => crate::name_lookup::locate_edge(b, n, pick).ok().map(|h| h.edge),
        None => nearest_edge(b, pick)?.filter(|(_, d)| *d <= tol(b)).map(|(i, _)| i),
    })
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

/// [`face_of`]'s choice as origins read from the display chords have always made it: the face's
/// outward normal and centroid, as measured for display.
fn chord_face(b: &ModelBody, i: usize, name: Option<&str>, pick: Vec3) -> Result<(Vec3, Vec3)> {
    let beside: Vec<usize> = if b.body.is_mesh() {
        Vec::new()
    } else {
        b.body.topology().edge_uses(i).map(|uses| uses.map(|u| u.face as usize).collect()).unwrap_or_default()
    };
    let infos = b.joint_faces()?;
    let planar = |f: usize| infos.iter().find(|x| x.index == f).and_then(|x| x.plane_normal.map(|n| (n, x.centroid, x.area)));
    let chosen = match name {
        Some(n) => {
            let (f, _) = crate::naming::face_on_body(b, n, pick)
                .ok_or_else(|| DocError::Invalid(format!("joint origin: the face `{n}` no longer exists (edit the joint to pick again)")))?;
            if !beside.contains(&f) {
                return Err(DocError::Invalid(format!("joint origin: the face `{n}` no longer meets its edge (edit the joint to pick again)")));
            }
            planar(f)
        }
        None => beside.iter().filter_map(|f| planar(*f)).max_by(|a, b| a.2.total_cmp(&b.2)),
    };
    chosen.map(|(n, c, _)| (n, c)).ok_or_else(|| DocError::Invalid("joint origin: no planar face beside that edge".into()))
}

/// The frame, in the body's coordinates, of an origin on edge `i` read from the display chords
/// `edges`. `corner`: the other edge's name, and its index when the name still finds one.
fn chord_frame(b: &ModelBody, edges: &[Vec<Vec3>], i: usize, face: Option<&str>, pick: Vec3, corner: Option<(&str, Option<usize>)>) -> Result<Mat> {
    let bad = || DocError::Invalid("joint origin: degenerate frame".into());
    let e = edges.get(i).ok_or_else(bad)?;
    let (z, centroid) = chord_face(b, i, face, pick)?;
    match corner {
        None => {
            let (mid, along) = cad_geom::polyline::polyline_middle_frame(e).ok_or_else(bad)?;
            frame(mid, z, Some(cad_geom::frame::flattened_edge_x(along, z, mid, centroid))).ok_or_else(bad)
        }
        Some((other, j)) => {
            let j =
                j.ok_or_else(|| DocError::Invalid(format!("joint origin: the edge `{other}` no longer exists (edit the joint to pick again)")))?;
            let f = edges.get(j).ok_or_else(bad)?;
            let t = chord_tol(b);
            let tips = |e: &[Vec3]| e.first().into_iter().chain(e.last()).copied().collect::<Vec<_>>();
            let at = cad_geom::frame::meeting_ends(&tips(e), &tips(f), t)
                .ok_or_else(|| DocError::Invalid(format!("joint origin: its edges no longer meet at a corner (`{other}`)")))?;
            let away = |line: &[Vec3]| cad_geom::polyline::polyline_leaving(line, at, t).ok_or_else(bad);
            let x = cad_geom::frame::planar_corner_x(z, away(e)?, away(f)?).ok_or_else(bad)?;
            frame(at, z, Some(x)).ok_or_else(bad)
        }
    }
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
    let Snap::Edge { pick, edge, face, corner, axis, exact_tangent } = snap else {
        return Err(DocError::Invalid("not an edge origin".into()));
    };
    let bad = || DocError::Invalid("joint origin: degenerate frame".into());
    let gone = |what: &str| DocError::Invalid(format!("joint origin: {what} no longer exists (edit the joint to pick again)"));
    // The bodies of one import share their edge names: the edge is the one nearest the pick, not
    // the first body's.
    let mut found: Option<(Option<f64>, (&ModelBody, usize, Vec3, Mat))> = None;
    for b in component_bodies(doc, st, comp) {
        let (m, inv) = placement(doc, b);
        let local = apply_point(&inv, *pick);
        // One saved without the mark and without a name was found on the display chords.
        let at_pick = match edge {
            None if !exact_tangent => nearest_chords(&b.mesh().edges, local).filter(|(_, d)| *d <= chord_tol(b)).map(|(i, _)| i),
            _ => edge_index(b, edge.as_deref(), local)?,
        };
        let Some(i) = at_pick else { continue };
        // How far it is matters only beside another body's: one saved without the mark is measured
        // on the display chords.
        let away = |(b, i, local, _): &(&ModelBody, usize, Vec3, Mat)| {
            let far = if *exact_tangent { edge_away(b, *i, *local)? } else { b.mesh().edges.get(*i).and_then(|e| chords_away(e, *local)) };
            Result::Ok(far.unwrap_or(f64::INFINITY))
        };
        let this = (b, i, local, m);
        found = Some(match found {
            None => (None, this),
            Some((least, before)) => {
                let least = match least {
                    Some(least) => least,
                    None => away(&before)?,
                };
                let d = away(&this)?;
                if d < least { (Some(d), this) } else { (Some(least), before) }
            }
        });
    }
    let found = found.map(|(_, found)| found);
    let (b, i, pick, placed) = found.ok_or_else(|| match edge {
        Some(n) => gone(&format!("the edge `{n}`")),
        None => DocError::Invalid("joint origin: no edge there".into()),
    })?;
    // The corner's other edge. The pick lies on edge `i`, not on this one: a name the pick would
    // decide finds `i`.
    let other = corner.as_deref().and_then(|name| crate::name_lookup::locate_edge(b, name, pick).ok().map(|hit| hit.edge).filter(|j| *j != i));
    let straight = |e: usize| kernel::query::Query::of(&b.body).edge_is_line(e);
    let drawn = (!exact_tangent && !(straight(i) && (corner.is_none() || other.is_some_and(straight)))).then(|| b.mesh());
    let exact_frame = || -> Result<Mat> {
        let ends = ends(b)?;
        let e = ends.get(i).and_then(Option::as_ref).ok_or_else(bad)?;
        let (face_index, z) = face_of(b, i, face.as_deref(), pick)?;
        match corner {
            None => {
                let (mid, along) = half_length(b, i)?.ok_or_else(bad)?;
                // The centroid's side, not the material's: they differ on a cutout's edge, where the
                // material's side would turn the parts of saved joints round (#33070).
                let side = centroid(b, face_index)?.ok_or_else(bad)?;
                let x = cad_geom::frame::planar_edge_x(along, z, mid, side).ok_or_else(bad)?;
                frame(mid, z, Some(x)).ok_or_else(bad)
            }
            Some(name) => {
                let j = other.ok_or_else(|| gone(&format!("the edge `{name}`")))?;
                let f = ends.get(j).and_then(Option::as_ref).ok_or_else(bad)?;
                let t = tol(b);
                let at = cad_geom::frame::meeting_ends(e, f, t)
                    .ok_or_else(|| DocError::Invalid(format!("joint origin: its edges no longer meet at a corner (`{name}`)")))?;
                let (de, df) = (leaving(b, i, at, t).ok_or_else(bad)?, leaving(b, j, at, t).ok_or_else(bad)?);
                let x = cad_geom::frame::planar_corner_x(z, de, df).ok_or_else(bad)?;
                frame(at, z, Some(x)).ok_or_else(bad)
            }
        }
    };
    let local = match &drawn {
        Some(m) => chord_frame(b, &m.edges, i, face.as_deref(), pick, corner.as_deref().map(|name| (name, other))),
        None => exact_frame(),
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
                    let run = match (&drawn, corner) {
                        // From the chords' first point to their last.
                        (Some(m), _) => m.edges.get(i).and_then(|e| Some(*e.last()? - *e.first()?)),
                        (None, None) => half_length(b, i)?.map(|(_, tangent)| tangent),
                        (None, Some(_)) => leaving(b, i, at, tol(b)),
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
    let mut found = None;
    for b in component_bodies(doc, st, comp) {
        let (_, inv) = placement(doc, b);
        if let Some(i) = edge_index(b, None, apply_point(&inv, pick))? {
            found = Some((b, i, inv));
            break;
        }
    }
    let (b, i, inv) = found.ok_or_else(|| DocError::Invalid("joint origin: no edge there".into()))?;
    // The picks in the body's own coordinates; the snap keeps the pick as given.
    let (local, on, corner) = (apply_point(&inv, pick), on.map(|p| apply_point(&inv, p)), corner.map(|c| apply_point(&inv, c)));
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
    let face = b.picked_face_name(face_index, on.unwrap_or(local));
    let corner = match corner {
        None => None,
        Some(c) => {
            let ends = ends(b)?;
            let e = ends.get(i).and_then(Option::as_ref).ok_or_else(|| DocError::Invalid("joint origin: that edge has no ends".into()))?;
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
                .find(|(_, f)| f.as_ref().is_some_and(|f| cad_geom::frame::meeting_ends(&[end], f, t).is_some()))
                .map(|(j, _)| j)
                .ok_or_else(|| DocError::Invalid("joint origin: no other edge of the face meets that end (a round edge has no corner)".into()))?;
            Some(b.picked_edge_name(other, end).ok_or_else(|| DocError::Invalid("joint origin: the corner's other edge has no name".into()))?)
        }
    };
    Ok(Snap::Edge { pick, edge: b.picked_edge_name(i, local), face, corner, axis: None, exact_tangent: true })
}

/// What the corner's other edge `name` of an edge snap is called in `now`, when in `old` it was
/// called by the numbers of its faces (its body was past the naming limit) and `now` names them.
/// The snap's one point lies on its first edge, so from `now` alone nobody could tell which end the
/// number meant: the edge is the one that runs where it ran in `old`. `None` when there is none.
pub fn renumbered_corner(old: &ModelState, now: &ModelState, name: &str) -> Option<String> {
    let first = name.split('|').next()?;
    let was = old.bodies.iter().find(|b| crate::naming::is_own_number(b, first))?;
    let j = crate::naming::edge_names(was).iter().position(|n| n == name)?;
    let at = solidcraft_kernel::edge_middle(&was.body, j).ok().flatten()?;
    let b = now.body(&was.name)?;
    let (_, i) = solidcraft_kernel::comb_edge_near(&b.body, at).ok().flatten().filter(|(away, _)| *away <= tol(b) * 0.05)?;
    crate::naming::edge_names(b).into_iter().nth(i).filter(|n| !n.is_empty() && n != name)
}

/// Edge snap `snap` of component `comp` given z `z` (component coordinates) of its own: along the
/// edge when the edge runs that way (so a hinge on it keeps turning about it), else fixed.
pub fn edge_axis(doc: &Document, st: &ModelState, comp: u64, snap: Snap, z: Vec3) -> Snap {
    let Snap::Edge { pick, edge, face, corner, exact_tangent, .. } = snap else { return snap };
    let with = |axis| Snap::Edge { pick, edge: edge.clone(), face: face.clone(), corner: corner.clone(), axis: Some(axis), exact_tangent };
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

    /// Finding the nearest edge, and an edge's middle: no exact answer reads the older points, an
    /// exact one never does, and a stop is an error even where the points would have answered.
    #[test]
    fn an_edge_without_an_exact_answer_is_read_from_its_points() {
        assert_eq!(exact_or(Ok(None), || Some(2.0)).unwrap(), Some(2.0));
        assert_eq!(exact_or(Err(kernel::KernelError::Failed("unavailable".into())), || Some(2.0)).unwrap(), Some(2.0));
        assert_eq!(exact_or(Ok(Some(1.0)), || panic!("the exact answer stands")).unwrap(), Some(1.0));
        for reason in ["cancelled", "out of fuel"] {
            assert!(exact_or(Err(kernel::KernelError::Stopped(reason.into())), || Some(2.0)).is_err());
        }
    }
}
