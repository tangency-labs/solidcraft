//! Joints on the side of a round part (a bar standing or lying on a pipe, a lug on a post) that the
//! picks name without a corner to read where they were clicked: a foot's edge a little off the round
//! ([`edge_off_round`]), the corner behind a wall that stands on it ([`behind`]), and the flat face a
//! round bar lies on, where the face beside that one was picked ([`lies_across`]).

use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, face_surface};

use super::{OFF_JOINT, Picked, TOUCH, arr, box_beyond, comes_out, cross, distance_within, dot, on_face, vadd, vscale, vsub, vunit};
use crate::weld_joints::DEFAULT_REACH_MM;

type P3 = [f64; 3];

/// A straight edge picked of a foot that stands off a round of another part (a bar's square foot on a
/// pipe's top line, B19-3; a lug's end on a post, B30-7): the pair of points naming the joint, on the
/// wall over the edge and on the round where that wall, carried on, meets it. `None` where no wall over
/// the edge meets a round within the reach joints are looked for in.
pub(super) fn edge_off_round(p: &Picked, parts: &[(&str, &Body)]) -> Option<[P3; 2]> {
    let q = p.at?;
    let body = parts.get(p.part)?.1;
    if !matches!(body.edge_curve_kind(p.index), EdgeCurveKind::Line) {
        return None;
    }
    let edges = body.edge_faces_and_points();
    let (faces, points) = edges.get(p.index)?;
    let along = vunit(vsub(arr(*points.last()?), arr(*points.first()?)))?;
    let over = |f: usize| -> Option<(f64, [P3; 2])> {
        let n = body.face_plane_normal(f).ok().flatten()?.value;
        // the way out of the wall over the edge
        let across = vunit(cross(n, along))?;
        let back = vscale(across, -1.0);
        let on = |way: P3| on_face(body, f, vadd(q, vscale(way, OFF_JOINT)), TOUCH).is_some();
        let out = match (on(across), on(back)) {
            (false, true) => across,
            (true, false) => back,
            _ => return None,
        };
        let (gap, other, at) = parts
            .iter()
            .enumerate()
            .filter(|&(i, &(_, other))| i != p.part && !box_beyond(other, q, DEFAULT_REACH_MM))
            .filter_map(|(_, &(_, other))| {
                let (gap, at, m) = comes_out(other, q, out)?;
                (gap <= DEFAULT_REACH_MM && dot(m, out) < 0.0).then_some((gap, other, at))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let face = other.face_within(at.into(), TOUCH).ok().flatten()?;
        if !matches!(face_surface(other, face), Some(FaceSurface::Cylinder { .. })) {
            return None;
        }
        let (foot, _) = on_face(other, face, vadd(at, vscale(n, OFF_JOINT)), 2.0 * OFF_JOINT)?;
        Some((gap, [vsub(q, vscale(out, OFF_JOINT)), foot]))
    };
    faces.iter().filter_map(|&f| over(f as usize)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, pair)| pair)
}

/// The corner behind a standing part's far wall, at `h` with normal `out`, on a round under it
/// (`below`, its face `base` picked at `clicked`): the point of the round just off that wall and its
/// normal there, found down along the wall. Square to the round where it was clicked, as at a flat
/// face, the foot lay far off it (B19-2: a bar on a round one had no other side). `None` where the wall
/// stands past the round.
pub(super) fn behind(body: &Body, below: &Body, base: usize, clicked: P3, h: P3, out: P3) -> Option<(P3, P3)> {
    let off = vadd(h, vscale(out, OFF_JOINT));
    // (the face is no farther than the point clicked on it)
    let far = vsub(off, clicked);
    let (_, m) = on_face(below, base, off, dot(far, far).sqrt() + TOUCH)?;
    let down = vunit(vsub(vscale(out, dot(out, m)), m))?;
    let (_, foot, up) = comes_out(below, off, down)?;
    let reach = OFF_JOINT + DEFAULT_REACH_MM;
    (dot(up, down) < 0.0 && distance_within(body, foot, reach) <= reach).then_some((foot, up))
}

/// Where the flat face `flat`, picked at `at`, is the side of a part that a round bar `bar` lies
/// across (a grating bar's side under a rod, B19-11): the point, on the face the bar lies on, beside
/// the bar on the side it was picked at `click`. The side itself only touches the bar at a point, and the bead
/// laid there was a speck. `None` for any other two faces.
pub(super) fn lies_across((flat, at): (&Picked, P3), (bar, click): (&Picked, P3), parts: &[(&str, &Body)]) -> Option<P3> {
    let (body, rod) = (parts.get(flat.part)?.1, parts.get(bar.part)?.1);
    let n = body.face_plane_normal(flat.index).ok().flatten()?.value;
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(rod, bar.index) else { return None };
    let (o, a) = (arr(origin), arr(axis.vec()));
    let lean = dot(a, n);
    if lean.abs() < 1e-6 {
        return None;
    }
    // on the bar's axis, a step back from the side picked, over the part
    let through = vadd(o, vscale(a, dot(vsub(at, o), n) / lean));
    let c = vsub(through, vscale(a, OFF_JOINT * lean.signum()));
    let edges = body.edge_faces_and_points();
    let beside = edges.iter().filter(|(fs, _)| fs.contains(&(flat.index as u32))).flat_map(|(fs, _)| fs.iter().map(|&f| f as usize));
    beside.filter(|&f| f != flat.index).find_map(|f| {
        let m = body.face_plane_normal(f).ok().flatten()?.value;
        if dot(a, m).abs() >= 1e-6 {
            return None;
        }
        // the bar's outside touches the face there
        let contact = vsub(c, vscale(m, radius));
        on_face(body, f, contact, TOUCH)?;
        let (_, skin) = on_face(rod, bar.index, contact, TOUCH)?;
        let across = vunit(cross(m, a))?;
        let side = [click, at].into_iter().map(|q| dot(vsub(q, c), across)).find(|d| d.abs() > 1e-6)?.signum();
        let foot = vadd(contact, vscale(across, side * radius / 2.0));
        (dot(skin, m) < -0.9).then(|| on_face(body, f, foot, TOUCH))?.map(|(foot, _)| foot)
    })
}
