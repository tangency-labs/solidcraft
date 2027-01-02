//! Edit Welds on several welds (#24180 W65): one form for the data `weld.edit` takes. A row shows what the welds
//! share; where they differ it says so and is blank. Only the rows the user changes reach the welds, all of
//! them in one undo step.
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::selection::SelInput;
use crate::tool_form::Field;
use serde_json::{Map, Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::weld::{POSITIONS, QUALITY_STANDARDS, WeldNdt, WeldSettings, WeldTreatment};
use solidcraft_ui_text::tr_by_id;

mod shape;

use shape::Shape;

pub(crate) const EDIT: &str = "weld.edit";

/// The welds named in the form: more would fill it.
const NAMED: usize = 12;

/// Low hydrogen is asked for, as its row keeps it.
const ASKED: &str = "yes";

/// What a row is about.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Of {
    Process,
    Quality,
    Position,
    Filler,
    Wps,
    Note,
    Preheat,
    Interpass,
    Pwht,
    Hydrogen,
    TestNote,
}

impl Of {
    const ALL: &[Self] = &[
        Self::Process,
        Self::Quality,
        Self::Position,
        Self::Filler,
        Self::Wps,
        Self::Note,
        Self::Preheat,
        Self::Interpass,
        Self::Pwht,
        Self::Hydrogen,
        Self::TestNote,
    ];

    /// It is one part of a field of `weld.edit`: see `Form::steps`.
    fn is_part(self) -> bool {
        matches!(self, Self::Preheat | Self::Interpass | Self::Pwht | Self::Hydrogen | Self::TestNote)
    }

    /// The row's id, for a whole field its name in `weld.edit`, and its label.
    fn named(self) -> (&'static str, &'static str) {
        match self {
            Self::Process => ("process", "ui.weld.several.process"),
            Self::Quality => ("quality", "ui.weld.several.quality"),
            Self::Position => ("position", "ui.weld.several.position"),
            Self::Filler => ("filler", "ui.weld.several.filler"),
            Self::Wps => ("wps", "ui.weld.several.wps"),
            Self::Note => ("tail_text", "ui.weld.several.note"),
            Self::Preheat => ("preheat", "ui.weld.data.preheat"),
            Self::Interpass => ("interpass", "ui.weld.library.interpass"),
            Self::Pwht => ("pwht", "ui.weld.data.pwht"),
            Self::Hydrogen => ("low_hydrogen", "ui.weld.data.low_hydrogen"),
            Self::TestNote => ("ndt", "ui.weld.several.test_note"),
        }
    }

    /// Its text on a weld; empty: not set.
    fn on(self, weld: &WeldSettings) -> String {
        let treatment = weld.treatment.as_ref();
        let text = match self {
            Self::Process => &weld.process,
            Self::Quality => &weld.quality,
            Self::Position => &weld.position,
            Self::Filler => &weld.filler,
            Self::Wps => &weld.wps,
            Self::Note => &weld.tail_text,
            Self::Preheat => return treatment.and_then(|t| t.preheat.clone()).unwrap_or_default(),
            Self::Interpass => return treatment.and_then(|t| t.interpass.clone()).unwrap_or_default(),
            Self::Pwht => return treatment.and_then(|t| t.pwht.clone()).unwrap_or_default(),
            Self::Hydrogen => return if treatment.is_some_and(|t| t.low_hydrogen) { ASKED.to_owned() } else { String::new() },
            Self::TestNote => return weld.ndt.as_ref().and_then(|ndt| ndt.note.clone()).unwrap_or_default(),
        };
        text.clone().unwrap_or_default()
    }
}

#[derive(Clone, Debug)]
struct Row {
    of: Of,
    /// What all the welds have; none where they differ.
    shared: Option<String>,
    /// What stands in the row; none: they differ, and nobody changed it.
    now: Option<String>,
}

impl Row {
    /// What the welds are to have instead; none where the row was left as it was.
    fn changed(&self) -> Option<&str> {
        self.now.as_deref().filter(|_| self.now != self.shared).map(str::trim)
    }

