//! Distances of each pick's own, or that vary between places, and the older build that edits
//! around them.
//!
//! A feature that gives each of its picks a distance of its own, or one that varies
//! ([`crate::SizePlaces`]), saves them beside its one distance, which is all an older build reads.
//! That build keeps what it can't read and writes it back as it came ([`crate::newer_file`]),
//! whatever it did to the feature. Once the distance or the picks were changed there, the distances
//! it put back are of a feature that is gone: read again, they would win over the edit on every
//! pick but the first, or go to the wrong ones. Once a setting was changed that they are built by,
//! they may be ones the feature can't be built with (a thickness that varies, on a curved sheet;
//! two distances on one smooth chain), where that build showed it with the one.
//!
//! So a design's file says what they go with, the one distance, the picks and those settings
//! ([`SavedWith`]), and they are read only with the same. Otherwise they are dropped with a
//! warning, and the feature builds as the build that changed it showed it. In an open design the
//! note is never there (`None`): it is written as the design is saved ([`in_file`]) and
//! taken out as it is read ([`settle`]), so no edit here has to keep it up.
//!
//! That build also changes a design around sizes it can't read without touching their feature. It
//! writes the old unit into the lengths it reads when the design's units change, and not into
//! these (`1/4` would turn from inches into millimetres); and it saves no parameter names for them,
//! so that names an expression uses would be given out anew, to another size. The note has the units and
//! the names ([`SavedInputs`]): sizes that read otherwise in the design's units of now are dropped
//! too, and those kept get their names back where nothing else has taken them. They are the last of
//! their feature's inputs, or that build would give their names to the inputs after them.
//!
//! A name that can't be given back ([`Lost`]) stays with the input that build gave it to. The sizes that
//! read it, also through other parameters, were lengths of the size it named and would now be some of
//! another input, without a word: they are dropped as well ([`readers_of_lost`]). What that build reads
//! itself it showed with that other input, and stays so; a warning says what does.
//!
//! A thickness that varies is kept only where its sheets are surely the saved ones: made by the
//! same features of the same design. A feature given on its own, as a file has it (`timeline.add`),
//! doesn't say which design that is, so there it is dropped with a warning ([`settle_recorded`]).
//!
//! The places of a size that varies are picks as well, and are kept as the picks of the surface
//! tools are ([`FeatureKind::keeps_picks_on_bodies`]): in the own frame of a sheet, so that they stay
//! on it when its part moves. All are in the frame of one sheet, also where the feature has more:
//! the distance between two places then means something. [`sheet_of_places`] says which.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cad_geom::constraint::values::distinct_points;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use solidcraft_kernel::OffsetCorners;

use crate::expr::{Kind, is_bare_number, is_literal, references, units_given};
use crate::params::ParamUser;
use crate::{BodyName, DocError, Document, Expr, Feature, FeatureKind, Mat, Param, Position};

/// The one distance, the picks and the settings that a feature's other distances were saved with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWith {
    pub distance: Expr,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Position>,
    /// The settings that decide whether, and how, the other distances are built, by the names and
    /// values the feature saves them with; one at its default is not named. A setting that goes
    /// with any distances (which side of the sheet, a tolerance) is not here.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
    /// The one sheet the picks are on, as [`picked_sheet`] tells it: the same points may be on another one
    /// that the feature was given instead. `None` where nothing says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<Value>,
    /// `None` in a file that doesn't say: its distances are taken as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<SavedInputs>,
}

/// How a feature's other distances were read as inputs when they were saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedInputs {
    /// The design's units.
    pub units: String,
    /// The distances' parameter names, in the order of the inputs.
    pub names: Vec<String>,
}

/// Nothing of it is the feature's: no input, reference or pick to walk.
impl crate::walk::Walk for SavedWith {}

/// The field a [`SavedWith`] is saved in.
const NOTE: &str = "distances_saved_with";
/// The field that names the sheet of a varying size's places ([`sheet_of_places`]).
const PLACES_ON: &str = "places_on";
/// The distances this build reads beside a feature's one: the kind of feature, by the name a file
/// has it under, and the field they are saved in.
const READ: [(&str, &str); 2] = [("thicken", "varying"), ("surface_offset", "face_distances")];

