//! A weld-on part and its weld kept together: the part's placements put at new seats, the feet that are gone taken out
//! of the weld, and what the design says of a part read back.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cad_geom::prelude::*;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::joints::{JointKind, Snap, occurrence_world, resolve_origin};
use solidcraft_doc::{
    Document, MAX_FEATURES, Mat, ModelBody, ModelState, TimelineGroup, apply_point, apply_vector, mat_inverse, mat_mul, non_contiguous_timeline_group,
};

use solidcraft_doc::weld::WeldPick;
use solidcraft_doc::weld_follow::sketch_point_went;

use super::place_sketch::{self, Drawn};
use super::{Made, Seat, WeldKind};
use crate::cmd::{joints, parts};
use crate::params::bad;
use crate::{Result, Session};

const CMD: &str = "weld.part.edit (Weld-on Parts)";
/// Two points or directions are the same within this (mm).
const TOUCH: f64 = 1e-3;

/// Where a placement stands: its foot's middle and the way it points.
struct Standing {
    occurrence: u64,
    at: Vec3,
    up: Vec3,
}

/// The placements of `comp`, each occurrence once.
fn standing(s: &Session, comp: u64) -> Vec<Standing> {
    let placed = s.placed_document();
    let mut seen = BTreeSet::new();
    let own = placed.placements().into_iter().filter(|(c, ..)| *c == comp);
    own.filter_map(|(_, path, m)| {
        let occurrence = *path.last()?;
        seen.insert(occurrence).then(|| Standing { occurrence, at: apply_point(&m, Vec3::ZERO), up: apply_vector(&m, Vec3::Z) })
    })
    .collect()
}

/// The joint that seats placement `occurrence`: the rigid one that holds it on another part.
fn seat_joint(s: &Session, occurrence: u64) -> Option<u64> {
    let seats = |j: &&solidcraft_doc::joints::Joint| j.kind == JointKind::Rigid && !j.suppressed && j.b.occurrence == occurrence;
    s.doc.assembly.joints.iter().find(seats).map(|j| j.id)
}

/// The placements of `comp` that its layout put where they stand, each held there by its joint. A copy made by hand or by a pattern
/// has none. All of them where none has one: the part just made, or its joints deleted.
fn laid_out(s: &Session, comp: u64) -> Vec<Standing> {
    let all = standing(s, comp);
    let held = |p: &Standing| seat_joint(s, p.occurrence).is_some();
    if all.iter().any(held) { all.into_iter().filter(held).collect() } else { all }
}

/// Where the feet of `comp` stand that its layout put there, in the order of its placements.
pub(super) fn laid(s: &Session, comp: u64) -> Vec<Vec3> {
    laid_out(s, comp).into_iter().map(|p| p.at).collect()
}

/// Of `feet`, those of placements of `comp` that no layout put there, a hand's or a pattern's copies: each with its occurrence.
pub(super) fn copied(s: &Session, comp: u64, feet: &[Seat]) -> Vec<(u64, Seat)> {
    let own: BTreeSet<u64> = laid_out(s, comp).into_iter().map(|p| p.occurrence).collect();
    let copies = standing(s, comp).into_iter().filter(|p| !own.contains(&p.occurrence));
    copies.filter_map(|p| Some((p.occurrence, feet.iter().find(|seat| seat.at.dist(p.at) < TOUCH)?.clone()))).collect()
}

/// `copies` ([`copied`]) where they stand now: a pattern's went along with the part it copies. Also how many have no plate
/// under them any more.
///
/// # Errors
/// The model cannot be placed.
pub(super) fn still(s: &mut Session, comp: u64, copies: Vec<(u64, Seat)>) -> Result<(Vec<Seat>, usize)> {
    if copies.is_empty() {
        return Ok((Vec::new(), 0));
    }
    // (a pattern makes its copies from where the part stood when the design was last worked out)
    s.refresh();
    let world = s.world_state()?;
    let now: BTreeMap<u64, Vec3> = standing(s, comp).into_iter().map(|p| (p.occurrence, p.at)).collect();
    let (mut seats, mut lost) = (Vec::new(), 0);
    for (occurrence, seat) in copies {
        let Some(at) = now.get(&occurrence).copied() else { continue };
        let there = if at.dist(seat.at) < TOUCH { Some(seat) } else { on_host(&world, Seat { at, beside: seat.beside + (at - seat.at), ..seat }) };
        match there {
            Some(seat) => seats.push(seat),
            None => lost += 1,
        }
    }
    Ok((seats, lost))
}

/// The placements of `comp` and the joints that seat them.
pub(super) fn placements(s: &Session, comp: u64) -> (Vec<u64>, Vec<u64>) {
    let occurrences: Vec<u64> = standing(s, comp).into_iter().map(|p| p.occurrence).collect();
    let joints = occurrences.iter().filter_map(|o| seat_joint(s, *o)).collect();
    (occurrences, joints)
}

/// The history folder that holds the features of `comp`; its name is empty where it goes by the part's.
pub(super) fn folder_of(s: &Session, comp: u64) -> Option<TimelineGroup> {
    let own = |id: &u64| s.doc.feature(*id).is_some_and(|f| f.component == comp);
    let mut folder = s.doc.timeline_groups.iter().find(|g| !g.features.is_empty() && g.features.iter().all(own))?.clone();
    if s.doc.components.iter().any(|c| c.id == comp && c.name == folder.name) {
        folder.name.clear();
    }
    Some(folder)
}

