//! Display states in a session: capture and apply a [`VisibilitySnapshot`], and find which saved
//! state is showing now.

use solidcraft_doc::display_state::VisibilitySnapshot;

use crate::Session;

impl Session {
    /// The state now.
    pub fn capture_visibility(&self) -> VisibilitySnapshot {
        VisibilitySnapshot::capture(&self.visibility)
    }
    /// Make the state `snapshot`, exactly, and let the views notice.
    pub fn apply_visibility(&mut self, snapshot: &VisibilitySnapshot) {
        snapshot.apply(&mut self.visibility);
        // Placements may have been deleted since the snapshot was taken.
        let hidden = std::mem::take(&mut self.visibility.hidden_occurrences);
        self.visibility.hidden_occurrences = hidden.into_iter().filter(|p| self.occurrence_placement(p).is_ok()).collect();
        let mut copies = std::mem::take(&mut self.visibility.hidden_sketch_copies);
        copies.retain(|_, paths| {
            paths.retain(|p| self.occurrence_placement(p).is_ok());
            !paths.is_empty()
        });
        self.visibility.hidden_sketch_copies = copies;
        self.refresh_display();
    }
    /// The saved display state that shows exactly what is shown now (what is hidden, and the
    /// looks of states that store them), if any.
    pub fn active_display_state(&self) -> Option<&str> {
        let shows_now = |d: &&solidcraft_doc::display_state::NamedDisplayState| {
            d.snapshot.matches_placements(&self.visibility, |p| self.occurrence_placement(p).is_ok())
                && d.appearances.as_ref().is_none_or(|a| *a == self.doc.appearances)
        };
        // Several states can show the same thing (one saved from another): the one saved or
        // applied last is the active one, not whichever comes first in the list.
        let last = self.last_display_state.as_deref().and_then(|name| self.doc.find_display_state(name)).map(|(_, d)| d).filter(shows_now);
        last.or_else(|| self.doc.visible_display_states().map(|(_, d)| d).find(shows_now)).map(|d| d.name.as_str())
    }
}
