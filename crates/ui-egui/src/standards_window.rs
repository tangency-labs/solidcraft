//! The Standards window (#40774): what `document.standards` says about the design, for people.
//! What doesn't match comes first, then the design's own standards, then each drawing's, then what is
//! offered first for new parts, each with where it comes from under it. It only shows them: a value
//! is a link to the place it is set at ([`place`]), and a drawing's button opens the drawing.
//! `ui.start` of `document.standards` (its row under Document Settings) opens it;
//! `engine.execute` still only returns the JSON. The window follows edits, undo and a switch to
//! another design. A drawing's view of another configuration has the design built in it to say what
//! it draws, which can take long, so each reading runs on a copy beside the window.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use serde_json::{Value, json};
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::doc::{Document, ids};
use solidcraft_engine::occurrences::DesignHidden;
use solidcraft_engine::schema::standards::{StandardArea, StandardFinding, StandardFindingKind, StandardInUse, StandardSource, StandardsResult};

use crate::ui_kit;
use crate::{SolveApp, documents};

/// With more drawings than this, only the ones with a finding start unfolded.
const OPEN_DRAWINGS: usize = 3;

/// The open window: the last `document.standards` result, or why there is none.
#[derive(Default)]
pub struct StandardsWindow {
    /// What the result was read from.
    read: Option<State>,
    /// The design as the result was read from it. What the window says about the list is from here, so
    /// that the two match while a design changed since is read.
    design: Arc<Document>,
    /// `None` until the design's first reading ends.
    pub result: Option<Result<StandardsResult, String>>,
    reading: Option<Reading>,
}

/// A reading that runs beside the window. The last result stays shown until it ends, and a design
/// changed meanwhile is read again then: one runs at a time.
struct Reading {
    of: State,
    design: Arc<Document>,
    /// Since when (ms).
    started: f64,
    reply: Receiver<Result<Value, String>>,
    progress: Arc<Progress>,
}

impl Drop for Reading {
    /// The window closed or another design is shown: building a configuration stops at its next
    /// feature.
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// The design, its revision and what the browser hides, which a drawing's view may leave out too.
type State = (u64, u64, Arc<DesignHidden>);

fn state(app: &SolveApp) -> State {
    (app.session.uid, app.session.revision, app.session.design_hidden())
}

impl StandardsWindow {
    fn ended(&mut self, of: State, design: Arc<Document>, reply: Result<Value, String>) {
        self.reading = None;
        self.read = Some(of);
        self.design = design;
        self.result = Some(reply.and_then(|reply| serde_json::from_value(reply).map_err(|e| e.to_string())));
    }

    /// Read the design as it is now: beside the window, or here in an app without workers. Only a
    /// window with nothing to show waits for the reply, as long as the app waits for any.
    fn start(&mut self, app: &mut SolveApp) {
        const STANDARDS: &str = "document.standards";
        let (of, design) = (state(app), app.session.doc.clone());
        let progress = Arc::new(Progress::default());
        if let Some(wait) = app.apply_off_thread
            && let Some(reply) = crate::design_properties::measure_beside(app.session.scratch(), STANDARDS, &json!({}), progress.clone(), || ())
        {
            let wait = if self.result.is_none() { wait } else { Duration::ZERO };
            match crate::deferred::reply_within(&reply, wait) {
                Some(reply) => self.ended(of, design, reply),
                None => self.reading = Some(Reading { of, design, started: crate::now_ms(), reply, progress }),
            }
            return;
        }
        let reply = app.session.execute(STANDARDS, &json!({})).map_err(|e| e.to_string());
        self.ended(of, design, reply);
    }

    /// Take a reading that ended, and start the next when the design is no longer as it was read.
    fn follow(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        let shown = self.reading.as_ref().map(|r| &r.of).or(self.read.as_ref());
        if shown.is_some_and(|(design, ..)| *design != app.session.uid) {
            *self = StandardsWindow::default();
        }
        if let Some(reading) = &self.reading {
            let reply = match reading.reply.try_recv() {
                Err(TryRecvError::Empty) => return ctx.request_repaint_after(Duration::from_millis(100)),
                Err(TryRecvError::Disconnected) => Err(tr!("ui.standards.stopped").to_string()),
                Ok(reply) => reply,
            };
            let (of, design) = (reading.of.clone(), reading.design.clone());
            self.ended(of, design, reply);
        }
        // A drag changes the design with each frame, and none of its standards: read when it ends.
        if self.read.as_ref() != Some(&state(app)) && !app.session.live_drag_open() {
            self.start(app);
            ctx.request_repaint();
        }
    }

