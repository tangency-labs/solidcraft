//! The user's library picks (#12982): the material entries starred and the entries copied into a
//! design. The app keeps them in its preferences (`library_favorites`, `library_recent`), and each
//! session is given them before it runs a command, in the shown tab and in the ones behind it. A
//! starred appearance entry is one of the Render library's favourites, by its look, as
//! `appearance.favorite` keeps one: the Appearance panel and the Render library show one list.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_engine::Session;
use solidcraft_engine::io::library::{MAX_FAVORITES, Picks, PlaceRow};

use crate::prefs::Prefs;
use crate::render_workspace::assign;

/// Give `session` the picks the preferences hold now. Compared in place, so nothing is copied
/// while they stay the same.
pub(crate) fn sync(session: &mut Session, prefs: &Prefs) {
    let held = &session.library_picks;
    if held.favorites != prefs.library_favorites || held.recent != prefs.library_recent {
        session.library_picks = Arc::new(Picks { favorites: prefs.library_favorites.clone(), recent: prefs.library_recent.clone() });
    }
}

/// Whether `id`'s reply changes the picks: a star, or a copy of a library entry (its `entry`),
/// which a Frame Member or Endplate Connector takes too as it is made or edited.
pub(crate) fn takes(id: &str) -> bool {
    matches!(
        id,
        "library.entry.favorite"
            | "appearance.favorite"
            | "material.assign"
            | "appearance.assign"
            | "frame.member"
            | "frame.end_plate"
            | "timeline.redefine"
    )
}

/// The rest of a command [`takes`], after the engine checked it (`v`, its reply): a star is kept
/// where its kind's stars are, and a copy goes first in the recent entries. A star that can't be
/// kept, or can't be found to take away, is refused. Returns whether the Render library's
/// favourites were written: it then lists them again (`render_workspace::library::favorites_changed`).
pub(crate) fn keep(prefs: &mut Prefs, id: &str, v: &Value) -> Result<bool, String> {
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    let stars_entry = id == "library.entry.favorite";
    if id == "appearance.favorite" || (stars_entry && text("kind") == Some("appearance")) {
        return assign::keep_favorite(prefs, v).map(|()| true);
    }
    let Some(entry) = text("entry") else { return Ok(false) };
    let stars = &mut prefs.library_favorites;
    if !stars_entry {
        Picks::copied(&mut prefs.library_recent, entry);
    } else if v.get("favorite").and_then(Value::as_bool) == Some(true) {
        if stars.len() >= MAX_FAVORITES && !stars.contains(entry) {
            return Err(format!("at most {MAX_FAVORITES} library entries are starred; take a star away first"));
        }
        stars.insert(entry.to_string());
    } else if !stars.remove(entry) && text("kind").is_none() && prefs.render_library_favorites.iter().any(|(kind, _)| kind == "appearances") {
        // The entry can't be read, so neither can the look an appearance's star is kept by: one of
        // the starred looks may be this entry's.
        return Err(format!(
            "no material star is kept for {entry}, and an appearance's star is kept by its look, which can't be read now; \
             take that star away in the Render library's favorites, or with appearance.favorite and the look"
        ));
    }
    Ok(false)
}

/// The picks and the library places as they were before a dry run's batch, whose client only puts
/// the design back.
pub(crate) struct Held {
    favorites: BTreeSet<String>,
    recent: VecDeque<String>,
    looks: BTreeSet<(String, String)>,
    places: Vec<PlaceRow>,
}

impl Held {
    pub(crate) fn of(prefs: &Prefs) -> Self {
        Held {
            favorites: prefs.library_favorites.clone(),
            recent: prefs.library_recent.clone(),
            looks: prefs.render_library_favorites.clone(),
            places: prefs.library_places.clone(),
        }
    }
    pub(crate) fn put_back(self, prefs: &mut Prefs) {
        prefs.library_favorites = self.favorites;
        prefs.library_recent = self.recent;
        prefs.render_library_favorites = self.looks;
        prefs.library_places = self.places;
    }
}
