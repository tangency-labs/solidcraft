//! Personal weld presets (#24180 W61), as Hole's ([`crate::hole_presets`]): a weld's settings kept by name in
//! the person's own profile, never in the design. Choosing one fills in the open Weld panel, whose picks stay.

use super::last::{complete, fillet_sizes, own_values, placeless, put};
use super::{WeldDialog, request};
use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::hole_presets::{MAX_PRESETS, valid_name};
use crate::tool_form::presets::{NamePrompt, Personal, PersonalState, personal, same_record};
use crate::tool_form::{Control, Field};
use crate::ui_kit::{self, Text};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_engine::doc::weld::WeldSettings;
use solidcraft_ui_text::tr_by_id;

/// Most bytes one preset's settings take written out.
const MAX_SETTINGS: usize = 8 * 1024;
/// Most characters the name prompt holds: a name too long is told, not cut.
const MAX_TYPED: usize = 512;
const STAR: char = '★';

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Preset {
    name: String,
    /// Starred: listed before the others.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    favourite: bool,
    /// The weld's settings as a design saves them (mm), without its place on a joint. As they are read: what a
    /// newer version adds stays with the preset, which this one then refuses to use. A size the panel took from a
    /// sheet is left out: the panel proposes one again.
    settings: Value,
}

impl Preset {
    fn valid(&self) -> bool {
        name_valid(&self.name) && self.settings.is_object() && self.settings.to_string().len() <= MAX_SETTINGS
    }

    /// Its settings; none where this version cannot use them.
    fn read(&self) -> Option<WeldSettings> {
        let read: WeldSettings = serde_json::from_value(self.settings.clone()).ok()?;
        let settings = placeless(&read);
        let mut whole = settings.clone();
        // (a floating weld is only one with a curve to run along)
        if let Some(path) = &mut whole.path {
            path.curves.push("curve".into());
        }
        complete(&mut whole);
        whole.validate().ok().map(|()| settings)
    }

    /// Its name as the list shows it.
    fn shown(&self) -> String {
        if self.favourite { format!("{STAR} {}", self.name) } else { self.name.clone() }
    }
}

/// (A star before a name is the list's own.)
fn name_valid(name: &str) -> bool {
    valid_name(name) && !name.starts_with(STAR)
}

/// The presets, the starred ones first. Stored as one preference; a row that cannot be read is left out,
/// never the others.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Library(Vec<Preset>);

impl<'de> Deserialize<'de> for Library {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let rows = Vec::<Value>::deserialize(from)?;
        let mut library = Self::default();
        library.add(rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()));
        Ok(library)
    }
}

impl Library {
    /// Take in the presets whose names are free, as many as there is room for.
    fn add(&mut self, rows: impl IntoIterator<Item = Preset>) {
        for row in rows {
            if self.0.len() < MAX_PRESETS && row.valid() && self.find(&row.name).is_none() {
                self.0.push(row);
            }
        }
        self.stars_first();
    }

    /// Add the presets a settings profile brings; one of a name already here is left out.
    pub(crate) fn take_in(&mut self, brought: Library) {
        self.add(brought.0);
    }

    fn stars_first(&mut self) {
        self.0.sort_by_key(|preset| !preset.favourite);
    }

    /// The preset of that name, whatever its capitals.
    fn find(&self, name: &str) -> Option<usize> {
        let folded = name.to_lowercase();
        self.0.iter().position(|preset| preset.name.to_lowercase() == folded)
    }

    fn get(&self, name: &str) -> Option<&Preset> {
        self.0.get(self.find(name)?)
    }

    /// The preset of that name as it is now, for [`same_record`].
    fn record(&self, name: &str) -> Option<Value> {
        serde_json::to_value(self.get(name)?).ok()
    }