/// Two picks this near (mm) are one: a window gives a pick back through its body's placement,
/// which rounds.
const SAME_PICK: f64 = 1e-6;

/// A feature with more distances than one, as it stands.
struct Own<'a> {
    distance: &'a Expr,
    picks: Vec<Vec3>,
    /// [`SavedWith::settings`], as they are now.
    settings: BTreeMap<String, Value>,
    /// [`SavedWith::sheet`], as it is now.
    sheet: Option<Value>,
    /// Whether the feature goes by a distance at all (an extension that goes up to a target doesn't).
    by_distance: bool,
    /// How many of the feature's inputs are its other distances: the last ones.
    sizes: usize,
    saved_with: Option<&'a SavedWith>,
}

/// `None` for a feature with one distance. `earlier`: the features before it in the design.
fn own<'a>(feature: &'a Feature, earlier: &[Feature]) -> Option<Own<'a>> {
    match &feature.kind {
        FeatureKind::Thicken { bodies, body_features, thickness, varying: Some(places), places_on, distances_saved_with, .. } => {
            // The places are in the frame of one of these sheets: an older build leaves them as they
            // are when it gives the feature other sheets, or moves a sheet to another part, whose
            // frame it is in from then on.
            let settings = [
                ("bodies", (!bodies.is_empty()).then(|| bodies.iter().map(|sheet| sheet_id(&sheet.0, earlier)).collect())),
                ("body_features", (!body_features.is_empty()).then(|| json!(body_features))),
                ("places_on", places_on.as_ref().map(|sheet| sheet_id(&sheet.0, earlier))),
            ];
            Some(Own {
                distance: thickness,
                picks: Vec::new(),
                settings: settings.into_iter().filter_map(|(name, value)| Some((name.to_owned(), value?))).collect(),
                // (its sheets are among the settings)
                sheet: None,
                by_distance: true,
                sizes: places.then.len(),
                saved_with: distances_saved_with.as_ref(),
            })
        }
        FeatureKind::SurfaceOffset { faces, body, distance, face_distances, distances_saved_with, chain, corners, .. }
            if !face_distances.is_empty() =>
        {
            // `corners` is named where it isn't what a new offset has; not saved at all, the faces move apart
            let apart = corners.unwrap_or(OffsetCorners::Apart) == OffsetCorners::Apart;
            let settings = [("chain", chain.then_some(json!(true))), ("corners", apart.then(|| json!(OffsetCorners::Apart)))];
            Some(Own {
                distance,
                picks: crate::plain(faces),
                settings: settings.into_iter().filter_map(|(name, value)| Some((name.to_owned(), value?))).collect(),
                sheet: Some(picked_sheet(body.as_ref().map_or("", |body| body.0.as_str()), earlier)),
                by_distance: true,
                sizes: face_distances.len(),
                saved_with: distances_saved_with.as_ref(),
            })
        }
        _ => None,
    }
}

/// A sheet by the feature that made it, `[id, its place among that feature's bodies]`, so that a new
/// name leaves it the same sheet, and that feature's component after them where it isn't the root;
/// by its name where no feature says it made one of that name.
fn sheet_id(name: &str, earlier: &[Feature]) -> Value {
    let maker = earlier.iter().rev().find_map(|f| Some((f.id, f.body_names.iter().position(|made| made == name)?, f.component)));
    maker.map_or_else(|| json!(name), |(id, place, part)| if part == 0 { json!([id, place]) } else { json!([id, place, part]) })
}

/// The sheet that picks are on, as [`sheet_id`] tells it, in whichever component: they are points on it,
/// and the same ones where it only went to another part.
fn picked_sheet(name: &str, earlier: &[Feature]) -> Value {
    let mut id = sheet_id(name, earlier);
    if let Some(id) = id.as_array_mut() {
        id.truncate(2);
    }
    id
}

