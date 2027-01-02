//! What this design has on the faces of a linked design's bodies (a sketch, an offset plane, a mirror
//! plane, a frame's plate) stays there when the link starts or stops keeping the design's components
//! (#45570).
//!
//! An attachment names the body, the component that has it and the way down to its placement. The
//! two forms of a link differ in all three: kept in one component, the bodies are that component's
//! and each placement of a part is a body of its own; with its components kept, a part is one body
//! in its own component, placed as often as the design places it. The bodies are where they were in
//! both, so an attachment is given the names its face has now, and stays in its place.
//!
//! A sketch on such a face can read the link's bodies by name as well. The name of the body it is
//! on means the placement it is on, and any other name the first placement of that body or the one
//! the world calls so. What it reads from another placement of its own body is given that placement.
//! A sketch for which neither will do is left as it was: it fails and is named, and is right again
//! when the link is switched back.

use std::collections::{BTreeSet, HashMap, HashSet};

use cad_values::{Plane, Vec3};
use solidcraft_doc::config::FaceCertificate;
use solidcraft_doc::naming::faces_with_stem;
use solidcraft_doc::{Document, FaceAnchor, Feature, FeatureKind, Mat, ModelBody, ModelState, PlaneRef};
use solidcraft_sketch::{Link, LinkSource};

use super::copies::{Copies, Now, Switched, read_by_name};
use super::extract::{attached_planes, face_anchors};
use crate::Session;
use crate::cmd::sketch::face::same_place;
use crate::cmd::sketch_project::rename_link_body;

/// How far (mm) a point inside a face may lie from the face it is looked for on.
const ON_FACE: f64 = 1e-6;

/// The attachments to the faces of a link's bodies, as they were before the link changed.
pub(super) struct LinkFaces {
    attached: Vec<Attached>,
    /// The features that failed then: any other that fails once the link has changed is said.
    pub(super) failing: BTreeSet<u64>,
    /// What the features warned of then: anything else they warn of once the link has changed is said.
    pub(super) warned: HashMap<u64, String>,
    /// The Import feature that makes the bodies.
    link_feature: u64,
    /// What is read from the bodies by name.
    copies: Copies,
}

/// One attachment of a feature to a face of a body inside the linked component.
struct Attached {
    feature: u64,
    /// Which of the feature's attachments ([`face_anchors`]) it is.
    nth: usize,
    /// The way down to the occurrence of the linked component it goes through.
    above: Vec<u64>,
    /// The world frame of the component that had the body, and that of the body's shape.
    component: Mat,
    body: Mat,
    /// The component the feature is in.
    author: u64,
    /// The name the world gave the body in that place.
    called: String,
    /// The other bodies of the link that a sketch reads by name, and where it saw them from its own
    /// frame.
    reads: Vec<(String, Mat)>,
    /// For a face the linked design made.
    face: Option<LinkedFace>,
}

/// Where a face the linked design made was, in the world.
struct LinkedFace {
    /// A point inside it.
    inside: Vec3,
    /// The plane attached to it.
    plane: Plane,
    /// Whether the design showed it in one place only.
    alone: bool,
}

/// Where the face of an attachment is now.
struct Found {
    anchor: FaceAnchor,
    /// The face's name, when another body has the face now.
    renamed: Option<String>,
}

/// Each placement inside a linked component, by the component placed: the way down to it and its
/// frame, both from the linked component.
struct Placements(HashMap<u64, Vec<(Vec<u64>, Mat)>>);

impl Placements {
    fn within(d: &Document, top: u64) -> Self {
        let mut placed: HashMap<u64, Vec<(Vec<u64>, Mat)>> = HashMap::new();
        for (component, below, frame) in d.placements_within(top) {
            placed.entry(component).or_default().push((below, frame));
        }
        Self(placed)
    }

    fn of(&self, d: &Document, body: &ModelBody) -> &[(Vec<u64>, Mat)] {
        self.0.get(&d.model_body_component(body)).map_or(&[], Vec::as_slice)
    }

    /// In how many places the bodies of `made` show the face called `name`.
    fn showing(&self, d: &Document, made: &ModelState, name: &str) -> usize {
        made.bodies.iter().filter(|b| !self.of(d, b).is_empty() && !faces_with_stem(b, name).is_empty()).map(|b| self.of(d, b).len()).sum()
    }

