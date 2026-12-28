//! Report declared semantic and direct routes independently of device tests.

use solidcraft_ui_intent::manipulation::{ManipulationSet, Motion, PairEdit, supports_version};
use solidcraft_ui_intent::{ActKind, Availability, HostCaps, InputSource, Node, NodeId, NodeKind};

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
    NoSetAt,
    NoPairActions,
    NoSurfaceActions,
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

/// Ordinary Set and revision-bearing SetAt share ActKind::Set.
/// Use the module's actual pair routes for this description.
#[derive(Clone, Copy)]
pub struct ExactRoutes<'a> {
    pub set_at: bool,
    pub canvas: &'a Node,
    pub pairs: &'a [PairEdit],
    pub attempt_revision: u64,
}

impl ExactRoutes<'_> {
    fn completes_pair(&self, operation: &NodeId) -> bool {
        let mut routes = self.pairs.iter().filter(|p| p.operation == *operation);
        let Some(pair) = routes.next() else { return false };
        routes.next().is_none() && pair.actions(self.attempt_revision).is_ok_and(|ids| self.has_actions(ids))
    }

    fn has_actions(&self, [accept, cancel]: [NodeId; 2]) -> bool {
        let NodeKind::Canvas { fallback, .. } = &self.canvas.kind else { return false };
        let NodeKind::Group { children, .. } = &fallback.kind else { return false };
        accept != cancel
            && [accept, cancel].iter().all(|id| {
                children
                    .iter()
                    .any(|child| child.id == *id && matches!(&child.kind, NodeKind::Action(a) if a.availability == Availability::Enabled && !a.busy))
            })
    }
}

/// Evaluate a validated description before projecting the negotiated wire
/// snapshot. A host needs a usable semantic route even when it can draw a grip.
/// Canvas support alone says nothing about which motions its presenter handles.
pub fn report<'a>(
    set: &'a ManipulationSet,
    caps: &HostCaps,
    negotiated: Option<u16>,
    exact: ExactRoutes<'_>,
    presents: impl Fn(&Motion) -> bool,
) -> Report<'a> {
    let pointer = caps.inputs.iter().any(|source| match source {
        InputSource::Mouse | InputSource::Pen | InputSource::Finger | InputSource::Ray | InputSource::Hands => true,
        InputSource::Keyboard | InputSource::Agent => false,
    });
    let route = |id: &NodeId, motion: &Motion| {
        if caps.inputs.is_empty() {
            Route::Unsupported(Reason::NoInput)
        } else if !caps.producible.contains(&ActKind::Set) {
            Route::Unsupported(Reason::NoSet)
        } else if !exact.set_at {
            Route::Unsupported(Reason::NoSetAt)
        } else if matches!(motion, Motion::Translate { .. }) && !exact.completes_pair(id) {
            Route::Unsupported(Reason::NoPairActions)
        } else if let Motion::Surface(surface) = motion
            && !surface.binding.actions(exact.attempt_revision).is_ok_and(|ids| exact.has_actions(ids))
        {
            Route::Unsupported(Reason::NoSurfaceActions)
        } else if !caps.producible.contains(&ActKind::Activate) {
            Route::Unsupported(Reason::NoActivation)
        } else if !supports_version(negotiated, set.version) {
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
    Report { operations: set.operations.iter().map(|op| (&op.id, route(&op.id, &op.motion))).collect() }
}
