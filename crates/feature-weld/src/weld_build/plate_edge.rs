//! A fillet whose toe would pass the plate's own edge: beside a round post, along an edge at a slant over part or all of
//! the weld, past a corner cut off the plate. The leg on the plate is shorter there and follows the edge, the other leg and
//! the rest of the weld keep the size asked, and the user is told (AlexanderMech, 24 Dec: "Same as the post", "like complex
//! welds, always"). So `weld-curved` ends a leg at a sharp edge of its part; it lays these beads, on stand-ins of the
//! two parts that have the plate's own edges and no openings: over a notch, a slot or a hole the bead keeps its size.
//!
//! An own edge is a side of the plate's outline that all of the outline lies to one side of, where the plate does end. Beside a
//! straight joint it is also one that turns inwards, where the plate stays that narrow to an end of the joint (W884). A
//! plate equally narrow all along takes the size that fits, as before, and the plate's side where a web runs out over
//! it cuts the bead ([`super::direct::ended_by_sides`]).
//! shortcut: straight joints, whole rings and curved roots; upgrade when a foot with corners, a tapered end, a face on each half or
//! a bar lying on such a plate is asked for.

use std::sync::OnceLock;

use cad_geom::track::{self, Skin};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, FaceSurface, extrude_planar_regions, face_surface, map_on_threads};
use solidcraft_weld_curved::{Ends, Finish, Joint, Size, fillet_sewn_ended};

use super::direct::{self, BESIDE};
use super::{BuiltWeld, Ring, TOUCH, WeldNotice, all_touch, arr, cross, curved, dot, picked, toe_openings, vadd, vscale, vsub, vunit};
use crate::weld::{WeldOtherSide, WeldSettings};
use crate::weld_contact::fillet_legs;
use crate::weld_fillet::FilletFace;
use crate::weld_limits::{LimitAt, WeldLimit, WeldLimits};

type P3 = [f64; 3];

/// Places along a joint its room beside the plate's edges is read at.
const PLACES: u32 = 256;
/// How thick a stand-in is, and how far it goes on past a leg (mm).
const STAND_IN: f64 = 10.0;

/// A plate's own edge: a point of it, the unit way out over it and how far to both sides of the point it goes.
#[derive(Clone, Copy)]
struct Side {
    at: P3,
    out: P3,
    half: f64,
}

impl Side {
    /// How far `p` is from it.
    fn room(&self, p: P3) -> f64 {
        dot(vsub(self.at, p), self.out)
    }

    /// How far from `p` along the unit `way` it is reached; infinite along or away from it.
    fn ahead(&self, p: P3, way: P3) -> f64 {
        let lean = dot(way, self.out);
        if lean > 1e-9 { self.room(p) / lean } else { f64::INFINITY }
    }
}

/// The own edges of flat face `face` of `plate`: the lines all of it lies to one side of.
fn own_edges(plate: &Body, face: usize) -> Vec<Side> {
    let Some((skin, rim)) = rim_of(plate, face) else { return Vec::new() };
    let way = |out: [f64; 2]| vsub(skin.at(out), skin.at([0.0; 2]));
    track::own_sides(&rim, 0.1 * TOUCH).into_iter().map(|(at, out)| Side { at: skin.at(at), out: way(out), half: f64::INFINITY }).collect()
}

/// Every edge a leg may end at on flat face `face` of `plate`: its own edges and each side of its outline, both ways out
/// ([`ending`] keeps the one into the air).
fn all_edges(plate: &Body, face: usize) -> Vec<Side> {
    let Some((skin, rim)) = rim_of(plate, face) else { return Vec::new() };
    let way = |out: [f64; 2]| vsub(skin.at(out), skin.at([0.0; 2]));
    let mut sides = own_edges(plate, face);
    sides.extend(track::rim_sides(&rim, 0.1 * TOUCH).into_iter().map(|(at, out, half)| Side { at: skin.at(at), out: way(out), half }));
    sides
}

/// Flat face `face` of `plate` and its outline on it, each edge as points.
fn rim_of(plate: &Body, face: usize) -> Option<(Skin, Vec<Vec<[f64; 2]>>)> {
    let skin @ Skin::Flat { .. } = toe_openings::skin(plate, face)? else { return None };
    let outline = direct::outline(plate, face, |p| skin.place(p)[0])?;
    let edges = plate.edge_faces_and_points();
    let place = |p: &Vec3| {
        let [u, v, _] = skin.place(arr(*p));
        [u, v]
    };
    let rim: Vec<Vec<[f64; 2]>> =
        outline.into_iter().filter_map(|e| edges.get(e as usize)).map(|(_, points)| points.iter().map(place).collect()).collect();
    Some((skin, rim))
}

