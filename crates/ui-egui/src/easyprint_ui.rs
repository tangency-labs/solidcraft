//! Open with EasyPrint: the UI side of `file.open_in_easyprint`. The command exports the bodies
//! and gives them to the host (`Services::easyprint_upload`), which uploads them to Printables
//! and answers on a channel; this opens the answer in the browser, or says why not. The model
//! leaves the machine, so the first time asks the user (a preference remembers the answer).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::SolveApp;
use crate::ui_kit;

/// What the host answers: the address to open, or why the upload failed.
pub type Answer = Result<String, String>;

/// Starts the upload of a file (its name, its bytes) and answers on the channel later.
pub type Upload = Arc<dyn Fn(&str, Vec<u8>, Sender<Answer>) + Send + Sync>;

/// The upload in flight, and the question waiting for an answer.
pub struct State {
    tx: Sender<Answer>,
    rx: Mutex<Receiver<Answer>>,
    /// An upload has been started and not answered. One at a time.
    busy: Arc<AtomicBool>,
    /// The organization's policy turns EasyPrint off (`AllowEasyPrint` = 0): nothing is uploaded.
    blocked: Arc<AtomicBool>,
    /// The parameters of a send waiting for the user to agree to the upload.
    ask: Option<Value>,
    /// What the last upload's reply says of the threads modeled in its file, and whether that must
    /// not go unread: said again when the upload ends, whose line replaces the first.
    threads: (String, bool),
    /// The last address opened (a step of a scenario runs several frames, so tests can't catch it).
    #[cfg(test)]
    opened: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx: Mutex::new(rx),
            busy: Arc::default(),
            blocked: Arc::default(),
            ask: None,
            threads: Default::default(),
            #[cfg(test)]
            opened: None,
        }
    }
}

/// Give the session the host's way to upload (call after the services are set).
pub fn install(app: &mut SolveApp) {
    let Some(upload) = app.services.easyprint_upload.clone() else { return };
    let (tx, busy, blocked) = (app.easyprint.tx.clone(), app.easyprint.busy.clone(), app.easyprint.blocked.clone());
    app.session.easyprint_upload = Some(Arc::new(move |name, bytes| {
        if blocked.load(Ordering::SeqCst) {
            return Err("your organization's policy turns off Open with EasyPrint: no model is sent to Printables".into());
        }
        if busy.swap(true, Ordering::SeqCst) {
            return Err("the last model is still being uploaded to Printables".into());
        }
        upload(name, bytes, tx.clone());
        Ok(())
    }));
}

/// Whether this host can upload to EasyPrint, and the organization's policy allows it.
pub fn available(app: &SolveApp) -> bool {
    app.services.easyprint_upload.is_some() && app.policy.allows("easyprint")
}

/// Turn uploads off (or on again) for the organization's policy, whatever starts them.
pub fn block(app: &SolveApp, blocked: bool) {
    app.easyprint.blocked.store(blocked, Ordering::SeqCst);
}

/// Send the bodies of `params` to EasyPrint: at once when the user has agreed before, else after
/// asking.
pub fn request(app: &mut SolveApp, params: Value) {
    if !app.policy.allows("easyprint") {
        app.set_status(tr!("policy.easyprint_off").to_string(), true);
        return;
    }
    if app.preferences.easyprint_consent {
        return go(app, params);
    }
    app.easyprint.ask = Some(params);
}

fn go(app: &mut SolveApp, mut params: Value) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    params["consent"] = json!(true);
    if let Ok(sent) = app.run("file.open_in_easyprint", params) {
        app.easyprint.threads = crate::dialogs_save_mesh::thread_lines(&sent);
        let line = format!("{}{}", tr!("ui.easyprint_uploading"), app.easyprint.threads.0);
        app.set_localized_status(line, false);
    }
}