    /// Where a sketch of component `author` attached by `anchor` sees the link's body it calls `name`,
    /// from its own frame: the first placement of the body with that name, else the placement the world
    /// calls so. `None` when the link has no such body.
    fn seen(&self, d: &Document, made: &ModelState, anchor: &FaceAnchor, author: u64, name: &str) -> Option<Mat> {
        let frame = anchor.author_frame(d, author).ok()?;
        let inverse = solidcraft_doc::mat_inverse(&frame)?;
        if let Some(b) = made.bodies.iter().find(|b| b.definition_name() == name) {
            return (!self.of(d, b).is_empty()).then(|| solidcraft_doc::body_frame_in(d, author, &frame, &inverse, &[], b));
        }
        let names = solidcraft_doc::WorldNames::new(d, made);
        d.placements_as_designed().into_iter().filter(|(component, ..)| self.0.contains_key(component)).find_map(|(component, path, _)| {
            let called = |b: &&ModelBody| d.model_body_component(b) == component && names.name(b.definition_name(), component, &path) == name;
            let b = made.bodies.iter().find(called)?;
            Some(solidcraft_doc::mat_mul(&inverse, &d.body_frame_at(b, &path).ok()?))
        })
    }
}

/// How a sketch on a face is to read the other bodies of the link once the link has changed.
struct Reads<'a> {
    /// The names it reads, and what they are called now.
    renames: HashMap<String, String>,
    /// The placements of its own body that it reads, whose name there would mean the one it is on, and
    /// where it saw them.
    pinned: HashMap<&'a str, (&'a Now, &'a Mat)>,
}

impl Reads<'_> {
    /// The links of sketch `f` that get a placement of their own, by their place in the list. `None`
    /// when something it reads can't have one.
    fn pin(&self, f: &Feature, author: &[u64]) -> Option<Vec<(usize, Link)>> {
        let FeatureKind::Sketch { sketch, .. } = &f.kind else { return Some(Vec::new()) };
        let pinned = |source: &LinkSource| source.bodies().into_iter().find_map(|name| self.pinned.get(name));
        if sketch.wire_constraints.iter().filter_map(|c| c.kind.model_plane()).any(|plane| pinned(&plane.source).is_some()) {
            return None;
        }
        let links = sketch.links.iter().enumerate().filter(|(_, link)| link.placement.is_none());
        links.filter_map(|(at, link)| pinned(&link.source).map(|(now, seen)| Some((at, now.pinned(link, seen, author)?)))).collect()
    }
}

impl LinkFaces {
    /// The attachments to the bodies the Import feature `feature` of linked component `top` makes.
    pub(super) fn of(s: &Session, top: u64, feature: u64) -> Self {
        let d = &*s.doc;
        let failing = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect();
        let warned = s.model.results.iter().filter_map(|r| Some((r.id, r.warning.clone()?))).collect();
        let tops: HashSet<u64> = d.occurrences.iter().filter(|o| o.component == top).map(|o| o.id).collect();
        let mut attached = Vec::new();
        let made = s.model.result(feature);
        let copies = made.map_or_else(Copies::none, |made| Copies::of(d, &made.state, top, feature));
        if let Some(made) = made {
            let placed = Placements::within(d, top);
            for f in &d.features {
                for (nth, anchor) in face_anchors(f).into_iter().enumerate() {
                    let Some(at) = anchor.path.iter().position(|id| tops.contains(id)) else { continue };
                    let Some(above) = anchor.path.get(..=at) else { continue };
                    attached.extend(Attached::of(d, &made.state, &placed, feature, (f, nth), above, anchor));
                }
            }
        }
        Self { attached, failing, warned, link_feature: feature, copies }
    }

    /// Gives each attachment the names its face has in `d`, whose components are changed by now, and
    /// in `state`, the bodies the link's Import makes now, and what reads those bodies by name the
    /// names they have. An attachment whose face is not where it was keeps the names it had, and its
    /// feature fails; so does a sketch that would read another body. Returns what else is no longer
    /// there to read: the feature and the body's name.
    pub(super) fn keep(&self, d: &mut Document, state: &ModelState, top: u64) -> Vec<(String, String)> {
        let switched = self.copies.now(d, state, top, self.link_feature);
        let is_sketch = |id: u64| d.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. }));
        let sketches: HashSet<u64> = self.attached.iter().map(|was| was.feature).filter(|id| is_sketch(*id)).collect();
        let gone = switched.apply(d, &sketches);
        if self.attached.is_empty() {
            return gone;
        }
        let placed = Placements::within(d, top);
        for was in &self.attached {
            let Some(anchor) = d.feature(was.feature).and_then(|f| face_anchors(f).get(was.nth).map(|anchor| (*anchor).clone())) else {
                continue;
            };
            let Some(found) = was.find(d, state, &placed, &anchor) else { continue };
            let Some(reads) = was.reads_now(d, state, &placed, &switched, &anchor, &found) else { continue };
            let Some(pinned) = d.feature(was.feature).and_then(|f| reads.pin(f, &found.anchor.author_path)) else { continue };
            let renames = reads.renames;
            let Some(kind) = d.feature_mut(was.feature).map(|f| &mut f.kind) else { continue };
            if let FeatureKind::Sketch { sketch, .. } = kind {
                for (at, link) in pinned {
                    if let Some(read) = sketch.links.get_mut(at) {
                        *read = link;
                    }
                }
                for link in sketch.links.iter_mut().filter(|link| link.auto_face || link.placement.is_none()) {
                    // The outline of the face the sketch is on is read from the face it is attached to.
                    if rename_link_body(&mut link.source, &renames) && link.auto_face && link.face_name.is_some() && found.renamed.is_some() {
                        link.face_name = Some(found.anchor.target.name.clone());
                    }
                }
                for constraint in &mut sketch.wire_constraints {
                    if let Some(solidcraft_sketch::PlaneOf::Model(plane)) = constraint.kind.plane_mut() {
                        rename_link_body(&mut plane.source, &renames);
                    }
                }
            }
            if let Some((name, held)) = attached_planes(kind).into_iter().filter_map(face_mut).nth(was.nth) {
                *held = found.anchor;
                if let Some(renamed) = found.renamed {
                    *name = Some(renamed);
                }
            }
        }
        gone
    }
}

