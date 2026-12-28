//! A fillet all around a part whose flat foot stands inside the part it is welded to (W129), or round a tube that
//! stands so: for its builder alone the foot is cut off level with the face it comes out of, as if it stood on it,
//! and the user is told how deep it stands inside. The parts are only read. A post was laid along two of its sides,
//! "the foot's ends are flush", and a tube's overlap was not told (W670).
//!
//! Out of a curved floor, a pipe, the part is cut by that part itself ([`cut_round`]). Where some of the foot hangs out past
//! the other part's edge, no deeper than the bead's leg, it is cut off level all across ([`cut_level`]). So is a foot that slopes
//! out of its floor on one side by a gap no wider than a fillet bridges ([`let_down`]), the legs grown by it past what parts that
//! touch may have.
//!
//! A branch pushed through a pipe's wall into its bore is the piece of it outside the pipe ([`cut_through`]).
//!
//! Not here: a foot that slopes out of its floor by a wider gap, which the legs would have to grow by, a part that reaches on
//! deeper below the floor beside or behind the other one, through a flat plate, or through both walls of a pipe.

use super::{fillet_leg, plate_thickness};
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{
    Body, BoolOp, FaceSurface, PointClass, affine, boolean, face_surface, half_space, levels_along_direction, transform_matrix,
};

use super::{
    Asking, BuiltWeld, GAP_SLACK, OFF_JOINT, Picked, TOUCH, WeldNotice, arr, beside, boxes_beyond, build_touching, carried, distance_within,
    fillet_joints, fillet_size, joint_faces, level, on_face, picked, run_length, sunk_under,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletPick, FilletSize};
use crate::weld_fillet_apart::FilletNotice;
use crate::weld_joints::{DEFAULT_REACH_MM, max_gap};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

type P3 = [f64; 3];

/// A foot looks at its floor: their normals' product at most this (up to 25 degrees off it).
const FACING: f64 = -0.9;

/// A part's walls run along a line: their normals' product with it at most this, the rounding of a turned part.
const STRAIGHT: f64 = 1e-6;

/// Part `part` standing `by` inside part `under`, whose flat face through `floor` with normal `up` it comes out of; on one side
/// its foot slopes up to `gap` over that face.
struct Sunk {
    part: usize,
    under: usize,
    floor: P3,
    up: P3,
    by: f64,
    gap: f64,
}

