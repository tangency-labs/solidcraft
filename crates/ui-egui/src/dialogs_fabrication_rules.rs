//! The Fabrication Rules window (#21885, spec §7.6), opened by Manage… in the Joint Plate dialog's
//! Rules section: every rule set's limits with their clauses, editions and confidence, and the
//! company sets in preferences, which it copies from Eurocode (Ruling 3), edits, renames, deletes,
//! imports and exports. UI only (Ruling 5): a plate stores the set it was made with, so nothing
//! here changes a plate. A rule set is a fabrication aid, not a design check.
use crate::{
    SolveApp,
    joint_rule_sets::Library,
    ui_kit::{self, BackingTooltipExt as _, StatusTone},
};
use solidcraft_engine::doc::{
    joint_rule_file,
    joint_rules::{self, BOLTS, Company, Confidence, Limit, MAX_THICKNESSES, Set, Snapshot},
};
use solidcraft_theme::Tokens;
use solidcraft_ui_text::{format, tr};

/// The set the window shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shown {
    Builtin(Set),
    /// A company set in preferences, by name.
    Company(String),
}

impl Default for Shown {
    fn default() -> Self {
        Shown::Builtin(Set::Eurocode)
    }
}

/// A company set's fields as typed, kept in the window until Save, which stores them only when
/// [`Company::validate`] takes them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Draft {
    pub(crate) edge_factor: String,
    pub(crate) pitch_factor: String,
    /// One per [`BOLTS`].
    pub(crate) bolts: Vec<bool>,
    /// mm, separated by semicolons or spaces (a comma is a decimal comma).
    pub(crate) thicknesses: String,
    pub(crate) punching: bool,
}

impl Draft {
    fn of(c: &Company) -> Self {
        Draft {
            edge_factor: c.edge_factor.to_string(),
            pitch_factor: c.pitch_factor.to_string(),
            bolts: BOLTS.iter().map(|(n, _)| c.bolts.iter().any(|b| b == n)).collect(),
            thicknesses: c.thicknesses.iter().map(f64::to_string).collect::<Vec<_>>().join("; "),
            punching: c.punching,
        }
    }

    /// `base` with these fields, refused when a number doesn't read (validation is the library's).
    /// Numbers take a decimal point or a decimal comma, as every number field does (#1347).
    fn company(&self, base: &Company) -> Result<Company, String> {
        let number = |field: &str, text: &str| {
            ui_kit::parse_number(text).ok_or_else(|| {
                // A typed text is shown cut short.
                let shown: String = text.trim().chars().take(16).collect();
                format("ui.joint_rules.not_a_number", &[("field", tr(field)), ("text", &shown)])
            })
        };
        let mut thicknesses = Vec::new();
        // One past the most a set lists, so validation refuses a longer list by name.
        for t in self.thicknesses.split(|c: char| c == ';' || c.is_whitespace()).filter(|t| !t.is_empty()).take(MAX_THICKNESSES + 1) {
            thicknesses.push(number("ui.joint_rules.thicknesses", t)?);
        }
        Ok(Company {
            edge_factor: number("ui.joint_rules.edge_factor", &self.edge_factor)?,
            pitch_factor: number("ui.joint_rules.pitch_factor", &self.pitch_factor)?,
            bolts: BOLTS.iter().zip(&self.bolts).filter(|(_, on)| **on).map(|((n, _), _)| n.to_string()).collect(),
            thicknesses,
            punching: self.punching,
            ..base.clone()
        })
    }
}

