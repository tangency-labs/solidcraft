//! The other corner of two plates that stand edge to edge (an open corner): behind the corner their sides
//! make lies the one their ends make, and the other way round. No line through a plate leads there
//! ([`super::far_side`]), and a fillet clicked on the plates' outer edges or faces means the ends' corner.

use solidcraft_kernel::{Body, PointClass};

use super::{FilletPick, OFF_JOINT, Picked, TOUCH, box_beyond, dot, joint_faces, on_face, vadd, vscale, vsub, vunit};

type P3 = [f64; 3];

/// A straight edge of a flat face: a point on it, its unit direction, its stretch along that, and the flat
/// face across it with its normal.
struct Side {
    on: P3,
    along: P3,
    span: [f64; 2],
    face: usize,
    normal: P3,
}

fn normal(body: &Body, face: usize) -> Option<P3> {
    body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

fn sides(body: &Body, face: usize) -> Vec<Side> {
    let edges = body.edge_faces_and_points();
    let side = |faces: &[u32], points: &[P3]| -> Option<Side> {
        let &[f, g] = faces else { return None };
        let across = match (f as usize == face, g as usize == face) {
            (true, false) => g as usize,
            (false, true) => f as usize,
            _ => return None,
        };
        let (on, end) = (*points.first()?, *points.last()?);
        let along = vunit(vsub(end, on))?;
        let straight = points.iter().all(|&p| {
            let by = off(vsub(p, on), along);
            dot(by, by) < 1e-10
        });
        straight.then_some(())?;
        Some(Side { on, along, span: [dot(on, along), dot(end, along)], face: across, normal: normal(body, across)? })
    };
    edges.iter().filter_map(|(faces, points)| side(faces, &points.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<P3>>())).collect()
}

/// `v` without its part along the unit `along`.
fn off(v: P3, along: P3) -> P3 {
    vsub(v, vscale(along, dot(v, along)))
}

/// The stretch two parallel edges run beside each other, along the first.
fn beside(a: &Side, b: &Side) -> Option<[f64; 2]> {
    if dot(a.along, b.along).abs() < 1.0 - 1e-6 {
        return None;
    }
    let ends = [b.on, vadd(b.on, vscale(b.along, b.span[1] - b.span[0]))].map(|p| dot(p, a.along));
    let (lo, hi) = (a.span[0].max(ends[0].min(ends[1])), a.span[1].min(ends[0].max(ends[1])));
    (hi - lo > 1e-6).then_some([lo, hi])
}

/// The other corner at the edges two flat faces of two parts stand beside each other with, no farther apart
/// than `reach`: the faces across those edges, each picked beside its edge near `click`. `None` where the
/// parts do not stand edge to edge there (one reaches past the other's end: a web, a closed corner), or
/// another part fills that corner.
fn other_corner(faces: [(usize, usize); 2], click: P3, parts: &[(&str, &Body)], reach: f64) -> Option<[Picked; 2]> {
    let [(pa, fa), (pb, fb)] = faces;
    if pa == pb {
        return None;
    }
    let (na, nb) = (normal(parts[pa].1, fa)?, normal(parts[pb].1, fb)?);
    // along an end face, away from the side it was read from
    let away = |end: P3, side: P3| vunit(vsub(vscale(end, dot(end, side)), side));
    let theirs = sides(parts[pb].1, fb);
    let mut best: Option<(f64, [Picked; 2])> = None;
    for a in sides(parts[pa].1, fa) {
        for b in &theirs {
            let Some([lo, hi]) = beside(&a, b) else { continue };
            let by = off(vsub(b.on, a.on), a.along);
            let apart = dot(by, by).sqrt();
            if apart > reach || best.is_some_and(|(nearest, _)| nearest <= apart) || dot(by, a.normal) < -TOUCH || dot(by, b.normal) > TOUCH {
                continue;
            }
            // the two faces across look at each other's: an inside corner between them
            let Some((way_a, way_b)) = away(a.normal, na).zip(away(b.normal, nb)) else { continue };
            if dot(way_b, a.normal) <= 1e-6 || dot(way_a, b.normal) <= 1e-6 {
                continue;
            }
            let inset = OFF_JOINT.min((hi - lo) / 2.0);
            let t = dot(click, a.along).max(lo + inset).min(hi - inset);
            let [at_a, at_b] = [a.on, b.on].map(|on| vadd(on, vscale(a.along, t - dot(on, a.along))));
            let on_a = on_face(parts[pa].1, a.face, vadd(at_a, vscale(way_a, OFF_JOINT)), TOUCH);
            let on_b = on_face(parts[pb].1, b.face, vadd(at_b, vscale(way_b, OFF_JOINT)), TOUCH);
            let Some(((p, _), (q, _))) = on_a.zip(on_b) else { continue };
            let inner = vscale(vadd(p, q), 0.5);
            let filled = |body: &Body| !box_beyond(body, inner, 0.0) && matches!(body.classify_point(inner.into()), Ok(PointClass::Inside));
            if parts.iter().enumerate().any(|(i, (_, body))| i != pa && i != pb && filled(body)) {
                continue;
            }
            let pick = |part: usize, index: usize, at: P3| Picked { part, index, at: Some(at), edge: false };
            best = Some((apart, [pick(pa, a.face, p), pick(pb, b.face, q)]));
        }
    }
    best.map(|(_, found)| found)
}

/// The other corner of the joint `pick` between two plates that touch edge to edge.
pub(super) fn behind(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<FilletPick> {
    let (pair, on) = joint_faces(pick, parts)?;
    let [a, b] = other_corner(on.map(|(part, face, _)| (part, face)), vscale(vadd(pair[0], pair[1]), 0.5), parts, TOUCH)?;
    Some(FilletPick::Faces([a.at?, b.at?]))
}