impl Attached {
    fn of(
        d: &Document,
        made: &ModelState,
        placed: &Placements,
        link_feature: u64,
        (f, nth): (&Feature, usize),
        above: &[u64],
        anchor: &FaceAnchor,
    ) -> Option<Self> {
        let author = f.component;
        let source = made.bodies.iter().find(|b| b.definition_name() == anchor.target.body)?;
        let body = d.body_frame_at(source, &anchor.path).ok()?;
        let face = || {
            let imported = matches!(anchor.target.certificate, Some(FaceCertificate::Imported { .. }));
            if !imported || anchor.target.origin_feature != link_feature {
                return None;
            }
            let index = *d.configuration_face_indices(source, &anchor.target).ok()?.first()?;
            let inside = solidcraft_doc::end_cap::face_inside_point(&source.body, index)?;
            // The plane is in the frame of the component the feature is in; the body's own place
            // in that frame leads from there to the world.
            let plane = d.resolve_face_anchor(anchor, author, made).ok()?;
            let to_body = solidcraft_doc::mat_inverse(&anchor.source_to_author(d, author, source).ok()?)?;
            Some(LinkedFace {
                inside: solidcraft_doc::apply_point(&body, inside),
                plane: solidcraft_doc::map_plane(&solidcraft_doc::mat_mul(&body, &to_body), &plane)?,
                alone: placed.showing(d, made, &anchor.target.name) == 1,
            })
        };
        let component = d.placement_frame(&anchor.path).ok()?;
        let called = d.world_body_name(made, source.definition_name(), d.model_body_component(source), &anchor.path);
        let by_name = if matches!(f.kind, FeatureKind::Sketch { .. }) { read_by_name(f) } else { BTreeSet::new() };
        let reads = by_name
            .into_iter()
            .filter(|name| *name != anchor.target.body && *name != called)
            .filter_map(|name| Some((name.to_string(), placed.seen(d, made, anchor, author, name)?)))
            .collect();
        Some(Self { feature: f.id, nth, above: above.to_vec(), component, body, author, called, reads, face: face() })
    }

