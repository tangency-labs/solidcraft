//! Temporary trial columns within Parameters. No trial is an edit until its prepared
//! parameters.change transaction passes the rebuild checks and is explicitly accepted.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use serde_json::{Value, json};
use solidcraft_engine::doc::{Document, expr};
use solidcraft_engine::schema::parameter_sweep::{MAX_VARIANT_PARAMETERS, MAX_VARIANTS};
use solidcraft_engine::{ComputedCommands, Session};

use super::{ParamsDialog, Row, has_draft, is_text_param, show_value};
use crate::ui_kit;
use crate::{SolveApp, scenario};

fn busy(app: &SolveApp) -> bool {
    app.session.provisional || app.computing_since().is_some() || !app.deferred_queue.is_empty() || app.file_operation_runs()
}

pub(super) fn entry(app: &SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    let selected: Vec<_> = all.iter().filter(|r| d.redesign.selected.contains(&r.name)).collect();
    let pending =
        all.iter().any(|r| d.editing.get(&r.name).is_some_and(|e| *e != r.expression) || d.comments.get(&r.name).is_some_and(|c| *c != r.comment));
    let issue = if !(1..=MAX_VARIANT_PARAMETERS).contains(&selected.len()) || selected.iter().any(|r| r.read_only || r.unnamed.is_some()) {
        Some(tr!("variants.select"))
    } else if busy(app) || d.typing.is_some() || d.renaming.is_some() || !d.applying.is_empty() || has_draft(d) || pending {
        Some(tr!("variants.pending"))
    } else {
        None
    };
    let response = ui_kit::button(ui, tr!("variants.compare"), ui_kit::Button::Enabled(issue.is_none()));
    scenario::publish_target("params:compare", response.rect);
    if let Some(reason) = issue {
        ui_kit::text(ui, reason, ui_kit::Text::Hint("variants_selection"));
    } else if response.clicked() {
        d.comparison = Some(Comparison::new(&app.session, selected));
        d.preview = None;
        d.reset_scroll = true;
        d.forget_grids(ui.ctx());
        ui.close();
    }
}

struct Trial {
    id: usize,
    inputs: Vec<String>,
    result: Option<Value>,
    stale: bool,
    rejected: bool,
}

impl Trial {
    fn title(&self) -> String {
        tr!("variants.trial", n = &self.id.to_string())
    }

    fn invalidate(&mut self) {
        self.stale |= self.result.take().is_some();
        self.rejected = false;
    }

    fn changes(&self, doc: &Document, rows: &[Row]) -> Option<Value> {
        if self.inputs.len() != rows.len() || !(1..=MAX_VARIANT_PARAMETERS).contains(&rows.len()) || self.invalid(rows) {
            return None;
        }
        let mut set = serde_json::Map::new();
        for (r, input) in rows.iter().zip(&self.inputs) {
            // The command needs a nonblank expression even when the value is empty text.
            let value = if is_text_param(r) && input.trim().is_empty() {
                "''".to_owned()
            } else if input != &r.expression && !is_text_param(r) && matches!(expr::unit_info(&r.unit), Some((expr::Kind::Length, _))) {
                crate::length_input::expression(doc, input, expr::Kind::Length)
            } else {
                input.clone()
            };
            if value.len() > 1000 || value.trim().is_empty() {
                return None;
            }
            set.insert(r.name.clone(), Value::String(value));
        }
        Some(Value::Object(set))
    }

    fn invalid(&self, rows: &[Row]) -> bool {
        self.inputs.iter().zip(rows).any(|(input, row)| invalid(row, input))
    }

    fn ready(&self) -> bool {
        self.result.as_ref().is_some_and(|r| r["ok"] == true && r["metrics"].is_object())
    }
}

fn invalid(row: &Row, text: &str) -> bool {
    text.len() > 1000 || (!is_text_param(row) && text.trim().is_empty())
}

enum Request {
    Evaluate(Value),
    Apply(Value),
}

