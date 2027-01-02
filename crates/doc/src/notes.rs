//! Notes: text anchored to a point in model space, drawn in the viewport as a small
//! screen-facing callout (#1631). Personal design documentation — reminders, decisions,
//! warnings — saved with the design, not collaboration. A note marked as part of the requirements
//! (#36559) is instead an instruction for whoever makes the part; every other note stays personal.
//!
//! A note belongs to a component (0, the root, for one saved before components had notes), and a
//! note written in Annotate mode lies on that mode's annotation plane (RFC 0025, §4.1): it is
//! listed under the plane, hidden with it and removed with it. It stays a screen-facing callout.
//!
//! A note's anchor may be linked to what it is about ([`NoteLink`], #34414): a face, an edge or a
//! corner by persistent name, or a body, a construction plane or a feature. The note then follows
//! it as the model changes. A link never moves to other geometry: one that is no longer found is
//! kept, and the note stays at its last good place, marked lost.

use cad_values::Vec3;
use serde::{Deserialize, Deserializer, Serialize};
use solidcraft_geom::prelude::*;

use crate::drawing::dimension::NoteFinder;
use crate::ids::ObjectId;
use crate::model_ref::{BodyPoint, ModelEdge, ModelFace, Status};
use crate::{Document, Mat, Model, PlaneRef, apply_point, mat_inverse};

/// Longest text a note may hold (characters).
pub const MAX_NOTE_CHARS: usize = 4000;

/// A note: an anchor point in model space (mm, design coordinates) and the text shown at
/// its projection. The callout always faces the screen because it is drawn in screen space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    #[serde(deserialize_with = "read_numbered_note_id")]
    pub id: ObjectId,
    /// The point the note is anchored to (design coordinates, mm).
    pub anchor: Vec3,
    /// The note's text (may span lines).
    pub text: String,
    /// Hidden notes are kept but not drawn (`browser.visibility` shows and hides them).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The component it belongs to (0 = the design's root).
    #[serde(default, skip_serializing_if = "is_root")]
    pub component: u64,
    /// The annotation plane it lies on, one of its component's, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// Part of the requirements: an instruction for whoever makes or checks the part. Off for a
    /// personal note, and for every note saved before notes had this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requirement: bool,
    /// The colour its callout is filled with; without one it has the panel's.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_color")]
    pub color: Option<NoteColor>,
    /// What the note follows; none, a point in space. `anchor` is then the last place it was
    /// found at, which is where a note whose link is lost stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<NoteLink>,
}

/// The colours a note can have, to tell important, open and done ones apart at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl NoteColor {
    /// Every colour, in the order they are offered.
    pub const ALL: [NoteColor; 6] = [NoteColor::Red, NoteColor::Orange, NoteColor::Yellow, NoteColor::Green, NoteColor::Blue, NoteColor::Purple];

    /// Its name in the commands and in a design file.
    pub fn name(self) -> &'static str {
        match self {
            NoteColor::Red => "red",
            NoteColor::Orange => "orange",
            NoteColor::Yellow => "yellow",
            NoteColor::Green => "green",
            NoteColor::Blue => "blue",
            NoteColor::Purple => "purple",
        }
    }

    pub fn from_name(name: &str) -> Option<NoteColor> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The full hue (sRGB); the callout's fill is mixed from it and the theme's panel.
    pub fn hue(self) -> [u8; 3] {
        match self {
            NoteColor::Red => [214, 69, 65],
            NoteColor::Orange => [230, 135, 40],
            NoteColor::Yellow => [235, 205, 50],
            NoteColor::Green => [70, 165, 85],
            NoteColor::Blue => [65, 130, 220],
            NoteColor::Purple => [150, 95, 205],
        }
    }
}

