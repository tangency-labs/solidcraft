//! Whether the seam a butt weld's picks name between two ends of one part (a folded box's corner, a
//! mitre between its returns, a rolled seam) is a square groove. Read between the part's two halves,
//! as other seams of one part are, a bend beside the end passed for a U's or a J's round face.

use std::collections::BTreeMap;

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, affine};

use super::{
    FaceSurface, GrooveSide, Picked, SMOOTH_JOIN, TOUCH, arrow_side, cross, distances, dot, end_across, face_surface, picked, plate, read_plate,
    relief_ends, seam, vsub, vunit,
};
use crate::weld::WeldSettings;

type P3 = [f64; 3];

/// Whether two picks of `s` or more, all on one part, name a square seam of it: its relief corner, or
/// two ends cut square that look at each other, across a slit or round a corner.
pub(super) fn between_picks(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if relief_ends(s, parts).is_some() {
        return true;
    }
    // (clicks on the walls' sides are read at the seam between them, as the weld is built)
    let at_seam = seam::seam_picks(s, parts);
    let Ok(groove) = picked(at_seam.as_ref().unwrap_or(s), "groove", parts) else { return false };
    let Some((a, rest)) = groove.split_first() else { return false };
    if rest.iter().any(|p| p.part != a.part) {
        return false;
    }
    let far = |p: &Picked| p.at.zip(a.at).map_or(f64::INFINITY, |(p, a)| dot(vsub(p, a), vsub(p, a)));
    let Some(b) = rest.iter().min_by(|x, y| far(x).total_cmp(&far(y))) else { return false };
    square(parts[a.part].1, a, b)
}

/// Whether one face picked is an end of a part cut square, with another across the slit from it.
pub(super) fn across_from_pick(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(groove) = picked(s, "groove", parts) else { return false };
    let [a] = groove[..] else { return false };
    let Some(at) = a.at.filter(|_| !a.edge) else { return false };
    let body = parts[a.part].1;
    end_across(body, a.index, at).is_some_and(|(index, at)| square(body, &a, &Picked { index, at: Some(at), ..a }))
}

/// The slit between the parts `pair` that the butt weld's picks `groove` name, its two ends cut square, where the parts touch
/// elsewhere, as the two halves of a folded tube do across from it: there [`read_plate`] reads no gap (W823). Each part's
/// arrow side and other side, its end the groove face of both, as [`super::square_gap_sides`] gives a gap's. With no side
/// clicked, the ends alone, the arrow side is the outside, as a rolled tube's (W832). `None` for any other joint, and where a
/// gap is read, but with `ends_alone` clicked and the bore read for the arrow side: the gap's reader takes the upper side of the
/// half clicked, which is the bore for one of the two (W853). `two_faced`: any square gap, for one bead with a face of its own
/// on each side, whose arrow side is to be the one a weld on that side alone has (W977).
pub(super) fn slit_sides(
    parts: &[(&str, &Body)],
    groove: &[Picked],
    pair: [usize; 2],
    ends_alone: bool,
    two_faced: bool,
) -> Option<[[Option<GrooveSide>; 2]; 2]> {
    let bodies = pair.map(|i| parts[i].1);
    let gap_read = read_plate(bodies[0], bodies[1]).is_some() || read_plate(bodies[1], bodies[0]).is_some();
    if gap_read && !ends_alone && !two_faced {
        return None;
    }
    // each part's outer face and its end, seen from the arrow side or from the other
    let seen_from = |other_side: bool| -> Option<[(usize, usize); 2]> {
        let own = |k: usize| plate(bodies[k], groove, pair[k], Vec::new(), bodies[1 - k], other_side).ok();
        let (sides, _) = arrow_side::settled(parts, groove, pair, [own(0)?, own(1)?], other_side, !two_faced);
        let one = |(outer, gap): &(Vec<usize>, Vec<usize>)| match (&outer[..], &gap[..]) {
            ([outer], [gap]) if outer != gap => Some((*outer, *gap)),
            _ => None,
        };
        Some([one(&sides[0])?, one(&sides[1])?])
    };
    let (near, far) = (seen_from(false)?, seen_from(true)?);
    let ways = [normal(bodies[0], near[0].1)?, normal(bodies[1], near[1].1)?];
    // cut square, and clear of the other part all over
    let open = |k: usize| {
        let (body, end) = (bodies[k], near[k].1);
        let edges = body.edge_faces_and_points();
        let points: Vec<Vec3> = edges.iter().filter(|(fs, _)| fs.contains(&(end as u32))).flat_map(|(_, ps)| ps.iter().copied()).collect();
        let Some(at) = points.first().map(|p| [p.x, p.y, p.z]) else { return false };
        near[k].0 != far[k].0
            && end == far[k].1
            && distances(bodies[1 - k], &points).iter().all(|d| *d > TOUCH)
            && End::of(body, &edges, end, ways[k], at).is_some_and(|end| end.square(body, true))
    };
    let facing = affine::distance_along([0.0; 3], ways[0], ways[1]) < -seam::FACING;
    if !(facing && open(0) && open(1)) {
        return None;
    }
    let clicked = |k: usize| {
        let mut named = groove.iter().filter(|p| p.part == pair[k]).flat_map(|p| arrow_side::faces_of(bodies[k], p));
        named.any(|f| f == near[k].0 || f == far[k].0)
    };
    // (from inside a closed section every way ends on its metal)
    let inside = |side: &[(usize, usize); 2]| (0..2).any(|k| looks_at_metal(bodies, k, side[k]));
    let turned = !clicked(0) && !clicked(1) && inside(&near) && !inside(&far);
    if gap_read && !turned && !two_faced {
        return None;
    }
    let [arrow, other] = if turned { [far, near] } else { [near, far] };
    Some([0, 1].map(|k| [arrow[k], other[k]].map(|(outer, end)| Some((outer, vec![end])))))
}

