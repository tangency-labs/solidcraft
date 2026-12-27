//! Distances of each pick's own, or that vary between places, and the older build that edits
//! around them.
//!
//! A feature that gives each of its picks a distance of its own, or one that varies
//! ([`crate::SizePlaces`]), saves them beside its one distance, which is all an older build reads.
//! That build keeps what it can't read and writes it back as it came ([`crate::newer_file`]),
//! whatever it did to the feature. Once the distance or the picks were changed there, the distances
//! it put back are of a feature that is gone: read again, they would win over the edit on every
//! pick but the first, or go to the wrong ones. Once a setting was changed that they are built by,
//! they may be ones the feature can't be built with (a thickness that varies, on a curved sheet),
//! where that build showed it with the one.
//!
//! So a design's file says what they go with, the one distance, the picks and those settings
//! ([`SavedWith`]), and they are read only with the same. Otherwise they are dropped with a
//! warning, and the feature builds as the build that changed it showed it. In an open design the
//! note is never there (`None`): it is written as the design is saved ([`features_in_file`]) and
//! taken out as it is read ([`settle`]), so no edit here has to keep it up.
//!
//! A thickness that varies is kept only where its sheets are surely the saved ones: made by the
//! same features of the same design. A feature given on its own, as a file has it (`timeline.add`),
//! doesn't say which design that is, so there it is dropped with a warning ([`settle_recorded`]).
//!
//! The places of a size that varies are picks as well, and are kept as the picks of the surface
//! tools are ([`FeatureKind::keeps_picks_on_bodies`]): each on a sheet, in the sheet's own frame, so
//! that it stays on it when the sheet's part moves. [`sheet_of_place`] says on which.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::constraint::values::distinct_points;
use cad_values::Vec3;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::expr::is_bare_number;
use crate::{BodyName, Expr, Feature, FeatureKind, Mat, Position, SizePlaces, apply_point};

/// The one distance, the picks and the settings that a feature's other distances were saved with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWith {
    pub distance: Expr,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Position>,
    /// The settings that decide whether, and how, the other distances are built, by the names and
    /// values the feature saves them with; one at its default is not named. A setting that goes
    /// with any distances (which side of the sheet) is not here.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
}

/// Nothing of it is the feature's: no input, reference or pick to walk.
impl crate::walk::Walk for SavedWith {}

