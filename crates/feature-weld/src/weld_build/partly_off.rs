//! A fillet round a foot that rests on a face and stands off the rounded edge beside it (B17-7: a round
//! tube 56 to 60 mm wide on a 60 mm box section with 8 mm corners). The builders of beads round a tube
//! want a foot that lies on the other part all along, so for them alone the foot is carried on down to
//! the other part, as over a gap ([`super::carried`]). The parts are only read and nothing moves. The
//! bead lies where the wall carried on meets the other part, the root under it left open, both legs
//! grown by the widest gap and the user told. Where the other part falls away further than the document's
//! standard lets a fillet bridge, the bead stops, in an ISO document at the size asked ([`grows`]), and the
//! user is told how much of the foot has none ([`bare_told`]). The rest is a flare-bevel groove, a
//! Butt weld's ([`super::foot_flare`]), which the notice says where one builds there.
//! So does the bead of a round foot that opens past that limit because it leans on a flat face, or was cut to fit
//! a round part and stands wedged on it ([`to_the_limit`], W889).

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp};

use super::{
    Asking, BuiltWeld, NO_INSIDE, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, boxes_beyond, carried, curved, distance_within,
    distances, dot, edge_samples, fillet_leg, lengths, named, other_side_added, picked, plate_thickness, round_joint, run_length, vscale, vsub,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::{GapLimit, max_gap};
use crate::weld_plug::inner_point;
use crate::weld_surfacing::whole_face;
use crate::weld_tolerance::Family;

const IN_LENGTHS: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet(
    "lengths, or a start and an end, on a fillet round a foot that stands partly off a rounded edge: weld it along its whole length",
);

/// A foot that lies on another part along one stretch of its rim and stands off it along another.
struct Foot {
    part: usize,
    /// The part it stands on.
    floor: usize,
    /// Its faces, and a point inside each it is carried on by.
    faces: Vec<u32>,
    inside: Vec<Vec3>,
    /// A point of it where it is flat, its height told along `down`; `None` for one cut to a round part.
    level: Option<[f64; 3]>,
    /// The way it looks, or its round wall runs down to it.
    down: [f64; 3],
    /// The round walls picked over it, and its other round walls (a tube's other skin).
    walls: Vec<usize>,
    others: Vec<usize>,
}

/// An edge of the foot carried on that lies on the other part.
struct Root {
    edge: usize,
    at: [f64; 3],
    ends: [[f64; 3]; 2],
    /// How far under the foot it runs at its lowest.
    gap: f64,
    /// Its length as seen along the foot.
    length: f64,
}

impl Root {
    fn ends_at(&self, p: [f64; 3]) -> bool {
        self.ends.iter().any(|&q| run_length([p, q]) <= TOUCH)
    }
}

/// An edge of the foot carried on that goes straight down a side of the other part.
struct Step {
    top: [f64; 3],
    bottom: [f64; 3],
    /// That side, where it is flat.
    side: Option<usize>,
}

/// Whether `from`, one of the lower roots `open`, lies on a lower level of the other part, which the foot goes on
/// over: all the `steps` that lead down to it, and to the roots it runs on into, go down one flat side. Between two
/// sides it is the floor of a slot or a notch, however shallow, and in a round one that of a hole: an opening in
/// the joint, where the bead stops and starts again (AlexanderMech, 24 Dec 2026).
fn one_level(from: &Root, open: &[Root], steps: &[Step]) -> bool {
    let mut level = vec![from];
    let mut next = 0;
    while let Some(&one) = level.get(next) {
        let more: Vec<&Root> = open.iter().filter(|r| r.ends.iter().any(|&p| one.ends_at(p)) && !level.iter().any(|l| l.edge == r.edge)).collect();
        level.extend(more);
        next += 1;
    }
    let mut sides = steps.iter().filter(|step| level.iter().any(|r| r.ends_at(step.bottom))).map(|step| step.side);
    let first = sides.next().flatten();
    first.is_some() && sides.all(|side| side == first)
}

/// The fillet `s` round such a foot. `None` for every other joint.
pub(super) fn fillet(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    if s.weld_type != "fillet" {
        return None;
    }
    on_foot(s, parts, &foot(&picked(s, "line", parts).ok()?, parts, s.all_around, TOUCH)?)
}

/// The fillet `s` round a foot that opens past what a fillet may bridge (`limit` mm) along part of its rim, laid as
/// far as that limit: a round post leaning on its plate, a branch cut to fit its run and standing wedged on it
/// (AlexanderMech, 22 Dec: "stop at the iso limit"). `None` for every other joint.
pub(super) fn to_the_limit(s: &WeldSettings, parts: &[(&str, &Body)], limit: f64) -> Option<Result<BuiltWeld>> {
    if s.weld_type != "fillet" {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let foot = coped(s, &line, parts).or_else(|| foot(&line, parts, s.all_around, limit))?;
    if foot.others.is_empty() && s.side == "other" && !s.both_sides {
        return Some(Err(WeldBuildRefusal::Picks(NO_INSIDE)));
    }
    on_foot(s, parts, &foot)
}

/// [`super::no_other_side`] of such a foot that is cut to fit the part under it. `None` for every other joint.
pub(super) fn no_other_side(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Option<&'static str>> {
    let foot = coped(s, &picked(s, "line", parts).ok()?, parts)?;
    Some(foot.others.is_empty().then_some(NO_INSIDE))
}

/// The foot picked in `line`, round or square, that is cut to fit the part under it.
fn coped(s: &WeldSettings, line: &[Picked], parts: &[(&str, &Body)]) -> Option<Foot> {
    let ([part, floor], own, inside, down) = carried::curved_foot(s, parts)?;
    let body = parts[part].1;
    let faces: Vec<u32> = own.iter().filter_map(|&f| u32::try_from(f).ok()).collect();
    let edges = body.edge_faces_and_points();
    // each edge of the foot, and the wall over it
    let mut rim: Vec<(usize, usize)> = Vec::new();
    for (e, (fs, _)) in edges.iter().enumerate() {
        if let (true, Some(&wall)) = (fs.iter().any(|f| faces.contains(f)), fs.iter().find(|f| !faces.contains(f))) {
            rim.push((e, wall as usize));
        }
    }
    let square = rim.iter().any(|&(_, wall)| body.planar_face(wall).is_some());
    let picks_it = |e: usize, wall: usize| line.iter().any(|p| p.part == part && if p.edge { p.index == e } else { p.index == wall });
    let mut walls: Vec<usize> = rim.iter().filter(|&&(e, wall)| picks_it(e, wall)).flat_map(|&(_, wall)| whole_face(body, wall)).collect();
    walls.sort_unstable();
    walls.dedup();
    if walls.is_empty() {
        return None;
    }
    // (all around a square foot: every wall its rim runs on into, not those of its hollow)
    let run_on = |walls: &mut Vec<usize>| {
        let ends = |e: usize| edges[e].1.first().zip(edges[e].1.last()).map(|(a, b)| [arr(*a), arr(*b)]);
        let meet = |a: usize, b: usize| ends(a).zip(ends(b)).is_some_and(|(a, b)| a.iter().any(|&p| b.iter().any(|&q| run_length([p, q]) <= TOUCH)));
        let next = |walls: &[usize]| {
            let beside = |e: usize| rim.iter().any(|&(own, wall)| walls.contains(&wall) && meet(e, own));
            rim.iter().find(|&&(e, wall)| !walls.contains(&wall) && beside(e)).map(|&(_, wall)| wall)
        };
        while let Some(wall) = next(walls) {
            walls.push(wall);
        }
    };
    if square && s.all_around {
        run_on(&mut walls);
    }
    let mut others: Vec<usize> = if square {
        // straight in through the wall, as on any standing part: its hollow's wall, or a solid one's far wall
        let behind = |&wall: &usize| {
            let out = body.face_plane_normal(wall).ok().flatten()?.value;
            let from = vsub(inner_point(body, wall)?, vscale(out, 0.01));
            let hits = body.face_hits_by_ray(from, vscale(out, -1.0)).ok()?;
            // (low on the wall the saddle under a solid one lies in the way: past it)
            let over_rim = |face: usize| rim.iter().any(|&(_, own)| own == face);
            let far = hits.iter().filter(|hit| hit.distance > 0.01 && over_rim(hit.face));
            let far = far.min_by(|a, b| a.distance.total_cmp(&b.distance))?.face;
            (!walls.contains(&far)).then_some(far)
        };
        let mut far: Vec<usize> = walls.iter().filter_map(behind).collect();
        if s.all_around {
            run_on(&mut far);
        }
        far
    } else {
        rim.iter().map(|&(_, wall)| wall).filter(|wall| !walls.contains(wall)).collect()
    };
    others.sort_unstable();
    others.dedup();
    Some(Foot { part, floor, faces, inside, level: None, down, walls, others })
}

/// The fillet `s` round `foot`.
fn on_foot(s: &WeldSettings, parts: &[(&str, &Body)], foot: &Foot) -> Option<Result<BuiltWeld>> {
    let thickness = [foot.part, foot.floor].iter().filter_map(|&i| plate_thickness(parts[i].1)).reduce(f64::min);
    let limit = max_gap(s, thickness)?;
    let reached = carried_on(foot, parts, limit.mm)?;
    let side = |walls: &[usize]| laid(s, parts, foot, &reached, walls, (&limit, thickness));
    if !s.both_sides && s.side == "other" {
        return if foot.others.is_empty() { None } else { side(&foot.others) };
    }
    Some(side(&foot.walls)?.map(|mut built| {
        if s.both_sides {
            let far = if foot.others.is_empty() { None } else { side(&foot.others) };
            other_side_added(&mut built, far.unwrap_or(Err(WeldBuildRefusal::Picks(NO_INSIDE))), false);
        }
        built
    }))
}

/// The foot the picks `line` name, by its round wall or its rim. `around`: every wall that one runs on
/// into. It lies on the other part, or stands at most `near` off it, along some of its rim.
fn foot(line: &[Picked], parts: &[(&str, &Body)], around: bool, near: f64) -> Option<Foot> {
    let named = named(&[line]);
    if named.len() > 2 {
        return None;
    }
    named.iter().find_map(|&part| {
        let body = parts[part].1;
        let edges = body.edge_faces_and_points();
        let flat = |f: u32| body.planar_face(f as usize).is_some();
        // each edge between a flat face and a round wall: that face, that wall
        let rim = |fs: &[u32]| match *fs {
            [f, g] if flat(f) && !flat(g) => Some((f as usize, g as usize)),
            [f, g] if flat(g) && !flat(f) => Some((g as usize, f as usize)),
            _ => None,
        };
        let floors: Vec<usize> =
            (0..parts.len()).filter(|&b| b != part && (named.len() == 1 || named.contains(&b)) && !boxes_beyond(body, parts[b].1, near)).collect();
        let mut found: Option<(usize, usize)> = None;
        let mut walls: Vec<usize> = Vec::new();
        for (e, (fs, pts)) in edges.iter().enumerate() {
            let Some((face, wall)) = rim(fs) else { continue };
            if !line.iter().any(|p| p.part == part && if p.edge { p.index == e } else { p.index == wall }) {
                continue;
            }
            let partly_off = |b: &usize| {
                let off = distances(parts[*b].1, &edge_samples(pts));
                off.iter().any(|d| *d <= near) && off.iter().any(|d| *d > TOUCH)
            };
            if found.is_none() {
                found = floors.iter().copied().find(partly_off).map(|floor| (face, floor));
            }
            if found.is_some_and(|(foot, _)| foot == face) && !walls.contains(&wall) {
                walls.push(wall);
            }
        }
        let (face, floor) = found?;
        let round = solidcraft_kernel::tangent_face_chain_of_faces(body, &walls, solidcraft_geom::TANGENT_CHAIN).unwrap_or_else(|_| walls.clone());
        let mut others: Vec<usize> = Vec::new();
        for (f, wall) in edges.iter().filter_map(|(fs, _)| rim(fs)) {
            if f == face && !round.contains(&wall) && !others.contains(&wall) {
                others.push(wall);
            }
        }
        if around {
            walls = round;
        }
        let down = body.face_plane_normal(face).ok().flatten()?.value;
        let faces = super::open_foot::in_one_plane(body, &edges, face as u32);
        let inside: Vec<Vec3> = faces.iter().map(|&f| inner_point(body, f as usize).map(Vec3::from)).collect::<Option<_>>()?;
        let level = Some(arr(body.planar_face(face)?.origin));
        Some(Foot { part, floor, faces, inside, level, down, walls, others })
    })
}

/// The part of `foot`, its foot carried on by `reach` and cut off at the part it stands on. (What comes
/// out on that part's far side, in a box section's hollow, is a piece of its own and dropped.)
fn carried_on(foot: &Foot, parts: &[(&str, &Body)], reach: f64) -> Option<Body> {
    let body = parts[foot.part].1;
    // (a curved foot the kernel does not move: the part and itself once more, further down along its round wall)
    let lower = || {
        let by = vscale(foot.down, reach);
        let lower = solidcraft_kernel::transform(body, by.into(), Vec3::ZERO, by.into(), 0.0).ok()?;
        solidcraft_kernel::boolean(body, &lower, BoolOp::Union).ok().flatten()
    };
    let moved = solidcraft_kernel::offset_faces(body, &foot.inside, reach).ok();
    let longer = if foot.level.is_some() { moved } else { moved.or_else(lower) }?;
    let cut = solidcraft_kernel::boolean(&longer, parts[foot.floor].1, BoolOp::Cut).ok().flatten()?;
    let wall = Vec3::from(inner_point(body, *foot.walls.first()?)?);
    let lumps = cut.lumps().ok().filter(|lumps| !lumps.is_empty()).unwrap_or_else(|| vec![cut]);
    lumps.into_iter().find(|lump| lump.face_within(wall, TOUCH).ok().flatten().is_some())
}

/// The edges under `walls` of the foot carried on (`reached`, by `reach`) that lie on the other part: the
/// ones at the foot's own height, and those they run on into.
fn roots(foot: &Foot, parts: &[(&str, &Body)], reached: &Body, walls: &[usize], reach: f64) -> Option<Vec<Root>> {
    let (body, floor) = (parts[foot.part].1, parts[foot.floor].1);
    // (a wall with no point would have no bead, untold: none of them then)
    let on: Vec<[f64; 3]> = walls.iter().map(|&w| inner_point(body, w)).collect::<Option<_>>()?;
    let walls: Vec<usize> = on.into_iter().filter_map(|q| reached.face_within(q.into(), TOUCH).ok().flatten()).collect();
    let (mut open, mut steps): (Vec<Root>, Vec<Step>) = (Vec::new(), Vec::new());
    for (edge, (fs, pts)) in reached.edge_faces_and_points().iter().enumerate() {
        let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else { continue };
        if !fs.iter().any(|&f| walls.contains(&(f as usize))) {
            continue;
        }
        let under = |p: &Vec3| foot.level.map_or_else(|| distance_within(body, arr(*p), 2.0 * reach), |base| dot(vsub(arr(*p), base), foot.down));
        let (least, most) = pts.iter().map(under).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(h), hi.max(h)));
        // (not the end it was carried to, which may lie along the other part's side)
        if least < -TOUCH || least > reach - TOUCH {
            continue;
        }
        let Some(at) = solidcraft_kernel::edge_middle(reached, edge).ok().flatten() else { continue };
        if ![first, at, last].into_iter().all(|p| distance_within(floor, arr(p), TOUCH) <= TOUCH) {
            continue;
        }
        let (length, ends) = (seen_length(pts, foot.down), [arr(first), arr(last)]);
        // (straight down: the side of a slot or the other part's own end. That part stops there, it does not
        // fall away, and so does the bead: W301, W360)
        if most - least > TOUCH && length <= TOUCH {
            let [top, bottom] = if under(&first) <= under(&last) { ends } else { [ends[1], ends[0]] };
            let side = floor.face_within(at, TOUCH).ok().flatten().filter(|&f| floor.planar_face(f).is_some());
            steps.push(Step { top, bottom, side });
            continue;
        }
        open.push(Root { edge, at: arr(at), ends, gap: most, length });
    }
    let (mut kept, mut open): (Vec<Root>, Vec<Root>) = open.into_iter().partition(|r| r.gap <= TOUCH);
    // (a leaning or wedged foot touches at one place at most, so none of its edges lies on the other part: what is within
    // reach is the joint)
    if kept.is_empty() && steps.is_empty() {
        kept.append(&mut open);
    }
    let runs_on = |kept: &[Root], r: &Root| kept.iter().any(|k| k.ends.iter().any(|&p| r.ends_at(p)));
    // (down a step no higher than the gap a fillet bridges the foot goes on along the lower level, and so does
    // the bead, a piece on each: a step higher than that has no root at its bottom, W567)
    let steps_down = |kept: &[Root], open: &[Root], r: &Root| {
        steps.iter().any(|step| r.ends_at(step.bottom) && kept.iter().any(|k| k.ends_at(step.top))) && one_level(r, open, &steps)
    };
    while let Some(i) = open.iter().position(|r| runs_on(&kept, r)).or_else(|| open.iter().position(|r| steps_down(&kept, &open, r))) {
        kept.push(open.swap_remove(i));
    }
    kept.iter().any(|r| r.gap > TOUCH).then_some(kept)
}

