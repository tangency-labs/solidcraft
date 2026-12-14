//! Feature `commands` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::commands`]: the host runs the app's own commands, the methods of
//! its control channel, through the docking channel: one control layer for both apps.
//!
//! The runner leaves each request in the app's egui context before the pass that follows it; the
//! app takes them ([`take_runs`]), runs each as its control channel would, and answers
//! ([`answer`]) in that pass or a later one (a command that waits for a job answers when it ends).

/// One command the host asked the app to run. Answer it with [`answer`] and its `serial`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRequest {
    /// The host's request, which the answer names.
    pub serial: u64,
    /// A method of the app's control channel (FieldCraft: `engine.execute`, `job.wait`).
    pub command: String,
    pub params: serde_json::Value,
}

#[derive(Clone, Default)]
struct Requests(Vec<RunRequest>);

#[derive(Clone, Default)]
struct Answers(Vec<(u64, Result<serde_json::Value, String>)>);

fn requests_id() -> egui::Id {
    egui::Id::unique("craft_dock::commands::requests")
}

fn answers_id() -> egui::Id {
    egui::Id::unique("craft_dock::commands::answers")
}

/// The commands the host asked for that the app has not taken yet, oldest first.
pub fn take_runs(ctx: &egui::Context) -> Vec<RunRequest> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Requests>(requests_id()).0))
}

/// The reply of command `serial`, or its error.
pub fn answer(ctx: &egui::Context, serial: u64, result: Result<serde_json::Value, String>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((serial, result)));
}

/// The runner: hand the host's requests to the app before a pass.
pub(crate) fn give(ctx: &egui::Context, runs: Vec<RunRequest>) {
    if runs.is_empty() {
        return;
    }
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Requests>(requests_id()).0.extend(runs));
}

/// The runner: the app's answers given since the last call.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u64, Result<serde_json::Value, String>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_reach_the_app_and_answers_the_runner_once() {
        let ctx = egui::Context::default();
        let run = RunRequest { serial: 7, command: "engine.execute".into(), params: serde_json::json!({"command": "mesh.generate"}) };
        give(&ctx, vec![run.clone()]);
        assert_eq!(take_runs(&ctx), vec![run]);
        assert!(take_runs(&ctx).is_empty());
        answer(&ctx, 7, Ok(serde_json::json!({"elements": 10})));
        assert_eq!(answers(&ctx), vec![(7, Ok(serde_json::json!({"elements": 10})))]);
        assert!(answers(&ctx).is_empty());
    }
}
