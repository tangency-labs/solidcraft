//! A placed symbol's card (#32740): the symbol it places, its scale, its turn in degrees and the
//! answer to each of its symbol's prompts. A double-click, the selection, the Browser and the sheet
//! menu's Edit open it ([`super::kinds::editor`]). OK sends what was typed over as one
//! `drawing.symbol.placed.edit`, one undo step; Cancel and Esc leave the placement as it is. A scale or
//! an angle that is no number is refused on the card and OK waits; the drawing's rules check the rest
//! (the scale's range, an answer's one line). It moves by a drag of its own (`drawing.object.move`).
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::drawing::symbol::PlacedSymbol;
use solidcraft_engine::doc::ids;

use super::close_panel;
use crate::{SolveApp, ui_kit::Action};

/// The card's fields as typed, and as they were filled from placement `from`: a change to the
/// placement (an undo, a drag) fills them again, and OK sends only the fields typed over.
pub(super) struct Draft {
    from: PlacedSymbol,
    filled: Fields,
    typed: Fields,
}

/// A placement's scale, its angle in degrees, and the answer to each prompt of its symbol by key, in
/// the symbol's order, as text.
#[derive(Clone, PartialEq)]
pub(crate) struct Fields {
    pub(crate) scale: String,
    pub(crate) angle: String,
    pub(crate) answers: Vec<(String, String)>,
}

impl Fields {
    fn of(placed: &PlacedSymbol, prompts: &[String]) -> Fields {
        let answer = |key: &String| placed.answers.get(key).cloned().unwrap_or_default();
        Fields {
            scale: shown(placed.scale),
            angle: shown(placed.angle.to_degrees()),
            answers: prompts.iter().map(|key| (key.clone(), answer(key))).collect(),
        }
    }
}

/// `value` to 9 decimal places, so an angle saved in radians reads back as the degrees typed, and a
/// turn of a hair below 0 reads 0, not -0.
fn shown(value: f64) -> String {
    let rounded = (value * 1e9).round() / 1e9;
    if rounded == 0.0 { "0".into() } else { rounded.to_string() }
}

/// A typed number, with a decimal point or a decimal comma ([`crate::ui_kit::parse_number`]), an angle's
/// with or without its degree sign: a finite one only, else the card's words.
fn number(typed: &str) -> Result<f64, String> {
    let typed = typed.trim();
    let number = typed.strip_suffix('°').unwrap_or(typed).trim();
    crate::ui_kit::parse_number(number).ok_or_else(|| solidcraft_ui_text::tr_label("Not a number").to_string())
}

/// What each number field here reads `typed` as, for `typed_number_tests`: the two read alike.
#[cfg(test)]
pub(super) fn typed_numbers(typed: &str) -> Vec<(&'static str, Option<f64>)> {
    vec![("scale and angle", number(typed).ok())]
}

/// Placement `selected`'s card. It closes when an undo or a delete takes the placement away.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context, selected: u64) {
    let read = app.session.drawing("drawing.inspect").ok().and_then(|drawing| {
        let placed = drawing.placed_symbols.by_id(selected)?.clone();
        let symbol = drawing.symbols.by_id(placed.symbol)?;
        let prompts: Vec<String> = symbol.prompts().into_iter().map(str::to_owned).collect();
        Some((placed, symbol.name.clone(), prompts))
    });
    let Some((placed, name, prompts)) = read else {
        close_panel(app);
        return;
    };
    let mut draft = match app.drawing_workspace.placed_symbol.take() {
        Some(draft) if draft.from == placed => draft,
        _ => {
            let filled = Fields::of(&placed, &prompts);
            Draft { from: placed, typed: filled.clone(), filled }
        }
    };
    let refused = number(&draft.typed.scale).and(number(&draft.typed.angle)).err();
    match crate::drawing_placed_symbol_tool_panel::card(app, ctx, &name, &mut draft.typed, refused.as_deref()) {
        Some(Action::Cancel) => {
            close_panel(app);
        }
        Some(Action::Ok) => save(app, draft),
        _ => app.drawing_workspace.placed_symbol = Some(draft),
    }
}

/// OK: the fields typed over, as one `drawing.symbol.placed.edit`, and the card closes; with none
/// typed over it closes with nothing sent. A refusal goes on the status line in the engine's words, and
/// the card stays open with what was typed.
fn save(app: &mut SolveApp, draft: Draft) {
    let (typed, filled) = (&draft.typed, &draft.filled);
    let mut set = Map::new();
    // OK waits while either number is refused, so each is a number here.
    if typed.scale != filled.scale
        && let Ok(scale) = number(&typed.scale)
    {
        set.insert("scale".into(), scale.into());
    }
    if typed.angle != filled.angle
        && let Ok(angle) = number(&typed.angle)
    {
        set.insert("angle".into(), angle.into());
    }
    if typed.answers != filled.answers {
        // All its answers: a prompt left empty is unanswered.
        let answered = typed.answers.iter().filter(|(_, answer)| !answer.is_empty());
        set.insert("answers".into(), Value::Object(answered.map(|(key, answer)| (key.clone(), Value::from(answer.as_str()))).collect()));
    }
    if set.is_empty() {
        close_panel(app);
        return;
    }
    match app.run("drawing.symbol.placed.edit", json!({"placement": ids::encode(draft.from.id), "set": set})) {
        Ok(_) => {
            close_panel(app);
        }
        Err(error) => {
            super::say_refused(app, "drawing.symbol.placed.edit", &error);
            app.drawing_workspace.placed_symbol = Some(draft);
        }
    }
}
