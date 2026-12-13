//! Feature `look` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::look`]: the host's look, as it resolved it, becomes the app's
//! own. It reaches the app before a pass ([`take`]); the app installs it and answers ([`answer`]),
//! which the runner sends to the host.

use crate::protocol::Look;

#[derive(Clone, Default)]
struct Given(Option<(u32, Look)>);

#[derive(Clone, Default)]
struct Answers(Vec<(u32, Result<(), String>)>);

fn given_id() -> egui::Id {
    egui::Id::unique("craft_embed::look::given")
}

fn answers_id() -> egui::Id {
    egui::Id::unique("craft_embed::look::answers")
}

/// The host's newest look and its serial, when one came since the last call.
pub fn take(ctx: &egui::Context) -> Option<(u32, Look)> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given>(given_id()).0.take())
}

/// The app took the host's look number `serial` as its own, or could not, for the error's reason.
pub fn answer(ctx: &egui::Context, serial: u32, result: Result<(), String>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((serial, result)));
}

/// The runner: hand the host's look to the app before a pass; a newer one replaces one not taken.
pub(crate) fn give(ctx: &egui::Context, serial: u32, look: Look) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given>(given_id()).0 = Some((serial, look)));
}

/// The runner: the answers the app gave in the last pass.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u32, Result<(), String>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The newest look replaces one the app has not taken; the answers go once.
    #[test]
    fn the_newest_look_is_taken_and_answered_once() {
        let ctx = egui::Context::default();
        let look = |dark| Look { dark, colors: [("accent".to_owned(), vec!["#3d7eeaff".to_owned()])].into_iter().collect() };
        give(&ctx, 1, look(false));
        give(&ctx, 2, look(true));
        assert_eq!(take(&ctx), Some((2, look(true))));
        assert_eq!(take(&ctx), None);
        answer(&ctx, 2, Ok(()));
        assert_eq!(answers(&ctx), vec![(2, Ok(()))]);
        assert!(answers(&ctx).is_empty());
    }
}