/// Puts all that makes the part `comp`, its features and the joints that seat it, into one history folder: one step to the user (AlexanderMech,
/// 28 Dec 2026). `was` is the folder it had ([`folder_of`]), kept with its id, name and place. Where the features no longer lie next
/// to each other, a feature of the user's own among them, they stay as they are.
///
/// # Errors
/// The design has no id left.
pub(super) fn into_folder(s: &mut Session, comp: u64, was: Option<TimelineGroup>) -> Result<()> {
    let features: Vec<u64> = s.doc.features.iter().filter(|f| f.component == comp).map(|f| f.id).collect();
    let joints = placements(s, comp).1;
    let Some(first) = features.first() else { return Ok(()) };
    let mut groups = s.doc.timeline_groups.clone();
    let (id, parent, name) = match was {
        Some(was) => (was.id, was.parent, was.name),
        None => (s.doc_mut().new_object_id()?, None, String::new()),
    };
    groups.retain(|g| g.id != id);
    let parent = groups.iter().find(|g| g.features.contains(first)).map(|g| g.id).or(parent).filter(|id| groups.iter().any(|g| g.id == *id));
    for group in &mut groups {
        group.features.retain(|f| !features.contains(f));
        group.joints.retain(|j| !joints.contains(j));
    }
    let own = || s.doc.components.iter().find(|c| c.id == comp).map_or_else(String::new, |c| c.name.chars().take(128).collect());
    let name = if name.is_empty() { own() } else { name };
    groups.push(TimelineGroup { id, name, parent, features, joints });
    if groups.len() <= MAX_FEATURES && non_contiguous_timeline_group(&s.doc.features, &groups).is_none() {
        s.doc_mut().timeline_groups = groups;
    }
    Ok(())
}

/// Where the feet of `comp` stand, in the order of its placements.
pub(super) fn origins(s: &Session, comp: u64) -> Vec<Vec3> {
    standing(s, comp).into_iter().map(|p| p.at).collect()
}

/// The kind of the weld-on part `comp` and its solid, by what the design says of it.
///
/// # Errors
/// A component that is no weld-on part, or sizes that give no part.
pub(super) fn built(s: &Session, comp: u64) -> Result<(&'static WeldKind, Made)> {
    let part = s.doc.parts.get(&comp).ok_or_else(|| bad(CMD, "that component is not a weld-on part"))?;
    let k = super::kind(&part.family).ok_or_else(|| bad(CMD, "that component is not a weld-on part"))?;
    let typed = s.doc.weld_parts.get(&comp).map(|record| record.typed.clone()).unwrap_or_default();
    // (a typed part may have a size name of its own, an inch thread's)
    let listed = super::listed(k.rows, &part.size).is_some();
    let size = (listed || typed.is_empty()).then_some(part.size.as_str());
    let dims = super::dims(k, size, &typed, part.length).map_err(|e| bad(CMD, e))?;
    Ok((k, super::build::made(k, &dims).map_err(|e| bad(CMD, e))?))
}

/// The weld that holds `comp`: the one saved with it, or, for a copy whose weld was copied after it, the weld of
/// weld-on parts whose feet are all its own.
pub(super) fn weld_of(s: &Session, comp: u64) -> Option<u64> {
    let there = |id: &u64| s.doc.welds.iter().any(|w| w.id == *id);
    if let Some(id) = s.doc.weld_parts.get(&comp).and_then(|record| record.weld).filter(there) {
        return Some(id);
    }
    let held: BTreeSet<u64> = s.doc.weld_parts.values().filter_map(|record| record.weld).collect();
    let own: BTreeSet<String> = frames(s, comp).into_iter().map(|(name, _)| name).collect();
    let feet = |w: &&solidcraft_doc::weld::WeldRecord| {
        let ring = w.settings.picks.get("ring").map(Vec::as_slice).unwrap_or_default();
        !ring.is_empty() && ring.iter().all(|p| p.body.as_ref().is_some_and(|body| own.contains(body)))
    };
    let mut free = s.doc.welds.iter().filter(|w| w.settings.on_part.is_some() && !held.contains(&w.id));
    free.find(feet).map(|w| w.id)
}

/// The bodies of the placements of `comp`, each with the middle of its foot.
fn frames(s: &Session, comp: u64) -> Vec<(String, Vec3)> {
    let own = s.model.state();
    let all = s.placed_document().body_frames_with_source(&own);
    all.into_iter().filter(|(_, _, owner, ..)| *owner == comp).map(|(name, .., frame)| (name, apply_point(&frame, Vec3::ZERO))).collect()
}

/// What to say where placements of `comp` stand in each other. Feet that are not round can meet at their corners though their
/// middles are farther apart than a foot is wide, and `seats` does not know yet which way they will look.
pub(super) fn in_each_other(s: &Session, comp: u64) -> Result<Option<String>> {
    let world = s.world_state()?;
    let own = frames(s, comp).into_iter().filter_map(|(name, _)| {
        let body = &world.body(&name)?.body;
        Some((body, body.exact_bounds().ok()?))
    });
    let own: Vec<_> = own.collect();
    let mut pairs = 0_usize;
    for (n, (one, room)) in own.iter().enumerate() {
        // (side by side they only touch)
        let room = room.inflated(-TOUCH);
        for (other, _) in own.iter().skip(n + 1).filter(|(_, there)| room.meets(there)) {
            let both = solidcraft_kernel::boolean(one, other, solidcraft_kernel::BoolOp::Intersect).map_err(|e| bad(CMD, e.to_string()))?;
            pairs += usize::from(both.is_some());
        }
    }
    Ok(match pairs {
        0 => None,
        1 => Some("Two of the parts stand in each other: set them farther apart.".into()),
        n => Some(format!("At {n} places two of the parts stand in each other: set them farther apart.")),
    })
}

/// The feet of `comp` that weld `weld` holds, each on the face the weld has for it.
pub(super) fn welded_seats(s: &Session, comp: u64, weld: u64) -> Vec<Seat> {
    held_feet(s, comp, weld).into_iter().map(|foot| foot.seat).collect()
}

/// A foot a weld holds: its seat, and the weld's picks of the foot's edge and of the face beside it.
struct Held {
    seat: Seat,
    ring: WeldPick,
    area: WeldPick,
}