/// What a note's anchor is linked to. A reference's empty `path` is the design's own body or
/// feature; one in a component has the occurrences it is placed through, from the top.
///
/// A place on a body is kept in the frame the body was made in ([`Document::body_made_at`]), so the
/// note keeps its spot when the body is placed elsewhere, moved or turned by a Move, or moved to
/// another component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteLink {
    /// A face: the anchor is the point of it nearest `at`.
    Face { face: ModelFace, at: Vec3 },
    /// An edge: the anchor is `along` it, as a part of its length from its start (0 to 1). `at` is
    /// its last place on the body: once the edge is split, the note is on the piece nearest it.
    Edge { edge: ModelEdge, along: f64, at: Vec3 },
    /// A corner, and its last place on the body, `at`: once it is several, the note is on the
    /// nearest.
    Corner { point: BodyPoint, at: Vec3 },
    /// A body: the anchor is `offset` in the body's own frame.
    Body {
        body: String,
        /// The feature that made the body.
        origin_feature: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path: Vec<u64>,
        offset: Vec3,
    },
    /// A construction plane, by its feature: the anchor is `offset` from the plane's origin, along
    /// its x, its y and its normal.
    Plane {
        feature: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path: Vec<u64>,
        offset: Vec3,
    },
    /// Any other feature: the anchor is `offset` in the frame of the feature's component.
    Feature {
        feature: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path: Vec<u64>,
        offset: Vec3,
    },
}

impl NoteLink {
    /// What it links to, in a word: `face`, `edge`, `corner`, `body`, `plane` or `feature`.
    pub fn kind(&self) -> &'static str {
        match self {
            NoteLink::Face { .. } => "face",
            NoteLink::Edge { .. } => "edge",
            NoteLink::Corner { .. } => "corner",
            NoteLink::Body { .. } => "body",
            NoteLink::Plane { .. } => "plane",
            NoteLink::Feature { .. } => "feature",
        }
    }

    /// The body it names, when it names one.
    pub fn body(&self) -> Option<&str> {
        match self {
            NoteLink::Face { face, .. } => Some(&face.body),
            NoteLink::Edge { edge, .. } => Some(&edge.body),
            NoteLink::Corner { point, .. } => Some(&point.body),
            NoteLink::Body { body, .. } => Some(body),
            NoteLink::Plane { .. } | NoteLink::Feature { .. } => None,
        }
    }

    /// The body it names, for a rename to change.
    pub(crate) fn body_mut(&mut self) -> Option<&mut String> {
        match self {
            NoteLink::Face { face, .. } => Some(&mut face.body),
            NoteLink::Edge { edge, .. } => Some(&mut edge.body),
            NoteLink::Corner { point, .. } => Some(&mut point.body),
            NoteLink::Body { body, .. } => Some(body),
            NoteLink::Plane { .. } | NoteLink::Feature { .. } => None,
        }
    }

    /// The persistent name of its face or edge; a corner's edges, joined with `+`.
    pub fn name(&self) -> Option<String> {
        match self {
            NoteLink::Face { face, .. } => Some(face.name.clone()),
            NoteLink::Edge { edge, .. } => Some(edge.name.clone()),
            NoteLink::Corner { point, .. } => Some(point.edges.join("+")),
            NoteLink::Body { .. } | NoteLink::Plane { .. } | NoteLink::Feature { .. } => None,
        }
    }

    /// The feature that made the body it names, when it names one.
    pub fn body_maker(&self) -> Option<u64> {
        match self {
            NoteLink::Face { face, .. } => Some(face.origin_feature),
            NoteLink::Edge { edge, .. } => Some(edge.origin_feature),
            NoteLink::Corner { point, .. } => Some(point.origin_feature),
            NoteLink::Body { origin_feature, .. } => Some(*origin_feature),
            NoteLink::Plane { .. } | NoteLink::Feature { .. } => None,
        }
    }

    /// The feature it names (a construction plane is one).
    pub fn feature(&self) -> Option<u64> {
        match self {
            NoteLink::Plane { feature, .. } | NoteLink::Feature { feature, .. } => Some(*feature),
            _ => None,
        }
    }

    /// The occurrences what it links to is placed through, from the top.
    pub fn path(&self) -> &[u64] {
        match self {
            NoteLink::Face { face, .. } => &face.path,
            NoteLink::Edge { edge, .. } => &edge.path,
            NoteLink::Corner { point, .. } => &point.path,
            NoteLink::Body { path, .. } | NoteLink::Plane { path, .. } | NoteLink::Feature { path, .. } => path,
        }
    }

    fn body_maker_mut(&mut self) -> Option<&mut u64> {
        match self {
            NoteLink::Face { face, .. } => Some(&mut face.origin_feature),
            NoteLink::Edge { edge, .. } => Some(&mut edge.origin_feature),
            NoteLink::Corner { point, .. } => Some(&mut point.origin_feature),
            NoteLink::Body { origin_feature, .. } => Some(origin_feature),
            NoteLink::Plane { .. } | NoteLink::Feature { .. } => None,
        }
    }

    pub fn path_mut(&mut self) -> &mut Vec<u64> {
        match self {
            NoteLink::Face { face, .. } => &mut face.path,
            NoteLink::Edge { edge, .. } => &mut edge.path,
            NoteLink::Corner { point, .. } => &mut point.path,
            NoteLink::Body { path, .. } | NoteLink::Plane { path, .. } | NoteLink::Feature { path, .. } => path,
        }
    }
}

