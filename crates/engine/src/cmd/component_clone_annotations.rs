//! The annotation planes, dimensions, datums, tolerance frames and notes of a copied component: its copy has its own,
//! on its own faces and edges and as far from them as the original's are (#42642).
use super::{CMD, FrozenBodyInfo, Mat, Result, Session, bad, cloned_path};
use crate::cmd::annotation_check::measures_askew;
use crate::cmd::notes::MAX_NOTES;
use solidcraft_doc::annotations::{AnnotationPlane, MAX_PLANES, ModelControls, ModelDatum, ModelFrame, PlaneSource};
use solidcraft_doc::model_ref::{BodyPoint, ModelEdge, ModelFace, Status};
use solidcraft_doc::notes::{Note, NoteLink};
use solidcraft_doc::{Document, FaceMap, FeatureKind, ModelState, PlaneRef};
use solidcraft_sketch::{Link, Sketch};
use std::collections::{BTreeMap, BTreeSet};

/// What the copy of a component has in place of what the component has.
pub(super) struct CopyMaps<'a> {
    pub(super) source: &'a Document,
    /// The copied component, the placement of its copy, and the component copied into (Break Link).
    pub(super) component: u64,
    pub(super) clone_path: &'a [u64],
    pub(super) into: Option<u64>,
    pub(super) other_design: bool,
    /// The source's units and parameter values, where this design has other units.
    pub(super) other_units: Option<&'a (String, BTreeMap<String, solidcraft_doc::expr::Value>)>,
    pub(super) source_roots: &'a BTreeSet<u64>,
    pub(super) components: &'a BTreeMap<u64, u64>,
    pub(super) occurrences: &'a BTreeMap<u64, u64>,
    pub(super) features: &'a BTreeMap<u64, u64>,
    pub(super) bodies: &'a BTreeMap<String, String>,
    pub(super) parameters: &'a BTreeMap<String, String>,
    /// The bodies an import stands in for.
    pub(super) frozen: &'a BTreeMap<String, FrozenBodyInfo>,
    /// The source's model.
    pub(super) state: &'a ModelState,
}

