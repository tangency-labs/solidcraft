//! Published references (#44937): what a component offers to the assemblies it is placed in.
//!
//! A component publishes a frame, a plane, an axis or a bore's diameter of its own geometry, or
//! forwards one that a component placed directly in it publishes. A joint side given a published
//! reference follows it: the reference says which geometry, the joint says on which placement.
//!
//! A reference is known by its id. Its name is a label: it can be changed, and two references can
//! have the same one. A forwarded reference names the exact placement it comes from, also by id,
//! so neither a rename nor another order of the placements changes what it means.
//!
//! [`JointOrigin::sourced`] turns a side on a published reference into a side on the geometry
//! behind it, through the placements it was forwarded from. The ordinary resolver then applies
//! each of those placements once, from the inside out. When the way there is broken, it is an
//! error that names the reference: the side never falls back to the frame it had.

use std::borrow::Cow;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{Assembly, AxisRef, AxisTarget, Joint, JointOrigin, RefShape, Snap, component_of, frame_snap, resolve_origin};
use crate::assembly::MAX_PLACEMENT_DEPTH;
use crate::{DocError, Document, ModelState, PlaneRef, Result};

/// The most published references a design keeps.
pub const MAX_PUBLISHED: usize = 10_000;

/// What a published reference gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishedKind {
    /// An origin with a z and an x direction, so it also says how a part is turned about z.
    Frame,
    /// A point and a normal.
    Plane,
    /// A point and a direction.
    Axis,
    /// The diameter of a round face, in millimetres.
    Diameter,
}

impl PublishedKind {
    pub const ALL: [PublishedKind; 4] = [PublishedKind::Frame, PublishedKind::Plane, PublishedKind::Axis, PublishedKind::Diameter];

    /// The word commands take and give for it.
    pub fn word(self) -> &'static str {
        match self {
            PublishedKind::Frame => "frame",
            PublishedKind::Plane => "plane",
            PublishedKind::Axis => "axis",
            PublishedKind::Diameter => "diameter",
        }
    }

    pub fn parse(word: &str) -> Option<PublishedKind> {
        Self::ALL.into_iter().find(|k| k.word().eq_ignore_ascii_case(word))
    }

    /// Whether `joint` can have a side on it. A joint measures its values from its frame's x,
    /// which only a frame has. A relation or a constraint takes a plane or an axis too: it ties
    /// directions and points, not a turn, and starts where its parts are.
    pub fn carries(self, joint: &Joint) -> bool {
        match self {
            PublishedKind::Frame => true,
            PublishedKind::Plane | PublishedKind::Axis => joint.starts_where_it_is(),
            PublishedKind::Diameter => false,
        }
    }
}

/// Where a published reference comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum PublishedSource {
    /// The component's own geometry, in its coordinates.
    Geometry { snap: Snap },
    /// The reference `item` of the component that `occurrence`, a placement directly in this
    /// component, places.
    Placement { occurrence: u64, item: u64 },
}

/// A published reference of a component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PublishedRef {
    /// Its identity in the design. What uses the reference keeps this.
    pub id: u64,
    /// The component that publishes it (0: the design itself).
    pub component: u64,
    /// A label for people.
    pub name: String,
    pub kind: PublishedKind,
    pub source: PublishedSource,
}

/// The geometry behind a published reference, and the way to it.
#[derive(Clone, Debug, PartialEq)]
pub struct PublishedTrace<'a> {
    /// The reference on the geometry itself: the last of the chain.
    pub source: &'a PublishedRef,
    pub snap: &'a Snap,
    /// The placements from the publishing component down to the source's, one per level.
    pub path: Vec<u64>,
    /// The references passed through, the one asked for first and the source last.
    pub chain: Vec<u64>,
}

impl Assembly {
    /// The published reference with this id. More than one is an error: a file made by hand or
    /// merged wrongly must not have a joint pick either of them.
    pub fn published_ref(&self, id: u64) -> Result<&PublishedRef> {
        let mut found = self.published.iter().filter(|r| r.id == id);
        match (found.next(), found.next()) {
            (Some(one), None) => Ok(one),
            (Some(one), Some(_)) => Err(DocError::Invalid(format!("published reference `{}` is ambiguous: more than one has the id {id}", one.name))),
            (None, _) => Err(DocError::Unknown(format!("published reference {id}: it is gone"))),
        }
    }

