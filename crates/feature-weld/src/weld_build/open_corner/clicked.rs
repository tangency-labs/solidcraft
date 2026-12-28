//! One end of an open corner clicked, or that end's outer edge: the end of the other plate it goes with. Of
//! two plates with square-cut ends leaning less than square to each other the ends look at each other as a
//! groove's walls do, and were told as a butt weld (B33-U4).

use cad_geom::det::DetMath;
use solidcraft_kernel::Body;

use super::super::{NEIGHBOUR_REACH, SQUARE_FACE, distance_within, seam, to_segment, two_largest};
use super::{OFF_JOINT, P3, Picked, Side, TOUCH, beside, box_beyond, dot, normal, off, on_faces, other_corner, picked, sides, vadd, vscale, vsub};
use crate::weld::WeldSettings;
use crate::weld_joints::{DEFAULT_REACH_MM, max_gap};
use crate::weld_tolerance::FILLET_CORNER_DEGREES;

/// The two ends of an open corner, the one clicked first.
struct Ends {
    /// Each end as picked on its middle, level with the click.
    faces: [Picked; 2],
    /// The point of each end's outer edge there.
    outer: [P3; 2],
    /// How far apart the ends' inner edges stand.
    apart: f64,
}

/// The widest gap a fillet bridges as the Weld panel opens one.
pub(in crate::weld_build) fn bridged() -> f64 {
    max_gap(&WeldSettings::default(), None).map_or(DEFAULT_REACH_MM, |limit| limit.mm)
}

/// How wide the end with sides `of` and normal `n` is, across from its side `root`. `None` where it is not
/// cut square to the plate's sides along the joint: a bevel is a groove's.
fn width(of: &[Side], root: &Side, n: P3) -> Option<f64> {
    let along = || of.iter().filter(|x| dot(x.along, root.along).abs() > 1.0 - 1e-6);
    if along().any(|x| dot(x.normal, n).abs() > SQUARE_FACE) {
        return None;
    }
    let wide = along().map(|x| -dot(vsub(x.on, root.on), root.normal)).fold(0.0, f64::max);
    (wide > TOUCH).then_some(wide)
}

/// The open corner that face `end` of part `part`, clicked at `q`, is one end of: another plate's end beside
/// it, the two 60° to 120° apart as a corner joint's fillet has them, no farther than a fillet bridges.
fn ends(parts: &[(&str, &Body)], end: (usize, usize), q: P3) -> Option<Ends> {
    ends_within(parts, end, q, bridged())
}

/// [`ends`] no farther apart than `reach`.
fn ends_within(parts: &[(&str, &Body)], (part, end): (usize, usize), q: P3, reach: f64) -> Option<Ends> {
    let body = parts.get(part)?.1;
    let n = normal(body, end)?;
    if two_largest(body).contains(&end) {
        return None;
    }
    let [low, high] = FILLET_CORNER_DEGREES.map(|degrees| -degrees.to_radians().det_cos());
    let mine = sides(body, end);
    let mut best: Option<Ends> = None;
    for (o, (_, other)) in parts.iter().enumerate().filter(|&(o, (_, other))| o != part && !box_beyond(other, q, NEIGHBOUR_REACH)) {
        let large = two_largest(other);
        for k in (0..other.face_count()).filter(|k| !large.contains(k)) {
            let Some(m) = normal(other, k).filter(|&m| (low - 1e-6..=high + 1e-6).contains(&dot(n, m))) else { continue };
            let theirs = sides(other, k);
            for (a, b) in mine.iter().flat_map(|a| theirs.iter().map(move |b| (a, b))) {
                // each end stands in front of the other from there on
                if dot(b.normal, n) > -1e-6 || dot(a.normal, m) > -1e-6 {
                    continue;
                }
                let Some([lo, hi]) = beside(a, b) else { continue };
                let by = off(vsub(b.on, a.on), a.along);
                let apart = dot(by, by).sqrt();
                if apart > reach || best.as_ref().is_some_and(|e| e.apart <= apart) || dot(by, n) < -TOUCH || dot(by, m) > TOUCH {
                    continue;
                }
                let level = |on: P3, t: f64| vadd(on, vscale(a.along, t - dot(on, a.along)));
                if to_segment(q, [level(a.on, lo), level(a.on, hi)]) > NEIGHBOUR_REACH {
                    continue;
                }
                let Some((wide_a, wide_b)) = width(&mine, a, n).zip(width(&theirs, b, m)) else { continue };
                let inset = OFF_JOINT.min((hi - lo) / 2.0);
                let t = dot(q, a.along).max(lo + inset).min(hi - inset);
                let on = |side: &Side, by: f64| vadd(level(side.on, t), vscale(side.normal, -by));
                let (at_a, at_b) = (on(a, wide_a / 2.0), on(b, wide_b / 2.0));
                // (a plate's end, not the long side of a bar another one stands on)
                if !seam::wall_end(body, end, n, wide_a, at_a) || !seam::wall_end(other, k, m, wide_b, at_b) {
                    continue;
                }
                let pick = |part: usize, index: usize, at: P3| Picked { part, index, at: Some(at), edge: false };
                best = Some(Ends { faces: [pick(part, end, at_a), pick(o, k, at_b)], outer: [on(a, wide_a), on(b, wide_b)], apart });
            }
        }
    }
    best
}

