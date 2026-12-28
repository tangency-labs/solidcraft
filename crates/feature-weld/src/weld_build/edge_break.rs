//! A fillet on a part whose foot edge is rounded or chamfered (B15-9, B45-1 to B45-3, B45-5, B45-6): it
//! was refused, laid inside the chamfer, or laid square with the notch hollow behind it and its side, ends
//! and legs ignored. The weld is built on the part as it is with its foot edges sharp ([`sharp`]), and the
//! notch under each stretch of bead is filled with weld as well ([`Sharp::filled`]). A chamfer itself
//! picked with the face it stands over: its notch alone, flush with the part's side (AlexanderMech, 22 Dec).
//! The breaks between two flat faces are read here, those round a boss or a post's corner in
//! [`super::broken_ring`].

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, PointClass, extrude_planar_regions, face_surface};

use super::beside::{SAME_WAY, place_on, straight};
use super::broken_ring::{Ring, rings};
use super::{BuiltWeld, OFF_JOINT, Picked, TOUCH, WeldNotice, arr, cross, dot, named, on_face, picked, vadd, vscale, vsub, vunit};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::DEFAULT_REACH_MM;

/// How many sharpened parts are kept ([`sharpened`]).
const KEPT: usize = 4;

/// Told where a chamfer's notch alone is filled.
const FLUSH: &str = "The bead fills the notch under the chamfer, flush with the part's side: the size set is not used. For a fillet of that size, pick the part's side instead of the chamfer.";
/// Told where the kernel makes no body of the notch.
const HOLLOW: &str = "The notch under the rounded or chamfered foot edge is not drawn filled.";

/// A foot edge rounded or chamfered along a line, straight or round an axis.
#[derive(Clone)]
pub(super) struct Notch {
    /// The round or the chamfer, and whether it is a chamfer.
    pub(super) face: usize,
    pub(super) flat: bool,
    pub(super) wall: usize,
    pub(super) foot: usize,
    /// The part's outside there: the wall's normal (round an axis, as `up` and `back`, where the line starts).
    pub(super) out: [f64; 3],
    /// The ends of the line the wall and the foot would meet in.
    pub(super) corner: [[f64; 3]; 2],
    /// From that line to where the wall begins, and to where the foot does.
    pub(super) up: [f64; 3],
    pub(super) back: [f64; 3],
    /// The line where it is not straight.
    pub(super) ring: Option<Ring>,
}

/// The fillet on one of its parts made sharp.
pub(super) struct Sharp {
    pub(super) asked: WeldSettings,
    part: usize,
    body: Body,
    /// Each notch and the weld metal that fills it.
    notches: Vec<(Notch, Body)>,
    flush: bool,
}

/// The fillet `s` on the first of its parts with a rounded or chamfered foot edge at the joint picked, that
/// part made sharp; `far`: at its other foot edges too (other side, both, all around). `None` where there
/// is none. A second such part is found by asking again.
pub(super) fn sharp(s: &WeldSettings, parts: &[(&str, &Body)], far: bool) -> Option<Sharp> {
    if s.weld_type != "fillet" || s.path.is_some() || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    named(&[&line]).into_iter().find_map(|part| sharp_part(s, &line, part, parts, far))
}

