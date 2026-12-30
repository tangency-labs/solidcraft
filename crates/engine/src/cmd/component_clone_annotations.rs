//! The annotation planes, datums, tolerance frames and notes of a copied component: its copy has its own,
//! on its own faces and edges and as far from them as the original's are (#42642).
use super::{CMD, FrozenBodyInfo, Mat, Result, Session, bad, cloned_path};
use crate::cmd::notes::MAX_NOTES;
use solidcraft_doc::annotations::{
    AnnotationPlane, GroupMember, MAX_GROUPS, MAX_PLANES, ModelControls, ModelDatum, ModelFrame, ModelGroup, PlaneSource,
};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace, Status};
use solidcraft_doc::notes::Note;
use solidcraft_doc::{Document, FeatureKind, PlaneRef};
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

    /// The copy of `controls`; `groups` has the copy of each group so far, so that records on one group stay on one.
    fn controls(
        &self,
        scratch: &mut Session,
        places: &[(u64, Vec<u64>, Mat)],
        groups: &mut BTreeMap<u64, u64>,
        controls: &ModelControls,
    ) -> Result<Option<ModelControls>> {
        let ModelControls::Group { id, of, at } = controls else { return Ok(self.own_controls(&scratch.doc, places, controls)) };
        let copied = self.source.annotations.group(*id).and_then(|group| {
            let face = |face: &ModelFace| self.face(&scratch.doc, places, face);
            // Every member or none: a tolerance on some of its holes is another one.
            let members = group.members.iter().map(|m| Some((m.id, m.faces.iter().map(face).collect::<Option<Vec<_>>>()?)));
            Some((group, members.collect::<Option<Vec<_>>>()?))
        });
        let Some((group, members)) = copied else { return Ok(None) };
        let Some((_, motion)) = members.first().and_then(|(_, faces)| faces.first()) else { return Ok(None) };
        let at = solidcraft_doc::apply_point(motion, *at);
        let copy = match groups.get(id) {
            Some(copy) => *copy,
            None if scratch.doc.annotations.groups.len() >= MAX_GROUPS => return Ok(None),
            None => {
                let copy = scratch.doc_mut().allocate_id()?;
                let member = |(id, faces): (u64, Vec<(ModelFace, Mat)>)| GroupMember { id, faces: faces.into_iter().map(|(face, _)| face).collect() };
                let members = members.into_iter().map(member).collect();
                let component = self.components.get(&group.component).copied().unwrap_or(0);
                // The dimensions stay with the original, and so does the group's size.
                scratch.doc_mut().annotations.groups.push(ModelGroup { id: copy, component, members, size: None });
                groups.insert(*id, copy);
                copy
            }
        };
        Ok(Some(ModelControls::Group { id: copy, of: *of, at }))
    }

    /// [`Self::controls`] of what names a face or an edge itself.
    fn own_controls(&self, doc: &Document, places: &[(u64, Vec<u64>, Mat)], controls: &ModelControls) -> Option<ModelControls> {
        match controls {
            ModelControls::Face { face, at } => {
                let (face, motion) = self.face(doc, places, face)?;
                Some(ModelControls::Face { face, at: solidcraft_doc::apply_point(&motion, *at) })
            }
            ModelControls::Edge { edge, along } => {
                let (body, origin_feature, name, path) = self.topology(&edge.body, edge.origin_feature, &edge.name, &edge.path)?;
                Some(ModelControls::Edge { edge: ModelEdge { body, origin_feature, name, path }, along: *along })
            }
            // The dimensions stay with the original.
            ModelControls::Dimension { .. } | ModelControls::Group { .. } => None,
        }
    }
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