    /// The snaps of the published references on their component's own geometry, with that
    /// component.
    pub fn published_snaps(&self) -> impl Iterator<Item = (u64, &Snap)> {
        self.published.iter().filter_map(|r| match &r.source {
            PublishedSource::Geometry { snap } => Some((r.component, snap)),
            PublishedSource::Placement { .. } => None,
        })
    }

    /// [`Assembly::published_snaps`], to rewrite the names and features they hold.
    pub fn published_snaps_mut(&mut self) -> impl Iterator<Item = (u64, &mut Snap)> {
        self.published.iter_mut().filter_map(|r| match &mut r.source {
            PublishedSource::Geometry { snap } => Some((r.component, snap)),
            PublishedSource::Placement { .. } => None,
        })
    }

    /// Every joint side and joint origin, to rewrite.
    pub(crate) fn sides_mut(&mut self) -> impl Iterator<Item = &mut JointOrigin> {
        self.joints.iter_mut().flat_map(|j| [&mut j.a, &mut j.b]).chain(self.origins.iter_mut().map(|o| &mut o.origin))
    }

    /// Every origin a published reference can be under: joint sides, joint origins, motion traces,
    /// and the round faces and tips of motion links.
    pub fn every_side_mut(&mut self) -> Vec<&mut JointOrigin> {
        let mut out: Vec<&mut JointOrigin> = self.joints.iter_mut().flat_map(|j| [&mut j.a, &mut j.b]).collect();
        out.extend(self.origins.iter_mut().map(|o| &mut o.origin));
        out.extend(self.traces.iter_mut().map(|t| &mut t.point));
        for coupling in self.links.iter_mut().filter_map(|l| l.coupling.as_mut()) {
            if let super::Coupling::Cam(cam) = coupling {
                out.extend(cam.tip.as_mut());
            } else {
                out.extend(coupling.sizes_mut().into_iter().filter_map(|size| match size {
                    super::Size::Circle(o) => Some(o),
                    _ => None,
                }));
            }
        }
        out
    }

    fn uses_published(&self) -> bool {
        self.joints.iter().any(|j| j.a.published.is_some() || j.b.published.is_some()) || self.origins.iter().any(|o| o.origin.published.is_some())
    }
}

