//! Two writers on one design (#5467): the desktop app keeps a lock file next to every design it
//! has open (`solidcraft_engine::io::design_lock`), says so when a design it opens is open in
//! another SolidCraft (on another computer, or in another window here), and asks before a Save
//! replaces a file that another program or computer changed since it was opened.
//!
//! Only interactive actions ask. A control-channel or script `doc.open` opens and reports
//! `open_elsewhere` in its result; a programmatic `file.save` over a changed file is refused with
//! an error until it passes `overwrite: true`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;
use solidcraft_engine::io::design_lock::{self, Lock};

use crate::SolveApp;
use crate::file_load::Request;
use crate::ui_kit;

/// The lock files this app holds, one per open design file (the desktop app turns them on).
#[derive(Default)]
pub struct Locks {
    /// Each locked design's file, and when it was opened (Unix seconds).
    held: BTreeMap<String, u64>,
    /// When the locks were last written again.
    refreshed: u64,
    /// The thread that writes and removes the lock files, started with the first one. Each lock
    /// is a flushed write and a rename next to its design, which a synced or network folder or an
    /// antivirus can make last up to seconds: the window does not wait for them.
    writer: Option<Writer>,
}

/// The lock thread and the way to it. It does its jobs one at a time in the order they came, so
/// a lock written and then removed (its design closed, the app closing) ends removed, and one
/// removed and then written (closed and opened again) ends written.
struct Writer {
    jobs: std::sync::mpsc::Sender<Job>,
    thread: std::thread::JoinHandle<()>,
}

/// A change to a lock file.
enum Job {
    /// Write this app's lock on the design at `path`, opened at `opened` and refreshed at `now`,
    /// unless another app holds the design at `now`.
    Write { path: String, opened: u64, now: u64 },
    /// Remove this app's lock on the design at the path; another app's lock stays.
    Remove(String),
    /// Answer once every job before this one is done.
    #[cfg(test)]
    Settled(std::sync::mpsc::Sender<()>),
}

impl Job {
    fn run(self) {
        match self {
            Job::Write { path, opened, now } => {
                let file = std::path::Path::new(&path);
                // Opened anyway while another app holds it: its lock stays until it goes stale.
                if design_lock::held_elsewhere(file, now).is_none() {
                    let _ = design_lock::write(file, &Lock { refreshed: now, ..Lock::mine(opened) });
                }
            }
            Job::Remove(path) => design_lock::remove(std::path::Path::new(&path)),
            #[cfg(test)]
            Job::Settled(done) => {
                let _ = done.send(());
            }
        }
    }
}

impl Locks {
    /// Hand `job` to the lock thread, starting it the first time. Where no thread can be started,
    /// or it has gone, the job is done here, as before.
    fn send(&mut self, job: Job) {
        if self.writer.is_none() {
            let (jobs, queue) = std::sync::mpsc::channel::<Job>();
            match std::thread::Builder::new().name("design-locks".into()).spawn(move || queue.into_iter().for_each(Job::run)) {
                Ok(thread) => self.writer = Some(Writer { jobs, thread }),
                Err(e) => log::warn!("design locks are written on the window thread: {e}"),
            }
        }
        let job = match &self.writer {
            Some(writer) => match writer.jobs.send(job) {
                Ok(()) => return,
                Err(std::sync::mpsc::SendError(job)) => job,
            },
            None => job,
        };
        job.run();
    }

    /// Wait for every job handed over so far, then end the thread.
    fn finish(&mut self) {
        if let Some(Writer { jobs, thread }) = self.writer.take() {
            drop(jobs);
            let _ = thread.join();
        }
    }

    /// Wait for every job handed over so far.
    #[cfg(test)]
    fn settle(&mut self) {
        let (done, wait) = std::sync::mpsc::channel();
        self.send(Job::Settled(done));
        let _ = wait.recv();
    }
}

/// An Open waiting for the answer to "open elsewhere".
pub struct LockPrompt {
    request: Request,
    lock: Lock,
}

