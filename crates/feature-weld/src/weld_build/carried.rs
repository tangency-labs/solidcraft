//! A fillet whose joint is open by a gap a fillet may bridge, where its bead runs round (B14-3, B14-12,
//! B12-8, B13-2, B46-3): all around a part whose flat foot stands off its floor, or tilted on it, round
//! a tube standing so, and round a bar or a pipe loose in its hole. The builders of such beads want
//! parts that touch, so for them alone the joint is closed: the foot carried on to the floor's plane,
//! the hole's mouth filled up to the bar, a bar's end in a bore widened to its wall. The parts are only read and nothing moves. The bead lies where
//! the faces' planes meet, the root under it left open (Q224 a), and the gap is judged at its widest, as
//! between flat faces ([`crate::weld_fillet_apart`]): silent, or both legs grown by it and told, or
//! refused.
//!
//! Not here: a foot sunk in its floor (W129), a curved floor ([`super::across_curved_gap`]), a bar at a
//! slant in its hole, a hole that is not round.

use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, extrude_planar_regions, face_surface};

use super::{
    Asking, BuiltWeld, GAP_SLACK, OFF_JOINT, Picked, Result, TOUCH, WeldNotice, WeldTask, arr, boxes_beyond, build_touching, distance_within,
    distances, dot, edge_samples, fillet_leg, level, named, nearest_face_of, nearest_point, on_face, picked, plate_thickness, to_segment, vadd,
    vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet_apart::{FilletNotice, FilletRefusal};
use crate::weld_joints::{DEFAULT_REACH_MM, GapLimit, max_gap};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

type P3 = [f64; 3];

/// A foot looks at its floor: their normals' product at most this (up to 25 degrees off it).
const FACING: f64 = -0.9;
/// How far past its floor a foot tilted on it is carried before it is cut off there (mm).
const PAST: f64 = 1.0;
/// How far off its floor (mm) a foot may stand for the kernel's bead to wrap its corners: read off the
/// app, which wraps them at 2e-6 and not at 1e-5.
const CLOSED: f64 = 2e-6;

/// The joint closed for the builder: the settings picking it on the closed parts, the parts, and what
/// the user is told of the gap.
pub(super) struct Closed {
    pub(super) asked: WeldSettings,
    bodies: Vec<Body>,
    told: Option<WeldNotice>,
}

impl Closed {
    /// The closed parts, named as `parts`.
    pub(super) fn parts<'a>(&'a self, parts: &[(&'a str, &Body)]) -> Vec<(&'a str, &'a Body)> {
        parts.iter().zip(&self.bodies).map(|(&(name, _), body)| (name, body)).collect()
    }
}

/// A gap past what a fillet may bridge.
pub(super) struct TooWide {
    gap: f64,
    limit: GapLimit,
}

/// A gap found: its least and most, the part changed to close it and the other, and how.
struct Open {
    gap: [f64; 2],
    pair: [usize; 2],
    by: By,
}

enum By {
    /// The flat foot `face` (normal `n`) over a floor through `floor` with normal `m`.
    Foot { face: usize, n: P3, floor: P3, m: P3 },
    /// A round hole of `radius` about `centre`, the point of its axis in the flat face (normal `n`)
    /// whose edge `rim` is its mouth, `deep` deep; and the bar in it: its axis' point there, its radius.
    Hole { rim: usize, centre: P3, radius: f64, n: P3, deep: f64, bar: P3, thick: f64 },
    /// The flat end (normal `n`) of a round bar, a cap or a pipe, its outer edge `rim` of radius `thick`
    /// about `at`, `deep` long behind it; and the bore it ends in: its axis' point there, its radius.
    /// `slit`: the edge does not close, as a rolled tube's.
    End { rim: usize, at: P3, thick: f64, n: P3, deep: f64, slit: bool, centre: P3, radius: f64 },
}

/// The fillet `s` built with its joint closed. `None` where none of its joints is open so, or one
/// cannot be closed: the other builders take the parts as they are.
pub(super) fn over_gap(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: Option<&WeldTask>,
    curved: bool,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    let closed = closed_up(s, parts)?;
    let round = picked(s, "line", parts).ok()?.iter().any(|p| runs_round(p, parts));
    let closed = match closed {
        Ok(closed) => closed,
        // (the side picked may still be near enough: laid alone, the user told why)
        Err(TooWide { gap, limit }) if s.all_around && !round => {
            let alone = WeldSettings { all_around: false, ..s.clone() };
            let why = format!("it stands up to {gap:.2} mm off, past the {:.2} mm {} allows", limit.mm, limit.source);
            return Some(build_touching(&alone, parts, task, curved).map(|(mut built, start)| {
                built.notices.push(WeldNotice::AroundNotBuilt { why });
                (built, start)
            }));
        }
        Err(TooWide { gap, limit }) => {
            return Some(Err(FilletRefusal::GapPastStandard { gap, limit: limit.mm, standard: limit.source }.into()));
        }
    };
    let now = closed.parts(parts);
    let _asking = Asking::start(&now);
    match build_touching(&closed.asked, &now, None, curved) {
        Ok((mut built, _)) => {
            built.notices.extend(closed.told.clone());
            Some(Ok((built, None)))
        }
        Err(why) if round => Some(Err(why)),
        // (a flat foot's picked side builds across the gap by itself)
        Err(_) => None,
    }
}

/// The joints of fillet `s` closed, every one open by a gap in turn. `None` where none is, or one
/// cannot be closed.
pub(super) fn closed_up(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<std::result::Result<Closed, TooWide>> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    // several flat sides picked, not all around: the gap builder wraps their corners past TOUCH, and
    // up to it the kernel's bead is asked, which wraps none (B12-8)
    let sides = !s.all_around && !line.iter().any(|p| runs_round(p, parts));
    if sides && line.len() < 2 {
        return None;
    }
    let _span = solidcraft_profile::span("weld", "fillet_closed_up");
    let leg = fillet_leg(s)?;
    let mut asked = s.clone();
    let mut bodies: Vec<Body> = parts.iter().map(|&(_, body)| body.clone()).collect();
    let mut widest: Option<([f64; 2], f64)> = None;
    for _ in 0..=line.len() {
        let now: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
        let line = picked(&asked, "line", &now).ok()?;
        let open = if sides {
            foot_off(true, &line, &now).filter(|open| open.gap[1] <= TOUCH)
        } else {
            foot_off(s.all_around, &line, &now).or_else(|| loose_bar(&line, &now)).or_else(|| end_in_bore(&line, &now))
        };
        let Some(open) = open else { break };
        let thick = |of: &[usize]| of.iter().filter_map(|&i| plate_thickness(now[i].1)).reduce(f64::min);
        let reach = max_gap(s, thick(&open.pair))?.mm + GAP_SLACK;
        // (all around, a part clicked by itself stands on all that is under its foot: the one floor [`picked`] puts beside the
        // click is not the user's choice, and hid the other level from a box section, W809)
        let clicked: Vec<Picked> = if s.all_around {
            let saved = super::picked_as_saved(&asked, "line", &now).ok()?;
            line.iter().filter(|p| saved.iter().any(|own| own.part == p.part)).copied().collect()
        } else {
            line.clone()
        };
        let mut open = with_feet(over_steps(open, &clicked, reach, &now), &clicked, reach, &now);
        // (nor is a part moved whole whose other foot was carried on to its own floor before this one: it would leave that floor)
        let before = pairs.iter().any(|pair: &[usize; 2]| pair[0] == open.pair[0]);
        if let By::Foot { whole, .. } = &mut open.by {
            *whole &= !before;
        }
        let mut of = open.pair.to_vec();
        of.extend(open.higher().iter().map(|(part, _)| *part));
        let thickness = thick(&of);
        let limit = max_gap(s, thickness)?;
        let [least, most] = open.gap;
        if most > limit.mm + GAP_SLACK {
            // (too wide everywhere: the refusal further on names it)
            return (least <= limit.mm + GAP_SLACK).then_some(Err(TooWide { gap: most, limit }));
        }
        // (the far mouth too where that side is welded, unless both mouths are picked, each closed in turn)
        let far = (s.both_sides || s.side == "other") && line.iter().filter(|p| p.part == open.pair[0]).count() < 2 && runs_out(&open, &now);
        let body = close(&open, now[open.pair[0]].1, if far { f64::INFINITY } else { leg })?;
        let picks = picks_on(&asked, &line, &open, &body, &now)?;
        let (gap, thin) = widest.unwrap_or(([f64::INFINITY, 0.0], f64::INFINITY));
        widest = Some(([gap[0].min(least.max(0.0)), gap[1].max(most)], thin.min(thickness.unwrap_or(f64::INFINITY))));
        asked.picks.extend(picks);
        bodies[open.pair[0]] = body;
    }
    let ([smallest, largest], t) = widest?;
    let told = grown(&mut asked, [smallest, largest], t, leg);
    Some(Ok(Closed { asked, bodies, told }))
}

/// The legs of fillet `asked` grown by a gap of `smallest` to `largest` where the standard asks it, and what the
/// user is told of it; `t` the thinner part's thickness, `leg` the leg asked.
pub(super) fn grown(asked: &mut WeldSettings, [smallest, largest]: [f64; 2], t: f64, leg: f64) -> Option<WeldNotice> {
    let mut told = None;
    let sizes = Sizes { t, reach: Some(leg), ..Sizes::default() };
    if let Some(band) = asked.tolerance(Joint::Fillet, Deviation::Gap, sizes, level(asked))
        && largest > band.silent + GAP_SLACK
    {
        for (key, by) in [("a", largest / std::f64::consts::SQRT_2), ("z", largest), ("z1", largest), ("z2", largest)] {
            if let Some(v) = asked.size.get_mut(key) {
                *v += by;
            }
        }
        let gap = FilletNotice::Gap { smallest, largest, band: band.silent, standard: band.source, asked: leg, legs: leg + largest };
        told = Some(WeldNotice::FilletApart(gap));
    }
    told
}

/// Whether the bar in the hole of `open` comes out of its far mouth.
fn runs_out(open: &Open, parts: &[(&str, &Body)]) -> bool {
    let By::Hole { n, deep, bar, thick, .. } = open.by else { return false };
    Plane::from_normal(Vec3::from(bar), Vec3::from(n)).is_some_and(|plane| {
        let below = vadd(vadd(bar, vscale(arr(plane.x), thick)), vscale(n, -(deep + OFF_JOINT)));
        distance_within(parts[open.pair[1]].1, below, TOUCH) <= TOUCH
    })
}

/// Whether a pick is a curved face or edge, as round a tube.
fn runs_round(p: &Picked, parts: &[(&str, &Body)]) -> bool {
    let body = parts[p.part].1;
    if p.edge { body.edge_faces_and_points().get(p.index).is_some_and(|(_, pts)| pts.len() > 2) } else { body.planar_face(p.index).is_none() }
}

/// A flat face's normal; `None` for a face that is not flat.
fn flat(body: &Body, face: usize) -> Option<P3> {
    Some(body.face_plane_normal(face).ok().flatten()?.value)
}

/// The parts within a gap's reach of part `a`, for picks that name no other part.
fn others_near(a: usize, parts: &[(&str, &Body)]) -> Vec<usize> {
    (0..parts.len()).filter(|&b| b != a && !boxes_beyond(parts[a].1, parts[b].1, DEFAULT_REACH_MM)).collect()
}

/// The first foot beside a picked wall or edge that stands off its floor, or tilted on it; beside a
/// round one only, unless `straight`. Each other part picked is a floor of its own; with none picked the
/// floor is the one the click is nearest (a web between two flanges), and a foot that touches there has
/// no gap to close.
fn foot_off(straight: bool, line: &[Picked], parts: &[(&str, &Body)]) -> Option<Open> {
    let named = named(&[line]);
    // (a ring is laid as it is on a foot this near its floor)
    let touches = if straight { CLOSED } else { GAP_SLACK };
    named.iter().find_map(|&a| {
        let body = parts[a].1;
        let edges = body.edge_faces_and_points();
        let mut feet: Vec<(usize, P3, f64)> = Vec::new();
        for p in line.iter().filter(|p| p.part == a) {
            for (e, (fs, pts)) in edges.iter().enumerate() {
                let picks_it = if p.edge { e == p.index } else { fs.contains(&(p.index as u32)) };
                if !picks_it {
                    continue;
                }
                // (a wall picked by itself is round where its foot's edge closes: a bend's end is no foot)
                let closes = pts.first().zip(pts.last()).is_some_and(|(&p, &q)| to_segment(arr(p), [arr(q); 2]) < 1e-3);
                let round = pts.len() > 2 && (p.edge || named.len() > 1 || closes);
                if !(straight || round) {
                    continue;
                }
                let off = p.at.map_or(0.0, |q| pts.windows(2).map(|w| to_segment(q, [arr(w[0]), arr(w[1])])).fold(f64::INFINITY, f64::min));
                for f in fs.iter().map(|&f| f as usize).filter(|&f| p.edge || f != p.index) {
                    feet.extend(flat(body, f).map(|n| (f, n, off)));
                }
            }
        }
        if feet.is_empty() {
            return None;
        }
        let floors: Vec<Vec<usize>> =
            if named.len() > 1 { named.iter().filter(|&&b| b != a).map(|&b| vec![b]).collect() } else { vec![others_near(a, parts)] };
        floors.into_iter().find_map(|floors| {
            let mut nearest: Option<(f64, Open)> = None;
            for &b in &floors {
                for &(f, n, off) in &feet {
                    if nearest.as_ref().is_none_or(|(d, _)| off < *d)
                        && let Some(open) = standing(line, [a, b], f, n, parts)
                    {
                        nearest = Some((off, open));
                    }
                }
            }
            nearest.map(|(_, open)| open).filter(|open| open.gap[1] > touches || open.gap[0] < -touches)
        })
    })
}

/// The gap under foot `face` (normal `n`) of part `a` over a flat face of part `b`: the one picked, else
/// the one under the foot's nearest point. `None` where none lies under it within reach, or the foot
/// reaches into it.
fn standing(line: &[Picked], [a, b]: [usize; 2], face: usize, n: P3, parts: &[(&str, &Body)]) -> Option<Open> {
    let (body, under) = (parts[a].1, parts[b].1);
    let edges = body.edge_faces_and_points();
    let rim: Vec<&[Vec3]> = edges.iter().filter(|(fs, _)| fs.contains(&(face as u32))).map(|(_, pts)| pts.as_slice()).collect();
    // (a straight edge's middle too: a web longer than its floor has no end over it)
    let mut samples: Vec<Vec3> = rim.iter().flat_map(|pts| edge_samples(pts)).collect();
    samples.extend(rim.iter().filter_map(|pts| match pts {
        [p, q] => Some(Vec3::from(vscale(vadd(arr(*p), arr(*q)), 0.5))),
        _ => None,
    }));
    let facing = |g: usize| flat(under, g).filter(|&m| dot(n, m) < FACING);
    let on_picked = line.iter().filter(|p| p.part == b && !p.edge).find_map(|p| Some((p.at?, facing(p.index)?)));
    let (floor, m) = on_picked.or_else(|| {
        let mut near: Vec<(f64, P3)> = distances(under, &samples).into_iter().zip(samples.iter().map(|&p| arr(p))).collect();
        near.retain(|(d, _)| *d <= DEFAULT_REACH_MM);
        near.sort_by(|x, y| x.0.total_cmp(&y.0));
        near.into_iter().find_map(|(_, p)| Some((nearest_point(under, p)?.1, facing(nearest_face_of(under, p)?.1)?)))
    })?;
    let way = |p: P3| dot(vsub(floor, p), m) / dot(n, m);
    let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
    for &p in rim.iter().copied().flatten() {
        (least, most) = (least.min(way(arr(p))), most.max(way(arr(p))));
    }
    if !(-GAP_SLACK..=DEFAULT_REACH_MM).contains(&least) {
        return None;
    }
    let over = samples.iter().map(|&p| arr(p)).any(|p| distance_within(under, vadd(p, vscale(n, way(p))), TOUCH) <= TOUCH);
    over.then_some(Open { gap: [least, most], pair: [a, b], by: By::Foot { face, n, floor, m } })
}

/// The point where the axis through `origin` meets the plane through `q` with normal `n`.
fn axis_at(origin: P3, axis: P3, q: P3, n: P3) -> P3 {
    vadd(origin, vscale(axis, dot(vsub(q, origin), n) / dot(axis, n)))
}

/// The first round hole of a part, its mouth in a flat face, that a round bar runs into square to that
/// face with clearance: picked by the mouth's edge or that face, or by the bar alone.
fn loose_bar(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Open> {
    let named = named(&[line]);
    // the part with the hole: one picked by an edge or a flat face, else any near the one bar picked
    let names = |p: &Picked| p.edge || parts[p.part].1.planar_face(p.index).is_some();
    let holed: Vec<usize> = match (named.as_slice(), line.iter().any(names)) {
        (_, true) => named.iter().copied().filter(|&b| line.iter().any(|p| p.part == b && names(p))).collect(),
        (&[a], false) => others_near(a, parts),
        _ => return None,
    };
    let square = |axis: P3, n: P3| dot(axis, n).abs() > 1.0 - 1e-6;
    for b in holed {
        let body = parts[b].1;
        let edges = body.edge_faces_and_points();
        let on_b: Vec<&Picked> = line.iter().filter(|p| p.part == b).collect();
        let bars: Vec<usize> = if named.len() > 1 { named.iter().copied().filter(|&c| c != b).collect() } else { others_near(b, parts) };
        for (rim, (fs, pts)) in edges.iter().enumerate() {
            let (&[f, g], Some(&q)) = (fs.as_slice(), pts.first()) else { continue };
            let picks_it = |p: &&Picked| if p.edge { p.index == rim } else { p.index == f as usize || p.index == g as usize };
            if pts.len() <= 2 || !(on_b.is_empty() || on_b.iter().any(picks_it)) {
                continue;
            }
            let q = arr(q);
            let mouth = [(f, g), (g, f)].into_iter().find_map(|(f, g)| match face_surface(body, g as usize)? {
                FaceSurface::Cylinder { origin, axis, radius } => Some((flat(body, f as usize)?, g, arr(origin), arr(axis.vec()), radius)),
                _ => None,
            });
            let Some((n, wall, origin, axis, radius)) = mouth.filter(|&(n, _, _, axis, _)| square(axis, n)) else { continue };
            let centre = axis_at(origin, axis, q, n);
            // (its wall looks at its own axis: a hole, no boss)
            if on_face(body, wall as usize, q, TOUCH).is_none_or(|(_, out)| dot(out, vsub(q, centre)) >= 0.0) {
                continue;
            }
            let Some(plane) = Plane::from_normal(Vec3::from(centre), Vec3::from(n)) else { continue };
            let (x, y) = (arr(plane.x), arr(plane.y));
            let ways = [x, y, vscale(x, -1.0), vscale(y, -1.0)];
            for (c, face) in bars.iter().flat_map(|&c| (0..parts[c].1.face_count()).map(move |face| (c, face))) {
                let bar = parts[c].1;
                let Some(FaceSurface::Cylinder { origin, axis, radius: thick }) = face_surface(bar, face) else { continue };
                if !square(arr(axis.vec()), n) || thick >= radius {
                    continue;
                }
                let at = axis_at(arr(origin), arr(axis.vec()), centre, n);
                let off = to_segment(at, [centre; 2]);
                let gap = [radius - thick - off, radius - thick + off];
                // (its outside, on either side of the mouth)
                let out = |d: P3, h: f64| {
                    let p = vadd(vadd(at, vscale(d, thick)), vscale(n, h));
                    on_face(bar, face, p, TOUCH).is_some_and(|(_, m)| dot(m, d) > 0.0)
                };
                let runs_in = |h: f64| ways.iter().any(|&d| out(d, h));
                if gap[0] >= -GAP_SLACK && gap[1] > GAP_SLACK && runs_in(OFF_JOINT) && runs_in(-OFF_JOINT) {
                    let walls = edges.iter().filter(|(fs, _)| fs.contains(&wall)).flat_map(|(_, pts)| pts.iter());
                    let deep = walls.map(|&p| dot(vsub(centre, arr(p)), n)).fold(0.0, f64::max);
                    return Some(Open { gap, pair: [b, c], by: By::Hole { rim, centre, radius, n, deep, bar: at, thick } });
                }
            }
        }
    }
    None
}

/// The first round bar, cap or pipe picked by its flat end, or that end's outer edge, that ends with
/// clearance in a round bore square to it: a cap in a tube, a pipe's end inside its flange.
fn end_in_bore(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Open> {
    let named = named(&[line]);
    let square = |axis: P3, n: P3| dot(axis, n).abs() > 1.0 - 1e-6;
    for &a in &named {
        let body = parts[a].1;
        let edges = body.edge_faces_and_points();
        let bores: Vec<usize> = if named.len() > 1 { named.iter().copied().filter(|&c| c != a).collect() } else { others_near(a, parts) };
        for (rim, (fs, pts)) in edges.iter().enumerate() {
            let (&[f, g], Some(&q), Some(&z)) = (fs.as_slice(), pts.first(), pts.last()) else { continue };
            if pts.len() <= 2 {
                continue;
            }
            let q = arr(q);
            let end = [(f, g), (g, f)].into_iter().find_map(|(f, g)| match face_surface(body, g as usize)? {
                FaceSurface::Cylinder { origin, axis, radius } => Some((f, flat(body, f as usize)?, g, arr(origin), arr(axis.vec()), radius)),
                _ => None,
            });
            let Some((f, n, wall, origin, axis, thick)) = end.filter(|&(_, n, _, _, axis, _)| square(axis, n)) else { continue };
            if !line.iter().any(|p| p.part == a && if p.edge { p.index == rim } else { p.index == f as usize }) {
                continue;
            }
            let at = axis_at(origin, axis, q, n);
            // (its wall looks away from its own axis: a bar, no hole)
            if on_face(body, wall as usize, q, TOUCH).is_none_or(|(_, out)| dot(out, vsub(q, at)) <= 0.0) {
                continue;
            }
            let Some(plane) = Plane::from_normal(Vec3::from(at), Vec3::from(n)) else { continue };
            let (x, y) = (arr(plane.x), arr(plane.y));
            let ways = [x, y, vscale(x, -1.0), vscale(y, -1.0)];
            for (c, face) in bores.iter().flat_map(|&c| (0..parts[c].1.face_count()).map(move |face| (c, face))) {
                let holed = parts[c].1;
                let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(holed, face) else { continue };
                if !square(arr(axis.vec()), n) || thick >= radius {
                    continue;
                }
                let centre = axis_at(arr(origin), arr(axis.vec()), at, n);
                let off = to_segment(at, [centre; 2]);
                let gap = [radius - thick - off, radius - thick + off];
                // (its inside, on either side of the end)
                let inside = |h: f64| {
                    ways.iter().any(|&d| {
                        let p = vadd(vadd(centre, vscale(d, radius)), vscale(n, h));
                        on_face(holed, face, p, TOUCH).is_some_and(|(_, m)| dot(m, d) < 0.0)
                    })
                };
                if gap[0] >= -GAP_SLACK && gap[1] > GAP_SLACK && inside(OFF_JOINT) && inside(-OFF_JOINT) {
                    let walls = edges.iter().filter(|(fs, _)| fs.contains(&wall)).flat_map(|(_, pts)| pts.iter());
                    let deep = walls.map(|&p| dot(vsub(at, arr(p)), n)).fold(0.0, f64::max);
                    let slit = to_segment(q, [arr(z); 2]) >= 1e-3;
                    return Some(Open { gap, pair: [a, c], by: By::End { rim, at, thick, n, deep, slit, centre, radius } });
                }
            }
        }
    }
    None
}

/// Whether every side that rises from the foot faces `feet` of `body`, of normal `n`, stands square on them.
fn upright(body: &Body, feet: &[u32], n: P3) -> bool {
    body.edge_faces_and_points().iter().filter(|(fs, _)| fs.iter().filter(|f| feet.contains(f)).count() == 1).all(|(fs, pts)| {
        let side = fs.iter().find(|f| !feet.contains(f));
        side.zip(pts.get(pts.len() / 2)).and_then(|(&g, &p)| on_face(body, g as usize, arr(p), TOUCH)).is_some_and(|(_, m)| dot(m, n).abs() < 1e-6)
    })
}

/// `body` with gap `open` closed for a fillet of `leg`: its foot carried on to the floor, or its hole's
/// mouth filled up to the bar, or its end widened to the bore's wall.
fn close(open: &Open, body: &Body, leg: f64) -> Option<Body> {
    let [least, most] = open.gap;
    match open.by {
        By::Foot { face, n, floor, m } => {
            let feet = super::open_foot::in_one_plane(body, &body.edge_faces_and_points(), face as u32);
            let on: Vec<Vec3> = feet.iter().map(|&f| body.point_inside_face(f as usize)).collect::<std::result::Result<_, _>>().ok()?;
            // (a bent sheet's end, a face for each leg and each bend, its walls upright: moved whole, its faces as
            // exact as they are; round its end carried on face by face the kernel made no ring)
            if most - least <= CLOSED && feet.len() > 1 && upright(body, &feet, n) {
                return solidcraft_kernel::transform(body, Vec3::from(vscale(n, most)), Vec3::ZERO, Vec3::from(n), 0.0).ok();
            }
            if most - least <= CLOSED {
                return solidcraft_kernel::offset_faces(body, &on, most).ok();
            }
            // (what else of the part reaches below the floor would be cut off with the foot)
            if solidcraft_kernel::levels_along_direction(body, floor.into(), m.into()).ok()?[0] < -GAP_SLACK {
                return None;
            }
            let past = solidcraft_kernel::offset_faces(body, &on, most + PAST).ok()?;
            let plane = Plane::from_normal(Vec3::from(floor), Vec3::from(m))?;
            solidcraft_kernel::half_space(&past, &plane, true).ok()?.0
        }
        By::Hole { centre, radius, n, deep, bar, thick, .. } => {
            let plane = Plane::from_normal(Vec3::from(centre), Vec3::from(n))?;
            let off = vsub(bar, centre);
            // (a hair into the bar, which may lie against the hole's side; not across a pipe's bore,
            // where there is no plate)
            let bore = Loop2::circle(Vec2::new(dot(off, arr(plane.x)), dot(off, arr(plane.y))), thick - TOUCH);
            let ring = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), radius), holes: vec![bore] };
            let plug = extrude_planar_regions(&plane, &[ring], -deep.min(leg), 0.0).ok()?;
            solidcraft_kernel::boolean(body, &plug, BoolOp::Union).ok()?
        }
        // (a ring would close the slit, which may be wider than a bead bridges: the whole wall is moved out)
        By::End { rim, n, deep, slit: true, .. } => {
            if most - least > GAP_SLACK {
                return None;
            }
            let edges = body.edge_faces_and_points();
            let (_, pts) = edges.get(rim)?;
            let on = vsub(arr(*pts.get(pts.len() / 2)?), vscale(n, OFF_JOINT.min(deep / 2.0)));
            solidcraft_kernel::offset_faces(body, &[Vec3::from(on)], most).ok()
        }
        By::End { at, thick, n, deep, centre, radius, .. } => {
            let plane = Plane::from_normal(Vec3::from(centre), Vec3::from(n))?;
            let off = vsub(at, centre);
            // (a hair into the bar, so that the two unite)
            let bar = Loop2::circle(Vec2::new(dot(off, arr(plane.x)), dot(off, arr(plane.y))), thick - TOUCH);
            let ring = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), radius), holes: vec![bar] };
            let ring = extrude_planar_regions(&plane, &[ring], -deep.min(leg), 0.0).ok()?;
            solidcraft_kernel::boolean(body, &ring, BoolOp::Union).ok()?
        }
    }
}

