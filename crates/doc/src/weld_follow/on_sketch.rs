//! Tacks, spots, studs and the corners of a seam put at points of a sketch (W89): each is saved with the sketch and the
//! point's id ([`FromEdges::sketch`](crate::weld::FromEdges::sketch)), and goes where the sketch has that point now.

use std::borrow::Cow;

use cad_values::Vec3;
use solidcraft_feature_weld::edge_place::same_place;
use solidcraft_geom::prelude::*;

use super::TOUCH;
use super::kept::{click, tied};
use crate::construct::sketch_point_position;
use crate::eval::SolvedSketch;
use crate::naming::face_names;
use crate::weld::{FromEdges, FromSketch, WeldPick, WeldSettings};
use crate::{ModelBody, ModelState};

/// How near a place is to a sketch's point to be that point, mm: a script's rounded numbers, a solve's last digits.
const SAME: f64 = 1e-6;

/// The groups of picks of a weld of `weld_type` that are places: its fixed points, a seam's corners, a stud's clicks.
fn places(weld_type: &str) -> &'static [&'static str] {
    match weld_type {
        "seam" => &["point", "line"],
        "stud" => &["point", "area"],
        _ => &["point"],
    }
}

/// `settings` with its places where their sketches have them on `state`. One whose sketch or point is gone, or that was moved
/// off its point since (a copy of the weld), stays where it is.
pub fn on_sketches<'a>(settings: &'a WeldSettings, state: &ModelState) -> Cow<'a, WeldSettings> {
    let mut now = Cow::Borrowed(settings);
    for &group in places(&settings.weld_type) {
        for (i, pick) in settings.picks.get(group).into_iter().flatten().enumerate() {
            let to = if pick.point.is_some() {
                moved(pick, state).map(|(point, from)| WeldPick { point: Some(point), from_edges: Some(from), ..pick.clone() })
            } else {
                moved_on_face(pick, state)
            };
            let Some(to) = to else { continue };
            if let Some(pick) = now.to_mut().picks.get_mut(group).and_then(|picks| picks.get_mut(i)) {
                *pick = to;
            }
        }
    }
    now
}

/// Where a sketch of `was` that had a point at `p` has it on `now`; `None` where none had, or it has not moved.
pub fn sketch_point_went(p: Vec3, was: &ModelState, now: &ModelState) -> Option<Vec3> {
    let (sketch, point) = was.sketches.iter().find_map(|ss| Some((ss.feature, point_of(ss, p)?)))?;
    sketch_point_position(now, sketch, &point).filter(|to| to.dist(p) > SAME)
}

/// The click `pick` on a face, at the place its sketch has it on `state`, on whichever face of its part lies there. `None`
/// where it has not moved, or its part is not there.
fn moved_on_face(pick: &WeldPick, state: &ModelState) -> Option<WeldPick> {
    let (at, from, name) = (pick.face?, pick.from_edges.as_ref()?, pick.body.as_deref()?);
    let tie = from.sketch.as_ref().filter(|tie| same_place(tie.at, at))?;
    let mut p = sketch_point_position(state, tie.sketch, &tie.point)?;
    if tie.placed {
        p = crate::apply_point(&over(name, state)?, p);
    }
    if p.dist(Vec3::from(at)) <= SAME {
        return None;
    }
    let part = state.body(name).filter(|b| !b.body.is_mesh())?;
    let faces = part.body.faces_within(p, TOUCH).ok()?;
    let index = faces.iter().map(|(face, _)| *face).find(|face| pick.index == Some(*face)).or_else(|| Some(faces.first()?.0))?;
    let to = [p.x, p.y, p.z];
    let named = face_names(part).get(index).filter(|name| !name.is_empty()).cloned();
    let there = WeldPick { face: Some(to), index: Some(index), name: named, ..pick.clone() };
    let parts: Vec<&ModelBody> = state.bodies.iter().collect();
    let kept = click(part, &there, index, &parts).unwrap_or_default();
    Some(WeldPick { from_edges: Some(FromEdges { sketch: Some(FromSketch { at: to, ..tie.clone() }), ..kept }), ..there })
}

