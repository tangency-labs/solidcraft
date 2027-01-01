//! A concave chamfer whose end lies on the flat of an earlier chamfer: its flat carried on past
//! that end to the point where the three flats of the corner meet (tangency-labs/solidcraft
//! #38112).
//!
//! Not upstream (solidcore's). At a corner of one concave and two convex edges (a wall standing
//! on a floor, both ending at one side) the three chamfers built together meet in a mitre: each
//! pair of flats in a line, the three in a point M. Where one convex edge was chamfered before,
//! its flat G stands between the other two edges, which no longer share a vertex: the concave
//! edge ends at V on G, and an edge of the floor and G leads from V to the end of the convex one.
//! Each of the two chamfers then ends on G's plane, and as G faces away from the concave edge's
//! fill, the fill stops there with the floor left open beside it. The mitre has its fill run on
//! below M, under G, to the other chamfer's flat. What is missing is the tetrahedron between the
//! floor and the three flats.
//!
//! [`plan`] finds such corners before the chamfers are made and measures each one's tetrahedron;
//! the application makes the chamfers and joins it on. It is planned only where M lies on the
//! concave chamfer's own flat, strictly between its two edges: there the flat, carried on, does
//! meet the other chamfer. Past that range (the earlier flat too wide for the later chamfers)
//! the chamfers end on G as before. Everything is read from the planes and the edges' ends,
//! exactly; no earlier feature is looked up, so a flat drawn in a sketch is treated as one a
//! chamfer made.

use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::straight_wedge::{flat_wedge, StraightWedge, CORNER};
use crate::eval::vec::VecExt;
use crate::geom::extent3d::Extent3d;
use crate::query::api_queries::{closest_on_faces, face_reach_box};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::{edge, vertex, BrepId, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, SolidError, Vec3};

const OP: &str = "blend::fill_past_flat::plan";

/// What a concave chamfer's fill lacks past the flat it ends on: a tetrahedron.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillPastFlat {
    /// The tetrahedron's corners: on the floor, where the concave chamfer's flat meets the
    /// earlier flat, where it meets the other chamfer's, and where those two meet; then the
    /// point the three flats meet in.
    pub corners: [Point3; 4],
    /// The middle of its face on the floor: on the chamfered body's boundary.
    pub on_floor: Point3,
    /// The middle of its face on the earlier flat's plane: on the chamfered body's boundary.
    pub on_flat: Point3,
    /// Its middle: open air in the chamfered body.
    pub inside: Point3,
}

/// A plane: a point on it and its normal.
#[derive(Debug, Clone, Copy)]
pub(super) struct Flat {
    pub(super) at: Point3,
    pub(super) normal: Vec3,
}

/// The flat of the equal chamfer `d` of `w`, or `None` where it has no direction.
fn chamfer_flat(w: &StraightWedge, d: f64) -> Option<Flat> {
    let [a, b] = w.into.map(|into| w.start + into * d);
    let normal = w.along.cross(b - a);
    let length = normal.length();
    (length > 0.0 && length.is_finite()).then(|| Flat {
        at: a,
        normal: normal * (1.0 / length),
    })
}

/// The point three planes meet in, solved about `near`; `None` where two of them are parallel
/// or all three share a direction.
pub(super) fn meet([p, q, r]: [Flat; 3], near: Point3) -> Option<Point3> {
    let (qr, rp, pq) = (
        q.normal.cross(r.normal),
        r.normal.cross(p.normal),
        p.normal.cross(q.normal),
    );
    let det = p.normal.dot(qr);
    if det.is_nan() || det.abs() <= CORNER {
        return None;
    }
    let off = |s: Flat| (s.at - near).dot(s.normal);
    let from = (qr * off(p) + rp * off(q) + pq * off(r)) * (1.0 / det);
    from.is_finite().then(|| near + from)
}

