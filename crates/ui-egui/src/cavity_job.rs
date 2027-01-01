//! The cavity check of the Overhang Analysis card: whether each cavity of the shown bodies has a way
//! out wide enough for the powder of a print (#45016). While it is on, [`tick`] checks the shown
//! bodies beside the window ([`solidcraft_engine::Session::start_cavity_job`]), and again after
//! every change of the design or of the width. The work is a row of the operations panel whose X,
//! like Esc, stops it and turns the check off.

use cad_values::Vec3;
use solidcraft_engine::schema::cavity_openings::{CavityReport, CavityStatus};
use solidcraft_engine::{CavityCheck, CavityJob, SurfaceAnalysis};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::operations::Outcome;
use crate::ui_kit::{DetailFinding, DetailSetting, DetailValue, Details};
use crate::viewport::Proj;

/// The check, while it is on.
pub(crate) struct Checking {
    /// The clear width a way out must have, in mm.
    pub(crate) min_opening: f64,
    /// The session it checks: one in another tab is not this one's.
    session: u64,
    /// The check of the bodies as they are, and what names its operations-panel row.
    pub(crate) job: Option<(u64, CavityJob)>,
    /// Whether the panel was told of its end.
    told: bool,
}

impl Checking {
    /// The check under way.
    pub(crate) fn running(&self) -> Option<(String, &CavityJob)> {
        self.job.as_ref().filter(|(_, job)| !job.finished()).map(|(serial, job)| (key(*serial), job))
    }

    fn found(&self) -> Option<&CavityCheck> {
        self.job.as_ref()?.1.found()
    }
}

fn key(serial: u64) -> String {
    format!("cavities:{serial}")
}

/// Turn the check on for a clear width of `min_opening` mm (or on with another width), or off.
pub(crate) fn set(app: &mut SolveApp, min_opening: Option<f64>) {
    drop_job(app);
    app.cavity_check = min_opening.map(|min_opening| Checking { min_opening, session: app.session.uid, job: None, told: false });
}

/// End the job of the check on now, saying so in the operations panel.
fn drop_job(app: &mut SolveApp) {
    let Some(on) = &mut app.cavity_check else { return };
    let Some((serial, job)) = on.job.take() else { return };
    let told = std::mem::take(&mut on.told);
    if !job.finished() {
        job.cancel();
    }
    if !told {
        crate::operations::ended(app, &key(serial), outcome(job.found().is_some(), job.progress.is_cancelled()));
    }
}

/// How a check ended that `found` something or not, and was `cancelled` or not: one that was not and
/// has nothing to show failed.
fn outcome(found: bool, cancelled: bool) -> Outcome {
    match (found, cancelled) {
        (true, _) => Outcome::Done,
        (false, true) => Outcome::Cancelled,
        (false, false) => Outcome::Failed(tr!("ui.cavities_unchecked").to_owned()),
    }
}

/// Start what is to be checked, end what is out of date, and keep the window drawing while a check
/// runs.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(on) = &app.cavity_check else { return };
    if on.session != app.session.uid || !matches!(app.session.analysis, Some(SurfaceAnalysis::Overhang { .. })) {
        set(app, None);
        return;
    }
    if on.job.as_ref().is_some_and(|(_, job)| !app.session.cavity_job_current(job)) {
        drop_job(app);
    }
    let Some(on) = &mut app.cavity_check else { return };
    match &on.job {
        None => {
            if let Some(job) = app.session.start_cavity_job(on.min_opening) {
                on.job = Some((crate::operations::serial(), job));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        Some((_, job)) if !job.finished() => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        Some((serial, job)) if !on.told => {
            on.told = true;
            let (key, outcome) = (key(*serial), outcome(job.found().is_some(), job.progress.is_cancelled()));
            crate::operations::ended(app, &key, outcome);
            ctx.request_repaint();
        }
        Some(_) => {}
    }
}

/// Stop a check under way (Esc, or its row's X) and turn it off. `false` when none runs.
pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let runs = app.cavity_check.as_ref().is_some_and(|on| on.running().is_some());
    if runs {
        set(app, None);
    }
    runs
}

