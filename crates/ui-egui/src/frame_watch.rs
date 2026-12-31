//! How long the window thread spends on each frame, by what the app is doing (#3053): the window
//! must stay responsive through every phase of opening a design. `SOLIDCRAFT_PROFILE_FRAMES=1`
//! logs every frame slower than [`SLOW_MS`] with its phase; tests read [`Watch::slowest`].
//!
//! A frame that does not end is written down while it runs (#29140): once the crash journal is
//! on, a watcher thread ([`Watcher`]) wakes every [`LOOK_MS`], and when the frame in progress has
//! run [`STUCK_MS`] it writes one line naming the control request running, or else the step the
//! frame is in, into the crash journal (`crash::window_stuck`) and the app's log. A window closed
//! because it stopped responding is then reported at the next start with what it was doing. A
//! normal frame only stores its start time and the names of its steps.
//!
//! A frame written down goes on being placed (#32464): it is written down again when it has moved
//! to another step or request, at most once every [`RETELL_MS`], and when it ends, its line lists
//! the steps that took [`STEP_MS`] or more, with their times. The frame runs from the start of
//! `SolveApp::logic` to the end of `SolveApp::ui`.

use crate::SolveApp;

/// A frame slower than this is logged (ms).
pub(crate) const SLOW_MS: f64 = 50.0;

/// A frame still running after this long is written down while it runs (ms): before Windows
/// calls the window "Not Responding" (5 s), so a window closed then already has its line.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const STUCK_MS: u64 = 3000;
/// How often the watcher looks at the frame in progress (ms).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const LOOK_MS: u64 = 500;
/// A frame written down that has moved to another step or request since its last line is written
/// down again, at most this often (ms).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const RETELL_MS: u64 = 10_000;
/// The end of a frame written down lists the steps that took this long or more (ms).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const STEP_MS: f64 = 100.0;

#[derive(Default)]
pub(crate) struct Watch {
    began: Option<f64>,
    phase: &'static str,
    /// This frame's named steps so far, and when the last one ended (ms).
    steps: Vec<(&'static str, f64)>,
    last: f64,
    /// The slowest frame so far: ms, and the phase it was in.
    pub slowest: (f64, &'static str),
    /// Watches for a frame that does not end, once the crash journal is on.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) watcher: Option<Watcher>,
}

#[cfg(test)]
impl Watch {
    /// The last frame's named steps and their milliseconds (the scaling measurements read them).
    pub(crate) fn steps(&self) -> &[(&'static str, f64)] {
        &self.steps
    }
}

/// What the app is doing this frame, as far as opening a design goes.
pub(crate) fn phase(app: &SolveApp) -> &'static str {
    if let Some(p) = crate::file_load::phase(app) {
        return p;
    }
    if crate::open_meshing::active(app) { "loading parts" } else { "idle" }
}

/// The frame starts (before any of its work).
pub(crate) fn begin(app: &mut SolveApp) {
    let now = crate::now_ms();
    app.frame_watch.began = Some(now);
    app.frame_watch.last = now;
    app.frame_watch.steps.clear();
    app.frame_watch.phase = phase(app);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let w = &mut app.frame_watch;
        if w.watcher.is_none() && solidcraft_engine::crash::enabled() {
            w.watcher = Watcher::start(STUCK_MS, LOOK_MS, Box::new(to_journal));
        }
        if let Some(watcher) = &w.watcher {
            watcher.live.frame_begins(w.phase);
        }
    }
}

/// How long the current frame has been running, or `None` outside a frame.
pub(crate) fn elapsed(app: &SolveApp) -> Option<std::time::Duration> {
    let began = app.frame_watch.began?;
    let ms = (crate::now_ms() - began).max(0.0);
    Some(std::time::Duration::from_secs_f64(ms / 1000.0))
}

#[cfg(test)]
pub(crate) fn set_elapsed_for_tests(app: &mut SolveApp, elapsed: std::time::Duration) {
    let now = crate::now_ms();
    app.frame_watch.began = Some(now - elapsed.as_secs_f64() * 1000.0);
    app.frame_watch.last = now;
}

/// A named step of this frame's work ended: a slow frame is logged with them.
pub(crate) fn step(app: &mut SolveApp, name: &'static str) {
    let now = crate::now_ms();
    let w = &mut app.frame_watch;
    if w.began.is_some() && w.steps.len() < 32 {
        w.steps.push((name, now - w.last));
    }
    w.last = now;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(watcher) = &w.watcher {
        let mut at = watcher.live.at();
        at.after = Some(name);
        at.within = None;
    }
}

/// The frame's work enters `name`, a step that [`step`] ends: a frame stuck there names it.
pub(crate) fn enters(app: &mut SolveApp, name: &'static str) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(watcher) = &app.frame_watch.watcher {
        watcher.live.at().within = Some(name);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, name);
}