/// The picks of `asked` on the part `open` changes, found again on it as closed (`body`): a foot's edge
/// has moved to the floor, a hole's mouth and a bar's end edge are gone and named by the two faces of the
/// joint there.
fn picks_on(asked: &WeldSettings, line: &[Picked], open: &Open, body: &Body, parts: &[(&str, &Body)]) -> Option<Vec<(String, Vec<WeldPick>)>> {
    let [changed, other] = open.pair;
    let pick = |part: usize, edge: bool, q: P3| {
        let on = if part == changed { body } else { parts[part].1 };
        let (index, at) = if edge {
            let (e, _) = on.nearest_edge(q.into(), GAP_SLACK).ok().flatten()?;
            (e, on.closest_to_point(&[], &[e], q).ok().flatten()?.to)
        } else {
            (on.face_within(q.into(), TOUCH).ok().flatten()?, q)
        };
        Some(WeldPick {
            point: None,
            edge: edge.then_some(at),
            face: (!edge).then_some(at),
            body: Some(parts[part].0.to_owned()),
            index: Some(index),
            name: None,
            from_edges: None,
            source: None,
        })
    };
    let edges = parts[changed].1.edge_faces_and_points();
    let moved = |p: &Picked| -> Option<Vec<WeldPick>> {
        let q = p.at?;
        match open.by {
            By::Foot { face, n, floor, m } => {
                let feet = super::open_foot::in_one_plane(parts[changed].1, &edges, face as u32);
                let on_foot = if p.edge { edges.get(p.index)?.0.iter().any(|f| feet.contains(f)) } else { feet.contains(&(p.index as u32)) };
                let by = if on_foot { dot(vsub(floor, q), m) / dot(n, m) } else { 0.0 };
                Some(vec![pick(p.part, p.edge, vadd(q, vscale(n, by)))?])
            }
            By::Hole { rim, centre, radius, n, bar, thick, .. } if p.edge && p.index == rim => {
                let out = vunit(vsub(q, centre))?;
                let mut both = vec![pick(changed, false, vadd(centre, vscale(out, radius + OFF_JOINT)))?];
                if !line.iter().any(|p| p.part == other) {
                    both.push(pick(other, false, vadd(vadd(bar, vscale(out, thick)), vscale(n, OFF_JOINT)))?);
                }
                Some(both)
            }
            By::End { rim, at, thick, n, centre, radius, .. } if p.edge && p.index == rim => {
                let out = vunit(vsub(q, at))?;
                let mut both = vec![pick(changed, false, vadd(at, vscale(out, thick - TOUCH)))?];
                if !line.iter().any(|p| p.part == other) {
                    // (across from it where the bore is slit just there)
                    let wall = |d: P3| pick(other, false, vadd(vadd(centre, vscale(d, radius)), vscale(n, OFF_JOINT)));
                    both.push(wall(out).or_else(|| wall(vscale(out, -1.0)))?);
                }
                Some(both)
            }
            By::Hole { .. } | By::End { .. } => Some(vec![pick(p.part, p.edge, q)?]),
        }
    };
    let mut out = Vec::new();
    for kind in ["line", "start"] {
        let Some(saved) = asked.picks.get(kind) else { continue };
        let read = picked(asked, kind, parts).ok()?;
        let mut picks: Vec<WeldPick> = saved.iter().filter(|p| p.point.is_some()).cloned().collect();
        for (old, p) in saved.iter().filter(|p| p.point.is_none()).zip(&read) {
            if p.part == changed {
                picks.extend(moved(p)?);
            } else {
                picks.push(old.clone());
            }
        }
        out.push((kind.to_owned(), picks));
    }
    Some(out)
}