impl CopyMaps<'_> {
    /// The new component that stands for `component`. One copied into keeps what it has.
    pub(super) fn new_component(&self, component: u64) -> Option<u64> {
        self.components.get(&component).copied().filter(|new| self.into != Some(*new))
    }

    fn path(&self, path: &[u64]) -> Result<Vec<u64>> {
        cloned_path(self.source, path, self.component, self.clone_path, self.occurrences)
    }

    /// `plane`, which an image or annotations of the component lie on, on the copy in `doc`. Refused
    /// where it lies on something that was not copied.
    pub(super) fn plane(&self, doc: &Document, plane: &PlaneRef) -> Result<PlaneRef> {
        let placements = solidcraft_doc::ClonePlacements {
            occurrences: self.occurrences,
            source_roots: self.source_roots,
            root_path: self.clone_path,
            doc,
            same_document: !self.other_design,
        };
        let mut copy = plane.clone();
        // Offsets typed in another design's units keep them.
        if let Some((units, values)) = self.other_units {
            let mut kind = FeatureKind::Sketch { plane: copy, sketch: Default::default() };
            crate::cmd::clipboard_foreign::keep_length_units(&mut kind, units, values);
            let FeatureKind::Sketch { plane, .. } = kind else { return Err(bad(CMD, "image plane")) };
            copy = plane;
        }
        solidcraft_doc::remap_plane_clone(&mut copy, self.features, self.bodies, self.parameters, Some(&placements))
            .map_err(|e| bad(CMD, e.to_string()))?;
        if let (Some(anchor), Some(original)) = (crate::cmd::sketch::face::anchor_mut(&mut copy), crate::cmd::sketch::face::anchor(plane)) {
            anchor.component =
                *self.components.get(&original.component).ok_or_else(|| bad(CMD, "anchored source component is outside copied graph"))?;
            anchor.path = self.path(&original.path)?;
            anchor.author_path = self.path(&original.author_path)?;
        }
        Ok(copy)
    }

    /// How the copy in `doc` stands from the original: from its placement at `path`, or from its first. `places` are the
    /// source's stored placements, which picked points are read in.
    fn motion(&self, doc: &Document, places: &[(u64, Vec<u64>, Mat)], component: u64, path: &[u64]) -> Option<Mat> {
        let new = *self.components.get(&component)?;
        let first = self.source.first_path(component);
        let mut at: Vec<_> = places.iter().filter(|(c, p, _)| *c == component && (path.is_empty() || p.as_slice() == path)).collect();
        at.sort_by_key(|(_, p, _)| *p != first);
        at.into_iter().find_map(|(_, p, was)| {
            let now = doc.path_transform(new, &self.path(p).ok()?)?;
            Some(solidcraft_doc::mat_mul(&now, &solidcraft_doc::mat_inverse(was)?))
        })
    }

    /// The copy of the face or edge `name` of `body`, which feature `maker` made: its body, that body's feature, its
    /// name and its path. `None` where the body was not copied, or has no such face now.
    fn topology(&self, body: &str, maker: u64, name: &str, path: &[u64]) -> Option<(String, u64, String, Vec<u64>)> {
        let copy = self.bodies.get(body)?.clone();
        let path = if path.is_empty() { Vec::new() } else { self.path(path).ok()? };
        let (maker, name) = match self.frozen.get(body).filter(|base| base.maker == maker) {
            Some(base) => (base.import_id, solidcraft_doc::remap_topology_faces(name, self.features, self.bodies, &base.face_map).ok()?),
            None => (*self.features.get(&maker)?, solidcraft_doc::remap_topology(name, self.features, self.bodies)),
        };
        Some((copy, maker, name, path))
    }

    /// The copy of `face`, and how far its copy is from it.
    fn face(&self, doc: &Document, places: &[(u64, Vec<u64>, Mat)], face: &ModelFace) -> Option<(ModelFace, Mat)> {
        let (body, origin_feature, name, path) = self.topology(&face.body, face.origin_feature, &face.name, &face.path)?;
        let motion = self.motion(doc, places, self.source.body_component(&face.body, face.origin_feature), &face.path)?;
        Some((ModelFace { body, origin_feature, name, path }, motion))
    }

    /// The copy of the sketch of `plane`, whose dimensions read the copies of what the original's read. One that measures
    /// to something outside the copy is not in it. `stood` is where the part of the copy stands, for a plane on a face.
    fn sketch(&self, plane: &AnnotationPlane, stood: Option<Mat>) -> Sketch {
        let mut sketch = plane.sketch.clone();
        sketch.plane_placement = stood;
        let faces: BTreeMap<&str, &FaceMap> = self.frozen.iter().map(|(body, base)| (body.as_str(), &base.face_map)).collect();
        let mut outside = BTreeSet::new();
        for link in &mut sketch.links {
            let copied = solidcraft_doc::remap_link_clone(link, self.features, self.bodies, &faces).and_then(|()| self.place_link(link));
            if copied.is_err() {
                outside.insert(link.id.clone());
            }
            // It tells whether the history that placed the source is still the one the link was read with.
            link.read_planes = None;
        }
        if !outside.is_empty() {
            let is_outside = |link: Option<&String>| link.is_some_and(|link| outside.contains(link));
            let curves: Vec<usize> = (0..sketch.curves.len()).filter(|i| is_outside(sketch.curves.get(*i).and_then(|c| c.link.as_ref()))).collect();
            sketch.remove_curves(&curves);
            let points: Vec<usize> = (0..sketch.points.len()).filter(|i| is_outside(sketch.points.get(*i).and_then(|p| p.link.as_ref()))).collect();
            sketch.remove_points(&points);
            sketch.links.retain(|link| !outside.contains(&link.id));
        }
        // The names under which expressions read measured values are the original's.
        for constraint in &mut sketch.constraints {
            constraint.driven_param = None;
        }
        sketch
    }

    /// The placements that a link to another part inside the copy was made between, in the copy.
    fn place_link(&self, link: &mut Link) -> solidcraft_doc::Result<()> {
        let Some(placement) = &mut link.placement else { return Ok(()) };
        let copied = |path: &[u64]| self.path(path).map_err(|e| solidcraft_doc::DocError::Invalid(e.to_string()));
        let source = copied(&placement.source)?;
        if !placement.author.is_empty() {
            placement.author = copied(&placement.author)?;
        }
        placement.source = source;
        Ok(())
    }

    /// The copy of `controls`, on the plane whose copied sketch is `sketch`.
    fn controls(&self, doc: &Document, places: &[(u64, Vec<u64>, Mat)], sketch: &Sketch, controls: &ModelControls) -> Option<ModelControls> {
        match controls {
            ModelControls::Face { face, at } => {
                let (face, motion) = self.face(doc, places, face)?;
                Some(ModelControls::Face { face, at: solidcraft_doc::apply_point(&motion, *at) })
            }
            ModelControls::Edge { edge, along } => {
                let (body, origin_feature, name, path) = self.topology(&edge.body, edge.origin_feature, &edge.name, &edge.path)?;
                Some(ModelControls::Edge { edge: ModelEdge { body, origin_feature, name, path }, along: *along })
            }
            // A dimension keeps its id, which is its sketch's own.
            ModelControls::Dimension { constraint } => sketch.constraints.iter().any(|c| c.id == *constraint).then(|| controls.clone()),
        }
    }

    /// The component that what a note is linked to is in.
    fn link_component(&self, link: &NoteLink) -> Option<u64> {
        match (link.body(), link.body_maker()) {
            (Some(body), Some(maker)) => Some(self.source.body_component(body, maker)),
            _ => self.source.feature(link.feature()?).map(|f| f.component),
        }
    }

    /// The copy of what a note is linked to, where that was copied too. Its place on the body is settled once the
    /// copy is evaluated ([`settle_links`]).
    fn link(&self, link: &NoteLink) -> Option<NoteLink> {
        let path_of = |path: &[u64]| if path.is_empty() { Some(Vec::new()) } else { self.path(path).ok() };
        Some(match link {
            NoteLink::Face { face, at } => {
                let (body, origin_feature, name, path) = self.topology(&face.body, face.origin_feature, &face.name, &face.path)?;
                NoteLink::Face { face: ModelFace { body, origin_feature, name, path }, at: *at }
            }
            NoteLink::Edge { edge, along, at } => {
                let (body, origin_feature, name, path) = self.topology(&edge.body, edge.origin_feature, &edge.name, &edge.path)?;
                NoteLink::Edge { edge: ModelEdge { body, origin_feature, name, path }, along: *along, at: *at }
            }
            NoteLink::Corner { point, at } => {
                let copy = |name: &String| self.topology(&point.body, point.origin_feature, name, &point.path);
                let edges = point.edges.iter().map(|name| copy(name).map(|(.., name, _)| name)).collect::<Option<Vec<_>>>()?;
                let (body, origin_feature, _, path) = copy(point.edges.first()?)?;
                NoteLink::Corner { point: BodyPoint { body, origin_feature, edges, path, ..point.clone() }, at: *at }
            }
            NoteLink::Body { body, origin_feature, path, offset } => {
                let maker = match self.frozen.get(body).filter(|base| base.maker == *origin_feature) {
                    Some(base) => base.import_id,
                    None => *self.features.get(origin_feature)?,
                };
                NoteLink::Body { body: self.bodies.get(body)?.clone(), origin_feature: maker, path: path_of(path)?, offset: *offset }
            }
            NoteLink::Plane { feature, path, offset } => {
                NoteLink::Plane { feature: *self.features.get(feature)?, path: path_of(path)?, offset: *offset }
            }
            NoteLink::Feature { feature, path, offset } => {
                NoteLink::Feature { feature: *self.features.get(feature)?, path: path_of(path)?, offset: *offset }
            }
        })
    }
}

