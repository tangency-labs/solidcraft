//! Where the viewport draws joints and named origins while their parts move.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};

use solidcraft_engine::Session;
use solidcraft_engine::doc::joints::{AxisRef, AxisTarget, JointOrigin, Snap, resolve_origin};
use solidcraft_engine::doc::{Document, IDENTITY, Mat, ModelState, mat_mul};

type Moves = BTreeMap<u64, Mat>;

/// A face or edge pick stays fixed on its part, even when the part is inside a moved copy of
/// a subassembly. A reference to a world plane or another part's datum can move on the part.
enum Marker {
    OnPart { path: Vec<(u64, Mat)>, local: Mat },
    FromDisplayedDesign,
}

fn fixed_on_part(snap: &Snap) -> bool {
    match snap {
        Snap::Axis { axis, .. } => {
            matches!(axis.as_ref(), AxisRef::Name(_) | AxisRef::Target(AxisTarget::Origin { .. } | AxisTarget::Construction { .. }))
        }
        Snap::Plane { .. } => false,
        Snap::BetweenFaces { snap, .. } => snap.as_deref().is_none_or(|inner| !matches!(inner, Snap::BetweenFaces { .. }) && fixed_on_part(inner)),
        Snap::Frame { .. }
        | Snap::Point { .. }
        | Snap::SketchPoint { .. }
        | Snap::Edge { .. }
        | Snap::FaceCenter { .. }
        | Snap::CircleCenter { .. } => true,
    }
}

impl Marker {
    fn new(doc: &Document, state: &ModelState, origin: &JointOrigin, indices: &HashMap<u64, usize>) -> Self {
        // A published reference moves with the parts it comes through, not with its component alone.
        if origin.published.is_none()
            && fixed_on_part(&origin.snap)
            && let Some(marker) = Self::on_part(doc, state, origin, indices)
        {
            return marker;
        }
        Self::FromDisplayedDesign
    }

    fn on_part(doc: &Document, state: &ModelState, origin: &JointOrigin, indices: &HashMap<u64, usize>) -> Option<Self> {
        let mut path = if origin.occurrence == 0 { Vec::new() } else { doc.occurrence_path(origin.occurrence)? };
        let local = if origin.inside.is_empty() {
            resolve_origin(doc, state, origin).ok()?
        } else {
            // Validate the stored chain with the same rules as the joint solver. Keep the
            // frame on the leaf part so a drag can move any link of this particular copy.
            resolve_origin(doc, state, origin).ok()?;
            path.extend_from_slice(&origin.inside);
            resolve_origin(doc, state, &JointOrigin::new(origin.part(), origin.snap.clone())).ok()?
        };
        let path = path.into_iter().map(|id| Some((id, doc.occurrences.get(*indices.get(&id)?)?.transform))).collect::<Option<_>>()?;
        Some(Self::OnPart { path, local })
    }

    fn world(&self, doc: &Document, state: &ModelState, origin: &JointOrigin, pending: &Moves, drag: &Moves) -> Option<Mat> {
        match self {
            Self::FromDisplayedDesign => doc.origin_world(state, origin).ok(),
            Self::OnPart { path, local } => {
                let world = path.iter().fold(IDENTITY, |m, (id, base)| mat_mul(&m, drag.get(id).or_else(|| pending.get(id)).unwrap_or(base)));
                Some(mat_mul(&world, local))
            }
        }
    }
}

/// Where every joint and named origin stands in the world, for the placements shown when it was
/// read ([`world_frames`]).
#[derive(Debug, Default, PartialEq)]
pub struct WorldFrames {
    /// Each active joint's offset A frame, by joint id.
    pub(crate) joints: Vec<(u64, Mat)>,
    /// Each named joint origin's frame.
    pub(crate) origins: Vec<(String, Mat)>,
}

struct Markers {
    design: Weak<Document>,
    model: Weak<ModelState>,
    revision: u64,
    indices: HashMap<u64, usize>,
    joints: Vec<(usize, Marker)>,
    origins: Vec<(usize, Marker)>,
    needs_pose: bool,
    posed: Option<Document>,
    pending: Moves,
    drag: Moves,
    frames: Option<Arc<WorldFrames>>,
}