fn held_feet(s: &Session, comp: u64, weld: u64) -> Vec<Held> {
    let Some((now, _)) = s.weld_to_edit(weld) else { return Vec::new() };
    let picks = |group: &str| now.picks.get(group).cloned().unwrap_or_default();
    let feet: BTreeMap<String, Vec3> = frames(s, comp).into_iter().collect();
    let seat = |at: Vec3, area: &WeldPick| Some(Seat { at, body: area.body.clone()?, face: area.index?, beside: Vec3::from(area.face?) });
    let faces = picks("area");
    let ring = picks("ring").into_iter().filter_map(|ring| Some((*feet.get(ring.body.as_ref()?)?, ring)));
    // (by nearness: a foot whose edge is gone leaves its face behind)
    ring.filter_map(|(at, ring)| {
        let seats = faces.iter().filter_map(|area| Some((seat(at, area)?, area)));
        let (seat, area) = seats.min_by(|(a, _), (b, _)| a.beside.dist(at).total_cmp(&b.beside.dist(at)))?;
        Some(Held { seat, ring, area: area.clone() })
    })
    .collect()
}

/// The placements of `comp`, each with its foot's seat in `weld`; `None` for one that is not welded.
pub(super) fn seats_of(s: &Session, comp: u64, weld: u64) -> Vec<(u64, Option<Seat>)> {
    let feet = welded_seats(s, comp, weld);
    let seat = |p: &Standing| feet.iter().find(|seat| seat.at.dist(p.at) < TOUCH).cloned();
    standing(s, comp).into_iter().map(|p| (p.occurrence, seat(&p))).collect()
}

/// A seat as a joint takes it.
struct Spot {
    /// The part it is on: the occurrences from the design down to it.
    path: Vec<u64>,
    middle: Vec3,
    up: Vec3,
    /// The middle is a hole's.
    hole: bool,
}

/// The placement of a new part on `seat`, turned as its joint will turn it; `None` where the seat gives none.
///
/// # Errors
/// A seat whose face is gone.
pub(super) fn pose(s: &Session, seat: &Seat) -> Result<Option<Mat>> {
    let Some(spot) = spots(s, std::slice::from_ref(seat))?.pop() else { return Ok(None) };
    let world = s.world_state()?;
    Ok(world.body(&seat.body).and_then(|part| super::outline::seated(&part.source_transform, spot.up, spot.middle)))
}

/// Each of `seats` with the middle of its foot, the way out of its face and the placement that face is on.
fn spots(s: &Session, seats: &[Seat]) -> Result<Vec<Spot>> {
    let world = s.world_state()?;
    let own = s.model.state();
    let frames = s.placed_document().body_frames_with_source(&own);
    let paths: BTreeMap<String, Vec<u64>> = frames.into_iter().map(|(name, _, _, path, _)| (name, path)).collect();
    // the way out of each flat face, and the circles of its rim; of a round one neither
    let mut faces: BTreeMap<(&str, usize), (Option<Vec3>, Vec<(Vec3, f64)>)> = BTreeMap::new();
    let mut out = Vec::with_capacity(seats.len());
    for seat in seats {
        let key = (seat.body.as_str(), seat.face);
        let body = &world.body(&seat.body).ok_or_else(|| bad(CMD, format!("part `{}` is not there", seat.body)))?.body;
        let told = |e: String| bad(CMD, e);
        if let std::collections::btree_map::Entry::Vacant(place) = faces.entry(key) {
            let up = body.face_plane_normal(seat.face).map_err(|e| told(e.to_string()))?.map(|n| Vec3::from(n.value));
            let rim = if up.is_some() { body.rim_edges(&[seat.face]).map_err(|e| told(e.to_string()))? } else { Vec::new() };
            let circles = rim.into_iter().filter_map(|e| solidcraft_kernel::edge_circle(body, e)).map(|c| (c.center, c.radius)).collect();
            place.insert((up, circles));
        }
        let Some((up, circles)) = faces.get(&key) else { continue };
        // (a round face looks another way at each place)
        let up = match up {
            Some(up) => *up,
            None => {
                let there = body.face_normal_at(seat.face, seat.at).map_err(|e| told(e.to_string()))?;
                there.ok_or_else(|| told("a weld-on part stands on a flat face".into()))?
            }
        };
        let on = circles.iter().find(|(middle, radius)| (middle.dist(seat.at) - radius).abs() < TOUCH);
        let path = paths.get(&seat.body).cloned().unwrap_or_default();
        out.push(Spot { path, middle: on.map_or(seat.at, |(middle, _)| *middle), up, hole: on.is_some() });
    }
    Ok(out)
}

/// Makes the placements of the weld-on part `comp` that its layout put down ([`laid_out`]) stand at `seats`, no more and no fewer: one
/// that stands there already stays, others are moved, then more are added, and what is left over is removed last. The user's own copies
/// and a pattern's stay where they are. Gives the placements and the joints that seat them, both in the order of `seats`. The
/// part's record and its weld are left as they are.
///
/// Each is seated by the exact face and place of its seat, not by a point in space as `parts.insert` does: that looks
/// for a hole up to 2 mm around the point, and would seat a part in a bore that runs 2 mm under the face.
///
/// # Errors
/// A seat whose face is gone, and what `joint.create` refuses.
pub(crate) fn relay(s: &mut Session, comp: u64, seats: &[Seat]) -> Result<(Vec<u64>, Vec<u64>)> {
    s.refresh();
    let spots = spots(s, seats)?;
    // A weld holds its parts where they stand: it lets go of them while they are put elsewhere.
    let weld = s.doc.weld_parts.get(&comp).and_then(|record| record.weld);
    let was = suppressed(s, weld, true);
    let done = put(s, comp, &spots);
    if let Some(was) = was {
        suppressed(s, weld, was);
    }
    let done = done?;
    s.refresh();
    Ok(done)
}

/// Suppresses `weld` or brings it back; gives what it was.
fn suppressed(s: &mut Session, weld: Option<u64>, on: bool) -> Option<bool> {
    let id = weld?;
    let weld = s.doc_mut().welds.iter_mut().find(|w| w.id == id)?;
    Some(std::mem::replace(&mut weld.suppressed, on))
}

