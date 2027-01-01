//! Autosave ticks and the "Recover unsaved design?" window shown at launch.

use serde_json::json;
use solidcraft_engine::recovery::{self, Autosaver, Entry};
use solidcraft_engine::{Result as EngineResult, Session};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::SolveApp;
use crate::ui_kit;

/// A command that ran at least this long counts as a big operation: autosave right after it.
pub const BIG_OPERATION_MS: f64 = 1500.0;

/// A tab's autosaver has no clock of its own: [`tick`] tells it when its turn has come.
const SHARED_CADENCE: Duration = Duration::MAX;
const MIN_CADENCE_DELAY: Duration = Duration::from_millis(100);

/// Shared settings and cadence; each tab owns its own entry and change tracking.
pub struct Autosaves {
    pub dir: PathBuf,
    pub interval: Duration,
    offer: Offer,
    pub(crate) active: Option<Autosaver>,
    last_at: Instant,
    /// The desktop app's crash restart (`apps/solidcraft/src/watchdog.rs`): every change a design
    /// takes is copied at once (on the autosave worker, one write at a time), and the design files
    /// open are recorded, so a restart after a crash comes back with nothing lost. Off with
    /// autosave off.
    pub keep_current: bool,
    /// What was last recorded of the open designs ([`recovery::record_open_designs`]), and when.
    recorded: Option<(recovery::OpenDesigns, Instant)>,
    /// When a copy last failed to write: copies after every change wait [`COPY_RETRY`] after it.
    copy_failed: Option<Instant>,
    /// When a copy after a change last started: the next one waits [`COPY_GAP`].
    copy_started: Option<Instant>,
    /// Writes the record off the window thread, the latest last.
    #[cfg(not(target_arch = "wasm32"))]
    record_writer: Option<RecordWriter>,
    /// The record last written here (no writer thread) failed.
    record_failed: bool,
    /// Copies of designs no file dialog could save ([`Autosaves::keep_copy`]), by session. Each
    /// holds its lock while the app runs, and its entry stays for the next launch. One is brought
    /// up to date before its design closes or is discarded ([`settle_kept_copy`]).
    kept: Vec<(u64, Autosaver)>,
}

/// The thread that writes the record of open designs ([`Autosaves::record`]), and removes it when
/// the app closes, so neither waits on the recovery folder on the window thread.
#[cfg(not(target_arch = "wasm32"))]
struct RecordWriter {
    send: std::sync::mpsc::Sender<Option<recovery::OpenDesigns>>,
    /// Its last write failed: the record is sent again after [`RECORD_RETRY`] (the writer wakes the
    /// window for it).
    failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Ends (disconnects) when the thread does.
    done: std::sync::mpsc::Receiver<()>,
}

#[cfg(not(target_arch = "wasm32"))]
impl RecordWriter {
    /// `None` sent: the app is closing; the record goes and the thread ends.
    fn start(dir: PathBuf, ctx: Option<egui::Context>) -> Option<RecordWriter> {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (send, receive) = std::sync::mpsc::channel::<Option<recovery::OpenDesigns>>();
        let (ended, done) = std::sync::mpsc::channel::<()>();
        let failed = std::sync::Arc::new(AtomicBool::new(false));
        let failed_w = failed.clone();
        let started = std::thread::Builder::new().name("recovery record".into()).spawn(move || {
            let _ended = ended;
            while let Ok(mut next) = receive.recv() {
                // Only the latest of those waiting matters.
                while let Ok(newer) = receive.try_recv() {
                    next = newer;
                }
                let Some(open) = next else {
                    recovery::forget_open_designs(&dir);
                    return;
                };
                let written = recovery::record_open_designs(&dir, &open);
                if let Err(e) = &written {
                    log::warn!("recovery: open designs not recorded: {e}");
                    if let Some(ctx) = &ctx {
                        ctx.request_repaint_after_for(RECORD_RETRY, egui::ViewportId::ROOT);
                    }
                }
                failed_w.store(written.is_err(), Ordering::SeqCst);
            }
        });
        started.ok().map(|_| RecordWriter { send, failed, done })
    }

    /// The app is closing: the record goes, after any write under way; closing waits for that at
    /// most [`RECORD_CLOSE_WAIT`] (a stuck folder must not stall the close).
    fn close(self) {
        let _ = self.send.send(None);
        drop(self.send);
        let _ = self.done.recv_timeout(RECORD_CLOSE_WAIT);
    }
}

/// After a copy fails, copies after every change wait this long (the cadence still runs).
const COPY_RETRY: Duration = Duration::from_secs(30);
/// Copies after changes start at most this often: a drag or a scrub that changes the design on
/// every frame writes a copy every so often, not one after another.
const COPY_GAP: Duration = Duration::from_millis(200);
/// A running app rewrites its record at least this often ([`recovery::prune_open_designs`]).
const RECORD_REFRESH: Duration = Duration::from_secs(86_400);
/// A record that failed to write is sent again after this long.
const RECORD_RETRY: Duration = Duration::from_secs(5);
/// How long closing waits for a record write under way (a stuck folder must not stall the close).
#[cfg(not(target_arch = "wasm32"))]
const RECORD_CLOSE_WAIT: Duration = Duration::from_secs(2);

impl Autosaves {
    /// Record `open`, off the window thread, when it differs from the last record, that is a day
    /// old, or its write failed (again after [`RECORD_RETRY`]). Returns when to look again for a
    /// retry, if one waits.
    fn record(&mut self, open: recovery::OpenDesigns, ctx: &egui::Context) -> Option<Duration> {
        #[cfg(not(target_arch = "wasm32"))]
        let failed = self.record_failed || self.record_writer.as_ref().is_some_and(|w| w.failed.load(std::sync::atomic::Ordering::SeqCst));
        #[cfg(target_arch = "wasm32")]
        let failed = {
            let _ = ctx;
            self.record_failed
        };
        if let Some((last, at)) = &self.recorded {
            let since = at.elapsed();
            if failed && since < RECORD_RETRY {
                return Some(RECORD_RETRY - since);
            }
            if !failed && *last == open && since < RECORD_REFRESH {
                return None;
            }
        }
        self.recorded = Some((open.clone(), Instant::now()));
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(w) = &self.record_writer {
                w.failed.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            if self.record_writer.is_none() {
                self.record_writer = RecordWriter::start(self.dir.clone(), Some(ctx.clone()));
            }
            if self.record_writer.as_ref().is_some_and(|w| w.send.send(Some(open.clone())).is_ok()) {
                self.record_failed = false;
                return None;
            }
        }
        // No writer thread: written here, and tried again after a failure.
        self.record_failed =
            recovery::record_open_designs(&self.dir, &open).map_err(|e| log::warn!("recovery: open designs not recorded: {e}")).is_err();
        self.record_failed.then_some(RECORD_RETRY)
    }
}

impl Autosaves {
    /// Keep a second copy of `session`, under an entry of its own that closing its tab or Don't
    /// Save does not discard: for a design that no file dialog can be made to save.
    pub(crate) fn keep_copy(&mut self, session: &Session) -> EngineResult<()> {
        if let Some((_, copy)) = self.kept.iter_mut().find(|(uid, _)| *uid == session.uid) {
            copy.save(session)?;
            return Ok(());
        }
        let mut copy = Autosaver::new(&self.dir, SHARED_CADENCE)?;
        copy.save(session)?;
        self.kept.push((session.uid, copy));
        Ok(())
    }

    /// `session`'s tab is closing, or its unsaved changes are about to be discarded. A design that
    /// has been saved to a file of its own needs its copy no more; any other leaves the copy
    /// holding the design as it is now.
    fn settle_copy(&mut self, session: &Session) -> EngineResult<()> {
        let Some(i) = self.kept.iter().position(|(uid, _)| *uid == session.uid) else { return Ok(()) };
        if has_own_file(session) {
            self.kept.remove(i).1.discard();
        } else if session.is_dirty()
            && let Some((_, copy)) = self.kept.get_mut(i)
        {
            // A clean design is not written: that would delete the copy.
            copy.save(session)?;
        }
        Ok(())
    }

    /// Save the active design immediately, including when taking over a recovered entry.
    pub fn save(&mut self, session: &Session) -> EngineResult<bool> {
        save_slot(&self.dir, &mut self.active, session, true, None)
    }

    /// Save a background tab's design now, under that tab's own autosaver. A recovered design
    /// that lands behind keeps an entry of its own before the recovery entry it came from goes.
    pub(crate) fn save_background(&mut self, slot: &mut crate::documents::DocSlot) -> EngineResult<bool> {
        save_slot(&self.dir, &mut slot.autosave, &slot.session, true, None)
    }
}

/// Bring one tab's autosave up to date. `due`: its turn has come. With a UI context, a
/// worker writes the design and wakes the window when done. Save, close and shutdown
/// pass no context and wait for the write.
fn save_slot(dir: &Path, slot: &mut Option<Autosaver>, session: &Session, due: bool, ctx: Option<&egui::Context>) -> EngineResult<bool> {
    // Clean tabs need no serialization or entry, even between scheduled saves.
    if !session.is_dirty() {
        if let Some(mut a) = slot.take() {
            // Rebase the active crash journal before deleting the autosave it may refer to.
            a.save(session)?;
            a.discard();
        }
        return Ok(false);
    }
    if !due && !slot.as_ref().is_some_and(Autosaver::has_pending_write) {
        return Ok(false);
    }
    if slot.is_none() {
        *slot = Some(Autosaver::new(dir, SHARED_CADENCE)?);
    }
    let Some(a) = slot.as_mut() else { return Ok(false) };
    if let Some(ctx) = ctx {
        let ctx = ctx.clone();
        a.tick_with_wake(session, due, move || ctx.request_repaint_of(egui::ViewportId::ROOT))
    } else {
        a.save(session)
    }
}

/// Whether File > Save writes `session` with no dialog. A read-only design has a path, but its
/// changes are not in that file.
pub(crate) fn has_own_file(session: &Session) -> bool {
    session.path.is_some() && !session.read_only
}

/// [`Autosaves::settle_copy`] for the open design `uid`. False, with why in the status bar, when
/// the copy could not be written: the design must then stay open.
pub(crate) fn settle_kept_copy(app: &mut SolveApp, uid: u64) -> bool {
    if !app.autosave.as_ref().is_some_and(|a| a.kept.iter().any(|(kept, _)| *kept == uid)) {
        return true;
    }
    // The copy has the part where a release still computing puts it.
    if app.session.uid == uid {
        crate::joint_drag::land(app);
    } else if let Some(Err(e)) = app.docs.background_slot_mut(uid).map(crate::joint_drag::land_behind) {
        log::warn!("a dragged part went back: {e}");
    }
    let Some(a) = app.autosave.as_mut() else { return true };
    let Some(session) = app.docs.background().chain([&app.session]).find(|s| s.uid == uid) else { return true };
    let Err(error) = a.settle_copy(session) else { return true };
    let message = format!("{} {error}", tr!(app, "file.picker_keep_open"));
    app.set_status(message, true);
    false
}