    /// Whether to say that a reading runs: with nothing to show yet, or once it takes longer than
    /// the app waits for a reply, so that a quick one doesn't flash by.
    fn says_reading(&self, app: &SolveApp) -> bool {
        let wait = app.apply_off_thread.unwrap_or_default().as_secs_f64() * 1000.0;
        self.reading.as_ref().is_some_and(|r| self.result.is_none() || crate::now_ms() - r.started >= wait)
    }
}

/// Open the window on the design.
pub fn open(app: &mut SolveApp) {
    let mut w = StandardsWindow::default();
    w.start(app);
    app.standards_window = Some(w);
}

/// A standard as the window names it: its edition with the weld symbols' system, or its word when
/// it has no edition, as for a number style of the shop's own.
fn name(value: &str, edition: Option<&str>) -> String {
    match (value, edition) {
        ("first", _) => tr!("ui.first_angle").into(),
        ("third", _) => tr!("ui.third_angle").into(),
        ("iso2553_2019_a", Some(edition)) => format!("{edition} A"),
        ("iso2553_2019_b", Some(edition)) => format!("{edition} B"),
        (_, Some(edition)) => edition.into(),
        (_, None) => value.into(),
    }
}

/// The name of the standard `value`, which a finding gives by its word only: as its row of `area`
/// has it, on `drawing` for a drawing's. Two drawings can save number styles of one name that follow
/// different editions, so the word alone doesn't say which.
fn listed(all: &[StandardInUse], area: StandardArea, drawing: Option<&str>, value: &str) -> String {
    let row = all.iter().find(|s| s.area == area && s.drawing.as_deref() == drawing && s.value.as_deref() == Some(value));
    name(value, row.and_then(|s| s.edition.as_deref()))
}

fn area(area: StandardArea) -> &'static str {
    match area {
        StandardArea::ModelTolerances | StandardArea::DrawingTolerances => tr!("ui.standards.tolerances"),
        StandardArea::WeldSymbols | StandardArea::DrawingWeldSymbols => tr!("ui.standards.weld_symbols"),
        StandardArea::WeldLimits => tr!("ui.standards.weld_limits"),
        StandardArea::DrawingNumbers => tr!("ui.standards.numbers"),
        StandardArea::DrawingProjection => tr!("ui.drawing_settings.projection"),
        StandardArea::NewFasteners => tr!("ui.standards.fasteners"),
        StandardArea::NewThreads => tr!("ui.standards.threads_holes"),
        StandardArea::NewSheetThickness => tr!("ui.standards.sheet_thickness"),
    }
}

/// Whether `area` is about what is offered first for new parts, not about how the design is read.
fn for_new_parts(area: StandardArea) -> bool {
    matches!(area, StandardArea::NewFasteners | StandardArea::NewThreads | StandardArea::NewSheetThickness)
}

/// What the row of `standard` shows as its value.
fn shown(standard: &StandardInUse) -> String {
    let value = match (&standard.value, standard.source) {
        (Some(value), _) => value.as_str(),
        (None, StandardSource::Preference) => return tr!("ui.standards.none").into(),
        (None, _) => return tr!("ui.standards.unreadable").into(),
    };
    match standard.area {
        StandardArea::NewFasteners if value == "inch" => tr!("parts.system.inch").into(),
        StandardArea::NewFasteners => tr!("parts.system.metric").into(),
        StandardArea::NewThreads => {
            let series = serde_json::from_value(json!(value)).map(crate::dialogs_thread::series_label);
            series.map_or_else(|_| value.into(), |label| solidcraft_ui_text::tr_by_id(label).into())
        }
        StandardArea::NewSheetThickness => {
            let thickness = crate::dialogs::shown_expr(value, solidcraft_engine::doc::expr::Kind::Length);
            standard.rule.as_ref().map_or_else(|| thickness.clone(), |rule| format!("{thickness}, {rule}"))
        }
        _ => name(value, standard.edition.as_deref()),
    }
}

/// Where a value is set today.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// The design's units, as their row in the Browser opens them.
    Units,
    /// Preferences, at the standard new welds take.
    WeldPreference,
    /// The Weld panel of a weld.
    Weld(u64),
    /// The model's GD&T tool, which has the Standard of a component.
    ModelStandard(u64),
    SheetRules,
    /// A drawing's GD&T tool, which has the Standard of the drawing.
    DrawingStandard(u64),
    /// Sheet Settings on the first sheet of a drawing.
    Paper(u64),
    DrawingSettings(u64),
}

/// The place the value of `standard`, a row of the list `all` read from `design`, is set at: a value
/// that follows another is set where that one is. None where nobody can change it in the app, or
/// where what it was read from is gone.
fn place(app: &SolveApp, design: &Document, all: &[StandardInUse], standard: &StandardInUse) -> Option<Place> {
    let drawing = standard.drawing.as_deref().and_then(ids::decode).filter(|id| app.session.doc.drawing(*id).is_some());
    let followed = |area| {
        let row = all.iter().find(|s| s.area == area && s.drawing == standard.drawing)?;
        place(app, design, all, row)
    };
    let weld = || {
        let id = standard.welds.first().copied().or_else(|| design.welds.first().map(|w| w.id))?;
        app.session.doc.welds.iter().any(|w| w.id == id).then_some(Place::Weld(id))
    };
    match (standard.area, standard.source) {
        (_, StandardSource::Units) => Some(Place::Units),
        (_, StandardSource::Preference) => Some(Place::WeldPreference),
        (_, StandardSource::Paper) => drawing.map(Place::Paper),
        (_, StandardSource::Fixed) => None,
        (_, StandardSource::Tolerances) => followed(StandardArea::DrawingTolerances),
        (_, StandardSource::Numbers) => followed(StandardArea::DrawingNumbers),
        // The Weld panel refuses another standard than the design's own, which no window sets.
        (StandardArea::WeldSymbols, _) | (_, StandardSource::Symbols) => weld().filter(|_| design.weld_standard.is_none()),
        (StandardArea::WeldLimits, _) => weld(),
        (StandardArea::ModelTolerances, _) => standard.component.filter(|c| crate::model_gdt::has_standard_field(app, *c)).map(Place::ModelStandard),
        (StandardArea::DrawingTolerances, _) => drawing.map(Place::DrawingStandard),
        (StandardArea::DrawingProjection, _) => drawing.map(Place::DrawingSettings),
        (StandardArea::NewSheetThickness, _) => Some(Place::SheetRules),
        // A number style of the drawing's own is set by a template or `drawing.set`, in no window.
        (StandardArea::DrawingNumbers | StandardArea::DrawingWeldSymbols | StandardArea::NewFasteners | StandardArea::NewThreads, _) => None,
    }
}