/// A colour this version doesn't know, whatever its form, leaves the note without one rather than refusing the design.
fn read_color<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<NoteColor>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_str().and_then(NoteColor::from_name))
}

/// How a note's link stands with the model now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkState {
    /// Found, or the note has no link.
    Ok,
    /// What it links to was split: the note is on the piece nearest its last place, and why.
    Split(String),
    /// Not found: the note is at its last good place, and why.
    Lost(String),
}

/// Where a note stands with the model now.
#[derive(Clone, Debug, PartialEq)]
pub struct NotePlace {
    pub anchor: Vec3,
    pub state: LinkState,
}

/// A linked note that is no longer at its saved place, and where it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovedNote {
    /// Its index in the design's notes.
    pub index: usize,
    pub anchor: Vec3,
    /// An edge's or a corner's: its place on the body.
    on_body: Option<Vec3>,
}

impl MovedNote {
    /// Save the place in `note`, the one it was found for.
    pub fn keep(&self, note: &mut Note) {
        note.anchor = self.anchor;
        if let (Some(on), Some(NoteLink::Edge { at, .. } | NoteLink::Corner { at, .. })) = (self.on_body, &mut note.link) {
            *at = on;
        }
    }
}

impl Document {
    /// What the point `at` lies on in `model` (this design's), to link a note to: a corner there,
    /// else the one edge it is on, else the one face. None when it lies on none of them: a point
    /// near a face, but not on it, stays a point. Every placement of a part is looked through, the
    /// first placements before the others.
    pub fn note_link_at(&self, model: &Model, at: Vec3) -> Option<NoteLink> {
        use crate::drawing::dimension::{CornerPick, EdgePick, ModelPoint};
        if !at.is_finite() {
            return None;
        }
        let paths = self.note_paths(model);
        for path in &paths {
            if let Ok(ModelPoint::Body(mut point)) = self.corner_reference(model, &CornerPick::Point(at), path) {
                self.name_placement(model, &point.body, point.origin_feature, &mut point.path);
                let at = self.on_body(model, &point.body, point.origin_feature, &point.path, at)?;
                return Some(NoteLink::Corner { point, at });
            }
        }
        for path in &paths {
            if let Ok(mut edge) = self.edge_reference(model, &EdgePick::Point(at), path) {
                let Some(along) = self.along_edge(model, &edge, at).filter(|t| t.is_finite()) else { continue };
                self.name_placement(model, &edge.body, edge.origin_feature, &mut edge.path);
                let at = self.on_body(model, &edge.body, edge.origin_feature, &edge.path, at)?;
                return Some(NoteLink::Edge { edge, along: along.clamp(0.0, 1.0), at });
            }
        }
        paths.iter().find_map(|path| {
            let mut face = self.face_reference(model, &EdgePick::Point(at), path).ok()?;
            self.name_placement(model, &face.body, face.origin_feature, &mut face.path);
            let state = model.state();
            let body = state.bodies.iter().find(|b| b.name == face.body && b.feature == face.origin_feature)?;
            let local = self.on_body(model, &face.body, face.origin_feature, &face.path, at)?;
            // The pick reaches a little way off a face; a note is linked only where it is on one.
            let (_, on) = NoteFinder::new(self, model).on_face(&face, local);
            on.filter(|p| p.dist(at) <= body.display_tol().max(1e-6)).map(|_| NoteLink::Face { face, at: local })
        })
    }