/// The name a Copy or Rename prompt asks for, as typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Prompt {
    Copy(String),
    Rename(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Request {
    Import,
    Export,
}

/// The window's state, kept in egui's temporary data while the Joint Plate dialog is open.
#[derive(Clone, Debug, Default)]
pub(crate) struct Manager {
    pub(crate) open: bool,
    pub(crate) shown: Shown,
    /// The shown company set's fields as typed.
    pub(crate) draft: Option<Draft>,
    /// Why the last Save, Copy or Rename was refused.
    pub(crate) error: Option<String>,
    pub(crate) prompt: Option<Prompt>,
    /// Delete was pressed: the confirmation is showing.
    pub(crate) deleting: bool,
    /// The last Save, Rename or Delete: the set as it was and as it is now (none once deleted), for
    /// the Joint Plate dialog under the window to follow.
    pub(crate) changed: Option<(Company, Option<Company>)>,
    request: Option<Request>,
    /// The prompt's name was longer than it holds and was cut: the cut name is never taken.
    cut: bool,
}

fn id() -> egui::Id {
    egui::Id::unique("sc_fabrication_rules")
}

/// Opens the window on `shown` (the Manage… button).
pub(crate) fn open(ctx: &egui::Context, library: &Library, shown: Shown) {
    let mut m = Manager { open: true, ..Manager::default() };
    m.select(library, shown);
    ctx.data_mut(|data| data.insert_temp(id(), m));
}

/// Closes the window (a Joint Plate dialog opened afresh).
pub(crate) fn close(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<Manager>(id()));
}

/// Whether the window is open over a Joint Plate dialog: it then owns the keyboard.
pub(crate) fn is_open(ctx: &egui::Context, dialog: Option<&crate::dialogs::Dialog>) -> bool {
    dialog.is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::JointPlate(_)))
        && ctx.data_mut(|data| data.get_temp::<Manager>(id())).is_some_and(|m| m.open)
}

impl Manager {
    /// The company set shown, from preferences.
    pub(crate) fn company<'a>(&self, library: &'a Library) -> Option<&'a Company> {
        match &self.shown {
            Shown::Company(name) => library.get(name),
            Shown::Builtin(_) => None,
        }
    }

    /// Shows `shown`, its fields as stored.
    pub(crate) fn select(&mut self, library: &Library, shown: Shown) {
        self.shown = shown;
        self.draft = self.company(library).map(Draft::of);
        self.error = None;
        self.prompt = None;
        self.cut = false;
        self.deleting = false;
    }

    /// Bounds the prompt's `name` to twice the longest a set takes, which keeps an over-long name
    /// for a clear refusal; a name it cuts is remembered as cut until it is typed shorter.
    pub(crate) fn bound(&mut self, name: &mut String) {
        let (n, most) = (name.chars().count(), joint_rules::MAX_NAME_CHARS * 2);
        if n > most {
            *name = name.chars().take(most).collect();
            self.cut = true;
        } else if n < most {
            self.cut = false;
        }
    }

    /// The Copy or Rename prompt confirmed: a name the prompt cut is refused, never the part kept
    /// (whose trimmed text could be another, shorter name).
    pub(crate) fn answer(&mut self, library: &mut Library, prompt: &Prompt) -> Result<(), String> {
        if self.cut {
            return Err(joint_rules::name_rule());
        }
        match prompt {
            Prompt::Copy(name) => self.copy(library, name),
            Prompt::Rename(name) => self.rename(library, name),
        }
    }

    /// The shown set's limits: a built-in set's, or a company set's base carrying it.
    pub(crate) fn snapshot(&self, library: &Library) -> Option<Snapshot> {
        match &self.shown {
            Shown::Builtin(set) => joint_rules::snapshot(*set),
            Shown::Company(_) => self.company(library).and_then(|c| joint_rules::resolve(c).ok()),
        }
    }

    /// Copies the shown set into a new company set named `name` and shows it: Eurocode with factors
    /// of 1 and no restrictions, or a company set as it is stored. None has nothing to copy.
    pub(crate) fn copy(&mut self, library: &mut Library, name: &str) -> Result<(), String> {
        let name = name.trim().to_string();
        let set = match &self.shown {
            Shown::Builtin(Set::None) => return Err(tr!("ui.joint_rules.nothing_to_copy").into()),
            Shown::Builtin(base) => Company {
                name: name.clone(),
                base: *base,
                edge_factor: 1.0,
                pitch_factor: 1.0,
                bolts: Vec::new(),
                thicknesses: Vec::new(),
                punching: true,
            },
            Shown::Company(from) => {
                Company { name: name.clone(), ..library.get(from).cloned().ok_or_else(|| format("ui.joint_rules.missing", &[("name", from)]))? }
            }
        };
        library.add(set)?;
        self.select(library, Shown::Company(name));
        Ok(())
    }

    /// Stores the typed fields over the shown company set when they're valid; otherwise keeps them
    /// and the refusal, and preferences are unchanged.
    pub(crate) fn save(&mut self, library: &mut Library) -> Result<(), String> {
        let (Some(c), Some(draft)) = (self.company(library).cloned(), &self.draft) else { return Ok(()) };
        let saved = draft.company(&c).and_then(|set| library.replace(&c.name, set.clone()).map(|()| set));
        self.error = saved.as_ref().err().cloned();
        let set = saved?;
        // The stored values, as stored ("1,1" reads back as "1.1").
        self.draft = Some(Draft::of(&set));
        self.changed = Some((c, Some(set)));
        Ok(())
    }

    /// Whether the typed fields differ from the stored set.
    pub(crate) fn modified(&self, library: &Library) -> bool {
        self.company(library).is_some_and(|c| self.draft.as_ref() != Some(&Draft::of(c)))
    }

    /// Renames the shown company set; the typed fields stay as typed.
    pub(crate) fn rename(&mut self, library: &mut Library, name: &str) -> Result<(), String> {
        let name = name.trim().to_string();
        let Some(c) = self.company(library).cloned() else { return Ok(()) };
        let renamed = Company { name: name.clone(), ..c.clone() };
        library.replace(&c.name, renamed.clone())?;
        self.changed = Some((c, Some(renamed)));
        self.shown = Shown::Company(name);
        Ok(())
    }

    /// Delete pressed: asks first; nothing is removed until [`Manager::delete`].
    pub(crate) fn ask_delete(&mut self) {
        self.deleting = self.company_shown();
    }

    /// Delete confirmed: removes the shown company set and shows Eurocode.
    pub(crate) fn delete(&mut self, library: &mut Library) {
        if let Some(c) = self.company(library).cloned() {
            library.remove(&c.name);
            self.changed = Some((c, None));
        }
        self.select(library, Shown::default());
    }

    fn company_shown(&self) -> bool {
        matches!(self.shown, Shown::Company(_))
    }
}

