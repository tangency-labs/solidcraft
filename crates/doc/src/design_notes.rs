//! Design notes (#33142): what each Assistant turn changed, kept with the design while the design
//! asks for it (`record`, off until turned on with `design_notes.record`). An entry holds when the
//! turn ended (UTC), the agent, the request in short and the features and parameters it changed,
//! by id and by name, so a renamed feature stays linked. Its `text` is the reason, written by the
//! agent during the turn (`design_notes.add`) or by the user afterwards. Only this summary is saved:
//! no transcript, no tool arguments, no attachments. An entry written by hand has no agent.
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
    /// Features the entry is about without having changed them, by id: linked by whoever wrote it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<u64>,
    /// Parameters the turn changed (not those a feature makes for itself).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<ParamChange>,
}

/// A parameter's expression and unit before and after the turn: no `from` for one it added, no `to`
/// for one it removed. A text parameter's expression is its text, and its unit `text`
/// ([`crate::text_params::TEXT_UNIT`]); a number parameter without a unit has none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParamChange {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_unit: Option<String>,
}

/// A user parameter as a turn's entry compares it: its expression (or text) and its unit.
struct ParamValue<'a> {
    expr: &'a str,
    unit: &'a str,
    /// Made by a dimension or feature, not by the user.
    model: bool,
}

/// Every parameter of `doc` by name, the number ones and the text ones.
fn param_values(doc: &crate::Document) -> std::collections::BTreeMap<&str, ParamValue<'_>> {
    let numbers = doc.params.iter().map(|p| (p.name.as_str(), ParamValue { expr: &p.expr, unit: &p.unit, model: p.model }));
    let texts = doc.text_params.iter().map(|p| (p.name.as_str(), ParamValue { expr: &p.text, unit: crate::text_params::TEXT_UNIT, model: false }));
    numbers.chain(texts).collect()
}

/// The user parameters (number and text) `after` added, changed (expression or unit) and removed
/// since `before`, by name; a parameter a dimension or feature made for itself is left out when it
/// comes or goes.
pub fn parameter_changes(before: &crate::Document, after: &crate::Document) -> Vec<ParamChange> {
    let mut changes = Vec::new();
    let old_params = param_values(before);
    let new_params = param_values(after);
    for (name, p) in &new_params {
        match old_params.get(name) {
            Some(was) if was.expr == p.expr && was.unit == p.unit => {}
            Some(was) => changes.push(ParamChange {
                name: (*name).to_owned(),
                from: Some(was.expr.to_owned()),
                from_unit: unit_of(was.unit),
                to: Some(p.expr.to_owned()),
                to_unit: unit_of(p.unit),
            }),
            None if p.model => {}
            None => changes.push(ParamChange {
                name: (*name).to_owned(),
                to: Some(p.expr.to_owned()),
                to_unit: unit_of(p.unit),
                ..ParamChange::default()
            }),
        }
    }
    changes.extend(old_params.iter().filter(|(name, p)| !p.model && !new_params.contains_key(*name)).map(|(name, p)| ParamChange {
        name: (*name).to_owned(),
        from: Some(p.expr.to_owned()),
        from_unit: unit_of(p.unit),
        ..ParamChange::default()
    }));
    changes
}

/// A unit as an entry keeps it: none for a unit-less number.
fn unit_of(unit: &str) -> Option<String> {
    (!unit.is_empty()).then(|| unit.to_owned())
}

impl DesignNotes {
    /// Nothing to save: not recording and no entries (older designs read as this).
    pub fn is_empty(&self) -> bool {
        !self.record && self.entries.is_empty()
    }

