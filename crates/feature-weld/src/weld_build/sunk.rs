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
//! A branch pushed through a pipe's wall into its bore, or through both its walls, is the piece of it outside the pipe
//! ([`cut_through`]), a post pushed through a flat plate the piece of it over the face clicked ([`pushed_through`]). Where such
//! a part comes out again it has a joint of its own: the other side, or the one of a second face clicked ([`exits`]).
//!
//! Not here: a part that reaches on deeper below the floor beside or behind the other one.

use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, PointClass, affine, boolean, face_surface, half_space, levels_along_direction, transform_matrix};

use super::{
    Asking, BuiltWeld, GAP_SLACK, NO_FAR_CORNER, OFF_JOINT, Picked, TOUCH, WeldBuildRefusal, WeldNotice, arr, beside, boxes_beyond, build_touching,
    carried, distance, distance_within, fillet_joints, fillet_leg, fillet_size, joint_faces, level, on_face, other_side_added, picked,
    plate_thickness, run_length, sunk_under, surfaces, through,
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
    let Some(exits) = exits(s, &round_line(s, parts)?, parts) else { return on_it(s, parts, curved) };
    let mut laid = exits.iter().map(|asked| on_it(asked, parts, curved));
    let (mut built, start) = laid.next()??;
    for more in laid {
        // (how deep the part reaches in is told once)
        let more = more.map(|(mut far, _)| {
            far.notices.retain(|n| !matches!(n, WeldNotice::FilletApart(FilletNotice::Overlap { .. })));
            far
        });
        if s.both_sides {
            other_side_added(&mut built, more.ok_or(WeldBuildRefusal::Picks(NO_FAR_CORNER)), false);
        } else {
            surfaces::add(&mut built, more?);
        }
    }
    Some((built, start))
}

/// Whether the part the fillet `s` runs round is pushed right through the other one, so that the joint where it comes out is its
/// other side.
pub(super) fn comes_out(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let both = WeldSettings { both_sides: true, ..s.clone() };
    round_line(&both, parts).and_then(|line| exits(&both, &line, parts)).is_some_and(|exits| exits.len() > 1)
}

/// The picks of the fillet `s` where it runs all around or round a tube; `None` for any other weld.
fn round_line(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Picked>> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    (s.all_around || line.iter().any(|p| carried::runs_round(p, parts))).then_some(line)
}

/// The picks on the part pushed through, and the face it comes out of with a place on it.
type Exit = (Vec<WeldPick>, (usize, P3));

