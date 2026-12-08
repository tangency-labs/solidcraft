//! The dimension-only form for the existing Gears command.
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as Unit;
use solidcraft_gear::{Kind, Spec, sprocket::CHAINS};
use std::collections::BTreeMap;

use crate::{
    SolveApp,
    ui_kit::{Count, choice_row, count_row, expr_row},
};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct QuickGear {
    kind: usize,
    values: BTreeMap<&'static str, String>,
    member: usize,
    chain: usize,
}

const TYPES: [(&str, Kind); 9] = [
    ("ui.gear_quick.spur", Kind::Spur),
    ("ui.gear_quick.helical", Kind::Helical),
    ("ui.gear_quick.herringbone", Kind::Herringbone),
    ("ui.gear_quick.bevel", Kind::Bevel),
    ("ui.gear_quick.worm", Kind::Worm),
    ("ui.gear_quick.sprocket", Kind::Sprocket),
    ("ui.gear_quick.rack", Kind::Rack),
    ("ui.gear_quick.pinion", Kind::Spur),
    ("ui.gear_quick.rack_pinion", Kind::Rack),
];

const PINION: usize = 7;
const RACK_PINION: usize = 8;
const IDS: &str = "ui.gear_quick";

#[derive(Clone, Copy)]
struct Field {
    key: &'static str,
    label: &'static str,
    unit: Unit,
    count: Option<(u32, u32)>,
    default: f64,
}

impl Field {
    fn text(self, v: f64) -> String {
        match self.unit {
            Unit::Length => format!("{v} mm"),
            Unit::Angle => format!("{v} deg"),
            _ => v.to_string(),
        }
    }

    fn label(self, app: &SolveApp) -> String {
        app.tr(&format!("{IDS}.{}", self.label)).to_owned()
    }
}

impl Default for QuickGear {
    fn default() -> Self {
        Self::new(0)
    }
}

impl QuickGear {
    pub(super) fn new(kind: usize) -> Self {
        let mut q = Self { kind, values: BTreeMap::new(), member: 0, chain: CHAINS.iter().position(|c| c.id == "08b").unwrap_or(0) };
        // A worm can be made without the wheel; its first member is the wheel.
        if q.family() == Kind::Worm {
            q.member = 2;
        }
        for f in q.fields() {
            q.values.insert(f.key, f.text(f.default));
        }
        q
    }

    fn family(&self) -> Kind {
        TYPES.get(self.kind).map_or(Kind::Spur, |t| t.1)
    }