/// The field a [`SavedWith`] is saved in.
const NOTE: &str = "distances_saved_with";
/// The field the sheets of a varying size's places are saved in ([`sheet_of_place`]).
const PLACES_ON: &str = "places_on";
/// The distances this build reads beside a feature's one: the kind of feature, by the name a file
/// has it under, and the field they are saved in.
const READ: [(&str, &str); 1] = [("thicken", "varying")];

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
            // The places are on these sheets, each in its sheet's own frame: an older build leaves
            // them as they are when it gives the feature other sheets, or moves a sheet to another
            // part, whose frame it is in from then on.
            let ids = |sheets: &[BodyName]| (!sheets.is_empty()).then(|| sheets.iter().map(|sheet| sheet_id(&sheet.0, earlier)).collect());
            let settings = [
                ("bodies", ids(bodies)),
                ("body_features", (!body_features.is_empty()).then(|| json!(body_features))),
                ("places_on", ids(places_on)),
            ];
            Some(Own {
                distance: thickness,
                picks: Vec::new(),
                settings: settings.into_iter().filter_map(|(name, value)| Some((name.to_owned(), value?))).collect(),
                by_distance: true,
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

/// The sheet place number `place` of a size that varies is kept on, in whose own frame its point is:
/// the one `places_on` names for it, or with none named the first of the feature's `bodies`. `None`
/// for a feature that names no body (its sheets are all another feature's).
pub fn sheet_of_place<'a>(places_on: &'a [BodyName], bodies: &'a [BodyName], place: usize) -> Option<&'a BodyName> {
    places_on.get(place).or_else(|| bodies.first())
}

/// What a feature on `bodies` saves as `places_on` for places kept on `sheets`, one for each: none
/// where they are all on the first of `bodies`.
pub fn named_sheets(sheets: Vec<BodyName>, bodies: &[BodyName]) -> Vec<BodyName> {
    if sheets.iter().all(|sheet| Some(sheet) == bodies.first()) { Vec::new() } else { sheets }
}

/// Give each place of `places` the point `to` has for it, from its number and the point it is at.
pub fn move_each_place(places: &mut SizePlaces, mut to: impl FnMut(usize, Vec3) -> Vec3) {
    let points = std::iter::once(&mut places.at).chain(places.then.iter_mut().map(|next| &mut next.at));
    for (place, at) in points.enumerate() {
        at.0 = to(place, at.0);
    }
}

/// The places of a size that varies, where `kind` keeps each on a sheet, and those sheets.
fn kept_places(kind: &mut FeatureKind) -> Option<(&mut SizePlaces, Vec<Option<BodyName>>)> {
    let FeatureKind::Thicken { bodies, varying: Some(varying), places_on, .. } = kind else { return None };
    let sheets = (0..=varying.then.len()).map(|place| sheet_of_place(places_on, bodies, place).cloned()).collect();
    Some((varying, sheets))
}

/// The sheets [`kept_places`] keeps the places of `kind` on, each once.
pub(crate) fn sheets_of_places(kind: &FeatureKind) -> Vec<&str> {
    let FeatureKind::Thicken { bodies, varying: Some(varying), places_on, .. } = kind else { return Vec::new() };
    let mut sheets: Vec<&str> = (0..=varying.then.len()).filter_map(|place| sheet_of_place(places_on, bodies, place)).map(|sheet| &**sheet).collect();
    sheets.sort_unstable();
    sheets.dedup();
    sheets
}

/// Move each place of a size that varies with the sheet it is kept on, by `moved(sheet)`; one on a
/// sheet that doesn't move stays. `false`, and nothing moved, for a feature that keeps none so.
pub(crate) fn move_places(kind: &mut FeatureKind, moved: &dyn Fn(&str) -> Option<Mat>) -> bool {
    let Some((places, sheets)) = kept_places(kind) else { return false };
    move_each_place(places, |place, at| {
        let by = sheets.get(place).and_then(Option::as_ref).and_then(|sheet| moved(sheet));
        by.map_or(at, |by| apply_point(&by, at))
    });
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
    let FeatureKind::Thicken { thickness, varying: Some(places), distances_saved_with, .. } = kind else { return (Vec::new(), 0) };
    let first = distances_saved_with.as_ref().map_or(thickness, |was| &was.distance);
    let sizes = std::iter::once(first).chain(places.then.iter().map(|next| &next.size));
    (sizes.take(NAMED).map(shown).collect(), places.then.len().saturating_add(1))
}

/// Take the note out of `kind`, and with `all` the distances it goes with.
fn take(kind: &mut FeatureKind, all: bool) {
    if let FeatureKind::Thicken { varying, places_on, distances_saved_with, .. } = kind {
        *distances_saved_with = None;
        if all {
            *varying = None;
            places_on.clear();
        }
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
pub fn settle_recorded(feature: &mut Feature, saved_with: SavedWith) -> Option<String> {
    let FeatureKind::Thicken { thickness, varying: Some(_), distances_saved_with, .. } = &mut feature.kind else { return None };
    let everywhere = shown(thickness);
    *distances_saved_with = Some(saved_with);
    let sizes = sizes_it_had(&feature.kind);
    take(&mut feature.kind, true);
    Some(format!(
        "{sizes} are dropped, and it is {everywhere} thick everywhere: they go with a sheet of the design it was saved in, and nothing says that this is that sheet; give them again with surface.thicken"
    ))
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
        let Some(note) = own(self.feature, self.earlier).map(|own| own.note()) else { return self.feature.serialize(serializer) };
        let mut noted = self.feature.clone();
        if let FeatureKind::Thicken { distances_saved_with, .. } = &mut noted.kind {
            *distances_saved_with = Some(note);
        }
        noted.serialize(serializer)
    }
}

#[cfg(test)]
#[path = "pick_distances_tests.rs"]
mod tests;
