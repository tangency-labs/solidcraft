//! The window while the app gets ready (#1210). The window stays hidden until its first frame is
//! drawn, so the setup that is slow on some computers (the recovery scan, a design to open) runs in
//! later frames, one step each, behind a light "Starting" page: the first frame only paints that
//! page, and each later one runs the next step and names the one after it. A step can also wait
//! for work on another thread, so the window keeps drawing and answering (moving, minimizing)
//! while it runs.
//!
//! Work the start page does not need (the 3D view's shader compile) runs beside the app instead
//! ([`Starting::beside`]): it starts with the first step and goes on after the page is gone, so the
//! start page is usable without waiting for it. A design opened meanwhile says, in its view, that
//! the view is still being prepared.
//!
//! The slow work itself runs on a [`Worker`] where it can: the window keeps drawing and answering
//! (moving, minimizing) meanwhile, and closing the app waits for it ([`Worker::wait`]).
//!
//! The steps run from the app's logic, which eframe keeps calling for a minimized or occluded window
//! without painting it. Nobody sees the page then, so the rest of the setup runs at once: the app
//! is ready when the window comes back, as it was when all of it ran before the window opened.

use std::collections::VecDeque;

use egui::{Align2, FontId, Id, Sense, Stroke, ViewportCommand, vec2};

use crate::ui_kit::{Container, Surface};
use solidcraft_theme::Tokens;

/// How often the page is drawn while a step waits for its worker.
const WAIT_FRAME: std::time::Duration = std::time::Duration::from_millis(100);

/// One step of the setup, run on its own frame with what it sets up (`T`, the app); `true` once it
/// is done, `false` to be asked again next frame.
pub type Step<T> = Box<dyn FnMut(&mut T, &egui::Context) -> bool>;

/// The steps still to run. `T` is what they set up: the desktop app's window state.
pub struct Starting<T> {
    steps: VecDeque<(&'static str, Step<T>)>,
    /// Whether a frame showed the page yet: no step runs before it has.
    shown: bool,
    total: usize,
    /// Work that runs beside the app, asked each logic call until it says it is done.
    beside: Vec<Step<T>>,
}

impl<T> Default for Starting<T> {
    fn default() -> Self {
        Self { steps: VecDeque::new(), shown: false, total: 0, beside: Vec::new() }
    }
}

impl<T> Starting<T> {
    /// A step, after the ones already added. `label` (a message id; empty for none) says on the
    /// page what is being done while the step runs.
    #[must_use]
    pub fn then(self, label: &'static str, step: impl FnOnce(&mut T, &egui::Context) + 'static) -> Self {
        let mut step = Some(step);
        self.until(label, move |target, ctx| {
            if let Some(step) = step.take() {
                step(target, ctx);
            }
            true
        })
    }

    /// A step that is asked once a frame until it says it is done: one that waits for a worker
    /// thread, keeping the window drawing meanwhile.
    #[must_use]
    pub fn until(mut self, label: &'static str, step: impl FnMut(&mut T, &egui::Context) -> bool + 'static) -> Self {
        self.steps.push_back((label, Box::new(step)));
        self.total += 1;
        self
    }

    /// Work that runs beside the app rather than before it: asked first in the frame the first
    /// step runs (after the page is up), then at each logic call, also once the page is gone,
    /// until it says it is done. Nothing waits for it: the app draws as soon as the steps are done.
    #[must_use]
    pub fn beside(mut self, step: impl FnMut(&mut T, &egui::Context) -> bool + 'static) -> Self {
        self.beside.push(Box::new(step));
        self
    }

    /// Whether every step has run: the app draws itself.
    pub fn done(&self) -> bool {
        self.steps.is_empty()
    }

    /// Whether the work beside the app is done too: startup is over.
    pub fn settled(&self) -> bool {
        self.done() && self.beside.is_empty()
    }

