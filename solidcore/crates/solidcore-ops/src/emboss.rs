//! Where an emboss on a freeform face offsets it (#21347): the pieces of the face a box cut
//! leaves under the profiles, and whether one of them reaches a pole of its surface, where the
//! kernel never certifies an offset.

use solidcore::eval::SurfaceEval;
use solidcore_record::brep::{Brep, Loop};
use solidcore_record::Vec3;

use solidcore::query::api_queries::face_internal_point;

use crate::body::Body;
use crate::error::{Error, Result};
use crate::query::Query;
use crate::session::with_body;

/// The outline, on the sketch plane, of the box an emboss cuts its face down to: the bounds of
/// the profiles' `points`, widened by `reach`, the farthest any point of the emboss's slab lies
/// from the face. Counter-clockwise from the lowest corner; `None` for no points, a point or a
/// reach that is not finite, or a negative reach.
#[must_use]
pub fn patch_outline(points: &[[f64; 2]], reach: f64) -> Option<[[f64; 2]; 4]> {
    if !(reach.is_finite() && reach >= 0.0) || points.iter().flatten().any(|c| !c.is_finite()) {
        return None;
    }
    let (first, rest) = points.split_first()?;
    let (mut lo, mut hi) = (*first, *first);
    for p in rest {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    let (lo, hi) = (
        [lo[0] - reach, lo[1] - reach],
        [hi[0] + reach, hi[1] + reach],
    );
    Some([lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]])
}

/// Of the pieces of a face inside boxes from [`patch_outline`] on a sketch plane (`frame`: its
/// origin and unit axes x and y), each given by a point `inside` it, the `group` of pieces
/// joined edge to edge it belongs to and its `distance` from the pick, those an emboss raises:
/// under each box (within `tol`), the group nearest the pick. The pieces on the far side of a
/// closed body are left out. Indices into `inside`, ascending, each once; `None` where two
/// groups under a box are as near the pick, within `tol`.
#[must_use]
pub fn picked_pieces(
    frame: [[f64; 3]; 3],
    boxes: &[[[f64; 2]; 4]],
    inside: &[[f64; 3]],
    group: &[usize],
    distance: &[f64],
    tol: f64,
) -> Option<Vec<usize>> {
    let [origin, x, y] = frame;
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let group_distance = |g: usize| {
        (0..inside.len())
            .filter(|j| group.get(*j) == Some(&g))
            .filter_map(|j| distance.get(j).copied())
            .fold(f64::INFINITY, f64::min)
    };
    let mut out = Vec::new();
    for [lo, _, hi, _] in boxes {
        let mut under: Vec<(f64, usize)> = inside
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                let (u, v) = (dot(sub(**p, origin), x), dot(sub(**p, origin), y));
                (lo[0] - tol..=hi[0] + tol).contains(&u) && (lo[1] - tol..=hi[1] + tol).contains(&v)
            })
            .filter_map(|(i, _)| group.get(i).copied())
            .map(|g| (group_distance(g), g))
            .collect();
        under.sort_by(|a, b| a.0.total_cmp(&b.0));
        under.dedup_by_key(|(_, g)| *g);
        match under.as_slice() {
            [] => {}
            [(first, _), (second, _), ..] if second - first <= tol => return None,
            [(_, g), ..] => out.extend((0..inside.len()).filter(|j| group.get(*j) == Some(g))),
        }
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

/// The faces of `cut`, a cut of `body`, that are pieces of `body`'s face `face`: those of its
/// kind of surface with a point inside them on it, within the two bodies' tolerance, each with
/// that point.
///
/// # Errors
/// [`Error::Argument`] for a face `body` does not have; the record conversion's refusals and the
/// kernel's, finding a point inside a face of `cut`.
pub fn pieces_of(body: &Brep, face: usize, cut: &Brep) -> Result<Vec<(usize, [f64; 3])>> {
    let kind = std::mem::discriminant(&body.faces.get(face).ok_or(Error::Argument)?.surface);
    let alike: Vec<usize> = (0..cut.faces.len())
        .filter(|&f| {
            cut.faces
                .get(f)
                .is_some_and(|c| std::mem::discriminant(&c.surface) == kind)
        })
        .collect();
    let (cut_body, order) = Body::from_record(cut, true)?;
    let ids = alike
        .iter()
        .map(|&f| crate::order::face(&order, f))
        .collect::<Result<Vec<_>>>()?;
    let inside = with_body("emboss pieces", &cut_body, |k, b| {
        ids.iter()
            .map(|&f| face_internal_point(k, b, f).map(|p| [p.x, p.y, p.z]))
            .collect::<solidcore::Result<Vec<_>>>()
            .map(Ok::<_, Error>)
    })??;
    let query = Query::new(body);
    let accept = body.tolerance.max(cut.tolerance);
    Ok(alike
        .into_iter()
        .zip(inside)
        .filter(|(_, [x, y, z])| query.face_contains(face, Vec3::new(*x, *y, *z), accept))
        .collect())
}