/// The check's part of the Overhang Analysis card.
pub(crate) fn describe(app: &SolveApp, details: &mut Details) {
    let field = |id: &str, label: &str, value| DetailSetting { id: id.into(), label: label.to_owned(), value, enabled: true, stacked: true };
    let on = app.cavity_check.as_ref();
    details.settings.push(DetailSetting { stacked: false, ..field("cavities", tr!("ui.cavities_check"), DetailValue::Check(on.is_some())) });
    let Some(on) = on else { return };
    let width = DetailValue::Length { value: on.min_opening, units: app.session.doc.units.clone(), decimals: app.preferences.length_decimals };
    details.settings.push(field("min_opening", tr!("ui.cavities_min_opening"), width));
    if let Some(caption) = &mut details.caption {
        caption.push('\n');
        caption.push_str(tr!("ui.cavities_caption"));
    }
    details.findings_title = tr!("ui.cavities").to_owned();
    let row = |id: String, label: String, value: String, warning: bool| DetailFinding { id, label, value, warning, target: false };
    let Some(found) = on.found() else {
        let label = if on.running().is_some() { tr!("ui.cavities_checking") } else { tr!("ui.cavities_unchecked") };
        details.findings.push(row("state".into(), label.to_owned(), String::new(), on.running().is_none()));
        return;
    };
    let report = &found.report;
    details.findings_count = Some(report.cavities.len().to_string());
    let named = |body: &str, text: &str| if report.cavities.iter().any(|c| c.body != body) { format!("{body}: {text}") } else { text.to_owned() };
    for (i, c) in report.cavities.iter().enumerate() {
        details.findings.push(DetailFinding {
            id: i.to_string(),
            label: named(&c.body, status(c)),
            value: c.opening.as_ref().map_or_else(String::new, |o| format!("⌀ {}", crate::prefs::show_mm(app, o.clear_width_mm, 1))),
            warning: c.status != CavityStatus::WideEnough,
            target: true,
        });
    }
    if report.cavities.is_empty() && report.complete {
        details.findings.push(row("none".into(), tr!("ui.cavities_none").to_owned(), String::new(), false));
    }
    for (i, left) in report.unchecked.iter().enumerate() {
        let label = format!("{}: {}", left.body, tr!("ui.cavities_unchecked"));
        details.findings.push(row(format!("unchecked:{i}"), label, String::new(), true));
    }
}

fn status(c: &CavityReport) -> &'static str {
    match c.status {
        CavityStatus::Sealed => tr!("ui.cavities_sealed"),
        CavityStatus::TooSmall => tr!("ui.cavities_too_small"),
        CavityStatus::WideEnough => tr!("ui.cavities_wide_enough"),
        CavityStatus::Unchecked => tr!("ui.cavities_unchecked"),
    }
}

/// Points that hold cavity `id` of the card's list and its narrowest place, to bring into view.
pub(crate) fn target(app: &SolveApp, id: &str) -> Option<Vec<Vec3>> {
    let mark = app.cavity_check.as_ref()?.found()?.marks.get(id.parse::<usize>().ok()?)?;
    Some(mark.ball.iter().flatten().chain(&mark.opening).copied().collect())
}

