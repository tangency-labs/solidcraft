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
//! Distances per face and those that vary across a face came in different versions, so a Surface
//! Offset's that vary say on their own what they go with ([`VaryingSavedWith`]): every face's
//! distance as well, which a build that reads those and not these may change, writing a new note of
//! its own for them, and the sheet their places are on. They are dropped where that isn't said, too:
//! a build wrote the feature that read them away.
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
//! the distance between two places then means something. [`sheet_of_places`] says which. A Surface
//! Offset has one sheet, and its places move with its picks
//! ([`FeatureKind::transform_geometry_with_bodies`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cad_geom::constraint::values::distinct_points;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use solidcraft_kernel::OffsetCorners;

use crate::expr::{Kind, is_bare_number, references};
use crate::params::ParamUser;
use crate::{BodyName, Document, Expr, Feature, FeatureKind, Mat, Position};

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

/// What the distances of a Surface Offset that vary across a face were saved with: the distance of
/// each pick, or the one for all, the picks, and the settings as in [`SavedWith`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VaryingSavedWith {
    pub distances: Vec<Expr>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Position>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
    /// Of the sizes at their further places. As in [`SavedWith`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<SavedInputs>,
}

/// Nothing of it is the feature's: no input, reference or pick to walk.
impl crate::walk::Walk for VaryingSavedWith {}

/// The field a [`SavedWith`] is saved in.
const NOTE: &str = "distances_saved_with";
/// The field a [`VaryingSavedWith`] is saved in.
const VARYING_NOTE: &str = "varying_saved_with";
/// The setting of a [`VaryingSavedWith`] that says which sheet the places are on ([`sheet_id`]).
const SHEET: &str = "body";
/// The field that names the sheet of a varying size's places ([`sheet_of_places`]).
const PLACES_ON: &str = "places_on";
/// The distances this build reads beside a feature's one: the kind of feature, by the name a file
/// has it under, the field they are saved in, and the one of what they go with.
const READ: [(&str, &str, &str); 3] =
    [("thicken", "varying", NOTE), ("surface_offset", "face_distances", NOTE), ("surface_offset", "varying", VARYING_NOTE)];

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
    /// How many of the feature's inputs are its other distances: the last ones, but for the sizes of
    /// those that vary beside them ([`varying_sizes`]).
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
            Some(Own {
                distance,
                picks: crate::plain(faces),
                settings: offset_settings(*chain, *corners),
                sheet: Some(picked_sheet(body.as_ref().map_or("", |body| body.0.as_str()), earlier)),
                by_distance: true,
                sizes: face_distances.len(),
                saved_with: distances_saved_with.as_ref(),
            })
        }
        _ => None,
    }
}

/// [`SavedWith::settings`] of a Surface Offset.
fn offset_settings(chain: bool, corners: Option<OffsetCorners>) -> BTreeMap<String, Value> {
    // `corners` is named where it isn't what a new offset has; not saved at all, the faces move apart
    let apart = corners.unwrap_or(OffsetCorners::Apart) == OffsetCorners::Apart;
    let settings = [("chain", chain.then_some(json!(true))), ("corners", apart.then(|| json!(OffsetCorners::Apart)))];
    settings.into_iter().filter_map(|(name, value)| Some((name.to_owned(), value?))).collect()
}

/// What the distances of a Surface Offset that vary go with, as it stands; `None` where none does.
/// Their places are in the frame of its sheet, so they go with that too, as a Thicken's do ([`own`]).
/// `earlier`: the features before it in the design.
fn varying_with(kind: &FeatureKind, earlier: &[Feature]) -> Option<VaryingSavedWith> {
    let FeatureKind::SurfaceOffset { faces, distance, face_distances, varying, chain, corners, .. } = kind else { return None };
    if varying.is_empty() {
        return None;
    }
    let mut settings = offset_settings(*chain, *corners);
    settings.extend(sheet_of_places(kind).map(|sheet| (SHEET.to_owned(), sheet_id(&sheet.0, earlier))));
    Some(VaryingSavedWith {
        distances: if face_distances.is_empty() { vec![distance.clone()] } else { face_distances.clone() },
        picks: crate::plain(faces).into_iter().map(Position).collect(),
        settings,
        inputs: None,
    })
}