/// The table's rows: each limit's label key, the limit, and for a company set the factor that
/// tightens it.
fn limits(s: &Snapshot) -> [(&'static str, &Limit, Option<f64>); 14] {
    let edge = s.company.as_ref().map(|c| c.edge_factor);
    let pitch = s.company.as_ref().map(|c| c.pitch_factor);
    [
        ("ui.joint_rules.clearance_small", &s.clearance_small, None),
        ("ui.joint_rules.clearance_medium", &s.clearance_medium, None),
        ("ui.joint_rules.clearance_large", &s.clearance_large, None),
        ("ui.joint_rules.edge_min", &s.edge_min, edge),
        ("ui.joint_rules.end_min", &s.end_min, edge),
        ("ui.joint_rules.pitch_min", &s.pitch_min, pitch),
        ("ui.joint_rules.gauge_min", &s.gauge_min, pitch),
        ("ui.joint_rules.stagger_gauge", &s.stagger_gauge, pitch),
        ("ui.joint_rules.stagger_pair", &s.stagger_pair, pitch),
        ("ui.joint_rules.pitch_max_factor", &s.pitch_max_factor, None),
        ("ui.joint_rules.pitch_max_cap", &s.pitch_max_cap, None),
        ("ui.joint_rules.edge_max_factor", &s.edge_max_factor, None),
        ("ui.joint_rules.edge_max_add", &s.edge_max_add, None),
        ("ui.joint_rules.punch", &s.punch, None),
    ]
}

/// A limit's value, with a company set's factor alongside ("1.2 × 1.1").
pub(crate) fn value_text(value: f64, factor: Option<f64>) -> String {
    match factor {
        Some(f) => format!("{value} × {f}"),
        None => value.to_string(),
    }
}

/// Each limit of `s` as the table shows it: label, value, clause, edition and confidence.
pub(crate) fn limit_rows(s: &Snapshot) -> Vec<[String; 5]> {
    limits(s)
        .iter()
        .map(|(key, l, factor)| {
            let confidence = match l.confidence {
                Confidence::Checked => "ui.joint_plate.checked",
                Confidence::Unconfirmed => "ui.joint_plate.unconfirmed",
            };
            [tr(*key).to_string(), value_text(l.value, *factor), l.clause.clone(), l.edition.clone(), tr(confidence).to_string()]
        })
        .collect()
}

/// Draws the window and its prompts while it's open, and runs an Import or Export it asked for.
/// Returns whether it was open (the Joint Plate dialog under it then leaves Enter and Escape alone),
/// and a set it saved, renamed or deleted ([`Manager::changed`]).
pub(crate) fn show(ctx: &egui::Context, app: &mut SolveApp) -> (bool, Option<(Company, Option<Company>)>) {
    let Some(mut m) = ctx.data_mut(|data| data.get_temp::<Manager>(id())).filter(|m| m.open) else { return (false, None) };
    let library = &mut app.preferences.joint_rule_sets;
    // A set deleted or renamed elsewhere: show Eurocode.
    if matches!(m.shown, Shown::Company(_)) && m.company(library).is_none() {
        m.select(library, Shown::default());
    }
    let modal = m.prompt.is_some() || m.deleting;
    let window = ui_kit::Window::new(id(), "settings", tr!("ui.joint_rules.title"));
    // While a prompt is open Enter is the prompt's: the window, drawn first, leaves it alone.
    let window = if modal { window } else { window.fields() };
    let (closed, action) = window.cards(3.0).actions("", tr!("ui.close"), None).show(ctx, true, |ui| {
        ui.add_enabled_ui(!modal, |ui| body(ui, &mut m, library));
    });
    if !modal && (closed || action == ui_kit::Action::Cancel) {
        m.open = false;
    }
    prompts(ctx, &mut m, library);
    let request = m.request.take();
    let changed = m.changed.take();
    ctx.data_mut(|data| data.insert_temp(id(), m));
    match request {
        Some(Request::Import) => app.pick_file(tr!("ui.joint_rules.file_kind"), &["json"], |app, path| {
            if let Some(path) = path {
                let (message, error) = import(app, &path);
                app.set_status(message, error);
            }
        }),
        Some(Request::Export) => app.pick_save("joint-rules.json", &["json"], |app, path| {
            if let Some(path) = path {
                let (message, error) = export(app, &path);
                app.set_status(message, error);
            }
        }),
        None => {}
    }
    (true, changed)
}

fn body(ui: &mut egui::Ui, m: &mut Manager, library: &mut Library) {
    let mut names = vec![tr!("ui.joint_plate.set_none").to_string(), tr!("ui.joint_plate.set_eurocode").to_string()];
    names.extend(library.sets().iter().map(|c| c.name.clone()));
    let was = match &m.shown {
        Shown::Builtin(Set::None) => 0,
        Shown::Builtin(_) => 1,
        Shown::Company(name) => library.sets().iter().position(|c| &c.name == name).map_or(1, |i| i + 2),
    };
    let mut pick = was;
    let shown: Vec<&str> = names.iter().map(String::as_str).collect();
    ui_kit::choice_row(ui, tr!("ui.joint_plate.rule_set"), "fabrication_rules_set", &mut pick, &shown);
    if pick != was {
        let set = match pick {
            0 => Shown::Builtin(Set::None),
            1 => Shown::Builtin(Set::Eurocode),
            i => library.sets().get(i - 2).map_or_else(Shown::default, |c| Shown::Company(c.name.clone())),
        };
        m.select(library, set);
    }
    if let Some(draft) = &mut m.draft {
        ui_kit::text_row(ui, tr!("ui.joint_rules.edge_factor"), &mut draft.edge_factor, "1.0");
        ui_kit::text_row(ui, tr!("ui.joint_rules.pitch_factor"), &mut draft.pitch_factor, "1.0");
        ui_kit::row(ui, tr!("ui.joint_rules.bolts"), |_| {});
        let mut boxes: Vec<(&str, &mut bool)> = BOLTS.iter().map(|(n, _)| *n).zip(draft.bolts.iter_mut()).collect();
        ui_kit::checkbox_grid(ui, &mut boxes, 5);
        ui_kit::status_line(ui, tr!("ui.joint_rules.bolts_hint"), StatusTone::Dim);
        ui_kit::text_row(ui, tr!("ui.joint_rules.thicknesses"), &mut draft.thicknesses, tr!("ui.joint_rules.thicknesses_hint"));
        ui_kit::row(ui, tr!("ui.joint_rules.punching"), |ui| {
            ui_kit::checkbox(ui, "", &mut draft.punching);
        });
    }
    let company = m.company_shown();
    let modified = m.modified(library);
    let button = |ui: &mut egui::Ui, action: &str, key: &str, enabled: bool| {
        let response = ui_kit::button(ui, tr(key), ui_kit::Button::Enabled(enabled));
        crate::scenario::publish_handle(&format!("dialog:fabrication_rules:{action}"), response.rect.center());
        response.clicked()
    };
    ui.horizontal_wrapped(|ui| {
        if company && button(ui, "save", "ui.joint_rules.save", modified) {
            let _ = m.save(library);
        }
        if button(ui, "copy", "ui.joint_rules.copy", m.shown != Shown::Builtin(Set::None)) {
            let name = match &m.shown {
                Shown::Company(name) => format("ui.joint_rules.copy_name", &[("name", name)]),
                Shown::Builtin(_) => String::new(),
            };
            m.prompt = Some(Prompt::Copy(name));
            (m.error, m.cut) = (None, false);
        }
        if button(ui, "rename", "ui.joint_rules.rename", company) {
            m.prompt = Some(Prompt::Rename(m.company(library).map(|c| c.name.clone()).unwrap_or_default()));
            (m.error, m.cut) = (None, false);
        }
        if button(ui, "delete", "ui.joint_rules.delete", company) {
            m.ask_delete();
        }
        if button(ui, "import", "ui.joint_rules.import", true) {
            m.request = Some(Request::Import);
        }
        if button(ui, "export", "ui.joint_rules.export", !library.sets().is_empty()) {
            m.request = Some(Request::Export);
        }
    });
    if m.prompt.is_none()
        && let Some(error) = &m.error
    {
        ui_kit::status_line(ui, error, StatusTone::Error);
    }
    // The limits last: the window's body scrolls, and the fields and actions above stay in reach.
    match m.snapshot(library) {
        None => {
            ui_kit::status_line(ui, tr!("ui.joint_rules.none_note"), StatusTone::Dim);
        }
        Some(s) => {
            if !m.company_shown() {
                ui_kit::status_line(ui, tr!("ui.joint_rules.built_in_note"), StatusTone::Dim);
            }
            if s.draft {
                ui_kit::status_line(ui, &format("ui.joint_rules.draft_note", &[("edition", &s.edition)]), StatusTone::Warning);
            }
            table(ui, &s);
        }
    }
}

fn table(ui: &mut egui::Ui, s: &Snapshot) {
    let labels =
        ["ui.joint_rules.limit", "ui.joint_rules.value", "ui.joint_rules.clause", "ui.joint_rules.edition", "ui.joint_rules.confidence"].map(tr);
    let rows = limit_rows(s);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER).size().x;
    let widths: Vec<[f32; 5]> = rows.iter().map(|r| r.each_ref().map(|c| width(c))).collect();
    // Value, clause, edition and confidence keep their widest text in full (the table scrolls
    // sideways when the window is narrower); the limit's name takes the rest, cut with the full
    // text on hover.
    let columns: Vec<ui_kit::Column> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let column = ui_kit::Column::new(l, if i == 0 { 3.0 } else { 1.0 } * 60.0).flex();
            let widest = widths.iter().filter_map(|w| w.get(i).copied()).fold(width(l), f32::max);
            if i == 0 { column } else { column.min_content_width(widest + Tokens::get().space_16) }
        })
        .collect();
    ui_kit::table_custom(ui, "fabrication_rules_limits", &columns, "", |ui, table| {
        table.headers(ui, |_, _| false);
        for (i, (cells, widths)) in rows.iter().zip(&widths).enumerate() {
            table.row(ui, &format!("limit_{i}"), false, |row| {
                for (cell, w) in cells.iter().zip(widths) {
                    row.cell(|ui| {
                        let cut = *w > ui.available_width();
                        let label = ui.label(cell);
                        if cut {
                            label.backing_on_hover_text(cell);
                        }
                    });
                }
            });
        }
    });
}