/// What a link's tooltip calls the place it opens.
fn place_name(app: &SolveApp, place: Place) -> String {
    match place {
        Place::Units => tr!("ui.units").into(),
        Place::WeldPreference => tr!("ui.preferences").into(),
        Place::Weld(id) => {
            let weld = app.session.doc.welds.iter().find(|w| w.id == id);
            weld.map_or_else(|| tr!("ui.weld.title").into(), |w| format!("{} {}", tr!("ui.weld.title"), w.name()))
        }
        Place::ModelStandard(_) | Place::DrawingStandard(_) => tr!("cmd.drawing.gdt").into(),
        Place::SheetRules => tr!("cmd.sheet_manage_rules").into(),
        Place::Paper(_) => tr!("cmd.drawing_sheet_set").into(),
        Place::DrawingSettings(_) => tr!("cmd.drawing_set").into(),
    }
}

/// Open `place`. A menu goes under the link at `link`. The model's tools don't start in Drawing, so
/// their places go back to Design first.
fn go(app: &mut SolveApp, place: Place, link: egui::Rect) {
    if matches!(place, Place::Weld(_) | Place::ModelStandard(_) | Place::SheetRules)
        && let Err(why) = crate::drawing_workspace::enter(app, false)
    {
        return app.set_status(why, true);
    }
    match place {
        Place::Units => crate::context_menu::toggle_for(app, link, link.left_bottom(), crate::context_menu::Target::Units),
        Place::WeldPreference => crate::prefs::open_weld_standard(app),
        Place::Weld(id) => crate::dialogs_weld::edit(app, id),
        Place::ModelStandard(component) => crate::model_gdt::open_standard(app, component),
        Place::SheetRules => app.start("sheet.manage_rules"),
        Place::Paper(id) => crate::drawing_workspace::open_first_sheet_settings(app, id),
        Place::DrawingStandard(id) | Place::DrawingSettings(id) => {
            if crate::drawing_workspace::show_drawing(app, id) {
                let tool = if matches!(place, Place::DrawingStandard(_)) { "drawing.gdt" } else { "drawing.set" };
                crate::drawing_workspace::start(app, tool);
            }
        }
    }
}

/// Where the standard comes from, with the welds it applies to when they are not all.
fn source(design: &Document, standard: &StandardInUse) -> String {
    let from: String = match standard.source {
        // A drawing's template may have set it, so it doesn't say that anyone chose it.
        StandardSource::Chosen if standard.drawing.is_some() => tr!("ui.standards.set_in_drawing").into(),
        StandardSource::Chosen => tr!("ui.standards.set_in_design").into(),
        StandardSource::Units => tr!("ui.standards.from_units", units = &design.units),
        StandardSource::Paper => tr!("ui.standards.from_paper").into(),
        StandardSource::Tolerances => tr!("ui.standards.from_tolerances").into(),
        StandardSource::Numbers => tr!("ui.standards.from_numbers").into(),
        StandardSource::Symbols => tr!("ui.standards.from_symbols").into(),
        StandardSource::Preference => tr!("ui.standards.from_preference").into(),
        StandardSource::BuiltIn => tr!("ui.standards.built_in").into(),
        StandardSource::Fixed => tr!("ui.standards.fixed").into(),
    };
    let welds: Vec<String> = design.welds.iter().filter(|w| standard.welds.contains(&w.id)).map(|w| format!("W{}", w.number)).collect();
    if welds.is_empty() { from } else { format!("{from} ({})", welds.join(", ")) }
}

/// The name of the drawing with the id a reply gives.
fn drawing_name(design: &Document, id: &str) -> String {
    let drawing = ids::decode(id).and_then(|id| design.drawing(id));
    drawing.map_or_else(|| id.to_owned(), |d| d.name.clone())
}

fn finding(design: &Document, all: &[StandardInUse], f: &StandardFinding) -> String {
    let on = Some(f.drawing.as_str());
    let (uses, (area, of)) = match f.kind {
        StandardFindingKind::DrawingDiffersFromModel => (StandardArea::DrawingTolerances, (StandardArea::ModelTolerances, None)),
        StandardFindingKind::NumbersDifferFromTolerances => (StandardArea::DrawingNumbers, (StandardArea::DrawingTolerances, on)),
        StandardFindingKind::WeldSymbolsDifferFromModel => (StandardArea::DrawingWeldSymbols, (StandardArea::WeldSymbols, None)),
    };
    let (drawing, value, against) = (&drawing_name(design, &f.drawing), &listed(all, uses, on, &f.value), &listed(all, area, of, &f.against));
    match f.kind {
        StandardFindingKind::DrawingDiffersFromModel => {
            tr!("ui.standards.drawing_differs", drawing = drawing, value = value, against = against)
        }
        StandardFindingKind::NumbersDifferFromTolerances => {
            tr!("ui.standards.numbers_differ", drawing = drawing, value = value, against = against)
        }
        StandardFindingKind::WeldSymbolsDifferFromModel => {
            tr!("ui.standards.welds_differ", drawing = drawing, value = value, against = against)
        }
    }
}

/// What was clicked in the window.
enum Clicked {
    /// Open Drawing.
    Drawing(u64),
    /// A value, at its place on screen.
    Value(Place, egui::Rect),
}