/// The fillet `s` built all around, or round a tube, as if its parts that stand inside another stood on it. `None`
/// where none does so, or it does not build: the other builders take the parts as they are. With the start its lengths
/// chose, on the parts as they are, for the weld to save.
pub(super) fn around(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Option<(BuiltWeld, Option<WeldPick>)> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    if !s.all_around && !line.iter().any(|p| carried::runs_round(p, parts)) {
        return None;
    }
    // (a joint down the other part's side shorter than the bead's own leg has no bead of its own)
    let least = match fillet_size(s).ok()? {
        FilletSize::Throat(a) => a,
        FilletSize::Legs([one, two]) => one.min(two),
    };
    // (the widest gap the fillet bridges)
    let thin = line.iter().filter_map(|p| plate_thickness(parts[p.part].1)).reduce(f64::min);
    let shut = max_gap(s, thin)?.mm;
    let mut open = 0.0_f64;
    let mut asked = s.clone();
    let mut bodies: Vec<Body> = parts.iter().map(|&(_, body)| body.clone()).collect();
    // (each part cut off, and how deep it stands inside)
    let mut cut: Vec<(usize, f64)> = Vec::new();
    // (a part is cut off once for each part it stands in)
    for _ in 0..=line.len() {
        let now: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
        let line = picked(&asked, "line", &now).ok()?;
        let found = fillet_joints(&line, &now).0.iter().find_map(|pick| cut_level(pick, &now, least, shut));
        let Some((sunk, body)) = found else {
            let Some((part, by, body)) = cut_round(&line, &now) else { break };
            asked = beside::onto(&asked, &[now[part]], &body)?;
            cut.push((part, by));
            bodies[part] = body;
            continue;
        };
        let own = now[sunk.part];
        // (a foot edge picked is gone: the one over it, level with the floor; a face picked down there is picked a little
        // over the floor, as on it the point is no nearer that face than the floor: back on the face, where that leans)
        let height = |q: P3| affine::distance_along(sunk.floor, sunk.up, q);
        let raised = |q: P3, by: f64| affine::parallelogram_point(q, sunk.up, [0.0; 3], by, 0.0);
        for pick in asked.picks.values_mut().flatten().filter(|pick| pick.body.as_deref() == Some(own.0)) {
            pick.edge = pick.edge.map(|q| raised(q, if height(q) <= sunk.gap { -height(q) } else { 0.0 }));
            if let (Some(q), Some(face)) = (pick.face.filter(|q| height(*q) < TOUCH), pick.index) {
                pick.face = Some(on_face(own.1, face, raised(q, OFF_JOINT - height(q)), OFF_JOINT).map_or(q, |(on, _)| on));
            }
        }
        asked = beside::onto(&asked, &[own], &body)?;
        cut.push((sunk.part, sunk.by));
        open = open.max(sunk.gap);
        bodies[sunk.part] = body;
    }
    if cut.is_empty() {
        return None;
    }
    let grown = carried::grown(&mut asked, [0.0, open], thin.unwrap_or(f64::INFINITY), fillet_leg(s)?);
    let now: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
    let _asking = Asking::start(&now);
    let (mut built, start) = build_touching(&asked, &now, None, curved).ok()?;
    let silent = s.tolerance(Joint::Fillet, Deviation::Overlap, Sizes::default(), level(s)).map_or(0.0, |band| band.silent);
    let told = cut.iter().filter(|(_, by)| *by > silent);
    built.notices.extend(told.map(|&(_, by)| WeldNotice::FilletApart(FilletNotice::Overlap { by })).chain(grown));
    let start = start.map(|pick| cut.iter().fold(pick, |pick, &(part, _)| beside::back(pick, parts, &[part])));
    Some((built, start))
}

/// The part that stands inside the curved face of another among the faces picked, how deep, and what is left of it outside that
/// part: its foot then follows the curved face. `None` where none does with a whole edge of its foot, or where the rest is in
/// pieces (through a pipe's wall).
fn cut_round(line: &[Picked], parts: &[(&str, &Body)]) -> Option<(usize, f64, Body)> {
    let faces = || line.iter().filter(|p| !p.edge);
    let pairs = faces().flat_map(|wall| faces().map(move |seat| (wall, seat)));
    pairs.filter(|(wall, seat)| wall.part != seat.part).find_map(|(wall, seat)| {
        let (body, other) = (parts[wall.part].1, parts[seat.part].1);
        if other.planar_face(seat.index).is_some() || boxes_beyond(body, other, 0.0) {
            return None;
        }
        let deep = |p: &Vec3| -> Option<f64> {
            if !matches!(other.classify_point(*p), Ok(PointClass::Inside)) {
                return None;
            }
            let (on, _) = on_face(other, seat.index, arr(*p), DEFAULT_REACH_MM)?;
            Some(run_length([arr(*p), on]))
        };
        let edges = body.edge_faces_and_points();
        let own = edges.iter().filter(|(faces, _)| faces.contains(&(wall.index as u32)));
        let by = own.filter_map(|(_, points)| points.iter().map(&deep).collect::<Option<Vec<f64>>>()?.into_iter().reduce(f64::max)).reduce(f64::max);
        let Some(by) = by else { return cut_through(wall, seat, parts) };
        if by <= GAP_SLACK {
            return None;
        }
        let rest = boolean(body, other, BoolOp::Cut).ok().flatten()?;
        (rest.lumps().ok()?.len() <= 1).then_some((wall.part, by, rest))
    })
}

