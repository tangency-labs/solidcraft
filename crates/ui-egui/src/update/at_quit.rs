//! Quitting the last SolidCraft window leaves the installation free for an update.
//!
//! Programs the window did not start keep running from the installation after it closes: the MCP
//! servers AI apps keep, a command-line run, and on macOS the Quick Look extensions the system
//! keeps for Finder. An updater that replaces SolidCraft's files then can't (the ArtCraft Launcher,
//! a dragged disk image), and most people don't know how to end them. So once a quit is answered
//! (unsaved designs saved or discarded), the window looks for them before it closes, on a thread
//! of its own (others.rs):
//!
//! - the Quick Look extensions are always ended: they hold nothing, and the system starts them
//!   again when Finder next asks;
//! - when an update waits (a newer version is known, from the update check that also runs for a
//!   launcher's copy, or one is ready to install), the MCP servers waiting for a call are ended
//!   too, and the programs at work are asked about: End them and quit, or Leave them running.
//!   Without an update, nothing needs the installation free, so they are left to the AI apps.
//!
//! An export the quit waits for is written first; the look and the question come after it.
//!
//! Nothing is done while another SolidCraft window runs from the installation, for a quit the
//! system asked for (shutdown, SIGTERM: nobody answers), on the way to a restart or an installer
//! (the hand-off closed them already), or where the installation isn't one an updater replaces
//! in place (a build of one's own, an AppImage, a system package; see [`root`]). A quit the
//! control channel asks for without prompts (`app.quit {ask: false}`) asks nothing here either:
//! the programs at work are left running.
//!
//! The ending runs as the window closes; the host waits for it ([`take_ending`]), as it waits for
//! the agents' helpers.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use super::others;
use super::{InstallKind, SolveApp};
use crate::ui_kit;

/// How long the look may take before the window closes without it.
const LOOK_LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
enum Step {
    /// No quit yet, or not one this looks at.
    #[default]
    Waiting,
    /// Looking for the other programs, since when.
    Looking(Receiver<Option<others::AtQuit>>, Instant),
    /// Asking about the programs at work.
    Asking(others::AtQuit),
    /// Decided: the window may close.
    Done,
}

/// What quitting does about the other programs from this installation (`app.updater.at_quit`).
#[derive(Default)]
pub struct AtQuit {
    step: Step,
    /// The installation an updater replaces in place, looked up at the first frame ([`root`]):
    /// Some(None) when there is none.
    root: Option<Option<PathBuf>>,
    /// The quit was asked for without prompts: nothing is asked here.
    pub unattended: bool,
    /// The ending under way, for the host to wait on.
    ending: Option<std::thread::JoinHandle<()>>,
}

/// The installation an updater replaces in place, which a program running from it holds: the
/// macOS app bundle, the Windows folder (installer, portable, standalone `.exe`, a launcher's
/// copy), or an unpacked Linux `.tar.gz`. None for the others: a build of one's own and the
/// browser app have no updater, an AppImage's programs each run from a mount of their own, and
/// the system's package manager replaces a package's files while they run.
pub fn root(kind: &InstallKind, exe: &Path) -> Option<PathBuf> {
    match kind {
        InstallKind::MacApp(_) => super::app_bundle(exe),
        InstallKind::WindowsMsi
        | InstallKind::WindowsMsiPerUser
        | InstallKind::WindowsPortable
        | InstallKind::WindowsExe
        | InstallKind::LinuxTarball => exe.parent().map(Path::to_path_buf),
        _ => None,
    }
}

/// Whether this quit looks for the other programs at all.
fn looks(app: &SolveApp) -> bool {
    !cfg!(target_arch = "wasm32")
        && super::self_updates()
        && app.quit_requested
        // Answered by the user or the control channel; not the system's own quit.
        && app.docs.quit_chosen
        // A restart or an installer is next: the hand-off has closed them already.
        && app.updater.launch.is_none()
        && app.updater.at_quit.root.as_ref().is_some_and(Option::is_some)
        // Without an update waiting only the Quick Look extensions are ended, and only macOS has
        // them: elsewhere there is nothing to look for, and the quit stays instant.
        && (cfg!(target_os = "macos") || update_waits(app))
}