/// One standard: what it is for, its name, which links to the place it is set at, and under it where
/// it comes from.
fn row(app: &SolveApp, design: &Document, ui: &mut egui::Ui, all: &[StandardInUse], standard: &StandardInUse, clicked: &mut Option<Clicked>) {
    let label = match standard.component {
        // The design's own bodies, which its top row in the Browser names. Without components they are the whole design.
        Some(0) if !design.components.is_empty() => tr!("ui.standards.tolerances_of", component = &documents::tab_name(app, &app.session)),
        Some(0) | None => area(standard.area).into(),
        Some(id) => {
            let name = design.components.iter().find(|c| c.id == id).map_or("", |c| c.name.as_str());
            tr!("ui.standards.tolerances_of", component = name)
        }
    };
    let value = shown(standard);
    ui_kit::row(ui, &label, |ui| match place(app, design, all, standard) {
        Some(place) => {
            let hint = tr!("ui.standards.open", place = &place_name(app, place));
            let link = ui_kit::link_cell(ui, &value, &format!("{label}: {value}"), &hint);
            if link.clicked() {
                *clicked = Some(Clicked::Value(place, link.rect));
            }
        }
        None => {
            ui_kit::text(ui, &value, ui_kit::Text::Cell);
        }
    });
    ui_kit::caption(ui, &label, &source(design, standard));
}