fn sharp_part(s: &WeldSettings, line: &[Picked], part: usize, parts: &[(&str, &Body)], far: bool) -> Option<Sharp> {
    let body = parts[part].1;
    let adjacency = body.edge_faces_and_points();
    let mut faces: BTreeSet<usize> = BTreeSet::new();
    for p in line.iter().filter(|p| p.part == part) {
        if p.edge {
            faces.extend(adjacency.get(p.index)?.0.iter().map(|&f| f as usize));
        } else {
            faces.insert(p.index);
        }
    }
    let all = notches(part, parts);
    let near = |n: &Notch| faces.contains(&n.face) || faces.contains(&n.wall);
    let mut feet: BTreeSet<usize> = all.iter().filter(|n| near(n)).map(|n| n.foot).collect();
    if far {
        // (the picked side's own foot edge may be sharp, the one behind it round)
        for (on, _) in adjacency.iter().filter(|(on, _)| on.iter().any(|&f| faces.contains(&(f as usize)))) {
            feet.extend(on.iter().map(|&f| f as usize));
        }
    }
    let kept: Vec<Notch> = all.iter().filter(|n| near(n) || (far && feet.contains(&n.foot))).cloned().collect();
    if kept.is_empty() {
        return None;
    }
    let own = |p: &Picked| p.part != part || (!p.edge && kept.iter().any(|n| n.flat && n.face == p.index));
    let flush = named(&[line]).len() == 2 && line.iter().all(|p| !p.edge && own(p));
    let (one, fills) = sharpened(body, &kept)?;

    let mut asked = s.clone();
    for (kind, group) in &mut asked.picks {
        let mut taken: Vec<usize> = Vec::new();
        let mut moved: Vec<WeldPick> = Vec::with_capacity(group.len());
        for mut pick in std::mem::take(group) {
            if pick.point.is_some() || pick.body.as_deref() != Some(parts[part].0) {
                moved.push(pick);
                continue;
            }
            let on = |n: &&Notch| match pick.index {
                Some(i) if pick.edge.is_some() => adjacency.get(i).is_some_and(|(on, _)| on.contains(&(n.face as u32))),
                i => i == Some(n.face),
            };
            let index = match kept.iter().find(on) {
                Some(notch) => notch.moved(&mut pick, &one),
                None => place_on(&pick, body, &one),
            };
            let Some(index) = index else {
                // (the end lengths start from is chosen afresh)
                if kind == "start" {
                    continue;
                }
                return None;
            };
            // (the side and its chamfer both picked: one face now)
            if pick.edge.is_none() {
                if taken.contains(&index) {
                    continue;
                }
                taken.push(index);
            }
            pick.index = Some(index);
            pick.name = None;
            moved.push(pick);
        }
        *group = moved;
    }
    if flush {
        // where the bead of that size would lie, the notch is filled: its sides, lengths and all around
        // are read as any fillet's
        let least = kept.iter().map(|n| length(n.up).min(length(n.back))).fold(f64::INFINITY, f64::min);
        for key in ["a", "z1", "z2", "s", "h", "h2"] {
            asked.size.remove(key);
        }
        asked.size.insert("z".to_owned(), least);
        (asked.size_by_leg, asked.different_halves, asked.blend_toes) = (true, false, false);
        (asked.face, asked.other_side) = ("flat".to_owned(), None);
    }
    Some(Sharp { asked, part, body: one, notches: kept.into_iter().zip(fills).collect(), flush })
}