/// The two edges other than `e` at `v`, where three edges meet there.
pub(super) fn others_at(b: &Brep, v: VertexId, e: EdgeId) -> Result<Option<[EdgeId; 2]>> {
    let all = vertex::edges(b, v, None)?;
    let mut others = all.iter().copied().filter(|&o| o != e);
    Ok(match (others.next(), others.next(), all.len()) {
        (Some(x), Some(y), 3) => Some([x, y]),
        _ => None,
    })
}

/// The face of `e` that is not `f`, where `e` lies between `f` and one other face.
pub(super) fn across(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<FaceId>> {
    Ok(match *edge::faces(b, e, None)? {
        [x, y] if x == f => Some(y),
        [x, y] if y == f => Some(x),
        _ => None,
    })
}

/// `edges` with the one of `f` first, or `None` where not exactly one of them is `f`'s.
pub(super) fn of_face_first(
    b: &Brep,
    [x, y]: [EdgeId; 2],
    f: FaceId,
) -> Result<Option<[EdgeId; 2]>> {
    let on = |e| Ok::<_, SolidError>(edge::faces(b, e, None)?.contains(&f));
    Ok(match (on(x)?, on(y)?) {
        (true, false) => Some([x, y]),
        (false, true) => Some([y, x]),
        _ => None,
    })
}

/// The fills the equal chamfers `each` of `edges` lack past an earlier flat, in the order of
/// their concave edges; empty where there is none.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations; a cancel.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
) -> Result<Vec<FillPastFlat>> {
    let mut found = Vec::new();
    if edges.len() < 2 || edges.len() != each.len() {
        return Ok(found);
    }
    let mut concave = Vec::new();
    for (&e, &d) in edges.iter().zip(each) {
        k.check_cancelled(OP)?;
        if is_concave_edge(k, b, e)? {
            concave.push((e, d));
        }
    }
    // a corner of both kinds takes a pick of each
    if concave.is_empty() || concave.len() == edges.len() {
        return Ok(found);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(found);
    }
    let tol = (size * 1e-9).max(1e-9);
    for (e, d) in concave {
        let Some(w) = flat_wedge(k, b, e, tol)? else {
            continue;
        };
        for at_end in [false, true] {
            for swapped in [false, true] {
                if let Some(p) = past_end(k, b, &w, d, at_end, swapped, (edges, each), tol)? {
                    found.push(p);
                }
            }
        }
    }
    Ok(found)
}

