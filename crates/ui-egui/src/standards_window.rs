//! The Standards window (#40774): what `document.standards` says about the design, for people.
//! What doesn't match comes first, then the design's own standards, then each drawing's, each with
//! where it comes from under it. The design's weld symbol row opens the menu for all its welds.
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

/// One standard: what it is for, its name, and under it where it comes from.
fn row(app: &SolveApp, design: &Document, ui: &mut egui::Ui, standard: &StandardInUse) {
    let label = match standard.component {
        // The design's own bodies, which its top row in the Browser names. Without components they are the whole design.
        Some(0) if !design.components.is_empty() => tr!("ui.standards.tolerances_of", component = &documents::tab_name(app, &app.session)),
        Some(0) | None => area(standard.area).into(),
        Some(id) => {
            let name = design.components.iter().find(|c| c.id == id).map_or("", |c| c.name.as_str());
            tr!("ui.standards.tolerances_of", component = name)
        }
    };
    let value = match (&standard.value, standard.source) {
        (Some(value), _) => name(value, standard.edition.as_deref()),
        (None, StandardSource::Preference) => tr!("ui.standards.none").into(),
        (None, _) => tr!("ui.standards.unreadable").into(),
    };
    ui_kit::row(ui, &label, |ui| ui_kit::text(ui, &value, ui_kit::Text::Cell));
    ui_kit::caption(ui, &label, &source(design, standard));
}

/// Keep one design-wide choice even in an older design whose welds have
/// different standards. Their individual entries remain read-only below it.
fn weld_choice(app: &mut SolveApp, ui: &mut egui::Ui, design: &Document, standard: &StandardInUse, current: bool) {
    use crate::context_menu::{self, Target};
    use crate::ui_kit::BackingTooltipExt as _;

    let label = tr!("ui.weld.standard");
    let value = match design.weld_standard.as_deref() {
        Some(id) => name(id, standard.edition.as_deref()),
        None => tr!("ui.standards.none").into(),
    };
    let tip = tr!("ui.standards.change_weld_symbols");
    let response = ui_kit::with_row_label_tooltip(ui, tip, |ui| {
        ui_kit::row(ui, label, |ui| ui_kit::button_at(ui, "design_weld_standard", ui.max_rect(), value.as_str(), ui_kit::Button::Enabled(current)))
    })
    .backing_on_hover_text(tip);
    if response.clicked() || response.secondary_clicked() {
        context_menu::toggle_for(app, response.rect, response.rect.left_bottom(), Target::WeldStandard);
    }
    if design.weld_standard.is_some() || standard.source == StandardSource::Preference {
        ui_kit::caption(ui, label, &source(design, standard));
    }
}