impl Sharp {
    /// `parts` with the sharp part in its place.
    pub(super) fn parts<'a>(&'a self, parts: &[(&'a str, &'a Body)]) -> Vec<(&'a str, &'a Body)> {
        parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == self.part { &self.body } else { body })).collect()
    }

    /// `pick`, of anything on `parts`, on the sharp part where it lies on that one; `None` where the edge or
    /// face picked is gone there (the round itself).
    pub(super) fn target(&self, pick: &WeldPick, parts: &[(&str, &Body)]) -> Option<WeldPick> {
        let (name, body) = parts[self.part];
        let mut moved = pick.clone();
        if pick.point.is_none() && pick.body.as_deref() == Some(name) {
            (moved.index, moved.name) = (Some(place_on(pick, body, &self.body)?), None);
        }
        Some(moved)
    }

    /// A pick on the sharp part back on the part itself.
    pub(super) fn back(&self, mut pick: WeldPick, parts: &[(&str, &Body)]) -> WeldPick {
        let (name, body) = parts[self.part];
        if pick.body.as_deref() == Some(name) {
            // (a point over a notch lies off the part: the face the same way nearest it)
            let near = |q: [f64; 3]| {
                let (_, n) = on_face(&self.body, pick.index?, q, TOUCH)?;
                let faces = (0..body.face_count()).filter_map(|f| Some((f, on_face(body, f, q, DEFAULT_REACH_MM)?)));
                let same = faces.filter(|(_, (_, m))| dot(n, *m) > SAME_WAY).map(|(f, (v, _))| (length(vsub(v, q)), f, v));
                same.min_by(|x, y| x.0.total_cmp(&y.0))
            };
            if let Some((_, f, v)) = pick.face.and_then(near) {
                (pick.face, pick.index, pick.name) = (Some(v), Some(f), None);
            }
        }
        pick
    }

    /// The weld `built` on the sharp part with the notch under each stretch of its beads filled; the
    /// notches alone where the chamfer was picked.
    pub(super) fn filled(&self, mut built: BuiltWeld, parts: &[(&str, &Body)]) -> BuiltWeld {
        let mut bodies = if self.flush { Vec::new() } else { built.bodies.clone() };
        let mut hollow = false;
        for (notch, whole) in &self.notches {
            let run = notch.run();
            for [from, to] in notch.laid(&built.bodies) {
                let fill = if from <= TOUCH && to >= run - TOUCH {
                    Some(whole.clone())
                } else {
                    notch.fill(from, to, parts[self.part].1)
                };
                match fill {
                    Some(fill) => join(&mut bodies, fill),
                    None => hollow = true,
                }
            }
        }
        if self.flush {
            built.notices.push(WeldNotice::Curved(FLUSH.to_owned()));
        }
        if hollow {
            built.notices.push(WeldNotice::Curved(HOLLOW.to_owned()));
        }
        built.bodies = bodies;
        built
    }
}

/// `fill` made one with the first of `bodies` it lies against, else a body of its own.
fn join(bodies: &mut Vec<Body>, fill: Body) {
    let pieces = |b: &Body| b.lumps().map_or(1, |l| l.len());
    let near = |b: &Body| matches!((b.exact_bounds(), fill.exact_bounds()), (Ok(p), Ok(q)) if p.inflated(TOUCH).meets(&q));
    for body in bodies.iter_mut().filter(|b| near(b)) {
        if let Ok(Some(one)) = solidcraft_kernel::boolean(body, &fill, BoolOp::Union)
            && pieces(&one) <= pieces(body)
        {
            *body = one;
            return;
        }
    }
    bodies.push(fill);
}

impl Notch {
    /// How long the line is.
    fn run(&self) -> f64 {
        self.ring.as_ref().map_or_else(|| length(vsub(self.corner[1], self.corner[0])), Ring::run)
    }

    /// The point `t` along the line.
    fn at(&self, t: f64) -> [f64; 3] {
        let [a, b] = self.corner;
        self.ring.as_ref().map_or_else(|| vadd(a, vscale(vsub(b, a), t / self.run())), |ring| ring.at(t))
    }

    /// `v`, a direction where the line starts, `t` along it.
    fn turned(&self, v: [f64; 3], t: f64) -> [f64; 3] {
        self.ring.as_ref().map_or(v, |ring| ring.turned(v, t))
    }

    /// How far along the line `q` lies, and how far off it.
    fn place(&self, q: [f64; 3]) -> Option<(f64, f64)> {
        if let Some(ring) = &self.ring {
            return ring.place(q);
        }
        let [a, b] = self.corner;
        let (way, v) = (vunit(vsub(b, a))?, vsub(q, a));
        let t = dot(v, way);
        Some((t, length(vsub(v, vscale(way, t)))))
    }