enum Reply {
    Report(Value),
    Prepared(Box<ComputedCommands>),
}

struct Job {
    receive: Receiver<Result<Reply, String>>,
    stop: solidcraft_engine::kernel::Stop,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Job {
    fn start(app: &SolveApp, request: Request) -> Result<Self, String> {
        let (send, receive) = mpsc::channel();
        let job = Self { receive, stop: Default::default() };
        let mut copy = app.session.scratch_until(job.stop.clone());
        let run = move || {
            let result = match request {
                Request::Evaluate(params) => copy.execute("inspect.parameter_variants", &params).map(Reply::Report),
                Request::Apply(set) => copy.prepare_parameter_variant(&set).map(|p| Reply::Prepared(Box::new(p))),
            };
            let _ = send.send(result.map_err(|e| e.to_string()));
        };
        #[cfg(not(target_arch = "wasm32"))]
        if app.apply_off_thread.is_some() {
            solidcraft_engine::kernel::kernel_thread("parameter variants").spawn(run).map_err(|e| e.to_string())?;
            return Ok(job);
        }
        run();
        Ok(job)
    }
}

pub(super) struct Comparison {
    document: String,
    revision: u64,
    doc_revision: u64,
    rows: Vec<Row>,
    trials: Vec<Trial>,
    next_id: usize,
    baseline: Option<Value>,
    job: Option<Job>,
    error: Option<String>,
}

impl Comparison {
    fn new(s: &Session, selected: Vec<&Row>) -> Self {
        let mut c = Self {
            document: s.document_id.clone(),
            revision: s.model_revision(),
            doc_revision: s.doc_revision(),
            rows: selected.into_iter().cloned().collect(),
            trials: Vec::new(),
            next_id: 1,
            baseline: None,
            job: None,
            error: None,
        };
        c.add();
        c.add();
        c
    }

    fn current(&self, s: &Session) -> bool {
        self.document == s.document_id && self.revision == s.model_revision() && self.doc_revision == s.doc_revision()
    }

    fn add(&mut self) {
        if self.trials.len() < MAX_VARIANTS {
            let inputs = self.rows.iter().map(|r| r.expression.clone()).collect();
            self.trials.push(Trial { id: self.next_id, inputs, result: None, stale: false, rejected: false });
            self.next_id += 1;
        }
    }

    pub(super) fn start(&mut self, app: &mut SolveApp, apply: Option<usize>) -> Result<(), String> {
        if busy(app) || self.job.is_some() || !self.current(&app.session) {
            return Err(tr!("variants.stale").into());
        }
        let doc = &app.session.doc;
        let request = if let Some(i) = apply {
            let t = self.trials.get(i).filter(|t| t.ready()).ok_or(tr!("variants.stale"))?;
            let set = t.changes(doc, &self.rows).ok_or(tr!("variants.invalid"))?;
            crate::workspace::command_receiver(app, "parameters.change", &json!({"changes": set}))?;
            Request::Apply(set)
        } else {
            // The command rejects an entire batch for a blank or oversized value. Keep
            // those columns local and map the remaining replies by stable trial id.
            let mut variants = Vec::new();
            for t in &mut self.trials {
                t.invalidate();
                if let Some(set) = t.changes(doc, &self.rows) {
                    variants.push(json!({"name": t.id.to_string(), "set": set}));
                } else {
                    t.rejected = true;
                }
            }
            if variants.is_empty() {
                return Err(tr!("variants.invalid").into());
            }
            Request::Evaluate(json!({"variants": variants}))
        };
        self.job = Some(Job::start(app, request)?);
        Ok(())
    }

