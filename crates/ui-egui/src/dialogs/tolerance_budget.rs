//! A manual clearance in Measure. Each case keeps the exact command input beside its reply.
//! It lives only as long as this dialog. A change of design invalidates both cases.
use serde_json::{Value, json};
use solidcraft_ui_intent::form::{Accessory, Content, Field, Readout};

use super::measured_design;
use super::tool_body::ToolBody;
use crate::SolveApp;

const MAX_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Inputs {
    pub(crate) sizes: [String; 2],
    pub(crate) widths: [String; 2],
    pub(crate) modes: [usize; 2],
    pub(crate) shares: [String; 2],
    pub(crate) common: String,
    opposite: bool,
    pub(crate) factor: String,
    pub(crate) reason: String,
    advanced: bool,
    definition: String,
}

fn number(text: &str, label: &str) -> Result<f64, String> {
    text.trim().replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{label} · {}", tr!("budget.number")))
}

impl Inputs {
    pub(crate) fn request(&self) -> Result<Value, String> {
        if self.advanced {
            if self.definition.len() > MAX_BYTES {
                return Err(tr!("budget.size").into());
            }
            let definition: Value = serde_json::from_str(&self.definition).map_err(|e| e.to_string())?;
            return Ok(json!({"definition":definition}));
        }
        let mut variables = Vec::new();
        for (i, id) in ["A", "B"].into_iter().enumerate() {
            let width = &self.widths[i];
            if width.trim().is_empty() {
                return Err(format!("{id} · {}", tr!("budget.width")));
            }
            let mut variable = json!({"id":id,"nominal":{"expression": self.sizes[i]},
                "limits":{"deviations":{"lower":format!("-({width})"),"upper":width}}});
            match self.modes[i] {
                0 => {}
                1 => {
                    let share = number(&self.shares[i], tr!("budget.share"))?;
                    variable["process"] = json!({"from_limits":{"shift_share":share}});
                }
                2 => variable["process"] = json!("limits_only"),
                3 => variable["centre"] = json!("long_term_low"),
                4 => variable["centre"] = json!("long_term_high"),
                _ => return Err(tr!("budget.method").into()),
            }
            variables.push(variable);
        }
        let mut definition = json!({"variables":variables,"measures":[{"id":"A − B",
            "equation":{"linear":[{"variable":"A","factor":1},{"variable":"B","factor":-1}]},
            "requirement":{"lower":"0 mm"}}]});
        if !self.common.trim().is_empty() {
            let sign = if self.opposite { -1 } else { 1 };
            definition["shared_effects"] = json!([{"name":"A/B","random_drift":true,"std_dev":self.common,
                "acts_on":[{"variable":"A","factor":1},{"variable":"B","factor":sign}]}]);
        }
        if !self.factor.trim().is_empty() {
            definition["planning_factor"] = json!(number(&self.factor, tr!("budget.factor"))?);
            definition["planning_reason"] = json!(self.reason);
        }
        Ok(json!({"definition":definition}))
    }