/// The sheet whose own frame the places of a size that varies are in, where `kind` keeps them on one
/// of its sheets: the one it names for them (`places_on`), else the first of its `bodies`.
pub fn sheet_of_places(kind: &FeatureKind) -> Option<&BodyName> {
    let FeatureKind::Thicken { bodies, varying: Some(_), places_on, .. } = kind else { return None };
    places_on.as_ref().or_else(|| bodies.first())
}

/// What a feature or an edit of one says when the sheet its places are on ([`sheet_of_places`]) is not
/// in the design at that step: the places are in that sheet's frame, so without it they are nowhere.
pub fn sheet_of_places_gone(sheet: &str) -> String {
    format!(
        "Thicken: its varying thickness is placed on the sheet `{sheet}`, which is not there (suppressed or deleted): \
         bring it back, or give the thickness again"
    )
}

/// Move the places of a size that varies with the sheet they are kept on, by `moved(sheet)`; they
/// stay where it doesn't move. `false`, and nothing moved, for a feature that keeps none so.
pub(crate) fn move_places(kind: &mut FeatureKind, moved: &dyn Fn(&str) -> Option<Mat>) -> bool {
    let by = sheet_of_places(kind).and_then(|sheet| moved(sheet));
    let FeatureKind::Thicken { varying: Some(places), .. } = kind else { return false };
    if let Some(by) = by {
        places.move_by(&by);
    }
    true
}

/// The kinds of `features` that have distances an older build keeps but doesn't read, each once: a
/// model saved with the design says it was computed with them ([`crate::SavedModel::reads_own_distances`]).
pub(crate) fn kinds(features: &[Feature]) -> BTreeSet<&'static str> {
    features.iter().filter(|f| own(f, &[]).is_some()).map(|f| f.kind.kind_key()).collect()
}

/// The most distances a message names.
const NAMED: usize = 8;

/// The first [`NAMED`] saved distances as a message names them, and how many there are.
fn each(kind: &FeatureKind) -> (Vec<String>, usize) {
    match kind {
        FeatureKind::Thicken { thickness, varying: Some(places), distances_saved_with, .. } => {
            let first = distances_saved_with.as_ref().map_or(thickness, |was| &was.distance);
            let sizes = std::iter::once(first).chain(places.then.iter().map(|next| &next.size));
            (sizes.take(NAMED).map(shown).collect(), places.then.len().saturating_add(1))
        }
        FeatureKind::SurfaceOffset { face_distances, .. } => (face_distances.iter().take(NAMED).map(shown).collect(), face_distances.len()),
        _ => (Vec::new(), 0),
    }
}

/// Take the note out of `kind`, and with `all` the distances it goes with.
fn take(kind: &mut FeatureKind, all: bool) {
    match kind {
        FeatureKind::Thicken { varying, places_on, distances_saved_with, .. } => {
            *distances_saved_with = None;
            if all {
                *varying = None;
                *places_on = None;
            }
        }
        FeatureKind::SurfaceOffset { face_distances, distances_saved_with, .. } => {
            *distances_saved_with = None;
            if all {
                face_distances.clear();
            }
        }
        _ => {}
    }
}

/// Write `note` into `kind`, where it is of a kind that has distances of its picks' own.
fn put_note(kind: &mut FeatureKind, note: SavedWith) {
    if let FeatureKind::Thicken { distances_saved_with, .. } | FeatureKind::SurfaceOffset { distances_saved_with, .. } = kind {
        *distances_saved_with = Some(note);
    }
}

/// A length as a message names it: a stored bare number is millimetres, whatever the design's units.
fn shown(e: &Expr) -> String {
    let e = e.trim();
    if is_bare_number(e) { format!("{e} mm") } else { e.to_string() }
}