/// Whether straight out of the flat face `outer` of part `k` of `bodies`, at the middle of its edge with the face `end`, either
/// part stands.
fn looks_at_metal(bodies: [&Body; 2], k: usize, (outer, end): (usize, usize)) -> bool {
    let edges = bodies[k].edge_faces_and_points();
    let toe = edges.iter().position(|(fs, _)| [outer, end].iter().all(|&f| fs.contains(&(f as u32))));
    let at = toe.and_then(|edge| solidcraft_kernel::edge_middle(bodies[k], edge).ok().flatten());
    let Some((at, way)) = at.zip(normal(bodies[k], outer)) else { return false };
    let from = affine::parallelogram_point([at.x, at.y, at.z], way, [0.0; 3], TOUCH, 0.0);
    bodies.iter().any(|body| body.face_hits_by_ray(from, way).is_ok_and(|hits| !hits.is_empty()))
}

fn normal(body: &Body, face: usize) -> Option<P3> {
    body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

/// Whether `a` and `b` of `body` lie on two ends of its sheet cut square, or on one and on a wall's
/// side parallel to it (a closed corner).
fn square(body: &Body, a: &Picked, b: &Picked) -> bool {
    let (Some(pa), Some(pb)) = (a.at, b.at) else { return false };
    let edges = body.edge_faces_and_points();
    let faces = |p: &Picked| -> Vec<(usize, P3)> {
        let of: Vec<usize> =
            if p.edge { edges.get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect()) } else { vec![p.index] };
        of.into_iter().filter_map(|f| Some((f, normal(body, f)?))).collect()
    };
    let of_b = faces(b);
    faces(a).into_iter().any(|(fa, na)| {
        of_b.iter().any(|&(fb, nb)| {
            // each looks towards the other; two faces of one plane are no seam's
            if fa == fb || dot(na, nb) > SMOOTH_JOIN || dot(na, vsub(pb, pa)) < -TOUCH || dot(nb, vsub(pa, pb)) < -TOUCH {
                return false;
            }
            let parallel = dot(na, nb) < -SMOOTH_JOIN;
            // (`None`: a wall's side, no end)
            let ends = [(fa, na, pa), (fb, nb, pb)].map(|(f, n, at)| End::of(body, &edges, f, n, at).map(|end| end.square(body, parallel)));
            matches!(ends, [Some(true), Some(true)]) || (parallel && matches!(ends, [Some(true), None] | [None, Some(true)]))
        })
    })
}