/// The part of the face `wall` where it goes on through the wall of a pipe, under whose curved face `seat` a whole edge of it lies,
/// how deep, and the piece of it outside that holds the click. `None` where the pipe does not cut it in two, as with a hole for it.
fn cut_through(wall: &Picked, seat: &Picked, parts: &[(&str, &Body)]) -> Option<(usize, f64, Body)> {
    let (body, other, clicked) = (parts[wall.part].1, parts[seat.part].1, wall.at?);
    let bounds = other.exact_bounds().ok()?;
    let far = run_length([bounds.min, bounds.max].map(Into::into));
    let under = |p: &Vec3| -> Option<f64> {
        let (on, up) = on_face(other, seat.index, arr(*p), far)?;
        Some(-affine::distance_along(on, up, arr(*p))).filter(|by| *by > GAP_SLACK)
    };
    let edges = body.edge_faces_and_points();
    let own = edges.iter().filter(|(faces, _)| faces.contains(&(wall.index as u32)));
    let by = own.filter_map(|(_, points)| points.iter().map(&under).collect::<Option<Vec<f64>>>()?.into_iter().reduce(f64::max)).reduce(f64::max)?;
    let pieces = boolean(body, other, BoolOp::Cut).ok().flatten()?.lumps().ok()?;
    if pieces.len() < 2 {
        return None;
    }
    let outside = pieces.into_iter().find(|piece| distance_within(piece, clicked, TOUCH) <= TOUCH)?;
    Some((wall.part, by, outside))
}

/// The part that stands inside the other one at the joint `pick`, and what is left of it over that one's face. `None`
/// where neither does, or where something of it is left more than `least` below that face, or its foot slopes more than `shut`
/// over it.
fn cut_level(pick: &FilletPick, parts: &[(&str, &Body)], least: f64, shut: f64) -> Option<(Sunk, Body)> {
    let (_, on) = joint_faces(pick, parts)?;
    let stands = |wall: usize| -> Option<(Sunk, usize)> {
        let ((part, side, _), (under, face, _)) = (on[wall], on[1 - wall]);
        let up = parts[under].1.face_plane_normal(face).ok().flatten()?.value;
        let floor = arr(parts[under].1.planar_face(face)?.origin);
        let [low, high] = levels_along_direction(parts[part].1, floor.into(), up.into()).ok()?;
        (part != under && high > TOUCH).then_some((Sunk { part, under, floor, up, by: -low, gap: 0.0 }, side))
    };
    let mut both: Vec<(Sunk, usize)> = (0..2).filter_map(stands).collect();
    // (one that stands on the other, or off it)
    if both.iter().any(|(sunk, _)| sunk.by <= GAP_SLACK) {
        return None;
    }
    both.sort_by(|(a, _), (b, _)| a.by.total_cmp(&b.by));
    both.into_iter().find_map(|(sunk, side)| {
        // (its foot in the other one's metal; no deeper than parts that touch, it is as good as on its face)
        let face = on.iter().find(|(part, ..)| *part == sunk.under)?.1;
        let body = parts[sunk.part].1;
        let feet = feet(body, &sunk);
        let sloping: Vec<(usize, f64)> =
            feet.iter().filter(|(_, [low, high])| *low < -GAP_SLACK && *high > GAP_SLACK).map(|&(f, [_, high])| (f, high)).collect();
        let stands_in = |side: usize| sunk_under((sunk.part, side), (sunk.under, face), parts).is_some();
        match sloping[..] {
            [] if sunk.by > TOUCH && !stands_in(side) => return None,
            [] => {}
            // (the side clicked may be the one over the gap)
            [(foot, gap)] if sunk.by <= least && gap <= shut + GAP_SLACK => {
                let walls = beside_foot(body, foot);
                if !walls.iter().any(|&wall| stands_in(wall)) {
                    return None;
                }
                let sunk = Sunk { gap, ..sunk };
                let rest = let_down(body, (foot, &walls), &feet, &sunk)?;
                return Some((sunk, rest));
            }
            _ => return None,
        }
        let rest = boolean(body, parts[sunk.under].1, BoolOp::Cut).ok().flatten()?;
        let [low, _] = levels_along_direction(&rest, sunk.floor.into(), sunk.up.into()).ok()?;
        if low >= -GAP_SLACK {
            return Some((sunk, rest));
        }
        // (some of the foot hangs out past the floor's edge: off level there too)
        if sunk.by > least {
            return None;
        }
        let rest = half_space(body, &Plane::from_normal(Vec3::from(sunk.floor), Vec3::from(sunk.up))?, true).ok()?.0?;
        Some((sunk, rest))
    })
}