    /// Add `note` with the next id; past [`MAX_ENTRIES`] the oldest go. Returns its id. When the
    /// largest id has no next one (only a hostile file could hold it, and reading renumbers those),
    /// the entries are numbered again from 1 first, so ids stay distinct.
    pub fn push(&mut self, mut note: DesignNote) -> u64 {
        let next = match self.entries.iter().map(|e| e.id).max() {
            None => Some(1),
            Some(max) => max.checked_add(1),
        };
        let id = match next {
            Some(id) => id,
            None => {
                self.renumber();
                u64::try_from(self.entries.len()).unwrap_or(u64::MAX - 1).saturating_add(1)
            }
        };
        note.id = id;
        self.entries.push(note.bounded());
        let over = self.entries.len().saturating_sub(MAX_ENTRIES);
        if over > 0 {
            self.entries = self.entries.split_off(over);
        }
        id
    }

    /// Delete every entry; recording stays as it is. Returns how many there were.
    pub fn clear(&mut self) -> usize {
        std::mem::take(&mut self.entries).len()
    }

    /// Change the entry `id` with `change`, kept within the caps; its id stays. False when there is
    /// no such entry.
    pub fn amend(&mut self, id: u64, change: impl FnOnce(&mut DesignNote)) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else { return false };
        let mut note = std::mem::take(entry);
        change(&mut note);
        note.id = id;
        *entry = note.bounded();
        true
    }

    /// Delete the entries `ids`. Returns how many there were.
    pub fn delete(&mut self, ids: &std::collections::HashSet<u64>) -> usize {
        let had = self.entries.len();
        self.entries.retain(|e| !ids.contains(&e.id));
        had - self.entries.len()
    }

    /// Keep a turn's entry. The entries the agent wrote during the turn (`written`, by id) hold its
    /// reasons: they become one entry with what the turn changed, so a turn leaves one entry, not
    /// two. Reasons that together are longer than one text may be stay entries of their own, with
    /// the agent's name, from the first that does not fit: none is cut. So does one with a request of
    /// its own, which the turn's would replace. `note` is added when it lists a change or holds a
    /// reason: never an empty one.
    pub fn finish_turn(&mut self, written: &std::collections::HashSet<u64>, note: DesignNote) {
        let (reasons, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries).into_iter().partition(|e| written.contains(&e.id));
        self.entries = kept;
        let (own, reasons): (Vec<_>, Vec<_>) = reasons.into_iter().partition(|e| !e.request.is_empty());
        let mut note = note;
        let mut length = 0usize;
        let joined = reasons
            .iter()
            .take_while(|r| {
                // (and the line break before it)
                length = length.saturating_add(r.text.chars().count()).saturating_add(usize::from(length > 0));
                length <= MAX_TEXT_CHARS
            })
            .count();
        let (joined, apart) = reasons.split_at(joined);
        self.entries.extend(own.iter().chain(apart).map(|r| DesignNote { agent: note.agent.clone(), ..r.clone() }));
        self.entries.sort_by_key(|e| e.id);
        let texts: Vec<&str> = joined.iter().map(|r| r.text.as_str()).filter(|t| !t.is_empty()).collect();
        note.text = texts.join("\n");
        for id in joined.iter().flat_map(|r| &r.about) {
            if !note.changed(*id) && !note.about.contains(id) {
                note.about.push(*id);
            }
        }
        if note.has_changes() || !note.text.is_empty() || !note.about.is_empty() {
            self.push(note);
        }
    }

    /// Number the entries 1, 2, 3… oldest first.
    fn renumber(&mut self) {
        for (id, e) in (1u64..).zip(self.entries.iter_mut()) {
            e.id = id;
        }
    }

    /// Whether every id is distinct and has a next one: the ids rise oldest first, as `push` makes
    /// them, and none is the largest there is.
    fn ids_are_sound(&self) -> bool {
        self.entries.windows(2).all(|w| matches!(w, [a, b] if a.id < b.id)) && self.entries.last().is_none_or(|e| e.id < u64::MAX)
    }
}

/// The notes' section in a design's file.
pub const SECTION: &str = "design_notes";

/// Taking the saved notes out of a design, wherever that is done (#33142): the entries this build
/// read, and what it keeps of a newer build's notes it could not read ([`crate::newer_file`]), which
/// a save would write back.
impl crate::Document {
    /// Whether the design holds saved notes, read or kept unread.
    pub fn has_saved_notes(&self) -> bool {
        self.has_saved_notes_beside(&[])
    }

