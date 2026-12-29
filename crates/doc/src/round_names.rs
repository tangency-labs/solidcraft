//! The names of the faces of rounds that steps are made on, in a design an older build saved (#36528).
//!
//! Builds before #36528 could name a face beside a round as a piece of the round: the side of a post
//! as piece 6 of the round of its rim (`F4:blend(F1:bottom|F1:side)#6`). And builds cut a round into
//! other pieces, so a piece's number can be another piece's. Such a name then finds nothing, or
//! another face. As the design opens, before anything is edited, each such face is looked up on the
//! body saved before the step, and the step takes the name that the face with the same area in the
//! same place has now. From then on the step holds a name of this build, and it is looked up like
//! any other.
//!
//! The round corner between two strips of a Ruled Surface has such a name too, but no number in it: it
//! is told apart by the strip beside it. Builds before #41463 let that corner lean another way than its
//! strips, so its area can be a third smaller now. It is the same corner where its three points are
//! where they were ([`Stored::same_corner`]).
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_geom::Vec3Geom as _;

use crate::persistent_name::{Base, FaceName, Suffix};
use crate::{Document, Feature, FeatureKind, ModelBody, ModelState, naming};

/// How far, in mm, a point of a round may lie from the same round as another version of
/// SolidCraft fits it, and so how far the rim of one of its pieces may be moved.
const REFIT_TOL: f64 = 1e-3;
/// How far a face's area and place may be from the saved face's, in parts of its size, for the name
/// to be trusted where no face is the saved one: a step before may come out a little differently.
const ALIKE: f64 = 0.1;

/// The round a face is, or that a shell's inner wall was offset from.
fn round_of(name: &FaceName) -> Option<&FaceName> {
    let mut face = name;
    while let Base::Inner { offsets, .. } = &face.base {
        face = offsets;
    }
    face.is_blend().then_some(face)
}

/// Whether `name` is a piece of a round, told apart by the faces around it or by a number, or a
/// shell's inner wall of one: the names that can mean another face now.
fn of_a_piece(name: &str) -> bool {
    // Most names are no round's, and are told by this alone.
    if !name.contains("blend") || !name.contains('#') {
        return false;
    }
    let piece = |n: &FaceName| n.suffixes.iter().any(|s| matches!(s, Suffix::Piece(_) | Suffix::Numbered(_)));
    FaceName::parse(name).is_ok_and(|n| round_of(&n).is_some_and(|round| piece(round) || piece(&n)))
}

/// A face's area and centroid.
#[derive(Clone, Copy)]
struct Measure(f64, Vec3);

impl Measure {
    fn of(b: &ModelBody, face: usize) -> Option<Self> {
        let (area, centre) = b.body.face_centroid(face).ok()??;
        (area.is_finite() && area > 0.0 && centre.is_finite()).then_some(Self(area, centre))
    }

    /// Whether the two are one face as two builds fit it. Moving a face's rim by [`REFIT_TOL`]
    /// changes its area by that times the rim's length, which is never less than a circle's of the
    /// same area, `2 √(π area)`: that much is allowed.
    fn same(self, other: Self) -> bool {
        let rim = 2.0 * (std::f64::consts::PI * self.0).sqrt();
        (self.0 - other.0).abs() <= REFIT_TOL * rim && self.1.dist(other.1) <= 10.0 * REFIT_TOL
    }

    /// Whether the two are the same size in the same place to within [`ALIKE`].
    fn alike(self, other: Self) -> bool {
        (self.0 - other.0).abs() <= ALIKE * self.0 && self.1.dist(other.1) <= ALIKE * self.0.sqrt()
    }
}

/// A face name as a step stores it, with the point it was picked at and the body it was picked on,
/// where the step stores them too.
#[derive(Clone, Copy)]
struct Stored<'a> {
    name: &'a str,
    at: Option<Vec3>,
    on: Option<&'a str>,
}