/// The start of a note's text, to name it by.
fn note_name(note: &Note) -> String {
    let text: String = note.text.lines().next().unwrap_or_default().chars().take(40).collect();
    format!("the note \"{text}\"")
}

fn stays(what: &str) -> String {
    format!("{what} stays with the original: what it is on could not be copied")
}

fn frame_name(frame: &ModelFrame, plane: &str) -> String {
    format!("the {} frame on {plane}", frame.characteristic.text())
}

fn datum_name(datum: &ModelDatum, plane: &str) -> String {
    format!("datum {} on {plane}", datum.letters)
}

fn dimension_name(id: &str, plane: &str) -> String {
    format!("dimension {id} on {plane}")
}

/// The ids of the dimensions in `sketch`.
fn dimensions(sketch: &Sketch) -> impl Iterator<Item = &str> {
    sketch.constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| c.id.as_str())
}

/// Give the copy in `scratch` its annotation planes with their dimensions, datums and frames, its notes and its standard.
/// Datum letters stay: each component has its own. Returns what stays with the original, as notices.
pub(super) fn copy(scratch: &mut Session, maps: &CopyMaps<'_>) -> Result<Vec<String>> {
    let source = maps.source;
    let mut left = Vec::new();
    let (mut planes_past_limit, mut notes_past_limit) = (0, 0);
    let mut planes: BTreeMap<u64, u64> = BTreeMap::new();
    let copied = |component: u64| maps.new_component(component).is_some();
    if !source.annotations.planes.iter().any(|p| copied(p.component))
        && !source.annotations.standards.keys().any(|c| copied(*c))
        && !source.notes.iter().any(|n| copied(n.component))
    {
        return Ok(left);
    }
    let places = source.placements();
    for (old, new) in maps.components.iter().filter(|(old, _)| copied(**old)) {
        // Without a choice of its own a component reads its design's units, which can be others here.
        let used = source.annotations.standard_in_use(*old, &source.units);
        let read = source.annotations.planes.iter().any(|p| p.component == *old);
        if source.annotations.standards.contains_key(old) || read && scratch.doc.annotations.standard_in_use(*new, &scratch.doc.units) != used {
            scratch.doc_mut().annotations.standards.insert(*new, used);
        }
    }
    for plane in &source.annotations.planes {
        let Some(component) = maps.new_component(plane.component) else { continue };
        let on = match &plane.on {
            PlaneSource::Plane { plane } => maps.plane(&scratch.doc, plane).ok().map(|plane| (PlaneSource::Plane { plane }, None)),
            PlaneSource::Face { face: on, plane: at, offset_mm } => maps.face(&scratch.doc, &places, on).and_then(|(face, motion)| {
                // The part of the copy's plane stood as far from the original's as the plane is. An older version
                // didn't say where that one stood: where it stands now, when it is known to have been turned already.
                let original = match plane.sketch.plane_placement {
                    Some(stood) => stood,
                    None if measures_askew(source, maps.state, plane) == Some(true) => source.annotated_part_placement(plane.component, on).ok()?,
                    None => solidcraft_doc::IDENTITY,
                };
                let stood = solidcraft_doc::exact_placement(&solidcraft_doc::mat_mul(&motion, &original))?;
                let stood = Some(stood).filter(|stood| !solidcraft_doc::is_identity(stood));
                Some((PlaneSource::Face { face, plane: solidcraft_doc::map_plane(&motion, at)?, offset_mm: *offset_mm }, stood))
            }),
        };
        let Some((on, stood)) = on else {
            left.push(stays(&format!("annotation plane {}, with what is on it,", plane.name)));
            continue;
        };
        if scratch.doc.annotations.planes.len() >= MAX_PLANES {
            planes_past_limit += 1;
            continue;
        }
        let sketch = maps.sketch(plane, stood);
        let kept: BTreeSet<&str> = dimensions(&sketch).collect();
        left.extend(dimensions(&plane.sketch).filter(|id| !kept.contains(id)).map(|id| stays(&dimension_name(id, &plane.name))));
        if !kept.is_empty() && measures_askew(source, maps.state, plane) == Some(true) {
            left.push(format!(
                "the dimensions on {} can read other lengths on the original: an older version put that plane on it when it stood turned",
                plane.name
            ));
        }
        // Each field by name: another kind of record on a plane has ids and faces to map here too.
        let mut copy = AnnotationPlane {
            id: scratch.doc_mut().allocate_id()?,
            component,
            name: plane.name.clone(),
            on,
            sketch,
            frames: Vec::new(),
            datums: Vec::new(),
            hidden: plane.hidden,
        };
        for datum in &plane.datums {
            match maps.controls(&scratch.doc, &places, &copy.sketch, &datum.controls) {
                Some(controls) => copy.datums.push(ModelDatum { id: scratch.doc_mut().allocate_id()?, controls, ..datum.clone() }),
                None => left.push(stays(&datum_name(datum, &plane.name))),
            }
        }
        for frame in &plane.frames {
            match maps.controls(&scratch.doc, &places, &copy.sketch, &frame.controls) {
                Some(controls) => copy.frames.push(ModelFrame { id: scratch.doc_mut().allocate_id()?, controls, ..frame.clone() }),
                None => left.push(stays(&frame_name(frame, &plane.name))),
            }
        }
        planes.insert(plane.id, copy.id);
        scratch.doc_mut().annotations.planes.push(copy);
    }
    for note in &source.notes {
        let Some(component) = maps.new_component(note.component) else { continue };
        // A linked note stands on the placement it is linked through.
        let linked = note.link.as_ref().and_then(|link| maps.motion(&scratch.doc, &places, maps.link_component(link)?, link.path()));
        let Some(motion) = linked.or_else(|| maps.motion(&scratch.doc, &places, note.component, &[])) else {
            left.push(stays(&note_name(note)));
            continue;
        };
        if scratch.doc.notes.len() >= MAX_NOTES {
            notes_past_limit += 1;
            continue;
        }
        let link = note.link.as_ref().and_then(|link| maps.link(link));
        if note.link.is_some() && link.is_none() {
            left.push(stays(&format!("the link of {}", note_name(note))));
        }
        let copy = Note {
            id: scratch.doc_mut().new_object_id()?,
            anchor: solidcraft_doc::apply_point(&motion, note.anchor),
            text: note.text.clone(),
            hidden: note.hidden,
            color: note.color,
            component,
            // A note whose plane stays is the component's.
            plane: note.plane.and_then(|id| planes.get(&id).copied()),
            link,
        };
        scratch.doc_mut().notes.push(copy);
    }
    // A full design still gets the part, or its history (Break Link): only these stay.
    if planes_past_limit > 0 {
        left.push(past_limit(planes_past_limit, "annotation plane", MAX_PLANES));
    }
    if notes_past_limit > 0 {
        left.push(past_limit(notes_past_limit, "note", MAX_NOTES));
    }
    Ok(left)
}