    /// From where to where along the line the edge read as `points` runs; `None` where it leaves it.
    fn covered(&self, points: &[Vec3]) -> Option<[f64; 2]> {
        let (mut last, mut from, mut to) = (None::<f64>, f64::INFINITY, f64::NEG_INFINITY);
        for p in points {
            let (mut t, _) = self.place(arr(*p)).filter(|(_, off)| *off <= TOUCH)?;
            // (past where a ring starts it is read on, not from the start again)
            if let (Some(ring), Some(last)) = (&self.ring, last) {
                t += ring.round() * ((last - t) / ring.round()).round();
            }
            last = Some(t);
            (from, to) = (from.min(t), to.max(t));
        }
        let Some(ring) = self.ring.as_ref().filter(|ring| ring.closed()) else { return Some([from.max(0.0), to.min(self.run())]) };
        let start = from.rem_euclid(ring.round());
        Some([start, start + (to - from)])
    }

    /// `pick`, on the round or the chamfer or on an edge of it, moved onto the sharp part `one`: an edge
    /// onto the sharp edge, the face onto the wall over it. The edge or face it is on there.
    fn moved(&self, pick: &mut WeldPick, one: &Body) -> Option<usize> {
        let run = self.run();
        // (off the ends, where other edges and faces meet the line)
        let inset = if self.ring.as_ref().is_some_and(Ring::closed) { 0.0 } else { OFF_JOINT.min(run / 2.0) };
        let along = |q: [f64; 3]| self.place(q).map(|(t, _)| t.clamp(inset, run - inset));
        if let Some(q) = pick.edge {
            let at = self.at(along(q)?);
            pick.edge = Some(at);
            return one.nearest_edge(Vec3::from(at), TOUCH).ok().flatten().filter(|(_, d)| *d <= TOUCH).map(|(e, _)| e);
        }
        let t = along(pick.face?)?;
        let (at, out) = (vadd(self.at(t), vscale(vunit(self.turned(self.up, t))?, OFF_JOINT)), self.turned(self.out, t));
        pick.face = Some(at);
        let near = one.faces_within(Vec3::from(at), TOUCH).ok()?;
        near.into_iter().map(|(f, _)| f).find(|&f| on_face(one, f, at, TOUCH).is_some_and(|(_, m)| dot(out, m) > SAME_WAY))
    }

    /// The stretches of the line, from its first end, a bead of `beads` has its root on.
    fn laid(&self, beads: &[Body]) -> Vec<[f64; 2]> {
        let run = self.run();
        let edges = beads.iter().flat_map(Body::edge_faces_and_points);
        let mut on: Vec<[f64; 2]> = edges.filter_map(|(_, points)| self.covered(&points)).filter(|[from, to]| to - from > TOUCH).collect();
        // (a penetration fused past the corner has no edge there)
        let middle = self.at(run / 2.0);
        if on.is_empty() && beads.iter().any(|bead| matches!(bead.classify_point(Vec3::from(middle)), Ok(PointClass::Inside))) {
            on.push([0.0, run]);
        }
        on.sort_by(|x, y| x[0].total_cmp(&y[0]));
        let mut out: Vec<[f64; 2]> = Vec::new();
        for [from, to] in on {
            match out.last_mut() {
                Some(last) if from <= last[1] + TOUCH => last[1] = last[1].max(to),
                _ => out.push([from, to]),
            }
        }
        if self.ring.as_ref().is_some_and(Ring::closed) {
            // (one that runs on past the ring's start to where the first begins)
            if let [first, .., last] = out.as_mut_slice()
                && last[1] >= first[0] + run - TOUCH
            {
                last[1] = last[1].max(first[1] + run);
                out.remove(0);
            }
            if out.iter().any(|[from, to]| to - from >= run - TOUCH) {
                return vec![[0.0, run]];
            }
        }
        out
    }