fn put(s: &mut Session, comp: u64, spots: &[Spot]) -> Result<(Vec<u64>, Vec<u64>)> {
    let mut seated: Vec<Option<(u64, u64)>> = vec![None; spots.len()];
    let mut free = Vec::new();
    for now in laid_out(s, comp) {
        let there = spots.iter().position(|spot| spot.middle.dist(now.at) < TOUCH && spot.up.dist(now.up) < TOUCH);
        match (there, seat_joint(s, now.occurrence)) {
            (Some(n), Some(joint)) if seated[n].is_none() => seated[n] = Some((now.occurrence, joint)),
            _ => free.push(now.occurrence),
        }
    }
    let mut free = free.into_iter();
    let name = s.doc.components.iter().find(|c| c.id == comp).map_or_else(String::new, |c| c.name.clone());
    parts::leaving_evaluation(s, parts::SEATING, |s| {
        for (n, spot) in spots.iter().enumerate().filter(|(n, _)| seated[*n].is_none()).collect::<Vec<_>>() {
            let occurrence = match free.next() {
                Some(occurrence) => {
                    loosen(s, occurrence);
                    occurrence
                }
                None => {
                    let copy = s.execute("occurrence.copy", &json!({"component": comp}))?;
                    copy["occurrence"].as_u64().ok_or_else(|| bad(CMD, "the copy has no occurrence"))?
                }
            };
            let label = if n == 0 { format!("{name} seat") } else { format!("{name} seat {}", n + 1) };
            let joint = json!({"type": "rigid", "a": host(spot), "b": foot(s, occurrence), "name": label});
            let joint = s.execute("joint.create", &joint)?["joint"].as_u64().ok_or_else(|| bad(CMD, "the joint has no id"))?;
            // (as the sketch of its places: shown again by its eye)
            s.visibility.hidden_joints.push(joint);
            seated[n] = Some((occurrence, joint));
        }
        Ok(())
    })?;
    take_out(s, &free.collect())?;
    Ok(seated.into_iter().flatten().unzip())
}

/// Takes the placements `gone` out of the design, with the joints that seat them.
pub(super) fn take_out(s: &mut Session, gone: &BTreeSet<u64>) -> Result<()> {
    if gone.is_empty() {
        return Ok(());
    }
    s.doc_mut().remove_pattern_seeds(gone)?;
    let joints = s.doc_mut().remove_occurrences(gone);
    s.visibility.hidden_joints.retain(|h| !joints.contains(h));
    for occurrence in gone {
        s.clear_pending_move(*occurrence);
    }
    Ok(())
}

/// Takes away the joints that seat placement `occurrence`; it stays where it is.
fn loosen(s: &mut Session, occurrence: u64) {
    let seats = |j: &&solidcraft_doc::joints::Joint| j.kind == JointKind::Rigid && j.b.occurrence == occurrence;
    let ids: Vec<u64> = s.doc.assembly.joints.iter().filter(seats).map(|j| j.id).collect();
    joints::delete_joints(s.doc_mut(), &ids);
    s.visibility.hidden_joints.retain(|h| !ids.contains(h));
}

/// The side of the joint on the part welded to: a hole's middle follows the hole, a place on the face stays there.
fn host(spot: &Spot) -> Value {
    let mut side = json!({"occurrence": spot.path.last().copied().unwrap_or(0), "z": spot.up});
    side[if spot.hole { "circle" } else { "point" }] = json!(spot.middle);
    if !spot.path.is_empty() {
        side["path"] = json!(spot.path);
    }
    side
}

/// The side of the joint on the weld-on part: the middle of its foot, looking into the plate.
fn foot(s: &Session, occurrence: u64) -> Value {
    let world = occurrence_world(&s.doc, occurrence);
    json!({"occurrence": occurrence, "point": apply_point(&world, Vec3::ZERO), "z": apply_vector(&world, -Vec3::Z)})
}

/// A weld-on part with its weld as it was before something was deleted.
pub(crate) struct Welded {
    comp: u64,
    weld: Option<u64>,
    /// How often the part was placed.
    placed: usize,
    feet: Vec<Held>,
    /// The points it stands at that were made for weld-on parts.
    points: Vec<Drawn>,
}

fn placed(s: &Session, comp: u64) -> usize {
    s.doc.placements().iter().filter(|(c, ..)| *c == comp).count()
}

/// The weld-on parts and their welds, to hand to [`refit`] after placements were deleted.
pub(crate) fn welded(s: &Session) -> Vec<Welded> {
    let state = s.model.state();
    let part = |(&comp, record): (&u64, &solidcraft_doc::weld_on::WeldPart)| {
        let feet = record.weld.map(|weld| held_feet(s, comp, weld)).unwrap_or_default();
        Welded { comp, weld: record.weld, placed: placed(s, comp), feet, points: place_sketch::drawn_at(&state, &record.at) }
    };
    s.doc.weld_parts.iter().map(part).collect()
}

/// Of the points `w` stood at those no part stands at any more: all with the part itself, else that of each placement that went.
/// A row, a grid or a circle keeps the one it is set out from.
fn left(s: &Session, w: &mut Welded) -> Vec<Drawn> {
    let mut points = std::mem::take(&mut w.points);
    // (another part may stand at one of them: in the middle of a circle)
    let others = s.doc.weld_parts.iter().filter(|(comp, _)| **comp != w.comp).flat_map(|(_, record)| &record.at);
    let others: Vec<Vec3> = if points.is_empty() { Vec::new() } else { others.map(|at| Vec3::from(*at)).collect() };
    points.retain(|point| others.iter().all(|at| at.dist(point.at) >= TOUCH));
    let Some(record) = s.doc.weld_parts.get(&w.comp) else { return points };
    if points.is_empty() || record.layout.is_some() || placed(s, w.comp) >= w.placed {
        return Vec::new();
    }
    let stand = origins(s, w.comp);
    let (stays, gone): (Vec<Drawn>, Vec<Drawn>) = points.into_iter().partition(|point| stand.iter().any(|at| at.dist(point.at) < TOUCH));
    // (none stands at its point: the plate was moved, and which one went is not known)
    if stays.is_empty() { Vec::new() } else { gone }
}