/// Draw each cavity's largest ball, the narrowest place on its way out and the line between them,
/// seen through the body.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj, t: &Tokens) {
    let Some(found) = app.cavity_check.as_ref().and_then(Checking::found) else { return };
    let line = |points: &[Vec3], width: f32, colour: egui::Color32| {
        for w in points.windows(2) {
            if let [a, b] = w
                && let (Some(a), Some(b)) = (proj.to_screen(*a), proj.to_screen(*b))
            {
                painter.line_segment([a, b], egui::Stroke::new(width, colour));
            }
        }
    };
    for (c, mark) in found.report.cavities.iter().zip(&found.marks) {
        let colour = match c.status {
            CavityStatus::Sealed => t.error,
            CavityStatus::TooSmall | CavityStatus::Unchecked => t.warning,
            CavityStatus::WideEnough => t.accent,
        };
        for circle in &mark.ball {
            line(circle, 1.0, colour.gamma_multiply(0.6));
        }
        if let Some(link) = &mark.link {
            line(link, 1.0, colour);
        }
        line(&mark.opening, 3.0, colour);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;
    use crate::ui_kit::{DetailEvent, DetailValue, Details};

    /// The issue's cube, a 20 mm void in 30 mm, with a hole of Ø2 through its floor, under an
    /// Overhang Analysis.
    fn part() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 30, "width": 30, "height": 30, "body_name": "Part"})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [5, 5, 5], "operation": "cut"})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [15, 15, -1], "radius": 1, "height": 7, "operation": "cut"})).unwrap();
        h.app.run("inspect.overhang", json!({})).unwrap();
        h.frames(2);
        h
    }

    fn effect(h: &Harness) -> solidcraft_engine::status_items::StatusItem {
        h.app.session.status_items().into_iter().find(|e| e.command == "inspect.overhang").unwrap()
    }

    fn card(h: &Harness) -> Details {
        crate::viewport_details::description(&h.app, &effect(h))
    }

    fn send(h: &mut Harness, event: DetailEvent) {
        let owner = crate::viewport_status::identity(&effect(h));
        let ctx = h.ctx.clone();
        crate::viewport_details::dispatch(&mut h.app, &ctx, &owner, event);
    }

    fn settle(h: &mut Harness) {
        h.frames(2);
        while h.app.cavity_check.as_ref().is_some_and(|on| on.running().is_some()) {
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        h.frames(1);
    }

    fn rows(h: &Harness) -> Vec<(String, String, bool)> {
        card(h).findings.into_iter().map(|f| (f.label, f.value, f.warning)).collect()
    }

    /// #45016: the card's check runs beside the window, lists the cavity with the width of its
    /// throat, checks again after an edit and for another width, and ends with the analysis.
    #[test]
    fn the_overhang_card_checks_the_cavities_and_again_after_an_edit() {
        let mut h = part();
        assert!(card(&h).findings.is_empty() && !card(&h).settings.iter().any(|s| s.id == "min_opening"));
        send(&mut h, DetailEvent::Change("cavities".into(), DetailValue::Check(true)));
        h.frames(1);
        let (key, _) = h.app.cavity_check.as_ref().unwrap().running().expect("beside the window");
        let row = crate::operations::current(&h.app).into_iter().find(|r| r.key == key).expect("the check is an operation");
        assert!(row.cancellable());
        settle(&mut h);
        assert_eq!(rows(&h), [("Too small".to_owned(), "⌀ 2.00 mm".to_owned(), true)]);
        // it is shown: the cavity and its throat are brought into view
        let points = super::target(&h.app, "0").unwrap();
        assert!(points.iter().any(|p| p.z < 6.0) && points.iter().any(|p| p.z > 24.0), "{points:?}");
        // (whole, also in a view much taller than it is wide)
        h.call("ui.resize", json!({"width": 600, "height": 1400}));
        h.frames(3);
        send(&mut h, DetailEvent::Target("0".into()));
        h.frames(2);
        while h.app.cam_anim.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        let rect = h.app.viewport.rect.unwrap();
        assert!(rect.height() > 2.0 * rect.width(), "{rect:?}");
        let proj = crate::viewport::projection(&h.app, rect);
        let off: Vec<_> = points.iter().filter_map(|p| proj.to_screen(*p)).filter(|p| !rect.contains(*p)).collect();
        assert!(off.is_empty(), "{off:?} outside {rect:?}");

        let length = |mm| DetailValue::Length { value: mm, units: "mm".into(), decimals: 2 };
        send(&mut h, DetailEvent::Change("min_opening".into(), length(1.5)));
        settle(&mut h);
        assert_eq!(rows(&h), [("Wide enough".to_owned(), "⌀ 2.00 mm".to_owned(), false)]);
        send(&mut h, DetailEvent::Change("min_opening".into(), length(4.0)));
        h.app.run("solid.cylinder", json!({"base": [15, 15, -1], "radius": 3, "height": 7, "operation": "cut"})).unwrap();
        settle(&mut h);
        assert_eq!(rows(&h), [("Wide enough".to_owned(), "⌀ 6.00 mm".to_owned(), false)]);

        h.app.run("inspect.overhang", json!({"clear": true})).unwrap();
        h.frames(1);
        assert!(h.app.cavity_check.is_none());
    }

    /// A check that ended without a result is not told as done: it was cancelled, or it failed.
    #[test]
    fn a_check_without_a_result_is_not_done() {
        use crate::operations::Outcome;
        assert_eq!(super::outcome(true, false), Outcome::Done);
        assert_eq!(super::outcome(false, true), Outcome::Cancelled);
        assert!(matches!(super::outcome(false, false), Outcome::Failed(_)));
        // the row of one whose work was stopped says so
        let mut h = part();
        send(&mut h, DetailEvent::Change("cavities".into(), DetailValue::Check(true)));
        h.frames(1);
        let (serial, job) = h.app.cavity_check.as_ref().unwrap().job.as_ref().unwrap();
        let key = super::key(*serial);
        job.cancel();
        settle(&mut h);
        assert!(h.app.cavity_check.as_ref().unwrap().found().is_none());
        assert_eq!(h.app.operations.how(&key), Some(&Outcome::Cancelled));
    }

    /// Esc stops the check and turns it off; it does not start again by itself.
    #[test]
    fn escape_turns_a_running_cavity_check_off() {
        let mut h = part();
        send(&mut h, DetailEvent::Change("cavities".into(), DetailValue::Check(true)));
        h.frames(1);
        assert!(super::cancel(&mut h.app));
        h.frames(3);
        assert!(h.app.cavity_check.is_none() && !super::cancel(&mut h.app));
    }
}
