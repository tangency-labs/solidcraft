//! Welds that follow their parts (T80, #15130): a weld's face and edge picks are saved with their
//! persistent names ([`WeldPick::name`]), and after its parts change, [`follow_weld`] finds each
//! name again, moves the pick onto the face or edge it finds and builds the weld there through
//! [`crate::weld_build::build_weld`], the one place that dispatches on the weld type. What comes out is the weld's
//! [`WeldStatus`]: built, no longer fitting (with the size that fits), lost, or ambiguous (a face
//! split into pieces, offered to pick from). [`follow_document`] does it for every weld of a
//! design on its final model, saves the followed picks back, and tells a weld whose part or face
//! a suppressed or rolled back feature makes ([`WeldStatus::Suppressed`]) from a lost one.
//!
//! A pick saved without a name (a design from before names were saved) is named from its part as
//! it is now, where its saved point still lies on the face or edge its index names, so it follows
//! from then on; where it does not, the index may name another face or edge now, and it is lost.
//!
//! A lost weld is never built somewhere else: it keeps its last good shape, shown red, with a
//! notice until its picks are made again (Q24); the caller keeps that shape, this module builds
//! nothing for it.

mod halves;
mod kept;
mod limits;
mod on_sketch;
mod pieces;

pub use limits::{same_planes, take_limits, with_limits, with_planes};

pub use halves::halves;
pub use kept::tie_points;
pub(crate) use on_sketch::point_of;
pub use on_sketch::{on_sketches, sketch_point_went, tie_sketch_points};

use std::borrow::Cow;
use std::collections::BTreeMap;

use cad_values::Vec3;
use solidcraft_feature_weld::edge_place::{self, FaceEdge};
use solidcraft_feature_weld::weld_interface::contacts;

use crate::name_lookup::{edge_pieces, faces_with_stem, locate_edge, locate_on};
use crate::naming::{edge_names, face_names, face_spot};
use crate::persistent_name::{EdgeName, FaceName, FeatureId};
use crate::weld::{FromEdges, WeldPick, WeldRecord, WeldSettings};
use crate::weld_build::{BuiltWeld, TOUCH, WeldBuildRefusal, WeldNotice, build_saving_start, corner_sides};
use crate::weld_fillet_apart::FilletRefusal as ApartRefusal;
use crate::weld_fusion::FusionRefusal;
use crate::weld_groove::GrooveRefusal;
use crate::weld_groove_bent::BentRefusal;
use crate::weld_groove_revolved::RevolvedRefusal;
use crate::weld_path::build_floating;
use crate::weld_seam::SeamRefusal;
use crate::weld_spot::SpotRefusal;
use crate::weld_stake::StakeRefusal;
use crate::weld_surfacing::SurfacingRefusal;
use crate::{Document, Feature, FeatureKind, ModelBody, ModelState};

/// Where a weld stands with its parts after they changed.
#[derive(Debug, Clone, PartialEq)]
pub enum WeldStatus {
    /// Built where its picks' names are now.
    Built,
    /// Its picks' names are all found, but the weld no longer fits there: the builder's refusal,
    /// and the size that fits: its key among the weld's sizes (`d`, `w`) and its value in mm.
    NoLongerFits { why: String, size: &'static str, fits: f64 },
    /// A part, face or edge it was picked on is gone: why. It keeps its last good shape, shown
    /// red, until it is picked again (Q24).
    Lost(String),
    /// A face it was picked on is split into pieces, and its name finds them all: why, the part,
    /// and the pieces (faces of that part), offered to pick from and never taken by themselves.
    /// Like a lost weld, it keeps its last good shape until it is picked again. (A fillet goes on over the
    /// pieces its joint runs along instead, and any weld over a flat face split with no metal taken.)
    Ambiguous { why: String, part: String, faces: Vec<usize> },
    /// Its picks' names are all found, but it does not build there: the builder's refusal.
    Failed(String),
    /// A part, face or edge it was picked on, or a part it finds by contact
    /// ([`left_out_contact`]), is made by a feature the design leaves out now
    /// (suppressed, or rolled back): why. It comes back when the feature does; like a lost weld,
    /// it keeps its last good shape and builds nothing ([`follow_document`]).
    Suppressed(String),
}

/// A weld followed onto its parts as they are now.
pub struct FollowedWeld {
    /// The weld's settings with its picks moved onto the faces and edges their names found, and
    /// named where they were not: what the weld saves. Unchanged when the weld is lost or
    /// ambiguous.
    pub settings: WeldSettings,
    pub status: WeldStatus,
    /// The weld built ([`WeldStatus::Built`] only).
    pub built: Option<BuiltWeld>,
}

/// Follows the weld `settings` describe onto `parts` as they are now, each found by its name:
/// every face or edge pick is found again by its saved name, then the weld is built there.
pub fn follow_weld(settings: &WeldSettings, parts: &[&ModelBody]) -> FollowedWeld {
    follow(settings, parts).0
}

/// [`follow_weld`], and the pick (as saved) whose face, edge or part was not found, when one was
/// not.
fn follow(settings: &WeldSettings, parts: &[&ModelBody]) -> (FollowedWeld, Option<Box<WeldPick>>) {
    let (mut now, lost, cut) = match follow_picks_dropping(settings, parts, true) {
        Ok(now) => now,
        Err((status, pick)) => return (FollowedWeld { settings: limits::settled(settings.clone()), status, built: None }, Some(pick)),
    };
    limits::follow_limits(&mut now, parts);
    sides_of_pieces(settings, &mut now);
    let named: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    // a start its intermittent lengths chose afresh is saved with the picks (T345), named against
    // the parts as they are now, so it follows them when they next move
    let result = build_saving_start(&mut now, &named);
    name_new_picks(&mut now, parts);
    now.halves.clear();
    // joints left out with their part keep their picks, so they come back with it (WW1)
    let mut saved = limits::settled(if lost.is_empty() { now } else { settings.clone() });
    let followed = match result {
        Ok(mut built) => {
            if let Some(why) = lost.first() {
                built.notices.push(WeldNotice::JointsLost { count: lost.len(), why: why.clone() });
            }
            crate::weld_build::keep_laid(&mut saved, &built.notices);
            if cut > 0 {
                built.notices.push(WeldNotice::ClickCutOff { count: cut });
            }
            built.notices.extend(cut_off_since(&saved, parts));
            FollowedWeld { settings: saved, status: WeldStatus::Built, built: Some(built) }
        }
        Err(refusal) => FollowedWeld { settings: saved, status: refused(&refusal), built: None },
    };
    (followed, None)
}

/// Where a weld whose builder refused it stands: no longer fitting where the refusal gives the
/// size that fits, failed otherwise.
fn refused(refusal: &WeldBuildRefusal) -> WeldStatus {
    match size_that_fits(refusal) {
        Some((size, fits)) => WeldStatus::NoLongerFits { why: refusal.to_string(), size, fits },
        None => WeldStatus::Failed(refusal.to_string()),
    }
}

/// A floating weld (T79) followed onto `state`: built along its sketch path as it is drawn now,
/// lost where its sketch or a curve of it is gone. It has no picks to follow.
pub(crate) fn follow_floating(settings: &WeldSettings, state: &ModelState) -> FollowedWeld {
    let (status, built) = match build_floating(settings, state) {
        Ok(built) => (WeldStatus::Built, Some(built)),
        // a sketch left out by a suppressed or rolled back feature: [`follow_document`] tells it
        Err(WeldBuildRefusal::Path(why)) => (WeldStatus::Lost(why), None),
        Err(refusal) => (refused(&refusal), None),
    };
    FollowedWeld { settings: settings.clone(), status, built }
}

/// A weld of a design followed onto its model ([`follow_document`]).
pub struct DocumentWeld {
    /// The weld's [`WeldRecord::id`](crate::weld::WeldRecord::id).
    pub id: u64,
    /// Where it stands; worked out on every evaluation, never saved.
    pub status: WeldStatus,
    /// The weld built ([`WeldStatus::Built`] only).
    pub built: Option<BuiltWeld>,
    /// Its saved settings changed: its picks were named or moved where their names are now.
    pub saved: bool,
}

/// How many welds are built at a time: half of the cores and at most 8, as a curved weld shares out
/// its own joints, the rest left to the window.
pub fn weld_workers() -> usize {
    if solidcraft_kernel::is_alone() {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 8))
}