/// The fillet `s` at each place where its part comes out of the other one, where it goes right through that one and more than the
/// place clicked is asked for: the other side, last, or a second face clicked. `None` for every other weld.
fn exits(s: &WeldSettings, line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<WeldSettings>> {
    let mut seen: Vec<[usize; 2]> = Vec::new();
    let pairs = line.iter().flat_map(|wall| line.iter().map(move |seat| (wall, seat)));
    pairs.filter(|(wall, seat)| wall.part != seat.part).find_map(|(wall, seat)| {
        let pair = [wall.part, seat.part];
        if seen.contains(&pair) || line.iter().any(|p| p.edge || !pair.contains(&p.part)) {
            return None;
        }
        seen.push(pair);
        let seats: Vec<&Picked> = line.iter().filter(|p| p.part == seat.part).collect();
        if seats.len() < 2 && !s.both_sides && s.side != "other" {
            return None;
        }
        let flat = parts[seat.part].1.planar_face(seat.index).is_some();
        let found = if flat { flat_exits(s, wall, &seats, parts) } else { round_exits(s, wall, &seats, parts) }?;
        let asked = found.into_iter().enumerate().map(|(n, (mut picks, (face, on)))| {
            let mut asked = WeldSettings { both_sides: false, side: "arrow".to_owned(), ..s.clone() };
            // (z1 stays on the part picked first)
            let place = if line[0].part == seat.part { 0 } else { picks.len() };
            picks.insert(place, through::face_pick(parts[seat.part].0, face, on));
            asked.picks.insert("line".to_owned(), picks);
            if n > 0 {
                // (where lengths start is a place on the first one)
                asked.picks.remove("start");
            }
            asked
        });
        Some(asked.collect())
    })
}

/// [`exits`] out of the flat faces `seats` of a part; the other side of one is the face behind it.
fn flat_exits(s: &WeldSettings, wall: &Picked, seats: &[&Picked], parts: &[(&str, &Body)]) -> Option<Vec<Exit>> {
    let (name, body) = parts[wall.part];
    let first = seats.first()?;
    let other = parts[first.part].1;
    let up = |face: usize| other.face_plane_normal(face).ok().flatten().map(|n| n.value);
    let [low, high] = levels_along_direction(body, first.at?.into(), up(first.index)?.into()).ok()?;
    if low >= -TOUCH || high <= TOUCH || boolean(body, other, BoolOp::Cut).ok().flatten()?.lumps().ok()?.len() < 2 {
        return None;
    }
    let behind = |seat: &Picked| -> Option<(usize, P3)> {
        let down = affine::parallelogram_point([0.0; 3], up(seat.index)?, [0.0; 3], -1.0, 0.0);
        let hits = other.face_hits_by_ray(seat.at?, down).ok()?;
        hits.into_iter().find(|h| h.face != seat.index).map(|h| (h.face, h.point))
    };
    let mut found: Vec<(usize, P3)> = Vec::new();
    for seat in seats.iter().filter(|seat| other.planar_face(seat.index).is_some()) {
        let near = if s.both_sides || s.side != "other" { Some((seat.index, seat.at?)) } else { None };
        let far = if s.both_sides || s.side == "other" { behind(seat) } else { None };
        for at in near.into_iter().chain(far) {
            if !found.iter().any(|(face, _)| *face == at.0) {
                found.push(at);
            }
        }
    }
    let walls: Vec<WeldPick> = s.picks.get("line")?.iter().filter(|p| p.body.as_deref() == Some(name)).cloned().collect();
    (found.len() > 1 || (s.side == "other" && !found.is_empty())).then(|| found.into_iter().map(|at| (walls.clone(), at)).collect())
}

/// [`exits`] out of the curved face `seats` name, a pipe's: that face is the same where the branch comes out on the far side.
fn round_exits(s: &WeldSettings, wall: &Picked, seats: &[&Picked], parts: &[(&str, &Body)]) -> Option<Vec<Exit>> {
    let (name, body) = parts[wall.part];
    let first = seats.first()?;
    let other = parts[first.part].1;
    if boxes_beyond(body, other, 0.0) {
        return None;
    }
    let on_skin = |p: &Vec3| on_face(other, first.index, arr(*p), TOUCH).is_some();
    let stands = |piece: &Body| piece.edge_faces_and_points().iter().any(|(_, points)| !points.is_empty() && points.iter().all(on_skin));
    let pieces: Vec<Body> = boolean(body, other, BoolOp::Cut).ok().flatten()?.lumps().ok()?.into_iter().filter(stands).collect();
    if pieces.len() < 2 {
        return None;
    }
    let nearest = |q: P3| (0..pieces.len()).min_by(|&a, &b| distance(&pieces[a], q).total_cmp(&distance(&pieces[b], q)));
    let mut found: Vec<(usize, P3)> = Vec::new();
    for seat in seats.iter().filter(|seat| seat.index == first.index) {
        // (one click on the pipe: the branch's own tells which end is meant)
        let own = nearest(if seats.len() > 1 { seat.at? } else { wall.at? })?;
        let near = if s.both_sides || s.side != "other" { Some(own) } else { None };
        let far = if s.both_sides || s.side == "other" { (0..pieces.len()).find(|n| *n != own) } else { None };
        for n in near.into_iter().chain(far) {
            if !found.iter().any(|(had, _)| *had == n) {
                found.push((n, seat.at?));
            }
        }
    }
    if found.len() < 2 && s.side != "other" {
        return None;
    }
    let exit = |(n, on): (usize, P3)| Some((vec![through::face_pick(name, wall.index, moved(wall, body, &pieces[n])?)], (first.index, on)));
    found.into_iter().map(exit).collect()
}

/// The click `wall` on a face of `body`, moved along that face onto `piece` of it.
fn moved(wall: &Picked, body: &Body, piece: &Body) -> Option<P3> {
    let clicked = wall.at?;
    if distance_within(piece, clicked, TOUCH) <= TOUCH {
        return Some(clicked);
    }
    let there = if let Some(FaceSurface::Cylinder { axis, .. }) = face_surface(body, wall.index) {
        let (axis, bounds) = (arr(axis.vec()), piece.exact_bounds().ok()?);
        let middle = affine::parallelogram_point([0.0; 3], bounds.min.into(), bounds.max.into(), 0.5, 0.5);
        affine::parallelogram_point(clicked, axis, [0.0; 3], affine::distance_along(clicked, axis, middle), 0.0)
    } else {
        // (the middle of its edges on that face)
        let edges = piece.edge_faces_and_points();
        let points = edges.iter().flat_map(|(_, points)| points).map(|p| arr(*p));
        let on: Vec<P3> = points.filter(|p| on_face(body, wall.index, *p, GAP_SLACK).is_some()).collect();
        let share = 1.0 / on.len() as f64;
        on.iter().fold([0.0; 3], |sum, p| affine::parallelogram_point(sum, *p, [0.0; 3], share, 0.0))
    };
    (distance_within(piece, there, TOUCH) <= TOUCH).then_some(there)
}

/// [`around`] at the one place clicked.
fn on_it(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Option<(BuiltWeld, Option<WeldPick>)> {
    let line = round_line(s, parts)?;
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
/// part: its foot then follows the curved face. Where the rest is in pieces, it goes on through a pipe's wall ([`cut_through`]).
/// `None` where none does with a whole edge of its foot.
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
        if rest.lumps().ok()?.len() > 1 { cut_through(wall, seat, parts) } else { Some((wall.part, by, rest)) }
    })
}

