//! What a parameter is worth now, shown while the pointer rests on its name in an equation (#43770).

use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_engine::doc::{ParamRow, expr};

/// Show the value of the parameter whose name in `text` is under the pointer. `resp` is the box or
/// cell `text` was just drawn in, whatever its font and however far it is scrolled.
pub(crate) fn show(ui: &egui::Ui, resp: &egui::Response, text: &str, quoted_is_text: bool) {
    let ctx = ui.ctx();
    // The list of names under the box has the values already.
    if !resp.hovered() || crate::expression_complete::showing(ctx, resp.id) {
        return;
    }
    let Some((start, name)) = character_at_pointer(ctx, resp, text).and_then(|at| name_at(text, at)) else { return };
    if quoted_is_text && crate::expression_complete::in_quotes(text, start) {
        return;
    }
    crate::params_dialog::request_completions(ctx);
    if let Some(tip) = crate::params_dialog::with_parameter(ctx, &name, value_text) {
        resp.clone().backing_on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(tip);
        });
    }
}

/// Which character of `text`, as painted this frame inside `resp`, the pointer is on. Taken from
/// the painted text itself, so it holds for every field, also one scrolled along a long equation.
fn character_at_pointer(ctx: &egui::Context, resp: &egui::Response, text: &str) -> Option<usize> {
    let pointer = ctx.pointer_latest_pos()?;
    ctx.graphics(|graphics| {
        graphics
            .get(resp.layer_id)?
            .all_entries()
            .filter_map(|entry| match &entry.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text && entry.clip_rect.contains(pointer) => {
                    let at = pointer - shape.pos;
                    if !shape.galley.rect.contains(at.to_pos2()) {
                        return None;
                    }
                    // The nearest gap between two characters: the pointer is on the one before or after it.
                    let gap = shape.galley.cursor_from_pos(at);
                    let after = at.x >= shape.galley.pos_from_cursor(gap).min.x;
                    if after { Some(gap.index.0) } else { gap.index.0.checked_sub(1) }
                }
                _ => None,
            })
            .last()
    })
}

/// The name around character `at` of `text`, and where it starts.
fn name_at(text: &str, at: usize) -> Option<(usize, String)> {
    let part = |c: &char| c.is_alphanumeric() || matches!(c, '_' | '.');
    let chars: Vec<char> = text.chars().collect();
    chars.get(at).filter(|c| part(c))?;
    let before = chars.iter().take(at).rev().take_while(|c| part(c)).count();
    let start = at - before;
    let name: String = chars.iter().skip(start).take_while(|c| part(c)).collect();
    name.chars().any(char::is_alphabetic).then_some((start, name))
}

/// `pad_w = 20 mm (4 * pad_t + 8 mm)`: the value in the parameter's own unit, and its equation
/// when it has one.
fn value_text(row: &ParamRow) -> String {
    if let Some(error) = &row.error {
        return format!("{}: {error}", row.name);
    }
    let value = match (&row.text, row.display_value.or(row.value)) {
        (Some(text), _) => format!("'{text}'"),
        (None, Some(value)) => format!("{} {}", number(value), row.unit).trim_end().to_owned(),
        (None, None) => return format!("{} = {}", row.name, row.expression),
    };
    let expression = row.expression.trim();
    if row.read_only || expression.is_empty() || expression == value || expr::is_literal(expression) {
        format!("{} = {value}", row.name)
    } else {
        format!("{} = {value} ({expression})", row.name)
    }
}

/// Four places as in the Parameters window, without the zeros at the end. A value too small for
/// them is written out rather than shown as 0.
fn number(value: f64) -> String {
    let fixed = format!("{value:.4}");
    let short = fixed.trim_end_matches('0').trim_end_matches('.');
    match short {
        "0" | "-0" if value == 0.0 => "0".to_owned(),
        "0" | "-0" => value.to_string(),
        _ => short.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SolveApp, params_dialog};
    use serde_json::json;

    fn app() -> SolveApp {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        for (name, value) in [("pad_t", "3 mm"), ("pad_w", "4 * pad_t + 8 mm"), ("tiny", "0.00002 mm")] {
            app.run("parameters.add", json!({"name": name, "expression": value})).unwrap();
        }
        app
    }

    #[test]
    fn only_the_name_under_the_pointer_counts() {
        let text = "2*pad_t + pad_w";
        assert_eq!(name_at(text, 0), None, "a number");
        assert_eq!(name_at(text, 1), None, "an operator");
        for at in 2..7 {
            assert_eq!(name_at(text, at), Some((2, "pad_t".into())), "character {at}");
        }
        assert_eq!(name_at(text, 8), None, "a plus sign");
        assert_eq!(name_at(text, 14), Some((10, "pad_w".into())));
        assert_eq!(name_at(text, 15), None, "past the end");
        assert_eq!(name_at("1 + plate.width", 5), Some((4, "plate.width".into())), "a name in a group is one name");
    }

    #[test]
    fn the_tooltip_has_value_unit_and_equation() {
        let mut app = app();
        let ctx = crate::fonts::test_context();
        params_dialog::publish(&mut app, &ctx);
        let tip = |name: &str| params_dialog::with_parameter(&ctx, name, value_text);
        assert_eq!(tip("pad_t").as_deref(), Some("pad_t = 3 mm"));
        assert_eq!(tip("pad_w").as_deref(), Some("pad_w = 20 mm (4 * pad_t + 8 mm)"));
        assert_eq!(tip("tiny").as_deref(), Some("tiny = 0.00002 mm"), "not 0");
        assert_eq!(tip("mm"), None, "a unit is no parameter");
        assert_eq!(tip("pad"), None, "nor is part of a name");
    }

    /// The box is narrower than its equation and scrolled to its end, so the character is found
    /// where it is painted, not where it would be without scrolling.
    #[test]
    fn the_character_is_found_in_a_scrolled_box() {
        let ctx = crate::fonts::test_context();
        let mut text = "2*pad_t + 100 mm + 200 mm + 300 mm + pad_w".to_owned();
        let id = egui::Id::unique("parameter_hover_test");
        let mut seen: Vec<Option<String>> = Vec::new();
        let mut pointer = None;
        ctx.memory_mut(|m| m.request_focus(id));
        for frame in 0..4 {
            if frame == 1 {
                let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
                let end = egui::text::CCursor::new(text.chars().count());
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                state.store(&ctx, id);
            }
            let events = pointer.map(egui::Event::PointerMoved).into_iter().collect();
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 200.0)));
            let mut output = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let resp = ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(120.0));
                    pointer = Some(egui::pos2(resp.rect.right() - 12.0, resp.rect.center().y));
                    seen.push(character_at_pointer(ui.ctx(), &resp, &text).and_then(|at| name_at(&text, at)).map(|(_, name)| name));
                });
            });
            output.textures_delta.clear();
        }
        assert_eq!(seen.last().cloned().flatten().as_deref(), Some("pad_w"), "{seen:?}");
    }
}