    /// `expected`: the preset as it was when Rename was clicked ([`Self::record`]). Another one that took its name
    /// since then, in another tab, is not renamed.
    fn rename(&mut self, old: &str, new: &str, expected: Option<&Value>) -> Result<(), &'static str> {
        let new = new.trim();
        if !name_valid(new) {
            return Err("hole_presets.invalid_name");
        }
        let index = self.find(old).ok_or("hole_presets.missing")?;
        if expected.is_some_and(|expected| !self.0.get(index).is_some_and(|preset| same_record(preset, expected))) {
            return Err("hole_presets.missing");
        }
        if self.find(new).is_some_and(|other| other != index) {
            return Err("hole_presets.name_exists");
        }
        self.0.get_mut(index).ok_or("hole_presets.missing")?.name = new.into();
        Ok(())
    }
}

/// The open panel's weld without its place and what the panel set from the joint, as a preset keeps it.
fn current(app: &SolveApp, d: &Dialog) -> Result<Value, &'static str> {
    let settings = request(d).and_then(|p| app.session.weld_settings(&p)).map_err(|_| "weld_presets.invalid_settings")?;
    let Kind::Weld(state) = &d.kind else { return Err("weld_presets.invalid_settings") };
    let mut settings = placeless(&settings);
    own_values(state, &state.panel, &mut settings, false, None);
    let preset = Preset { name: "weld".into(), favourite: false, settings: json!(settings) };
    if preset.valid() && preset.read().is_some() { Ok(preset.settings) } else { Err("weld_presets.invalid_settings") }
}

/// Keep the open panel's weld as a new preset.
pub(super) fn save(app: &mut SolveApp, d: &Dialog, name: &str) -> Result<(), &'static str> {
    let name = name.trim();
    if !name_valid(name) {
        return Err("hole_presets.invalid_name");
    }
    if app.preferences.weld_presets.find(name).is_some() {
        return Err("hole_presets.name_exists");
    }
    if app.preferences.weld_presets.0.len() >= MAX_PRESETS {
        return Err("hole_presets.full");
    }
    let settings = current(app, d)?;
    app.preferences.weld_presets.0.push(Preset { name: name.into(), favourite: false, settings });
    Ok(())
}

/// Whether `saved` is a floating weld's and the panel has no sketch picked.
fn off_its_sketch(d: &Dialog, saved: &WeldSettings) -> bool {
    saved.path.is_some() && matches!(&d.kind, Kind::Weld(state) if !state.panel.floating)
}

/// Keep the open panel's weld in the place of the preset `name`.
pub(super) fn overwrite(app: &mut SolveApp, d: &Dialog, name: &str) -> Result<(), &'static str> {
    let settings = current(app, d)?;
    let library = &mut app.preferences.weld_presets;
    let index = library.find(name).ok_or("hole_presets.missing")?;
    // (off its sketch the panel sends no angle or thickness: they would be lost)
    if library.0.get(index).and_then(Preset::read).is_some_and(|saved| off_its_sketch(d, &saved)) {
        return Err("weld_presets.invalid_settings");
    }
    library.0.get_mut(index).ok_or("hole_presets.missing")?.settings = settings;
    Ok(())
}

/// Fill in the open panel from the preset `name`, its type as if chosen there: the clicks keep it.
pub(super) fn choose(app: &SolveApp, d: &mut Dialog, name: &str) -> Result<(), &'static str> {
    let settings = app.preferences.weld_presets.get(name).ok_or("hole_presets.missing")?.read().ok_or("weld_presets.unsupported")?;
    let Kind::Weld(state) = &mut d.kind else { return Err("weld_presets.unsupported") };
    put(app, state, &settings);
    (state.type_chosen, state.compared) = (true, None);
    // (a size picked with a preset stays on a sheet, also where the last weld had the same)
    let picked = fillet_sizes(&state.panel);
    state.last_sizes.retain(|size| !picked.contains(size));
    Ok(())
}

/// Star the preset `name`, or take its star off.
pub(super) fn star(library: &mut Library, name: &str) {
    if let Some(preset) = library.find(name).and_then(|index| library.0.get_mut(index)) {
        preset.favourite = !preset.favourite;
        library.stars_first();
    }
}

