//! Handing a body from one kernel to another, when the kernel an operation runs on does not
//! hold it.
//!
//! The body crosses through scx's neutral model ([`neutral`], `scx-cadir-model`: plain data, std
//! only, STEP's topology) first, and as STEP text when the neutral model is not given or not read.
//! A body that gives neither is refused as unsupported. Each way carries the giving kernel's face
//! and edge ids, so the receiving kernel names them back and an operation's history names the
//! original body's faces.

use crate::{BackendError, HeldBody, HeldKernel};

/// scx's neutral model: the data a kernel writes a body into ([`HeldBody::to_neutral`]).
pub use scx_cadir_model as neutral;

/// A body written in the neutral model ([`HeldBody::to_neutral`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NeutralBody {
    /// The model: one body.
    pub model: neutral::Model,
    /// Each face of the body, by its id in [`HeldBody::topology`], with the id of the model face
    /// it is written as.
    pub faces: Vec<(u64, String)>,
    /// Each edge of the body, by its id in [`HeldBody::topology`], with the id of the model edge
    /// it is written as.
    pub edges: Vec<(u64, String)>,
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

/// A body one kernel took over from another ([`HeldKernel::from_neutral`],
/// [`HeldKernel::from_step`]).
#[derive(Debug)]
pub struct HandedOver {
    /// The body as the receiving kernel holds it.
    pub body: std::sync::Arc<dyn HeldBody>,
    /// Each face of the original body, by its id there, with the id of the face it became in
    /// `body` (a face may become several, or none).
    pub faces: Vec<(u64, u64)>,
    /// Each edge of the original body, by its id there, with the id of the edge it became.
    pub edges: Vec<(u64, u64)>,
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
            self.neutral.clone().map(|r| r.map(|()| NeutralBody { model: model(), faces: vec![(7, "f7".into())], edges: Vec::new() }))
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