/// The name prompt of Copy and Rename, and Delete's confirmation, each a `ui_kit::Confirm`.
fn prompts(ctx: &egui::Context, m: &mut Manager, library: &mut Library) {
    if m.deleting {
        let name = m.company(library).map(|c| c.name.clone()).unwrap_or_default();
        let message = format("ui.joint_rules.delete_prompt", &[("name", &name)]);
        let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_fabrication_rules_delete"), "delete", tr!("ui.joint_rules.delete_title"))
            .tone(ui_kit::Tone::Danger)
            .actions(tr!("ui.joint_rules.delete"), tr!("ui.cancel"), None)
            .show(ctx, true, |ui| {
                ui.label(message);
            });
        if action == ui_kit::Action::Ok {
            m.delete(library);
        } else if closed || action == ui_kit::Action::Cancel {
            m.deleting = false;
        }
        return;
    }
    let Some(mut prompt) = m.prompt.take() else { return };
    let (key, name) = match &mut prompt {
        Prompt::Copy(name) => ("ui.joint_rules.copy", name),
        Prompt::Rename(name) => ("ui.joint_rules.rename", name),
    };
    let error = m.error.clone();
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_fabrication_rules_name"), "save", tr(key))
        .actions(tr(key), tr!("ui.cancel"), None)
        .show(ctx, true, |ui| {
            ui_kit::row(ui, tr!("ui.joint_rules.name"), |ui| ui_kit::focused_text_field(ui, name, ""));
            m.bound(name);
            if let Some(error) = &error {
                ui_kit::status_line(ui, error, StatusTone::Error);
            }
        });
    ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
    });
    if closed || action == ui_kit::Action::Cancel {
        (m.error, m.cut) = (None, false);
    } else if action == ui_kit::Action::Ok {
        m.error = m.answer(library, &prompt).err();
        if m.error.is_some() {
            m.prompt = Some(prompt);
        }
    } else {
        m.prompt = Some(prompt);
    }
}

