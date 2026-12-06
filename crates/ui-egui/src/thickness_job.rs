//! A Thickness analysis measuring the shown bodies beside the window (T-4815): on a large design
//! the measuring takes seconds, and on the window's thread it froze the app. While a Thickness
//! analysis is on and a shown solid body has no measurement yet, [`tick`] starts a worker
//! ([`solidcraft_engine::Session::start_thickness_job`]); the view colours each body as it is
//! done. The work is a row of the operations panel (bodies done of how many) whose X, like Esc,
//! stops it: the bodies done stay coloured, and running the analysis again measures the rest.

use crate::SolveApp;
use crate::operations::Outcome;

/// A Thickness analysis measuring on a worker.
pub struct Measuring {
    pub(crate) job: solidcraft_engine::ThicknessJob,
    /// Names the operations-panel row, so a later measuring is not taken for this one.
    pub(crate) serial: u64,
    /// The session it measures for: one in another tab is not this one's.
    session: u64,
}

/// The operations-panel row's key for `m`.
pub(crate) fn key(m: &Measuring) -> String {
    format!("thickness:{}", m.serial)
}

/// Start measuring what a Thickness analysis wants measured, take up a finished measuring, and
/// keep the window drawing while one runs (each body is coloured as it is done).
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(m) = &app.thickness_measuring {
        let theirs = m.session == app.session.uid;
        if m.job.finished() || !theirs {
            let Some(m) = app.thickness_measuring.take() else { return };
            if !theirs {
                m.job.cancel();
            }
            let outcome = if m.job.progress.is_cancelled() { Outcome::Cancelled } else { Outcome::Done };
            crate::operations::ended(app, &key(&m), outcome);
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
    }
    if let Some(job) = app.session.start_thickness_job() {
        app.thickness_measuring = Some(Measuring { job, serial: crate::operations::serial(), session: app.session.uid });
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Stop a running measuring (Esc, or its row's X). `false` when none is running.
pub fn cancel(app: &mut SolveApp) -> bool {
    match &app.thickness_measuring {
        Some(m) if !m.job.progress.is_cancelled() => {
            m.job.cancel();
            true
        }
        _ => false,
    }
}

/// Draw frames until a Thickness analysis has measured every shown body beside the window.
#[cfg(test)]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    h.frames(1);
    while h.app.thickness_measuring.is_some() || h.app.session.thickness_wanted() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(1);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// T-4815: the command returns at once on the window's thread, naming what is still to
    /// measure; the frames go on while a worker measures (an operations row counts the bodies),
    /// and each body is coloured when it is done.
    #[test]
    fn a_thickness_analysis_measures_beside_the_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 4})).unwrap();
        let out = h.app.run("inspect.thickness", json!({"min": 2})).unwrap();
        assert_eq!(out["measuring"].as_array().map(Vec::len), Some(1), "{out}");
        let st = h.app.session.model.state();
        assert!(crate::viewport::thickness_of_for_tests(&h.app, &st.bodies[0]).is_none(), "nothing measured on the window's thread");
        h.frames(1);
        let m = h.app.thickness_measuring.as_ref().expect("a worker measures");
        let row = crate::operations::current(&h.app).into_iter().find(|r| r.key == super::key(m)).expect("the measuring is an operation");
        assert!(row.cancellable());
        super::settle(&mut h);
        let map = crate::viewport::thickness_of_for_tests(&h.app, &st.bodies[0]).expect("measured and coloured");
        assert!(map.values.iter().all(|v| v.is_finite()));
        let out = h.app.run("inspect.thickness", json!({"min": 2})).unwrap();
        assert!(out.get("measuring").is_none(), "{out}");
        assert!((out["thinnest"]["thickness"].as_f64().unwrap() - 4.0).abs() < 1e-9, "{out}");
    }

    /// Esc stops the measuring at its next check, and it is not started again by itself.
    #[test]
    fn escape_stops_a_thickness_analysis_measuring() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for k in 0..6 {
            let x = 40 * k;
            h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 4, "corner": [x, 0, 0], "body_name": format!("B{k}")})).unwrap();
        }
        h.app.run("inspect.thickness", json!({})).unwrap();
        h.frames(1);
        assert!(h.app.thickness_measuring.is_some());
        assert!(super::cancel(&mut h.app), "Esc's cancel stops it");
        super::settle(&mut h);
        assert!(h.app.thickness_measuring.is_none() && !h.app.session.thickness_wanted());
        h.frames(3);
        assert!(h.app.thickness_measuring.is_none(), "not started again by itself");
    }
}
