//! Saved custom thread sizes (#6134): custom threads kept in the user's profile and offered under
//! the Custom series of the Thread dialog and of a tapped hole in the Hole dialog, in every design.
//! A saved size is a name and the custom designation the thread service reads (`Custom 10x1.5x90`),
//! worked out to numbers when it is saved, so it means the same thread in any design. Picking one
//! only fills the dialog's Profile, Diameter, Pitch and Angle rows; the feature keeps its own
//! designation, so a design builds the same where the profile has no such size.

use serde::{Deserialize, Serialize, de};
use solidcraft_engine::doc::Document;
use std::collections::BTreeMap;

use crate::dialogs::{Dialog, Kind};
use crate::dialogs_thread::CustomRows;
use crate::tool_form::presets::{NamePrompt, PersonalState};
use crate::ui_kit::{self, Text};
use solidcraft_ui_text::tr_by_id;

const MAX_SIZES: usize = 64;
const MAX_NAME: usize = 96;
/// The longest designation kept: a custom designation of numbers is far shorter.
const MAX_DESIGNATION: usize = 128;

const INVALID_NAME: &str = "thread.saved_sizes.invalid_name";
const INVALID_VALUES: &str = "thread.saved_sizes.invalid_values";
const MISSING: &str = "thread.saved_sizes.missing";
const UNSUPPORTED: &str = "thread.saved_sizes.unsupported";
const NAME_EXISTS: &str = "thread.saved_sizes.name_exists";

/// A saved custom thread: its name and its designation of numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Size {
    name: String,
    designation: String,
    /// Which size this is, kept when it is overwritten or renamed and new when a size is saved
    /// again under a deleted size's name. Stored with the size, so a tab that reloads the
    /// preference still tells the two apart (#6134 review); 0 for a size stored without one.
    #[serde(default)]
    stamp: u64,
    /// Values a newer version saved. They survive renaming and are never dropped silently: a size
    /// that has them can't be picked or overwritten here.
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

fn valid_text(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(char::is_control)
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name == name.trim() && valid_text(name, MAX_NAME)
}

/// Whether `designation` is a custom thread of numbers the thread service reads: the only kind a
/// saved size holds (a parameter name would mean something else, or nothing, in another design).
fn portable(designation: &str) -> bool {
    valid_text(designation, MAX_DESIGNATION) && crate::dialogs_thread::custom_of_numbers(designation)
}

impl Size {
    fn validate(&self) -> Result<(), &'static str> {
        if !valid_name(&self.name) {
            return Err(INVALID_NAME);
        }
        if !portable(&self.designation) {
            return Err(INVALID_VALUES);
        }
        Ok(())
    }
}

/// Stored as one preference array. A malformed row cannot discard unrelated preferences or valid
/// rows; the rows and every string are bounded.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Library(Vec<Size>);

impl<'de> Deserialize<'de> for Library {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LibraryVisitor;
        impl<'de> de::Visitor<'de> for LibraryVisitor {
            type Value = Library;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of saved custom thread sizes")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Library, A::Error> {
                let mut library = Library::default();
                for _ in 0..MAX_SIZES {
                    let Some(row) = seq.next_element::<serde_json::Value>()? else { return Ok(library) };
                    if let Ok(size) = serde_json::from_value::<Size>(row)
                        && size.validate().is_ok()
                        && library.find(&size.name).is_none()
                    {
                        library.0.push(size);
                    }
                }
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(library)
            }
        }
        deserializer.deserialize_seq(LibraryVisitor)
    }
}

impl Library {
    /// Names are unique ignoring case.
    fn find(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.0.iter().position(|item| item.name == name).or_else(|| {
            let folded = name.to_lowercase();
            self.0.iter().position(|item| item.name.to_lowercase() == folded)
        })
    }

    fn get(&self, name: &str) -> Option<&Size> {
        self.find(name).and_then(|index| self.0.get(index))
    }

    /// The stamp of the size `name`, for rows filled from it or saved as it.
    fn stamp(&self, name: &str) -> u64 {
        self.get(name).map_or(0, |size| size.stamp)
    }

