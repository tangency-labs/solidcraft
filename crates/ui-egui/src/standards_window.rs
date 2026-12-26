//! The Standards window (#40774): what `document.standards` says about the design, for people.
//! What doesn't match comes first, then the design's own standards, then each drawing's, each with
//! where it comes from under it. It only shows them: a drawing's button opens the drawing.
//! `ui.start` of `document.standards` (its row under Document Settings) opens it;
//! `engine.execute` still only returns the JSON. The window follows edits, undo and a switch to
//! another design.

use std::sync::Arc;

use serde_json::json;
use solidcraft_engine::doc::ids;
use solidcraft_engine::occurrences::DesignHidden;
use solidcraft_engine::schema::standards::{StandardArea, StandardFinding, StandardFindingKind, StandardInUse, StandardSource, StandardsResult};

use crate::ui_kit;
use crate::{SolveApp, documents};

/// With more drawings than this, only the ones with a finding start unfolded.
const OPEN_DRAWINGS: usize = 3;

/// The open window: the last `document.standards` result, or why there is none.
pub struct StandardsWindow {
    /// What the result was read from.
    read: State,
    pub result: Result<StandardsResult, String>,
}

/// The design, its revision and what the browser hides, which a drawing's view may leave out too.
type State = (u64, u64, Arc<DesignHidden>);

fn state(app: &SolveApp) -> State {
    (app.session.uid, app.session.revision, app.session.design_hidden())
}

fn read(app: &mut SolveApp) -> StandardsWindow {
    let reply = app.session.execute("document.standards", &json!({})).map_err(|e| e.to_string());
    let result = reply.and_then(|reply| serde_json::from_value(reply).map_err(|e| e.to_string()));
    StandardsWindow { read: state(app), result }
}

/// Open the window on the design.
pub fn open(app: &mut SolveApp) {
    app.standards_window = Some(read(app));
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
fn source(app: &SolveApp, standard: &StandardInUse) -> String {
    let doc = &app.session.doc;
    let from: String = match standard.source {
        // A drawing's template may have set it, so it doesn't say that anyone chose it.
        StandardSource::Chosen if standard.drawing.is_some() => tr!("ui.standards.set_in_drawing").into(),
        StandardSource::Chosen => tr!("ui.standards.set_in_design").into(),
        StandardSource::Units => tr!("ui.standards.from_units", units = &doc.units),
        StandardSource::Paper => tr!("ui.standards.from_paper").into(),
        StandardSource::Tolerances => tr!("ui.standards.from_tolerances").into(),
        StandardSource::Numbers => tr!("ui.standards.from_numbers").into(),
        StandardSource::Symbols => tr!("ui.standards.from_symbols").into(),
        StandardSource::Preference => tr!("ui.standards.from_preference").into(),
    };
    let welds: Vec<String> = doc.welds.iter().filter(|w| standard.welds.contains(&w.id)).map(|w| format!("W{}", w.number)).collect();
    if welds.is_empty() { from } else { format!("{from} ({})", welds.join(", ")) }
}

/// The name of the drawing with the id a reply gives.
fn drawing_name(app: &SolveApp, id: &str) -> String {
    let drawing = ids::decode(id).and_then(|id| app.session.doc.drawing(id));
    drawing.map_or_else(|| id.to_owned(), |d| d.name.clone())
}

fn finding(app: &SolveApp, all: &[StandardInUse], f: &StandardFinding) -> String {
    let on = Some(f.drawing.as_str());
    let (uses, (area, of)) = match f.kind {
        StandardFindingKind::DrawingDiffersFromModel => (StandardArea::DrawingTolerances, (StandardArea::ModelTolerances, None)),
        StandardFindingKind::NumbersDifferFromTolerances => (StandardArea::DrawingNumbers, (StandardArea::DrawingTolerances, on)),
        StandardFindingKind::WeldSymbolsDifferFromModel => (StandardArea::DrawingWeldSymbols, (StandardArea::WeldSymbols, None)),
    };
    let (drawing, value, against) = (&drawing_name(app, &f.drawing), &listed(all, uses, on, &f.value), &listed(all, area, of, &f.against));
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
fn row(app: &SolveApp, ui: &mut egui::Ui, standard: &StandardInUse) {
    let label = match standard.component {
        // The design's own bodies, which its top row in the Browser names. Without components they are the whole design.
        Some(0) if !app.session.doc.components.is_empty() => tr!("ui.standards.tolerances_of", component = &documents::tab_name(app, &app.session)),
        Some(0) | None => area(standard.area).into(),
        Some(id) => {
            let name = app.session.doc.components.iter().find(|c| c.id == id).map_or("", |c| c.name.as_str());
            tr!("ui.standards.tolerances_of", component = name)
        }
    };
    let value = match (&standard.value, standard.source) {
        (Some(value), _) => name(value, standard.edition.as_deref()),
        (None, StandardSource::Preference) => tr!("ui.standards.none").into(),
        (None, _) => tr!("ui.standards.unreadable").into(),
    };
    ui_kit::row(ui, &label, |ui| ui_kit::text(ui, &value, ui_kit::Text::Cell));
    ui_kit::caption(ui, &label, &source(app, standard));
}

/// The window's rows, and the drawing whose button was clicked.
fn body(app: &SolveApp, ui: &mut egui::Ui, r: &StandardsResult) -> Option<u64> {
    let mut clicked = None;
    if !r.findings.is_empty() {
        ui_kit::banner(ui, ui_kit::AssistantTone::Warning, |ui| {
            for (at, f) in r.findings.iter().enumerate() {
                ui_kit::text(ui, &finding(app, &r.standards, f), ui_kit::Text::Report(&format!("standards_finding_{at}"), false));
            }
        });
    }
    ui_kit::section(ui, "sc_standards_model", tr!("ui.standards.design"), true, |ui| {
        for standard in r.standards.iter().filter(|s| s.drawing.is_none()) {
            row(app, ui, standard);
        }
    });
    let few = app.session.doc.drawings.len() <= OPEN_DRAWINGS;
    for drawing in &app.session.doc.drawings {
        let id = ids::encode(drawing.id);
        let open = few || r.findings.iter().any(|f| f.drawing == id);
        ui_kit::section(ui, ("sc_standards_drawing", drawing.id), &drawing.name, open, |ui| {
            for standard in r.standards.iter().filter(|s| s.drawing.as_ref() == Some(&id)) {
                row(app, ui, standard);
            }
            let shown = crate::drawing_workspace::active(app) && app.session.open_drawing == Some(drawing.id);
            if !shown && ui_kit::icon_label_button(ui, tr!("cmd.drawing_open"), "open", true, false).clicked() {
                clicked = Some(drawing.id);
            }
        });
    }
    clicked
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.standards_window.take() else { return };
    if w.read != state(app) {
        w = read(app);
    }
    let mut clicked = None;
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_standards"), "settings", tr!("cmd.document_standards"))
        .fields()
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| match &w.result {
            Err(e) => {
                ui_kit::text(ui, e, ui_kit::Text::Error("error"));
            }
            Ok(r) => clicked = body(app, ui, r),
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
    use serde_json::json;
    use solidcraft_engine::schema::standards::{StandardFindingKind, StandardsResult};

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
        h.app.standards_window.as_ref().expect("the window is open").result.as_ref().unwrap()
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
        let said: Vec<String> = numbers.map(|f| super::finding(&h.app, &r.standards, f)).collect();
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
