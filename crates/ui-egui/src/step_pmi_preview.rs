//! What a STEP file will leave out of the PMI, said in STEP options before the file is written
//! (#36562). While the PMI is ticked there, `file.export_step` runs as a dry run with the
//! parameters the export itself gets ([`StepOptions::params`]), so the counts and the lines are
//! those of the export's own reply. It runs on a copy of the session beside the window, again
//! whenever the design, the bodies on show or an option it depends on changes. A dropped run ends
//! by itself and the next one waits for it: one runs at a time.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::progress::Progress;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::{Accessory, Content, Field};
use crate::toolbar::{FileAction, StepOptions};

const EXPORT: &str = "file.export_step";

/// How many of the items left out the dialog lists. Their count is of all of them, and Messages
/// lists every one after the export.
pub(crate) const LISTED: usize = 200;

/// How many items left out the dialog shows unfolded.
const UNFOLDED: usize = 6;

/// What a run was asked for.
#[derive(Clone, PartialEq)]
struct Asked {
    session: u64,
    /// Showing or hiding a body changes it too.
    revision: u64,
    options: StepOptions,
    language: String,
}

impl Asked {
    /// The run STEP options needs now: none without the dialog or with the PMI left out.
    fn of(app: &SolveApp) -> Option<Self> {
        let Some(Kind::StepExport { named_selections, pmi: true, sketch_curves, .. }) = app.dialog.as_ref().map(|d| &d.kind) else { return None };
        // The edition declared changes nothing the file holds, and colours change no PMI.
        let options = StepOptions::of(app, *named_selections, true, 0, *sketch_curves, false);
        Some(Self { session: app.session.uid, revision: app.session.revision, options, language: app.preferences.language.clone() })
    }
}

/// The dry run's reply as the dialog shows it, or why the export would be refused.
pub(crate) type Answer = Result<Found, String>;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Found {
    datums: u64,
    tolerances: u64,
    dimensions: u64,
    /// How many items the file leaves out.
    left_out: usize,
    /// The first [`LISTED`] of them, each with its reason.
    lines: Vec<String>,
}

struct Worker {
    done: Receiver<Answer>,
    progress: Arc<Progress>,
    /// Since when (ms), so that a short run does not flash its waiting line.
    started: f64,
}

/// The run for the options on show, and its answer.
#[derive(Default)]
pub(crate) struct Preview {
    asked: Option<Asked>,
    worker: Option<Worker>,
    answer: Option<Answer>,
    /// A dropped run's worker, still running.
    dropped: Option<Receiver<Answer>>,
}

impl Preview {
    /// Whether an answer is still to come.
    pub(crate) fn busy(&self) -> bool {
        self.asked.is_some() && self.answer.is_none()
    }

    /// Asks for `asked` instead: what was asked before is dropped.
    fn ask(&mut self, asked: Option<Asked>) {
        if let Some(worker) = self.worker.take() {
            worker.progress.cancel();
            self.dropped = Some(worker.done);
        }
        self.answer = None;
        self.asked = asked;
    }
}

/// Each frame: ask again when the options or the design changed, start the run asked for, and take
/// its answer.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let asked = Asked::of(app);
    if app.step_pmi_preview.asked != asked {
        app.step_pmi_preview.ask(asked);
    }
    let preview = &mut app.step_pmi_preview;
    if preview.dropped.as_ref().is_some_and(|done| !matches!(done.try_recv(), Err(TryRecvError::Empty))) {
        preview.dropped = None;
    }
    if !preview.busy() {
        return;
    }
    if let Some(worker) = &preview.worker {
        let answer = match worker.done.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Disconnected) => Err(tr!(app, "step_export.pmi_check_failed").to_owned()),
            // The worker asks for a frame when it is done; this one is for the waiting line.
            Err(TryRecvError::Empty) => return ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        };
        app.step_pmi_preview.answer = Some(answer);
        app.step_pmi_preview.worker = None;
        return;
    }
    // A design still rebuilding, a file operation and a dropped run are waited for.
    if preview.dropped.is_some() || app.session.provisional || !FileAction::Export("step").enabled(app) {
        return ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    launch(app, ctx);
}