/// For each of `faces` of `record`, the group of them it is joined to edge to edge: the first
/// of `faces` in its group.
#[must_use]
pub fn joined_groups(record: &Brep, faces: &[usize]) -> Vec<usize> {
    let mut group: Vec<usize> = (0..faces.len()).collect();
    let mut changed = true;
    while changed {
        changed = false;
        for edge in &record.edges {
            let on: Vec<usize> = edge
                .uses
                .iter()
                .filter_map(|u| faces.iter().position(|&f| f == u.face as usize))
                .collect();
            let Some(least) = on.iter().filter_map(|&i| group.get(i).copied()).min() else {
                continue;
            };
            for &i in &on {
                if let Some(g) = group.get_mut(i) {
                    if *g != least {
                        *g = least;
                        changed = true;
                    }
                }
            }
        }
    }
    group
}

/// Whether any of `faces` of `record` has a vertex at a pole of its surface, within the
/// vertex's tolerance. Only a pole at a vertex is found (a revolved face carries its pole as
/// one); a pole inside a face is not.
///
/// # Errors
/// [`Error::Argument`] for a face the record does not have; [`Error::Unsupported`] for a
/// surface the kernel cannot evaluate there.
pub fn reaches_pole(record: &Brep, faces: &[usize]) -> Result<bool> {
    let query = Query::new(record);
    for &f in faces {
        let face = record.faces.get(f).ok_or(Error::Argument)?;
        let surface = solidcore_convert::surface(face.parameters())
            .map_err(|_| Error::Unsupported("an emboss face whose surface does not convert"))?;
        let eval = SurfaceEval::new(&surface)
            .map_err(|_| Error::Unsupported("an emboss face whose surface cannot be evaluated"))?;
        let mut vertices = Vec::new();
        for l in &face.loops {
            match l {
                Loop::Edges { edges } => {
                    for e in edges {
                        let edge = record.edges.get(e.edge as usize).ok_or(Error::Argument)?;
                        vertices.extend(edge.vertices);
                    }
                }
                Loop::Vertex { vertex } => vertices.push(*vertex),
            }
        }
        for v in vertices {
            let vertex = record.vertices.get(v as usize).ok_or(Error::Argument)?;
            let [x, y, z] = vertex.point;
            let reach = vertex.tolerance.max(record.tolerance);
            let uv = query
                .face_uv(f, Vec3::new(x, y, z), reach)
                .ok_or(Error::Unsupported(
                    "an emboss face whose vertex has no parameters on it",
                ))?;
            let pole = eval
                .pole_within(uv, reach)
                .map_err(|_| Error::Unsupported("an emboss face whose pole test fails"))?;
            if pole.iter().any(|p| *p) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::{patch_outline, picked_pieces};

    #[test]
    fn under_each_box_the_piece_nearest_the_pick_is_kept() {
        let (o, x, y) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let boxes = [
            [[-2.0, -2.0], [2.0, -2.0], [2.0, 2.0], [-2.0, 2.0]],
            [[8.0, -2.0], [12.0, -2.0], [12.0, 2.0], [8.0, 2.0]],
        ];
        let inside = [
            [0.0, 0.0, 5.0],
            [0.0, 0.0, -5.0],
            [10.0, 0.0, -5.0],
            [30.0, 0.0, 5.0],
            [1.0, 1.0, 5.0],
        ];
        let group = [0, 1, 2, 3, 0];
        let frame = [o, x, y];
        let above = [4.0, 14.0, 14.0, 4.0, 4.0];
        let below = [14.0, 4.0, 4.0, 14.0, 14.0];
        assert_eq!(
            picked_pieces(frame, &boxes, &inside, &group, &above, 1e-6),
            Some(vec![0, 2, 4])
        );
        assert_eq!(
            picked_pieces(frame, &boxes, &inside, &group, &below, 1e-6),
            Some(vec![1, 2])
        );
        let level = [4.0, 4.0, 4.0, 4.0, 4.0];
        assert_eq!(
            picked_pieces(frame, &boxes, &inside, &group, &level, 1e-6),
            None
        );
    }

    #[test]
    fn the_outline_is_the_points_bounds_widened_by_the_reach() {
        let got = patch_outline(&[[-3.0, 8.0], [3.0, 12.0], [0.0, 10.0]], 1.5);
        assert_eq!(
            got,
            Some([[-4.5, 6.5], [4.5, 6.5], [4.5, 13.5], [-4.5, 13.5]])
        );
    }

    #[test]
    fn no_points_or_a_bad_reach_have_no_outline() {
        assert_eq!(patch_outline(&[], 1.0), None);
        assert_eq!(patch_outline(&[[0.0, 0.0]], -1.0), None);
        assert_eq!(patch_outline(&[[0.0, f64::NAN]], 1.0), None);
    }
}
