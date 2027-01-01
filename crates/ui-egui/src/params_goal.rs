//! Find Value…: looks for the value of a parameter that gives a wanted mass, volume or kept
//! measurement (`inspect.parameter_goal`, on a copy beside the window), and Apply sets it.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::expr::{self, Kind};
use solidcraft_engine::doc::progress::Progress;

use super::{ParamsDialog, Row, change, rows};
use crate::{SolveApp, ui_kit};

/// The window for one parameter.
pub(super) struct FindValue {
    parameter: String,
    unit: String,
    goals: Vec<Goal>,
    bodies: Vec<String>,
    form: Form,
    /// The design the bodies and the answer belong to.
    design: (String, u64),
    search: Option<Search>,
    found: Option<Value>,
    error: Option<String>,
}

/// What the user picked and typed.
#[derive(Clone, Default, PartialEq)]
struct Form {
    goal: usize,
    /// 0 for all bodies.
    body: usize,
    target: String,
    from: String,
    to: String,
    step: String,
}

/// Something that can reach a target: the mass, the volume, or a kept measurement by its name.
struct Goal {
    label: String,
    kind: Kind,
    /// The unit of a target typed without one.
    unit: String,
}

impl Goal {
    fn new(label: &str, kind: Kind, unit: String) -> Goal {
        Goal { label: label.to_owned(), kind, unit }
    }

    /// The size of `unit` in what the command takes: g, mm, mm², mm³ or degrees.
    fn size(&self, unit: &str) -> f64 {
        let size = |unit: &str| expr::unit_info(unit).map_or(1.0, |(_, size)| size);
        size(unit) / if self.kind == Kind::Angle { size("deg") } else { 1.0 }
    }
}

/// A search running beside the window; dropped, it stops at the next value.
struct Search {
    reply: Receiver<Result<Value, String>>,
    progress: Arc<Progress>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

fn design(app: &SolveApp) -> (String, u64) {
    (app.session.document_id.clone(), app.session.model_revision())
}

/// A number to six digits, with its unit.
fn shown(value: f64, unit: &str) -> String {
    let value = format!("{value:.5e}").parse().unwrap_or(value);
    if unit.is_empty() { value.to_string() } else { format!("{value} {unit}") }
}

/// What a box holds, as a number of `unit`: `900 g` in kilograms is 0.9.
fn number(s: &mut Session, text: &str, unit: &str) -> Result<f64, String> {
    let r = s.execute("expr.evaluate", &json!({"expression": text, "unit": unit})).map_err(|e| e.to_string())?;
    r["display_value"].as_f64().ok_or_else(|| format!("{text}: {}", r["error"].as_str().unwrap_or_default()))
}

impl FindValue {
    /// For the parameter of row `r`, between half and twice its value now.
    pub(super) fn new(app: &mut SolveApp, r: &Row) -> FindValue {
        let doc = &app.session.doc;
        let unit_of = |kind| expr::unit_for_design(kind, &doc.units);
        let mass = Some(app.preferences.mass_unit.clone()).filter(|unit| Kind::from_unit(unit) == Kind::Mass);
        let mut goals = vec![
            Goal::new(solidcraft_ui_text::tr_label("Mass"), Kind::Mass, mass.unwrap_or_else(|| unit_of(Kind::Mass))),
            Goal::new(solidcraft_ui_text::tr_label("Volume"), Kind::Volume, unit_of(Kind::Volume)),
        ];
        goals.extend(doc.measurements.iter().map(|kept| {
            let kind = match kept.value.as_str() {
                "angle" => Kind::Angle,
                "area" => Kind::Area,
                "volume" => Kind::Volume,
                _ => Kind::Length,
            };
            Goal::new(&kept.name, kind, unit_of(kind))
        }));
        let names = app.session.execute("inspect.measure", &json!({"names_only": true})).unwrap_or_default();
        let names = names["bodies"].as_array().into_iter().flatten().filter_map(|body| body["name"].as_str());
        let around = |times: f64| r.value.filter(|value| *value > 0.0).map(|value| shown(value * times, &r.unit)).unwrap_or_default();
        let count = r.unit.is_empty() && r.value.is_some_and(|value| value.fract() == 0.0);
        FindValue {
            parameter: r.name.clone(),
            unit: r.unit.clone(),
            goals,
            bodies: names.map(str::to_owned).collect(),
            // A count takes no fractions.
            form: Form { from: around(0.5), to: around(2.0), step: if count { "1".into() } else { String::new() }, ..Form::default() },
            design: design(app),
            search: None,
            found: None,
            error: None,
        }
    }

    fn goal(&self) -> &Goal {
        &self.goals[self.form.goal.min(self.goals.len() - 1)]
    }

    /// The unit the target is typed in, as `g` in `130 g`: the results are shown in it too.
    fn unit(&self) -> &str {
        let typed = self.form.target.trim_start_matches(|c: char| c.is_ascii_digit() || " .,+-".contains(c)).trim_end();
        if expr::unit_info(typed).is_some_and(|(kind, _)| kind == self.goal().kind) { typed } else { &self.goal().unit }
    }