    /// What `body` lacks of its sharp edge between `from` and `to` along the line.
    fn fill(&self, from: f64, to: f64, body: &Body) -> Option<Body> {
        if let Some(ring) = &self.ring {
            let block = ring.block(self.up, self.back, from, to)?;
            return solidcraft_kernel::boolean(&block, body, BoolOp::Cut).ok().flatten();
        }
        let [a, b] = self.corner;
        let (way, x) = (vunit(vsub(b, a))?, vunit(self.up)?);
        let y = cross(way, x);
        let place = |v: [f64; 3]| Vec2::new(dot(v, x), dot(v, y));
        let mut section = [place([0.0; 3]), place(self.up), place(vadd(self.up, self.back)), place(self.back)];
        // counter-clockwise
        if cad_geom::section_path::cross2(Vec2::ZERO, section[1], section[2]) < 0.0 {
            section.reverse();
        }
        let frame = Plane { origin: Vec3::from(a), x: Vec3::from(x), y: Vec3::from(y) };
        let region = Region2 { outer: Loop2::polygon(&section), holes: Vec::new() };
        let block = extrude_planar_regions(&frame, &[region], from, to).ok()?;
        solidcraft_kernel::boolean(&block, body, BoolOp::Cut).ok().flatten()
    }

    /// It, where metal lies behind it (a sheet's bend has air there) and another part's face under it and on
    /// out from it, looking against `under`, the foot's normal.
    pub(super) fn over(self, parts: &[(&str, &Body)], part: usize, under: [f64; 3]) -> Option<Self> {
        let run = self.run();
        let behind = vadd(self.at(run / 2.0), self.turned(vadd(self.up, self.back), run / 2.0));
        if !matches!(parts[part].1.classify_point(Vec3::from(behind)), Ok(PointClass::Inside)) {
            return None;
        }
        let ahead = vscale(vunit(self.back)?, -OFF_JOINT);
        let stands = |share: f64| {
            let at = self.at(share * run);
            seated(parts, part, at, under) && seated(parts, part, vadd(at, self.turned(ahead, share * run)), under)
        };
        let over = [0.5, 0.25, 0.75].into_iter().any(stands);
        over.then_some(self)
    }
}

/// `body` with `notches` filled, and the metal that fills each. The last ones are kept: a preview builds
/// the weld again at every change.
fn sharpened(body: &Body, notches: &[Notch]) -> Option<(Body, Vec<Body>)> {
    type Made = (Body, Vec<usize>, (Body, Vec<Body>));
    thread_local!(static MADE: RefCell<Vec<Made>> = const { RefCell::new(Vec::new()) });
    let faces: Vec<usize> = notches.iter().map(|n| n.face).collect();
    let found = MADE.with_borrow(|made| made.iter().find(|(b, on, _)| b.same(body) && *on == faces).map(|(_, _, one)| one.clone()));
    if found.is_some() {
        return found;
    }
    let _span = solidcraft_profile::span("weld", "foot_edge_sharpened");
    let (mut one, mut fills) = (body.clone(), Vec::with_capacity(notches.len()));
    for n in notches {
        let fill = n.fill(0.0, n.run(), body)?;
        one = solidcraft_kernel::boolean(&one, &fill, BoolOp::Union).ok().flatten()?;
        fills.push(fill);
    }
    // (every edge sharp now, or the weld is left as it was)
    let edged = |n: &Notch| {
        let middle = Vec3::from(n.at(n.run() / 2.0));
        one.nearest_edge(middle, TOUCH).ok().flatten().is_some_and(|(_, d)| d <= TOUCH)
    };
    if !notches.iter().all(edged) {
        return None;
    }
    MADE.with_borrow_mut(|made| {
        made.truncate(KEPT - 1);
        made.insert(0, (body.clone(), faces, (one.clone(), fills.clone())));
    });
    Some((one, fills))
}

/// The rounded and chamfered foot edges of part `part` that stand over another part's face, read once while a weld is
/// asked about and built ([`super::Asked`]): whether it runs closed asks for them each time.
fn notches(part: usize, parts: &[(&str, &Body)]) -> Rc<Vec<Notch>> {
    super::kept(
        parts,
        |a| a.notches.get(&part).cloned(),
        |a, found| {
            a.notches.insert(part, found);
        },
        || Rc::new(notches_made(part, parts)),
    )
}