/// Those of `sides` the plate does end at: no part goes on level with it past them and none stands on them.
fn ending(bodies: &[&Body], sides: Vec<Side>) -> Vec<Side> {
    let past: Vec<P3> = sides.iter().map(|side| vadd(side.at, vscale(side.out, BESIDE))).collect();
    let air = toe_openings::in_air(bodies, &past);
    sides.into_iter().zip(air).filter(|(_, air)| *air).map(|(side, _)| side).collect()
}

/// Whether a leg `leg` long passes one of `sides` of `plate` from the places `along` a joint, each with its way out, and not
/// by the same all along: a plate equally narrow there takes the size that fits (a post in the middle of a disc, whose
/// rim is read in chords, to the share of its size [`Body::edge_faces_and_points`] reads it to).
fn passes(plate: &Body, sides: &[Side], along: &[(P3, P3)], leg: f64) -> bool {
    varies(plate, along.iter().map(|&(p, way)| sides.iter().map(|side| side.ahead(p, way)).fold(leg, f64::min)), leg)
}

/// Whether the room `rooms` a leg `leg` long has (no more than `leg`) is too little for it somewhere, and not the same all along.
fn varies(plate: &Body, rooms: impl Iterator<Item = f64>, leg: f64) -> bool {
    let [least, most] = rooms.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], d| [lo.min(d), hi.max(d)]);
    least < leg - TOUCH && (most >= leg || most - least > TOUCH.max(1e-3 * plate.size()))
}

/// The room beside the straight joint through `root` along the unit `along`, from `from` to `to`, out along the unit `out` on flat
/// face `face` of `plate`, where the outline there turns inwards: nearer than its own edges `sides` leave it, for a plate that
/// tapers and then stays narrow to its end, or is narrow first ([`track::room_along`]). `None` where a leg `leg` long does not pass
/// it, and where the plate does not end at it.
fn turning(
    bodies: &[&Body],
    (plate, face): (&Body, usize),
    [root, along, out]: [P3; 3],
    ends: [f64; 2],
    leg: f64,
    sides: &[Side],
) -> Option<Vec<[f64; 2]>> {
    let rim = direct::outline_beside(plate, face, [root, along, out])?;
    let rooms = track::room_along(&rim, ends, leg + STAND_IN, 0.1 * TOUCH)?;
    let own = |t: f64| sides.iter().map(|side| side.ahead(vadd(root, vscale(along, t)), out)).fold(leg, f64::min);
    if !rooms.iter().any(|&[t, room]| room + TOUCH < own(t))
        || rooms.iter().any(|&[_, room]| room <= 2.0 * BESIDE)
        || !varies(plate, rooms.iter().map(|&[_, room]| room.min(leg)), leg)
    {
        return None;
    }
    let place = |[t, far]: [f64; 2]| vadd(root, vadd(vscale(along, t), vscale(out, far)));
    let past: Vec<P3> = track::past_room(&rooms, leg, BESIDE).into_iter().map(place).collect();
    toe_openings::in_air(bodies, &past).into_iter().all(|air| air).then_some(rooms)
}

/// `rooms` ([`turning`]) cut where the plate's width steps from or to less than `leg`: the leg jumps there too, so the bead is one
/// on each side of the step (W884b).
fn between_steps(rooms: Vec<[f64; 2]>, leg: f64) -> Vec<Vec<[f64; 2]>> {
    let mut stretches: Vec<Vec<[f64; 2]>> = Vec::new();
    for corner @ [at, room] in rooms {
        let steps = |&[last, before]: &[f64; 2]| at - last <= TOUCH && (room - before).abs() > TOUCH && room.min(before) < leg + TOUCH;
        match stretches.last_mut().filter(|stretch| !stretch.last().is_some_and(steps)) {
            Some(stretch) => stretch.push(corner),
            None => stretches.push(vec![corner]),
        }
    }
    stretches
}

/// Whether the edge of flat face `face` of `plate` itself runs in under a toe `leg` out all along the joint ([`direct::slants`]) with
/// nothing level beyond it. Asked where the leg does not follow the edge (shaped ends, a face on each
/// half): the size that fits is laid there, or it hangs in the air for most of the weld.
pub(crate) fn narrows(bodies: &[&Body], (plate, face): (&Body, usize), [root, along, way]: [P3; 3], [from, to]: [f64; 2], leg: f64) -> bool {
    let toe = |k: u32| vadd(vadd(root, vscale(along, from + (to - from) * f64::from(k) / 16.0)), vscale(way, leg));
    direct::slants(plate, face, [root, along, way], [from, to], leg)
        && toe_openings::in_air(bodies, &(0..=16).map(toe).collect::<Vec<P3>>()).contains(&true)
}