impl Stored<'_> {
    /// What the face is called in `now`, the state that `was` is as an older build saved it (`None`
    /// where the file doesn't hold it). `None`: its name stays. `ruled`: the Ruled Surface steps whose
    /// saved result is older than this build's.
    fn now(self, was: Option<&ModelState>, now: &ModelState, ruled: &BTreeSet<u64>) -> Option<String> {
        let ask = || Some(format!("{}{}", naming::LEGACY_MARK, self.name));
        let Some(held) = was.map(|was| self.held(was)).filter(|held| !held.is_empty()) else { return self.at_its_point(now) };
        let mut found: BTreeSet<Option<String>> = BTreeSet::new();
        for (b, saved) in held {
            // A body that is not there now says nothing of the name.
            let at = now.bodies.iter().position(|n| n.name == b.name && !n.body.is_mesh())?;
            let body = now.bodies.get(at)?;
            let names = naming::face_names(body);
            let measured = |face: usize| Measure::of(body, face);
            let mut same = (0..names.len()).filter(|face| measured(*face).is_some_and(|m| saved.same(m)));
            found.insert(match (same.next(), same.next()) {
                (Some(face), None) => names.get(face).cloned(),
                _ => {
                    let hit = match self.at {
                        Some(p) => naming::locate_face_on_body(now, Some(&b.name), self.name, p),
                        None => naming::locate_one(now, Some(&b.name), self.name).ok(),
                    };
                    let still = hit.is_some_and(|hit| hit.body == at && measured(hit.face).is_some_and(|m| saved.alike(m)));
                    (still || self.same_corner(b, body, ruled)).then(|| self.name.to_owned())
                }
            });
        }
        let mut found = found.into_iter();
        match (found.next(), found.next()) {
            (Some(Some(name)), None) => (name != self.name).then_some(name),
            _ => ask(),
        }
    }

    /// Whether the name is that of a round corner of one of the steps `ruled`, each of the bodies `was`
    /// and `now` has one face of that name, and the two have the same three corner points: the end of
    /// the edge the strips hang off, and the strips' far ends beside it. A strip of another width or
    /// angle, or off other edges, has them elsewhere. Only the way the corner leans between them can
    /// then differ.
    fn same_corner(self, was: &ModelBody, now: &ModelBody, ruled: &BTreeSet<u64>) -> bool {
        let of_ruled = FaceName::parse(self.name).is_ok_and(|n| {
            matches!(&n.base, Base::Blend { feature, .. } if ruled.contains(&feature.0)) && matches!(n.suffixes.as_slice(), [Suffix::Piece(_)])
        });
        if !of_ruled {
            return false;
        }
        let points = |b: &ModelBody| {
            let names = naming::face_names(b);
            let mut named = names.iter().enumerate().filter(|(_, n)| *n == self.name).map(|(face, _)| face);
            let (Some(face), None) = (named.next(), named.next()) else { return None };
            let record = b.body.try_record().ok()?;
            let own = record.edges.iter().filter(|e| e.uses.iter().any(|u| u.face as usize == face));
            let ends: BTreeSet<usize> = own.flat_map(|e| e.vertices).map(|v| v as usize).collect();
            ends.into_iter().map(|v| b.body.vertex_point(v)).collect::<Option<Vec<Vec3>>>()
        };
        let (Some(was), Some(now)) = (points(was), points(now)) else { return false };
        was.len() == 3 && now.len() == 3 && was.iter().all(|p| now.iter().any(|q| p.dist(*q) <= REFIT_TOL))
    }

    /// The faces of `was` with this very name, one at most of each body, or else the one the name
    /// finds there, each with its body and measure.
    fn held(self, was: &ModelState) -> Vec<(&ModelBody, Measure)> {
        let mut held: Vec<(&ModelBody, usize)> = Vec::new();
        for b in was.bodies.iter().filter(|b| !b.body.is_mesh()) {
            let names = naming::face_names(b);
            let mut faces = names.iter().enumerate().filter(|(_, n)| *n == self.name).map(|(face, _)| face);
            if let (Some(face), None) = (faces.next(), faces.next()) {
                held.push((b, face));
            }
        }
        if let Some(on) = self.on
            && held.iter().any(|(b, _)| b.name == on)
        {
            held.retain(|(b, _)| b.name == on);
        }
        if held.is_empty()
            && let Some(hit) = self.at.and_then(|p| naming::locate_face_on_body(was, self.on, self.name, p))
            && let Some(b) = was.bodies.get(hit.body)
        {
            held.push((b, hit.face));
        }
        held.into_iter().filter_map(|(b, face)| Some((b, Measure::of(b, face)?))).collect()
    }

    /// The new name where the file doesn't hold the bodies the face was picked on. A point picked on
    /// a round is on no face the round was made between, for the round leaves such a face where it
    /// touches it. So where the point is on one face alone, which is no round and which only features
    /// of the name made, that face was picked. This is only for a name that finds nothing: one that
    /// finds a face keeps it, for a step before may have been changed since the pick, and then the
    /// point can be on any face.
    fn at_its_point(self, now: &ModelState) -> Option<String> {
        let p = self.at?;
        let wanted = FaceName::parse(self.name).ok()?;
        // The features alone don't tell a pattern's copies apart, and one may stand where another did.
        if wanted.suffixes.iter().any(|s| matches!(s, Suffix::Copy { .. })) {
            return None;
        }
        let features = wanted.features();
        let mut at: Vec<(usize, usize)> = Vec::new();
        for (i, b) in now.bodies.iter().enumerate().filter(|(_, b)| self.on.is_none_or(|on| b.name == on)) {
            // Not looked at, so whether another face holds the point is not known.
            if !b.body.is_mesh() && b.body.face_count() > crate::name_lookup::MAX_PROJECTION_RECOVERY_FACES {
                return None;
            }
            at.extend(crate::name_lookup::faces_at_saved_point(b, p).into_iter().map(|(face, _)| (i, face)));
        }
        let [(body, face)] = at.as_slice() else { return None };
        let names = naming::face_names(now.bodies.get(*body)?);
        let name = names.get(*face)?;
        let own = FaceName::parse(name).ok()?;
        if round_of(&own).is_some() || !own.features().iter().all(|f| features.contains(f)) {
            return None;
        }
        let elsewhere = naming::locate_face_on_body(now, self.on, self.name, p).is_some_and(|hit| (hit.body, hit.face) != (*body, *face));
        (!elsewhere).then(|| name.clone())
    }
}