    /// The attachment `anchor` on the face it was on. That is the same body while there is one with
    /// its shape, and the face, in the same place; else, for a face the linked design made, the body
    /// that has that face there. Where the design has moved the face since, it is followed only when
    /// there is one such face, before and now: of two copies of a part, which one is left can't be told.
    fn find(&self, d: &Document, state: &ModelState, placed: &Placements, anchor: &FaceAnchor) -> Option<Found> {
        let target = &anchor.target;
        let top = d.placement_frame(&self.above).ok()?;
        let named = |b: &&ModelBody| b.definition_name() == target.body;
        let frame_of = |b: &ModelBody, from_top: &Mat| {
            let frame = solidcraft_doc::mat_mul(&top, from_top);
            d.model_body_offset(b).map_or(frame, |offset| solidcraft_doc::mat_mul(&frame, offset))
        };
        let on_face = |b: &ModelBody, frame: &Mat, inside: Vec3, faces: &[usize]| {
            let point = solidcraft_doc::apply_point(&solidcraft_doc::mat_inverse(frame)?, inside);
            let index = faces.iter().copied().find(|index| b.body.point_lies_on_face(*index, point, ON_FACE).ok().flatten().is_some())?;
            Some((index, point))
        };
        let same = state.bodies.iter().find(named);
        let Some(face) = &self.face else {
            let b = same?;
            let (below, _) = placed.of(d, b).iter().find(|(_, from_top)| same_place(&frame_of(b, from_top), &self.body))?;
            return Some(Found { anchor: self.moved(d, b, below, anchor.clone())?, renamed: None });
        };
        let known = same.and_then(|b| Some((b, d.configuration_face_indices(b, target).ok()?)));
        if let Some((b, faces)) = &known
            && let Some((below, _)) = placed.of(d, b).iter().find(|(_, from_top)| {
                let frame = frame_of(b, from_top);
                same_place(&frame, &self.body) && on_face(b, &frame, face.inside, faces).is_some()
            })
        {
            return Some(Found { anchor: self.moved(d, b, below, anchor.clone())?, renamed: None });
        }
        // A design names its faces; another file's have only a number, which another body's can have.
        let by_name = target.name.starts_with(&format!("F{}:link:", target.origin_feature));
        // The body of the same name first: two parts can lie in one place.
        for b in same.into_iter().chain(state.bodies.iter().filter(|b| !named(b))) {
            let placements = placed.of(d, b);
            if placements.is_empty() {
                continue;
            }
            let faces: Vec<usize> = if by_name { faces_with_stem(b, &target.name) } else { (0..b.body.face_count()).collect() };
            for (below, from_top) in placements {
                let Some((index, point)) = on_face(b, &frame_of(b, from_top), face.inside, &faces) else { continue };
                let path = self.path(below);
                // From the top of the design, whose frame is the world's. It is refused where the
                // face there lies in another plane.
                let Ok(there) = d.capture_face_anchor_at((state, point), b, index, &face.plane, &path, 0, &[]) else { continue };
                let name = b.picked_face_name(index, point).unwrap_or_else(|| there.target.name.clone());
                let renewed = FaceAnchor {
                    target: there.target,
                    coordinates: there.coordinates,
                    x_axis: there.x_axis,
                    old_kernel_frame: false,
                    moved_frame: false,
                    held: None,
                    ..anchor.clone()
                };
                return Some(Found { anchor: self.moved(d, b, below, renewed)?, renamed: Some(name) });
            }
        }
        let (b, _) = known.filter(|_| face.alone && placed.showing(d, state, &target.name) == 1)?;
        let (below, _) = placed.of(d, b).first()?;
        Some(Found { anchor: self.moved(d, b, below, anchor.clone())?, renamed: None })
    }

    /// How the sketch is to read the link's bodies with its attachment, `anchor` so far, as `found`.
    /// `None` when it would read one of them in another place than before.
    fn reads_now<'a>(
        &'a self,
        d: &Document,
        state: &ModelState,
        placed: &Placements,
        switched: &'a Switched,
        anchor: &FaceAnchor,
        found: &Found,
    ) -> Option<Reads<'a>> {
        let own = &found.anchor.target.body;
        let renames = HashMap::from([(anchor.target.body.clone(), own.clone()), (self.called.clone(), own.clone())]);
        let mut reads = Reads { renames, pinned: HashMap::new() };
        for (name, at) in &self.reads {
            let (called, there) = match switched.read(name, self.author, &anchor.author_path) {
                Some((now, called)) if called == *own => {
                    reads.pinned.insert(name, (now, at));
                    continue;
                }
                Some((now, called)) => (called, solidcraft_doc::mat_mul(at, &solidcraft_doc::mat_inverse(&now.moved)?)),
                None => (name.clone(), *at),
            };
            if called == *own || !same_place(&placed.seen(d, state, &found.anchor, self.author, &called)?, &there) {
                return None;
            }
            reads.renames.insert(name.clone(), called);
        }
        Some(reads)
    }

    /// The way down to placement `below` of the linked component.
    fn path(&self, below: &[u64]) -> Vec<u64> {
        self.above.iter().chain(below).copied().collect()
    }

    /// `anchor` on body `b`, in placement `below` of the linked component.
    fn moved(&self, d: &Document, b: &ModelBody, below: &[u64], mut anchor: FaceAnchor) -> Option<FaceAnchor> {
        let path = self.path(below);
        // A part built against another one keeps where that one's component was from it, which is
        // another component now.
        let to_component = solidcraft_doc::mat_inverse(&d.placement_frame(&path).ok()?)?;
        anchor.reframe_placement(&solidcraft_doc::IDENTITY, &solidcraft_doc::mat_mul(&to_component, &self.component)).ok()?;
        anchor.component = d.model_body_component(b);
        anchor.path = path;
        anchor.validate().ok()?;
        Some(anchor)
    }
}

/// The face a plane is on or derived from: the name it is shown by, and its attachment.
fn face_mut(mut plane: &mut PlaneRef) -> Option<(&mut Option<String>, &mut FaceAnchor)> {
    loop {
        match plane {
            PlaneRef::Offset { base, .. }
            | PlaneRef::Attached { base, .. }
            | PlaneRef::ThroughPoint { base, .. }
            | PlaneRef::AtAngle { base, .. }
            | PlaneRef::Flipped { base, .. } => plane = base,
            PlaneRef::Face { name, anchor, .. } => return Some((name, anchor.as_deref_mut()?)),
            _ => return None,
        }
    }
}