    /// [`Self::has_saved_notes`], not counting the entries in `keep`.
    pub fn has_saved_notes_beside(&self, keep: &[DesignNote]) -> bool {
        self.design_notes.entries.iter().any(|note| !keep.contains(note)) || self.newer_file.as_ref().is_some_and(|file| file.holds(SECTION))
    }

    /// Take every saved note out; recording stays as it is. Returns how many entries there were.
    pub fn clear_saved_notes(&mut self) -> usize {
        let read = self.design_notes.entries.len();
        self.leave_out_saved_notes(&[]);
        read
    }

    /// Take the saved notes out but for the entries in `keep`.
    pub fn leave_out_saved_notes(&mut self, keep: &[DesignNote]) {
        self.design_notes.entries.retain(|note| keep.contains(note));
        if !self.newer_file.as_ref().is_some_and(|file| file.holds(SECTION)) {
            return;
        }
        // A part of the container the notes named stays when something else kept unread names it.
        let mut used = std::collections::HashSet::new();
        for feature in &self.features {
            if let crate::FeatureKind::NewerFileFeature { raw } = &feature.kind {
                solidcraft_format::newer::strings_in(&raw.0, &mut |s| {
                    used.insert(s.to_owned());
                });
            }
        }
        for file in self.drawings.iter().filter_map(|drawing| drawing.newer_file.as_ref()) {
            used.extend(file.part_names().map(str::to_owned));
        }
        if let Some(file) = &mut self.newer_file {
            std::sync::Arc::make_mut(file).forget(SECTION, |name| used.contains(name));
        }
    }
}

impl DesignNote {
    /// The entry for a turn that took the design from `before` to `after`, or `None` when it changed
    /// no feature and no parameter. `at`: when the turn ended (ms since the epoch, UTC).
    pub fn between(before: &crate::Document, after: &crate::Document, at: u64, agent: &str, request: &str) -> Option<DesignNote> {
        DesignNote { at, agent: agent.to_owned(), request: request.to_owned(), ..DesignNote::changes(before, after) }.within_caps()
    }

    /// What changed from `before` to `after`: the features added, edited and deleted, by id, and the
    /// user parameters (number and text) added, changed (expression or unit) and removed. Nothing
    /// else is set, and nothing is cut to the caps yet.
    pub fn changes(before: &crate::Document, after: &crate::Document) -> DesignNote {
        use std::collections::HashMap;
        let old: HashMap<u64, &crate::Feature> = before.features.iter().map(|f| (f.id, f)).collect();
        let new: HashMap<u64, &crate::Feature> = after.features.iter().map(|f| (f.id, f)).collect();
        let mut note = DesignNote::default();
        for f in &after.features {
            match old.get(&f.id) {
                None => note.added.push(f.id),
                Some(was) if *was != f => note.edited.push(f.id),
                Some(_) => {}
            }
        }
        note.deleted.extend(before.features.iter().filter(|f| !new.contains_key(&f.id)).map(|f| f.id));
        note.parameters = parameter_changes(before, after);
        note
    }

    /// This entry with only the features in `features` and the parameters in `parameters` (those
    /// the Assistant itself changed, for one).
    pub fn only(mut self, features: &std::collections::HashSet<u64>, parameters: &std::collections::HashSet<String>) -> DesignNote {
        for ids in [&mut self.added, &mut self.edited, &mut self.deleted] {
            ids.retain(|id| features.contains(id));
        }
        self.parameters.retain(|p| parameters.contains(&p.name));
        self
    }

    /// Whether this entry lists the feature `id` as added, edited or deleted.
    pub fn changed(&self, id: u64) -> bool {
        [&self.added, &self.edited, &self.deleted].into_iter().any(|ids| ids.contains(&id))
    }

