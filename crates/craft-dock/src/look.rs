//! Feature `look` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::look`]: the host's look, as it resolved it, becomes the app's
//! own. It reaches the app before a pass ([`take`]); the app installs it and answers ([`answer`]),
//! which the runner sends to the host.

use crate::protocol::Look;

#[derive(Clone, Default)]
struct Given(Option<(u64, Look)>);

#[derive(Clone, Default)]
struct Answers(Vec<(u64, Result<(), String>)>);

fn given_id() -> egui::Id {
    egui::Id::unique("craft_dock::look::given")
}

fn answers_id() -> egui::Id {
    egui::Id::unique("craft_dock::look::answers")
}

/// The host's newest look and its serial, when one came since the last call.
pub fn take(ctx: &egui::Context) -> Option<(u64, Look)> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given>(given_id()).0.take())
}

/// The app took the host's look number `serial` as its own, or could not, for the error's reason.
pub fn answer(ctx: &egui::Context, serial: u64, result: Result<(), String>) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Answers>(answers_id()).0.push((serial, result)));
}

/// The runner: hand the host's look to the app before a pass. A newer one replaces one not taken,
/// whose request is returned, for the runner to answer.
pub(crate) fn give(ctx: &egui::Context, serial: u64, look: Look) -> Option<u64> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Given>(given_id()).0.replace((serial, look))).map(|(replaced, _)| replaced)
}

/// The runner: take back look `serial` if the app has not taken it. Returns whether it had not.
pub(crate) fn withdraw(ctx: &egui::Context, serial: u64) -> bool {
    ctx.data_mut(|data| {
        let given = &mut data.get_temp_mut_or_default::<Given>(given_id()).0;
        let waiting = given.as_ref().is_some_and(|(given, _)| *given == serial);
        if waiting {
            *given = None;
        }
        waiting
    })
}

/// The runner: the answers the app gave in the last pass.
pub(crate) fn answers(ctx: &egui::Context) -> Vec<(u64, Result<(), String>)> {
    ctx.data_mut(|data| std::mem::take(&mut data.get_temp_mut_or_default::<Answers>(answers_id()).0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The newest look replaces one the app has not taken, whose request the runner answers; the
    /// app's answers go once.
    #[test]
    fn the_newest_look_is_taken_and_answered_once() {
        let ctx = egui::Context::default();
        let look = |dark| Look { dark, colors: [("accent".to_owned(), vec!["#3d7eeaff".to_owned()])].into_iter().collect() };
        assert_eq!(give(&ctx, 1, look(false)), None);
        assert_eq!(give(&ctx, 2, look(true)), Some(1));
        assert!(!withdraw(&ctx, 1));
        assert_eq!(take(&ctx), Some((2, look(true))));
        assert_eq!(take(&ctx), None);
        answer(&ctx, 2, Ok(()));
        assert_eq!(answers(&ctx), vec![(2, Ok(()))]);
        assert!(answers(&ctx).is_empty());
    }
}
