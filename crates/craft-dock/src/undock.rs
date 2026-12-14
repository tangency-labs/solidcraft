//! Feature `undock` for the app: whether it shows in a window of its own while it has a host, and
//! the user's ask to move it (docs/docking-protocol.md, Undocking).
//!
//! Undocked, the app shows what it shows when it runs alone (its title, menu and status bar) and,
//! while it has a host, a way back into it ("Dock in SolidCraft"). The host decides: the app only
//! asks, with [`ask`].

/// The host's name while the app is in its own window.
#[derive(Clone, Default)]
struct Undocked(Option<String>);

#[derive(Clone, Copy, Default)]
struct Asked(Option<bool>);

fn undocked_id() -> egui::Id {
    egui::Id::unique("craft_dock::undock::undocked")
}

fn asked_id() -> egui::Id {
    egui::Id::unique("craft_dock::undock::asked")
}

/// Whether the app runs in a top-level window of its own while it has a host.
pub fn undocked(ctx: &egui::Context) -> bool {
    host(ctx).is_some()
}

/// The name of the host the app runs in a window of its own beside ("Dock in SolidCraft"); `None`
/// while docked or alone.
pub fn host(ctx: &egui::Context) -> Option<String> {
    ctx.data(|data| data.get_temp::<Undocked>(undocked_id()).unwrap_or_default().0)
}

/// The user asks for the app to be `docked` in its host again, or to have a window of its own.
pub fn ask(ctx: &egui::Context, docked: bool) {
    ctx.data_mut(|data| data.insert_temp(asked_id(), Asked(Some(docked))));
}

/// The runner: the app now shows in its own window beside `host`, or (`None`) in the host's
/// panel again.
pub(crate) fn set_undocked(ctx: &egui::Context, host: Option<String>) {
    ctx.data_mut(|data| data.insert_temp(undocked_id(), Undocked(host)));
}

/// The runner: the user's newest ask since the last one taken.
pub(crate) fn take_ask(ctx: &egui::Context) -> Option<bool> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Asked>(asked_id()).0.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_ask_is_taken_once() {
        let ctx = egui::Context::default();
        assert_eq!(take_ask(&ctx), None);
        ask(&ctx, false);
        ask(&ctx, true);
        assert_eq!(take_ask(&ctx), Some(true));
        assert_eq!(take_ask(&ctx), None);
    }
}