/// Keep lock files for the designs this app opens (the desktop app; never the browser or tests).
pub fn start(app: &mut SolveApp) {
    if !cfg!(target_arch = "wasm32") {
        app.locks = Some(Locks::default());
    }
}

/// The design files open in this app that it should hold a lock on: every tab's file, except
/// a design opened read-only (whoever has it open is the one writing it).
fn wanted(app: &SolveApp) -> BTreeSet<String> {
    std::iter::once(&app.session)
        .chain(app.docs.background())
        .filter(|s| !s.read_only)
        .filter_map(|s| s.path.clone())
        .filter(|p| solidcraft_engine::io::is_design_path(p))
        .collect()
}

/// Take a lock for each design just opened or saved under a new name, drop the ones no longer
/// open, and write them all again every [`design_lock::REFRESH_SECS`], on the lock thread. A lock
/// that can't be written (a read-only folder) is no reason to stop anything: the design stays open
/// without one.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if app.locks.is_none() {
        return;
    }
    let wanted = wanted(app);
    let Some(locks) = app.locks.as_mut() else { return };
    let now = design_lock::now_secs();
    let refresh = now.saturating_sub(locks.refreshed) >= design_lock::REFRESH_SECS;
    if refresh {
        locks.refreshed = now;
    }
    let mut gone = Vec::new();
    locks.held.retain(|path, _| {
        let keep = wanted.contains(path);
        if !keep {
            gone.push(path.clone());
        }
        keep
    });
    for path in gone {
        locks.send(Job::Remove(path));
    }
    for path in wanted {
        let new = !locks.held.contains_key(&path);
        let opened = *locks.held.entry(path.clone()).or_insert(now);
        if new || refresh {
            locks.send(Job::Write { path, opened, now });
        }
    }
    if !locks.held.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_secs(design_lock::REFRESH_SECS));
    }
}

/// The app is closing: its locks go. The writes still waiting on the lock thread are done first,
/// so none of them puts a lock back once it is removed.
pub fn close(app: &mut SolveApp) {
    if let Some(mut locks) = app.locks.take() {
        for path in std::mem::take(&mut locks.held).into_keys() {
            locks.send(Job::Remove(path));
        }
        locks.finish();
    }
}

/// Back in the window: a design that is read-only only because its file was read-only on disk can be
/// saved again if the file can by now (#42728). The files are looked at on a thread of their own,
/// because a shared folder can be slow or away.
pub(crate) fn recheck_on_focus(app: &mut SolveApp, ctx: &egui::Context) {
    // An answer from the check thread lands here, on the window thread.
    if let Some(answer) = app.writable_check.take() {
        match answer.try_recv() {
            Ok(writable) => land_writable(app, &writable),
            Err(std::sync::mpsc::TryRecvError::Empty) => app.writable_check = Some(answer),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
    }
    let focused = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true))));
    if !focused || app.writable_check.is_some() {
        return;
    }
    let mut paths: Vec<String> =
        std::iter::once(&app.session).chain(app.docs.background()).filter(|s| s.read_only_on_disk).filter_map(|s| s.path.clone()).collect();
    paths.sort();
    paths.dedup();
    if paths.is_empty() {
        return;
    }
    let (answer, waiting) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new().name("read-only-check".into()).spawn(move || {
        let now = design_lock::now_secs();
        let writable: Vec<String> = paths.into_iter().filter(|p| design_lock::writable_again(std::path::Path::new(p), now)).collect();
        let _ = answer.send(writable);
        ctx.request_repaint();
    });
    if spawned.is_ok() {
        app.writable_check = Some(waiting);
    }
}

/// Let the open designs whose files are in `writable` be saved again.
fn land_writable(app: &mut SolveApp, writable: &[String]) {
    let listed = |s: &solidcraft_engine::Session| s.read_only_on_disk && s.path.as_deref().is_some_and(|p| writable.iter().any(|w| w == p));
    let shown_again = listed(&app.session) && app.session.end_read_only_on_disk();
    for slot in app.docs.background_mut() {
        if listed(&slot.session) {
            slot.session.end_read_only_on_disk();
        }
    }
    if shown_again {
        say_writable_again(app);
    }
}