/// Follows every weld of `doc` onto `state`, its model at the end of its timeline (welds are
/// built on the final model, Q283), and saves each weld's followed picks back into `doc`. A weld
/// that would be lost because the pick it lost is made by a feature that is suppressed or rolled
/// back is [`WeldStatus::Suppressed`] instead. A lost, ambiguous or suppressed weld keeps what it
/// saved. Returns each weld's status and bodies, in the order of `doc.welds`.
pub fn follow_document(doc: &mut Document, state: &ModelState) -> Vec<DocumentWeld> {
    let parts: Vec<&ModelBody> = state.bodies.iter().collect();
    let out = left_out(&doc.features, doc.marker);
    let flat = flat_sheets(&doc.features, doc.marker, state);
    // several at a time: no weld reads another, and each is saved below in the design's order
    let found = solidcraft_kernel::map_on_threads(&doc.welds, weld_workers(), |record| {
        if record.settings.path.is_some() {
            // (one with a picked part too, a layer inside a contour or a seam along a guide, is hidden with it: WS1)
            return match hidden_in_flat(&record.settings, &flat, state) {
                Some(why) => Err(WeldStatus::Suppressed(why)),
                None => Ok((follow_floating(&record.settings, state), None)),
            };
        }
        // (its points at a sketch's points first, where the sketch has them: W89)
        let moved = match on_sketches(&record.settings, state) {
            Cow::Owned(settings) => Some(WeldRecord { settings, ..record.clone() }),
            Cow::Borrowed(_) => None,
        };
        let record = moved.as_ref().unwrap_or(record);
        // a part unfolded flat: hidden, never followed onto the flat (its picks stay for the refold)
        match hidden_in_flat(&record.settings, &flat, state) {
            Some(why) => Err(WeldStatus::Suppressed(why)),
            None => Ok(follow(&limits::with_planes(&record.settings, state), &parts)),
        }
    });
    let mut followed = Vec::with_capacity(doc.welds.len());
    for (record, found) in doc.welds.iter_mut().zip(found) {
        let (f, lost) = match found.unwrap_or_else(|| Err(WeldStatus::Failed("its build broke off".into()))) {
            Ok(found) => found,
            Err(status) => {
                followed.push(DocumentWeld { id: record.id, status, built: None, saved: false });
                continue;
            }
        };
        if let Some(path) = &record.settings.path {
            // a sketch a suppressed or rolled back feature is: it comes back with the feature
            let status = match (f.status, out.get(&path.sketch)) {
                (WeldStatus::Lost(_), Some((sketch, why))) => WeldStatus::Suppressed(format!("its sketch `{}` is {why}", sketch.name)),
                (other, _) => other,
            };
            followed.push(DocumentWeld { id: record.id, status, built: f.built, saved: false });
            continue;
        }
        // only the picks that were lost say why: another pick's feature being left out does not
        let status = match (f.status, lost) {
            (WeldStatus::Lost(why), Some(_)) => match put_aside_by(&record.settings, &out, &parts) {
                Some(by) => WeldStatus::Suppressed(by),
                None => WeldStatus::Lost(why),
            },
            (other, _) => other,
        };
        let saved = f.settings != record.settings;
        if saved {
            record.settings = f.settings;
        }
        followed.push(DocumentWeld { id: record.id, status, built: f.built, saved });
    }
    followed
}

/// The sheets unfolded flat at the end of the timeline (`features`, rolled back to `marker`), each
/// with the Unfold that did it: read from `model`, the design's model there, where it holds its
/// sheets.
// shortcut: a world placed of components holds no sheets, so there an Unfold or Refold that names
// no body is not followed; give the model itself, as the session does
pub fn flat_sheets(features: &[Feature], marker: Option<usize>, model: &ModelState) -> BTreeMap<String, String> {
    let mut flat: BTreeMap<String, String> = BTreeMap::new();
    let mut last = None;
    for (i, f) in features.iter().enumerate() {
        if f.suppressed || marker.is_some_and(|m| i >= m) {
            continue;
        }
        let FeatureKind::SheetUnfold { body, refold, .. } = &f.kind else { continue };
        if !*refold {
            last = Some(&f.name);
        }
        match body {
            Some(body) if *refold => {
                flat.remove(&**body);
            }
            Some(body) => {
                flat.insert((**body).to_owned(), f.name.clone());
            }
            None => {}
        }
    }
    let Some(last) = last else { return BTreeMap::new() };
    if model.surface_sheets.is_empty() {
        return flat;
    }
    let by = |sheet: &str| flat.get(sheet).unwrap_or(last).clone();
    model.surface_sheets.iter().filter(|s| s.unfolded).map(|s| (s.body.clone(), by(&s.body))).collect()
}

/// Why the weld `settings` describe is hidden: a part it is picked on is among `flat`, the sheets
/// unfolded flat ([`flat_sheets`]), in `world`, where the parts are placed (WS1, AlexanderMech 18 Dec:
/// welds are hidden in the flat and back on refold, and none is converted to a body while flat).
/// `None` where none of its picked parts is flat; one it finds by contact is the caller's to ask
/// ([`flat_part`]).
pub fn hidden_in_flat(settings: &WeldSettings, flat: &BTreeMap<String, String>, world: &ModelState) -> Option<String> {
    settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).find_map(|part| flat_part(part, flat, world))
}

/// Why a weld on the part `part` of `world` is hidden, where that is one of the sheets `flat`, or
/// another placement of one (B39-5: `Tray (Asm:2)` is flat with `Tray`).
pub fn flat_part(part: &str, flat: &BTreeMap<String, String>, world: &ModelState) -> Option<String> {
    if flat.is_empty() {
        return None;
    }
    let by = flat.get(part).or_else(|| flat.get(world.body(part)?.definition_name()))?;
    Some(format!("part `{part}` is unfolded flat by `{by}`: the weld is hidden until it is refolded"))
}

