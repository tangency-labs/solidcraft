//! Approved figure-left, expression-column-right size layout.
use super::*;
use crate::tool_form::{Content, Field, Report, render};

use solidcraft_panel_layout::form::weld::SizeRow;

pub(in crate::weld_panel) fn leg_hint(state: &WeldPanelState) -> Option<String> {
    let value = if state.size_by_leg { &state.size.z } else { &state.size.a };
    let value = crate::ui_kit::parse_number(value).filter(|v| *v > 0.0)?;
    let (letter, value) = if state.size_by_leg { ("a", value / std::f64::consts::SQRT_2) } else { ("z", value * std::f64::consts::SQRT_2) };
    value.is_finite().then(|| tr!("ui.weld.size.equal_leg", letter = tr(&format!("ui.weld.dim.{letter}")), value = &format!("{value:.3}")))
}

pub(super) fn show(ui: &mut Ui, state: &mut WeldPanelState, m: &mut Measurements) {
    measured_group(ui, m, "size", |ui, m| {
        if state.weld_type == WeldType::Fillet {
            render(
                ui,
                [Field::binary("size_by_leg", tr!("ui.weld.section.size"), &mut state.size_by_leg, [tr!("ui.weld.dim.a"), tr!("ui.weld.dim.z")])],
            );
        }
        if state.weld_type == WeldType::Butt {
            let keys: Vec<_> = solidcraft_engine::doc::weld::GROOVES.iter().map(|shape| format!("ui.weld.groove.{shape}")).collect();
            let labels: Vec<_> = keys.iter().map(|key| tr(key)).collect();
            render(ui, [Field::choice("groove", tr!("ui.weld.groove"), &mut state.groove, &labels)]);
            let mut selected = usize::from(state.partial_penetration);
            let options = [tr!("ui.weld.penetration.full"), tr!("ui.weld.penetration.partial")];
            let shape_notice = [Report::Note("ui.weld.symbol.shape_unavailable".into(), tr!("ui.weld.symbol.shape_unavailable").into())];
            let mut fields = vec![Field::segments("penetration", "", &mut selected, &options, &[])];
            if state.groove > 1 {
                fields.push(Field::content("shape_unavailable", Content::Report(&shape_notice)));
            }
            render(ui, fields);
            state.partial_penetration = selected == 1;
        }
        let figure_state = crate::weld_figures::from_panel(state);
        let mut rows = Vec::new();
        let values = &mut state.size;
        let figure = match state.weld_type {
            WeldType::Fillet => {
                if state.size_by_leg {
                    rows.push(SizeRow { name: "z", value: &mut values.z, hint: None });
                } else {
                    rows.push(SizeRow { name: "a", value: &mut values.a, hint: None });
                }
                SizeFigure::Fillet
            }
            WeldType::Butt => {
                rows.push(SizeRow { name: "h", value: &mut values.h, hint: None });
                if state.partial_penetration {
                    rows.push(SizeRow { name: "s", value: &mut values.s, hint: None });
                }
                SizeFigure::Groove
            }
            WeldType::Spot => {
                rows.push(SizeRow { name: "d", value: &mut values.d, hint: Some("ui.weld.size.proposed") });
                SizeFigure::Spot
            }
            WeldType::Plug => {
                rows.push(SizeRow { name: "h", value: &mut values.h, hint: Some("ui.weld.size.hole") });
                SizeFigure::Plug
            }
            WeldType::Stud => {
                rows.push(SizeRow { name: "d", value: &mut values.d, hint: None });
                SizeFigure::Stud
            }
            WeldType::Surfacing => {
                rows.push(SizeRow { name: "t", value: &mut values.t, hint: None });
                SizeFigure::Overlay
            }
            WeldType::Tack => {
                rows.push(SizeRow { name: "l", value: &mut values.l, hint: None });
                if state.tack_mode == 0 {
                    rows.push(SizeRow { name: "e", value: &mut values.e, hint: None });
                }
                if state.tack_mode == 1 {
                    rows.push(SizeRow { name: "n", value: &mut values.n, hint: None });
                }
                SizeFigure::Tack
            }
            WeldType::Edge => {
                rows.push(SizeRow { name: "w", value: &mut values.w, hint: None });
                SizeFigure::Edge
            }
            WeldType::Seam => {
                rows.push(SizeRow { name: "w", value: &mut values.w, hint: None });
                SizeFigure::Seam
            }
        };
        let count = rows.len();
        let mut selected = None;
        render(
            ui,
            [Field::accessory(
                "size_figure",
                crate::tool_form::Accessory::WeldSize(solidcraft_panel_layout::form::weld::SizeSection {
                    figure,
                    geometry: figure_state,
                    rows,
                    focus: &mut state.focus_dimension,
                    selected: &mut selected,
                }),
            )],
        );
        if state.weld_type == WeldType::Fillet
            && let Some(letter @ ("a" | "z")) = selected
        {
            state.size_by_leg = letter == "z";
        }
        m.content = solidcraft_ui_registry::rect_of("weld:size:content");
        m.figure = solidcraft_ui_registry::rect_of("weld:size:figure");
        m.field_column = solidcraft_ui_registry::rect_of("weld:size:column");
        for index in 0..count {
            m.widgets.extend(solidcraft_ui_registry::rect_of(&format!("weld:size:input:{index}")));
            m.fields.extend(solidcraft_ui_registry::rect_of(&format!("weld:size:row:{index}")));
        }
        if state.weld_type == WeldType::Fillet {
            // The converted equal-leg value is an annotation; each dimension keeps its authored expression.
            if let Some(hint) = leg_hint(state) {
                let rows = [Report::Note("equal_leg".into(), hint)];
                render(ui, [Field::content("equal_leg", Content::Report(&rows))]);
            }
        }
        advanced(ui, state, m);
        let mut notices = Vec::new();
        if !matches!(state.weld_type, WeldType::Fillet | WeldType::Butt) {
            let id = "ui.weld.symbol.type_unavailable";
            notices.push(Report::Note(id.into(), tr(id).into()));
        }
        if state.weld_type == WeldType::Fillet && (!state.size.z1.trim().is_empty() || !state.size.z2.trim().is_empty()) {
            let id = "ui.weld.symbol.legs_unavailable";
            notices.push(Report::Note(id.into(), tr(id).into()));
        }
        if state.symbol_standard == "aws_a2_4_2020"
            && match state.weld_type {
                WeldType::Fillet => !state.size_by_leg || !state.size.s.trim().is_empty() || state.spans,
                WeldType::Butt => state.partial_penetration,
                WeldType::Edge | WeldType::Plug | WeldType::Spot | WeldType::Seam | WeldType::Stud | WeldType::Surfacing | WeldType::Tack => false,
            }
        {
            let id = "ui.weld.symbol.size_unavailable";
            notices.push(Report::Note(id.into(), tr(id).into()));
        }
        if !notices.is_empty() {
            render(ui, [Field::content("symbol_notices", Content::Report(&notices))]);
        }
    });
}
