//! Compare Bodies (#36508). Only the interactive start opens this report. The geometry and
//! camera belong to the review, so even closing it mid-computation needs no design edit.
mod export;
mod preview;

use std::sync::Arc;

use solidcraft_engine::CompareReview;
use solidcraft_engine::schema::compare::{CompareSide, MeasuredBy};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::selection::SelectionExt;
use crate::ui_kit::{self, Action, Column, Text, Window};
use preview::Preview;

#[cfg(not(target_arch = "wasm32"))]
struct Computing {
    job: crate::starting::Worker<Result<CompareReview, String>>,
    stop: solidcraft_kernel::Stop,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Computing {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

pub(super) struct Review {
    session: u64,
    revision: u64,
    names: Vec<String>,
    original: usize,
    revised: usize,
    tolerance: String,
    #[cfg(not(target_arch = "wasm32"))]
    computing: Option<Computing>,
    error: Option<String>,
    result: Option<Arc<CompareReview>>,
    preview: Preview,
}

pub(super) fn open(app: &mut SolveApp) {
    if let Err(why) = crate::workspace::command_receiver(app, "inspect.compare", &serde_json::json!({})) {
        app.set_status(why, true);
        return;
    }
    let world = match app.session.world_state() {
        Ok(state) => state,
        Err(e) => {
            app.set_status(e.to_string(), true);
            return;
        }
    };
    let names: Vec<_> = world.bodies.iter().map(|b| b.name.clone()).collect();
    let picked = app.session.selection.body_names();
    let position = |name: &String| names.iter().position(|n| n == name);
    let original = picked.first().and_then(position).unwrap_or_default();
    let revised = picked.get(1).and_then(position).unwrap_or_else(|| usize::from(original == 0));
    app.compare_review = Some(Review {
        session: app.session.uid,
        revision: app.session.model_revision(),
        names,
        original,
        revised,
        tolerance: "0.01".into(),
        #[cfg(not(target_arch = "wasm32"))]
        computing: None,
        error: None,
        result: None,
        preview: Preview::default(),
    });
}

impl Review {
    fn tolerance_mm(&self) -> Option<f64> {
        crate::prefs::parse_length_mm(&self.tolerance, 1.0).filter(|v| (0.001..=10.0).contains(v))
    }

    fn compare(&mut self, app: &SolveApp, ctx: &egui::Context) {
        let (Some(a), Some(b), Some(tol)) = (self.names.get(self.original), self.names.get(self.revised), self.tolerance_mm()) else { return };
        let (a, b) = (a.clone(), b.clone());
        self.error = None;
        self.result = None;
        self.preview = Preview::default();
        let stop = solidcraft_kernel::Stop::new();
        let mut copy = app.session.scratch_until(stop.clone());
        let cancel = stop.clone();
        let language = app.preferences.language.clone();
        let work = move || {
            let _language = solidcraft_ui_text::scope(&language);
            cancel.within(|| copy.compare_review(&a, &b, tol)).map_err(|e| e.to_string())
        };
        #[cfg(not(target_arch = "wasm32"))]
        match crate::starting::Worker::spawn("compare bodies", ctx.clone(), work) {
            Ok(job) => self.computing = Some(Computing { job, stop }),
            Err(e) => self.error = Some(e.to_string()),
        }
        #[cfg(target_arch = "wasm32")]
        self.finish(work());
        ctx.request_repaint();
    }

    fn finish(&mut self, result: Result<CompareReview, String>) {
        match result {
            Ok(review) => self.result = Some(Arc::new(review)),
            Err(e) => self.error = Some(e),
        }
    }

    fn busy(&mut self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = &self.computing {
            use crate::starting::Poll;
            match worker.job.poll() {
                Poll::Running => return true,
                Poll::Done(result) => self.finish(result),
                Poll::Failed => self.error = Some(tr!("compare.failed").to_string()),
            }
            self.computing = None;
        }
        false
    }

    fn setup(&mut self, app: &SolveApp, ctx: &egui::Context) -> bool {
        let busy = self.busy();
        if self.result.is_some() {
            ctx.request_repaint();
            return true;
        }
        let enough = self.names.len() >= 2;
        let valid = enough && self.original != self.revised && self.tolerance_mm().is_some();
        let (closed, action) = Window::new(egui::Id::unique("compare_inputs"), "compare", tr!("cmd.inspect_compare"))
            .fields()
            .actions(if busy { "" } else { tr!("render.radial_compare") }, tr!("ui.cancel"), None)
            .show(ctx, valid, |ui| {
                if !enough {
                    ui_kit::text(ui, tr!("compare.need_two"), Text::Note("need_two"));
                    return;
                }
                let choices: Vec<_> = self.names.iter().map(String::as_str).collect();
                ui.add_enabled_ui(!busy, |ui| {
                    ui_kit::choice_row(ui, tr!("compare.original"), "compare_original", &mut self.original, &choices);
                    ui_kit::choice_row(ui, tr!("compare.revised"), "compare_revised", &mut self.revised, &choices);
                    if ui_kit::action_row(ui, "compare_swap", tr!("render.compare_swap")) {
                        std::mem::swap(&mut self.original, &mut self.revised);
                    }
                    ui_kit::expr_row_as(ui, tr!("compare.tolerance"), "compare_tolerance", &mut self.tolerance);
                });
                if busy {
                    ui_kit::text(ui, tr!("compare.working"), Text::Note("working"));
                } else if self.original == self.revised {
                    ui_kit::text(ui, tr!("compare.need_two"), Text::Error("pair"));
                } else if self.tolerance_mm().is_none() {
                    ui_kit::text(ui, tr!("compare.range"), Text::Error("range"));
                } else if let Some(why) = &self.error {
                    ui_kit::text(ui, why, Text::Error("failed"));
                }
            });
        if !closed && action == Action::Ok && valid && !busy {
            self.compare(app, ctx);
        }
        !closed && action != Action::Cancel
    }
}

pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut review) = app.compare_review.take() else { return };
    // Never let a late result (or a saved screenshot) refer to a different part.
    if review.session != app.session.uid || review.revision != app.session.model_revision() || app.home.open {
        return;
    }
    let Some(result) = review.result.as_ref().cloned() else {
        if review.setup(app, ctx) {
            app.compare_review = Some(review);
        }
        return;
    };
    let report = &result.report;
    let preview = &mut review.preview;
    let mut edit = false;
    let can_save = app.services.pick_save.is_some() && !app.file_picker_busy() && preview.image().is_some();
    let (closed, action) = Window::new(egui::Id::unique("compare_results"), "compare", tr!("cmd.inspect_compare"))
        .cards(2.6)
        .fields()
        .wrap_actions()
        .actions(tr!("import_report.save"), tr!("ui.close"), None)
        .show(ctx, can_save, |ui| {
            let (Some(a), Some(b)) = (review.names.get(review.original), review.names.get(review.revised)) else { return };
            let pair = tr!("compare.pair", original = a, revised = b, tolerance = &report.tolerance_mm.to_string());
            ui_kit::text(ui, &pair, Text::Note("pair"));
            edit = controls(ui, preview);
            let height = (ctx.content_rect().height() * 0.38).clamp(ui_kit::row_height() * 5.0, ui_kit::row_height() * 12.0);
            preview.show(app, ui, &result, height);
            regions(ui, &result, preview);
        });
    if closed || action == Action::Cancel {
        return;
    }
    if edit {
        review.result = None;
        review.preview = Preview::default();
    } else if action == Action::Ok
        && can_save
        && let Some(image) = preview.image()
    {
        export::save(app, ctx, &result, image, preview);
    }
    app.compare_review = Some(review);
}