impl Own<'_> {
    /// The note of `feature`, whose distances these are, in a design in `units`.
    fn note(&self, feature: &Feature, units: &str) -> SavedWith {
        SavedWith {
            distance: self.distance.clone(),
            picks: self.picks.iter().copied().map(Position).collect(),
            settings: self.settings.clone(),
            sheet: self.sheet.clone(),
            inputs: Some(saved_inputs(feature, self.sizes, units)),
        }
    }

    /// Whether the feature is still what its distances were saved with (one saved without a note
    /// is taken at its word).
    fn as_saved(&self) -> bool {
        self.saved_with.is_none_or(|was| {
            self.by_distance
                && was.settings == self.settings
                && (was.sheet.is_none() || was.sheet == self.sheet)
                && shown(&was.distance) == shown(self.distance)
                && was.picks.len() == self.picks.len()
                && was.picks.iter().zip(&self.picks).all(|(a, b)| !distinct_points(a.0, *b, SAME_PICK))
        })
    }
}

/// [`SavedInputs`] of `feature`, the last `sizes` of its inputs, in a design in `units`.
fn saved_inputs(feature: &Feature, sizes: usize, units: &str) -> SavedInputs {
    let count = feature.kind.inputs().len();
    let name = |at: usize| feature.param_names.get(at).cloned().unwrap_or_default();
    SavedInputs { units: units.to_owned(), names: (count.saturating_sub(sizes)..count).map(name).collect() }
}

/// What `kind`, just read, says its distances were read with.
fn inputs_said(kind: &FeatureKind) -> Option<&SavedInputs> {
    match kind {
        FeatureKind::Thicken { distances_saved_with, .. } | FeatureKind::SurfaceOffset { distances_saved_with, .. } => {
            distances_saved_with.as_ref()?.inputs.as_ref()
        }
        _ => None,
    }
}

/// The names that sizes were saved under and don't have any more, each with the feature it was a
/// size of, by its place in the timeline: their feature was dropped back to one size, or an older
/// build gave the name to another input.
type Lost = BTreeMap<String, usize>;

/// Settle the features of a design just read: the note of each taken out, and its distances but the
/// one with it when they are not the feature's any more. What to say of those dropped.
pub(crate) fn settle(design: &mut Document) -> Vec<String> {
    let mut said = Vec::new();
    let mut lost = Lost::new();
    // of the features whose distances are kept, by their place in the timeline
    let mut kept: Vec<(usize, SavedInputs)> = Vec::new();
    for i in 0..design.features.len() {
        let (earlier, rest) = design.features.split_at_mut(i);
        let Some(feature) = rest.first_mut() else { continue };
        let inputs = inputs_said(&feature.kind).cloned();
        match settle_one(feature, earlier) {
            Some(dropped) => {
                said.push(format!("{}: {dropped}", feature.name));
                feature.param_names.truncate(feature.kind.inputs().len());
                lose(&mut lost, i, inputs.as_ref());
            }
            None if own(feature, earlier).is_some() => kept.extend(inputs.map(|inputs| (i, inputs))),
            None => {}
        }
    }
    name_as_saved(design, &kept);
    let otherwise: HashSet<usize> = read_otherwise(design, &kept).into_iter().collect();
    for (i, saved) in kept.iter().filter(|(i, _)| otherwise.contains(i)) {
        if let Some(feature) = design.features.get_mut(*i) {
            said.push(drop_with_names(feature, CHANGED));
        }
        lose(&mut lost, *i, Some(saved));
    }
    kept.retain(|(i, _)| !otherwise.contains(i));
    // One that couldn't be given back is lost, unless another feature's size has it as saved.
    let mut held: HashSet<&str> = HashSet::new();
    for (i, saved) in &kept {
        for (name, now) in saved.names.iter().zip(names_of_sizes(design, *i, saved)) {
            if name == now {
                held.insert(name);
            } else {
                lost.entry(name.clone()).or_insert(*i);
            }
        }
    }
    lost.retain(|name, _| !name.is_empty() && !held.contains(name.as_str()));
    if lost.is_empty() {
        return said;
    }
    for (i, name, names) in readers_of_lost(design, &kept, &lost) {
        let of = lost.get(&name).and_then(|of| design.features.get(*of)).map(|f| f.name.clone()).unwrap_or_default();
        lost.extend(names.into_iter().filter(|name| !name.is_empty()).map(|name| (name, i)));
        if let Some(feature) = design.features.get_mut(i) {
            let why = format!("depends on `{name}`, which was a size of {of} that an older SolidCraft doesn't read, and isn't any more");
            said.push(drop_with_names(feature, &why));
        }
    }
    name_the_nameless(design, &kept, &lost);
    said.extend(read_another_input(design, &lost));
    said
}