/// Whether the open panel's weld is another than the preset `name` keeps. Read again only when either changed.
pub(super) fn modified(app: &SolveApp, d: &mut Dialog, name: &str) -> bool {
    // (one this version cannot use is never overwritten)
    let Some(saved) = app.preferences.weld_presets.get(name).and_then(Preset::read) else { return false };
    if off_its_sketch(d, &saved) {
        return false;
    }
    let Ok(asked) = request(d) else { return true };
    let Kind::Weld(state) = &mut d.kind else { return false };
    let saved_as = json!(saved);
    let key = format!("{} {} {} {asked} {saved_as}", state.panel.groove_read, state.panel.closed_run, state.panel.path_closes);
    if let Some((of, changed)) = &state.compared
        && *of == key
    {
        return *changed;
    }
    // (a box shows a length to a millionth of the design's unit, a pitch is the sum of two)
    let step = 2e-6 * state.panel.unit.1.max(1.0);
    let changed = !app.session.weld_settings(&asked).is_ok_and(|now| alike(&json!(as_chosen(state, placeless(&now), &saved)), &saved_as, step));
    state.compared = Some((key, changed));
    changed
}

/// `now` with what the joint picked has set, not the user, as in the preset `saved`: the groove its plates are
/// cut to, and what [`own_values`] names.
fn as_chosen(state: &WeldDialog, mut now: WeldSettings, saved: &WeldSettings) -> WeldSettings {
    // (a preset without a size: the one the panel opens with is no change either)
    own_values(state, &state.panel, &mut now, complete(&mut saved.clone()), None);
    if state.panel.groove_read {
        now.groove.clone_from(&saved.groove);
    }
    if now.weld_type == "butt" && (state.panel.both_by_groove || state.fillet_behind) {
        (now.both_sides, now.other_side) = (saved.both_sides, saved.other_side.clone());
    }
    if now.weld_type == "seam" && state.beam_proposed {
        now.process.clone_from(&saved.process);
    }
    if state.panel.closed_run || (state.panel.floating && state.panel.path_closes) {
        now.all_around = saved.all_around;
    }
    now
}

/// The same settings, their numbers no more than `step` apart.
fn alike(a: &Value, b: &Value, step: f64) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| (a - b).abs() <= step),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b, step)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| alike(a, b, step))),
        _ => a == b,
    }
}