/// The designs in the copies [`Autosaves::keep_copy`] made, as they would be offered back.
#[cfg(test)]
pub(crate) fn kept_copies(app: &SolveApp) -> Vec<solidcraft_engine::doc::Document> {
    let Some(a) = app.autosave.as_ref() else { return Vec::new() };
    a.kept.iter().filter_map(|(_, copy)| recovery::load(&a.dir, &copy.id).ok()).map(|(doc, _)| doc).collect()
}

/// A design saved to a file of its own since [`Autosaves::keep_copy`] needs its copy no more.
fn drop_saved_copies(app: &mut SolveApp) {
    let Some(a) = app.autosave.as_mut() else { return };
    if a.kept.is_empty() {
        return;
    }
    for session in app.docs.background().chain([&app.session]) {
        if has_own_file(session)
            && let Some(i) = a.kept.iter().position(|(uid, _)| *uid == session.uid)
        {
            a.kept.remove(i).1.discard();
        }
    }
}

/// Autosave every open design on the shared cadence, or a tab after its big operation.
/// Returns the next cadence delay. In-flight writes wake the window when they finish.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) -> Option<Duration> {
    let big = std::mem::take(&mut app.big_operation);
    drop_saved_copies(app);
    let a = app.autosave.as_mut()?;
    let now = Instant::now();
    let elapsed = now.duration_since(a.last_at);
    let interval = if a.interval.is_zero() { Duration::ZERO } else { a.interval.max(MIN_CADENCE_DELAY) };
    let due = elapsed >= interval;
    if due {
        a.last_at = now;
    }
    let until_due = interval.saturating_sub(if due { Duration::ZERO } else { elapsed }).max(MIN_CADENCE_DELAY);
    let cadence_delay = (interval != Duration::MAX && !interval.is_zero() && now.checked_add(until_due).is_some()).then_some(until_due);
    let mut repaint = None;
    let mut error = None;
    let mut wake_queued = false;
    // Every change, when the copy is kept current: a design whose copy is behind it (and isn't
    // being written) is due now, at most every [`COPY_GAP`] and not soon after a failed copy.
    // Off with autosave off.
    let every_change = a.keep_current && a.interval != Duration::MAX && a.copy_failed.is_none_or(|at| at.elapsed() >= COPY_RETRY);
    let gap_left = a.copy_started.map_or(Duration::ZERO, |at| COPY_GAP.saturating_sub(at.elapsed()));
    let mut behind_count = 0;
    let mut started_copy = false;
    let background = app.docs.background_mut().map(|slot| (&mut slot.autosave, &slot.session, std::mem::take(&mut slot.big_operation)));
    // The active design goes last to preserve its crash-journal checkpoint.
    for (saver, session, big) in background.chain(std::iter::once((&mut a.active, &app.session, big))) {
        let behind = every_change && session.is_dirty() && saver.as_ref().is_none_or(|s| !s.has_pending_write() && !s.caught_up(session));
        if behind && !gap_left.is_zero() {
            repaint = Some(repaint.map_or(gap_left, |r: Duration| r.min(gap_left)));
        }
        let copy_now = behind && gap_left.is_zero();
        started_copy |= copy_now;
        let result = save_slot(&a.dir, saver, session, due || big || copy_now, Some(ctx));
        let pending = saver.as_ref().is_some_and(Autosaver::has_pending_write);
        if session.is_dirty() && saver.as_ref().is_none_or(|s| !s.caught_up(session)) {
            behind_count += 1;
        }
        if let Err(e) = result {
            if a.keep_current {
                a.copy_failed = Some(Instant::now());
            }
            error.get_or_insert(e);
            // If collecting a failed write left a turn queued, that turn has no worker
            // to wake it. Ask for one more frame to start it.
            wake_queued |= pending;
        }
        if !pending && repaint.is_none() && cadence_delay.is_some() && session.is_dirty() && saver.as_ref().is_none_or(|a| !a.caught_up(session)) {
            repaint = cadence_delay;
        }
    }
    if started_copy {
        a.copy_started = Some(Instant::now());
    }
    if a.keep_current {
        let files = app.docs.background().chain([&app.session]).filter_map(|s| s.path.clone()).collect();
        if let Some(retry) = a.record(recovery::OpenDesigns { files, behind: behind_count, ..Default::default() }, ctx) {
            repaint = Some(repaint.map_or(retry, |r: Duration| r.min(retry)));
        }
        // A copy waiting out a failure is tried again when the wait ends, not at the next cadence.
        if behind_count > 0
            && let Some(at) = a.copy_failed.filter(|at| at.elapsed() < COPY_RETRY)
        {
            let retry = COPY_RETRY.saturating_sub(at.elapsed()).max(MIN_CADENCE_DELAY);
            repaint = Some(repaint.map_or(retry, |r: Duration| r.min(retry)));
        }
    }
    if let Some(e) = error {
        let msg = format!("autosave failed: {e}");
        if app.status.as_ref().is_none_or(|(s, _, _)| *s != msg) {
            app.set_status(msg, true);
        }
    }
    if wake_queued {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
    repaint
}

/// The desktop runs the folder work on a startup worker. Install the lock and the
/// snapshot together, before any tab starts autosaving.
pub struct Startup(EngineResult<(Autosaver, Vec<Entry>)>);

impl Startup {
    pub fn scan(dir: &Path) -> Self {
        let result = Autosaver::new(dir, SHARED_CADENCE).map(|a| (a, recovery::orphans(dir)));
        recovery::prune_open_designs(dir);
        Self(result)
    }

    pub fn install(self, app: &mut SolveApp, interval: Duration) {
        match self.0 {
            Ok((a, entries)) => {
                app.recoverable = entries;
                app.autosave = Some(Autosaves {
                    dir: a.dir.clone(),
                    interval,
                    offer: Offer::Starting,
                    active: Some(a),
                    last_at: Instant::now(),
                    keep_current: false,
                    recorded: None,
                    copy_failed: None,
                    copy_started: None,
                    #[cfg(not(target_arch = "wasm32"))]
                    record_writer: None,
                    record_failed: false,
                    kept: Vec::new(),
                });
            }
            Err(e) => app.set_localized_status(tr!(app, "recovery.autosave_off", error = &crate::i18n::tr_diagnostic(&e.to_string())), true),
        }
    }
}

/// Start autosaving in an already running app.
pub fn start(app: &mut SolveApp, dir: &Path, interval: Duration) {
    Startup::scan(dir).install(app, interval);
    wait_for_offer(app, 0.0);
}

const QUIET_SECONDS: f64 = 1.0;

/// The watchdog can restore its own entries immediately. Only the offer to the
/// user waits for the host, then a full frame with the restored designs in place.
#[derive(Clone, Copy)]
enum Offer {
    Starting,
    Waiting { quiet_until: f64 },
    Settling,
    Ready,
}

/// The desktop has presented its first app frame and finished viewport setup.
pub fn app_up(app: &mut SolveApp) {
    // Give the newly usable page a quiet second, even if input arrived before
    // the recovery scan finished and the app started receiving frames.
    wait_for_offer(app, app.now + QUIET_SECONDS);
}

fn wait_for_offer(app: &mut SolveApp, quiet_until: f64) {
    if let Some(a) = &mut app.autosave {
        a.offer = if app.recoverable.is_empty() && app.file_load.idle() { Offer::Ready } else { Offer::Waiting { quiet_until } };
    }
}

/// Home's Recover action can also rescan an empty list. Keep it disabled until
/// the initial list can be shown, including while automatic restores are running.
pub(crate) fn offer_ready(app: &SolveApp) -> bool {
    app.autosave.as_ref().is_none_or(|a| matches!(a.offer, Offer::Ready))
}

pub(crate) fn offered(app: &SolveApp) -> &[Entry] {
    if offer_ready(app) { &app.recoverable } else { &[] }
}

pub(crate) fn advance_offer(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(offer @ (Offer::Waiting { .. } | Offer::Settling)) = app.autosave.as_ref().map(|a| a.offer) else { return };
    if ctx.current_pass_index() != 0 || app.view_windows.is_child() {
        return;
    }
    // A drawing can finish later in this very pass, when the sheet takes the
    // worker's answer and stops asking for frames. Check again even then.
    let drawing = crate::drawing_workspace::active(app);
    let drawing_busy = drawing && !crate::drawing_jobs::idle(app);
    if drawing_busy {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    // imports_waiting includes command dialogs and file questions. The hidden
    // offer itself must not count as a question.
    let busy = app.viewport.gpu_preparing
        || app.imports_waiting()
        || crate::open_meshing::framing(app)
        || drawing_busy
        || app.quit_requested
        || app.docs.quitting.is_some();
    // A pause between picks is still part of the command. Read raw events so
    // even keys already consumed by shortcuts postpone the first Discard button.
    let interacting = app.tool.is_some()
        || app.session.active_sketch.is_some()
        || app.session.active_sheet_sketch.is_some()
        || app.applying.is_some()
        || app.computing_since().is_some()
        || (drawing && crate::drawing_workspace::tool_active(app))
        || ctx.input(|i| i.pointer.any_down() || !i.keys_down.is_empty() || !i.raw.events.is_empty());
    let Some(a) = &mut app.autosave else { return };
    let quiet_until = match offer {
        _ if interacting || busy => app.now + QUIET_SECONDS,
        Offer::Waiting { quiet_until } => quiet_until,
        _ => app.now,
    };
    a.offer = if busy || quiet_until > app.now {
        if !busy && let Ok(delay) = Duration::try_from_secs_f64(quiet_until - app.now) {
            ctx.request_repaint_after(delay);
        }
        Offer::Waiting { quiet_until }
    } else if matches!(offer, Offer::Waiting { .. }) {
        ctx.request_repaint();
        Offer::Settling
    } else {
        Offer::Ready
    };
}

/// The app is closing: keep unsaved work for the next launch, drop everything else. Returns the
/// designs whose unsaved changes couldn't be kept, as "name: why": a write that failed, or
/// autosave off (no recovery folder). A restart the app forces (a lost or hung GPU) can't ask
/// about them, so its next start says which they were instead of "kept for recovery" (#3321).
pub fn close(app: &mut SolveApp) -> Vec<String> {
    let mut unkept = Vec::new();
    let mut lost = |session: &Session, why: String| {
        let name = if session.doc.name.trim().is_empty() { "Untitled" } else { session.doc.name.trim() };
        unkept.push(format!("{name}: {why}"));
    };
    // A part let go whose move still computes is unsaved work too: the design takes it now.
    for slot in app.docs.background_mut() {
        if let Err(e) = crate::joint_drag::land_behind(slot) {
            lost(&slot.session, e);
        }
    }
    if let Some(released) = app.take_release()
        && let Err(e) = released.run_on(&mut app.session)
    {
        lost(&app.session, e);
    }
    drop_saved_copies(app);
    let Some(mut a) = app.autosave.take() else {
        for session in app.docs.background().chain([&app.session]) {
            if session.is_dirty() {
                lost(session, "autosave is off".into());
            }
        }
        return unkept;
    };
    // A quit asks nothing about an import only looked at: its file holds it all, so no copy of it
    // is kept, as when its tab is closed (#15111). A close the host forces keeps it.
    let quit = app.docs.quit_chosen;
    let looked_at = |session: &Session| quit && session.unchanged_import();
    for slot in app.docs.background_mut() {
        if looked_at(&slot.session) {
            if let Some(saver) = slot.autosave.take() {
                saver.discard();
            }
            continue;
        }
        if let Err(e) = save_slot(&a.dir, &mut slot.autosave, &slot.session, true, None) {
            lost(&slot.session, e.to_string());
        }
        if let Some(saver) = slot.autosave.take() {
            saver.close(&slot.session);
        }
    }
    if looked_at(&app.session) {
        if let Some(saver) = a.active.take() {
            saver.discard();
        }
    } else {
        if let Err(e) = a.save(&app.session) {
            lost(&app.session, e.to_string());
        }
        if let Some(saver) = a.active.take() {
            saver.close(&app.session);
        }
    }
    if a.keep_current {
        // The writer removes the record after anything it still had to write, so nothing brings it
        // back; without one there is nothing it wrote.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(writer) = a.record_writer.take() {
            writer.close();
        } else {
            recovery::forget_open_designs(&a.dir);
        }
        #[cfg(target_arch = "wasm32")]
        recovery::forget_open_designs(&a.dir);
    }
    unkept
}