/// A wall's end: its face, that face's outward normal, and the two faces beside it along its longest
/// edges, the sides of its sheet.
struct End {
    face: usize,
    normal: P3,
    sides: [usize; 2],
}

impl End {
    /// `None` where flat face `face` of `body`, picked at `at`, is no wall's end.
    fn of(body: &Body, edges: &[(Vec<u32>, Vec<solidcraft_kernel::api::Vec3>)], face: usize, normal: P3, at: P3) -> Option<Self> {
        let point = |v: &solidcraft_kernel::api::Vec3| [v.x, v.y, v.z];
        let apart = |p: P3, q: P3| dot(vsub(q, p), vsub(q, p)).sqrt();
        let own = || edges.iter().filter(move |(fs, _)| fs.contains(&(face as u32)));
        let mut beside: BTreeMap<usize, f64> = BTreeMap::new();
        let mut longest: Option<(f64, P3)> = None;
        for (fs, ps) in own() {
            let length: f64 = ps.windows(2).map(|w| apart(point(&w[0]), point(&w[1]))).sum();
            for &g in fs.iter().filter(|&&g| g as usize != face) {
                *beside.entry(g as usize).or_default() += length;
            }
            let chord = ps.first().zip(ps.last()).and_then(|(p, q)| vunit(vsub(point(q), point(p))));
            if let Some(way) = chord
                && longest.is_none_or(|(most, _)| length > most)
            {
                longest = Some((length, way));
            }
        }
        let across = vunit(cross(normal, longest?.1))?;
        let (lo, hi) = own()
            .flat_map(|(_, ps)| ps)
            .map(|v| dot(point(v), across))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
        if !seam::wall_end(body, face, normal, hi - lo, at) {
            return None;
        }
        let mut by_length: Vec<(usize, f64)> = beside.into_iter().collect();
        by_length.sort_by(|x, y| y.1.total_cmp(&x.1));
        let [(g, _), (h, _), ..] = by_length[..] else { return None };
        Some(Self { face, normal, sides: [g, h] })
    }

    /// Whether the end stands square to both sides of its sheet, as near as two faces are one smooth
    /// run ([`SMOOTH_JOIN`]): flat ones, a bend's end round its axis, or a rolled tube's round it
    /// (`parallel`: its slit cut straight through, its ends parallel, not on the tube's radius).
    fn square(&self, body: &Body, parallel: bool) -> bool {
        let level = (1.0 - SMOOTH_JOIN * SMOOTH_JOIN).sqrt();
        let n = self.normal;
        let [g, h] = self.sides.map(|f| face_surface(body, f));
        match (g, h) {
            (Some(FaceSurface::Plane { normal: g, .. }), Some(FaceSurface::Plane { normal: h, .. })) => {
                [g, h].iter().all(|m| dot([m.vec().x, m.vec().y, m.vec().z], n).abs() < level)
            }
            (Some(FaceSurface::Cylinder { origin: o, axis: d, radius: r }), Some(FaceSurface::Cylinder { origin: q, axis: e, .. })) => {
                let (o, q) = ([o.x, o.y, o.z], [q.x, q.y, q.z]);
                let (d, e) = ([d.vec().x, d.vec().y, d.vec().z], [e.vec().x, e.vec().y, e.vec().z]);
                // (a J's round face is on no axis with the sheet's side)
                let off = cross(vsub(q, o), d);
                if dot(d, e).abs() < SMOOTH_JOIN || dot(off, off) > TOUCH * TOUCH {
                    return false;
                }
                let on = normal_point(body, self.face);
                dot(d, n).abs() > SMOOTH_JOIN
                    || (dot(d, n).abs() < level && (parallel || on.is_some_and(|p| dot(vsub(o, p), n).abs() < level * r)))
            }
            _ => false,
        }
    }
}

/// A point on flat face `face`'s plane.
fn normal_point(body: &Body, face: usize) -> Option<P3> {
    match face_surface(body, face)? {
        FaceSurface::Plane { point, .. } => Some([point.x, point.y, point.z]),
        _ => None,
    }
}