/// A flat stand-in for a plate: its top through `o`, along the unit `x` and `y`, over the rectangle from `lo` to `hi` as far as
/// `sides` leave it, the plate below (`n` its normal). With the top's place among its faces.
fn floor([o, x, y, n]: [P3; 4], lo: [f64; 2], hi: [f64; 2], sides: &[Side]) -> Option<(Body, usize)> {
    let mut rim = vec![lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]];
    for side in sides {
        let w = vsub(side.at, o);
        rim = track::clipped(&rim, [dot(w, x), dot(w, y)], [dot(side.out, x), dot(side.out, y)]);
    }
    slab([o, x, y, n], &rim)
}

/// [`floor`] with the outline `rim` along `x` and `y`.
fn slab([o, x, y, n]: [P3; 4], rim: &[[f64; 2]]) -> Option<(Body, usize)> {
    let corners: Vec<Vec2> = rim.iter().map(|&[u, v]| Vec2::new(u, v)).collect();
    if corners.len() < 3 {
        return None;
    }
    let frame = Plane { origin: o.into(), x: x.into(), y: y.into() };
    let (from, to) = if dot(cross(x, y), n) > 0.0 { (-STAND_IN, 0.0) } else { (0.0, STAND_IN) };
    let body = extrude_planar_regions(&frame, &[Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }], from, to).ok()?;
    let top = facing(&body, n)?;
    Some((body, top))
}

/// The flat face of `body` that looks along `n`.
fn facing(body: &Body, n: P3) -> Option<usize> {
    let looks = |f: usize| matches!(face_surface(body, f), Some(FaceSurface::Plane { normal, .. }) if dot(arr(normal.vec()), n) > 1.0 - 1e-9);
    (0..body.face_count()).find(|&f| looks(f))
}

/// A joint as the curved builder lays it on the stand-ins: the wall, its face and the root edges, the plate and its top.
pub(crate) struct Follow {
    wall: Body,
    wall_face: usize,
    edges: Vec<usize>,
    floor: Body,
    top: usize,
    /// Up the wall and out on the plate.
    legs: [f64; 2],
    face: FilletFace,
    /// The rest of the bead, past the places where the plate's width steps.
    more: Vec<Follow>,
}

impl Follow {
    /// The bead, with a throat with penetration `deep` where one is asked.
    pub(crate) fn bead(&self, deep: Option<f64>) -> Option<Body> {
        let finish = match self.face {
            FilletFace::Flat => Finish::Flat,
            FilletFace::Convex { height } => Finish::Convex { height },
            FilletFace::Concave { depth } => Finish::Concave { depth },
        };
        let ends = Ends { own_edges: true, deep, ..Ends::both(End::Square) };
        let mut beads = self.more.iter().map(|more| more.bead(deep)).collect::<Option<Vec<Body>>>()?;
        for &edge in &self.edges {
            let joint = Joint { wall: &self.wall, wall_face: self.wall_face, edge, seat: &self.floor, seat_face: self.top, others: &[] };
            let sewn = fillet_sewn_ended(&joint, Size { legs: self.legs, finish }, &ends).ok()?;
            let stats = sewn.bead.stats;
            // (all of it, but where the leg runs out to nothing at an end)
            if stats.length - stats.covered > 4.0 * TOUCH {
                return None;
            }
            beads.extend(sewn.bead.bodies);
        }
        let mut whole = curved::joined(beads);
        whole.pop().filter(|_| whole.is_empty())
    }
}

/// The own edges of flat face `plate_face` of `plate` a leg `leg` long out along the unit `out` may end at, beside the straight
/// joint through `root` along the unit `along` from `from` to `to`, and [`turning`]'s room there.
fn beside(
    bodies: &[&Body],
    (plate, plate_face): (&Body, usize),
    [root, along, out]: [P3; 3],
    [from, to]: [f64; 2],
    leg: f64,
) -> (Vec<Side>, Option<Vec<[f64; 2]>>) {
    let at = |t: f64| vadd(root, vscale(along, t));
    let mut sides = own_edges(plate, plate_face);
    // (the plate's side at the joint's end: the bead is cut there)
    let clear = |side: &Side| side.room(at(from)).min(side.room(at(to))) > TOUCH;
    // (one at a slant there is no edge the leg follows, though the room falls to nothing at it)
    let cut_at_end = sides.iter().any(|side| !clear(side) && dot(side.out, out) > 1e-6);
    sides.retain(clear);
    let turns = if cut_at_end { None } else { turning(bodies, (plate, plate_face), [root, along, out], [from, to], leg, &sides) };
    (sides, turns)
}