/// The notice that `count` of `what` have no room beside those the design has.
fn past_limit(count: usize, what: &str, most: usize) -> String {
    let (what_stays, stay) = if count == 1 { (what.to_string(), "stays") } else { (format!("{what}s"), "stay") };
    format!("{count} {what_stays} {stay} with the original: a design has at most {most} {what}s")
}

/// Put the links of the notes copied, from place `from` on, where the notes are on the copy's own bodies, evaluated now:
/// one that an import stands in for was made in another frame. A link that is not found is let go and returned as a
/// notice, the note a point in space.
pub(super) fn settle_links(scratch: &mut Session, from: usize) -> Vec<String> {
    let mut left = Vec::new();
    let mut settled = Vec::new();
    for (i, note) in scratch.doc.notes.iter().enumerate().skip(from) {
        if note.link.is_none() {
            continue;
        }
        let link = scratch.doc.note_link_at_anchor(&scratch.model, note);
        if link.is_none() {
            left.push(stays(&format!("the link of {}", note_name(note))));
        }
        settled.push((i, link));
    }
    if !settled.is_empty() {
        let notes = &mut scratch.doc_mut().notes;
        for (i, link) in settled {
            if let Some(note) = notes.get_mut(i) {
                note.link = link;
            }
        }
    }
    left
}

