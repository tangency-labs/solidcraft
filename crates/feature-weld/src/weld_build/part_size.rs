//! The sizes of a part a welding procedure gives ranges of (ISO 15609-1:2019 4.3.2; #24180 W72): how
//! thick it is where the weld joins it, and the outside diameter of a pipe. A size that cannot be read
//! for certain is `None`: a rolled section has a web and flanges, and its largest face says nothing of
//! the one that is welded.
use super::{TOUCH, dot, faces_beside, nearest_face_of, two_largest, vscale, vsub, vunit};
use crate::symbol_drawing::MIN_DIMENSION_MM;
use crate::weld_contact::closes_round;
use crate::weld_fillet::edge_length;
use solidcraft_kernel::Body;

/// The most faces a part is read whole with: every one of them is measured.
const MAX_FACES: usize = 200;

/// Straight through `body` from its face `f`, as near `p` as the far side lies square to it: walked in
/// from the face's edges, past a bevel on the other side.
fn through(body: &Body, f: usize, p: [f64; 3]) -> Option<f64> {
    const OFF: f64 = 0.05;
    (0..8).find_map(|step| {
        let on = body.face_point_clear_of_edges(f, p.into(), f64::from(1u32 << step)).ok().flatten()?;
        let normal = body.face_normal_at(f, on).ok().flatten()?;
        let (on, normal) = ([on.x, on.y, on.z], [normal.x, normal.y, normal.z]);
        let hits = body.face_hits_by_ray(vsub(on, vscale(normal, OFF)), vscale(normal, -1.0)).ok()?;
        let hit = hits.iter().filter(|hit| hit.distance > 1e-6).min_by(|a, b| a.distance.total_cmp(&b.distance))?;
        let far = body.face_normal_at(hit.face, hit.point.into()).ok().flatten()?;
        (dot(normal, [far.x, far.y, far.z]) < -0.999).then_some(hit.distance + OFF)
    })
}

/// [`through`] where `f` is a side of a wall: at least as wide as the wall is thick, so no edge of it,
/// and as thick at one of its corners, which a flange is not over its web.
fn wall(body: &Body, f: usize, p: [f64; 3]) -> Option<f64> {
    let thick = through(body, f, p)?;
    let edges = body.edge_faces_and_points();
    let of_face = || edges.iter().enumerate().filter(|(_, (faces, _))| faces.iter().any(|&g| g as usize == f));
    let round = of_face().map(|(e, _)| edge_length(body, e).ok()).sum::<Option<f64>>()?;
    // (twice the area over the outline is never more than the face is wide)
    if thick * round > 2.0 * body.face_area(f).ok().flatten()? {
        return None;
    }
    let mut corners = of_face().filter_map(|(_, (_, points))| points.first()).take(8);
    corners.any(|c| through(body, f, [c.x, c.y, c.z]).is_some_and(|there| (there - thick).abs() <= TOUCH)).then_some(thick)
}

/// The one thickness of `read`; `None` where they differ, or there are none.
fn one(read: &[f64]) -> Option<f64> {
    let first = *read.first()?;
    read.iter().all(|t| (t - first).abs() <= TOUCH).then_some(first)
}

/// The thickness of a part that has only one: a plate, a bent sheet, a pipe, a bar.
pub(crate) fn whole(body: &Body) -> Option<f64> {
    if body.is_mesh() || body.face_count() > MAX_FACES {
        return None;
    }
    let edges = body.edge_faces_and_points();
    let start = |f: usize| edges.iter().find(|(faces, _)| faces.iter().any(|&g| g as usize == f))?.1.first().copied();
    let read: Vec<f64> = (0..body.face_count()).filter_map(|f| start(f).and_then(|p| wall(body, f, [p.x, p.y, p.z]))).collect();
    one(&read)
}

/// The thickness of `body` at the points `at` of a joint: through the face there where that is the side
/// of a wall, else through the walls whose edge it is; where neither is read, `whole`, the thickness of
/// a part that has only one. `None` where the points or the walls there differ.
pub(crate) fn at_joint(body: &Body, at: &[[f64; 3]], whole: Option<f64>) -> Option<f64> {
    if body.is_mesh() {
        return None;
    }
    let near = |&p: &[f64; 3]| -> Option<f64> {
        let (_, f) = nearest_face_of(body, p)?;
        let side = wall(body, f, p);
        let read = side.map_or_else(|| faces_beside(body, &[f]).into_iter().filter_map(|g| wall(body, g, p)).collect(), |side| vec![side]);
        if read.is_empty() { whole } else { one(&read) }
    };
    one(&at.iter().map(near).collect::<Option<Vec<_>>>()?)
}

