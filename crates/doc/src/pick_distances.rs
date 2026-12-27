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
//! note is never there (`None`): it is written as the design is saved ([`features_in_file`]) and
//! taken out as it is read ([`settle`]), so no edit here has to keep it up.
//!
//! Distances per face and those that vary across a face came in different versions, so a Surface
//! Offset's that vary say on their own what they go with ([`VaryingSavedWith`]): every face's
//! distance as well, which a build that reads those and not these may change, writing a new note of
//! its own for them, and the sheet their places are on. They are dropped where that isn't said, too:
//! a build wrote the feature that read them away.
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

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::constraint::values::distinct_points;
use cad_values::Vec3;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value, json};
use solidcraft_kernel::OffsetCorners;

use crate::expr::is_bare_number;
use crate::{BodyName, Expr, Feature, FeatureKind, Mat, Position};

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
    /// Whether the feature goes by a distance at all (an extension that goes up to a target doesn't).
    by_distance: bool,
    saved_with: Option<&'a SavedWith>,
}

/// `None` for a feature with one distance. `earlier`: the features before it in the design.
fn own<'a>(feature: &'a Feature, earlier: &[Feature]) -> Option<Own<'a>> {
    match &feature.kind {
        FeatureKind::Thicken { bodies, body_features, thickness, varying: Some(_), places_on, distances_saved_with, .. } => {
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
                by_distance: true,
                saved_with: distances_saved_with.as_ref(),
            })
        }
        FeatureKind::SurfaceOffset { faces, distance, face_distances, distances_saved_with, chain, corners, .. } if !face_distances.is_empty() => {
            Some(Own {
                distance,
                picks: crate::plain(faces),
                settings: offset_settings(*chain, *corners),
                by_distance: true,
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

/// A length as a message names it: a stored bare number is millimetres, whatever the design's units.
fn shown(e: &Expr) -> String {
    let e = e.trim();
    if is_bare_number(e) { format!("{e} mm") } else { e.to_string() }
}

impl Own<'_> {
    fn note(&self) -> SavedWith {
        SavedWith { distance: self.distance.clone(), picks: self.picks.iter().copied().map(Position).collect(), settings: self.settings.clone() }
    }

    /// Whether the feature is still what its distances were saved with (one saved without a note
    /// is taken at its word).
    fn as_saved(&self) -> bool {
        self.saved_with.is_none_or(|was| {
            self.by_distance
                && was.settings == self.settings
                && shown(&was.distance) == shown(self.distance)
                && was.picks.len() == self.picks.len()
                && was.picks.iter().zip(&self.picks).all(|(a, b)| !distinct_points(a.0, *b, SAME_PICK))
        })
    }
}

/// Settle the features of a design just read: the note of each taken out, and its distances but the
/// one with it when they are not the feature's any more. What to say of those dropped.
pub(crate) fn settle(features: &mut [Feature]) -> Vec<String> {
    let mut said = Vec::new();
    for i in 0..features.len() {
        let (earlier, rest) = features.split_at_mut(i);
        let Some(feature) = rest.first_mut() else { continue };
        said.extend(settle_one(feature, earlier).map(|dropped| format!("{}: {dropped}", feature.name)));
    }
    said
}

/// [`settle`] one feature, `earlier` the features before it.
fn settle_one(feature: &mut Feature, earlier: &[Feature]) -> Option<String> {
    let stale = own(feature, earlier).is_some_and(|own| !own.as_saved());
    if !stale && varying_is_stale(&feature.kind, earlier) {
        let sizes = sizes_it_had(&feature.kind);
        take(&mut feature.kind, false);
        if let FeatureKind::SurfaceOffset { varying, .. } = &mut feature.kind {
            varying.clear();
        }
        return Some(format!(
            "changed in an older SolidCraft, which reads no distance that varies across a face: {sizes} are dropped, and it builds as that version built it"
        ));
    }
    let said = stale.then(|| {
        let sizes = sizes_it_had(&feature.kind);
        format!(
            "changed in an older SolidCraft, which reads one size for the whole feature: {sizes} are dropped, and it builds as that version built it"
        )
    });
    take(&mut feature.kind, stale);
    said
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
        *distances_saved_with = saved_with;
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

/// A design's features as its file holds them, each with distances of its picks' own saying what
/// they go with. Every writer of a design's file goes through here: a feature written as it stands
/// in an open design has no note, and a file without one is taken at its word.
pub fn features_in_file(features: &[Feature]) -> impl Iterator<Item = FeatureInFile<'_>> {
    features.iter().enumerate().map(|(i, feature)| FeatureInFile { feature, earlier: features.get(..i).unwrap_or_default() })
}

/// `Document::features` as a file holds them ([`features_in_file`]).
pub(crate) fn serialize_features<S: Serializer>(features: &[Feature], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(features_in_file(features))
}

/// A feature that serializes as a design's file holds it ([`features_in_file`]).
pub struct FeatureInFile<'a> {
    pub feature: &'a Feature,
    earlier: &'a [Feature],
}

impl Serialize for FeatureInFile<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let note = own(self.feature, self.earlier).map(|own| own.note());
        let varying_note = varying_with(&self.feature.kind, self.earlier);
        if note.is_none() && varying_note.is_none() {
            return self.feature.serialize(serializer);
        }
        let mut noted = self.feature.clone();
        match &mut noted.kind {
            FeatureKind::Thicken { distances_saved_with, .. } => *distances_saved_with = note,
            FeatureKind::SurfaceOffset { distances_saved_with, varying_saved_with, .. } => {
                *distances_saved_with = note;
                *varying_saved_with = varying_note;
            }
            _ => {}
        }
        noted.serialize(serializer)
    }
}

#[cfg(test)]
#[path = "pick_distances_face_tests.rs"]
mod face_tests;
#[cfg(test)]
#[path = "pick_distances_tests.rs"]
mod tests;
