//! A number pad under a value field opened by a finger or a pen (#24022): big keys for digits,
//! operators, brackets and units, since a value is an expression, so a tap on a value doesn't
//! bring up the system keyboard over half the screen. The caller decides when it shows and keeps
//! the system keyboard closed while it does (by leaving the frame without IME output).

use egui::{Rect, Ui, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr_by_id;

/// What a key on the pad does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadKey {
    /// Put this text in at the caret, over the selection.
    Insert(&'static str),
    /// Remove the selection, or the character before the caret.
    Backspace,
    /// Empty the field.
    Clear,
    Enter,
    Cancel,
    /// Hand over to the system keyboard, for parameter names.
    Keyboard,
}

/// How tall a key is: the usual smallest target for a fingertip.
const KEY_HEIGHT: f32 = 44.0;

/// The pad's single-width keys, four to a row.
const KEYS: [[(&str, PadKey); 4]; 5] = [
    [("7", PadKey::Insert("7")), ("8", PadKey::Insert("8")), ("9", PadKey::Insert("9")), ("(", PadKey::Insert("("))],
    [("4", PadKey::Insert("4")), ("5", PadKey::Insert("5")), ("6", PadKey::Insert("6")), (")", PadKey::Insert(")"))],
    [("1", PadKey::Insert("1")), ("2", PadKey::Insert("2")), ("3", PadKey::Insert("3")), ("÷", PadKey::Insert("/"))],
    [("0", PadKey::Insert("0")), (".", PadKey::Insert(".")), ("−", PadKey::Insert("-")), ("×", PadKey::Insert("*"))],
    [("+", PadKey::Insert("+")), ("mm", PadKey::Insert(" mm")), ("in", PadKey::Insert(" in")), ("deg", PadKey::Insert(" deg"))],
];

/// The pad across the available width; the key pressed this frame, and where the pad is.
pub fn number_pad(ui: &mut Ui) -> (Option<PadKey>, Rect) {
    let gap = Tokens::get().space_4;
    let rows = KEYS.len() + 2;
    let rect = ui.allocate_space(vec2(ui.available_width(), rows as f32 * KEY_HEIGHT + (rows - 1) as f32 * gap)).1;
    let cell = (rect.width() - 3.0 * gap) / 4.0;
    let at = |row: usize, col: usize, span: usize| {
        let min = rect.min + vec2(col as f32 * (cell + gap), row as f32 * (KEY_HEIGHT + gap));
        Rect::from_min_size(min, vec2(span as f32 * cell + (span - 1) as f32 * gap, KEY_HEIGHT))
    };
    let mut pressed = None;
    let mut key = |ui: &mut Ui, id: &str, rect: Rect, label: &str, key: PadKey, primary: bool| {
        let look = if primary { super::Button::Primary } else { super::Button::Normal };
        if super::button_at(ui, &format!("number_pad:{id}"), rect, label, look).clicked() {
            pressed = Some(key);
        }
    };
    for (row, keys) in KEYS.iter().enumerate() {
        for (col, (label, k)) in keys.iter().enumerate() {
            key(ui, label, at(row, col, 1), label, *k, false);
        }
    }
    let n = KEYS.len();
    key(ui, "backspace", at(n, 0, 1), tr_by_id("ui.number_pad_backspace"), PadKey::Backspace, false);
    key(ui, "clear", at(n, 1, 1), tr_by_id("ui.number_pad_clear"), PadKey::Clear, false);
    key(ui, "keyboard", at(n, 2, 2), tr_by_id("ui.number_pad_keyboard"), PadKey::Keyboard, false);
    key(ui, "cancel", at(n + 1, 0, 2), tr_by_id("ui.number_pad_cancel"), PadKey::Cancel, false);
    key(ui, "enter", at(n + 1, 2, 2), tr_by_id("ui.number_pad_enter"), PadKey::Enter, true);
    (pressed, rect)
}

/// `text` after an editing key, given the selection as character offsets (either order; the caret
/// alone is an empty one), and where the caret goes. None for the keys that don't edit.
pub fn apply_pad_key(text: &str, selection: (usize, usize), key: PadKey) -> Option<(String, usize)> {
    let len = text.chars().count();
    let (a, b) = (selection.0.min(len), selection.1.min(len));
    let (start, end) = (a.min(b), a.max(b));
    let start = if key == PadKey::Backspace && start == end { start.saturating_sub(1) } else { start };
    let before: String = text.chars().take(start).collect();
    let after: String = text.chars().skip(end).collect();
    match key {
        PadKey::Insert(s) => Some((format!("{before}{s}{after}"), start + s.chars().count())),
        PadKey::Backspace => Some((before + &after, start)),
        PadKey::Clear => Some((String::new(), 0)),
        PadKey::Enter | PadKey::Cancel | PadKey::Keyboard => None,
    }
}