    /// The names of what is chosen.
    fn choice(&self) -> (&str, Option<&String>) {
        (&self.goal().label, self.form.body.checked_sub(1).and_then(|at| self.bodies.get(at)))
    }

    /// The same window for the design as it is now, none when the parameter is gone. An answer or a
    /// running search was for the design as it was.
    fn again(self, app: &mut SolveApp) -> Option<FindValue> {
        let row = rows(app).into_iter().find(|r| r.name == self.parameter)?;
        let mut now = FindValue { form: self.form.clone(), ..FindValue::new(app, &row) };
        if now.choice() != self.choice() {
            (now.form.goal, now.form.body) = (0, 0);
        }
        now.error = self.search.is_some().then(|| tr!("parameters.goal.changed").to_owned());
        Some(now)
    }

    /// Stops a running search. Whether there was one.
    pub(super) fn stop(&mut self) -> bool {
        self.search.take().is_some()
    }

    fn params(&self, s: &mut Session) -> Result<Value, String> {
        let goal = self.goal();
        let what = ["mass", "volume", "measurement"][self.form.goal.min(2)];
        let (from, to) = (number(s, &self.form.from, &self.unit)?, number(s, &self.form.to, &self.unit)?);
        if from >= to {
            return Err(tr!("parameters.goal.limits").to_owned());
        }
        let mut p = json!({
            "parameter": self.parameter,
            "from": from,
            "to": to,
            "goal": what,
            "target": number(s, &self.form.target, &goal.unit)? * goal.size(&goal.unit),
        });
        if !self.form.step.trim().is_empty() {
            p["step"] = json!(number(s, &self.form.step, &self.unit)?);
        }
        if self.form.goal > 1 {
            p["item"] = json!(goal.label);
        } else if let (_, Some(body)) = self.choice() {
            p["item"] = json!(body);
        }
        Ok(p)
    }

    /// Search beside the window, or here where nothing runs beside it (the web, tests).
    fn start(&mut self, app: &mut SolveApp) {
        self.error = None;
        let p = match self.params(&mut app.session) {
            Ok(p) => p,
            Err(why) => return self.error = Some(why),
        };
        let progress = Arc::new(Progress::default());
        match crate::design_properties::measure_beside(app, "inspect.parameter_goal", &p, progress.clone()) {
            Some(reply) => self.search = Some(Search { reply, progress }),
            None => {
                let reply = app.session.execute("inspect.parameter_goal", &p).map_err(|e| e.to_string());
                self.answered(reply);
            }
        }
    }

    fn answered(&mut self, reply: Result<Value, String>) {
        self.search = None;
        let refused = |why: String| (None, Some(crate::friendly_error("inspect.parameter_goal", &why)));
        (self.found, self.error) = reply.map_or_else(refused, |found| (Some(found), None));
    }

    /// The value found, if there is one.
    fn value(&self) -> Option<f64> {
        self.found.as_ref()?["value"].as_f64()
    }

    fn rows(&mut self, ui: &mut egui::Ui) {
        let _names = solidcraft_ui_text::resolved_labels();
        let goals: Vec<_> = self.goals.iter().map(|goal| goal.label.as_str()).collect();
        ui_kit::choice_row(ui, tr!("parameters.goal.goal"), "parameter_goal", &mut self.form.goal, &goals);
        if self.form.goal < 2 && self.bodies.len() > 1 {
            let all = [tr!("parameters.goal.all_bodies")];
            let bodies: Vec<_> = all.into_iter().chain(self.bodies.iter().map(String::as_str)).collect();
            ui_kit::choice_row(ui, tr!("parameters.goal.body"), "parameter_goal_body", &mut self.form.body, &bodies);
        }
        let unit = self.goal().unit.clone();
        ui_kit::hint_row(ui, tr!("parameters.goal.target"), &mut self.form.target, &unit);
        ui_kit::hint_row(ui, tr!("parameters.goal.smallest"), &mut self.form.from, &self.unit);
        ui_kit::hint_row(ui, tr!("parameters.goal.largest"), &mut self.form.to, &self.unit);
        ui_kit::hint_row(ui, tr!("parameters.goal.step"), &mut self.form.step, tr!("parameters.goal.any_step"));
    }