impl Document {
    /// Follows the published reference `id` of `component` down to the geometry behind it.
    pub fn published_trace(&self, component: u64, id: u64) -> Result<PublishedTrace<'_>> {
        let asked = self.assembly.published_ref(id)?;
        let lost = |why: String| DocError::Invalid(format!("published reference `{}`: {why}", asked.name));
        if asked.component != component {
            return Err(lost(format!("`{}` does not publish it", self.publisher_name(component))));
        }
        let (mut at, mut path, mut chain) = (asked, Vec::new(), vec![id]);
        loop {
            let (occurrence, item) = match &at.source {
                PublishedSource::Geometry { snap } => return Ok(PublishedTrace { source: at, snap, path, chain }),
                PublishedSource::Placement { occurrence, item } => (*occurrence, *item),
            };
            if chain.contains(&item) || path.contains(&occurrence) {
                return Err(lost("it is forwarded in a circle".into()));
            }
            if path.len() >= MAX_PLACEMENT_DEPTH {
                return Err(lost("it is forwarded through too many levels".into()));
            }
            let placed = self
                .occurrences
                .iter()
                .find(|o| o.id == occurrence && o.parent == at.component)
                .ok_or_else(|| lost(format!("the placement it comes from is no longer in `{}`", self.publisher_name(at.component))))?;
            let next = self.assembly.published_ref(item).map_err(|e| lost(e.to_string()))?;
            if next.component != placed.component {
                return Err(lost(format!("`{}` does not publish `{}`", placed.name, next.name)));
            }
            if next.kind != at.kind {
                return Err(lost(format!("`{}` in `{}` is {}, not {}", next.name, placed.name, next.kind.with_article(), at.kind.with_article())));
            }
            path.push(occurrence);
            chain.push(item);
            at = next;
        }
    }

    /// A joint side on the reference `id`, of the component that the last of `occurrence` and the
    /// occurrences `inside` it places. Refused when the reference does not lead to a place.
    pub fn on_published(&self, st: &ModelState, occurrence: u64, inside: Vec<u64>, id: u64) -> Result<JointOrigin> {
        let unread = Snap::Frame { origin: cad_values::Vec3::ZERO, z: cad_values::Vec3::Z, x: None };
        let mut side = JointOrigin { occurrence, inside, published: Some(id), snap: unread };
        side.snap = frame_snap(&self.published_on_part(st, &side)?);
        Ok(side)
    }

    /// Where a side on a published reference is, in the coordinates of the part it names.
    fn published_on_part(&self, st: &ModelState, side: &JointOrigin) -> Result<crate::Mat> {
        resolve_origin(self, st, &JointOrigin { occurrence: side.part(), inside: Vec::new(), ..side.clone() })
    }

    /// The geometry behind the reference `id` of the component that `occurrence` places, as an
    /// origin on that occurrence: a diameter's round face too.
    pub fn published_geometry(&self, occurrence: u64, id: u64) -> Result<JointOrigin> {
        let found = self.published_trace(component_of(self, occurrence)?, id)?;
        Ok(JointOrigin { occurrence, inside: found.path, published: None, snap: found.snap.clone() })
    }

    /// The diameter (mm) that the reference `id` of the component `occurrence` places gives.
    pub fn published_diameter(&self, st: &ModelState, occurrence: u64, id: u64) -> Result<f64> {
        self.origin_radius(st, &self.published_geometry(occurrence, id)?).map(|r| 2.0 * r)
    }

    /// What a joint side is to the constraints: by its geometry, or for one on a published
    /// reference, by the reference's kind.
    pub fn side_shape(&self, st: &ModelState, side: &JointOrigin) -> RefShape {
        let kind = side.published.and_then(|id| self.assembly.published_ref(id).ok()).map(|r| r.kind);
        match kind {
            Some(PublishedKind::Axis) => RefShape::Axis,
            _ => RefShape::of_in(st, &side.snap),
        }
    }

    /// Why `joint` can't have its sides on the published references they name, if it can't: a
    /// joint that turns needs a frame, which an axis or a plane is not.
    pub fn published_misfit(&self, joint: &Joint) -> Option<String> {
        [&joint.a, &joint.b].into_iter().filter_map(|side| self.assembly.published_ref(side.published?).ok()).find(|r| !r.kind.carries(joint)).map(
            |r| match r.kind {
                PublishedKind::Diameter => format!("published reference `{}` is a diameter, not a place", r.name),
                kind => format!(
                    "published reference `{}` is {}, which does not say how a part is turned: this joint needs a published frame",
                    r.name,
                    kind.with_article()
                ),
            },
        )
    }

    fn publisher_name(&self, component: u64) -> String {
        match self.components.iter().find(|c| c.id == component) {
            Some(c) => c.name.clone(),
            None if component == 0 => "the design".into(),
            None => format!("component {component}"),
        }
    }

    /// The components that place `component`, at any level, and itself: what a reference
    /// forwarded from it would go in a circle through.
    pub fn published_ring(&self, component: u64) -> BTreeSet<u64> {
        let mut ring = BTreeSet::from([component]);
        loop {
            let more: Vec<u64> =
                self.occurrences.iter().filter(|o| ring.contains(&o.component) && !ring.contains(&o.parent)).map(|o| o.parent).collect();
            if more.is_empty() {
                return ring;
            }
            ring.extend(more);
        }
    }

    /// The kept frames of the joint sides and joint origins on published references that are no
    /// longer where the reference is now. A side keeps the last frame for a release that cannot
    /// read the reference; the solver never takes it.
    pub fn published_frames_behind(&self, st: &ModelState) -> Vec<(usize, Snap)> {
        if !self.assembly.uses_published() {
            return Vec::new();
        }
        let sides = self.assembly.joints.iter().flat_map(|j| [&j.a, &j.b]).chain(self.assembly.origins.iter().map(|o| &o.origin));
        sides
            .enumerate()
            .filter(|(_, side)| side.published.is_some())
            .filter_map(|(i, side)| {
                // In the coordinates of the part the side names, as a snap is.
                let now = self.published_on_part(st, side).ok()?;
                let kept = JointOrigin::new(side.part(), side.snap.clone());
                let same = resolve_origin(self, st, &kept).is_ok_and(|was| !super::placement_moved(&was, &now));
                (!same).then(|| (i, frame_snap(&now)))
            })
            .collect()
    }

    /// Stores what [`Document::published_frames_behind`] found.
    pub fn keep_published_frames(&mut self, frames: Vec<(usize, Snap)>) {
        let mut sides: Vec<&mut JointOrigin> = self.assembly.sides_mut().collect();
        for (i, snap) in frames {
            if let Some(side) = sides.get_mut(i) {
                side.snap = snap;
            }
        }
    }
}