    fn id(&self) -> &'static str {
        match self.kind {
            PINION => "pinion",
            RACK_PINION => "rack_pinion",
            _ => self.family().name(),
        }
    }

    fn fields(&self) -> Vec<Field> {
        let kind = self.family();
        let d = Spec::defaults_for(kind);
        let length = |key, label, default| Field { key, label, unit: Unit::Length, count: None, default };
        let angle = |key, label, default| Field { key, label, unit: Unit::Angle, count: None, default };
        let count = |key, label, value: u32, min, max| Field { key, label, unit: Unit::Unitless, count: Some((min, max)), default: f64::from(value) };
        if kind == Kind::Sprocket {
            return vec![count("teeth", "teeth", d.teeth, 3, 2000), length("bore", "bore", 0.0)];
        }
        let mut out = vec![length("module", "module", d.module)];
        match kind {
            Kind::Rack => {
                let pair = self.kind == RACK_PINION;
                out.push(count("rack_teeth", "rack_teeth", d.rack_teeth, if pair { 3 } else { 1 }, 2000));
                if pair {
                    out.push(count("teeth", "pinion_teeth", d.teeth, 3, 2000));
                }
            }
            Kind::Worm => {
                out.push(count("teeth", "wheel_teeth", d.teeth, 3, 2000));
                out.push(count("starts", "starts", d.starts, 1, 12));
                // The wheel alone is still planned on its worm's pitch diameter (its hob and
                // throat); the length only where the worm is built.
                out.push(length("worm_diameter", "worm_diameter", 0.0));
                if self.member != 1 {
                    out.push(length("worm_length", "worm_length", 0.0));
                }
            }
            Kind::Bevel => {
                out.push(count("teeth", "pinion_teeth", d.teeth, 3, 2000));
                out.push(count("teeth2", "mate_teeth", d.teeth2, 3, 2000));
                out.push(angle("shaft_angle", "shaft_angle", d.shaft_angle));
            }
            _ => out.push(count("teeth", "teeth", d.teeth, 3, 2000)),
        }
        if kind != Kind::Worm || self.member != 2 {
            out.push(length("face_width", "face_width", d.face_width));
        }
        out.push(angle("pressure_angle", "pressure_angle", d.pressure_angle));
        if matches!(kind, Kind::Helical | Kind::Herringbone) {
            out.push(angle("helix_angle", "helix_angle", d.helix));
        }
        if !matches!(kind, Kind::Rack | Kind::Bevel | Kind::Worm) {
            out.push(length("bore", "bore", 0.0));
        }
        out
    }

    /// Only sets made in this form reopen here. Other numbers-only commands may use more
    /// options than the form shows and must remain editable through the existing dialog.
    pub(super) fn restored(p: &Value) -> Option<Self> {
        let quick = p.get("ui")?.get("quick_gear")?.as_str()?;
        let index = match quick {
            "pinion" => PINION,
            "rack_pinion" => RACK_PINION,
            _ => TYPES.iter().position(|t| t.1.name() == quick)?,
        };
        let mut q = Self::new(index);
        if p.get("type").and_then(Value::as_str) != Some(q.family().name())
            || (index == RACK_PINION) != (p.get("rack_pinion").and_then(Value::as_bool) == Some(true))
        {
            return None;
        }
        q.member = p.get("only").and_then(Value::as_u64).filter(|v| *v <= 2).unwrap_or(0) as usize;
        if let Some(chain) = p.get("chain").and_then(Value::as_str).and_then(|id| CHAINS.iter().position(|c| c.id == id)) {
            q.chain = chain;
        }
        for f in q.fields() {
            let v = if f.key == "bore" { p["bore"]["diameter"].as_f64() } else { p[f.key].as_f64() };
            q.values.insert(f.key, f.text(v.unwrap_or(f.default)));
        }
        Some(q)
    }

    pub(super) fn request(&self, app: &SolveApp) -> Result<Value, String> {
        let kind = self.family();
        let mut p = json!({"type": kind.name(), "ui": {"quick_gear": self.id()}});
        if self.kind == RACK_PINION {
            p["rack_pinion"] = json!(true);
        }
        if self.kind == PINION {
            p["name"] = json!("Pinion");
        }
        if matches!(kind, Kind::Worm | Kind::Bevel) && self.member != 0 {
            p["only"] = json!(self.member);
        }
        if kind == Kind::Sprocket
            && let Some(c) = CHAINS.get(self.chain)
        {
            p["chain"] = json!(c.id);
        }
        for f in self.fields() {
            let text = self.values.get(f.key).cloned().unwrap_or_else(|| f.text(f.default));
            let label = f.label(app);
            crate::length_input::no_definition(text.trim(), &label)?;
            let v = crate::length_input::eval(&app.session.doc, text.trim(), f.unit).map_err(|e| format!("{label}: {e}"))?;
            if let Some((min, max)) = f.count {
                if v.fract() != 0.0 || !(f64::from(min)..=f64::from(max)).contains(&v) {
                    return Err(format!("{label}: {min}–{max}"));
                }
                p[f.key] = json!(v as u32);
            } else if v.is_finite() {
                match f.key {
                    "bore" if v != 0.0 => p["bore"] = json!({"type": "round", "diameter": v}),
                    "bore" => {}
                    _ => p[f.key] = json!(if matches!(f.unit, Unit::Angle) { v.to_degrees() } else { v }),
                }
            } else {
                return Err(label);
            }
        }
        Ok(p)
    }

    pub(super) fn rows(&mut self, app: &SolveApp, ui: &mut egui::Ui, editing: bool) -> bool {
        let label = |id: &'static str| app.tr(id);
        let choices: Vec<&str> = TYPES.iter().map(|t| label(t.0)).collect();
        ui.add_enabled_ui(!editing, |ui| {
            let was = self.kind;
            choice_row(ui, label("ui.gear_quick.type"), "gear_quick_type", &mut self.kind, &choices);
            if was != self.kind {
                *self = Self::new(self.kind);
            }
        });
        match self.family() {
            Kind::Sprocket => {
                let chains: Vec<&str> = CHAINS.iter().map(|c| c.label).collect();
                choice_row(ui, label("ui.gear_quick.chain"), "gear_quick_chain", &mut self.chain, &chains);
            }
            k @ (Kind::Bevel | Kind::Worm) => {
                let first = if k == Kind::Worm { "ui.gear_quick.wheel" } else { "ui.gear_quick.pinion" };
                let second = if k == Kind::Worm { "ui.gear_quick.worm_shaft" } else { "ui.gear_quick.mate" };
                let options = ["ui.gear_quick.both", first, second].map(label);
                choice_row(ui, label("ui.gear_quick.parts"), "gear_quick_member", &mut self.member, &options);
            }
            _ => {}
        }
        let eval = |s: &str| app.session.doc.eval(s.trim(), Unit::Unitless).ok();
        let mut enter = false;
        for f in self.fields() {
            let text = self.values.entry(f.key).or_insert_with(|| f.text(f.default));
            let label = f.label(app);
            enter |= if let Some((min, max)) = f.count {
                count_row(ui, &label, text, &Count { min: min.into(), max: max.into(), eval: &eval })
            } else {
                expr_row(ui, &label, text)
            };
        }
        enter
    }
}