/// Whether a Surface Offset has distances that vary and they are not surely the feature's: what
/// they were saved with isn't said, or isn't what the feature has.
fn varying_is_stale(kind: &FeatureKind, earlier: &[Feature]) -> bool {
    let FeatureKind::SurfaceOffset { varying_saved_with, .. } = kind else { return false };
    varying_with(kind, earlier).is_some_and(|now| {
        !varying_saved_with.as_ref().is_some_and(|was| {
            was.settings == now.settings && was.distances.iter().map(shown).eq(now.distances.iter().map(shown)) && same_picks(&was.picks, &now.picks)
        })
    })
}

/// Whether picks are the saved ones, in their order.
fn same_picks(saved: &[Position], now: &[Position]) -> bool {
    saved.len() == now.len() && saved.iter().zip(now).all(|(a, b)| !distinct_points(a.0, b.0, SAME_PICK))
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
/// of its sheets: a Thicken's on the one it names for them (`places_on`), else the first of its
/// `bodies`; a Surface Offset's on the one its faces are picked on.
pub fn sheet_of_places(kind: &FeatureKind) -> Option<&BodyName> {
    match kind {
        FeatureKind::Thicken { bodies, varying: Some(_), places_on, .. } => places_on.as_ref().or_else(|| bodies.first()),
        FeatureKind::SurfaceOffset { body, varying, .. } if !varying.is_empty() => body.as_ref(),
        _ => None,
    }
}

/// What a feature or an edit of one says when the sheet its places are on ([`sheet_of_places`]) is not
/// in the design at that step: the places are in that sheet's frame, so without it they are nowhere.
pub fn sheet_of_places_gone(kind: &FeatureKind, sheet: &str) -> String {
    let (tool, size) = if matches!(kind, FeatureKind::SurfaceOffset { .. }) { ("Offset", "distance") } else { ("Thicken", "thickness") };
    format!(
        "{tool}: its varying {size} is placed on the sheet `{sheet}`, which is not there (suppressed or deleted): \
         bring it back, or give the {size} again"
    )
}

/// Move the places of a size that varies with the sheet they are kept on, by `moved(sheet)`; they
/// stay where it doesn't move. `false`, and nothing moved, for a feature that keeps none so; a
/// Surface Offset's go with its picks ([`FeatureKind::source_picks_mut`]).
pub(crate) fn move_places(kind: &mut FeatureKind, moved: &dyn Fn(&str) -> Option<Mat>) -> bool {
    if !matches!(kind, FeatureKind::Thicken { varying: Some(_), .. }) {
        return false;
    }
    let by = sheet_of_places(kind).and_then(|sheet| moved(sheet));
    let FeatureKind::Thicken { varying: Some(places), .. } = kind else { return false };
    if let Some(by) = by {
        places.move_by(&by);
    }
    true
}

/// The kinds of `features` that have distances an older build keeps but doesn't read, each once: a
/// model saved with the design says it was computed with them ([`crate::SavedModel::reads_own_distances`]).
/// A Surface Offset's distances that vary are named beside those that don't: a build can read the
/// ones and not the others.
pub(crate) fn kinds(features: &[Feature]) -> BTreeSet<&'static str> {
    let varies = |f: &Feature| matches!(&f.kind, FeatureKind::SurfaceOffset { varying, .. } if !varying.is_empty());
    let own = |f: &Feature| own(f, &[]).map(|_| f.kind.kind_key());
    features.iter().flat_map(|f| own(f).into_iter().chain(varies(f).then_some("surface_offset_varying"))).collect()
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
        FeatureKind::SurfaceOffset { distance, face_distances, varying, distances_saved_with, varying_saved_with, .. } => {
            // those that vary say each distance they were saved with
            let was = varying_saved_with.as_ref();
            let own = was.map_or(face_distances, |was| &was.distances);
            let first = distances_saved_with.as_ref().map(|was| &was.distance).or(own.first()).unwrap_or(distance);
            let picks = distances_saved_with.as_ref().map(|was| was.picks.len()).or(was.map(|was| was.picks.len())).unwrap_or(0);
            // one that varies the same way on every pick is one distance
            let one = own.len() <= 1 && varying.iter().all(|v| v.face.is_none());
            let count = if one { 1 } else { picks.max(own.len()) };
            // each named pick's varying one, in one pass: a file may hold any number, in any order
            let mut ends: [Option<&Expr>; NAMED] = [None; NAMED];
            for v in varying {
                if let Some(end @ None) = ends.get_mut(v.face.unwrap_or(0)) {
                    *end = v.places.then.last().map(|last| &last.size);
                }
            }
            let starts = own.iter().chain(std::iter::repeat(first));
            let named = starts.zip(ends).take(count).map(|(start, end)| match end {
                Some(end) => format!("{} to {}", shown(start), shown(end)),
                None => shown(start),
            });
            (named.collect(), count)
        }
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
        FeatureKind::SurfaceOffset { face_distances, varying, distances_saved_with, varying_saved_with, .. } => {
            *distances_saved_with = None;
            *varying_saved_with = None;
            if all {
                face_distances.clear();
                varying.clear();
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
            inputs: Some(saved_inputs(feature, self.sizes, varying_sizes(&feature.kind), units)),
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

/// How many of the last inputs of `kind` are sizes of distances that vary beside other distances of
/// its picks' own: the ones after those.
fn varying_sizes(kind: &FeatureKind) -> usize {
    let FeatureKind::SurfaceOffset { varying, .. } = kind else { return 0 };
    varying.iter().fold(0, |count, v| count.saturating_add(v.places.then.len()))
}

/// [`SavedInputs`] of `feature`, the last `sizes` of its inputs but `after`, in a design in `units`.
fn saved_inputs(feature: &Feature, sizes: usize, after: usize, units: &str) -> SavedInputs {
    let end = feature.kind.inputs().len().saturating_sub(after);
    let name = |at: usize| feature.param_names.get(at).cloned().unwrap_or_default();
    SavedInputs { units: units.to_owned(), names: (end.saturating_sub(sizes)..end).map(name).collect() }
}

/// What `kind`, just read, says its distances were read with, and those of them that vary beside
/// other ones: a build that reads the first and not the second writes the first anew.
fn inputs_said(kind: &FeatureKind) -> [Option<SavedInputs>; 2] {
    match kind {
        FeatureKind::Thicken { distances_saved_with, .. } => [distances_saved_with.as_ref().and_then(|note| note.inputs.clone()), None],
        FeatureKind::SurfaceOffset { distances_saved_with, varying_saved_with, .. } => {
            [distances_saved_with.as_ref().and_then(|note| note.inputs.clone()), varying_saved_with.as_ref().and_then(|note| note.inputs.clone())]
        }
        _ => [None, None],
    }
}

/// Distances of a feature, by its place `at` in the timeline, that are still the ones saved, and what they were
/// read with; of a Surface Offset's, those that vary (`varying`) apart from those of its faces.
struct Kept {
    at: usize,
    varying: bool,
    saved: SavedInputs,
}

impl Kept {
    /// Where they are among the inputs of `feature`: the last ones, but for those that vary beside them.
    fn among(&self, feature: &Feature) -> Option<std::ops::Range<usize>> {
        let after = if self.varying { 0 } else { varying_sizes(&feature.kind) };
        let end = feature.kind.inputs().len().checked_sub(after)?;
        Some(end.checked_sub(self.saved.names.len())?..end)
    }

    /// The names they have now, as many as they were saved with: empty for none.
    fn names<'a>(&self, design: &'a Document) -> impl Iterator<Item = &'a str> + use<'a> {
        let feature = design.features.get(self.at);
        let first = feature.and_then(|feature| self.among(feature)).map(|among| among.start);
        let name = move |k: usize| feature.and_then(|f| f.param_names.get(first?.checked_add(k)?)).map_or("", String::as_str);
        (0..self.saved.names.len()).map(name)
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
    let mut kept: Vec<Kept> = Vec::new();
    for at in 0..design.features.len() {
        let (earlier, rest) = design.features.split_at_mut(at);
        let Some(feature) = rest.first_mut() else { continue };
        let [inputs, varying_inputs] = inputs_said(&feature.kind);
        let dropped = settle_one(feature, earlier);
        if dropped.is_some() {
            feature.param_names.truncate(feature.kind.inputs().len());
        }
        let has = [own(feature, earlier).is_some(), varying_sizes(&feature.kind) > 0];
        for (saved, varying, has) in [(inputs, false, has[0]), (varying_inputs, true, has[1])] {
            match saved {
                Some(saved) if has => kept.push(Kept { at, varying, saved }),
                Some(saved) if dropped.is_some() => lose(&mut lost, at, &saved),
                _ => {}
            }
        }
        said.extend(dropped.map(|dropped| format!("{}: {dropped}", feature.name)));
    }
    name_as_saved(design, &kept);
    for varying in [false, true] {
        for at in read_otherwise(design, &kept, varying) {
            said.extend(drop_kept(design, &mut kept, &mut lost, (at, varying), if varying { CHANGED_VARYING } else { CHANGED }));
        }
    }
    // One that couldn't be given back is lost, unless another feature's size has it as saved.
    let mut held: HashSet<&str> = HashSet::new();
    for sizes in &kept {
        for (name, now) in sizes.saved.names.iter().zip(sizes.names(design)) {
            if name == now {
                held.insert(name);
            } else {
                lost.entry(name.clone()).or_insert(sizes.at);
            }
        }
    }
    lost.retain(|name, _| !name.is_empty() && !held.contains(name.as_str()));
    if lost.is_empty() {
        return said;
    }
    for (at, varying, name) in readers_of_lost(design, &kept, &lost) {
        let of = lost.get(&name).and_then(|of| design.features.get(*of)).map(|f| f.name.clone()).unwrap_or_default();
        let why = format!("depends on `{name}`, which was a size of {of} that an older SolidCraft doesn't read, and isn't any more");
        said.extend(drop_kept(design, &mut kept, &mut lost, (at, varying), &why));
    }
    name_the_nameless(design, &kept, &lost);
    said.extend(read_another_input(design, &lost));
    said
}

/// Drop the distances of the feature at `at`, or only those that vary (`varying`), for `why`: they and
/// their names go out of `kept`, and the names into `lost`. The warning.
fn drop_kept(design: &mut Document, kept: &mut Vec<Kept>, lost: &mut Lost, (at, varying): (usize, bool), why: &str) -> Option<String> {
    kept.retain(|sizes| {
        let goes = sizes.at == at && (sizes.varying || !varying);
        if goes {
            lose(lost, at, &sizes.saved);
        }
        !goes
    });
    let feature = design.features.get_mut(at)?;
    let dropped = if varying { drop_varying(&mut feature.kind, why) } else { drop_sizes(&mut feature.kind, why) };
    feature.param_names.truncate(feature.kind.inputs().len());
    Some(format!("{}: {dropped}", feature.name))
}

/// Add the names that sizes of the feature at `at` were saved under to `lost`.
fn lose(lost: &mut Lost, at: usize, saved: &SavedInputs) {
    for name in saved.names.iter().filter(|name| !name.is_empty()) {
        lost.entry(name.clone()).or_insert(at);
    }
}

/// Those of `kept` that read a name of `lost`, directly or through parameters and other inputs: the
/// feature's place in the timeline, whether only its sizes that vary do, and the lost name. Each feature
/// once. The names of those sizes go with them, so what reads them is among these too.
fn readers_of_lost(design: &Document, kept: &[Kept], lost: &Lost) -> Vec<(usize, bool, String)> {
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
    for (k, sizes) in kept.iter().enumerate() {
        let Some(feature) = design.features.get(sizes.at) else { continue };
        let Some(among) = sizes.among(feature) else { continue };
        for read in feature.kind.inputs().iter().take(among.end).skip(among.start).flat_map(|(_, e, _)| references(e)) {
            readers.entry(read).or_default().push(Reader::Sizes(k));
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
                Reader::Sizes(k) if dropped.insert(k) => {
                    let Some(sizes) = kept.get(k) else { continue };
                    // those that vary go with the feature's others; they are the next of `kept`
                    let beside = kept.get(k.saturating_add(1)).filter(|next| !sizes.varying && next.at == sizes.at);
                    for sizes in std::iter::once(sizes).chain(beside) {
                        follow.extend(sizes.names(design).map(|name| (name.to_owned(), from.clone())));
                    }
                    found.push((sizes.at, sizes.varying, from.clone()));
                }
                Reader::Sizes(_) => {}
            }
        }
    }
    // (all of a feature's before only those that vary)
    found.sort_by_key(|(at, varying, _)| (*at, *varying));
    found.dedup_by_key(|(at, ..)| *at);
    found
}

/// Name the sizes of `kept` whose own name is lost: a free name, and not a lost one, which what
/// reads it would take for the size it was.
fn name_the_nameless(design: &mut Document, kept: &[Kept], lost: &Lost) {
    let mut free = design.free_d_names().filter(|name| !lost.contains_key(name));
    for sizes in kept {
        let Some(feature) = design.features.get_mut(sizes.at) else { continue };
        let Some(among) = sizes.among(feature) else { continue };
        for name in feature.param_names.iter_mut().take(among.end).skip(among.start).filter(|name| name.is_empty()) {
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
fn name_as_saved(design: &mut Document, kept: &[Kept]) {
    if kept.is_empty() {
        return;
    }
    let mut taken: HashSet<String> = design.taken_names().chain(design.driven_names()).map(str::to_owned).collect();
    for sizes in kept {
        let Some(feature) = design.features.get_mut(sizes.at) else { continue };
        let Some(among) = sizes.among(feature) else { continue };
        if feature.param_names.len() < among.end {
            feature.param_names.resize(among.end, String::new());
        }
        for (slot, name) in feature.param_names.iter_mut().skip(among.start).zip(&sizes.saved.names) {
            if slot.is_empty() && taken.insert(name.clone()) {
                slot.clone_from(name);
            }
        }
    }
}

/// The features of `kept`, for their sizes that vary or for the others, with a length that isn't the same in the design's units as in the ones it
/// was saved in. An older build that changed the units left the lengths it reads as long as they were.
fn read_otherwise(design: &Document, kept: &[Kept], varying: bool) -> Vec<usize> {
    let elsewhere = |saved: &SavedInputs| saved.units != design.units;
    // (one save writes every note, so they all say the same units)
    let these: Vec<&Kept> = kept.iter().filter(|sizes| sizes.varying == varying && elsewhere(&sizes.saved)).collect();
    let Some(first) = these.first() else { return Vec::new() };
    let mut then = design.clone();
    then.units.clone_from(&first.saved.units);
    let (read_now, read_then) = (design.length_reader(), then.length_reader());
    let same = |e: &str| match (read_now(e), read_then(e)) {
        (Some(now), Some(then)) => (now - then).abs() <= 1e-9 * then.abs().max(1.0),
        (now, then) => now == then,
    };
    let reads_the_same = |i: usize| {
        let inputs = design.features.get(i).map(|feature| feature.kind.inputs()).unwrap_or_default();
        inputs.iter().filter(|(_, _, kind)| *kind == Kind::Length).all(|(_, e, _)| same(e))
    };
    these.into_iter().map(|sizes| sizes.at).filter(|at| !reads_the_same(*at)).collect()
}

/// [`settle`] one feature, `earlier` the features before it.
fn settle_one(feature: &mut Feature, earlier: &[Feature]) -> Option<String> {
    let stale = own(feature, earlier).is_some_and(|own| !own.as_saved());
    if stale {
        return Some(drop_sizes(&mut feature.kind, CHANGED));
    }
    if varying_is_stale(&feature.kind, earlier) {
        return Some(drop_varying(&mut feature.kind, CHANGED_VARYING));
    }
    take(&mut feature.kind, false);
    None
}

/// Why the distances of a feature changed around them are dropped, and those that vary beside others.
const CHANGED: &str = "changed in an older SolidCraft, which reads one size for the whole feature";
const CHANGED_VARYING: &str = "changed in an older SolidCraft, which reads no distance that varies across a face";

/// Drop the distances of a Surface Offset that vary, and the notes, for `why`. What to say of it.
fn drop_varying(kind: &mut FeatureKind, why: &str) -> String {
    let sizes = sizes_it_had(kind);
    take(kind, false);
    let mut so = "it builds as that version built it";
    if let FeatureKind::SurfaceOffset { face_distances, varying, .. } = kind {
        varying.clear();
        if !face_distances.is_empty() {
            so = "each face is moved by one distance";
        }
    }
    format!("{why}: {sizes} are dropped, and {so}")
}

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
/// every design counts those from 1, and nothing says which design they are of.
///
/// `varying_saved_with`: the same of a Surface Offset's distances that vary. A feature with neither
/// is not from a file (`timeline.inspect` has it so) and is taken at its word.
pub fn settle_recorded(feature: &mut Feature, saved_with: Option<SavedWith>, varying_saved_with: Option<VaryingSavedWith>) -> Option<String> {
    if saved_with.is_none() && varying_saved_with.is_none() {
        return None;
    }
    // A Surface Offset's picks and places are points on its sheet, which goes by its name in any design.
    let sheet = sheet_of_places(&feature.kind).map(|sheet| sheet_id(&sheet.0, &[]));
    if let FeatureKind::SurfaceOffset { distances_saved_with, varying_saved_with: with, .. } = &mut feature.kind {
        *distances_saved_with = saved_with.map(|with| SavedWith { sheet: None, ..with });
        *with = varying_saved_with;
        if let (Some(with), Some(sheet)) = (with, sheet) {
            with.settings.insert(SHEET.to_owned(), sheet);
        }
        return settle_one(feature, &[]);
    }
    let saved_with = saved_with?;
    let FeatureKind::Thicken { thickness, varying: Some(_), distances_saved_with, .. } = &mut feature.kind else { return None };
    let everywhere = shown(thickness);
    *distances_saved_with = Some(saved_with);
    let sizes = sizes_it_had(&feature.kind);
    take(&mut feature.kind, true);
    Some(format!(
        "{sizes} are dropped, and it is {everywhere} thick everywhere: they go with a sheet of the design it was saved in, and nothing says that this is that sheet; give them again with surface.thicken"
    ))
}

/// Take `raw`, a step's feature on its way through a design of its own, at its word: its distances
/// that vary say that they go with what the feature has. What the step itself said of them, for
/// [`settle_recorded`]; `Err` where that can't be read.
pub fn take_varying_note(raw: &mut Map<String, Value>) -> Result<Option<VaryingSavedWith>, serde_json::Error> {
    let said = raw.remove(VARYING_NOTE).map(serde_json::from_value::<Option<VaryingSavedWith>>).transpose()?.flatten();
    // (what isn't a feature is refused with the design)
    let kind: Option<FeatureKind> = if raw.contains_key("varying") { serde_json::from_value(Value::Object(raw.clone())).ok() } else { None };
    if let Some(note) = kind.as_ref().and_then(|kind| varying_with(kind, &[])) {
        raw.insert(VARYING_NOTE.into(), serde_json::to_value(note)?);
    }
    Ok(said)
}

/// Leave out of `raw`, a feature of a newer build's file, the distances [`settle`] dropped from
/// what was read of it (`known`): they were read, so they are not kept as something this build
/// can't read.
///
/// Only those. A note on a feature [`settle`] dropped nothing of goes with distances that this build
/// can't read: it goes back into the file with them, or a later build would take them for the
/// feature's whatever was changed here.
pub(crate) fn leave_out_dropped(raw: &mut Map<String, Value>, known: &Map<String, Value>) {
    for (kind, field, note) in READ {
        let given = raw.get(field).is_some_and(|given| !given.is_null() && given.as_array().is_none_or(|each| !each.is_empty()));
        if given && !known.contains_key(field) && raw.get("type").and_then(Value::as_str) == Some(kind) {
            raw.remove(note);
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
        let varying = varying_with(&feature.kind, earlier).map(|with| {
            let inputs = saved_inputs(feature, varying_sizes(&feature.kind), 0, &design.units);
            VaryingSavedWith { inputs: Some(inputs), ..with }
        });
        if let Some(note) = note {
            put_note(&mut feature.kind, note);
        }
        if let FeatureKind::SurfaceOffset { varying_saved_with, .. } = &mut feature.kind {
            *varying_saved_with = varying;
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
