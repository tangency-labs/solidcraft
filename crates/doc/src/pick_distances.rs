//! Distances of each pick's own, and the older build that edits around them.
//!
//! A feature that gives each of its picks a distance of its own saves them beside its one
//! `distance`, which is all an older build reads. That build keeps what it can't read and writes it
//! back as it came ([`crate::newer_file`]), whatever it did to the feature. Once the distance or the
//! picks were changed there, the distances it put back are of a feature that is gone: read again,
//! they would win over the edit on every pick but the first, or go to the wrong ones.
//!
//! So a design's file says what they go with, the one distance and the picks ([`SavedWith`]), and
//! they are read only with the same. Otherwise they are dropped with a warning, and the feature
//! builds as the build that changed it showed it. In an open design the note is never there
//! (`None`): it is written as the design is saved ([`serialize_features`]) and taken out as it is
//! read ([`settle`]), so no edit here has to keep it up.

use cad_values::Vec3;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};
use solidcraft_geom::Vec3Geom as _;

use crate::expr::is_bare_number;
use crate::{Expr, Feature, FeatureKind, Position};

/// The one distance and the picks that a feature's distances of its picks' own were saved with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWith {
    pub distance: Expr,
    pub picks: Vec<Position>,
}

/// Nothing of it is the feature's: no input, reference or pick to walk.
impl crate::walk::Walk for SavedWith {}

/// The field a [`SavedWith`] is saved in, and those that go with it.
const NOTE: &str = "distances_saved_with";
const FIELDS: [&str; 2] = ["edge_distances", "tapers"];

/// Two picks this near (mm) are one: a window gives a pick back through its body's placement,
/// which rounds.
const SAME_PICK: f64 = 1e-6;

/// A feature that gives its picks distances of their own, as it stands.
struct Own<'a> {
    distance: &'a Expr,
    picks: Vec<Vec3>,
    /// Whether the feature goes by a distance at all (an extension up to a target doesn't).
    by_distance: bool,
    saved_with: Option<&'a SavedWith>,
    /// Each saved pick's distance, as a message names it.
    each: Vec<String>,
}

/// `None` for a feature without distances of its picks' own.
fn own(kind: &FeatureKind) -> Option<Own<'_>> {
    match kind {
        FeatureKind::SurfaceExtend { edges, distance, edge_distances, tapers, distances_saved_with, up_to, .. }
            if !(edge_distances.is_empty() && tapers.is_empty()) =>
        {
            let saved_with = distances_saved_with.as_ref();
            let (first, count) = saved_with.map_or((distance, edges.len()), |was| (&was.distance, was.picks.len()));
            let each = (0..count).map(|i| {
                let start = shown(i.checked_sub(1).and_then(|k| edge_distances.get(k)).unwrap_or(first));
                match tapers.iter().find(|t| t.edge == i) {
                    Some(t) => format!("{start} to {}", shown(&t.end)),
                    None => start,
                }
            });
            Some(Own { distance, picks: crate::plain(edges), by_distance: up_to.is_none(), saved_with, each: each.collect() })
        }
        _ => None,
    }
}

/// Take the note out of `kind`, and with `all` the distances it goes with.
fn take(kind: &mut FeatureKind, all: bool) {
    if let FeatureKind::SurfaceExtend { edge_distances, tapers, distances_saved_with, .. } = kind {
        *distances_saved_with = None;
        if all {
            edge_distances.clear();
            tapers.clear();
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
        SavedWith { distance: self.distance.clone(), picks: self.picks.iter().copied().map(Position).collect() }
    }

    /// Whether the feature is still what its distances were saved with (one saved without a note
    /// is taken at its word).
    fn as_saved(&self) -> bool {
        self.saved_with.is_none_or(|was| {
            self.by_distance
                && shown(&was.distance) == shown(self.distance)
                && was.picks.len() == self.picks.len()
                && was.picks.iter().zip(&self.picks).all(|(a, b)| a.0.dist(*b) <= SAME_PICK)
        })
    }
}

/// Settle a feature just read: its note taken out, and its distances of its picks' own with it when
/// they are not the feature's any more. What to say of them, if so.
pub(crate) fn settle(kind: &mut FeatureKind) -> Option<String> {
    /// The most distances named.
    const NAMED: usize = 8;
    let stale = own(kind).filter(|own| !own.as_saved()).map(|mut own| {
        let more = own.each.len().saturating_sub(NAMED);
        own.each.truncate(NAMED);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        format!(
            "changed in an older SolidCraft, which can't read a distance for each pick: the ones it had ({}{more}) are dropped, and it builds as that version built it",
            own.each.join(", ")
        )
    });
    take(kind, stale.is_some());
    stale
}

/// Leave out of `raw`, a feature of a newer build's file, the distances [`settle`] dropped from
/// what was read of it (`known`): they were read, so they are not kept as something this build
/// can't read.
pub(crate) fn leave_out_dropped(raw: &mut Map<String, Value>, known: &Map<String, Value>) {
    if raw.contains_key(NOTE) && !known.contains_key(NOTE) {
        raw.remove(NOTE);
        for field in FIELDS {
            raw.remove(field);
        }
    }
}

/// `Document::features` as a file holds them: each with distances of its picks' own says what they
/// go with.
pub(crate) fn serialize_features<S: Serializer>(features: &[Feature], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(features.iter().map(Saved))
}

struct Saved<'a>(&'a Feature);

impl Serialize for Saved<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(note) = own(&self.0.kind).map(|own| own.note()) else { return self.0.serialize(serializer) };
        let mut noted = self.0.clone();
        if let FeatureKind::SurfaceExtend { distances_saved_with, .. } = &mut noted.kind {
            *distances_saved_with = Some(note);
        }
        noted.serialize(serializer)
    }
}

#[cfg(test)]
#[path = "pick_distances_tests.rs"]
mod tests;
