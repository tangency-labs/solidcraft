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

// (a hole through a curved plate, and a curved foot)
mod round_seat;

use cad_geom::about_line::{lean, less_along};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, extrude_planar_regions, face_surface};

use super::{
    Asking, BuiltWeld, GAP_SLACK, NO_INSIDE, OFF_JOINT, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, WeldTask, all_touch, arr, box_beyond,
    boxes_beyond, build_parts, build_touching, distance_within, distances, dot, edge_samples, edges_close, fillet_joints, fillet_leg,
    fillet_runs_closed, fillet_size, fillet_throat, joint_faces, level, named, nearest_face_of, nearest_point, on_face, partly_off, picked,
    plate_thickness, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletNotice as SizeNotice, FilletPick, FilletSize};
use crate::weld_fillet_apart::{FilletNotice, FilletRefusal};
use crate::weld_joints::{DEFAULT_REACH_MM, GapLimit, max_gap};
use crate::weld_plug::inner_point;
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
    /// Each part closed up, with the one it was closed up to.
    pairs: Vec<[usize; 2]>,
    bodies: Vec<Body>,
    told: Option<WeldNotice>,
    /// The other feet in the plane of the one carried on that were not, each told where no bead lies on it.
    left: Vec<LeftFoot>,
    /// Whether one was closed onto a curved face ([`round_seat`]).
    on_round: bool,
}

/// A foot that stays where it is, beside one of the same `part` in its plane that is carried on: the points of its edges,
/// and what the user is told.
struct LeftFoot {
    part: usize,
    rim: Vec<P3>,
    why: String,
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
    /// Whether it is under a curved foot ([`round_seat`]).
    coped: bool,
}

/// A gap found: its least and most, the part changed to close it and the other, and how.
struct Open {
    gap: [f64; 2],
    pair: [usize; 2],
    by: By,
}

enum By {
    /// The flat foot first of `feet`, each by its faces (normal `n`), over a floor through `floor` with normal `m`; the
    /// others are carried on to it as well ([`with_feet`]). `whole`: no other foot of the part in that plane stands at a
    /// gap of its own, so the part may be moved as it is. `higher`: the other parts under the first foot, each with its
    /// smaller gap ([`over_steps`]), which it is cut off at.
    Foot { feet: Vec<Vec<u32>>, n: P3, floor: P3, m: P3, whole: bool, higher: Vec<(usize, f64)> },
    /// A round hole of `radius` about `centre`, the point of its axis in the flat face (normal `n`)
    /// whose edge `rim` is its mouth, `deep` deep; and the bar in it: its axis' point there, its radius.
    Hole { rim: usize, centre: P3, radius: f64, n: P3, deep: f64, bar: P3, thick: f64 },
    /// The flat end (normal `n`) of a round bar, a cap or a pipe, its outer edge `rim` of radius `thick`
    /// about `at`, `deep` long behind it; and the bore it ends in: its axis' point there, its radius.
    /// `slit`: the edge does not close, as a rolled tube's.
    End { rim: usize, at: P3, thick: f64, n: P3, deep: f64, slit: bool, centre: P3, radius: f64 },
    /// A gap onto a curved face.
    Seat(round_seat::Seat),
}