/// Say in the status line that the shown design can be saved to its file again.
pub(crate) fn say_writable_again(app: &mut SolveApp) {
    app.set_status(tr!("document.writable_again").to_string(), false);
}

/// Look at the shown design's file now, if the design is read-only only because of it (#42728): for
/// a Save, and for a question about its state, which can't wait for [`recheck_on_focus`].
pub(crate) fn recheck_shown(app: &mut SolveApp) {
    if app.session.recheck_read_only() {
        say_writable_again(app);
    }
}

/// Before an interactive Open of a design: when another SolidCraft has it open, hold the request
/// and ask (`None`); otherwise hand it back to be opened. Insert Design only reads the file, and a
/// read-only open (`solidcraft --read-only`) never writes it, so neither asks.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn check_open(app: &mut SolveApp, request: Request) -> Option<Request> {
    if app.locks.is_none()
        || request.reply.is_some()
        || request.kind == crate::file_load::Kind::InsertDesign
        || request.options.get("read_only").and_then(serde_json::Value::as_bool) == Some(true)
        || !solidcraft_engine::io::is_design_path(&request.path)
    {
        return Some(request);
    }
    match design_lock::held_elsewhere(std::path::Path::new(&request.path), design_lock::now_secs()) {
        Some(lock) => {
            app.lock_prompts.push(LockPrompt { request, lock });
            None
        }
        None => Some(request),
    }
}

/// The file name a prompt names.
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

/// The "open elsewhere" and "changed on disk" questions, when one is waiting.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    show_lock_prompt(app, ctx);
    show_disk_prompt(app, ctx);
}

fn show_lock_prompt(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(prompt) = app.lock_prompts.first() else { return };
    let name = file_name(&prompt.request.path);
    let lock = &prompt.lock;
    let who = if lock.user.is_empty() { lock.host.clone() } else { format!("{} ({})", lock.host, lock.user) };
    let title = tr!("document.open_elsewhere", name = &name);
    let detail = tr!("document.open_elsewhere_detail", name = &name, who = &who, when = &crate::recovery_ui::ago(lock.opened), app = &lock.app);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_open_elsewhere"), "status_warning", &title)
        .tone(ui_kit::Tone::Warning)
        .actions(tr!("document.open_read_only"), tr!("ui.cancel"), Some(tr!("document.open_anyway")))
        .selected(ui_kit::Action::Ok)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &detail, ui_kit::Text::Report("open_elsewhere", false));
        });
    let mut answer = match action {
        ui_kit::Action::Ok => Some(LockAnswer::ReadOnly),
        ui_kit::Action::Apply => Some(LockAnswer::Anyway),
        ui_kit::Action::Cancel => Some(LockAnswer::Cancel),
        ui_kit::Action::None if closed => Some(LockAnswer::Cancel),
        ui_kit::Action::None => None,
    };
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        answer = Some(LockAnswer::Cancel);
        app.esc_handled = true;
    }
    if let Some(a) = answer {
        answer_lock(app, a);
    }
}

/// What "open elsewhere" was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockAnswer {
    ReadOnly,
    Anyway,
    Cancel,
}

/// Act on the "open elsewhere" answer.
pub fn answer_lock(app: &mut SolveApp, answer: LockAnswer) {
    if app.lock_prompts.is_empty() {
        return;
    }
    let LockPrompt { mut request, .. } = app.lock_prompts.remove(0);
    match answer {
        LockAnswer::ReadOnly => {
            request.options.insert("read_only".into(), json!(true));
            reopen(app, request);
        }
        LockAnswer::Anyway => reopen(app, request),
        LockAnswer::Cancel => {}
    }
}