/// Start the run asked for, or answer it at once where there is no worker.
fn launch(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(Asked { options, language, .. }) = app.step_pmi_preview.asked.clone() else { return };
    // The copy an export is written from ([`crate::file_load`]), at the positions a motion shows.
    let mut copy = app.session.scratch();
    copy.pending_poses.clone_from(&app.session.pending_poses);
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let (tx, done) = std::sync::mpsc::channel();
        let progress = Arc::new(Progress::default());
        let (watching, ctx) = (progress.clone(), ctx.clone());
        let spawned = std::thread::Builder::new().name("STEP PMI preview".into()).spawn(move || {
            let answer = solidcraft_engine::doc::progress::watch(watching, || find(&mut copy, options, &language));
            let _ = tx.send(answer);
            ctx.request_repaint();
        });
        match spawned {
            Ok(_) => app.step_pmi_preview.worker = Some(Worker { done, progress, started: crate::now_ms() }),
            Err(_) => app.step_pmi_preview.answer = Some(Err(tr!(app, "step_export.pmi_check_failed").to_owned())),
        }
        return;
    }
    app.step_pmi_preview.answer = Some(find(&mut copy, options, &language));
    ctx.request_repaint();
}

/// The dry run on `copy`.
fn find(copy: &mut Session, options: StepOptions, language: &str) -> Answer {
    use crate::i18n::LocaleNames as _;

    let _language = solidcraft_ui_text::scope(language);
    let mut params = options.params(copy);
    params["dry_run"] = json!(true);
    let reply = copy.execute(EXPORT, &params).map_err(|e| crate::friendly_error(EXPORT, &e.to_string()))?;
    let count = |key: &str| reply["pmi"][key].as_u64().unwrap_or(0);
    let left_out = reply["pmi"]["not_written"].as_array().map(Vec::as_slice).unwrap_or_default();
    let locale = solidcraft_ui_text::Locale::for_language(language);
    Ok(Found {
        datums: count("datums"),
        tolerances: count("tolerances"),
        dimensions: count("dimensions"),
        left_out: left_out.len(),
        lines: left_out.iter().take(LISTED).filter_map(Value::as_str).map(|line| locale.diagnostic(line)).collect(),
    })
}