    /// A stamp no size here has: hashed from the time, the name and a per-process random key, so
    /// two tabs saving the same name at once still differ.
    fn fresh_stamp(&self, name: &str) -> u64 {
        use std::hash::BuildHasher;
        let keys = std::collections::hash_map::RandomState::new();
        let now = crate::now_ms().to_bits();
        (0u64..64)
            .map(|salt| keys.hash_one((now, name, salt)))
            .find(|stamp| *stamp != 0 && self.0.iter().all(|size| size.stamp != *stamp))
            .unwrap_or_else(|| self.0.iter().map(|size| size.stamp).max().unwrap_or(0).wrapping_add(1).max(1))
    }

    pub(crate) fn save(&mut self, name: &str, designation: Option<String>) -> Result<(), &'static str> {
        let name = name.trim();
        if self.find(name).is_some() {
            return Err(NAME_EXISTS);
        }
        if self.0.len() >= MAX_SIZES {
            return Err("thread.saved_sizes.full");
        }
        let stamp = self.fresh_stamp(name);
        let size = Size { name: name.into(), designation: designation.ok_or(INVALID_VALUES)?, stamp, unknown: BTreeMap::new() };
        size.validate()?;
        self.0.push(size);
        Ok(())
    }

    /// Deletes the size `name`; whether there was one.
    #[cfg(test)]
    pub(crate) fn remove(&mut self, name: &str) -> bool {
        let Some(index) = self.find(name) else { return false };
        self.0.remove(index);
        true
    }

    /// Whether the rows now make another thread than the size picked.
    fn modified(&self, selected: &str, designation: Option<&str>) -> bool {
        self.get(selected).is_some_and(|saved| designation != crate::dialogs_thread::canonical(&saved.designation).as_deref())
    }

    fn overwrite(&mut self, selected: &str, designation: Option<String>) -> Result<(), &'static str> {
        let index = self.find(selected).ok_or(MISSING)?;
        let saved = self.0.get_mut(index).ok_or(MISSING)?;
        if !saved.unknown.is_empty() {
            return Err(UNSUPPORTED);
        }
        let designation = designation.filter(|d| portable(d)).ok_or(INVALID_VALUES)?;
        saved.designation = designation;
        Ok(())
    }

    fn rename_matching(&mut self, old: &str, new: &str, expected: Option<&serde_json::Value>) -> Result<(), &'static str> {
        let new = new.trim();
        if !valid_name(new) {
            return Err(INVALID_NAME);
        }
        let index = self.find(old).ok_or(MISSING)?;
        if let Some(expected) = expected
            && !self.0.get(index).is_some_and(|item| crate::tool_form::presets::same_record(item, expected))
        {
            return Err(MISSING);
        }
        if self.find(new).is_some_and(|other| other != index) {
            return Err(NAME_EXISTS);
        }
        self.0.get_mut(index).ok_or(MISSING)?.name = new.into();
        Ok(())
    }

    #[cfg(test)]
    fn rename(&mut self, old: &str, new: &str) -> Result<(), &'static str> {
        self.rename_matching(old, new, None)
    }

    /// The designation of the size `name`, to fill the rows with; refused for a size a newer
    /// version saved with values this one can't use.
    fn recall(&self, name: &str) -> Result<&str, &'static str> {
        let saved = self.get(name).ok_or(MISSING)?;
        if !saved.unknown.is_empty() {
            return Err(UNSUPPORTED);
        }
        Ok(&saved.designation)
    }
}