/// The features `features` leaves out of its model, by id: each with why (suppressed, or rolled
/// back by the timeline `marker`).
fn left_out(features: &[Feature], marker: Option<usize>) -> BTreeMap<u64, (&Feature, &'static str)> {
    let rolled_back = |i: usize| marker.is_some_and(|m| i >= m);
    features
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let why = if f.suppressed {
                "suppressed"
            } else if rolled_back(i) {
                "rolled back"
            } else {
                return None;
            };
            Some((f.id, (f, why)))
        })
        .collect()
}

/// Why `pick`, lost, is left out with a feature in `out`: its part is not among `parts` and a left
/// out feature keeps its name (another feature may make a body of that name while the left out
/// one is off), or its face or edge name has a left out feature in it.
fn left_out_by(pick: &WeldPick, out: &BTreeMap<u64, (&Feature, &'static str)>, parts: &[&ModelBody]) -> Option<String> {
    if out.is_empty() {
        return None;
    }
    // (its part, or the one it goes with or was clicked at: W660)
    let with = pick.from_edges.as_ref().map_or([None, None], |from| [from.part.as_deref(), from.beside.as_deref()]);
    let mut gone = [pick.body.as_deref()].into_iter().chain(with).flatten().filter(|part| !parts.iter().any(|b| b.name == *part));
    let maker = gone.find_map(|part| Some((part, out.values().find(|(f, _)| f.body_names.iter().any(|n| n == part))?)));
    if let Some((part, (f, why))) = maker {
        return Some(format!("part `{part}` is made by `{}`, which is {why}", f.name));
    }
    let name = pick.name.as_deref()?;
    let features: Vec<FeatureId> = if pick.edge.is_some() {
        EdgeName::parse(name).map(|e| e.faces.iter().flat_map(FaceName::features).collect()).unwrap_or_default()
    } else {
        FaceName::parse(name).map(|f| f.features()).unwrap_or_default()
    };
    let (f, why) = features.iter().find_map(|id| out.get(&id.0))?;
    let what = if pick.edge.is_some() { "edge" } else { "face" };
    Some(format!("{what} `{name}` is made by `{}`, which is {why}", f.name))
}

/// A number for the features `doc` leaves out of its model now, suppressed or rolled back: another one when one is
/// left out, back, deleted or renamed; 0 for none.
pub fn left_out_key(doc: &Document) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let out = left_out(&doc.features, doc.marker);
    if out.is_empty() {
        return 0;
    }
    let mut h = std::hash::DefaultHasher::new();
    for (id, (feature, why)) in &out {
        (id, &feature.name, why).hash(&mut h);
    }
    h.finish() | 1
}

/// Whether every pick of the weld `settings` describe is found on `state`, nothing built. Where one is lost: `Err`,
/// in [`WeldStatus::Suppressed`]'s words if a feature `doc` leaves out now made it, with none if it is really gone.
pub fn picks_found(doc: &Document, settings: &WeldSettings, state: &ModelState) -> Result<(), Option<String>> {
    let out = left_out(&doc.features, doc.marker);
    if let Some(path) = &settings.path {
        return match out.get(&path.sketch) {
            Some((sketch, why)) => Err(Some(format!("its sketch `{}` is {why}", sketch.name))),
            None => Ok(()),
        };
    }
    let parts: Vec<&ModelBody> = state.bodies.iter().collect();
    match follow_picks_dropping(settings, &parts, true) {
        Ok(_) => Ok(()),
        Err((WeldStatus::Lost(_), _)) => Err(put_aside_by(settings, &out, &parts)),
        Err(_) => Err(None),
    }
}

/// Why a weld of `settings` that lost a pick is left out with the features in `out`: every pick it lost is
/// ([`left_out_by`], the first one's words), or one of those that are joints of their own ([`own_joints`]), which it
/// stands on without the others. `None` where it is lost for good, in whatever order it was picked.
fn put_aside_by(settings: &WeldSettings, out: &BTreeMap<u64, (&Feature, &'static str)>, parts: &[&ModelBody]) -> Option<String> {
    let mut why = None;
    for (kind, picks) in &settings.picks {
        let places = kind == "point" || (settings.weld_type == "seam" && kind == "line");
        let alone = picks.len() > 1 && own_joints(&settings.weld_type, kind, picks);
        let mut stands = !alone;
        for (mut pick, found) in on_pieces(&settings.weld_type, kind, places, picks.clone(), parts) {
            let saved = pick.clone();
            if found || !matches!(follow_pick(&mut pick, places, parts), Err(WeldStatus::Lost(_))) {
                stands = true;
            } else if let Some(by) = left_out_by(&saved, out, parts) {
                stands = true;
                why.get_or_insert(by);
            } else if !alone {
                return None;
            }
        }
        if !stands {
            return None;
        }
    }
    why
}

/// Why a weld on `parts`, all of them there now, that builds with every feature of `doc` back in it and not now is
/// left out: the left out Move, Align or Capture Position that puts one of them in its place, else the left out
/// features as they are. `None` where `doc` leaves none out.
pub fn left_out_move<'a>(doc: &Document, parts: impl IntoIterator<Item = &'a ModelBody>) -> Option<String> {
    let out = left_out(&doc.features, doc.marker);
    // shortcut: a part in a component that a captured one holds is not named; walk up its occurrences when one asks
    let moves = |f: &Feature, part: &ModelBody| match &f.kind {
        FeatureKind::Move { bodies, body_features, copy: false, .. } | FeatureKind::Align { bodies, body_features, .. } => {
            bodies.iter().any(|b| b.0 == part.definition_name()) || body_features.iter().any(|id| id.0 == part.feature)
        }
        FeatureKind::CapturePosition { moves, .. } => {
            let component = doc.model_body_component(part);
            moves.iter().any(|m| doc.occurrences.iter().any(|o| o.id == m.occurrence && o.component == component))
        }
        _ => false,
    };
    let moved = parts.into_iter().find_map(|part| {
        let (f, why) = out.values().find(|(f, _)| moves(f, part))?;
        Some(format!("part `{}` is moved by `{}`, which is {why}", part.name, f.name))
    });
    moved.or_else(|| (!out.is_empty()).then(|| "it needs features that are suppressed or rolled back".to_owned()))
}

/// Why a weld that does not build on `now`, but does with every feature of `doc` back in it, is
/// left out with a part it finds by contact (W99): the first of `contacts` (the parts its bead
/// then touches and no pick names, as they are then) that is gone from `now` with the left out
/// feature that made it, or has a face a left out feature makes.
pub fn left_out_contact<'a>(doc: &Document, now: &ModelState, contacts: impl IntoIterator<Item = &'a ModelBody>) -> Option<String> {
    let out = left_out(&doc.features, doc.marker);
    contacts.into_iter().find_map(|part| {
        if let (None, Some((f, why))) = (now.body(&part.name), out.get(&part.feature)) {
            return Some(format!("part `{}` is made by `{}`, which is {why}", part.name, f.name));
        }
        face_names(part).iter().find_map(|name| {
            let features = FaceName::parse(name).map(|n| n.features()).unwrap_or_default();
            let (f, why) = features.iter().find_map(|id| out.get(&id.0))?;
            Some(format!("face `{name}` of part `{}` is made by `{}`, which is {why}", part.name, f.name))
        })
    })
}

