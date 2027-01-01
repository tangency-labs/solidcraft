//! The foot of one tube on another one read all round for [`crate::weld_inspected::tubular`] (H125): at places along the
//! standing tube's outer edge the angle between the tubes, how its end is cut and how far it stands off. Only where both
//! are tubes, round or box sections; a bevel is read, a J is not. The parts are only read.

use cad_geom::branch_foot::{BranchToe, on_ray};
use cad_geom::vector::{direction_between, directions_aligned, distance_along};
use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{GROOVE_REACH, Picked, TOUCH, WeldBuildRefusal, WeldNotice, arr, named, picked, plate_across, run_length};
use crate::weld::WeldSettings;
use crate::weld_inspected::notices as in_unit;
use crate::weld_inspected::tubular::{Place, TABLE, covers, off};
use crate::weld_surfacing::whole_face;

type P3 = [f64; 3];

/// Along one edge no more than about so many places are read.
const PLACES: usize = 12;
/// Rays start so far off a face (mm).
const OFF: f64 = 1.0;
/// The cosine of 10 degrees: a cut that turns by more on its way in is a J's.
const STRAIGHT: f64 = 0.9848;

/// What is told of the weld `s` where it goes round the foot of a tube on another one.
pub(super) fn told(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<WeldNotice> {
    let places = places(s, parts);
    if places.is_empty() { Vec::new() } else { in_unit(|inches| off(s, &places, inches).into_iter().collect(), s.inches) }
}

/// `why` the weld `s` is refused, with what is off in its joint between tubes: no builder fills a groove round a tube on a
/// round one yet, and its preparation is told all the same.
pub(super) fn refused(why: WeldBuildRefusal, s: &WeldSettings, parts: &[(&str, &Body)]) -> WeldBuildRefusal {
    let Some(found) = off(s, &places(s, parts), s.inches) else { return why };
    let plain = why.to_string();
    if plain.contains(TABLE) {
        return why;
    }
    let said = format!("{plain}. The joint's preparation is outside {TABLE} too: {}", found.said());
    WeldBuildRefusal::OnSheets { why: Box::new(why), said }
}

/// The places read round every foot of a tube on a tube among the parts picked.
pub(super) fn places(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Place> {
    if !covers(s) {
        return Vec::new();
    }
    let mut picks = picked(s, "groove", parts).unwrap_or_default();
    picks.extend(picked(s, "area", parts).unwrap_or_default());
    let mut on = named(&[&picks]);
    on.extend(plate_across(&picks, parts).map(|(part, _)| part));
    let mut out = Vec::new();
    for &branch in &on {
        for &chord in on.iter().filter(|chord| **chord != branch) {
            let own: Vec<Picked> = picks.iter().copied().filter(|p| p.part == branch && !s.all_around).collect();
            out.extend(foot(parts[branch].1, parts[chord].1, &own));
        }
    }
    out
}

/// The places round the foot of `branch` on `chord`: along the walls `picks` name, or along all where they name none.
fn foot(branch: &Body, chord: &Body, picks: &[Picked]) -> Vec<Place> {
    let edges: Vec<(Vec<usize>, Vec<P3>)> = branch
        .edge_faces_and_points()
        .iter()
        .map(|(faces, points)| (faces.iter().map(|&f| f as usize).collect(), points.iter().map(|&p| arr(p)).collect()))
        .collect();
    let mut read: Vec<([usize; 2], Place)> = Vec::new();
    for (edge, (faces, points)) in edges.iter().enumerate() {
        let &[f, g] = faces.as_slice() else { continue };
        for line in along(points) {
            read.extend([[f, g], [g, f]].into_iter().find_map(|on| Some((on, place([branch, chord], &edges, edge, on, line)?))));
        }
    }
    // the outer faces picked, or beside the cut or the edge picked, each round one with all its pieces
    let near: Vec<usize> =
        picks.iter().flat_map(|p| if p.edge { edges.get(p.index).map_or(Vec::new(), |e| e.0.clone()) } else { vec![p.index] }).collect();
    let mut walls: Vec<usize> = Vec::new();
    for ([outer, cut], _) in &read {
        if (near.contains(outer) || near.contains(cut)) && !walls.contains(outer) {
            walls.extend(whole_face(branch, *outer));
        }
    }
    read.retain(|([outer, _], _)| walls.is_empty() || walls.contains(outer));
    read.into_iter().map(|(_, place)| place).collect()
}

/// Places along an edge's `points`, each between its neighbours; the middle of a straight one that has its ends alone.
fn along(points: &[P3]) -> Vec<[P3; 3]> {
    if let &[a, b] = points {
        let middle = direction_between(a, b).map(|way| on_ray(a, way, run_length([a, b]) / 2.0));
        return middle.map(|m| [a, m, b]).into_iter().collect();
    }
    let every = (points.len() / PLACES).max(1);
    points.windows(3).step_by(every).filter_map(|three| three.try_into().ok()).collect()
}

/// The foot of `branch` on `chord` at the middle of `line`, on its edge `edge` between the outer face and the cut `on`.
fn place([branch, chord]: [&Body; 2], edges: &[(Vec<usize>, Vec<P3>)], edge: usize, on: [usize; 2], line: [P3; 3]) -> Option<Place> {
    let [outer, cut] = on;
    let [_, at, _] = line;
    let toe = BranchToe::new(line, normal(branch, outer, at)?, normal(branch, cut, at)?)?;
    let hit = chord.face_hits_by_ray(toe.above(OFF), toe.down()).ok()?.into_iter().next().filter(|hit| hit.distance < OFF + GROOVE_REACH)?;
    let facing = normal(chord, hit.face, hit.point)?;
    wall_of_tube(chord, &toe, hit.point, facing)?;
    // (read farther up where the end is cut at a slant)
    let wall = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().find_map(|up| wall_of_tube(branch, &toe, toe.above(up), toe.out))?;
    // the inner end of the face `face`, met from `from`, which lies on the edge `not`
    let inner = |face: usize, from: P3, not: usize| {
        let beside = edges.iter().enumerate().filter(|(i, (faces, _))| *i != not && faces.contains(&face));
        let met = beside.filter_map(|(i, (_, points))| toe.crossing(points, from).map(|(far, p)| (far, i, p)));
        let (_, i, p) = met.min_by(|a, b| a.0.total_cmp(&b.0))?;
        Some((i, branch.closest_to_point(&[], &[i], p).ok()??.to))
    };
    let through = |p: P3| toe.depth(p) > wall - TOUCH;
    let (end, root) = inner(cut, at, edge)?;
    if !directions_aligned(normal(branch, cut, at)?, normal(branch, cut, root)?, STRAIGHT, false) {
        return None;
    }
    let bore = if through(root) {
        root
    } else {
        let face = *edges.get(end)?.0.iter().find(|f| **f != cut)?;
        inner(face, root, end).map(|(_, p)| p).filter(|p| through(*p))?
    };
    let foot = toe.foot((hit.point, facing), [root, bore])?;
    // how far each stands off; over an opening in the other tube's wall, off its outside carried on
    let stands = |p: P3| {
        let back = facing.map(|v| -v);
        let under = chord.face_hits_by_ray(on_ray(p, facing, OFF), back).ok().and_then(|hits| hits.first().map(|hit| hit.distance - OFF));
        under.filter(|off| *off < wall).unwrap_or_else(|| distance_along(p, hit.point, facing))
    };
    let opening = stands(root).min(stands(bore)).max(0.0);
    Some(Place { foot, opening, land: run_length([root, bore]), wall, at })
}

/// How thick the wall of `body` is under its face near `at`, whose way out is `out`: `None` where it is no tube's, open to a
/// side or full, nor for the rounded corner of a box section.
fn wall_of_tube(body: &Body, toe: &BranchToe, at: P3, out: P3) -> Option<f64> {
    let inward = |from: P3, n: P3| body.face_hits_by_ray(on_ray(from, n, OFF), n.map(|v| -v)).ok();
    let first = inward(at, out)?.into_iter().next()?;
    // (straight in from the face itself: beside a round one `at` lies a little off it)
    let n = normal(body, first.face, first.point)?;
    // (the ray met another face: a pipe's skin from over its bevel, a box section's top at the edge of its groove)
    if !directions_aligned(n, out, STRAIGHT, false) {
        return None;
    }
    let back = n.map(|v| -v);
    let mut hits = inward(first.point, n)?;
    hits.dedup_by(|next, hit| next.distance - hit.distance < 1e-6);
    let [skin, bore, far, .., last] = hits.as_slice() else { return None };
    if !directions_aligned(normal(body, bore.face, bore.point)?, back, 0.99, false) {
        return None;
    }
    if let Some(FaceSurface::Cylinder { radius, .. }) = face_surface(body, skin.face)
        && (last.distance - skin.distance - 2.0 * radius).abs() > 0.02 * radius
    {
        return None;
    }
    let middle = on_ray(bore.point, back, (far.distance - bore.distance) / 2.0);
    let meets = |way: P3| body.face_hits_by_ray(middle, way).is_ok_and(|hits| !hits.is_empty());
    let shut = toe.across(n)?.into_iter().any(|way| meets(way) && meets(way.map(|v| -v)));
    shut.then_some(bore.distance - skin.distance)
}

/// The way out of the face `face` of `body` at `at`.
fn normal(body: &Body, face: usize, at: P3) -> Option<P3> {
    body.face_normal_at(face, at.into()).ok().flatten().map(arr)
}