/// Takes the feet of deleted placements out of their welds, and their points out of the sketch made for them: each weld whose part is placed fewer times than in `was` is
/// laid anew round the feet that are left, and goes with its last one. It keeps its id, number and look.
///
/// (Needed for the feet that stay too: a component's first placement gives its bodies their plain names, so with it
/// gone those of the next one are renamed, and the weld's picks would name the wrong part.)
///
/// # Errors
/// The model cannot be placed.
pub(crate) fn refit(s: &mut Session, mut was: Vec<Welded>) -> Result<()> {
    let points: Vec<Drawn> = was.iter_mut().flat_map(|w| left(s, w)).collect();
    let holds = |w: &Welded| w.weld.is_some() && s.doc.weld_parts.get(&w.comp).is_some_and(|record| record.weld == w.weld);
    let fewer: Vec<Welded> = was.into_iter().filter(|w| holds(w) && placed(s, w.comp) < w.placed).collect();
    if !fewer.is_empty() {
        s.refresh();
        lay_again(s, fewer)?;
    }
    if points.is_empty() { Ok(()) } else { place_sketch::take_out(s, points) }
}

/// How many placements component `comp` has in `doc`: those of a suppressed or rolled back pattern too, but not a
/// copy at rest past the count of its pattern ([`solidcraft_doc::config::ConfigTable::resting_copies`]).
fn kept_count(doc: &Document, comp: u64) -> usize {
    doc.occurrences.iter().filter(|o| o.component == comp && !doc.configs.resting_copies.contains(&o.id)).count()
}

/// [`refit`] for the copies of a pattern that went since `before`, however it came to make fewer (edited, or a parameter
/// it reads). A copy that a suppressed or rolled back pattern only does not show is not gone, and its foot stays.
///
/// # Errors
/// The model cannot be placed.
pub(crate) fn trim(s: &mut Session, before: &Document) -> Result<()> {
    let held = s.doc.weld_parts.iter().filter_map(|(comp, record)| Some((*comp, record.weld?)));
    let fewer = held.filter(|(comp, _)| kept_count(&s.doc, *comp) < kept_count(before, *comp));
    // (what was deleted by hand is out of the weld by now)
    let lost = fewer.filter(|(comp, weld)| {
        let there: BTreeSet<String> = frames(s, *comp).into_iter().map(|(name, _)| name).collect();
        let ring = s.weld_to_edit(*weld).and_then(|(mut now, _)| now.picks.remove("ring")).unwrap_or_default();
        ring.iter().filter_map(|p| p.body.as_ref()).any(|body| !there.contains(body))
    });
    let part = |(comp, weld)| Welded { comp, weld: Some(weld), placed: 0, feet: held_feet(s, comp, weld), points: Vec::new() };
    let lost: Vec<Welded> = lost.map(part).collect();
    if lost.is_empty() { Ok(()) } else { lay_again(s, lost) }
}

/// A placement's body in the model of its own component: its name there and where the placement stands.
fn framed(doc: &Document, own: &ModelState) -> BTreeMap<String, (String, u64, Mat)> {
    let all = doc.body_frames_with_source(own).into_iter();
    all.map(|(name, source, _, path, frame)| (name, (source, path.last().copied().unwrap_or(0), frame))).collect()
}

/// A seat's joint and where it goes: the place, the way out and across of its origin.
struct Shift {
    joint: u64,
    weld: u64,
    /// Which of the clicks beside the feet goes along, and by how much more than the part under it: that of a foot set at a
    /// sketch's point, which went another way.
    click: (usize, Vec3),
    point: Vec3,
    z: Vec3,
    x: Option<Vec3>,
}

/// The design and its model that weld-on parts are followed from, after a command that changed the design from `before`, its model
/// then `was`. While the history is rolled back or a sketch is open, parts of the model are missing: nothing is followed then, and
/// what was there before is held until all of it is there again.
pub(crate) fn since(s: &mut Session, before: &Arc<Document>, was: Option<&Arc<ModelState>>) -> Option<(Arc<Document>, Arc<ModelState>)> {
    let now = || Some((Arc::clone(before), Arc::clone(was?)));
    if s.doc.weld_parts.is_empty() {
        s.weld_on_held = None;
        return None;
    }
    if s.doc.marker.is_some() || s.active_sketch.is_some() {
        s.weld_on_held = s.weld_on_held.take().or_else(now);
        return None;
    }
    s.weld_on_held.take().or_else(now)
}

/// Takes the weld-on parts that stand at a place of a face along with it, where the features of the part they stand on moved,
/// raised or drew it elsewhere since `before`, whose model was `was`: as the click beside each foot went, which its weld keeps
/// (W660). Their joints hold them at a point of that part, which knows no feature; one on a hole follows the hole by itself.
/// One put at a sketch's point goes with that point, a row, a grid or a circle set out from one all together (W89).
///
/// # Errors
/// The model cannot be placed.
pub(crate) fn follow(s: &mut Session, before: &Document, was: &ModelState) -> Result<()> {
    let shifts = shifts(s, before, was);
    if shifts.is_empty() {
        return Ok(());
    }
    // (a weld holds its parts where they stand)
    let welds: BTreeSet<u64> = shifts.iter().map(|shift| shift.weld).collect();
    let held: Vec<(u64, Option<bool>)> = welds.iter().map(|&weld| (weld, suppressed(s, Some(weld), true))).collect();
    for shift in &shifts {
        click_along(s, shift.weld, shift.click)?;
    }
    let now = s.model.state();
    for record in s.doc_mut().weld_parts.values_mut().filter(|record| record.weld.is_some_and(|weld| welds.contains(&weld))) {
        for at in &mut record.at {
            if let Some(to) = sketch_point_went(Vec3::from(*at), was, &now) {
                *at = to.into();
            }
        }
    }
    for Shift { joint, point, z, x, .. } in shifts {
        if let Some(joint) = s.doc_mut().assembly.joints.iter_mut().find(|j| j.id == joint) {
            joint.a.snap = Snap::Point { point, z: Some(z), x, slot_faces: None };
        }
    }
    s.refresh();
    for (weld, was) in held {
        suppressed(s, Some(weld), was.unwrap_or(false));
    }
    s.refresh();
    Ok(())
}

