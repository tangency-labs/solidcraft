//! Approved figure-left, expression-column-right size layout.
use super::*;
use crate::tool_form::{Content, Field, Report};

use solidcraft_panel_layout::form::weld::SizeRow;

fn equal_leg(source: &str, by_leg: bool) -> Option<f64> {
    let source = crate::ui_kit::parse_number(source).filter(|v| *v > 0.0)?;
    let value = if by_leg { source / std::f64::consts::SQRT_2 } else { source * std::f64::consts::SQRT_2 };
    value.is_finite().then_some(value)
}

pub(in crate::weld_panel) fn leg_hint(state: &WeldPanelState) -> Option<String> {
    let (source, letter) = if state.size_by_leg { (&state.size.z, tr!("ui.weld.dim.a")) } else { (&state.size.a, tr!("ui.weld.dim.z")) };
    let value = equal_leg(source, state.size_by_leg)?;
    Some(tr!("ui.weld.size.equal_leg", letter = letter, value = &format!("{value:.3}")))
}

pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group(host, "size", |sink| {
        if state.weld_type == WeldType::Fillet {
            render(
                sink,
                [Field::binary("size_by_leg", tr!("ui.weld.section.size"), &mut state.size_by_leg, [tr!("ui.weld.dim.a"), tr!("ui.weld.dim.z")])],
            );
        }
        if state.weld_type == WeldType::Butt {
            let keys: Vec<_> = solidcraft_engine::doc::weld::GROOVES.iter().map(|shape| format!("ui.weld.groove.{shape}")).collect();
            let labels: Vec<_> = keys.iter().map(|key| tr(key)).collect();
            // Playground: the bead fills the gap as modelled, so the shape is not a choice here.
            const SHAPE_CHOSEN: bool = false;
            if SHAPE_CHOSEN {
                render(sink, [Field::choice("groove", tr!("ui.weld.groove"), &mut state.groove, &labels)]);
            }
            render(
                sink,
                [Field::hint("groove_from_parts", "The bead fills the groove as the plates are modelled: bevel the plates to change its shape.")],
            );
            let mut selected = usize::from(state.partial_penetration);
            let options = [tr!("ui.weld.penetration.full"), tr!("ui.weld.penetration.partial")];
            let shape_notice = [Report::Note("ui.weld.symbol.shape_unavailable".into(), tr!("ui.weld.symbol.shape_unavailable").into())];
            let mut fields = vec![Field::segments("penetration", "", &mut selected, &options, &[])];
            if state.groove > 1 {
                fields.push(Field::content("shape_unavailable", Content::Report(&shape_notice)));
            }
            render(sink, fields);
            state.partial_penetration = selected == 1;
        }
        // what each size means, in words (the letters alone are not clear enough)
        let face_word = match state.face {
            Face::Concave => "how far the face dips in",
            _ => "how far the face bulges out",
        };
        let legend: Vec<String> = match state.weld_type {
            WeldType::Fillet => {
                let size_word = if state.size_by_leg { "z: leg, how far the bead runs along each part." } else { "a: throat, from the corner straight out to the bead's face." };
                let mut lines = vec![size_word.to_owned()];
                if matches!(state.face, Face::Convex | Face::Concave) {
                    lines.push(format!("h: {face_word}."));
                }
                lines.push("Too large for the joint? The largest size that fits is used.".to_owned());
                lines
            }
            WeldType::Butt => {
                let mut lines = Vec::new();
                if matches!(state.face, Face::Convex | Face::Concave) || state.blend_toes {
                    lines.push(format!("h: {face_word}."));
                }
                if state.partial_penetration {
                    lines.push("s: how deep the weld goes into the groove, from the plates' face.".to_owned());
                }
                lines
            }
            WeldType::Spot => vec!["d: diameter of each spot.".to_owned()],
            WeldType::Plug => vec![format!("h: {face_word} (convex or concave face). The width comes from the hole.")],
            WeldType::Stud if state.stud_picked => vec!["The stud's size comes from the stud part picked.".to_owned()],
            WeldType::Stud => vec!["d: diameter of the stud placed at the click.".to_owned()],
            WeldType::Surfacing => vec!["t: thickness of the layer built up on the face.".to_owned()],
            WeldType::Tack => match state.tack_mode {
                0 => vec!["l: length of each tack.".to_owned(), "e: distance from one tack's start to the next.".to_owned()],
                1 => vec!["l: length of each tack.".to_owned(), "n: number of tacks, spread evenly along the joint.".to_owned()],
                _ => vec!["l: length of each tack.".to_owned()],
            },
            WeldType::Edge => vec!["The bead covers both plate edges: its width comes from the plates.".to_owned()],
            WeldType::Seam => vec!["w: width of the seam.".to_owned()],
        };
        let figure_state = crate::weld_figures::from_panel(state);
        let mut rows = Vec::new();
        let values = &mut state.size;
        let by_leg = state.size_by_leg;
        let face = state.face;
        let before = (state.weld_type == WeldType::Fillet).then(|| if by_leg { values.z.clone() } else { values.a.clone() });
        let figure = match state.weld_type {
            WeldType::Fillet => {
                if state.size_by_leg {
                    rows.push(SizeRow { name: "z", value: &mut values.z, hint: None });
                } else {
                    rows.push(SizeRow { name: "a", value: &mut values.a, hint: None });
                }
                // Convex height / concave depth, always editable (30 Nov, weld playground).
                if matches!(face, Face::Convex | Face::Concave) {
                    rows.push(SizeRow { name: "h", value: &mut values.h, hint: None });
                }
                SizeFigure::Fillet
            }
            WeldType::Butt => {
                // the cap's height only where the face has one
                if matches!(face, Face::Convex | Face::Concave) || state.blend_toes {
                    rows.push(SizeRow { name: "h", value: &mut values.h, hint: None });
                }
                if state.partial_penetration {
                    if values.s.trim().is_empty() {
                        values.s = "3.0".into();
                    }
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
                // a stud picked by its own part has that part's size
                if !state.stud_picked {
                    rows.push(SizeRow { name: "d", value: &mut values.d, hint: None });
                }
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
            // (an edge weld's width is the two plate edges together: no size to type)
            WeldType::Edge => SizeFigure::Edge,
            WeldType::Seam => {
                rows.push(SizeRow { name: "w", value: &mut values.w, hint: None });
                SizeFigure::Seam
            }
        };
        let mut selected = None;
        render(
            sink,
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
        for (line, id) in legend.iter().zip(["size_legend_1", "size_legend_2", "size_legend_3"]) {
            render(sink, [Field::hint(id, line)]);
        }
        // A and z describe the same equal-leg fillet. Convert only on an actual numeric edit;
        // merely opening a design or selecting a dimension preserves its authored text.
        if let Some(before) = before {
            let (source, other) = if by_leg { (&values.z, &mut values.a) } else { (&values.a, &mut values.z) };
            if *source != before
                && let Some(value) = equal_leg(source, by_leg)
            {
                *other = value.to_string();
            }
        }
        if state.weld_type == WeldType::Fillet
            && let Some(letter @ ("a" | "z")) = selected
        {
            state.size_by_leg = letter == "z";
        }
        if state.weld_type == WeldType::Fillet
            && let Some(hint) = leg_hint(state)
        {
            let rows = [Report::Note("equal_leg".into(), hint)];
            render(sink, [Field::content("equal_leg", Content::Report(&rows))]);
        }
        advanced(sink, state);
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
            render(sink, [Field::content("symbol_notices", Content::Report(&notices))]);
        }
    });
}