/// The rows below the options: what of the PMI the file will hold, and each item it leaves out.
pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody) {
    let preview = &app.step_pmi_preview;
    let found = match &preview.answer {
        Some(Ok(found)) => found,
        Some(Err(why)) => {
            render(host, [Field::content("step_pmi_refused", Content::Error(why))]);
            return;
        }
        None => {
            let waited = preview.worker.as_ref().is_some_and(|w| crate::now_ms() - w.started > crate::dialogs::APPLY_AT_ONCE.as_secs_f64() * 1e3);
            if waited {
                render(host, [Field::content("step_pmi_checking", Content::Note(tr!(app, "step_export.pmi_checking")))]);
            }
            return;
        }
    };
    let (datums, tolerances, dimensions) = (found.datums.to_string(), found.tolerances.to_string(), found.dimensions.to_string());
    let holds = if found.left_out == 0 {
        tr!(app, "step_export.pmi_complete", datums = &datums, tolerances = &tolerances, dimensions = &dimensions)
    } else {
        tr!(app, "step_export.pmi_partly", datums = &datums, tolerances = &tolerances, dimensions = &dimensions)
    };
    render(host, [Field::content("step_pmi_holds", Content::Note(&holds))]);
    if found.left_out == 0 {
        return;
    }
    let ids: Vec<String> = (0..found.lines.len()).map(|i| format!("step_pmi_left_out_{i}")).collect();
    let mut children: Vec<Field> = ids.iter().zip(&found.lines).map(|(id, line)| Field::content(id, Content::Note(line))).collect();
    let more = found.left_out - found.lines.len();
    let more_text = tr!(app, "step_export.pmi_left_out_more", count = &more.to_string());
    if more > 0 {
        children.push(Field::content("step_pmi_left_out_more", Content::Note(&more_text)));
    }
    let label = tr!(app, "step_export.pmi_left_out");
    let section = Accessory::CountedSection { label, expanded: found.left_out <= UNFOLDED, count: found.left_out, children };
    render(host, [Field::accessory("step_pmi_left_out", section)]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Harness, handle_at, rect_of};

    /// The 30 mm between the long edges of `body`, whose corner is at `x`, with a position frame on
    /// it: the frame has no size a STEP file can hold yet, the dimension is written.
    fn frame_on_a_width(h: &mut Harness, plane: &Value, body: &str, x: i32) {
        let ends = [0, 30].map(|y| json!({"edge": [x + 20, y, 10], "body": body}));
        h.app.run("sketch.dimension", json!({"sketch": plane, "entities": ends, "text_at": [x - 10, 15]})).unwrap();
        let on = h.app.session.doc.annotations.planes.iter().find(|p| Some(p.id) == plane.as_u64()).unwrap();
        let width = on.sketch.constraints.iter().rfind(|c| c.kind.is_dimension()).unwrap().id.clone();
        let frame = json!({"plane": plane, "controls": {"dimension": width}, "at": [x, 40], "characteristic": "position", "tolerance_mm": 0.2});
        h.app.run("annotation.frame.add", frame).unwrap();
    }

    /// STEP options over a plate with a datum, a frame a STEP file cannot hold yet, and a note.
    fn options_over_a_plate() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "top"}})).unwrap()["plane"].clone();
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [20, 15, 0]}, "at": [0, -10]})).unwrap();
        frame_on_a_width(&mut h, &plane, "Plate", 0);
        h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "Deburr"})).unwrap();
        crate::toolbar::run_file_row(&mut h.app, "export_step_options");
        h.frames(3);
        h
    }

    fn tick_pmi(h: &mut Harness) {
        h.step(&json!({"click": {"handle": "dialog:step:pmi"}})).unwrap();
        h.frames(3);
        h.settle();
    }

    /// A click that waits for no worker, as [`Harness::step`] does for up to two minutes each.
    fn click_at_once(h: &mut Harness, handle: &str) {
        let pos = handle_at(handle).unwrap_or_else(|| panic!("{handle} is not on show"));
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        for event in [egui::Event::PointerMoved(pos), button(true), button(false)] {
            h.frame_with(vec![event]);
        }
        h.frames(2);
    }

    fn found(h: &Harness) -> Found {
        h.app.step_pmi_preview.answer.clone().unwrap().unwrap()
    }

    /// How many items the dialog drew as left out.
    fn listed() -> usize {
        (0..).take_while(|i| rect_of(&format!("dialog:note:step_pmi_left_out_{i}")).is_some()).count()
    }

    /// #36562: the dialog's count and lines are those the export's reply gives once the file is
    /// written; nothing is written and nothing in the design changes to find them.
    #[test]
    fn step_options_list_what_the_export_then_says_it_left_out() {
        let mut h = options_over_a_plate();
        let state = |h: &Harness| (h.app.session.revision, h.app.session.undo.len(), serde_json::to_string(&*h.app.session.doc).unwrap());
        let files = |h: &Harness| std::fs::read_dir(&h.dir).unwrap().count();
        let before = (state(&h), files(&h));
        assert!(rect_of("dialog:note:step_pmi_holds").is_none(), "nothing is checked while the PMI is left out");
        tick_pmi(&mut h);
        let shown = found(&h);
        assert_eq!((shown.datums, shown.tolerances, shown.dimensions, shown.left_out), (1, 0, 1, 2), "{shown:?}");
        assert!(rect_of("dialog:note:step_pmi_holds").is_some() && listed() == 2);
        assert_eq!((state(&h), files(&h)), before);

        // A change of the design is checked again while the dialog is open.
        h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "Paint"})).unwrap();
        h.frames(3);
        h.settle();
        let shown = found(&h);
        assert!(shown.lines.contains(&"2 notes: notes are not written to STEP".to_owned()), "{shown:?}");

        let path = h.dir.join("Plate.step");
        let chosen = path.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(3);
        h.settle();
        assert!(path.exists());
        let messages: Vec<String> = h.app.messages.iter().map(|m| m.text.clone()).collect();
        for line in &shown.lines {
            assert!(messages.iter().any(|m| m.ends_with(line.as_str())), "{line}: {messages:?}");
        }
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.contains("datums 1, tolerances 0, dimensions 1") && status.contains("Left out: 2"), "{status}");
        assert!(!h.app.step_pmi_preview.busy() && h.app.step_pmi_preview.answer.is_none(), "closed with its dialog");
    }

    /// The lines are the reply's own, in its order, for a design whose components each have a Top.
    #[test]
    fn step_options_name_the_component_of_each_plane_left_out() {
        let mut h = Harness::new();
        h.app.home.open = false;
        for (part, x) in [("PartA", 0), ("PartB", 100)] {
            h.app.run("component.create", json!({"name": part})).unwrap();
            h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [x, 0, 0], "body_name": part})).unwrap();
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            let component = h.app.session.doc.components.last().unwrap().id;
            let plane = h.app.run("annotation.plane.add", json!({"component": component, "on": {"view": "top"}})).unwrap()["plane"].clone();
            frame_on_a_width(&mut h, &plane, part, x);
        }
        crate::toolbar::run_file_row(&mut h.app, "export_step_options");
        h.frames(3);
        tick_pmi(&mut h);
        let shown = found(&h);
        assert!(shown.lines[0].contains("on Top (PartA): ") && shown.lines[1].contains("on Top (PartB): "), "{shown:?}");
        let mut params = StepOptions::of(&h.app, false, true, 0, false, false).params(&h.app.session);
        params["path"] = json!(h.dir.join("Parts.step").to_string_lossy());
        let reply = h.app.run(EXPORT, params).unwrap();
        assert_eq!(reply["pmi"]["not_written"], json!(shown.lines));
    }

    /// The dialog gives the reason a dimension of 0 is left out in the user's language, and the
    /// export's reply keeps the English one (Codex on #39075).
    #[test]
    fn step_options_translate_why_a_dimension_of_0_is_left_out() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
        let corners = [0, 10].map(|z| json!({"vertex": [0, 0, z], "body": "Plate"}));
        h.app.run("sketch.dimension", json!({"sketch": plane, "entities": corners, "type": "horizontal", "text_at": [10, 20]})).unwrap();
        let options = StepOptions::of(&h.app, false, true, 0, false, false);
        let mut params = options.params(&h.app.session);
        params["dry_run"] = json!(true);
        let reply = h.app.run(EXPORT, params).unwrap();
        let english = reply["pmi"]["not_written"][0].as_str().unwrap().to_owned();
        let id = "diagnostic.step_pmi_zero_length";
        let reason = |language: &str| solidcraft_ui_text::Locale::for_language(language).text(id).to_owned();
        let item = english.strip_suffix(&reason("en")).unwrap();
        assert_ne!(reason("en"), reason("de"));
        for language in ["en", "de"] {
            assert_eq!(find(&mut h.app.session, options, language).unwrap().lines, [format!("{item}{}", reason(language))]);
        }
    }

    /// While a check runs the window goes on: the dialog says so, takes clicks and can be closed. A
    /// change of the design drops the run, and the next one waits for the dropped worker to end.
    #[test]
    fn a_long_check_leaves_the_window_free_and_a_dropped_one_is_waited_for() {
        let mut h = options_over_a_plate();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        tick_pmi(&mut h);
        assert_eq!(found(&h).left_out, 2, "a real worker answers too");

        // A worker that has run for a while and answers only when it is let go.
        let hold = |h: &mut Harness| {
            let (tx, done) = std::sync::mpsc::channel::<Answer>();
            h.app.step_pmi_preview.answer = None;
            h.app.step_pmi_preview.worker = Some(Worker { done, progress: Default::default(), started: crate::now_ms() - 1000.0 });
            tx
        };
        let slow = hold(&mut h);
        h.frames(2);
        assert!(rect_of("dialog:note:step_pmi_checking").is_some() && listed() == 0);
        click_at_once(&mut h, "dialog:step:edition");
        click_at_once(&mut h, "dialog:AP242 edition:step_export.edition_3");
        assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::StepExport { pmi: true, edition: 2, .. }), "the dialog takes a choice");
        assert!(h.app.step_pmi_preview.worker.is_some(), "the edition asks for no other check");

        let progress = h.app.step_pmi_preview.worker.as_ref().unwrap().progress.clone();
        h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "Paint"})).unwrap();
        h.frames(5);
        assert!(progress.is_cancelled() && h.app.step_pmi_preview.worker.is_none() && h.app.step_pmi_preview.busy(), "queued");
        slow.send(Ok(Found::default())).unwrap();
        h.settle();
        assert!(found(&h).lines.contains(&"2 notes: notes are not written to STEP".to_owned()), "the dropped answer is not used");

        let slow = hold(&mut h);
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        assert!(h.app.dialog.is_none() && !h.app.step_pmi_preview.busy());
        // A worker that ends without an answer says so instead of waiting for ever.
        drop(slow);
        crate::toolbar::run_file_row(&mut h.app, "export_step_options");
        h.frames(3);
        tick_pmi(&mut h);
        drop(hold(&mut h));
        h.frames(2);
        assert!(h.app.step_pmi_preview.answer.as_ref().unwrap().is_err() && rect_of("dialog:report:step_pmi_refused").is_some());
    }

    /// A long list shows its first lines and says how many more there are; its count is of all.
    #[test]
    fn a_long_list_shows_its_first_lines_and_counts_them_all() {
        let mut h = options_over_a_plate();
        let frame = h.app.session.doc.annotations.planes[0].frames[0].clone();
        let copies = (0..3000).map(|i| solidcraft_engine::doc::annotations::ModelFrame { id: 100_000 + i, ..frame.clone() });
        h.app.session.doc_mut().annotations.planes[0].frames.extend(copies);
        tick_pmi(&mut h);
        let shown = found(&h);
        assert_eq!((shown.left_out, shown.lines.len()), (3002, LISTED));
        assert_eq!(listed(), 0, "folded until it is opened");
        let section = tr!(h.app, "step_export.pmi_left_out").to_owned();
        h.step(&json!({"click": {"handle": format!("dialog:section:{section}")}})).unwrap();
        h.settle();
        assert_eq!(listed(), LISTED);
        assert!(rect_of("dialog:note:step_pmi_left_out_more").is_some());
    }
}