/// Whether an update waits: a newer version is known (SolidCraft's own check, which also runs
/// for a launcher's copy), or one is ready to install.
fn update_waits(app: &SolveApp) -> bool {
    super::offered_or_newer(app).is_some() || matches!(app.updater.installed, Some(Ok(_)))
}

/// Whether the window may close: the look is done, or this quit doesn't look.
pub fn settled(app: &SolveApp) -> bool {
    match app.updater.at_quit.step {
        Step::Done => true,
        Step::Waiting => !looks(app),
        Step::Looking(..) | Step::Asking(_) => false,
    }
}

/// Per frame: look once a quit is answered, and act on what was found.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if app.updater.at_quit.root.is_none() {
        let kind = app.updater.kind().clone();
        // A unit test's program is no installation: it never looks at the real ones.
        let root = if cfg!(test) { None } else { std::env::current_exe().ok().and_then(|exe| root(&kind, &exe)) };
        app.updater.at_quit.root = Some(root);
    }
    // An export still being written comes first: until it is done nothing is asked, so Escape
    // can't answer here and cancel the export at once, and nothing is ended.
    if !app.quit_requested || app.quit_waits_for_export() {
        // A quit called off before it was decided starts over next time.
        if matches!(app.updater.at_quit.step, Step::Looking(..) | Step::Asking(_)) {
            app.updater.at_quit.step = Step::Waiting;
        }
        return;
    }
    match &app.updater.at_quit.step {
        Step::Waiting if looks(app) => start_looking(app),
        // A quit without prompts arrived while the question was open: nobody answers it.
        Step::Asking(_) if app.updater.at_quit.unattended => answer(app, Answer::Leave),
        Step::Looking(rx, since) => {
            let found = match rx.try_recv() {
                Ok(found) => found,
                Err(TryRecvError::Empty) if since.elapsed() < LOOK_LIMIT => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    return;
                }
                Err(_) => {
                    log::warn!("quit: the other SolidCraft programs could not be listed in time; quitting without");
                    None
                }
            };
            decide(app, found);
            if matches!(app.updater.at_quit.step, Step::Asking(_)) {
                // Quit from the Dock or the taskbar while another app had the focus: the
                // question is only seen once the window comes forward.
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        _ => {}
    }
}

/// A close nobody chose (shutdown, SIGTERM, a lost graphics device): nobody can answer, so a
/// question waiting is dropped and everything is left running.
pub fn system_quit(app: &mut SolveApp) {
    if !matches!(app.updater.at_quit.step, Step::Done) {
        app.updater.at_quit.step = Step::Done;
    }
}

fn start_looking(app: &mut SolveApp) {
    let Some(Some(root)) = app.updater.at_quit.root.clone() else { return };
    let waits = update_waits(app);
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("quit-find-others".into()).spawn(move || {
        let reports = solidcraft_engine::io::at_work::read();
        let found = others::find(&solidcraft_engine::io::processes::list(), std::process::id(), &root, &reports);
        let _ = tx.send(others::at_quit(&found, waits));
    });
    app.updater.at_quit.step = match spawned {
        Ok(_) => Step::Looking(rx, Instant::now()),
        Err(e) => {
            log::warn!("quit: cannot look for other SolidCraft programs: {e}");
            Step::Done
        }
    };
}

/// Act on what the look found: end what holds nothing, and ask about the programs at work.
pub fn decide(app: &mut SolveApp, found: Option<others::AtQuit>) {
    let Some(found) = found else {
        app.updater.at_quit.step = Step::Done;
        return;
    };
    if found.ask.is_empty() || app.updater.at_quit.unattended {
        end(app, ending(found, Answer::Leave));
    } else {
        log::info!("quit: still at work from this installation: {}", others::describe(&found.ask));
        app.updater.at_quit.step = Step::Asking(found);
    }
}

