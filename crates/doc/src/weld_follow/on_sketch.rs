//! Tacks and spots put at points of a sketch (W89): each is saved with the sketch and the point's id
//! ([`FromEdges::sketch`](crate::weld::FromEdges::sketch)), and goes where the sketch has that point now.

use std::borrow::Cow;

use cad_values::Vec3;
use solidcraft_feature_weld::edge_place::same_place;
use solidcraft_geom::prelude::*;

use super::kept::tied;
use crate::construct::sketch_point_position;
use crate::eval::SolvedSketch;
use crate::weld::{FromEdges, FromSketch, WeldPick, WeldSettings};
use crate::{ModelBody, ModelState};

/// How near a place is to a sketch's point to be that point, mm: a script's rounded numbers, a solve's last digits.
const SAME: f64 = 1e-6;

/// `settings` with its points where their sketches have them on `state`. One whose sketch or point is gone, or that was moved
/// off its point since (a copy of the weld), stays where it is.
pub fn on_sketches<'a>(settings: &'a WeldSettings, state: &ModelState) -> Cow<'a, WeldSettings> {
    let mut now = Cow::Borrowed(settings);
    for (i, pick) in settings.picks.get("point").into_iter().flatten().enumerate() {
        let Some((point, from)) = moved(pick, state) else { continue };
        if let Some(pick) = now.to_mut().picks.get_mut("point").and_then(|picks| picks.get_mut(i)) {
            (pick.point, pick.from_edges) = (Some(point), Some(from));
        }
    }
    now
}

/// Where the sketch of the fixed point `pick` has it on `state`, and what it goes with there: of a weld on parts the part it
/// lies on now, the one it lay on first. `None` where it has not moved.
fn moved(pick: &WeldPick, state: &ModelState) -> Option<([f64; 3], FromEdges)> {
    let (at, from) = (pick.point?, pick.from_edges.as_ref()?);
    let tie = from.sketch.as_ref().filter(|tie| same_place(tie.at, at))?;
    let p = sketch_point_position(state, tie.sketch, &tie.point)?;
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

/// Saves with each point of `settings` that is a sketch's point on `state` which one it is, the sketch of the weld's path
/// first. Not with an imported one, which is a place in the world.
pub fn tie_sketch_points(settings: &mut WeldSettings, state: &ModelState) {
    let own = settings.path.as_ref().map(|path| path.sketch);
    for pick in settings.picks.get_mut("point").into_iter().flatten().filter(|p| p.source.is_none()) {
        let Some(at) = pick.point else { continue };
        let held = pick.from_edges.as_ref().and_then(|from| from.sketch.as_ref());
        if held.is_some_and(|tie| same_place(tie.at, at)) {
            continue;
        }
        let (first, others): (Vec<&SolvedSketch>, Vec<&SolvedSketch>) = state.sketches.iter().map(|ss| &**ss).partition(|ss| Some(ss.feature) == own);
        let found = first.into_iter().chain(others).find_map(|ss| Some((ss.feature, point_of(ss, Vec3::from(at))?)));
        if let Some((sketch, point)) = found {
            pick.from_edges.get_or_insert_with(FromEdges::default).sketch = Some(FromSketch { sketch, point, at });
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
