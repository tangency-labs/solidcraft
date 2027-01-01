//! A drawing's views drawn off the window's thread (#4892 B7): working a view's lines out takes long
//! enough on a large design that the window must keep drawing meanwhile. Each view, and each
//! shaded picture's setup, is worked out on a worker from a copy of the session, and taken up only
//! when nothing it was asked from has changed (`drawing_scene::finish`). Several views are worked out
//! at the same time (#43319). The drawing page calls [`tick`] each frame.

use solidcraft_engine::drawing_scene::{self, Done};

use crate::SolveApp;

/// A view being drawn on a worker thread.
pub struct Drawing {
    /// The work, and how long the worker took over it.
    done: std::sync::mpsc::Receiver<(Done, std::time::Duration)>,
    /// The view being drawn (none: a picture's setup), and when it was asked for.
    view: Option<u64>,
    asked: web_time::Instant,
    /// How far the worker has got through the stage it is in (#33179).
    progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    /// The highest [`percent`] shown for this view.
    shown: std::cell::Cell<usize>,
}

/// The stages a view goes through, in their order, and where each ends in percent of the view: the
/// exact lines' bodies, then, for bodies drawn from their mesh, the meshes, their index, their
/// projection and what they hide.
const STAGES: [(&str, usize); 5] = [("hidden_lines", 50), ("dxf_meshes", 65), ("dxf_index", 75), ("dxf_projection", 80), ("dxf_occlusion", 100)];

/// One line in the log for each view drawn: how long its lines took to work out, how long they
/// then waited for the window to take them, and the two together. A view that takes long says
/// where the time went.
fn log_view(view: u64, worked: std::time::Duration, total: std::time::Duration) {
    let waited = total.saturating_sub(worked);
    log::info!(
        "drawing view {}: worked out in {:.3} s, waited {:.3} s for the window, {:.3} s in all",
        solidcraft_engine::doc::ids::encode(view),
        worked.as_secs_f64(),
        waited.as_secs_f64(),
        total.as_secs_f64()
    );
}

/// How far the view nearest its end has got, of those being drawn on workers, in percent of the whole
/// view: none while no stage has reported (#33179).
pub fn percent(app: &SolveApp) -> Option<usize> {
    app.drawing_jobs.iter().filter_map(Drawing::percent).max()
}

impl Drawing {
    /// How far this view has got. It never goes back, though some views go through a stage again.
    fn percent(&self) -> Option<usize> {
        if let Some((name, done, total)) = self.progress.work()
            && let Some(at) = STAGES.iter().position(|(stage, _)| *stage == name)
        {
            let from = at.checked_sub(1).and_then(|before| STAGES.get(before)).map_or(0, |(_, end)| *end);
            let to = STAGES.get(at).map_or(from, |(_, end)| *end);
            let now = from + (to - from).saturating_mul(done) / total.max(1);
            self.shown.set(self.shown.get().max(now));
            return Some(self.shown.get());
        }
        Some(self.shown.get()).filter(|shown| *shown > 0)
    }
}

/// The views drawn at the same time at most: one for every two cores, up to the four standard views a
/// new drawing starts with. Each view holds memory of its own while it is drawn, and each already runs
/// on every core: on four cores, four at once finish no sooner than two, and the first shows much later.
#[cfg(not(target_arch = "wasm32"))]
fn most_views() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).clamp(1, 4))
}

/// Whether no drawing view is being drawn on a worker thread.
pub fn idle(app: &SolveApp) -> bool {
    app.drawing_jobs.is_empty()
}

