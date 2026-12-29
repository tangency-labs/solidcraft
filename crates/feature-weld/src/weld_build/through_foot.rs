//! The corner behind a part that lies on its foot (B19-16, B19-17, B19-19): a tube with its side wall or
//! its rounded corner on a plate, a half-round bar flat side down. A line through the part from the place
//! clicked comes out in the tube's bore, or on the same round side again; the way to the other side is
//! across the foot, to the foot's edge there. And that bar welded all around, its corners closed.

use solidcraft_kernel::{Body, FaceSurface, PointClass, face_surface, union_all};

use super::{
    BuiltWeld, FilletPick, OFF_JOINT, Result, TOUCH, WeldNotice, arr, bar_ends, box_beyond, cross, dot, face_at, fillet_faces, fillet_joints,
    fillet_size, foot_loop, in_order_of, joint_faces, lying_of, on_face, open_foot, picked, rings, row_of, run_length, side_joint, to_segment, vadd,
    vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};

type P3 = [f64; 3];
/// The part, the face and its normal at each of a joint's two points.
type On = [(usize, usize, P3); 2];

/// The places along the foot's near edge the way across it is looked for from.
const ACROSS_AT: [f64; 3] = [0.5, 0.25, 0.75];

/// The two points naming the joint at the far edge of the foot the joint `pair` on the faces `on` lies
/// beside. Only where a line through the part does not lead there: the side clicked is round, or the line
/// leaves it at a face that does not come down to that foot. `None` for any other joint, on a floor that
/// is not flat, and where another part fills the corner there.
pub(super) fn behind(pair: [P3; 2], on: On, parts: &[(&str, &Body)]) -> Option<[P3; 2]> {
    (0..2).find_map(|wall| {
        let ((part, side, n), (base, seat, m)) = (on[wall], on[1 - wall]);
        let body = parts[part].1;
        if part == base || parts[base].1.planar_face(seat).is_none() {
            return None;
        }
        let into = vunit(vsub(vscale(m, dot(n, m)), n))?;
        let edges = open_foot::level_edges(body, m, pair[1 - wall]);
        let straight = |e: &&open_foot::LevelEdge| e.1 == side && e.4.len() == 2;
        let near = edges.iter().filter(straight).min_by(|a, b| to_segment(pair[wall], a.2).total_cmp(&to_segment(pair[wall], b.2)))?;
        if dot(vunit(vsub(near.2[1], near.2[0]))?, into).abs() > 1e-6 {
            return None;
        }
        if body.planar_face(side).is_some() {
            let back = vscale(n, -1.0);
            let hits = body.face_hits_by_ray(vadd(pair[wall], vscale(back, 0.01)), back).ok()?;
            let out = hits.iter().find(|h| h.distance > 0.01)?.face;
            if edges.iter().any(|e| e.1 == out) {
                return None;
            }
        }
        // the first of the same foot's edges the way across it comes to
        let sideways = cross(m, into);
        let crossed = |from: P3| {
            let place = |p: P3| (dot(vsub(p, from), into), dot(vsub(p, from), sideways));
            let of = |e: &open_foot::LevelEdge| {
                let hit = |w: &[P3]| {
                    let ((s, a), (t, b)) = (place(w[0]), place(w[1]));
                    // (an edge along the way is no far side)
                    (a * b <= 0.0 && (a - b).abs() > 1e-9).then(|| s + (t - s) * a / (a - b)).filter(|t| *t > TOUCH)
                };
                e.4.windows(2).filter_map(hit).min_by(f64::total_cmp).map(|t| (t, e.1))
            };
            edges.iter().filter(|e| e.0 == near.0).filter_map(of).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(t, g)| (vadd(from, vscale(into, t)), g))
        };
        ACROSS_AT.into_iter().find_map(|t| {
            let (at, g) = crossed(vadd(near.2[0], vscale(vsub(near.2[1], near.2[0]), t)))?;
            let FilletPick::Faces([up, floor]) = side_joint(parts, part, g, at, m).or_else(|| rounded(parts, part, g, at, m))? else { return None };
            // (a wall a gusset stands against: that corner is no other side of this joint)
            let inner = vadd(floor, vscale(m, OFF_JOINT / 2.0));
            let filled = |b: &Body| !box_beyond(b, inner, 0.0) && matches!(b.classify_point(inner.into()), Ok(PointClass::Inside));
            if parts.iter().enumerate().any(|(i, (_, b))| i != part && i != base && filled(b)) {
                return None;
            }
            let mut far = [floor; 2];
            far[wall] = up;
            Some(far)
        })
    })
}