/// A straight joint beside a plate that steps back at an end of it ([`at_steps`]).
struct Steps {
    /// The plate, by its place among the parts.
    plate: usize,
    along: P3,
    /// The plate's corners at the joint's start, at each step and at the joint's end.
    corners: Vec<P3>,
    /// Between each two of them the share of the size asked that fits.
    shares: Vec<f64>,
}

impl Steps {
    /// The shares of `other`, the joint behind the same wall, where it steps at the same places.
    fn shares_of(&self, other: &Self) -> Option<Vec<f64>> {
        let (mut corners, mut shares) = (other.corners.clone(), other.shares.clone());
        if dot(self.along, other.along) < 0.0 {
            corners.reverse();
            shares.reverse();
        }
        let mut inner = self.corners.iter().zip(&corners).take(self.shares.len()).skip(1);
        let same = inner.all(|(a, b)| dot(vsub(*a, *b), self.along).abs() <= TOUCH);
        (same && shares.len() == self.shares.len()).then_some(shares)
    }
}

/// Where the plate beside the one straight joint of the fillet `s`, on one side, steps back at an end of it to less than the leg
/// asked. `None` where it does not: also where its edge there runs at a slant, which the leg follows.
fn steps(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Steps> {
    let picks = super::fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    let &[near] = picks.as_slice() else { return None };
    let pick = if s.side == "other" { super::far_pick(&near, parts)? } else { near };
    let (_, on) = super::joint_faces(&pick, parts)?;
    if !on.iter().all(|&(part, face, _)| parts.get(part).is_some_and(|(_, body)| body.planar_face(face).is_some())) {
        return None;
    }
    let arrows = super::size_arrows(s, parts)?;
    let [root, end] = arrows.stretch;
    let along = vunit(vsub(end, root))?;
    let ends = [0.0, dot(vsub(end, root), along)];
    // (an opening right through the joint: its stretches are one weld, as before)
    if super::run_length(arrows.root) - ends[1] > TOUCH {
        return None;
    }
    let size = super::fillet_size(s).ok()?;
    let dip = if let FilletFace::Concave { depth } = super::fillet_face(s) { depth } else { 0.0 };
    let bodies: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
    (0..2).find_map(|i| {
        let ((plate, face, _), (_, _, m), way) = (on[i], on[1 - i], arrows.legs[i]);
        let body = parts.get(plate)?.1;
        if direct::stands(body, face, m, [root, along]) {
            return None;
        }
        // the leg asked, and the share of the size with a leg as long as `room`
        let per = dot(arrows.throat, way);
        let leg = match size {
            super::FilletSize::Legs(legs) => legs[i],
            super::FilletSize::Throat(a) => (a + dip) / per,
        };
        let share = |room: f64| match size {
            super::FilletSize::Legs(legs) => room / legs[i],
            super::FilletSize::Throat(a) => (room * per - dip) / a,
        };
        let stretches = between_steps(beside(&bodies, (body, face), [root, along, way], ends, leg).1?, leg);
        let fits = |stretch: &Vec<[f64; 2]>| {
            let rooms = stretch.iter().map(|&[_, room]| room.min(leg));
            let [least, most] = rooms.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], d| [lo.min(d), hi.max(d)]);
            if least < leg - TOUCH && most - least <= TOUCH { share(least) } else { 1.0 }
        };
        let rim = direct::outline_beside(body, face, [root, along, way])?;
        let corner =
            |at: [f64; 2], past: f64| track::corner_at(&rim, at, past, TOUCH).map(|[t, out]| vadd(root, vadd(vscale(along, t), vscale(way, out))));
        let (first, last) = (stretches.first()?, stretches.last()?);
        let (mut corners, mut shares) = (vec![corner(*first.first()?, -1.0)?], vec![fits(first)]);
        for pair in stretches.windows(2) {
            let [before, after] = pair else { continue };
            let (next, &[at, a], &[_, b]) = (fits(after), before.last()?, after.first()?);
            if shares.last().is_some_and(|share| (share - next).abs() > 1e-9) {
                corners.push(corner([at, a.min(b)], 0.0)?);
                shares.push(next);
            }
        }
        corners.push(corner(*last.last()?, 1.0)?);
        (shares.len() > 1 && shares.iter().all(|share| *share > 0.0)).then_some(Steps { plate, along, corners, shares })
    })
}

