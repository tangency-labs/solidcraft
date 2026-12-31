//! What this design has on the faces of a linked design's bodies (a sketch, an offset plane, a mirror
//! plane, a frame's plate) stays there when the link starts or stops keeping the design's components
//! (#45570).
//!
//! An attachment names the body, the component that has it and the way down to its placement. The
//! two forms of a link differ in all three: kept in one component, the bodies are that component's
//! and each placement of a part is a body of its own; with its components kept, a part is one body
//! in its own component, placed as often as the design places it. The bodies are where they were in
//! both, so an attachment is given the names its face has now, and stays in its place.

use std::collections::{BTreeSet, HashSet};

use cad_values::{Plane, Vec3};
use solidcraft_doc::config::FaceCertificate;
use solidcraft_doc::{Document, FaceAnchor, FeatureKind, Mat, ModelBody, ModelState, PlaneRef};

use super::extract::{attached_planes, face_anchors};
use crate::Session;
use crate::cmd::sketch::face::same_place;

/// How far (mm) a point inside a face may lie from the face it is looked for on.
const ON_FACE: f64 = 1e-6;

/// The attachments to the faces of a link's bodies, as they were before the link changed.
pub(super) struct LinkFaces {
    attached: Vec<Attached>,
    /// The features that failed then: any other that fails once the link has changed is said.
    pub(super) failing: BTreeSet<u64>,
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
    /// For a face the linked design made: a point inside it, and the plane attached to it, in the
    /// world.
    face: Option<(Vec3, Plane)>,
}

/// Where the face of an attachment is now.
struct Found {
    anchor: FaceAnchor,
    /// The face's name, when the body or the file names the face otherwise now.
    renamed: Option<String>,
}

impl LinkFaces {
    /// The attachments to the bodies the Import feature `feature` of linked component `top` makes.
    pub(super) fn of(s: &Session, top: u64, feature: u64) -> Self {
        let d = &*s.doc;
        let failing = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect();
        let tops: HashSet<u64> = d.occurrences.iter().filter(|o| o.component == top).map(|o| o.id).collect();
        let mut attached = Vec::new();
        if let Some(made) = s.model.result(feature) {
            for f in &d.features {
                for (nth, anchor) in face_anchors(f).into_iter().enumerate() {
                    attached.extend(Attached::of(d, &made.state, &tops, feature, (f.id, f.component, nth), anchor));
                }
            }
        }
        Self { attached, failing }
    }

    /// Gives each attachment the names its face has in `d`, whose components are changed by now, and
    /// in `state`, the bodies the link's Import makes now. One whose face is not where it was keeps
    /// the names it had, and its feature fails.
    pub(super) fn keep(&self, d: &mut Document, state: &ModelState, top: u64) {
        if self.attached.is_empty() {
            return;
        }
        let within = d.placements_within(top);
        for was in &self.attached {
            let Some(anchor) = d.feature(was.feature).and_then(|f| face_anchors(f).get(was.nth).map(|anchor| (*anchor).clone())) else {
                continue;
            };
            let Some(found) = was.find(d, state, &within, &anchor) else { continue };
            let Some(kind) = d.feature_mut(was.feature).map(|f| &mut f.kind) else { continue };
            // The outline of the face a sketch is on is read from the body and the face the sketch
            // is attached to, while it names the same.
            if let FeatureKind::Sketch { sketch, .. } = kind {
                for link in sketch.links.iter_mut().filter(|link| link.auto_face) {
                    if let solidcraft_sketch::LinkSource::Face { body, .. } = &mut link.source
                        && *body == anchor.target.body
                    {
                        body.clone_from(&found.anchor.target.body);
                        if found.renamed.is_some() && link.face_name.is_some() {
                            link.face_name = Some(found.anchor.target.name.clone());
                        }
                    }
                }
            }
            if let Some((name, held)) = attached_planes(kind).into_iter().filter_map(face_mut).nth(was.nth) {
                *held = found.anchor;
                if found.renamed.is_some() {
                    *name = found.renamed;
                }
            }
        }
    }
}

impl Attached {
    fn of(
        d: &Document,
        made: &ModelState,
        tops: &HashSet<u64>,
        link_feature: u64,
        (feature, author, nth): (u64, u64, usize),
        anchor: &FaceAnchor,
    ) -> Option<Self> {
        let at = anchor.path.iter().position(|id| tops.contains(id))?;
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
            let plane = solidcraft_doc::map_plane(&solidcraft_doc::mat_mul(&body, &to_body), &plane)?;
            Some((solidcraft_doc::apply_point(&body, inside), plane))
        };
        Some(Self { feature, nth, above: anchor.path.get(..=at)?.to_vec(), component: d.placement_frame(&anchor.path).ok()?, body, face: face() })
    }

    /// The attachment `anchor` on the face it was on. That is the same body while there is one with
    /// its shape in the same place; else, for a face the linked design made, the body that has that
    /// face there.
    fn find(&self, d: &Document, state: &ModelState, within: &[(u64, Vec<u64>, Mat)], anchor: &FaceAnchor) -> Option<Found> {
        let named = |b: &&ModelBody| b.definition_name() == anchor.target.body;
        let above = &self.above;
        let ways = |b: &ModelBody| {
            let owner = d.model_body_component(b);
            within
                .iter()
                .filter(move |(component, ..)| *component == owner)
                .map(move |(_, below, _)| above.iter().chain(below).copied().collect::<Vec<u64>>())
        };
        if let Some(b) = state.bodies.iter().find(named)
            && (self.face.is_none() || d.configuration_face_indices(b, &anchor.target).is_ok())
            && let Some(path) = ways(b).find(|path| d.body_frame_at(b, path).is_ok_and(|frame| same_place(&frame, &self.body)))
        {
            return Some(Found { anchor: self.moved(d, b, path, anchor.clone())?, renamed: None });
        }
        let (inside, plane) = self.face.as_ref()?;
        // The body of the same name first: two parts can lie in one place.
        let (same, others): (Vec<&ModelBody>, Vec<&ModelBody>) = state.bodies.iter().partition(named);
        for b in same.into_iter().chain(others) {
            for path in ways(b) {
                let Some(to_body) = d.body_frame_at(b, &path).ok().and_then(|frame| solidcraft_doc::mat_inverse(&frame)) else { continue };
                let point = solidcraft_doc::apply_point(&to_body, *inside);
                if !b.body.exact_bounds().is_ok_and(|bounds| bounds.inflated(ON_FACE).contains(point)) {
                    continue;
                }
                let on = |index: &usize| b.body.point_lies_on_face(*index, point, ON_FACE).ok().flatten().is_some();
                let Some(index) = (0..b.body.face_count()).find(on) else { continue };
                // From the top of the design, whose frame is the world's. It is refused where the
                // face there lies in another plane.
                let Ok(there) = d.capture_face_anchor_at((state, point), b, index, plane, &path, 0, &[]) else { continue };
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
                return Some(Found { anchor: self.moved(d, b, path, renewed)?, renamed: Some(name) });
            }
        }
        None
    }

    /// `anchor` on body `b`, placed through `path`.
    fn moved(&self, d: &Document, b: &ModelBody, path: Vec<u64>, mut anchor: FaceAnchor) -> Option<FaceAnchor> {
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