    pub(super) fn poll(&mut self, app: &mut SolveApp, ctx: &egui::Context) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.receive.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Disconnected) => Err(tr!("variants.failed").into()),
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
                return false;
            }
        };
        self.job = None;
        ctx.request_repaint();
        if !self.current(&app.session) || busy(app) {
            self.error = Some(tr!("variants.stale").into());
            return false;
        }
        match result {
            Ok(Reply::Report(report)) => {
                self.baseline = report.get("baseline").cloned();
                for t in &mut self.trials {
                    let name = t.id.to_string();
                    t.result = report["results"].as_array().and_then(|rows| rows.iter().find(|r| r["name"].as_str() == Some(name.as_str()))).cloned();
                    t.stale = false;
                }
            }
            Ok(Reply::Prepared(prepared)) => match app.session.accept_commands(*prepared) {
                Ok(replies) => {
                    for (id, reply) in replies {
                        let _ = app.command_completed(&id, Ok(reply));
                    }
                    return true;
                }
                Err(e) => self.error = Some(e.to_string()),
            },
            Err(e) => self.error = Some(e),
        }
        false
    }

    pub(super) fn applied_names(&self) -> impl Iterator<Item = &String> {
        self.rows.iter().map(|r| &r.name)
    }

    #[cfg(test)]
    pub(super) fn fill_first_row(&mut self, values: &[&str]) {
        for _ in self.trials.len()..values.len() {
            self.add();
        }
        for (t, value) in self.trials.iter_mut().zip(values) {
            t.inputs[0] = (*value).to_owned();
            t.invalidate();
        }
    }

    #[cfg(test)]
    pub(super) fn reports(&self) -> (Option<&Value>, Vec<Option<&Value>>) {
        (self.baseline.as_ref(), self.trials.iter().map(|t| t.result.as_ref()).collect())
    }

    // Match the name and numeric cell fonts. Leave room for a trial even with a
    // very long parameter name or a text parameter in the current design.
    fn column_widths(&self, app: &SolveApp, ui: &egui::Ui, values: &[String], metrics: &[(&str, &str)]) -> (f32, f32) {
        let t = solidcraft_theme::Tokens::get();
        let measure = |text: &str, font| ui.painter().layout_no_wrap(text.to_owned(), font, t.form_ink).size().x.ceil() + t.space_2;
        let mono = |text: &str| measure(text, egui::FontId::monospace(t.font_body));
        let limit = 3.0 * t.form_label_width;
        let mut names =
            self.rows.iter().map(|r| measure(&r.name, ui_kit::type_face::medium(t.font_label))).fold(t.form_label_width, f32::max).min(limit);
        let mut current = values.iter().map(|v| mono(v)).fold(t.form_label_width, f32::max).min(limit);
        for &(key, label) in metrics {
            names = names.max(mono(label));
            current = current.max(mono(&metric_text(app, self.baseline.as_ref(), key)));
        }
        names = names.max(mono(tr!("variants.result"))).max(mono(tr!("variants.problem")));
        if self.baseline.as_ref().is_some_and(incomplete) {
            current = current.max(mono(tr!("variants.partial")));
        }
        (names, current.min(limit))
    }

    pub(super) fn show(&mut self, app: &mut SolveApp, ui: &mut egui::Ui, opening: u64) {
        if !self.current(&app.session) {
            self.job = None;
            self.baseline = None;
            for t in &mut self.trials {
                t.invalidate();
            }
            ui_kit::text(ui, tr!("variants.changed"), ui_kit::Text::Error("variants_changed"));
            return;
        }
        let idle = self.job.is_none() && !busy(app);
        let mut evaluate = false;
        ui.horizontal_wrapped(|ui| {
            let add = ui_kit::button(ui, tr!("variants.add"), ui_kit::Button::Enabled(idle && self.trials.len() < MAX_VARIANTS));
            scenario::publish_target("variants:add", add.rect);
            if add.clicked() {
                self.add();
            }
            let run = ui_kit::button(ui, tr!("variants.evaluate"), ui_kit::Button::Enabled(idle));
            scenario::publish_target("variants:evaluate", run.rect);
            evaluate = run.clicked();
        });
        let unit = crate::length_input::unit(&app.session.doc);
        ui_kit::text(ui, &tr!("variants.hint", unit = unit), ui_kit::Text::Hint("variants_hint"));
        let titles: Vec<_> = self.trials.iter().map(Trial::title).collect();
        let metrics = [("volume_mm3", tr!("variants.volume")), ("mass_g", tr!("variants.mass")), ("bodies", tr!("variants.bodies"))];
        let values: Vec<_> = self.rows.iter().map(show_value).collect();
        let width = solidcraft_theme::Tokens::get().form_label_width;
        let (names, current) = self.column_widths(app, ui, &values, &metrics);
        let leading = [parameter_column(ui, names), ui_kit::Column::new(tr!("variants.baseline"), 1.0).min_content_width(current)];
        // The table unpins every column if the frozen group takes over half the viewport.
        // Include headings and card margins so long values yield to the row labels first.
        let pin_current = ui_kit::table_min_width(ui, &leading) <= ui.available_width() * 0.5;
        let [parameter, baseline] = leading;
        let mut columns = vec![parameter, if pin_current { baseline.frozen() } else { baseline }];
        columns.extend(titles.iter().map(|name| ui_kit::Column::new(name, 1.0).flex().min_content_width(width * 1.4)));
        let mut remove = None;
        let mut apply = None;
        let mut edited = false;
        ui_kit::table_custom(ui, "variants", &columns, tr!("manage.empty"), |ui, table| {
            table.headers(ui, |ui, col| {
                let Some(i) = col.checked_sub(2) else { return false };
                let Some(label) = titles.get(i) else { return false };
                if !idle || titles.len() < 2 {
                    return false;
                }
                if ui_kit::removable_header(ui, label) {
                    remove = Some(i);
                }
                true
            });
            for (index, (r, value)) in self.rows.iter().zip(&values).enumerate() {
                table.row(ui, &format!("input_{index}"), false, |row| {
                    row.cell(|ui| ui_kit::name_cell_with_hint(ui, &r.name, false, &r.name));
                    row.cell(|ui| ui_kit::value_cell_with_tooltip(ui, value, &format!("variants:current:{}", r.name), false, &r.expression));
                    for trial in &mut self.trials {
                        row.cell(|ui| {
                            let Some(input) = trial.inputs.get_mut(index) else { return };
                            let id = ui.make_persistent_id(("trial", opening, trial.id, &r.name));
                            let bad = invalid(r, input);
                            let response = ui_kit::cell_editor(ui, id, input, &r.unit, bad);
                            scenario::publish_target(&format!("variants:{}:{}", trial.id, r.name), response.rect);
                            let completed = !is_text_param(r) && super::complete(ui, &response, input);
                            if response.changed() || completed {
                                trial.invalidate();
                                edited = true;
                            }
                        });
                    }
                });
            }
            for (key, label) in metrics {
                table.row(ui, key, false, |row| {
                    row.cell(|ui| ui_kit::text(ui, label, ui_kit::Text::MonoCell));
                    row.cell(|ui| metric(app, ui, self.baseline.as_ref(), key));
                    for t in &self.trials {
                        row.cell(|ui| metric(app, ui, t.result.as_ref().and_then(|r| r.get("metrics")), key));
                    }
                });
            }
            table.row(ui, "status", false, |row| {
                row.cell(|ui| ui_kit::text(ui, tr!("variants.result"), ui_kit::Text::MonoCell));
                row.cell(|ui| {
                    if self.baseline.as_ref().is_some_and(incomplete) {
                        ui_kit::text(ui, tr!("variants.partial"), ui_kit::Text::MonoCell);
                    }
                });
                for t in &self.trials {
                    row.cell(|ui| {
                        let label = t.status(&self.rows);
                        ui_kit::text(ui, label, ui_kit::Text::MonoCell);
                    });
                }
            });
            if self.trials.iter().any(|t| t.problem(&self.rows).is_some()) {
                table.row(ui, "problem", false, |row| {
                    row.cell(|ui| ui_kit::text(ui, tr!("variants.problem"), ui_kit::Text::MonoCell));
                    row.cell(|_| ());
                    for t in &self.trials {
                        row.cell(|ui| {
                            if let Some(problem) = t.problem(&self.rows) {
                                ui_kit::text(ui, &problem, ui_kit::Text::MonoCell);
                            }
                        });
                    }
                });
            }
            table.row(ui, "apply", false, |row| {
                row.cell(|_| ());
                row.cell(|_| ());
                for (i, t) in self.trials.iter().enumerate() {
                    row.cell(|ui| {
                        let response = ui_kit::button(ui, tr!("variants.apply"), ui_kit::Button::Enabled(idle && t.ready()));
                        scenario::publish_target(&format!("variants:apply:{}", t.id), response.rect);
                        if response.clicked() {
                            apply = Some(i);
                        }
                    });
                }
            });
        });
        if edited {
            self.job = None;
            self.error = None;
        }
        if let Some(i) = remove {
            self.trials.remove(i);
        } else if evaluate || apply.is_some() {
            self.error = self.start(app, apply).err();
        }
        if self.job.is_some() {
            ui_kit::text(ui, tr!("variants.busy"), ui_kit::Text::Hint("variants_busy"));
        }
        if let Some(e) = &self.error {
            ui_kit::text(ui, e, ui_kit::Text::Error("variants_error"));
        }
        for t in &self.trials {
            ui.push_id(t.id, |ui| t.details(ui, &self.rows));
        }
    }
}