fn controls(ui: &mut egui::Ui, preview: &mut Preview) -> bool {
    let mut edit = false;
    let t = Tokens::get();
    let mut mode = usize::from(preview.split);
    ui_kit::segmented(
        ui,
        &mut mode,
        &[tr!("compare.overlay"), tr!("compare.split")],
        ui_kit::Segments { targets: &["compare:overlay", "compare:split"], ..Default::default() },
    );
    preview.split = mode == 1;
    ui.horizontal_wrapped(|ui| {
        for (on, label, ink, key) in [
            (&mut preview.added, tr!("compare.added"), t.sel_face_kept, "compare:added"),
            (&mut preview.removed, tr!("compare.removed"), t.error, "compare:removed"),
        ] {
            ui_kit::patterned_swatch(ui, ink, false, None);
            let response = ui_kit::checkbox(ui, label, on);
            solidcraft_ui_registry::publish_target(key, response.rect);
            if response.changed() {
                preview.selected = None;
            }
        }
        let all = ui_kit::button(ui, tr!("ui.showAll"), ui_kit::Button::Normal);
        solidcraft_ui_registry::publish_target("compare:all", all.rect);
        if all.clicked() {
            preview.selected = None;
            preview.added = true;
            preview.removed = true;
        }
        let change = ui_kit::button(ui, tr!("compare.edit"), ui_kit::Button::Normal);
        solidcraft_ui_registry::publish_target("compare:edit", change.rect);
        edit = change.clicked();
    });
    ui_kit::row(ui, tr!("compare.opacity"), |ui| {
        ui_kit::slider(ui, &mut preview.opacity, 0.0..=1.0, ui_kit::Slider { format: |v| format!("{:.0}%", v * 100.0), ..Default::default() })
    });
    edit
}

fn number(value: f64) -> String {
    if value.abs() < 1e-10 {
        "0.000".into()
    } else if value.abs() < 0.001 {
        format!("{value:.2e}")
    } else {
        format!("{value:.3}")
    }
}