/// The first curved foot picked in `s` that stands off the part it was cut to fit: that part and the one under it, the
/// foot's faces, a point inside each, and the way its round wall runs down to it.
pub(super) fn curved_foot(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<([usize; 2], Vec<usize>, Vec<Vec3>, P3)> {
    let open = round_seat::open(&picked(s, "line", parts).ok()?, s.all_around, parts)?;
    match open.by {
        By::Seat(round_seat::Seat::Foot { faces, inside, down, .. }) => {
            let down = down.or_else(|| way_down(parts[open.pair[0]].1, &faces))?;
            Some((open.pair, faces, inside, down))
        }
        _ => None,
    }
}

/// The way the flat walls of `body` run down to its curved foot `faces`: along the straight edge between two of them.
fn way_down(body: &Body, faces: &[usize]) -> Option<P3> {
    let edges = body.edge_faces_and_points();
    let own = |f: &u32| faces.contains(&(*f as usize));
    let rim = edges.iter().filter(|(fs, _)| fs.iter().any(own));
    let rim: Vec<P3> = rim.flat_map(|(_, pts)| [pts.first(), pts.last()]).flatten().map(|p| arr(*p)).collect();
    let on = |p: P3| rim.iter().any(|&q| dot(vsub(p, q), vsub(p, q)) <= TOUCH * TOUCH);
    let walls = |fs: &[u32]| !fs.iter().any(own) && fs.iter().all(|&f| body.planar_face(f as usize).is_some());
    edges.iter().filter(|(fs, _)| walls(fs)).find_map(|(_, pts)| {
        let (a, b) = (arr(*pts.first()?), arr(*pts.last()?));
        match (on(a), on(b)) {
            (false, true) => vunit(vsub(b, a)),
            (true, false) => vunit(vsub(a, b)),
            _ => None,
        }
    })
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
        // (a curved foot may lie on its seat along a stretch of the edges welded: the bead is laid there, as it was before
        // that foot was read here, and the user told of the rest)
        Err(TooWide { gap, limit, coped: true }) => {
            return Some(match build_touching(s, parts, task, curved) {
                Ok((mut built, start)) => {
                    let why = format!("it stands up to {gap:.2} mm off, past the {:.2} mm {} allows", limit.mm, limit.source);
                    let open = WeldNotice::Curved(format!("Part of the joint has no bead: {why}."));
                    built.notices.push(if s.all_around { WeldNotice::AroundNotBuilt { why } } else { open });
                    Ok((built, start))
                }
                // (or it opens from a point it touches at: as far as the limit, the user told of the rest, W889)
                Err(_) => match partly_off::to_the_limit(s, parts, limit.mm) {
                    Some(Ok(built)) => Ok((built, None)),
                    Some(Err(why)) if why == WeldBuildRefusal::Picks(NO_INSIDE) => Err(why),
                    _ => Err(FilletRefusal::GapPastStandard { gap, limit: limit.mm, standard: limit.source }.into()),
                },
            });
        }
        // (the side picked may still be near enough: laid alone, the user told why)
        Err(TooWide { gap, limit, .. }) if s.all_around && !round => {
            let alone = WeldSettings { all_around: false, ..s.clone() };
            let why = format!("it stands up to {gap:.2} mm off, past the {:.2} mm {} allows", limit.mm, limit.source);
            return Some(build_touching(&alone, parts, task, curved).map(|(mut built, start)| {
                built.notices.push(WeldNotice::AroundNotBuilt { why });
                (built, start)
            }));
        }
        Err(TooWide { gap, limit, .. }) => {
            // (a round post leaning on its plate: the same)
            if let Some(Ok(built)) = partly_off::to_the_limit(s, parts, limit.mm) {
                return Some(Ok((built, None)));
            }
            return Some(Err(FilletRefusal::GapPastStandard { gap, limit: limit.mm, standard: limit.source }.into()));
        }
    };
    let now = closed.parts(parts);
    let _asking = Asking::start(&now);
    // (on a curved face both sides are each its own bead, as [`super::round_joint`] lays them)
    let laid = if closed.on_round { build_parts(&closed.asked, &now, None, curved) } else { build_touching(&closed.asked, &now, None, curved) };
    match laid {
        Ok((mut built, _)) => {
            let across: Vec<WeldNotice> = closed.pairs.iter().filter_map(|&pair| throat_told(s, &closed.asked, parts, pair, &built)).collect();
            built.notices.extend(closed.told.clone().into_iter().chain(across));
            let laid = |p: P3| built.bodies.iter().any(|bead| distance_within(bead, p, TOUCH) <= TOUCH);
            let bare = closed.left.iter().filter(|foot| !foot.rim.iter().any(|&p| laid(p)));
            let mut told: Vec<WeldNotice> = bare.map(|foot| WeldNotice::Curved(foot.why.clone())).collect();
            told.dedup();
            built.notices.extend(told);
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
    let mut pairs = Vec::new();
    let mut on_round = false;
    let (mut moved, mut seen, mut left): (Vec<usize>, Vec<usize>, Vec<LeftFoot>) = (Vec::new(), Vec::new(), Vec::new());
    let mut stepped: Vec<usize> = Vec::new();
    for _ in 0..=line.len() {
        let now: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
        let line = picked(&asked, "line", &now).ok()?;
        let thick = |of: &[usize]| of.iter().filter_map(|&i| plate_thickness(now[i].1)).reduce(f64::min);
        // (a square coped foot no further off than a fillet bridges is laid across its gap by its own builder)
        let near = |open: &Open| {
            matches!(open.by, By::Seat(round_seat::Seat::Foot { arcs: true, .. }))
                && max_gap(s, thick(&open.pair)).is_none_or(|limit| open.gap[1] <= limit.mm + GAP_SLACK)
        };
        let open = if sides {
            foot_off(true, &line, &moved, &now).filter(|open| open.gap[1] <= TOUCH)
        } else {
            foot_off(s.all_around, &line, &moved, &now)
                .or_else(|| loose_bar(&line, &now))
                .or_else(|| end_in_bore(&line, &now))
                .or_else(|| round_seat::open(&line, s.all_around || s.both_sides || s.side == "other", &now).filter(|open| !near(open)))
        };
        let Some(open) = open else { break };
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
        let most = open.gap[1];
        let least = open.higher().iter().map(|(_, gap)| *gap).fold(open.gap[0], f64::min);
        if most > limit.mm + GAP_SLACK {
            // (too wide everywhere: the refusal further on names it, but not beside a foot carried on to another part)
            // (nor beside one that is still to be, whichever of the parts is picked first)
            let to_come = || {
                let rest: Vec<Picked> = line.iter().filter(|p| p.part != open.pair[1]).copied().collect();
                let other = if named(&[&rest]).len() > 1 { foot_off(s.all_around, &rest, &moved, &now) } else { None };
                other.is_some_and(|other| other.gap[1] <= limit.mm + GAP_SLACK)
            };
            let beside = matches!(open.by, By::Foot { .. }) && (widest.is_some() || to_come());
            // (nor is a pipe in a hole that much wider named further on: only that it stands off)
            let loose = matches!(open.by, By::Seat(round_seat::Seat::Hole { .. }));
            let coped = matches!(open.by, By::Seat(round_seat::Seat::Foot { .. }));
            return (least <= limit.mm + GAP_SLACK || beside || loose).then_some(Err(TooWide { gap: most, limit, coped }));
        }
        // (the far mouth too where that side is welded, unless both mouths are picked, each closed in turn)
        let far = (s.both_sides || s.side == "other") && line.iter().filter(|p| p.part == open.pair[0]).count() < 2 && runs_out(&open, &now);
        let foot = now[open.pair[0]].1;
        let body = close(&mut open, foot, if far { f64::INFINITY } else { leg })?;
        // (the bar carried on to the lower of two parts, less what then lies in the higher one: a step in its foot)
        let mut body = body;
        if !open.higher().is_empty() {
            let cut = open.higher().iter().try_fold(body.clone(), |body, &(part, _)| {
                let cut = solidcraft_kernel::boolean(&body, now[part].1, BoolOp::Cut).ok().flatten()?;
                cut.lumps().is_ok_and(|lumps| lumps.len() < 2).then_some(cut)
            });
            if let Some(cut) = cut {
                body = cut;
            } else if let By::Foot { higher, .. } = &mut open.by {
                higher.clear();
                let why = format!(
                    "One foot stands over two parts, {least:.2} and {most:.2} mm off them, and could not be fitted to both: its bead is laid on \
                     the lower one and may be missing on the higher one. Weld it to each part on its own."
                );
                left.push(LeftFoot { part: open.pair[0], rim: Vec::new(), why });
            }
        }
        // (one bead on each level, and none up the step between them, as over a step of one plate: W567. All around a foot of
        // several walls, as a box section's, along every one of them: its corner clicked was welded alone)
        let rings: Vec<Vec<usize>> = line.iter().map(|p| walls_round(p, &open, &now)).filter(|ring| !ring.is_empty()).collect();
        let bar = rings.iter().any(|ring| ring.iter().all(|&wall| foot.planar_face(wall).is_none()));
        let around = s.all_around && !bar && !rings.is_empty() && !s.both_sides && s.side != "other";
        if bar || around {
            asked.all_around = false;
            stepped.push(open.pair[0]);
        }
        let picks = picks_on(&asked, &clicked, &open, &body, &now, around)?;
        let (gap, thin) = widest.unwrap_or(([f64::INFINITY, 0.0], f64::INFINITY));
        widest = Some(([gap[0].min(least.max(0.0)), gap[1].max(most)], thin.min(thickness.unwrap_or(f64::INFINITY))));
        asked.picks.extend(picks);
        if let By::Foot { feet, n, .. } = &open.by {
            let part = open.pair[0];
            if !seen.contains(&part) {
                seen.push(part);
                left.extend(in_plane(&open, *n, &line, &now));
            }
            if open.gap[1] - open.gap[0] <= CLOSED {
                moved.push(part);
            }
            for foot in feet {
                let rim = rim(now[part].1, foot);
                left.retain(|other| other.part != part || !share_a_point(&other.rim, &rim));
            }
        }
        on_round |= matches!(open.by, By::Seat(_));
        bodies[open.pair[0]] = body;
        pairs.push(open.pair);
    }
    let ([smallest, largest], t) = widest?;
    // (All around is off for the whole weld then: the other feet picked are run round side by side as well, on the arrow side)
    if s.all_around && !asked.all_around {
        let behind = s.both_sides || s.side == "other";
        let now: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
        for joint in fillet_joints(&picked(&asked, "line", &now).ok()?, &now).0 {
            let Some((_, on)) = joint_faces(&joint, &now) else { continue };
            // (a round branch cut to its round run, straight or slanting: its one foot edge goes all the way round)
            if foot_goes_round(&on, &now) {
                continue;
            }
            if on.iter().any(|(part, _, _)| stepped.contains(part)) || super::closed_joint(&joint, &now) {
                continue;
            }
            let ring = if behind { None } else { super::around_foot(&joint, &now) };
            if let Some(ring) = ring.and_then(|ring| super::face_picks(&ring, &now)) {
                asked.picks.entry("line".to_owned()).or_default().extend(ring);
            } else {
                let why = "All around: a part welded beside the one on two levels has a bead only where it was picked. Weld it on its own.";
                left.push(LeftFoot { part: on[0].0, rim: Vec::new(), why: why.to_owned() });
            }
        }
    }
    let told = grown(&mut asked, [smallest, largest], t, leg);
    Some(Ok(Closed { asked, pairs, bodies, told, left, on_round }))
}

/// The legs of fillet `asked` grown by a gap of `smallest` to `largest` where the standard asks it, and what the
/// user is told of it; `t` the thinner part's thickness, `leg` the leg asked.
pub(super) fn grown(asked: &mut WeldSettings, [smallest, largest]: [f64; 2], t: f64, leg: f64) -> Option<WeldNotice> {
    let mut told = None;
    let sizes = Sizes { t, a: fillet_throat(asked), ..Sizes::default() };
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

/// What is left of the throat of the fillet `s` across the gap between the parts `pair`, where that is less than asked (W641).
/// The bead `built`, sized as `asked`, lies on the first of them closed up to the other one: its throat is read from that
/// part's own edge. Where the parts open wider along the joint too, at the place told for that. `None` for a weld sized by
/// its legs, made smaller to fit, or with a size of its own on each side.
/// shortcut: along a straight edge the gap is read at three places, the outer two a twentieth in from its corners.
pub(super) fn throat_told(
    s: &WeldSettings,
    asked: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    built: &BuiltWeld,
) -> Option<WeldNotice> {
    let (Ok(FilletSize::Throat(own)), Ok(FilletSize::Throat(laid))) = (fillet_size(s), fillet_size(asked)) else { return None };
    let smaller = |n: &WeldNotice| matches!(n, WeldNotice::SizeReduced { .. } | WeldNotice::LegCapped { .. });
    if s.sides_apart().is_some() || built.notices.iter().any(smaller) {
        return None;
    }
    let [body, other] = pair.map(|i| parts[i].1);
    let wider = built.notices.iter().filter_map(|n| match n {
        WeldNotice::Fillet(SizeNotice::ThroatThinner { throat, at, .. }) => Some((*throat, *at)),
        _ => None,
    });
    let wider = wider.min_by(|a, b| a.0.total_cmp(&b.0));
    let near_bead = |p: P3| built.bodies.iter().any(|bead| !box_beyond(bead, p, GAP_SLACK));
    let on_bead = |p: P3| built.bodies.iter().any(|bead| distance_within(bead, p, GAP_SLACK) <= GAP_SLACK);
    // (on each edge under the bead: the place, the gap there and what it takes)
    let mut places: Vec<(P3, f64, f64)> = Vec::new();
    for (e, (faces, points)) in body.edge_faces_and_points().into_iter().enumerate() {
        let points: Vec<P3> = match (wider, points.as_slice()) {
            (Some((_, near)), _) => body.closest_to_point(&[], &[e], near).ok().flatten().map(|c| c.to).into_iter().collect(),
            (None, &[a, b]) => [0.05, 0.5, 0.95].map(|t| vadd(arr(a), vscale(vsub(arr(b), arr(a)), t))).to_vec(),
            (None, [_, inner @ .., _]) => inner.iter().map(|&p| arr(p)).collect(),
            _ => continue,
        };
        let points: Vec<Vec3> = points.into_iter().filter(|&p| near_bead(p)).map(Vec3::from).collect();
        let gaps = distances(other, &points);
        let mut open: Vec<(P3, f64)> =
            points.iter().map(|&p| arr(p)).zip(gaps).filter(|(_, gap)| (GAP_SLACK..=DEFAULT_REACH_MM).contains(gap)).collect();
        open.sort_by(|a, b| b.1.total_cmp(&a.1));
        let widest = open.into_iter().filter(|&(p, _)| on_bead(p)).find_map(|(p, gap)| Some((p, gap, taken(body, &faces, p, other)?)));
        places.extend(widest);
    }
    let (closed, (at, gap, lost)) = match wider {
        Some((throat, near)) => {
            let off = |p: P3| to_segment(p, [near; 2]);
            let place = places.into_iter().min_by(|a, b| off(a.0).total_cmp(&off(b.0)))?;
            // (the root lies under that place, down the wall, which leans 45 degrees at most: farther off the parts touch there)
            (off(place.0) <= 2.0 * place.1).then_some((throat, place))?
        }
        None => (laid, places.into_iter().max_by(|a, b| a.2.total_cmp(&b.2))?),
    };
    let throat = closed - lost;
    (own - throat > GAP_SLACK).then_some(WeldNotice::Fillet(SizeNotice::ThroatAcrossGap { joint: 1, throat, asked: own, gap, at }))
}

/// How much less a bead's throat is from `p`, on an edge between `faces` of `body`, than from the corner that body makes closed
/// up to `other`: the one face looks at `other`, and the bead's leg lies along the second one. `None` on any other edge.
fn taken(body: &Body, faces: &[u32], p: P3, other: &Body) -> Option<f64> {
    let &[f, g] = faces else { return None };
    let normal = |face: u32| body.face_normal_at(face as usize, p.into()).ok().flatten();
    let (f, g) = (normal(f)?, normal(g)?);
    let to = Vec3::from(vunit(vsub(nearest_point(other, p)?.1, p))?);
    let (foot, wall) = if lean(f, to) >= lean(g, to) { (f, g) } else { (g, f) };
    if lean(foot, to) < 0.5 {
        return None;
    }
    let down = less_along(to, wall, 1.0)?;
    let hits = other.face_hits_by_ray(p, arr(down)).ok()?;
    let root = hits.first()?;
    let seat = other.face_normal_at(root.face, root.point.into()).ok().flatten()?;
    Some(cad_geom::crowned_face::chord_nearer(wall, seat, root.distance))
}

/// Whether the round joints of fillet `s`, open by a gap, run round once closed as [`over_gap`] closes
/// them: a ring, or the foot of a tilted bar or tube, an ellipse, on its floor all the way round.
pub(super) fn rings(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if !picked(s, "line", parts).is_ok_and(|line| line.iter().any(|p| runs_round(p, parts))) {
        return false;
    }
    let Some(Ok(closed)) = closed_up(s, parts) else { return false };
    let now = closed.parts(parts);
    let _asking = Asking::start(&now);
    if fillet_runs_closed(&closed.asked, &now) {
        return true;
    }
    let Ok(line) = picked(&closed.asked, "line", &now) else { return false };
    let joints = fillet_joints(&line, &now).0;
    !joints.is_empty() && joints.iter().all(|joint| foot_closes(joint, &now))
}

/// Whether `joint` lies along the foot of a round wall whose edge on the flat face closes on itself.
fn foot_closes(joint: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    let Some((pair, on)) = joint_faces(joint, parts) else { return false };
    [0, 1].into_iter().any(|wall| {
        let ((part, side, _), (under, floor, m)) = (on[wall], on[1 - wall]);
        let body = parts[part].1;
        if body.planar_face(side).is_some() || parts[under].1.planar_face(floor).is_none() {
            return false;
        }
        let level = |p: &Vec3| dot(vsub(arr(*p), pair[1 - wall]), m).abs() <= TOUCH;
        let edges = body.edge_faces_and_points();
        let foot: Vec<(usize, &[Vec3])> = edges
            .iter()
            .enumerate()
            .filter(|(_, (fs, pts))| fs.contains(&(side as u32)) && !pts.is_empty() && pts.iter().all(level))
            .map(|(e, (_, pts))| (e, pts.as_slice()))
            .collect();
        let points: Vec<P3> = foot.iter().flat_map(|(_, pts)| pts.iter().map(|&p| arr(p))).collect();
        !foot.is_empty() && edges_close(body, foot.iter().map(|&(e, _)| e)) && all_touch(parts[under].1, &points)
    })
}

/// Whether the bar in the hole of `open` comes out of its far mouth.
fn runs_out(open: &Open, parts: &[(&str, &Body)]) -> bool {
    let By::Hole { n, deep, bar, thick, .. } = open.by else { return false };
    Plane::from_normal(Vec3::from(bar), Vec3::from(n)).is_some_and(|plane| {
        let below = vadd(vadd(bar, vscale(arr(plane.x), thick)), vscale(n, -(deep + OFF_JOINT)));
        distance_within(parts[open.pair[1]].1, below, TOUCH) <= TOUCH
    })
}

/// Whether one of the two faces a joint is `on` is a round wall whose edges on the other part close on themselves. Read off
/// those edges, not across the wall: opposite a slanting branch's near side there is only its run (W918).
fn foot_goes_round(on: &[(usize, usize, P3); 2], parts: &[(&str, &Body)]) -> bool {
    [0, 1].into_iter().any(|wall| {
        let ((part, side, _), (under, _, _)) = (on[wall], on[1 - wall]);
        let body = parts[part].1;
        if body.planar_face(side).is_some() {
            return false;
        }
        let walls = crate::weld_surfacing::whole_face(body, side);
        let of_wall = |f: &u32| walls.contains(&(*f as usize));
        let lies = |points: &[Vec3]| !points.is_empty() && all_touch(parts[under].1, &points.iter().map(|&p| arr(p)).collect::<Vec<_>>());
        let edges = body.edge_faces_and_points();
        let rim = edges.iter().enumerate().filter(|(_, (faces, points))| faces.iter().any(of_wall) && !faces.iter().all(of_wall) && lies(points));
        let rim: Vec<usize> = rim.map(|(edge, _)| edge).collect();
        !rim.is_empty() && edges_close(body, rim)
    })
}

/// Whether a pick is a curved face or edge, as round a tube.
pub(super) fn runs_round(p: &Picked, parts: &[(&str, &Body)]) -> bool {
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
/// no gap to close. `moved`: the parts with a foot carried on already.
fn foot_off(straight: bool, line: &[Picked], moved: &[usize], parts: &[(&str, &Body)]) -> Option<Open> {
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
        // (a foot carried on stands on what is under it, on both levels of a step, whatever else its plane lies over)
        if moved.contains(&a) {
            feet.retain(|&(f, n, _)| own_gap(a, &[f as u32], n, parts).is_none_or(|own| own[0].abs() > touches));
        }
        if feet.is_empty() || (named.len() < 2 && moved.contains(&a)) {
            return None;
        }
        let floors: Vec<Vec<usize>> =
            if named.len() > 1 { named.iter().filter(|&&b| b != a).map(|&b| vec![b]).collect() } else { vec![others_near(a, parts)] };
        floors.into_iter().find_map(|floors| {
            let mut nearest: Option<((bool, f64), Open)> = None;
            for &b in &floors {
                for &(f, n, off) in &feet {
                    if nearest.as_ref().is_none_or(|(far, _)| (false, off) < *far)
                        && let Some(open) = standing(line, [a, b], f, n, parts)
                    {
                        // (of several feet clicked one on a shim comes last: it has no gap to this floor. So does, for a part
                        // clicked by itself, a plate under the sheet it stands on, whichever is first in the design)
                        let choice = named.len() < 2 || line.iter().filter(|p| p.part == a).count() > 1;
                        let shimmed = choice && own_gap(a, &[f as u32], n, parts).is_some_and(|own| own[0] + CLOSED < open.gap[0]);
                        if nearest.as_ref().is_none_or(|(far, _)| (shimmed, off) < *far) {
                            nearest = Some(((shimmed, off), open));
                        }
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
        // (a place past the reach of the part's box is past its reach)
        let close: Vec<Vec3> = samples.iter().copied().filter(|&p| !box_beyond(under, arr(p), DEFAULT_REACH_MM)).collect();
        let mut near: Vec<(f64, P3)> = distances(under, &close).into_iter().zip(close.iter().map(|&p| arr(p))).collect();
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
    let by = By::Foot { feet: vec![vec![face as u32]], n, floor, m, whole: true, higher: Vec::new() };
    over.then_some(Open { gap: [least, most], pair: [a, b], by })
}

/// The point where the axis through `origin` meets the plane through `q` with normal `n`.
fn axis_at(origin: P3, axis: P3, q: P3, n: P3) -> P3 {
    vadd(origin, vscale(axis, dot(vsub(q, origin), n) / dot(axis, n)))
}

/// The round hole whose mouth the face `cone` of `body` breaks, a chamfer about the hole's own axis: its wall, a point of
/// that axis, the way it runs and the radius. `None` for any other face.
fn under_chamfer(body: &Body, edges: &[(Vec<u32>, Vec<Vec3>)], cone: u32) -> Option<(u32, P3, P3, f64)> {
    let Some(FaceSurface::Cone { apex, axis, .. }) = face_surface(body, cone as usize) else { return None };
    let about = (apex, axis.vec());
    let mut beside = edges.iter().filter(|(fs, _)| fs.contains(&cone)).flat_map(|(fs, _)| fs.iter().copied());
    beside.find_map(|wall| match face_surface(body, wall as usize) {
        Some(FaceSurface::Cylinder { origin, axis, radius }) if cad_geom::about_line::same_line((origin, axis.vec()), about, 1e-6, TOUCH) => {
            Some((wall, arr(origin), arr(axis.vec()), radius))
        }
        _ => None,
    })
}

/// The first round hole of a part, its mouth in a flat face, or a chamfer's rim there, that a round bar runs into square to that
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
            // (`side`: the face at the mouth, the hole's `wall` or the chamfer over it)
            let mouth = [(f, g), (g, f)].into_iter().find_map(|(f, g)| {
                let n = flat(body, f as usize)?;
                let (wall, origin, axis, bore) = match face_surface(body, g as usize)? {
                    FaceSurface::Cylinder { origin, axis, radius } => (g, arr(origin), arr(axis.vec()), radius),
                    FaceSurface::Cone { .. } => under_chamfer(body, &edges, g)?,
                    _ => return None,
                };
                Some((n, [g, wall], origin, axis, bore))
            });
            let Some((n, [side, wall], origin, axis, bore)) = mouth.filter(|&(n, _, _, axis, _)| square(axis, n)) else { continue };
            let chamfered = side != wall;
            // (the chamfer's own face clicked is no hole's mouth)
            if chamfered && !on_b.is_empty() && !on_b.iter().any(|p| picks_it(p) && (p.edge || p.index != side as usize)) {
                continue;
            }
            let centre = axis_at(origin, axis, q, n);
            // (as wide as the flat face begins)
            let radius = if chamfered { to_segment(q, [centre; 2]) } else { bore };
            // (its wall looks at its own axis: a hole, no boss)
            if on_face(body, side as usize, q, TOUCH).is_none_or(|(_, out)| dot(out, vsub(q, centre)) >= 0.0) {
                continue;
            }
            let Some(plane) = Plane::from_normal(Vec3::from(centre), Vec3::from(n)) else { continue };
            let (x, y) = (arr(plane.x), arr(plane.y));
            let ways = [x, y, vscale(x, -1.0), vscale(y, -1.0)];
            for (c, face) in bars.iter().flat_map(|&c| (0..parts[c].1.face_count()).map(move |face| (c, face))) {
                let bar = parts[c].1;
                let Some(FaceSurface::Cylinder { origin, axis, radius: thick }) = face_surface(bar, face) else { continue };
                if !square(arr(axis.vec()), n) || thick >= radius || thick > bore + GAP_SLACK {
                    continue;
                }
                let at = axis_at(arr(origin), arr(axis.vec()), centre, n);
                let off = to_segment(at, [centre; 2]);
                let gap = if chamfered {
                    // (from the bar at the face to the plate, which is nearest down the chamfer, as round a post there: W545)
                    let towards = vunit(vsub(at, centre)).unwrap_or(x);
                    let roots = [thick, -thick].map(|by| Vec3::from(vadd(at, vscale(towards, by))));
                    distances(body, &roots).into_iter().fold([f64::INFINITY, 0.0], |[lo, hi], d| [lo.min(d), hi.max(d)])
                } else {
                    [radius - thick - off, radius - thick + off]
                };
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

/// Whether flat sides and round ones rise from the foot faces `feet` of `body`, as a box section's with its rounded corners.
fn round_and_flat_sides(body: &Body, feet: &[u32]) -> bool {
    let edges = body.edge_faces_and_points();
    let beside = edges.iter().filter(|(fs, _)| fs.iter().any(|f| feet.contains(f))).flat_map(|(fs, _)| fs.iter()).filter(|f| !feet.contains(f));
    let flats: Vec<bool> = beside.map(|&side| body.planar_face(side as usize).is_some()).collect();
    flats.contains(&true) && flats.contains(&false)
}

/// The feet of `body` in the plane of its flat face `face`, each by its faces ([`super::open_foot::in_one_plane`]), the one
/// with that face first.
fn feet_in_plane(body: &Body, face: u32) -> Vec<Vec<u32>> {
    let edges = body.edge_faces_and_points();
    let one = |foot: u32| super::open_foot::in_one_plane(body, &edges, foot);
    let mut feet = vec![one(face)];
    let others: Vec<usize> = (0..body.face_count()).filter(|&f| !feet.iter().flatten().any(|&g| g as usize == f)).collect();
    for f in body.faces_flush_with(face as usize, &others).unwrap_or_default() {
        if !feet.iter().flatten().any(|&g| g as usize == f) {
            feet.push(one(f as u32));
        }
    }
    feet
}

/// How far the foot `foot` (its faces, normal `n`) of part `a` stands off what is right under it, at the least and the most.
/// `None` over nothing within reach.
fn own_gap(a: usize, foot: &[u32], n: P3, parts: &[(&str, &Body)]) -> Option<[f64; 2]> {
    let near = others_near(a, parts);
    let on = |b: usize| foot.iter().filter_map(move |&f| standing(&[], [a, b], f as usize, n, parts)).map(|open| open.gap);
    near.into_iter().flat_map(on).min_by(|x, y| x[0].total_cmp(&y[0]))
}

impl Open {
    /// The parts under a foot that lie higher than the one it is carried on to, each with its gap.
    fn higher(&self) -> &[(usize, f64)] {
        if let By::Foot { higher, .. } = &self.by { higher } else { &[] }
    }
}

/// The parts that the level foot `foot` (its faces, normal `n`) of part `a` stands over, each as [`standing`] reads it: of
/// those picked in `line`, or where that names no other, of those within `reach`. Not one it only ends beside, nor one
/// under another part all over (a plate under the sheet it stands on).
fn under(a: usize, foot: &[u32], n: P3, line: &[Picked], reach: f64, parts: &[(&str, &Body)]) -> Vec<Open> {
    let named = named(&[line]);
    let others: Vec<usize> = if named.len() < 2 { others_near(a, parts) } else { named.into_iter().filter(|&b| b != a).collect() };
    let body = parts[a].1;
    let over = |f: u32, open: &Open| {
        let Some(middle) = inner_point(body, f as usize) else { return false };
        // (from a little inside the foot's edge)
        let inside = |p: P3| vadd(vscale(p, 0.95), vscale(middle, 0.05));
        let down = |p: P3| vadd(p, vscale(n, open.gap[1]));
        let covered = |p: P3| {
            let from = vsub(p, vscale(n, TOUCH));
            let above = |b: usize| parts[b].1.face_hits_by_ray(from, n).is_ok_and(|hits| hits.iter().any(|hit| hit.distance < open.gap[1]));
            others_near(a, parts).into_iter().any(|b| b != open.pair[1] && above(b))
        };
        let on = |p: P3| distance_within(parts[open.pair[1]].1, down(p), TOUCH) <= TOUCH && !covered(p);
        rim(body, &[f]).into_iter().any(|p| on(inside(p)))
    };
    let picked_there = |b: usize| line.iter().any(|p| p.part == b);
    let of = |&b: &usize| {
        foot.iter().find_map(|&f| {
            let open = standing(line, [a, b], f as usize, n, parts)?;
            (open.gap[1] - open.gap[0] <= CLOSED && (picked_there(b) || open.gap[1] <= reach) && over(f, &open)).then_some(open)
        })
    };
    others.iter().filter_map(of).collect()
}

/// `open`, a level foot, over the lowest of the parts right under it, the others in its `higher`: carried on to the first one
/// found alone it was pushed into the higher one or stood off the lower, where the bead was missing, untold (W584).
fn over_steps(mut open: Open, line: &[Picked], reach: f64, parts: &[(&str, &Body)]) -> Open {
    let [a, b] = open.pair;
    let found = match &open.by {
        By::Foot { feet, n, .. } if open.gap[1] - open.gap[0] <= CLOSED => feet.first().and_then(|foot| foot.first()).map(|&face| (face, *n)),
        _ => None,
    };
    let Some((face, n)) = found else { return open };
    let body = parts[a].1;
    let foot = super::open_foot::in_one_plane(body, &body.edge_faces_and_points(), face);
    let mut floors: Vec<Open> = under(a, &foot, n, line, reach, parts).into_iter().filter(|other| other.pair[1] != b).collect();
    if floors.iter().all(|other| (other.gap[1] - open.gap[1]).abs() <= CLOSED) {
        return open;
    }
    floors.push(open);
    let deepest = floors.iter().map(|floor| floor.gap[1]).fold(0.0, f64::max);
    let lies = |floor: &Open| deepest - floor.gap[1] <= CLOSED;
    let steps: Vec<(usize, f64)> = floors.iter().filter(|floor| !lies(floor)).map(|floor| (floor.pair[1], floor.gap[1])).collect();
    let at = floors.iter().position(lies).unwrap_or_default();
    open = floors.swap_remove(at);
    if let By::Foot { higher, .. } = &mut open.by {
        *higher = steps;
    }
    open
}

/// `open` with every foot of its part that is carried on to the floor: the one found, all its faces, and of a part that
/// stands level its other feet in the same plane that stand as far off what is under them, as they would all touch it. Only
/// the foot nearest the click was: a second one clicked, and lengths past the opening, had no bead and no word (W584). One
/// over a lower part, or on a shim, keeps the gap it has, and so does one over a step.
fn with_feet(mut open: Open, line: &[Picked], reach: f64, parts: &[(&str, &Body)]) -> Open {
    let (a, [least, most]) = (open.pair[0], open.gap);
    if let By::Foot { feet, n, whole, .. } = &mut open.by
        && let Some(&face) = feet.first().and_then(|foot| foot.first())
    {
        let mut all = feet_in_plane(parts[a].1, face).into_iter();
        *feet = all.next().into_iter().collect();
        let as_far = |gap: [f64; 2]| most - least <= CLOSED && gap.iter().all(|gap| (gap - least).abs() <= CLOSED);
        for foot in all {
            match own_gap(a, &foot, *n, parts) {
                Some(gap) if as_far(gap) && under(a, &foot, *n, line, reach, parts).iter().all(|floor| as_far(floor.gap)) => feet.push(foot),
                Some(_) => *whole = false,
                None => {}
            }
        }
    }
    open
}

/// The points of the edges of the foot `foot` (its faces) of `body`.
fn rim(body: &Body, foot: &[u32]) -> Vec<P3> {
    let edges = body.edge_faces_and_points();
    edges.iter().filter(|(fs, _)| fs.iter().any(|f| foot.contains(f))).flat_map(|(_, pts)| pts).map(|&p| arr(p)).collect()
}

/// Whether two feet by their edges' points are one, or meet.
fn share_a_point(one: &[P3], two: &[P3]) -> bool {
    one.iter().any(|&p| two.iter().any(|&q| to_segment(p, [q; 2]) <= TOUCH))
}

/// The walls all round a foot of `open` over a step, from the one that `p` picks, by itself or by its edge on the foot: those
/// whose edges there meet end to end, so not the inside of a tube. None for a foot on one level or another part's pick.
fn walls_round(p: &Picked, open: &Open, parts: &[(&str, &Body)]) -> Vec<usize> {
    let By::Foot { feet, higher, .. } = &open.by else { return Vec::new() };
    if higher.is_empty() || p.part != open.pair[0] {
        return Vec::new();
    }
    let edges = parts[p.part].1.edge_faces_and_points();
    let of_feet = |f: &u32| feet.iter().any(|foot| foot.contains(f));
    let side = |(edge, (faces, points)): (usize, &(Vec<u32>, Vec<Vec3>))| {
        let wall = faces.iter().find(|f| !of_feet(f)).filter(|_| faces.iter().any(of_feet))?;
        Some((edge, *wall as usize, [arr(*points.first()?), arr(*points.last()?)]))
    };
    let mut rest: Vec<(usize, usize, [P3; 2])> = edges.iter().enumerate().filter_map(side).collect();
    let picked = |&(edge, wall, _): &(usize, usize, [P3; 2])| if p.edge { edge == p.index } else { wall == p.index };
    let mut ring: Vec<(usize, usize, [P3; 2])> = rest.iter().copied().filter(picked).collect();
    let mut next = 0;
    while let Some(&(_, _, ends)) = ring.get(next) {
        next += 1;
        let (meet, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(_, _, own)| share_a_point(&ends, own));
        ring.extend(meet.into_iter().filter(|side| !ring.contains(side)).collect::<Vec<_>>());
        rest = others;
    }
    let mut walls: Vec<usize> = ring.into_iter().map(|(_, wall, _)| wall).collect();
    walls.sort_unstable();
    walls.dedup();
    walls
}

/// Where the edges of the wall `wall` of part `a` lie on one of the parts `floors` once its foot, of normal `n`, is fitted
/// to them (`body`): one a level. `None` where the wall gives no point to find it again by: not one level, the other untold.
fn arcs_on(a: &Body, wall: usize, body: &Body, n: P3, floors: &[&Body]) -> Option<Vec<P3>> {
    let now = body.face_within(inner_point(a, wall)?.into(), TOUCH).ok().flatten();
    let Some(walls) = now.map(|wall| crate::weld_surfacing::whole_face(body, wall)) else { return Some(Vec::new()) };
    let foot = |f: &u32| flat(body, *f as usize).is_some_and(|m| dot(m, n) > 1.0 - 1e-9);
    let of_wall = |fs: &[u32]| fs.iter().any(|f| walls.contains(&(*f as usize))) && fs.iter().any(foot);
    let lies = |pts: &[Vec3]| pts.iter().any(|&p| floors.iter().any(|floor| distance_within(floor, arr(p), TOUCH) <= TOUCH));
    let edges = body.edge_faces_and_points();
    let on = edges.iter().enumerate().filter(|(_, (fs, pts))| of_wall(fs) && lies(pts));
    Some(on.filter_map(|(edge, _)| solidcraft_kernel::edge_middle(body, edge).ok().flatten().map(arr)).collect())
}

/// Every foot in the plane of the one `open` found that stands over another part, with what is told if it stays bare: one
/// that a pick of `line` means, or over a part the weld is on. Any other is no matter of this weld: a foot on a base plate
/// of its own may have one of its own. Nothing is told over a gap that counts as none.
fn in_plane(open: &Open, n: P3, line: &[Picked], parts: &[(&str, &Body)]) -> Vec<LeftFoot> {
    let (By::Foot { feet, .. }, part) = (&open.by, open.pair[0]) else { return Vec::new() };
    if open.gap[1] <= TOUCH {
        return Vec::new();
    }
    let Some(&face) = feet.first().and_then(|foot| foot.first()) else { return Vec::new() };
    let body = parts[part].1;
    let all = feet_in_plane(body, face);
    let edges = body.edge_faces_and_points();
    let far = |foot: &[u32], q: P3| {
        let of_foot = edges.iter().filter(|(fs, _)| fs.iter().any(|f| foot.contains(f)));
        of_foot.flat_map(|(_, pts)| pts.windows(2)).map(|w| to_segment(q, [arr(w[0]), arr(w[1])])).fold(f64::INFINITY, f64::min)
    };
    let meant = |q: P3| (0..all.len()).min_by(|&i, &j| far(&all[i], q).total_cmp(&far(&all[j], q)));
    let clicked: Vec<usize> = line.iter().filter(|p| p.part == part).filter_map(|p| meant(p.at?)).collect();
    let on: Vec<usize> = line.iter().map(|p| p.part).filter(|&p| p != part).chain([open.pair[1]]).collect();
    let left = |(k, foot): (usize, &Vec<u32>)| {
        let near = |&b: &usize| foot.iter().any(|&f| standing(&[], [part, b], f as usize, n, parts).is_some());
        if !clicked.contains(&k) && !on.iter().any(near) {
            return None;
        }
        let [_, own] = own_gap(part, foot, n, parts)?;
        let gap = open.gap[1];
        let why = if own <= TOUCH {
            format!("it stands on a part that was not picked, and the one welded {gap:.2} mm off")
        } else if (own - gap).abs() <= CLOSED {
            format!("it could not be carried on over the {gap:.2} mm under it")
        } else {
            format!("it stands {own:.2} mm off what is under it, and the one welded {gap:.2} mm")
        };
        let why = format!("Another foot of the same part has no bead: {why}. Weld it on its own.");
        Some(LeftFoot { part, rim: rim(body, foot), why })
    };
    all.iter().enumerate().filter_map(left).collect()
}

/// `body` with its `feet`, each by its faces, carried on over `gap` to the floor `[n, floor, m]` as [`By::Foot`] has it.
/// `whole`: the part may be moved as it is.
fn carried_on(body: &Body, feet: &[Vec<u32>], [least, most]: [f64; 2], [n, floor, m]: [P3; 3], whole: bool) -> Option<Body> {
    let faces: Vec<u32> = feet.iter().flatten().copied().collect();
    let on: Vec<Vec3> = faces.iter().map(|&f| inner_point(body, f as usize).map(Vec3::from)).collect::<Option<_>>()?;
    if most - least <= CLOSED {
        // (a bent sheet's end, a face for each leg and each bend, its walls upright: moved whole, its faces as
        // exact as they are; round its end carried on face by face the kernel made no ring. So is a box section: its rounded
        // corners were no cylinders any more, and had no bead, W755)
        if whole && (feet.first()?.len() > 1 || round_and_flat_sides(body, &faces)) && upright(body, &faces, n) {
            return solidcraft_kernel::transform(body, Vec3::from(vscale(n, most)), Vec3::ZERO, Vec3::from(n), 0.0).ok();
        }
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

/// `body` with gap `open` closed for a fillet of `leg`: its foot carried on to the floor, or its hole's
/// mouth filled up to the bar, or its end widened to the bore's wall. Feet the kernel cannot carry on beside the one
/// found are left out of `open`.
fn close(open: &mut Open, body: &Body, leg: f64) -> Option<Body> {
    let [least, most] = open.gap;
    match open.by {
        By::Foot { ref mut feet, n, floor, m, whole, .. } => {
            let made = carried_on(body, feet, open.gap, [n, floor, m], whole);
            if made.is_some() || feet.len() < 2 {
                return made;
            }
            // (the kernel moves all the faces asked or none: the foot found, and each other one that goes with it)
            let mut made = None;
            let mut kept: Vec<Vec<u32>> = Vec::new();
            for foot in std::mem::take(feet) {
                kept.push(foot);
                match carried_on(body, &kept, open.gap, [n, floor, m], false) {
                    Some(body) => made = Some(body),
                    None if kept.len() < 2 => return None,
                    None => {
                        kept.pop();
                    }
                }
            }
            *feet = kept;
            made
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
        By::Seat(ref seat) => seat.close(body),
    }
}

/// The picks of `asked` on the part `open` changes, found again on it as closed (`body`): a foot's edge
/// has moved to the floor, a hole's mouth and a bar's end edge are gone and named by the two faces of the
/// joint there.
/// `around`: of a wall of a foot over a step, the edges of all its walls ([`walls_round`]).
fn picks_on(
    asked: &WeldSettings,
    line: &[Picked],
    open: &Open,
    body: &Body,
    parts: &[(&str, &Body)],
    around: bool,
) -> Option<Vec<(String, Vec<WeldPick>)>> {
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
    let faced = line.iter().any(|p| p.part != changed && !p.edge);
    let moved = |p: &Picked, start: bool| -> Option<Vec<WeldPick>> {
        let q = p.at?;
        match open.by {
            By::Foot { ref feet, n, floor, m, ref higher, .. } => {
                let of_feet = |f: &u32| feet.iter().any(|foot| foot.contains(f));
                let on_foot = if p.edge { edges.get(p.index)?.0.iter().any(of_feet) } else { of_feet(&(p.index as u32)) };
                // a round wall over a step, by its edge or by itself: its edge on each level. (With the parts under it picked by
                // their faces the wall names both)
                let round = |f: usize| parts[changed].1.planar_face(f).is_none();
                let wall = if p.edge { edges.get(p.index)?.0.iter().find(|f| !of_feet(f)).map(|&f| f as usize) } else { Some(p.index) };
                let wall = wall.filter(|&wall| !higher.is_empty() && !start && on_foot == p.edge && round(wall) && (p.edge || !faced));
                let mut walls = if around && !start { walls_round(p, open, parts) } else { Vec::new() };
                if walls.is_empty() {
                    walls.extend(wall);
                }
                let floors: Vec<&Body> = higher.iter().map(|(part, _)| *part).chain([other]).map(|part| parts[part].1).collect();
                let mut on_levels: Vec<P3> = Vec::new();
                for wall in walls {
                    let arcs = arcs_on(parts[changed].1, wall, body, n, &floors)?;
                    on_levels.extend(arcs.into_iter().filter(|at| !on_levels.contains(at)).collect::<Vec<_>>());
                }
                if !on_levels.is_empty() {
                    return on_levels.into_iter().map(|at| pick(changed, true, at)).collect();
                }
                let by = if on_foot { dot(vsub(floor, q), m) / dot(n, m) } else { 0.0 };
                let mut levels = std::iter::once(by).chain(higher.iter().filter(|_| on_foot).map(|(_, gap)| *gap));
                Some(vec![levels.find_map(|by| pick(p.part, p.edge, vadd(q, vscale(n, by))))?])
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
            By::Seat(ref seat) => {
                let rim = if p.edge { edges.get(p.index).filter(|(faces, _)| seat.moves(faces)) } else { None };
                let Some((_, points)) = rim else { return Some(vec![pick(p.part, p.edge, q)?]) };
                let made = |(index, at): (usize, P3)| WeldPick {
                    point: None,
                    edge: Some(at),
                    face: None,
                    body: Some(parts[changed].0.to_owned()),
                    index: Some(index),
                    name: None,
                    from_edges: None,
                    source: None,
                };
                Some(round_seat::rim_now(points, q, [body, parts[other].1], start)?.into_iter().map(made).collect())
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
                picks.extend(moved(p, kind == "start")?);
            } else {
                picks.push(old.clone());
            }
        }
        out.push((kind.to_owned(), picks));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{By, Open, close};
    use crate::weld_motion_tests::block;
    use solidcraft_kernel::BoolOp;

    /// W584: a bracket 0.5 mm up on two feet 10 x 10, both to be carried on, one of them a face the kernel has no point
    /// in: it refuses the two together. The foot clicked is carried on alone, 10 x 10 x 0.5 = 50 mm3 more, and the other
    /// left out, so that it is told.
    #[test]
    fn a_foot_that_cannot_be_carried_on_leaves_the_one_clicked_w584() {
        let opening = block([10.0, -1.0, -1.0], [30.0, 11.0, 20.0]);
        let bracket = solidcraft_kernel::boolean(&block([0.0, 0.0, 0.5], [40.0, 10.0, 30.0]), &opening, BoolOp::Cut).unwrap().unwrap();
        let foot = |x: f64| vec![bracket.nearest_face([x, 5.0, 0.5].into()).unwrap().1 as u32];
        let volume = |body: &solidcraft_kernel::Body| body.volume_at(1e-9).unwrap();
        for (other, more, kept) in [(foot(35.0), 100.0, 2), (vec![bracket.face_count() as u32], 50.0, 1)] {
            let (n, m, higher) = ([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], Vec::new());
            let by = By::Foot { feet: vec![foot(5.0), other], n, floor: [0.0; 3], m, whole: true, higher };
            let mut open = Open { gap: [0.5; 2], pair: [0, 1], by };
            let closed = close(&mut open, &bracket, 5.0).unwrap();
            assert!((volume(&closed) - volume(&bracket) - more).abs() < 1e-6, "{kept} feet: {}", volume(&closed) - volume(&bracket));
            assert!(matches!(&open.by, By::Foot { feet, .. } if feet.len() == kept));
        }
    }

    /// W684: a post 20 x 20 drawn 100 long, 0.5 up, and cut off at 60 by a plane: the cut end is small in that plane (its lines
    /// 0.07 of twice the post's 103 off the middle, 15 and more, the end 10), so the kernel has a point in no face of the post.
    /// Its foot is carried on all the same: 20 x 20 x 0.5 = 200 mm3 more.
    #[test]
    fn a_post_cut_off_by_a_plane_is_carried_on_to_its_floor_w684() {
        use solidcraft_geom::PlaneGeom as _;
        let at = solidcraft_kernel::api::Plane::from_normal([10.0, 10.0, 60.0].into(), [0.0, 0.0, 1.0]).unwrap();
        let post = solidcraft_kernel::half_space(&block([0.0, 0.0, 0.5], [20.0, 20.0, 100.0]), &at, false).unwrap().0.unwrap();
        let foot = vec![post.nearest_face([10.0, 10.0, 0.5].into()).unwrap().1 as u32];
        let by = By::Foot { feet: vec![foot], n: [0.0, 0.0, -1.0], floor: [0.0; 3], m: [0.0, 0.0, 1.0], whole: true, higher: Vec::new() };
        let closed = close(&mut Open { gap: [0.5; 2], pair: [0, 1], by }, &post, 5.0).unwrap();
        let more = closed.volume_at(1e-9).unwrap() - post.volume_at(1e-9).unwrap();
        assert!((more - 200.0).abs() < 1e-6, "{more}");
    }
}