/// The fill `w`'s chamfer `d` lacks past its end (`at_end`) or its start, its first face the
/// floor, or its second where `swapped`.
#[allow(clippy::too_many_arguments)]
fn past_end(
    k: &mut Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    d: f64,
    at_end: bool,
    swapped: bool,
    (edges, each): (&[EdgeId], &[f64]),
    tol: f64,
) -> Result<Option<FillPastFlat>> {
    let [start, end] = w.vertices;
    let (v, at, out) = if at_end {
        (end, w.end, w.along)
    } else {
        (start, w.start, -w.along)
    };
    let ([f0, f1], [n0, n1]) = (w.faces, w.normals);
    let (floor, up, wall, wall_out) = if swapped {
        (f1, n1, f0, n0)
    } else {
        (f0, n0, f1, n1)
    };
    // V: the concave edge, the earlier flat's inside edge with the floor and its outside edge
    // with the wall
    let Some(others) = others_at(b, v, w.edge)? else {
        return Ok(None);
    };
    let Some([low, side_of_wall]) = of_face_first(b, others, floor)? else {
        return Ok(None);
    };
    let Some(flat) = across(b, low, floor)? else {
        return Ok(None);
    };
    if flat == wall || across(b, side_of_wall, wall)? != Some(flat) {
        return Ok(None);
    }
    // the floor's edge along the flat leads to the convex edge's end
    let Some(wl) = flat_wedge(k, b, low, tol)?.filter(|wl| wl.concave) else {
        return Ok(None);
    };
    let [low_start, low_end] = wl.vertices;
    let (far, far_at) = if low_start == v {
        (low_end, wl.end)
    } else {
        (low_start, wl.start)
    };
    let Some(others) = others_at(b, far, low)? else {
        return Ok(None);
    };
    let Some([convex, side_of_flat]) = of_face_first(b, others, floor)? else {
        return Ok(None);
    };
    let Some(side) = across(b, convex, floor)? else {
        return Ok(None);
    };
    if [floor, wall, flat].contains(&side) || across(b, side_of_flat, flat)? != Some(side) {
        return Ok(None);
    }
    // of the edges at both vertices, the concave one and the convex one are chamfered
    if [low, side_of_wall, side_of_flat]
        .iter()
        .any(|e| edges.contains(e))
    {
        return Ok(None);
    }
    let Some((_, &dc)) = edges.iter().zip(each).find(|(&e, _)| e == convex) else {
        return Ok(None);
    };
    if is_concave_edge(k, b, side_of_wall)? || is_concave_edge(k, b, side_of_flat)? {
        return Ok(None);
    }
    let Some(wc) = flat_wedge(k, b, convex, tol)?.filter(|wc| !wc.concave) else {
        return Ok(None);
    };
    let (Some(flat_normal), Some(side_normal)) = (normal_on(&wl, flat), normal_on(&wc, side))
    else {
        return Ok(None);
    };
    let (Some(fill), Some(cut)) = (chamfer_flat(w, d), chamfer_flat(&wc, dc)) else {
        return Ok(None);
    };
    let floor_plane = Flat { at, normal: up };
    let flat_plane = Flat {
        at,
        normal: flat_normal,
    };
    let (Some(on_flat), Some(on_cut), Some(beside), Some(top)) = (
        meet([fill, flat_plane, floor_plane], at),
        meet([fill, cut, floor_plane], at),
        meet([cut, flat_plane, floor_plane], at),
        meet([fill, cut, flat_plane], at),
    ) else {
        return Ok(None);
    };
    // The three flats meet above the floor and before the wall, so on the fill's own flat, and
    // inside the side; the fill's rail on the floor runs out from the earlier flat's plane to the
    // other chamfer's rail, both within their edges' lengths; and that rail leaves the floor
    // between the ends of the flat's edge there. All strictly, but the last at V: chamfers of
    // one distance put it on V exactly.
    let along_low = far_at - at;
    let low_length = along_low.length();
    let on_low = |p: Point3| (p - at).dot(along_low) * (1.0 / low_length);
    let convex_length = (wc.end - wc.start).length();
    let from_far = (on_cut - far_at).length();
    let holds = (top - at).dot(up) > tol
        && (top - at).dot(wall_out) > tol
        && (top - far_at).dot(side_normal) < -tol
        && (on_cut - on_flat).dot(out) > tol
        && (on_cut - at).dot(flat_normal) > tol
        && (at - on_flat).dot(out) < (w.end - w.start).length() - tol
        && from_far < convex_length - tol
        && on_low(on_flat) < -tol
        && on_low(beside) >= -tol
        && on_low(beside) < low_length - tol;
    if !holds {
        return Ok(None);
    }
    let corners = [on_flat, on_cut, beside, top];
    let third = 1.0 / 3.0;
    let made = FillPastFlat {
        corners,
        on_floor: (on_flat + on_cut + beside) * third,
        on_flat: (on_flat + beside + top) * third,
        inside: (on_flat + on_cut + beside + top) * 0.25,
    };
    let own = [floor, wall, flat, side];
    let picks = (edges, each);
    Ok(stands_clear(k, b, &made, own, [w.edge, convex], picks, tol)?.then_some(made))
}

/// The faces of `piece`, `fill`'s tetrahedron as a body, that lie on the two chamfers' flats and
/// carry them on: the two at its edge from where they meet on the floor up to where they meet
/// the earlier flat. The other two lie on the floor and on the earlier flat's plane.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn on_chamfers(piece: &Brep, fill: &FillPastFlat) -> Result<Vec<FaceId>> {
    let [_, low, _, top] = fill.corners;
    let mut nearest: Option<(f64, EdgeId)> = None;
    for &e in piece.edge_list() {
        let (Some(s), Some(t)) = (edge::start_vertex(piece, e)?, edge::end_vertex(piece, e)?)
        else {
            continue;
        };
        let (s, t) = (vertex::point(piece, s)?, vertex::point(piece, t)?);
        let off = |p: Point3, q: Point3| (s - p).length() + (t - q).length();
        let gap = off(low, top).min(off(top, low));
        if nearest.is_none_or(|(least, _)| gap < least) {
            nearest = Some((gap, e));
        }
    }
    match nearest {
        Some((_, e)) => edge::faces(piece, e, None),
        None => Ok(Vec::new()),
    }
}

