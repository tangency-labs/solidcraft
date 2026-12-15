//! Tool sets for an app run by [`crate::eframe_guest::run`]: the host's choice of which of the app's
//! tool sets to show (each `tool_sets.set`, the first right after the handshake), handed to the app
//! through its egui context. The app takes it with [`take_requested`] and shows those tools; an
//! empty choice means the app's own default for running inside another app.

#[derive(Clone, Default)]
struct Requested(Option<Vec<String>>);

fn requested_id() -> egui::Id {
    egui::Id::unique("craft_dock::tool_sets::requested")
}

/// The host's newest choice of tool sets, by id, if it chose since the app last took it.
pub fn take_requested(ctx: &egui::Context) -> Option<Vec<String>> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Requested>(requested_id()).0.take())
}

/// The runner: the host chose `enabled`.
pub(crate) fn give(ctx: &egui::Context, enabled: Vec<String>) {
    ctx.data_mut(|data| data.insert_temp(requested_id(), Requested(Some(enabled))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_choice_is_taken_once() {
        let ctx = egui::Context::default();
        assert_eq!(take_requested(&ctx), None);
        give(&ctx, vec!["mesh".into()]);
        give(&ctx, vec!["results".into()]);
        assert_eq!(take_requested(&ctx), Some(vec!["results".into()]));
        assert_eq!(take_requested(&ctx), None);
    }
}
