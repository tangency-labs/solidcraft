//! Feature `design`: the host's open design is the app's geometry. The host gives its file's bytes
//! (beside the message, on every platform) and its name; the app opens the design from those bytes
//! as its own Open would, keeps its own model referring to it, and answers.
//!
//! The runner leaves each message in the app's egui context before the pass that follows it; the
//! app takes them ([`take_requests`]) and answers each opened or changed design ([`answer`]).

use crate::envelope::Failure;

/// The failure of a design the app cannot read, for `reason`.
pub fn unreadable(reason: impl Into<String>) -> Failure {
    Failure::refused(crate::protocol::codes::DESIGN_UNREADABLE, reason)
}

/// A design's file as the host gave it: its bytes, and where the host keeps the file on this
/// computer (the desktop's saved design), for the app's model to refer to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignFile {
    pub bytes: std::sync::Arc<Vec<u8>>,
    pub path: Option<String>,
}

/// What the host said about its design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesignRequest {
    /// The design the app's geometry comes from now: its name (as the host shows it), its file,
    /// and the bodies the user works on (empty: all).
    Opened { req: u64, name: String, file: DesignFile, bodies: Vec<String> },
    /// The same design changed: take it again, as one change of the design the app has.
    Changed { req: u64, file: DesignFile, bodies: Vec<String> },
    /// The design is gone: keep the model, show the geometry is not live.
    Closed,
}

impl DesignRequest {
    /// The host's `design.open`, request `req`, with its file's `bytes`.
    pub(crate) fn opened(req: u64, open: crate::protocol::DesignOpen, bytes: Vec<u8>) -> Self {
        let crate::protocol::DesignOpen { name, bodies, path, .. } = open;
        Self::Opened { req, name, file: DesignFile { bytes: std::sync::Arc::new(bytes), path }, bodies }
    }

    /// The host's `design.change`, request `req`, with its file's `bytes`.
    pub(crate) fn changed(req: u64, change: crate::protocol::DesignChange, bytes: Vec<u8>) -> Self {
        let crate::protocol::DesignChange { bodies, path, .. } = change;
        Self::Changed { req, file: DesignFile { bytes: std::sync::Arc::new(bytes), path }, bodies }
    }

    /// The host's request, which the answer names; `Closed` asks for none.
    pub fn req(&self) -> Option<u64> {
        match self {
            Self::Opened { req, .. } | Self::Changed { req, .. } => Some(*req),
            Self::Closed => None,
        }
    }
}

#[derive(Clone, Default)]
struct Requests(Vec<DesignRequest>);

#[derive(Clone, Default)]
struct Answers(Vec<(u64, Result<(), Failure>)>);

fn requests_id() -> egui::Id {
    egui::Id::unique("craft_dock::design::requests")
}

fn answers_id() -> egui::Id {
    egui::Id::unique("craft_dock::design::answers")
}

/// The host's design messages the app has not taken yet, oldest first.
pub fn take_requests(ctx: &egui::Context) -> Vec<DesignRequest> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Requests>(requests_id()).0))
}

/// Whether the design of request `req` was opened, or why not ([`unreadable`]).
pub fn answer(ctx: &egui::Context, req: u64, result: Result<(), Failure>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((req, result)));
}

/// The runner: hand the host's messages to the app before a pass.
pub(crate) fn give(ctx: &egui::Context, requests: Vec<DesignRequest>) {
    if requests.is_empty() {
        return;
    }
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Requests>(requests_id()).0.extend(requests));
}

/// The runner: the host withdrew request `req`. Returns whether the app had not taken it yet: it is
/// then answered as cancelled.
pub(crate) fn withdraw(ctx: &egui::Context, req: u64) -> bool {
    ctx.data_mut(|data| {
        let requests = &mut data.get_temp_mut_or_default::<Requests>(requests_id()).0;
        let before = requests.len();
        requests.retain(|request| request.req() != Some(req));
        requests.len() != before
    })
}

/// The runner: the app's answers given since the last call.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u64, Result<(), Failure>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_reach_the_app_and_answers_the_runner_once() {
        let ctx = egui::Context::default();
        let file = DesignFile { bytes: std::sync::Arc::new(b"design".to_vec()), path: Some("/d/bracket.solidcraft".into()) };
        let opened = DesignRequest::Opened { req: 3, name: "Bracket".into(), file, bodies: vec!["Body1".into()] };
        give(&ctx, vec![opened.clone(), DesignRequest::Closed]);
        assert_eq!(take_requests(&ctx), vec![opened, DesignRequest::Closed]);
        assert!(take_requests(&ctx).is_empty());
        answer(&ctx, 3, Err(unreadable("not a design")));
        assert_eq!(answers(&ctx), vec![(3, Err(unreadable("not a design")))]);
        assert!(answers(&ctx).is_empty());
    }
}