    /// A list of `values`, each with its name; "Not set" in it where `none` may be chosen.
    fn choice(&mut self, host: &mut impl ToolBody, values: Vec<(String, String)>, none: bool) {
        let mut listed: Vec<(Option<String>, String)> = Vec::new();
        if self.shared.is_none() {
            listed.push((None, tr!("ui.weld.several.differs").to_owned()));
        }
        if none {
            listed.push((Some(String::new()), tr!("ui.weld.several.not_set").to_owned()));
        }
        listed.extend(values.into_iter().map(|(value, name)| (Some(value), name)));
        // (a value of the welds' own, such as a variant of a process, stays in the list)
        if let Some(own) = &self.shared
            && !listed.iter().any(|(value, _)| value.as_ref() == Some(own))
        {
            listed.push((Some(own.clone()), own.clone()));
        }
        let names: Vec<&str> = listed.iter().map(|(_, name)| name.as_str()).collect();
        let before = listed.iter().position(|(value, _)| *value == self.now).unwrap_or(0);
        let mut selected = before;
        let (id, label) = self.of.named();
        host.show([Field::choice(id, tr_by_id(label), &mut selected, &names)]);
        if selected != before
            && let Some((value, _)) = listed.get(selected)
        {
            self.now.clone_from(value);
        }
    }

    fn text(&mut self, host: &mut impl ToolBody) -> bool {
        let mut text = self.now.clone().unwrap_or_default();
        let before = text.clone();
        // (blank because they differ, or because it was emptied here, which takes it off every weld)
        let blank = match (&self.shared, &self.now) {
            (_, None) => tr!("ui.weld.several.differs"),
            (Some(shared), _) if shared.is_empty() => "",
            _ => tr!("ui.weld.several.not_set"),
        };
        let (id, label) = self.of.named();
        let enter = host.show([Field::text(id, tr_by_id(label), &mut text, blank)]);
        if text != before {
            self.now = Some(text);
        }
        enter
    }
}

/// The welds too large for their joints: each one's identity and line, and whether they are to take the sizes that fit.
#[derive(Clone, Debug, Default)]
struct Fit {
    welds: Vec<(u64, String)>,
    on: bool,
}

impl Fit {
    /// Read from what the builder told of the beads there are: nothing is built for it.
    fn read(session: &Session, ids: &[u64]) -> Self {
        let mut welds = Vec::new();
        for weld in session.doc.welds.iter().filter(|w| ids.contains(&w.id)) {
            let Some(at) = session.weld_at_fits(weld.id) else { continue };
            let was = [Some(&weld.settings.size), weld.settings.other_side.as_ref().map(|other| &other.size)];
            let now = [Some(&at.size), at.other_side.as_ref().map(|other| &other.size)];
            let (mut fits, mut asked) = (Vec::new(), Vec::new());
            for (was, now) in was.into_iter().zip(now).filter_map(|(was, now)| was.zip(now)) {
                for (key, now) in now {
                    if let Some(was) = was.get(key).filter(|was| *was > now) {
                        fits.push(session.weld_text(&format!("{key} {now:.2} mm")));
                        asked.push(session.weld_text(&format!("{key} {was:.2} mm")));
                    }
                }
            }
            let line = tr!("ui.weld.several.fit_line", weld = &weld.name(), fits = &fits.join(", "), asked = &asked.join(", "));
            welds.push((weld.id, line));
        }
        Self { welds, on: false }
    }

    fn rows(&mut self, host: &mut impl ToolBody) {
        if self.welds.is_empty() {
            return;
        }
        host.show([Field::hint("fit_which", tr!("ui.weld.several.fit_which"))]);
        let more = self.welds.len().saturating_sub(NAMED);
        for (k, (_, line)) in self.welds.iter().take(NAMED).enumerate() {
            let id = format!("fit_{k}");
            if more > 0 && k + 1 == NAMED {
                host.show([Field::hint(&id, &tr!("ui.weld.several.more", names = line, count = &more.to_string()))]);
            } else {
                host.show([Field::hint(&id, line)]);
            }
        }
        host.show([Field::toggle("fit", tr!("ui.weld.several.fit"), &mut self.on)]);
    }
}