/// [`drop_sizes`] of a feature whose sizes have their names again, and those names. The warning.
fn drop_with_names(feature: &mut Feature, why: &str) -> String {
    let dropped = drop_sizes(&mut feature.kind, why);
    feature.param_names.truncate(feature.kind.inputs().len());
    format!("{}: {dropped}", feature.name)
}

/// Add the names that the sizes of the feature at `i` were saved under to `lost`.
fn lose(lost: &mut Lost, i: usize, inputs: Option<&SavedInputs>) {
    let names = inputs.into_iter().flat_map(|inputs| &inputs.names).filter(|name| !name.is_empty());
    lost.extend(names.map(|name| (name.clone(), i)));
}

/// Where the sizes that `saved` names begin among the inputs of `feature`: they are its last ones.
fn first_size(feature: &Feature, saved: &SavedInputs) -> Option<usize> {
    feature.kind.inputs().len().checked_sub(saved.names.len())
}

/// The names that the sizes of the feature at `i` have now, as many as `saved` has: empty for none.
fn names_of_sizes<'a>(design: &'a Document, i: usize, saved: &SavedInputs) -> impl Iterator<Item = &'a str> {
    let feature = design.features.get(i);
    let first = feature.and_then(|feature| first_size(feature, saved));
    let name = move |k: usize| feature.and_then(|f| f.param_names.get(first?.checked_add(k)?)).map_or("", String::as_str);
    (0..saved.names.len()).map(name)
}

/// The features of `kept` with a size that reads a name of `lost`, directly or through parameters and
/// other inputs, each once: its place in the timeline, the lost name it reads and the names of its
/// own sizes. Those go with the feature's sizes, so what reads them is among these too.
fn readers_of_lost(design: &Document, kept: &[(usize, SavedInputs)], lost: &Lost) -> Vec<(usize, String, Vec<String>)> {
    enum Reader {
        Parameter(String),
        Sizes(usize),
    }
    let mut readers: HashMap<String, Vec<Reader>> = HashMap::new();
    for def in design.param_defs() {
        for read in references(&def.expr) {
            readers.entry(read).or_default().push(Reader::Parameter(def.name.clone()));
        }
    }
    for (at, (i, saved)) in kept.iter().enumerate() {
        let Some(feature) = design.features.get(*i) else { continue };
        let first = first_size(feature, saved).unwrap_or_default();
        for read in feature.kind.inputs().iter().skip(first).flat_map(|(_, e, _)| references(e)) {
            readers.entry(read).or_default().push(Reader::Sizes(at));
        }
    }
    let mut found = Vec::new();
    // each name still to follow, with the lost one it goes back to; the readers of one are taken out
    // as it is followed, so each is followed once
    let mut follow: Vec<(String, String)> = lost.keys().map(|name| (name.clone(), name.clone())).collect();
    let mut dropped = HashSet::new();
    while let Some((name, from)) = follow.pop() {
        for reader in readers.remove(&name).unwrap_or_default() {
            match reader {
                Reader::Parameter(next) => follow.push((next, from.clone())),
                Reader::Sizes(at) if dropped.insert(at) => {
                    let Some((i, saved)) = kept.get(at) else { continue };
                    let names: Vec<String> = names_of_sizes(design, *i, saved).map(str::to_owned).collect();
                    follow.extend(names.iter().map(|name| (name.clone(), from.clone())));
                    found.push((*i, from.clone(), names));
                }
                Reader::Sizes(_) => {}
            }
        }
    }
    found.sort_by_key(|(i, ..)| *i);
    found
}