/// Per frame: open the answer of an upload, or report its failure.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let answer = app.easyprint.rx.lock().ok().and_then(|rx| rx.try_recv().ok());
    let Some(answer) = answer else {
        if app.easyprint.busy.load(Ordering::SeqCst) {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        return;
    };
    app.easyprint.busy.store(false, Ordering::SeqCst);
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    // This upload's, also when it failed: the next one may come from a command that sets none.
    let (threads, unread) = std::mem::take(&mut app.easyprint.threads);
    // It comes a while after the file was made: a warning about a newer one is not lost to it.
    let over_unread = crate::dialogs_save_mesh::over_unread;
    match answer {
        Ok(url) => {
            #[cfg(test)]
            {
                app.easyprint.opened = Some(url.clone());
            }
            ctx.open_url(egui::OpenUrl::new_tab(url));
            let line = format!("{}{threads}", tr!("ui.easyprint_opened"));
            over_unread(
                app,
                None,
                |app: &mut SolveApp| if unread { app.set_localized_status_sticky(line) } else { app.set_localized_status(line, false) },
            );
        }
        Err(e) => over_unread(app, None, |app| app.set_status(tr!("ui.easyprint_failed", error = &e), true)),
    }
}

/// The question: what is uploaded where, for how long.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(params) = app.easyprint.ask.clone() else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let (closed, action) =
        ui_kit::Confirm::new(egui::Id::unique("sc_easyprint_confirm"), "mesh_export", solidcraft_ui_text::tr_label("Open with EasyPrint"))
            .actions("Upload", "Cancel", None)
            .show(ctx, true, |ui| {
                ui_kit::text(ui, tr!("ui.easyprint_consent"), ui_kit::Text::Report("easyprint_consent", false));
            });
    match action {
        ui_kit::Action::Ok => {
            app.easyprint.ask = None;
            app.preferences.easyprint_consent = true;
            go(app, params);
        }
        ui_kit::Action::Cancel => app.easyprint.ask = None,
        _ if closed => app.easyprint.ask = None,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use serde_json::json;
    use std::sync::Mutex;

    type Names = Arc<Mutex<Vec<String>>>;

    /// A host that records each upload's file name and answers `answer` at once, with the app set
    /// up for it and a box selected.
    fn harness(answer: Answer) -> (Harness, Names) {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
        h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Body { name: "Body1".into() }]})).unwrap();
        let names = Names::default();
        let log = names.clone();
        h.app.services.easyprint_upload = Some(Arc::new(move |name, _bytes, done| {
            log.lock().unwrap().push(name.to_string());
            done.send(answer.clone()).unwrap();
        }));
        install(&mut h.app);
        (h, names)
    }

    /// A few frames, then the address the app opened since the last call.
    fn opened(h: &mut Harness) -> Option<String> {
        h.frames(4);
        h.app.easyprint.opened.take()
    }

    fn status(h: &Harness) -> (String, bool) {
        h.app.status.clone().map(|(text, _, error)| (text, error)).unwrap_or_default()
    }

    /// An organization's policy that turns EasyPrint off (#10260): nothing is offered, asked or
    /// sent, whether the menu or a script starts it.
    #[test]
    fn a_policy_that_turns_easyprint_off_sends_nothing() {
        let (mut h, names) = harness(Ok("https://www.printables.com/slice?f=1".into()));
        h.app.preferences.easyprint_consent = true;
        h.app.policy = crate::policy::Policy::from_json(r#"{"AllowEasyPrint": 0}"#);
        crate::policy::enforce(&mut h.app);
        assert!(!available(&h.app), "the send dialog offers no EasyPrint");
        request(&mut h.app, json!({}));
        assert!(status(&h).1, "the status bar says why");
        assert!(h.app.easyprint.ask.is_none());
        let scripted = h.app.run("file.open_in_easyprint", json!({"consent": true}));
        assert!(scripted.is_err(), "a script's call is refused: {scripted:?}");
        h.frames(3);
        assert!(names.lock().unwrap().is_empty(), "no model left the computer");
        assert_eq!(opened(&mut h), None);
        // AllowEasyPrint = 1 leaves it as it was.
        h.app.policy = crate::policy::Policy::from_json(r#"{"AllowEasyPrint": 1}"#);
        crate::policy::enforce(&mut h.app);
        assert!(available(&h.app));
    }

    #[test]
    fn the_first_upload_asks_and_nothing_goes_before_the_answer() {
        let (mut h, names) = harness(Ok("https://www.printables.com/slice?f=1".into()));
        h.app.start("file.open_in_easyprint");
        h.frames(2);
        h.step(&json!({"widget": "Send"})).unwrap();
        h.frames(3);
        assert!(names.lock().unwrap().is_empty(), "asked first");
        assert!(!h.app.preferences.easyprint_consent);
        h.step(&json!({"widget": "Cancel"})).unwrap();
        assert_eq!(opened(&mut h), None);
        assert!(names.lock().unwrap().is_empty() && h.app.easyprint.ask.is_none());
    }

    #[test]
    fn agreeing_uploads_the_model_and_opens_the_answer_and_the_next_one_does_not_ask() {
        let (mut h, names) = harness(Ok("https://www.printables.com/slice?f=1".into()));
        h.app.start("file.open_in_easyprint");
        h.frames(2);
        h.step(&json!({"widget": "Send"})).unwrap();
        h.frames(3);
        h.step(&json!({"widget": "Upload"})).unwrap();
        assert_eq!(opened(&mut h).as_deref(), Some("https://www.printables.com/slice?f=1"));
        assert!(h.app.preferences.easyprint_consent);
        let names = names.lock().unwrap().clone();
        assert!(names.len() == 1 && names[0].ends_with(".3mf"), "{names:?}");
        // Remembered: the next send goes at once.
        request(&mut h.app, json!({"bodies": ["Body1"]}));
        assert_eq!(opened(&mut h).as_deref(), Some("https://www.printables.com/slice?f=1"));
    }

    /// #24613: a thread that went into the file otherwise than asked for is still named, in a
    /// warning that stays, once the upload has ended: the line of its end replaces the one before.
    #[test]
    fn a_thread_that_went_in_otherwise_is_still_named_when_the_upload_has_ended() {
        let (mut h, _) = harness(Ok("https://www.printables.com/slice?f=1".into()));
        h.app.preferences.easyprint_consent = true;
        h.app.run("solid.cylinder", json!({"base": [30, 0, 0], "radius": 10.6, "height": 30, "body_name": "Pipe", "operation": "new"})).unwrap();
        let taper = json!({"face": [40.6, 0, 10], "designation": "1/2-14 NPT", "length": 12, "from": [40.6, 0, 0], "name": "Taper"});
        h.app.run("solid.thread", taper).unwrap();
        request(&mut h.app, json!({"bodies": ["Pipe"], "model_threads": "all", "thread_clearance": 0.2}));
        assert!(opened(&mut h).is_some());
        let (text, stays) = status(&h);
        assert!(stays && text.contains("Threads of the design modeled for the file: 1\nTaper is written at its own size"), "{text}");
        // The next model, without a choice of threads, says nothing of them.
        request(&mut h.app, json!({"bodies": ["Body1"]}));
        assert!(opened(&mut h).is_some());
        assert!(!status(&h).0.contains("Threads"), "{:?}", status(&h));
    }

    #[test]
    fn a_failed_upload_is_an_error_toast_and_opens_nothing() {
        let (mut h, _) = harness(Err("EasyPrint answered HTTP 500".into()));
        h.app.preferences.easyprint_consent = true;
        request(&mut h.app, json!({"bodies": ["Body1"]}));
        assert_eq!(opened(&mut h), None);
        let (text, error) = status(&h);
        assert!(error && text.contains("HTTP 500"), "{text}");
        // It can be tried again: the failure ended the upload.
        request(&mut h.app, json!({"bodies": ["Body1"]}));
        h.frames(2);
        assert!(status(&h).0.contains("HTTP 500"));
    }

    /// #24613: what an upload that failed said of its threads is not said of the next one, also when
    /// that is started by the command and not by the menu.
    #[test]
    fn a_failed_upload_leaves_no_word_of_its_threads_for_the_next() {
        let (mut h, _) = harness(Err("EasyPrint answered HTTP 500".into()));
        h.app.preferences.easyprint_consent = true;
        h.app.run("solid.cylinder", json!({"base": [30, 0, 0], "radius": 3, "height": 16, "body_name": "Stud", "operation": "new"})).unwrap();
        h.app.run("solid.thread", json!({"face": [33, 0, 8], "designation": "M6", "length": 10, "from": [33, 0, 0], "name": "Thread"})).unwrap();
        request(&mut h.app, json!({"bodies": ["Stud"], "model_threads": "all"}));
        assert!(status(&h).0.contains("Threads"), "{:?}", status(&h));
        assert_eq!(opened(&mut h), None);
        h.app.services.easyprint_upload = Some(Arc::new(|_, _, done| done.send(Ok("https://www.printables.com/slice?f=2".into())).unwrap()));
        install(&mut h.app);
        h.app.run("file.open_in_easyprint", json!({"bodies": ["Body1"], "consent": true})).unwrap();
        assert!(opened(&mut h).is_some());
        assert!(!status(&h).0.contains("Threads"), "{:?}", status(&h));
    }

    /// (#38017 review) The end of an upload, good or bad, leaves an unread warning about a newer file
    /// below its own line. Before, it took the warning's place.
    #[test]
    fn the_end_of_an_upload_leaves_the_unread_warning_of_a_newer_file() {
        for (answer, own) in [(Ok("https://www.printables.com/slice?f=1".into()), "EasyPrint"), (Err("HTTP 500".into()), "HTTP 500")] {
            let (mut h, _) = harness(answer);
            h.app.preferences.easyprint_consent = true;
            h.app.run("file.open_in_easyprint", json!({"bodies": ["Body1"], "consent": true})).unwrap();
            let warning = "Beta is written at its own size, without the clearance: it seals along its taper";
            crate::dialogs_save_mesh::report(&mut h.app, &json!({"path": "/tmp/newer.3mf", "modelled_threads": 1, "warnings": [warning]}));
            let newer = status(&h).0;
            assert!(newer.contains("Beta"), "{newer}");
            tick(&mut h.app, &egui::Context::default());
            let (text, stays) = status(&h);
            assert!(stays && text.contains(own) && text.ends_with(&format!("\n{newer}")), "{text}");
            assert!(h.app.status_sticky_at.is_some(), "it must not go unread");
        }
    }

    #[test]
    fn nothing_selected_or_no_host_is_an_error_and_uploads_nothing() {
        let (mut h, names) = harness(Ok("https://www.printables.com/slice".into()));
        h.app.preferences.easyprint_consent = true;
        request(&mut h.app, json!({"bodies": ["Nope"]}));
        assert_eq!(opened(&mut h), None);
        assert!(status(&h).1 && names.lock().unwrap().is_empty());
        let mut bare = Harness::new();
        assert!(!available(&bare.app));
        bare.app.start("file.open_in_easyprint");
        bare.frames(2);
        assert!(bare.app.dialog.is_none() && status(&bare).1, "unavailable, with a reason");
    }

    #[test]
    fn the_row_makes_a_command_without_a_slicer_and_a_browser_has_only_that_row() {
        let (mut h, _) = harness(Ok("https://www.printables.com/slice".into()));
        assert!(crate::dialogs_save_mesh::available(&h.app), "no program dialog, but EasyPrint");
        h.app.start("file.open_in_easyprint");
        h.frames(2);
        let Some(crate::dialogs::Kind::SaveMesh(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no dialog") };
        let input = crate::selection::SelInput {
            items: vec![solidcraft_engine::Sel::Body { name: "Body1".into() }],
            ..crate::selection::SelInput::new("Bodies", crate::selection::BODIES, true)
        };
        let (id, p) = crate::dialogs_save_mesh::commands(k, &[input]).unwrap().remove(0);
        assert_eq!((id.as_str(), p.get("slicer"), p["format"].as_str()), ("file.open_in_easyprint", None, Some("3mf")));
    }
}