#[derive(Clone, Debug)]
pub struct Form {
    ids: Vec<u64>,
    fit: Fit,
    shape: Shape,
    /// The welds by name.
    named: String,
    /// The processes every one of them can be made with.
    processes: Vec<(&'static str, &'static str)>,
    rows: Vec<Row>,
    /// One of them has a consumable, or low hydrogen asked for: else that row is not shown.
    hydrogen: bool,
}

impl Form {
    fn new(doc: &Document, ids: &[u64]) -> Option<Self> {
        let welds: Vec<_> = doc.welds.iter().filter(|w| ids.contains(&w.id)).collect();
        let (first, rest) = welds.split_first()?;
        let mut processes = crate::weld_panel::processes_of(&first.settings.weld_type);
        for weld in rest {
            let own = crate::weld_panel::processes_of(&weld.settings.weld_type);
            processes.retain(|process| own.contains(process));
        }
        let row = |of: Of| {
            let text = of.on(&first.settings);
            let shared = rest.iter().all(|w| of.on(&w.settings) == text).then_some(text);
            Row { of, now: shared.clone(), shared }
        };
        let hydrogen = welds.iter().any(|w| {
            let process = w.settings.process.as_deref().unwrap_or_default();
            crate::weld_panel::WeldPanelState::has_consumable(process) || !Of::Hydrogen.on(&w.settings).is_empty()
        });
        let names = welds.iter().take(NAMED).map(|w| w.name()).collect::<Vec<_>>().join(", ");
        let more = welds.len().saturating_sub(NAMED);
        let named = if more > 0 { tr!("ui.weld.several.more", names = &names, count = &more.to_string()) } else { names };
        Some(Self {
            ids: welds.iter().map(|w| w.id).collect(),
            shape: Shape::read(doc, &welds),
            fit: Fit::default(),
            named,
            processes,
            rows: Of::ALL.iter().copied().map(row).collect(),
            hydrogen,
        })
    }

    fn changed(&self, of: Of) -> Option<&str> {
        self.rows.iter().find(|row| row.of == of).and_then(Row::changed)
    }

    /// One `weld.edit` for each value `made` gives `field` on the welds: a field of several parts keeps, on
    /// each weld, the parts nobody changed. None takes it off.
    fn each(&self, doc: &Document, field: &str, made: impl Fn(&WeldSettings) -> Option<Value>) -> Vec<(&'static str, Value)> {
        let mut asked: Vec<(Value, Vec<u64>)> = Vec::new();
        for weld in doc.welds.iter().filter(|w| self.ids.contains(&w.id)) {
            let value = made(&weld.settings).unwrap_or(Value::Null);
            match asked.iter_mut().find(|(own, _)| *own == value) {
                Some((_, ids)) => ids.push(weld.id),
                None => asked.push((value, vec![weld.id])),
            }
        }
        asked.into_iter().map(|(value, ids)| (EDIT, json!({"ids": ids, "set": {field: value}}))).collect()
    }

    /// What OK runs; nothing where nothing was changed. A weld deleted since the form was opened is left out.
    fn steps(&self, doc: &Document) -> Vec<(&'static str, Value)> {
        // (a null takes the field off)
        let set: Map<String, Value> = self
            .rows
            .iter()
            .filter(|row| !row.of.is_part())
            .filter_map(|row| {
                let text = row.changed()?;
                Some((row.of.named().0.to_owned(), json!((!text.is_empty()).then_some(text))))
            })
            .collect();
        let mut steps = Vec::new();
        let there: Vec<u64> = doc.welds.iter().map(|w| w.id).filter(|id| self.ids.contains(id)).collect();
        // (first: the sizes are read from the beads as they are, before anything else is changed)
        let fit: Vec<u64> = self.fit.welds.iter().map(|(id, _)| *id).filter(|id| self.fit.on && there.contains(id)).collect();
        if !fit.is_empty() {
            steps.push((EDIT, json!({"ids": fit, "fit": true})));
        }
        if !set.is_empty() && !there.is_empty() {
            steps.push((EDIT, json!({"ids": there, "set": set})));
        }
        let shape = self.shape.set(doc);
        if !shape.is_empty() && !there.is_empty() {
            steps.push((EDIT, json!({"ids": there, "set": shape})));
        }
        let (preheat, interpass, pwht, hydrogen) =
            (self.changed(Of::Preheat), self.changed(Of::Interpass), self.changed(Of::Pwht), self.changed(Of::Hydrogen));
        if preheat.is_some() || interpass.is_some() || pwht.is_some() || hydrogen.is_some() {
            steps.extend(self.each(doc, "treatment", |weld| {
                let mut treatment = weld.treatment.clone().unwrap_or_default();
                for (own, new) in [(&mut treatment.preheat, preheat), (&mut treatment.interpass, interpass), (&mut treatment.pwht, pwht)] {
                    if let Some(text) = new {
                        *own = (!text.is_empty()).then(|| text.to_owned());
                    }
                }
                treatment.low_hydrogen = hydrogen.map_or(treatment.low_hydrogen, |text| text == ASKED);
                (treatment != WeldTreatment::default()).then(|| json!(treatment))
            }));
        }
        if let Some(note) = self.changed(Of::TestNote) {
            steps.extend(self.each(doc, "ndt", |weld| {
                let ndt = WeldNdt { note: (!note.is_empty()).then(|| note.to_owned()), ..weld.ndt.clone().unwrap_or_default() };
                (ndt != WeldNdt::default()).then(|| json!(ndt))
            }));
        }
        steps
    }
}