/// The weld's settings with every face and edge pick found again on `parts` by its saved name
/// (its index and point moved there), and named from its part where it has no name yet.
///
/// # Errors
/// [`WeldStatus::Lost`] when a part it names is not among `parts` or a name finds no face or edge;
/// [`WeldStatus::Ambiguous`] when a face's name finds pieces of it that stand apart.
pub fn follow_picks(settings: &WeldSettings, parts: &[&ModelBody]) -> Result<WeldSettings, WeldStatus> {
    follow_picks_from(settings, parts).map_err(|(status, _)| status)
}

/// [`follow_picks`], its error with the pick (as saved) that was not found.
fn follow_picks_from(settings: &WeldSettings, parts: &[&ModelBody]) -> Result<WeldSettings, (WeldStatus, Box<WeldPick>)> {
    follow_picks_dropping(settings, parts, false).map(|(mut now, ..)| {
        sides_of_pieces(settings, &mut now);
        now
    })
}

/// The sides of corners `was` saved for its picks ([`WeldSettings::corner_sides`]) put with the picks of `now`, where a
/// face split since, or whole again, changed how many there are: each piece has the name of the whole.
fn sides_of_pieces(was: &WeldSettings, now: &mut WeldSettings) {
    let picks = |s: &WeldSettings| -> Vec<(String, WeldPick)> {
        let groups = s.picks.iter().filter(|(group, _)| group.as_str() != "start");
        groups.flat_map(|(group, picks)| picks.iter().map(move |pick| (group.clone(), pick.clone()))).collect()
    };
    // (one word alone is every pick's)
    if was.corner_sides.len() < 2 || picks(was).len() == picks(now).len() {
        return;
    }
    let had: Vec<((String, WeldPick), &String)> = picks(was).into_iter().zip(&was.corner_sides).collect();
    let word = |(group, pick): &(String, WeldPick)| {
        let one = |of: &&((String, WeldPick), &String)| of.0.0 == *group && of.0.1.body == pick.body && of.0.1.name == pick.name;
        had.iter().find(one).map(|(_, word)| (*word).clone()).unwrap_or_default()
    };
    now.corner_sides = picks(now).iter().map(word).collect();
}

/// [`follow_picks_from`]; with `drop`, a pick that is lost is left out where each pick of its
/// group is a joint of its own (a fillet's edges, all of them edges, a spot's points, a plug's holes, a stud's
/// rings) and another of the group is found (WW1: a frame member deleted lost the whole weld,
/// the corners that still fit too): why each was lost, the rest followed. Last, how many of the places clicked were
/// cut off since ([`WeldNotice::ClickCutOff`]).
fn follow_picks_dropping(
    settings: &WeldSettings,
    parts: &[&ModelBody],
    drop: bool,
) -> Result<(WeldSettings, Vec<String>, usize), (WeldStatus, Box<WeldPick>)> {
    let mut now = settings.clone();
    let mut lost = Vec::new();
    let mut cut = kept::follow_corners(&mut now, parts);
    let joined = halves(settings, parts);
    let kind_of = now.weld_type.clone();
    let seam = kind_of == "seam";
    for (kind, picks) in &mut now.picks {
        // picks whose points are the weld's places: a spot's, a stud's, a seam path's corners
        let places = kind == "point" || (seam && kind == "line");
        let alone = drop && picks.len() > 1 && own_joints(&kind_of, kind, picks);
        let mut kept = Vec::with_capacity(picks.len());
        let mut first = None;
        let asked = std::mem::take(picks);
        if let Some((why, saved)) = on_a_cut_off_piece(&kind_of, &asked, parts) {
            return Err((WeldStatus::Lost(why), Box::new(saved.clone())));
        }
        for (mut pick, found) in on_pieces(&kind_of, kind, places, asked, parts) {
            if found {
                kept.push(pick);
                continue;
            }
            let saved = pick.clone();
            match follow_pick(&mut pick, places, parts) {
                Ok(off) => {
                    // (on another half of a part cut in two since, which the weld goes on over: not cut off)
                    let there = kind != "start" && halves::on_another(&joined, &saved, parts);
                    cut += usize::from(off && !there);
                    kept.push(pick);
                }
                Err(WeldStatus::Lost(why)) if alone => {
                    lost.push(why.clone());
                    if first.is_none() {
                        first = Some((WeldStatus::Lost(why), saved));
                    }
                }
                Err(status) => match on_its_part(&kind_of, &saved, parts) {
                    Some(there) => kept.push(there),
                    None => return Err((status, Box::new(saved))),
                },
            }
        }
        // every joint of the group gone: the weld is lost, as before
        if kept.is_empty()
            && let Some((status, saved)) = first
        {
            return Err((status, Box::new(saved)));
        }
        *picks = kept;
    }
    now.halves = joined;
    Ok((now, lost, cut))
}

/// `picks`, the group `kind` of a weld of type `weld_type`, on the pieces their edges and faces are in since
/// they were picked (`true`: found already): a fillet's on every one its joint runs along; any other's where no
/// metal was taken; a start or a backing face is one face. `places` stay to be found one by one. Each click goes
/// where its part has moved it first ([`kept::carried`]), one on a part joined into another on that one ([`kept::on_joined`]).
fn on_pieces(weld_type: &str, kind: &str, places: bool, picks: Vec<WeldPick>, parts: &[&ModelBody]) -> Vec<(WeldPick, bool)> {
    let picks: Vec<WeldPick> = picks.into_iter().map(|pick| kept::carried(kept::on_joined(pick, parts), parts)).collect();
    if weld_type == "fillet" && kind == "line" {
        pieces::spread(picks, parts)
    } else if places {
        picks.into_iter().map(|p| (p, false)).collect()
    } else {
        pieces::split(picks, parts, matches!(kind, "start" | "backing"))
    }
}

/// `pick` of a weld over a contact area, its face or edge cut in pieces or gone, on the face of its part now nearest
/// to where it was, not named: such a pick only says which part is welded. `None` for any other weld, and where the
/// part is gone.
fn on_its_part(weld_type: &str, pick: &WeldPick, parts: &[&ModelBody]) -> Option<WeldPick> {
    let part = parts.iter().find(|b| weld_type == "interface" && pick.body.as_deref() == Some(b.name.as_str()))?;
    let at = Vec3::from(pick.face.or(pick.edge)?);
    let off = |f: usize| match solidcraft_kernel::point_closest(at, &part.body, solidcraft_kernel::Members::Faces(&[f])) {
        Ok(Some(near)) => near.distance,
        _ => f64::INFINITY,
    };
    let (_, face) = (0..part.body.face_count()).map(|f| (off(f), f)).min_by(|a, b| a.0.total_cmp(&b.0))?;
    let to = if on_face(part, face, at) { at } else { inside(part, face)? };
    Some(WeldPick { edge: None, face: Some([to.x, to.y, to.z]), index: Some(face), name: None, ..pick.clone() })
}