/// The start after a crash (`apps/solidcraft/src/watchdog.rs`): the unsaved designs the crashed
/// runs (`runs`: the one that crashed and, after repeated crashes, those before it) left are
/// recovered at once, without the Recover unsaved design?
/// window; entries other runs left are still offered there. Returns how many are recovered.
pub fn restore_after_crash(app: &mut SolveApp, runs: &[recovery::Run]) -> usize {
    let Some(dir) = app.autosave.as_ref().map(|a| a.dir.to_string_lossy().to_string()) else { return 0 };
    let theirs: Vec<Entry> = app.recoverable.iter().filter(|e| runs.iter().any(|r| r.wrote(&e.id))).cloned().collect();
    let mut count = 0;
    for entry in theirs {
        app.recoverable.retain(|x| x.id != entry.id);
        let kind = crate::file_load::Kind::Recover { id: entry.id.clone(), dir: Some(dir.clone()) };
        match crate::file_load::begin_request(app, crate::file_load::Request::new(&entry.name, kind)) {
            Ok(()) => count += 1,
            // Offered in the window instead, as after any other crash.
            Err(e) => {
                log::warn!("recovery: {}: {e}", entry.name);
                app.recoverable.insert(0, entry);
            }
        }
    }
    count
}

pub(crate) fn ago(secs: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(secs);
    ago_between(now, secs)
}

/// How long before `now` the moment `secs` was (both in seconds since 1970), as "just now",
/// "5 min ago"…: for hosts whose clock isn't `SystemTime` (the browser, #10220).
pub fn ago_between(now: u64, secs: u64) -> String {
    let d = now.saturating_sub(secs);
    match d {
        0..=59 => tr!("recovery.just_now").to_string(),
        60..=3599 => tr!("recovery.min_ago", count = &(d / 60).to_string()),
        3600..=86_399 => tr!("recovery.hours_ago", count = &(d / 3600).to_string()),
        _ => tr!("recovery.days_ago", count = &(d / 86_400).to_string()),
    }
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if offered(app).is_empty() {
        app.recovery_discard_all = false;
        return;
    }
    // Asked from this window or from File view's recovery banner.
    if app.recovery_discard_all {
        confirm_discard_all(app, ctx);
        return;
    }
    // File view presents the same entries inline, without a second window covering them.
    if app.home.open {
        return;
    }
    let mut act: Option<(Entry, bool)> = None;
    let mut discard_all = false;
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_recover_prompt"), "restore", solidcraft_ui_text::tr_label("Recover unsaved design?"))
            .actions("", solidcraft_ui_text::tr_label("Later"), None)
            .show_with_left(
                ctx,
                true,
                |ui| {
                    ui_kit::text(
                        ui,
                        solidcraft_ui_text::tr_label("SolidCraft closed before these designs were saved. Their last autosave can be opened."),
                        ui_kit::Text::Report("intro", false),
                    );
                    for (index, e) in app.recoverable.iter().take(20).enumerate() {
                        ui_kit::divider(ui, &format!("entry:{index}"));
                        ui_kit::label_actions(ui, &e.name, |ui| {
                            if ui_kit::button(ui, solidcraft_ui_text::tr_label("Recover"), ui_kit::Button::Normal).clicked() {
                                act = Some((e.clone(), true));
                            }
                            if ui_kit::button(ui, solidcraft_ui_text::tr_label("Discard"), ui_kit::Button::Normal).clicked() {
                                act = Some((e.clone(), false));
                            }
                        });
                        let file = e.path.as_deref().map_or_else(|| tr!("recovery.never_saved"), crate::display_user_path);
                        let detail = tr!("recovery.detail", file = file, features = &e.features.to_string(), when = &ago(e.saved_at));
                        ui_kit::text(ui, &detail, ui_kit::Text::Note(&format!("detail:{index}")));
                    }
                },
                // Away from Later: it asks first, then discards every listed autosave (#9299).
                |ui| {
                    let response = ui_kit::button(ui, tr!("recovery.discard_all"), ui_kit::Button::Normal);
                    crate::scenario::publish_target("recovery:discard_all", response.rect);
                    discard_all = response.clicked();
                },
            );
    if discard_all {
        app.recovery_discard_all = true;
        return;
    }
    let later = closed || action != ui_kit::Action::None;
    if let Some((entry, recover)) = act {
        apply(app, entry, recover);
    }
    if later {
        let _ = answer(app, "later", None);
    }
}

/// Control requests run after the startup scan in logic, even when the window
/// is covered and never paints. Only the on-screen buttons wait for quiet.
pub fn describe(app: &SolveApp) -> Option<serde_json::Value> {
    if app.recoverable.is_empty() {
        return None;
    }
    let designs: Vec<_> = app
        .recoverable
        .iter()
        .take(20)
        .map(|e| json!({"id": e.id, "name": e.name, "path": e.path, "features": e.features, "saved_at": e.saved_at, "autosaved": ago(e.saved_at)}))
        .collect();
    Some(json!({
        "kind": "recover_unsaved",
        "title": "Recover unsaved design?",
        "designs": designs,
        "actions": ["recover", "discard", "later"],
    }))
}

/// What the prompt's buttons do: `recover` or `discard` the design `id` (default: the first one
/// listed), or `later` (keep them all for the next launch). The control channel's
/// `ui.recover` answers through here too.
pub fn answer(app: &mut SolveApp, action: &str, id: Option<&str>) -> Result<(), String> {
    if app.recoverable.is_empty() {
        return Err("no Recover unsaved design? prompt is open".into());
    }
    if action == "later" {
        app.recoverable.clear();
        return Ok(());
    }
    if action != "recover" && action != "discard" {
        return Err(format!("unknown action `{action}` (recover, discard or later)"));
    }
    let e = match id {
        Some(id) => app.recoverable.iter().find(|e| e.id == id).cloned().ok_or_else(|| format!("no recovered design `{id}` is offered"))?,
        None => app.recoverable.first().cloned().ok_or("no recovered design is offered")?,
    };
    if action == "recover" && app.session.is_dirty() {
        return Err("save or discard the open design's changes before recovering another".into());
    }
    // `file_load` refuses this later, after `apply` has taken the entry off the list.
    if action == "recover" && app.docs.count() >= crate::documents::MAX_OPEN && !crate::documents::active_is_blank(app) {
        return Err("too many open designs; close a tab before opening another".into());
    }
    if action == "discard"
        && let Some(dir) = folder(app)
    {
        solidcraft_engine::io::vfs::check_write(&dir.to_string_lossy()).map_err(|e| e.to_string())?;
    }
    apply(app, e, action == "recover");
    Ok(())
}

/// A design copy the web app kept in the browser (#10220), as its "Restore unsaved design?"
/// window lists it.
pub struct BrowserCopy<'a> {
    pub name: &'a str,
    /// When it last changed, as "5 min ago" ([`ago_between`]).
    pub when: String,
    /// Its file can be opened as last saved (Open saved version).
    pub open_saved: bool,
}

/// An answer in that window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyAnswer {
    Restore,
    OpenSaved,
    Discard,
}

/// The web app's "Restore unsaved design: <name>, changed <time>?" window (#10220): one window
/// for every copy, each with Restore, Open saved version (when it has a file) and Discard, in the
/// same words as the desktop's recovery window. Answers which copy and what was chosen.
pub fn browser_copies_window(ctx: &egui::Context, language: &str, copies: &[BrowserCopy]) -> Option<(usize, CopyAnswer)> {
    let _language = solidcraft_ui_text::scope(language);
    copies.first()?;
    let title = match copies {
        [one] => tr!("recovery.restore_title_one", name = &crate::i18n::tr_design_name(one.name), when = &one.when),
        _ => tr!("recovery.restore_title").to_string(),
    };
    let mut act = None;
    let _ = ui_kit::Window::new(egui::Id::unique("sc_browser_keep_restore"), "restore", &title).required().show_body(ctx, |ui| {
        ui_kit::text(ui, tr!("recovery.restore_intro"), ui_kit::Text::Report("intro", false));
        for (index, c) in copies.iter().enumerate() {
            if copies.len() > 1 {
                ui_kit::divider(ui, &format!("entry:{index}"));
                let row = tr!("recovery.restore_row", name = &crate::i18n::tr_design_name(c.name), when = &c.when);
                ui_kit::text(ui, &row, ui_kit::Text::Report(&format!("row:{index}"), false));
            }
            ui.horizontal(|ui| {
                let mut answers = vec![(CopyAnswer::Restore, tr!("recovery.restore"))];
                if c.open_saved {
                    answers.push((CopyAnswer::OpenSaved, tr!("recovery.open_saved")));
                }
                answers.push((CopyAnswer::Discard, solidcraft_ui_text::tr_label("Discard")));
                for (answer, text) in answers {
                    if ui_kit::button(ui, text, ui_kit::Button::Normal).clicked() {
                        act = Some((index, answer));
                    }
                }
            });
        }
    });
    act
}