/// `w`'s outward normal on `face`, one of its two.
pub(super) fn normal_on(w: &StraightWedge, face: FaceId) -> Option<Vec3> {
    w.faces
        .iter()
        .zip(&w.normals)
        .find(|(&f, _)| f == face)
        .map(|(_, &n)| n)
}

/// Whether nothing of the body but the four faces `own` comes near `p`: every other face is
/// further from its middle than its corners are, so none reaches into it and no opening of the
/// floor lies under it. A face beside another chamfered edge is kept clear by that chamfer's
/// distance too; an edge between two of the four chamfered beside the two edges `ends` leaves no
/// answer.
///
/// # Errors
/// The kernel's errors from the boxes and the distances.
fn stands_clear(
    k: &mut Kernel,
    b: &mut Brep,
    p: &FillPastFlat,
    own: [FaceId; 4],
    ends: [EdgeId; 2],
    (edges, each): (&[EdgeId], &[f64]),
    tol: f64,
) -> Result<bool> {
    let reach = p
        .corners
        .iter()
        .fold(0.0_f64, |r, &c| r.max((c - p.inside).length()))
        + tol;
    let mut beside: Vec<(FaceId, f64)> = Vec::new();
    for (&e, &d) in edges.iter().zip(each) {
        if ends.contains(&e) {
            continue;
        }
        let faces = edge::faces(b, e, None)?;
        if faces.iter().all(|f| own.contains(f)) {
            return Ok(false);
        }
        beside.extend(faces.into_iter().map(|f| (f, d)));
    }
    let middle = Extent3d::from_points(p.inside, p.inside);
    let mut near = Vec::new();
    let mut margins = Vec::new();
    for f in b.face_list().to_vec() {
        k.check_cancelled(OP)?;
        if own.contains(&f) {
            continue;
        }
        let margin = beside
            .iter()
            .filter(|&&(g, _)| g == f)
            .fold(reach, |m, &(_, d)| m.max(reach + d));
        if face_reach_box(k, b, f)?.min_distance_squared(&middle) <= margin * margin {
            near.push((f, p.inside));
            margins.push(margin);
        }
    }
    if near.is_empty() {
        return Ok(true);
    }
    let measured = closest_on_faces(k, b, BrepId::from_index(0), &near)?;
    Ok(measured.len() == margins.len()
        && measured
            .iter()
            .zip(&margins)
            .all(|(m, &margin)| m.as_ref().is_ok_and(|m| m.distance > margin)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_flats_meet_in_the_mitre_s_point() {
        // z = y - 3, x + z = 48 and x - y = 23: 2 y + 20 = 48, so (37, 14, 11)
        let flats = [
            Flat {
                at: Vec3::new(0.0, 13.0, 10.0),
                normal: Vec3::new(0.0, -1.0, 1.0),
            },
            Flat {
                at: Vec3::new(38.0, 0.0, 10.0),
                normal: Vec3::new(1.0, 0.0, 1.0),
            },
            Flat {
                at: Vec3::new(38.0, 15.0, 10.0),
                normal: Vec3::new(1.0, -1.0, 0.0),
            },
        ];
        let near = Vec3::new(38.0, 15.0, 10.0);
        let at = meet(flats, near).map_or(f64::INFINITY, |p| {
            (p - Vec3::new(37.0, 14.0, 11.0)).length()
        });
        assert!(at < 1e-12, "{at}");
        let [a, b, _] = flats;
        assert!(meet([a, b, a], near).is_none());
    }
}