/// Name the sizes of `kept` whose own name is lost: a free name, and not a lost one, which what
/// reads it would take for the size it was.
fn name_the_nameless(design: &mut Document, kept: &[(usize, SavedInputs)], lost: &Lost) {
    let mut free = design.free_d_names().filter(|name| !lost.contains_key(name));
    for (i, saved) in kept {
        let Some(feature) = design.features.get_mut(*i) else { continue };
        // (one dropped since has no sizes left to name)
        if own(feature, &[]).is_none() {
            continue;
        }
        let Some(first) = first_size(feature, saved) else { continue };
        for name in feature.param_names.iter_mut().skip(first).filter(|name| name.is_empty()) {
            *name = free.next().unwrap_or_default();
        }
    }
}

/// What to say of the names of `lost` that another input has now and something reads: the older build
/// showed it so, and nothing else tells that it was a size. The first [`NAMED`] of them.
fn read_another_input(design: &Document, lost: &Lost) -> Vec<String> {
    let taken: HashSet<&str> = design.taken_names().chain(design.driven_names()).collect();
    let read = lost.iter().filter(|(name, _)| taken.contains(name.as_str())).filter_map(|(name, of)| {
        let mut by: Vec<String> = design.param_users(name).iter().map(|user| reader_shown(design, user)).collect();
        by.dedup();
        let of = design.features.get(*of)?;
        let more = by.len().saturating_sub(NAMED);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        let by = (!by.is_empty()).then(|| by.into_iter().take(NAMED).collect::<Vec<_>>().join(", "))?;
        Some(format!(
            "{}: an older SolidCraft gave `{name}`, the name of a size here that it doesn't read, to something else, which is read now by {by}{more}: check them",
            of.name
        ))
    });
    read.take(NAMED).collect()
}

/// What reads a parameter, as a message names it: an input by its feature's name.
fn reader_shown(design: &Document, user: &ParamUser) -> String {
    let of = |name: &String| design.features.iter().find(|f| f.param_names.contains(name));
    match user {
        ParamUser::Parameter { name } => of(name).map_or_else(|| user.describe(), |f| f.name.clone()),
        user => user.describe(),
    }
}

/// Give the distances of `kept` the parameter names they were saved with back, where an older build
/// left them out and nothing else has them now.
fn name_as_saved(design: &mut Document, kept: &[(usize, SavedInputs)]) {
    if kept.is_empty() {
        return;
    }
    let mut taken: HashSet<String> = design.taken_names().chain(design.driven_names()).map(str::to_owned).collect();
    for (i, saved) in kept {
        let Some(feature) = design.features.get_mut(*i) else { continue };
        let Some(first) = first_size(feature, saved) else { continue };
        let has = feature.param_names.len().max(first);
        feature.param_names.resize(has, String::new());
        let lost = saved.names.iter().skip(has.saturating_sub(first));
        feature.param_names.extend(lost.map(|name| if taken.insert(name.clone()) { name.clone() } else { String::new() }));
    }
}