fn parameter_column(ui: &egui::Ui, names: f32) -> ui_kit::Column<'static> {
    let mut parameter = ui_kit::Column::new(tr!("variants.parameter"), 1.0).min_content_width(names).frozen();
    // A wide name alone can unpin the entire group. Include the frame and the
    // gap after the frozen column, even when the heading is wider than its cells.
    let overhead = ui_kit::table_min_width(ui, &[]);
    let room = (ui.available_width() - overhead) * 0.5 - solidcraft_theme::Tokens::get().space_8;
    if ui_kit::table_min_width(ui, std::slice::from_ref(&parameter)) - overhead > room {
        parameter = parameter.manual_width(Some(room.max(1.0)));
    }
    parameter
}

fn incomplete(m: &Value) -> bool {
    m["open_bodies_skipped"].as_u64().unwrap_or_default() > 0 || m["unmeasured_bodies"].as_u64().unwrap_or_default() > 0
}

fn metric_text(app: &SolveApp, metrics: Option<&Value>, key: &str) -> String {
    metrics
        .and_then(|m| {
            if key == "bodies" {
                return m[key].as_u64().map(|n| n.to_string());
            }
            if incomplete(m) {
                return None;
            }
            let value = m[key].as_f64().filter(|v| v.is_finite())?;
            match key {
                "volume_mm3" => Some(crate::prefs::show_mm(app, value, 3)),
                "mass_g" => Some(crate::prefs::show_mass(app, value)),
                _ => None,
            }
        })
        .unwrap_or_else(|| "—".to_owned())
}

