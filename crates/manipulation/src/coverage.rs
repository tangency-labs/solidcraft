//! Report declared semantic and direct routes independently of device tests.

use solidcraft_ui_intent::manipulation::{ManipulationSet, Motion, VERSION};
use solidcraft_ui_intent::{ActKind, HostCaps, InputSource, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    ExactOnly(Reason),
    Unsupported(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    NoInput,
    NoSet,
    NoActivation,
    Version,
    NoPointer,
    NoCanvas,
    MissingPresenter,
}

#[derive(Debug)]
pub struct Report<'a> {
    pub operations: Vec<(&'a NodeId, Route)>,
}

impl Report<'_> {
    pub fn all_direct(&self) -> bool {
        !self.operations.is_empty() && self.operations.iter().all(|(_, route)| *route == Route::Direct)
    }
}

/// Evaluate a validated description before projecting the negotiated wire
/// snapshot. A host needs a usable semantic route even when it can draw a grip.
/// Canvas support alone says nothing about which motions its presenter handles.
pub fn report<'a>(set: &'a ManipulationSet, caps: &HostCaps, negotiated: Option<u16>, presents: impl Fn(&Motion) -> bool) -> Report<'a> {
    let pointer = caps.inputs.iter().any(|source| match source {
        InputSource::Mouse | InputSource::Pen | InputSource::Finger | InputSource::Ray | InputSource::Hands => true,
        InputSource::Keyboard | InputSource::Agent => false,
    });
    let route = |motion: &Motion| {
        if caps.inputs.is_empty() {
            Route::Unsupported(Reason::NoInput)
        } else if !caps.producible.contains(&ActKind::Set) {
            Route::Unsupported(Reason::NoSet)
        } else if !caps.producible.contains(&ActKind::Activate) {
            Route::Unsupported(Reason::NoActivation)
        } else if negotiated != Some(VERSION) || set.version != VERSION {
            Route::ExactOnly(Reason::Version)
        } else if !pointer {
            Route::ExactOnly(Reason::NoPointer)
        } else if !caps.producible.contains(&ActKind::Canvas) {
            Route::ExactOnly(Reason::NoCanvas)
        } else if !presents(motion) {
            Route::ExactOnly(Reason::MissingPresenter)
        } else {
            Route::Direct
        }
    };
    Report { operations: set.operations.iter().map(|op| (&op.id, route(&op.motion))).collect() }
}