    fn edit(&mut self, host: &mut impl ToolBody) {
        host.show([Field::toggle("budget_advanced", tr!("budget.advanced"), &mut self.advanced)]);
        if self.advanced {
            let mut changed = false;
            host.show([Field::content(
                "budget_json",
                Content::Multiline { label: tr!("budget.definition"), value: &mut self.definition, rows: 6, limit: MAX_BYTES, changed: &mut changed },
            )]);
            return;
        }
        host.show([Field::hint("budget_chain", tr!("budget.chain"))]);
        let options = [tr!("budget.normal"), tr!("budget.split"), tr!("budget.limits"), tr!("budget.low"), tr!("budget.high")];
        for (i, id) in ["A", "B"].into_iter().enumerate() {
            host.show([
                Field::text(&format!("size_{id}"), id, &mut self.sizes[i], "mm"),
                Field::text(&format!("width_{id}"), "±", &mut self.widths[i], "mm"),
                Field::choice(&format!("method_{id}"), tr!("budget.method"), &mut self.modes[i], &options).with_help(tr!("budget.centres")),
            ]);
            if self.modes[i] == 1 {
                host.show([
                    Field::text(&format!("share_{id}"), tr!("budget.share"), &mut self.shares[i], "0 … 1").with_help(tr!("budget.split_help"))
                ]);
            }
        }
        host.show([Field::text("budget_common", tr!("budget.common"), &mut self.common, "mm").with_help(tr!("budget.common_help"))]);
        if !self.common.trim().is_empty() {
            host.show([Field::toggle("budget_opposite", tr!("budget.opposite"), &mut self.opposite)]);
        }
        host.show([Field::text("budget_factor", tr!("budget.factor"), &mut self.factor, "1 … 10").with_help(tr!("budget.factor_help"))]);
        if !self.factor.trim().is_empty() {
            host.show([Field::text("budget_reason", tr!("budget.reason"), &mut self.reason, "")]);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub(crate) inputs: Inputs,
    design: Option<(String, usize, u64)>,
    evaluated: Option<Inputs>,
    current: Option<Value>,
    baseline: Option<Value>,
    error: Option<String>,
}

impl Draft {
    fn evaluate(&self, app: &mut SolveApp) -> Result<Value, String> {
        let request = self.inputs.request()?;
        let reply = app.run("tolerance.study.evaluate", request.clone())?;
        Ok(json!({"command":"tolerance.study.evaluate","unit":"mm","revision":app.session.model_revision(),
            "method":"Signed arithmetic limits and conditional 3-sigma RSS. Planning scales the residual only.",
            "assumptions":"Normal tails may leave the limits. Shared effects are included in marginal spreads. Effective count measures concentration only.",
            "request":request,"result":reply}))
    }

    pub(crate) fn rows(&mut self, app: &mut SolveApp, host: &mut impl ToolBody) {
        if !host.expanded("measure_budget", tr!("budget.title"), false) {
            return;
        }
        let design = measured_design(&app.session);
        if self.design.as_ref() != Some(&design) {
            self.baseline = None;
            self.current = None;
            self.error = None;
            self.design = Some(design);
        }
        self.inputs.edit(host);
        if self.evaluated.as_ref().is_some_and(|inputs| inputs != &self.inputs) {
            self.evaluated = None;
            self.current = None;
            self.error = None;
        }
        let mut run = false;
        host.show([Field::action("budget_run", tr!("budget.run"), true, &mut run).target("budget:run")]);
        if run {
            self.evaluated = Some(self.inputs.clone());
            self.current = None;
            self.error = None;
            match self.evaluate(app) {
                Ok(case) => self.current = Some(case),
                Err(message) => self.error = Some(message),
            }
            host.request_repaint();
        }
        if let Some(error) = &self.error {
            host.note([Field::content("budget_error", Content::Error(&crate::i18n::tr_diagnostic(error)))]);
        }
        let (mut pin, mut clear) = (false, false);
        if let Some(current) = &self.current {
            host.show([Field::action("budget_pin", tr!("budget.pin"), true, &mut pin).target("budget:pin")]);
            if pin {
                self.baseline = Some(current.clone());
            }
        }
        if self.baseline.is_some() {
            host.show([Field::action("budget_clear", tr!("budget.clear"), true, &mut clear)]);
            if clear {
                self.baseline = None;
            }
        }
        if self.current.is_none() && self.baseline.is_none() {
            return;
        }
        host.show([Field::hint("budget_scope", tr!("budget.scope"))]);
        let mut rows = Vec::new();
        if let Some(baseline) = &self.baseline {
            describe(&mut rows, tr!("budget.baseline"), baseline);
        }
        if let Some(current) = &self.current {
            describe(&mut rows, tr!("budget.current"), current);
        }
        let (mut chosen, mut hovered, mut acted) = (None, None, None);
        host.show([Field::accessory(
            "budget_cases",
            Accessory::Readouts {
                namespace: "budget",
                secondary_label: None,
                wrapped: true,
                rows,
                chosen: &mut chosen,
                hovered: &mut hovered,
                acted: &mut acted,
            },
        )]);
    }
}

fn describe(rows: &mut Vec<Readout>, title: &str, case: &Value) {
    let report = &case["result"];
    let key = rows.len().to_string();
    rows.push(Readout { key, name: title.into(), value: tr!("budget.report").into(), copy: true, copy_text: case.to_string(), ..Default::default() });
    let mut line = |name: &str, value: String| {
        rows.push(Readout { key: rows.len().to_string(), name: name.into(), value, ..Default::default() });
    };
    let number = |n: &Value| {
        n.as_f64().map_or_else(
            || "—".into(),
            |v| {
                if v != 0.0 && !(1e-5..1e6).contains(&v.abs()) {
                    format!("{v:.5e}")
                } else {
                    format!("{v:.6}").trim_end_matches('0').trim_end_matches('.').to_string()
                }
            },
        )
    };
    let range = |r: &Value| format!("{} … {} mm", number(&r["lower"]), number(&r["upper"]));
    for m in report["measures"].as_array().into_iter().flatten() {
        line(&format!("{} · {}", m["id"].as_str().unwrap_or_default(), tr!("budget.arithmetic")), range(&m["worst_case"]));
        let p = &m["prediction"];
        if p.is_null() {
            line(tr!("budget.method"), tr!("budget.limits").into());
            continue;
        }
        line(tr!("budget.mean"), range(&p["mean"]));
        line(tr!("budget.prediction"), range(&p["range"]));
        if let Some(ids) = p["limits_only"].as_array().filter(|v| !v.is_empty()) {
            line(tr!("budget.limits"), ids.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
        }
        for item in p["drift_contributions"].as_array().into_iter().flatten() {
            line(tr!("budget.split"), format!("{} · ±{} mm", item["variable"].as_str().unwrap_or_default(), number(&item["half_width"])));
        }
        if p["residual_half_width"].is_number() {
            line(tr!("budget.residual"), format!("±{} mm", number(&p["residual_half_width"])));
        }
        for name in p["random_drifts"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            line(tr!("budget.common"), name.into());
        }
        if p["shared_sources"] == true {
            line(tr!("budget.covariance"), tr!("budget.shared").into());
            if p["independent_std_dev"].is_number() {
                line(tr!("budget.independent"), format!("{} mm", number(&p["independent_std_dev"])));
                line(tr!("budget.actual"), format!("{} mm", number(&p["std_dev"])));
            }
        }
        let basis = match p["basis"].as_str() {
            Some("normal") => tr!("budget.normal"),
            Some("upper_bound") => tr!("budget.bound"),
            _ => tr!("budget.estimate"),
        };
        let outside = &p["expected_outside"]["outside_ppm"];
        let rates = outside.is_number().then(|| format!("{} ppm", number(outside)));
        line(tr!("budget.tails"), rates.map_or_else(|| basis.into(), |r| format!("{basis} · {r}")));
        if let Some(count) = p["effective_count"].as_f64() {
            let label = if p["shared_sources"] == true { tr!("budget.sources") } else { tr!("budget.count") };
            line(label, format!("{count:.3}"));
            let top = &p["dominant"];
            if let Some(name) = top["variable"].as_str().or_else(|| top["shared_effect"].as_str()) {
                line(tr!("budget.largest"), format!("{name} · {:.1} %", 100.0 * top["share"].as_f64().unwrap_or_default()));
            }
        }
        let plan = &m["planning"];
        if let Some(factor) = plan["factor"].as_f64() {
            line(tr!("budget.factor"), format!("×{factor} · {}", range(&plan["range"])));
            line(tr!("budget.allowance"), format!("±{} mm", number(&plan["allowance"])));
            line(tr!("budget.reason"), plan["reason"].as_str().unwrap_or_default().into());
            if plan["wider_than_worst_case"] == true {
                line(tr!("budget.limits"), tr!("budget.wider").into());
            }
        }
    }
}