/// Discard all asks first; Cancel (or the close button) goes back to the list unchanged.
fn confirm_discard_all(app: &mut SolveApp, ctx: &egui::Context) {
    let count = app.recoverable.len();
    let title =
        if count == 1 { tr!("recovery.discard_all_title_one").to_string() } else { tr!("recovery.discard_all_title", count = &count.to_string()) };
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_recover_discard_all"), "delete", &title)
        .tone(ui_kit::Tone::Danger)
        .actions(tr!("recovery.discard_all"), tr!("ui.cancel"), None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, tr!("recovery.discard_all_detail"), ui_kit::Text::Report("discard_all", false));
        });
    match action {
        ui_kit::Action::Ok => {
            app.recovery_discard_all = false;
            discard_all(app);
        }
        ui_kit::Action::Cancel => app.recovery_discard_all = false,
        _ if closed => app.recovery_discard_all = false,
        _ => {}
    }
}

/// Discard every listed autosave, each the way its own Discard button does.
fn discard_all(app: &mut SolveApp) {
    for entry in std::mem::take(&mut app.recoverable) {
        apply(app, entry, false);
    }
}

/// Where the copies offered are.
fn folder(app: &SolveApp) -> Option<PathBuf> {
    app.autosave.as_ref().map(|a| a.dir.clone()).or_else(recovery::default_dir)
}

/// Shared recovery action for the launch prompt and File view; dirty work is never replaced.
pub(crate) fn apply(app: &mut SolveApp, entry: Entry, recover: bool) {
    let dir_s = folder(app).map(|d| d.to_string_lossy().to_string());
    app.recoverable.retain(|x| x.id != entry.id);
    if recover {
        if app.session.is_dirty() {
            app.set_status(tr!(app, "recovery.save_first"), true);
            app.recoverable.insert(0, entry);
            return;
        }
        // Rebuilt off the window thread like any other file; once it is in, it is
        // autosaved under this app's entry before the old entry goes.
        let kind = crate::file_load::Kind::Recover { id: entry.id.clone(), dir: dir_s };
        let _ = crate::file_load::begin_request(app, crate::file_load::Request::new(&entry.name, kind));
    } else {
        delete(app, &entry.id, dir_s.as_deref());
    }
}

