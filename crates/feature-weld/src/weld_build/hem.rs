//! A hem's leg welded to the sheet it is folded back on (#24180 B39-9, B39-10, B39-U8): the leg's end
//! stands on the sheet across the hem's gap, but on one part no joint is found there. A click on that
//! end, on its outer edge or on the sheet beside it is read at the leg's inner edge, where the joint
//! lies, before the part is cut in halves: cut halfway between the clicks, the plane ran through the
//! sheet, and tacks lay in the air behind the leg.

use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles::zone_tolerance;

use super::{DEFAULT_REACH_MM, Picked, SMOOTH_JOIN, arr, dot, picked, to_segment, vadd, vscale, vsub};
use crate::weld::WeldSettings;

type P3 = [f64; 3];
type Edges = [(Vec<u32>, Vec<Vec3>)];

/// The place on a hem's joint a pick at the leg's end names.
struct AtLeg {
    /// The leg's inner edge there, and its point nearest the click.
    edge: usize,
    at: P3,
    /// The two faces across the hem's gap, the leg's inside and the sheet's, in the part's order.
    gap: [usize; 2],
}

/// The joint of a hem of `body` that pick `p` names by an end or a side of the leg, or an edge of it:
/// that end's nearest edge whose other face, the leg's inside, lies on another face of the part
/// across a gap of at most `reach`. Both of those are larger than the end (walls standing beside
/// each other at a slit or a box corner have their narrow ends there). `None` where there is none.
fn at_leg(body: &Body, edges: &Edges, p: &Picked, reach: f64) -> Option<AtLeg> {
    let q = p.at?;
    let tol = zone_tolerance().ok()?;
    let area = |f: usize| body.face_area(f).ok().flatten().unwrap_or(0.0);
    let flat: Vec<(usize, P3, P3)> =
        (0..body.face_count()).filter_map(|f| Some((f, body.face_plane_normal(f).ok().flatten()?.value, arr(body.planar_face(f)?.origin)))).collect();
    let named: Vec<usize> = if p.edge { edges.get(p.index)?.0.iter().map(|&f| f as usize).collect() } else { vec![p.index] };
    let mut best: Option<(f64, f64, AtLeg)> = None;
    for &(end, ..) in flat.iter().filter(|(f, ..)| named.contains(f)) {
        let small = area(end);
        for (edge, (faces, points)) in edges.iter().enumerate().filter(|(_, (fs, _))| fs.contains(&(end as u32))) {
            let (Some(a), Some(b)) = (points.first().map(|v| arr(*v)), points.last().map(|v| arr(*v))) else { continue };
            let middle = vscale(vadd(a, b), 0.5);
            for &(inside, n, _) in flat.iter().filter(|(f, ..)| *f != end && faces.contains(&(*f as u32))) {
                if area(inside) <= small {
                    continue;
                }
                for &(sheet, m, on) in flat.iter().filter(|(_, m, _)| dot(n, *m) < -SMOOTH_JOIN) {
                    let gap = dot(vsub(on, middle), m) / dot(n, m);
                    if gap <= tol || gap > reach || area(sheet) <= small {
                        continue;
                    }
                    let off = to_segment(q, [a, b]);
                    if best.as_ref().is_some_and(|(o, g, _)| (*o, *g) <= (off, gap)) {
                        continue;
                    }
                    if body.point_lies_on_face(sheet, vadd(middle, vscale(n, gap)).into(), 1e-3).ok().flatten().is_some() {
                        let along = vsub(b, a);
                        let t = (dot(vsub(q, a), along) / dot(along, along)).clamp(0.0, 1.0);
                        best = Some((off, gap, AtLeg { edge, at: vadd(a, vscale(along, t)), gap: [inside.min(sheet), inside.max(sheet)] }));
                    }
                }
            }
        }
    }
    best.map(|(.., at)| at)
}

/// Fillet, tack or edge weld `s` with its picks at the end of a hem's leg moved onto the leg's inner
/// edge ([`at_leg`]), one pick an edge, and its picks on the sheet beside it taken out: that edge names
/// both. `None` where no pick names a hem's leg, or one lies off that hem.
pub(super) fn leg_picks(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if !matches!(s.weld_type.as_str(), "fillet" | "tack" | "edge") {
        return None;
    }
    let mut read = Vec::new();
    // (a start or a backing named on the sheet is no part of the joint, and stays as it is)
    for (group, picks) in s.picks.iter().filter(|(group, _)| ["line", "area", "groove"].contains(&group.as_str())) {
        let places = picks.iter().enumerate().filter(|(_, p)| p.point.is_none()).map(|(i, _)| i);
        read.extend(places.zip(picked(s, group, parts).ok()?).map(|(i, p)| (group, i, p)));
    }
    let part = read.first()?.2.part;
    if read.iter().any(|(_, _, p)| p.part != part) {
        return None;
    }
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    let reach = crate::weld_joints::max_gap(s, None).map_or(DEFAULT_REACH_MM, |g| g.mm.max(DEFAULT_REACH_MM));
    let legs: Vec<Option<AtLeg>> = read.iter().map(|(_, _, p)| at_leg(body, &edges, p, reach)).collect();
    let gap = legs.iter().flatten().next()?.gap;
    // a pick that names no leg lies on this hem all the same: on one of its two faces, or beside one
    let beside = |f: usize| gap.contains(&f) || edges.iter().any(|(fs, _)| fs.contains(&(f as u32)) && gap.iter().any(|&g| fs.contains(&(g as u32))));
    let on_hem = |p: &Picked| if p.edge { edges.get(p.index).is_some_and(|(fs, _)| fs.iter().any(|&f| beside(f as usize))) } else { beside(p.index) };
    if read.iter().zip(&legs).any(|((_, _, p), leg)| leg.as_ref().map_or(!on_hem(p), |l| l.gap != gap)) {
        return None;
    }
    let mut moved = s.clone();
    let mut named = Vec::new();
    // (from the last, so the places of the others hold while one is taken out)
    for ((group, i, _), leg) in read.into_iter().zip(legs).rev() {
        let picks = moved.picks.get_mut(group)?;
        let Some(leg) = leg.filter(|l| !named.contains(&l.edge)) else {
            picks.remove(i);
            continue;
        };
        named.push(leg.edge);
        let pick = picks.get_mut(i)?;
        pick.edge = Some(leg.at);
        pick.face = None;
        pick.index = Some(leg.edge);
        pick.name = None;
        pick.from_edges = None;
    }
    Some(moved)
}