/// The faces across the edges of face `foot` of `body`.
fn beside_foot(body: &Body, foot: usize) -> Vec<usize> {
    let edges = body.edge_faces_and_points();
    let own = edges.iter().map(|(faces, _)| faces).filter(|faces| faces.contains(&(foot as u32)));
    own.flatten().map(|&f| f as usize).filter(|&f| f != foot).collect()
}

/// `body`, whose flat foot `foot` slopes up to `sunk.gap` over the floor of `sunk`, as if it stood on that floor all across: let
/// down along its `walls` and cut off level there. `feet`: all its faces that look down. `None` where the walls do not all
/// run along one line, square to the foot or to the floor, or where another face would come down to the floor.
fn let_down(body: &Body, (foot, walls): (usize, &[usize]), feet: &[(usize, [f64; 2])], sunk: &Sunk) -> Option<Body> {
    let square = body.face_plane_normal(foot).ok().flatten()?.value;
    let down = affine::parallelogram_point([0.0; 3], sunk.up, [0.0; 3], -1.0, 0.0);
    let along = |way: &P3| {
        let runs = |f: usize| match face_surface(body, f) {
            Some(FaceSurface::Cylinder { axis, .. }) => affine::distance_along([0.0; 3], arr(axis.vec()), *way).abs() >= 1.0 - STRAIGHT,
            _ => {
                let normal = body.face_plane_normal(f).ok().flatten();
                normal.is_some_and(|n| affine::distance_along([0.0; 3], n.value, *way).abs() <= STRAIGHT)
            }
        };
        walls.iter().all(|&f| runs(f))
    };
    let way = [square, down].into_iter().find(along)?;
    let by = (sunk.gap + TOUCH) / affine::distance_along([0.0; 3], down, way);
    if feet.iter().any(|&(f, [low, _])| f != foot && low <= 2.0 * by) {
        return None;
    }
    let shift = affine::translation(affine::parallelogram_point([0.0; 3], way, [0.0; 3], by, 0.0)).ok()?;
    let lower = transform_matrix(body, shift).ok()?;
    half_space(&lower, &Plane::from_normal(Vec3::from(sunk.floor), Vec3::from(sunk.up))?, true).ok()?.0
}

/// The flat faces of `body` that look down on the floor of `sunk`, each with its lowest and highest place over it.
fn feet(body: &Body, sunk: &Sunk) -> Vec<(usize, [f64; 2])> {
    let edges = body.edge_faces_and_points();
    let looks_down = |f: usize| {
        let normal = body.face_plane_normal(f).ok().flatten();
        normal.is_some_and(|n| affine::distance_along([0.0; 3], sunk.up, n.value) < FACING)
    };
    let over = |p: &Vec3| affine::distance_along(sunk.floor, sunk.up, arr(*p));
    let levels = |f: usize| {
        let rim = edges.iter().filter(|(faces, _)| faces.contains(&(f as u32))).flat_map(|(_, points)| points).map(over);
        let (low, high) = rim.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| (low.min(v), high.max(v)));
        (f, [low, high])
    };
    (0..body.face_count()).filter(|&f| looks_down(f)).map(levels).collect()
}