/// Why a weld over a contact area picked by `asked` is lost though all its parts are there, and the pick that says so:
/// the place clicked is on a lump a cut left of its part since ([`ModelBody::split_from`]), which lies against another part of the weld
/// itself. On what kept the part's name the weld would go on under another foot than the one clicked. `None` for any
/// other weld.
// (clicked on the piece that keeps the name it goes on there, and [`cut_off_since`] tells of the other)
fn on_a_cut_off_piece<'a>(weld_type: &str, asked: &'a [WeldPick], parts: &[&ModelBody]) -> Option<(String, &'a WeldPick)> {
    if weld_type != "interface" {
        return None;
    }
    let of = |name: &str| parts.iter().copied().find(|b| b.name == name);
    let cut_off = |b: &ModelBody, part: &ModelBody| cut_off(b, part, parts);
    asked.iter().find_map(|pick| {
        let part = of(pick.body.as_deref()?)?;
        let at = Vec3::from(pick.face.or(pick.edge)?);
        let there = |b: &ModelBody| (0..b.body.face_count()).any(|f| on_face(b, f, at));
        // (by its name too, where the pieces were moved since)
        let named = |b: &ModelBody| {
            pick.name.as_deref().is_some_and(|name| match pick.edge {
                Some(_) => locate_edge(b, name, at).is_ok() || !edge_pieces(b, name).is_empty(),
                None => locate_on(b, name, at).is_some() || !crate::name_lookup::face_pieces(b, name).is_empty(),
            })
        };
        let others: Vec<&ModelBody> = asked.iter().filter_map(|p| of(p.body.as_deref()?)).filter(|b| b.name != part.name).collect();
        let welded = |b: &ModelBody| others.iter().any(|other| !contacts(&b.body, &other.body, TOUCH).is_empty());
        let mut pieces = parts.iter().copied().filter(|b| cut_off(b, part)).peekable();
        if pieces.peek().is_none() || there(part) {
            return None;
        }
        let piece = pieces.find(|b| (there(b) || (named(b) && !named(part))) && welded(b))?;
        Some((format!("the place picked on part `{}` is on `{}` now, which was cut off it: pick that part instead", part.name, piece.name), pick))
    })
}

/// Whether `b` was cut off `part` itself, or off a piece cut off it before.
fn cut_off(b: &ModelBody, part: &ModelBody, parts: &[&ModelBody]) -> bool {
    let from = |b: &ModelBody| b.split_from.as_deref().and_then(|name| parts.iter().copied().find(|b| b.name == name));
    std::iter::successors(from(b), |b| from(b)).take(parts.len()).any(|b| b.name == part.name)
}

/// The bodies cut off the parts of the contact weld `settings` that lie against another of its parts and are none of
/// them, nor a half it goes on over ([`halves`]), those of the latest cut last. None for any other weld.
fn cut_off_pieces<'a>(settings: &WeldSettings, parts: &[&'a ModelBody]) -> Vec<&'a ModelBody> {
    if settings.weld_type != "interface" {
        return Vec::new();
    }
    let joined = halves(settings, parts);
    let named = |b: &ModelBody| {
        let picked = settings.picks.values().flatten().any(|pick| pick.body.as_deref() == Some(b.name.as_str()));
        picked || joined.iter().flatten().any(|name| *name == b.name)
    };
    let own: Vec<&ModelBody> = parts.iter().copied().filter(|b| named(b)).collect();
    let cut: Vec<Vec<&ModelBody>> = own.iter().map(|part| halves::bodies_of(&part.name, parts)).collect();
    let off = |b: &ModelBody| {
        let is_of = |of: &[&ModelBody], b: &ModelBody| of.iter().any(|piece| piece.name == b.name);
        let of = cut.iter().find(|of| is_of(of, b))?;
        own.iter().find(|other| !is_of(of, other) && !contacts(&b.body, &other.body, TOUCH).is_empty())
    };
    let mut pieces: Vec<&'a ModelBody> = parts.iter().copied().filter(|b| !named(b) && off(b).is_some()).collect();
    pieces.sort_by_key(|b| b.feature);
    pieces
}

/// What is told of the contact weld `settings`, which goes on under the half of a part that keeps its name, where the
/// other half was cut off since and lies against the weld's other part as well: the area there has no weld now.
// shortcut: how many there were is saved, not which: where an old piece went as a new one came nothing is told
fn cut_off_since(settings: &WeldSettings, parts: &[&ModelBody]) -> Option<WeldNotice> {
    let had = settings.cut_off?;
    let since: Vec<String> = cut_off_pieces(settings, parts).into_iter().skip(had).map(|b| format!("`{}`", b.name)).collect();
    (!since.is_empty()).then(|| {
        let names = since.join(", ");
        WeldNotice::Curved(format!(
            "Cut off this weld's part since it was made: {names}. The area where it lies against the other part has no weld now: weld it there as well, or edit this weld and press OK to leave it so."
        ))
    })
}

/// Whether each of `picks`, the group `kind` of a weld of type `weld_type`, is a joint of its own,
/// so one that is lost leaves the others standing (WW1).
fn own_joints(weld_type: &str, kind: &str, picks: &[WeldPick]) -> bool {
    match (weld_type, kind) {
        // (a fillet's faces pair up, two to a joint: only its edges are joints of their own)
        ("fillet", "line") => picks.iter().all(|p| p.edge.is_some()),
        ("spot", "point") | ("plug", "hole") | ("stud", "ring") => true,
        _ => false,
    }
}

/// Takes out of `asked`, an edit of the weld `saved`, the picks it still has as saved whose part is
/// not among `parts`, where the weld builds without them ([`follow_weld`] leaves the same joints
/// out). Gives them as saved, each with its group, for the edited weld to keep: they come back
/// with their part (W40).
pub fn set_lost_aside(asked: &mut WeldSettings, saved: &WeldSettings, parts: &[&ModelBody]) -> Vec<(String, WeldPick)> {
    let gone = |pick: &WeldPick| pick.body.as_deref().is_some_and(|part| !parts.iter().any(|b| b.name == part));
    let mut aside = Vec::new();
    for (kind, picks) in &mut asked.picks {
        let Some(had) = saved.picks.get(kind) else { continue };
        if !own_joints(&asked.weld_type, kind, picks) || picks.iter().all(gone) {
            continue;
        }
        picks.retain(|pick| {
            let same = |h: &&WeldPick| (&h.body, h.index, h.edge, h.face) == (&pick.body, pick.index, pick.edge, pick.face);
            let lost = had.iter().filter(|_| gone(pick)).find(same);
            aside.extend(lost.map(|h| (kind.clone(), h.clone())));
            lost.is_none()
        });
    }
    aside
}

/// The picks of `settings` without a name (a weld just placed, which weld.create saves named so a
/// later move or edit of its parts finds them, SY20; a start its intermittent lengths chose
/// afresh, T345) named from `parts` as they are now, as [`follow_pick`] names a pick saved before
/// names. A pick it cannot name stays as it was. With them the side of a corner between bends that was clicked
/// ([`WeldSettings::corner_sides`]): a point moved onto its face again no longer tells it.
pub fn name_new_picks(settings: &mut WeldSettings, parts: &[&ModelBody]) {
    let seam = settings.weld_type == "seam";
    for (kind, picks) in &mut settings.picks {
        let places = kind == "point" || (seam && kind == "line");
        for pick in picks.iter_mut().filter(|p| p.name.is_none()) {
            let mut named = pick.clone();
            if follow_pick(&mut named, places, parts).is_ok() {
                kept::keep_partner_of_edge(&mut named, &settings.weld_type, kind, parts);
                *pick = named;
            }
        }
    }
    kept::keep_partner(settings, parts);
    kept::keep_length(settings, parts);
    let bodies: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let sides = corner_sides(settings, &bodies);
    if !sides.is_empty() {
        settings.corner_sides = sides;
    }
    if settings.weld_type == "interface" && settings.cut_off.is_none() {
        settings.cut_off = Some(cut_off_pieces(settings, parts).len());
    }
}

