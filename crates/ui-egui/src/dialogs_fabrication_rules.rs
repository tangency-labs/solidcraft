//! The Fabrication Rules window (#21885, spec §7.6), opened by Manage… in the Joint Plate dialog's
//! Rules section: every rule set's limits with their clauses, editions and confidence, and the
//! company sets in preferences, which it copies from a built-in set (Ruling 3), edits, renames,
//! deletes, imports and exports. UI only (Ruling 5): a plate stores the set it was made with, so
//! nothing here changes a plate. A rule set is a fabrication aid, not a design check.
use crate::{
    SolveApp,
    dialogs::tool_body::{ToolBody, desktop_fields},
    joint_rule_sets::Library,
    tool_form::{Accessory, Control, Field},
    ui_kit,
};
use solidcraft_engine::doc::{
    frame::short,
    joint_rule_file,
    joint_rules::{self, Basis, Company, Confidence, Limit, MAX_THICKNESSES, Set, Snapshot},
};
use solidcraft_ui_intent::form::{ResultGroup, ResultList, ResultRow};
use solidcraft_ui_text::{format, tr};

/// The built-in sets in the set pickers' order (this window's and the Joint Plate dialog's), with
/// their names' message ids.
pub(crate) const BUILT_IN: [(Set, &str); 5] = [
    (Set::None, "ui.joint_plate.set_none"),
    (Set::Eurocode, "ui.joint_plate.set_eurocode"),
    (Set::Aisc, "ui.joint_plate.set_aisc"),
    (Set::As, "ui.joint_plate.set_as"),
    (Set::Timber, "ui.joint_plate.set_timber"),
];

/// The bolts base set `set` takes, as a company set lists them: Timber's wood screws, then its bolts.
fn base_bolts(set: Set) -> Vec<String> {
    let Some(s) = joint_rules::snapshot(set) else { return Vec::new() };
    s.timber.iter().flat_map(|t| &t.screws).chain(&s.bolts).map(|b| b.name.clone()).collect()
}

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
    /// One per bolt of the base set ([`base_bolts`]).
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
            bolts: base_bolts(c.base).iter().map(|n| c.bolts.contains(n)).collect(),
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
            bolts: base_bolts(base.base).into_iter().zip(&self.bolts).filter(|(_, on)| **on).map(|(n, _)| n).collect(),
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

    /// Copies the shown set into a new company set named `name` and shows it: a built-in set with
    /// factors of 1 and no restrictions, or a company set as it is stored. None has nothing to copy.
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