/// Whether the face picked as `p` is one end of an open corner: the fillet between the two ends.
pub(in crate::weld_build) fn on_end(parts: &[(&str, &Body)], p: &Picked) -> bool {
    !p.edge && p.at.is_some_and(|q| ends(parts, (p.part, p.index), q).is_some())
}

/// The outer edges of the two ends of an open corner, for the edge picked as `p` that is one of them: the
/// edge weld that fills the corner, as on one folded part (W389).
pub(in crate::weld_build) fn outer_edges(parts: &[(&str, &Body)], p: &Picked) -> Option<[Picked; 2]> {
    let q = p.at.filter(|_| p.edge)?;
    let body = parts.get(p.part)?.1;
    let edges = body.edge_faces_and_points();
    let (faces, points) = edges.get(p.index)?;
    let (first, last) = (points.first()?, points.last()?);
    faces.iter().find_map(|&end| {
        let found = ends(parts, (p.part, end as usize), q)?;
        if to_segment(found.outer[0], [(*first).into(), (*last).into()]) > TOUCH {
            return None;
        }
        let part = found.faces[1].part;
        let (index, _) = parts.get(part)?.1.nearest_edge(found.outer[1].into(), TOUCH).ok().flatten()?;
        Some([Picked { at: Some(found.outer[0]), ..*p }, Picked { part, index, at: Some(found.outer[1]), edge: true }])
    })
}

/// An edge weld clicked on the outer edge of one end of an open corner, or of both, with both picked.
/// `None` for every other weld.
pub(in crate::weld_build) fn by_outer_edges(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if s.weld_type != "edge" {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let ([p] | [p, _]) = line[..] else { return None };
    let on = outer_edges(parts, &p)?;
    if line.get(1).is_some_and(|b| !b.edge || (b.part, b.index) != (on[1].part, on[1].index)) {
        return None;
    }
    let mut both = on_faces(s, on, parts);
    for pick in both.picks.get_mut("line").into_iter().flatten().filter(|pick| pick.point.is_none()) {
        pick.edge = pick.face.take();
    }
    Some(both)
}

/// A fillet clicked on an edge of an open corner whose plates stand apart, with the two faces of the corner that edge
/// is in picked: the plates' insides for an inner edge, or for the inner edges of both, the two ends for an outer
/// one. By the edge alone neither corner was told from the other, nor had one another side (TRIAGE 4). `None` for
/// every other weld, and where another part is as near as that plate: the edge is its joint's.
pub(in crate::weld_build) fn by_end_edges(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if s.weld_type != "fillet" {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let ([p] | [p, _]) = line[..] else { return None };
    let q = p.at.filter(|_| p.edge)?;
    let edges = parts.get(p.part)?.1.edge_faces_and_points();
    let (faces, points) = edges.get(p.index)?;
    let of_edge = |p: &Picked, face: usize| {
        let edges = parts[p.part].1.edge_faces_and_points();
        p.edge && edges.get(p.index).is_some_and(|(faces, _)| faces.iter().any(|&f| f as usize == face))
    };
    let apart = |&end: &u32| ends_within(parts, (p.part, end as usize), q, DEFAULT_REACH_MM).filter(|found| found.apart > TOUCH);
    let Ends { faces: [a, b], outer, apart } = faces.iter().find_map(apart)?;
    let as_near = |(i, (_, body)): (usize, &(&str, &Body))| i != a.part && i != b.part && distance_within(body, q, apart) <= apart;
    if parts.iter().enumerate().any(as_near) {
        return None;
    }
    // (nor where that plate runs on past its end beside the click, a tab through its slot over its own shoulders: the edge
    // is the joint with that side of it, the ends' corner lies further along, W750)
    let over = dot(vsub(q, b.at?), normal(parts[b.part].1, b.index)?);
    if distance_within(parts[b.part].1, q, over) < over - TOUCH {
        return None;
    }
    let [x, y] = other_corner([(a.part, a.index), (b.part, b.index)], q, parts, DEFAULT_REACH_MM)?;
    let on = if of_edge(&p, x.index) {
        if line.get(1).is_some_and(|o| o.part != b.part || !of_edge(o, b.index) || !of_edge(o, y.index)) {
            return None;
        }
        [x, y]
    } else {
        // (both outer edges: [`super::by_outer_picks`])
        if line.len() > 1 || to_segment(outer[0], [(*points.first()?).into(), (*points.last()?).into()]) > TOUCH {
            return None;
        }
        [a, b]
    };
    Some(on_faces(s, on, parts))
}

/// A fillet clicked on one end of an open corner, with both ends picked.
pub(in crate::weld_build) fn by_one_end(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if s.weld_type != "fillet" {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let [p] = line[..] else { return None };
    let found = ends(parts, (p.part, p.index), p.at.filter(|_| !p.edge)?)?;
    Some(on_faces(s, found.faces, parts))
}