/// The Saved sizes section under a custom thread's rows: pick a saved size to fill the rows, save
/// the rows' thread under a name, or overwrite, rename or delete the size picked. `designation` is
/// the designation the rows make now; a size picked writes its own there. Returns whether a size
/// was picked, so the caller reads the rows again from the new designation.
pub(crate) fn rows(
    host: &mut impl crate::dialogs::tool_body::ToolBody,
    doc: &Document,
    library: &mut Library,
    r: &mut CustomRows,
    designation: &mut String,
) -> bool {
    let open = host.expanded("saved_thread_sizes", "thread.saved_sizes.title", false);
    let now = r.portable(doc);
    // The value the rows were filled from or saved as, as the thread service writes it.
    let mut saved_as = r.saved_as.take();
    // The stamp of the size the rows were filled from or saved as.
    let mut stamp = r.saved_stamp;
    // Whether the rows and the Designation are still what they were filled with: judged on what
    // is typed, so a parameter put in a row, or a Designation typed that the rows can't show, is
    // an edit even while the rows have the same values (#6134 review).
    let untouched = saved_as.is_some()
        && r.authored(doc).and_then(|a| crate::dialogs_thread::canonical(&a)) == saved_as
        && crate::dialogs_thread::canonical(designation) == saved_as;
    // The size picked was changed elsewhere (another tab saved over it) while the rows here are
    // still the ones it filled: take its new value, so the rows never offer to write the older
    // one back. Checked with the section collapsed too, since OK applies the rows either way.
    // A size deleted and saved again under the name is another size (another stamp), so only a
    // new pick fills the rows then.
    let newer = library
        .get(&r.saved.selected)
        .filter(|size| size.unknown.is_empty() && untouched && size.stamp == stamp)
        .and_then(|size| Some((size.designation.clone(), crate::dialogs_thread::canonical(&size.designation)?)))
        .filter(|(_, value)| Some(value) != saved_as.as_ref());
    let mut picked = false;
    if let Some((stored, value)) = newer.clone() {
        designation.clear();
        designation.push_str(&stored);
        saved_as = Some(value);
        picked = true;
    }
    if !open {
        refill(r, designation, picked, (saved_as, stamp));
        return picked;
    }
    let state = &mut r.saved;
    let intent = crate::tool_form::presets::personal(
        host,
        crate::tool_form::presets::Personal {
            prefix: "thread.saved_sizes",
            label: "size",
            count: library.0.len(),
            name: &|index| library.0.get(index).map(|item| item.name.as_str()),
            active: library.find(&state.selected),
            selected: &state.selected,
            // Only an edit made here: rows that still make the value they were filled from are
            // not modified, whatever the profile holds now.
            modified: newer.is_none() && !untouched && library.modified(&state.selected, now.as_deref()),
            confirming: state.confirming_delete.is_some(),
            error: state.error.filter(|_| state.prompt.is_none()),
        },
    );
    // A pick recalls the size even when it is the one picked already: the rows may have been
    // edited since.
    if let Some(selected) = intent.select {
        state.selected = selected;
        state.prompt = None;
        state.confirming_delete = None;
        state.error = None;
        if !state.selected.is_empty() {
            match library.recall(&state.selected) {
                Ok(saved) => {
                    designation.clear();
                    designation.push_str(saved);
                    saved_as = crate::dialogs_thread::canonical(saved);
                    stamp = library.stamp(&state.selected);
                    picked = true;
                }
                Err(why) => state.error = Some(why),
            }
        } else {
            saved_as = None;
        }
    }
    if intent.overwrite {
        state.error = library.overwrite(&state.selected, now.clone()).err();
        if state.error.is_none() {
            saved_as = now;
            stamp = library.stamp(&state.selected);
        }
        state.confirming_delete = None;
    }
    if intent.save || intent.rename {
        let target = intent
            .rename
            .then(|| library.find(&state.selected).and_then(|i| library.0.get(i)).and_then(|item| serde_json::to_value(item).ok()))
            .flatten();
        state.prompt = Some(NamePrompt { name: if intent.rename { state.selected.clone() } else { String::new() }, renaming: intent.rename, target });
        state.error = None;
        state.confirming_delete = None;
    }
    if intent.delete {
        state.confirming_delete = library.find(&state.selected).and_then(|i| library.0.get(i)).and_then(|item| serde_json::to_value(item).ok());
        state.error = None;
    }
    if intent.confirm {
        let matched = state.confirming_delete.as_ref().and_then(|expected| {
            let index = library.find(&state.selected)?;
            let item = library.0.get(index)?;
            crate::tool_form::presets::same_record(item, expected).then_some(index)
        });
        if let Some(index) = matched {
            library.0.remove(index);
            *state = PersonalState::default();
            saved_as = None;
        } else {
            state.confirming_delete = None;
            state.error = Some(MISSING);
        }
    } else if intent.cancel {
        state.confirming_delete = None;
    }
    refill(r, designation, picked, (saved_as, stamp));
    picked
}