/// The settings to edit a saved weld from (Edit Weld): as saved, each face and edge pick that its
/// name finds on `parts` moved there, or onto every piece of one cut or split since, as
/// [`follow_picks`] does; with them, the picks that are gone from a part still there.
pub fn picks_to_edit(settings: &WeldSettings, parts: &[&ModelBody]) -> (WeldSettings, Vec<WeldPick>) {
    let (mut now, gone) = picks_now(settings, parts);
    sides_of_pieces(settings, &mut now);
    (now, gone)
}

/// [`picks_to_edit`], the sides of its corners as they were saved.
fn picks_now(settings: &WeldSettings, parts: &[&ModelBody]) -> (WeldSettings, Vec<WeldPick>) {
    let mut now = settings.clone();
    kept::follow_corners(&mut now, parts);
    let mut gone = Vec::new();
    let seam = now.weld_type == "seam";
    for (kind, picks) in &mut now.picks {
        let places = kind == "point" || (seam && kind == "line");
        let (all, there): (Vec<WeldPick>, Vec<bool>) = on_pieces(&now.weld_type, kind, places, std::mem::take(picks), parts).into_iter().unzip();
        *picks = all;
        for (pick, there) in picks.iter_mut().zip(there) {
            let mut found = pick.clone();
            // (one of several lengths found already stays on its own: followed by its click it was on the first again)
            if !there && follow_pick(&mut found, places, parts).is_ok() {
                *pick = found;
                pull_onto_edge(pick, parts);
            }
            if pick.edge.is_none() && pick.face.is_none() {
                continue;
            }
            let (Some(name), Some(index)) = (pick.body.as_deref(), pick.index) else { continue };
            let Some(part) = parts.iter().find(|b| b.name == name) else { continue };
            if !saved_point_on(part, pick, index) {
                gone.push(pick.clone());
            }
        }
    }
    limits::follow_limits(&mut now, parts);
    (limits::settled(now), gone)
}

/// An edge pick's point moved onto its edge where it stands off it: the lookup by name keeps a point
/// within a reach that grows with the part (0.2 mm on a 100 mm part), weld.create takes [`TOUCH`].
fn pull_onto_edge(pick: &mut WeldPick, parts: &[&ModelBody]) {
    let (Some(at), Some(name), Some(index)) = (pick.edge, pick.body.as_deref(), pick.index) else { return };
    let Some(part) = parts.iter().find(|b| b.name == name) else { return };
    let near = solidcraft_kernel::point_closest(Vec3::from(at), &part.body, solidcraft_kernel::Members::Edges(&[index]));
    if let Ok(Some(near)) = near
        && near.distance > TOUCH
    {
        pick.edge = Some([near.to.x, near.to.y, near.to.z]);
    }
}

/// One pick found again (see [`follow_picks`]). A place (`place`: a spot's, a seam corner's) kept
/// by two edges of its face ([`WeldPick::from_edges`]) goes where they put it. Else a face pick's
/// point is kept where the builder takes it as on its face (within [`TOUCH`]); else a place
/// moves to the nearest point of the face, so the places keep their layout, and a pick that only
/// says which face moves to the middle of the face's roomiest part, clear of its edges, so it
/// cannot read as the face beside it. A pick that keeps where it was clicked (W660) stays at that place of its
/// face or edge, and so at its own joint of several: `true` where that place was cut off since, and the nearest one
/// is taken.
fn follow_pick(pick: &mut WeldPick, place: bool, parts: &[&ModelBody]) -> Result<bool, WeldStatus> {
    if pick.point.is_some() {
        return kept::follow_point(pick, parts);
    }
    // a pick without its part or index is refused by the builder
    let (Some(part_name), Some(index)) = (pick.body.as_deref(), pick.index) else {
        return Ok(false);
    };
    let fresh = pick.name.is_none();
    let part = parts.iter().copied().find(|b| b.name == part_name).ok_or_else(|| WeldStatus::Lost(format!("part `{part_name}` is gone")))?;
    // (of a part cut in two since, the half that has it: W643)
    let part = halves::home(pick, place, part, parts).unwrap_or(part);
    let part_name = part.name.as_str();
    pick.body = Some(part_name.to_owned());
    let what = if pick.edge.is_some() { "edge" } else { "face" };
    if pick.name.is_none() {
        // a pick saved before names: named from its part at its index, then followed as any other
        let names = if pick.edge.is_some() { edge_names(part) } else { face_names(part).to_vec() };
        let Some(name) = names.get(index) else {
            return Err(WeldStatus::Lost(format!("{what} {index} of part `{part_name}` is gone")));
        };
        // the part's faces or edges may have been numbered again since: its index then names
        // another one, so it is named only where its saved point still lies on what the index
        // names now; else it is lost, never followed onto another face or edge (cyppe, #27177)
        if !saved_point_on(part, pick, index) {
            return Err(WeldStatus::Lost(format!("{what} {index} of part `{part_name}` is not where it was picked")));
        }
        if name.is_empty() {
            // nothing to find it by: left as it was saved
            return Ok(false);
        }
        pick.name = Some(name.clone());
        halves::name_half(pick, parts);
    }
    let Some(name) = pick.name.clone() else {
        return Ok(false);
    };
    if let Some(at) = pick.edge {
        let hit = locate_edge(part, &name, Vec3::from(at)).map_err(|why| {
            let cut = kept::gone_from_pieces(part, &edge_pieces(part, &name), pick, parts);
            WeldStatus::Lost(cut.unwrap_or_else(|| format!("edge `{name}` of part `{part_name}` is gone: {why}")))
        })?;
        pick.index = Some(hit.edge);
        let clicked = pick.from_edges.as_ref().filter(|from| from.at.is_some());
        let (mut now, cut) = clicked.and_then(|from| kept::along(part, hit.edge, from, Vec3::from(at))).unwrap_or((hit.point, false));
        now = kept::own_place(part, (true, hit.edge), now, clicked, parts).map_err(WeldStatus::Lost)?.unwrap_or(now);
        pick.edge = Some([now.x, now.y, now.z]);
        if fresh {
            pick.from_edges = kept::click(part, pick, hit.edge, parts);
        }
        return Ok(cut);
    }
    // a face pick without a point is looked for from where its face was
    let near = pick.face.map(Vec3::from).or_else(|| face_spot(part, index).map(|s| s.point)).unwrap_or(Vec3::ZERO);
    // (a place, a spot's, goes on on the piece it lies on of a face split since)
    let whole = locate_on(part, &name, near).map(|hit| (vec![hit.face], hit.point));
    let hit = whole.or_else(|| {
        let pieces = if place { pieces::split_face(part, &name, near)? } else { return None };
        let point = nearest_on(part, *pieces.first()?, near)?;
        Some((pieces, point))
    });
    let Some((faces, point)) = hit else {
        // the face split into pieces: each is offered, none is taken (jyviko, #15130)
        let faces = faces_with_stem(part, &name);
        if let Some(why) = kept::gone_from_pieces(part, &faces, pick, parts) {
            return Err(WeldStatus::Lost(why));
        }
        return Err(if faces.len() > 1 {
            WeldStatus::Ambiguous {
                why: format!("face `{name}` of part `{part_name}` is split into {} pieces", faces.len()),
                part: part_name.to_owned(),
                faces,
            }
        } else {
            WeldStatus::Lost(format!("face `{name}` of part `{part_name}` is gone"))
        });
    };
    let Some(&nearest) = faces.first() else { return Ok(false) };
    pick.index = Some(nearest);
    let Some(saved) = pick.face else {
        return Ok(false);
    };
    let at = Vec3::from(saved);
    // a place kept by its two edges goes where they put it now, so a face that slides in its own
    // plane takes it along
    let by_edges = if place { pick.from_edges.as_ref().and_then(|from| placed_from(part, &faces, from, at)) } else { None };
    // any other click stays with the parts beside it as its face grows, and goes with a face drawn elsewhere
    let clicked = pick.from_edges.as_ref().filter(|from| from.at.is_some());
    let at = match clicked.filter(|_| !place).and_then(|from| by_two_edges(part, &faces, from, at, false)) {
        Some(p) if !edge_place::same_place([p.x, p.y, p.z], saved) => p,
        // (on something round: W728)
        _ => clicked.and_then(|from| kept::by_circles(part, from, at)).unwrap_or(at),
    };
    let mut cut = false;
    let face = by_edges.map_or(nearest, |(f, _)| f);
    pick.index = Some(face);
    let now = match by_edges.map(|(_, p)| p) {
        Some(p) if edge_place::same_place([p.x, p.y, p.z], saved) => at,
        Some(p) => p,
        // else kept only where the builder takes it as on the face: the lookup's own tolerance
        // grows with the part (1e-3 of its size), the builder's does not
        None if on_face(part, face, at) => at,
        None if clicked.is_some() => {
            cut = kept::aside(part, face, at);
            let there = if cut && !place { pieces::on_piece(part, face, at) } else { nearest_on(part, face, at) };
            there.unwrap_or(point)
        }
        None if place => nearest_on(part, face, at).unwrap_or(point),
        None => inside(part, face).unwrap_or(point),
    };
    // (picked alone, it stays at the part it was welded to: W660b)
    let own = kept::own_place(part, (false, face), now, pick.from_edges.as_ref(), parts).map_err(WeldStatus::Lost)?;
    let now = own.unwrap_or(now);
    pick.face = Some([now.x, now.y, now.z]);
    // a click is kept from the first time on; a place not kept by its edges yet, or by one that is gone, by the
    // two nearest straight edges of its face from now on; a curved face has none (and on a split face
    // the split line could be one: its own edges stay)
    let anew = |from: &FromEdges| from.at.is_none() || !from.edges.is_empty();
    if faces.len() == 1 && (fresh || (place && by_edges.is_none() && pick.from_edges.as_ref().is_none_or(anew))) {
        pick.from_edges = kept::click(part, pick, face, parts);
    }
    Ok(cut)
}