/// Delete a recovery copy the person discarded, or whose design is autosaved as ours. At once, not as
/// `doc.recovery_discard` does while a batch runs in the design shown: this is no step of that batch.
pub(crate) fn delete(app: &mut SolveApp, id: &str, dir: Option<&str>) {
    let Some(dir) = dir.map(PathBuf::from).or_else(recovery::default_dir) else { return };
    // A client limited to its folders deletes nothing outside them, nor in one it may only read.
    if let Err(e) = solidcraft_engine::io::vfs::check_write(&dir.to_string_lossy()) {
        app.set_status(e.to_string(), true);
        return;
    }
    // One that is gone already is what was asked for.
    let _ = recovery::remove(&dir, id);
    if let Some(left) = recovery::left_of(&dir, id) {
        app.set_localized_status(tr!("recovery.not_deleted", path = &left.display().to_string()), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Services, documents};
    use std::fs;

    fn app(tag: &str, interval: Duration) -> (SolveApp, PathBuf) {
        let dir = std::env::temp_dir().join(format!("solidcraft-recovery-tabs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut app = SolveApp::new(Session::default(), Services::default());
        start(&mut app, &dir, interval);
        (app, dir)
    }

    fn edit(app: &mut SolveApp) {
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        // Tests control the cadence without relying on how long the command took.
        app.big_operation = false;
    }

    fn entries(dir: &Path) -> Vec<Entry> {
        let mut entries: Vec<Entry> = fs::read_dir(dir)
            .unwrap()
            .map(|p| p.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .map(|p| serde_json::from_slice(&fs::read(p).unwrap()).unwrap())
            .collect();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }

    /// A tick, then wait for the writes it started on worker threads. Waiting writes nothing
    /// new: every design it would write was just written.
    fn tick_and_wait(app: &mut SolveApp) {
        tick(app, &egui::Context::default());
        let Some(a) = app.autosave.as_mut() else { return };
        for slot in app.docs.background_mut() {
            if let Some(saver) = slot.autosave.as_mut() {
                let _ = saver.save(&slot.session);
            }
        }
        if let Some(saver) = a.active.as_mut() {
            let _ = saver.save(&app.session);
        }
    }

    fn name(app: &mut SolveApp, name: &str) {
        app.run("file.new", json!({"name": name})).unwrap();
    }

    #[test]
    fn scenario_crash_checkpoints_the_latest_zero_interval_autosave() {
        let mut h = crate::scenario::Harness::new();
        start(&mut h.app, &h.dir.join("recovery"), Duration::ZERO);
        edit(&mut h.app);
        h.app.autosave.as_mut().unwrap().save(&h.app.session).unwrap();
        let saved = h.app.session.doc.features.len();
        // The previous snapshot is saved, but the latest edit has not had a UI tick yet.
        edit(&mut h.app);
        let latest = h.app.session.doc.features.len();
        assert!(latest > saved);
        h.step(&json!({"restart":"crash"})).unwrap();
        h.run(&json!([{ "widget":"Recover" }])).unwrap();
        assert_eq!(h.app.session.doc.features.len(), latest, "the simulated crash must follow the zero-interval checkpoint");
    }

    #[test]
    fn an_idle_window_has_a_repaint_scheduled_when_an_edit_needs_autosave() {
        let interval = Duration::from_secs(60);
        let (mut app, dir) = app("idle-cadence", interval);
        let ctx = crate::fonts::test_context();
        let frame = |app: &mut SolveApp| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.logic(ui.ctx()));
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        for _ in 0..3 {
            frame(&mut app);
        }

        // An ordinary edit doesn't trigger an immediate save. The window still has to
        // wake by the configured interval even if the user stops interacting with it.
        app.session.execute("parameters.add", &json!({"name": "length", "expression": "10 mm"})).unwrap();
        assert!(app.session.is_dirty() && !app.big_operation);
        let delay = frame(&mut app);
        assert!(delay <= interval, "no repaint is scheduled by the autosave deadline: {delay:?}");
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_outstanding_autosave_write_schedules_no_poll() {
        let (mut app, dir) = app("no-write-poll", Duration::MAX);
        edit(&mut app);
        app.big_operation = true;

        // The tick starts the worker and leaves its result for a later frame, regardless
        // of how quickly it writes. There is no periodic cadence in this test.
        let delay = tick(&mut app, &egui::Context::default());
        assert!(app.autosave.as_ref().unwrap().active.as_ref().unwrap().has_pending_write());
        drop(app);
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(delay, None, "the pending write scheduled a polling frame");
    }

    #[test]
    fn completing_an_autosave_wakes_the_idle_window() {
        let (mut app, dir) = app("write-wake", Duration::MAX);
        let ctx = crate::fonts::test_context();
        let (send, wakeups) = std::sync::mpsc::channel();
        ctx.set_repaint_observer(move |info| {
            // Other jobs can also ask the host for frames. Observe only the autosave worker.
            if std::thread::current().name() == Some("autosave") && info.viewport_id == egui::ViewportId::ROOT {
                let _ = send.send(info.delay);
            }
        });
        app.session.execute("parameters.add", &json!({"name": "length", "expression": "10 mm"})).unwrap();
        app.big_operation = true;
        ctx.run_ui(egui::RawInput::default(), |ui| app.logic(ui.ctx())).textures_delta.clear();

        // Supply no more frames until the worker asks for one. The timeout bounds a failure
        // to wake; it does not advance the test or decide when the write must be ready.
        let wake = wakeups.recv_timeout(Duration::from_secs(30));
        assert_eq!(wake, Ok(Duration::ZERO), "autosave completion must request an immediate repaint");
        ctx.run_ui(egui::RawInput::default(), |ui| app.logic(ui.ctx())).textures_delta.clear();
        let saver = app.autosave.as_ref().unwrap().active.as_ref().unwrap();
        assert!(saver.caught_up(&app.session), "the requested frame collects the finished write");
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_idle_window_autosaves_the_latest_edit_after_a_write() {
        let (mut app, dir) = app("idle-follow-up", Duration::from_secs(3600));
        let ctx = crate::fonts::test_context();
        let frame = |app: &mut SolveApp| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.logic(ui.ctx()));
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        for _ in 0..3 {
            frame(&mut app);
        }

        // Let the host see wakeups even when a worker requests one between frames.
        let (send, wakeups) = std::sync::mpsc::channel();
        ctx.set_request_repaint_callback(move |info| {
            if info.viewport_id == egui::ViewportId::ROOT {
                let _ = send.send(info.delay);
            }
        });

        app.run("parameters.add", json!({"name": "length", "expression": "10 mm"})).unwrap();
        app.big_operation = true;
        frame(&mut app);

        // The first write took its snapshot before this edit. The next frame is the last
        // one the user supplies. The autosaver must finish both writes as the window idles.
        app.run("parameters.change", json!({"name": "length", "expression": "20 mm"})).unwrap();
        app.big_operation = true;
        let mut delay = frame(&mut app);
        let deadline = Instant::now() + Duration::from_secs(30);
        let caught_up = |app: &SolveApp| app.autosave.as_ref().unwrap().active.as_ref().unwrap().caught_up(&app.session);
        while !caught_up(&app) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "the latest edit never reached its autosave");
            // Run only frames the application asked for. The overall deadline just bounds a
            // failed test when the app forgets to wake the window.
            match wakeups.recv_timeout(delay.min(remaining)) {
                Ok(wake) => delay = delay.min(wake),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if delay < remaining => delay = frame(&mut app),
                Err(err) => panic!("no repaint serviced the outstanding autosave: {err}, last delay {delay:?}"),
            }
        }
        let id = app.autosave.as_ref().unwrap().active.as_ref().unwrap().id.clone();
        assert_eq!(recovery::load(&dir, &id).unwrap().0, *app.session.doc);
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }

    /// The desktop app's copy follows every change (`keep_current`): each edit is copied by the
    /// next tick, with no cadence and no big operation, and the open design files are recorded.
    #[test]
    fn a_kept_current_copy_follows_every_change_and_records_the_open_files() {
        let (mut app, dir) = app("every-change", Duration::from_secs(3600));
        app.autosave.as_mut().unwrap().keep_current = true;
        let file = dir.join("bracket.sc");
        app.session.execute("file.save", &json!({"path": file})).unwrap();
        for boxes in 1..=3 {
            edit(&mut app);
            let deadline = Instant::now() + Duration::from_secs(30);
            let caught_up = |app: &SolveApp| app.autosave.as_ref().unwrap().active.as_ref().is_some_and(|a| a.caught_up(&app.session));
            while !caught_up(&app) {
                assert!(Instant::now() < deadline, "edit {boxes} was never copied");
                tick(&mut app, &egui::Context::default());
                std::thread::sleep(Duration::from_millis(1));
            }
            let id = app.autosave.as_ref().unwrap().active.as_ref().unwrap().id.clone();
            assert_eq!(recovery::load(&dir, &id).unwrap().0.features.len(), boxes, "the copy has edit {boxes}");
        }
        // The record is written off the window thread: wait for it.
        let all = recovery::Run { pid: std::process::id(), from: 0, to: u64::MAX };
        let expected = recovery::OpenDesigns { files: vec![file.to_string_lossy().into_owned()], ..Default::default() };
        let deadline = Instant::now() + Duration::from_secs(30);
        while recovery::open_designs_of(&dir, &all).as_ref() != Some(&expected) {
            assert!(Instant::now() < deadline, "the open designs were never recorded: {:?}", recovery::open_designs_of(&dir, &all));
            tick(&mut app, &egui::Context::default());
            std::thread::sleep(Duration::from_millis(5));
        }
        // A normal close removes the record.
        close(&mut app);
        assert_eq!(recovery::open_designs_of(&dir, &all), None);
        // Autosave off: nothing is copied between big operations.
        let (mut off, off_dir) = self::app("every-change-off", Duration::MAX);
        off.autosave.as_mut().unwrap().keep_current = true;
        edit(&mut off);
        for _ in 0..5 {
            tick(&mut off, &egui::Context::default());
            std::thread::sleep(COPY_GAP);
        }
        let copies = fs::read_dir(&off_dir).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "sc")).count();
        assert_eq!(copies, 0, "autosave off copies nothing between big operations");
        drop((app, off));
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(off_dir).unwrap();
    }

    /// The start after a crash recovers the crashed run's unsaved designs without asking, and
    /// still offers what other runs left.
    #[test]
    fn a_start_after_a_crash_recovers_that_runs_designs_without_asking() {
        let dir = std::env::temp_dir().join(format!("solidcraft-recovery-after-crash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        // Another run's entry, from long ago (its id names another process).
        let mut other = solidcraft_engine_app::session();
        other.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
        let mut theirs = Autosaver::new(&dir, Duration::ZERO).unwrap();
        theirs.save(&other).unwrap();
        let foreign = format!("1700000000-{}-0", std::process::id().wrapping_add(1));
        for ext in ["json", "sc"] {
            fs::rename(dir.join(format!("{}.{ext}", theirs.id)), dir.join(format!("{foreign}.{ext}"))).unwrap();
        }
        let json_path = dir.join(format!("{foreign}.json"));
        let mut entry: Entry = serde_json::from_slice(&fs::read(&json_path).unwrap()).unwrap();
        entry.id = foreign.clone();
        fs::write(&json_path, serde_json::to_vec(&entry).unwrap()).unwrap();
        theirs.discard();
        // This process's run "crashes" with two unsaved designs.
        let mut app = restart(&dir);
        name(&mut app, "First");
        edit(&mut app);
        documents::new_tab(&mut app);
        name(&mut app, "Second");
        edit(&mut app);
        edit(&mut app);
        tick_and_wait(&mut app);
        drop(app);
        let mut restarted = restart(&dir);
        assert_eq!(restarted.recoverable.len(), 3);
        let crashed = recovery::Run { pid: std::process::id(), from: 0, to: u64::MAX };
        assert_eq!(restore_after_crash(&mut restarted, &[crashed]), 2);
        assert_eq!(
            restarted.recoverable.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            [foreign.as_str()],
            "another run's design is still offered"
        );
        let ctx = egui::Context::default();
        let began = Instant::now();
        while !restarted.file_load.idle() {
            assert!(began.elapsed() < Duration::from_secs(120), "the recovered designs never opened");
            crate::file_load::tick(&mut restarted, &ctx);
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut names: Vec<String> = restarted.docs.background().chain([&restarted.session]).map(|s| s.doc.name.clone()).collect();
        names.retain(|n| !n.is_empty() && n != "Untitled");
        names.sort();
        assert_eq!(names, ["First", "Second"]);
        let second = restarted.docs.background().chain([&restarted.session]).find(|s| s.doc.name == "Second").unwrap();
        assert_eq!(second.doc.features.len(), 2);
        assert!(second.is_dirty(), "a recovered design is still unsaved");
        drop(restarted);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dirty_background_tab_is_saved_and_offered_after_a_crash() {
        let (mut app, dir) = app("background", Duration::ZERO);
        name(&mut app, "Background A");
        edit(&mut app);
        let expected = app.session.doc.clone();
        documents::new_tab(&mut app);
        assert!(!app.session.is_dirty());
        tick_and_wait(&mut app);
        assert_eq!(entries(&dir).len(), 1);
        assert!(recovery::orphans(&dir).is_empty(), "all live entries stay locked");
        drop(app); // Simulate a crash: release locks without a final save.
        let restarted = restart(&dir);
        assert_eq!(restarted.recoverable.len(), 1);
        let entry = &restarted.recoverable[0];
        assert_eq!(entry.name, "Background A");
        assert_eq!(recovery::load(&dir, &entry.id).unwrap().0, *expected);
        drop(restarted);
        fs::remove_dir_all(dir).unwrap();
    }

    fn restart(dir: &Path) -> SolveApp {
        let mut app = SolveApp::new(Session::default(), Services::default());
        start(&mut app, dir, Duration::ZERO);
        app
    }

    /// The tab of a recovered design reads as it did before the crash: its file's name, or the
    /// design's own with the preference off. Closing it still asks, as nothing of it is saved.
    #[test]
    fn a_recovered_designs_tab_shows_its_files_name() {
        let (mut app, dir) = app("tab-name", Duration::ZERO);
        let files = std::env::temp_dir().join(format!("solidcraft-recovery-tab-name-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&files);
        fs::create_dir_all(&files).unwrap();
        let (plate, copy) = (files.join("Plate.sc"), files.join("Plate-b.sc"));
        edit(&mut app);
        app.run("file.save_as", json!({"path": plate})).unwrap();
        fs::rename(&plate, &copy).unwrap();
        app.run("doc.open", json!({"path": copy})).unwrap();
        edit(&mut app);
        assert_eq!(documents::tab_name(&app, &app.session), "Plate-b");
        tick_and_wait(&mut app);
        drop(app);

        let mut restarted = restart(&dir);
        let entry = restarted.recoverable.first().unwrap().clone();
        restarted.run("doc.recover", json!({"dir": dir, "id": entry.id})).unwrap();
        assert!(restarted.preferences.names_from_file, "on by default");
        assert_eq!(documents::tab_name(&restarted, &restarted.session), "Plate-b");
        restarted.preferences.names_from_file = false;
        assert_eq!(documents::tab_name(&restarted, &restarted.session), "Plate");
        assert!(restarted.session.is_dirty());
        documents::close(&mut restarted, 0, false);
        assert_eq!(restarted.docs.closing, Some(0), "closing asks to save it");
        drop(restarted);
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(files).unwrap();
    }

    #[test]
    fn a_recovered_form_is_ready_to_edit_and_its_panel_belongs_to_its_tab() {
        let (mut app, dir) = app("forms", Duration::ZERO);
        app.run("form.prototype.create", json!({"size":12,"segments":[1,1,1],"levels":1})).unwrap();
        app.run("form.prototype.set_vertices", json!({"vertices":[0],"positions":[[-6,-6,-8]]})).unwrap();
        let before = app.session.execute("form.prototype.inspect", &json!({})).unwrap()["points"].clone();
        app.forms_prototype.projected = vec![(0, solidcraft_kernel::api::Vec3::ZERO, egui::pos2(40.0, 40.0))];
        documents::new_tab(&mut app);
        assert!(app.forms_prototype.projected.is_empty());
        assert!(app.session.forms_prototype.is_none());
        tick_and_wait(&mut app);
        documents::switch(&mut app, 0);
        assert_eq!(app.forms_prototype.projected, vec![(0, solidcraft_kernel::api::Vec3::ZERO, egui::pos2(40.0, 40.0))]);
        drop(app);

        let mut recovered = restart(&dir);
        let entry = recovered.recoverable.first().unwrap();
        recovered.run("doc.recover", json!({"dir":dir,"id":entry.id})).unwrap();
        assert!(!recovered.home.open);
        assert!(recovered.cam.distance < 60.0, "the Form is framed even though its document has no bodies");
        let inspected = recovered.session.execute("form.prototype.inspect", &json!({})).unwrap();
        assert_eq!(inspected["points"], before);
        recovered.run("form.prototype.undo", json!({})).unwrap();
        assert_ne!(recovered.session.execute("form.prototype.inspect", &json!({})).unwrap()["points"], before);
        recovered.run("form.prototype.close", json!({})).unwrap();
        assert!(!recovered.session.is_dirty());
        drop(recovered);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn switching_to_a_clean_tab_keeps_the_background_entry_and_its_id() {
        let (mut app, dir) = app("clean-tab", Duration::ZERO);
        edit(&mut app);
        tick_and_wait(&mut app);
        let before = entries(&dir);
        documents::new_tab(&mut app);
        tick_and_wait(&mut app);
        assert_eq!(entries(&dir), before, "the clean tab cannot delete another tab's entry");
        documents::switch(&mut app, 0);
        tick_and_wait(&mut app);
        assert_eq!(entries(&dir), before, "switching back preserves identity and skips unchanged content");
        drop(app);
        assert_eq!(recovery::orphans(&dir), before);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn several_dirty_tabs_keep_distinct_entries_and_recover_their_own_designs() {
        let (mut app, dir) = app("several", Duration::ZERO);
        let mut expected = Vec::new();
        for i in 0..3 {
            if i > 0 {
                documents::new_tab(&mut app);
            }
            name(&mut app, &format!("Design {i}"));
            for _ in 0..=i {
                edit(&mut app);
            }
            expected.push(app.session.doc.clone());
        }
        tick_and_wait(&mut app);
        let saved = entries(&dir);
        assert_eq!(saved.len(), 3);
        let ids: std::collections::HashSet<_> = saved.iter().map(|e| &e.id).collect();
        assert_eq!(ids.len(), 3);
        for i in [0, 2, 1, 0] {
            documents::switch(&mut app, i);
            tick_and_wait(&mut app);
            assert_eq!(entries(&dir), saved);
        }
        drop(app);
        let mut restarted = restart(&dir);
        assert_eq!(restarted.recoverable.len(), 3);
        for (entry, doc) in saved.iter().zip(expected) {
            assert_eq!(recovery::load(&dir, &entry.id).unwrap().0, *doc);
            restarted.run("doc.recover", json!({"dir": dir, "id": entry.id})).unwrap();
            assert_eq!(*restarted.session.doc, *doc);
            assert!(restarted.session.is_dirty());
        }
        drop(restarted);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_and_closing_remove_only_the_affected_tabs_entry() {
        let (mut app, dir) = app("cleanup", Duration::ZERO);
        for i in 0..3 {
            if i > 0 {
                documents::new_tab(&mut app);
            }
            name(&mut app, &format!("Design {i}"));
            edit(&mut app);
        }
        tick_and_wait(&mut app);
        let saved = entries(&dir);
        // Cleanup is immediate, even when the next autosave is far away.
        app.autosave.as_mut().unwrap().interval = Duration::from_secs(3600);
        app.run("file.save_as", json!({"path": dir.join("saved.solidcraft")})).unwrap();
        tick_and_wait(&mut app);
        assert_eq!(entries(&dir), saved[..2]);
        documents::close(&mut app, 0, false);
        documents::answer_prompt(&mut app, documents::Answer::Cancel);
        assert_eq!(entries(&dir), saved[..2], "cancelling close keeps recovery");
        documents::close(&mut app, 0, true); // Discard a background tab.
        assert_eq!(entries(&dir), saved[1..2]);
        documents::switch(&mut app, 0);
        documents::close(&mut app, 0, true); // Discard the active tab.
        assert!(entries(&dir).is_empty());
        edit(&mut app);
        app.autosave.as_mut().unwrap().save(&app.session).unwrap();
        assert_eq!(entries(&dir).len(), 1);
        documents::close(&mut app, 0, true); // Last tab becomes a fresh blank design.
        assert!(entries(&dir).is_empty());
        drop(app);
        assert!(recovery::orphans(&dir).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Saving a background tab's design writes it under that tab's own autosaver: a recovered
    /// design that lands behind keeps an entry of its own before the old recovery entry goes.
    #[test]
    fn a_background_tabs_design_saves_under_its_own_autosaver() {
        let (mut app, dir) = app("save-background", Duration::ZERO);
        edit(&mut app);
        documents::new_tab(&mut app);
        let uid = app.docs.background().next().map(|s| s.uid).expect("a background tab");
        let (autosave, docs) = (&mut app.autosave, &mut app.docs);
        let slot = docs.background_slot_mut(uid).expect("the background slot");
        assert!(autosave.as_mut().expect("autosave").save_background(slot).unwrap(), "it wrote the design");
        assert_eq!(entries(&dir).len(), 1, "the background design has an entry of its own");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shutdown_keeps_all_unsaved_tabs_but_confirmed_quit_discards_them() {
        for discard in [false, true] {
            let (mut app, dir) = app(if discard { "quit" } else { "shutdown" }, Duration::from_secs(3600));
            edit(&mut app);
            documents::new_tab(&mut app);
            edit(&mut app);
            if discard {
                // Make entries first, then exercise Don't Save for every design.
                app.autosave.as_mut().unwrap().interval = Duration::ZERO;
                tick_and_wait(&mut app);
                assert_eq!(entries(&dir).len(), 2);
                documents::request_quit(&mut app);
                documents::answer_prompt(&mut app, documents::Answer::DontSave);
                documents::answer_prompt(&mut app, documents::Answer::DontSave);
                assert!(app.quit_requested);
            }
            assert_eq!(close(&mut app), Vec::<String>::new(), "every unsaved design kept");
            assert_eq!(recovery::orphans(&dir).len(), if discard { 0 } else { 2 });
            assert!(app.docs.background_mut().all(|s| s.autosave.is_none()), "shutdown releases every lock");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Closing names each design whose unsaved changes it couldn't keep, and why: a restart the
    /// app forces after a lost or hung GPU tells the next start, instead of claiming they were
    /// kept (#3321). With autosave off (no recovery folder), that is every unsaved design.
    #[test]
    fn close_names_the_designs_whose_unsaved_changes_it_could_not_keep() {
        let (mut app, dir) = app("unkept", Duration::from_secs(3600));
        name(&mut app, "Bracket");
        edit(&mut app);
        documents::new_tab(&mut app);
        name(&mut app, "Plate");
        edit(&mut app);
        documents::new_tab(&mut app); // A third tab, in view, with nothing unsaved.
        // Writes fail: the recovery folder's path is a file now. A tab that left the view took
        // the active saver with it (`documents`), so every tab's saver is dropped: each write
        // needs a new one there.
        let blocked = dir.join("not-a-folder");
        fs::write(&blocked, b"").unwrap();
        for slot in app.docs.background_mut() {
            slot.autosave = None;
        }
        let a = app.autosave.as_mut().unwrap();
        a.dir = blocked;
        a.active = None;
        let mut unkept = close(&mut app);
        unkept.sort();
        assert_eq!(unkept.len(), 2, "{unkept:?}");
        assert!(unkept[0].starts_with("Bracket: ") && unkept[1].starts_with("Plate: "), "{unkept:?}");
        fs::remove_dir_all(dir).unwrap();

        let mut off = SolveApp::new(Session::default(), Services::default());
        assert!(close(&mut off).is_empty(), "nothing unsaved, nothing to say");
        name(&mut off, "Bracket");
        edit(&mut off);
        documents::new_tab(&mut off);
        name(&mut off, "Plate");
        edit(&mut off);
        let mut unkept = close(&mut off);
        unkept.sort();
        assert_eq!(unkept, ["Bracket: autosave is off", "Plate: autosave is off"]);
    }

    #[test]
    fn noninteractive_forced_quit_discards_recovery_but_refusal_and_legacy_force_keep_it() {
        use crate::control::{ControlRequest, Outcome, handle};

        for (tag, params, discards) in [
            ("control-refused", json!({"ask": false}), false),
            ("control-discard", json!({"ask": false, "force": true}), true),
            ("control-legacy-force", json!({"force": true}), false),
        ] {
            let (mut app, dir) = app(tag, Duration::ZERO);
            name(&mut app, "Background design");
            edit(&mut app);
            documents::new_tab(&mut app);
            name(&mut app, "Active design");
            edit(&mut app);
            tick_and_wait(&mut app);
            let before = entries(&dir);
            assert_eq!(before.len(), 2, "both dirty tabs already have recovery copies");
            assert!(documents::any_dirty(&app));
            let active = app.session.document_id.clone();
            let (req, _rx) = ControlRequest::new("app.quit", params.clone());
            let Outcome::Done(reply) = handle(&mut app, &egui::Context::default(), &req) else {
                panic!("quit must answer without requesting a screenshot");
            };
            if params.get("force") == Some(&json!(true)) {
                assert_eq!(reply["ok"], true, "{tag}: {reply}");
                assert_eq!(reply["result"]["quitting"], true, "{tag}: {reply}");
                assert!(app.quit_requested);
            } else {
                assert_eq!(reply["ok"], false, "{reply}");
                let error = reply["error"].as_str().unwrap();
                assert!(error.contains("Background design") && error.contains("Active design"), "{reply}");
                assert!(!app.quit_requested);
                assert_eq!(app.session.document_id, active);
                assert!(app.session.is_dirty());
                assert!(app.docs.background_mut().all(|slot| slot.session.is_dirty()));
                assert_eq!(entries(&dir), before, "refusal keeps every existing recovery copy");
            }
            assert!(app.docs.closing.is_none(), "{tag}: quit never opens a save prompt");
            assert!(app.docs.quitting.is_none(), "{tag}: quit never starts an interactive quit");
            close(&mut app); // The native host calls this when the window exits.
            let remaining = recovery::orphans(&dir);
            assert_eq!(remaining.len(), if discards { 0 } else { 2 }, "{tag}: only explicit noninteractive discard removes recovery");
            if !discards {
                assert_eq!(entries(&dir), before);
            }
            drop(app);
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Don't Save and a noninteractive forced quit also discard what is not in the document yet:
    /// a component move not captured, and an active Form.
    #[test]
    fn a_confirmed_discard_quit_keeps_no_recovery_of_uncaptured_moves_or_a_form() {
        use crate::control::{ControlRequest, handle};

        for forced in [false, true] {
            let (mut app, dir) = app(if forced { "forced-pending" } else { "dont-save-pending" }, Duration::ZERO);
            edit(&mut app);
            app.run("component.from_bodies", json!({"bodies": [app.session.model.state().bodies[0].name.clone()]})).unwrap();
            let occurrence = app.session.doc.occurrences[0].id;
            app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [7, 0, 0], "capture": false, "move_grounded": true})).unwrap();
            assert!(app.session.moved_uncaptured());
            documents::new_tab(&mut app);
            app.run("form.prototype.create", json!({"size": 10, "segments": [1, 1, 1], "levels": 1})).unwrap();
            tick_and_wait(&mut app);
            assert_eq!(entries(&dir).len(), 2);
            if forced {
                let (req, _rx) = ControlRequest::new("app.quit", json!({"ask": false, "force": true}));
                handle(&mut app, &egui::Context::default(), &req);
            } else {
                documents::request_quit(&mut app);
                documents::answer_prompt(&mut app, documents::Answer::DontSave);
                documents::answer_prompt(&mut app, documents::Answer::DontSave);
            }
            assert!(app.quit_requested);
            assert_eq!(close(&mut app), Vec::<String>::new());
            let offered: Vec<_> = recovery::orphans(&dir).into_iter().map(|e| e.name).collect();
            assert!(offered.is_empty(), "forced {forced}: offered again {offered:?}");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn cadence_and_big_operations_follow_the_document_and_preferences() {
        let (mut app, dir) = app("cadence", Duration::from_secs(3600));
        app.session.crash_journal = true;
        edit(&mut app);
        app.big_operation = true;
        documents::new_tab(&mut app);
        assert!(app.session.crash_journal);
        assert!(app.docs.background_mut().all(|s| !s.session.crash_journal));
        assert!(!app.big_operation);
        edit(&mut app);
        tick_and_wait(&mut app);
        assert_eq!(entries(&dir).len(), 1, "only the background big operation is due");
        assert!(app.docs.background_mut().all(|s| !s.big_operation));
        tick_and_wait(&mut app);
        assert_eq!(entries(&dir).len(), 1, "the ordinary active edit waits for the interval");
        app.autosave_minutes = 0.00001;
        crate::prefs::set_autosave(&mut app);
        app.autosave.as_mut().unwrap().last_at = Instant::now() - Duration::from_secs(1);
        tick_and_wait(&mut app);
        assert_eq!(entries(&dir).len(), 2, "changed preferences apply to every tab");
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }

    /// An opened STEP file only looked at: quit asks nothing about it, so no copy of it is left
    /// to offer, as when its tab is closed. A shutdown without a quit keeps it, and a Form on it
    /// is work to ask about.
    #[test]
    fn quitting_with_an_unchanged_import_open_leaves_nothing_to_recover() {
        let step = std::env::temp_dir().join(format!("solidcraft-recovery-import-{}.step", std::process::id()));
        let mut maker = solidcraft_engine_app::session();
        maker.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        maker.execute("file.export", &json!({"path": step.to_string_lossy()})).unwrap();
        for (tag, quit, forced) in [("import-shutdown", false, false), ("import-forced", false, true), ("import-quit", true, false)] {
            let (mut app, dir) = app(tag, Duration::ZERO);
            app.run("doc.open", json!({"path": step.to_string_lossy()})).unwrap();
            tick_and_wait(&mut app);
            assert_eq!(entries(&dir).len(), 1, "a crash now brings the import back");
            // As a system shutdown or a lost GPU closes the app: nobody was asked.
            app.quit_requested = forced;
            if quit {
                documents::request_quit(&mut app);
                assert!(app.quit_requested, "nothing to ask about");
            }
            assert_eq!(close(&mut app), Vec::<String>::new());
            assert_eq!(recovery::orphans(&dir).len(), usize::from(!quit));
            fs::remove_dir_all(dir).unwrap();
        }

        let (mut app, dir) = app("import-form", Duration::ZERO);
        app.run("doc.open", json!({"path": step.to_string_lossy()})).unwrap();
        app.run("form.prototype.create", json!({"size": 10, "segments": [1, 1, 1], "levels": 1})).unwrap();
        documents::request_quit(&mut app);
        assert!(!app.quit_requested && app.docs.closing == Some(0), "the Form is asked about");
        close(&mut app);
        fs::remove_dir_all(dir).unwrap();
        fs::remove_file(step).unwrap();
    }

    #[test]
    fn one_failed_autosave_does_not_skip_the_other_tabs() {
        let (mut app, dir) = app("failure", Duration::ZERO);
        name(&mut app, "A");
        edit(&mut app);
        tick_and_wait(&mut app);
        let id = entries(&dir)[0].id.clone();
        let blocked = dir.join(format!("{id}.sc"));
        fs::remove_file(&blocked).unwrap();
        fs::create_dir(&blocked).unwrap();
        edit(&mut app);
        documents::new_tab(&mut app);
        name(&mut app, "B");
        edit(&mut app);
        // The writes run on worker threads: a failure is reported by a later tick.
        let failed = |app: &SolveApp| app.status.as_ref().is_some_and(|(message, _, error)| *error && message.contains("autosave failed"));
        let deadline = Instant::now() + Duration::from_secs(60);
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        while !failed(&app) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            tick(&mut app, &ctx);
        }
        assert!(failed(&app));
        tick_and_wait(&mut app);
        let saved = entries(&dir);
        assert_eq!(saved.len(), 2);
        assert_eq!(recovery::load(&dir, &saved[1].id).unwrap().0, *app.session.doc);
        // Retrying at the next tick also recovers the previously failing tab.
        fs::remove_dir(&blocked).unwrap();
        tick_and_wait(&mut app);
        assert_eq!(recovery::load(&dir, &id).unwrap().0.features.len(), 2);
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }

    /// A drawing the autosave leaves out (one that breaks a rule, or one too large to save) is
    /// never skipped silently: the status line names it, and the rest of the design is kept (#3890).
    #[test]
    fn a_drawing_the_autosave_leaves_out_is_named_on_the_status_line() {
        let (mut app, dir) = app("left-out-drawing", Duration::ZERO);
        name(&mut app, "Plate");
        edit(&mut app);
        app.run("drawing.create", json!({"name": "Kept"})).unwrap();
        app.run("drawing.create", json!({"name": "Broken"})).unwrap();
        let mut doc = (*app.session.doc).clone();
        let broken = doc.drawings.iter_mut().find(|d| d.name == "Broken").unwrap();
        std::sync::Arc::make_mut(broken).language = "?".into();
        app.session.doc = std::sync::Arc::new(doc);
        let named = |app: &SolveApp| {
            app.status.as_ref().is_some_and(|(message, _, error)| *error && message.starts_with(r#"autosave failed: drawing "Broken" ("#))
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        while !named(&app) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            tick(&mut app, &ctx);
        }
        assert!(named(&app), "{:?}", app.status);
        let saved = entries(&dir);
        assert_eq!(saved.len(), 1);
        let kept = recovery::load(&dir, &saved[0].id).unwrap().0;
        assert_eq!(kept.drawings.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Kept"]);
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_tab_closed_while_its_autosave_is_written_leaves_nothing_to_recover() {
        let (mut app, dir) = app("discard-race", Duration::ZERO);
        name(&mut app, "Closed");
        // Enough of a design that its write is still running when the tab is closed.
        for i in 0..40 {
            app.run("solid.cylinder", json!({"radius": 3, "height": 5, "base": [i * 8, 0, 0], "operation": "new"})).unwrap();
        }
        app.big_operation = false;
        documents::new_tab(&mut app);
        tick(&mut app, &egui::Context::default()); // Starts writing the background tab on a worker thread.
        documents::close(&mut app, 0, true); // Don't Save, right away.
        let files = || fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect::<Vec<_>>();
        // A write that outlived the close would recreate the entry; give it time to.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            assert!(entries(&dir).is_empty(), "the closed design came back: {:?}", files());
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(app);
        assert!(recovery::orphans(&dir).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    fn entry(id: &str, name: &str) -> Entry {
        Entry { id: id.into(), path: None, name: name.into(), saved_at: 0, features: 3 }
    }

    fn crashed_designs(dir: &Path, count: usize) -> Vec<Entry> {
        let mut crashed = SolveApp::new(Session::default(), Services::default());
        for i in 0..count {
            name(&mut crashed, &format!("Design {i}"));
            edit(&mut crashed);
            let mut saver = Autosaver::new(dir, Duration::ZERO).unwrap();
            assert!(saver.save(&crashed.session).unwrap());
        }
        let copies = recovery::orphans(dir);
        assert_eq!(copies.len(), count);
        copies
    }

    #[test]
    fn covered_window_serves_recovery_requests_before_any_app_frame() {
        let h = crate::scenario::Harness::new();
        let dir = h.dir.join("recovery");
        let copies = crashed_designs(&dir, 2);
        let mut app = SolveApp::new(Session::default(), Services::default());
        let (tx, rx) = std::sync::mpsc::channel();
        app.control_rx = Some(rx);
        let (inspect, listed) = crate::ControlRequest::new("ui.inspect", json!({}));
        let (discard, answered) = crate::ControlRequest::new("ui.recover", json!({"action": "discard", "id": copies[1].id}));
        tx.send(inspect).unwrap();
        tx.send(discard).unwrap();

        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().occluded = Some(true);
        let mut setup = crate::starting::Starting::default().then("starting.recovery", move |app, _| {
            Startup::scan(&dir).install(app, Duration::MAX);
        });
        let _ = h.ctx.run_logic(&input, |ctx| {
            assert!(!setup.logic(&mut app, ctx));
            app.logic(ctx);
        });
        assert!(!offer_ready(&app));
        let dialog = &listed.try_recv().unwrap()["result"]["dialog"];
        assert_eq!(dialog["kind"], "recover_unsaved");
        assert_eq!(dialog["designs"].as_array().unwrap().len(), 2);
        let reply = answered.try_recv().unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["dialog"]["designs"][0]["id"], copies[0].id);
        assert_eq!(recovery::orphans(&h.dir.join("recovery")), copies[..1]);
    }

    #[test]
    fn startup_recovery_cannot_take_the_second_corner_of_a_rectangle() {
        let mut h = crate::scenario::Harness::new();
        let dir = h.dir.join("recovery");
        let copies = crashed_designs(&dir, 5);
        // Aim at the actual button centre in a window of the same size.
        let discard = {
            let mut other = crate::scenario::Harness::new();
            other.app.home.open = false;
            other.app.recoverable = copies.clone();
            other.frames(4);
            other.widget("Discard").unwrap()
        };
        h.app.home.open = false;
        Startup::scan(&dir).install(&mut h.app, Duration::MAX);
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.step(&json!({"start": "sketch.rectangle.two_point"})).unwrap();
        h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
        assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1);
        app_up(&mut h.app);
        h.frames_at_rest(2.0, 0.01);
        assert!(h.widget("Discard").is_none());
        let undo = h.app.session.undo.len();
        h.step(&json!({"click": discard})).unwrap();
        assert!(h.app.session.undo.len() > undo, "the second click completed the rectangle");
        assert_eq!(recovery::orphans(&dir).len(), 5);

        h.step(&json!({"key": "Escape"})).unwrap();
        assert!(h.app.tool.is_none() && h.app.session.active_sketch.is_some());
        h.frames_at_rest(2.0, 0.01);
        assert!(h.widget("Discard").is_none());
        h.step(&json!({"start": "sketch.finish"})).unwrap();
        assert!(h.app.session.active_sketch.is_none());
        h.frames_at_rest(1.3, 0.01);
        assert!(h.widget("Discard").is_some());
        assert_eq!(offered(&h.app).len(), 5);
    }

    #[test]
    fn startup_recovery_waits_for_home_then_later_keeps_all_five_copies() {
        let mut h = crate::scenario::Harness::new();
        let dir = h.dir.join("recovery");
        let copies = crashed_designs(&dir, 5);
        let contents = || {
            copies
                .iter()
                .map(|e| {
                    let read = |ext: &str| fs::read(dir.join(format!("{}.{ext}", e.id))).unwrap();
                    (read("json"), read("sc"))
                })
                .collect::<Vec<_>>()
        };
        let before = contents();
        h.app.preferences.reopen_designs = false;
        let files = documents::designs_to_reopen(&h.app);
        h.app.home.open = h.app.preferences.home_on_launch(!files.is_empty(), false, false);
        Startup::scan(&dir).install(&mut h.app, Duration::MAX);
        for _ in 0..4 {
            h.frame();
            assert!(crate::scenario::handle_at("home:recovery:recover").is_none());
            assert!(offered(&h.app).is_empty());
        }
        assert_eq!(describe(&h.app).unwrap()["designs"].as_array().unwrap().len(), 5);
        app_up(&mut h.app);
        h.frames_at_rest(0.7, 0.01);
        assert!(offered(&h.app).is_empty(), "Home alone during the initial pause");
        for pressed in [true, false] {
            h.frame_with(vec![egui::Event::PointerButton {
                pos: egui::pos2(1500.0, 920.0),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
            assert!(offered(&h.app).is_empty(), "a click on Home cannot land on Discard");
        }
        h.frames_at_rest(0.7, 0.01);
        assert!(offered(&h.app).is_empty(), "the click restarted the pause");
        h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(800.0, 500.0))]);
        h.frames_at_rest(0.7, 0.01);
        assert!(offered(&h.app).is_empty(), "pointer motion restarted the pause");
        h.frame_with(vec![egui::Event::Text(" ".into())]);
        h.frames_at_rest(0.7, 0.01);
        assert!(offered(&h.app).is_empty(), "typing restarted the pause");
        h.frames_at_rest(0.6, 0.01);
        assert!(crate::scenario::handle_at("home:recovery:recover").is_some());
        assert!(h.widget("Later").is_none());
        assert!(documents::active_is_blank(&h.app));
        h.step(&json!({"click": {"handle": "home:recovery:recover"}})).unwrap();
        h.frames(2);
        for i in 0..5 {
            assert!(crate::scenario::handle_at(&format!("home:recovery:{i}:recover")).is_some());
            assert!(crate::scenario::handle_at(&format!("home:recovery:{i}:discard")).is_some());
        }
        h.app.home.open = false;
        h.frames(3);
        h.step(&json!({"widget": "Later"})).unwrap();
        h.frames(3);
        assert!(describe(&h.app).is_none());
        assert!(close(&mut h.app).is_empty());
        assert_eq!(contents(), before);
        let mut next = crate::scenario::Harness::new();
        start(&mut next.app, &dir, Duration::MAX);
        next.frames(3);
        assert_eq!(offered(&next.app).len(), 5);
        assert!(copies.iter().all(|entry| offered(&next.app).contains(entry)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn startup_recovery_waits_for_reopened_tabs_and_only_acts_on_the_chosen_copy() {
        let mut h = crate::scenario::Harness::new();
        let dir = h.dir.join("recovery");
        let copies = crashed_designs(&dir, 5);
        h.app.home.open = false;
        h.app.preferences.reopen_designs = true;
        for i in 0..2 {
            let path = h.dir.join(format!("part{i}.sc"));
            fs::write(&path, solidcraft_engine::io::write_design(&h.app.session.doc).unwrap()).unwrap();
            h.app.preferences.open_designs.push(path.to_string_lossy().into_owned());
        }
        let (started, worker) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started, wait));
        let files = documents::designs_to_reopen(&h.app);
        h.app.open_handed_files(files.into_iter().map(|file| (file, false)));
        Startup::scan(&dir).install(&mut h.app, Duration::MAX);
        worker.recv_timeout(Duration::from_secs(60)).unwrap();
        h.frame();
        assert!(h.widget("Later").is_none());
        app_up(&mut h.app);
        h.frames_at_rest(1.3, 0.05);
        assert!(!h.app.file_load.idle());
        assert!(h.widget("Later").is_none() && offered(&h.app).is_empty());
        release.send(()).unwrap();
        h.settle();
        assert_eq!(h.app.docs.count(), 2);
        h.frames_at_rest(1.3, 0.01);
        assert!(h.widget("Later").is_some());
        assert_eq!(describe(&h.app).unwrap()["designs"].as_array().unwrap().len(), 5);
        answer(&mut h.app, "discard", Some(&copies[1].id)).unwrap();
        assert!(!recovery::orphans(&dir).contains(&copies[1]));
        answer(&mut h.app, "recover", Some(&copies[3].id)).unwrap();
        h.settle();
        assert_eq!(h.app.session.doc.name, copies[3].name);
        assert!(h.app.session.is_dirty());
        let remaining = recovery::orphans(&dir);
        assert_eq!(remaining.len(), 3);
        for i in [0, 2, 4] {
            assert!(remaining.contains(&copies[i]) && offered(&h.app).contains(&copies[i]));
        }
    }

    #[test]
    fn closing_before_the_recovery_offer_keeps_old_and_new_work_separate() {
        let mut h = crate::scenario::Harness::new();
        let dir = h.dir.join("recovery");
        let old = crashed_designs(&dir, 1);
        Startup::scan(&dir).install(&mut h.app, Duration::ZERO);
        name(&mut h.app, "New work");
        edit(&mut h.app);
        h.frame();
        assert!(offered(&h.app).is_empty());
        assert!(close(&mut h.app).is_empty());
        let copies = recovery::orphans(&dir);
        assert_eq!(copies.len(), 2);
        assert!(copies.contains(&old[0]));
        assert!(copies.iter().any(|e| e.name == "New work"));
    }

    #[test]
    fn file_view_recovery_is_inline_and_the_design_workspace_keeps_the_prompt() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = true;
        h.app.recoverable = vec![entry("a", "Bracket"), entry("b", "Housing")];
        h.frames(4);
        assert!(crate::scenario::handle_at("home:recovery:recover").is_some());
        assert!(h.widget("Later").is_none(), "the recovery window must not cover File view");
        assert_eq!(h.app.recoverable.len(), 2);
        h.step(&json!({"click": {"handle": "home:recover"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::handle_at("home:recovery:0:recover").is_some());
        assert!(crate::scenario::handle_at("home:recovery:1:discard").is_some());
        assert!(h.widget("Later").is_none());
        h.app.home.open = false;
        h.frames(4);
        assert!(h.widget("Later").is_some());
        assert_eq!(h.app.recoverable.len(), 2);
    }

    #[test]
    fn recovered_sessions_are_a_card_with_one_row_each_and_later_keeps_them_for_next_launch() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.recoverable = vec![entry("a", "Bracket"), entry("b", "Housing")];
        h.frames(4);
        assert!(crate::scenario::handle_at("dialog:close").is_some(), "a kit card");
        assert!(h.widget("Recover").is_some() && h.widget("Discard").is_some() && h.widget("Later").is_some());
        assert!(crate::scenario::handle_at("dialog:cell:Bracket").is_some(), "one row per design");
        assert!(crate::scenario::handle_at("dialog:cell:Housing").is_some());
        h.step(&json!({"widget": "Later"})).unwrap();
        h.frames(2);
        assert!(h.app.recoverable.is_empty(), "Later hides the card for this launch");
    }

    /// #43621: Discard in the window deletes the copy at once, also while a batch holds its checkpoint
    /// in the design shown, or left it there because its client ended.
    #[test]
    fn discard_in_the_window_does_not_wait_for_a_batch() {
        let (mut app, dir) = app("discard-held", Duration::from_secs(3600));
        let mut lost = Session::default();
        lost.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        let mut saver = Autosaver::new(&dir, Duration::ZERO).unwrap();
        assert!(saver.save(&lost).unwrap());
        drop(saver);
        let entry = recovery::orphans(&dir).pop().unwrap();
        app.run("edit.checkpoint", json!({"internal": true, "held": true})).unwrap();
        apply(&mut app, entry, false);
        assert!(recovery::orphans(&dir).is_empty());
        // A copy that is gone already is no error.
        app.set_status("before", false);
        delete(&mut app, "1-2-3", dir.to_str());
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some("before"));
        fs::remove_dir_all(dir).unwrap();
    }

    /// #43621: a copy whose design file alone is still there after Discard is named with its path.
    #[test]
    fn discard_in_the_window_names_a_copy_it_could_not_delete() {
        let (mut app, dir) = app("discard-left", Duration::from_secs(3600));
        fs::create_dir_all(&dir).unwrap();
        let left = dir.join("1-2-3.sc");
        fs::write(&left, "locked").unwrap();
        delete(&mut app, "1-2-3", dir.to_str());
        let (text, _, error) = app.status.clone().unwrap();
        assert!(error && text.contains(&left.display().to_string()), "{text}");
        fs::remove_dir_all(dir).unwrap();
    }

    /// #43621: a client that may only read the recovery folder discards nothing there, neither through
    /// `ui.recover` nor at the delete itself; the copy is still offered.
    #[test]
    fn a_client_that_may_only_read_the_folder_discards_no_copy() {
        use solidcraft_engine::io::vfs::{PathScope, scoped};
        let (mut app, dir) = app("discard-read-only", Duration::from_secs(3600));
        let mut lost = Session::default();
        lost.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        let mut saver = Autosaver::new(&dir, Duration::ZERO).unwrap();
        assert!(saver.save(&lost).unwrap());
        drop(saver);
        app.recoverable = recovery::orphans(&dir);
        let id = app.recoverable[0].id.clone();
        let read_only = || Some(PathScope::new([dir.clone()]).with_read_only([dir.clone()]));
        assert!(scoped(read_only(), || answer(&mut app, "discard", None)).is_err());
        scoped(read_only(), || delete(&mut app, &id, dir.to_str()));
        assert_eq!((recovery::orphans(&dir).len(), app.recoverable.len()), (1, 1));
        scoped(Some(PathScope::new([dir.clone()])), || answer(&mut app, "discard", None)).unwrap();
        assert_eq!((recovery::orphans(&dir).len(), app.recoverable.len()), (0, 0));
        fs::remove_dir_all(dir).unwrap();
    }

    /// #43621: `ui.recover` from a client limited to its folders discards nothing outside them, and the
    /// copy is still offered; from one that may use the recovery folder it does.
    #[test]
    fn a_client_limited_to_its_folders_discards_no_copy_outside_them() {
        let (mut app, dir) = app("discard-scoped", Duration::from_secs(3600));
        let mut lost = Session::default();
        lost.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        let mut saver = Autosaver::new(&dir, Duration::ZERO).unwrap();
        assert!(saver.save(&lost).unwrap());
        drop(saver);
        app.recoverable = recovery::orphans(&dir);
        let own = dir.with_extension("own");
        fs::create_dir_all(&own).unwrap();
        for (folder, allowed) in [(&own, false), (&dir, true)] {
            let params = json!({"action": "discard", "allow_paths": [folder]});
            let (request, _answer) = crate::ControlRequest::new("ui.recover", params);
            let crate::control::Outcome::Done(reply) = crate::control::handle(&mut app, &egui::Context::default(), &request) else {
                panic!("answered at once");
            };
            assert_eq!(reply["ok"], allowed, "{reply}");
            assert_eq!((recovery::orphans(&dir).len(), app.recoverable.len()), if allowed { (0, 0) } else { (1, 1) }, "{reply}");
        }
        fs::remove_dir_all(own).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    /// #9299: Discard all asks first; Cancel keeps every entry, confirming discards them all.
    #[test]
    fn discard_all_asks_first_then_discards_every_listed_autosave() {
        let (mut crashed, dir) = app("discard-all", Duration::ZERO);
        for i in 0..3 {
            if i > 0 {
                documents::new_tab(&mut crashed);
            }
            name(&mut crashed, &format!("Design {i}"));
            edit(&mut crashed);
        }
        tick_and_wait(&mut crashed);
        drop(crashed);
        assert_eq!(recovery::orphans(&dir).len(), 3);

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        start(&mut h.app, &dir, Duration::from_secs(3600));
        h.frames(4);
        assert_eq!(h.app.recoverable.len(), 3);
        assert!(crate::scenario::handle_at("recovery:discard_all").is_some());
        h.step(&json!({"widget": "Discard all"})).unwrap();
        h.frames(2);
        assert!(h.app.recovery_discard_all, "Discard all opens its confirmation");
        assert!(h.widget("Cancel").is_some() && h.widget("Discard all").is_some(), "a confirmation first");
        assert!(h.widget("Discard 3 autosaves?").is_some(), "the title counts the autosaves");
        assert!(h.widget("Later").is_none(), "the confirmation replaces the list");
        assert_eq!(recovery::orphans(&dir).len(), 3, "nothing discarded before the answer");
        h.step(&json!({"widget": "Cancel"})).unwrap();
        h.frames(2);
        assert!(h.widget("Later").is_some(), "Cancel goes back to the list");
        assert_eq!(h.app.recoverable.len(), 3);
        assert_eq!(recovery::orphans(&dir).len(), 3);

        h.step(&json!({"widget": "Discard all"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Discard all"})).unwrap();
        h.frames(2);
        assert!(h.app.recoverable.is_empty());
        assert!(!h.app.recovery_discard_all);
        assert!(recovery::orphans(&dir).is_empty(), "every listed autosave is gone");
        assert!(h.widget("Later").is_none());
        drop(h);
        let _ = fs::remove_dir_all(dir);
    }
}