/// The welds the fillet `s` makes where a plate steps back at an end of its joint and the leg asked does not fit there: one on each
/// part of the joint, between the plate's corners, the widest part's first with the size asked, the others with the largest that
/// fits (27 Dec: "these should become 2 different welds"). None where it is one weld: nothing steps, all around, or a
/// From/To, lengths or a stretch asked for, which stay as asked.
/// shortcut: one straight joint with square ends and one face, both sides stepping at the same places; more when a joint is found
/// where the leg that follows the edge is not enough.
pub fn at_steps(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<WeldSettings> {
    let asked = s.extent.is_some() || s.limits.is_some() || s.stretch.is_some() || !s.sections.is_empty();
    let rows = [false, true].into_iter().any(|other| s.spans_of(other).is_some());
    let halves = s.different_halves || s.other_side.as_ref().is_some_and(|other| other.face2.is_some());
    if s.weld_type != "fillet" || s.path.is_some() || s.all_around || asked || rows || halves || super::end_shapes(s) != [End::Square; 2] {
        return Vec::new();
    }
    let side = |name: &str| WeldSettings { both_sides: false, side: name.to_owned(), ..s.clone() };
    let own = match s.sides_apart() {
        Some((arrow, other)) => vec![arrow, other],
        None if s.both_sides => vec![side("arrow"), side("other")],
        None => vec![s.clone()],
    };
    if own.iter().any(|one| one.weld_type != "fillet") {
        return Vec::new();
    }
    let read: Vec<Option<Steps>> = own.iter().map(|one| steps(one, parts)).collect();
    let Some(cut) = read.iter().flatten().next() else { return Vec::new() };
    let Some((plate, _)) = parts.get(cut.plate) else { return Vec::new() };
    // (a side whose plate does not step has the size asked on every part)
    let shares = read.iter().map(|of| of.as_ref().map_or_else(|| Some(vec![1.0; cut.shares.len()]), |of| cut.shares_of(of)));
    let Some(shares) = shares.collect::<Option<Vec<Vec<f64>>>>() else { return Vec::new() };
    let limit = |point: P3| Some(WeldLimit { at: LimitAt::Vertex { point, body: (*plate).to_owned(), name: String::new() }, offset: 0.0, now: None });
    let mut welds: Vec<(f64, WeldSettings)> = Vec::new();
    for (k, ends) in cut.corners.windows(2).enumerate() {
        let each: Vec<f64> = shares.iter().filter_map(|of| of.get(k).copied()).collect();
        let (&[from, to], Some(&share)) = (ends, each.first()) else { return Vec::new() };
        let mut one = super::with_size_share(s, share);
        one.limits = Some(WeldLimits { from: limit(from), to: limit(to), ..WeldLimits::default() });
        if let (Some(other), Some(&behind)) = (own.get(1), each.get(1))
            && (s.other_side.is_some() || (behind - share).abs() > 1e-9)
        {
            let size = super::with_size_share(other, behind).size;
            one.other_side = Some(WeldOtherSide { size, ..s.other_side.clone().unwrap_or_else(|| WeldOtherSide::of(s)) });
        }
        welds.push((each.iter().sum(), one));
    }
    welds.sort_by(|a, b| b.0.total_cmp(&a.0));
    // (what is set on the symbol by hand is the first one's)
    welds.iter_mut().skip(1).for_each(|(_, one)| one.symbol_by_hand = None);
    welds.into_iter().map(|(_, one)| one).collect()
}

/// The size of each of `welds` ([`at_steps`]), in words.
pub fn step_sizes(welds: &[WeldSettings]) -> Vec<String> {
    let size = |s: &WeldSettings| match super::fillet_size(s) {
        Ok(super::FilletSize::Legs([a, b])) if (a - b).abs() > 1e-6 => format!("{a:.2} mm by {b:.2} mm"),
        Ok(super::FilletSize::Legs([size, _]) | super::FilletSize::Throat(size)) => format!("{size:.2} mm"),
        Err(_) => String::new(),
    };
    let both = |s: &WeldSettings| s.sides_apart().map_or_else(|| size(s), |(arrow, other)| format!("{} and {} behind", size(&arrow), size(&other)));
    welds.iter().map(both).collect()
}

/// What the user is told of `welds` ([`at_steps`]).
pub fn steps_told(welds: &[WeldSettings]) -> String {
    format!(
        "The plate steps back at an end of the joint, where the size asked does not fit: each part of the joint has a weld of its own, \
         with its own number and symbol, in the size asked or the largest that fits. The sizes: {}.",
        step_sizes(welds).join(", ")
    )
}

/// The straight joint through `root` along the unit `along`, on the stretch `[from, to]`, its bead's legs `up` the wall and
/// `out` on a flat face of `plate` (their unit ways, and `legs` long in that order), where the leg on the plate passes
/// the plate's own edges. `None` where it does not, and at an edge the joint itself runs out over.
pub(crate) fn straight(
    bodies: &[&Body],
    (plate, plate_face, n): (&Body, usize, P3),
    [root, along, up, out]: [P3; 4],
    [from, mut to]: [f64; 2],
    legs: [f64; 2],
    face: FilletFace,
) -> Option<Follow> {
    let at = |t: f64| vadd(root, vscale(along, t));
    let long = legs[0].max(legs[1]) + STAND_IN;
    let (sides, turns) = beside(bodies, (plate, plate_face), [root, along, out], [from, to], legs[1]);
    let (floor, top, more) = if let Some(rooms) = turns {
        let mut stretches = between_steps(rooms, legs[1]).into_iter();
        let first = stretches.next()?;
        let strip = |rooms: &[[f64; 2]]| slab([root, along, out, n], &track::strip_along(rooms, long)?);
        let mut more = Vec::new();
        for rooms in stretches {
            let (&[start, _], &[end, _]) = (rooms.first()?, rooms.last()?);
            let (floor, top) = strip(&rooms)?;
            more.push(against([root, along, up, out], [start, end], legs, face, (floor, top), Vec::new())?);
        }
        if let (false, Some(&[end, _])) = (more.is_empty(), first.last()) {
            to = end;
        }
        let (floor, top) = strip(&first)?;
        (floor, top, more)
    } else {
        let places: Vec<(P3, P3)> = (0..=PLACES).map(|k| (at(from + (to - from) * f64::from(k) / f64::from(PLACES)), out)).collect();
        if !passes(plate, &sides, &places, legs[1]) {
            return None;
        }
        let sides = ending(bodies, sides);
        if !passes(plate, &sides, &places, legs[1]) {
            return None;
        }
        let (floor, top) = floor([root, along, out, n], [from - long, -long], [to + long, long], &sides)?;
        (floor, top, Vec::new())
    };
    against([root, along, up, out], [from, to], legs, face, (floor, top), more)
}

/// The bead of [`straight`] from `from` to `to` on the stand-in `floor` with its top, `more` of it past that.
fn against(
    [root, along, up, out]: [P3; 4],
    [from, to]: [f64; 2],
    legs: [f64; 2],
    face: FilletFace,
    (floor, top): (Body, usize),
    more: Vec<Follow>,
) -> Option<Follow> {
    let long = legs[0].max(legs[1]) + STAND_IN;
    // the wall: a wedge behind its face, as long as the joint
    let y = vunit(vsub(up, vscale(out, dot(up, out))))?;
    let flat = |v: P3| Vec2::new(dot(v, out), dot(v, y));
    let corners = [Vec2::new(0.0, 0.0), flat(vscale(up, long)), flat(vscale(vsub(up, out), long))];
    let with = dot(cross(out, y), along) > 0.0;
    let (start, end) = if with { (from, to) } else { (-to, -from) };
    let frame = Plane { origin: root.into(), x: out.into(), y: y.into() };
    let wall = extrude_planar_regions(&frame, &[Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }], start, end).ok()?;
    let looks = vunit(vsub(out, vscale(up, dot(up, out))))?;
    let wall_face = facing(&wall, looks)?;
    let edge = root_edge(&wall, wall_face, |p| dot(vsub(p, root), up))?;
    Some(Follow { wall, wall_face, edges: vec![edge], floor, top, legs, face, more })
}

