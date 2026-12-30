//! A fillet's foot edge that stands on several parts beside each other (B14-5: a web over two plates was
//! welded on the plate nearest the click, the rest left bare and not told). Parts flush side by side under
//! it are one part to the weld ([`as_one`]). Past a slit no wider than a gap a fillet bridges, the next
//! part is a joint of its own ([`under`]); a part a step lower is a joint across a gap ([`over_gaps`]).

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp};

use super::{
    BuiltWeld, GAP_SLACK, OFF_JOINT, PICK_SNAP, Picked, TOUCH, WeldNotice, arr, build_weld, cross, crossing, dot, face_as_faces, face_at,
    fillet_joints, find_joints, holds, merged, on_face, picked, picked_as_saved, row_of, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletNotice, FilletPick};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, max_gap};

/// The cosine from which two faces look the same way.
pub(super) const SAME_WAY: f64 = 0.999;
/// How many unions of parts are kept ([`united`]).
const UNIONS_KEPT: usize = 16;

/// The fillet `s` with two of its parts, flush side by side under it, made one: the settings with their
/// picks on the one part, called by the first one's name; the two parts' places; the one part. `None`
/// where no two parts lie so. A third part beside them is found by asking again with the two made one.
///
/// Two faces picked name their own joint alone (all found joints welded: a weld each side of the seam), so
/// a part picked is not joined to one that is not, but for all around, which runs over both anyway.
pub(super) fn as_one(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(WeldSettings, [usize; 2], Body)> {
    if s.weld_type != "fillet" || s.path.is_some() || s.stretch.is_some() || parts.len() < 3 {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let ([a, b], across) = flush_pair(s, &line, parts)?;
    let one = united(parts[a].1, parts[b].1)?;
    // (their tops one face: a hair apart they stay two, and the seam would still end the bead)
    if !on_one_face(&one, across) {
        return None;
    }
    let asked = onto(s, &[parts[a], parts[b]], &one)?;
    Some((asked, [a, b], one))
}

/// A pick on the part made of `made` and called by the first one's name ([`as_one`]), back on the one of them
/// it lies on.
pub(super) fn back(mut pick: WeldPick, parts: &[(&str, &Body)], made: &[usize]) -> WeldPick {
    if made.first().is_some_and(|&i| pick.body.as_deref() == Some(parts[i].0))
        && let Some(q) = pick.face
    {
        let near = made.iter().filter_map(|&i| parts[i].1.nearest_face(Vec3::from(q)).map(|(d, f)| (d, i, f)));
        if let Some((_, i, f)) = near.min_by(|x, y| x.0.total_cmp(&y.0)) {
            pick.body = Some(parts[i].0.to_owned());
            pick.index = Some(f);
            pick.name = None;
        }
    }
    pick
}

/// The face or edge of `one` that `pick` on `from`, a part made one with another, lies on now.
pub(super) fn place_on(pick: &WeldPick, from: &Body, one: &Body) -> Option<usize> {
    if let Some(q) = pick.edge {
        return one.nearest_edge(Vec3::from(q), TOUCH).ok().flatten().filter(|(_, d)| *d <= TOUCH).map(|(e, _)| e);
    }
    let (q, n) = on_face(from, pick.index?, pick.face?, PICK_SNAP)?;
    let near = one.faces_within(Vec3::from(q), TOUCH).ok()?;
    near.into_iter().map(|(f, _)| f).find(|&f| on_face(one, f, q, TOUCH).is_some_and(|(_, m)| dot(n, m) > SAME_WAY))
}

/// An edge a fillet may run along, read as points, with its part.
type Foot = (usize, Vec<[f64; 3]>);

/// The parts a fillet is laid on, with the butt and edge welds beside it ([`WeldSettings::over`]) that lie
/// flush in them made one with them (B42-1, B32-12): to the fillet a plate welded flush is one plate.
pub(super) struct Filled {
    /// The fillet, its picks on those parts.
    pub(super) asked: WeldSettings,
    bodies: Vec<Body>,
    /// For each part, the place of the one it is part of now: its own for most.
    into: Vec<usize>,
}

impl Filled {
    /// `parts`, as they were asked about, as they are with the welds.
    pub(super) fn parts<'a>(&'a self, parts: &[(&'a str, &Body)]) -> Vec<(&'a str, &'a Body)> {
        let whole = parts.iter().zip(&self.bodies).enumerate().filter(|(i, _)| self.into[*i] == *i);
        whole.map(|(_, (&(name, _), body))| (name, body)).collect()
    }

    /// A pick on one of [`Filled::parts`], back on the part of `parts` it lies on.
    pub(super) fn back(&self, pick: WeldPick, parts: &[(&str, &Body)]) -> WeldPick {
        let Some(host) = parts.iter().position(|(name, _)| pick.body.as_deref() == Some(*name)) else { return pick };
        if self.bodies[host].same(parts[host].1) {
            return pick;
        }
        let made: Vec<usize> = std::iter::once(host).chain((0..parts.len()).filter(|&i| i != host && self.into[i] == host)).collect();
        back(pick, parts, &made)
    }
}

/// The parts of the fillet `s` with the welds beside it ([`Filled`]); `None` where none of them carries an
/// edge the fillet runs along on, or a part's face under it. One standing proud or lying low is left out: the
/// fillet stops at it.
///
/// A weld goes with the first of its two parts that the fillet meets, so two fillets, one on each plate, do
/// not both run over it. The other plate joins them as [`as_one`] says, or here where the fillet runs along
/// its edge as well.
pub(super) fn filled(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Filled> {
    if s.over.is_empty() || s.weld_type != "fillet" || s.path.is_some() || s.stretch.is_some() {
        return None;
    }
    let feet = feet(s, parts);
    let mut all = Filled { asked: s.clone(), bodies: parts.iter().map(|&(_, b)| b.clone()).collect(), into: (0..parts.len()).collect() };
    all.asked.over.clear();
    let mut any = false;
    for seam in &s.over {
        let own = joined_by(seam, parts);
        let near = |(part, foot): &Foot| own.contains(part) || own.iter().all(|&i| is_near(parts[i].1, foot));
        if own.is_empty() || !feet.iter().any(near) {
            continue;
        }
        for bead in seam_beads(seam, parts, &own) {
            let mut on: Vec<usize> = own.iter().map(|&i| all.into[i]).collect();
            on.dedup();
            let stands_on = |part: &usize| on.contains(&all.into[*part]);
            // the bead beside a part under the edge, which crosses their seam
            let under = on.iter().find_map(|&i| {
                let crossed = |(_, foot): &Foot| seam_under(&all.bodies[i], &bead, foot);
                let across = feet.iter().filter(|(part, _)| !stands_on(part)).find_map(crossed)?;
                united(&all.bodies[i], &bead).filter(|one| on_one_face(one, across)).map(|one| (i, one))
            });
            // or at the end of the edge, in the part that stands
            let stands = under.is_none();
            let found = under.or_else(|| {
                feet.iter().filter(|(part, foot)| stands_on(part) && ends_on(&bead, foot)).find_map(|(part, foot)| {
                    let i = all.into[*part];
                    united(&all.bodies[i], &bead).filter(|one| goes_on(one, foot)).map(|one| (i, one))
                })
            });
            let Some((host, one)) = found else { continue };
            let Some(asked) = onto(&all.asked, &[(parts[host].0, &all.bodies[host])], &one) else { continue };
            (all.asked, all.bodies[host], any) = (asked, one, true);
            for i in on.into_iter().filter(|&i| stands && i != host) {
                if !s.all_around && !feet.iter().any(|(part, _)| all.into[*part] == i) {
                    continue;
                }
                let Some(one) = united(&all.bodies[host], &all.bodies[i]) else { continue };
                let both = [host, i].map(|k| (parts[k].0, &all.bodies[k]));
                let Some(asked) = onto(&all.asked, &both, &one) else { continue };
                (all.asked, all.bodies[host]) = (asked, one);
                all.into.iter_mut().filter(|into| **into == i).for_each(|into| *into = host);
            }
        }
    }
    any.then_some(all)
}

/// The edges the fillet `s` may run along, each with its part: the edge picked, a picked face's edges; all
/// around, every edge of the part.
fn feet(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Foot> {
    let mut out = Vec::new();
    for p in picked(s, "line", parts).unwrap_or_default() {
        for (e, (faces, points)) in parts[p.part].1.edge_faces_and_points().into_iter().enumerate() {
            let runs = s.all_around || if p.edge { e == p.index } else { faces.contains(&(p.index as u32)) };
            if runs && points.len() >= 2 {
                out.push((p.part, points.into_iter().map(arr).collect()));
            }
        }
    }
    out
}

/// The parts the butt or edge weld `seam` joins, the first picked first.
fn joined_by(seam: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<usize> {
    let mut own = Vec::new();
    for pick in ["groove", "line"].into_iter().filter_map(|group| seam.picks.get(group)).flatten() {
        if let Some(i) = parts.iter().position(|(name, _)| pick.body.as_deref() == Some(*name))
            && !own.contains(&i)
        {
            own.push(i);
        }
    }
    own
}

/// The beads of the butt or edge weld `seam` on its parts `own`, each whole and not in the passes it is drawn
/// in; none where it does not build. The last ones are kept, as [`united`] keeps its unions.
fn seam_beads(seam: &WeldSettings, parts: &[(&str, &Body)], own: &[usize]) -> Vec<Body> {
    type Laid = (WeldSettings, Vec<Body>, Vec<Body>);
    thread_local!(static LAID: RefCell<Vec<Laid>> = const { RefCell::new(Vec::new()) });
    let same = |(of, on, _): &&Laid| of == seam && on.len() == own.len() && on.iter().zip(own).all(|(a, &i)| a.same_shape(parts[i].1));
    if let Some(beads) = LAID.with_borrow(|laid| laid.iter().find(same).map(|(_, _, beads)| beads.clone())) {
        return beads;
    }
    let whole = WeldSettings { passes_shown: true, passes: vec![1], ..seam.clone() };
    let built = build_weld(&whole, parts).or_else(|_| build_weld(seam, parts));
    let beads = built.map(|built| built.bodies).unwrap_or_default();
    LAID.with_borrow_mut(|laid| {
        laid.truncate(UNIONS_KEPT - 1);
        laid.insert(0, (seam.clone(), own.iter().map(|&i| parts[i].1.clone()).collect(), beads.clone()));
    });
    beads
}

/// Whether an end of the edge read as `foot` lies on `bead`.
fn ends_on(bead: &Body, foot: &[[f64; 3]]) -> bool {
    let ends = [foot.first(), foot.last()];
    ends.into_iter().flatten().any(|p| bead.nearest_face(Vec3::from(*p)).is_some_and(|(d, _)| d <= TOUCH))
}

/// Whether the straight edge read as `foot` runs on further on `one`, its part with a bead at its end: both its
/// faces go on over the bead.
fn goes_on(one: &Body, foot: &[[f64; 3]]) -> bool {
    let long = |[a, b]: [[f64; 3]; 2]| dot(vsub(b, a), vsub(b, a)).sqrt();
    let (Some(&a), Some(&b)) = (foot.first(), foot.last()) else { return false };
    let middle = vscale(vadd(a, b), 0.5);
    let Some((e, _)) = one.nearest_edge(Vec3::from(middle), TOUCH).ok().flatten().filter(|(_, d)| *d <= TOUCH) else { return false };
    let edge = one.edge_faces_and_points().into_iter().nth(e).and_then(|(_, points)| straight(&points));
    edge.is_some_and(|ends| [a, b].iter().all(|p| to_segment(*p, ends) <= TOUCH) && long(ends) > long([a, b]) + TOUCH)
}

/// Whether the two points of `across`, one on each side of a seam closed in `one`, lie on one face of it.
fn on_one_face(one: &Body, across: [[f64; 3]; 2]) -> bool {
    let [on, beyond] = across.map(|p| one.faces_within(Vec3::from(p), TOUCH).unwrap_or_default());
    on.iter().any(|(f, _)| beyond.iter().any(|(g, _)| g == f))
}

/// `s` with its picks on the parts `from` moved onto `one`, those parts made one, called by the first one's
/// name; `None` where one of them does not lie on it.
pub(super) fn onto(s: &WeldSettings, from: &[(&str, &Body)], one: &Body) -> Option<WeldSettings> {
    let mut asked = s.clone();
    for group in asked.picks.values_mut() {
        let mut faces: Vec<usize> = Vec::new();
        let mut kept: Vec<WeldPick> = Vec::with_capacity(group.len());
        for mut pick in std::mem::take(group) {
            let on = from.iter().find(|(name, _)| pick.point.is_none() && pick.body.as_deref() == Some(*name));
            let Some((_, part)) = on else {
                kept.push(pick);
                continue;
            };
            let index = place_on(&pick, part, one)?;
            if pick.edge.is_none() {
                // (both tops picked: one face now)
                if faces.contains(&index) {
                    continue;
                }
                faces.push(index);
            }
            pick.body = from.first().map(|(name, _)| (*name).to_owned());
            pick.index = Some(index);
            pick.name = None;
            kept.push(pick);
        }
        *group = kept;
    }
    Some(asked)
}

/// The union of `a` and `b`; `None` where the kernel makes none. The last ones are kept: a preview builds
/// the weld again at every change, and an open editor knows its parts by the bodies themselves.
pub(super) fn united(a: &Body, b: &Body) -> Option<Body> {
    type Union = (Body, Body, Body);
    thread_local!(static MADE: RefCell<Vec<Union>> = const { RefCell::new(Vec::new()) });
    if let Some(one) = MADE.with_borrow(|made| made.iter().find(|(x, y, _)| x.same(a) && y.same(b)).map(|(_, _, one)| one.clone())) {
        return Some(one);
    }
    let _span = solidcraft_profile::span("weld", "flush_parts_united");
    let one = solidcraft_kernel::boolean(a, b, BoolOp::Union).ok().flatten()?;
    MADE.with_borrow_mut(|made| {
        made.truncate(UNIONS_KEPT - 1);
        made.insert(0, (a.clone(), b.clone(), one.clone()));
    });
    Some(one)
}

/// Two parts flush side by side whose seam an edge the weld runs along crosses, and a point on each side of
/// the seam there.
fn flush_pair(s: &WeldSettings, line: &[Picked], parts: &[(&str, &Body)]) -> Option<([usize; 2], [[f64; 3]; 2])> {
    let named = |i: usize| line.iter().any(|p| p.part == i);
    for p in line {
        for (e, (faces, points)) in parts[p.part].1.edge_faces_and_points().into_iter().enumerate() {
            // the edge picked, a picked face's edges; all around, every edge of the part
            let runs = s.all_around || if p.edge { e == p.index } else { faces.contains(&(p.index as u32)) };
            if !runs || points.len() < 2 {
                continue;
            }
            let foot: Vec<[f64; 3]> = points.into_iter().map(arr).collect();
            let beside: Vec<usize> = (0..parts.len()).filter(|&i| i != p.part && is_near(parts[i].1, &foot)).collect();
            // (each part's edges there read once, not again for every other part beside it)
            let read: Vec<OnceCell<Vec<Rim>>> = beside.iter().map(|_| OnceCell::new()).collect();
            // (only of faces the edge stands on: a wall's upright end edge, level with the ends of the floor and of a gusset,
            // crosses the seam of those two, and made one of them their own joint was lost, W670)
            let rims_of = |k: usize| {
                read[k].get_or_init(|| {
                    let mut under = rims(parts[beside[k]].1, &foot);
                    // (nor under two walls picked with the plate they stand on, whose edge crosses the seam of their
                    // soles: the face picked lies flat on those, and no leg lies on it there, W674)
                    let picked_flat = |up: [f64; 3]| {
                        let normal = parts[p.part].1.face_plane_normal(p.index).ok().flatten();
                        !s.all_around && !p.edge && normal.is_some_and(|n| dot(n.value, up) < -SAME_WAY)
                    };
                    under.retain(|(up, _)| stands_on(parts[p.part].1, &faces, *up) && !picked_flat(*up));
                    under
                })
            };
            for (k, &a) in beside.iter().enumerate() {
                for (m, &b) in beside.iter().enumerate().skip(k + 1).filter(|&(_, &b)| s.all_around || named(a) == named(b)) {
                    if !rims_of(k).is_empty()
                        && let Some(across) = seam_between(rims_of(k), rims_of(m), &foot)
                    {
                        return Some(([a, b], across));
                    }
                }
            }
        }
    }
    None
}

/// Whether an edge between `faces` of `body` may stand on a flat face looking `up`: one of its own faces looks back at
/// that face, or is not flat.
fn stands_on(body: &Body, faces: &[u32], up: [f64; 3]) -> bool {
    faces.iter().any(|&f| {
        let normal = body.face_plane_normal(f as usize).ok().flatten();
        normal.is_none_or(|n| dot(n.value, up) < SAME_WAY - 1.0)
    })
}

/// Whether the box of `body` comes within the widest gap joints are looked for in of the box of `foot`.
pub(super) fn is_near(body: &Body, foot: &[[f64; 3]]) -> bool {
    let Ok(b) = body.exact_bounds() else { return false };
    let (lo, hi): ([f64; 3], [f64; 3]) = (b.min.into(), b.max.into());
    (0..3).all(|k| foot.iter().any(|p| p[k] <= hi[k] + DEFAULT_REACH_MM) && foot.iter().any(|p| p[k] >= lo[k] - DEFAULT_REACH_MM))
}

/// Where `foot`, points along an edge, crosses the seam between a flat face of `a` and one of `b` in the
/// same plane, looking the same way: a point on the plane a little to each side of the seam.
fn seam_under(a: &Body, b: &Body, foot: &[[f64; 3]]) -> Option<[[f64; 3]; 2]> {
    let rims_a = rims(a, foot);
    if rims_a.is_empty() {
        return None;
    }
    // (a crown cut off level under the part that stands on it: its flat ends at that part's foot)
    let ends_here = |(_, ends): &Rim| ends.iter().any(|p| foot.windows(2).any(|w| to_segment(*p, [w[0], w[1]]) <= TOUCH));
    let rims_b: Vec<Rim> = rims(b, foot).into_iter().filter(|rim| !ends_here(rim)).collect();
    seam_between(&rims_a, &rims_b, foot)
}

/// A straight edge of a flat face: the face's normal, and the edge's two ends.
type Rim = ([f64; 3], [[f64; 3]; 2]);

/// [`seam_under`] between two parts' edges as [`rims`] reads them.
fn seam_between(rims_a: &[Rim], rims_b: &[Rim], foot: &[[f64; 3]]) -> Option<[[f64; 3]; 2]> {
    for (n, [p, q]) in rims_a {
        let Some(u) = vunit(vsub(*q, *p)) else { continue };
        let over = cross(*n, u);
        for (m, other) in rims_b {
            // one line, both faces' edge
            let off = |x: &[f64; 3]| {
                let v = vsub(*x, *p);
                let r = vsub(v, vscale(u, dot(v, u)));
                dot(r, r).sqrt()
            };
            if dot(*n, *m) < SAME_WAY || other.iter().any(|x| off(x) > TOUCH) {
                continue;
            }
            let along = |x: [f64; 3]| dot(vsub(x, *p), u);
            let [s, e] = other.map(along);
            let (lo, hi) = (s.min(e).max(0.0), s.max(e).min(along(*q)));
            if hi - lo <= TOUCH {
                continue;
            }
            // (points on the seam itself say nothing of a side)
            let side = |x: [f64; 3]| dot(vsub(x, *p), over);
            let mut last: Option<[f64; 3]> = None;
            for &x in foot.iter().filter(|&&x| side(x).abs() > TOUCH) {
                if let Some(w) = last
                    && side(w) * side(x) < 0.0
                {
                    let at = along(vadd(w, vscale(vsub(x, w), side(w) / (side(w) - side(x)))));
                    if at >= lo - TOUCH && at <= hi + TOUCH {
                        let on = vadd(*p, vscale(u, at));
                        return Some([-2.0 * TOUCH, 2.0 * TOUCH].map(|k| vadd(on, vscale(over, k))));
                    }
                }
                last = Some(x);
            }
        }
    }
    None
}

/// The straight edges of the flat faces of `body` that all of `foot` lies near the plane of: each with its
/// face's normal, and its two ends.
fn rims(body: &Body, foot: &[[f64; 3]]) -> Vec<Rim> {
    let level: BTreeMap<u32, [f64; 3]> = (0..body.face_count())
        .filter(|&f| lies_level(body, f, foot))
        .filter_map(|f| Some((f as u32, body.face_plane_normal(f).ok().flatten()?.value)))
        .collect();
    if level.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (faces, points) in body.edge_faces_and_points() {
        let Some(ends) = straight(&points) else { continue };
        out.extend(faces.iter().filter_map(|f| level.get(f)).map(|n| (*n, ends)));
    }
    out
}

/// Whether face `f` of `body` is flat and every point of `foot` lies within the widest gap joints are
/// looked for in of its plane.
fn lies_level(body: &Body, f: usize, foot: &[[f64; 3]]) -> bool {
    let Some(plane) = body.planar_face(f) else { return false };
    let (o, x, y): ([f64; 3], [f64; 3], [f64; 3]) = (plane.origin.into(), plane.x.into(), plane.y.into());
    vunit(cross(x, y)).is_some_and(|n| foot.iter().all(|p| dot(vsub(*p, o), n).abs() <= DEFAULT_REACH_MM))
}

/// The two ends of an edge read as `points`, where it is straight.
pub(super) fn straight(points: &[Vec3]) -> Option<[[f64; 3]; 2]> {
    let ends = [arr(*points.first()?), arr(*points.last()?)];
    vunit(vsub(ends[1], ends[0]))?;
    points.iter().all(|p| to_segment(arr(*p), ends) <= TOUCH).then_some(ends)
}

/// A stretch of a foot edge over a flat face of another part.
struct Stretch {
    /// From where to where along the edge.
    along: [f64; 2],
    gap: f64,
    /// Another part lies between the edge and this one along some of it.
    covered: bool,
    /// The wall over the edge and the face under it, each picked beside the stretch's middle.
    pair: [Picked; 2],
}

/// The stretches of the straight foot edge `p` over other parts, all on the side of the joint `pair` the
/// click names, along the edge: that joint's, and on from it each way over the parts beside it, as long as
/// the next is no further along than a gap a fillet bridges (an edge over joists far apart keeps to the one
/// clicked). The clicked part's own face, cut in pieces by a groove or a split, is welded on every piece: the
/// run stops at the groove and starts again (B28-2). One lying wholly on nearer parts is left out. Empty for
/// the usual edge, over one whole face only.
fn stretches(parts: &[(&str, &Body)], p: &Picked, pair: [[f64; 3]; 2]) -> Vec<Stretch> {
    stretches_read(parts, p, pair).unwrap_or_default()
}

fn stretches_read(parts: &[(&str, &Body)], p: &Picked, pair: [[f64; 3]; 2]) -> Option<Vec<Stretch>> {
    let body = parts[p.part].1;
    let ends = straight(&body.edge_faces_and_points().get(p.index)?.1)?;
    let (_, wall, _) = face_at(parts, pair[0]).filter(|(part, ..)| *part == p.part)?;
    let (under, floor, up) = face_at(parts, pair[1])?;
    let level = |other: &Body| (0..other.face_count()).any(|f| lies_level(other, f, &ends));
    let beside: Vec<usize> = (0..parts.len()).filter(|&i| i != p.part && is_near(parts[i].1, &ends) && level(parts[i].1)).collect();
    let alone = beside.len() < 2;
    if alone && !in_pieces(parts[under].1, floor, up, &ends) {
        return None;
    }
    let way = vunit(vsub(ends[1], ends[0]))?;
    let place = |q: [f64; 3]| dot(vsub(q, ends[0]), way);
    let mut all: Vec<Stretch> = Vec::new();
    for i in beside {
        let other = parts[i].1;
        for joint in find_joints([body, other], DEFAULT_REACH_MM).ok()? {
            let [floor, rising] = joint.faces;
            let here = joint.kind == JointKind::InsideCorner && joint.arc.is_none() && joint.edge == (0, p.index);
            if !here || floor.part != 1 || (rising.part, rising.face) != (0, wall) || joint.gap.iter().any(|g| *g < -TOUCH) {
                continue;
            }
            let gap = joint.gap.into_iter().fold(0.0, f64::max);
            let middle = vscale(vadd(joint.path[0], joint.path[1]), 0.5);
            // (under a part the foot is sunk in: that part's joint, W525)
            if gap > TOUCH && (0..parts.len()).any(|k| k != i && k != p.part && holds(parts[k].1, middle)) {
                continue;
            }
            // a place on the wall and one on the floor beside the joint at `q`, and the floor's normal
            let read = |q: [f64; 3]| {
                let (on_wall, n) = on_face(body, wall, vadd(q, vscale(up, OFF_JOINT)), 2.0 * OFF_JOINT)?;
                let out = vunit(vsub(n, vscale(up, dot(n, up))))?;
                let (on_floor, m) = on_face(other, floor.face, vadd(q, vscale(out, OFF_JOINT)), gap + OFF_JOINT)?;
                Some((on_wall, on_floor, m))
            };
            // (where no third part stands: a rib against the wall there has its own faces read, and the joint picked
            // counts as a second one that nobody picked, W647)
            let named = |&(on_wall, on_floor, _): &([f64; 3], [f64; 3], [f64; 3])| {
                let on = |q: [f64; 3], part: usize, face: usize| face_at(parts, q).is_some_and(|(a, f, _)| (a, f) == (part, face));
                on(on_wall, p.part, wall) && on(on_floor, i, floor.face)
            };
            let Some(first) = read(middle) else { continue };
            let elsewhere = || {
                let places = [0.25, 0.75, 0.125, 0.375, 0.625, 0.875];
                places.into_iter().filter_map(|t| read(super::openings::between(joint.path, t))).find(named)
            };
            let (on_wall, on_floor, m) = if named(&first) { first } else { elsewhere().unwrap_or(first) };
            if dot(m, up) < SAME_WAY {
                continue;
            }
            let [s, e] = joint.path.map(place);
            let pair = [
                Picked { part: p.part, index: wall, at: Some(on_wall), edge: false },
                Picked { part: i, index: floor.face, at: Some(on_floor), edge: false },
            ];
            all.push(Stretch { along: [s.min(e), s.max(e)], gap, covered: false, pair });
        }
    }
    let click = place(p.at?);
    let off = |t: &Stretch| (t.along[0] - click).max(click - t.along[1]).max(0.0);
    let first = all.iter().min_by(|x, y| off(x).total_cmp(&off(y)).then(x.gap.total_cmp(&y.gap)))?;
    let (clicked, gap, mut run) = (first.pair[1].part, first.gap, first.along);
    // the clicked part's face in pieces, whatever lies between them; the floor of a groove is none of them
    let own = |t: &Stretch| clicked == under && t.pair[1].part == under;
    all.retain(|t| !own(t) || (t.gap - gap).abs() <= TOUCH);
    let reached = |t: &Stretch, run: [f64; 2]| own(t) || (t.along[0] <= run[1] + DEFAULT_REACH_MM && t.along[1] >= run[0] - DEFAULT_REACH_MM);
    // (each round takes in one more stretch at least, or is the last)
    for _ in 0..all.len() {
        run = all.iter().filter(|t| reached(t, run)).fold(run, |r, t| [r[0].min(t.along[0]), r[1].max(t.along[1])]);
    }
    all.retain(|t| reached(t, run));
    // how much of each lies on nearer parts
    let hidden: Vec<f64> = all
        .iter()
        .map(|t| {
            let nearer = merged(all.iter().filter(|o| o.gap + TOUCH < t.gap).map(|o| (o.along[0], o.along[1])).collect());
            crossing(&[t.along], &nearer).iter().map(|[a, b]| b - a).sum()
        })
        .collect();
    for (t, hidden) in all.iter_mut().zip(&hidden) {
        t.covered = *hidden > TOUCH;
    }
    let mut hidden = hidden.into_iter();
    all.retain(|t| hidden.next().is_some_and(|h| t.along[1] - t.along[0] - h > TOUCH));
    Some(all)
}

/// Whether another face of `body` lies in the plane of its flat face `floor`, whose normal is `up` and which
/// `foot` stands on: the pieces a groove or a split leaves of one face.
fn in_pieces(body: &Body, floor: usize, up: [f64; 3], foot: &[[f64; 3]]) -> bool {
    let alike =
        |f: usize| f != floor && lies_level(body, f, foot) && body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, up) > SAME_WAY);
    let level: Vec<usize> = (0..body.face_count()).filter(|&f| alike(f)).collect();
    !level.is_empty() && body.faces_flush_with(floor, &level).is_ok_and(|on| !on.is_empty())
}

/// The joints that touch along the foot edge `p` ([`stretches`]) beside the one `pair` it was clicked at; those
/// across a gap where all are one part's, its face cut in pieces under a foot standing off it (W569).
pub(super) fn under(parts: &[(&str, &Body)], p: &Picked, pair: [[f64; 3]; 2]) -> Vec<[[f64; 3]; 2]> {
    let all = stretches(parts, p, pair);
    let one_apart = all.iter().all(|t| t.gap > TOUCH && all.first().is_some_and(|first| first.pair[1].part == t.pair[1].part));
    let laid = all.into_iter().filter(|t| one_apart || t.gap <= TOUCH);
    laid.filter_map(|t| Some([t.pair[0].at?, t.pair[1].at?])).collect()
}

/// The joints across a gap along the foot edge `p` ([`stretches`]), each by its two faces.
/// shortcut: not one another part lies under some of; upgrade to a weld on the rest of its stretch when a
/// shim under part of a web asks for it (told until then, [`told`]).
pub(super) fn over_gaps(parts: &[(&str, &Body)], p: &Picked) -> Vec<[Picked; 2]> {
    let Some(pair) = clicked(parts, p) else { return Vec::new() };
    stretches(parts, p, pair).into_iter().filter(|t| t.gap > TOUCH && !t.covered).map(|t| t.pair).collect()
}

/// The stretches ([`stretches`]) of the foot edge of a flat wall at its joint `pair` (the wall's point first), where a
/// groove or a split right across the part under it cuts that part's face in pieces: the wall means each of them, as
/// its foot edge does (AlexanderMech, 22 Dec 2026: one click on a whole web over a slot in its plate, "Both stretches").
/// `None` where that face is whole.
fn over_pieces(parts: &[(&str, &Body)], pair: [[f64; 3]; 2]) -> Option<Vec<Stretch>> {
    let ((part, wall, _), (under, floor, up)) = (face_at(parts, pair[0])?, face_at(parts, pair[1])?);
    if part == under || !in_pieces(parts[under].1, floor, up, &pair[1..]) {
        return None;
    }
    let joints = find_joints([parts[part].1, parts[under].1], DEFAULT_REACH_MM).ok()?;
    let own = |j: &&FoundJoint| {
        let [on, rising] = j.faces;
        let here = j.kind == JointKind::InsideCorner && j.arc.is_none() && j.edge.0 == 0;
        here && (on.part, on.face, rising.face) == (1, floor, wall) && j.gap.iter().all(|gap| *gap >= -TOUCH)
    };
    let off = |j: &FoundJoint| to_segment(pair[0], j.path);
    let nearest = joints.iter().filter(own).min_by(|x, y| off(x).total_cmp(&off(y)))?;
    let foot = Picked { part, index: nearest.edge.1, at: Some(super::openings::between(nearest.path, 0.5)), edge: true };
    let mut all = stretches(parts, &foot, pair);
    all.retain(|t| t.pair[1].part == under);
    Some(all)
}

/// The pieces of the face under the wall at the joint `pair` ([`over_pieces`]), each picked beside the wall.
pub(super) fn pieces_under(parts: &[(&str, &Body)], pair: [[f64; 3]; 2]) -> Option<Vec<Picked>> {
    let all = over_pieces(parts, pair).filter(|all| all.len() > 1)?;
    Some(all.into_iter().map(|t| t.pair[1]).collect())
}

/// `line`, a fillet's one face clicked alone and put at its joint, with every piece of the face under it picked too.
pub(super) fn with_pieces(line: Vec<Picked>, parts: &[(&str, &Body)]) -> Vec<Picked> {
    let read = || {
        let (wall, pair) = match line[..] {
            [a, b] if !a.edge && !b.edge => (a, [a.at?, b.at?]),
            [p] if !p.edge => (p, face_as_faces(&p, p.at?, parts)?),
            _ => return None,
        };
        Some(std::iter::once(wall).chain(pieces_under(parts, pair)?).collect())
    };
    read().unwrap_or(line)
}

/// The joints of each of `sides`, round a foot and its wall first, on every piece of the face under it.
pub(super) fn on_each_piece<'a>(parts: &[(&str, &Body)], sides: impl IntoIterator<Item = &'a FilletPick>) -> Vec<FilletPick> {
    let under = |side: &FilletPick| if let FilletPick::Faces(pair) = side { over_pieces(parts, *pair).unwrap_or_default() } else { Vec::new() };
    sides.into_iter().flat_map(under).filter_map(|t| Some(FilletPick::Faces([t.pair[0].at?, t.pair[1].at?]))).collect()
}

/// The joint the edge `p` was clicked at, where another part stands there.
fn clicked(parts: &[(&str, &Body)], p: &Picked) -> Option<[[f64; 3]; 2]> {
    if !p.edge {
        return None;
    }
    match fillet_joints(std::slice::from_ref(p), parts).0.first() {
        Some(FilletPick::Faces(pair)) => Some(*pair),
        _ => None,
    }
}

/// Tells in `built` where the bead along a picked foot edge stops short of the parts under it: at a slit, or
/// at a part too far under the edge to be welded.
pub(super) fn told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    let stops = |n: &WeldNotice| matches!(n, WeldNotice::Fillet(FilletNotice::StopsAtGap { .. }));
    if s.all_around || row_of(s, 0.0, false).is_some() {
        return;
    }
    let Ok(line) = picked(s, "line", parts) else { return };
    // (each piece of the face under one edge told as a joint that stops at the slit: here they are one, W556)
    let piece = |n: &WeldNotice| matches!(n, WeldNotice::Fillet(FilletNotice::StopsAtGap { stretches: 1, .. }));
    let one = line.len() == 1 || picked_as_saved(s, "line", parts).is_ok_and(|saved| saved.len() == 1);
    if built.notices.iter().any(|n| stops(n) && !(one && piece(n))) {
        return;
    }
    let limit = max_gap(s, None);
    let bridged = |gap: f64| gap <= TOUCH || limit.is_none_or(|limit| gap <= limit.mm + GAP_SLACK);
    for (k, p) in line.iter().enumerate() {
        // (a wall clicked alone over a face in pieces: as by its foot edge)
        let all = if p.edge {
            let Some(pair) = clicked(parts, p) else { continue };
            stretches(parts, p, pair)
        } else if k == 0 && picked_as_saved(s, "line", parts).is_ok_and(|saved| saved.len() == 1) {
            let joints = fillet_joints(&line, parts).0;
            let Some(FilletPick::Faces(pair)) = joints.first() else { continue };
            over_pieces(parts, *pair).unwrap_or_default()
        } else {
            continue;
        };
        let laid: Vec<(f64, f64)> = all.iter().filter(|t| !t.covered && bridged(t.gap)).map(|t| (t.along[0], t.along[1])).collect();
        let short = laid.len() < all.len();
        let runs = merged(laid);
        let slit = runs.iter().zip(runs.iter().skip(1)).any(|(a, b)| b[0] - a[1] > TOUCH);
        if runs.len() > 1 {
            built.notices.retain(|n| !piece(n));
        }
        if !runs.is_empty() && (short || slit) && !built.notices.iter().any(stops) {
            let length = runs.iter().map(|[a, b]| b - a).sum();
            built.notices.push(WeldNotice::Fillet(FilletNotice::StopsAtGap { joint: k + 1, stretches: runs.len(), length }));
            // (its lengths are laid along one path over slits this narrow: the length it has)
            let one_path = !short
                && line.len() == 1
                && all.iter().all(|t| t.gap <= TOUCH)
                && runs.iter().zip(runs.iter().skip(1)).all(|(a, b)| b[0] - a[1] <= DEFAULT_REACH_MM);
            if let (true, Some(first), Some(last)) = (one_path, runs.first(), runs.last()) {
                let (whole, mut told) = (last[1] - first[0], false);
                for n in &mut built.notices {
                    if let WeldNotice::PathLength { length } = n {
                        (*length, told) = (whole, true);
                    }
                }
                if !told {
                    built.notices.push(WeldNotice::PathLength { length: whole });
                }
            }
        }
    }
}
