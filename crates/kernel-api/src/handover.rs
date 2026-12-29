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
//! what the model has no form for, the reader what it could not make again. The kernel that holds
//! the original keeps it, so nothing is lost by a crossing that says so.
//!
//! A body whose neutral model is not given or not read crosses as STEP text ([`StepBody`],
//! [`hand_over`]); one that gives neither is refused as unsupported.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use crate::{BackendError, HeldBody, HeldKernel};

/// scx's neutral model: the data a kernel writes a body into ([`HeldBody::to_neutral`]).
pub use scx_cadir_model as neutral;

/// A body written in the neutral model ([`HeldBody::to_neutral`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NeutralBody {
    /// The model: this body alone, a model body for each of its solids, one for its sheets, one for
    /// its wire edges in no solid and one for its free vertices.
    pub model: neutral::Model,
    /// Each face of the body, by its id in [`HeldBody::topology`], with the id of the model face
    /// it is written as. One to one.
    pub faces: Vec<(u64, String)>,
    /// Each edge of the body, wire edges too, by its id in [`HeldBody::topology`], with the id of
    /// the model edge it is written as. One to one.
    pub edges: Vec<(u64, String)>,
    /// What the model does not hold of the body, by the body's own ids.
    pub not_kept: Vec<NotKept>,
}

/// A body written as STEP text ([`HeldBody::to_step`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StepBody {
    /// The STEP file: one part of one body.
    pub text: String,
    /// Each face of the body, by its id in [`HeldBody::topology`], with the instance number of
    /// the face entity (`ADVANCED_FACE`) written for it.
    pub faces: Vec<(u64, u64)>,
    /// Each edge of the body, by its id, with the instance number of its `EDGE_CURVE`; empty
    /// where the writer does not say.
    pub edges: Vec<(u64, u64)>,
}

/// A body one kernel took over from another ([`HeldKernel::from_neutral`], [`HeldKernel::from_step`]).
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
    /// What the reader could not make again, by the original body's ids. What the giver already
    /// said ([`NeutralBody::not_kept`]) is not repeated.
    pub not_kept: Vec<NotKept>,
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
/// ([`NotKeptReason::FormParameters`]). A wire edge is an edge here like any other. A free vertex
/// is never listed: it is its point and tolerance, and both cross.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotKept {
    /// The face or edge, by its id in the original body.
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

/// A face or an edge of the original body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    /// A face, by its id.
    Face(u64),
    /// An edge, by its id.
    Edge(u64),
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Item::Face(id) => write!(f, "face {id}"),
            Item::Edge(id) => write!(f, "edge {id}"),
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
    /// A surface given by another construction (a drafted wall, a face bent with its body).
    Construction,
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
            DefinitionKind::Construction => "a surface given by its construction",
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

/// How a body crossed ([`hand_over`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handover {
    /// Through the neutral model.
    Neutral,
    /// As STEP text.
    Step,
}

/// `body` taken over by a receiving kernel: through the neutral model when `body` gives it and
/// `from_neutral` reads it, else as STEP text when `body` gives that and `from_step` reads it.
/// Refused as unsupported when `body` gives neither; when every way that was tried failed, the
/// last failure is given.
pub fn hand_over<T>(
    body: &dyn HeldBody,
    from_neutral: impl FnOnce(&NeutralBody) -> Option<Result<T, BackendError>>,
    from_step: impl FnOnce(&StepBody) -> Option<Result<T, BackendError>>,
) -> Result<(T, Handover), BackendError> {
    let mut failed = None;
    match body.to_neutral() {
        Some(Ok(n)) => match from_neutral(&n) {
            Some(Ok(t)) => return Ok((t, Handover::Neutral)),
            Some(Err(e)) => failed = Some(e),
            None => {}
        },
        Some(Err(e)) => failed = Some(e),
        None => {}
    }
    match body.to_step() {
        Some(Ok(s)) => match from_step(&s) {
            Some(Ok(t)) => return Ok((t, Handover::Step)),
            Some(Err(e)) => failed = Some(e),
            None => {}
        },
        Some(Err(e)) => failed = Some(e),
        None => {}
    }
    Err(failed.unwrap_or_else(|| {
        BackendError::Unsupported(format!("handing a body {} holds to another kernel: it gives neither the neutral model nor STEP", body.backend()))
    }))
}