/// Whether the legs of `s` grow by the gap under them, as across every gap past the standard's silent band.
/// Not where the bead `stops` at an ISO document's limit: it keeps the size asked there (AlexanderMech, 22 Dec
/// 2026). AWS D1.1:2000 5.22.1 asks the larger leg for every opening past 1/16 in [2 mm].
pub(crate) fn grows(s: &WeldSettings, stops: bool) -> bool {
    !stops || Family::of(&s.symbol_standard) == Family::Aws
}

/// What the user is told where `bare` of the `whole` length round a foot has no bead, the part it stands on falling away
/// there past `limit`. `feet` are the foot's part and that one, `radius` is the wall's the bead runs round, where that is a
/// cylinder. `None` for less than a millimetre.
pub(super) fn bare_told(
    s: &WeldSettings,
    [bare, whole]: [f64; 2],
    feet: [(&str, &Body); 2],
    radius: Option<f64>,
    limit: &GapLimit,
) -> Option<WeldNotice> {
    let [name, floor] = feet.map(|(name, _)| name);
    let open = if s.all_around { format!("{}: ", curved::STAYS_OPEN) } else { String::new() };
    let size = if grows(s, true) { "" } else { " The bead stops there and keeps the size asked." };
    (bare > 1.0).then(|| {
        let butt = radius.is_some_and(|radius| super::foot_flare::fills(s, feet, radius));
        let rest = if butt { " Weld the rest as a Butt, flare-bevel." } else { "" };
        WeldNotice::Curved(format!(
            "{open}{bare:.0} mm of the {whole:.0} mm round the foot of {name} carries no bead: {floor} falls away there by more than the \
             {:.2} mm {} allows.{size}{rest}",
            limit.mm, limit.source
        ))
    })
}