/// Saves the click beside foot `n` of `weld` where its part has taken it, moved by `by`, onto the face of the part that lies
/// there, named and kept there as a new one. Off the part it stays where it was: the foot has no room there either.
fn click_along(s: &mut Session, weld: u64, (n, by): (usize, Vec3)) -> Result<()> {
    // (no way out here: the welds are let go of, and are held again only at the end of [`follow`])
    let Ok(world) = s.world_state() else { return Ok(()) };
    let Some((now, _)) = s.weld_to_edit(weld) else { return Ok(()) };
    let Some(pick) = now.picks.get("area").and_then(|area| area.get(n)) else { return Ok(()) };
    let (Some(at), Some(part)) = (pick.face, pick.body.as_deref().and_then(|body| world.body(body))) else { return Ok(()) };
    let to = Vec3::from(at) + by;
    let faces = part.body.faces_within(to, TOUCH).unwrap_or_default();
    let Some(face) = faces.iter().map(|(face, _)| *face).find(|face| pick.index == Some(*face)).or(faces.first().map(|(face, _)| *face)) else {
        return Ok(());
    };
    let moved = solidcraft_doc::weld::WeldPick { face: Some(to.into()), index: Some(face), name: None, from_edges: None, ..pick.clone() };
    if let Some(saved) = s.doc_mut().welds.iter_mut().find(|w| w.id == weld)
        && let Some(pick) = saved.settings.picks.get_mut("area").and_then(|area| area.get_mut(n))
    {
        *pick = moved;
        solidcraft_doc::weld_follow::name_new_picks(&mut saved.settings, &world.bodies.iter().collect::<Vec<_>>());
    }
    Ok(())
}

fn shifts(s: &Session, before: &Document, was: &ModelState) -> Vec<Shift> {
    let now = s.model.state();
    let parts = s.doc.weld_parts.iter().filter(|(comp, _)| before.weld_parts.contains_key(*comp));
    let welds: Vec<(u64, u64)> = parts.filter_map(|(comp, record)| Some((*comp, record.weld?))).collect();
    if welds.is_empty() {
        return Vec::new();
    }
    let (old, new) = (framed(before, was), framed(&s.placed_document(), &now));
    let mut out = Vec::new();
    for (comp, weld) in welds {
        let Some(saved) = before.welds.iter().find(|w| w.id == weld && !w.suppressed) else { continue };
        let (Some((settings, _)), Ok((k, m))) = (s.weld_to_edit(weld), built(s, comp)) else { continue };
        let group = |settings: &solidcraft_doc::weld::WeldSettings, key: &str| settings.picks.get(key).cloned().unwrap_or_default();
        let (rings, beside, there) = (group(&settings, "ring"), group(&saved.settings, "area"), group(&settings, "area"));
        // (each foot has its click beside it, in the same order: `lay`)
        if rings.len() != there.len() || beside.len() != there.len() {
            continue;
        }
        let half = super::seat::half(k, &m);
        // (what is set out from one place goes with that place)
        let laid = s.doc.weld_parts.get(&comp).filter(|record| record.layout.is_some());
        let anchor = laid.and_then(|record| record.at.first()).map(|at| Vec3::from(*at));
        for (n, ((ring, a), b)) in rings.iter().zip(&beside).zip(&there).enumerate() {
            let shift = || {
                let (_, occurrence, _) = new.get(ring.body.as_deref()?)?;
                let joint = seat_joint(s, *occurrence)?;
                let joint = s.doc.assembly.joints.iter().find(|j| j.id == joint)?;
                let Snap::Point { point, z: Some(z), x, slot_faces: None } = &joint.a.snap else { return None };
                // (set out anew by the command itself)
                before.assembly.joints.iter().find(|j| j.id == joint.id && j.a == joint.a)?;
                let ((name, _, stood), (source, _, stands)) = (old.get(a.body.as_deref()?)?, new.get(b.body.as_deref()?)?);
                let (from, to) = (was.body(name)?, now.body(source)?);
                let own = |frame: &Mat, p: [f64; 3]| Some(apply_point(&mat_inverse(frame)?, Vec3::from(p)));
                let (a, b) = (own(stood, a.face?)?, own(stands, b.face?)?);
                // (moved away from its foot by hand, or left behind once: not this part's place)
                if !(half - TOUCH..=half + 1.0 + TOUCH).contains(&a.dist(*point)) {
                    return None;
                }
                let turn = mat_mul(&to.support_frame(), &mat_inverse(&from.support_frame())?);
                let along = apply_point(&turn, *point) + (b - apply_point(&turn, a));
                let anchor = anchor.unwrap_or(*point);
                let went = sketch_point_went(anchor, was, &now).map_or(along, |to| *point + (to - anchor));
                let click = (n, apply_vector(stands, went - along));
                let up = apply_vector(&turn, *z);
                let turned = up.dist(*z) > TOUCH || apply_vector(&turn, Vec3::X).dist(Vec3::X) > TOUCH;
                if went.dist(*point) < TOUCH && !turned || to.body.faces_within(went, TOUCH).ok()?.is_empty() {
                    return None;
                }
                // (what stands turned, a nut's or a tab's sides, turns along)
                let across = || {
                    let frame = resolve_origin(&s.doc, &now, &joint.a).ok().filter(|_| joint.a.inside.is_empty())?;
                    Some(apply_vector(&turn, apply_vector(&frame, Vec3::X)))
                };
                Some(Shift { joint: joint.id, weld, click, point: went, z: up, x: if turned { across().or(*x) } else { *x } })
            };
            out.extend(shift());
        }
    }
    out
}