/// What a quit ends, by how: `guarded` are asked to stop and stop only if they still hold
/// nothing (the Quick Look extensions, and the servers that read as idle: one that has started a
/// call since is never signalled); `consented` are the programs the question named, which the
/// user agreed to end.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ending {
    pub guarded: Vec<others::Other>,
    pub consented: Vec<others::Other>,
}

/// What `answer` ends of what the look `found`. Only what the question named is ever ended
/// with consent: a server that read as idle stays guarded even after End them and quit.
pub fn ending(found: others::AtQuit, answer: Answer) -> Ending {
    match answer {
        Answer::End => Ending { guarded: found.end, consented: found.ask },
        Answer::Leave => Ending { guarded: found.end, consented: Vec::new() },
    }
}

/// End what `ending` holds as the window closes.
fn end(app: &mut SolveApp, ending: Ending) {
    app.updater.at_quit.step = Step::Done;
    if ending.guarded.is_empty() && ending.consented.is_empty() {
        return;
    }
    log::info!("quit: ending {}", others::describe(&[ending.guarded.as_slice(), ending.consented.as_slice()].concat()));
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.updater.at_quit.ending = crate::worker::spawn_or_run("quit-end-others", move || {
            let mut still = others::close(&ending.guarded, false, &others::system());
            still.extend(others::close(&ending.consented, true, &others::system()));
            if !still.is_empty() {
                log::info!("quit: still running from this installation: {}", others::describe(&still));
            }
        });
    }
    // The browser app has no other programs to end ([`looks`] never starts there).
    #[cfg(target_arch = "wasm32")]
    let _ = ending;
}

/// What the user answered about the programs at work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// End them and quit.
    End,
    /// Leave them running (and quit).
    Leave,
}

/// Quit with `answer` about the programs at work.
pub fn answer(app: &mut SolveApp, answer: Answer) {
    let Step::Asking(found) = std::mem::take(&mut app.updater.at_quit.step) else { return };
    end(app, ending(found, answer));
}

/// The question about the programs at work, while it waits.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Step::Asking(found) = &app.updater.at_quit.step else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let detail = tr!("update.quit_at_work", what = &others::describe(&found.ask));
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_quit_at_work"), "status_warning", tr!("update.quit_at_work_title"))
        .tone(ui_kit::Tone::Warning)
        .actions(tr!("update.quit_end_them"), tr!("update.quit_leave_them"), None)
        .selected(ui_kit::Action::Cancel)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &detail, ui_kit::Text::Report("quit_at_work", false));
        });
    let mut chosen = match action {
        ui_kit::Action::Ok => Some(Answer::End),
        ui_kit::Action::Cancel => Some(Answer::Leave),
        ui_kit::Action::None if closed => Some(Answer::Leave),
        _ => None,
    };
    // Escape leaves them running: nothing is stopped without a click that says so.
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        chosen = Some(Answer::Leave);
        app.esc_handled = true;
    }
    if let Some(chosen) = chosen {
        answer(app, chosen);
    }
}

/// For the host, as the window closes: the ending under way, to wait for.
pub fn take_ending(app: &mut SolveApp) -> Option<std::thread::JoinHandle<()>> {
    app.updater.at_quit.ending.take()
}

/// For tests: the installation this quit looks at.
#[cfg(test)]
pub(crate) fn set_root(app: &mut SolveApp, root: Option<PathBuf>) {
    app.updater.at_quit.root = Some(root);
}

/// For tests: whether the question waits.
#[cfg(test)]
pub(crate) fn asking(app: &SolveApp) -> bool {
    matches!(app.updater.at_quit.step, Step::Asking(_))
}