/// What follows a published reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedUserKind {
    /// A side of a joint: its first (`a`) or its second.
    JointSide {
        second: bool,
    },
    JointOrigin,
    /// A cam's follower tip or a gear's round face.
    MotionLink,
    MotionTrace,
    /// A reference that forwards it.
    Reference,
}

impl PublishedUser {
    /// The reference it uses of the component that `occurrence` places, when it goes through that
    /// placement: `Some(None)` when it only passes on to something placed inside.
    pub fn through(&self, occurrence: u64) -> Option<Option<u64>> {
        let at = self.occurrences.iter().position(|o| *o == occurrence)?;
        // The last placement on the way is the one whose component publishes the last reference.
        let from_end = self.occurrences.len() - at;
        Some(self.chain.len().checked_sub(from_end).and_then(|k| self.chain.get(k)).copied())
    }
}

/// One user of a published reference, directly or through references that forward it.
#[derive(Clone, Debug, PartialEq)]
pub struct PublishedUser {
    pub kind: PublishedUserKind,
    /// The joint's id, or the reference's; 0 for what has none.
    pub id: u64,
    pub name: String,
    /// The placements on its way to the geometry, its own first.
    pub occurrences: Vec<u64>,
    /// The references on its way, the one it names first.
    pub chain: Vec<u64>,
}

impl PublishedUser {
    /// It in words, for a message.
    pub fn label(&self) -> String {
        match self.kind {
            PublishedUserKind::JointSide { .. } => format!("joint {}", self.name),
            PublishedUserKind::JointOrigin => format!("joint origin {}", self.name),
            PublishedUserKind::MotionLink => "a motion link".into(),
            PublishedUserKind::MotionTrace => "a motion trace".into(),
            PublishedUserKind::Reference => format!("published reference {}", self.name),
        }
    }
}

impl Document {
    /// The references and placements on the way from reference `id`, as far as it leads: a broken
    /// way ends where it breaks.
    fn published_way(&self, id: u64) -> (Vec<u64>, Vec<u64>) {
        let (mut chain, mut path) = (vec![id], Vec::new());
        let mut at = self.assembly.published.iter().find(|r| r.id == id);
        while let Some(PublishedSource::Placement { occurrence, item }) = at.map(|r| &r.source) {
            if chain.contains(item) || path.len() >= MAX_PLACEMENT_DEPTH {
                break;
            }
            path.push(*occurrence);
            chain.push(*item);
            at = self.assembly.published.iter().find(|r| r.id == *item);
        }
        (chain, path)
    }