/// The edge of face `face` of `wall` that lies at height 0.
fn root_edge(wall: &Body, face: usize, height: impl Fn(P3) -> f64) -> Option<usize> {
    let face = u32::try_from(face).ok()?;
    let low = |points: &[Vec3]| points.iter().all(|p| height(arr(*p)).abs() < 1e-6);
    wall.edge_faces_and_points().iter().position(|(faces, points)| faces.contains(&face) && low(points))
}

/// The whole `ring` outside a round post on the flat face `face` of `plate`, its bead's `legs` up the post and out on the
/// plate, where the leg on the plate passes the plate's own edges. `None` where it does not, and where the post stands right at one: the ring stops there.
pub(super) fn round(bodies: &[&Body], plate: &Body, plate_face: usize, ring: &Ring, legs: [f64; 2], face: FilletFace) -> Option<Follow> {
    if ring.out < 0.0 {
        return None;
    }
    let sides = own_edges(plate, plate_face);
    let places: Vec<(P3, P3)> = (0..PLACES)
        .map(|k| super::ring_foot(ring.centre, ring.radius, ring.y, ring.z, std::f64::consts::TAU * f64::from(k) / f64::from(PLACES)))
        .collect();
    if !passes(plate, &sides, &places, legs[1]) {
        return None;
    }
    let sides = ending(bodies, sides);
    let nearest = sides.iter().map(|side| side.room(ring.centre) - ring.radius).fold(f64::INFINITY, f64::min);
    if nearest <= 2.0 * BESIDE || !passes(plate, &sides, &places, legs[1]) {
        return None;
    }
    let long = legs[0].max(legs[1]) + STAND_IN;
    let far = ring.radius + long;
    let (floor, top) = floor([ring.centre, ring.y, ring.z, ring.n], [-far; 2], [far; 2], &sides)?;
    let wall = solidcraft_kernel::cylinder(ring.centre.into(), ring.n.into(), ring.radius, long).ok()?;
    let wall_face = (0..wall.face_count()).find(|&f| matches!(face_surface(&wall, f), Some(FaceSurface::Cylinder { .. })))?;
    let side = u32::try_from(wall_face).ok()?;
    let foot = |p: &Vec3| dot(vsub(arr(*p), ring.centre), ring.n).abs() < 1e-6;
    let edges = wall.edge_faces_and_points();
    let round = edges.iter().enumerate().filter(|(_, (faces, points))| faces.contains(&side) && points.iter().all(foot));
    let edges: Vec<usize> = round.map(|(e, _)| e).collect();
    (!edges.is_empty()).then_some(Follow { wall, wall_face, edges, floor, top, legs, face, more: Vec::new() })
}