/// The window's rows for the list `r` read from `design`, and what was clicked in them.
fn body(app: &SolveApp, design: &Document, ui: &mut egui::Ui, r: &StandardsResult) -> Option<Clicked> {
    let mut clicked = None;
    if !r.findings.is_empty() {
        ui_kit::banner(ui, ui_kit::AssistantTone::Warning, |ui| {
            for (at, f) in r.findings.iter().enumerate() {
                ui_kit::text(ui, &finding(design, &r.standards, f), ui_kit::Text::Report(&format!("standards_finding_{at}"), false));
            }
        });
    }
    let all = &r.standards;
    ui_kit::section(ui, "sc_standards_model", tr!("ui.standards.design"), true, |ui| {
        for standard in all.iter().filter(|s| s.drawing.is_none() && !for_new_parts(s.area)) {
            row(app, design, ui, all, standard, &mut clicked);
        }
    });
    let few = design.drawings.len() <= OPEN_DRAWINGS;
    for drawing in &design.drawings {
        let id = ids::encode(drawing.id);
        let open = few || r.findings.iter().any(|f| f.drawing == id);
        ui_kit::section(ui, ("sc_standards_drawing", drawing.id), &drawing.name, open, |ui| {
            for standard in all.iter().filter(|s| s.drawing.as_ref() == Some(&id)) {
                row(app, design, ui, all, standard, &mut clicked);
            }
            let shown = crate::drawing_workspace::active(app) && app.session.open_drawing == Some(drawing.id);
            // One deleted since stays listed until the next list is in.
            let exists = app.session.doc.drawing(drawing.id).is_some();
            if !shown && ui_kit::icon_label_button(ui, tr!("cmd.drawing_open"), "open", exists, false).clicked() {
                clicked = Some(Clicked::Drawing(drawing.id));
            }
        });
    }
    ui_kit::section(ui, "sc_standards_new_parts", tr!("ui.standards.new_parts"), true, |ui| {
        for standard in all.iter().filter(|s| for_new_parts(s.area)) {
            row(app, design, ui, all, standard, &mut clicked);
        }
    });
    clicked
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.standards_window.take() else { return };
    w.follow(app, ctx);
    let reading = w.says_reading(app);
    let mut clicked = None;
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_standards"), "settings", tr!("cmd.document_standards"))
        .fields()
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| {
            if reading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui_kit::text(ui, tr!("ui.standards.reading"), ui_kit::Text::Note("standards_reading"));
                });
            }
            match &w.result {
                Some(Err(e)) => {
                    ui_kit::text(ui, e, ui_kit::Text::Error("error"));
                }
                Some(Ok(r)) => clicked = body(app, &w.design, ui, r),
                None => {}
            }
        });
    if closed || action != ui_kit::Action::None {
        return;
    }
    app.standards_window = Some(w);
    match clicked {
        Some(Clicked::Drawing(drawing)) => crate::drawing_workspace::show_drawing_file(app, drawing),
        Some(Clicked::Value(place, link)) => go(app, place, link),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use solidcraft_engine::doc::ids;
    use solidcraft_engine::schema::standards::{StandardArea, StandardFindingKind, StandardsResult};

    use super::Place;
    use crate::dialogs_sheet::Sm;
    use crate::scenario::{Harness, handle_at, rect_of};

    /// An inch design with a datum on its box, and a drawing on the default sheet.
    fn design() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]})).unwrap();
        h.app.run("drawing.create", json!({"name": "Bracket"})).unwrap();
        h.app.run("drawing.close", json!({})).unwrap();
        h.settle();
        h
    }

    fn listed(h: &Harness) -> &StandardsResult {
        h.app.standards_window.as_ref().expect("the window is open").result.as_ref().expect("the design is read").as_ref().unwrap()
    }

    /// Whether `text` is on screen.
    fn says(h: &Harness, text: &str) -> bool {
        h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == text))
    }

    /// Draw frames until the design as it is now has been read.
    fn settle(h: &mut Harness) {
        for _ in 0..3000 {
            h.frames(1);
            let w = h.app.standards_window.as_ref().unwrap();
            if w.reading.is_none() && w.read == Some(super::state(&h.app)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the reading never came in");
    }

    /// The window shows the command's list with the finding on top, changes nothing in the design,
    /// follows an edit, and its button opens the drawing.
    #[test]
    fn the_window_lists_what_the_command_returns_and_follows_the_design() {
        let mut h = design();
        let (saved, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
        h.step(&json!({"start": "document.standards"})).unwrap();
        h.frames(3);
        let command = h.app.session.execute("document.standards", &json!({})).unwrap();
        assert_eq!(serde_json::to_value(listed(&h)).unwrap(), command);
        assert_eq!(listed(&h).findings.len(), 1);
        let (finding, first) = (rect_of("dialog:report:standards_finding_0").unwrap(), rect_of("dialog:cell:ASME Y14.5-2018").unwrap());
        assert!(finding.bottom() <= first.top(), "what doesn't match comes first");
        assert!(rect_of("dialog:cell:ISO 1101:2017, ISO 5459:2024").is_some(), "the drawing's tolerances");
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (saved, undo), "opening the window changed the design");

        h.app.run("document.units", json!({"units": "mm"})).unwrap();
        h.frames(3);
        assert!(listed(&h).findings.is_empty(), "the window follows the design");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(listed(&h).findings.len(), 1, "and an undo");

        let drawing = h.app.session.doc.drawings[0].id;
        h.step(&json!({"click": {"handle": "dialog:button::Open Drawing"}})).unwrap();
        h.settle();
        assert!(crate::drawing_workspace::active(&h.app));
        assert_eq!(h.app.session.open_drawing, Some(drawing));
        assert!(h.app.standards_window.is_some(), "the window stays open beside the drawing");
        assert!(handle_at("dialog:button::Open Drawing").is_none(), "the drawing is open now");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.standards_window.is_none(), "Esc closes it");
    }

    /// Two drawings can save number styles of one name that follow different editions: what the
    /// window says about each names its own.
    #[test]
    fn a_finding_names_the_edition_of_its_own_drawing() {
        let mut h = design();
        let editions = ["ASME Y14.5-2009", "ASME Y14.5-2018"];
        for edition in editions {
            h.app.run("drawing.create", json!({"name": edition})).unwrap();
            let profile = h.app.run("drawing.inspect", json!({})).unwrap()["profile"].clone();
            let mut profile = profile.as_object().unwrap().clone();
            profile.insert("id".into(), json!("shop"));
            profile.insert("edition".into(), json!(edition));
            h.app.run("drawing.set", json!({"profile": profile})).unwrap();
            h.app.run("drawing.close", json!({})).unwrap();
        }
        h.step(&json!({"start": "document.standards"})).unwrap();
        h.frames(2);
        let r = listed(&h);
        let numbers = r.findings.iter().filter(|f| f.kind == StandardFindingKind::NumbersDifferFromTolerances);
        let said: Vec<String> = numbers.map(|f| super::finding(&h.app.session.doc, &r.standards, f)).collect();
        let want = editions.map(|e| format!("{e}: its number style follows {e}, its tolerances read by ISO 1101:2017, ISO 5459:2024."));
        assert_eq!(said, want);
    }

    /// A view that shows only what the browser shows leaves out what it hides, and the open window
    /// follows the browser's eyes.
    #[test]
    fn the_window_follows_what_the_browser_hides() {
        let mut h = design();
        h.app.run("drawing.create", json!({"name": "Seen"})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [150, 150], "shows": "design"})).unwrap();
        h.app.run("drawing.close", json!({})).unwrap();
        h.step(&json!({"start": "document.standards"})).unwrap();
        for (visible, found) in [(true, 2), (false, 1), (true, 2)] {
            h.app.run("browser.visibility", json!({"items": ["Box"], "visible": visible})).unwrap();
            h.frames(2);
            assert_eq!(listed(&h).findings.len(), found, "the box is shown: {visible}");
        }
    }

    /// A drawing's view of another configuration has the design built to say what it draws, so the
    /// window reads beside itself: the last list stays shown, saying that a reading runs, until the
    /// next is in, and an edit made meanwhile is read after it.
    #[test]
    fn a_view_of_another_configuration_is_read_beside_the_window() {
        let mut h = design();
        let feature = h.app.session.doc.features[0].name.clone();
        h.app.run("config.configure", json!({"features": [feature]})).unwrap();
        h.app.run("config.row", json!({"name": "Empty", "values": {format!("suppress:{feature}"): true}})).unwrap();
        let drawing = ids::encode(h.app.session.doc.drawings[0].id);
        h.app.run("drawing.open", json!({"drawing": drawing})).unwrap();
        let view = json!({"sheet": "Sheet 1", "scale": "1:1", "position_mm": [150, 150]});
        let view = h.app.run("drawing.view.base", view).unwrap()["view"].clone();
        h.app.run("drawing.close", json!({})).unwrap();
        h.app.apply_off_thread = Some(Duration::ZERO);
        super::open(&mut h.app);
        let w = h.app.standards_window.as_ref().unwrap();
        assert!(w.result.is_none() && w.reading.is_some(), "the window opens at once, the design still being read");
        settle(&mut h);
        assert_eq!(listed(&h).findings.len(), 1, "the view draws the box, which reads by ASME");

        // A reading held until the test answers it.
        let (answer, reply) = std::sync::mpsc::channel();
        let (of, design) = (super::state(&h.app), h.app.session.doc.clone());
        let held = super::Reading { of, design, started: 0.0, reply, progress: Default::default() };
        h.app.standards_window.as_mut().unwrap().reading = Some(held);
        h.app.run("drawing.open", json!({"drawing": drawing})).unwrap();
        h.app.run("drawing.view.edit", json!({"view": view, "set": {"configuration": "Empty"}})).unwrap();
        h.app.run("drawing.close", json!({})).unwrap();
        h.frames(3);
        assert!(rect_of("dialog:note:standards_reading").is_some(), "it says that it reads");
        assert_eq!(listed(&h).findings.len(), 1, "the last list stays until the next is in");
        answer.send(Ok(serde_json::to_value(listed(&h)).unwrap())).unwrap();
        settle(&mut h);
        h.frames(1);
        assert!(listed(&h).findings.is_empty(), "the edit is read next: the view's configuration has no box");
        assert!(rect_of("dialog:note:standards_reading").is_none());
        // A worker that ends without an answer says so; the design as it is stays unread by it.
        let (answer, reply) = std::sync::mpsc::channel();
        let (of, design) = (super::state(&h.app), h.app.session.doc.clone());
        h.app.standards_window.as_mut().unwrap().reading = Some(super::Reading { of, design, started: 0.0, reply, progress: Default::default() });
        drop(answer);
        h.frames(1);
        let why = h.app.standards_window.as_ref().unwrap().result.clone();
        assert_eq!(why.unwrap().unwrap_err(), "Reading the standards stopped before it finished.");
    }

    /// The last list stays while a design changed meanwhile is read, and the units under a standard
    /// are those it was read by, until both are of the design as it is now.
    #[test]
    fn a_standard_is_shown_with_the_units_it_was_read_by() {
        let mut h = design();
        h.app.apply_off_thread = Some(Duration::ZERO);
        super::open(&mut h.app);
        settle(&mut h);
        h.frames(2);
        // The units of the list shown, which are the ones under its standard.
        let units = |h: &Harness| {
            let model = listed(h).standards.iter().find(|s| s.area == StandardArea::ModelTolerances).unwrap();
            let [units, other] = if model.value.as_deref() == Some("asme") { ["in", "mm"] } else { ["mm", "in"] };
            let under = [units, other].map(|units| says(h, &format!("From the units ({units})")));
            assert_eq!(under, [true, false], "{:?} comes from the units ({units})", model.edition);
            units
        };
        assert_eq!(units(&h), "in");
        h.app.run("document.units", json!({"units": "mm"})).unwrap();
        h.frames(1);
        assert!(h.app.standards_window.as_ref().unwrap().reading.is_some());
        assert_eq!(units(&h), "in", "the list of the design in inches stays until the next is in");
        settle(&mut h);
        assert_eq!(units(&h), "mm");

        // Changed back while it is read in inches: that list comes first, then the design as it is now.
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.frames(1);
        h.app.run("document.units", json!({"units": "mm"})).unwrap();
        let mut shown = vec![units(&h)];
        for _ in 0..3000 {
            h.frames(1);
            let now = units(&h);
            if shown.last() != Some(&now) {
                shown.push(now);
            }
            if h.app.standards_window.as_ref().unwrap().reading.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(shown, ["mm", "in", "mm"]);
    }

    /// A component, a weld and a drawing deleted while the next reading runs keep their names in the
    /// list that stays until then.
    #[test]
    fn what_was_deleted_since_the_reading_keeps_its_name_in_the_list() {
        let mut h = design();
        h.app.run("document.units", json!({"units": "mm"})).unwrap();
        let plate = h.app.run("component.create", json!({"name": "Plate", "activate": false})).unwrap()["component"].clone();
        h.app.run("annotation.standard", json!({"component": plate, "standard": "iso"})).unwrap();
        let base = json!({"length": 100, "width": 100, "height": 10, "corner": [0, 200, 0], "operation": "new", "body_name": "Base"});
        h.app.run("solid.box", base).unwrap();
        let stem = json!({"length": 100, "width": 10, "height": 60, "corner": [0, 245, 10], "operation": "new", "body_name": "Stem"});
        h.app.run("solid.box", stem).unwrap();
        let line = json!([{"face": [50, 230, 10], "body": "Base", "index": 0}, {"face": [50, 245, 40], "body": "Stem", "index": 3}]);
        h.app.run("weld.create", json!({"weld_type": "fillet", "size": {"a": "4 mm"}, "picks": {"line": line}})).unwrap();
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        // As an older design may hold them: a second weld of another standard.
        let mut second = h.app.session.doc.welds[0].clone();
        let weld = second.id;
        (second.id, second.number) = (weld + 1, 2);
        second.settings.symbol_standard = "aws_a2_4_2020".into();
        h.app.session.doc_mut().welds.push(second);

        h.app.apply_off_thread = Some(Duration::ZERO);
        super::open(&mut h.app);
        settle(&mut h);
        h.frames(2);
        let named = [
            "Tolerances, Plate",
            "Set in the design (W1)",
            "Bracket: its tolerances read by ISO 1101:2017, ISO 5459:2024, those on the model by ASME Y14.5-2018.",
        ];
        let missing = |h: &Harness| named.into_iter().filter(|text| !says(h, text)).collect::<Vec<_>>();
        assert_eq!(missing(&h), Vec::<&str>::new());
        h.app.run("component.delete", json!({"component": plate})).unwrap();
        h.app.run("weld.delete", json!({"id": weld})).unwrap();
        h.app.run("drawing.delete", json!({"drawing": "Bracket"})).unwrap();
        h.frames(1);
        assert!(h.app.standards_window.as_ref().unwrap().reading.is_some());
        assert_eq!(missing(&h), Vec::<&str>::new(), "the list stays as it was read");
        settle(&mut h);
        assert_eq!(missing(&h), named, "and goes with the next one");
    }

    /// The place each row of the open list links to.
    fn places(h: &Harness) -> Vec<(StandardArea, Option<Place>)> {
        let (r, design) = (listed(h), &h.app.session.doc);
        r.standards.iter().map(|s| (s.area, super::place(&h.app, design, &r.standards, s))).collect()
    }

    /// The window open on the design in `h`, in Design with no tool in hand.
    fn opened(h: &mut Harness) {
        if h.app.dialog.is_some() {
            crate::dialogs::cancel(&mut h.app);
            h.app.dialog = None;
        }
        crate::context_menu::close(&mut h.app);
        crate::drawing_workspace::enter(&mut h.app, false).unwrap();
        super::open(&mut h.app);
        h.settle();
    }

    fn click(h: &mut Harness, value: &str) {
        h.step(&json!({"click": {"handle": format!("dialog:cell:{value}")}})).unwrap();
        h.settle();
    }

    /// What new parts are offered first stands in the window as the command says it, and Insert
    /// Part's gallery opens on that unit system.
    #[test]
    fn the_first_choice_for_new_parts_is_the_one_the_gallery_makes() {
        for (units, system, filter) in [("mm", "Metric", 1), ("cm", "Metric", 1), ("m", "Metric", 1), ("in", "Inch", 2), ("ft", "Inch", 2)] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("document.units", json!({"units": units})).unwrap();
            super::open(&mut h.app);
            h.frames(3);
            let command = h.app.session.execute("document.standards", &json!({})).unwrap();
            assert_eq!(serde_json::to_value(listed(&h)).unwrap(), command);
            for value in [system, "ISO metric coarse (M)", "2.5 mm, Steel (mm)"] {
                assert!(rect_of(&format!("dialog:cell:{value}")).is_some(), "{units}: {value}");
            }
            for text in ["FIRST CHOICE FOR NEW PARTS", &format!("From the units ({units})"), "Fixed", "Built in, until the design has a rule"] {
                assert!(says(&h, text), "{units}: {text}");
            }
            crate::parts_gallery::open(&mut h.app);
            assert_eq!(h.app.parts_gallery.system, filter, "{units}");
        }
    }

    /// A value links to the place it is set at: the design's rows from Design, a drawing's in
    /// Drawing. Opening a place changes nothing in the design.
    #[test]
    fn a_value_opens_the_place_it_is_set_at() {
        use crate::dialogs::Kind;
        let mut h = design();
        let drawing = h.app.session.doc.drawings[0].id;
        opened(&mut h);
        use StandardArea::*;
        let want = [
            (ModelTolerances, Some(Place::Units)),
            (WeldSymbols, Some(Place::WeldPreference)),
            (DrawingTolerances, Some(Place::Paper(drawing))),
            (DrawingNumbers, Some(Place::Paper(drawing))),
            (DrawingProjection, Some(Place::DrawingSettings(drawing))),
            (NewFasteners, Some(Place::Units)),
            (NewThreads, None),
            (NewSheetThickness, Some(Place::SheetRules)),
        ];
        assert_eq!(places(&h), want);
        let saved = h.app.session.doc.to_json();

        for value in ["ASME Y14.5-2018", "Inch"] {
            opened(&mut h);
            click(&mut h, value);
            assert_eq!(h.app.menu.target, crate::context_menu::Target::Units, "{value}");
            assert!(h.app.viewport.context_menu.is_some(), "{value}");
        }
        opened(&mut h);
        click(&mut h, "None chosen");
        assert!(h.app.prefs_window.shell.open && h.app.prefs_window.shell.section == crate::prefs::PAGE_DESIGN);
        crate::prefs_window::close(&mut *h.app, true);
        opened(&mut h);
        click(&mut h, "2.5 mm, Steel (mm)");
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Sheet(Sm::Rules { .. }))), "Sheet Metal Rules");
        // A fixed value is no link.
        opened(&mut h);
        click(&mut h, "ISO metric coarse (M)");
        assert!(h.app.dialog.is_none() && h.app.viewport.context_menu.is_none());

        click(&mut h, "Third angle");
        assert!(crate::drawing_workspace::active(&h.app) && h.app.session.open_drawing == Some(drawing));
        assert!(rect_of("dialog:row:Projection").is_some(), "Drawing Settings");
        opened(&mut h);
        click(&mut h, "ISO 1101:2017, ISO 5459:2024");
        assert!(crate::drawing_workspace::active(&h.app) && h.app.drawing_workspace.settings_open, "Sheet Settings");
        assert_eq!(h.app.session.doc.to_json(), saved, "opening the places changed the design");
    }

    /// The paper size that a drawing's tolerances follow is the first sheet's, so its link opens that
    /// sheet's settings also while another sheet is shown, in sheet tabs and without them.
    #[test]
    fn the_paper_size_opens_on_the_first_sheet() {
        for tabs in [true, false] {
            let mut h = design();
            h.app.preferences.design_sub_tab_sheets = tabs;
            let drawing = h.app.session.doc.drawings[0].id;
            h.app.run("drawing.open", json!({"drawing": ids::encode(drawing)})).unwrap();
            crate::drawing_workspace::enter(&mut h.app, true).unwrap();
            h.app.run("drawing.sheet.add", json!({})).unwrap();
            h.settle();
            let [first, second] = [0, 1].map(|at| h.app.session.doc.drawings[0].sheets[at].id);
            if tabs {
                crate::sheet_views::open_in(&mut h.app, drawing, second, false).unwrap();
            } else {
                crate::drawing_sheet_page::select_sheet(&mut h.app, second);
            }
            h.frames(3);
            assert_eq!(crate::drawing_sheet_page::active_sheet(&h.app), Some(second));
            opened(&mut h);
            click(&mut h, "ISO 1101:2017, ISO 5459:2024");
            h.frames(3);
            assert_eq!(crate::drawing_sheet_page::active_sheet(&h.app), Some(first), "sheet tabs: {tabs}");
            assert!(h.app.drawing_workspace.settings_open);
        }
    }

    /// A standard that was chosen links to the tool that has it: a component's to the editor of its
    /// frame or datum, a drawing's to its GD&T tool, which its numbers follow, and a weld's to the
    /// Weld panel. A number style of the shop's own and the design's one weld standard are set by a
    /// command only, so they are no links.
    #[test]
    fn a_chosen_standard_opens_the_tool_that_has_it() {
        use crate::dialogs::Kind;
        let mut h = design();
        let drawing = h.app.session.doc.drawings[0].id;
        let id = ids::encode(drawing);
        let place_of = |h: &Harness, area| places(h).into_iter().find(|(a, _)| *a == area).unwrap().1;
        h.app.run("annotation.standard", json!({"component": 0, "standard": "iso"})).unwrap();
        h.app.run("drawing.open", json!({"drawing": id})).unwrap();
        h.app.run("drawing.gdt.standard", json!({"standard": "asme"})).unwrap();
        h.app.run("drawing.close", json!({})).unwrap();
        opened(&mut h);
        assert_eq!(place_of(&h, StandardArea::ModelTolerances), Some(Place::ModelStandard(0)));
        assert_eq!(place_of(&h, StandardArea::DrawingTolerances), Some(Place::DrawingStandard(drawing)));
        assert_eq!(place_of(&h, StandardArea::DrawingNumbers), Some(Place::DrawingStandard(drawing)));
        // Even from Drawing, the model's row opens the model's tool.
        crate::drawing_workspace::enter(&mut h.app, true).unwrap();
        h.settle();
        click(&mut h, "ISO 1101:2017, ISO 5459:2024");
        assert!(!crate::drawing_workspace::active(&h.app));
        let datum = h.app.session.doc.annotations.planes[0].datums[0].id;
        assert_eq!(crate::model_gdt::editing(&h.app), Some(datum));
        opened(&mut h);
        click(&mut h, "ASME Y14.5-2018");
        assert!(crate::drawing_workspace::active(&h.app) && crate::drawing_workspace::gdt_open(&h.app));

        opened(&mut h);
        h.app.run("drawing.open", json!({"drawing": id})).unwrap();
        let mut profile = h.app.run("drawing.inspect", json!({})).unwrap()["profile"].clone();
        profile["id"] = json!("shop");
        h.app.run("drawing.set", json!({"profile": profile})).unwrap();
        h.app.run("drawing.close", json!({})).unwrap();
        h.settle();
        assert_eq!(place_of(&h, StandardArea::DrawingNumbers), None);

        let mut h = Harness::new();
        h.app.home.open = false;
        let weld = crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
        opened(&mut h);
        assert_eq!(place_of(&h, StandardArea::WeldSymbols), Some(Place::Weld(weld)));
        assert_eq!(place_of(&h, StandardArea::WeldLimits), Some(Place::Weld(weld)));
        click(&mut h, "ISO 2553:2019 A");
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Weld(_))));
        opened(&mut h);
        h.app.run("weld.standard", json!({"standard": "iso2553_2019_a"})).unwrap();
        h.settle();
        assert_eq!((place_of(&h, StandardArea::WeldSymbols), place_of(&h, StandardArea::WeldLimits)), (None, None));
    }

    /// With the keyboard alone: Shift+Tab, from the end of what is on screen, reaches the last value, which a small
    /// window scrolls into sight, and Enter opens its place.
    #[test]
    fn the_keyboard_opens_a_place_in_a_small_window() {
        for (width, height) in [(1280.0, 720.0), (800.0, 600.0)] {
            let mut h = design();
            h.call("ui.resize", json!({"width": width, "height": height}));
            h.step(&json!({"start": "document.standards"})).unwrap();
            h.frames(4);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let link = "dialog:cell:2.5 mm, Steel (mm)";
            let on = |h: &Harness| {
                let focus = h.ctx.memory(|m| m.focused()).and_then(|id| h.ctx.read_response(id))?;
                rect_of(link).filter(|rect| rect.center().distance(focus.rect.center()) < 1.0)
            };
            let reached = (0..25).any(|_| {
                h.step(&json!({"key": "Tab", "shift": true})).unwrap();
                // The list scrolls to a value that takes the focus out of sight.
                h.frames(20);
                on(&h).is_some()
            });
            assert!(reached, "{width} x {height}: Shift+Tab never reaches the last value");
            let rect = on(&h).unwrap();
            assert!(screen.contains_rect(rect), "{width} x {height}: {rect:?}");
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Sheet(Sm::Rules { .. }))), "{width} x {height}");
        }
    }

    /// Opening the window and calling the command leave the design's file byte for byte the same.
    #[test]
    fn the_saved_file_stays_the_same() {
        let mut h = design();
        let path = h.dir.join("bracket.sc");
        let save = |h: &mut Harness| {
            h.app.run("file.save_as", json!({"path": path.to_str().unwrap()})).unwrap();
            h.settle();
            std::fs::read(&path).unwrap()
        };
        let before = save(&mut h);
        h.step(&json!({"start": "document.standards"})).unwrap();
        h.frames(3);
        h.app.session.execute("document.standards", &json!({})).unwrap();
        assert!(before == save(&mut h), "the file differs");
    }

    /// In a small window its card stays inside the screen, its list scrolls and Close is in reach.
    #[test]
    fn the_window_fits_a_small_screen() {
        let mut h = design();
        for n in 0..4 {
            h.app.run("drawing.create", json!({"name": format!("Sheet {n}")})).unwrap();
        }
        h.app.run("drawing.close", json!({})).unwrap();
        h.call("ui.resize", json!({"width": 800, "height": 600}));
        h.step(&json!({"start": "document.standards"})).unwrap();
        h.frames(4);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let close = rect_of("dialog:cancel").expect("Close is drawn");
        assert!(screen.contains_rect(close), "{close:?}");
        let finding = rect_of("dialog:report:standards_finding_0").unwrap();
        assert!(screen.contains_rect(finding), "{finding:?}");
    }
}
