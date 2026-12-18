//! Design notes (#33142): what each Assistant turn changed, kept with the design while the design
//! asks for it (`record`, off until turned on with `design_notes.record`). An entry holds when the
//! turn ended (UTC), the agent, the request in short and the features and parameters it changed,
//! by id and by name, so a renamed feature stays linked. Only this summary is saved: no
//! transcript, no tool arguments, no attachments.
//!
//! These are not the viewport notes (`crate::notes`), which are callouts anchored to a point.

use serde::{Deserialize, Deserializer, Serialize};

/// Most entries a design keeps; past it the oldest are dropped.
pub const MAX_ENTRIES: usize = 1000;
/// Longest request kept in an entry (characters).
pub const MAX_REQUEST_CHARS: usize = 500;
/// Longest "what was decided and why" text kept in an entry (characters), as notes have.
pub const MAX_TEXT_CHARS: usize = crate::notes::MAX_NOTE_CHARS;
/// Longest agent name kept (characters).
pub const MAX_AGENT_CHARS: usize = 80;
/// Longest parameter name or value kept (characters).
pub const MAX_PARAM_CHARS: usize = 120;
/// Most features of each kind (added, edited, deleted) and parameters one entry links.
pub const MAX_LINKS: usize = 200;

/// The design's notes: whether turns are recorded, and the entries so far.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DesignNotes {
    /// Record an entry at the end of each Assistant turn that changed the design.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub record: bool,
    /// The entries, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<DesignNote>,
}

/// One turn's entry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DesignNote {
    pub id: u64,
    /// When the turn ended: milliseconds since 1970-01-01 00:00 UTC.
    pub at: u64,
    /// Who made the change: the agent's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// What was asked, trimmed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub request: String,
    /// What was decided and why, when the agent or the user wrote it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Features the turn added, edited and deleted, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<u64>,
    /// Parameters the turn changed (not those a feature makes for itself).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<ParamChange>,
}

/// A parameter's expression before and after the turn: no `from` for one it added, no `to` for one
/// it removed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParamChange {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

impl DesignNotes {
    /// Nothing to save: not recording and no entries (older designs read as this).
    pub fn is_empty(&self) -> bool {
        !self.record && self.entries.is_empty()
    }

    /// Add `note` with the next id; past [`MAX_ENTRIES`] the oldest go. Returns its id.
    pub fn push(&mut self, mut note: DesignNote) -> u64 {
        let id = self.entries.iter().map(|e| e.id).max().unwrap_or(0).saturating_add(1);
        note.id = id;
        self.entries.push(note.bounded());
        let over = self.entries.len().saturating_sub(MAX_ENTRIES);
        if over > 0 {
            self.entries = self.entries.split_off(over);
        }
        id
    }
}

impl DesignNote {
    /// The entry for a turn that took the design from `before` to `after`, or `None` when it changed
    /// no feature and no parameter. `at`: when the turn ended (ms since the epoch, UTC).
    pub fn between(before: &crate::Document, after: &crate::Document, at: u64, agent: &str, request: &str) -> Option<DesignNote> {
        use std::collections::HashMap;
        let old: HashMap<u64, &crate::Feature> = before.features.iter().map(|f| (f.id, f)).collect();
        let new: HashMap<u64, &crate::Feature> = after.features.iter().map(|f| (f.id, f)).collect();
        let mut note = DesignNote { at, agent: agent.to_owned(), request: request.to_owned(), ..DesignNote::default() };
        for f in &after.features {
            match old.get(&f.id) {
                None => note.added.push(f.id),
                Some(was) if *was != f => note.edited.push(f.id),
                Some(_) => {}
            }
        }
        note.deleted.extend(before.features.iter().filter(|f| !new.contains_key(&f.id)).map(|f| f.id));
        let old_params: HashMap<&str, &crate::Param> = before.params.iter().map(|p| (p.name.as_str(), p)).collect();
        let new_params: HashMap<&str, &crate::Param> = after.params.iter().map(|p| (p.name.as_str(), p)).collect();
        for p in &after.params {
            match old_params.get(p.name.as_str()) {
                Some(was) if was.expr == p.expr => {}
                Some(was) => note.parameters.push(ParamChange { name: p.name.clone(), from: Some(was.expr.clone()), to: Some(p.expr.clone()) }),
                None if p.model => {}
                None => note.parameters.push(ParamChange { name: p.name.clone(), from: None, to: Some(p.expr.clone()) }),
            }
        }
        note.parameters.extend(
            before
                .params
                .iter()
                .filter(|p| !p.model && !new_params.contains_key(p.name.as_str()))
                .map(|p| ParamChange { name: p.name.clone(), from: Some(p.expr.clone()), to: None }),
        );
        let changed = !(note.added.is_empty() && note.edited.is_empty() && note.deleted.is_empty() && note.parameters.is_empty());
        changed.then(|| note.bounded())
    }