/// The joint at a foot's edge of part `part`, at `at` on it, where the side `g` that starts there is a
/// rounded corner lying on the floor of normal `m`: a point halfway round it, and the floor's under that.
/// [`side_joint`] finds none: the round starts out flat on the floor.
pub(super) fn rounded(parts: &[(&str, &Body)], part: usize, g: usize, at: P3, m: P3) -> Option<FilletPick> {
    let body = parts[part].1;
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, g) else { return None };
    let (o, a) = (arr(origin), arr(axis.vec()));
    let centre = vadd(o, vscale(a, dot(vsub(at, o), a)));
    let down = vsub(at, centre);
    if dot(a, m).abs() > 1e-6 || dot(down, m) > TOUCH - radius {
        return None;
    }
    let across = vunit(cross(a, m))?;
    [across, vscale(across, -1.0)].into_iter().find_map(|way| {
        let out = vunit(vsub(way, m))?;
        let (up, n) = on_face(body, g, vadd(centre, vscale(out, radius)), TOUCH)?;
        // (a bore's rounded corner looks at its axis)
        if dot(n, out) < 0.0 {
            return None;
        }
        let floor = vsub(up, vscale(m, dot(vsub(up, at), m)));
        face_at(parts, floor).filter(|(other, _, up)| *other != part && dot(*up, m) > 0.999)?;
        Some(FilletPick::Faces([up, floor]))
    })
}

/// Whether the fillet `s` goes all around a solid bar lying with a flat side on the floor (a half-round one), whichever of
/// its sides is clicked: the builder [`bar_closed`] mends lays it. Its round side meets its flat ends in arcs, up which the
/// curved builder, chosen by a click on that side, lays no corner: all four stayed open (W750).
/// shortcut: with blended toes or a penetration as before; upgrade when that bead takes them.
pub(super) fn round_bar_around(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if s.weld_type != "fillet" || !s.all_around || s.blend_toes || s.size.contains_key("s") {
        return false;
    }
    let Ok(line) = picked(s, "line", parts) else { return false };
    let [pick] = fillet_joints(&line, parts).0[..] else { return false };
    let Some(foot) = foot_loop(&pick, parts) else { return false };
    let body = parts[foot.part].1;
    let round: Vec<usize> = foot.edges.iter().map(|(side, _)| *side).filter(|&side| body.planar_face(side).is_none()).collect();
    let [one, two] = round[..] else { return false };
    // (both of one round side: not a half pipe's outside and its bore)
    let straight = foot.edges.len() == 4 && foot.edges.iter().all(|(_, points)| points.len() == 2);
    straight && crate::weld_surfacing::whole_face(body, one).contains(&two)
}

/// The weld `built` all around `around`, or where that is refused or comes out in several beads, the one
/// closed bead round a bar lying with a flat side on the floor: at some sizes the general builder leaves
/// the corners between a round side and the flat ends open (B19-19). `built` as it is for any other foot.
/// shortcut: hips at the corners, straight ones (exact for a flat face), as round a rod's ends; upgrade
/// with that builder's rounded corners once it makes them at every size.
pub(super) fn bar_closed(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    around: Option<&[FilletPick]>,
    built: Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let kept = match &built {
        Ok((b, _)) => {
            // (one body with a corner open is no ring: a2.5 on a bar of 30, W441)
            (b.bodies.len() < 2 && rings(&b.bodies))
                || b.notices
                    .iter()
                    .any(|n| matches!(n, WeldNotice::SizeReduced { .. } | WeldNotice::LegCapped { .. } | WeldNotice::PicksSkipped { .. }))
        }
        Err(_) => false,
    };
    let Some((bead, length)) = around.filter(|_| !kept).and_then(|around| round_bar(s, parts, around)) else { return built };
    let mut notices = built.map_or_else(|_| Vec::new(), |(b, _)| b.notices);
    if !notices.iter().any(|n| matches!(n, WeldNotice::PathLength { .. })) {
        notices.push(WeldNotice::PathLength { length });
    }
    Ok((BuiltWeld { bodies: vec![bead], notices }, None))
}

/// That bead, and how long its root is: `None` for a foot that is not such a bar's, a bead asked with more
/// than its size and one face, and where a side or an end does not take it.
fn round_bar(s: &WeldSettings, parts: &[(&str, &Body)], around: &[FilletPick]) -> Option<(Body, f64)> {
    let (face, second) = fillet_faces(s);
    if second.is_some() || s.blend_toes || s.size.contains_key("s") || row_of(s, 0.0, false).is_some() {
        return None;
    }
    let (first, size) = (around.first()?, fillet_size(s).ok()?);
    let foot = foot_loop(first, parts)?;
    let key = |pick: &FilletPick| {
        joint_faces(pick, parts).map(|(_, on)| {
            let mut key = on.map(|(part, face, _)| (part, face));
            key.sort_unstable();
            key
        })
    };
    // (one foot, with a corner on every side)
    if foot.edges.len() != 4 || !around.iter().all(|pick| foot.picks.iter().any(|own| key(own) == key(pick))) {
        return None;
    }
    let mut sides = Vec::new();
    for mut pick in foot.picks.iter().copied() {
        in_order_of(first, &mut pick, parts);
        sides.extend(lying_of(&pick, parts, size, (face, None)).map(|run| (pick, run)));
    }
    let [(pick, one), (_, two)] = &sides[..] else { return None };
    let ends = bar_ends(pick, parts, size, face, Some(one.toes));
    if ends.len() != 2 {
        return None;
    }
    let mut pieces = vec![one.prism()?, two.prism()?];
    pieces.extend(ends);
    let bead = union_all(&pieces.iter().collect::<Vec<_>>()).ok()?;
    let length = foot.edges.iter().map(|(_, points)| points.windows(2).map(|w| run_length([w[0], w[1]])).sum::<f64>()).sum();
    (bead.lumps().ok()?.len() == 1).then_some((bead, length))
}