/// `body` taken over by `kernel` ([`hand_over`] through the kernel's own readers).
pub fn hand_to(body: &dyn HeldBody, kernel: &dyn HeldKernel) -> Result<(HandedOver, Handover), BackendError> {
    let (made, way) = hand_over(body, |n| kernel.from_neutral(n), |s| kernel.from_step(s)).map_err(|e| match e {
        BackendError::Unsupported(why) => BackendError::Unsupported(format!("{why} that {} reads", kernel.backend())),
        other => other,
    })?;
    Ok((made, way))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BackendId;

    #[test]
    fn a_face_listed_for_two_pieces_is_split_and_the_rest_are_not() {
        let crossed = HandedOver {
            body: (),
            faces: vec![(7, 0), (3, 1), (7, 2)],
            edges: vec![(1, 0)],
            made_faces: vec![],
            made_edges: vec![1],
            not_kept: vec![],
        };
        assert_eq!(crossed.split_faces(), [7]);
        assert!(crossed.split_edges().is_empty());
        assert_eq!(crossed.map(|()| 5).body, 5);
    }

    #[test]
    fn what_did_not_cross_is_said_in_words() {
        let lost = NotKept { item: Item::Face(4), kind: DefinitionKind::Blend, reason: NotKeptReason::NotCarried };
        assert_eq!(lost.to_string(), "face 4: a round or chamfer whose definition is not carried");
        let lost = NotKept { item: Item::Edge(2), kind: DefinitionKind::Conic, reason: NotKeptReason::Other("no angles".into()) };
        assert_eq!(lost.to_string(), "edge 2: a circle or ellipse not kept: no angles");
    }

    /// A body that gives the ways it is told to.
    #[derive(Debug)]
    struct Gives {
        neutral: Option<Result<(), BackendError>>,
        step: Option<Result<(), BackendError>>,
    }

    fn model() -> neutral::Model {
        neutral::Model {
            units: neutral::LengthUnit::Millimetre,
            tolerance: None,
            description: Vec::new(),
            bodies: Vec::new(),
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            coedges: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            curves: Vec::new(),
            surfaces: Vec::new(),
            sources: Vec::new(),
        }
    }

    impl HeldBody for Gives {
        fn backend(&self) -> BackendId {
            BackendId("gives")
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn to_neutral(&self) -> Option<Result<NeutralBody, BackendError>> {
            self.neutral
                .clone()
                .map(|r| r.map(|()| NeutralBody { model: model(), faces: vec![(7, "f7".into())], edges: Vec::new(), not_kept: Vec::new() }))
        }
        fn to_step(&self) -> Option<Result<StepBody, BackendError>> {
            self.step.clone().map(|r| r.map(|()| StepBody { text: "ISO-10303-21;".into(), faces: vec![(7, 12)], edges: Vec::new() }))
        }
    }

    fn read(body: &Gives, neutral_reads: bool) -> Result<(String, Handover), BackendError> {
        hand_over(
            body,
            |n| Some(if neutral_reads { Ok(n.faces[0].1.clone()) } else { Err(BackendError::Failed("unread".into())) }),
            |s| Some(Ok(format!("#{}", s.faces[0].1))),
        )
    }

    #[test]
    fn the_neutral_model_comes_first_then_step() {
        let both = Gives { neutral: Some(Ok(())), step: Some(Ok(())) };
        assert_eq!(read(&both, true), Ok(("f7".into(), Handover::Neutral)));
        // A neutral model the receiver does not read falls back to STEP.
        assert_eq!(read(&both, false), Ok(("#12".into(), Handover::Step)));
        let step = Gives { neutral: None, step: Some(Ok(())) };
        assert_eq!(read(&step, true), Ok(("#12".into(), Handover::Step)));
        // A neutral model the giver fails to write falls back to STEP too.
        let broken = Gives { neutral: Some(Err(BackendError::Failed("no".into()))), step: Some(Ok(())) };
        assert_eq!(read(&broken, true), Ok(("#12".into(), Handover::Step)));
    }

    #[test]
    fn a_body_that_gives_neither_is_unsupported() {
        let none = Gives { neutral: None, step: None };
        assert!(matches!(read(&none, true), Err(BackendError::Unsupported(w)) if w.contains("gives")));
        // The failure of the only way tried is what comes back.
        let failing = Gives { neutral: Some(Ok(())), step: None };
        assert_eq!(read(&failing, false), Err(BackendError::Failed("unread".into())));
    }
}