    /// This entry within the caps: texts cut, link lists shortened.
    fn bounded(mut self) -> DesignNote {
        self.agent = clip(&self.agent, MAX_AGENT_CHARS);
        self.request = clip(&self.request, MAX_REQUEST_CHARS);
        self.text = clip(&self.text, MAX_TEXT_CHARS);
        for ids in [&mut self.added, &mut self.edited, &mut self.deleted] {
            ids.truncate(MAX_LINKS);
        }
        self.parameters.truncate(MAX_LINKS);
        for p in &mut self.parameters {
            p.name = clip(&p.name, MAX_PARAM_CHARS);
            for value in [&mut p.from, &mut p.to].into_iter().flatten() {
                *value = clip(value, MAX_PARAM_CHARS);
            }
        }
        self
    }
}

/// `text` without the space around it, cut to `max` characters (the last one an ellipsis when cut).
fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Read a design's notes within the caps: a file is untrusted, so a long text is cut and only the
/// newest [`MAX_ENTRIES`] entries are kept.
pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DesignNotes, D::Error> {
    let mut notes = DesignNotes::deserialize(d)?;
    let over = notes.entries.len().saturating_sub(MAX_ENTRIES);
    notes.entries = notes.entries.split_off(over).into_iter().map(DesignNote::bounded).collect();
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> DesignNote {
        DesignNote {
            id: 0,
            at: 1_766_016_000_000,
            agent: "Claude Code".into(),
            request: "Make the wall 3 mm".into(),
            text: "3 mm for strength".into(),
            added: vec![4],
            edited: vec![2],
            deleted: vec![3],
            parameters: vec![ParamChange { name: "wall".into(), from: Some("2 mm".into()), to: Some("3 mm".into()) }],
        }
    }

    #[test]
    fn a_design_with_notes_survives_a_round_trip() {
        let mut doc = crate::Document::new("Noted");
        doc.design_notes.record = true;
        let id = doc.design_notes.push(entry());
        assert_eq!(id, 1);
        let json = serde_json::to_string(&doc).unwrap();
        let back: crate::Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back, doc);
        assert!(back.design_notes.record);
        assert_eq!(back.design_notes.entries, vec![DesignNote { id: 1, ..entry() }]);
        let back = crate::format::read(&doc.to_json()).unwrap();
        assert_eq!(back.design_notes, doc.design_notes, "through the design reader too");
    }

    #[test]
    fn a_design_saved_before_design_notes_opens_with_recording_off() {
        // A design without the key, as every older one is, and one saved with recording off and no
        // entries, which leaves the key out.
        let json = serde_json::to_string(&crate::Document::new("Old")).unwrap();
        assert!(!json.contains("design_notes"), "nothing is saved while off and empty");
        let back = crate::format::read(&json).unwrap();
        assert!(back.design_notes.is_empty() && !back.design_notes.record);
    }

    #[test]
    fn hostile_notes_are_cut_to_the_caps_on_reading() {
        let mut doc = crate::Document::new("Long");
        doc.design_notes.entries = (0..MAX_ENTRIES as u64 + 5).map(|id| DesignNote { id, request: "x".repeat(MAX_REQUEST_CHARS * 3), ..entry() }).collect();
        let back: crate::Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back.design_notes.entries.len(), MAX_ENTRIES);
        assert_eq!(back.design_notes.entries[0].id, 5, "the newest are kept");
        assert_eq!(back.design_notes.entries[0].request.chars().count(), MAX_REQUEST_CHARS);
    }

    #[test]
    fn an_entry_lists_the_features_and_parameters_a_turn_changed() {
        let before = crate::Document::new("Part");
        assert_eq!(DesignNote::between(&before, &before, 0, "a", "nothing"), None, "no change, no entry");
        let mut after = before.clone();
        after.params.push(crate::Param { name: "wall".into(), expr: "3 mm".into(), unit: "mm".into(), comment: String::new(), model: false });
        after.params.push(crate::Param { name: "d1".into(), expr: "5 mm".into(), unit: "mm".into(), comment: String::new(), model: true });
        let note = DesignNote::between(&before, &after, 7, "Agent", "  add a wall  ").unwrap();
        assert_eq!(note.request, "add a wall");
        assert_eq!(note.at, 7);
        assert_eq!(note.parameters, vec![ParamChange { name: "wall".into(), from: None, to: Some("3 mm".into()) }], "a feature's own parameter is left out");
        assert!(note.added.is_empty() && note.edited.is_empty() && note.deleted.is_empty());
    }

    #[test]
    fn the_oldest_entries_go_past_the_cap() {
        let mut notes = DesignNotes::default();
        for _ in 0..MAX_ENTRIES + 2 {
            notes.push(entry());
        }
        assert_eq!(notes.entries.len(), MAX_ENTRIES);
        assert_eq!(notes.entries.first().map(|e| e.id), Some(3));
        assert_eq!(notes.entries.last().map(|e| e.id), Some(MAX_ENTRIES as u64 + 2));
    }
}
