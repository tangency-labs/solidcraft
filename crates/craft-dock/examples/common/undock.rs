//! The stand-ins' controls for moving between their host's panel and a window of their own, and a
//! log line of their state at each move, which shows the state is the same on both sides.

use craft_dock::app::AppEnv;

/// "Open in own window" while docked, "Dock in `host`" while undocked; nothing when run alone. The
/// host decides on the ask (docs/docking-protocol.md, Undocking).
pub fn controls(ui: &mut egui::Ui, env: &AppEnv, host: &str) {
    if env.docked {
        if ui.button("Open in own window").clicked() {
            craft_dock::undock::ask(ui.ctx(), false);
        }
    } else if craft_dock::undock::undocked(ui.ctx()) && ui.button(format!("Dock in {host}")).clicked() {
        craft_dock::undock::ask(ui.ctx(), true);
    }
}

/// Log `state` when a hosted app has just moved between the panel and its own window (and on its
/// first pass), as `last` saw it.
pub fn log_on_move(ui: &egui::Ui, env: &AppEnv, last: &mut Option<bool>, state: impl FnOnce() -> String) {
    let undocked = craft_dock::undock::undocked(ui.ctx());
    if (env.docked || undocked) && *last != Some(undocked) {
        *last = Some(undocked);
        log::info!("{} state: {}", if undocked { "undocked" } else { "docked" }, state());
    }
}
