//! A comparison belongs to the report, never to the viewport selection or the undo stack.
use crate::{SolveApp, ui_kit};
use egui::{Rect, Stroke, pos2, vec2};
use serde_json::json;
use solidcraft_engine::cmd::pick_history;
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::schema::edit::{PickEvidence, PickLine};
use solidcraft_theme::Tokens;
use std::sync::{Arc, mpsc};

type Answer = solidcraft_engine::browser_ahead::PickAnswer;

struct Pending {
    done: mpsc::Receiver<Answer>,
    progress: Arc<Progress>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

pub(crate) struct Panel {
    session: u64,
    checkpoint_list: u64,
    revision: u64,
    feature: u64,
    checkpoints: Vec<u64>,
    paths: Vec<Vec<u64>>,
    checkpoint: usize,
    occurrence: usize,
    index: usize,
    pending: Option<Pending>,
    answer: Option<Answer>,
}

pub(crate) fn open(app: &mut SolveApp, feature: u64) {
    let s = &app.session;
    let Some(f) = s.doc.feature(feature) else { return };
    app.pick_history = Some(Panel {
        session: s.uid,
        checkpoint_list: s.checkpoint_list(),
        revision: s.revision,
        feature,
        checkpoints: pick_history::checkpoints(s).rev().collect(),
        paths: s.doc.component_placement_paths(f.component).unwrap_or_default(),
        checkpoint: 0,
        occurrence: 0,
        index: 0,
        pending: None,
        answer: None,
    });
}

fn choose(ui: &mut egui::Ui, label: &str, id: &str, index: &mut usize, values: &[String]) {
    let names: Vec<_> = values.iter().map(String::as_str).collect();
    ui_kit::choice_row(ui, label, id, index, &names);
}

impl Panel {
    // A single surviving occurrence can still be one of several at the checkpoint.
    // Only the root has an implicit path.
    fn choose_occurrence(&self) -> bool {
        self.paths.len() > 1 || self.paths.first().is_some_and(|p| !p.is_empty())
    }

    fn path(&self) -> Option<&Vec<u64>> {
        let prompt = usize::from(self.choose_occurrence());
        self.paths.get(self.occurrence.checked_sub(prompt)?)
    }

    fn start(&mut self, app: &SolveApp) {
        let Some(checkpoint) = self.checkpoints.get(self.checkpoint) else { return };
        let Some(path) = self.path() else { return };
        let params = json!({"feature": self.feature, "index": self.index, "path": path, "checkpoint": checkpoint, "outline": true});
        self.answer = None;
        self.dispatch(app, params);
    }

    #[cfg(target_arch = "wasm32")]
    fn dispatch(&mut self, app: &SolveApp, params: serde_json::Value) {
        let request = match solidcraft_engine::browser_ahead::pick_request(&app.session, &params) {
            Ok(request) => request,
            Err(e) => {
                self.answer = Some(Err(e.to_string()));
                return;
            }
        };
        let (send, done) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        if app.browser_ahead.as_ref().is_some_and(|host| host.submit_pick(request, send, progress.clone())) {
            self.pending = Some(Pending { done, progress });
        } else {
            self.answer = Some(Err("comparison worker busy or unavailable".into()));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn dispatch(&mut self, app: &SolveApp, params: serde_json::Value) {
        let commands = [(pick_history::COMMAND.to_owned(), params)];
        let ahead = app.session.ahead_for(&commands);
        let work = move || {
            let Some(result) = ahead.replies(&commands).pop() else { return Err(String::new()) };
            let value = result.map_err(|e| e.to_string())?;
            serde_json::from_value::<PickEvidence>(value).map_err(|e| e.to_string())
        };
        if app.apply_off_thread.is_some() {
            let (send, done) = mpsc::channel();
            let progress = Arc::new(Progress::default());
            let watching = progress.clone();
            let worker = crate::worker::spawn_with_main_stack("pick comparison", move || {
                let _ = send.send(solidcraft_engine::doc::progress::watch(watching, work));
            });
            match worker {
                Ok(()) => self.pending = Some(Pending { done, progress }),
                Err(e) => self.answer = Some(Err(e.to_string())),
            }
            return;
        }
        self.answer = Some(work());
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending else { return };
        self.answer = match pending.done.try_recv() {
            Ok(answer) => Some(answer),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(String::new())),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(40));
                return;
            }
        };
        self.pending = None;
    }
}

pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut panel) = app.pick_history.take() else { return };
    let s = &app.session;
    if panel.session != s.uid
        || panel.checkpoint_list != s.checkpoint_list()
        || panel.revision != s.revision
        || !pick_history::checkpoints(s).rev().eq(panel.checkpoints.iter().copied())
    {
        return;
    }
    let Some(feature) = s.doc.feature(panel.feature) else { return };
    let Some((input, count)) = pick_history::inputs(feature) else { return };
    panel.poll(ctx);
    let mut popup = ui_kit::Confirm::new(egui::Id::unique("sc_pick_history"), "inspect", tr!("cmd.timeline.inspect_pick"))
        .tone(ui_kit::Tone::Info)
        .actions(tr!("ui.close"), "", None);
    popup.window = popup.window.cards(2.5);
    let (closed, action) = popup.show(ctx, true, |ui| {
        ui_kit::text(ui, &feature.name, ui_kit::Text::Heading("pick_feature"));
        if panel.checkpoints.is_empty() || panel.paths.is_empty() {
            ui_kit::text(ui, tr!("timeline.pick.no_state"), ui_kit::Text::Report("pick_missing", false));
            return;
        }
        let previous = (panel.index, panel.checkpoint, panel.occurrence);
        let edge = input == "edges";
        let names = if edge { &feature.edge_names } else { &feature.face_names };
        let picks: Vec<_> = (0..count).map(|i| format!("{}  {}", i + 1, names.get(i).map_or("", String::as_str))).collect();
        choose(ui, if edge { tr!("Edge") } else { tr!("Face") }, "pick_index", &mut panel.index, &picks);
        let states: Vec<_> = panel.checkpoints.iter().map(|n| format!("#{n}")).collect();
        choose(ui, tr!("cmd.edit_checkpoint"), "pick_checkpoint", &mut panel.checkpoint, &states);
        if panel.choose_occurrence() {
            let mut paths: Vec<_> = panel.paths.iter().map(|path| path.iter().map(u64::to_string).collect::<Vec<_>>().join(" / ")).collect();
            paths.insert(0, tr!("ui.select").to_owned());
            choose(ui, tr!("timeline.pick.path"), "pick_path", &mut panel.occurrence, &paths);
        }
        if previous != (panel.index, panel.checkpoint, panel.occurrence) {
            panel.pending = None;
            panel.answer = None;
        }
        let enabled = panel.pending.is_none() && panel.path().is_some();
        let preview = ui_kit::icon_label_button(ui, tr!("Preview"), "inspect", enabled, false);
        crate::scenario::publish_target("dialog:pick_preview", preview.rect);
        if preview.clicked() {
            panel.start(app);
            ctx.request_repaint();
        }
        if panel.pending.is_some() {
            ui_kit::text(ui, tr!("timeline.pick.checking"), ui_kit::Text::Cell);
        }
        match panel.answer.as_ref() {
            Some(Ok(found)) => draw(ui, found),
            Some(Err(e)) => {
                let reason = crate::friendly_error(pick_history::COMMAND, e);
                let message = tr!("timeline.pick.unresolved", reason = &reason);
                ui_kit::text(ui, &message, ui_kit::Text::Report("pick_reason", true));
            }
            None => {}
        }
    });
    if !closed && !matches!(action, ui_kit::Action::Ok | ui_kit::Action::Cancel) {
        app.pick_history = Some(panel);
    }
}

// Both input bodies use the same world frame, projection and scale. Display lines
// never participate in resolving a reference.
fn draw(ui: &mut egui::Ui, result: &PickEvidence) {
    let t = Tokens::get();
    let [x, y, z] = result.point_mm;
    let caption = format!("{}   ({x:.3}, {y:.3}, {z:.3}) mm", result.body);
    ui_kit::text(ui, &caption, ui_kit::Text::Cell);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height * 6.0), egui::Sense::hover());
    let mut bounds = solidcraft_viewport::vec::Bounds::EMPTY;
    for [x, y, z] in result.before.iter().chain(&result.now).flat_map(|line| line.points.iter().copied()).chain([result.point_mm]) {
        bounds.add(cad_values::Vec3::new(x, y, z));
    }
    let half = area.width() / 2.0;
    let size = vec2(half - t.space_16, area.height() - t.control_height - t.space_16);
    let mut cam = solidcraft_viewport::Camera::default();
    let aspect = f64::from(size.x / size.y);
    if size.x <= 0.0 || size.y <= 0.0 || !cam.fit_aspect(&bounds, aspect) {
        return;
    }
    let vp = cam.view_proj_bounds(aspect, &bounds);
    let paint = |left: f32, title: &str, lines: &[PickLine], mark: bool| {
        let rect = Rect::from_min_size(pos2(left, area.top()), vec2(half, area.height()));
        let painter = ui.painter_at(rect);
        let image = Rect::from_center_size(rect.center() + vec2(0.0, t.control_height / 2.0), size);
        let projection = crate::viewport::Proj { cam, vp, rect: image, bounds: None };
        painter.text(rect.center_top(), egui::Align2::CENTER_TOP, title, egui::FontId::proportional(t.font_label), t.text);
        for picked in [false, true] {
            let stroke = if picked { Stroke::new(t.space_2 * 1.5, t.accent) } else { Stroke::new(1.0, t.text_dim) };
            for line in lines.iter().filter(|l| l.picked == picked) {
                if line.points.len() > 1
                    && let Some(points) = line.points.iter().map(|p| projection.on_screen_at(*p)).collect::<Option<Vec<_>>>()
                {
                    painter.add(egui::Shape::line(points, stroke));
                }
            }
        }
        if mark && let Some(point) = projection.on_screen_at(result.point_mm) {
            painter.circle_filled(point, t.space_4, t.accent);
        }
    };
    let title = format!("{} #{}", tr!("cmd.edit_checkpoint"), result.checkpoint);
    paint(area.left(), &title, &result.before, true);
    paint(area.center().x, tr!("timeline.pick.current"), &result.now, false);
    crate::scenario::publish_target("dialog:pick_history", area);
}