/// Whether the point `at`, between a wall's face `f` and another wall behind it, lies in the open: seen along the face's
/// straight sides, both ways each, something of `body` stands in one of the four ways at most. Inside a hollow section two
/// walls do, whichever way it runs and however short it is; beside the web of an open one that web alone.
fn open_beside(body: &Body, f: usize, at: [f64; 3]) -> Option<bool> {
    let edges = body.edge_faces_and_points();
    let of_face = edges.iter().filter(|(faces, _)| faces.iter().any(|&g| g as usize == f));
    let along = of_face.filter_map(|(_, points)| {
        let (a, b) = (points.first()?, points.last()?);
        vunit(vsub([b.x, b.y, b.z], [a.x, a.y, a.z]))
    });
    let ways: Vec<[f64; 3]> = along.collect();
    let first = *ways.first()?;
    let across = *ways.iter().find(|way| dot(**way, first).abs() < 1e-3)?;
    let mut free = 0;
    for way in [first, vscale(first, -1.0), across, vscale(across, -1.0)] {
        free += usize::from(body.face_hits_by_ray(at, way).ok()?.is_empty());
    }
    Some(free >= 3)
}

/// Whether `body` is known to be no pipe and no hollow section: behind its two largest sides stands nothing but the wall
/// they are of (a plate, an angle, a tee), or another one with the open beside it ([`open_beside`]: an I or H section, a
/// channel). `false` too where it cannot be read.
pub(crate) fn has_no_wall_behind(body: &Body) -> bool {
    if body.is_mesh() {
        return false;
    }
    let edges = body.edge_faces_and_points();
    // (from a corner of the side in to its middle: near an edge the way in may run down the wall beside it)
    let open = |f: usize, reach: f64| -> Option<bool> {
        let p = edges.iter().find(|(faces, _)| faces.iter().any(|&g| g as usize == f))?.1.first().copied()?;
        let on = body.face_point_clear_of_edges(f, [p.x, p.y, p.z].into(), reach).ok().flatten()?;
        let normal = body.face_normal_at(f, on).ok().flatten()?;
        let (on, normal) = ([on.x, on.y, on.z], [normal.x, normal.y, normal.z]);
        // (from just outside: in at this side and out at the other)
        let start = vsub(on, vscale(normal, -0.05));
        let hits = body.face_hits_by_ray(start, vscale(normal, -1.0)).ok()?;
        match &hits[..] {
            [_, _] => Some(true),
            [_, out, into, _, ..] => open_beside(body, f, vsub(start, vscale(normal, 0.5 * (out.distance + into.distance)))),
            _ => Some(false),
        }
    };
    // (not at whole millimetres: as far in as the wall beside it is thick, the way in runs along that wall's own face)
    let alone = |f: usize| (0..8).all(|step| open(f, 0.93 * f64::from(1u32 << step)) == Some(true));
    let sides = two_largest(body);
    !sides.is_empty() && sides.into_iter().all(alone)
}

/// The outside diameter of a pipe: one of its largest faces is the outside of a cylinder that closes on
/// itself, with a wall thinner than it is wide. A bent plate and a round bar are none.
pub(crate) fn outside_diameter(body: &Body) -> Option<f64> {
    let mut faces: Vec<(f64, usize)> = (0..body.face_count()).map(|f| (body.face_area(f).ok().flatten().unwrap_or(0.0), f)).collect();
    faces.sort_by(|a, b| b.0.total_cmp(&a.0));
    let edges = body.edge_faces_and_points();
    // (an outside in two halves: the bore is the largest)
    faces.into_iter().take(3).find_map(|(_, f)| {
        let outside = solidcraft_kernel::exact_cylinder_face(body, f).filter(|face| !face.internal)?;
        let p = edges.iter().find(|(faces, _)| faces.iter().any(|&g| g as usize == f))?.1.first()?;
        let p = [p.x, p.y, p.z];
        let across = 2.0 * outside.radius;
        (closes_round(body, f, p) && wall(body, f, p)? < across - MIN_DIMENSION_MM).then_some(across)
    })
}