/// Whether a stud that a stud weld holds lies elsewhere on `world` than on `was`, by the features of its own body.
fn drawn_elsewhere(s: &Session, was: &ModelState, world: &ModelState) -> bool {
    let now = s.model.state();
    let studs = s.doc.welds.iter().filter(|w| !w.suppressed && w.settings.weld_type == "stud");
    let names: BTreeSet<&str> = studs.flat_map(|w| w.settings.picks.values().flatten()).filter_map(|p| p.body.as_deref()).collect();
    names.into_iter().filter_map(|name| world.body(name)).any(|b| {
        let room = |state: &ModelState| state.body(b.definition_name())?.body.exact_bounds().ok();
        match (room(was), room(&now)) {
            (Some(a), Some(b)) => a.min.dist(b.min) > TOUCH || a.max.dist(b.max) > TOUCH,
            _ => false,
        }
    })
}

/// What to say after a command that changed the design from `before`, its model then `was`: of the placements of weld-on parts
/// made since that no weld holds, copied by hand, of welds kept though a part they stand on is not there now
/// ([`lay_again`]), and of studs that were moved over those of another weld, by their placement or
/// by their own features, which no weld command looked at.
pub(crate) fn told_since(s: &Session, before: &Document, was: Option<&ModelState>) -> Vec<String> {
    let there = |id: u64| s.doc.welds.iter().any(|w| w.id == id);
    let mut told = Vec::new();
    for (comp, record) in &s.doc.weld_parts {
        if before.weld_parts.contains_key(comp)
            && kept_count(&s.doc, *comp) < kept_count(before, *comp)
            && let Some(weld) = s.doc.welds.iter().find(|w| Some(w.id) == record.weld && !w.suppressed)
            && let Ok(world) = s.world_state()
        {
            let on: BTreeSet<&str> = weld.settings.picks.get("area").into_iter().flatten().filter_map(|p| p.body.as_deref()).collect();
            let gone: Vec<&str> = on.into_iter().filter(|name| world.body(name).is_none()).collect();
            if !gone.is_empty() {
                told.push(format!("{} is kept without beads there, as {} is not in the design now.", weld.name(), gone.join(", ")));
            }
        }
        let more = before.weld_parts.contains_key(comp) && kept_count(&s.doc, *comp) > kept_count(before, *comp);
        if !(more && record.weld.is_some_and(there)) {
            continue;
        }
        let rings = s.doc.welds.iter().filter_map(|w| w.settings.picks.get("ring")).flatten();
        let held: BTreeSet<&str> = rings.filter_map(|p| p.body.as_deref()).collect();
        let loose = frames(s, *comp).iter().filter(|(name, _)| !held.contains(name.as_str())).count();
        let name = s.doc.components.iter().find(|c| c.id == *comp).map_or("the part", |c| c.name.as_str());
        match loose {
            0 => {}
            1 => told.push(format!("A copy of {name} has no weld: put it on its plate, then edit the part and press OK to weld it.")),
            n => told.push(format!("{n} copies of {name} have no weld: put them on their plate, then edit the part and press OK to weld them.")),
        }
    }
    let studs = s.doc.welds.iter().filter(|w| !w.suppressed && w.settings.weld_type == "stud").count();
    if studs > 1
        && let Ok(world) = s.world_state()
        && (s.placed_document().placements() != before.placements() || was.is_some_and(|was| drawn_elsewhere(s, was, &world)))
    {
        told.extend(s.studs_told_anew(&world).iter().map(|text| s.weld_text(text)));
    }
    told
}

/// Lays the weld of each of `parts` round the feet it has left, or takes it away with the last one. Where it cannot be laid
/// now (its plate is suppressed) it is kept on the feet that are left, and has its beads again once it can ([`told_since`]).
fn lay_again(s: &mut Session, parts: Vec<Welded>) -> Result<()> {
    for part in parts {
        let Some(weld) = part.weld else { continue };
        let world = s.world_state()?;
        let stand = frames(s, part.comp);
        let here = |foot: &Held| stand.iter().find(|(_, at)| at.dist(foot.seat.at) < TOUCH).map(|(name, _)| name.clone());
        let feet: Vec<(String, Held)> = part.feet.into_iter().filter_map(|foot| Some((here(&foot)?, foot))).collect();
        if feet.is_empty() {
            crate::cmd::weld::remove(s, &[weld]);
            continue;
        }
        let seats: Vec<Seat> = feet.iter().filter_map(|(_, foot)| on_host(&world, foot.seat.clone())).collect();
        let laid =
            seats.len() == feet.len() && built(s, part.comp).and_then(|(k, m)| super::weld::lay(s, part.comp, &seats, k, &m, Some(weld))).is_ok();
        if laid {
            continue;
        }
        // (the placements that are left may have other names now)
        let (ring, area) = feet.into_iter().map(|(name, foot)| (WeldPick { body: Some(name), ..foot.ring }, foot.area)).unzip();
        if let Some(saved) = s.doc_mut().welds.iter_mut().find(|w| w.id == weld) {
            saved.settings.picks.insert("ring".into(), ring);
            saved.settings.picks.insert("area".into(), area);
        }
    }
    s.refresh();
    Ok(())
}