    /// The start of a frame: on the first one nothing runs (the page goes up first); on each
    /// later one, the next step; every step left while the window is minimized or occluded.
    /// Returns whether the app is still starting, so this frame shows the page again.
    pub fn logic(&mut self, target: &mut T, ctx: &egui::Context) -> bool {
        let hidden = ctx.input(|i| i.viewport().visible() == Some(false));
        if !self.shown && !hidden {
            self.shown = true;
            ctx.request_repaint();
            return !self.done();
        }
        self.shown = true;
        self.beside.retain_mut(|step| !step(target, ctx));
        let mut waiting = false;
        while let Some((_, step)) = self.steps.front_mut() {
            if !step(target, ctx) {
                waiting = true;
                break;
            }
            self.steps.pop_front();
            if !hidden {
                break;
            }
        }
        if self.done() {
            return false;
        }
        if waiting {
            // A few frames a second keep the bar moving; drawing flat out would take the GPU (or a
            // software renderer's CPU) from the work being waited for. Input still draws at once.
            ctx.request_repaint_after(WAIT_FRAME);
        } else {
            ctx.request_repaint();
        }
        true
    }

    /// The page: the name, a progress bar and what the next step does, in the theme's colours.
    /// Dragging it moves the window (there may be no OS title bar yet).
    pub fn ui(&self, ui: &mut egui::Ui) {
        let t = Tokens::get();
        let label = self.steps.front().map_or("", |(label, _)| *label);
        let done = self.total - self.steps.len();
        Container::new(ui.ctx(), Surface::Viewport).central().frame(Container::new(ui.ctx(), Surface::Viewport).edge_frame(t.panel)).show(ui, |ui| {
            let rect = ui.max_rect();
            let response = ui.interact(rect, Id::unique("starting-drag"), Sense::click_and_drag());
            if response.drag_started_by(egui::PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            let painter = ui.painter();
            let c = rect.center();
            painter.text(c - vec2(0.0, 28.0), Align2::CENTER_BOTTOM, "SolidCraft", FontId::proportional(t.font_display), t.text);
            // Steps done of all of them; a step that runs long holds the bar where it is.
            let bar = egui::Rect::from_center_size(c, vec2(240.0, 4.0));
            painter.rect_filled(bar, 2.0, t.border);
            let share = if self.total == 0 { 1.0 } else { done as f32 / self.total as f32 };
            let filled = bar.width() * share.clamp(0.0, 1.0);
            painter.rect_filled(egui::Rect::from_min_size(bar.min, vec2(filled, bar.height())), 2.0, t.accent);
            // A light that runs along the rest of the bar: the app is busy, not stuck.
            let rest = bar.width() - filled;
            if rest > 24.0 {
                let phase = (ui.input(|i| i.time) % 1.4 / 1.4) as f32;
                let x = bar.min.x + filled + (rest - 24.0) * phase;
                painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x, bar.min.y), vec2(24.0, bar.height())), 2.0, t.accent_soft);
            }
            if !label.is_empty() {
                painter.text(
                    c + vec2(0.0, 20.0),
                    Align2::CENTER_TOP,
                    solidcraft_ui_text::tr_by_id(label),
                    FontId::proportional(t.font_body),
                    t.text_dim,
                );
            }
            painter.rect_stroke(rect, 0.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
        });
    }
}

/// Work done on a thread of its own for a setup step (the 3D view's shader compile), whose result
/// a later frame picks up. The thread asks for a frame when it is done, so the result is taken at
/// once rather than at the page's next redraw.
#[cfg(not(target_arch = "wasm32"))]
pub struct Worker<R> {
    done: std::sync::mpsc::Receiver<R>,
}

/// Where a [`Worker`]'s work is.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq, Eq)]
pub enum Poll<R> {
    /// Still running.
    Running,
    /// Finished with this result.
    Done(R),
    /// The thread ended without a result: it panicked (the panic hook has written its crash
    /// report), or the result was taken already.
    Failed,
}

