//! Edges that bound a groove's face or a plug weld's hole, told as a click on that face is: with no inside
//! corner there, any edge of one part was a fillet's, refused as "11.9 mm apart" (B21-U7, B24-U2, B46-U2).

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, FaceSurface, edge_circle};

use super::super::{bevels, boxes_beyond, face_surface, hole_wall, lies_over, nearest_point, open_corner, run_length};
use super::{DEFAULT_REACH_MM, NEIGHBOUR_REACH, P3, Picked, TOUCH, box_beyond, distance_within, dot, normal, two_largest, vadd, vscale, vsub};

/// The point of an edge, read at `points`, nearest `q`.
fn nearest_on(points: &[Vec3], q: P3) -> Option<P3> {
    let on = |a: P3, b: P3| {
        let run = vsub(b, a);
        let long = dot(run, run);
        let t = if long > 0.0 { (dot(vsub(q, a), run) / long).clamp(0.0, 1.0) } else { 0.0 };
        vadd(a, vscale(run, t))
    };
    let off = |p: &P3| dot(vsub(*p, q), vsub(*p, q));
    points
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(on((*a).into(), (*b).into())),
            _ => None,
        })
        .min_by(|x, y| off(x).total_cmp(&off(y)))
}

/// A cone: a round groove's bevel.
fn cone(body: &Body, face: usize) -> bool {
    matches!(face_surface(body, face), Some(FaceSurface::Cone { .. }))
}

/// Whether the edge picked as `p` bounds the bevel of a groove with a part beside it: a T joint's stem cut
/// from one side, a J, a pipe's end. A chamfer no higher than a fillet bridges stays the fillet's, and so
/// does an edge on the other part that ends one of the plate's sides, the corner behind the groove.
pub(in crate::weld_build) fn groove_edge(parts: &[(&str, &Body)], p: &Picked) -> bool {
    let Some(q) = p.at.filter(|_| p.edge) else { return false };
    let body = parts[p.part].1;
    let Some([f, g]) = body.topology().edge_face_pair(p.index) else { return false };
    let flat = bevels(body);
    let bevel = |f: usize| flat.contains(&f) || cone(body, f);
    [(f, g), (g, f)].into_iter().map(|(f, g)| (f as usize, g as usize)).filter(|&(f, _)| bevel(f)).any(|(wall, side)| {
        !two_largest(body).contains(&wall)
            && (0..parts.len())
                .filter(|&o| o != p.part && !box_beyond(parts[o].1, q, NEIGHBOUR_REACH))
                .any(|o| opens_to(parts, p.part, [wall, side], q, o).unwrap_or(false))
    })
}

/// Whether the bevel `wall` of part `part` opens to part `other`, read level with `q` on its edge with face
/// `side`.
fn opens_to(parts: &[(&str, &Body)], part: usize, [wall, side]: [usize; 2], q: P3, other: usize) -> Option<bool> {
    let (body, across) = (parts[part].1, parts[other].1);
    let edges = body.edge_faces_and_points();
    let has = |faces: &[u32], f: usize| faces.iter().any(|&g| g as usize == f);
    // where the face's edges run nearest the click, and how far the other part is from there
    let rims = |f: usize| -> Vec<(f64, P3)> {
        let on = edges.iter().filter(|(faces, _)| has(faces, f)).filter_map(|(_, points)| nearest_on(points, q));
        on.filter_map(|at| nearest_point(across, at).map(|(d, _)| (d, at))).collect()
    };
    let own = rims(wall);
    let &(far, toe) = own.iter().max_by(|x, y| x.0.total_cmp(&y.0))?;
    if far > NEIGHBOUR_REACH {
        return Some(false);
    }
    // (a J's or a U's flank reaches the root through its round)
    let round = cone(body, wall);
    let is_round = |f: usize| if round { matches!(face_surface(body, f), Some(FaceSurface::Torus { .. })) } else { body.planar_face(f).is_none() };
    let beside = edges.iter().filter(|(faces, _)| has(faces, wall)).flat_map(|(faces, _)| faces).map(|&f| f as usize);
    let near = beside.filter(|&f| f != wall && is_round(f)).flat_map(rims).chain(own.iter().copied()).map(|(d, _)| d).fold(f64::INFINITY, f64::min);
    if near > DEFAULT_REACH_MM {
        return Some(false);
    }
    let (_, to) = nearest_point(across, toe)?;
    let looks = if round { lies_over(parts, part, wall, toe, 0.0) } else { dot(normal(body, wall)?, vsub(to, toe)) > 0.05 * far };
    if !looks {
        return Some(false);
    }
    let corner = nearest_point(across, q)?.0 <= TOUCH
        && (two_largest(body).contains(&side) || (round && !cone(body, side) && body.planar_face(side).is_none()));
    if far > open_corner::bridged() && !corner {
        return Some(true);
    }
    // (two plates both cut are a groove however shallow)
    let flat = bevels(across);
    let mut cut = (0..across.face_count()).filter(|&f| flat.contains(&f) || cone(across, f));
    Some(cut.any(|f| across.closest_to_point(&[f], &[], to).ok().flatten().is_some_and(|c| c.distance <= TOUCH)))
}