/// The Personal presets section, above the Weld panel's own. Only the presets are kept: the one chosen, errors
/// and the name prompt belong to this dialog.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if !matches!(d.kind, Kind::Weld(_)) || !host.expanded("personal_weld_presets", "weld_presets.title", false) {
        return;
    }
    let mut state = d.personal_presets.take().unwrap_or_default();
    let modified = modified(app, d, &state.selected);
    let library = &app.preferences.weld_presets;
    let shown: Vec<String> = library.0.iter().map(Preset::shown).collect();
    let active = library.find(&state.selected);
    let intent = personal(
        host,
        Personal {
            prefix: "weld_presets",
            label: "preset",
            count: shown.len(),
            name: &|index| shown.get(index).map(String::as_str),
            active,
            selected: active.and_then(|index| shown.get(index)).map_or("", String::as_str),
            modified,
            confirming: state.confirming_delete.is_some(),
            error: state.error.filter(|_| state.prompt.is_none()),
        },
    );
    let mut starred = false;
    if let Some(preset) = active.and_then(|index| library.0.get(index)) {
        let label = if preset.favourite { tr!("weld_presets.unstar") } else { tr!("weld_presets.star") };
        let buttons = vec![("dialog:weld_presets:star", label, true, &mut starred)];
        render(host, [Field::control("weld_preset_star", Control::Actions { buttons })]);
    }
    if let Some(picked) = intent.select {
        let name = shown.iter().position(|item| *item == picked).and_then(|index| library.0.get(index)).map(|preset| preset.name.clone());
        let name = name.unwrap_or_default();
        if name != state.selected {
            let error = if name.is_empty() { None } else { choose(app, d, &name).err() };
            *state = PersonalState { selected: name, error, ..PersonalState::default() };
        }
    }
    if starred {
        star(&mut app.preferences.weld_presets, &state.selected);
        // (starred, it is no more as it was when Delete was clicked)
        state.confirming_delete = None;
    }
    if intent.overwrite {
        state.error = overwrite(app, d, &state.selected).err();
        state.confirming_delete = None;
    }
    if intent.save || intent.rename {
        let target = if intent.rename { app.preferences.weld_presets.record(&state.selected) } else { None };
        state.prompt = Some(NamePrompt { name: if intent.rename { state.selected.clone() } else { String::new() }, renaming: intent.rename, target });
        state.error = None;
        state.confirming_delete = None;
    }
    if intent.delete {
        state.confirming_delete = app.preferences.weld_presets.record(&state.selected);
        state.error = None;
    }
    if intent.confirm {
        let library = &mut app.preferences.weld_presets;
        let asked = state.confirming_delete.as_ref().and_then(|expected| {
            let index = library.find(&state.selected)?;
            same_record(library.0.get(index)?, expected).then_some(index)
        });
        if let Some(index) = asked {
            library.0.remove(index);
            *state = PersonalState::default();
        } else {
            state.confirming_delete = None;
            state.error = Some("hole_presets.missing");
        }
    } else if intent.cancel {
        state.confirming_delete = None;
    }
    d.personal_presets = Some(state);
}

/// A pending name prompt owns the keyboard, also after Escape has left its text field.
pub(crate) fn name_prompt_open(dialog: Option<&Dialog>) -> bool {
    dialog.is_some_and(|d| matches!(&d.kind, Kind::Weld(_)) && d.personal_presets.as_ref().is_some_and(|state| state.prompt.is_some()))
}

/// Drawn after the Weld panel, so the prompt owns input and its footer handles. `true` also covers the
/// prompt's last frame: its Enter and Cancel never reach the panel.
pub(crate) fn name_prompt(ctx: &egui::Context, app: &mut SolveApp, d: &mut Dialog) -> bool {
    if !matches!(d.kind, Kind::Weld(_)) {
        return false;
    }
    let Some(mut state) = d.personal_presets.take() else { return false };
    let Some(mut prompt) = state.prompt.take() else {
        d.personal_presets = Some(state);
        return false;
    };
    let (title, done) = if prompt.renaming {
        ("weld_presets.rename", tr!("weld_presets.rename"))
    } else {
        ("weld_presets.save", solidcraft_ui_text::tr_label("Save"))
    };
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("personal_weld_preset_name"), "save", tr_by_id(title))
        .actions(done, "Cancel", None)
        .show(ctx, true, |ui| {
            ui_kit::row(ui, "hole_presets.name", |ui| ui_kit::focused_text_field(ui, &mut prompt.name, tr!("hole_presets.name_hint")));
            if prompt.name.chars().count() > MAX_TYPED {
                prompt.name = prompt.name.chars().take(MAX_TYPED).collect();
            }
            if let Some(error) = state.error {
                ui_kit::text(ui, tr_by_id(error), Text::Report("weld_presets_name_error", true));
            }
        });
    ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
    });
    if closed || action == ui_kit::Action::Cancel {
        state.error = None;
    } else if action == ui_kit::Action::Ok {
        let renamed = if prompt.renaming {
            app.preferences.weld_presets.rename(&state.selected, &prompt.name, prompt.target.as_ref())
        } else {
            save(app, d, &prompt.name)
        };
        state.error = renamed.err();
        if state.error.is_none() {
            state.selected = prompt.name.trim().into();
        } else {
            state.prompt = Some(prompt);
        }
    } else {
        state.prompt = Some(prompt);
    }
    d.personal_presets = Some(state);
    true
}