/// Give the copy in `scratch` its annotation planes with their datums and frames, its notes and its standard. Datum
/// letters stay: each component has its own. Returns what stays with the original, as notices.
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
    let from = scratch.doc.annotations.planes.len();
    let mut groups = BTreeMap::new();
    let mut frames = BTreeMap::new();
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
            PlaneSource::Plane { plane } => maps.plane(&scratch.doc, plane).ok().map(|plane| PlaneSource::Plane { plane }),
            PlaneSource::Face { face, plane, offset_mm } => maps.face(&scratch.doc, &places, face).and_then(|(face, motion)| {
                Some(PlaneSource::Face { face, plane: solidcraft_doc::map_plane(&motion, plane)?, offset_mm: *offset_mm })
            }),
        };
        let Some(on) = on else {
            left.push(stays(&format!("annotation plane {}, with what is on it,", plane.name)));
            continue;
        };
        if scratch.doc.annotations.planes.len() >= MAX_PLANES {
            planes_past_limit += 1;
            continue;
        }
        // Each field by name: another kind of record on a plane has ids and faces to map here too.
        let mut copy = AnnotationPlane {
            id: scratch.doc_mut().allocate_id()?,
            component,
            name: plane.name.clone(),
            on,
            sketch: solidcraft_sketch::Sketch::new(),
            frames: Vec::new(),
            datums: Vec::new(),
            hidden: plane.hidden,
        };
        for datum in &plane.datums {
            match maps.controls(scratch, &places, &mut groups, &datum.controls)? {
                Some(controls) => copy.datums.push(ModelDatum { id: scratch.doc_mut().allocate_id()?, controls, ..datum.clone() }),
                None => left.push(stays(&datum_name(datum, &plane.name))),
            }
        }
        for frame in &plane.frames {
            match maps.controls(scratch, &places, &mut groups, &frame.controls)? {
                Some(controls) => {
                    let id = scratch.doc_mut().allocate_id()?;
                    frames.insert(frame.id, id);
                    copy.frames.push(ModelFrame { id, controls, ..frame.clone() });
                }
                None => left.push(stays(&frame_name(frame, &plane.name))),
            }
        }
        if plane.sketch.constraints.iter().any(|c| c.kind.is_dimension()) {
            left.push(format!("the dimensions on {} stay with the original: a copy does not take them", plane.name));
        }
        planes.insert(plane.id, copy.id);
        scratch.doc_mut().annotations.planes.push(copy);
    }
    if !frames.is_empty() {
        let copies = &mut scratch.doc_mut().annotations;
        // A row of a composite tolerance is one of the copy's own. The frame of the original means none here.
        for frame in copies.planes.iter_mut().skip(from).flat_map(|p| &mut p.frames) {
            frame.composite_of = frame.composite_of.map(|above| frames.get(&above).copied().unwrap_or(frame.id));
        }
        drop_rows_alone(&mut copies.planes, from, &mut left);
    }
    for note in &source.notes {
        let Some(component) = maps.new_component(note.component) else { continue };
        let Some(motion) = maps.motion(&scratch.doc, &places, note.component, &[]) else {
            let text: String = note.text.lines().next().unwrap_or_default().chars().take(40).collect();
            left.push(stays(&format!("the note \"{text}\"")));
            continue;
        };
        if scratch.doc.notes.len() >= MAX_NOTES {
            notes_past_limit += 1;
            continue;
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

/// Take away the rows of a composite tolerance whose frame above is not there, on the planes from place `from` on, with
/// a notice for each: alone it would ask for something else. That can leave the row below alone too.
fn drop_rows_alone(planes: &mut [AnnotationPlane], from: usize, left: &mut Vec<String>) {
    loop {
        let there: BTreeSet<u64> = planes.iter().skip(from).flat_map(|p| p.frames.iter().map(|f| f.id)).collect();
        let alone = |f: &ModelFrame| f.composite_of.is_some_and(|above| above == f.id || !there.contains(&above));
        let was = left.len();
        for plane in planes.iter_mut().skip(from) {
            let AnnotationPlane { name, frames, .. } = plane;
            left.extend(frames.iter().filter(|f| alone(f)).map(|f| stays(&frame_name(f, name))));
            frames.retain(|f| !alone(f));
        }
        if left.len() == was {
            return;
        }
    }
}

/// The notice that `count` of `what` have no room beside those the design has.
fn past_limit(count: usize, what: &str, most: usize) -> String {
    let (what_stays, stay) = if count == 1 { (what.to_string(), "stays") } else { (format!("{what}s"), "stay") };
    format!("{count} {what_stays} {stay} with the original: a design has at most {most} {what}s")
}

/// Take away what the copy, evaluated now, does not have a face or an edge for, on its planes from place `from` on, and
/// return it as notices: a copy starts with no lost annotation. A frame whose own datum stayed with the original is
/// kept and named. `components` are the copies of the components of `source`.
pub(super) fn drop_lost(scratch: &mut Session, from: usize, source: &Document, components: &BTreeMap<u64, u64>) -> Vec<String> {
    let mut left = Vec::new();
    let mut kept = Vec::new();
    let mut gone = BTreeSet::new();
    for plane in scratch.doc.annotations.planes.iter().skip(from) {
        let found = |controls: &ModelControls| {
            matches!(scratch.doc.resolve_model_controls(&scratch.model, &scratch.doc.annotations, plane, controls).0, Status::Ok)
        };
        if !matches!(scratch.doc.annotation_plane_status(&scratch.model, plane), Status::Ok) {
            left.push(stays(&format!("annotation plane {}, with what is on it,", plane.name)));
            gone.insert(plane.id);
            continue;
        }
        let mut copy = plane.clone();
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
        let before = doc.annotations.clone();
        doc.annotations.planes.truncate(from);
        doc.annotations.planes.append(&mut kept);
        drop_rows_alone(&mut doc.annotations.planes, from, &mut left);
        doc.annotations.release_groups(&before);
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