    /// A link to body `body` (as the design names it) placed through `path` (empty: its first
    /// placement), for a note anchored at `at`, or `offset` in the frame the body was made in.
    pub fn note_link_to_body(&self, model: &Model, body: &str, path: &[u64], place: LinkPlace) -> crate::Result<NoteLink> {
        let state = model.state();
        let found = state.bodies.iter().find(|b| b.name == body).ok_or_else(|| crate::DocError::Unknown(format!("body `{body}`")))?;
        let mut path = path.to_vec();
        self.name_placement(model, body, found.feature, &mut path);
        let frame = self.body_made_at(found, &path)?;
        Ok(NoteLink::Body { body: body.to_owned(), origin_feature: found.feature, path, offset: place.offset_in(&frame)? })
    }

    /// A link to feature `id`, a construction plane by its plane, for a note anchored as in
    /// [`Document::note_link_to_body`].
    pub fn note_link_to_feature(&self, model: &Model, id: u64, path: &[u64], place: LinkPlace) -> crate::Result<NoteLink> {
        let feature = self.feature(id).ok_or_else(|| crate::DocError::Unknown(format!("feature {id}")))?;
        let path = if path.is_empty() { self.first_path(feature.component) } else { path.to_vec() };
        let plane = matches!(feature.kind, crate::FeatureKind::ConstructionPlane { .. });
        let frame = self.note_feature_frame(model, id, &path, plane)?;
        let offset = place.offset_in(&frame)?;
        Ok(if plane { NoteLink::Plane { feature: id, path, offset } } else { NoteLink::Feature { feature: id, path, offset } })
    }

    /// Where `note` stands with `model` (this design's) now. For several, [`Document::note_places`].
    pub fn note_place(&self, model: &Model, note: &Note) -> NotePlace {
        self.find_note(&mut NoteFinder::new(self, model), model, note)
    }

    /// Where each of the design's notes stands with `model` (this design's) now, in their order.
    /// What the bodies hold is looked up once for all of them.
    pub fn note_places(&self, model: &Model) -> Vec<NotePlace> {
        let mut finder = NoteFinder::new(self, model);
        finder
            .measure_faces(self.notes.iter().filter_map(|n| if let Some(NoteLink::Face { face, at }) = &n.link { Some((face, *at)) } else { None }));
        self.notes.iter().map(|n| self.find_note(&mut finder, model, n)).collect()
    }

    fn find_note(&self, finder: &mut NoteFinder, model: &Model, note: &Note) -> NotePlace {
        let Some(link) = &note.link else { return NotePlace { anchor: note.anchor, state: LinkState::Ok } };
        // A body that is another component's now is found where that component is placed first.
        let there;
        let link = match self.placement_now(model, link) {
            None => link,
            Some(path) => {
                let mut now = link.clone();
                *now.path_mut() = path;
                there = now;
                &there
            }
        };
        let (status, at) = match link {
            NoteLink::Face { face, at } => finder.on_face(face, *at),
            NoteLink::Edge { edge, along, at } => finder.on_edge(edge, *along, *at),
            NoteLink::Corner { point, at } => finder.on_corner(point, *at),
            NoteLink::Body { body, origin_feature, path, offset } => finder.on_body(body, *origin_feature, path, *offset),
            NoteLink::Plane { feature, path, offset } | NoteLink::Feature { feature, path, offset } => {
                match crate::drawing::dimension::feature_status(self, model, *feature) {
                    Status::Ok => match self.note_feature_frame(model, *feature, path, matches!(link, NoteLink::Plane { .. })) {
                        Ok(frame) => (Status::Ok, Some(apply_point(&frame, *offset))),
                        Err(why) => (Status::lost(why.to_string()), None),
                    },
                    status => (status, None),
                }
            }
        };
        let kind = link.kind();
        match (status, at.filter(|p| p.is_finite())) {
            (Status::Ok | Status::Overridden, Some(anchor)) => NotePlace { anchor, state: LinkState::Ok },
            (Status::Ambiguous(_), Some(anchor)) => {
                NotePlace { anchor, state: LinkState::Split(format!("its {kind} was split: the note is on the nearest piece")) }
            }
            (status, _) => {
                let why = match status {
                    Status::Lost(why, _) | Status::Failed(why) | Status::Unmeasurable(why) => why,
                    Status::Suppressed => format!("a feature its {kind} depends on is suppressed or rolled back"),
                    Status::Ambiguous(_) => format!("its {kind} was split, and no piece is near the note"),
                    Status::Ok | Status::Overridden => format!("its {kind} has no place"),
                };
                NotePlace { anchor: note.anchor, state: LinkState::Lost(why) }
            }
        }
    }

