//! Bead is a form on an existing panel. The sheet command owns the rule defaults and forming limits.
use super::*;
use solidcraft_engine::Session;
use solidcraft_engine::sketch::CurveKind;

#[derive(Clone, Debug)]
pub struct Form {
    pub width: String,
    pub depth: String,
    pub flip: bool,
    pub angle: String,
    pub by_width: bool,
    pub crown_width: String,
    pub base_radius: String,
    pub crown_radius: String,
    pub end_length: String,
    pub margin: String,
}

impl Form {
    pub(super) fn new() -> Self {
        Self {
            width: "10 mm".into(),
            depth: "2 mm".into(),
            flip: false,
            angle: String::new(),
            by_width: false,
            crown_width: String::new(),
            base_radius: String::new(),
            crown_radius: String::new(),
            end_length: String::new(),
            margin: String::new(),
        }
    }

    pub(super) fn rows(&mut self, app: &SolveApp, host: &mut impl ToolBody) -> bool {
        let enter = render(
            host,
            [
                Field::hint("sm_bead_hint", tr!(app, "ui.bead.pick")),
                Field::positive("sm_bead_width", "Width", &mut self.width, "").with_quantity(Quantity::Length),
                Field::positive("sm_bead_depth", "ui.depth", &mut self.depth, "").with_quantity(Quantity::Length),
                Field::toggle("sm_bead_flip", "Flip", &mut self.flip),
            ],
        );
        let rule = tr!(app, "from the rule");
        let slope = if self.by_width {
            Field::expr("sm_bead_crown", "ui.bead.crown", &mut self.crown_width, "").with_quantity(Quantity::Length)
        } else {
            Field::expr("sm_bead_angle", "ui.bead.angle", &mut self.angle, "45°").with_quantity(Quantity::Angle)
        };
        let shape = Field::section(
            "sm_bead_shape",
            "Shape",
            false,
            vec![
                Field::toggle("sm_bead_by_width", "ui.bead.by_width", &mut self.by_width),
                slope,
                Field::expr("sm_bead_base_radius", "ui.bead.base_radius", &mut self.base_radius, rule).with_quantity(Quantity::Length),
                Field::expr("sm_bead_crown_radius", "ui.bead.crown_radius", &mut self.crown_radius, rule).with_quantity(Quantity::Length),
                Field::expr("sm_bead_end", "ui.bead.end", &mut self.end_length, tr!(app, "ui.bead.ramp")).with_quantity(Quantity::Length),
                Field::expr("sm_bead_margin", "Margin", &mut self.margin, tr!(app, "ui.bead.clearance")).with_quantity(Quantity::Length),
            ],
        );
        let changed = render(host, [shape]);
        if let Some(warning) = app.preview.warning.as_deref() {
            render(host, [Field::warning("sm_bead_warning", warning)]);
        }
        if app.preview.warning.is_some() || app.preview.error.is_some() {
            render(host, [Field::hint("sm_bead_recover", tr!(app, "ui.bead.recover"))]);
        }
        enter || changed
    }

    pub(super) fn params(&self, app: &SolveApp, picks: &[Sel]) -> Result<Value, String> {
        let ids = picks.curve_ids();
        let pick = tr!(app, "ui.bead.pick");
        if !(1..=solidcraft_engine::doc::MAX_BEADS).contains(&ids.len()) || ids.len() != picks.len() {
            return Err(pick.into());
        }
        let sketch = crate::dialogs::picks_sketch(app, picks, None).ok_or(pick)?;
        let state = crate::open_meshing::session_world(&app.session);
        let source = state.sketch(sketch).ok_or(pick)?;
        for id in &ids {
            let sk = &source.sketch;
            if !sk.curve_index(id).and_then(|i| sk.curves.get(i)).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. }) && !c.infinite) {
                return Err(tr!(app, "ui.bead.straight", line = id));
            }
        }
        // Keep the authored expressions. An omitted radius, end or margin follows the sheet
        // rule or depth on later edits instead of freezing today's evaluated number.
        let doc = &app.session.doc;
        let values = std::cell::OnceCell::new();
        let length = |text: &str, label: &str, zero: bool| {
            let value = if solidcraft_engine::doc::expr::is_literal(text) {
                doc.eval(text, ValueKind::Length)
            } else {
                solidcraft_engine::doc::Document::eval_as_features(values.get_or_init(|| doc.evaluation_values()), text, ValueKind::Length)
            };
            value.ok().filter(|n| n.is_finite() && (*n > 0.0 || (zero && *n == 0.0))).ok_or_else(|| tr!(app, "ui.bead.invalid", field = label))
        };
        let width = length(&self.width, tr!(app, "Width"), false)?;
        length(&self.depth, tr!(app, "ui.depth"), false)?;
        let mut p = json!({"sketch": sketch, "curves": ids, "width": self.width, "depth": self.depth, "flip": self.flip});
        if self.by_width {
            let label = tr!(app, "ui.bead.crown");
            if length(&self.crown_width, label, true)? >= width {
                return Err(tr!(app, "ui.bead.invalid", field = label));
            }
            p["crown_width"] = json!(self.crown_width);
        } else if !self.angle.trim().is_empty() {
            if !doc.eval(&self.angle, ValueKind::Angle).is_ok_and(|v| v > 0.0 && v < std::f64::consts::FRAC_PI_2) {
                return Err(tr!(app, "ui.bead.angle_range").into());
            }
            p["angle"] = json!(self.angle);
        }
        for (key, text, label) in [
            ("base_radius", &self.base_radius, tr!(app, "ui.bead.base_radius")),
            ("crown_radius", &self.crown_radius, tr!(app, "ui.bead.crown_radius")),
            ("end_length", &self.end_length, tr!(app, "ui.bead.end")),
            ("margin", &self.margin, tr!(app, "Margin")),
        ] {
            if !text.trim().is_empty() {
                length(text, label, key == "margin")?;
                p[key] = json!(text);
            }
        }
        Ok(p)
    }
}

/// A whole sketch can seed the list. Keep the individual picks editable.
pub(crate) fn lines(s: &Session, id: u64) -> Vec<Sel> {
    let st = crate::open_meshing::session_world(s);
    let Some(ss) = st.sketch(id) else { return Vec::new() };
    ss.sketch
        .curves
        .iter()
        .zip(solidcraft_engine::view::sketch_curves_visible(&ss.sketch))
        .filter(|(c, shown)| *shown && c.link.is_none() && !c.infinite && matches!(c.kind, CurveKind::Line { .. }))
        .map(|(c, _)| crate::selection::curve_pick(&c.id, id, s.active_sketch))
        .collect()
}

/// Only for highlighting and the canvas arrow. The engine resolves the target independently.
pub(crate) fn panel(s: &Session, d: &Dialog) -> Option<Sel> {
    let picks = items(&d.inputs, 0);
    let Sel::SketchCurve { id, .. } = picks.first()? else { return None };
    let st = crate::open_meshing::session_world(s);
    let ss = st.sketch(crate::dialogs::picks_sketch_in(s, picks, None)?)?;
    let sk = &ss.sketch;
    let CurveKind::Line { a, b } = sk.curves.get(sk.curve_index(id)?)?.kind else { return None };
    let at = ss.plane.to_world((sk.point(a)? + sk.point(b)?) * 0.5);
    match d.extra.get("body").and_then(Value::as_str) {
        Some(body) => crate::dialogs::face_sel_shown_on(s, body, at),
        None => crate::dialogs::face_sel_shown(s, at),
    }
}