/// The table's rows: each limit's label, its value as shown, and the limit. A limit the set doesn't
/// have has no row. Eurocode's holes show as the clearances of M12, M16 and M27 (EN 1090-2 Table
/// 11's three ranges); the other sets' as each bolt's hole, the bolts a company set allows. A
/// factor shows to 0.01 (ruling 3: AISC's 2⅔ as 2.67), with a company set's factor alongside; a
/// hole to 0.0001 mm (13/16 in = 20.6375). Timber lists its wood screws' holes, then its bolts',
/// then its own limits ([`timber_limits`]).
fn limits(s: &Snapshot) -> Vec<(String, String, Limit)> {
    let edge = s.company.as_ref().map(|c| c.edge_factor);
    let pitch = s.company.as_ref().map(|c| c.pitch_factor);
    let factor = |l: &Limit, f: Option<f64>| value_text((l.value * 100.0).round() / 100.0, f);
    let mut rows: Vec<(String, String, Limit)> = Vec::new();
    for b in s.timber.iter().flat_map(|t| &t.screws).filter(|b| s.bolt_allowed(&b.name)) {
        rows.push((format("ui.joint_rules.screw_hole", &[("screw", &b.name)]), short(b.hole.value), b.hole.clone()));
    }
    if s.set == Set::Eurocode {
        let clearance = |name: &str| s.bolt(name).map(|b| Limit { value: b.hole.value - b.d, ..b.hole.clone() });
        for (key, name) in
            [("ui.joint_rules.clearance_small", "M12"), ("ui.joint_rules.clearance_medium", "M16"), ("ui.joint_rules.clearance_large", "M27")]
        {
            rows.extend(clearance(name).map(|l| (tr(key).to_string(), factor(&l, None), l)));
        }
    } else {
        for b in s.bolts.iter().filter(|b| s.bolt_allowed(&b.name)) {
            rows.push((format("ui.joint_rules.hole", &[("bolt", &b.name)]), short(b.hole.value), b.hole.clone()));
            // A tabulated least edge distance (AISC Table J3.4M or J3.4), the rule its bolt is held to.
            let tabulated = |e: &Limit| value_text((e.value * 1e4).round() / 1e4, edge);
            rows.extend(b.edge.iter().map(|e| (format("ui.joint_rules.edge_bolt", &[("bolt", &b.name)]), tabulated(e), e.clone())));
        }
    }
    // The labels name Eurocode's basis, d₀; AISC's and AS's factors multiply the bolt's d.
    let label = |key: &str| if s.basis == Basis::D { tr(key).replace("d₀", "d") } else { tr(key).to_string() };
    let cut = |i: usize| s.edge_min_cut.as_ref().and_then(|c| c.get(i).cloned());
    let weathering = |i: usize| s.pitch_max_weathering.as_ref().and_then(|c| c.get(i).cloned());
    // The plain edge factor is AS's for sheared edges, and AISC's only for bolts past its table.
    let edge_min = if s.edge_min_cut.is_some() {
        "ui.joint_rules.edge_min_sheared"
    } else if s.bolts.iter().any(|b| b.edge.is_some()) {
        "ui.joint_rules.edge_min_beyond"
    } else {
        "ui.joint_rules.edge_min"
    };
    let limits = [
        (edge_min, s.edge_min.clone(), edge),
        ("ui.joint_rules.edge_min_machine", cut(1), edge),
        ("ui.joint_rules.edge_min_rolled", cut(2), edge),
        ("ui.joint_rules.end_min", s.end_min.clone(), edge),
        ("ui.joint_rules.pitch_min", s.pitch_min.clone(), pitch),
        ("ui.joint_rules.gauge_min", s.gauge_min.clone(), pitch),
        ("ui.joint_rules.stagger_gauge", s.stagger_gauge.clone(), pitch),
        ("ui.joint_rules.stagger_pair", s.stagger_pair.clone(), pitch),
        ("ui.joint_rules.pitch_max_factor", s.pitch_max_factor.clone(), None),
        ("ui.joint_rules.pitch_max_cap", s.pitch_max_cap.clone(), None),
        ("ui.joint_rules.pitch_max_weathering_factor", weathering(0), None),
        ("ui.joint_rules.pitch_max_weathering_cap", weathering(1), None),
        ("ui.joint_rules.edge_max_factor", s.edge_max_factor.clone(), None),
        ("ui.joint_rules.edge_max_add", s.edge_max_add.clone(), None),
        ("ui.joint_rules.edge_max_cap", s.edge_max_cap.clone(), None),
        ("ui.joint_rules.punch", s.punch.clone(), None),
    ];
    rows.extend(limits.into_iter().filter_map(|(key, l, f)| l.map(|l| (label(key), factor(&l, f), l))));
    if let Some(t) = &s.timber {
        let scale = |f: Option<bool>| match f {
            Some(true) => edge,
            Some(false) => pitch,
            None => None,
        };
        rows.extend(timber_limits(t).into_iter().map(|(label, l, f)| (label, factor(&l, scale(f)), l)));
    }
    rows
}