#[cfg(not(target_arch = "wasm32"))]
impl<R: Send + 'static> Worker<R> {
    /// Run `work` on a thread named `name`; `wake` gets a frame when it is done. An error when the
    /// thread can't be started: the caller runs the work itself.
    pub fn spawn(name: &str, wake: egui::Context, work: impl FnOnce() -> R + Send + 'static) -> std::io::Result<Self> {
        Self::spawn_with_wake(name, move || wake.request_repaint(), work)
    }

    fn spawn_with_wake(name: &str, wake: impl FnOnce() + Send + 'static, work: impl FnOnce() -> R + Send + 'static) -> std::io::Result<Self> {
        let (send, done) = std::sync::mpsc::channel();
        std::thread::Builder::new().name(name.to_owned()).spawn(move || {
            let _ = send.send(work());
            // Work is complete, even if requesting repaint has to wait for the UI thread.
            // Release the sender before entering that callback.
            drop(send);
            wake();
        })?;
        Ok(Self { done })
    }

    /// The result, once there is one; never waits.
    pub fn poll(&self) -> Poll<R> {
        match self.done.try_recv() {
            Ok(result) => Poll::Done(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => Poll::Running,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Poll::Failed,
        }
    }

    /// Wait up to `limit` for the work to end (the app is closing: the GPU must not go away under
    /// a compile). Whether it ended in time; its result is dropped.
    pub fn wait(&self, limit: std::time::Duration) -> bool {
        !matches!(self.wait_for(limit), Poll::Running)
    }

    /// Wait up to `limit` for the work's result: [`Poll::Running`] when it isn't done in time.
    pub fn wait_for(&self, limit: std::time::Duration) -> Poll<R> {
        match self.done.recv_timeout(limit) {
            Ok(result) => Poll::Done(result),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Poll::Running,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Poll::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(output: &egui::FullOutput) -> Vec<String> {
        let mut out = Vec::new();
        for shape in &output.shapes {
            if let egui::Shape::Text(t) = &shape.shape {
                out.push(t.galley.text().to_string());
            }
        }
        out
    }

    fn three_steps() -> Starting<Vec<&'static str>> {
        Starting::default()
            .then("", |log: &mut Vec<&'static str>, _| log.push("fonts"))
            .then("starting.design", |log: &mut Vec<&'static str>, _| log.push("design"))
            .then("starting.recovery", |log: &mut Vec<&'static str>, _| log.push("recovery"))
    }

    /// What eframe does for a window it does not paint: the app's logic alone, nothing presented.
    fn logic_only(ctx: &egui::Context, starting: &mut Starting<Vec<&'static str>>, log: &mut Vec<&'static str>, info: egui::ViewportInfo) -> bool {
        let mut input = egui::RawInput::default();
        input.viewports.insert(egui::ViewportId::ROOT, info);
        let mut still = false;
        let _ = ctx.run_logic(&input, |ctx| still = starting.logic(log, ctx));
        still
    }

    fn frame(ctx: &egui::Context, starting: &mut Starting<Vec<&'static str>>, log: &mut Vec<&'static str>) -> (bool, Vec<String>) {
        // The page's labels are catalog messages: a test process installs the catalogs itself.
        crate::i18n::install();
        let mut still = false;
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))), ..Default::default() },
            |ui| {
                still = starting.logic(log, ui.ctx());
                if still {
                    starting.ui(ui);
                }
            },
        );
        output.textures_delta.clear();
        (still, texts(&output))
    }

    /// The first frame (the one that shows the window) is drawn before any step runs, however
    /// slow; each later frame runs one step and names the next.
    #[test]
    fn the_first_frame_shows_the_page_before_any_step_runs() {
        let ctx = egui::Context::default();
        let mut starting = three_steps();
        let mut log = Vec::new();

        let (still, painted) = frame(&ctx, &mut starting, &mut log);
        assert!(still);
        assert!(log.is_empty(), "no step ran before the first frame: {log:?}");
        assert!(painted.iter().any(|t| t == "SolidCraft"), "{painted:?}");
        assert!(ctx.has_requested_repaint(), "the next frame comes without input");

        let (still, painted) = frame(&ctx, &mut starting, &mut log);
        assert!(still);
        assert_eq!(log, ["fonts"]);
        assert!(painted.iter().any(|t| t == "Opening the design…"), "the page names the step the next frame runs: {painted:?}");

        let (still, painted) = frame(&ctx, &mut starting, &mut log);
        assert!(still);
        assert_eq!(log, ["fonts", "design"]);
        assert!(painted.iter().any(|t| t == "Checking for unsaved work…"), "{painted:?}");

        let (still, painted) = frame(&ctx, &mut starting, &mut log);
        assert!(!still, "the app draws this frame itself");
        assert!(starting.done());
        assert_eq!(log, ["fonts", "design", "recovery"]);
        assert!(painted.is_empty(), "{painted:?}");
    }

    #[test]
    fn no_steps_means_the_app_draws_from_the_second_frame() {
        let ctx = egui::Context::default();
        let mut starting = Starting::default();
        let mut log = Vec::new();
        assert!(!frame(&ctx, &mut starting, &mut log).0);
        assert!(!frame(&ctx, &mut starting, &mut log).0);
    }

    /// A minimized or occluded window gets the app's logic but no frames: the setup finishes
    /// there, at once, instead of waiting for the window to be painted again.
    #[test]
    fn a_window_nobody_sees_finishes_the_setup_without_frames() {
        for (minimized, occluded) in [(Some(true), None), (Some(false), Some(true))] {
            let info = egui::ViewportInfo { minimized, occluded, ..Default::default() };
            // From the launch (a window started minimized) …
            let ctx = egui::Context::default();
            let mut starting = three_steps();
            let mut log = Vec::new();
            assert!(!logic_only(&ctx, &mut starting, &mut log, info.clone()));
            assert_eq!(log, ["fonts", "design", "recovery"]);
            // … and after the page was shown, then the window minimized or covered.
            let mut starting = three_steps();
            let mut log = Vec::new();
            assert!(frame(&ctx, &mut starting, &mut log).0);
            assert!(log.is_empty());
            assert!(!logic_only(&ctx, &mut starting, &mut log, info));
            assert_eq!(log, ["fonts", "design", "recovery"]);
            assert!(starting.done());
        }
    }

    /// The steps follow the app's logic, not presented frames: logic calls alone finish the setup.
    #[test]
    fn the_setup_moves_on_with_logic_alone() {
        let ctx = egui::Context::default();
        let mut starting = three_steps();
        let mut log = Vec::new();
        let mut calls = 0;
        while logic_only(&ctx, &mut starting, &mut log, egui::ViewportInfo::default()) {
            calls += 1;
            assert!(calls < 10, "the setup never finished: {log:?}");
        }
        assert_eq!(log, ["fonts", "design", "recovery"]);
    }

    /// A step that waits for a worker (the 3D view's shader compile) is asked each frame, and the
    /// page keeps drawing and naming it meanwhile: the window answers while the work runs.
    #[test]
    fn a_step_that_waits_keeps_the_page_drawing() {
        let ctx = egui::Context::default();
        let mut polls = 0;
        let mut starting = Starting::default()
            .until("starting.view", move |log: &mut Vec<&'static str>, _| {
                polls += 1;
                if polls < 3 {
                    return false;
                }
                log.push("view");
                true
            })
            .then("starting.recovery", |log: &mut Vec<&'static str>, _| log.push("recovery"));
        let mut log = Vec::new();
        assert!(frame(&ctx, &mut starting, &mut log).0);
        for _ in 0..2 {
            let (still, painted) = frame(&ctx, &mut starting, &mut log);
            assert!(still);
            assert!(log.is_empty(), "nothing after the waiting step ran: {log:?}");
            assert!(painted.iter().any(|t| t == "Preparing the 3D view…"), "{painted:?}");
            assert!(ctx.has_requested_repaint(), "frames go on while the step waits");
        }
        let (still, painted) = frame(&ctx, &mut starting, &mut log);
        assert!(still);
        assert_eq!(log, ["view"]);
        assert!(painted.iter().any(|t| t == "Checking for unsaved work…"), "{painted:?}");
        assert!(!frame(&ctx, &mut starting, &mut log).0);
        assert_eq!(log, ["view", "recovery"]);
    }

    /// Minimized, a waiting step is asked at each of eframe's logic ticks; the steps after it run
    /// in the same tick it finishes.
    #[test]
    fn a_window_nobody_sees_waits_without_spinning_then_finishes() {
        let ctx = egui::Context::default();
        let mut polls = 0;
        let mut starting = Starting::default()
            .until("starting.view", move |log: &mut Vec<&'static str>, _| {
                polls += 1;
                if polls < 2 {
                    return false;
                }
                log.push("view");
                true
            })
            .then("starting.recovery", |log: &mut Vec<&'static str>, _| log.push("recovery"));
        let mut log = Vec::new();
        let minimized = egui::ViewportInfo { minimized: Some(true), ..Default::default() };
        assert!(logic_only(&ctx, &mut starting, &mut log, minimized.clone()), "still waiting");
        assert!(log.is_empty());
        assert!(!logic_only(&ctx, &mut starting, &mut log, minimized));
        assert_eq!(log, ["view", "recovery"]);
    }

    /// The 3D view's shader compile runs beside the app (#1210): it starts with the first step,
    /// the page never names it or waits for it, and the app draws its start page as soon as the
    /// steps are done while the compile goes on; startup is over once it ends.
    #[test]
    fn work_beside_the_app_does_not_hold_the_start_page() {
        let ctx = egui::Context::default();
        let mut polls = 0;
        let mut starting = three_steps().beside(move |log: &mut Vec<&'static str>, _| {
            polls += 1;
            log.push("view?");
            polls == 6
        });
        let mut log = Vec::new();
        let (still, painted) = frame(&ctx, &mut starting, &mut log);
        assert!(still);
        assert!(log.is_empty(), "nothing runs before the page is up: {log:?}");
        assert!(!painted.iter().any(|t| t == "Preparing the 3D view…"), "{painted:?}");
        let (_, painted) = frame(&ctx, &mut starting, &mut log);
        assert_eq!(log, ["view?", "fonts"], "the work beside starts with the first step");
        assert!(!painted.iter().any(|t| t == "Preparing the 3D view…"), "{painted:?}");
        frame(&ctx, &mut starting, &mut log);
        let (still, painted) = frame(&ctx, &mut starting, &mut log);
        assert!(!still, "the app draws itself while the work beside still runs");
        assert!(painted.is_empty(), "{painted:?}");
        assert!(starting.done());
        assert!(!starting.settled(), "startup is not over yet");
        assert_eq!(log, ["view?", "fonts", "view?", "design", "view?", "recovery"]);
        // Each later logic call asks it again, until it is done; then never again.
        for _ in 0..4 {
            assert!(!frame(&ctx, &mut starting, &mut log).0);
        }
        assert!(starting.settled());
        assert_eq!(log.iter().filter(|l| **l == "view?").count(), 6);
    }

    /// Minimized from the launch, the steps and the work beside all run in the first logic call.
    #[test]
    fn a_window_nobody_sees_starts_the_work_beside_at_once() {
        let ctx = egui::Context::default();
        let mut starting = three_steps().beside(|log: &mut Vec<&'static str>, _| {
            log.push("view");
            true
        });
        let mut log = Vec::new();
        let minimized = egui::ViewportInfo { minimized: Some(true), ..Default::default() };
        assert!(!logic_only(&ctx, &mut starting, &mut log, minimized));
        assert_eq!(log, ["view", "fonts", "design", "recovery"]);
        assert!(starting.settled());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_worker_hands_its_result_to_a_later_frame_and_asks_for_it() {
        let ctx = egui::Context::default();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let worker = Worker::spawn("test worker", ctx.clone(), move || {
            let _ = gate.recv();
            7
        })
        .unwrap();
        assert_eq!(worker.poll(), Poll::Running, "nothing before the work ends");
        go.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut polled = worker.poll();
        while polled == Poll::Running && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
            polled = worker.poll();
        }
        assert_eq!(polled, Poll::Done(7));
        // The sender is released before requesting a repaint. The result may arrive just before
        // that release; wait for completion before checking that it cannot be taken again.
        assert!(worker.wait(std::time::Duration::from_secs(10)), "the thread ends after handing over");
        assert_eq!(worker.poll(), Poll::Failed, "the result is taken once");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_worker_is_complete_even_if_the_repaint_callback_is_blocked() {
        let (entered, repainting) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        let worker = Worker::spawn_with_wake(
            "blocked repaint",
            move || {
                entered.send(()).unwrap();
                let _ = blocked.recv();
            },
            || 7,
        )
        .unwrap();
        repainting.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(worker.poll(), Poll::Done(7));
        let complete = worker.wait(std::time::Duration::ZERO);
        let after = worker.poll();
        release.send(()).unwrap();
        assert!(complete, "repaint must not keep the completed work channel open");
        assert_eq!(after, Poll::Failed);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_worker_whose_thread_panics_fails_instead_of_running_forever() {
        let worker: Worker<u32> = Worker::spawn("test worker", egui::Context::default(), || panic!("the driver gave up")).unwrap();
        assert!(worker.wait(std::time::Duration::from_secs(10)), "a panicked worker counts as ended");
        assert_eq!(worker.poll(), Poll::Failed);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn closing_waits_for_the_worker_but_not_forever() {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let worker = Worker::spawn("test worker", egui::Context::default(), move || {
            let _ = gate.recv();
        })
        .unwrap();
        assert!(!worker.wait(std::time::Duration::from_millis(20)), "still running: the wait gives up");
        go.send(()).unwrap();
        assert!(worker.wait(std::time::Duration::from_secs(10)), "ended: the wait returns");
    }

    /// The page speaks the saved language, not the thread's default English (#1210).
    #[test]
    fn the_page_speaks_the_saved_language() {
        let mut h = crate::scenario::Harness::new();
        for (language, expected) in [("de", "3D-Ansicht wird vorbereitet…"), ("en", "Preparing the 3D view…")] {
            h.app.preferences.language = language.into();
            let ctx = egui::Context::default();
            let mut starting = Starting::default().then("starting.view", |_: &mut (), _| {});
            let mut output = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))), ..Default::default() },
                |ui| {
                    starting.logic(&mut (), ui.ctx());
                    let _language = h.app.prepare_text(ui.ctx());
                    starting.ui(ui);
                },
            );
            output.textures_delta.clear();
            let painted = texts(&output);
            assert!(painted.iter().any(|t| t == expected), "{language}: {painted:?}");
        }
    }

    /// A design opened while the view's pipelines still compile (the start page no longer waits
    /// for them) shows, where the model will be, the grid pulsing and how far the pipelines are;
    /// the pipelines failed, it says so instead, and nothing keeps drawing (#1210).
    #[test]
    fn a_view_whose_pipelines_still_compile_pulses_its_grid() {
        use solidcraft_viewport_gpu::concurrent::Progress;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let message = h.app.tr_by_id("starting.view").to_owned();
        let failed = h.app.tr_by_id("starting.view_unavailable").to_owned();
        let says =
            |h: &crate::scenario::Harness, what: &str| h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == what));
        let lines = |h: &crate::scenario::Harness| -> Vec<egui::Color32> {
            let line =
                |s: &egui::epaint::ClippedShape| if let egui::Shape::LineSegment { stroke, .. } = &s.shape { Some(stroke.color) } else { None };
            h.shapes.iter().filter_map(line).collect()
        };
        // The bar's track and its filled part, by their height; other parts of the window have such
        // strips too, so what was there before is left out.
        let strips = |h: &crate::scenario::Harness| -> Vec<f32> {
            let of = |s: &egui::epaint::ClippedShape| match &s.shape {
                egui::Shape::Rect(r) if (r.rect.height() - 3.0).abs() < 0.01 => Some(r.rect.width()),
                _ => None,
            };
            h.shapes.iter().filter_map(of).collect()
        };
        h.frames(2);
        let (before, others) = (lines(&h).len(), strips(&h));
        let bar = |h: &crate::scenario::Harness| -> Vec<f32> {
            let mut all = strips(h);
            for other in &others {
                if let Some(at) = all.iter().position(|w| w == other) {
                    all.remove(at);
                }
            }
            all
        };

        h.app.viewport.gpu_preparing = true;
        h.frames(2);
        let first = lines(&h);
        assert!(first.len() > before + 20, "the grid is drawn: {} lines", first.len());
        assert!(bar(&h).is_empty(), "no bar without a true number");
        assert!(!says(&h, &message), "the grid says it, not words");
        for _ in 0..12 {
            h.frame();
        }
        assert_ne!(lines(&h), first, "it pulses");

        let progress = Progress::of(4);
        h.app.viewport.loading.progress = Some(progress.clone());
        h.frame();
        assert_eq!(bar(&h).iter().filter(|w| **w > 0.0).count(), 1, "an empty track: {:?}", bar(&h));
        progress.finish_one();
        h.frame();
        let widths = bar(&h);
        assert!((widths[1] / widths[0] - 0.25).abs() < 1e-3, "one of four done: {widths:?}");

        for _ in 0..1000 {
            h.frame();
        }
        assert!(says(&h, &message), "a long wait is explained in words too");

        h.app.gpu_unavailable();
        h.frames(2);
        assert!(says(&h, &failed) && !says(&h, &message), "a compile that failed says that instead");
        assert!(bar(&h).is_empty() && lines(&h).len() <= before, "and the loading view is gone");
        assert!(!h.app.viewport.gpu_preparing);
    }

    /// Once the pipelines are in use the loading view fades, then draws nothing and asks for no
    /// more frames.
    #[test]
    fn the_loading_view_fades_and_then_costs_nothing() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.viewport.gpu_preparing = true;
        h.app.viewport.loading.progress = Some(solidcraft_viewport_gpu::concurrent::Progress::of(4));
        h.frames(3);
        assert!(h.app.viewport.loading.shown());
        h.app.viewport.gpu_preparing = false;
        h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        h.frame();
        assert!(h.app.viewport.loading.shown(), "it fades rather than going at once");
        for _ in 0..60 {
            h.frame();
        }
        assert!(!h.app.viewport.loading.shown());
        assert!(h.app.viewport.loading.progress.is_none());
    }

    /// A view whose pipelines could not be built says so where the model would be, instead of
    /// staying empty (#1210).
    #[test]
    fn a_view_without_its_pipelines_says_it_cannot_draw() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let message = h.app.tr_by_id("starting.view_unavailable").to_owned();
        let painted = |h: &crate::scenario::Harness| h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == message));
        h.frames(2);
        assert!(!painted(&h), "a view that only has no device yet (the harness) says nothing");
        h.app.gpu_unavailable();
        h.frames(2);
        assert!(painted(&h), "the view says it cannot draw the model");
        assert!(h.app.viewport.gpu_unavailable);
    }
}