/// Take away what the copy, evaluated now, does not have a face or an edge for, on its planes from place `from` on, and
/// return it as notices: a copy starts with no lost annotation. A frame whose own datum stayed with the original is
/// kept and named. `components` are the copies of the components of `source`.
pub(super) fn drop_lost(scratch: &mut Session, from: usize, source: &Document, components: &BTreeMap<u64, u64>) -> Vec<String> {
    let mut left = Vec::new();
    let mut kept = Vec::new();
    let mut gone = BTreeSet::new();
    for plane in scratch.doc.annotations.planes.iter().skip(from) {
        if !matches!(scratch.doc.annotation_plane_status(&scratch.model, plane), Status::Ok) {
            left.push(stays(&format!("annotation plane {}, with what is on it,", plane.name)));
            gone.insert(plane.id);
            continue;
        }
        let mut copy = plane.clone();
        if dimensions(&plane.sketch).next().is_some() {
            let now = crate::cmd::annotation::plane_now(scratch, plane);
            copy.sketch.constraints.retain(|c| {
                !(c.kind.is_dimension() && now.is_lost(&c.id)) || {
                    left.push(stays(&dimension_name(&c.id, &plane.name)));
                    false
                }
            });
        }
        // (a datum on a dimension that went goes with it)
        let measured = copy.clone();
        let found = |controls: &ModelControls| matches!(scratch.doc.model_controls_status(&scratch.model, &measured, controls), Status::Ok);
        copy.datums.retain(|datum| {
            found(&datum.controls) || {
                left.push(stays(&datum_name(datum, &plane.name)));
                false
            }
        });
        copy.frames.retain(|frame| {
            found(&frame.controls) || {
                left.push(stays(&frame_name(frame, &plane.name)));
                false
            }
        });
        kept.push(copy);
    }
    if !left.is_empty() {
        let doc = scratch.doc_mut();
        doc.annotations.planes.truncate(from);
        doc.annotations.planes.append(&mut kept);
        for note in doc.notes.iter_mut().filter(|note| note.plane.is_some_and(|id| gone.contains(&id))) {
            note.plane = None;
        }
    }
    let annotations = &scratch.doc.annotations;
    let mut incomplete = BTreeSet::new();
    for plane in annotations.planes.iter().skip(from) {
        let Some((original, _)) = components.iter().find(|(_, new)| **new == plane.component) else { continue };
        for frame in &plane.frames {
            for datum in frame.datums.iter().map(|datum| datum.identifier.as_str()) {
                // One the original misses too is no news.
                if annotations.datum_lettered(plane.component, datum).is_none() && source.annotations.datum_lettered(*original, datum).is_some() {
                    incomplete.insert(format!("{} names datum {datum}, which the copy does not have", frame_name(frame, &plane.name)));
                }
            }
        }
    }
    left.extend(incomplete);
    left
}