/// The window's rows for the list `r` read from `design`, and the drawing whose button was clicked.
fn body(app: &mut SolveApp, design: &Document, ui: &mut egui::Ui, r: &StandardsResult, current: bool) -> Option<u64> {
    let mut clicked = None;
    if !r.findings.is_empty() {
        ui_kit::banner(ui, ui_kit::AssistantTone::Warning, |ui| {
            for (at, f) in r.findings.iter().enumerate() {
                ui_kit::text(ui, &finding(design, &r.standards, f), ui_kit::Text::Report(&format!("standards_finding_{at}"), false));
            }
        });
    }
    ui_kit::section(ui, "sc_standards_model", tr!("ui.standards.design"), true, |ui| {
        let mut offer = solidcraft_engine::find_command("weld.standard").is_some();
        for standard in r.standards.iter().filter(|s| s.drawing.is_none()) {
            if standard.area == StandardArea::WeldSymbols && offer && standard.value == design.weld_standard {
                weld_choice(app, ui, design, standard, current);
                offer = false;
                continue;
            }
            row(app, design, ui, standard);
        }
        // A legacy file can list individual welds without a design standard.
        if offer && let Some(symbols) = r.standards.iter().find(|s| s.area == StandardArea::WeldSymbols) {
            weld_choice(app, ui, design, symbols, current);
        }
    });
    let few = design.drawings.len() <= OPEN_DRAWINGS;
    for drawing in &design.drawings {
        let id = ids::encode(drawing.id);
        let open = few || r.findings.iter().any(|f| f.drawing == id);
        ui_kit::section(ui, ("sc_standards_drawing", drawing.id), &drawing.name, open, |ui| {
            for standard in r.standards.iter().filter(|s| s.drawing.as_ref() == Some(&id)) {
                row(app, design, ui, standard);
            }
            let shown = crate::drawing_workspace::active(app) && app.session.open_drawing == Some(drawing.id);
            // One deleted since stays listed until the next list is in.
            let exists = app.session.doc.drawing(drawing.id).is_some();
            if !shown && ui_kit::icon_label_button(ui, tr!("cmd.drawing_open"), "open", exists, false).clicked() {
                clicked = Some(drawing.id);
            }
        });
    }
    clicked
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.standards_window.take() else { return };
    w.follow(app, ctx);
    let reading = w.says_reading(app);
    let current = w.reading.is_none() && w.read == Some(state(app));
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
                Some(Ok(r)) => clicked = body(app, &w.design, ui, r, current),
                None => {}
            }
        });
    if closed || action != ui_kit::Action::None {
        return;
    }
    app.standards_window = Some(w);
    if let Some(drawing) = clicked {
        crate::drawing_workspace::show_drawing_file(app, drawing);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use solidcraft_engine::doc::ids;
    use solidcraft_engine::schema::standards::{StandardArea, StandardFindingKind, StandardsResult};

    use crate::scenario::{Harness, handle_at, rect_of};

    #[test]
    fn the_design_weld_choice_opens_the_six_standards_and_follows_undo() {
        use crate::context_menu::{self, Target};
        use solidcraft_engine::doc::weld::SYMBOL_STANDARDS;

        let mut h = Harness::new();
        h.app.home.open = false;
        let personal = h.app.preferences.weld_symbol_standard.clone();
        let before = h.app.session.undo.len();
        h.step(&json!({"start":"document.standards"})).unwrap();
        h.frames(3);
        assert!(h.app.session.doc.weld_standard.is_none());
        assert_eq!(h.app.session.undo.len(), before);
        let button = "dialog:button:Weld symbol standard:None chosen";
        h.step(&json!({"click":{"handle":button}})).unwrap();
        assert_eq!(h.app.menu.target, Target::WeldStandard);
        let choices = context_menu::entries(&h.app, &Target::WeldStandard);
        let ids = choices.iter().map(|item| item.params.as_ref().unwrap()["standard"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(ids, SYMBOL_STANDARDS);
        context_menu::pick(&mut h.app, "ISO 2553 B").unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.weld_standard.as_deref(), Some("iso2553_2019_b"));
        assert_eq!(h.app.session.undo.len(), before + 1);
        let selected = "dialog:button:Weld symbol standard:ISO 2553:2019 B";
        assert!(handle_at(selected).is_some());
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.standards_window.is_none());
        h.step(&json!({"start":"document.standards"})).unwrap();
        h.frames(3);
        assert!(handle_at(selected).is_some());
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert!(handle_at(button).is_some());
        h.app.run("edit.redo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.weld_standard.as_deref(), Some("iso2553_2019_b"));
        assert!(handle_at(selected).is_some());
        assert_eq!(h.app.preferences.weld_symbol_standard, personal);
    }

    #[test]
    fn refusing_a_weld_switch_keeps_the_symbol_button_and_the_design() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":100,"width":100,"height":10,"body_name":"Base"})).unwrap();
        h.app.run("solid.box", json!({"length":100,"width":10,"height":60,"corner":[0,45,10],"operation":"new","body_name":"Stem"})).unwrap();
        h.app.run("weld.standard", json!({"standard":"iso2553_2019_a"})).unwrap();
        let line = json!([{"face":[50,30,10],"body":"Base","index":0},{"face":[50,45,40],"body":"Stem","index":3}]);
        h.app.run("weld.create", json!({"weld_type":"fillet","size":{"a":"5 mm","s":"7 mm"},"picks":{"line":line}})).unwrap();
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
        h.step(&json!({"start":"document.standards"})).unwrap();
        h.frames(3);
        let button = "dialog:button:Weld symbol standard:ISO 2553:2019 A";
        h.step(&json!({"click":{"handle":button}})).unwrap();
        crate::context_menu::pick(&mut h.app, "AWS A2.4").unwrap();
        h.settle();
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
        assert!(handle_at(button).is_some());
    }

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
        // The design's box is in inches and reaches y 1016 mm: the tee stands clear of it.
        let base = json!({"length": 100, "width": 100, "height": 10, "corner": [0, 2000, 0], "operation": "new", "body_name": "Base"});
        h.app.run("solid.box", base).unwrap();
        let stem = json!({"length": 100, "width": 10, "height": 60, "corner": [0, 2045, 10], "operation": "new", "body_name": "Stem"});
        h.app.run("solid.box", stem).unwrap();
        let line = json!([{"face": [50, 2030, 10], "body": "Base", "index": 0}, {"face": [50, 2045, 40], "body": "Stem", "index": 3}]);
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