/// Where the sketch of the fixed point `pick` has it on `state`, and what it goes with there: of a weld on parts the part it
/// lies on now, the one it lay on first. `None` where it has not moved.
fn moved(pick: &WeldPick, state: &ModelState) -> Option<([f64; 3], FromEdges)> {
    let (at, from) = (pick.point?, pick.from_edges.as_ref()?);
    let tie = from.sketch.as_ref().filter(|tie| same_place(tie.at, at))?;
    let mut p = sketch_point_position(state, tie.sketch, &tie.point)?;
    if tie.placed {
        p = crate::apply_point(&over(from.part.as_deref()?, state)?, p);
    }
    if p.dist(Vec3::from(at)) <= SAME {
        return None;
    }
    let to = [p.x, p.y, p.z];
    let sketch = Some(FromSketch { at: to, ..tie.clone() });
    let Some(part) = &from.part else { return Some((to, FromEdges { sketch, ..FromEdges::default() })) };
    let mut parts: Vec<&ModelBody> = state.bodies.iter().filter(|b| !b.body.is_mesh()).collect();
    parts.sort_by_key(|b| b.name != *part);
    Some((to, FromEdges { sketch, ..tied(to, &parts).unwrap_or_default() }))
}

/// From where the component of `part` is placed first to where `part` stands. `None` where that is the first place: a
/// sketch in the component is drawn there.
fn over(part: &str, state: &ModelState) -> Option<crate::Mat> {
    let here = state.body(part)?;
    let first = state.body(here.definition_name()).filter(|first| first.name != here.name)?;
    Some(crate::mat_mul(&here.source_transform, &crate::mat_inverse(&first.source_transform)?))
}

/// Saves with each place of `settings` that is a sketch's point on `state` which one it is, the sketch of the weld's path
/// first; one on a part in a further place of its component also where that part's first place has it. Not with an
/// imported one, which is a place in the world. Nor the picks of a weld-on part's weld: they lie beside the part, on a sketch's point only by
/// chance, and the part goes with its own.
pub fn tie_sketch_points(settings: &mut WeldSettings, state: &ModelState) {
    if settings.on_part.is_some() {
        return;
    }
    let own = settings.path.as_ref().map(|path| path.sketch);
    let (first, others): (Vec<&SolvedSketch>, Vec<&SolvedSketch>) = state.sketches.iter().map(|ss| &**ss).partition(|ss| Some(ss.feature) == own);
    let find = |at: Vec3| first.iter().chain(&others).find_map(|ss| Some((ss.feature, point_of(ss, at)?)));
    let groups = places(&settings.weld_type);
    let picks = settings.picks.iter_mut().filter(|(group, _)| groups.contains(&group.as_str())).flat_map(|(_, picks)| picks);
    for pick in picks.filter(|p| p.source.is_none()) {
        let Some(at) = pick.point.or(pick.face) else { continue };
        let held = pick.from_edges.as_ref().and_then(|from| from.sketch.as_ref());
        if held.is_some_and(|tie| same_place(tie.at, at)) {
            continue;
        }
        let first_place = || {
            // (a point keeps its part itself, a click on a face has it)
            let by = over(pick.from_edges.as_ref().and_then(|from| from.part.as_deref()).or(pick.body.as_deref())?, state)?;
            find(crate::apply_point(&crate::mat_inverse(&by)?, Vec3::from(at)))
        };
        let (found, placed) = match find(Vec3::from(at)) {
            None => (first_place(), true),
            found => (found, false),
        };
        if let Some((sketch, point)) = found {
            pick.from_edges.get_or_insert_with(FromEdges::default).sketch = Some(FromSketch { sketch, point, at, placed });
        }
    }
}

/// The id of the point of `ss` at `at`, as [`sketch_point_position`] reads it: a drawn point, else a point of a 3D curve
/// (`curve:index`). Not the sketch's own origin, which never moves in it.
pub(crate) fn point_of(ss: &SolvedSketch, at: Vec3) -> Option<String> {
    let flat = ss.sketch.points.iter().find(|p| p.id != "origin" && ss.plane.to_world(p.pos).dist(at) <= SAME);
    flat.map(|p| p.id.clone()).or_else(|| {
        ss.sketch.wires.iter().filter(|wire| wire.ink_diameter.is_none()).find_map(|wire| {
            let points = if wire.fit.is_empty() && wire.pts.len() == 1 { &wire.pts } else { &wire.fit };
            points.iter().position(|p| p.dist(at) <= SAME).map(|index| format!("{}:{index}", wire.id))
        })
    })
}