    /// Each linked note's place now, for the ones that have moved from their saved one: what the
    /// design keeps, so a link lost later leaves its note at its last good place.
    pub fn moved_notes(&self, model: &Model) -> Vec<MovedNote> {
        let places = self.note_places(model);
        let linked = self.notes.iter().zip(places).enumerate().filter_map(|(i, (n, place))| Some((i, n, n.link.as_ref()?, place)));
        linked
            .filter(|(.., place)| !matches!(place.state, LinkState::Lost(_)))
            .filter_map(|(index, n, link, place)| {
                let on_body = match link {
                    NoteLink::Edge { at, .. } | NoteLink::Corner { at, .. } => {
                        let path = self.note_path(model, link);
                        self.on_body(model, link.body()?, link.body_maker()?, &path, place.anchor).filter(|now| now.dist(*at) > 1e-6)
                    }
                    _ => None,
                };
                (on_body.is_some() || place.anchor.dist(n.anchor) > 1e-9).then_some(MovedNote { index, anchor: place.anchor, on_body })
            })
            .collect()
    }

    /// The link of `note` with its place on its body, or its offset, where the note's anchor is. None
    /// when what it names is not found in `model` (this design's).
    pub fn note_link_at_anchor(&self, model: &Model, note: &Note) -> Option<NoteLink> {
        let mut note = note.clone();
        let link = note.link.as_mut()?;
        if let (Some(body), Some(feature)) = (link.body(), link.body_maker()) {
            let on = self.on_body(model, body, feature, link.path(), note.anchor)?;
            match link {
                NoteLink::Face { at, .. } | NoteLink::Edge { at, .. } | NoteLink::Corner { at, .. } => *at = on,
                NoteLink::Body { offset, .. } => *offset = on,
                NoteLink::Plane { .. } | NoteLink::Feature { .. } => {}
            }
        }
        let found = !matches!(self.note_place(model, &note).state, LinkState::Lost(_));
        note.link.filter(|_| found)
    }

    /// Body `body`, made by `feature`, was just moved to another component, where it is placed
    /// through `path`: the links to it are through that placement now. Their places on the body stay.
    pub fn move_note_links(&mut self, body: &str, feature: u64, path: &[u64]) {
        for link in self.notes.iter_mut().filter_map(|n| n.link.as_mut()) {
            if link.body() == Some(body) && link.body_maker() == Some(feature) {
                *link.path_mut() = path.to_vec();
            }
        }
    }

    /// An edit of `feature` takes the bodies `gone` away and gives their names to others it makes: the
    /// links to the ones gone name no maker now, so they are lost and never find those others.
    pub fn lose_note_links(&mut self, gone: &std::collections::BTreeSet<String>, feature: u64) {
        for link in self.notes.iter_mut().filter_map(|n| n.link.as_mut()) {
            if link.body().is_some_and(|body| gone.contains(body))
                && let Some(maker) = link.body_maker_mut().filter(|maker| **maker == feature)
            {
                *maker = 0;
            }
        }
    }

    /// The first placement of the body `link` names, when that body is in another component than the
    /// link's placement places: the step that moved it there was suppressed, say. None for a
    /// placement that still holds, or is gone.
    fn placement_now(&self, model: &Model, link: &NoteLink) -> Option<Vec<u64>> {
        let placed = self.occurrences.iter().find(|o| Some(&o.id) == link.path().last())?.component;
        let (name, feature) = (link.body()?, link.body_maker()?);
        let owner = self.model_body_component(model.state().bodies.iter().find(|b| b.name == name && b.feature == feature)?);
        (owner != placed).then(|| self.first_path(owner))
    }

    /// The placement `link` is found through now.
    pub fn note_path(&self, model: &Model, link: &NoteLink) -> Vec<u64> {
        self.placement_now(model, link).unwrap_or_else(|| link.path().to_vec())
    }