/// Whether face `face` of `part` is flat: a plane, or a spline the kernel finds flat at the face's
/// own tolerance ([`solidcraft_kernel::Body::planar_face`]). Only a flat face keeps a place by its
/// edges: on a curved one, two straight boundaries can give back a point that is on the face
/// after a move without being where the place was on it.
fn flat(part: &ModelBody, face: usize) -> bool {
    part.body.planar_face(face).is_some()
}

/// Whether `p` lies on face `face` of `part` as the builder takes it ([`TOUCH`]).
fn on_face(part: &ModelBody, face: usize, p: Vec3) -> bool {
    part.body.point_lies_on_face(face, p, TOUCH).ok().flatten().is_some()
}

/// Edge `edge` of `part` as a straight edge of its face `face`: a point on it and the direction
/// into the face; `None` for a curved edge or one that does not bound the face.
fn face_edge(part: &ModelBody, edge: usize, face: usize) -> Option<FaceEdge> {
    let (origin, _) = solidcraft_kernel::datum::edge_line(&part.body, edge).ok()?;
    let inward = part.body.edge_inward(edge, face).ok()?;
    Some(FaceEdge { origin: [origin.x, origin.y, origin.z], inward })
}

/// Where `from` puts a place on `faces` of `part` now, its face or the pieces that one is split in: its two
/// edges found by name near `at`, the place their distances give, and the face it lies on (a flat one).
fn placed_from(part: &ModelBody, faces: &[usize], from: &FromEdges, at: Vec3) -> Option<(usize, Vec3)> {
    let p = by_two_edges(part, faces, from, at, true)?;
    faces.iter().find(|&&f| on_face(part, f, p)).map(|&f| (f, p))
}

/// The place on the plane of `faces` of `part` that `from`'s two edges give a click now at `at`: always as far in from
/// them as it was (`always`), else as [`edge_place::kept_along`] has it, each way.
fn by_two_edges(part: &ModelBody, faces: &[usize], from: &FromEdges, at: Vec3, always: bool) -> Option<Vec3> {
    if !faces.iter().all(|&f| flat(part, f)) {
        return None;
    }
    let edge = |name: &str| {
        let edges = match locate_edge(part, name, at) {
            Ok(hit) => vec![hit.edge],
            // (cut by the split as well: its pieces lie in one line)
            Err(_) if faces.len() > 1 => edge_pieces(part, name),
            Err(_) => Vec::new(),
        };
        edges.into_iter().find_map(|e| faces.iter().find_map(|&f| Some((e, face_edge(part, e, f)?))))
    };
    let ([a, b], &[in_a, in_b]) = (from.edges.as_slice(), from.inward.as_slice()) else { return None };
    let ((edge_a, a), (edge_b, b)) = (edge(a)?, edge(b)?);
    let mut inward = [in_a, in_b];
    if let (false, &[long_a, long_b]) = (always, from.lengths.as_slice()) {
        // how far the face reaches in from one of them is how long the other one is
        inward = [(a, in_a, edge_b, long_b), (b, in_b, edge_a, long_a)].map(|(side, kept, across, was)| {
            let long = kept::edge_length(part, across).unwrap_or(was);
            edge_place::kept_along([kept, was - kept], edge_place::distance_in(side, [at.x, at.y, at.z]), long)
        });
    }
    edge_place::place(a, b, inward).map(Vec3::from)
}

