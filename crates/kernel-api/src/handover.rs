//! Handing a body from one kernel to another, when the kernel an operation runs on does not
//! hold it.
//!
//! The body crosses in scx's neutral model ([`neutral`], `scx-cadir-model`: plain data, the
//! standard library only, STEP's topology with string ids). The kernel that holds the body
//! writes it ([`HeldBody::to_neutral`]) and the one that needs it reads it
//! ([`crate::HeldKernel::from_neutral`]). The giver's face and edge ids go with the model and
//! come back against the reader's, so an operation's history names the original body's faces and
//! edges.
//!
//! What a crossing could not keep is data beside the body ([`NotKept`]), never silent: a surface
//! held by its definition that crossed as its net, a curve that crossed as a fit. The giver names
//! what the model has no form for, the reader what it could not make again. What it made again a little
//! off, within the model's tolerance, is data too ([`Moved`]). The kernel that holds
//! the original keeps it, so nothing is lost by a crossing that says so.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use crate::HeldBody;

/// scx's neutral model: the data a kernel writes a body into ([`HeldBody::to_neutral`]).
pub use scx_cadir_model as neutral;

/// A body written in the neutral model ([`HeldBody::to_neutral`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NeutralBody {
    /// The model, in any order: this body alone, a model body for each of its solids, one for its sheets, one for
    /// its wire edges in no solid and one for its free vertices.
    pub model: neutral::Model,
    /// Each face of the body, by its id in [`HeldBody::topology`], with the id of the model face
    /// it is written as. One to one.
    pub faces: Vec<(u64, String)>,
    /// Each edge of the body, wire edges too, by its id in [`HeldBody::topology`], with the id of
    /// the model edge it is written as. One to one.
    ///
    /// An edge of no length (the pole of a sphere, the tip of a cone) is no edge here, nor in the
    /// body's topology, its history or its mesh: a record has none, and every edge after it would
    /// have another number there. Its loop closes at the vertex, and a loop of nothing else is that
    /// vertex ([`crate::HeldLoop::Vertex`]).
    pub edges: Vec<(u64, String)>,
    /// What the model does not hold of the body, by the body's own ids: a face or an edge of a body
    /// read ([`Item::MadeFace`], [`Item::MadeEdge`]) has no place here.
    pub not_kept: Vec<NotKept>,
}

/// A body one kernel took over from another ([`crate::HeldKernel::from_neutral`]).
#[derive(Clone, Debug)]
pub struct HandedOver<B = Arc<dyn HeldBody>> {
    /// The body as the receiving kernel holds it.
    pub body: B,
    /// Each face of the original body, by its id there, with the id of the face it became in
    /// `body`. A face the reading split is listed once for each piece ([`HandedOver::split_faces`]).
    pub faces: Vec<(u64, u64)>,
    /// Each edge of the original body, by its id there, with the id of the edge it became, as
    /// `faces`.
    pub edges: Vec<(u64, u64)>,
    /// The faces of `body` that come from no face the giver named.
    pub made_faces: Vec<u64>,
    /// The edges of `body` the reading made (a seam on a closed surface), or that it cannot
    /// follow back to an edge the giver named.
    pub made_edges: Vec<u64>,
    /// What the reader could not make again, by the original body's ids, and of a face or edge the
    /// giver named no original for, by its id in `body`. What the giver already said
    /// ([`NeutralBody::not_kept`]) is not repeated.
    pub not_kept: Vec<NotKept>,
    /// What the reader read a little off where the model has it, within the tolerance the model
    /// states. Nothing was lost, so none of it is in `not_kept`.
    pub moved: Vec<Moved>,
}

impl<B> HandedOver<B> {
    /// The original faces that became several.
    pub fn split_faces(&self) -> Vec<u64> {
        repeated(&self.faces)
    }

    /// The original edges that became several.
    pub fn split_edges(&self) -> Vec<u64> {
        repeated(&self.edges)
    }