fn metric(app: &SolveApp, ui: &mut egui::Ui, metrics: Option<&Value>, key: &str) {
    let text = metric_text(app, metrics, key);
    ui_kit::text(ui, &text, ui_kit::Text::MonoCell);
}

impl Trial {
    // Put the first failure in its column. The full list below also fits a narrow panel.
    fn problem(&self, rows: &[Row]) -> Option<String> {
        if self.rejected || self.invalid(rows) {
            return Some(tr!("variants.limit").to_owned());
        }
        let r = self.result.as_ref()?;
        let failed = &r["diagnostics"]["failed"][0];
        if let (Some(name), Some(reason)) = (failed["name"].as_str(), failed["error"].as_str()) {
            return Some(format!("{name} · {reason}"));
        }
        let joint = &r["diagnostics"]["joints_lost"][0];
        if let (Some(name), Some(why)) = (joint["name"].as_str(), joint["why"].as_str()) {
            return Some(format!("{name} · {why}"));
        }
        r["error"].as_str().map(str::to_owned)
    }

    fn status(&self, rows: &[Row]) -> &'static str {
        if self.rejected || self.invalid(rows) {
            return tr!("variants.invalid");
        }
        let Some(r) = &self.result else {
            return if self.stale { tr!("variants.stale") } else { "—" };
        };
        if r["error"].is_string() && !r["diagnostics"].is_object() {
            tr!("variants.invalid")
        } else if incomplete(&r["metrics"]) {
            tr!("variants.partial")
        } else if self.ready() {
            tr!("variants.ok")
        } else {
            tr!("variants.failed")
        }
    }

    fn details(&self, ui: &mut egui::Ui, rows: &[Row]) {
        let title = self.title();
        let note = |ui: &mut egui::Ui, text: &str, warning: bool| {
            let style = if warning { ui_kit::Text::Hint("variant_note") } else { ui_kit::Text::Error("variant_problem") };
            ui_kit::text(ui, &format!("{title} · {text}"), style);
        };
        if self.rejected || self.invalid(rows) {
            note(ui, tr!("variants.limit"), false);
        }
        let Some(r) = &self.result else { return };
        if let Some(e) = r["error"].as_str() {
            note(ui, e, false);
        }
        for (kind, reason) in [
            ("failed", "error"),
            ("warned", "warning"),
            ("joints_lost", "why"),
            ("joints_flipped", ""),
            ("sketches_flipped", ""),
            ("sketches_failed", ""),
        ] {
            for entry in r["diagnostics"][kind].as_array().into_iter().flatten() {
                let name = entry["name"].as_str().unwrap_or("—");
                let why = entry[reason].as_str().unwrap_or(tr!("variants.failed"));
                note(ui, &format!("{name} · {why}"), kind == "warned");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_accept_empty_text_beside_a_number_but_reject_an_empty_number() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name":"span","expression":"24 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"label","expression":"''","unit":"text"})).unwrap();
        h.app.run("solid.box", json!({"length":"span","width":12,"height":6})).unwrap();
        let all = super::super::rows(&mut h.app);
        let span = all.iter().find(|r| r.name == "span").unwrap();
        let label = all.iter().find(|r| r.name == "label").unwrap();
        let mut c = Comparison::new(&h.app.session, vec![span, label]);
        c.fill_first_row(&["32 mm", " "]);
        for trial in &mut c.trials {
            trial.inputs[1].clear();
        }
        let doc = &h.app.session.doc;
        assert_eq!(c.trials[0].changes(doc, &c.rows).unwrap()["label"], "''");
        assert!(c.trials[0].problem(&c.rows).is_none());
        assert_eq!(c.trials[1].status(&c.rows), tr!("variants.invalid"));
        assert!(c.trials[1].changes(doc, &c.rows).is_none());
        c.start(&mut h.app, None).unwrap();
        assert!(!c.poll(&mut h.app, &h.ctx));
        assert!(c.trials[0].ready());
        let volume = c.trials[0].result.as_ref().unwrap()["metrics"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 2304.0).abs() < 1e-6);
        assert_eq!(c.trials[0].status(&c.rows), tr!("variants.ok"));
        assert!(!c.trials[1].ready());
        c.start(&mut h.app, Some(0)).unwrap();
        assert!(c.poll(&mut h.app, &h.ctx));
        assert_eq!(h.app.session.doc.text_param("label").unwrap().text, "");
    }

    #[test]
    fn variants_leave_half_a_narrow_table_for_scrolling_trials() {
        let h = crate::scenario::Harness::new();
        let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(400.0);
            let overhead = ui_kit::table_min_width(ui, &[]);
            let width = ui_kit::table_min_width(ui, &[parameter_column(ui, 210.0)]) - overhead;
            assert!(width >= solidcraft_theme::Tokens::get().form_label_width);
            assert!(width + solidcraft_theme::Tokens::get().space_8 <= (400.0 - overhead) * 0.5);
        });
        output.textures_delta.clear();
    }
}
