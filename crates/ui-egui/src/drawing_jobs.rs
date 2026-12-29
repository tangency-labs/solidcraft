//! A drawing's views drawn off the window's thread (#4892 B7): working a view's lines out takes long
//! enough on a large design that the window must keep drawing meanwhile. Each view, and each
//! shaded picture's setup, is worked out on a worker from a copy of the session, and taken up only
//! when nothing it was asked from has changed (`drawing_scene::finish`). The drawing page calls
//! [`tick`] each frame.

use solidcraft_engine::drawing_scene::{self, Done};

use crate::SolveApp;

/// A view being drawn on a worker thread.
pub struct Drawing {
    /// The work, and how long the worker took over it.
    /// None in a test that keeps the views out of date ([`hold`]): nothing is waited for.
    done: Option<std::sync::mpsc::Receiver<(Done, std::time::Duration)>>,
    /// The view being drawn (none: a picture's setup), and when it was asked for.
    view: Option<u64>,
    asked: web_time::Instant,
}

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

/// Whether no drawing view is being drawn on a worker thread.
pub fn idle(app: &SolveApp) -> bool {
    app.drawing_job.as_ref().is_none_or(|drawing| drawing.done.is_none())
}

/// Takes up what a worker has done, then starts on the next view out of date or picture to set up,
/// and says whether any work is still waiting. In the browser, or when no thread can start, it does
/// that work here.
pub fn tick(app: &mut SolveApp) -> bool {
    if let Some(drawing) = &app.drawing_job {
        let Some(done) = &drawing.done else { return true };
        match done.try_recv() {
            Ok((done, worked)) => {
                if let Some(view) = drawing.view {
                    log_view(view, worked, drawing.asked.elapsed());
                }
                drawing_scene::finish(&mut app.session, done);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            // The worker stopped without lines: the view is asked for again below.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
        app.drawing_job = None;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Nothing long waiting: the dimensions out of date are read here (they are quick), and a
        // picture set up draws its bands for a few milliseconds, as `step` does.
        let Some(job) = drawing_scene::begin(&mut app.session) else { return drawing_scene::step(&mut app.session) };
        let (tx, rx) = std::sync::mpsc::channel();
        let (view, asked) = (job.view(), web_time::Instant::now());
        let worker = std::thread::Builder::new().name("drawing view".into()).spawn(move || {
            let began = web_time::Instant::now();
            let done = job.run();
            let _ = tx.send((done, began.elapsed()));
        });
        if worker.is_ok() {
            app.drawing_job = Some(Drawing { done: Some(rx), view, asked });
            return true;
        }
        // No thread to draw on: draw here, as before.
        drawing_scene::cancel(&mut app.session);
    }
    drawing_scene::step(&mut app.session)
}

/// Puts a job that never ends in the place of the drawing's worker, so a test keeps the views out
/// of date until [`release`]. It counts as idle, so the test's clicks don't wait for it.
#[cfg(test)]
pub(crate) fn hold(app: &mut SolveApp) {
    app.drawing_job = Some(Drawing { done: None, view: None, asked: web_time::Instant::now() });
}

/// Lets [`tick`] start on the views [`hold`] kept out of date.
#[cfg(test)]
pub(crate) fn release(app: &mut SolveApp) {
    app.drawing_job = None;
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
        h.app.drawing_job = Some(super::Drawing { done: Some(done), view: job.view(), asked: web_time::Instant::now() });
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
        assert!(shown.stale.is_empty() && shown.stale_dimensions.is_empty() && h.app.drawing_job.is_none());
        assert_eq!(serde_json::to_string(&*shown.scene).unwrap(), serde_json::to_string(&built.scene).unwrap());
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc, undo));
    }
}