impl Markers {
    fn new(s: &Session, state: &Arc<ModelState>) -> Self {
        let doc = &s.doc;
        let indices = doc.occurrences.iter().enumerate().map(|(i, o)| (o.id, i)).collect();
        let inactive = doc.inactive_pattern_occurrences();
        let joints: Vec<_> = doc
            .assembly
            .joints
            .iter()
            .enumerate()
            .filter(|(_, j)| !j.uses_any_occurrence(&inactive))
            .map(|(i, j)| (i, Marker::new(doc, state, &j.a, &indices)))
            .collect();
        let origins: Vec<_> = doc.assembly.origins.iter().enumerate().map(|(i, o)| (i, Marker::new(doc, state, &o.origin, &indices))).collect();
        let needs_pose = joints.iter().chain(&origins).any(|(_, m)| matches!(m, Marker::FromDisplayedDesign));
        Self {
            design: Arc::downgrade(doc),
            model: Arc::downgrade(state),
            revision: s.revision,
            indices,
            joints,
            origins,
            needs_pose,
            posed: None,
            pending: Moves::new(),
            drag: Moves::new(),
            frames: None,
        }
    }

    fn frames(&mut self, s: &Session, state: &ModelState) -> &Arc<WorldFrames> {
        let pending = &s.pending_moves;
        let drag = s.drag_moves();
        if self.pending != *pending || self.drag != *drag {
            self.frames = None;
            if pending.is_empty() && drag.is_empty() {
                self.posed = None;
            } else if self.needs_pose {
                // Only placement-dependent snaps need a posed document. Keep one copy and
                // restore placements that leave the preview when a move is cancelled.
                let posed = self.posed.get_or_insert_with(|| (*s.doc).clone());
                for id in self.pending.keys().chain(self.drag.keys()).chain(pending.keys()).chain(drag.keys()) {
                    if let Some(&i) = self.indices.get(id)
                        && let (Some(o), Some(base)) = (posed.occurrences.get_mut(i), s.doc.occurrences.get(i))
                    {
                        o.transform = drag.get(id).or_else(|| pending.get(id)).copied().unwrap_or(base.transform);
                    }
                }
            }
            self.pending.clone_from(pending);
            self.drag.clone_from(drag);
        }
        self.frames.get_or_insert_with(|| {
            let doc = self.posed.as_ref().unwrap_or(&s.doc);
            let joints = self
                .joints
                .iter()
                .filter_map(|(i, marker)| {
                    let j = doc.assembly.joints.get(*i)?;
                    Some((j.id, j.offset_frame_a(marker.world(doc, state, &j.a, pending, drag)?)))
                })
                .collect();
            let origins = self
                .origins
                .iter()
                .filter_map(|(i, marker)| {
                    let o = doc.assembly.origins.get(*i)?;
                    Some((o.name.clone(), marker.world(doc, state, &o.origin, pending, drag)?))
                })
                .collect();
            Arc::new(WorldFrames { joints, origins })
        })
    }
}

thread_local! {
    static MARKERS: RefCell<Option<Markers>> = const { RefCell::new(None) };
}

/// Where the joints and named origins stand in the world, for the placements the session shows now.
/// The view reads this when it makes up the frame's model, before the pointer moves a dragged part
/// on, and draws the markers there: on the part as the frame shows it (#32129).
pub fn world_frames(s: &Session) -> Arc<WorldFrames> {
    if s.doc.assembly.joints.is_empty() && s.doc.assembly.origins.is_empty() {
        MARKERS.set(None);
        return Arc::default();
    }
    let state = s.model.state();
    MARKERS.with_borrow_mut(|cache| {
        cache.take_if(|m| m.revision != s.revision || m.design.as_ptr() != Arc::as_ptr(&s.doc) || m.model.as_ptr() != Arc::as_ptr(&state));
        cache.get_or_insert_with(|| Markers::new(s, &state)).frames(s, &state).clone()
    })
}

/// Named joint origins in their displayed world placements.
pub fn origins_world(s: &Session) -> Vec<(String, Mat)> {
    world_frames(s).origins.clone()
}

/// Each active joint's offset A frame in its displayed world placement.
pub fn joint_frames_world(s: &Session) -> Vec<(u64, Mat)> {
    world_frames(s).joints.clone()
}