    /// The point `at`, in the design's frame, in the frame `body` was made in.
    fn on_body(&self, model: &Model, body: &str, feature: u64, path: &[u64], at: Vec3) -> Option<Vec3> {
        let state = model.state();
        let b = state.bodies.iter().find(|b| b.name == body && b.feature == feature)?;
        Some(apply_point(&mat_inverse(&self.body_made_at(b, path).ok()?)?, at))
    }

    /// The placements a point may lie on a body through: each component's first (an empty path),
    /// then every other placement of a component that has bodies.
    fn note_paths(&self, model: &Model) -> Vec<Vec<u64>> {
        let mut paths = vec![Vec::new()];
        if self.occurrences.is_empty() {
            return paths;
        }
        let owners: std::collections::BTreeSet<u64> = self.model_body_components(&model.state()).into_iter().filter(|c| *c != 0).collect();
        for owner in owners {
            let first = self.first_path(owner);
            paths.extend(self.component_placement_paths(owner).unwrap_or_default().into_iter().filter(|p| *p != first));
        }
        paths
    }

    /// The first placement of a body in a component, by its occurrences: an empty path would find
    /// another placement when that one is deleted.
    fn name_placement(&self, model: &Model, body: &str, feature: u64, path: &mut Vec<u64>) {
        if path.is_empty()
            && let Some(b) = model.state().bodies.iter().find(|b| b.name == body && b.feature == feature)
        {
            *path = self.first_path(self.model_body_component(b));
        }
    }

    /// The frame a link to feature `id` is in, in the design's: its component's placement, and in
    /// it a construction plane's own (its x, y and normal).
    fn note_feature_frame(&self, model: &Model, id: u64, path: &[u64], plane: bool) -> crate::Result<Mat> {
        let feature = self.feature(id).ok_or_else(|| crate::DocError::Unknown(format!("feature {id}")))?;
        let placed = crate::document::EmbossFace::component_frame(self, feature.component, path)?;
        if !plane {
            return Ok(placed);
        }
        let at = PlaneRef::Construction { feature: id.into(), placement: None };
        let on = self.resolve_plane_in(&self.evaluation_values(), &at, 0, feature.component, Some(&model.state()))?;
        Ok(crate::mat_mul(&placed, &crate::kernel::form_maths::from_frame(on.origin, [on.x, on.y, on.normal()])))
    }
}

/// Where a note is put on a body or feature it is linked to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LinkPlace {
    /// At a point, in the design's frame.
    At(Vec3),
    /// At an offset in the frame of what it is linked to.
    Offset(Vec3),
}

impl LinkPlace {
    fn offset_in(self, frame: &Mat) -> crate::Result<Vec3> {
        match self {
            LinkPlace::Offset(offset) => Ok(offset),
            LinkPlace::At(at) => {
                let back = mat_inverse(frame).ok_or_else(|| crate::DocError::Invalid("its placement has no inverse".into()))?;
                Ok(apply_point(&back, at))
            }
        }
    }
}

fn is_root(component: &u64) -> bool {
    *component == 0
}

// A note's or bend note's id loads only as a whole number, as before notes held an ObjectId: no
// version writes a text id yet. This refusal stays until the stage that gives notes random ids
// (#1017).
pub(crate) fn read_numbered_note_id<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<ObjectId, D::Error> {
    u64::deserialize(d).map(ObjectId::numbered)
}

impl Note {
    /// True when the text is usable: not empty and within [`MAX_NOTE_CHARS`].
    pub fn text_is_valid(text: &str) -> bool {
        !text.trim().is_empty() && text.chars().count() <= MAX_NOTE_CHARS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64) -> Note {
        Note {
            id: ObjectId::numbered(id),
            anchor: Vec3::new(1.0, 2.0, 3.0),
            text: format!("Check clearance here.\nLine {id}"),
            hidden: false,
            component: 0,
            plane: None,
            requirement: false,
            color: None,
            link: None,
        }
    }