/// The features of `kept` with a length that isn't the same in the design's units as in the ones it
/// was saved in, or that needn't stay so when a parameter changes ([`units_given`]: where that can't
/// be told, it needn't). An older build that changed the units left the lengths it reads as long as
/// they were.
fn read_otherwise(design: &Document, kept: &[(usize, SavedInputs)]) -> Vec<usize> {
    let elsewhere = |saved: &SavedInputs| saved.units != design.units;
    // (one save writes every note, so they all say the same units)
    let Some((_, first)) = kept.iter().find(|(_, saved)| elsewhere(saved)) else { return Vec::new() };
    let mut then = design.clone();
    then.units.clone_from(&first.units);
    let (read_now, read_then) = (design.length_reader(), then.length_reader());
    let (values, _) = design.param_values();
    let look = |name: &str| values.get(name).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{name}`")));
    // `1 mm + (w - 1)` is 1 mm in every unit while `w` is 1, and `max(w, 1)` is `w` while that is
    // longer: they are other lengths once `w` changes, so being as long now says nothing of them
    // (a number that is always 0, `(0)` or `1 - 1`, is as long in every unit; one that reads a parameter
    // has no value here)
    let in_every_unit = |e: &str| is_literal(e) || units_given(e, &look).is_some_and(|value| !value.unitless() || value.v == 0.0);
    let as_long = |e: &str| match (read_now(e), read_then(e)) {
        (Some(now), Some(then)) => (now - then).abs() <= 1e-9 * then.abs().max(1.0),
        (now, then) => now == then,
    };
    let same = |e: &str| in_every_unit(e) && as_long(e);
    let reads_the_same = |i: usize| {
        let inputs = design.features.get(i).map(|feature| feature.kind.inputs()).unwrap_or_default();
        inputs.iter().filter(|(_, _, kind)| *kind == Kind::Length).all(|(_, e, _)| same(e))
    };
    kept.iter().filter(|(i, saved)| elsewhere(saved) && !reads_the_same(*i)).map(|(i, _)| *i).collect()
}

/// [`settle`] one feature, `earlier` the features before it.
fn settle_one(feature: &mut Feature, earlier: &[Feature]) -> Option<String> {
    let stale = own(feature, earlier).is_some_and(|own| !own.as_saved());
    if stale {
        return Some(drop_sizes(&mut feature.kind, CHANGED));
    }
    take(&mut feature.kind, false);
    None
}

/// Why the distances of a feature changed around them are dropped.
const CHANGED: &str = "changed in an older SolidCraft, which reads one size for the whole feature";

/// Drop the distances of `kind` but the one, and their note, for `why`. What to say of it.
fn drop_sizes(kind: &mut FeatureKind, why: &str) -> String {
    let sizes = sizes_it_had(kind);
    take(kind, true);
    format!("{why}: {sizes} are dropped, and it builds as that version built it")
}

/// "the sizes it had (1 mm, 3 mm)", the first [`NAMED`] of them.
fn sizes_it_had(kind: &FeatureKind) -> String {
    let (each, count) = each(kind);
    let more = count.saturating_sub(each.len());
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("the sizes it had ({}{more})", each.join(", "))
}

/// Settle a feature given on its own, as a design's file has it (`timeline.add`): `saved_with` is
/// what the file says its distances go with. What to say of those dropped, which a feature read as
/// a design of its own would lose with that design's warnings.
///
/// A varying thickness always is: its sheets are told by the ids of the features that made them,
/// every design counts those from 1, and nothing says which design they are of. The distances of a
/// Surface Offset's faces go with its picks, which it has with it; its sheet goes by its name in any
/// design, and is not compared.
pub fn settle_recorded(feature: &mut Feature, saved_with: SavedWith) -> Option<String> {
    if let FeatureKind::SurfaceOffset { distances_saved_with, .. } = &mut feature.kind {
        *distances_saved_with = Some(SavedWith { sheet: None, ..saved_with });
        return settle_one(feature, &[]);
    }
    let FeatureKind::Thicken { thickness, varying: Some(_), distances_saved_with, .. } = &mut feature.kind else { return None };
    let everywhere = shown(thickness);
    *distances_saved_with = Some(saved_with);
    let sizes = sizes_it_had(&feature.kind);
    take(&mut feature.kind, true);
    Some(format!(
        "{sizes} are dropped, and it is {everywhere} thick everywhere: they go with a sheet of the design it was saved in, and nothing says that this is that sheet; give them again with surface.thicken"
    ))
}

/// Settle `feature`, a step's that [`settle_recorded`] left its sizes and that goes into `design` with
/// the parameters `params`, by what they were read with when they were saved (`saved`), as a design's
/// own are when it opens ([`settle`]). It is done before the step goes in: a name of sizes that are
/// dropped is then no reason to refuse it.
///
/// Sizes the step has no names for, as an older build leaves them out, get those they were saved
/// under where the design has them free. All are dropped where a length of them is another one in this
/// design's units ([`read_otherwise`]: `1/4` typed in inches is 6.35 mm there and 0.25 mm in a design
/// in mm), or reads one of those names that something else has here ([`readers_of_lost`]). What to say
/// of those dropped; or, where all are kept, of the names that something else has here: their sizes get
/// new ones, and what is added after the step and reads the old one reads that other input.
pub fn settle_recorded_in(design: &Document, params: &[Param], feature: &mut Feature, saved: SavedInputs) -> Option<String> {
    own(feature, &[])?;
    // (as an older build saves none for them)
    while feature.param_names.last().is_some_and(String::is_empty) {
        feature.param_names.pop();
    }
    let mut with = design.clone();
    with.params.extend(params.iter().cloned());
    let at = with.features.len();
    with.features.push(feature.clone());
    let units = crate::expr::length_unit_or_mm(&saved.units).to_owned();
    let kept = [(at, saved)];
    name_as_saved(&mut with, &kept);
    let why = if read_otherwise(&with, &kept).is_empty() {
        let [(_, saved)] = &kept;
        let has: HashSet<&str> = names_of_sizes(&with, at, saved).collect();
        let taken: HashSet<&str> = with.taken_names().chain(with.driven_names()).collect();
        let lost = saved.names.iter().filter(|name| !has.contains(name.as_str()) && taken.contains(name.as_str()));
        let lost: Lost = lost.map(|name| (name.clone(), at)).collect();
        readers_of_lost(&with, &kept, &lost).into_iter().next().map(|(_, name, _)| {
            format!("one of them depends on `{name}`, the name of a size when they were saved, which something else in this design has")
        })
    } else {
        Some(format!("they were saved with `{units}` as the design's units, and with this design's one of its lengths is another"))
    };
    let Some(why) = why else {
        let [(_, saved)] = &kept;
        let now = names_of_sizes(&with, at, saved);
        let others: Vec<String> =
            saved.names.iter().zip(now).filter(|(was, now)| !was.is_empty() && now.is_empty()).map(|(was, _)| format!("`{was}`")).collect();
        feature.param_names = with.features.pop()?.param_names;
        let more = others.len().saturating_sub(NAMED);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        return (!others.is_empty()).then(|| {
            format!(
                "sizes of it were saved under names that something else in this design has ({}{more}) and get new ones: \
                 what is added after it and reads one of those names doesn't read its size",
                others.into_iter().take(NAMED).collect::<Vec<_>>().join(", ")
            )
        });
    };
    let sizes = sizes_it_had(&feature.kind);
    take(&mut feature.kind, true);
    feature.param_names.truncate(feature.kind.inputs().len());
    Some(format!("{sizes} are dropped, and one size is used for the whole feature: {why}"))
}

/// Leave out of `raw`, a feature of a newer build's file, the distances [`settle`] dropped from
/// what was read of it (`known`): they were read, so they are not kept as something this build
/// can't read.
///
/// Only those. A note on a feature [`settle`] dropped nothing of goes with distances that this build
/// can't read: it goes back into the file with them, or a later build would take them for the
/// feature's whatever was changed here.
pub(crate) fn leave_out_dropped(raw: &mut Map<String, Value>, known: &Map<String, Value>) {
    for (kind, field) in READ {
        let given = raw.get(field).is_some_and(|given| !given.is_null() && given.as_array().is_none_or(|each| !each.is_empty()));
        if given && !known.contains_key(field) && raw.get("type").and_then(Value::as_str) == Some(kind) {
            raw.remove(NOTE);
            raw.remove(field);
            raw.remove(PLACES_ON);
        }
    }
}

/// `design` as its file holds it: each feature with distances of its picks' own says what they go
/// with. [`Document`] serializes as this, and a writer that puts the features into a file itself
/// takes them from here: a feature written as it stands in an open design has no note, and a file
/// without one is taken at its word.
pub fn in_file(design: &Document) -> Cow<'_, Document> {
    if kinds(&design.features).is_empty() {
        return Cow::Borrowed(design);
    }
    let mut noted = design.clone();
    for i in 0..noted.features.len() {
        let (earlier, rest) = noted.features.split_at_mut(i);
        let Some(feature) = rest.first_mut() else { continue };
        let note = own(feature, earlier).map(|own| own.note(feature, &design.units));
        if let Some(note) = note {
            put_note(&mut feature.kind, note);
        }
    }
    Cow::Owned(noted)
}

#[cfg(test)]
#[path = "pick_distances_face_tests.rs"]
mod face_tests;
#[cfg(test)]
#[path = "pick_distances_tests.rs"]
mod tests;