    /// The same crossing with its body held another way.
    pub fn map<C>(self, hold: impl FnOnce(B) -> C) -> HandedOver<C> {
        HandedOver {
            body: hold(self.body),
            faces: self.faces,
            edges: self.edges,
            made_faces: self.made_faces,
            made_edges: self.made_edges,
            not_kept: self.not_kept,
            moved: self.moved,
        }
    }
}

/// The originals listed more than once, in order.
fn repeated(pairs: &[(u64, u64)]) -> Vec<u64> {
    let mut count = BTreeMap::<u64, usize>::new();
    for (from, _) in pairs {
        *count.entry(*from).or_default() += 1;
    }
    count.into_iter().filter_map(|(id, n)| (n > 1).then_some(id)).collect()
}

/// A face or edge that did not cross whole: its geometry did, as a net or a curve within the
/// tolerance the model states for it, or as itself on another parameter
/// ([`NotKeptReason::FormParameters`]). The one that has no geometry of its own in the body read is
/// a [`DefinitionKind::Whole`]. A wire edge is an edge here like any other. A free vertex is never
/// listed: it is its point and tolerance, and both cross.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotKept {
    /// The face or edge, by its id in the original body where it has one.
    pub item: Item,
    /// What it was.
    pub kind: DefinitionKind,
    /// Why that did not cross.
    pub reason: NotKeptReason,
}

impl fmt::Display for NotKept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} {}", self.item, self.kind, self.reason)
    }
}

/// A face or edge that was read a little off where the model has it, by no more than the tolerance
/// the model states there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    /// The face or edge, by its id in the original body where it has one.
    pub item: Item,
    /// What is off.
    pub what: MovedWhat,
    /// The most it is off, mm.
    pub distance: f64,
}

impl fmt::Display for Moved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}, at most {:e} mm off", self.item, self.what, self.distance)
    }
}

/// What of a face or edge was read a little off ([`Moved`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MovedWhat {
    /// A face's surface, read as a simpler one: a net as the plane or the cylinder it is.
    Surface,
    /// A face's net, still a net: it was closed or joined, or had a side made a point or a fold
    /// taken out.
    Net,
    /// The trim line of an edge on a face, fitted there. The edge's own curve is as it was given.
    TrimFitted,
    /// The trim line of an edge on a face, laid there by projecting the edge onto it. The edge's own
    /// curve is as it was given.
    TrimProjected,
}

impl fmt::Display for MovedWhat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MovedWhat::Surface => "its surface is read as a simpler one",
            MovedWhat::Net => "its net was closed or joined, or a side or a fold of it taken out",
            MovedWhat::TrimFitted => "its trim line on a face was fitted",
            MovedWhat::TrimProjected => "its trim line on a face was laid by projection",
        })
    }
}

/// A face or an edge of the original body; or one of the body read, where the model has it and the
/// giver named no original for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    /// A face, by its id.
    Face(u64),
    /// An edge, by its id.
    Edge(u64),
    /// A face of the body read, by its id there: one of [`HandedOver::made_faces`].
    MadeFace(u64),
    /// An edge of the body read, by its id there: one of [`HandedOver::made_edges`].
    MadeEdge(u64),
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Item::Face(id) => write!(f, "face {id}"),
            Item::Edge(id) => write!(f, "edge {id}"),
            Item::MadeFace(id) => write!(f, "face {id} of the body read"),
            Item::MadeEdge(id) => write!(f, "edge {id} of the body read"),
        }
    }
}

/// What a face or edge whose definition did not cross was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DefinitionKind {
    /// A round or chamfer by its supports, size and spine.
    Blend,
    /// A surface at a distance from another.
    Offset,
    /// A surface at a distance from a round or chamfer.
    BlendOffset,
    /// A piece of a ball without a frame of its own.
    BallPatch,
    /// A profile carried by a screw motion (a thread's flank, a coil).
    ScrewWall,
    /// A curve swept along a line.
    Extrusion,
    /// A curve turned about an axis.
    Revolution,
    /// A torus.
    Torus,
    /// The curve two surfaces meet in.
    IntersectionCurve,
    /// A circle or an ellipse.
    Conic,
    /// A straight line.
    Line,
    /// Straight segments in a row.
    Polyline,
    /// A plane, cylinder, cone, sphere or torus held on a net with parameters of its own.
    Form,
    /// A surface given by another construction (a profile that changes size along its path, a
    /// drafted wall, a face bent with its body).
    Construction,
    /// An edge of no length.
    Point,
    /// The face or edge itself: the body read has none that is known to be it.
    Whole,
}