/// Open the held request now that it is answered (without asking again).
fn reopen(app: &mut SolveApp, request: Request) {
    #[cfg(not(target_arch = "wasm32"))]
    let _ = crate::file_load::queue(app, request);
    #[cfg(target_arch = "wasm32")]
    let _ = crate::file_load::begin_request(app, request);
}

/// What "changed on disk" was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskAnswer {
    SaveCopy,
    Overwrite,
    Cancel,
}

fn show_disk_prompt(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.disk_prompt {
        return;
    }
    let name = app.session.path.as_deref().map(file_name).unwrap_or_default();
    let title = tr!("document.changed_on_disk", name = &name);
    let detail = tr!("document.changed_on_disk_detail", name = &name);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_changed_on_disk"), "status_warning", &title)
        .tone(ui_kit::Tone::Warning)
        .actions(tr!("document.save_copy"), tr!("ui.cancel"), Some(tr!("document.overwrite")))
        .selected(ui_kit::Action::Ok)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &detail, ui_kit::Text::Report("changed_on_disk", false));
        });
    let mut answer = match action {
        ui_kit::Action::Ok => Some(DiskAnswer::SaveCopy),
        ui_kit::Action::Apply => Some(DiskAnswer::Overwrite),
        ui_kit::Action::Cancel => Some(DiskAnswer::Cancel),
        ui_kit::Action::None if closed => Some(DiskAnswer::Cancel),
        ui_kit::Action::None => None,
    };
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        answer = Some(DiskAnswer::Cancel);
        app.esc_handled = true;
    }
    if let Some(a) = answer {
        answer_disk(app, a);
    }
}

