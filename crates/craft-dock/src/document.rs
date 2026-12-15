//! Feature `document` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::document`]: when the user saves in the host, the app saves its
//! own work too.
//!
//! The runner leaves each request in the app's egui context before the pass that follows it. The
//! app takes it in that pass ([`take_save_request`]), saves as its own File › Save would (asking for
//! a file in its panel when its work has none), and answers ([`answer_save`]) in that pass or a
//! later one; the runner sends each answer to the host after the pass it was given in. The app
//! also says whether it has unsaved work ([`set_modified`]), which the host counts as its own.

use crate::envelope::Failure;
use crate::protocol::SaveOutcome;

/// The failure of a save that did not write, for `reason`.
pub fn write_failed(reason: impl Into<String>) -> Failure {
    Failure::refused(crate::protocol::codes::WRITE_FAILED, reason)
}

/// The host asked the app to save. Answer it with [`answer_save`] and its `req`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveRequest {
    /// The host's request, which the answer names.
    pub req: u64,
}

#[derive(Clone, Default)]
struct Requests(Vec<SaveRequest>);

#[derive(Clone, Default)]
struct Answers(Vec<(u64, Result<SaveOutcome, Failure>)>);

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

/// How the app's save for request `req` ended, or why it failed ([`write_failed`]).
pub fn answer_save(ctx: &egui::Context, req: u64, outcome: Result<SaveOutcome, Failure>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((req, outcome)));
}

/// Whether the app has work its file does not hold. Call it in any pass; the host hears when it
/// changes.
pub fn set_modified(ctx: &egui::Context, modified: bool) {
    ctx.data_mut(|data| data.insert_temp(modified_id(), Modified(Some(modified))));
}

/// The runner: hand the host's requests to the app before a pass.
pub(crate) fn give(ctx: &egui::Context, reqs: impl IntoIterator<Item = u64>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Requests>(requests_id()).0.extend(reqs.into_iter().map(|req| SaveRequest { req })));
}

/// The runner: the app's answers given since the last call.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u64, Result<SaveOutcome, Failure>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

/// The runner: whether the app has unsaved work, as it last said.
pub(crate) fn modified(ctx: &egui::Context) -> Option<bool> {
    ctx.data(|data| data.get_temp::<Modified>(modified_id())).and_then(|modified| modified.0)
}

/// The host's account of a guest's unsaved work (feature `document`): what `document.modified`
/// last said, and the host's saves the guest has not answered yet. A save answered `Saved` put the
/// guest's work on disk: it has nothing unsaved until it says so again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuestWork {
    modified: bool,
    saving: Vec<u64>,
}

impl GuestWork {
    /// The guest said whether it has unsaved work (`document.modified`).
    pub fn noted(&mut self, modified: bool) {
        self.modified = modified;
    }

    /// The host asked the guest to save, as request `req`.
    pub fn asked(&mut self, req: u64) {
        self.saving.push(req);
    }

    /// Request `req` was answered (or failed) with `outcome`.
    pub fn answered(&mut self, req: u64, outcome: &Result<SaveOutcome, Failure>) {
        self.saving.retain(|asked| *asked != req);
        if matches!(outcome, Ok(SaveOutcome::Saved { .. })) {
            self.modified = false;
        }
    }

    /// Whether the guest has work that is neither saved nor being saved: what a close or quit
    /// prompt asks about.
    pub fn unsaved(&self) -> bool {
        self.modified && self.saving.is_empty()
    }

    /// Whether a save the host asked for is still under way: a quit waits for it.
    pub fn saving(&self) -> bool {
        !self.saving.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_reach_the_app_in_order_and_answers_reach_the_runner_once() {
        let ctx = egui::Context::default();
        assert_eq!(take_save_request(&ctx), None);
        give(&ctx, [1, 2]);
        assert_eq!(take_save_request(&ctx), Some(SaveRequest { req: 1 }));
        answer_save(&ctx, 1, Ok(SaveOutcome::Saved { path: "a.fcm".into() }));
        assert_eq!(take_save_request(&ctx), Some(SaveRequest { req: 2 }));
        assert_eq!(take_save_request(&ctx), None);
        assert_eq!(answers(&ctx), vec![(1, Ok(SaveOutcome::Saved { path: "a.fcm".into() }))]);
        assert!(answers(&ctx).is_empty());
    }

    /// Unsaved work counts until a save is asked for; a save answered `Saved` clears it, a cancelled
    /// or failed one leaves it, and the guest saying so again counts it again.
    #[test]
    fn a_guests_work_is_unsaved_until_its_save_is_answered() {
        let mut work = GuestWork::default();
        assert!(!work.unsaved());
        work.noted(true);
        assert!(work.unsaved());
        work.asked(4);
        assert!(!work.unsaved() && work.saving(), "being saved: a quit waits for it, and asks nothing");
        work.answered(4, &Ok(SaveOutcome::Cancelled));
        assert!(work.unsaved() && !work.saving(), "no file was chosen: still unsaved");
        work.asked(5);
        work.answered(5, &Err(write_failed("disk full")));
        assert!(work.unsaved(), "a failed save leaves it unsaved");
        work.asked(6);
        work.answered(6, &Ok(SaveOutcome::Saved { path: "a.fcm".into() }));
        assert!(!work.unsaved() && !work.saving(), "saved");
        work.noted(true);
        assert!(work.unsaved(), "changed again");
    }
}