/// The stand-in for the flat face `face` of part `below` under a curved root, `points` along it, whose leg of `leg` on it
/// passes the plate's own edges. `None` where it does not, at an edge the root comes up to, and over an opening through the joint.
pub(super) fn under_root(bodies: &[&Body], below: usize, face: usize, points: &[P3], leg: f64) -> Option<(Body, usize)> {
    let plate = *bodies.get(below)?;
    let skin @ Skin::Flat { origin, x, y } = toe_openings::skin(plate, face)? else { return None };
    let nearest = |sides: &[Side]| points.iter().flat_map(|&p| sides.iter().map(move |side| side.room(p))).fold(f64::INFINITY, f64::min);
    let sides = own_edges(plate, face);
    if nearest(&sides) >= leg - TOUCH {
        return None;
    }
    let sides = ending(bodies, sides);
    let nearest = nearest(&sides);
    if nearest >= leg - TOUCH || nearest <= 2.0 * BESIDE || !all_touch(plate, points) {
        return None;
    }
    let spread = |i: usize| points.iter().map(|&p| skin.place(p)[i]).fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], v| [lo.min(v), hi.max(v)]);
    let ([u0, u1], [v0, v1], long) = (spread(0), spread(1), 4.0 * leg + STAND_IN);
    floor([origin, x, y, skin.off([0.0; 2])], [u0 - long, v0 - long], [u1 + long, v1 + long], &sides)
}

