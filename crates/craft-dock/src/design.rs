//! Feature `design` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::design`]: the host's open design is the app's geometry. The host
//! names its file (never its contents); the app opens it as its own Open would, keeps its own model
//! referring to it, and answers.
//!
//! The runner leaves each message in the app's egui context before the pass that follows it; the
//! app takes them ([`take_requests`]) and answers each opened or changed design ([`answer`]).

/// What the host said about its design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesignRequest {
    /// The design file the app's geometry comes from now, its name, and the bodies the user works
    /// on (empty: all).
    Opened { serial: u64, path: String, name: String, bodies: Vec<String> },
    /// The same design changed: take it again.
    Changed { serial: u64, path: String, bodies: Vec<String> },
    /// The design is gone: keep the model, show the geometry is not live.
    Closed,
}

impl DesignRequest {
    /// The host's request, which the answer names; `Closed` asks for none.
    pub fn serial(&self) -> Option<u64> {
        match self {
            Self::Opened { serial, .. } | Self::Changed { serial, .. } => Some(*serial),
            Self::Closed => None,
        }
    }
}

#[derive(Clone, Default)]
struct Requests(Vec<DesignRequest>);

#[derive(Clone, Default)]
struct Answers(Vec<(u64, Result<(), String>)>);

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

/// Whether the design of message `serial` was opened (`Err`: why not).
pub fn answer(ctx: &egui::Context, serial: u64, result: Result<(), String>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((serial, result)));
}

/// The runner: hand the host's messages to the app before a pass.
pub(crate) fn give(ctx: &egui::Context, requests: Vec<DesignRequest>) {
    if requests.is_empty() {
        return;
    }
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Requests>(requests_id()).0.extend(requests));
}

/// The runner: the app's answers given since the last call.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u64, Result<(), String>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_reach_the_app_and_answers_the_runner_once() {
        let ctx = egui::Context::default();
        let opened = DesignRequest::Opened { serial: 3, path: "/d/bracket.solidcraft".into(), name: "Bracket".into(), bodies: vec!["Body1".into()] };
        give(&ctx, vec![opened.clone(), DesignRequest::Closed]);
        assert_eq!(take_requests(&ctx), vec![opened, DesignRequest::Closed]);
        assert!(take_requests(&ctx).is_empty());
        answer(&ctx, 3, Err("not a design".into()));
        assert_eq!(answers(&ctx), vec![(3, Err("not a design".into()))]);
        assert!(answers(&ctx).is_empty());
    }
}
