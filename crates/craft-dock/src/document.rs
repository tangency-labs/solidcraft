//! Feature `document` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::document`]: when the user saves in the host, the app saves its
//! own work too.
//!
//! The runner leaves each request in the app's egui context before the pass that follows it. The
//! app takes it in that pass ([`take_save_request`]), saves as its own File › Save would (asking for
//! a file in its panel when its work has none), and answers ([`answer_save`]) in that pass or a
//! later one; the runner sends each answer to the host after the pass it was given in. The app
//! also says whether it has unsaved work ([`set_modified`]), which the host counts as its own.

use crate::protocol::SaveOutcome;

/// The host asked the app to save. Answer it with [`answer_save`] and its `serial`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveRequest {
    /// The host's request, which the answer names.
    pub serial: u64,
}

#[derive(Clone, Default)]
struct Requests(Vec<SaveRequest>);

#[derive(Clone, Default)]
struct Answers(Vec<(u64, Result<SaveOutcome, String>)>);

#[derive(Clone, Default)]
struct Modified(Option<bool>);

fn requests_id() -> egui::Id {
    egui::Id::unique("craft_dock::document::requests")
}

fn answers_id() -> egui::Id {
    egui::Id::unique("craft_dock::document::answers")
}

fn modified_id() -> egui::Id {
    egui::Id::unique("craft_dock::document::modified")
}

/// The oldest save the host asked for that the app has not taken yet. Outside a guest, never any.
pub fn take_save_request(ctx: &egui::Context) -> Option<SaveRequest> {
    ctx.data_mut(|data| {
        let requests = data.get_temp_mut_or_default::<Requests>(requests_id());
        (!requests.0.is_empty()).then(|| requests.0.remove(0))
    })
}

/// How the app's save for request `serial` ended, or why it failed.
pub fn answer_save(ctx: &egui::Context, serial: u64, outcome: Result<SaveOutcome, String>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((serial, outcome)));
}

/// Whether the app has work its file does not hold. Call it in any pass; the host hears when it
/// changes.
pub fn set_modified(ctx: &egui::Context, modified: bool) {
    ctx.data_mut(|data| data.insert_temp(modified_id(), Modified(Some(modified))));
}

/// The runner: hand the host's requests to the app before a pass.
pub(crate) fn give(ctx: &egui::Context, serials: impl IntoIterator<Item = u64>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Requests>(requests_id()).0.extend(serials.into_iter().map(|serial| SaveRequest { serial })));
}

/// The runner: the app's answers given since the last call.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u64, Result<SaveOutcome, String>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

/// The runner: whether the app has unsaved work, as it last said.
pub(crate) fn modified(ctx: &egui::Context) -> Option<bool> {
    ctx.data(|data| data.get_temp::<Modified>(modified_id())).and_then(|modified| modified.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_reach_the_app_in_order_and_answers_reach_the_runner_once() {
        let ctx = egui::Context::default();
        assert_eq!(take_save_request(&ctx), None);
        give(&ctx, [1, 2]);
        assert_eq!(take_save_request(&ctx), Some(SaveRequest { serial: 1 }));
        answer_save(&ctx, 1, Ok(SaveOutcome::Saved { path: "a.fcm".into() }));
        assert_eq!(take_save_request(&ctx), Some(SaveRequest { serial: 2 }));
        assert_eq!(take_save_request(&ctx), None);
        assert_eq!(answers(&ctx), vec![(1, Ok(SaveOutcome::Saved { path: "a.fcm".into() }))]);
        assert!(answers(&ctx).is_empty());
    }
}