/// The places, one a flat face of `plate` at most, where the leg of `bead` ends at the face's own edge short of `least`. `own`: the
/// edges of each face of the plate ([`all_edges`]), read once for all the beads of a weld. `deep`: how deep the bead's root is in
/// the parts.
fn ends_short(bead: &Body, plate: &Body, own: &[OnceLock<Vec<Side>>], bodies: &[&Body], (least, deep): (f64, f64)) -> Vec<P3> {
    let edges: Vec<(Vec<u32>, Vec<P3>)> =
        bead.edge_faces_and_points().into_iter().map(|(faces, points)| (faces, points.into_iter().map(arr).collect())).collect();
    let mut places = Vec::new();
    for (face, own) in own.iter().enumerate() {
        let Some(skin @ Skin::Flat { .. }) = toe_openings::skin(plate, face) else { continue };
        let on: Vec<(&[u32], Vec<[f64; 2]>)> =
            edges.iter().filter_map(|(faces, points)| Some((faces.as_slice(), skin.drawn(points, super::END_FIT)?))).collect();
        if on.is_empty() {
            continue;
        }
        let lies = |side: &Side, at: [f64; 2]| {
            let off = vsub(skin.at(at), side.at);
            side.room(skin.at(at)).abs() <= super::END_FIT && dot(off, off).sqrt() <= side.half + super::END_FIT
        };
        let own = own.get_or_init(|| all_edges(plate, face)).iter().copied();
        let met = own.filter(|side| on.iter().flat_map(|(_, line)| line).any(|&at| lies(side, at))).collect();
        let sides = ending(bodies, met);
        // (a toe along a rim lies on several sides, one after the other)
        let ended = |at: [f64; 2]| sides.iter().any(|side| lies(side, at));
        let along = on.iter().filter(|(_, line)| line.iter().all(|&at| ended(at)) && track::length(line) > 2.0 * TOUCH);
        let short = along.filter_map(|(faces, line)| {
            let (at, way) = track::along(line, 0.5 * track::length(line))?;
            // (a square end flush with the plate's side is no toe: a weld shorter than its leg is not told; nor is a leaning foot's corner)
            if toe_openings::at_end(bead, faces, &skin, at) || toe_openings::past_end(bead, faces, &skin, at) {
                return None;
            }
            let (inward, long) = toe_openings::laid(bead, &skin, at, way)?;
            // (nor is the seam up a foot's corner, which the bead goes round past the wall's end: a corner that is not
            // square has no side square to the wall there)
            let short = ended(at) && long < least - TOUCH && !toe_openings::runs_through(bead, &skin, at, inward, None, deep);
            short.then_some((long, skin.at(at)))
        });
        places.extend(short.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, at)| at));
    }
    places
}

/// Tells once where the leg of `built`'s beads on a plate ends at the plate's own edge short of the size asked.
pub(super) fn told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    let smaller = |n: &WeldNotice| matches!(n, WeldNotice::SizeReduced { .. } | WeldNotice::LegCapped { .. });
    if s.weld_type != "fillet" || built.notices.iter().any(smaller) {
        return;
    }
    let Ok(size) = super::fillet_size(s) else { return };
    let least = fillet_legs(size, super::fillet_face(s)).into_iter().fold(f64::INFINITY, f64::min);
    let deep = s.size.get("s").copied().unwrap_or(0.0);
    let bodies: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
    let mut places: Vec<String> = Vec::new();
    for (name, plate) in parts {
        let beads: Vec<&Body> = built.bodies.iter().filter(|bead| !super::boxes_beyond(bead, plate, TOUCH)).collect();
        if beads.is_empty() {
            continue;
        }
        let own: Vec<OnceLock<Vec<Side>>> = (0..plate.face_count()).map(|_| OnceLock::new()).collect();
        // (side by side, the places in the beads' order)
        let read = map_on_threads(&beads, 16, |bead| ends_short(bead, plate, &own, &bodies, (least, deep)));
        for at in read.into_iter().flatten().flatten() {
            let [x, y, z] = at.map(|v| (10.0 * v).round() / 10.0 + 0.0);
            let place = format!("{name} near x {x:.1} mm, y {y:.1} mm, z {z:.1} mm");
            if !places.contains(&place) {
                places.push(place);
            }
        }
    }
    if !places.is_empty() {
        built.notices.push(WeldNotice::Curved(format!("{FOLLOWS} {}.", places.join("; "))));
    }
}

/// How that notice starts; the plates and the places follow.
pub(super) const FOLLOWS: &str = "The leg is shorter where the plate ends: it follows the edge there, and the rest has the size asked. The edge of";

/// Whether a joint the fillet `s` picks is one of these: its lengths are then cut from its whole bead.
pub(super) fn picked_so(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let of = |pick: &super::FilletPick| -> Option<bool> {
        let (pair, on) = super::joint_faces(pick, parts)?;
        let size = super::fillet_size(s).ok()?;
        if let Some(ring) = super::ring_at(pair, on, parts) {
            let bodies: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
            let legs = fillet_legs(size, super::fillet_face(s));
            let (plate, face, _) = on[ring.flat];
            let legs = [legs[1 - ring.flat], legs[ring.flat]];
            return Some(round(&bodies, parts.get(plate)?.1, face, &ring, legs, super::fillet_face(s)).is_some());
        }
        Some(super::corner_with_openings(pair, on, parts, size, super::fillet_face(s), None, false)?.follow.is_some())
    };
    picked(s, "line", parts).is_ok_and(|line| super::fillet_joints(&line, parts).0.iter().any(|pick| of(pick) == Some(true)))
}