    /// The answer in words, the feature that fails where that is why, and what was tried.
    fn answer(&self, ui: &mut egui::Ui, found: &Value) {
        let (unit, size) = (self.unit(), self.goal().size(self.unit()));
        let value_of = |t: &Value| shown(t["value"].as_f64().unwrap_or_default(), &self.unit);
        let result_of = |t: &Value| t["result"].as_f64().map(|result| shown(result / size, unit));
        let none = Vec::new();
        let tries = found["tries"].as_array().unwrap_or(&none);
        let (value, result) = (value_of(found), result_of(found).unwrap_or_default());
        let reached = found["reached"] == true;
        if reached {
            let text = tr!("parameters.goal.found", name = &self.parameter, value = &value, result = &result);
            ui_kit::text(ui, &text, ui_kit::Text::SuccessReport("parameter_goal"));
        } else {
            let text = if self.value().is_some() {
                tr!("parameters.goal.nearest", name = &self.parameter, value = &value, result = &result)
            } else {
                tr!("parameters.goal.nothing").to_owned()
            };
            ui_kit::text(ui, &text, ui_kit::Text::Report("parameter_goal", true));
            if let Some(failed) = tries.iter().find(|t| t["error"].is_string()) {
                let text = tr!("parameters.goal.fails", value = &value_of(failed), why = failed["error"].as_str().unwrap_or_default());
                ui_kit::text(ui, &text, ui_kit::Text::Report("parameter_goal_fails", true));
            }
        }
        let tried: Vec<_> = tries.iter().map(|t| format!("{} → {}", value_of(t), result_of(t).unwrap_or_else(|| "–".into()))).collect();
        ui_kit::text(ui, &tr!("parameters.goal.tried", tries = &tried.join("; ")), ui_kit::Text::Note("parameter_goal_tries"));
    }
}

pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog) {
    let Some(mut f) = d.goal.take() else { return };
    let design = design(app);
    if f.design.0 != design.0 {
        return;
    }
    if f.design != design {
        let Some(now) = f.again(app) else { return };
        f = now;
    }
    match f.search.as_ref().map(|search| search.reply.try_recv()) {
        Some(Ok(reply)) => f.answered(reply),
        Some(Err(TryRecvError::Disconnected)) => f.answered(Err(tr!("ui.properties.measuring_failed").to_owned())),
        Some(Err(TryRecvError::Empty)) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        None => {}
    }
    let before = f.form.clone();
    let title = tr!("parameters.goal.title", name = &f.parameter);
    let ok = if f.value().is_some() { tr!("ui.apply") } else { tr!("parameters.goal.find") };
    let cancel = if f.search.is_some() { tr!("ui.cancel") } else { tr!("ui.close") };
    let computing = app.computing_since().is_some() || !app.deferred_queue.is_empty();
    let ready = !computing && f.search.is_none() && [&f.form.target, &f.form.from, &f.form.to].iter().all(|text| !text.trim().is_empty());
    // In front of Parameters, also when that is clicked.
    let layer = |id: &str| egui::LayerId::new(egui::Order::Middle, egui::Id::unique(id));
    ctx.set_sublayer(layer("sc_params_dialog"), layer("sc_parameter_goal"));
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_parameter_goal"), "params", &title).actions(ok, cancel, None).show(ctx, ready, |ui| {
            ui.add_enabled_ui(f.search.is_none(), |ui| f.rows(ui));
            if let Some(search) = &f.search {
                // From the first frame, so that Cancel doesn't move away from the pointer.
                let (value, tried, most) = search.progress.item().unwrap_or_else(|| (f.form.from.clone(), 0, 1));
                ui_kit::text(ui, &tr!("parameters.goal.trying", value = &value, count = &tried.to_string()), ui_kit::Text::Note("parameter_goal"));
                ui_kit::progress(ui, "parameter_goal", tried as f32 / most as f32);
            }
            if let Some(error) = &f.error {
                ui_kit::text(ui, error, ui_kit::Text::Error("parameter_goal_error"));
            }
            if let Some(found) = &f.found {
                f.answer(ui, found);
            }
        });
    // Parameters has these buttons too, and is drawn after.
    for (handle, key) in [("parameter_goal:ok", "dialog:ok"), ("parameter_goal:cancel", "dialog:cancel")] {
        if let Some(at) = crate::scenario::handle_at(key) {
            crate::scenario::publish_handle(handle, at);
        }
    }
    if f.form != before {
        (f.found, f.error) = (None, None);
    }
    let expression = f.found.as_ref().map(|found| found["expression"].clone()).filter(Value::is_string);
    match (action, expression) {
        (ui_kit::Action::Ok, Some(expression)) => {
            let listed = |app: &mut SolveApp| rows(app).into_iter().find(|r| r.name == f.parameter).map(|r| r.expression);
            let before = listed(app);
            f.error = change(app, d, json!({"name": f.parameter, "expression": expression})).err();
            if f.error.is_none() {
                d.editing.remove(&f.parameter);
                // Put back by Cancel, as an expression typed in the table is (#15377). With "Apply each
                // change as you leave its field" off, what Apply sets stays, here as there.
                if app.preferences.parameters_apply_live
                    && let (Some(before), Some(now)) = (before, listed(app))
                {
                    d.applied.entry(f.parameter.clone()).or_insert_with(|| (before, String::new())).1 = now;
                }
                return;
            }
        }
        (ui_kit::Action::Ok, None) => f.start(app),
        // Cancel stops a search and leaves the window open.
        (ui_kit::Action::Cancel, _) if f.stop() => {}
        (ui_kit::Action::Cancel, _) => return,
        _ if closed => return,
        _ => {}
    }
    d.goal = Some(f);
}

#[cfg(test)]
#[path = "params_goal_tests.rs"]
mod tests;