fn regions(ui: &mut egui::Ui, result: &CompareReview, preview: &mut Preview) {
    let report = &result.report;
    if report.identical {
        ui_kit::text(ui, tr!("compare.match"), Text::Note("identical"));
    } else {
        let columns = [
            Column::new(tr!("compare.region"), 1.0).flex(),
            Column::new(tr!("compare.volume"), 1.0).flex(),
            Column::new(tr!("compare.method"), 1.0).flex(),
            Column::new(tr!("compare.deviation"), 1.3).flex(),
            Column::new(tr!("compare.location"), 1.6).flex(),
        ];
        ui_kit::report_list(ui, "compare_regions", ui_kit::table_row_height() * 5.0, &columns, "", |ui, table| {
            for region in &report.regions {
                let added = matches!(region.side, CompareSide::OnlyInB);
                let label = if added { tr!("compare.added") } else { tr!("compare.removed") };
                let method = match region.measured_by {
                    MeasuredBy::Boolean => tr!("compare.measured"),
                    MeasuredBy::Sampled => tr!("compare.estimated"),
                    MeasuredBy::NotMeasured => tr!("compare.unmeasured"),
                };
                let title = format!("{} · {label}", region.index);
                let volume = region.volume_mm3.map(number).unwrap_or_else(|| "—".into());
                let deviation = number(region.max_deviation_mm);
                let location = region.center.unwrap_or(region.at).map(number).join(", ");
                let mut hit = false;
                let selected = preview.selected == Some(region.index);
                let response = table.row(ui, &region.index.to_string(), selected, |row| {
                    for text in [title.as_str(), &volume, method, &deviation, &location] {
                        hit |= row.cell(|ui| ui_kit::text(ui, text, Text::Cell)).clicked();
                    }
                });
                solidcraft_ui_registry::publish_target(&format!("compare:region:{}", region.index), response.rect);
                if hit || response.clicked() {
                    preview.selected = (!selected).then_some(region.index);
                    preview.added |= added;
                    preview.removed |= !added;
                }
            }
        });
    }
    if result.regions.iter().any(|r| !r.exact) {
        ui_kit::text(ui, tr!("compare.highlights"), Text::Note("highlights"));
    }
    if report.unlisted_regions > 0 {
        ui_kit::text(ui, &tr!("compare.omitted", count = &report.unlisted_regions.to_string()), Text::Note("omitted"));
    }
    for warning in report.warnings.iter().chain(&report.param_warnings) {
        ui_kit::text(ui, warning, Text::Report("warning", true));
    }
}

#[cfg(all(test, feature = "solidcore", not(target_arch = "wasm32")))]
mod tests {
    use crate::scenario::Harness;
    use crate::starting::Poll;
    use serde_json::json;
    use solidcraft_engine::Sel;

    fn start() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        for (name, x) in [("A", 0), ("B", 3)] {
            let result = h.app.run("solid.box", json!({"body_name":name, "length":10, "width":8, "height":3, "corner":[x,0,0],"operation":"new"}));
            assert!(result.is_ok(), "creating box {name} failed with {result:?}");
        }
        h.app.session.selection = vec![Sel::Body { name: "B".into() }, Sel::Body { name: "A".into() }];
        h.app.start("inspect.compare");
        h.frames(3);
        h
    }

    fn click(h: &mut Harness, handle: &str) {
        assert_eq!(h.step(&json!({"click": {"handle": handle}})), Ok(()), "clicking {handle}");
        h.frames(3);
    }

    #[test]
    fn swap_compare_focus_and_close_keep_the_design_and_view() {
        let mut h = start();
        let undo = h.app.session.undo.len();
        let revision = h.app.session.model_revision();
        let camera = h.app.cam;
        let inputs = h.app.compare_review.as_ref().unwrap();
        assert_eq!((&inputs.names[inputs.original][..], &inputs.names[inputs.revised][..]), ("B", "A"));
        click(&mut h, "dialog:action:compare_swap");
        click(&mut h, "dialog:ok");
        let review = h.app.compare_review.as_mut().unwrap();
        if let Some(worker) = review.computing.take() {
            let Poll::Done(result) = worker.job.wait_for(std::time::Duration::from_secs(60)) else { panic!("comparison failed") };
            review.finish(result);
        }
        let report = &review.result.as_ref().expect("two distinct boxes compare").report;
        assert_eq!(report.a["name"], "A");
        assert_eq!(report.b["name"], "B");
        assert_eq!(report.regions.len(), 2);
        h.frames(4);
        click(&mut h, "compare:split");
        click(&mut h, "compare:region:1");
        let preview = &h.app.compare_review.as_ref().unwrap().preview;
        assert!(preview.split);
        assert_eq!(preview.selected, Some(1));
        click(&mut h, "compare:all");
        assert!(h.app.compare_review.as_ref().unwrap().preview.selected.is_none());
        click(&mut h, "compare:edit");
        assert!(h.app.compare_review.as_ref().unwrap().result.is_none());
        click(&mut h, "dialog:cancel");
        assert!(h.app.compare_review.is_none());
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!(h.app.session.model_revision(), revision);
        assert_eq!(h.app.cam, camera);
    }

    #[test]
    fn editing_the_design_discards_the_review() {
        let mut h = start();
        let review = h.app.compare_review.as_mut().unwrap();
        review.tolerance = "0".into();
        assert!(review.tolerance_mm().is_none());
        h.app.run("solid.box", json!({"length":4, "width":2, "height":1, "operation":"new"})).unwrap();
        h.frames(2);
        assert!(h.app.compare_review.is_none());
    }
}