/// The two nearest straight edges of face `face` of `part` to `p` that are not parallel, and
/// `p`'s distances in from them; `None` when the face has no two such edges with names, or `p`
/// is not on the face their distances give back (a curved face).
fn from_edges_at(part: &ModelBody, face: usize, p: Vec3) -> Option<FromEdges> {
    if !flat(part, face) {
        return None;
    }
    let names = edge_names(part);
    let on = u32::try_from(face).ok()?;
    let mut edges: Vec<(f64, usize, FaceEdge)> = part
        .body
        .edge_faces_and_points()
        .iter()
        .enumerate()
        .filter(|(e, (faces, _))| faces.contains(&on) && names.get(*e).is_some_and(|n| !n.is_empty()))
        .filter_map(|(e, _)| {
            let edge = face_edge(part, e, face)?;
            let far = solidcraft_kernel::point_closest(p, &part.body, solidcraft_kernel::Members::Edges(&[e])).ok()??;
            Some((far.distance, e, edge))
        })
        .collect();
    edges.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (_, ea, a) = *edges.first()?;
    let (_, eb, b) = *edges.iter().skip(1).find(|(_, _, b)| edge_place::crossing(a, *b))?;
    let at = [p.x, p.y, p.z];
    let inward = [edge_place::distance_in(a, at), edge_place::distance_in(b, at)];
    let back = edge_place::place(a, b, inward)?;
    if !edge_place::same_place(back, at) {
        return None;
    }
    let lengths = [ea, eb].into_iter().map(|e| kept::edge_length(part, e)).collect::<Option<Vec<_>>>().unwrap_or_default();
    Some(FromEdges { edges: vec![names.get(ea)?.clone(), names.get(eb)?.clone()], inward: inward.to_vec(), lengths, ..FromEdges::default() })
}

/// Whether `pick`'s saved point lies on edge or face `index` of `part`, within what the builder
/// takes as on it ([`TOUCH`]). A face pick saved without a point cannot tell, so it does not.
pub fn saved_point_on(part: &ModelBody, pick: &WeldPick, index: usize) -> bool {
    if let Some(at) = pick.edge {
        let edge = solidcraft_kernel::point_closest(Vec3::from(at), &part.body, solidcraft_kernel::Members::Edges(&[index]));
        return matches!(edge, Ok(Some(nearest)) if nearest.distance <= TOUCH);
    }
    pick.face.is_some_and(|at| part.body.point_lies_on_face(index, Vec3::from(at), TOUCH).ok().flatten().is_some())
}

/// Each point of `settings`' picks within the display mesh's chord of its edge or face (where a
/// click on the drawn edge or faces lands, up to that far off a curved one, F11) moved onto the
/// exact edge or face, so [`saved_point_on`] takes it as on it; one farther off is left as it is,
/// for weld.create to refuse. The faces its limits are on alike.
pub fn snap_picks(settings: &mut WeldSettings, state: &ModelState) {
    let limits = settings.limits.iter_mut().flat_map(crate::weld_limits::WeldLimits::faces_mut);
    for pick in settings.picks.values_mut().flatten().chain(limits) {
        let (Some(name), Some(index)) = (pick.body.as_deref(), pick.index) else { continue };
        let Some(part) = state.body(name).filter(|b| !b.body.is_mesh()) else { continue };
        let (reach, one) = (part.display_tol() + TOUCH, [index]);
        let (at, members) = match (pick.edge, pick.face) {
            (Some(at), _) => (at, solidcraft_kernel::Members::Edges(&one)),
            (None, Some(at)) => (at, solidcraft_kernel::Members::Faces(&one)),
            (None, None) => continue,
        };
        let Ok(Some(near)) = solidcraft_kernel::point_closest(Vec3::from(at), &part.body, members) else { continue };
        if near.distance > TOUCH && near.distance <= reach {
            let to = Some([near.to.x, near.to.y, near.to.z]);
            if pick.edge.is_some() { pick.edge = to } else { pick.face = to }
        }
    }
}

/// The point of face `face` of `part` nearest `p`, on the exact face.
fn nearest_on(part: &ModelBody, face: usize, p: Vec3) -> Option<Vec3> {
    match solidcraft_kernel::point_closest(p, &part.body, solidcraft_kernel::Members::Faces(&[face])) {
        Ok(Some(nearest)) => Some(nearest.to),
        _ => None,
    }
}

/// A point inside face `face` of `part`, clear of its edges: the middle of its roomiest triangle,
/// taken onto the exact face.
fn inside(part: &ModelBody, face: usize) -> Option<Vec3> {
    let spot = face_spot(part, face)?;
    Some(nearest_on(part, face, spot.point).unwrap_or(spot.point))
}

/// The size that fits, where the builder's refusal names one: its key among the weld's sizes and
/// its value.
fn size_that_fits(refusal: &WeldBuildRefusal) -> Option<(&'static str, f64)> {
    // a seam's joint is a spot as wide as the seam: the diameter that fits is the width that fits
    let seam = |r: &SeamRefusal| match r {
        SeamRefusal::ArcTighterThanSeam { fits, .. } | SeamRefusal::PastFaceEdge { fits, .. } => Some(("w", *fits)),
        SeamRefusal::AtJoint { why, .. } => spot_fits(why).map(|f| ("w", f)),
        _ => None,
    };
    let fusion = |r: &FusionRefusal| match r {
        FusionRefusal::ArcTighterThanSeam { fits, .. } => Some(("w", *fits)),
        FusionRefusal::Path(r) => seam(r),
        _ => None,
    };
    match refusal {
        WeldBuildRefusal::OnSheets { why, .. } => size_that_fits(why),
        WeldBuildRefusal::Spot(r) => spot_fits(r).map(|f| ("d", f)),
        WeldBuildRefusal::Seam(r) | WeldBuildRefusal::Stake(StakeRefusal::Path(r)) => seam(r),
        WeldBuildRefusal::Fusion(r) | WeldBuildRefusal::Stake(StakeRefusal::Fusion(r)) => fusion(r),
        WeldBuildRefusal::Stake(StakeRefusal::PastFaceEdge { fits, .. }) => Some(("w", *fits)),
        // a groove's or a fillet's face the fill cannot take: the face's height or depth that builds
        WeldBuildRefusal::Groove(GrooveRefusal::Fill { fit, .. })
        | WeldBuildRefusal::Bent(BentRefusal::Groove(GrooveRefusal::Fill { fit, .. }))
        | WeldBuildRefusal::Revolved(RevolvedRefusal::Groove(GrooveRefusal::Fill { fit, .. }))
        | WeldBuildRefusal::FilletApart(ApartRefusal::Fill { fit, .. }) => fit.map(|f| ("h", f)),
        // the weld is built as one layer, so the thickness of all the layers is its thickness
        WeldBuildRefusal::Surfacing(SurfacingRefusal::TooThick { fits }) => Some(("t", *fits)),
        // a fillet's leg or throat that runs off its face (FG11)
        WeldBuildRefusal::TooLarge { key, fits, .. } => Some((*key, *fits)),
        _ => None,
    }
}

/// The diameter that fits, where a spot's refusal names one.
fn spot_fits(r: &SpotRefusal) -> Option<f64> {
    match r {
        SpotRefusal::PastFaceEdge { fits, .. } | SpotRefusal::OffsetFolds { fits, .. } => Some(*fits),
        SpotRefusal::FaceNotSingleValued { fits, .. } | SpotRefusal::DishUnderFace { fits, .. } => *fits,
        _ => None,
    }
}

#[cfg(test)]
#[path = "weld_follow_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