    /// Whether this entry lists a change.
    pub fn has_changes(&self) -> bool {
        !(self.added.is_empty() && self.edited.is_empty() && self.deleted.is_empty() && self.parameters.is_empty())
    }

    /// This entry within the caps, or `None` when it lists no change.
    pub fn within_caps(self) -> Option<DesignNote> {
        self.has_changes().then(|| self.bounded())
    }

    /// This entry within the caps: texts cut, link lists shortened.
    fn bounded(mut self) -> DesignNote {
        self.agent = clip(&self.agent, MAX_AGENT_CHARS);
        self.request = clip(&self.request, MAX_REQUEST_CHARS);
        self.text = clip(&self.text, MAX_TEXT_CHARS);
        for ids in [&mut self.added, &mut self.edited, &mut self.deleted, &mut self.about] {
            ids.truncate(MAX_LINKS);
        }
        self.parameters.truncate(MAX_LINKS);
        for p in &mut self.parameters {
            p.name = clip(&p.name, MAX_PARAM_CHARS);
            for value in [&mut p.from, &mut p.from_unit, &mut p.to, &mut p.to_unit].into_iter().flatten() {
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

/// Read a design's notes within the caps: a file is untrusted, so a long text is cut, only the
/// newest [`MAX_ENTRIES`] entries are kept, and entries whose ids repeat, fall or leave no next
/// one are numbered again from 1 (nothing is refused for it).
pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DesignNotes, D::Error> {
    let mut notes = DesignNotes::deserialize(d)?;
    let over = notes.entries.len().saturating_sub(MAX_ENTRIES);
    notes.entries = notes.entries.split_off(over).into_iter().map(DesignNote::bounded).collect();
    if !notes.ids_are_sound() {
        notes.renumber();
    }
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
            about: vec![7],
            parameters: vec![ParamChange {
                name: "wall".into(),
                from: Some("2".into()),
                from_unit: Some("mm".into()),
                to: Some("3".into()),
                to_unit: Some("mm".into()),
            }],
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
        let json = crate::Document::new("Old").to_json();
        assert!(!json.contains("design_notes"), "nothing is saved while off and empty");
        let back = crate::format::read(&json).unwrap();
        assert!(back.design_notes.is_empty() && !back.design_notes.record);
    }

    #[test]
    fn hostile_notes_are_cut_to_the_caps_on_reading() {
        let mut doc = crate::Document::new("Long");
        doc.design_notes.entries =
            (0..MAX_ENTRIES as u64 + 5).map(|id| DesignNote { id, request: "x".repeat(MAX_REQUEST_CHARS * 3), ..entry() }).collect();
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
        assert_eq!(
            note.parameters,
            vec![ParamChange { name: "wall".into(), to: Some("3 mm".into()), to_unit: Some("mm".into()), ..ParamChange::default() }],
            "a feature's own parameter is left out"
        );
        assert!(note.added.is_empty() && note.edited.is_empty() && note.deleted.is_empty());
    }

    /// A text parameter is a user parameter too, and a unit changed under the same expression is a
    /// change: the entry keeps both units, so `1 mm` and `1 in` read apart.
    #[test]
    fn an_entry_lists_text_parameters_and_unit_changes() {
        let text =
            |name: &str, text: &str| crate::text_params::TextParam { name: name.into(), text: text.into(), comment: String::new(), built: false };
        let mut before = crate::Document::new("Part");
        before.params.push(crate::Param { name: "wall".into(), expr: "1".into(), unit: "mm".into(), comment: String::new(), model: false });
        before.text_params.push(text("Label", "A"));
        before.text_params.push(text("Old", "gone"));
        let mut after = before.clone();
        if let Some(wall) = after.params.iter_mut().find(|p| p.name == "wall") {
            wall.unit = "in".into();
        }
        after.text_params = vec![text("Label", "B"), text("Code", "X-1")];
        let note = DesignNote::between(&before, &after, 1, "Agent", "relabel").unwrap();
        let some = |u: &str| Some(u.to_owned());
        assert_eq!(
            note.parameters,
            vec![
                ParamChange { name: "Code".into(), to: some("X-1"), to_unit: some("text"), ..ParamChange::default() },
                ParamChange { name: "Label".into(), from: some("A"), from_unit: some("text"), to: some("B"), to_unit: some("text") },
                ParamChange { name: "wall".into(), from: some("1"), from_unit: some("mm"), to: some("1"), to_unit: some("in") },
                ParamChange { name: "Old".into(), from: some("gone"), from_unit: some("text"), ..ParamChange::default() },
            ]
        );
        // Only a unit changed: still an entry.
        let mut inch = before.clone();
        inch.params.iter_mut().for_each(|p| p.unit = "in".into());
        assert!(DesignNote::between(&before, &inch, 1, "Agent", "").is_some(), "a unit change alone is recorded");
        // `only` keeps what is listed.
        let kept = DesignNote::changes(&before, &after).only(&Default::default(), &["Label".to_owned()].into_iter().collect());
        assert_eq!(kept.parameters.len(), 1);
        assert!(DesignNote::changes(&before, &after).only(&Default::default(), &Default::default()).within_caps().is_none());
        let json = serde_json::to_string(&note).unwrap();
        assert_eq!(serde_json::from_str::<DesignNote>(&json).unwrap(), note, "units survive a round trip");
    }

    /// A hostile file can hold the largest id, or one id twice: reading numbers them again, so each
    /// id is distinct and the next entry gets a new one; nothing is refused and nothing panics.
    #[test]
    fn hostile_note_ids_are_made_distinct_on_reading() {
        let mut doc = crate::Document::new("Ids");
        doc.design_notes.entries = [u64::MAX, 5, 5].into_iter().map(|id| DesignNote { id, ..entry() }).collect();
        let plain = serde_json::to_string(&doc).unwrap();
        for back in [serde_json::from_str::<crate::Document>(&plain).unwrap(), crate::format::read(&doc.to_json()).unwrap()] {
            let mut notes = back.design_notes;
            let ids: Vec<u64> = notes.entries.iter().map(|e| e.id).collect();
            assert_eq!(ids, vec![1, 2, 3], "numbered again, oldest first");
            let id = notes.push(entry());
            assert_eq!(id, 4);
        }
        // Sound ids are kept as they are.
        doc.design_notes.entries = [3, 9].into_iter().map(|id| DesignNote { id, ..entry() }).collect();
        let back = crate::format::read(&doc.to_json()).unwrap();
        assert_eq!(back.design_notes.entries.iter().map(|e| e.id).collect::<Vec<_>>(), vec![3, 9]);
        // Set in memory past the reader, the largest id still gives a distinct next one.
        let mut notes = DesignNotes { record: true, entries: vec![DesignNote { id: u64::MAX, ..entry() }] };
        assert_eq!(notes.push(entry()), 2);
        assert_eq!(notes.entries.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 2]);
    }

    /// #33142: a newer build's notes this build can't read, or fields of them it doesn't know, are kept
    /// for the next save; taking the notes out takes them too, and only them, with no word of them left
    /// in what is said about the file.
    #[test]
    fn notes_kept_unread_are_taken_out_with_the_others() {
        const WORDS: &str = "zebra-quilt-4711";
        let mut file: serde_json::Value = serde_json::from_str(&crate::Document::new("Part").to_json()).unwrap();
        file["format"] = serde_json::json!(crate::format::format_string(crate::format::FORMAT + 1));
        file["future_section"] = serde_json::json!({"keep": "me"});
        for (notes, read) in [
            (serde_json::json!({"record": true, "entries": [{"id": WORDS, "request": WORDS}]}), 0),
            (serde_json::json!(WORDS), 0),
            (serde_json::json!({"record": true, "entries": [{"id": 1, "at": 1, "request": "x", "reply": WORDS}]}), 1),
            (serde_json::json!({"record": true, "transcript": [WORDS]}), 0),
        ] {
            file["design_notes"] = notes.clone();
            let mut doc = crate::format::read(&file.to_string()).unwrap();
            assert_eq!(doc.design_notes.entries.len(), read, "{notes}");
            assert!(doc.to_json().contains(WORDS), "{notes}: a save keeps them");
            let said = doc.newer_file.as_ref().unwrap().warnings().join("\n");
            assert!(said.contains("design_notes") && !said.contains(WORDS), "{notes}: named, not quoted: {said}");
            assert!(doc.has_saved_notes(), "{notes}");
            let recorded = doc.design_notes.record;
            assert_eq!(doc.clear_saved_notes(), read, "{notes}");
            assert!(!doc.has_saved_notes() && doc.design_notes.record == recorded, "{notes}");
            let json = doc.to_json();
            assert!(!json.contains(WORDS) && json.contains("future_section"), "{notes}: {json}");
            assert!(!doc.newer_file.as_ref().unwrap().warnings().join("\n").contains("design_notes"), "{notes}");
        }
        file["design_notes"] = serde_json::json!({"record": false, "entries": []});
        assert!(!crate::format::read(&file.to_string()).unwrap().has_saved_notes(), "nothing is noted");
    }

    /// A container's part that only the notes named goes with them; one something else names stays.
    #[test]
    fn a_part_only_the_notes_named_goes_with_them() {
        let mut file: serde_json::Value = serde_json::from_str(&crate::Document::new("Part").to_json()).unwrap();
        file["format"] = serde_json::json!(crate::format::format_string(crate::format::FORMAT + 1));
        file["design_notes"] = serde_json::json!({"later": ["blobs/notes", "blobs/shared"]});
        file["future_section"] = serde_json::json!({"part": "blobs/shared"});
        let mut doc = crate::format::read(&file.to_string()).unwrap();
        let kept = std::sync::Arc::make_mut(doc.newer_file.as_mut().unwrap());
        kept.parts = ["blobs/notes", "blobs/shared", "blobs/other"].map(|name| (name.to_owned(), std::sync::Arc::from(&b"x"[..]))).to_vec();
        doc.clear_saved_notes();
        let names: Vec<&str> = doc.newer_file.as_ref().unwrap().parts.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["blobs/shared", "blobs/other"]);
    }

    /// The reasons an agent wrote during a turn and what the turn changed are one entry; an entry
    /// that is not the turn's stays as it is, and a turn without a reason still leaves its changes.
    #[test]
    fn a_turns_reasons_and_changes_are_one_entry() {
        let mut notes = DesignNotes::default();
        let by_hand = notes.push(DesignNote { text: "by hand".into(), ..DesignNote::default() });
        let first = notes.push(DesignNote { text: "3 mm is stiff enough.".into(), about: vec![4, 9], ..DesignNote::default() });
        let second = notes.push(DesignNote { text: "2 mm bent.".into(), ..DesignNote::default() });
        let turn = DesignNote { at: 7, agent: "Agent".into(), request: "stiffer".into(), added: vec![4], ..DesignNote::default() };
        notes.finish_turn(&[first, second].into_iter().collect(), turn.clone());
        assert_eq!(notes.entries.len(), 2, "{notes:?}");
        assert_eq!((notes.entries[0].id, notes.entries[0].text.as_str()), (by_hand, "by hand"));
        let entry = &notes.entries[1];
        assert_eq!(entry.text, "3 mm is stiff enough.\n2 mm bent.");
        assert_eq!((&entry.added, &entry.about), (&vec![4], &vec![9]), "a changed feature is not listed twice");
        assert_eq!((entry.at, entry.agent.as_str(), entry.request.as_str()), (7, "Agent", "stiffer"));
        notes.finish_turn(&Default::default(), turn);
        assert_eq!(notes.entries.len(), 3);
        notes.finish_turn(&Default::default(), DesignNote::default());
        assert_eq!(notes.entries.len(), 3, "no reason and no change, no entry");
    }

    /// An entry the agent wrote with a request of its own keeps it, with the agent's name, whether or
    /// not the turn has an entry of its own; an empty entry is never left.
    #[test]
    fn a_reason_with_a_request_of_its_own_stays_an_entry() {
        let own = DesignNote { at: 3, request: "Remember oak".into(), ..DesignNote::default() };
        // Save notes off: the turn's entry has no request and no changes.
        let mut notes = DesignNotes::default();
        let id = notes.push(own.clone());
        notes.finish_turn(&[id].into_iter().collect(), DesignNote { at: 7, agent: "Agent".into(), ..DesignNote::default() });
        assert_eq!(notes.entries, [DesignNote { id, agent: "Agent".into(), ..own.clone() }], "kept, and no empty entry after it");

        // On: the turn's own entry has the message as its request.
        let mut notes = DesignNotes::default();
        let id = notes.push(own.clone());
        let reason = notes.push(DesignNote { text: "3 mm is stiff enough.".into(), ..DesignNote::default() });
        let turn = DesignNote { at: 7, agent: "Agent".into(), request: "stiffer".into(), added: vec![4], ..DesignNote::default() };
        notes.finish_turn(&[id, reason].into_iter().collect(), turn);
        assert_eq!(notes.entries.len(), 2, "{notes:?}");
        assert_eq!(notes.entries[0], DesignNote { id, agent: "Agent".into(), ..own });
        assert_eq!((notes.entries[1].request.as_str(), notes.entries[1].text.as_str()), ("stiffer", "3 mm is stiff enough."));
        assert_eq!(notes.entries[1].added, [4]);

        // A reason emptied again leaves nothing.
        let mut notes = DesignNotes::default();
        let id = notes.push(DesignNote::default());
        notes.finish_turn(&[id].into_iter().collect(), DesignNote { agent: "Agent".into(), request: "why".into(), ..DesignNote::default() });
        assert!(notes.entries.is_empty(), "{notes:?}");
    }

    /// Reasons too long for one text are not cut: those that do not fit stay entries of their own.
    #[test]
    fn a_turns_reasons_too_long_for_one_text_stay_apart() {
        let mut notes = DesignNotes::default();
        let long = |c: char| c.to_string().repeat(MAX_TEXT_CHARS / 2);
        let ids: Vec<u64> = ['a', 'b', 'c'].map(|c| notes.push(DesignNote { text: long(c), ..DesignNote::default() })).to_vec();
        let turn = DesignNote { agent: "Agent".into(), request: "why".into(), added: vec![4], ..DesignNote::default() };
        notes.finish_turn(&ids.iter().copied().collect(), turn);
        let texts: Vec<&str> = notes.entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, [long('b'), long('c'), long('a')], "each whole; two halves and a line break are one too many");
        assert!(notes.entries.iter().all(|e| e.agent == "Agent"));
        assert_eq!(notes.entries[2].added, vec![4], "the turn's own entry holds what fits");
        assert!(notes.entries.windows(2).all(|w| w[0].id < w[1].id), "ids rise, oldest first");
    }

    #[test]
    fn an_entry_is_amended_and_deleted_by_id() {
        let mut notes = DesignNotes::default();
        let ids: Vec<u64> = (0..3).map(|_| notes.push(entry())).collect();
        assert!(notes.amend(ids[1], |n| {
            n.text = "y".repeat(MAX_TEXT_CHARS * 2);
            n.id = 99;
        }));
        assert_eq!((notes.entries[1].id, notes.entries[1].text.chars().count()), (ids[1], MAX_TEXT_CHARS), "its id stays, its text is cut");
        assert_eq!(notes.entries[1].request, entry().request, "the rest stays");
        assert!(!notes.amend(99, |_| {}));
        assert_eq!(notes.delete(&[ids[0], 99].into_iter().collect()), 1);
        assert_eq!(notes.entries.iter().map(|e| e.id).collect::<Vec<_>>(), ids[1..]);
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