/// The frame's work is done: its last step is what ran after the last named one.
pub(crate) fn end(app: &mut SolveApp) {
    step(app, "after the UI");
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(watcher) = &app.frame_watch.watcher {
        watcher.live.frame_ends(&app.frame_watch.steps);
    }
    let Some(began) = app.frame_watch.began.take() else { return };
    let ms = crate::now_ms() - began;
    // The phase the frame started in names it (a frame that finishes an open did that work).
    let phase = app.frame_watch.phase;
    if ms > app.frame_watch.slowest.0 {
        app.frame_watch.slowest = (ms, phase);
    }
    if ms > SLOW_MS && solidcraft_engine::geom::env::var_os("PROFILE_FRAMES").is_some() {
        let steps: Vec<String> = app.frame_watch.steps.iter().filter(|(_, t)| *t >= 1.0).map(|(n, t)| format!("{n} {t:.0}")).collect();
        solidcraft_engine::note!("SolidCraft slow frame: {ms:.0} ms ({phase}) [{}]", steps.join(", "));
    }
}

/// A pass that ran the app's logic alone, with nothing drawn after it, is over: the frame it
/// began is not left running while the window waits for the next one.
pub(crate) fn logic_only_ends(app: &mut SolveApp) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(watcher) = &app.frame_watch.watcher {
        watcher.live.frame_ends(&app.frame_watch.steps);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = app;
}

/// A drawn pass begins: its frame goes on from the logic before it, or starts here when that
/// logic ended its own frame (a second layout pass, whose logic runs without fresh input).
pub(crate) fn ui_begins(app: &mut SolveApp) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(watcher) = &app.frame_watch.watcher {
        watcher.live.frame_goes_on(app.frame_watch.phase);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = app;
}

/// What ran before [`request_begins`], put back by [`request_ends`] (`None`: no watcher).
pub(crate) type Running = Option<Option<String>>;

/// A control request starts on the window thread: a frame stuck in it names its method and
/// command. Nothing is done without a watcher.
pub(crate) fn request_begins(app: &SolveApp, req: &crate::control::ControlRequest) -> Running {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let watcher = app.frame_watch.watcher.as_ref()?;
        Some(watcher.live.at().request.replace(request_label(req)))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, req);
        None
    }
}

/// How a frame stuck in control request `req` names it: its method and command.
#[cfg(not(target_arch = "wasm32"))]
fn request_label(req: &crate::control::ControlRequest) -> String {
    let mut label: String = req.method.chars().take(80).collect();
    if let Some(command) = req.params.get("command").and_then(serde_json::Value::as_str) {
        label.push(' ');
        label.extend(command.chars().take(120));
    }
    label
}

/// A control request for a background tab runs on the window thread until this is dropped: a
/// frame stuck in it names it as [`request_begins`] names the shown tab's, saying where it runs.
#[must_use]
pub(crate) struct BackgroundRequest {
    /// The watcher's state, and what ran before (`None`: no watcher).
    #[cfg(not(target_arch = "wasm32"))]
    was: Option<(std::sync::Arc<stuck::Live>, Option<String>)>,
}

/// A control request for a background tab starts on the window thread ([`BackgroundRequest`]).
/// Takes the app's watch alone, for callers that hold the rest of the app.
pub(crate) fn background_request(watch: &Watch, req: &crate::control::ControlRequest) -> BackgroundRequest {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let was = watch.watcher.as_ref().map(|watcher| {
            let label = format!("{} on a background tab", request_label(req));
            (std::sync::Arc::clone(&watcher.live), watcher.live.at().request.replace(label))
        });
        BackgroundRequest { was }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (watch, req);
        BackgroundRequest {}
    }
}

impl Drop for BackgroundRequest {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((live, was)) = self.was.take() {
            live.at().request = was;
        }
    }
}

/// The request [`request_begins`] named is over.
pub(crate) fn request_ends(app: &SolveApp, was: Running) {
    #[cfg(not(target_arch = "wasm32"))]
    if let (Some(watcher), Some(was)) = (&app.frame_watch.watcher, was) {
        watcher.live.at().request = was;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, was);
}

