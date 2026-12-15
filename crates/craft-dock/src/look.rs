//! Feature `look`: the host's look, as it resolved it, becomes the app's own. It reaches the app
//! before a pass ([`take`], through [`crate::handoff`]); the app installs it and answers
//! ([`answer`]), which the session sends to the host.

use crate::envelope::Failure;
use crate::protocol::Look;

/// The failure of a look the app cannot take, for `reason`.
pub fn refused(reason: impl Into<String>) -> Failure {
    Failure::refused(crate::protocol::codes::LOOK_REFUSED, reason)
}

/// The host's newest look and its request, when one came since the last call.
pub fn take(ctx: &egui::Context) -> Option<(u64, Look)> {
    crate::handoff::take(ctx, crate::protocol::LOOK.0)
}

/// The app took the host's look, request `req`, as its own, or could not ([`refused`]).
pub fn answer(ctx: &egui::Context, req: u64, result: Result<(), Failure>) {
    crate::handoff::answer(ctx, req, result.map(|()| serde_json::json!({})));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handoff::{ToApp, answers, give, withdraw};

    /// The newest look replaces one the app has not taken, whose request is answered replaced; the
    /// app's answers go once.
    #[test]
    fn the_newest_look_is_taken_and_answered_once() {
        let ctx = egui::Context::default();
        let look = |dark| Look { dark, colors: [("accent".to_owned(), vec!["#3d7eeaff".to_owned()])].into_iter().collect(), ..Look::default() };
        assert_eq!(give(&ctx, 1, ToApp::Look(look(false))), None);
        let replaced = give(&ctx, 2, ToApp::Look(look(true)));
        assert_eq!(replaced.map(|(req, failure)| (req, failure.code)), Some((1, crate::protocol::codes::LOOK_REPLACED.to_owned())));
        assert!(!withdraw(&ctx, 1));
        assert_eq!(take(&ctx), Some((2, look(true))));
        assert_eq!(take(&ctx), None);
        answer(&ctx, 2, Ok(()));
        assert_eq!(answers(&ctx), vec![(2, Ok(serde_json::json!({})))]);
        assert!(answers(&ctx).is_empty());
    }
}