    /// Everything on a published reference: joint sides, joint origins, motion links, motion
    /// traces and the references that forward one.
    pub fn all_published_users(&self) -> Vec<PublishedUser> {
        let a = &self.assembly;
        let mut out = Vec::new();
        let mut add = |kind, id, name: &str, o: &JointOrigin| {
            if let Some(item) = o.published {
                let (chain, path) = self.published_way(item);
                let occurrences = o.occurrences().filter(|o| *o != 0).chain(path).collect();
                out.push(PublishedUser { kind, id, name: name.to_string(), occurrences, chain });
            }
        };
        for j in &a.joints {
            add(PublishedUserKind::JointSide { second: false }, j.id, &j.name, &j.a);
            add(PublishedUserKind::JointSide { second: true }, j.id, &j.name, &j.b);
        }
        for o in &a.origins {
            add(PublishedUserKind::JointOrigin, 0, &o.name, &o.origin);
        }
        for coupling in a.links.iter().filter_map(|l| l.coupling.as_ref()) {
            for size in coupling.sizes() {
                if let super::Size::Circle(o) = size {
                    add(PublishedUserKind::MotionLink, 0, "", o);
                }
            }
            if let super::Coupling::Cam(cam) = coupling
                && let Some(tip) = &cam.tip
            {
                add(PublishedUserKind::MotionLink, 0, "", tip);
            }
        }
        for t in &a.traces {
            add(PublishedUserKind::MotionTrace, 0, "", &t.point);
        }
        for r in &a.published {
            let (mut chain, path) = self.published_way(r.id);
            chain.remove(0);
            if !chain.is_empty() {
                out.push(PublishedUser { kind: PublishedUserKind::Reference, id: r.id, name: r.name.clone(), occurrences: path, chain });
            }
        }
        out
    }

    /// What follows the reference `id`, directly or through references that forward it.
    pub fn published_users(&self, id: u64) -> Vec<PublishedUser> {
        let mut users = self.all_published_users();
        users.retain(|u| u.chain.contains(&id));
        users
    }
}

impl PublishedKind {
    /// It in words: `a frame`.
    pub fn with_article(self) -> &'static str {
        match self {
            PublishedKind::Frame => "a frame",
            PublishedKind::Plane => "a plane",
            PublishedKind::Axis => "an axis",
            PublishedKind::Diameter => "a diameter",
        }
    }
}

impl JointOrigin {
    /// This origin on the geometry it is on: itself, or for one on a published reference, the
    /// geometry behind the reference, through every placement it was forwarded from.
    pub fn sourced<'a>(&'a self, doc: &Document) -> Result<Cow<'a, JointOrigin>> {
        let Some(id) = self.published else { return Ok(Cow::Borrowed(self)) };
        let found = doc.published_trace(component_of(doc, self.part())?, id)?;
        if found.source.kind == PublishedKind::Diameter {
            return Err(DocError::Invalid(format!("published reference `{}` is a diameter, not a place", found.source.name)));
        }
        let mut inside = self.inside.clone();
        inside.extend(&found.path);
        Ok(Cow::Owned(JointOrigin { occurrence: self.occurrence, inside, published: None, snap: found.snap.clone() }))
    }
}

impl Snap {
    /// Why a component can't publish this snap as its own geometry: `None` when it can. A plane or
    /// an axis read in the world, through a placement, belongs to no component.
    pub fn not_the_components_own(&self, component: u64) -> Option<&'static str> {
        const WORLD: &str = "it is a plane or an axis of a placement, not of the component's own geometry";
        match self {
            Snap::Plane { plane, .. } => match plane.as_ref() {
                PlaneRef::Construction { .. } => None,
                PlaneRef::Datum { .. } => Some(WORLD),
                _ if component == 0 => None,
                _ => Some(WORLD),
            },
            Snap::Axis { axis, .. } => matches!(axis.as_ref(), AxisRef::Target(AxisTarget::Datum { .. })).then_some(WORLD),
            Snap::BetweenFaces { snap: Some(inner), .. } => inner.not_the_components_own(component),
            _ => None,
        }
    }

    /// Whether the snap's geometry says how its frame is turned about z, with nothing picked for
    /// it: a face's centre, a circle and an axis do not.
    pub fn has_its_own_turn(&self) -> bool {
        match self {
            Snap::Frame { x, .. } | Snap::Point { x, .. } => x.is_some(),
            Snap::Plane { .. } | Snap::SketchPoint { .. } => true,
            Snap::Edge { axis, .. } => axis.is_none(),
            Snap::BetweenFaces { snap, .. } => snap.as_ref().is_some_and(|s| s.has_its_own_turn()),
            Snap::FaceCenter { .. } | Snap::CircleCenter { .. } | Snap::Axis { .. } => false,
        }
    }
}