impl fmt::Display for DefinitionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DefinitionKind::Blend => "a round or chamfer",
            DefinitionKind::Offset => "an offset surface",
            DefinitionKind::BlendOffset => "an offset of a round or chamfer",
            DefinitionKind::BallPatch => "a ball patch",
            DefinitionKind::ScrewWall => "a screw wall",
            DefinitionKind::Extrusion => "an extruded surface",
            DefinitionKind::Revolution => "a revolved surface",
            DefinitionKind::Torus => "a torus",
            DefinitionKind::IntersectionCurve => "an intersection curve",
            DefinitionKind::Conic => "a circle or ellipse",
            DefinitionKind::Line => "a line",
            DefinitionKind::Polyline => "a polyline",
            DefinitionKind::Form => "an analytic surface held on a net",
            DefinitionKind::Construction => "a surface given by its construction",
            DefinitionKind::Point => "an edge of no length",
            DefinitionKind::Whole => "the whole of it",
        })
    }
}

/// Why a definition did not cross.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotKeptReason {
    /// The neutral model has no form for it: only its net or curve is in the model.
    NotCarried,
    /// It crossed as what it is, but not the NURBS form the giver runs its parameter on: the
    /// interval and pcurves over that form are left out, and the interval is stated on the curve.
    FormParameters,
    /// Another reason, in words.
    Other(String),
}

impl fmt::Display for NotKeptReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotKeptReason::NotCarried => f.write_str("whose definition is not carried"),
            NotKeptReason::FormParameters => f.write_str("without its NURBS form, whose interval and pcurves are not carried"),
            NotKeptReason::Other(why) => write!(f, "not kept: {why}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_listed_for_two_pieces_is_split_and_the_rest_are_not() {
        let crossed = HandedOver {
            body: (),
            faces: vec![(7, 0), (3, 1), (7, 2)],
            edges: vec![(1, 0)],
            made_faces: vec![],
            made_edges: vec![1],
            not_kept: vec![],
            moved: vec![Moved { item: Item::Face(3), what: MovedWhat::Net, distance: 2e-6 }],
        };
        assert_eq!(crossed.split_faces(), [7]);
        assert!(crossed.split_edges().is_empty());
        let held = crossed.map(|()| 5);
        assert_eq!((held.body, held.moved.len()), (5, 1));
    }

    #[test]
    fn what_was_read_a_little_off_is_said_in_words() {
        let moved = Moved { item: Item::Edge(2), what: MovedWhat::TrimFitted, distance: 2.5e-6 };
        assert_eq!(moved.to_string(), "edge 2: its trim line on a face was fitted, at most 2.5e-6 mm off");
    }

    #[test]
    fn what_did_not_cross_is_said_in_words() {
        let lost = NotKept { item: Item::Face(4), kind: DefinitionKind::Blend, reason: NotKeptReason::NotCarried };
        assert_eq!(lost.to_string(), "face 4: a round or chamfer whose definition is not carried");
        let lost = NotKept { item: Item::Edge(2), kind: DefinitionKind::Conic, reason: NotKeptReason::Other("no angles".into()) };
        assert_eq!(lost.to_string(), "edge 2: a circle or ellipse not kept: no angles");
        let lost = NotKept { item: Item::MadeFace(3), kind: DefinitionKind::Offset, reason: NotKeptReason::NotCarried };
        assert_eq!(lost.to_string(), "face 3 of the body read: an offset surface whose definition is not carried");
    }
}