    #[test]
    fn a_design_with_notes_survives_a_round_trip() {
        let mut doc = crate::Document::new("Noted");
        doc.notes.push(note(1));
        doc.notes.push(Note {
            id: ObjectId::numbered(2),
            anchor: Vec3::new(-4.0, 0.0, 6.5),
            text: "Adjust after the test print".into(),
            hidden: true,
            component: 3,
            plane: Some(7),
            requirement: true,
            color: Some(NoteColor::Green),
            link: Some(NoteLink::Edge {
                edge: ModelEdge { body: "Block".into(), origin_feature: 2, name: "e:top-front".into(), path: vec![4] },
                along: 0.25,
                at: Vec3::new(5.0, 0.0, 6.5),
            }),
        });
        let json = serde_json::to_string(&doc).unwrap();
        let back: crate::Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back, doc);
        assert_eq!(back.notes.len(), 2);
        assert!(back.notes[1].hidden);
        assert_eq!((back.notes[0].requirement, back.notes[1].requirement), (false, true));
        assert_eq!((back.notes[1].component, back.notes[1].plane), (3, Some(7)));
        assert_eq!((back.notes[0].color, back.notes[1].color), (None, Some(NoteColor::Green)));
        assert!(matches!(&back.notes[1].link, Some(NoteLink::Edge { along, .. }) if *along == 0.25));
    }

    #[test]
    fn a_note_color_this_version_does_not_know_opens_as_none() {
        for color in NoteColor::ALL {
            let saved = serde_json::to_value(Note { color: Some(color), ..note(1) }).unwrap();
            assert_eq!(saved["color"], color.name());
            assert_eq!(serde_json::from_value::<Note>(saved).unwrap().color, Some(color));
        }
        let mut saved = serde_json::to_value(note(1)).unwrap();
        assert!(saved.get("color").is_none(), "a note without a color saves as before");
        for unknown in [serde_json::json!("teal"), serde_json::json!([1, 2, 3]), serde_json::Value::Null] {
            saved["color"] = unknown;
            assert_eq!(serde_json::from_value::<Note>(saved.clone()).unwrap(), note(1));
        }
    }

    #[test]
    fn a_design_saved_before_notes_loads_with_none() {
        // An older design file: no `notes` key at all.
        let json = serde_json::to_string(&crate::Document::new("Old")).unwrap();
        let back: crate::Document = serde_json::from_str(&json).unwrap();
        assert!(back.notes.is_empty());
    }

    #[test]
    fn hidden_notes_are_not_written_when_they_are_visible() {
        let mut doc = crate::Document::new("Noted");
        doc.notes.push(note(1));
        let json = serde_json::to_string(&doc).unwrap();
        let saved = serde_json::to_value(&doc.notes[0]).unwrap();
        // The note's own saved fields, not the whole file: a design's other fields may carry the
        // word "hidden" (a pending format name, `format_pending`) without a hidden note being written.
        assert!(saved.get("hidden").is_none(), "a shown note saves as before");
        assert!(saved.get("component").is_none() && saved.get("plane").is_none(), "a root note on no plane saves as before");
        assert!(saved.get("link").is_none(), "a note at a point in space saves as before");
        assert!(serde_json::from_str::<crate::Document>(&json).unwrap().notes[0].text.starts_with("Check"));
    }

    /// #36559: a note is personal unless it says otherwise, and a personal one saves exactly the
    /// fields it always did.
    #[test]
    fn a_note_is_part_of_the_requirements_only_when_it_says_so() {
        let old = r#"{"id":1,"anchor":[1.0,2.0,3.0],"text":"Remember this"}"#;
        let loaded: Note = serde_json::from_str(old).unwrap();
        assert!(!loaded.requirement, "a note saved before is personal");
        assert_eq!(serde_json::to_string(&loaded).unwrap(), old, "and saves as it did");
        let required = Note { requirement: true, ..loaded };
        assert_eq!(serde_json::to_string(&required).unwrap(), r#"{"id":1,"anchor":[1.0,2.0,3.0],"text":"Remember this","requirement":true}"#);
    }

    #[test]
    fn note_text_must_be_non_empty_and_bounded() {
        assert!(Note::text_is_valid("Extra thickness added for strength."));
        assert!(!Note::text_is_valid("   "));
        assert!(!Note::text_is_valid(&"x".repeat(MAX_NOTE_CHARS + 1)));
        assert!(Note::text_is_valid(&"x".repeat(MAX_NOTE_CHARS)));
    }
}