/// The part of the face `wall` where it goes on through the wall of a pipe, under whose curved face `seat` a whole edge of it lies, or
/// out through the far wall too, how deep, and the piece of it outside that holds the click. `None` where the pipe does not cut it in
/// two, as with a hole for it.
fn cut_through(wall: &Picked, seat: &Picked, parts: &[(&str, &Body)]) -> Option<(usize, f64, Body)> {
    let (body, other, clicked) = (parts[wall.part].1, parts[seat.part].1, wall.at?);
    let bounds = other.exact_bounds().ok()?;
    let far = run_length([bounds.min, bounds.max].map(Into::into));
    let under = |p: &Vec3| -> Option<f64> {
        let (on, up) = on_face(other, seat.index, arr(*p), far)?;
        Some(-affine::distance_along(on, up, arr(*p))).filter(|by| *by > GAP_SLACK)
    };
    let edges = body.edge_faces_and_points();
    let own = || edges.iter().filter(|(faces, _)| faces.contains(&(wall.index as u32))).map(|(_, points)| points.as_slice());
    let deepest = |points: &[Vec3], depth: &dyn Fn(&Vec3) -> Option<f64>| -> Option<f64> {
        points.iter().map(depth).collect::<Option<Vec<f64>>>()?.into_iter().reduce(f64::max)
    };
    // (straight down from the face over that place, of an edge the wall runs to through the pipe)
    let (on, up) = on_face(other, seat.index, clicked, far)?;
    let [low, _] = levels_along_direction(other, on.into(), up.into()).ok()?;
    let down = |p: &Vec3| Some(-affine::distance_along(on, up, arr(*p))).filter(|by| *by > GAP_SLACK);
    let reached = |points: &[Vec3]| -> bool {
        let long = |p: &P3| run_length([clicked, *p]);
        let Some(end) = points.iter().map(|p| arr(*p)).min_by(|a, b| long(a).total_cmp(&long(b))) else { return false };
        let way = affine::parallelogram_point(end, clicked, [0.0; 3], -1.0, 0.0);
        other.face_hits_by_ray(clicked, way).is_ok_and(|hits| hits.iter().any(|h| long(&h.point) < long(&end) - TOUCH))
    };
    let past = own().filter_map(|points| deepest(points, &down).filter(|_| reached(points))).reduce(f64::max);
    // (past the pipe's middle the skin nearest the end is the far one)
    let by = match (own().filter_map(|points| deepest(points, &under)).reduce(f64::max), past) {
        (Some(by), past) if past.is_none_or(|past| past <= -0.5 * low) => by,
        (_, past) => past?.min(-low),
    };
    let pieces = boolean(body, other, BoolOp::Cut).ok().flatten()?.lumps().ok()?;
    if pieces.len() < 2 {
        return None;
    }
    let outside = pieces.into_iter().find(|piece| distance_within(piece, clicked, TOUCH) <= TOUCH)?;
    Some((wall.part, by, outside))
}

/// The part `body` of `sunk` where it goes right through the part `other` or ends in its far face, with no hole for it: how deep it
/// reaches into that one's metal, and the piece of it that is left on the floor. `None` where none is left standing on it, as with a hole.
fn pushed_through(body: &Body, other: &Body, sunk: &Sunk) -> Option<(f64, Body)> {
    let levels = |of: &Body| levels_along_direction(of, sunk.floor.into(), sunk.up.into()).ok();
    let pieces = boolean(body, other, BoolOp::Cut).ok().flatten()?.lumps().ok()?;
    let over = pieces.into_iter().find(|piece| levels(piece).is_some_and(|[low, high]| low.abs() <= GAP_SLACK && high > TOUCH))?;
    let [low, _] = levels(&boolean(body, other, BoolOp::Intersect).ok().flatten()?)?;
    Some((-low, over))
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
            [] if sunk.by > TOUCH && !stands_in(side) => {
                let (by, rest) = pushed_through(body, parts[sunk.under].1, &sunk)?;
                return Some((Sunk { by, ..sunk }, rest));
            }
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