/// Act on the "changed on disk" answer. A Save answering "save changes?" on close or quit goes on
/// from here as it would have from the Save.
pub fn answer_disk(app: &mut SolveApp, answer: DiskAnswer) {
    if !std::mem::take(&mut app.disk_prompt) {
        return;
    }
    match answer {
        DiskAnswer::SaveCopy => crate::toolbar::save_copy(app),
        DiskAnswer::Overwrite => {
            if !crate::save_job::start(app, "file.save", {
                let mut params = crate::toolbar::provenance_params(app);
                params["overwrite"] = json!(true);
                params
            }) {
                crate::documents::saved_for_close(app);
            }
        }
        DiskAnswer::Cancel => crate::documents::saved_for_close(app),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_engine::Session;
    use std::path::PathBuf;

    /// A folder of its own for one test, and the design files in it (never created: a lock is
    /// written next to its design whether the file is there or not).
    fn folder(name: &str, designs: usize) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("solidcraft-locks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files = (0..designs).map(|i| dir.join(format!("design-{i}.sc"))).collect();
        (dir, files)
    }

    /// An app keeping locks, with each file open in a tab.
    fn app_with(files: &[PathBuf]) -> SolveApp {
        let mut app = SolveApp::new(Session::default(), Default::default());
        start(&mut app);
        app.session.path = Some(files[0].to_string_lossy().into_owned());
        for file in &files[1..] {
            let mut session = Session::default();
            session.path = Some(file.to_string_lossy().into_owned());
            crate::documents::open_tab_behind(&mut app, session).unwrap();
        }
        app
    }

    fn settle(app: &mut SolveApp) {
        app.locks.as_mut().unwrap().settle();
    }

    /// This app's lock as it writes one: opened at `opened`, refreshed at `refreshed`.
    fn mine(opened: u64, refreshed: u64) -> Lock {
        Lock { refreshed, ..Lock::mine(opened) }
    }

    /// The lock thread writes the same locks the window wrote: one per design as it opens, the
    /// same again only when the refresh is due, and removes a design's lock when it closes.
    #[test]
    fn locks_are_written_refreshed_and_removed_as_before() {
        let ctx = egui::Context::default();
        let (dir, files) = folder("same", 3);
        let mut app = app_with(&files);
        tick(&mut app, &ctx);
        settle(&mut app);
        let opened = app.locks.as_ref().unwrap().held[&files[0].to_string_lossy().into_owned()];
        for file in &files {
            assert_eq!(design_lock::read(file), Some(mine(opened, opened)), "{}", file.display());
        }
        // Not due yet: nothing is written again.
        let marked = mine(opened, opened.saturating_sub(1));
        design_lock::write(&files[1], &marked).unwrap();
        tick(&mut app, &ctx);
        settle(&mut app);
        assert_eq!(design_lock::read(&files[1]), Some(marked.clone()), "a frame before the refresh writes nothing");
        // Due: every lock is written again, still opened when it was.
        app.locks.as_mut().unwrap().refreshed = 0;
        tick(&mut app, &ctx);
        settle(&mut app);
        let refreshed = app.locks.as_ref().unwrap().refreshed;
        assert!(refreshed >= opened);
        for file in &files {
            assert_eq!(design_lock::read(file), Some(mine(opened, refreshed)), "{}", file.display());
        }
        // A design closed loses its lock; the others keep theirs.
        app.session.path = None;
        tick(&mut app, &ctx);
        settle(&mut app);
        assert!(!design_lock::lock_path(&files[0]).exists(), "a closed design's lock is removed");
        assert!(design_lock::read(&files[1]).is_some() && design_lock::read(&files[2]).is_some());
        close(&mut app);
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "closing leaves no lock and no temporary file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The lock thread does its jobs in the order the frames gave them: a design opened and closed
    /// again before its lock was written ends with no lock, and one closed and opened again ends
    /// with its lock.
    #[test]
    fn a_design_closed_and_opened_again_ends_as_its_last_frame_left_it() {
        let ctx = egui::Context::default();
        let (dir, files) = folder("order", 2);
        let mut app = app_with(&files);
        let first = files[0].to_string_lossy().into_owned();
        for round in 0..20 {
            tick(&mut app, &ctx);
            app.session.path = None;
            tick(&mut app, &ctx);
            settle(&mut app);
            assert!(!design_lock::lock_path(&files[0]).exists(), "round {round}: opened, then closed");
            app.session.path = Some(first.clone());
            tick(&mut app, &ctx);
            settle(&mut app);
            assert!(design_lock::read(&files[0]).is_some_and(|l| l.is_mine()), "round {round}: closed, then opened");
        }
        close(&mut app);
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "closing leaves no lock and no temporary file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Closing right after the frame that opened the designs, with their writes still waiting on
    /// the lock thread: the writes are done before the locks are removed, so none comes back.
    #[test]
    fn closing_with_writes_still_waiting_leaves_no_lock() {
        let ctx = egui::Context::default();
        for round in 0..5 {
            let (dir, files) = folder(&format!("close-{round}"), 24);
            let mut app = app_with(&files);
            tick(&mut app, &ctx);
            close(&mut app);
            assert!(app.locks.is_none());
            let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
            assert!(left.is_empty(), "round {round}: left behind {left:?}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A design opened anyway while another app holds it keeps that app's lock, through the
    /// refresh and the close; the other designs get this app's.
    #[test]
    fn a_design_open_elsewhere_keeps_the_other_apps_lock() {
        let ctx = egui::Context::default();
        let (dir, files) = folder("elsewhere", 2);
        let now = design_lock::now_secs();
        let other = Lock { host: "WORKSHOP-PC".into(), pid: std::process::id().wrapping_add(1), ..Lock::mine(now) };
        design_lock::write(&files[0], &other).unwrap();
        let mut app = app_with(&files);
        tick(&mut app, &ctx);
        app.locks.as_mut().unwrap().refreshed = 0;
        tick(&mut app, &ctx);
        settle(&mut app);
        assert_eq!(design_lock::read(&files[0]), Some(other.clone()), "the other app's lock stays");
        assert!(design_lock::read(&files[1]).is_some_and(|l| l.is_mine()));
        close(&mut app);
        assert_eq!(design_lock::read(&files[0]), Some(other), "closing removes only this app's locks");
        assert!(!design_lock::lock_path(&files[1]).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
