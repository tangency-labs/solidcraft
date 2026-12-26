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

/// How far the view being drawn on a worker has got, in percent of the whole view: none while no
/// stage has reported (#33179). It never goes back, though some views go through a stage again.
pub fn percent(app: &SolveApp) -> Option<usize> {
    let job = app.drawing_job.as_ref()?;
    if let Some((name, done, total)) = job.progress.work()
        && let Some(at) = STAGES.iter().position(|(stage, _)| *stage == name)
    {
        let from = at.checked_sub(1).and_then(|before| STAGES.get(before)).map_or(0, |(_, end)| *end);
        let to = STAGES.get(at).map_or(from, |(_, end)| *end);
        let now = from + (to - from).saturating_mul(done) / total.max(1);
        job.shown.set(job.shown.get().max(now));
        return Some(job.shown.get());
    }
    Some(job.shown.get()).filter(|shown| *shown > 0)
}

/// Whether no drawing view is being drawn on a worker thread.
pub fn idle(app: &SolveApp) -> bool {
    app.drawing_job.is_none()
}

/// Takes up what a worker has done, then starts on the next view out of date or picture to set up,
/// and says whether any work is still waiting. In the browser, or when no thread can start, it does
/// that work here.
pub fn tick(app: &mut SolveApp) -> bool {
    if let Some(drawing) = &app.drawing_job {
        match drawing.done.try_recv() {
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
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watching = progress.clone();
        let worker = std::thread::Builder::new().name("drawing view".into()).spawn(move || {
            let began = web_time::Instant::now();
            let done = solidcraft_engine::doc::progress::watch(watching, || job.run());
            let _ = tx.send((done, began.elapsed()));
        });
        if worker.is_ok() {
            app.drawing_job = Some(Drawing { done: rx, view, asked, progress, shown: Default::default() });
            return true;
        }
        // No thread to draw on: draw here, as before.
        drawing_scene::cancel(&mut app.session);
    }
    drawing_scene::step(&mut app.session)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use solidcraft_engine::doc::drawing::view::{View, ViewKind, ViewPlace};
    use solidcraft_engine::doc::drawing_view::{ViewDirection, ViewOverrides};
    use solidcraft_engine::drawing_scene;
    use solidcraft_engine::geom::drawing_view::NamedView;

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

    /// The sheet's hint says how far the view on the worker has got, as the worker's watch reports
    /// its stages, and nothing before a stage has reported. It only goes up, also where the view
    /// goes through an earlier stage again (#33179).
    #[test]
    fn the_view_being_drawn_says_how_far_it_has_got() {
        let mut h = crate::scenario::Harness::new();
        let (_tx, rx) = std::sync::mpsc::channel();
        let progress = Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let (view, asked, shown) = (None, web_time::Instant::now(), Default::default());
        h.app.drawing_job = Some(super::Drawing { done: rx, view, asked, progress: progress.clone(), shown });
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