/// Opens the form on welds `ids`.
pub(crate) fn edit(app: &mut SolveApp, ids: Vec<u64>) {
    let Some(&last) = ids.last() else { return };
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    crate::browser::set_picked_welds(app, ids, last);
    app.dialog = Dialog::for_command(app, EDIT);
}

/// The form `id` opens: on the welds picked, none without one.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != EDIT {
        return None;
    }
    let mut form = Form::new(&app.session.doc, &crate::browser::selected_welds(app))?;
    form.fit = Fit::read(&app.session, &form.ids);
    Some((Kind::WeldsEdit(Box::new(form)), Vec::new()))
}

pub fn commands(app: &SolveApp, form: &Form) -> Vec<(String, Value)> {
    form.steps(&app.session.doc).into_iter().map(|(id, params)| (id.to_owned(), params)).collect()
}

pub fn run(app: &mut SolveApp, form: &Form) -> Result<(), String> {
    let steps = form.steps(&app.session.doc);
    app.run_as_one(&steps)
}

pub fn rows(host: &mut impl ToolBody, form: &mut Form) -> bool {
    host.show([Field::hint("welds", &tr!("ui.weld.several.which", names = &form.named))]);
    form.fit.rows(host);
    let mut enter = form.shape.rows(host);
    for row in &mut form.rows {
        match row.of {
            Of::Process => {
                // (no row where no process is common to all the types)
                if !form.processes.is_empty() {
                    let values = form.processes.iter().map(|(number, name)| ((*number).to_owned(), (*name).to_owned())).collect();
                    let none = row.shared.as_deref() == Some("");
                    row.choice(host, values, none);
                }
            }
            Of::Quality => {
                let levels = QUALITY_STANDARDS.iter().flat_map(|standard| ["B", "C", "D"].map(|level| format!("{standard}-{level}")));
                row.choice(host, levels.map(|level| (level.clone(), level)).collect(), true);
            }
            Of::Position => row.choice(host, POSITIONS.iter().map(|name| ((*name).to_owned(), (*name).to_owned())).collect(), true),
            Of::Hydrogen if !form.hydrogen => {}
            Of::Hydrogen => row.choice(host, vec![(ASKED.to_owned(), tr!("ui.weld.data.asked").to_owned())], true),
            _ => enter |= row.text(host),
        }
    }
    // (a row typed in and emptied again is a change: said before OK)
    let emptied: Vec<&str> =
        form.rows.iter().filter(|row| row.shared.as_deref() != Some("") && row.changed() == Some("")).map(|row| tr_by_id(row.of.named().1)).collect();
    if !emptied.is_empty() {
        host.show([Field::warning("emptied", &tr!("ui.weld.several.emptied", names = &emptied.join(", ")))]);
    }
    if form.rows.iter().any(|row| row.shared.is_none()) {
        host.show([Field::hint("differs", tr!("ui.weld.several.hint"))]);
    }
    enter
}

#[cfg(test)]
#[path = "dialogs_weld_several_tests.rs"]
mod tests;