/// The app's own line: into the crash journal, and the app's log, which a clean exit keeps.
#[cfg(not(target_arch = "wasm32"))]
fn to_journal(line: Line) {
    log::warn!("{}", line.text());
    match line {
        Line::Stuck { what, ms } => solidcraft_engine::crash::window_stuck(Some(&what), ms),
        Line::Ended { ms, .. } => solidcraft_engine::crash::window_stuck(None, ms),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use stuck::{Line, Watcher};

#[cfg(not(target_arch = "wasm32"))]
mod stuck {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    use super::{RETELL_MS, STEP_MS};

    /// Set in [`Live::began`] once the frame's line is written.
    const TOLD: u64 = 1 << 63;

    /// What the watcher writes.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum Line {
        /// The frame in progress has run `ms` milliseconds, doing `what`.
        Stuck { what: String, ms: u64 },
        /// That frame ended after `ms` milliseconds; its steps of [`STEP_MS`] or more, in the
        /// order they ran, with their milliseconds.
        Ended { ms: u64, steps: Vec<(&'static str, u64)> },
    }

    impl Line {
        /// The line as the app's log writes it.
        pub(crate) fn text(&self) -> String {
            match self {
                Line::Stuck { what, ms } => format!("the window has been in one frame for {ms} ms, {what}"),
                Line::Ended { ms, steps } if steps.is_empty() => format!("that frame ended after {ms} ms"),
                Line::Ended { ms, steps } => {
                    let steps: Vec<String> = steps.iter().map(|(name, ms)| format!("{name} {ms} ms")).collect();
                    format!("that frame ended after {ms} ms: {}", steps.join(", "))
                }
            }
        }
    }

    pub(crate) type Write = Box<dyn Fn(Line) + Send + Sync>;

    /// Where the frame in progress is.
    #[derive(Default)]
    pub(crate) struct At {
        phase: &'static str,
        /// The last named step that ended this frame.
        pub(super) after: Option<&'static str>,
        /// The step the frame entered ([`super::enters`]), until it ends.
        pub(super) within: Option<&'static str>,
        /// The control request running on the window thread: its method and command.
        pub(super) request: Option<String>,
        /// When this frame's last line was written (ms after the watch began), and the place it
        /// named.
        told: Option<(u64, String)>,
    }

    impl At {
        fn describe(&self) -> String {
            let place = match (self.within, self.after) {
                (Some(step), _) => format!("in the step \"{step}\""),
                (None, Some(step)) => format!("after the step \"{step}\""),
                (None, None) => "before its first step".to_string(),
            };
            match &self.request {
                Some(request) => format!("running {request} ({place}, {})", self.phase),
                None => format!("{place} ({})", self.phase),
            }
        }
    }

    /// What the window thread and the watcher share.
    pub(crate) struct Live {
        origin: Instant,
        /// When the frame in progress began, in ms after `origin` plus one, with [`TOLD`] once
        /// its line is written; 0 between frames.
        began: AtomicU64,
        at: Mutex<At>,
        stop: Mutex<bool>,
        wake: Condvar,
        stuck_ms: u64,
        write: Write,
    }

    impl Live {
        pub(crate) fn new(stuck_ms: u64, write: Write) -> Live {
            Live {
                origin: Instant::now(),
                began: AtomicU64::new(0),
                at: Mutex::default(),
                stop: Mutex::new(false),
                wake: Condvar::new(),
                stuck_ms,
                write,
            }
        }

        /// Milliseconds since this watch began (a monotonic clock).
        pub(crate) fn ms(&self) -> u64 {
            u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX).min(u64::MAX >> 2)
        }

        pub(super) fn at(&self) -> MutexGuard<'_, At> {
            self.at.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// When the frame in progress began (ms after this watch began), if one is.
        #[cfg(test)]
        pub(crate) fn began(&self) -> Option<u64> {
            (self.began.load(Ordering::Acquire) & !TOLD).checked_sub(1)
        }

        pub(crate) fn frame_begins(&self, phase: &'static str) {
            {
                let mut at = self.at();
                at.phase = phase;
                at.after = None;
                at.within = None;
                at.told = None;
            }
            self.began.store(self.ms() + 1, Ordering::Release);
        }

        pub(crate) fn frame_goes_on(&self, phase: &'static str) {
            if self.began.load(Ordering::Acquire) == 0 {
                self.frame_begins(phase);
            }
        }

        /// The frame in progress ends, after `steps` (its named steps and their milliseconds):
        /// a frame written down writes its end, with its steps of [`STEP_MS`] or more.
        pub(crate) fn frame_ends(&self, steps: &[(&'static str, f64)]) {
            let b = self.began.swap(0, Ordering::AcqRel);
            if b & TOLD != 0 {
                // The frame's line is written under `at`: taking it waits for that line.
                let _at = self.at();
                let steps = steps.iter().filter(|(_, ms)| *ms >= STEP_MS).map(|(name, ms)| (*name, ms.round() as u64)).collect();
                (self.write)(Line::Ended { ms: self.ms().saturating_sub((b & !TOLD) - 1), steps });
            }
        }

        /// One look at `now` (ms after this watch began): the frame in progress is written down
        /// once it has run the watch's time, counted from when it began or from `awake` (when
        /// the watcher last found the machine had slept), whichever is later; once written down,
        /// again when it is somewhere else, [`RETELL_MS`] or more after its last line. Whether it
        /// wrote.
        pub(crate) fn look(&self, now: u64, awake: u64) -> bool {
            let b = self.began.load(Ordering::Acquire);
            if b & TOLD != 0 {
                return self.look_again(b, now);
            }
            if b == 0 || now.saturating_sub((b - 1).max(awake)) < self.stuck_ms {
                return false;
            }
            let mut at = self.at();
            // The frame may have ended since: then there is nothing to write.
            if self.began.compare_exchange(b, b | TOLD, Ordering::AcqRel, Ordering::Acquire).is_err() {
                return false;
            }
            let what = at.describe();
            (self.write)(Line::Stuck { what: what.clone(), ms: now.saturating_sub(b - 1) });
            at.told = Some((now, what));
            true
        }

        /// A look at a frame already written down (`b`, with [`TOLD`]): written down again if it
        /// is somewhere else than its last line said, [`RETELL_MS`] or more after that line.
        fn look_again(&self, b: u64, now: u64) -> bool {
            let mut at = self.at();
            // The frame may have ended since, and another begun: its own look comes first.
            if self.began.load(Ordering::Acquire) != b {
                return false;
            }
            let Some((when, said)) = &at.told else { return false };
            if now.saturating_sub(*when) < RETELL_MS {
                return false;
            }
            let what = at.describe();
            if what == *said {
                return false;
            }
            (self.write)(Line::Stuck { what: what.clone(), ms: now.saturating_sub((b & !TOLD) - 1) });
            at.told = Some((now, what));
            true
        }
    }

    /// The watcher thread; stopped and joined when dropped (the window closes).
    pub(crate) struct Watcher {
        pub(crate) live: Arc<Live>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Watcher {
        /// A watcher that writes a frame down once it has run `stuck_ms`, looking every
        /// `look_ms`. `None` when no thread could be started.
        pub(crate) fn start(stuck_ms: u64, look_ms: u64, write: Write) -> Option<Watcher> {
            let live = Arc::new(Live::new(stuck_ms, write));
            let watched = Arc::clone(&live);
            let thread = std::thread::Builder::new().name("frame watch".into()).spawn(move || watch(&watched, look_ms)).ok()?;
            Some(Watcher { live, thread: Some(thread) })
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            *self.live.stop.lock().unwrap_or_else(PoisonError::into_inner) = true;
            self.live.wake.notify_all();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// Sleep `look_ms`, look, until stopped. Nothing runs between looks.
    fn watch(live: &Live, look_ms: u64) {
        let mut last = live.ms();
        let mut awake = last;
        let mut stop = live.stop.lock().unwrap_or_else(PoisonError::into_inner);
        while !*stop {
            stop = live.wake.wait_timeout(stop, Duration::from_millis(look_ms)).unwrap_or_else(PoisonError::into_inner).0;
            if *stop {
                break;
            }
            drop(stop);
            let now = live.ms();
            // Woken much later than asked: the machine slept (or this thread could not run), so
            // the frame is timed from now on.
            if now.saturating_sub(last) >= live.stuck_ms.max(look_ms.saturating_mul(2)) {
                awake = now;
            }
            last = now;
            live.look(now, awake);
            stop = live.stop.lock().unwrap_or_else(PoisonError::into_inner);
        }
    }
}