/// What to call a stored face: `None` keeps its name.
type Rename<'a> = &'a mut dyn FnMut(Stored<'_>) -> Option<String>;

fn rename(name: &mut String, at: Option<Vec3>, on: Option<&str>, to: Rename<'_>) {
    if of_a_piece(name)
        && let Some(new) = to(Stored { name, at, on })
    {
        *name = new;
    }
}

/// Rename the faces of rounds in a value a step stores: the `name` of each reference to a face, and
/// the `face` of a joint origin's snap.
fn rename_in(v: &mut Value, to: Rename<'_>) {
    match v {
        Value::Object(o) => {
            let at = o.get("at").and_then(|at| serde_json::from_value::<Vec3>(at.clone()).ok());
            let on = o.get("body").and_then(Value::as_str).map(str::to_owned);
            let face = o.get("type").and_then(Value::as_str) == Some("face");
            for (key, x) in o.iter_mut() {
                match x {
                    Value::String(name) if key == "face" || (face && key == "name") => rename(name, at, on.as_deref(), &mut *to),
                    x => rename_in(x, &mut *to),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| rename_in(x, &mut *to)),
        _ => {}
    }
}

/// [`rename_in`] on a value of the design; one that holds no such name is left as it is.
fn rename_typed<T: serde::Serialize + serde::de::DeserializeOwned>(value: &mut T, to: Rename<'_>) {
    // The text alone tells nearly every step without one.
    let Ok(text) = serde_json::to_string(value) else { return };
    if !text.contains("blend(") {
        return;
    }
    let Ok(before) = serde_json::from_str::<Value>(&text) else { return };
    let mut after = before.clone();
    rename_in(&mut after, to);
    if after != before
        && let Ok(new) = serde_json::from_value(after)
    {
        *value = new;
    }
}

/// Rename the faces of rounds that `f` is made on.
fn rename_step(f: &mut Feature, to: Rename<'_>) {
    if f.face_names.iter().any(|n| of_a_piece(n)) {
        let (points, on) = (f.kind.face_points(), f.kind.face_body().map(str::to_owned));
        for (i, name) in f.face_names.iter_mut().enumerate() {
            rename(name, points.get(i).copied(), on.as_deref(), &mut *to);
        }
    }
    match &mut f.kind {
        FeatureKind::Import { .. } => {}
        FeatureKind::Sketch { plane, sketch } => {
            for link in &mut sketch.links {
                let (on, at) = match &link.source {
                    solidcraft_sketch::LinkSource::Face { body, at } => (Some(body.to_string()), Some(*at)),
                    _ => (None, None),
                };
                if let Some(name) = &mut link.face_name {
                    rename(name, at, on.as_deref(), &mut *to);
                }
            }
            rename_typed(plane, to);
        }
        kind => rename_typed(kind, to),
    }
}

/// Rename the faces of rounds that the design's joints, joint origins and face colours are on.
fn rename_on_result(doc: &mut Document, to: Rename<'_>) {
    let joints = doc.assembly.joints.iter_mut().flat_map(|j| [&mut j.a, &mut j.b]);
    for origin in joints.chain(doc.assembly.origins.iter_mut().map(|o| &mut o.origin)) {
        for name in origin.snap.face_names_mut() {
            rename(name, None, None, &mut *to);
        }
    }
    for look in &mut doc.appearances.faces {
        if let Some(name) = &mut look.name {
            rename(name, Some(look.point), Some(&look.body), &mut *to);
        }
    }
}

/// The faces a design's steps got other names for as it opened: the step (0 for the joints and
/// colours, which are on the finished bodies), the name an older build saved, and the name now.
pub type RenamedFaces = Vec<(u64, String, String)>;

impl Document {
    /// Whether anything in the design is on a piece of a round by its name.
    pub fn names_round_pieces(&self) -> bool {
        let mut any = false;
        let mut see = |_: Stored<'_>| {
            any = true;
            None
        };
        // Only the names are read: nothing is renamed, so the copies are dropped as they are.
        for f in self.features.iter().filter(|f| !matches!(f.kind, FeatureKind::Import { .. })) {
            rename_step(&mut f.clone(), &mut see);
        }
        let mut result = Self { assembly: self.assembly.clone(), appearances: self.appearances.clone(), ..Self::default() };
        rename_on_result(&mut result, &mut see);
        any
    }

    /// The faces of rounds that step `id` is made on (0: that the joints and colours are on) which
    /// have another name in `now`, the state before the step (0: the last state), than in `was`, that
    /// state as an older build saved it. `older`: the steps whose saved result is older than what this
    /// build makes ([`crate::SavedModel::made_by_older_kernel`]).
    pub fn renamed_round_pieces(&self, id: u64, was: Option<&ModelState>, now: &ModelState, older: &BTreeSet<u64>) -> RenamedFaces {
        let ruled: BTreeSet<u64> =
            self.features.iter().filter(|f| matches!(f.kind, FeatureKind::SurfaceRuled { .. }) && older.contains(&f.id)).map(|f| f.id).collect();
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        let mut see = |stored: Stored<'_>| {
            if let Some(new) = stored.now(was, now, &ruled) {
                names.insert(stored.name.to_owned(), new);
            }
            None
        };
        if id == 0 {
            let mut result = Self { assembly: self.assembly.clone(), appearances: self.appearances.clone(), ..Self::default() };
            rename_on_result(&mut result, &mut see);
        } else if let Some(f) = self.feature(id) {
            rename_step(&mut f.clone(), &mut see);
        }
        names.into_iter().map(|(old, new)| (id, old, new)).collect()
    }

    /// Give the steps of this design the new names of `renamed`. Whether that changed any.
    pub fn rename_round_pieces(&mut self, renamed: &[(u64, String, String)]) -> bool {
        let steps: BTreeSet<u64> = renamed.iter().map(|(id, ..)| *id).collect();
        let mut changed = false;
        for step in steps {
            let mut to = |stored: Stored<'_>| {
                let new = renamed.iter().find(|(id, old, _)| *id == step && old == stored.name).map(|(.., new)| new.clone());
                changed |= new.is_some();
                new
            };
            if step == 0 {
                rename_on_result(self, &mut to);
            } else if let Some(f) = self.feature_mut(step) {
                rename_step(f, &mut to);
            }
        }
        changed
    }
}
