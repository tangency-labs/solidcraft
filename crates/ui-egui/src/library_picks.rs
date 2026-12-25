//! The user's library picks (#12982): the material entries starred and the entries copied into a
//! design. The app keeps them in its preferences (`library_favorites`, `library_recent`) and gives
//! every session one shared value (`Session::library_picks`), as it does the library places. A
//! starred appearance entry is one of the Render library's favourites, by its look, as
//! `appearance.favorite` keeps one: the Appearance panel and the Render library show one list.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_engine::io::library::{MAX_FAVORITES, Picks};

use crate::SolveApp;

/// Give the session the picks the preferences hold now. Compared in place, so nothing is copied
/// while they stay the same; the command hook calls it too, so the next command sees a change.
pub fn sync(app: &mut SolveApp) {
    let (favorites, recent) = (&app.preferences.library_favorites, &app.preferences.library_recent);
    let held = &app.session.library_picks;
    if held.favorites != *favorites || held.recent != *recent {
        app.session.library_picks = Arc::new(Picks { favorites: favorites.clone(), recent: recent.clone() });
    }
}

/// Whether `id`'s reply changes the picks: a star, or a copy of a library entry (its `entry`).
pub fn takes(id: &str) -> bool {
    matches!(id, "library.entry.favorite" | "material.assign" | "appearance.assign")
}

/// The rest of a command [`takes`], after the engine checked it (`v`, its reply): a star is kept
/// where its kind's stars are, and a copy goes first in the recent entries.
pub fn command(app: &mut SolveApp, id: &str, v: &Value) {
    let Some(entry) = v.get("entry").and_then(Value::as_str) else { return };
    if id != "library.entry.favorite" {
        Picks::copied(&mut app.preferences.library_recent, entry);
    } else if v.get("kind").and_then(Value::as_str) == Some("appearance") {
        crate::render_workspace::assign::favorite_applied(app, v);
    } else if v.get("favorite").and_then(Value::as_bool) == Some(true) {
        if app.preferences.library_favorites.len() < MAX_FAVORITES {
            app.preferences.library_favorites.insert(entry.to_string());
        }
    } else {
        app.preferences.library_favorites.remove(entry);
    }
    sync(app);
}