/// `seat` with the part and the face its place beside the foot lies on now; `None` where that part is gone.
fn on_host(world: &ModelState, seat: Seat) -> Option<Seat> {
    let face = |b: &ModelBody| {
        let near = if b.body.is_mesh() { Vec::new() } else { b.body.faces_within(seat.beside, TOUCH).unwrap_or_default() };
        near.first().map(|(face, _)| *face)
    };
    let same = world.body(&seat.body).and_then(|b| Some((b.name.clone(), face(b)?)));
    let (body, face) = same.or_else(|| world.bodies.iter().find_map(|b| Some((b.name.clone(), face(b)?))))?;
    Some(Seat { body, face, ..seat })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    /// A plate 100 x 60 x 8, its top at z = 0, with studs PT M8x20 at x = -30, 0 and 30.
    fn three() -> (Session, Value) {
        let mut s = Session::default();
        let plate =
            json!({"length": 100, "width": 60, "height": 8, "corner": [-50, -30, -8], "operation": "new", "name": "Plate", "body_name": "Plate"});
        run(&mut s, "solid.box", plate);
        let at = json!([[-30, 0, 0], [0, 0, 0], [30, 0, 0]]);
        let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": at}));
        (s, made)
    }

    /// The x of the middle of each foot the only weld holds, in order: the outline of a foot of 9 lies 4.5 from it.
    fn feet(s: &Session) -> Vec<f64> {
        let (now, gone) = s.weld_to_edit(s.doc.welds[0].id).unwrap();
        assert!(gone.is_empty());
        let near = |p: &solidcraft_doc::weld::WeldPick| {
            let [x, y, _] = p.edge.unwrap();
            let middle = [-30.0, 0.0, 30.0].into_iter().find(|m: &f64| (cad_geom::det::hypot(x - m, y) - 4.5).abs() < 1e-6);
            middle.unwrap()
        };
        let mut feet: Vec<f64> = now.picks["ring"].iter().map(near).collect();
        feet.sort_by(f64::total_cmp);
        feet
    }

    /// The first of three placements deleted, which renames the bodies of the second: the weld keeps the feet at 0 and
    /// 30, its id and number. The last two deleted: the part goes, and its weld and record with it. Undo brings all back.
    #[test]
    fn weld_on_a_deleted_placement_leaves_the_weld_w911() {
        let (mut s, made) = three();
        assert_eq!(feet(&s), [-30.0, 0.0, 30.0]);
        let weld = s.doc.welds[0].id;
        run(&mut s, "selection.delete", json!({"occurrences": [made["occurrences"][0].to_string()]}));
        assert_eq!((s.doc.welds.len(), s.doc.welds[0].id), (1, weld));
        assert_eq!(feet(&s), [0.0, 30.0]);
        let left = json!({"occurrences": [made["occurrences"][1].to_string(), made["occurrences"][2].to_string()]});
        run(&mut s, "selection.delete", left);
        assert!(s.doc.welds.is_empty() && s.doc.weld_parts.is_empty() && s.doc.parts.is_empty());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.weld_parts.len(), 1);
        assert_eq!(feet(&s), [0.0, 30.0]);
    }

    /// The first of three placements deleted while the plate is suppressed: nothing can be welded then, but the weld stays
    /// on the two that are left, which is said, and holds them once the plate is back. With the last two deleted it goes.
    #[test]
    fn weld_on_a_suppressed_plate_keeps_its_weld_when_a_stud_goes() {
        let (mut s, made) = three();
        let weld = s.doc.welds[0].id;
        run(&mut s, "timeline.suppress", json!({"feature": "Plate", "suppressed": true}));
        let told = run(&mut s, "selection.delete", json!({"occurrences": [made["occurrences"][0].to_string()]}));
        assert!(told.to_string().contains("is kept without beads there, as Plate"), "{told}");
        assert_eq!((s.doc.welds.len(), s.doc.welds[0].id), (1, weld));
        run(&mut s, "timeline.suppress", json!({"feature": "Plate", "suppressed": false}));
        assert_eq!(feet(&s), [0.0, 30.0]);
        assert!(s.weld_problem(weld).is_none(), "{:?}", s.weld_problem(weld));
        run(&mut s, "timeline.suppress", json!({"feature": "Plate", "suppressed": true}));
        let left = json!({"occurrences": [made["occurrences"][1].to_string(), made["occurrences"][2].to_string()]});
        run(&mut s, "selection.delete", left);
        assert!(s.doc.welds.is_empty() && s.doc.weld_parts.is_empty());
    }

    /// The component deleted takes its weld, the weld's id out of the hidden symbols and its configuration column.
    #[test]
    fn weld_on_a_deleted_part_takes_its_weld_w911() {
        let (mut s, made) = three();
        s.visibility.hidden_weld_symbols.push(s.doc.welds[0].id);
        let weld = s.doc.welds[0].id;
        run(&mut s, "config.configure", json!({"welds": [weld]}));
        run(&mut s, "component.delete", json!({"component": made["component"]}));
        assert!(s.doc.welds.is_empty() && s.doc.weld_parts.is_empty() && s.visibility.hidden_weld_symbols.is_empty());
        assert!(s.doc.configs.columns.is_empty(), "{:?}", s.doc.configs.columns);
    }

    /// The weld deleted: the part stands, its record without a weld. An edit with nothing in it welds all three again.
    /// Deleted once more and one stud taken away, the two that are left are welded.
    #[test]
    fn weld_on_a_deleted_weld_is_laid_again_w911() {
        let (mut s, made) = three();
        let comp = made["component"].as_u64().unwrap();
        run(&mut s, "weld.delete", json!({"id": made["weld"]}));
        assert!(s.doc.welds.is_empty() && s.doc.weld_parts[&comp].weld.is_none());
        let again = run(&mut s, "weld.part.edit", json!({"component": comp}));
        assert_eq!(again["left_out"], json!([]));
        assert_eq!(s.doc.weld_parts[&comp].weld, Some(s.doc.welds[0].id));
        assert_eq!(feet(&s), [-30.0, 0.0, 30.0]);
        run(&mut s, "weld.delete", json!({"id": again["weld"]}));
        run(&mut s, "selection.delete", json!({"occurrences": [made["occurrences"][1].to_string()]}));
        run(&mut s, "weld.part.edit", json!({"component": comp}));
        assert_eq!(feet(&s), [-30.0, 30.0]);
    }

    /// A copy without its plate is the same part with its typed sizes and no weld, and says so.
    #[test]
    fn weld_on_a_copy_comes_without_its_weld_w911() {
        let (mut s, made) = three();
        let comp = made["component"].as_u64().unwrap();
        let copy = run(&mut s, "component.paste_new", json!({"component": comp, "translate": [0, 200, 0]}));
        let new = copy["component"].as_u64().unwrap();
        assert_eq!((s.doc.welds.len(), s.doc.weld_parts[&new].weld), (1, None));
        assert_eq!(s.doc.weld_parts[&new].process, s.doc.weld_parts[&comp].process);
        assert!(copy["notices"].to_string().contains("W1"), "{copy}");
    }
}