/// The length of the line through `pts` as seen along `down`.
pub(super) fn seen_length(pts: &[Vec3], down: [f64; 3]) -> f64 {
    let step = |w: &[Vec3]| {
        let d = vsub(arr(w[1]), arr(w[0]));
        let along = dot(d, down);
        (dot(d, d) - along * along).max(0.0).sqrt()
    };
    pts.windows(2).map(step).sum()
}

/// The bead of `s` under `walls` of `foot`, on the part `reached` with its foot carried on.
fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    foot: &Foot,
    reached: &Body,
    walls: &[usize],
    (limit, thickness): (&GapLimit, Option<f64>),
) -> Option<Result<BuiltWeld>> {
    let mut roots = roots(foot, parts, reached, walls, limit.mm)?;
    if s.spans.is_some() || s.stretch.is_some() || s.extent.is_some() {
        return Some(Err(IN_LENGTHS));
    }
    // (a weld whose two ends differ starts at the end nearest the click)
    let click = picked(s, "line", parts).ok()?.iter().find(|p| p.part == foot.part).and_then(|p| p.at);
    let off = |r: &Root| click.map_or(0.0, |q| run_length([r.at, q]));
    roots.sort_by(|a, b| off(a).total_cmp(&off(b)));
    let name = parts[foot.part].0;
    let line = roots
        .iter()
        .map(|r| WeldPick {
            point: None,
            edge: Some(r.at),
            face: None,
            body: Some(name.to_owned()),
            index: Some(r.edge),
            name: None,
            from_edges: None,
            source: None,
        })
        .collect();
    let mut asked = WeldSettings { all_around: false, both_sides: false, side: "arrow".into(), ..s.clone() };
    asked.picks.remove("start");
    asked.picks.insert("line".to_owned(), line);
    let edges = parts[foot.part].1.edge_faces_and_points();
    let of_rim = |fs: &[u32]| fs.iter().any(|f| foot.faces.contains(f)) && fs.iter().any(|&f| walls.contains(&(f as usize)));
    let whole: f64 = edges.iter().filter(|(fs, _)| of_rim(fs)).map(|(_, pts)| seen_length(pts, foot.down)).sum();
    let bare = whole - roots.iter().map(|r| r.length).sum::<f64>();
    let radius = walls.first().and_then(|&wall| super::sawn::skin(parts[foot.part].1, wall)).map(|(_, _, radius)| radius);
    let stops = bare_told(s, [bare, whole], [parts[foot.part], parts[foot.floor]], radius, limit);
    let mut told = Vec::new();
    if grows(s, stops.is_some()) {
        let largest = roots.iter().map(|r| r.gap).fold(0.0, f64::max);
        told.extend(carried::grown(&mut asked, [0.0, largest], thickness.unwrap_or(f64::INFINITY), fillet_leg(s)?));
    }
    told.extend(stops);
    let now: Vec<(&str, &Body)> = parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == foot.part { reached } else { body })).collect();
    let _asking = Asking::start(&now);
    let joint = curved::joint(&asked, &now, None)?;
    Some(curved::build(&asked, &now, &joint, None).and_then(|built| round_joint::in_passes(&asked, &now, &joint, built)).map(|mut built| {
        // (the model's own foot has no edge where this bead lies: told here, for a From/To and lengths to be cut along)
        let courses = lengths::courses(&asked, &now, true, &built);
        built.notices.retain(|n| !matches!(n, WeldNotice::PathCourse { .. }));
        built.notices.extend(courses);
        built.notices.extend(told);
        built
    }))
}