/// Adds the company sets of file `path` to preferences (Ruling 4): a bad file is refused whole and
/// preferences stay as they were; a name preferences have already is skipped and named.
pub(crate) fn import(app: &mut SolveApp, path: &str) -> (String, bool) {
    let failed = |e: String| (format!("{}: {e}", tr!("ui.joint_rules.import_failed")), true);
    let bytes = match solidcraft_engine::io::vfs::read(path, joint_rule_file::MAX_FILE_BYTES) {
        Ok(bytes) => bytes,
        Err(e) => return failed(e.to_string()),
    };
    let sets = match joint_rule_file::read_file(&bytes) {
        Ok(sets) => sets,
        Err(e) => return failed(e),
    };
    let (added, skipped) = app.preferences.joint_rule_sets.import(sets);
    let mut message = format("ui.joint_rules.imported", &[("count", &added.to_string())]);
    if !skipped.is_empty() {
        message.push(' ');
        message.push_str(&format("ui.joint_rules.skipped", &[("names", &skipped.join(", "))]));
    }
    (message, false)
}

/// Writes every company set in preferences to file `path`.
pub(crate) fn export(app: &mut SolveApp, path: &str) -> (String, bool) {
    let sets = app.preferences.joint_rule_sets.sets();
    match solidcraft_engine::io::vfs::write(path, joint_rule_file::write_file(sets).as_bytes()) {
        Ok(()) => (format("ui.joint_rules.exported", &[("count", &sets.len().to_string())]), false),
        Err(e) => (format!("{}: {e}", tr!("ui.joint_rules.export_failed")), true),
    }
}
