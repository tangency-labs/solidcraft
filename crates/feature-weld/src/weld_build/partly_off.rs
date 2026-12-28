//! A fillet round a foot that rests on a face and stands off the rounded edge beside it (B17-7: a round
//! tube 56 to 60 mm wide on a 60 mm box section with 8 mm corners). The builders of beads round a tube
//! want a foot that lies on the other part all along, so for them alone the foot is carried on down to
//! the other part, as over a gap ([`super::carried`]). The parts are only read and nothing moves. The
//! bead lies where the wall carried on meets the other part, the root under it left open, both legs
//! grown by the widest gap and the user told. Where the other part falls away further than a fillet may
//! bridge, the foot is left without a bead and the user is told how much of it.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp};

use super::{
    Asking, BuiltWeld, GAP_SLACK, NO_INSIDE, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, boxes_beyond, curved, distance_within,
    distances, dot, edge_samples, fillet_leg, level, named, other_side_added, picked, plate_thickness, round_joint, run_length, vsub,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet_apart::FilletNotice;
use crate::weld_joints::{GapLimit, max_gap};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

const IN_LENGTHS: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet(
    "lengths, or a start and an end, on a fillet round a foot that stands partly off a rounded edge: weld it along its whole length",
);

/// A foot that lies on another part along one stretch of its rim and stands off it along another.
struct Foot {
    part: usize,
    /// The part it stands on.
    floor: usize,
    /// Its flat face, and the way that face looks.
    face: usize,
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

/// The fillet `s` round such a foot. `None` for every other joint.
pub(super) fn fillet(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    if s.weld_type != "fillet" {
        return None;
    }
    let foot = foot(&picked(s, "line", parts).ok()?, parts, s.all_around)?;
    let thickness = [foot.part, foot.floor].iter().filter_map(|&i| plate_thickness(parts[i].1)).reduce(f64::min);
    let limit = max_gap(s, thickness)?;
    let reached = carried_on(&foot, parts, limit.mm)?;
    let side = |walls: &[usize]| laid(s, parts, &foot, &reached, walls, (&limit, thickness));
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
/// into.
fn foot(line: &[Picked], parts: &[(&str, &Body)], around: bool) -> Option<Foot> {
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
            (0..parts.len()).filter(|&b| b != part && (named.len() == 1 || named.contains(&b)) && !boxes_beyond(body, parts[b].1, TOUCH)).collect();
        let mut found: Option<(usize, usize)> = None;
        let mut walls: Vec<usize> = Vec::new();
        for (e, (fs, pts)) in edges.iter().enumerate() {
            let Some((face, wall)) = rim(fs) else { continue };
            if !line.iter().any(|p| p.part == part && if p.edge { p.index == e } else { p.index == wall }) {
                continue;
            }
            let partly_off = |b: &usize| {
                let off = distances(parts[*b].1, &edge_samples(pts));
                off.iter().any(|d| *d <= TOUCH) && off.iter().any(|d| *d > TOUCH)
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
        Some(Foot { part, floor, face, down, walls, others })
    })
}

/// The part of `foot`, its foot carried on by `reach` and cut off at the part it stands on. (What comes
/// out on that part's far side, in a box section's hollow, is a piece of its own and dropped.)
fn carried_on(foot: &Foot, parts: &[(&str, &Body)], reach: f64) -> Option<Body> {
    let body = parts[foot.part].1;
    let feet = super::open_foot::in_one_plane(body, &body.edge_faces_and_points(), foot.face as u32);
    let on: Vec<Vec3> = feet.iter().map(|&f| body.point_inside_face(f as usize)).collect::<std::result::Result<_, _>>().ok()?;
    let longer = solidcraft_kernel::offset_faces(body, &on, reach).ok()?;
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
    let mut open: Vec<Root> = Vec::new();
    for (edge, (fs, pts)) in reached.edge_faces_and_points().iter().enumerate() {
        let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else { continue };
        if !fs.iter().any(|&f| walls.contains(&(f as usize))) {
            continue;
        }
        let under = |p: &Vec3| dot(vsub(arr(*p), base), foot.down);
        let (least, most) = pts.iter().map(under).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(h), hi.max(h)));
        // (not the end it was carried to, which may lie along the other part's side)
        if least < -TOUCH || least > reach - TOUCH {
            continue;
        }
        let Some(at) = solidcraft_kernel::edge_middle(reached, edge).ok().flatten() else { continue };
        if ![first, at, last].into_iter().all(|p| distance_within(floor, arr(p), TOUCH) <= TOUCH) {
            continue;
        }
        open.push(Root { edge, at: arr(at), ends: [arr(first), arr(last)], gap: most, length: seen_length(pts, foot.down) });
    }
    let (mut kept, mut open): (Vec<Root>, Vec<Root>) = open.into_iter().partition(|r| r.gap <= TOUCH);
    let meet = |a: &Root, b: &Root| a.ends.iter().any(|&p| b.ends.iter().any(|&q| run_length([p, q]) <= TOUCH));
    while let Some(i) = open.iter().position(|r| kept.iter().any(|k| meet(k, r))) {
        kept.push(open.swap_remove(i));
    }
    kept.iter().any(|r| r.gap > TOUCH).then_some(kept)
}

/// The length of the line through `pts` as seen along `down`.
fn seen_length(pts: &[Vec3], down: [f64; 3]) -> f64 {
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
    let mut told = Vec::new();
    let largest = roots.iter().map(|r| r.gap).fold(0.0, f64::max);
    let leg = fillet_leg(s)?;
    let sizes = Sizes { t: thickness.unwrap_or(f64::INFINITY), reach: Some(leg), ..Sizes::default() };
    if let Some(band) = s.tolerance(Joint::Fillet, Deviation::Gap, sizes, level(s))
        && largest > band.silent + GAP_SLACK
    {
        for (key, by) in [("a", largest / std::f64::consts::SQRT_2), ("z", largest), ("z1", largest), ("z2", largest)] {
            if let Some(v) = asked.size.get_mut(key) {
                *v += by;
            }
        }
        told.push(WeldNotice::FilletApart(FilletNotice::Gap {
            smallest: 0.0,
            largest,
            band: band.silent,
            standard: band.source,
            asked: leg,
            legs: leg + largest,
        }));
    }
    let edges = parts[foot.part].1.edge_faces_and_points();
    let feet = super::open_foot::in_one_plane(parts[foot.part].1, &edges, foot.face as u32);
    let of_rim = |fs: &[u32]| fs.iter().any(|f| feet.contains(f)) && fs.iter().any(|&f| walls.contains(&(f as usize)));
    let whole: f64 = edges.iter().filter(|(fs, _)| of_rim(fs)).map(|(_, pts)| seen_length(pts, foot.down)).sum();
    let bare = whole - roots.iter().map(|r| r.length).sum::<f64>();
    if bare > 1.0 {
        told.push(WeldNotice::Curved(format!(
            "{bare:.0} mm of the {whole:.0} mm round the foot of {name} carries no bead: {} falls away there by more than the {:.2} mm {} allows.",
            parts[foot.floor].0, limit.mm, limit.source
        )));
    }
    let now: Vec<(&str, &Body)> = parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == foot.part { reached } else { body })).collect();
    let _asking = Asking::start(&now);
    let joint = curved::joint(&asked, &now, None)?;
    Some(curved::build(&asked, &now, &joint, None).and_then(|built| round_joint::in_passes(&asked, &now, &joint, built)).map(|mut built| {
        built.notices.extend(told);
        built
    }))
}
