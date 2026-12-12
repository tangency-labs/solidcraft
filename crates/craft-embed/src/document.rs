//! Feature `document` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::document`]: when the user saves in the host, the app saves its
//! own work too.
//!
//! The runner leaves each request in the app's egui context before the pass that follows it. The
//! app takes it in that pass ([`take_save_request`]), saves as its own File › Save would (asking for
//! a file in its panel when its work has none), and answers ([`answer_save`]) in that pass or a
//! later one; the runner sends each answer to the host after the pass it was given in.

use crate::protocol::SaveOutcome;

/// The host asked the app to save. Answer it with [`answer_save`] and its `serial`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveRequest {
    pub serial: u32,
}

#[derive(Clone, Default)]
struct Requests(Vec<SaveRequest>);

#[derive(Clone, Default)]
struct Answers(Vec<(u32, SaveOutcome)>);

fn requests_id() -> egui::Id {
    egui::Id::unique("craft_embed::document::requests")
}

fn answers_id() -> egui::Id {
    egui::Id::unique("craft_embed::document::answers")
}

/// The oldest save the host asked for that the app has not taken yet. Outside a guest, never any.
pub fn take_save_request(ctx: &egui::Context) -> Option<SaveRequest> {
    ctx.data_mut(|data| {
        let requests = data.get_temp_mut_or_default::<Requests>(requests_id());
        (!requests.0.is_empty()).then(|| requests.0.remove(0))
    })
}

/// How the app's save for request `serial` ended.
pub fn answer_save(ctx: &egui::Context, serial: u32, outcome: SaveOutcome) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((serial, outcome)));
}

/// The runner: hand the host's requests to the app before a pass.
pub(crate) fn give(ctx: &egui::Context, serials: impl IntoIterator<Item = u32>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Requests>(requests_id()).0.extend(serials.into_iter().map(|serial| SaveRequest { serial })));
}

/// The runner: the app's answers given since the last call.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u32, SaveOutcome)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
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
        answer_save(&ctx, 1, SaveOutcome::Saved { path: "a.fcm".into() });
        assert_eq!(take_save_request(&ctx), Some(SaveRequest { serial: 2 }));
        assert_eq!(take_save_request(&ctx), None);
        assert_eq!(answers(&ctx), vec![(1, SaveOutcome::Saved { path: "a.fcm".into() })]);
        assert!(answers(&ctx).is_empty());
    }
}