/// The Timber set's own rows: each rule family's spacings (the nail rules', then the bolt rules'),
/// the plate factors on the nail rules, the plywood plate's edges and the pilot. Each with whether
/// a company set's edge factor scales it (true), its pitch factor (false), or neither (none).
fn timber_limits(t: &joint_rules::Timber) -> Vec<(String, Limit, Option<bool>)> {
    let mut rows = vec![(tr!("ui.joint_rules.nail_max_d").to_string(), t.nail_max_d.clone(), None)];
    for (rules, f) in [("ui.joint_rules.nail_rules", &t.nail), ("ui.joint_rules.bolt_rules", &t.bolt)] {
        let named = |key: &str| format(key, &[("rules", tr(rules))]);
        rows.extend([
            (named("ui.joint_rules.timber_a1"), f.a1.clone(), Some(false)),
            (named("ui.joint_rules.timber_a2"), f.a2.clone(), Some(false)),
            (named("ui.joint_rules.timber_end_loaded"), f.end_loaded.clone(), Some(true)),
            (named("ui.joint_rules.timber_end_unloaded"), f.end_unloaded.clone(), Some(true)),
            (named("ui.joint_rules.timber_side"), f.side.clone(), Some(true)),
            (named("ui.joint_rules.timber_a2_through"), f.a2_through.clone(), Some(false)),
            (named("ui.joint_rules.timber_side_through_small"), f.side_through[0].clone(), Some(true)),
            (named("ui.joint_rules.timber_side_through"), f.side_through[1].clone(), Some(true)),
        ]);
    }
    rows.extend([
        (tr!("ui.joint_rules.bolt_end_floor").to_string(), t.bolt_end_floor.clone(), Some(true)),
        (tr!("ui.joint_rules.steel_plate_factor").to_string(), t.steel_plate.clone(), None),
        (tr!("ui.joint_rules.plywood_plate_factor").to_string(), t.plywood_plate.clone(), None),
        (tr!("ui.joint_rules.plywood_edge_loaded").to_string(), t.plywood_edge_loaded.clone(), Some(true)),
        (tr!("ui.joint_rules.plywood_edge_unloaded").to_string(), t.plywood_edge_unloaded.clone(), Some(true)),
        (tr!("ui.joint_rules.pilot").to_string(), t.pilot.clone(), None),
    ]);
    rows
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
        .into_iter()
        .map(|(label, value, l)| {
            let confidence = match l.confidence {
                Confidence::Checked => "ui.joint_plate.checked",
                Confidence::Unconfirmed => "ui.joint_plate.unconfirmed",
            };
            [label, value, l.clause, l.edition, tr(confidence).to_string()]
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
        ui.add_enabled_ui(!modal, |ui| desktop_fields(ui, |host| body(host, &mut m, library)));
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

fn body(host: &mut impl ToolBody, m: &mut Manager, library: &mut Library) {
    let mut names: Vec<String> = BUILT_IN.iter().map(|(_, key)| tr(*key).to_string()).collect();
    names.extend(library.sets().iter().map(|c| c.name.clone()));
    let was = match &m.shown {
        Shown::Builtin(set) => BUILT_IN.iter().position(|b| b.0 == *set).unwrap_or(1),
        Shown::Company(name) => library.sets().iter().position(|c| &c.name == name).map_or(1, |i| i + BUILT_IN.len()),
    };
    let mut pick = was;
    let shown: Vec<&str> = names.iter().map(String::as_str).collect();
    host.show([Field::choice("fabrication_rules_set", tr!("ui.joint_plate.rule_set"), &mut pick, &shown)]);
    if pick != was {
        let set = match pick.checked_sub(BUILT_IN.len()) {
            None => BUILT_IN.get(pick).map_or_else(Shown::default, |b| Shown::Builtin(b.0)),
            Some(i) => library.sets().get(i).map_or_else(Shown::default, |c| Shown::Company(c.name.clone())),
        };
        m.select(library, set);
    }
    let bolts = m.company(library).map(|c| base_bolts(c.base)).unwrap_or_default();
    if let Some(draft) = &mut m.draft {
        let mut fields = vec![
            Field::text("edge_factor", tr!("ui.joint_rules.edge_factor"), &mut draft.edge_factor, "1.0"),
            Field::text("pitch_factor", tr!("ui.joint_rules.pitch_factor"), &mut draft.pitch_factor, "1.0"),
        ];
        // The bolts, five to a row.
        let mut boxes: Vec<(&str, &mut bool)> = bolts.iter().map(String::as_str).zip(draft.bolts.iter_mut()).collect();
        let ids: Vec<String> = (0..boxes.len().div_ceil(5)).map(|i| format!("bolts:{i}")).collect();
        for (i, id) in ids.iter().enumerate() {
            let label = if i == 0 { tr!("ui.joint_rules.bolts") } else { "" };
            let items = boxes.drain(..boxes.len().min(5)).collect();
            fields.push(Field::accessory(id, Accessory::CheckRow { label, items }));
        }
        fields.extend([
            Field::status("bolts_hint", tr!("ui.joint_rules.bolts_hint")),
            Field::text("thicknesses", tr!("ui.joint_rules.thicknesses"), &mut draft.thicknesses, tr!("ui.joint_rules.thicknesses_hint")),
            Field::toggle("punching", tr!("ui.joint_rules.punching"), &mut draft.punching),
        ]);
        host.show(fields);
    }
    let company = m.company_shown();
    let modified = m.modified(library);
    let (mut save, mut copy, mut rename, mut delete, mut import, mut export) = (false, false, false, false, false, false);
    let mut buttons = Vec::new();
    if company {
        buttons.push(("dialog:fabrication_rules:save", tr!("ui.joint_rules.save"), modified, &mut save));
    }
    buttons.extend([
        ("dialog:fabrication_rules:copy", tr!("ui.joint_rules.copy"), m.shown != Shown::Builtin(Set::None), &mut copy),
        ("dialog:fabrication_rules:rename", tr!("ui.joint_rules.rename"), company, &mut rename),
        ("dialog:fabrication_rules:delete", tr!("ui.joint_rules.delete"), company, &mut delete),
        ("dialog:fabrication_rules:import", tr!("ui.joint_rules.import"), true, &mut import),
        ("dialog:fabrication_rules:export", tr!("ui.joint_rules.export"), !library.sets().is_empty(), &mut export),
    ]);
    host.show([Field::control("fabrication_rules_actions", Control::Actions { buttons })]);
    if save {
        let _ = m.save(library);
    }
    if copy {
        let name = match &m.shown {
            Shown::Company(name) => format("ui.joint_rules.copy_name", &[("name", name)]),
            Shown::Builtin(_) => String::new(),
        };
        m.prompt = Some(Prompt::Copy(name));
        (m.error, m.cut) = (None, false);
    }
    if rename {
        m.prompt = Some(Prompt::Rename(m.company(library).map(|c| c.name.clone()).unwrap_or_default()));
        (m.error, m.cut) = (None, false);
    }
    if delete {
        m.ask_delete();
    }
    if import {
        m.request = Some(Request::Import);
    }
    if export {
        m.request = Some(Request::Export);
    }
    if m.prompt.is_none()
        && let Some(error) = &m.error
    {
        host.show([Field::error_status("fabrication_rules_error", error)]);
    }
    // The limits last: the window's body scrolls, and the fields and actions above stay in reach.
    match m.snapshot(library) {
        None => {
            host.show([Field::status("none_note", tr!("ui.joint_rules.none_note"))]);
        }
        Some(s) => {
            if !m.company_shown() {
                host.show([Field::status("built_in_note", tr!("ui.joint_rules.built_in_note"))]);
            }
            if s.draft {
                host.show([Field::warning("draft_note", &format("ui.joint_rules.draft_note", &[("edition", &s.edition)]))]);
            }
            table(host, &s);
        }
    }
}

/// The limits, grouped by the edition they come from and whether they were checked against it: each
/// with its value and clause.
fn table(host: &mut impl ToolBody, s: &Snapshot) {
    let mut groups: Vec<ResultGroup> = Vec::new();
    for [label, value, clause, edition, confidence] in limit_rows(s) {
        let source = [edition, confidence].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
        let value = [value, clause].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
        let row = ResultRow { label, help: value.clone(), value, ..Default::default() };
        match groups.iter_mut().find(|g| g.key == source) {
            Some(group) => group.rows.push(row),
            None => groups.push(ResultGroup { key: source.clone(), label: source, rows: vec![row], ..Default::default() }),
        }
    }
    let columns = [tr!("ui.joint_rules.limit"), tr!("ui.joint_rules.value")];
    host.show([Field::control(
        "fabrication_rules_limits",
        Control::Results(ResultList { id: "fabrication_rules_limits", columns, groups, ..Default::default() }),
    )]);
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
                desktop_fields(ui, |host| host.show([Field::status("message", &message)]));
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
            desktop_fields(ui, |host| {
                let label = tr!("ui.joint_rules.name");
                host.show([Field::accessory("name", Accessory::InitialFocus { label, text: name, expression: false })]);
                m.bound(name);
                if let Some(error) = &error {
                    host.show([Field::error_status("error", error)]);
                }
            });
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