/// Whether the edge picked as `p` is a rim of a part's flat round end that faces another part's, as wide, on one axis and
/// no farther off than a joint is looked for: two pipes, or a pipe and a reducer, end to end, whose butt weld is all that
/// joins them (W681). The rim of its bore too, where the other's bore is as wide and nothing else lies beside the click
/// (W826). An end that stands on a wider part, or on one with a narrower bore, keeps its fillet.
pub(in crate::weld_build) fn round_end(parts: &[(&str, &Body)], p: &Picked) -> bool {
    let body = parts[p.part].1;
    let Some(rim) = Some(p).filter(|p| p.edge && p.at.is_some()).and_then(|p| edge_circle(body, p.index)) else { return false };
    // the flat round end with the rim `edge` about `centre`: its outside's radius, and the way it looks
    let end = |body: &Body, edge: usize, centre: P3| -> Option<(f64, P3)> {
        let edges = body.edge_faces_and_points();
        edges.get(edge)?.0.iter().find_map(|f| {
            let n = normal(body, *f as usize)?;
            let face = *f;
            let of_face = || edges.iter().enumerate().filter(move |(_, (faces, _))| faces.contains(&face));
            let round = of_face().filter_map(|(e, _)| edge_circle(body, e)).filter(|c| run_length([c.center.into(), centre]) <= TOUCH);
            let outside = round.map(|c| c.radius).reduce(f64::max)?;
            let inside = |q: &Vec3| run_length([(*q).into(), centre]) <= outside + TOUCH;
            of_face().flat_map(|(_, (_, points))| points).all(inside).then_some((outside, n))
        })
    };
    let centre: P3 = rim.center.into();
    let Some((outside, n)) = end(body, p.index, centre) else { return false };
    let bore = outside - rim.radius > TOUCH;
    let others = parts.iter().enumerate().filter(|&(o, (_, other))| o != p.part && !boxes_beyond(body, other, DEFAULT_REACH_MM));
    others.map(|(o, (_, other))| (o, *other)).any(|(o, other)| {
        let meets = (0..other.edge_faces_and_points().len()).any(|e| {
            let Some(next) = edge_circle(other, e).filter(|next| (next.radius - rim.radius).abs() <= TOUCH) else { return false };
            let at: P3 = next.center.into();
            let gap = dot(vsub(at, centre), n);
            (-TOUCH..=DEFAULT_REACH_MM).contains(&gap)
                && run_length([at, vadd(centre, vscale(n, gap))]) <= TOUCH
                && end(other, e, at).is_some_and(|(wide, m)| (wide - outside).abs() <= TOUCH && dot(m, n) < -1.0 + 1e-6)
        });
        // (two collars on one pipe: their bores' rims are the corners on that pipe)
        let third = |(i, (_, part)): (usize, &(&str, &Body))| {
            i != p.part && i != o && p.at.is_some_and(|q| distance_within(part, q, DEFAULT_REACH_MM) <= DEFAULT_REACH_MM)
        };
        meets && !(bore && parts.iter().enumerate().any(third))
    })
}

/// Whether the edge picked as `p` is the rim of a hole over another part, clear of that part: the plug weld
/// a click on the hole's wall is. Not with something standing in the hole at the rim (a pipe through a
/// plate), whose fillet lies there.
pub(in crate::weld_build) fn plug_rim(parts: &[(&str, &Body)], p: &Picked) -> bool {
    let Some(q) = p.at.filter(|_| p.edge) else { return false };
    let body = parts[p.part].1;
    let Some([f, g]) = body.topology().edge_face_pair(p.index) else { return false };
    let out = |face: usize| body.face_normal_at(face, q.into()).ok().flatten().map(|n| [n.x, n.y, n.z]);
    let others = || (0..parts.len()).filter(|&o| o != p.part && !box_beyond(parts[o].1, q, NEIGHBOUR_REACH));
    [(f, g), (g, f)].into_iter().map(|(f, g)| (f as usize, g as usize)).any(|(wall, top)| {
        hole_wall(parts, p.part, wall, q)
            && out(wall).zip(out(top)).is_some_and(|(into, up)| {
                !others().any(|o| {
                    let stands =
                        nearest_point(parts[o].1, q).is_some_and(|(_, w)| dot(vsub(w, q), up).abs() <= TOUCH && dot(vsub(w, q), into) > TOUCH);
                    stands || distance_within(parts[o].1, q, NEIGHBOUR_REACH) <= TOUCH
                })
            })
    })
}