/// Takes up what the workers have done, then starts on the next views out of date or picture to set
/// up, and says whether any work is still waiting. In the browser, or when no thread can start, it does
/// that work here.
pub fn tick(app: &mut SolveApp) -> bool {
    let mut running = Vec::new();
    for drawing in std::mem::take(&mut app.drawing_jobs) {
        match drawing.done.try_recv() {
            Ok((done, worked)) => {
                if let Some(view) = drawing.view {
                    log_view(view, worked, drawing.asked.elapsed());
                }
                drawing_scene::finish(&mut app.session, done);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => running.push(drawing),
            // The worker stopped without lines: the view is asked for again once the others are done.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
    }
    app.drawing_jobs = running;
    #[cfg(not(target_arch = "wasm32"))]
    while app.drawing_jobs.len() < most_views() {
        let first = app.drawing_jobs.is_empty();
        let job = if first { drawing_scene::begin(&mut app.session) } else { drawing_scene::begin_beside(&mut app.session) };
        let Some(job) = job else { break };
        let Some(drawing) = start(job) else {
            // No thread to draw on: draw here, as before, when nothing else is being drawn.
            if first {
                drawing_scene::cancel(&mut app.session);
            }
            break;
        };
        app.drawing_jobs.push(drawing);
    }
    if !app.drawing_jobs.is_empty() {
        return true;
    }
    // Nothing long waiting: the dimensions out of date are read here (they are quick), and a
    // picture set up draws its bands for a few milliseconds, as `step` does.
    drawing_scene::step(&mut app.session)
}

/// Does `job` on a worker thread; none when it can't start.
#[cfg(not(target_arch = "wasm32"))]
fn start(job: drawing_scene::Job) -> Option<Drawing> {
    let (tx, done) = std::sync::mpsc::channel();
    let (view, asked) = (job.view(), web_time::Instant::now());
    let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    let watching = progress.clone();
    let work = move || {
        let began = web_time::Instant::now();
        let done = solidcraft_engine::doc::progress::watch(watching, || job.run());
        let _ = tx.send((done, began.elapsed()));
    };
    solidcraft_kernel::kernel_thread("drawing view").spawn(work).ok()?;
    Some(Drawing { done, view, asked, progress, shown: Default::default() })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use solidcraft_engine::doc::drawing::view::{View, ViewKind, ViewPlace};
    use solidcraft_engine::doc::drawing_view::{ViewDirection, ViewOverrides};
    use solidcraft_engine::drawing_scene;
    use solidcraft_engine::geom::drawing_view::NamedView;

    #[test]
    fn startup_recovery_wakes_after_the_last_drawing_job_finishes() {
        use crate::recovery_ui::{Startup, app_up};
        use std::time::Duration;

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20})).unwrap();
        let dir = h.dir.join("recovery");
        let mut saver = solidcraft_engine::recovery::Autosaver::new(&dir, Duration::ZERO).unwrap();
        assert!(saver.save(&h.app.session).unwrap());
        drop(saver);
        Startup::scan(&dir).install(&mut h.app, Duration::MAX);
        h.app.run("drawing.create", json!({})).unwrap();
        h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "position_mm": [140, 180]})).unwrap();
        crate::drawing_workspace::enter(&mut h.app, true).unwrap();

        // Hold a real result until all startup repaints have expired. The sheet
        // consumes it after recovery has already checked for work in that frame.
        let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
        drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        let job = drawing_scene::begin(&mut h.app.session).unwrap();
        let (tx, done) = std::sync::mpsc::channel();
        let (view, asked) = (job.view(), web_time::Instant::now());
        h.app.drawing_jobs.push(super::Drawing { done, view, asked, progress: Default::default(), shown: Default::default() });
        app_up(&mut h.app);
        h.frames_at_rest(2.0, 0.05);
        assert!(!super::idle(&h.app) && h.widget("Later").is_none());
        tx.send((job.run(), Duration::from_secs(2))).unwrap();
        h.frames_at_rest(0.99, 0.01);
        assert!(super::idle(&h.app));
        h.frame();
        assert!(!crate::recovery_ui::offer_ready(&h.app), "still within the quiet second after the sheet finished");
        h.frame();
        assert!(!crate::recovery_ui::offer_ready(&h.app), "the first frame past the deadline lets the sheet settle");
        h.frames_at_rest(0.2, 0.01);
        assert!(h.widget("Later").is_some(), "no input needed after the sheet finished");
    }

    /// One frame starts as many of a new drawing's four standard views as may be drawn at the same time
    /// (#43319), and the sheet ends at the one built at once, byte for byte.
    #[test]
    fn the_standard_views_are_drawn_at_the_same_time() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20})).unwrap();
        h.app.run("drawing.create", json!({"standard_views": true})).unwrap();
        let sheet = h.app.session.drawing("test").unwrap().sheets[0].id;
        drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        assert!(super::tick(&mut h.app));
        assert_eq!(h.app.drawing_jobs.len(), super::most_views());
        while super::tick(&mut h.app) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let shown = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        let d = h.app.session.drawing("test").unwrap().clone();
        let built = drawing_scene::build(&h.app.session, &d, sheet).unwrap();
        assert!(shown.stale.is_empty() && super::idle(&h.app));
        assert_eq!(serde_json::to_string(&*shown.scene).unwrap(), serde_json::to_string(&built.scene).unwrap());
    }

    /// Ticked until nothing is being drawn, the window ends at the sheet built at once, byte for
    /// byte, its dimension read too, with the design and its undo steps as they were.
    #[test]
    fn ticks_draw_the_sheet_beside_the_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let mut d = (**h.app.session.drawing("test").unwrap()).clone();
        let mut ids = solidcraft_engine::doc::ids::IdSource::seeded(4892);
        let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
        let mut front = 0;
        for (at, view) in [([120.0, 150.0], NamedView::Front), ([280.0, 150.0], NamedView::Right)] {
            let id = d.allocate_id(&mut ids).unwrap();
            if view == NamedView::Front {
                front = id;
            }
            let kind = ViewKind::Base { source, view: ViewDirection::Named(view) };
            d.add_views([Arc::new(View {
                id,
                sheet,
                kind,
                place: ViewPlace::At(at),
                settings: ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() },
                reference_shown_percent: 0.0,
                centre_marks: None,
                breaks: None,
                label: None,
                rotation: 0.0,
                name: String::new(),
            })]);
        }
        h.app.session.doc_mut().put_drawing(Arc::new(d));
        // The plate's top front edge, read once no view is waiting.
        let view = solidcraft_engine::doc::ids::encode(front);
        h.app.run("drawing.dimension.add", json!({"view": view, "kind": {"length": {"edge": [50, 0, 20]}}})).unwrap();
        let (doc, undo) = (h.app.session.doc.to_json(), h.app.session.undo.len());
        drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        for _ in 0..10_000 {
            if !super::tick(&mut h.app) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let shown = drawing_scene::extract(&mut h.app.session, sheet).unwrap();
        let d = h.app.session.drawing("test").unwrap().clone();
        let built = drawing_scene::build(&h.app.session, &d, sheet).unwrap();
        assert!(shown.stale.is_empty() && shown.stale_dimensions.is_empty() && super::idle(&h.app));
        assert_eq!(serde_json::to_string(&*shown.scene).unwrap(), serde_json::to_string(&built.scene).unwrap());
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc, undo));
    }

    /// The sheet's hint says how far the view on the worker has got, as the worker's watch reports
    /// its stages, and nothing before a stage has reported. It only goes up, also where the view
    /// goes through an earlier stage again (#33179).
    #[test]
    fn the_view_being_drawn_says_how_far_it_has_got() {
        let mut h = crate::scenario::Harness::new();
        let (_tx, rx) = std::sync::mpsc::channel();
        let progress = Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let (view, asked, shown) = (None, web_time::Instant::now(), Default::default());
        h.app.drawing_jobs = vec![super::Drawing { done: rx, view, asked, progress: progress.clone(), shown }];
        assert_eq!(super::percent(&h.app), None);
        let stages = [
            (("hidden_lines", 1, 2), 25),
            (("dxf_meshes", 0, 3), 50),
            (("dxf_index", 1, 2), 70),
            (("dxf_occlusion", 64, 128), 90),
            (("dxf_meshes", 1, 3), 90),
            (("another", 1, 3), 90),
            (("dxf_occlusion", 128, 128), 100),
        ];
        solidcraft_engine::doc::progress::watch(progress, || {
            for ((name, done, total), want) in stages {
                solidcraft_engine::kernel::watch::current().unwrap().progress(name, done, total);
                assert_eq!(super::percent(&h.app), Some(want), "{name} {done}/{total}");
            }
        });
    }
}