/// [`notches`] worked out.
fn notches_made(part: usize, parts: &[(&str, &Body)]) -> Vec<Notch> {
    let body = parts[part].1;
    // each face's straight edges, with the face across each
    let mut sides: BTreeMap<usize, Vec<(usize, [[f64; 3]; 2])>> = BTreeMap::new();
    for (faces, points) in body.edge_faces_and_points() {
        if let [f, g] = faces[..]
            && let Some(ends) = straight(&points)
        {
            sides.entry(f as usize).or_default().push((g as usize, ends));
            sides.entry(g as usize).or_default().push((f as usize, ends));
        }
    }
    let mut out = Vec::new();
    for (&face, around) in &sides {
        let flat = body.planar_face(face).is_some();
        if !flat && !matches!(face_surface(body, face), Some(FaceSurface::Cylinder { .. })) {
            continue;
        }
        let found = around.iter().find_map(|wall| around.iter().find_map(|foot| notch(parts, part, (face, flat), *wall, *foot)));
        out.extend(found);
    }
    out.extend(rings(part, parts));
    out
}

/// From the line a wall and a foot looking `out` and `under` would meet in to where the one begins and to
/// where the other does, `across` from the first of these to the second. `None` where that is no broken
/// edge, or one larger than the gap joints are looked for in.
pub(super) fn broken(out: [f64; 3], under: [f64; 3], across: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
    // down the wall's plane to the foot's
    let down = vunit(vsub(under, vscale(out, dot(under, out))))?;
    let high = dot(across, under) / dot(down, under);
    let back = vsub(across, vscale(down, high));
    let size = TOUCH..=DEFAULT_REACH_MM;
    (size.contains(&high) && size.contains(&length(back)) && dot(back, out) < 0.0).then(|| (vscale(down, -high), back))
}

/// The notch at face `face` between its edge with `wall` and its edge with `foot`, where it is one
/// ([`broken`], [`Notch::over`]).
fn notch(
    parts: &[(&str, &Body)],
    part: usize,
    (face, flat): (usize, bool),
    (wall, e): (usize, [[f64; 3]; 2]),
    (foot, g): (usize, [[f64; 3]; 2]),
) -> Option<Notch> {
    if wall == foot {
        return None;
    }
    let body = parts[part].1;
    let way = vunit(vsub(e[1], e[0]))?;
    let across = |p: [f64; 3]| vsub(vsub(p, e[0]), vscale(way, dot(vsub(p, e[0]), way)));
    let [a, b] = g.map(across);
    if length(a) > 2.0 * DEFAULT_REACH_MM || length(vsub(a, b)) > TOUCH {
        return None;
    }
    let normal = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
    let (out, under) = (normal(wall)?, normal(foot)?);
    let (up, back) = broken(out, under, a)?;
    let places = [e[0], e[1], g[0], g[1]].map(|p| dot(vsub(p, e[0]), way));
    let (lo, hi) = (places.into_iter().fold(f64::INFINITY, f64::min), places.into_iter().fold(f64::NEG_INFINITY, f64::max));
    let root = vsub(e[0], up);
    let corner = [lo, hi].map(|t| vadd(root, vscale(way, t)));
    Notch { face, flat, wall, foot, out, corner, up, back, ring: None }.over(parts, part, under)
}

/// Whether another part than `part` has a face at `q` looking against `under`, the normal of a face there.
pub(super) fn seated(parts: &[(&str, &Body)], part: usize, q: [f64; 3], under: [f64; 3]) -> bool {
    parts.iter().enumerate().filter(|(i, (_, other))| *i != part && super::box_holds(other, q, 2.0 * TOUCH)).any(|(_, (_, other))| {
        let near = other.faces_within(Vec3::from(q), TOUCH).unwrap_or_default();
        near.into_iter().any(|(f, _)| on_face(other, f, q, TOUCH).is_some_and(|(_, m)| dot(m, under) < -SAME_WAY))
    })
}

pub(super) fn length(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}
