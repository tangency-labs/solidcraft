//! A projection weld's projections (W15): round, long or rings, chosen under Builds as, and the sizes of each beside
//! its width or diameter, with what ISO 8167:2021 gives them.
use super::*;

use solidcraft_engine::doc::weld_projected::{ProjectionForm, listed_inner, listed_length};

/// The projections as the panel holds them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectionDraft {
    /// 0 round, 1 long, 2 ring.
    pub shape: usize,
    /// A long one's length as typed; empty: the least the standard gives its width.
    pub length: String,
    /// A long one's degrees off the sheet's nearest edge as typed; empty: 0.
    pub angle: String,
    /// A ring's inner diameter as typed; empty: the standard's for its outer one.
    pub inner: String,
}

impl WeldPanelState {
    /// Whether this is a spot weld made by projection welding.
    pub(crate) fn projects(&self) -> bool {
        self.weld_type == WeldType::Spot && self.process.starts_with("23")
    }

    /// Size `d` as the weld is built with it, mm.
    fn projection_width(&self) -> f64 {
        self.mm(&self.size.d).or_else(|| self.basic_size("d")).unwrap_or_default()
    }

    /// What size `d` measures on projections that are not round.
    pub(crate) fn projection_label(&self) -> Option<&'static str> {
        match self.projection.shape {
            1 if self.projects() => Some(tr!("ui.weld.projection.width")),
            2 if self.projects() => Some(tr!("ui.weld.projection.outer")),
            _ => None,
        }
    }

    /// The shape and sizes as the weld saves them; none for round ones, and while a size is missing.
    pub(crate) fn projection_form(&self) -> Option<ProjectionForm> {
        let typed = |text: &str, listed: Option<f64>| if text.trim().is_empty() { listed } else { self.mm(text) };
        let (own, d) = (&self.projection, self.projection_width());
        match own.shape {
            1 if self.projects() => Some(ProjectionForm::Long {
                length: typed(&own.length, listed_length(d).map(|[least, _]| least))?,
                angle: crate::ui_kit::parse_number(&own.angle).unwrap_or(0.0),
            }),
            2 if self.projects() => Some(ProjectionForm::Ring { inner: typed(&own.inner, listed_inner(d))? }),
            _ => None,
        }
    }

    /// The shape as it is sent, with what is typed alone: weld.create takes the standard's for the rest, or asks for it.
    pub(crate) fn projection_sent(&self) -> serde_json::Value {
        let own = &self.projection;
        let mut sent = serde_json::json!({"shape": (["round", "long", "ring"].get(own.shape).copied().unwrap_or("round"))});
        let (key, text) = if own.shape == 1 { ("length", &own.length) } else { ("inner", &own.inner) };
        if own.shape != 0 && !text.trim().is_empty() {
            sent[key] = serde_json::json!(text.trim());
        }
        if own.shape == 1 && !own.angle.trim().is_empty() {
            // (an angle that is no number goes as typed, for weld.create to refuse)
            sent["angle"] = crate::ui_kit::parse_number(&own.angle).map_or_else(|| serde_json::json!(own.angle), |v| serde_json::json!(v));
        }
        sent
    }

    /// `p`, the weld as it is sent, to read its sheets by: a size still to be typed does not stop that, as `d` is
    /// proposed from the sheets.
    pub(crate) fn for_sheets(mut p: serde_json::Value) -> serde_json::Value {
        if let Some(projection) = p.get_mut("projection").and_then(serde_json::Value::as_object_mut) {
            match projection.get("shape").and_then(serde_json::Value::as_str) {
                Some("long") => projection.insert("length".into(), "1 mm".into()),
                Some("ring") => projection.insert("inner".into(), "1 mm".into()),
                _ => None,
            };
        }
        p
    }

    /// A saved weld's projections into the panel.
    pub(crate) fn load_projection(&mut self, saved: Option<ProjectionForm>) {
        self.projection = match saved {
            None => ProjectionDraft::default(),
            Some(ProjectionForm::Long { length, angle }) => {
                ProjectionDraft { shape: 1, length: self.shown(length), angle: angle.to_string(), ..Default::default() }
            }
            Some(ProjectionForm::Ring { inner }) => ProjectionDraft { shape: 2, inner: self.shown(inner), ..Default::default() },
        };
    }
}

/// The choice of the projections' shape.
pub(super) fn shape(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let shapes = [tr!("ui.weld.projection.round"), tr!("ui.weld.projection.long"), tr!("ui.weld.projection.ring")];
    render(sink, [Field::choice("projection_shape", tr!("ui.weld.projection.shape"), &mut state.projection.shape, &shapes)]);
}

/// The sizes beside `d`, and where the proposed ones are from.
pub(super) fn rows(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    if state.stack_sheets.is_some() && state.spot_proposed.as_ref() == Some(&state.size.d) {
        render(sink, [Field::hint("projection_listed", tr!("ui.weld.projection.listed"))]);
    }
    let (d, unit) = (state.projection_width(), state.unit.0.clone());
    let unlisted = || tr!("ui.weld.projection.unlisted").to_owned();
    match state.projection.shape {
        1 => {
            let listed = listed_length(d).map(|lengths| lengths.map(|mm| state.shown(mm)));
            let hint = listed.as_ref().map_or_else(unlisted, |[least, most]| {
                tr!("ui.weld.projection.long.hint", least = least, most = most, unit = &unit).to_string()
            });
            let empty = listed.map(|[least, _]| least).unwrap_or_default();
            let label = tr!("ui.weld.projection.length", unit = &unit);
            render(
                sink,
                [
                    Field::text("projection_length", &label, &mut state.projection.length, &empty),
                    Field::hint("projection_length_hint", &hint),
                    Field::text("projection_angle", tr!("ui.weld.projection.angle"), &mut state.projection.angle, "0"),
                ],
            );
        }
        2 => {
            let listed = listed_inner(d).map(|mm| state.shown(mm));
            let hint = listed
                .as_ref()
                .map_or_else(unlisted, |inner| tr!("ui.weld.projection.ring.hint", inner = inner, unit = &unit).to_string());
            let empty = listed.unwrap_or_default();
            let label = tr!("ui.weld.projection.inner", unit = &unit);
            render(
                sink,
                [
                    Field::text("projection_inner", &label, &mut state.projection.inner, &empty),
                    Field::hint("projection_inner_hint", &hint),
                ],
            );
        }
        _ => {}
    }
}