/// The rows read again from the size picked, even when the designation did not change (a row
/// edit that failed leaves it as it was), keeping the section's own state; and the value they
/// now hold, with the stamp of the size it came from.
fn refill(r: &mut CustomRows, designation: &str, picked: bool, (saved_as, stamp): (Option<String>, u64)) {
    if picked && let Some(mut fresh) = CustomRows::of(designation) {
        fresh.saved = std::mem::take(&mut r.saved);
        *r = fresh;
    }
    r.saved_as = saved_as;
    r.saved_stamp = stamp;
}

/// The custom rows of the open Thread dialog or of a new Hole's tapped thread, when the Custom
/// series is shown.
fn custom_rows(d: &mut Dialog) -> Option<&mut CustomRows> {
    match &mut d.kind {
        Kind::Thread { options, .. } => options.custom.as_deref_mut(),
        Kind::Hole { opts, .. } => opts.custom_rows.as_deref_mut(),
        _ => None,
    }
}

/// Global shortcuts run before dialogs. A pending name prompt owns their keyboard even when
/// Escape has already left its text field.
pub(crate) fn name_prompt_open(dialog: Option<&Dialog>) -> bool {
    dialog.is_some_and(|d| match &d.kind {
        Kind::Thread { options, .. } => options.custom.as_ref().is_some_and(|r| r.saved.prompt.is_some()),
        Kind::Hole { opts, .. } => opts.custom_rows.as_ref().is_some_and(|r| r.saved.prompt.is_some()),
        _ => false,
    })
}

/// Drawn after the dialog's card, so the prompt owns input and its footer handles. `true` also
/// covers the prompt's frame: its Enter and Cancel never reach the dialog.
pub(crate) fn name_prompt(ctx: &egui::Context, d: &mut Dialog, library: &mut Library, doc: &Document) -> bool {
    let Some(r) = custom_rows(d) else { return false };
    let Some(mut prompt) = r.saved.prompt.take() else { return false };
    let now = r.portable(doc);
    let state = &mut r.saved;
    let title = tr_by_id(if prompt.renaming { "thread.saved_sizes.rename" } else { "thread.saved_sizes.save" });
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("saved_thread_size_name"), "save", title)
        .actions(if prompt.renaming { tr!("thread.saved_sizes.rename") } else { solidcraft_ui_text::tr_label("Save") }, "Cancel", None)
        .show(ctx, true, |ui| {
            ui_kit::row(ui, "thread.saved_sizes.name", |ui| ui_kit::focused_text_field(ui, &mut prompt.name, tr!("thread.saved_sizes.name_hint")));
            // Keep an over-long name for a clear error, but bound what the prompt holds.
            if prompt.name.len() > MAX_DESIGNATION {
                let end = prompt.name.char_indices().map(|(index, _)| index).take_while(|index| *index <= MAX_DESIGNATION).last().unwrap_or(0);
                prompt.name.truncate(end);
            }
            if let Some(error) = state.error {
                ui_kit::text(ui, tr_by_id(error), Text::Report("saved_thread_size_name_error", true));
            }
        });
    ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
    });
    if closed || action == ui_kit::Action::Cancel {
        state.error = None;
    } else if action == ui_kit::Action::Ok {
        state.error = if prompt.renaming {
            library.rename_matching(&state.selected, &prompt.name, prompt.target.as_ref()).err()
        } else {
            library.save(&prompt.name, now.clone()).err()
        };
        if state.error.is_none() {
            state.selected = prompt.name.trim().into();
            if !prompt.renaming {
                r.saved_as = now;
                r.saved_stamp = library.stamp(&state.selected);
            }
        } else {
            state.prompt = Some(prompt);
        }
    } else {
        state.prompt = Some(prompt);
    }
    true
}

#[cfg(test)]
#[path = "thread_sizes_tests.rs"]
mod tests;
